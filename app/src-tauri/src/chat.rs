//! 라우팅 점수, 후보 전환(최대 4후보), 실제 호출(ureq+rustls, 60초), 모의 호출,
//! 스트리밍 실행(SSE, 부분수신 후 전환 금지).
//! 키 원문 최소화(0.6.0 레인 C): 후보(Candidate)는 키를 들고 다니지 않는다.
//! 연결 여부는 DB last4/flag로 판정하고, 키 원문은 실제 호출 직전에
//! 해당 업체 1곳만 KeyResolver로 읽어 호출 함수 인자로만 전달한다.
//! 상태전이: 402·401·403 = 업체 비활성, 429 = 60초 쿨다운, 그 외 실패 = 다음 후보.
//! 기록·상태전이 DB 실패는 fail-closed다: 성공으로 위장하지 않고 후속 호출을 멈춘다.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::db::{
    cooldown_active, format_iso_local, iso_after_secs, now_unix, utc_day_start_unix_at,
    utc_month_start_unix_at, Db, RoutingRecord as DbRoutingRecord,
};
use crate::error::{err, redact_sensitive, ApiResult};
use crate::guard;
use crate::providers::{strength, Executor, ProviderDef};
use crate::quota::{self, Precheck, QuotaLimits};
use crate::stream::{
    mock_stream_with_delay, stream_sse_reader_with_idle, CancelToken, IdleTimeouts, SseError,
    SseEvent, StreamOutcome,
};
use crate::types::{Answer, Attempt, ChatResult, StreamEventPayload};

pub const MAX_AUTO_CANDIDATES: usize = 4;
/// 동시 비교 후보 합산 상한: 최대 11곳, 곳당 max_tokens 4096이라
/// 한 번의 비교에서 예약되는 출력 토큰은 최대 11*4096=45,056이다.
pub const MAX_COMPARE_CANDIDATES: usize = 11;
/// 매니페스트에 값이 없을 때의 기본 429 쿨다운(초). 업체별 값은 매니페스트 on429를 따른다.
pub const COOLDOWN_SECS: i64 = 60;
pub const TIMEOUT_SECS: u64 = 60;
/// 단계별 타임아웃(BD2). 전체 상한만으로는 DNS·연결·전송 단계가
/// 어디서 멈췄는지 구분할 수 없고, 느린 단계 하나가 전체 예산을
/// 다 먹는 것을 막지 못해 단계마다 따로 건다.
pub const DNS_TIMEOUT_SECS: u64 = 5;
pub const CONNECT_TIMEOUT_SECS: u64 = 10;
pub const SEND_REQUEST_TIMEOUT_SECS: u64 = 10;
pub const SEND_BODY_TIMEOUT_SECS: u64 = 30;
pub const WRITE_TIMEOUT_SECS: u64 = 10;
/// 비스트리밍 응답 본문 수신 상한(초). 전체 상한과 같은 값이다.
pub const RECV_BODY_TIMEOUT_SECS: u64 = 60;
/// 업체 Retry-After를 반영한 쿨다운 상한(초). 악성·오류 헤더가
/// 업체를 무기한 잠그지 않게 24시간에서 자른다.
pub const MAX_RETRY_AFTER_SECS: i64 = 24 * 60 * 60;
/// 모호 실패 뒤 자동 전환할 때 붙이는 중복 소모 고지(BD2).
pub const AMBIGUOUS_FAILOVER_NOTICE: &str =
    "앞 업체 요청이 이미 접수돼 한도/과금이 중복 소모될 수 있습니다(자동 전환 고지).";
