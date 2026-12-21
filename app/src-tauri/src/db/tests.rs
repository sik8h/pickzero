use super::*;

#[test]
fn usage_counter_counts_real_only() {
    let db = Db::open_in_memory().unwrap();
    assert_eq!(db.today_count("groq").unwrap(), 0);
    let id = db.usage_start("groq", "m", "chat", false, 100).unwrap();
    db.usage_finish(id, "succeeded", Some(200), 10, Some(250))
        .unwrap();
    let id2 = db.usage_start("groq", "m", "chat", false, 50).unwrap();
    db.usage_finish(id2, "failed", Some(429), 10, None).unwrap();
    let mock_id = db.usage_start("groq", "m", "chat", true, 10).unwrap();
    db.usage_finish(mock_id, "mock", None, 1, None).unwrap();
    assert_eq!(db.today_count("groq").unwrap(), 2);
    assert_eq!(db.today_count("gemini").unwrap(), 0);
    // 사용 이벤트: 모의 제외, 토큰 추정은 finish 값(250)/시작 값(50) 유지.
    let events = db.usage_events("groq", 0).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].tokens, 250);
    assert_eq!(events[1].tokens, 50);
    assert!(events[0].ts_unix > 0);
    assert!(db
        .usage_events("groq", now_unix() + 3600)
        .unwrap()
        .is_empty());
}

#[test]
fn migration_adds_usage_columns_to_legacy_db() {
    // 1단계 스키마(ts_unix/tokens_est 없음)로 만든 DB를 열면 컬럼이 추가된다.
    // DT2: pid 고정명 충돌 방지(pid+나노초).
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "pickzero-migration-test-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("legacy.db");
    let _ = std::fs::remove_file(&path);
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE usage (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 provider TEXT NOT NULL, model TEXT NOT NULL, day TEXT NOT NULL,
                 status TEXT NOT NULL, http_status INTEGER, latency_ms INTEGER,
                 purpose TEXT NOT NULL, created_at TEXT NOT NULL
             );
             INSERT INTO usage(provider, model, day, status, purpose, created_at)
             VALUES('groq', 'm', '2026-12-17', 'succeeded', 'chat', '2026-12-17T00:00:00Z');",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    // EI2 결함2: 옛 행은 created_at에서 ts_unix를 복원해 이벤트
    // 집계에 정확한 순간으로 들어간다(종전 day 기준 과다·과소 해소).
    let events = db.usage_events("groq", 0).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].ts_unix,
        parse_iso_unix("2026-12-17T00:00:00Z").unwrap()
    );
    let id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    db.usage_finish(id, "succeeded", Some(200), 1, Some(20))
        .unwrap();
    assert_eq!(db.usage_events("groq", 0).unwrap().len(), 2);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_roundtrip_and_defaults() {
    let db = Db::open_in_memory().unwrap();
    let s = db.settings().unwrap();
    assert_eq!(s, Settings::default());
    assert!(!s.save_body, "본문 기본 미저장");
    db.set_setting("theme", "dark").unwrap();
    db.set_setting("mock_mode", "1").unwrap();
    let s = db.settings().unwrap();
    assert_eq!(s.theme, "dark");
    assert!(s.mock_mode);
}

#[test]
fn privacy_first_damaged_value_falls_back_to_on() {
    // AM2+BZ2 결함7: 손상값이 개인정보 우선을 조용히 끄면 안 된다.
    // 명시적 "0"만 꺼짐이고, 그 밖의 무효값은 기본 켜짐으로 폴백한다.
    let db = Db::open_in_memory().unwrap();
    assert!(db.settings().unwrap().privacy_first, "기본 켜짐");
    db.set_setting("privacy_first", "0").unwrap();
    assert!(!db.settings().unwrap().privacy_first, "명시적 0은 꺼짐");
    for damaged in ["", "2", "true", "garbage", " 0"] {
        db.set_setting("privacy_first", damaged).unwrap();
        assert!(
            db.settings().unwrap().privacy_first,
            "손상값 {damaged:?}은 켜짐으로 폴백"
        );
    }
    db.set_setting("privacy_first", "1").unwrap();
    assert!(db.settings().unwrap().privacy_first);
}

