//! 한도 사전검사 순수 로직(2단계 레인C).
//!
//! DB·네트워크·시계에 의존하지 않는다. 호출자가 사용 이벤트와
//! "오늘 시작/이번 달 시작" 경계(unix 초)를 넘긴다. 경계의 시간대
//! (UTC/KST/업체별 초기화 시각)는 호출자 책임이며, 이 모듈은 판정만 한다.
//! 기존 `db::today_count`(UTC 날짜 기준 rpd 카운터)와 합칠 때도
//! 경계를 같은 기준으로 맞춰야 한다.
//!
//! 판정 규칙:
//! - rpm/tpm: 최근 60초 창 `(now-60, ∞)`. 정확히 60초 전 이벤트는 제외,
//!   미래 시각 이벤트(시계 오차)는 보수적으로 포함한다.
//! - rpd/월간: `ts >= 경계`인 이벤트를 센다(미래 이벤트도 보수적 포함).
//! - 사전검사는 "이번 요청 1건 + 예상 토큰"을 더한 예상 사용량으로 본다.
//!   예상 사용량 > 한도면 차단, 한도의 80% 이상이면 경고, 그 외 허용.
//!   한도가 `None`이면 그 항목은 검사하지 않고, 한도 0은 항상 차단이다.

/// 사용 이벤트 1건. `tokens`는 실제 사용량 또는 추정값(호출자 결정).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageEvent {
    pub ts_unix: i64,
    pub tokens: u64,
}

/// 업체별 한도. 모르는 항목은 `None`(검사 제외).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuotaLimits {
    /// 분당 요청 수.
    pub rpm: Option<u64>,
    /// 일당 요청 수.
    pub rpd: Option<u64>,
    /// 분당 토큰 수.
    pub tpm: Option<u64>,
    /// 일당 토큰 수(TPD).
    pub tpd: Option<u64>,
    /// 일당 Neurons(Cloudflare). 토큰과 단위가 달라 사전검사에서 차단하지 않고
    /// 화면 경고·표시용으로만 쓴다(근사 환산값을 지어내지 않음).
    pub neurons_per_day: Option<u64>,
    /// 월간 요청 수.
    pub monthly_requests: Option<u64>,
    /// 월간 토큰 수.
    pub monthly_tokens: Option<u64>,
}

/// 집계된 현재 사용량(이번 요청 반영 전).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuotaUsage {
    pub rpm_used: u64,
    pub rpd_used: u64,
    pub tpm_used: u64,
    pub tpd_used: u64,
    pub monthly_requests_used: u64,
    pub monthly_tokens_used: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricKind {
    Rpm,
    Rpd,
    Tpm,
    Tpd,
    MonthlyRequests,
    MonthlyTokens,
}

impl MetricKind {
    pub fn label(self) -> &'static str {
        match self {
            MetricKind::Rpm => "분당 요청 수(RPM)",
            MetricKind::Rpd => "일일 요청 수(RPD)",
            MetricKind::Tpm => "분당 토큰 수(TPM)",
            MetricKind::Tpd => "일일 토큰 수(TPD)",
            MetricKind::MonthlyRequests => "월간 요청 수",
            MetricKind::MonthlyTokens => "월간 토큰 수",
        }
    }
}

/// 차단 사유. `kind`와 한국어 메시지를 함께 제공한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockReason {
    Rpm,
    Rpd,
    Tpm,
    Tpd,
    MonthlyRequests,
    MonthlyTokens,
}

impl BlockReason {
    pub fn kind(self) -> MetricKind {
        match self {
            BlockReason::Rpm => MetricKind::Rpm,
            BlockReason::Rpd => MetricKind::Rpd,
            BlockReason::Tpm => MetricKind::Tpm,
            BlockReason::Tpd => MetricKind::Tpd,
            BlockReason::MonthlyRequests => MetricKind::MonthlyRequests,
            BlockReason::MonthlyTokens => MetricKind::MonthlyTokens,
        }
    }

    fn of(kind: MetricKind) -> Self {
        match kind {
            MetricKind::Rpm => BlockReason::Rpm,
            MetricKind::Rpd => BlockReason::Rpd,
            MetricKind::Tpm => BlockReason::Tpm,
            MetricKind::Tpd => BlockReason::Tpd,
            MetricKind::MonthlyRequests => BlockReason::MonthlyRequests,
            MetricKind::MonthlyTokens => BlockReason::MonthlyTokens,
        }
    }
}

