//! 한도 사전검사·예약과 호출 뒤 기록(라우팅·사용·상태전이·history).
//! 일반/비교/스트리밍/업체 테스트가 공유하는 기록 코어다.

use super::*;

/// 호출 결과에 따른 업체 상태전이. 모의 호출은 상태를 바꾸지 않는다.
/// 기록 실패는 Err로 돌려준다(fail-closed: 호출 쪽이 성공으로 위장하지 않는다).
pub fn apply_transition(
    db: &Db,
    provider: &str,
    error: &CallError,
    cooldown_secs: i64,
) -> ApiResult<()> {
    match error.http_status {
        Some(402) => db.set_disabled(
            provider,
            Some("PAYMENT_REQUIRED:402 결제 필요 응답으로 비활성화했습니다. 키를 다시 등록하면 풀립니다."),
        ),
        Some(401) | Some(403) => db.set_disabled(
            provider,
            Some("KEY_INVALID:키가 거부돼 비활성화했습니다. 새 키를 등록하면 풀립니다."),
        ),
        Some(429) => db.set_cooldown(provider, Some(&iso_after_secs(cooldown_secs.max(0)))),
        _ => Ok(()),
    }
}

/// 한도 사전검사 결과. Blocked는 호출 없이 다음 후보로, DbError는 fail-closed 중단.
pub enum PrecheckFail {
    Blocked(String),
    DbError(String),
}

/// 사용 이벤트 집계. 태평양 자정 업체는 UTC·태평양(UTC-8/-7) 경계 중
/// 큰 일간 사용량을 적용한다(보수적 판정).
pub fn summarize_usage(
    events: &[quota::UsageEvent],
    today_count: i64,
    reset_pacific: bool,
) -> quota::QuotaUsage {
    let now = now_unix();
    let month_start = utc_month_start_unix();
    let mut day_starts = vec![utc_day_start_unix()];
    if reset_pacific {
        day_starts.extend(quota::pacific_day_starts(now));
    }
    let mut usage = quota::summarize_with_day_starts(events, now, &day_starts, month_start);
    // 마이그레이션 전 옛 행(ts_unix 없음)은 이벤트에 없으므로
    // day 기준 today_count와 큰 쪽을 rpd 사용량으로 본다.
    usage.rpd_used = usage.rpd_used.max(today_count.max(0) as u64);
    usage
}

/// 조회 시작 시각: 월초에는 지난달 말 이벤트가 rpm/tpm 60초 창에
/// 들어가므로 min(월 시작, now-60초)까지 앞당긴다(태평양 업체는 하루 더).
fn usage_since(candidate: &Candidate) -> i64 {
    usage_since_unix(
        now_unix(),
        utc_month_start_unix(),
        utc_day_start_unix(),
        candidate.reset_pacific,
    )
}

/// 읽어 둔 사용 이벤트로 한도를 판정한다. Ok(true)는 80% 이상 경고,
/// Err는 차단 사유 문구다.
fn precheck_events(
    candidate: &Candidate,
    prompt: &str,
    events: &[quota::UsageEvent],
    today_count: i64,
) -> Result<bool, String> {
    let usage = summarize_usage(events, today_count, candidate.reset_pacific);
    let pending = quota::estimate_request_tokens(prompt, MAX_TOKENS as u64);
    match quota::precheck(&candidate.limits, &usage, pending) {
        Precheck::Allow => Ok(false),
        Precheck::Warn80 { .. } => Ok(true),
        Precheck::Block { message, .. } => Err(format!(
            "QUOTA_EXCEEDED:{} 한도 사전검사에서 막아 호출하지 않았습니다.",
            message
        )),
    }
}

/// 매니페스트 limits 기준 rpm/rpd/tpm/tpd/월간 사전검사(null 항목은 검사 제외).
/// 모의 모드는 한도를 쓰지 않아 건너뛴다. Ok(true)는 80% 이상 경고 상태다.
/// 실제 예약 경로는 reserve_usage가 같은 판정을 DB 트랜잭션 안에서 한다.
pub fn quota_precheck(
    db: &Db,
    candidate: &Candidate,
    prompt: &str,
    mock: bool,
) -> Result<bool, PrecheckFail> {
    if mock {
        return Ok(false);
    }
    let events = db
        .usage_events(candidate.def.id, usage_since(candidate))
        .map_err(PrecheckFail::DbError)?;
    precheck_events(candidate, prompt, &events, candidate.today_count)
        .map_err(PrecheckFail::Blocked)
}

