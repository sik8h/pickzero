//! MCP 검증 허용목록(3단계 자리). 설계: AAA_프로그램설계서 §7, 05_분야24_IPC §3.
//! 원칙: 기본 차단(allowed=false), 검증(verified) 안 된 항목은 허용 자체를 거부한다.
//! 이 모듈은 목록·승인 상태만 다룬다. 실제 MCP 서버 연결·외부 프로세스 실행 코드는
//! 여기에 두지 않는다(연결 구현 시에도 도구 정의 고정+변경 재승인이 선행 조건).
//!
//! 상태 저장: db.rs에 임의 settings 키 읽기 함수가 없어(settings()는 알려진 키만
//! 반환, set_setting()은 쓰기 전용) db.rs 수정 없이 자체 JSON 파일로 영속한다.
//! 코디네이터가 app_data_dir 경로를 넘겨 load/save를 연결하면 된다.
//! (대안: db.rs에 `get_setting(key) -> ApiResult<Option<String>>` 추가 시
//!  settings 테이블 키 `mcp_allowed_ids`로 옮길 수 있다.)

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{err, invalid, ApiResult};

/// 상태 파일 읽기 상한(바이트). 허용 ID 목록뿐이라 64KiB면 충분하고,
/// 그보다 큰 파일은 변조·손상으로 보고 전량을 메모리에 올리지 않는다.
const MAX_STATE_FILE_BYTES: u64 = 64 * 1024;
/// 잠금 파일(소유 토큰 1줄) 읽기 상한(바이트).
const MAX_LOCK_FILE_BYTES: u64 = 1024;

/// 상한+1바이트까지만 읽어 초과 여부를 판정한다. 상한을 넘으면 None.
fn read_capped(path: &Path, cap: u64) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.by_ref().take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        Ok(None)
    } else {
        Ok(Some(bytes))
    }
}

/// 잠금 파일의 OS 잠금을 기다리지 않고 잡는다. 잡았으면 true.
#[cfg(not(windows))]
fn try_lock_state_file(file: &std::fs::File) -> bool {
    file.try_lock().is_ok()
}

/// Windows의 파일 잠금은 강제 잠금이라, 전체를 잠그는 `File::try_lock`을
/// 쓰면 다른 핸들이 소유 토큰을 읽지 못한다(오류 33). 그러면 자기 잠금도
/// 못 지워 동의 상태 저장이 대기 시간 초과로 실패한다. 내용이 닿지 않는
/// 먼 위치의 1바이트만 잠가 Unix flock처럼 읽기를 허용한다.
#[cfg(windows)]
fn try_lock_state_file(file: &std::fs::File) -> bool {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        event: *mut c_void,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LockFileEx(
            file: *mut c_void,
            flags: u32,
            reserved: u32,
            bytes_low: u32,
            bytes_high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x1;
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x2;

    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0x4000_0000,
        event: std::ptr::null_mut(),
    };
    // SAFETY: 핸들은 `file`이 살아 있는 동안 유효하고, 동기 핸들이라
    // 호출이 끝난 뒤에는 커널이 `overlapped`를 참조하지 않는다.
    unsafe {
        LockFileEx(
            file.as_raw_handle().cast(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        ) != 0
    }
}

/// 잠금 파일 소유 토큰을 상한 안에서 읽는다. 없거나 상한 초과·
/// 비UTF-8이면 빈 문자열이라 어떤 소유 토큰과도 일치하지 않는다
/// (남의 잠금을 지우거나 탈취하지 않는 안전 쪽).
fn read_lock_token(path: &Path) -> String {
    match read_capped(path, MAX_LOCK_FILE_BYTES) {
        Ok(Some(bytes)) => String::from_utf8(bytes)
            .map(|text| text.trim().to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// 잠금 파일 정체성 스냅샷(DF2). 빈 파일·상한 초과·비UTF-8 파일은
/// 토큰이 없어도 (길이·수정시각) 정체성으로 낡은 잔재인지 판정할 수
/// 있어야 한다. 종전에는 토큰이 비면 탈취 조건을 영원히 못 채워
/// 생성 직후 죽은 프로세스의 빈 잠금이 영구 고착됐다.
#[derive(Clone, Debug, PartialEq)]
struct LockIdentity {
    /// 유효한 소유 토큰. 빈 파일·상한 초과·비UTF-8이면 None.
    token: Option<String>,
    len: u64,
    modified: std::time::SystemTime,
}

fn read_lock_identity(path: &Path) -> Option<LockIdentity> {
    let meta = std::fs::metadata(path).ok()?;
    let token = match read_capped(path, MAX_LOCK_FILE_BYTES) {
        Ok(Some(bytes)) => String::from_utf8(bytes)
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty()),
        _ => None,
    };
    Some(LockIdentity {
        token,
        len: meta.len(),
        modified: meta.modified().ok()?,
    })
}

fn lock_is_stale(identity: &LockIdentity, stale_after: std::time::Duration) -> bool {
    identity
        .modified
        .elapsed()
        .is_ok_and(|age| age > stale_after)
}

/// 잠금 파일을 고유한 claim 경로로 원자적으로 옮겨(rename) 정체성을
/// 다시 확인한 뒤에만 지운다(DF2). 확인 후 삭제(check-then-remove)는
/// 그 사이에 교체된 새 소유자의 잠금을 지울 수 있었다. 옮긴 파일이
/// 기대와 다르면(새 소유자 잠금을 집은 경우) 하드링크로 원래 경로에
/// 되돌린다(하드링크는 목적지가 있으면 실패해 덮어쓰지 않는다).
/// `require_unlocked`면 옮긴 파일의 OS 파일 잠금(flock)까지 잡혀야
/// 지운다: 살아 있는 소유자는 잠금을 쥐고 있어, 하트비트가 멈춰
/// 낡아 보여도 탈취하지 않는다. 자기 잠금 해제(Drop)는 본인이
/// flock을 쥔 상태라 이 검사를 건너뛴다.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ClaimOutcome {
    Removed,
    /// 기대와 다른 잠금을 집어 원래 경로로 되돌렸다.
    Restored,
    /// 복원이 아직 끝나지 않았다(EH2). claim 파일이 남아 있고 배경
    /// 스레드가 복원을 이어간다. 호출부는 이 동안 lock_path 부재
    /// 창에서 새 잠금을 만들면 claim 소유자와 이중 소유가 될 수
    /// 있어, 성공으로 치지 말고 대기해야 한다.
    RestorePending,
    Gone,
    /// 살아 있는 소유자가 flock을 쥐고 있어 건드리지 않았다(EH2).
    Busy,
    Failed,
}

/// 고아 claim 스윕 최소 나이(초, EH2). 배경 복원 상한(60초)보다
/// 길게 잡아 복원 중인 claim을 지우지 않는다.
const ORPHAN_CLAIM_MIN_AGE_SECS: u64 = 120;
/// 하트비트 연속 실패 허용 횟수(EH2). 일시 오류(claim rename 창의
/// 빈 토큰·읽기 실패) 1회로 영구 중단하지 않고, 진짜 소유권 상실
/// (다른 토큰 지속)만 이 횟수 뒤에 중단한다. 간격 5초 기준 25초라
/// 낡음 판정(30초) 전에 멈추며, 불일치 동안에는 수정시각을
/// 갱신하지 않으므로 남의 잠금을 살려 두지 않는다.
const HEARTBEAT_MAX_CONSECUTIVE_FAILURES: u32 = 5;

fn unique_claim_path(lock_path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = lock_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = lock_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "lock".to_string());
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    parent.join(format!(
        ".{file_name}.claim-{}-{nanos}-{seq}",
        std::process::id()
    ))
}

/// 상태 파일 경로에서 잠금 파일 경로를 파생한다(단일 원본).
fn lock_path_for(state_path: &Path) -> PathBuf {
    let parent = state_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = state_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mcp_state.json".to_string());
    parent.join(format!(".{file_name}.lock"))
}

/// 고아 claim 파일 스윕(EH2). 시작(load)·획득 시 호출한다.
/// 조건을 전부 만족하는 잔재만 지운다: claim 이름 패턴, 최소 나이
/// 초과(복원 중 claim 보호), flock 해제 상태(살아 있는 소유자의
/// claim 보호). 지운 개수를 돌려준다. (ES2: 호출부가 전부 None을
/// 넘기던 own_token 인자는 사문화라 제거했다. 본인 claim은 flock
/// 보유 조건이 이미 보호한다.)
fn sweep_orphan_claims(lock_path: &Path, min_age: std::time::Duration) -> usize {
    let parent = lock_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = lock_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "lock".to_string());
    let prefix = format!(".{file_name}.claim-");
    let Ok(entries) = std::fs::read_dir(parent) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix) {
            continue;
        }
        let path = entry.path();
        // 미래 mtime claim(SU12): elapsed가 오류라 종전에는 영원히
        // 스윕되지 않았다. 허용 오차(최소 나이)보다 먼 미래면
        // 시계 이상 잔재로 보고 나이 조건을 통과시킨다(아래 flock
        // 해제 조건이 살아 있는 소유자를 계속 보호한다).
        let aged = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .is_ok_and(|modified| match modified.elapsed() {
                Ok(age) => age > min_age,
                Err(future) => future.duration() > min_age,
            });
        if !aged {
            continue;
        }
        // flock을 잡을 수 있을 때만 지운다(죽은 소유자 잔재).
        let unlocked = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .is_ok_and(|file| try_lock_state_file(&file));
        if unlocked && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 복원 대기 중인 claim이 있으면 새 잠금 생성을 막는다(ES2).
/// RestorePending 창에서 lock_path가 비어 있어도 claim 소유자가
/// 아직 살아 있거나(flock 보유) 복원이 진행 중(최소 나이 미만)이면
/// create_new로 끼어들면 이중 소유가 된다. 나이 초과+flock 해제
/// 잔재는 스윕 대상이라 막지 않는다.
fn pending_claim_blocks(lock_path: &Path) -> bool {
    let parent = lock_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = lock_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "lock".to_string());
    let prefix = format!(".{file_name}.claim-");
    // fail-closed(SU8): 디렉터리를 읽지 못하면 claim이 없다고
    // 단정하지 않는다. 부모가 없으면 잠금 생성도 실패하므로
    // 차단으로 돌려 대기 마감 뒤 오류로 끝나는 편이 안전하다.
    let Ok(entries) = std::fs::read_dir(parent) else {
        return true;
    };
    for entry in entries {
        // 항목 1건을 읽지 못하면 claim인지 알 수 없어 차단한다.
        let Ok(entry) = entry else {
            return true;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix) {
            continue;
        }
        let path = entry.path();
        let modified = match std::fs::metadata(&path).and_then(|meta| meta.modified()) {
            Ok(modified) => modified,
            // 방금 사라진 claim은 막지 않고, 그 외 조회 실패는
            // fail-closed로 막는다(SU8).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return true,
        };
        // flock 상태가 소유자 생존의 정본이다. 열기 실패(사라짐
        // 제외)는 생존을 확정할 수 없어 fail-closed로 막는다.
        let flock_held = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(file) => !try_lock_state_file(&file),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return true,
        };
        if flock_held {
            return true;
        }
        // flock 해제 claim은 소유자가 죽은 잔재다. 종전에는 나이
        // 120초 미만이면 죽은 claim도 새 잠금을 막아(SU4) 획득이
        // 대기 마감(2초)을 넘겨 실패했다. 생성 직후 flock을 잡기
        // 전인 짧은 창만 유예(2초)하고, 그 뒤·미래 mtime(SU12)
        // 잔재는 막지 않는다(삭제는 스윕·복원 스레드가 맡는다).
        match modified.elapsed() {
            Ok(age) if age <= std::time::Duration::from_secs(2) => return true,
            _ => {}
        }
    }
    false
}

