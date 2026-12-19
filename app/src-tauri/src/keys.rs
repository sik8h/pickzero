//! API 키 보관.
//! - Windows: keyring crate로 Windows Credential Manager에 저장한다.
//! - 그 외 OS: 프로세스 메모리에만 둔다. 평문 파일 저장은 금지다.
//!
//! 키 원문을 반환하는 IPC 명령은 없다. 내부 호출 경로에서만 꺼낸다.
//!
//! 키 전문 최소화(EA2): 목록·상태 판정은 `probe`로 존재 여부와
//! 끝자리(last4)만 확정한다. Windows keyring API는 존재 확인 전용
//! 호출이 없어 전문을 수신할 수밖에 없으므로, 수신 즉시 수동
//! 소거(wipe_string)하고 존재·last4 판정만 남긴다. 비Windows
//! 메모리 보관소는 참조로 판정해 전문 복제 자체를 만들지 않는다.
//! 빈 문자열·공백만인 키는 실존으로 취급하지 않는다(호출 경로의
//! 빈 키 차단과 같은 기준).

use crate::error::{internal, ApiResult};

/// keyring 서비스명은 이름 변경(0.6.4) 뒤에도 기존 저장 키 유지를 위해
/// 옛 제품명을 유지한다. 바꾸면 기존 사용자의 저장 키를 찾지 못한다.
#[cfg(windows)]
const KEYRING_SERVICE: &str = "FreeAIHub";

#[cfg(not(windows))]
use std::collections::HashMap;
use std::sync::Mutex;

/// 키 전문 수동 소거(EA2). zeroize 의존성 추가 없이 휘발성 쓰기로
/// 버퍼를 0으로 덮고 컴파일러가 지우지 못하게 펜스를 건다.
/// 길이는 0으로 줄여 이후 사용이 빈 값으로 보이게 한다.
/// (복제본·스왑·크래시 덤프까지 지우는 보장은 아니다.)
pub fn wipe_string(value: &mut String) {
    // SAFETY: as_mut_vec은 유효한 UTF-8을 깨뜨릴 수 있으나, 곧바로
    // clear로 길이를 0으로 만들어 깨진 바이트를 문자열로 읽는
    // 경로가 없다. 버퍼 소유권은 그대로다.
    let bytes = unsafe { value.as_mut_vec() };
    for byte in bytes.iter_mut() {
        // SAFETY: byte는 버퍼 안 유효한 쓰기 가능 위치다.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    value.clear();
    value.shrink_to_fit();
}

/// Option<String>판 수동 소거(EA2).
pub fn wipe_opt_string(value: &mut Option<String>) {
    if let Some(inner) = value.as_mut() {
        wipe_string(inner);
    }
    *value = None;
}

/// 키 저장소 실존 판정(EA2). 전문은 담지 않는다.
/// Present는 비어 있지 않은 키가 있고 값은 표시용 last4다.
/// Empty는 빈 문자열·공백만인 항목이 남은 상태로, 실존이 아니다.
/// Unreadable은 저장소 읽기 실패(확인 불가)다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyProbe {
    Present(String),
    Empty,
    Absent,
    Unreadable,
}

impl KeyProbe {
    /// 비어 있지 않은 실제 키가 있는지.
    pub fn is_present(&self) -> bool {
        matches!(self, KeyProbe::Present(_))
    }
}

/// 삭제 실행 결과(EA2). 원래 없던 키를 지웠다고 단정하지 않게
/// 구분한다. UnreadableAttempted는 읽기 실패 상태에서 삭제만
/// 시도한 경우로, 실제 삭제 여부는 사후 재조회로만 확정한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyDeleteOutcome {
    Deleted,
    EmptyRemoved,
    Absent,
    UnreadableAttempted,
}

