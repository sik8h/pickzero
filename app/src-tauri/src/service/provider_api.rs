//! 업체 목록·키 등록/삭제·Ollama 감지·업체 테스트 IPC 로직.
//!
//! 키 저장 정합(EA2): 목록·저장·삭제는 업체별 설정 락 안에서
//! DB 메타와 키 저장소 판정(probe)을 한 스냅샷으로 읽어 비원자
//! 오표시를 줄인다. 확인 창에서 본 상태(expected_last4·
//! expected_key_state)와 실행 직전 상태가 다르면 아무것도 바꾸지
//! 않고 거부한다(CAS). 키 저장소와 DB 메타는 한 트랜잭션으로
//! 묶을 수 없어 변경 전에 의도를 기록하고, 중간 종료로 남은
//! 의도는 다음 조회·변경 때 실제 상태와 대조해 완료하거나
//! 버린다. 저장·삭제 성공은 사후 재조회로 확정된 경우에만
//! 단정하고, 확정할 수 없으면 verified·key_delete_state로
//! 구분해 알린다. 키 값 자체는 로그·파일에 기록하지 않는다.

use super::ollama::{detect_ollama_at, OLLAMA_DETECT_BASE};
use super::*;

/// 확인 창에서 본 키 상태 결합값(EA2 CAS, EW2 결함1 부분 결합
/// 정의). 보낸 필드만 각각 결합한다: key_state만 보내면 상태만,
/// last4만 보내면 끝자리만 대조하고, 보내지 않은(None) 필드는
/// 대조하지 않는다. 프론트는 쌍으로 보내며 last4가 있는 상태
/// (saved·missing·orphan·mismatch·unknown+****)에서는 종전과
/// 같은 결합이다. last4가 없는 상태(none, unknown+표시 없음)는
/// key_state 결합이 그 상태를 확정한다. 둘 다 없으면 CAS 없이
/// 기존 동작이다. 모의(mock.ts)도 같은 정의다.
#[derive(Clone, Debug, Default)]
pub struct ExpectedKey {
    pub last4: Option<String>,
    pub key_state: Option<String>,
}

impl ExpectedKey {
    fn is_bound(&self) -> bool {
        self.key_state.is_some() || self.last4.is_some()
    }
}

/// DB 메타와 키 저장소 판정을 합친 한 순간의 상태(EA2).
/// display_last4는 화면에 내보내도 되는 값만 담는다: 실제 키에서
/// 뽑은 끝자리, 또는 확인할 수 없을 때의 ****, 또는 없음.
pub(super) struct KeySnapshot {
    pub state: &'static str,
    pub display_last4: Option<String>,
    pub meta_connected: bool,
    pub probe: KeyProbe,
    /// 구 DB 짧은 키 표시를 ****로 교정해야 하는지(소급 마스킹).
    pub repair_last4_to_mask: bool,
}

/// DB 메타(last4·connected_flag)와 키 저장소 판정으로 상태를
/// 정한다(EA2). local·meta 기준을 분리한다:
/// - 읽기 실패(Unreadable)는 로컬·키 표시 유무와 무관하게 unknown이다
///   (EL2). 키 없는 ollama로 보여도 저장소에 고아 키가 있을 수 있어,
///   none으로 은폐하면 강제 저장·해제 경로가 노출되지 않는다.
/// - connected_flag만 있는 비로컬 업체는 키가 있어야 하는 표시라
///   키가 없으면 missing이다.
/// - 빈 문자열 키는 실존이 아니므로 saved·orphan이 되지 않는다.
/// - 표시 끝자리와 실제 키 끝자리가 다르면 mismatch다. 단 실제
///   키가 짧아 끝자리가 ****인 경우 구 DB 표시(옛 끝자리)와
///   달라도 같은 키일 수 있어 saved로 보고 표시를 ****로 교정한다.
pub(super) fn key_snapshot_of(
    def: &ProviderDef,
    db_last4: Option<&str>,
    connected_flag: bool,
    probe: KeyProbe,
) -> KeySnapshot {
    let local = def.is_local();
    let meta_connected = db_last4.is_some() || connected_flag;
    let masked = || Some("****".to_string());
    let (state, display_last4, repair) = match &probe {
        KeyProbe::Present(probe_last4) => match db_last4 {
            Some(db) if db == probe_last4 => ("saved", Some(probe_last4.clone()), false),
            Some(_) if probe_last4 == "****" => ("saved", masked(), true),
            Some(_) => ("mismatch", Some(probe_last4.clone()), false),
            None if connected_flag => ("mismatch", Some(probe_last4.clone()), false),
            None => ("orphan", Some(probe_last4.clone()), false),
        },
        KeyProbe::Empty | KeyProbe::Absent => match db_last4 {
            // 키가 없어 표시 끝자리를 검증할 수 없다. 구 DB 짧은
            // 키 끝자리일 수 있어 그대로 내보내지 않는다.
            Some(_) => ("missing", masked(), false),
            None if connected_flag && local => ("none", None, false),
            None if connected_flag => ("missing", None, false),
            None => ("none", None, false),
        },
        KeyProbe::Unreadable => (
            "unknown",
            if db_last4.is_some() { masked() } else { None },
            false,
        ),
    };
    KeySnapshot {
        state,
        display_last4,
        meta_connected,
        probe,
        repair_last4_to_mask: repair,
    }
}

/// 키 변경 의도 기록(EA2). 키 원문은 넣지 않는다.
#[derive(serde::Serialize, serde::Deserialize)]
struct KeyIntent {
    op: String,
    base_url: Option<String>,
    model: Option<String>,
    last4: Option<String>,
    connected_flag: bool,
    ts: i64,
}

/// 의도 복구를 시도하기까지의 최소 나이(초). 다른 프로세스가
/// 지금 변경 중일 수 있어 방금 기록된 의도는 건드리지 않는다.
/// 같은 프로세스 안에서는 설정 락이 변경 완료까지 막아 준다.
const KEY_INTENT_RECOVERY_MIN_AGE_SECS: i64 = 10;

impl AppState {
    /// 모의 모드에서는 실제 키 저장소·DB 연결 표시를 바꾸지 않는다
    /// (FI 감사). 모의 화면이 "실제 키는 저장되지 않았습니다"라고
    /// 알리는데 백엔드가 실제로 저장·삭제하던 불일치를 차단한다.
    /// 미리보기 모의(mock.ts)는 이 경로를 타지 않는다.
    fn reject_mock_key_change(&self, action: &str) -> ApiResult<()> {
        if self.mock_active()? {
            return Err(err(
                "MOCK_MODE_BLOCKED",
                format!(
                    "모의 모드에서는 실제 키를 {action}하지 않습니다. 실제 저장 키와 연결 표시는 그대로입니다. 모의 모드를 끈 뒤 다시 시도해 주세요."
                ),
            ));
        }
        Ok(())
    }

    /// 교체·삭제 전 옛 키 백업(FI 감사). 읽기에 실패하면 아무것도
    /// 바꾸지 않고 중단한다. 복원할 수 없는 변경을 시작하지 않는다.
    /// 강제 변경(CU2 결함3): 키 저장소 읽기 실패가 지속되는
    /// unknown 상태에서도 사용자가 확인 창 고지 뒤 해제·교체할 수
    /// 있게, force일 때만 백업 실패를 (None, true)로 넘긴다. 백업이
    /// 없으므로 메타 실패 시 옛 키 복원은 보장되지 않으며, 호출자는
    /// 그 사실을 오류 문구로 고지해야 한다. 키 값은 노출하지 않는다.
    /// 빈 문자열 옛 키는 실존이 아니므로 백업 없음으로 본다(EA2).
    fn backup_old_key_force(
        &self,
        provider: &str,
        name: &str,
        force: bool,
    ) -> ApiResult<(Option<String>, bool)> {
        match self.keys.get(provider) {
            // force 전용 조건 백엔드 강제(DI2): 키 저장소를 지금 읽을
            // 수 있으면 unknown이 아니므로 강제 변경을 거부한다.
            // 화면 목록이 낡아 unknown으로 보고 force를 보냈거나 IPC를
            // 직접 불러 정상 업체에 force를 거는 우회를 여기서 막는다.
            // 아무것도 바꾸지 않았으므로 강제 없이 다시 시도하면 된다.
            Ok(mut old) if force => {
                wipe_opt_string(&mut old);
                Err(invalid(format!(
                    "{name}은(는) 지금 키 저장소를 읽을 수 있어 강제 변경 대상(읽기 실패 지속 상태)이 아닙니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인한 뒤 강제 없이 다시 시도해 주세요."
                )))
            }
            Ok(old) => Ok((
                old.filter(|key| !key.trim().is_empty()),
                false,
            )),
            Err(_e) if force => Ok((None, true)),
            Err(e) => Err(internal(format!(
                "{name}의 기존 저장 키를 확인하지 못해 변경하지 않았습니다. 기존 연결은 그대로입니다. 키 저장소 읽기 실패가 계속되면 연결 해제의 강제 해제 확인으로 정리할 수 있습니다. ({e})"
            ))),
        }
    }