fn claim_remove_lock(
    lock_path: &Path,
    expected: &LockIdentity,
    stale_after: Option<std::time::Duration>,
    require_unlocked: bool,
    own_file: Option<&std::fs::File>,
) -> ClaimOutcome {
    // 빈 순간 이중 소유 차단(EH2): rename으로 lock_path를 비우기
    // 전에 flock으로 소유자 생존을 먼저 확인한다. 살아 있는
    // 소유자(require_unlocked)면 rename 자체를 하지 않아, 그 사이
    // 제3 프로세스가 create_new로 끼어드는 창이 생기지 않는다.
    // flock을 잡은 경우 그 핸들을 rename·검증·복원 끝까지 쥐어,
    // claim inode의 소유 상태가 도중에 바뀌지 않게 한다.
    let _flock_guard;
    if require_unlocked {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(lock_path)
        {
            Ok(file) => {
                if !try_lock_state_file(&file) {
                    return ClaimOutcome::Busy;
                }
                _flock_guard = Some(file);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return ClaimOutcome::Gone;
            }
            Err(_) => return ClaimOutcome::Failed,
        }
    } else {
        _flock_guard = None;
        // 자기 잠금 해제: 경로 파일이 본인 flock inode와 같은지
        // 하드링크 탐침으로 확인한다(EH2). 탐침에 flock을 잡을 수
        // 있으면 본인 inode가 아니므로(교체된 새 소유자 등) rename
        // 하지 않는다. 하드링크를 못 만드는 파일시스템에서는 기존
        // 토큰 정체성 확인으로 폴백한다.
        if let Some(_own) = own_file {
            let probe = unique_claim_path(lock_path);
            if std::fs::hard_link(lock_path, &probe).is_ok() {
                let same_inode = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&probe)
                    .is_ok_and(|file| !try_lock_state_file(&file))
                    && read_lock_identity(&probe)
                        .is_some_and(|identity| identity.token == expected.token);
                let _ = std::fs::remove_file(&probe);
                if !same_inode {
                    return ClaimOutcome::Busy;
                }
            }
        }
    }
    let claim_path = unique_claim_path(lock_path);
    match std::fs::rename(lock_path, &claim_path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return ClaimOutcome::Gone,
        Err(_) => return ClaimOutcome::Failed,
    }
    // 정체성 대조는 토큰+길이로 한다(ES2): 하트비트가 수정시각만
    // 갱신하므로 modified까지 같아야 한다고 하면 살아 있는 소유자의
    // 잠금을 집었다가 복원하는 RestorePending 창이 상시 생긴다.
    // 낡음 판정은 집은 파일의 수정시각으로 다시 한다.
    let matches = read_lock_identity(&claim_path).is_some_and(|identity| {
        identity.token == expected.token
            && identity.len == expected.len
            && stale_after.is_none_or(|after| lock_is_stale(&identity, after))
    });
    if matches {
        let _ = std::fs::remove_file(&claim_path);
        return ClaimOutcome::Removed;
    }
    // 기대와 다른 잠금을 집었다: 원래 경로로 되돌린다. 그 사이 제3의
    // 잠금이 생겼으면 하드링크가 실패하므로, 그 잠금이 풀릴 때까지
    // 짧게 재시도하고 그래도 안 되면 배경 스레드가 이어서 복원한다.
    // 복원 미완료는 Restored로 위장하지 않고 RestorePending으로
    // 구분해 반환한다(EH2).
    for _ in 0..20 {
        match std::fs::hard_link(&claim_path, lock_path) {
            Ok(()) => {
                let _ = std::fs::remove_file(&claim_path);
                return ClaimOutcome::Restored;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(_) => break,
        }
    }
    let claim = claim_path.clone();
    let target = lock_path.to_path_buf();
    std::thread::spawn(move || {
        let restore_started = std::time::Instant::now();
        for _ in 0..1_200 {
            if std::fs::hard_link(&claim, &target).is_ok() {
                let _ = std::fs::remove_file(&claim);
                return;
            }
            // 소유자가 이미 떠난(flock 해제) claim은 되살리지 않는다
            // (ES2): 새 소유자가 생겼다 사라진 뒤 옛 잠금이 부활하면
            // 이중 소유·고착이 된다. 나이 조건은 생성 직후 아직
            // flock을 잡기 전인 잠금을 지우지 않기 위한 것이다.
            // 미래 mtime claim(SU12)은 elapsed가 오류라 나이 조건을
            // 영원히 통과하지 못했다. 복원 시작 뒤 10초가 지났으면
            // mtime과 무관하게 죽은 잔재 판정을 허용한다.
            let dead_orphan = (restore_started.elapsed()
                > std::time::Duration::from_secs(10)
                || std::fs::metadata(&claim)
                    .and_then(|meta| meta.modified())
                    .is_ok_and(|modified| {
                        modified
                            .elapsed()
                            .is_ok_and(|age| age > std::time::Duration::from_secs(10))
                    }))
                && std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&claim)
                    .is_ok_and(|file| try_lock_state_file(&file));
            if dead_orphan {
                let _ = std::fs::remove_file(&claim);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        crate::diag_log("[pickzero] MCP 잠금 복원에 실패해 claim 파일이 남았습니다.");
    });
    ClaimOutcome::RestorePending
}

/// 내장 카탈로그 항목(검증 상태는 코드가 정한다. 화면·파일이 바꿀 수 없다).
#[derive(Clone, Debug)]
pub struct McpCatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// 승인 범위 식별자. 동의 기록에 함께 저장돼, 범위가 바뀌면
    /// 이전 승인은 무효가 되고 재승인이 필요하다.
    pub scope: &'static str,
    /// 고정된 도구 정의 원문(도구 이름·인자·권한 범위). 동의는 이
    /// 정의의 SHA-256 해시에 결합되며, 정의가 바뀌면 재승인 전까지
    /// 허용으로 표시되지 않는다.
    pub definition: &'static str,
    /// 도구 정의 고정·해시 대조·권한 범위 검증을 마쳤는가.
    /// 현재 설계상 검증 완료 항목이 없어 전부 false다(검증 후에만 true로 올린다).
    pub verified: bool,
}

impl McpCatalogEntry {
    /// 동의 결합용 정의 해시(SHA-256 hex). 사용자가 본 이름·설명과
    /// 승인 범위·도구 정의 원문을 모두 포함하므로, 어느 하나라도
    /// 바뀌면 해시가 달라져 이전 승인이 자동으로 무효가 된다.
    pub fn definition_hash(&self) -> String {
        use sha2::Digest as _;
        let canonical = format!(
            "{}\n{}\n{}\n{}\n{}",
            self.id, self.name, self.description, self.scope, self.definition
        );
        sha2::Sha256::digest(canonical.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// 검증 완료로 표시됐더라도 범위·정의가 비어 있으면 허용 불가다
    /// (결합할 정의가 없는 승인은 만들지 않는다).
    fn consentable(&self) -> bool {
        self.verified && !self.scope.trim().is_empty() && !self.definition.trim().is_empty()
    }
}

/// 내장 허용목록 후보. verified=false인 동안에는 어떤 경로로도 허용되지 않는다.
/// 전부 미구현 후보이며 실연결·실행·호출 한도 집행이 없다. 설명에 적힌
/// 범위는 향후 구현 시 검증할 예정 범위일 뿐, 현재 집행되는 권한이 아니다.
pub const MCP_CATALOG: &[McpCatalogEntry] = &[
    McpCatalogEntry {
        id: "you-search",
        name: "You 검색 MCP",
        description: "웹 검색 도구 후보(미구현·실연결 없음, 호출 한도 미집행). 도구 정의 검증 전 차단.",
        scope: "web-search:read-only",
        definition: "unimplemented-candidate;tools=none;network=none",
        verified: false,
    },
    McpCatalogEntry {
        id: "filesystem-readonly",
        name: "파일 읽기 MCP",
        description: "파일 읽기 도구 후보(미구현·실연결 없음, 허용 폴더 범위 미집행). 경로 범위 검증 전 차단.",
        scope: "filesystem:read-only:allowed-folders",
        definition: "unimplemented-candidate;tools=none;filesystem=none",
        verified: false,
    },
    McpCatalogEntry {
        id: "web-fetch",
        name: "웹 페이지 가져오기 MCP",
        description: "URL 본문 가져오기 도구 후보(미구현·실연결 없음, 외부 콘텐츠 격리 미집행). 격리 검증 전 차단.",
        scope: "web-fetch:read-only",
        definition: "unimplemented-candidate;tools=none;network=none",
        verified: false,
    },
    McpCatalogEntry {
        id: "sqlite-readonly",
        name: "SQLite 조회 MCP",
        description: "로컬 DB 조회 도구 후보(미구현·실연결 없음, 읽기 전용 쿼리 범위 미집행). 쿼리 범위 검증 전 차단.",
        scope: "sqlite:read-only",
        definition: "unimplemented-candidate;tools=none;database=none",
        verified: false,
    },
];

/// 차단 사유 문구 단일 원본. 백엔드 목록·모의(mock.ts)·화면이 같은
/// 사유를 보여주도록 여기서만 정한다(모의는 같은 문자열을 미러링한다).
pub const BLOCKED_UNVERIFIED: &str =
    "검증 미완료: 도구 정의 고정·해시 대조 전이라 기본 차단됩니다.";
pub const BLOCKED_NOT_APPROVED: &str = "사용자 승인 전이라 차단되어 있습니다.";
pub const BLOCKED_DEFINITION_CHANGED: &str =
    "도구 정의·승인 범위가 바뀌어 이전 승인이 무효입니다. 내용을 확인하고 다시 승인해 주세요.";
/// 검증됐지만 승인 범위·도구 정의가 비어 동의 결합 자체가 불가능한
/// 경우(ES2). 미검증 문구로 오표시하지 않는다.
pub const BLOCKED_INCOMPLETE_DEFINITION: &str =
    "검증됐지만 승인 범위·도구 정의가 비어 있어 허용할 수 없습니다. 도구 정의가 완성된 뒤 다시 시도해 주세요.";

/// IPC 반환용 목록 항목(CONTRACT snake_case).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct McpEntryView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub allowed: bool,
    pub verified: bool,
    /// 지금 동의·허용이 가능한가(검증 완료+범위·정의 존재, ES2).
    /// 화면 토글 활성 판정은 verified만이 아니라 이 값을 쓴다.
    pub consentable: bool,
    /// 저장된 동의 기록 존재 여부(CX2). 미검증·정의 변경으로 무효인
    /// 기록도 true라, 화면이 삭제 경로(차단으로 되돌리기)를 열 수 있다.
    /// allowed=true인 유효 동의도 true다.
    pub has_consent: bool,
    /// 승인 범위 식별자(동의 결합 대상).
    pub scope: String,
    /// 현재 도구 정의의 SHA-256 해시(동의 결합 대상).
    pub definition_hash: String,
    /// 차단 사유. 허용 상태면 None.
    pub blocked_reason: Option<String>,
}

/// 동의 1건. 항목 ID만이 아니라 승인 당시의 정의 해시·범위에
/// 결합된다. 현재 카탈로그의 해시·범위와 다르면 승인으로 치지 않는다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct ConsentRecord {
    id: String,
    #[serde(default)]
    definition_hash: String,
    #[serde(default)]
    scope: String,
}

