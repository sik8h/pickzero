//! 분류·라우팅 미리보기·일반/비교 전송·스트리밍 시작 IPC 로직.
//! 일반 전송과 스트리밍은 prepare_chat 준비 단계를 공유한다.

use super::*;

/// 질문 길이 상한(자). 분류·미리보기·전송이 같은 상한을 써서
/// 거대 붙여넣기가 분류기·임베딩을 오래 붙잡지 않게 한다(0.6.5).
pub(super) const MAX_PROMPT_CHARS: usize = 100_000;

fn validate_prompt_len(prompt: &str) -> ApiResult<()> {
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(invalid(format!(
            "질문이 너무 깁니다. {MAX_PROMPT_CHARS}자 이하로 줄여 주세요."
        )));
    }
    Ok(())
}

/// 일반 전송·스트리밍 공용 준비 결과(prepare_chat).
struct PreparedChat {
    conversation_id: Option<String>,
    /// 기록·세션 보관용 원문 질문(첨부 제외).
    prompt: String,
    /// 실제 전송본(질문+첨부 결합).
    send_prompt: String,
    classified: ClassifyResult,
    /// 세션 고정 또는 이번 분류로 확정된 분야 코드/라벨.
    code: String,
    label: String,
    tags: Vec<String>,
    session: Option<SessionSnapshot>,
}

impl AppState {
    /// 분류 1회 실행 + 수정 학습 반영. classify/route_preview/chat이
    /// 같은 결과를 공유해 중복 분류와 표시·전송 분야 어긋남을 막는다.
    fn classify_once(&self, prompt: &str) -> ClassifyResult {
        let mut result = classify::classify(prompt);
        // 수정 학습 3회 이상이면 자동 반영(본문 미저장이라 문맥 없는 뒤집기는 임계값으로 제한).
        if let Ok(adj) = memory::adjusted_code(&self.db, &result.code) {
            if adj.adjusted {
                result.evidence.push(adj.reason.clone());
                result.code = adj.code;
                result.label = adj.label;
            }
        }
        result
    }

    pub fn classify_prompt(&self, prompt: &str) -> ApiResult<ClassifyResult> {
        validate_prompt_len(prompt)?;
        if prompt.trim().is_empty() {
            return Err(invalid("질문이 비어 있습니다."));
        }
        Ok(self.classify_once(prompt))
    }

    /// 분류 결과에서 전송 분야를 정한다(명시 분야가 있으면 그쪽 우선,
    /// 태그는 분류 결과를 그대로 쓴다).
    fn resolve_specialty_from(
        classified: &ClassifyResult,
        specialty: Option<&str>,
    ) -> ApiResult<(String, String, Vec<String>)> {
        match specialty {
            None | Some("auto") | Some("") => Ok((
                classified.code.clone(),
                classified.label.clone(),
                classified.tags.clone(),
            )),
            Some(code) => {
                if !classify::is_valid_code(code) {
                    return Err(invalid(format!("모르는 분야 코드입니다: {code}")));
                }
                Ok((
                    code.to_string(),
                    classify::label_of(code).to_string(),
                    classified.tags.clone(),
                ))
            }
        }
    }

    /// 라우팅 미리보기 + 분류 결과 동봉(0.6.0). 분류는 여기서 1회만
    /// 수행하므로 화면은 classify를 따로 부를 필요가 없다.
    pub fn route_preview_full(
        &self,
        prompt: &str,
        specialty: Option<&str>,
    ) -> ApiResult<RoutePreviewFull> {
        validate_prompt_len(prompt)?;
        if prompt.trim().is_empty() {
            return Err(invalid("질문이 비어 있습니다."));
        }
        let classified = self.classify_once(prompt);
        let (code, label, tags) = Self::resolve_specialty_from(&classified, specialty)?;
        let mock = self.mock_active()?;
        let settings = self.db.settings()?;
        let ranked = chat::rank(self.candidates(mock)?, &code, &tags, settings.privacy_first);
        Ok(RoutePreviewFull {
            preview: RoutePreview {
                specialty: code,
                label,
                tags,
                candidates: ranked
                    .iter()
                    .map(|c| RouteCandidate {
                        provider: c.def.id.to_string(),
                        name: c.def.name.to_string(),
                        model: c.model.clone(),
                        score: c.score,
                        connected: c.connected,
                        excluded_reason: c.excluded.as_ref().map(|e| e.message(c.def.name)),
                    })
                    .collect(),
            },
            classify: classified,
        })
    }

