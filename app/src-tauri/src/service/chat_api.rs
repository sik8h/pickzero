//! 분류·라우팅 미리보기·일반/비교 전송·스트리밍 시작 IPC 로직.
//! 일반 전송과 스트리밍은 prepare_chat 준비 단계를 공유한다.

use super::*;

/// 질문 길이 상한(자). 분류·미리보기·전송이 같은 상한을 써서
/// 거대 붙여넣기가 분류기·임베딩을 오래 붙잡지 않게 한다(0.6.5).
pub(super) const MAX_PROMPT_CHARS: usize = 100_000;

/// 분류 입력 표본 상한(자, BA2·EQ2 결함7). 긴 질문을 전량
/// 토큰화하지 않게 앞부분+뒷부분 표본만 분류한다. 미리보기와
/// 실제 전송(prepare_chat)이 같은 4,000자 표본을 써서, 긴
/// 질문에서도 미리보기 판정과 전송 판정이 어긋나지 않는다.
/// 전송 본문 자체는 표본이 아니라 전문이 나간다.
pub(super) const PREVIEW_CLASSIFY_CHARS: usize = 4_000;

/// 첨부 파일명 원본 상한(자, EQ2 결함3). 표시명은 100자로
/// 줄이지만, 거대 이름을 정제·복제하기 전에 여기서 먼저 막는다.
pub(super) const MAX_ATTACHMENT_NAME_CHARS: usize = 1_024;

/// 문자 수가 상한을 넘는지 바이트 길이 선검사로 판정한다
/// (EQ2 결함3): 바이트 길이가 상한 이하면 문자 수도 상한
/// 이하라 전량 세지 않고, 넘으면 상한+1자까지만 센다.
pub(super) fn chars_exceed(text: &str, cap: usize) -> bool {
    text.len() > cap && text.chars().take(cap + 1).count() > cap
}

/// 상한까지만 센 문자 수(총량 합산이 거대 입력 전량을 세지
/// 않게 한다, EQ2 결함3).
fn chars_capped(text: &str, cap: usize) -> usize {
    if text.len() <= cap {
        text.chars().count()
    } else {
        text.chars().take(cap + 1).count()
    }
}

/// 앞 3/4 + 뒤 1/4 표본. 요청 의도는 보통 글 앞(지시)이나
/// 뒤(마지막 질문)에 있어 한쪽만 자르지 않는다(임베딩 윈도우와
/// 같은 취지). 상한 이하면 원문 그대로다.
pub(super) fn preview_classify_sample(prompt: &str) -> std::borrow::Cow<'_, str> {
    // 전체 문자 수를 세지 않는다(EQ2 결함3): 바이트 선검사 뒤
    // 앞 3,000자·뒤 1,000자 경계만 찾는다.
    if !chars_exceed(prompt, PREVIEW_CLASSIFY_CHARS) {
        return std::borrow::Cow::Borrowed(prompt);
    }
    let head_chars = PREVIEW_CLASSIFY_CHARS * 3 / 4;
    let tail_chars = PREVIEW_CLASSIFY_CHARS - head_chars;
    let head_end = prompt
        .char_indices()
        .nth(head_chars)
        .map(|(index, _)| index)
        .unwrap_or(prompt.len());
    let tail_start = prompt
        .char_indices()
        .rev()
        .nth(tail_chars - 1)
        .map(|(index, _)| index)
        .unwrap_or(0);
    std::borrow::Cow::Owned(format!(
        "{}\n…\n{}",
        &prompt[..head_end],
        &prompt[tail_start..]
    ))
}

/// 대시로 읽히는 문자 집합(DO2): 하이픈·피겨 대시(U+2012)·수평선
/// (U+2015)·마이너스(U+2212)·박스 드로잉 수평선(U+2500 등)까지
/// 포함한다. 프론트 attach.ts DASH_VARIANT_CHARS와 같은 집합이며,
/// 파일명 정제와 본문 구분자 무력화가 함께 쓴다.
fn is_dash_variant(c: char) -> bool {
    matches!(
        c,
        // Pd(대시 구두점) 전수: 058A·05BE·1400·1806·2010~2015·
            // 2E17·2E1A·2E3A·2E3B·2E40·301C·3030·30A0·FE31·FE32·
            // FE58·FE63·FF0D. 아래 박스·물결류는 대시로 읽히는 추가분.
            '-' | '\u{058A}'
            | '\u{05BE}'
            | '\u{1400}'
            | '\u{1806}'
            | '\u{2010}'..='\u{2015}'
            | '\u{2043}'
            | '\u{2053}'
            | '\u{2212}'
            | '\u{2E1A}'
            | '\u{2E40}'
            | '\u{30A0}'
            | '\u{2500}'
            | '\u{2501}'
            | '\u{2504}'
            | '\u{2505}'
            | '\u{2508}'
            | '\u{2509}'
            | '\u{254C}'
            | '\u{254D}'
            | '\u{2574}'
            | '\u{2576}'
            | '\u{2578}'
            | '\u{257A}'
            | '\u{257C}'
            | '\u{257E}'
            | '\u{2796}'
            | '\u{2E17}'
            | '\u{2E3A}'..='\u{2E3B}'
            | '\u{301C}'
            | '\u{3030}'
            | '\u{FE31}'..='\u{FE32}'
            | '\u{FE58}'
            | '\u{FE63}'
            | '\u{FF0D}'
            // EV2 결함8: 이중 밑줄·윗줄·마크론·전각 밑줄도 대시로 읽힌다.
            | '\u{2017}'
            | '\u{203E}'
            | '\u{00AF}'
            | '\u{FF3F}'
    )
}

/// 콜론 변형 표(EP2 결함17): 전각은 정규화에서 접히고, 나머지
/// 콜론처럼 읽히는 문자를 ':'로 통일한다. 프론트 attach.ts와 같은 표.
fn is_colon_variant(c: char) -> bool {
    matches!(
        c,
        '\u{02D0}'
            | '\u{2982}'
            | '\u{A789}'
            | '\u{2236}'
            | '\u{FE13}'
            | '\u{FE55}'
            | '\u{02F8}'
            | '\u{205A}'
            | '\u{16EC}'
    )
}

