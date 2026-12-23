//! 후보 실행 코어: 호출 전 준비(prepare_attempt)와 일반(auto)/비교(compare) 실행.
//! 스트리밍(stream_exec)과 업체 테스트(service)도 같은 준비·기록 코어를 쓴다.

use super::*;

struct AttemptOutcome {
    attempt: Attempt,
    answer: Option<Answer>,
    /// true면 다음 후보로 전환하지 않는다(기록 실패·부분수신 등 중복 한도 방지).
    terminal: bool,
    /// 모호 실패(BD2): 접수됐을 수 있어 전환 시 중복 소모 고지가 필요하다.
    ambiguous: bool,
}

/// 시도 결과 표시 1건(일반/비교 공용 생성 지점).
/// error_code를 명시하지 않으면 message의 등록 코드 접두사에서 뽑고,
/// 그래도 없으면 null이다(성공·코드 없는 차단). 명시 코드와
/// 코드 모양 접두사가 미등록이면 err()와 같은 규칙으로 INTERNAL로
/// 강등한다(DI2: 구조화 필드로 강등을 우회하지 못한다).
pub(super) fn attempt(
    candidate: &Candidate,
    status: &str,
    message: String,
    latency_ms: i64,
) -> Attempt {
    attempt_with_code(candidate, status, message, None, latency_ms)
}

pub(super) fn attempt_with_code(
    candidate: &Candidate,
    status: &str,
    message: String,
    error_code: Option<&str>,
    latency_ms: i64,
) -> Attempt {
    let prefix = message.split(':').next().unwrap_or("");
    let derived = crate::error::ERROR_CODES
        .iter()
        .copied()
        .find(|code| *code == prefix);
    // "CODE:메시지" 모양인데 미등록 코드인 접두사는 코드 없는
    // 차단(null)이 아니라 INTERNAL 강등 대상이다(DI2).
    let code_like_unregistered = derived.is_none()
        && message.contains(':')
        && prefix.len() >= 3
        && prefix
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && prefix.starts_with(|c: char| c.is_ascii_uppercase());
    let normalized = error_code
        .map(crate::error::normalize_error_code)
        .or(derived)
        .or(code_like_unregistered.then_some("INTERNAL"));
    Attempt {
        provider: candidate.def.id.to_string(),
        name: candidate.def.name.to_string(),
        model: candidate.model.clone(),
        status: status.to_string(),
        message,
        error_code: normalized.map(str::to_string),
        latency_ms,
    }
}

fn answer(
    candidate: &Candidate,
    text: String,
    latency_ms: i64,
    finish_reason: Option<String>,
) -> Answer {
    Answer {
        provider: candidate.def.id.to_string(),
        name: candidate.def.name.to_string(),
        model: candidate.model.clone(),
        text,
        latency_ms,
        finish_reason,
    }
}

fn blocked_outcome(candidate: &Candidate, message: String, terminal: bool) -> AttemptOutcome {
    AttemptOutcome {
        attempt: attempt(candidate, "blocked", message, 0),
        answer: None,
        terminal,
        ambiguous: false,
    }
}

/// 키 없음·읽기 실패 문구. 업체 테스트만 기존 화면 문구를 유지한다.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum KeyWording {
    Standard,
    ProviderTest,
}

/// 호출 전 준비 옵션(경로별 차이는 여기와 호출 쪽 반환 변환뿐이다).
pub(crate) struct PrepareOptions<'a> {
    /// usage 목적 구분(chat|test).
    pub purpose: &'a str,
    /// 조건부 업체 confirm 인정 여부. 전 경로가 check_call로
    /// 모델·호스트·조건부까지 다시 본다(SU10: 쓰이지 않던
    /// GuardCheck::Model 변형과 어긋난 주석을 제거했다).
    pub guard_confirm: bool,
    pub key_wording: KeyWording,
    /// 예약 terminal(기록 실패 등) 차단 기록까지 실패하면 문구를
    /// 기록 실패로 바꿀지. 일반/비교만 true이고, 스트리밍·업체
    /// 테스트는 기존대로 기록 실패를 무시하고 원래 문구를 쓴다.
    pub strict_terminal_record: bool,
}

