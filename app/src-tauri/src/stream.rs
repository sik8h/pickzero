//! 스트리밍(SSE) 기반 모듈.
//!
//! 구성:
//! 1. [`SseParser`] — OpenAI 호환 SSE(`data: ...` 줄, `[DONE]`) 파서.
//!    네트워크 청크가 줄 중간·UTF-8 문자 중간에서 끊겨도 버퍼에 모아 처리한다.
//! 2. [`CancelRegistry`] / [`CancelToken`] — `request_id`별 취소 토큰 레지스트리.
//! 3. [`mock_stream`] — 모의 스트리밍 생성기(실제 API 호출 없이 청크 콜백).
//! 4. [`stream_sse_reader`] — 임의의 [`std::io::Read`]를 SSE로 읽어 이벤트를 콜백한다.
//!    실제 HTTP 응답 본문(예: ureq 응답 리더)을 그대로 넘기면 되며,
//!    이 모듈 자체는 ureq에 의존하지 않는다(기존 `serde_json`만 사용).
//!
//! 주의: [`stream_sse_reader`]의 취소 확인은 읽기(read) 사이에서만 이뤄진다.
//! 서버가 데이터를 보내지 않고 연결만 유지하면 read가 블록될 수 있으므로,
//! 호출 측은 HTTP 클라이언트 쪽 읽기 타임아웃을 함께 설정해야 한다.

use std::collections::HashMap;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---------------------------------------------------------------------------
// 1. SSE 파서
// ---------------------------------------------------------------------------

/// SSE 오류 1건. status는 error 객체의 code/status에서 뽑은 HTTP 상태(있으면),
/// terminal이면 부분수신·상한 초과처럼 다른 업체로 전환하면 안 되는 오류다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseError {
    pub message: String,
    pub status: Option<u16>,
    pub terminal: bool,
}

impl SseError {
    fn plain(message: String) -> Self {
        Self {
            message,
            status: None,
            terminal: false,
        }
    }
    fn terminal(message: String) -> Self {
        Self {
            message,
            status: None,
            terminal: true,
        }
    }
}

/// 수신 상한: 한 줄 1MB, 스트림 전체 4MB. 초과하면 terminal 오류로 끊는다.
pub const MAX_SSE_LINE_BYTES: usize = 1024 * 1024;
pub const MAX_SSE_TOTAL_BYTES: usize = 4 * 1024 * 1024;

/// 파서가 내놓는 이벤트.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseEvent {
    /// `choices[0].delta.content`(또는 `choices[0].text`) 텍스트 조각.
    Delta(String),
    /// `data: [DONE]` 수신. 이후 데이터는 무시된다.
    Done,
    /// 오류 줄: JSON 파싱 실패, 또는 `{"error": ...}` 형태의 오류 응답.
    Error(SseError),
}

