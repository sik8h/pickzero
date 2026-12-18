use super::*;
use crate::providers::find;

fn candidate(id: &str, excluded: Option<Excluded>) -> Candidate {
    let def = find(id).unwrap();
    Candidate::new(
        def,
        def.base_url.to_string(),
        def.model.to_string(),
        true,
        Some("key1".to_string()),
        0,
        excluded,
        QuotaLimits::default(),
    )
}

fn params<'a>(mode: &'a str, confirm: bool) -> ExecuteParams<'a> {
    ExecuteParams {
        request_id: "req-test",
        confidence: Some(0.77),
        prompt: "질문",
        messages: &[],
        key_resolver: None,
        history_prompt: "질문",
        specialty: "general",
        label: "일반 대화",
        tags: Vec::new(),
        mode,
        confirm,
        mock: false,
        save_body: false,
    }
}

#[test]
fn rank_prefers_strength_and_connected() {
    let mut groq = candidate("groq", None);
    groq.connected = false;
    let ranked = rank(
        vec![candidate("custom", None), groq, candidate("gemini", None)],
        "research:fact",
        &[],
        true,
    );
    assert_eq!(ranked[0].def.id, "gemini");
}

#[test]
fn rank_uses_skill_scores_with_strength_fallback() {
    // skillScores가 있으면 분야 점수를 우선한다: 강점표에서 뒤지는
    // custom에 최고점을 주면 1위가 된다.
    let mut custom = candidate("custom", None);
    custom
        .skill_scores
        .insert("research:fact".to_string(), 10.0);
    let mut gemini = candidate("gemini", None);
    gemini.skill_scores.insert("research:fact".to_string(), 1.0);
    let ranked = rank(vec![gemini, custom], "research:fact", &[], true);
    assert_eq!(ranked[0].def.id, "custom");
    // 해당 분야 점수가 없으면 기존 강점표로 폴백한다.
    let ranked = rank(
        vec![candidate("custom", None), candidate("gemini", None)],
        "research:fact",
        &[],
        true,
    );
    assert_eq!(ranked[0].def.id, "gemini");
}

#[test]
fn missing_key_blocks_before_reserve_without_call() {
    // DB 연결 표시와 달리 키 저장소에 키가 없으면 호출·예약 없이 차단.
    let db = Db::open_in_memory().unwrap();
    let called = std::sync::atomic::AtomicBool::new(false);
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        called.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok("답변".to_string())
    };
    let resolver = |_provider: &str| -> Result<Option<String>, String> { Ok(None) };
    let mut p = params("auto", false);
    p.key_resolver = Some(&resolver);
    let result = execute(&db, vec![candidate("groq", None)], &p, &caller).unwrap();
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts[0].status, "blocked");
    assert!(
        result.attempts[0].message.contains("NOT_CONNECTED:"),
        "{}",
        result.attempts[0].message
    );
    assert_eq!(db.today_count("groq").unwrap(), 0);
}

#[test]
fn key_resolver_reads_only_attempted_provider() {
    // 키 원문은 실제 시도하는 업체만 읽는다(후보 전체 선읽기 금지).
    let db = Db::open_in_memory().unwrap();
    let read = std::sync::Mutex::new(Vec::new());
    let resolver = |provider: &str| -> Result<Option<String>, String> {
        read.lock().unwrap().push(provider.to_string());
        Ok(Some("k".to_string()))
    };
    let caller = |_c: &Candidate, _m: &[ChatMessage], k: Option<&str>| {
        assert_eq!(k, Some("k"));
        Ok("답변".to_string())
    };
    let mut p = params("auto", false);
    p.key_resolver = Some(&resolver);
    let result = execute(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &p,
        &caller,
    )
    .unwrap();
    assert_eq!(result.answers.len(), 1);
    assert_eq!(*read.lock().unwrap(), vec!["groq".to_string()]);
}

