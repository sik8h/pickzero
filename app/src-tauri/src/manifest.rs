//! 어댑터 매니페스트(providers.manifest.json) 파싱·검증. (설계 02, 스키마 1.2.0)
//!
//! - 업체 정보의 원본은 이 매니페스트다(0.6.0 단일화). 업체 표·허용 모델·
//!   한도·skillScores·안내문(note/resetNote)·기본 모델·인증 방식(auth)은
//!   전부 여기서 도출한다(providers.rs·guard.rs). 코드에는 안전 한계
//!   (공식 호스트·허용 모델 상한·명시 차단 목록)만 남는다.
//! - 파일 형식: 매니페스트 객체의 JSON 배열. 각 원소가
//!   design/adapter-manifest.schema.json 한 건에 대응한다.
//! - 타입 구조체(Manifest)로 파싱한다. 기존 Value 기반 공개 API는
//!   service.rs 호환을 위해 그대로 유지한다.
//! - 시작 시 번들 매니페스트를 파싱·검증해 안전 한계와 대조한다
//!   (service::load_manifests). 검증에 실패해도 업체 표를 비우지 않는다:
//!   providers.rs가 전 업체 조건부(확인 필수)로 보수 폴백하고 경고를
//!   남기며, 한도는 fallback_quota_limits가 매니페스트 값(파싱 불가 시
//!   보수 상한)을 유지한다.
//! - auth.type=login은 자리만 마련한 미지원 값이다. 검증에서 명시 거부하고,
//!   가드(guard.rs)도 호출을 차단한다.
//! - 검증은 serde_json::Value 위에서 스키마 핵심 규칙을 코드로 재현한다.
//!   전체 JSON Schema 엔진은 쓰지 않는다(새 의존성 금지).
//! - 한도값은 여기서 만들지 않는다. 모르는 값은 JSON에 null + denyNote 설명,
//!   limits.unknown=true로 남긴다.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;

/// 번들 매니페스트 원문(src-tauri/providers.manifest.json).
pub const MANIFEST_JSON: &str = include_str!("../providers.manifest.json");

pub const MANIFEST_VERSION: &str = "1.2.0";

const REQUIRED: &[&str] = &[
    "manifestVersion",
    "id",
    "displayName",
    "executor",
    "auth",
    "modality",
    "note",
    "resetNote",
    "defaultModel",
    "baseUrl",
    "keyRef",
    "keyUrl",
    "freeTier",
    "allowModels",
    "denyModelPatterns",
    "limits",
    "reset",
    "preChecks",
    "on402",
    "on429",
    "warnings",
    "verifiedAt",
];

/// 스키마 properties 전체(additionalProperties:false 재현).
const ALLOWED: &[&str] = &[
    "manifestVersion",
    "id",
    "displayName",
    "executor",
    "auth",
    "modality",
    "skillScores",
    "note",
    "resetNote",
    "defaultModel",
    "baseUrl",
    "keyRef",
    "keyUrl",
    "freeTier",
    "defaultEnabled",
    "allowModels",
    "denyModelPatterns",
    "denyNote",
    "limits",
    "reset",
    "preChecks",
    "on402",
    "on429",
    "warnings",
    "sourceUrls",
    "verifiedAt",
];

/// 인증 방식. `login`(웹 로그인 세션 재사용)은 자리만 마련한 미지원 값으로,
/// 검증과 가드 양쪽에서 명시 거부한다. `none`은 로컬(ollama) 전용이다.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    ApiKey,
    Login,
    None,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Auth {
    #[serde(rename = "type")]
    pub kind: AuthKind,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub rpm: Option<u64>,
    pub rpd: Option<u64>,
    pub tpm: Option<u64>,
    pub tpd: Option<u64>,
    pub monthly_calls: Option<u64>,
    pub neurons_per_day: Option<u64>,
    pub tokens_per_model: Option<u64>,
    pub days: Option<u64>,
    #[serde(default)]
    pub unknown: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct On429 {
    pub action: String,
    pub seconds: u64,
}

/// 매니페스트 한 건의 타입 구조체. 업체 정보 원본의 Rust 표현이다.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub manifest_version: String,
    pub id: String,
    pub display_name: String,
    pub executor: String,
    pub auth: Auth,
    pub modality: String,
    #[serde(default)]
    pub skill_scores: BTreeMap<String, f64>,
    pub note: String,
    pub reset_note: String,
    pub default_model: String,
    pub base_url: String,
    pub key_ref: String,
    pub key_url: String,
    pub free_tier: String,
    #[serde(default)]
    pub default_enabled: Option<bool>,
    pub allow_models: Vec<String>,
    pub deny_model_patterns: Vec<String>,
    #[serde(default)]
    pub deny_note: Option<String>,
    pub limits: Limits,
    pub reset: String,
    pub pre_checks: Vec<String>,
    pub on402: String,
    pub on429: On429,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub source_urls: Option<Vec<String>>,
    pub verified_at: String,
}

