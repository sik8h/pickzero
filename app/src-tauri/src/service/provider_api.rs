//! 업체 목록·키 등록/삭제·Ollama 감지·업체 테스트 IPC 로직.

use super::ollama::{detect_ollama_at, OLLAMA_DETECT_BASE};
use super::*;

impl AppState {
    pub fn provider_list(&self) -> ApiResult<Vec<ProviderView>> {
        let mock = self.mock_active()?;
        let mut out = Vec::new();
        for candidate in self.candidates(mock)? {
            let state = self.db.provider_state(candidate.def.id)?;
            out.push(ProviderView {
                id: candidate.def.id.to_string(),
                name: candidate.def.name.to_string(),
                note: candidate.def.note.to_string(),
                key_url: candidate.def.key_url.to_string(),
                base_url: candidate.base_url.clone(),
                model: candidate.model.clone(),
                connected: candidate.connected,
                last4: state.last4,
                conditional: candidate.def.conditional,
                local: candidate.def.local,
                disabled_reason: state.disabled_reason,
                cooldown_until: state.cooldown_until,
                today_count: candidate.today_count,
                rpd_limit: candidate.def.rpd_limit,
                warnings: match self.manifest_for(candidate.def) {
                    Some(m) => manifest::warnings(m),
                    // 매니페스트 폴백(빈 목록·검증 실패)에서도 자동 과금
                    // 위험 경고는 사라지지 않는다. 로컬(ollama)도 클라우드
                    // 모델 과금 경로가 있어 경고를 유지하고, 결제수단 필수
                    // 업체(cerebras)는 그 경고도 유지한다.
                    None if candidate.def.local => vec!["auto-charge-risk".to_string()],
                    None if candidate.def.id == "cerebras" => vec![
                        "payment-method-required".to_string(),
                        "auto-charge-risk".to_string(),
                    ],
                    None => vec!["auto-charge-risk".to_string()],
                },
            });
        }
        Ok(out)
    }

    /// 키 저장. 로컬(ollama)을 제외한 업체는 결제 확인(billing_confirm)이
    /// 없으면 저장 자체를 막는다. 화면 체크박스를 우회해 IPC를 직접 불러도
    /// 강제되도록 백엔드에서 검사한다. 확인 내용은 둘 중 하나다:
    /// ① 계정에 결제수단이 등록돼 있지 않음, 또는 ② 결제수단이 있거나
    /// 업체가 결제수단을 요구해(Cerebras 등) 과금 상한·알림을 설정함.
    /// 이 프로그램은 계정 결제 상태를 알 수 없으므로 확인 없이는
    /// 키를 받지 않는다.
    pub fn provider_set_key(
        &self,
        provider: &str,
        key: &str,
        base_url: Option<&str>,
        model: Option<&str>,
        billing_confirm: bool,
    ) -> ApiResult<SetKeyResult> {
        let def = Self::def(provider)?;
        if !def.local && !billing_confirm {
            return Err(err(
                "BILLING_CONFIRM_REQUIRED",
                format!(
                    "{} 키를 저장하지 않았습니다. 업체 화면에서 결제수단이 등록돼 있지 않음을 확인했거나, 결제수단이 있거나 업체가 결제수단을 요구하는 경우 과금 상한·알림을 설정했음을 확인(billing_confirm)해야 저장할 수 있습니다. 이 프로그램은 계정 결제 상태를 알 수 없습니다.",
                    def.name
                ),
            ));
        }
        let key = key.trim();
        let state = self.db.provider_state(def.id)?;
        let base = base_url
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .or(state.base_url)
            .unwrap_or_else(|| def.base_url.to_string());
        let model = model
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .or(state.model)
            .unwrap_or_else(|| def.model.to_string());
        if base.is_empty() || model.is_empty() {
            return Err(invalid(format!(
                "{}은(는) API 주소와 모델명을 함께 입력해야 합니다.",
                def.name
            )));
        }
        guard::check_base_url(def, &base)?;
        // 유료 모델명은 저장 시점에 막아 실수를 조기에 알린다(조건부 확인은 호출 시점).
        guard::check_model(def, &base, &model)?;
        if key.is_empty() {
            if !def.local {
                return Err(invalid(format!("{}의 API 키가 비어 있습니다.", def.name)));
            }
            // ollama는 키 선택: 옛 키가 남아 전송되지 않게 먼저 삭제한다.
            self.keys.delete(def.id)?;
            if let Err(e) = self.db.save_key_meta(def.id, &base, &model, None, true) {
                return Err(internal(format!(
                    "연결 정보 저장에 실패했습니다. 옛 키는 이미 삭제됐으니 다시 저장해 주세요. ({e})"
                )));
            }
            return Ok(SetKeyResult {
                connected: true,
                last4: None,
            });
        }
        self.keys.set(def.id, key)?;
        let last = last4(key);
        if let Err(e) = self
            .db
            .save_key_meta(def.id, &base, &model, last.as_deref(), false)
        {
            // 메타 저장 실패 시 방금 넣은 키를 보상 삭제한다(fail-closed:
            // 화면은 미연결인데 키만 남아 전송되는 상태 방지).
            return Err(match self.keys.delete(def.id) {
                Ok(()) => internal(format!(
                    "연결 정보 저장에 실패해 방금 입력한 키를 삭제했습니다. 다시 저장해 주세요. ({e})"
                )),
                Err(delete_err) => internal(format!(
                    "연결 정보 저장에 실패했고 키 보상 삭제도 실패했습니다. 연결 해제를 눌러 키를 지워 주세요. ({e} / {delete_err})"
                )),
            });
        }
        Ok(SetKeyResult {
            connected: true,
            last4: last,
        })
    }

