//! 스트리밍 실행(SSE, 부분수신 후 전환 금지). 준비·기록은 execute/record 코어 공유.

use super::call::{http_error_with_cooldown, shared_stream_agent};
use super::execute::{prepare_attempt, GuardCheck, KeyWording, PrepareOptions};
use super::*;

/// 스트리밍 실행 파라미터(작업 스레드로 옮기므로 소유 문자열).
pub struct StreamParams {
    pub request_id: String,
    /// 분류 확신도 실제값(라우팅 측정용).
    pub confidence: Option<f64>,
    /// 후보 전체 순서(업체 코드, 라우팅 측정용). eligible만이 아니다.
    pub candidates: Vec<String>,
    /// 실제 전송 프롬프트(첨부 결합본).
    pub prompt: String,
    /// 세션 맥락 포함 메시지 배열(마지막이 현재 user). 비어 있으면
    /// prompt 단발 user 1건으로 보낸다(기존 동작).
    pub messages: Vec<ChatMessage>,
    /// 본문 저장용 원문 질문(첨부 본문 제외).
    pub history_prompt: String,
    pub specialty: String,
    pub label: String,
    pub mock: bool,
    pub save_body: bool,
    /// 호출 직전 키 리졸버(소유형). None이면 키를 읽지 않는다(시험 경로).
    pub key_resolver: Option<Arc<OwnedKeyResolver>>,
    /// 종료 콜백(세션 갱신용). 성공이면 Some((업체 id, 전체 답변)),
    /// 실패·취소면 None으로 정확히 1회 호출된다.
    pub on_outcome: Option<Arc<dyn Fn(Option<(&str, &str)>) + Send + Sync>>,
}

impl StreamParams {
    /// 실제 전송 메시지 배열(맥락 없으면 단발 user 1건).
    fn effective_messages(&self) -> Vec<ChatMessage> {
        if self.messages.is_empty() {
            vec![ChatMessage::user(self.prompt.clone())]
        } else {
            self.messages.clone()
        }
    }
}

fn stream_payload(
    params: &StreamParams,
    event_type: &str,
    provider: Option<&str>,
    text: Option<String>,
    message: Option<String>,
) -> StreamEventPayload {
    StreamEventPayload {
        request_id: params.request_id.clone(),
        event_type: event_type.to_string(),
        provider: provider.map(str::to_string),
        text,
        message,
        specialty: Some(params.specialty.clone()),
        label: Some(params.label.clone()),
    }
}

