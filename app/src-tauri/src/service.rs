//! IPC 명령의 실제 로직. Tauri 명령(commands.rs)은 얇은 껍데기만 둔다.
//! 모의 모드: settings.mock_mode(개발자 모드 게이트) 또는
//! 환경변수 이름은 이름 변경(0.6.4) 뒤에도 호환성을 위해 유지한다.
//! 환경변수 FREEAIHUB_MOCK=1(개발 빌드이거나 개발자 모드가
//! 켜진 경우에만 유효, 0.6.2 보안 감사 L1)이면 네트워크 없이
//! 모의 답변/테스트를 하고, 연결된 것으로 표시하며 한도를 쓰지 않는다.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

use crate::chat::{self, Candidate, ChatMessage, Excluded};
use crate::classify;
use crate::db::{
    now_iso, now_unix, usage_since_unix, utc_day_start_unix, utc_month_start_unix, Db, RoutingStats,
};
use crate::error::{err, internal, invalid, ApiResult};
use crate::guard;
use crate::keys::{last4, KeyStore};
use crate::manifest;
use crate::mcp::{self, McpEntryView, McpState};
use crate::memory::{self, MemoryClearResult, MemoryView, Onboarding};
use crate::providers::{self, ProviderDef};
use crate::quota::{self, QuotaLimits};
use crate::sensitive;
use crate::stream::CancelRegistry;
use crate::types::*;

/// 번들 매니페스트(include_str! 내장)를 파싱·검증하고 코드표와 대조한다.
/// 실패하면 (빈 목록, 경고 문구)로 폴백한다. 폴백 중에는 UI에 경고를 띄우고
/// 조건부 업체를 차단하며, 한도는 코드 내 보수표(rpm/tpm/tpd/월간 포함)와
/// 자체 상한을 그대로 적용한다(경고 문구의 "보수적으로 적용"과 일치).
pub fn load_manifests() -> (Vec<serde_json::Value>, Option<String>) {
    let fallback = |errors: Vec<String>| {
        let warning = format!(
            "업체 정보(매니페스트) 검증에 실패해 안전 폴백으로 시작했습니다. 조건부 업체는 차단되고 한도는 보수적으로 적용됩니다. ({})",
            errors.join("; ")
        );
        eprintln!("PickZero {warning}");
        (Vec::new(), Some(warning))
    };
    match manifest::bundled_manifests() {
        Ok(manifests) => {
            let errors = manifest::cross_check_against_code(
                &manifests,
                &manifest::code_entries_from_providers(),
            );
            if errors.is_empty() {
                (manifests, None)
            } else {
                fallback(errors)
            }
        }
        Err(errors) => fallback(errors),
    }
}

/// `FREEAIHUB_MOCK` 환경변수가 실제로 모의를 켤 수 있는지(0.6.2
/// 보안 감사 L1). 릴리스 빌드에서는 개발자 모드가 꺼져 있으면
/// 환경변수만으로 모의가 켜지지 않는다(게이트 우회 차단).
/// 개발(debug) 빌드는 개발 실행 편의를 위해 그대로 허용한다.
fn mock_env_effective(mock_env: bool, developer_mode: bool, debug_build: bool) -> bool {
    mock_env && (debug_build || developer_mode)
}

/// 동시 스트림 상한. 넘으면 STREAM_LIMIT로 거절한다(한도·연결 폭주 방지).
/// 프로세스 안 카운터와 DB 리스(stream_leases)를 함께 써서 앱을 2개
/// 실행해도 합산 상한을 넘지 않는다.
pub const MAX_CONCURRENT_STREAMS: usize = 2;

/// DB 스트림 리스 만료(초). 스트림 1건 최장(후보 4곳×전체 상한 300초)을
/// 넘기게 잡아 진행 중 리스가 먼저 만료되지 않게 하고, 앱이 강제종료돼
/// 반납을 못 해도 이 시간 뒤에는 자동 회수된다.
pub const STREAM_LEASE_TTL_SECS: i64 = 1800;