/// 답변 길이 상한. 무료 한도·비용 폭주를 막기 위해 모든 호출에 지정한다.
pub const MAX_TOKENS: u32 = 4096;
/// 가장 작은 질문(1자) 1건의 최소 사전검사 예약 토큰(CQ2):
/// 입력 추정 최소 1 + 메시지 오버헤드 8 + 출력 예약 4,096 = 4,105.
/// 토큰 여유분이 이보다 적은 업체는 어떤 질문도 사전검사에서 막히므로
/// 사용 가능·합산 포함 판정도 같은 값을 쓴다(프론트 미러 상수와 동일).
pub const MIN_PENDING_TOKENS: u64 = 1 + quota::MESSAGE_OVERHEAD_TOKENS + MAX_TOKENS as u64;
/// 답변 본문 상한(자). 업체가 max_tokens를 무시해도 기록·IPC·세션 맥락이
/// 비대해지지 않게 질문·세션 상한(100,000자)과 같은 값으로 강제한다.
/// 초과 답변은 성공으로 위장하지 않고 terminal 오류로 끝내되(이미
/// 한도를 쓴 호출이라 다른 후보로 전환하면 중복 소모가 된다), 모든
/// 경로(스트리밍·비스트리밍·모의)에서 상한까지의 부분 답변만 표시·
/// 복사·저장할 수 있게 구제한다(DA2 결함3).
pub const MAX_ANSWER_CHARS: usize = 100_000;
/// 입력 총량 합산 상한(자): 질문+첨부+세션 맥락 전체 전송분 기준.
/// 개별 상한(질문 100,000자·첨부 3×200KB·세션 100,000자)만으로는
/// 한 호출에 약 80만 자까지 나갈 수 있어 합산으로 묶는다.
pub const MAX_TOTAL_INPUT_CHARS: usize = 200_000;
/// 비스트리밍 응답 본문 읽기 상한(바이트). 답변 100,000자의 JSON
/// 이스케이프(\uXXXX) 최악값 약 600KB에 여유를 둔 값이다.
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// 스트리밍 소켓 읽기 조각(per_read, 초). 취소 반영용으로 짧게 잡을 뿐,
/// 이 시간 무응답이라고 끊지 않는다. 무진행 판정은 아래 첫 토큰·
/// 청크 간격 기준을 따로 쓴다(T2: 추론이 길면 10초 강제종료되던 결함).
pub const STREAM_READ_TIMEOUT_SECS: u64 = 2;
/// 첫 delta(토큰) 대기 상한(초). 응답 헤더 수락 뒤 이 시간까지 첫
/// 토큰이 없으면 TIMEOUT으로 끊고, 전환 시 이미 한도/과금됐을 수
/// 있음을 문구에 명시한다.
pub const STREAM_FIRST_TOKEN_TIMEOUT_SECS: u64 = 60;
/// delta 청크 간격 상한(초). 첫 토큰 뒤 이 시간 동안 다음 청크가
/// 없으면 TIMEOUT으로 끊는다(부분수신이면 전환하지 않는다).
pub const STREAM_CHUNK_GAP_TIMEOUT_SECS: u64 = 60;
/// 스트리밍 전체 상한(초). 프론트 무응답 타이머(90초)보다 길게 둔다.
pub const STREAM_GLOBAL_TIMEOUT_SECS: u64 = 300;

/// 비활성 사유의 구조화 형태(EQ2 결함9). DB 저장 문자열은
/// 스키마 v5 불변이라 "코드:문구" 형태를 유지하되, 읽는
/// 지점에서 한 번만 파싱해 코드와 문구를 분리한다. 세 경로
/// (차단 시도 error_code·호출 직전 건강 재조회·업체 테스트)가
/// 같은 매핑을 써 PAYMENT_REQUIRED·KEY_INVALID가 소실되지
/// 않는다. 코드 접두사가 없는 옛 사유는 KEY_INVALID로 본다.
#[derive(Clone, Debug, PartialEq)]
pub struct DisabledReason {
    pub code: Option<&'static str>,
    pub message: String,
}

impl DisabledReason {
    pub fn from_stored(stored: &str) -> Self {
        let prefix = stored.split(':').next().unwrap_or("");
        match crate::error::ERROR_CODES
            .iter()
            .copied()
            .find(|code| *code == prefix)
        {
            Some(code) => Self {
                code: Some(code),
                message: stored[code.len()..]
                    .trim_start_matches(':')
                    .trim()
                    .to_string(),
            },
            None => Self {
                code: None,
                message: stored.to_string(),
            },
        }
    }