impl ConsentRecord {
    fn bound_to(entry: &McpCatalogEntry) -> Self {
        Self {
            id: entry.id.to_string(),
            definition_hash: entry.definition_hash(),
            scope: entry.scope.to_string(),
        }
    }

    fn matches(&self, entry: &McpCatalogEntry) -> bool {
        self.id == entry.id
            && self.definition_hash == entry.definition_hash()
            && self.scope == entry.scope
    }
}

#[derive(Serialize, Deserialize, Default)]
struct PersistedState {
    /// 구형식(ID만 저장). 해시·범위 결합이 없어 승인으로 인정하지
    /// 않고 재승인 필요 상태로만 읽는다. 새 쓰기에서는 비워 둔다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    allowed_ids: Vec<String>,
    #[serde(default)]
    consents: Vec<ConsentRecord>,
}

/// 허용 상태(메모리 + 선택적 파일 영속). 카탈로그는 기본 내장 목록을 쓰며,
/// 테스트·향후 검증 항목 반영을 위해 교체 생성자도 둔다(화면 입력으로는 못 바꾼다).
pub struct McpState {
    catalog: Vec<McpCatalogEntry>,
    allowed: Mutex<HashMap<String, ConsentRecord>>,
    state_path: Option<PathBuf>,
    /// 시작 로드 실패 사유(ES2). 실패를 빈 허용 집합으로 위장하지
    /// 않고 목록 조회에서 오류로 드러내며, 파일이 고쳐지면 다음
    /// 조회·변경에서 다시 읽어 해제한다.
    load_error: Mutex<Option<String>>,
}

impl Default for McpState {
    fn default() -> Self {
        Self::new()
    }
}

impl McpState {
    pub fn new() -> Self {
        Self {
            catalog: MCP_CATALOG.to_vec(),
            allowed: Mutex::new(HashMap::new()),
            state_path: None,
            load_error: Mutex::new(None),
        }
    }

    pub fn with_catalog(catalog: Vec<McpCatalogEntry>) -> Self {
        Self {
            catalog,
            allowed: Mutex::new(HashMap::new()),
            state_path: None,
            load_error: Mutex::new(None),
        }
    }

    /// 파일에서 허용 상태를 불러온다. 파일이 없으면 기본 차단(빈 허용)으로 시작한다.
    /// 파일에 적힌 ID라도 카탈로그에 없거나 verified=false면 무시한다(파일 변조 방어).
    pub fn load(path: &Path) -> ApiResult<Self> {
        // 시작 시 고아 claim 스윕(EH2): 나이·본인 토큰·flock 조건은
        // sweep_orphan_claims가 강제한다.
        sweep_orphan_claims(
            &lock_path_for(path),
            std::time::Duration::from_secs(ORPHAN_CLAIM_MIN_AGE_SECS),
        );
        let mut state = Self::new();
        state.state_path = Some(path.to_path_buf());
        let disk_allowed = state.read_allowed_from_disk(path)?;
        *state.lock_allowed()? = disk_allowed;
        Ok(state)
    }

    /// 시작 로드에 실패한 상태(ES2). 경로와 실패 사유를 보존해,
    /// 목록이 동의 삭제처럼 보이지 않게 오류를 드러내고 변경 시
    /// 디스크 재읽기로 복구할 수 있게 한다.
    pub fn load_failed(path: &Path, reason: String) -> Self {
        let mut state = Self::new();
        state.state_path = Some(path.to_path_buf());
        *state
            .load_error
            .get_mut()
            .unwrap_or_else(|e| e.into_inner()) = Some(reason);
        state
    }

    /// 디스크 상태 파일을 다시 읽어 허용 집합으로 바꾼다. 파일이 없으면
    /// 기본 차단(빈 집합)이다. 파일에 적힌 ID라도 카탈로그에 없거나
    /// verified=false면 무시한다(파일 변조 방어). 형식 오류·읽기 실패는
    /// 오류로 돌려줘, 알 수 없는 디스크 상태를 덮어쓰지 않게 한다.
    fn read_allowed_from_disk(&self, path: &Path) -> ApiResult<HashMap<String, ConsentRecord>> {
        // 크기 상한을 걸어 읽는다(AS2): 변조된 거대 상태 파일을
        // 전량 메모리에 올리지 않는다. 파일이 없으면 기본 차단이다.
        let bytes = match read_capped(path, MAX_STATE_FILE_BYTES) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                return Err(err(
                    "INTERNAL",
                    format!(
                        "MCP 상태 파일이 너무 큽니다({}KB 초과). 파일을 확인해 주세요.",
                        MAX_STATE_FILE_BYTES / 1024
                    ),
                ));
            }
            // Windows는 부모 자리가 일반 파일이어도 NotFound를 준다.
            // 그때는 "상태 없음"이 아니라 읽기 실패다.
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && !path.parent().is_some_and(|parent| parent.is_file()) =>
            {
                return Ok(HashMap::new());
            }
            Err(e) => {
                return Err(err("INTERNAL", format!("MCP 상태 파일 읽기 실패: {e}")));
            }
        };
        let raw = String::from_utf8(bytes)
            .map_err(|_| err("INTERNAL", "MCP 상태 파일 형식 오류: UTF-8이 아닙니다."))?;
        let persisted: PersistedState = serde_json::from_str(&raw)
            .map_err(|e| err("INTERNAL", format!("MCP 상태 파일 형식 오류: {e}")))?;
        // 카탈로그에 없는 ID는 버린다(파일 변조 방어). 해시·범위가
        // 현재 정의와 다른 동의와 구형식 allowed_ids는 승인으로
        // 인정하지 않되, 재승인 필요 사유를 표시할 수 있게 결합이
        // 깨진 기록으로 남긴다. 미검증 항목의 기록은 어떤 경우에도
        // 허용이 되지 않으며(mcp_list가 verified를 먼저 본다),
        // 다음 쓰기 때 그대로 다시 저장돼도 권한이 생기지 않는다.
        let known = |id: &str| self.catalog.iter().any(|entry| entry.id == id);
        let mut consents: HashMap<String, ConsentRecord> = HashMap::new();
        for id in persisted.allowed_ids {
            if known(&id) {
                consents.entry(id.clone()).or_insert(ConsentRecord {
                    id,
                    definition_hash: String::new(),
                    scope: String::new(),
                });
            }
        }
        for consent in persisted.consents {
            if known(&consent.id) {
                consents.insert(consent.id.clone(), consent);
            }
        }
        Ok(consents)
    }

    fn lock_allowed(&self) -> ApiResult<std::sync::MutexGuard<'_, HashMap<String, ConsentRecord>>> {
        self.allowed
            .lock()
            .map_err(|_| err("INTERNAL", "MCP 상태 잠금 실패"))
    }

    fn persist(&self, allowed: &HashMap<String, ConsentRecord>) -> ApiResult<()> {
        use std::io::Write as _;
        use std::sync::atomic::{AtomicU64, Ordering};

        // 동시 프로세스가 같은 임시 파일을 덮어쓰지 않도록 프로세스 안에서도
        // 호출마다 달라지는 일련번호를 둔다(pid·시각과 조합).
        static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

        let Some(path) = &self.state_path else {
            return Ok(());
        };
        let mut consents: Vec<ConsentRecord> = allowed.values().cloned().collect();
        consents.sort_by(|a, b| a.id.cmp(&b.id));
        let body = serde_json::to_string(&PersistedState {
            allowed_ids: Vec::new(),
            consents,
        })
        .map_err(|e| err("INTERNAL", format!("MCP 상태 직렬화 실패: {e}")))?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "mcp_state.json".to_string());
        // 고유 임시 파일에 쓰고 fsync한 뒤 교체해 중간 종료 시 파일이 깨지지
        // 않게 하고, 동시 프로세스끼리 임시 파일을 두고 경합하지 않게 한다.
        // 임시 파일은 대상과 같은 폴더에 둬 교체(rename)가 같은 파일시스템
        // 안에서 일어나게 한다. 실패하면 임시 파일을 지우고 오류를 반환하며,
        // 호출자는 이때 메모리 상태를 바꾸지 않는다.
        for attempt in 0..16 {
            let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let tmp = parent.join(format!(
                ".{file_name}.tmp.{}.{nanos}.{seq}",
                std::process::id()
            ));
            let mut file = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
            {
                Ok(file) => file,
                // 극히 드문 이름 충돌이면 다른 이름으로 다시 시도한다.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt + 1 < 16 => {
                    continue;
                }
                Err(e) => {
                    return Err(err("INTERNAL", format!("MCP 상태 파일 쓰기 실패: {e}")));
                }
            };
            let write_result = file
                .write_all(body.as_bytes())
                .and_then(|()| file.sync_all());
            drop(file);
            if let Err(e) = write_result {
                let _ = std::fs::remove_file(&tmp);
                return Err(err("INTERNAL", format!("MCP 상태 파일 쓰기 실패: {e}")));
            }
            if let Err(e) = std::fs::rename(&tmp, path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(err("INTERNAL", format!("MCP 상태 파일 교체 실패: {e}")));
            }
            // 교체 자체가 전원 손실에도 남도록 폴더도 fsync한다(unix).
            // 이미 교체가 끝난 뒤라 실패해도 오류로 되돌리지 않는다
            // (오류로 반환하면 파일만 바뀌고 메모리는 안 바뀌는 반대 불일치가 된다).
            #[cfg(unix)]
            {
                if let Ok(dir) = std::fs::File::open(parent) {
                    let _ = dir.sync_all();
                }
            }
            return Ok(());
        }
        Err(err(
            "INTERNAL",
            "MCP 상태 파일 쓰기 실패: 임시 파일 이름을 만들지 못했습니다.",
        ))
    }
}

