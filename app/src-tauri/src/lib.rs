//! PickZero Rust 코어.
//! 화면(TypeScript)은 표시만 하고, 판단·키·네트워크·파일은 이 코어가 맡는다.
//! Tauri 셸은 Windows 빌드에만 포함된다(Linux에서는 코어만 빌드·시험).

pub mod chat;
pub mod classify;
pub mod classify_proto;
pub mod db;
pub mod embed;
pub mod error;
pub mod eval;
pub mod guard;
pub mod keys;
pub mod manifest;
pub mod mcp;
pub mod memory;
pub mod providers;
pub mod quota;
pub mod sensitive;
pub mod service;
pub mod skills;
pub mod stream;
pub mod types;

#[cfg(windows)]
mod commands;

#[cfg(windows)]
pub fn run() {
    use tauri::Manager;

    let result = tauri::Builder::default()
        // 단일 실행(플러그인 순서상 반드시 첫 번째 등록): 이미 실행 중이면
        // 두 번째 프로세스는 여기서 기존 창을 앞으로 가져오게 하고 종료된다.
        // 같은 DB·자격증명을 두 프로세스가 동시에 건드리는 것을 막는다.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            // DB 파일명은 이름 변경(0.6.4) 뒤에도 기존 데이터 유지를 위해 유지한다.
            let db = db::Db::open(&dir.join("freeaihub.db"))
                .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            // 매니페스트는 include_str!로 내장돼 있다(manifest::MANIFEST_JSON).
            // 시작 시 파싱+검증+코드표 대조를 하고, 실패하면 로그를 남기고
            // 안전 폴백(빈 목록, 코드 내 보수 한도표 적용)으로 앱은 계속 뜬다.
            let (manifests, warning) = service::load_manifests();
            let state = service::AppState::with_manifests_and_warning(db, manifests, warning);
            state.load_mcp_state(&dir.join("mcp_state.json"));
            // 분류 모델(임베딩 엔진·프로토타입)을 백그라운드에서 미리 데워
            // 첫 classify/route_preview가 로드 시간을 떠안지 않게 한다.
            state.warmup_classifier();
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_get_info,
            commands::fields_list,
            commands::provider_list,
            commands::provider_set_key,
            commands::ollama_detect,
            commands::provider_delete_key,
            commands::provider_test,
            commands::classify,
            commands::route_preview,
            commands::chat_send,
            commands::chat_stream_start,
            commands::chat_cancel,
            commands::sensitive_scan,
            commands::quota_get,
            commands::history_list,
            commands::history_delete,
            commands::settings_get,
            commands::settings_set,
            commands::onboarding_get,
            commands::onboarding_set,
            commands::eval_run,
            commands::memory_get,
            commands::memory_correct,
            commands::memory_delete,
            commands::memory_clear,
            commands::mcp_list,
            commands::mcp_set_allowed,
            commands::skill_list,
            commands::skill_read,
            commands::routing_stats,
            commands::conversation_clear,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("PickZero 실행 실패: {e}");
    }
}

#[cfg(not(windows))]
pub fn run() {
    // 코어 환경에서도 매니페스트 파싱·검증·대조가 되는지 확인한다(실패 시 로그+폴백).
    let _ = service::load_manifests();
    eprintln!(
        "PickZero 데스크톱 앱은 Windows 빌드 전용입니다. 이 환경에서는 코어 시험(cargo test)만 실행할 수 있습니다."
    );
}