/// 항목별 예상 사용량(이번 요청 반영 후). 화면 표시·경고 근거용.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MetricUsage {
    pub kind: MetricKind,
    /// 이번 요청을 더한 예상 사용량.
    pub projected: u64,
    pub limit: u64,
    /// 예상 사용률(%). 한도 0이면 100.0으로 둔다.
    pub percent: f64,
}

/// 사전검사 결과.
#[derive(Clone, Debug, PartialEq)]
pub enum Precheck {
    Allow,
    /// 어느 항목이든 예상 사용량이 한도의 80% 이상(차단은 아님).
    Warn80 {
        metrics: Vec<MetricUsage>,
    },
    /// 예상 사용량이 한도를 초과한다. 사유는 검사 순서상 첫 초과 항목.
    Block {
        reason: BlockReason,
        message: String,
        metrics: Vec<MetricUsage>,
    },
}

impl Precheck {
    pub fn is_allowed(&self) -> bool {
        !matches!(self, Precheck::Block { .. })
    }

    pub fn is_blocked(&self) -> bool {
        matches!(self, Precheck::Block { .. })
    }
}

/// 문자수 기반 보수적 토큰 추정.
///
/// 실제 토크나이저보다 크게 잡는 쪽을 택한다(한도 사전검사 목적).
/// - 한글·CJK·가나 등 넓은 문자: 1자 = 1토큰
/// - ASCII 영숫자·기호: 3자 = 1토큰(올림). 흔한 4자/토큰보다 보수적이다.
/// - 공백·줄바꿈: 4자 = 1토큰(올림)
/// - 그 외 문자(이모지 등): 1자 = 2토큰
///   빈 문자열은 0, 비어 있지 않으면 최소 1.
pub fn estimate_tokens(text: &str) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let mut wide: u64 = 0;
    let mut ascii: u64 = 0;
    let mut space: u64 = 0;
    let mut other: u64 = 0;
    for ch in text.chars() {
        if ch.is_whitespace() {
            space += 1;
        } else if ch.is_ascii() {
            ascii += 1;
        } else if is_wide(ch) {
            wide += 1;
        } else {
            other += 1;
        }
    }
    let total = wide + ascii.div_ceil(3) + space.div_ceil(4) + other * 2;
    total.max(1)
}

fn is_wide(ch: char) -> bool {
    matches!(ch as u32,
        0x1100..=0x11FF   // 한글 자모
        | 0x2E80..=0x9FFF // CJK 부수·한자·가나 등
        | 0xA960..=0xA97F // 한글 자모 확장-A
        | 0xAC00..=0xD7AF // 한글 음절
        | 0xF900..=0xFAFF // CJK 호환 한자
        | 0xFF00..=0xFF60 // 전각 문자
        | 0x20000..=0x2FA1F)
}

/// 입력 추정 + 출력 예약분을 합친 요청 토큰 추정.
/// `reserved_output_tokens`는 호출자가 정한다(예: max_tokens 상한).
pub fn estimate_request_tokens(prompt: &str, reserved_output_tokens: u64) -> u64 {
    estimate_tokens(prompt).saturating_add(reserved_output_tokens)
}

/// 이벤트들을 현재 사용량으로 집계한다.
pub fn summarize(
    events: &[UsageEvent],
    now_unix: i64,
    today_start_unix: i64,
    month_start_unix: i64,
) -> QuotaUsage {
    let mut usage = QuotaUsage::default();
    for event in events {
        if event.ts_unix > now_unix.saturating_sub(60) {
            usage.rpm_used = usage.rpm_used.saturating_add(1);
            usage.tpm_used = usage.tpm_used.saturating_add(event.tokens);
        }
        if event.ts_unix >= today_start_unix {
            usage.rpd_used = usage.rpd_used.saturating_add(1);
            usage.tpd_used = usage.tpd_used.saturating_add(event.tokens);
        }
        if event.ts_unix >= month_start_unix {
            usage.monthly_requests_used = usage.monthly_requests_used.saturating_add(1);
            usage.monthly_tokens_used = usage.monthly_tokens_used.saturating_add(event.tokens);
        }
    }
    usage
}

/// 여러 일간 경계(UTC 자정·태평양 자정 근사 등) 중 큰 사용량을 적용한다.
/// 업체 초기화 시각이 UTC와 다를 때 보수적으로(더 많이 쓴 쪽으로) 판정하기 위함이다.
pub fn summarize_with_day_starts(
    events: &[UsageEvent],
    now_unix: i64,
    day_starts_unix: &[i64],
    month_start_unix: i64,
) -> QuotaUsage {
    let mut merged: Option<QuotaUsage> = None;
    for &day_start in day_starts_unix {
        let usage = summarize(events, now_unix, day_start, month_start_unix);
        merged = Some(match merged {
            None => usage,
            Some(mut m) => {
                m.rpd_used = m.rpd_used.max(usage.rpd_used);
                m.tpd_used = m.tpd_used.max(usage.tpd_used);
                m
            }
        });
    }
    merged.unwrap_or_else(|| summarize(events, now_unix, now_unix, month_start_unix))
}

