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
        confirmed_providers: None,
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
        cancel_token: None,
    }
}

#[test]
fn attempt_unregistered_error_code_demoted_to_internal() {
    // DI2: 명시 error_code·코드 모양 접두사가 미등록이면 err()와
    // 같은 규칙으로 INTERNAL 강등한다. 등록 코드·코드 없는
    // 차단·성공은 그대로다.
    let c = candidate("groq", None);
    let typo = format!("QUOTA_{}", "EXCEED");
    let a = super::execute::attempt_with_code(&c, "failed", "실패".to_string(), Some(&typo), 0);
    assert_eq!(a.error_code.as_deref(), Some("INTERNAL"));
    let a = super::execute::attempt_with_code(&c, "failed", format!("{typo}:한도"), None, 0);
    assert_eq!(a.error_code.as_deref(), Some("INTERNAL"));
    let a =
        super::execute::attempt_with_code(&c, "failed", "QUOTA_EXCEEDED:한도".to_string(), None, 0);
    assert_eq!(a.error_code.as_deref(), Some("QUOTA_EXCEEDED"));
    let a = super::execute::attempt_with_code(
        &c,
        "blocked",
        "호출하지 않았습니다.".to_string(),
        None,
        0,
    );
    assert_eq!(a.error_code, None);
    let a = super::execute::attempt_with_code(&c, "success", "답변 완료".to_string(), None, 0);
    assert_eq!(a.error_code, None);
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
        Ok(CallOutcome::text("답변"))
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
    // 후보 스냅샷과 DB 메타·키 last4가 일치하는 실제 경로 상태로 둔다.
    let groq = candidate("groq", None);
    db.save_key_meta(
        "groq",
        &groq.base_url,
        &groq.model,
        groq.last4.as_deref(),
        false,
    )
    .unwrap();
    let read = std::sync::Mutex::new(Vec::new());
    let resolver = |provider: &str| -> Result<Option<String>, String> {
        read.lock().unwrap().push(provider.to_string());
        Ok(Some("test-key1".to_string()))
    };
    let caller = |_c: &Candidate, _m: &[ChatMessage], k: Option<&str>| {
        assert_eq!(k, Some("test-key1"));
        Ok(CallOutcome::text("답변"))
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
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "groq" {
                Err(http_error("Groq", 429, "{}", None))
            } else {
                Ok(CallOutcome::text("답변"))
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
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "groq" {
                Err(http_error("Groq", 429, "{}", None))
            } else {
                Ok(CallOutcome::text("답변"))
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
              -> Result<CallOutcome, CallError> {
            if c.def.id == "groq" {
                Err(http_error("Groq", status, "{}", None))
            } else {
                Ok(CallOutcome::text("답변"))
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
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            Err(CallError::new(Some(500), "PROVIDER_ERROR", "오류"))
        };
    let result = execute(&db, ranked, &params("auto", false), &caller).unwrap();
    assert_eq!(result.attempts.len(), MAX_AUTO_CANDIDATES);
    assert!(result.answers.is_empty());
}

#[test]
fn all_candidates_fail_attempts_keep_error_codes() {
    // AD2: 전 후보 실패 시 answers는 비고, attempt마다 오류 코드가
    // 남아 프론트가 최종 오류로 변환할 수 있어야 한다(코드 소실 금지).
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "groq" {
                Err(http_error("Groq", 429, "{}", None))
            } else {
                Err(http_error("Gemini", 401, "{}", None))
            }
        };
    let result = execute(&db, ranked, &params("auto", false), &caller).unwrap();
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts.len(), 2);
    assert_eq!(
        result.attempts[0].error_code.as_deref(),
        Some("QUOTA_EXCEEDED")
    );
    assert_eq!(
        result.attempts[1].error_code.as_deref(),
        Some("KEY_INVALID")
    );
    // 마지막 후보 문구에 전환 단정이 없어야 한다(맥락은 표시 쪽이 붙임).
    assert!(
        !result.attempts[1].message.contains("다음 후보"),
        "{}",
        result.attempts[1].message
    );
    // 비교 전부 실패도 같은 규약이다.
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let confirmed = vec!["groq".to_string(), "gemini".to_string()];
    let mut p = params("compare", true);
    p.confirmed_providers = Some(&confirmed);
    let result = execute(&db, ranked, &p, &caller).unwrap();
    assert!(result.answers.is_empty());
    assert!(result
        .attempts
        .iter()
        .all(|a| a.error_code.is_some() && !a.message.contains("다음 후보")));
}

#[test]
fn stream_last_candidate_failure_has_no_next_candidate_wording() {
    // AD2: 단독 후보 스트림 실패는 attempt·error 어디에도
    // "다음 후보로 넘어갑니다"가 없어야 한다.
    let db = Db::open_in_memory().unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let caller = |_c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  _on_delta: &mut dyn FnMut(&str),
                  _received: &mut String,
                  _usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        Err(http_error("Groq", 429, "{}", None))
    };
    execute_stream_impl(
        &db,
        vec![candidate("groq", None)],
        &stream_params(false),
        &CancelToken::new(),
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
        &caller,
    );
    let events = events.lock().unwrap();
    assert_eq!(events.last().unwrap().event_type, "error");
    for e in events.iter() {
        let message = e.message.as_deref().unwrap_or("");
        assert!(!message.contains("다음 후보"), "{message}");
    }
    assert!(events
        .last()
        .unwrap()
        .message
        .as_deref()
        .unwrap_or("")
        .starts_with("QUOTA_EXCEEDED:"));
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
            Ok(CallOutcome::text("답변"))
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
    let caller = |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        Ok(CallOutcome::text(format!("{} 답변", c.def.id)))
    };
    let result = execute(&db, ranked, &params("auto", true), &caller).unwrap();
    assert_eq!(result.answers.len(), 1);
    assert_eq!(result.answers[0].provider, "groq");
    // 수동 선택(동시 비교, confirm 필수)에서는 조건부도 포함한다.
    let ranked = vec![candidate("cerebras", Some(Excluded::NeedsConfirm))];
    let e = execute(&db, ranked, &params("compare", false), &caller).unwrap_err();
    assert!(e.starts_with("CONFIRM_REQUIRED:"), "{e}");
    // DG2 결함1+EJ2 결함4: 확인 목록 미제출(None)이면 confirm=true여도
    // 조건부·비조건부 모두 차단한다(무고지 호출 금지).
    let ranked = vec![candidate("cerebras", Some(Excluded::NeedsConfirm))];
    let result = execute(&db, ranked, &params("compare", true), &caller).unwrap();
    assert_eq!(result.answers.len(), 0);
    assert_eq!(result.attempts.len(), 1);
    assert_eq!(result.attempts[0].status, "blocked");
    assert!(
        result.attempts[0]
            .message
            .contains("고지한 대상 목록이 있어야"),
        "{}",
        result.attempts[0].message
    );
    // 확인 목록에 고지된 조건부는 호출한다.
    let ranked = vec![candidate("cerebras", Some(Excluded::NeedsConfirm))];
    let confirmed = vec!["cerebras".to_string()];
    let mut p = params("compare", true);
    p.confirmed_providers = Some(&confirmed);
    let result = execute(&db, ranked, &p, &caller).unwrap();
    assert_eq!(result.answers.len(), 1);
    assert_eq!(result.answers[0].provider, "cerebras");
}