/// 같은 프로세스 안 여러 McpState 인스턴스의 쓰기를 직렬화한다.
/// (인스턴스별 allowed 잠금만으로는 인스턴스끼리 엇갈린다.)
static STATE_WRITE_LOCK: Mutex<()> = Mutex::new(());

/// 상태 파일 옆 잠금 파일의 존재로 다른 프로세스의 쓰기와도 직렬화한다.
/// 재읽기→변경→교체 구간 전체를 잡아야, 한쪽이 차단한 항목을 다른 쪽의
/// 낡은 메모리 상태가 되살리지 못한다.
///
/// 소유 토큰+하트비트(BE2): 잠금 파일에 고유 토큰을 적고, 보유 중에는
/// 하트비트 스레드가 수정시각을 갱신한다. 오래된 잠금 탈취는 토큰이
/// 그대로이고 하트비트가 멈춘 경우에만 하고, Drop은 토큰이 일치할
/// 때만 지워 옛 소유자가 새 소유자의 잠금을 지우지 못하게 한다.
struct StateFileLock {
    lock_path: PathBuf,
    token: String,
    /// flock을 쥔 잠금 파일 핸들. 프로세스가 죽으면 OS가 풀어, 빈
    /// 파일·상한 초과 잔재도 낡으면 탈취할 수 있고, 살아 있는
    /// 소유자는 하트비트가 멈춰도 탈취되지 않는다(DF2).
    file: Option<std::fs::File>,
    heartbeat_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    heartbeat: Option<std::thread::JoinHandle<()>>,
}

impl StateFileLock {
    /// 하트비트 시작. 핸들 복제에 끝내 실패하면 false를 돌려준다
    /// (EH2): 호출부는 하트비트 없는 잠금을 반환하지 말고 오류로
    /// 끝내야 한다(낡음 판정·탈취 방지가 하트비트에 걸려 있다).
    fn start_heartbeat(&mut self, interval: std::time::Duration) -> bool {
        let stop = std::sync::Arc::clone(&self.heartbeat_stop);
        let lock_path = self.lock_path.clone();
        let token = self.token.clone();
        // 하트비트는 경로를 새로 열어 건드리지 않고, 본인 핸들 복제본의
        // 수정시각만 갱신한다. 경로가 새 소유자 파일로 교체됐으면
        // 경로 토큰이 달라 갱신을 멈추고, 교체 뒤에 갱신하더라도
        // 고아가 된 본인 inode만 바뀌어 새 잠금은 건드리지 않는다.
        let mut cloned = None;
        for _ in 0..3 {
            match self.file.as_ref().and_then(|f| f.try_clone().ok()) {
                Some(file) => {
                    cloned = Some(file);
                    break;
                }
                None => std::thread::sleep(std::time::Duration::from_millis(10)),
            }
        }
        let Some(file) = cloned else {
            crate::diag_log("[pickzero] MCP 잠금 하트비트 핸들 복제에 실패했습니다.");
            return false;
        };
        self.heartbeat = Some(std::thread::spawn(move || {
            use std::io::{Read as _, Seek as _};
            let mut file = file;
            let mut waited = std::time::Duration::ZERO;
            // 일시 오류 재시도(EH2): 토큰 불일치·읽기 오류 1회로
            // 영구 중단하지 않는다. 연속 실패가 상한에 닿을 때만
            // 진짜 소유권 상실로 보고 중단한다. 불일치 동안에는
            // 수정시각을 갱신하지 않는다.
            let mut consecutive_failures: u32 = 0;
            let mut set_modified_failures: u32 = 0;
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(10));
                waited += std::time::Duration::from_millis(10);
                if waited >= interval {
                    waited = std::time::Duration::ZERO;
                    // 소유권 검증(DF2): 경로 토큰과 본인 핸들 내용이
                    // 모두 내 토큰일 때만 수정시각을 갱신한다.
                    let path_ok = read_lock_token(&lock_path) == token;
                    let mut bytes = Vec::new();
                    let own_ok = file.seek(std::io::SeekFrom::Start(0)).is_ok()
                        && file
                            .by_ref()
                            .take(MAX_LOCK_FILE_BYTES + 1)
                            .read_to_end(&mut bytes)
                            .is_ok()
                        && String::from_utf8(bytes)
                            .map(|text| text.trim() == token)
                            .unwrap_or(false);
                    if !path_ok || !own_ok {
                        consecutive_failures += 1;
                        if consecutive_failures >= HEARTBEAT_MAX_CONSECUTIVE_FAILURES {
                            crate::diag_log(
                                "[pickzero] MCP 잠금 소유권 확인이 계속 실패해 하트비트를 중단했습니다.",
                            );
                            break;
                        }
                        continue;
                    }
                    consecutive_failures = 0;
                    match file.set_modified(std::time::SystemTime::now()) {
                        Ok(()) => set_modified_failures = 0,
                        Err(e) => {
                            set_modified_failures += 1;
                            // 연속 실패 신호(EH2): flock이 살아 있어
                            // 탈취는 막히지만, 낡음 판정이 어긋나므로
                            // 상한 도달 시 진단 로그로 알리고 계속
                            // 재시도한다.
                            if set_modified_failures == HEARTBEAT_MAX_CONSECUTIVE_FAILURES {
                                crate::diag_log(&format!(
                                    "[pickzero] MCP 잠금 하트비트 수정시각 갱신이 계속 실패합니다: {e}"
                                ));
                            }
                        }
                    }
                }
            }
        }));
        true
    }
}
impl Drop for StateFileLock {
    fn drop(&mut self) {
        self.heartbeat_stop
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(handle) = self.heartbeat.take() {
            let _ = handle.join();
        }
        // 토큰 일치 시에만, claim(rename)으로 집어 정체성을 재확인한
        // 뒤 지운다(DF2): 확인과 삭제 사이에 교체된 새 잠금을 지우지
        // 않는다. flock 핸들은 삭제 뒤에 놓는다.
        if let Some(identity) = read_lock_identity(&self.lock_path) {
            if identity.token.as_deref() == Some(self.token.as_str()) {
                let _ =
                    claim_remove_lock(&self.lock_path, &identity, None, false, self.file.as_ref());
            }
        }
        self.file.take();
    }
}

fn lock_owner_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}-{seq}", std::process::id())
}

/// 잠금 대기 상한·낡음 판정·하트비트 간격(시험 주입용 분리, DF2).
struct LockOptions {
    wait: std::time::Duration,
    stale_after: std::time::Duration,
    heartbeat: std::time::Duration,
}

fn acquire_state_file_lock(path: &Path) -> ApiResult<StateFileLock> {
    acquire_state_file_lock_with(
        path,
        LockOptions {
            // 쓰기 구간은 짧으므로 최대 약 2초까지만 기다린다.
            wait: std::time::Duration::from_secs(2),
            // 하트비트가 멈춰 30초 넘게 낡은 잠금만 잔재로 본다.
            stale_after: std::time::Duration::from_secs(30),
            heartbeat: std::time::Duration::from_secs(5),
        },
    )
}

fn acquire_state_file_lock_with(path: &Path, options: LockOptions) -> ApiResult<StateFileLock> {
    use std::io::Write as _;

    let lock_path = lock_path_for(path);
    // 획득 시 고아 claim 스윕(EH2).
    sweep_orphan_claims(
        &lock_path,
        options
            .stale_after
            .max(std::time::Duration::from_secs(ORPHAN_CLAIM_MIN_AGE_SECS)),
    );
    let token = lock_owner_token();
    // 대기 마감은 반복 횟수가 아니라 시각으로 잰다(DF2). 종전에는
    // 낡은 잠금 분기가 sleep 없이 continue해 400회를 순식간에
    // 소진할 수 있어 명목 2초 대기가 보장되지 않았다.
    let deadline = std::time::Instant::now() + options.wait;
    loop {
        // 복원 대기 claim이 있으면 새 잠금을 만들지 않고 기다린다
        // (ES2 이중 소유 차단). 마감까지 풀리지 않으면 오류로 끝내
        // 호출부가 재시도하게 한다.
        if pending_claim_blocks(&lock_path) {
            let now = std::time::Instant::now();
            if now >= deadline {
                break;
            }
            std::thread::sleep(
                std::time::Duration::from_millis(5).min(deadline.saturating_duration_since(now)),
            );
            continue;
        }
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut file) => {
                // 토큰을 쓰기 전에 flock부터 잡는다. 생성 직후 죽으면
                // 빈 파일이 남지만 OS가 flock을 풀어 낡은 뒤 탈취된다.
                if !try_lock_state_file(&file) {
                    // 방금 만든 파일을 남이 이미 쥐었다면 그 소유를
                    // 존중하고 대기 경로로 돌아간다(파일은 지우지 않음).
                    drop(file);
                } else {
                    let written = writeln!(file, "{token}").and_then(|()| file.sync_all());
                    if let Err(e) = written {
                        // 토큰 없는 잠금을 남기지 않는다(영구 고착 방지).
                        if let Some(identity) = read_lock_identity(&lock_path) {
                            let _ =
                                claim_remove_lock(&lock_path, &identity, None, false, Some(&file));
                        }
                        return Err(err("INTERNAL", format!("MCP 상태 파일 쓰기 실패: {e}")));
                    }
                    // 이중 소유 TOCTOU 축소(SU2): pending 검사와
                    // create_new 사이에 다른 소유자의 claim(rename
                    // 창)이 생겼으면, 방금 만든 내 잠금을 정리하고
                    // 대기 경로로 돌아간다. 검사만으로는 그 창에서
                    // claim 소유자와 내가 동시에 소유자가 된다.
                    if pending_claim_blocks(&lock_path) {
                        if let Some(identity) = read_lock_identity(&lock_path) {
                            let _ = claim_remove_lock(
                                &lock_path,
                                &identity,
                                None,
                                false,
                                Some(&file),
                            );
                        }
                        drop(file);
                        let now = std::time::Instant::now();
                        if now >= deadline {
                            break;
                        }
                        std::thread::sleep(
                            std::time::Duration::from_millis(5)
                                .min(deadline.saturating_duration_since(now)),
                        );
                        continue;
                    }
                    let mut lock = StateFileLock {
                        lock_path,
                        token,
                        file: Some(file),
                        heartbeat_stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                            false,
                        )),
                        heartbeat: None,
                    };
                    if !lock.start_heartbeat(options.heartbeat) {
                        // 하트비트 없이 잠금을 반환하지 않는다(EH2):
                        // 자기 잠금을 정리하고 오류로 끝낸다.
                        drop(lock);
                        return Err(err(
                            "INTERNAL",
                            "MCP 상태 파일 잠금 하트비트를 시작하지 못했습니다. 잠시 뒤 다시 시도하세요.",
                        ));
                    }
                    return Ok(lock);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // 낡은 잔재 탈취: 토큰 유무(빈·초과·비UTF-8 포함)와
                // 무관하게 정체성+낡음+flock 해제(죽은 소유자)를
                // claim 뒤 재확인하고 지운 경우에만 즉시 재시도한다.
                if let Some(identity) = read_lock_identity(&lock_path) {
                    if lock_is_stale(&identity, options.stale_after) {
                        match claim_remove_lock(
                            &lock_path,
                            &identity,
                            Some(options.stale_after),
                            true,
                            None,
                        ) {
                            // 제거·소멸이면 즉시 재시도한다. Restored·
                            // RestorePending·Busy는 lock_path 부재 창에서
                            // 새 잠금을 만들지 않고 아래 대기로 간다(EH2,
                            // 이중 소유 차단).
                            ClaimOutcome::Removed | ClaimOutcome::Gone
                                if std::time::Instant::now() < deadline =>
                            {
                                continue;
                            }
                            _ => {}
                        }
                    }
                }
            }
            Err(e) => {
                return Err(err("INTERNAL", format!("MCP 상태 파일 쓰기 실패: {e}")));
            }
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        std::thread::sleep(
            std::time::Duration::from_millis(5).min(deadline.saturating_duration_since(now)),
        );
    }
    Err(err(
        "INTERNAL",
        "MCP 상태 파일 잠금 대기 시간이 초과됐습니다. 잠시 뒤 다시 시도하세요.",
    ))
}