/// 고정 UTC 오프셋 기준 오늘 시작(unix 초). 태평양 자정은 표준시 UTC-8,
/// 서머타임 UTC-7이라 두 경계를 모두 넣어 큰 사용량을 쓰는 쪽이 보수적이다.
pub fn day_start_for_offset(now_unix: i64, offset_secs: i64) -> i64 {
    (now_unix + offset_secs).div_euclid(86_400) * 86_400 - offset_secs
}

/// 태평양 자정 경계 후보(UTC-8, UTC-7).
pub fn pacific_day_starts(now_unix: i64) -> [i64; 2] {
    [
        day_start_for_offset(now_unix, -8 * 3600),
        day_start_for_offset(now_unix, -7 * 3600),
    ]
}

/// 집계된 사용량으로 사전검사한다. `pending_tokens`는 이번 요청의 예상 토큰.
pub fn precheck(limits: &QuotaLimits, usage: &QuotaUsage, pending_tokens: u64) -> Precheck {
    // 검사 순서 고정: rpm → rpd → tpm → tpd → 월간 요청 → 월간 토큰.
    // neurons_per_day는 단위가 달라 차단하지 않는다(화면 명시 경고로 대체).
    let rows: [(MetricKind, Option<u64>, u64); 6] = [
        (
            MetricKind::Rpm,
            limits.rpm,
            usage.rpm_used.saturating_add(1),
        ),
        (
            MetricKind::Rpd,
            limits.rpd,
            usage.rpd_used.saturating_add(1),
        ),
        (
            MetricKind::Tpm,
            limits.tpm,
            usage.tpm_used.saturating_add(pending_tokens),
        ),
        (
            MetricKind::Tpd,
            limits.tpd,
            usage.tpd_used.saturating_add(pending_tokens),
        ),
        (
            MetricKind::MonthlyRequests,
            limits.monthly_requests,
            usage.monthly_requests_used.saturating_add(1),
        ),
        (
            MetricKind::MonthlyTokens,
            limits.monthly_tokens,
            usage.monthly_tokens_used.saturating_add(pending_tokens),
        ),
    ];

    let mut metrics = Vec::new();
    let mut first_block: Option<(MetricKind, u64, u64)> = None;
    let mut warn = false;
    for (kind, limit, projected) in rows {
        let Some(limit) = limit else { continue };
        let percent = if limit == 0 {
            100.0
        } else {
            (projected as f64 / limit as f64) * 100.0
        };
        metrics.push(MetricUsage {
            kind,
            projected,
            limit,
            percent,
        });
        if projected > limit {
            if first_block.is_none() {
                first_block = Some((kind, projected, limit));
            }
        } else if limit > 0 && projected.saturating_mul(5) >= limit.saturating_mul(4) {
            // projected/limit >= 80% 를 정수 연산으로 판정(부동소수 오차 회피).
            warn = true;
        }
    }

    if let Some((kind, projected, limit)) = first_block {
        return Precheck::Block {
            reason: BlockReason::of(kind),
            message: format!(
                "{} 한도를 초과합니다. 예상 사용량 {projected} / 한도 {limit}이라 호출하지 않았습니다.",
                kind.label()
            ),
            metrics,
        };
    }
    if warn {
        return Precheck::Warn80 { metrics };
    }
    Precheck::Allow
}