#[test]
fn compare_requires_confirm_and_calls_all_connected() {
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| Ok(CallOutcome::text("답변"));
    let e = execute(&db, ranked, &params("compare", false), &caller).unwrap_err();
    assert!(e.starts_with("CONFIRM_REQUIRED:"), "{e}");
    // EJ2 결함4: 확인 목록이 있으면 고지된 업체만 호출한다.
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let confirmed = vec!["groq".to_string(), "gemini".to_string()];
    let mut p = params("compare", true);
    p.confirmed_providers = Some(&confirmed);
    let result = execute(&db, ranked, &p, &caller).unwrap();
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
    let key = concat!("sk", "-secret-1234567890");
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
fn error_message_redacts_partial_key_email_account_and_query() {
    // AD2: 현재 키 정확 일치가 아니어도 부분 마스킹 키·이메일·계정ID·
    // URL 쿼리가 업체 원문에서 새지 않아야 한다.
    let body = r#"{"error":{"message":"key sk-...wxyz1234 for user@example.com account_id: 0123456789abcdef0123456789abcdef see https://api.example.com/v1?api_key=secretvalue123"}}"#;
    let detail = extract_error_message(body, Some(concat!("sk", "-currentkey000000")));
    for secret in [
        "wxyz1234",
        "user@example.com",
        "0123456789abcdef",
        "secretvalue123",
    ] {
        assert!(!detail.contains(secret), "{secret} in {detail}");
    }
}

#[test]
fn usage_record_failure_blocks_call() {
    // I5: usage 기록 실패 시 호출 자체를 만들지 않는다.
    let db = Db::open_in_memory().unwrap();
    db.break_usage_for_test();
    let called = std::sync::atomic::AtomicBool::new(false);
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(CallOutcome::text("답변"))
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
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(CallOutcome::text("답변"))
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
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "groq" {
                called.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(CallOutcome::text("답변"))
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
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| Ok(CallOutcome::text("답변"));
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
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "gemini" {
                gemini_called.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(CallOutcome::text("답변"))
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
    // EE2 결함2: 스트림 provider는 표시 이름이 아니라 업체 id다.
    assert!(events
        .iter()
        .filter_map(|e| e.provider.as_deref())
        .all(|provider| provider == "groq"));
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
                  received: &mut String,
                  _usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        if c.def.id == "gemini" {
            second_called.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(StreamCallOutcome {
                cancelled: false,
                sent: true,
                finish_reason: None,
            });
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
                  received: &mut String,
                  _usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        if c.def.id == "groq" {
            Err(http_error("Groq", 429, "{}", None))
        } else {
            received.push_str("답변");
            on_delta("답변");
            Ok(StreamCallOutcome {
                cancelled: false,
                sent: true,
                finish_reason: None,
            })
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
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            std::thread::sleep(Duration::from_millis(80));
            Ok(CallOutcome::text("답변"))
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
    // usage 실측이 없으면 출력 예약 4096을 환불하지 않는다.
    // 입력 추정(질문 2 + 메시지 오버헤드 8) + 예약 4096 = 4106.
    let events = db.usage_events("groq", 0).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].tokens, 4106);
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
    // 기록 상태도 실패가 아니라 cancelled로 구분된다(BS2+CA2).
    let history = db.history_list(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, "cancelled");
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
                  _received: &mut String,
                  _usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        if c.def.id == "gemini" {
            second_called.store(true, std::sync::atomic::Ordering::SeqCst);
            return Ok(StreamCallOutcome {
                cancelled: false,
                sent: true,
                finish_reason: None,
            });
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
                retry_after_secs: None,
                size_limit: false,
            },
            None,
            None,
        );
        assert_eq!(error.http_status, Some(status));
        apply_transition(&db, &c, &error).unwrap();
        let state = db.provider_state("cloudflare").unwrap();
        if expect_disabled {
            assert!(state.disabled_reason.is_some(), "status={status}");
        } else {
            assert!(state.cooldown_until.is_some(), "status={status}");
            assert!(error.message.contains("30초"), "{}", error.message);
        }
    }
}

#[test]
fn config_change_during_key_resolve_blocks_without_call() {
    // 키를 읽는 동안 주소·키가 바뀌면 새 키를 옛 주소로 보내지 않는다.
    let db = Db::open_in_memory().unwrap();
    let groq = candidate("groq", None);
    db.save_key_meta(
        "groq",
        &groq.base_url,
        &groq.model,
        groq.last4.as_deref(),
        false,
    )
    .unwrap();
    let called = std::sync::atomic::AtomicBool::new(false);
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        called.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(CallOutcome::text("답변"))
    };
    let resolver = |_provider: &str| -> Result<Option<String>, String> {
        // provider_set_key가 하는 변경을 흉내낸다(세대 증가+메타 교체).
        bump_provider_config_generation("groq");
        db.save_key_meta(
            "groq",
            "https://example.com/v1",
            "gpt-oss-120b",
            Some("9999"),
            false,
        )
        .unwrap();
        Ok(Some("new-key9999".to_string()))
    };
    let mut p = params("auto", false);
    p.key_resolver = Some(&resolver);
    let result = execute(&db, vec![groq], &p, &caller).unwrap();
    assert!(
        !called.load(std::sync::atomic::Ordering::SeqCst),
        "호출 0회"
    );
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts[0].status, "blocked");
    assert!(
        result.attempts[0].message.contains("NOT_CONNECTED:"),
        "{}",
        result.attempts[0].message
    );
    assert_eq!(db.today_count("groq").unwrap(), 0, "한도 예약 없음");
}

#[test]
fn old_error_after_config_change_does_not_disable_new_key() {
    // 호출 중 키가 재등록되면 옛 시도의 401이 새 키를 비활성화하지 않는다.
    let db = Db::open_in_memory().unwrap();
    let groq = candidate("groq", None);
    db.save_key_meta(
        "groq",
        &groq.base_url,
        &groq.model,
        groq.last4.as_deref(),
        false,
    )
    .unwrap();
    let resolver =
        |_provider: &str| -> Result<Option<String>, String> { Ok(Some("test-key1".to_string())) };
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        bump_provider_config_generation("groq");
        db.save_key_meta(
            "groq",
            "https://example.com/v1",
            "gpt-oss-120b",
            Some("9999"),
            false,
        )
        .unwrap();
        Err(http_error("Groq", 401, "{}", None))
    };
    let mut p = params("auto", false);
    p.key_resolver = Some(&resolver);
    let result = execute(&db, vec![groq], &p, &caller).unwrap();
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts[0].status, "failed");
    let state = db.provider_state("groq").unwrap();
    assert_eq!(state.last4.as_deref(), Some("9999"));
    assert!(
        state.disabled_reason.is_none(),
        "옛 오류가 새 키 상태를 바꾸면 안 됨: {:?}",
        state.disabled_reason
    );
    assert!(state.cooldown_until.is_none());
}

#[test]
fn answer_over_limit_is_terminal_without_failover() {
    // 상한+1 답변은 성공으로 기록하지 않고 다음 후보로도 전환하지 않는다.
    let db = Db::open_in_memory().unwrap();
    let second_called = std::sync::atomic::AtomicBool::new(false);
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "gemini" {
                second_called.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(CallOutcome::text("답변"))
            } else {
                Ok(CallOutcome::text("가".repeat(MAX_ANSWER_CHARS + 1)))
            }
        };
    let mut p = params("auto", false);
    p.save_body = true;
    let result = execute(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &p,
        &caller,
    )
    .unwrap();
    assert!(!second_called.load(std::sync::atomic::Ordering::SeqCst));
    // DA2 결함3: 전체 폐기 대신 상한까지 구제해 부분 답변으로 표시한다.
    assert_eq!(result.answers.len(), 1);
    assert_eq!(result.answers[0].text.chars().count(), MAX_ANSWER_CHARS);
    assert_eq!(
        result.answers[0].finish_reason.as_deref(),
        Some("answer_too_large")
    );
    assert_eq!(result.attempts.len(), 1);
    assert_eq!(result.attempts[0].status, "failed");
    assert_eq!(
        result.attempts[0].error_code.as_deref(),
        Some("ANSWER_TOO_LARGE")
    );
    assert!(
        result.attempts[0].message.contains("상한(100000자)"),
        "{}",
        result.attempts[0].message
    );
    // 기록 본문에 거대 답변이 남지 않는다(질문만).
    let history = db.history_list(10).unwrap();
    assert_eq!(history.len(), 1);
    let body = db.history_body(history[0].id).unwrap().unwrap_or_default();
    assert!(body.chars().count() <= MAX_ANSWER_CHARS, "기록 본문 상한");
    assert!(!body.contains(&"가".repeat(100)));
}

#[test]
fn stream_answer_over_limit_is_terminal_error() {
    // 스트리밍 완료로 온 상한+1 답변도 성공(done)이 아니다.
    let db = Db::open_in_memory().unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let caller = |_c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  on_delta: &mut dyn FnMut(&str),
                  received: &mut String,
                  _usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        let text = "가".repeat(MAX_ANSWER_CHARS + 1);
        received.push_str(&text);
        on_delta(&text);
        Ok(StreamCallOutcome {
            cancelled: false,
            sent: true,
            finish_reason: None,
        })
    };
    let outcome = execute_stream_impl(
        &db,
        vec![candidate("groq", None)],
        &stream_params(false),
        &CancelToken::new(),
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
        &caller,
    );
    assert!(outcome.is_none(), "세션에 거대 답변을 넘기지 않음");
    let events = events.lock().unwrap();
    // DA2 결함3: 화면 delta 합계도 상한까지만 나간다(모의·단일 delta 포함).
    let shown: usize = events
        .iter()
        .filter(|e| e.event_type == "delta")
        .map(|e| e.text.as_deref().unwrap_or("").chars().count())
        .sum();
    assert_eq!(shown, MAX_ANSWER_CHARS);
    let last = events.last().unwrap();
    assert_eq!(last.event_type, "error");
    assert!(
        last.message
            .as_deref()
            .unwrap_or("")
            .contains("ANSWER_TOO_LARGE"),
        "{:?}",
        last.message
    );
    // EC2: SSE 상한 구제 오류 이벤트에도 절단 표식이 실린다.
    assert_eq!(last.finish_reason.as_deref(), Some("answer_too_large"));
}

