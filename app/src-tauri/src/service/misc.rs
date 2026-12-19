//! 온보딩·평가·라우팅 통계·메모리·MCP·한도·기록·설정 IPC 로직.

use super::*;

impl AppState {
    pub fn load_mcp_state(&self, path: &std::path::Path) {
        // 로드 실패를 빈 상태로 위장하지 않는다(ES2): 경로·사유를
        // 보존한 실패 상태를 넣어 목록에서 오류로 드러나고, 파일이
        // 고쳐지면 다음 조회·변경에서 복구되게 한다.
        let loaded = match McpState::load(path) {
            Ok(loaded) => loaded,
            Err(e) => {
                crate::diag_log(&format!("PickZero MCP 상태 로딩 실패(오류 표시 유지): {e}"));
                McpState::load_failed(path, e)
            }
        };
        if let Ok(mut guard) = self.mcp_state.write() {
            *guard = loaded;
        }
    }
    pub fn onboarding_get(&self) -> ApiResult<Onboarding> {
        memory::onboarding_get(&self.db)
    }
    /// 지금 바로 호출할 수 있는 실제 연결이 하나라도 있는지
    /// (IY 결함1·EA2·EB2). 업체별 기준은 목록·후보와 같다:
    /// 후보 제외(excluded)가 하나라도 있으면 세지 않는다. 즉
    /// 꺼짐(disabled)·비용 가드 차단(guard_blocked)·매니페스트
    /// 폴백 차단(manifest_fallback)·차단(blocked에 해당하는 한도
    /// 0의 quota_exceeded)·쿨다운(cooldown)·한도 소진
    /// (quota_exceeded)·조건부 확인 대기(needs_confirm)만 있는
    /// 상태는 완료로 세지 않는다. 프론트 wizardUsableConnection의
    /// excluded_kind 검사와 같은 기준이다. 여기에 목록과 같은 키
    /// 스냅샷을 겹친다: 표시와 실제 키 끝자리가 일치하는 saved만
    /// 세고, 빈 키·불일치 키·표시만 남은 상태·읽기 실패는 세지
    /// 않는다. 키 없는 ollama 연결(표시만)은 세되, 그 자리에
    /// 실제 키가 끼어 있으면(mismatch) 세지 않고, 저장소를 읽지
    /// 못하면 로컬이어도 unknown이라 세지 않는다(EL2). 모의 모드
    /// 여부와 무관하게 실제 상태(mock=false 후보)로 판정한다.
    fn has_real_connection(&self) -> ApiResult<bool> {
        // EW2 결함5: 업체별 설정 락 안에서 DB 메타+키 판정을 한
        // 스냅샷으로 읽고 제외를 그 스냅샷 기준으로 재산정한다.
        // 종전 states_all+candidates+probe 3중 비원자 읽기를 없앤다.
        // 후보는 한도 차단(quota_blocked) 판정에만 쓴다. 격리·
        // 조건부·한도 차단 업체는 제외가 확정이라 probe를 건너뛴다.
        let now = now_unix();
        for candidate in self.candidates(false)? {
            let def = candidate.def;
            if candidate.quota_blocked || def.conditional || self.manifest_fallback_for(def) {
                continue;
            }
            let config_lock = self.provider_config_lock(def.id);
            let _config_guard = config_lock
                .lock()
                .map_err(|_| internal("업체 설정 잠금이 깨졌습니다. 앱을 다시 시작해 주세요."))?;
            let state = self.db.provider_state(def.id)?;
            let snapshot = super::provider_api::key_snapshot_of(
                def,
                state.last4.as_deref(),
                state.connected_flag,
                self.keys.probe(def.id),
            );
            let real = match snapshot.state {
                "saved" => snapshot.meta_connected,
                "none" => def.is_local() && state.connected_flag && state.last4.is_none(),
                _ => false,
            };
            if !real {
                continue;
            }
            let excluded =
                self.excluded_from_snapshot(def, &state, true, candidate.quota_blocked, now);
            if excluded.is_none() {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn onboarding_set(
        &self,
        done: Option<bool>,
        step: Option<i64>,
        provider: Option<String>,
    ) -> ApiResult<Onboarding> {
        // 연결 0개 완료 차단(IY 결함1): 실제 연결이 없으면 done=true를
        // 저장하지 않고, 완료 단계(4) 재개 저장도 연결 단계(3)로
        // 낮춘다. 건너뛰기는 완료가 아니므로 이 검사와 무관하다.
        let mut step = step;
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        if done == Some(true) || step.is_some_and(|s| s >= 4) {
            if !self.has_real_connection()? {
                if done == Some(true) {
                    return Err(invalid(
                        "지금 바로 호출할 수 있는 AI 연결이 확인되지 않아 안내 완료로 저장하지 않았습니다. 꺼짐·차단·쿨다운·한도 소진·조건부 확인 대기 상태만으로는 완료할 수 없으니, 호출 가능한 AI를 연결해 주세요.",
                    ));
                }
                step = Some(3);
            }
        }
        // provider 생략은 현재 선택 유지, 빈 문자열은 선택 해제다(AM2+BZ2).
        // 조회·병합·저장은 백엔드 패치 한 트랜잭션에서 수행해
        // 동시저장이 서로의 값을 덮지 않는다(CS2 결함6).
        let provider = match provider {
            None => None,
            Some(p) if p.is_empty() => Some(None),
            Some(p) => Some(Some(p)),
        };
        memory::onboarding_patch(
            &self.db,
            done,
            step,
            provider.as_ref().map(|p| p.as_deref()),
        )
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
            return Err(invalid("라우팅 통계 기간(days)은 1~400일이어야 합니다."));
        }
        // 기간 시작과 오늘 경계·생성 시각은 같은 순간에서 파생한다(BC2).
        let now = now_unix();
        let since = utc_day_start_unix_at(now).saturating_sub((days - 1) * 86_400);
        self.db.routing_stats_at(since, now)
    }

    /// 메모리 대화 세션 삭제(conversation_clear IPC). 새 대화 시작 시
    /// 화면이 옛 conversation_id로 호출해 맥락·고정을 백엔드에서도
    /// 지운다. id 생략·빈 값은 전부삭제인데, confirm_all=true 명시가
    /// 없으면 아무것도 지우지 않고 거부한다(CO2 fail-open 제거).
    /// 본문은 원래 DB에 없다.
    pub fn conversation_clear(
        &self,
        conversation_id: Option<&str>,
        confirm_all: bool,
    ) -> ApiResult<ConversationClearResult> {
        let conversation_id = validate_conversation_id(conversation_id)?;
        if conversation_id.is_none() && !confirm_all {
            return Err(invalid(
                "대화 전부삭제는 확인(confirm_all=true)이 필요합니다. 아무것도 지우지 않았습니다.",
            ));
        }
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        let cleared = self.sessions.clear(conversation_id.as_deref())? as i64;
        Ok(ConversationClearResult {
            cleared,
            conversation_id,
        })
    }
    pub fn memory_get(&self) -> ApiResult<MemoryView> {
        memory::memory_get(&self.db)
    }
    pub fn memory_correct(
        &self,
        from_code: &str,
        to_code: &str,
        once_key: Option<&str>,
    ) -> ApiResult<memory::Correction> {
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        memory::memory_correct_once(&self.db, from_code, to_code, once_key)
    }
    /// 선호 가중치 수동 성분 개별 해제(AR2+BW2). 학습 성분은 남는다.
    pub fn memory_preference_delete(
        &self,
        code: &str,
        confirm: bool,
    ) -> ApiResult<memory::PreferenceDeleteResult> {
        if !confirm {
            return Err(invalid(
                "선호 가중치 해제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.",
            ));
        }
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        memory::memory_preference_delete(&self.db, code)
    }
    /// 교정 기록 1건 삭제(fail-closed, AU2). id가 양의 정수가
    /// 아니면 거부한다. id 누락·null·NaN은 명령 인자 역직렬화
    /// 단계에서 이미 막히고, 전부삭제로 새는 경로는 없다.
    pub fn memory_delete(&self, id: i64, confirm: bool) -> ApiResult<serde_json::Value> {
        if !confirm {
            return Err(invalid(
                "교정 기록 삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.",
            ));
        }
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        Ok(serde_json::json!({"deleted": memory::memory_delete(&self.db, id)?}))
    }

    /// 분야 기억 전부삭제. confirm=true를 명시하지 않으면 아무것도
    /// 지우지 않고 거부한다(fail-closed).
    pub fn memory_clear(&self, confirm: bool) -> ApiResult<MemoryClearResult> {
        if !confirm {
            return Err(invalid(
                "분야 기억 전부삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.",
            ));
        }
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        memory::memory_clear(&self.db)
    }
    pub fn mcp_list(&self) -> ApiResult<Vec<McpEntryView>> {
        // 목록도 허용 변경과 같은 개발자 모드 UI 게이트를 적용한다(CZ5).
        self.require_developer_mode("MCP 목록")?;
        let guard = self
            .mcp_state
            .read()
            .map_err(|_| internal("MCP 상태 잠금 실패"))?;
        mcp::mcp_list(&guard)
    }
    pub fn mcp_set_allowed(&self, id: &str, allowed: bool) -> ApiResult<McpEntryView> {
        self.require_developer_mode("MCP 허용 변경")?;
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        let guard = self
            .mcp_state
            .read()
            .map_err(|_| internal("MCP 상태 잠금 실패"))?;
        mcp::mcp_set_allowed(&guard, id, allowed)
    }

    pub fn quota_get(&self) -> ApiResult<Vec<QuotaView>> {
        let mock = self.mock_active()?;
        // 후보 판정·사용량 집계·쿨다운 표시는 같은 순간 기준이다(BC2).
        let now = now_unix();
        let (candidates, usage_sums) = self.candidates_at(mock, now, true)?;
        // 사용량 집계는 전 업체 쿼리 1회, 건강 상태는 후보 스냅샷을
        // 써서 업체별 재조회를 없앤다(BA2).
        let usages = Self::usage_map_from(&candidates, &usage_sums);
        let mut out = Vec::new();
        for candidate in candidates {
            let limits = candidate.limits;
            let usage = usages.get(candidate.def.id).copied().unwrap_or_default();
            let (rpd_limit, rpd_limit_is_self_cap) =
                self.effective_rpd_limit(candidate.def, &limits);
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
            let (monthly_tokens_limit, monthly_tokens_used) =
                pair(limits.monthly_tokens, usage.monthly_tokens_used);
            let (cumulative_tokens_limit, cumulative_tokens_used) =
                pair(limits.cumulative_tokens, usage.cumulative_tokens_used);
            let origins = self.limit_origins(candidate.def, &limits);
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
                || at_least_80(usage.monthly_tokens_used, limits.monthly_tokens)
                || at_least_80(usage.cumulative_tokens_used, limits.cumulative_tokens);
            out.push(QuotaView {
                provider: candidate.def.id.to_string(),
                name: candidate.def.name.to_string(),
                today_count: candidate.today_count,
                rpd_limit,
                rpd_used: i64::try_from(usage.rpd_used).unwrap_or(i64::MAX),
                rpd_limit_is_self_cap,
                local: candidate.def.is_local(),
                conditional: candidate.def.conditional,
                warnings: self.warnings_for(candidate.def),
                percent,
                disabled_reason: candidate.disabled_reason.clone(),
                cooldown_until: Self::active_cooldown_at(candidate.cooldown_until.clone(), now),
                reset_note: candidate.def.reset_note.to_string(),
                reset_kind: candidate.reset_kind.as_str().to_string(),
                next_reset_at: quota::next_reset_at(candidate.reset_kind, now),
                rpm_limit,
                rpm_used,
                tpm_limit,
                tpm_used,
                monthly_limit,
                monthly_used,
                tpd_limit,
                tpd_used,
                neurons_limit: limits.neurons_per_day.and_then(|v| i64::try_from(v).ok()),
                monthly_tokens_limit,
                monthly_tokens_used,
                cumulative_tokens_limit,
                cumulative_tokens_used,
                rpd_limit_origin: origins[0].clone(),
                rpm_limit_origin: origins[1].clone(),
                tpm_limit_origin: origins[2].clone(),
                tpd_limit_origin: origins[3].clone(),
                monthly_limit_origin: origins[4].clone(),
                monthly_tokens_limit_origin: origins[5].clone(),
                cumulative_tokens_limit_origin: origins[6].clone(),
                neurons_limit_origin: origins[7].clone(),
                limit_note: Self::limit_note(candidate.def),
                manifest_warning: self.manifest_warning_for(candidate.def.id),
                manifest_notice: self.manifest_notice_for(candidate.def.id),
                warning,
            });
        }
        Ok(out)
    }

    /// 최근 200건 목록과 총건수를 한 번의 잠금으로 읽은 스냅샷.
    /// 따로 조회하면 그 사이에 기록이 바뀌어 목록·총건수·삭제 확인
    /// 건수가 서로 어긋날 수 있다.
    pub fn history_snapshot(&self) -> ApiResult<HistorySnapshot> {
        self.db.history_snapshot(200)
    }

    /// 기록 1건 삭제(fail-closed). id가 양의 정수가 아니면 거부한다.
    /// id 누락·null·NaN은 명령 인자 역직렬화 단계에서 이미 막히고,
    /// 전부삭제로 새는 경로는 없다.
    pub fn history_delete_one(&self, id: i64, confirm: bool) -> ApiResult<DeleteHistoryResult> {
        if !confirm {
            return Err(invalid(
                "기록 삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.",
            ));
        }
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        Ok(DeleteHistoryResult {
            deleted: self.db.history_delete_one(id)?,
        })
    }

    /// 기록 전부삭제. confirm=true를 명시하지 않으면 아무것도 지우지
    /// 않고 거부한다(fail-closed).
    pub fn history_clear(&self, confirm: bool) -> ApiResult<DeleteHistoryResult> {
        if !confirm {
            return Err(invalid(
                "기록 전부삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.",
            ));
        }
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        Ok(DeleteHistoryResult {
            deleted: self.db.history_clear()?,
        })
    }

    /// 기록 전부삭제(ER2 결함9): 확인 건수·최대 id가 현재와 다르면
    /// 아무것도 지우지 않는다.
    pub fn history_clear_expected(
        &self,
        confirm: bool,
        expected_total: i64,
        expected_max_id: i64,
    ) -> ApiResult<DeleteHistoryResult> {
        if !confirm {
            return Err(invalid(
                "기록 전부삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.",
            ));
        }
        let _write_gate = self.begin_write_op()?;
        Ok(DeleteHistoryResult {
            deleted: self
                .db
                .history_clear_expected(expected_total, expected_max_id)?,
        })
    }

    pub fn settings_get(&self) -> ApiResult<Settings> {
        // 읽기 공유 락(BE2): 저장 중인 묶음의 중간 조합을 보지 않는다.
        let _settings_guard = self
            .settings_lock
            .read()
            .map_err(|_| internal("설정 잠금이 깨졌습니다. 앱을 다시 시작해 주세요."))?;
        self.settings_get_locked()
    }

    /// 설정 락을 이미 잡은 상태에서의 읽기(settings_set 반환용).
    fn settings_get_locked(&self) -> ApiResult<Settings> {
        let mut settings = self.db.settings()?;
        // 옛 DB의 developer_mode=0,mock_mode=1 조합은 꺼진 것으로
        // 보여준다(mock_active와 같은 판정).
        if !settings.developer_mode {
            settings.mock_mode = false;
        }
        Ok(settings)
    }

    pub fn settings_set(
        &self,
        theme: Option<&str>,
        save_body: Option<bool>,
        mock_mode: Option<bool>,
        privacy_first: Option<bool>,
        developer_mode: Option<bool>,
    ) -> ApiResult<Settings> {
        // 비리스 쓰기 게이트(EN2 N1): 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        // 설정 묶음을 직렬화한다(쓰기 배타 락, BE2). 동시 호출이
        // 서로의 중간 상태를 읽어 개발자 모드 꺼짐+모의 켜짐 조합을
        // 남기지 않게 하고, 실제 저장은 단일 트랜잭션으로 묶어
        // 부분 반영·읽기 중간 조합을 막는다.
        let _settings_guard = self
            .settings_lock
            .write()
            .map_err(|_| internal("설정 잠금이 깨졌습니다. 앱을 다시 시작해 주세요."))?;
        if let Some(theme) = theme {
            if !matches!(theme, "system" | "light" | "dark") {
                return Err(invalid(
                    "모르는 테마입니다. system/light/dark 중 하나를 골라 주세요.",
                ));
            }
        }
        // 개발자 모드 UI 게이트: mock_mode 설정은 (이번 호출에서
        // 개발자 모드를 함께 켜는 경우를 빼고) 개발자 모드가 꺼져
        // 있으면 거부한다. 개발자 모드 자체를 같은 IPC로 켤 수
        // 있으므로 보안 경계가 아니라 실수 방지용 표시 게이트다(AU2).
        let current = self.db.settings()?;
        let effective_developer = developer_mode.unwrap_or(current.developer_mode);
        if mock_mode.is_some() && !effective_developer {
            return Err(err(
                "DEVELOPER_MODE_REQUIRED",
                "모의 모드 설정은 개발자 모드에서만 바꿀 수 있습니다. 설정에서 개발자 모드를 먼저 켜 주세요.",
            ));
        }
        // 적용할 키를 모아 한 트랜잭션으로 저장한다. 같은 키가 여러
        // 번 오면 뒤 값이 이긴다(아래 mock_mode 강제 끄기가 마지막).
        let mut updates: Vec<(&str, &str)> = Vec::new();
        if let Some(theme) = theme {
            updates.push(("theme", theme));
        }
        if let Some(v) = save_body {
            updates.push(("save_body", if v { "1" } else { "0" }));
        }
        if let Some(v) = mock_mode {
            updates.push(("mock_mode", if v { "1" } else { "0" }));
        }
        if let Some(v) = privacy_first {
            updates.push(("privacy_first", if v { "1" } else { "0" }));
        }
        if !current.developer_mode && current.mock_mode && mock_mode.is_none() {
            // 옛 DB의 어긋난 조합은 개발자 모드를 켜는 순간 되살아나지
            // 않게 먼저 지운다(이번 호출에서 모의를 명시한 경우 제외).
            updates.push(("mock_mode", "0"));
        }
        if let Some(v) = developer_mode {
            updates.push(("developer_mode", if v { "1" } else { "0" }));
        }
        if !effective_developer {
            // 개발자 모드가 꺼진 상태에서는 저장된 모의 모드도 항상
            // 꺼서, 꺼진 뒤에도 모의 답변이 실제처럼 나가는 상태와
            // 옛 DB의 어긋난 조합을 남기지 않는다.
            // (FREEAIHUB_MOCK 환경변수도 릴리스에서는 개발자
            // 모드가 꺼지면 함께 무효가 된다: mock_active 참조.)
            updates.push(("mock_mode", "0"));
        }
        self.db.set_settings_batch(&updates)?;
        self.settings_get_locked()
    }
}
