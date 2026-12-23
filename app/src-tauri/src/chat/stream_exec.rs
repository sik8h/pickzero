//! 스트리밍 실행(SSE, 부분수신 후 전환 금지). 준비·기록은 execute/record 코어 공유.

use super::call::{
    best_retry_after_header, ensure_ollama_local, http_error_full, network_call_error,
    read_call_error, shared_stream_agent, should_send_bearer, stream_request_body,
};
use super::execute::{prepare_attempt, KeyWording, PrepareOptions};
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
    pub on_outcome: Option<Arc<OutcomeHook>>,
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

/// delta 합병(EU2 결함13): 업체가 토큰 단위로 잘게 보내면
/// 이벤트마다 IPC·화면 렌더가 일어나므로, 첫 조각은 즉시
/// 보내고(첫 토큰 지연 방지) 이후는 256자 또는 50ms 단위로
/// 합쳐 보낸다. 표시 상한(MAX_ANSWER_CHARS) 강제도 여기서
/// 함께 한다(종전 on_delta 클로저와 같은 규칙).
struct DeltaCoalescer {
    buffer: String,
    emitted_chars: usize,
    overflow: bool,
    last_emit: Option<Instant>,
    /// 버퍼에 첫 조각이 들어간 시각(SU11 주기 flush 기준).
    buffered_since: Option<Instant>,
}

impl DeltaCoalescer {
    fn new() -> Self {
        Self {
            buffer: String::new(),
            emitted_chars: 0,
            overflow: false,
            last_emit: None,
            buffered_since: None,
        }
    }

    fn push(&mut self, text: &str, emit_piece: &mut dyn FnMut(String)) {
        let remaining =
            MAX_ANSWER_CHARS.saturating_sub(self.emitted_chars + self.buffer.chars().count());
        if text.chars().count() > remaining {
            self.overflow = true;
        }
        let piece: String = text.chars().take(remaining).collect();
        if piece.is_empty() {
            return;
        }
        if self.buffer.is_empty() {
            self.buffered_since = Some(Instant::now());
        }
        self.buffer.push_str(&piece);
        let due = self.last_emit.is_none()
            || self.buffer.chars().count() >= 256
            || self
                .last_emit
                .is_some_and(|at| at.elapsed() >= Duration::from_millis(50));
        if due {
            self.flush(emit_piece);
        }
    }

    fn flush(&mut self, emit_piece: &mut dyn FnMut(String)) {
        if self.buffer.is_empty() {
            return;
        }
        let piece = std::mem::take(&mut self.buffer);
        self.buffered_since = None;
        self.emitted_chars += piece.chars().count();
        self.last_emit = Some(Instant::now());
        emit_piece(piece);
    }