// ── 실HTTP 경로 로컬 목서버 시험 ─────────────────────────────
// 외부 호출 없이 127.0.0.1 목서버로 real_call 전이를 검증한다.
// ollama 후보는 localhost 주소만 허용되므로 비용가드를 통과한다.
// 호출 직전 원격 확인(/api/show)이 먼저 오므로 목서버가 로컬 모델로
// 답한 뒤 본 요청 1건을 처리한다.

/// 요청 1건의 헤더+본문을 읽는다(본문이 작아 금방 도착한다).
fn read_mock_request(stream: &mut std::net::TcpStream) -> String {
    use std::io::Read;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some(pos) = text.find("\r\n\r\n") {
            let content_length = text[..pos]
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buf.len() >= pos + 4 + content_length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn write_mock_response(
    stream: &mut std::net::TcpStream,
    status: u16,
    body: &str,
    extra_headers: &str,
) {
    use std::io::Write;
    let response = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{extra_headers}connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    // 거대 본문은 클라이언트가 상한+1에서 끊으므로 쓰기 실패를 무시한다.
    let _ = stream.write_all(body.as_bytes());
}

/// 원격 확인 요청 1건에만 답하고 닫는 목서버. 질문이 이어서 가면
/// 연결이 거부돼 다른 오류 코드로 드러난다.
fn mock_ollama_show_only(status: u16, body: &str) -> (String, std::thread::JoinHandle<String>) {
    let body = body.to_string();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // 응답 전에 닫아, 뒤이은 연결이 대기열에 남지 않게 한다.
        drop(listener);
        let request = read_mock_request(&mut stream);
        write_mock_response(&mut stream, status, &body, "");
        request
    });
    (format!("http://{addr}/v1"), server)
}

fn mock_http_once(status: u16, body: String) -> (String, std::thread::JoinHandle<String>) {
    mock_http_once_headers(status, body, "")
}

fn mock_http_once_headers(
    status: u16,
    body: String,
    extra_headers: &str,
) -> (String, std::thread::JoinHandle<String>) {
    let extra_headers = extra_headers.to_string();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || loop {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_mock_request(&mut stream);
        if request.starts_with("POST /api/show ") {
            write_mock_response(&mut stream, 200, r#"{"details":{"family":"qwen3"}}"#, "");
            continue;
        }
        write_mock_response(&mut stream, status, &body, &extra_headers);
        return request;
    });
    (format!("http://{addr}/v1"), server)
}

fn real_call_against(status: u16, body: String) -> (Result<CallOutcome, CallError>, String) {
    let (base_url, server) = mock_http_once(status, body);
    let mut cand = candidate("ollama", None);
    cand.base_url = base_url;
    cand.model = "qwen3:8b".to_string();
    let messages = [ChatMessage::user("질문")];
    let result = real_call(&cand, &messages, Some("sk-mock-1234"));
    let request = server.join().unwrap();
    (result, request)
}

#[test]
fn real_call_mock_server_200_parses_answer_and_sends_no_key_for_ollama() {
    let body = r#"{"choices":[{"message":{"content":"목서버 답변"}}]}"#.to_string();
    let (result, request) = real_call_against(200, body);
    assert_eq!(result.unwrap().text, "목서버 답변");
    assert!(
        request.starts_with("POST /v1/chat/completions"),
        "{request}"
    );
    // TI3: ollama(auth=none)는 키를 넘겨도 Bearer를 보내지 않는다.
    assert!(
        !request.to_ascii_lowercase().contains("authorization:"),
        "{request}"
    );
    assert!(request.contains("qwen3:8b"), "{request}");
}

#[test]
fn ollama_cloud_alias_blocked_before_question_is_sent() {
    // 별칭으로 바꾼 클라우드 모델은 이름으로는 로컬과 구별되지 않는다.
    // 일반·스트리밍 두 경로 모두 원격 표시를 보고, 질문을 보내기 전에
    // 막아야 한다.
    let show = r#"{"remote_model":"gpt-oss:120b","remote_host":"https://ollama.com:443"}"#;
    for streaming in [false, true] {
        let (base_url, server) = mock_ollama_show_only(200, show);
        let mut cand = candidate("ollama", None);
        cand.base_url = base_url;
        cand.model = "my-local-alias:8b".to_string();
        assert!(guard::check_model(cand.def, &cand.base_url, &cand.model).is_ok());
        let messages = [ChatMessage::user("비밀 질문")];
        let e = if streaming {
            super::stream_exec::real_stream_call(
                &cand,
                &messages,
                None,
                &CancelToken::new(),
                &mut |_| panic!("답변 조각이 오면 안 된다"),
                &mut String::new(),
                &mut None,
            )
            .unwrap_err()
        } else {
            real_call(&cand, &messages, None).unwrap_err()
        };
        let request = server.join().unwrap();
        assert_eq!(e.code, "COST_GUARD_BLOCKED", "streaming={streaming}");
        assert!(!e.sent, "질문을 보내지 않았으므로 예약을 환불한다");
        assert!(e.message.contains("원격(클라우드)"), "{}", e.message);
        // 확인 요청에는 모델명만 가고 질문은 가지 않는다.
        assert!(request.starts_with("POST /api/show "), "{request}");
        assert!(request.contains("my-local-alias:8b"), "{request}");
        assert!(!request.contains("비밀 질문"), "{request}");
    }
}