#[test]
fn settings_corrupt_stored_types_normalize_and_overwrite_repairs() {
    // DU2 자가복구: INTEGER·BLOB 등 타입이 손상된 설정 행이 있어도
    // 조회가 실패하지 않고 안전한 기본값으로 정규화되며, 다음
    // 저장이 손상 행을 덮어써 복구한다.
    let db = Db::open_in_memory().unwrap();
    {
        let conn = db.lock_conn().unwrap();
        conn.execute(
            "INSERT INTO settings(key, value, updated_at)
             VALUES('theme', X'00FF', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings(key, value, updated_at)
             VALUES('save_body', 1, '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings(key, value, updated_at)
             VALUES('developer_mode', 'garbage', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings(key, value, updated_at)
             VALUES('privacy_first', X'00', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
    }
    let s = db.settings().unwrap();
    assert_eq!(s.theme, "system", "손상 테마는 기본값");
    assert!(s.save_body, "INTEGER 1은 켜짐으로 정규화");
    assert!(!s.developer_mode, "무효값은 꺼짐");
    assert!(s.privacy_first, "손상값에서 개인정보 우선 fail-open 금지");
    // 손상 행 덮어쓰기 저장 허용: 저장 뒤에는 저장값이 읽힌다.
    db.set_settings_batch(&[("theme", "dark"), ("save_body", "0")])
        .unwrap();
    let s = db.settings().unwrap();
    assert_eq!(s.theme, "dark");
    assert!(!s.save_body);
}

#[test]
fn provider_state_transitions() {
    let db = Db::open_in_memory().unwrap();
    db.save_key_meta("groq", "https://x", "m", Some("ab12"), false)
        .unwrap();
    let st = db.provider_state("groq").unwrap();
    assert_eq!(st.last4.as_deref(), Some("ab12"));
    db.set_disabled("groq", Some("PAYMENT_REQUIRED:402"))
        .unwrap();
    db.set_cooldown("groq", Some("2999-01-01T00:00:00Z"))
        .unwrap();
    let st = db.provider_state("groq").unwrap();
    assert!(st.disabled_reason.is_some());
    assert!(st.cooldown_until.is_some());
    // 키 재저장은 수동 복구 경로로 비활성·쿨다운을 푼다.
    db.save_key_meta("groq", "https://x", "m", Some("cd34"), false)
        .unwrap();
    let st = db.provider_state("groq").unwrap();
    assert!(st.disabled_reason.is_none());
    assert!(st.cooldown_until.is_none());
    db.clear_key_meta("groq").unwrap();
    assert!(db.provider_state("groq").unwrap().last4.is_none());
}

#[test]
fn history_preview_meta_and_delete() {
    let db = Db::open_in_memory().unwrap();
    let id = db
        .history_insert(
            "general",
            "groq",
            "m",
            "success",
            "일반 대화 · Groq · m",
            None,
        )
        .unwrap();
    assert_eq!(db.history_body(id).unwrap(), None);
    let list = db.history_list(10).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(db.history_delete_one(id).unwrap(), 1);
    db.history_insert("general", "groq", "m", "success", "p", Some("본문"))
        .unwrap();
    assert_eq!(db.history_clear().unwrap(), 1);
    assert!(db.history_list(10).unwrap().is_empty());
}

#[test]
fn usage_sums_match_event_summarize_windows() {
    // 집계 SQL(BA2)이 이벤트 전량 집계(summarize_windows)와 같은
    // 값을 내는지 경계 케이스로 대조한다: 분 창 경계, 달력일·
    // 태평양·24시간 롤링, 달력월·31일 롤링, 누적, 모의·옛 행 제외,
    // 음수 토큰 0 처리, 미래 시각 보수 포함.
    let db = Db::open_in_memory().unwrap();
    let month_start = 1_800_000_000;
    let now = month_start + 30;
    let utc_day = month_start;
    let rows: [(i64, Option<i64>, &str); 9] = [
        (now - 20, Some(500), "succeeded"), // 지난달 말이지만 분 창 안
        (now - 60, Some(100), "succeeded"), // 분 창 경계(제외)
        (now - 61, Some(100), "succeeded"),
        (now - 90_000, Some(700), "failed"), // 24시간 롤링 밖, 31일 안
        (month_start - 40 * 86_400, Some(900), "succeeded"), // 누적만
        (now + 3600, Some(50), "started"),   // 미래 시각 보수 포함
        (now - 10, Some(-30), "succeeded"),  // 음수 토큰은 0으로
        (now - 10, Some(10_000), "mock"),    // 모의 제외
        (now - 10, None, "succeeded"),       // 토큰 없음은 0
    ];
    {
        let conn = db.lock().unwrap();
        for (ts, tokens, status) in rows {
            conn.execute(
                "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix, tokens_est)
                 VALUES('groq', 'm', '2027-01-15', ?1, 'chat', 'x', ?2, ?3)",
                params![status, ts, tokens],
            )
            .unwrap();
        }
        // ts_unix 없는 옛 행(SU1): 토큰이 없어 tpd·누적은 그대로고
        // 월간 요청수에만 1건 더해진다(종전 0 과소계수 정정).
        conn.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at)
             VALUES('groq', 'm', '2027-01-15', 'succeeded', 'chat', 'x')",
            [],
        )
        .unwrap();
    }
    let boundaries = crate::quota::day_boundaries(now, utc_day);
    let sums = db
        .usage_sums("groq", now, month_start, &boundaries)
        .unwrap();
    let events = db.usage_events("groq", 0).unwrap();
    for reset in [
        crate::quota::ResetKind::UtcMidnight,
        crate::quota::ResetKind::PacificMidnight,
        crate::quota::ResetKind::Monthly,
        crate::quota::ResetKind::Unknown,
    ] {
        let mut expected =
            crate::quota::summarize_windows(&events, now, utc_day, month_start, reset);
        expected.monthly_requests_used += 1;
        assert_eq!(sums.to_quota_usage(reset), expected, "{reset:?}");
    }
    // 전 업체 일괄 집계도 같은 값을 낸다.
    let all = db.usage_sums_all(now, month_start, &boundaries).unwrap();
    assert_eq!(all.get("groq"), Some(&sums));
    // 기록 없는 업체는 0 집계다.
    let empty = db
        .usage_sums("gemini", now, month_start, &boundaries)
        .unwrap();
    assert_eq!(empty.cumulative_tokens_used, 0);
    assert_eq!(empty.day_windows.len(), boundaries.len());
}

fn temp_db_path(tag: &str) -> std::path::PathBuf {
    // DT2: 초 단위 시각(now_unix)만으로는 같은 초 병렬 호출이 충돌한다.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "pickzero-{tag}-test-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("shared.db")
}

#[test]
fn two_connections_same_file_reserve_atomically() {
    // 앱 2개 실행 흉내: 같은 DB 파일에 연결 2개를 열고 rpm=1 사전검사+
    // 예약을 동시에 시도하면 BEGIN IMMEDIATE로 1건만 예약돼야 한다.
    let path = temp_db_path("reserve");
    let dbs = [
        std::sync::Arc::new(Db::open(&path).unwrap()),
        std::sync::Arc::new(Db::open(&path).unwrap()),
    ];
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let results: Vec<Result<(i64, bool), String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = dbs
            .iter()
            .map(|db| {
                let db = std::sync::Arc::clone(db);
                let barrier = std::sync::Arc::clone(&barrier);
                scope.spawn(move || {
                    barrier.wait();
                    let now = now_unix();
                    db.usage_reserve_atomic(
                        "groq",
                        "m",
                        "chat",
                        false,
                        10,
                        now,
                        utc_month_start_unix(),
                        &crate::quota::day_boundaries(now, utc_day_start_unix()),
                        |sums, _today| {
                            // 트랜잭션을 쥔 채 잠깐 머물러 겹침을 강제한다.
                            std::thread::sleep(std::time::Duration::from_millis(50));
                            if sums.rpm_used == 0 {
                                Ok(false)
                            } else {
                                Err("rpm 한도".to_string())
                            }
                        },
                    )
                    .unwrap()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let reserved = results.iter().filter(|r| r.is_ok()).count();
    let blocked = results.iter().filter(|r| r.is_err()).count();
    assert_eq!((reserved, blocked), (1, 1), "{results:?}");
    assert_eq!(dbs[0].today_count("groq").unwrap(), 1);
    assert_eq!(dbs[1].usage_events("groq", 0).unwrap().len(), 1);
    drop(dbs);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn stream_lease_caps_across_connections_and_expires() {
    // 두 연결(두 프로세스 흉내) 합산 상한 2, 반납·만료 후 재획득 가능.
    let path = temp_db_path("lease");
    let a = Db::open(&path).unwrap();
    let b = Db::open(&path).unwrap();
    assert!(a.stream_lease_acquire("a-1", 2, 600).unwrap());
    assert!(b.stream_lease_acquire("b-1", 2, 600).unwrap());
    assert!(!a.stream_lease_acquire("a-2", 2, 600).unwrap());
    assert!(!b.stream_lease_acquire("b-2", 2, 600).unwrap());
    b.stream_lease_release("b-1").unwrap();
    assert!(a.stream_lease_acquire("a-2", 2, 600).unwrap());
    // 만료된 리스(ttl 음수)는 다음 획득 때 회수된다.
    a.stream_lease_release("a-1").unwrap();
    a.stream_lease_release("a-2").unwrap();
    assert!(a.stream_lease_acquire("dead", 2, -1).unwrap());
    assert!(b.stream_lease_acquire("b-3", 2, 600).unwrap());
    assert!(b.stream_lease_acquire("b-4", 2, 600).unwrap());
    drop(a);
    drop(b);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn fresh_db_migrates_to_supported_version_without_body_tables() {
    let db = Db::open_in_memory().unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    let conn = db.lock().unwrap();
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type='table'
             AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(tables.iter().any(|t| t == "routing_log"), "{tables:?}");
    // 본문 미저장 원칙: 대화 본문 테이블은 만들지 않는다.
    assert!(!tables.iter().any(|t| t == "conversations"), "{tables:?}");
    assert!(!tables.iter().any(|t| t == "messages"), "{tables:?}");
    // routing_log에도 본문 컬럼이 없다.
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(routing_log)")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        columns,
        [
            "id",
            "ts",
            "ts_unix",
            "specialty",
            "confidence",
            "candidates_json",
            "chosen_provider",
            "latency_ms",
            "success",
            "http_status",
            "request_id",
            "provider",
            "model",
            "score",
            "status"
        ]
    );
}

#[test]
fn legacy_db_upgrades_with_backup_and_keeps_data() {
    // user_version 도입 전 DB(테이블만 있음)는 v1로 간주해 백업 후 최신(v3)으로 올린다.
    let path = temp_db_path("legacy-upgrade");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL,
                                   updated_at TEXT NOT NULL);
             INSERT INTO settings VALUES('theme', 'dark', '2026-12-17T00:00:00Z');",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    assert_eq!(db.settings().unwrap().theme, "dark", "기존 데이터 보존");
    let backup = path.with_file_name("shared.db.bak-1");
    assert!(backup.exists(), "마이그레이션 전 백업 파일 존재");
    // 백업본은 승격 전 상태(user_version=0, routing_log 없음)다.
    {
        let conn = Connection::open(&backup).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 0);
    }
    drop(db);
    // 이미 최신 버전이면 다시 열어도 새 백업을 만들지 않는다.
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    assert!(!path.with_file_name("shared.db.bak-2").exists());
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn newer_db_version_is_refused_untouched() {
    let path = temp_db_path("future-version");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL,
                                   updated_at TEXT NOT NULL);
             PRAGMA user_version = 99;",
        )
        .unwrap();
    }
    let err = Db::open(&path).err().expect("새 버전 DB는 거부돼야 한다");
    assert!(err.contains("새 버전"), "{err}");
    assert!(!path.with_file_name("shared.db.bak-99").exists());
    let conn = Connection::open(&path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 99, "거부 시 DB를 변경하지 않는다");
    drop(conn);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn backup_failure_aborts_migration() {
    // 백업을 만들 수 없으면 마이그레이션 중단, 버전 유지.
    // EX2 결함23 이후 백업 이름 하나가 막힌 것만으로는 세대
    // 접미사로 우회하므로 후보 이름 전부를 디렉터리로 막는다.
    let path = temp_db_path("backup-fail");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL,
                                   updated_at TEXT NOT NULL);",
        )
        .unwrap();
    }
    std::fs::create_dir_all(path.with_file_name("shared.db.bak-1")).unwrap();
    for generation in 2..=1000 {
        std::fs::create_dir_all(path.with_file_name(format!("shared.db.bak-1-{generation}")))
            .unwrap();
    }
    let err = Db::open(&path).err().expect("백업 실패 시 중단돼야 한다");
    assert!(err.contains("백업"), "{err}");
    let conn = Connection::open(&path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 0, "중단 시 승격되지 않는다");
    let routing_tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='routing_log'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(routing_tables, 0);
    drop(conn);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn corrupt_file_is_refused_by_integrity_check() {
    let path = temp_db_path("corrupt");
    std::fs::write(&path, b"this is not a sqlite database file at all").unwrap();
    assert!(Db::open(&path).is_err(), "깨진 파일은 열기를 거부한다");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn routing_record_and_stats() {
    let db = Db::open_in_memory().unwrap();
    // 질문 2건(req-1: 실패→성공 2시도, req-2: 차단 1시도).
    let base = RoutingRecord {
        request_id: Some("req-1".to_string()),
        specialty: "coding".to_string(),
        confidence: Some(0.9),
        candidates: vec!["groq".to_string(), "gemini".to_string()],
        provider: Some("groq".to_string()),
        model: Some("openai/gpt-oss-120b".to_string()),
        score: Some(101.5),
        status: "failed".to_string(),
        chosen_provider: None,
        latency_ms: Some(100),
        success: false,
        http_status: Some(429),
    };
    db.record_routing(&base).unwrap();
    db.record_routing(&RoutingRecord {
        provider: Some("gemini".to_string()),
        model: Some("gemini-3.5-flash-lite".to_string()),
        score: Some(98.0),
        status: "success".to_string(),
        chosen_provider: Some("gemini".to_string()),
        latency_ms: Some(300),
        success: true,
        http_status: Some(200),
        ..base.clone()
    })
    .unwrap();
    db.record_routing(&RoutingRecord {
        request_id: Some("req-2".to_string()),
        specialty: "general".to_string(),
        confidence: None,
        provider: None,
        model: None,
        score: None,
        status: "blocked".to_string(),
        latency_ms: Some(0),
        http_status: None,
        ..base.clone()
    })
    .unwrap();
    // 후보 전체 순서는 JSON 배열 그대로, chosen은 성공 행에만 있다.
    {
        let conn = db.lock().unwrap();
        let json: String = conn
            .query_row(
                "SELECT candidates_json FROM routing_log ORDER BY id LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(json, r#"["groq","gemini"]"#);
        let chosen: Vec<Option<String>> = conn
            .prepare("SELECT chosen_provider FROM routing_log ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            chosen,
            [None, Some("gemini".to_string()), None],
            "chosen은 성공 시만"
        );
    }
    let stats = db.routing_stats(0).unwrap();
    assert_eq!((stats.total, stats.succeeded, stats.failed), (3, 1, 2));
    // 질문 수는 시도 수와 따로 센다(하루 질문 수 측정).
    assert_eq!(stats.questions, 2);
    assert_eq!(stats.questions_today, 2);
    assert_eq!(stats.by_day.len(), 1);
    assert_eq!(stats.by_day[0].questions, 2);
    // 날짜별 시도는 실제 호출 완료만 센다(EU2 결함5, 차단 제외).
    assert_eq!(stats.by_day[0].attempts, 2);
    // 성공률 분모는 실제 호출 완료(failed+success)만: 차단 1건 분리.
    assert_eq!((stats.eligible_total, stats.eligible_succeeded), (2, 1));
    assert_eq!(
        (
            stats.excluded_blocked,
            stats.excluded_cancelled,
            stats.excluded_mock,
            stats.excluded_test
        ),
        (1, 0, 0, 0)
    );
    assert!((stats.success_rate - 0.5).abs() < 1e-9);
    assert!(!stats.generated_at.is_empty());
    // 평균 지연도 실제 호출 완료만(EU2 결함5).
    assert_eq!(stats.avg_latency_ms, Some(200.0));
    assert!((stats.avg_confidence.unwrap() - 0.9).abs() < 1e-9);
    assert_eq!(stats.by_provider.len(), 2, "시도 업체 기준 집계");
    assert_eq!(
        stats.by_specialty.len(),
        1,
        "분야별은 실제 호출 완료만(EU2)"
    );
    let statuses: Vec<&str> = stats.by_status.iter().map(|s| s.status.as_str()).collect();
    assert_eq!(statuses.len(), 3);
    for expected in ["failed", "success", "blocked"] {
        assert!(statuses.contains(&expected), "{statuses:?}");
    }
    // 미래 기준 조회는 비어 있다(questions_today는 오늘 기준 유지).
    let future = db.routing_stats(now_unix() + 3600).unwrap();
    assert_eq!((future.total, future.questions), (0, 0));
    assert_eq!(future.questions_today, 2);
    // 잘못된 입력은 거부한다.
    assert!(db
        .record_routing(&RoutingRecord {
            confidence: Some(1.5),
            ..base.clone()
        })
        .is_err());
    assert!(db
        .record_routing(&RoutingRecord {
            specialty: " ".to_string(),
            ..base.clone()
        })
        .is_err());
    assert!(db
        .record_routing(&RoutingRecord {
            latency_ms: Some(-1),
            ..base.clone()
        })
        .is_err());
    // 실패인데 chosen이 있으면 거부, 모르는 status도 거부.
    assert!(db
        .record_routing(&RoutingRecord {
            chosen_provider: Some("groq".to_string()),
            ..base.clone()
        })
        .is_err());
    assert!(db
        .record_routing(&RoutingRecord {
            status: "unknown_status".to_string(),
            ..base.clone()
        })
        .is_err());
    assert_eq!(
        db.routing_stats(0).unwrap().total,
        3,
        "거부된 기록은 안 남는다"
    );
    // 취소·모의·업체 테스트 성공은 분모를 오염시키지 않는다(AW2/BT2).
    for (status, specialty, success) in [
        ("cancelled", "coding", false),
        ("mock", "coding", true),
        ("success", "provider_test", true),
    ] {
        db.record_routing(&RoutingRecord {
            request_id: Some(format!("req-{status}")),
            specialty: specialty.to_string(),
            status: status.to_string(),
            success,
            chosen_provider: success.then(|| "groq".to_string()),
            ..base.clone()
        })
        .unwrap();
    }
    let stats = db.routing_stats(0).unwrap();
    assert_eq!(stats.total, 6);
    assert_eq!((stats.eligible_total, stats.eligible_succeeded), (2, 1));
    assert_eq!(
        (
            stats.excluded_blocked,
            stats.excluded_cancelled,
            stats.excluded_mock,
            stats.excluded_test
        ),
        (1, 1, 1, 1)
    );
    assert!((stats.success_rate - 0.5).abs() < 1e-9);
}

#[test]
fn blocked_routing_records_are_rate_limited_per_minute() {
    // EQ2 결함2: 분당 상한을 넘는 blocked 기록은 생략(Ok(0))되고,
    // 다른 상태 기록은 계속 남는다.
    let db = Db::open_in_memory().unwrap();
    let base = RoutingRecord {
        request_id: Some("req-blocked".to_string()),
        specialty: "general".to_string(),
        confidence: None,
        candidates: vec![],
        provider: None,
        model: None,
        score: None,
        status: "blocked".to_string(),
        chosen_provider: None,
        latency_ms: Some(0),
        success: false,
        http_status: None,
    };
    for i in 0..super::routing::BLOCKED_RECORD_LIMIT_PER_MINUTE {
        let id = db
            .record_routing(&RoutingRecord {
                request_id: Some(format!("req-blocked-{i}")),
                ..base.clone()
            })
            .unwrap();
        assert!(id > 0, "{i}번째 차단기록은 남는다");
    }
    assert_eq!(db.record_routing(&base).unwrap(), 0, "상한 초과 생략");
    assert_eq!(db.record_routing(&base).unwrap(), 0, "계속 생략");
    let failed_id = db
        .record_routing(&RoutingRecord {
            status: "failed".to_string(),
            provider: Some("groq".to_string()),
            ..base.clone()
        })
        .unwrap();
    assert!(failed_id > 0, "blocked 아닌 기록은 제한 없음");
    let stats = db.routing_stats(0).unwrap();
    assert_eq!(
        stats.total,
        super::routing::BLOCKED_RECORD_LIMIT_PER_MINUTE + 1
    );
}

#[test]
fn routing_stats_excludes_future_rows_from_all_queries() {
    // DJ2 결함4: 미래 행이 총합·질문·오늘·업체·분야·상태·날짜별·
    // 성공률 분모 7종 쿼리 어디에도 세어지지 않는다.
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    let insert =
        |ts_unix: i64, req: &str, provider: &str, specialty: &str, status: &str, success: i64| {
            let conn = db.lock().unwrap();
            conn.execute(
                "INSERT INTO routing_log(ts, ts_unix, specialty, confidence, candidates_json,
                                     chosen_provider, latency_ms, success, http_status,
                                     request_id, provider, model, score, status)
             VALUES(?1, ?2, ?3, 0.5, '[]', NULL, 100, ?4, NULL, ?5, ?6, 'm', NULL, ?7)",
                params![
                    iso_at_unix(ts_unix),
                    ts_unix,
                    specialty,
                    success,
                    req,
                    provider,
                    status
                ],
            )
            .unwrap();
        };
    insert(
        utc_day_start_unix_at(now),
        "req-past",
        "groq",
        "coding",
        "success",
        1,
    );
    // 내일·먼 미래 행: 업체·분야·상태를 다르게 둬 분해 오염을 잡는다.
    insert(
        now + 86_400,
        "req-future",
        "future-provider",
        "future-field",
        "failed",
        0,
    );
    insert(
        now + 400 * 86_400,
        "req-far",
        "future-provider",
        "future-field",
        "blocked",
        0,
    );
    let stats = db.routing_stats_at(0, now).unwrap();
    assert_eq!((stats.total, stats.succeeded, stats.failed), (1, 1, 0));
    assert_eq!((stats.questions, stats.questions_today), (1, 1));
    assert_eq!((stats.eligible_total, stats.eligible_succeeded), (1, 1));
    assert_eq!(stats.excluded_blocked, 0);
    assert_eq!(stats.by_provider.len(), 1);
    assert_eq!(stats.by_provider[0].provider, "groq");
    assert_eq!(stats.by_specialty.len(), 1);
    assert_eq!(stats.by_specialty[0].specialty, "coding");
    assert_eq!(stats.by_status.len(), 1);
    assert_eq!(stats.by_status[0].status, "success");
    assert_eq!(stats.by_day.len(), 1);
    assert_eq!(stats.by_day[0].attempts, 1);
    assert!((stats.success_rate - 1.0).abs() < 1e-9);
}

#[test]
fn v2_routing_log_migrates_to_v3_backfilling_status_and_provider() {
    // v2 DB(routing_log 구컬럼, 실패 행 chosen=시도 업체)를 열면
    // 백업(bak-2) 뒤 v3로 올라가고 status/provider가 채워지며
    // 실패 행 chosen은 비워진다.
    let path = temp_db_path("v2-to-v3");
    {
        let conn = Connection::open(&path).unwrap();
        // 시작 시 보존 정리(400일)에 지워지지 않게 최근 시각을 쓴다.
        let now = now_unix();
        conn.execute_batch(&format!(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL,
                                   updated_at TEXT NOT NULL);
             CREATE TABLE routing_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts TEXT NOT NULL, ts_unix INTEGER NOT NULL,
                 specialty TEXT NOT NULL, confidence REAL,
                 candidates_json TEXT NOT NULL, chosen_provider TEXT,
                 latency_ms INTEGER, success INTEGER NOT NULL,
                 http_status INTEGER);
             INSERT INTO routing_log(ts, ts_unix, specialty, confidence,
                 candidates_json, chosen_provider, latency_ms, success, http_status)
             VALUES('2026-12-18T00:00:00Z', {now}, 'general', NULL,
                    '[\"groq\"]', 'groq', 10, 0, 429),
                   ('2026-12-18T00:01:00Z', {now}, 'general', 0.8,
                    '[\"groq\",\"gemini\"]', 'gemini', 20, 1, 200);
             PRAGMA user_version = 2;"
        ))
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    assert!(path.with_file_name("shared.db.bak-2").exists(), "v2 백업");
    let conn = db.lock().unwrap();
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = conn
        .prepare("SELECT provider, chosen_provider, status FROM routing_log ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        [
            (Some("groq".to_string()), None, Some("failed".to_string())),
            (
                Some("gemini".to_string()),
                Some("gemini".to_string()),
                Some("success".to_string())
            ),
        ]
    );
    drop(conn);
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn prune_old_usage_keeps_recent_and_month_window() {
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    {
        let conn = db.lock().unwrap();
        let old_ts = now - (USAGE_RETENTION_DAYS + 1) * 86_400;
        let recent_ts = now - 30 * 86_400;
        conn.execute_batch(&format!(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('groq', 'm', '2025-01-01', 'succeeded', 'chat', 'x', {old_ts});
             INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('groq', 'm', '2025-01-01', 'succeeded', 'chat', 'x', NULL);
             INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('groq', 'm', '{}', 'succeeded', 'chat', 'x', {recent_ts});",
            today_utc()
        ))
        .unwrap();
    }
    // 월간 한도 계산 기간을 지우는 짧은 보존기간은 거부한다.
    assert!(db.prune_old_usage(30).is_err());
    assert_eq!(db.prune_old_usage(USAGE_RETENTION_DAYS).unwrap(), 2);
    assert_eq!(
        db.usage_events("groq", 0).unwrap().len(),
        1,
        "최근 행은 보존"
    );
    assert_eq!(db.prune_old_usage(USAGE_RETENTION_DAYS).unwrap(), 0);
}

#[test]
fn prune_old_routing_log_keeps_recent_400_days() {
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    {
        let conn = db.lock().unwrap();
        let old_ts = now - (ROUTING_LOG_RETENTION_DAYS + 1) * 86_400;
        let recent_ts = now - 30 * 86_400;
        conn.execute_batch(&format!(
            "INSERT INTO routing_log(ts, ts_unix, specialty, candidates_json, success)
             VALUES('x', {old_ts}, 'general', '[]', 1);
             INSERT INTO routing_log(ts, ts_unix, specialty, candidates_json, success)
             VALUES('x', {recent_ts}, 'general', '[]', 1);"
        ))
        .unwrap();
    }
    assert!(db.prune_old_routing_log(0).is_err());
    assert_eq!(
        db.prune_old_routing_log(ROUTING_LOG_RETENTION_DAYS)
            .unwrap(),
        1
    );
    assert_eq!(db.routing_stats(0).unwrap().total, 1, "최근 행은 보존");
    assert_eq!(
        db.prune_old_routing_log(ROUTING_LOG_RETENTION_DAYS)
            .unwrap(),
        0
    );
}

#[test]
fn secure_delete_is_on_for_db_connection() {
    let db = Db::open_in_memory().unwrap();
    let conn = db.lock().unwrap();
    let value: i64 = conn
        .query_row("PRAGMA secure_delete", [], |row| row.get(0))
        .unwrap();
    assert_eq!(value, 1, "secure_delete=ON");
}

#[test]
fn delete_all_and_memory_clear_leave_no_marker_in_db_or_wal() {
    // 전부삭제·메모리 clear 뒤 본문 마커가 DB/WAL 파일 바이트에 남지 않는다
    // (secure_delete + wal_checkpoint(TRUNCATE)).
    let path = temp_db_path("physical-delete");
    let marker = "PICKZERO-PHYSICAL-DELETE-MARKER-9f27c1";
    let db = Db::open(&path).unwrap();
    db.history_insert(
        "general",
        "groq",
        "m",
        "success",
        "p",
        Some(&format!("{marker} {}", "x".repeat(4096))),
    )
    .unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO preferences(code, weight, updated_at) VALUES(?1, 1.0, '2026-01-01T00:00:00Z')",
            params![marker],
        )
        .unwrap();
    }
    assert_eq!(db.history_clear().unwrap(), 1);
    let cleared = crate::memory::memory_clear(&db).unwrap();
    // 마커 코드는 유효 분야 코드가 아니라 정규화 뷰 건수(SB UD2
    // 확인 문구 기준)에는 세지 않는다. 물리 삭제는 아래 마커
    // 부재로 검증한다.
    assert_eq!(cleared.deleted_preferences, 0);
    // 연결을 닫기 전에 검사한다(종료 체크포인트에 기대지 않음).
    let wal = path.with_file_name("shared.db-wal");
    for file in [&path, &wal] {
        if let Ok(bytes) = std::fs::read(file) {
            assert!(
                !bytes
                    .windows(marker.len())
                    .any(|window| window == marker.as_bytes()),
                "{}에 삭제 마커 잔존",
                file.display()
            );
        }
    }
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn migration_backup_prune_keeps_recent_two_and_just_created() {
    let path = temp_db_path("backup-prune");
    let dir = path.parent().unwrap().to_path_buf();
    // 기존 백업 3개 + 패턴 밖 파일/디렉터리(건드리지 않아야 한다).
    for name in [
        "shared.db.bak-0",
        "shared.db.bak-5",
        "shared.db.bak-6",
        "shared.db.bak-x",
        "other.db.bak-0",
    ] {
        std::fs::write(dir.join(name), b"old").unwrap();
    }
    std::fs::create_dir_all(dir.join("shared.db.bak-7")).unwrap();
    // 방금 만든 백업(bak-1)은 더 새 백업이 있어도 보존되고, 나머지는
    // 최신 1개(bak-6)만 남아 합계 상한 2개를 지킨다.
    std::fs::write(dir.join("shared.db.bak-1"), b"just-created").unwrap();
    Db::prune_old_migration_backups(&path, &dir.join("shared.db.bak-1"));
    assert!(dir.join("shared.db.bak-1").exists(), "방금 만든 백업 보존");
    assert!(dir.join("shared.db.bak-6").exists(), "직전 최신 백업 보존");
    assert!(!dir.join("shared.db.bak-5").exists(), "상한 초과 정리");
    assert!(!dir.join("shared.db.bak-0").exists(), "상한 초과 정리");
    assert!(dir.join("shared.db.bak-x").exists(), "패턴 밖 파일 보존");
    assert!(dir.join("other.db.bak-0").exists(), "다른 DB 백업 보존");
    assert!(dir.join("shared.db.bak-7").is_dir(), "디렉터리 보존");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn send_lease_slots_and_cooldown_cas() {
    // T2: 비교 슬롯 전부 획득 시 추가 획득 불가, 반납 후 가능.
    // 쿨다운 CAS는 기대값과 같을 때만 지운다.
    let db = Db::open_in_memory().unwrap();
    assert!(db.send_lease_acquire_slots("send-a", 2, 2, 600).unwrap());
    assert!(!db.send_lease_acquire_slots("send-b", 1, 2, 600).unwrap());
    db.send_lease_release_slots("send-a").unwrap();
    assert!(db.send_lease_acquire_slots("send-b", 1, 2, 600).unwrap());
    db.send_lease_release_slots("send-b").unwrap();

    // 쿨다운 상한(24시간, SU5) 안의 미래 값으로 둔다.
    let until = iso_at_unix(now_unix() + 3600);
    db.set_cooldown("groq", Some(&until)).unwrap();
    db.clear_cooldown_if_unchanged("groq", None).unwrap();
    assert!(db.provider_state("groq").unwrap().cooldown_until.is_some());
    db.clear_cooldown_if_unchanged("groq", Some(&until)).unwrap();
    assert!(db.provider_state("groq").unwrap().cooldown_until.is_none());
}

#[test]
fn health_transition_cas_snapshot_and_cooldown_max() {
    // BE2: 옛 스냅샷(last4·주소·모델 불일치)의 401·429 전이는 새
    // 키에 적용되지 않고, 쿨다운은 MAX 유지라 짧은 값으로 안 덮인다.
    let db = Db::open_in_memory().unwrap();
    // 쿨다운 상한(24시간, SU5) 안의 긴 미래 값으로 둔다.
    let long_until = iso_at_unix(now_unix() + 3600);
    db.save_key_meta(
        "groq",
        "https://new.example/v1",
        "model-new",
        Some("9999"),
        false,
    )
    .unwrap();
    // 옛 시도 스냅샷으로 비활성·쿨다운 전이 시도 -> 둘 다 건너뜀.
    assert!(!db
        .set_disabled_if_snapshot(
            "groq",
            "KEY_INVALID:옛 키 거부",
            "https://old.example/v1",
            "model-old",
            Some("1111"),
            None,
            "https://old.example/v1",
            "model-old",
        )
        .unwrap());
    assert!(!db
        .set_cooldown_if_snapshot_max(
            "groq",
            &long_until,
            "https://old.example/v1",
            "model-old",
            Some("1111"),
            None,
            "https://old.example/v1",
            "model-old",
        )
        .unwrap());
    let st = db.provider_state("groq").unwrap();
    assert!(st.disabled_reason.is_none(), "새 키 비활성 오염 금지");
    assert!(st.cooldown_until.is_none(), "새 키 쿨다운 오염 금지");

    // 현재 스냅샷 전이는 적용되고, 긴 쿨다운 뒤 짧은 쿨다운은 유지된다.
    assert!(db
        .set_cooldown_if_snapshot_max(
            "groq",
            &long_until,
            "https://new.example/v1",
            "model-new",
            Some("9999"),
            None,
            "https://def.example/v1",
            "model-def",
        )
        .unwrap());
    assert!(db
        .set_cooldown_if_snapshot_max(
            "groq",
            "2000-01-01T00:00:00Z",
            "https://new.example/v1",
            "model-new",
            Some("9999"),
            None,
            "https://def.example/v1",
            "model-def",
        )
        .unwrap());
    assert_eq!(
        db.provider_state("groq").unwrap().cooldown_until.as_deref(),
        Some(long_until.as_str()),
        "긴 쿨다운 MAX 유지"
    );
    // 옛 스냅샷의 성공 해제도 새 설정을 건드리지 않는다.
    assert!(!db
        .clear_cooldown_if_unchanged_snapshot(
            "groq",
            Some(long_until.as_str()),
            "https://old.example/v1",
            "model-old",
            Some("1111"),
            None,
            "https://old.example/v1",
            "model-old",
        )
        .unwrap());
    assert!(db.provider_state("groq").unwrap().cooldown_until.is_some());
}

#[test]
fn health_transition_cas_includes_config_generation() {
    // DF2 결함5: 주소·모델·last4가 같아도 키만 교체하면 세대가
    // 올라, 옛 세대의 비활성·쿨다운·해제 전이가 새 키에 적용되지
    // 않는다.
    let db = Db::open_in_memory().unwrap();
    db.save_key_meta(
        "groq",
        "https://same.example/v1",
        "model-same",
        Some("9999"),
        false,
    )
    .unwrap();
    let old_generation = db.provider_state("groq").unwrap().config_generation;
    // 같은 주소·모델·last4로 키만 교체한 상황.
    db.save_key_meta(
        "groq",
        "https://same.example/v1",
        "model-same",
        Some("9999"),
        false,
    )
    .unwrap();
    let new_generation = db.provider_state("groq").unwrap().config_generation;
    assert_eq!(new_generation, old_generation + 1);
    assert!(!db
        .set_disabled_if_snapshot(
            "groq",
            "KEY_INVALID:옛 키 거부",
            "https://same.example/v1",
            "model-same",
            Some("9999"),
            Some(old_generation),
            "https://def.example/v1",
            "model-def",
        )
        .unwrap());
    assert!(!db
        .set_cooldown_if_snapshot_max(
            "groq",
            "2999-01-01T00:00:00Z",
            "https://same.example/v1",
            "model-same",
            Some("9999"),
            Some(old_generation),
            "https://def.example/v1",
            "model-def",
        )
        .unwrap());
    let st = db.provider_state("groq").unwrap();
    assert!(st.disabled_reason.is_none(), "옛 세대 비활성 오염 금지");
    assert!(st.cooldown_until.is_none(), "옛 세대 쿨다운 오염 금지");
    // 현재 세대 전이는 적용되고, 옛 세대 해제는 건드리지 못한다.
    assert!(db
        .set_cooldown_if_snapshot_max(
            "groq",
            "2999-01-01T00:00:00Z",
            "https://same.example/v1",
            "model-same",
            Some("9999"),
            Some(new_generation),
            "https://def.example/v1",
            "model-def",
        )
        .unwrap());
    assert!(!db
        .clear_cooldown_if_unchanged_snapshot(
            "groq",
            Some("2999-01-01T00:00:00Z"),
            "https://same.example/v1",
            "model-same",
            Some("9999"),
            Some(old_generation),
            "https://def.example/v1",
            "model-def",
        )
        .unwrap());
    assert!(db.provider_state("groq").unwrap().cooldown_until.is_some());
    // 키 삭제도 세대를 올린다.
    db.clear_key_meta("groq").unwrap();
    assert_eq!(
        db.provider_state("groq").unwrap().config_generation,
        new_generation + 1
    );
}

#[test]
fn settings_batch_is_atomic_on_failure() {
    // BE2: 묶음 중간에 실패하면 앞 키도 반영되지 않는다(전부 아니면 전무).
    let db = Db::open_in_memory().unwrap();
    db.set_setting("theme", "light").unwrap();
    {
        let conn = db.lock_conn().unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_mock_mode BEFORE INSERT ON settings
             WHEN NEW.key = 'mock_mode'
             BEGIN SELECT RAISE(ABORT, 'injected failure'); END;
             CREATE TRIGGER fail_mock_mode_upd BEFORE UPDATE ON settings
             WHEN NEW.key = 'mock_mode'
             BEGIN SELECT RAISE(ABORT, 'injected failure'); END;",
        )
        .unwrap();
    }
    let result = db.set_settings_batch(&[("theme", "dark"), ("mock_mode", "1")]);
    assert!(result.is_err());
    assert_eq!(db.settings().unwrap().theme, "light", "부분 반영 금지");
    assert!(!db.settings().unwrap().mock_mode);
    // 정상 묶음은 전부 반영된다.
    db.set_settings_batch(&[("theme", "dark"), ("save_body", "1")])
        .unwrap();
    let s = db.settings().unwrap();
    assert_eq!(s.theme, "dark");
    assert!(s.save_body);
}

#[test]
fn lease_renew_extends_without_resurrecting() {
    // BE2: 하트비트 갱신은 살아 있는 리스 만료를 연장하고, 반납된
    // 리스는 되살리지 않는다.
    let db = Db::open_in_memory().unwrap();
    assert!(db.send_lease_acquire_slots("hb-a", 1, 2, 1).unwrap());
    assert_eq!(db.lease_renew("hb-a", 600).unwrap(), 1);
    // 갱신 덕에 다른 리스 1개만 더 잡히고 세 번째는 막힌다.
    assert!(db.send_lease_acquire_slots("hb-b", 1, 2, 600).unwrap());
    assert!(!db.send_lease_acquire_slots("hb-c", 1, 2, 600).unwrap());
    db.send_lease_release_slots("hb-a").unwrap();
    assert_eq!(
        db.lease_renew("hb-a", 600).unwrap(),
        0,
        "반납 리스 부활 금지"
    );
    assert!(db.send_lease_acquire_slots("hb-c", 1, 2, 600).unwrap());
}

#[test]
fn lease_renew_does_not_resurrect_expired_lease_eh2() {
    // EH2 결함3: 만료된 리스는 갱신으로 부활하지 않는다(0건).
    let db = Db::open_in_memory().unwrap();
    assert!(db.send_lease_acquire_slots("exp-a", 1, 1, 600).unwrap());
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "UPDATE stream_leases SET expires_at_unix=?1 WHERE lease_id LIKE 'exp-a#%'",
            params![now_unix() - 10],
        )
        .unwrap();
    }
    assert_eq!(
        db.lease_renew("exp-a", 600).unwrap(),
        0,
        "만료 리스 부활 금지"
    );
    // 만료 슬롯은 다른 리스가 가져갈 수 있고, 그래도 옛 갱신은 0건이다.
    assert!(db.send_lease_acquire_slots("exp-b", 1, 1, 600).unwrap());
    assert_eq!(db.lease_renew("exp-a", 600).unwrap(), 0);
    assert_eq!(db.lease_renew("exp-b", 600).unwrap(), 1);
}