fn validate_prompt_len(prompt: &str) -> ApiResult<()> {
    if chars_exceed(prompt, MAX_PROMPT_CHARS) {
        return Err(invalid(format!(
            "질문이 너무 깁니다. {MAX_PROMPT_CHARS}자 이하로 줄여 주세요."
        )));
    }
    Ok(())
}

/// 입력 총량 합산 상한 검사(질문+첨부 결합본+세션 맥락 전체 전송분).
/// 개별 상한만으로는 한 호출에 약 80만 자까지 나갈 수 있어 합산으로
/// 묶는다(chat::MAX_TOTAL_INPUT_CHARS, 실행 코어에도 백스톱 있음).
fn validate_total_input(messages: &[ChatMessage]) -> ApiResult<()> {
    // 상한을 넘는 순간 멈춘다(EQ2 결함3): 거대 메시지 전량을
    // 세지 않고 남은 허용분까지만 센다.
    let mut total: usize = 0;
    for message in messages {
        let remaining = chat::MAX_TOTAL_INPUT_CHARS.saturating_sub(total);
        total += chars_capped(&message.content, remaining);
        if total > chat::MAX_TOTAL_INPUT_CHARS {
            break;
        }
    }
    if total > chat::MAX_TOTAL_INPUT_CHARS {
        return Err(invalid(format!(
            "입력 총량(질문+첨부+이전 대화)이 상한 {}자를 넘습니다. (지금 {total}자) 첨부를 줄이거나 새 대화를 시작해 주세요.",
            chat::MAX_TOTAL_INPUT_CHARS
        )));
    }
    Ok(())
}

/// 세션 맥락에 넣을 답변(EC2). 상한 구제분은 finish_reason
/// 표식만으로 가릴 수 없다: 원래 사유가 부분 답변 계열이면 그
/// 사유가 유지돼 일반 절단 답변과 같아 보이기 때문이다. 같은
/// 업체 시도의 ANSWER_TOO_LARGE 오류 코드로 구제분을 가려
/// 사유와 무관하게 제외한다. 일반 절단(length 등) 답변의
/// 이어묻기 맥락 진입은 기존 결정대로 유지한다.
pub(super) fn session_answer(result: &ChatResult) -> Option<&Answer> {
    result.answers.iter().find(|answer| {
        answer.finish_reason.as_deref() != Some("answer_too_large")
            && !result.attempts.iter().any(|attempt| {
                attempt.provider == answer.provider
                    && attempt.error_code.as_deref() == Some("ANSWER_TOO_LARGE")
            })
    })
}

/// 일반 전송·스트리밍 공용 준비 결과(prepare_chat).
struct PreparedChat {
    conversation_id: Option<String>,
    /// 기록·세션 보관용 원문 질문(첨부 제외).
    prompt: String,
    /// 실제 전송본(질문+첨부 결합).
    send_prompt: String,
    classified: ClassifyView,
    /// 라우팅 기록용 확신도. 교정 학습으로 분야가 뒤집혔으면 원래
    /// 분야 값이라 뒤집힌 분야에 귀속하지 않고 None이다(CR2 결함4).
    confidence: Option<f64>,
    /// 세션 고정 또는 이번 분류로 확정된 분야 코드/라벨.
    code: String,
    label: String,
    tags: Vec<String>,
    session: Option<SessionSnapshot>,
}

impl AppState {
    /// 분류 1회 실행 + 수정 학습 반영. classify/route_preview/chat이
    /// 같은 결과를 공유해 중복 분류와 표시·전송 분야 어긋남을 막는다.
    /// 반환 둘째 값은 교정 학습으로 분야가 뒤집혔는지다. 뒤집힌 경우
    /// confidence는 원래 분야에 대한 값이라, 화면·기록에서 뒤집힌
    /// 분야의 확신도로 표시·귀속하면 안 된다(CR2 결함4). 선호
    /// 가중치는 판정을 뒤집지 않는다(memory::apply_adjustment 참고).
    fn classify_once(&self, prompt: &str) -> (ClassifyView, bool) {
        let mut result = classify::classify(prompt);
        let mut adjusted = false;
        let mut learned_from_code = None;
        let mut learned_from_label = None;
        // 수정 학습 3회 이상이면 자동 반영(본문 미저장이라 문맥 없는 뒤집기는 임계값으로 제한).
        if let Ok(adj) = memory::adjusted_code(&self.db, &result.code) {
            if adj.adjusted {
                adjusted = true;
                // DZ2: 뒤집힘·원래 분야는 evidence 문구가 아니라
                // 구조화 필드로 확정해 화면에 보낸다.
                learned_from_label = Some(classify::label_of(&adj.original_code).to_string());
                learned_from_code = Some(adj.original_code.clone());
                result.evidence.push(adj.reason.clone());
                result.code = adj.code;
                result.label = adj.label;
            }
        }
        (
            ClassifyView {
                result,
                learned_flip: adjusted,
                learned_from_code,
                learned_from_label,
            },
            adjusted,
        )
    }

