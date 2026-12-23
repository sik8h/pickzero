//! 실제/모의 호출 1건(ureq+rustls)과 업체 응답·오류 해석.

use super::*;

/// 모의 답변. 네트워크를 쓰지 않는다. 미리보기는 마지막 user 메시지 기준이다.
pub fn mock_call(
    candidate: &Candidate,
    messages: &[ChatMessage],
    _api_key: Option<&str>,
) -> Result<CallOutcome, CallError> {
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
    Ok(CallOutcome::text(format!(
        "[모의 답변] {} ({})가 답한 것으로 표시합니다. 실제 호출은 하지 않았습니다.\n질문 미리보기: {preview}",
        candidate.def.name, candidate.model
    )))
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

/// 스트리밍 요청 본문. usage 실측(추론 토큰 포함)을 받기 위해
/// stream_options.include_usage를 요청한다. 업체가 무시하면 usage가
/// 오지 않으며, 그 경우 확정 계수는 출력 예약을 유지한다(보수 폴백).
pub(super) fn stream_request_body(model: &str, messages: &[ChatMessage]) -> serde_json::Value {
    let messages: Vec<serde_json::Value> = messages
        .iter()
        .map(|m| serde_json::json!({"role": m.role, "content": m.content}))
        .collect();
    serde_json::json!({
        "model": model,
        "messages": messages,
        "max_tokens": MAX_TOKENS,
        "stream": true,
        "stream_options": {"include_usage": true}
    })
}

/// DNS 재바인딩 방어 리졸버(BD2). 호스트명 검사는 저장·호출 시점에
/// 하지만, 공개 이름이 내부망 IP로 해석되면 키가 내부로 샌다.
/// 실제 연결에 쓰이는 해석 결과를 여기서 걸러, 로컬·사설·예약·
/// NAT64 등 변환 대역 주소로는 연결 자체를 만들지 않는다.
/// localhost/127.0.0.1/::1(Ollama 칸)만 루프백 주소를 허용하고,
/// 그 경우에도 루프백이 아닌 주소는 버린다(localhost 재바인딩 차단).
/// 한계: 연결 풀에 이미 맺어진 연결은 재해석하지 않으나, 풀 키가
/// 호스트 단위라 처음 맺을 때 이 검사를 거친 연결만 재사용된다.
#[derive(Debug, Default)]
struct GuardedResolver {
    inner: ureq::unversioned::resolver::DefaultResolver,
}

/// 해석 결과에서 연결에 쓸 주소만 남긴다(순수 함수, 시험용).
pub(super) fn filter_resolved(
    host: &str,
    addrs: impl IntoIterator<Item = std::net::SocketAddr>,
) -> Vec<std::net::SocketAddr> {
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    let loopback_host = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1");
    addrs
        .into_iter()
        .filter(|addr| {
            if loopback_host {
                addr.ip().is_loopback()
            } else {
                !guard::resolved_ip_blocked(addr.ip())
            }
        })
        .collect()
}

impl ureq::unversioned::resolver::Resolver for GuardedResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let host = uri
            .authority()
            .map(|a| a.host().to_string())
            .unwrap_or_default();
        let resolved =
            ureq::unversioned::resolver::Resolver::resolve(&self.inner, uri, config, timeout)?;
        let kept = filter_resolved(&host, resolved.iter().copied());
        if kept.is_empty() {
            // 전부 내부망·예약 대역으로 해석됐다. 전송 전 확정 차단이라
            // network_call_error가 PermissionDenied로 구분해 표시한다.
            return Err(ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "resolved address blocked",
            )));
        }
        let mut out = self.empty();
        for addr in kept {
            out.push(addr);
        }
        Ok(out)
    }
}

fn guarded_agent(config: ureq::config::Config) -> ureq::Agent {
    ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::default(),
        GuardedResolver::default(),
    )
}

/// 일반 호출용 공유 HTTP 에이전트(연결 재사용, 0.6.0). 전체 타임아웃
/// 60초에 DNS·연결·전송·수신 단계 타임아웃을 따로 건다(BD2).
/// 프록시·리다이렉트는 비용가드 우회 방지를 위해 끈다.
fn shared_call_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        guarded_agent(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(TIMEOUT_SECS)))
                .timeout_resolve(Some(Duration::from_secs(DNS_TIMEOUT_SECS)))
                .timeout_connect(Some(Duration::from_secs(CONNECT_TIMEOUT_SECS)))
                .timeout_send_request(Some(Duration::from_secs(SEND_REQUEST_TIMEOUT_SECS)))
                .timeout_send_body(Some(Duration::from_secs(SEND_BODY_TIMEOUT_SECS)))
                .timeout_recv_response(Some(Duration::from_secs(TIMEOUT_SECS)))
                .timeout_recv_body(Some(Duration::from_secs(RECV_BODY_TIMEOUT_SECS)))
                .timeout_per_write(Some(Duration::from_secs(WRITE_TIMEOUT_SECS)))
                .http_status_as_error(false)
                .proxy(None)
                .max_redirects(0)
                .build(),
        )
    })
}