/// 실제 스트리밍 호출(OpenAI 호환 업체). stream:true SSE를 읽어 delta를 콜백한다.
/// 반환: (전체 텍스트, 취소 여부). 부분수신 뒤 오류는 CallError로 돌려주며
/// 호출 쪽이 텍스트 유무로 전환 금지 여부를 판단한다.
fn real_stream_call(
    candidate: &Candidate,
    messages: &[ChatMessage],
    api_key: Option<&str>,
    token: &CancelToken,
    on_delta: &mut dyn FnMut(&str),
    received: &mut String,
) -> Result<bool, CallError> {
    if let Err(e) = guard::check_model(candidate.def, &candidate.base_url, &candidate.model) {
        return Err(CallError::new(None, "COST_GUARD_BLOCKED", e));
    }
    // 읽기 타임아웃(per_read)으로 무응답·취소 반영을 보장하고, 전체 상한을 둔다.
    let agent = shared_stream_agent();
    let base = candidate.base_url.trim_end_matches('/');
    let url = format!("{base}/chat/completions");
    let messages_json: Vec<serde_json::Value> = messages
        .iter()
        .map(|m| serde_json::json!({"role": m.role, "content": m.content}))
        .collect();
    let body = serde_json::json!({
        "model": candidate.model,
        "messages": messages_json,
        "max_tokens": MAX_TOKENS,
        "stream": true
    });
    let mut request = agent.post(&url).header("Accept", "text/event-stream");
    if let Some(key) = api_key {
        if !key.is_empty() {
            request = request.header("Authorization", format!("Bearer {key}"));
        }
    }
    let mut response = request.send_json(body).map_err(|e| match e {
        ureq::Error::Timeout(_) => CallError::new(
            None,
            "TIMEOUT",
            format!("{} 응답이 너무 오래 걸립니다.", candidate.def.name),
        ),
        other => CallError::new(
            None,
            "NETWORK",
            format!("{} 연결 실패: {other}", candidate.def.name),
        ),
    })?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let mut text = String::new();
        let _ = response
            .body_mut()
            .as_reader()
            .take(64 * 1024)
            .read_to_string(&mut text);
        return Err(http_error_with_cooldown(
            candidate.def.name,
            status,
            &text,
            api_key,
            candidate.cooldown_secs,
        ));
    }
    let mut sse_error: Option<SseError> = None;
    let reader = response.body_mut().as_reader();
    let outcome = stream_sse_reader(reader, Some(token), |event| match event {
        SseEvent::Delta(text) => {
            received.push_str(&text);
            on_delta(&text);
            true
        }
        SseEvent::Done => true,
        SseEvent::Error(error) => {
            sse_error = Some(error);
            false
        }
    });
    if let Some(error) = sse_error {
        return Err(sse_call_error(candidate, error, api_key));
    }
    match outcome {
        Ok(StreamOutcome::Cancelled { .. }) => Ok(true),
        Ok(StreamOutcome::Incomplete { .. }) => {
            if token.is_cancelled() {
                return Ok(true);
            }
            // [DONE] 없는 EOF는 부분수신 오류다. 업체가 이미 한도를 썼을 수
            // 있어 다른 업체로 전환하지 않는다(terminal).
            Err(CallError::terminal(
                Some(status),
                "PARTIAL_RESPONSE",
                format!(
                    "{} 답변이 도중에 끊겼습니다(완료 신호 없음). 중복 한도를 막기 위해 다른 AI로 전환하지 않습니다.",
                    candidate.def.name
                ),
            ))
        }
        Ok(_) => Ok(false),
        Err(e) => {
            if token.is_cancelled() {
                return Ok(true);
            }
            let code = if matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) {
                "TIMEOUT"
            } else {
                "NETWORK"
            };
            // 부분수신 뒤 읽기 실패도 전환 금지(terminal).
            let make = if received.is_empty() {
                CallError::new
            } else {
                CallError::terminal
            };
            Err(make(
                Some(status),
                code,
                format!("{} 응답 읽기 실패: {e}", candidate.def.name),
            ))
        }
    }
}

/// SSE error 객체를 CallError로 바꾼다. code/status가 402/401/403/429면
/// HTTP 오류와 같은 상태전이(비활성·쿨다운)를 타게 한다.
/// 키가 메시지에 섞여 있으면 제거하고 200자로 제한한다.
pub(super) fn sse_call_error(
    candidate: &Candidate,
    error: SseError,
    api_key: Option<&str>,
) -> CallError {
    let redacted = match api_key {
        Some(key) if !key.is_empty() => error.message.replace(key, "[키 제거]"),
        _ => error.message.clone(),
    };
    let detail: String = redacted.chars().take(200).collect();
    match error.status {
        Some(status @ (402 | 401 | 403 | 429)) => {
            let body = serde_json::json!({"error": {"message": detail}}).to_string();
            let mut call_error = http_error_with_cooldown(
                candidate.def.name,
                status,
                &body,
                None,
                candidate.cooldown_secs,
            );
            call_error.terminal = error.terminal;
            call_error
        }
        _ => {
            let make = if error.terminal {
                CallError::terminal
            } else {
                CallError::new
            };
            make(
                error.status,
                "PROVIDER_ERROR",
                format!("{} 스트리밍 오류: {detail}", candidate.def.name),
            )
        }
    }
}

/// 스트리밍 실행(auto 후보 최대 4곳 순차 전환).
/// - 부분 답변(delta)을 받은 뒤 실패하면 다른 업체로 전환하지 않는다(중복 한도 방지).
/// - 취소하면 error(CANCELLED) 이벤트로 끝낸다(프론트는 로컬에서도 취소 확정).
/// - 기록·상태전이 실패는 error(INTERNAL)로 끝내고 성공(done)으로 위장하지 않는다.
/// - error message는 항상 "CODE:한국어메시지" 형식이다.
/// - emit이 false(이벤트 전송 실패)를 돌려주면 취소 토큰을 세팅하고
///   후속 호출·전환을 멈춘다(fail-closed).
pub fn execute_stream<F: Fn(StreamEventPayload) -> bool>(
    db: &Db,
    eligible: Vec<Candidate>,
    params: &StreamParams,
    token: &CancelToken,
    emit: F,
) {
    let outcome = execute_stream_impl(db, eligible, params, token, emit, &production_stream_call);
    if let Some(hook) = &params.on_outcome {
        hook(
            outcome
                .as_ref()
                .map(|(provider, text)| (provider.as_str(), text.as_str())),
        );
    }
}