/// OpenAI 호환 SSE 증분 파서.
///
/// 사용법: 네트워크에서 받은 바이트를 [`SseParser::feed`]에 그대로 넣고,
/// 반환된 이벤트를 처리한다. 스트림이 끝나면 [`SseParser::finish`]로
/// 개행 없이 남은 마지막 줄까지 비운다.
///
/// 처리 규칙:
/// - 줄 단위(`\n`, `\r\n` 모두 허용)로 나누고, 완성되지 않은 줄은 버퍼에 남긴다.
///   청크 경계가 UTF-8 다중바이트 문자 중간이어도 바이트 버퍼라 안전하다.
/// - 빈 줄이 오면 모아 둔 `data:` 줄들을 `\n`으로 이어 하나의 이벤트로 확정한다
///   (SSE 규격). OpenAI 호환 서버는 이벤트마다 빈 줄을 보낸다.
/// - `:`로 시작하는 주석 줄과 `event:`/`id:`/`retry:` 등 `data:`가 아닌 필드는 무시한다.
/// - `data: [DONE]`이면 [`SseEvent::Done`]을 내고 이후 입력은 전부 무시한다.
/// - 역할만 담긴 첫 청크(`delta.content`가 없거나 `null`)와 빈 content는 이벤트를 내지 않는다.
/// - JSON이 깨진 data 줄은 [`SseEvent::Error`]로 내고 파싱은 계속한다.
/// - 한 줄·한 이벤트가 1MB를 넘으면 terminal 오류로 끊는다.
#[derive(Debug, Default)]
pub struct SseParser {
    /// 아직 개행이 오지 않은 부분 줄(바이트).
    line_buf: Vec<u8>,
    /// 빈 줄로 확정되기 전 모아 둔 `data:` 값들.
    data_lines: Vec<String>,
    /// `[DONE]` 수신 여부.
    done: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// `[DONE]`을 이미 받았는지 여부.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// 바이트 청크를 넣어 완성된 이벤트들을 반환한다.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if self.done {
            return events;
        }
        self.line_buf.extend_from_slice(chunk);
        // 줄 상한: 개행 없이 1MB를 넘거나 완성된 한 줄이 1MB를 넘으면 terminal 오류.
        let first_newline = self.line_buf.iter().position(|&b| b == b'\n');
        let line_len = first_newline.unwrap_or(self.line_buf.len());
        if line_len > MAX_SSE_LINE_BYTES {
            self.done = true;
            self.line_buf.clear();
            self.data_lines.clear();
            events.push(SseEvent::Error(SseError::terminal(
                "스트림 한 줄이 1MB 상한을 넘어 중단했습니다.".to_string(),
            )));
            return events;
        }
        while let Some(pos) = self.line_buf.iter().position(|&b| b == b'\n') {
            let mut line: Vec<u8> = self.line_buf.drain(..=pos).collect();
            line.pop(); // '\n' 제거
            if line.last() == Some(&b'\r') {
                line.pop(); // '\r\n' 대응
            }
            self.handle_line(&String::from_utf8_lossy(&line), &mut events);
            if self.done {
                self.line_buf.clear();
                break;
            }
        }
        events
    }

    /// 문자열 청크 편의 래퍼.
    pub fn feed_str(&mut self, chunk: &str) -> Vec<SseEvent> {
        self.feed(chunk.as_bytes())
    }

    /// 스트림 종료 시 호출: 개행 없이 남은 줄과 미확정 data를 모두 비운다.
    pub fn finish(&mut self) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if self.done {
            return events;
        }
        if !self.line_buf.is_empty() {
            let line = std::mem::take(&mut self.line_buf);
            let text = String::from_utf8_lossy(&line);
            let text = text.strip_suffix('\r').unwrap_or(&text);
            self.handle_line(text, &mut events);
        }
        if !self.done {
            self.dispatch(&mut events);
        }
        events
    }

    fn handle_line(&mut self, line: &str, events: &mut Vec<SseEvent>) {
        if line.is_empty() {
            // 빈 줄 = 이벤트 경계
            self.dispatch(events);
            return;
        }
        if line.starts_with(':') {
            return; // 주석(keep-alive 등)
        }
        if let Some(rest) = line.strip_prefix("data:") {
            // 규격상 콜론 뒤 공백 하나만 제거한다.
            let value = rest.strip_prefix(' ').unwrap_or(rest);
            self.data_lines.push(value.to_string());
            let total: usize = self.data_lines.iter().map(|l| l.len()).sum();
            if total > MAX_SSE_LINE_BYTES {
                self.done = true;
                self.data_lines.clear();
                events.push(SseEvent::Error(SseError::terminal(
                    "스트림 이벤트가 1MB 상한을 넘어 중단했습니다.".to_string(),
                )));
            }
        }
        // event:/id:/retry: 등 그 외 필드는 무시한다.
    }

    fn dispatch(&mut self, events: &mut Vec<SseEvent>) {
        if self.data_lines.is_empty() {
            return;
        }
        let payload = self.data_lines.join("\n");
        self.data_lines.clear();
        let payload = payload.trim();
        if payload.is_empty() {
            return;
        }
        if payload == "[DONE]" {
            self.done = true;
            events.push(SseEvent::Done);
            return;
        }
        match serde_json::from_str::<serde_json::Value>(payload) {
            Ok(value) => {
                if let Some(error) = extract_error(&value) {
                    events.push(SseEvent::Error(error));
                } else if let Some(text) = extract_delta_content(&value) {
                    if !text.is_empty() {
                        events.push(SseEvent::Delta(text));
                    }
                }
                // content 없는 청크(역할 전용 등)는 조용히 건너뛴다.
            }
            Err(e) => {
                events.push(SseEvent::Error(SseError::plain(format!(
                    "SSE JSON 파싱 실패: {e}"
                ))));
            }
        }
    }
}

