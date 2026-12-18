//! 실제/모의 호출 1건(ureq+rustls)과 업체 응답·오류 해석.

use super::*;

/// 모의 답변. 네트워크를 쓰지 않는다. 미리보기는 마지막 user 메시지 기준이다.
pub fn mock_call(
    candidate: &Candidate,
    messages: &[ChatMessage],
    _api_key: Option<&str>,
) -> Result<String, CallError> {
    let prompt = messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.content.as_str())
        .unwrap_or("");
    // 첨부 결합본이 와도 첨부 본문은 미리보기에 넣지 않는다(기록 저장 방지).
    let question = prompt
        .split("\n\n--- 첨부 파일 시작:")
        .next()
        .unwrap_or(prompt);
    let preview: String = question.chars().take(80).collect();
    Ok(format!(
        "[모의 답변] {} ({})가 답한 것으로 표시합니다. 실제 호출은 하지 않았습니다.\n질문 미리보기: {preview}",
        candidate.def.name, candidate.model
    ))
}

/// 요청 본문. max_tokens=4096을 항상 지정한다.
/// messages는 세션 맥락(최근 user/assistant 배열)+현재 질문이다.
/// 단발 전송이면 user 1건만 들어간다.
pub(super) fn request_body(
    executor: Executor,
    model: &str,
    messages: &[ChatMessage],
) -> serde_json::Value {
    let _ = executor; // 두 경로 모두 같은 필드(model/messages/max_tokens)를 쓴다.
    let messages: Vec<serde_json::Value> = messages
        .iter()
        .map(|m| serde_json::json!({"role": m.role, "content": m.content}))
        .collect();
    serde_json::json!({
        "model": model,
        "messages": messages,
        "max_tokens": MAX_TOKENS
    })
}

/// 일반 호출용 공유 HTTP 에이전트(연결 재사용, 0.6.0). 전체 타임아웃
/// 60초. 프록시·리다이렉트는 비용가드 우회 방지를 위해 끈다.
fn shared_call_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(TIMEOUT_SECS)))
            .http_status_as_error(false)
            .proxy(None)
            .max_redirects(0)
            .build()
            .into()
    })
}

/// 스트리밍용 공유 HTTP 에이전트. 일반 호출과 타임아웃이 달라
/// (전체 300초·읽기 10초·응답 수신 60초) 에이전트를 분리해 재사용한다.
pub(super) fn shared_stream_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(STREAM_GLOBAL_TIMEOUT_SECS)))
            .timeout_per_read(Some(Duration::from_secs(STREAM_READ_TIMEOUT_SECS)))
            .timeout_recv_response(Some(Duration::from_secs(TIMEOUT_SECS)))
            .http_status_as_error(false)
            .proxy(None)
            .max_redirects(0)
            .build()
            .into()
    })
}

/// 실제 호출. openai-compat와 cohere 전용 경로를 나눈다.
/// 키를 보내기 직전에 호스트·모델을 다시 검사한다(C1 호출 시 재검사).
/// api_key는 호출 직전에 해당 업체만 읽은 원문이며 여기서만 쓴다.
pub fn real_call(
    candidate: &Candidate,
    messages: &[ChatMessage],
    api_key: Option<&str>,
) -> Result<String, CallError> {
    if let Err(e) = guard::check_model(candidate.def, &candidate.base_url, &candidate.model) {
        return Err(CallError::new(None, "COST_GUARD_BLOCKED", e));
    }
    let agent = shared_call_agent();
    let base = candidate.base_url.trim_end_matches('/');
    let url = match candidate.def.executor {
        Executor::CohereChat => format!("{base}/chat"),
        Executor::OpenAiCompat => format!("{base}/chat/completions"),
    };
    let body = request_body(candidate.def.executor, &candidate.model, messages);
    let mut request = agent.post(&url);
    if let Some(key) = api_key {
        if !key.is_empty() {
            request = request.header("Authorization", format!("Bearer {key}"));
        }
    }
    let mut response = request.send_json(body).map_err(|e| match e {
        ureq::Error::Timeout(_) => CallError::new(
            None,
            "TIMEOUT",
            format!(
                "{} 응답이 {}초를 넘겨 다음 후보로 넘어갑니다.",
                candidate.def.name, TIMEOUT_SECS
            ),
        ),
        other => CallError::new(
            None,
            "NETWORK",
            format!("{} 연결 실패: {other}", candidate.def.name),
        ),
    })?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| CallError::new(Some(status), "NETWORK", format!("응답 읽기 실패: {e}")))?;
    if !(200..300).contains(&status) {
        return Err(http_error_with_cooldown(
            candidate.def.name,
            status,
            &text,
            api_key,
            candidate.cooldown_secs,
        ));
    }
    let parsed = parse_answer(candidate.def.executor, &text);
    match parsed {
        Some(answer) if !answer.trim().is_empty() => Ok(answer),
        _ => Err(CallError::empty_response(candidate.def.name, Some(status))),
    }
}

