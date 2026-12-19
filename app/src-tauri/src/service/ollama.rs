//! 로컬 Ollama 감지(127.0.0.1:11434 고정, SSRF 방지).

use crate::types::OllamaDetectResult;

/// Ollama 감지 대상. 사용자 입력으로 바꿀 수 없게 고정한다(SSRF 방지).
pub(super) const OLLAMA_DETECT_BASE: &str = "http://127.0.0.1:11434";
/// 감지 타임아웃. 로컬 응답이 없으면 화면을 오래 막지 않게 짧게 잡는다.
const OLLAMA_DETECT_TIMEOUT_SECS: u64 = 2;

/// 감지 응답 항목이 원격(클라우드) 모델임을 스스로 표시하는지 본다.
/// 원격 호스트·원격 모델명을 담은 필드가 비어 있지 않게 있으면
/// 이름이 별칭으로 바뀌어 있어도 클라우드로 취급해 제외한다.
/// 그런 필드가 없는 응답에서는 이름 패턴 판정만 남는다.
fn ollama_remote_marked(item: &serde_json::Value) -> bool {
    const REMOTE_FIELDS: &[&str] = &["remote_host", "remote_model", "remoteHost", "remoteModel"];
    REMOTE_FIELDS.iter().any(|field| match item.get(field) {
        Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Null) | None => false,
        Some(_) => true,
    })
}

/// 항목의 표시 이름: name·model 중 비어 있지 않은 첫 값(EL2).
/// name이 빈 문자열이면 model로 넘어간다(종전에는 빈 name이
/// model을 가려 항목이 사라졌다).
fn ollama_item_name(item: &serde_json::Value) -> Option<&str> {
    ["name", "model"].into_iter().find_map(|field| {
        item.get(field)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
    })
}

/// name·model 양쪽 패턴 검사(EL2): 표시 이름이 로컬이어도 다른
/// 쪽이 클라우드 패턴이면 클라우드로 취급해 제외한다.
fn ollama_cloud_named(item: &serde_json::Value) -> bool {
    ["name", "model"].into_iter().any(|field| {
        item.get(field)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .is_some_and(|name| crate::guard::ollama_cloud_model(&name.to_lowercase()))
    })
}

/// /api/tags 응답에서 로컬 모델 이름 목록·클라우드 제외 개수·
/// 200개 절단 여부를 뽑는다. 형식이 다르면 None. 제외 판정은
/// 이름 패턴(:cloud/-cloud, 저장·호출 가드와 같은 규칙, name·model
/// 양쪽)과 원격 표시 필드 두 가지다. 이름 패턴 기준 차단은
/// 별칭으로 바꾼 클라우드 모델까지 막지는 못하므로, 화면·
/// 매니페스트 문구도 그 한계를 함께 알린다. 절단은 상한을 넘는
/// 고유 로컬 모델이 실제로 있을 때만 true다(정확히 200개·중복·
/// 제외 항목은 절단이 아니다, EL2).
pub(super) fn parse_ollama_tags(value: &serde_json::Value) -> Option<(Vec<String>, usize, bool)> {
    let items = value.get("models")?.as_array()?;
    // 제외 판정을 먼저 전수 수집한다(DR2): 같은 이름(대소문자 무시)이
    // 로컬 항목과 원격 항목으로 함께 와도 순서와 무관하게 제외가
    // 이기고, 이름이 없거나 형식이 깨진 원격 표시 항목도 제외
    // 개수에서 빠지지 않는다(과소 계수 해소).
    let mut excluded_keys: Vec<String> = Vec::new();
    let mut unnamed_excluded = 0usize;
    for item in items {
        let name = ollama_item_name(item);
        if ollama_cloud_named(item) || ollama_remote_marked(item) {
            match name {
                // 대소문자만 다른 중복은 한 번만 센다(과대 계수 해소).
                Some(name) => {
                    let key = name.to_lowercase();
                    if !excluded_keys.contains(&key) {
                        excluded_keys.push(key);
                    }
                }
                // 이름 없는 원격 항목은 서로 같은 모델인지 알 수 없어
                // 항목마다 센다.
                None => unnamed_excluded += 1,
            }
        }
    }
    let mut models: Vec<String> = Vec::new();
    let mut models_truncated = false;
    for item in items {
        let Some(name) = ollama_item_name(item) else {
            continue;
        };
        if name.chars().count() > 200 || name.chars().any(char::is_control) {
            continue;
        }
        let lower = name.to_lowercase();
        if excluded_keys.contains(&lower) {
            continue;
        }
        if models.iter().any(|m| m.to_lowercase() == lower) {
            continue;
        }
        // 로컬 목록은 최대 200개까지만 보낸다. 상한을 넘는 고유
        // 로컬 모델이 있을 때만 절단으로 표시한다(EL2).
        if models.len() < 200 {
            models.push(name.to_string());
        } else {
            models_truncated = true;
        }
    }
    Some((
        models,
        excluded_keys.len() + unnamed_excluded,
        models_truncated,
    ))
}