/// 준비 단계에서 막힌 시도. 차단 기록은 prepare_attempt가 이미
/// 남겼고(키 읽기 실패의 업체 테스트 경로만 예외), 호출 쪽은
/// stage·terminal로 반환 형태만 정한다.
pub(crate) struct BlockedAttempt {
    pub message: String,
    /// true면 다음 후보로 전환하지 않는다.
    pub terminal: bool,
    /// 차단 기록 자체가 실패한 경우 그 오류(업체 테스트는 그대로 반환).
    pub record_error: Option<String>,
    pub stage: BlockedStage,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum BlockedStage {
    Guard,
    /// 호출 직전 재조회에서 비활성·쿨다운으로 막힘(T2).
    Health,
    Key,
    /// 업체 테스트 키 읽기 실패: 기록 없이 원래 오류를 그대로 반환한다.
    KeyReadError,
    ReserveBlocked,
    ReserveTerminal,
}

/// 호출 준비 완료: 키 원문(호출 인자로만 전달)과 한도 예약 번호.
pub(crate) struct PreparedAttempt {
    pub api_key: Option<String>,
    pub usage_id: i64,
    pub warn80: bool,
    pub input_tokens: i64,
    /// 후보 스냅샷을 DB와 대조한 실제 키 경로인지(record_outcome 재대조용).
    pub snapshot_verified: bool,
    /// 시도 시작 전 건강 상태 값(성공 시 조건부 해제 CAS 기준, T2).
    pub disabled_before: Option<String>,
    pub cooldown_before: Option<String>,
}

/// 호출 직전 키 해결. 모의 모드이거나 리졸버가 없으면(시험 주입 경로)
/// 키를 읽지 않고 None이다. 리졸버가 있으면 해당 업체 1곳만 읽고,
/// 로컬(ollama, 키 선택)을 제외하고 키가 없으면 호출하지 않는다
/// (DB에는 연결로 표시돼 있어도 키 저장소에서 사라진 경우 fail-closed).
/// Err는 (차단 문구, 차단 기록을 남길지)다.
fn resolve_call_key(
    candidate: &Candidate,
    mock: bool,
    resolver: Option<&KeyResolver<'_>>,
    wording: KeyWording,
) -> Result<Option<String>, (String, bool)> {
    if mock {
        return Ok(None);
    }
    let Some(resolver) = resolver else {
        return Ok(None);
    };
    match resolver(candidate.def.id) {
        // EW2 결함7: 외부에서 앞뒤 공백이 붙어 저장된 키도 probe
        // (trim 기준 saved)와 같은 기준으로 호출한다. trim한
        // 값만 돌려줘 last4 대조·헤더 전송이 어긋나지 않게 한다.
        Ok(Some(key)) if !key.trim().is_empty() => Ok(Some(key.trim().to_string())),
        Ok(_) if candidate.def.is_local() => Ok(None),
        Ok(_) => Err((
            match wording {
                KeyWording::Standard => err(
                    "NOT_CONNECTED",
                    format!(
                        "{}의 키를 키 저장소에서 찾지 못해 호출하지 않았습니다. 업체 화면에서 키를 다시 등록해 주세요.",
                        candidate.def.name
                    ),
                ),
                KeyWording::ProviderTest => err(
                    "NOT_CONNECTED",
                    format!(
                        "{}의 키를 키 저장소에서 찾지 못했습니다. 업체 화면에서 키를 다시 등록해 주세요.",
                        candidate.def.name
                    ),
                ),
            },
            true,
        )),
        Err(e) => Err(match wording {
            KeyWording::Standard => (
                err(
                    "INTERNAL",
                    format!(
                        "{}의 키를 읽지 못해 호출하지 않았습니다. ({e})",
                        candidate.def.name
                    ),
                ),
                true,
            ),
            // 업체 테스트는 키 읽기 오류를 기록 없이 그대로 돌려준다(기존 동작).
            KeyWording::ProviderTest => (e, false),
        }),
    }
}

/// 일반/비교/스트리밍/업체 테스트 공용 호출 전 준비:
/// 비용가드 재검사 → 키 해결 → 한도 사전검사+예약을 같은 순서로 하고,
/// 어느 단계에서 막혀도 blocked 기록 1건을 남긴다(fail-closed).
/// on_blocked_attempt는 스트리밍의 attempt 이벤트용이다. 호출 시점은
/// 기존 스트리밍 순서 그대로다: 가드·예약 차단은 기록 전, 키 차단은
/// 기록 성공 뒤에만 부른다(기록 실패 시 attempt 없이 error만 나간다).
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_attempt(
    db: &Db,
    candidate: &Candidate,
    ctx: &RoutingContext,
    specialty: &str,
    estimate_text: &str,
    message_count: usize,
    mock: bool,
    key_resolver: Option<&KeyResolver<'_>>,
    options: &PrepareOptions<'_>,
    on_blocked_attempt: &mut dyn FnMut(&str),
) -> Result<PreparedAttempt, BlockedAttempt> {
    // 차단 기록 실패 시 공통 문구. terminal로 전환을 막는다.
    let record_blocked = |stage: BlockedStage, message: String| -> BlockedAttempt {
        match record_routing_attempt(
            db,
            ctx,
            Some(candidate),
            specialty,
            "blocked",
            0,
            mock,
            None,
        ) {
            Ok(()) => BlockedAttempt {
                message,
                terminal: false,
                record_error: None,
                stage,
            },
            Err(re) => BlockedAttempt {
                message: err(
                    "INTERNAL",
                    format!("라우팅 기록 저장에 실패해 중단했습니다. ({re})"),
                ),
                terminal: true,
                record_error: Some(re),
                stage,
            },
        }
    };
    // 1) 호출 직전 비용가드 재검사(C1): 저장 이후 주소·모델이 바뀌어도 막는다.
    let guard_result = guard::check_call(
        candidate.def,
        &candidate.base_url,
        &candidate.model,
        options.guard_confirm,
    );
    if let Err(e) = guard_result {
        on_blocked_attempt(&e);
        return Err(record_blocked(BlockedStage::Guard, e));
    }
    // 입력 총량 합산 상한 백스톱(질문+첨부+세션 전체 전송분).
    // service가 먼저 검사하지만, 직접 실행 경로도 같은 상한으로 막는다.
    let total_input_chars = estimate_text.chars().count();
    if total_input_chars > MAX_TOTAL_INPUT_CHARS {
        let e = err(
            "INVALID_INPUT",
            format!(
                "입력 총량(질문+첨부+이전 대화)이 상한 {MAX_TOTAL_INPUT_CHARS}자를 넘어 호출하지 않았습니다. (지금 {total_input_chars}자) 첨부를 줄이거나 새 대화를 시작해 주세요."
            ),
        );
        on_blocked_attempt(&e);
        return Err(record_blocked(BlockedStage::Guard, e));
    }
    // 1-2) 건강 상태 재조회(T2): 후보 생성 뒤 다른 시도가 비활성·
    //    쿨다운으로 만들었으면 키를 읽지도, 예약하지도 않고 막는다.
    //    키 해결 뒤 예약 직전에 한 번 더 조회해 경합 창을 좁히고,
    //    그 값을 성공 시 조건부 해제(CAS) 기준으로 삼는다.
    let check_health =
        |on_blocked_attempt: &mut dyn FnMut(&str)| match health_snapshot(db, candidate) {
            Ok(snapshot) => match snapshot.blocked_message {
                Some(message) => {
                    on_blocked_attempt(&message);
                    Err(record_blocked(BlockedStage::Health, message))
                }
                None => Ok(snapshot),
            },
            Err(e) => {
                let message = err(
                    "INTERNAL",
                    format!(
                        "{} 상태를 확인하지 못해 호출하지 않았습니다. ({e})",
                        candidate.def.name
                    ),
                );
                let mut blocked = record_blocked(BlockedStage::Health, message);
                blocked.terminal = true;
                Err(blocked)
            }
        };
    check_health(on_blocked_attempt)?;
    // 2) 후보 스냅샷 재대조(실제 키 경로만): 후보 생성 뒤 키·주소·
    //    모델이 바뀌었으면 새 키를 옛 주소로 보낼 수 있어 호출하지
    //    않는다. 모의·시험 주입(리졸버 없음)은 키를 읽지 않아 제외한다.
    let snapshot_verified = !mock && key_resolver.is_some();
    if snapshot_verified {
        match candidate_snapshot_matches(db, candidate) {
            Ok(true) => {}
            Ok(false) => {
                let message = err(
                    "NOT_CONNECTED",
                    format!(
                        "{} 설정(키·주소·모델)이 전송 준비 중에 바뀌어 호출하지 않았습니다. 다시 보내 주세요.",
                        candidate.def.name
                    ),
                );
                let blocked = record_blocked(BlockedStage::Key, message);
                if blocked.record_error.is_none() {
                    on_blocked_attempt(&blocked.message);
                }
                return Err(blocked);
            }
            Err(e) => {
                let message = err(
                    "INTERNAL",
                    format!(
                        "{} 설정을 확인하지 못해 호출하지 않았습니다. ({e})",
                        candidate.def.name
                    ),
                );
                let mut blocked = record_blocked(BlockedStage::Key, message);
                blocked.terminal = true;
                return Err(blocked);
            }
        }
    }
    // 3) 키 원문은 호출 직전에 이 업체만 읽는다(후보에는 들고 다니지 않음).
    //    없으면 한도 예약 전에 막아 한도·기록을 쓰지 않는다.
    let api_key = match resolve_call_key(candidate, mock, key_resolver, options.key_wording) {
        Ok(key) => key,
        Err((message, false)) => {
            return Err(BlockedAttempt {
                message,
                terminal: true,
                record_error: None,
                stage: BlockedStage::KeyReadError,
            });
        }
        Err((message, true)) => {
            let blocked = record_blocked(BlockedStage::Key, message);
            if blocked.record_error.is_none() {
                on_blocked_attempt(&blocked.message);
            }
            return Err(blocked);
        }
    };
    // 4) 키를 읽는 동안 설정이 바뀌었는지 다시 대조한다. 읽은 키의
    //    last4가 후보 스냅샷과 다르면 새 키이므로 옛 주소로 보내지
    //    않는다(로컬 키 없음 경로는 last4 없음끼리 일치해야 한다).
    if snapshot_verified {
        let key_matches = match &api_key {
            Some(key) => crate::keys::last4(key.trim()) == candidate.last4,
            None => candidate.last4.is_none(),
        };
        let still_current =
            key_matches && matches!(candidate_snapshot_matches(db, candidate), Ok(true));
        if !still_current {
            let message = err(
                "NOT_CONNECTED",
                format!(
                    "{} 설정(키·주소·모델)이 전송 준비 중에 바뀌어 호출하지 않았습니다. 다시 보내 주세요.",
                    candidate.def.name
                ),
            );
            let blocked = record_blocked(BlockedStage::Key, message);
            if blocked.record_error.is_none() {
                on_blocked_attempt(&blocked.message);
            }
            return Err(blocked);
        }
    }
    // 4-2) 예약 직전 건강 상태 최종 재조회(T2).
    let health_before = check_health(on_blocked_attempt)?;
    // 5) 사전검사+예약(pending) 원자화: 차단이면 호출 없이 다음 후보,
    //    기록 실패면 fail-closed 중단. 예약 토큰은 finish에서 조정한다.
    let input_tokens = quota::estimate_input_tokens(estimate_text, message_count) as i64;
    match reserve_usage(
        db,
        candidate,
        estimate_text,
        message_count,
        options.purpose,
        mock,
    ) {
        Ok((usage_id, warn80)) => Ok(PreparedAttempt {
            api_key,
            usage_id,
            warn80,
            input_tokens,
            snapshot_verified,
            disabled_before: health_before.disabled_reason,
            cooldown_before: health_before.cooldown_until,
        }),
        Err(ReserveFail::Blocked(message)) => {
            on_blocked_attempt(&message);
            Err(record_blocked(BlockedStage::ReserveBlocked, message))
        }
        Err(ReserveFail::Terminal(message)) => {
            if options.strict_terminal_record {
                let mut blocked = record_blocked(BlockedStage::ReserveTerminal, message);
                blocked.terminal = true;
                Err(blocked)
            } else {
                let _ = record_routing_attempt(
                    db,
                    ctx,
                    Some(candidate),
                    specialty,
                    "blocked",
                    0,
                    mock,
                    None,
                );
                Err(BlockedAttempt {
                    message,
                    terminal: true,
                    record_error: None,
                    stage: BlockedStage::ReserveTerminal,
                })
            }
        }
    }
}

fn run_one(
    db: &Db,
    candidate: &Candidate,
    params: &ExecuteParams<'_>,
    ctx: &RoutingContext,
    caller: &Caller<'_>,
) -> AttemptOutcome {
    let (prompt, specialty, label, mock, save_body) = (
        params.prompt,
        params.specialty,
        params.label,
        params.mock,
        params.save_body,
    );
    // 세션 맥락이 있으면 메시지 배열 전체를, 없으면 단발 user 1건을 보낸다.
    let owned_messages;
    let messages: &[ChatMessage] = if params.messages.is_empty() {
        owned_messages = vec![ChatMessage::user(prompt)];
        &owned_messages
    } else {
        params.messages
    };
    // 취소 토큰(T2): 비교·일반 전송도 시작 전 취소됐으면 호출하지
    // 않는다. 이미 보낸 호출은 중단할 수 없지만, 반환 뒤 재확인해
    // 성공으로 기록하지 않고 cancelled로 마감한다(DF2).
    if params
        .cancel_token
        .map(|t| t.is_cancelled())
        .unwrap_or(false)
    {
        return blocked_outcome(
            candidate,
            err(
                "CANCELLED",
                "전송을 취소했습니다. 이 업체는 호출하지 않았습니다.",
            ),
            true,
        );
    }
    // 토큰 추정·한도 사전검사는 맥락 포함 전체 전송분 기준이다.
    let estimate_text = messages_text(messages);
    let prepared = match prepare_attempt(
        db,
        candidate,
        ctx,
        specialty,
        &estimate_text,
        messages.len(),
        mock,
        params.key_resolver,
        &PrepareOptions {
            purpose: "chat",
            // 후보별 check_call(DG2 결함1): 조건부 업체는 비교에서
            // 확인 목록에 고지된 경우에만 confirm을 인정한다. auto는
            // 조건부 제외가 원칙이라 confirm을 인정하지 않는다.
            guard_confirm: params.mode == "compare"
                && params.confirm
                && params
                    .confirmed_providers
                    .is_some_and(|ids| ids.iter().any(|id| id == candidate.def.id)),
            key_wording: KeyWording::Standard,
            strict_terminal_record: true,
        },
        &mut |_| {},
    ) {
        Ok(prepared) => prepared,
        Err(blocked) => return blocked_outcome(candidate, blocked.message, blocked.terminal),
    };
    // 준비 도중 취소됐으면 예약만 조정하고 호출하지 않는다(T2).
    if params
        .cancel_token
        .map(|t| t.is_cancelled())
        .unwrap_or(false)
    {
        let preview = format!("{label} · {} · {}", candidate.def.name, candidate.model);
        let errors = record_outcome(
            db,
            candidate,
            &RecordParams {
                ctx,
                usage_id: prepared.usage_id,
                usage_status: if mock { "mock" } else { "cancelled" },
                http_status: None,
                latency_ms: 0,
                tokens_est: Some(prepared.input_tokens),
                kind: "cancelled",
                mock,
                health: HealthAction::None,
                transition: None,
                snapshot_verified: prepared.snapshot_verified,
                specialty,
                cancel_token: params.cancel_token,
                history: Some(HistoryRecord {
                    // 취소는 실패와 구분해 기록한다(BS2+CA2). 본문은
                    // 성공 행에만 저장되는 불변식이라 남지 않는다.
                    status: "cancelled",
                    preview: &preview,
                    body: save_body.then_some(params.history_prompt),
                }),
            },
        );
        let message = if errors.is_empty() {
            err(
                "CANCELLED",
                "전송을 취소했습니다. 이 업체는 호출하지 않았습니다.",
            )
        } else {
            err(
                "INTERNAL",
                format!(
                    "취소 기록에 {}했습니다. 이 업체는 호출하지 않았습니다.",
                    errors.join(", ")
                ),
            )
        };
        return AttemptOutcome {
            attempt: attempt_with_code(
                candidate,
                "blocked",
                message,
                Some(if errors.is_empty() {
                    "CANCELLED"
                } else {
                    "INTERNAL"
                }),
                0,
            ),
            answer: None,
            terminal: true,
            ambiguous: false,
        };
    }
    let started = Instant::now();
    let result = caller(candidate, messages, prepared.api_key.as_deref());
    // 호출 도중 취소(DF2): 이미 보낸 HTTP 호출 자체는 중단할 수 없어
    // 최대 타임아웃까지 진행될 수 있지만, 돌아온 성공·실패를 그대로
    // 기록하지 않는다. 답변을 버리고 cancelled로 마감하며 다음
    // 후보로 전환하지 않는다(중복 한도 방지). 토큰은 전송된 호출
    // 기준 예약 유지(cancel_tokens)로 확정한다.
    if params
        .cancel_token
        .map(|t| t.is_cancelled())
        .unwrap_or(false)
    {
        let latency_ms = started.elapsed().as_millis() as i64;
        let preview = format!("{label} · {} · {}", candidate.def.name, candidate.model);
        let (http_status, received_est, sent, usage) = match &result {
            Ok(outcome) => (
                Some(200),
                quota::estimate_tokens(&outcome.text),
                true,
                outcome.usage,
            ),
            Err(error) => (
                error.http_status.map(|status| status as i64),
                0,
                error.sent,
                error.usage,
            ),
        };
        let errors = record_outcome(
            db,
            candidate,
            &RecordParams {
                ctx,
                usage_id: prepared.usage_id,
                usage_status: if mock { "mock" } else { "cancelled" },
                http_status,
                latency_ms,
                tokens_est: Some(cancel_tokens(
                    prepared.input_tokens,
                    received_est,
                    mock,
                    sent,
                    usage,
                )),
                kind: "cancelled",
                mock,
                health: HealthAction::None,
                transition: None,
                snapshot_verified: prepared.snapshot_verified,
                specialty,
                cancel_token: params.cancel_token,
                history: Some(HistoryRecord {
                    status: "cancelled",
                    preview: &preview,
                    body: save_body.then_some(params.history_prompt),
                }),
            },
        );
        let message = if errors.is_empty() {
            err(
                "CANCELLED",
                "전송을 취소했습니다. 이미 보낸 요청은 업체에서 처리됐을 수 있어 한도가 쓰였을 수 있습니다.",
            )
        } else {
            err(
                "INTERNAL",
                format!(
                    "취소 기록에 {}했습니다. 전송은 취소됐습니다.",
                    errors.join(", ")
                ),
            )
        };
        return AttemptOutcome {
            attempt: attempt_with_code(
                candidate,
                "cancelled", // ER2 결함7: 이미 전송된 취소는 차단이 아니라 취소로 표시해 중복전송 고지 원장에 남긴다.
                message,
                Some(if errors.is_empty() {
                    "CANCELLED"
                } else {
                    "INTERNAL"
                }),
                latency_ms,
            ),
            answer: None,
            terminal: true,
            ambiguous: false,
        };
    }
    // 답변 상한 강제(DA2 결함3): 거대 답변은 성공으로 기록하지 않고
    // terminal 실패로 끝내되, 상한까지의 구제분은 부분 답변으로
    // 표시·복사·저장만 허용한다(스트리밍·모의와 같은 규칙).
    let latency_ms = started.elapsed().as_millis() as i64;
    let preview = format!("{label} · {} · {}", candidate.def.name, candidate.model);
    match result {
        // 상한 초과 구제(DA2 결함3): 실패로 기록하고 전환하지 않으며,
        // 상한까지의 부분 답변만 answers에 실어 표시·복사·저장하게
        // 한다. 기록 본문에는 남지 않는다(실패 행 본문 폐기 불변식).
        Ok(outcome) if outcome.over_limit || answer_over_limit(&outcome.text) => {
            let text = truncate_answer_chars(&outcome.text);
            let error = CallError::answer_too_large(candidate.def.name, Some(200))
                .with_usage(outcome.usage);
            let body = save_body.then(|| params.history_prompt.to_string());
            let errors = record_outcome(
                db,
                candidate,
                &RecordParams {
                    ctx,
                    usage_id: prepared.usage_id,
                    usage_status: if mock { "mock" } else { "failed" },
                    http_status: Some(200),
                    latency_ms,
                    tokens_est: Some(failure_tokens(
                        prepared.input_tokens,
                        quota::estimate_tokens(&text),
                        mock,
                        &error,
                    )),
                    kind: "failed",
                    mock,
                    health: HealthAction::None,
                    transition: if mock { None } else { Some(&error) },
                    snapshot_verified: prepared.snapshot_verified,
                    specialty,
                    cancel_token: params.cancel_token,
                    history: Some(HistoryRecord {
                        status: "failed",
                        preview: &preview,
                        body: body.as_deref(),
                    }),
                },
            );
            let mut message = format!(
                "{} 상한까지의 부분 답변만 표시하며 기록 본문에는 남지 않으니 필요하면 복사·파일 저장을 해 주세요.",
                error.message
            );
            if !errors.is_empty() {
                message = format!("{message} (기록 실패: {})", errors.join(", "));
            }
            // 원래 사유가 부분 답변 계열이면 그 표식을 유지하고,
            // 아니면 우리 상한 표식을 단다(배지·복사·저장 공통).
            let finish_reason = Some(over_limit_finish_reason(outcome.finish_reason.as_deref()));
            AttemptOutcome {
                attempt: attempt_with_code(
                    candidate,
                    "failed",
                    message,
                    Some("ANSWER_TOO_LARGE"),
                    latency_ms,
                ),
                answer: Some(answer(candidate, text, latency_ms, finish_reason)),
                terminal: true,
                ambiguous: false,
            }
        }
        Ok(outcome) => {
            let text = outcome.text;
            let finish_reason = outcome.finish_reason.clone();
            // 절단 답변은 기록 본문에도 부분 표식을 남겨 완성 답변으로
            // 오인하지 않게 한다(본문 저장이 켜진 경우).
            let body = save_body.then(|| match partial_answer_marker(finish_reason.as_deref()) {
                Some(marker) => {
                    format!("{}\n---\n{marker}\n{text}", params.history_prompt)
                }
                None => format!("{}\n---\n{text}", params.history_prompt),
            });
            let errors = record_outcome(
                db,
                candidate,
                &RecordParams {
                    ctx,
                    usage_id: prepared.usage_id,
                    usage_status: if mock { "mock" } else { "succeeded" },
                    http_status: Some(200),
                    latency_ms,
                    tokens_est: Some(success_tokens(
                        prepared.input_tokens,
                        quota::estimate_tokens(&text),
                        mock,
                        outcome.usage,
                    )),
                    kind: "success",
                    mock,
                    health: if mock {
                        HealthAction::None
                    } else {
                        HealthAction::ClearCooldown {
                            expected_cooldown: prepared.cooldown_before.clone(),
                        }
                    },
                    transition: None,
                    snapshot_verified: prepared.snapshot_verified,
                    specialty,
                    cancel_token: params.cancel_token,
                    history: Some(HistoryRecord {
                        status: "success",
                        preview: &preview,
                        body: body.as_deref(),
                    }),
                },
            );
            if !errors.is_empty() {
                // 답변은 받았지만 기록에 실패했다. 성공으로 위장하지 않고,
                // 이미 한도를 썼으므로 다음 후보로 전환하지도 않는다.
                return AttemptOutcome {
                    attempt: attempt_with_code(
                        candidate,
                        "failed",
                        err(
                            "INTERNAL",
                            format!(
                                "답변을 받았으나 {}해 성공으로 처리하지 않았습니다. 중복 한도를 막기 위해 다른 AI로 전환하지 않습니다.",
                                errors.join(", ")
                            ),
                        ),
                        Some("INTERNAL"),
                        latency_ms,
                    ),
                    answer: None,
                    terminal: true,
            ambiguous: false,
                };
            }
            // 기록 진행 중 도착한 취소 재확인(EH2): 기록은 이미
            // 성공으로 마감됐을 수 있으나(호출 자체는 완료), 취소한
            // 사용자에게 답변을 성공으로 돌려주지 않고 버린다.
            if params
                .cancel_token
                .map(|t| t.is_cancelled())
                .unwrap_or(false)
            {
                return AttemptOutcome {
                    attempt: attempt_with_code(
                        candidate,
                        "cancelled", // ER2 결함7: 이미 전송된 취소
                        err(
                            "CANCELLED",
                            "전송을 취소했습니다. 이미 보낸 요청은 업체에서 처리됐을 수 있어 한도가 쓰였을 수 있습니다.",
                        ),
                        Some("CANCELLED"),
                        latency_ms,
                    ),
                    answer: None,
                    terminal: true,
                    ambiguous: false,
                };
            }
            AttemptOutcome {
                attempt: attempt(
                    candidate,
                    "success",
                    if prepared.warn80 {
                        "답변 완료 (이 업체 한도를 80% 이상 사용 중입니다)".to_string()
                    } else {
                        "답변 완료".to_string()
                    },
                    latency_ms,
                ),
                answer: Some(answer(candidate, text, latency_ms, finish_reason)),
                terminal: false,
                ambiguous: false,
            }
        }
        Err(error) => {
            let body = save_body.then(|| params.history_prompt.to_string());
            let errors = record_outcome(
                db,
                candidate,
                &RecordParams {
                    ctx,
                    usage_id: prepared.usage_id,
                    usage_status: if mock { "mock" } else { "failed" },
                    http_status: error.http_status.map(|s| s as i64),
                    latency_ms,
                    // 전송 후 실패는 예약 유지, 전송 전 확정 실패만
                    // 입력 추정으로 조정한다(failure_tokens).
                    tokens_est: Some(failure_tokens(prepared.input_tokens, 0, mock, &error)),
                    kind: "failed",
                    mock,
                    health: HealthAction::None,
                    transition: if mock { None } else { Some(&error) },
                    snapshot_verified: prepared.snapshot_verified,
                    specialty,
                    cancel_token: params.cancel_token,
                    history: Some(HistoryRecord {
                        status: "failed",
                        preview: &preview,
                        body: body.as_deref(),
                    }),
                },
            );
            let ambiguous = errors.is_empty() && !mock && error.is_ambiguous();
            let (message, terminal, code) = if errors.is_empty() {
                (error.message.clone(), error.terminal, error.code)
            } else {
                (
                    err(
                        "INTERNAL",
                        format!(
                            "{}해 후속 호출을 중단했습니다. (원래 오류: {})",
                            errors.join(", "),
                            error.message
                        ),
                    ),
                    true,
                    "INTERNAL",
                )
            };
            AttemptOutcome {
                attempt: attempt_with_code(candidate, "failed", message, Some(code), latency_ms),
                answer: None,
                terminal,
                ambiguous,
            }
        }
    }
}

pub struct ExecuteParams<'a> {
    /// 질문 단위 식별자(라우팅 측정 request_id). 같은 질문의 시도 공유.
    pub request_id: &'a str,
    /// 분류 확신도 실제값(라우팅 측정용).
    pub confidence: Option<f64>,
    /// 실제 전송 프롬프트(첨부 결합본 포함 가능). 단발 전송의 user 본문.
    pub prompt: &'a str,
    /// 세션 맥락 포함 메시지 배열(마지막이 현재 user). 비어 있으면
    /// prompt 단발 user 1건으로 보낸다(기존 동작).
    pub messages: &'a [ChatMessage],
    /// 호출 직전 키 리졸버. None이면 키를 읽지 않는다(시험 주입 경로).
    /// 실제 전송 경로는 service가 항상 채운다.
    pub key_resolver: Option<&'a KeyResolver<'a>>,
    /// 본문 저장용 원문 질문. 첨부 본문은 여기에 넣지 않는다(미저장 보장).
    pub history_prompt: &'a str,
    pub specialty: &'a str,
    pub label: &'a str,
    pub tags: Vec<String>,
    pub mode: &'a str,
    pub confirm: bool,
    pub mock: bool,
    pub save_body: bool,
    /// 비교 확인 창에서 고지한 업체 id 목록(CR2 결함6, DG2 결함1).
    /// Some이면 목록 밖 후보는 확인 뒤 대상이 늘어도 호출하지 않고
    /// 차단으로 표시한다. None(목록 미제출)이면 고지 근거가 없으므로
    /// 조건부(NeedsConfirm) 후보는 전부 차단하고 비조건부만 호출한다.
    pub confirmed_providers: Option<&'a [String]>,
    /// 취소 토큰(T2). 비교·일반 전송의 아직 시작하지 않은 후보를
    /// 막고, 호출 도중 취소는 반환 뒤 cancelled 기록으로 반영한다.
    /// None이면 취소 불가 경로(시험 주입 등)다.
    pub cancel_token: Option<&'a CancelToken>,
}

