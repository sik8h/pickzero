//! PickZero Rust 코어.
//! 화면(TypeScript)은 표시만 하고, 판단·키·네트워크·파일은 이 코어가 맡는다.
//! Tauri 셸은 Windows 빌드에만 포함된다(Linux에서는 코어만 빌드·시험).

// 진입점(commands·run의 Tauri 셸)은 Windows 전용이라, Linux 코어 빌드에서는
// Windows에서만 닿는 API가 전부 dead_code로 표면화돼(실측 451건) 진짜 죽은
// 코드를 묻는다. 비Windows에서만 허용하고 Windows 빌드에서는 그대로 경고한다.
// classify·classify_proto·eval은 열람 금지 영역이라 pub를 유지한다.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod chat;
pub mod classify;
pub mod classify_proto;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod db;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod embed;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod error;
pub mod eval;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod guard;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod ipc_gate;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod keys;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod manifest;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod mcp;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod memory;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod providers;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod quota;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod sensitive;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod service;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod skills;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod stream;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod types;

#[cfg(windows)]
mod commands;

/// 시작·진단 오류 로그 크기 상한. 넘으면 `.old`로 밀어내고 새로 쓴다
/// (실패가 반복돼도 로그가 무한히 자라지 않는다).
const STARTUP_LOG_MAX_BYTES: u64 = 256 * 1024;

/// 진단 문구 단일 지점 정제(DJ2 결함1): 제어문자(개행·CR·탭·ESC 등)와
/// 줄 구분자(U+2028/U+2029)를 마스킹보다 먼저 제거한다. 뒤에 지우면
/// `sk-<개행>abcd`처럼 토큰이 쪼개져 마스킹 패턴을 피한 뒤 로그·콘솔에서
/// 이어 붙어 보이는 우회가 되고, 개행 자체가 가짜 로그 줄 주입이 된다.
/// ANSI 이스케이프 시퀀스(ESC[..최종바이트)는 통째로 제거해 콘솔 서식
/// 조작과 시퀀스 본문 잔존을 막는다. 마스킹 뒤에도 제어문자가 남지
/// 않게 한 번 더 거르고, 한 건 길이를 4000자로 제한한다.
/// 마스킹 전 입력 상한(EU2 결함8): 출력 상한 4000자의 2배까지만
/// 정제·마스킹한다. 무상한 원문을 정규화·마스킹하면 거대 오류
/// 문구 하나로 CPU·메모리를 소모할 수 있다. 경계 너머는 출력에
/// 닿지 않으므로 잘라도 표시 결과는 같다(마스킹 축소가 커도
/// 8000자 입력에서 4000자 출력이 나오는 경우는 마스킹 대상이
/// 그만큼 많다는 뜻이라 뒤쪽 원문을 더 보여주지 않는다).
const DIAG_SANITIZE_INPUT_MAX_CHARS: usize = 8000;

fn sanitize_diag_message(message: &str) -> String {
    let bounded: String = message
        .chars()
        .take(DIAG_SANITIZE_INPUT_MAX_CHARS)
        .collect();
    let message = bounded.as_str();
    let mut joined = String::with_capacity(message.len());
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI(ESC[)면 최종 바이트(0x40..=0x7e)까지, 그 밖의
            // 이스케이프는 다음 한 글자까지 함께 버린다.
            if chars.peek() == Some(&'[') {
                chars.next();
                for n in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&n) {
                        break;
                    }
                }
            } else {
                let _ = chars.next();
            }
            continue;
        }
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            continue;
        }
        joined.push(c);
    }
    let masked = crate::error::redact_sensitive(&joined, None);
    masked
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
        .take(4000)
        .collect()
}

/// 시작·진단 실패 로그를 데이터 폴더에 덧붙이고 로그 파일 경로를 돌려준다.
/// 릴리스 빌드는 콘솔이 없어 eprintln만으로는 사용자가 원인을 볼 수 없다.
/// 시각은 ISO 8601 UTC로 적고, 비밀·개인정보가 섞일 수 있는 원문은
/// 공통 마스킹(redact_sensitive)을 거치며, 한 건 길이를 제한한다.
/// 로그 동시 기록 잠금(DN2 결함9): 회전·상한 검사·덧붙이기가
/// 스레드끼리 겹치면 줄이 섞이거나 회전이 서로의 기록을 지운다.
static STARTUP_LOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
    /// 로그 기록 재진입 가드(EN2 B). 기록 도중 패닉이 나면 패닉
    /// 훅이 같은 스레드에서 다시 기록을 시도하는데, 잠금을 이미
    /// 쥔 상태라 그대로 들어가면 교착하거나 기록이 겹친다.
    /// 재진입은 거부하고 콘솔·대화상자 안내에 맡긴다.
    static IN_STARTUP_LOG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 재진입 가드 진입. 이미 기록 중이면 None.
fn enter_startup_log() -> Option<StartupLogGuard> {
    IN_STARTUP_LOG.with(|flag| {
        if flag.get() {
            None
        } else {
            flag.set(true);
            Some(StartupLogGuard)
        }
    })
}

struct StartupLogGuard;

impl Drop for StartupLogGuard {
    fn drop(&mut self) {
        IN_STARTUP_LOG.with(|flag| flag.set(false));
    }
}

#[cfg(any(windows, test))]
fn startup_log_reentry_error() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::WouldBlock,
        "시작 오류 로그 기록이 재진입해 건너뜁니다.",
    )
}

/// 로그 한 줄(시각+정제본). 파일 기록 경로들이 공유한다.
fn startup_log_line(message: &str) -> String {
    startup_log_line_sanitized(&sanitize_diag_message(message))
}

/// 이미 정제한 문구로 로그 한 줄을 만든다(EU2 결함8: diag_log가
/// 콘솔용으로 정제한 값을 파일 기록에서 다시 정제하지 않는다).
fn startup_log_line_sanitized(safe: &str) -> String {
    let stamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    format!("[{stamp}] {safe}\n")
}

/// 심볼릭 링크를 따라가 다른 파일에 쓰지 않는다(AS2). 링크면
/// 로그 기록을 거부한다(안내 대화상자는 로그 없이도 뜬다).
fn check_startup_log_path(path: &std::path::Path) -> std::io::Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "시작 오류 로그 경로가 링크이거나 일반 파일이 아닙니다.",
            ));
        }
    }
    Ok(())
}

/// 로그 파일을 열어 링크가 아닌지 열린 핸들 기준으로 재검증하고
/// 한 줄을 쓰고 fsync한다(EU2 결함1·9). 확인 뒤 링크로 교체된
/// 경우: unix는 링크 항목과 열린 파일의 inode 대조, Windows는
/// FILE_FLAG_OPEN_REPARSE_POINT로 링크 자체를 열어 핸들 메타가
/// 링크인지 확인한다(따라가서 대상 파일에 쓰지 않는다).
/// 상한 검사는 호출 쪽 책임이다.
fn write_startup_log_line(
    path: &std::path::Path,
    line: &str,
    truncate: bool,
) -> std::io::Result<()> {
    use std::io::Write;
    check_startup_log_path(path)?;
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true);
    if truncate {
        opts.write(true).truncate(true);
    } else {
        opts.append(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: 심볼릭 링크·정션 자체를 연다.
        opts.custom_flags(0x0020_0000);
    }
    let mut file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let (Ok(link_meta), Ok(file_meta)) = (std::fs::symlink_metadata(path), file.metadata()) {
            if link_meta.file_type().is_symlink() || link_meta.ino() != file_meta.ino() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "시작 오류 로그 경로가 링크로 바뀌어 기록을 거부합니다.",
                ));
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(file_meta) = file.metadata() {
            if file_meta.file_type().is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "시작 오류 로그 경로가 링크로 바뀌어 기록을 거부합니다.",
                ));
            }
        }
    }
    file.write_all(line.as_bytes())?;
    // 전원 손실·강제종료에도 마지막 진단이 남게 fsync한다(EU2 결함9).
    file.sync_all()?;
    Ok(())
}

#[cfg(any(windows, test))]
fn append_startup_log(dir: &std::path::Path, message: &str) -> std::io::Result<std::path::PathBuf> {
    let Some(_reentry) = enter_startup_log() else {
        return Err(startup_log_reentry_error());
    };
    // 패닉 훅도 이 경로를 타므로 잠금 오염(poison)은 풀어서 쓴다.
    let _guard = STARTUP_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    append_startup_log_locked(dir, message, false)
}

/// 패닉 훅용 비차단 기록(EN2 B). 다른 스레드가 로그 잠금을 쥔
/// 채 패닉했거나 이 스레드가 기록 중 패닉한 경우, 잠금을
/// 기다리면 교착하므로 try_lock으로 시도하고 실패하면 회전을
/// 건너뛴 덧붙이기 폴백으로 한 줄만 남긴다.
#[cfg(any(windows, test))]
fn append_startup_log_nonblocking(
    dir: &std::path::Path,
    message: &str,
) -> std::io::Result<std::path::PathBuf> {
    let Some(_reentry) = enter_startup_log() else {
        return Err(startup_log_reentry_error());
    };
    match STARTUP_LOG_LOCK.try_lock() {
        Ok(_guard) => append_startup_log_locked(dir, message, false),
        Err(std::sync::TryLockError::Poisoned(e)) => {
            let _guard = e.into_inner();
            append_startup_log_locked(dir, message, false)
        }
        Err(std::sync::TryLockError::WouldBlock) => {
            // 잠금 없는 폴백 경합 방지(RP 결함13): 폴백끼리도
            // 전용 잠금으로 직렬화한다. 짧게만 기다리고, 그래도
            // 못 잡으면 이 한 줄은 버린다(패닉 훅 교착 방지).
            static FALLBACK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let mut fallback_guard = None;
            for _ in 0..100 {
                match FALLBACK_LOCK.try_lock() {
                    Ok(guard) => {
                        fallback_guard = Some(guard);
                        break;
                    }
                    Err(std::sync::TryLockError::Poisoned(e)) => {
                        fallback_guard = Some(e.into_inner());
                        break;
                    }
                    Err(std::sync::TryLockError::WouldBlock) => {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                }
            }
            let Some(_fallback_guard) = fallback_guard else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "시작 오류 로그 폴백 기록이 경합해 건너뜁니다.",
                ));
            };
            // 폴백도 상한을 지킨다(EU2 결함1): 잠금 경합이 길어지면
            // 회전 없는 덧붙이기가 무상한으로 자랄 수 있었다.
            // 상한을 넘기면 이 한 줄은 버린다(패닉 안내는 콘솔·
            // 대화상자로 따로 나간다).
            std::fs::create_dir_all(dir)?;
            let path = dir.join("startup-error.log");
            let line = startup_log_line(message);
            let current_len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if current_len > 0 && current_len + line.len() as u64 > STARTUP_LOG_MAX_BYTES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "시작 오류 로그가 상한을 넘어 비차단 기록을 건너뜁니다.",
                ));
            }
            write_startup_log_line(&path, &line, false)?;
            Ok(path)
        }
    }
}

