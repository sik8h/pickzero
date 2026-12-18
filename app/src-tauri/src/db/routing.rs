//! routing_log 기록과 라우팅 통계 집계(본문 미저장).

use super::*;

impl Db {
    // ---- routing_log(본문 미저장) ----

    /// 라우팅 시도 1건을 기록한다. 후보 전체 순서는 JSON 배열(업체
    /// 코드만)로 둔다. chosen_provider는 성공일 때만 허용한다.
    pub fn record_routing(&self, record: &RoutingRecord) -> ApiResult<i64> {
        if record.specialty.trim().is_empty() {
            return Err(invalid("라우팅 기록의 분야(specialty)가 비어 있습니다."));
        }
        if !matches!(
            record.status.as_str(),
            "mock" | "blocked" | "failed" | "success"
        ) {
            return Err(invalid(format!(
                "라우팅 상태(status)는 mock|blocked|failed|success 중 하나여야 합니다: {}",
                record.status
            )));
        }
        if record.chosen_provider.is_some() && !record.success {
            return Err(invalid(
                "라우팅 선택 업체(chosen_provider)는 성공한 시도에만 남길 수 있습니다.",
            ));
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
            if !score.is_finite() {
                return Err(invalid(format!("라우팅 점수가 유한수가 아닙니다: {score}")));
            }
        }
        if let Some(latency_ms) = record.latency_ms {
            if latency_ms < 0 {
                return Err(invalid(format!(
                    "라우팅 지연(latency_ms)은 음수일 수 없습니다: {latency_ms}"
                )));
            }
        }
        for (label, value) in [
            ("시도 업체(provider)", &record.provider),
            ("모델(model)", &record.model),
            ("선택 업체(chosen_provider)", &record.chosen_provider),
        ] {
            if let Some(value) = value {
                if value.trim().is_empty() {
                    return Err(invalid(format!("라우팅 {label}가 비어 있습니다.")));
                }
            }
        }
        let candidates_json = serde_json::to_string(&record.candidates)
            .map_err(|e| internal(format!("라우팅 후보 직렬화 실패: {e}")))?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO routing_log(ts, ts_unix, specialty, confidence, candidates_json,
                                     chosen_provider, latency_ms, success, http_status,
                                     request_id, provider, model, score, status)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                now_iso(),
                now_unix(),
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
        Ok(conn.last_insert_rowid())
    }

    /// since_unix 이후(0이면 전체) 라우팅 집계: 질문 수·상태별·날짜별·
    /// 업체별·분야별. questions_today는 조회 구간과 무관하게 오늘
    /// (UTC) 하루의 서로 다른 request_id 수다.
    pub fn routing_stats(&self, since_unix: i64) -> ApiResult<RoutingStats> {
        let conn = self.lock()?;
        let (total, succeeded, avg_latency_ms, avg_confidence, questions) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(success), 0),
                        AVG(latency_ms), AVG(confidence),
                        COUNT(DISTINCT request_id)
                 FROM routing_log WHERE ts_unix >= ?1",
                params![since_unix],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<f64>>(2)?,
                        row.get::<_, Option<f64>>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .map_err(|e| internal(e.to_string()))?;
        let questions_today: i64 = conn
            .query_row(
                "SELECT COUNT(DISTINCT request_id) FROM routing_log
                 WHERE ts_unix >= ?1 AND request_id IS NOT NULL",
                params![utc_day_start_unix()],
                |row| row.get(0),
            )
            .map_err(|e| internal(e.to_string()))?;
        // 업체별은 시도 업체(provider) 기준이다. chosen은 성공만 남아
        // 업체별 시도·실패를 셀 수 없다(옛 행은 provider로 옮겨 둠).
        let by_provider = {
            let mut stmt = conn
                .prepare(
                    "SELECT provider, COUNT(*), COALESCE(SUM(success), 0),
                            AVG(latency_ms)
                     FROM routing_log
                     WHERE ts_unix >= ?1 AND provider IS NOT NULL
                     GROUP BY provider ORDER BY COUNT(*) DESC, provider",
                )
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![since_unix], |row| {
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
                .prepare(
                    "SELECT specialty, COUNT(*), COALESCE(SUM(success), 0),
                            AVG(confidence)
                     FROM routing_log WHERE ts_unix >= ?1
                     GROUP BY specialty ORDER BY COUNT(*) DESC, specialty",
                )
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![since_unix], |row| {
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
                     FROM routing_log WHERE ts_unix >= ?1
                     GROUP BY st ORDER BY COUNT(*) DESC, st",
                )
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![since_unix], |row| {
                    Ok(RoutingStatusStats {
                        status: row.get(0)?,
                        total: row.get(1)?,
                    })
                })
                .map_err(|e| internal(e.to_string()))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| internal(e.to_string()))?
        };
        let by_day = {
            let mut stmt = conn
                .prepare(
                    "SELECT substr(ts, 1, 10) AS day,
                            COUNT(DISTINCT request_id), COUNT(*),
                            COALESCE(SUM(success), 0)
                     FROM routing_log WHERE ts_unix >= ?1
                     GROUP BY day ORDER BY day DESC LIMIT 31",
                )
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![since_unix], |row| {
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
            total,
            questions,
            questions_today,
            succeeded,
            failed: total - succeeded,
            success_rate: if total > 0 {
                succeeded as f64 / total as f64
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
