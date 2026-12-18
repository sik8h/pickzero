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
    let dir = std::env::temp_dir().join(format!("freeaihub-migration-test-{}", std::process::id()));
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
    // 옛 행은 이벤트 집계에서 제외되지만 새 기록은 정상 동작한다.
    assert!(db.usage_events("groq", 0).unwrap().is_empty());
    let id = db.usage_start("groq", "m", "chat", false, 10).unwrap();
    db.usage_finish(id, "succeeded", Some(200), 1, Some(20))
        .unwrap();
    assert_eq!(db.usage_events("groq", 0).unwrap().len(), 1);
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
    assert_eq!(db.history_delete(Some(id)).unwrap(), 1);
    db.history_insert("general", "groq", "m", "success", "p", Some("본문"))
        .unwrap();
    assert_eq!(db.history_delete(None).unwrap(), 1);
    assert!(db.history_list(10).unwrap().is_empty());
}

#[test]
fn usage_since_covers_previous_month_rpm_window() {
    // 월초 30초 시점: 지난달 말 20초 전 이벤트도 조회 범위에 들어와
    // rpm/tpm 최근 60초 창에 잡혀야 한다(월간 집계에는 안 들어감).
    let month_start = 1_800_000_000;
    let now = month_start + 30;
    let since = usage_since_unix(now, month_start, month_start, false);
    assert_eq!(since, now - 60);
    let prev_month_event = crate::quota::UsageEvent {
        ts_unix: month_start - 20,
        tokens: 500,
    };
    assert!(prev_month_event.ts_unix >= since, "조회 범위 포함");
    let usage = crate::quota::summarize(&[prev_month_event], now, month_start, month_start);
    assert_eq!(usage.rpm_used, 1);
    assert_eq!(usage.tpm_used, 500);
    assert_eq!(usage.monthly_requests_used, 0);
    // 월초 60초가 지나면 조회 시작은 월 시작으로 돌아온다.
    assert_eq!(
        usage_since_unix(month_start + 3600, month_start, month_start, false),
        month_start
    );
    // 태평양 업체는 하루 앞까지 확장한다.
    assert_eq!(
        usage_since_unix(month_start + 3600, month_start, month_start, true),
        month_start - 86_400
    );
}

fn temp_db_path(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "freeaihub-{tag}-test-{}-{}",
        std::process::id(),
        now_unix()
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
                    db.usage_reserve_atomic(
                        "groq",
                        "m",
                        "chat",
                        false,
                        10,
                        now_unix() - 60,
                        |events, _today| {
                            // 트랜잭션을 쥔 채 잠깐 머물러 겹침을 강제한다.
                            std::thread::sleep(std::time::Duration::from_millis(50));
                            if events.is_empty() {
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
    // 백업 경로를 디렉터리로 막으면 복사 실패 → 마이그레이션 중단, 버전 유지.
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
    assert_eq!(stats.by_day[0].attempts, 3);
    assert!((stats.success_rate - 1.0 / 3.0).abs() < 1e-9);
    assert_eq!(stats.avg_latency_ms, Some(400.0 / 3.0));
    assert!((stats.avg_confidence.unwrap() - 0.9).abs() < 1e-9);
    assert_eq!(stats.by_provider.len(), 2, "시도 업체 기준 집계");
    assert_eq!(stats.by_specialty.len(), 2);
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
            status: "cancelled".to_string(),
            ..base.clone()
        })
        .is_err());
    assert_eq!(
        db.routing_stats(0).unwrap().total,
        3,
        "거부된 기록은 안 남는다"
    );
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
    assert_eq!(db.schema_version().unwrap(), 3);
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