    /// 차단 오류 코드. 저장 코드가 있으면 그 코드, 없으면
    /// 비활성 상태 기준 코드 KEY_INVALID다.
    pub fn error_code(&self) -> &'static str {
        self.code.unwrap_or("KEY_INVALID")
    }

    /// 코드 접두사를 붙인 오류 문자열(건강 재조회 차단 문구용).
    pub fn to_error_string(&self, name: &str) -> String {
        if self.message.is_empty() {
            err(
                self.error_code(),
                format!("{name}은(는) 비활성 상태라 호출하지 않았습니다."),
            )
        } else if self.code.is_some() {
            err(self.error_code(), self.message.clone())
        } else {
            err(
                self.error_code(),
                format!(
                    "{name}은(는) 비활성 상태라 호출하지 않았습니다. {}",
                    self.message
                ),
            )
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Excluded {
    NotConnected,
    Disabled(DisabledReason),
    Cooldown(String),
    QuotaExceeded,
    GuardBlocked(String),
    NeedsConfirm,
    /// 매니페스트 검증·정본 대조 실패로 격리 차단(conditional 여부와 무관).
    ManifestFallback,
}

impl Excluded {
    /// 화면 판정용 제외 종류 코드(route_preview·provider_list 공용).
    /// 동시 비교 대상은 제외 없음과 needs_confirm(조건부, 확인 후 수동
    /// 사용)뿐이며, 나머지 종류는 비교에서도 호출하지 않는다.
    pub fn kind(&self) -> &'static str {
        match self {
            Excluded::NotConnected => "not_connected",
            Excluded::Disabled(_) => "disabled",
            Excluded::Cooldown(_) => "cooldown",
            Excluded::QuotaExceeded => "quota_exceeded",
            Excluded::GuardBlocked(_) => "guard_blocked",
            Excluded::NeedsConfirm => "needs_confirm",
            Excluded::ManifestFallback => "manifest_fallback",
        }
    }

    /// 차단 시도의 오류 코드(Attempt.error_code용). 비활성 사유에
    /// 코드 접두사가 있으면 그 코드를, 없으면 상태 기준 코드를 쓴다.
    pub fn error_code(&self) -> Option<&'static str> {
        match self {
            Excluded::NotConnected => Some("NOT_CONNECTED"),
            Excluded::Disabled(reason) => Some(reason.error_code()),
            Excluded::Cooldown(_) | Excluded::QuotaExceeded => Some("QUOTA_EXCEEDED"),
            Excluded::GuardBlocked(_) => Some("COST_GUARD_BLOCKED"),
            Excluded::NeedsConfirm => Some("COST_GUARD_BLOCKED"),
            Excluded::ManifestFallback => Some("MANIFEST_FALLBACK"),
        }
    }

    pub fn message(&self, name: &str) -> String {
        match self {
            Excluded::NotConnected => "키가 연결되지 않았습니다.".to_string(),
            Excluded::Disabled(reason) => {
                if reason.message.is_empty() {
                    "비활성 상태입니다.".to_string()
                } else {
                    format!("비활성 상태입니다. {}", reason.message)
                }
            }
            Excluded::Cooldown(until) => {
                // UTC 원문 대신 내 PC 시간으로 표시한다(BC2).
                format!(
                    "한도 쿨다운 중입니다. {} 이후 다시 시도할 수 있습니다.",
                    format_iso_local(until)
                )
            }
            // 일간 횟수만이 아니라 분당·토큰 여유분·월간 등 어느 차원이든
            // 가장 작은 질문조차 사전검사에서 막히는 상태다(CQ2).
            Excluded::QuotaExceeded => {
                "한도에 도달했거나 토큰 여유분이 부족해 지금은 호출할 수 없습니다.".to_string()
            }
            Excluded::GuardBlocked(msg) => msg.clone(),
            Excluded::NeedsConfirm => {
                format!(
                    "{name}은(는) 무료가 보장되지 않는 조건부 업체라 자동 전환 후보에서 제외됩니다. 동시 비교나 업체 테스트로만 수동 사용할 수 있습니다."
                )
            }
            Excluded::ManifestFallback => format!(
                "{name}은(는) 업체 정보(매니페스트) 검증 실패로 안전 폴백 격리 중이라 차단했습니다. 다른 업체는 정상 사용할 수 있습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요."
            ),
        }
    }
}

