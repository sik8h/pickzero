//! IPC 오류 규약: 실패는 `Err("CODE:한국어메시지")` 문자열로 반환한다. (CONTRACT.md)
//!
//! 코드 목록의 단일 원본은 아래 `ERROR_CODES`다. 프론트 `src/contract.ts`의
//! `ERROR_CODES`와 같은 집합이어야 하며, `app/scripts/check_ipc_types.py`가
//! 양쪽 목록과 실제 사용처(Rust·프론트 리터럴)를 기계 대조한다.
//! 새 코드를 추가할 때는 이 목록·contract.ts·CONTRACT.md를 함께 갱신한다.
//! 화면 분기는 접두사 코드로만 하고, 콜론 뒤 한국어 메시지는 표시용이다.

pub type ApiResult<T> = Result<T, String>;

/// IPC 오류 코드 전체 목록(알파벳순). 프론트 contract.ts와 동일 집합 유지.
pub const ERROR_CODES: &[&str] = &[
    "BILLING_CONFIRM_REQUIRED",
    "CANCELLED",
    "CONFIRM_REQUIRED",
    "COST_GUARD_BLOCKED",
    "DEVELOPER_MODE_REQUIRED",
    "EMPTY_RESPONSE",
    "INTERNAL",
    "INVALID_INPUT",
    "KEY_INVALID",
    "MANIFEST_FALLBACK",
    "MCP_UNVERIFIED",
    "NETWORK",
    "NOT_CONNECTED",
    "PARTIAL_RESPONSE",
    "PAYMENT_REQUIRED",
    "PROVIDER_ERROR",
    "QUOTA_EXCEEDED",
    "SENSITIVE_CONFIRM_REQUIRED",
    "SESSION_BUSY",
    "SESSION_LIMIT",
    "SKILL_INVALID_ENCODING",
    "SKILL_NOT_FOUND",
    "SKILL_PATH_BLOCKED",
    "SKILL_READ_FAILED",
    "SKILL_ROOT_NOT_FOUND",
    "SKILL_TOO_LARGE",
    "STREAM_LIMIT",
    "TIMEOUT",
];

/// 등록된 IPC 오류 코드인지 확인한다(미등록 코드는 검사 스크립트가 잡는다).
pub fn is_known_code(code: &str) -> bool {
    ERROR_CODES.contains(&code)
}

pub fn err(code: &str, message: impl std::fmt::Display) -> String {
    format!("{code}:{message}")
}

pub fn invalid(message: impl std::fmt::Display) -> String {
    err("INVALID_INPUT", message)
}

pub fn internal(message: impl std::fmt::Display) -> String {
    err("INTERNAL", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_are_sorted_unique_and_well_formed() {
        let mut sorted = ERROR_CODES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.as_slice(), ERROR_CODES, "알파벳순·중복 없음");
        for code in ERROR_CODES {
            assert!(
                code.chars()
                    .all(|c| c.is_ascii_uppercase() || c == '_'),
                "코드 형식 위반: {code}"
            );
            assert!(is_known_code(code));
        }
        assert!(!is_known_code("MCP_NOT_VERIFIED"));
        assert_eq!(invalid("x"), "INVALID_INPUT:x");
        assert_eq!(internal("y"), "INTERNAL:y");
    }
}