#[test]
fn auto_fails_over_and_sets_cooldown_on_429() {
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<String, CallError> {
            if c.def.id == "groq" {
                Err(http_error("Groq", 429, "{}", None))
            } else {
                Ok("답변".to_string())
            }
        };
    let result = execute(&db, ranked, &params("auto", false), &caller).unwrap();
    assert_eq!(result.attempts.len(), 2);
    assert_eq!(result.attempts[0].status, "failed");
    assert_eq!(result.answers.len(), 1);
    assert_eq!(result.answers[0].provider, "gemini");
    assert!(db.provider_state("groq").unwrap().cooldown_until.is_some());
    assert_eq!(db.today_count("groq").unwrap(), 1);
    assert_eq!(db.today_count("gemini").unwrap(), 1);
}

#[test]
fn routing_log_records_full_measurement_on_failover() {
    // 실패→성공 전환: 두 시도 모두 확신도 실제값·후보 전체 순서·
    // 점수·모델·상태를 남기고 chosen은 성공 행에만 있다.
    let db = Db::open_in_memory().unwrap();
    let mut groq = candidate("groq", None);
    groq.score = 101.5;
    let mut gemini = candidate("gemini", None);
    gemini.score = 98.0;
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<String, CallError> {
            if c.def.id == "groq" {
                Err(http_error("Groq", 429, "{}", None))
            } else {
                Ok("답변".to_string())
            }
        };
    let result = execute(&db, vec![groq, gemini], &params("auto", false), &caller).unwrap();
    assert_eq!(result.answers.len(), 1);
    let rows = db.routing_rows_for_test();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["request_id"], "req-test");
    assert_eq!(rows[1]["request_id"], "req-test", "같은 질문 공유");
    assert_eq!(rows[0]["confidence"], 0.77);
    assert_eq!(rows[0]["candidates_json"], r#"["groq","gemini"]"#);
    assert_eq!(rows[0]["provider"], "groq");
    assert_eq!(rows[0]["score"], 101.5);
    assert_eq!(rows[0]["status"], "failed");
    assert!(rows[0]["chosen_provider"].is_null(), "chosen은 성공 시만");
    assert_eq!(rows[0]["http_status"], 429);
    assert_eq!(rows[1]["provider"], "gemini");
    assert_eq!(rows[1]["status"], "success");
    assert_eq!(rows[1]["chosen_provider"], "gemini");
    let stats = db.routing_stats(0).unwrap();
    assert_eq!((stats.questions, stats.questions_today), (1, 1));
    assert_eq!(stats.by_status.len(), 2);
}

#[test]
fn auto_disables_on_402_and_401() {
    for status in [402u16, 401, 403] {
        let db = Db::open_in_memory().unwrap();
        let ranked = vec![candidate("groq", None), candidate("gemini", None)];
        let caller = move |c: &Candidate,
                           _m: &[ChatMessage],
                           _k: Option<&str>|
              -> Result<String, CallError> {
            if c.def.id == "groq" {
                Err(http_error("Groq", status, "{}", None))
            } else {
                Ok("답변".to_string())
            }
        };
        let result = execute(&db, ranked, &params("auto", false), &caller).unwrap();
        assert_eq!(result.answers.len(), 1, "status={status}");
        assert!(
            db.provider_state("groq").unwrap().disabled_reason.is_some(),
            "status={status}"
        );
    }
}

#[test]
fn auto_tries_at_most_four_candidates() {
    let db = Db::open_in_memory().unwrap();
    let ranked: Vec<Candidate> = ["gemini", "groq", "openrouter", "nvidia", "sambanova", "glm"]
        .iter()
        .map(|id| candidate(id, None))
        .collect();
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<String, CallError> {
            Err(CallError::new(Some(500), "PROVIDER_ERROR", "오류"))
        };
    let result = execute(&db, ranked, &params("auto", false), &caller).unwrap();
    assert_eq!(result.attempts.len(), MAX_AUTO_CANDIDATES);
    assert!(result.answers.is_empty());
}

