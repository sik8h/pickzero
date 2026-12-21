//! Tauri IPC 명령 껍데기(Windows 빌드 전용). 로직은 service.rs에 있다.
//! 계약 인자명이 snake_case라 rename_all = "snake_case"로 받는다.
//! 키 원문을 반환하는 명령은 만들지 않는다.
//!
//! 무거운 명령(네트워크·키 저장소·DB 조회·쓰기)은 async +
//! spawn_blocking으로 실행해 UI 스레드를 막지 않는다.
//!
//! 동시성 상한 적용 범위(EQ2): async blocking 명령 전부에
//! 명령군 세마포어(HeavyGate)를 건다. 중량 읽기군·업체 키
//! 쓰기군·온보딩/기록/메모리/설정/MCP 쓰기군·닫기군에 더해
//! 전송군(chat_send·chat_stream_start·provider_test)도 전용
//! 게이트(실행 4+대기 0, 초과 즉시 STREAM_LIMIT)로 준비 구간
//! (검증·분류·민감정보·차단기록)까지 포함한 IPC 진입을 묶는다.
//! 실호출 실행 자체는 서비스 DB 리스 상한(MAX_CONCURRENT_STREAMS=2)
//! 과 begin_send_op admitted 상한이 따로 묶는다. 게이트 대기는
//! 30초 상한이 있고, 실행 직전 종료 마감(closing)을 다시 검사해
//! 종료 판정 뒤 큐에서 깨어난 작업이 새로 시작되지 않는다
//! (닫기군 자체만 예외). 동기 명령은 app_get_info·fields_list·
//! chat_cancel 3개만 남았고 전부 짧은 연산이라 세마포어를
//! 걸지 않는다.
//!
//! 종료 마감과의 정합(EN2 A·N1): 전송·업체 테스트 준비 구간과
//! 비리스 쓰기군(키 저장·삭제, 설정, 기록·메모리 삭제 등)은
//! 서비스 작업 게이트로 계수돼 닫기 확인·종료 대기에 보이고,
//! 종료 판정 뒤 시작된 작업은 게이트에서 거부된다. 이 껍데기는
//! 그 판정을 하지 않는다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tauri::{Emitter, State};

use crate::error::{internal, invalid, ApiResult};
use crate::ipc_gate::HeavyGate;
use crate::service::provider_api::ExpectedKey;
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

/// 명령군별 동시성 상한(AU2·DI2·EQ2, ipc_gate.rs). 실행+대기
/// 합계를 넘는 호출은 스레드를 만들지 않고 즉시 거부한다.
static CLASSIFY_GATE: HeavyGate = HeavyGate::new(2, 4);
static READ_GATE: HeavyGate = HeavyGate::new(4, 8);
/// 상태 새로고침군(provider_list·quota_get, EU2 결함7): 무거운
/// 조회가 가벼운 읽기(설정·기록·메모리) 게이트를 소진하지 않게
/// 분리한다. 실행 2+대기 4로 새로고침 폭주도 함께 묶는다.
static STATUS_GATE: HeavyGate = HeavyGate::new(2, 4);
/// 라우팅 통계군(EU2 결함7): 집계 동안 DB Mutex를 쥐므로
/// 실행 1+대기 1로 따로 묶어 다른 읽기를 막지 않는다.
static STATS_GATE: HeavyGate = HeavyGate::new(1, 1);
static SKILL_GATE: HeavyGate = HeavyGate::new(2, 4);
static SCAN_GATE: HeavyGate = HeavyGate::new(2, 4);
static EVAL_GATE: HeavyGate = HeavyGate::new(1, 1);
static OLLAMA_GATE: HeavyGate = HeavyGate::new(1, 2);
/// 업체 키 쓰기군(provider_set_key·provider_delete_key, DI2).
/// 업체별 설정 락은 같은 업체만 직렬화하므로, IPC 폭주로
/// spawn_blocking 스레드·키 저장소 호출이 무한히 쌓이지 않게
/// 명령군 전체 상한을 건다.
static PROVIDER_WRITE_GATE: HeavyGate = HeavyGate::new(2, 4);
/// 온보딩·기록·메모리·설정·MCP 쓰기군(EQ2 결함4). 종전 동기
/// 명령이라 메인 스레드를 붙잡던 DB 쓰기를 async+게이트로 옮긴다.
static WRITE_GATE: HeavyGate = HeavyGate::new(2, 4);
/// 전송군(chat_send·chat_stream_start·provider_test, EQ2 결함1).
/// 실호출은 DB 리스 2개가 묶지만 준비 구간(검증·분류·민감정보·
/// 차단기록)은 리스 전이라, IPC 진입 자체를 실행 4+대기 0으로
/// 묶고 초과분은 스레드를 만들지 않고 STREAM_LIMIT로 거부한다.
static SEND_GATE: HeavyGate = HeavyGate::with_error(
    4,
    0,
    "STREAM_LIMIT",
    "지금 동시에 진행 중인 전송이 많습니다. 진행 중인 전송이 끝난 뒤 다시 보내 주세요.",
);
/// 닫기군(app_close_after_cancel, DI2): 동시 종료 경로는 1개만
/// 열고 겹친 호출은 대기 없이 즉시 거부한다.
static CLOSE_GATE: HeavyGate = HeavyGate::new(1, 0);