/// 스트림 호출 1건: Ok(true)=취소, Ok(false)=완료, Err=실패.
/// received에는 부분수신분이 누적된다(전환 금지 판단용).
type StreamCaller<'a> = dyn Fn(
        &Candidate,
        &StreamParams,
        Option<&str>,
        &CancelToken,
        &mut dyn FnMut(&str),
        &mut String,
    ) -> Result<bool, CallError>
    + Sync
    + 'a;

fn production_stream_call(
    candidate: &Candidate,
    params: &StreamParams,
    api_key: Option<&str>,
    token: &CancelToken,
    on_delta: &mut dyn FnMut(&str),
    received: &mut String,
) -> Result<bool, CallError> {
    if params.mock {
        let text = mock_call(
            candidate,
            &[ChatMessage::user(params.history_prompt.clone())],
            None,
        )?;
        let outcome =
            mock_stream_with_delay(&text, 14, Duration::from_millis(25), Some(token), |piece| {
                received.push_str(piece);
                on_delta(piece);
                true
            });
        Ok(matches!(outcome, StreamOutcome::Cancelled { .. }))
    } else if candidate.def.executor == Executor::CohereChat {
        // Cohere는 OpenAI 호환 SSE가 아니므로 일반 호출 후 한 번에 delta로 보낸다.
        let text = real_call(candidate, &params.effective_messages(), api_key)?;
        if token.is_cancelled() {
            return Ok(true);
        }
        received.push_str(&text);
        on_delta(&text);
        Ok(false)
    } else {
        real_stream_call(
            candidate,
            &params.effective_messages(),
            api_key,
            token,
            on_delta,
            received,
        )
    }
}

