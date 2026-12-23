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
        // BR2: 조건부 확인 가능 차단만 표식을 단다.
        assert!(
            e.starts_with("COST_GUARD_BLOCKED:[확인 가능] "),
            "{id}: {e}"
        );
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
        // BR2: 경성 차단은 확인 가능 표식이 없다.
        assert!(!e.contains("[확인 가능]"), "{bad}: {e}");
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
fn ollama_show_verdict_detects_remote_alias() {
    use OllamaShowVerdict::{NotRemote, Remote, Unverified};
    for (status, body, want) in [
        (200, r#"{"remote_host":"https://ollama.com:443"}"#, Remote),
        (200, r#"{"remote_model":"gpt-oss:120b"}"#, Remote),
        (200, r#"{"remoteHost":"https://ollama.com"}"#, Remote),
        // 빈 표시·표시 없음은 로컬이다.
        (200, r#"{"remote_host":"","remote_model":null}"#, NotRemote),
        (200, r#"{"details":{"family":"qwen3"}}"#, NotRemote),
        // 모델이 없거나 /api/show가 없는 서버는 막지 않는다.
        (404, r#"{"error":"model 'x' not found"}"#, NotRemote),
        (405, "", NotRemote),
        // 해석하지 못한 응답은 로컬로 단정하지 않는다.
        (200, "", Unverified),
        (200, "[]", Unverified),
        (403, r#"{"error":"disabled"}"#, Unverified),
        (500, r#"{"error":"x"}"#, Unverified),
    ] {
        assert_eq!(ollama_show_verdict(status, body), want, "{status} {body}");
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
        // 공식 호스트+공식 경로(매니페스트 기본 주소)만 통과한다.
        // cloudflare 기본 주소는 계정ID 자리표시자라 실제 계정 구간으로 바꾼다.
        let official = if d.id == "cloudflare" {
            "https://api.cloudflare.com/client/v4/accounts/abc123/ai/v1".to_string()
        } else {
            d.base_url.to_string()
        };
        assert!(
            check_base_url(d, &official).is_ok(),
            "{} 공식 호스트·경로 통과",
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
    // 매니페스트 deny 패턴 도출(glm 정확 차단 + 관용구 *).
    assert_eq!(manifest_deny_patterns("glm"), ["glm-5.3-flash", "*"]);
    assert_eq!(manifest_deny_patterns("groq"), ["*"]);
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

#[test]
fn official_path_exact_match_only() {
    // 결함10: 호스트만 맞고 경로가 틀린 주소는 저장·호출 모두 차단.
    for d in crate::providers::PROVIDERS {
        let Some(host) = official_host(d.id) else {
            continue;
        };
        let Some(path) = official_path(d.id) else {
            continue;
        };
        // 매니페스트 기본 주소 경로와 코드 표가 어긋나면 실패한다.
        if d.id == "cloudflare" {
            assert!(
                d.base_url.contains("/client/v4/accounts/"),
                "{}",
                d.base_url
            );
            assert!(d.base_url.ends_with("/ai/v1"), "{}", d.base_url);
        } else {
            assert_eq!(d.base_url, format!("https://{host}{path}"), "{}", d.id);
        }
        for bad_path in [
            "/v1/wrong",
            "/wrong",
            "",
            "/",
            "/v1/chat/completions",
            "//v1",
            "/./v1",
            "/../v1",
            "/%76%31",
        ] {
            // 공식 경로 자체와 같은 경우는 제외(예: /v1이 정답인 업체).
            if bad_path == path {
                continue;
            }
            let url = format!("https://{host}{bad_path}");
            assert!(
                check_base_url(d, &url).is_err(),
                "{} 경로 차단: {url}",
                d.id
            );
        }
        // 끝 슬래시 1개는 허용한다(호출 URL 조립이 슬래시를 정리함).
        if d.id != "cloudflare" {
            assert!(
                check_base_url(d, &format!("https://{host}{path}/")).is_ok(),
                "{}",
                d.id
            );
        }
    }
    // 대표 오입력: groq에 /v1만, gemini에 /v1beta, cohere에 /v1.
    assert!(check_base_url(def("groq"), "https://api.groq.com/v1").is_err());
    assert!(check_base_url(
        def("gemini"),
        "https://generativelanguage.googleapis.com/v1beta"
    )
    .is_err());
    assert!(check_base_url(def("cohere"), "https://api.cohere.com/v1").is_err());
    let e = check_base_url(def("groq"), "https://api.groq.com/v1").unwrap_err();
    assert!(e.contains("경로"), "{e}");
    assert!(e.contains("https://api.groq.com/openai/v1"), "{e}");
    // cloudflare 계정 구간: 실제 구간만 허용, 자리표시자·추가 구간 차단.
    let cf = def("cloudflare");
    assert!(check_base_url(
        cf,
        "https://api.cloudflare.com/client/v4/accounts/abc-123_X/ai/v1"
    )
    .is_ok());
    for bad in [
        "https://api.cloudflare.com/client/v4/accounts/계정ID/ai/v1",
        "https://api.cloudflare.com/client/v4/accounts//ai/v1",
        "https://api.cloudflare.com/client/v4/accounts/a/b/ai/v1",
        "https://api.cloudflare.com/client/v4/accounts/abc/ai/v2",
        "https://api.cloudflare.com/client/v4/accounts/abc/ai/v1/extra",
    ] {
        assert!(check_base_url(cf, bad).is_err(), "{bad}");
    }
    // 예외: custom·ollama는 경로 자유(화면에서 절차 고지).
    assert!(check_base_url(def("custom"), "https://example.com/any/path/v9").is_ok());
    assert!(check_base_url(def("ollama"), "http://127.0.0.1:11434/any/path").is_ok());
}

#[test]
fn custom_nat64_and_embedded_ipv4_ranges_blocked() {
    // BD2: NAT64·6to4·Teredo·IPv4 호환 표기는 품은 주소가 공개여도
    // 변환·터널 경유 우회로라 대역 전체를 막는다.
    let c = def("custom");
    for url in [
        "https://[64:ff9b::127.0.0.1]/v1",
        "https://[64:ff9b::8.8.8.8]/v1",
        "https://[64:ff9b:1::a9fe:a9fe]/v1",
        "https://[2002:7f00:1::]/v1",
        "https://[2001:0:4136:e378:8000:63bf:3fff:fdd2]/v1",
        "https://[::8.8.8.8]/v1",
        "https://[100::1]/v1",
        "https://[2001:db8::1]/v1",
    ] {
        assert!(check_base_url(c, url).is_err(), "차단돼야 함: {url}");
    }
    assert!(check_base_url(c, "https://[2606:4700:4700::1111]/v1").is_ok());
}

#[test]
fn resolved_ip_blocked_covers_rebinding_targets() {
    // BD2: DNS 해석 결과 판정(리졸버 필터의 기준).
    for ip in [
        "127.0.0.1",
        "10.0.0.5",
        "172.16.0.5",
        "192.168.0.10",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "fe80::1",
        "fd00::1",
        "64:ff9b::a9fe:a9fe",
        "64:ff9b::808:808",
        "::ffff:127.0.0.1",
        "2002:7f00:1::",
    ] {
        assert!(
            resolved_ip_blocked(ip.parse().unwrap()),
            "차단돼야 함: {ip}"
        );
    }
    for ip in [
        "8.8.8.8",
        "1.1.1.1",
        "2606:4700:4700::1111",
        "::ffff:8.8.8.8",
    ] {
        assert!(
            !resolved_ip_blocked(ip.parse().unwrap()),
            "허용돼야 함: {ip}"
        );
    }
}

#[test]
fn special_ranges_dh2_blocked_without_public_overblock() {
    // DH2 결함1: 누락 특수대역 차단 + 정상 공인 오차단 회귀.
    let c = def("custom");
    for url in [
        "https://[fec0::1]/v1",
        "https://[feff::1]/v1",
        "https://[::ffff:0:127.0.0.1]/v1",
        "https://[::ffff:0:808:808]/v1", // 변환 표기는 공개 주소여도 차단
        "https://[2001::1]/v1",          // Teredo 대역 잔여
        "https://[2001:2::1]/v1",        // 벤치마크
        "https://[2001:20::1]/v1",       // ORCHIDv2
        "https://[2001:30::1]/v1",       // 드론 식별
        "https://[2001:1::3]/v1",        // /23 잔여(예외 아님)
        "https://[2001:4:113::1]/v1",    // AS112 예외 경계 밖
        "https://[5f00::1]/v1",          // SRv6 SID
        "https://[3fff::1]/v1",          // 문서용 3fff::/20(EK2)
        "https://[3fff:0fff::1]/v1",     // 문서용 /20 상단 경계 안
        "https://192.0.0.1/v1",
        "https://192.0.0.170/v1", // NAT64 DNS64
        "https://192.0.2.1/v1",   // TEST-NET-1
        "https://198.51.100.1/v1",
        "https://203.0.113.1/v1",
        "https://192.88.99.1/v1", // 폐기 6to4 릴레이
        "https://240.0.0.1/v1",
        "https://255.255.255.255/v1",
    ] {
        assert!(check_base_url(c, url).is_err(), "차단돼야 함: {url}");
    }
    // 정상 공인·전역 도달 가능 예외는 허용한다(오차단 회귀).
    for url in [
        "https://8.8.8.8/v1",
        "https://203.0.1.1/v1",    // TEST-NET-3 /24 밖 공인
        "https://198.51.1.1/v1",   // TEST-NET-2 /24 밖 공인
        "https://192.0.1.1/v1",    // 192.0.0.0/24·192.0.2.0/24 밖
        "https://192.31.196.1/v1", // AS112 전역
        "https://192.52.193.1/v1", // AMT 전역
        "https://192.175.48.1/v1", // AS112 전역
        "https://192.0.0.9/v1",    // PCP 애니캐스트 전역
        "https://192.0.0.10/v1",   // TURN 애니캐스트 전역
        "https://[2606:4700:4700::1111]/v1",
        "https://[2001:4860:4860::8888]/v1", // /23 밖 공인
        "https://[2001:1::1]/v1",
        "https://[2001:1::2]/v1",
        "https://[2001:3::1]/v1",
        "https://[2001:4:112::1]/v1",
        "https://[::ffff:8.8.8.8]/v1",
        "https://[2620:4f:8000::1]/v1", // AS112 전역
        "https://[3fff:1000::1]/v1",    // 3fff::/20 경계 밖 공인(EK2)
        "https://[3ffe::1]/v1",         // 3fff::/20 아래쪽 공인
    ] {
        assert!(check_base_url(c, url).is_ok(), "허용돼야 함: {url}");
    }
    // 리졸버 판정(resolved_ip_blocked)도 같은 기준이다.
    for ip in [
        "fec0::1",
        "::ffff:0:7f00:1",
        "2001:20::1",
        "2001:1::3",
        "5f00::1",
        "3fff::1",
        "3fff:0abc::1",
        "192.88.99.2",
        "203.0.113.9",
    ] {
        assert!(resolved_ip_blocked(ip.parse().unwrap()), "차단: {ip}");
    }
    for ip in [
        "2001:4860::8888",
        "2001:1::1",
        "203.0.1.1",
        "192.0.0.9",
        "3fff:1000::1",
        "3ffe::1",
    ] {
        assert!(!resolved_ip_blocked(ip.parse().unwrap()), "허용: {ip}");
    }
}

#[test]
fn deny_wildcard_pattern_applies_at_runtime_dk2() {
    // DK2 결함2: deny 접미사 패턴이 런타임에서 무시되면 안 된다.
    assert!(deny_pattern_matches("*-flash", "glm-4.7-flash"));
    assert!(deny_pattern_matches("*:cloud", "gemma4:cloud"));
    assert!(deny_pattern_matches("*-cloud", "gpt-oss:120b-cloud"));
    assert!(!deny_pattern_matches("*-flash", "glm-4.7-flash-lite"));
    assert!(!deny_pattern_matches("*:free", "openai/gpt-oss-120b"));
    // deny `*`는 "허용목록만 통과" 관용구라 그 자체로 막지 않는다.
    assert!(!deny_pattern_matches("*", "openai/gpt-oss-120b"));
    // 정확 항목은 정확 일치만 막는다.
    assert!(deny_pattern_matches("glm-5.3-flash", "glm-5.3-flash"));
    assert!(!deny_pattern_matches("glm-5.3-flash", "glm-5.3-flash-lite"));
    // custom은 전 업체 deny를 합쳐 본다: ollama 클라우드 접미사
    // 패턴이 custom 칸에서도 명시 차단으로 걸린다.
    let custom = def("custom");
    let e = check_model(custom, "https://api.example.com/v1", "gemma4:cloud").unwrap_err();
    assert!(e.contains("명시 차단"), "{e}");
    // ollama에도 매니페스트 deny 패턴이 적용된다.
    let ollama = def("ollama");
    assert!(check_model(ollama, ollama.base_url, "gemma4:cloud").is_err());
    assert!(check_model(ollama, ollama.base_url, "llama3.1:8b").is_ok());
}