pub struct KeyStore {
    #[cfg(not(windows))]
    inner: Mutex<HashMap<String, String>>,
    /// 시험 전용 고장 주입(CU2): unknown(읽기 실패 지속) 강제 해제
    /// 경로를 결정적으로 재현한다. 릴리스 빌드에는 들어가지 않는다.
    #[cfg(test)]
    fail_get: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    fail_delete: std::sync::atomic::AtomicBool,
    /// 시험 전용: 다음 N회 읽기만 실패시킨다(EA2 force 재검사 경합).
    #[cfg(test)]
    fail_get_times: std::sync::atomic::AtomicI64,
    /// 시험 전용: 저장 직후 외부 교체 흉내(EA2 사후 검증 실패).
    #[cfg(test)]
    after_set_replace: Mutex<Option<String>>,
    /// 시험 전용: 삭제 직후 외부 재삽입 흉내(EA2 key_deleted 정정).
    #[cfg(test)]
    after_delete_insert: Mutex<Option<String>>,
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
            #[cfg(test)]
            fail_get: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            fail_delete: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            fail_get_times: std::sync::atomic::AtomicI64::new(0),
            #[cfg(test)]
            after_set_replace: Mutex::new(None),
            #[cfg(test)]
            after_delete_insert: Mutex::new(None),
        }
    }

    /// 읽기 실패 고장 주입 판정(시험 전용). probe·get이 함께 쓴다.
    #[cfg(test)]
    fn injected_get_failure(&self) -> bool {
        if self.fail_get.load(std::sync::atomic::Ordering::SeqCst) {
            return true;
        }
        // 남은 횟수가 양수면 1회 소비하고 실패한다.
        let mut left = self
            .fail_get_times
            .load(std::sync::atomic::Ordering::SeqCst);
        loop {
            if left <= 0 {
                return false;
            }
            match self.fail_get_times.compare_exchange(
                left,
                left - 1,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            ) {
                Ok(_) => return true,
                Err(current) => left = current,
            }
        }
    }

    pub fn set(&self, provider: &str, key: &str) -> ApiResult<()> {
        // 빈 키는 자격증명으로 저장하지 않는다(EA2). 빈 값 저장은
        // 삭제와 같게 처리해 빈 문자열 키가 실존으로 남지 않게 한다.
        if key.trim().is_empty() {
            return self.delete(provider);
        }
        #[cfg(windows)]
        {
            let entry = keyring::Entry::new(KEYRING_SERVICE, provider)
                .map_err(|e| internal(format!("자격증명 관리자 열기 실패: {e}")))?;
            entry
                .set_password(key)
                .map_err(|e| internal(format!("키 저장 실패: {e}")))?;
        }
        #[cfg(not(windows))]
        {
            let mut map = self
                .inner
                .lock()
                .map_err(|_| internal("키 보관 잠금이 깨졌습니다."))?;
            if let Some(mut old) = map.insert(provider.to_string(), key.to_string()) {
                wipe_string(&mut old);
            }
        }
        #[cfg(test)]
        self.apply_after_set_hook(provider);
        Ok(())
    }

    /// 시험 전용 외부 교체 흉내: 저장 직후 다른 키로 바꿔 둔다.
    #[cfg(test)]
    fn apply_after_set_hook(&self, provider: &str) {
        let replacement = self
            .after_set_replace
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(replacement) = replacement {
            #[cfg(not(windows))]
            if let Ok(mut map) = self.inner.lock() {
                map.insert(provider.to_string(), replacement);
            }
            #[cfg(windows)]
            {
                let _ = replacement;
                let _ = provider;
            }
        }
    }

    /// 시험 전용 외부 재삽입 흉내: 삭제 직후 키를 다시 넣어 둔다.
    #[cfg(test)]
    fn apply_after_delete_hook(&self, provider: &str) {
        let inserted = self
            .after_delete_insert
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(inserted) = inserted {
            #[cfg(not(windows))]
            if let Ok(mut map) = self.inner.lock() {
                map.insert(provider.to_string(), inserted);
            }
            #[cfg(windows)]
            {
                let _ = inserted;
                let _ = provider;
            }
        }
    }

    #[cfg(test)]
    pub fn set_fail_get_for_test(&self, fail: bool) {
        self.fail_get
            .store(fail, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn set_fail_get_times_for_test(&self, times: i64) {
        self.fail_get_times
            .store(times, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn set_fail_delete_for_test(&self, fail: bool) {
        self.fail_delete
            .store(fail, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn set_after_set_replace_for_test(&self, key: Option<String>) {
        if let Ok(mut slot) = self.after_set_replace.lock() {
            *slot = key;
        }
    }

    #[cfg(test)]
    pub fn set_after_delete_insert_for_test(&self, key: Option<String>) {
        if let Ok(mut slot) = self.after_delete_insert.lock() {
            *slot = key;
        }
    }

    /// 시험 전용: 빈 문자열 키를 그대로 심는다(외부·구버전 잔존 흉내).
    /// set()은 빈 키를 삭제 처리하므로 별도 경로가 필요하다.
    #[cfg(test)]
    pub fn set_raw_for_test(&self, provider: &str, key: &str) {
        #[cfg(not(windows))]
        if let Ok(mut map) = self.inner.lock() {
            map.insert(provider.to_string(), key.to_string());
        }
        #[cfg(windows)]
        {
            let _ = (provider, key);
        }
    }

    pub fn get(&self, provider: &str) -> ApiResult<Option<String>> {
        #[cfg(test)]
        if self.injected_get_failure() {
            return Err(internal("키 읽기 실패: 시험 고장 주입"));
        }
        #[cfg(windows)]
        {
            let entry = keyring::Entry::new(KEYRING_SERVICE, provider)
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

    /// 존재·last4만 확정하는 판정(EA2). 목록 표시·상태 판정·사후
    /// 검증은 전문을 들고 다니지 않고 이 판정만 쓴다.
    pub fn probe(&self, provider: &str) -> KeyProbe {
        #[cfg(test)]
        if self.injected_get_failure() {
            return KeyProbe::Unreadable;
        }
        #[cfg(windows)]
        {
            // keyring API에는 존재 확인 전용 호출이 없어 전문을
            // 수신할 수밖에 없다. 판정에 필요한 last4만 뽑고
            // 수신한 전문은 즉시 소거한다(고지: CONTRACT.md).
            let entry = match keyring::Entry::new(KEYRING_SERVICE, provider) {
                Ok(entry) => entry,
                Err(_) => return KeyProbe::Unreadable,
            };
            match entry.get_password() {
                Ok(mut key) => {
                    let probe = classify_key(Some(&key));
                    wipe_string(&mut key);
                    probe
                }
                Err(keyring::Error::NoEntry) => KeyProbe::Absent,
                Err(_) => KeyProbe::Unreadable,
            }
        }
        #[cfg(not(windows))]
        {
            match self.inner.lock() {
                Ok(map) => classify_key(map.get(provider).map(String::as_str)),
                Err(_) => KeyProbe::Unreadable,
            }
        }
    }

    pub fn delete(&self, provider: &str) -> ApiResult<()> {
        self.delete_reporting(provider).map(|_| ())
    }

    /// 원래 키가 있었는지를 구분해 삭제한다(EA2). 읽기 실패
    /// 상태에서는 삭제만 시도하고 결과 단정은 호출 쪽 사후
    /// 재조회에 맡긴다. 원래 없던 키는 삭제 호출 자체를 하지
    /// 않아, 확인 뒤 외부에서 들어온 키를 지우지 않는다.
    pub fn delete_reporting(&self, provider: &str) -> ApiResult<KeyDeleteOutcome> {
        #[cfg(test)]
        if self.fail_delete.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(internal("키 삭제 실패: 시험 고장 주입"));
        }
        let before = self.probe(provider);
        let outcome = match before {
            KeyProbe::Absent => return Ok(KeyDeleteOutcome::Absent),
            KeyProbe::Present(_) => KeyDeleteOutcome::Deleted,
            KeyProbe::Empty => KeyDeleteOutcome::EmptyRemoved,
            KeyProbe::Unreadable => KeyDeleteOutcome::UnreadableAttempted,
        };
        #[cfg(windows)]
        {
            let entry = keyring::Entry::new(KEYRING_SERVICE, provider)
                .map_err(|e| internal(format!("자격증명 관리자 열기 실패: {e}")))?;
            match entry.delete_credential() {
                Ok(()) => {}
                // 판정 뒤 외부에서 이미 지워진 경우: 원래 있던 키가
                // 지금은 없으므로 삭제 결과 자체는 같다.
                Err(keyring::Error::NoEntry) => {}
                Err(e) => return Err(internal(format!("키 삭제 실패: {e}"))),
            }
        }
        #[cfg(not(windows))]
        {
            let mut map = self
                .inner
                .lock()
                .map_err(|_| internal("키 보관 잠금이 깨졌습니다."))?;
            if let Some(mut removed) = map.remove(provider) {
                wipe_string(&mut removed);
            }
        }
        #[cfg(test)]
        self.apply_after_delete_hook(provider);
        Ok(outcome)
    }

    pub fn exists(&self, provider: &str) -> bool {
        self.probe(provider).is_present()
    }
}

/// 저장된 키 값 1건의 실존 분류(EA2). 앞뒤 공백을 뗀 값이 비면
/// 실존이 아니고, last4는 저장 경로와 같은 trim 기준으로 뽑는다.
fn classify_key(key: Option<&str>) -> KeyProbe {
    match key {
        None => KeyProbe::Absent,
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                KeyProbe::Empty
            } else {
                // 비어 있지 않으므로 last4는 항상 Some이다.
                KeyProbe::Present(last4(trimmed).unwrap_or_else(|| "****".to_string()))
            }
        }
    }
}

/// 화면 표시용 마지막 4자리. 8자 이하 짧은 키는 끝 4자리가 절반
/// 이상을 드러내므로 전부 가린다(FI 감사). 모의(mock.ts)도 같은 기준.
pub fn last4(key: &str) -> Option<String> {
    let chars: Vec<char> = key.chars().collect();
    if chars.is_empty() {
        return None;
    }
    if chars.len() <= 8 {
        return Some("****".to_string());
    }
    Some(chars[chars.len() - 4..].iter().collect())
}

/// DB에 저장된 last4 표시값의 형식 검증(EA2). 정상 표시값은 정확히
/// 4자(공백·제어·서식 문자 없음)뿐이다. 임의 길이 값이 들어 있으면
/// 짧은 키 전문일 수 있어 전량 표시하지 않고 ****로 가린다.
/// 빈 값은 표시 없음(None)으로 본다.
pub fn sanitize_last4(stored: Option<&str>) -> Option<String> {
    let value = stored?;
    if value.trim().is_empty() {
        return None;
    }
    let chars: Vec<char> = value.chars().collect();
    let valid = chars.len() == 4
        && chars
            .iter()
            .all(|c| !c.is_whitespace() && !c.is_control() && !crate::error::is_format_char(*c));
    if valid {
        Some(value.to_string())
    } else {
        Some("****".to_string())
    }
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
        assert_eq!(last4("123456789").as_deref(), Some("6789"));
        // 8자 이하는 끝 4자리가 절반 이상이라 전부 가린다(FI 감사).
        assert_eq!(last4("12345678").as_deref(), Some("****"));
        assert_eq!(last4("abcde").as_deref(), Some("****"));
        assert_eq!(last4("abc").as_deref(), Some("****"));
        assert_eq!(last4(""), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn probe_distinguishes_empty_absent_present_unreadable() {
        // EA2: 빈 문자열 키는 실존이 아니고, 판정은 전문 없이
        // 존재·last4만 확정한다.
        let store = KeyStore::new();
        assert_eq!(store.probe("groq"), KeyProbe::Absent);
        store.set_raw_for_test("groq", "");
        assert_eq!(store.probe("groq"), KeyProbe::Empty);
        assert!(!store.exists("groq"));
        store.set_raw_for_test("groq", "   ");
        assert_eq!(store.probe("groq"), KeyProbe::Empty);
        store.set("groq", "sk-test-9876").unwrap();
        assert_eq!(store.probe("groq"), KeyProbe::Present("9876".to_string()));
        assert!(store.exists("groq"));
        store.set_fail_get_for_test(true);
        assert_eq!(store.probe("groq"), KeyProbe::Unreadable);
        store.set_fail_get_for_test(false);
        // 횟수 제한 고장 주입: 정해진 횟수만 실패한다.
        store.set_fail_get_times_for_test(2);
        assert_eq!(store.probe("groq"), KeyProbe::Unreadable);
        assert!(store.get("groq").is_err());
        assert_eq!(store.probe("groq"), KeyProbe::Present("9876".to_string()));
    }

    #[cfg(not(windows))]
    #[test]
    fn set_empty_key_deletes_instead_of_storing() {
        // EA2: 빈 키 저장은 빈 자격증명을 만들지 않는다.
        let store = KeyStore::new();
        store.set("groq", "sk-test-9876").unwrap();
        store.set("groq", "  ").unwrap();
        assert_eq!(store.probe("groq"), KeyProbe::Absent);
        assert!(store.get("groq").unwrap().is_none());
    }

    #[cfg(not(windows))]
    #[test]
    fn delete_reporting_distinguishes_absent_empty_deleted() {
        // EA2: 원래 없던 키·빈 항목·실제 키 삭제를 구분한다.
        let store = KeyStore::new();
        assert_eq!(
            store.delete_reporting("groq").unwrap(),
            KeyDeleteOutcome::Absent
        );
        store.set_raw_for_test("groq", "");
        assert_eq!(
            store.delete_reporting("groq").unwrap(),
            KeyDeleteOutcome::EmptyRemoved
        );
        assert_eq!(store.probe("groq"), KeyProbe::Absent);
        store.set("groq", "sk-test-9876").unwrap();
        assert_eq!(
            store.delete_reporting("groq").unwrap(),
            KeyDeleteOutcome::Deleted
        );
        assert_eq!(store.probe("groq"), KeyProbe::Absent);
    }

    #[test]
    fn sanitize_last4_rejects_arbitrary_length() {
        // EA2: 임의 길이 저장값은 짧은 키 전문일 수 있어 가린다.
        assert_eq!(sanitize_last4(None), None);
        assert_eq!(sanitize_last4(Some("")), None);
        assert_eq!(sanitize_last4(Some("   ")), None);
        assert_eq!(sanitize_last4(Some("9876")).as_deref(), Some("9876"));
        assert_eq!(sanitize_last4(Some("****")).as_deref(), Some("****"));
        assert_eq!(sanitize_last4(Some("abcdefgh")).as_deref(), Some("****"));
        assert_eq!(sanitize_last4(Some("abc")).as_deref(), Some("****"));
        assert_eq!(sanitize_last4(Some("ab cd")).as_deref(), Some("****"));
        assert_eq!(sanitize_last4(Some("ab\tc")).as_deref(), Some("****"));
    }

    #[test]
    fn wipe_string_zeroes_and_empties() {
        // EA2: 수동 소거 뒤에는 값이 남지 않는다.
        let mut secret = "sk-test-9876".to_string();
        wipe_string(&mut secret);
        assert!(secret.is_empty());
        let mut opt = Some("sk-test-9876".to_string());
        wipe_opt_string(&mut opt);
        assert!(opt.is_none());
    }
}
