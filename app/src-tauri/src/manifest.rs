//! 어댑터 매니페스트(providers.manifest.json) 파싱·검증. (설계 02, 스키마 1.2.0)
//!
//! - 업체 정보의 원본은 이 매니페스트다(0.6.0 단일화). 업체 표·허용 모델·
//!   한도·skillScores·안내문(note/resetNote)·기본 모델·인증 방식(auth)은
//!   전부 여기서 도출한다(providers.rs·guard.rs). 다만 안전·과금 판정에
//!   닿는 항목은 코드 정본표(PROVIDER_CANONICAL)와 대조해, 매니페스트
//!   단독 수정으로는 바꿀 수 없게 격리한다(EO2 결함1). 코드에는 그
//!   정본표와 안전 한계(공식 호스트·허용 모델 상한·명시 차단 목록)가 남는다.
//! - 파일 형식: 매니페스트 객체의 JSON 배열. 각 원소가
//!   design/adapter-manifest.schema.json 한 건에 대응한다.
//! - 타입 구조체(Manifest)로 파싱한다. 기존 Value 기반 공개 API는
//!   service.rs 호환을 위해 그대로 유지한다.
//! - 시작 시 번들 매니페스트를 업체별로 파싱·검증해 안전 한계와 대조한다
//!   (analyze_manifests, service::load_manifests). 한 업체의 타입·검증·
//!   안전 한계 실패는 그 업체만 격리 차단하고 나머지 업체는 정상
//!   동작한다(DK2 결함4: 타입 구멍 하나로 전 업체가 차단되던 문제와
//!   실패 종류별 격리 강도 역전 해소). JSON 구조 자체가 깨진 경우에만
//!   전 업체를 차단한다. 격리 업체도 경고·초기화 표기는 코드 폴백표
//!   (fallback_warnings·fallback_reset_kind)로 유지하고, 한도는
//!   fallback_quota_limits가 매니페스트 값(파싱 불가 시 보수 상한)을
//!   유지한다. 로컬(ollama)에는 어떤 폴백 경로에서도 auto-charge-risk를
//!   부여하지 않는다(id 기준 이중 차단, DK2 결함1).
//! - auth.type=login은 미지원 값이다. 스키마 enum에서도 제외했고 검증에서
//!   명시 거부하며, 가드(guard.rs)도 호출을 차단한다(EO2 결함5).
//! - 검증은 serde_json::Value 위에서 스키마 핵심 규칙을 코드로 재현한다.
//!   전체 JSON Schema 엔진은 쓰지 않는다(새 의존성 금지).
//! - 한도값은 여기서 만들지 않는다. 모르는 값은 JSON에 null + denyNote 설명,
//!   limits.unknown=true로 남긴다. 공식 한도 미공개 업체의 보수적 자체
//!   상한은 selfLimits가 단일 원본이며 quota_limits 변환에 반영한다
//!   (정본표 self_limits와 대조해 매니페스트 단독 완화를 격리한다).
//! - verifiedAtKind가 verifiedAt의 의미를 구분한다: official=공식 확인일,
//!   authored=매니페스트 작성 기준일(custom 전용, 공식 확인일 아님).
//!   verifiedAt 규약(EI2 결함5): 확인·작성한 날의 현지 날짜다(한국
//!   시간 작성 시 KST 날짜). UTC 오늘보다 하루 앞선 날짜는 시간대
//!   차이(최대 UTC+14)로 생기는 정상 표기라 허용하고, 이틀 이상
//!   미래만 거부한다. 30일 초과(31일째부터) 시 재확인 경고를 낸다
//!   (verified_at_expired_on이 만료 업체 목록을, verified_at_warnings_on이
//!   경고 문구를 만든다. 진단 로그만이 아니라 manifest_notice 고지와
//!   전역 배너로 화면까지 도달한다, DK2 결함5. 검증 실패 격리와는
//!   별개 채널이라 업체 차단으로 번지지 않는다. 오프라인 목록 산출은
//!   app/tools/check_manifest_freshness.py, 같은 30일 경계).
//! - sourceUrls는 선택 필드다. 현행 번들 11곳 모두 근거 URL이 없어
//!   부재가 정상이며, 공식 URL을 지어내 채우지 않는다. 있을 때만
//!   형식(https·호스트·중복·빈 배열 금지)을 검사한다.
//! - keyRef는 죽은 필드라 제거했다. 실제 키 보관 이름은 업체 id이며
//!   (keys.rs keyring 계정=provider id), 매니페스트에 적지 않는다.
//! - keyUrl은 custom만 빈 문자열이고 그 외(ollama 다운로드 페이지
//!   포함)는 https URL 필수다. selfLimits가 있으면 tpm이 필수이며
//!   null도 거부한다(스키마와 동일, DK2 결함3. 분당 토큰 무차단 금지).
//!   allow/deny는 중복·겹침·패턴 문법을 의미 검사한다(정확 허용 업체의
//!   allow 와일드카드 금지, deny 접미사 패턴이 허용 항목·허용 패턴과
//!   겹치는 경우 포함, DK2 결함2). deny 접미사 패턴은 가드가 런타임에도
//!   적용한다(guard::deny_pattern_matches). deny `*`만은 "허용목록만
//!   통과" 관용구라 겹침·런타임 차단으로 보지 않는다.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;

/// 번들 매니페스트 원문(src-tauri/providers.manifest.json).
pub const MANIFEST_JSON: &str = include_str!("../providers.manifest.json");

pub const MANIFEST_VERSION: &str = "1.2.0";

/// 코드가 아는 업체 id 정본 순서(안전 한계). 매니페스트에 없는 업체는
/// 격리 차단 상태로 목록을 유지하고, 모르는 id 항목은 버리고 경고한다.
/// 업체를 추가할 때는 이 목록·가드 안전 상한·폴백 표를 함께 늘린다.
pub const KNOWN_PROVIDER_IDS: &[&str] = &[
    "gemini",
    "groq",
    "openrouter",
    "cloudflare",
    "nvidia",
    "sambanova",
    "glm",
    "cohere",
    "cerebras",
    "ollama",
    "custom",
];

/// 업체별 정본표(EO2 결함1). 매니페스트가 업체 정보 원본이지만,
/// 아래 항목은 매니페스트 단독 수정으로 바꿀 수 없다: 정본과 다르면
/// 그 업체만 격리 차단한다(analyze_manifests·safety_errors).
/// freeTier 승격(confirm 우회)·local 위장·executor 교체 오호출·
/// keyUrl 교체·과금 배지(warnings) 삭제·baseUrl 경로/포트 교체·
/// 한도 완화를 전부 여기서 막는다. 업체 정보를 정당하게 바꿀 때는
/// 매니페스트와 이 표를 함께 고친다. skillScores(순위 점수)·
/// denyNote(설명)·verifiedAt(확인일)·sourceUrls(근거 URL)는 정본
/// 대상이 아니다(안전·과금 판정에 닿지 않음).
#[derive(Clone, Copy, Debug)]
pub struct ProviderCanonical {
    pub id: &'static str,
    pub display_name: &'static str,
    pub executor: &'static str,
    pub auth: AuthKind,
    pub modality: &'static str,
    pub free_tier: &'static str,
    pub default_enabled: Option<bool>,
    pub note: &'static str,
    pub reset_note: &'static str,
    pub default_model: &'static str,
    pub base_url: &'static str,
    pub key_url: &'static str,
    pub allow_models: &'static [&'static str],
    pub deny_model_patterns: &'static [&'static str],
    /// limits 수치 8종(rpm·rpd·tpm·tpd·monthlyCalls·neuronsPerDay·
    /// tokensPerModel·days).
    pub limits: [Option<u64>; 8],
    pub limits_unknown: bool,
    pub unknown_kind: Option<&'static str>,
    /// selfLimits 수치 7종(rpm·rpd·tpm·tpd·monthlyCalls·
    /// monthlyTokens·cumulativeTokens). None이면 selfLimits 없음.
    pub self_limits: Option<[Option<u64>; 7]>,
    pub reset: &'static str,
    pub pre_checks: &'static [&'static str],
    pub on429_seconds: u64,
    pub warnings: &'static [&'static str],
}