    pub fn classify_prompt(&self, prompt: &str) -> ApiResult<ClassifyView> {
        // 전송 경로(prepare_chat)와 같은 trim 기준 상한으로 통일한다.
        validate_prompt_len(prompt.trim())?;
        if prompt.trim().is_empty() {
            return Err(invalid("질문이 비어 있습니다."));
        }
        // classify IPC는 미리보기·교정 기록용이라 표본 상한을 적용한다.
        Ok(self
            .classify_once(&preview_classify_sample(prompt.trim()))
            .0)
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
                    return Err(invalid(
                        "모르는 분야 코드입니다. 분야 목록에서 골라 주세요.",
                    ));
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
        // 저비용 검사 선행(EQ2 결함3): 분야 코드·길이를 분류보다
        // 먼저 본다.
        if let Some(code) = specialty {
            if !code.is_empty() && code != "auto" && !classify::is_valid_code(code) {
                return Err(invalid(
                    "모르는 분야 코드입니다. 분야 목록에서 골라 주세요.",
                ));
            }
        }
        validate_prompt_len(prompt.trim())?;
        if prompt.trim().is_empty() {
            return Err(invalid("질문이 비어 있습니다."));
        }
        // 미리보기는 표본만 분류한다(긴 입력 전량 토큰화 방지, BA2).
        let (classified, _learned_flip) =
            self.classify_once(&preview_classify_sample(prompt.trim()));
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
                        excluded_kind: c.excluded.as_ref().map(|e| e.kind().to_string()),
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

    /// 백엔드 민감정보 강제 검사. 확인 범위는 현재문(질문·첨부·스킬)과
    /// 이전 대화 맥락으로 분리한다(CK2 결함1): 한쪽 확인 플래그가
    /// 표시되지 않은 다른 쪽 범위까지 면제하지 않는다. 감지됐는데 해당
    /// 범위 확인이 없으면 SENSITIVE_CONFIRM_REQUIRED로 차단한다
    /// (프론트 확인 창 뒤 범위별 플래그 전달, fail-closed).
    /// 오류 메시지에는 출처 범위·종류 라벨·개수만 넣고 원문은 넣지 않는다.
    fn enforce_sensitive(text: &str, confirmed: bool, context: bool) -> ApiResult<()> {
        if confirmed {
            return Ok(());
        }
        let found = sensitive::detect(text);
        if found.is_empty() {
            return Ok(());
        }
        let kinds: Vec<String> = found
            .iter()
            .map(|f| format!("{} {}건", f.label, f.count))
            .collect();
        // 범위는 구조화 표식으로 전달한다(CY2 결함3). 표시 문구의
        // 부분일치로 판정하면 문구 변경 때 범위가 뒤집힐 수 있다.
        let scope = if context {
            "이전 대화"
        } else {
            "현재 질문·첨부·스킬"
        };
        Err(crate::error::sensitive_confirm_required(
            context,
            format!(
                "민감한 정보가 {scope}에서 감지됐습니다: {}. 보내기 전에 확인이 필요합니다.",
                kinds.join(", ")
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
                false,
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
        // 저비용 검사 선행(EQ2 결함3): mode·분야 코드·대화 id·
        // 질문 길이·첨부 개수/이름/바이트를 복제·결합·분류보다
        // 먼저 본다. 거대 입력이 clone·neutralize·분류를 거친
        // 뒤에야 거부되지 않게 한다.
        if let Some(mode) = mode {
            if mode != "auto" && mode != "compare" {
                return Err(invalid(
                    "모르는 사용 방식입니다. auto 또는 compare 중 하나를 골라 주세요.",
                ));
            }
        }
        if let Some(code) = specialty {
            if !code.is_empty() && code != "auto" && !classify::is_valid_code(code) {
                return Err(invalid(
                    "모르는 분야 코드입니다. 분야 목록에서 골라 주세요.",
                ));
            }
        }
        let conversation_id = validate_conversation_id(conversation_id)?;
        let raw_attachments = attachments.unwrap_or_default();
        Self::validate_attachments_precheck(&raw_attachments)?;
        let prompt_trimmed = prompt.trim();
        validate_prompt_len(prompt_trimmed)?;
        // 총량 하한 선검사: 질문+첨부 본문 문자 수만으로 이미
        // 상한을 넘으면 결합본을 만들지 않고 거부한다. 결합 뒤
        // 구분자 포함 총량은 아래에서 다시 본다.
        {
            let mut lower: usize = chars_capped(prompt_trimmed, chat::MAX_TOTAL_INPUT_CHARS);
            for attachment in &raw_attachments {
                if lower > chat::MAX_TOTAL_INPUT_CHARS {
                    break;
                }
                let remaining = chat::MAX_TOTAL_INPUT_CHARS.saturating_sub(lower);
                lower += chars_capped(&attachment.text, remaining);
            }
            if lower > chat::MAX_TOTAL_INPUT_CHARS {
                return Err(invalid(format!(
                    "입력 총량(질문+첨부+이전 대화)이 상한 {}자를 넘습니다. 첨부를 줄이거나 새 대화를 시작해 주세요.",
                    chat::MAX_TOTAL_INPUT_CHARS
                )));
            }
        }
        let attachments = Self::validate_attachments(&raw_attachments)?;
        // 첨부만 보낸 경우 기본 질문을 쓴다(첨부 본문은 history에 저장하지 않음).
        let prompt = if prompt_trimmed.is_empty() && !attachments.is_empty() {
            "첨부한 파일을 읽고 핵심을 정리해 주세요.".to_string()
        } else {
            prompt_trimmed.to_string()
        };
        if prompt.is_empty() {
            return Err(invalid("질문이 비어 있습니다."));
        }
        // 전송본(질문+첨부)과 기록본(질문만)을 분리한다. save_body가 켜져도
        // 첨부 본문은 history에 저장되지 않는다.
        let send_prompt = Self::combine_prompt(&prompt, &attachments);
        if chars_exceed(&send_prompt, chat::MAX_TOTAL_INPUT_CHARS) {
            return Err(invalid(format!(
                "입력 총량(질문+첨부+이전 대화)이 상한 {}자를 넘습니다. 첨부를 줄이거나 새 대화를 시작해 주세요.",
                chat::MAX_TOTAL_INPUT_CHARS
            )));
        }
        Self::enforce_sensitive(&send_prompt, sensitive_confirm, false)?;
        // 분류는 1회만. 명시 분야가 없으면 세션 고정값을 쓰고,
        // 태그(private 등)는 이번 질문 분류를 그대로 쓴다.
        // 전송 분류도 미리보기와 같은 4,000자 표본(EQ2 결함7).
        let (classified, learned_flip) = self.classify_once(&preview_classify_sample(&prompt));
        let (resolved_code, resolved_label, tags) =
            Self::resolve_specialty_from(&classified, specialty)?;
        // 명시 분야(수동 코드 또는 "auto" 재선택)면 이어묻기 중에도
        // 이번 턴 분야를 바꾸고 성공 시 고정을 갱신한다. specialty를
        // 아예 안 보내면(None·빈 값) 기존 고정을 유지한다(CR2 결함3).
        let explicit_specialty = matches!(specialty, Some(code) if !code.is_empty());
        let session = match &conversation_id {
            Some(id) => Some(self.sessions.begin(
                id,
                &resolved_code,
                &resolved_label,
                explicit_specialty,
            )?),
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
            confidence: if learned_flip {
                None
            } else {
                Some(classified.confidence)
            },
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
        sensitive_context_confirm: bool,
        conversation_id: Option<&str>,
    ) -> ApiResult<ChatSendResult> {
        self.chat_send_cancellable(
            prompt,
            specialty,
            mode,
            confirm,
            attachments,
            sensitive_confirm,
            sensitive_context_confirm,
            conversation_id,
            None,
            None,
        )
    }

    /// 취소 가능한 전송(T2). client_request_id를 주면 그 id로 취소
    /// 토큰을 등록해 chat_cancel로 아직 시작하지 않은 후보를 막을
    /// 수 있다. 이미 보낸 업체 호출은 중단할 수 없다.
    /// confirmed_providers(비교 전용): 확인 창에서 고지한 업체 id
    /// 목록. 목록 밖 업체는 확인 뒤 대상이 늘어도 호출하지 않는다
    /// (CR2 결함6). 목록 미제출(None)이면 조건부·비조건부 모두
    /// 차단한다(DG2 결함1·EJ2 결함4). auto에서는 무시한다.
    #[allow(clippy::too_many_arguments)]
    pub fn chat_send_cancellable(
        &self,
        prompt: &str,
        specialty: Option<&str>,
        mode: &str,
        confirm: bool,
        attachments: Option<Vec<Attachment>>,
        sensitive_confirm: bool,
        sensitive_context_confirm: bool,
        conversation_id: Option<&str>,
        client_request_id: Option<&str>,
        confirmed_providers: Option<Vec<String>>,
    ) -> ApiResult<ChatSendResult> {
        // 저비용 형식 검사 선행(EQ2 결함3): 확인 대상 목록과
        // 전송 식별자는 준비·리스보다 먼저 본다.
        if let Some(ids) = &confirmed_providers {
            if ids.len() > 32
                || ids.iter().any(|id| {
                    id.is_empty()
                        || id.len() > 64
                        || !id
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                })
            {
                return Err(invalid(
                    "확인 대상 업체 목록 형식이 올바르지 않습니다. 다시 보내 주세요.",
                ));
            }
        }
        if let Some(id) = client_request_id {
            if id.is_empty()
                || id.len() > 128
                || !id.starts_with("send-")
                || !id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Err(invalid(
                    "전송 식별자 형식이 올바르지 않습니다. 다시 보내 주세요.",
                ));
            }
        }
        // 준비 구간(검증·분류·세션)부터 작업 게이트로 계수한다
        // (EN2 N1): 리스 획득 전 구간이 닫기 확인에 보이지 않으면
        // 준비 중 종료 판정이 나도 전송이 그대로 실호출로 간다.
        let gate = self.begin_send_op()?;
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
            generation: prepared
                .session
                .as_ref()
                .map(|snapshot| snapshot.generation)
                .unwrap_or(0),
            armed: prepared.session.is_some(),
        };
        let mut gate = Some(gate);
        let result = (|| -> ApiResult<ChatResult> {
            // 동시 제한+취소 토큰(T2): 비교는 슬롯 전부, 일반은
            // 1슬롯. 확인 필요·민감정보 재전송은 이 구간을 빠져나간
            // 뒤 다시 잡으므로 확인 창 동안 슬롯을 붙잡지 않는다.
            let request_id = match client_request_id {
                Some(id)
                    if !id.is_empty()
                        && id.len() <= 128
                        && id.starts_with("send-")
                        && id
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') =>
                {
                    id.to_string()
                }
                Some(_) => {
                    return Err(invalid(
                        "전송 식별자 형식이 올바르지 않습니다. 다시 보내 주세요.",
                    ))
                }
                None => self.next_request_id("chat"),
            };
            // 중복 request_id 원자 등록(BE2): 리스 획득 전에 자리를
            // 잡아, 같은 id 동시 진입이 둘 다 실호출로 들어가지 못하게
            // 한다. 해제는 세대(토큰) 일치 시에만 한다(가드 Drop).
            let Some(token) = self.cancels.register_if_absent(request_id.clone()) else {
                return Err(err(
                    "STREAM_LIMIT",
                    "같은 전송이 이미 진행 중입니다. 끝난 뒤 다시 보내 주세요.",
                ));
            };
            let slots = if mode == "compare" {
                MAX_CONCURRENT_STREAMS
            } else {
                1
            };
            let _lease_guard = match self.acquire_slot_lease_gated(
                gate.take(),
                self.next_request_id("sendlease"),
                slots,
                Some((request_id.clone(), token.clone())),
                "지금 다른 전송이 진행 중이라 시작할 수 없습니다. 진행 중인 전송이 끝난 뒤 다시 보내 주세요.",
            ) {
                Ok(guard) => guard,
                Err(e) => {
                    self.cancels.unregister_if_matches(&request_id, &token);
                    return Err(e);
                }
            };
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
            // 있어 첫 턴 확인만으로 계속 보내지 않는다). 현재문 확인
            // 플래그로는 맥락을 면제하지 않고 맥락 전용 확인만 받는다.
            if !messages.is_empty() {
                Self::enforce_sensitive(
                    &chat::messages_text(&messages),
                    sensitive_context_confirm,
                    true,
                )?;
            }
            messages.push(ChatMessage::user(prepared.send_prompt.clone()));
            validate_total_input(&messages)?;
            // 키 원문은 호출 직전에 시도 업체만 읽는다(chat 코어의 키 해결).
            let keys = Arc::clone(&self.keys);
            let key_resolver = move |provider: &str| keys.get(provider);
            // 확인 대상 목록 형식은 진입 시점에 이미 검증했다(EQ2 결함3).
            let params = chat::ExecuteParams {
                request_id: &request_id,
                confidence: prepared.confidence,
                confirmed_providers: confirmed_providers.as_deref(),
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
                cancel_token: Some(&token),
            };
            // 모의/실제 선택은 call_candidate 한 지점에서 한다.
            let caller =
                |candidate: &Candidate, messages: &[ChatMessage], api_key: Option<&str>| {
                    chat::call_candidate(candidate, messages, api_key, mock)
                };
            chat::execute(&self.db, ranked, &params, &caller)
        })();
        let session_generation = prepared
            .session
            .as_ref()
            .map(|snapshot| snapshot.generation)
            .unwrap_or(0);
        match (&prepared.conversation_id, &result) {
            // 상한 구제 부분 답변은 원래 종료 사유가 무엇이든
            // (length·content_filter 등 표식 유지 포함) 세션 맥락·
            // 업체 고정에 넣지 않는다(DA2 결함3, EC2 사유 무관
            // 차단). 비교에서 다른 성공 답변이 있으면 그쪽을 쓴다.
            (Some(id), Ok(chat_result)) => match session_answer(chat_result) {
                // 성공 턴만 맥락에 붙인다. 질문은 첨부 제외 원문만 보관한다.
                // 세대 일치 시에만 반영돼 옛 콜백이 새 세션을 못 건드린다.
                Some(answer) => self.sessions.finish(
                    id,
                    session_generation,
                    &prepared.prompt,
                    &answer.provider,
                    &answer.text,
                    mode == "auto",
                    prepared
                        .session
                        .as_ref()
                        .filter(|snapshot| snapshot.specialty_override)
                        .map(|_| (prepared.code.as_str(), prepared.label.as_str())),
                ),
                None => self.sessions.abort(id, session_generation),
            },
            (Some(id), Err(_)) => self.sessions.abort(id, session_generation),
            (None, _) => {}
        }
        // 리스로 인계되지 않은 게이트(조기 오류)는 여기서 반납한다.
        drop(gate);
        session_guard.armed = false;
        Ok(ChatSendResult {
            result: result?,
            conversation_id: prepared.conversation_id,
        })
    }

    /// 전송 전 민감정보 검사. 종류·라벨만 돌려주고 원문은 반환하지 않는다.
    /// 상한 262,144자(CO2 축소, 종전 2,000,000자): 화면이 출처별로
    /// 따로 검사하는 실제 최대 출처는 첨부 본문 1개(200KB 이하라
    /// 최대 204,800자)이고 질문은 100,000자, 스킬 본문은 64KB
    /// 이하라, 정상 경로는 전부 상한 안에 든다.
    pub fn sensitive_scan(&self, prompt: &str) -> ApiResult<SensitiveScanResult> {
        if chars_exceed(prompt, 262_144) {
            return Err(invalid(
                "검사할 내용이 너무 깁니다. 262,144자 이하로 줄여 주세요.",
            ));
        }
        Ok(SensitiveScanResult {
            found: sensitive::detect(prompt)
                .into_iter()
                .map(|f| SensitiveFound {
                    kind: f.kind.code().to_string(),
                    label: f.label.to_string(),
                    count: f.count,
                })
                .collect(),
        })
    }

    /// 첨부 검증(서버측 재검증): 최대 3개, 파일당 200KB(바이트) 이하,
    /// 빈 본문 거부, 확장자 허용목록(프론트 attach.ts ATTACH_EXTS 30종과
    /// 동일·정제된 이름 기준 판정), 제어문자 비율. 이름은 구분자 위조를
    /// 막기 위해 제어문자·서식 문자를 제거하고 대시 변형 뭉치를 하나로
    /// 줄이며 길이를 제한한다(DO2).
    /// 첨부 선검사(EQ2 결함3): 개수·이름 길이·본문 바이트만
    /// 복제 전에 본다. 상세 검증(확장자·인코딩·정제)은
    /// validate_attachments가 이어서 한다.
    pub(super) fn validate_attachments_precheck(attachments: &[Attachment]) -> ApiResult<()> {
        const MAX_COUNT: usize = 3;
        const MAX_BYTES: usize = 200 * 1024;
        if attachments.len() > MAX_COUNT {
            return Err(invalid(format!(
                "첨부 파일은 최대 {MAX_COUNT}개까지 붙일 수 있습니다. (지금 {}개)",
                attachments.len()
            )));
        }
        for attachment in attachments {
            // 바이트가 4,096을 넘으면 문자 수도 1,024를 반드시
            // 넘으므로 세지 않고 거부한다(chars_exceed가 처리).
            if chars_exceed(&attachment.name, MAX_ATTACHMENT_NAME_CHARS) {
                return Err(invalid(format!(
                    "첨부 파일 이름이 너무 깁니다. {MAX_ATTACHMENT_NAME_CHARS}자 이하로 줄여 주세요."
                )));
            }
            // 이중 BOM까지 모두 제거한다(EV2 결함7, 프론트·모의와 동일).
            let text_body: &str = attachment.text.trim_start_matches('\u{FEFF}');
            if text_body.len() > MAX_BYTES {
                return Err(invalid(
                    "첨부 파일이 200KB를 넘습니다. 더 작은 파일로 나눠 주세요.",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn validate_attachments(attachments: &[Attachment]) -> ApiResult<Vec<Attachment>> {
        Self::validate_attachments_precheck(attachments)?;
        const MAX_BYTES: usize = 200 * 1024;
        // 프론트 attach.ts ATTACH_EXTS와 반드시 같은 30종을 유지한다.
        const ALLOWED_EXTS: [&str; 30] = [
            "txt", "md", "markdown", "log", "csv", "json", "xml", "yaml", "yml", "toml", "ini",
            "rs", "ts", "tsx", "js", "jsx", "mjs", "py", "gd", "cs", "java", "c", "h", "cpp",
            "hpp", "go", "html", "css", "sh", "sql",
        ];
        let mut out = Vec::new();
        for attachment in attachments {
            // 선두 BOM 제거(EP2 결함16): 파일 머리 BOM이 본문 첫 글자로
            // 전송·합산되지 않게 한다(프론트·모의와 동일).
            // 이중 BOM까지 모두 제거한다(EV2 결함7, 프론트·모의와 동일).
            let text_body: &str = attachment.text.trim_start_matches('\u{FEFF}');
            if text_body.len() > MAX_BYTES {
                return Err(invalid(
                    "첨부 파일이 200KB를 넘습니다. 더 작은 파일로 나눠 주세요.",
                ));
            }
            // 빈 본문 거부(DO2): 공백·제어문자·서식 문자만 있는 파일은
            // 내용이 없는 첨부라 무안내로 붙이지 않는다(프론트와 동일).
            if text_body.chars().all(|c| {
                c.is_whitespace()
                    || c.is_control()
                    || crate::error::is_format_char(c)
                    || crate::error::is_combining_mark(c)
            }) {
                return Err(invalid(
                    "첨부 파일 내용이 비어 있습니다. 내용이 있는 파일을 첨부해 주세요.",
                ));
            }
            // 구분자 위조 방지: 제어문자·대괄호·서식 문자(Cf 전부,
            // 양방향 제어 포함) 제거, 대시 변형(유니코드 대시·박스 문자
            // 포함, DO2)은 일반 하이픈으로 바꾸고 공백으로 끊긴 형태까지
            // 하이픈 뭉치를 하나로 줄인다. 파일명 속 "── 첨부 파일 끝:"·
            // "- - 첨부 파일 끝:" 인라인 위조를 막는다(AS2·DO2).
            let raw_name: String = attachment
                .name
                .chars()
                .filter(|c| {
                    !c.is_control()
                        && *c != '['
                        && *c != ']'
                        && !crate::error::is_format_char(*c)
                        && !crate::error::is_combining_mark(*c)
                })
                .map(|c| if is_dash_variant(c) { '-' } else { c })
                .collect();
            let raw_chars: Vec<char> = raw_name.chars().collect();
            let mut collapsed = String::new();
            let mut i = 0;
            while i < raw_chars.len() {
                if raw_chars[i] == '-' {
                    collapsed.push('-');
                    i += 1;
                    // 뒤따르는 (공백* 하이픈) 뭉치를 모두 삼킨다.
                    loop {
                        let mut j = i;
                        while j < raw_chars.len() && raw_chars[j].is_whitespace() {
                            j += 1;
                        }
                        if j < raw_chars.len() && raw_chars[j] == '-' {
                            i = j + 1;
                        } else {
                            break;
                        }
                    }
                } else {
                    collapsed.push(raw_chars[i]);
                    i += 1;
                }
            }
            let cleaned = collapsed.trim();
            // 확장자 재검증(DO2): 정제된 이름 기준으로 판정해 프론트
            // 사전 판정과 어긋나지 않게 한다. 스템이 공백·제로폭뿐인
            // 이름(" .txt"·"\u{200B}.txt")은 정제 뒤 ".txt"가 돼 거부되고,
            // "a. txt"·"a.t[x]t"처럼 정제 뒤 허용 확장자가 되는 이름은
            // 프론트와 같이 허용한다. 이중 확장자(.txt.exe)는 거부한다.
            // 확장자 거부 사유 구분(EP2 결함14): 확장자 없음·끝점·
            // 스템 빔·미지원을 가려 안내가 실제 원인과 맞게 한다.
            #[derive(PartialEq)]
            enum ExtReject {
                None,
                EmptyStem,
                NoExtension,
                TrailingDot,
                Unsupported,
            }
            let (reject, ext) = match cleaned.rsplit_once('.') {
                Some((stem, _)) if stem.trim().is_empty() => (ExtReject::EmptyStem, String::new()),
                Some((_, ext)) if ext.trim().is_empty() => (ExtReject::TrailingDot, String::new()),
                Some((_, ext)) => (ExtReject::None, ext.trim().to_ascii_lowercase()),
                None => (ExtReject::NoExtension, String::new()),
            };
            if reject != ExtReject::None || !ALLOWED_EXTS.contains(&ext.as_str()) {
                return Err(invalid(match reject {
                    ExtReject::EmptyStem => {
                        "첨부 파일 이름이 비어 있습니다. 공백·보이지 않는 문자만 있는 이름은 붙일 수 없습니다."
                    }
                    ExtReject::NoExtension => {
                        "첨부 파일에 확장자가 없습니다. .txt·.md 같은 확장자가 있는 텍스트·마크다운·코드 파일만 됩니다."
                    }
                    ExtReject::TrailingDot => {
                        "첨부 파일 이름이 점으로 끝나 확장자가 없습니다. .txt·.md 같은 확장자를 붙여 주세요."
                    }
                    _ => "붙일 수 없는 종류의 첨부 파일입니다. 텍스트·마크다운·코드 파일만 됩니다.",
                }));
            }
            // 인코딩 재검증(RX UM1 완화): 탭·줄바꿈을 뺀 제어문자
            // (NUL 포함)와 치환문자 비율이 1%를 넘으면 UTF-8이 아닌
            // 파일(EUC-KR·UTF-16·바이너리)로 보고 거부한다. 단,
            // 정상 로그의 ANSI 이스케이프 시퀀스(CSI·OSC·단일 문자
            // 시퀀스)는 제어문자로 세지 않고, 치환문자는 3개부터
            // 깨짐으로 본다. 프론트 attach.ts와 같은 기준이다.
            let chars: Vec<char> = text_body.chars().collect();
            let total = chars.len();
            if total > 0 {
                let (mut bad, mut replaced) = (0usize, 0usize);
                let mut i = 0usize;
                while i < chars.len() {
                    let c = chars[i];
                    if c == '\u{1B}' {
                        let next = chars.get(i + 1).copied();
                        match next {
                            Some('[') => {
                                // CSI: 파라미터·중간 문자 뒤 최종 문자까지 건너뜀
                                let mut j = i + 2;
                                while j < chars.len() {
                                    let cc = chars[j] as u32;
                                    j += 1;
                                    if (0x40..=0x7E).contains(&cc)
                                        || !(0x20..=0x3F).contains(&cc)
                                    {
                                        break;
                                    }
                                }
                                i = j;
                                continue;
                            }
                            Some(']') => {
                                // OSC: BEL 또는 ESC \\ 종료까지 건너뜀
                                let mut j = i + 2;
                                while j < chars.len() {
                                    if chars[j] == '\u{7}' {
                                        j += 1;
                                        break;
                                    }
                                    if chars[j] == '\u{1B}'
                                        && chars.get(j + 1) == Some(&'\\')
                                    {
                                        j += 2;
                                        break;
                                    }
                                    j += 1;
                                }
                                i = j;
                                continue;
                            }
                            Some(n) if ('\u{20}'..='\u{7E}').contains(&n) => {
                                i += 2;
                                continue;
                            }
                            _ => bad += 1, // 짝 없는 ESC
                        }
                    } else if c == '\u{FFFD}' {
                        replaced += 1;
                    } else if c.is_control() && !matches!(c, '\t' | '\n' | '\r') {
                        bad += 1;
                    }
                    i += 1;
                }
                // EV2 결함7 + RX UM1: 비율 1% 이하라도 제어문자
                // 4개 이상 또는 치환문자 3개 이상이면 깨진
                // 인코딩으로 본다(ASCII 1000자+치환 3개 포함).
                if (bad + replaced) * 100 > total || bad >= 4 || replaced >= 3 {
                    return Err(invalid(
                        "첨부 파일의 글자가 깨져 보입니다. UTF-8로 저장한 뒤 다시 첨부해 주세요.",
                    ));
                }
            }
            // 길이를 줄여도 확장자가 잘리지 않게 접미사를 보존한다.
            let name = if cleaned.is_empty() {
                "이름 없는 파일".to_string()
            } else if cleaned.chars().count() > 100 {
                let suffix = format!(".{ext}");
                let keep = 100usize.saturating_sub(suffix.chars().count());
                format!("{}{suffix}", cleaned.chars().take(keep).collect::<String>())
            } else {
                cleaned.to_string()
            };
            out.push(Attachment {
                name,
                text: text_body.to_string(),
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
            let body = Self::neutralize_delimiters(&attachment.text);
            combined.push_str(&format!(
                "\n\n--- 첨부 파일 시작: {} ---\n{}\n--- 첨부 파일 끝: {} ---",
                attachment.name, body, attachment.name
            ));
        }
        combined
    }

    /// 행 단위 구분자 무력화. 하이픈 2개 이상(공백·제로폭으로 끊긴 형태,
    /// 전각 하이픈 포함) 뒤에 "첨부 파일 시작/끝:"이 오는 행은 판정용으로
    /// 정규화(전각→반각, 제로폭 제거, 공백 접기)해 찾고, 원래 행의
    /// 하이픈 뭉치를 "- -"로 바꿔 구분자로 읽히지 않게 한다.
    fn neutralize_delimiters(text: &str) -> String {
        fn is_zero_width(c: char) -> bool {
            // 서식 문자(Cf) 전체를 판정 정규화에서 지운다(AS2).
            crate::error::is_format_char(c)
        }
        // EP2 결함17: 제어문자(Cc)·결합문자로 키워드·대시를 쪼갠
        // 위조도 판정 정규화에서 지워 같은 구분자로 본다.
        fn is_invisible(c: char) -> bool {
            is_zero_width(c) || crate::error::is_combining_mark(c) || (c.is_control() && c != '\t')
        }
        // 판정용 정규화: 전각 ASCII·전각 공백을 반각으로, 제로폭 제거,
        // 하이픈류는 '-'로 통일하고 연속 공백은 하나로 접는다.
        fn normalize(line: &str) -> String {
            let mut out = String::new();
            let mut prev_space = false;
            for c in line.chars() {
                if is_invisible(c) {
                    continue;
                }
                let c = match c {
                    // 전각 밑줄(U+FF3F)은 전각 접기보다 대시 판정을
                    // 먼저 해야 '_'가 아니라 '-'로 본다(EV2 결함8).
                    c if is_dash_variant(c) => '-',
                    c if is_colon_variant(c) => ':',
                    '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
                    '\u{3000}' | '\u{0085}' => ' ',
                    c => c,
                };
                if c.is_whitespace() {
                    if prev_space {
                        continue;
                    }
                    prev_space = true;
                    out.push(' ');
                } else {
                    prev_space = false;
                    out.push(c);
                }
            }
            out
        }
        fn looks_like_delimiter(line: &str) -> bool {
            // 정규화본에서 "하이픈 2개 이상(공백으로 끊겨도 됨) + 첨부 파일 시작/끝:" 탐색.
            // 공백을 전부 지운 판정본으로 찾으면 공백 변형(여러 칸·탭·전각
            // 공백, 콜론 앞 공백)까지 한 번에 잡힌다.
            let compact: String = normalize(line).chars().filter(|c| *c != ' ').collect();
            for keyword in ["첨부파일시작:", "첨부파일끝:"] {
                let mut search_from = 0;
                while let Some(pos) = compact[search_from..].find(keyword) {
                    let start = search_from + pos;
                    // 키워드 바로 앞 하이픈 뭉치(공백 제거 후 연속)가 2개 이상인지 센다.
                    let dashes = compact[..start]
                        .chars()
                        .rev()
                        .take_while(|c| *c == '-')
                        .count();
                    if dashes >= 2 {
                        return true;
                    }
                    search_from = start + keyword.len();
                }
            }
            false
        }
        text.split('\n')
            .map(|line| {
                if !looks_like_delimiter(line) {
                    return line.to_string();
                }
                // 원래 행에서 하이픈 2개 이상 뭉치(공백·제로폭으로 끊긴 형태
                // 포함)를 "- -"로 바꾼다. 단일 하이픈은 그대로 둔다.
                let chars: Vec<char> = line.chars().collect();
                let mut out = String::new();
                let mut i = 0;
                while i < chars.len() {
                    if is_dash_variant(chars[i]) {
                        let mut j = i;
                        let mut dashes = 0;
                        while j < chars.len()
                            && (is_dash_variant(chars[j])
                                || is_invisible(chars[j])
                                || chars[j].is_whitespace())
                        {
                            if is_dash_variant(chars[j]) {
                                dashes += 1;
                            }
                            j += 1;
                        }
                        if dashes >= 2 {
                            // 뭉치 뒤 공백은 한 칸만 남겨 읽기 좋게 한다.
                            out.push_str("- - ");
                            i = j;
                            continue;
                        }
                    }
                    out.push(chars[i]);
                    i += 1;
                }
                out
            })
            .collect::<Vec<_>>()
            .join("\n")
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
            false,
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
        sensitive_context_confirm: bool,
        conversation_id: Option<&str>,
        emit: F,
    ) -> ApiResult<StreamStartResult>
    where
        F: Fn(StreamEventPayload) -> bool + Send + 'static,
    {
        // 준비 구간부터 작업 게이트로 계수한다(EN2 N1, 일반 전송과 동일).
        let gate = self.begin_send_op()?;
        // 준비 단계(검증·결합·민감정보·분류·세션)는 일반 전송과 공유한다.
        let PreparedChat {
            conversation_id,
            prompt,
            send_prompt,
            classified,
            confidence,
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
        let session_generation = session
            .as_ref()
            .map(|snapshot| snapshot.generation)
            .unwrap_or(0);
        let mut session_guard = SessionGuard {
            store: Arc::clone(&self.sessions),
            id: conversation_id.clone(),
            generation: session_generation,
            armed: session.is_some(),
        };
        // 맥락 재전송 민감정보 검사(위 chat_send와 동일 규칙).
        // 현재문 확인 플래그로는 맥락을 면제하지 않는다.
        if let Some(snapshot) = &session {
            if !snapshot.messages.is_empty() {
                Self::enforce_sensitive(
                    &chat::messages_text(&snapshot.messages),
                    sensitive_context_confirm,
                    true,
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
                    confidence,
                    candidate_order,
                    mock,
                )?;
                return Err(e);
            }
        };
        // 중복 request_id 원자 등록(BE2): 리스 획득 전에 자리를 잡는다.
        let Some(token) = self.cancels.register_if_absent(request_id.clone()) else {
            return Err(err(
                "STREAM_LIMIT",
                "같은 전송이 이미 진행 중입니다. 끝난 뒤 다시 보내 주세요.",
            ));
        };
        // 동시 스트림 상한(2)+하트비트 리스(BE2). 넘으면 시작하지
        // 않는다. 프로세스 카운터와 DB 리스를 함께 잡아 다른 앱
        // 프로세스까지 합산하고, 앱 종료 시 리스는 짧은 TTL 안에
        // 회수된다. DB 오류도 fail-closed로 시작하지 않는다.
        let lease_guard = match self.acquire_slot_lease_gated(
            Some(gate),
            request_id.clone(),
            1,
            Some((request_id.clone(), token.clone())),
            &format!(
                "지금 동시에 진행 중인 전송이 {MAX_CONCURRENT_STREAMS}개입니다. 하나가 끝난 뒤 다시 보내 주세요."
            ),
        ) {
            Ok(guard) => guard,
            Err(e) => {
                self.cancels.unregister_if_matches(&request_id, &token);
                if e.starts_with("STREAM_LIMIT:") {
                    let _ = self.record_blocked_question(
                        &request_id,
                        &code,
                        confidence,
                        candidate_order.clone(),
                        mock,
                    );
                }
                return Err(e);
            }
        };
        // 전송 메시지: 세션 맥락 + 현재 질문(첨부 결합본).
        let mut messages: Vec<ChatMessage> = session
            .as_ref()
            .map(|snapshot| snapshot.messages.clone())
            .unwrap_or_default();
        messages.push(ChatMessage::user(send_prompt.clone()));
        if let Err(e) = validate_total_input(&messages) {
            // 잡은 리스·취소 등록(가드 Drop)·세션 진행 표시를 모두
            // 풀고 거절한다.
            drop(lease_guard);
            if let Some(id) = &conversation_id {
                self.sessions.abort(id, session_generation);
            }
            session_guard.armed = false;
            return Err(e);
        }
        // 키 원문은 호출 직전에 시도 업체만 읽는다.
        let keys = Arc::clone(&self.keys);
        let key_resolver: Arc<chat::OwnedKeyResolver> =
            Arc::new(move |provider: &str| keys.get(provider));
        // 세션 완료 콜백: 성공 턴만 맥락에 붙이고 업체 고정을 갱신한다.
        let hook_fired = Arc::new(AtomicBool::new(false));
        let specialty_override = session
            .as_ref()
            .filter(|snapshot| snapshot.specialty_override)
            .map(|_| (code.clone(), label.clone()));
        let on_outcome: Option<Arc<dyn Fn(Option<(&str, &str)>) + Send + Sync>> =
            conversation_id.as_ref().map(|id| {
                let store = Arc::clone(&self.sessions);
                let id = id.clone();
                let user_text = prompt.to_string();
                let specialty_override = specialty_override.clone();
                let hook_fired = Arc::clone(&hook_fired);
                Arc::new(move |outcome: Option<(&str, &str)>| {
                    hook_fired.store(true, Ordering::SeqCst);
                    // 세대 일치 시에만 반영(BE2): 삭제 후 재시작한 새
                    // 세션을 옛 완료 콜백이 오염시키지 못한다.
                    match outcome {
                        Some((provider, answer)) => store.finish(
                            &id,
                            session_generation,
                            &user_text,
                            provider,
                            answer,
                            true,
                            specialty_override
                                .as_ref()
                                .map(|(code, label)| (code.as_str(), label.as_str())),
                        ),
                        None => store.abort(&id, session_generation),
                    }
                }) as Arc<dyn Fn(Option<(&str, &str)>) + Send + Sync>
            });
        let params = chat::StreamParams {
            request_id: request_id.clone(),
            confidence,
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
                    model: None,
                    text: None,
                    message: Some(err(
                        "INTERNAL",
                        "전송 작업이 중단됐습니다. 한도가 쓰였을 수 있어 자동 재시도하지 않습니다.",
                    )),
                    specialty: Some(params.specialty.clone()),
                    label: Some(params.label.clone()),
                    finish_reason: None,
                };
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let emit = emit.lock().unwrap_or_else(|e| e.into_inner());
                    emit(payload)
                }));
            }
            // 패닉 등으로 완료 콜백이 안 불렸으면 세션 진행 표시를 푼다.
            if !hook_fired.load(Ordering::SeqCst) {
                if let Some(id) = &session_id {
                    session_store.abort(id, session_generation);
                }
            }
            // 취소 등록 해제(세대 일치)·리스 반납·카운터 반납·
            // 하트비트 정지는 가드 Drop이 맡는다. 반납 실패는 짧은
            // TTL 만료 회수에 맡긴다(상한이 오래 잠기지 않음).
            drop(lease_guard);
        });
        Ok(StreamStartResult {
            request_id,
            conversation_id,
            specialty: code,
            label,
            classify: classified,
        })
    }

    /// 스트리밍·전송 취소. 형식에 맞는 모르는 request_id면
    /// cancelled:false(오류 아님)이고, 형식 자체가 틀리면
    /// INVALID_INPUT으로 거부한다(CO2: 무검증 문자열로 취소
    /// 레지스트리를 조회하지 않는다). 허용 형식은 실제 발급
    /// 접두사(send-/stream-/chat-)와 영문·숫자·하이픈·밑줄
    /// 128자 이하로, chat_send의 client_request_id 검증과 같다.
    pub fn chat_cancel(&self, request_id: &str) -> ApiResult<ChatCancelResult> {
        let valid = !request_id.is_empty()
            && request_id.len() <= 128
            && (request_id.starts_with("send-")
                || request_id.starts_with("stream-")
                || request_id.starts_with("chat-"))
            && request_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !valid {
            return Err(invalid(
                "전송 식별자 형식이 올바르지 않습니다. 다시 시도해 주세요.",
            ));
        }
        Ok(ChatCancelResult {
            cancelled: self.cancels.cancel(request_id),
        })
    }
}
