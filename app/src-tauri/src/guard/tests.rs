use super::*;
use crate::providers::find;

fn def(id: &str) -> &'static ProviderDef {
    match find(id) {
        Some(d) => d,
        None => panic!("unknown provider {id}"),
    }
}

#[test]
fn openrouter_paid_model_blocked() {
    let d = def("openrouter");
    assert!(check_model(d, d.base_url, "openrouter/free").is_ok());
    assert!(check_model(d, d.base_url, "meta-llama/llama-3.3-70b-instruct:free").is_ok());
    let e = check_model(d, d.base_url, "openai/gpt-4o").unwrap_err();
    assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{e}");
    assert!(check_model(d, d.base_url, "anthropic/claude-sonnet-4").is_err());
    // :free 형태 위장 차단.
    for bad in [
        ":free",
        "gpt-4o:free",
        "openai/gpt-4o:free:free",
        "openai//gpt-4o:free",
        "openai/gpt-4o :free",
        "/gpt-4o:free",
        "openai/:free",
    ] {
        assert!(check_model(d, d.base_url, bad).is_err(), "{bad}");
    }
}

#[test]
fn glm_exact_free_flash_only_paid_53_flash_denied() {
    let d = def("glm");
    // 검증된 무료 Flash 정확 일치만 통과한다.
    for ok in ["glm-4.7-flash", "glm-4.5-flash", "glm-4.6v-flash"] {
        assert!(check_model(d, d.base_url, ok).is_ok(), "{ok}");
    }
    // 유료 glm-5.3-flash는 명시 차단(대소문자·공백 변형 포함).
    for bad in [
        "glm-5.3-flash",
        "GLM-5.3-Flash",
        " glm-5.3-flash ",
        "glm-5.3-flashx",
        // 앞으로 나올 미검증 Flash도 접미사만으로 통과하지 않는다.
        "glm-4.8-flash",
        "glm-9.9-flash",
        "glm-4.7",
        "glm-4.7-flashx",
    ] {
        let e = check_model(d, d.base_url, bad).unwrap_err();
        assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{bad}: {e}");
    }
    let e = check_model(d, d.base_url, "glm-5.3-flash").unwrap_err();
    assert!(e.contains("명시 차단"), "{e}");
}

#[test]
fn cloudflare_placeholder_and_namespace() {
    let d = def("cloudflare");
    // 기본 주소의 계정ID 자리표시자는 모델이 맞아도 차단된다.
    let e = check_model(d, d.base_url, "@cf/openai/gpt-oss-120b").unwrap_err();
    assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{e}");
    let real = "https://api.cloudflare.com/client/v4/accounts/abc123/ai/v1";
    assert!(check_model(d, real, "@cf/openai/gpt-oss-120b").is_ok());
    // 네임스페이스가 알려졌어도 정확 허용목록 밖 모델은 막는다.
    // (결제 켜진 계정에서는 Neurons 초과분이 과금될 수 있다.)
    for bad in [
        "@cf/meta/llama-3.3-70b-instruct-fp8-fast",
        "@cf/qwen/qwen3-30b-a3b-fp8",
        "@cf/unknown-vendor/expensive-model",
        "@cf/openai/gpt-oss-20b",
        "gpt-oss-120b",
        "@cf/openai",
        "@cf/openai/",
    ] {
        assert!(check_model(d, real, bad).is_err(), "{bad}");
    }
}

#[test]
fn gemini_exact_allowlist_only() {
    let g = def("gemini");
    assert!(check_model(g, g.base_url, "gemini-3.5-flash-lite").is_ok());
    // flash/gemma 계열이라도 정확 허용목록 밖이면 막는다.
    // (결제 켜진 계정에서는 무료 한도 초과분이 과금될 수 있다.)
    for bad in [
        "gemini-2.5-flash",
        "gemini-2.0-flash-exp",
        "gemini-3.5-flash",
        "gemma-3-27b-it",
        "gemini-3-pro",
        "gemini-2.5-pro",
        "gemini-2.5-pro-preview",
        "gemini-3-flash-pro",
        "gemini-2.5",
        "imagen-4",
    ] {
        assert!(check_model(g, g.base_url, bad).is_err(), "{bad}");
    }
}

