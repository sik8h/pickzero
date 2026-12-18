//! 업체 표. 원본은 providers.manifest.json 하나다(0.6.0 단일화).
//!
//! - 이름·안내문(note/resetNote)·키 URL·주소·기본 모델·조건부/로컬 등급·
//!   실행기·하루 한도(rpd)·인증 방식(auth)·강점 점수는 전부 매니페스트
//!   타입 구조체(manifest::Manifest)에서 도출한다. 이 파일에 업체별
//!   하드코딩 표는 없다.
//! - 코드에 남는 안전 한계는 guard.rs(공식 호스트·허용 모델 상한·명시
//!   차단)와 아래 폴백 표(매니페스트 파싱 자체가 깨졌을 때 전부 차단
//!   상태로 목록만 유지)뿐이다.
//! - 폴백: 검증 실패 시 빈 목록으로 무너지지 않는다. 파싱 가능한
//!   매니페스트로 표를 만들되 전 업체를 조건부(확인 필수)로 강제하고
//!   경고를 남긴다(fallback_warning). 파싱 자체가 불가능하면 주소·모델이
//!   빈 안전 표를 써서 가드가 전부 차단한다.
//! - 공개 API(PROVIDERS·find·strength·ProviderDef 필드)는 기존 호출부
//!   (service.rs·chat.rs) 호환을 위해 유지한다. PROVIDERS는 정적 배열이
//!   아니라 도출된 표를 가리키는 래퍼지만, 순회·iter·인덱싱은 같다.

use std::ops::Deref;
use std::sync::OnceLock;

use crate::manifest::{self, AuthKind, Manifest};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Executor {
    OpenAiCompat,
    CohereChat,
}

/// 옛 9축 강점. 값은 매니페스트 skillScores(24분야)에서 도출한다.
/// 신규 코드는 skill_score(24분야)를 쓰고, 이 구조체는 호환용으로만 남는다.
#[derive(Clone, Copy, Debug)]
pub struct Skills {
    pub coding: i64,
    pub game: i64,
    pub writing: i64,
    pub research: i64,
    pub summary: i64,
    pub translate: i64,
    pub math: i64,
    pub fast: i64,
    pub general: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct ProviderDef {
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
    pub key_url: &'static str,
    pub base_url: &'static str,
    pub model: &'static str,
    pub conditional: bool,
    pub local: bool,
    pub executor: Executor,
    pub rpd_limit: Option<i64>,
    pub reset_note: &'static str,
    pub skills: Skills,
    /// 인증 방식. Login은 미지원으로 가드가 명시 차단한다.
    pub auth: AuthKind,
}

/// 도출된 업체 표 래퍼. `for def in PROVIDERS`, `PROVIDERS.iter()`,
/// `PROVIDERS.len()`, 인덱싱이 기존 정적 배열과 같은 모양으로 동작한다.
#[derive(Clone, Copy, Debug)]
pub struct ProviderTable;

pub static PROVIDERS: ProviderTable = ProviderTable;

impl Deref for ProviderTable {
    type Target = [ProviderDef];
    fn deref(&self) -> &[ProviderDef] {
        defs()
    }
}

impl IntoIterator for ProviderTable {
    type Item = &'static ProviderDef;
    type IntoIter = std::slice::Iter<'static, ProviderDef>;
    fn into_iter(self) -> Self::IntoIter {
        defs().iter()
    }
}

static DEFS: OnceLock<Vec<ProviderDef>> = OnceLock::new();
static WARNING: OnceLock<Option<String>> = OnceLock::new();

fn defs() -> &'static [ProviderDef] {
    DEFS.get_or_init(build_defs)
}

/// 매니페스트 폴백 경고(정상 시 None). service의 매니페스트 경고와 별개로,
/// 업체 표 도출 단계의 보수 동작을 알린다.
pub fn fallback_warning() -> Option<&'static str> {
    let _ = defs();
    WARNING.get().and_then(|w| w.as_deref())
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

fn skills_from(m: &Manifest) -> Skills {
    let general = manifest::skill_score(m, "general").unwrap_or(5.0);
    let axis = |field: &str| {
        manifest::skill_score(m, field)
            .unwrap_or(general)
            .round()
            .clamp(0.0, 10.0) as i64
    };
    Skills {
        coding: axis("code:generate"),
        game: axis("game:design"),
        writing: axis("writing:blog"),
        research: axis("research:fact"),
        summary: axis("summary:doc"),
        translate: axis("translate"),
        math: axis("math"),
        fast: axis("qa:quick"),
        general: axis("general"),
    }
}

