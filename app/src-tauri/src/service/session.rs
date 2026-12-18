//! 메모리 전용 대화 세션 저장소와 conversation_id 검증.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::chat::ChatMessage;
use crate::error::{err, internal, invalid, ApiResult};

/// 대화 세션 상한(메모리 전용). 넘으면 가장 오래 안 쓴 세션을 비운다.
pub const MAX_SESSIONS: usize = 32;
/// 세션 유휴 만료(30분). 만료 뒤 같은 conversation_id로 오면 새 세션으로 시작한다.
pub const SESSION_TTL: Duration = Duration::from_secs(30 * 60);
/// 세션에 보관하는 최근 메시지 상한(user/assistant 합산, 오래된 쌍부터 버림).
pub const MAX_SESSION_MESSAGES: usize = 20;
/// 세션 보관 본문 총 문자 상한(메모리 폭주 방지).
pub const MAX_SESSION_CHARS: usize = 100_000;

/// 메모리 내 대화 세션 1개. 본문은 DB에 저장하지 않는다(앱 종료 시 소멸).
pub(super) struct Session {
    /// 첫 턴에 고정된 분야 코드/라벨. 이후 턴은 재분류로 바꾸지 않는다.
    pub(super) specialty: String,
    pub(super) label: String,
    /// 첫 성공 답변 업체 id(고정). 그 업체가 막히면 자동 전환으로
    /// 넘어가고, 성공한 업체로 고정을 갱신한다.
    pub(super) provider: Option<String>,
    pub(super) messages: Vec<ChatMessage>,
    pub(super) last_used: Instant,
    /// 같은 세션 동시 전송 방지(맥락 중복·순서 꼬임 차단).
    pub(super) in_flight: bool,
}

/// 세션 시작 스냅샷(고정 분야·업체·기존 맥락).
pub(super) struct SessionSnapshot {
    pub(super) specialty: String,
    pub(super) label: String,
    pub(super) provider: Option<String>,
    pub(super) messages: Vec<ChatMessage>,
}

/// 메모리 전용 세션 저장소. 스트리밍 완료 콜백과 공유하므로 Arc로 둔다.
pub struct SessionStore {
    pub(super) inner: Mutex<HashMap<String, Session>>,
    max_sessions: usize,
    ttl: Duration,
}

impl SessionStore {
    pub(super) fn new() -> Self {
        Self::with_limits(MAX_SESSIONS, SESSION_TTL)
    }

