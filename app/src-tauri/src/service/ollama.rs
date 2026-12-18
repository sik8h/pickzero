//! 로컬 Ollama 감지(127.0.0.1:11434 고정, SSRF 방지).

use crate::types::OllamaDetectResult;

/// Ollama 감지 대상. 사용자 입력으로 바꿀 수 없게 고정한다(SSRF 방지).
pub(super) const OLLAMA_DETECT_BASE: &str = "http://127.0.0.1:11434";
/// 감지 타임아웃. 로컬 응답이 없으면 화면을 오래 막지 않게 짧게 잡는다.
const OLLAMA_DETECT_TIMEOUT_SECS: u64 = 2;

/// /api/tags 응답에서 모델 이름 목록을 뽑는다. 형식이 다르면 None.
pub(super) fn parse_ollama_tags(value: &serde_json::Value) -> Option<Vec<String>> {
    let items = value.get("models")?.as_array()?;
    let mut models: Vec<String> = Vec::new();
    for item in items {
        let name = item
            .get("name")
            .and_then(serde_json::Value::as_str)
            .or_else(|| item.get("model").and_then(serde_json::Value::as_str));
        if let Some(name) = name {
            let name = name.trim();
            // 클라우드 모델(:cloud/-cloud)은 감지 칩에 표시·선택되지
            // 않게 여기서 제외한다(0.6.2 보안 감사 L3). 저장·호출
            // 가드(guard::check_model)와 같은 패턴을 쓴다.
            if !name.is_empty()
                && !crate::guard::ollama_cloud_model(&name.to_lowercase())
                && name.chars().count() <= 200
                && !name.chars().any(char::is_control)
                && !models.iter().any(|m| m == name)
            {
                models.push(name.to_string());
            }
        }
        if models.len() >= 200 {
            break;
        }
    }
    Some(models)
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
        ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(
                OLLAMA_DETECT_TIMEOUT_SECS,
            )))
            .http_status_as_error(false)
            .proxy(None)
            .max_redirects(0)
            .build()
            .into()
    });
    let base = base.trim_end_matches('/');
    match ollama_get_json(agent, &format!("{base}/api/tags")) {
        Ok(value) => match parse_ollama_tags(&value) {
            Some(models) => {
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
                    version,
                    message: None,
                    mock: false,
                }
            }
            None => OllamaDetectResult {
                running: false,
                models: Vec::new(),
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
            version: None,
            message: Some(format!("127.0.0.1:11434 연결에 실패했습니다({reason}).")),
            mock: false,
        },
    }
}
