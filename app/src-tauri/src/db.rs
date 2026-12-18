//! SQLite 저장소(rusqlite bundled, WAL).
//! 테이블: settings / provider_state / usage / history / routing_log /
//!         corrections / preferences / onboarding(로컬 메모리, memory.rs).
//! 키 원문은 저장하지 않는다(last4 표시값만). 본문은 save_body 설정이 켜졌을 때만 history.body에 둔다.
//! 로컬 메모리 테이블과 routing_log에는 프롬프트 본문을 절대 저장하지 않는다
//! (routing_log는 분야·확신도·후보 업체 순서·선택 업체·지연·성공 여부만 둔다).
//! conversations/messages 같은 본문 테이블은 만들지 않는다(대화 본문 미저장 원칙).
//!
//! 스키마 버전은 `PRAGMA user_version`으로 관리한다.
//!
//! - v1: 기존 스키마(user_version 도입 전 DB는 테이블이 있으면 v1로 간주해 승격한다).
//! - v2: routing_log 신설 + usage.ts_unix 인덱스.
//! - v3: routing_log에 request_id(질문 단위 식별자)·provider(시도 업체)·model·score·status(mock|blocked|failed|success) 컬럼 추가. chosen_provider는 성공한 시도에만 남긴다(옛 실패 행은 마이그레이션에서 provider로 옮기고 chosen을 비운다).
//!
//! 앱 지원 버전보다 새 DB는 열기를 거부하고, 마이그레이션 전에는 같은 폴더에
//! `<파일명>.bak-<기존버전>` 복사 백업을 남긴다(백업 실패 시 마이그레이션 중단).
//! 시작할 때마다 quick_check 무결성 검사와 usage 보존기간 정리를 한다.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use crate::error::{internal, invalid, ApiResult};
use crate::types::{HistoryView, Settings};

/// 이 앱이 열 수 있는 가장 새 DB 스키마 버전.
pub const SUPPORTED_DB_VERSION: i64 = 3;

/// usage 보존기간(일). 월간 한도 계산에는 이번 달(최대 31일)+직전 경계만
/// 필요하므로 400일이면 충분하고, 그보다 오래된 행은 시작 시 정리한다.
pub const USAGE_RETENTION_DAYS: i64 = 400;

/// routing_log 보존기간(일). 측정 집계는 최근 400일이면 충분하고,
/// 그보다 오래된 행은 시작 시 정리한다(usage와 같은 기준, 0.6.0).
pub const ROUTING_LOG_RETENTION_DAYS: i64 = 400;

pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn today_utc() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