#[test]
fn cohere_exact_allowlist_only() {
    let d = def("cohere");
    assert!(check_model(d, d.base_url, "command-a-03-2025").is_ok());
    // command-a/r 계열이라도 정확 허용목록 밖이면 막는다.
    // (운영 키에서는 체험 한도가 아니라 과금될 수 있다.)
    for bad in [
        "command-a-03-2026",
        "command-r-plus-08-2024",
        "command-r7b-12-2024",
        "command",
        "command-light",
        "embed-v4",
        "rerank-v3.5",
    ] {
        assert!(check_model(d, d.base_url, bad).is_err(), "{bad}");
    }
}

#[test]
fn prefix_families_no_longer_pass_exact_only() {
    // 옛 접두사 계열(qwen/·llama-·nvidia/ 등)은 더 이상 통과 근거가 아니다.
    for (id, ok, bads) in [
        (
            "groq",
            "openai/gpt-oss-120b",
            &[
                "openai/gpt-oss-20b",
                "qwen/qwen3-32b",
                "llama-3.3-70b-versatile",
                "meta-llama/llama-4-scout",
                "gemma2-9b-it",
                "mixtral-8x7b-32768",
                "deepseek-r1-distill-llama-70b",
                "some-paid-model",
            ][..],
        ),
        (
            "nvidia",
            "openai/gpt-oss-120b",
            &[
                "meta/llama-3.3-70b-instruct",
                "nvidia/llama-3.1-nemotron-70b-instruct",
                "qwen/qwen3-coder-480b",
                "deepseek-ai/deepseek-r1",
                "mistralai/mistral-large",
                "google/gemma-3-27b-it",
            ][..],
        ),
        (
            "sambanova",
            "gpt-oss-120b",
            &[
                "gpt-oss-20b",
                "meta-llama-3.3-70b-instruct",
                "deepseek-r1",
                "qwen3-32b",
            ][..],
        ),
        (
            "cerebras",
            "gpt-oss-120b",
            &["gpt-oss-20b", "llama-3.3-70b", "qwen-3-32b"][..],
        ),
    ] {
        let d = def(id);
        assert!(check_model(d, d.base_url, ok).is_ok(), "{id} {ok}");
        for bad in bads {
            assert!(check_model(d, d.base_url, bad).is_err(), "{id} {bad}");
        }
    }
    // sambanova 매니페스트 허용 모델(대소문자 무시 정확 일치).
    let s = def("sambanova");
    assert!(check_model(s, s.base_url, "gemma-4-31B-it").is_ok());
}

#[test]
fn conditional_needs_confirm() {
    for id in ["cerebras", "custom"] {
        let d = def(id);
        let base = if d.base_url.is_empty() {
            "https://example.com/v1"
        } else {
            d.base_url
        };
        let model = if d.model.is_empty() {
            // custom도 허용목록 검사를 거치므로 검증된 무료 모델명을 쓴다.
            "gpt-oss-120b"
        } else {
            d.model
        };
        let e = check_call(d, base, model, false).unwrap_err();
        assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{id}: {e}");
        assert!(check_call(d, base, model, true).is_ok(), "{id}");
    }
    // confirm이 있어도 명시 차단·정확 허용목록은 우회할 수 없다.
    let cerebras = def("cerebras");
    assert!(check_call(cerebras, cerebras.base_url, "llama-3.3-70b", true).is_err());
    let custom = def("custom");
    assert!(check_call(custom, "https://example.com/v1", "glm-5.3-flash", true).is_err());
    // custom으로 공식 호스트를 등록해 업체별 허용목록을 우회할 수 없다.
    for host in [
        "api.z.ai",
        "generativelanguage.googleapis.com",
        "api.groq.com",
        "openrouter.ai",
        "api.cerebras.ai",
        "api.cohere.com",
    ] {
        let url = format!("https://{host}/v1");
        assert!(check_base_url(custom, &url).is_err(), "{host}");
        assert!(
            check_call(custom, &url, "glm-4.7-flash", true).is_err(),
            "{host}"
        );
    }
    assert!(check_base_url(custom, "https://localhost:1234/v1").is_err());
    assert!(check_base_url(custom, "https://127.0.0.1:1234/v1").is_err());
}