/// 잠금을 쥔 상태(또는 폴백 동등 조건)에서의 실제 기록.
fn append_startup_log_locked(
    dir: &std::path::Path,
    message: &str,
    already_sanitized: bool,
) -> std::io::Result<std::path::PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("startup-error.log");
    check_startup_log_path(&path)?;
    let line = if already_sanitized {
        startup_log_line_sanitized(message)
    } else {
        startup_log_line(message)
    };
    // 상한을 넘기게 되면 먼저 회전한다. 회전이 실패해도 무상한으로
    // 덧붙이지 않고 제자리에서 비워 상한을 강제한다(AS2). 비우기까지
    // 실패하면 덧붙이지 않고 오류를 돌려준다.
    let current_len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if current_len > 0 && current_len + line.len() as u64 > STARTUP_LOG_MAX_BYTES {
        let old_path = dir.join("startup-error.log.old");
        // .old가 링크면 rename이 항목을 교체할 뿐 따라가지 않지만,
        // 링크 목적지 회전은 하지 않고 제자리 비우기로 간다.
        let old_is_link = std::fs::symlink_metadata(&old_path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let rotated = !old_is_link && std::fs::rename(&path, &old_path).is_ok();
        if !rotated {
            // 비우기도 링크 재검증을 거친다(EU2 결함1).
            write_startup_log_line(&path, "", true)?;
        }
        // 회전·비우기 뒤에도 상한을 넘으면(경합 등) 덧붙이지 않는다.
        let after_len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if after_len + line.len() as u64 > STARTUP_LOG_MAX_BYTES && after_len > 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "시작 오류 로그가 상한을 넘어 기록을 건너뜁니다.",
            ));
        }
    }
    write_startup_log_line(&path, &line, false)?;
    Ok(path)
}

/// 데이터 폴더를 알 수 없을 때의 임시 로그 폴더. 시작 실패가 폴더
/// 경로 조회 자체에서 나도 로그와 안내가 남게 한다.
fn fallback_log_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("PickZero")
}

/// 1차 폴더 기록이 실패하면 임시 폴더에 재시도한다(EN2 B).
/// 데이터 폴더가 읽기 전용·링크 오염 등으로 막혀 있어도 시작
/// 실패 원인이 어딘가에는 남아야 한다. nonblocking이면 패닉
/// 훅용 비차단 기록을 쓴다.
#[cfg(any(windows, test))]
fn append_startup_log_with_fallback(
    dir: Option<&std::path::Path>,
    fallback: &std::path::Path,
    message: &str,
    nonblocking: bool,
) -> Option<std::path::PathBuf> {
    let append = if nonblocking {
        append_startup_log_nonblocking
    } else {
        append_startup_log
    };
    let primary = dir
        .map(|d| d.to_path_buf())
        .unwrap_or_else(|| fallback.to_path_buf());
    if let Ok(path) = append(&primary, message) {
        return Some(path);
    }
    if primary != fallback {
        return append(fallback, message).ok();
    }
    None
}

/// 런타임 진단 로그 폴더(setup에서 데이터 폴더로 1회 설정).
static DIAG_LOG_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// 진단 로그를 쓸 데이터 폴더를 정한다(setup 초반 1회). 이미 정해졌으면 무시.
pub fn set_diag_log_dir(dir: std::path::PathBuf) {
    let _ = DIAG_LOG_DIR.set(dir);
}

/// 런타임 진단 1건: 콘솔(eprintln)과 함께 startup-error.log에 남긴다.
/// 릴리스 빌드는 콘솔이 없어 eprintln만으로는 진단이 소실되므로,
/// 매니페스트 폴백·분류 저하·기록 정리 실패 같은 운영 진단은 전부
/// 이 경로를 쓴다(마스킹·회전·건당 길이 제한은 append_startup_log 공유).
/// 데이터 폴더를 아직 모르면 임시 폴더 폴백에 남긴다. 시험에서는
/// 실제 폴더를 오염시키지 않게 콘솔만 쓴다.
/// 진단 로그 분당 상한(EU2 결함9): 같은 오류가 폭주하면 로그
/// 회전으로 옛 진단까지 밀어내고 fsync 비용도 쌓인다. 분당
/// 상한을 넘긴 진단은 세어 두었다가 다음 창 첫 기록에 생략
/// 건수를 함께 남긴다. 시작·패닉 실패 기록은 이 제한을 받지
/// 않는다(append_startup_log 직접 경로).
const DIAG_LOG_MAX_PER_MINUTE: u64 = 120;
static DIAG_LOG_WINDOW: std::sync::Mutex<(i64, u64, u64)> = std::sync::Mutex::new((0, 0, 0));

/// (기록 여부, 함께 남길 생략 건수). 창이 바뀌면 생략 건수를 돌려준다.
fn diag_log_rate_allow(now_unix: i64) -> (bool, u64) {
    let mut state = DIAG_LOG_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let window = now_unix.div_euclid(60);
    if state.0 != window {
        let suppressed = state.2;
        *state = (window, 0, 0);
        state.1 = 1;
        return (true, suppressed);
    }
    if state.1 >= DIAG_LOG_MAX_PER_MINUTE {
        state.2 += 1;
        return (false, 0);
    }
    state.1 += 1;
    (true, 0)
}

pub fn diag_log(message: &str) {
    // 콘솔에도 원문을 내지 않는다(DJ2 결함1): 파일과 같은 정제본만 쓴다.
    let safe = sanitize_diag_message(message);
    eprintln!("{safe}");
    if cfg!(test) {
        return;
    }
    let (allowed, suppressed) = diag_log_rate_allow(chrono::Utc::now().timestamp());
    if !allowed {
        return;
    }
    let dir = DIAG_LOG_DIR.get().cloned().unwrap_or_else(fallback_log_dir);
    // 정제본을 그대로 기록한다(EU2 결함8 이중 정제 제거).
    let _ = append_startup_log_sanitized(&dir, &safe);
    if suppressed > 0 {
        let note = format!(
            "[pickzero] 진단 로그 분당 상한({DIAG_LOG_MAX_PER_MINUTE}건)으로 {suppressed}건을 생략했습니다."
        );
        eprintln!("{note}");
        let _ = append_startup_log_sanitized(&dir, &note);
    }
}

/// 정제 완료 문구의 파일 기록(데이터 폴더 실패 시 임시 폴더 재시도).
fn append_startup_log_sanitized(dir: &std::path::Path, safe: &str) -> Option<std::path::PathBuf> {
    let _reentry = enter_startup_log()?;
    let _guard = STARTUP_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(path) = append_startup_log_locked(dir, safe, true) {
        return Some(path);
    }
    let fallback = fallback_log_dir();
    if dir != fallback {
        return append_startup_log_locked(&fallback, safe, true).ok();
    }
    None
}

/// 시작 실패 안내 문구: 원인·데이터 폴더·로그 경로·조치 1줄을 함께 보여준다.
#[cfg(any(windows, test))]
fn format_startup_error(
    error: &str,
    dir: Option<&std::path::Path>,
    log: Option<&std::path::Path>,
) -> String {
    let error = sanitize_diag_message(error);
    let mut out = format!("PickZero를 시작하지 못했습니다.\n\n원인: {error}");
    if let Some(dir) = dir {
        out.push_str(&format!(
            "\n\n데이터 폴더: {}",
            sanitize_diag_message(&dir.display().to_string())
        ));
    }
    if let Some(log) = log {
        out.push_str(&format!(
            "\n오류 로그: {}",
            sanitize_diag_message(&log.display().to_string())
        ));
    }
    out.push_str(
        "\n\n조치: 프로그램을 다시 실행해 보고, 계속 실패하면 위 오류 로그를 확인하거나 PickZero를 재설치해 주세요. 데이터 폴더를 지우면 키·기록이 사라질 수 있으니 지우지 마세요.",
    );
    out
}

/// 플러그인 추가 없이 Win32 MessageBoxW로 시작 실패를 알린다.
/// 한계: 대화상자는 확인 버튼 하나뿐이고, 로그 파일 기록이 실패해도
/// 이 상자 자체는 뜬다(원인 문구는 상자에 직접 들어간다).
#[cfg(windows)]
fn show_startup_error_dialog(message: &str) {
    use std::os::windows::ffi::OsStrExt;
    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(
            hwnd: *mut std::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            kind: u32,
        ) -> i32;
    }
    let text = wide(message);
    let caption = wide("PickZero 시작 실패");
    // MB_ICONERROR = 0x10
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            0x0000_0010,
        );
    }
}

/// 잠금을 기다리지 않고 슬롯 값을 복제한다(EN2 B). 패닉 훅이
/// 잠금을 쥔 스레드에서 불려도 교착하지 않고, 오염된 잠금의
/// 값은 풀어서 읽는다. 못 읽으면 None(임시 폴더 폴백).
#[cfg(any(windows, test))]
fn try_clone_slot<T: Clone>(slot: &std::sync::Mutex<Option<T>>) -> Option<T> {
    match slot.try_lock() {
        Ok(guard) => guard.clone(),
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner().clone(),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// 시작·패닉 실패 공통 보고: 로그(데이터 폴더, 실패하면 임시
/// 폴더 재시도) + 콘솔 + 메시지박스. 어느 경로로 실패해도 같은
/// 안내가 남는다. nonblocking은 패닉 훅 경로용이다(EN2 B).
#[cfg(windows)]
fn report_startup_failure(error: &str, dir: Option<&std::path::Path>, nonblocking: bool) {
    let log = append_startup_log_with_fallback(dir, &fallback_log_dir(), error, nonblocking);
    let message = format_startup_error(error, dir, log.as_deref());
    // 문구는 format_startup_error에서 원인·경로까지 이미 정제됐다
    // (EU2 결함8: 줄마다 다시 정제하지 않는다).
    eprintln!("{message}");
    show_startup_error_dialog(&message);
}

/// 패닉 훅: 패닉도 시작 실패와 같은 로그+안내 경로로 남긴다.
/// 작업 스레드 패닉은 spawn_blocking 등이 잡아낼 수 있어 로그만 남기고,
/// 메인 스레드 패닉(앱이 그대로 죽는 경우)만 대화상자를 1회 띄운다.
#[cfg(windows)]
fn install_panic_hook(
    data_dir: std::sync::Arc<std::sync::Mutex<Option<std::path::PathBuf>>>,
    main_panic_reported: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;
    let main_thread = std::thread::current().id();
    // 메인 스레드 패닉 보고 완료 표식(DN2 결함8): run()이 같은 실패를
    // Err로 다시 받아 로그·대화상자를 이중으로 내지 않게 공유한다.
    let dialog_shown = main_panic_reported;
    // 기본 훅은 패닉 원문을 콘솔에 그대로 찍어 마스킹을 우회하고 기록도
    // 겹치므로 호출하지 않는다(DJ2 결함1·2). 아래 경로가 파일·콘솔·
    // 대화상자를 각각 한 번씩만 남긴다.
    let _previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // 훅 재진입·훅 안 패닉 가드(EN2 B): 보고 도중 다시 패닉이
        // 나면 훅이 겹쳐 교착하거나 프로세스가 abort된다. 같은
        // 스레드의 재진입은 버리고, 보고 본체의 패닉은 잡아낸다.
        thread_local! {
            static IN_PANIC_HOOK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        let entered = IN_PANIC_HOOK.with(|flag| {
            if flag.get() {
                false
            } else {
                flag.set(true);
                true
            }
        });
        if !entered {
            return;
        }
        let data_dir = std::sync::Arc::clone(&data_dir);
        let dialog_shown = std::sync::Arc::clone(&dialog_shown);
        // payload 복제·위치 서식도 catch_unwind 안에서 한다
        // (RP 결함13): 밖에서 패닉하면 재진입 가드가 켜진 채
        // 남아 이후 패닉 보고가 전부 사라진다.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "알 수 없는 패닉".to_string()
            };
            let location = info
                .location()
                .map(|l| format!(" ({}:{}:{})", l.file(), l.line(), l.column()))
                .unwrap_or_default();
            let error = format!("내부 오류(패닉)로 종료됐습니다: {payload}{location}");
            // 잠금을 기다리지 않는다(EN2 B): 패닉한 스레드가 이
            // 잠금을 쥐고 있으면 기다리는 순간 교착이다.
            let dir = try_clone_slot(&data_dir);
            if std::thread::current().id() == main_thread && !dialog_shown.load(Ordering::SeqCst) {
                // 보고가 끝난 뒤에만 표식을 세운다(RP 결함13):
                // 먼저 세우면 보고 도중 패닉 시 run() Err 경로가
                // 같은 실패를 다시 보고하지 못해 안내가 소실된다.
                report_startup_failure(&error, dir.as_deref(), true);
                dialog_shown.store(true, Ordering::SeqCst);
            } else {
                // 파일 1회 + 정제된 콘솔 1회만 남긴다. diag_log를 함께
                // 부르면 파일에 같은 패닉이 두 번 기록된다(DJ2 결함2).
                // 기록은 비차단+임시 폴더 폴백으로 교착을 피한다.
                let _ = append_startup_log_with_fallback(
                    dir.as_deref(),
                    &fallback_log_dir(),
                    &error,
                    true,
                );
                eprintln!("{}", sanitize_diag_message(&format!("PickZero {error}")));
            }
        }));
        IN_PANIC_HOOK.with(|flag| flag.set(false));
    }));
}