/// `{"error": {"message": "...", "code": 429}}` 형태에서 메시지와
/// HTTP 상태(code/status/status_code의 숫자, 또는 알려진 문자열 코드)를 뽑는다.
fn extract_error(value: &serde_json::Value) -> Option<SseError> {
    let error = value.get("error")?;
    if error.is_null() {
        return None;
    }
    let message = if let Some(message) = error.get("message").and_then(|m| m.as_str()) {
        message.to_string()
    } else if let Some(message) = error.as_str() {
        message.to_string()
    } else {
        error.to_string()
    };
    let status = ["code", "status", "status_code"]
        .iter()
        .find_map(|key| error.get(key).and_then(parse_status_value))
        .or_else(|| {
            ["code", "status", "status_code"]
                .iter()
                .find_map(|key| value.get(key).and_then(parse_status_value))
        });
    Some(SseError {
        message,
        status,
        terminal: false,
    })
}

/// 숫자(429)·숫자 문자열("429")·알려진 문자열 코드를 HTTP 상태로 바꾼다.
fn parse_status_value(value: &serde_json::Value) -> Option<u16> {
    if let Some(n) = value.as_u64() {
        return u16::try_from(n).ok().filter(|s| (400..=599).contains(s));
    }
    let text = value.as_str()?.trim().to_ascii_lowercase();
    if let Ok(n) = text.parse::<u16>() {
        return (400..=599).contains(&n).then_some(n);
    }
    match text.as_str() {
        "payment_required" | "insufficient_balance" => Some(402),
        "unauthorized" | "invalid_api_key" | "authentication_error" => Some(401),
        "forbidden" | "permission_denied" => Some(403),
        "rate_limit_exceeded" | "rate_limit" | "too_many_requests" | "quota_exceeded" => Some(429),
        _ => None,
    }
}

/// `choices[0].delta.content` 우선, 없으면 `choices[0].text`(구형 completions).
fn extract_delta_content(value: &serde_json::Value) -> Option<String> {
    let choice = value.get("choices")?.get(0)?;
    if let Some(content) = choice
        .get("delta")
        .and_then(|d| d.get("content"))
        .and_then(|c| c.as_str())
    {
        return Some(content.to_string());
    }
    choice
        .get("text")
        .and_then(|t| t.as_str())
        .map(|t| t.to_string())
}

// ---------------------------------------------------------------------------
// 2. 취소 토큰 레지스트리
// ---------------------------------------------------------------------------

/// 취소 토큰. 복제본끼리 같은 플래그를 공유한다.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    /// 취소 요청을 표시한다.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// 취소됐는지 여부.
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// `request_id` → 취소 토큰 레지스트리. 스레드 안전하다.
///
/// 전형적인 흐름: 스트리밍 시작 시 [`CancelRegistry::register`]로 토큰을 받아
/// 작업 스레드에 넘기고, 취소 명령이 오면 [`CancelRegistry::cancel`]을 호출하며,
/// 작업이 끝나면 [`CancelRegistry::unregister`]로 정리한다.
#[derive(Debug, Default)]
pub struct CancelRegistry {
    inner: Mutex<HashMap<String, CancelToken>>,
}