/// 대화 메시지 1건(role: "user"|"assistant"). 세션 맥락 전송용이며
/// 본문은 DB에 저장하지 않는다(세션은 service 메모리 전용).
#[derive(Clone, Debug, PartialEq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
        }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
        }
    }
}

/// 토큰 추정용으로 메시지 본문을 이어 붙인다(전송 본문 자체는 아니다).
pub fn messages_text(messages: &[ChatMessage]) -> String {
    messages
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 호출 직전 키 읽기 콜백. 업체 id를 받아 그 업체 키 원문만 돌려준다.
/// 후보 목록 생성·미리보기·한도 조회에서는 절대 호출하지 않는다.
pub type KeyResolver<'a> = dyn Fn(&str) -> Result<Option<String>, String> + Sync + 'a;
/// 작업 스레드로 옮기는 스트리밍용 소유형 키 리졸버.
pub type OwnedKeyResolver = dyn Fn(&str) -> Result<Option<String>, String> + Send + Sync;
/// 스트리밍 종료 콜백. 성공이면 Some((업체 id, 전체 답변)), 실패·취소면 None.
pub type OutcomeHook = dyn Fn(Option<(&str, &str)>) + Send + Sync;

/// 호출 준비가 끝난 후보. 키 원문 필드는 없다(0.6.0): 연결 여부는
/// DB last4/connected_flag로 판정하고 last4 표시값만 들고 다닌다.
#[derive(Clone)]
pub struct Candidate {
    pub def: &'static ProviderDef,
    pub base_url: String,
    pub model: String,
    /// 주소·모델이 DB 저장값인지 기본값인지(업체 목록 표시용).
    pub base_url_saved: bool,
    pub model_saved: bool,
    pub connected: bool,
    /// DB에 저장된 표시용 마지막 4자리(키 원문 아님).
    pub last4: Option<String>,
    /// 매니페스트 skillScores(분야 코드 -> 0~10). 비어 있으면 기존
    /// providers::strength 점수로 폴백한다.
    pub skill_scores: HashMap<String, f64>,
    /// 오늘 횟수(UTC 날짜 기준 원값, 표시용). 한도 판정에 겹치지
    /// 않는다(CZ2 결함1: 태평양 초기화 지연 재발 방지).
    pub today_count: i64,
    /// ts_unix 없는 옛 행만의 오늘 횟수. 사전검사 옛 행 보정용이다.
    pub legacy_today_count: i64,
    /// 경계 적용 일간 사용량(순위 여유 계산용). 후보 생성 시
    /// service가 채우고, 그 전에는 today_count와 같다.
    pub rpd_used: i64,
    pub excluded: Option<Excluded>,
    pub score: f64,
    /// 매니페스트 limits에서 온 한도(모르는 항목은 None=검사 제외).
    pub limits: QuotaLimits,
    /// 429 쿨다운 초(매니페스트 on429, 폴백 시 기본 60).
    pub cooldown_secs: i64,
    /// 업체 초기화 기준(매니페스트 reset). 미확인이면 달력일·최근
    /// 24시간 롤링 중 큰 쪽으로 검사한다(quota::summarize_windows).
    pub reset_kind: quota::ResetKind,
    /// 후보 스냅샷 시점의 건강 상태(표시용). 업체 목록·한도 화면이
    /// 후보 생성 뒤 같은 상태를 다시 조회하지 않게 함께 싣는다(BA2).
    /// 실제 호출 직전 건강 재조회(record::health_snapshot)는 그대로다.
    pub disabled_reason: Option<String>,
    pub cooldown_until: Option<String>,
    /// 한도 사전검사 차단 여부(EW2 결함2). excluded 우선순위에서
    /// disabled/cooldown 뒤라, 스냅샷 기준 재산정 때 후보 생성
    /// 시점의 한도 판정을 잃지 않게 따로 싣는다.
    pub quota_blocked: bool,
    /// 후보 생성 시점 DB connected_flag(키 없는 ollama 연결 표시).
    /// provider_list가 후보 메타를 재사용할 때 쓴다(SZ 지적:
    /// 업체별 provider_state 재조회 11회 제거).
    pub connected_flag: bool,
    /// 후보 스냅샷을 만든 시점의 업체 설정 세대번호. 키·주소·모델이
    /// 바뀌면 세대가 올라, 옛 후보가 새 키를 옛 주소로 보내거나 옛
    /// 오류가 새 키 상태를 바꾸는 경합을 차단한다.
    pub config_generation: u64,
    /// 후보 생성 시점 DB 설정 세대(provider_state.config_generation).
    /// 주소·모델·last4가 같아도 키만 교체하면 달라져, 옛 시도 전이가
    /// 새 키에 적용되지 않는다(DF2). 생산 후보(service)는 항상
    /// Some이고, 시험 주입 후보만 None(세대 검사 생략)이다.
    pub db_config_generation: Option<i64>,
}

/// 업체별 설정 세대번호(프로세스 전역). provider_set_key/delete가
/// 실제 변경 직전에 올리고, 후보는 생성 시점 값을 들고 다닌다.
/// 다른 프로세스의 변경은 DB 스냅샷 재대조(주소·모델·last4)가 잡는다.
fn provider_generations() -> &'static Mutex<HashMap<String, u64>> {
    static GENERATIONS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    GENERATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn provider_config_generation(provider: &str) -> u64 {
    provider_generations()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(provider)
        .copied()
        .unwrap_or(0)
}

pub(crate) fn bump_provider_config_generation(provider: &str) {
    let mut map = provider_generations()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let generation = map.entry(provider.to_string()).or_insert(0);
    *generation = generation.wrapping_add(1);
}

impl Candidate {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        def: &'static ProviderDef,
        base_url: String,
        model: String,
        connected: bool,
        last4: Option<String>,
        today_count: i64,
        excluded: Option<Excluded>,
        limits: QuotaLimits,
    ) -> Self {
        Self {
            def,
            base_url,
            model,
            base_url_saved: false,
            model_saved: false,
            connected,
            last4,
            skill_scores: HashMap::new(),
            today_count,
            legacy_today_count: 0,
            rpd_used: today_count,
            excluded,
            score: 0.0,
            limits,
            cooldown_secs: COOLDOWN_SECS,
            reset_kind: quota::ResetKind::Unknown,
            disabled_reason: None,
            cooldown_until: None,
            quota_blocked: false,
            connected_flag: false,
            config_generation: provider_config_generation(def.id),
            db_config_generation: None,
        }
    }
}