/// 스트리밍용 공유 HTTP 에이전트. 일반 호출과 타임아웃이 달라
/// (전체 300초·읽기 조각 2초·응답 수신 60초) 에이전트를 분리해
/// 재사용한다. 읽기 조각은 취소 반영용일 뿐 무진행 판정이 아니며,
/// 첫 토큰·청크 간격 판정은 stream_sse_reader_with_idle가 한다(T2).
/// 본문 수신 전체 상한은 걸지 않는다(긴 스트림은 전체 300초와
/// 무진행 판정이 묶는다). DNS·연결·전송 단계는 따로 건다(BD2).
pub(super) fn shared_stream_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        guarded_agent(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(STREAM_GLOBAL_TIMEOUT_SECS)))
                .timeout_resolve(Some(Duration::from_secs(DNS_TIMEOUT_SECS)))
                .timeout_connect(Some(Duration::from_secs(CONNECT_TIMEOUT_SECS)))
                .timeout_send_request(Some(Duration::from_secs(SEND_REQUEST_TIMEOUT_SECS)))
                .timeout_send_body(Some(Duration::from_secs(SEND_BODY_TIMEOUT_SECS)))
                .timeout_per_read(Some(Duration::from_secs(STREAM_READ_TIMEOUT_SECS)))
                .timeout_per_write(Some(Duration::from_secs(WRITE_TIMEOUT_SECS)))
                .timeout_recv_response(Some(Duration::from_secs(TIMEOUT_SECS)))
                .http_status_as_error(false)
                .proxy(None)
                .max_redirects(0)
                .build(),
        )
    })
}

/// 네트워크 오류는 원문(주소·쿼리·내부 사유)을 표시하지 않고
/// 분류 문구만 돌려준다(AD2). 타임아웃은 TIMEOUT, 나머지는 NETWORK.
pub(super) fn network_call_error(name: &str, error: &ureq::Error) -> CallError {
    // 전송 전 확정 실패(DNS·연결 거부·TLS·주소 형식·리다이렉트 차단)는
    // 요청이 접수되지 않았으므로 출력 예약 환불을 허용한다. 타임아웃·
    // 연결 끊김은 접수됐을 수 있어 예약 유지(sent=true)가 기본이다.
    let pre_send = matches!(
        error,
        ureq::Error::HostNotFound
            | ureq::Error::Tls(_)
            | ureq::Error::Rustls(_)
            | ureq::Error::BadUri(_)
            | ureq::Error::InvalidProxyUrl
            | ureq::Error::RedirectFailed
            | ureq::Error::TooManyRedirects
    ) || matches!(error, ureq::Error::Io(io) if matches!(
        io.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::NotFound
            // 가드 리졸버의 재바인딩 차단(BD2)도 전송 전 확정이다.
            | std::io::ErrorKind::PermissionDenied
    ));
    let error = match error {
        ureq::Error::Timeout(_) => CallError::new(
            None,
            "TIMEOUT",
            format!(
                "{name} 응답이 너무 오래 걸려 중단했습니다. 요청이 이미 접수돼 한도/과금됐을 수 있습니다."
            ),
        ),
        ureq::Error::HostNotFound => CallError::new(
            None,
            "NETWORK",
            format!("{name} 주소를 찾지 못했습니다. 네트워크 연결을 확인해 주세요."),
        ),
        ureq::Error::Io(io) => {
            let why = match io.kind() {
                std::io::ErrorKind::ConnectionRefused => "연결이 거부됐습니다",
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted => {
                    "연결이 끊겼습니다"
                }
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                    "연결 시간이 초과됐습니다"
                }
                std::io::ErrorKind::NotFound => "주소를 찾지 못했습니다",
                std::io::ErrorKind::PermissionDenied => {
                    "주소가 내 PC·내부망으로 해석돼 키 보호를 위해 연결을 차단했습니다"
                }
                _ => "연결에 실패했습니다",
            };
            let code = if matches!(
                io.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) {
                "TIMEOUT"
            } else {
                "NETWORK"
            };
            let charged = if code == "TIMEOUT" {
                " 요청이 이미 접수돼 한도/과금됐을 수 있습니다."
            } else {
                ""
            };
            CallError::new(
                None,
                code,
                format!("{name} {why}. 네트워크 연결을 확인해 주세요.{charged}"),
            )
        }
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => CallError::new(
            None,
            "NETWORK",
            format!("{name} 보안 연결(TLS)에 실패했습니다. 네트워크 연결을 확인해 주세요."),
        ),
        ureq::Error::BadUri(_) | ureq::Error::InvalidProxyUrl => CallError::new(
            None,
            "NETWORK",
            format!("{name} 주소 형식이 올바르지 않아 연결하지 않았습니다."),
        ),
        ureq::Error::RedirectFailed | ureq::Error::TooManyRedirects => CallError::new(
            None,
            "NETWORK",
            format!("{name} 응답이 다른 주소로 넘기려 해 차단했습니다."),
        ),
        _ => CallError::new(
            None,
            "NETWORK",
            format!("{name} 연결에 실패했습니다. 네트워크 연결을 확인해 주세요."),
        ),
    };
    if pre_send {
        error.pre_send()
    } else {
        error
    }
}