    pub fn provider_delete_key(&self, provider: &str) -> ApiResult<DeleteKeyResult> {
        let def = Self::def(provider)?;
        self.keys.delete(def.id)?;
        self.db.clear_key_meta(def.id)?;
        Ok(DeleteKeyResult { connected: false })
    }

    /// 내 PC Ollama 자동 감지(0.5.2). 127.0.0.1:11434의 /api/tags만 조회하고
    /// 외부 서버로는 호출하지 않는다. 실패해도 Err가 아니라 running:false로
    /// 돌려줘 화면이 설치·실행 안내를 표시할 수 있게 한다.
    /// 모의 모드에서는 실제 로컬 호출 없이 모의 결과를 돌려준다.
    pub fn ollama_detect(&self) -> ApiResult<OllamaDetectResult> {
        if self.mock_active()? {
            return Ok(OllamaDetectResult {
                running: true,
                models: vec!["qwen3:8b".to_string()],
                version: None,
                message: Some(
                    "모의 모드 결과입니다. 실제 로컬 호출은 하지 않았습니다.".to_string(),
                ),
                mock: true,
            });
        }
        Ok(detect_ollama_at(OLLAMA_DETECT_BASE))
    }

    /// 연결 테스트. 조건부(cerebras/custom)는 confirm 없으면 COST_GUARD_BLOCKED(C3).
    /// 비활성(402 등)·쿨다운·오늘 한도(rpd) 초과 상태에서는 재호출하지 않고
    /// ok:false로 돌려준다(복구는 키 재등록).
    /// 모든 경로(차단 포함)를 routing_log에 기록한다(specialty=
    /// "provider_test", 확신도 없음, 후보 전체 순서·점수·모델·상태 저장,
    /// chosen은 성공 시만). 기록 실패는 fail-closed로 오류를 돌려준다.
    pub fn provider_test(&self, provider: &str, confirm: bool) -> ApiResult<TestResult> {
        let def = Self::def(provider)?;
        let mock = self.mock_active()?;
        // 점수·후보 순서를 남기기 위해 general 기준으로 순위 매긴다.
        let ranked = chat::rank(self.candidates(mock)?, "general", &[], false);
        let candidate = ranked
            .iter()
            .find(|c| c.def.id == def.id)
            .cloned()
            .ok_or_else(|| invalid(format!("모르는 업체입니다: {provider}")))?;
        let ctx = chat::RoutingContext {
            request_id: self.next_request_id("test"),
            confidence: None,
            candidates: ranked.iter().map(|c| c.def.id.to_string()).collect(),
        };
        // kind: blocked|success|failed. 실제 호출된 모의는 status=mock.
        // 기록 자체는 일반/스트리밍과 같은 코어를 쓴다.
        let record_test = |kind: &str, latency_ms: i64, http_status: Option<i64>| {
            chat::record_routing_attempt(
                &self.db,
                &ctx,
                Some(&candidate),
                "provider_test",
                kind,
                latency_ms,
                mock,
                http_status,
            )
        };
        if !candidate.connected {
            record_test("blocked", 0, None)?;
            return Err(err(
                "NOT_CONNECTED",
                format!(
                    "{}에 키가 연결되지 않았습니다. 먼저 키를 등록해 주세요.",
                    def.name
                ),
            ));
        }
        if def.conditional && !confirm {
            record_test("blocked", 0, None)?;
            return Err(err(
                "COST_GUARD_BLOCKED",
                format!(
                    "{}은(는) 무료가 보장되지 않는 조건부 업체입니다. 테스트 호출도 비용이 생길 수 있어 확인(confirm)해야 합니다.",
                    def.name
                ),
            ));
        }
        // 비활성·쿨다운·한도 초과: 테스트로도 다시 호출하지 않는다(C3).
        let blocked_message = match &candidate.excluded {
            Some(Excluded::Disabled(reason)) => Some(format!(
                "비활성 상태라 테스트 호출을 하지 않았습니다. {reason} 키를 다시 등록하면 풀립니다."
            )),
            Some(Excluded::Cooldown(until)) => Some(format!(
                "한도 쿨다운 중이라 테스트 호출을 하지 않았습니다. {until} 이후 다시 시도할 수 있습니다."
            )),
            Some(Excluded::QuotaExceeded) => Some(
                "오늘 무료 한도를 다 써서 테스트 호출을 하지 않았습니다. 한도가 다시 채워진 뒤 시도해 주세요."
                    .to_string(),
            ),
            Some(Excluded::ManifestFallback) => Some(
                "업체 정보 검증 실패로 안전 폴백 중이라 조건부 업체 테스트를 하지 않았습니다. 앱을 다시 시작해 주세요."
                    .to_string(),
            ),
            _ => None,
        };
        if let Some(message) = blocked_message {
            record_test("blocked", 0, None)?;
            return Ok(TestResult {
                ok: false,
                latency_ms: 0,
                model: candidate.model.clone(),
                message,
            });
        }
        // 호출 전 준비(비용가드·키·한도 예약)와 호출 뒤 기록은 일반/
        // 비교/스트리밍과 같은 코어다. 테스트만 다른 점(조건부 confirm
        // 검사, 키 문구, 성공 시 비활성까지 복구, history 미기록)은
        // 옵션과 반환 변환으로만 남긴다.
        let test_prompt = "연결 테스트입니다. 한 단어로만 답하세요.";
        let keys = Arc::clone(&self.keys);
        let key_resolver = move |provider: &str| keys.get(provider);
        let prepared = match chat::prepare_attempt(
            &self.db,
            &candidate,
            &ctx,
            "provider_test",
            test_prompt,
            mock,
            Some(&key_resolver),
            &chat::PrepareOptions {
                purpose: "test",
                guard: chat::GuardCheck::Call { confirm },
                key_wording: chat::KeyWording::ProviderTest,
                strict_terminal_record: false,
            },
            &mut |_| {},
        ) {
            Ok(prepared) => prepared,
            Err(blocked) => {
                // 차단 기록 실패는 기존대로 그 오류를 그대로 돌려준다.
                if let Some(record_error) = blocked.record_error {
                    return Err(record_error);
                }
                return match blocked.stage {
                    // 한도 사전검사 차단만 오류가 아닌 ok:false다.
                    chat::BlockedStage::ReserveBlocked => Ok(TestResult {
                        ok: false,
                        latency_ms: 0,
                        model: candidate.model.clone(),
                        message: format!(
                            "한도 사전검사에서 막아 테스트 호출을 하지 않았습니다. {}",
                            blocked.message
                        ),
                    }),
                    _ => Err(blocked.message),
                };
            }
        };
        let started = Instant::now();
        let test_messages = [ChatMessage::user(test_prompt)];
        let result = chat::call_candidate(
            &candidate,
            &test_messages,
            prepared.api_key.as_deref(),
            mock,
        );
        let latency_ms = started.elapsed().as_millis() as i64;
        match result {
            Ok(text) => {
                // 기록·상태전이 실패를 성공으로 위장하지 않는다(fail-closed).
                // 테스트 성공은 수동 복구: 비활성·쿨다운을 푼다.
                let errors = chat::record_outcome(
                    &self.db,
                    &candidate,
                    &chat::RecordParams {
                        ctx: &ctx,
                        usage_id: prepared.usage_id,
                        usage_status: if mock { "mock" } else { "succeeded" },
                        http_status: Some(200),
                        latency_ms,
                        tokens_est: Some(
                            prepared.input_tokens + quota::estimate_tokens(&text) as i64,
                        ),
                        kind: "success",
                        mock,
                        health: if mock {
                            chat::HealthAction::None
                        } else {
                            chat::HealthAction::ClearHealth
                        },
                        transition: None,
                        specialty: "provider_test",
                        history: None,
                    },
                );
                if !errors.is_empty() {
                    return Err(internal(format!(
                        "연결은 됐으나 {}해 성공으로 처리하지 않았습니다.",
                        errors.join(", ")
                    )));
                }
                Ok(TestResult {
                    ok: true,
                    latency_ms,
                    model: candidate.model.clone(),
                    message: if mock {
                        "모의 연결 테스트 성공(실제 호출 없음)".to_string()
                    } else {
                        "연결 성공".to_string()
                    },
                })
            }
            Err(error) => {
                let errors = chat::record_outcome(
                    &self.db,
                    &candidate,
                    &chat::RecordParams {
                        ctx: &ctx,
                        usage_id: prepared.usage_id,
                        usage_status: if mock { "mock" } else { "failed" },
                        http_status: error.http_status.map(|s| s as i64),
                        latency_ms,
                        tokens_est: Some(prepared.input_tokens),
                        kind: "failed",
                        mock,
                        health: chat::HealthAction::None,
                        transition: if mock { None } else { Some(&error) },
                        specialty: "provider_test",
                        history: None,
                    },
                );
                if !errors.is_empty() {
                    return Err(internal(format!(
                        "{} ({}했습니다)",
                        error.message,
                        errors.join(", ")
                    )));
                }
                Ok(TestResult {
                    ok: false,
                    latency_ms,
                    model: candidate.model.clone(),
                    message: error.message,
                })
            }
        }
    }
}