pub const PROVIDER_CANONICAL: &[ProviderCanonical] = &[
    ProviderCanonical {
        id: "gemini",
        display_name: "Google Gemini API",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "always",
        default_enabled: None,
        note: "허용목록 모델(gemini-3.5-flash-lite)만 통과합니다. 조사·요약·글쓰기 강함. 무료 입력은 제품 개선에 쓰일 수 있고, 결제수단 등록 계정은 한도 안에서도 업체 요금제에 따라 과금될 수 있습니다. 공식 한도 미공개라 자체 상한(분당 10회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰)을 적용합니다.",
        reset_note: "태평양 시간 자정(서머타임 반영) 초기화(모델별 한도 미공개). 자체 상한 분당 10회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰, 태평양 자정 경계로 검사하며 초기화 직후부터 전날 사용량은 빠집니다.",
        default_model: "gemini-3.5-flash-lite",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        key_url: "https://aistudio.google.com/apikey",
        allow_models: &["gemini-3.5-flash-lite"],
        deny_model_patterns: &["*"],
        limits: [None, None, None, None, None, None, None, None],
        limits_unknown: true,
        unknown_kind: Some("unpublished"),
        self_limits: Some([Some(10), Some(100), Some(60000), Some(500000), None, Some(2000000), None]),
        reset: "pacific-midnight",
        pre_checks: &["model-allowlist", "sensitive-pattern", "counter-rpm", "counter-rpd", "counter-tpm", "counter-tpd", "counter-monthly"],
        on429_seconds: 60,
        warnings: &["training-use", "human-review-possible", "auto-charge-risk"],
    },
    ProviderCanonical {
        id: "groq",
        display_name: "Groq",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "always",
        default_enabled: None,
        note: "허용목록 모델(openai/gpt-oss-120b)만 통과합니다. 매우 빠름. 코딩·추론 강함. 결제수단 등록 계정은 한도 안에서도 업체 요금제에 따라 과금될 수 있습니다. 표시 한도(분당 10회·하루 100회·분당 8천 토큰·하루 20만 토큰)는 공식 문서 표기가 서로 충돌해 확정값이 아닌 보수값이며, 실제 한도는 Groq 콘솔 Limits 페이지 표시가 기준입니다. 월간 토큰은 자체 상한 월 200만 토큰을 적용합니다.",
        reset_note: "하루 100회 수준(조직 단위), 초기화 시각 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다. 자체 상한 분당 8천 토큰·월 200만 토큰 적용",
        default_model: "openai/gpt-oss-120b",
        base_url: "https://api.groq.com/openai/v1",
        key_url: "https://console.groq.com/keys",
        allow_models: &["openai/gpt-oss-120b"],
        deny_model_patterns: &["*"],
        limits: [Some(10), Some(100), Some(8000), Some(200000), None, None, None, None],
        limits_unknown: false,
        unknown_kind: Some("partial"),
        self_limits: Some([None, None, Some(8000), None, None, Some(2000000), None]),
        reset: "none",
        pre_checks: &["model-allowlist", "counter-rpm", "counter-rpd", "counter-tpm", "counter-tpd", "counter-monthly"],
        on429_seconds: 60,
        warnings: &["auto-charge-risk"],
    },
    ProviderCanonical {
        id: "openrouter",
        display_name: "OpenRouter (무료 표기 모델만)",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "always",
        default_enabled: None,
        note: "무료 표기 모델(openrouter/free 또는 업체/모델:free)만 통과합니다. 공식 한도는 분당 20회·하루 50회 수준입니다. 다만 결제수단 등록 계정은 업체 정책·조건 변경에 따라 과금될 수 있으며, 이 프로그램은 계정 결제 상태를 알 수 없습니다. 토큰 한도는 미공개라 자체 상한(분당 6만 토큰·하루 50만 토큰·월 200만 토큰)을 적용합니다.",
        reset_note: "UTC 자정 초기화, 공식 한도 분당 20회·하루 50회 수준. 토큰은 자체 상한 분당 6만 토큰·하루 50만 토큰·월 200만 토큰 적용",
        default_model: "openrouter/free",
        base_url: "https://openrouter.ai/api/v1",
        key_url: "https://openrouter.ai/settings/keys",
        allow_models: &["openrouter/free", "*:free"],
        deny_model_patterns: &["*"],
        limits: [Some(20), Some(50), None, None, None, None, None, None],
        limits_unknown: false,
        unknown_kind: Some("partial"),
        self_limits: Some([None, None, Some(60000), Some(500000), None, Some(2000000), None]),
        reset: "utc-midnight",
        pre_checks: &["model-allowlist", "counter-rpm", "counter-rpd", "no-paid-fallback-array", "counter-tpm", "counter-tpd", "counter-monthly"],
        on429_seconds: 60,
        warnings: &["free-models-not-for-production", "auto-charge-risk"],
    },
    ProviderCanonical {
        id: "cloudflare",
        display_name: "Cloudflare Workers AI",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "always",
        default_enabled: None,
        note: "허용목록 모델(@cf/openai/gpt-oss-120b)만 통과합니다. 공식 한도는 분당 300회·하루 10,000 Neurons까지 무료 등급이며, 결제수단 등록 계정은 초과분이 과금될 수 있습니다. Neurons 자체는 이 프로그램이 측정하지 못해, 자체 상한(하루 50회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰 프록시)으로 호출을 막습니다. 프록시 상한 안이어도 Neurons 사용량에 따라 무료 등급을 넘을 수 있으니 실제 사용량은 업체 화면에서 확인해 주세요. 주소의 계정ID를 본인 것으로 바꾸세요.",
        reset_note: "UTC 자정 초기화, 공식 한도 분당 300회·하루 10,000 Neurons. Neurons는 측정하지 못하고 자체 상한(하루 50회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰 프록시)으로 차단합니다",
        default_model: "@cf/openai/gpt-oss-120b",
        base_url: "https://api.cloudflare.com/client/v4/accounts/{accountId}/ai/v1",
        key_url: "https://dash.cloudflare.com",
        allow_models: &["@cf/openai/gpt-oss-120b"],
        deny_model_patterns: &["*"],
        limits: [Some(300), None, None, None, None, Some(10000), None, None],
        limits_unknown: false,
        unknown_kind: Some("partial"),
        self_limits: Some([None, Some(50), Some(30000), Some(200000), None, Some(2000000), None]),
        reset: "utc-midnight",
        pre_checks: &["model-allowlist", "counter-rpm", "counter-rpd", "counter-tpm", "counter-tpd", "counter-monthly"],
        on429_seconds: 30,
        warnings: &["auto-charge-risk"],
    },
    ProviderCanonical {
        id: "nvidia",
        display_name: "NVIDIA API Catalog",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "always",
        default_enabled: None,
        note: "허용목록 모델(openai/gpt-oss-120b)만 통과합니다. 프로토타이핑·개인 실험용. 기밀 입력 금지. 결제수단 등록 계정은 정책 변경 시 과금될 수 있습니다. 공식 FAQ 약 분당 40회이나 확정 한도가 아니라 자체 상한(분당 30회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰)을 유지합니다.",
        reset_note: "한도 미공개(실험용). 자체 상한 분당 30회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰 적용, 초기화 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다.",
        default_model: "openai/gpt-oss-120b",
        base_url: "https://integrate.api.nvidia.com/v1",
        key_url: "https://build.nvidia.com",
        allow_models: &["openai/gpt-oss-120b"],
        deny_model_patterns: &["*"],
        limits: [None, None, None, None, None, None, None, None],
        limits_unknown: true,
        unknown_kind: Some("unpublished"),
        self_limits: Some([Some(30), Some(100), Some(60000), Some(500000), None, Some(2000000), None]),
        reset: "none",
        pre_checks: &["model-allowlist", "sensitive-pattern", "counter-rpm", "counter-rpd", "counter-tpm", "counter-tpd", "counter-monthly"],
        on429_seconds: 60,
        warnings: &["experimental-only", "confidential-input-prohibited", "auto-charge-risk"],
    },
    ProviderCanonical {
        id: "sambanova",
        display_name: "SambaNova",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "always",
        default_enabled: None,
        note: "허용목록 모델(gpt-oss-120b, gemma-4-31B-it)만 통과합니다. 공식 한도는 모델별(분당 20회·하루 20회·하루 20만 토큰)이나 이 프로그램은 모델별 수치를 업체 합산으로 보수적으로 적용합니다. 결제수단 등록 계정은 한도 안에서도 업체 요금제에 따라 과금될 수 있습니다. 분당·월간 토큰 한도는 미공개라 자체 상한 분당 6만 토큰·월 200만 토큰을 적용합니다.",
        reset_note: "공식 모델별 한도(분당 20회·하루 20회·하루 20만 토큰)를 업체 합산으로 보수 적용, 초기화 시각 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다. 분당·월간 토큰은 자체 상한 분당 6만 토큰·월 200만 토큰 적용",
        default_model: "gpt-oss-120b",
        base_url: "https://api.sambanova.ai/v1",
        key_url: "https://cloud.sambanova.ai",
        allow_models: &["gpt-oss-120b", "gemma-4-31B-it"],
        deny_model_patterns: &["*"],
        limits: [Some(20), Some(20), None, Some(200000), None, None, None, None],
        limits_unknown: false,
        unknown_kind: Some("partial"),
        self_limits: Some([None, None, Some(60000), None, None, Some(2000000), None]),
        reset: "none",
        pre_checks: &["model-allowlist", "counter-rpm", "counter-rpd", "counter-tpd", "counter-tpm", "counter-monthly"],
        on429_seconds: 60,
        warnings: &["experimental-only", "auto-charge-risk"],
    },
    ProviderCanonical {
        id: "glm",
        display_name: "GLM (Z.ai, 허용 Flash만)",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "always",
        default_enabled: None,
        note: "Flash라고 전부 무료가 아닙니다. 검증된 무료 Flash 정확 모델명(glm-4.7-flash·glm-4.5-flash·glm-4.6v-flash)만 통과하고 유료 glm-5.3-flash는 차단합니다. 결제수단 등록 계정은 한도 초과 시 과금될 수 있습니다. 한국은 사용 금지 지역이 아니어서 가입 가능하나 한국 카드 결제 성공은 미확정입니다. 공식 한도 미공개라 자체 상한(분당 60회·하루 200회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰)을 적용합니다.",
        reset_note: "속도 한도 미확인. 자체 상한 분당 60회·하루 200회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰 적용, 초기화 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다.",
        default_model: "glm-4.7-flash",
        base_url: "https://api.z.ai/api/openai/v1",
        key_url: "https://z.ai/manage-apikey/apikey-list",
        allow_models: &["glm-4.7-flash", "glm-4.5-flash", "glm-4.6v-flash"],
        deny_model_patterns: &["glm-5.3-flash", "*"],
        limits: [None, None, None, None, None, None, None, None],
        limits_unknown: true,
        unknown_kind: Some("unpublished"),
        self_limits: Some([Some(60), Some(200), Some(60000), Some(500000), None, Some(2000000), None]),
        reset: "none",
        pre_checks: &["model-allowlist", "counter-rpm", "counter-rpd", "counter-tpm", "counter-tpd", "counter-monthly"],
        on429_seconds: 60,
        warnings: &["auto-charge-risk", "korea-payment-unverified"],
    },
    ProviderCanonical {
        id: "cohere",
        display_name: "Cohere Trial",
        executor: "cohere-chat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "always",
        default_enabled: None,
        note: "허용목록 모델(command-a-03-2025)만 통과합니다. 공식 한도는 분당 20회·월 1,000회 체험 한도이며 상업 사용 불가. 운영 키·결제수단 등록 계정은 과금될 수 있습니다. Trial 모델이 확대됐으나 정확한 모델ID 미확인 모델은 허용목록에 넣지 않습니다. 일일 횟수·토큰 한도는 미공개라 자체 상한(하루 100회·분당 6만 토큰·하루 20만 토큰·월 200만 토큰)을 적용하고, 하루 자체 상한은 UTC 자정 이후 사용량과 최근 24시간 사용량 중 큰 쪽으로 검사합니다.",
        reset_note: "공식 한도 분당 20회·월 1,000회 체험 한도. 월간은 달력월과 최근 31일 중 큰 사용량으로 검사하고, 자체 상한 하루 100회·분당 6만 토큰·하루 20만 토큰·월 200만 토큰을 적용합니다. 하루 자체 상한은 UTC 자정 이후 사용량과 최근 24시간 사용량 중 큰 쪽으로 검사합니다",
        default_model: "command-a-03-2025",
        base_url: "https://api.cohere.com/v2",
        key_url: "https://dashboard.cohere.com/api-keys",
        allow_models: &["command-a-03-2025"],
        deny_model_patterns: &["*"],
        limits: [Some(20), None, None, None, Some(1000), None, None, None],
        limits_unknown: false,
        unknown_kind: Some("partial"),
        self_limits: Some([None, Some(100), Some(60000), Some(200000), None, Some(2000000), None]),
        reset: "monthly",
        pre_checks: &["model-allowlist", "counter-rpm", "counter-monthly", "counter-rpd", "counter-tpm", "counter-tpd"],
        on429_seconds: 60,
        warnings: &["commercial-use-prohibited", "auto-charge-risk"],
    },
    ProviderCanonical {
        id: "cerebras",
        display_name: "Cerebras 체험 (조건부)",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "conditional",
        default_enabled: Some(false),
        note: "상시 무료 아님. $5 체험·30일·결제수단 필요. 허용목록 모델(gpt-oss-120b)만 통과하며, 체험 만료·한도 초과 시 등록된 결제수단으로 과금될 수 있습니다. 만료일은 자동 검사하지 않으니 체험 만료일을 직접 확인하세요. 공식 한도는 분당 5회·하루 100만 토큰이며, 체험 크레딧 소모를 묶기 위해 자체 상한(하루 200회·분당 12만 토큰·누적 200만 토큰)을 적용합니다. 누적은 이 프로그램에 보관된 사용 기록 합계 기준입니다. 누적 합계는 이 PC에 보관된 사용 기록 기준이라 데이터베이스 삭제·빈 데이터베이스 복원·다른 PC 사용·400일 지난 기록 자동 정리 뒤에는 줄어들거나 초기화될 수 있습니다. 실제 체험 크레딧 잔액은 업체 화면에서 직접 확인해 주세요.",
        reset_note: "체험 크레딧·30일 만료(조건부)(만료일 자동 검사 없음, 직접 확인 필요). 공식 한도 분당 5회·하루 100만 토큰, 자체 상한 하루 200회·분당 12만 토큰·누적 200만 토큰 적용, 초기화 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다",
        default_model: "gpt-oss-120b",
        base_url: "https://api.cerebras.ai/v1",
        key_url: "https://cloud.cerebras.ai",
        allow_models: &["gpt-oss-120b"],
        deny_model_patterns: &["*"],
        limits: [Some(5), None, None, Some(1000000), None, None, None, Some(30)],
        limits_unknown: false,
        unknown_kind: Some("partial"),
        self_limits: Some([None, Some(200), Some(120000), None, None, None, Some(2000000)]),
        reset: "none",
        pre_checks: &["model-allowlist", "counter-rpm", "counter-tpd", "counter-rpd", "counter-tpm", "counter-tokens"],
        on429_seconds: 60,
        warnings: &["payment-method-required", "auto-charge-risk", "expiry-30d"],
    },
    ProviderCanonical {
        id: "ollama",
        display_name: "내 PC Ollama (로컬 실행)",
        executor: "ollama-local",
        auth: AuthKind::None,
        modality: "chat",
        free_tier: "local",
        default_enabled: None,
        note: "내 PC 설치 시 작동. 키는 필요 없습니다. 로컬 설치 모델만 허용하며, 클라우드 모델은 내 PC 주소를 거쳐도 외부 전송·사용량 과금 대상이라 차단합니다. 저장할 때는 이름 패턴(:cloud·-cloud)으로, 호출 직전에는 Ollama의 원격 표시로 확인하므로 별칭으로 바꾼 클라우드 모델은 저장돼도 호출할 때 막습니다.",
        reset_note: "로컬 설치 모델만, 한도 없음(클라우드 모델은 이름 패턴과 호출 직전 원격 표시 확인으로 차단)",
        default_model: "qwen3:8b",
        base_url: "http://127.0.0.1:11434/v1",
        key_url: "https://ollama.com/download",
        allow_models: &["*"],
        deny_model_patterns: &["*:cloud", "*-cloud"],
        limits: [None, None, None, None, None, None, None, None],
        limits_unknown: false,
        unknown_kind: Some("not-applicable"),
        self_limits: None,
        reset: "none",
        pre_checks: &["step-limit"],
        on429_seconds: 0,
        warnings: &["model-license-check", "cloud-model-blocked"],
    },
    ProviderCanonical {
        id: "custom",
        display_name: "기타 OpenAI 호환 API",
        executor: "openai-compat",
        auth: AuthKind::ApiKey,
        modality: "chat",
        free_tier: "conditional",
        default_enabled: Some(false),
        note: "주소와 모델명을 직접 입력하는 확장 칸입니다. 무료 보장 없음. 모델명은 검증된 허용목록 합집합 또는 openrouter/free만 통과하며, 임의 업체/모델:free 표기는 통과하지 않습니다. 자체 상한(분당 10회·하루 100회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰)을 적용합니다.",
        reset_note: "직접 입력한 업체 조건 확인 필요(조건부). 자체 상한 분당 10회·하루 100회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰 적용, 초기화 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다.",
        default_model: "",
        base_url: "https://{host}/v1",
        key_url: "",
        allow_models: &["사용자가 무료 쿼터 확인한 모델만 수동 등록"],
        deny_model_patterns: &["*"],
        limits: [None, None, None, None, None, None, None, None],
        limits_unknown: true,
        unknown_kind: Some("unpublished"),
        self_limits: Some([Some(10), Some(100), Some(30000), Some(200000), None, Some(2000000), None]),
        reset: "none",
        pre_checks: &["model-allowlist", "user-confirmed-free-quota-only", "counter-rpm", "counter-rpd", "counter-tpm", "counter-tpd", "counter-monthly"],
        on429_seconds: 60,
        warnings: &["auto-charge-risk"],
    },
];