    /// DB 메타 저장 실패 뒤 키 저장소를 변경 전 상태로 되돌린다
    /// (FI 감사). 옛 키가 있으면 복원하고, 없었으면 방금 넣은 키를
    /// 지운다. 실패하면 호출자가 현재 상태를 사용자에게 고지한다.
    pub(super) fn restore_old_key(&self, provider: &str, old: Option<&str>) -> ApiResult<()> {
        match old {
            Some(key) => self.keys.set(provider, key),
            None => self.keys.delete(provider),
        }
    }

    /// 설정 락을 잡은 상태에서 DB 메타와 키 판정을 한 스냅샷으로
    /// 읽는다(EA2). 구 DB 짧은 키 표시는 이 자리에서 ****로
    /// 교정해(소급 마스킹) 이후 표시·호출 스냅샷이 일치하게 한다.
    fn key_snapshot_locked(
        &self,
        def: &ProviderDef,
    ) -> ApiResult<(crate::db::ProviderState, KeySnapshot)> {
        self.key_snapshot_locked_repair(def, true)
    }

    /// repair=false면 구 DB last4 교정 쓰기를 하지 않는다
    /// (종료 마감 중 provider_list가 복구를 연기할 때, EQ2 결함5).
    /// 표시값은 교정 여부와 무관하게 ****로 나간다.
    fn key_snapshot_locked_repair(
        &self,
        def: &ProviderDef,
        repair: bool,
    ) -> ApiResult<(crate::db::ProviderState, KeySnapshot)> {
        let state = self.db.provider_state(def.id)?;
        let probe = self.keys.probe(def.id);
        let snapshot = key_snapshot_of(def, state.last4.as_deref(), state.connected_flag, probe);
        if repair && snapshot.repair_last4_to_mask {
            // 표시 교정 실패는 목록을 막지 않는다. 표시는 이미
            // ****로 나가고 다음 조회에서 다시 교정을 시도한다.
            if let Err(e) = self.db.repair_last4(def.id, Some("****")) {
                crate::diag_log(&format!(
                    "[pickzero] {} 구 DB last4 소급 마스킹 교정 실패: {e}",
                    def.id
                ));
            }
        }
        Ok((state, snapshot))
    }

    /// 확인 결합 CAS 검사(EA2). 확인 창에서 본 상태와 지금
    /// 스냅샷이 다르면 아무것도 바꾸지 않고 거부한다. expected
    /// 값 자체는 오류 문구에 넣지 않는다.
    fn check_expected_key(
        &self,
        def: &ProviderDef,
        expected: &ExpectedKey,
        snapshot: &KeySnapshot,
    ) -> ApiResult<()> {
        if !expected.is_bound() {
            return Ok(());
        }
        if let Some(state) = expected.key_state.as_deref() {
            if !matches!(
                state,
                "saved" | "missing" | "orphan" | "mismatch" | "none" | "unknown"
            ) {
                return Err(invalid(format!(
                    "{}의 확인 상태(expected_key_state) 형식이 올바르지 않습니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인한 뒤 다시 시도해 주세요.",
                    def.name
                )));
            }
            if state != snapshot.state {
                return Err(invalid(format!(
                    "{}의 키 상태가 확인 창을 본 뒤 바뀌었습니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인하고 다시 시도해 주세요.",
                    def.name
                )));
            }
        }
        if expected.last4.is_some()
            && crate::keys::sanitize_last4(expected.last4.as_deref()) != expected.last4
        {
            return Err(invalid(format!(
                "{}의 확인 끝자리(expected_last4) 형식이 올바르지 않습니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인한 뒤 다시 시도해 주세요.",
                def.name
            )));
        }
        // 부분 결합(EW2 결함1): last4를 보낸 경우에만 끝자리를
        // 대조한다. key_state만 보낸 경우 상태 일치로 통과한다.
        if expected.last4.is_some() && expected.last4 != snapshot.display_last4 {
            return Err(invalid(format!(
                "{}의 저장 키가 확인 창을 본 뒤 바뀌었습니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인하고 다시 시도해 주세요.",
                def.name
            )));
        }
        Ok(())
    }

    /// 변경 전 의도 기록(EA2). 기록에 실패하면 키 저장소를
    /// 건드리기 전에 중단한다(fail-closed).
    fn write_key_intent(&self, def: &ProviderDef, intent: &KeyIntent) -> ApiResult<()> {
        let value = serde_json::to_string(intent).map_err(|e| {
            internal(format!(
                "{}의 변경 의도를 기록하지 못해 아무것도 바꾸지 않았습니다. ({e})",
                def.name
            ))
        })?;
        self.db.key_intent_set(def.id, &value).map_err(|e| {
            internal(format!(
                "{}의 변경 의도를 기록하지 못해 아무것도 바꾸지 않았습니다. 다시 시도해 주세요. ({e})",
                def.name
            ))
        })
    }

    /// 의도 기록 정리. 실패해도 변경 자체는 이미 확정됐으므로
    /// 로그만 남긴다(남은 의도는 다음 복구 대조에서 정리된다).
    fn clear_key_intent(&self, def: &ProviderDef) {
        if let Err(e) = self.db.key_intent_clear(def.id) {
            crate::diag_log(&format!(
                "[pickzero] {} 키 변경 의도 기록 정리 실패: {e}",
                def.id
            ));
        }
    }

