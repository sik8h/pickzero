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

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{err, invalid, ApiResult};

/// 내장 카탈로그 항목(검증 상태는 코드가 정한다. 화면·파일이 바꿀 수 없다).
#[derive(Clone, Debug)]
pub struct McpCatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// 도구 정의 고정·해시 대조·권한 범위 검증을 마쳤는가.
    /// 현재 설계상 검증 완료 항목이 없어 전부 false다(검증 후에만 true로 올린다).
    pub verified: bool,
}

/// 내장 허용목록 후보. verified=false인 동안에는 어떤 경로로도 허용되지 않는다.
pub const MCP_CATALOG: &[McpCatalogEntry] = &[
    McpCatalogEntry {
        id: "you-search",
        name: "You 검색 MCP",
        description: "웹 검색 도구(설계 §2 검색 후보, 일 100회). 도구 정의 검증 전 차단.",
        verified: false,
    },
    McpCatalogEntry {
        id: "filesystem-readonly",
        name: "파일 읽기 MCP",
        description: "허용 폴더 안 파일 읽기 전용 도구. 경로 범위 검증 전 차단.",
        verified: false,
    },
    McpCatalogEntry {
        id: "web-fetch",
        name: "웹 페이지 가져오기 MCP",
        description: "URL 본문 가져오기 도구. 외부 콘텐츠 격리 검증 전 차단.",
        verified: false,
    },
    McpCatalogEntry {
        id: "sqlite-readonly",
        name: "SQLite 조회 MCP",
        description: "로컬 DB 읽기 전용 조회 도구. 쿼리 범위 검증 전 차단.",
        verified: false,
    },
];

/// IPC 반환용 목록 항목(CONTRACT snake_case).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct McpEntryView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub allowed: bool,
    pub verified: bool,
    /// 차단 사유. 허용 상태면 None.
    pub blocked_reason: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct PersistedState {
    #[serde(default)]
    allowed_ids: Vec<String>,
}

/// 허용 상태(메모리 + 선택적 파일 영속). 카탈로그는 기본 내장 목록을 쓰며,
/// 테스트·향후 검증 항목 반영을 위해 교체 생성자도 둔다(화면 입력으로는 못 바꾼다).
pub struct McpState {
    catalog: Vec<McpCatalogEntry>,
    allowed: Mutex<HashSet<String>>,
    state_path: Option<PathBuf>,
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
            allowed: Mutex::new(HashSet::new()),
            state_path: None,
        }
    }

    pub fn with_catalog(catalog: Vec<McpCatalogEntry>) -> Self {
        Self {
            catalog,
            allowed: Mutex::new(HashSet::new()),
            state_path: None,
        }
    }

    /// 파일에서 허용 상태를 불러온다. 파일이 없으면 기본 차단(빈 허용)으로 시작한다.
    /// 파일에 적힌 ID라도 카탈로그에 없거나 verified=false면 무시한다(파일 변조 방어).
    pub fn load(path: &Path) -> ApiResult<Self> {
        let mut state = Self::new();
        state.state_path = Some(path.to_path_buf());
        if path.exists() {
            let raw = std::fs::read_to_string(path)
                .map_err(|e| err("INTERNAL", format!("MCP 상태 파일 읽기 실패: {e}")))?;
            let persisted: PersistedState = serde_json::from_str(&raw)
                .map_err(|e| err("INTERNAL", format!("MCP 상태 파일 형식 오류: {e}")))?;
            let mut allowed = state.lock_allowed()?;
            for id in persisted.allowed_ids {
                if state
                    .catalog
                    .iter()
                    .any(|entry| entry.id == id && entry.verified)
                {
                    allowed.insert(id);
                }
            }
        }
        Ok(state)
    }

    fn lock_allowed(&self) -> ApiResult<std::sync::MutexGuard<'_, HashSet<String>>> {
        self.allowed
            .lock()
            .map_err(|_| err("INTERNAL", "MCP 상태 잠금 실패"))
    }

    fn persist(&self, allowed: &HashSet<String>) -> ApiResult<()> {
        let Some(path) = &self.state_path else {
            return Ok(());
        };
        let mut ids: Vec<String> = allowed.iter().cloned().collect();
        ids.sort();
        let body = serde_json::to_string(&PersistedState { allowed_ids: ids })
            .map_err(|e| err("INTERNAL", format!("MCP 상태 직렬화 실패: {e}")))?;
        // 임시 파일에 쓰고 교체해 중간 종료 시 파일이 깨지지 않게 한다.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body)
            .map_err(|e| err("INTERNAL", format!("MCP 상태 파일 쓰기 실패: {e}")))?;
        std::fs::rename(&tmp, path)
            .map_err(|e| err("INTERNAL", format!("MCP 상태 파일 교체 실패: {e}")))?;
        Ok(())
    }
}

/// 허용목록 조회. 기본값은 전부 allowed=false(기본 차단).
pub fn mcp_list(state: &McpState) -> ApiResult<Vec<McpEntryView>> {
    let allowed = state.lock_allowed()?;
    Ok(state
        .catalog
        .iter()
        .map(|entry| {
            // verified=false면 파일·메모리에 허용이 남아 있어도 허용으로 표시하지 않는다.
            let is_allowed = entry.verified && allowed.contains(entry.id);
            let blocked_reason = if is_allowed {
                None
            } else if !entry.verified {
                Some("검증 미완료: 도구 정의 고정·해시 대조 전이라 기본 차단됩니다.".to_string())
            } else {
                Some("사용자 승인 전이라 차단되어 있습니다.".to_string())
            };
            McpEntryView {
                id: entry.id.to_string(),
                name: entry.name.to_string(),
                description: entry.description.to_string(),
                allowed: is_allowed,
                verified: entry.verified,
                blocked_reason,
            }
        })
        .collect())
}

/// 허용/차단 변경. verified=false 항목을 허용하려 하면 MCP_UNVERIFIED로 거부한다.
/// 차단(allowed=false)은 검증 여부와 무관하게 항상 가능하다(안전 방향).
/// 반환값은 변경 후 해당 항목의 목록 뷰다.
pub fn mcp_set_allowed(state: &McpState, id: &str, allowed: bool) -> ApiResult<McpEntryView> {
    let entry = state
        .catalog
        .iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| invalid(format!("알 수 없는 MCP 항목입니다: {id}")))?;
    if allowed && !entry.verified {
        return Err(err(
            "MCP_UNVERIFIED",
            format!(
                "'{}'은(는) 검증이 끝나지 않아 허용할 수 없습니다. 도구 정의 검증 후 다시 시도하세요.",
                entry.name
            ),
        ));
    }
    {
        let mut set = state.lock_allowed()?;
        if allowed {
            set.insert(id.to_string());
        } else {
            set.remove(id);
        }
        state.persist(&set)?;
    }
    mcp_list(state)?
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
                verified: true,
            },
            McpCatalogEntry {
                id: "unverified-tool",
                name: "미검증 도구",
                description: "테스트용 미검증 항목",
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
        let dir = std::env::temp_dir().join(format!("freeaihub-mcp-test-{}", std::process::id()));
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
}