/// 로컬 Ollama JSON GET. 오류는 화면 안내용 짧은 사유로만 돌려준다.
fn ollama_get_json(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value, String> {
    let mut response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::Timeout(_) => "응답 시간 초과".to_string(),
        _ => "연결 실패".to_string(),
    })?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status} 응답"));
    }
    let text = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|_| "응답 읽기 실패".to_string())?;
    serde_json::from_str(&text).map_err(|_| "응답 형식 오류".to_string())
}

/// 지정 주소(운영에서는 127.0.0.1:11434 고정, 시험에서는 모의 서버)에서
/// Ollama 실행 여부와 설치 모델을 확인한다. 버전은 best-effort로만 읽는다.
pub(super) fn detect_ollama_at(base: &str) -> OllamaDetectResult {
    // 감지 전용 공유 에이전트(2초 타임아웃 분리 유지, 연결 재사용).
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        // 전체 2초 안에 DNS·연결·전송·수신 단계 상한도 따로 건다(BD2).
        // 대상은 127.0.0.1 고정이라 재바인딩 리졸버는 필요 없다.
        let stage = Some(std::time::Duration::from_secs(OLLAMA_DETECT_TIMEOUT_SECS));
        ureq::Agent::config_builder()
            .timeout_global(stage)
            .timeout_resolve(stage)
            .timeout_connect(stage)
            .timeout_send_request(stage)
            .timeout_recv_response(stage)
            .timeout_recv_body(stage)
            .timeout_per_read(stage)
            .timeout_per_write(stage)
            .http_status_as_error(false)
            .proxy(None)
            .max_redirects(0)
            .build()
            .into()
    });
    let base = base.trim_end_matches('/');
    match ollama_get_json(agent, &format!("{base}/api/tags")) {
        Ok(value) => match parse_ollama_tags(&value) {
            Some((models, cloud_excluded, models_truncated)) => {
                let version = ollama_get_json(agent, &format!("{base}/api/version"))
                    .ok()
                    .and_then(|v| {
                        v.get("version")
                            .and_then(serde_json::Value::as_str)
                            .map(|s| s.trim().chars().take(50).collect::<String>())
                    })
                    .filter(|s| !s.is_empty());
                OllamaDetectResult {
                    running: true,
                    models,
                    models_truncated,
                    cloud_excluded,
                    version,
                    message: None,
                    mock: false,
                }
            }
            None => OllamaDetectResult {
                running: false,
                models: Vec::new(),
                models_truncated: false,
                cloud_excluded: 0,
                version: None,
                message: Some(
                    "127.0.0.1:11434에서 Ollama 형식의 응답을 받지 못했습니다.".to_string(),
                ),
                mock: false,
            },
        },
        Err(reason) => OllamaDetectResult {
            running: false,
            models: Vec::new(),
            models_truncated: false,
            cloud_excluded: 0,
            version: None,
            message: Some(format!(
                "127.0.0.1:11434 연결에 실패했습니다({reason}). Ollama를 다른 포트(OLLAMA_HOST 등)로 실행 중이면 자동 감지는 기본 포트(11434)만 확인하므로 찾지 못합니다. 그 경우 주소와 모델명을 직접 입력해 주세요."
            )),
            mock: false,
        },
    }
}