/// 업체별 잠금(프로세스 전역). 사전검사와 usage_start(예약)를 원자화해
/// 동시 요청이 같은 한도를 중복으로 통과하지 못하게 한다.
fn provider_lock(provider: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let locks = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = locks.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(provider.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// 예약 실패. Blocked는 호출 없이 다음 후보로, Terminal은 fail-closed 중단.
pub enum ReserveFail {
    Blocked(String),
    Terminal(String),
}

/// 한도 사전검사 + 사용 기록(pending 예약: 입력 추정 + 출력 상한 4096)을
/// 원자적으로 수행한다. 프로세스 안에서는 업체별 잠금으로, 앱을 2개
/// 실행한 다중 프로세스에서는 DB BEGIN IMMEDIATE 트랜잭션(조회+예약 삽입)
/// 으로 막아 같은 한도를 중복으로 통과하지 못한다. 오늘 횟수도 후보
/// 생성 시점 값이 아니라 트랜잭션 안에서 다시 읽는다. 호출 뒤
/// usage_finish에서 실제 추정(입력+출력)으로 조정한다.
pub fn reserve_usage(
    db: &Db,
    candidate: &Candidate,
    prompt: &str,
    purpose: &str,
    mock: bool,
) -> Result<(i64, bool), ReserveFail> {
    let lock = provider_lock(candidate.def.id);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let pending_tokens = quota::estimate_request_tokens(prompt, MAX_TOKENS as u64) as i64;
    let reserved = db.usage_reserve_atomic(
        candidate.def.id,
        &candidate.model,
        purpose,
        mock,
        pending_tokens,
        usage_since(candidate),
        |events, today_count| {
            if mock {
                Ok(false)
            } else {
                precheck_events(candidate, prompt, events, today_count)
            }
        },
    );
    match reserved {
        Ok(Ok((id, warn80))) => Ok((id, warn80)),
        Ok(Err(blocked)) => Err(ReserveFail::Blocked(blocked)),
        Err(e) => Err(ReserveFail::Terminal(format!(
            "INTERNAL:한도 기록을 읽거나 예약하지 못해 호출을 중단했습니다. 돈·한도는 쓰지 않았습니다. ({e})"
        ))),
    }
}

/// 성공 뒤 업체 건강 상태 정리 방식. 일반/스트리밍 성공은 쿨다운만
/// 풀고, 업체 테스트 성공은 비활성까지 푼다(수동 복구). 모의는 None.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum HealthAction {
    None,
    ClearCooldown,
    ClearHealth,
}

/// history 1건(업체 테스트는 남기지 않으므로 None).
pub(crate) struct HistoryRecord<'a> {
    pub status: &'a str,
    pub preview: &'a str,
    pub body: Option<&'a str>,
}

/// 호출 뒤 기록 묶음. 하나라도 실패하면 오류 목록을 돌려준다(fail-closed).
/// 일반/비교/스트리밍/업체 테스트가 이 한 경로로 기록한다.
pub(crate) struct RecordParams<'a> {
    pub ctx: &'a RoutingContext,
    pub usage_id: i64,
    pub usage_status: &'a str,
    pub http_status: Option<i64>,
    pub latency_ms: i64,
    pub tokens_est: Option<i64>,
    /// 라우팅 기록 종류(success|failed). 취소·빈 답변은 failed다.
    pub kind: &'a str,
    pub mock: bool,
    pub health: HealthAction,
    /// 실패 시 상태전이 대상 오류(모의는 None).
    pub transition: Option<&'a CallError>,
    pub specialty: &'a str,
    pub history: Option<HistoryRecord<'a>>,
}

/// 질문 1건의 라우팅 측정 맥락. 같은 질문의 모든 시도가 공유한다:
/// request_id(질문 단위 식별자), 분류 확신도 실제값, 후보 전체 순서.
#[derive(Clone, Debug)]
pub struct RoutingContext {
    pub request_id: String,
    pub confidence: Option<f64>,
    pub candidates: Vec<String>,
}