mod chat_api;
mod misc;
mod ollama;
mod provider_api;
mod session;

use session::{validate_conversation_id, SessionGuard, SessionSnapshot};
pub use session::{
    SessionStore, MAX_SESSIONS, MAX_SESSION_CHARS, MAX_SESSION_MESSAGES, SESSION_TTL,
};

#[cfg(test)]
use ollama::{detect_ollama_at, parse_ollama_tags};

/// route_preview 응답: 기존 필드 + 분류 결과(classify)를 함께 돌려줘
/// 화면이 classify와 route_preview를 따로 불러 중복 분류하지 않게 한다.
/// 기존 필드는 그대로라 하위호환이다(추가 필드만 생김).
#[derive(serde::Serialize, Clone, Debug)]
pub struct RoutePreviewFull {
    #[serde(flatten)]
    pub preview: RoutePreview,
    pub classify: ClassifyResult,
}

impl std::ops::Deref for RoutePreviewFull {
    type Target = RoutePreview;
    fn deref(&self) -> &RoutePreview {
        &self.preview
    }
}

/// chat_send 응답: 기존 ChatResult 필드 + conversation_id(세션 전송 시).
#[derive(serde::Serialize, Clone, Debug)]
pub struct ChatSendResult {
    #[serde(flatten)]
    pub result: ChatResult,
    pub conversation_id: Option<String>,
}

impl std::ops::Deref for ChatSendResult {
    type Target = ChatResult;
    fn deref(&self) -> &ChatResult {
        &self.result
    }
}

/// chat_stream_start 응답: request_id + 세션/분류 정보(추가 필드, 하위호환).
#[derive(serde::Serialize, Clone, Debug)]
pub struct StreamStartResult {
    pub request_id: String,
    pub conversation_id: Option<String>,
    pub specialty: String,
    pub label: String,
    pub classify: ClassifyResult,
}

/// 비동기 명령(spawn_blocking)·스트리밍 스레드가 공유하므로 복제 가능하게 둔다.
#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Db>,
    pub keys: Arc<KeyStore>,
    mock_env: bool,
    manifests: Arc<Vec<serde_json::Value>>,
    manifest_warning: Option<String>,
    cancels: Arc<CancelRegistry>,
    stream_seq: Arc<AtomicU64>,
    /// 질문 단위 식별자(request_id) 발급 카운터(라우팅 측정용).
    request_seq: Arc<AtomicU64>,
    active_streams: Arc<AtomicUsize>,
    mcp_state: Arc<Mutex<McpState>>,
    /// 메모리 전용 대화 세션(본문 DB 저장 없음).
    sessions: Arc<SessionStore>,
}

impl AppState {
    pub fn new(db: Db) -> Self {
        let (manifests, warning) = load_manifests();
        Self::with_manifests_and_warning(db, manifests, warning)
    }

    pub fn with_manifests(db: Db, manifests: Vec<serde_json::Value>) -> Self {
        // 빈 목록은 폴백 상태로 본다(경고+조건부 차단).
        let warning = if manifests.is_empty() {
            Some(
                "업체 정보(매니페스트)를 불러오지 못해 안전 폴백 중입니다. 조건부 업체는 차단되고 한도는 보수적으로 적용됩니다."
                    .to_string(),
            )
        } else {
            None
        };
        Self::with_manifests_and_warning(db, manifests, warning)
    }

    pub fn with_manifests_and_warning(
        db: Db,
        manifests: Vec<serde_json::Value>,
        manifest_warning: Option<String>,
    ) -> Self {
        let mock_env = std::env::var("FREEAIHUB_MOCK")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        Self {
            db: Arc::new(db),
            keys: Arc::new(KeyStore::new()),
            mock_env,
            manifests: Arc::new(manifests),
            manifest_warning,
            cancels: Arc::new(CancelRegistry::new()),
            stream_seq: Arc::new(AtomicU64::new(0)),
            request_seq: Arc::new(AtomicU64::new(0)),
            active_streams: Arc::new(AtomicUsize::new(0)),
            mcp_state: Arc::new(Mutex::new(McpState::new())),
            sessions: Arc::new(SessionStore::new()),
        }
    }