/// 웹뷰 내비게이션 허용 판정(CLH·DM2): 앱 자체 오리진만 허용한다.
/// 외부 링크(opener 미도입)는 같은 창 이동을 여기서 차단하고, 새 창은
/// tauri.conf.json의 onNewWindow=deny가 막는다. 허용: 포트 없는
/// tauri://localhost, 포트 없는 http(s)://tauri.localhost(Windows 앱
/// 오리진), about:blank. 호스트가 같아도 비표준 포트는 다른 오리진이라
/// 차단한다(기본 포트는 url.port()가 None이라 통과).
#[cfg(any(windows, test))]
fn navigation_allowed(scheme: &str, host: Option<&str>, port: Option<u16>, url: &str) -> bool {
    url == "about:blank"
        || (port.is_none()
            && ((scheme == "tauri" && host == Some("localhost"))
                || (matches!(scheme, "http" | "https") && host == Some("tauri.localhost"))))
}

/// 창 기하(위치·크기·최대화) 자체 저장본. 물리 픽셀 기준이며
/// 의존성 추가 없이 데이터 폴더 JSON 파일 하나로 보관한다.
#[cfg(any(windows, test))]
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
struct WindowGeometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
}

/// 창 최소 크기. tauri.conf.json의 minWidth/minHeight와 같은
/// 값이며, 복원 하한이 이보다 작으면 창이 최소 크기로 강제
/// 조정되면서 저장본과 어긋난 기하가 다시 저장될 수 있다(EN2 C).
#[cfg(any(windows, test))]
const WINDOW_MIN_WIDTH: u32 = 720;
#[cfg(any(windows, test))]
const WINDOW_MIN_HEIGHT: u32 = 520;

/// 저장할 가치가 있는 기하인지(EN2 C·N7). 최소화 상태의
/// 좌표(Windows는 -32000 부근)나 0 크기는 저장하지 않는다.
/// 다중 모니터의 음수 좌표(-1920 등)는 정상이라 하한을
/// 최소화 표식보다 충분히 아래로 둔다.
#[cfg(any(windows, test))]
fn geometry_plausible(geo: WindowGeometry) -> bool {
    geo.width > 0 && geo.height > 0 && geo.x > -30_000 && geo.y > -30_000
}

/// 저장된 기하가 지금 모니터 구성에서 보이는지 검증하고 크기를
/// 창 최소 크기~상식 범위로 자른다. 어느 모니터와도 최소
/// 100×50px 겹치지 않으면 None(기본 위치·크기로 시작)으로
/// 버린다(모니터 분리 뒤 화면 밖 복원 방지). 버린 저장본 자체는
/// 지우지 않으므로 모니터가 돌아오면 다시 복원된다.
#[cfg(any(windows, test))]
fn validate_window_geometry(
    geo: WindowGeometry,
    monitors: &[(i32, i32, u32, u32)],
) -> Option<WindowGeometry> {
    let width = geo.width.clamp(WINDOW_MIN_WIDTH, 16384);
    let height = geo.height.clamp(WINDOW_MIN_HEIGHT, 16384);
    let visible = monitors.iter().any(|&(mx, my, mw, mh)| {
        // i64로 승격해 계산한다(AS2): 극단 좌표(i32 경계 근처)에서
        // i32 덧셈이 넘치면 디버그 패닉·릴리스 wrap으로 화면 밖
        // 기하가 보이는 것으로 오판될 수 있다.
        let overlap_x = (i64::from(geo.x) + i64::from(width)).min(i64::from(mx) + i64::from(mw))
            - i64::from(geo.x.max(mx));
        let overlap_y = (i64::from(geo.y) + i64::from(height)).min(i64::from(my) + i64::from(mh))
            - i64::from(geo.y.max(my));
        overlap_x >= 100 && overlap_y >= 50
    });
    visible.then_some(WindowGeometry {
        width,
        height,
        ..geo
    })
}

#[cfg(any(windows, test))]
fn load_window_geometry(dir: &std::path::Path) -> Option<WindowGeometry> {
    // 기하 파일 무상한 읽기 방지(RP 결함14): 정상 파일은 수백
    // 바이트라 상한을 넘는 파일은 손상·오염으로 보고 버린다.
    use std::io::Read as _;
    let file = std::fs::File::open(dir.join("window-state.json")).ok()?;
    let mut text = String::new();
    file.take(64 * 1024 + 1).read_to_string(&mut text).ok()?;
    if text.len() > 64 * 1024 {
        return None;
    }
    serde_json::from_str(&text).ok()
}

/// 기하 저장 동시 쓰기 잠금(DN2 결함4): trailing 스레드와 닫기
/// 저장이 겹쳐도 임시 파일이 서로를 덮지 않는다.
#[cfg(any(windows, test))]
static WINDOW_GEOMETRY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(any(windows, test))]
fn write_window_geometry(dir: &std::path::Path, geo: &WindowGeometry) -> std::io::Result<()> {
    let _guard = WINDOW_GEOMETRY_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    write_window_geometry_locked(dir, geo)
}

/// 잠금을 쥔 상태에서의 원자 쓰기. 임시 파일에 쓰고 rename으로
/// 교체해 강제종료가 쓰기 중간에 끼어도 반쪽 JSON이 남지
/// 않는다(DN2 결함4).
#[cfg(any(windows, test))]
fn write_window_geometry_locked(
    dir: &std::path::Path,
    geo: &WindowGeometry,
) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let text = serde_json::to_string(geo).unwrap_or_default();
    let tmp = dir.join("window-state.json.tmp");
    // 임시 경로 심링크 추종 방지(EN2 N7): 기존 항목(잔존 파일·
    // 링크)을 지우고 create_new로만 만든다. 지운 뒤 링크가 다시
    // 심어져도 create_new가 실패해 링크 목적지를 덮지 않는다.
    if std::fs::symlink_metadata(&tmp).is_ok() {
        std::fs::remove_file(&tmp)?;
    }
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    let dest = dir.join("window-state.json");
    // 목적지가 링크면 rename이 링크를 따라가지 않게 먼저 지운다.
    if let Ok(meta) = std::fs::symlink_metadata(&dest) {
        if meta.file_type().is_symlink() {
            std::fs::remove_file(&dest)?;
        }
    }
    std::fs::rename(&tmp, &dest)
}

/// 현재 기하를 저장본과 병합해 저장한다. load-merge-write
/// 전체를 잠금 안에서 수행한다(EN2 C): 잠금 밖에서 읽으면
/// 겹친 저장끼리 옛 저장본 기준으로 병합해 최신 기하를
/// 되돌릴 수 있다. 저장했으면 true.
#[cfg(any(windows, test))]
fn update_window_geometry(
    dir: &std::path::Path,
    current: Option<WindowGeometry>,
    maximized: bool,
) -> std::io::Result<bool> {
    let _guard = WINDOW_GEOMETRY_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some(geo) = merge_window_geometry(load_window_geometry(dir), current, maximized) else {
        return Ok(false);
    };
    write_window_geometry_locked(dir, &geo)?;
    Ok(true)
}

/// 저장할 기하 결정(DN2 결함4). 최대화 상태의 위치·크기는 음수 좌표
/// 등으로 오염될 수 있어 이전 정상 기하를 유지하고 maximized만
/// 갱신하되, 이전 저장본이 없는 첫 최대화에서는 현재 기하라도
/// 저장한다(아무것도 안 남기면 다음 실행에 최대화가 복원되지 않는다).
#[cfg(any(windows, test))]
fn merge_window_geometry(
    prev: Option<WindowGeometry>,
    current: Option<WindowGeometry>,
    maximized: bool,
) -> Option<WindowGeometry> {
    // 최소화 좌표·0 크기 같은 비정상 기하는 병합 재료로 쓰지
    // 않는다(EN2 N7). 옛 버전이 저장한 비정상 저장본도 마찬가지다.
    let prev = prev.filter(|geo| geometry_plausible(*geo));
    let current = current.filter(|geo| geometry_plausible(*geo));
    if maximized {
        prev.or(current).map(|geo| WindowGeometry {
            maximized: true,
            ..geo
        })
    } else {
        current.map(|geo| WindowGeometry {
            maximized: false,
            ..geo
        })
    }
}

/// 기하 저장 스로틀 결정(DN2 결함4): 마지막 저장 뒤 500ms가 지났으면
/// 즉시 저장하고, 아니면 남은 시간 뒤 trailing 저장을 예약한다.
/// trailing이 없으면 스로틀 구간 안의 마지막 이동이 강제종료 때
/// 소실된다.
#[cfg(any(windows, test))]
fn geometry_save_delay_ms(now_ms: u64, last_save_ms: u64) -> u64 {
    500u64.saturating_sub(now_ms.saturating_sub(last_save_ms))
}