/// 점수 = 분야 점수*10 + 연결(20) + 한도여유(0~10) - 쿨다운(50) - 비활성(100) + 태그 보정.
/// 분야 점수는 매니페스트 skillScores[분야](0~10)를 우선하고, 없으면
/// 기존 providers::strength(9구간 표)로 폴백한다(0.6.0 레인 C).
/// privacy_first + private 태그면 로컬 우대, 학습 사용 가능 업체 감점.
pub fn rank(
    mut candidates: Vec<Candidate>,
    specialty: &str,
    tags: &[String],
    privacy_first: bool,
) -> Vec<Candidate> {
    let private = tags.iter().any(|t| t == "private");
    let long = tags.iter().any(|t| t == "long");
    for c in &mut candidates {
        // skill_scores는 service가 manifest::skill_score API로 채운 값이다.
        // 비어 있으면(매니페스트 폴백 등) 기존 강점표로 폴백한다.
        let base = c
            .skill_scores
            .get(specialty)
            .copied()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 10.0))
            .unwrap_or_else(|| strength(c.def, specialty) as f64);
        let mut score = base * 10.0;
        if c.connected {
            score += 20.0;
        }
        score += match c.def.rpd_limit {
            Some(limit) if limit > 0 => {
                let remain = (limit - c.rpd_used).max(0) as f64 / limit as f64;
                remain * 10.0
            }
            _ => 5.0,
        };
        match &c.excluded {
            Some(Excluded::Cooldown(_)) => score -= 50.0,
            Some(Excluded::Disabled(_)) => score -= 100.0,
            Some(Excluded::QuotaExceeded) => score -= 40.0,
            _ => {}
        }
        if privacy_first && private {
            if c.def.is_local() {
                score += 25.0;
            } else if c.def.id == "gemini" {
                score -= 15.0; // 무료 입력이 제품 개선에 쓰일 수 있음
            } else if c.def.id == "nvidia" {
                score -= 10.0; // 기밀 입력 금지 안내 업체
            }
        }
        if long && matches!(c.def.id, "gemini" | "openrouter" | "cohere") {
            score += 5.0;
        }
        c.score = (score * 10.0).round() / 10.0;
    }
    // 동점은 업체 정의 순서를 유지한다(안정 정렬).
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    candidates
}