async fn blocking_limited<T, F>(
    gate: &'static HeavyGate,
    closing: Arc<AtomicBool>,
    work: F,
) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> ApiResult<T> + Send + 'static,
{
    // 예약은 스레드를 만들기 전에 즉시 판정한다(초과 즉시 거부).
    // 종료 마감은 예약 전·실행 직전 두 번 검사한다(EQ2 결함6·SU7).
    gate.check_open(closing.load(Ordering::SeqCst))?;
    let reservation = gate.try_reserve()?;
    blocking(move || reservation.run_checked(|| !closing.load(Ordering::SeqCst), work)?).await
}

/// 닫기군 전용: 종료 마감 중에도 실행돼야 하므로 closing
/// 재검사를 하지 않는다.
async fn blocking_limited_close<T, F>(gate: &'static HeavyGate, work: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> ApiResult<T> + Send + 'static,
{
    let reservation = gate.try_reserve()?;
    blocking(move || reservation.run(work)?).await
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
    blocking_limited(&STATUS_GATE, state.closing_flag(), move || {
        state.provider_list()
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn provider_set_key(
    state: State<'_, AppState>,
    provider: String,
    key: String,
    base_url: Option<String>,
    model: Option<String>,
    billing_confirm: Option<bool>,
    force: Option<bool>,
    expected_last4: Option<String>,
    expected_key_state: Option<String>,
) -> ApiResult<SetKeyResult> {
    // 결제 확인이 없으면(생략 포함) service가 BILLING_CONFIRM_REQUIRED로
    // 막는다. 로컬(ollama)만 예외다. force는 unknown 강제 교체
    // 전용 선택 인자다(CU2, 명령 수 불변). expected_last4·
    // expected_key_state는 확인 창에서 본 상태 결합(CAS, EA2)으로,
    // 실행 직전 상태와 다르면 service가 아무것도 바꾸지 않고 거부한다.
    let state = state.inner().clone();
    blocking_limited(&PROVIDER_WRITE_GATE, state.closing_flag(), move || {
        let mut key = key;
        let expected = ExpectedKey {
            last4: expected_last4,
            key_state: expected_key_state,
        };
        let result = state.provider_set_key_cas(
            &provider,
            &key,
            base_url.as_deref(),
            model.as_deref(),
            billing_confirm.unwrap_or(false),
            force.unwrap_or(false),
            &expected,
        );
        // IPC로 받은 키 전문은 사용 뒤 수동 소거한다(EA2).
        crate::keys::wipe_string(&mut key);
        result
    })
    .await
}

/// 내 PC Ollama 자동 감지(127.0.0.1:11434 /api/tags, 외부 호출 없음).
#[tauri::command(rename_all = "snake_case")]
pub async fn ollama_detect(state: State<'_, AppState>) -> ApiResult<OllamaDetectResult> {
    let state = state.inner().clone();
    blocking_limited(&OLLAMA_GATE, state.closing_flag(), move || {
        state.ollama_detect()
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn provider_delete_key(
    state: State<'_, AppState>,
    provider: String,
    confirm: bool,
    force: Option<bool>,
    expected_last4: Option<String>,
    expected_key_state: Option<String>,
) -> ApiResult<DeleteKeyResult> {
    // 파괴적 삭제는 history_clear/memory_clear와 같은 confirm 패턴이다(CO2).
    // confirm 생략은 인자 역직렬화에서, false는 service에서 거부한다.
    // force는 unknown 강제 해제 전용 선택 인자다(CU2, 명령 수 불변).
    // expected_last4·expected_key_state는 확인 결합 CAS다(EA2).
    let state = state.inner().clone();
    blocking_limited(&PROVIDER_WRITE_GATE, state.closing_flag(), move || {
        let expected = ExpectedKey {
            last4: expected_last4,
            key_state: expected_key_state,
        };
        state.provider_delete_key_cas(&provider, confirm, force.unwrap_or(false), &expected)
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn provider_test(
    state: State<'_, AppState>,
    provider: String,
    confirm: Option<bool>,
) -> ApiResult<TestResult> {
    // 조건부 업체는 confirm=true가 없으면 service에서 COST_GUARD_BLOCKED로 막는다.
    let state = state.inner().clone();
    blocking_limited(&SEND_GATE, state.closing_flag(), move || {
        state.provider_test(&provider, confirm.unwrap_or(false))
    })
    .await
}

/// 분류는 임베딩 추론이 있어 비동기(spawn_blocking)로 실행한다(0.6.0).
/// UI 스레드를 막지 않는다.
#[tauri::command(rename_all = "snake_case")]
pub async fn classify(state: State<'_, AppState>, prompt: String) -> ApiResult<ClassifyView> {
    let state = state.inner().clone();
    blocking_limited(&CLASSIFY_GATE, state.closing_flag(), move || {
        state.classify_prompt(&prompt)
    })
    .await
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
    blocking_limited(&CLASSIFY_GATE, state.closing_flag(), move || {
        state.route_preview_full(&prompt, specialty.as_deref())
    })
    .await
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
    sensitive_context_confirm: Option<bool>,
    conversation_id: Option<String>,
    request_id: Option<String>,
    confirmed_providers: Option<Vec<String>>,
) -> ApiResult<ChatSendResult> {
    let state = state.inner().clone();
    blocking_limited(&SEND_GATE, state.closing_flag(), move || {
        state.chat_send_cancellable(
            &prompt,
            specialty.as_deref(),
            &mode,
            confirm,
            attachments,
            sensitive_confirm.unwrap_or(false),
            sensitive_context_confirm.unwrap_or(false),
            conversation_id.as_deref(),
            request_id.as_deref(),
            confirmed_providers,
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
    sensitive_context_confirm: Option<bool>,
    conversation_id: Option<String>,
) -> ApiResult<StreamStartResult> {
    let state = state.inner().clone();
    blocking_limited(&SEND_GATE, state.closing_flag(), move || {
        state.chat_stream_start_with_session(
            &prompt,
            specialty.as_deref(),
            confirm,
            attachments,
            sensitive_confirm.unwrap_or(false),
            sensitive_context_confirm.unwrap_or(false),
            conversation_id.as_deref(),
            move |payload| match app.emit("chat-stream", payload) {
                Ok(()) => true,
                Err(e) => {
                    // emit 실패를 false로 알려 백엔드가 취소·전환 중단하게 한다.
                    crate::diag_log(&format!("PickZero 스트림 이벤트 전송 실패: {e}"));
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

/// 전송 중 창 닫기를 사용자가 확인한 뒤의 종료 경로. 전 요청을 취소하고
/// 취소 기록(usage·부분답변 history 마감)이 끝날 때까지 기다린 뒤 창
/// 기하를 저장하고 종료한다. 시간 초과 시 남은 started 행을 마감하고
/// 그래도 종료한다(cancelled=false는 종료로 응답이 닿지 않을 수 있다).
/// confirm=true 필수이며(DI2, 삭제 confirm 패턴과 정합), 백엔드가
/// CloseRequested로 접수한 닫기 요청 표식이 유효 기간 안에 있을
/// 때만 열린다. 확인 창 없이 IPC를 직접 불러 닫는 우회는
/// service::close_after_cancel이 거부한다. confirm=false는 확인
/// 창 취소 신호로 표식을 지운다.
#[tauri::command(rename_all = "snake_case")]
pub async fn app_close_after_cancel(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    confirm: bool,
) -> ApiResult<ChatCancelResult> {
    use tauri::Manager;
    let state = state.inner().clone();
    let drained = blocking_limited_close(&CLOSE_GATE, move || {
        state.close_after_cancel(confirm, std::time::Duration::from_secs(10))
    })
    .await?;
    if let (Some(window), Ok(dir)) = (app.get_webview_window("main"), app.path().app_data_dir()) {
        crate::save_window_geometry(&window, &dir);
    }
    app.exit(0);
    Ok(ChatCancelResult { cancelled: drained })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn sensitive_scan(
    state: State<'_, AppState>,
    prompt: String,
) -> ApiResult<SensitiveScanResult> {
    let state = state.inner().clone();
    blocking_limited(&SCAN_GATE, state.closing_flag(), move || {
        state.sensitive_scan(&prompt)
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn quota_get(state: State<'_, AppState>) -> ApiResult<Vec<QuotaView>> {
    let state = state.inner().clone();
    blocking_limited(&STATUS_GATE, state.closing_flag(), move || {
        state.quota_get()
    })
    .await
}

/// 최근 200건 목록과 총건수를 한 번에 읽은 원자 스냅샷.
/// 목록·총건수를 따로 조회하면 그 사이 기록 변경으로 서로 어긋난다.
#[tauri::command(rename_all = "snake_case")]
pub async fn history_snapshot(state: State<'_, AppState>) -> ApiResult<HistorySnapshot> {
    let state = state.inner().clone();
    blocking_limited(&READ_GATE, state.closing_flag(), move || {
        state.history_snapshot()
    })
    .await
}

/// 기록 1건 삭제. id는 필수 양의 정수다. 누락·null·NaN은 인자
/// 역직렬화에서 막히고, 0·음수는 백엔드가 거부한다(fail-closed).
/// confirm=true 명시도 필수다(CO2, 삭제 confirm 패턴 통일).
/// 전부삭제는 history_clear 전용 명령으로만 한다.
#[tauri::command(rename_all = "snake_case")]
pub async fn history_delete_one(
    state: State<'_, AppState>,
    id: i64,
    confirm: bool,
) -> ApiResult<DeleteHistoryResult> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.history_delete_one(id, confirm)
    })
    .await
}

/// 기록 전부삭제. confirm=true를 명시하지 않으면 거부한다.
#[tauri::command(rename_all = "snake_case")]
pub async fn history_clear(
    state: State<'_, AppState>,
    confirm: bool,
    expected_total: Option<i64>,
    expected_max_id: Option<i64>,
) -> ApiResult<DeleteHistoryResult> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        // ER2 결함9: 확인값을 함께 보내면 현재와 다를 때 지우지 않는다.
        // 확인값이 없으면 기존 전부삭제 동작을 유지한다.
        match (expected_total, expected_max_id) {
            (Some(total), Some(max_id)) => state.history_clear_expected(confirm, total, max_id),
            (None, None) => state.history_clear(confirm),
            // 확인값이 하나만 오면 plain 삭제로 강등하지 않는다(SB TO2):
            // 확인 의도가 있었는데 검증 없이 전부 지우는 우회를 막는다.
            _ => Err(invalid(
                "기록 전부삭제 확인값(expected_total·expected_max_id)은 둘 다 보내거나 둘 다 생략해야 합니다. 아무것도 지우지 않았습니다.",
            )),
        }
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn settings_get(state: State<'_, AppState>) -> ApiResult<Settings> {
    let state = state.inner().clone();
    blocking_limited(&READ_GATE, state.closing_flag(), move || {
        state.settings_get()
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn settings_set(
    state: State<'_, AppState>,
    theme: Option<String>,
    save_body: Option<bool>,
    mock_mode: Option<bool>,
    privacy_first: Option<bool>,
    developer_mode: Option<bool>,
) -> ApiResult<Settings> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.settings_set(
            theme.as_deref(),
            save_body,
            mock_mode,
            privacy_first,
            developer_mode,
        )
    })
    .await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn onboarding_get(state: State<'_, AppState>) -> ApiResult<crate::memory::Onboarding> {
    let state = state.inner().clone();
    blocking_limited(&READ_GATE, state.closing_flag(), move || {
        state.onboarding_get()
    })
    .await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn onboarding_set(
    state: State<'_, AppState>,
    done: Option<bool>,
    step: Option<i64>,
    provider: Option<String>,
) -> ApiResult<crate::memory::Onboarding> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.onboarding_set(done, step, provider)
    })
    .await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn eval_run(state: State<'_, AppState>) -> ApiResult<crate::eval::EvalReport> {
    let state = state.inner().clone();
    blocking_limited(&EVAL_GATE, state.closing_flag(), move || state.eval_run()).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn memory_get(state: State<'_, AppState>) -> ApiResult<crate::memory::MemoryView> {
    let state = state.inner().clone();
    blocking_limited(&READ_GATE, state.closing_flag(), move || state.memory_get()).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn memory_correct(
    state: State<'_, AppState>,
    from_code: String,
    to_code: String,
    once_key: Option<String>,
) -> ApiResult<crate::memory::Correction> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.memory_correct(&from_code, &to_code, once_key.as_deref())
    })
    .await
}
/// 선호 가중치 수동 성분 개별 해제(AR2+BW2). 교정 학습 성분은 남으며,
/// 그쪽은 memory_delete(교정 기록 삭제)로 사라진다.
#[tauri::command(rename_all = "snake_case")]
pub async fn memory_preference_delete(
    state: State<'_, AppState>,
    code: String,
    confirm: bool,
) -> ApiResult<crate::memory::PreferenceDeleteResult> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.memory_preference_delete(&code, confirm)
    })
    .await
}
/// 교정 기록 1건 삭제. id는 필수 양의 정수다. 누락·null·NaN은
/// 인자 역직렬화에서 막히고 0·음수는 백엔드가 거부한다
/// (fail-closed, 전부삭제로 새지 않음). 전부삭제는 memory_clear 전용.
#[tauri::command(rename_all = "snake_case")]
pub async fn memory_delete(
    state: State<'_, AppState>,
    id: i64,
    confirm: bool,
) -> ApiResult<serde_json::Value> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.memory_delete(id, confirm)
    })
    .await
}
/// 분야 기억 전부삭제. confirm=true를 명시하지 않으면 거부한다.
#[tauri::command(rename_all = "snake_case")]
pub async fn memory_clear(
    state: State<'_, AppState>,
    confirm: bool,
) -> ApiResult<crate::memory::MemoryClearResult> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.memory_clear(confirm)
    })
    .await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn mcp_list(state: State<'_, AppState>) -> ApiResult<Vec<crate::mcp::McpEntryView>> {
    let state = state.inner().clone();
    blocking_limited(&READ_GATE, state.closing_flag(), move || state.mcp_list()).await
}
#[tauri::command(rename_all = "snake_case")]
pub async fn mcp_set_allowed(
    state: State<'_, AppState>,
    id: String,
    allowed: bool,
) -> ApiResult<crate::mcp::McpEntryView> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.mcp_set_allowed(&id, allowed)
    })
    .await
}

/// 로컬 스킬 목록(제목·설명만, 본문 미포함). 스크립트 실행 없음.
#[tauri::command(rename_all = "snake_case")]
pub async fn skill_list(
    state: State<'_, AppState>,
    root: String,
) -> ApiResult<crate::skills::SkillListResult> {
    let closing = state.inner().closing_flag();
    blocking_limited(&SKILL_GATE, closing, move || {
        crate::skills::list_skills(&root)
    })
    .await
}

/// 선택한 스킬 본문 읽기(텍스트만). 화면이 첨부로 붙여 민감정보 검사를 경유한다.
#[tauri::command(rename_all = "snake_case")]
pub async fn skill_read(
    state: State<'_, AppState>,
    root: String,
    id: String,
) -> ApiResult<crate::skills::SkillBody> {
    let closing = state.inner().closing_flag();
    blocking_limited(&SKILL_GATE, closing, move || {
        crate::skills::read_skill(&root, &id)
    })
    .await
}

/// 라우팅 측정 집계. 개발자 모드가 꺼져 있으면 service가 거부한다.
#[tauri::command(rename_all = "snake_case")]
pub async fn routing_stats(
    state: State<'_, AppState>,
    days: Option<i64>,
) -> ApiResult<crate::db::RoutingStats> {
    let state = state.inner().clone();
    blocking_limited(&STATS_GATE, state.closing_flag(), move || {
        state.routing_stats(days)
    })
    .await
}

/// 메모리 대화 세션 삭제. 새 대화 시작 시 화면이 옛 id로 호출한다.
/// conversation_id를 생략(또는 빈 값)한 전부삭제는 confirm_all=true를
/// 명시하지 않으면 거부한다(CO2 fail-open 제거). 단건 삭제는 id
/// 검증만으로 되고 confirm_all은 무시한다.
#[tauri::command(rename_all = "snake_case")]
pub async fn conversation_clear(
    state: State<'_, AppState>,
    conversation_id: Option<String>,
    confirm_all: Option<bool>,
) -> ApiResult<ConversationClearResult> {
    let state = state.inner().clone();
    blocking_limited(&WRITE_GATE, state.closing_flag(), move || {
        state.conversation_clear(conversation_id.as_deref(), confirm_all.unwrap_or(false))
    })
    .await
}
