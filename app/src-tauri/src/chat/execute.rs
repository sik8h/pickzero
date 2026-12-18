//! 후보 실행 코어: 호출 전 준비(prepare_attempt)와 일반(auto)/비교(compare) 실행.
//! 스트리밍(stream_exec)과 업체 테스트(service)도 같은 준비·기록 코어를 쓴다.

use super::*;

struct AttemptOutcome {
    attempt: Attempt,
    answer: Option<Answer>,
    /// true면 다음 후보로 전환하지 않는다(기록 실패·부분수신 등 중복 한도 방지).
    terminal: bool,
}

/// 시도 결과 표시 1건(일반/비교 공용 생성 지점).
pub(super) fn attempt(
    candidate: &Candidate,
    status: &str,
    message: String,
    latency_ms: i64,
) -> Attempt {
    Attempt {
        provider: candidate.def.id.to_string(),
        name: candidate.def.name.to_string(),
        model: candidate.model.clone(),
        status: status.to_string(),
        message,
        latency_ms,
    }
}

fn answer(candidate: &Candidate, text: String, latency_ms: i64) -> Answer {
    Answer {
        provider: candidate.def.id.to_string(),
        name: candidate.def.name.to_string(),
        model: candidate.model.clone(),
        text,
        latency_ms,
    }
}

fn blocked_outcome(candidate: &Candidate, message: String, terminal: bool) -> AttemptOutcome {
    AttemptOutcome {
        attempt: attempt(candidate, "blocked", message, 0),
        answer: None,
        terminal,
    }
}

