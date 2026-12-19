//! 로컬 Agent Skills(SKILL.md) 읽기 전용 모듈(0.5.3 레인3).
//!
//! 사용자가 지정한 로컬 폴더 아래의 `SKILL.md` 파일만 읽는다.
//! - 점진 공개: 목록(`list_skills`)은 제목·설명(파일 앞부분에서 추출)만
//!   화면에 돌려주고 본문 내용은 돌려주지 않는다. 다만 변경 감지 해시와
//!   UTF-8 판정을 위해 상한 이하 파일은 목록 단계에서 전량을 읽어
//!   해시만 남기고 본문은 버린다. 본문 반환은 보낼 때(`read_skill`)만 한다.
//! - 스크립트 실행 절대 금지: 이 모듈에는 프로세스 실행 코드가 없고,
//!   `scripts/` 등 SKILL.md가 아닌 파일은 열지도 않는다. 본문 텍스트만
//!   질문 프롬프트(첨부 경로)에 붙이는 용도다.
//! - 경로 탈출 차단: 루트·대상 파일을 canonicalize해 루트 안인지 확인하고,
//!   심볼릭 링크(정션 포함)는 따라가지 않는다. id의 `..`·절대경로·
//!   역슬래시 구분자는 거부한다. 하드 링크(링크 수 2 이상) SKILL.md는
//!   폴더 밖 파일과 같은 내용일 수 있어 목록에서 차단 표시하고 읽기를
//!   거부한다. 비UTF-8 경로 구성요소는 id로 무손실 표현이 안 돼 제외한다.
//! - 크기 상한: 파일당 64KiB(상한+1바이트까지만 읽어 판정), 목록 최대
//!   200개, 탐색 깊이·폴더 수·폴더당/전체 항목 수 상한(초과 시 truncated).
//! - 변경 감지: 목록·읽기 모두 본문 SHA-256 해시(content_hash)와 수정
//!   시각·크기를 함께 돌려줘, 선택 뒤 파일이 바뀌면(같은 크기·같은
//!   수정시각 편집, 수정시각 0 포함) 화면이 전송 전에 재확인한다.
//!   제목·설명은 목록·읽기 모두 파일 앞 HEAD_BYTES바이트에서 같은
//!   범위로 뽑아 제목 기준이 어긋나지 않는다(CW2).
//! - 목록 불완전 고지: 상한 도달(truncated)과 링크·읽기 불가·경로 문자
//!   문제로 제외한 항목 수를 함께 돌려줘 화면이 상시 표시한다(CW2).
//!   비UTF-8 본문은 목록 단계에서 차단 사유를 붙여 선택을 막는다(CW2).
//! - 민감정보: 제목·설명(목록)과 본문(읽기)을 sensitive::detect로 검사해
//!   종류 라벨만 돌려준다. 실제 전송 차단은 기존 경로가 맡는다. 스킬 본문은
//!   화면이 첨부(attachments)로 붙이므로, 전송 전 sensitive_scan 확인 창과
//!   백엔드 enforce_sensitive(질문+첨부 합본 검사)를 그대로 경유하고,
//!   첨부 본문은 history에 저장되지 않는다(service.rs combine_prompt).

use std::collections::HashSet;
use std::fs::{File, Metadata};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::error::{err, invalid, is_format_char, ApiResult};
use crate::sensitive;

/// 스킬 파일 1개 상한(바이트). 첨부 상한(200KB)보다 작게 잡아
/// 질문+첨부 합본이 프롬프트 길이 제한에 닿지 않게 한다.
pub const MAX_SKILL_BYTES: u64 = 64 * 1024;
/// 목록 단계에서 읽는 앞부분 상한(제목·설명만, 점진 공개).
const HEAD_BYTES: u64 = 8 * 1024;
const MAX_SKILLS: usize = 200;
const MAX_DEPTH: usize = 6;
const MAX_DIRS: usize = 1000;
/// 폴더 하나에서 살펴보는 항목 수 상한. 항목이 수백만 개여도 전부
/// 수집·정렬하지 않고 이만큼만 모은 뒤 truncated로 알린다.
const MAX_ENTRIES_PER_DIR: usize = 1000;
/// 목록 스캔 전체에서 살펴보는 항목 수 상한(폴더 수 상한과 곱해져도
/// 작업량이 유계가 되도록).
const MAX_ENTRIES_SCANNED: usize = 10_000;
/// 루트 경로 길이 상한(글자 수). 화면 입력 칸 maxlength와 같은 값이며,
/// canonical 경로(링크 펼침·긴 폴더명)가 입력보다 길어져도 저장한
/// canonical root로 다시 읽을 수 있게 넉넉히 잡는다(DV2).
pub const MAX_SKILL_ROOT_CHARS: usize = 8192;
/// 스킬 id(상대 경로) 길이 상한(글자 수). 깊이 상한(6단계) 안에서도
/// 폴더명이 길면 id가 1,024자를 넘을 수 있어, 목록에 나온 스킬을
/// 읽기가 길이로 거부하지 않게 루트와 같은 상한을 쓴다(DV2).
pub const MAX_SKILL_ID_CHARS: usize = 8192;
const MAX_TITLE_CHARS: usize = 120;
const MAX_DESC_CHARS: usize = 300;

/// 목록 항목(본문 없음). CONTRACT snake_case.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SkillMeta {
    /// 루트 기준 상대 경로('/' 구분). skill_read의 id로 그대로 쓴다.
    pub id: String,
    pub title: String,
    pub description: String,
    pub size_bytes: u64,
    /// 파일 수정 시각(unix ms). 선택 뒤 파일이 바뀌었는지 화면이
    /// 크기·제목과 함께 대조해 전송 전 재확인하는 기준이다(AP2+CE2).
    /// 시각을 읽을 수 없으면 0(대조에서 제외, 크기·제목만으로 판정).
    pub modified_unix_ms: u64,
    /// 본문 SHA-256 해시(hex). 선택 뒤 변경 감지 대조용이며 본문 자체는
    /// 담지 않는다. 차단 항목(크기 초과·하드 링크·비UTF-8 등)은 빈 문자열.
    pub content_hash: String,
    /// 제목·설명에서 감지된 민감정보 종류·건수(본문 검사는 보낼 때).
    /// 종류만 보여주면 규모를 알 수 없어 건수까지 함께 담는다(CY2 결함5).
    pub sensitive_found: Vec<SkillSensitiveFound>,
    /// 크기 초과 등으로 쓸 수 없으면 사유. 쓸 수 있으면 None.
    pub blocked_reason: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SkillListResult {
    /// 실제로 연 루트 폴더(canonical 경로 표시용).
    pub root: String,
    pub skills: Vec<SkillMeta>,
    /// 상한(개수·깊이·폴더 수)에 걸려 일부만 보여주면 true.
    pub truncated: bool,
    /// 링크(심볼릭 링크·정션)라 따라가지 않아 제외한 항목 수(CW2).
    pub skipped_links: usize,
    /// 권한·읽기 오류로 살펴보지 못해 제외한 폴더·항목 수(CW2).
    pub skipped_unreadable: usize,
    /// 경로에 읽을 수 없는 문자(비UTF-8 등)가 있어 제외한 스킬 수(CW2).
    pub skipped_bad_paths: usize,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SkillSensitiveFound {
    pub kind: String,
    pub label: String,
    /// 겹치지 않는 탐지 건수(원문·위치는 담지 않는다).
    pub count: usize,
}

/// 선택한 스킬 본문(보낼 때만 읽는다).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SkillBody {
    pub id: String,
    pub title: String,
    pub description: String,
    pub body: String,
    pub size_bytes: u64,
    /// 본문 SHA-256 해시(hex). 목록의 content_hash와 다르면 선택 뒤
    /// 파일이 바뀐 것이다(크기·수정시각이 같아도 잡는다, CW2).
    pub content_hash: String,
    /// 읽은 파일의 수정 시각(unix ms, 읽을 수 없으면 0). 목록의
    /// modified_unix_ms와 다르면 선택 뒤 파일이 바뀐 것이다.
    pub modified_unix_ms: u64,
    /// 본문에서 감지된 민감정보 종류·라벨(원문 조각은 담지 않는다).
    pub sensitive_found: Vec<SkillSensitiveFound>,
}

fn skill_err(code: &str, message: impl std::fmt::Display) -> String {
    err(code, message)
}

/// UNC·장치 경로 표기인지(AU2). 네트워크 공유(\\서버\공유)와
/// Windows 장치 경로(\\.\, \\?\, \??\)는 임의 루트 지정으로
/// 원격 파일 읽기가 되므로 허용하지 않는다. 로컬 폴더만 연다.
fn is_unc_or_device_path(root: &str) -> bool {
    let normalized = root.replace('/', "\\");
    if normalized.starts_with("\\\\") {
        return true; // UNC·\\.\·\\?\ 전부 포함
    }
    if normalized.starts_with("\\??\\") {
        return true;
    }
    // 드라이브 상대 경로(C:폴더)는 현재 폴더 기준이라 거부한다.
    let bytes = root.as_bytes();
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && !matches!(bytes.get(2), Some(b'\\' | b'/'))
    {
        return true;
    }
    // Windows 루트 상대(\폴더)는 드라이브가 암묵적이라 거부한다.
    #[cfg(windows)]
    if root.starts_with('\\') {
        return true;
    }
    false
}

