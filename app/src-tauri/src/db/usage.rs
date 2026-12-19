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
        now: i64,
    ) -> ApiResult<i64> {
        // 날짜·시각·ts_unix는 호출자가 고정한 같은 순간에서 파생한다.
        // 예약 경로는 한도 검사 경계와 같은 순간을 넘긴다(EI2 결함3):
        // 검사 뒤 자정을 넘겨 행만 새 날짜에 찍히면 새 일간 한도를
        // 검사받지 않은 행이 새 날짜에 들어가 +1건 초과가 가능하다.
        conn.execute(
            "INSERT INTO usage(provider, model, day, status, purpose, created_at, ts_unix, tokens_est)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                provider,
                model,
                today_utc_at(now),
                if mock { "mock" } else { "started" },
                purpose,
                iso_at_unix(now),
                now,
                tokens_est
            ],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(Self::inserted_id(conn, "usage"))
    }

    /// 창별 집계 SQL(BA2): usage 행 전량을 Vec로 적재하지 않고
    /// COUNT/SUM(CASE WHEN ...) 한 번으로 창별 합만 돌려받는다.
    /// 누적 토큰도 같은 쿼리의 SUM이라 보관 전체(400일)를 읽어도
    /// 메모리 적재는 업체당 1행뿐이다. 토큰은 행마다 0 이상으로
    /// 자르고(음수 추정 방어, 기존 이벤트 집계와 동일), 합산
    /// 오버플로를 막기 위해 행당 10억 토큰에서 자른다(한도 판정은
    /// 그보다 훨씬 작은 값에서 이미 차단되므로 판정은 같다).
    /// `provider`가 None이면 전 업체를 GROUP BY로 한 번에 집계한다.
    fn query_usage_sums(
        conn: &Connection,
        provider: Option<&str>,
        now_unix: i64,
        month_start_unix: i64,
        day_boundaries: &[i64],
    ) -> ApiResult<Vec<(String, crate::quota::UsageSums)>> {
        // 경계값은 전부 바인딩으로만 넣는다(문자열 삽입 없음).
        fn bind(binds: &mut Vec<rusqlite::types::Value>, value: i64) -> usize {
            binds.push(rusqlite::types::Value::Integer(value));
            binds.len()
        }
        fn bind_text(binds: &mut Vec<rusqlite::types::Value>, value: String) -> usize {
            binds.push(rusqlite::types::Value::Text(value));
            binds.len()
        }
        let mut binds: Vec<rusqlite::types::Value> = Vec::new();
        let tokens = "MIN(MAX(COALESCE(tokens_est, 0), 0), 1000000000)";
        let mut columns: Vec<String> = Vec::new();
        if provider.is_none() {
            columns.push("provider".to_string());
        }
        let minute_start = bind(&mut binds, now_unix.saturating_sub(60));
        // 먼 미래 행 상한(CZ2 결함3): 허용 오차를 넘는 미래 행은
        // 분·일·월 창에서 제외한다(quota::summarize와 동일 기준).
        // 누적 토큰 합에는 보수적으로 그대로 포함한다.
        let future_cap = bind(
            &mut binds,
            now_unix.saturating_add(crate::quota::MAX_FUTURE_SKEW_SECS),
        );
        let in_windows = format!("ts_unix <= ?{future_cap} AND ");
        columns.push(format!(
            "COALESCE(SUM(CASE WHEN {in_windows}ts_unix > ?{minute_start} THEN 1 ELSE 0 END), 0)"
        ));
        columns.push(format!(
            "COALESCE(SUM(CASE WHEN {in_windows}ts_unix > ?{minute_start} THEN {tokens} ELSE 0 END), 0)"
        ));
        for &boundary in day_boundaries {
            let at = bind(&mut binds, boundary);
            columns.push(format!(
                "COALESCE(SUM(CASE WHEN {in_windows}ts_unix >= ?{at} THEN 1 ELSE 0 END), 0)"
            ));
            columns.push(format!(
                "COALESCE(SUM(CASE WHEN {in_windows}ts_unix >= ?{at} THEN {tokens} ELSE 0 END), 0)"
            ));
        }
        // 월간: 달력월과 최근 31일 롤링 중 큰 쪽(월 경계 버스트 방지).
        let month_at = bind(&mut binds, month_start_unix);
        let rolling_at = bind(&mut binds, now_unix.saturating_sub(31 * 86_400));
        for at in [month_at, rolling_at] {
            columns.push(format!(
                "COALESCE(SUM(CASE WHEN {in_windows}ts_unix >= ?{at} THEN 1 ELSE 0 END), 0)"
            ));
            columns.push(format!(
                "COALESCE(SUM(CASE WHEN {in_windows}ts_unix >= ?{at} THEN {tokens} ELSE 0 END), 0)"
            ));
        }
        columns.push(format!("COALESCE(SUM({tokens}), 0)"));
        // 옛 행(ts_unix 없음) 보정(SU1): 종전에는 WHERE에서 통째로
        // 빠져 rpd 횟수만 max로 겹치고 tpd·월간·누적에는 0으로
        // 들어갔다(과소계수). day 문자열 기준으로 오늘 토큰(tpd),
        // 달력월·31일 롤링 요청/토큰을 따로 세어 창 집계에 더한다.
        // 누적은 위 SUM이 옛 행까지 포함한다(WHERE 완화). 미래 날짜
        // 옛 행은 오늘·월간에서 제외하고 누적에만 보수 포함한다.
        let legacy_today = bind_text(&mut binds, today_utc_at(now_unix));
        columns.push(format!(
            "COALESCE(SUM(CASE WHEN ts_unix IS NULL AND day = ?{legacy_today} THEN {tokens} ELSE 0 END), 0)"
        ));
        let legacy_month = bind_text(&mut binds, today_utc_at(month_start_unix));
        let legacy_rolling = bind_text(
            &mut binds,
            today_utc_at(now_unix.saturating_sub(31 * 86_400)),
        );
        for at in [legacy_month, legacy_rolling] {
            columns.push(format!(
                "COALESCE(SUM(CASE WHEN ts_unix IS NULL AND day >= ?{at} AND day <= ?{legacy_today} THEN 1 ELSE 0 END), 0)"
            ));
            columns.push(format!(
                "COALESCE(SUM(CASE WHEN ts_unix IS NULL AND day >= ?{at} AND day <= ?{legacy_today} THEN {tokens} ELSE 0 END), 0)"
            ));
        }
        let provider_filter = match provider {
            Some(provider) => {
                let at = bind_text(&mut binds, provider.to_string());
                format!(" AND provider = ?{at}")
            }
            None => String::new(),
        };
        let group_by = if provider.is_none() {
            " GROUP BY provider"
        } else {
            ""
        };
        let sql = format!(
            "SELECT {} FROM usage
             WHERE status != 'mock'{provider_filter}{group_by}",
            columns.join(", ")
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| internal(e.to_string()))?;
        let values = binds;
        let day_count = day_boundaries.len();
        let rows = stmt
            .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                let mut at = 0usize;
                let name = if provider.is_none() {
                    let name: String = row.get(at)?;
                    at += 1;
                    name
                } else {
                    provider.unwrap_or_default().to_string()
                };
                let mut next = |row: &rusqlite::Row<'_>| -> rusqlite::Result<u64> {
                    let value: i64 = row.get(at)?;
                    at += 1;
                    Ok(value.max(0) as u64)
                };
                let rpm_used = next(row)?;
                let tpm_used = next(row)?;
                let mut day_windows = Vec::with_capacity(day_count);
                for _ in 0..day_count {
                    day_windows.push((next(row)?, next(row)?));
                }
                // 열 순서: 달력월(요청, 토큰), 31일 롤링(요청, 토큰).
                // 요청과 토큰의 큰 쪽 경계가 서로 다를 수 있어 각각 max다.
                let (month_requests, month_tokens) = (next(row)?, next(row)?);
                let (rolling_requests, rolling_tokens) = (next(row)?, next(row)?);
                let cumulative_tokens_used = next(row)?;
                // 옛 행 보정 열: 오늘 토큰, 달력월(요청,토큰),
                // 31일 롤링(요청,토큰). 창 행과 서로 겹치지 않는
                // 집합이라 max가 아니라 합산이 맞다(SU1).
                let legacy_today_tokens = next(row)?;
                let (legacy_month_requests, legacy_month_tokens) = (next(row)?, next(row)?);
                let (legacy_rolling_requests, legacy_rolling_tokens) =
                    (next(row)?, next(row)?);
                // 오늘 옛 행 토큰은 어느 일간 경계 창에도 보수적으로
                // 더한다(tpd 과소 방지). 횟수는 summarize_usage의
                // legacy max 보정이 따로 맡는다.
                for window in day_windows.iter_mut() {
                    window.1 = window.1.saturating_add(legacy_today_tokens);
                }
                let monthly_requests = month_requests
                    .saturating_add(legacy_month_requests)
                    .max(rolling_requests.saturating_add(legacy_rolling_requests));
                let monthly_tokens = month_tokens
                    .saturating_add(legacy_month_tokens)
                    .max(rolling_tokens.saturating_add(legacy_rolling_tokens));
                Ok((
                    name,
                    crate::quota::UsageSums {
                        rpm_used,
                        tpm_used,
                        day_windows,
                        monthly_requests_used: monthly_requests,
                        monthly_tokens_used: monthly_tokens,
                        cumulative_tokens_used,
                    },
                ))
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| internal(e.to_string()))?);
        }
        Ok(out)
    }

    /// 업체 1곳의 창별 집계. 행이 없으면 전부 0이다.
    pub fn usage_sums(
        &self,
        provider: &str,
        now_unix: i64,
        month_start_unix: i64,
        day_boundaries: &[i64],
    ) -> ApiResult<crate::quota::UsageSums> {
        let conn = self.lock()?;
        let mut rows = Self::query_usage_sums(
            &conn,
            Some(provider),
            now_unix,
            month_start_unix,
            day_boundaries,
        )?;
        Ok(rows
            .pop()
            .map(|(_, sums)| sums)
            .unwrap_or_else(|| crate::quota::UsageSums {
                day_windows: vec![(0, 0); day_boundaries.len()],
                ..Default::default()
            }))
    }

    /// 전 업체 창별 집계를 쿼리 1회로 읽는다(업체 목록·한도 화면용).
    /// 사용 기록이 없는 업체는 결과에 없으므로 호출 쪽이 0으로 본다.
    pub fn usage_sums_all(
        &self,
        now_unix: i64,
        month_start_unix: i64,
        day_boundaries: &[i64],
    ) -> ApiResult<std::collections::HashMap<String, crate::quota::UsageSums>> {
        let conn = self.lock()?;
        Ok(
            Self::query_usage_sums(&conn, None, now_unix, month_start_unix, day_boundaries)?
                .into_iter()
                .collect(),
        )
    }

    /// 기준 순간을 고정해 오늘 횟수를 센다. 후보 판정의 쿨다운·경계와
    /// 같은 순간을 써야 자정 경계에서 서로 다른 날짜를 보지 않는다(BC2).
    pub fn today_counts_all_at(
        &self,
        now_unix: i64,
    ) -> ApiResult<std::collections::HashMap<String, i64>> {
        self.today_counts_all_inner(now_unix, false)
    }

    /// ts_unix 없는 옛 행만의 오늘 횟수(전 업체, CZ2 결함1). 한도
    /// 사전검사의 옛 행 보정은 이 값만 쓴다. 전체 today_count를
    /// 겹치면 ts_unix 있는 행까지 UTC 날짜로 다시 세어 태평양 자정
    /// 초기화가 UTC 자정까지(겨울 16시간·여름 17시간) 늦어진다.
    pub fn legacy_today_counts_all_at(
        &self,
        now_unix: i64,
    ) -> ApiResult<std::collections::HashMap<String, i64>> {
        self.today_counts_all_inner(now_unix, true)
    }

    /// 오늘 횟수와 옛 행(ts_unix 없음) 오늘 횟수를 쿼리 1회로
    /// 함께 읽는다(EU2 결함4: 후보 생성마다 usage를 두 번 세지
    /// 않는다). 반환은 (전체, 옛 행만)이다.
    pub fn today_counts_both_all_at(
        &self,
        now_unix: i64,
    ) -> ApiResult<(
        std::collections::HashMap<String, i64>,
        std::collections::HashMap<String, i64>,
    )> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT provider, COUNT(*),
                        COALESCE(SUM(CASE WHEN ts_unix IS NULL THEN 1 ELSE 0 END), 0)
                 FROM usage WHERE day=?1 AND status != 'mock' GROUP BY provider",
            )
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map(params![today_utc_at(now_unix)], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut all = std::collections::HashMap::new();
        let mut legacy = std::collections::HashMap::new();
        for row in rows {
            let (provider, total, legacy_count) = row.map_err(|e| internal(e.to_string()))?;
            all.insert(provider.clone(), total);
            if legacy_count > 0 {
                legacy.insert(provider, legacy_count);
            }
        }
        Ok((all, legacy))
    }

    fn today_counts_all_inner(
        &self,
        now_unix: i64,
        legacy_only: bool,
    ) -> ApiResult<std::collections::HashMap<String, i64>> {
        let conn = self.lock()?;
        let legacy_filter = if legacy_only {
            " AND ts_unix IS NULL"
        } else {
            ""
        };
        let mut stmt = conn
            .prepare(&format!(
                "SELECT provider, COUNT(*) FROM usage
                 WHERE day=?1 AND status != 'mock'{legacy_filter} GROUP BY provider"
            ))
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map(params![today_utc_at(now_unix)], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (provider, count) = row.map_err(|e| internal(e.to_string()))?;
            out.insert(provider, count);
        }
        Ok(out)
    }

    #[cfg(test)]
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

    fn query_today_count(conn: &Connection, provider: &str, day: &str) -> ApiResult<i64> {
        conn.query_row(
            "SELECT COUNT(*) FROM usage WHERE provider=?1 AND day=?2 AND status != 'mock'",
            params![provider, day],
            |row| row.get(0),
        )
        .map_err(|e| internal(e.to_string()))
    }

    /// ts_unix 없는 옛 행만의 오늘 횟수(CZ2 결함1). 예약 트랜잭션
    /// 안에서 사전검사 보정값으로 쓴다.
    fn query_legacy_today_count(conn: &Connection, provider: &str, day: &str) -> ApiResult<i64> {
        conn.query_row(
            "SELECT COUNT(*) FROM usage
             WHERE provider=?1 AND day=?2 AND status != 'mock' AND ts_unix IS NULL",
            params![provider, day],
            |row| row.get(0),
        )
        .map_err(|e| internal(e.to_string()))
    }

    /// 호출 전에 먼저 기록한다. 앱이 죽어도 한도 소모 흔적이 남는다.
    /// tokens_est는 입력 토큰 추정값이다(호출 후 usage_finish에서 실제에 가깝게 갱신).
    #[cfg(test)]
    pub fn usage_start(
        &self,
        provider: &str,
        model: &str,
        purpose: &str,
        mock: bool,
        tokens_est: i64,
    ) -> ApiResult<i64> {
        let conn = self.lock()?;
        Self::insert_usage(
            &conn,
            provider,
            model,
            purpose,
            mock,
            tokens_est,
            now_unix(),
        )
    }

    /// 한도 사전검사 조회와 예약(usage 행 삽입)을 BEGIN IMMEDIATE 트랜잭션
    /// 하나로 원자화한다. 앱을 2개 실행해도 같은 DB 파일을 쓰는 다른
    /// 프로세스의 예약이 끼어들 수 없어, 두 프로세스가 같은 한도를
    /// 중복으로 통과하지 못한다(대기 상한은 busy_timeout 5초).
    /// check는 트랜잭션 안에서 집계한 (창별 사용 합, 옛 행 오늘 횟수)를
    /// 받아 Ok(80% 경고 여부) 또는 Err(차단 사유)를 돌려준다.
    /// 집계는 SQL COUNT/SUM이라 트랜잭션·Mutex를 쥔 채 전량을
    /// 적재하지 않는다(BA2). 차단이면 롤백해 예약 행을 남기지
    /// 않는다. 바깥 Err는 DB 오류(fail-closed).
    #[allow(clippy::too_many_arguments)]
    pub fn usage_reserve_atomic<F>(
        &self,
        provider: &str,
        model: &str,
        purpose: &str,
        mock: bool,
        tokens_est: i64,
        now_unix: i64,
        month_start_unix: i64,
        day_boundaries: &[i64],
        check: F,
    ) -> ApiResult<Result<(i64, bool), String>>
    where
        F: FnOnce(&crate::quota::UsageSums, i64) -> Result<bool, String>,
    {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(e.to_string()))?;
        let sums = Self::query_usage_sums(
            &tx,
            Some(provider),
            now_unix,
            month_start_unix,
            day_boundaries,
        )?
        .pop()
        .map(|(_, sums)| sums)
        .unwrap_or_else(|| crate::quota::UsageSums {
            day_windows: vec![(0, 0); day_boundaries.len()],
            ..Default::default()
        });
        // 옛 행 보정 횟수도 경계와 같은 기준 순간(now_unix)의 날짜로
        // 센다. ts_unix 있는 행은 창 집계가 경계 기준으로 이미 세므로
        // 전체 today_count를 겹치지 않는다(CZ2 결함1).
        let legacy_today_count =
            Self::query_legacy_today_count(&tx, provider, &today_utc_at(now_unix))?;
        let warn80 = match check(&sums, legacy_today_count) {
            Ok(warn80) => warn80,
            // tx를 버리면 롤백된다(예약 행 없음).
            Err(blocked) => return Ok(Err(blocked)),
        };
        let id = Self::insert_usage(&tx, provider, model, purpose, mock, tokens_est, now_unix)?;
        tx.commit().map_err(|e| internal(e.to_string()))?;
        Ok(Ok((id, warn80)))
    }

    // ---- 동시 스트림 리스(다중 프로세스 상한) ----

    /// 스트림 슬롯 리스를 DB에 잡는다. BEGIN IMMEDIATE 안에서 만료 리스를
    /// 지우고 현재 개수를 세므로, 앱 2개를 실행해도 합산 상한(max)을
    /// 넘지 않는다. ttl이 지나면 리스는 자동 만료로 회수된다(앱 강제종료
    /// 시에도 상한이 영구히 잠기지 않는다). Ok(false)는 상한 도달.
    #[cfg(test)]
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

    /// 슬롯 수만큼 리스를 원자적으로 잡는다(T2 비교 동시 제한).
    /// 비교는 슬롯 전부를 잡아 다른 전송·비교와 겹치지 않고, 일반
    /// 전송은 1슬롯을 잡는다. lease_id 뒤에 #번호를 붙인 행들로
    /// 저장하고, 반납은 접두사 일괄 삭제로 한다.
    pub fn send_lease_acquire_slots(
        &self,
        lease_id: &str,
        slots: usize,
        max: usize,
        ttl_secs: i64,
    ) -> ApiResult<bool> {
        if slots == 0 || slots > max {
            return Ok(false);
        }
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(e.to_string()))?;
        let now = now_unix();
        tx.execute(
            "DELETE FROM stream_leases WHERE expires_at_unix <= ?1",
            params![now],
        )
        .map_err(|e| internal(e.to_string()))?;
        // 같은 리스 재취득 시 중복 행이 슬롯을 부풀리지 않게
        // 기존 슬롯 행을 먼저 지운다(EX2 결함6).
        tx.execute(
            "DELETE FROM stream_leases WHERE lease_id LIKE ?1",
            params![format!("{lease_id}#%")],
        )
        .map_err(|e| internal(e.to_string()))?;
        let active: i64 = tx
            .query_row("SELECT COUNT(*) FROM stream_leases", [], |row| row.get(0))
            .map_err(|e| internal(e.to_string()))?;
        if active + slots as i64 > max as i64 {
            return Ok(false);
        }
        for i in 0..slots {
            tx.execute(
                "INSERT INTO stream_leases(lease_id, expires_at_unix) VALUES(?1, ?2)",
                params![format!("{lease_id}#{i}"), now.saturating_add(ttl_secs)],
            )
            .map_err(|e| internal(e.to_string()))?;
        }
        tx.commit().map_err(|e| internal(e.to_string()))?;
        Ok(true)
    }

    /// 슬롯 리스 일괄 반납. 이미 만료·삭제됐어도 오류가 아니다.
    pub fn send_lease_release_slots(&self, lease_id: &str) -> ApiResult<()> {
        let conn = self.lock()?;
        // lease_id는 내부 발급값(영숫자·하이픈)이라 LIKE 와일드카드가 없다.
        conn.execute(
            "DELETE FROM stream_leases WHERE lease_id LIKE ?1",
            params![format!("{lease_id}#%")],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    /// 스트림 종료 시 리스를 반납한다. 이미 만료·삭제됐어도 오류가 아니다.
    #[cfg(test)]
    pub fn stream_lease_release(&self, lease_id: &str) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM stream_leases WHERE lease_id = ?1",
            params![lease_id],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    /// 리스 하트비트 갱신(BE2): 살아 있는 전송·테스트가 만료를
    /// 연장한다. 짧은 TTL+주기 갱신이라 앱이 강제종료돼도 리스는
    /// TTL 안에 회수되고(옛 1800초 잠금 방지), 진행 중 리스는 먼저
    /// 만료되지 않는다. 이미 반납·만료 삭제된 리스는 되살리지
    /// 않는다(UPDATE만 하므로 행이 없으면 0건).
    pub fn lease_renew(&self, lease_id: &str, ttl_secs: i64) -> ApiResult<usize> {
        // EI2 결함4 잔존분: ttl이 0 이하면 연장 없는 갱신을 성공으로
        // 보고하지 않는다(0건이라 하트비트가 lost+취소로 처리).
        if ttl_secs <= 0 {
            return Ok(0);
        }
        let conn = self.lock()?;
        let now = now_unix();
        // lease_id는 내부 발급값(영숫자·하이픈)이라 LIKE 와일드카드가 없다.
        // 만료 가드(EH2): 이미 만료된 리스는 갱신으로 부활시키지 않는다.
        // 만료 뒤 다른 프로세스가 슬롯을 가져갔을 수 있어, 부활하면
        // 합산 상한을 넘는 중복 실행이 된다. 만료 행은 0건으로 드러나
        // 하트비트가 lost+취소로 처리한다.
        // 단축 금지(EI2 결함4 잔존분): 시계가 뒤로 가거나 남은 TTL이
        // 갱신 TTL보다 길면 now+ttl이 기존 만료보다 이를 수 있다.
        // MAX로 기존 만료를 줄이지 않아 조기 만료→슬롯 탈취를 막는다.
        let changed = conn
            .execute(
                "UPDATE stream_leases SET expires_at_unix=MAX(expires_at_unix, ?1)
                 WHERE (lease_id = ?2 OR lease_id LIKE ?3)
                   AND expires_at_unix > ?4",
                params![
                    now.saturating_add(ttl_secs),
                    lease_id,
                    format!("{lease_id}#%"),
                    now
                ],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(changed)
    }

    /// tokens_est가 Some이면 토큰 추정을 함께 갱신한다(입력+출력 추정).
    /// None이면 시작 시점의 입력 추정을 그대로 둔다(실패·취소 시 입력 소모분).
    ///
    /// 종료 전이는 조건부다(DF2): 아직 `started`(모의는 `mock`)인
    /// 행만 마감하고 바꾼 행 수를 돌려준다. 실제 행을 mock으로,
    /// 모의 행을 실제 상태로 바꾸는 재전이는 막는다(EJ2 결함3 잔존분:
    /// 모의 행이 succeeded로 바뀌면 한도 집계에 들어가고, 실제 행이
    /// mock으로 바뀌면 집계에서 빠진다). 모의 행은 삽입 때부터
    /// status='mock'이라 상태만으로 마감 여부를 구분할 수 없어,
    /// 마감 때 반드시 채워지는 latency_ms가 아직 NULL인 행만
    /// 전이한다(EH2). 이미 마감된 모의 행 재호출은 0행이라
    /// 덮어쓰기·라우팅/history 중복 기록으로 이어지지 않는다.
    /// 종료 마감
    /// (usage_finish_started)이 먼저 cancelled로 닫은 행을 늦게
    /// 도착한 성공 기록이 succeeded로 덮지 못한다.
    pub fn usage_finish(
        &self,
        id: i64,
        status: &str,
        http_status: Option<i64>,
        latency_ms: i64,
        tokens_est: Option<i64>,
    ) -> ApiResult<usize> {
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE usage SET status=?1, http_status=?2, latency_ms=?3,
                 tokens_est=COALESCE(?4, tokens_est, 0)
                 WHERE id=?5 AND ((status='started' AND ?1 != 'mock')
                      OR (status='mock' AND latency_ms IS NULL AND ?1 = 'mock'))",
                params![status, http_status, latency_ms, tokens_est, id],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(changed)
    }

    /// 이미 cancelled로 마감된 행의 토큰 정산만 반영한다(DG2 결함5).
    /// 종료 마감(usage_finish_started)이 먼저 닫아 usage_finish가
    /// 0행이면, 늦게 도착한 실제 소모 추정(tokens_est)이 버려져
    /// 누적이 과소 계수된다. 상태는 바꾸지 않고 토큰은 큰 쪽만
    /// 남기며(과소 방향 금지), 바꾼 행 수를 돌려준다.
    pub fn usage_settle_cancelled(
        &self,
        id: i64,
        http_status: Option<i64>,
        latency_ms: i64,
        tokens_est: Option<i64>,
    ) -> ApiResult<usize> {
        self.usage_settle_where(
            id,
            http_status,
            latency_ms,
            tokens_est,
            "status='cancelled'",
        )
    }

    /// 이미 마감된 행(cancelled 외 succeeded·failed·마감된 mock 포함)의
    /// 토큰 정산만 반영한다(EJ2 결함2). 중복 경합에서 먼저 마감한 쪽이
    /// 작은 값·None으로 닫았어도 늦게 도착한 실제 소모 추정을 큰 쪽으로
    /// 남긴다. 상태는 바꾸지 않으므로 라우팅·history 중복 기록으로
    /// 이어지지 않고, 토큰은 하향 덮어쓰기가 없다.
    pub fn usage_settle_closed(
        &self,
        id: i64,
        http_status: Option<i64>,
        latency_ms: i64,
        tokens_est: Option<i64>,
    ) -> ApiResult<usize> {
        self.usage_settle_where(
            id,
            http_status,
            latency_ms,
            tokens_est,
            "status != 'started' AND NOT (status='mock' AND latency_ms IS NULL)",
        )
    }

    /// 성공으로 마감된 행을 취소로 재분류한다(SU3). 성공 기록
    /// 도중 취소가 도착하면 usage는 succeeded로 이미 닫혔을 수
    /// 있어, 토큰 정산값은 유지한 채 상태만 cancelled로 바꾼다.
    /// 바꾼 행 수를 돌려준다(모의 행은 status='mock'이라 제외).
    pub fn usage_reclassify_cancelled(&self, id: i64) -> ApiResult<usize> {
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE usage SET status='cancelled' WHERE id=?1 AND status='succeeded'",
                params![id],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(changed)
    }

    fn usage_settle_where(
        &self,
        id: i64,
        http_status: Option<i64>,
        latency_ms: i64,
        tokens_est: Option<i64>,
        condition: &str,
    ) -> ApiResult<usize> {
        let conn = self.lock()?;
        // NULL 안전(EJ2 결함1): 구버전 행은 latency_ms·tokens_est가
        // NULL일 수 있고 SQLite MAX(NULL, x)는 NULL이라, 종전 식은
        // 정산값까지 NULL로 지워 소모가 소실됐다. COALESCE로 0 기준
        // 큰 쪽을 남긴다.
        let changed = conn
            .execute(
                &format!(
                    "UPDATE usage SET http_status=COALESCE(?1, http_status),
                     latency_ms=MAX(COALESCE(latency_ms, 0), ?2),
                     tokens_est=MAX(COALESCE(tokens_est, 0),
                                    COALESCE(?3, COALESCE(tokens_est, 0)))
                     WHERE id=?4 AND {condition}"
                ),
                params![http_status, latency_ms, tokens_est, id],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(changed)
    }

    /// usage 행 현재 상태. 종료 전이 경합에서 이미 마감된 상태를
    /// 확인하는 용도다(DF2). 행이 없으면 None.
    pub fn usage_status(&self, id: i64) -> ApiResult<Option<String>> {
        let conn = self.lock()?;
        conn.query_row("SELECT status FROM usage WHERE id=?1", params![id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| internal(e.to_string()))
    }

    /// `started`로 남은 usage 행 전량을 종료 상태로 마감한다.
    /// 앱 강제종료·전송 중 창 닫기 시간 초과로 취소 기록이 끝나지 못하면
    /// 행이 영원히 `started`로 남아 상태 표시가 어긋난다.
    /// 전량 마감은 종료 대기 초과 경로 전용이다(EH2): 호출 쪽이
    /// 종료 게이트를 닫고(신규 전송 거부) 전 요청 취소를 건 뒤
    /// 대기 시간을 초과한 경우에만 쓴다. 시작 시 마감은
    /// usage_finish_started_before를 써 실행 중 행을 건드리지 않는다.
    /// 횟수 집계(status != 'mock')는 마감 전후로 같다.
    pub fn usage_finish_started(&self, status: &str) -> ApiResult<i64> {
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE usage SET status=?1 WHERE status='started'",
                params![status],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(changed as i64)
    }

    /// 컷오프 이전에 시작된 `started` 행만 마감한다(EH2, 시작 시 마감).
    /// 컷오프는 이 Db 인스턴스를 연 시각이라, 다른 인스턴스·프로세스가
    /// 지금 실행 중인 행(나이 0초 포함, ts_unix >= 컷오프)은 마감하지
    /// 않는다. ts_unix 없는 옛 행은 삽입 경로가 항상 ts_unix를 채우므로
    /// 실행 중 행일 수 없어 이전 실행 잔존분으로 마감한다.
    pub fn usage_finish_started_before(&self, status: &str, cutoff_unix: i64) -> ApiResult<i64> {
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "UPDATE usage SET status=?1
                 WHERE status='started'
                   AND (ts_unix IS NULL OR ts_unix < ?2)",
                params![status, cutoff_unix],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(changed as i64)
    }

    /// 시험 전용 사용 이벤트 목록(모의 제외, ts_unix 있는 행만).
    /// 실제 한도 판정·표시는 전량 적재를 피하려고 `usage_sums`
    /// 집계 SQL만 쓴다(BA2).
    #[cfg(test)]
    pub fn usage_events(
        &self,
        provider: &str,
        since_unix: i64,
    ) -> ApiResult<Vec<crate::quota::UsageEvent>> {
        let conn = self.lock()?;
        Self::query_usage_events(&conn, provider, since_unix)
    }

    /// 오늘 실제 호출 횟수(모의 호출 제외). rpd 사전검사와 화면 카운터의 기준.
    #[cfg(test)]
    pub fn today_count(&self, provider: &str) -> ApiResult<i64> {
        let conn = self.lock()?;
        Self::query_today_count(&conn, provider, &today_utc())
    }

    /// usage 보존정책: retention_days를 초과한 행을 지우고 삭제 건수를 돌려준다.
    /// 시작 시 init이 USAGE_RETENTION_DAYS(400일)로 자동 호출한다.
    /// 월간 한도 계산 기간(이번 달+경계)을 지우지 않도록 62일 미만은 거부한다.
    /// ts_unix가 없는 옛 행은 day(UTC 날짜) 기준으로 판정한다.
    #[cfg(test)]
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
        Self::prune_usage_conn_at(conn, retention_days, now_unix())
    }

    pub(super) fn prune_usage_conn_at(
        conn: &Connection,
        retention_days: i64,
        now_unix: i64,
    ) -> ApiResult<i64> {
        // 시계 이상 방어(BC2·CZ2 결함3): 정리 기준 시각을 실제
        // 현재와 "가장 최근 기록+유예" 중 이른 쪽으로 고정한다.
        // 종전 건너뛰기 방식은 시계가 462일 이내로 미래면 전량
        // 삭제가 가능했고, 그 이상이면 오래 안 쓴 DB가 영원히
        // 정리되지 않았다. 고정 방식은 시계가 아무리 미래여도
        // 최근 기록 기준 (보존기간-유예)보다 오래된 행만 지우고,
        // 오래 안 쓴 경우에도 그 범위까지는 정리된다. 최근 기록
        // 자체가 먼 미래 행이면 허용 오차에서 잘라 기준이 미래로
        // 끌려가지 않게 한다.
        // 타입 손상값이 MAX를 오염시키지 않게 typeof로 거른다
        // (EX2 결함18: TEXT/BLOB은 숫자보다 크게 비교된다).
        let max_ts: Option<i64> = conn
            .query_row(
                "SELECT MAX(ts_unix) FROM usage
                 WHERE typeof(ts_unix) IN ('integer', 'real')",
                [],
                |row| row.get::<_, Option<Value>>(0),
            )
            .map_err(|e| internal(e.to_string()))?
            .map(|value| Self::parse_count_value(&value));
        let max_day: Option<String> = conn
            .query_row(
                "SELECT MAX(day) FROM usage
                 WHERE ts_unix IS NULL AND typeof(day)='text'",
                [],
                |row| row.get(0),
            )
            .map_err(|e| internal(e.to_string()))?;
        let latest = [
            max_ts,
            max_day
                .as_deref()
                .and_then(|day| parse_iso_unix(&format!("{day}T00:00:00Z"))),
        ]
        .into_iter()
        .flatten()
        .max();
        let anchor = prune_anchor(now_unix, latest);
        if anchor < now_unix {
            crate::diag_log(
                "PickZero 사용량 기록 정리를 최근 기록 기준(최근 기록+62일 상한)으로 제한했습니다. 오래 사용하지 않았거나 PC 시계가 기록보다 앞서 있을 수 있으니, 시계가 맞는지 확인해 주세요.",
            );
        }
        let cutoff_unix = anchor.saturating_sub(retention_days.saturating_mul(86_400));
        let cutoff_day = today_utc_at(cutoff_unix);
        // 삭제 건수 상한(BC2): 시계가 조금 틀어졌거나 오래 쌓였어도
        // 한 번에 지우는 양을 묶는다. 남은 오래된 행은 다음 시작 때
        // 이어서 정리된다.
        // rowid 기준 삭제(EX2 결함19): 중복 id가 있으면 id IN
        // 방식은 상한을 우회하고 최근 행까지 지울 수 있다.
        let key_expr = if Self::table_has_rowid(conn, "usage") {
            "rowid"
        } else {
            "id"
        };
        let deleted = conn
            .execute(
                &format!(
                    "DELETE FROM usage WHERE {key_expr} IN (
                         SELECT {key_expr} FROM usage
                         WHERE (typeof(ts_unix) IN ('integer', 'real')
                                AND ts_unix < ?1)
                            OR (ts_unix IS NULL AND typeof(day)='text'
                                AND day < ?2)
                         ORDER BY CASE WHEN typeof(ts_unix) IN ('integer', 'real')
                                       THEN ts_unix ELSE 0 END,
                                  {key_expr}
                         LIMIT ?3
                     )"
                ),
                params![cutoff_unix, cutoff_day, PRUNE_MAX_DELETE_PER_RUN],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(deleted as i64)
    }

    /// routing_log 보존정책: retention_days를 초과한 행을 지우고
    /// 삭제 건수를 돌려준다. 시작 시 init이
    /// ROUTING_LOG_RETENTION_DAYS(400일)로 자동 호출한다.
    #[cfg(test)]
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
        Self::prune_routing_conn_at(conn, retention_days, now_unix())
    }

    pub(super) fn prune_routing_conn_at(
        conn: &Connection,
        retention_days: i64,
        now_unix: i64,
    ) -> ApiResult<i64> {
        // usage와 같은 시계 이상 방어(기준 고정)·삭제 상한(BC2·CZ2).
        let max_ts: Option<i64> = conn
            .query_row(
                "SELECT MAX(ts_unix) FROM routing_log
                 WHERE typeof(ts_unix) IN ('integer', 'real')",
                [],
                |row| row.get::<_, Option<Value>>(0),
            )
            .map_err(|e| internal(e.to_string()))?
            .map(|value| Self::parse_count_value(&value));
        let anchor = prune_anchor(now_unix, max_ts);
        if anchor < now_unix {
            crate::diag_log(
                "PickZero 라우팅 기록 정리를 최근 기록 기준(최근 기록+62일 상한)으로 제한했습니다. 오래 사용하지 않았거나 PC 시계가 기록보다 앞서 있을 수 있으니, 시계가 맞는지 확인해 주세요.",
            );
        }
        let cutoff_unix = anchor.saturating_sub(retention_days.saturating_mul(86_400));
        let key_expr = if Self::table_has_rowid(conn, "routing_log") {
            "rowid"
        } else {
            "id"
        };
        let deleted = conn
            .execute(
                &format!(
                    "DELETE FROM routing_log WHERE {key_expr} IN (
                         SELECT {key_expr} FROM routing_log
                         WHERE typeof(ts_unix) IN ('integer', 'real')
                           AND ts_unix < ?1
                         ORDER BY ts_unix, {key_expr}
                         LIMIT ?2
                     )"
                ),
                params![cutoff_unix, PRUNE_MAX_DELETE_PER_RUN],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(deleted as i64)
    }

    /// 먼 미래 기록 정규화(CZ2 결함3). 시작 시 1회 호출한다.
    /// 허용 오차(48시간)보다 먼 미래의 usage·routing_log 시각은
    /// 현재로 당겨 한도 창에서 자연히 늙게 하고(당기지 않으면
    /// 시계를 바로잡은 뒤에도 수년간 창에 세어지거나, 창 제외
    /// 상한 때문에 영원히 안 세어진다), history 시각도 현재로
    /// 당겨 목록 맨 앞에 영구히 붙지 않게 한다. 쿨다운은 정상
    /// 상한(24시간)으로 잘라 영구 차단을 막는다. 파싱 불가
    /// 쿨다운은 종전대로 보수적으로 유지한다. 반환은 바꾼 행 수다.
    pub(super) fn normalize_future_timestamps(conn: &Connection, now_unix: i64) -> ApiResult<i64> {
        // 옛 행 ts_unix 복원(EI2 결함2): ts_unix 없는 행을 day(UTC
        // 날짜)만으로 세면 태평양 초기화 업체에서 전날 00~07/08시
        // UTC 행이 초기화 뒤에도 최대 17시간 과다 계수되고, 전날
        // 07/08~24시 행은 UTC 자정 뒤 7~8시간 과소 계수된다.
        // created_at(ISO)이 파싱되고 day와 ±1일 안에서 맞으면 실제
        // 순간으로 ts_unix를 채워 창 집계가 경계 기준으로 정확히
        // 세게 한다. 파싱 불가·day와 크게 어긋난 행은 종전 day
        // 기준 보정(legacy_today_count)에 남긴다.
        {
            // 타입 손상 행은 Value로 읽어 건너뛴다(EX2 결함18).
            let key_expr = if Self::table_has_rowid(conn, "usage") {
                "rowid"
            } else {
                "id"
            };
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT {key_expr}, day, created_at FROM usage WHERE ts_unix IS NULL"
                ))
                .map_err(|e| internal(e.to_string()))?;
            let rows: Vec<(Value, Value, Value)> = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, Value>(0)?,
                        row.get::<_, Value>(1)?,
                        row.get::<_, Value>(2)?,
                    ))
                })
                .map_err(|e| internal(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| internal(e.to_string()))?;
            drop(stmt);
            for (key, day, created_at) in rows {
                let (Value::Text(day), Value::Text(created_at)) = (day, created_at) else {
                    continue;
                };
                let Some(ts) = parse_iso_unix(&created_at) else {
                    continue;
                };
                let day_start = parse_iso_unix(&format!("{day}T00:00:00Z"));
                let consistent = day.is_empty()
                    || day_start.is_some_and(|start| {
                        ts >= start.saturating_sub(86_400) && ts < start.saturating_add(2 * 86_400)
                    });
                if consistent {
                    conn.execute(
                        &format!(
                            "UPDATE usage SET ts_unix=?1, day=?2
                             WHERE {key_expr} IS ?3 AND ts_unix IS NULL"
                        ),
                        params![ts, today_utc_at(ts), key],
                    )
                    .map_err(|e| internal(e.to_string()))?;
                }
            }
        }
        let future_cap = now_unix.saturating_add(FUTURE_SKEW_ALLOWANCE_SECS);
        let now_iso_text = iso_at_unix(now_unix);
        let mut changed = 0i64;
        changed += conn
            .execute(
                "UPDATE usage SET ts_unix=?1, day=?2, created_at=?3
                 WHERE typeof(ts_unix) IN ('integer', 'real') AND ts_unix > ?4",
                params![now_unix, today_utc_at(now_unix), now_iso_text, future_cap],
            )
            .map_err(|e| internal(e.to_string()))? as i64;
        // ts_unix 없는 옛 행은 day만으로 판정하므로 미래 날짜 행도 당긴다.
        changed += conn
            .execute(
                "UPDATE usage SET day=?1
                 WHERE ts_unix IS NULL AND typeof(day)='text' AND day > ?2",
                params![today_utc_at(now_unix), today_utc_at(future_cap)],
            )
            .map_err(|e| internal(e.to_string()))? as i64;
        changed += conn
            .execute(
                "UPDATE routing_log SET ts_unix=?1, ts=?2
                 WHERE typeof(ts_unix) IN ('integer', 'real') AND ts_unix > ?3",
                params![now_unix, now_iso_text, future_cap],
            )
            .map_err(|e| internal(e.to_string()))? as i64;
        // history.ts는 ISO 문자열이다. 같은 형식(UTC Z)끼리는 사전순이
        // 시간순이라 상한 문자열과 비교해 당긴다. 오프셋 표기 옛 행은
        // 사전순이 어긋날 수 있어 건드리지 않는다(표시 전용).
        changed += conn
            .execute(
                "UPDATE history SET ts=?1
                 WHERE typeof(ts)='text' AND ts > ?2 AND ts LIKE '%Z'",
                params![now_iso_text, iso_at_unix(future_cap)],
            )
            .map_err(|e| internal(e.to_string()))? as i64;
        // 쿨다운 상한: 파싱해 비교한다(오프셋 표기 혼합 대응).
        let cooldown_cap = now_unix.saturating_add(COOLDOWN_FUTURE_CAP_SECS);
        let mut stmt = conn
            .prepare(
                "SELECT provider, cooldown_until FROM provider_state
                 WHERE cooldown_until IS NOT NULL",
            )
            .map_err(|e| internal(e.to_string()))?;
        let rows: Vec<(Value, Value)> = stmt
            .query_map([], |row| {
                Ok((row.get::<_, Value>(0)?, row.get::<_, Value>(1)?))
            })
            .map_err(|e| internal(e.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| internal(e.to_string()))?;
        drop(stmt);
        for (provider, until) in rows {
            let (Value::Text(provider), Value::Text(until)) = (provider, until) else {
                continue;
            };
            let Some(until_unix) = parse_iso_unix(&until) else {
                continue;
            };
            // EI2 결함1: 종전에는 48시간 허용 오차를 넘을 때만 잘라
            // (24시간, 48시간] 구간 쿨다운이 정규화를 빠져나갔다.
            // 정상 쿨다운 상한은 24시간이므로 그보다 먼 미래는 전부
            // 현재+24시간으로 자른다.
            if until_unix > cooldown_cap {
                changed += conn
                    .execute(
                        "UPDATE provider_state SET cooldown_until=?1, updated_at=?2
                         WHERE provider=?3 AND cooldown_until IS ?4",
                        params![iso_at_unix(cooldown_cap), now_iso_text, provider, until],
                    )
                    .map_err(|e| internal(e.to_string()))? as i64;
            }
        }
        if changed > 0 {
            crate::diag_log(&format!(
                "[pickzero] 먼 미래 기록 {changed}건을 현재 시각 기준으로 정규화했습니다(PC 시계 이상 추정)."
            ));
        }
        Ok(changed)
    }
}

/// 보존 정리 기준 시각(CZ2 결함3): 현재와 "최근 기록(미래 상한으로
/// 자른 값)+유예" 중 이른 쪽. 최근 기록이 없으면 현재 그대로다.
fn prune_anchor(now_unix: i64, latest: Option<i64>) -> i64 {
    match latest {
        Some(latest) => {
            let capped_latest = latest.min(now_unix.saturating_add(FUTURE_SKEW_ALLOWANCE_SECS));
            now_unix.min(capped_latest.saturating_add(PRUNE_CLOCK_SKEW_GRACE_DAYS * 86_400))
        }
        None => now_unix,
    }
}
