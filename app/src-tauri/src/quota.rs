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
//!   초기화 시각 미확인 업체는 달력일과 최근 24시간(롤링) 중 큰 쪽을,
//!   월간은 달력월과 최근 31일(롤링) 중 큰 쪽을 써서 경계 전후
//!   2배 버스트를 막는다(`summarize_windows`).
//! - 누적 토큰: 보관 중인 전체 이벤트 합(체험 크레딧 풀 자체 상한용).
//! - 확정 계수: 업체 usage 실측이 있으면 max(실측, 추정), 없으면 출력
//!   예약을 환불하지 않고 유지한다(`confirmed_tokens`). 추론 토큰이
//!   보이는 출력에 없어도 usage 총합으로 잡히게 하기 위함이다.
//! - 사전검사는 "이번 요청 1건 + 예상 토큰"을 더한 예상 사용량으로 본다.
//!   예상 사용량 > 한도면 차단, 한도의 80% 이상이면 경고, 그 외 허용.
//!   한도가 `None`이면 그 항목은 검사하지 않고, 한도 0은 항상 차단이다.

/// 미래 시각 허용 오차(초, CZ2 결함3). 이보다 먼 미래 행은 PC 시계가
/// 미래로 틀어진 동안 기록된 행으로 보고 분·일·월 창에서는 제외한다
/// (누적 토큰에는 보수적으로 포함). 제외하지 않으면 시계를 바로잡은
/// 뒤에도 그 행이 실제 시각에 닿을 때까지(수년일 수 있다) 모든 창에
/// 계속 세어져 업체가 영구히 막힌다. 시작 시 정규화(db)가 먼 미래
/// 행을 현재 시각으로 당겨 다시 세므로, 제외는 실행 중 시계가
/// 바로잡힌 경우의 다리 역할이다.
pub const MAX_FUTURE_SKEW_SECS: i64 = 48 * 3600;

/// 사용 이벤트 1건. `tokens`는 실제 사용량 또는 추정값(호출자 결정).
/// 이벤트에 모델 차원이 없어 집계는 업체 합산이다. 공식 한도가 모델별인
/// 업체(SambaNova)는 같은 수치를 업체 합산 상한으로 보수적으로 적용한다
/// (모델별 한도보다 먼저 차단될 수 있으나 과금 위험 방향은 아니다).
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
    /// 일당 Neurons(Cloudflare). 토큰과 단위가 달라 Neurons 자체는
    /// 측정·차단하지 않고 화면 경고·표시용으로만 쓴다. 대신 자체 상한
    /// (rpd·tpm·tpd 토큰 프록시)이 무차단 구간을 막는다.
    pub neurons_per_day: Option<u64>,
    /// 월간 요청 수.
    pub monthly_requests: Option<u64>,
    /// 월간 토큰 수.
    pub monthly_tokens: Option<u64>,
    /// 누적 토큰 수(보관 기간 전체 합). 체험 크레딧 풀처럼 일·월
    /// 경계로 리셋되지 않는 소모를 자체 상한으로 묶을 때 쓴다.
    pub cumulative_tokens: Option<u64>,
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
    pub cumulative_tokens_used: u64,
}

/// DB 집계 SQL이 돌려주는 창별 합(BA2). 이벤트 전량을 메모리에
/// 적재하지 않고, 일간 경계 후보 4개(UTC 자정·태평양 자정·태평양
/// 자정 사본·최근 24시간 롤링)의 (요청 수, 토큰 수)를 한 번에 받아
/// 업체 초기화 기준에 맞는 경계만 골라 큰 쪽을 적용한다. 월간은
/// 달력월과 최근 31일 롤링 중 큰 쪽, 누적은 보관 전체 합이 이미
/// 반영돼 있다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsageSums {
    pub rpm_used: u64,
    pub tpm_used: u64,
    /// `day_boundaries` 순서와 같은 일간 창별 (요청 수, 토큰 수).
    pub day_windows: Vec<(u64, u64)>,
    pub monthly_requests_used: u64,
    pub monthly_tokens_used: u64,
    pub cumulative_tokens_used: u64,
}

impl UsageSums {
    /// 초기화 기준에 맞는 일간 경계만 골라 `summarize_windows`와
    /// 같은 판정값으로 바꾼다.
    pub fn to_quota_usage(&self, reset: ResetKind) -> QuotaUsage {
        let mut rpd_used = 0;
        let mut tpd_used = 0;
        for &index in day_boundary_indices(reset) {
            if let Some(&(requests, tokens)) = self.day_windows.get(index) {
                rpd_used = rpd_used.max(requests);
                tpd_used = tpd_used.max(tokens);
            }
        }
        QuotaUsage {
            rpm_used: self.rpm_used,
            rpd_used,
            tpm_used: self.tpm_used,
            tpd_used,
            monthly_requests_used: self.monthly_requests_used,
            monthly_tokens_used: self.monthly_tokens_used,
            cumulative_tokens_used: self.cumulative_tokens_used,
        }
    }
}