/// 응답 본문 읽기 실패도 원문 없이 분류만 표시한다.
pub(super) fn read_call_error(
    name: &str,
    status: Option<u16>,
    error: &std::io::Error,
) -> CallError {
    let timed_out = matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    );
    CallError::new(
        status,
        if timed_out { "TIMEOUT" } else { "NETWORK" },
        if timed_out {
            format!("{name} 응답을 읽는 중 시간이 초과했습니다. 이미 한도/과금됐을 수 있습니다.")
        } else {
            format!("{name} 응답을 읽는 중 연결이 끊겨 중단했습니다.")
        },
    )
}

/// Authorization 헤더를 붙일지(TI3). auth=none(ollama) 업체는
/// 키가 저장돼 있어도 Bearer를 보내지 않는다. 로컬 서버 주소가
/// 바뀌어 외부로 향해도 키가 새지 않게 하는 차단이다.
pub(super) fn should_send_bearer(
    def: &crate::providers::ProviderDef,
    api_key: Option<&str>,
) -> bool {
    def.auth != crate::manifest::AuthKind::None
        && api_key.is_some_and(|key| !key.is_empty())
}

/// Ollama 원격 확인 전체 타임아웃(초). 로컬 조회라 짧게 잡되, 모델을
/// 불러오는 중이어도 답할 여유를 둔다.
const OLLAMA_SHOW_TIMEOUT_SECS: u64 = 10;
/// `/api/show` 응답 읽기 상한(바이트). 라이선스·텐서 목록이 들어 있어
/// 감지 응답보다 크게 잡는다. 넘으면 확인 실패로 본다.
const OLLAMA_SHOW_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Ollama 원격 확인용 공유 에이전트. 일반 호출과 같은 리졸버 가드를
/// 쓰고 프록시·리다이렉트를 끈다.
fn shared_ollama_show_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        guarded_agent(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(OLLAMA_SHOW_TIMEOUT_SECS)))
                .timeout_connect(Some(Duration::from_secs(CONNECT_TIMEOUT_SECS)))
                .http_status_as_error(false)
                .proxy(None)
                .max_redirects(0)
                .build(),
        )
    })
}

/// OpenAI 호환 주소(`.../v1`)에서 Ollama 자체 API 주소를 만든다.
pub(super) fn ollama_show_url(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    let root = base.strip_suffix("/v1").unwrap_or(base);
    format!("{}/api/show", root.trim_end_matches('/'))
}

/// 질문을 보내기 전에 Ollama에 모델 정보를 물어, 별칭으로 이름을 바꾼
/// 클라우드 모델을 막는다. 이 조회에는 모델명만 보내고 질문은 넣지
/// 않는다. 확인하지 못하면 로컬로 단정하지 않고 보내지 않는다. 다른
/// 업체는 검사 대상이 아니다.
pub(super) fn ensure_ollama_local(candidate: &Candidate) -> Result<(), CallError> {
    if candidate.def.id != "ollama" {
        return Ok(());
    }
    let unverified = || {
        CallError::new(
            None,
            "NETWORK",
            format!(
                "{} 모델이 로컬 설치 모델인지 확인하지 못해 질문을 보내지 않았습니다. Ollama가 켜져 있는지와 저장한 주소를 확인해 주세요.",
                candidate.def.name
            ),
        )
        .pre_send()
    };
    let url = ollama_show_url(&candidate.base_url);
    let mut response = shared_ollama_show_agent()
        .post(&url)
        .send_json(serde_json::json!({"model": candidate.model}))
        .map_err(|_| unverified())?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(OLLAMA_SHOW_MAX_BYTES)
        .read_to_string()
        .map_err(|_| unverified())?;
    match guard::ollama_show_verdict(status, &body) {
        guard::OllamaShowVerdict::NotRemote => Ok(()),
        guard::OllamaShowVerdict::Remote => Err(CallError::new(
            None,
            "COST_GUARD_BLOCKED",
            "비용 방지: Ollama가 이 모델을 원격(클라우드) 모델로 표시해 질문을 보내지 않았습니다. 이름을 바꿔도 Ollama Cloud로 전송되며 사용량 과금 대상입니다. 로컬 설치 모델로 바꿔 주세요.",
        )
        .pre_send()),
        guard::OllamaShowVerdict::Unverified => Err(unverified()),
    }
}