impl CancelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// `request_id`를 등록하고 토큰을 반환한다.
    /// 이미 등록돼 있으면 기존 토큰을 그대로 반환한다
    /// (중복 등록으로 이미 걸린 취소가 사라지지 않게 하기 위함).
    pub fn register(&self, request_id: impl Into<String>) -> CancelToken {
        let mut map = self.lock();
        map.entry(request_id.into()).or_default().clone()
    }

    /// 등록된 요청을 취소한다. 등록돼 있었으면 `true`.
    pub fn cancel(&self, request_id: &str) -> bool {
        match self.lock().get(request_id) {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    /// 등록을 해제한다. 등록돼 있었으면 `true`.
    /// 해제 후 같은 id를 다시 등록하면 취소되지 않은 새 토큰이 된다.
    pub fn unregister(&self, request_id: &str) -> bool {
        self.lock().remove(request_id).is_some()
    }

    /// 등록된 토큰 조회.
    pub fn token(&self, request_id: &str) -> Option<CancelToken> {
        self.lock().get(request_id).cloned()
    }

    /// 해당 요청이 취소됐는지 여부. 미등록이면 `false`.
    pub fn is_cancelled(&self, request_id: &str) -> bool {
        self.token(request_id)
            .map(|t| t.is_cancelled())
            .unwrap_or(false)
    }

    /// 현재 등록 수.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// 전부 해제한다(토큰 자체의 취소 상태는 건드리지 않는다).
    pub fn clear(&self) {
        self.lock().clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, CancelToken>> {
        // 다른 스레드가 패닉해 잠금이 오염돼도 레지스트리는 계속 쓸 수 있게 복구한다.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// ---------------------------------------------------------------------------
// 3. 모의 스트리밍 생성기 + 리더 스트리밍
// ---------------------------------------------------------------------------

/// 스트리밍 종료 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOutcome {
    /// 끝까지 전달 완료.
    Completed {
        /// 전달한 청크(또는 delta 이벤트) 수.
        chunks: usize,
        /// 전달한 총 문자 수(유니코드 스칼라 기준).
        chars: usize,
    },
    /// 취소 토큰으로 중단됨.
    Cancelled { chunks: usize, chars: usize },
    /// 콜백이 `false`를 반환해 중단됨.
    StoppedByCallback { chunks: usize, chars: usize },
    /// `[DONE]` 없이 EOF: 부분수신 오류(완료로 취급 금지, 전환 금지).
    Incomplete { chunks: usize, chars: usize },
}

impl StreamOutcome {
    pub fn chunks(&self) -> usize {
        match *self {
            StreamOutcome::Completed { chunks, .. }
            | StreamOutcome::Cancelled { chunks, .. }
            | StreamOutcome::StoppedByCallback { chunks, .. }
            | StreamOutcome::Incomplete { chunks, .. } => chunks,
        }
    }

    pub fn chars(&self) -> usize {
        match *self {
            StreamOutcome::Completed { chars, .. }
            | StreamOutcome::Cancelled { chars, .. }
            | StreamOutcome::StoppedByCallback { chars, .. }
            | StreamOutcome::Incomplete { chars, .. } => chars,
        }
    }

    pub fn is_completed(&self) -> bool {
        matches!(self, StreamOutcome::Completed { .. })
    }
}

/// 모의 스트리밍: `text`를 `chunk_chars` 문자 단위로 쪼개 콜백에 전달한다.
///
/// - 실제 API를 호출하지 않는다(mock 모드·시험용).
/// - `chunk_chars`가 0이면 1로 취급한다. 문자 경계에서만 자르므로
///   한글·이모지가 깨지지 않는다.
/// - 각 청크 전달 전에 취소 토큰을 확인하고, 취소됐으면 즉시 중단한다.
/// - 콜백이 `false`를 반환하면 그 청크까지 전달한 것으로 보고 중단한다.
pub fn mock_stream<F>(
    text: &str,
    chunk_chars: usize,
    token: Option<&CancelToken>,
    on_chunk: F,
) -> StreamOutcome
where
    F: FnMut(&str) -> bool,
{
    mock_stream_with_delay(text, chunk_chars, Duration::ZERO, token, on_chunk)
}

/// [`mock_stream`]에 청크 사이 지연을 더한 버전(화면 타자 효과 흉내용).
/// 지연은 청크와 청크 사이에만 걸리고, 지연 뒤 취소 여부를 다시 확인한다.
pub fn mock_stream_with_delay<F>(
    text: &str,
    chunk_chars: usize,
    delay: Duration,
    token: Option<&CancelToken>,
    mut on_chunk: F,
) -> StreamOutcome
where
    F: FnMut(&str) -> bool,
{
    let chunk_chars = chunk_chars.max(1);
    let mut chunks = 0usize;
    let mut chars = 0usize;
    let mut rest = text;

    while !rest.is_empty() {
        if token.map(|t| t.is_cancelled()).unwrap_or(false) {
            return StreamOutcome::Cancelled { chunks, chars };
        }
        // chunk_chars번째 문자 경계 위치를 찾는다.
        let end = rest
            .char_indices()
            .nth(chunk_chars)
            .map(|(idx, _)| idx)
            .unwrap_or(rest.len());
        let (piece, tail) = rest.split_at(end);
        let piece_chars = piece.chars().count();
        chunks += 1;
        chars += piece_chars;
        let keep_going = on_chunk(piece);
        rest = tail;
        if !keep_going {
            return StreamOutcome::StoppedByCallback { chunks, chars };
        }
        if !rest.is_empty() && !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    StreamOutcome::Completed { chunks, chars }
}

/// 임의의 바이트 리더(HTTP 응답 본문 등)를 SSE로 읽어 이벤트를 콜백한다.
///
/// - 읽은 바이트는 [`SseParser`]에 그대로 넣으므로 청크 경계는 신경 쓰지 않아도 된다.
/// - 각 read 전과 이벤트 전달 전에 취소 토큰을 확인한다.
///   단, read 자체가 블록되는 동안에는 취소가 반영되지 않으니
///   호출 측에서 읽기 타임아웃을 설정해야 한다(모듈 상단 주의 참조).
/// - 콜백이 `false`를 반환하면 중단한다.
/// - 반환값의 `chunks`/`chars`는 전달한 delta 이벤트 수와 그 총 문자 수다.
///   `Done`/`Error` 이벤트도 콜백에는 전달되지만 카운트에는 포함되지 않는다.
/// - `[DONE]` 없이 EOF에 도달하면 [`StreamOutcome::Incomplete`]로 돌려준다
///   (부분수신 오류라 완료·전환 모두 금지).
/// - 전체 수신이 4MB를 넘으면 terminal 오류 이벤트를 보내고 중단한다.
pub fn stream_sse_reader<R, F>(
    mut reader: R,
    token: Option<&CancelToken>,
    mut on_event: F,
) -> io::Result<StreamOutcome>
where
    R: Read,
    F: FnMut(SseEvent) -> bool,
{
    let mut parser = SseParser::new();
    let mut chunks = 0usize;
    let mut chars = 0usize;
    let mut total_bytes = 0usize;
    let mut buf = [0u8; 4096];

    // 이벤트 묶음을 콜백에 전달. 계속 진행하면 None, 중단 사유가 있으면 Some(결과).
    macro_rules! deliver {
        ($events:expr) => {
            for event in $events {
                if token.map(|t| t.is_cancelled()).unwrap_or(false) {
                    return Ok(StreamOutcome::Cancelled { chunks, chars });
                }
                let is_done = matches!(event, SseEvent::Done);
                if let SseEvent::Delta(text) = &event {
                    chunks += 1;
                    chars += text.chars().count();
                }
                if !on_event(event) {
                    return Ok(StreamOutcome::StoppedByCallback { chunks, chars });
                }
                if is_done {
                    return Ok(StreamOutcome::Completed { chunks, chars });
                }
            }
        };
    }

    loop {
        if token.map(|t| t.is_cancelled()).unwrap_or(false) {
            return Ok(StreamOutcome::Cancelled { chunks, chars });
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break; // EOF
        }
        total_bytes = total_bytes.saturating_add(n);
        if total_bytes > MAX_SSE_TOTAL_BYTES {
            let _ = on_event(SseEvent::Error(SseError::terminal(
                "스트림 전체 수신이 4MB 상한을 넘어 중단했습니다.".to_string(),
            )));
            return Ok(StreamOutcome::StoppedByCallback { chunks, chars });
        }
        // 읽기 직후 취소 재확인(per_read 타임아웃과 함께 취소 반영 지연을 줄인다).
        if token.map(|t| t.is_cancelled()).unwrap_or(false) {
            return Ok(StreamOutcome::Cancelled { chunks, chars });
        }
        deliver!(parser.feed(&buf[..n]));
    }
    deliver!(parser.finish());
    if parser.is_done() {
        Ok(StreamOutcome::Completed { chunks, chars })
    } else {
        Ok(StreamOutcome::Incomplete { chunks, chars })
    }
}

// ---------------------------------------------------------------------------
// 단위 테스트
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn delta_line(content: &str) -> String {
        format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\n",
            serde_json::to_string(content).unwrap()
        )
    }

    #[test]
    fn parser_extracts_delta_content() {
        let mut parser = SseParser::new();
        let events = parser.feed_str(&format!("{}{}", delta_line("안녕"), delta_line("하세요")));
        assert_eq!(
            events,
            vec![
                SseEvent::Delta("안녕".to_string()),
                SseEvent::Delta("하세요".to_string())
            ]
        );
        assert!(!parser.is_done());
    }

    #[test]
    fn parser_handles_partial_chunk_boundaries() {
        // 줄 중간, 심지어 한글 다중바이트 문자 중간에서 끊긴 청크.
        let wire = format!("{}{}", delta_line("스트리밍"), delta_line("경계"));
        let bytes = wire.as_bytes();
        let mut parser = SseParser::new();
        let mut events = Vec::new();
        // 1바이트씩 흘려보내 모든 경계를 시험한다.
        for byte in bytes {
            events.extend(parser.feed(&[*byte]));
        }
        events.extend(parser.finish());
        assert_eq!(
            events,
            vec![
                SseEvent::Delta("스트리밍".to_string()),
                SseEvent::Delta("경계".to_string())
            ]
        );
    }

    #[test]
    fn parser_done_terminates_and_ignores_rest() {
        let mut parser = SseParser::new();
        let events = parser.feed_str(&format!(
            "{}data: [DONE]\n\n{}",
            delta_line("끝"),
            delta_line("무시돼야 함")
        ));
        assert_eq!(
            events,
            vec![SseEvent::Delta("끝".to_string()), SseEvent::Done]
        );
        assert!(parser.is_done());
        assert!(parser.feed_str(&delta_line("또 무시")).is_empty());
        assert!(parser.finish().is_empty());
    }

    #[test]
    fn parser_reports_bad_json_and_continues() {
        let mut parser = SseParser::new();
        let events = parser.feed_str(&format!("data: {{깨진 json\n\n{}", delta_line("복구")));
        assert_eq!(events.len(), 2);
        match &events[0] {
            SseEvent::Error(error) => assert!(error.message.contains("파싱 실패")),
            other => panic!("Error여야 함: {other:?}"),
        }
        assert_eq!(events[1], SseEvent::Delta("복구".to_string()));
    }

    #[test]
    fn parser_reports_error_object() {
        let mut parser = SseParser::new();
        let events =
            parser.feed_str("data: {\"error\":{\"message\":\"한도 초과\",\"code\":429}}\n\n");
        assert_eq!(
            events,
            vec![SseEvent::Error(SseError {
                message: "한도 초과".to_string(),
                status: Some(429),
                terminal: false,
            })]
        );
    }

    #[test]
    fn parser_ignores_role_only_comments_and_crlf() {
        let mut parser = SseParser::new();
        let wire = ": keep-alive\r\n\
                    event: message\r\n\
                    data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":null}}]}\r\n\
                    \r\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\"본문\"}}]}\r\n\
                    \r\n";
        let events = parser.feed_str(wire);
        assert_eq!(events, vec![SseEvent::Delta("본문".to_string())]);
    }

    #[test]
    fn parser_finish_flushes_without_trailing_newline() {
        let mut parser = SseParser::new();
        // 마지막 이벤트에 빈 줄도 개행도 없는 경우.
        let line = delta_line("마지막");
        let trimmed = line.trim_end();
        assert!(parser.feed_str(trimmed).is_empty());
        assert_eq!(parser.finish(), vec![SseEvent::Delta("마지막".to_string())]);
    }

    #[test]
    fn registry_register_cancel_unregister() {
        let registry = CancelRegistry::new();
        let token = registry.register("req-1");
        assert_eq!(registry.len(), 1);
        assert!(!token.is_cancelled());
        assert!(!registry.is_cancelled("req-1"));

        assert!(registry.cancel("req-1"));
        assert!(token.is_cancelled());
        assert!(registry.is_cancelled("req-1"));

        assert!(registry.unregister("req-1"));
        assert!(!registry.unregister("req-1")); // 이미 없음
        assert!(!registry.cancel("req-1")); // 미등록 취소는 false
        assert!(!registry.is_cancelled("없는-id"));
        assert!(registry.is_empty());

        // 재등록하면 취소되지 않은 새 토큰.
        let fresh = registry.register("req-1");
        assert!(!fresh.is_cancelled());
    }

    #[test]
    fn registry_duplicate_register_keeps_existing_token() {
        let registry = CancelRegistry::new();
        let first = registry.register("req-2");
        registry.cancel("req-2");
        let second = registry.register("req-2");
        // 중복 등록이 취소를 초기화하면 안 된다.
        assert!(first.is_cancelled());
        assert!(second.is_cancelled());
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn mock_stream_chunks_reassemble_text() {
        let text = "안녕하세요, 스트리밍 테스트입니다! 🙂";
        let mut pieces: Vec<String> = Vec::new();
        let outcome = mock_stream(text, 4, None, |piece| {
            pieces.push(piece.to_string());
            true
        });
        assert!(outcome.is_completed());
        assert_eq!(pieces.concat(), text);
        assert_eq!(outcome.chars(), text.chars().count());
        assert_eq!(outcome.chunks(), pieces.len());
        // 마지막 청크를 제외하고 모두 4문자.
        assert!(pieces[..pieces.len() - 1]
            .iter()
            .all(|p| p.chars().count() == 4));
    }

    #[test]
    fn mock_stream_stops_on_cancel() {
        // 콜백 안에서 취소하면 다음 청크부터 중단.
        let registry = CancelRegistry::new();
        let token = registry.register("mock-1");
        let token_in_cb = token.clone();
        let mut seen = 0usize;
        let outcome = mock_stream("0123456789", 2, Some(&token), |_| {
            seen += 1;
            if seen == 2 {
                token_in_cb.cancel();
            }
            true
        });
        assert_eq!(
            outcome,
            StreamOutcome::Cancelled {
                chunks: 2,
                chars: 4
            }
        );

        // 처음부터 취소된 토큰이면 한 청크도 안 나간다.
        let outcome = mock_stream("0123456789", 2, Some(&token), |_| panic!("호출되면 안 됨"));
        assert_eq!(
            outcome,
            StreamOutcome::Cancelled {
                chunks: 0,
                chars: 0
            }
        );
    }

    #[test]
    fn mock_stream_stops_when_callback_returns_false() {
        let mut seen = 0usize;
        let outcome = mock_stream("abcdef", 1, None, |_| {
            seen += 1;
            seen < 3
        });
        assert_eq!(
            outcome,
            StreamOutcome::StoppedByCallback {
                chunks: 3,
                chars: 3
            }
        );
    }

    #[test]
    fn reader_streams_sse_until_done() {
        let wire = format!(
            "{}{}data: [DONE]\n\n{}",
            delta_line("첫째"),
            delta_line("둘째"),
            delta_line("도달 불가")
        );
        let mut events = Vec::new();
        let outcome = stream_sse_reader(Cursor::new(wire.into_bytes()), None, |event| {
            events.push(event);
            true
        })
        .unwrap();
        assert_eq!(
            events,
            vec![
                SseEvent::Delta("첫째".to_string()),
                SseEvent::Delta("둘째".to_string()),
                SseEvent::Done
            ]
        );
        assert_eq!(
            outcome,
            StreamOutcome::Completed {
                chunks: 2,
                chars: 4
            }
        );
    }

    #[test]
    fn reader_stops_on_cancel() {
        let wire = format!(
            "{}{}{}",
            delta_line("가"),
            delta_line("나"),
            delta_line("다")
        );
        let token = CancelToken::new();
        let token_in_cb = token.clone();
        let mut deltas = 0usize;
        let outcome = stream_sse_reader(Cursor::new(wire.into_bytes()), Some(&token), |event| {
            if matches!(event, SseEvent::Delta(_)) {
                deltas += 1;
                token_in_cb.cancel();
            }
            true
        })
        .unwrap();
        assert_eq!(deltas, 1);
        assert_eq!(
            outcome,
            StreamOutcome::Cancelled {
                chunks: 1,
                chars: 1
            }
        );
    }
    #[test]
    fn reader_eof_without_done_is_incomplete() {
        let wire = delta_line("부분");
        let outcome = stream_sse_reader(Cursor::new(wire.into_bytes()), None, |_| true).unwrap();
        assert_eq!(
            outcome,
            StreamOutcome::Incomplete {
                chunks: 1,
                chars: 2
            }
        );
        assert!(!outcome.is_completed());
    }

    #[test]
    fn parser_error_status_from_code_and_string() {
        for (payload, status) in [
            (r#"{"error":{"message":"결제","code":402}}"#, Some(402)),
            (r#"{"error":{"message":"키","status":"401"}}"#, Some(401)),
            (
                r#"{"error":{"message":"금지","code":"forbidden"}}"#,
                Some(403),
            ),
            (
                r#"{"error":{"message":"한도","code":"rate_limit_exceeded"}}"#,
                Some(429),
            ),
            (r#"{"error":{"message":"기타","code":"weird"}}"#, None),
        ] {
            let mut parser = SseParser::new();
            let events = parser.feed_str(&format!("data: {payload}\n\n"));
            match &events[0] {
                SseEvent::Error(error) => assert_eq!(error.status, status, "{payload}"),
                other => panic!("Error여야 함: {other:?}"),
            }
        }
    }

    #[test]
    fn parser_line_cap_is_terminal_error() {
        let mut parser = SseParser::new();
        let big = vec![b'a'; MAX_SSE_LINE_BYTES + 1];
        let events = parser.feed(&big);
        match &events[0] {
            SseEvent::Error(error) => assert!(error.terminal),
            other => panic!("terminal Error여야 함: {other:?}"),
        }
    }

    #[test]
    fn reader_total_cap_is_terminal_error() {
        // 주석 줄을 반복해 전체 4MB를 넘긴다(줄 상한에는 안 걸림).
        let wire = ": keep-alive\n".repeat(MAX_SSE_TOTAL_BYTES / 13 + 10);
        let mut terminal = false;
        let outcome = stream_sse_reader(Cursor::new(wire.into_bytes()), None, |event| {
            if let SseEvent::Error(error) = event {
                terminal = error.terminal;
            }
            true
        })
        .unwrap();
        assert!(terminal);
        assert!(matches!(outcome, StreamOutcome::StoppedByCallback { .. }));
    }
}