/// 복원 결과(EN2 C·N2). 복원이 만든 이동·크기 이벤트가 저장본을
/// 오염시키지 않게 결과별로 저장 억제 시간을 정한다.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GeometryRestore {
    /// 저장본 없음(첫 실행). 억제하지 않는다.
    NoSaved,
    /// 전부 복원됨. 복원 이벤트 메아리만 억제한다.
    Restored,
    /// 일부 단계 실패. 부분 복원 상태로 저장본을 덮지 않게 길게 억제한다.
    PartialFailure,
    /// 저장본이 화면 밖이라 버림. 기본 기하로 저장본을 덮지 않게 길게 억제한다.
    Rejected,
}

#[cfg(any(windows, test))]
fn geometry_suppress_ms(outcome: GeometryRestore) -> u64 {
    match outcome {
        GeometryRestore::NoSaved => 0,
        GeometryRestore::Restored => 750,
        GeometryRestore::PartialFailure | GeometryRestore::Rejected => 2_000,
    }
}

/// 기하 저장 억제 마감 시각(ms). 복원 구간과 그 직후의 이벤트
/// 메아리, 부분 실패·버림 뒤 기본 기하 저장을 막는다(EN2 N2).
/// 닫기 시점 저장도 이 구간 안이면 건너뛰어 저장본을 지킨다.
#[cfg(any(windows, test))]
static GEOMETRY_SUPPRESS_UNTIL_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

#[cfg(any(windows, test))]
fn geometry_now_ms() -> u64 {
    // 벽시계 롤백 방지(RP 결함14): 억제·스로틀은 상대 시간만
    // 필요하므로 단조 시계(프로세스 시작 기준)를 쓴다. 벽시계가
    // 뒤로 가면 억제 구간이 그만큼 길어져 사용자 이동 저장이
    // 장시간 막혔다.
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// 복원 직후 기하 기준선(RP 결함14). 억제 구간 이벤트가 복원
/// 메아리(기준선과 같음)인지 사용자 이동(기준선과 다름)인지
/// 가려, 사용자 이동은 억제 종료 뒤 trailing으로 저장한다.
#[cfg(any(windows, test))]
static GEOMETRY_RESTORE_BASELINE: std::sync::Mutex<Option<WindowGeometry>> =
    std::sync::Mutex::new(None);

#[cfg(any(windows, test))]
fn geometry_suppress_until_ms() -> u64 {
    GEOMETRY_SUPPRESS_UNTIL_MS.load(std::sync::atomic::Ordering::SeqCst)
}

/// 지금부터 ms 동안 기하 저장을 억제한다. 복원 전에는 넉넉히
/// 걸고, 복원 뒤에는 결과별 시간으로 다시 정한다.
#[cfg(any(windows, test))]
fn suppress_geometry_saves_for(ms: u64) {
    use std::sync::atomic::Ordering;
    let until = geometry_now_ms().saturating_add(ms);
    GEOMETRY_SUPPRESS_UNTIL_MS.store(until, Ordering::SeqCst);
}

#[cfg(any(windows, test))]
fn geometry_save_suppressed_at(now_ms: u64, suppress_until_ms: u64) -> bool {
    now_ms < suppress_until_ms
}

#[cfg(any(windows, test))]
fn geometry_save_suppressed_now() -> bool {
    geometry_save_suppressed_at(
        geometry_now_ms(),
        GEOMETRY_SUPPRESS_UNTIL_MS.load(std::sync::atomic::Ordering::SeqCst),
    )
}

/// 창 기하 저장·복원에 필요한 연산. tauri 2.13에서 Manager::get_window가
/// 없어져 WebviewWindow로 얻은 창과 WindowEvent의 Window를 모두 받는다.
#[cfg(windows)]
trait GeometryWindow {
    fn geo_is_minimized(&self) -> tauri::Result<bool>;
    fn geo_is_maximized(&self) -> tauri::Result<bool>;
    fn geo_outer_position(&self) -> tauri::Result<tauri::PhysicalPosition<i32>>;
    fn geo_inner_size(&self) -> tauri::Result<tauri::PhysicalSize<u32>>;
    fn geo_available_monitors(&self) -> tauri::Result<Vec<tauri::Monitor>>;
    fn geo_set_size(&self, size: tauri::Size) -> tauri::Result<()>;
    fn geo_set_position(&self, pos: tauri::Position) -> tauri::Result<()>;
    fn geo_maximize(&self) -> tauri::Result<()>;
}
#[cfg(windows)]
macro_rules! impl_geometry_window {
    ($t:ty) => {
        impl GeometryWindow for $t {
            fn geo_is_minimized(&self) -> tauri::Result<bool> {
                self.is_minimized()
            }
            fn geo_is_maximized(&self) -> tauri::Result<bool> {
                self.is_maximized()
            }
            fn geo_outer_position(&self) -> tauri::Result<tauri::PhysicalPosition<i32>> {
                self.outer_position()
            }
            fn geo_inner_size(&self) -> tauri::Result<tauri::PhysicalSize<u32>> {
                self.inner_size()
            }
            fn geo_available_monitors(&self) -> tauri::Result<Vec<tauri::Monitor>> {
                self.available_monitors()
            }
            fn geo_set_size(&self, size: tauri::Size) -> tauri::Result<()> {
                self.set_size(size)
            }
            fn geo_set_position(&self, pos: tauri::Position) -> tauri::Result<()> {
                self.set_position(pos)
            }
            fn geo_maximize(&self) -> tauri::Result<()> {
                self.maximize()
            }
        }
    };
}
#[cfg(windows)]
impl_geometry_window!(tauri::Window);
#[cfg(windows)]
impl_geometry_window!(tauri::WebviewWindow);

/// 현재 창 기하를 저장한다. 최대화 상태에서는 위치·크기가 음수 좌표
/// 등으로 오염되므로, 이전 정상 기하를 유지하고 maximized만 갱신한다.
/// 최소화 상태와 복원 억제 구간에서는 저장하지 않는다(EN2 C·N2·N7).
#[cfg(windows)]
pub(crate) fn save_window_geometry<W: GeometryWindow>(window: &W, dir: &std::path::Path) {
    if geometry_save_suppressed_now() {
        return;
    }
    if window.geo_is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.geo_is_maximized().unwrap_or(false);
    let current = match (window.geo_outer_position(), window.geo_inner_size()) {
        (Ok(pos), Ok(size)) => Some(WindowGeometry {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized,
        }),
        _ => None,
    };
    // 좌표를 읽는 사이 최소화됐으면 그 좌표를 저장하지 않는다.
    if window.geo_is_minimized().unwrap_or(false) {
        return;
    }
    // load-merge-write 전체가 잠금 안에서 일어난다(EN2 C).
    // 저장 실패 무음 금지(RP 결함16): 닫기 시점 저장 실패도
    // 진단 로그에 남긴다.
    if let Err(e) = update_window_geometry(dir, current, maximized) {
        diag_log(&format!("PickZero 창 기하 저장에 실패했습니다: {e}"));
    }
}

/// 현재 창 기하 읽기(RP 결함14 기준선·사용자 이동 판정용).
#[cfg(windows)]
fn current_window_geometry<W: GeometryWindow>(window: &W) -> Option<WindowGeometry> {
    let maximized = window.geo_is_maximized().unwrap_or(false);
    match (window.geo_outer_position(), window.geo_inner_size()) {
        (Ok(pos), Ok(size)) => Some(WindowGeometry {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized,
        }),
        _ => None,
    }
}

/// 저장된 창 기하를 복원하고 결과를 돌려준다. 모니터 밖 좌표는
/// 검증에서 버려져 기본 위치(중앙)·크기로 시작하되, 저장본
/// 자체는 남겨 모니터가 돌아오면 다시 복원한다(EN2 C).
/// 각 단계는 독립 시도하고 부분 실패를 결과로 알린다.
#[cfg(windows)]
fn restore_window_geometry<W: GeometryWindow>(
    window: &W,
    dir: &std::path::Path,
) -> GeometryRestore {
    let Some(saved) = load_window_geometry(dir) else {
        return GeometryRestore::NoSaved;
    };
    let monitors: Vec<(i32, i32, u32, u32)> = window
        .geo_available_monitors()
        .map(|list| {
            list.iter()
                .map(|m| {
                    let pos = m.position();
                    let size = m.size();
                    (pos.x, pos.y, size.width, size.height)
                })
                .collect()
        })
        .unwrap_or_default();
    let Some(geo) = validate_window_geometry(saved, &monitors) else {
        return GeometryRestore::Rejected;
    };
    let size_ok = window
        .geo_set_size(tauri::Size::Physical(tauri::PhysicalSize {
            width: geo.width,
            height: geo.height,
        }))
        .is_ok();
    let position_ok = window
        .geo_set_position(tauri::Position::Physical(tauri::PhysicalPosition {
            x: geo.x,
            y: geo.y,
        }))
        .is_ok();
    let maximize_ok = !geo.maximized || window.geo_maximize().is_ok();
    if size_ok && position_ok && maximize_ok {
        GeometryRestore::Restored
    } else {
        GeometryRestore::PartialFailure
    }
}

/// 단일실행 콜백 판정(EN2 E). 창이 아직 없으면(시작 구간) 잠시
/// 기다렸다 다시 보고, 종료 마감 중이면 창을 다시 띄우지 않는다.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SingleInstanceDecision {
    Show,
    Retry,
    Suppress,
}

#[cfg(any(windows, test))]
fn single_instance_decision(
    window_present: bool,
    closing: bool,
    setup_ready: bool,
) -> SingleInstanceDecision {
    if closing {
        SingleInstanceDecision::Suppress
    } else if window_present && setup_ready {
        // setup 완료(기하 복원·AppState 등록) 전에는 창을 먼저
        // 띄우지 않는다(RP 결함8): 복원 전 기본 기하로 보였다가
        // 튀고, 그 이벤트가 저장본을 오염시킬 수 있다.
        SingleInstanceDecision::Show
    } else {
        SingleInstanceDecision::Retry
    }
}