#[derive(Clone, Debug)]
pub struct CallError {
    pub http_status: Option<u16>,
    pub code: &'static str,
    pub message: String,
    /// true면 부분수신·상한 초과처럼 다음 후보로 전환하면 안 된다(중복 한도 방지).
    pub terminal: bool,
    /// 요청이 업체에 접수됐을 수 있는지. true면 실패해도 출력 예약을
    /// 환불하지 않는다(quota::failure_tokens). 기본값은 보수적으로
    /// true이며, 전송 전 확정 실패만 false로 내린다.
    pub sent: bool,
    /// 오류 응답에 usage 실측이 있으면 함께 실어 확정 계수에 쓴다.
    pub usage: Option<quota::UsageReport>,
    /// 429에서 업체 Retry-After를 반영한 유효 쿨다운 초(BD2).
    /// 매니페스트 쿨다운과 업체 지시 중 큰 쪽이며 상한이 있다.
    /// None이면 매니페스트 쿨다운을 쓴다.
    pub retry_after_secs: Option<i64>,
    /// 상한 구제(ANSWER_TOO_LARGE)처럼 부분 답변 표식이 필요한
    /// 실패의 종료 사유. 원래 사유가 부분 답변 계열이면 그 값을,
    /// 아니면 우리 표식 "answer_too_large"를 실어 스트리밍 오류
    /// 이벤트에서도 절단 표식이 정합하게 표시되게 한다(EC2).
    // Box<str>: CallError를 128바이트 미만으로 유지해 result_large_err 경고를 없앤다.
    pub finish_reason: Option<Box<str>>,
}

impl CallError {
    fn new(http_status: Option<u16>, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            http_status,
            code,
            // 업체 원문이 섞일 수 있는 표시 메시지라 공통 redaction을 거친다.
            message: redact_sensitive(&message.into(), None),
            terminal: false,
            sent: true,
            usage: None,
            retry_after_secs: None,
            finish_reason: None,
        }
    }

    fn terminal(http_status: Option<u16>, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            http_status,
            code,
            message: redact_sensitive(&message.into(), None),
            terminal: true,
            sent: true,
            usage: None,
            retry_after_secs: None,
            finish_reason: None,
        }
    }

    /// 전송 전 확정 실패(비용가드·DNS·연결 거부·TLS·401 등 접수 전
    /// 확정)로 표시한다. 출력 예약 환불이 허용되는 유일한 경우다.
    pub(crate) fn pre_send(mut self) -> Self {
        self.sent = false;
        self
    }

    pub(crate) fn with_usage(mut self, usage: Option<quota::UsageReport>) -> Self {
        self.usage = usage;
        self
    }

    pub(crate) fn with_retry_after(mut self, secs: Option<i64>) -> Self {
        self.retry_after_secs = secs;
        self
    }

    pub(crate) fn with_finish_reason(mut self, reason: Option<String>) -> Self {
        self.finish_reason = reason.map(String::into_boxed_str);
        self
    }

    /// 모호 실패(BD2): 요청이 접수돼 한도·과금이 이미 소모됐을 수
    /// 있는데 다음 후보로 전환하는 경우. 429·401·402·403 같은 접수 전
    /// 확정 거부는 모호하지 않다. 자동 전환 고지 문구의 기준이다.
    pub(crate) fn is_ambiguous(&self) -> bool {
        self.sent
            && !self.terminal
            && (matches!(
                self.code,
                "TIMEOUT" | "NETWORK" | "PROVIDER_ERROR" | "EMPTY_RESPONSE"
            ) || matches!(self.http_status, Some(408) | Some(500..=599)))
    }

    /// 빈 답변 오류(일반 호출·스트리밍 공용 문구). 콘텐츠 필터 등
    /// 종료 사유가 있으면 버리지 않고 문구에 남긴다(DA2 결함1:
    /// 빈 답변+콘텐츠 필터 사유 폐기 방지).
    pub(crate) fn empty_response_with_reason(
        name: &str,
        http_status: Option<u16>,
        finish_reason: Option<&str>,
    ) -> Self {
        let reason = finish_reason.map(str::trim).filter(|r| !r.is_empty());
        let message = if finish_reason_is_content_filter(finish_reason) {
            format!(
                "{name} 답변이 콘텐츠 필터로 중단돼 빈 답변이 왔습니다(종료 사유: {}).",
                reason.unwrap_or("content_filter")
            )
        } else if finish_reason_is_truncation(finish_reason) {
            format!(
                "{name} 답변이 출력 상한으로 잘려 빈 답변이 왔습니다(종료 사유: {}).",
                reason.unwrap_or("length")
            )
        } else if let Some(reason) = reason.filter(|_| !finish_reason_is_normal(finish_reason)) {
            format!("{name}가 빈 답변을 줬습니다(종료 사유: {reason}).")
        } else {
            format!("{name}가 빈 답변을 줬습니다.")
        };
        Self::new(http_status, "EMPTY_RESPONSE", message)
    }

    /// 답변 상한 초과 오류. 이미 한도를 쓴 호출이라 전환하지 않는다.
    pub(crate) fn answer_too_large(name: &str, http_status: Option<u16>) -> Self {
        Self::terminal(
            http_status,
            "ANSWER_TOO_LARGE",
            format!(
                "{name} 답변이 상한({MAX_ANSWER_CHARS}자)을 넘어 중단했습니다. 중복 한도를 막기 위해 다른 AI로 전환하지 않습니다."
            ),
        )
    }
}