/// 호출 전 비용가드 검사 방식. 일반/비교/스트리밍은 모델·호스트만
/// 다시 보고(check_model), 업체 테스트는 조건부 confirm까지 본다.
#[derive(Clone, Copy)]
pub(crate) enum GuardCheck {
    Model,
    Call { confirm: bool },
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
    pub guard: GuardCheck,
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
        Ok(Some(key)) if !key.trim().is_empty() => Ok(Some(key)),
        Ok(_) if candidate.def.local => Ok(None),
        Ok(_) => Err((
            match wording {
                KeyWording::Standard => format!(
                    "NOT_CONNECTED:{}의 키를 키 저장소에서 찾지 못해 호출하지 않았습니다. 업체 화면에서 키를 다시 등록해 주세요.",
                    candidate.def.name
                ),
                KeyWording::ProviderTest => format!(
                    "NOT_CONNECTED:{}의 키를 키 저장소에서 찾지 못했습니다. 업체 화면에서 키를 다시 등록해 주세요.",
                    candidate.def.name
                ),
            },
            true,
        )),
        Err(e) => Err(match wording {
            KeyWording::Standard => (
                format!(
                    "INTERNAL:{}의 키를 읽지 못해 호출하지 않았습니다. ({e})",
                    candidate.def.name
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
                message: format!("INTERNAL:라우팅 기록 저장에 실패해 중단했습니다. ({re})"),
                terminal: true,
                record_error: Some(re),
                stage,
            },
        }
    };
    // 1) 호출 직전 비용가드 재검사(C1): 저장 이후 주소·모델이 바뀌어도 막는다.
    let guard_result = match options.guard {
        GuardCheck::Model => {
            guard::check_model(candidate.def, &candidate.base_url, &candidate.model)
        }
        GuardCheck::Call { confirm } => guard::check_call(
            candidate.def,
            &candidate.base_url,
            &candidate.model,
            confirm,
        ),
    };
    if let Err(e) = guard_result {
        on_blocked_attempt(&e);
        return Err(record_blocked(BlockedStage::Guard, e));
    }
    // 2) 키 원문은 호출 직전에 이 업체만 읽는다(후보에는 들고 다니지 않음).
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
    // 3) 사전검사+예약(pending) 원자화: 차단이면 호출 없이 다음 후보,
    //    기록 실패면 fail-closed 중단. 예약 토큰은 finish에서 조정한다.
    let input_tokens = quota::estimate_tokens(estimate_text) as i64;
    match reserve_usage(db, candidate, estimate_text, options.purpose, mock) {
        Ok((usage_id, warn80)) => Ok(PreparedAttempt {
            api_key,
            usage_id,
            warn80,
            input_tokens,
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
    // 토큰 추정·한도 사전검사는 맥락 포함 전체 전송분 기준이다.
    let estimate_text = messages_text(messages);
    let prepared = match prepare_attempt(
        db,
        candidate,
        ctx,
        specialty,
        &estimate_text,
        mock,
        params.key_resolver,
        &PrepareOptions {
            purpose: "chat",
            guard: GuardCheck::Model,
            key_wording: KeyWording::Standard,
            strict_terminal_record: true,
        },
        &mut |_| {},
    ) {
        Ok(prepared) => prepared,
        Err(blocked) => return blocked_outcome(candidate, blocked.message, blocked.terminal),
    };
    let started = Instant::now();
    let result = caller(candidate, messages, prepared.api_key.as_deref());
    let latency_ms = started.elapsed().as_millis() as i64;
    let preview = format!("{label} · {} · {}", candidate.def.name, candidate.model);
    match result {
        Ok(text) => {
            let body = save_body.then(|| format!("{}\n---\n{text}", params.history_prompt));
            let errors = record_outcome(
                db,
                candidate,
                &RecordParams {
                    ctx,
                    usage_id: prepared.usage_id,
                    usage_status: if mock { "mock" } else { "succeeded" },
                    http_status: Some(200),
                    latency_ms,
                    tokens_est: Some(prepared.input_tokens + quota::estimate_tokens(&text) as i64),
                    kind: "success",
                    mock,
                    health: if mock {
                        HealthAction::None
                    } else {
                        HealthAction::ClearCooldown
                    },
                    transition: None,
                    specialty,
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
                    attempt: attempt(
                        candidate,
                        "failed",
                        format!(
                            "INTERNAL:답변을 받았으나 {}해 성공으로 처리하지 않았습니다. 중복 한도를 막기 위해 다른 AI로 전환하지 않습니다.",
                            errors.join(", ")
                        ),
                        latency_ms,
                    ),
                    answer: None,
                    terminal: true,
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
                answer: Some(answer(candidate, text, latency_ms)),
                terminal: false,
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
                    // 예약(입력+4096)을 실제 소모 추정(입력만)으로 조정한다.
                    tokens_est: Some(prepared.input_tokens),
                    kind: "failed",
                    mock,
                    health: HealthAction::None,
                    transition: if mock { None } else { Some(&error) },
                    specialty,
                    history: Some(HistoryRecord {
                        status: "failed",
                        preview: &preview,
                        body: body.as_deref(),
                    }),
                },
            );
            let (message, terminal) = if errors.is_empty() {
                (error.message.clone(), error.terminal)
            } else {
                (
                    format!(
                        "{} (INTERNAL:{}해 후속 호출을 중단했습니다)",
                        error.message,
                        errors.join(", ")
                    ),
                    true,
                )
            };
            AttemptOutcome {
                attempt: attempt(candidate, "failed", message, latency_ms),
                answer: None,
                terminal,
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
                "업체 정보(매니페스트) 검증 실패로 안전 폴백 중이라 조건부 업체를 차단했습니다. 앱을 다시 시작해 주세요.",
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
            "지금 쓸 수 있는 연결된 AI가 없습니다. 키 등록·한도·쿨다운 상태를 확인해 주세요.",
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
                    attempts.push(attempt(c, "blocked", excluded.message(c.def.name), 0));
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
                        attempt: Attempt {
                            provider: c.def.id.to_string(),
                            name: c.def.name.to_string(),
                            model: c.model.clone(),
                            status: "failed".to_string(),
                            message:
                                "INTERNAL:호출 작업이 중단됐습니다. 한도가 쓰였을 수 있어 자동 재시도하지 않습니다."
                                    .to_string(),
                            latency_ms: 0,
                        },
                        answer: None,
                        terminal: true,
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
        for candidate in eligible.into_iter().take(MAX_AUTO_CANDIDATES) {
            let outcome = run_one(db, candidate, params, &ctx, caller);
            let succeeded = outcome.answer.is_some();
            let terminal = outcome.terminal;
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