/// 이벤트 목록에서 집계+사전검사를 한 번에 한다.
pub fn precheck_events(
    limits: &QuotaLimits,
    events: &[UsageEvent],
    now_unix: i64,
    today_start_unix: i64,
    month_start_unix: i64,
    pending_tokens: u64,
) -> Precheck {
    let usage = summarize(events, now_unix, today_start_unix, month_start_unix);
    precheck(limits, &usage, pending_tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000;
    const TODAY: i64 = NOW - 3_600; // 오늘 시작(1시간 전으로 가정)
    const MONTH: i64 = NOW - 86_400 * 10;

    fn ev(ts_unix: i64, tokens: u64) -> UsageEvent {
        UsageEvent { ts_unix, tokens }
    }

    #[test]
    fn estimate_tokens_empty_and_minimum() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("a"), 1);
        assert_eq!(estimate_tokens(" "), 1);
    }

    #[test]
    fn estimate_tokens_ascii_conservative() {
        // 12자 ASCII: 흔한 4자/토큰이면 3, 보수적 3자/토큰이면 4.
        assert_eq!(estimate_tokens("abcdefghijkl"), 4);
        assert_eq!(estimate_tokens("abcd"), 2);
    }

    #[test]
    fn estimate_tokens_korean_one_per_char() {
        assert_eq!(estimate_tokens("안녕하세요"), 5);
        // 한글 3자 + ASCII 3자(1토큰) + 공백 1자(1토큰)
        assert_eq!(estimate_tokens("안녕하 abc"), 3 + 1 + 1);
        assert_eq!(estimate_request_tokens("안녕", 4096), 4098);
    }

    #[test]
    fn summarize_minute_window_boundary() {
        let events = vec![
            ev(NOW - 60, 100), // 정확히 60초 전: 제외
            ev(NOW - 59, 10),  // 포함
            ev(NOW, 20),       // 포함
            ev(NOW + 30, 40),  // 미래(시계 오차): 보수적 포함
            ev(NOW - 3_600, 999),
        ];
        let usage = summarize(&events, NOW, TODAY, MONTH);
        assert_eq!(usage.rpm_used, 3);
        assert_eq!(usage.tpm_used, 70);
    }

    #[test]
    fn summarize_day_and_month_boundaries() {
        let events = vec![
            ev(MONTH - 1, 5),  // 지난달: 전부 제외
            ev(MONTH, 10),     // 이번 달 경계: 월간만 포함
            ev(TODAY - 1, 20), // 어제(이번 달): 월간만 포함
            ev(TODAY, 30),     // 오늘 경계: 오늘+월간 포함
        ];
        let usage = summarize(&events, NOW, TODAY, MONTH);
        assert_eq!(usage.rpd_used, 1);
        assert_eq!(usage.monthly_requests_used, 3);
        assert_eq!(usage.monthly_tokens_used, 60);
    }

    #[test]
    fn precheck_allow_when_under_80_percent() {
        let limits = QuotaLimits {
            rpm: Some(10),
            rpd: Some(100),
            tpm: Some(10_000),
            ..QuotaLimits::default()
        };
        let usage = QuotaUsage {
            rpm_used: 1,
            rpd_used: 10,
            tpm_used: 100,
            ..Default::default()
        };
        assert_eq!(precheck(&limits, &usage, 500), Precheck::Allow);
    }

    #[test]
    fn precheck_warn_at_exactly_80_percent() {
        let limits = QuotaLimits {
            rpd: Some(10),
            ..Default::default()
        };
        // 사용 7 + 이번 1 = 8 = 한도 10의 정확히 80% → 경고(차단 아님).
        let usage = QuotaUsage {
            rpd_used: 7,
            ..Default::default()
        };
        match precheck(&limits, &usage, 0) {
            Precheck::Warn80 { metrics } => {
                assert_eq!(metrics.len(), 1);
                assert_eq!(metrics[0].projected, 8);
                assert!((metrics[0].percent - 80.0).abs() < f64::EPSILON);
            }
            other => panic!("Warn80 기대, 실제: {other:?}"),
        }
        // 79% 이하는 허용.
        let usage = QuotaUsage {
            rpd_used: 6,
            ..Default::default()
        };
        assert_eq!(precheck(&limits, &usage, 0), Precheck::Allow);
    }

    #[test]
    fn precheck_projected_equal_to_limit_is_warn_not_block() {
        let limits = QuotaLimits {
            rpm: Some(5),
            ..Default::default()
        };
        let usage = QuotaUsage {
            rpm_used: 4,
            ..Default::default()
        };
        let result = precheck(&limits, &usage, 0);
        assert!(result.is_allowed());
        assert!(matches!(result, Precheck::Warn80 { .. }));
    }

    #[test]
    fn precheck_block_rpm_and_rpd() {
        let limits = QuotaLimits {
            rpm: Some(5),
            rpd: Some(100),
            ..Default::default()
        };
        let usage = QuotaUsage {
            rpm_used: 5,
            ..Default::default()
        };
        match precheck(&limits, &usage, 0) {
            Precheck::Block {
                reason, message, ..
            } => {
                assert_eq!(reason, BlockReason::Rpm);
                assert!(message.contains("RPM"), "{message}");
            }
            other => panic!("Block 기대, 실제: {other:?}"),
        }

        let limits = QuotaLimits {
            rpd: Some(20),
            ..Default::default()
        };
        let usage = QuotaUsage {
            rpd_used: 20,
            ..Default::default()
        };
        assert!(matches!(
            precheck(&limits, &usage, 0),
            Precheck::Block {
                reason: BlockReason::Rpd,
                ..
            }
        ));
    }

    #[test]
    fn precheck_block_tpm_counts_pending_tokens() {
        let limits = QuotaLimits {
            tpm: Some(1_000),
            ..Default::default()
        };
        let usage = QuotaUsage {
            tpm_used: 900,
            ..Default::default()
        };
        // 예상 토큰 100이면 정확히 한도(경고), 101이면 초과(차단).
        assert!(matches!(
            precheck(&limits, &usage, 100),
            Precheck::Warn80 { .. }
        ));
        assert!(matches!(
            precheck(&limits, &usage, 101),
            Precheck::Block {
                reason: BlockReason::Tpm,
                ..
            }
        ));
    }

    #[test]
    fn precheck_block_monthly_requests_and_tokens() {
        let limits = QuotaLimits {
            monthly_requests: Some(1_000),
            monthly_tokens: Some(1_000_000),
            ..Default::default()
        };
        let usage = QuotaUsage {
            monthly_requests_used: 1_000,
            ..Default::default()
        };
        assert!(matches!(
            precheck(&limits, &usage, 0),
            Precheck::Block {
                reason: BlockReason::MonthlyRequests,
                ..
            }
        ));
        let usage = QuotaUsage {
            monthly_tokens_used: 999_999,
            ..Default::default()
        };
        assert!(matches!(
            precheck(&limits, &usage, 2),
            Precheck::Block {
                reason: BlockReason::MonthlyTokens,
                ..
            }
        ));
    }

    #[test]
    fn precheck_none_limits_ignored_and_zero_limit_blocks() {
        let usage = QuotaUsage {
            rpm_used: 999_999,
            rpd_used: 999_999,
            tpm_used: 999_999,
            tpd_used: 999_999,
            monthly_requests_used: 999_999,
            monthly_tokens_used: 999_999,
        };
        assert_eq!(
            precheck(&QuotaLimits::default(), &usage, 999_999),
            Precheck::Allow
        );
        let limits = QuotaLimits {
            rpm: Some(0),
            ..Default::default()
        };
        assert!(precheck(&limits, &QuotaUsage::default(), 0).is_blocked());
    }

    #[test]
    fn precheck_events_end_to_end() {
        let limits = QuotaLimits {
            rpm: Some(2),
            ..Default::default()
        };
        let events = vec![ev(NOW - 10, 10), ev(NOW - 20, 10), ev(NOW - 120, 10)];
        // 최근 60초 2건 + 이번 1건 = 3 > 2 → 차단.
        assert!(precheck_events(&limits, &events, NOW, TODAY, MONTH, 10).is_blocked());
        // 61초 뒤에는 창에서 빠져 허용.
        assert!(precheck_events(&limits, &events, NOW + 61, TODAY, MONTH, 10).is_allowed());
    }
    #[test]
    fn precheck_block_tpd_counts_daily_tokens() {
        let limits = QuotaLimits {
            tpd: Some(10_000),
            ..Default::default()
        };
        let events = vec![ev(TODAY + 10, 6_000), ev(TODAY - 10, 9_999)];
        let usage = summarize(&events, NOW, TODAY, MONTH);
        assert_eq!(usage.tpd_used, 6_000);
        assert!(matches!(
            precheck(&limits, &usage, 4_000),
            Precheck::Warn80 { .. }
        ));
        assert!(matches!(
            precheck(&limits, &usage, 4_001),
            Precheck::Block {
                reason: BlockReason::Tpd,
                ..
            }
        ));
    }

    #[test]
    fn pacific_boundary_uses_larger_usage() {
        // UTC 자정 직후: 태평양 기준으로는 아직 전날이라 어제 이벤트까지 센다.
        let utc_midnight = 1_700_006_400; // 86400의 배수
        let now = utc_midnight + 3600;
        let events = vec![ev(utc_midnight - 3600, 100), ev(utc_midnight + 60, 10)];
        let utc_only = summarize(&events, now, utc_midnight, MONTH);
        assert_eq!(utc_only.rpd_used, 1);
        let mut starts = vec![utc_midnight];
        starts.extend(pacific_day_starts(now));
        let merged = summarize_with_day_starts(&events, now, &starts, MONTH);
        assert_eq!(merged.rpd_used, 2, "양쪽 경계 중 큰 사용량");
        assert_eq!(merged.tpd_used, 110);
        assert_eq!(day_start_for_offset(now, 0), utc_midnight);
    }
}