#[cfg(windows)]
pub fn run() {
    use std::sync::{Arc, Mutex};
    use tauri::{Emitter, Manager};

    // setup에서 알아낸 데이터 폴더를 실패 처리 쪽과 공유한다(로그 기록용).
    let data_dir: Arc<Mutex<Option<std::path::PathBuf>>> = Arc::new(Mutex::new(None));
    let setup_dir = Arc::clone(&data_dir);
    let event_dir = Arc::clone(&data_dir);
    // 메인 패닉 보고 표식(DN2 결함8): 훅이 보고한 패닉을 run() Err
    // 경로가 다시 보고하지 않게 한다.
    let main_panic_reported = Arc::new(std::sync::atomic::AtomicBool::new(false));
    install_panic_hook(Arc::clone(&data_dir), Arc::clone(&main_panic_reported));
    // 창 이동·크기 변경 저장 스로틀(마지막 저장 시각 ms)+trailing 세대.
    let last_geometry_save = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let geometry_event_seq = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let event_last_geometry_save = Arc::clone(&last_geometry_save);
    let event_geometry_seq = Arc::clone(&geometry_event_seq);
    // setup 완료(기하 복원) 표식(RP 결함8): 단일실행 콜백이
    // 복원 전에 창을 먼저 띄우지 않게 한다.
    let setup_ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let single_setup_ready = Arc::clone(&setup_ready);
    let setup_ready_flag = Arc::clone(&setup_ready);

    let result = tauri::Builder::default()
        // 단일 실행(플러그인 순서상 반드시 첫 번째 등록): 이미 실행 중이면
        // 두 번째 프로세스는 여기서 기존 창을 앞으로 가져오게 하고 종료된다.
        // 같은 DB·자격증명을 두 프로세스가 동시에 건드리는 것을 막는다.
        // 창이 아직 없는 시작 구간에서는 최대 5초 기다렸다 다시
        // 보고(무반응 구간 방지), 각 단계는 독립 시도하며, 종료
        // 마감 중에는 창을 다시 띄우지 않는다(EN2 E). 표시·포커스에
        // 실패하면 작업표시줄 주의 표시로 대체한다.
        .plugin(tauri_plugin_single_instance::init(move |app, _argv, _cwd| {
            use std::sync::atomic::{AtomicBool, Ordering};
            static RETRYING: AtomicBool = AtomicBool::new(false);
            static PENDING: AtomicBool = AtomicBool::new(false);
            // 재시도 중 2차 콜백을 버리지 않는다(RP 결함7):
            // 대기 표식을 남겨 현재 재시도가 끝난 뒤 한 번 더 돈다.
            if RETRYING.swap(true, Ordering::SeqCst) {
                PENDING.store(true, Ordering::SeqCst);
                return;
            }
            let app = app.clone();
            let setup_ready = Arc::clone(&single_setup_ready);
            let spawned = std::thread::Builder::new()
                .name("pickzero-single-instance".to_string())
                .spawn(move || {
                    // spawn 패닉·본체 패닉에도 RETRYING이 영구히
                    // 남지 않게 한다(RP 결함7).
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        loop {
                            PENDING.store(false, Ordering::SeqCst);
                            // 상한 60초(RP 결함7): 시작·DB 복구가
                            // 5초를 넘겨도 재실행이 무반응으로
                            // 사라지지 않는다.
                            let mut shown = false;
                            for _ in 0..600 {
                                let state = app.try_state::<service::AppState>();
                                // 닫기가 완료되지 않은 채 closing만
                                // 남은 상태는 재실행으로 재개한다
                                // (RP 결함3).
                                if let Some(state) = &state {
                                    state.reopen_stale_close_for_relaunch();
                                }
                                let closing = state
                                    .as_ref()
                                    .map(|state| state.is_closing())
                                    .unwrap_or(false);
                                let ready = setup_ready.load(Ordering::SeqCst)
                                    && state.is_some();
                                let window = app.get_webview_window("main");
                                match single_instance_decision(
                                    window.is_some(),
                                    closing,
                                    ready,
                                ) {
                                    SingleInstanceDecision::Suppress => {
                                        shown = true;
                                        break;
                                    }
                                    SingleInstanceDecision::Retry => {
                                        std::thread::sleep(
                                            std::time::Duration::from_millis(100),
                                        );
                                    }
                                    SingleInstanceDecision::Show => {
                                        let window =
                                            window.expect("판정에서 창 존재 확인");
                                        let _ = window.unminimize();
                                        let ok_show = window.show().is_ok();
                                        let ok_focus = window.set_focus().is_ok();
                                        if !ok_show || !ok_focus {
                                            let _ = window.request_user_attention(
                                                Some(
                                                    tauri::UserAttentionType::Informational,
                                                ),
                                            );
                                        }
                                        shown = true;
                                        break;
                                    }
                                }
                            }
                            if !shown {
                                diag_log(
                                    "PickZero 재실행 시 기존 창을 찾지 못해 표시하지 못했습니다.",
                                );
                            }
                            if !PENDING.load(Ordering::SeqCst) {
                                break;
                            }
                        }
                    }));
                    RETRYING.store(false, Ordering::SeqCst);
                });
            if let Err(e) = spawned {
                // spawn 실패 시 표식을 풀어 다음 재실행이 다시
                // 시도할 수 있게 한다(RP 결함7).
                RETRYING.store(false, Ordering::SeqCst);
                PENDING.store(false, Ordering::SeqCst);
                diag_log(&format!(
                    "PickZero 재실행 표시 스레드를 시작하지 못했습니다: {e}"
                ));
            }
        }))
        // 외부 URL 내비게이션 가드(CLH): 설정 창에도 적용되는 플러그인
        // on_navigation으로 앱 오리진 밖 이동을 차단한다(opener 미도입).
        // 새 창(target=_blank·window.open)은 tauri.conf.json
        // onNewWindow=deny가 막는다.
        .plugin(
            tauri::plugin::Builder::<_, ()>::new("navigation-guard")
                .on_navigation(|_webview, url| {
                    navigation_allowed(url.scheme(), url.host_str(), url.port(), url.as_str())
                })
                .build(),
        )
        .on_window_event(move |window, event| {
            use tauri::WindowEvent;
            // 잠금 오염 시에도 폴더를 읽는다(기하 저장이 영구히 끊기지 않게).
            let dir = event_dir.lock().unwrap_or_else(|e| e.into_inner()).clone();
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    if let Some(dir) = &dir {
                        save_window_geometry(window, dir);
                    }
                    // 종료 게이트를 먼저 원자적으로 닫고 진행 중 작업
                    // 수를 판정한다(EN2 A). 작업이 0건인 정상 닫기도
                    // 게이트가 닫혀 판정 직후 시작된 전송·쓰기가
                    // 취소·기록 마감 없이 종료에 휩쓸리지 않는다.
                    // 작업이 있으면 무경고 종료를 막고 화면 확인 창을
                    // 띄운다. 확인하면 app_close_after_cancel이 전
                    // 요청 취소+기록 마감 뒤 종료하고, 취소하면
                    // 게이트가 다시 열린다. 부분답변은 취소 경로가
                    // history에 남긴다(save_body 켜진 경우 본문 포함).
                    let state = window
                        .app_handle()
                        .try_state::<service::AppState>()
                        .map(|state| state.inner().clone());
                    let active = state
                        .as_ref()
                        .map(|state| state.begin_close_request())
                        .unwrap_or(0);
                    if active > 0 {
                        api.prevent_close();
                        let _ = window.show();
                        let _ = window.set_focus();
                        if window
                            .emit(
                                "app-close-requested",
                                serde_json::json!({ "active": active }),
                            )
                            .is_err()
                        {
                            // 화면에 닿지 않으면 확인 없이 취소·마감 뒤
                            // 종료한다(창이 영원히 안 닫히는 상태 방지).
                            // spawn 실패 시에도 종료 경로가 사라지지
                            // 않게 그 자리에서 마감한다(RP 결함11).
                            if let Some(state) = state {
                                let app = window.app_handle().clone();
                                let spawned = std::thread::Builder::new()
                                    .name("pickzero-close-fallback".to_string())
                                    .spawn(move || {
                                        state.cancel_all_and_wait(
                                            std::time::Duration::from_secs(10),
                                        );
                                        app.exit(0);
                                    });
                                if let Err(e) = spawned {
                                    diag_log(&format!(
                                        "PickZero 종료 폴백 스레드를 시작하지 못해 그 자리에서 마감합니다: {e}"
                                    ));
                                    if let Some(state) = window
                                        .app_handle()
                                        .try_state::<service::AppState>()
                                    {
                                        state.cancel_all_and_wait(
                                            std::time::Duration::from_secs(10),
                                        );
                                    }
                                    window.app_handle().exit(0);
                                }
                            }
                        } else if let Some(state) = state {
                            // 확인 이벤트 유실·모달 실패 감시(RP 결함4):
                            // emit 성공이 확인 창 표시를 뜻하지 않으므로,
                            // 표식이 유효한 동안 주기적으로 다시 보내고,
                            // 만료되면 게이트를 다시 열어 창을 띄운다.
                            let generation = state.close_generation();
                            let app = window.app_handle().clone();
                            let spawned = std::thread::Builder::new()
                                .name("pickzero-close-watchdog".to_string())
                                .spawn(move || {
                                    loop {
                                        std::thread::sleep(
                                            std::time::Duration::from_secs(5),
                                        );
                                        match state.close_pending_active(generation) {
                                            Some(active) => {
                                                if let Some(window) =
                                                    app.get_webview_window("main")
                                                {
                                                    let _ = window.emit(
                                                        "app-close-requested",
                                                        serde_json::json!({
                                                            "active": active
                                                        }),
                                                    );
                                                }
                                            }
                                            None => break,
                                        }
                                    }
                                    if state.reopen_unfinished_close(generation) {
                                        if let Some(window) =
                                            app.get_webview_window("main")
                                        {
                                            let _ = window.show();
                                            let _ = window.set_focus();
                                        }
                                    }
                                });
                            if let Err(e) = spawned {
                                diag_log(&format!(
                                    "PickZero 닫기 감시 스레드를 시작하지 못했습니다: {e}"
                                ));
                            }
                        }
                    } else if let Some(state) = state {
                        // 작업 0건 닫기 미완료 감시(RP 결함3): EN2
                        // 의도대로 closing은 켜되, 닫기가 완료되지
                        // 않으면 게이트를 다시 열어 창을 띄운다.
                        let generation = state.close_generation();
                        let app = window.app_handle().clone();
                        let spawned = std::thread::Builder::new()
                            .name("pickzero-close-resume".to_string())
                            .spawn(move || {
                                std::thread::sleep(std::time::Duration::from_secs(3));
                                if state.reopen_unfinished_close(generation) {
                                    if let Some(window) =
                                        app.get_webview_window("main")
                                    {
                                        let _ = window.show();
                                        let _ = window.set_focus();
                                    }
                                }
                            });
                        if let Err(e) = spawned {
                            diag_log(&format!(
                                "PickZero 닫기 재개 감시 스레드를 시작하지 못했습니다: {e}"
                            ));
                        }
                    }
                }
                WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                    // 강제종료 뒤에도 기하가 남도록 이동·크기 변경을
                    // 500ms 스로틀로 저장한다. 스로틀 구간 안의 마지막
                    // 이동은 trailing 예약으로 반드시 저장한다(DN2 결함4).
                    let seq =
                        event_geometry_seq.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    // 복원 억제 구간(EN2 N2): 복원이 만든 이벤트
                    // 메아리로 저장본을 오염시키지 않는다. 세대
                    // 번호는 이미 올려 예약된 trailing도 무효화한다.
                    if geometry_save_suppressed_now() {
                        // 억제 구간 사용자 이동 소실 방지(RP 결함14):
                        // 복원 기준선과 다른 기하는 사용자 이동으로
                        // 보고 억제 종료 뒤 trailing 저장을 예약한다.
                        // 기준선과 같으면 복원 메아리라 버린다.
                        let baseline = *GEOMETRY_RESTORE_BASELINE
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let current = current_window_geometry(window);
                        if current.is_some() && current != baseline {
                            if let Some(dir) = dir.clone() {
                                let window = window.clone();
                                let seq_counter = Arc::clone(&event_geometry_seq);
                                let last_save =
                                    Arc::clone(&event_last_geometry_save);
                                let wait = geometry_suppress_until_ms()
                                    .saturating_sub(geometry_now_ms())
                                    + 50;
                                let spawned = std::thread::Builder::new()
                                    .name("pickzero-geometry-trailing".to_string())
                                    .spawn(move || {
                                        std::thread::sleep(
                                            std::time::Duration::from_millis(wait),
                                        );
                                        if seq_counter
                                            .load(std::sync::atomic::Ordering::SeqCst)
                                            != seq
                                        {
                                            return;
                                        }
                                        last_save.store(
                                            geometry_now_ms(),
                                            std::sync::atomic::Ordering::SeqCst,
                                        );
                                        save_window_geometry(&window, &dir);
                                    });
                                if let Err(e) = spawned {
                                    diag_log(&format!(
                                        "PickZero 창 기하 예약 저장을 시작하지 못했습니다: {e}"
                                    ));
                                }
                            }
                        }
                        return;
                    }
                    let now = geometry_now_ms();
                    let last = event_last_geometry_save.load(std::sync::atomic::Ordering::SeqCst);
                    let delay = geometry_save_delay_ms(now, last);
                    if delay == 0 {
                        event_last_geometry_save.store(now, std::sync::atomic::Ordering::SeqCst);
                        if let Some(dir) = &dir {
                            save_window_geometry(window, dir);
                        }
                    } else if let Some(dir) = dir.clone() {
                        // 스레드에는 복사본을 넘긴다. 시작에 실패하면
                        // 아래에서 원본으로 바로 저장해야 한다.
                        let thread_window = window.clone();
                        let thread_dir = dir.clone();
                        let seq_counter = Arc::clone(&event_geometry_seq);
                        let last_save = Arc::clone(&event_last_geometry_save);
                        let spawned = std::thread::Builder::new()
                            .name("pickzero-geometry-trailing".to_string())
                            .spawn(move || {
                            std::thread::sleep(std::time::Duration::from_millis(delay + 50));
                            // 더 새 이동이 왔으면 그쪽 trailing이 저장한다.
                            if seq_counter.load(std::sync::atomic::Ordering::SeqCst) != seq {
                                return;
                            }
                            let now = geometry_now_ms();
                            last_save.store(now, std::sync::atomic::Ordering::SeqCst);
                            save_window_geometry(&thread_window, &thread_dir);
                            });
                        if let Err(e) = spawned {
                            // trailing spawn 실패(RP 결함11): 그
                            // 자리에서 저장해 마지막 이동을 남긴다.
                            diag_log(&format!(
                                "PickZero 창 기하 예약 저장을 시작하지 못해 즉시 저장합니다: {e}"
                            ));
                            save_window_geometry(window, &dir);
                        }
                    }
                }
                _ => {}
            }
        })
        .setup(move |app| {
            let dir = app
                .path()
                .app_data_dir()
                .map_err(|e| -> Box<dyn std::error::Error> {
                    format!("데이터 폴더 경로를 찾지 못했습니다: {e}").into()
                })?;
            *setup_dir.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.clone());
            set_diag_log_dir(dir.clone());
            std::fs::create_dir_all(&dir).map_err(|e| -> Box<dyn std::error::Error> {
                format!("데이터 폴더를 만들지 못했습니다({}): {e}", dir.display()).into()
            })?;
            // DB 파일명은 이름 변경(0.6.4) 뒤에도 기존 데이터 유지를 위해 유지한다.
            let db_path = dir.join("freeaihub.db");
            let db = db::Db::open(&db_path).map_err(|e| -> Box<dyn std::error::Error> {
                format!("데이터베이스를 열지 못했습니다({}): {e}", db_path.display()).into()
            })?;
            // 매니페스트는 include_str!로 내장돼 있다(manifest::MANIFEST_JSON).
            // 시작 시 파싱+검증+코드표 대조를 하고, 실패하면 로그를 남기고
            // 안전 폴백(빈 목록, 코드 내 보수 한도표 적용)으로 앱은 계속 뜬다.
            let state = service::AppState::with_manifest_load(db, service::load_manifests());
            // 이전 실행 강제종료로 started에 남은 usage 행 마감.
            match state.finish_interrupted_usage() {
                Ok(n) if n > 0 => diag_log(&format!(
                    "PickZero 중단된 전송 기록 {n}건을 취소로 마감했습니다."
                )),
                Ok(_) => {}
                Err(e) => diag_log(&format!("PickZero 중단 기록 마감 실패: {e}")),
            }
            state.load_mcp_state(&dir.join("mcp_state.json"));
            // 분류 모델(임베딩 엔진·프로토타입)을 백그라운드에서 미리 데워
            // 첫 classify/route_preview가 로드 시간을 떠안지 않게 한다.
            state.warmup_classifier();
            app.manage(state);
            // 창은 숨긴 채로 시작한다(tauri.conf visible=false,
            // EN2 N9): 기본 위치·크기로 먼저 보였다가 복원 위치로
            // 튀는 구간과 그 이벤트 메아리를 없앤다. 복원 뒤에
            // 표시하고, 복원 결과별로 저장 억제 구간을 정한다.
            if let Some(window) = app.get_webview_window("main") {
                suppress_geometry_saves_for(2_000);
                let outcome = restore_window_geometry(&window, &dir);
                suppress_geometry_saves_for(geometry_suppress_ms(outcome));
                // 복원 기준선(RP 결함14)과 setup 완료 표식
                // (RP 결함8): 기준선 기록 뒤에야 단일실행 표시를
                // 허용한다.
                *GEOMETRY_RESTORE_BASELINE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) =
                    current_window_geometry(&window);
                setup_ready_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                if window.show().is_err() {
                    diag_log("PickZero 시작 창 표시에 실패했습니다.");
                }
                let _ = window.set_focus();
            } else {
                // 메인 창을 못 찾으면 숨은 채로 남지 않게 있는 창을
                // 전부 표시한다(시작 실패로 오인되는 상태 방지).
                diag_log("PickZero 메인 창을 찾지 못해 있는 창을 표시합니다.");
                setup_ready_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                for window in app.webview_windows().values() {
                    let _ = window.show();
                }
            }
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
            commands::app_close_after_cancel,
            commands::sensitive_scan,
            commands::quota_get,
            commands::history_snapshot,
            commands::history_delete_one,
            commands::history_clear,
            commands::settings_get,
            commands::settings_set,
            commands::onboarding_get,
            commands::onboarding_set,
            commands::eval_run,
            commands::memory_get,
            commands::memory_correct,
            commands::memory_preference_delete,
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
        // 메인 스레드 패닉은 훅이 이미 로그+대화상자로 보고했다.
        // 같은 실패를 여기서 다시 보고하지 않는다(DN2 결함8).
        if !main_panic_reported.load(std::sync::atomic::Ordering::SeqCst) {
            // 릴리스는 콘솔이 없으므로 로그 파일 + 메시지박스로 원인을 보여준다.
            // 데이터 폴더를 모르면 임시 폴더에 로그를 남긴다.
            let dir = data_dir.lock().unwrap_or_else(|e| e.into_inner()).clone();
            report_startup_failure(&e.to_string(), dir.as_deref(), false);
        }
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