/// 실제 호출. openai-compat와 cohere 전용 경로를 나눈다.
/// 키를 보내기 직전에 호스트·모델을 다시 검사한다(C1 호출 시 재검사).
/// api_key는 호출 직전에 해당 업체만 읽은 원문이며 여기서만 쓴다.
pub fn real_call(
    candidate: &Candidate,
    messages: &[ChatMessage],
    api_key: Option<&str>,
) -> Result<CallOutcome, CallError> {
    if let Err(e) = guard::check_model(candidate.def, &candidate.base_url, &candidate.model) {
        return Err(CallError::new(None, "COST_GUARD_BLOCKED", e).pre_send());
    }
    ensure_ollama_local(candidate)?;
    let agent = shared_call_agent();
    let base = candidate.base_url.trim_end_matches('/');
    let url = match candidate.def.executor {
        Executor::CohereChat => format!("{base}/chat"),
        Executor::OpenAiCompat => format!("{base}/chat/completions"),
    };
    let body = request_body(candidate.def.executor, &candidate.model, messages);
    let mut request = agent.post(&url);
    if should_send_bearer(candidate.def, api_key) {
        let key = api_key.unwrap_or_default();
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let mut response = request
        .send_json(body)
        .map_err(|e| network_call_error(candidate.def.name, &e))?;
    let status = response.status().as_u16();
    // 429 쿨다운에 업체 Retry-After를 반영한다(BD2). 본문 읽기 전에
    // 헤더만 복사해 둔다. 중복 헤더가 오면 큰 쪽을 고른다(DH2).
    let retry_after = best_retry_after_header(response.headers());
    // 응답 본문은 상한+1까지만 읽는다. 업체가 max_tokens를 무시한
    // 거대 응답이 메모리·기록·IPC를 비대하게 만들지 않게 한다.
    let read_limit = if (200..300).contains(&status) {
        MAX_RESPONSE_BYTES
    } else {
        64 * 1024
    };
    let mut body_bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take((read_limit + 1) as u64)
        .read_to_end(&mut body_bytes)
        .map_err(|e| read_call_error(candidate.def.name, Some(status), &e))?;
    if body_bytes.len() > read_limit {
        if (200..300).contains(&status) {
            // 2MiB 초과 성공 응답도 전량 폐기하지 않는다(EC2):
            // 읽은 앞부분에서 답변 앞 100,000자까지 구제해 상한
            // 구제 부분 답변으로 돌려준다. 구제할 본문이 없을
            // 때만 기존 ANSWER_TOO_LARGE 오류다.
            let prefix = match std::str::from_utf8(&body_bytes) {
                Ok(text) => text,
                Err(e) => std::str::from_utf8(&body_bytes[..e.valid_up_to()]).unwrap_or(""),
            };
            if let Some(outcome) = salvage_oversized_answer(candidate.def.executor, prefix) {
                return Ok(outcome);
            }
            return Err(CallError::answer_too_large(
                candidate.def.name,
                Some(status),
            ));
        }
        return Err({
            // 오류 본문이 거대해도 상태코드 전이(401/402/429)는 유지한다.
            http_error_full(
                candidate.def.name,
                status,
                "",
                api_key,
                candidate.cooldown_secs,
                retry_after.as_deref(),
            )
        });
    }
    let text = String::from_utf8_lossy(&body_bytes).into_owned();
    if !(200..300).contains(&status) {
        return Err(http_error_full(
            candidate.def.name,
            status,
            &text,
            api_key,
            candidate.cooldown_secs,
            retry_after.as_deref(),
        ));
    }
    // usage 실측(추론 토큰 포함)을 함께 뽑아 확정 계수에 쓴다.
    let usage = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|value| quota::parse_usage(&value));
    let finish_reason = parse_finish_reason(candidate.def.executor, &text);
    let parsed = parse_answer(candidate.def.executor, &text);
    match parsed {
        Some(answer) if !answer.trim().is_empty() => {
            // 상한 초과분은 버리되 상한까지는 구제해 돌려준다(DA2
            // 결함3). 성공 위장은 execute가 over_limit로 막는다.
            let over_limit = answer_over_limit(&answer);
            Ok(CallOutcome {
                text: if over_limit {
                    truncate_answer_chars(&answer)
                } else {
                    answer
                },
                usage,
                finish_reason,
                over_limit,
            })
        }
        _ => Err(CallError::empty_response_with_reason(
            candidate.def.name,
            Some(status),
            finish_reason.as_deref(),
        )
        .with_usage(usage)),
    }
}

#[cfg(test)]
pub(super) fn http_error(name: &str, status: u16, body: &str, api_key: Option<&str>) -> CallError {
    http_error_with_cooldown(name, status, body, api_key, COOLDOWN_SECS)
}

