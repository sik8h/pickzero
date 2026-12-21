//! 한도 사전검사·예약과 호출 뒤 기록(라우팅·사용·상태전이·history).
//! 일반/비교/스트리밍/업체 테스트가 공유하는 기록 코어다.

use super::*;

/// 호출 결과에 따른 업체 상태전이. 모의 호출은 상태를 바꾸지 않는다.
/// 기록 실패는 Err로 돌려준다(fail-closed: 호출 쪽이 성공으로 위장하지 않는다).
pub fn apply_transition(db: &Db, candidate: &Candidate, error: &CallError) -> ApiResult<()> {
    // 전이는 후보 스냅샷(last4·주소·모델·설정 세대) 일치 조건부 UPDATE(CAS)로
    // 적용한다(BE2). 재대조 뒤 키가 재등록돼도 옛 401·429가 새 키에
    // 적용되지 않고, 쿨다운은 MAX 유지라 늦은 옛 429가 긴 쿨다운을
    // 짧게 덮지 못한다.
    let provider = candidate.def.id;
    let snapshot = (
        candidate.base_url.as_str(),
        candidate.model.as_str(),
        candidate.last4.as_deref(),
        candidate.db_config_generation,
        candidate.def.base_url,
        candidate.def.model,
    );
    match error.http_status {
        Some(402) => db
            .set_disabled_if_snapshot(
                provider,
                &err(
                    "PAYMENT_REQUIRED",
                    "402 결제 필요 응답으로 비활성화했습니다. 키를 다시 등록하면 풀립니다.",
                ),
                snapshot.0,
                snapshot.1,
                snapshot.2,
                snapshot.3,
                snapshot.4,
                snapshot.5,
            )
            .map(|_| ()),
        Some(401) | Some(403) => db
            .set_disabled_if_snapshot(
                provider,
                &err(
                    "KEY_INVALID",
                    "키 또는 접근 권한이 거부돼 비활성화했습니다. 업체 화면에서 키 상태와 모델 접근 권한을 확인하고, 필요하면 새 키를 등록하면 풀립니다.",
                ),
                snapshot.0,
                snapshot.1,
                snapshot.2,
                snapshot.3,
                snapshot.4,
                snapshot.5,
            )
            .map(|_| ()),
        // 업체 Retry-After 반영값이 있으면 그걸, 없으면 매니페스트
        // 쿨다운을 쓴다(BD2). MAX 유지라 긴 기존 쿨다운은 안 줄어든다.
        Some(429) => db
            .set_cooldown_if_snapshot_max(
                provider,
                &iso_after_secs(
                    error
                        .retry_after_secs
                        .unwrap_or(candidate.cooldown_secs)
                        .max(0),
                ),
                snapshot.0,
                snapshot.1,
                snapshot.2,
                snapshot.3,
                snapshot.4,
                snapshot.5,
            )
            .map(|_| ()),
        _ => Ok(()),
    }
}

/// 후보 스냅샷(주소·모델·last4·연결 표시)이 현재 DB 상태와 같은지.
/// 후보 생성 뒤 키·주소·모델이 바뀌었으면 false다. 건강 상태
/// (비활성·쿨다운)는 다른 시도가 바꿀 수 있어 대조하지 않는다.
/// DB를 읽지 못하면 Err로 돌려 호출 쪽이 fail-closed로 막게 한다.
pub(crate) fn candidate_snapshot_matches(db: &Db, candidate: &Candidate) -> Result<bool, String> {
    let state = db
        .provider_state(candidate.def.id)
        .map_err(|e| e.to_string())?;
    let base_url = state.base_url.as_deref().unwrap_or(candidate.def.base_url);
    let model = state.model.as_deref().unwrap_or(candidate.def.model);
    // connected_flag는 로컬 전용 연결 표시다(EA2, 후보 생성과 같은 기준).
    let real_connected =
        state.last4.is_some() || (state.connected_flag && candidate.def.is_local());
    Ok(base_url == candidate.base_url
        && model == candidate.model
        && state.last4 == candidate.last4
        && real_connected == candidate.connected
        && candidate
            .db_config_generation
            .is_none_or(|generation| generation == state.config_generation)
        && provider_config_generation(candidate.def.id) == candidate.config_generation)
}

