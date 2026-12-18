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
    iso_after_secs, now_unix, usage_since_unix, utc_day_start_unix, utc_month_start_unix, Db,
    RoutingRecord as DbRoutingRecord,
};
use crate::error::{err, ApiResult};
use crate::guard;
use crate::providers::{strength, Executor, ProviderDef};
use crate::quota::{self, Precheck, QuotaLimits};
use crate::stream::{
    mock_stream_with_delay, stream_sse_reader, CancelToken, SseError, SseEvent, StreamOutcome,
};
use crate::types::{Answer, Attempt, ChatResult, StreamEventPayload};

pub const MAX_AUTO_CANDIDATES: usize = 4;
/// 동시 비교 후보 합산 상한: 최대 11곳, 곳당 max_tokens 4096이라
/// 한 번의 비교에서 예약되는 출력 토큰은 최대 11*4096=45,056이다.
pub const MAX_COMPARE_CANDIDATES: usize = 11;
pub const MAX_COMPARE_RESERVED_TOKENS: u64 = MAX_COMPARE_CANDIDATES as u64 * MAX_TOKENS as u64;
/// 매니페스트에 값이 없을 때의 기본 429 쿨다운(초). 업체별 값은 매니페스트 on429를 따른다.
pub const COOLDOWN_SECS: i64 = 60;
pub const TIMEOUT_SECS: u64 = 60;
/// 답변 길이 상한. 무료 한도·비용 폭주를 막기 위해 모든 호출에 지정한다.
pub const MAX_TOKENS: u32 = 4096;
/// 스트리밍 읽기 타임아웃(per_read, 초). 짧게 잡아 취소 반영 지연을 줄이고,
/// 읽기 직후에도 취소 토큰을 재확인한다(stream_sse_reader).
pub const STREAM_READ_TIMEOUT_SECS: u64 = 10;
/// 스트리밍 전체 상한(초). 프론트 무응답 타이머(90초)보다 길게 둔다.
pub const STREAM_GLOBAL_TIMEOUT_SECS: u64 = 300;

#[derive(Clone, Debug, PartialEq)]
pub enum Excluded {
    NotConnected,
    Disabled(String),
    Cooldown(String),
    QuotaExceeded,
    GuardBlocked(String),
    NeedsConfirm,
    /// 매니페스트 폴백 중 조건부 업체 차단(한도 정보를 신뢰할 수 없음).
    ManifestFallback,
}

impl Excluded {
    pub fn message(&self, name: &str) -> String {
        match self {
            Excluded::NotConnected => "키가 연결되지 않았습니다.".to_string(),
            Excluded::Disabled(reason) => format!("비활성 상태입니다. {reason}"),
            Excluded::Cooldown(until) => {
                format!("한도 쿨다운 중입니다. {until} 이후 다시 시도할 수 있습니다.")
            }
            Excluded::QuotaExceeded => "오늘 무료 한도를 다 썼습니다.".to_string(),
            Excluded::GuardBlocked(msg) => msg.clone(),
            Excluded::NeedsConfirm => {
                format!(
                    "{name}은(는) 무료가 보장되지 않는 조건부 업체라 자동 전환 후보에서 제외됩니다. 동시 비교나 업체 테스트로만 수동 사용할 수 있습니다."
                )
            }
            Excluded::ManifestFallback => format!(
                "{name}은(는) 업체 정보(매니페스트) 검증 실패로 안전 폴백 중이라 차단했습니다. 앱을 다시 시작해 주세요."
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

/// 호출 준비가 끝난 후보. 키 원문 필드는 없다(0.6.0): 연결 여부는
/// DB last4/connected_flag로 판정하고 last4 표시값만 들고 다닌다.
#[derive(Clone)]
pub struct Candidate {
    pub def: &'static ProviderDef,
    pub base_url: String,
    pub model: String,
    pub connected: bool,
    /// DB에 저장된 표시용 마지막 4자리(키 원문 아님).
    pub last4: Option<String>,
    /// 매니페스트 skillScores(분야 코드 -> 0~10). 비어 있으면 기존
    /// providers::strength 점수로 폴백한다.
    pub skill_scores: HashMap<String, f64>,
    pub today_count: i64,
    pub excluded: Option<Excluded>,
    pub score: f64,
    /// 매니페스트 limits에서 온 한도(모르는 항목은 None=검사 제외).
    pub limits: QuotaLimits,
    /// 429 쿨다운 초(매니페스트 on429, 폴백 시 기본 60).
    pub cooldown_secs: i64,
    /// 태평양 자정 초기화 업체 여부(일간 경계를 보수적으로 양쪽 적용).
    pub reset_pacific: bool,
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
            connected,
            last4,
            skill_scores: HashMap::new(),
            today_count,
            excluded,
            score: 0.0,
            limits,
            cooldown_secs: COOLDOWN_SECS,
            reset_pacific: false,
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
                let remain = (limit - c.today_count).max(0) as f64 / limit as f64;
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
            if c.def.local {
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
}

impl CallError {
    fn new(http_status: Option<u16>, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            http_status,
            code,
            message: message.into(),
            terminal: false,
        }
    }

    fn terminal(http_status: Option<u16>, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            http_status,
            code,
            message: message.into(),
            terminal: true,
        }
    }

    /// 빈 답변 오류(일반 호출·스트리밍 공용 문구).
    fn empty_response(name: &str, http_status: Option<u16>) -> Self {
        Self::new(
            http_status,
            "EMPTY_RESPONSE",
            format!("{name}가 빈 답변을 줘서 다음 후보로 넘어갑니다."),
        )
    }
}

/// 실제/모의 호출 콜백. 세 번째 인자는 호출 직전에 읽은 해당 업체
/// 키 원문(모의·로컬 키 없음이면 None)이며 후보에는 저장하지 않는다.
pub type Caller<'a> =
    dyn Fn(&Candidate, &[ChatMessage], Option<&str>) -> Result<String, CallError> + Sync + 'a;

mod call;
mod execute;
mod record;
mod stream_exec;

pub use call::{call_candidate, mock_call, real_call};
pub use execute::{eligible_auto, execute, ExecuteParams};
pub(crate) use execute::{prepare_attempt, BlockedStage, GuardCheck, KeyWording, PrepareOptions};
pub use record::{
    apply_transition, quota_precheck, reserve_usage, summarize_usage, PrecheckFail, ReserveFail,
    RoutingContext,
};
pub(crate) use record::{
    record_outcome, record_routing_attempt, HealthAction, HistoryRecord, RecordParams,
};
pub use stream_exec::{execute_stream, StreamParams};

#[cfg(test)]
use call::{extract_error_message, http_error, parse_answer, request_body};
#[cfg(test)]
use stream_exec::{execute_stream_impl, sse_call_error};

#[cfg(test)]
mod tests;