impl RoutingContext {
    pub fn from_ranked(request_id: &str, confidence: Option<f64>, ranked: &[Candidate]) -> Self {
        Self {
            request_id: request_id.to_string(),
            confidence,
            candidates: ranked.iter().map(|c| c.def.id.to_string()).collect(),
        }
    }
}

/// 저장 상태값(mock|blocked|failed|success)으로 바꾼다. 차단(blocked)은
/// 모의 여부와 무관하게 blocked로 남기고, 실제 호출된 모의 시도는
/// 성공·실패 모두 mock으로 구분한다(success 여부로 결과를 안다).
fn routing_status(kind: &str, mock: bool) -> &'static str {
    match kind {
        "blocked" => "blocked",
        _ if mock => "mock",
        "success" => "success",
        _ => "failed",
    }
}

/// 시도 1건을 routing_log에 남긴다. 본문·키 원문은 넣지 않는다.
/// 확신도 실제값·후보 전체 순서·점수·모델·상태를 저장하고,
/// chosen_provider는 성공한 시도에만 채운다.
/// 기록 실패는 Err로 돌려 호출 쪽이 fail-closed로 처리한다.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_routing_attempt(
    db: &Db,
    ctx: &RoutingContext,
    candidate: Option<&Candidate>,
    specialty: &str,
    kind: &str,
    latency_ms: i64,
    mock: bool,
    http_status: Option<i64>,
) -> Result<(), String> {
    let success = kind == "success";
    db.record_routing(&DbRoutingRecord {
        request_id: Some(ctx.request_id.clone()),
        specialty: specialty.to_string(),
        confidence: ctx.confidence,
        candidates: ctx.candidates.clone(),
        provider: candidate.map(|c| c.def.id.to_string()),
        // 모델 미입력(custom) 후보는 빈 문자열 대신 null로 남긴다.
        model: candidate
            .map(|c| c.model.clone())
            .filter(|m| !m.trim().is_empty()),
        score: candidate.map(|c| c.score),
        status: routing_status(kind, mock).to_string(),
        chosen_provider: if success {
            candidate.map(|c| c.def.id.to_string())
        } else {
            None
        },
        latency_ms: Some(latency_ms.max(0)),
        success,
        http_status,
    })
    .map(|_| ())
    .map_err(|e| e.to_string())
}

pub(crate) fn record_outcome(
    db: &Db,
    candidate: &Candidate,
    params: &RecordParams<'_>,
) -> Vec<String> {
    let mut errors = Vec::new();
    // 실제 호출이 일어난 시도(성공·실패·취소·모의)를 측정 기록한다.
    // 취소는 failed로 남기고, 모의 시도는 status=mock으로 구분한다.
    if let Err(e) = record_routing_attempt(
        db,
        params.ctx,
        Some(candidate),
        params.specialty,
        params.kind,
        params.latency_ms,
        params.mock,
        params.http_status,
    ) {
        errors.push(format!("라우팅 기록 저장 실패({e})"));
    }
    if let Err(e) = db.usage_finish(
        params.usage_id,
        params.usage_status,
        params.http_status,
        params.latency_ms,
        params.tokens_est,
    ) {
        errors.push(format!("사용 기록 갱신 실패({e})"));
    }
    match params.health {
        HealthAction::None => {}
        HealthAction::ClearCooldown => {
            if let Err(e) = db.set_cooldown(candidate.def.id, None) {
                errors.push(format!("쿨다운 해제 기록 실패({e})"));
            }
        }
        HealthAction::ClearHealth => {
            if let Err(e) = db.clear_health(candidate.def.id) {
                errors.push(format!("상태 복구 기록 실패({e})"));
            }
        }
    }
    if let Some(error) = params.transition {
        if let Err(e) = apply_transition(db, candidate.def.id, error, candidate.cooldown_secs) {
            errors.push(format!("업체 상태전이 기록 실패({e})"));
        }
    }
    if let Some(history) = &params.history {
        if let Err(e) = db.history_insert(
            params.specialty,
            candidate.def.id,
            &candidate.model,
            history.status,
            history.preview,
            history.body,
        ) {
            errors.push(format!("기록 저장 실패({e})"));
        }
    }
    errors
}