const EXECUTORS: &[&str] = &["openai-compat", "cohere-chat", "ollama-local"];
const MODALITIES: &[&str] = &["chat", "search", "image", "voice", "video"];
const FREE_TIERS: &[&str] = &["always", "conditional", "local"];
const RESETS: &[&str] = &["utc-midnight", "pacific-midnight", "monthly", "none"];
const PRE_CHECKS: &[&str] = &[
    "model-allowlist",
    "counter-rpm",
    "counter-rpd",
    "counter-tpm",
    "counter-tpd",
    "counter-monthly",
    "counter-tokens",
    "no-paid-fallback-array",
    "user-confirmed-free-quota-only",
    "expiry-not-passed",
    "sensitive-pattern",
    "step-limit",
];
const WARNINGS: &[&str] = &[
    "free-models-not-for-production",
    "training-use",
    "human-review-possible",
    "commercial-use-prohibited",
    "experimental-only",
    "confidential-input-prohibited",
    "auto-charge-risk",
    "expiry-90d",
    "payment-method-required",
    "korea-signup-unverified",
    "model-license-check",
];
/// 24분야 코드(05_분야24_IPC.md). skillScores 키는 이 안에서만 허용.
pub const SKILL_FIELDS: &[&str] = &[
    "code:generate",
    "code:debug",
    "code:review",
    "code:explain",
    "game:design",
    "game:content",
    "game:art-prompt",
    "writing:blog",
    "writing:devlog",
    "writing:edit",
    "research:fact",
    "research:compare",
    "research:price",
    "summary:doc",
    "summary:meeting",
    "translate",
    "math",
    "data:table",
    "plan:multi",
    "qa:knowledge",
    "qa:quick",
    "creative:story",
    "vision:image",
    "general",
];
const LIMIT_NUMBERS: &[&str] = &[
    "rpm",
    "rpd",
    "tpm",
    "tpd",
    "monthlyCalls",
    "neuronsPerDay",
    "tokensPerModel",
    "days",
];

fn is_id_like(s: &str) -> bool {
    // ^[a-z][a-z0-9-]*$
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// 호스트 형식 검사. 자리표시자({accountId}·{host})는 라벨 단위로 허용하고,
/// userinfo(@)·쿼리(?)·프래그먼트(#)·공백·인코딩(%)·빈 라벨·밑줄을 거부한다.
pub fn host_of(base_url: &str) -> Result<String, String> {
    let url = base_url.trim();
    if url.is_empty()
        || url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(format!("baseUrl 형식 오류: {base_url:?}"));
    }
    if url.contains('?') || url.contains('#') {
        return Err(format!("baseUrl에 쿼리/프래그먼트 금지: {base_url}"));
    }
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("baseUrl은 http(s)://로 시작해야 함: {base_url}"))?;
    if scheme != "https" && scheme != "http" {
        return Err(format!("baseUrl 스킴은 http/https만 허용: {base_url}"));
    }
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('%') {
        return Err(format!("baseUrl 호스트 형식 오류: {base_url}"));
    }
    let (host, port) = match authority.rsplit_once(':') {
        // 자리표시자 안의 ':'는 없으므로 마지막 ':'를 포트 구분자로 본다.
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h, Some(p)),
        _ => (authority, None),
    };
    if let Some(p) = port {
        let n: u32 = p
            .parse()
            .map_err(|_| format!("baseUrl 포트 형식 오류: {base_url}"))?;
        if !(1..=65535).contains(&n) {
            return Err(format!("baseUrl 포트 범위 오류: {base_url}"));
        }
    }
    let host = host.to_lowercase();
    for label in host.split('.') {
        let placeholder = label.starts_with('{') && label.ends_with('}') && label.len() > 2;
        if placeholder {
            continue;
        }
        if label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(format!("baseUrl 호스트 라벨 오류({label}): {base_url}"));
        }
    }
    Ok(host)
}

fn str_field<'a>(obj: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