/// 윈도우 탐색기 "경로로 복사"가 붙이는 감싼 따옴표를 벗긴다(AJ2+BH2).
/// 짝이 맞는 바깥 따옴표만 반복해서 벗기고, 한쪽만 있는 따옴표는
/// 경로 일부로 보고 그대로 둔다(UNC·장치 검사는 벗긴 뒤에 한다).
fn strip_path_quotes(root: &str) -> &str {
    let mut root = root.trim();
    loop {
        let bytes = root.as_bytes();
        if bytes.len() >= 2
            && (bytes[0] == b'"' || bytes[0] == b'\'')
            && bytes[bytes.len() - 1] == bytes[0]
        {
            root = root[1..root.len() - 1].trim();
        } else {
            return root;
        }
    }
}

/// 루트 폴더를 검증하고 canonical 경로를 돌려준다.
/// 임의 로컬 폴더 지정은 사용자가 직접 입력하는 기능이라 유지하되,
/// UNC·장치 경로와 과도한 길이는 거부한다(AU2).
fn canonical_root(root: &str) -> ApiResult<PathBuf> {
    let root = strip_path_quotes(root);
    if root.is_empty() {
        return Err(invalid("스킬 폴더 경로를 입력해 주세요."));
    }
    if root.chars().count() > MAX_SKILL_ROOT_CHARS {
        return Err(invalid(format!(
            "스킬 폴더 경로가 너무 깁니다. {MAX_SKILL_ROOT_CHARS}자 이하로 입력해 주세요."
        )));
    }
    if root.chars().any(|c| c.is_control() || is_format_char(c)) {
        return Err(invalid("스킬 폴더 경로에 쓸 수 없는 문자가 있습니다."));
    }
    if is_unc_or_device_path(root) {
        return Err(invalid(
            "네트워크 공유(UNC)·장치 경로는 스킬 폴더로 쓸 수 없습니다. 내 PC의 로컬 폴더를 지정해 주세요.",
        ));
    }
    let path = Path::new(root);
    let canon = path.canonicalize().map_err(|_| {
        skill_err(
            "SKILL_ROOT_NOT_FOUND",
            "스킬 폴더를 찾지 못했습니다. 경로가 맞는지 확인해 주세요.",
        )
    })?;
    // 심볼릭 링크·정션을 거쳐 네트워크 공유로 canonicalize된
    // 경우도 막는다(입력 표기 검사만으로는 부족하다).
    let canon_text = canon.to_string_lossy();
    if canon_text.starts_with(r"\\?\UNC\")
        || (canon_text.starts_with(r"\\") && !canon_text.starts_with(r"\\?\"))
    {
        return Err(invalid(
            "네트워크 공유(UNC)·장치 경로는 스킬 폴더로 쓸 수 없습니다. 내 PC의 로컬 폴더를 지정해 주세요.",
        ));
    }
    if !canon.is_dir() {
        return Err(invalid(
            "스킬 폴더 경로가 폴더가 아닙니다. 폴더 경로를 입력해 주세요.",
        ));
    }
    // canonical root를 화면이 저장해 다시 읽기에 쓰므로, 비UTF-8 구성요소가
    // 있으면 lossy 표시 경로가 다른 폴더를 가리킬 수 있어 거부한다.
    if canon.components().any(|c| c.as_os_str().to_str().is_none()) {
        return Err(invalid(
            "스킬 폴더 경로에 읽을 수 없는 문자가 있습니다. 다른 폴더를 지정해 주세요.",
        ));
    }
    Ok(canon)
}

/// Windows canonical 경로의 `\\?\` 접두사는 표시에서만 떼어 낸다.
fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    }
}

fn is_skill_file_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("SKILL.md")
}

const HARD_LINK_BLOCKED: &str =
    "하드 링크된 스킬 파일은 폴더 밖 파일일 수 있어 쓸 수 없습니다. 원본을 폴더 안에 복사해 주세요.";

/// 열린 파일의 하드 링크 수. 확인에 실패하면 None(호출 쪽에서 차단한다).
#[cfg(unix)]
fn hard_link_count(_file: &File, meta: &Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(meta.nlink())
}

/// Windows 표준 메타데이터에는 링크 수가 없어 열린 핸들로 Win32에 묻는다.
#[cfg(windows)]
fn hard_link_count(file: &File, _meta: &Metadata) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    // BY_HANDLE_FILE_INFORMATION과 같은 배치.
    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(
            handle: *mut std::ffi::c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
    }
    let mut info = ByHandleFileInformation {
        file_attributes: 0,
        creation_time: FileTime { low: 0, high: 0 },
        last_access_time: FileTime { low: 0, high: 0 },
        last_write_time: FileTime { low: 0, high: 0 },
        volume_serial_number: 0,
        file_size_high: 0,
        file_size_low: 0,
        number_of_links: 0,
        file_index_high: 0,
        file_index_low: 0,
    };
    // SAFETY: handle은 열린 파일의 핸들이고 info는 쓰기 가능한 지역 변수다.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        None
    } else {
        Some(u64::from(info.number_of_links))
    }
}

#[cfg(not(any(unix, windows)))]
fn hard_link_count(_file: &File, _meta: &Metadata) -> Option<u64> {
    Some(1)
}

/// 링크 수가 2 이상이거나 확인이 안 되면 차단한다(0은 열린 뒤 지워진 파일).
fn hard_link_blocked(file: &File, meta: &Metadata) -> bool {
    !matches!(hard_link_count(file, meta), Some(0 | 1))
}