/// Retry-After 헤더값(초 단위 정수 또는 HTTP-date)을 남은 초로 바꾼다.
/// 해석 불가·과거 시각은 None이다. 상한은 유효 쿨다운 계산에서 건다.
///
/// 검증 구멍 차단(CZ2 결함4): 종전에는 요일 이름·GMT 표기·날짜
/// 유효성(2월 31일 등)·음수 시분초·뒤쪽 쓰레기 토큰을 검사하지
/// 않아 잘못된 날짜가 엉뚱한 쿨다운으로 바뀌었다. IMF-fixdate
/// 정확한 형식("Tue, 14 Nov 2023 22:15:20 GMT")만 받고 요일과
/// 날짜가 실제로 맞는지도 확인한다. 정수 형식도 부호 없는 십진수만
/// 받고, 자리수가 넘치면 상한에서 잘리도록 큰 값으로 본다
/// (해석 실패로 버리면 업체 지시보다 짧아지는 완화 방향이다).
pub(super) fn parse_retry_after(value: &str, now_unix_secs: i64) -> Option<i64> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return Some(value.parse::<i64>().unwrap_or(i64::MAX));
    }
    // IMF-fixdate 고정 길이: "Wed, 21 Oct 2015 07:28:00 GMT" (29자)
    let bytes = value.as_bytes();
    if bytes.len() != 29
        || &value[3..5] != ", "
        || bytes[7] != b' '
        || bytes[11] != b' '
        || bytes[16] != b' '
        || bytes[19] != b':'
        || bytes[22] != b':'
        || &value[25..] != " GMT"
    {
        return None;
    }
    let two_digits = |at: usize| -> Option<i64> {
        let part = &value[at..at + 2];
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse::<i64>().ok())?
    };
    let day = two_digits(5)?;
    let month: i64 = match &value[8..11] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year_part = &value[12..16];
    if !year_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i64 = year_part.parse().ok()?;
    let hour = two_digits(17)?;
    let min = two_digits(20)?;
    let sec = two_digits(23)?;
    // 실제 달력 날짜인지 확인한다(2월 31일 같은 롤오버 거부).
    // 윤초(sec=60)는 HTTP-date에서 허용되므로 그대로 둔다.
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1970..=9999).contains(&year)
        || day < 1
        || day > days_in_month
        || hour > 23
        || min > 59
        || sec > 60
    {
        return None;
    }
    // days-from-civil(Howard Hinnant 알고리즘)로 epoch 일수를 구한다.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    // 요일 일치 확인: 1970-01-01은 목요일, 일수 % 7 == 3이 일요일이다.
    let weekday = match &value[0..3] {
        "Sun" => 3,
        "Mon" => 4,
        "Tue" => 5,
        "Wed" => 6,
        "Thu" => 0,
        "Fri" => 1,
        "Sat" => 2,
        _ => return None,
    };
    if days.rem_euclid(7) != weekday {
        return None;
    }
    let target = days
        .checked_mul(86400)?
        .checked_add(hour * 3600 + min * 60 + sec)?;
    let remain = target.checked_sub(now_unix_secs)?;
    (remain > 0).then_some(remain)
}

/// Retry-After 헤더가 중복으로 오면 해석 가능한 값 중 가장 긴
/// 지시를 고른다(DH2 결함3: 첫 값만 보면 업체 지시보다 짧아진다).
pub(super) fn best_retry_after_header(headers: &ureq::http::HeaderMap) -> Option<String> {
    let now = now_unix();
    headers
        .get_all("retry-after")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .max_by_key(|v| parse_retry_after(v, now).unwrap_or(-1))
        .map(str::to_string)
}

/// retry_after 계열 JSON 값 1건을 초로 바꾼다. 숫자·숫자 문자열·
/// 소수(올림)·기간 문자열("30s", "1.5s")을 받고, 음수·비유한
/// 값은 버린다(CZ2 결함4: 소수를 버리면 완화 방향이다).
pub(super) fn retry_after_value_secs(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::Number(n) => {
            if let Some(secs) = n.as_i64().filter(|s| *s >= 0) {
                return Some(secs);
            }
            n.as_f64()
                .filter(|f| f.is_finite() && *f >= 0.0)
                .map(|f| f.ceil().min(i64::MAX as f64) as i64)
        }
        serde_json::Value::String(s) => {
            let text = s.trim();
            if let Ok(secs) = text.parse::<i64>() {
                return (secs >= 0).then_some(secs);
            }
            // Google식 기간 표기 "30s"/"1.5s"도 같은 지시로 본다.
            let number = text.strip_suffix('s').unwrap_or(text);
            number
                .parse::<f64>()
                .ok()
                .filter(|f| f.is_finite() && *f >= 0.0)
                .map(|f| f.ceil().min(i64::MAX as f64) as i64)
        }
        _ => None,
    }
}