    pub fn route_preview(&self, prompt: &str, specialty: Option<&str>) -> ApiResult<RoutePreview> {
        Ok(self.route_preview_full(prompt, specialty)?.preview)
    }

    /// 고정 업체를 후보 맨 앞으로 옮긴다(auto 세션 전용). 고정 업체가
    /// 제외 상태(쿨다운·비활성·한도 등)면 순서를 바꾸지 않아 기존
    /// 자동 전환 순서를 따른다.
    fn pin_provider_first(ranked: &mut Vec<Candidate>, provider: Option<&str>) {
        let Some(provider) = provider else { return };
        if let Some(index) = ranked
            .iter()
            .position(|c| c.def.id == provider && c.excluded.is_none())
        {
            let pinned = ranked.remove(index);
            ranked.insert(0, pinned);
        }
    }

    /// 백엔드 민감정보 강제 검사. 감지됐는데 sensitive_confirm이 없으면
    /// SENSITIVE_CONFIRM_REQUIRED로 차단한다(프론트 확인 창 뒤 플래그 전달).
    /// 오류 메시지에는 종류 라벨만 넣고 원문은 넣지 않는다.
    fn enforce_sensitive(text: &str, sensitive_confirm: bool) -> ApiResult<()> {
        if sensitive_confirm {
            return Ok(());
        }
        let found = sensitive::detect(text);
        if found.is_empty() {
            return Ok(());
        }
        let labels: Vec<&str> = found.iter().map(|f| f.label).collect();
        Err(err(
            "SENSITIVE_CONFIRM_REQUIRED",
            format!(
                "민감한 정보({})가 감지됐습니다. 보내기 전에 확인이 필요합니다.",
                labels.join(", ")
            ),
        ))
    }

    /// 단발 전송(기존 시그니처 유지). 세션은 chat_send_with_session을 쓴다.
    pub fn chat_send(
        &self,
        prompt: &str,
        specialty: Option<&str>,
        mode: &str,
        confirm: bool,
        attachments: Option<Vec<Attachment>>,
        sensitive_confirm: bool,
    ) -> ApiResult<ChatResult> {
        Ok(self
            .chat_send_with_session(
                prompt,
                specialty,
                mode,
                confirm,
                attachments,
                sensitive_confirm,
                None,
            )?
            .result)
    }