#[test]
fn custom_unknown_or_paid_model_blocked_even_with_confirm() {
    // 확인 한 번으로 허용목록을 건너뛰던 우회 차단: 임의·유료·미검증
    // 모델명은 저장(check_model)도, confirm 있는 호출(check_call)도 막힌다.
    let c = def("custom");
    let base = "https://example.com/v1";
    for bad in [
        "some-model",
        "m",
        "gpt-4o",
        "openai/gpt-4o",
        "anthropic/claude-sonnet-4",
        "gemini-2.5-flash",
        "glm-4.8-flash",
        "llama-3.3-70b",
        "gpt-oss-20b",
        "command-r-plus-08-2024",
        // :free 형태 위장도 custom에서 막힌다(업체/모델:free 포함).
        "openai/gpt-4o:free",
        "gpt-4o:free",
        "openai/gpt-4o:free:free",
        // 허용 모델명에 접미사·공백을 붙인 변형도 정확 일치가 아니다.
        "gpt-oss-120bx",
        "gpt-oss-120b x",
    ] {
        let e = check_model(c, base, bad).unwrap_err();
        assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{bad}: {e}");
        assert!(e.contains("확인(confirm)해도"), "{bad}: {e}");
        assert!(check_call(c, base, bad, true).is_err(), "{bad}");
        assert!(check_call(c, base, bad, false).is_err(), "{bad}");
    }
}

#[test]
fn custom_arbitrary_free_suffix_blocked_openrouter_free_only() {
    // 임의 <업체>/<모델>:free는 custom에서 무료 근거가 아니다.
    // 공식 OpenRouter 칸에서만 :free 형태를 허용한다.
    let c = def("custom");
    let base = "https://example.com/v1";
    for bad in [
        "openai/gpt-4o:free",
        "meta-llama/llama-3.3-70b-instruct:free",
        "anthropic/claude-sonnet-4:free",
        "some-vendor/some-model:free",
        "glm/glm-5.3-flash:free",
    ] {
        let e = check_model(c, base, bad).unwrap_err();
        assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{bad}: {e}");
        assert!(check_call(c, base, bad, true).is_err(), "{bad}");
        assert!(check_call(c, base, bad, false).is_err(), "{bad}");
    }
    // openrouter/free만 예외로 모델명 검사를 통과한다(confirm은 여전히 필수).
    assert!(check_model(c, base, "openrouter/free").is_ok());
    assert!(check_call(c, base, "openrouter/free", false).is_err());
    assert!(check_call(c, base, "openrouter/free", true).is_ok());
    // 같은 :free 모델명도 공식 OpenRouter 칸에서는 통과한다(대조).
    let o = def("openrouter");
    assert!(check_model(o, o.base_url, "meta-llama/llama-3.3-70b-instruct:free").is_ok());
}

#[test]
fn custom_known_free_names_still_need_confirm_every_call() {
    // 검증된 무료 모델명(전 업체 정확 허용목록 합집합)과 openrouter/free는
    // 모델명 검사를 통과하지만, 호스트 무료 보장이 없어 confirm 없이는
    // 매 호출 차단되고 confirm이 있어야만 통과한다.
    let c = def("custom");
    let base = "https://example.com/v1";
    let mut allowed: Vec<&str> = crate::providers::PROVIDERS
        .iter()
        .flat_map(|p| safety_model_ceiling(p.id).iter().copied())
        .collect();
    allowed.push("openrouter/free");
    for ok in allowed {
        assert!(check_model(c, base, ok).is_ok(), "{ok}");
        let e = check_call(c, base, ok, false).unwrap_err();
        assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{ok}: {e}");
        assert!(e.contains("강한 비용 경고"), "{ok}: {e}");
        assert!(check_call(c, base, ok, true).is_ok(), "{ok}");
    }
    // 대소문자 무시 정확 일치, 명시 차단은 confirm 있어도 그대로 차단.
    assert!(check_call(c, base, "GPT-OSS-120B", true).is_ok());
    assert!(check_call(c, base, "glm-5.3-flash", true).is_err());
    // ollama는 로컬 모델명만 허용한다(클라우드 패턴은 아래 전용 테스트).
    let o = def("ollama");
    assert!(check_model(o, o.base_url, "some-local-model").is_ok());
}