fn check_enum(
    errors: &mut Vec<String>,
    id: &str,
    obj: &serde_json::Map<String, Value>,
    key: &str,
    allowed: &[&str],
) {
    match str_field(obj, key) {
        Some(v) if allowed.contains(&v) => {}
        Some(v) => errors.push(format!("{id}: {key}={v:?}는 허용값 {allowed:?} 밖")),
        None => errors.push(format!("{id}: {key}는 문자열이어야 함")),
    }
}

fn check_string_list(
    errors: &mut Vec<String>,
    id: &str,
    obj: &serde_json::Map<String, Value>,
    key: &str,
    allowed: Option<&[&str]>,
    min_items: usize,
    unique: bool,
) -> Vec<String> {
    let Some(arr) = obj.get(key).and_then(Value::as_array) else {
        errors.push(format!("{id}: {key}는 배열이어야 함"));
        return Vec::new();
    };
    if arr.len() < min_items {
        errors.push(format!("{id}: {key}는 최소 {min_items}개 필요"));
    }
    let mut out = Vec::new();
    for item in arr {
        match item.as_str() {
            Some(s) if !s.is_empty() => {
                if let Some(allowed) = allowed {
                    if !allowed.contains(&s) {
                        errors.push(format!("{id}: {key} 항목 {s:?}는 허용값 밖"));
                    }
                }
                if unique && out.iter().any(|x: &String| x == s) {
                    errors.push(format!("{id}: {key} 항목 {s:?} 중복"));
                }
                out.push(s.to_string());
            }
            _ => errors.push(format!("{id}: {key} 항목은 비어 있지 않은 문자열이어야 함")),
        }
    }
    out
}