    /// 일반 전송·스트리밍 공용 준비: 식별자·첨부·질문 검증, 전송본
    /// 결합, 민감정보 검사, 분류 1회, 분야 확정, 세션 시작까지 같은
    /// 순서로 수행한다. mode는 일반 전송만 검사한다(스트리밍은 None).
    /// 세션을 시작했으면 호출 쪽이 SessionGuard로 진행 표시를 책임진다.
    #[allow(clippy::too_many_arguments)]
    fn prepare_chat(
        &self,
        prompt: &str,
        specialty: Option<&str>,
        mode: Option<&str>,
        attachments: Option<Vec<Attachment>>,
        sensitive_confirm: bool,
        conversation_id: Option<&str>,
    ) -> ApiResult<PreparedChat> {
        let conversation_id = validate_conversation_id(conversation_id)?;
        let attachments = Self::validate_attachments(&attachments.unwrap_or_default())?;
        let prompt_trimmed = prompt.trim();
        // 첨부만 보낸 경우 기본 질문을 쓴다(첨부 본문은 history에 저장하지 않음).
        let prompt = if prompt_trimmed.is_empty() && !attachments.is_empty() {
            "첨부한 파일을 읽고 핵심을 정리해 주세요.".to_string()
        } else {
            prompt_trimmed.to_string()
        };
        if prompt.is_empty() {
            return Err(invalid("질문이 비어 있습니다."));
        }
        validate_prompt_len(&prompt)?;
        if let Some(mode) = mode {
            if mode != "auto" && mode != "compare" {
                return Err(invalid(format!(
                    "모르는 사용 방식입니다: {mode} (auto 또는 compare)"
                )));
            }
        }
        // 전송본(질문+첨부)과 기록본(질문만)을 분리한다. save_body가 켜져도
        // 첨부 본문은 history에 저장되지 않는다.
        let send_prompt = Self::combine_prompt(&prompt, &attachments);
        Self::enforce_sensitive(&send_prompt, sensitive_confirm)?;
        // 분류는 1회만. 세션이 있으면 분야·라벨은 고정값을 쓰고,
        // 태그(private 등)는 이번 질문 분류를 그대로 쓴다.
        let classified = self.classify_once(&prompt);
        let (resolved_code, resolved_label, tags) =
            Self::resolve_specialty_from(&classified, specialty)?;
        let session = match &conversation_id {
            Some(id) => Some(self.sessions.begin(id, &resolved_code, &resolved_label)?),
            None => None,
        };
        let (code, label) = match &session {
            Some(snapshot) => (snapshot.specialty.clone(), snapshot.label.clone()),
            None => (resolved_code, resolved_label),
        };
        Ok(PreparedChat {
            conversation_id,
            prompt,
            send_prompt,
            classified,
            code,
            label,
            tags,
            session,
        })
    }

    /// 대화 세션 전송(0.6.0). conversation_id가 없으면 기존 단발 전송과 같다.
    /// 있으면 메모리 세션의 분야·업체를 고정하고 최근 메시지 배열을 함께
    /// 보낸다. 세션 본문은 DB에 저장하지 않으며, 성공 턴만 맥락에 붙는다.
    /// compare 모드는 맥락만 공유하고 업체 고정은 바꾸지 않는다.
    #[allow(clippy::too_many_arguments)]
    pub fn chat_send_with_session(
        &self,
        prompt: &str,
        specialty: Option<&str>,
        mode: &str,
        confirm: bool,
        attachments: Option<Vec<Attachment>>,
        sensitive_confirm: bool,
        conversation_id: Option<&str>,
    ) -> ApiResult<ChatSendResult> {
        let prepared = self.prepare_chat(
            prompt,
            specialty,
            Some(mode),
            attachments,
            sensitive_confirm,
            conversation_id,
        )?;
        // 세션 시작 뒤 실패하면 진행 표시를 반드시 푼다(명시 정리 뒤 해제).
        let mut session_guard = SessionGuard {
            store: Arc::clone(&self.sessions),
            id: prepared.conversation_id.clone(),
            armed: prepared.session.is_some(),
        };
        let result = (|| -> ApiResult<ChatResult> {
            let mock = self.mock_active()?;
            let settings = self.db.settings()?;
            let mut ranked = chat::rank(
                self.candidates(mock)?,
                &prepared.code,
                &prepared.tags,
                settings.privacy_first,
            );
            if mode == "auto" {
                if let Some(snapshot) = &prepared.session {
                    Self::pin_provider_first(&mut ranked, snapshot.provider.as_deref());
                }
            }
            // 전송 메시지: 세션 맥락 + 현재 질문(첨부 결합본). 단발이면 1건.
            let mut messages: Vec<ChatMessage> = prepared
                .session
                .as_ref()
                .map(|snapshot| snapshot.messages.clone())
                .unwrap_or_default();
            // 맥락 재전송도 민감정보 검사를 거친다(다른 업체로 넘어갈 수
            // 있어 첫 턴 확인만으로 계속 보내지 않는다).
            if !messages.is_empty() {
                Self::enforce_sensitive(&chat::messages_text(&messages), sensitive_confirm)?;
            }
            messages.push(ChatMessage::user(prepared.send_prompt.clone()));
            // 키 원문은 호출 직전에 시도 업체만 읽는다(chat 코어의 키 해결).
            let keys = Arc::clone(&self.keys);
            let key_resolver = move |provider: &str| keys.get(provider);
            let request_id = self.next_request_id("chat");
            let params = chat::ExecuteParams {
                request_id: &request_id,
                confidence: Some(prepared.classified.confidence),
                prompt: &prepared.send_prompt,
                messages: &messages,
                key_resolver: Some(&key_resolver),
                history_prompt: &prepared.prompt,
                specialty: &prepared.code,
                label: &prepared.label,
                tags: prepared.tags.clone(),
                mode,
                confirm,
                mock,
                save_body: settings.save_body,
            };
            // 모의/실제 선택은 call_candidate 한 지점에서 한다.
            let caller =
                |candidate: &Candidate, messages: &[ChatMessage], api_key: Option<&str>| {
                    chat::call_candidate(candidate, messages, api_key, mock)
                };
            chat::execute(&self.db, ranked, &params, &caller)
        })();
        match (&prepared.conversation_id, &result) {
            (Some(id), Ok(chat_result)) => match chat_result.answers.first() {
                // 성공 턴만 맥락에 붙인다. 질문은 첨부 제외 원문만 보관한다.
                Some(answer) => self.sessions.finish(
                    id,
                    &prepared.prompt,
                    &answer.provider,
                    &answer.text,
                    mode == "auto",
                ),
                None => self.sessions.abort(id),
            },
            (Some(id), Err(_)) => self.sessions.abort(id),
            (None, _) => {}
        }
        session_guard.armed = false;
        Ok(ChatSendResult {
            result: result?,
            conversation_id: prepared.conversation_id,
        })
    }