    /// 중간 종료로 남은 의도를 실제 상태와 대조해 완료하거나
    /// 버린다(EA2). 설정 락을 잡은 상태에서만 부른다. 복구
    /// 실패는 목록·변경을 막지 않고 로그로 남긴다. 키 값은
    /// 기록하지 않는다.
    fn recover_key_intent_locked(&self, def: &ProviderDef) {
        let raw = match self.db.key_intent_get(def.id) {
            Ok(Some(raw)) => raw,
            Ok(None) => return,
            Err(e) => {
                crate::diag_log(&format!(
                    "[pickzero] {} 키 변경 의도 조회 실패: {e}",
                    def.id
                ));
                return;
            }
        };
        let intent: KeyIntent = match serde_json::from_str(&raw) {
            Ok(intent) => intent,
            Err(_) => {
                crate::diag_log(&format!(
                    "[pickzero] {} 키 변경 의도 기록 형식이 깨져 버립니다.",
                    def.id
                ));
                self.clear_key_intent(def);
                return;
            }
        };
        if now_unix().saturating_sub(intent.ts) < KEY_INTENT_RECOVERY_MIN_AGE_SECS
            && intent.ts <= now_unix()
        {
            // 다른 프로세스가 지금 변경 중일 수 있다. 다음 조회에서 본다.
            return;
        }
        let probe = self.keys.probe(def.id);
        match intent.op.as_str() {
            "set" => {
                // EW2 결함4: ****(8자 이하 짧은 키)는 끝자리만으로
                // 같은 키인지 확정할 수 없다. 메타 현행값이 의도와
                // 이미 같을 때만 표시 완료로 보고, 다르면 메타를
                // 덮지 않고 의도를 버린다(목록 mismatch/orphan으로
                // 드러나 재등록으로 정리한다).
                let masked_ambiguous = intent.last4.as_deref() == Some("****");
                let meta_already_matches = if masked_ambiguous {
                    match self.db.provider_state(def.id) {
                        Ok(meta) => {
                            meta.base_url == intent.base_url
                                && meta.model == intent.model
                                && meta.last4 == intent.last4
                                && meta.connected_flag == intent.connected_flag
                        }
                        Err(e) => {
                            crate::diag_log(&format!(
                                "[pickzero] {} 키 저장 의도 복구 메타 조회 실패: {e}",
                                def.id
                            ));
                            return; // 확정할 수 없어 의도를 남긴다.
                        }
                    }
                } else {
                    false
                };
                let key_matches = match (&probe, intent.last4.as_deref()) {
                    (KeyProbe::Present(probe_last4), Some(want)) => {
                        probe_last4 == want && (!masked_ambiguous || meta_already_matches)
                    }
                    (KeyProbe::Empty | KeyProbe::Absent, None) => intent.connected_flag,
                    _ => false,
                };
                if matches!(probe, KeyProbe::Unreadable) {
                    return; // 확정할 수 없어 의도를 남긴다.
                }
                if key_matches && masked_ambiguous {
                    // 표시가 이미 의도와 같다. 메타를 다시 쓰지 않고
                    // (비활성·쿨다운 해제·세대 bump 없이) 의도만 정리한다.
                    crate::diag_log(&format!(
                        "[pickzero] {} 중단된 짧은 키 저장 의도는 표시가 이미 일치해 의도만 정리했습니다.",
                        def.id
                    ));
                } else if key_matches {
                    if let (Some(base), Some(model)) = (&intent.base_url, &intent.model) {
                        match self.db.save_key_meta(
                            def.id,
                            base,
                            model,
                            intent.last4.as_deref(),
                            intent.connected_flag,
                        ) {
                            Ok(()) => crate::diag_log(&format!(
                                "[pickzero] {} 중단된 키 저장 의도를 완료했습니다(표시 복구).",
                                def.id
                            )),
                            Err(e) => {
                                crate::diag_log(&format!(
                                    "[pickzero] {} 키 저장 의도 복구 실패: {e}",
                                    def.id
                                ));
                                return;
                            }
                        }
                    }
                } else {
                    crate::diag_log(&format!(
                        "[pickzero] {} 중단된 키 저장 의도와 실제 키가 달라 의도를 버립니다. 목록 상태로 확인해 주세요.",
                        def.id
                    ));
                }
                self.clear_key_intent(def);
            }
            "delete" => {
                if matches!(probe, KeyProbe::Unreadable) {
                    return;
                }
                if matches!(probe, KeyProbe::Empty | KeyProbe::Absent) {
                    match self.db.clear_key_meta(def.id) {
                        Ok(()) => crate::diag_log(&format!(
                            "[pickzero] {} 중단된 연결 해제 의도를 완료했습니다(표시 복구).",
                            def.id
                        )),
                        Err(e) => {
                            crate::diag_log(&format!(
                                "[pickzero] {} 연결 해제 의도 복구 실패: {e}",
                                def.id
                            ));
                            return;
                        }
                    }
                } else {
                    crate::diag_log(&format!(
                        "[pickzero] {} 중단된 연결 해제 뒤에도 키가 남아 있어 의도를 버립니다. 목록 상태로 확인해 주세요.",
                        def.id
                    ));
                }
                self.clear_key_intent(def);
            }
            _ => {
                crate::diag_log(&format!(
                    "[pickzero] {} 알 수 없는 키 변경 의도를 버립니다.",
                    def.id
                ));
                self.clear_key_intent(def);
            }
        }
    }
}

impl AppState {
    /// 스냅샷 기준 제외 재산정(EW2 결함2·5). 후보 생성 뒤 키
    /// 재등록으로 비활성·쿨다운이 풀리거나 주소·모델이 바뀌어도
    /// 목록·온보딩 판정이 낡은 후보 제외를 남기지 않게, 신선한
    /// DB 상태(fresh)와 연결 판정으로 후보와 같은 우선순위
    /// (격리 > 미연결 > 가드 > 비활성 > 쿨다운 > 한도 > 조건부)로
    /// 다시 정한다. 한도 차단만 후보 생성 시점 사용량 판정
    /// (quota_blocked)을 재사용한다.
    pub(super) fn excluded_from_snapshot(
        &self,
        def: &ProviderDef,
        fresh: &crate::db::ProviderState,
        connected: bool,
        quota_blocked: bool,
        now: i64,
    ) -> Option<Excluded> {
        if self.manifest_fallback_for(def) {
            return Some(Excluded::ManifestFallback);
        }
        if !connected {
            return Some(Excluded::NotConnected);
        }
        let base_url = fresh
            .base_url
            .clone()
            .unwrap_or_else(|| def.base_url.to_string());
        let model = fresh.model.clone().unwrap_or_else(|| def.model.to_string());
        if let Err(e) = guard::check_model(def, &base_url, &model) {
            return Some(Excluded::GuardBlocked(e));
        }
        if let Some(reason) = &fresh.disabled_reason {
            return Some(Excluded::Disabled(chat::DisabledReason::from_stored(
                reason,
            )));
        }
        if fresh
            .cooldown_until
            .as_ref()
            .is_some_and(|until| cooldown_active(until, now))
        {
            return Some(Excluded::Cooldown(
                fresh.cooldown_until.clone().unwrap_or_default(),
            ));
        }
        if quota_blocked {
            return Some(Excluded::QuotaExceeded);
        }
        if def.conditional {
            return Some(Excluded::NeedsConfirm);
        }
        None
    }