    /// 주기 flush(SU11): 업체가 작은 조각 뒤 멈추면 다음 push가
    /// 올 때까지 화면에 안 나가던 정체를 막는다. 버퍼 첫 조각
    /// 뒤 50ms가 지났으면 보낸다.
    fn flush_if_due(&mut self, emit_piece: &mut dyn FnMut(String)) {
        if self
            .buffered_since
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(50))
        {
            self.flush(emit_piece);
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
    stream_payload_full(params, event_type, provider, None, text, message, None)
}

/// 모델·종료 사유까지 싣는 페이로드. 분야 label을 모델로 오표기하지
/// 않게 실제 호출 모델명을 따로 보낸다. provider는 표시 이름이 아니라
/// 업체 id다(EE2 결함2: 고정 업체 대조를 이름으로 하지 않기 위함).
fn stream_payload_full(
    params: &StreamParams,
    event_type: &str,
    provider: Option<&str>,
    model: Option<&str>,
    text: Option<String>,
    message: Option<String>,
    finish_reason: Option<String>,
) -> StreamEventPayload {
    StreamEventPayload {
        request_id: params.request_id.clone(),
        event_type: event_type.to_string(),
        provider: provider.map(str::to_string),
        model: model.map(str::to_string),
        text,
        message,
        specialty: Some(params.specialty.clone()),
        label: Some(params.label.clone()),
        finish_reason,
    }
}

/// 스트림 호출 결과: 취소 여부·실제 전송 여부·업체 종료 사유.
#[derive(Clone, Debug)]
pub(super) struct StreamCallOutcome {
    pub cancelled: bool,
    pub sent: bool,
    pub finish_reason: Option<String>,
}

/// 실제 스트리밍 호출(OpenAI 호환 업체). stream:true SSE를 읽어 delta를 콜백한다.
/// usage 실측 청크는 usage에 누적한다(큰 쪽). 부분수신 뒤 오류는
/// CallError로 돌려주며 호출 쪽이 텍스트 유무로 전환 금지 여부를 판단한다.
pub(super) fn real_stream_call(
    candidate: &Candidate,
    messages: &[ChatMessage],
    api_key: Option<&str>,
    token: &CancelToken,
    on_delta: &mut dyn FnMut(&str),
    received: &mut String,
    usage: &mut Option<quota::UsageReport>,
) -> Result<StreamCallOutcome, CallError> {
    if token.is_cancelled() {
        return Ok(StreamCallOutcome {
            cancelled: true,
            sent: false,
            finish_reason: None,
        });
    }
    if let Err(e) = guard::check_model(candidate.def, &candidate.base_url, &candidate.model) {
        return Err(CallError::new(None, "COST_GUARD_BLOCKED", e).pre_send());
    }
    ensure_ollama_local(candidate)?;
    // 확인하는 동안 취소됐으면 질문을 보내지 않는다.
    if token.is_cancelled() {
        return Ok(StreamCallOutcome {
            cancelled: true,
            sent: false,
            finish_reason: None,
        });
    }
    // 읽기 조각(per_read)은 취소 반영용이고, 무진행 판정은 첫 토큰·
    // 청크 간격 기준으로 따로 한다(T2). 전체 상한도 둔다.
    let agent = shared_stream_agent();
    let base = candidate.base_url.trim_end_matches('/');
    let url = format!("{base}/chat/completions");
    // stream_options.include_usage로 추론 토큰 포함 usage 실측을 요청한다.
    let body = stream_request_body(&candidate.model, messages);
    let mut request = agent.post(&url).header("Accept", "text/event-stream");
    // auth=none(ollama)은 키가 있어도 Bearer를 보내지 않는다(TI3).
    if should_send_bearer(candidate.def, api_key) {
        let key = api_key.unwrap_or_default();
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let mut response = request
        .send_json(body)
        .map_err(|e| network_call_error(candidate.def.name, &e))?;
    let status = response.status().as_u16();
    // 429 쿨다운에 업체 Retry-After를 반영한다(BD2). 2xx로 시작해
    // SSE 내부 오류로 429가 와도 헤더 지시를 잃지 않게 들고 간다(DH2).
    let retry_after = best_retry_after_header(response.headers());
    if !(200..300).contains(&status) {
        let mut text = String::new();
        let _ = response
            .body_mut()
            .as_reader()
            .take(64 * 1024)
            .read_to_string(&mut text);
        return Err(http_error_full(
            candidate.def.name,
            status,
            &text,
            api_key,
            candidate.cooldown_secs,
            retry_after.as_deref(),
        ));
    }
    let mut sse_error: Option<SseError> = None;
    let mut finish_reason: Option<String> = None;
    let mut answer_too_large = false;
    let mut received_chars = received.chars().count();
    let reader = response.body_mut().as_reader();
    let outcome = stream_sse_reader_with_idle(
        reader,
        Some(token),
        Some(IdleTimeouts {
            first_delta: Duration::from_secs(STREAM_FIRST_TOKEN_TIMEOUT_SECS),
            delta_gap: Duration::from_secs(STREAM_CHUNK_GAP_TIMEOUT_SECS),
        }),
        |event| match event {
            SseEvent::Delta(text) => {
                // 답변 상한을 넘는 delta는 상한에 닿는 부분까지만
                // 누적·전송하고 읽기를 멈춘다(DA2 결함3: 통째 폐기 금지).
                let delta_chars = text.chars().count();
                if received_chars + delta_chars > MAX_ANSWER_CHARS {
                    let fitting: String = text
                        .chars()
                        .take(MAX_ANSWER_CHARS - received_chars)
                        .collect();
                    if !fitting.is_empty() {
                        received.push_str(&fitting);
                        on_delta(&fitting);
                    }
                    answer_too_large = true;
                    return false;
                }
                received_chars += delta_chars;
                received.push_str(&text);
                on_delta(&text);
                true
            }
            SseEvent::Usage(report) => {
                if usage
                    .map(|u| report.total_tokens > u.total_tokens)
                    .unwrap_or(true)
                {
                    *usage = Some(report);
                }
                true
            }
            SseEvent::FinishReason(reason) => {
                finish_reason = Some(reason);
                true
            }
            SseEvent::Done => true,
            SseEvent::Error(error) => {
                sse_error = Some(error);
                false
            }
        },
    );
    if answer_too_large {
        // 상한 구제분도 절단 표식을 달아 오류 이벤트까지 정합하게
        // 표시한다(EC2). 원래 사유가 부분 답변 계열이면 유지한다.
        return Err(
            CallError::answer_too_large(candidate.def.name, Some(status))
                .with_usage(*usage)
                .with_finish_reason(Some(over_limit_finish_reason(finish_reason.as_deref()))),
        );
    }
    if let Some(error) = sse_error {
        // 크기 상한 초과는 상한 구제와 같은 절단 표식으로 마감한다
        // (EK2). 원래 종료 사유가 부분 답변 계열이면 그 표식을
        // 유지하고, 아니면 우리 상한 표식을 단다.
        let size_limit = error.size_limit;
        let mut call_error =
            sse_call_error(candidate, error, api_key, retry_after.as_deref()).with_usage(*usage);
        if size_limit {
            call_error = call_error
                .with_finish_reason(Some(over_limit_finish_reason(finish_reason.as_deref())));
        }
        return Err(call_error);
    }
    match outcome {
        Ok(StreamOutcome::Cancelled { .. }) => Ok(StreamCallOutcome {
            cancelled: true,
            sent: true,
            finish_reason: None,
        }),
        Ok(StreamOutcome::Incomplete { .. }) => {
            if token.is_cancelled() {
                return Ok(StreamCallOutcome {
                    cancelled: true,
                    sent: true,
                    finish_reason: None,
                });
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
            )
            .with_usage(*usage))
        }
        Ok(StreamOutcome::IdleTimeout { first_token, .. }) => {
            if token.is_cancelled() {
                return Ok(StreamCallOutcome {
                    cancelled: true,
                    sent: true,
                    finish_reason: None,
                });
            }
            // 수락(2xx) 뒤 무진행 타임아웃(T2): 부분수신이 있으면
            // 호출 쪽이 전환을 막고, 없으면 전환하되 이미 한도/
            // 과금됐을 수 있음을 문구에 명시한다.
            let mut call_error = CallError::new(
                Some(status),
                "TIMEOUT",
                if first_token {
                    format!(
                        "{} 첫 답변이 {}초 동안 오지 않아 중단했습니다. 요청이 이미 접수돼 한도/과금됐을 수 있습니다.",
                        candidate.def.name, STREAM_FIRST_TOKEN_TIMEOUT_SECS
                    )
                } else {
                    format!(
                        "{} 답변이 {}초 동안 이어지지 않아 중단했습니다. 이미 한도/과금됐을 수 있습니다.",
                        candidate.def.name, STREAM_CHUNK_GAP_TIMEOUT_SECS
                    )
                },
            );
            call_error.terminal = !received.is_empty();
            Err(call_error.with_usage(*usage))
        }
        Ok(_) => Ok(StreamCallOutcome {
            cancelled: false,
            sent: true,
            finish_reason,
        }),
        Err(e) => {
            if token.is_cancelled() {
                return Ok(StreamCallOutcome {
                    cancelled: true,
                    sent: true,
                    finish_reason: None,
                });
            }
            // 부분수신 뒤 읽기 실패도 전환 금지(terminal). 원문은
            // 표시하지 않고 분류 문구만 쓴다(AD2).
            let mut call_error = read_call_error(candidate.def.name, Some(status), &e);
            call_error.terminal = !received.is_empty();
            Err(call_error.with_usage(*usage))
        }
    }
}

/// SSE error 객체를 CallError로 바꾼다. 크기 상한 초과는
/// ANSWER_TOO_LARGE·절단 표식(EC2 정합, EK2), code/status가 402/401/403/429면
/// HTTP 오류와 같은 상태전이(비활성·쿨다운)를 타게 한다.
/// 키·이메일·계정ID 등이 메시지에 섞여 있으면 공통 redaction으로
/// 제거하고 200자로 제한한다(AD2).
pub(super) fn sse_call_error(
    candidate: &Candidate,
    error: SseError,
    api_key: Option<&str>,
    retry_after_header: Option<&str>,
) -> CallError {
    let redacted = redact_sensitive(&error.message, api_key);
    let detail: String = redacted.chars().take(200).collect();
    if error.size_limit {
        // EK2 결함4: SSE 크기 상한 초과가 PROVIDER_ERROR·표식 없음으로
        // 나가면 상한 구제(ANSWER_TOO_LARGE·절단 표식)와 어긋나
        // 부분 답변이 완성 답변처럼 표시·기록될 수 있다. 같은 코드·
        // 표식으로 마감하고 상한 사유 문구는 유지한다.
        return CallError::terminal(
            error.status,
            "ANSWER_TOO_LARGE",
            format!(
                "{} 스트리밍 오류: {detail} 중복 한도를 막기 위해 다른 AI로 전환하지 않습니다.",
                candidate.def.name
            ),
        )
        .with_finish_reason(Some(over_limit_finish_reason(None)));
    }
    match error.status {
        Some(status @ (402 | 401 | 403 | 429)) => {
            // SSE 내부 지시(retry_after_secs)와 HTTP 헤더 지시를
            // 모두 넘겨 http_error_full이 큰 쪽을 고르게 한다(DH2
            // 결함2·3: 종전에는 내부 지시가 여기서 소실됐다).
            let mut error_obj = serde_json::json!({"message": detail});
            if let Some(secs) = error.retry_after_secs {
                error_obj["retry_after"] = serde_json::json!(secs);
            }
            let body = serde_json::json!({"error": error_obj}).to_string();
            let mut call_error = http_error_full(
                candidate.def.name,
                status,
                &body,
                None,
                candidate.cooldown_secs,
                retry_after_header,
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

/// 스트림 호출 1건: Ok(cancelled 여부·전송 여부), Err=실패.
/// received에는 부분수신분, usage에는 usage 실측이 누적된다.
type StreamCaller<'a> = dyn Fn(
        &Candidate,
        &StreamParams,
        Option<&str>,
        &CancelToken,
        &mut dyn FnMut(&str),
        &mut String,
        &mut Option<quota::UsageReport>,
    ) -> Result<StreamCallOutcome, CallError>
    + Sync
    + 'a;

fn production_stream_call(
    candidate: &Candidate,
    params: &StreamParams,
    api_key: Option<&str>,
    token: &CancelToken,
    on_delta: &mut dyn FnMut(&str),
    received: &mut String,
    usage: &mut Option<quota::UsageReport>,
) -> Result<StreamCallOutcome, CallError> {
    if params.mock {
        let outcome = mock_call(
            candidate,
            &[ChatMessage::user(params.history_prompt.clone())],
            None,
        )?;
        let outcome = mock_stream_with_delay(
            &outcome.text,
            14,
            Duration::from_millis(25),
            Some(token),
            |piece| {
                received.push_str(piece);
                on_delta(piece);
                true
            },
        );
        Ok(StreamCallOutcome {
            cancelled: matches!(outcome, StreamOutcome::Cancelled { .. }),
            sent: false,
            finish_reason: None,
        })
    } else if candidate.def.executor == Executor::CohereChat {
        // Cohere는 OpenAI 호환 SSE가 아니므로 일반 호출 후 한 번에 delta로 보낸다.
        let outcome = real_call(candidate, &params.effective_messages(), api_key)?;
        single_delta_outcome(candidate, outcome, token, on_delta, received, usage)
    } else {
        real_stream_call(
            candidate,
            &params.effective_messages(),
            api_key,
            token,
            on_delta,
            received,
            usage,
        )
    }
}

/// 단일 delta로 보내는 호출(Cohere)의 마감(EC2). 상한 구제분
/// (over_limit)은 성공으로 위장하지 않는다: 구제분만 표시한 뒤
/// 절단 표식을 단 ANSWER_TOO_LARGE로 끝내 세션 맥락 진입을
/// 막는다(SSE 상한 구제와 같은 규칙).
pub(super) fn single_delta_outcome(
    candidate: &Candidate,
    outcome: CallOutcome,
    token: &CancelToken,
    on_delta: &mut dyn FnMut(&str),
    received: &mut String,
    usage: &mut Option<quota::UsageReport>,
) -> Result<StreamCallOutcome, CallError> {
    *usage = outcome.usage;
    if token.is_cancelled() {
        return Ok(StreamCallOutcome {
            cancelled: true,
            sent: true,
            finish_reason: None,
        });
    }
    received.push_str(&outcome.text);
    on_delta(&outcome.text);
    if outcome.over_limit || answer_over_limit(&outcome.text) {
        return Err(CallError::answer_too_large(candidate.def.name, Some(200))
            .with_usage(*usage)
            .with_finish_reason(Some(over_limit_finish_reason(
                outcome.finish_reason.as_deref(),
            ))));
    }
    Ok(StreamCallOutcome {
        cancelled: false,
        sent: true,
        finish_reason: outcome.finish_reason.clone(),
    })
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
    let attempt_total = eligible.len().min(MAX_AUTO_CANDIDATES);
    for (attempt_index, candidate) in eligible.iter().take(MAX_AUTO_CANDIDATES).enumerate() {
        // 실제로 다음 후보가 있을 때만 attempt 문구에 전환을 알린다.
        // 마지막 후보·단독 후보에서 "다음 후보로 넘어갑니다" 오표시 금지(AD2).
        let has_next = attempt_index + 1 < attempt_total;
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
                Some(err("CANCELLED", "전송을 취소했습니다.")),
            ));
            return None;
        }
        // 호출 전 준비(비용가드 재검사·키 해결·한도 예약)는 일반/비교/
        // 업체 테스트와 같은 코어다. 차단 attempt 이벤트 시점도 코어가
        // 기존 순서(가드·예약은 기록 전, 키는 기록 뒤)를 유지한다.
        // 토큰 추정·사전검사는 세션 맥락 포함 전체 전송분 기준이다.
        let effective_messages = params.effective_messages();
        let estimate_text = messages_text(&effective_messages);
        let prepared = match prepare_attempt(
            db,
            candidate,
            &ctx,
            &params.specialty,
            &estimate_text,
            effective_messages.len(),
            params.mock,
            params
                .key_resolver
                .as_deref()
                .map(|r| r as &KeyResolver<'_>),
            &PrepareOptions {
                purpose: "chat",
                // 스트리밍은 auto 전용이라 조건부 confirm을 인정하지
                // 않고 후보별 check_call로 이중 차단한다(DG2 결함1).
                guard_confirm: false,
                key_wording: KeyWording::Standard,
                strict_terminal_record: false,
            },
            &mut |message| {
                emit(stream_payload_full(
                    params,
                    "attempt",
                    Some(candidate.def.id),
                    Some(&candidate.model),
                    None,
                    Some(if has_next {
                        format!("{message} 다음 후보로 넘어갑니다.")
                    } else {
                        message.to_string()
                    }),
                    None,
                ));
            },
        ) {
            Ok(prepared) => prepared,
            Err(blocked) => {
                recorded_attempts += 1;
                if blocked.terminal {
                    emit(stream_payload_full(
                        params,
                        "error",
                        Some(candidate.def.id),
                        Some(&candidate.model),
                        None,
                        Some(blocked.message),
                        None,
                    ));
                    return None;
                }
                last_error = Some(blocked.message);
                continue;
            }
        };
        recorded_attempts += 1; // record_outcome이 이 시도를 기록한다.
        emit(stream_payload_full(
            params,
            "attempt",
            Some(candidate.def.id),
            Some(&candidate.model),
            None,
            Some(if prepared.warn80 {
                "답변을 받는 중입니다. (이 업체 한도를 80% 이상 사용 중입니다)".to_string()
            } else {
                "답변을 받는 중입니다.".to_string()
            }),
            None,
        ));
        let started = Instant::now();
        let mut received = String::new();
        let mut usage: Option<quota::UsageReport> = None;
        // 표시 상한 강제(DA2 결함3): 모의·Cohere 단일 delta·주입
        // 호출이 상한을 넘겨 보내도 화면에는 상한까지만 나가고,
        // 초과 사실은 아래에서 ANSWER_TOO_LARGE로 전환한다.
        let mut coalescer = DeltaCoalescer::new();
        // attempt 이벤트 전송에 실패했으면 업체를 부르지 않고 취소로 기록한다.
        let result = if emit_failed.get() || token.is_cancelled() {
            // 준비 도중 취소됐으면 업체를 부르지 않는다(T2).
            Ok(StreamCallOutcome {
                cancelled: true,
                sent: false,
                finish_reason: None,
            })
        } else {
            let mut emit_piece = |piece: String| {
                emit(stream_payload_full(
                    params,
                    "delta",
                    Some(candidate.def.id),
                    Some(&candidate.model),
                    Some(piece),
                    None,
                    None,
                ));
            };
            // 호출은 스코프 스레드에서 돌리고 delta는 채널로 받아
            // 이 스레드가 합병·전송한다(SU11). 업체가 멈춰도
            // 50ms 주기로 flush_if_due를 불러 버퍼가 화면에
            // 정체되지 않는다. emit은 이 스레드에서만 부른다.
            let result = std::thread::scope(|scope| {
                let (tx, rx) = std::sync::mpsc::channel::<String>();
                let received_ref = &mut received;
                let usage_ref = &mut usage;
                let api_key = prepared.api_key.as_deref();
                let handle = scope.spawn(move || {
                    let mut on_delta = |text: &str| {
                        let _ = tx.send(text.to_string());
                    };
                    caller(
                        candidate,
                        params,
                        api_key,
                        token,
                        &mut on_delta,
                        received_ref,
                        usage_ref,
                    )
                });
                loop {
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(text) => coalescer.push(&text, &mut emit_piece),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            coalescer.flush_if_due(&mut emit_piece);
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                match handle.join() {
                    Ok(result) => result,
                    Err(_) => Err(CallError::new(
                        None,
                        "INTERNAL",
                        "스트리밍 호출 작업이 중단됐습니다. 한도가 쓰였을 수 있어 자동 재시도하지 않습니다.",
                    )),
                }
            });
            // 합병 잔여분은 종료·기록 전에 전부 보낸다(EU2 결함13).
            coalescer.flush(&mut emit_piece);
            result
        };
        let delta_overflow = coalescer.overflow;
        let latency_ms = started.elapsed().as_millis() as i64;
        let preview = format!(
            "{} · {} · {}",
            params.label, candidate.def.name, candidate.model
        );
        // emit 실패·호출 반환 뒤 취소로 와도 취소로 기록한다
        // (fail-closed, DF2). 성공·실패 어느 쪽이든 취소가 이긴다.
        let result = match result {
            Ok(outcome) if emit_failed.get() || token.is_cancelled() => Ok(StreamCallOutcome {
                cancelled: true,
                sent: outcome.sent,
                finish_reason: None,
            }),
            Err(error) if emit_failed.get() || token.is_cancelled() => Ok(StreamCallOutcome {
                cancelled: true,
                sent: error.sent,
                finish_reason: None,
            }),
            other => other,
        };
        // 답변 상한 강제(주입 호출 포함): 완료로 온 거대 답변은
        // terminal 실패로 바꾸고, 기록 본문용 부분수신은 상한까지만 남긴다.
        let result = match result {
            Ok(outcome)
                if !outcome.cancelled
                    && (delta_overflow
                        || answer_over_limit(&received)
                        || normalize_finish_reason(outcome.finish_reason.as_deref())
                            == "answer_too_large") =>
            {
                // 상한 구제분은 사유와 무관하게 성공·세션 맥락으로
                // 넘기지 않고 절단 표식을 단 실패로 마감한다(EC2).
                Err(CallError::answer_too_large(candidate.def.name, Some(200))
                    .with_usage(usage)
                    .with_finish_reason(Some(over_limit_finish_reason(
                        outcome.finish_reason.as_deref(),
                    ))))
            }
            other => other,
        };
        if answer_over_limit(&received) {
            received = truncate_answer_chars(&received);
        }
        let finish_reason = match &result {
            Ok(outcome) => outcome.finish_reason.clone(),
            Err(_) => None,
        };
        match result {
            Ok(outcome) if outcome.cancelled => {
                // 취소(또는 emit 실패): 기록 후 CANCELLED로 종료(전환 없음).
                // 본문은 성공 행에만 저장되는 불변식(db::history_insert)
                // 이라 취소 부분답변은 기록 본문에 남지 않는다. 화면
                // 복사·파일 저장이 부분답변을 남기는 경로다.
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
                        tokens_est: Some(cancel_tokens(
                            prepared.input_tokens,
                            quota::estimate_tokens(&received),
                            params.mock,
                            outcome.sent,
                            usage,
                        )),
                        kind: "cancelled",
                        mock: params.mock,
                        health: HealthAction::None,
                        transition: None,
                        snapshot_verified: prepared.snapshot_verified,
                        specialty: &params.specialty,
                        cancel_token: None,
                        history: Some(HistoryRecord {
                            // 취소는 실패와 구분해 기록한다(BS2+CA2).
                            status: "cancelled",
                            preview: &preview,
                            body: body.as_deref(),
                        }),
                    },
                );
                let message = if errors.is_empty() {
                    err("CANCELLED", "전송을 취소했습니다.")
                } else {
                    err(
                        "INTERNAL",
                        format!(
                            "취소 기록에 {}했습니다. 전송은 취소됐습니다.",
                            errors.join(", ")
                        ),
                    )
                };
                emit(stream_payload_full(
                    params,
                    "error",
                    Some(candidate.def.id),
                    Some(&candidate.model),
                    None,
                    Some(message),
                    None,
                ));
                return None;
            }
            Ok(_) if !received.trim().is_empty() => {
                let body = params.save_body.then(|| {
                    match partial_answer_marker(finish_reason.as_deref()) {
                        Some(marker) => {
                            format!("{}\n---\n{marker}\n{received}", params.history_prompt)
                        }
                        None => format!("{}\n---\n{received}", params.history_prompt),
                    }
                });
                let errors = record_outcome(
                    db,
                    candidate,
                    &RecordParams {
                        ctx: &ctx,
                        usage_id: prepared.usage_id,
                        usage_status: if params.mock { "mock" } else { "succeeded" },
                        http_status: Some(200),
                        latency_ms,
                        tokens_est: Some(success_tokens(
                            prepared.input_tokens,
                            quota::estimate_tokens(&received),
                            params.mock,
                            usage,
                        )),
                        kind: "success",
                        mock: params.mock,
                        health: if params.mock {
                            HealthAction::None
                        } else {
                            HealthAction::ClearCooldown {
                                expected_cooldown: prepared.cooldown_before.clone(),
                            }
                        },
                        transition: None,
                        snapshot_verified: prepared.snapshot_verified,
                        specialty: &params.specialty,
                        // 성공 기록 중 취소 반영(SU3).
                        cancel_token: Some(token),
                        history: Some(HistoryRecord {
                            status: "success",
                            preview: &preview,
                            body: body.as_deref(),
                        }),
                    },
                );
                if errors.is_empty() {
                    emit(stream_payload_full(
                        params,
                        "done",
                        Some(candidate.def.id),
                        Some(&candidate.model),
                        None,
                        Some(match partial_answer_label(finish_reason.as_deref()) {
                            Some(label) => format!("{label} 상태로 끝났습니다."),
                            None => "답변을 모두 받았습니다.".to_string(),
                        }),
                        finish_reason.clone(),
                    ));
                    // 세션 갱신용 성공 결과(업체 id + 전체 답변).
                    return Some((candidate.def.id.to_string(), received));
                }
                emit(stream_payload_full(
                    params,
                    "error",
                    Some(candidate.def.id),
                    Some(&candidate.model),
                    None,
                    Some(err(
                        "INTERNAL",
                        format!(
                            "답변을 받았으나 {}해 성공으로 처리하지 않았습니다.",
                            errors.join(", ")
                        ),
                    )),
                    finish_reason.clone(),
                ));
                return None;
            }
            Ok(outcome) => {
                // 빈 답변: 부분수신이 없으므로 다음 후보로 전환한다.
                // 전송된 호출이면 출력 예약은 환불하지 않는다.
                let error = CallError::empty_response_with_reason(
                    candidate.def.name,
                    Some(200),
                    outcome.finish_reason.as_deref(),
                )
                .with_usage(usage);
                let error = if outcome.sent || params.mock {
                    error
                } else {
                    error.pre_send()
                };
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
                        tokens_est: Some(failure_tokens(
                            prepared.input_tokens,
                            0,
                            params.mock,
                            &error,
                        )),
                        kind: "failed",
                        mock: params.mock,
                        health: HealthAction::None,
                        transition: None,
                        snapshot_verified: prepared.snapshot_verified,
                        specialty: &params.specialty,
                        cancel_token: None,
                        history: Some(HistoryRecord {
                            status: "failed",
                            preview: &preview,
                            body: body.as_deref(),
                        }),
                    },
                );
                if !errors.is_empty() {
                    emit(stream_payload_full(
                        params,
                        "error",
                        Some(candidate.def.id),
                        Some(&candidate.model),
                        None,
                        Some(err(
                            "INTERNAL",
                            format!("{}해 후속 호출을 중단했습니다.", errors.join(", ")),
                        )),
                        None,
                    ));
                    return None;
                }
                let coded = err(error.code, &error.message);
                // 빈 답변도 접수된 호출이라 전환 시 중복 소모를 고지한다(BD2).
                let notice = if has_next && !params.mock && error.is_ambiguous() {
                    format!(" {AMBIGUOUS_FAILOVER_NOTICE}")
                } else {
                    String::new()
                };
                emit(stream_payload_full(
                    params,
                    "attempt",
                    Some(candidate.def.id),
                    Some(&candidate.model),
                    None,
                    Some(if has_next {
                        format!("{coded}{notice} 다음 후보로 넘어갑니다.")
                    } else {
                        coded.clone()
                    }),
                    outcome.finish_reason.clone(),
                ));
                last_error = Some(coded);
            }
            Err(error) => {
                // 실패 행 본문은 저장 층에서 버려진다(성공 행만 본문
                // 저장). 오류 부분답변은 화면 복사·파일 저장으로 남긴다.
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
                        tokens_est: Some(failure_tokens(
                            prepared.input_tokens,
                            quota::estimate_tokens(&received),
                            params.mock,
                            &error,
                        )),
                        kind: "failed",
                        mock: params.mock,
                        health: HealthAction::None,
                        transition: if params.mock { None } else { Some(&error) },
                        snapshot_verified: prepared.snapshot_verified,
                        specialty: &params.specialty,
                        cancel_token: None,
                        history: Some(HistoryRecord {
                            status: "failed",
                            preview: &preview,
                            body: body.as_deref(),
                        }),
                    },
                );
                let coded = err(error.code, &error.message);
                if !errors.is_empty() {
                    emit(stream_payload_full(
                        params,
                        "error",
                        Some(candidate.def.id),
                        Some(&candidate.model),
                        None,
                        Some(err(
                            "INTERNAL",
                            format!(
                                "{}해 후속 호출을 중단했습니다. (원래 오류: {})",
                                errors.join(", "),
                                error.message
                            ),
                        )),
                        error.finish_reason.as_deref().map(str::to_owned),
                    ));
                    return None;
                }
                if !received.is_empty() || error.terminal || emit_failed.get() {
                    // 부분수신·terminal 오류·emit 실패: 전환하지 않는다.
                    // "답변 도중"은 실제로 받은 답변이 있을 때만 쓴다(T2).
                    let suffix = if !received.is_empty() {
                        " 답변 도중 중단돼 다른 AI로 전환하지 않았습니다."
                    } else if coded.contains("전환하지 않습니다") {
                        ""
                    } else {
                        " 중복 한도를 막기 위해 다른 AI로 전환하지 않았습니다."
                    };
                    emit(stream_payload_full(
                        params,
                        "error",
                        Some(candidate.def.id),
                        Some(&candidate.model),
                        None,
                        Some(format!("{coded}{suffix}")),
                        error.finish_reason.as_deref().map(str::to_owned),
                    ));
                    return None;
                }
                // 모호 실패 뒤 전환하면 중복 소모 가능성을 고지한다(BD2).
                let notice = if has_next && !params.mock && error.is_ambiguous() {
                    format!(" {AMBIGUOUS_FAILOVER_NOTICE}")
                } else {
                    String::new()
                };
                emit(stream_payload_full(
                    params,
                    "attempt",
                    Some(candidate.def.id),
                    Some(&candidate.model),
                    None,
                    Some(if has_next {
                        format!("{coded}{notice} 다음 후보로 넘어갑니다.")
                    } else {
                        coded.clone()
                    }),
                    error.finish_reason.as_deref().map(str::to_owned),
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
                err(
                    "NOT_CONNECTED",
                    "지금 쓸 수 있는 연결된 AI가 없습니다. 연결 여부뿐 아니라 꺼짐·쿨다운·한도·조건부 제외·키 저장소 상태를 AI 연결·한도 화면에서 확인해 주세요.",
                )
            }),
        ),
    ));
    None
}

#[cfg(test)]
mod coalescer_tests {
    use super::DeltaCoalescer;
    use std::time::{Duration, Instant};

    #[test]
    fn flush_if_due_releases_stalled_buffer_su11() {
        // SU11: 작은 조각 뒤 업체가 멈춰도 주기 flush가 버퍼를
        // 내보낸다(다음 push 대기 금지).
        let mut coalescer = DeltaCoalescer::new();
        let mut emitted: Vec<String> = Vec::new();
        coalescer.push("첫", &mut |piece| emitted.push(piece));
        coalescer.push("조각", &mut |piece| emitted.push(piece));
        assert_eq!(emitted, vec!["첫".to_string()], "둘째 조각은 합병 대기");
        // 아직 50ms 전이면 내보내지 않는다.
        coalescer.flush_if_due(&mut |piece| emitted.push(piece));
        assert_eq!(emitted.len(), 1);
        coalescer.buffered_since = Some(Instant::now() - Duration::from_millis(60));
        coalescer.flush_if_due(&mut |piece| emitted.push(piece));
        assert_eq!(emitted, vec!["첫".to_string(), "조각".to_string()]);
    }
}