#[cfg(test)]
mod startup_error_tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        // DT2: pid+태그 고정명은 같은 태그 시험이 겹치거나 이전 실행
        // 잔존물이 있으면 충돌한다. 나노초+순번으로 유일하게 만든다.
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "pickzero-{tag}-test-{}-{nanos}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn startup_log_appends_and_format_includes_paths() {
        let dir = temp_dir("startup-log");
        let log = append_startup_log(&dir, "DB 손상").unwrap();
        let log2 = append_startup_log(&dir, "두 번째 실패").unwrap();
        assert_eq!(log, log2);
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("DB 손상"), "{text}");
        assert!(text.contains("두 번째 실패"), "{text}");
        assert_eq!(text.lines().count(), 2);
        // ISO 8601 UTC 시각 표기.
        assert!(text.contains('T') && text.contains('Z'), "{text}");

        let msg = format_startup_error("DB 손상", Some(&dir), Some(&log));
        assert!(msg.contains("원인: DB 손상"), "{msg}");
        assert!(msg.contains(&dir.display().to_string()), "{msg}");
        assert!(msg.contains(&log.display().to_string()), "{msg}");
        assert!(msg.contains("조치:"), "{msg}");
        // 경로를 모르면 원인과 조치만 보여준다.
        let bare = format_startup_error("폴더 없음", None, None);
        assert!(bare.contains("원인: 폴더 없음"), "{bare}");
        assert!(!bare.contains("\n데이터 폴더:"), "{bare}");
        assert!(bare.contains("조치:"), "{bare}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_log_masks_secrets_and_rotates_over_cap() {
        let dir = temp_dir("startup-mask");
        let log = append_startup_log(
            &dir,
            concat!(
                "실패 api_key=sk",
                "-1234567890abcdef 연락처 test@example.com"
            ),
        )
        .unwrap();
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(!text.contains(concat!("sk", "-1234567890abcdef")), "{text}");
        assert!(!text.contains("test@example.com"), "{text}");

        // 상한을 넘긴 로그는 .old로 회전하고 새 파일에 쓴다.
        std::fs::write(&log, vec![b'x'; (STARTUP_LOG_MAX_BYTES + 1) as usize]).unwrap();
        append_startup_log(&dir, "회전 뒤 실패").unwrap();
        assert!(dir.join("startup-error.log.old").exists());
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("회전 뒤 실패"), "{text}");
        assert_eq!(text.lines().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn diag_sanitize_strips_control_and_masks_split_secret() {
        // DJ2 결함1: 개행·제어문자로 쪼갠 비밀도 마스킹되고, 로그에
        // 가짜 줄이 주입되지 않으며 ANSI 서식이 남지 않는다.
        let dir = temp_dir("diag-sanitize");
        let log = append_startup_log(
            &dir,
            "실패\n[2000-01-01T00:00:00Z] 가짜 api_key=sk-\n1234567890abcdef \u{1b}[31m빨강\u{7} test@example.com\r\n다음줄",
        )
        .unwrap();
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(!text.contains("1234567890abcdef"), "{text}");
        assert!(!text.contains("sk-"), "{text}");
        assert!(!text.contains("test@example.com"), "{text}");
        assert!(!text.contains('\u{1b}'), "{text}");
        assert!(!text.contains("[31m"), "{text}");
        assert!(text.contains("다음줄"), "{text}");
        // 콘솔용 정제본도 같은 규칙이다.
        let safe = sanitize_diag_message("a\tb\u{2028}c\u{85}d");
        assert_eq!(safe, "abcd");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_log_nonblocking_fallback_respects_cap_eu2() {
        // EU2 결함1: 잠금을 다른 스레드가 쥔 동안의 비차단 폴백도
        // 상한을 넘겨 덧붙이지 않는다.
        let dir = temp_dir("startup-nonblocking-cap");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("startup-error.log"),
            vec![b'x'; STARTUP_LOG_MAX_BYTES as usize],
        )
        .unwrap();
        let guard = STARTUP_LOG_LOCK.lock().unwrap();
        let result = append_startup_log_nonblocking(&dir, "폴백 기록");
        drop(guard);
        assert!(result.is_err(), "상한 도달 시 폴백 생략");
        assert_eq!(
            std::fs::metadata(dir.join("startup-error.log"))
                .unwrap()
                .len(),
            STARTUP_LOG_MAX_BYTES
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn diag_sanitize_bounds_input_and_rate_limit_eu2() {
        // EU2 결함8·9: 거대 입력도 출력 상한 안에서 정제되고,
        // 분당 상한을 넘긴 진단은 생략 건수로 집계된다.
        let huge = "가".repeat(200_000);
        assert!(sanitize_diag_message(&huge).chars().count() <= 4000);
        // 전역 상태라 다른 시험과 겹치지 않게 먼 미래 창을 쓴다.
        let base = 4_102_444_800; // 2100-01-01
        let (allowed, _) = diag_log_rate_allow(base);
        assert!(allowed);
        let mut last_allowed = true;
        for _ in 0..DIAG_LOG_MAX_PER_MINUTE {
            last_allowed = diag_log_rate_allow(base).0;
        }
        assert!(!last_allowed, "상한 초과분 생략");
        let (allowed, suppressed) = diag_log_rate_allow(base + 60);
        assert!(allowed);
        assert!(suppressed >= 1, "생략 건수 보고: {suppressed}");
    }

    #[test]
    fn navigation_guard_allows_only_app_origin() {
        assert!(navigation_allowed(
            "tauri",
            Some("localhost"),
            None,
            "tauri://localhost/"
        ));
        assert!(navigation_allowed(
            "http",
            Some("tauri.localhost"),
            None,
            "http://tauri.localhost/index.html"
        ));
        assert!(navigation_allowed(
            "https",
            Some("tauri.localhost"),
            None,
            "https://tauri.localhost/"
        ));
        assert!(navigation_allowed("about", None, None, "about:blank"));
        // DM2: tauri 스킴이라도 호스트가 다르거나 포트가 있으면 차단한다.
        assert!(!navigation_allowed(
            "tauri",
            Some("evil.com"),
            None,
            "tauri://evil.com/"
        ));
        assert!(!navigation_allowed(
            "tauri",
            Some("localhost"),
            Some(8080),
            "tauri://localhost:8080/"
        ));
        assert!(!navigation_allowed(
            "https",
            Some("tauri.localhost"),
            Some(8443),
            "https://tauri.localhost:8443/"
        ));
        assert!(!navigation_allowed(
            "http",
            Some("tauri.localhost"),
            Some(1420),
            "http://tauri.localhost:1420/"
        ));
        // 외부·유사 호스트·위험 스킴은 차단한다.
        assert!(!navigation_allowed(
            "https",
            Some("example.com"),
            None,
            "https://example.com/"
        ));
        assert!(!navigation_allowed(
            "https",
            Some("tauri.localhost.evil.com"),
            None,
            "https://tauri.localhost.evil.com/"
        ));
        assert!(!navigation_allowed(
            "https",
            Some("evil-tauri.localhost"),
            None,
            "https://evil-tauri.localhost/"
        ));
        assert!(!navigation_allowed(
            "file",
            None,
            None,
            "file:///C:/Windows/win.ini"
        ));
        assert!(!navigation_allowed("data", None, None, "data:text/html,hi"));
        assert!(!navigation_allowed(
            "javascript",
            None,
            None,
            "javascript:alert(1)"
        ));
    }

    #[test]
    fn window_geometry_validation_rejects_offscreen_and_clamps() {
        let monitors = [(0, 0, 1920, 1080), (1920, 0, 1920, 1080)];
        let ok = WindowGeometry {
            x: 100,
            y: 50,
            width: 1100,
            height: 760,
            maximized: false,
        };
        assert_eq!(validate_window_geometry(ok, &monitors), Some(ok));
        // 모니터 분리 뒤 화면 밖 좌표는 버린다.
        let off = WindowGeometry { x: 5000, ..ok };
        assert_eq!(validate_window_geometry(off, &monitors), None);
        // 일부만 걸친 창(100x50 미만 겹침)도 버린다.
        let sliver = WindowGeometry { x: -1050, ..ok };
        assert_eq!(validate_window_geometry(sliver, &monitors), None);
        // 비정상 크기는 상식 범위로 자른다.
        let huge = WindowGeometry {
            width: 99999,
            height: 10,
            ..ok
        };
        let clamped = validate_window_geometry(huge, &monitors).unwrap();
        // 하한은 창 최소 크기(720×520)와 같다(EN2 C).
        assert_eq!((clamped.width, clamped.height), (16384, 520));
        // 저장·복원 왕복.
        let dir = temp_dir("window-geo");
        write_window_geometry(&dir, &ok).unwrap();
        assert_eq!(load_window_geometry(&dir), Some(ok));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn startup_log_rejects_symlink_and_caps_on_rotation_failure() {
        // AS2: 로그가 심볼릭 링크면 따라가 쓰지 않고 거부한다.
        let dir = temp_dir("startup-symlink");
        std::fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "원본").unwrap();
        std::os::unix::fs::symlink(&victim, dir.join("startup-error.log")).unwrap();
        assert!(append_startup_log(&dir, "실패").is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "원본");
        let _ = std::fs::remove_dir_all(&dir);

        // 회전이 실패(.old가 디렉터리)해도 상한을 넘겨 자라지 않는다.
        let dir = temp_dir("startup-cap");
        std::fs::create_dir_all(dir.join("startup-error.log.old")).unwrap();
        std::fs::write(
            dir.join("startup-error.log"),
            vec![b'x'; (STARTUP_LOG_MAX_BYTES + 1) as usize],
        )
        .unwrap();
        let log = append_startup_log(&dir, "회전 실패 뒤 기록").unwrap();
        let len = std::fs::metadata(&log).unwrap().len();
        assert!(len <= STARTUP_LOG_MAX_BYTES, "로그 {len}바이트로 상한 초과");
        assert!(std::fs::read_to_string(&log)
            .unwrap()
            .contains("회전 실패 뒤 기록"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_geometry_extreme_coordinates_do_not_wrap() {
        // AS2(DN): i32 경계 좌표에서 덧셈 wrap으로 화면 밖 기하가
        // 보이는 것으로 오판되지 않는다.
        let monitors = [(0, 0, 1920, 1080)];
        for geo in [
            WindowGeometry {
                x: i32::MAX,
                y: 0,
                width: 1100,
                height: 760,
                maximized: false,
            },
            WindowGeometry {
                x: 0,
                y: i32::MAX,
                width: 1100,
                height: 760,
                maximized: false,
            },
            WindowGeometry {
                x: i32::MIN,
                y: i32::MIN,
                width: 16384,
                height: 16384,
                maximized: false,
            },
        ] {
            assert_eq!(validate_window_geometry(geo, &monitors), None, "{geo:?}");
        }
        // 모니터 자체가 극단 좌표에 있어도 겹침 계산이 넘치지 않는다.
        let edge_monitors = [(i32::MAX - 1000, 0, 1920, 1080)];
        let geo = WindowGeometry {
            x: i32::MAX - 1000,
            y: 0,
            width: 1100,
            height: 760,
            maximized: false,
        };
        assert_eq!(validate_window_geometry(geo, &edge_monitors), Some(geo));
    }
    #[test]
    fn startup_log_concurrent_appends_stay_intact() {
        // DN2 결함9: 동시 기록에서도 줄이 섞이거나 소실되지 않는다.
        let dir = temp_dir("startup-concurrent");
        let handles: Vec<_> = (0..8)
            .map(|t| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    for i in 0..25 {
                        append_startup_log(&dir, &format!("스레드{t} 기록{i}")).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let text = std::fs::read_to_string(dir.join("startup-error.log")).unwrap();
        assert_eq!(text.lines().count(), 200, "{text}");
        for t in 0..8 {
            for i in 0..25 {
                assert!(text.contains(&format!("스레드{t} 기록{i}")), "누락 {t}/{i}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_geometry_atomic_merge_and_trailing_delay() {
        // DN2 결함4: 원자 쓰기(임시 파일 잔존 없음)+덮어쓰기 왕복.
        let dir = temp_dir("window-geo-atomic");
        let geo = WindowGeometry {
            x: 10,
            y: 20,
            width: 1100,
            height: 760,
            maximized: false,
        };
        write_window_geometry(&dir, &geo).unwrap();
        let geo2 = WindowGeometry { x: 30, ..geo };
        write_window_geometry(&dir, &geo2).unwrap();
        assert_eq!(load_window_geometry(&dir), Some(geo2));
        assert!(!dir.join("window-state.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);

        // 최대화 첫 저장본: 이전 본이 없어도 현재 기하를 남긴다.
        let current = WindowGeometry {
            x: -8,
            y: -8,
            width: 1936,
            height: 1096,
            maximized: true,
        };
        assert_eq!(
            merge_window_geometry(None, Some(current), true),
            Some(current)
        );
        // 이전 정상 기하가 있으면 그 위치·크기에 maximized만 갱신한다.
        assert_eq!(
            merge_window_geometry(Some(geo), Some(current), true),
            Some(WindowGeometry {
                maximized: true,
                ..geo
            })
        );
        // 비최대화는 현재 기하 그대로, 현재 기하를 모르면 저장하지 않는다.
        assert_eq!(
            merge_window_geometry(Some(geo), Some(geo2), false),
            Some(geo2)
        );
        assert_eq!(merge_window_geometry(Some(geo), None, false), None);
        assert_eq!(merge_window_geometry(None, None, true), None);

        // trailing 지연: 500ms 경과 시 즉시(0), 구간 안이면 남은 시간.
        assert_eq!(geometry_save_delay_ms(1000, 0), 0);
        assert_eq!(geometry_save_delay_ms(1000, 500), 0);
        assert_eq!(geometry_save_delay_ms(1000, 900), 400);
        assert_eq!(geometry_save_delay_ms(1000, 1000), 500);
    }

    #[test]
    fn startup_log_fallback_and_nonblocking_en2() {
        // EN2 B: 1차 폴더가 막히면 임시 폴더에 재시도한다.
        let base = temp_dir("startup-fallback");
        std::fs::create_dir_all(&base).unwrap();
        let blocked = base.join("not-a-dir");
        std::fs::write(&blocked, "파일이라 폴더로 못 쓴다").unwrap();
        let fallback = base.join("fallback");
        let log = append_startup_log_with_fallback(Some(&blocked), &fallback, "폴백 기록", false)
            .expect("폴백 폴더 기록");
        assert_eq!(log, fallback.join("startup-error.log"));
        assert!(std::fs::read_to_string(&log).unwrap().contains("폴백 기록"));
        // 1차가 되면 폴백을 쓰지 않는다.
        let primary = base.join("primary");
        let log = append_startup_log_with_fallback(Some(&primary), &fallback, "1차 기록", true)
            .expect("1차 기록");
        assert_eq!(log, primary.join("startup-error.log"));
        let _ = std::fs::remove_dir_all(&base);

        // 잠금을 쥔 상태의 비차단 기록은 교착 없이 덧붙인다.
        let dir = temp_dir("startup-nonblocking");
        let _held = STARTUP_LOG_LOCK.lock().unwrap();
        let log = append_startup_log_nonblocking(&dir, "잠금 중 패닉 기록").unwrap();
        assert!(std::fs::read_to_string(&log)
            .unwrap()
            .contains("잠금 중 패닉 기록"));
        drop(_held);
        let _ = std::fs::remove_dir_all(&dir);

        // 재진입은 거부된다(기록 중 패닉 훅이 겹치는 경우).
        let _guard = enter_startup_log().expect("첫 진입");
        assert!(enter_startup_log().is_none());
        let dir = temp_dir("startup-reentry");
        assert!(append_startup_log(&dir, "재진입").is_err());
        assert!(append_startup_log_nonblocking(&dir, "재진입").is_err());
        drop(_guard);
        assert!(append_startup_log(&dir, "정상 기록").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn try_clone_slot_does_not_block_en2() {
        // EN2 B: 잠금이 잡혀 있으면 기다리지 않고 None, 오염돼도
        // 값은 읽는다.
        let slot = std::sync::Mutex::new(Some(7));
        assert_eq!(try_clone_slot(&slot), Some(7));
        let held = slot.lock().unwrap();
        assert_eq!(try_clone_slot(&slot), None);
        drop(held);
        let poisoned = std::sync::Arc::new(std::sync::Mutex::new(Some(9)));
        let clone = std::sync::Arc::clone(&poisoned);
        let _ = std::thread::spawn(move || {
            let _guard = clone.lock().unwrap();
            panic!("en2 poison");
        })
        .join();
        assert_eq!(try_clone_slot(&poisoned), Some(9));
    }

    #[test]
    fn window_geometry_update_merge_and_minimized_en2() {
        // EN2 C·N7: load-merge-write가 한 번에 일어나고, 최소화
        // 좌표는 저장본을 덮지 않는다.
        let dir = temp_dir("window-geo-update");
        let normal = WindowGeometry {
            x: 100,
            y: 80,
            width: 1100,
            height: 760,
            maximized: false,
        };
        assert!(update_window_geometry(&dir, Some(normal), false).unwrap());
        assert_eq!(load_window_geometry(&dir), Some(normal));
        // 최소화 좌표(-32000)는 버려지고 저장본이 유지된다.
        let minimized = WindowGeometry {
            x: -32000,
            y: -32000,
            width: 160,
            height: 28,
            maximized: false,
        };
        assert!(!update_window_geometry(&dir, Some(minimized), false).unwrap());
        assert_eq!(load_window_geometry(&dir), Some(normal));
        // 최대화는 이전 정상 기하에 표시만 갱신한다.
        let maximized = WindowGeometry {
            x: -8,
            y: -8,
            width: 1936,
            height: 1096,
            maximized: true,
        };
        assert!(update_window_geometry(&dir, Some(maximized), true).unwrap());
        assert_eq!(
            load_window_geometry(&dir),
            Some(WindowGeometry {
                maximized: true,
                ..normal
            })
        );
        // 동시 업데이트가 겹쳐도 저장본은 둘 중 하나의 온전한 값이다.
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    let geo = WindowGeometry {
                        x: i * 10,
                        ..normal
                    };
                    update_window_geometry(&dir, Some(geo), false).unwrap();
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let saved = load_window_geometry(&dir).unwrap();
        assert!((0..8).any(|i| saved.x == i * 10), "{saved:?}");
        assert_eq!((saved.width, saved.height), (1100, 760));
        let _ = std::fs::remove_dir_all(&dir);

        // 복원 하한은 창 최소 크기와 같고, 억제 시간은 결과별이다.
        let monitors = [(0, 0, 1920, 1080)];
        let small = WindowGeometry {
            x: 0,
            y: 0,
            width: 480,
            height: 360,
            maximized: false,
        };
        let clamped = validate_window_geometry(small, &monitors).unwrap();
        assert_eq!((clamped.width, clamped.height), (720, 520));
        assert_eq!(geometry_suppress_ms(GeometryRestore::NoSaved), 0);
        assert!(geometry_suppress_ms(GeometryRestore::Restored) > 0);
        assert!(
            geometry_suppress_ms(GeometryRestore::PartialFailure)
                > geometry_suppress_ms(GeometryRestore::Restored)
        );
        assert_eq!(
            geometry_suppress_ms(GeometryRestore::Rejected),
            geometry_suppress_ms(GeometryRestore::PartialFailure)
        );
        assert!(geometry_save_suppressed_at(100, 200));
        assert!(!geometry_save_suppressed_at(200, 200));
        // 억제 구간을 걸면 지금 시각 기준으로 억제되고, 0으로
        // 다시 정하면 풀린다.
        suppress_geometry_saves_for(60_000);
        assert!(geometry_save_suppressed_now());
        suppress_geometry_saves_for(0);
        assert!(!geometry_save_suppressed_now());
    }

    #[cfg(unix)]
    #[test]
    fn window_geometry_tmp_symlink_not_followed_en2() {
        // EN2 N7: 임시 경로가 심링크여도 목적지를 덮지 않는다.
        let dir = temp_dir("window-geo-symlink");
        std::fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "원본").unwrap();
        std::os::unix::fs::symlink(&victim, dir.join("window-state.json.tmp")).unwrap();
        let geo = WindowGeometry {
            x: 10,
            y: 20,
            width: 1100,
            height: 760,
            maximized: false,
        };
        write_window_geometry(&dir, &geo).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "원본");
        assert_eq!(load_window_geometry(&dir), Some(geo));
        // 목적지 자체가 링크여도 따라가지 않고 교체한다.
        std::fs::remove_file(dir.join("window-state.json")).unwrap();
        std::os::unix::fs::symlink(&victim, dir.join("window-state.json")).unwrap();
        let geo2 = WindowGeometry { x: 40, ..geo };
        write_window_geometry(&dir, &geo2).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "원본");
        assert_eq!(load_window_geometry(&dir), Some(geo2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_instance_decision_en2() {
        // EN2 E: 창 없음은 재시도, 종료 중은 억제, 그 밖은 표시.
        assert_eq!(
            single_instance_decision(true, false, true),
            SingleInstanceDecision::Show
        );
        assert_eq!(
            single_instance_decision(false, false, true),
            SingleInstanceDecision::Retry
        );
        assert_eq!(
            single_instance_decision(true, true, true),
            SingleInstanceDecision::Suppress
        );
        assert_eq!(
            single_instance_decision(false, true, true),
            SingleInstanceDecision::Suppress
        );
        // RP 결함8: setup 완료 전에는 창이 있어도 표시하지 않는다.
        assert_eq!(
            single_instance_decision(true, false, false),
            SingleInstanceDecision::Retry
        );
    }

    #[test]
    fn window_geometry_oversized_file_rejected_rp() {
        // RP 결함14: 상한 넘는 기하 파일은 읽지 않고 버린다.
        let dir = temp_dir("window-geo-oversized");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("window-state.json"), vec![b'x'; 70 * 1024]).unwrap();
        assert_eq!(load_window_geometry(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
        // 기준선 정적값이 시험 빌드에서도 닿는다.
        let _ = *GEOMETRY_RESTORE_BASELINE.lock().unwrap();
        let _ = geometry_suppress_until_ms();
    }
}

/// DT2: commands.rs 등록·인자 정합 단위 테스트(정적 검사).
/// commands 모듈은 Windows 전용이라 Linux cargo test에서는 컴파일되지
/// 않는다. 그래서 소스를 문자열로 읽어 generate_handler! 등록 목록과
/// #[tauri::command] 함수·rename_all·인자명을 대조한다. 명령 수 34는
/// 계약 고정값이며, 바꾸려면 계약·권한·CONTRACT를 함께 바꿔야 한다.
#[cfg(test)]
mod commands_registration_static_tests {
    fn handler_names(lib_src: &str) -> Vec<String> {
        let start = lib_src
            .find("generate_handler![")
            .expect("generate_handler! 블록");
        let rest = &lib_src[start..];
        let end = rest.find(']').expect("generate_handler! 닫힘");
        rest[..end]
            .split(',')
            .filter_map(|part| {
                let marker = concat!("commands", "::");
                part.find(marker)
                    .map(|pos| part[pos + marker.len()..].trim().to_string())
            })
            .filter(|name| !name.is_empty())
            .collect()
    }

    fn command_fns(cmd_src: &str) -> Vec<(String, Vec<String>)> {
        let mut out = Vec::new();
        let marker = "#[tauri::command";
        let mut rest = cmd_src;
        while let Some(pos) = rest.find(marker) {
            rest = &rest[pos + marker.len()..];
            let attr_end = rest.find(']').expect("command 속성 닫힘");
            let attr = &rest[..attr_end];
            assert!(
                attr.contains("rename_all") && attr.contains("\"snake_case\""),
                "rename_all snake_case 누락: {attr}"
            );
            let fn_pos = rest.find("fn ").expect("command 함수");
            let after_fn = &rest[fn_pos + 3..];
            let paren = after_fn.find('(').expect("command 인자 괄호");
            let name = after_fn[..paren].trim().to_string();
            // 인자 괄호 짝 찾기(중첩 제네릭 괄호 없음 전제, 깊이만 센다).
            let mut depth = 0usize;
            let mut close = None;
            for (i, ch) in after_fn[paren..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(paren + i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let params = &after_fn[paren + 1..close.expect("인자 괄호 닫힘")];
            // 제네릭(State<'_, AppState>) 안 쉼표는 인자 구분이 아니다.
            let mut parts: Vec<String> = Vec::new();
            let mut depth = 0i32;
            let mut current = String::new();
            for ch in params.chars() {
                match ch {
                    '<' => depth += 1,
                    '>' => depth -= 1,
                    ',' if depth == 0 => {
                        parts.push(std::mem::take(&mut current));
                        continue;
                    }
                    _ => {}
                }
                current.push(ch);
            }
            parts.push(current);
            let args: Vec<String> = parts
                .iter()
                .filter_map(|part| part.split(':').next())
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty() && name != "state" && name != "app")
                .collect();
            out.push((name, args));
            rest = &rest[attr_end..];
        }
        out
    }

    #[test]
    fn handler_registration_matches_command_fns() {
        let handler = handler_names(include_str!("lib.rs"));
        let fns = command_fns(include_str!("commands.rs"));
        assert_eq!(handler.len(), 34, "등록 명령 수 고정값: {handler:?}");
        assert_eq!(fns.len(), 34, "commands.rs 함수 수 고정값");
        let mut sorted_handler = handler.clone();
        sorted_handler.sort();
        sorted_handler.dedup();
        assert_eq!(sorted_handler.len(), handler.len(), "등록 명령 중복 금지");
        let mut fn_names: Vec<String> = fns.iter().map(|(name, _)| name.clone()).collect();
        fn_names.sort();
        assert_eq!(sorted_handler, fn_names, "등록 목록과 함수 목록 일치");
    }

    #[test]
    fn command_args_are_snake_case() {
        for (name, args) in command_fns(include_str!("commands.rs")) {
            for arg in &args {
                assert!(
                    arg.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                    "{name} 인자 {arg}는 snake_case여야 한다"
                );
            }
        }
    }
}