/// 답변 길이가 상한을 넘는지(자 기준).
pub(crate) fn answer_over_limit(text: &str) -> bool {
    text.chars().count() > MAX_ANSWER_CHARS
}

/// 기록·세션에 남길 본문을 상한 안으로 자른다(취소 부분수신 등).
pub(crate) fn truncate_answer_chars(text: &str) -> String {
    text.chars().take(MAX_ANSWER_CHARS).collect()
}

/// 호출 성공 결과: 답변 본문 + 업체 usage 실측(없으면 None이라
/// 확정 계수에서 출력 예약을 유지한다).
#[derive(Clone, Debug)]
pub struct CallOutcome {
    pub text: String,
    pub usage: Option<quota::UsageReport>,
    /// 업체 종료 사유 원문(length 계열이면 잘린 부분 답변).
    pub finish_reason: Option<String>,
    /// 원문이 답변 상한을 넘어 text가 상한까지만 구제된 부분 답변인지
    /// (DA2 결함3). true면 성공이 아니라 ANSWER_TOO_LARGE terminal
    /// 실패로 기록하되 구제분은 표시·복사·저장만 허용한다.
    pub over_limit: bool,
}

impl CallOutcome {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            usage: None,
            finish_reason: None,
            over_limit: false,
        }
    }
}

/// 종료 사유 정규화(프론트 normalizeFinishReason과 같은 규칙).
fn normalize_finish_reason(reason: Option<&str>) -> String {
    reason
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c == '-' || c == ' ' { '_' } else { c })
        .collect()
}

/// 종료 사유가 출력 상한 절단(length 계열)인지 판정한다.
/// "answer_too_large"는 업체 사유가 아니라 우리 상한 구제 표식이다.
pub(crate) fn finish_reason_is_truncation(reason: Option<&str>) -> bool {
    matches!(
        normalize_finish_reason(reason).as_str(),
        "length"
            | "max_tokens"
            | "max_token"
            | "token_limit"
            | "output_limit"
            | "max_output_tokens"
            | "truncated"
            | "answer_too_large"
    )
}

/// 종료 사유가 콘텐츠 필터 중단인지 판정한다(프론트와 같은 목록).
pub(crate) fn finish_reason_is_content_filter(reason: Option<&str>) -> bool {
    matches!(
        normalize_finish_reason(reason).as_str(),
        "content_filter" | "content_filtered" | "safety" | "blocked"
    )
}