#[test]
fn conditional_excluded_from_auto_but_manual_compare_kept() {
    // 0.5.2: cerebras/custom은 confirm이 있어도 자동 전환 후보에서 제외한다.
    let db = Db::open_in_memory().unwrap();
    for confirm in [false, true] {
        let ranked = vec![
            candidate("cerebras", Some(Excluded::NeedsConfirm)),
            candidate("custom", Some(Excluded::NeedsConfirm)),
        ];
        let called = std::sync::atomic::AtomicBool::new(false);
        let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok("답변".to_string())
        };
        let e = execute(&db, ranked, &params("auto", confirm), &caller).unwrap_err();
        assert!(e.starts_with("NOT_CONNECTED:"), "{e}");
        assert!(e.contains("자동 전환 후보에서 제외"), "{e}");
        assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    }
    // 다른 후보가 있으면 조건부는 건너뛰고 그 후보만 쓴다.
    let ranked = vec![
        candidate("cerebras", Some(Excluded::NeedsConfirm)),
        candidate("groq", None),
    ];
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| Ok(format!("{} 답변", c.def.id));
    let result = execute(&db, ranked, &params("auto", true), &caller).unwrap();
    assert_eq!(result.answers.len(), 1);
    assert_eq!(result.answers[0].provider, "groq");
    // 수동 선택(동시 비교, confirm 필수)에서는 조건부도 포함한다.
    let ranked = vec![candidate("cerebras", Some(Excluded::NeedsConfirm))];
    let e = execute(&db, ranked, &params("compare", false), &caller).unwrap_err();
    assert!(e.starts_with("CONFIRM_REQUIRED:"), "{e}");
    let ranked = vec![candidate("cerebras", Some(Excluded::NeedsConfirm))];
    let result = execute(&db, ranked, &params("compare", true), &caller).unwrap();
    assert_eq!(result.answers.len(), 1);
    assert_eq!(result.answers[0].provider, "cerebras");
}

#[test]
fn compare_requires_confirm_and_calls_all_connected() {
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| Ok("답변".to_string());
    let e = execute(&db, ranked, &params("compare", false), &caller).unwrap_err();
    assert!(e.starts_with("CONFIRM_REQUIRED:"), "{e}");
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let result = execute(&db, ranked, &params("compare", true), &caller).unwrap();
    assert_eq!(result.answers.len(), 2);
}

#[test]
fn mock_does_not_consume_quota_or_change_state() {
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![candidate("groq", None)];
    let mut p = params("auto", false);
    p.mock = true;
    let result = execute(&db, ranked, &p, &mock_call).unwrap();
    assert_eq!(result.answers.len(), 1);
    assert!(result.answers[0].text.contains("모의 답변"));
    assert_eq!(db.today_count("groq").unwrap(), 0);
    // 본문 기본 미저장: history preview는 메타만
    let history = db.history_list(10).unwrap();
    assert_eq!(history.len(), 1);
    assert!(!history[0].preview.contains("질문"));
}

#[test]
fn request_body_sets_max_tokens_4096() {
    for executor in [Executor::OpenAiCompat, Executor::CohereChat] {
        let body = request_body(
            executor,
            "m",
            &[
                ChatMessage::user("첫 질문"),
                ChatMessage::assistant("답"),
                ChatMessage::user("둘째 질문"),
            ],
        );
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["model"], "m");
        // 세션 맥락은 role 배열 그대로 전송된다.
        assert_eq!(body["messages"].as_array().unwrap().len(), 3);
        assert_eq!(body["messages"][1]["role"], "assistant");
        assert_eq!(body["messages"][2]["content"], "둘째 질문");
    }
}

#[test]
fn error_message_redacts_key_and_limits_200() {
    let key = "sk-secret-1234567890";
    let body = format!(
        "{{\"error\":{{\"message\":\"bad key {key} {} {key}\"}}}}",
        "x".repeat(300)
    );
    let detail = extract_error_message(&body, Some(key));
    assert!(!detail.contains(key), "{detail}");
    assert!(detail.contains("[키 제거]"), "{detail}");
    assert!(detail.chars().count() <= 200, "{}", detail.chars().count());
    let err = http_error("Groq", 401, &body, Some(key));
    assert!(!err.message.contains(key), "{}", err.message);
}