    /// 전송 전 민감정보 검사. 종류·라벨만 돌려주고 원문은 반환하지 않는다.
    pub fn sensitive_scan(&self, prompt: &str) -> ApiResult<SensitiveScanResult> {
        if prompt.chars().count() > 2_000_000 {
            return Err(invalid(
                "검사할 내용이 너무 깁니다. 2,000,000자 이하로 줄여 주세요.",
            ));
        }
        Ok(SensitiveScanResult {
            found: sensitive::detect(prompt)
                .into_iter()
                .map(|f| SensitiveFound {
                    kind: f.kind.code().to_string(),
                    label: f.label.to_string(),
                })
                .collect(),
        })
    }

    /// 첨부 검증(서버측 재검증): 최대 3개, 파일당 200KB(바이트) 이하.
    /// 이름은 구분자 위조를 막기 위해 줄바꿈·제어문자를 제거하고 길이를 제한한다.
    pub(super) fn validate_attachments(attachments: &[Attachment]) -> ApiResult<Vec<Attachment>> {
        const MAX_COUNT: usize = 3;
        const MAX_BYTES: usize = 200 * 1024;
        if attachments.len() > MAX_COUNT {
            return Err(invalid(format!(
                "첨부 파일은 최대 {MAX_COUNT}개까지 붙일 수 있습니다. (지금 {}개)",
                attachments.len()
            )));
        }
        let mut out = Vec::new();
        for attachment in attachments {
            if attachment.text.len() > MAX_BYTES {
                return Err(invalid(format!(
                    "첨부 파일 '{}'이(가) 200KB를 넘습니다. 더 작은 파일로 나눠 주세요.",
                    attachment.name.chars().take(50).collect::<String>()
                )));
            }
            // 구분자 위조 방지: 제어문자·대괄호 제거, 연속 하이픈은 하나로 줄인다.
            let raw_name: String = attachment
                .name
                .chars()
                .filter(|c| !c.is_control() && *c != '[' && *c != ']')
                .take(100)
                .collect();
            let mut name = String::new();
            let mut prev_hyphen = false;
            for c in raw_name.chars() {
                if c == '-' {
                    if prev_hyphen {
                        continue;
                    }
                    prev_hyphen = true;
                } else {
                    prev_hyphen = false;
                }
                name.push(c);
            }
            let name = if name.trim().is_empty() {
                "이름 없는 파일".to_string()
            } else {
                name.trim().to_string()
            };
            out.push(Attachment {
                name,
                text: attachment.text.clone(),
            });
        }
        Ok(out)
    }