/// 매니페스트 한 건 검증. 오류 목록을 반환한다(빈 목록 = 통과).
pub fn validate_manifest(m: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(obj) = m.as_object() else {
        return vec!["매니페스트는 JSON 객체여야 함".to_string()];
    };
    let id = str_field(obj, "id").unwrap_or("<id없음>").to_string();

    for key in REQUIRED {
        if !obj.contains_key(*key) {
            errors.push(format!("{id}: 필수 필드 {key} 누락"));
        }
    }
    for key in obj.keys() {
        if !ALLOWED.contains(&key.as_str()) {
            errors.push(format!("{id}: 허용되지 않은 필드 {key}"));
        }
    }
    if let Some(v) = str_field(obj, "manifestVersion") {
        if v != MANIFEST_VERSION {
            errors.push(format!(
                "{id}: manifestVersion={v:?}는 현행 {MANIFEST_VERSION}가 아님"
            ));
        }
    }
    if let Some(v) = str_field(obj, "id") {
        if !is_id_like(v) {
            errors.push(format!("{id}: id 형식 오류(소문자·숫자·하이픈)"));
        }
    }
    if matches!(str_field(obj, "displayName"), Some("")) {
        errors.push(format!("{id}: displayName이 비어 있음"));
    }
    for key in ["note", "resetNote"] {
        if !matches!(str_field(obj, key), Some(s) if !s.is_empty()) {
            errors.push(format!("{id}: {key}는 비어 있지 않은 문자열이어야 함"));
        }
    }
    // auth: {type: api_key|login|none}. login은 자리만 마련한 미지원 값이라
    // 명시 거부한다(조용히 api_key로 취급하지 않는다).
    let auth_type = obj
        .get("auth")
        .and_then(Value::as_object)
        .and_then(|a| a.get("type"))
        .and_then(Value::as_str);
    match auth_type {
        Some("api_key") | Some("none") => {}
        Some("login") => errors.push(format!(
            "{id}: auth.type=login은 아직 지원하지 않음(명시 거부, 자리만 마련)"
        )),
        Some(other) => errors.push(format!("{id}: auth.type={other:?}는 api_key|login|none 밖")),
        None => errors.push(format!("{id}: auth는 {{type: ...}} 객체여야 함")),
    }
    if let Some(auth) = obj.get("auth").and_then(Value::as_object) {
        for key in auth.keys() {
            if key != "type" {
                errors.push(format!("{id}: auth에 허용되지 않은 필드 {key}"));
            }
        }
    }
    check_enum(&mut errors, &id, obj, "executor", EXECUTORS);
    check_enum(&mut errors, &id, obj, "modality", MODALITIES);
    check_enum(&mut errors, &id, obj, "freeTier", FREE_TIERS);
    check_enum(&mut errors, &id, obj, "reset", RESETS);

    if let Some(base) = str_field(obj, "baseUrl") {
        if let Err(e) = host_of(base) {
            errors.push(format!("{id}: {e}"));
        }
    }
    if let Some(key_ref) = str_field(obj, "keyRef") {
        if key_ref != "none" && !is_id_like(key_ref) {
            errors.push(format!("{id}: keyRef 형식 오류: {key_ref:?}"));
        }
    }

    // allOf 조건 규칙 3종
    let free_tier = str_field(obj, "freeTier").unwrap_or("");
    if free_tier == "conditional"
        && obj.get("defaultEnabled").and_then(Value::as_bool) != Some(false)
    {
        errors.push(format!(
            "{id}: conditional 업체는 defaultEnabled=false 필수"
        ));
    }
    if free_tier == "local" && str_field(obj, "keyRef") != Some("none") {
        errors.push(format!("{id}: local 업체는 keyRef=none 필수"));
    }
    if free_tier == "local" && auth_type != Some("none") {
        errors.push(format!("{id}: local 업체는 auth.type=none 필수"));
    }
    if free_tier != "local" && auth_type == Some("none") {
        errors.push(format!(
            "{id}: 로컬 외 업체는 auth.type=none일 수 없음(api_key 필수)"
        ));
    }

    let allow_models = check_string_list(&mut errors, &id, obj, "allowModels", None, 1, false);
    // defaultModel: 정확 허용목록 업체는 허용목록 안의 모델이어야 한다.
    // ollama(로컬 설치 모델 자유)·custom(직접 입력, 빈 값)은 예외다.
    match str_field(obj, "defaultModel") {
        Some(model) => {
            let wildcard = allow_models.iter().any(|m| m == "*");
            if !wildcard
                && free_tier != "conditional"
                && !allow_models.iter().any(|m| m.eq_ignore_ascii_case(model))
            {
                errors.push(format!("{id}: defaultModel {model:?}이 allowModels에 없음"));
            }
            if free_tier == "conditional"
                && !model.is_empty()
                && !allow_models.iter().any(|m| m.eq_ignore_ascii_case(model))
            {
                errors.push(format!("{id}: defaultModel {model:?}이 allowModels에 없음"));
            }
        }
        None => errors.push(format!("{id}: defaultModel은 문자열이어야 함")),
    }
    check_string_list(&mut errors, &id, obj, "denyModelPatterns", None, 0, false);
    let pre_checks = check_string_list(
        &mut errors,
        &id,
        obj,
        "preChecks",
        Some(PRE_CHECKS),
        1,
        true,
    );
    if free_tier != "local" && !pre_checks.iter().any(|c| c == "model-allowlist") {
        errors.push(format!(
            "{id}: 로컬 외 업체는 preChecks에 model-allowlist 필수"
        ));
    }
    check_string_list(&mut errors, &id, obj, "warnings", Some(WARNINGS), 0, true);
    if let Some(urls) = obj.get("sourceUrls") {
        match urls.as_array() {
            Some(arr) => {
                for u in arr {
                    match u.as_str() {
                        Some(s) if s.starts_with("https://") => {}
                        _ => errors.push(format!("{id}: sourceUrls 항목은 https:// URL이어야 함")),
                    }
                }
            }
            None => errors.push(format!("{id}: sourceUrls는 배열이어야 함")),
        }
    }

    // limits: unknown 필수, 수치 필드는 null 또는 0 이상 정수만
    match obj.get("limits").and_then(Value::as_object) {
        Some(limits) => {
            if limits.get("unknown").and_then(Value::as_bool).is_none() {
                errors.push(format!("{id}: limits.unknown(bool) 필수"));
            }
            for key in limits.keys() {
                if key != "unknown" && !LIMIT_NUMBERS.contains(&key.as_str()) {
                    errors.push(format!("{id}: limits에 허용되지 않은 필드 {key}"));
                }
            }
            for key in LIMIT_NUMBERS {
                if let Some(v) = limits.get(*key) {
                    let ok = v.is_null() || v.as_u64().is_some();
                    if !ok {
                        errors.push(format!(
                            "{id}: limits.{key}는 null 또는 0 이상 정수여야 함: {v}"
                        ));
                    }
                }
            }
        }
        None => errors.push(format!("{id}: limits는 객체여야 함")),
    }

    // skillScores: 키는 24분야 enum 안, 값은 0~10
    if let Some(scores) = obj.get("skillScores") {
        match scores.as_object() {
            Some(map) => {
                for (key, value) in map {
                    if !SKILL_FIELDS.contains(&key.as_str()) {
                        errors.push(format!("{id}: skillScores 키 {key:?}는 24분야 코드가 아님"));
                    }
                    match value.as_f64() {
                        Some(n) if (0.0..=10.0).contains(&n) => {}
                        _ => errors.push(format!(
                            "{id}: skillScores[{key}]는 0~10 숫자여야 함: {value}"
                        )),
                    }
                }
            }
            None => errors.push(format!("{id}: skillScores는 객체여야 함")),
        }
    }

    if str_field(obj, "on402") != Some("disable-provider") {
        errors.push(format!("{id}: on402는 disable-provider 고정값"));
    }
    match obj.get("on429").and_then(Value::as_object) {
        Some(on429) => {
            if on429.get("action").and_then(Value::as_str) != Some("cooldown") {
                errors.push(format!("{id}: on429.action은 cooldown 고정값"));
            }
            match on429.get("seconds").and_then(Value::as_u64) {
                Some(s) if s <= 3600 => {}
                _ => errors.push(format!("{id}: on429.seconds는 0~3600 정수여야 함")),
            }
            for key in on429.keys() {
                if key != "action" && key != "seconds" {
                    errors.push(format!("{id}: on429에 허용되지 않은 필드 {key}"));
                }
            }
        }
        None => errors.push(format!("{id}: on429는 객체여야 함")),
    }

    // verifiedAt: YYYY-MM-DD 형태와 월/일 범위
    if let Some(date) = str_field(obj, "verifiedAt") {
        let parts: Vec<&str> = date.split('-').collect();
        let valid = parts.len() == 3
            && parts[0].len() == 4
            && parts[0].chars().all(|c| c.is_ascii_digit())
            && parts[1].parse::<u32>().is_ok_and(|m| (1..=12).contains(&m))
            && parts[2].parse::<u32>().is_ok_and(|d| (1..=31).contains(&d));
        if !valid {
            errors.push(format!("{id}: verifiedAt 날짜 형식 오류: {date:?}"));
        }
    }
    errors
}