/// 오류 본문의 retry_after 계열 필드를 읽는다. 여러 필드가 함께
/// 오면 가장 큰 값을 쓴다(DH2 결함3). 밀리초 필드는 올림 나눗셈.
fn retry_after_from_body(body: &str) -> Option<i64> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let mut best: Option<i64> = None;
    let mut consider = |secs: Option<i64>| {
        if let Some(secs) = secs {
            best = Some(best.map_or(secs, |b: i64| b.max(secs)));
        }
    };
    for pointer in [
        "/error/retry_after",
        "/retry_after",
        "/error/retryAfter",
        "/retryAfter",
        "/error/retry_after_seconds",
        "/retry_after_seconds",
        "/error/retry_delay",
        "/retry_delay",
        "/error/retryDelay",
        "/retryDelay",
        "/error/metadata/retry_after",
        "/error/metadata/retryAfter",
        // SSE 경로(stream::extract_retry_after)와 같은 집합(TI1):
        // retry-after 표기와 error.headers 안 지시도 본다.
        "/error/retry-after",
        "/retry-after",
        "/error/headers/retry-after",
        "/headers/retry-after",
        "/error/headers/Retry-After",
        "/headers/Retry-After",
        "/error/headers/retry_after",
        "/headers/retry_after",
        "/error/metadata/retry-after",
        "/metadata/retry_after",
        "/metadata/retryAfter",
    ] {
        if let Some(v) = value.pointer(pointer) {
            consider(retry_after_value_secs(v));
        }
    }
    for pointer in [
        "/error/retry_after_ms",
        "/retry_after_ms",
        "/error/retryAfterMs",
        // 최상위 retryAfterMs 누락이 SSE 경로와 비대칭이었다(TI1).
        "/retryAfterMs",
        "/error/metadata/retry_after_ms",
        "/metadata/retry_after_ms",
        "/error/metadata/retryAfterMs",
        "/metadata/retryAfterMs",
    ] {
        if let Some(ms) = value.pointer(pointer).and_then(retry_after_value_secs) {
            consider(Some(ms.saturating_add(999) / 1000));
        }
    }
    // Google식 details 배열의 retryDelay("30s")도 같은 지시다.
    for details in ["/error/details", "/details"] {
        if let Some(items) = value.pointer(details).and_then(|v| v.as_array()) {
            for item in items {
                for key in ["retryDelay", "retry_delay", "retry_after"] {
                    if let Some(v) = item.get(key) {
                        consider(retry_after_value_secs(v));
                    }
                }
            }
        }
    }
    best
}

#[cfg(test)]
pub(super) fn http_error_with_cooldown(
    name: &str,
    status: u16,
    body: &str,
    api_key: Option<&str>,
    cooldown_secs: i64,
) -> CallError {
    http_error_full(name, status, body, api_key, cooldown_secs, None)
}

/// Retry-After 헤더까지 반영하는 HTTP 오류 변환(BD2). 429 쿨다운은
/// 매니페스트 값과 업체 지시 중 큰 쪽을 쓰되 24시간에서 자른다.
pub(super) fn http_error_full(
    name: &str,
    status: u16,
    body: &str,
    api_key: Option<&str>,
    cooldown_secs: i64,
    retry_after_header: Option<&str>,
) -> CallError {
    // 헤더와 본문이 함께 오면 큰 쪽을 쓴다(DH2 결함3: 종전에는
    // 헤더가 있으면 본문의 더 긴 지시를 버려 완화 방향이었다).
    // 상한 24시간(MAX_RETRY_AFTER_SECS)은 아래에서 그대로 건다.
    let provider_retry = [
        retry_after_header.and_then(|v| parse_retry_after(v, now_unix())),
        retry_after_from_body(body),
    ]
    .into_iter()
    .flatten()
    .max();
    let effective_cooldown = match provider_retry {
        Some(secs) => cooldown_secs.max(secs.min(MAX_RETRY_AFTER_SECS)),
        None => cooldown_secs,
    };
    let detail = extract_error_message(body, api_key);
    let (code, guide) = match status {
        402 => (
            "PAYMENT_REQUIRED",
            "결제가 필요하다는 응답이라 이 업체를 즉시 비활성화했습니다. 유료 전환을 막기 위한 조치입니다.",
        ),
        401 | 403 => (
            "KEY_INVALID",
            "키 또는 접근 권한이 거부돼 이 업체를 비활성화했습니다. 업체 화면에서 키 상태와 모델 접근 권한을 확인하고, 필요하면 새 키를 발급해 등록해 주세요.",
        ),
        429 => (
            "QUOTA_EXCEEDED",
            // 아래 format에서 cooldown_secs를 끼워 넣는다(자리표시자 치환).
            "한도 초과 응답이라 {cooldown}초 쿨다운합니다.",
        ),
        _ => ("PROVIDER_ERROR", "업체 오류 응답입니다."),
    };
    let mut guide = guide.replace("{cooldown}", &effective_cooldown.to_string());
    if status == 429 && effective_cooldown > cooldown_secs {
        guide.push_str(" (업체 Retry-After 반영)");
    }
    let message = if detail.is_empty() {
        format!("{name} 오류 {status}. {guide}")
    } else {
        format!("{name} 오류 {status}: {detail}. {guide}")
    };
    let error = CallError::new(Some(status), code, message)
        .with_usage(
            serde_json::from_str::<serde_json::Value>(body)
                .ok()
                .and_then(|value| quota::parse_usage(&value)),
        )
        .with_retry_after((status == 429).then_some(effective_cooldown));
    // 접수 전 확정 거부(인증·결제·잘못된 요청 등)는 출력 예약 환불을
    // 허용한다. 429·5xx·408은 접수·생성됐을 수 있어 예약을 유지한다.
    if matches!(status, 400 | 401 | 402 | 403 | 404 | 405 | 422) {
        error.pre_send()
    } else {
        error
    }
}

