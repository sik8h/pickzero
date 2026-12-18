//! Tauri IPC 명령 껍데기(Windows 빌드 전용). 로직은 service.rs에 있다.
//! 계약 인자명이 snake_case라 rename_all = "snake_case"로 받는다.
//! 키 원문을 반환하는 명령은 만들지 않는다.
//!
//! 무거운 명령(네트워크·키 저장소·DB 조회)은 async + spawn_blocking으로
//! 실행해 UI 스레드를 막지 않는다.

use tauri::{Emitter, State};

use crate::error::{internal, ApiResult};
use crate::service::{AppState, ChatSendResult, RoutePreviewFull, StreamStartResult};
use crate::types::*;

/// 블로킹 작업을 전용 스레드에서 실행한다.
async fn blocking<T, F>(work: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> ApiResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| internal(format!("작업 스레드가 중단됐습니다: {e}")))?
}

#[tauri::command(rename_all = "snake_case")]
pub fn app_get_info(state: State<'_, AppState>) -> ApiResult<AppInfo> {
    state.app_info()
}

/// 24분야 코드·라벨 목록. 원본은 classify::FIELDS 하나다.
#[tauri::command(rename_all = "snake_case")]
pub fn fields_list(state: State<'_, AppState>) -> ApiResult<Vec<FieldView>> {
    state.fields_list()
}