/// 호출 직전 건강 상태 재조회(T2): 후보 스냅샷 생성 뒤 다른 시도가
/// 이 업체를 비활성·쿨다운으로 만들었으면 호출하지 않는다. 동시
/// 스트림에서 먼저 만든 후보로 쿨다운 업체를 재호출하던 우회를 막는다.
/// 반환: Ok(Some(차단 문구))면 차단, Ok(None)이면 호출 가능,
/// Err면 DB 조회 실패(fail-closed). 함께 돌려주는 시작 전 값은
/// 성공 시 조건부 해제(CAS)의 기준값이다.
pub(crate) struct HealthSnapshot {
    pub disabled_reason: Option<String>,
    pub cooldown_until: Option<String>,
    pub blocked_message: Option<String>,
}

pub(crate) fn health_snapshot(db: &Db, candidate: &Candidate) -> Result<HealthSnapshot, String> {
    let state = db
        .provider_state(candidate.def.id)
        .map_err(|e| e.to_string())?;
    let blocked_message = if let Some(reason) = &state.disabled_reason {
        // 비활성 코드 매핑은 DisabledReason 한 지점(EQ2 결함9):
        // PAYMENT_REQUIRED·KEY_INVALID를 그대로 보존한다.
        Some(DisabledReason::from_stored(reason).to_error_string(candidate.def.name))
    } else if state
        .cooldown_until
        .as_ref()
        .map(|until| cooldown_active(until, now_unix()))
        .unwrap_or(false)
    {
        Some(err(
            "QUOTA_EXCEEDED",
            format!(
                "{}은(는) 한도 쿨다운 중이라 호출하지 않았습니다. {} 이후 다시 시도할 수 있습니다.",
                candidate.def.name,
                // UTC 원문 대신 내 PC 시간으로 표시한다(BC2).
                format_iso_local(state.cooldown_until.as_deref().unwrap_or_default())
            ),
        ))
    } else {
        None
    };
    Ok(HealthSnapshot {
        disabled_reason: state.disabled_reason,
        cooldown_until: state.cooldown_until,
        blocked_message,
    })
}

/// 한도 사전검사 결과. Blocked는 호출 없이 다음 후보로, DbError는 fail-closed 중단.
pub enum PrecheckFail {
    Blocked(String),
    DbError(String),
}

/// 창별 집계 합을 판정용 사용량으로 바꾼다. 초기화 기준별 경계에
/// 롤링 창(미확인 업체 최근 24시간, 월간 최근 31일)을 겹쳐 큰
/// 사용량을 적용한다(보수적 판정, quota::UsageSums). 집계 자체는
/// DB SQL COUNT/SUM이라 이벤트 전량을 적재하지 않는다(BA2).
pub fn summarize_usage(
    sums: &quota::UsageSums,
    legacy_today_count: i64,
    reset_kind: quota::ResetKind,
) -> quota::QuotaUsage {
    let mut usage = sums.to_quota_usage(reset_kind);
    // 마이그레이션 전 옛 행(ts_unix 없음)은 창 집계에 없으므로
    // day 기준 옛 행 횟수와 큰 쪽을 rpd 사용량으로 본다. 전체
    // today_count(UTC 날짜)를 겹치면 ts_unix 있는 행까지 다시
    // 세어 태평양 자정 초기화가 UTC 자정까지 늦어진다(CZ2 결함1,
    // 겨울 16시간·여름 17시간 지연). 호출자는 반드시
    // ts_unix IS NULL 조건의 횟수만 넘겨야 한다.
    usage.rpd_used = usage.rpd_used.max(legacy_today_count.max(0) as u64);
    usage
}

/// 집계 경계 묶음: (지금, 이번 달 시작, 일간 경계 후보 4개).
/// 누적 토큰 자체 상한(체험 크레딧 풀)은 보관 전체 합이라 같은
/// 집계 쿼리의 SUM으로 함께 읽는다.
fn usage_windows() -> (i64, i64, [i64; 4]) {
    // 경계 전부를 같은 순간에서 파생한다. 따로 읽으면 자정·월
    // 경계를 사이에 두고 서로 다른 날짜의 경계가 섞인다(BC2).
    let now = now_unix();
    (
        now,
        utc_month_start_unix_at(now),
        quota::day_boundaries(now, utc_day_start_unix_at(now)),
    )
}