/// 정상 종료로 볼 수 있는 사유인지. 모르는 사유는 완성으로 단정하지
/// 않는다(프론트 isNormalFinishReason과 같은 목록).
pub(crate) fn finish_reason_is_normal(reason: Option<&str>) -> bool {
    matches!(
        normalize_finish_reason(reason).as_str(),
        "" | "stop" | "complete" | "completed" | "end_turn" | "eos" | "finish"
    )
}

/// 부분 답변 표식 문구(DA2 결함1). 배지·복사·저장·알림·기록이 모두
/// 같은 문구를 쓰도록 프론트 answerStatusLabel과 한 쌍으로 유지한다.
/// 완성 답변이면 None이다.
pub(crate) fn partial_answer_label(reason: Option<&str>) -> Option<&'static str> {
    if finish_reason_is_content_filter(reason) {
        Some("부분 답변 (콘텐츠 필터로 중단됨)")
    } else if finish_reason_is_truncation(reason) {
        Some("부분 답변 (출력 상한으로 잘림)")
    } else if !finish_reason_is_normal(reason) {
        Some("부분 답변일 수 있음 (종료 사유 확인 필요)")
    } else {
        None
    }
}

/// 기록 본문에 남기는 부분 답변 표식. 절단 7종만이 아니라 콘텐츠
/// 필터·미지 사유도 같은 표식을 단다(DA2 결함1).
pub(crate) fn partial_answer_marker(reason: Option<&str>) -> Option<String> {
    let label = partial_answer_label(reason)?;
    let raw = reason.map(str::trim).filter(|r| !r.is_empty());
    Some(match raw {
        Some(raw) if normalize_finish_reason(Some(raw)) != "answer_too_large" => {
            format!("[{label} · 종료 사유: {raw}]")
        }
        _ => format!("[{label}]"),
    })
}

/// 상한 구제 부분 답변에 달 종료 사유(EC2). 원래 사유가 부분
/// 답변 계열(절단·콘텐츠 필터·미지)이면 그 표식을 유지하고,
/// 정상·없음이면 우리 상한 표식을 단다. 비스트리밍·스트리밍·
/// Cohere 단일 delta가 모두 같은 규칙을 쓴다.
pub(crate) fn over_limit_finish_reason(reason: Option<&str>) -> String {
    if partial_answer_label(reason).is_some() {
        reason.unwrap_or("answer_too_large").to_string()
    } else {
        "answer_too_large".to_string()
    }
}

/// 실제/모의 호출 콜백. 세 번째 인자는 호출 직전에 읽은 해당 업체
/// 키 원문(모의·로컬 키 없음이면 None)이며 후보에는 저장하지 않는다.
pub type Caller<'a> =
    dyn Fn(&Candidate, &[ChatMessage], Option<&str>) -> Result<CallOutcome, CallError> + Sync + 'a;

mod call;
mod execute;
mod record;
mod stream_exec;

pub use call::{call_candidate, mock_call, real_call};
pub use execute::{eligible_auto, execute, ExecuteParams};
pub(crate) use execute::{prepare_attempt, BlockedStage, KeyWording, PrepareOptions};
// provider_config_generation/bump_*는 이 모듈에 정의돼 service가 쓴다.
#[cfg(test)]
pub(crate) use record::apply_transition;
pub(crate) use record::{
    cancel_tokens, candidate_snapshot_matches, failure_tokens, health_snapshot, record_outcome,
    record_routing_attempt, success_tokens, HealthAction, HistoryRecord, RecordParams,
};
pub use record::{reserve_usage, summarize_usage, ReserveFail, RoutingContext};
pub use stream_exec::{execute_stream, StreamParams};

#[cfg(test)]
use call::{
    extract_error_message, filter_resolved, http_error, http_error_full, parse_answer,
    parse_finish_reason, parse_retry_after, request_body, salvage_oversized_answer,
    stream_request_body,
};
#[cfg(test)]
use stream_exec::{execute_stream_impl, sse_call_error, StreamCallOutcome};

#[cfg(test)]
mod tests;