#[test]
fn ollama_unverified_model_is_not_sent() {
    // 원격 여부를 확인하지 못하면 로컬로 단정하지 않는다.
    for (status, body) in [(500, r#"{"error":"x"}"#), (200, "not json"), (200, "[]")] {
        let (base_url, server) = mock_ollama_show_only(status, body);
        let mut cand = candidate("ollama", None);
        cand.base_url = base_url;
        cand.model = "qwen3:8b".to_string();
        let messages = [ChatMessage::user("질문")];
        let e = real_call(&cand, &messages, None).unwrap_err();
        let _ = server.join().unwrap();
        assert_eq!(e.code, "NETWORK", "{status} {body}");
        assert!(!e.sent, "{status} {body}");
        assert!(e.message.contains("확인하지 못해"), "{}", e.message);
    }
}

#[test]
fn ollama_show_url_uses_server_root() {
    for (base, want) in [
        (
            "http://127.0.0.1:11434/v1",
            "http://127.0.0.1:11434/api/show",
        ),
        (
            "http://127.0.0.1:11434/v1/",
            "http://127.0.0.1:11434/api/show",
        ),
        ("http://localhost:11434", "http://localhost:11434/api/show"),
    ] {
        assert_eq!(super::call::ollama_show_url(base), want);
    }
}

#[test]
fn real_call_mock_server_401_is_key_invalid() {
    let body = r#"{"error":{"message":"bad key sk-mock-1234"}}"#.to_string();
    let (result, _) = real_call_against(401, body);
    let e = result.unwrap_err();
    assert_eq!(e.code, "KEY_INVALID");
    assert_eq!(e.http_status, Some(401));
    assert!(!e.terminal);
    // 오류 메시지에 키 원문이 남지 않는다.
    assert!(!e.message.contains("sk-mock-1234"), "{}", e.message);
}

#[test]
fn real_call_mock_server_429_is_quota_exceeded() {
    let body = r#"{"error":{"message":"rate limited"}}"#.to_string();
    let (result, _) = real_call_against(429, body);
    let e = result.unwrap_err();
    assert_eq!(e.code, "QUOTA_EXCEEDED");
    assert_eq!(e.http_status, Some(429));
    assert!(!e.terminal);
}

#[test]
fn real_call_mock_server_huge_body_is_answer_too_large() {
    // 성공 응답 본문이 읽기 상한을 넘으면 전환 금지(terminal) 오류다.
    let body = "a".repeat(MAX_RESPONSE_BYTES + 100);
    let (result, _) = real_call_against(200, body);
    let e = result.unwrap_err();
    assert_eq!(e.code, "ANSWER_TOO_LARGE");
    assert_eq!(e.http_status, Some(200));
    assert!(e.terminal);
}

#[test]
fn real_call_mock_server_empty_answer_is_empty_response() {
    let body = r#"{"choices":[{"message":{"content":"  "}}]}"#.to_string();
    let (result, _) = real_call_against(200, body);
    let e = result.unwrap_err();
    assert_eq!(e.code, "EMPTY_RESPONSE");
    assert_eq!(e.http_status, Some(200));
    assert!(!e.terminal);
}

#[test]
fn prepare_rechecks_cooldown_and_disabled_set_after_snapshot() {
    // T2: 후보 생성 뒤 다른 시도가 쿨다운·비활성을 걸면, 먼저 만든
    // 후보로 재호출하지 않고 다음 후보로 넘어간다.
    for health in ["cooldown", "disabled"] {
        let db = Db::open_in_memory().unwrap();
        if health == "cooldown" {
            db.set_cooldown("groq", Some("2999-01-01T00:00:00Z"))
                .unwrap();
        } else {
            db.set_disabled("groq", Some("KEY_INVALID:키 거부"))
                .unwrap();
        }
        let groq_called = std::sync::atomic::AtomicBool::new(false);
        let caller = |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
            if c.def.id == "groq" {
                groq_called.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(CallOutcome::text("답변"))
        };
        let result = execute(
            &db,
            vec![candidate("groq", None), candidate("gemini", None)],
            &params("auto", false),
            &caller,
        )
        .unwrap();
        assert!(
            !groq_called.load(std::sync::atomic::Ordering::SeqCst),
            "{health}"
        );
        assert_eq!(result.attempts[0].status, "blocked", "{health}");
        assert_eq!(result.answers[0].provider, "gemini", "{health}");
        assert_eq!(db.today_count("groq").unwrap(), 0, "{health} 예약 없음");
    }
}

#[test]
fn success_does_not_clear_cooldown_set_during_call() {
    // T2 CAS: 호출 도중 다른 시도가 건 쿨다운은 성공 기록이 지우지
    // 않는다. 시작 전 만료 쿨다운은 같은 값일 때만 지운다.
    let db = Db::open_in_memory().unwrap();
    // 쿨다운 상한(24시간, SU5) 안의 미래 값으로 둔다.
    let until = crate::db::iso_at_unix(now_unix() + 3600);
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        db.set_cooldown("groq", Some(&until)).unwrap();
        Ok(CallOutcome::text("답변"))
    };
    let result = execute(
        &db,
        vec![candidate("groq", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    assert_eq!(result.answers.len(), 1);
    assert_eq!(
        db.provider_state("groq").unwrap().cooldown_until.as_deref(),
        Some(until.as_str()),
        "도중 걸린 쿨다운 유지"
    );

    let db = Db::open_in_memory().unwrap();
    db.set_cooldown("groq", Some("2000-01-01T00:00:00Z"))
        .unwrap();
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| Ok(CallOutcome::text("답변"));
    execute(
        &db,
        vec![candidate("groq", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    assert!(
        db.provider_state("groq").unwrap().cooldown_until.is_none(),
        "시작 전 만료 쿨다운은 해제"
    );
}

#[test]
fn compare_cancel_token_blocks_unstarted_candidates() {
    // T2: 비교도 취소 토큰을 본다. 취소된 상태면 한 곳도 호출하지 않는다.
    let db = Db::open_in_memory().unwrap();
    let token = CancelToken::new();
    token.cancel();
    let called = std::sync::atomic::AtomicBool::new(false);
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        called.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(CallOutcome::text("답변"))
    };
    let mut p = params("compare", true);
    p.cancel_token = Some(&token);
    let confirmed = vec!["groq".to_string(), "gemini".to_string()];
    p.confirmed_providers = Some(&confirmed);
    let result = execute(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &p,
        &caller,
    )
    .unwrap();
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    assert!(result.answers.is_empty());
    assert!(result
        .attempts
        .iter()
        .all(|a| a.error_code.as_deref() == Some("CANCELLED")));
}

fn usage_statuses(db: &Db) -> Vec<String> {
    let conn = db.lock_conn().unwrap();
    let mut stmt = conn
        .prepare("SELECT status FROM usage ORDER BY id")
        .unwrap();
    stmt.query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

#[test]
fn cancel_during_non_stream_call_records_cancelled_not_success() {
    // DF2 결함3: 호출 시작 뒤 취소하면 성공으로 돌아와도 답변을
    // 버리고 cancelled로 기록하며 다음 후보로 전환하지 않는다.
    let db = Db::open_in_memory().unwrap();
    let token = CancelToken::new();
    let token_in_call = token.clone();
    let second_called = std::sync::atomic::AtomicBool::new(false);
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "gemini" {
                second_called.store(true, std::sync::atomic::Ordering::SeqCst);
            } else {
                token_in_call.cancel();
            }
            Ok(CallOutcome::text("늦은 답변"))
        };
    let mut p = params("auto", false);
    p.cancel_token = Some(&token);
    p.save_body = true;
    let result = execute(
        &db,
        vec![candidate("groq", None), candidate("gemini", None)],
        &p,
        &caller,
    )
    .unwrap();
    assert!(result.answers.is_empty(), "취소 뒤 답변 폐기");
    assert!(!second_called.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(result.attempts.len(), 1);
    assert_eq!(result.attempts[0].error_code.as_deref(), Some("CANCELLED"));
    // ER2 결함7: 이미 전송된 취소는 blocked가 아니라 cancelled 시도다.
    assert_eq!(result.attempts[0].status, "cancelled");
    assert_eq!(usage_statuses(&db), vec!["cancelled".to_string()]);
    let history = db.history_list(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, "cancelled");
}

#[test]
fn cancel_during_non_stream_error_skips_health_transition() {
    // DF2 결함3: 호출 도중 취소 뒤 401이 와도 cancelled로 기록하고
    // 업체를 비활성화하지 않는다(스트림 취소와 같은 규칙).
    let db = Db::open_in_memory().unwrap();
    let token = CancelToken::new();
    let token_in_call = token.clone();
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        token_in_call.cancel();
        Err(http_error("Groq", 401, "{}", None))
    };
    let mut p = params("auto", false);
    p.cancel_token = Some(&token);
    let result = execute(&db, vec![candidate("groq", None)], &p, &caller).unwrap();
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts[0].error_code.as_deref(), Some("CANCELLED"));
    assert_eq!(usage_statuses(&db), vec!["cancelled".to_string()]);
    assert!(db.provider_state("groq").unwrap().disabled_reason.is_none());
}

#[test]
fn shutdown_finish_cancelled_is_not_overwritten_by_late_success() {
    // DF2 결함3: 종료 10초 초과 마감(usage_finish_started)이 먼저
    // cancelled로 닫으면, 늦은 성공 기록이 succeeded로 덮지 못하고
    // 답변도 버려진다.
    let db = Db::open_in_memory().unwrap();
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        // 종료 경로가 시간 초과로 started 행을 마감한 상황.
        assert_eq!(db.usage_finish_started("cancelled").unwrap(), 1);
        Ok(CallOutcome::text("늦은 답변"))
    };
    let mut p = params("auto", false);
    p.save_body = true;
    let result = execute(&db, vec![candidate("groq", None)], &p, &caller).unwrap();
    assert!(result.answers.is_empty(), "마감 뒤 성공 답변 폐기");
    assert_eq!(usage_statuses(&db), vec!["cancelled".to_string()]);
    let history = db.history_list(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, "cancelled");
}

#[test]
fn stream_request_body_requests_include_usage() {
    let body = stream_request_body("m", &[ChatMessage::user("질문")]);
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["max_tokens"], 4096);
}

#[test]
fn success_with_usage_counts_reasoning_and_without_usage_keeps_reservation() {
    // usage 실측(추론 포함)이 있으면 그 총합으로 확정한다.
    let db = Db::open_in_memory().unwrap();
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            Ok(CallOutcome {
                text: "답".to_string(),
                over_limit: false,
                finish_reason: Some("length".to_string()),
                usage: Some(quota::UsageReport {
                    prompt_tokens: Some(10),
                    completion_tokens: Some(4000),
                    total_tokens: 4010,
                }),
            })
        };
    let result = execute(
        &db,
        vec![candidate("groq", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    assert_eq!(result.answers.len(), 1);
    assert_eq!(result.answers[0].finish_reason.as_deref(), Some("length"));
    assert_eq!(db.usage_events("groq", 0).unwrap()[0].tokens, 4010);
    // usage가 없으면 보이는 출력이 짧아도 예약 4096을 유지한다.
    let db = Db::open_in_memory().unwrap();
    let caller = |_c: &Candidate,
                  _m: &[ChatMessage],
                  _k: Option<&str>|
     -> Result<CallOutcome, CallError> { Ok(CallOutcome::text("답")) };
    execute(
        &db,
        vec![candidate("groq", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    // 입력(질문 2 + 오버헤드 8) + 예약 4096.
    assert_eq!(db.usage_events("groq", 0).unwrap()[0].tokens, 4106);
}

#[test]
fn failure_after_send_keeps_reservation_pre_send_refunds() {
    // 429(전송 후 실패로 취급): 예약 유지.
    let db = Db::open_in_memory().unwrap();
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            Err(http_error("Groq", 429, "{}", None))
        };
    execute(
        &db,
        vec![candidate("groq", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    assert_eq!(db.usage_events("groq", 0).unwrap()[0].tokens, 4106);
    // 401(접수 전 확정): 입력 추정만 남긴다.
    let db = Db::open_in_memory().unwrap();
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            Err(http_error("Groq", 401, "{}", None))
        };
    execute(
        &db,
        vec![candidate("groq", None)],
        &params("auto", false),
        &caller,
    )
    .unwrap();
    assert_eq!(db.usage_events("groq", 0).unwrap()[0].tokens, 10);
    assert!(!http_error("Groq", 401, "{}", None).sent);
    assert!(http_error("Groq", 429, "{}", None).sent);
    assert!(http_error("Groq", 500, "{}", None).sent);
}

#[test]
fn stream_usage_report_confirms_tokens() {
    let db = Db::open_in_memory().unwrap();
    let caller = |_c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  on_delta: &mut dyn FnMut(&str),
                  received: &mut String,
                  usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        received.push('답');
        on_delta("답");
        *usage = Some(quota::UsageReport {
            prompt_tokens: Some(10),
            completion_tokens: Some(3000),
            total_tokens: 3010,
        });
        Ok(StreamCallOutcome {
            cancelled: false,
            sent: true,
            finish_reason: None,
        })
    };
    execute_stream_impl(
        &db,
        vec![candidate("groq", None)],
        &stream_params(false),
        &CancelToken::new(),
        |_payload| true,
        &caller,
    );
    assert_eq!(db.usage_events("groq", 0).unwrap()[0].tokens, 3010);
}

#[test]
fn total_input_over_cap_blocks_without_call() {
    let db = Db::open_in_memory().unwrap();
    let called = std::sync::atomic::AtomicBool::new(false);
    let caller = |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        called.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(CallOutcome::text("답변"))
    };
    let huge = "가".repeat(MAX_TOTAL_INPUT_CHARS + 1);
    let mut p = params("auto", false);
    p.prompt = &huge;
    p.history_prompt = &huge;
    let result = execute(&db, vec![candidate("groq", None)], &p, &caller).unwrap();
    assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    assert!(result.answers.is_empty());
    assert_eq!(result.attempts[0].status, "blocked");
    assert!(
        result.attempts[0].message.contains("입력 총량"),
        "{}",
        result.attempts[0].message
    );
    assert_eq!(db.today_count("groq").unwrap(), 0);
}

#[test]
fn real_call_mock_server_200_parses_usage() {
    let body = r#"{"choices":[{"message":{"content":"답"}}],"usage":{"prompt_tokens":10,"completion_tokens":4000,"total_tokens":4010,"completion_tokens_details":{"reasoning_tokens":3900}}}"#
        .to_string();
    let (result, _) = real_call_against(200, body);
    let outcome = result.unwrap();
    assert_eq!(outcome.text, "답");
    // 추론 토큰까지 포함한 큰 쪽으로 확정한다.
    assert_eq!(outcome.usage.unwrap().total_tokens, 10 + 4000 + 3900);
}

#[test]
fn parse_finish_reason_openai_and_cohere() {
    assert_eq!(
        parse_finish_reason(
            Executor::OpenAiCompat,
            r#"{"choices":[{"message":{"content":"답"},"finish_reason":"length"}]}"#
        )
        .as_deref(),
        Some("length")
    );
    assert_eq!(
        parse_finish_reason(Executor::CohereChat, r#"{"finish_reason":"MAX_TOKENS"}"#).as_deref(),
        Some("MAX_TOKENS")
    );
    assert_eq!(
        parse_finish_reason(
            Executor::OpenAiCompat,
            r#"{"choices":[{"message":{"content":"답"},"finish_reason":null}]}"#
        ),
        None
    );
    assert!(finish_reason_is_truncation(Some("length")));
    assert!(finish_reason_is_truncation(Some("MAX_TOKENS")));
    assert!(!finish_reason_is_truncation(Some("stop")));
    assert!(!finish_reason_is_truncation(None));
}

#[test]
fn partial_marker_covers_filter_and_unknown_reasons() {
    // DA2 결함1: 기록 표식은 절단 7종만이 아니라 필터·미지 사유도 단다.
    assert_eq!(
        partial_answer_marker(Some("content_filter")).as_deref(),
        Some("[부분 답변 (콘텐츠 필터로 중단됨) · 종료 사유: content_filter]")
    );
    assert_eq!(
        partial_answer_marker(Some("SAFETY")).as_deref(),
        Some("[부분 답변 (콘텐츠 필터로 중단됨) · 종료 사유: SAFETY]")
    );
    assert_eq!(
        partial_answer_marker(Some("weird_reason")).as_deref(),
        Some("[부분 답변일 수 있음 (종료 사유 확인 필요) · 종료 사유: weird_reason]")
    );
    assert_eq!(partial_answer_marker(Some("stop")), None);
    assert_eq!(partial_answer_marker(None), None);
    assert_eq!(
        partial_answer_marker(Some("answer_too_large")).as_deref(),
        Some("[부분 답변 (출력 상한으로 잘림)]")
    );
}

#[test]
fn empty_answer_keeps_content_filter_reason() {
    // DA2 결함1: 빈 답변+콘텐츠 필터 사유를 버리지 않는다.
    let body =
        r#"{"choices":[{"message":{"content":""},"finish_reason":"content_filter"}]}"#.to_string();
    let (result, _) = real_call_against(200, body);
    let e = result.unwrap_err();
    assert_eq!(e.code, "EMPTY_RESPONSE");
    assert!(e.message.contains("콘텐츠 필터"), "{}", e.message);
    assert!(e.message.contains("content_filter"), "{}", e.message);
}

#[test]
fn stream_empty_answer_keeps_finish_reason_in_attempt() {
    let db = Db::open_in_memory().unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let caller = |_c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  _on_delta: &mut dyn FnMut(&str),
                  _received: &mut String,
                  _usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        Ok(StreamCallOutcome {
            cancelled: false,
            sent: true,
            finish_reason: Some("content_filter".to_string()),
        })
    };
    execute_stream_impl(
        &db,
        vec![candidate("groq", None)],
        &stream_params(false),
        &CancelToken::new(),
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
        &caller,
    );
    let events = events.lock().unwrap();
    let attempt = events
        .iter()
        .find(|e| e.event_type == "attempt" && e.finish_reason.is_some())
        .expect("빈 답변 attempt에 종료 사유");
    assert_eq!(attempt.finish_reason.as_deref(), Some("content_filter"));
    assert!(
        attempt
            .message
            .as_deref()
            .unwrap_or("")
            .contains("콘텐츠 필터"),
        "{:?}",
        attempt.message
    );
}

#[test]
fn stream_done_payload_carries_model_and_finish_reason() {
    let db = Db::open_in_memory().unwrap();
    let events = std::sync::Mutex::new(Vec::new());
    let caller = |_c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  on_delta: &mut dyn FnMut(&str),
                  received: &mut String,
                  _usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        received.push_str("부분 답변");
        on_delta("부분 답변");
        Ok(StreamCallOutcome {
            cancelled: false,
            sent: true,
            finish_reason: Some("length".to_string()),
        })
    };
    let mut params = stream_params(false);
    params.save_body = true;
    execute_stream_impl(
        &db,
        vec![candidate("groq", None)],
        &params,
        &CancelToken::new(),
        |payload| {
            events.lock().unwrap().push(payload);
            true
        },
        &caller,
    );
    let events = events.lock().unwrap();
    let done = events.last().unwrap();
    assert_eq!(done.event_type, "done");
    assert_eq!(done.finish_reason.as_deref(), Some("length"));
    assert!(done.model.as_deref().is_some_and(|m| !m.is_empty()));
    assert_ne!(done.model.as_deref(), done.label.as_deref());
    // 절단 표식이 기록 본문에 남는다(본문 저장 켜짐).
    let history = db.history_list(10).unwrap();
    let body = db.history_body(history[0].id).unwrap().unwrap_or_default();
    assert!(
        body.contains("[부분 답변 (출력 상한으로 잘림) · 종료 사유: length]"),
        "{body}"
    );
}

#[test]
fn stream_error_partial_answer_body_not_in_history() {
    let db = Db::open_in_memory().unwrap();
    let caller = |_c: &Candidate,
                  _params: &StreamParams,
                  _k: Option<&str>,
                  _token: &CancelToken,
                  on_delta: &mut dyn FnMut(&str),
                  received: &mut String,
                  _usage: &mut Option<quota::UsageReport>|
     -> Result<StreamCallOutcome, CallError> {
        received.push_str("오류 전 부분");
        on_delta("오류 전 부분");
        Err(CallError::new(None, "NETWORK", "연결 끊김"))
    };
    let mut params = stream_params(false);
    params.save_body = true;
    execute_stream_impl(
        &db,
        vec![candidate("groq", None)],
        &params,
        &CancelToken::new(),
        |_payload| true,
        &caller,
    );
    // 본문 저장 불변식: 실패 행에는 질문·부분답변 본문이 남지 않는다.
    // 부분답변 보존은 화면 복사·파일 저장 경로가 맡는다.
    let history = db.history_list(10).unwrap();
    assert_eq!(db.history_body(history[0].id).unwrap(), None);
}

#[test]
fn retry_after_header_and_body_extend_cooldown() {
    // BD2: 업체 Retry-After가 매니페스트 쿨다운보다 길면 그 값을 쓴다.
    let e = http_error_full("Groq", 429, "{}", None, 60, Some("300"));
    assert_eq!(e.retry_after_secs, Some(300));
    assert!(e.message.contains("300초"), "{}", e.message);
    assert!(e.message.contains("Retry-After"), "{}", e.message);
    // 짧은 지시는 매니페스트 값을 줄이지 않는다.
    let e = http_error_full("Groq", 429, "{}", None, 60, Some("10"));
    assert_eq!(e.retry_after_secs, Some(60));
    // 거대한 지시는 24시간에서 자른다.
    let e = http_error_full("Groq", 429, "{}", None, 60, Some("99999999"));
    assert_eq!(e.retry_after_secs, Some(MAX_RETRY_AFTER_SECS));
    // 헤더가 없으면 본문 필드를 본다.
    let e = http_error_full(
        "Groq",
        429,
        r#"{"error":{"message":"slow","retry_after":180}}"#,
        None,
        60,
        None,
    );
    assert_eq!(e.retry_after_secs, Some(180));
    // 429가 아니면 쿨다운 값을 싣지 않는다.
    let e = http_error_full("Groq", 500, "{}", None, 60, Some("300"));
    assert_eq!(e.retry_after_secs, None);
    // HTTP-date 형식도 해석한다(기준 시각 고정).
    let now = 1_700_000_000; // 2023-11-14T22:13:20Z
    assert_eq!(
        parse_retry_after("Tue, 14 Nov 2023 22:15:20 GMT", now),
        Some(120)
    );
    assert_eq!(
        parse_retry_after("Tue, 14 Nov 2023 22:00:00 GMT", now),
        None
    );
    assert_eq!(parse_retry_after("soon", now), None);
    assert_eq!(parse_retry_after("-5", now), None);
}

#[test]
fn guarded_resolver_filter_blocks_rebinding() {
    // BD2: 공개 호스트명이 내부망·NAT64로 해석되면 그 주소를 버리고,
    // localhost는 루프백 주소만 남긴다.
    let addr = |s: &str| s.parse::<std::net::SocketAddr>().unwrap();
    let kept = filter_resolved(
        "api.example.com",
        [
            addr("169.254.169.254:443"),
            addr("8.8.8.8:443"),
            addr("[64:ff9b::a9fe:a9fe]:443"),
            addr("192.168.0.10:443"),
        ],
    );
    assert_eq!(kept, vec![addr("8.8.8.8:443")]);
    let kept = filter_resolved(
        "localhost",
        [addr("127.0.0.1:11434"), addr("8.8.8.8:11434")],
    );
    assert_eq!(kept, vec![addr("127.0.0.1:11434")]);
    assert!(filter_resolved("evil.example.com", [addr("127.0.0.1:443")]).is_empty());
}

#[test]
fn ambiguous_failover_carries_duplicate_notice() {
    // BD2: 타임아웃(접수됐을 수 있음) 뒤 전환하면 중복 소모를 고지하고,
    // 429(접수 전 거부) 뒤 전환에는 고지를 붙이지 않는다.
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "groq" {
                Err(CallError::new(
                    None,
                    "TIMEOUT",
                    "응답이 너무 오래 걸려 중단했습니다.",
                ))
            } else {
                Ok(CallOutcome::text("답변"))
            }
        };
    let result = execute(&db, ranked, &params("auto", false), &caller).unwrap();
    assert_eq!(result.answers.len(), 1);
    assert!(
        result.attempts[0].message.contains("중복 소모"),
        "{}",
        result.attempts[0].message
    );

    let db = Db::open_in_memory().unwrap();
    let ranked = vec![candidate("groq", None), candidate("gemini", None)];
    let caller =
        |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| -> Result<CallOutcome, CallError> {
            if c.def.id == "groq" {
                Err(http_error("Groq", 429, "{}", None))
            } else {
                Ok(CallOutcome::text("답변"))
            }
        };
    let result = execute(&db, ranked, &params("auto", false), &caller).unwrap();
    assert!(
        !result.attempts[0].message.contains("중복 소모"),
        "{}",
        result.attempts[0].message
    );
}

#[test]
fn finish_reason_with_secret_is_dropped() {
    // BD2: 종료 사유에 키·이메일·서식문자가 섞이면 버린다.
    let body = r#"{"choices":[{"message":{"content":"답"},"finish_reason":"length"}]}"#;
    assert_eq!(
        parse_finish_reason(Executor::OpenAiCompat, body).as_deref(),
        Some("length")
    );
    for reason in [
        concat!("sk", "-secretvalue123456"),
        "user@example.com",
        "len\u{200b}gth",
        "api_key=secretvalue123",
    ] {
        let body = serde_json::json!({
            "choices": [{"message": {"content": "답"}, "finish_reason": reason}]
        })
        .to_string();
        assert_eq!(
            parse_finish_reason(Executor::OpenAiCompat, &body),
            None,
            "{reason}"
        );
    }
}

#[test]
fn real_call_mock_server_429_retry_after_header() {
    // BD2: 실제 HTTP 응답의 Retry-After 헤더가 쿨다운에 반영된다.
    let (base_url, server) = mock_http_once_headers(
        429,
        r#"{"error":{"message":"rate limited"}}"#.to_string(),
        "retry-after: 300\r\n",
    );
    let mut cand = candidate("ollama", None);
    cand.base_url = base_url;
    cand.model = "qwen3:8b".to_string();
    cand.cooldown_secs = 60;
    let messages = [ChatMessage::user("질문")];
    let e = real_call(&cand, &messages, None).unwrap_err();
    let _ = server.join().unwrap();
    assert_eq!(e.code, "QUOTA_EXCEEDED");
    assert_eq!(e.retry_after_secs, Some(300));
    assert!(e.message.contains("300초"), "{}", e.message);
}

#[test]
fn compare_without_confirmed_list_blocks_all_ej2() {
    // EJ2 결함4(DG2 확장): 목록 미제출 시 조건부·비조건부 모두
    // 차단한다. confirm=true만으로 무고지 호출하지 않는다.
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![
        candidate("groq", None),
        candidate("cerebras", Some(Excluded::NeedsConfirm)),
    ];
    let called = std::sync::Mutex::new(Vec::new());
    let caller = |c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| {
        called.lock().unwrap().push(c.def.id.to_string());
        Ok(CallOutcome::text("답변"))
    };
    let result = execute(&db, ranked, &params("compare", true), &caller).unwrap();
    assert_eq!(result.answers.len(), 0);
    assert!(called.lock().unwrap().is_empty(), "무고지 호출 금지");
    let blocked: Vec<_> = result
        .attempts
        .iter()
        .filter(|a| a.status == "blocked")
        .collect();
    assert_eq!(blocked.len(), 2);
}

#[test]
fn compare_confirmed_providers_blocks_unconfirmed_additions() {
    // CR2 결함6: 확인 창 이후 늘어난 대상은 호출하지 않고 차단 표시.
    let db = Db::open_in_memory().unwrap();
    let ranked = vec![
        candidate("groq", None),
        candidate("gemini", None),
        candidate("openrouter", None),
    ];
    let confirmed = vec!["groq".to_string(), "gemini".to_string()];
    let mut p = params("compare", true);
    p.confirmed_providers = Some(&confirmed);
    let caller =
        |_c: &Candidate, _m: &[ChatMessage], _k: Option<&str>| Ok(CallOutcome::text("답변"));
    let result = execute(&db, ranked, &p, &caller).unwrap();
    assert_eq!(result.answers.len(), 2);
    let blocked: Vec<_> = result
        .attempts
        .iter()
        .filter(|a| a.status == "blocked")
        .collect();
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].provider, "openrouter");
    assert!(
        blocked[0]
            .message
            .contains("확인 창에서 고지한 대상이 아니라"),
        "{}",
        blocked[0].message
    );
}

#[test]
fn retry_after_strict_http_date_validation_cz2() {
    // CZ2 결함4: 잘못된 HTTP-date·정수 표기를 거부한다.
    let now = 1_700_000_000; // 2023-11-14T22:13:20Z (화요일)
                             // 요일 불일치(14일은 화요일인데 수요일 표기).
    assert_eq!(
        parse_retry_after("Wed, 14 Nov 2023 22:15:20 GMT", now),
        None
    );
    // 존재하지 않는 날짜(2월 31일, 2023년은 평년이라 2월 29일도 없음).
    assert_eq!(
        parse_retry_after("Fri, 31 Feb 2023 22:15:20 GMT", now),
        None
    );
    assert_eq!(
        parse_retry_after("Wed, 29 Feb 2023 22:15:20 GMT", now),
        None
    );
    // 윤년 2월 29일은 유효하다(2024-02-29 목요일).
    assert!(parse_retry_after("Thu, 29 Feb 2024 00:00:00 GMT", now).is_some());
    // GMT 표기 없음·다른 시간대·뒤쪽 쓰레기·음수 시분초·한 자리 날짜.
    assert_eq!(
        parse_retry_after("Tue, 14 Nov 2023 22:15:20 UTC", now),
        None
    );
    assert_eq!(
        parse_retry_after("Tue, 14 Nov 2023 22:15:20 +0900", now),
        None
    );
    assert_eq!(
        parse_retry_after("Tue, 14 Nov 2023 22:15:20 GMT extra", now),
        None
    );
    assert_eq!(
        parse_retry_after("Tue, 14 Nov 2023 -1:15:20 GMT", now),
        None
    );
    assert_eq!(
        parse_retry_after("Tue, 14 Nov 2023 24:15:20 GMT", now),
        None
    );
    assert_eq!(parse_retry_after("Tue, 4 Nov 2023 22:15:20 GMT", now), None);
    assert_eq!(
        parse_retry_after("Xxx, 14 Nov 2023 22:15:20 GMT", now),
        None
    );
    // 정수 표기: 부호·소수 거부, 자리수 초과는 상한으로 잘리게 큰 값.
    assert_eq!(parse_retry_after("+300", now), None);
    assert_eq!(parse_retry_after("30.5", now), None);
    assert_eq!(
        parse_retry_after("99999999999999999999999", now),
        Some(i64::MAX)
    );
    let e = http_error_full("Groq", 429, "{}", None, 60, Some("99999999999999999999999"));
    assert_eq!(e.retry_after_secs, Some(MAX_RETRY_AFTER_SECS));
    // 본문 소수 retry_after는 올림한다(버리면 완화 방향).
    let e = http_error_full(
        "Groq",
        429,
        r#"{"error":{"retry_after":180.2}}"#,
        None,
        60,
        None,
    );
    assert_eq!(e.retry_after_secs, Some(181));
    let e = http_error_full("Groq", 429, r#"{"retry_after":"90.1"}"#, None, 60, None);
    assert_eq!(e.retry_after_secs, Some(91));
}

#[test]
fn summarize_usage_pacific_reset_not_delayed_by_today_count_cz2() {
    // CZ2 결함1: 태평양 자정 직후 전날 사용량이 rpd에 남지 않는다.
    // 옛 행 보정값(legacy)이 0이면 경계 집계만으로 판정한다.
    let mut sums = quota::UsageSums {
        day_windows: vec![(50, 0), (1, 0), (1, 0), (51, 0)],
        ..Default::default()
    };
    let usage = summarize_usage(&sums, 0, quota::ResetKind::PacificMidnight);
    assert_eq!(usage.rpd_used, 1, "태평양 경계만 적용");
    // 옛 행이 있으면 그 횟수와 큰 쪽으로 보수 판정한다.
    let usage = summarize_usage(&sums, 30, quota::ResetKind::PacificMidnight);
    assert_eq!(usage.rpd_used, 30);
    sums.day_windows = vec![(50, 0), (1, 0), (1, 0), (51, 0)];
    let usage = summarize_usage(&sums, 0, quota::ResetKind::Unknown);
    assert_eq!(usage.rpd_used, 51, "미확인 업체는 롤링 겹침 유지");
}

#[test]
fn retry_after_header_body_max_and_sse_internal_dh2() {
    // DH2 결함3: 헤더·본문이 함께 오면 큰 쪽, 상한 24시간 유지.
    let e = http_error_full(
        "Groq",
        429,
        r#"{"error":{"message":"slow","retry_after":600}}"#,
        None,
        60,
        Some("300"),
    );
    assert_eq!(e.retry_after_secs, Some(600));
    let e = http_error_full(
        "Groq",
        429,
        r#"{"error":{"message":"slow","retry_after":120}}"#,
        None,
        60,
        Some("300"),
    );
    assert_eq!(e.retry_after_secs, Some(300));
    // 본문 필드가 여럿이면 큰 쪽, 거대 값은 24시간에서 자른다.
    let e = http_error_full(
        "Groq",
        429,
        r#"{"error":{"retry_after":30,"retryAfter":99999999}}"#,
        None,
        60,
        Some("10"),
    );
    assert_eq!(e.retry_after_secs, Some(MAX_RETRY_AFTER_SECS));
    // DH2 결함2: SSE 내부 429 지시가 쿨다운까지 살아남는다.
    let mut c = candidate("cloudflare", None);
    c.cooldown_secs = 30;
    let e = sse_call_error(
        &c,
        SseError {
            message: "한도 초과".to_string(),
            status: Some(429),
            terminal: false,
            retry_after_secs: Some(420),
            size_limit: false,
        },
        None,
        None,
    );
    assert_eq!(e.retry_after_secs, Some(420));
    assert!(e.message.contains("420초"), "{}", e.message);
    // SSE 내부 지시와 HTTP 헤더가 함께 오면 큰 쪽을 쓴다.
    let e = sse_call_error(
        &c,
        SseError {
            message: "한도 초과".to_string(),
            status: Some(429),
            terminal: false,
            retry_after_secs: Some(120),
            size_limit: false,
        },
        None,
        Some("900"),
    );
    assert_eq!(e.retry_after_secs, Some(900));
    // 지시가 없으면 매니페스트 쿨다운 그대로다(기존 동작 유지).
    let e = sse_call_error(
        &c,
        SseError {
            message: "한도 초과".to_string(),
            status: Some(429),
            terminal: false,
            retry_after_secs: None,
            size_limit: false,
        },
        None,
        None,
    );
    assert_eq!(e.retry_after_secs, Some(30));
}

#[test]
fn sse_size_limit_maps_to_answer_too_large_with_marker_ek2() {
    // EK2 결함4: SSE 크기 상한 초과는 PROVIDER_ERROR·표식 없음이
    // 아니라 상한 구제와 같은 ANSWER_TOO_LARGE·절단 표식이다.
    let c = candidate("groq", None);
    let e = sse_call_error(
        &c,
        SseError {
            message: "스트림 전체 수신이 4MB 상한을 넘어 중단했습니다.".to_string(),
            status: None,
            terminal: true,
            retry_after_secs: None,
            size_limit: true,
        },
        None,
        None,
    );
    assert_eq!(e.code, "ANSWER_TOO_LARGE");
    assert!(e.terminal);
    assert_eq!(e.finish_reason.as_deref(), Some("answer_too_large"));
    assert!(e.message.contains("4MB 상한"), "{}", e.message);
    // 최상위 429(래퍼 없음)도 파서에서 쿨다운까지 이어진다(EK2 결함2).
    let mut parser = crate::stream::SseParser::new();
    let events =
        parser.feed_str("data: {\"code\":429,\"message\":\"한도\",\"retry_after\":420}\n\n");
    let error = match &events[..] {
        [SseEvent::Error(error)] => error.clone(),
        other => panic!("Error 1건이어야 함: {other:?}"),
    };
    let mut c = candidate("cloudflare", None);
    c.cooldown_secs = 30;
    let e = sse_call_error(&c, error, None, Some("900"));
    assert_eq!(e.code, "QUOTA_EXCEEDED");
    assert_eq!(e.retry_after_secs, Some(900), "헤더·본문 큰 쪽 유지");
}

#[test]
fn salvage_oversized_openai_body_rescues_first_100k_chars() {
    // EC2: 2MiB 초과로 잘린 비스트리밍 본문도 전량 폐기하지 않고
    // 앞 100,000자를 상한 구제 부분 답변으로 건진다.
    let body = format!(
        "{{\"choices\":[{{\"message\":{{\"content\":\"{}\"}}}}]}}",
        "\\uac00".repeat(400_000)
    );
    let outcome =
        salvage_oversized_answer(Executor::OpenAiCompat, &body[..MAX_RESPONSE_BYTES]).unwrap();
    assert!(outcome.over_limit);
    assert_eq!(outcome.text.chars().count(), MAX_ANSWER_CHARS);
    assert!(outcome.text.chars().all(|c| c == '가'));
}

#[test]
fn salvage_oversized_cohere_body_keeps_finish_reason() {
    // EC2: Cohere 파트 배열 구제 + 원래 종료 사유 유지.
    let body = format!(
        "{{\"finish_reason\":\"MAX_TOKENS\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}},{{\"type\":\"text\",\"text\":\"{}\"}}]}}}}",
        "가".repeat(60_000),
        "나".repeat(60_000)
    );
    let outcome = salvage_oversized_answer(Executor::CohereChat, &body).unwrap();
    assert!(outcome.over_limit);
    assert_eq!(outcome.text.chars().count(), MAX_ANSWER_CHARS);
    assert_eq!(outcome.finish_reason.as_deref(), Some("MAX_TOKENS"));
}

#[test]
fn salvage_closed_short_answer_in_huge_body_is_complete() {
    // EC2: 본문이 상한 안에서 닫힌 짧은 답변은 거대 본문이어도
    // 완결 답변이다(다른 필드 비대만으로 절단 표식 금지).
    let body = format!(
        "{{\"choices\":[{{\"message\":{{\"content\":\"짧은 답변\"}},\"finish_reason\":\"stop\"}}],\"pad\":\"{}\"}}",
        "x".repeat(MAX_RESPONSE_BYTES)
    );
    let outcome =
        salvage_oversized_answer(Executor::OpenAiCompat, &body[..MAX_RESPONSE_BYTES]).unwrap();
    assert!(!outcome.over_limit);
    assert_eq!(outcome.text, "짧은 답변");
    assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
}

#[test]
fn cohere_stream_over_limit_is_truncation_error_not_success() {
    // EC2: Cohere 스트리밍 상한 구제분은 표시만 하고 절단 표식을
    // 단 실패로 끝나 세션 맥락에 들어가지 않는다.
    let c = candidate("cohere", None);
    let mut received = String::new();
    let mut shown = String::new();
    let mut usage = None;
    let outcome = CallOutcome {
        text: "가".repeat(MAX_ANSWER_CHARS),
        usage: None,
        finish_reason: Some("stop".to_string()),
        over_limit: true,
    };
    let error = super::stream_exec::single_delta_outcome(
        &c,
        outcome,
        &CancelToken::new(),
        &mut |piece| shown.push_str(piece),
        &mut received,
        &mut usage,
    )
    .unwrap_err();
    assert_eq!(error.code, "ANSWER_TOO_LARGE");
    assert!(error.terminal);
    assert_eq!(error.finish_reason.as_deref(), Some("answer_too_large"));
    assert_eq!(received.chars().count(), MAX_ANSWER_CHARS);
    assert_eq!(shown.chars().count(), MAX_ANSWER_CHARS);
}

#[test]
fn real_call_mock_server_huge_json_rescues_partial_answer() {
    // EC2: 2MiB 초과 JSON 성공 응답은 전량 폐기가 아니라 앞
    // 100,000자 상한 구제 부분 답변으로 돌아온다.
    let body = format!(
        "{{\"choices\":[{{\"message\":{{\"content\":\"{}\"}},\"finish_reason\":\"stop\"}}]}}",
        "가".repeat(800_000)
    );
    let (result, _) = real_call_against(200, body);
    let outcome = result.unwrap();
    assert!(outcome.over_limit);
    assert_eq!(outcome.text.chars().count(), MAX_ANSWER_CHARS);
}

#[test]
fn whitespace_wrapped_key_is_trimmed_before_call_ew2() {
    // EW2 결함7: 외부에서 앞뒤 공백이 붙어 저장된 키도 probe
    // (trim 기준 saved)와 같은 기준으로 호출돼야 한다.
    // 설정 세대는 프로세스 전역이라 병렬 시험의 키 변경이 끼면
    // 세대 불일치로 차단될 수 있어, 그 경우만 다시 시도한다.
    for _ in 0..10 {
        let db = Db::open_in_memory().unwrap();
        let groq = candidate("groq", None);
        db.save_key_meta(
            "groq",
            &groq.base_url,
            &groq.model,
            groq.last4.as_deref(),
            false,
        )
        .unwrap();
        let resolver = |_provider: &str| -> Result<Option<String>, String> {
            Ok(Some("  test-key1  ".to_string()))
        };
        let caller = |_c: &Candidate, _m: &[ChatMessage], k: Option<&str>| {
            assert_eq!(k, Some("test-key1"), "호출 키는 trim된 값이어야 함");
            Ok(CallOutcome::text("답변"))
        };
        let mut p = params("auto", false);
        p.key_resolver = Some(&resolver);
        let result = execute(&db, vec![candidate("groq", None)], &p, &caller).unwrap();
        if result.answers.len() == 1 {
            return;
        }
        assert!(
            result.attempts[0].message.contains("전송 준비 중에 바뀌어"),
            "{}",
            result.attempts[0].message
        );
    }
    panic!("세대 경합으로 10회 모두 차단됨");
}

#[test]
fn retry_after_body_fields_match_sse_paths_ti1() {
    // TI1: 비스트림 본문도 SSE 경로와 같은 필드 집합을 본다.
    // 최상위 retryAfterMs·error.headers 지시가 빠져 있었다.
    let e = http_error_full("Groq", 429, r#"{"retryAfterMs":90500}"#, None, 60, None);
    assert_eq!(e.retry_after_secs, Some(91));
    let e = http_error_full(
        "Groq",
        429,
        r#"{"error":{"headers":{"retry-after":"240"}}}"#,
        None,
        60,
        None,
    );
    assert_eq!(e.retry_after_secs, Some(240));
    let e = http_error_full(
        "Groq",
        429,
        r#"{"headers":{"Retry-After":"180"},"error":{"retry-after":30}}"#,
        None,
        60,
        None,
    );
    assert_eq!(e.retry_after_secs, Some(180), "여러 지시 중 큰 쪽");
}

#[test]
fn ollama_auth_none_never_sends_bearer_ti3() {
    // TI3: auth=none(ollama)은 키가 저장돼 있어도 Bearer를
    // 보내지 않는다. 일반 업체는 키가 있을 때만 보낸다.
    let ollama = crate::providers::find("ollama").unwrap();
    assert!(!super::call::should_send_bearer(ollama, Some("secret-key")));
    let groq = crate::providers::find("groq").unwrap();
    assert!(super::call::should_send_bearer(groq, Some("secret-key")));
    assert!(!super::call::should_send_bearer(groq, Some("")));
    assert!(!super::call::should_send_bearer(groq, None));
}