/// 배열 전체 검증(개별 규칙 + id 중복).
pub fn validate_all(manifests: &[Value]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for m in manifests {
        errors.extend(validate_manifest(m));
        if let Some(id) = m.get("id").and_then(Value::as_str) {
            if seen.iter().any(|x| x == id) {
                errors.push(format!("{id}: id 중복"));
            }
            seen.push(id.to_string());
        }
    }
    errors
}

/// JSON 문자열 파싱 + 전체 검증. 성공 시 매니페스트 배열을 돌려준다.
pub fn parse_manifests(json: &str) -> Result<Vec<Value>, Vec<String>> {
    let value: Value =
        serde_json::from_str(json).map_err(|e| vec![format!("JSON 파싱 실패: {e}")])?;
    let Some(arr) = value.as_array() else {
        return Err(vec![
            "최상위는 매니페스트 객체의 JSON 배열이어야 함".to_string()
        ]);
    };
    if arr.is_empty() {
        return Err(vec!["매니페스트 배열이 비어 있음".to_string()]);
    }
    let errors = validate_all(arr);
    if errors.is_empty() {
        Ok(arr.clone())
    } else {
        Err(errors)
    }
}

/// 번들 매니페스트 로드.
pub fn bundled_manifests() -> Result<Vec<Value>, Vec<String>> {
    parse_manifests(MANIFEST_JSON)
}

/// JSON 문자열을 타입 구조체로 파싱한다. Value 검증(validate_all)을 먼저
/// 통과해야 하며, 타입 파싱 실패도 오류 목록으로 돌려준다.
pub fn parse_typed(json: &str) -> Result<Vec<Manifest>, Vec<String>> {
    parse_manifests(json)?;
    serde_json::from_str::<Vec<Manifest>>(json)
        .map_err(|e| vec![format!("타입 구조체 파싱 실패: {e}")])
}

/// 번들 매니페스트 타입 파싱(검증 포함).
pub fn bundled_typed() -> Result<Vec<Manifest>, Vec<String>> {
    parse_typed(MANIFEST_JSON)
}

struct Cache {
    /// 검증 실패 시에도 도출 재료로 쓰는 관대한 타입 파싱 결과.
    /// JSON 자체가 깨졌으면 빈 목록이다(providers.rs 안전 폴백 표 사용).
    typed: Vec<Manifest>,
    errors: Vec<String>,
}

static CACHE: OnceLock<Cache> = OnceLock::new();

fn cache() -> &'static Cache {
    CACHE.get_or_init(|| Cache {
        typed: serde_json::from_str::<Vec<Manifest>>(MANIFEST_JSON).unwrap_or_default(),
        errors: parse_manifests(MANIFEST_JSON).err().unwrap_or_default(),
    })
}

