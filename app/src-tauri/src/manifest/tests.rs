use super::*;
use serde_json::json;

fn bundled() -> Vec<Value> {
    bundled_manifests().expect("번들 매니페스트가 검증을 통과해야 함")
}

fn one(id: &str) -> Value {
    bundled()
        .into_iter()
        .find(|m| m["id"] == id)
        .unwrap_or_else(|| panic!("{id} 없음"))
}

#[test]
fn bundled_manifest_validates_eleven_providers() {
    let manifests = bundled();
    assert_eq!(manifests.len(), 11);
    let ids: Vec<&str> = manifests
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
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
    assert!(manifests.iter().all(|m| m["modality"] == "chat"));
}

#[test]
fn cross_check_matches_code_table() {
    let errors = cross_check_against_code(&bundled(), &code_entries_from_providers());
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn cross_check_detects_rpd_mismatch() {
    let mut manifests = bundled();
    for m in &mut manifests {
        if m["id"] == "groq" {
            m["limits"]["rpd"] = json!(999);
        }
    }
    let errors = cross_check_against_code(&manifests, &code_entries_from_providers());
    assert!(
        errors
            .iter()
            .any(|e| e.contains("groq") && e.contains("rpd")),
        "{errors:?}"
    );
}

#[test]
fn skill_scores_key_outside_24_fields_rejected() {
    let mut m = one("groq");
    m["skillScores"]["search"] = json!(5);
    let errors = validate_manifest(&m);
    assert!(errors.iter().any(|e| e.contains("24분야")), "{errors:?}");
    // 24분야 키 전부가 들어 있고 0~10 범위인지도 확인한다.
    let scores = one("gemini")["skillScores"].as_object().unwrap().clone();
    assert_eq!(scores.len(), 24);
    assert!(scores.keys().all(|k| SKILL_FIELDS.contains(&k.as_str())));
}

#[test]
fn modality_outside_enum_rejected() {
    let mut m = one("groq");
    m["modality"] = json!("audio");
    let errors = validate_manifest(&m);
    assert!(errors.iter().any(|e| e.contains("modality")), "{errors:?}");
}

#[test]
fn conditional_must_be_default_disabled_and_local_keyref_none() {
    let mut cerebras = one("cerebras");
    cerebras["defaultEnabled"] = json!(true);
    assert!(validate_manifest(&cerebras)
        .iter()
        .any(|e| e.contains("defaultEnabled")));

    let mut ollama = one("ollama");
    ollama["keyRef"] = json!("ollama-api-key");
    assert!(validate_manifest(&ollama)
        .iter()
        .any(|e| e.contains("keyRef=none")));
}

#[test]
fn host_format_rejects_bypass_attempts() {
    for bad in [
        "https://api.groq.com@evil.example.com/v1",
        "https://api.groq.com/v1?key=x",
        "https://api%2egroq.com/v1",
        "https://api_groq.com/v1",
        "ftp://api.groq.com/v1",
        "api.groq.com/v1",
        "https://api.groq.com:99999/v1",
    ] {
        assert!(host_of(bad).is_err(), "거부돼야 함: {bad}");
    }
    assert_eq!(
        host_of("https://api.cloudflare.com/client/v4/accounts/{accountId}/ai/v1").unwrap(),
        "api.cloudflare.com"
    );
    assert_eq!(host_of("http://localhost:11434/v1").unwrap(), "localhost");
    assert_eq!(host_of("https://{host}/v1").unwrap(), "{host}");
}

#[test]
fn missing_required_and_unknown_field_rejected() {
    let mut m = one("groq");
    m.as_object_mut().unwrap().remove("modality");
    m["apiKey"] = json!("sk-should-never-be-here");
    let errors = validate_manifest(&m);
    assert!(errors.iter().any(|e| e.contains("modality")), "{errors:?}");
    assert!(errors.iter().any(|e| e.contains("apiKey")), "{errors:?}");
}

#[test]
fn unknown_limits_are_null_with_note_not_invented() {
    // 미확인 한도는 숫자를 지어내지 않고 null + unknown + 설명으로 남긴다.
    for id in ["gemini", "nvidia", "glm", "custom"] {
        let m = one(id);
        assert_eq!(m["limits"]["unknown"], json!(true), "{id}");
        assert!(m["limits"]["rpm"].is_null(), "{id} rpm은 null이어야 함");
        assert!(m["limits"]["rpd"].is_null(), "{id} rpd는 null이어야 함");
        assert!(
            m["denyNote"].as_str().unwrap().contains("미확인"),
            "{id} denyNote에 미확인 설명 필요"
        );
    }
    // 알려진 rpd만 숫자로 들어 있다(providers.rs known_rpd_only와 동일).
    assert_eq!(one("groq")["limits"]["rpd"], json!(100));
    assert_eq!(one("openrouter")["limits"]["rpd"], json!(50));
    assert_eq!(one("sambanova")["limits"]["rpd"], json!(20));
    assert_eq!(one("cohere")["limits"]["monthlyCalls"], json!(1000));
    assert_eq!(one("cloudflare")["limits"]["neuronsPerDay"], json!(10000));
}

#[test]
fn non_local_requires_model_allowlist_precheck() {
    let mut m = one("glm");
    m["preChecks"] = json!(["step-limit"]);
    assert!(validate_manifest(&m)
        .iter()
        .any(|e| e.contains("model-allowlist")));
}
#[test]
fn cross_check_detects_rpm_tpm_monthly_and_on429_mismatch() {
    for (id, mutate) in [
        ("groq", "rpm"),
        ("groq", "tpm"),
        ("cohere", "monthlyCalls"),
        ("cloudflare", "on429"),
        ("gemini", "reset"),
    ] {
        let mut manifests = bundled();
        for m in &mut manifests {
            if m["id"] == id {
                match mutate {
                    "on429" => m["on429"]["seconds"] = json!(999),
                    "reset" => m["reset"] = json!("utc-midnight"),
                    key => m["limits"][key] = json!(999_999),
                }
            }
        }
        let errors = cross_check_against_code(&manifests, &code_entries_from_providers());
        assert!(
            errors.iter().any(|e| e.contains(id)),
            "{id}/{mutate} 불일치를 잡아야 함: {errors:?}"
        );
    }
}

#[test]
fn fallback_limits_match_manifest_limits_for_all_providers() {
    // 폴백 보수표가 매니페스트 한도와 같아야 폴백 시 검사 후퇴가 없다.
    for m in bundled() {
        let id = m["id"].as_str().unwrap();
        assert_eq!(
            fallback_quota_limits(id),
            quota_limits(&m),
            "{id} 폴백 한도가 매니페스트와 다름"
        );
    }
    assert_eq!(fallback_quota_limits("groq").rpm, Some(10));
    assert_eq!(fallback_quota_limits("groq").tpm, Some(8000));
    assert_eq!(fallback_quota_limits("cohere").monthly_requests, Some(1000));
    // 모르는 업체도 빈 한도(무제한)가 아니라 보수 상한을 받는다.
    let unknown = fallback_quota_limits("없는업체");
    assert_eq!(unknown.rpm, Some(10));
    assert_eq!(unknown.rpd, Some(20));
    assert_eq!(unknown.monthly_requests, Some(1000));
}

#[test]
fn typed_parse_and_skill_score() {
    let typed = bundled_typed().expect("타입 파싱 통과");
    assert_eq!(typed.len(), 11);
    assert!(typed.iter().all(|m| m.manifest_version == MANIFEST_VERSION));
    let gemini = typed_for("gemini").unwrap();
    assert_eq!(gemini.auth.kind, AuthKind::ApiKey);
    assert_eq!(typed_for("ollama").unwrap().auth.kind, AuthKind::None);
    assert_eq!(skill_score(gemini, "research:fact"), Some(10.0));
    assert_eq!(skill_score(gemini, "qa:quick"), Some(7.0));
    // 24분야 밖 코드와 점수 없는 분야는 None.
    assert_eq!(skill_score(gemini, "search"), None);
    assert_eq!(skill_score(gemini, ""), None);
    for m in &typed {
        assert_eq!(m.skill_scores.len(), 24, "{}", m.id);
        for field in SKILL_FIELDS {
            assert!(skill_score(m, field).is_some(), "{} {field}", m.id);
        }
    }
    assert!(bundled_validation_errors().is_empty());
}

#[test]
fn login_auth_explicitly_rejected() {
    let mut m = one("groq");
    m["auth"] = json!({ "type": "login" });
    let errors = validate_manifest(&m);
    assert!(
        errors
            .iter()
            .any(|e| e.contains("login") && e.contains("명시 거부")),
        "{errors:?}"
    );
    // auth 누락·미지 값·로컬 auth 불일치도 거부한다.
    let mut no_auth = one("groq");
    no_auth.as_object_mut().unwrap().remove("auth");
    assert!(validate_manifest(&no_auth)
        .iter()
        .any(|e| e.contains("auth")));
    let mut bad = one("groq");
    bad["auth"] = json!({ "type": "oauth" });
    assert!(validate_manifest(&bad).iter().any(|e| e.contains("auth")));
    let mut ollama = one("ollama");
    ollama["auth"] = json!({ "type": "api_key" });
    assert!(validate_manifest(&ollama)
        .iter()
        .any(|e| e.contains("auth.type=none")));
}

#[test]
fn cross_check_enforces_safety_bounds() {
    // 매니페스트에 유료 모델을 넣어도 코드 안전 상한이 막는다.
    let mut manifests = bundled();
    for m in &mut manifests {
        if m["id"] == "glm" {
            m["allowModels"] = json!(["glm-4.7-flash", "glm-5.3-flash"]);
        }
        if m["id"] == "groq" {
            m["baseUrl"] = json!("https://evil.example.com/openai/v1");
        }
    }
    let errors = cross_check_against_code(&manifests, &code_entries_from_providers());
    assert!(
        errors
            .iter()
            .any(|e| e.contains("glm") && e.contains("glm-5.3-flash")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.contains("groq") && e.contains("공식 호스트")),
        "{errors:?}"
    );
}

#[test]
fn quota_limits_include_tpd_and_neurons() {
    let groq = quota_limits(&one("groq"));
    assert_eq!(groq.tpd, Some(200_000));
    let cf = quota_limits(&one("cloudflare"));
    assert_eq!(cf.neurons_per_day, Some(10_000));
    assert_eq!(on429_seconds(&one("cloudflare")), 30);
    assert_eq!(reset_kind(&one("gemini")), "pacific-midnight");
    assert!(limits_unknown(&one("nvidia")));
    // cerebras 만료 검사는 구현이 없어 선언(expiry-not-passed)을 제거했다.
    let cerebras = one("cerebras");
    let checks: Vec<&str> = cerebras["preChecks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(!checks.contains(&"expiry-not-passed"), "{checks:?}");
}