/// auto 모드 후보 선택(일반 전송·스트리밍 공용).
/// 조건부 업체(cerebras/custom, Excluded::NeedsConfirm)는 confirm이 있어도
/// 자동 전환 후보에서 제외한다(0.5.2). 수동 사용은 동시 비교(confirm 필수)와
/// 업체 테스트(provider_test, confirm 필수)로만 유지한다.
/// 쓸 수 있는 후보가 조건부뿐이면 그 사실을 알리는 NOT_CONNECTED를 돌려준다.
pub fn eligible_auto(ranked: &[Candidate], _confirm: bool) -> ApiResult<Vec<&Candidate>> {
    let mut eligible: Vec<&Candidate> = Vec::new();
    let mut conditional_only = false;
    let mut manifest_fallback_only = false;
    for c in ranked {
        match &c.excluded {
            None => eligible.push(c),
            // 자동 전환에서는 절대 포함하지 않는다(confirm으로 우회 불가).
            Some(Excluded::NeedsConfirm) => conditional_only = true,
            Some(Excluded::ManifestFallback) => manifest_fallback_only = true,
            Some(_) => {}
        }
    }
    if eligible.is_empty() {
        if manifest_fallback_only && !conditional_only {
            return Err(err(
                "MANIFEST_FALLBACK",
                "업체 정보(매니페스트) 검증 실패로 안전 폴백 격리 중인 업체를 차단했습니다. 다른 업체는 정상 사용할 수 있습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요.",
            ));
        }
        if conditional_only {
            return Err(err(
                "NOT_CONNECTED",
                "자동 전환으로 쓸 수 있는 AI가 없습니다. 조건부 업체(Cerebras·직접 입력)는 자동 전환 후보에서 제외되며, 동시 비교나 업체 테스트로만 수동 사용할 수 있습니다. 다른 무료 AI를 연결하거나 동시 비교를 선택해 주세요.",
            ));
        }
        return Err(err(
            "NOT_CONNECTED",
            "지금 쓸 수 있는 연결된 AI가 없습니다. 연결 여부뿐 아니라 꺼짐·쿨다운·한도·조건부 제외·키 저장소 상태를 AI 연결·한도 화면에서 확인해 주세요.",
        ));
    }
    Ok(eligible)
}