#[test]
fn ollama_cloud_models_blocked_local_allowed() {
    // localhost 경유 클라우드 모델은 과금 경로라 저장·호출 모두 차단.
    // 공식 명명: :cloud 태그(gemma4:cloud)·-cloud 접미사(gpt-oss:120b-cloud).
    let o = def("ollama");
    for bad in [
        "gemma4:cloud",
        "gpt-oss:120b-cloud",
        "gpt-oss:20b-cloud",
        "qwen3-coder:480b-cloud",
        "user/model:cloud",
        "GEMMA4:CLOUD",
        " gpt-oss:120b-Cloud ",
    ] {
        let e = check_model(o, o.base_url, bad).unwrap_err();
        assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{bad}: {e}");
        assert!(e.contains("클라우드 모델"), "{bad}: {e}");
        assert!(check_call(o, o.base_url, bad, true).is_err(), "{bad}");
        assert!(check_call(o, o.base_url, bad, false).is_err(), "{bad}");
    }
    // 로컬 설치 모델은 그대로 허용(cloud가 접미사가 아닌 이름 포함).
    for ok in [
        "qwen3:8b",
        "some-local-model",
        "cloudy:8b",
        "model:cloudy",
        "model-cloudy",
        "model:8b-cloudx",
    ] {
        assert!(check_model(o, o.base_url, ok).is_ok(), "{ok}");
        assert!(check_call(o, o.base_url, ok, false).is_ok(), "{ok}");
    }
}