/// 업체 id의 정본. 모르는 id는 None이다.
pub fn canonical_for(provider_id: &str) -> Option<&'static ProviderCanonical> {
    PROVIDER_CANONICAL.iter().find(|c| c.id == provider_id)
}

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
    "verifiedAtKind",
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
    "verifiedAtKind",
    "selfLimits",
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

#[derive(Clone, Debug, Default, Deserialize)]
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
    /// unknown의 의미 구분: unpublished(공식 미공개)·not-applicable(해당
    /// 없음, 로컬)·partial(일부만 확인)·none(전부 확인).
    #[serde(default)]
    pub unknown_kind: Option<String>,
}

/// 보수적 자체 상한(공식값 아님). 공식 한도 미공개 업체뿐 아니라
/// 일부 차원(토큰·일일 횟수 등)이 미공개라 무차단 구간이 남는 업체도
/// 빠진 차원만 자체 상한으로 막는다. 매니페스트가 단일 원본이며
/// quota_limits가 공식 한도와 작은 쪽으로 합친다(자체 상한이 공식
/// 한도를 넓히는 일은 없다).
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelfLimits {
    pub rpm: Option<u64>,
    pub rpd: Option<u64>,
    pub tpm: Option<u64>,
    pub tpd: Option<u64>,
    pub monthly_calls: Option<u64>,
    pub monthly_tokens: Option<u64>,
    pub cumulative_tokens: Option<u64>,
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
    pub key_url: String,
    pub free_tier: String,
    #[serde(default)]
    pub default_enabled: Option<bool>,
    pub allow_models: Vec<String>,
    pub deny_model_patterns: Vec<String>,
    #[serde(default)]
    pub deny_note: Option<String>,
    pub limits: Limits,
    #[serde(default)]
    pub self_limits: Option<SelfLimits>,
    pub reset: String,
    pub pre_checks: Vec<String>,
    pub on402: String,
    pub on429: On429,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub source_urls: Option<Vec<String>>,
    pub verified_at: String,
    pub verified_at_kind: String,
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
    "expiry-30d",
    "cloud-model-blocked",
    "korea-payment-unverified",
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

/// 자리표시자 문법 검사(스키마 baseUrl 패턴과 동일, RQ 결함10):
/// `{`로 시작하면 `{영문자[영숫자]*}`로 닫혀야 하고, 짝 없는
/// `}`도 거부한다.
fn placeholders_ok(url: &str) -> bool {
    let mut chars = url.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                match chars.next() {
                    Some(first) if first.is_ascii_alphabetic() => {}
                    _ => return false,
                }
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(ch) if ch.is_ascii_alphanumeric() => {}
                        _ => return false,
                    }
                }
            }
            '}' => return false,
            _ => {}
        }
    }
    true
}

/// 호스트 형식 검사. 자리표시자({accountId}·{host})는 라벨 단위로 허용하고,
/// userinfo(@)·쿼리(?)·프래그먼트(#)·공백·인코딩(%)·빈 라벨·밑줄을 거부한다.
pub fn host_of(base_url: &str) -> Result<String, String> {
    // 앞뒤 공백은 조용히 다듬지 않고 거부한다(스키마 패턴과 동일, EO2 결함5).
    if base_url != base_url.trim() {
        return Err(format!("baseUrl 형식 오류: {base_url:?}"));
    }
    let url = base_url;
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
        // 스키마 포트 패턴([1-9] 시작)과 동일하게 선행 0을 거부한다
        // (RQ 결함10: 0443이 코드만 통과하던 불일치).
        if p.len() > 1 && p.starts_with('0') {
            return Err(format!("baseUrl 포트 선행 0 금지: {base_url}"));
        }
        let n: u32 = p
            .parse()
            .map_err(|_| format!("baseUrl 포트 형식 오류: {base_url}"))?;
        if !(1..=65535).contains(&n) {
            return Err(format!("baseUrl 포트 범위 오류: {base_url}"));
        }
    }
    // 자리표시자는 스키마와 같은 문법({영문자[영숫자]*})만 허용하고
    // 호스트·경로 어디에 있어도 검사한다(RQ 결함10).
    if !placeholders_ok(url) {
        return Err(format!("baseUrl 자리표시자 형식 오류: {base_url}"));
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
            Some(s) if !s.trim().is_empty() => {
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

/// YYYY-MM-DD를 실제 달력 날짜(윤년 포함)로 파싱한다.
fn parse_calendar_date(date: &str) -> Option<(u32, u32, u32)> {
    let parts: Vec<&str> = date.split('-').collect();
    if parts.len() != 3
        || parts[0].len() != 4
        || parts[1].len() != 2
        || parts[2].len() != 2
        || !parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        parts[0].parse::<u32>(),
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
    ) else {
        return None;
    };
    if !(2000..=2100).contains(&year) || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        _ => 28,
    };
    (day <= days_in_month).then_some((year, month, day))
}