#[test]
fn usage_finish_mock_is_single_transition_eh2() {
    // EH2 결함5: 마감된 모의 행 재호출은 재전이·덮어쓰기 없이 0건이다.
    let db = Db::open_in_memory().unwrap();
    let id = db.usage_start("groq", "m", "chat", true, 10).unwrap();
    assert_eq!(db.usage_finish(id, "mock", None, 5, Some(10)).unwrap(), 1);
    assert_eq!(
        db.usage_finish(id, "mock", Some(200), 99, Some(999))
            .unwrap(),
        0,
        "모의 재전이 금지"
    );
    let conn = db.lock().unwrap();
    let (status, http, latency, tokens): (String, Option<i64>, i64, i64) = conn
        .query_row(
            "SELECT status, http_status, latency_ms, tokens_est FROM usage WHERE id=?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (status.as_str(), http, latency, tokens),
        ("mock", None, 5, 10)
    );
}

#[test]
fn usage_finish_started_before_keeps_running_rows_eh2() {
    // EH2 결함4: 시작 마감은 컷오프 이전 행만 닫고 실행 중 행
    // (ts_unix == 컷오프, 나이 0초)은 닫지 않는다.
    let db = Db::open_in_memory().unwrap();
    let cutoff = now_unix();
    let old = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    let running = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    let legacy = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "UPDATE usage SET ts_unix=?1 WHERE id=?2",
            params![cutoff - 10, old],
        )
        .unwrap();
        conn.execute(
            "UPDATE usage SET ts_unix=?1 WHERE id=?2",
            params![cutoff, running],
        )
        .unwrap();
        conn.execute("UPDATE usage SET ts_unix=NULL WHERE id=?1", params![legacy])
            .unwrap();
    }
    assert_eq!(
        db.usage_finish_started_before("cancelled", cutoff).unwrap(),
        2,
        "이전 행+옛 행만 마감"
    );
    assert_eq!(
        db.usage_status(running).unwrap().as_deref(),
        Some("started")
    );
    assert_eq!(
        db.usage_finish_started_before("cancelled", cutoff + 1)
            .unwrap(),
        1
    );
}

#[cfg(unix)]
#[test]
fn migration_backup_rejects_symlink_and_hardlink_destination() {
    // AS2·EX2 결함23: 백업 목적지가 링크면 따라가 덮지 않고
    // 세대 접미사 이름으로 백업하며, 링크 대상 파일은 바뀌지 않는다.
    for kind in ["symlink", "hardlink"] {
        let path = temp_db_path(&format!("backup-{kind}"));
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL,
                                       updated_at TEXT NOT NULL);",
            )
            .unwrap();
        }
        let dir = path.parent().unwrap().to_path_buf();
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"victim-original").unwrap();
        let backup = path.with_file_name("shared.db.bak-1");
        if kind == "symlink" {
            std::os::unix::fs::symlink(&victim, &backup).unwrap();
        } else {
            std::fs::hard_link(&victim, &backup).unwrap();
        }
        let db = Db::open(&path).expect("세대 접미사 백업으로 열려야 한다");
        assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
        drop(db);
        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"victim-original",
            "{kind}: 링크 대상 무변경"
        );
        assert!(
            path.with_file_name("shared.db.bak-1-2").exists(),
            "{kind}: 세대 접미사 백업 존재"
        );
        // 임시 파일 잔재가 없어야 한다.
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "{kind}: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn migration_backup_replaces_existing_regular_file_atomically() {
    // AS2·EX2 결함23: 기존 일반 파일 백업은 덮어쓰지 않고 세대
    // 접미사 이름에 새 백업을 남기며, 내용은 승격 전 DB와 해시가
    // 같고 임시 잔재가 없다.
    let path = temp_db_path("backup-atomic");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL,
                                   updated_at TEXT NOT NULL);
             INSERT INTO settings VALUES('theme', 'dark', '2026-12-17T00:00:00Z');",
        )
        .unwrap();
    }
    let backup = path.with_file_name("shared.db.bak-1");
    std::fs::write(&backup, b"stale-backup").unwrap();
    let source_hash = Db::sha256_file(&path).unwrap();
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    assert_eq!(
        std::fs::read(&backup).unwrap(),
        b"stale-backup",
        "기존 백업 무덮어쓰기"
    );
    assert_eq!(
        Db::sha256_file(&path.with_file_name("shared.db.bak-1-2")).unwrap(),
        source_hash
    );
    let dir = path.parent().unwrap();
    let leftovers: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp."))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn provider_state_upsert_rolls_back_on_update_failure() {
    // AS2: 행 보장 INSERT와 UPDATE가 한 트랜잭션이라, UPDATE가
    // 실패하면 빈 행도 남지 않는다.
    let db = Db::open_in_memory().unwrap();
    db.break_provider_state_update_for_test();
    assert!(db
        .save_key_meta("groq", "https://x", "m", Some("ab12"), false)
        .is_err());
    let conn = db.lock().unwrap();
    let rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM provider_state WHERE provider='groq'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0, "실패한 upsert의 빈 행 잔존 금지");
}

#[test]
fn routing_stats_totals_match_breakdowns() {
    // AS2: 스냅샷 집계라 총합과 상태·업체별 합계가 일치한다.
    let db = Db::open_in_memory().unwrap();
    for (provider, status, success) in [
        ("groq", "success", true),
        ("groq", "failed", false),
        ("gemini", "blocked", false),
    ] {
        db.record_routing(&RoutingRecord {
            request_id: Some(format!("req-{provider}-{status}")),
            specialty: "general".to_string(),
            confidence: Some(0.5),
            candidates: vec![provider.to_string()],
            provider: Some(provider.to_string()),
            model: Some("m".to_string()),
            score: None,
            status: status.to_string(),
            chosen_provider: success.then(|| provider.to_string()),
            latency_ms: Some(10),
            success,
            http_status: None,
        })
        .unwrap();
    }
    let stats = db.routing_stats(0).unwrap();
    assert_eq!(stats.total, 3);
    assert_eq!(
        stats.by_status.iter().map(|row| row.total).sum::<i64>(),
        stats.total
    );
    // 업체별 분해는 실제 호출 완료만이라 합계가 eligible과 같다(EU2).
    assert_eq!(
        stats.by_provider.iter().map(|row| row.total).sum::<i64>(),
        stats.eligible_total
    );
    assert_eq!(
        stats.eligible_total
            + stats.excluded_blocked
            + stats.excluded_cancelled
            + stats.excluded_mock
            + stats.excluded_test,
        stats.total
    );
}

#[test]
fn prune_blocked_when_clock_far_future_and_delete_capped() {
    // BC2 시계 이상 방어: PC 시계가 3년 미래면 cutoff가 최근 기록을
    // 크게 앞서므로 정리를 건너뛰어 대량 삭제를 막는다.
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    {
        let conn = db.lock().unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('groq', 'm', '{}', 'succeeded', 'chat', 'x', {now});
             INSERT INTO routing_log(ts, ts_unix, specialty, candidates_json, success)
             VALUES('x', {now}, 'general', '[]', 1);",
            today_utc()
        ))
        .unwrap();
        let future = now + 3 * 365 * 86_400;
        assert_eq!(
            Db::prune_usage_conn_at(&conn, USAGE_RETENTION_DAYS, future).unwrap(),
            0,
            "미래 시계에서는 usage 정리 차단"
        );
        assert_eq!(
            Db::prune_routing_conn_at(&conn, ROUTING_LOG_RETENTION_DAYS, future).unwrap(),
            0,
            "미래 시계에서는 routing_log 정리 차단"
        );
    }
    assert_eq!(db.usage_events("groq", 0).unwrap().len(), 1, "기록 보존");
    assert_eq!(db.routing_stats(0).unwrap().total, 1, "기록 보존");

    // 삭제 건수 상한: 오래된 행이 상한보다 많으면 1회에 상한까지만
    // 지우고 다음 실행에서 이어서 지운다.
    let db = Db::open_in_memory().unwrap();
    let old_ts = now - (USAGE_RETENTION_DAYS + 1) * 86_400;
    {
        let mut conn = db.lock().unwrap();
        let tx = conn.transaction().unwrap();
        for _ in 0..(PRUNE_MAX_DELETE_PER_RUN + 1) {
            tx.execute(
                "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
                 VALUES('groq', 'm', '2025-01-01', 'succeeded', 'chat', 'x', ?1)",
                params![old_ts],
            )
            .unwrap();
        }
        // 최근 행이 있어야 시계 이상으로 오판하지 않는다.
        tx.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('groq', 'm', ?1, 'succeeded', 'chat', 'x', ?2)",
            params![today_utc(), now],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    assert_eq!(
        db.prune_old_usage(USAGE_RETENTION_DAYS).unwrap(),
        PRUNE_MAX_DELETE_PER_RUN,
        "1회 삭제 상한"
    );
    assert_eq!(
        db.prune_old_usage(USAGE_RETENTION_DAYS).unwrap(),
        1,
        "나머지 이어서 정리"
    );
    assert_eq!(
        db.usage_events("groq", 0).unwrap().len(),
        1,
        "최근 행만 보존"
    );
}