/// 허용 집합으로 목록 뷰를 만든다(잠금 밖 순수 변환).
fn list_views(state: &McpState, allowed: &HashMap<String, ConsentRecord>) -> Vec<McpEntryView> {
    state
        .catalog
        .iter()
        .map(|entry| {
            // 허용은 검증 완료 + 현재 정의 해시·범위에 결합된 동의가
            // 있을 때만이다. 정의가 바뀌면 옛 동의는 자동으로 무효다.
            let consent = allowed.get(entry.id);
            let is_allowed =
                entry.consentable() && consent.is_some_and(|record| record.matches(entry));
            // 차단 사유 병기(DW2+ES2): 우선순위 하나로 다른 사실을
            // 가리지 않는다. 미검증과 범위·정의 비어 있음은 서로 다른
            // 사유로 구분하고, 정의 변경으로 무효인 동의가 남아 있으면
            // 그 사유도 함께 보여준다.
            let definition_changed = consent.is_some_and(|record| !record.matches(entry));
            let blocked_reason = if is_allowed {
                None
            } else {
                let mut reasons: Vec<&str> = Vec::new();
                if !entry.verified {
                    reasons.push(BLOCKED_UNVERIFIED);
                } else if !entry.consentable() {
                    reasons.push(BLOCKED_INCOMPLETE_DEFINITION);
                }
                if definition_changed {
                    reasons.push(BLOCKED_DEFINITION_CHANGED);
                }
                if reasons.is_empty() {
                    reasons.push(BLOCKED_NOT_APPROVED);
                }
                Some(reasons.join(" "))
            };
            McpEntryView {
                id: entry.id.to_string(),
                name: entry.name.to_string(),
                description: entry.description.to_string(),
                allowed: is_allowed,
                verified: entry.verified,
                consentable: entry.consentable(),
                has_consent: consent.is_some(),
                scope: entry.scope.to_string(),
                definition_hash: entry.definition_hash(),
                blocked_reason,
            }
        })
        .collect()
}

/// 허용목록 조회. 기본값은 전부 allowed=false(기본 차단).
/// 파일 영속 상태면 매번 디스크를 다시 읽는다(ES2): 다른 프로세스의
/// 변경이 낡은 메모리로 가려지지 않고, 시작 로드 실패·파일 손상은
/// 동의가 지워진 것처럼 보이지 않게 오류로 드러난다. 교체는 원자
/// rename이라 잠금 없이 읽어도 옛 파일 전체 아니면 새 파일 전체다.
/// 허용 잠금은 캐시 교체 순간에만 잡아 쓰기 대기에 목록이 막히지
/// 않는다.
pub fn mcp_list(state: &McpState) -> ApiResult<Vec<McpEntryView>> {
    if let Some(path) = &state.state_path {
        let disk = state.read_allowed_from_disk(path).map_err(|e| {
            // 로드 실패 사유가 있으면 그 사실을 함께 알린다.
            let prior = state
                .load_error
                .lock()
                .ok()
                .and_then(|guard| guard.clone());
            match prior {
                Some(reason) => err(
                    "INTERNAL",
                    format!(
                        "MCP 상태 파일을 불러오지 못해 동의 상태를 확인할 수 없습니다. 동의가 지워진 것이 아니니 파일을 확인한 뒤 다시 시도해 주세요. (시작 로드 실패: {reason} / 지금 오류: {e})"
                    ),
                ),
                None => e,
            }
        })?;
        *state.lock_allowed()? = disk.clone();
        if let Ok(mut guard) = state.load_error.lock() {
            *guard = None;
        }
        return Ok(list_views(state, &disk));
    }
    let allowed = state.lock_allowed()?.clone();
    Ok(list_views(state, &allowed))
}