/// 달력 날짜를 기준일로부터의 일수(민간 달력 알고리즘)로 바꾼다.
/// verifiedAt 미래 거부·30일 경과 경고의 날짜 차이 계산용이다.
fn days_from_civil(year: u32, month: u32, day: u32) -> i64 {
    let y = if month <= 2 {
        i64::from(year) - 1
    } else {
        i64::from(year)
    };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (i64::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe
}

/// 오늘 날짜(UTC, YYYY-MM-DD). verifiedAt 판정 기준이다(현지 날짜
/// 규약으로 하루 앞선 표기까지 허용, EI2 결함5).
fn today_utc() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

/// verifiedAt 재확인 경고 기준(일). 이 일수를 초과하면 경고한다.
pub const VERIFIED_AT_STALE_DAYS: i64 = 30;

/// https 평문 URL 형식 검사(keyUrl·sourceUrls 공용). 자리표시자·
/// userinfo·프래그먼트·공백·제어문자·역슬래시를 거부하고 호스트
/// 라벨을 검사한다. 쿼리는 sourceUrls만 허용한다(allow_query).
fn check_https_url(url: &str, allow_query: bool) -> Result<(), String> {
    if url.is_empty()
        || url != url.trim()
        || url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\' || c == '{' || c == '}')
    {
        return Err(format!("URL 형식 오류: {url:?}"));
    }
    if url.contains('#') || (!allow_query && url.contains('?')) {
        return Err(format!("URL에 쿼리/프래그먼트 금지: {url}"));
    }
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| format!("URL은 https://로 시작해야 함: {url}"))?;
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('%') {
        return Err(format!("URL 호스트 형식 오류: {url}"));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h, Some(p)),
        _ => (authority, None),
    };
    if let Some(p) = port {
        if p.len() > 1 && p.starts_with('0') {
            return Err(format!("URL 포트 선행 0 금지: {url}"));
        }
        let n: u32 = p
            .parse()
            .map_err(|_| format!("URL 포트 형식 오류: {url}"))?;
        if !(1..=65535).contains(&n) {
            return Err(format!("URL 포트 범위 오류: {url}"));
        }
    }
    if !host.contains('.') {
        return Err(format!("URL 호스트에 도메인 점이 없음: {url}"));
    }
    for label in host.split('.') {
        if label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(format!("URL 호스트 라벨 오류({label}): {url}"));
        }
    }
    Ok(())
}

/// allow/deny 패턴 문법: 정확 이름(와일드카드 없음), `*`(전부),
/// `*:접미사`·`*-접미사`만 허용한다. `a*b`·`**`·빈 접미사는 거부.
fn pattern_grammar_ok(entry: &str) -> bool {
    match entry.matches('*').count() {
        0 => true,
        1 if entry == "*" => true,
        1 => entry.strip_prefix('*').is_some_and(|suffix| {
            (suffix.starts_with(':') || suffix.starts_with('-')) && suffix.len() > 1
        }),
        _ => false,
    }
}

/// allowModels·denyModelPatterns 의미 검사: 대소문자 무시 중복,
/// 정확 차단과 허용의 겹침, 패턴 문법, 공백·제어문자를 잡는다.
/// deny `*`는 "허용목록만 통과" 관용구라 겹침으로 보지 않는다.
/// 정확 허용 업체(패턴형 openrouter·ollama·custom 제외)의 allow에
/// 와일드카드가 있으면 가드가 정확 일치로만 보므로 죽은 허용이 된다.
fn check_allow_deny_semantics(
    errors: &mut Vec<String>,
    id: &str,
    allow: &[String],
    deny: &[String],
) {
    let pattern_provider = matches!(id, "openrouter" | "ollama" | "custom");
    for (key, list) in [("allowModels", allow), ("denyModelPatterns", deny)] {
        let mut seen: Vec<String> = Vec::new();
        for entry in list {
            let lower = entry.to_lowercase();
            if seen.contains(&lower) {
                errors.push(format!("{id}: {key} 항목 {entry:?} 중복(대소문자 무시)"));
            }
            seen.push(lower);
            // 내부 공백은 custom allowModels의 설명 항목만 예외다.
            // custom denyModelPatterns까지 허용하면 스키마(^\S+$)와
            // 어긋난다(RQ 결함10).
            if entry.as_str() != entry.trim()
                || entry.chars().any(|c| c.is_control())
                || (entry.contains(char::is_whitespace)
                    && !(id == "custom" && key == "allowModels"))
            {
                errors.push(format!("{id}: {key} 항목 {entry:?}에 공백/제어문자 금지"));
            }
            if !pattern_grammar_ok(entry) {
                errors.push(format!(
                    "{id}: {key} 패턴 문법 오류 {entry:?}(*, *:접미사, *-접미사, 정확 이름만 허용)"
                ));
            }
        }
    }
    if !pattern_provider {
        for entry in allow {
            if entry.contains('*') {
                errors.push(format!(
                    "{id}: 정확 허용 업체 allowModels에 와일드카드 금지: {entry:?}"
                ));
            }
        }
    }
    let allow_lower: Vec<String> = allow.iter().map(|m| m.to_lowercase()).collect();
    for entry in deny {
        let deny_lower = entry.to_lowercase();
        if !entry.contains('*') && allow_lower.contains(&deny_lower) {
            errors.push(format!(
                "{id}: denyModelPatterns 정확 차단 {entry:?}가 allowModels와 겹침(차단이 우선이라 허용이 죽음)"
            ));
        }
        // deny 접미사 패턴(*:접미사·*-접미사)이 허용 항목이나 허용
        // 패턴과 겹치면 허용이 죽거나 일부가 조용히 막힌다(DK2 결함2).
        // 가드가 런타임에도 이 패턴을 적용하므로 의미 검사에서 먼저
        // 잡는다. allow `*`(ollama 로컬 자유)에 대한 접미사 차단은
        // 클라우드 모델 같은 예외 차단이라 겹침으로 보지 않고, deny
        // `*`는 "허용목록만 통과" 관용구라 역시 제외한다.
        let Some(deny_suffix) = deny_lower.strip_prefix('*').filter(|s| s.len() > 1) else {
            continue;
        };
        for allowed in &allow_lower {
            let overlap = if allowed == "*" {
                false
            } else if let Some(allow_suffix) = allowed.strip_prefix('*').filter(|s| s.len() > 1) {
                // 접미사 패턴끼리는 한쪽 접미사가 다른 쪽 접미사로
                // 끝날 때 겹치는 모델명이 존재한다.
                allow_suffix.ends_with(deny_suffix) || deny_suffix.ends_with(allow_suffix)
            } else {
                allowed.ends_with(deny_suffix)
            };
            if overlap {
                errors.push(format!(
                    "{id}: denyModelPatterns 패턴 {entry:?}가 allowModels {allowed:?}와 겹침(차단이 우선이라 허용이 죽음)"
                ));
            }
        }
    }
}

/// 매니페스트 한 건 검증. 오류 목록을 반환한다(빈 목록 = 통과).
/// verifiedAt 미래 판정은 오늘(UTC)+1일 기준이다(현지 날짜 규약).
pub fn validate_manifest(m: &Value) -> Vec<String> {
    validate_manifest_on(m, &today_utc())
}