    /// 질문과 첨부 본문을 구분자로 결합한다. 첨부 본문은 기록에 저장하지 않는다
    /// (history_prompt에는 원문 질문만 들어간다).
    pub(super) fn combine_prompt(prompt: &str, attachments: &[Attachment]) -> String {
        let mut combined = prompt.to_string();
        for attachment in attachments {
            // 첨부 본문(파일·로컬 스킬)이 구분자를 위조해 첨부 밖 지시처럼
            // 보이게 하지 못하도록 본문 속 구분자 표기를 무력화한다(0.6.5).
            let body = attachment
                .text
                .replace("--- 첨부 파일 시작:", "- - 첨부 파일 시작:")
                .replace("--- 첨부 파일 끝:", "- - 첨부 파일 끝:");
            combined.push_str(&format!(
                "\n\n--- 첨부 파일 시작: {} ---\n{}\n--- 첨부 파일 끝: {} ---",
                attachment.name, body, attachment.name
            ));
        }
        combined
    }

    /// 스트리밍 시작. 후보 선택·비용가드 확인은 동기로 검증해
    /// COST_GUARD_BLOCKED/NOT_CONNECTED를 즉시 돌려주고(프론트 확인 창 흐름),
    /// 실제 실행은 작업 스레드에서 'chat-stream' 이벤트로 보낸다.
    /// 단발 스트리밍(기존 시그니처 유지).
    pub fn chat_stream_start<F>(
        &self,
        prompt: &str,
        specialty: Option<&str>,
        confirm: bool,
        attachments: Option<Vec<Attachment>>,
        sensitive_confirm: bool,
        emit: F,
    ) -> ApiResult<ChatStreamStartResult>
    where
        F: Fn(StreamEventPayload) -> bool + Send + 'static,
    {
        let result = self.chat_stream_start_with_session(
            prompt,
            specialty,
            confirm,
            attachments,
            sensitive_confirm,
            None,
            emit,
        )?;
        Ok(ChatStreamStartResult {
            request_id: result.request_id,
        })
    }