/// ranked 후보로 질문을 실행한다.
/// - auto: 조건부 후보(cerebras/custom)는 confirm이 있어도 제외한다. 최대 4후보 순차 전환.
/// - compare: 연결된 전부 대상(조건부 수동 사용 경로). confirm 필수.
///   호출은 병렬 스레드로 하고 DB 기록은 호출 전후에 직렬로 한다.
pub fn execute(
    db: &Db,
    ranked: Vec<Candidate>,
    params: &ExecuteParams<'_>,
    caller: &Caller<'_>,
) -> ApiResult<ChatResult> {
    let mut attempts: Vec<Attempt> = Vec::new();
    let mut answers: Vec<Answer> = Vec::new();
    // 라우팅 측정 맥락: 후보 전체 순서(ranked) 그대로 기록한다.
    let ctx = RoutingContext::from_ranked(params.request_id, params.confidence, &ranked);
    // 시도 전에 막힌 질문도 하루 질문 수에 들어가게 blocked 1건을 남긴다.
    let record_blocked_question = |db: &Db| -> Result<(), String> {
        record_routing_attempt(
            db,
            &ctx,
            None,
            params.specialty,
            "blocked",
            0,
            params.mock,
            None,
        )
    };

    if params.mode == "compare" {
        if !params.confirm {
            // 확인 뒤 재전송이 같은 질문을 기록하므로 여기서는 남기지
            // 않는다(질문 수 이중 집계 방지).
            return Err(err(
                "CONFIRM_REQUIRED",
                "동시 비교는 연결된 AI 전부의 한도를 한 번에 씁니다. 확인 후 다시 보내 주세요.",
            ));
        }
        let targets: Vec<&Candidate> = ranked.iter().filter(|c| c.connected).collect();
        if targets.is_empty() {
            if let Err(re) = record_blocked_question(db) {
                return Err(crate::error::internal(format!(
                    "라우팅 기록 저장에 실패해 중단했습니다. ({re})"
                )));
            }
            return Err(err(
                "NOT_CONNECTED",
                "연결된 AI가 없습니다. 먼저 API 키를 하나 이상 등록해 주세요(업체 조건·결제수단 상태에 따라 과금될 수 있습니다).",
            ));
        }
        let mut callable: Vec<&Candidate> = Vec::new();
        for c in targets {
            // 확인 창 이후 늘어난 대상은 무확인 호출 금지(CR2 결함6):
            // 확인 목록 밖이면 호출하지 않고 차단 사유를 표시한다.
            // 목록 미제출(None)이면 고지 목록 자체가 없어 조건부뿐
            // 아니라 비조건부도 confirm=true만으로 통과시키지 않는다
            // (DG2 결함1 확장, EJ2 결함4: 비조건부 무고지 호출 차단).
            let undisclosed = match params.confirmed_providers {
                Some(confirmed) => !confirmed.iter().any(|id| id == c.def.id),
                None => true,
            };
            if undisclosed {
                {
                    if let Err(re) = record_routing_attempt(
                        db,
                        &ctx,
                        Some(c),
                        params.specialty,
                        "blocked",
                        0,
                        params.mock,
                        None,
                    ) {
                        return Err(crate::error::internal(format!(
                            "라우팅 기록 저장에 실패해 중단했습니다. ({re})"
                        )));
                    }
                    attempts.push(attempt(
                        c,
                        "blocked",
                        if params.confirmed_providers.is_some() {
                            "확인 창에서 고지한 대상이 아니라 호출하지 않았습니다. 다시 보내면 확인 창에서 최신 대상을 다시 확인합니다."
                        } else {
                            "확인 창에서 고지한 대상 목록이 있어야 호출할 수 있어 호출하지 않았습니다. 다시 보내면 확인 창에서 대상을 확인합니다."
                        }
                        .to_string(),
                        0,
                    ));
                    continue;
                }
            }
            match &c.excluded {
                None => callable.push(c),
                // 수동 선택(동시 비교)에서는 confirm 확인 뒤 조건부도 포함한다.
                Some(Excluded::NeedsConfirm) => callable.push(c),
                Some(excluded) => {
                    // 호출하지 않은 차단 후보도 측정 기록에 남긴다.
                    if let Err(re) = record_routing_attempt(
                        db,
                        &ctx,
                        Some(c),
                        params.specialty,
                        "blocked",
                        0,
                        params.mock,
                        None,
                    ) {
                        return Err(crate::error::internal(format!(
                            "라우팅 기록 저장에 실패해 중단했습니다. ({re})"
                        )));
                    }
                    attempts.push(attempt_with_code(
                        c,
                        "blocked",
                        excluded.message(c.def.name),
                        excluded.error_code(),
                        0,
                    ));
                }
            }
        }
        // 후보 합산 상한(MAX_COMPARE_CANDIDATES)을 넘는 후보는 호출하지 않는다.
        if callable.len() > MAX_COMPARE_CANDIDATES {
            for c in callable.drain(MAX_COMPARE_CANDIDATES..) {
                if let Err(re) = record_routing_attempt(
                    db,
                    &ctx,
                    Some(c),
                    params.specialty,
                    "blocked",
                    0,
                    params.mock,
                    None,
                ) {
                    return Err(crate::error::internal(format!(
                        "라우팅 기록 저장에 실패해 중단했습니다. ({re})"
                    )));
                }
                attempts.push(attempt(
                    c,
                    "blocked",
                    format!(
                        "동시 비교 후보 합산 상한({MAX_COMPARE_CANDIDATES}곳)을 넘어 호출하지 않았습니다."
                    ),
                    0,
                ));
            }
        }
        let outcomes: Vec<AttemptOutcome> = std::thread::scope(|scope| {
            let handles: Vec<_> = callable
                .iter()
                .map(|c| (*c, scope.spawn(|| run_one(db, c, params, &ctx, caller))))
                .collect();
            handles
                .into_iter()
                .map(|(c, h)| match h.join() {
                    Ok(outcome) => outcome,
                    // 패닉을 조용히 버리지 않고 실패로 보고한다(fail-closed).
                    Err(_) => AttemptOutcome {
                        attempt: attempt_with_code(
                            c,
                            "failed",
                            err(
                                "INTERNAL",
                                "호출 작업이 중단됐습니다. 한도가 쓰였을 수 있어 자동 재시도하지 않습니다.",
                            ),
                            Some("INTERNAL"),
                            0,
                        ),
                        answer: None,
                        terminal: true,
            ambiguous: false,
                    },
                })
                .collect()
        });
        for outcome in outcomes {
            attempts.push(outcome.attempt);
            if let Some(answer) = outcome.answer {
                answers.push(answer);
            }
        }
    } else {
        // auto (기본): 후보 선택은 스트리밍과 공유한다.
        let eligible = match eligible_auto(&ranked, params.confirm) {
            Ok(eligible) => eligible,
            Err(e) => {
                if let Err(re) = record_blocked_question(db) {
                    return Err(crate::error::internal(format!(
                        "라우팅 기록 저장에 실패해 중단했습니다. ({re})"
                    )));
                }
                return Err(e);
            }
        };
        let eligible: Vec<&Candidate> = eligible.into_iter().take(MAX_AUTO_CANDIDATES).collect();
        let total = eligible.len();
        for (index, candidate) in eligible.into_iter().enumerate() {
            let mut outcome = run_one(db, candidate, params, &ctx, caller);
            let succeeded = outcome.answer.is_some();
            let terminal = outcome.terminal;
            // 모호 실패 뒤 실제로 다음 후보로 전환할 때만 중복 소모를
            // 고지한다(BD2). 마지막 후보에서는 전환이 없어 붙이지 않는다.
            if outcome.ambiguous && !succeeded && !terminal && index + 1 < total {
                outcome.attempt.message =
                    format!("{} {}", outcome.attempt.message, AMBIGUOUS_FAILOVER_NOTICE);
            }
            attempts.push(outcome.attempt);
            if let Some(answer) = outcome.answer {
                answers.push(answer);
            }
            if succeeded || terminal {
                break;
            }
        }
    }

    Ok(ChatResult {
        specialty: params.specialty.to_string(),
        label: params.label.to_string(),
        tags: params.tags.clone(),
        attempts,
        answers,
    })
}
