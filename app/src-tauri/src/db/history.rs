//! history 기록·목록·삭제와 시험용 파손 헬퍼.

use super::*;

impl Db {
    // ---- history ----

    #[allow(clippy::too_many_arguments)]
    pub fn history_insert(
        &self,
        specialty: &str,
        provider: &str,
        model: &str,
        status: &str,
        preview: &str,
        body: Option<&str>,
    ) -> ApiResult<i64> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO history(ts, specialty, provider, model, status, preview, body)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![now_iso(), specialty, provider, model, status, preview, body],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(conn.last_insert_rowid())
    }

    pub fn history_list(&self, limit: i64) -> ApiResult<Vec<HistoryView>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, ts, specialty, provider, model, status, preview
                 FROM history ORDER BY id DESC LIMIT ?1",
            )
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map(params![limit], |row| {
                Ok(HistoryView {
                    id: row.get(0)?,
                    ts: row.get(1)?,
                    specialty: row.get(2)?,
                    provider: row.get(3)?,
                    model: row.get(4)?,
                    status: row.get(5)?,
                    preview: row.get(6)?,
                })
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| internal(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn history_delete(&self, id: Option<i64>) -> ApiResult<i64> {
        let conn = self.lock()?;
        let deleted = match id {
            Some(id) => conn
                .execute("DELETE FROM history WHERE id=?1", params![id])
                .map_err(|e| internal(e.to_string()))?,
            None => conn
                .execute("DELETE FROM history", [])
                .map_err(|e| internal(e.to_string()))?,
        };
        Ok(deleted as i64)
    }

    /// 시험용: routing_log 행을 JSON 배열로 돌려준다(측정 완성 검증).
    #[cfg(test)]
    pub fn routing_rows_for_test(&self) -> Vec<serde_json::Value> {
        let conn = self.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT request_id, specialty, confidence, candidates_json, provider,
                        model, score, status, chosen_provider, success, http_status
                 FROM routing_log ORDER BY id",
            )
            .unwrap();
        stmt.query_map([], |row| {
            Ok(serde_json::json!({
                "request_id": row.get::<_, Option<String>>(0)?,
                "specialty": row.get::<_, String>(1)?,
                "confidence": row.get::<_, Option<f64>>(2)?,
                "candidates_json": row.get::<_, String>(3)?,
                "provider": row.get::<_, Option<String>>(4)?,
                "model": row.get::<_, Option<String>>(5)?,
                "score": row.get::<_, Option<f64>>(6)?,
                "status": row.get::<_, Option<String>>(7)?,
                "chosen_provider": row.get::<_, Option<String>>(8)?,
                "success": row.get::<_, i64>(9)?,
                "http_status": row.get::<_, Option<i64>>(10)?,
            }))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
    }

    /// 시험용: usage 기록 실패를 흉내 낸다(fail-closed 검증, I5).
    #[cfg(test)]
    pub fn break_usage_for_test(&self) {
        let conn = self.lock().unwrap();
        conn.execute_batch("DROP TABLE usage;").unwrap();
    }

    /// 시험용: history 기록 실패를 흉내 낸다(fail-closed 검증).
    #[cfg(test)]
    pub fn break_history_for_test(&self) {
        let conn = self.lock().unwrap();
        conn.execute_batch("DROP TABLE history;").unwrap();
    }

    /// 시험용: 상태전이(provider_state) 기록 실패를 흉내 낸다(fail-closed 검증).
    #[cfg(test)]
    pub fn break_provider_state_for_test(&self) {
        let conn = self.lock().unwrap();
        conn.execute_batch("DROP TABLE provider_state;").unwrap();
    }

    /// 시험용: provider_state UPDATE만 실패시킨다(키 보상 삭제 검증).
    #[cfg(test)]
    pub fn break_provider_state_update_for_test(&self) {
        let conn = self.lock().unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_provider_state_update
             BEFORE UPDATE ON provider_state
             BEGIN SELECT RAISE(ABORT, 'forced update failure'); END;",
        )
        .unwrap();
    }

    /// 시험·검증용: 본문이 실제로 저장됐는지 확인한다(IPC로는 내보내지 않는다).
    pub fn history_body(&self, id: i64) -> ApiResult<Option<String>> {
        let conn = self.lock()?;
        conn.query_row("SELECT body FROM history WHERE id=?1", params![id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| internal(e.to_string()))
        .map(|v| v.flatten())
    }
}
