//! 로컬 Agent Skills(SKILL.md) 읽기 전용 모듈(0.5.3 레인3).
//!
//! 사용자가 지정한 로컬 폴더 아래의 `SKILL.md` 파일만 읽는다.
//! - 점진 공개: 목록(`list_skills`)은 파일 앞부분(제목·설명)만 읽고,
//!   본문은 선택한 스킬을 보낼 때(`read_skill`)만 읽는다.
//! - 스크립트 실행 절대 금지: 이 모듈에는 프로세스 실행 코드가 없고,
//!   `scripts/` 등 SKILL.md가 아닌 파일은 열지도 않는다. 본문 텍스트만
//!   질문 프롬프트(첨부 경로)에 붙이는 용도다.
//! - 경로 탈출 차단: 루트·대상 파일을 canonicalize해 루트 안인지 확인하고,
//!   심볼릭 링크(정션 포함)는 따라가지 않는다. id의 `..`·절대경로·
//!   역슬래시 구분자는 거부한다.
//! - 크기 상한: 파일당 64KiB, 목록 최대 200개, 탐색 깊이·폴더 수 상한.
//! - 민감정보: 제목·설명(목록)과 본문(읽기)을 sensitive::detect로 검사해
//!   종류 라벨만 돌려준다. 실제 전송 차단은 기존 경로가 맡는다. 스킬 본문은
//!   화면이 첨부(attachments)로 붙이므로, 전송 전 sensitive_scan 확인 창과
//!   백엔드 enforce_sensitive(질문+첨부 합본 검사)를 그대로 경유하고,
//!   첨부 본문은 history에 저장되지 않는다(service.rs combine_prompt).

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::error::{err, invalid, ApiResult};
use crate::sensitive;

/// 스킬 파일 1개 상한(바이트). 첨부 상한(200KB)보다 작게 잡아
/// 질문+첨부 합본이 프롬프트 길이 제한에 닿지 않게 한다.
pub const MAX_SKILL_BYTES: u64 = 64 * 1024;
/// 목록 단계에서 읽는 앞부분 상한(제목·설명만, 점진 공개).
const HEAD_BYTES: u64 = 8 * 1024;
const MAX_SKILLS: usize = 200;
const MAX_DEPTH: usize = 6;
const MAX_DIRS: usize = 1000;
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
    /// 제목·설명에서 감지된 민감정보 종류 라벨(본문 검사는 보낼 때).
    pub sensitive_labels: Vec<String>,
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
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SkillSensitiveFound {
    pub kind: String,
    pub label: String,
}

/// 선택한 스킬 본문(보낼 때만 읽는다).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SkillBody {
    pub id: String,
    pub title: String,
    pub description: String,
    pub body: String,
    pub size_bytes: u64,
    /// 본문에서 감지된 민감정보 종류·라벨(원문 조각은 담지 않는다).
    pub sensitive_found: Vec<SkillSensitiveFound>,
}

fn skill_err(code: &str, message: impl std::fmt::Display) -> String {
    err(code, message)
}