    /// 대화 세션 스트리밍(0.6.0). conversation_id가 없으면 단발과 같다.
    /// 있으면 분야·업체 고정 + 최근 메시지 배열 전송, 성공 시에만
    /// 세션 맥락에 턴을 붙인다(본문 DB 저장 없음).
    #[allow(clippy::too_many_arguments)]
    pub fn chat_stream_start_with_session<F>(
        &self,
        prompt: &str,
        specialty: Option<&str>,
        confirm: bool,
        attachments: Option<Vec<Attachment>>,
        sensitive_confirm: bool,
        conversation_id: Option<&str>,
        emit: F,
    ) -> ApiResult<StreamStartResult>
    where
        F: Fn(StreamEventPayload) -> bool + Send + 'static,
    {
        // 준비 단계(검증·결합·민감정보·분류·세션)는 일반 전송과 공유한다.
        let PreparedChat {
            conversation_id,
            prompt,
            send_prompt,
            classified,
            code,
            label,
            tags,
            session,
        } = self.prepare_chat(
            prompt,
            specialty,
            None,
            attachments,
            sensitive_confirm,
            conversation_id,
        )?;
        // 이후 조기 반환(한도·리스 실패 등) 시 세션 진행 표시를 푼다.
        let mut session_guard = SessionGuard {
            store: Arc::clone(&self.sessions),
            id: conversation_id.clone(),
            armed: session.is_some(),
        };
        // 맥락 재전송 민감정보 검사(위 chat_send와 동일 규칙).
        if let Some(snapshot) = &session {
            if !snapshot.messages.is_empty() {
                Self::enforce_sensitive(
                    &chat::messages_text(&snapshot.messages),
                    sensitive_confirm,
                )?;
            }
        }
        let mock = self.mock_active()?;
        let settings = self.db.settings()?;
        let mut ranked = chat::rank(self.candidates(mock)?, &code, &tags, settings.privacy_first);
        if let Some(snapshot) = &session {
            Self::pin_provider_first(&mut ranked, snapshot.provider.as_deref());
        }
        let candidate_order: Vec<String> = ranked.iter().map(|c| c.def.id.to_string()).collect();
        let seq = self.stream_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let request_id = format!(
            "stream-{}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_millis(),
            seq
        );
        let eligible: Vec<Candidate> = match chat::eligible_auto(&ranked, confirm) {
            Ok(eligible) => eligible.into_iter().cloned().collect(),
            Err(e) => {
                // 시도 전에 막힌 질문도 하루 질문 수에 남긴다.
                self.record_blocked_question(
                    &request_id,
                    &code,
                    Some(classified.confidence),
                    candidate_order,
                    mock,
                )?;
                return Err(e);
            }
        };
        // 동시 스트림 상한(2). 넘으면 시작하지 않는다.
        // 프로세스 안 카운터를 먼저 잡고, DB 리스로 다른 앱 프로세스의
        // 스트림까지 합산해 상한을 지킨다. 리스를 못 잡으면 카운터를
        // 반납하고 거절한다(DB 오류도 fail-closed로 시작하지 않는다).
        if self.active_streams.fetch_add(1, Ordering::SeqCst) >= MAX_CONCURRENT_STREAMS {
            self.active_streams.fetch_sub(1, Ordering::SeqCst);
            let _ = self.record_blocked_question(
                &request_id,
                &code,
                Some(classified.confidence),
                candidate_order.clone(),
                mock,
            );
            return Err(err(
                "STREAM_LIMIT",
                format!(
                    "지금 동시에 진행 중인 전송이 {MAX_CONCURRENT_STREAMS}개입니다. 하나가 끝난 뒤 다시 보내 주세요."
                ),
            ));
        }
        match self.db.stream_lease_acquire(
            &request_id,
            MAX_CONCURRENT_STREAMS,
            STREAM_LEASE_TTL_SECS,
        ) {
            Ok(true) => {}
            Ok(false) => {
                self.active_streams.fetch_sub(1, Ordering::SeqCst);
                let _ = self.record_blocked_question(
                    &request_id,
                    &code,
                    Some(classified.confidence),
                    candidate_order.clone(),
                    mock,
                );
                return Err(err(
                    "STREAM_LIMIT",
                    format!(
                        "지금 동시에 진행 중인 전송이 {MAX_CONCURRENT_STREAMS}개입니다. 다른 PickZero 창에서 보낸 전송까지 합친 상한입니다. 하나가 끝난 뒤 다시 보내 주세요."
                    ),
                ));
            }
            Err(e) => {
                self.active_streams.fetch_sub(1, Ordering::SeqCst);
                return Err(internal(format!(
                    "동시 전송 기록을 확인하지 못해 전송을 시작하지 않았습니다. ({e})"
                )));
            }
        }
        let token = self.cancels.register(request_id.clone());
        // 전송 메시지: 세션 맥락 + 현재 질문(첨부 결합본).
        let mut messages: Vec<ChatMessage> = session
            .as_ref()
            .map(|snapshot| snapshot.messages.clone())
            .unwrap_or_default();
        messages.push(ChatMessage::user(send_prompt.clone()));
        // 키 원문은 호출 직전에 시도 업체만 읽는다.
        let keys = Arc::clone(&self.keys);
        let key_resolver: Arc<chat::OwnedKeyResolver> =
            Arc::new(move |provider: &str| keys.get(provider));
        // 세션 완료 콜백: 성공 턴만 맥락에 붙이고 업체 고정을 갱신한다.
        let hook_fired = Arc::new(AtomicBool::new(false));
        let on_outcome: Option<Arc<dyn Fn(Option<(&str, &str)>) + Send + Sync>> =
            conversation_id.as_ref().map(|id| {
                let store = Arc::clone(&self.sessions);
                let id = id.clone();
                let user_text = prompt.to_string();
                let hook_fired = Arc::clone(&hook_fired);
                Arc::new(move |outcome: Option<(&str, &str)>| {
                    hook_fired.store(true, Ordering::SeqCst);
                    match outcome {
                        Some((provider, answer)) => {
                            store.finish(&id, &user_text, provider, answer, true)
                        }
                        None => store.abort(&id),
                    }
                }) as Arc<dyn Fn(Option<(&str, &str)>) + Send + Sync>
            });
        let params = chat::StreamParams {
            request_id: request_id.clone(),
            confidence: Some(classified.confidence),
            candidates: candidate_order,
            prompt: send_prompt,
            messages,
            history_prompt: prompt.to_string(),
            specialty: code.clone(),
            label: label.clone(),
            mock,
            save_body: settings.save_body,
            key_resolver: Some(key_resolver),
            on_outcome,
        };
        let db = Arc::clone(&self.db);
        let cancels = Arc::clone(&self.cancels);
        let active_streams = Arc::clone(&self.active_streams);
        let session_store = Arc::clone(&self.sessions);
        let session_id = conversation_id.clone();
        // 스레드가 세션 정리를 맡으므로 시작 가드는 해제한다.
        session_guard.armed = false;
        let emit = Arc::new(std::sync::Mutex::new(emit));
        std::thread::spawn(move || {
            let emit_for_run = Arc::clone(&emit);
            // 패닉이 나도 error 이벤트를 시도하고, 등록 해제·상한 반납은
            // finally처럼 항상 수행한다(fail-closed).
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                chat::execute_stream(&db, eligible, &params, &token, move |payload| {
                    let emit = emit_for_run.lock().unwrap_or_else(|e| e.into_inner());
                    emit(payload)
                });
            }));
            if result.is_err() {
                let payload = StreamEventPayload {
                    request_id: params.request_id.clone(),
                    event_type: "error".to_string(),
                    provider: None,
                    text: None,
                    message: Some(
                        "INTERNAL:전송 작업이 중단됐습니다. 한도가 쓰였을 수 있어 자동 재시도하지 않습니다."
                            .to_string(),
                    ),
                    specialty: Some(params.specialty.clone()),
                    label: Some(params.label.clone()),
                };
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let emit = emit.lock().unwrap_or_else(|e| e.into_inner());
                    emit(payload)
                }));
            }
            // 패닉 등으로 완료 콜백이 안 불렸으면 세션 진행 표시를 푼다.
            if !hook_fired.load(Ordering::SeqCst) {
                if let Some(id) = &session_id {
                    session_store.abort(id);
                }
            }
            cancels.unregister(&params.request_id);
            // DB 리스 반납 실패는 만료 회수에 맡긴다(상한이 영구히 잠기지 않음).
            let _ = db.stream_lease_release(&params.request_id);
            active_streams.fetch_sub(1, Ordering::SeqCst);
        });
        Ok(StreamStartResult {
            request_id,
            conversation_id,
            specialty: code,
            label,
            classify: classified,
        })
    }

    /// 스트리밍 취소. 모르는 request_id면 cancelled:false(오류 아님).
    pub fn chat_cancel(&self, request_id: &str) -> ApiResult<ChatCancelResult> {
        Ok(ChatCancelResult {
            cancelled: self.cancels.cancel(request_id),
        })
    }
}