#[test]
fn cooldown_compare_parses_offsets_not_string_order() {
    // BC2: 오프셋 표기가 섞이면 문자열 사전순과 시간순이 어긋난다.
    // 12:00+09:00은 03:00Z다. 04:00Z 기준으로는 이미 만료다.
    let now = parse_iso_unix("2026-01-01T04:00:00Z").unwrap();
    assert!(!cooldown_active("2026-01-01T12:00:00+09:00", now));
    assert!(cooldown_active("2026-01-01T14:00:00+09:00", now));
    // 소수초 표기도 파싱한다.
    assert!(cooldown_active("2026-01-01T04:00:00.500Z", now));
    assert!(!cooldown_active("2026-01-01T04:00:00Z", now), "경계는 만료");
    // 파싱 불가 값은 보수적으로 유효, 빈 값은 무효다.
    assert!(cooldown_active("깨진값", now));
    assert!(!cooldown_active("", now));
    // 현지 표기 변환: UTC 원문이 그대로 나오지 않는다.
    let shown = format_iso_local("2026-01-01T03:00:00Z");
    assert!(shown.contains("내 PC 시간"), "{shown}");
    assert!(!shown.contains('Z'), "{shown}");
    assert_eq!(format_iso_local("깨진값"), "시각 정보 없음");

    // 쿨다운 MAX도 파싱 비교다: 기존 값보다 30분 늦은 새 값이
    // 이긴다. 상한(24시간, SU5) 안의 미래 값으로 둔다.
    let db = Db::open_in_memory().unwrap();
    db.save_key_meta(
        "groq",
        "https://new.example/v1",
        "model-new",
        Some("9999"),
        false,
    )
    .unwrap();
    let base_until = now_unix() + 3600;
    db.set_cooldown("groq", Some(&iso_at_unix(base_until)))
        .unwrap();
    assert!(db
        .set_cooldown_if_snapshot_max(
            "groq",
            &iso_at_unix(base_until + 1800),
            "https://new.example/v1",
            "model-new",
            Some("9999"),
            None,
            "https://def.example/v1",
            "model-def",
        )
        .unwrap());
    assert_eq!(
        db.provider_state("groq").unwrap().cooldown_until.as_deref(),
        Some(iso_at_unix(base_until + 1800).as_str()),
        "파싱 비교로 늦은 쿨다운 유지"
    );
}

#[test]
fn single_instant_helpers_agree_at_day_and_month_boundary() {
    // BC2 분리 읽기 단일 시점화: 같은 unix 초에서 파생한 날짜·경계가
    // 자정·월 경계에서도 서로 어긋나지 않는다.
    let just_before = parse_iso_unix("2026-02-01T00:00:00Z").unwrap() - 1;
    assert_eq!(today_utc_at(just_before), "2026-01-31");
    assert_eq!(iso_at_unix(just_before), "2026-01-31T23:59:59Z");
    assert_eq!(
        utc_day_start_unix_at(just_before),
        parse_iso_unix("2026-01-31T00:00:00Z").unwrap()
    );
    assert_eq!(
        utc_month_start_unix_at(just_before),
        parse_iso_unix("2026-01-01T00:00:00Z").unwrap()
    );
    let just_after = just_before + 1;
    assert_eq!(today_utc_at(just_after), "2026-02-01");
    assert_eq!(
        utc_month_start_unix_at(just_after),
        parse_iso_unix("2026-02-01T00:00:00Z").unwrap()
    );
}

#[test]
fn delete_one_leaves_no_marker_in_db_or_wal() {
    // 단건삭제도 전부삭제와 같은 정책(CT2): 삭제 뒤 체크포인트까지
    // 마쳐 본문 마커가 DB/WAL 파일 바이트에 남지 않는다. 다른 기록은
    // 그대로 남아야 한다.
    let path = temp_db_path("physical-delete-one");
    let marker = "PICKZERO-DELETE-ONE-MARKER-7b31d2";
    let db = Db::open(&path).unwrap();
    let keep = db
        .history_insert("general", "groq", "m", "success", "keep", Some("남는 본문"))
        .unwrap();
    let target = db
        .history_insert(
            "general",
            "groq",
            "m",
            "success",
            "p",
            Some(&format!("{marker} {}", "x".repeat(4096))),
        )
        .unwrap();
    assert_eq!(db.history_delete_one(target).unwrap(), 1);
    assert_eq!(db.history_count().unwrap(), 1);
    assert_eq!(db.history_body(keep).unwrap().as_deref(), Some("남는 본문"));
    // 연결을 닫기 전에 검사한다(종료 체크포인트에 기대지 않음).
    let wal = path.with_file_name("shared.db-wal");
    for file in [&path, &wal] {
        if let Ok(bytes) = std::fs::read(file) {
            assert!(
                !bytes
                    .windows(marker.len())
                    .any(|window| window == marker.as_bytes()),
                "{}에 단건삭제 마커 잔존",
                file.display()
            );
        }
    }
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn v4_partial_schema_missing_onboarding_provider_self_repairs() {
    // user_version=4인데 onboarding.provider가 없는 부분 적용 DB(CT2):
    // 열 때 누락 컬럼만 보완되고 기존 행은 유지된다.
    let path = temp_db_path("v4-partial");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE onboarding (
                 id INTEGER PRIMARY KEY CHECK(id = 1),
                 done INTEGER NOT NULL DEFAULT 0,
                 step INTEGER NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL
             );
             INSERT INTO onboarding(id, done, step, updated_at)
             VALUES(1, 0, 2, '2026-01-01T00:00:00Z');
             PRAGMA user_version = 4;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(
        db.schema_version().unwrap(),
        SUPPORTED_DB_VERSION,
        "v4 부분 스키마는 최신 버전으로 승격되며 보완된다"
    );
    {
        let conn = db.lock().unwrap();
        let (step, provider): (i64, Option<String>) = conn
            .query_row(
                "SELECT step, provider FROM onboarding WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(step, 2, "기존 행 유지");
        assert_eq!(provider, None, "보완 컬럼은 NULL(미선택)");
        conn.execute("UPDATE onboarding SET provider='groq' WHERE id=1", [])
            .unwrap();
    }
    drop(db);
    // 다시 열어도 멱등하게 동작한다.
    let db = Db::open(&path).unwrap();
    {
        let conn = db.lock().unwrap();
        let provider: Option<String> = conn
            .query_row("SELECT provider FROM onboarding WHERE id=1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(provider.as_deref(), Some("groq"));
    }
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn v4_partial_schema_missing_onboarding_table_self_repairs() {
    // user_version=4인데 onboarding 테이블 자체가 없는 경우도 v4
    // 형태로 다시 만들어 연다(CT2).
    let path = temp_db_path("v4-no-onboarding");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL,
                                   updated_at TEXT NOT NULL);
             PRAGMA user_version = 4;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    {
        let conn = db.lock().unwrap();
        let columns = Db::table_columns(&conn, "onboarding").unwrap();
        assert!(columns.iter().any(|c| c == "provider"), "{columns:?}");
    }
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn v5_partial_schema_missing_columns_self_repairs_eb2() {
    // EB2: user_version=5인데 onboarding done/step/updated_at와
    // provider_state base_url/model/last4/connected_flag/
    // disabled_reason/cooldown_until/updated_at이 없는 부분 적용
    // DB도 열 때 보완되고, 기존 행·세대는 유지되며 스키마 버전은
    // v5 그대로다. 보완 뒤 실제 저장 경로가 동작한다.
    let path = temp_db_path("v5-partial-eb2");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE onboarding (
                 id INTEGER PRIMARY KEY CHECK(id = 1),
                 provider TEXT
             );
             INSERT INTO onboarding(id, provider) VALUES(1, 'groq');
             CREATE TABLE provider_state (
                 provider TEXT PRIMARY KEY,
                 config_generation INTEGER NOT NULL DEFAULT 0
             );
             INSERT INTO provider_state(provider, config_generation)
             VALUES('groq', 7);
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    {
        let conn = db.lock().unwrap();
        let onboarding_cols = Db::table_columns(&conn, "onboarding").unwrap();
        for col in ["done", "step", "provider", "updated_at"] {
            assert!(onboarding_cols.iter().any(|c| c == col), "{col}");
        }
        let provider_cols = Db::table_columns(&conn, "provider_state").unwrap();
        for col in [
            "base_url",
            "model",
            "last4",
            "connected_flag",
            "disabled_reason",
            "cooldown_until",
            "config_generation",
            "updated_at",
        ] {
            assert!(provider_cols.iter().any(|c| c == col), "{col}");
        }
        let (done, step, provider, updated): (i64, i64, Option<String>, String) = conn
            .query_row(
                "SELECT done, step, provider, updated_at FROM onboarding WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!((done, step), (0, 0));
        assert_eq!(provider.as_deref(), Some("groq"), "기존 행 유지");
        assert!(!updated.is_empty(), "updated_at 보완");
    }
    let state = db.provider_state("groq").unwrap();
    assert_eq!(state.config_generation, 7, "기존 세대 유지");
    assert!(state.base_url.is_none() && !state.connected_flag);
    db.save_key_meta(
        "groq",
        "https://api.groq.com/openai/v1",
        "openai/gpt-oss-120b",
        Some("9876"),
        false,
    )
    .unwrap();
    assert_eq!(
        db.provider_state("groq").unwrap().last4.as_deref(),
        Some("9876")
    );
    drop(db);
    // 다시 열어도 멱등하다.
    let db = Db::open(&path).unwrap();
    assert_eq!(
        db.provider_state("groq").unwrap().last4.as_deref(),
        Some("9876")
    );
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn type_corruption_in_onboarding_and_provider_state_self_repairs_eb2() {
    // EB2: 컬럼은 있으나 타입이 손상된 값(BLOB·문자열 플래그·
    // 실수 단계 등)은 시작 때 정규화돼 조회·저장이 영구히
    // 실패하지 않는다. 해석 가능한 값만 살리고 나머지는 기본값
    // (연결 표시 손상은 연결로 되살리지 않음)으로 돌린다.
    let path = temp_db_path("type-corrupt-eb2");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE onboarding (
                 id INTEGER PRIMARY KEY CHECK(id = 1),
                 done INTEGER NOT NULL DEFAULT 0,
                 step INTEGER NOT NULL DEFAULT 0,
                 provider TEXT,
                 updated_at TEXT NOT NULL
             );
             INSERT INTO onboarding(id, done, step, provider, updated_at)
             VALUES(1, 'true', 2.5, X'00FF', X'00');
             CREATE TABLE provider_state (
                 provider TEXT PRIMARY KEY,
                 base_url TEXT,
                 model TEXT,
                 last4 TEXT,
                 connected_flag INTEGER NOT NULL DEFAULT 0,
                 disabled_reason TEXT,
                 cooldown_until TEXT,
                 config_generation INTEGER NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL
             );
             INSERT INTO provider_state(
                 provider, base_url, model, last4, connected_flag,
                 disabled_reason, cooldown_until, config_generation,
                 updated_at)
             VALUES('groq', X'00FF', X'00FF', X'00FF', 'yes',
                    X'00FF', X'00FF', -3, X'00');
             INSERT INTO provider_state(
                 provider, base_url, model, last4, connected_flag,
                 disabled_reason, cooldown_until, config_generation,
                 updated_at)
             VALUES('ollama', 'http://127.0.0.1:11434/v1', 'qwen3:8b',
                    NULL, 'true', NULL, NULL, 2, '2026-01-01T00:00:00Z');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    {
        let conn = db.lock().unwrap();
        let (done, step, provider, updated_type): (i64, i64, Option<String>, String) = conn
            .query_row(
                "SELECT done, step, provider, typeof(updated_at)
                 FROM onboarding WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(done, 1, "해석 가능한 done은 살린다");
        assert_eq!(step, 0, "실수 step은 기본값");
        assert_eq!(provider, None, "BLOB provider는 비운다");
        assert_eq!(updated_type, "text");
    }
    let groq = db.provider_state("groq").unwrap();
    assert!(groq.base_url.is_none() && groq.model.is_none());
    assert!(groq.last4.is_none() && !groq.connected_flag);
    assert!(groq.disabled_reason.is_none() && groq.cooldown_until.is_none());
    assert_eq!(groq.config_generation, 0);
    let ollama = db.provider_state("ollama").unwrap();
    assert!(ollama.connected_flag, "해석 가능한 플래그는 살린다");
    assert_eq!(ollama.model.as_deref(), Some("qwen3:8b"));
    assert_eq!(ollama.config_generation, 2);
    assert_eq!(db.provider_states_all().unwrap().len(), 2);
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn corrupt_db_error_includes_wal_shm_restore_guidance() {
    // 손상 DB 오류에는 wal/shm 제거를 포함한 복원 절차가 붙는다(CT2).
    let path = temp_db_path("corrupt-guidance");
    std::fs::write(&path, b"this is not a sqlite database file at all").unwrap();
    let err = Db::open(&path).err().expect("깨진 파일은 열기를 거부한다");
    assert!(err.contains("freeaihub.db-wal"), "{err}");
    assert!(err.contains("freeaihub.db-shm"), "{err}");
    assert!(err.contains("freeaihub.db.bak-"), "{err}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn legacy_today_count_only_counts_rows_without_ts_cz2() {
    // CZ2 결함1: 옛 행 보정은 ts_unix IS NULL 행만 센다. 전체
    // today_count를 겹치면 태평양 초기화가 UTC 자정까지 늦어진다.
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    {
        let conn = db.lock().unwrap();
        for ts in [Some(now), Some(now - 60), None] {
            conn.execute(
                "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
                 VALUES('gemini', 'm', ?1, 'succeeded', 'chat', 'x', ?2)",
                params![today_utc_at(now), ts],
            )
            .unwrap();
        }
    }
    assert_eq!(db.today_count("gemini").unwrap(), 3, "표시용 원값은 전체");
    let legacy = db.legacy_today_counts_all_at(now).unwrap();
    assert_eq!(legacy.get("gemini"), Some(&1), "옛 행만 보정");
    let all = db.today_counts_all_at(now).unwrap();
    assert_eq!(all.get("gemini"), Some(&3));
}

#[test]
fn prune_anchor_limits_deletion_when_clock_future_cz2() {
    // CZ2 결함3: 시계가 400일 미래여도 최근 기록 기준 338일보다
    // 오래된 행만 지운다(종전에는 462일 이내 미래면 전량 삭제).
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    {
        let conn = db.lock().unwrap();
        for age_days in [500, 339, 337, 0] {
            conn.execute(
                "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
                 VALUES('groq', 'm', '2025-01-01', 'succeeded', 'chat', 'x', ?1)",
                params![now - age_days * 86_400],
            )
            .unwrap();
        }
        let future = now + 400 * 86_400;
        let deleted = Db::prune_usage_conn_at(&conn, USAGE_RETENTION_DAYS, future).unwrap();
        assert_eq!(deleted, 2, "500일·339일 행만 삭제");
    }
    assert_eq!(db.usage_events("groq", 0).unwrap().len(), 2);
    // 오래 안 쓴 DB(최근 기록이 500일 전)도 기준 고정으로 정리된다:
    // 최근 기록 기준 338일보다 오래된 행만 지우고 나머지는 남긴다.
    let db = Db::open_in_memory().unwrap();
    {
        let conn = db.lock().unwrap();
        for age_days in [900, 500] {
            conn.execute(
                "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
                 VALUES('groq', 'm', '2025-01-01', 'succeeded', 'chat', 'x', ?1)",
                params![now - age_days * 86_400],
            )
            .unwrap();
        }
        let deleted = Db::prune_usage_conn_at(&conn, USAGE_RETENTION_DAYS, now).unwrap();
        assert_eq!(deleted, 1, "900일 행만 삭제, 500일 행은 기준 보호");
    }
}

#[test]
fn normalize_future_timestamps_clamps_rows_and_cooldown_cz2() {
    // CZ2 결함3: 먼 미래 행·쿨다운을 현재 기준으로 당긴다.
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    let far = now + 10 * 365 * 86_400;
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix, tokens_est)
             VALUES('groq', 'm', ?1, 'succeeded', 'chat', 'x', ?2, 10)",
            params![today_utc_at(far), far],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO routing_log(ts, ts_unix, specialty, candidates_json, success)
             VALUES('x', ?1, 'general', '[]', 1)",
            params![far],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO history(ts, specialty, provider, model, status, preview)
             VALUES(?1, 'general', 'groq', 'm', 'success', 'p')",
            params![iso_at_unix(far)],
        )
        .unwrap();
        let changed = Db::normalize_future_timestamps(&conn, now).unwrap();
        assert_eq!(changed, 3, "usage·routing·history 각 1건");
        // 두 번째 실행은 바꿀 게 없다(멱등).
        assert_eq!(Db::normalize_future_timestamps(&conn, now).unwrap(), 0);
    }
    let events = db.usage_events("groq", 0).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].ts_unix, now, "현재로 당겨짐");
    // 쿨다운: 먼 미래는 현재+24시간으로 자르고, 정상 범위는 둔다.
    db.save_key_meta(
        "groq",
        "https://api.groq.com/openai/v1",
        "m",
        Some("9999"),
        false,
    )
    .unwrap();
    db.set_cooldown("groq", Some("2999-01-01T00:00:00Z"))
        .unwrap();
    {
        let conn = db.lock().unwrap();
        assert_eq!(Db::normalize_future_timestamps(&conn, now).unwrap(), 1);
    }
    let until = db.provider_state("groq").unwrap().cooldown_until.unwrap();
    assert_eq!(parse_iso_unix(&until), Some(now + COOLDOWN_FUTURE_CAP_SECS));
    // 허용 오차 안 미래 행은 건드리지 않는다.
    let db = Db::open_in_memory().unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('groq', 'm', ?1, 'succeeded', 'chat', 'x', ?2)",
            params![today_utc_at(now + 3600), now + 3600],
        )
        .unwrap();
        assert_eq!(Db::normalize_future_timestamps(&conn, now).unwrap(), 0);
    }
}

#[test]
fn iso_after_secs_keeps_millis_cz2() {
    // CZ2 결함4: 쿨다운 만료에 밀리초가 남아 초 절단으로 일찍
    // 풀리지 않는다. 형식은 RFC3339 밀리초 표기다.
    let until = iso_after_secs(60);
    assert!(until.contains('.'), "밀리초 표기: {until}");
    let parsed = chrono::DateTime::parse_from_rfc3339(&until).unwrap();
    let remain_ms = parsed.timestamp_millis() - chrono::Utc::now().timestamp_millis();
    assert!(
        (59_000..=60_000).contains(&remain_ms),
        "남은 시간 {remain_ms}ms"
    );
    assert!(cooldown_active(&until, now_unix()));
}

#[test]
fn usage_settle_cancelled_applies_tokens_after_early_close_dg2() {
    // DG2 결함5: 종료 마감이 먼저 cancelled로 닫으면 usage_finish는
    // 0행이고, 정산 전용 갱신이 토큰 소모를 반영해야 한다.
    let db = Db::open_in_memory().unwrap();
    let id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    assert_eq!(db.usage_finish_started("cancelled").unwrap(), 1);
    assert_eq!(
        db.usage_finish(id, "cancelled", Some(200), 5, Some(500))
            .unwrap(),
        0
    );
    assert_eq!(
        db.usage_settle_cancelled(id, Some(200), 5, Some(500))
            .unwrap(),
        1
    );
    let events = db.usage_events("groq", 0).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].tokens, 500);
    // 없는 행 정산은 0행으로 드러난다(조용한 성공 금지).
    assert_eq!(
        db.usage_settle_cancelled(999_999, None, 0, Some(1))
            .unwrap(),
        0
    );
}

