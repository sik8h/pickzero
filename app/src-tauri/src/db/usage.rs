//! usage 예약·종료·집계, 스트림 리스, 보존기간 정리.

use super::*;

impl Db {
    // ---- usage ----

    fn insert_usage(
        conn: &Connection,
        provider: &str,
        model: &str,
        purpose: &str,
        mock: bool,
        tokens_est: i64,
    ) -> ApiResult<i64> {
        conn.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix, tokens_est)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                provider,
                model,
                today_utc(),
                if mock { "mock" } else { "started" },
                purpose,
                now_iso(),
                now_unix(),
                tokens_est
            ],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(conn.last_insert_rowid())
    }

    fn query_usage_events(
        conn: &Connection,
        provider: &str,
        since_unix: i64,
    ) -> ApiResult<Vec<crate::quota::UsageEvent>> {
        let mut stmt = conn
            .prepare(
                "SELECT ts_unix, COALESCE(tokens_est, 0) FROM usage
                 WHERE provider=?1 AND status != 'mock' AND ts_unix IS NOT NULL AND ts_unix >= ?2
                 ORDER BY ts_unix",
            )
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map(params![provider, since_unix], |row| {
                Ok(crate::quota::UsageEvent {
                    ts_unix: row.get(0)?,
                    tokens: row.get::<_, i64>(1)?.max(0) as u64,
                })
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| internal(e.to_string()))?);
        }
        Ok(out)
    }

    fn query_today_count(conn: &Connection, provider: &str) -> ApiResult<i64> {
        conn.query_row(
            "SELECT COUNT(*) FROM usage WHERE provider=?1 AND day=?2 AND status != 'mock'",
            params![provider, today_utc()],
            |row| row.get(0),
        )
        .map_err(|e| internal(e.to_string()))
    }

    /// 호출 전에 먼저 기록한다. 앱이 죽어도 한도 소모 흔적이 남는다.
    /// tokens_est는 입력 토큰 추정값이다(호출 후 usage_finish에서 실제에 가깝게 갱신).
    pub fn usage_start(
        &self,
        provider: &str,
        model: &str,
        purpose: &str,
        mock: bool,
        tokens_est: i64,
    ) -> ApiResult<i64> {
        let conn = self.lock()?;
        Self::insert_usage(&conn, provider, model, purpose, mock, tokens_est)
    }

    /// 한도 사전검사 조회와 예약(usage 행 삽입)을 BEGIN IMMEDIATE 트랜잭션
    /// 하나로 원자화한다. 앱을 2개 실행해도 같은 DB 파일을 쓰는 다른
    /// 프로세스의 예약이 끼어들 수 없어, 두 프로세스가 같은 한도를
    /// 중복으로 통과하지 못한다(대기 상한은 busy_timeout 5초).
    /// check는 트랜잭션 안에서 읽은 (사용 이벤트, 오늘 횟수)를 받아
    /// Ok(80% 경고 여부) 또는 Err(차단 사유)를 돌려준다. 차단이면
    /// 롤백해 예약 행을 남기지 않는다. 바깥 Err는 DB 오류(fail-closed).
    #[allow(clippy::too_many_arguments)]
    pub fn usage_reserve_atomic<F>(
        &self,
        provider: &str,
        model: &str,
        purpose: &str,
        mock: bool,
        tokens_est: i64,
        since_unix: i64,
        check: F,
    ) -> ApiResult<Result<(i64, bool), String>>
    where
        F: FnOnce(&[crate::quota::UsageEvent], i64) -> Result<bool, String>,
    {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(e.to_string()))?;
        let events = Self::query_usage_events(&tx, provider, since_unix)?;
        let today_count = Self::query_today_count(&tx, provider)?;
        let warn80 = match check(&events, today_count) {
            Ok(warn80) => warn80,
            // tx를 버리면 롤백된다(예약 행 없음).
            Err(blocked) => return Ok(Err(blocked)),
        };
        let id = Self::insert_usage(&tx, provider, model, purpose, mock, tokens_est)?;
        tx.commit().map_err(|e| internal(e.to_string()))?;
        Ok(Ok((id, warn80)))
    }

    // ---- 동시 스트림 리스(다중 프로세스 상한) ----

    /// 스트림 슬롯 리스를 DB에 잡는다. BEGIN IMMEDIATE 안에서 만료 리스를
    /// 지우고 현재 개수를 세므로, 앱 2개를 실행해도 합산 상한(max)을
    /// 넘지 않는다. ttl이 지나면 리스는 자동 만료로 회수된다(앱 강제종료
    /// 시에도 상한이 영구히 잠기지 않는다). Ok(false)는 상한 도달.
    pub fn stream_lease_acquire(
        &self,
        lease_id: &str,
        max: usize,
        ttl_secs: i64,
    ) -> ApiResult<bool> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(e.to_string()))?;
        let now = now_unix();
        tx.execute(
            "DELETE FROM stream_leases WHERE expires_at_unix <= ?1 OR lease_id = ?2",
            params![now, lease_id],
        )
        .map_err(|e| internal(e.to_string()))?;
        let active: i64 = tx
            .query_row("SELECT COUNT(*) FROM stream_leases", [], |row| row.get(0))
            .map_err(|e| internal(e.to_string()))?;
        if active >= max as i64 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO stream_leases(lease_id, expires_at_unix) VALUES(?1, ?2)",
            params![lease_id, now.saturating_add(ttl_secs)],
        )
        .map_err(|e| internal(e.to_string()))?;
        tx.commit().map_err(|e| internal(e.to_string()))?;
        Ok(true)
    }

    /// 스트림 종료 시 리스를 반납한다. 이미 만료·삭제됐어도 오류가 아니다.
    pub fn stream_lease_release(&self, lease_id: &str) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM stream_leases WHERE lease_id = ?1",
            params![lease_id],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    /// tokens_est가 Some이면 토큰 추정을 함께 갱신한다(입력+출력 추정).
    /// None이면 시작 시점의 입력 추정을 그대로 둔다(실패·취소 시 입력 소모분).
    pub fn usage_finish(
        &self,
        id: i64,
        status: &str,
        http_status: Option<i64>,
        latency_ms: i64,
        tokens_est: Option<i64>,
    ) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE usage SET status=?1, http_status=?2, latency_ms=?3,
             tokens_est=COALESCE(?4, tokens_est) WHERE id=?5",
            params![status, http_status, latency_ms, tokens_est, id],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    /// 한도 사전검사·표시용 사용 이벤트(모의 제외, ts_unix 있는 행만).
    /// since_unix 이후만 돌려준다(호출자는 월간 경계를 넘긴다).
    pub fn usage_events(
        &self,
        provider: &str,
        since_unix: i64,
    ) -> ApiResult<Vec<crate::quota::UsageEvent>> {
        let conn = self.lock()?;
        Self::query_usage_events(&conn, provider, since_unix)
    }

    /// 오늘 실제 호출 횟수(모의 호출 제외). rpd 사전검사와 화면 카운터의 기준.
    pub fn today_count(&self, provider: &str) -> ApiResult<i64> {
        let conn = self.lock()?;
        Self::query_today_count(&conn, provider)
    }

    /// usage 보존정책: retention_days를 초과한 행을 지우고 삭제 건수를 돌려준다.
    /// 시작 시 init이 USAGE_RETENTION_DAYS(400일)로 자동 호출한다.
    /// 월간 한도 계산 기간(이번 달+경계)을 지우지 않도록 62일 미만은 거부한다.
    /// ts_unix가 없는 옛 행은 day(UTC 날짜) 기준으로 판정한다.
    pub fn prune_old_usage(&self, retention_days: i64) -> ApiResult<i64> {
        if retention_days < 62 {
            return Err(invalid(format!(
                "usage 보존기간은 월간 한도 계산을 위해 62일 이상이어야 합니다: {retention_days}일"
            )));
        }
        let conn = self.lock()?;
        Self::prune_usage_conn(&conn, retention_days)
    }

    pub(super) fn prune_usage_conn(conn: &Connection, retention_days: i64) -> ApiResult<i64> {
        use chrono::TimeZone;
        let cutoff_unix = now_unix().saturating_sub(retention_days.saturating_mul(86_400));
        let cutoff_day = Utc
            .timestamp_opt(cutoff_unix, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        let deleted = conn
            .execute(
                "DELETE FROM usage
                 WHERE (ts_unix IS NOT NULL AND ts_unix < ?1)
                    OR (ts_unix IS NULL AND day < ?2)",
                params![cutoff_unix, cutoff_day],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(deleted as i64)
    }

    /// routing_log 보존정책: retention_days를 초과한 행을 지우고
    /// 삭제 건수를 돌려준다. 시작 시 init이
    /// ROUTING_LOG_RETENTION_DAYS(400일)로 자동 호출한다.
    pub fn prune_old_routing_log(&self, retention_days: i64) -> ApiResult<i64> {
        if retention_days < 1 {
            return Err(invalid(format!(
                "routing_log 보존기간은 1일 이상이어야 합니다: {retention_days}일"
            )));
        }
        let conn = self.lock()?;
        Self::prune_routing_conn(&conn, retention_days)
    }

    pub(super) fn prune_routing_conn(conn: &Connection, retention_days: i64) -> ApiResult<i64> {
        let cutoff_unix = now_unix().saturating_sub(retention_days.saturating_mul(86_400));
        let deleted = conn
            .execute(
                "DELETE FROM routing_log WHERE ts_unix < ?1",
                params![cutoff_unix],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(deleted as i64)
    }
}