/// 열린 파일의 동일성 키(장치·볼륨, inode·파일 인덱스).
/// 경로명 재개방 없이 "연 핸들이 검증한 그 파일인지" 대조하는 데 쓴다.
#[cfg(unix)]
fn file_identity(_file: &File, meta: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    Some((meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn file_identity(file: &File, _meta: &Metadata) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle as _;
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    // BY_HANDLE_FILE_INFORMATION과 같은 배치.
    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(
            handle: *mut std::ffi::c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
    }
    let mut info = ByHandleFileInformation {
        file_attributes: 0,
        creation_time: FileTime { low: 0, high: 0 },
        last_access_time: FileTime { low: 0, high: 0 },
        last_write_time: FileTime { low: 0, high: 0 },
        volume_serial_number: 0,
        file_size_high: 0,
        file_size_low: 0,
        number_of_links: 0,
        file_index_high: 0,
        file_index_low: 0,
    };
    // SAFETY: handle은 열린 파일의 핸들이고 info는 쓰기 가능한 지역 변수다.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        None
    } else {
        Some((
            u64::from(info.volume_serial_number),
            (u64::from(info.file_index_high) << 32) | u64::from(info.file_index_low),
        ))
    }
}

#[cfg(not(any(unix, windows)))]
fn file_identity(_file: &File, _meta: &Metadata) -> Option<(u64, u64)> {
    None
}

/// 열린 핸들이 가리키는 파일이 지금 `path`가 가리키는 파일과 같은지
/// 동일성 키로 대조한다(AS2 TOCTOU 재검증). 확인(경로 검증)과 열기
/// 사이에 파일이 링크·다른 파일로 교체됐으면 키가 달라 거부된다.
/// 키를 확인할 수 없는 플랫폼에서는 안전 쪽으로 false다.
fn opened_file_matches_path(file: &File, path: &Path) -> bool {
    let Ok(opened_meta) = file.metadata() else {
        return false;
    };
    let Some(opened_id) = file_identity(file, &opened_meta) else {
        return false;
    };
    let Ok(path_file) = File::open(path) else {
        return false;
    };
    let Ok(path_meta) = path_file.metadata() else {
        return false;
    };
    file_identity(&path_file, &path_meta) == Some(opened_id)
}

/// 파일 앞부분만 읽는다(목록용). UTF-8이 깨진 부분은 lossy로 둔다.
/// 하드 링크 판정과 같은 열린 핸들에서 읽어 교체 경합을 줄인다.
fn read_head(file: &File) -> ApiResult<String> {
    let mut buf = Vec::new();
    file.take(HEAD_BYTES).read_to_end(&mut buf).map_err(|e| {
        skill_err(
            "SKILL_READ_FAILED",
            format!("스킬 파일을 읽지 못했습니다: {e}"),
        )
    })?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// 본문 SHA-256 해시(hex). 변경 감지 전용이라 본문은 남기지 않는다.
fn content_hash(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 파일 앞 HEAD_BYTES바이트를 lossy 문자열로 바꾼다. 목록·읽기가 같은
/// 바이트 범위를 써야 제목·설명 기준이 어긋나지 않는다(CW2: 읽기가
/// 글자 수 기준으로 더 넓게 읽던 불일치 해소).
fn head_string(bytes: &[u8]) -> String {
    let end = bytes.len().min(HEAD_BYTES as usize);
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn truncate_chars(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

fn clean_meta_value(raw: &str) -> String {
    let v = raw.trim();
    let v = v
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(v);
    // 제목·설명은 한 줄로 접고 제어문자·서식 문자(Cf)를 제거한다
    // (화면·첨부 이름 위조와 양방향 표시 속임 방지).
    v.chars()
        .filter(|c| !is_format_char(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// frontmatter(--- ... ---)에서 name/title·description을 뽑는다.
/// YAML 전체가 아니라 Agent Skills가 쓰는 단순 `키: 값`과
/// 접힌 설명(`description: >` 뒤 들여쓴 줄)만 지원한다.
fn parse_frontmatter(text: &str) -> (Option<String>, Option<String>) {
    // UTF-8 BOM이 선행하면 첫 줄이 "---"로 인식되지 않으므로 떼어 낸다.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let mut title = None;
    let mut description = None;
    let mut folding_description = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            break;
        }
        if folding_description {
            if line.starts_with(char::is_whitespace) && !trimmed.is_empty() {
                let cur = description.get_or_insert_with(String::new);
                if !cur.is_empty() {
                    cur.push(' ');
                }
                cur.push_str(trimmed);
                continue;
            }
            folding_description = false;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match key.as_str() {
            "name" | "title" if title.is_none() && !value.is_empty() => {
                title = Some(clean_meta_value(value));
            }
            "description" if description.is_none() => {
                if value == ">" || value == ">-" || value == "|" || value == "|-" {
                    description = Some(String::new());
                    folding_description = true;
                } else if !value.is_empty() {
                    description = Some(clean_meta_value(value));
                }
            }
            _ => {}
        }
    }
    (
        title.filter(|t| !t.is_empty()),
        description
            .map(|d| clean_meta_value(&d))
            .filter(|d| !d.is_empty()),
    )
}

/// frontmatter가 없을 때: 첫 `# 제목`과 첫 본문 줄로 대체한다.
fn parse_heading_fallback(text: &str) -> (Option<String>, Option<String>) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut title = None;
    let mut description = None;
    let mut in_frontmatter = false;
    for (i, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if i == 0 && trimmed == "---" {
            in_frontmatter = true;
            continue;
        }
        if in_frontmatter {
            if trimmed == "---" || trimmed == "..." {
                in_frontmatter = false;
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if title.is_none() {
            if let Some(h) = trimmed.strip_prefix("# ") {
                title = Some(clean_meta_value(h));
                continue;
            }
        }
        if description.is_none() && !trimmed.starts_with('#') {
            description = Some(clean_meta_value(trimmed));
        }
        if title.is_some() && description.is_some() {
            break;
        }
    }
    (
        title.filter(|t| !t.is_empty()),
        description.filter(|d| !d.is_empty()),
    )
}

/// 파일 수정 시각을 unix ms로 바꾼다. 읽을 수 없거나 epoch 이전이면 0.
fn modified_unix_ms(meta: &Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn meta_from_head(
    id: String,
    head: &str,
    size_bytes: u64,
    modified_ms: u64,
    dir_name: &str,
    blocked_override: Option<String>,
    content_hash: String,
) -> SkillMeta {
    let (fm_title, fm_desc) = parse_frontmatter(head);
    let (h_title, h_desc) = if fm_title.is_none() || fm_desc.is_none() {
        parse_heading_fallback(head)
    } else {
        (None, None)
    };
    // 폴더명 폴백도 제목과 같은 정제를 거친다(서식 문자·제어문자 제거).
    let dir_fallback = clean_meta_value(dir_name);
    let dir_fallback = if dir_fallback.is_empty() {
        "스킬".to_string()
    } else {
        dir_fallback
    };
    let title = truncate_chars(
        &fm_title.or(h_title).unwrap_or(dir_fallback),
        MAX_TITLE_CHARS,
    );
    let description = truncate_chars(&fm_desc.or(h_desc).unwrap_or_default(), MAX_DESC_CHARS);
    let sensitive_found = sensitive::detect(&format!("{title}\n{description}"))
        .into_iter()
        .map(|f| SkillSensitiveFound {
            kind: f.kind.code().to_string(),
            label: f.label.to_string(),
            count: f.count,
        })
        .collect();
    let blocked_reason = blocked_override.or_else(|| {
        if size_bytes > MAX_SKILL_BYTES {
            Some(format!(
                "파일이 {}KB를 넘어 쓸 수 없습니다. (지금 {}KB)",
                MAX_SKILL_BYTES / 1024,
                size_bytes.div_ceil(1024)
            ))
        } else {
            None
        }
    });
    SkillMeta {
        id,
        title,
        description,
        size_bytes,
        modified_unix_ms: modified_ms,
        // 차단 항목은 해시를 남기지 않는다(선택 자체가 막혀 대조 불필요).
        content_hash: if blocked_reason.is_some() {
            String::new()
        } else {
            content_hash
        },
        sensitive_found,
        blocked_reason,
    }
}

/// 지정 폴더 아래 SKILL.md 목록(제목·설명만 반환). 상한 이하 파일은
/// 해시·UTF-8 판정을 위해 전량을 읽되 본문은 버린다(CW2).
pub fn list_skills(root: &str) -> ApiResult<SkillListResult> {
    let root_canon = canonical_root(root)?;
    let mut skills: Vec<SkillMeta> = Vec::new();
    let mut truncated = false;
    let mut skipped_links = 0usize;
    let mut skipped_unreadable = 0usize;
    let mut skipped_bad_paths = 0usize;
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    // (폴더, 깊이). 루트 깊이 0.
    let mut stack: Vec<(PathBuf, usize)> = vec![(root_canon.clone(), 0)];
    let mut dirs_seen = 0usize;
    let mut entries_scanned = 0usize;
    // 스킬 개수·전체 항목 상한에 닿으면 남은 폴더까지 더 보지 않는다.
    let mut scan_done = false;

    while let Some((dir, depth)) = stack.pop() {
        if scan_done {
            break;
        }
        if dirs_seen >= MAX_DIRS {
            truncated = true;
            break;
        }
        // 정션·순환 방어: canonical 폴더를 한 번만 연다.
        let dir_canon = match dir.canonicalize() {
            Ok(c) if c.starts_with(&root_canon) => c,
            Ok(_) => {
                skipped_links += 1; // 정션 등으로 루트 밖을 가리키는 폴더
                continue;
            }
            Err(_) => {
                skipped_unreadable += 1;
                continue;
            }
        };
        if !visited_dirs.insert(dir_canon.clone()) {
            // 이미 연 폴더를 다른 경로(정션 등)로 다시 만난 경우다.
            // 그 경로 아래 스킬은 canonical 경로로 이미 표시되지만,
            // 이 경로 자체는 제외됐으므로 링크 제외로 센다(DV2).
            // 루트와 같은 폴더를 다시 만난 경우도 같은 기준이다.
            if dir != dir_canon {
                skipped_links += 1;
            }
            continue;
        }
        dirs_seen += 1;
        let entries = match std::fs::read_dir(&dir_canon) {
            Ok(e) => e,
            Err(_) => {
                skipped_unreadable += 1; // 권한 없는 하위 폴더
                continue;
            }
        };
        // 항목을 전부 수집·정렬하지 않는다: 폴더당·전체 상한까지만 모으고,
        // 상한을 넘는 항목이 하나라도 있으면 truncated로 알린 뒤 멈춘다.
        // (읽기 오류 항목도 살펴본 것으로 세어 작업량을 유계로 둔다.)
        let mut paths: Vec<PathBuf> = Vec::new();
        let mut entries_in_dir = 0usize;
        for entry in entries {
            if entries_in_dir >= MAX_ENTRIES_PER_DIR || entries_scanned >= MAX_ENTRIES_SCANNED {
                truncated = true;
                if entries_scanned >= MAX_ENTRIES_SCANNED {
                    scan_done = true;
                }
                break;
            }
            entries_in_dir += 1;
            entries_scanned += 1;
            match entry {
                Ok(entry) => paths.push(entry.path()),
                Err(_) => skipped_unreadable += 1,
            }
        }
        paths.sort();
        for path in paths {
            // 심볼릭 링크는 파일·폴더 모두 따라가지 않는다(탈출 차단).
            let Ok(ft) = path.symlink_metadata().map(|m| m.file_type()) else {
                // 항목이 목록에는 있었는데 살펴보지 못했다. 폴더였으면
                // 그 아래 스킬을 놓친 것이므로 이름과 무관하게 센다(DV2).
                skipped_unreadable += 1;
                continue;
            };
            if ft.is_symlink() {
                // 스킬 파일 링크와 폴더 링크(그 아래 스킬이 있을 수 있음),
                // 대상이 사라진 깨진 링크(폴더였는지 알 수 없음)만 제외
                // 사유로 센다. 무관한 파일 링크는 소음이라 세지 않는다.
                let name_is_skill = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(is_skill_file_name);
                if name_is_skill || path.is_dir() || !path.exists() {
                    skipped_links += 1;
                }
                continue;
            }
            if ft.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                } else {
                    truncated = true;
                }
                continue;
            }
            if !ft.is_file() {
                // SKILL.md 이름인데 일반 파일이 아니면(장치·파이프 등)
                // 읽을 수 없어 제외한 것으로 센다(DV2).
                if path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(is_skill_file_name)
                {
                    skipped_unreadable += 1;
                }
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_skill_file_name(name) {
                continue; // scripts/ 등 다른 파일은 열지 않는다
            }
            if skills.len() >= MAX_SKILLS {
                truncated = true;
                scan_done = true;
                break;
            }
            // 정션 등으로 루트 밖을 가리키면 제외한다.
            let Ok(file_canon) = path.canonicalize() else {
                skipped_unreadable += 1;
                continue;
            };
            if !file_canon.starts_with(&root_canon) {
                skipped_links += 1;
                continue;
            }
            let Ok(rel) = file_canon.strip_prefix(&root_canon) else {
                skipped_bad_paths += 1;
                continue;
            };
            // 비UTF-8 구성요소는 id로 무손실 표현이 안 된다. lossy id를
            // 만들면 다른 파일을 읽을 수 있어 목록에서 제외한다.
            let Some(id_parts) = rel
                .components()
                .map(|c| c.as_os_str().to_str())
                .collect::<Option<Vec<_>>>()
            else {
                skipped_bad_paths += 1;
                continue;
            };
            let id = id_parts.join("/");
            // 하드 링크면 앞부분(제목·설명)도 읽지 않는다. 폴더 밖 파일의
            // 내용이 목록에 새지 않게 차단 사유만 표시한다.
            // 상한 이하 파일은 전량을 읽어 해시·UTF-8을 판정한다(CW2):
            // 비UTF-8 본문이 선택 가능해 전송 때에야 실패하던 맹점과,
            // 같은 크기·수정시각 편집을 못 잡던 변경 감지 맹점을 막는다.
            // 본문 내용은 해시만 남기고 버린다(점진 공개 유지).
            let (size_bytes, modified_ms, head, blocked_override, hash) =
                match File::open(&file_canon) {
                    Ok(file) => match file.metadata() {
                        Ok(meta) if hard_link_blocked(&file, &meta) => (
                            meta.len(),
                            modified_unix_ms(&meta),
                            String::new(),
                            Some(HARD_LINK_BLOCKED.to_string()),
                            String::new(),
                        ),
                        // 경로 검증 뒤 열기 사이에 교체됐으면 읽지
                        // 않는다(AS2: 연 핸들 동일성 재검증).
                        Ok(meta) if !opened_file_matches_path(&file, &file_canon) => (
                            meta.len(),
                            modified_unix_ms(&meta),
                            String::new(),
                            Some(
                                "스킬 파일이 확인 도중 바뀌어 쓸 수 없습니다. 목록을 다시 불러와 주세요."
                                    .to_string(),
                            ),
                            String::new(),
                        ),
                        Ok(meta) if meta.len() > MAX_SKILL_BYTES => {
                            // 크기 초과는 전량을 읽지 않고 앞부분 제목만 본다.
                            match read_head(&file) {
                                Ok(head) => {
                                    (meta.len(), modified_unix_ms(&meta), head, None, String::new())
                                }
                                Err(_) => (
                                    meta.len(),
                                    modified_unix_ms(&meta),
                                    String::new(),
                                    Some(
                                        "스킬 파일을 읽지 못해 쓸 수 없습니다. 권한을 확인하고 목록을 다시 불러와 주세요."
                                            .to_string(),
                                    ),
                                    String::new(),
                                ),
                            }
                        }
                        Ok(meta) => {
                            let mut bytes = Vec::new();
                            match file
                                .take(MAX_SKILL_BYTES + 1)
                                .read_to_end(&mut bytes)
                            {
                                Ok(_) if bytes.len() as u64 > MAX_SKILL_BYTES => (
                                    bytes.len() as u64,
                                    modified_unix_ms(&meta),
                                    head_string(&bytes),
                                    None, // 크기 초과 사유는 meta_from_head가 붙인다
                                    String::new(),
                                ),
                                Ok(_) if std::str::from_utf8(&bytes).is_err() => (
                                    bytes.len() as u64,
                                    modified_unix_ms(&meta),
                                    String::new(),
                                    Some(
                                        "스킬 파일이 UTF-8 텍스트가 아니라 쓸 수 없습니다. UTF-8로 저장해 주세요."
                                            .to_string(),
                                    ),
                                    String::new(),
                                ),
                                Ok(_) => (
                                    bytes.len() as u64,
                                    modified_unix_ms(&meta),
                                    head_string(&bytes),
                                    None,
                                    content_hash(&bytes),
                                ),
                                Err(_) => (
                                    meta.len(),
                                    modified_unix_ms(&meta),
                                    String::new(),
                                    Some(
                                        "스킬 파일을 읽지 못해 쓸 수 없습니다. 권한을 확인하고 목록을 다시 불러와 주세요."
                                            .to_string(),
                                    ),
                                    String::new(),
                                ),
                            }
                        }
                        Err(_) => (
                            0,
                            0,
                            String::new(),
                            Some(
                                "스킬 파일 정보를 확인하지 못해 쓸 수 없습니다. 목록을 다시 불러와 주세요."
                                    .to_string(),
                            ),
                            String::new(),
                        ),
                    },
                    Err(_) => (
                        std::fs::metadata(&file_canon).map(|m| m.len()).unwrap_or(0),
                        std::fs::metadata(&file_canon)
                            .map(|m| modified_unix_ms(&m))
                            .unwrap_or(0),
                        String::new(),
                        Some(
                            "스킬 파일을 열 수 없어 쓸 수 없습니다. 권한을 확인해 주세요."
                                .to_string(),
                        ),
                        String::new(),
                    ),
                };
            let dir_name = rel
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("스킬");
            skills.push(meta_from_head(
                id,
                &head,
                size_bytes,
                modified_ms,
                dir_name,
                blocked_override,
                hash,
            ));
        }
    }
    skills.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(SkillListResult {
        root: display_path(&root_canon),
        skills,
        truncated,
        skipped_links,
        skipped_unreadable,
        skipped_bad_paths,
    })
}

/// id(상대 경로)를 검증하고 루트 안 canonical 파일 경로로 바꾼다.
/// id는 목록이 낸 정규 표기 그대로여야 한다(ES2): 앞뒤 공백을
/// trim으로 몰래 정규화하거나, `//`·`./`·끝 공백/점처럼 다른
/// 표기가 같은 파일로 접히는 id는 거부한다. 반환 id는 canonical
/// 상대 경로 표기다.
fn resolve_skill_path(root_canon: &Path, id: &str) -> ApiResult<(PathBuf, String)> {
    if id != id.trim() {
        return Err(invalid(
            "스킬 식별자가 올바르지 않습니다. 목록을 다시 불러와 주세요.",
        ));
    }
    if id.is_empty()
        || id.chars().count() > MAX_SKILL_ID_CHARS
        || id.contains('\\')
        || id.chars().any(|c| c.is_control() || is_format_char(c))
    {
        return Err(invalid(
            "스킬 식별자가 올바르지 않습니다. 목록을 다시 불러와 주세요.",
        ));
    }
    let rel = Path::new(id);
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            // ..·절대경로·드라이브 접두사는 전부 탈출 시도로 본다.
            _ => {
                return Err(skill_err(
                    "SKILL_PATH_BLOCKED",
                    "스킬 폴더 밖의 파일은 읽을 수 없습니다.",
                ));
            }
        }
    }
    // 목록 탐색 깊이(MAX_DEPTH)와 같은 상한을 읽기에도 적용한다:
    // 목록에 나올 수 없는 깊이의 파일은 직접 지정으로도 읽지 않는다.
    if parts.len() > MAX_DEPTH + 1 {
        return Err(skill_err(
            "SKILL_PATH_BLOCKED",
            "스킬 폴더에서 너무 깊은 위치의 파일은 읽을 수 없습니다. 목록에서 골라 주세요.",
        ));
    }
    let Some(last) = parts.last().and_then(|p| p.to_str()) else {
        return Err(invalid(
            "스킬 식별자가 올바르지 않습니다. 목록을 다시 불러와 주세요.",
        ));
    };
    if !is_skill_file_name(last) {
        return Err(skill_err(
            "SKILL_PATH_BLOCKED",
            "SKILL.md 파일만 읽을 수 있습니다. 스크립트 등 다른 파일은 실행·읽기 모두 하지 않습니다.",
        ));
    }
    let joined = parts
        .iter()
        .fold(root_canon.to_path_buf(), |acc, p| acc.join(p));
    // 중간 폴더가 심볼릭 링크·정션이면 canonical 결과가 루트 밖으로 나가거나
    // 링크를 거친 경로가 된다. 링크 자체를 거치는 경우도 거부한다.
    let mut probe = root_canon.to_path_buf();
    for part in &parts {
        probe.push(part);
        if let Ok(meta) = probe.symlink_metadata() {
            if meta.file_type().is_symlink() {
                return Err(skill_err(
                    "SKILL_PATH_BLOCKED",
                    "링크를 거친 스킬 파일은 읽을 수 없습니다.",
                ));
            }
        }
    }
    let canon = joined.canonicalize().map_err(|_| {
        skill_err(
            "SKILL_NOT_FOUND",
            "선택한 스킬 파일을 찾지 못했습니다. 목록을 다시 불러와 주세요.",
        )
    })?;
    if !canon.starts_with(root_canon) || !canon.is_file() {
        return Err(skill_err(
            "SKILL_PATH_BLOCKED",
            "스킬 폴더 밖의 파일은 읽을 수 없습니다.",
        ));
    }
    // 실제 상대 경로에 비UTF-8 구성요소가 있으면 id와 무손실로 대조할 수
    // 없어, 목록에 없던 파일이 읽히는 일을 막는다.
    let Ok(rel_canon) = canon.strip_prefix(root_canon) else {
        return Err(skill_err(
            "SKILL_PATH_BLOCKED",
            "스킬 폴더 밖의 파일은 읽을 수 없습니다.",
        ));
    };
    let mut canonical_parts: Vec<&str> = Vec::new();
    for component in rel_canon.components() {
        let Some(part) = component.as_os_str().to_str() else {
            return Err(skill_err(
                "SKILL_PATH_BLOCKED",
                "경로에 읽을 수 없는 문자가 있는 스킬 파일은 읽을 수 없습니다.",
            ));
        };
        canonical_parts.push(part);
    }
    let canonical_id = canonical_parts.join("/");
    // 입력 표기와 canonical 표기가 다르면(중복 구분자·./·끝 공백/점
    // 접힘 등) 목록에 나온 id가 아니므로 거부한다(ES2).
    if canonical_id != id {
        return Err(invalid(
            "스킬 식별자가 목록 표기와 다릅니다. 목록을 다시 불러와 주세요.",
        ));
    }
    Ok((canon, canonical_id))
}

/// 선택한 스킬 본문을 읽는다(텍스트만, 실행 없음).
/// 본문 민감정보 종류를 함께 돌려주며, 전송 확인은 기존 민감정보 경로가 맡는다.
pub fn read_skill(root: &str, id: &str) -> ApiResult<SkillBody> {
    let root_canon = canonical_root(root)?;
    let (path, canonical_id) = resolve_skill_path(&root_canon, id)?;
    // metadata로 크기를 먼저 재고 전량을 읽으면, 그 사이 파일이 교체·확장될 때
    // 거대 파일을 메모리에 다 올린 뒤에야 거부하게 된다. 상한+1바이트까지만
    // 읽어 초과 여부만 판정하고, size_bytes는 실제 읽은 크기를 쓴다.
    let mut file = File::open(&path).map_err(|e| {
        skill_err(
            "SKILL_READ_FAILED",
            format!("스킬 파일을 열지 못했습니다: {e}"),
        )
    })?;
    // 하드 링크는 canonical 경로가 루트 안이어도 폴더 밖 파일과 같은
    // 내용일 수 있다. 연 핸들 기준으로 판정해 본문을 읽지 않고 거부한다.
    let (meta_len, modified_ms) = match file.metadata() {
        Ok(meta) if hard_link_blocked(&file, &meta) => {
            return Err(skill_err("SKILL_PATH_BLOCKED", HARD_LINK_BLOCKED));
        }
        Ok(meta) => (meta.len(), modified_unix_ms(&meta)),
        Err(e) => {
            return Err(skill_err(
                "SKILL_READ_FAILED",
                format!("스킬 파일 정보를 확인하지 못했습니다: {e}"),
            ));
        }
    };
    // TOCTOU 재검증(AS2): 경로 검증(resolve)과 열기 사이에 중간
    // 폴더·파일이 링크로 교체되면 연 핸들이 루트 밖 파일을 가리킬
    // 수 있다. 경로를 다시 해결하고, 연 핸들의 동일성 키가 지금
    // 그 경로의 파일과 같은지 대조한 뒤에만 본문을 읽는다. 재검증
    // 뒤 교체돼도 연 핸들은 검증된 파일 자체를 가리키므로 안전하다.
    let (reverified, reverified_id) = resolve_skill_path(&root_canon, id)?;
    if reverified != path
        || reverified_id != canonical_id
        || !opened_file_matches_path(&file, &reverified)
    {
        return Err(skill_err(
            "SKILL_PATH_BLOCKED",
            "스킬 파일이 확인 도중 바뀌어 읽을 수 없습니다. 목록을 다시 불러와 주세요.",
        ));
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_SKILL_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| {
            skill_err(
                "SKILL_READ_FAILED",
                format!("스킬 파일을 읽지 못했습니다: {e}"),
            )
        })?;
    let size_bytes = bytes.len() as u64;
    if size_bytes > MAX_SKILL_BYTES {
        // 목록 차단 사유와 같은 기준(실제 크기, KB 올림)으로 적는다.
        // 읽은 양은 상한+1에서 멈추므로 메타데이터 크기와 큰 쪽을 쓴다(DV2).
        return Err(skill_err(
            "SKILL_TOO_LARGE",
            format!(
                "스킬 파일이 {}KB를 넘어 붙일 수 없습니다. (지금 {}KB)",
                MAX_SKILL_BYTES / 1024,
                size_bytes.max(meta_len).div_ceil(1024)
            ),
        ));
    }
    let body = String::from_utf8(bytes).map_err(|_| {
        skill_err(
            "SKILL_INVALID_ENCODING",
            "스킬 파일이 UTF-8 텍스트가 아니라 읽을 수 없습니다.",
        )
    })?;
    let dir_name = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("스킬");
    // 제목·설명은 목록과 같은 앞 HEAD_BYTES바이트 범위에서 뽑는다(CW2).
    // 글자 수 기준이면 한국어 본문에서 목록보다 넓게 읽어 제목이
    // 달라져 변경으로 오인했다.
    let head = head_string(body.as_bytes());
    let hash = content_hash(body.as_bytes());
    let meta = meta_from_head(
        canonical_id,
        &head,
        size_bytes,
        modified_ms,
        dir_name,
        None,
        hash.clone(),
    );
    let sensitive_found = sensitive::detect(&body)
        .into_iter()
        .map(|f| SkillSensitiveFound {
            kind: f.kind.code().to_string(),
            label: f.label.to_string(),
            count: f.count,
        })
        .collect();
    Ok(SkillBody {
        id: meta.id,
        title: meta.title,
        description: meta.description,
        body,
        size_bytes,
        content_hash: hash,
        modified_unix_ms: modified_ms,
        sensitive_found,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = SEQ.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!(
                "pickzero-skills-test-{}-{tag}-{n}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
        fn write(&self, rel: &str, content: &str) -> PathBuf {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
            path
        }
        fn root(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn list_reads_frontmatter_metadata_only() {
        let tmp = TempDir::new("fm");
        tmp.write(
            "blog/SKILL.md",
            "---\nname: 블로그 글쓰기\ndescription: \"제목과 도입부를 다듬습니다.\"\n---\n본문 비밀표식 BODY_MARKER\n",
        );
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 1);
        let skill = &result.skills[0];
        assert_eq!(skill.id, "blog/SKILL.md");
        assert_eq!(skill.title, "블로그 글쓰기");
        assert_eq!(skill.description, "제목과 도입부를 다듬습니다.");
        assert!(skill.blocked_reason.is_none());
        // 점진 공개: 목록 직렬화에 본문이 섞이면 안 된다.
        let json = serde_json::to_string(&result).unwrap();
        assert!(
            !json.contains("BODY_MARKER"),
            "목록에 본문이 노출됨: {json}"
        );
    }

    #[test]
    fn list_and_read_report_same_modified_time_and_size_for_change_detection() {
        // 선택 뒤 파일 변경 감지(AP2+CE2): 목록과 읽기가 같은 파일에 대해
        // 같은 수정 시각·크기를 돌려줘야 화면 대조가 성립한다.
        let tmp = TempDir::new("mtime");
        tmp.write("blog/SKILL.md", "# 블로그\n설명입니다.\n본문\n");
        let listed = list_skills(&tmp.root()).unwrap();
        assert_eq!(listed.skills.len(), 1);
        let meta = &listed.skills[0];
        assert!(
            meta.modified_unix_ms > 0,
            "수정 시각이 0이면 변경 감지가 안 됨"
        );
        let body = read_skill(&tmp.root(), &meta.id).unwrap();
        assert_eq!(body.modified_unix_ms, meta.modified_unix_ms);
        assert_eq!(body.size_bytes, meta.size_bytes);
        // 크기가 바뀌는 수정은 크기 대조로 잡힌다.
        tmp.write(
            "blog/SKILL.md",
            "# 블로그\n설명입니다.\n본문이 길어졌습니다.\n",
        );
        let relisted = list_skills(&tmp.root()).unwrap();
        assert_ne!(relisted.skills[0].size_bytes, meta.size_bytes);
        let reread = read_skill(&tmp.root(), &meta.id).unwrap();
        assert_eq!(reread.size_bytes, relisted.skills[0].size_bytes);
        assert_eq!(reread.modified_unix_ms, relisted.skills[0].modified_unix_ms);
    }

    #[test]
    fn list_folded_description_and_heading_fallback() {
        let tmp = TempDir::new("fold");
        tmp.write(
            "a/SKILL.md",
            "---\nname: 접힌 설명\ndescription: >\n  첫 줄 설명\n  둘째 줄 설명\n---\n본문\n",
        );
        tmp.write(
            "b/SKILL.md",
            "# 제목 폴백\n첫 본문 줄이 설명입니다.\n둘째 줄\n",
        );
        tmp.write("c/SKILL.md", "제목도 설명도 없는 파일\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 3);
        assert_eq!(result.skills[0].description, "첫 줄 설명 둘째 줄 설명");
        assert_eq!(result.skills[1].title, "제목 폴백");
        assert_eq!(result.skills[1].description, "첫 본문 줄이 설명입니다.");
        assert_eq!(result.skills[2].title, "c"); // 폴더명 폴백
    }

    #[test]
    fn bom_prefixed_skill_title_and_description_parse() {
        let tmp = TempDir::new("bom");
        tmp.write(
            "bom/SKILL.md",
            "\u{feff}---\nname: BOM 스킬\ndescription: BOM이 있어도 읽힙니다.\n---\n본문\n",
        );
        tmp.write(
            "bom-heading/SKILL.md",
            "\u{feff}# BOM 제목\nBOM 설명 줄입니다.\n",
        );
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 2);
        assert_eq!(result.skills[0].title, "BOM 제목");
        assert_eq!(result.skills[0].description, "BOM 설명 줄입니다.");
        assert_eq!(result.skills[1].title, "BOM 스킬");
        assert_eq!(result.skills[1].description, "BOM이 있어도 읽힙니다.");
        let body = read_skill(&tmp.root(), "bom/SKILL.md").unwrap();
        assert_eq!(body.title, "BOM 스킬");
        assert_eq!(body.description, "BOM이 있어도 읽힙니다.");
    }

    #[test]
    fn list_ignores_non_skill_files_and_scripts() {
        let tmp = TempDir::new("ignore");
        tmp.write("x/SKILL.md", "---\nname: 스킬\n---\n본문\n");
        tmp.write("x/scripts/run.py", "print('실행 금지')\n");
        tmp.write("x/README.md", "# 다른 문서\n");
        tmp.write("x/skill.txt", "텍스트\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 1);
        assert_eq!(result.skills[0].id, "x/SKILL.md");
    }

    #[test]
    fn read_returns_body_and_sensitive_kinds_only() {
        let tmp = TempDir::new("read");
        tmp.write(
            "s/SKILL.md",
            "---\nname: 연락 스킬\ndescription: 설명\n---\n담당자 메일은 a@example.com 입니다.\n",
        );
        let body = read_skill(&tmp.root(), "s/SKILL.md").unwrap();
        assert!(body.body.contains("a@example.com"));
        assert_eq!(body.title, "연락 스킬");
        assert_eq!(body.sensitive_found.len(), 1);
        assert_eq!(body.sensitive_found[0].kind, "email");
        // 감지 결과에 원문 조각이 없어야 한다.
        let json = serde_json::to_string(&body.sensitive_found).unwrap();
        assert!(!json.contains("a@example.com"));
    }

    #[test]
    fn list_reports_sensitive_kind_and_count_from_title_and_description() {
        // CY2 결함5: 목록은 종류와 함께 건수까지 표시할 수 있어야 한다.
        let tmp = TempDir::new("list-sensitive-count");
        tmp.write(
            "s/SKILL.md",
            "---\nname: 연락 스킬 a@example.com\ndescription: 담당 b@example.com, c@example.com\n---\n본문\n",
        );
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 1);
        let found = &result.skills[0].sensitive_found;
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, "email");
        assert_eq!(found[0].label, "이메일 주소");
        assert_eq!(found[0].count, 3);
        // 감지 결과에 원문 조각이 없어야 한다.
        let json = serde_json::to_string(found).unwrap();
        assert!(!json.contains("example.com"), "{json}");
    }

    #[test]
    fn read_rejects_path_escape_and_non_skill() {
        let tmp = TempDir::new("escape");
        tmp.write("inside/SKILL.md", "본문\n");
        tmp.write("secret.txt", "비밀\n");
        for bad in [
            "../secret.txt",
            "inside/../../secret.txt",
            "/etc/passwd",
            "inside\\SKILL.md",
            "secret.txt",
            "inside/run.py",
            "",
        ] {
            let err = read_skill(&tmp.root(), bad).unwrap_err();
            assert!(
                err.starts_with("SKILL_PATH_BLOCKED:") || err.starts_with("INVALID_INPUT:"),
                "id={bad:?} err={err}"
            );
        }
        // 없는 파일은 NOT_FOUND
        let err = read_skill(&tmp.root(), "nope/SKILL.md").unwrap_err();
        assert!(err.starts_with("SKILL_NOT_FOUND:"), "{err}");
        // ES2: 앞뒤 공백·비정규 표기는 trim/접힘으로 정규화하지 않고
        // 거부한다. 정규 id 응답은 canonical 표기 그대로다.
        for bad in [
            " inside/SKILL.md",
            "inside/SKILL.md ",
            "inside//SKILL.md",
            "inside/./SKILL.md",
            "./inside/SKILL.md",
        ] {
            let err = read_skill(&tmp.root(), bad).unwrap_err();
            assert!(
                err.starts_with("INVALID_INPUT:") || err.starts_with("SKILL_PATH_BLOCKED:"),
                "id={bad:?} err={err}"
            );
        }
        let body = read_skill(&tmp.root(), "inside/SKILL.md").unwrap();
        assert_eq!(body.id, "inside/SKILL.md");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_skipped_and_blocked() {
        let tmp = TempDir::new("link");
        let outside = TempDir::new("outside");
        outside.write("evil/SKILL.md", "---\nname: 외부 스킬\n---\n본문\n");
        std::os::unix::fs::symlink(outside.0.join("evil"), tmp.0.join("linked")).unwrap();
        tmp.write("ok/SKILL.md", "---\nname: 정상\n---\n본문\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 1);
        assert_eq!(result.skills[0].id, "ok/SKILL.md");
        let err = read_skill(&tmp.root(), "linked/SKILL.md").unwrap_err();
        assert!(err.starts_with("SKILL_PATH_BLOCKED:"), "{err}");
    }

    #[test]
    fn oversize_skill_blocked_in_list_and_read() {
        let tmp = TempDir::new("big");
        let big = "가".repeat((MAX_SKILL_BYTES as usize) + 10);
        tmp.write("big/SKILL.md", &format!("---\nname: 큰 스킬\n---\n{big}"));
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 1);
        assert!(result.skills[0].blocked_reason.is_some());
        let err = read_skill(&tmp.root(), "big/SKILL.md").unwrap_err();
        assert!(err.starts_with("SKILL_TOO_LARGE:"), "{err}");
    }

    #[test]
    fn unc_and_device_roots_rejected() {
        for bad in [
            r"\\server\share\skills",
            "//server/share/skills",
            r"\\.\C:\skills",
            r"\\?\C:\skills",
            r"\??\C:\skills",
            "C:relative\\skills",
        ] {
            let err = list_skills(bad).unwrap_err();
            assert!(err.starts_with("INVALID_INPUT:"), "{bad} -> {err}");
            let err = read_skill(bad, "a/SKILL.md").unwrap_err();
            assert!(err.starts_with("INVALID_INPUT:"), "{bad} -> {err}");
        }
    }

    #[test]
    fn read_depth_cap_matches_list_depth() {
        let tmp = TempDir::new("read-depth");
        let mut rel = String::new();
        for i in 0..(MAX_DEPTH + 1) {
            rel.push_str(&format!("d{i}/"));
        }
        tmp.write(&format!("{rel}SKILL.md"), "본문\n");
        // 목록 깊이 밖(구성요소 MAX_DEPTH+2개)은 직접 지정해도 거부.
        let err = read_skill(&tmp.root(), &format!("{rel}SKILL.md")).unwrap_err();
        assert!(err.starts_with("SKILL_PATH_BLOCKED:"), "{err}");
        // 경계 안(구성요소 MAX_DEPTH+1개)은 읽힌다.
        let mut ok_rel = String::new();
        for i in 0..MAX_DEPTH {
            ok_rel.push_str(&format!("d{i}/"));
        }
        tmp.write(&format!("{ok_rel}SKILL.md"), "본문\n");
        assert!(read_skill(&tmp.root(), &format!("{ok_rel}SKILL.md")).is_ok());
    }

    #[test]
    fn quoted_root_path_is_unwrapped() {
        // 탐색기 "경로로 복사" 따옴표 감싸기를 벗겨 같은 폴더로 연다.
        let tmp = TempDir::new("quoted-root");
        tmp.write("a/SKILL.md", "본문\n");
        for wrapped in [
            format!("\"{}\"", tmp.root()),
            format!("'{}'", tmp.root()),
            format!("  \"{} \"  ", tmp.root()),
        ] {
            let result = list_skills(&wrapped).unwrap();
            assert_eq!(result.skills.len(), 1, "{wrapped}");
        }
        // 따옴표로 감싼 UNC도 벗긴 뒤 거부 검사를 거친다.
        let err = list_skills(r#""\\server\share\skills""#).unwrap_err();
        assert!(err.starts_with("INVALID_INPUT:"), "{err}");
    }

    #[test]
    fn root_validation_errors() {
        assert!(list_skills("").unwrap_err().starts_with("INVALID_INPUT:"));
        assert!(list_skills("/definitely/not/here/pickzero")
            .unwrap_err()
            .starts_with("SKILL_ROOT_NOT_FOUND:"));
        let tmp = TempDir::new("file-root");
        let file = tmp.write("plain.txt", "x");
        assert!(list_skills(&file.to_string_lossy())
            .unwrap_err()
            .starts_with("INVALID_INPUT:"));
    }

    #[test]
    fn invalid_utf8_body_rejected() {
        let tmp = TempDir::new("utf8");
        let path = tmp.0.join("s/SKILL.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, [0xff, 0xfe, 0x41]).unwrap();
        let err = read_skill(&tmp.root(), "s/SKILL.md").unwrap_err();
        assert!(err.starts_with("SKILL_INVALID_ENCODING:"), "{err}");
    }

    #[test]
    fn deep_nesting_beyond_depth_is_truncated() {
        let tmp = TempDir::new("depth");
        let mut rel = String::new();
        for i in 0..(MAX_DEPTH + 2) {
            rel.push_str(&format!("d{i}/"));
        }
        tmp.write(
            &format!("{rel}SKILL.md"),
            "---\nname: 깊은 스킬\n---\n본문\n",
        );
        tmp.write("shallow/SKILL.md", "---\nname: 얕은 스킬\n---\n본문\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert!(result.truncated);
        assert!(result.skills.iter().any(|s| s.id == "shallow/SKILL.md"));
        assert!(!result.skills.iter().any(|s| s.title == "깊은 스킬"));
    }

    #[test]
    fn read_exactly_at_size_limit_passes_and_one_byte_over_is_rejected() {
        let tmp = TempDir::new("boundary");
        // 정확히 상한(64KiB): 통과하고 size_bytes는 실제 읽은 크기와 같다.
        let exact = "a".repeat(MAX_SKILL_BYTES as usize);
        tmp.write("exact/SKILL.md", &exact);
        let body = read_skill(&tmp.root(), "exact/SKILL.md").unwrap();
        assert_eq!(body.size_bytes, MAX_SKILL_BYTES);
        assert_eq!(body.body.len() as u64, MAX_SKILL_BYTES);
        let listed = list_skills(&tmp.root()).unwrap();
        assert_eq!(listed.skills.len(), 1);
        assert!(listed.skills[0].blocked_reason.is_none());

        // 상한+1바이트: 제한 읽기로 초과를 판정해 거부한다.
        let over = "a".repeat(MAX_SKILL_BYTES as usize + 1);
        tmp.write("over/SKILL.md", &over);
        let err = read_skill(&tmp.root(), "over/SKILL.md").unwrap_err();
        assert!(err.starts_with("SKILL_TOO_LARGE:"), "{err}");
        let listed = list_skills(&tmp.root()).unwrap();
        let over_meta = listed
            .skills
            .iter()
            .find(|s| s.id == "over/SKILL.md")
            .unwrap();
        assert!(over_meta.blocked_reason.is_some());
    }

    #[test]
    fn folder_over_entry_limit_is_truncated() {
        let tmp = TempDir::new("many-entries");
        // 폴더당 항목 상한을 1개 넘긴 폴더: 전부 수집하지 않고 truncated.
        for i in 0..=MAX_ENTRIES_PER_DIR {
            std::fs::write(tmp.0.join(format!("f{i:05}.txt")), "x").unwrap();
        }
        let result = list_skills(&tmp.root()).unwrap();
        assert!(result.truncated);
        assert!(result.skills.is_empty());
    }

    #[test]
    fn folder_at_entry_limit_is_not_truncated() {
        let tmp = TempDir::new("entries-at-limit");
        for i in 0..MAX_ENTRIES_PER_DIR {
            std::fs::write(tmp.0.join(format!("f{i:05}.txt")), "x").unwrap();
        }
        let result = list_skills(&tmp.root()).unwrap();
        assert!(!result.truncated);
        assert!(result.skills.is_empty());
    }

    #[test]
    fn hard_linked_skill_blocked_in_list_and_read() {
        let tmp = TempDir::new("hardlink");
        let outside = TempDir::new("hardlink-outside");
        let outside_file = outside.write(
            "evil/SKILL.md",
            "---\nname: 외부제목표식\ndescription: 외부설명표식\n---\n외부 본문\n",
        );
        std::fs::create_dir_all(tmp.0.join("linked")).unwrap();
        std::fs::hard_link(&outside_file, tmp.0.join("linked/SKILL.md")).unwrap();
        tmp.write("ok/SKILL.md", "---\nname: 정상\n---\n본문\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 2);
        let linked = result
            .skills
            .iter()
            .find(|s| s.id == "linked/SKILL.md")
            .unwrap();
        assert!(
            linked
                .blocked_reason
                .as_deref()
                .is_some_and(|r| r.contains("하드 링크")),
            "{linked:?}"
        );
        // 폴더 밖 파일의 제목·설명이 목록에 새면 안 된다.
        assert_eq!(linked.title, "linked");
        assert!(linked.description.is_empty());
        let json = serde_json::to_string(&result).unwrap();
        assert!(!json.contains("외부제목표식"), "{json}");
        assert!(!json.contains("외부설명표식"), "{json}");
        let ok = result
            .skills
            .iter()
            .find(|s| s.id == "ok/SKILL.md")
            .unwrap();
        assert!(ok.blocked_reason.is_none());
        let err = read_skill(&tmp.root(), "linked/SKILL.md").unwrap_err();
        assert!(err.starts_with("SKILL_PATH_BLOCKED:"), "{err}");
        assert!(err.contains("하드 링크"), "{err}");
    }

    #[test]
    fn title_cleaning_removes_format_chars_and_cleans_dir_fallback() {
        let tmp = TempDir::new("cf-title");
        tmp.write(
            "a/SKILL.md",
            "---\nname: 제\u{202e}목\u{200b} \u{2066}테스트\u{2069}\ndescription: 설\u{feff}명\u{200d}입니다\n---\n본문\n",
        );
        // 제목이 없으면 폴더명 폴백에도 같은 정제가 적용된다.
        tmp.write("폴\u{202e}더\u{200d}명/SKILL.md", "본문만 있습니다.\n");
        // 정제 후 비는 폴더명은 기본값으로 떨어진다.
        tmp.write("\u{200b}\u{202e}/SKILL.md", "본문만 있습니다.\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 3);
        let a = result.skills.iter().find(|s| s.id == "a/SKILL.md").unwrap();
        assert_eq!(a.title, "제목 테스트");
        assert_eq!(a.description, "설명입니다");
        assert!(result.skills.iter().any(|s| s.title == "폴더명"));
        assert!(result.skills.iter().any(|s| s.title == "스킬"));
        for s in &result.skills {
            assert!(!s.title.chars().any(is_format_char), "{s:?}");
            assert!(!s.description.chars().any(is_format_char), "{s:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_path_component_excluded_from_list() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = TempDir::new("nonutf8");
        let bad_dir = tmp.0.join(std::ffi::OsStr::from_bytes(b"bad-\xff"));
        std::fs::create_dir_all(&bad_dir).unwrap();
        std::fs::write(
            bad_dir.join("SKILL.md"),
            "---\nname: 비UTF8 스킬\n---\n본문\n",
        )
        .unwrap();
        tmp.write("ok/SKILL.md", "---\nname: 정상\n---\n본문\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 1);
        assert_eq!(result.skills[0].id, "ok/SKILL.md");
        // lossy id(대체 문자)로도 그 파일을 읽을 수 없어야 한다.
        let err = read_skill(&tmp.root(), "bad-\u{fffd}/SKILL.md").unwrap_err();
        assert!(
            err.starts_with("SKILL_NOT_FOUND:") || err.starts_with("SKILL_PATH_BLOCKED:"),
            "{err}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn list_root_is_canonical_when_root_is_symlink() {
        let tmp = TempDir::new("canon-root");
        tmp.write("s/SKILL.md", "---\nname: 스킬\n---\n본문\n");
        let link_parent = TempDir::new("canon-root-link");
        let link = link_parent.0.join("link-root");
        std::os::unix::fs::symlink(&tmp.0, &link).unwrap();
        let result = list_skills(&link.to_string_lossy()).unwrap();
        // 화면이 이 canonical root를 저장해 읽기에 써야, 링크가 다른
        // 폴더로 재지정돼도 엉뚱한 본문이 전송되지 않는다.
        assert_eq!(result.root, display_path(&tmp.0.canonicalize().unwrap()));
        assert_ne!(result.root, link.to_string_lossy().into_owned());
        let body = read_skill(&result.root, "s/SKILL.md").unwrap();
        assert_eq!(body.title, "스킬");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_canonical_root_rejected() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = TempDir::new("nonutf8-root");
        let bad_dir = tmp.0.join(std::ffi::OsStr::from_bytes(b"root-\xff"));
        std::fs::create_dir_all(bad_dir.join("s")).unwrap();
        std::fs::write(bad_dir.join("s/SKILL.md"), "본문\n").unwrap();
        let link = tmp.0.join("link-root");
        std::os::unix::fs::symlink(&bad_dir, &link).unwrap();
        // lossy root를 돌려주면 화면이 그 경로로 다른 폴더를 읽을 수 있다.
        let err = list_skills(&link.to_string_lossy()).unwrap_err();
        assert!(err.starts_with("INVALID_INPUT:"), "{err}");
        let err = read_skill(&link.to_string_lossy(), "s/SKILL.md").unwrap_err();
        assert!(err.starts_with("INVALID_INPUT:"), "{err}");
    }

    #[test]
    fn opened_file_identity_mismatch_is_rejected() {
        // AS2 TOCTOU 재검증: 검증 뒤 교체돼 연 핸들이 다른 파일을
        // 가리키면 동일성 대조에서 거부되고, 같은 파일이면 통과한다.
        let tmp = TempDir::new("toctou-identity");
        tmp.write("s/SKILL.md", "---\nname: 안쪽\n---\n본문\n");
        let inside = tmp.0.join("s/SKILL.md");
        let outside = TempDir::new("toctou-outside");
        outside.write("SKILL.md", "---\nname: 바깥\n---\n비밀\n");
        let outside_file = File::open(outside.0.join("SKILL.md")).unwrap();
        assert!(
            !opened_file_matches_path(&outside_file, &inside),
            "다른 파일 핸들은 거부"
        );
        let inside_file = File::open(&inside).unwrap();
        assert!(opened_file_matches_path(&inside_file, &inside));
        // 정상 읽기는 재검증을 거쳐 그대로 동작한다.
        let body = read_skill(&tmp.0.to_string_lossy(), "s/SKILL.md").unwrap();
        assert_eq!(body.title, "안쪽");
    }

    #[test]
    fn content_hash_catches_same_size_edit_and_matches_between_list_and_read() {
        // CW2 결함2: 같은 크기 편집은 크기·제목 대조로 못 잡으므로
        // 목록·읽기 해시가 같아야 하고, 같은 크기 수정이면 달라져야 한다.
        let tmp = TempDir::new("hash");
        tmp.write("a/SKILL.md", "---\nname: 해시 스킬\n---\n본문 AAAA\n");
        let listed = list_skills(&tmp.root()).unwrap();
        let meta = &listed.skills[0];
        assert_eq!(meta.content_hash.len(), 64, "{meta:?}");
        assert!(meta.blocked_reason.is_none());
        let body = read_skill(&tmp.root(), &meta.id).unwrap();
        assert_eq!(body.content_hash, meta.content_hash);
        // 같은 바이트 수로 본문만 바꾼다(크기·제목 동일).
        tmp.write("a/SKILL.md", "---\nname: 해시 스킬\n---\n본문 BBBB\n");
        let reread = read_skill(&tmp.root(), &meta.id).unwrap();
        assert_eq!(reread.size_bytes, meta.size_bytes);
        assert_eq!(reread.title, meta.title);
        assert_ne!(reread.content_hash, meta.content_hash);
        let relisted = list_skills(&tmp.root()).unwrap();
        assert_eq!(relisted.skills[0].content_hash, reread.content_hash);
    }

    #[test]
    fn list_and_read_title_come_from_same_head_byte_range() {
        // CW2 결함2: 제목이 앞 8KiB 바이트 밖에 있으면 목록·읽기 모두
        // 같은 폴백 제목이어야 한다. 읽기가 글자 수로 더 넓게 읽으면
        // 한국어 본문에서 제목이 달라져 변경으로 오인했다.
        let tmp = TempDir::new("head-scope");
        let filler = "가".repeat(4000); // 12,000바이트 > HEAD_BYTES
        tmp.write(
            "late/SKILL.md",
            &format!("{filler}\n# 늦은 제목\n설명 줄\n"),
        );
        let listed = list_skills(&tmp.root()).unwrap();
        let meta = &listed.skills[0];
        let body = read_skill(&tmp.root(), &meta.id).unwrap();
        assert_eq!(body.title, meta.title, "목록 {meta:?} 읽기 {body:?}");
        assert_eq!(body.description, meta.description);
        assert_ne!(meta.title, "늦은 제목");
        assert_eq!(body.content_hash, meta.content_hash);
    }

    #[test]
    fn non_utf8_skill_blocked_in_list_with_reason() {
        // CW2 결함4: 비UTF-8 본문은 목록 단계에서 차단 사유가 붙어
        // 선택할 수 없어야 한다(전송 때에야 실패하면 안 된다).
        let tmp = TempDir::new("utf8-list");
        let path = tmp.0.join("s/SKILL.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, [0xff, 0xfe, 0x41, 0x42]).unwrap();
        tmp.write("ok/SKILL.md", "---\nname: 정상\n---\n본문\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 2);
        let bad = result.skills.iter().find(|x| x.id == "s/SKILL.md").unwrap();
        assert!(
            bad.blocked_reason
                .as_deref()
                .is_some_and(|r| r.contains("UTF-8")),
            "{bad:?}"
        );
        assert!(bad.content_hash.is_empty(), "{bad:?}");
        let ok = result
            .skills
            .iter()
            .find(|x| x.id == "ok/SKILL.md")
            .unwrap();
        assert!(ok.blocked_reason.is_none());
        assert_eq!(ok.content_hash.len(), 64);
    }

    #[cfg(unix)]
    #[test]
    fn skipped_counts_report_links_and_bad_paths() {
        // CW2 결함3: 제외 항목은 조용히 사라지지 않고 사유별 수로 남는다.
        let tmp = TempDir::new("skipped");
        let outside = TempDir::new("skipped-outside");
        outside.write("evil/SKILL.md", "본문\n");
        std::os::unix::fs::symlink(outside.0.join("evil"), tmp.0.join("linked")).unwrap();
        use std::os::unix::ffi::OsStrExt;
        let bad_dir = tmp.0.join(std::ffi::OsStr::from_bytes(b"bad-\xff"));
        std::fs::create_dir_all(&bad_dir).unwrap();
        std::fs::write(bad_dir.join("SKILL.md"), "본문\n").unwrap();
        tmp.write("ok/SKILL.md", "본문\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 1);
        assert_eq!(result.skills[0].id, "ok/SKILL.md");
        assert_eq!(result.skipped_links, 1, "{result:?}");
        assert_eq!(result.skipped_bad_paths, 1, "{result:?}");
        assert_eq!(result.skipped_unreadable, 0, "{result:?}");
        assert!(!result.truncated);
    }

    #[test]
    fn long_id_and_long_root_limits_do_not_block_reread() {
        // DV2: 깊이 상한 안에서도 폴더명이 길면 id가 옛 상한(1,024자)을
        // 넘는다. 목록에 나온 스킬은 읽기가 길이로 거부하면 안 된다.
        let tmp = TempDir::new("longid");
        let seg = "a".repeat(200);
        let rel = format!("{seg}/{seg}/{seg}/{seg}/{seg}/{seg}/SKILL.md");
        assert!(rel.chars().count() > 1024);
        tmp.write(&rel, "# 긴 경로 스킬\n설명\n본문\n");
        let listed = list_skills(&tmp.root()).unwrap();
        assert_eq!(listed.skills.len(), 1);
        assert_eq!(listed.skills[0].id, rel);
        let body = read_skill(&tmp.root(), &listed.skills[0].id).unwrap();
        assert_eq!(body.title, "긴 경로 스킬");
        // 루트 길이 초과는 문자 오류가 아니라 길이 사유로 알린다.
        let long_root = "x".repeat(MAX_SKILL_ROOT_CHARS + 1);
        let err = list_skills(&long_root).unwrap_err();
        assert!(err.contains("너무 깁니다"), "{err}");
        // 옛 상한(2,048자)을 넘는 루트 표기도 길이로 거부하지 않는다
        // (없는 폴더라 NOT_FOUND가 나와야 한다).
        let mid_root = format!("/{}/nope", "y".repeat(3000));
        let err = list_skills(&mid_root).unwrap_err();
        assert!(err.starts_with("SKILL_ROOT_NOT_FOUND:"), "{err}");
    }

    #[test]
    fn oversize_read_reason_uses_actual_size_like_list() {
        // DV2: 목록 사유와 읽기 오류의 KB 표기(실제 크기 올림)가 같아야 한다.
        let tmp = TempDir::new("oversize-kb");
        tmp.write("big/SKILL.md", &"x".repeat(70_000));
        let listed = list_skills(&tmp.root()).unwrap();
        let reason = listed.skills[0].blocked_reason.clone().unwrap();
        assert!(reason.contains("지금 69KB"), "{reason}");
        let err = read_skill(&tmp.root(), "big/SKILL.md").unwrap_err();
        assert!(err.starts_with("SKILL_TOO_LARGE:"), "{err}");
        assert!(err.contains("지금 69KB"), "{err}");
        assert!(!err.contains("이상"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn broken_link_and_non_regular_skill_are_counted_as_skipped() {
        // DV2: 깨진 링크와 일반 파일이 아닌 SKILL.md도 제외 수에 들어간다.
        let tmp = TempDir::new("skipped-blind");
        tmp.write("ok/SKILL.md", "# 정상\n설명\n본문\n");
        std::os::unix::fs::symlink(tmp.0.join("없는대상"), tmp.0.join("깨진링크")).unwrap();
        let sock_dir = tmp.0.join("sock");
        std::fs::create_dir_all(&sock_dir).unwrap();
        // 일반 파일이 아닌 SKILL.md(유닉스 소켓 파일)로 흉내 낸다.
        let _listener = std::os::unix::net::UnixListener::bind(sock_dir.join("SKILL.md")).unwrap();
        let result = list_skills(&tmp.root()).unwrap();
        assert_eq!(result.skills.len(), 1);
        assert_eq!(result.skipped_links, 1, "{result:?}");
        assert_eq!(result.skipped_unreadable, 1, "{result:?}");
    }

    #[test]
    fn clean_list_reports_zero_skipped_and_not_truncated() {
        let tmp = TempDir::new("clean-counts");
        tmp.write("a/SKILL.md", "본문\n");
        let result = list_skills(&tmp.root()).unwrap();
        assert!(!result.truncated);
        assert_eq!(result.skipped_links, 0);
        assert_eq!(result.skipped_unreadable, 0);
        assert_eq!(result.skipped_bad_paths, 0);
    }
}
