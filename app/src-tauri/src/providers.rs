//! 업체 표. 원본은 providers.manifest.json 하나다(0.6.0 단일화).
//!
//! - 이름·안내문(note/resetNote)·키 URL·주소·기본 모델·조건부/로컬 등급·
//!   실행기·하루 한도(rpd)·인증 방식(auth)·강점 점수는 전부 매니페스트
//!   타입 구조체(manifest::Manifest)에서 도출한다. 이 파일에 업체별
//!   하드코딩 표는 없다.
//! - 코드에 남는 안전 한계는 guard.rs(공식 호스트·허용 모델 상한·명시
//!   차단)와 manifest::PROVIDER_CANONICAL 정본표뿐이다. 이름·안내문·
//!   등급·실행기·auth·키 URL 표시는 정본표 값을 쓰므로 매니페스트
//!   단독 수정으로 표시가 바뀌지 않는다(EO2 결함1).
//! - 폴백·격리(DK2 결함4·EO2 결함3): 검증 실패 시 빈 목록으로
//!   무너지지 않는다. 실패한 업체만 주소·모델을 비우고 isolated로
//!   표시해 가드가 차단하게 하며, 나머지 업체는 정상 동작한다.
//!   conditional은 정본 freeTier가 conditional인 업체만 참이며
//!   격리와 섞지 않는다. 알 수 없는 executor·freeTier, i64로 변환할
//!   수 없는 거대 rpd도 그 업체만 같은 차단 상태로 격리한다(조용히
//!   기본값·무제한으로 떨어지지 않음). JSON 구조 자체가 깨졌을 때만
//!   주소·모델이 빈 안전 표로 전 업체를 차단한다. 격리 ollama도
//!   로컬 표시·다운로드 링크·한도 없음 안내문은 정본으로 유지한다
//!   (EO2 결함4).
//!   경고(fallback_warning)는 service가 manifest_warning 배너로
//!   화면까지 연결한다.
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
    /// 정본 freeTier=conditional인 업체만 참이다. 격리 여부는
    /// isolated·excluded_kind(manifest_fallback)로 따로 표시하며
    /// conditional에 인코딩하지 않는다(EO2 결함3).
    pub conditional: bool,
    /// 매니페스트 검증·정본 대조 실패로 격리 차단 중인지.
    pub isolated: bool,
    pub local: bool,
    pub executor: Executor,
    pub rpd_limit: Option<i64>,
    pub reset_note: &'static str,
    pub skills: Skills,
    /// 인증 방식. Login은 미지원으로 가드가 명시 차단한다.
    pub auth: AuthKind,
}

