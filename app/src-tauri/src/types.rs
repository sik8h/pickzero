//! CONTRACT.md IPC 반환 구조체. 필드명은 계약 그대로 snake_case다.
//! 키 원문을 담는 필드는 어디에도 없다.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Clone, Debug)]
pub struct AppInfo {
    pub version: String,
    pub os: String,
    pub mock: bool,
    /// 매니페스트 검증 실패로 안전 폴백 중이면 경고 문구(정상 시 null).
    /// 폴백 중에는 조건부 업체를 차단한다.
    pub manifest_warning: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ProviderView {
    pub id: String,
    pub name: String,
    pub note: String,
    pub key_url: String,
    pub base_url: String,
    pub model: String,
    pub connected: bool,
    pub last4: Option<String>,
    pub conditional: bool,
    pub local: bool,
    pub disabled_reason: Option<String>,
    pub cooldown_until: Option<String>,
    pub today_count: i64,
    pub rpd_limit: Option<i64>,
    /// 매니페스트 warnings 코드(예: auto-charge-risk). 업체 화면에 표시한다.
    pub warnings: Vec<String>,
}

/// ollama_detect 반환. 프론트 OllamaDetect 인터페이스와 같은 형태다.
#[derive(Serialize, Clone, Debug)]
pub struct OllamaDetectResult {
    pub running: bool,
    pub models: Vec<String>,
    pub version: Option<String>,
    pub message: Option<String>,
    /// 모의 모드 결과면 true(실제 로컬 호출 없음).
    pub mock: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct SetKeyResult {
    pub connected: bool,
    pub last4: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct DeleteKeyResult {
    pub connected: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct TestResult {
    pub ok: bool,
    pub latency_ms: i64,
    pub model: String,
    pub message: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ClassifyResult {
    pub code: String,
    pub label: String,
    pub confidence: f64,
    pub tags: Vec<String>,
    pub evidence: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct RouteCandidate {
    pub provider: String,
    pub name: String,
    pub model: String,
    pub score: f64,
    pub connected: bool,
    pub excluded_reason: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct RoutePreview {
    pub specialty: String,
    pub label: String,
    pub tags: Vec<String>,
    pub candidates: Vec<RouteCandidate>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Attempt {
    pub provider: String,
    pub name: String,
    pub model: String,
    pub status: String,
    pub message: String,
    pub latency_ms: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct Answer {
    pub provider: String,
    pub name: String,
    pub model: String,
    pub text: String,
    pub latency_ms: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct ChatResult {
    pub specialty: String,
    pub label: String,
    pub tags: Vec<String>,
    pub attempts: Vec<Attempt>,
    pub answers: Vec<Answer>,
}

#[derive(Serialize, Clone, Debug)]
pub struct QuotaView {
    pub provider: String,
    pub name: String,
    pub today_count: i64,
    pub rpd_limit: Option<i64>,
    pub percent: Option<f64>,
    pub disabled_reason: Option<String>,
    pub cooldown_until: Option<String>,
    pub reset_note: String,
    // 2단계 확장(매니페스트 limits 기준). 한도를 모르면 limit·used 모두 null(정보 없음).
    pub rpm_limit: Option<i64>,
    pub rpm_used: Option<i64>,
    pub tpm_limit: Option<i64>,
    pub tpm_used: Option<i64>,
    /// 월간 요청 수 한도(매니페스트 monthlyCalls).
    pub monthly_limit: Option<i64>,
    pub monthly_used: Option<i64>,
    /// 일일 토큰(TPD) 한도·사용량.
    pub tpd_limit: Option<i64>,
    pub tpd_used: Option<i64>,
    /// Cloudflare Neurons 일일 한도(토큰과 단위가 달라 자동 차단 안 함, 경고 표시용).
    pub neurons_limit: Option<i64>,
    /// 자체 상한·Neurons 등 한도 해석 주의 문구(없으면 null).
    pub limit_note: Option<String>,
    /// 매니페스트 폴백 경고(정상 시 null).
    pub manifest_warning: Option<String>,
    /// 어느 항목이든 현재 사용량이 한도의 80% 이상이면 true.
    /// percent와 같은 기준(현재 사용량/한도)으로 판정한다.
    pub warning: bool,
}

/// 스트리밍 첨부 파일 1건(프론트 File API로 읽은 텍스트). 본문은 저장하지 않는다.
#[derive(Deserialize, Clone, Debug)]
pub struct Attachment {
    pub name: String,
    pub text: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ChatStreamStartResult {
    pub request_id: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ChatCancelResult {
    pub cancelled: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct SensitiveFound {
    pub kind: String,
    pub label: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct SensitiveScanResult {
    pub found: Vec<SensitiveFound>,
}

/// 'chat-stream' 이벤트 페이로드. type은 delta|attempt|done|error.
/// provider는 화면 표시용 업체명이다(프론트 모의 흐름과 동일).
/// error의 message는 "CODE:한국어메시지" 형식이다.
#[derive(Serialize, Clone, Debug)]
pub struct StreamEventPayload {
    pub request_id: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub provider: Option<String>,
    pub text: Option<String>,
    pub message: Option<String>,
    pub specialty: Option<String>,
    pub label: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct HistoryView {
    pub id: i64,
    pub ts: String,
    pub specialty: String,
    pub provider: String,
    pub model: String,
    pub status: String,
    pub preview: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct DeleteHistoryResult {
    pub deleted: i64,
}

/// fields_list 항목: 24분야 코드·라벨(원본 classify::FIELDS).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FieldView {
    pub code: String,
    pub label: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: String,
    pub save_body: bool,
    pub mock_mode: bool,
    pub privacy_first: bool,
    /// 개발자 모드(평가·모의·MCP 화면 표시). 기본 꺼짐, DB 저장(0.6.0).
    pub developer_mode: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".to_string(),
            save_body: false,
            mock_mode: false,
            privacy_first: true,
            developer_mode: false,
        }
    }
}

/// conversation_clear 반환. cleared는 지운 메모리 세션 수다.
#[derive(Serialize, Clone, Debug)]
pub struct ConversationClearResult {
    pub cleared: i64,
    pub conversation_id: Option<String>,
}