/// 일간 경계 후보 4개: [UTC 자정, 태평양 자정, 태평양 자정 사본,
/// 최근 24시간 롤링 시작]. 집계 SQL은 이 순서로 창을 계산한다.
/// 태평양 경계는 서머타임까지 반영한 실제 자정 1개다(BC2). 옛
/// 방식(UTC·UTC-8·UTC-7 중 큰 사용량)은 초기화 뒤에도 전날 사용량을
/// UTC 자정까지 계속 세어 태평양 초기화 업체의 재사용이 최대
/// 하루 가까이 늦어졌다. 사본 칸은 집계 열 개수를 유지하기 위한
/// 것으로 같은 값이라 판정은 바뀌지 않는다.
pub fn day_boundaries(now_unix: i64, utc_day_start_unix: i64) -> [i64; 4] {
    let pacific = pacific_day_start(now_unix);
    [
        utc_day_start_unix,
        pacific,
        pacific,
        now_unix.saturating_sub(86_400),
    ]
}

/// 초기화 기준별로 적용할 `day_boundaries` 인덱스.
/// `summarize_windows`의 경계 선택과 같은 기준이다.
pub fn day_boundary_indices(reset: ResetKind) -> &'static [usize] {
    match reset {
        ResetKind::UtcMidnight => &[0],
        // 태평양 초기화 업체는 태평양 자정 경계만 본다. UTC 자정을
        // 겹치면 초기화 뒤에도 전날 사용량이 남아 재사용이 늦어진다.
        ResetKind::PacificMidnight => &[1],
        // 초기화 미확인·월간 초기화 업체는 일간 경계가 확인되지 않아
        // 최근 24시간 롤링 창을 겹친다(경계 포함 보수 판정).
        ResetKind::Unknown | ResetKind::Monthly => &[0, 3],
    }
}

/// 업체 초기화 기준. 미확인(None/기타)은 보수적으로 롤링 창을 겹친다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResetKind {
    UtcMidnight,
    PacificMidnight,
    Monthly,
    #[default]
    Unknown,
}

impl ResetKind {
    pub fn from_manifest(reset: &str) -> Self {
        match reset {
            "utc-midnight" => ResetKind::UtcMidnight,
            "pacific-midnight" => ResetKind::PacificMidnight,
            "monthly" => ResetKind::Monthly,
            _ => ResetKind::Unknown,
        }
    }