fn def_from_manifest(m: &Manifest, force_conditional: bool) -> ProviderDef {
    // 주소 도출 규칙(안전): {host} 자리표시자(custom)는 사용자 입력 전
    // 호출이 불가능하도록 빈 주소로 두고, {accountId}(cloudflare)는
    // 화면 표시용 자리표시자 "계정ID"로 바꿔 가드가 차단하게 한다.
    let base_url = if m.base_url.contains("{host}") {
        String::new()
    } else {
        m.base_url.replace("{accountId}", "계정ID")
    };
    ProviderDef {
        id: leak(&m.id),
        name: leak(&m.display_name),
        note: leak(&m.note),
        key_url: leak(&m.key_url),
        base_url: leak(&base_url),
        model: leak(&m.default_model),
        conditional: force_conditional
            || m.free_tier == "conditional"
            || m.auth.kind == AuthKind::Login,
        local: m.free_tier == "local",
        executor: if m.executor == "cohere-chat" {
            Executor::CohereChat
        } else {
            Executor::OpenAiCompat
        },
        rpd_limit: m.limits.rpd.and_then(|v| i64::try_from(v).ok()),
        reset_note: leak(&m.reset_note),
        skills: skills_from(m),
        auth: m.auth.kind,
    }
}

/// 매니페스트 파싱 자체가 깨졌을 때의 안전 표. 목록은 유지하되 주소·모델이
/// 비어 있어 가드가 전부 차단하고, 전 업체 조건부다. id·이름만 코드에
/// 남긴다(안전 한계).
fn fallback_defs() -> Vec<ProviderDef> {
    const KNOWN: &[(&str, &str, bool)] = &[
        ("gemini", "Google Gemini API", false),
        ("groq", "Groq", false),
        ("openrouter", "OpenRouter (무료 표기 모델만)", false),
        ("cloudflare", "Cloudflare Workers AI", false),
        ("nvidia", "NVIDIA API Catalog", false),
        ("sambanova", "SambaNova", false),
        ("glm", "GLM (Z.ai, 허용 Flash만)", false),
        ("cohere", "Cohere Trial", false),
        ("cerebras", "Cerebras 체험 (조건부)", false),
        ("ollama", "내 PC Ollama (로컬 실행)", true),
        ("custom", "기타 OpenAI 호환 API", false),
    ];
    KNOWN
        .iter()
        .map(|(id, name, local)| ProviderDef {
            id,
            name,
            note: "업체 정보(매니페스트)를 불러오지 못해 안전 폴백 중입니다. 호출이 차단됩니다.",
            key_url: "",
            base_url: "",
            model: "",
            conditional: true,
            local: *local,
            executor: Executor::OpenAiCompat,
            rpd_limit: None,
            reset_note: "매니페스트 폴백 중이라 한도 정보를 표시할 수 없습니다.",
            skills: Skills {
                coding: 5,
                game: 5,
                writing: 5,
                research: 5,
                summary: 5,
                translate: 5,
                math: 5,
                fast: 5,
                general: 5,
            },
            auth: if *local {
                AuthKind::None
            } else {
                AuthKind::ApiKey
            },
        })
        .collect()
}

fn build_defs() -> Vec<ProviderDef> {
    let typed = manifest::typed_cached();
    let errors = manifest::bundled_validation_errors();
    if typed.is_empty() {
        let warning = format!(
            "업체 정보(매니페스트) 파싱에 실패해 안전 폴백 표로 시작했습니다. 전 업체 호출이 차단됩니다. ({})",
            errors.join("; ")
        );
        eprintln!("FreeAIHub {warning}");
        let _ = WARNING.set(Some(warning));
        return fallback_defs();
    }
    if errors.is_empty() {
        let _ = WARNING.set(None);
        typed.iter().map(|m| def_from_manifest(m, false)).collect()
    } else {
        // 검증 실패: 빈 목록 대신 표를 유지하되 전 업체 조건부로 강제한다.
        let warning = format!(
            "업체 정보(매니페스트) 검증에 실패해 안전 폴백으로 시작했습니다. 전 업체가 조건부로 강제되고 한도는 보수적으로 적용됩니다. ({})",
            errors.join("; ")
        );
        eprintln!("FreeAIHub {warning}");
        let _ = WARNING.set(Some(warning));
        typed.iter().map(|m| def_from_manifest(m, true)).collect()
    }
}

pub fn find(id: &str) -> Option<&'static ProviderDef> {
    defs().iter().find(|p| p.id == id)
}

/// 24분야 강점 점수(0~10) 조회. 모르는 업체·분야·점수 없음은 None.
/// 9축 강점표 제거 준비용 신규 API다.
pub fn skill_score(provider: &str, field: &str) -> Option<f64> {
    manifest::typed_for(provider).and_then(|m| manifest::skill_score(m, field))
}

