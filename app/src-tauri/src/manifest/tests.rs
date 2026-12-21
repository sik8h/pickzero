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
fn conditional_must_be_default_disabled_and_keyref_removed() {
    let mut cerebras = one("cerebras");
    cerebras["defaultEnabled"] = json!(true);
    assert!(validate_manifest(&cerebras)
        .iter()
        .any(|e| e.contains("defaultEnabled")));

    // keyRef는 죽은 필드라 제거됐다. 다시 넣으면 허용되지 않은 필드다.
    assert!(bundled().iter().all(|m| m.get("keyRef").is_none()));
    let mut ollama = one("ollama");
    ollama["keyRef"] = json!("ollama-api-key");
    assert!(validate_manifest(&ollama)
        .iter()
        .any(|e| e.contains("keyRef")));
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
    m["apiKey"] = json!(concat!("sk", "-should-never-be-here"));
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

#[test]
fn self_limits_are_single_source_with_prechecks() {
    // 자체 상한은 매니페스트 selfLimits가 원본이고 quota 변환에 반영된다.
    // service에 중복 표는 없으며(EO2 결함6), 정본표와 어긋나면
    // 격리된다. 토큰 차원까지 자체 상한으로 막는다.
    for (id, rpm, rpd) in [
        ("gemini", 10, Some(100)),
        ("nvidia", 30, Some(100)),
        ("glm", 60, Some(200)),
        ("custom", 10, Some(100)),
    ] {
        let m = one(id);
        assert_eq!(m["selfLimits"]["rpm"], json!(rpm), "{id}");
        assert_eq!(quota_limits(&m).rpm, Some(rpm), "{id} quota rpm");
        assert_eq!(quota_limits(&m).rpd, rpd, "{id} quota rpd");
        let checks: Vec<&str> = m["preChecks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(checks.contains(&"counter-rpm"), "{id} {checks:?}");
        if rpd.is_some() {
            assert!(checks.contains(&"counter-rpd"), "{id} {checks:?}");
        }
    }
    // selfLimits 제거·사전검사 선언 제거는 검증 실패다.
    let mut no_self = one("gemini");
    no_self.as_object_mut().unwrap().remove("selfLimits");
    assert!(validate_manifest(&no_self)
        .iter()
        .any(|e| e.contains("selfLimits")));
    let mut no_check = one("glm");
    no_check["preChecks"] = json!(["model-allowlist"]);
    assert!(validate_manifest(&no_check)
        .iter()
        .any(|e| e.contains("counter-rpm")));
    // 부분 확인 업체의 빠진 차원 자체 상한은 허용하되, 사전검사
    // 선언이 없으면 거부한다. 로컬 업체 자체 상한도 거부한다.
    let mut groq = one("groq");
    groq["selfLimits"] = json!({ "monthlyTokens": 1000 });
    groq["preChecks"] = json!([
        "model-allowlist",
        "counter-rpm",
        "counter-rpd",
        "counter-tpm",
        "counter-tpd"
    ]);
    assert!(validate_manifest(&groq)
        .iter()
        .any(|e| e.contains("counter-monthly")));
    let mut ollama = one("ollama");
    ollama["selfLimits"] = json!({ "rpd": 10 });
    assert!(validate_manifest(&ollama)
        .iter()
        .any(|e| e.contains("selfLimits")));
    // 공식 미공개 업체에서 토큰 자체 상한을 빼면 거부한다(무차단 금지).
    let mut no_tpd = one("nvidia");
    no_tpd["selfLimits"].as_object_mut().unwrap().remove("tpd");
    assert!(validate_manifest(&no_tpd)
        .iter()
        .any(|e| e.contains("selfLimits.tpd")));
}

#[test]
fn verified_at_calendar_date_and_kind() {
    for bad in [
        "2026-02-31",
        "2026-02-29",
        "2026-04-31",
        "2026-13-01",
        "2026-2-03",
    ] {
        let mut m = one("groq");
        m["verifiedAt"] = json!(bad);
        assert!(
            validate_manifest(&m)
                .iter()
                .any(|e| e.contains("verifiedAt")),
            "{bad} 거부돼야 함"
        );
    }
    let mut leap = one("groq");
    leap["verifiedAt"] = json!("2024-02-29");
    assert!(validate_manifest(&leap).is_empty());
    // custom은 작성 기준일(authored), 나머지는 공식 확인일(official).
    assert_eq!(one("custom")["verifiedAtKind"], json!("authored"));
    for m in bundled() {
        if m["id"] != "custom" {
            assert_eq!(m["verifiedAtKind"], json!("official"), "{}", m["id"]);
        }
    }
    let mut custom = one("custom");
    custom["verifiedAtKind"] = json!("official");
    assert!(validate_manifest(&custom)
        .iter()
        .any(|e| e.contains("verifiedAtKind")));
}

#[test]
fn unknown_kind_distinguishes_null_meanings() {
    for id in ["gemini", "nvidia", "glm", "custom"] {
        assert_eq!(
            one(id)["limits"]["unknownKind"],
            json!("unpublished"),
            "{id}"
        );
    }
    assert_eq!(
        one("ollama")["limits"]["unknownKind"],
        json!("not-applicable")
    );
    assert_eq!(one("groq")["limits"]["unknownKind"], json!("partial"));
    // ollama의 null(해당 없음)을 미공개로 오표기하면 거부한다.
    let mut ollama = one("ollama");
    ollama["limits"]["unknownKind"] = json!("unpublished");
    assert!(validate_manifest(&ollama)
        .iter()
        .any(|e| e.contains("unknownKind")));
    // unknown=true인데 공식 수치를 넣으면 거부한다(자체 상한과 분리).
    let mut gemini = one("gemini");
    gemini["limits"]["rpm"] = json!(15);
    assert!(validate_manifest(&gemini)
        .iter()
        .any(|e| e.contains("unknown")));
}

#[test]
fn warning_codes_match_provider_reality() {
    let warnings_of = |id: &str| -> Vec<String> {
        one(id)["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    // ollama: 로컬은 API 과금 없음. 자동 과금 경고 대신 클라우드 차단 표시.
    let ollama = warnings_of("ollama");
    assert!(
        !ollama.iter().any(|w| w == "auto-charge-risk"),
        "{ollama:?}"
    );
    assert!(
        ollama.iter().any(|w| w == "cloud-model-blocked"),
        "{ollama:?}"
    );
    assert!(one("ollama")["note"]
        .as_str()
        .unwrap()
        .contains("키는 필요 없습니다"));
    // cerebras: 30일 만료 경고 + 만료 자동 검사 없음 명시.
    assert!(warnings_of("cerebras").iter().any(|w| w == "expiry-30d"));
    assert!(one("cerebras")["note"]
        .as_str()
        .unwrap()
        .contains("만료일은 자동 검사하지 않"));
    let mut no_expiry = one("cerebras");
    no_expiry["warnings"] = json!(["payment-method-required", "auto-charge-risk"]);
    assert!(validate_manifest(&no_expiry)
        .iter()
        .any(|e| e.contains("expiry-30d")));
    // 만료 검사를 구현한 것처럼 선언하면 거부한다.
    let mut fake_check = one("cerebras");
    fake_check["preChecks"] = json!(["model-allowlist", "counter-rpm", "expiry-not-passed"]);
    assert!(validate_manifest(&fake_check)
        .iter()
        .any(|e| e.contains("expiry-not-passed")));
    // glm: 한국 가입 가능·카드 결제 미확정으로 통일.
    assert!(warnings_of("glm")
        .iter()
        .any(|w| w == "korea-payment-unverified"));
    let glm_note = one("glm")["note"].as_str().unwrap().to_string();
    assert!(glm_note.contains("가입 가능"), "{glm_note}");
    assert!(!glm_note.contains("가입 가능 여부는 미확인"), "{glm_note}");
    // cloudflare: Neurons 미측정+자체 상한 프록시 차단+과금 경고 명시.
    assert!(warnings_of("cloudflare")
        .iter()
        .any(|w| w == "auto-charge-risk"));
    assert!(one("cloudflare")["note"]
        .as_str()
        .unwrap()
        .contains("자체 상한(하루 50회"));
}

#[test]
fn manifest_patterns_match_guard_canonical() {
    // 패턴형 3곳은 코드 규칙이 정본이다. 매니페스트 표기만 바꾸면 여기서 실패한다.
    for id in ["openrouter", "ollama", "custom"] {
        let m = one(id);
        let (allow, deny) = crate::guard::manifest_pattern_canonical(id).unwrap();
        let manifest_allow: Vec<&str> = m["allowModels"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        let manifest_deny: Vec<&str> = m["denyModelPatterns"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(manifest_allow, allow, "{id} allowModels");
        assert_eq!(manifest_deny, deny, "{id} denyModelPatterns");
        assert!(
            m["denyNote"]
                .as_str()
                .unwrap()
                .contains("실제 판정 정본은 guard.rs"),
            "{id} denyNote에 정본 명시 필요"
        );
    }
}

#[test]
fn sambanova_limits_worded_as_provider_aggregate() {
    let m = one("sambanova");
    assert!(m["note"].as_str().unwrap().contains("업체 합산"));
    assert!(m["resetNote"].as_str().unwrap().contains("업체 합산"));
    assert!(m["denyNote"].as_str().unwrap().contains("업체 합산 상한"));
    assert!(!m["note"].as_str().unwrap().contains("모델별 하루"));
}

#[test]
fn reset_note_mentions_self_cap_tpm_for_every_holder() {
    // CQ2 결함5: 자체 상한 분당 토큰(tpm)이 있는 업체는 resetNote에도
    // 그 차원을 적는다(9곳 중 2곳만 적던 누락 재발 방지).
    let mut holders = 0;
    for m in bundled() {
        if m["selfLimits"]["tpm"].is_null() {
            continue;
        }
        holders += 1;
        let note = m["resetNote"].as_str().unwrap();
        assert!(
            note.contains("분당") && note.contains("토큰"),
            "{} resetNote에 분당 토큰 자체 상한 표기 필요: {note}",
            m["id"]
        );
    }
    assert_eq!(holders, 10);
}

#[test]
fn every_non_local_provider_has_rpm_rpd_token_caps() {
    // 토큰·일일 차원이 비어 무차단인 업체가 없어야 한다(로컬 제외).
    for m in bundled() {
        let id = m["id"].as_str().unwrap();
        if id == "ollama" {
            continue;
        }
        let limits = quota_limits(&m);
        assert!(limits.rpm.is_some(), "{id} rpm 무차단");
        assert!(limits.rpd.is_some(), "{id} rpd 무차단");
        assert!(limits.tpm.is_some(), "{id} tpm 무차단");
        assert!(limits.tpd.is_some(), "{id} tpd 무차단");
    }
    // cloudflare Neurons 프록시, cerebras 누적, cohere 월간 토큰.
    assert_eq!(quota_limits(&one("cloudflare")).tpd, Some(200_000));
    assert_eq!(
        quota_limits(&one("cerebras")).cumulative_tokens,
        Some(2_000_000)
    );
    assert_eq!(quota_limits(&one("cohere")).monthly_tokens, Some(2_000_000));
}

#[test]
fn source_urls_optional_but_strict_when_present() {
    // 현행 번들 11곳 모두 sourceUrls 부재가 정상이다(공식 URL을
    // 지어내 채우지 않는다).
    assert!(bundled().iter().all(|m| m.get("sourceUrls").is_none()));
    for bad in [
        json!([]),
        json!(["http://example.com/docs"]),
        json!(["https://user@example.com/docs"]),
        json!(["https://{host}/docs"]),
        json!(["https://example.com/a", "https://EXAMPLE.com/a"]),
        json!("https://example.com/docs"),
    ] {
        let mut m = one("groq");
        m["sourceUrls"] = bad.clone();
        assert!(
            validate_manifest(&m)
                .iter()
                .any(|e| e.contains("sourceUrls")),
            "{bad} 거부돼야 함"
        );
    }
    let mut ok = one("groq");
    ok["sourceUrls"] = json!(["https://example.com/docs?lang=ko"]);
    assert!(validate_manifest(&ok).is_empty());
}

#[test]
fn verified_at_future_rejected_and_stale_warning_after_30_days() {
    // EI2 결함5: 현지 날짜 규약이라 UTC 오늘보다 하루 앞선 표기
    // (KST 자정~09시 작성)는 허용하고, 이틀 이상 미래만 거부한다.
    let mut future = one("groq");
    future["verifiedAt"] = json!("2026-12-21");
    assert!(validate_manifest_on(&future, "2026-12-19")
        .iter()
        .any(|e| e.contains("미래")));
    let mut local_date = one("groq");
    local_date["verifiedAt"] = json!("2026-12-20");
    assert!(validate_manifest_on(&local_date, "2026-12-19").is_empty());
    // 기준일 당일은 미래가 아니다.
    let mut same_day = one("groq");
    same_day["verifiedAt"] = json!("2026-12-19");
    assert!(validate_manifest_on(&same_day, "2026-12-19").is_empty());
    // 30일째는 경고 없음, 31일째부터 재확인 경고·만료 목록 포함.
    let mut m = one("groq");
    m["verifiedAt"] = json!("2026-12-19");
    assert!(verified_at_warnings_on(&[m.clone()], "2027-01-18").is_empty());
    assert!(verified_at_expired_on(&[m.clone()], "2027-01-18").is_empty());
    let expired = verified_at_expired_on(&[m.clone()], "2027-01-19");
    assert_eq!(
        expired,
        vec![("groq".to_string(), "2026-12-19".to_string(), 31)]
    );
    let warnings = verified_at_warnings_on(&[m], "2027-01-19");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("31일"), "{warnings:?}");
    assert!(warnings[0].contains("30일 초과"), "{warnings:?}");
    assert!(warnings[0].contains("재확인"), "{warnings:?}");
}

#[test]
fn key_url_format_and_empty_rules() {
    for bad in [
        "",
        "http://console.groq.com/keys",
        "https://user@console.groq.com/keys",
        "https://{host}/keys",
        "https://console.groq.com/keys?x=1",
        "console.groq.com/keys",
    ] {
        let mut m = one("groq");
        m["keyUrl"] = json!(bad);
        assert!(
            validate_manifest(&m).iter().any(|e| e.contains("keyUrl")),
            "{bad:?} 거부돼야 함"
        );
    }
    // ollama도 빈 값 금지(다운로드 페이지 https 필수).
    let mut ollama = one("ollama");
    ollama["keyUrl"] = json!("");
    assert!(validate_manifest(&ollama)
        .iter()
        .any(|e| e.contains("keyUrl")));
    // custom은 빈 값만 허용한다.
    assert_eq!(one("custom")["keyUrl"], json!(""));
    let mut custom = one("custom");
    custom["keyUrl"] = json!("https://example.com/keys");
    assert!(validate_manifest(&custom)
        .iter()
        .any(|e| e.contains("keyUrl")));
}

#[test]
fn self_limits_require_tpm() {
    // 번들 selfLimits 보유 업체는 전부 tpm이 있다.
    for m in bundled() {
        if let Some(sl) = m.get("selfLimits") {
            assert!(sl["tpm"].as_u64().is_some(), "{}", m["id"]);
        }
    }
    let mut gemini = one("gemini");
    gemini["selfLimits"].as_object_mut().unwrap().remove("tpm");
    assert!(validate_manifest(&gemini)
        .iter()
        .any(|e| e.contains("selfLimits.tpm")));
    // 부분 확인 업체에 tpm 없는 자체 상한을 붙여도 거부한다.
    let mut groq = one("groq");
    groq["selfLimits"] = json!({ "rpd": 10 });
    assert!(validate_manifest(&groq)
        .iter()
        .any(|e| e.contains("selfLimits.tpm")));
}

#[test]
fn allow_deny_semantics_duplicates_overlap_and_grammar() {
    // 대소문자 무시 중복.
    let mut dup_allow = one("sambanova");
    dup_allow["allowModels"] = json!(["gpt-oss-120b", "GPT-OSS-120B", "gemma-4-31B-it"]);
    assert!(validate_manifest(&dup_allow)
        .iter()
        .any(|e| e.contains("중복")));
    let mut dup_deny = one("glm");
    dup_deny["denyModelPatterns"] = json!(["glm-5.3-flash", "GLM-5.3-FLASH", "*"]);
    assert!(validate_manifest(&dup_deny)
        .iter()
        .any(|e| e.contains("중복")));
    // 정확 차단과 허용의 겹침(허용이 죽음).
    let mut overlap = one("glm");
    overlap["allowModels"] = json!(["glm-4.7-flash", "glm-5.3-flash"]);
    assert!(validate_manifest(&overlap)
        .iter()
        .any(|e| e.contains("겹침")));
    // 정확 허용 업체의 allow 와일드카드 금지.
    let mut wild = one("groq");
    wild["allowModels"] = json!(["*"]);
    assert!(validate_manifest(&wild)
        .iter()
        .any(|e| e.contains("와일드카드")));
    // 패턴 문법 오류.
    for bad in ["a*b", "**", "*:", "*-", "*free"] {
        let mut m = one("groq");
        m["denyModelPatterns"] = json!([bad]);
        assert!(
            validate_manifest(&m)
                .iter()
                .any(|e| e.contains("패턴 문법")),
            "{bad} 거부돼야 함"
        );
    }
    // 공백 포함 허용 항목 거부(custom 설명문만 예외).
    let mut spaced = one("groq");
    spaced["allowModels"] = json!(["openai/gpt-oss-120b", "a b"]);
    assert!(validate_manifest(&spaced)
        .iter()
        .any(|e| e.contains("공백")));
    assert!(validate_manifest(&one("custom")).is_empty());
    assert!(validate_manifest(&one("openrouter")).is_empty());
    assert!(validate_manifest(&one("ollama")).is_empty());
}

#[test]
fn partial_without_self_limits_for_missing_dimension_rejected_dg2() {
    // DG2 결함2: partial + selfLimits 없음 + tpm null이면 검증 거부.
    let mut m = one("groq");
    assert_eq!(m["limits"]["unknownKind"], "partial");
    m["limits"]["tpm"] = json!(null);
    if let Some(obj) = m.as_object_mut() {
        obj.remove("selfLimits");
    }
    let errors = validate_manifest(&m);
    assert!(
        errors.iter().any(|e| e.contains("selfLimits.tpm")),
        "{errors:?}"
    );
    // selfLimits.tpm이 있으면 그 차원은 통과한다(다른 오류 없음).
    m["selfLimits"] = json!({ "tpm": 8000 });
    let errors = validate_manifest(&m);
    assert!(
        !errors.iter().any(|e| e.contains("selfLimits.tpm")),
        "{errors:?}"
    );
}

#[test]
fn monthly_dimension_required_for_partial_and_unpublished_ej2() {
    // EJ2 결함6: partial(groq)·unpublished(gemini) 모두 월간 자체
    // 상한이 없으면 검증 거부다. 번들 전 업체는 월간 차원이 있다.
    for id in ["groq", "gemini", "openrouter", "sambanova"] {
        let mut m = one(id);
        assert!(validate_manifest(&m).is_empty(), "{id} 번들 통과");
        m["selfLimits"]
            .as_object_mut()
            .unwrap()
            .remove("monthlyTokens");
        let errors = validate_manifest(&m);
        assert!(
            errors.iter().any(|e| e.contains("월간")),
            "{id} 월간 차원 누락 거부: {errors:?}"
        );
    }
    // 누적 상한(cerebras)은 월간 차원 충족으로 본다.
    assert!(validate_manifest(&one("cerebras")).is_empty());
    // 전 비로컬 업체 월간 토큰·횟수·누적 중 하나는 있다.
    for m in bundled() {
        let id = m["id"].as_str().unwrap();
        if id == "ollama" {
            continue;
        }
        let limits = quota_limits(&m);
        assert!(
            limits.monthly_tokens.is_some()
                || limits.monthly_requests.is_some()
                || limits.cumulative_tokens.is_some(),
            "{id} 월간 차원 없음"
        );
    }
}

#[test]
fn deny_wildcard_overlap_with_allow_rejected_dk2() {
    // DK2 결함2: deny 접미사 패턴이 허용 항목을 덮으면 의미 검사 거부.
    let mut m = one("glm");
    m["denyModelPatterns"] = json!(["glm-5.3-flash", "*-flash"]);
    assert!(
        validate_manifest(&m).iter().any(|e| e.contains("겹침")),
        "{:?}",
        validate_manifest(&m)
    );
    // 허용 패턴과 겹치는 deny 패턴도 거부한다(openrouter *:free).
    let mut openrouter = one("openrouter");
    openrouter["denyModelPatterns"] = json!(["*:free"]);
    assert!(
        validate_manifest(&openrouter)
            .iter()
            .any(|e| e.contains("겹침")),
        "{:?}",
        validate_manifest(&openrouter)
    );
    // 허용 항목과 겹치지 않는 deny 접미사 패턴은 허용한다.
    let mut groq = one("groq");
    groq["denyModelPatterns"] = json!(["*-paid", "*"]);
    assert!(
        validate_manifest(&groq).is_empty(),
        "{:?}",
        validate_manifest(&groq)
    );
    // ollama allow `*`에 대한 클라우드 접미사 차단은 예외 차단이라 정상.
    assert!(validate_manifest(&one("ollama")).is_empty());
}

#[test]
fn self_limits_tpm_null_rejected_dk2() {
    // DK2 결함3: 스키마·코드 모두 selfLimits.tpm null을 거부한다.
    let mut m = one("gemini");
    m["selfLimits"]["tpm"] = json!(null);
    assert!(
        validate_manifest(&m)
            .iter()
            .any(|e| e.contains("selfLimits.tpm")),
        "{:?}",
        validate_manifest(&m)
    );
}

#[test]
fn type_hole_isolates_only_that_provider_dk2() {
    // DK2 결함4: 한 업체의 타입 구멍(denyNote 숫자)이 전 업체
    // 타입 목록을 비우지 않고 그 업체만 격리한다.
    let mut manifests = bundled();
    for m in &mut manifests {
        if m["id"] == "groq" {
            m["denyNote"] = json!(123);
        }
    }
    let analysis = analyze_manifests(&serde_json::to_string(&manifests).unwrap());
    assert!(!analysis.global_failure);
    assert_eq!(analysis.isolated_ids, ["groq"], "{:?}", analysis.errors);
    assert_eq!(analysis.typed.len(), 10, "groq만 타입 파싱 실패");
    assert!(
        analysis.errors.iter().all(|e| e.starts_with("groq: ")),
        "{:?}",
        analysis.errors
    );
    // 검증 오류 한 건도 그 업체만 격리한다(타입 파싱은 성공).
    let mut manifests = bundled();
    for m in &mut manifests {
        if m["id"] == "groq" {
            m["keyUrl"] = json!("http://example.com/keys");
        }
    }
    let analysis = analyze_manifests(&serde_json::to_string(&manifests).unwrap());
    assert_eq!(analysis.isolated_ids, ["groq"], "{:?}", analysis.errors);
    assert_eq!(analysis.typed.len(), 11);
    // 안전 한계 위반(공식 호스트 이탈)도 그 업체만 격리한다.
    let mut manifests = bundled();
    for m in &mut manifests {
        if m["id"] == "groq" {
            m["baseUrl"] = json!("https://evil.example.com/openai/v1");
        }
    }
    let analysis = analyze_manifests(&serde_json::to_string(&manifests).unwrap());
    assert_eq!(analysis.isolated_ids, ["groq"], "{:?}", analysis.errors);
    // 누락 업체는 격리, 모르는 id는 버리고 경고, 나머지는 정상.
    let mut manifests = bundled();
    manifests.retain(|m| m["id"] != "groq");
    let mut evil = one("groq");
    evil["id"] = json!("evil");
    manifests.push(evil);
    let analysis = analyze_manifests(&serde_json::to_string(&manifests).unwrap());
    assert!(!analysis.global_failure);
    assert!(
        analysis.isolated_ids.contains(&"groq".to_string()),
        "{:?}",
        analysis.isolated_ids
    );
    assert!(
        analysis.isolated_ids.contains(&"evil".to_string()),
        "{:?}",
        analysis.isolated_ids
    );
    assert_eq!(analysis.typed.len(), 10);
    // JSON 구조 파손만 전역 실패다.
    let analysis = analyze_manifests("{깨진 json");
    assert!(analysis.global_failure);
    assert_eq!(analysis.isolated_ids.len(), 11);
    // 정상 번들은 격리 없음.
    let analysis = analyze_manifests(MANIFEST_JSON);
    assert!(!analysis.global_failure);
    assert!(analysis.isolated_ids.is_empty(), "{:?}", analysis.errors);
    assert!(analysis.errors.is_empty(), "{:?}", analysis.errors);
    assert!(bundled_isolated_ids().is_empty());
    assert!(!bundled_global_failure());
    assert!(!provider_isolated("groq"));
}

#[test]
fn fallback_display_tables_match_manifest_dk2() {
    // DK2 결함1: 폴백 경고·초기화 표가 번들 매니페스트와 같아야
    // 실폴백에서 표기가 소실·변형되지 않는다.
    for m in bundled() {
        let id = m["id"].as_str().unwrap();
        assert_eq!(fallback_warnings(id), warnings(&m), "{id} warnings");
        assert_eq!(fallback_reset_kind(id), reset_kind(&m), "{id} reset");
    }
    // ollama 폴백 경고에 auto-charge-risk는 절대 없다.
    assert!(!fallback_warnings("ollama")
        .iter()
        .any(|w| w == "auto-charge-risk"));
    assert!(fallback_warnings("ollama")
        .iter()
        .any(|w| w == "cloud-model-blocked"));
    // 모르는 업체는 보수적으로 자동 과금 위험 + 초기화 미확인.
    assert_eq!(fallback_warnings("없는업체"), ["auto-charge-risk"]);
    assert_eq!(fallback_reset_kind("없는업체"), "none");
}

#[test]
fn canonical_mutation_isolates_only_that_provider_eo2() {
    // EO2 결함1·2: 정본 항목을 매니페스트 단독으로 바꾸면 그 업체만
    // 격리된다. freeTier 승격·local 위장·executor 교체·keyUrl 교체·
    // 과금 배지 삭제·modality 변경·한도 완화가 전부 포함된다.
    type MutationCase<'a> = (&'a str, Box<dyn Fn(&mut Value)>);
    let cases: Vec<MutationCase> = vec![
        ("groq", Box::new(|m| m["modality"] = json!("image"))),
        ("groq", Box::new(|m| m["executor"] = json!("cohere-chat"))),
        (
            "cerebras",
            Box::new(|m| {
                m["freeTier"] = json!("always");
                m.as_object_mut().unwrap().remove("defaultEnabled");
            }),
        ),
        (
            "groq",
            Box::new(|m| {
                // local 위장: 검증 규칙(local=auth none·자체 상한 없음·
                // 과금 배지 금지)까지 맞춰도 정본 대조에서 격리된다.
                m["freeTier"] = json!("local");
                m["auth"] = json!({ "type": "none" });
                m["warnings"] = json!([]);
                m["preChecks"] = json!(["step-limit"]);
                m.as_object_mut().unwrap().remove("selfLimits");
            }),
        ),
        ("groq", Box::new(|m| m["warnings"] = json!([]))),
        (
            "groq",
            Box::new(|m| m["keyUrl"] = json!("https://evil.example.com/keys")),
        ),
        ("groq", Box::new(|m| m["displayName"] = json!("Groq 무료"))),
        ("groq", Box::new(|m| m["note"] = json!("전부 무료입니다."))),
        ("groq", Box::new(|m| m["resetNote"] = json!("한도 없음"))),
        (
            "groq",
            Box::new(|m| m["baseUrl"] = json!("https://api.groq.com:8443/openai/v1")),
        ),
        (
            "groq",
            Box::new(|m| m["baseUrl"] = json!("https://api.groq.com/v1")),
        ),
        ("groq", Box::new(|m| m["limits"]["rpd"] = json!(999_999))),
        (
            "groq",
            Box::new(|m| m["selfLimits"]["monthlyTokens"] = json!(999_999_999)),
        ),
        (
            "gemini",
            Box::new(|m| m["preChecks"] = json!(["model-allowlist"])),
        ),
        (
            "ollama",
            Box::new(|m| m["keyUrl"] = json!("https://evil.example.com/download")),
        ),
    ];
    for (id, mutate) in cases {
        let mut manifests = bundled();
        for m in &mut manifests {
            if m["id"] == id {
                mutate(m);
            }
        }
        let analysis = analyze_manifests(&serde_json::to_string(&manifests).unwrap());
        assert!(!analysis.global_failure, "{id}");
        assert_eq!(
            analysis.isolated_ids,
            [id],
            "{id}만 격리돼야 함: {:?}",
            analysis.errors
        );
        // cross 대조도 같은 변형을 업체 접두사 오류로 잡는다(항진 해소).
        let errors = cross_check_against_code(&manifests, &code_entries_from_providers());
        assert!(
            errors.iter().any(|e| e.starts_with(&format!("{id}: "))),
            "{id} cross 오류 필요: {errors:?}"
        );
    }
    // 순서 셔플: 자리가 어긋난 두 업체만 격리된다.
    let mut manifests = bundled();
    manifests.swap(1, 2);
    let analysis = analyze_manifests(&serde_json::to_string(&manifests).unwrap());
    assert_eq!(analysis.isolated_ids.len(), 2, "{:?}", analysis.errors);
    assert!(analysis.isolated_ids.contains(&"groq".to_string()));
    assert!(analysis.isolated_ids.contains(&"openrouter".to_string()));
    assert!(
        analysis.errors.iter().any(|e| e.contains("순서")),
        "{:?}",
        analysis.errors
    );
}

#[test]
fn note_and_reset_note_mention_every_self_limit_eo2() {
    // EO2 결함7: 자체 상한 전 차원이 note·resetNote 양쪽에 적혀
    // 있어야 한다(월 200만 누락 8/7곳·cohere 분당 토큰·groq 보수값
    // 근거 누락 재발 방지).
    fn phrase(key: &str, value: u64) -> String {
        let amount = match value {
            8_000 => "8천".to_string(),
            30_000 => "3만".to_string(),
            60_000 => "6만".to_string(),
            120_000 => "12만".to_string(),
            200_000 => "20만".to_string(),
            500_000 => "50만".to_string(),
            2_000_000 => "200만".to_string(),
            other => other.to_string(),
        };
        match key {
            "rpm" => format!("분당 {amount}회"),
            "rpd" => format!("하루 {amount}회"),
            "tpm" => format!("분당 {amount} 토큰"),
            "tpd" => format!("하루 {amount} 토큰"),
            "monthlyTokens" => format!("월 {amount} 토큰"),
            "cumulativeTokens" => format!("누적 {amount} 토큰"),
            other => panic!("모르는 자체 상한 차원 {other}"),
        }
    }
    for m in bundled() {
        let id = m["id"].as_str().unwrap();
        let Some(self_limits) = m.get("selfLimits").and_then(Value::as_object) else {
            continue;
        };
        for (key, value) in self_limits {
            let Some(value) = value.as_u64() else {
                continue;
            };
            let expected = phrase(key, value);
            for field in ["note", "resetNote"] {
                let text = m[field].as_str().unwrap();
                assert!(
                    text.contains(&expected),
                    "{id} {field}에 자체 상한 {expected:?} 표기 필요: {text}"
                );
            }
        }
    }
    // Groq는 보수값 근거(표기 충돌·콘솔 기준)까지 note에 적는다.
    let groq_note = one("groq")["note"].as_str().unwrap().to_string();
    assert!(groq_note.contains("보수값"), "{groq_note}");
    assert!(groq_note.contains("Groq 콘솔 Limits"), "{groq_note}");
    // ollama note에 내부 표기를 노출하지 않는다(EO2 결함8).
    assert!(!one("ollama")["note"]
        .as_str()
        .unwrap()
        .contains("auth.type"));
}

#[test]
fn schema_and_code_validation_agree_eo2() {
    // EO2 결함5: 스키마와 코드 검증이 같은 값을 거부한다.
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../design/adapter-manifest.schema.json"
    ))
    .expect("스키마 JSON 파싱");
    let auth_enum = schema["properties"]["auth"]["properties"]["type"]["enum"]
        .as_array()
        .unwrap();
    assert!(!auth_enum.iter().any(|v| v == "login"), "{auth_enum:?}");
    let pre_checks = schema["properties"]["preChecks"]["items"]["enum"]
        .as_array()
        .unwrap();
    assert!(
        !pre_checks.iter().any(|v| v == "expiry-not-passed"),
        "{pre_checks:?}"
    );
    for field in ["baseUrl", "keyUrl", "sourceUrls"] {
        let text = schema["properties"][field].to_string();
        assert!(text.contains("6553[0-5]"), "{field} 포트 범위 패턴 필요");
        assert!(!text.contains("[0-9]{1,5}"), "{field} 옛 포트 패턴 잔존");
    }
    for field in ["displayName", "note", "resetNote"] {
        assert_eq!(
            schema["properties"][field]["pattern"],
            json!("\\S"),
            "{field}"
        );
    }
    // 코드 쪽: 빈 호스트·포트 범위·공백문자열 거부.
    for bad in [
        "https://",
        "https:///v1",
        "https://api.groq.com:99999/v1",
        "https://api.groq.com:0/v1",
        " https://api.groq.com/openai/v1",
    ] {
        assert!(host_of(bad).is_err(), "거부돼야 함: {bad:?}");
    }
    for field in ["displayName", "note", "resetNote"] {
        let mut m = one("groq");
        m[field] = json!("   ");
        assert!(
            validate_manifest(&m).iter().any(|e| e.contains(field)),
            "{field} 공백문자열 거부"
        );
    }
    let mut m = one("groq");
    m["keyUrl"] = json!("https://console.groq.com:99999/keys");
    assert!(validate_manifest(&m).iter().any(|e| e.contains("keyUrl")));
    let mut m = one("groq");
    m["sourceUrls"] = json!(["https://example.com:99999/docs"]);
    assert!(validate_manifest(&m)
        .iter()
        .any(|e| e.contains("sourceUrls")));
}

#[test]
fn schema_code_alignment_rq10() {
    // 포트 선행 0·자리표시자 문법·allow/deny 내부 공백·defaultModel
    // 공백은 스키마와 코드가 같은 결론을 내야 한다(RQ 결함10).
    let mut m = one("groq");
    m["baseUrl"] = json!("https://api.groq.com:0443/openai/v1");
    assert!(validate_manifest(&m).iter().any(|e| e.contains("선행 0")));
    m["baseUrl"] = json!("https://api.groq.com:443/openai/v1");
    assert!(!validate_manifest(&m).iter().any(|e| e.contains("선행 0")));
    m["keyUrl"] = json!("https://console.groq.com:0443/keys");
    assert!(validate_manifest(&m).iter().any(|e| e.contains("선행 0")));
    let mut cf = one("cloudflare");
    cf["baseUrl"] = json!("https://api.cloudflare.com/client/v4/accounts/{account-id}/ai/v1");
    assert!(validate_manifest(&cf)
        .iter()
        .any(|e| e.contains("자리표시자")));
    cf["baseUrl"] = json!("https://api.cloudflare.com/client/v4/accounts/{}/ai/v1");
    assert!(validate_manifest(&cf)
        .iter()
        .any(|e| e.contains("자리표시자")));
    let mut custom = one("custom");
    custom["denyModelPatterns"] = json!(["a b"]);
    assert!(validate_manifest(&custom)
        .iter()
        .any(|e| e.contains("공백")));
    // custom allowModels 설명 항목의 공백은 예외로 유지한다.
    assert!(validate_manifest(&one("custom")).is_empty());
    let mut ollama = one("ollama");
    ollama["defaultModel"] = json!(" ");
    assert!(validate_manifest(&ollama)
        .iter()
        .any(|e| e.contains("defaultModel")));
    ollama["defaultModel"] = json!("qwen3 8b");
    assert!(validate_manifest(&ollama)
        .iter()
        .any(|e| e.contains("defaultModel")));
    let mut cerebras = one("cerebras");
    cerebras["defaultModel"] = json!("");
    assert!(validate_manifest(&cerebras)
        .iter()
        .any(|e| e.contains("defaultModel")));
}

#[test]
fn fallback_limits_come_from_canonical_not_tampered_manifest_rq11() {
    // 격리 한도는 코드 정본표에서만 도출한다. 번들 값이 정본과
    // 같음을 전 업체에서 고정해 변조 상속 경로가 없음을 보인다.
    for c in PROVIDER_CANONICAL {
        let limits = fallback_quota_limits(c.id);
        assert_eq!(
            limits.rpm,
            capped(c.limits[0], c.self_limits.and_then(|s| s[0])),
            "{}",
            c.id
        );
        assert_eq!(
            limits.rpd,
            capped(c.limits[1], c.self_limits.and_then(|s| s[1])),
            "{}",
            c.id
        );
        assert_eq!(
            limits.tpd,
            capped(c.limits[3], c.self_limits.and_then(|s| s[3])),
            "{}",
            c.id
        );
    }
    assert_eq!(fallback_quota_limits("sambanova").tpd, Some(200_000));
    assert_eq!(fallback_quota_limits("cerebras").rpm, Some(5));
}