#[test]
fn usage_record_failure_blocks_call() {
    // I5: usage 기록 실패 시 호출 자체를 만들지 않는다.
    let db = Db::open_in_memory().unwrap();
    db.break_usage_for_test();
    let called = std::sync::atomic::AtomicBool::new(false);
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<String, CallError> {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok("답변".to_string())
        };
    let ranked = vec![candidate("groq", None)];
    let result = execute(&db, ranked, &params("auto", false), &caller).unwrap();
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts[0].status, "blocked");
}

#[test]
fn guard_rechecked_at_call_time() {
    // 후보 생성 뒤 주소가 공식 호스트가 아니게 바뀌어도 호출 직전에 막힌다(C1).
    let db = Db::open_in_memory().unwrap();
    let mut c = candidate("groq", None);
    c.base_url = "https://evil.example.com/v1".to_string();
    let called = std::sync::atomic::AtomicBool::new(false);
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<String, CallError> {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok("답변".to_string())
        };
    let result = execute(&db, vec![c], &params("auto", false), &caller).unwrap();
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(result.attempts[0].status, "blocked");
    assert_eq!(db.today_count("groq").unwrap(), 0);
}

#[test]
fn parses_openai_and_cohere_answers() {
    let openai = r#"{"choices":[{"message":{"content":"안녕"}}]}"#;
    assert_eq!(
        parse_answer(Executor::OpenAiCompat, openai).as_deref(),
        Some("안녕")
    );
    let cohere = r#"{"message":{"content":[{"type":"text","text":"안녕"},{"type":"text","text":"하세요"}]}}"#;
    assert_eq!(
        parse_answer(Executor::CohereChat, cohere).as_deref(),
        Some("안녕하세요")
    );
    assert_eq!(parse_answer(Executor::OpenAiCompat, "{}"), None);
}