/// 번들 매니페스트 타입 목록(캐시). 검증 실패 시에도 파싱 가능한 만큼은
/// 돌려주므로 업체 표·한도 도출이 빈 목록으로 무너지지 않는다.
pub fn typed_cached() -> &'static [Manifest] {
    &cache().typed
}

/// 번들 매니페스트 검증 오류(빈 목록 = 통과). 폴백 경고 문구 재료다.
pub fn bundled_validation_errors() -> &'static [String] {
    &cache().errors
}

/// 업체 id로 타입 매니페스트 한 건 조회.
pub fn typed_for(provider_id: &str) -> Option<&'static Manifest> {
    typed_cached().iter().find(|m| m.id == provider_id)
}

/// 24분야 강점 점수(0~10). 없는 분야·점수 없음은 None이다.
/// 9축 강점표(providers::Skills/strength) 제거 준비용 조회 API다.
pub fn skill_score(m: &Manifest, field: &str) -> Option<f64> {
    if !SKILL_FIELDS.contains(&field) {
        return None;
    }
    m.skill_scores.get(field).copied()
}

/// 매니페스트 한 건의 limits를 한도 사전검사 구조로 변환한다.
/// null인 항목은 None(검사 제외). monthlyCalls는 월간 요청 수,
/// tpd는 일일 토큰, neuronsPerDay는 표시·경고용(차단 안 함)이다.
/// 월간 토큰 한도는 매니페스트에 없어 None이다.
pub fn quota_limits(m: &Value) -> crate::quota::QuotaLimits {
    let get = |key: &str| {
        m.get("limits")
            .and_then(|l| l.get(key))
            .and_then(Value::as_u64)
    };
    crate::quota::QuotaLimits {
        rpm: get("rpm"),
        rpd: get("rpd"),
        tpm: get("tpm"),
        tpd: get("tpd"),
        neurons_per_day: get("neuronsPerDay"),
        monthly_requests: get("monthlyCalls"),
        monthly_tokens: None,
    }
}

/// 타입 매니페스트 한 건의 limits를 한도 사전검사 구조로 변환한다.
pub fn quota_limits_typed(m: &Manifest) -> crate::quota::QuotaLimits {
    crate::quota::QuotaLimits {
        rpm: m.limits.rpm,
        rpd: m.limits.rpd,
        tpm: m.limits.tpm,
        tpd: m.limits.tpd,
        neurons_per_day: m.limits.neurons_per_day,
        monthly_requests: m.limits.monthly_calls,
        monthly_tokens: None,
    }
}

/// 매니페스트 폴백(검증 실패·빈 목록)에서도 유지하는 보수 한도.
/// 원본이 매니페스트 하나로 단일화됐으므로, 검증에 실패해도 타입 파싱이
/// 되는 한 매니페스트 한도를 그대로 쓴다(사전검사가 사라져 무제한이 되는
/// 일이 없다). JSON 자체가 깨져 업체를 못 찾으면 빈 한도가 아니라 보수
/// 상한(분당 10회·하루 20회·월 1,000회, 로컬 제외)을 적용한다.
/// unknown 업체 자체 상한은 service가 따로 얹는다.
pub fn fallback_quota_limits(provider_id: &str) -> crate::quota::QuotaLimits {
    if let Some(m) = typed_for(provider_id) {
        return quota_limits_typed(m);
    }
    if provider_id == "ollama" {
        return crate::quota::QuotaLimits::default();
    }
    crate::quota::QuotaLimits {
        rpm: Some(10),
        rpd: Some(20),
        monthly_requests: Some(1000),
        ..crate::quota::QuotaLimits::default()
    }
}

/// 매니페스트 on429 쿨다운 초. 없으면 기본 60초.
pub fn on429_seconds(m: &Value) -> i64 {
    m.get("on429")
        .and_then(|o| o.get("seconds"))
        .and_then(Value::as_u64)
        .and_then(|v| i64::try_from(v).ok())
        .unwrap_or(60)
}