/// 24분야 코드 -> 강점(0~10). 기존 호출부(chat.rs 순위) 호환용이며,
/// 내부적으로는 skillScores(24분야)를 직접 쓴다(옛 9축 환산·보너스와
/// 전 업체·전 분야 값이 같음을 테스트로 고정한다). 모르는 분야는
/// general 점수로 떨어진다.
pub fn strength(def: &ProviderDef, specialty: &str) -> i64 {
    skill_score(def.id, specialty)
        .or_else(|| skill_score(def.id, "general"))
        .map(|v| v.round().clamp(0.0, 10.0) as i64)
        .unwrap_or(def.skills.general)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eleven_providers_in_contract_order() {
        let ids: Vec<&str> = PROVIDERS.iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            [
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
                "custom"
            ]
        );
        // 순회 모양도 기존 정적 배열과 같다.
        let mut count = 0;
        for _def in PROVIDERS {
            count += 1;
        }
        assert_eq!(count, 11);
        assert_eq!(PROVIDERS.len(), 11);
    }

    #[test]
    fn known_rpd_only() {
        assert_eq!(find("groq").map(|p| p.rpd_limit), Some(Some(100)));
        assert_eq!(find("openrouter").map(|p| p.rpd_limit), Some(Some(50)));
        assert_eq!(find("sambanova").map(|p| p.rpd_limit), Some(Some(20)));
        assert_eq!(find("gemini").map(|p| p.rpd_limit), Some(None));
        assert_eq!(find("cohere").map(|p| p.rpd_limit), Some(None));
    }

    #[test]
    fn defs_derived_from_manifest() {
        // 표의 모든 값이 매니페스트 원본에서 왔는지 대조한다.
        for m in manifest::typed_cached() {
            let def = find(&m.id).unwrap();
            assert_eq!(def.name, m.display_name, "{}", m.id);
            assert_eq!(def.note, m.note, "{}", m.id);
            assert_eq!(def.reset_note, m.reset_note, "{}", m.id);
            assert_eq!(def.key_url, m.key_url, "{}", m.id);
            assert_eq!(def.model, m.default_model, "{}", m.id);
            assert_eq!(def.auth, m.auth.kind, "{}", m.id);
            assert_eq!(def.local, m.free_tier == "local", "{}", m.id);
            assert_eq!(def.conditional, m.free_tier == "conditional", "{}", m.id);
        }
        // 주소 도출 규칙: custom은 빈 주소, cloudflare는 계정ID 자리표시자.
        assert_eq!(find("custom").unwrap().base_url, "");
        assert!(find("cloudflare").unwrap().base_url.contains("계정ID"));
        assert_eq!(find("ollama").unwrap().auth, AuthKind::None);
        assert!(PROVIDERS
            .iter()
            .filter(|p| p.id != "ollama")
            .all(|p| p.auth == AuthKind::ApiKey));
        assert!(fallback_warning().is_none());
    }

    #[test]
    fn skill_score_api_24_fields() {
        assert_eq!(skill_score("gemini", "research:fact"), Some(10.0));
        assert_eq!(skill_score("groq", "qa:quick"), Some(10.0));
        assert_eq!(skill_score("glm", "code:generate"), Some(9.0));
        assert_eq!(skill_score("custom", "general"), Some(5.0));
        assert_eq!(skill_score("없는업체", "general"), None);
        assert_eq!(skill_score("gemini", "없는분야"), None);
        for def in PROVIDERS {
            for field in manifest::SKILL_FIELDS {
                let v = skill_score(def.id, field)
                    .unwrap_or_else(|| panic!("{} {field} 점수 없음", def.id));
                assert!((0.0..=10.0).contains(&v), "{} {field} {v}", def.id);
            }
        }
    }

    #[test]
    fn strength_matches_old_9axis_table() {
        // 옛 9축 환산+보너스 값과 전 업체·전 분야가 같아야 순위 동작이
        // 바뀌지 않는다(표본 + 경계값 고정).
        let cases = [
            ("gemini", "vision:image", 10),
            ("gemini", "game:art-prompt", 10),
            ("gemini", "data:table", 9),
            ("cloudflare", "vision:image", 7),
            ("cohere", "data:table", 7),
            ("groq", "qa:quick", 10),
            ("ollama", "research:fact", 4),
            ("custom", "code:generate", 5),
            ("gemini", "모르는분야", 9), // general로 폴백
        ];
        for (id, field, expected) in cases {
            assert_eq!(strength(find(id).unwrap(), field), expected, "{id} {field}");
        }
        // 9축 구조체도 skillScores에서 도출된다.
        let gemini = find("gemini").unwrap();
        assert_eq!(
            (
                gemini.skills.coding,
                gemini.skills.game,
                gemini.skills.research,
                gemini.skills.fast
            ),
            (8, 9, 10, 7)
        );
    }

    #[test]
    fn fallback_defs_block_everything() {
        // 파싱 불가 폴백 표: 목록은 11곳 유지, 전부 조건부+빈 주소/모델이라
        // 가드(check_model)가 전부 차단한다.
        let defs = fallback_defs();
        assert_eq!(defs.len(), 11);
        for def in &defs {
            assert!(def.conditional, "{}", def.id);
            assert!(
                def.base_url.is_empty() && def.model.is_empty(),
                "{}",
                def.id
            );
            assert!(
                crate::guard::check_call(def, def.base_url, def.model, true).is_err(),
                "{} 폴백 def가 호출 가능하면 안 됨",
                def.id
            );
        }
    }
}