#[tauri::command(rename_all = "snake_case")]
pub async fn provider_list(state: State<'_, AppState>) -> ApiResult<Vec<ProviderView>> {
    let state = state.inner().clone();
    blocking(move || state.provider_list()).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn provider_set_key(
    state: State<'_, AppState>,
    provider: String,
    key: String,
    base_url: Option<String>,
    model: Option<String>,
    billing_confirm: Option<bool>,
) -> ApiResult<SetKeyResult> {
    // 결제 확인이 없으면(생략 포함) service가 BILLING_CONFIRM_REQUIRED로
    // 막는다. 로컬(ollama)만 예외다.
    let state = state.inner().clone();
    blocking(move || {
        state.provider_set_key(
            &provider,
            &key,
            base_url.as_deref(),
            model.as_deref(),
            billing_confirm.unwrap_or(false),
        )
    })
    .await
}

/// 내 PC Ollama 자동 감지(127.0.0.1:11434 /api/tags, 외부 호출 없음).
#[tauri::command(rename_all = "snake_case")]
pub async fn ollama_detect(state: State<'_, AppState>) -> ApiResult<OllamaDetectResult> {
    let state = state.inner().clone();
    blocking(move || state.ollama_detect()).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn provider_delete_key(
    state: State<'_, AppState>,
    provider: String,
) -> ApiResult<DeleteKeyResult> {
    let state = state.inner().clone();
    blocking(move || state.provider_delete_key(&provider)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn provider_test(
    state: State<'_, AppState>,
    provider: String,
    confirm: Option<bool>,
) -> ApiResult<TestResult> {
    // 조건부 업체는 confirm=true가 없으면 service에서 COST_GUARD_BLOCKED로 막는다.
    let state = state.inner().clone();
    blocking(move || state.provider_test(&provider, confirm.unwrap_or(false))).await
}

/// 분류는 임베딩 추론이 있어 비동기(spawn_blocking)로 실행한다(0.6.0).
/// UI 스레드를 막지 않는다.
#[tauri::command(rename_all = "snake_case")]
pub async fn classify(state: State<'_, AppState>, prompt: String) -> ApiResult<ClassifyResult> {
    let state = state.inner().clone();
    blocking(move || state.classify_prompt(&prompt)).await
}

/// 응답에 분류 결과(classify)를 함께 담아 화면의 중복 분류를 없앤다.
/// 기존 필드는 그대로다(추가 필드만 생김, 하위호환).
#[tauri::command(rename_all = "snake_case")]
pub async fn route_preview(
    state: State<'_, AppState>,
    prompt: String,
    specialty: Option<String>,
) -> ApiResult<RoutePreviewFull> {
    let state = state.inner().clone();
    blocking(move || state.route_preview_full(&prompt, specialty.as_deref())).await
}

/// conversation_id(선택)를 주면 메모리 대화 세션으로 이어 보낸다.
/// 생략하면 기존 단발 전송과 같고, 응답 기존 필드는 그대로다.
#[tauri::command(rename_all = "snake_case")]
pub async fn chat_send(
    state: State<'_, AppState>,
    prompt: String,
    specialty: Option<String>,
    mode: String,
    confirm: bool,
    attachments: Option<Vec<Attachment>>,
    sensitive_confirm: Option<bool>,
    conversation_id: Option<String>,
) -> ApiResult<ChatSendResult> {
    let state = state.inner().clone();
    blocking(move || {
        state.chat_send_with_session(
            &prompt,
            specialty.as_deref(),
            &mode,
            confirm,
            attachments,
            sensitive_confirm.unwrap_or(false),
            conversation_id.as_deref(),
        )
    })
    .await
}

/// 스트리밍 시작. 실행은 service가 작업 스레드로 띄우고,
/// 진행 상황은 'chat-stream' 이벤트로 보낸다.
/// conversation_id(선택)를 주면 메모리 대화 세션으로 이어 보낸다.
/// 응답은 request_id에 세션·분류 정보를 더한 형태다(기존 필드 유지).
#[tauri::command(rename_all = "snake_case")]
pub async fn chat_stream_start(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    prompt: String,
    specialty: Option<String>,
    confirm: bool,
    attachments: Option<Vec<Attachment>>,
    sensitive_confirm: Option<bool>,
    conversation_id: Option<String>,
) -> ApiResult<StreamStartResult> {
    let state = state.inner().clone();
    blocking(move || {
        state.chat_stream_start_with_session(
            &prompt,
            specialty.as_deref(),
            confirm,
            attachments,
            sensitive_confirm.unwrap_or(false),
            conversation_id.as_deref(),
            move |payload| match app.emit("chat-stream", payload) {
                Ok(()) => true,
                Err(e) => {
                    // emit 실패를 false로 알려 백엔드가 취소·전환 중단하게 한다.
                    eprintln!("FreeAIHub 스트림 이벤트 전송 실패: {e}");
                    false
                }
            },
        )
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub fn chat_cancel(state: State<'_, AppState>, request_id: String) -> ApiResult<ChatCancelResult> {
    state.chat_cancel(&request_id)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn sensitive_scan(
    state: State<'_, AppState>,
    prompt: String,
) -> ApiResult<SensitiveScanResult> {
    let state = state.inner().clone();
    blocking(move || state.sensitive_scan(&prompt)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn quota_get(state: State<'_, AppState>) -> ApiResult<Vec<QuotaView>> {
    let state = state.inner().clone();
    blocking(move || state.quota_get()).await
}

#[tauri::command(rename_all = "snake_case")]
pub fn history_list(state: State<'_, AppState>) -> ApiResult<Vec<HistoryView>> {
    state.history_list()
}

#[tauri::command(rename_all = "snake_case")]
pub fn history_delete(
    state: State<'_, AppState>,
    id: Option<i64>,
) -> ApiResult<DeleteHistoryResult> {
    state.history_delete(id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn settings_get(state: State<'_, AppState>) -> ApiResult<Settings> {
    state.settings_get()
}

#[tauri::command(rename_all = "snake_case")]
pub fn settings_set(
    state: State<'_, AppState>,
    theme: Option<String>,
    save_body: Option<bool>,
    mock_mode: Option<bool>,
    privacy_first: Option<bool>,
    developer_mode: Option<bool>,
) -> ApiResult<Settings> {
    state.settings_set(
        theme.as_deref(),
        save_body,
        mock_mode,
        privacy_first,
        developer_mode,
    )
}

#[tauri::command(rename_all = "snake_case")]
pub fn onboarding_get(state: State<'_, AppState>) -> ApiResult<crate::memory::Onboarding> {
    state.onboarding_get()
}
#[tauri::command(rename_all = "snake_case")]
pub fn onboarding_set(
    state: State<'_, AppState>,
    done: Option<bool>,
    step: Option<i64>,
) -> ApiResult<crate::memory::Onboarding> {
    state.onboarding_set(done, step)
}
#[tauri::command(rename_all = "snake_case")]
pub async fn eval_run(state: State<'_, AppState>) -> ApiResult<crate::eval::EvalReport> {
    let state = state.inner().clone();
    blocking(move || state.eval_run()).await
}
#[tauri::command(rename_all = "snake_case")]
pub fn memory_get(state: State<'_, AppState>) -> ApiResult<crate::memory::MemoryView> {
    state.memory_get()
}
#[tauri::command(rename_all = "snake_case")]
pub fn memory_correct(
    state: State<'_, AppState>,
    from_code: String,
    to_code: String,
) -> ApiResult<crate::memory::Correction> {
    state.memory_correct(&from_code, &to_code)
}
#[tauri::command(rename_all = "snake_case")]
pub fn memory_delete(state: State<'_, AppState>, id: Option<i64>) -> ApiResult<serde_json::Value> {
    state.memory_delete(id)
}
#[tauri::command(rename_all = "snake_case")]
pub fn memory_clear(state: State<'_, AppState>) -> ApiResult<crate::memory::MemoryClearResult> {
    state.memory_clear()
}
#[tauri::command(rename_all = "snake_case")]
pub fn mcp_list(state: State<'_, AppState>) -> ApiResult<Vec<crate::mcp::McpEntryView>> {
    state.mcp_list()
}
#[tauri::command(rename_all = "snake_case")]
pub fn mcp_set_allowed(
    state: State<'_, AppState>,
    id: String,
    allowed: bool,
) -> ApiResult<crate::mcp::McpEntryView> {
    state.mcp_set_allowed(&id, allowed)
}

/// 로컬 스킬 목록(제목·설명만, 본문 미포함). 스크립트 실행 없음.
#[tauri::command(rename_all = "snake_case")]
pub async fn skill_list(root: String) -> ApiResult<crate::skills::SkillListResult> {
    blocking(move || crate::skills::list_skills(&root)).await
}

/// 선택한 스킬 본문 읽기(텍스트만). 화면이 첨부로 붙여 민감정보 검사를 경유한다.
#[tauri::command(rename_all = "snake_case")]
pub async fn skill_read(root: String, id: String) -> ApiResult<crate::skills::SkillBody> {
    blocking(move || crate::skills::read_skill(&root, &id)).await
}

/// 라우팅 측정 집계. 개발자 모드가 꺼져 있으면 service가 거부한다.
#[tauri::command(rename_all = "snake_case")]
pub async fn routing_stats(
    state: State<'_, AppState>,
    days: Option<i64>,
) -> ApiResult<crate::db::RoutingStats> {
    let state = state.inner().clone();
    blocking(move || state.routing_stats(days)).await
}

/// 메모리 대화 세션 삭제. 새 대화 시작 시 화면이 옛 id로 호출한다.
/// conversation_id를 생략하면 전부 지운다.
#[tauri::command(rename_all = "snake_case")]
pub fn conversation_clear(
    state: State<'_, AppState>,
    conversation_id: Option<String>,
) -> ApiResult<ConversationClearResult> {
    state.conversation_clear(conversation_id.as_deref())
}