/// 매니페스트 warnings 코드 목록(업체 화면 표시용).
pub fn warnings(m: &Value) -> Vec<String> {
    m.get("warnings")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 매니페스트 reset 표기(utc-midnight/pacific-midnight/monthly/none).
pub fn reset_kind(m: &Value) -> &str {
    m.get("reset").and_then(Value::as_str).unwrap_or("none")
}

/// limits.unknown 여부(한도 미공개 업체).
pub fn limits_unknown(m: &Value) -> bool {
    m.get("limits")
        .and_then(|l| l.get("unknown"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// 코드 내 업체표 한 줄(providers.rs ProviderDef의 대조용 투영).
#[derive(Clone, Copy, Debug)]
pub struct CodeEntry<'a> {
    pub id: &'a str,
    pub display_name: &'a str,
    pub key_url: &'a str,
    pub base_url: &'a str,
    pub conditional: bool,
    pub local: bool,
    /// providers.rs Executor를 매니페스트 표기로 옮긴 값.
    /// ollama는 코드에서 OpenAiCompat이지만 매니페스트에서는 ollama-local이 정식 표기다.
    pub executor: &'a str,
    pub rpd_limit: Option<i64>,
    /// 아래는 타입 매니페스트에서 도출한 limits/on429/reset 기대값이다.
    pub rpm: Option<i64>,
    pub tpm: Option<i64>,
    pub tpd: Option<i64>,
    pub monthly_calls: Option<i64>,
    pub neurons_per_day: Option<i64>,
    pub limits_unknown: bool,
    pub on429_seconds: i64,
    pub reset: &'a str,
}

/// 매니페스트에서 도출된 업체 표(providers::PROVIDERS)를 대조용 형태로
/// 변환한다. 한도·쿨다운·초기화 기대값도 코드 하드코딩 표가 아니라 타입
/// 매니페스트에서 가져온다(원본 단일화). 대조의 실질 게이트는
/// cross_check_against_code의 안전 한계(공식 호스트·허용 모델 상한·명시
/// 차단·auth) 검사다.
pub fn code_entries_from_providers() -> Vec<CodeEntry<'static>> {
    use crate::providers::{Executor, PROVIDERS};
    let to_i64 = |v: Option<u64>| v.and_then(|n| i64::try_from(n).ok());
    PROVIDERS
        .iter()
        .map(|p| {
            let m = typed_for(p.id);
            CodeEntry {
                id: p.id,
                display_name: p.name,
                key_url: p.key_url,
                base_url: p.base_url,
                conditional: p.conditional,
                local: p.local,
                executor: match (p.id, p.executor) {
                    ("ollama", _) => "ollama-local",
                    (_, Executor::OpenAiCompat) => "openai-compat",
                    (_, Executor::CohereChat) => "cohere-chat",
                },
                rpd_limit: p.rpd_limit,
                rpm: to_i64(m.and_then(|m| m.limits.rpm)),
                tpm: to_i64(m.and_then(|m| m.limits.tpm)),
                tpd: to_i64(m.and_then(|m| m.limits.tpd)),
                monthly_calls: to_i64(m.and_then(|m| m.limits.monthly_calls)),
                neurons_per_day: to_i64(m.and_then(|m| m.limits.neurons_per_day)),
                limits_unknown: m.map(|m| m.limits.unknown).unwrap_or(true),
                on429_seconds: m
                    .and_then(|m| i64::try_from(m.on429.seconds).ok())
                    .unwrap_or(60),
                reset: m.map(|m| m.reset.as_str()).unwrap_or("none"),
            }
        })
        .collect()
}

/// 매니페스트와 코드 업체표 대조. 순서·개수·id·이름·키URL·주소·등급·실행기·rpd가
/// 어긋나면 오류 목록으로 돌려준다(빈 목록 = 일치).
/// 예외 2건: cloudflare 주소 자리표시자(계정ID ↔ {accountId}),
/// custom 주소(코드 빈 문자열 ↔ 매니페스트 {host} 자리표시자).
pub fn cross_check_against_code(manifests: &[Value], code: &[CodeEntry]) -> Vec<String> {
    let mut errors = Vec::new();
    if manifests.len() != code.len() {
        errors.push(format!(
            "업체 수 불일치: 매니페스트 {}곳 vs 코드 {}곳",
            manifests.len(),
            code.len()
        ));
    }
    for (m, c) in manifests.iter().zip(code.iter()) {
        let get = |key: &str| m.get(key).and_then(Value::as_str).unwrap_or("");
        if get("id") != c.id {
            errors.push(format!(
                "순서/id 불일치: 매니페스트 {:?} vs 코드 {:?}",
                get("id"),
                c.id
            ));
            continue;
        }
        let id = c.id;
        if get("displayName") != c.display_name {
            errors.push(format!(
                "{id}: displayName 불일치 {:?} vs {:?}",
                get("displayName"),
                c.display_name
            ));
        }
        if get("keyUrl") != c.key_url {
            errors.push(format!(
                "{id}: keyUrl 불일치 {:?} vs {:?}",
                get("keyUrl"),
                c.key_url
            ));
        }
        let manifest_base = get("baseUrl");
        let code_base = c.base_url.replace("계정ID", "{accountId}");
        let base_ok = if id == "custom" {
            code_base.is_empty() && manifest_base == "https://{host}/v1"
        } else {
            manifest_base == code_base
        };
        if !base_ok {
            errors.push(format!(
                "{id}: baseUrl 불일치 {manifest_base:?} vs 코드 {:?}",
                c.base_url
            ));
        }
        let expected_tier = if c.local {
            "local"
        } else if c.conditional {
            "conditional"
        } else {
            "always"
        };
        if get("freeTier") != expected_tier {
            errors.push(format!(
                "{id}: freeTier 불일치 {:?} vs 코드 기준 {expected_tier}",
                get("freeTier")
            ));
        }
        if get("executor") != c.executor {
            errors.push(format!(
                "{id}: executor 불일치 {:?} vs 코드 기준 {:?}",
                get("executor"),
                c.executor
            ));
        }
        if get("modality") != "chat" {
            errors.push(format!(
                "{id}: 현행 업체표는 전부 chat인데 modality={:?}",
                get("modality")
            ));
        }
        let manifest_rpd = m
            .get("limits")
            .and_then(|l| l.get("rpd"))
            .and_then(Value::as_i64);
        if manifest_rpd != c.rpd_limit {
            errors.push(format!(
                "{id}: limits.rpd 불일치 {manifest_rpd:?} vs 코드 rpd_limit {:?}",
                c.rpd_limit
            ));
        }
        // rpm/tpm/tpd/월간/neurons/unknown/on429/reset까지 대조한다.
        let limit_value = |key: &str| {
            m.get("limits")
                .and_then(|l| l.get(key))
                .and_then(Value::as_i64)
        };
        for (key, expected) in [
            ("rpm", c.rpm),
            ("tpm", c.tpm),
            ("tpd", c.tpd),
            ("monthlyCalls", c.monthly_calls),
            ("neuronsPerDay", c.neurons_per_day),
        ] {
            let actual = limit_value(key);
            if actual != expected {
                errors.push(format!(
                    "{id}: limits.{key} 불일치 {actual:?} vs 코드 기대값 {expected:?}"
                ));
            }
        }
        if limits_unknown(m) != c.limits_unknown {
            errors.push(format!(
                "{id}: limits.unknown 불일치 {} vs 코드 기대값 {}",
                limits_unknown(m),
                c.limits_unknown
            ));
        }
        if on429_seconds(m) != c.on429_seconds {
            errors.push(format!(
                "{id}: on429.seconds 불일치 {} vs 코드 기대값 {}",
                on429_seconds(m),
                c.on429_seconds
            ));
        }
        if reset_kind(m) != c.reset {
            errors.push(format!(
                "{id}: reset 불일치 {:?} vs 코드 기대값 {:?}",
                reset_kind(m),
                c.reset
            ));
        }
        // 안전 한계 대조: 매니페스트가 원본이어도 코드에 남은 안전 한계
        // (공식 호스트·허용 모델 상한·명시 차단)를 넘을 수 없다. 매니페스트
        // 수정만으로 유료 모델·임의 호스트가 열리는 경로를 여기서 막는다.
        if let Some(official) = crate::guard::official_host(id) {
            match host_of(manifest_base) {
                Ok(host) if host == official => {}
                Ok(host) => errors.push(format!(
                    "{id}: baseUrl 호스트 {host:?}가 공식 호스트 {official:?}와 다름(안전 한계 위반)"
                )),
                Err(e) => errors.push(format!("{id}: {e}")),
            }
        }
        let allow: Vec<String> = m
            .get("allowModels")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.to_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        for model in &allow {
            if crate::guard::EXPLICIT_DENY.contains(&model.as_str()) {
                errors.push(format!(
                    "{id}: allowModels에 명시 차단 모델 {model:?} 포함(안전 한계 위반)"
                ));
            }
        }
        // 정확 허용목록 업체(openrouter :free 형태·ollama 로컬·custom 직접
        // 입력은 별도 코드 규칙)는 상한 집합 안에 있어야 한다.
        if !matches!(id, "openrouter" | "ollama" | "custom") {
            let ceiling = crate::guard::safety_model_ceiling(id);
            for model in &allow {
                if !ceiling.contains(&model.as_str()) {
                    errors.push(format!(
                        "{id}: allowModels {model:?}가 코드 안전 상한 밖(무료 확인 후 상한과 함께 추가 필요)"
                    ));
                }
            }
        }
    }
    errors
}

#[cfg(test)]
mod tests;