/// 기준일(today, YYYY-MM-DD)을 주입하는 검증 본체.
fn validate_manifest_on(m: &Value, today: &str) -> Vec<String> {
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
    // 타입 구멍(DK2 결함4): 문자열이어야 할 필드에 숫자·bool이 들어오면
    // 타입 구조체 파싱만 실패해 원인이 흐려지므로 검증에서 명시 거부한다.
    match str_field(obj, "manifestVersion") {
        Some(v) if v == MANIFEST_VERSION => {}
        Some(v) => errors.push(format!(
            "{id}: manifestVersion={v:?}는 현행 {MANIFEST_VERSION}가 아님"
        )),
        None => errors.push(format!("{id}: manifestVersion은 문자열이어야 함")),
    }
    match str_field(obj, "id") {
        Some(v) if is_id_like(v) => {}
        _ => errors.push(format!("{id}: id 형식 오류(소문자·숫자·하이픈 문자열)")),
    }
    // 공백문자열은 빈 카드로 표시되므로 비어 있는 값과 같이 거부한다
    // (스키마 pattern \S와 동일, EO2 결함5).
    if !matches!(str_field(obj, "displayName"), Some(s) if !s.trim().is_empty()) {
        errors.push(format!(
            "{id}: displayName은 비어 있지 않은 문자열이어야 함"
        ));
    }
    if obj.contains_key("denyNote")
        && !matches!(str_field(obj, "denyNote"), Some(s) if !s.trim().is_empty())
    {
        errors.push(format!("{id}: denyNote는 비어 있지 않은 문자열이어야 함"));
    }
    if let Some(v) = obj.get("defaultEnabled") {
        if v.as_bool().is_none() {
            errors.push(format!("{id}: defaultEnabled는 bool이어야 함"));
        }
    }
    if obj.contains_key("selfLimits") && !obj.get("selfLimits").is_some_and(Value::is_object) {
        errors.push(format!("{id}: selfLimits는 객체여야 함"));
    }
    for key in ["note", "resetNote"] {
        if !matches!(str_field(obj, key), Some(s) if !s.trim().is_empty()) {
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

    match str_field(obj, "baseUrl") {
        Some(base) => {
            if let Err(e) = host_of(base) {
                errors.push(format!("{id}: {e}"));
            }
        }
        None => errors.push(format!("{id}: baseUrl은 문자열이어야 함")),
    }
    // keyUrl: custom만 빈 문자열(공식 키 발급 페이지가 없음)이고,
    // 그 외 업체는 ollama(다운로드 페이지) 포함 https URL 필수다.
    match str_field(obj, "keyUrl") {
        Some("") if id == "custom" => {}
        Some("") => errors.push(format!(
            "{id}: keyUrl은 custom만 빈 문자열 허용(그 외 https 필수)"
        )),
        Some(_) if id == "custom" => errors.push(format!(
            "{id}: custom keyUrl은 빈 문자열이어야 함(공식 발급 페이지 없음)"
        )),
        Some(url) => {
            if let Err(e) = check_https_url(url, false) {
                errors.push(format!("{id}: keyUrl {e}"));
            }
        }
        None => errors.push(format!("{id}: keyUrl은 문자열이어야 함")),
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
            // 공백 포함·공백뿐인 모델명과 custom 외 빈 값은 스키마와
            // 같이 거부한다(RQ 결함10: ollama 와일드카드·조건부 빈
            // 값이 코드만 통과하던 불일치).
            if model.contains(char::is_whitespace) || model.chars().any(|c| c.is_control()) {
                errors.push(format!("{id}: defaultModel {model:?}에 공백/제어문자 금지"));
            }
            if model.is_empty() && id != "custom" {
                errors.push(format!("{id}: defaultModel 빈 값은 custom만 허용"));
            }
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
    let deny_patterns =
        check_string_list(&mut errors, &id, obj, "denyModelPatterns", None, 0, false);
    check_allow_deny_semantics(&mut errors, &id, &allow_models, &deny_patterns);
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
    // 만료일 검사는 구현이 없다. 구현한 것처럼 선언(expiry-not-passed)하면
    // 거짓 방어가 되므로 명시 거부한다. 만료는 경고 코드+직접 확인으로만 알린다.
    if pre_checks.iter().any(|c| c == "expiry-not-passed") {
        errors.push(format!(
            "{id}: expiry-not-passed는 만료 검사가 미구현이라 선언 금지(경고 코드로만 표시)"
        ));
    }
    let warnings = check_string_list(&mut errors, &id, obj, "warnings", Some(WARNINGS), 0, true);
    // 로컬 업체는 API 과금이 없다(클라우드 모델은 가드가 차단). 자동 과금
    // 위험 경고를 붙이면 전 업체 동일 경고가 돼 구분이 사라진다.
    if free_tier == "local" && warnings.iter().any(|w| w == "auto-charge-risk") {
        errors.push(format!(
            "{id}: local 업체에 auto-charge-risk 경고 금지(클라우드 차단은 cloud-model-blocked로 표시)"
        ));
    }
    // sourceUrls는 선택 필드다(현행 번들 전부 부재, 근거 URL을 지어내
    // 채우지 않는다). 있을 때는 빈 배열·중복·형식 오류를 거부한다.
    if let Some(urls) = obj.get("sourceUrls") {
        match urls.as_array() {
            Some(arr) => {
                if arr.is_empty() {
                    errors.push(format!(
                        "{id}: sourceUrls 빈 배열 금지(근거가 없으면 필드 자체를 생략)"
                    ));
                }
                let mut seen: Vec<String> = Vec::new();
                for u in arr {
                    match u.as_str() {
                        Some(url) => {
                            if let Err(e) = check_https_url(url, true) {
                                errors.push(format!("{id}: sourceUrls {e}"));
                            }
                            let lower = url.to_lowercase();
                            if seen.contains(&lower) {
                                errors.push(format!("{id}: sourceUrls 항목 {url:?} 중복"));
                            }
                            seen.push(lower);
                        }
                        None => errors.push(format!(
                            "{id}: sourceUrls 항목은 https:// URL 문자열이어야 함"
                        )),
                    }
                }
            }
            None => errors.push(format!("{id}: sourceUrls는 배열이어야 함")),
        }
    }

    // limits: unknown 필수, 수치 필드는 null 또는 0 이상 정수만.
    // unknownKind로 null의 의미를 구분하고 수치·자체 상한·사전검사와 대조한다.
    match obj.get("limits").and_then(Value::as_object) {
        Some(limits) => {
            let unknown = limits.get("unknown").and_then(Value::as_bool);
            if unknown.is_none() {
                errors.push(format!("{id}: limits.unknown(bool) 필수"));
            }
            for key in limits.keys() {
                if key != "unknown"
                    && key != "unknownKind"
                    && !LIMIT_NUMBERS.contains(&key.as_str())
                {
                    errors.push(format!("{id}: limits에 허용되지 않은 필드 {key}"));
                }
            }
            let mut numeric = 0usize;
            let mut nulls = 0usize;
            for key in LIMIT_NUMBERS {
                match limits.get(*key) {
                    Some(v) if v.is_null() => nulls += 1,
                    Some(v) if v.as_u64().is_some() => numeric += 1,
                    Some(v) => errors.push(format!(
                        "{id}: limits.{key}는 null 또는 0 이상 정수여야 함: {v}"
                    )),
                    None => nulls += 1,
                }
            }
            let unknown_kind = limits.get("unknownKind").and_then(Value::as_str);
            let expected_kind = if unknown == Some(true) {
                Some("unpublished")
            } else if numeric == 0 {
                Some("not-applicable")
            } else if nulls > 0 {
                Some("partial")
            } else {
                Some("none")
            };
            if unknown_kind != expected_kind {
                errors.push(format!(
                    "{id}: limits.unknownKind={unknown_kind:?}는 수치 구성 기준 {expected_kind:?}와 다름"
                ));
            }
            if unknown == Some(true) && numeric > 0 {
                errors.push(format!(
                    "{id}: limits.unknown=true인데 공식 수치 {numeric}개가 있음(자체 상한은 selfLimits로 분리)"
                ));
            }
            if unknown_kind == Some("not-applicable") && free_tier != "local" {
                errors.push(format!(
                    "{id}: unknownKind=not-applicable은 local 업체만 가능"
                ));
            }
            // 체험 기간(days)이 있으면 만료 경고 코드가 필수다. 만료 검사는
            // 미구현이므로 경고+직접 확인 안내가 유일한 방어다.
            if let Some(days) = limits.get("days").and_then(Value::as_u64) {
                let code = format!("expiry-{days}d");
                if !warnings.iter().any(|w| w == &code) {
                    errors.push(format!(
                        "{id}: limits.days={days}인데 만료 경고 {code}가 warnings에 없음"
                    ));
                }
            }
            // Neurons 자체는 측정하지 않으므로 과금 경고가 반드시 함께
            // 있어야 하고, 무차단 구간은 자체 상한(rpd·토큰 프록시)으로 막는다.
            if limits
                .get("neuronsPerDay")
                .and_then(Value::as_u64)
                .is_some()
            {
                if !warnings.iter().any(|w| w == "auto-charge-risk") {
                    errors.push(format!(
                        "{id}: neuronsPerDay는 자체를 측정하지 않으므로 auto-charge-risk 경고 필수"
                    ));
                }
                let self_obj = obj.get("selfLimits").and_then(Value::as_object);
                let has_proxy = self_obj.is_some_and(|sl| {
                    ["rpd", "tpm", "tpd"]
                        .iter()
                        .any(|key| sl.get(*key).and_then(Value::as_u64).is_some())
                });
                if !has_proxy {
                    errors.push(format!(
                        "{id}: neuronsPerDay 업체는 자체 상한(rpd·tpm·tpd 중 하나) 필수"
                    ));
                }
            }
            // 자체 상한(selfLimits): 공식 미공개 업체는 필수, 일부 차원만
            // 미공개(부분 확인) 업체는 빠진 차원을 막는 용도로 허용한다.
            // 로컬 업체는 과금이 없어 자체 상한을 두지 않는다.
            let self_limits = obj.get("selfLimits").and_then(Value::as_object);
            if unknown == Some(true) && self_limits.is_none() {
                errors.push(format!(
                    "{id}: limits.unknown=true 업체는 보수적 자체 상한 selfLimits 필수"
                ));
            }
            // 부분 확인(partial): 공식 수치가 빠진 차원(rpm·rpd·tpm·tpd)은
            // 자체 상한으로 막혀 있어야 한다. selfLimits가 없거나 해당
            // 차원이 비면 그 차원이 무차단으로 남는다(DG2 결함2).
            // 월간 차원(EJ2 결함6): partial·unpublished 업체는 공식
            // 월간 횟수가 없으면 자체 상한(월간 횟수·월간 토큰·누적
            // 토큰 중 하나)으로 월간 차원이 막혀 있어야 한다. 누적
            // 상한은 월간 사용량도 함께 묶으므로 충족으로 본다.
            if matches!(unknown_kind, Some("partial") | Some("unpublished")) {
                let monthly_covered = limits.get("monthlyCalls").and_then(Value::as_u64).is_some()
                    || self_limits.is_some_and(|sl| {
                        ["monthlyCalls", "monthlyTokens", "cumulativeTokens"]
                            .iter()
                            .any(|key| sl.get(*key).and_then(Value::as_u64).is_some())
                    });
                if !monthly_covered {
                    errors.push(format!(
                        "{id}: 월간 차원이 비어 있고 selfLimits 월간·누적 상한도 없어 월간 무차단 구간이 남음"
                    ));
                }
            }
            if unknown_kind == Some("partial") {
                for key in ["rpm", "rpd", "tpm", "tpd"] {
                    if limits.get(key).and_then(Value::as_u64).is_none()
                        && self_limits
                            .and_then(|sl| sl.get(key))
                            .and_then(Value::as_u64)
                            .is_none()
                    {
                        errors.push(format!(
                            "{id}: limits.unknownKind=partial인데 limits.{key}가 비어 있고 selfLimits.{key}도 없어 무차단 차원이 남음"
                        ));
                    }
                }
            }
            if let Some(self_limits) = self_limits {
                if free_tier == "local" {
                    errors.push(format!(
                        "{id}: local 업체는 selfLimits를 둘 수 없음(과금 없음)"
                    ));
                }
                const SELF_LIMIT_CHECKS: [(&str, &str); 7] = [
                    ("rpm", "counter-rpm"),
                    ("rpd", "counter-rpd"),
                    ("tpm", "counter-tpm"),
                    ("tpd", "counter-tpd"),
                    ("monthlyCalls", "counter-monthly"),
                    ("monthlyTokens", "counter-monthly"),
                    ("cumulativeTokens", "counter-tokens"),
                ];
                for key in self_limits.keys() {
                    if !SELF_LIMIT_CHECKS.iter().any(|(k, _)| k == key) {
                        errors.push(format!("{id}: selfLimits에 허용되지 않은 필드 {key}"));
                    }
                }
                let mut numeric = 0usize;
                for (key, check) in SELF_LIMIT_CHECKS {
                    match self_limits.get(key) {
                        None => {}
                        Some(v) if v.is_null() => {}
                        Some(v) if v.as_u64().is_some_and(|n| n > 0) => {
                            numeric += 1;
                            if !pre_checks.iter().any(|c| c == check) {
                                errors.push(format!(
                                    "{id}: selfLimits.{key}가 있는데 preChecks에 {check}가 없음"
                                ));
                            }
                        }
                        _ => errors.push(format!(
                            "{id}: selfLimits.{key}는 null 또는 1 이상 정수여야 함"
                        )),
                    }
                }
                if numeric == 0 {
                    errors.push(format!("{id}: selfLimits에 수치 자체 상한이 하나도 없음"));
                }
                // selfLimits가 있으면 분당 토큰 상한(tpm)이 필수다.
                // 없으면 분당 토큰 차원이 무차단으로 남는다.
                if self_limits.get("tpm").and_then(Value::as_u64).is_none() {
                    errors.push(format!("{id}: selfLimits.tpm 필수(분당 토큰 무차단 금지)"));
                }
                // 공식 미공개 업체는 분당·하루·토큰 차원이 전부 자체
                // 상한으로 막혀 있어야 한다(무차단 구간 금지, tpm은 위에서 검사).
                if unknown == Some(true) {
                    for key in ["rpm", "rpd", "tpd"] {
                        if self_limits.get(key).and_then(Value::as_u64).is_none() {
                            errors.push(format!(
                                "{id}: limits.unknown=true 업체는 selfLimits.{key} 필수"
                            ));
                        }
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

    // verifiedAt: 실제 달력 날짜인지 검증하고(2026-02-31 같은 날짜
    // 거부), 기준일(UTC 오늘)보다 이틀 이상 미래인 확인일은
    // 거부한다. 하루 앞선 날짜는 현지 날짜 규약(KST 등 UTC보다
    // 앞선 시간대에서 자정~09시에 작성하면 UTC 날짜보다 하루
    // 앞섬)으로 생기는 정상 표기라 오탐 거부하지 않는다(EI2 결함5).
    if str_field(obj, "verifiedAt").is_none() {
        errors.push(format!("{id}: verifiedAt은 YYYY-MM-DD 문자열이어야 함"));
    }
    if let Some(date) = str_field(obj, "verifiedAt") {
        match parse_calendar_date(date) {
            Some((y, mo, d)) => {
                if let Some((ty, tm, td)) = parse_calendar_date(today) {
                    if days_from_civil(y, mo, d) > days_from_civil(ty, tm, td) + 1 {
                        errors.push(format!(
                            "{id}: verifiedAt {date}가 기준일 {today}보다 미래임"
                        ));
                    }
                }
            }
            None => errors.push(format!("{id}: verifiedAt 날짜 형식 오류: {date:?}")),
        }
    }
    // verifiedAtKind: custom은 특정 업체가 없어 공식 확인일이 될 수 없다.
    match str_field(obj, "verifiedAtKind") {
        Some("official") if id != "custom" => {}
        Some("authored") if id == "custom" => {}
        Some(other) => errors.push(format!(
            "{id}: verifiedAtKind={other:?} 부적합(custom은 authored, 그 외는 official)"
        )),
        None => errors.push(format!("{id}: verifiedAtKind는 문자열이어야 함")),
    }
    errors
}

/// verifiedAt이 기준일보다 VERIFIED_AT_STALE_DAYS(30일) 초과 지난
/// 만료 업체 목록 (id, verifiedAt, 경과일). 검증 오류가 아니므로
/// 폴백을 일으키지 않는다. 날짜 형식이 깨진 항목은 검증 오류 쪽에서
/// 잡으므로 여기선 건너뛴다.
pub fn verified_at_expired_on(manifests: &[Value], today: &str) -> Vec<(String, String, i64)> {
    let Some((ty, tm, td)) = parse_calendar_date(today) else {
        return Vec::new();
    };
    let today_days = days_from_civil(ty, tm, td);
    let mut expired = Vec::new();
    for m in manifests {
        let id = m.get("id").and_then(Value::as_str).unwrap_or("<id없음>");
        let Some(date) = m.get("verifiedAt").and_then(Value::as_str) else {
            continue;
        };
        let Some((y, mo, d)) = parse_calendar_date(date) else {
            continue;
        };
        let age = today_days - days_from_civil(y, mo, d);
        if age > VERIFIED_AT_STALE_DAYS {
            expired.push((id.to_string(), date.to_string(), age));
        }
    }
    expired
}

/// 만료 업체 목록의 재확인 경고 문구(verified_at_expired_on 기반).
pub fn verified_at_warnings_on(manifests: &[Value], today: &str) -> Vec<String> {
    verified_at_expired_on(manifests, today)
        .into_iter()
        .map(|(id, date, age)| {
            format!(
                "{id}: verifiedAt {date}가 {age}일 지남({VERIFIED_AT_STALE_DAYS}일 초과, 공식 한도·모델 재확인 필요)"
            )
        })
        .collect()
}

/// 번들 매니페스트의 verifiedAt 재확인 경고(오늘 UTC 기준).
pub fn bundled_verified_at_warnings() -> Vec<String> {
    let manifests: Vec<Value> = typed_cached()
        .iter()
        .map(|m| serde_json::json!({"id": m.id, "verifiedAt": m.verified_at}))
        .collect();
    verified_at_warnings_on(&manifests, &today_utc())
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
#[cfg(test)]
pub fn bundled_typed() -> Result<Vec<Manifest>, Vec<String>> {
    parse_typed(MANIFEST_JSON)
}

/// 검증 없이 JSON 배열 원문만 파싱한다(격리 판정 재료).
pub fn parse_raw_manifests(json: &str) -> Result<Vec<Value>, Vec<String>> {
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
    Ok(arr.clone())
}

/// 번들 매니페스트 원문 배열(검증 전).
pub fn bundled_raw_manifests() -> Result<Vec<Value>, Vec<String>> {
    parse_raw_manifests(MANIFEST_JSON)
}

/// 업체별 격리 분석 결과(DK2 결함4). 한 업체의 실패가 전 업체 차단으로
/// 번지지 않게, 실패한 업체 id만 isolated_ids에 모은다. JSON 구조
/// 자체가 깨졌을 때만 global_failure로 전 업체를 차단한다.
#[derive(Clone, Debug, Default)]
pub struct ManifestAnalysis {
    /// 타입 파싱에 성공한 알려진 업체(격리 업체 포함, 한도·표시 도출용).
    pub typed: Vec<Manifest>,
    /// 전체 오류 목록(업체별 오류는 "{id}: " 접두사).
    pub errors: Vec<String>,
    /// 격리 차단할 업체 id(모르는 id·누락 업체 포함).
    pub isolated_ids: Vec<String>,
    /// JSON 구조 파손으로 전 업체 차단이 필요한지.
    pub global_failure: bool,
}

/// 안전 한계 검사(정본표 대조·공식 호스트·명시 차단·허용 모델 상한).
/// cross_check_against_code와 같은 정본 기준을 업체 단위로 적용해,
/// 위반 업체만 격리한다(EO2 결함1·2: cross 전용 오류가 격리로
/// 전파되지 않던 구조 해소. modality!=chat·freeTier 승격·local
/// 위장·executor 교체·keyUrl 교체·warnings 삭제·baseUrl 경로/포트
/// 교체·한도 완화는 전부 여기서 격리된다).
fn safety_errors(m: &Manifest) -> Vec<String> {
    let mut errors = Vec::new();
    let id = m.id.as_str();
    if let Some(c) = canonical_for(id) {
        let mut check = |field: &str, same: bool| {
            if !same {
                errors.push(format!(
                    "{id}: {field}가 코드 정본과 다름(매니페스트 단독 변경은 격리 차단, 정본표와 함께 수정 필요)"
                ));
            }
        };
        check("displayName", m.display_name == c.display_name);
        check("executor", m.executor == c.executor);
        check("auth", m.auth.kind == c.auth);
        check("modality", m.modality == c.modality);
        check("freeTier", m.free_tier == c.free_tier);
        check("defaultEnabled", m.default_enabled == c.default_enabled);
        check("note", m.note == c.note);
        check("resetNote", m.reset_note == c.reset_note);
        check("defaultModel", m.default_model == c.default_model);
        check("baseUrl", m.base_url == c.base_url);
        check("keyUrl", m.key_url == c.key_url);
        check(
            "allowModels",
            m.allow_models
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                == c.allow_models,
        );
        check(
            "denyModelPatterns",
            m.deny_model_patterns
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                == c.deny_model_patterns,
        );
        check(
            "limits",
            [
                m.limits.rpm,
                m.limits.rpd,
                m.limits.tpm,
                m.limits.tpd,
                m.limits.monthly_calls,
                m.limits.neurons_per_day,
                m.limits.tokens_per_model,
                m.limits.days,
            ] == c.limits
                && m.limits.unknown == c.limits_unknown
                && m.limits.unknown_kind.as_deref() == c.unknown_kind,
        );
        check(
            "selfLimits",
            m.self_limits.map(|s| {
                [
                    s.rpm,
                    s.rpd,
                    s.tpm,
                    s.tpd,
                    s.monthly_calls,
                    s.monthly_tokens,
                    s.cumulative_tokens,
                ]
            }) == c.self_limits,
        );
        check("reset", m.reset == c.reset);
        check(
            "preChecks",
            m.pre_checks.iter().map(String::as_str).collect::<Vec<_>>() == c.pre_checks,
        );
        check(
            "on429",
            m.on429.action == "cooldown" && m.on429.seconds == c.on429_seconds,
        );
        check(
            "warnings",
            m.warnings.iter().map(String::as_str).collect::<Vec<_>>() == c.warnings,
        );
    }
    if let Some(official) = crate::guard::official_host(id) {
        match host_of(&m.base_url) {
            Ok(host) if host == official => {}
            Ok(host) => errors.push(format!(
                "{id}: baseUrl 호스트 {host:?}가 공식 호스트 {official:?}와 다름(안전 한계 위반)"
            )),
            Err(e) => errors.push(format!("{id}: {e}")),
        }
    }
    let allow: Vec<String> = m.allow_models.iter().map(|a| a.to_lowercase()).collect();
    for model in &allow {
        if crate::guard::EXPLICIT_DENY.contains(&model.as_str()) {
            errors.push(format!(
                "{id}: allowModels에 명시 차단 모델 {model:?} 포함(안전 한계 위반)"
            ));
        }
    }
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
    if let Some((allow_canonical, deny_canonical)) = crate::guard::manifest_pattern_canonical(id) {
        let allow_refs: Vec<&str> = m.allow_models.iter().map(String::as_str).collect();
        let deny_refs: Vec<&str> = m.deny_model_patterns.iter().map(String::as_str).collect();
        if allow_refs != allow_canonical || deny_refs != deny_canonical {
            errors.push(format!(
                "{id}: 패턴 표기가 코드 판정 정본(guard.rs)과 다름(표기만 바꾸면 판정은 바뀌지 않으므로 함께 수정 필요)"
            ));
        }
    }
    errors
}

/// 매니페스트 JSON을 업체별로 분석한다. 타입 파싱·검증·안전 한계 중
/// 하나라도 실패한 업체, 중복·누락·모르는 id만 격리하고 나머지는
/// 정상으로 둔다.
pub fn analyze_manifests(json: &str) -> ManifestAnalysis {
    let raw = match parse_raw_manifests(json) {
        Ok(raw) => raw,
        Err(errors) => {
            return ManifestAnalysis {
                typed: Vec::new(),
                errors,
                isolated_ids: KNOWN_PROVIDER_IDS.iter().map(|id| id.to_string()).collect(),
                global_failure: true,
            };
        }
    };
    let mut analysis = ManifestAnalysis::default();
    let mut seen: Vec<String> = Vec::new();
    for (index, entry) in raw.iter().enumerate() {
        let Some(id) = entry.get("id").and_then(Value::as_str).map(str::to_string) else {
            analysis.errors.push(format!(
                "매니페스트 {index}번 항목에 문자열 id가 없어 버렸습니다"
            ));
            continue;
        };
        let duplicate = seen.contains(&id);
        seen.push(id.clone());
        let mut entry_errors = validate_manifest(entry);
        if duplicate {
            entry_errors.push(format!("{id}: id 중복"));
        }
        if !KNOWN_PROVIDER_IDS.contains(&id.as_str()) {
            entry_errors.push(format!(
                "{id}: 코드가 모르는 업체 id라 버렸습니다(업체 추가는 코드 안전 한계와 함께 필요)"
            ));
        }
        // 타입 파싱은 업체별로 한다. 한 업체의 타입 구멍이 전 업체
        // 타입 목록을 비우지 않는다(DK2 결함4).
        let typed = match serde_json::from_value::<Manifest>(entry.clone()) {
            Ok(m) => Some(m),
            Err(e) => {
                entry_errors.push(format!("{id}: 타입 구조체 파싱 실패: {e}"));
                None
            }
        };
        if let Some(m) = &typed {
            entry_errors.extend(safety_errors(m));
        }
        if !entry_errors.is_empty() && !analysis.isolated_ids.contains(&id) {
            analysis.isolated_ids.push(id.clone());
        }
        analysis.errors.extend(entry_errors);
        if let Some(m) = typed {
            if KNOWN_PROVIDER_IDS.contains(&id.as_str())
                && !analysis.typed.iter().any(|t| t.id == id)
            {
                analysis.typed.push(m);
            }
        }
    }
    // 순서 정본(EO2 결함2): 알려진 업체 첫 등장 순서가 정본 순서와
    // 다르면 자리가 어긋난 업체만 격리한다. 종전에는 cross 대조
    // 전역 경고만 남고 후보·가드까지 격리가 전파되지 않았다.
    let actual_order: Vec<&str> = {
        let mut order: Vec<&str> = Vec::new();
        for id in &seen {
            if KNOWN_PROVIDER_IDS.contains(&id.as_str()) && !order.contains(&id.as_str()) {
                order.push(id.as_str());
            }
        }
        order
    };
    let expected_order: Vec<&str> = KNOWN_PROVIDER_IDS
        .iter()
        .copied()
        .filter(|id| actual_order.contains(id))
        .collect();
    if actual_order != expected_order {
        for (index, id) in actual_order.iter().enumerate() {
            if expected_order.get(index) != Some(id) {
                analysis.errors.push(format!(
                    "{id}: 매니페스트 순서가 코드 정본 순서와 달라 격리 차단했습니다"
                ));
                if !analysis.isolated_ids.iter().any(|isolated| isolated == id) {
                    analysis.isolated_ids.push(id.to_string());
                }
            }
        }
    }
    for id in KNOWN_PROVIDER_IDS {
        if !seen.iter().any(|seen_id| seen_id == id) {
            analysis.errors.push(format!(
                "{id}: 매니페스트에 업체 항목이 없어 격리 차단했습니다"
            ));
            if !analysis.isolated_ids.iter().any(|isolated| isolated == id) {
                analysis.isolated_ids.push(id.to_string());
            }
        }
    }
    analysis
}

struct Cache {
    analysis: ManifestAnalysis,
}

static CACHE: OnceLock<Cache> = OnceLock::new();

fn cache() -> &'static Cache {
    CACHE.get_or_init(|| Cache {
        analysis: analyze_manifests(MANIFEST_JSON),
    })
}

/// 번들 매니페스트 격리 분석(캐시).
pub fn bundled_analysis() -> &'static ManifestAnalysis {
    &cache().analysis
}

/// 격리 차단된 업체 id 목록(정상 시 빈 목록).
pub fn bundled_isolated_ids() -> &'static [String] {
    &cache().analysis.isolated_ids
}

/// JSON 구조 파손으로 전 업체 차단 중인지.
pub fn bundled_global_failure() -> bool {
    cache().analysis.global_failure
}

/// 해당 업체가 격리 차단 상태인지(가드·후보 판정 공용).
/// 저장된 주소·모델이 있어도 격리 업체는 호출할 수 없다.
pub fn provider_isolated(provider_id: &str) -> bool {
    let analysis = &cache().analysis;
    analysis.global_failure || analysis.isolated_ids.iter().any(|id| id == provider_id)
}

/// 번들 매니페스트 타입 목록(캐시). 검증 실패 시에도 파싱 가능한 만큼은
/// 돌려주므로 업체 표·한도 도출이 빈 목록으로 무너지지 않는다.
pub fn typed_cached() -> &'static [Manifest] {
    &cache().analysis.typed
}

/// 번들 매니페스트 검증 오류(빈 목록 = 통과). 폴백 경고 문구 재료다.
pub fn bundled_validation_errors() -> &'static [String] {
    &cache().analysis.errors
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

/// 공식 한도와 자체 상한 중 작은 쪽(보수적). 한쪽만 있으면 그쪽을 쓴다.
fn capped(official: Option<u64>, self_limit: Option<u64>) -> Option<u64> {
    match (official, self_limit) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// 매니페스트 한 건의 limits를 한도 사전검사 구조로 변환한다.
/// 자체 상한(selfLimits)은 공식 한도와 작은 쪽으로 합쳐져, 공식
/// 미공개 차원의 무차단 구간을 막는다. null인 항목은 None(검사
/// 제외)이며, neuronsPerDay 자체는 표시·경고용이다(차단은 자체
/// 상한 프록시가 한다).
pub fn quota_limits(m: &Value) -> crate::quota::QuotaLimits {
    let get = |key: &str| {
        m.get("limits")
            .and_then(|l| l.get(key))
            .and_then(Value::as_u64)
    };
    let self_get = |key: &str| {
        m.get("selfLimits")
            .and_then(|l| l.get(key))
            .and_then(Value::as_u64)
    };
    crate::quota::QuotaLimits {
        rpm: capped(get("rpm"), self_get("rpm")),
        rpd: capped(get("rpd"), self_get("rpd")),
        tpm: capped(get("tpm"), self_get("tpm")),
        tpd: capped(get("tpd"), self_get("tpd")),
        neurons_per_day: get("neuronsPerDay"),
        monthly_requests: capped(get("monthlyCalls"), self_get("monthlyCalls")),
        monthly_tokens: self_get("monthlyTokens"),
        cumulative_tokens: self_get("cumulativeTokens"),
    }
}

/// 타입 매니페스트 한 건의 limits를 한도 사전검사 구조로 변환한다.
pub fn quota_limits_typed(m: &Manifest) -> crate::quota::QuotaLimits {
    let self_limits = m.self_limits;
    crate::quota::QuotaLimits {
        rpm: capped(m.limits.rpm, self_limits.and_then(|s| s.rpm)),
        rpd: capped(m.limits.rpd, self_limits.and_then(|s| s.rpd)),
        tpm: capped(m.limits.tpm, self_limits.and_then(|s| s.tpm)),
        tpd: capped(m.limits.tpd, self_limits.and_then(|s| s.tpd)),
        neurons_per_day: m.limits.neurons_per_day,
        monthly_requests: capped(
            m.limits.monthly_calls,
            self_limits.and_then(|s| s.monthly_calls),
        ),
        monthly_tokens: self_limits.and_then(|s| s.monthly_tokens),
        cumulative_tokens: self_limits.and_then(|s| s.cumulative_tokens),
    }
}

/// 매니페스트 폴백(검증 실패·빈 목록)에서도 유지하는 보수 한도.
/// 원본이 매니페스트 하나로 단일화됐으므로, 검증에 실패해도 타입 파싱이
/// 되는 한 매니페스트 한도를 그대로 쓴다(사전검사가 사라져 무제한이 되는
/// 일이 없다). JSON 자체가 깨져 업체를 못 찾으면 빈 한도가 아니라 보수
/// 상한(분당 10회·하루 20회·하루 20만 토큰·월 1,000회 등, 로컬 제외)을 적용한다.
/// 자체 상한 원본은 매니페스트 selfLimits이며, service의 별도 표는 없다
/// (EO2 결함6: 죽은 하드코딩 표 삭제).
pub fn fallback_quota_limits(provider_id: &str) -> crate::quota::QuotaLimits {
    // 격리 업체의 변조된 매니페스트 한도를 상속하지 않는다(RQ
    // 결함11). 알려진 업체는 코드 정본표(limits+selfLimits 작은
    // 쪽)로만 도출하므로, 매니페스트 단독 수정으로 quota 표시·
    // 사전검사 한도가 완화되지 않는다.
    if let Some(c) = canonical_for(provider_id) {
        let s = c.self_limits;
        let self_get = |index: usize| s.and_then(|values| values[index]);
        return crate::quota::QuotaLimits {
            rpm: capped(c.limits[0], self_get(0)),
            rpd: capped(c.limits[1], self_get(1)),
            tpm: capped(c.limits[2], self_get(2)),
            tpd: capped(c.limits[3], self_get(3)),
            neurons_per_day: c.limits[5],
            monthly_requests: capped(c.limits[4], self_get(4)),
            monthly_tokens: self_get(5),
            cumulative_tokens: self_get(6),
        };
    }
    if provider_id == "ollama" {
        return crate::quota::QuotaLimits::default();
    }
    // 업체별 보수 상한(EJ2 결함5): 타입 매니페스트에서 업체를 못
    // 찾아도 알려진 보수값보다 완화된 일반 폴백을 표시·사전검사에
    // 쓰지 않는다. Groq 분당 토큰 보수값은 8,000이라 일반 폴백
    // 30,000으로 완화돼 보이면 안 된다(실호출 차단은 격리·가드가
    // 유지하고, 표시는 보수값으로 둔다).
    let tpm_cap = match provider_id {
        "groq" => 8_000,
        _ => 30_000,
    };
    crate::quota::QuotaLimits {
        rpm: Some(10),
        rpd: Some(20),
        tpm: Some(tpm_cap),
        tpd: Some(200_000),
        monthly_requests: Some(1000),
        monthly_tokens: Some(2_000_000),
        cumulative_tokens: Some(2_000_000),
        ..crate::quota::QuotaLimits::default()
    }
}

/// 폴백·격리 시에도 유지하는 업체별 경고 코드(정본표 도출).
/// 매니페스트를 못 읽는 실폴백에서도 경고 표기가 사라지지 않는다.
/// 로컬 ollama에는 auto-charge-risk가 없다(id 기준, DK2 결함1).
/// 모르는 업체는 보수적으로 자동 과금 위험을 표시한다.
pub fn fallback_warnings(provider_id: &str) -> Vec<String> {
    match canonical_for(provider_id) {
        Some(c) => c.warnings.iter().map(|code| code.to_string()).collect(),
        None => vec!["auto-charge-risk".to_string()],
    }
}

/// 폴백·격리 시에도 유지하는 업체별 초기화 표기(정본표 도출).
/// 모르는 업체는 "none"(미확인)으로 둔다.
pub fn fallback_reset_kind(provider_id: &str) -> &'static str {
    canonical_for(provider_id)
        .map(|c| c.reset)
        .unwrap_or("none")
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

/// 코드 정본표 한 줄의 대조용 투영. 기대값은 매니페스트에서 도출하지
/// 않고 정본표(PROVIDER_CANONICAL)에서만 가져온다(EO2 결함1:
/// 매니페스트에서 기대값을 만들던 항진 구조 해소).
#[derive(Clone, Copy, Debug)]
pub struct CodeEntry {
    pub id: &'static str,
    pub canonical: &'static ProviderCanonical,
}

/// 정본표를 대조용 형태로 변환한다. 함수 이름은 기존 호출부
/// (service::load_manifests) 호환을 위해 유지하지만, 업체 표
/// (providers::PROVIDERS)나 타입 매니페스트에서 기대값을 만들지 않는다.
pub fn code_entries_from_providers() -> Vec<CodeEntry> {
    PROVIDER_CANONICAL
        .iter()
        .map(|canonical| CodeEntry {
            id: canonical.id,
            canonical,
        })
        .collect()
}

/// 매니페스트와 코드 정본표 대조. 순서·개수·id와 정본 항목 전부
/// (이름·실행기·auth·modality·등급·안내문·기본 모델·주소·키URL·
/// 허용/차단 목록·한도·자체 상한·초기화·사전검사·on429·경고)가
/// 어긋나면 "{id}: ..." 오류로 돌려준다(빈 목록 = 일치). 오류 접두사가
/// 업체 id라 load_manifests가 그 업체만 격리할 수 있다(EO2 결함2).
/// analyze_manifests의 safety_errors가 같은 정본을 업체 단위로 먼저
/// 격리하므로, 이 대조는 순서·개수까지 보는 2차 게이트다.
pub fn cross_check_against_code(manifests: &[Value], code: &[CodeEntry]) -> Vec<String> {
    let mut errors = Vec::new();
    if manifests.len() != code.len() {
        errors.push(format!(
            "업체 수 불일치: 매니페스트 {}곳 vs 코드 정본 {}곳",
            manifests.len(),
            code.len()
        ));
    }
    for (m, entry) in manifests.iter().zip(code.iter()) {
        let c = entry.canonical;
        let id = c.id;
        let get = |key: &str| m.get(key).and_then(Value::as_str).unwrap_or("");
        if get("id") != id {
            errors.push(format!(
                "{id}: 순서/id 불일치 매니페스트 {:?} vs 코드 정본 {id:?}",
                get("id")
            ));
            continue;
        }
        let mut check_str = |field: &str, actual: &str, expected: &str| {
            if actual != expected {
                errors.push(format!(
                    "{id}: {field}가 코드 정본과 다름 {actual:?} vs {expected:?}"
                ));
            }
        };
        check_str("displayName", get("displayName"), c.display_name);
        check_str("executor", get("executor"), c.executor);
        check_str(
            "auth",
            m.get("auth")
                .and_then(|a| a.get("type"))
                .and_then(Value::as_str)
                .unwrap_or(""),
            match c.auth {
                AuthKind::ApiKey => "api_key",
                AuthKind::Login => "login",
                AuthKind::None => "none",
            },
        );
        check_str("modality", get("modality"), c.modality);
        check_str("freeTier", get("freeTier"), c.free_tier);
        check_str("note", get("note"), c.note);
        check_str("resetNote", get("resetNote"), c.reset_note);
        check_str("defaultModel", get("defaultModel"), c.default_model);
        check_str("baseUrl", get("baseUrl"), c.base_url);
        check_str("keyUrl", get("keyUrl"), c.key_url);
        check_str("reset", get("reset"), c.reset);
        if m.get("defaultEnabled").and_then(Value::as_bool) != c.default_enabled {
            errors.push(format!("{id}: defaultEnabled가 코드 정본과 다름"));
        }
        let list = |key: &str| -> Vec<&str> {
            m.get(key)
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default()
        };
        for (field, actual, expected) in [
            ("allowModels", list("allowModels"), c.allow_models),
            (
                "denyModelPatterns",
                list("denyModelPatterns"),
                c.deny_model_patterns,
            ),
            ("preChecks", list("preChecks"), c.pre_checks),
            ("warnings", list("warnings"), c.warnings),
        ] {
            if actual != expected {
                errors.push(format!(
                    "{id}: {field}가 코드 정본과 다름 {actual:?} vs {expected:?}"
                ));
            }
        }
        let limit_keys = [
            "rpm",
            "rpd",
            "tpm",
            "tpd",
            "monthlyCalls",
            "neuronsPerDay",
            "tokensPerModel",
            "days",
        ];
        for (key, expected) in limit_keys.iter().zip(c.limits.iter()) {
            let actual = m
                .get("limits")
                .and_then(|l| l.get(*key))
                .and_then(Value::as_u64);
            if actual != *expected {
                errors.push(format!(
                    "{id}: limits.{key}가 코드 정본과 다름 {actual:?} vs {expected:?}"
                ));
            }
        }
        if limits_unknown(m) != c.limits_unknown {
            errors.push(format!("{id}: limits.unknown이 코드 정본과 다름"));
        }
        if m.get("limits")
            .and_then(|l| l.get("unknownKind"))
            .and_then(Value::as_str)
            != c.unknown_kind
        {
            errors.push(format!("{id}: limits.unknownKind가 코드 정본과 다름"));
        }
        let self_keys = [
            "rpm",
            "rpd",
            "tpm",
            "tpd",
            "monthlyCalls",
            "monthlyTokens",
            "cumulativeTokens",
        ];
        match (m.get("selfLimits"), c.self_limits) {
            (None, None) => {}
            (Some(actual), Some(expected)) => {
                for (key, expected) in self_keys.iter().zip(expected.iter()) {
                    let actual = actual.get(*key).and_then(Value::as_u64);
                    if actual != *expected {
                        errors.push(format!(
                            "{id}: selfLimits.{key}가 코드 정본과 다름 {actual:?} vs {expected:?}"
                        ));
                    }
                }
            }
            _ => errors.push(format!("{id}: selfLimits 유무가 코드 정본과 다름")),
        }
        if get("on402") != "disable-provider" {
            errors.push(format!("{id}: on402가 고정값 disable-provider와 다름"));
        }
        if m.get("on429")
            .and_then(|o| o.get("action"))
            .and_then(Value::as_str)
            != Some("cooldown")
            || m.get("on429")
                .and_then(|o| o.get("seconds"))
                .and_then(Value::as_u64)
                != Some(c.on429_seconds)
        {
            errors.push(format!("{id}: on429가 코드 정본과 다름"));
        }
        // 안전 한계 대조(정본과 별개 이중 방어): 공식 호스트·명시
        // 차단·허용 모델 상한은 정본표가 바뀌어도 넘을 수 없다.
        if let Some(official) = crate::guard::official_host(id) {
            match host_of(get("baseUrl")) {
                Ok(host) if host == official => {}
                Ok(host) => errors.push(format!(
                    "{id}: baseUrl 호스트 {host:?}가 공식 호스트 {official:?}와 다름(안전 한계 위반)"
                )),
                Err(e) => errors.push(format!("{id}: {e}")),
            }
        }
        let allow: Vec<String> = list("allowModels")
            .iter()
            .map(|s| s.to_lowercase())
            .collect();
        for model in &allow {
            if crate::guard::EXPLICIT_DENY.contains(&model.as_str()) {
                errors.push(format!(
                    "{id}: allowModels에 명시 차단 모델 {model:?} 포함(안전 한계 위반)"
                ));
            }
        }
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
