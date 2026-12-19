//! history 기록·목록·삭제와 시험용 파손 헬퍼.

use super::*;

impl Db {
    // ---- history ----

    /// history 1건 삽입. 본문(body)은 성공 행에만 저장한다.
    /// 실패 시도(전환·취소·빈 답변 포함)마다 질문 본문을 복제해 남기면
    /// 같은 질문이 시도 수만큼 쌓이므로, 호출 쪽이 본문을 넘겨도
    /// status가 "success"가 아니면 여기서 버린다(저장 층 불변식).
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
        let body = if status == "success" { body } else { None };
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO history(ts, specialty, provider, model, status, preview, body)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![now_iso(), specialty, provider, model, status, preview, body],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(Self::inserted_id(&conn, "history"))
    }

    fn check_history_limit(limit: i64) -> ApiResult<()> {
        // SQLite LIMIT 음수는 무제한이라, 범위 밖 값은 기존 오류 규약대로
        // INVALID_INPUT으로 거부한다(조용히 clamp하지 않는다).
        if !(1..=1000).contains(&limit) {
            return Err(invalid(format!(
                "기록 조회 개수는 1~1000 사이여야 합니다: {limit}"
            )));
        }
        Ok(())
    }

    fn history_list_conn(conn: &Connection, limit: i64) -> ApiResult<Vec<HistoryView>> {
        // 중복 id가 남아 있어도 결정적 순서(EX2 결함6).
        let tiebreak = if Self::table_has_rowid(conn, "history") {
            ", rowid DESC"
        } else {
            ""
        };
        let mut stmt = conn
            .prepare(&format!(
                "SELECT id, ts, specialty, provider, model, status, preview
                 FROM history ORDER BY id DESC{tiebreak} LIMIT ?1"
            ))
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

    #[cfg(test)]
    pub fn history_list(&self, limit: i64) -> ApiResult<Vec<HistoryView>> {
        Self::check_history_limit(limit)?;
        let conn = self.lock()?;
        Self::history_list_conn(&conn, limit)
    }

    /// 최근 목록(limit건)과 총건수를 한 번의 잠금 안에서 함께 읽는다.
    /// 따로 조회하면 그 사이에 기록이 늘거나 지워져 목록과 총건수가
    /// 서로 다른 시점을 가리킬 수 있다(전부삭제 확인 건수 오차 등).
    pub fn history_snapshot(&self, limit: i64) -> ApiResult<HistorySnapshot> {
        Self::check_history_limit(limit)?;
        let conn = self.lock()?;
        let total: i64 = conn
            .query_row("SELECT COUNT(*) FROM history", [], |row| row.get(0))
            .map_err(|e| internal(e.to_string()))?;
        let items = Self::history_list_conn(&conn, limit)?;
        Ok(HistorySnapshot { items, total })
    }

    /// history 총건수(내부·시험용). IPC로는 history_snapshot의 total로만
    /// 나간다(목록과 같은 잠금 안에서 읽어야 서로 어긋나지 않는다).
    #[cfg(test)]
    pub fn history_count(&self) -> ApiResult<i64> {
        let conn = self.lock()?;
        conn.query_row("SELECT COUNT(*) FROM history", [], |row| row.get(0))
            .map_err(|e| internal(e.to_string()))
    }

    /// 기록 1건만 지운다(fail-closed). id가 양의 정수가 아니면 아무것도
    /// 지우지 않고 INVALID_INPUT으로 거부한다. 예전 history_delete(Option)는
    /// id 누락·null·NaN이 None으로 들어오면 전부삭제로 새는 fail-open이라
    /// 단일삭제와 전부삭제를 명령부터 분리했다.
    pub fn history_delete_one(&self, id: i64) -> ApiResult<i64> {
        if id <= 0 {
            return Err(invalid(
                "삭제할 기록 id가 올바르지 않습니다. 목록을 새로 불러와 주세요.",
            ));
        }
        let conn = self.lock()?;
        let deleted = conn
            .execute("DELETE FROM history WHERE id=?1", params![id])
            .map_err(|e| internal(e.to_string()))?;
        // 단건삭제도 전부삭제와 같은 정책(CT2): secure_delete로 본문
        // 페이지를 0으로 덮는 것만으로는 삭제 전 페이지가 WAL에 남을 수
        // 있어, 실제로 지워진 경우 WAL truncate 체크포인트까지 한다.
        // 체크포인트 실패는 삭제 성공 보고를 바꾸지 않는다(로그만).
        if deleted > 0 {
            Self::wal_checkpoint_truncate_conn(&conn, "기록 단건삭제");
        }
        Ok(deleted as i64)
    }

    /// 기록 전부삭제. 단일삭제와 분리된 전용 경로로만 호출한다
    /// (명령 층에서 명시 확인 플래그를 함께 요구한다).
    pub fn history_clear(&self) -> ApiResult<i64> {
        let conn = self.lock()?;
        let deleted = conn
            .execute("DELETE FROM history", [])
            .map_err(|e| internal(e.to_string()))?;
        // 전부삭제 뒤에는 WAL에 남은 삭제 전 본문 페이지까지 비운다.
        // 체크포인트 실패는 삭제 성공 보고를 바꾸지 않는다(로그만).
        Self::wal_checkpoint_truncate_conn(&conn, "기록 전부삭제");
        Ok(deleted as i64)
    }

    /// 기록 전부삭제(ER2 결함9): 확인한 총건수·최대 id와 현재 값이
    /// 다르면 아무것도 지우지 않고 거부한다. 확인 뒤 새로 생긴 기록까지
    /// 지우는 경합을 같은 잠금 안에서 막는다.
    pub fn history_clear_expected(
        &self,
        expected_total: i64,
        expected_max_id: i64,
    ) -> ApiResult<i64> {
        if expected_total < 0 || expected_max_id < 0 {
            return Err(invalid(
                "삭제할 기록 수가 올바르지 않습니다. 목록을 새로 불러와 주세요.",
            ));
        }
        let conn = self.lock()?;
        let (total, max_id): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*),
                        COALESCE(MAX(CASE WHEN typeof(id)='integer' THEN id END), 0)
                 FROM history",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| internal(e.to_string()))?;
        if total != expected_total || max_id != expected_max_id {
            return Err(invalid(format!(
                "확인한 기록 수와 달라 아무것도 지우지 않았습니다(확인 {expected_total}개, 현재 {total}개). 목록을 새로 불러와 다시 확인해 주세요."
            )));
        }
        let deleted = conn
            .execute("DELETE FROM history", [])
            .map_err(|e| internal(e.to_string()))?;
        Self::wal_checkpoint_truncate_conn(&conn, "기록 전부삭제");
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
    #[cfg(test)]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_list_limit_boundaries() {
        let db = Db::open_in_memory().unwrap();
        for _ in 0..3 {
            db.history_insert("general", "groq", "m", "success", "p", None)
                .unwrap();
        }
        // 경계 안: 1과 1000은 허용되고 개수만큼만 돌려준다.
        assert_eq!(db.history_list(1).unwrap().len(), 1);
        assert_eq!(db.history_list(1000).unwrap().len(), 3);
        // 경계 밖: 0·음수(무제한으로 새는 값)·1001은 INVALID_INPUT.
        for limit in [0, -1, i64::MIN, 1001, i64::MAX] {
            let err = db.history_list(limit).unwrap_err();
            assert!(err.starts_with("INVALID_INPUT:"), "limit={limit} err={err}");
        }
    }

    #[test]
    fn history_clear_expected_refuses_when_changed() {
        // ER2 결함9: 확인 뒤 기록이 늘면 아무것도 지우지 않는다.
        let db = Db::open_in_memory().unwrap();
        let id1 = db
            .history_insert("general", "groq", "m", "success", "p", None)
            .unwrap();
        let err = db.history_clear_expected(1, id1 + 1).unwrap_err();
        assert!(err.contains("확인한 기록 수와 달라"), "{err}");
        assert_eq!(db.history_count().unwrap(), 1);
        let id2 = db
            .history_insert("general", "groq", "m", "success", "p", None)
            .unwrap();
        // 총건수만 맞고 최대 id가 다르면(삭제+추가 경합) 거부한다.
        assert!(db.history_clear_expected(2, id1).is_err());
        assert_eq!(db.history_count().unwrap(), 2);
        assert_eq!(db.history_clear_expected(2, id2).unwrap(), 2);
        assert_eq!(db.history_count().unwrap(), 0);
    }

    #[test]
    fn failed_history_rows_never_store_body() {
        let db = Db::open_in_memory().unwrap();
        // 실패 행: 본문을 넘겨도 저장하지 않는다(질문 복제 제거).
        let failed = db
            .history_insert("general", "groq", "m", "failed", "p", Some("질문 본문"))
            .unwrap();
        assert_eq!(db.history_body(failed).unwrap(), None);
        // 성공 행만 기존 규칙(save_body면 본문 저장)을 유지한다.
        let ok = db
            .history_insert(
                "general",
                "groq",
                "m",
                "success",
                "p",
                Some("질문\n---\n답변"),
            )
            .unwrap();
        assert_eq!(
            db.history_body(ok).unwrap().as_deref(),
            Some("질문\n---\n답변")
        );
        let ok_no_body = db
            .history_insert("general", "groq", "m", "success", "p", None)
            .unwrap();
        assert_eq!(db.history_body(ok_no_body).unwrap(), None);
    }

    #[test]
    fn history_count_counts_all_rows() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.history_count().unwrap(), 0);
        for status in ["success", "failed", "success"] {
            db.history_insert("general", "groq", "m", status, "p", None)
                .unwrap();
        }
        assert_eq!(db.history_count().unwrap(), 3);
        assert_eq!(db.history_list(1).unwrap().len(), 1, "목록 상한과 분리");
        // 스냅샷: 목록 상한과 총건수가 같은 조회에서 함께 온다.
        let snap = db.history_snapshot(1).unwrap();
        assert_eq!(snap.items.len(), 1);
        assert_eq!(snap.total, 3);
        assert_eq!(db.history_clear().unwrap(), 3);
        assert_eq!(db.history_count().unwrap(), 0);
    }

    #[test]
    fn history_delete_one_is_fail_closed() {
        // 잘못된 id(0·음수)는 전부삭제로 새지 않고 아무것도 지우지 않는다.
        let db = Db::open_in_memory().unwrap();
        let mut ids = Vec::new();
        for _ in 0..3 {
            ids.push(
                db.history_insert("general", "groq", "m", "success", "p", None)
                    .unwrap(),
            );
        }
        for bad in [0, -1, i64::MIN] {
            let err = db.history_delete_one(bad).unwrap_err();
            assert!(err.starts_with("INVALID_INPUT:"), "id={bad} err={err}");
            assert_eq!(db.history_count().unwrap(), 3, "id={bad}에서 삭제 발생");
        }
        // 정상 id는 그 1건만 지우고, 없는 id는 0건으로 보고한다.
        assert_eq!(db.history_delete_one(ids[0]).unwrap(), 1);
        assert_eq!(db.history_count().unwrap(), 2);
        assert_eq!(db.history_delete_one(ids[0]).unwrap(), 0);
        assert_eq!(db.history_delete_one(i64::MAX).unwrap(), 0);
        assert_eq!(db.history_count().unwrap(), 2);
    }
}