/// 업체 오류 본문에서 메시지만 뽑는다. 현재 키 정확 일치뿐 아니라
/// 부분 마스킹 키·이메일·계정ID·URL 쿼리까지 공통 redaction으로
/// 제거하고(I6·AD2), 제거 후 200자로 제한한다.
pub(super) fn extract_error_message(body: &str, api_key: Option<&str>) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return String::new();
    };
    let msg = value
        .pointer("/error/message")
        .or_else(|| value.get("message"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let redacted = redact_sensitive(msg, api_key);
    redacted.chars().take(200).collect()
}

/// 잘린 JSON 앞부분에서 `"key":` 값 시작 위치를 찾는다. 답변
/// 본문 속 이스케이프된 `\"key\"`는 패턴과 맞지 않아 오탐이 없다.
fn find_key_value(body: &str, key: &str, from: usize) -> Option<usize> {
    let pattern = format!("\"{key}\"");
    let mut search = from;
    while let Some(pos) = body[search..].find(&pattern) {
        let after_key = search + pos + pattern.len();
        let rest = body[after_key..].trim_start();
        if let Some(value) = rest.strip_prefix(':') {
            let value = value.trim_start();
            return Some(body.len() - value.len());
        }
        search = after_key;
    }
    None
}

/// JSON 문자열 앞부분을 디코딩한다. start는 여는 따옴표 위치다.
/// limit자까지만 모으되 닫는 따옴표까지 스캔해 완결 여부를
/// 확정한다. 반환: (본문, 닫힘 여부, 닫는 따옴표 다음 위치).
fn decode_json_string_prefix(
    body: &str,
    start: usize,
    limit: usize,
) -> Option<(String, bool, usize)> {
    let bytes = body.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = 0usize;
    let mut i = start + 1;
    let push = |out: &mut String, chars: &mut usize, c: char| {
        if *chars < limit {
            out.push(c);
        }
        *chars += 1;
    };
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some((out, true, i + 1)),
            b'\\' => {
                // 읽기 경계에서 이스케이프가 잘렸으면 모은 만큼만
                // 구제하고 미완결로 본다(EC2).
                let Some(&esc) = bytes.get(i + 1) else {
                    return Some((out, false, i));
                };
                let (c, advance) = match esc {
                    b'"' => ('"', 2),
                    b'\\' => ('\\', 2),
                    b'/' => ('/', 2),
                    b'b' => ('\u{0008}', 2),
                    b'f' => ('\u{000C}', 2),
                    b'n' => ('\n', 2),
                    b'r' => ('\r', 2),
                    b't' => ('\t', 2),
                    b'u' => {
                        let Some(unit) = body
                            .get(i + 2..i + 6)
                            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                        else {
                            return Some((out, false, i));
                        };
                        if (0xD800..0xDC00).contains(&unit) {
                            // 서로게이트 쌍이면 한 글자로 합친다.
                            let low = body
                                .get(i + 6..i + 12)
                                .filter(|s| s.starts_with("\\u"))
                                .and_then(|s| u32::from_str_radix(&s[2..], 16).ok())
                                .filter(|u| (0xDC00..0xE000).contains(u));
                            match low {
                                Some(low) => (
                                    char::from_u32(
                                        0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00),
                                    )
                                    .unwrap_or('\u{FFFD}'),
                                    12,
                                ),
                                None => ('\u{FFFD}', 6),
                            }
                        } else {
                            (char::from_u32(unit).unwrap_or('\u{FFFD}'), 6)
                        }
                    }
                    _ => return Some((out, false, i)),
                };
                push(&mut out, &mut chars, c);
                i += advance;
            }
            _ => {
                let Some(c) = body[i..].chars().next() else {
                    return Some((out, false, i));
                };
                push(&mut out, &mut chars, c);
                i += c.len_utf8();
            }
        }
    }
    Some((out, false, i))
}

