//! 온보딩·평가·라우팅 통계·메모리·MCP·한도·기록·설정 IPC 로직.

use super::*;

impl AppState {
    pub fn load_mcp_state(&self, path: &std::path::Path) {
        match McpState::load(path) {
            Ok(loaded) => {
                if let Ok(mut guard) = self.mcp_state.lock() {
                    *guard = loaded;
                }
            }
            Err(e) => eprintln!("FreeAIHub MCP 상태 로딩 실패(기본 차단 유지): {e}"),
        }
    }
    pub fn onboarding_get(&self) -> ApiResult<Onboarding> {
        memory::onboarding_get(&self.db)
    }
    pub fn onboarding_set(&self, done: Option<bool>, step: Option<i64>) -> ApiResult<Onboarding> {
        let cur = memory::onboarding_get(&self.db)?;
        memory::onboarding_set(&self.db, done.unwrap_or(cur.done), step.unwrap_or(cur.step))
    }
    pub fn eval_run(&self) -> ApiResult<crate::eval::EvalReport> {
        self.require_developer_mode("분류 정확도 평가")?;
        Ok(crate::eval::run_eval())
    }

    /// 라우팅 측정 집계(routing_stats IPC). 개발자 모드 전용이다.
    /// days는 오늘 포함 최근 며칠(1~400, 기본 7)이며, 하루 질문 수는
    /// by_day.questions·questions_today로 본다.
    pub fn routing_stats(&self, days: Option<i64>) -> ApiResult<RoutingStats> {
        self.require_developer_mode("라우팅 통계")?;
        let days = days.unwrap_or(7);
        if !(1..=400).contains(&days) {
            return Err(invalid(format!(
                "라우팅 통계 기간(days)은 1~400일이어야 합니다: {days}"
            )));
        }
        let since = utc_day_start_unix().saturating_sub((days - 1) * 86_400);
        self.db.routing_stats(since)
    }

    /// 메모리 대화 세션 삭제(conversation_clear IPC). 새 대화 시작 시
    /// 화면이 옛 conversation_id로 호출해 맥락·고정을 백엔드에서도
    /// 지운다. id를 생략하면 전부 지운다. 본문은 원래 DB에 없다.
    pub fn conversation_clear(
        &self,
        conversation_id: Option<&str>,
    ) -> ApiResult<ConversationClearResult> {
        let conversation_id = validate_conversation_id(conversation_id)?;
        let cleared = self.sessions.clear(conversation_id.as_deref())? as i64;
        Ok(ConversationClearResult {
            cleared,
            conversation_id,
        })
    }
    pub fn memory_get(&self) -> ApiResult<MemoryView> {
        memory::memory_get(&self.db)
    }
    pub fn memory_correct(&self, from_code: &str, to_code: &str) -> ApiResult<memory::Correction> {
        memory::memory_correct(&self.db, from_code, to_code)
    }
    pub fn memory_delete(&self, id: Option<i64>) -> ApiResult<serde_json::Value> {
        match id {
            Some(id) => Ok(serde_json::json!({"deleted": memory::memory_delete(&self.db, id)?})),
            None => {
                let r = memory::memory_clear(&self.db)?;
                Ok(serde_json::json!({"deleted": r.deleted_corrections}))
            }
        }
    }
    pub fn memory_clear(&self) -> ApiResult<MemoryClearResult> {
        memory::memory_clear(&self.db)
    }
    pub fn mcp_list(&self) -> ApiResult<Vec<McpEntryView>> {
        let guard = self
            .mcp_state
            .lock()
            .map_err(|_| internal("MCP 상태 잠금 실패"))?;
        mcp::mcp_list(&guard)
    }
    pub fn mcp_set_allowed(&self, id: &str, allowed: bool) -> ApiResult<McpEntryView> {
        self.require_developer_mode("MCP 허용 변경")?;
        let guard = self
            .mcp_state
            .lock()
            .map_err(|_| internal("MCP 상태 잠금 실패"))?;
        mcp::mcp_set_allowed(&guard, id, allowed)
    }