pub fn iso_after_secs(secs: i64) -> String {
    (Utc::now() + chrono::Duration::seconds(secs)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn now_unix() -> i64 {
    Utc::now().timestamp()
}

/// 한도 경계는 기존 UTC 기준을 유지한다(today_count의 UTC 날짜와 동일 기준).
/// 업체별 실제 초기화 시각(태평양 자정 등)과 다를 수 있어 사전검사는 보수적으로 동작한다.
pub fn utc_day_start_unix() -> i64 {
    let now = Utc::now();
    now.date_naive()
        .and_hms_opt(0, 0, 0)
        .map(|dt| dt.and_utc().timestamp())
        .unwrap_or(0)
}

/// 이번 달 1일 00:00 UTC(unix 초). 월간 한도 경계도 UTC 기준이다.
pub fn utc_month_start_unix() -> i64 {
    use chrono::Datelike;
    let now = Utc::now();
    chrono::NaiveDate::from_ymd_opt(now.year(), now.month(), 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|dt| dt.and_utc().timestamp())
        .unwrap_or(0)
}

/// 한도 사전검사·표시용 usage 조회 시작 시각.
/// 월초(1일 00:00 직후 60초 안)에는 지난달 말 이벤트가 rpm/tpm 최근 60초
/// 창에 들어가므로, 조회 시작을 min(월 시작, now-60초)까지 앞당긴다.
/// 태평양 자정 업체는 일간 경계 이벤트까지 읽도록 하루 더 앞당긴다.
pub fn usage_since_unix(
    now_unix: i64,
    month_start_unix: i64,
    day_start_unix: i64,
    reset_pacific: bool,
) -> i64 {
    let mut since = month_start_unix.min(now_unix.saturating_sub(60));
    if reset_pacific {
        since = since.min(day_start_unix.saturating_sub(86_400));
    }
    since
}

#[derive(Clone, Debug, Default)]
pub struct ProviderState {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub last4: Option<String>,
    /// 키 없이 연결로 치는 경우(ollama 키 선택)를 표시한다.
    pub connected_flag: bool,
    pub disabled_reason: Option<String>,
    pub cooldown_until: Option<String>,
}

/// 라우팅 기록 1건(본문 없음). candidates는 후보 업체 코드의 전체
/// 순서 목록이다(시도한 업체 1곳만이 아니다).
#[derive(Clone, Debug)]
pub struct RoutingRecord {
    /// 질문 1건의 식별자. 같은 질문의 시도들은 같은 값을 공유해
    /// 하루 질문 수(COUNT DISTINCT request_id)를 셀 수 있다.
    pub request_id: Option<String>,
    pub specialty: String,
    /// 분류 확신도 0.0~1.0 실제값. 분류를 거치지 않았으면 None.
    pub confidence: Option<f64>,
    pub candidates: Vec<String>,
    /// 이 시도가 향한 업체. 시도 전에 막힌 질문 단위 기록은 None.
    pub provider: Option<String>,
    /// 시도한 모델명. provider가 없으면 None.
    pub model: Option<String>,
    /// 시도 업체의 라우팅 점수.
    pub score: Option<f64>,
    /// mock|blocked|failed|success 중 하나.
    pub status: String,
    /// 성공한 업체. 성공(success=true)일 때만 채운다.
    pub chosen_provider: Option<String>,
    pub latency_ms: Option<i64>,
    pub success: bool,
    pub http_status: Option<i64>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingProviderStats {
    pub provider: String,
    pub total: i64,
    pub succeeded: i64,
    pub avg_latency_ms: Option<f64>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingStatusStats {
    pub status: String,
    pub total: i64,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingDayStats {
    /// UTC 날짜(YYYY-MM-DD). ts(UTC ISO)의 날짜 부분이다.
    pub day: String,
    /// 그날 질문 수(서로 다른 request_id 수).
    pub questions: i64,
    pub attempts: i64,
    pub succeeded: i64,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingSpecialtyStats {
    pub specialty: String,
    pub total: i64,
    pub succeeded: i64,
    pub avg_confidence: Option<f64>,
}

/// routing_log 집계. since_unix 이후 기록만 센다(0이면 전체).
#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingStats {
    /// 시도 기록 수(행 수).
    pub total: i64,
    /// 질문 수(서로 다른 request_id 수, 조회 구간 안).
    pub questions: i64,
    /// 오늘(UTC) 질문 수. 조회 구간과 무관하게 오늘 하루 기준이다.
    pub questions_today: i64,
    pub succeeded: i64,
    pub failed: i64,
    /// succeeded/total. total이 0이면 0.0.
    pub success_rate: f64,
    pub avg_latency_ms: Option<f64>,
    pub avg_confidence: Option<f64>,
    pub by_provider: Vec<RoutingProviderStats>,
    pub by_specialty: Vec<RoutingSpecialtyStats>,
    pub by_status: Vec<RoutingStatusStats>,
    /// 날짜별 질문·시도 수(최근 날짜부터).
    pub by_day: Vec<RoutingDayStats>,
}

pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> ApiResult<Self> {
        let conn = Connection::open(path).map_err(|e| internal(format!("DB 열기 실패: {e}")))?;
        Self::init(conn, Some(path))
    }

    pub fn open_in_memory() -> ApiResult<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| internal(format!("메모리 DB 열기 실패: {e}")))?;
        Self::init(conn, None)
    }

    /// 시작 절차: 무결성 검사 → 버전 확인(새 버전이면 거부) → 백업 → 순차
    /// 마이그레이션 → usage 보존기간 정리. 어느 단계든 실패하면 열지 않는다
    /// (보존기간 정리만 예외: 집안일 실패로 앱 시작을 막지 않는다).
    fn init(mut conn: Connection, path: Option<&Path>) -> ApiResult<Self> {
        // 연결 로컬 설정만 먼저 건다. journal_mode=WAL은 파일 헤더를 바꾸므로
        // 새 버전 DB 거부 판정 뒤에 적용해, 거부 시 파일을 건드리지 않는다.
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;
             PRAGMA synchronous=NORMAL;",
        )
        .map_err(|e| internal(format!("DB 초기화 실패: {e}")))?;
        Self::quick_check(&conn)?;
        let version = Self::effective_version(&conn)?;
        if version > SUPPORTED_DB_VERSION {
            return Err(internal(format!(
                "DB 버전 {version}은(는) 이 앱(지원 버전 {SUPPORTED_DB_VERSION})보다 새 버전이라 열 수 없습니다. \
                 최신 앱으로 업데이트해 주세요. 데이터는 변경하지 않았습니다."
            )));
        }
        if version < SUPPORTED_DB_VERSION {
            // 기존 데이터가 있는 DB(version>=1)만 백업한다. 빈 새 DB는 백업할 게 없다.
            // 백업의 wal_checkpoint는 journal_mode=WAL을 건 같은 연결에서는
            // "database table is locked"로 실패하므로 WAL 적용 전에 한다
            // (이미 WAL인 DB는 여는 것만으로 WAL 상태라 체크포인트가 동작한다).
            if let (Some(path), true) = (path, version >= 1) {
                Self::backup_before_migration(&conn, path, version)?;
            }
        }
        conn.execute_batch("PRAGMA journal_mode=WAL;")
            .map_err(|e| internal(format!("DB 초기화 실패: {e}")))?;
        if version < SUPPORTED_DB_VERSION {
            for target in (version + 1)..=SUPPORTED_DB_VERSION {
                Self::migrate_step(&mut conn, target)?;
            }
        }
        // 보존정책 호출 지점: 시작할 때마다 usage·routing_log의
        // 보존기간(각 400일) 초과 행을 지운다. 실패해도 시작은 막지
        // 않는다(명시 호출 prune_old_usage/prune_old_routing_log는
        // 오류를 돌려준다).
        let _ = Self::prune_usage_conn(&conn, USAGE_RETENTION_DAYS);
        let _ = Self::prune_routing_conn(&conn, ROUTING_LOG_RETENTION_DAYS);
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// PRAGMA quick_check. "ok"가 아닌 행이 하나라도 있으면 열기를 거부한다.
    fn quick_check(conn: &Connection) -> ApiResult<()> {
        let mut stmt = conn
            .prepare("PRAGMA quick_check")
            .map_err(|e| internal(format!("DB 무결성 검사 실패: {e}")))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| internal(format!("DB 무결성 검사 실패: {e}")))?;
        let mut problems = Vec::new();
        for row in rows {
            let line = row.map_err(|e| internal(format!("DB 무결성 검사 실패: {e}")))?;
            if line != "ok" {
                problems.push(line);
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(internal(format!(
                "DB 무결성 검사(quick_check)에 실패해 열 수 없습니다: {}",
                problems.join("; ")
            )))
        }
    }

    /// user_version을 읽되, 도입 전 DB(user_version=0인데 테이블 존재)는
    /// v1로 간주한다. 테이블이 하나도 없는 빈 DB는 v0(신규)이다.
    fn effective_version(conn: &Connection) -> ApiResult<i64> {
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| internal(format!("DB 버전 확인 실패: {e}")))?;
        if version < 0 {
            return Err(internal(format!(
                "DB 버전 값이 잘못돼({version}) 열 수 없습니다."
            )));
        }
        if version > 0 {
            return Ok(version);
        }
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type='table' AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )
            .map_err(|e| internal(format!("DB 버전 확인 실패: {e}")))?;
        Ok(if tables > 0 { 1 } else { 0 })
    }

    /// 마이그레이션 전 파일 복사 백업: 같은 폴더 `<파일명>.bak-<기존버전>`.
    /// WAL 내용을 본 파일에 합친(checkpoint) 뒤 복사하며, 다른 프로세스가
    /// 쓰고 있어 합치지 못하거나 복사에 실패하면 오류로 중단한다.
    fn backup_before_migration(conn: &Connection, path: &Path, version: i64) -> ApiResult<()> {
        let busy: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .map_err(|e| internal(format!("DB 백업 전 WAL 정리 실패: {e}")))?;
        if busy != 0 {
            return Err(internal(
                "다른 프로세스가 DB를 사용 중이라 마이그레이션 백업을 만들 수 없습니다. \
                 앱을 모두 종료한 뒤 다시 실행해 주세요.",
            ));
        }
        let mut backup_name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        backup_name.push(format!(".bak-{version}"));
        let backup_path = path.with_file_name(backup_name);
        let copied = std::fs::copy(path, &backup_path).map_err(|e| {
            internal(format!(
                "DB 마이그레이션 백업({})에 실패해 중단합니다: {e}",
                backup_path.display()
            ))
        })?;
        let source_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if copied != source_len {
            return Err(internal(format!(
                "DB 마이그레이션 백업({})이 불완전해({copied}/{source_len}바이트) 중단합니다.",
                backup_path.display()
            )));
        }
        Ok(())
    }

    /// 한 단계 마이그레이션을 트랜잭션 하나로 적용하고 user_version을 올린다.
    /// 단계는 모두 멱등(IF NOT EXISTS 등)이라 중간에 죽어도 다시 열면 이어진다.
    fn migrate_step(conn: &mut Connection, target: i64) -> ApiResult<()> {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        match target {
            1 => Self::migrate_to_v1(&tx)?,
            2 => Self::migrate_to_v2(&tx)?,
            3 => Self::migrate_to_v3(&tx)?,
            _ => {
                return Err(internal(format!(
                    "알 수 없는 DB 마이그레이션 단계입니다: v{target}"
                )))
            }
        }
        tx.execute_batch(&format!("PRAGMA user_version = {target};"))
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        tx.commit()
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        Ok(())
    }

    fn migrate_to_v1(conn: &Connection) -> ApiResult<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS provider_state (
                 provider TEXT PRIMARY KEY,
                 base_url TEXT,
                 model TEXT,
                 last4 TEXT,
                 connected_flag INTEGER NOT NULL DEFAULT 0,
                 disabled_reason TEXT,
                 cooldown_until TEXT,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS usage (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 provider TEXT NOT NULL,
                 model TEXT NOT NULL,
                 day TEXT NOT NULL,
                 status TEXT NOT NULL,
                 http_status INTEGER,
                 latency_ms INTEGER,
                 purpose TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 ts_unix INTEGER,
                 tokens_est INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_usage_provider_day ON usage(provider, day);
             CREATE TABLE IF NOT EXISTS history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts TEXT NOT NULL,
                 specialty TEXT NOT NULL,
                 provider TEXT NOT NULL,
                 model TEXT NOT NULL,
                 status TEXT NOT NULL,
                 preview TEXT NOT NULL,
                 body TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_history_ts ON history(ts DESC);
             CREATE TABLE IF NOT EXISTS stream_leases (
                 lease_id TEXT PRIMARY KEY,
                 expires_at_unix INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS corrections (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 from_code TEXT NOT NULL,
                 to_code TEXT NOT NULL,
                 count INTEGER NOT NULL DEFAULT 1,
                 updated_at TEXT NOT NULL,
                 UNIQUE(from_code, to_code)
             );
             CREATE TABLE IF NOT EXISTS preferences (
                 code TEXT PRIMARY KEY,
                 weight REAL NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS onboarding (
                 id INTEGER PRIMARY KEY CHECK(id = 1),
                 done INTEGER NOT NULL DEFAULT 0,
                 step INTEGER NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL
             );",
        )
        .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        Self::ensure_usage_columns(conn)
    }

    /// v1→v2: routing_log 신설(본문 컬럼 없음) + usage 보존 정리용 인덱스.
    /// user_version 도입 전 DB는 v1로 간주돼 이 단계만 거치므로, 옛 usage
    /// 컬럼 보완(ensure_usage_columns)도 여기서 함께 한다.
    fn migrate_to_v2(conn: &Connection) -> ApiResult<()> {
        // v1로 간주된 옛 DB에 일부 기본 테이블이 없을 수 있어 먼저 보완한다(멱등).
        Self::migrate_to_v1(conn)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS routing_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts TEXT NOT NULL,
                 ts_unix INTEGER NOT NULL,
                 specialty TEXT NOT NULL,
                 confidence REAL,
                 candidates_json TEXT NOT NULL,
                 chosen_provider TEXT,
                 latency_ms INTEGER,
                 success INTEGER NOT NULL,
                 http_status INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_routing_log_ts ON routing_log(ts_unix);
             CREATE INDEX IF NOT EXISTS idx_routing_log_specialty_ts
                 ON routing_log(specialty, ts_unix);
             CREATE INDEX IF NOT EXISTS idx_routing_log_provider_ts
                 ON routing_log(chosen_provider, ts_unix);
             CREATE INDEX IF NOT EXISTS idx_usage_ts_unix ON usage(ts_unix);",
        )
        .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        Ok(())
    }

    /// v2→v3: routing_log 측정 컬럼(request_id·provider·model·score·
    /// status) 추가. 옛 행은 status를 success에서 유도하고, 실패 행의
    /// chosen_provider(옛 기록은 시도 업체를 넣었다)를 provider로 옮긴 뒤
    /// chosen을 비워 "chosen은 성공 시만" 규칙을 소급 적용한다.
    fn migrate_to_v3(conn: &Connection) -> ApiResult<()> {
        Self::migrate_to_v2(conn)?;
        let columns = Self::table_columns(conn, "routing_log")?;
        for (column, decl) in [
            ("request_id", "TEXT"),
            ("provider", "TEXT"),
            ("model", "TEXT"),
            ("score", "REAL"),
            ("status", "TEXT"),
        ] {
            if !columns.iter().any(|c| c == column) {
                conn.execute_batch(&format!(
                    "ALTER TABLE routing_log ADD COLUMN {column} {decl};"
                ))
                .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
            }
        }
        conn.execute_batch(
            "UPDATE routing_log SET provider = chosen_provider
                 WHERE provider IS NULL AND chosen_provider IS NOT NULL;
             UPDATE routing_log SET chosen_provider = NULL WHERE success = 0;
             UPDATE routing_log SET status = CASE WHEN success = 1
                 THEN 'success' ELSE 'failed' END WHERE status IS NULL;
             CREATE INDEX IF NOT EXISTS idx_routing_log_request
                 ON routing_log(request_id);
             CREATE INDEX IF NOT EXISTS idx_routing_log_status_ts
                 ON routing_log(status, ts_unix);
             CREATE INDEX IF NOT EXISTS idx_routing_log_attempt_provider_ts
                 ON routing_log(provider, ts_unix);",
        )
        .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        Ok(())
    }

    fn table_columns(conn: &Connection, table: &str) -> ApiResult<Vec<String>> {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        Ok(columns)
    }

    /// 기존 DB의 usage에 ts_unix/tokens_est가 없으면 추가한다.
    /// 옛 행은 두 값이 NULL로 남고, 한도 집계(usage_events)에서는 제외된다.
    /// (rpd는 day 컬럼 기준 today_count가 옛 행까지 세므로 사전검사에서 함께 본다.)
    fn ensure_usage_columns(conn: &Connection) -> ApiResult<()> {
        let mut stmt = conn
            .prepare("PRAGMA table_info(usage)")
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?
            .collect::<Result<_, _>>()
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        drop(stmt);
        for column in ["ts_unix", "tokens_est"] {
            if !columns.iter().any(|c| c == column) {
                conn.execute_batch(&format!("ALTER TABLE usage ADD COLUMN {column} INTEGER;"))
                    .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
            }
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_usage_provider_ts ON usage(provider, ts_unix);",
        )
        .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}")))?;
        Ok(())
    }

    /// 현재 DB 스키마 버전(user_version). 진단·검증용.
    pub fn schema_version(&self) -> ApiResult<i64> {
        let conn = self.lock()?;
        conn.query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| internal(e.to_string()))
    }

    fn lock(&self) -> ApiResult<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| internal("DB 잠금이 깨졌습니다. 앱을 다시 시작해 주세요."))
    }

    /// memory.rs(로컬 메모리) 전용 연결 접근. 스키마는 위 init이 만들고,
    /// corrections/preferences/onboarding 질의는 memory.rs가 맡는다.
    pub(crate) fn lock_conn(&self) -> ApiResult<MutexGuard<'_, Connection>> {
        self.lock()
    }

    // ---- settings ----

    pub fn settings(&self) -> ApiResult<Settings> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare("SELECT key, value FROM settings")
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut s = Settings::default();
        for row in rows {
            let (key, value) = row.map_err(|e| internal(e.to_string()))?;
            match key.as_str() {
                "theme" => s.theme = value,
                "save_body" => s.save_body = value == "1",
                "mock_mode" => s.mock_mode = value == "1",
                "privacy_first" => s.privacy_first = value == "1",
                "developer_mode" => s.developer_mode = value == "1",
                _ => {}
            }
        }
        Ok(s)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO settings(key, value, updated_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value=?2, updated_at=?3",
            params![key, value, now_iso()],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    // ---- provider_state ----

    pub fn provider_state(&self, provider: &str) -> ApiResult<ProviderState> {
        let conn = self.lock()?;
        let row = conn
            .query_row(
                "SELECT base_url, model, last4, connected_flag, disabled_reason, cooldown_until
                 FROM provider_state WHERE provider=?1",
                params![provider],
                |row| {
                    Ok(ProviderState {
                        base_url: row.get(0)?,
                        model: row.get(1)?,
                        last4: row.get(2)?,
                        connected_flag: row.get::<_, i64>(3)? != 0,
                        disabled_reason: row.get(4)?,
                        cooldown_until: row.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(|e| internal(e.to_string()))?;
        Ok(row.unwrap_or_default())
    }

    fn upsert_state(
        &self,
        provider: &str,
        sql_set: &str,
        values: &[&dyn rusqlite::ToSql],
    ) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO provider_state(provider, updated_at) VALUES(?1, ?2)
             ON CONFLICT(provider) DO NOTHING",
            params![provider, now_iso()],
        )
        .map_err(|e| internal(e.to_string()))?;
        let sql = format!("UPDATE provider_state SET {sql_set}, updated_at=? WHERE provider=?");
        let mut binds: Vec<&dyn rusqlite::ToSql> = values.to_vec();
        let now = now_iso();
        binds.push(&now);
        binds.push(&provider);
        conn.execute(&sql, binds.as_slice())
            .map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    /// 키 저장 메타(주소·모델·last4). 키를 새로 넣으면 비활성·쿨다운을 풀어 수동 복구 경로로 쓴다.
    pub fn save_key_meta(
        &self,
        provider: &str,
        base_url: &str,
        model: &str,
        last4: Option<&str>,
        connected_flag: bool,
    ) -> ApiResult<()> {
        self.upsert_state(
            provider,
            "base_url=?, model=?, last4=?, connected_flag=?, disabled_reason=NULL, cooldown_until=NULL",
            &[
                &base_url,
                &model,
                &last4,
                &(connected_flag as i64),
            ],
        )
    }

    pub fn clear_key_meta(&self, provider: &str) -> ApiResult<()> {
        self.upsert_state(
            provider,
            "last4=NULL, connected_flag=0, disabled_reason=NULL, cooldown_until=NULL",
            &[],
        )
    }

    pub fn set_disabled(&self, provider: &str, reason: Option<&str>) -> ApiResult<()> {
        self.upsert_state(provider, "disabled_reason=?", &[&reason])
    }

    pub fn set_cooldown(&self, provider: &str, until: Option<&str>) -> ApiResult<()> {
        self.upsert_state(provider, "cooldown_until=?", &[&until])
    }

    pub fn clear_health(&self, provider: &str) -> ApiResult<()> {
        self.upsert_state(provider, "disabled_reason=NULL, cooldown_until=NULL", &[])
    }
}

mod history;
mod routing;
mod usage;

#[cfg(test)]
mod tests;