#[test]
fn quota_precheck_blocks_rpm_without_call() {
    // rpm 한도 1: 최근 60초 사용 1건이 있으면 호출 없이 차단·전환한다.
    let db = Db::open_in_memory().unwrap();
    let id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    db.usage_finish(id, "succeeded", Some(200), 1, Some(20))
        .unwrap();
    let mut groq = candidate("groq", None);
    groq.limits = QuotaLimits {
        rpm: Some(1),
        ..QuotaLimits::default()
    };
    let called = std::sync::atomic::AtomicBool::new(false);
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<String, CallError> {
            if c.def.id == "groq" {
                called.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            Ok("답변".to_string())
        };
    let result = execute(
        &db,
        vec![groq, candidate("gemini", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(result.attempts[0].status, "blocked");
    assert!(
        result.attempts[0].message.starts_with("QUOTA_EXCEEDED:"),
        "{}",
        result.attempts[0].message
    );
    assert_eq!(result.answers[0].provider, "gemini");
}

#[test]
fn record_failure_is_not_disguised_as_success() {
    // history 기록 실패: 답변을 받아도 성공 처리·전환 없이 실패로 보고한다.
    let db = Db::open_in_memory().unwrap();
    db.break_history_for_test();
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| Ok("답변".to_string());
    let result = execute(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts.len(), 1, "전환 금지(terminal)");
    assert_eq!(result.attempts[0].status, "failed");
    assert!(
        result.attempts[0].message.starts_with("INTERNAL:"),
        "{}",
        result.attempts[0].message
    );
}

#[test]
fn transition_record_failure_stops_failover() {
    // 402 상태전이 기록 실패: 다음 후보를 부르지 않고 중단한다.
    let db = Db::open_in_memory().unwrap();
    db.break_provider_state_for_test();
    let gemini_called = std::sync::atomic::AtomicBool::new(false);
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<String, CallError> {
            if c.def.id == "gemini" {
                gemini_called.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok("답변".to_string())
            } else {
                Err(http_error("Groq", 402, "{}", None))
            }
        };
    let result = execute(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    assert!(!gemini_called.load(std::sync::atomic::Ordering::SeqCst));
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts.len(), 1);
    assert!(
        result.attempts[0].message.contains("INTERNAL:"),
        "{}",
        result.attempts[0].message
    );
}

fn stream_params(mock: bool) -> StreamParams {
    StreamParams {
        request_id: "test-1".to_string(),
        confidence: Some(0.77),
        candidates: vec!["groq".to_string(), "gemini".to_string()],
        prompt: "질문".to_string(),
        messages: Vec::new(),
        history_prompt: "질문".to_string(),
        specialty: "general".to_string(),
        label: "일반 대화".to_string(),
        mock,
        save_body: false,
        key_resolver: None,
        on_outcome: None,
    }
}

#[test]
fn stream_mock_emits_attempt_delta_done() {
    let db = Db::open_in_memory().unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    execute_stream(
        &db,
        vec![candidate("groq", None)],
        &stream_params(true),
        &CancelToken::new(),
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
    );
    let events = events.lock().unwrap();
    assert_eq!(events.first().unwrap().event_type, "attempt");
    assert_eq!(events.last().unwrap().event_type, "done");
    let text: String = events
        .iter()
        .filter(|e| e.event_type == "delta")
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(text.contains("모의 답변"), "{text}");
    assert!(events.iter().all(|e| e.request_id == "test-1"));
    // 모의 스트림은 한도를 쓰지 않는다.
    assert_eq!(db.today_count("groq").unwrap(), 0);
}

#[test]
fn stream_partial_failure_does_not_fail_over() {
    // 부분 delta 수신 후 실패하면 다음 후보를 부르지 않는다(중복 한도 방지).
    let db = Db::open_in_memory().unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let second_called = std::sync::atomic::AtomicBool::new(false);
    let caller = |c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  on_delta: &mut dyn FnMut(&str),
                  received: &mut String|
     -> Result<bool, CallError> {
        if c.def.id == "gemini" {
            second_called.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(false);
        }
        received.push_str("부분");
        on_delta("부분");
        Err(CallError::new(None, "NETWORK", "연결 끊김"))
    };
    execute_stream_impl(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &stream_params(false),
        &CancelToken::new(),
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
        &caller,
    );
    assert!(!second_called.load(std::sync::atomic::Ordering::SeqCst));
    let events = events.lock().unwrap();
    let last = events.last().unwrap();
    assert_eq!(last.event_type, "error");
    assert!(
        last.message
            .as_deref()
            .unwrap_or("")
            .starts_with("NETWORK:"),
        "{:?}",
        last.message
    );
}

#[test]
fn stream_failure_before_delta_fails_over() {
    let db = Db::open_in_memory().unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let caller = |c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  on_delta: &mut dyn FnMut(&str),
                  received: &mut String|
     -> Result<bool, CallError> {
        if c.def.id == "groq" {
            Err(http_error("Groq", 429, "{}", None))
        } else {
            received.push_str("답변");
            on_delta("답변");
            Ok(false)
        }
    };
    execute_stream_impl(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &stream_params(false),
        &CancelToken::new(),
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
        &caller,
    );
    let events = events.lock().unwrap();
    assert_eq!(events.last().unwrap().event_type, "done");
    // 429 쿨다운 상태전이가 기록됐다.
    assert!(db.provider_state("groq").unwrap().cooldown_until.is_some());
}

#[test]
fn stream_cancelled_before_start() {
    let db = Db::open_in_memory().unwrap();
    let token = CancelToken::new();
    token.cancel();
    let events = std::sync::Mutex::new(Vec::new());
    execute_stream(
        &db,
        vec![candidate("groq", None)],
        &stream_params(true),
        &token,
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
    );
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "error");
    assert!(
        events[0]
            .message
            .as_deref()
            .unwrap_or("")
            .starts_with("CANCELLED:"),
        "{:?}",
        events[0].message
    );
    assert_eq!(db.today_count("groq").unwrap(), 0);
}
#[test]
fn concurrent_requests_do_not_both_pass_rpm_limit() {
    // 경합: rpm=1인 업체에 동시 2요청이면 예약 원자화로 1건만 호출된다.
    let db = Arc::new(Db::open_in_memory().unwrap());
    let make = || {
        let mut c = candidate("groq", None);
        c.limits = QuotaLimits {
            rpm: Some(1),
            ..QuotaLimits::default()
        };
        c
    };
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<String, CallError> {
            std::thread::sleep(Duration::from_millis(80));
            Ok("답변".to_string())
        };
    let results: Vec<ChatResult> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let db = Arc::clone(&db);
                let caller = &caller;
                scope.spawn(move || {
                    execute(&db, vec![make()], &params("auto", false), caller).unwrap()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let answers: usize = results.iter().map(|r| r.answers.len()).sum();
    assert_eq!(answers, 1, "동시 경합에서 1건만 통과해야 함: {results:?}");
    assert_eq!(db.today_count("groq").unwrap(), 1);
    // 예약 토큰은 finish에서 입력+출력으로 조정됐다(입력 2 + 출력 2).
    let events = db.usage_events("groq", 0).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].tokens, 4);
}

#[test]
fn stream_emit_failure_cancels_without_call() {
    // emit 실패(fail-closed): attempt 전송 실패 시 업체를 부르지 않는다.
    let db = Db::open_in_memory().unwrap();
    let token = CancelToken::new();
    execute_stream(
        &db,
        vec![candidate("groq", None)],
        &stream_params(false),
        &token,
        |_payload| false,
    );
    assert!(token.is_cancelled());
    // 예약 1건은 취소로 기록되고, 답변 성공 기록은 없다.
    let history = db.history_list(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, "failed");
}

#[test]
fn stream_terminal_error_does_not_fail_over_even_without_delta() {
    // 부분수신(EOF) terminal 오류는 delta가 없어도 전환 금지.
    let db = Db::open_in_memory().unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let second_called = std::sync::atomic::AtomicBool::new(false);
    let caller = |c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  _on_delta: &mut dyn FnMut(&str),
                  _received: &mut String|
     -> Result<bool, CallError> {
        if c.def.id == "gemini" {
            second_called.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(false);
        }
        Err(CallError::terminal(None, "PARTIAL_RESPONSE", "도중 끊김"))
    };
    execute_stream_impl(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &stream_params(false),
        &CancelToken::new(),
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
        &caller,
    );
    assert!(!second_called.load(std::sync::atomic::Ordering::SeqCst));
    let events = events.lock().unwrap();
    assert_eq!(events.last().unwrap().event_type, "error");
}

#[test]
fn sse_error_status_maps_to_transition() {
    // SSE error code 429/402/401/403은 HTTP 오류와 같은 상태전이를 탄다.
    for (status, expect_disabled) in [(429u16, false), (402, true), (401, true), (403, true)] {
        let db = Db::open_in_memory().unwrap();
        let mut c = candidate("cloudflare", None);
        c.cooldown_secs = 30;
        let error = sse_call_error(
            &c,
            SseError {
                message: "오류".to_string(),
                status: Some(status),
                terminal: false,
            },
            None,
        );
        assert_eq!(error.http_status, Some(status));
        apply_transition(&db, "cloudflare", &error, c.cooldown_secs).unwrap();
        let state = db.provider_state("cloudflare").unwrap();
        if expect_disabled {
            assert!(state.disabled_reason.is_some(), "status={status}");
        } else {
            assert!(state.cooldown_until.is_some(), "status={status}");
            assert!(error.message.contains("30초"), "{}", error.message);
        }
    }
}