    fn manifest_for(&self, def: &ProviderDef) -> Option<&serde_json::Value> {
        self.manifests
            .iter()
            .find(|m| m.get("id").and_then(serde_json::Value::as_str) == Some(def.id))
    }

    fn manifest_fallback(&self) -> bool {
        self.manifest_warning.is_some()
    }

    /// 앱 시작 백그라운드 분류 모델 워밍업(0.6.0). 임베딩 엔진·프로토타입
    /// 인덱스 로드를 첫 classify 전에 전용 스레드에서 미리 수행한다.
    /// 프로세스당 1회만 실행하고, 실패해도 앱 동작에는 영향이 없다
    /// (분류는 모델 없이도 규칙층으로 동작한다).
    pub fn warmup_classifier(&self) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            std::thread::spawn(|| {
                let started = Instant::now();
                // 중립 문장 1건으로 엔진 로드+프로토타입 구축+추론 경로를 데운다.
                let _ = classify::classify("안녕하세요");
                eprintln!(
                    "PickZero 분류 모델 워밍업 완료: {}ms (임베딩 사용 가능: {})",
                    started.elapsed().as_millis(),
                    crate::embed::is_available()
                );
            });
        });
    }

    /// 매니페스트 skillScores(분야 24종 -> 0~10)를 후보 점수표로 읽는다.
    /// 직접 JSON을 읽지 않고 manifest::skill_score API로 조회한다(0.6.0 통합).
    /// 매니페스트 폴백(빈 목록) 중에는 빈 표를 돌려줘 rank가 기존
    /// 강점표로 폴백하게 한다(폴백 의미 유지).
    fn skill_scores_for(&self, def: &ProviderDef) -> HashMap<String, f64> {
        if self.manifest_for(def).is_none() {
            return HashMap::new();
        }
        let Some(m) = manifest::typed_for(def.id) else {
            return HashMap::new();
        };
        classify::FIELDS
            .iter()
            .filter_map(|field| {
                let score = manifest::skill_score(m, field.code).filter(|v| v.is_finite())?;
                Some((field.code.to_string(), score.clamp(0.0, 10.0)))
            })
            .collect()
    }

    /// 24분야 코드·라벨 목록(fields_list IPC). 원본은 classify::FIELDS
    /// 하나이며 화면은 이 응답으로 내장 폴백 표를 교체한다.
    pub fn fields_list(&self) -> ApiResult<Vec<FieldView>> {
        Ok(classify::FIELDS
            .iter()
            .map(|field| FieldView {
                code: field.code.to_string(),
                label: field.label.to_string(),
            })
            .collect())
    }

    /// 업체 한도: 매니페스트 limits 우선, 비어 있는 항목은 코드 내 보수표
    /// (manifest::fallback_quota_limits)로 보완한다. 매니페스트 폴백(빈
    /// 목록)에서도 알려진 rpm/tpm/tpd/월간 검사가 사라지지 않는다.
    /// 공식 한도 미공개(unknown) 업체에는 보수적 자체 상한을 적용한다:
    /// nvidia 분당 30회, glm 분당 60회, gemini/custom 분당 10회·하루 100회.
    /// (공식값이 아니라 앱 자체 상한임을 노트·한도 화면에 명시한다.)
    fn limits_for(&self, def: &ProviderDef) -> QuotaLimits {
        let mut limits = self
            .manifest_for(def)
            .map(manifest::quota_limits)
            .unwrap_or_default();
        let fallback = manifest::fallback_quota_limits(def.id);
        limits.rpm = limits.rpm.or(fallback.rpm);
        limits.rpd = limits
            .rpd
            .or(fallback.rpd)
            .or_else(|| def.rpd_limit.and_then(|v| u64::try_from(v).ok()));
        limits.tpm = limits.tpm.or(fallback.tpm);
        limits.tpd = limits.tpd.or(fallback.tpd);
        limits.neurons_per_day = limits.neurons_per_day.or(fallback.neurons_per_day);
        limits.monthly_requests = limits.monthly_requests.or(fallback.monthly_requests);
        limits.monthly_tokens = limits.monthly_tokens.or(fallback.monthly_tokens);
        match def.id {
            "nvidia" => limits.rpm = limits.rpm.or(Some(30)),
            "glm" => limits.rpm = limits.rpm.or(Some(60)),
            "gemini" | "custom" => {
                limits.rpm = limits.rpm.or(Some(10));
                limits.rpd = limits.rpd.or(Some(100));
            }
            _ => {}
        }
        limits
    }

    /// 한도 해석 주의 문구(자체 상한·Neurons). 한도 화면에 표시한다.
    fn limit_note(def: &ProviderDef) -> Option<String> {
        match def.id {
            "nvidia" => Some("공식 한도 미공개라 자체 상한 분당 30회를 적용합니다.".to_string()),
            "glm" => Some("공식 한도 미공개라 자체 상한 분당 60회를 적용합니다.".to_string()),
            "gemini" => Some(
                "공식 한도 미공개라 자체 상한 분당 10회·하루 100회를 적용합니다. 태평양 자정 초기화라 UTC·태평양 경계 중 큰 사용량으로 검사합니다."
                    .to_string(),
            ),
            "custom" => Some(
                "무료 보장 없는 조건부 업체입니다. 자체 상한 분당 10회·하루 100회를 적용합니다."
                    .to_string(),
            ),
            "cloudflare" => Some(
                "하루 10,000 Neurons까지 무료 등급이며 결제수단 등록 계정은 초과분이 과금될 수 있습니다. Neurons는 토큰과 단위가 달라 자동 차단하지 않으니, 한도 초과 응답(429) 시 30초 쿨다운으로 방어합니다."
                    .to_string(),
            ),
            _ => None,
        }
    }

    pub fn mock_active(&self) -> ApiResult<bool> {
        let settings = self.db.settings()?;
        Ok(settings.mock_mode
            || mock_env_effective(self.mock_env, settings.developer_mode, cfg!(debug_assertions)))
    }

    /// 질문 1건의 식별자. 같은 질문의 모든 라우팅 시도 기록이 공유해
    /// 하루 질문 수(COUNT DISTINCT request_id)를 셀 수 있다.
    fn next_request_id(&self, prefix: &str) -> String {
        let seq = self.request_seq.fetch_add(1, Ordering::SeqCst) + 1;
        format!(
            "{prefix}-{}-{}-{seq}",
            std::process::id(),
            chrono::Utc::now().timestamp_millis()
        )
    }

    /// 백엔드 개발자 모드 게이트. 화면에서 숨기는 것만으로는 IPC 직접
    /// 호출을 막을 수 없어, 평가·MCP 허용·모의 설정·라우팅 통계는
    /// DB의 developer_mode가 꺼져 있으면 여기서 거부한다.
    fn require_developer_mode(&self, action: &str) -> ApiResult<()> {
        if self.db.settings()?.developer_mode {
            Ok(())
        } else {
            Err(err(
                "DEVELOPER_MODE_REQUIRED",
                format!(
                    "{action}은(는) 개발자 모드에서만 사용할 수 있습니다. 설정에서 개발자 모드를 켜 주세요."
                ),
            ))
        }
    }

    /// 시도 전에 막힌 질문 1건을 routing_log에 blocked로 남긴다
    /// (하루 질문 수 측정에서 빠지지 않게).
    fn record_blocked_question(
        &self,
        request_id: &str,
        specialty: &str,
        confidence: Option<f64>,
        candidates: Vec<String>,
        mock: bool,
    ) -> ApiResult<()> {
        // 차단 기록은 모의 여부와 무관하게 blocked다(기록 코어 공유).
        chat::record_routing_attempt(
            &self.db,
            &chat::RoutingContext {
                request_id: request_id.to_string(),
                confidence,
                candidates,
            },
            None,
            specialty,
            "blocked",
            0,
            mock,
            None,
        )
    }

    fn def(provider: &str) -> ApiResult<&'static ProviderDef> {
        providers::find(provider).ok_or_else(|| invalid(format!("모르는 업체입니다: {provider}")))
    }

    pub fn app_info(&self) -> ApiResult<AppInfo> {
        Ok(AppInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: std::env::consts::OS.to_string(),
            mock: self.mock_active()?,
            manifest_warning: self.manifest_warning.clone(),
        })
    }

    /// 업체별 현재 상태(주소·모델 오버라이드, 연결, 건강, 오늘 사용량)를 후보로 만든다.
    fn candidates(&self, mock: bool) -> ApiResult<Vec<Candidate>> {
        let now = now_iso();
        let mut out = Vec::new();
        for def in providers::PROVIDERS {
            let state = self.db.provider_state(def.id)?;
            let base_url = state
                .base_url
                .clone()
                .unwrap_or_else(|| def.base_url.to_string());
            let model = state.model.clone().unwrap_or_else(|| def.model.to_string());
            // 키 원문 최소화(0.6.0): 후보 생성에서는 키 저장소를 읽지 않는다.
            // 연결 여부는 DB last4(키 등록 표시)/connected_flag(ollama 키 없음
            // 연결)로 판정하고, 키 원문은 실제 호출 직전에 해당 업체만 읽는다.
            // DB 표시와 달리 키가 사라졌으면 호출 직전 검사에서 차단된다.
            let real_connected = state.last4.is_some() || state.connected_flag;
            let connected = real_connected || mock;
            let today_count = self.db.today_count(def.id)?;
            let excluded = if !connected {
                Some(Excluded::NotConnected)
            } else if let Some(reason) = &state.disabled_reason {
                Some(Excluded::Disabled(reason.clone()))
            } else if state
                .cooldown_until
                .as_ref()
                .map(|until| until.as_str() > now.as_str())
                .unwrap_or(false)
            {
                Some(Excluded::Cooldown(
                    state.cooldown_until.clone().unwrap_or_default(),
                ))
            } else if def.conditional && self.manifest_fallback() {
                // 폴백 중에는 한도 정보를 신뢰할 수 없어 조건부 업체를 차단한다.
                Some(Excluded::ManifestFallback)
            } else if let Err(e) = guard::check_model(def, &base_url, &model) {
                Some(Excluded::GuardBlocked(e))
            } else if !mock
                && def
                    .rpd_limit
                    .map(|limit| today_count >= limit)
                    .unwrap_or(false)
            {
                Some(Excluded::QuotaExceeded)
            } else if def.conditional {
                Some(Excluded::NeedsConfirm)
            } else {
                None
            };
            let mut candidate = Candidate::new(
                def,
                base_url,
                model,
                connected,
                state.last4.clone(),
                today_count,
                excluded,
                self.limits_for(def),
            );
            candidate.skill_scores = self.skill_scores_for(def);
            if let Some(m) = self.manifest_for(def) {
                candidate.cooldown_secs = manifest::on429_seconds(m);
                candidate.reset_pacific = manifest::reset_kind(m) == "pacific-midnight";
            } else if def.id == "gemini" {
                candidate.reset_pacific = true;
            }
            out.push(candidate);
        }
        Ok(out)
    }
}

#[cfg(all(test, not(windows)))]
mod tests;