    /// 화면 전달용 코드(매니페스트 reset 표기와 같은 값, 미확인은 none).
    pub fn as_str(self) -> &'static str {
        match self {
            ResetKind::UtcMidnight => "utc-midnight",
            ResetKind::PacificMidnight => "pacific-midnight",
            ResetKind::Monthly => "monthly",
            ResetKind::Unknown => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricKind {
    Rpm,
    Rpd,
    Tpm,
    Tpd,
    MonthlyRequests,
    MonthlyTokens,
    CumulativeTokens,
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
            MetricKind::CumulativeTokens => "누적 토큰 수(체험 자체 상한)",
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
    CumulativeTokens,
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
            BlockReason::CumulativeTokens => MetricKind::CumulativeTokens,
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
            MetricKind::CumulativeTokens => BlockReason::CumulativeTokens,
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
/// - ASCII 영문자: 3자 = 1토큰(올림). 흔한 4자/토큰보다 보수적이다.
/// - ASCII 숫자: 2자 = 1토큰(올림). 숫자·UUID·해시처럼 숫자 밀집
///   구간은 영문자보다 토큰 밀도가 높아 따로 무겁게 잡는다.
/// - ASCII 구두점·기호: 1자 = 1토큰. JSON·코드의 괄호·따옴표·콜론은
///   실제 토크나이저에서도 대체로 개별 토큰이라 일괄 3자/토큰이면
///   과소 추정된다.
/// - 공백·줄바꿈: 4자 = 1토큰(올림)
/// - 그 외 문자(이모지 등): 1자 = 2토큰(과대 방향 유지)
/// - 단어 하한: 공백으로 나뉜 단어마다 최소 1토큰. 단문·반복 짧은
///   단어("a a a", "hi hi hi")는 전역 합산 나눗셈이면 단어당 1토큰
///   아래로 과소 추정돼 사전검사를 통과할 수 있다(DG2 결함4).
///   영문자·숫자 올림도 단어 단위로 끊어 짧은 단어가 서로 합쳐져
///   할인되지 않게 한다.
///   빈 문자열은 0, 비어 있지 않으면 최소 1.
pub fn estimate_tokens(text: &str) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let mut space: u64 = 0;
    let mut words: u64 = 0;
    let mut word_total: u64 = 0;
    for word in text.split_whitespace() {
        words += 1;
        let mut wide: u64 = 0;
        let mut letters: u64 = 0;
        let mut digits: u64 = 0;
        let mut punct: u64 = 0;
        let mut other: u64 = 0;
        for ch in word.chars() {
            if ch.is_ascii_alphabetic() {
                letters += 1;
            } else if ch.is_ascii_digit() {
                digits += 1;
            } else if ch.is_ascii() {
                punct += 1;
            } else if is_wide(ch) {
                wide += 1;
            } else {
                other += 1;
            }
        }
        // 단어마다 최소 1토큰, 영문자·숫자 올림은 단어 단위(DG2 결함4).
        word_total += (wide + letters.div_ceil(3) + digits.div_ceil(2) + punct + other * 2).max(1);
    }
    space += text.chars().filter(|ch| ch.is_whitespace()).count() as u64;
    let total = word_total.max(words) + space.div_ceil(4);
    total.max(1)
}

/// 메시지 1건당 고정 오버헤드 토큰(role·구분자·템플릿 몫 보수값).
pub const MESSAGE_OVERHEAD_TOKENS: u64 = 8;

/// 입력 추정: 본문 추정 + 메시지 수 × 고정 오버헤드.
pub fn estimate_input_tokens(text: &str, message_count: usize) -> u64 {
    estimate_tokens(text)
        .saturating_add((message_count as u64).saturating_mul(MESSAGE_OVERHEAD_TOKENS))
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

/// 업체 응답 usage 실측 1건. 총합은 파싱 시점에 확정한다
/// (total 필드, 입력+출력, 추론 토큰 포함 후보 중 큰 쪽).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageReport {
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub total_tokens: u64,
}

/// usage 수치가 비정상적으로 커도 계수가 폭주하지 않게 자르는 상한.
/// 자르는 방향은 과소 계수라 상한을 크게 잡는다(호출 1건 기준).
const MAX_REPORTED_TOKENS: u64 = 100_000_000;

fn usage_number(value: Option<&serde_json::Value>) -> Option<u64> {
    let value = value?;
    if let Some(n) = value.as_u64() {
        return Some(n.min(MAX_REPORTED_TOKENS));
    }
    // 일부 업체는 소수·문자열로 준다. 올림해 보수적으로 잡는다.
    if let Some(f) = value.as_f64() {
        if f.is_finite() && f > 0.0 {
            return Some((f.ceil() as u64).min(MAX_REPORTED_TOKENS));
        }
        return None;
    }
    value
        .as_str()
        .and_then(|t| t.trim().parse::<u64>().ok())
        .map(|n| n.min(MAX_REPORTED_TOKENS))
}

fn usage_report(
    prompt: Option<u64>,
    completion: Option<u64>,
    total: Option<u64>,
    reasoning: Option<u64>,
) -> Option<UsageReport> {
    // 추론 토큰이 completion에 포함되는지 업체마다 달라, 포함·별도
    // 양쪽 후보 중 큰 쪽을 쓴다(과대 계수는 보수 방향이다).
    let mut candidates: Vec<u64> = Vec::new();
    if let Some(total) = total {
        candidates.push(total);
    }
    if let (Some(p), Some(c)) = (prompt, completion) {
        candidates.push(p.saturating_add(c));
        if let Some(r) = reasoning {
            candidates.push(p.saturating_add(c).saturating_add(r));
        }
    } else if let Some(r) = reasoning {
        if let Some(p) = prompt {
            candidates.push(p.saturating_add(r));
        }
    }
    let total_tokens = candidates.into_iter().max()?;
    if total_tokens == 0 {
        return None;
    }
    Some(UsageReport {
        prompt_tokens: prompt,
        completion_tokens: completion,
        total_tokens,
    })
}

/// 응답 JSON(또는 SSE 청크)에서 usage 실측을 뽑는다. 업체별 형태:
/// - OpenAI 호환: `usage.{prompt,completion,total}_tokens`
///   (+ `completion_tokens_details.reasoning_tokens`,
///   `usage.reasoning_tokens`)
/// - 입력/출력 표기: `usage.{input,output}_tokens`
/// - Cohere v2: `usage.billed_units.{input,output}_tokens`,
///   `usage.tokens.{input,output}_tokens` 중 큰 쪽
/// - Cloudflare 등 중첩: `result.usage.*`
/// - Gemini 원형: `usageMetadata.{promptTokenCount,
///   candidatesTokenCount,thoughtsTokenCount,totalTokenCount}`.
///
/// usage가 없거나 0뿐이면 None이다(호출 쪽이 예약 유지로 폴백).
pub fn parse_usage(root: &serde_json::Value) -> Option<UsageReport> {
    let mut reports: Vec<UsageReport> = Vec::new();
    for usage in [
        root.get("usage"),
        root.pointer("/result/usage"),
        root.pointer("/message/usage"),
    ]
    .into_iter()
    .flatten()
    {
        let prompt = usage_number(usage.get("prompt_tokens"))
            .or_else(|| usage_number(usage.get("input_tokens")));
        let completion = usage_number(usage.get("completion_tokens"))
            .or_else(|| usage_number(usage.get("output_tokens")));
        let reasoning = usage_number(usage.get("reasoning_tokens"))
            .or_else(|| usage_number(usage.pointer("/completion_tokens_details/reasoning_tokens")))
            .or_else(|| usage_number(usage.pointer("/output_tokens_details/reasoning_tokens")));
        if let Some(report) = usage_report(
            prompt,
            completion,
            usage_number(usage.get("total_tokens")),
            reasoning,
        ) {
            reports.push(report);
        }
        // Cohere: billed_units(과금 단위)와 tokens(실토큰) 중 큰 쪽.
        for key in ["billed_units", "tokens"] {
            if let Some(units) = usage.get(key) {
                if let Some(report) = usage_report(
                    usage_number(units.get("input_tokens")),
                    usage_number(units.get("output_tokens")),
                    usage_number(units.get("total_tokens")),
                    None,
                ) {
                    reports.push(report);
                }
            }
        }
    }
    if let Some(meta) = root.get("usageMetadata") {
        if let Some(report) = usage_report(
            usage_number(meta.get("promptTokenCount")),
            usage_number(meta.get("candidatesTokenCount")),
            usage_number(meta.get("totalTokenCount")),
            usage_number(meta.get("thoughtsTokenCount")),
        ) {
            reports.push(report);
        }
    }
    reports.into_iter().max_by_key(|r| r.total_tokens)
}

/// 성공 확정 계수. usage 실측이 있으면 max(실측, 입력+보이는 출력
/// 추정)이고, 없으면 출력 예약을 환불하지 않고 입력+예약 전액을
/// 유지한다(추론 토큰 미계수 방지 보수 폴백).
pub fn confirmed_tokens(
    input_est: u64,
    visible_output_est: u64,
    reserved_output: u64,
    usage: Option<UsageReport>,
) -> u64 {
    match usage {
        Some(report) => report
            .total_tokens
            .max(input_est.saturating_add(visible_output_est)),
        None => input_est.saturating_add(reserved_output.max(visible_output_est)),
    }
}

/// 실패 확정 계수. 전송 전 확정 실패(연결 거부·DNS·401 등 접수 전)는
/// 입력 추정만 남기고 출력 예약을 환불한다. 전송 후 실패(타임아웃·
/// 빈 답변·429·상한 초과 등)는 예약 유지가 기본이라
/// max(입력+수신 추정, 입력+예약)이며, usage 실측이 있으면 그쪽과도
/// 큰 쪽을 쓴다.
pub fn failure_tokens(
    input_est: u64,
    received_est: u64,
    reserved_output: u64,
    sent: bool,
    usage: Option<UsageReport>,
) -> u64 {
    if !sent {
        return match usage {
            Some(report) => report.total_tokens.max(input_est),
            None => input_est,
        };
    }
    let kept = input_est.saturating_add(reserved_output.max(received_est));
    match usage {
        Some(report) => report.total_tokens.max(kept),
        None => kept,
    }
}

/// 이벤트들을 현재 사용량으로 집계한다.
pub fn summarize(
    events: &[UsageEvent],
    now_unix: i64,
    today_start_unix: i64,
    month_start_unix: i64,
) -> QuotaUsage {
    let mut usage = QuotaUsage::default();
    let future_cap = now_unix.saturating_add(MAX_FUTURE_SKEW_SECS);
    for event in events {
        // 먼 미래 행은 창 집계에서 제외한다(CZ2 결함3, 상수 주석 참조).
        let in_windows = event.ts_unix <= future_cap;
        if in_windows && event.ts_unix > now_unix.saturating_sub(60) {
            usage.rpm_used = usage.rpm_used.saturating_add(1);
            usage.tpm_used = usage.tpm_used.saturating_add(event.tokens);
        }
        if in_windows && event.ts_unix >= today_start_unix {
            usage.rpd_used = usage.rpd_used.saturating_add(1);
            usage.tpd_used = usage.tpd_used.saturating_add(event.tokens);
        }
        if in_windows && event.ts_unix >= month_start_unix {
            usage.monthly_requests_used = usage.monthly_requests_used.saturating_add(1);
            usage.monthly_tokens_used = usage.monthly_tokens_used.saturating_add(event.tokens);
        }
        usage.cumulative_tokens_used = usage.cumulative_tokens_used.saturating_add(event.tokens);
    }
    usage
}

/// 초기화 기준을 반영한 집계. 일간은 기준별 경계와 (미확인·월간
/// 업체는) 최근 24시간 롤링 중 큰 쪽, 월간은 달력월과 최근 31일
/// 롤링 중 큰 쪽을 쓴다. 경계 직전·직후로 나눠 2배를 쓰는 버스트를
/// 막기 위한 보수 판정이며, 표시 사용량도 같은 기준이다.
pub fn summarize_windows(
    events: &[UsageEvent],
    now_unix: i64,
    utc_day_start_unix: i64,
    month_start_unix: i64,
    reset: ResetKind,
) -> QuotaUsage {
    let boundaries = day_boundaries(now_unix, utc_day_start_unix);
    let day_starts: Vec<i64> = day_boundary_indices(reset)
        .iter()
        .map(|&index| boundaries[index])
        .collect();
    let mut usage = summarize_with_day_starts(events, now_unix, &day_starts, month_start_unix);
    // 월간: 달력월과 최근 31일 롤링 중 큰 쪽(월 경계 버스트 방지).
    let rolling_month_start = now_unix.saturating_sub(31 * 86_400);
    let rolling = summarize(events, now_unix, utc_day_start_unix, rolling_month_start);
    usage.monthly_requests_used = usage
        .monthly_requests_used
        .max(rolling.monthly_requests_used);
    usage.monthly_tokens_used = usage.monthly_tokens_used.max(rolling.monthly_tokens_used);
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

/// 고정 UTC 오프셋 기준 오늘 시작(unix 초).
pub fn day_start_for_offset(now_unix: i64, offset_secs: i64) -> i64 {
    (now_unix + offset_secs).div_euclid(86_400) * 86_400 - offset_secs
}

/// 그레고리력 날짜 → 1970-01-01부터의 일수(Howard Hinnant 알고리즘).
/// 시간대 라이브러리 없이 태평양 서머타임 경계를 계산하기 위한 것이다.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 일수 → (연, 월, 일). `days_from_civil`의 역변환이다.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { y + 1 } else { y }, month, day)
}

/// 해당 연도·월의 n번째 일요일 날짜(일). 1970-01-01은 목요일이라
/// 일수 % 7 == 3인 날이 일요일이다.
fn nth_sunday(year: i64, month: u32, n: i64) -> u32 {
    let first = days_from_civil(year, month, 1);
    let first_sunday = 1 + (3 - first).rem_euclid(7);
    (first_sunday + (n - 1) * 7) as u32
}

/// 태평양 시간 오프셋(초). 미국 서머타임 규칙: 3월 둘째 일요일
/// 02:00 현지(표준시 UTC-8 → 10:00 UTC)부터 11월 첫째 일요일
/// 02:00 현지(서머타임 UTC-7 → 09:00 UTC)까지 UTC-7, 그 외 UTC-8.
pub fn pacific_offset_secs(now_unix: i64) -> i64 {
    let (year, _, _) = civil_from_days(now_unix.div_euclid(86_400));
    let dst_start = days_from_civil(year, 3, nth_sunday(year, 3, 2)) * 86_400 + 10 * 3600;
    let dst_end = days_from_civil(year, 11, nth_sunday(year, 11, 1)) * 86_400 + 9 * 3600;
    if (dst_start..dst_end).contains(&now_unix) {
        -7 * 3600
    } else {
        -8 * 3600
    }
}

/// 태평양 자정 경계(서머타임 반영, BC2·CZ2 결함2). 지금 오프셋으로
/// 태평양 현지 날짜를 구하고, 그 날짜 자정의 UTC 시각 후보 2개
/// (표준시·서머타임) 중 자정 시점 오프셋과 일치하는 쪽을 고른다.
/// 옛 반복 계산은 가을 전환일 마지막 1시간(표준시 23시대)에 후보가
/// 두 값 사이를 오가며 +1시간 어긋난 경계에서 멈췄다(독립 재계산
/// 61,368표본 중 7건). 전환은 새벽 2시라 자정 오프셋은 항상 하나로
/// 정해진다(봄 전환일 자정은 표준시, 가을 전환일 자정은 서머타임).
pub fn pacific_day_start(now_unix: i64) -> i64 {
    let local_days = (now_unix + pacific_offset_secs(now_unix)).div_euclid(86_400);
    for offset in [-7 * 3600, -8 * 3600] {
        let candidate = local_days * 86_400 - offset;
        if pacific_offset_secs(candidate) == offset {
            return candidate;
        }
    }
    // 자정 전환 규칙으로 바뀌지 않는 한 닿지 않는다. 닿으면 지금
    // 오프셋 기준 경계로 폴백한다(보수·단순).
    day_start_for_offset(now_unix, pacific_offset_secs(now_unix))
}

/// 다음 초기화 경계(unix 초, CQ2). 확정 기준이 있는 업체만 값을
/// 돌려주고 미확인(Unknown)은 None이다(화면은 "미확인"으로 표시).
/// 월간은 달력월(UTC) 다음 달 1일 경계이며, 실제 판정은 최근 31일
/// 롤링과 큰 쪽이라 그 시각에 바로 풀린다고 단정할 수 없다(화면 고지).
pub fn next_reset_at(reset: ResetKind, now_unix: i64) -> Option<i64> {
    match reset {
        ResetKind::UtcMidnight => Some(day_start_for_offset(now_unix, 0) + 86_400),
        ResetKind::PacificMidnight => {
            // 서머타임 전환일 하루는 23·25시간이라 시작+25시간 지점의
            // 태평양 자정이 다음 경계다(전환일에도 어긋나지 않음).
            Some(pacific_day_start(pacific_day_start(now_unix) + 90_000))
        }
        ResetKind::Monthly => {
            let (year, month, _) = civil_from_days(now_unix.div_euclid(86_400));
            let (next_year, next_month) = if month == 12 {
                (year + 1, 1)
            } else {
                (year, month + 1)
            };
            Some(days_from_civil(next_year, next_month, 1) * 86_400)
        }
        ResetKind::Unknown => None,
    }
}

/// 집계된 사용량으로 사전검사한다. `pending_tokens`는 이번 요청의 예상 토큰.
pub fn precheck(limits: &QuotaLimits, usage: &QuotaUsage, pending_tokens: u64) -> Precheck {
    // 검사 순서 고정: rpm → rpd → tpm → tpd → 월간 요청 → 월간 토큰 → 누적 토큰.
    // neurons_per_day 자체는 단위가 달라 차단하지 않으며, 자체 상한
    // (rpd·tpm·tpd 프록시)이 무차단 구간을 막는다.
    let rows: [(MetricKind, Option<u64>, u64); 7] = [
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
        (
            MetricKind::CumulativeTokens,
            limits.cumulative_tokens,
            usage.cumulative_tokens_used.saturating_add(pending_tokens),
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
    fn estimate_tokens_short_repeated_words_not_underestimated_dg2() {
        // DG2 결함4: 반복 짧은 단어는 단어당 최소 1토큰 + 공백 몫.
        // "a a a a a" = 단어 5 + 공백 4/4=1 → 6 (옛 전역 합산 3).
        assert_eq!(estimate_tokens("a a a a a"), 6);
        // "hi hi hi" = 단어 3 + 공백 2/4=1 → 4 (옛 전역 합산 3).
        assert_eq!(estimate_tokens("hi hi hi"), 4);
        // 짧은 단어가 길게 반복돼도 단어 수 아래로 내려가지 않는다.
        let repeated = "ok ".repeat(100);
        assert!(estimate_tokens(repeated.trim()) >= 100);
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
            cumulative_tokens_used: 999_999,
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
        let starts = vec![pacific_day_start(now)];
        let merged = summarize_with_day_starts(&events, now, &starts, MONTH);
        assert_eq!(merged.rpd_used, 2, "태평양 경계 기준 사용량");
        assert_eq!(merged.tpd_used, 110);
        assert_eq!(day_start_for_offset(now, 0), utc_midnight);
    }

    #[test]
    fn pacific_day_start_respects_dst_and_reset_not_delayed() {
        // 2026-01-15 12:00 UTC: 표준시(UTC-8), 태평양 자정은 08:00 UTC.
        let winter_noon_utc = days_from_civil(2026, 1, 15) * 86_400 + 12 * 3600;
        assert_eq!(pacific_offset_secs(winter_noon_utc), -8 * 3600);
        assert_eq!(
            pacific_day_start(winter_noon_utc),
            days_from_civil(2026, 1, 15) * 86_400 + 8 * 3600
        );
        // 2026-07-15 12:00 UTC: 서머타임(UTC-7), 태평양 자정은 07:00 UTC.
        let summer_noon_utc = days_from_civil(2026, 7, 15) * 86_400 + 12 * 3600;
        assert_eq!(pacific_offset_secs(summer_noon_utc), -7 * 3600);
        assert_eq!(
            pacific_day_start(summer_noon_utc),
            days_from_civil(2026, 7, 15) * 86_400 + 7 * 3600
        );
        // 초기화 지연 해소(BC2): 태평양 자정(겨울 08:00 UTC) 직후에는
        // 전날 사용량이 빠진다. 옛 UTC 경계 겹침에서는 UTC 자정까지
        // 전날 사용량이 계속 셈에 남았다.
        let just_after_reset = days_from_civil(2026, 1, 15) * 86_400 + 8 * 3600 + 60;
        let events = vec![
            ev(days_from_civil(2026, 1, 15) * 86_400 + 7 * 3600, 100), // 초기화 전
            ev(just_after_reset - 30, 10),                             // 초기화 후
        ];
        let usage = summarize_windows(
            &events,
            just_after_reset,
            days_from_civil(2026, 1, 15) * 86_400,
            MONTH,
            ResetKind::PacificMidnight,
        );
        assert_eq!(usage.rpd_used, 1, "초기화 뒤 전날 사용량은 제외");
        assert_eq!(usage.tpd_used, 10);
        // 봄 전환일(2026-03-08) 자정은 표준시 기준 08:00 UTC,
        // 가을 전환일(2026-11-01) 자정은 서머타임 기준 07:00 UTC다.
        let spring = days_from_civil(2026, 3, 8) * 86_400 + 12 * 3600;
        assert_eq!(
            pacific_day_start(spring),
            days_from_civil(2026, 3, 8) * 86_400 + 8 * 3600
        );
        let fall = days_from_civil(2026, 11, 1) * 86_400 + 12 * 3600;
        assert_eq!(
            pacific_day_start(fall),
            days_from_civil(2026, 11, 1) * 86_400 + 7 * 3600
        );
        // 전환 경계 자체: 2026-03-08 10:00 UTC부터 서머타임,
        // 2026-11-01 09:00 UTC부터 표준시다.
        assert_eq!(
            pacific_offset_secs(days_from_civil(2026, 3, 8) * 86_400 + 10 * 3600 - 1),
            -8 * 3600
        );
        assert_eq!(
            pacific_offset_secs(days_from_civil(2026, 3, 8) * 86_400 + 10 * 3600),
            -7 * 3600
        );
        assert_eq!(
            pacific_offset_secs(days_from_civil(2026, 11, 1) * 86_400 + 9 * 3600 - 1),
            -7 * 3600
        );
        assert_eq!(
            pacific_offset_secs(days_from_civil(2026, 11, 1) * 86_400 + 9 * 3600),
            -8 * 3600
        );
    }

    #[test]
    fn next_reset_at_confirmed_kinds_only() {
        // UTC 자정: 다음 날 00:00 UTC.
        let now = days_from_civil(2026, 12, 19) * 86_400 + 12 * 3600;
        assert_eq!(
            next_reset_at(ResetKind::UtcMidnight, now),
            Some(days_from_civil(2026, 12, 20) * 86_400)
        );
        // 태평양 자정(겨울 표준시): 다음 경계는 다음 날 08:00 UTC.
        assert_eq!(
            next_reset_at(ResetKind::PacificMidnight, now),
            Some(days_from_civil(2026, 12, 20) * 86_400 + 8 * 3600)
        );
        // 봄 전환일(23시간): 2026-03-08 자정 08:00 UTC 뒤 다음 자정은
        // 2026-03-09 07:00 UTC(서머타임)다.
        let spring = days_from_civil(2026, 3, 8) * 86_400 + 12 * 3600;
        assert_eq!(
            next_reset_at(ResetKind::PacificMidnight, spring),
            Some(days_from_civil(2026, 3, 9) * 86_400 + 7 * 3600)
        );
        // 가을 전환일(25시간): 2026-11-01 자정 07:00 UTC 뒤 다음 자정은
        // 2026-11-02 08:00 UTC(표준시)다.
        let fall = days_from_civil(2026, 11, 1) * 86_400 + 12 * 3600;
        assert_eq!(
            next_reset_at(ResetKind::PacificMidnight, fall),
            Some(days_from_civil(2026, 11, 2) * 86_400 + 8 * 3600)
        );
        // 월간: 다음 달 1일 00:00 UTC(연말 넘김 포함).
        assert_eq!(
            next_reset_at(ResetKind::Monthly, now),
            Some(days_from_civil(2027, 1, 1) * 86_400)
        );
        // 미확인은 단정하지 않는다.
        assert_eq!(next_reset_at(ResetKind::Unknown, now), None);
        assert_eq!(ResetKind::Unknown.as_str(), "none");
    }

    #[test]
    fn pacific_day_start_fall_transition_last_hour_cz2() {
        // CZ2 결함2: 가을 전환일(2026-11-01, 25시간) 마지막 1시간은
        // 표준시 23시대 = 다음 날 07:00~08:00 UTC다. 경계는 전환일
        // 자정(서머타임 기준 07:00 UTC)이어야 하고 +1시간이면 안 된다.
        let fall_midnight = days_from_civil(2026, 11, 1) * 86_400 + 7 * 3600;
        for minute in [0, 30, 59] {
            let now = days_from_civil(2026, 11, 2) * 86_400 + 7 * 3600 + minute * 60;
            assert_eq!(pacific_day_start(now), fall_midnight, "minute={minute}");
        }
        // 전환일·봄 전환일 전후를 시간 단위로 훑어 경계가 항상
        // start <= now < 다음 자정이고 자정 오프셋과 일치하는지 본다.
        for center in [
            days_from_civil(2026, 3, 8) * 86_400,
            days_from_civil(2026, 11, 1) * 86_400,
            days_from_civil(2026, 1, 15) * 86_400,
            days_from_civil(2026, 7, 15) * 86_400,
        ] {
            for hour in -72..72 {
                let now = center + hour * 3600 + 1234;
                let start = pacific_day_start(now);
                assert!(start <= now, "now={now} start={start}");
                assert!(
                    pacific_day_start(start + 90_000) > now,
                    "now={now} start={start} 다음 자정이 now보다 뒤여야 함"
                );
                // 경계는 태평양 현지 자정이다: 경계+오프셋이 하루 배수.
                assert_eq!((start + pacific_offset_secs(start)).rem_euclid(86_400), 0);
            }
        }
    }

    #[test]
    fn summarize_far_future_event_excluded_from_windows_cz2() {
        // CZ2 결함3: 먼 미래 행은 분·일·월 창에서 제외하고 누적에만
        // 센다. 허용 오차 안의 미래 행은 종전대로 보수적으로 센다.
        let events = vec![
            ev(NOW + MAX_FUTURE_SKEW_SECS, 10),
            ev(NOW + MAX_FUTURE_SKEW_SECS + 1, 100),
            ev(NOW + 10 * 365 * 86_400, 1000),
        ];
        let usage = summarize(&events, NOW, TODAY, MONTH);
        assert_eq!(usage.rpm_used, 1);
        assert_eq!(usage.rpd_used, 1);
        assert_eq!(usage.monthly_requests_used, 1);
        assert_eq!(usage.cumulative_tokens_used, 1110);
    }

    #[test]
    fn estimate_tokens_json_uuid_number_dense_not_underestimated() {
        // JSON: 구두점 1자=1토큰이라 짧은 JSON도 밀도 높게 잡힌다.
        // {"id":123456,"ok":true} 구두점 9 + 영문 8/3=3 + 숫자 6/2=3.
        assert_eq!(estimate_tokens(r#"{"id":123456,"ok":true}"#), 9 + 3 + 3);
        // UUID: 하이픈 4 + 영문/숫자 혼합. 옛 일괄 3자/토큰(12)보다 크다.
        let uuid = estimate_tokens("550e8400-e29b-41d4-a716-446655440000");
        assert!(uuid > 12, "uuid 추정 {uuid}");
        // 숫자 밀집: 20자리 숫자는 10토큰(옛 방식 7)보다 크게 잡힌다.
        assert_eq!(estimate_tokens("12345678901234567890"), 10);
        // 메시지 오버헤드: 메시지 수만큼 고정분이 붙는다.
        assert_eq!(
            estimate_input_tokens("안녕", 3),
            2 + 3 * MESSAGE_OVERHEAD_TOKENS
        );
    }

    #[test]
    fn parse_usage_openai_includes_reasoning_total() {
        // 추론 토큰이 보이는 출력 밖에 있어도 total로 잡힌다.
        let v = serde_json::json!({"usage": {
            "prompt_tokens": 100, "completion_tokens": 4000, "total_tokens": 4100,
            "completion_tokens_details": {"reasoning_tokens": 3900}
        }});
        let report = parse_usage(&v).unwrap();
        assert_eq!(report.total_tokens, 100 + 4000 + 3900);
        // total만 있어도 쓴다.
        let v = serde_json::json!({"usage": {"total_tokens": 777}});
        assert_eq!(parse_usage(&v).unwrap().total_tokens, 777);
        // usage 없음·0은 None(예약 유지 폴백 대상).
        assert_eq!(parse_usage(&serde_json::json!({})), None);
        assert_eq!(
            parse_usage(&serde_json::json!({"usage": {"total_tokens": 0}})),
            None
        );
    }

    #[test]
    fn parse_usage_cohere_billed_units_and_gemini_metadata() {
        let v = serde_json::json!({"usage": {
            "billed_units": {"input_tokens": 50, "output_tokens": 60},
            "tokens": {"input_tokens": 40, "output_tokens": 55}
        }});
        assert_eq!(parse_usage(&v).unwrap().total_tokens, 110);
        let v = serde_json::json!({"usageMetadata": {
            "promptTokenCount": 10, "candidatesTokenCount": 20,
            "thoughtsTokenCount": 300, "totalTokenCount": 330
        }});
        assert_eq!(parse_usage(&v).unwrap().total_tokens, 330);
        // 중첩 result.usage(Cloudflare 형태)와 input/output 표기.
        let v = serde_json::json!({"result": {"usage": {
            "input_tokens": 7, "output_tokens": 8
        }}});
        assert_eq!(parse_usage(&v).unwrap().total_tokens, 15);
    }

    #[test]
    fn confirmed_and_failure_tokens_keep_reservation_without_usage() {
        // usage 없음: 짧은 답변이어도 출력 예약 4096을 환불하지 않는다.
        assert_eq!(confirmed_tokens(100, 10, 4096, None), 4196);
        // usage 실측이 추정보다 크면 실측, 작으면 추정 쪽 큰 값.
        let report = UsageReport {
            prompt_tokens: Some(100),
            completion_tokens: Some(4000),
            total_tokens: 4100,
        };
        assert_eq!(confirmed_tokens(100, 10, 4096, Some(report)), 4100);
        assert_eq!(confirmed_tokens(5000, 10, 4096, Some(report)), 5010);
        // 전송 후 실패: 예약 유지. 전송 전 확정 실패: 입력만.
        assert_eq!(failure_tokens(100, 0, 4096, true, None), 4196);
        assert_eq!(failure_tokens(100, 5000, 4096, true, None), 5100);
        assert_eq!(failure_tokens(100, 0, 4096, false, None), 100);
        assert_eq!(failure_tokens(100, 0, 4096, true, Some(report)), 4196);
    }

    #[test]
    fn summarize_windows_rolling_day_and_month_block_boundary_burst() {
        // UTC 자정 직후: 어제 늦게 쓴 이벤트가 달력일에서는 빠지지만
        // 초기화 미확인 업체는 최근 24시간 롤링으로 계속 센다.
        let utc_midnight = 1_700_006_400;
        let now = utc_midnight + 3600;
        let events = vec![ev(utc_midnight - 3600, 100), ev(utc_midnight + 60, 10)];
        let unknown = summarize_windows(&events, now, utc_midnight, MONTH, ResetKind::Unknown);
        assert_eq!(unknown.rpd_used, 2);
        assert_eq!(unknown.tpd_used, 110);
        // UTC 초기화 확인 업체는 달력일만 센다.
        let utc = summarize_windows(&events, now, utc_midnight, MONTH, ResetKind::UtcMidnight);
        assert_eq!(utc.rpd_used, 1);
        // 월간: 달력월 시작 전이라도 최근 31일 안이면 센다.
        let month_events = vec![ev(now - 20 * 86_400, 50)];
        let monthly = summarize_windows(
            &month_events,
            now,
            utc_midnight,
            now - 3600,
            ResetKind::Monthly,
        );
        assert_eq!(monthly.monthly_requests_used, 1);
        assert_eq!(monthly.monthly_tokens_used, 50);
        assert_eq!(monthly.cumulative_tokens_used, 50);
    }

    #[test]
    fn precheck_block_cumulative_tokens() {
        let limits = QuotaLimits {
            cumulative_tokens: Some(2_000_000),
            ..Default::default()
        };
        let usage = QuotaUsage {
            cumulative_tokens_used: 1_999_999,
            ..Default::default()
        };
        assert!(matches!(
            precheck(&limits, &usage, 2),
            Precheck::Block {
                reason: BlockReason::CumulativeTokens,
                ..
            }
        ));
    }
}