impl ProviderDef {
    /// 로컬(키 선택) 업체인지의 단일 정본. id가 ollama인 업체만
    /// 로컬이다(EO2 결함1: 매니페스트 freeTier를 local로 바꿔
    /// 결제 확인·과금 배지를 우회하는 local 위장 차단). 격리 여부는
    /// local에 인코딩하지 않고 isolated·manifest_warning·
    /// excluded_kind로 따로 표시하며, 송신 local도 이 판정을 보낸다.
    pub fn is_local(&self) -> bool {
        self.id == "ollama"
    }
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

fn def_from_manifest(m: &Manifest, validation_failed: bool) -> ProviderDef {
    // 표시·등급·실행기·auth는 정본표 값을 쓴다. 매니페스트가 정본과
    // 다르면 analyze가 이미 격리(validation_failed)하므로, 여기서는
    // 변조된 이름·안내문·등급이 화면·판정에 닿지 않게 정본으로 고정한다.
    let canonical = manifest::canonical_for(&m.id);
    // 알 수 없는 값은 조용히 기본값으로 떨어뜨리지 않는다. executor
    // 오타가 OpenAiCompat으로, freeTier 오타가 비조건부·비로컬로,
    // 거대 rpd가 변환 실패로 None(무제한)이 되면 검증 실패한 업체가
    // 그대로 호출 가능해지므로, 셋 다 차단 상태로 격리한다.
    let executor = match m.executor.as_str() {
        "cohere-chat" => Some(Executor::CohereChat),
        "openai-compat" | "ollama-local" => Some(Executor::OpenAiCompat),
        _ => None,
    };
    let free_tier_known = matches!(m.free_tier.as_str(), "always" | "conditional" | "local");
    // 바깥 None = i64 변환 실패(거대 rpd). 안쪽 None = 한도 없음(정상).
    let rpd_limit: Option<Option<i64>> = match m.limits.rpd {
        None => Some(None),
        Some(v) => i64::try_from(v).ok().map(Some),
    };
    // 차단 상태: 주소·모델을 비워 가드(check_model/check_call)가 전부
    // 막고, isolated로 표시한다. conditional은 정본 등급만 반영하고
    // 격리로 강제하지 않는다(EO2 결함3). 한도는 무제한(None)이
    // 아니라 0으로 둔다.
    let blocked =
        validation_failed || executor.is_none() || !free_tier_known || rpd_limit.is_none();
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
        name: canonical
            .map(|c| c.display_name)
            .unwrap_or_else(|| leak(&m.display_name)),
        note: canonical.map(|c| c.note).unwrap_or_else(|| leak(&m.note)),
        // 차단 상태에서는 검증 실패한 매니페스트의 키 URL을 내보내지
        // 않는다(CP2). 다만 ollama 다운로드 링크는 키 발급 링크가
        // 아니라 로컬 설치 안내라 정본 링크를 유지한다(EO2 결함4).
        key_url: if blocked && m.id != "ollama" {
            ""
        } else {
            canonical
                .map(|c| c.key_url)
                .unwrap_or_else(|| leak(&m.key_url))
        },
        base_url: if blocked { "" } else { leak(&base_url) },
        model: if blocked { "" } else { leak(&m.default_model) },
        conditional: canonical
            .map(|c| c.free_tier == "conditional")
            .unwrap_or(m.free_tier == "conditional"),
        isolated: blocked,
        local: m.id == "ollama",
        // 차단 상태에서는 주소·모델이 비어 실행기에 닿을 수 없으므로
        // 정본 실행기를 자리표시자로 둔다. 변조된 executor를 실행하지 않는다.
        // 정본이 있으면 격리 여부와 무관하게 정본 실행기만 쓴다.
        // 변조된 executor(cohere-chat 등)를 격리 상태에서도 유지하면
        // 차단 해제·재사용 경로에서 오호출로 번질 수 있다(RQ 결함12).
        executor: match canonical.map(|c| c.executor) {
            Some("cohere-chat") => Executor::CohereChat,
            Some(_) => Executor::OpenAiCompat,
            None => executor.unwrap_or(Executor::OpenAiCompat),
        },
        rpd_limit: if blocked {
            Some(0)
        } else {
            rpd_limit.expect("차단 아니면 rpd 변환 성공")
        },
        reset_note: canonical
            .map(|c| c.reset_note)
            .unwrap_or_else(|| leak(&m.reset_note)),
        skills: skills_from(m),
        auth: canonical.map(|c| c.auth).unwrap_or(m.auth.kind),
    }
}

/// 매니페스트 파싱 자체가 깨졌을 때의 안전 표. 목록은 정본표 순서로
/// 유지하되 주소·모델이 비어 있어 가드가 전부 차단한다. 이름·안내문·
/// 등급·auth는 정본표 값을 쓰고, ollama는 다운로드 링크와 한도 없음
/// 안내문을 유지한다(EO2 결함4). conditional은 정본 등급만 반영한다.
fn fallback_def(canonical: &'static manifest::ProviderCanonical) -> ProviderDef {
    ProviderDef {
        id: canonical.id,
        name: canonical.display_name,
        note: canonical.note,
        key_url: if canonical.id == "ollama" {
            canonical.key_url
        } else {
            ""
        },
        base_url: "",
        model: "",
        conditional: canonical.free_tier == "conditional",
        isolated: true,
        local: canonical.id == "ollama",
        executor: match canonical.executor {
            "cohere-chat" => Executor::CohereChat,
            _ => Executor::OpenAiCompat,
        },
        rpd_limit: Some(0),
        reset_note: canonical.reset_note,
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
        auth: canonical.auth,
    }
}

