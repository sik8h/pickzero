//! API 키 보관.
//! - Windows: keyring crate로 Windows Credential Manager에 저장한다.
//! - 그 외 OS: 프로세스 메모리에만 둔다. 평문 파일 저장은 금지다.
//!
//! 키 원문을 반환하는 IPC 명령은 없다. 내부 호출 경로에서만 꺼낸다.

use crate::error::{internal, ApiResult};

#[cfg(not(windows))]
use std::collections::HashMap;
#[cfg(not(windows))]
use std::sync::Mutex;

pub struct KeyStore {
    #[cfg(not(windows))]
    inner: Mutex<HashMap<String, String>>,
}

impl Default for KeyStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyStore {
    pub fn new() -> Self {
        Self {
            #[cfg(not(windows))]
            inner: Mutex::new(HashMap::new()),
        }
    }

    pub fn set(&self, provider: &str, key: &str) -> ApiResult<()> {
        #[cfg(windows)]
        {
            let entry = keyring::Entry::new("FreeAIHub", provider)
                .map_err(|e| internal(format!("자격증명 관리자 열기 실패: {e}")))?;
            entry
                .set_password(key)
                .map_err(|e| internal(format!("키 저장 실패: {e}")))?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let mut map = self
                .inner
                .lock()
                .map_err(|_| internal("키 보관 잠금이 깨졌습니다."))?;
            map.insert(provider.to_string(), key.to_string());
            Ok(())
        }
    }

    pub fn get(&self, provider: &str) -> ApiResult<Option<String>> {
        #[cfg(windows)]
        {
            let entry = keyring::Entry::new("FreeAIHub", provider)
                .map_err(|e| internal(format!("자격증명 관리자 열기 실패: {e}")))?;
            match entry.get_password() {
                Ok(key) => Ok(Some(key)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(internal(format!("키 읽기 실패: {e}"))),
            }
        }
        #[cfg(not(windows))]
        {
            let map = self
                .inner
                .lock()
                .map_err(|_| internal("키 보관 잠금이 깨졌습니다."))?;
            Ok(map.get(provider).cloned())
        }
    }

    pub fn delete(&self, provider: &str) -> ApiResult<()> {
        #[cfg(windows)]
        {
            let entry = keyring::Entry::new("FreeAIHub", provider)
                .map_err(|e| internal(format!("자격증명 관리자 열기 실패: {e}")))?;
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(internal(format!("키 삭제 실패: {e}"))),
            }
        }
        #[cfg(not(windows))]
        {
            let mut map = self
                .inner
                .lock()
                .map_err(|_| internal("키 보관 잠금이 깨졌습니다."))?;
            map.remove(provider);
            Ok(())
        }
    }

    pub fn exists(&self, provider: &str) -> bool {
        matches!(self.get(provider), Ok(Some(_)))
    }
}

/// 화면 표시용 마지막 4자리. 짧은 키는 전체가 드러나지 않게 가린다.
pub fn last4(key: &str) -> Option<String> {
    let chars: Vec<char> = key.chars().collect();
    if chars.is_empty() {
        return None;
    }
    if chars.len() <= 4 {
        return Some("****".to_string());
    }
    Some(chars[chars.len() - 4..].iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Windows에서는 실제 자격증명 관리자를 건드리므로 메모리 스텁 시험만 돌린다.
    #[cfg(not(windows))]
    #[test]
    fn memory_store_roundtrip() {
        let store = KeyStore::new();
        assert!(!store.exists("groq"));
        store.set("groq", "sk-test-1234").unwrap();
        assert!(store.exists("groq"));
        assert_eq!(store.get("groq").unwrap().as_deref(), Some("sk-test-1234"));
        store.delete("groq").unwrap();
        assert!(!store.exists("groq"));
        store.delete("groq").unwrap(); // 없는 키 삭제도 성공(멱등)
    }

    #[test]
    fn last4_masks_short_keys() {
        assert_eq!(last4("sk-abcdef1234").as_deref(), Some("1234"));
        assert_eq!(last4("abc").as_deref(), Some("****"));
        assert_eq!(last4(""), None);
    }
}