#[test]
fn manifest_allow_models_match_guard() {
    // 허용목록 원본은 매니페스트 allowModels이고, 코드 안전 상한과
    // 같아야 한다. 한쪽만 넓히면 교집합 판정에서 막히거나 이 테스트가
    // 실패한다(유료 모델이 다시 통과할 수 없다).
    let manifests = crate::manifest::bundled_manifests().expect("매니페스트 검증");
    for m in &manifests {
        let id = m["id"].as_str().unwrap();
        let allow: Vec<String> = m["allowModels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_lowercase())
            .collect();
        match id {
            "openrouter" => assert_eq!(allow, ["openrouter/free", "*:free"]),
            "ollama" => assert_eq!(allow, ["*"]),
            "custom" => assert_eq!(allow.len(), 1),
            _ => {
                let guard: Vec<&str> = safety_model_ceiling(id).to_vec();
                assert_eq!(allow, guard, "{id} 매니페스트/가드 허용목록 불일치");
                // 매니페스트 허용 모델은 실제로 가드를 통과해야 한다.
                let d = def(id);
                let base = if id == "cloudflare" {
                    "https://api.cloudflare.com/client/v4/accounts/abc123/ai/v1"
                } else {
                    d.base_url
                };
                for model in &allow {
                    assert!(check_model(d, base, model).is_ok(), "{id} {model}");
                }
            }
        }
        // 명시 차단 모델이 어느 업체 허용목록에도 없어야 한다.
        for denied in EXPLICIT_DENY {
            assert!(!allow.iter().any(|a| a == denied), "{id} {denied}");
        }
    }
    // glm 매니페스트 deny 패턴에 유료 모델이 명시돼 있어야 한다.
    let glm = manifests.iter().find(|m| m["id"] == "glm").unwrap();
    let deny: Vec<&str> = glm["denyModelPatterns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(deny.contains(&"glm-5.3-flash"), "{deny:?}");
    // ollama 매니페스트 deny 패턴에 클라우드 패턴 2종이 명시돼 있어야 한다.
    let ollama = manifests.iter().find(|m| m["id"] == "ollama").unwrap();
    let ollama_deny: Vec<&str> = ollama["denyModelPatterns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(ollama_deny, ["*:cloud", "*-cloud"]);
    // 전 업체 verifiedAt은 2026-12-18 재조사 기준일이어야 한다.
    for m in &manifests {
        assert_eq!(m["verifiedAt"].as_str(), Some("2026-12-18"), "{}", m["id"]);
    }
}

#[test]
fn official_host_exact_match_only() {
    // 업체별 공식 호스트만 통과하고, 다른 업체 호스트·임의 호스트는 막힌다(C1).
    for d in crate::providers::PROVIDERS {
        let Some(host) = official_host(d.id) else {
            continue;
        };
        assert!(
            check_base_url(d, &format!("https://{host}/v1")).is_ok(),
            "{} 공식 호스트 통과",
            d.id
        );
        assert!(
            check_base_url(d, "https://evil.example.com/v1").is_err(),
            "{} 임의 호스트 차단",
            d.id
        );
        assert!(
            check_base_url(d, &format!("https://{host}.evil.example.com/v1")).is_err(),
            "{} 유사 호스트 차단",
            d.id
        );
        assert!(
            check_base_url(d, &format!("http://{host}/v1")).is_err(),
            "{} http 차단",
            d.id
        );
    }
    // 대소문자는 호스트 규격대로 허용, 443 포트는 허용, 다른 포트는 차단.
    let groq = def("groq");
    assert!(check_base_url(groq, "https://API.GROQ.COM/openai/v1").is_ok());
    assert!(check_base_url(groq, "https://api.groq.com:443/openai/v1").is_ok());
    assert!(check_base_url(groq, "https://api.groq.com:8443/openai/v1").is_err());
    // 다른 업체의 공식 호스트로 바꿔치기해도 막힌다.
    assert!(check_base_url(groq, "https://api.cerebras.ai/v1").is_err());
    assert!(check_base_url(def("gemini"), "https://aiplatform.googleapis.com/v1").is_err());
}

#[test]
fn url_bypass_attempts_blocked() {
    let groq = def("groq");
    for url in [
        "https://api.groq.com@evil.example.com/v1", // userinfo 위장
        "https://user:pass@api.groq.com/v1",        // userinfo 자체 거부
        "https://api.groq.com.evil.example.com/v1",
        "https://evil.example.com#@api.groq.com/v1", // 프래그먼트
        "https://api.groq.com/v1?next=https://evil.example.com", // 쿼리
        "https://api.groq.com/v1#frag",
        "https://api%2egroq.com/v1", // 인코딩 호스트
        "https:\\\\api.groq.com\\v1",
        "https://api.groq.com./v1", // 끝점 호스트
        "//api.groq.com/v1",
        "api.groq.com/v1",
        "https://api.groq.com:0/v1",
        "https://api.groq.com:99999/v1",
        "https://api.groq.com:abc/v1",
    ] {
        assert!(check_base_url(groq, url).is_err(), "차단돼야 함: {url}");
    }
}

#[test]
fn local_http_exact_host_only() {
    let o = def("ollama");
    assert!(check_base_url(o, "http://localhost:11434/v1").is_ok());
    assert!(check_base_url(o, "http://127.0.0.1:11434/v1").is_ok());
    assert!(check_base_url(o, "https://localhost:11434/v1").is_ok());
    assert!(check_base_url(o, "http://LOCALHOST:11434/v1").is_ok());
    // 로컬로 위장한 외부 호스트 전부 차단(C2).
    for url in [
        "http://localhost.evil.example.com:11434/v1",
        "http://localhost@evil.example.com/v1",
        "http://127.0.0.1.evil.example.com/v1",
        "http://127.0.0.1@evil.example.com/v1",
        "http://evil.example.com@localhost.evil.example.com/v1",
        "http://[::1]:11434/v1",
        "http://0.0.0.0:11434/v1",
        "http://192.168.0.10:11434/v1",
        "https://ollama.example.com/v1",
    ] {
        assert!(check_base_url(o, url).is_err(), "차단돼야 함: {url}");
    }
    // 고정 업체는 로컬 주소로도 키를 보내지 않는다.
    let groq = def("groq");
    assert!(check_base_url(groq, "http://localhost:11434/v1").is_err());
    assert!(check_base_url(groq, "https://localhost/v1").is_err());
}

#[test]
fn custom_arbitrary_https_only() {
    let c = def("custom");
    assert!(check_base_url(c, "https://example.com/v1").is_ok());
    assert!(check_base_url(c, "https://api.some-vendor.example:8443/v1").is_ok());
    assert!(check_base_url(c, "https://8.8.8.8/v1").is_ok());
    assert!(check_base_url(c, "http://example.com/v1").is_err());
    assert!(check_base_url(c, "http://localhost:1234/v1").is_err());
    assert!(check_base_url(c, "https://example.com@evil.example.com/v1").is_err());
    assert!(check_base_url(c, "https://example.com/v1?key=x").is_err());
}

#[test]
fn custom_local_private_host_variants_blocked() {
    // 로컬·사설 주소의 표기 변형 전부 차단(키 유출·로컬 우회 방지).
    let c = def("custom");
    for url in [
        "https://localhost:1234/v1",
        "https://foo.localhost:1234/v1",
        "https://127.0.0.1:1234/v1",
        "https://127.1:1234/v1",
        "https://127.0.1:1234/v1",
        "https://127.5.6.7:1234/v1",
        "https://0.0.0.0:1234/v1",
        "https://0.1:1234/v1",
        "https://2130706433:1234/v1",
        "https://0x7f000001:1234/v1",
        "https://017700000001:1234/v1",
        "https://10.0.0.5/v1",
        "https://172.16.0.5/v1",
        "https://172.31.255.255/v1",
        "https://192.168.0.10/v1",
        "https://169.254.169.254/v1",
        "https://100.64.0.1/v1",
        "https://[::1]:1234/v1",
        "https://[::]:1234/v1",
        "https://[::ffff:127.0.0.1]:1234/v1",
        "https://[::ffff:7f00:1]:1234/v1",
        "https://[0:0:0:0:0:ffff:127.0.0.1]:1234/v1",
        "https://[fe80::1]:1234/v1",
        "https://[fd00::1]:1234/v1",
        "https://[ff02::1]:1234/v1",
    ] {
        assert!(check_base_url(c, url).is_err(), "차단돼야 함: {url}");
        assert!(
            check_call(c, url, "gpt-oss-120b", true).is_err(),
            "confirm 있어도 차단: {url}"
        );
    }
    // 공개 주소는 그대로 허용한다(과차단 방지 대조).
    for url in [
        "https://example.com/v1",
        "https://172.32.0.1/v1",
        "https://192.169.0.1/v1",
        "https://[2606:4700:4700::1111]/v1",
        "https://[::ffff:8.8.8.8]/v1",
    ] {
        assert!(check_base_url(c, url).is_ok(), "허용돼야 함: {url}");
    }
}

#[test]
fn manifest_allow_beyond_ceiling_still_blocked() {
    // 매니페스트만 넓혀서는 모델이 열리지 않는다: 상한 밖 모델은
    // 매니페스트 허용목록에 있어도 차단되고, 상한 안 모델도
    // 매니페스트에 없으면 차단된다(교집합).
    let ceiling = safety_model_ceiling("glm");
    let widened = vec![
        "glm-4.7-flash".to_string(),
        "glm-5.3-flash".to_string(),
        "glm-9.9-flash".to_string(),
    ];
    assert!(exact_allowed(ceiling, &widened, "glm-4.7-flash"));
    assert!(!exact_allowed(ceiling, &widened, "glm-5.3-flash"));
    assert!(!exact_allowed(ceiling, &widened, "glm-9.9-flash"));
    assert!(!exact_allowed(ceiling, &[], "glm-4.7-flash"));
    // 실제 도출 경로: 매니페스트 허용목록이 그대로 쓰인다.
    assert_eq!(
        manifest_allow_models("glm"),
        ["glm-4.7-flash", "glm-4.5-flash", "glm-4.6v-flash"]
    );
    assert!(manifest_allow_models("없는업체").is_empty());
    // 매니페스트 명시 차단 정확 항목 도출(glm-5.3-flash).
    assert_eq!(manifest_exact_deny("glm"), ["glm-5.3-flash"]);
    assert!(manifest_exact_deny("groq").is_empty());
}

#[test]
fn login_auth_provider_explicitly_blocked() {
    // auth.type=login 업체는 주소·모델이 맞아도 명시 차단된다.
    let mut d = *def("groq");
    d.auth = crate::manifest::AuthKind::Login;
    for result in [
        check_base_url(&d, d.base_url),
        check_model(&d, d.base_url, d.model),
        check_call(&d, d.base_url, d.model, true),
    ] {
        let e = result.unwrap_err();
        assert!(e.starts_with("COST_GUARD_BLOCKED:"), "{e}");
        assert!(e.contains("로그인 방식"), "{e}");
    }
}

#[test]
fn default_models_pass_guard_except_cloudflare_placeholder() {
    for d in crate::providers::PROVIDERS {
        if d.id == "custom" {
            continue; // 주소·모델 직접 입력 칸
        }
        let r = check_model(d, d.base_url, d.model);
        if d.id == "cloudflare" {
            assert!(
                r.is_err(),
                "cloudflare 기본 주소는 자리표시자라 막혀야 한다"
            );
        } else {
            assert!(r.is_ok(), "{} 기본 모델이 가드에 막힘: {:?}", d.id, r);
        }
    }
}