fn fallback_defs() -> Vec<ProviderDef> {
    manifest::PROVIDER_CANONICAL
        .iter()
        .map(fallback_def)
        .collect()
}

/// 업체별 격리 표 도출(순수 함수, 시험 주입용). 알려진 업체 순서로
/// 항상 11곳을 만들며, 격리·누락 업체만 차단 상태로 둔다.
/// global_failure면 전 업체를 차단한다.
fn build_defs_from(
    typed: &[Manifest],
    isolated_ids: &[String],
    global_failure: bool,
) -> Vec<ProviderDef> {
    manifest::PROVIDER_CANONICAL
        .iter()
        .map(|canonical| {
            let manifest = typed.iter().find(|m| m.id == canonical.id);
            let isolated = global_failure
                || manifest.is_none()
                || isolated_ids.iter().any(|isolated| isolated == canonical.id);
            match manifest {
                Some(m) => def_from_manifest(m, isolated),
                None => fallback_def(canonical),
            }
        })
        .collect()
}

fn build_defs() -> Vec<ProviderDef> {
    let analysis = manifest::bundled_analysis();
    let errors = &analysis.errors;
    if analysis.global_failure {
        let warning = format!(
            "업체 정보(매니페스트)를 불러오지 못해 안전 폴백으로 시작했습니다. 전 업체 호출이 차단됩니다. 저장된 키·설정은 지워지지 않았습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요. ({})",
            errors.join("; ")
        );
        crate::diag_log(&format!("PickZero {warning}"));
        let _ = WARNING.set(Some(warning));
        return fallback_defs();
    }
    if analysis.isolated_ids.is_empty() {
        let _ = WARNING.set(None);
    } else {
        // 실패한 업체만 격리한다. 나머지 업체는 정상 사용할 수 있음을
        // 경고 문구에 명시한다(전 업체 차단으로 오인 방지, DK2 결함4).
        let known_isolated: Vec<&str> = manifest::PROVIDER_CANONICAL
            .iter()
            .map(|c| c.id)
            .filter(|id| analysis.isolated_ids.iter().any(|isolated| isolated == id))
            .collect();
        let warning = if known_isolated.is_empty() {
            format!(
                "업체 정보(매니페스트)에 코드가 모르는 항목이 있어 그 항목만 버렸습니다. 알려진 업체는 정상 사용할 수 있습니다. ({})",
                errors.join("; ")
            )
        } else {
            format!(
                "업체 정보(매니페스트) 검증에 실패한 업체만 격리 차단했습니다: {}. 나머지 업체는 정상 사용할 수 있습니다. 격리 업체의 저장된 키·설정은 지워지지 않았습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요. ({})",
                known_isolated.join(", "),
                errors.join("; ")
            )
        };
        crate::diag_log(&format!("PickZero {warning}"));
        let _ = WARNING.set(Some(warning));
    }
    build_defs_from(
        &analysis.typed,
        &analysis.isolated_ids,
        analysis.global_failure,
    )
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
        // 파싱 불가 폴백 표: 목록은 11곳 유지, 전부 격리+빈 주소/모델이라
        // 가드(check_model)가 전부 차단한다. conditional은 정본 등급
        // (cerebras·custom)만 참이며 격리와 섞지 않는다(EO2 결함3).
        let defs = fallback_defs();
        assert_eq!(defs.len(), 11);
        for def in &defs {
            assert!(def.isolated, "{}", def.id);
            assert_eq!(
                def.conditional,
                matches!(def.id, "cerebras" | "custom"),
                "{} conditional은 정본 등급만",
                def.id
            );
            assert!(
                def.base_url.is_empty() && def.model.is_empty(),
                "{}",
                def.id
            );
            // ollama 다운로드 링크만 정본 유지, 나머지는 키 URL을 비운다.
            assert_eq!(
                def.key_url.is_empty(),
                def.id != "ollama",
                "{} key_url",
                def.id
            );
            assert!(
                crate::guard::check_call(def, def.base_url, def.model, true).is_err(),
                "{} 폴백 def가 호출 가능하면 안 됨",
                def.id
            );
        }
    }

    #[test]
    fn fallback_defs_have_zero_rpd_and_canonical_ollama_display() {
        // 폴백 전 업체: 한도 무제한(None)이 아닌 0. 로컬 판정은
        // ollama만 참이며 격리 중에도 다운로드 링크·한도 없음
        // 안내문이 정본으로 남는다(EO2 결함4).
        let defs = fallback_defs();
        assert_eq!(defs.len(), 11);
        for def in &defs {
            assert_eq!(def.rpd_limit, Some(0), "{} 폴백 한도는 0", def.id);
            assert_eq!(def.local, def.id == "ollama", "{} local", def.id);
        }
        let ollama = defs.iter().find(|def| def.id == "ollama").unwrap();
        assert_eq!(ollama.rpd_limit, Some(0));
        assert!(ollama.local && ollama.is_local() && !ollama.conditional);
        assert_eq!(ollama.key_url, "https://ollama.com/download");
        assert!(
            ollama.reset_note.contains("한도 없음"),
            "{}",
            ollama.reset_note
        );
        assert!(
            ollama.note.contains("키는 필요 없습니다"),
            "{}",
            ollama.note
        );
        assert!(defs
            .iter()
            .all(|def| def.is_local() == (def.id == "ollama")));
    }

    /// confirm까지 준 상태에서도 호출 가능한 업체 수.
    fn callable_count(defs: &[ProviderDef]) -> usize {
        defs.iter()
            .filter(|def| crate::guard::check_call(def, def.base_url, def.model, true).is_ok())
            .count()
    }

    /// 번들 매니페스트 전 업체에 같은 변형을 가해 표를 도출한다.
    fn mutated_defs(mut mutate: impl FnMut(&mut Manifest)) -> Vec<ProviderDef> {
        manifest::typed_cached()
            .iter()
            .map(|m| {
                let mut m = m.clone();
                mutate(&mut m);
                def_from_manifest(&m, false)
            })
            .collect()
    }

    fn assert_all_blocked(defs: &[ProviderDef]) {
        assert_eq!(defs.len(), 11);
        for def in defs {
            assert!(def.isolated, "{} 차단 상태는 격리여야 함", def.id);
            assert_eq!(
                def.conditional,
                matches!(def.id, "cerebras" | "custom"),
                "{} conditional은 정본 등급만(EO2 결함3)",
                def.id
            );
            assert_eq!(def.local, def.id == "ollama", "{} local", def.id);
            assert_eq!(
                def.is_local(),
                def.id == "ollama",
                "{} 로컬 판정 정본",
                def.id
            );
            assert!(
                def.base_url.is_empty() && def.model.is_empty(),
                "{} 차단 상태는 주소·모델이 비어야 함",
                def.id
            );
            assert_eq!(
                def.key_url.is_empty(),
                def.id != "ollama",
                "{} 차단 상태 키 URL(ollama 다운로드만 정본 유지)",
                def.id
            );
            assert_eq!(def.rpd_limit, Some(0), "{} 차단 상태 한도는 0", def.id);
        }
        assert_eq!(callable_count(defs), 0, "호출 가능 업체가 있으면 안 됨");
    }

    #[test]
    fn validation_failure_blocks_every_provider() {
        // 대조군: 정상 매니페스트 groq는 호출 가능하다(검사가 항상
        // 실패해서 0곳이 되는 게 아님을 고정).
        let groq = manifest::typed_cached()
            .iter()
            .find(|m| m.id == "groq")
            .unwrap();
        let normal = def_from_manifest(groq, false);
        assert!(
            crate::guard::check_call(&normal, normal.base_url, normal.model, true).is_ok(),
            "정상 groq는 호출 가능해야 함"
        );
        // 검증 오류: 파싱이 돼도 검증 실패한 주소·모델을 쓰지 않는다.
        let defs: Vec<ProviderDef> = manifest::typed_cached()
            .iter()
            .map(|m| def_from_manifest(m, true))
            .collect();
        assert_all_blocked(&defs);
    }

    #[test]
    fn unknown_executor_blocks_every_provider() {
        // executor 오타가 조용히 OpenAiCompat으로 실행되면 안 된다.
        let defs = mutated_defs(|m| m.executor = "openai_compat".to_string());
        assert_all_blocked(&defs);
    }

    #[test]
    fn isolated_executor_uses_canonical_not_tampered_rq12() {
        // 격리 상태에서도 변조된 executor를 유지하지 않는다.
        let defs = mutated_defs(|m| {
            if m.id != "cohere" {
                m.executor = "cohere-chat".to_string();
            }
        });
        for def in &defs {
            let expected = if def.id == "cohere" {
                Executor::CohereChat
            } else {
                Executor::OpenAiCompat
            };
            assert_eq!(def.executor, expected, "{}", def.id);
        }
        let defs = mutated_defs(|m| {
            if m.id == "cohere" {
                m.executor = "openai-compat".to_string();
            }
        });
        let cohere = defs.iter().find(|d| d.id == "cohere").unwrap();
        assert_eq!(cohere.executor, Executor::CohereChat);
    }

    #[test]
    fn unknown_free_tier_blocks_every_provider() {
        // freeTier 오타가 비조건부·비로컬(무확인 호출 가능)로 떨어지면 안 된다.
        let defs = mutated_defs(|m| m.free_tier = "alwayz".to_string());
        assert_all_blocked(&defs);
    }

    #[test]
    fn huge_rpd_blocks_every_provider_not_unlimited() {
        // 거대 rpd가 i64 변환 실패로 None(무제한)이 되면 안 된다.
        let defs = mutated_defs(|m| m.limits.rpd = Some(u64::MAX));
        assert_all_blocked(&defs);
    }

    #[test]
    fn single_provider_isolation_keeps_others_callable_dk2() {
        // DK2 결함4: 한 업체 격리가 전 업체 차단으로 번지지 않는다.
        let defs = build_defs_from(manifest::typed_cached(), &["groq".to_string()], false);
        assert_eq!(defs.len(), 11);
        let groq = defs.iter().find(|d| d.id == "groq").unwrap();
        assert!(
            groq.isolated && !groq.conditional && groq.base_url.is_empty() && groq.model.is_empty()
        );
        assert_eq!(groq.rpd_limit, Some(0));
        // 나머지 업체는 정상 표 그대로다(ollama 로컬 특례 유지 포함).
        let ollama = defs.iter().find(|d| d.id == "ollama").unwrap();
        assert!(ollama.local && !ollama.conditional);
        let gemini = defs.iter().find(|d| d.id == "gemini").unwrap();
        assert!(
            crate::guard::check_call(gemini, gemini.base_url, gemini.model, true).is_ok(),
            "격리와 무관한 gemini는 호출 가능해야 함"
        );
        // 누락 업체(타입 목록에 없음)도 그 업체만 폴백 표로 격리한다.
        let typed: Vec<Manifest> = manifest::typed_cached()
            .iter()
            .filter(|m| m.id != "groq")
            .cloned()
            .collect();
        let defs = build_defs_from(&typed, &[], false);
        assert_eq!(defs.len(), 11);
        let groq = defs.iter().find(|d| d.id == "groq").unwrap();
        assert!(groq.isolated && !groq.conditional && groq.base_url.is_empty());
        assert_eq!(groq.name, "Groq");
        assert!(defs.iter().find(|d| d.id == "ollama").unwrap().local);
        // 전역 실패만 전 업체 차단이다.
        let defs = build_defs_from(manifest::typed_cached(), &[], true);
        assert_all_blocked(&defs);
        // 정본표 순서가 알려진 업체 순서와 같다.
        let known: Vec<&str> = manifest::PROVIDER_CANONICAL.iter().map(|c| c.id).collect();
        assert_eq!(known, manifest::KNOWN_PROVIDER_IDS);
    }
}