#[test]
fn usage_settle_null_legacy_row_not_lost_ej2() {
    // EJ2 결함1: 구버전 NULL 행 + cancelled + 늦은 정산이면 종전
    // MAX(NULL, x)=NULL이라 정산이 소실됐다. NULL 안전 정산으로 남긴다.
    let db = Db::open_in_memory().unwrap();
    let id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "UPDATE usage SET status='cancelled', tokens_est=NULL, latency_ms=NULL WHERE id=?1",
            params![id],
        )
        .unwrap();
    }
    assert_eq!(
        db.usage_settle_cancelled(id, Some(200), 5, Some(500))
            .unwrap(),
        1
    );
    let events = db.usage_events("groq", 0).unwrap();
    assert_eq!(events[0].tokens, 500, "NULL 행 정산 소실 금지");
    // 정산값이 없어도 NULL로 되돌리지 않는다.
    let id2 = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "UPDATE usage SET status='cancelled', tokens_est=NULL, latency_ms=NULL WHERE id=?1",
            params![id2],
        )
        .unwrap();
    }
    assert_eq!(db.usage_settle_cancelled(id2, None, 0, None).unwrap(), 1);
    let conn = db.lock().unwrap();
    let tokens: Option<i64> = conn
        .query_row(
            "SELECT tokens_est FROM usage WHERE id=?1",
            params![id2],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tokens, Some(0));
}

#[test]
fn usage_settle_closed_non_cancelled_and_mock_guard_ej2() {
    // EJ2 결함2: cancelled 외 기마감(succeeded) 행도 늦은 정산을
    // 큰 쪽으로 반영하고 하향 덮어쓰기는 하지 않는다.
    let db = Db::open_in_memory().unwrap();
    let id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    assert_eq!(
        db.usage_finish(id, "succeeded", Some(200), 1, Some(10))
            .unwrap(),
        1
    );
    assert_eq!(
        db.usage_settle_closed(id, Some(200), 5, Some(500)).unwrap(),
        1
    );
    assert_eq!(
        db.usage_settle_closed(id, Some(200), 5, Some(100)).unwrap(),
        1
    );
    let events = db.usage_events("groq", 0).unwrap();
    assert_eq!(events[0].tokens, 500, "하향 덮어쓰기 금지");
    assert_eq!(db.usage_status(id).unwrap().as_deref(), Some("succeeded"));
    // EJ2 결함3 잔존분: 모의 행을 실제 상태로, 실제 행을 mock으로
    // 바꾸는 재전이는 0건이다.
    let mock_id = db.usage_start("groq", "m", "chat", true, 10).unwrap();
    assert_eq!(
        db.usage_finish(mock_id, "succeeded", Some(200), 5, Some(10))
            .unwrap(),
        0,
        "모의 행 실제 상태 재전이 금지"
    );
    assert_eq!(
        db.usage_finish(mock_id, "mock", None, 5, Some(10)).unwrap(),
        1
    );
    let real_id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    assert_eq!(
        db.usage_finish(real_id, "mock", None, 5, Some(10)).unwrap(),
        0,
        "실제 행 mock 재전이 금지(집계 이탈 방지)"
    );
    assert_eq!(
        db.usage_status(real_id).unwrap().as_deref(),
        Some("started")
    );
}