pub(super) fn execute_stream_impl<F: Fn(StreamEventPayload) -> bool>(
    db: &Db,
    eligible: Vec<Candidate>,
    params: &StreamParams,
    token: &CancelToken,
    emit: F,
    caller: &StreamCaller<'_>,
) -> Option<(String, String)> {
    // emit 실패 시 취소 토큰 세팅 + 실패 표시(fail-closed).
    let emit_failed = std::cell::Cell::new(false);
    let emit = |payload: StreamEventPayload| {
        if !emit(payload) {
            emit_failed.set(true);
            token.cancel();
        }
    };
    // 라우팅 측정 맥락: request_id는 스트림 요청 id, 후보는 전체 순서.
    let ctx = RoutingContext {
        request_id: params.request_id.clone(),
        confidence: params.confidence,
        candidates: if params.candidates.is_empty() {
            eligible.iter().map(|c| c.def.id.to_string()).collect()
        } else {
            params.candidates.clone()
        },
    };
    let mut recorded_attempts = 0usize;
    let mut last_error: Option<String> = None;
    for candidate in eligible.iter().take(MAX_AUTO_CANDIDATES) {
        if token.is_cancelled() {
            // 시도 전에 취소된 질문도 하루 질문 수에 들어가게 1건 남긴다.
            if recorded_attempts == 0 {
                let _ = record_routing_attempt(
                    db,
                    &ctx,
                    None,
                    &params.specialty,
                    "blocked",
                    0,
                    params.mock,
                    None,
                );
            }
            emit(stream_payload(
                params,
                "error",
                None,
                None,
                Some("CANCELLED:전송을 취소했습니다.".to_string()),
            ));
            return None;
        }
        // 호출 전 준비(비용가드 재검사·키 해결·한도 예약)는 일반/비교/
        // 업체 테스트와 같은 코어다. 차단 attempt 이벤트 시점도 코어가
        // 기존 순서(가드·예약은 기록 전, 키는 기록 뒤)를 유지한다.
        // 토큰 추정·사전검사는 세션 맥락 포함 전체 전송분 기준이다.
        let estimate_text = messages_text(&params.effective_messages());
        let prepared = match prepare_attempt(
            db,
            candidate,
            &ctx,
            &params.specialty,
            &estimate_text,
            params.mock,
            params
                .key_resolver
                .as_deref()
                .map(|r| r as &KeyResolver<'_>),
            &PrepareOptions {
                purpose: "chat",
                guard: GuardCheck::Model,
                key_wording: KeyWording::Standard,
                strict_terminal_record: false,
            },
            &mut |message| {
                emit(stream_payload(
                    params,
                    "attempt",
                    Some(candidate.def.name),
                    None,
                    Some(message.to_string()),
                ));
            },
        ) {
            Ok(prepared) => prepared,
            Err(blocked) => {
                recorded_attempts += 1;
                if blocked.terminal {
                    emit(stream_payload(
                        params,
                        "error",
                        Some(candidate.def.name),
                        None,
                        Some(blocked.message),
                    ));
                    return None;
                }
                last_error = Some(blocked.message);
                continue;
            }
        };
        recorded_attempts += 1; // record_outcome이 이 시도를 기록한다.
        emit(stream_payload(
            params,
            "attempt",
            Some(candidate.def.name),
            None,
            Some(if prepared.warn80 {
                "답변을 받는 중입니다. (이 업체 한도를 80% 이상 사용 중입니다)".to_string()
            } else {
                "답변을 받는 중입니다.".to_string()
            }),
        ));
        let started = Instant::now();
        let mut received = String::new();
        let mut on_delta = |text: &str| {
            emit(stream_payload(
                params,
                "delta",
                Some(candidate.def.name),
                Some(text.to_string()),
                None,
            ));
        };
        // attempt 이벤트 전송에 실패했으면 업체를 부르지 않고 취소로 기록한다.
        let result = if emit_failed.get() {
            Ok(true)
        } else {
            caller(
                candidate,
                params,
                prepared.api_key.as_deref(),
                token,
                &mut on_delta,
                &mut received,
            )
        };
        let latency_ms = started.elapsed().as_millis() as i64;
        let preview = format!(
            "{} · {} · {}",
            params.label, candidate.def.name, candidate.model
        );
        // emit 실패 뒤 완료로 와도 취소로 기록한다(fail-closed).
        let result = match result {
            Ok(_) if emit_failed.get() => Ok(true),
            other => other,
        };
        match result {
            Ok(true) => {
                // 취소(또는 emit 실패): 기록 후 CANCELLED로 종료(전환 없음).
                let body = params
                    .save_body
                    .then(|| format!("{}\n---\n{received}", params.history_prompt));
                let errors = record_outcome(
                    db,
                    candidate,
                    &RecordParams {
                        ctx: &ctx,
                        usage_id: prepared.usage_id,
                        usage_status: if params.mock { "mock" } else { "cancelled" },
                        http_status: None,
                        latency_ms,
                        tokens_est: Some(
                            prepared.input_tokens + quota::estimate_tokens(&received) as i64,
                        ),
                        kind: "failed",
                        mock: params.mock,
                        health: HealthAction::None,
                        transition: None,
                        specialty: &params.specialty,
                        history: Some(HistoryRecord {
                            status: "failed",
                            preview: &preview,
                            body: body.as_deref(),
                        }),
                    },
                );
                let message = if errors.is_empty() {
                    "CANCELLED:전송을 취소했습니다.".to_string()
                } else {
                    format!(
                        "INTERNAL:취소 기록에 {}했습니다. 전송은 취소됐습니다.",
                        errors.join(", ")
                    )
                };
                emit(stream_payload(
                    params,
                    "error",
                    Some(candidate.def.name),
                    None,
                    Some(message),
                ));
                return None;
            }
            Ok(false) if !received.trim().is_empty() => {
                let body = params
                    .save_body
                    .then(|| format!("{}\n---\n{received}", params.history_prompt));
                let errors = record_outcome(
                    db,
                    candidate,
                    &RecordParams {
                        ctx: &ctx,
                        usage_id: prepared.usage_id,
                        usage_status: if params.mock { "mock" } else { "succeeded" },
                        http_status: Some(200),
                        latency_ms,
                        tokens_est: Some(
                            prepared.input_tokens + quota::estimate_tokens(&received) as i64,
                        ),
                        kind: "success",
                        mock: params.mock,
                        health: if params.mock {
                            HealthAction::None
                        } else {
                            HealthAction::ClearCooldown
                        },
                        transition: None,
                        specialty: &params.specialty,
                        history: Some(HistoryRecord {
                            status: "success",
                            preview: &preview,
                            body: body.as_deref(),
                        }),
                    },
                );
                if errors.is_empty() {
                    emit(stream_payload(
                        params,
                        "done",
                        Some(candidate.def.name),
                        None,
                        Some("답변을 모두 받았습니다.".to_string()),
                    ));
                    // 세션 갱신용 성공 결과(업체 id + 전체 답변).
                    return Some((candidate.def.id.to_string(), received));
                }
                emit(stream_payload(
                    params,
                    "error",
                    Some(candidate.def.name),
                    None,
                    Some(format!(
                        "INTERNAL:답변을 받았으나 {}해 성공으로 처리하지 않았습니다.",
                        errors.join(", ")
                    )),
                ));
                return None;
            }
            Ok(false) => {
                // 빈 답변: 부분수신이 없으므로 다음 후보로 전환한다.
                let error = CallError::empty_response(candidate.def.name, Some(200));
                let body = params.save_body.then(|| params.history_prompt.clone());
                let errors = record_outcome(
                    db,
                    candidate,
                    &RecordParams {
                        ctx: &ctx,
                        usage_id: prepared.usage_id,
                        usage_status: if params.mock { "mock" } else { "failed" },
                        http_status: Some(200),
                        latency_ms,
                        tokens_est: Some(prepared.input_tokens),
                        kind: "failed",
                        mock: params.mock,
                        health: HealthAction::None,
                        transition: None,
                        specialty: &params.specialty,
                        history: Some(HistoryRecord {
                            status: "failed",
                            preview: &preview,
                            body: body.as_deref(),
                        }),
                    },
                );
                if !errors.is_empty() {
                    emit(stream_payload(
                        params,
                        "error",
                        Some(candidate.def.name),
                        None,
                        Some(format!(
                            "INTERNAL:{}해 후속 호출을 중단했습니다.",
                            errors.join(", ")
                        )),
                    ));
                    return None;
                }
                emit(stream_payload(
                    params,
                    "attempt",
                    Some(candidate.def.name),
                    None,
                    Some(format!("{}:{}", error.code, error.message)),
                ));
                last_error = Some(format!("{}:{}", error.code, error.message));
            }
            Err(error) => {
                let body = params.save_body.then(|| params.history_prompt.clone());
                let errors = record_outcome(
                    db,
                    candidate,
                    &RecordParams {
                        ctx: &ctx,
                        usage_id: prepared.usage_id,
                        usage_status: if params.mock { "mock" } else { "failed" },
                        http_status: error.http_status.map(|s| s as i64),
                        latency_ms,
                        tokens_est: Some(
                            prepared.input_tokens + quota::estimate_tokens(&received) as i64,
                        ),
                        kind: "failed",
                        mock: params.mock,
                        health: HealthAction::None,
                        transition: if params.mock { None } else { Some(&error) },
                        specialty: &params.specialty,
                        history: Some(HistoryRecord {
                            status: "failed",
                            preview: &preview,
                            body: body.as_deref(),
                        }),
                    },
                );
                let coded = format!("{}:{}", error.code, error.message);
                if !errors.is_empty() {
                    emit(stream_payload(
                        params,
                        "error",
                        Some(candidate.def.name),
                        None,
                        Some(format!(
                            "INTERNAL:{}해 후속 호출을 중단했습니다. ({coded})",
                            errors.join(", ")
                        )),
                    ));
                    return None;
                }
                if !received.is_empty() || error.terminal || emit_failed.get() {
                    // 부분수신·terminal 오류·emit 실패: 전환하지 않는다.
                    emit(stream_payload(
                        params,
                        "error",
                        Some(candidate.def.name),
                        None,
                        Some(format!(
                            "{coded} 답변 도중 중단돼 다른 AI로 전환하지 않았습니다."
                        )),
                    ));
                    return None;
                }
                emit(stream_payload(
                    params,
                    "attempt",
                    Some(candidate.def.name),
                    None,
                    Some(coded.clone()),
                ));
                last_error = Some(coded);
            }
        }
    }
    if recorded_attempts == 0 {
        // 후보가 없어 시도 자체가 없던 질문도 측정 1건으로 남긴다.
        let _ = record_routing_attempt(
            db,
            &ctx,
            None,
            &params.specialty,
            "blocked",
            0,
            params.mock,
            None,
        );
    }
    emit(stream_payload(
        params,
        "error",
        None,
        None,
        Some(
            last_error.unwrap_or_else(|| {
                "NOT_CONNECTED:지금 쓸 수 있는 연결된 AI가 없습니다.".to_string()
            }),
        ),
    ));
    None
}