/// 루트 폴더를 검증하고 canonical 경로를 돌려준다.
fn canonical_root(root: &str) -> ApiResult<PathBuf> {
    let root = root.trim();
    if root.is_empty() {
        return Err(invalid("스킬 폴더 경로를 입력해 주세요."));
    }
    if root.chars().any(|c| c.is_control()) {
        return Err(invalid("스킬 폴더 경로에 쓸 수 없는 문자가 있습니다."));
    }
    let path = Path::new(root);
    let canon = path.canonicalize().map_err(|_| {
        skill_err(
            "SKILL_ROOT_NOT_FOUND",
            "스킬 폴더를 찾지 못했습니다. 경로가 맞는지 확인해 주세요.",
        )
    })?;
    if !canon.is_dir() {
        return Err(invalid(
            "스킬 폴더 경로가 폴더가 아닙니다. 폴더 경로를 입력해 주세요.",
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

/// 파일 앞부분만 읽는다(목록용). UTF-8이 깨진 부분은 lossy로 둔다.
fn read_head(path: &Path) -> ApiResult<String> {
    let mut file = File::open(path).map_err(|e| {
        skill_err(
            "SKILL_READ_FAILED",
            format!("스킬 파일을 열지 못했습니다: {e}"),
        )
    })?;
    let mut buf = Vec::new();
    file.by_ref()
        .take(HEAD_BYTES)
        .read_to_end(&mut buf)
        .map_err(|e| {
            skill_err(
                "SKILL_READ_FAILED",
                format!("스킬 파일을 읽지 못했습니다: {e}"),
            )
        })?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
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
    // 제목·설명은 한 줄로 접고 제어문자를 제거한다(화면·첨부 이름 위조 방지).
    v.chars()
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

fn meta_from_head(id: String, head: &str, size_bytes: u64, dir_name: &str) -> SkillMeta {
    let (fm_title, fm_desc) = parse_frontmatter(head);
    let (h_title, h_desc) = if fm_title.is_none() || fm_desc.is_none() {
        parse_heading_fallback(head)
    } else {
        (None, None)
    };
    let title = truncate_chars(
        &fm_title.or(h_title).unwrap_or_else(|| dir_name.to_string()),
        MAX_TITLE_CHARS,
    );
    let description = truncate_chars(&fm_desc.or(h_desc).unwrap_or_default(), MAX_DESC_CHARS);
    let sensitive_labels = sensitive::labels(&format!("{title}\n{description}"))
        .into_iter()
        .map(str::to_string)
        .collect();
    let blocked_reason = if size_bytes > MAX_SKILL_BYTES {
        Some(format!(
            "파일이 {}KB를 넘어 쓸 수 없습니다. (지금 {}KB)",
            MAX_SKILL_BYTES / 1024,
            size_bytes.div_ceil(1024)
        ))
    } else {
        None
    };
    SkillMeta {
        id,
        title,
        description,
        size_bytes,
        sensitive_labels,
        blocked_reason,
    }
}

/// 지정 폴더 아래 SKILL.md 목록(제목·설명만). 본문은 읽지 않는다.
pub fn list_skills(root: &str) -> ApiResult<SkillListResult> {
    let root_canon = canonical_root(root)?;
    let mut skills: Vec<SkillMeta> = Vec::new();
    let mut truncated = false;
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    // (폴더, 깊이). 루트 깊이 0.
    let mut stack: Vec<(PathBuf, usize)> = vec![(root_canon.clone(), 0)];
    let mut dirs_seen = 0usize;

    while let Some((dir, depth)) = stack.pop() {
        if dirs_seen >= MAX_DIRS {
            truncated = true;
            break;
        }
        // 정션·순환 방어: canonical 폴더를 한 번만 연다.
        let dir_canon = match dir.canonicalize() {
            Ok(c) if c.starts_with(&root_canon) => c,
            _ => continue,
        };
        if !visited_dirs.insert(dir_canon.clone()) {
            continue;
        }
        dirs_seen += 1;
        let entries = match std::fs::read_dir(&dir_canon) {
            Ok(e) => e,
            Err(_) => continue, // 권한 없는 하위 폴더는 건너뛴다
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            // 심볼릭 링크는 파일·폴더 모두 따라가지 않는다(탈출 차단).
            let Ok(ft) = path.symlink_metadata().map(|m| m.file_type()) else {
                continue;
            };
            if ft.is_symlink() {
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
                break;
            }
            // 정션 등으로 루트 밖을 가리키면 제외한다.
            let Ok(file_canon) = path.canonicalize() else {
                continue;
            };
            if !file_canon.starts_with(&root_canon) {
                continue;
            }
            let Ok(rel) = file_canon.strip_prefix(&root_canon) else {
                continue;
            };
            let id = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let size_bytes = std::fs::metadata(&file_canon).map(|m| m.len()).unwrap_or(0);
            let head = read_head(&file_canon).unwrap_or_default();
            let dir_name = rel
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("스킬");
            skills.push(meta_from_head(id, &head, size_bytes, dir_name));
        }
    }
    skills.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(SkillListResult {
        root: display_path(&root_canon),
        skills,
        truncated,
    })
}

/// id(상대 경로)를 검증하고 루트 안 canonical 파일 경로로 바꾼다.
fn resolve_skill_path(root_canon: &Path, id: &str) -> ApiResult<PathBuf> {
    let id = id.trim();
    if id.is_empty() || id.contains('\\') || id.chars().any(|c| c.is_control()) {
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
                ))
            }
        }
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
    Ok(canon)
}

/// 선택한 스킬 본문을 읽는다(텍스트만, 실행 없음).
/// 본문 민감정보 종류를 함께 돌려주며, 전송 확인은 기존 민감정보 경로가 맡는다.
pub fn read_skill(root: &str, id: &str) -> ApiResult<SkillBody> {
    let root_canon = canonical_root(root)?;
    let path = resolve_skill_path(&root_canon, id)?;
    let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if size_bytes > MAX_SKILL_BYTES {
        return Err(skill_err(
            "SKILL_TOO_LARGE",
            format!(
                "스킬 파일이 {}KB를 넘어 붙일 수 없습니다. (지금 {}KB)",
                MAX_SKILL_BYTES / 1024,
                size_bytes.div_ceil(1024)
            ),
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| {
        skill_err(
            "SKILL_READ_FAILED",
            format!("스킬 파일을 읽지 못했습니다: {e}"),
        )
    })?;
    if bytes.len() as u64 > MAX_SKILL_BYTES {
        return Err(skill_err("SKILL_TOO_LARGE", "스킬 파일이 너무 큽니다."));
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
    let head: String = body.chars().take(HEAD_BYTES as usize).collect();
    let meta = meta_from_head(id.trim().to_string(), &head, size_bytes, dir_name);
    let sensitive_found = sensitive::detect(&body)
        .into_iter()
        .map(|f| SkillSensitiveFound {
            kind: f.kind.code().to_string(),
            label: f.label.to_string(),
        })
        .collect();
    Ok(SkillBody {
        id: meta.id,
        title: meta.title,
        description: meta.description,
        body,
        size_bytes,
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
                "freeaihub-skills-test-{}-{tag}-{n}",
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
    fn root_validation_errors() {
        assert!(list_skills("").unwrap_err().starts_with("INVALID_INPUT:"));
        assert!(list_skills("/definitely/not/here/freeaihub")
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
}