/// 집계해 둔 사용 합으로 한도를 판정한다. Ok(true)는 80% 이상 경고,
/// Err는 차단 사유 문구다.
fn precheck_sums(
    candidate: &Candidate,
    prompt: &str,
    message_count: usize,
    sums: &quota::UsageSums,
    legacy_today_count: i64,
) -> Result<bool, String> {
    let usage = summarize_usage(sums, legacy_today_count, candidate.reset_kind);
    let pending =
        quota::estimate_input_tokens(prompt, message_count).saturating_add(MAX_TOKENS as u64);
    match quota::precheck(&candidate.limits, &usage, pending) {
        Precheck::Allow => Ok(false),
        Precheck::Warn80 { .. } => Ok(true),
        Precheck::Block { message, .. } => Err(err(
            "QUOTA_EXCEEDED",
            format!("{message} 한도 사전검사에서 막아 호출하지 않았습니다."),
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
    message_count: usize,
    mock: bool,
) -> Result<bool, PrecheckFail> {
    if mock {
        return Ok(false);
    }
    let (now, month_start, boundaries) = usage_windows();
    let sums = db
        .usage_sums(candidate.def.id, now, month_start, &boundaries)
        .map_err(PrecheckFail::DbError)?;
    precheck_sums(
        candidate,
        prompt,
        message_count,
        &sums,
        candidate.legacy_today_count,
    )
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
    message_count: usize,
    purpose: &str,
    mock: bool,
) -> Result<(i64, bool), ReserveFail> {
    let lock = provider_lock(candidate.def.id);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let pending_tokens = quota::estimate_input_tokens(prompt, message_count)
        .saturating_add(MAX_TOKENS as u64) as i64;
    let (now, month_start, boundaries) = usage_windows();
    let reserved = db.usage_reserve_atomic(
        candidate.def.id,
        &candidate.model,
        purpose,
        mock,
        pending_tokens,
        now,
        month_start,
        &boundaries,
        |sums, legacy_today_count| {
            if mock {
                Ok(false)
            } else {
                precheck_sums(candidate, prompt, message_count, sums, legacy_today_count)
            }
        },
    );
    match reserved {
        Ok(Ok((id, warn80))) => Ok((id, warn80)),
        Ok(Err(blocked)) => Err(ReserveFail::Blocked(blocked)),
        Err(e) => Err(ReserveFail::Terminal(err(
            "INTERNAL",
            format!(
                "한도 기록을 읽거나 예약하지 못해 호출을 중단했습니다. 돈·한도는 쓰지 않았습니다. ({e})"
            ),
        ))),
    }
}

/// 성공 뒤 업체 건강 상태 정리 방식. 일반/스트리밍 성공은 쿨다운만
/// 풀고, 업체 테스트 성공은 비활성까지 푼다(수동 복구). 모의는 None.
/// 해제는 시도 시작 전 값과 같을 때만 하는 조건부(CAS)다(T2):
/// 호출 도중 다른 시도가 새로 건 쿨다운·비활성은 지우지 않는다.
pub(crate) enum HealthAction {
    None,
    ClearCooldown {
        expected_cooldown: Option<String>,
    },
    ClearHealth {
        expected_disabled: Option<String>,
        expected_cooldown: Option<String>,
    },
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
    /// 라우팅 기록 종류(success|failed|cancelled). 빈 답변은 failed, 취소는 cancelled다.
    pub kind: &'a str,
    pub mock: bool,
    pub health: HealthAction,
    /// 실패 시 상태전이 대상 오류(모의는 None).
    pub transition: Option<&'a CallError>,
    /// 호출 준비 시점에 후보 스냅샷을 DB와 대조했는지(실제 키 경로).
    /// true면 상태전이 직전에 다시 대조해, 호출 중 바뀐 새 설정을
    /// 옛 오류·성공이 건드리지 않게 한다.
    pub snapshot_verified: bool,
    /// 취소 토큰(EH2·SU3). 성공 기록 직전·기록 도중 재확인에
    /// 쓴다. 스트리밍도 토큰을 넘기고, 업체 테스트만 None이다.
    pub cancel_token: Option<&'a CancelToken>,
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

/// 저장 상태값(mock|blocked|cancelled|failed|success)으로 바꾼다.
/// 차단(blocked)·취소(cancelled)는 모의 여부와 무관하게 그 상태로
/// 남기고(성공률 분모에서 분리 집계), 실제 호출된 모의 시도는
/// 성공·실패 모두 mock으로 구분한다(success 여부로 결과를 안다).
fn routing_status(kind: &str, mock: bool) -> &'static str {
    match kind {
        "blocked" => "blocked",
        "cancelled" => "cancelled",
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

/// 성공 확정 계수(i64). 모의는 실제 한도를 쓰지 않으므로 입력+보이는
/// 출력 추정만 남기고, 실제 호출은 usage 실측 max(실측,추정) 또는
/// usage 없을 때 예약 유지(quota::confirmed_tokens)로 확정한다.
pub(crate) fn success_tokens(
    input_tokens: i64,
    visible_output_est: u64,
    mock: bool,
    usage: Option<quota::UsageReport>,
) -> i64 {
    let input = input_tokens.max(0) as u64;
    if mock {
        return input.saturating_add(visible_output_est) as i64;
    }
    quota::confirmed_tokens(input, visible_output_est, MAX_TOKENS as u64, usage) as i64
}

/// 실패 확정 계수(i64). 모의는 입력만, 실제 호출은 전송 후 실패면
/// 예약 유지·전송 전 확정 실패면 입력만(quota::failure_tokens).
pub(crate) fn failure_tokens(
    input_tokens: i64,
    received_est: u64,
    mock: bool,
    error: &CallError,
) -> i64 {
    let input = input_tokens.max(0) as u64;
    if mock {
        return input as i64;
    }
    quota::failure_tokens(
        input,
        received_est,
        MAX_TOKENS as u64,
        error.sent,
        error.usage,
    ) as i64
}

/// 취소 확정 계수(i64). 이미 전송됐으면 실패와 같은 예약 유지,
/// 전송 전 취소·모의는 입력+수신 추정만 남긴다.
pub(crate) fn cancel_tokens(
    input_tokens: i64,
    received_est: u64,
    mock: bool,
    sent: bool,
    usage: Option<quota::UsageReport>,
) -> i64 {
    let input = input_tokens.max(0) as u64;
    if mock || !sent {
        return input.saturating_add(received_est) as i64;
    }
    quota::failure_tokens(input, received_est, MAX_TOKENS as u64, true, usage) as i64
}

pub(crate) fn record_outcome(
    db: &Db,
    candidate: &Candidate,
    params: &RecordParams<'_>,
) -> Vec<String> {
    let mut errors = Vec::new();
    // 종료 전이를 먼저 선점한다(DF2): usage_finish는 started 행만
    // 마감하므로, 종료 마감(10초 초과)이 먼저 cancelled로 닫았으면
    // 늦은 성공 기록이 succeeded로 덮지 못한다. 이미 취소로 마감된
    // 경우 라우팅·history도 cancelled로 남기고 건강 상태 전이는
    // 하지 않으며, 성공으로 위장하지 않게 오류를 돌려준다(호출 쪽이
    // 답변을 버린다). 취소 기록 자체가 경합한 경우는 오류가 아니다.
    let mut effective_kind = params.kind;
    let mut skip_health = false;
    let mut usage_status = params.usage_status;
    // 성공 기록 전 마지막 취소 재확인(EH2): 호출 반환 뒤 확인과
    // 이 기록 사이에 도착한 취소는 성공으로 남기지 않고 cancelled로
    // 마감하며, 오류를 돌려 호출 쪽이 답변을 버리게 한다. 건강 상태
    // 전이는 skip_health로 함께 막는다.
    if params.kind == "success"
        && params
            .cancel_token
            .map(|token| token.is_cancelled())
            .unwrap_or(false)
    {
        effective_kind = "cancelled";
        usage_status = if params.mock { "mock" } else { "cancelled" };
        skip_health = true;
        errors.push("기록 직전 취소가 확인돼 성공으로 처리하지 않았습니다".to_string());
    }
    match db.usage_finish(
        params.usage_id,
        usage_status,
        params.http_status,
        params.latency_ms,
        params.tokens_est,
    ) {
        Ok(changed) if changed > 0 => {}
        Ok(_) => match db.usage_status(params.usage_id) {
            Ok(Some(status)) if status == "cancelled" => {
                effective_kind = "cancelled";
                skip_health = true;
                // 정산 0행을 조용히 성공으로 넘기지 않는다(DG2 결함5):
                // 이미 취소로 마감된 행에도 실제 소모 추정을 반영하고,
                // 그마저 0행이면 오류로 알린다.
                match db.usage_settle_cancelled(
                    params.usage_id,
                    params.http_status,
                    params.latency_ms,
                    params.tokens_est,
                ) {
                    Ok(changed) if changed > 0 => {}
                    Ok(_) => errors.push(
                        "사용 기록 정산이 0행이라 토큰 소모를 반영하지 못했습니다".to_string(),
                    ),
                    Err(e) => errors.push(format!("사용 기록 정산 실패({e})")),
                }
                if params.kind != "cancelled" {
                    errors.push(
                        "사용 기록이 이미 취소로 마감돼 성공으로 처리하지 않았습니다".to_string(),
                    );
                }
            }
            Ok(other) => {
                // cancelled 외 기마감 행도 정산한다(EJ2 결함2): 중복
                // 경합에서 먼저 마감한 쪽이 작은 값으로 닫았으면 늦은
                // 실제 소모 추정이 버려져 누적이 과소 계수된다. 상태는
                // 바꾸지 않고 토큰 큰 쪽만 남기며, 라우팅·history는
                // 중복 기록하지 않는다(아래 return 유지).
                if other.is_some() {
                    match db.usage_settle_closed(
                        params.usage_id,
                        params.http_status,
                        params.latency_ms,
                        params.tokens_est,
                    ) {
                        Ok(changed) if changed > 0 => {}
                        Ok(_) => errors.push(
                            "사용 기록 정산이 0행이라 토큰 소모를 반영하지 못했습니다".to_string(),
                        ),
                        Err(e) => errors.push(format!("사용 기록 정산 실패({e})")),
                    }
                }
                errors.push(format!(
                    "사용 기록이 이미 마감돼({}) 다시 기록하지 않았습니다",
                    other.as_deref().unwrap_or("행 없음")
                ));
                return errors;
            }
            Err(e) => {
                errors.push(format!("사용 기록 상태 확인 실패({e})"));
                return errors;
            }
        },
        Err(e) => {
            errors.push(format!("사용 기록 갱신 실패({e})"));
        }
    }
    // 기록 도중 취소 재확인(SU3): usage_finish 뒤·라우팅 기록
    // 전에 취소가 도착했으면 성공으로 남기지 않는다. 이미
    // succeeded로 닫힌 행은 cancelled로 재분류하고 건강 상태
    // 전이는 건너뛴다.
    if params.kind == "success"
        && effective_kind == "success"
        && params
            .cancel_token
            .map(|token| token.is_cancelled())
            .unwrap_or(false)
    {
        effective_kind = "cancelled";
        skip_health = true;
        if !params.mock {
            match db.usage_reclassify_cancelled(params.usage_id) {
                Ok(_) => {}
                Err(e) => errors.push(format!("사용 기록 취소 재분류 실패({e})")),
            }
        }
        errors.push("기록 도중 취소가 확인돼 성공으로 처리하지 않았습니다".to_string());
    }
    // 실제 호출이 일어난 시도(성공·실패·취소·모의)를 측정 기록한다.
    // 취소는 cancelled로 구분해 남기고(BS2+CA2), 모의 시도는 라우팅 기록에서 status=mock으로 구분한다.
    if let Err(e) = record_routing_attempt(
        db,
        params.ctx,
        Some(candidate),
        params.specialty,
        effective_kind,
        params.latency_ms,
        params.mock,
        params.http_status,
    ) {
        errors.push(format!("라우팅 기록 저장 실패({e})"));
    }
    // 상태전이 직전 재대조: 호출이 진행되는 동안 키·주소·모델이
    // 바뀌었으면 옛 시도 결과로 새 설정을 비활성·쿨다운·복구하지
    // 않는다. 실제 키 경로(snapshot_verified)만 대조한다. 모의·시험
    // 주입 경로는 키를 읽지 않았고 상태전이도 기존 동작을 유지한다.
    // 건강 상태 전이 직전에도 취소를 다시 본다(SU3): 라우팅
    // 기록 도중 도착한 취소로 쿨다운·비활성을 풀지 않는다.
    if params.kind == "success"
        && effective_kind == "success"
        && params
            .cancel_token
            .map(|token| token.is_cancelled())
            .unwrap_or(false)
    {
        effective_kind = "cancelled";
        skip_health = true;
        if !params.mock {
            let _ = db.usage_reclassify_cancelled(params.usage_id);
        }
        errors.push("기록 도중 취소가 확인돼 성공으로 처리하지 않았습니다".to_string());
    }
    // 실패 기록 중 취소(SB): kind가 success가 아니어도 건강전이
    // 직전에 취소가 도착했으면 쿨다운·비활성 전이를 강행하지
    // 않는다. 라우팅·history의 failed 기록 자체는 실제 시도
    // 결과라 그대로 둔다.
    if !skip_health
        && params
            .cancel_token
            .map(|token| token.is_cancelled())
            .unwrap_or(false)
    {
        skip_health = true;
    }
    let snapshot_current = if skip_health {
        false
    } else if params.snapshot_verified {
        match candidate_snapshot_matches(db, candidate) {
            Ok(matches) => matches,
            Err(e) => {
                errors.push(format!("업체 설정 재대조 실패({e})"));
                false
            }
        }
    } else {
        true
    };
    if snapshot_current {
        match &params.health {
            HealthAction::None => {}
            HealthAction::ClearCooldown { expected_cooldown } => {
                if let Err(e) = db.clear_cooldown_if_unchanged_snapshot(
                    candidate.def.id,
                    expected_cooldown.as_deref(),
                    &candidate.base_url,
                    &candidate.model,
                    candidate.last4.as_deref(),
                    candidate.db_config_generation,
                    candidate.def.base_url,
                    candidate.def.model,
                ) {
                    errors.push(format!("쿨다운 해제 기록 실패({e})"));
                }
            }
            HealthAction::ClearHealth {
                expected_disabled,
                expected_cooldown,
            } => {
                if let Err(e) = db.clear_health_if_unchanged_snapshot(
                    candidate.def.id,
                    expected_disabled.as_deref(),
                    expected_cooldown.as_deref(),
                    &candidate.base_url,
                    &candidate.model,
                    candidate.last4.as_deref(),
                    candidate.db_config_generation,
                    candidate.def.base_url,
                    candidate.def.model,
                ) {
                    errors.push(format!("상태 복구 기록 실패({e})"));
                }
            }
        }
        if let Some(error) = params.transition {
            if let Err(e) = apply_transition(db, candidate, error) {
                errors.push(format!("업체 상태전이 기록 실패({e})"));
            }
        }
    }
    if let Some(history) = &params.history {
        let preview = history_preview(params.mock, history.preview);
        // 이미 취소로 마감된 시도는 history도 cancelled로 남긴다
        // (본문은 성공 행에만 저장되는 불변식이라 함께 버려진다).
        let history_status = if effective_kind == "cancelled" {
            "cancelled"
        } else {
            history.status
        };
        if let Err(e) = db.history_insert(
            params.specialty,
            candidate.def.id,
            &candidate.model,
            history_status,
            &preview,
            history.body,
        ) {
            errors.push(format!("기록 저장 실패({e})"));
        }
    }
    errors
}

/// 기록 preview 모의 표식(DD2 결함4): 모의 시도는 history status가
/// 실제 시도와 같은 값(success|failed|cancelled)이라, preview 접두사
/// "모의 · "로만 구분한다(스키마·IPC 필드 추가 없음). 화면은 이
/// 접두사로 "모의 기록" 배지를 붙이고, 검색(preview 대상)으로도
/// 찾을 수 있다. 표식 도입 전 모의 기록은 구분되지 않을 수 있다.
fn history_preview(mock: bool, preview: &str) -> String {
    if mock && !preview.starts_with("모의 · ") {
        format!("모의 · {preview}")
    } else {
        preview.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::history_preview;

    #[test]
    fn mock_history_preview_gets_marker() {
        assert_eq!(
            history_preview(true, "일반 대화 · Groq · m"),
            "모의 · 일반 대화 · Groq · m"
        );
    }

    #[test]
    fn real_history_preview_unchanged() {
        assert_eq!(
            history_preview(false, "일반 대화 · Groq · m"),
            "일반 대화 · Groq · m"
        );
    }

    #[test]
    fn mock_history_preview_marker_not_duplicated() {
        assert_eq!(
            history_preview(true, "모의 · 일반 대화 · Groq · m"),
            "모의 · 일반 대화 · Groq · m"
        );
    }
}