/// 허용/차단 변경. verified=false 항목을 허용하려 하면 MCP_UNVERIFIED로 거부한다.
/// 차단(allowed=false)은 검증 여부와 무관하게 항상 가능하다(안전 방향).
/// 반환값은 변경 후 해당 항목의 목록 뷰다.
pub fn mcp_set_allowed(state: &McpState, id: &str, allowed: bool) -> ApiResult<McpEntryView> {
    let entry = state
        .catalog
        .iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| invalid("알 수 없는 MCP 항목입니다. 목록을 새로 불러와 주세요."))?;
    if allowed && !entry.consentable() {
        return Err(err(
            "MCP_UNVERIFIED",
            format!(
                "'{}'은(는) 검증이 끝나지 않아 허용할 수 없습니다. 도구 정의 검증 후 다시 시도하세요.",
                entry.name
            ),
        ));
    }
    // 쓰기 직렬화(프로세스 안 전역 잠금 + 상태 파일 잠금) 안에서
    // 디스크를 다시 읽고 그 위에 이번 변경만 적용한다. 낡은 메모리
    // 집합을 그대로 쓰면, 다른 인스턴스·프로세스가 그사이 차단한
    // 항목이 되살아난다. 변경본을 먼저 영속한 뒤에만 메모리를
    // 디스크 기준 집합으로 교체한다. 재읽기·영속이 실패하면 오류를
    // 반환하고 메모리 허용 집합은 변경 전 상태 그대로 남는다.
    // 허용 잠금은 파일 잠금 대기·영속 구간에 잡지 않는다(ES2):
    // 잡으면 그 사이 목록 조회와 동기 IPC가 함께 멈춘다.
    let _write_guard = STATE_WRITE_LOCK
        .lock()
        .map_err(|_| err("INTERNAL", "MCP 상태 잠금 실패"))?;
    let next = match &state.state_path {
        Some(path) => {
            let _file_lock = acquire_state_file_lock(path)?;
            let mut next = state.read_allowed_from_disk(path)?;
            if allowed {
                next.insert(id.to_string(), ConsentRecord::bound_to(entry));
            } else {
                next.remove(id);
            }
            state.persist(&next)?;
            next
        }
        None => {
            let mut next = state.lock_allowed()?.clone();
            if allowed {
                next.insert(id.to_string(), ConsentRecord::bound_to(entry));
            } else {
                next.remove(id);
            }
            next
        }
    };
    *state.lock_allowed()? = next.clone();
    if let Ok(mut guard) = state.load_error.lock() {
        *guard = None;
    }
    list_views(state, &next)
        .into_iter()
        .find(|view| view.id == id)
        .ok_or_else(|| err("INTERNAL", "MCP 항목 조회 실패"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verified_catalog() -> Vec<McpCatalogEntry> {
        vec![
            McpCatalogEntry {
                id: "verified-tool",
                name: "검증된 도구",
                description: "테스트용 검증 완료 항목",
                scope: "test:read-only",
                definition: "tools=[read]",
                verified: true,
            },
            McpCatalogEntry {
                id: "unverified-tool",
                name: "미검증 도구",
                description: "테스트용 미검증 항목",
                scope: "test:read-only",
                definition: "tools=[read]",
                verified: false,
            },
        ]
    }

    #[test]
    fn builtin_catalog_defaults_to_blocked_and_unverified() {
        let state = McpState::new();
        let list = mcp_list(&state).unwrap();
        assert_eq!(list.len(), MCP_CATALOG.len());
        assert!(list.iter().all(|v| !v.allowed && !v.verified));
        assert!(list.iter().all(|v| v.blocked_reason.is_some()));
    }

    #[test]
    fn unverified_entry_cannot_be_allowed() {
        let state = McpState::new();
        let id = MCP_CATALOG[0].id;
        let result = mcp_set_allowed(&state, id, true);
        let message = result.unwrap_err();
        assert!(message.starts_with("MCP_UNVERIFIED:"), "{message}");
        // 거부 후에도 차단 상태 유지
        let view = mcp_list(&state)
            .unwrap()
            .into_iter()
            .find(|v| v.id == id)
            .unwrap();
        assert!(!view.allowed);
    }

    #[test]
    fn verified_entry_can_be_allowed_and_blocked_again() {
        let state = McpState::with_catalog(verified_catalog());
        let view = mcp_set_allowed(&state, "verified-tool", true).unwrap();
        assert!(view.allowed && view.verified && view.blocked_reason.is_none());
        let view = mcp_set_allowed(&state, "verified-tool", false).unwrap();
        assert!(!view.allowed && view.blocked_reason.is_some());
    }

    #[test]
    fn blocking_unverified_entry_is_always_allowed() {
        let state = McpState::with_catalog(verified_catalog());
        let view = mcp_set_allowed(&state, "unverified-tool", false).unwrap();
        assert!(!view.allowed);
    }

    #[test]
    fn unknown_id_is_invalid_input() {
        let state = McpState::new();
        let message = mcp_set_allowed(&state, "no-such-id", true).unwrap_err();
        assert!(message.starts_with("INVALID_INPUT:"), "{message}");
    }

    #[test]
    fn persisted_state_roundtrip_ignores_unverified_and_unknown_ids() {
        // DT2: pid 고정명은 같은 프로세스 재실행·잔존 파일과 충돌할 수
        // 있어 unique_test_dir(pid+나노초)로 바꾼다.
        let dir = unique_test_dir("persisted-roundtrip");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mcp_state.json");
        // 파일 변조 상황: 미검증·미지 ID가 허용으로 적혀 있어도 무시돼야 한다.
        std::fs::write(&path, r#"{"allowed_ids":["you-search","no-such-id"]}"#).unwrap();
        let state = McpState::load(&path).unwrap();
        assert!(mcp_list(&state).unwrap().iter().all(|v| !v.allowed));
        // 없는 파일이면 기본 차단으로 시작
        let missing = McpState::load(&dir.join("missing.json")).unwrap();
        assert!(mcp_list(&missing).unwrap().iter().all(|v| !v.allowed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn unique_test_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pickzero-mcp-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state_with_path(initially_allowed: bool, state_path: PathBuf) -> McpState {
        let mut allowed = HashMap::new();
        if initially_allowed {
            let entry = &verified_catalog()[0];
            allowed.insert(entry.id.to_string(), ConsentRecord::bound_to(entry));
        }
        McpState {
            catalog: verified_catalog(),
            allowed: Mutex::new(allowed),
            state_path: Some(state_path),
            load_error: Mutex::new(None),
        }
    }

    fn verified_view(state: &McpState) -> McpEntryView {
        mcp_list(state)
            .unwrap()
            .into_iter()
            .find(|view| view.id == "verified-tool")
            .unwrap()
    }

    fn tmp_leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp."))
            .collect()
    }

    #[test]
    fn persist_failure_keeps_previous_allowed_state() {
        // 쓰기 실패 주입: 상태 파일의 부모 자리에 일반 파일을 둬 임시 파일
        // 생성이 반드시 실패하게 한다(읽기 전용 권한은 root 실행 시 우회됨).
        let dir = unique_test_dir("persist-failure");
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "not a directory").unwrap();
        let bad_path = blocker.join("mcp_state.json");

        // 허용으로 바꾸려다 실패하면 차단 상태 그대로여야 한다.
        // 목록은 디스크를 다시 읽으므로(ES2) 읽을 수 없는 경로에서는
        // 오류로 드러나고, 메모리 상태 자체는 바뀌지 않는다.
        let state = state_with_path(false, bad_path.clone());
        assert!(mcp_set_allowed(&state, "verified-tool", true).is_err());
        assert!(mcp_list(&state).is_err());
        assert!(!state.allowed.lock().unwrap().contains_key("verified-tool"));

        // 차단으로 바꾸려다 실패하면 허용 상태 그대로여야 한다.
        let state = state_with_path(true, bad_path);
        assert!(mcp_set_allowed(&state, "verified-tool", false).is_err());
        assert!(mcp_list(&state).is_err());
        assert!(state.allowed.lock().unwrap().contains_key("verified-tool"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persist_rename_failure_keeps_state_and_cleans_tmp_file() {
        // 교체 실패 주입: 상태 파일 자리에 폴더를 둬 rename이 실패하게 한다.
        let dir = unique_test_dir("rename-failure");
        let state_path = dir.join("mcp_state.json");
        std::fs::create_dir_all(&state_path).unwrap();

        let state = state_with_path(false, state_path);
        assert!(mcp_set_allowed(&state, "verified-tool", true).is_err());
        assert!(mcp_list(&state).is_err());
        assert!(!state.allowed.lock().unwrap().contains_key("verified-tool"));
        assert!(tmp_leftovers(&dir).is_empty(), "{:?}", tmp_leftovers(&dir));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persist_success_writes_state_and_leaves_no_tmp_file() {
        let dir = unique_test_dir("persist-success");
        let state_path = dir.join("mcp_state.json");

        let state = state_with_path(false, state_path.clone());
        let view = mcp_set_allowed(&state, "verified-tool", true).unwrap();
        assert!(view.allowed);
        let raw = std::fs::read_to_string(&state_path).unwrap();
        assert!(raw.contains("verified-tool"), "{raw}");
        assert!(tmp_leftovers(&dir).is_empty(), "{:?}", tmp_leftovers(&dir));

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn two_verified_state(allowed_ids: &[&str], state_path: PathBuf) -> McpState {
        let catalog: Vec<McpCatalogEntry> = ["tool-a", "tool-b"]
            .into_iter()
            .map(|id| McpCatalogEntry {
                id,
                name: "검증된 도구",
                description: "테스트용 검증 완료 항목",
                scope: "test:read-only",
                definition: "tools=[read]",
                verified: true,
            })
            .collect();
        let allowed = catalog
            .iter()
            .filter(|entry| allowed_ids.contains(&entry.id))
            .map(|entry| (entry.id.to_string(), ConsentRecord::bound_to(entry)))
            .collect();
        McpState {
            catalog,
            allowed: Mutex::new(allowed),
            state_path: Some(state_path),
            load_error: Mutex::new(None),
        }
    }

    #[test]
    fn blocked_entry_not_resurrected_by_stale_instance() {
        // 두 인스턴스가 같은 파일을 공유한다. 한쪽이 차단한 뒤, 낡은
        // 메모리 상태를 든 다른 쪽이 다른 항목을 써도 차단이 되살아나면
        // 안 된다(쓰기 전 디스크 재읽기 위에 변경 적용).
        let dir = unique_test_dir("no-resurrect");
        let state_path = dir.join("mcp_state.json");
        std::fs::write(&state_path, r#"{"allowed_ids":["tool-a","tool-b"]}"#).unwrap();
        let stale = two_verified_state(&["tool-a", "tool-b"], state_path.clone());
        let other = two_verified_state(&["tool-a", "tool-b"], state_path.clone());

        mcp_set_allowed(&other, "tool-a", false).unwrap();
        let view = mcp_set_allowed(&stale, "tool-b", true).unwrap();
        assert!(view.allowed);

        let raw = std::fs::read_to_string(&state_path).unwrap();
        assert!(!raw.contains("tool-a"), "차단 부활: {raw}");
        assert!(raw.contains("tool-b"), "{raw}");
        // 낡았던 인스턴스의 메모리도 디스크 기준으로 맞춰진다.
        let list = mcp_list(&stale).unwrap();
        assert!(!list.iter().find(|v| v.id == "tool-a").unwrap().allowed);
        assert!(list.iter().find(|v| v.id == "tool-b").unwrap().allowed);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_writes_from_two_instances_both_survive() {
        // 서로 다른 항목을 동시에 허용해도 직렬화+재읽기로 둘 다 남아야 한다.
        let dir = unique_test_dir("concurrent");
        let state_path = dir.join("mcp_state.json");
        let a = std::sync::Arc::new(two_verified_state(&[], state_path.clone()));
        let b = std::sync::Arc::new(two_verified_state(&[], state_path.clone()));
        let ta = std::thread::spawn({
            let a = std::sync::Arc::clone(&a);
            move || mcp_set_allowed(&a, "tool-a", true)
        });
        let tb = std::thread::spawn({
            let b = std::sync::Arc::clone(&b);
            move || mcp_set_allowed(&b, "tool-b", true)
        });
        ta.join().unwrap().unwrap();
        tb.join().unwrap().unwrap();

        let raw = std::fs::read_to_string(&state_path).unwrap();
        assert!(raw.contains("tool-a") && raw.contains("tool-b"), "{raw}");
        assert!(tmp_leftovers(&dir).is_empty(), "{:?}", tmp_leftovers(&dir));
        let lock_leftovers: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".lock"))
            .collect();
        assert!(lock_leftovers.is_empty(), "{lock_leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn state_file_lock_drop_only_removes_own_token() {
        // BE2: 잠금 파일 내용이 다른 소유자 토큰으로 바뀌었으면 옛
        // 소유자의 Drop이 지우지 않고, 자기 토큰일 때만 지운다.
        let dir = unique_test_dir("lock-token");
        let state_path = dir.join("mcp_state.json");
        let lock_path = dir.join(".mcp_state.json.lock");
        let lock = acquire_state_file_lock(&state_path).unwrap();
        let own = std::fs::read_to_string(&lock_path).unwrap();
        assert_eq!(own.trim(), lock.token);
        // 탈취 후 새 소유자가 잡은 상황 흉내: 토큰 교체 뒤 Drop.
        std::fs::write(&lock_path, "other-owner-token\n").unwrap();
        drop(lock);
        assert!(lock_path.exists(), "남의 잠금 삭제 금지");
        // 자기 토큰인 잠금은 Drop에서 정리된다.
        std::fs::remove_file(&lock_path).unwrap();
        let lock = acquire_state_file_lock(&state_path).unwrap();
        drop(lock);
        assert!(!lock_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn lock_options(wait_ms: u64, heartbeat_ms: u64) -> LockOptions {
        LockOptions {
            wait: std::time::Duration::from_millis(wait_ms),
            stale_after: std::time::Duration::from_secs(30),
            heartbeat: std::time::Duration::from_millis(heartbeat_ms),
        }
    }

    fn backdate(path: &Path, secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn stale_empty_oversized_and_non_utf8_locks_are_stolen() {
        // DF2 결함1: 빈 파일·1,024바이트 초과·비UTF-8 잠금은 토큰이
        // 없어 종전에는 영원히 탈취 못 해 고착됐다. 낡으면(죽은
        // 소유자) 정체성 기준으로 탈취돼야 한다.
        for (label, bytes) in [
            ("empty", Vec::new()),
            ("oversized", vec![b'y'; (MAX_LOCK_FILE_BYTES + 1) as usize]),
            ("non-utf8", vec![0xff, 0xfe, 0x00]),
        ] {
            let dir = unique_test_dir(&format!("stale-{label}"));
            let state_path = dir.join("mcp_state.json");
            let lock_path = dir.join(".mcp_state.json.lock");
            std::fs::write(&lock_path, &bytes).unwrap();
            backdate(&lock_path, 60);
            let lock = acquire_state_file_lock_with(&state_path, lock_options(500, 5_000))
                .unwrap_or_else(|e| panic!("{label} 낡은 잠금 탈취 실패: {e}"));
            assert_eq!(read_lock_token(&lock_path), lock.token, "{label}");
            drop(lock);
            assert!(!lock_path.exists(), "{label}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn fresh_lock_wait_is_time_bounded_not_busy_loop() {
        // DF2 결함1: 낡지 않은 잠금은 명목 대기 시간만큼 기다린 뒤
        // 오류여야 한다(busy-loop로 즉시 소진 금지).
        let dir = unique_test_dir("fresh-wait");
        let state_path = dir.join("mcp_state.json");
        let lock_path = dir.join(".mcp_state.json.lock");
        std::fs::write(&lock_path, "live-owner\n").unwrap();
        let started = std::time::Instant::now();
        let result = acquire_state_file_lock_with(&state_path, lock_options(120, 5_000));
        let elapsed = started.elapsed();
        assert!(result.is_err());
        assert!(
            elapsed >= std::time::Duration::from_millis(110),
            "대기 미보장: {elapsed:?}"
        );
        // DT2: 상한 10초는 명목 대기(120ms)의 수십 배 폭주를 잡는
        // 가드다. 느린 러너 편차로 2초 상한이 플레이크가 되지 않게 둔다.
        assert!(elapsed < std::time::Duration::from_secs(10), "{elapsed:?}");
        assert_eq!(read_lock_token(&lock_path), "live-owner");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_but_flock_held_lock_is_not_stolen() {
        // DF2 결함1·2: 하트비트가 멈춰 낡아 보여도 flock을 쥔 살아
        // 있는 소유자는 탈취하지 않는다. 소유자가 죽으면(flock 해제)
        // 같은 파일이 탈취된다.
        let dir = unique_test_dir("flock-held");
        let state_path = dir.join("mcp_state.json");
        let lock_path = dir.join(".mcp_state.json.lock");
        std::fs::write(&lock_path, "hung-owner\n").unwrap();
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        assert!(try_lock_state_file(&holder));
        backdate(&lock_path, 60);
        let result = acquire_state_file_lock_with(&state_path, lock_options(120, 5_000));
        assert!(result.is_err(), "살아 있는 소유자 탈취 금지");
        assert_eq!(read_lock_token(&lock_path), "hung-owner");
        drop(holder);
        let lock = acquire_state_file_lock_with(&state_path, lock_options(500, 5_000)).unwrap();
        assert_eq!(read_lock_token(&lock_path), lock.token);
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn heartbeat_does_not_refresh_replaced_lock() {
        // DF2 결함2: 경로가 새 소유자 토큰으로 교체되면 옛 하트비트가
        // 새 잠금의 수정시각을 갱신하지 않는다.
        let dir = unique_test_dir("heartbeat-replaced");
        let state_path = dir.join("mcp_state.json");
        let lock_path = dir.join(".mcp_state.json.lock");
        let lock = acquire_state_file_lock_with(&state_path, lock_options(500, 10)).unwrap();
        std::fs::write(&lock_path, "other-owner-token\n").unwrap();
        backdate(&lock_path, 60);
        // DT2: 고정 sleep 뒤 한 번 재는 대신, 하트비트 주기(10ms)의
        // 20배 구간을 폴링하며 갱신이 일어나는 순간 실패한다.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
        loop {
            let age = std::fs::metadata(&lock_path)
                .unwrap()
                .modified()
                .unwrap()
                .elapsed()
                .unwrap();
            assert!(
                age > std::time::Duration::from_secs(30),
                "새 잠금 갱신 금지: {age:?}"
            );
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(lock);
        assert_eq!(read_lock_token(&lock_path), "other-owner-token");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claim_remove_restores_mismatched_lock() {
        // DF2 결함2: claim으로 집은 파일이 기대 정체성과 다르면
        // 지우지 않고 원래 경로로 되돌린다.
        let dir = unique_test_dir("claim-restore");
        let lock_path = dir.join(".mcp_state.json.lock");
        std::fs::write(&lock_path, "old-owner\n").unwrap();
        let expected = read_lock_identity(&lock_path).unwrap();
        std::fs::write(&lock_path, "new-owner-token\n").unwrap();
        let outcome = claim_remove_lock(&lock_path, &expected, None, true, None);
        assert_eq!(outcome, ClaimOutcome::Restored);
        assert_eq!(read_lock_token(&lock_path), "new-owner-token");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claim_remove_busy_when_flock_held_does_not_rename_eh2() {
        // EH2 결함1: 살아 있는 소유자(flock 보유)의 잠금은 rename
        // 자체를 하지 않아 lock_path 부재 창이 생기지 않는다.
        let dir = unique_test_dir("claim-busy");
        let lock_path = dir.join(".mcp_state.json.lock");
        std::fs::write(&lock_path, "live-owner\n").unwrap();
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        assert!(try_lock_state_file(&holder));
        let expected = read_lock_identity(&lock_path).unwrap();
        let outcome = claim_remove_lock(&lock_path, &expected, None, true, None);
        assert_eq!(outcome, ClaimOutcome::Busy);
        assert_eq!(read_lock_token(&lock_path), "live-owner");
        drop(holder);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sweep_orphan_claims_respects_age_and_flock_eh2() {
        // EH2 결함1+ES2: 고아 claim 스윕은 나이 초과+flock 해제
        // 조건을 전부 만족할 때만 지운다(own_token 인자는 제거).
        let dir = unique_test_dir("claim-sweep");
        let lock_path = dir.join(".mcp_state.json.lock");
        let old_claim = dir.join("..mcp_state.json.lock.claim-1-1-1");
        let fresh_claim = dir.join("..mcp_state.json.lock.claim-1-2-2");
        let own_claim = dir.join("..mcp_state.json.lock.claim-1-3-3");
        let held_claim = dir.join("..mcp_state.json.lock.claim-1-4-4");
        std::fs::write(&old_claim, "dead-owner\n").unwrap();
        std::fs::write(&fresh_claim, "dead-owner\n").unwrap();
        std::fs::write(&own_claim, "my-token\n").unwrap();
        std::fs::write(&held_claim, "live-owner\n").unwrap();
        backdate(&old_claim, 300);
        backdate(&own_claim, 300);
        backdate(&held_claim, 300);
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&held_claim)
            .unwrap();
        assert!(try_lock_state_file(&holder));
        let removed = sweep_orphan_claims(&lock_path, std::time::Duration::from_secs(120));
        assert_eq!(removed, 2);
        assert!(!old_claim.exists());
        assert!(fresh_claim.exists(), "나이 미달 claim 유지");
        assert!(
            !own_claim.exists(),
            "나이 초과+flock 해제면 토큰과 무관하게 정리"
        );
        assert!(held_claim.exists(), "flock 보유 claim 유지");
        drop(holder);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn heartbeat_survives_transient_token_mismatch_eh2() {
        // EH2 결함2: 토큰 불일치가 일시적이면 하트비트가 영구
        // 중단되지 않고, 토큰이 돌아오면 수정시각 갱신을 재개한다.
        let dir = unique_test_dir("heartbeat-transient");
        let state_path = dir.join("mcp_state.json");
        let lock_path = dir.join(".mcp_state.json.lock");
        let lock = acquire_state_file_lock_with(&state_path, lock_options(500, 50)).unwrap();
        let own_token = lock.token.clone();
        std::fs::write(&lock_path, "transient-other\n").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(75));
        std::fs::write(&lock_path, format!("{own_token}\n")).unwrap();
        backdate(&lock_path, 60);
        // 갱신 재개를 폴링으로 확인한다(고정 sleep 단언 금지).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let age = std::fs::metadata(&lock_path)
                .unwrap()
                .modified()
                .unwrap()
                .elapsed()
                .unwrap();
            if age < std::time::Duration::from_secs(30) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "하트비트 재개 실패: {age:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_state_and_lock_files_are_capped() {
        // AS2: 거대 상태 파일은 전량 읽지 않고 오류로 거부하고,
        // 거대 잠금 파일 토큰은 어떤 소유자와도 일치하지 않는다.
        let dir = unique_test_dir("oversized");
        let state_path = dir.join("mcp_state.json");
        std::fs::write(&state_path, vec![b'x'; (MAX_STATE_FILE_BYTES + 1) as usize]).unwrap();
        let err = McpState::load(&state_path).err().expect("상한 초과 거부");
        assert!(err.contains("너무 큽니다"), "{err}");
        let lock_path = dir.join(".mcp_state.json.lock");
        std::fs::write(&lock_path, vec![b'y'; (MAX_LOCK_FILE_BYTES + 1) as usize]).unwrap();
        assert_eq!(read_lock_token(&lock_path), "");
        std::fs::write(&lock_path, "owner-token\n").unwrap();
        assert_eq!(read_lock_token(&lock_path), "owner-token");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn consent_is_bound_to_definition_hash_and_scope() {
        // 승인 뒤 정의(설명·범위·정의 원문 중 하나)가 바뀌면 같은 ID라도
        // 옛 동의는 무효가 되고 재승인 사유가 표시돼야 한다.
        let dir = unique_test_dir("consent-binding");
        let state_path = dir.join("mcp_state.json");
        let state = McpState {
            catalog: verified_catalog(),
            allowed: Mutex::new(HashMap::new()),
            state_path: Some(state_path.clone()),
            load_error: Mutex::new(None),
        };
        let view = mcp_set_allowed(&state, "verified-tool", true).unwrap();
        assert!(view.allowed && view.blocked_reason.is_none());
        let raw = std::fs::read_to_string(&state_path).unwrap();
        assert!(raw.contains(&view.definition_hash), "{raw}");
        assert!(raw.contains("test:read-only"), "{raw}");
        assert!(!raw.contains("allowed_ids"), "구형식 재기록 금지: {raw}");

        // 정의가 바뀐 다음 버전 흉내: 같은 상태 파일을 새 카탈로그로 읽는다.
        let mut changed = verified_catalog();
        changed[0].definition = "tools=[read,write]";
        let reloaded = McpState {
            catalog: changed,
            allowed: Mutex::new(HashMap::new()),
            state_path: Some(state_path.clone()),
            load_error: Mutex::new(None),
        };
        *reloaded.allowed.lock().unwrap() = reloaded.read_allowed_from_disk(&state_path).unwrap();
        let view = verified_view(&reloaded);
        assert!(!view.allowed, "정의 변경 뒤 옛 동의로 허용되면 안 된다");
        assert_eq!(
            view.blocked_reason.as_deref(),
            Some(BLOCKED_DEFINITION_CHANGED)
        );
        // 재승인하면 새 해시에 결합돼 다시 허용된다.
        let view = mcp_set_allowed(&reloaded, "verified-tool", true).unwrap();
        assert!(view.allowed && view.blocked_reason.is_none());

        // 범위만 바뀌어도 마찬가지다.
        let mut rescoped = verified_catalog();
        rescoped[0].scope = "test:read-write";
        rescoped[0].definition = "tools=[read,write]";
        let reloaded = McpState {
            catalog: rescoped,
            allowed: Mutex::new(HashMap::new()),
            state_path: Some(state_path.clone()),
            load_error: Mutex::new(None),
        };
        *reloaded.allowed.lock().unwrap() = reloaded.read_allowed_from_disk(&state_path).unwrap();
        let view = verified_view(&reloaded);
        assert!(!view.allowed);
        assert_eq!(
            view.blocked_reason.as_deref(),
            Some(BLOCKED_DEFINITION_CHANGED)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_allowed_ids_without_binding_require_reapproval() {
        // 구형식(ID만)은 결합 정보가 없어 승인으로 인정하지 않는다.
        let dir = unique_test_dir("legacy-consent");
        let state_path = dir.join("mcp_state.json");
        std::fs::write(&state_path, r#"{"allowed_ids":["verified-tool"]}"#).unwrap();
        let state = McpState {
            catalog: verified_catalog(),
            allowed: Mutex::new(HashMap::new()),
            state_path: Some(state_path.clone()),
            load_error: Mutex::new(None),
        };
        *state.allowed.lock().unwrap() = state.read_allowed_from_disk(&state_path).unwrap();
        let view = verified_view(&state);
        assert!(!view.allowed);
        assert_eq!(
            view.blocked_reason.as_deref(),
            Some(BLOCKED_DEFINITION_CHANGED)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_consent_is_visible_and_deletable_via_block() {
        // CX2 결함1: 미검증 항목에 남은 동의 기록(구형식·파일 잔재)은
        // 허용이 되지 않으면서도 has_consent로 드러나야 하고, 차단
        // (allowed=false)으로 지울 수 있어야 한다. 화면 삭제 버튼의
        // 백엔드 경로가 이 차단 호출이다.
        let dir = unique_test_dir("consent-delete");
        let state_path = dir.join("mcp_state.json");
        std::fs::write(&state_path, r#"{"allowed_ids":["unverified-tool"]}"#).unwrap();
        let state = McpState {
            catalog: verified_catalog(),
            allowed: Mutex::new(HashMap::new()),
            state_path: Some(state_path.clone()),
            load_error: Mutex::new(None),
        };
        *state.allowed.lock().unwrap() = state.read_allowed_from_disk(&state_path).unwrap();
        let view = mcp_list(&state)
            .unwrap()
            .into_iter()
            .find(|v| v.id == "unverified-tool")
            .unwrap();
        assert!(!view.allowed && !view.verified);
        assert!(view.has_consent, "무효 동의 기록이 화면에 드러나야 한다");
        // DW2: 미검증 사유가 정의 변경(구형식 무효) 사실을 가리면 안 된다.
        let reason = view.blocked_reason.as_deref().unwrap_or_default();
        assert!(reason.contains(BLOCKED_UNVERIFIED), "{reason}");
        assert!(reason.contains(BLOCKED_DEFINITION_CHANGED), "{reason}");
        let view = mcp_set_allowed(&state, "unverified-tool", false).unwrap();
        assert!(
            !view.allowed && !view.has_consent,
            "차단으로 동의 기록이 지워져야 한다"
        );
        let raw = std::fs::read_to_string(&state_path).unwrap();
        assert!(
            !raw.contains("unverified-tool"),
            "파일에서도 지워져야 한다: {raw}"
        );

        // 정의 변경으로 무효인 동의도 같은 경로로 지워진다.
        let state = McpState::with_catalog(verified_catalog());
        let view = mcp_set_allowed(&state, "verified-tool", true).unwrap();
        assert!(view.allowed && view.has_consent);
        let view = mcp_set_allowed(&state, "verified-tool", false).unwrap();
        assert!(!view.allowed && !view.has_consent);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocked_reasons_are_single_source_and_catalog_has_no_unenforced_limit() {
        // 차단 사유 3중 불일치 방지: 목록 사유는 상수 문구 그대로다.
        let state = McpState::with_catalog(verified_catalog());
        let list = mcp_list(&state).unwrap();
        assert_eq!(
            list[0].blocked_reason.as_deref(),
            Some(BLOCKED_NOT_APPROVED)
        );
        assert_eq!(list[1].blocked_reason.as_deref(), Some(BLOCKED_UNVERIFIED));
        // 내장 설명에 집행되지 않는 한도 수치(일 100회)를 적지 않는다.
        for entry in MCP_CATALOG {
            assert!(!entry.description.contains("100회"), "{}", entry.id);
            assert!(entry.description.contains("미구현"), "{}", entry.id);
            assert_eq!(entry.definition_hash().len(), 64);
        }
    }

    #[test]
    fn blocked_reason_does_not_hide_definition_change() {
        // DW2: 미검증 + 정의 변경 동의는 두 사유를 병기하고, 검증됐지만
        // 범위·정의가 비어 동의 불가인 항목에 현재 정의와 맞는 동의가
        // 있으면 정의 변경으로 오표시하지 않는다.
        let mut catalog = verified_catalog();
        catalog[1].definition = "tools=[read,write]";
        let state = McpState::with_catalog(catalog);
        state.allowed.lock().unwrap().insert(
            "unverified-tool".to_string(),
            ConsentRecord {
                id: "unverified-tool".to_string(),
                definition_hash: "0".repeat(64),
                scope: "test:read-only".to_string(),
            },
        );
        let view = mcp_list(&state)
            .unwrap()
            .into_iter()
            .find(|v| v.id == "unverified-tool")
            .unwrap();
        let reason = view.blocked_reason.as_deref().unwrap_or_default();
        assert!(reason.contains(BLOCKED_UNVERIFIED), "{reason}");
        assert!(reason.contains(BLOCKED_DEFINITION_CHANGED), "{reason}");

        let mut empty_scope = verified_catalog();
        empty_scope[0].scope = "";
        let consent = ConsentRecord::bound_to(&empty_scope[0]);
        let state = McpState::with_catalog(empty_scope);
        state
            .allowed
            .lock()
            .unwrap()
            .insert("verified-tool".to_string(), consent);
        let view = verified_view(&state);
        assert!(!view.allowed && view.has_consent);
        // ES2: 검증됐지만 범위·정의가 비면 미검증으로 오표시하지
        // 않고 consentable=false로 화면 토글 판정과 맞춘다.
        assert!(view.verified && !view.consentable);
        assert_eq!(
            view.blocked_reason.as_deref(),
            Some(BLOCKED_INCOMPLETE_DEFINITION)
        );
    }

    #[test]
    fn load_failure_is_not_disguised_as_consent_deletion_es2() {
        // ES2 결함2: 시작 로드 실패 상태는 목록에서 오류로 드러나고,
        // 파일이 고쳐지면 다음 조회에서 동의가 그대로 보인다.
        let dir = unique_test_dir("load-failed");
        std::fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("mcp_state.json");
        std::fs::write(&state_path, "{broken").unwrap();
        let mut state = McpState::load_failed(&state_path, "형식 오류".to_string());
        state.catalog = verified_catalog();
        let err = mcp_list(&state).unwrap_err();
        assert!(err.contains("동의가 지워진 것이 아니"), "{err}");
        // 변경도 디스크 재읽기 실패로 거부되고 파일을 덮지 않는다.
        assert!(mcp_set_allowed(&state, "verified-tool", false).is_err());
        assert_eq!(std::fs::read_to_string(&state_path).unwrap(), "{broken");
        // 파일을 고치면(동의 기록 포함) 목록이 복구된다.
        let consent = ConsentRecord::bound_to(&verified_catalog()[0]);
        let body = serde_json::to_string(&PersistedState {
            allowed_ids: Vec::new(),
            consents: vec![consent],
        })
        .unwrap();
        std::fs::write(&state_path, body).unwrap();
        let view = verified_view(&state);
        assert!(view.allowed && view.has_consent && view.consentable);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_reflects_other_process_changes_es2() {
        // ES2 결함15: 목록은 디스크를 다시 읽어 타 프로세스 변경을
        // 낡은 메모리로 가리지 않는다.
        let dir = unique_test_dir("list-fresh");
        std::fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("mcp_state.json");
        let state = state_with_path(false, state_path.clone());
        assert!(!verified_view(&state).allowed);
        // 다른 프로세스가 동의 파일을 직접 교체한 상황.
        let consent = ConsentRecord::bound_to(&verified_catalog()[0]);
        let body = serde_json::to_string(&PersistedState {
            allowed_ids: Vec::new(),
            consents: vec![consent],
        })
        .unwrap();
        std::fs::write(&state_path, body).unwrap();
        assert!(verified_view(&state).allowed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_claim_blocks_new_lock_acquire_es2() {
        // ES2 결함3: 복원 대기 claim이 있으면 lock_path가 비어 있어도
        // 새 잠금을 만들지 않는다(이중 소유 차단).
        let dir = unique_test_dir("pending-claim");
        std::fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("mcp_state.json");
        let claim = dir.join("..mcp_state.json.lock.claim-9-9-9");
        std::fs::write(&claim, "live-owner\n").unwrap();
        let result = acquire_state_file_lock_with(&state_path, lock_options(120, 50));
        assert!(result.is_err());
        assert!(!dir.join(".mcp_state.json.lock").exists());
        // claim이 사라지면 정상 획득된다.
        std::fs::remove_file(&claim).unwrap();
        let lock = acquire_state_file_lock_with(&state_path, lock_options(500, 50)).unwrap();
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dead_young_and_future_claims_do_not_block_su4_su12() {
        // SU4·SU12: flock 해제된 죽은 claim은 나이 120초 미만이어도
        // 유예(2초) 뒤에는 새 잠금을 막지 않고, 미래 mtime claim도
        // 영구 차단·잔류하지 않는다(스윕 대상).
        let dir = unique_test_dir("dead-claim");
        std::fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("mcp_state.json");
        let lock_path = lock_path_for(&state_path);
        let dead = dir.join("..mcp_state.json.lock.claim-1-1-1");
        std::fs::write(&dead, "dead-owner\n").unwrap();
        backdate(&dead, 10);
        assert!(!pending_claim_blocks(&lock_path), "죽은 young claim 차단 금지");
        let lock = acquire_state_file_lock_with(&state_path, lock_options(500, 50)).unwrap();
        drop(lock);
        // 미래 mtime 잔재는 스윕으로 지워진다.
        let future = dir.join("..mcp_state.json.lock.claim-2-2-2");
        std::fs::write(&future, "dead-owner\n").unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&future)
            .unwrap();
        file.set_modified(
            std::time::SystemTime::now() + std::time::Duration::from_secs(86_400),
        )
        .unwrap();
        drop(file);
        assert!(!pending_claim_blocks(&lock_path), "미래 claim 차단 금지");
        let removed =
            sweep_orphan_claims(&lock_path, std::time::Duration::from_secs(120));
        assert!(removed >= 1 && !future.exists(), "미래 claim 스윕");
        // SU8 fail-closed: 부모 디렉터리를 읽을 수 없으면 차단한다.
        let missing = dir.join("no-such-dir").join(".mcp_state.json.lock");
        assert!(pending_claim_blocks(&missing), "조회 실패는 fail-closed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claim_remove_ignores_heartbeat_mtime_only_change_es2() {
        // ES2 결함3: 하트비트가 수정시각만 바꾼 잠금은 같은 정체성이라
        // 복원 창 없이 제거된다(토큰+길이 대조).
        let dir = unique_test_dir("claim-mtime");
        std::fs::create_dir_all(&dir).unwrap();
        let lock_path = dir.join(".mcp_state.json.lock");
        std::fs::write(&lock_path, "owner-token\n").unwrap();
        let expected = read_lock_identity(&lock_path).unwrap();
        backdate(&lock_path, 60);
        let outcome = claim_remove_lock(&lock_path, &expected, None, true, None);
        assert_eq!(outcome, ClaimOutcome::Removed);
        assert!(!lock_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