/// 2MiB 읽기 상한을 넘은 성공 응답의 앞부분에서 답변을 구제한다
/// (EC2). 본문이 상한 안에서 닫히고 100,000자 이하면 완결
/// 답변으로, 닫히지 않았거나 상한을 넘으면 앞 100,000자까지의
/// 상한 구제 부분 답변(over_limit)으로 돌려준다. 구제할 본문이
/// 없으면 None이라 호출 쪽이 ANSWER_TOO_LARGE로 끝낸다.
/// usage는 잘린 JSON에서 신뢰할 수 없어 버린다(예약 유지 폴백).
pub(super) fn salvage_oversized_answer(executor: Executor, body: &str) -> Option<CallOutcome> {
    let _ = executor; // 두 실행기 모두 message/content 구조다.
                      // message 객체 안의 content를 우선 찾고, 없으면 첫 content다.
    let content_at = find_key_value(body, "message", 0)
        .and_then(|at| find_key_value(body, "content", at))
        .or_else(|| find_key_value(body, "content", 0))?;
    let limit = MAX_ANSWER_CHARS + 1;
    let (text, complete) = match body.as_bytes().get(content_at) {
        Some(b'"') => {
            let (text, closed, _) = decode_json_string_prefix(body, content_at, limit)?;
            (text, closed)
        }
        Some(b'[') => {
            // content 파트 배열: 각 파트의 text를 이어 붙인다.
            let mut text = String::new();
            let mut pos = content_at + 1;
            let mut complete = false;
            loop {
                let Some(text_at) = find_key_value(body, "text", pos) else {
                    complete = body[pos..].contains(']');
                    break;
                };
                if body[pos..text_at].contains(']') {
                    complete = true;
                    break;
                }
                let remain = limit.saturating_sub(text.chars().count());
                let (part, closed, end) = decode_json_string_prefix(body, text_at, remain)?;
                text.push_str(&part);
                pos = end;
                if !closed {
                    break;
                }
                if text.chars().count() > MAX_ANSWER_CHARS {
                    break;
                }
            }
            (text, complete)
        }
        _ => return None,
    };
    if text.trim().is_empty() {
        return None;
    }
    // 종료 사유는 잘린 본문에서도 짧은 문자열이면 건진다.
    // parse_finish_reason과 같은 길이·제어문자·redaction 검사를 한다.
    let finish_reason = find_key_value(body, "finish_reason", 0).and_then(|at| {
        let (raw, closed, _) = decode_json_string_prefix(body, at, 65)?;
        let raw = raw.trim();
        (closed
            && !raw.is_empty()
            && raw.chars().count() <= 64
            && !raw.chars().any(char::is_control)
            && redact_sensitive(raw, None) == raw)
            .then(|| raw.to_string())
    });
    let over_limit = !complete || answer_over_limit(&text);
    Some(CallOutcome {
        text: if over_limit {
            truncate_answer_chars(&text)
        } else {
            text
        },
        usage: None,
        finish_reason,
        over_limit,
    })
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

/// 업체 종료 사유 원문. OpenAI 호환은 choices[0].finish_reason,
/// Cohere는 최상위 finish_reason이다. 비정상 길이·제어문자는 버린다.
pub(super) fn parse_finish_reason(executor: Executor, body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let raw = match executor {
        Executor::CohereChat => value
            .get("finish_reason")
            .or_else(|| value.pointer("/message/finish_reason")),
        Executor::OpenAiCompat => value.pointer("/choices/0/finish_reason"),
    }?
    .as_str()?
    .trim();
    if raw.is_empty() || raw.chars().count() > 64 || raw.chars().any(char::is_control) {
        return None;
    }
    // 업체가 종료 사유에 키·이메일·서식문자를 실어 보내면 표시·기록에
    // 그대로 새므로, redaction으로 달라지는 값은 통째로 버린다(BD2).
    if redact_sensitive(raw, None) != raw {
        return None;
    }
    Some(raw.to_string())
}

/// 모의/실제 호출 선택의 단일 지점(일반 전송·업체 테스트 공용).
/// 스트리밍은 SSE·Cohere 분기가 달라 stream_exec가 따로 고른다.
pub fn call_candidate(
    candidate: &Candidate,
    messages: &[ChatMessage],
    api_key: Option<&str>,
    mock: bool,
) -> Result<CallOutcome, CallError> {
    let result = if mock {
        mock_call(candidate, messages, None)
    } else {
        real_call(candidate, messages, api_key)
    };
    // 모의 답변도 같은 구제 규칙: 상한까지만 남기고 over_limit로
    // 표시한다. 오류 전환·기록은 호출 쪽(execute·업체 테스트)이 한다.
    match result {
        Ok(mut outcome) if answer_over_limit(&outcome.text) => {
            outcome.text = truncate_answer_chars(&outcome.text);
            outcome.over_limit = true;
            Ok(outcome)
        }
        other => other,
    }
}