#[cfg(test)]
pub(super) fn http_error(name: &str, status: u16, body: &str, api_key: Option<&str>) -> CallError {
    http_error_with_cooldown(name, status, body, api_key, COOLDOWN_SECS)
}

pub(super) fn http_error_with_cooldown(
    name: &str,
    status: u16,
    body: &str,
    api_key: Option<&str>,
    cooldown_secs: i64,
) -> CallError {
    let detail = extract_error_message(body, api_key);
    let (code, guide) = match status {
        402 => (
            "PAYMENT_REQUIRED",
            "결제가 필요하다는 응답이라 이 업체를 즉시 비활성화했습니다. 유료 전환을 막기 위한 조치입니다.",
        ),
        401 | 403 => (
            "KEY_INVALID",
            "키가 거부돼 이 업체를 비활성화했습니다. 키를 다시 발급해 등록해 주세요.",
        ),
        429 => (
            "QUOTA_EXCEEDED",
            // 아래 format에서 cooldown_secs를 끼워 넣는다(자리표시자 치환).
            "한도 초과 응답이라 {cooldown}초 쿨다운 후 다음 후보로 넘어갑니다.",
        ),
        _ => ("PROVIDER_ERROR", "업체 오류라 다음 후보로 넘어갑니다."),
    };
    let guide = guide.replace("{cooldown}", &cooldown_secs.to_string());
    let message = if detail.is_empty() {
        format!("{name} 오류 {status}. {guide}")
    } else {
        format!("{name} 오류 {status}: {detail}. {guide}")
    };
    CallError::new(Some(status), code, message)
}

/// 업체 오류 본문에서 메시지만 뽑는다. 키 문자열이 섞여 있으면 제거하고(I6),
/// 제거 후 200자로 제한한다.
pub(super) fn extract_error_message(body: &str, api_key: Option<&str>) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return String::new();
    };
    let msg = value
        .pointer("/error/message")
        .or_else(|| value.get("message"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let redacted = match api_key {
        Some(key) if !key.is_empty() => msg.replace(key, "[키 제거]"),
        _ => msg.to_string(),
    };
    redacted.chars().take(200).collect()
}

pub(super) fn parse_answer(executor: Executor, body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    match executor {
        Executor::CohereChat => {
            let parts = value.pointer("/message/content")?.as_array()?;
            let text: String = parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect();
            Some(text)
        }
        Executor::OpenAiCompat => {
            let content = value.pointer("/choices/0/message/content")?;
            if let Some(s) = content.as_str() {
                return Some(s.to_string());
            }
            let parts = content.as_array()?;
            let text: String = parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect();
            Some(text)
        }
    }
}

/// 모의/실제 호출 선택의 단일 지점(일반 전송·업체 테스트 공용).
/// 스트리밍은 SSE·Cohere 분기가 달라 stream_exec가 따로 고른다.
pub fn call_candidate(
    candidate: &Candidate,
    messages: &[ChatMessage],
    api_key: Option<&str>,
    mock: bool,
) -> Result<String, CallError> {
    if mock {
        mock_call(candidate, messages, None)
    } else {
        real_call(candidate, messages, api_key)
    }
}