#[test]
fn legacy_last4_masked_on_open_and_sanitized_on_save() {
    // EA2: 구 DB의 임의 길이 last4(짧은 키 전문일 수 있음)는
    // 열 때 ****로 가리고, 빈 값은 NULL로 정리한다. 정상 4자는
    // 그대로 둔다. 저장·읽기 시점 형식 검증도 함께 본다.
    let path = temp_db_path("last4-mask");
    {
        let db = Db::open(&path).unwrap();
        db.save_key_meta("groq", "https://x", "m", Some("9876"), false)
            .unwrap();
        // 저장 시점 검증: 임의 길이는 ****로만 저장된다.
        db.save_key_meta("gemini", "https://x", "m", Some("abcdefgh"), false)
            .unwrap();
        assert_eq!(
            db.provider_state("gemini").unwrap().last4.as_deref(),
            Some("****")
        );
        // 구 DB 행 흉내: 원시 SQL로 임의 길이·빈 값을 심는다.
        let conn = db.lock_conn().unwrap();
        conn.execute(
            "UPDATE provider_state SET last4='shortkey' WHERE provider='groq'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO provider_state(provider, last4, updated_at)
             VALUES('ollama', '', '2026-12-19T00:00:00Z')",
            [],
        )
        .unwrap();
        // 읽기 시점 검증: 다시 열기 전에도 전량 표시되지 않는다.
        drop(conn);
        assert_eq!(
            db.provider_state("groq").unwrap().last4.as_deref(),
            Some("****")
        );
        assert!(db.provider_state("ollama").unwrap().last4.is_none());
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 5, "스키마 v5 불변");
    let conn = db.lock_conn().unwrap();
    let raw: Option<String> = conn
        .query_row(
            "SELECT last4 FROM provider_state WHERE provider='groq'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        raw.as_deref(),
        Some("****"),
        "소급 마스킹으로 DB 값 자체 교정"
    );
    let raw_empty: Option<String> = conn
        .query_row(
            "SELECT last4 FROM provider_state WHERE provider='ollama'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(raw_empty.is_none());
    drop(conn);
    drop(db);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn key_intent_roundtrip_without_schema_change() {
    // EA2: 의도 기록은 settings 표에 남기고 스키마는 v5 그대로다.
    let db = Db::open_in_memory().unwrap();
    assert!(db.key_intent_get("groq").unwrap().is_none());
    db.key_intent_set("groq", "{\"op\":\"delete\",\"ts\":1}")
        .unwrap();
    assert_eq!(
        db.key_intent_get("groq").unwrap().as_deref(),
        Some("{\"op\":\"delete\",\"ts\":1}")
    );
    // 설정 조회는 의도 키를 무시한다.
    let _ = db.settings().unwrap();
    db.key_intent_clear("groq").unwrap();
    assert!(db.key_intent_get("groq").unwrap().is_none());
    assert_eq!(db.schema_version().unwrap(), 5);
}

#[test]
fn onboarding_text_step_preserved_and_non_numeric_demoted_ed2() {
    // ED2 결함3: 읽기 정규화는 TEXT step "2"를 2로 살리므로 시작
    // 자가복구도 같은 기준으로 보존해야 한다. 비숫자·범위 밖
    // TEXT는 기존대로 0으로 강등하고, provider 형식 손상도 읽기
    // 정규화와 같은 기준으로 비운다.
    for (step_sql, expected_step, provider_sql, expected_provider) in [
        ("'2'", 2, "'Groq!'", None),
        ("' 3 '", 3, "'groq'", Some("groq")),
        ("'+4'", 4, "'groq'", Some("groq")),
        ("'abc'", 0, "'groq'", Some("groq")),
        ("'2a'", 0, "'groq'", Some("groq")),
        ("'101'", 0, "'groq'", Some("groq")),
        ("'-1'", 0, "X'00FF'", None),
    ] {
        let path = temp_db_path("onboarding-text-step-ed2");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE onboarding (
                     id INTEGER PRIMARY KEY CHECK(id = 1),
                     done INTEGER NOT NULL DEFAULT 0,
                     step INTEGER NOT NULL DEFAULT 0,
                     provider TEXT,
                     updated_at TEXT NOT NULL
                 );
                 INSERT INTO onboarding(id, done, step, provider, updated_at)
                 VALUES(1, 'true', {step_sql}, {provider_sql},
                        '2026-01-01T00:00:00Z');
                 PRAGMA user_version = 5;"
            ))
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let conn = db.lock().unwrap();
        let (done, step, step_type, provider): (i64, i64, String, Option<String>) = conn
            .query_row(
                "SELECT done, step, typeof(step), provider
                 FROM onboarding WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(done, 1, "TEXT done 'true' 보존: {step_sql}");
        assert_eq!(step, expected_step, "step {step_sql}");
        assert_eq!(step_type, "integer", "step {step_sql} 정수화");
        assert_eq!(
            provider.as_deref(),
            expected_provider,
            "provider {provider_sql}"
        );
        drop(conn);
        drop(db);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

#[test]
fn v5_missing_core_tables_self_repair_ed2() {
    // ED2 결함4: user_version=5인데 settings만 있는 부분 스키마도
    // 핵심 테이블 전수가 v5 형태로 복구되고 기존 설정 행은
    // 유지된다. preference_manual은 분리 이전 신호라 만들지
    // 않는다(첫 메모리 접근 때 이전과 함께 생성).
    let path = temp_db_path("v5-missing-tables-ed2");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL,
                                   updated_at TEXT NOT NULL);
             INSERT INTO settings(key, value, updated_at)
             VALUES('theme', 'dark', '2026-01-01T00:00:00Z');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    assert_eq!(db.settings().unwrap().theme, "dark", "기존 행 유지");
    {
        let conn = db.lock().unwrap();
        for table in [
            "settings",
            "provider_state",
            "usage",
            "history",
            "stream_leases",
            "corrections",
            "preferences",
            "onboarding",
            "routing_log",
            "correction_once_keys",
        ] {
            assert!(
                !Db::table_columns(&conn, table).unwrap().is_empty(),
                "{table} 복구"
            );
        }
        assert!(
            Db::table_columns(&conn, "preference_manual")
                .unwrap()
                .is_empty(),
            "preference_manual은 분리 이전 신호라 시작 때 만들지 않음"
        );
    }
    // 복구 뒤 실제 저장·조회 경로가 동작한다.
    let usage_id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    db.usage_finish(usage_id, "succeeded", Some(200), 1, Some(20))
        .unwrap();
    assert_eq!(db.today_count("groq").unwrap(), 1);
    let history_id = db
        .history_insert("general", "groq", "m", "success", "미리보기", None)
        .unwrap();
    assert!(history_id > 0);
    assert_eq!(db.history_snapshot(10).unwrap().total, 1);
    db.set_settings_batch(&[("theme", "light")]).unwrap();
    assert_eq!(db.settings().unwrap().theme, "light");
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn v5_missing_core_columns_self_repair_ed2() {
    // ED2 결함4: 핵심 테이블 전수가 더미 컬럼만 있는 부분
    // 스키마여도 누락 컬럼이 기본값과 함께 보완되고 기존 행은
    // 유지되며, ON CONFLICT upsert·id 기준 갱신이 닿는다.
    let path = temp_db_path("v5-missing-columns-ed2");
    let tables = [
        "settings",
        "provider_state",
        "usage",
        "history",
        "stream_leases",
        "corrections",
        "preferences",
        "preference_manual",
        "onboarding",
        "routing_log",
        "correction_once_keys",
    ];
    {
        let conn = Connection::open(&path).unwrap();
        let mut sql = String::new();
        for table in tables {
            sql.push_str(&format!(
                "CREATE TABLE {table} (dummy TEXT);
                 INSERT INTO {table}(dummy) VALUES('keep');"
            ));
        }
        sql.push_str("PRAGMA user_version = 5;");
        conn.execute_batch(&sql).unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    {
        let conn = db.lock().unwrap();
        let expected: &[(&str, &[&str])] = &[
            ("settings", &["key", "value", "updated_at"]),
            (
                "provider_state",
                &[
                    "provider",
                    "base_url",
                    "model",
                    "last4",
                    "connected_flag",
                    "disabled_reason",
                    "cooldown_until",
                    "config_generation",
                    "updated_at",
                ],
            ),
            (
                "usage",
                &[
                    "id",
                    "provider",
                    "model",
                    "day",
                    "status",
                    "http_status",
                    "latency_ms",
                    "purpose",
                    "created_at",
                    "ts_unix",
                    "tokens_est",
                ],
            ),
            (
                "history",
                &[
                    "id",
                    "ts",
                    "specialty",
                    "provider",
                    "model",
                    "status",
                    "preview",
                    "body",
                ],
            ),
            ("stream_leases", &["lease_id", "expires_at_unix"]),
            (
                "corrections",
                &["id", "from_code", "to_code", "count", "updated_at"],
            ),
            ("preferences", &["code", "weight", "updated_at"]),
            ("preference_manual", &["code", "weight", "updated_at"]),
            (
                "onboarding",
                &["id", "done", "step", "provider", "updated_at"],
            ),
            (
                "routing_log",
                &[
                    "id",
                    "ts",
                    "ts_unix",
                    "specialty",
                    "confidence",
                    "candidates_json",
                    "chosen_provider",
                    "latency_ms",
                    "success",
                    "http_status",
                    "request_id",
                    "provider",
                    "model",
                    "score",
                    "status",
                ],
            ),
            (
                "correction_once_keys",
                &["key", "from_code", "to_code", "created_at"],
            ),
        ];
        for (table, columns) in expected {
            let actual = Db::table_columns(&conn, table).unwrap();
            for column in *columns {
                assert!(actual.iter().any(|c| c == column), "{table}.{column}");
            }
            let kept: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE dummy='keep'"),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(kept, 1, "{table} 기존 행 유지");
        }
        // ON CONFLICT 대상 유일 인덱스가 닿는지 직접 확인한다.
        conn.execute_batch(
            "INSERT INTO corrections(from_code, to_code, count, updated_at)
             VALUES('general', 'math', 1, '2026-01-01T00:00:00Z')
             ON CONFLICT(from_code, to_code)
             DO UPDATE SET count=count+1;
             INSERT INTO corrections(from_code, to_code, count, updated_at)
             VALUES('general', 'math', 1, '2026-01-01T00:00:00Z')
             ON CONFLICT(from_code, to_code)
             DO UPDATE SET count=count+1;
             INSERT INTO preferences(code, weight, updated_at)
             VALUES('math', 1.0, '2026-01-01T00:00:00Z')
             ON CONFLICT(code) DO UPDATE SET weight=2.0;
             INSERT INTO preference_manual(code, weight, updated_at)
             VALUES('math', 1.0, '2026-01-01T00:00:00Z')
             ON CONFLICT(code) DO UPDATE SET weight=2.0;
             INSERT INTO correction_once_keys(key, from_code, to_code, created_at)
             VALUES('k1', 'general', 'math', '2026-01-01T00:00:00Z');
             INSERT INTO stream_leases(lease_id, expires_at_unix)
             VALUES('lease-1', 9999999999);
             INSERT INTO onboarding(id, done, step, provider, updated_at)
             VALUES(1, 0, 2, 'groq', '2026-01-01T00:00:00Z')
             ON CONFLICT(id) DO UPDATE SET step=2, provider='groq';",
        )
        .unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT count FROM corrections
                 WHERE from_code='general' AND to_code='math'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 2, "교정 쌍 upsert 누적");
        assert!(
            conn.execute(
                "INSERT INTO stream_leases(lease_id, expires_at_unix)
                 VALUES('lease-1', 9999999999)",
                [],
            )
            .is_err(),
            "리스 유일 인덱스"
        );
        assert!(
            conn.execute(
                "INSERT INTO correction_once_keys(key, from_code, to_code, created_at)
                 VALUES('k1', 'general', 'math', '2026-01-01T00:00:00Z')",
                [],
            )
            .is_err(),
            "중복 방지 키 유일 인덱스"
        );
        let step: i64 = conn
            .query_row("SELECT step FROM onboarding WHERE id=1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(step, 2, "onboarding id upsert");
    }
    // 실제 저장 경로: settings·usage(id 갱신)·history·provider_state.
    db.set_settings_batch(&[("theme", "dark")]).unwrap();
    assert_eq!(db.settings().unwrap().theme, "dark");
    let usage_id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    db.usage_finish(usage_id, "succeeded", Some(200), 1, Some(20))
        .unwrap();
    assert_eq!(
        db.usage_status(usage_id).unwrap().as_deref(),
        Some("succeeded"),
        "보완 id 행도 id 기준 갱신이 닿음"
    );
    let history_id = db
        .history_insert("general", "groq", "m", "success", "미리보기", None)
        .unwrap();
    assert!(db
        .history_snapshot(10)
        .unwrap()
        .items
        .iter()
        .any(|item| item.id == history_id));
    db.save_key_meta("groq", "https://x", "m", Some("9876"), false)
        .unwrap();
    assert_eq!(
        db.provider_state("groq").unwrap().last4.as_deref(),
        Some("9876")
    );
    drop(db);
    // 다시 열어도 멱등하고 보존 정리가 복구 행을 지우지 않는다.
    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    assert_eq!(db.settings().unwrap().theme, "dark");
    {
        let conn = db.lock().unwrap();
        let routing_kept: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM routing_log WHERE dummy='keep'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(routing_kept, 1, "routing_log 복구 행 보존");
    }
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn normalize_cooldown_gap_24_to_48h_ei2() {
    // EI2 결함1: (24시간, 48시간] 구간 쿨다운도 현재+24시간으로
    // 잘리고, 24시간 이내 정상 쿨다운은 그대로 둔다.
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    db.save_key_meta("groq", "https://x", "m", Some("9999"), false)
        .unwrap();
    db.set_cooldown("groq", Some(&iso_at_unix(now + 36 * 3600)))
        .unwrap();
    {
        let conn = db.lock().unwrap();
        assert_eq!(Db::normalize_future_timestamps(&conn, now).unwrap(), 1);
    }
    let until = db.provider_state("groq").unwrap().cooldown_until.unwrap();
    assert_eq!(parse_iso_unix(&until), Some(now + COOLDOWN_FUTURE_CAP_SECS));
    // 상한 정확히 24시간·그 이내 쿨다운은 건드리지 않는다.
    for remain in [COOLDOWN_FUTURE_CAP_SECS, 3600] {
        db.set_cooldown("groq", Some(&iso_at_unix(now + remain)))
            .unwrap();
        let conn = db.lock().unwrap();
        assert_eq!(Db::normalize_future_timestamps(&conn, now).unwrap(), 0);
        drop(conn);
        let until = db.provider_state("groq").unwrap().cooldown_until.unwrap();
        assert_eq!(parse_iso_unix(&until), Some(now + remain));
    }
}

#[test]
fn legacy_rows_backfilled_from_created_at_ei2() {
    // EI2 결함2: created_at이 파싱되는 옛 행은 ts_unix가 복원돼
    // 태평양 경계 집계에 정확한 순간으로 세어지고, day 기준
    // 보정(legacy)에서는 빠진다. 파싱 불가 행만 보정에 남는다.
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    let before_pacific = crate::quota::pacific_day_start(now) - 3600;
    {
        let conn = db.lock().unwrap();
        // 태평양 초기화 1시간 전 행(day는 그 순간의 UTC 날짜).
        conn.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('gemini', 'm', ?1, 'succeeded', 'chat', ?2, NULL)",
            params![today_utc_at(before_pacific), iso_at_unix(before_pacific)],
        )
        .unwrap();
        // 오프셋 표기 created_at도 실제 순간으로 복원된다.
        conn.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('gemini', 'm', ?1, 'succeeded', 'chat', ?2, NULL)",
            params![
                today_utc_at(now),
                format!("{}+09:00", &iso_at_unix(now + 9 * 3600)[..19])
            ],
        )
        .unwrap();
        // 파싱 불가 행은 종전 day 보정에 남는다.
        conn.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix)
             VALUES('gemini', 'm', ?1, 'succeeded', 'chat', 'x', NULL)",
            params![today_utc_at(now)],
        )
        .unwrap();
        Db::normalize_future_timestamps(&conn, now).unwrap();
    }
    let events = db.usage_events("gemini", 0).unwrap();
    assert_eq!(events.len(), 2, "복원된 2행만 이벤트 집계");
    assert!(events.iter().any(|e| e.ts_unix == before_pacific));
    assert!(events.iter().any(|e| e.ts_unix == now));
    // 태평양 창(초기화 이후)에는 초기화 전 행이 세어지지 않는다.
    let sums = db
        .usage_sums(
            "gemini",
            now,
            utc_month_start_unix_at(now),
            &crate::quota::day_boundaries(now, utc_day_start_unix_at(now)),
        )
        .unwrap();
    assert_eq!(sums.day_windows[1].0, 1, "태평양 창은 초기화 뒤 행만");
    let legacy = db.legacy_today_counts_all_at(now).unwrap();
    assert_eq!(legacy.get("gemini"), Some(&1), "파싱 불가 행만 보정");
}

#[test]
fn reserve_row_stamped_at_checked_instant_ei2() {
    // EI2 결함3: 예약 행의 ts_unix·day·created_at은 한도 검사
    // 경계와 같은 순간으로 찍힌다(검사 뒤 자정 경계 분리 금지).
    let db = Db::open_in_memory().unwrap();
    let checked_at = utc_day_start_unix_at(now_unix()) - 1; // 어제 23:59:59 UTC
    let boundaries = crate::quota::day_boundaries(checked_at, utc_day_start_unix_at(checked_at));
    let reserved = db
        .usage_reserve_atomic(
            "groq",
            "m",
            "chat",
            false,
            10,
            checked_at,
            utc_month_start_unix_at(checked_at),
            &boundaries,
            |_, _| Ok(false),
        )
        .unwrap();
    let (id, _) = reserved.unwrap();
    let conn = db.lock().unwrap();
    let (day, created_at, ts_unix): (String, String, i64) = conn
        .query_row(
            "SELECT day, created_at, ts_unix FROM usage WHERE id=?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(ts_unix, checked_at);
    assert_eq!(day, today_utc_at(checked_at));
    assert_eq!(created_at, iso_at_unix(checked_at));
}

#[test]
fn lease_renew_never_shortens_or_accepts_bad_ttl_ei2() {
    // EI2 결함4 잔존분: 갱신은 기존 만료를 줄이지 않고, ttl 0
    // 이하는 성공으로 보고하지 않는다.
    let db = Db::open_in_memory().unwrap();
    assert!(db.send_lease_acquire_slots("keep-a", 1, 2, 3600).unwrap());
    let expiry = |db: &Db| -> i64 {
        let conn = db.lock().unwrap();
        conn.query_row(
            "SELECT expires_at_unix FROM stream_leases WHERE lease_id='keep-a#0'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    };
    let before = expiry(&db);
    assert_eq!(db.lease_renew("keep-a", 1).unwrap(), 1);
    assert_eq!(expiry(&db), before, "짧은 ttl 갱신이 만료를 줄이면 안 됨");
    assert_eq!(db.lease_renew("keep-a", 0).unwrap(), 0);
    assert_eq!(db.lease_renew("keep-a", -10).unwrap(), 0);
    assert_eq!(expiry(&db), before);
}

#[test]
fn routing_by_day_uses_utc_date_of_ts_unix_ei2() {
    // EI2 결함6: 오프셋 표기 ts 행도 ts_unix의 UTC 날짜로 분류한다.
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    let day_start = utc_day_start_unix_at(now);
    {
        let conn = db.lock().unwrap();
        // UTC 어제 23시 = KST 오늘 08시 표기 행.
        conn.execute(
            "INSERT INTO routing_log(ts, ts_unix, specialty, candidates_json, success, request_id, provider, status)
             VALUES(?1, ?2, 'general', '[]', 1, 'req-offset', 'groq', 'success')",
            params![
                format!("{}T08:00:00+09:00", today_utc_at(day_start)),
                day_start - 3600
            ],
        )
        .unwrap();
    }
    let stats = db.routing_stats_at(0, now).unwrap();
    assert_eq!(stats.by_day.len(), 1);
    assert_eq!(stats.by_day[0].day, today_utc_at(day_start - 3600));
    assert_eq!(stats.by_day[0].attempts, 1);
}

#[test]
fn v5_partial_schema_duplicate_rows_merge_before_unique_index_em2() {
    // EM2 결함1: PK·유일 제약 없는 부분 스키마에 중복 행이 쌓여도
    // 시작 때 테이블별 규칙(최신 updated_at 유지, corrections count
    // 합산·상한, provider_state 세대 최대값, 리스 만료 최대값)으로
    // 병합한 뒤 유일 인덱스를 만들고, 실패 목록은 비어 있다.
    let path = temp_db_path("v5-duplicate-merge-em2");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT, value TEXT, updated_at TEXT);
             INSERT INTO settings VALUES('theme','dark','2026-01-01T00:00:00Z');
             INSERT INTO settings VALUES('theme','light','2026-02-01T00:00:00Z');
             CREATE TABLE provider_state (provider TEXT, base_url TEXT, model TEXT,
                 last4 TEXT, connected_flag INTEGER, disabled_reason TEXT,
                 cooldown_until TEXT, config_generation INTEGER, updated_at TEXT);
             INSERT INTO provider_state VALUES('groq','https://old','m1','1111',1,NULL,NULL,5,'2026-01-01T00:00:00Z');
             INSERT INTO provider_state VALUES('groq','https://new','m2','2222',1,NULL,NULL,2,'2026-02-01T00:00:00Z');
             CREATE TABLE corrections (id INTEGER, from_code TEXT, to_code TEXT,
                 count INTEGER, updated_at TEXT);
             INSERT INTO corrections VALUES(1,'general','math',2,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(2,'general','math',3,'2026-02-01T00:00:00Z');
             INSERT INTO corrections VALUES(3,'general','code:debug',600000,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(4,'general','code:debug',600000,'2026-02-01T00:00:00Z');
             INSERT INTO corrections VALUES(2,'general','writing:blog',1,'2026-02-01T00:00:00Z');
             CREATE TABLE preferences (code TEXT, weight REAL, updated_at TEXT);
             INSERT INTO preferences VALUES('math',1.0,'2026-01-01T00:00:00Z');
             INSERT INTO preferences VALUES('math',2.0,'2026-02-01T00:00:00Z');
             CREATE TABLE preference_manual (code TEXT, weight REAL, updated_at TEXT);
             INSERT INTO preference_manual VALUES('math',1.0,'2026-01-01T00:00:00Z');
             INSERT INTO preference_manual VALUES('math',2.0,'2026-02-01T00:00:00Z');
             CREATE TABLE stream_leases (lease_id TEXT, expires_at_unix INTEGER);
             INSERT INTO stream_leases VALUES('lease-1',100);
             INSERT INTO stream_leases VALUES('lease-1',9999999999);
             CREATE TABLE correction_once_keys (key TEXT, from_code TEXT,
                 to_code TEXT, created_at TEXT);
             INSERT INTO correction_once_keys VALUES('k1','general','math','2026-01-01T00:00:00Z');
             INSERT INTO correction_once_keys VALUES('k1','general','code:debug','2026-02-01T00:00:00Z');
             CREATE TABLE onboarding (id INTEGER, done INTEGER, step INTEGER,
                 provider TEXT, updated_at TEXT);
             INSERT INTO onboarding VALUES(1,0,1,'groq','2026-01-01T00:00:00Z');
             INSERT INTO onboarding VALUES(1,0,2,'gemini','2026-02-01T00:00:00Z');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    // 백업 임시파일 크래시 잔존(EM2 결함5): 패턴 파일만 지우고
    // 일반 파일·디렉터리는 남긴다.
    let dir = path.parent().unwrap().to_path_buf();
    std::fs::write(dir.join(".shared.db.bak-1.tmp.123.456.0"), b"stale").unwrap();
    std::fs::write(dir.join("keep.txt"), b"keep").unwrap();
    std::fs::create_dir_all(dir.join(".x.tmp.dir")).unwrap();

    let db = Db::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SUPPORTED_DB_VERSION);
    assert!(db.repair_warning().is_none(), "병합 성공 시 배너 없음");
    assert_eq!(db.settings().unwrap().theme, "light", "최신 설정 유지");
    assert!(
        !dir.join(".shared.db.bak-1.tmp.123.456.0").exists(),
        "임시파일 정리"
    );
    assert!(dir.join("keep.txt").exists());
    assert!(dir.join(".x.tmp.dir").is_dir(), "디렉터리는 건드리지 않음");
    {
        let conn = db.lock().unwrap();
        let count_of = |table: &str| -> i64 {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
        };
        assert_eq!(count_of("settings"), 1);
        assert_eq!(count_of("provider_state"), 1);
        assert_eq!(count_of("corrections"), 3);
        assert_eq!(count_of("preferences"), 1);
        assert_eq!(count_of("preference_manual"), 1);
        assert_eq!(count_of("stream_leases"), 1);
        assert_eq!(count_of("correction_once_keys"), 1);
        assert_eq!(count_of("onboarding"), 1);
        let (base_url, generation): (String, i64) = conn
            .query_row(
                "SELECT base_url, config_generation FROM provider_state WHERE provider='groq'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(base_url, "https://new", "최신 provider 행 유지");
        assert_eq!(generation, 5, "세대는 최대값 유지(CAS 후퇴 방지)");
        let math_count: i64 = conn
            .query_row(
                "SELECT count FROM corrections WHERE from_code='general' AND to_code='math'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(math_count, 5, "교정 count 합산");
        let coding_count: i64 = conn
            .query_row(
                "SELECT count FROM corrections WHERE from_code='general' AND to_code='code:debug'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(coding_count, 1_000_000, "교정 count 상한");
        let expiry: i64 = conn
            .query_row(
                "SELECT expires_at_unix FROM stream_leases WHERE lease_id='lease-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(expiry, 9_999_999_999, "리스 만료 최대값 유지");
        let distinct_ids: i64 = conn
            .query_row("SELECT COUNT(DISTINCT id) FROM corrections", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(distinct_ids, 3, "중복 id 재배정");
        let step: i64 = conn
            .query_row("SELECT step FROM onboarding WHERE id=1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(step, 2, "최신 온보딩 유지");
        // 유일 인덱스가 실제로 만들어져 중복 삽입이 막힌다.
        assert!(conn
            .execute(
                "INSERT INTO settings(key, value, updated_at) VALUES('theme','dark','2026-03-01T00:00:00Z')",
                [],
            )
            .is_err());
        // upsert 경로도 닿는다.
        conn.execute(
            "INSERT INTO corrections(from_code, to_code, count, updated_at)
             VALUES('general','math',1,'2026-03-01T00:00:00Z')
             ON CONFLICT(from_code, to_code) DO UPDATE SET count=count+1",
            [],
        )
        .unwrap();
    }
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repair_failure_is_collected_for_startup_banner_em2() {
    // EM2 결함1: 병합·인덱스 생성이 끝내 실패하면 시작을 막지 않되
    // 실패 목록을 반환해 배너로 표면화한다(무고지 해소).
    let path = temp_db_path("repair-failure-banner-em2");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT, value TEXT, updated_at TEXT);
             INSERT INTO settings VALUES('theme','dark','2026-01-01T00:00:00Z');
             INSERT INTO settings VALUES('theme','light','2026-02-01T00:00:00Z');
             CREATE TRIGGER block_settings_delete BEFORE DELETE ON settings
             BEGIN SELECT RAISE(ABORT, 'delete blocked'); END;
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    let warning = db.repair_warning().expect("실패 목록이 배너 문구로 반환");
    assert!(warning.contains("settings"), "실패 테이블 명시: {warning}");
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn record_routing_rejects_unbounded_and_inconsistent_input_eu2() {
    // EU2 결함6: 길이·개수·수치 상한과 상태·성공 정합.
    let db = Db::open_in_memory().unwrap();
    let base = RoutingRecord {
        request_id: Some("req-eu2".to_string()),
        specialty: "coding".to_string(),
        confidence: Some(0.5),
        candidates: vec!["groq".to_string()],
        provider: Some("groq".to_string()),
        model: Some("m".to_string()),
        score: Some(1.0),
        status: "failed".to_string(),
        chosen_provider: None,
        latency_ms: Some(10),
        success: false,
        http_status: Some(500),
    };
    assert!(db.record_routing(&base).is_ok());
    for bad in [
        RoutingRecord {
            specialty: "x".repeat(65),
            ..base.clone()
        },
        RoutingRecord {
            candidates: vec!["groq".to_string(); 33],
            ..base.clone()
        },
        RoutingRecord {
            candidates: vec!["x".repeat(65)],
            ..base.clone()
        },
        RoutingRecord {
            model: Some("x".repeat(201)),
            ..base.clone()
        },
        RoutingRecord {
            latency_ms: Some(3_600_001),
            ..base.clone()
        },
        RoutingRecord {
            http_status: Some(99),
            ..base.clone()
        },
        RoutingRecord {
            http_status: Some(600),
            ..base.clone()
        },
        RoutingRecord {
            score: Some(1_000_001.0),
            ..base.clone()
        },
        // blocked+success 조합 거부.
        RoutingRecord {
            status: "blocked".to_string(),
            success: true,
            chosen_provider: Some("groq".to_string()),
            ..base.clone()
        },
        RoutingRecord {
            status: "success".to_string(),
            ..base.clone()
        },
        RoutingRecord {
            status: "success".to_string(),
            success: true,
            chosen_provider: Some("gemini".to_string()),
            ..base.clone()
        },
    ] {
        assert!(db.record_routing(&bad).is_err(), "{bad:?}");
    }
    assert_eq!(db.routing_stats(0).unwrap().total, 1, "거부분 미기록");
}

#[test]
fn mask_legacy_last4_uses_sanitize_criteria_ew2() {
    // EW2 결함9: 서식 문자·유니코드 공백이 든 4자 값도 소급
    // 마스킹으로 DB에서 ****가 돼야 한다(SQL 공백 4종 검사로는 잔존).
    let db = Db::open_in_memory().unwrap();
    {
        let conn = db.lock().unwrap();
        for (provider, last4) in [
            ("groq", "ab\u{200b}c"),
            ("gemini", "ab\u{00a0}c"),
            ("nvidia", "ab\u{3000}c"),
            ("cohere", "9876"),
            ("glm", "   "),
        ] {
            conn.execute(
                "INSERT INTO provider_state(provider, last4, updated_at) VALUES(?1, ?2, '2026-01-01T00:00:00Z')
                 ON CONFLICT(provider) DO UPDATE SET last4=excluded.last4",
                params![provider, last4],
            )
            .unwrap();
        }
        Db::mask_legacy_last4(&conn);
        let read = |provider: &str| -> Option<String> {
            conn.query_row(
                "SELECT last4 FROM provider_state WHERE provider=?1",
                params![provider],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(read("groq").as_deref(), Some("****"));
        assert_eq!(read("gemini").as_deref(), Some("****"));
        assert_eq!(read("nvidia").as_deref(), Some("****"));
        assert_eq!(read("cohere").as_deref(), Some("9876"));
        assert_eq!(read("glm"), None);
    }
}

#[test]
fn ex2_v5_repair_backup_and_merge_atomicity() {
    // EX2 결함1·2: v5 자가복구 병합 전에 백업을 남기고, 병합
    // 실패 시 부분 반영(count 이중합산)이 남지 않는다.
    let path = temp_db_path("ex2-repair-backup");
    let dir = path.parent().unwrap().to_path_buf();
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT, value TEXT, updated_at TEXT);
             INSERT INTO settings VALUES('theme','dark','2026-01-01T00:00:00Z');
             INSERT INTO settings VALUES('theme','light','2026-02-01T00:00:00Z');
             CREATE TABLE corrections (id INTEGER, from_code TEXT, to_code TEXT,
                 count INTEGER, updated_at TEXT);
             INSERT INTO corrections VALUES(1,'general','math',2,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(2,'general','math',3,'2026-02-01T00:00:00Z');
             CREATE TRIGGER block_corrections_delete BEFORE DELETE ON corrections
             BEGIN SELECT RAISE(ABORT, 'delete blocked'); END;
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert!(db.repair_warning().is_some(), "병합 실패 고지");
    assert_eq!(db.settings().unwrap().theme, "light");
    {
        let conn = db.lock().unwrap();
        let counts: Vec<i64> = conn
            .prepare("SELECT count FROM corrections ORDER BY rowid")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(counts, vec![2, 3], "실패한 병합의 부분 반영 없음");
        conn.execute_batch("DROP TRIGGER block_corrections_delete;")
            .unwrap();
    }
    drop(db);
    // 복구 전 백업에는 병합 전 중복 행이 그대로 있다.
    let backup = dir.join("shared.db.bak-5");
    assert!(backup.exists(), "자가복구 전 백업 존재");
    {
        let conn = Connection::open(&backup).unwrap();
        let settings_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM settings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(settings_rows, 2, "백업은 병합 전 상태");
    }
    // 트리거를 지운 뒤 다시 열면 병합이 한 번만 적용된다.
    let db = Db::open(&path).unwrap();
    {
        let conn = db.lock().unwrap();
        let (rows, count): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(count), 0) FROM corrections",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((rows, count), (1, 5), "count 이중합산 없음");
    }
    drop(db);
    assert!(
        dir.join("shared.db.bak-5-2").exists(),
        "병합 복구 전에도 세대 백업"
    );
    // 변경 없는 정상 재시작은 새 백업을 만들지 않는다.
    let db = Db::open(&path).unwrap();
    drop(db);
    assert!(
        !dir.join("shared.db.bak-5-3").exists(),
        "정상 시작 백업 churn 없음"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ex2_correction_count_corruption_recovers() {
    // EX2 결함3·25: NULL·음수·Inf·타입 손상 count 정규화와
    // 병합 합산 하한.
    let path = temp_db_path("ex2-count-corruption");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE corrections (id INTEGER, from_code TEXT, to_code TEXT,
                 count INTEGER, updated_at TEXT);
             INSERT INTO corrections VALUES(1,'general','math',NULL,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(2,'general','code:debug',-5,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(3,'general','writing:blog',9e999,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(4,'math','general','abc','2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(5,'math','code:debug','7','2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(6,'code:debug','math',-5,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(7,'code:debug','math',3,'2026-02-01T00:00:00Z');
             INSERT INTO corrections VALUES(8,'writing:blog','math',-5,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(9,'writing:blog','math',-2,'2026-02-01T00:00:00Z');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    {
        let conn = db.lock().unwrap();
        let count_of = |from: &str, to: &str| -> i64 {
            conn.query_row(
                "SELECT count FROM corrections WHERE from_code=?1 AND to_code=?2",
                params![from, to],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(count_of("general", "math"), 1, "NULL count 복구");
        assert_eq!(count_of("general", "code:debug"), 1, "음수 count 복구");
        assert_eq!(count_of("general", "writing:blog"), 1, "Inf count 복구");
        assert_eq!(count_of("math", "general"), 1, "쓰레기 TEXT count 복구");
        assert_eq!(count_of("math", "code:debug"), 7, "숫자 TEXT count 유지");
        assert_eq!(count_of("code:debug", "math"), 3, "음수는 합산 제외");
        assert_eq!(count_of("writing:blog", "math"), 1, "합계 하한 1");
    }
    // 정규화 뒤 교정 누적이 다시 동작한다.
    let correction = crate::memory::memory_correct(&db, "general", "math").unwrap();
    assert_eq!(correction.count, 2);
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2_id_normalization_history_usage_routing() {
    // EX2 결함4·5·26: 기존 id 컬럼의 NULL·중복·TEXT id 정규화와
    // 유일 인덱스·채움 트리거 상시 보장.
    let path = temp_db_path("ex2-id-normalization");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE history (id INTEGER, ts TEXT, specialty TEXT, provider TEXT,
                 model TEXT, status TEXT, preview TEXT, body TEXT);
             INSERT INTO history VALUES(NULL,'2026-01-01T00:00:00Z','general','groq','m','success','a',NULL);
             INSERT INTO history VALUES(5,'2026-01-02T00:00:00Z','general','groq','m','success','b',NULL);
             INSERT INTO history VALUES(5,'2026-01-03T00:00:00Z','general','groq','m','success','c',NULL);
             INSERT INTO history VALUES('7','2026-01-04T00:00:00Z','general','groq','m','success','d',NULL);
             CREATE TABLE usage (id INTEGER, provider TEXT, model TEXT, day TEXT,
                 status TEXT, http_status INTEGER, latency_ms INTEGER, purpose TEXT,
                 created_at TEXT, ts_unix INTEGER, tokens_est INTEGER);
             INSERT INTO usage VALUES(NULL,'groq','m','2026-01-01','succeeded',200,1,'chat','2026-01-01T00:00:00Z',1767225600,10);
             INSERT INTO usage VALUES(3,'groq','m','2026-01-01','succeeded',200,1,'chat','2026-01-01T00:00:00Z',1767225600,10);
             INSERT INTO usage VALUES(3,'groq','m','2026-01-01','succeeded',200,1,'chat','2026-01-01T00:00:00Z',1767225600,10);
             CREATE TABLE routing_log (id INTEGER, ts TEXT, ts_unix INTEGER, specialty TEXT,
                 confidence REAL, candidates_json TEXT, chosen_provider TEXT,
                 latency_ms INTEGER, success INTEGER, http_status INTEGER,
                 request_id TEXT, provider TEXT, model TEXT, score REAL, status TEXT);
             INSERT INTO routing_log VALUES(NULL,'2026-01-01T00:00:00Z',1767225600,'general',0.5,'[]','groq',1,1,200,'r1','groq','m',1.0,'success');
             INSERT INTO routing_log VALUES(2,'2026-01-01T00:00:00Z',1767225600,'general',0.5,'[]','groq',1,1,200,'r2','groq','m',1.0,'success');
             INSERT INTO routing_log VALUES(2,'2026-01-01T00:00:00Z',1767225600,'general',0.5,'[]','groq',1,1,200,'r3','groq','m',1.0,'success');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    {
        let conn = db.lock().unwrap();
        for table in ["history", "usage", "routing_log"] {
            let (rows, distinct_ids, bad_types): (i64, i64, i64) = conn
                .query_row(
                    &format!(
                        "SELECT COUNT(*), COUNT(DISTINCT id),
                                SUM(CASE WHEN typeof(id)<>'integer' OR id<=0 THEN 1 ELSE 0 END)
                         FROM {table}"
                    ),
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(rows, distinct_ids, "{table} id 유일");
            assert_eq!(bad_types, 0, "{table} id 타입 정규화");
        }
    }
    // 새 삽입도 id가 채워지고 반환 id로 삭제·갱신이 닿는다.
    let history_id = db
        .history_insert("general", "groq", "m", "success", "new", None)
        .unwrap();
    assert!(history_id > 0);
    assert_eq!(db.history_delete_one(history_id).unwrap(), 1);
    let usage_id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    db.usage_finish(usage_id, "succeeded", Some(200), 1, Some(20))
        .unwrap();
    assert_eq!(
        db.usage_status(usage_id).unwrap().as_deref(),
        Some("succeeded")
    );
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2_merge_sqlite_equality_separator_and_keeper() {
    // EX2 결함13·14·15: SQLite 동등성 그룹화, 구분자 충돌 없음,
    // 쓰레기 updated_at keeper 오선정 방지, provider 필드 병합.
    let path = temp_db_path("ex2-merge-equality");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT COLLATE NOCASE, value TEXT, updated_at TEXT);
             INSERT INTO settings VALUES('Theme','dark','2026-01-01T00:00:00Z');
             INSERT INTO settings VALUES('theme','light','2026-02-01T00:00:00Z');
             CREATE TABLE corrections (id INTEGER, from_code TEXT, to_code TEXT,
                 count INTEGER, updated_at TEXT);
             INSERT INTO corrections VALUES(1,'a'||char(31)||'t:b','c',1,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(2,'a','b'||char(31)||'t:c',1,'2026-01-01T00:00:00Z');
             CREATE TABLE provider_state (provider, base_url TEXT, model TEXT, last4 TEXT,
                 connected_flag INTEGER, disabled_reason TEXT, cooldown_until TEXT,
                 config_generation INTEGER, updated_at TEXT);
             INSERT INTO provider_state VALUES(1,'https://int','m1','1111',1,NULL,NULL,1,'2026-01-01T00:00:00Z');
             INSERT INTO provider_state VALUES(1.0,'https://real','m2','2222',1,NULL,NULL,2,'2026-02-01T00:00:00Z');
             INSERT INTO provider_state VALUES('groq',NULL,'m-new',NULL,1,NULL,NULL,3,'2026-02-01T00:00:00Z');
             INSERT INTO provider_state VALUES('groq','https://blob','m-blob','9876',1,'reason',NULL,9,X'FF');
             INSERT INTO provider_state VALUES('groq','https://garbage','m-garbage',NULL,1,NULL,NULL,4,'zzzz-not-iso');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.settings().unwrap().theme, "light", "NOCASE 중복 병합");
    {
        let conn = db.lock().unwrap();
        let corrections: i64 = conn
            .query_row("SELECT COUNT(*) FROM corrections", [], |row| row.get(0))
            .unwrap();
        assert_eq!(corrections, 2, "구분자 충돌로 다른 쌍이 병합되지 않음");
        let numeric_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM provider_state WHERE provider IN (1, 1.0)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(numeric_rows, 1, "INTEGER 1과 REAL 1.0 병합");
        let (base_url, model, last4, generation): (String, String, String, i64) = conn
            .query_row(
                "SELECT base_url, model, last4, config_generation
                 FROM provider_state WHERE provider='groq'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(model, "m-new", "유효 ISO 행이 keeper");
        assert_eq!(base_url, "https://garbage", "필드별 최신 비NULL 병합");
        assert_eq!(last4, "9876", "필드별 최신 비NULL 병합");
        assert_eq!(generation, 9, "세대 최대값 유지");
    }
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2_index_trigger_collision_recreated() {
    // EX2 결함7: 이름만 같은 잘못된 인덱스·트리거를 정의 대조 후 재생성.
    let path = temp_db_path("ex2-index-collision");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT, value TEXT, updated_at TEXT);
             CREATE INDEX idx_settings_key_ed2 ON settings(value);
             CREATE TABLE history (id INTEGER, ts TEXT, specialty TEXT, provider TEXT,
                 model TEXT, status TEXT, preview TEXT, body TEXT);
             CREATE TRIGGER trg_history_id_fill_ed2 AFTER INSERT ON history
             BEGIN SELECT 1; END;
             CREATE TABLE usage (id INTEGER, provider TEXT, model TEXT, day TEXT,
                 status TEXT, http_status INTEGER, latency_ms INTEGER, purpose TEXT,
                 created_at TEXT, ts_unix INTEGER, tokens_est INTEGER);
             CREATE INDEX idx_usage_id_ex2 ON usage(provider);
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute_batch("INSERT INTO settings VALUES('theme','dark','2026-01-01T00:00:00Z');")
            .unwrap();
        assert!(
            conn.execute(
                "INSERT INTO settings VALUES('theme','light','2026-02-01T00:00:00Z')",
                [],
            )
            .is_err(),
            "유일 인덱스로 재생성됨"
        );
    }
    let history_id = db
        .history_insert("general", "groq", "m", "success", "p", None)
        .unwrap();
    assert!(history_id > 0, "트리거 재생성으로 id 채움");
    assert_eq!(db.history_delete_one(history_id).unwrap(), 1);
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2_case_generated_view_without_rowid() {
    // EX2 결함8·11: 대소문자 컬럼, 생성 컬럼, 뷰 점유,
    // WITHOUT ROWID 테이블이 시작을 막지 않는다.
    let path = temp_db_path("ex2-object-kinds");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE SETTINGS (KEY TEXT, VALUE TEXT, UPDATED_AT TEXT);
             INSERT INTO SETTINGS VALUES('theme','dark','2026-01-01T00:00:00Z');
             CREATE TABLE corrections (id INTEGER, from_code TEXT, to_code TEXT,
                 count INTEGER GENERATED ALWAYS AS (1) STORED, updated_at TEXT);
             INSERT INTO corrections(id, from_code, to_code, updated_at)
             VALUES(1,'general','math','2026-01-01T00:00:00Z');
             CREATE VIEW preferences AS
                 SELECT 'math' AS code, 1.0 AS weight,
                        '2026-01-01T00:00:00Z' AS updated_at;
             CREATE TABLE stream_leases (lease_id TEXT PRIMARY KEY,
                 expires_at_unix INTEGER) WITHOUT ROWID;
             INSERT INTO stream_leases VALUES('lease-1', 9999999999);
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(db.settings().unwrap().theme, "dark", "대문자 컬럼 유지");
    let warning = db.repair_warning().expect("생성 컬럼·뷰 복구 고지");
    assert!(warning.contains("corrections"), "{warning}");
    {
        let conn = db.lock().unwrap();
        let weight: f64 = conn
            .query_row(
                "SELECT weight FROM preferences WHERE code='math'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(weight, 1.0, "뷰 행이 테이블로 복사됨");
        assert_eq!(
            Db::object_kind(&conn, "preferences_view_backup_ex2").as_deref(),
            Some("view"),
            "원본 뷰 보존"
        );
        let leases: i64 = conn
            .query_row("SELECT COUNT(*) FROM stream_leases", [], |row| row.get(0))
            .unwrap();
        assert_eq!(leases, 1, "WITHOUT ROWID 행 유지");
    }
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2_onboarding_id_and_preference_manual_view() {
    // EX2 결함9·11: onboarding NULL·비1 id 정규화와
    // preference_manual 뷰가 온보딩·메모리 연산을 막지 않음.
    let path = temp_db_path("ex2-onboarding-manual-view");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE onboarding (id INTEGER, done INTEGER, step INTEGER,
                 provider TEXT, updated_at TEXT);
             INSERT INTO onboarding VALUES(NULL,0,1,'groq','2026-01-01T00:00:00Z');
             INSERT INTO onboarding VALUES(7,0,2,'gemini','2026-02-01T00:00:00Z');
             INSERT INTO onboarding VALUES('x',1,3,NULL,'garbage');
             CREATE VIEW preference_manual AS
                 SELECT 'math' AS code, 2.0 AS weight,
                        '2026-01-01T00:00:00Z' AS updated_at;
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    let onboarding = crate::memory::onboarding_get(&db).unwrap();
    assert_eq!(onboarding.step, 2, "최신 행이 id=1로 정규화");
    assert_eq!(onboarding.provider.as_deref(), Some("gemini"));
    {
        let conn = db.lock().unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM onboarding WHERE id=1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 1);
        assert_eq!(
            Db::object_kind(&conn, "preference_manual").as_deref(),
            Some("table"),
            "뷰가 테이블로 복구됨"
        );
    }
    let patched = crate::memory::onboarding_patch(&db, None, Some(3), None).unwrap();
    assert_eq!(patched.step, 3);
    let memory = crate::memory::memory_get(&db).unwrap();
    assert!(
        memory
            .preferences
            .iter()
            .any(|preference| preference.code == "math" && preference.manual_weight == 2.0),
        "뷰 수동값이 메모리 조회에 반영"
    );
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());

    // 실행 중 preference_manual이 뷰로 바뀌어도 온보딩은 동작한다.
    let db = Db::open_in_memory().unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute_batch(
            "CREATE VIEW preference_manual AS
                 SELECT 'math' AS code, 1.0 AS weight,
                        '2026-01-01T00:00:00Z' AS updated_at;",
        )
        .unwrap();
    }
    let patched = crate::memory::onboarding_patch(&db, Some(true), Some(1), None).unwrap();
    assert!(patched.done);
    assert!(crate::memory::memory_get(&db).is_ok(), "메모리 연산도 복구");
}

#[test]
fn ex2_config_generation_cap_and_type() {
    // EX2 결함10: 세대 오버플로 캡과 TEXT·NULL 세대 정규화.
    let path = temp_db_path("ex2-generation");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE provider_state (provider TEXT, base_url TEXT, model TEXT,
                 last4 TEXT, connected_flag INTEGER, disabled_reason TEXT,
                 cooldown_until TEXT, config_generation, updated_at TEXT);
             INSERT INTO provider_state VALUES('groq',NULL,NULL,NULL,0,NULL,NULL,9223372036854775807,'2026-01-01T00:00:00Z');
             INSERT INTO provider_state VALUES('gemini',NULL,NULL,NULL,0,NULL,NULL,'5','2026-01-01T00:00:00Z');
             INSERT INTO provider_state VALUES('nvidia',NULL,NULL,NULL,0,NULL,NULL,NULL,'2026-01-01T00:00:00Z');
             INSERT INTO provider_state VALUES('cohere',NULL,NULL,NULL,0,NULL,NULL,9e999,'2026-01-01T00:00:00Z');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert_eq!(
        db.provider_state("groq").unwrap().config_generation,
        CONFIG_GENERATION_CAP
    );
    assert_eq!(db.provider_state("gemini").unwrap().config_generation, 5);
    assert_eq!(db.provider_state("nvidia").unwrap().config_generation, 0);
    assert_eq!(db.provider_state("cohere").unwrap().config_generation, 0);
    db.save_key_meta("groq", "https://x", "m", Some("9876"), false)
        .unwrap();
    assert_eq!(
        db.provider_state("groq").unwrap().config_generation,
        CONFIG_GENERATION_CAP,
        "상한에서 동결 없이 캡 유지"
    );
    db.save_key_meta("gemini", "https://x", "m", Some("9876"), false)
        .unwrap();
    assert_eq!(db.provider_state("gemini").unwrap().config_generation, 6);
    // 실행 중 타입 손상도 저장 SQL이 정규화한다.
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "UPDATE provider_state SET config_generation='abc' WHERE provider='nvidia'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE provider_state SET config_generation=NULL WHERE provider='cohere'",
            [],
        )
        .unwrap();
    }
    db.clear_key_meta("nvidia").unwrap();
    assert_eq!(db.provider_state("nvidia").unwrap().config_generation, 1);
    db.clear_key_meta("cohere").unwrap();
    assert_eq!(db.provider_state("cohere").unwrap().config_generation, 1);
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2_backup_tmp_scope_and_prune_normalization() {
    // EX2 결함12·24: 임시파일 정리는 자기 백업명만, 보존정리는
    // .bak-01/.bak-1 정규화 개수 판정.
    let path = temp_db_path("ex2-backup-scope");
    let dir = path.parent().unwrap().to_path_buf();
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA user_version = 5;").unwrap();
    }
    for name in [
        ".shared.db.bak-1.tmp.1.2.3",
        ".shared.db.bak-1-2.tmp.9",
        ".other.tmp.1.2",
        ".shared.db.bak-x.tmp.1",
        ".shared.db.bak-1.tmp.abc",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    let db = Db::open(&path).unwrap();
    drop(db);
    assert!(!dir.join(".shared.db.bak-1.tmp.1.2.3").exists());
    assert!(!dir.join(".shared.db.bak-1-2.tmp.9").exists());
    assert!(dir.join(".other.tmp.1.2").exists(), "남의 임시파일 보존");
    assert!(
        dir.join(".shared.db.bak-x.tmp.1").exists(),
        "버전 판정 실패 보존"
    );
    assert!(
        dir.join(".shared.db.bak-1.tmp.abc").exists(),
        "형식 밖 보존"
    );

    for name in [
        "shared.db.bak-01",
        "shared.db.bak-1",
        "shared.db.bak-2",
        "shared.db.bak-3",
    ] {
        std::fs::write(dir.join(name), b"old").unwrap();
    }
    Db::prune_old_migration_backups(&path, &dir.join("shared.db.bak-3"));
    let remaining: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("shared.db.bak-"))
        .collect();
    assert_eq!(remaining.len(), 2, "정규화 후 합계 상한 2개: {remaining:?}");
    assert!(dir.join("shared.db.bak-3").exists(), "방금 만든 백업 보존");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ex2_key_intent_type_corruption() {
    // EX2 결함17: key_intent 타입 손상 행 정리와 목록 결정성.
    let db = Db::open_in_memory().unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute_batch(
            "INSERT INTO settings(key, value, updated_at)
             VALUES('key_intent:groq', X'00FF', '2026-01-01T00:00:00Z');
             INSERT INTO settings(key, value, updated_at)
             VALUES('key_intent:gemini', 5, '2026-01-01T00:00:00Z');
             INSERT INTO settings(key, value, updated_at)
             VALUES('keyXintent:bad', 'x', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
    }
    assert_eq!(
        db.key_intent_providers().unwrap(),
        vec!["gemini".to_string(), "groq".to_string()],
        "LIKE 와일드카드 오탐 없음"
    );
    assert_eq!(db.key_intent_get("groq").unwrap(), None, "손상 의도 정리");
    assert_eq!(
        db.key_intent_providers().unwrap(),
        vec!["gemini".to_string()]
    );
    db.key_intent_set("groq", "{\"ok\":true}").unwrap();
    assert_eq!(
        db.key_intent_get("groq").unwrap().as_deref(),
        Some("{\"ok\":true}")
    );
}

#[test]
fn ex2_prune_type_and_rowid_cap() {
    // EX2 결함18·19: 보존정리 타입 취약과 중복 id 삭제 상한 우회.
    let path = temp_db_path("ex2-prune-rowid");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE usage (id INTEGER, provider TEXT, model TEXT, day TEXT,
                 status TEXT, http_status INTEGER, latency_ms INTEGER, purpose TEXT,
                 created_at TEXT, ts_unix, tokens_est INTEGER);
             WITH RECURSIVE cnt(x) AS (
                 SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 5001)
             INSERT INTO usage(id, provider, model, day, status, purpose, created_at, ts_unix)
             SELECT 1, 'groq', 'm', '2020-01-01', 'succeeded', 'chat',
                    '2020-01-01T00:00:00Z', 1577836800 FROM cnt;
             INSERT INTO usage VALUES(1,'groq','m','2999-01-01','succeeded',200,1,'chat','2999-01-01T00:00:00Z',32472144000,10);
             INSERT INTO usage VALUES(2,'groq','m','2020-01-01','succeeded',200,1,'chat','2020-01-01T00:00:00Z','0',10);
             INSERT INTO usage VALUES(3,'groq','m',X'FF','succeeded',200,1,'chat','2020-01-01T00:00:00Z',NULL,10);
             CREATE TABLE routing_log (id INTEGER, ts TEXT, ts_unix, specialty TEXT,
                 confidence REAL, candidates_json TEXT, chosen_provider TEXT,
                 latency_ms INTEGER, success INTEGER, http_status INTEGER,
                 request_id TEXT, provider TEXT, model TEXT, score REAL, status TEXT);
             INSERT INTO routing_log VALUES(1,'2020-01-01T00:00:00Z',1577836800,'general',0.5,'[]','groq',1,1,200,'old','groq','m',1.0,'success');
             INSERT INTO routing_log VALUES(1,'2999-01-01T00:00:00Z',32472144000,'general',0.5,'[]','groq',1,1,200,'new','groq','m',1.0,'success');
             INSERT INTO routing_log VALUES(2,'2020-01-01T00:00:00Z','0','general',0.5,'[]','groq',1,1,200,'text','groq','m',1.0,'success');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    // 시작 보존정리가 상한 5,000건만 지우고 최근 행·타입 손상
    // 행은 남긴다. 먼 미래 행은 정규화로 현재로 당겨진다.
    let db = Db::open(&path).unwrap();
    {
        let conn = db.lock().unwrap();
        let usage_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM usage", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            usage_rows, 4,
            "상한 초과 삭제 없음(오래된 1 + 최근 1 + 타입 손상 2)"
        );
        let routing_ids: Vec<String> = conn
            .prepare("SELECT request_id FROM routing_log ORDER BY request_id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            routing_ids,
            vec!["new".to_string(), "text".to_string()],
            "중복 id 최근 행 보존, 타입 손상 행 보존"
        );
    }
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2_merge_failure_deterministic_lookup_and_save_fallback() {
    // EX2 결함6: 병합 실패 시 조회 결정성과 저장 폴백.
    let path = temp_db_path("ex2-merge-failure-fallback");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT, value TEXT, updated_at TEXT);
             INSERT INTO settings VALUES('theme','dark','2026-01-01T00:00:00Z');
             INSERT INTO settings VALUES('theme','light','2026-02-01T00:00:00Z');
             CREATE TRIGGER block_settings_delete BEFORE DELETE ON settings
             BEGIN SELECT RAISE(ABORT, 'delete blocked'); END;
             CREATE TABLE corrections (id INTEGER, from_code TEXT, to_code TEXT,
                 count INTEGER, updated_at TEXT);
             INSERT INTO corrections VALUES(1,'general','math',2,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(2,'general','math',3,'2026-02-01T00:00:00Z');
             CREATE TRIGGER block_corrections_delete BEFORE DELETE ON corrections
             BEGIN SELECT RAISE(ABORT, 'delete blocked'); END;
             CREATE TABLE provider_state (provider TEXT, base_url TEXT, model TEXT,
                 last4 TEXT, connected_flag INTEGER, disabled_reason TEXT,
                 cooldown_until TEXT, config_generation INTEGER, updated_at TEXT);
             INSERT INTO provider_state VALUES('groq','https://old','m1','1111',1,NULL,NULL,1,'2026-01-01T00:00:00Z');
             INSERT INTO provider_state VALUES('groq','https://new','m2','2222',1,NULL,NULL,2,'2026-02-01T00:00:00Z');
             CREATE TRIGGER block_provider_delete BEFORE DELETE ON provider_state
             BEGIN SELECT RAISE(ABORT, 'delete blocked'); END;
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert!(db.repair_warning().is_some());
    assert_eq!(db.settings().unwrap().theme, "light", "결정적 조회");
    assert_eq!(
        db.provider_state("groq").unwrap().model.as_deref(),
        Some("m2"),
        "결정적 조회"
    );
    db.set_settings_batch(&[("theme", "dark")]).unwrap();
    assert_eq!(db.settings().unwrap().theme, "dark", "저장 폴백");
    db.save_key_meta("groq", "https://saved", "m3", Some("9876"), false)
        .unwrap();
    assert_eq!(
        db.provider_state("groq").unwrap().base_url.as_deref(),
        Some("https://saved"),
        "저장 폴백"
    );
    let correction = crate::memory::memory_correct(&db, "general", "math").unwrap();
    assert_eq!(correction.count, 6, "중복 합계 정확히 +1");
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2_memory_delete_synthetic_duplicate_id_and_manual_clamp() {
    // EX2 결함16·20·21: 합성 id 삭제, 중복 id 쌍 확정,
    // 선호 이전 수동값 클램프·결정적 선택.
    let path = temp_db_path("ex2-memory-delete-clamp");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE corrections (id INTEGER, from_code TEXT, to_code TEXT,
                 count INTEGER, updated_at TEXT);
             INSERT INTO corrections VALUES(5,'general','math',1,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(5,'general','code:debug',1,'2026-02-01T00:00:00Z');
             INSERT INTO corrections VALUES(9223372036854775807,'general','writing:blog',100,'2026-01-01T00:00:00Z');
             CREATE TABLE preferences (code TEXT, weight REAL, updated_at TEXT);
             INSERT INTO preferences VALUES('writing:blog',-10.0,'garbage');
             INSERT INTO preferences VALUES('writing:blog',5.0,'2026-02-01T00:00:00Z');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    // 시작 id 정규화가 중복 id를 재배정하므로 표시 id는 유일하다.
    let memory = crate::memory::memory_get(&db).unwrap();
    let mut ids: Vec<i64> = memory.corrections.iter().map(|c| c.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), memory.corrections.len(), "표시 id 유일");
    // 수동값 클램프: 표시 5 - 학습 100 = -95 → -10으로 자른다.
    let blog = memory
        .preferences
        .iter()
        .find(|preference| preference.code == "writing:blog")
        .expect("선호 행");
    assert_eq!(blog.manual_weight, -10.0, "이전 수동값 클램프");
    assert_eq!(blog.weight, 10.0);
    let debug = memory
        .corrections
        .iter()
        .find(|correction| correction.to_code == "code:debug")
        .expect("교정 행")
        .clone();
    assert_eq!(crate::memory::memory_delete(&db, debug.id).unwrap(), 1);
    let memory = crate::memory::memory_get(&db).unwrap();
    assert!(
        memory
            .corrections
            .iter()
            .all(|correction| correction.to_code != "code:debug"),
        "표시된 쌍만 삭제"
    );
    assert_eq!(memory.corrections.len(), 2);
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn ex2b_residual_tmp_order_index_definition_and_suffix() {
    // EX2b 잔여: 새 버전 DB 거부 시 임시파일 무삭제, 부분·
    // COLLATE 인덱스 재생성, i64 초과 백업 접미사 개수 판정.
    let path = temp_db_path("ex2b-residual");
    let dir = path.parent().unwrap().to_path_buf();
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA user_version = 99;").unwrap();
    }
    std::fs::write(dir.join(".shared.db.bak-5.tmp.1.2.3"), b"x").unwrap();
    assert!(Db::open(&path).is_err(), "새 버전 거부");
    assert!(
        dir.join(".shared.db.bak-5.tmp.1.2.3").exists(),
        "거부된 DB의 임시파일은 건드리지 않음"
    );
    let _ = std::fs::remove_dir_all(&dir);

    let path = temp_db_path("ex2b-index-def");
    let dir = path.parent().unwrap().to_path_buf();
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT, value TEXT, updated_at TEXT);
             CREATE UNIQUE INDEX idx_settings_key_ed2 ON settings(key)
                 WHERE value <> 'x';
             CREATE TABLE preferences (code TEXT, weight REAL, updated_at TEXT);
             CREATE UNIQUE INDEX idx_preferences_code_ed2
                 ON preferences(code COLLATE NOCASE);
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute_batch("INSERT INTO settings VALUES('theme','x','2026-01-01T00:00:00Z');")
            .unwrap();
        assert!(
            conn.execute(
                "INSERT INTO settings VALUES('theme','x','2026-02-01T00:00:00Z')",
                [],
            )
            .is_err(),
            "부분 인덱스 재생성"
        );
        conn.execute_batch(
            "INSERT INTO preferences VALUES('Math',1.0,'2026-01-01T00:00:00Z');
             INSERT INTO preferences VALUES('math',2.0,'2026-01-01T00:00:00Z');",
        )
        .unwrap();
    }
    drop(db);
    for name in [
        "shared.db.bak-99999999999999999999",
        "shared.db.bak-1",
        "shared.db.bak-2",
    ] {
        std::fs::write(dir.join(name), b"old").unwrap();
    }
    Db::prune_old_migration_backups(&path, &dir.join("shared.db.bak-2"));
    let remaining: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("shared.db.bak-"))
        .collect();
    assert_eq!(
        remaining.len(),
        2,
        "i64 초과 접미사도 개수 판정: {remaining:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ex2b_key_intent_no_resurrection_and_onboarding_without_rowid() {
    // EX2b 잔여: 손상 keeper 정리 뒤 옛 의도 부활 금지,
    // WITHOUT ROWID onboarding 중복 NULL id에서 keeper 보존.
    let intent_path = temp_db_path("ex2b-key-intent");
    {
        let conn = Connection::open(&intent_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT, value TEXT, updated_at TEXT);
             INSERT INTO settings VALUES('key_intent:groq', '{\"old\":true}', '2026-01-01T00:00:00Z');
             INSERT INTO settings VALUES('key_intent:groq', X'00FF', '2026-02-01T00:00:00Z');
             CREATE TRIGGER block_settings_delete BEFORE DELETE ON settings
             BEGIN SELECT RAISE(ABORT, 'delete blocked'); END;
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&intent_path).unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute_batch("DROP TRIGGER block_settings_delete;")
            .unwrap();
    }
    assert_eq!(db.key_intent_get("groq").unwrap(), None);
    assert_eq!(
        db.key_intent_get("groq").unwrap(),
        None,
        "옛 텍스트 의도가 되살아나지 않음"
    );
    drop(db);
    let _ = std::fs::remove_dir_all(intent_path.parent().unwrap());

    let path = temp_db_path("ex2b-onboarding-wor");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE onboarding (id INTEGER, done INTEGER, step INTEGER,
                 provider TEXT, updated_at TEXT, slot TEXT PRIMARY KEY)
                 WITHOUT ROWID;
             INSERT INTO onboarding VALUES(NULL,0,1,'groq','2026-01-01T00:00:00Z','a');
             INSERT INTO onboarding VALUES(NULL,0,2,'gemini','2026-02-01T00:00:00Z','b');
             PRAGMA user_version = 5;",
        )
        .unwrap();
    }
    let db = Db::open(&path).unwrap();
    assert!(db.repair_warning().is_some(), "특정 불가 고지");
    let onboarding = crate::memory::onboarding_get(&db).unwrap();
    assert_eq!(onboarding.step, 2, "keeper 행 보존");
    let patched = crate::memory::onboarding_patch(&db, None, Some(3), None).unwrap();
    assert_eq!(patched.step, 3, "저장 이어짐");
    drop(db);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn legacy_rows_count_toward_tpd_monthly_cumulative_su1() {
    // SU1: 옛 행(ts_unix 없음) 토큰이 tpd·월간·누적에서 0으로
    // 빠지지 않는다. 오늘 옛 행 700 + 이번 달 옛 행 300 +
    // 오래된 옛 행 900 + 오늘 ts 행 100.
    let db = Db::open_in_memory().unwrap();
    let now = now_unix();
    let month_start = utc_month_start_unix_at(now);
    let today = today_utc_at(now);
    let month_day = today_utc_at(month_start);
    {
        let conn = db.lock().unwrap();
        let rows: [(Option<i64>, &str, i64); 4] = [
            (Some(now), &today, 100),
            (None, &today, 700),
            (None, &month_day, 300),
            (None, "2020-01-01", 900),
        ];
        for (ts, day, tokens) in rows {
            conn.execute(
                "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix, tokens_est)
                 VALUES('groq', 'm', ?1, 'succeeded', 'chat', 'x', ?2, ?3)",
                params![day, ts, tokens],
            )
            .unwrap();
        }
    }
    let boundaries = crate::quota::day_boundaries(now, utc_day_start_unix_at(now));
    let sums = db.usage_sums("groq", now, month_start, &boundaries).unwrap();
    let usage = sums.to_quota_usage(crate::quota::ResetKind::UtcMidnight);
    assert_eq!(usage.tpd_used, 800, "오늘 ts 100 + 오늘 옛 행 700");
    assert_eq!(usage.monthly_tokens_used, 1100, "월간 옛 행 포함");
    assert_eq!(usage.monthly_requests_used, 3, "월간 요청 옛 행 포함");
    assert_eq!(usage.cumulative_tokens_used, 2000, "누적 옛 행 전량 포함");
    // 옛 행만 있는 업체도 일괄 집계에 나타난다.
    let all = db.usage_sums_all(now, month_start, &boundaries).unwrap();
    assert_eq!(all.get("groq"), Some(&sums));
}

#[test]
fn cooldown_normalized_on_read_su5() {
    // SU5: 실행 중 먼 미래 쿨다운은 조회 시점에 now+24시간으로
    // 잘리고 DB에도 되써져 다음 조회에서 상한이 밀리지 않는다.
    let db = Db::open_in_memory().unwrap();
    db.save_key_meta("groq", "https://x", "m", Some("9999"), false)
        .unwrap();
    let now = now_unix();
    db.set_cooldown("groq", Some(&iso_at_unix(now + 72 * 3600)))
        .unwrap();
    let until = db.provider_state("groq").unwrap().cooldown_until.unwrap();
    let capped = parse_iso_unix(&until).unwrap();
    assert!(
        capped <= now + COOLDOWN_FUTURE_CAP_SECS + 5
            && capped >= now + COOLDOWN_FUTURE_CAP_SECS - 5,
        "조회 시점 상한 적용: {capped}"
    );
    // 되써졌으므로 원본 72시간 값이 DB에 남지 않는다.
    let again = db.provider_state("groq").unwrap().cooldown_until.unwrap();
    assert_eq!(again, until);
    // 일괄 조회도 같은 정규화를 거친다.
    db.set_cooldown("groq", Some(&iso_at_unix(now + 72 * 3600)))
        .unwrap();
    let all = db.provider_states_all().unwrap();
    let until = all["groq"].cooldown_until.clone().unwrap();
    assert!(parse_iso_unix(&until).unwrap() <= now + COOLDOWN_FUTURE_CAP_SECS + 5);
}
