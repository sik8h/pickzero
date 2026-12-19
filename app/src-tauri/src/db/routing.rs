//! routing_log 기록과 라우팅 통계 집계(본문 미저장).

use super::*;

/// 차단기록 rate-limit(EQ2 결함2): 최근 60초 blocked 행이 이
/// 수를 넘으면 새 차단기록을 생략한다. 차단 경로는 실호출 없이
/// 즉시 끝나므로 IPC 폭주 시 routing_log가 무한히 쌓일 수 있었다.
/// 성공·실패·취소·모의 기록은 실작업 결과라 제한하지 않는다.
/// 생략 시 record_routing은 Ok(0)을 돌려준다(0=기록 생략).
pub const BLOCKED_RECORD_LIMIT_PER_MINUTE: i64 = 60;

impl Db {
    // ---- routing_log(본문 미저장) ----

    /// 라우팅 시도 1건을 기록한다. 후보 전체 순서는 JSON 배열(업체
    /// 코드만)로 둔다. chosen_provider는 성공일 때만 허용한다.
    pub fn record_routing(&self, record: &RoutingRecord) -> ApiResult<i64> {
        // 입력 상한(EU2 결함6): 내부 호출만 쓰는 기록이지만 길이·
        // 개수·수치에 상한이 없으면 거대 문자열·후보 목록이 DB와
        // 통계를 오염시킨다. 실제 값(분야 코드·업체 코드·모델명·
        // 후보 11곳)보다 넉넉한 상한만 강제한다.
        if record.specialty.trim().is_empty() || record.specialty.chars().count() > 64 {
            return Err(invalid(
                "라우팅 기록의 분야(specialty)가 비었거나 너무 깁니다.",
            ));
        }
        if record.candidates.len() > 32
            || record
                .candidates
                .iter()
                .any(|c| c.trim().is_empty() || c.chars().count() > 64)
        {
            return Err(invalid(
                "라우팅 후보(candidates)는 32개 이하의 업체 코드여야 합니다.",
            ));
        }
        if !matches!(
            record.status.as_str(),
            "mock" | "blocked" | "cancelled" | "failed" | "success"
        ) {
            return Err(invalid(format!(
                "라우팅 상태(status)는 mock|blocked|cancelled|failed|success 중 하나여야 합니다: {}",
                record.status
            )));
        }
        if record.chosen_provider.is_some() && !record.success {
            return Err(invalid(
                "라우팅 선택 업체(chosen_provider)는 성공한 시도에만 남길 수 있습니다.",
            ));
        }
        // 상태·성공 정합(EU2 결함6): blocked+success 같은 조합은
        // 성공률 분모와 총합 성공 수를 서로 어긋나게 한다. 모의는
        // 성공·실패 모두 mock 상태라 success로 구분한다.
        let success_consistent = match record.status.as_str() {
            "success" => record.success,
            "mock" => true,
            _ => !record.success,
        };
        if !success_consistent {
            return Err(invalid(
                "라우팅 상태(status)와 성공 여부(success)가 서로 맞지 않습니다.",
            ));
        }
        if let (Some(chosen), Some(provider)) = (&record.chosen_provider, &record.provider) {
            if chosen != provider {
                return Err(invalid(
                    "라우팅 선택 업체(chosen_provider)는 시도 업체(provider)와 같아야 합니다.",
                ));
            }
        }
        if let Some(request_id) = &record.request_id {
            if request_id.trim().is_empty() || request_id.chars().count() > 200 {
                return Err(invalid(
                    "라우팅 질문 식별자(request_id)가 비었거나 너무 깁니다.",
                ));
            }
        }
        if let Some(confidence) = record.confidence {
            if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
                return Err(invalid(format!(
                    "라우팅 확신도는 0.0~1.0이어야 합니다: {confidence}"
                )));
            }
        }
        if let Some(score) = record.score {
            if !score.is_finite() || score.abs() > 1_000_000.0 {
                return Err(invalid(format!(
                    "라우팅 점수가 허용 범위를 벗어났습니다: {score}"
                )));
            }
        }
        if let Some(latency_ms) = record.latency_ms {
            // 호출 상한(스트리밍 300초 등)보다 넉넉한 1시간 상한.
            if !(0..=3_600_000).contains(&latency_ms) {
                return Err(invalid(format!(
                    "라우팅 지연(latency_ms)이 허용 범위를 벗어났습니다: {latency_ms}"
                )));
            }
        }
        if let Some(http_status) = record.http_status {
            if !(100..=599).contains(&http_status) {
                return Err(invalid(format!(
                    "라우팅 HTTP 상태(http_status)가 허용 범위를 벗어났습니다: {http_status}"
                )));
            }
        }
        for (label, value, max_chars) in [
            ("시도 업체(provider)", &record.provider, 64usize),
            ("모델(model)", &record.model, 200usize),
            (
                "선택 업체(chosen_provider)",
                &record.chosen_provider,
                64usize,
            ),
        ] {
            if let Some(value) = value {
                if value.trim().is_empty() || value.chars().count() > max_chars {
                    return Err(invalid(format!("라우팅 {label}가 비었거나 너무 깁니다.")));
                }
            }
        }
        let candidates_json = serde_json::to_string(&record.candidates)
            .map_err(|e| internal(format!("라우팅 후보 직렬화 실패: {e}")))?;
        let conn = self.lock()?;
        // ts와 ts_unix는 같은 순간에서 파생한다(BC2 분리 읽기 단일 시점화).
        let now = now_unix();
        if record.status == "blocked" {
            // (status, ts_unix) 인덱스로 최근 1분 차단 수만 센다.
            // 상한 초과분은 기록을 생략한다(EQ2 결함2): 차단
            // 자체의 응답·오류는 호출 쪽이 그대로 돌려주며,
            // 통계는 분당 상한까지만 반영된다.
            let recent: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM routing_log
                     WHERE status = 'blocked' AND ts_unix > ?1 AND ts_unix <= ?2",
                    params![now - 60, now],
                    |row| row.get(0),
                )
                .map_err(|e| internal(e.to_string()))?;
            if recent >= BLOCKED_RECORD_LIMIT_PER_MINUTE {
                return Ok(0);
            }
        }
        conn.execute(
            "INSERT INTO routing_log(ts, ts_unix, specialty, confidence, candidates_json,
                                     chosen_provider, latency_ms, success, http_status,
                                     request_id, provider, model, score, status)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                iso_at_unix(now),
                now,
                record.specialty,
                record.confidence,
                candidates_json,
                record.chosen_provider,
                record.latency_ms,
                record.success as i64,
                record.http_status,
                record.request_id,
                record.provider,
                record.model,
                record.score,
                record.status
            ],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(Self::inserted_id(&conn, "routing_log"))
    }

    /// since_unix 이후(0이면 전체) 라우팅 집계: 질문 수·상태별·날짜별·
    /// 업체별·분야별. questions_today는 조회 구간과 무관하게 오늘
    /// (UTC) 하루의 서로 다른 request_id 수다. 모든 쿼리는 기준 순간
    /// (now_unix) 상한을 함께 건다(DJ2 결함4): 시계 이상으로 미래에
    /// 기록된 행이 총합·분해·오늘 수·날짜별 최근 31일을 오염시키지
    /// 않는다. 미래 행 자체는 지우지 않고 시작 때 정규화가 당긴다.
    #[cfg(test)]
    pub fn routing_stats(&self, since_unix: i64) -> ApiResult<RoutingStats> {
        self.routing_stats_at(since_unix, now_unix())
    }

    /// 기준 순간을 고정해 집계한다. 기간 시작(since)·오늘 경계·생성
    /// 시각이 서로 다른 순간에서 나오면 자정 경계에서 어긋난다(BC2).
    pub fn routing_stats_at(&self, since_unix: i64, now_unix: i64) -> ApiResult<RoutingStats> {
        // 여러 집계 쿼리가 같은 시점을 보게 읽기 트랜잭션(스냅샷)으로
        // 묶는다(AS2). 쿼리마다 따로 읽으면 그사이 다른 프로세스가
        // 기록한 행 때문에 총합과 업체·상태별 합계가 어긋난다.
        // questions_today 경계도 조회 시작 시점에 한 번만 정한다.
        let day_start = utc_day_start_unix_at(now_unix);
        let mut conn = self.lock()?;
        let conn = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .map_err(|e| internal(e.to_string()))?;
        // 분해·평균 기준(EU2 결함5): 업체별·분야별·날짜별 시도와
        // 평균 지연·확신도는 성공률 분모와 같은 실제 호출 완료
        // (success|failed, 업체 테스트 제외)만 센다. 차단·취소·
        // 모의·테스트는 total·by_status·excluded_*에만 남는다.
        // 질문 수는 실제 질문(차단·취소 포함, 모의·업체 테스트
        // 제외) 기준이다. 총합·질문·오늘·분모 분리는 한 번의
        // 스캔으로 합쳐 DB Mutex 점유를 줄인다(EU2 결함7).
        let eligible = "COALESCE(status, CASE WHEN success = 1 THEN 'success' ELSE 'failed' END) IN ('success','failed') AND specialty <> 'provider_test'";
        let (
            total,
            succeeded,
            avg_latency_ms,
            avg_confidence,
            questions,
            questions_today,
            eligible_total,
            eligible_succeeded,
            excluded_blocked,
            excluded_cancelled,
            excluded_mock,
            excluded_test,
        ) = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*), COALESCE(SUM(success), 0),
                        AVG(CASE WHEN {eligible} THEN latency_ms END),
                        AVG(CASE WHEN {eligible} THEN confidence END),
                        COUNT(DISTINCT CASE WHEN st <> 'mock'
                            AND specialty <> 'provider_test'
                            THEN request_id END),
                        COUNT(DISTINCT CASE WHEN ts_unix >= ?3
                            AND st <> 'mock'
                            AND specialty <> 'provider_test'
                            THEN request_id END),
                        COALESCE(SUM(CASE WHEN {eligible} THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN st = 'success'
                            AND specialty <> 'provider_test' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN st = 'blocked' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN st = 'cancelled' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN st = 'mock' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN st IN ('success','failed')
                            AND specialty = 'provider_test' THEN 1 ELSE 0 END), 0)
                 FROM (SELECT *, COALESCE(status, CASE WHEN success = 1
                             THEN 'success' ELSE 'failed' END) AS st
                       FROM routing_log WHERE ts_unix >= ?1 AND ts_unix <= ?2)"
                ),
                params![since_unix, now_unix, day_start],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<f64>>(2)?,
                        row.get::<_, Option<f64>>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, i64>(7)?,
                        row.get::<_, i64>(8)?,
                        row.get::<_, i64>(9)?,
                        row.get::<_, i64>(10)?,
                        row.get::<_, i64>(11)?,
                    ))
                },
            )
            .map_err(|e| internal(e.to_string()))?;
        // questions_today는 조회 구간과 무관하게 오늘 기준이다.
        // 구간이 오늘보다 뒤에서 시작하면 위 합산에 오늘 행이
        // 빠지므로 그 경우만 따로 센다(일반 조회는 합산 재사용).
        let questions_today = if since_unix <= day_start {
            questions_today
        } else {
            conn.query_row(
                "SELECT COUNT(DISTINCT request_id) FROM routing_log
                 WHERE ts_unix >= ?1 AND ts_unix <= ?2 AND request_id IS NOT NULL
                   AND COALESCE(status, CASE WHEN success = 1
                       THEN 'success' ELSE 'failed' END) <> 'mock'
                   AND specialty <> 'provider_test'",
                params![day_start, now_unix],
                |row| row.get(0),
            )
            .map_err(|e| internal(e.to_string()))?
        };
        // 업체별은 시도 업체(provider) 기준, 실제 호출 완료만.
        let by_provider = {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT provider, COUNT(*), COALESCE(SUM(success), 0),
                            AVG(latency_ms)
                     FROM routing_log
                     WHERE ts_unix >= ?1 AND ts_unix <= ?2 AND provider IS NOT NULL
                       AND {eligible}
                     GROUP BY provider ORDER BY COUNT(*) DESC, provider"
                ))
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![since_unix, now_unix], |row| {
                    Ok(RoutingProviderStats {
                        provider: row.get(0)?,
                        total: row.get(1)?,
                        succeeded: row.get(2)?,
                        avg_latency_ms: row.get(3)?,
                    })
                })
                .map_err(|e| internal(e.to_string()))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| internal(e.to_string()))?
        };
        let by_specialty = {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT specialty, COUNT(*), COALESCE(SUM(success), 0),
                            AVG(confidence)
                     FROM routing_log WHERE ts_unix >= ?1 AND ts_unix <= ?2
                       AND {eligible}
                     GROUP BY specialty ORDER BY COUNT(*) DESC, specialty"
                ))
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![since_unix, now_unix], |row| {
                    Ok(RoutingSpecialtyStats {
                        specialty: row.get(0)?,
                        total: row.get(1)?,
                        succeeded: row.get(2)?,
                        avg_confidence: row.get(3)?,
                    })
                })
                .map_err(|e| internal(e.to_string()))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| internal(e.to_string()))?
        };
        let by_status = {
            let mut stmt = conn
                .prepare(
                    "SELECT COALESCE(status, CASE WHEN success = 1
                                THEN 'success' ELSE 'failed' END) AS st,
                            COUNT(*)
                     FROM routing_log WHERE ts_unix >= ?1 AND ts_unix <= ?2
                     GROUP BY st ORDER BY COUNT(*) DESC, st",
                )
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![since_unix, now_unix], |row| {
                    Ok(RoutingStatusStats {
                        status: row.get(0)?,
                        total: row.get(1)?,
                    })
                })
                .map_err(|e| internal(e.to_string()))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| internal(e.to_string()))?
        };
        // 날짜별: 질문은 실제 질문 기준, 시도·성공은 실제 호출
        // 완료 기준이다. 최근 31일까지만 돌려주며 화면이 그
        // 절단을 고지한다(EU2 결함11).
        let by_day = {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT date(ts_unix, 'unixepoch') AS day,
                            COUNT(DISTINCT CASE WHEN st <> 'mock'
                                AND specialty <> 'provider_test'
                                THEN request_id END),
                            COALESCE(SUM(CASE WHEN {eligible} THEN 1 ELSE 0 END), 0),
                            COALESCE(SUM(CASE WHEN st = 'success'
                                AND specialty <> 'provider_test'
                                THEN 1 ELSE 0 END), 0)
                     FROM (SELECT *, COALESCE(status, CASE WHEN success = 1
                               THEN 'success' ELSE 'failed' END) AS st
                           FROM routing_log
                           WHERE ts_unix >= ?1 AND ts_unix <= ?2)
                     GROUP BY day ORDER BY day DESC LIMIT 31"
                ))
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![since_unix, now_unix], |row| {
                    Ok(RoutingDayStats {
                        day: row.get(0)?,
                        questions: row.get(1)?,
                        attempts: row.get(2)?,
                        succeeded: row.get(3)?,
                    })
                })
                .map_err(|e| internal(e.to_string()))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| internal(e.to_string()))?
        };
        Ok(RoutingStats {
            since_unix,
            generated_at: iso_at_unix(now_unix),
            total,
            questions,
            questions_today,
            succeeded,
            failed: total - succeeded,
            eligible_total,
            eligible_succeeded,
            excluded_blocked,
            excluded_cancelled,
            excluded_mock,
            excluded_test,
            success_rate: if eligible_total > 0 {
                eligible_succeeded as f64 / eligible_total as f64
            } else {
                0.0
            },
            avg_latency_ms,
            avg_confidence,
            by_provider,
            by_specialty,
            by_status,
            by_day,
        })
    }
}