    pub fn provider_list(&self) -> ApiResult<Vec<ProviderView>> {
        let mock = self.mock_active()?;
        // 읽기 명령이지만 의도 복구·last4 교정은 DB 쓰기다
        // (EQ2 결함5). 비모의에서는 복구 구간을 쓰기 작업
        // 게이트로 계수해 닫기 확인·종료 대기에 보이게 하고,
        // 종료 마감 중이면 복구·교정을 연기한 채 목록만 돌려준다
        // (남은 의도는 다음 조회에서 복구된다). 복구는 후보
        // 생성 전에 끝내 후보가 복구 뒤 상태를 보게 한다.
        let recovery_gate = if mock {
            None
        } else {
            match self.begin_write_op() {
                Ok(gate) => Some(gate),
                Err(e) if e.starts_with("SESSION_BUSY:") && self.is_closing() => None,
                Err(e) => return Err(e),
            }
        };
        let repair_allowed = mock || recovery_gate.is_some();
        if recovery_gate.is_some() {
            // 의도가 남은 업체만 복구한다(EU2 결함4: 업체 11곳
            // 각각 조회하지 않고 목록 1회 조회). 목록이 낡아도
            // 복구는 설정 락 안에서 다시 읽어 대조하므로 안전하고,
            // 조회 실패면 종전처럼 전 업체를 확인한다(fail-safe).
            let intent_providers = self.db.key_intent_providers().ok();
            for def in providers::PROVIDERS {
                if let Some(list) = &intent_providers {
                    if !list.iter().any(|id| id == def.id) {
                        continue;
                    }
                }
                let config_lock = self.provider_config_lock(def.id);
                let _config_guard = config_lock.lock().map_err(|_| {
                    internal("업체 설정 잠금이 깨졌습니다. 앱을 다시 시작해 주세요.")
                })?;
                self.recover_key_intent_locked(def);
            }
        }
        // 후보 판정·사용량 집계·쿨다운 표시는 같은 순간 기준이다(BC2).
        let now = now_unix();
        let (candidates, usage_sums) = self.candidates_at(mock, now, true)?;
        // 사용량 집계는 전 업체 쿼리 1회, 건강 상태는 후보 스냅샷을
        // 써서 업체별 재조회를 없앤다(BA2).
        let usages = Self::usage_map_from(&candidates, &usage_sums);
        // 키 스냅샷 읽기(EW2 결함2, SZ 지적 반영): 메타는 후보
        // 생성 때 일괄 조회(provider_states_all 1회)한 값을
        // 재사용해 업체별 provider_state 재조회 11회를 없앤다.
        // 업체별 설정 락을 한 업체씩 잡고, 락 안에서 설정 세대가
        // 후보 시점과 같은지 확인한다. 같으면 후보 메타가 현행이라
        // probe만으로 스냅샷이 확정되고, 다르면(후보 생성 뒤 이
        // 프로세스에서 저장·삭제) 그 업체만 메타를 다시 읽는다.
        // 락을 잡은 뒤에는 저장·삭제가 끼어들 수 없어 메타·판정
        // 원자성이 업체 단위로 유지되고, 전 업체 락 보유 중
        // probe 11회 직렬로 전 업체 저장이 막히지도 않는다.
        // 모의 모드에서는 실제 저장소를 읽지 않는다.
        let mut key_snapshots: std::collections::HashMap<
            &'static str,
            (crate::db::ProviderState, KeySnapshot),
        > = std::collections::HashMap::new();
        if !mock {
            for candidate in &candidates {
                let def = candidate.def;
                let config_lock = self.provider_config_lock(def.id);
                let _config_guard = config_lock.lock().map_err(|_| {
                    internal("업체 설정 잠금이 깨졌습니다. 앱을 다시 시작해 주세요.")
                })?;
                let fresh =
                    if chat::provider_config_generation(def.id) == candidate.config_generation {
                        crate::db::ProviderState {
                            base_url: candidate.base_url_saved.then(|| candidate.base_url.clone()),
                            model: candidate.model_saved.then(|| candidate.model.clone()),
                            last4: candidate.last4.clone(),
                            connected_flag: candidate.connected_flag,
                            disabled_reason: candidate.disabled_reason.clone(),
                            cooldown_until: candidate.cooldown_until.clone(),
                            config_generation: candidate.db_config_generation.unwrap_or(0),
                        }
                    } else {
                        self.db.provider_state(def.id)?
                    };
                let snapshot = key_snapshot_of(
                    def,
                    fresh.last4.as_deref(),
                    fresh.connected_flag,
                    self.keys.probe(def.id),
                );
                if repair_allowed && snapshot.repair_last4_to_mask {
                    if let Err(e) = self.db.repair_last4(def.id, Some("****")) {
                        crate::diag_log(&format!(
                            "[pickzero] {} 구 DB last4 소급 마스킹 교정 실패: {e}",
                            def.id
                        ));
                    }
                }
                key_snapshots.insert(def.id, (fresh, snapshot));
            }
        }
        let mut out = Vec::new();
        for candidate in candidates {
            let usage = usages.get(candidate.def.id).copied().unwrap_or_default();
            let (rpd_limit, rpd_limit_is_self_cap) =
                self.effective_rpd_limit(candidate.def, &candidate.limits);
            // keyring↔DB 정합 표시(EA2): 업체별 설정 락 안에서 의도
            // 복구 → DB 메타 재조회 → 키 판정을 한 스냅샷으로 읽어,
            // 저장·삭제 중간 상태가 섞인 오표시를 줄인다. 후보
            // 생성(라우팅)은 키 원문 최소화 원칙대로 저장소를 읽지
            // 않고, 실제 호출 직전 검사가 없는 키를 막는다. 모의
            // 모드에서는 실제 저장소를 읽지 않으며 DB 표시만으로
            // 정하되 끝자리는 가려서 보낸다(구 DB 짧은 키 노출 차단).
            let (
                key_state,
                display_last4,
                connected,
                base_url,
                model,
                base_url_saved,
                model_saved,
                view_disabled_reason,
                view_cooldown_until,
                effective_excluded,
            ) = if mock {
                let state = if candidate.last4.is_some() {
                    "saved"
                } else {
                    "none"
                };
                (
                    state,
                    candidate.last4.as_ref().map(|_| "****".to_string()),
                    candidate.connected,
                    candidate.base_url.clone(),
                    candidate.model.clone(),
                    candidate.base_url_saved,
                    candidate.model_saved,
                    candidate.disabled_reason.clone(),
                    candidate.cooldown_until.clone(),
                    candidate.excluded.clone(),
                )
            } else {
                // 위 일괄 스냅샷 재사용(EU2 결함4). 복구는 후보
                // 생성 전에 이미 끝났다(EQ2 결함5).
                let (fresh, snapshot) =
                    key_snapshots.remove(candidate.def.id).unwrap_or_else(|| {
                        (
                            crate::db::ProviderState::default(),
                            key_snapshot_of(candidate.def, None, false, KeyProbe::Absent),
                        )
                    });
                let connected = match snapshot.state {
                    "saved" => snapshot.meta_connected,
                    // 키 없는 ollama 연결만 none에서 연결로 본다.
                    "none" => {
                        candidate.def.is_local() && fresh.connected_flag && fresh.last4.is_none()
                    }
                    _ => false,
                };
                // EW2 결함2: 제외·비활성·쿨다운 표시는 후보가
                // 아니라 이 스냅샷 기준으로 재산정한다. 후보
                // 생성 뒤 재등록으로 풀린 disabled/cooldown이
                // saved·connected와 함께 남지 않는다.
                let effective_excluded = self.excluded_from_snapshot(
                    candidate.def,
                    &fresh,
                    connected,
                    candidate.quota_blocked,
                    now,
                );
                (
                    snapshot.state,
                    snapshot.display_last4,
                    connected,
                    fresh
                        .base_url
                        .clone()
                        .unwrap_or_else(|| candidate.def.base_url.to_string()),
                    fresh
                        .model
                        .clone()
                        .unwrap_or_else(|| candidate.def.model.to_string()),
                    fresh.base_url.is_some(),
                    fresh.model.is_some(),
                    fresh.disabled_reason.clone(),
                    fresh.cooldown_until.clone(),
                    effective_excluded,
                )
            };
            // 표시와 실제 키가 어긋난 상태(missing·unknown·mismatch)는
            // 연결로 표시하지 않고 제외 사유를 그 상태로 확정한다.
            // 다만 매니페스트 격리는 미연결보다 앞선 우선순위라
            // 키 상태로 덮지 않는다(EO2 결함3). 제외 자체는 위
            // 스냅샷 재산정(effective_excluded)이 정본이다(EW2 결함2).
            let key_unusable = matches!(key_state, "missing" | "unknown" | "mismatch");
            let manifest_isolated = effective_excluded
                .as_ref()
                .is_some_and(|e| e.kind() == "manifest_fallback");
            let excluded_kind = effective_excluded.as_ref().map(|e| e.kind().to_string());
            let excluded_reason = if manifest_isolated {
                effective_excluded
                    .as_ref()
                    .map(|e| e.message(candidate.def.name))
            } else if key_unusable {
                Some(match key_state {
                    "missing" => "연결 표시만 남아 있고 키 저장소에 키가 없습니다. 키를 다시 등록하거나 연결 해제로 표시를 지워 주세요."
                        .to_string(),
                    "mismatch" => "연결 표시와 키 저장소의 키가 서로 다릅니다. 키를 다시 등록하거나 연결 해제로 정리해 주세요."
                        .to_string(),
                    _ => "키 저장소를 읽지 못해 저장된 키가 있는지 확인할 수 없습니다. 앱을 다시 시작하거나 키를 다시 등록해 주세요."
                        .to_string(),
                })
            } else if !connected
                && effective_excluded
                    .as_ref()
                    .is_some_and(|e| e.kind() == "not_connected")
            {
                Some(format!(
                    "{}에 키가 연결되지 않았습니다. 먼저 키를 등록해 주세요.",
                    candidate.def.name
                ))
            } else {
                effective_excluded
                    .as_ref()
                    .map(|e| e.message(candidate.def.name))
            };
            out.push(ProviderView {
                id: candidate.def.id.to_string(),
                name: candidate.def.name.to_string(),
                note: candidate.def.note.to_string(),
                key_url: candidate.def.key_url.to_string(),
                base_url,
                model,
                default_base_url: candidate.def.base_url.to_string(),
                default_model: candidate.def.model.to_string(),
                base_url_saved,
                model_saved,
                connected,
                last4: display_last4,
                key_state: key_state.to_string(),
                conditional: candidate.def.conditional,
                // EL2: 송신 local은 격리 플래그가 아니라 로컬 판정 정본이다.
                local: candidate.def.is_local(),
                disabled_reason: view_disabled_reason,
                cooldown_until: Self::active_cooldown_at(view_cooldown_until, now),
                today_count: candidate.today_count,
                rpd_limit,
                rpd_used: i64::try_from(usage.rpd_used).unwrap_or(i64::MAX),
                rpd_limit_is_self_cap,
                // 카드 한도 근거·폴백 경고는 한도 화면과 같은 원본(CU2).
                rpd_limit_origin: self.limit_origins(candidate.def, &candidate.limits)[0].clone(),
                manifest_warning: self.manifest_warning_for(candidate.def.id),
                manifest_notice: self.manifest_notice_for(candidate.def.id),
                warnings: self.warnings_for(candidate.def),
                excluded_kind,
                excluded_reason,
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
        self.provider_set_key_cas(
            provider,
            key,
            base_url,
            model,
            billing_confirm,
            false,
            &ExpectedKey::default(),
        )
    }

    /// force=true는 unknown(읽기 실패 지속) 강제 교체 전용이다(CU2).
    /// 화면 확인 창에서 옛 키 복원 불가·고아/표시만 남을 가능성을
    /// 고지받은 뒤에만 보낸다. 명령 수는 늘리지 않고 기존 명령의
    /// 선택 인자로 받는다. 실행 시점에 키 저장소를 읽을 수 있으면
    /// unknown이 아니므로 백엔드가 거부한다(DI2, 정상 업체 force
    /// 우회 차단).
    pub fn provider_set_key_with_force(
        &self,
        provider: &str,
        key: &str,
        base_url: Option<&str>,
        model: Option<&str>,
        billing_confirm: bool,
        force: bool,
    ) -> ApiResult<SetKeyResult> {
        self.provider_set_key_cas(
            provider,
            key,
            base_url,
            model,
            billing_confirm,
            force,
            &ExpectedKey::default(),
        )
    }

    /// 확인 결합 CAS 포함 키 저장(EA2). expected가 있으면 확인
    /// 창에서 본 상태와 실행 직전 스냅샷이 같을 때만 바꾼다.
    #[allow(clippy::too_many_arguments)]
    pub fn provider_set_key_cas(
        &self,
        provider: &str,
        key: &str,
        base_url: Option<&str>,
        model: Option<&str>,
        billing_confirm: bool,
        force: bool,
        expected: &ExpectedKey,
    ) -> ApiResult<SetKeyResult> {
        let def = Self::def(provider)?;
        self.reject_mock_key_change("저장")?;
        // 격리 상태에서 def.local이 꺼져 있어도 ollama는 로컬이라
        // 결제 확인을 요구하지 않는다(id 기준 이중 차단, DK2 결함1).
        if !def.is_local() && !billing_confirm {
            return Err(err(
                "BILLING_CONFIRM_REQUIRED",
                format!(
                    "{} 키를 저장하지 않았습니다. 업체 화면에서 결제수단이 등록돼 있지 않음을 확인했거나, 결제수단이 있거나 업체가 결제수단을 요구하는 경우 과금 상한·알림을 설정했음을 확인(billing_confirm)해야 저장할 수 있습니다. 이 프로그램은 계정 결제 상태를 알 수 없습니다.",
                    def.name
                ),
            ));
        }
        // 비리스 쓰기 게이트(EN2 N1): 락 대기를 포함해 키 저장
        // 전 구간이 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        // 업체별 설정 락(BE2): 상태 읽기부터 세대 bump+keyring+DB
        // 메타(+보상 삭제)까지 직렬화한다. 동시 저장·삭제가 끼어들어
        // keyring과 메타가 엇갈리거나 보상 삭제가 새 키를 지우지 못한다.
        let config_lock = self.provider_config_lock(def.id);
        let _config_guard = config_lock
            .lock()
            .map_err(|_| internal("업체 설정 잠금이 깨졌습니다. 앱을 다시 시작해 주세요."))?;
        let key = key.trim();
        // 입력 길이·문자 검증(AU2): 거대 키·주소·모델이 keyring/DB/
        // 헤더로 그대로 흘러가지 않게 저장 전에 막는다. 오류 문구에
        // 입력 원문은 넣지 않는다.
        if key.len() > 4096
            || key
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || crate::error::is_format_char(c))
        {
            return Err(invalid(format!(
                "{}의 API 키 형식이 올바르지 않습니다. 키 안의 공백·제어문자를 빼고 붙여넣어 주세요. 앞뒤 공백은 자동으로 지웁니다. (최대 4096바이트, 키 안 공백·제어문자 불가)",
                def.name
            )));
        }
        // 중단된 이전 변경 의도를 먼저 정리하고, 확인 결합 CAS를
        // 지금 스냅샷과 대조한다(EA2). 어긋나면 아무것도 바꾸지 않는다.
        self.recover_key_intent_locked(def);
        let (state, snapshot) = self.key_snapshot_locked(def)?;
        self.check_expected_key(def, expected, &snapshot)?;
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
        if base.len() > 2048
            || base
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || crate::error::is_format_char(c))
        {
            return Err(invalid(format!(
                "{}의 API 주소 형식이 올바르지 않습니다. 주소를 확인해 주세요. 앞뒤 공백은 자동으로 지웁니다. (최대 2048바이트, 주소 안 공백·제어문자 불가)",
                def.name
            )));
        }
        if model.chars().count() > 200
            || !model.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '.' | '_' | '-' | '/' | ':' | '@' | '+' | '~')
            })
        {
            return Err(invalid(format!(
                "{}의 모델명 형식이 올바르지 않습니다. 모델명을 확인해 주세요. (최대 200자, 영문·숫자와 . _ - / : @ + ~만 가능)",
                def.name
            )));
        }
        if base.is_empty() || model.is_empty() {
            return Err(invalid(format!(
                "{}은(는) API 주소와 모델명을 함께 입력해야 합니다.",
                def.name
            )));
        }
        guard::check_base_url(def, &base)?;
        // 유료 모델명은 저장 시점에 막아 실수를 조기에 알린다(조건부 확인은 호출 시점).
        guard::check_model(def, &base, &model)?;
        let empty_local = key.is_empty();
        if empty_local && !def.is_local() {
            return Err(invalid(format!("{}의 API 키가 비어 있습니다.", def.name)));
        }
        // 옛 키를 먼저 백업한다(FI 감사): 메타 저장이 실패하면 새
        // 키를 지우는 데서 끝나지 않고 옛 키까지 복원해, 교체 실패로
        // 기존 연결이 사라지지 않게 한다. ollama 빈 키 저장도 옛
        // 키가 남아 전송되지 않게 같은 경로로 삭제한다.
        let (mut old_key, backup_failed) = self.backup_old_key_force(def.id, def.name, force)?;
        let new_last4 = if empty_local { None } else { last4(key) };
        // 변경 전에 의도를 기록한다(EA2 크래시 창 완화). 중간에
        // 종료돼도 다음 조회에서 실제 상태와 대조해 완료하거나
        // 버릴 수 있다. 키 원문은 기록하지 않는다.
        let intent = KeyIntent {
            op: "set".to_string(),
            base_url: Some(base.clone()),
            model: Some(model.clone()),
            last4: new_last4.clone(),
            connected_flag: empty_local,
            ts: now_unix(),
        };
        if let Err(e) = self.write_key_intent(def, &intent) {
            wipe_opt_string(&mut old_key);
            return Err(e);
        }
        // 실행 직전 재검사(EA2 force 경합 완화): 확인·백업 뒤 상태가
        // 바뀌었거나 force 대상이 아니게 됐으면 의도를 지우고
        // 아무것도 바꾸지 않는다.
        if let Err(e) = self.recheck_before_mutation(def, expected, force) {
            self.clear_key_intent(def);
            wipe_opt_string(&mut old_key);
            return Err(e);
        }
        // 키를 바꾸기 전에 세대를 올려, 진행 중 후보가 새 키를 옛
        // 주소로 보내거나 옛 오류로 새 상태를 바꾸지 못하게 한다.
        chat::bump_provider_config_generation(def.id);
        let keyring_result = if empty_local {
            self.keys.delete(def.id)
        } else {
            self.keys.set(def.id, key)
        };
        // EW2 결함6: unknown(backup_failed) 빈 키 저장은 강제
        // 삭제와 같게 삭제 실패를 관용하고 verified=false로
        // 보고한다. 옛 키가 남아 있을 수 있음을 성공으로
        // 단정하지 않는다. 그 밖의 삭제·저장 실패는 종전대로 중단.
        let mut delete_tolerated = false;
        if let Err(e) = keyring_result {
            if empty_local && backup_failed {
                delete_tolerated = true;
                crate::diag_log(&format!(
                    "[pickzero] {} 강제 빈 키 저장에서 옛 키 삭제 실패를 관용합니다(verified=false): {e}",
                    def.id
                ));
            } else {
                self.clear_key_intent(def);
                wipe_opt_string(&mut old_key);
                return Err(internal(format!(
                    "{}에 실패해 저장하지 않았습니다. 기존 연결 표시는 그대로입니다. 다시 저장해 주세요. ({e})",
                    if empty_local { "옛 키 삭제" } else { "키 저장" }
                )));
            }
        }
        if let Err(e) =
            self.db
                .save_key_meta(def.id, &base, &model, new_last4.as_deref(), empty_local)
        {
            // 메타 저장 실패 시 변경 전 상태로 되돌린다(fail-closed:
            // 화면 표시와 실제 키가 어긋난 채 남지 않게 한다).
            let restored = self.restore_old_key(def.id, old_key.as_deref());
            self.clear_key_intent(def);
            let had_old = old_key.is_some();
            wipe_opt_string(&mut old_key);
            return Err(match restored {
                Ok(()) if backup_failed => internal(format!(
                    "연결 정보 저장에 실패했고, 옛 키를 읽지 못한 강제 저장이라 옛 키 복원이 보장되지 않습니다. 방금 입력한 키는 삭제했고 연결 표시는 이전 값 그대로라 표시만 남았을 수 있습니다. 연결 해제로 정리한 뒤 다시 등록해 주세요. ({e})"
                )),
                Err(restore_err) if backup_failed => internal(format!(
                    "연결 정보 저장에 실패했고 옛 상태 복원도 실패했습니다. 방금 입력한 키가 저장소에 남아 있을 수 있고 연결 표시는 이전 값 그대로입니다. 연결 해제를 눌러 정리한 뒤 다시 등록해 주세요. ({e} / {restore_err})"
                )),
                Ok(()) if had_old => internal(format!(
                    "연결 정보 저장에 실패해 옛 키를 복원했습니다. 기존 연결은 그대로이니 다시 저장해 주세요. ({e})"
                )),
                Ok(()) => internal(format!(
                    "연결 정보 저장에 실패해 방금 입력한 키를 삭제했습니다. 다시 저장해 주세요. ({e})"
                )),
                Err(restore_err) => internal(format!(
                    "연결 정보 저장에 실패했고 옛 상태 복원도 실패했습니다. 방금 입력한 키가 저장소에 남아 있을 수 있고 연결 표시는 이전 값 그대로입니다. 연결 해제를 눌러 정리한 뒤 다시 등록해 주세요. ({e} / {restore_err})"
                )),
            });
        }
        wipe_opt_string(&mut old_key);
        // 사후 검증(EA2): 재조회로 확정된 경우에만 저장 완료를
        // 단정한다. 다른 키가 들어 있거나 키가 없으면 성공으로
        // 위장하지 않고 오류로 알린다. 읽기 실패로 확정할 수
        // 없으면 verified=false로 구분한다(force 경로 포함).
        let verified = if delete_tolerated {
            false
        } else {
            match self.verify_saved_key(def, new_last4.as_deref(), empty_local) {
                Ok(verified) => verified,
                Err(e) => {
                    self.clear_key_intent(def);
                    return Err(e);
                }
            }
        };
        self.clear_key_intent(def);
        Ok(SetKeyResult {
            connected: true,
            last4: new_last4,
            verified,
        })
    }

    /// 실행 직전 재검사(EA2): CAS 결합 상태와 force 전용 조건을
    /// 변경 직전에 다시 본다. 확인 창·백업 시점과 실행 시점
    /// 사이에 상태가 바뀐 경합을 여기서 막는다.
    fn recheck_before_mutation(
        &self,
        def: &ProviderDef,
        expected: &ExpectedKey,
        force: bool,
    ) -> ApiResult<()> {
        let (_state, snapshot) = self.key_snapshot_locked(def)?;
        self.check_expected_key(def, expected, &snapshot)?;
        if force && !matches!(snapshot.probe, KeyProbe::Unreadable) {
            return Err(invalid(format!(
                "{}은(는) 지금 키 저장소를 읽을 수 있어 강제 변경 대상(읽기 실패 지속 상태)이 아닙니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인한 뒤 강제 없이 다시 시도해 주세요.",
                def.name
            )));
        }
        Ok(())
    }

    /// 저장 사후 검증(EA2). Ok(true)=재조회 확정, Ok(false)=읽기
    /// 실패로 확정 불가, Err=의도한 키가 아님을 확인함.
    /// EW2 결함3: 저장 완료 뒤 DB 조회가 실패하면 성공을 실패로
    /// 보고하지 않고 verified=false로 강등한다(의도 정리는
    /// 호출자가 보장한다). EW2 결함4: ****는 다른 짧은 키와
    /// 구분할 수 없어 확정(true)으로 보고하지 않는다.
    fn verify_saved_key(
        &self,
        def: &ProviderDef,
        new_last4: Option<&str>,
        empty_local: bool,
    ) -> ApiResult<bool> {
        let (state, snapshot) = match self.key_snapshot_locked(def) {
            Ok(pair) => pair,
            Err(e) => {
                crate::diag_log(&format!(
                    "[pickzero] {} 저장 사후 검증 조회 실패, verified=false로 보고합니다: {e}",
                    def.id
                ));
                return Ok(false);
            }
        };
        let meta_matches =
            state.last4.as_deref() == new_last4 && state.connected_flag == empty_local;
        if !meta_matches {
            return Err(internal(format!(
                "{}의 연결 표시가 저장한 값과 달라 저장을 확정하지 않았습니다. 목록을 새로 확인해 현재 상태를 보고 다시 등록해 주세요.",
                def.name
            )));
        }
        match (&snapshot.probe, new_last4) {
            (KeyProbe::Present(probe_last4), Some("****")) if probe_last4 == "****" => {
                Ok(false)
            }
            (KeyProbe::Present(probe_last4), Some(want)) if probe_last4 == want => Ok(true),
            (KeyProbe::Empty | KeyProbe::Absent, None) => Ok(true),
            (KeyProbe::Unreadable, _) => Ok(false),
            _ => Err(internal(format!(
                "{}의 키 저장소에 의도한 키가 들어 있지 않아 저장을 확정하지 않았습니다. 다른 변경이 끼어들었을 수 있습니다. 목록을 새로 확인해 현재 상태를 보고 다시 등록해 주세요.",
                def.name
            ))),
        }
    }

    pub fn provider_delete_key(&self, provider: &str, confirm: bool) -> ApiResult<DeleteKeyResult> {
        self.provider_delete_key_cas(provider, confirm, false, &ExpectedKey::default())
    }

    /// force=true는 unknown(읽기 실패 지속) 강제 해제 전용이다(CU2).
    /// 옛 키 백업을 읽지 못해도 연결 표시를 지우고, 저장소 삭제까지
    /// 실패하면 key_delete_state로 알려 고아 키 잔존 가능성을
    /// 화면이 고지하게 한다. 키 값은 어디에도 노출하지 않는다.
    /// 실행 시점에 키 저장소를 읽을 수 있으면 unknown이 아니므로
    /// 백엔드가 거부한다(DI2).
    pub fn provider_delete_key_with_force(
        &self,
        provider: &str,
        confirm: bool,
        force: bool,
    ) -> ApiResult<DeleteKeyResult> {
        self.provider_delete_key_cas(provider, confirm, force, &ExpectedKey::default())
    }

    /// 확인 결합 CAS 포함 연결 해제(EA2).
    pub fn provider_delete_key_cas(
        &self,
        provider: &str,
        confirm: bool,
        force: bool,
        expected: &ExpectedKey,
    ) -> ApiResult<DeleteKeyResult> {
        if !confirm {
            return Err(invalid(
                "연결 해제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.",
            ));
        }
        let def = Self::def(provider)?;
        self.reject_mock_key_change("삭제")?;
        // 비리스 쓰기 게이트(EN2 N1): 락 대기를 포함해 삭제
        // 전 구간이 닫기 확인·종료 대기에 보이게 한다.
        let _write_gate = self.begin_write_op()?;
        // 저장과 같은 업체별 락으로 bump+keyring 삭제+메타 삭제를
        // 직렬화한다(BE2).
        let config_lock = self.provider_config_lock(def.id);
        let _config_guard = config_lock
            .lock()
            .map_err(|_| internal("업체 설정 잠금이 깨졌습니다. 앱을 다시 시작해 주세요."))?;
        self.recover_key_intent_locked(def);
        let (_state, snapshot) = self.key_snapshot_locked(def)?;
        self.check_expected_key(def, expected, &snapshot)?;
        // 삭제 순서 불일치 최소화(FI 감사): 옛 키를 백업해 두고,
        // 메타 삭제가 실패하면 키를 복원해 "표시는 연결인데 키만
        // 없는" 상태로 남기지 않는다. 고아 키(표시 없이 키만 있음)
        // 삭제도 이 경로로 된다.
        let (mut old_key, backup_failed) = self.backup_old_key_force(def.id, def.name, force)?;
        let intent = KeyIntent {
            op: "delete".to_string(),
            base_url: None,
            model: None,
            last4: None,
            connected_flag: false,
            ts: now_unix(),
        };
        if let Err(e) = self.write_key_intent(def, &intent) {
            wipe_opt_string(&mut old_key);
            return Err(e);
        }
        if let Err(e) = self.recheck_before_mutation(def, expected, force) {
            self.clear_key_intent(def);
            wipe_opt_string(&mut old_key);
            return Err(e);
        }
        chat::bump_provider_config_generation(def.id);
        let delete_outcome = match self.keys.delete_reporting(def.id) {
            Ok(outcome) => outcome,
            Err(e) => {
                // 삭제 실패를 넘기는 관용은 force 플래그가 아니라 백업
                // 읽기가 실제로 실패한 unknown 상태에서만 허용한다(DI2).
                if !backup_failed {
                    self.clear_key_intent(def);
                    wipe_opt_string(&mut old_key);
                    return Err(internal(format!(
                        "키 삭제에 실패했습니다. 연결 표시는 그대로입니다. 다시 시도해 주세요. ({e})"
                    )));
                }
                // 강제 해제: 저장소 삭제가 실패해도 연결 표시는 지워
                // 해제 경로를 열어 두되, 결과는 사후 재조회로 정한다.
                KeyDeleteOutcome::UnreadableAttempted
            }
        };
        if let Err(e) = self.db.clear_key_meta(def.id) {
            let restored = self.restore_old_key(def.id, old_key.as_deref());
            self.clear_key_intent(def);
            let had_old = old_key.is_some();
            wipe_opt_string(&mut old_key);
            return Err(match restored {
                Ok(()) if backup_failed => internal(format!(
                    "연결 표시 삭제에 실패했고, 옛 키를 읽지 못한 강제 해제라 옛 키 복원이 보장되지 않습니다. 키는 삭제됐거나 저장소에 남아 있을 수 있고 연결 표시는 그대로입니다. 다시 해제해 주세요. ({e})"
                )),
                Err(restore_err) if backup_failed => internal(format!(
                    "연결 표시 삭제에 실패했고 키 복원도 실패했습니다. 키가 저장소에 남아 있을 수 있고 연결 표시는 그대로입니다. 다시 해제해 주세요. ({e} / {restore_err})"
                )),
                Ok(()) if had_old => internal(format!(
                    "연결 표시 삭제에 실패해 키를 복원했습니다. 기존 연결은 그대로이니 다시 해제해 주세요. ({e})"
                )),
                Ok(()) => internal(format!(
                    "연결 표시 삭제에 실패했습니다. 키는 이미 없으니 다시 해제해 주세요. ({e})"
                )),
                Err(restore_err) => internal(format!(
                    "연결 표시 삭제에 실패했고 키 복원도 실패했습니다. 키는 삭제됐지만 연결 표시는 남아 있습니다. 연결 해제를 다시 눌러 표시를 지워 주세요. ({e} / {restore_err})"
                )),
            });
        }
        wipe_opt_string(&mut old_key);
        // 사후 검증(EA2): 원래 없던 키, 삭제 확정, 삭제 뒤 잔존
        // (외부 재삽입 등), 확정 불가를 구분해 단정하지 않는다.
        // EW2 결함3: 삭제·표시 삭제 완료 뒤 DB 조회가 실패하면
        // 성공을 실패로 보고하지 않고 unknown으로 강등하며,
        // 의도 정리는 아래에서 보장한다.
        let after_probe = match self.key_snapshot_locked(def) {
            Ok((_state, after)) => Some(after.probe),
            Err(e) => {
                crate::diag_log(&format!(
                    "[pickzero] {} 삭제 사후 검증 조회 실패, unknown으로 보고합니다: {e}",
                    def.id
                ));
                None
            }
        };
        let key_delete_state = match (&after_probe, delete_outcome) {
            (None, _) => "unknown",
            (Some(KeyProbe::Present(_)), _) => "remaining",
            (Some(KeyProbe::Unreadable), _) => "unknown",
            (Some(KeyProbe::Empty | KeyProbe::Absent), KeyDeleteOutcome::Deleted) => "deleted",
            (Some(KeyProbe::Empty | KeyProbe::Absent), _) => "absent",
        };
        self.clear_key_intent(def);
        Ok(DeleteKeyResult {
            connected: false,
            key_deleted: key_delete_state == "deleted",
            key_delete_state: key_delete_state.to_string(),
        })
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
                models_truncated: false,
                cloud_excluded: 0,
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
        // 업체 존재 검사는 저비용이라 게이트보다 먼저 한다(EQ2 결함3).
        let def = Self::def(provider)?;
        // 준비 구간(후보 순위·차단 판정·기록)부터 작업 게이트로
        // 계수한다(EN2 N1): 리스 획득 전 구간이 닫기 확인에
        // 보이지 않으면 준비 중 종료 판정 뒤에도 실호출로 간다.
        let gate = self.begin_send_op()?;
        let mock = self.mock_active()?;
        // 점수·후보 순서를 남기기 위해 general 기준으로 순위 매긴다.
        let ranked = chat::rank(self.candidates(mock)?, "general", &[], false);
        let candidate = ranked
            .iter()
            .find(|c| c.def.id == def.id)
            .cloned()
            .ok_or_else(|| invalid("모르는 업체입니다. 업체 목록에서 골라 주세요."))?;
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
            // BR2: 확인하면 진행 가능한 조건부 차단 표식을 단다.
            return Err(crate::error::cost_confirmable(format!(
                "{}은(는) 무료가 보장되지 않는 조건부 업체입니다. 테스트 호출도 비용이 생길 수 있어 확인(confirm)해야 합니다.",
                def.name
            )));
        }
        // 비활성·쿨다운·한도 초과: 테스트로도 다시 호출하지 않는다(C3).
        // DQ2: 차단 사유마다 오류 코드를 함께 실어 화면 복구
        // 목적지(비활성=AI 연결, 쿨다운·한도=한도, 폴백=도움말)가
        // 누락되지 않게 한다. 코드 집합은 기존 30종 안에서만 쓴다.
        let blocked_message = match &candidate.excluded {
            // 비활성 코드는 구조화 사유 그대로 보존한다(EQ2 결함9):
            // PAYMENT_REQUIRED·KEY_INVALID를 NOT_CONNECTED로 뭉개지 않는다.
            Some(Excluded::Disabled(reason)) => Some((
                reason.error_code(),
                format!(
                    "비활성 상태라 테스트 호출을 하지 않았습니다. {} 키를 다시 등록하면 풀립니다.",
                    reason.message
                ),
            )),
            Some(Excluded::Cooldown(until)) => Some((
                "QUOTA_EXCEEDED",
                format!(
                    // UTC 원문 대신 내 PC 시간으로 표시한다(SU9).
                    "한도 쿨다운 중이라 테스트 호출을 하지 않았습니다. {} 이후 다시 시도할 수 있습니다.",
                    format_iso_local(until)
                ),
            )),
            Some(Excluded::QuotaExceeded) => Some((
                "QUOTA_EXCEEDED",
                "한도에 도달했거나 토큰 여유분이 부족해 테스트 호출을 하지 않았습니다. 한도가 다시 채워진 뒤 시도해 주세요."
                    .to_string(),
            )),
            Some(Excluded::ManifestFallback) => Some((
                "MANIFEST_FALLBACK",
                "업체 정보 검증 실패로 이 업체를 안전 폴백 격리 중이라 테스트를 하지 않았습니다. 다른 업체는 정상 사용할 수 있습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요."
                    .to_string(),
            )),
            _ => None,
        };
        if let Some((code, message)) = blocked_message {
            record_test("blocked", 0, None)?;
            return Ok(TestResult {
                ok: false,
                kind: "blocked".to_string(),
                error_code: Some(code.to_string()),
                latency_ms: 0,
                model: candidate.model.clone(),
                message,
            });
        }
        // 호출 전 준비(비용가드·키·한도 예약)와 호출 뒤 기록은 일반/
        // 비교/스트리밍과 같은 코어다. 테스트만 다른 점(조건부 confirm
        // 검사, 키 문구, 성공 시 비활성까지 복구, history 미기록)은
        // 옵션과 반환 변환으로만 남긴다.
        // 업체 테스트도 동시 제한 1슬롯 리스를 잡는다(BE2). 리스
        // 없이 N개가 동시에 실호출되는 경계를 막고, 전송·스트림과
        // 합산 상한을 공유한다. 가드는 호출·기록이 끝날 때까지 산다.
        let lease_guard = match self.acquire_slot_lease_gated(
            Some(gate),
            self.next_request_id("testlease"),
            1,
            None,
            "지금 다른 전송이 진행 중이라 테스트를 시작할 수 없습니다. 진행 중인 전송이 끝난 뒤 다시 시도해 주세요.",
        ) {
            Ok(guard) => guard,
            Err(e) => {
                if e.starts_with("STREAM_LIMIT:") {
                    record_test("blocked", 0, None)?;
                }
                return Err(e);
            }
        };
        let test_prompt = "연결 테스트입니다. 한 단어로만 답하세요.";
        let keys = Arc::clone(&self.keys);
        let key_resolver = move |provider: &str| keys.get(provider);
        let prepared = match chat::prepare_attempt(
            &self.db,
            &candidate,
            &ctx,
            "provider_test",
            test_prompt,
            1,
            mock,
            Some(&key_resolver),
            &chat::PrepareOptions {
                purpose: "test",
                guard_confirm: confirm,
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
                        kind: "blocked".to_string(),
                        // 한도 사전검사 차단의 목적지는 한도 화면이다(DQ2).
                        error_code: Some("QUOTA_EXCEEDED".to_string()),
                        latency_ms: 0,
                        model: candidate.model.clone(),
                        message: format!(
                            "한도 사전검사에서 막아 테스트 호출을 하지 않았습니다. {}",
                            blocked.message
                        ),
                    }),
                    // 호출 직전 재조회에서 비활성·쿨다운이면 테스트도
                    // 호출하지 않고 ok:false로 알린다(T2).
                    chat::BlockedStage::Health => Ok(TestResult {
                        ok: false,
                        kind: "blocked".to_string(),
                        // 비활성·쿨다운 재조회 차단(DQ2): 메시지에
                        // 등록 코드 접두사가 있으면 그 코드를, 없으면
                        // 쿨다운 문구로 한도/연결 목적지를 가른다.
                        error_code: Some(
                            crate::error::ERROR_CODES
                                .iter()
                                .copied()
                                .find(|code| blocked.message.starts_with(&format!("{code}:")))
                                .unwrap_or(if blocked.message.contains("쿨다운") {
                                    "QUOTA_EXCEEDED"
                                } else {
                                    "NOT_CONNECTED"
                                })
                                .to_string(),
                        ),
                        latency_ms: 0,
                        model: candidate.model.clone(),
                        message: blocked.message,
                    }),
                    _ => Err(blocked.message),
                };
            }
        };
        // 리스를 잃었으면 호출하지 않고 cancelled로 마감한다(DF2).
        if lease_guard.lease_lost() {
            let _ = chat::record_outcome(
                &self.db,
                &candidate,
                &chat::RecordParams {
                    ctx: &ctx,
                    usage_id: prepared.usage_id,
                    usage_status: if mock { "mock" } else { "cancelled" },
                    http_status: None,
                    latency_ms: 0,
                    tokens_est: Some(prepared.input_tokens),
                    kind: "cancelled",
                    mock,
                    health: chat::HealthAction::None,
                    transition: None,
                    snapshot_verified: prepared.snapshot_verified,
                    specialty: "provider_test",
                    cancel_token: None,
                    history: None,
                },
            );
            return Err(err(
                "CANCELLED",
                "동시 전송 리스를 잃어 테스트를 취소했습니다. 다시 시도해 주세요.",
            ));
        }
        let started = Instant::now();
        let test_messages = [ChatMessage::user(test_prompt)];
        let result = chat::call_candidate(
            &candidate,
            &test_messages,
            prepared.api_key.as_deref(),
            mock,
        );
        // 업체 테스트는 부분 답변을 표시하지 않으므로 상한 초과 구제분도
        // 기존처럼 ANSWER_TOO_LARGE 실패로 취급한다(DA2 결함3).
        let result = match result {
            Ok(outcome) if outcome.over_limit => Err(chat::CallError::answer_too_large(
                candidate.def.name,
                Some(200),
            )
            .with_usage(outcome.usage)),
            other => other,
        };
        let latency_ms = started.elapsed().as_millis() as i64;
        // 호출 도중 리스를 잃었으면 성공·실패로 기록하지 않는다
        // (DF2, 상한 초과 중복 실행 방지). 취소로 마감한다.
        if lease_guard.lease_lost() {
            let (http_status, received_est, sent, usage) = match &result {
                Ok(outcome) => (
                    Some(200),
                    quota::estimate_tokens(&outcome.text),
                    true,
                    outcome.usage,
                ),
                Err(error) => (
                    error.http_status.map(|status| status as i64),
                    0,
                    error.sent,
                    error.usage,
                ),
            };
            let _ = chat::record_outcome(
                &self.db,
                &candidate,
                &chat::RecordParams {
                    ctx: &ctx,
                    usage_id: prepared.usage_id,
                    usage_status: if mock { "mock" } else { "cancelled" },
                    http_status,
                    latency_ms,
                    tokens_est: Some(chat::cancel_tokens(
                        prepared.input_tokens,
                        received_est,
                        mock,
                        sent,
                        usage,
                    )),
                    kind: "cancelled",
                    mock,
                    health: chat::HealthAction::None,
                    transition: None,
                    snapshot_verified: prepared.snapshot_verified,
                    specialty: "provider_test",
                    cancel_token: None,
                    history: None,
                },
            );
            return Err(err(
                "CANCELLED",
                "동시 전송 리스를 잃어 테스트를 취소했습니다. 이미 보낸 요청은 한도가 쓰였을 수 있습니다.",
            ));
        }
        match result {
            Ok(outcome) => {
                let text = outcome.text;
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
                        tokens_est: Some(chat::success_tokens(
                            prepared.input_tokens,
                            quota::estimate_tokens(&text),
                            mock,
                            outcome.usage,
                        )),
                        kind: "success",
                        mock,
                        health: if mock {
                            chat::HealthAction::None
                        } else {
                            chat::HealthAction::ClearHealth {
                                expected_disabled: prepared.disabled_before.clone(),
                                expected_cooldown: prepared.cooldown_before.clone(),
                            }
                        },
                        transition: None,
                        snapshot_verified: prepared.snapshot_verified,
                        specialty: "provider_test",
                        cancel_token: None,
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
                    kind: "success".to_string(),
                    error_code: None,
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
                        tokens_est: Some(chat::failure_tokens(
                            prepared.input_tokens,
                            0,
                            mock,
                            &error,
                        )),
                        kind: "failed",
                        mock,
                        health: chat::HealthAction::None,
                        transition: if mock { None } else { Some(&error) },
                        snapshot_verified: prepared.snapshot_verified,
                        specialty: "provider_test",
                        cancel_token: None,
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
                    kind: "failed".to_string(),
                    // DQ2: 호출 실패 코드(키·결제·한도 등)를 실어
                    // 화면 목적지가 메시지 파싱 없이 정해지게 한다.
                    error_code: Some(crate::error::normalize_error_code(error.code).to_string()),
                    latency_ms,
                    model: candidate.model.clone(),
                    message: error.message,
                })
            }
        }
    }
}