    pub fn quota_get(&self) -> ApiResult<Vec<QuotaView>> {
        let mock = self.mock_active()?;
        let month_start = utc_month_start_unix();
        let mut out = Vec::new();
        for candidate in self.candidates(mock)? {
            let state = self.db.provider_state(candidate.def.id)?;
            let limits = candidate.limits;
            // 기록을 읽지 못하면 0으로 위장하지 않고 오류로 돌려준다.
            // 월초에는 지난달 말 이벤트가 rpm/tpm 60초 창에 들어가므로
            // 조회 시작을 min(월 시작, now-60초)까지 앞당긴다(태평양 업체는 하루 더).
            let since = usage_since_unix(
                now_unix(),
                month_start,
                utc_day_start_unix(),
                candidate.reset_pacific,
            );
            let events = self.db.usage_events(candidate.def.id, since)?;
            let usage =
                chat::summarize_usage(&events, candidate.today_count, candidate.reset_pacific);
            let rpd_limit = limits
                .rpd
                .and_then(|v| i64::try_from(v).ok())
                .or(candidate.def.rpd_limit);
            // percent와 warning은 같은 기준(현재 사용량/한도)으로 판정한다.
            let percent = rpd_limit.and_then(|limit| {
                if limit > 0 {
                    Some(((usage.rpd_used as f64 / limit as f64) * 1000.0).floor() / 10.0)
                } else {
                    None
                }
            });
            // 한도를 모르는 항목은 used도 null(정보 없음)로 둔다.
            let pair = |limit: Option<u64>, used: u64| -> (Option<i64>, Option<i64>) {
                match limit {
                    Some(limit) => (i64::try_from(limit).ok(), i64::try_from(used).ok()),
                    None => (None, None),
                }
            };
            let (rpm_limit, rpm_used) = pair(limits.rpm, usage.rpm_used);
            let (tpm_limit, tpm_used) = pair(limits.tpm, usage.tpm_used);
            let (tpd_limit, tpd_used) = pair(limits.tpd, usage.tpd_used);
            let (monthly_limit, monthly_used) =
                pair(limits.monthly_requests, usage.monthly_requests_used);
            let at_least_80 = |used: u64, limit: Option<u64>| -> bool {
                limit
                    .map(|limit| limit > 0 && used.saturating_mul(5) >= limit.saturating_mul(4))
                    .unwrap_or(false)
            };
            let warning = at_least_80(usage.rpd_used, limits.rpd)
                || at_least_80(usage.rpm_used, limits.rpm)
                || at_least_80(usage.tpm_used, limits.tpm)
                || at_least_80(usage.tpd_used, limits.tpd)
                || at_least_80(usage.monthly_requests_used, limits.monthly_requests)
                || at_least_80(usage.monthly_tokens_used, limits.monthly_tokens);
            out.push(QuotaView {
                provider: candidate.def.id.to_string(),
                name: candidate.def.name.to_string(),
                today_count: candidate.today_count,
                rpd_limit,
                percent,
                disabled_reason: state.disabled_reason,
                cooldown_until: state.cooldown_until,
                reset_note: candidate.def.reset_note.to_string(),
                rpm_limit,
                rpm_used,
                tpm_limit,
                tpm_used,
                monthly_limit,
                monthly_used,
                tpd_limit,
                tpd_used,
                neurons_limit: limits.neurons_per_day.and_then(|v| i64::try_from(v).ok()),
                limit_note: Self::limit_note(candidate.def),
                manifest_warning: self.manifest_warning.clone(),
                warning,
            });
        }
        Ok(out)
    }

    pub fn history_list(&self) -> ApiResult<Vec<HistoryView>> {
        self.db.history_list(200)
    }

    pub fn history_delete(&self, id: Option<i64>) -> ApiResult<DeleteHistoryResult> {
        Ok(DeleteHistoryResult {
            deleted: self.db.history_delete(id)?,
        })
    }

    pub fn settings_get(&self) -> ApiResult<Settings> {
        self.db.settings()
    }

    pub fn settings_set(
        &self,
        theme: Option<&str>,
        save_body: Option<bool>,
        mock_mode: Option<bool>,
        privacy_first: Option<bool>,
        developer_mode: Option<bool>,
    ) -> ApiResult<Settings> {
        if let Some(theme) = theme {
            if !matches!(theme, "system" | "light" | "dark") {
                return Err(invalid(format!(
                    "모르는 테마입니다: {theme} (system/light/dark)"
                )));
            }
        }
        // 백엔드 개발자 모드 게이트: mock_mode 설정은 (이번 호출에서
        // 개발자 모드를 함께 켜는 경우를 빼고) 개발자 모드가 꺼져
        // 있으면 거부한다. 화면 숨김 우회(IPC 직접 호출) 방지.
        let current = self.db.settings()?;
        let effective_developer = developer_mode.unwrap_or(current.developer_mode);
        if mock_mode.is_some() && !effective_developer {
            return Err(err(
                "DEVELOPER_MODE_REQUIRED",
                "모의 모드 설정은 개발자 모드에서만 바꿀 수 있습니다. 설정에서 개발자 모드를 먼저 켜 주세요.",
            ));
        }
        if let Some(theme) = theme {
            self.db.set_setting("theme", theme)?;
        }
        if let Some(v) = save_body {
            self.db
                .set_setting("save_body", if v { "1" } else { "0" })?;
        }
        if let Some(v) = mock_mode {
            self.db
                .set_setting("mock_mode", if v { "1" } else { "0" })?;
        }
        if let Some(v) = privacy_first {
            self.db
                .set_setting("privacy_first", if v { "1" } else { "0" })?;
        }
        if let Some(v) = developer_mode {
            self.db
                .set_setting("developer_mode", if v { "1" } else { "0" })?;
            if !v {
                // 개발자 모드를 끄면 모의 모드도 함께 꺼서, 꺼진 뒤에도
                // 모의 답변이 실제처럼 나가는 상태를 남기지 않는다.
                // (FREEAIHUB_MOCK 환경변수도 릴리스에서는 개발자
                // 모드가 꺼지면 함께 무효가 된다: mock_active 참조.)
                self.db.set_setting("mock_mode", "0")?;
            }
        }
        self.db.settings()
    }
}