    pub(super) fn with_limits(max_sessions: usize, ttl: Duration) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            max_sessions,
            ttl,
        }
    }

    fn lock(&self) -> ApiResult<std::sync::MutexGuard<'_, HashMap<String, Session>>> {
        self.inner
            .lock()
            .map_err(|_| internal("대화 세션 잠금이 깨졌습니다."))
    }

    /// 전송 시작: 만료 정리 후 기존 세션이면 고정 분야·업체·맥락을,
    /// 없으면 이번 턴 분류로 새 세션을 만들어 돌려준다. in_flight를 세운다.
    pub(super) fn begin(
        &self,
        id: &str,
        specialty: &str,
        label: &str,
    ) -> ApiResult<SessionSnapshot> {
        let mut map = self.lock()?;
        let now = Instant::now();
        let ttl = self.ttl;
        map.retain(|_, session| session.in_flight || now.duration_since(session.last_used) < ttl);
        if let Some(session) = map.get_mut(id) {
            if session.in_flight {
                return Err(err(
                    "SESSION_BUSY",
                    "이 대화에서 앞 전송이 아직 진행 중입니다. 답변이 끝난 뒤 다시 보내 주세요.",
                ));
            }
            session.in_flight = true;
            session.last_used = now;
            return Ok(SessionSnapshot {
                specialty: session.specialty.clone(),
                label: session.label.clone(),
                provider: session.provider.clone(),
                messages: session.messages.clone(),
            });
        }
        if map.len() >= self.max_sessions {
            // 가장 오래 안 쓴(진행 중 아닌) 세션을 비운다.
            let evict = map
                .iter()
                .filter(|(_, session)| !session.in_flight)
                .min_by_key(|(_, session)| session.last_used)
                .map(|(key, _)| key.clone());
            match evict {
                Some(key) => {
                    map.remove(&key);
                }
                None => {
                    return Err(err(
                        "SESSION_LIMIT",
                        format!("동시에 진행 중인 대화가 상한({}개)에 닿았습니다. 잠시 뒤 다시 보내 주세요.", self.max_sessions),
                    ));
                }
            }
        }
        map.insert(
            id.to_string(),
            Session {
                specialty: specialty.to_string(),
                label: label.to_string(),
                provider: None,
                messages: Vec::new(),
                last_used: now,
                in_flight: true,
            },
        );
        Ok(SessionSnapshot {
            specialty: specialty.to_string(),
            label: label.to_string(),
            provider: None,
            messages: Vec::new(),
        })
    }

    /// 성공 턴 기록: 질문(첨부 제외 원문)+답변을 맥락에 붙이고 상한을
    /// 적용한다. pin_provider면 답변 업체로 고정을 갱신한다(auto 전용).
    pub(super) fn finish(
        &self,
        id: &str,
        user_text: &str,
        provider: &str,
        answer: &str,
        pin_provider: bool,
    ) {
        if let Ok(mut map) = self.lock() {
            if let Some(session) = map.get_mut(id) {
                session.messages.push(ChatMessage::user(user_text));
                session.messages.push(ChatMessage::assistant(answer));
                // 오래된 쌍부터 버려 메시지 수·총 문자 상한을 지킨다.
                while session.messages.len() > MAX_SESSION_MESSAGES
                    || session
                        .messages
                        .iter()
                        .map(|m| m.content.chars().count())
                        .sum::<usize>()
                        > MAX_SESSION_CHARS
                {
                    if session.messages.len() <= 2 {
                        break;
                    }
                    session.messages.drain(0..2);
                }
                if pin_provider {
                    session.provider = Some(provider.to_string());
                }
                session.in_flight = false;
                session.last_used = Instant::now();
            }
        }
    }

    /// 실패·취소·중단: 맥락에 붙이지 않고 진행 표시만 푼다.
    /// 아직 성공 턴이 없는 새 세션은 지워 다음 전송에서 분야를 다시 정한다.
    pub(super) fn abort(&self, id: &str) {
        if let Ok(mut map) = self.lock() {
            let remove = match map.get_mut(id) {
                Some(session) => {
                    session.in_flight = false;
                    session.last_used = Instant::now();
                    session.messages.is_empty() && session.provider.is_none()
                }
                None => false,
            };
            if remove {
                map.remove(id);
            }
        }
    }

    /// 세션 삭제(conversation_clear). id가 있으면 그 세션만, 없으면
    /// 전부 지우고 지운 수를 돌려준다. 진행 중 세션을 지워도 완료
    /// 콜백(finish/abort)은 없는 세션을 건너뛰므로 안전하다.
    pub(super) fn clear(&self, id: Option<&str>) -> ApiResult<usize> {
        let mut map = self.lock()?;
        Ok(match id {
            Some(id) => usize::from(map.remove(id).is_some()),
            None => {
                let n = map.len();
                map.clear();
                n
            }
        })
    }

    #[cfg(test)]
    pub(super) fn session_count(&self) -> usize {
        self.inner.lock().map(|map| map.len()).unwrap_or(0)
    }
}

/// 세션 시작 뒤 조기 반환 시 진행 표시를 자동으로 푸는 가드.
/// 스트리밍 스레드로 소유권이 넘어가면 disarm한다(완료 콜백이 정리).
pub(super) struct SessionGuard {
    pub(super) store: Arc<SessionStore>,
    pub(super) id: Option<String>,
    pub(super) armed: bool,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        if self.armed {
            if let Some(id) = &self.id {
                self.store.abort(id);
            }
        }
    }
}

/// conversation_id 검증. 비어 있으면 단발 전송(None)이다.
/// 화면이 만든 임의 문자열을 받되 길이·문자셋을 제한한다.
pub(super) fn validate_conversation_id(raw: Option<&str>) -> ApiResult<Option<String>> {
    let Some(id) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if id.chars().count() > 128
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(invalid(
            "대화 식별자(conversation_id)는 영문·숫자·하이픈·밑줄 128자 이하만 쓸 수 있습니다.",
        ));
    }
    Ok(Some(id.to_string()))
}
