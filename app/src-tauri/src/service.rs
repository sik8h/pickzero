//! IPC 명령의 실제 로직. Tauri 명령(commands.rs)은 얇은 껍데기만 둔다.
//! 모의 모드: settings.mock_mode(개발자 모드 게이트) 또는
//! 환경변수 이름은 이름 변경(0.6.4) 뒤에도 호환성을 위해 유지한다.
//! 환경변수 FREEAIHUB_MOCK=1(개발 빌드이거나 개발자 모드가
//! 켜진 경우에만 유효, 0.6.2 보안 감사 L1)이면 네트워크 없이
//! 모의 답변/테스트를 하고, 연결된 것으로 표시하며 한도를 쓰지 않는다.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

use crate::chat::{self, Candidate, ChatMessage, Excluded};
use crate::classify;
use crate::db::{
    cooldown_active, format_iso_local, now_unix, utc_day_start_unix_at, utc_month_start_unix_at, Db,
    RoutingStats,
};
use crate::error::{err, internal, invalid, ApiResult};
use crate::guard;
use crate::keys::{last4, wipe_opt_string, KeyDeleteOutcome, KeyProbe, KeyStore};
use crate::manifest;
use crate::mcp::{self, McpEntryView, McpState};
use crate::memory::{self, MemoryClearResult, MemoryView, Onboarding};
use crate::providers::{self, ProviderDef};
use crate::quota::{self, QuotaLimits};
use crate::sensitive;
use crate::stream::{CancelRegistry, CancelToken};
use crate::types::*;

/// 번들 매니페스트 로드 결과. manifests는 격리 업체를 뺀 정상 업체만
/// 담고, warning은 앱 전체 배너(app_info), provider_warnings는 업체별
/// 배너(격리·30일 재확인)다.
pub struct ManifestLoad {
    pub manifests: Vec<serde_json::Value>,
    pub warning: Option<String>,
    pub provider_warnings: HashMap<String, String>,
    /// verifiedAt 30일 재확인 고지(차단 아님). 격리 경고와 같은
    /// 필드에 섞으면 카드·마법사가 폴백 차단으로 오표시하므로
    /// manifest_notice로 분리한다(RQ 결함1).
    pub provider_notices: HashMap<String, String>,
    /// warning이 전 업체 행에 적용되는지(JSON 구조 파손 등 전역 실패).
    pub warning_applies_to_all: bool,
}

/// 번들 매니페스트(include_str! 내장)를 업체별로 파싱·검증하고 코드표와
/// 대조한다(DK2 결함4·5). 실패한 업체만 격리해 목록에서 빼고 나머지
/// 업체는 정상 동작한다. providers::fallback_warning(업체 표 도출
/// 경고)을 manifest_warning 배너로 연결하고, verifiedAt 30일 초과
/// 재확인 경고도 진단 로그만이 아니라 배너로 화면까지 보낸다.
/// 격리 업체의 한도·경고·초기화 표기는 코드 폴백표로 유지한다.
pub fn load_manifests() -> ManifestLoad {
    let analysis = manifest::bundled_analysis();
    let mut provider_warnings: HashMap<String, String> = HashMap::new();
    let mut isolated: Vec<String> = analysis.isolated_ids.clone();
    // 코드표 대조는 격리 업체를 뺀 정상 업체끼리만 한다. 격리 업체의
    // 차단 표(빈 주소·모델)와 매니페스트를 대조하면 같은 실패가
    // 중복 오류로 번진다.
    let raw = manifest::bundled_raw_manifests().unwrap_or_default();
    let kept_raw: Vec<serde_json::Value> = raw
        .iter()
        .filter(|m| {
            m.get("id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| {
                    manifest::KNOWN_PROVIDER_IDS.contains(&id)
                        && !isolated.iter().any(|isolated_id| isolated_id == id)
                })
        })
        .cloned()
        .collect();
    let kept_ids: Vec<&str> = kept_raw
        .iter()
        .filter_map(|m| m.get("id").and_then(serde_json::Value::as_str))
        .collect();
    let code_entries: Vec<manifest::CodeEntry> = manifest::code_entries_from_providers()
        .into_iter()
        .filter(|entry| kept_ids.contains(&entry.id))
        .collect();
    let cross_errors = manifest::cross_check_against_code(&kept_raw, &code_entries);
    let mut global_cross_errors: Vec<String> = Vec::new();
    let mut cross_isolated: Vec<String> = Vec::new();
    for error in &cross_errors {
        // "{id}: ..." 형태면 그 업체만 격리하고, 아니면 전역 경고로 둔다.
        let attributed = manifest::KNOWN_PROVIDER_IDS.iter().find(|id| {
            error
                .strip_prefix(**id)
                .is_some_and(|rest| rest.starts_with(": "))
        });
        match attributed {
            Some(id) => {
                if !cross_isolated.iter().any(|isolated_id| isolated_id == id) {
                    cross_isolated.push(id.to_string());
                }
                if !isolated.iter().any(|isolated_id| isolated_id == id) {
                    isolated.push(id.to_string());
                }
            }
            None => global_cross_errors.push(error.clone()),
        }
    }
    let manifests: Vec<serde_json::Value> = kept_raw
        .into_iter()
        .filter(|m| {
            m.get("id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| !isolated.iter().any(|isolated_id| isolated_id == id))
        })
        .collect();
    // 업체별 격리 배너: 무엇이 막혔고 무엇은 되는지, 키·설정은
    // 지워지지 않았음을 명시한다(경고 문구 강화, DK2 결함4).
    for id in manifest::KNOWN_PROVIDER_IDS {
        if !isolated.iter().any(|isolated_id| isolated_id == id) {
            continue;
        }
        let detail: Vec<&str> = analysis
            .errors
            .iter()
            .chain(cross_errors.iter())
            .filter(|error| {
                error
                    .strip_prefix(id)
                    .is_some_and(|rest| rest.starts_with(": "))
            })
            .map(String::as_str)
            .collect();
        let detail_text = if detail.is_empty() {
            String::new()
        } else {
            format!(" ({})", detail.join("; "))
        };
        provider_warnings.insert(
            id.to_string(),
            format!(
                "업체 정보(매니페스트) 검증에 실패해 이 업체만 격리 차단했습니다. 다른 업체는 정상 사용할 수 있습니다. 저장된 키·설정은 지워지지 않았습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요.{detail_text}"
            ),
        );
    }
    // verifiedAt 30일 초과 재확인 경고(DK2 결함5): 차단하지 않되
    // 배너로 화면까지 도달하게 한다. 격리 경고(provider_warnings)와
    // 섞지 않고 고지(provider_notices)로 분리한다(RQ 결함1: 같은
    // 필드면 30일 경과 시점부터 전 업체가 폴백 차단으로 오표시됨).
    let mut provider_notices: HashMap<String, String> = HashMap::new();
    let stale = manifest::bundled_verified_at_warnings();
    for warning in &stale {
        crate::diag_log(&format!("PickZero 매니페스트 재확인 경고: {warning}"));
        if let Some(id) = manifest::KNOWN_PROVIDER_IDS.iter().find(|id| {
            warning
                .strip_prefix(**id)
                .is_some_and(|rest| rest.starts_with(": "))
        }) {
            let banner = format!(
                "공식 한도·모델 확인일이 30일을 넘었습니다. 차단하지는 않지만 한도·모델·과금 조건이 바뀌었을 수 있으니, 결제수단이 등록된 계정은 자동 과금 위험을 포함해 업체 공식 안내를 다시 확인해 주세요. ({warning})"
            );
            provider_notices
                .entry(id.to_string())
                .and_modify(|existing| {
                    existing.push(' ');
                    existing.push_str(&banner);
                })
                .or_insert(banner);
        }
    }
    // 앱 전체 배너: 업체 표 도출 경고(fallback_warning 호출처 연결)와
    // 전역 대조 오류, 30일 재확인 요약을 합친다.
    let mut parts: Vec<String> = Vec::new();
    if let Some(warning) = providers::fallback_warning() {
        parts.push(warning.to_string());
    }
    if !cross_isolated.is_empty() {
        parts.push(format!(
            "업체 정보(매니페스트) 정본 대조에 실패한 업체만 격리 차단했습니다: {}. 나머지 업체는 정상 사용할 수 있습니다.",
            cross_isolated.join(", ")
        ));
    }
    // id 없는 항목·모르는 id 항목은 업체 행에 실을 수 없어 종전에는
    // 무경고로 버려졌다(RQ 결함9). 격리 업체 행에 이미 실린 오류를
    // 빼고 남은 분석 오류를 전역 배너로 표면화한다.
    let unattributed: Vec<&String> = analysis
        .errors
        .iter()
        .filter(|error| {
            !manifest::KNOWN_PROVIDER_IDS.iter().any(|id| {
                isolated.iter().any(|isolated_id| isolated_id == id)
                    && error
                        .strip_prefix(id)
                        .is_some_and(|rest| rest.starts_with(": "))
            })
        })
        .collect();
    if !unattributed.is_empty() && !analysis.global_failure {
        parts.push(format!(
            "업체 정보(매니페스트)에 업체 행으로 표시할 수 없는 항목이 있어 그 항목만 버렸습니다. 알려진 업체는 정상 사용할 수 있습니다. ({})",
            unattributed
                .iter()
                .map(|error| error.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    if !global_cross_errors.is_empty() {
        parts.push(format!(
            "업체 정보(매니페스트) 코드표 대조에 실패했습니다. ({})",
            global_cross_errors.join("; ")
        ));
    }
    if !stale.is_empty() {
        parts.push(format!(
            "공식 한도·모델 확인일이 30일을 넘은 업체가 있습니다. 차단하지는 않지만 한도·모델·과금 조건이 바뀌었을 수 있으니 업체 공식 안내를 다시 확인해 주세요. ({})",
            stale.join("; ")
        ));
    }
    let warning = if parts.is_empty() {
        None
    } else {
        let warning = parts.join(" ");
        crate::diag_log(&format!("PickZero {warning}"));
        Some(warning)
    };
    ManifestLoad {
        manifests,
        warning,
        provider_warnings,
        provider_notices,
        warning_applies_to_all: analysis.global_failure,
    }
}

/// `FREEAIHUB_MOCK` 환경변수가 실제로 모의를 켤 수 있는지(0.6.2
/// 보안 감사 L1). 릴리스 빌드에서는 개발자 모드가 꺼져 있으면
/// 환경변수만으로 모의가 켜지지 않는다(표시 게이트 유지).
/// 개발(debug) 빌드는 개발 실행 편의를 위해 그대로 허용한다.
fn mock_env_effective(mock_env: bool, developer_mode: bool, debug_build: bool) -> bool {
    mock_env && (debug_build || developer_mode)
}

/// 동시 스트림 상한. 넘으면 STREAM_LIMIT로 거절한다(한도·연결 폭주 방지).
/// 프로세스 안 카운터와 DB 리스(stream_leases)를 함께 써서 앱을 2개
/// 실행해도 합산 상한을 넘지 않는다.
pub const MAX_CONCURRENT_STREAMS: usize = 2;

/// 전송 준비 구간 admitted 상한(EQ2 결함1). 실호출은 리스
/// MAX_CONCURRENT_STREAMS가 묶지만, 검증·분류·민감정보 검사·
/// 차단기록은 리스 전에 일어나 IPC 게이트를 우회한 내부 호출로도
/// 무한히 쌓일 수 있었다. begin_send_op 진입 자체를 이 수로
/// 묶고 초과분은 STREAM_LIMIT로 즉시 거부한다. IPC SEND_GATE
/// (실행 4)보다 크게 잡아 정상 경로에서는 게이트가 먼저 닿고,
/// 이 상한은 내부·우회 경로의 백스톱이다.
pub const MAX_SEND_ADMITTED: usize = 8;

/// DB 전송 리스 만료(초, BE2). 살아 있는 전송·업체 테스트는
/// 하트비트(LEASE_HEARTBEAT_SECS 간격)로 만료를 연장하므로 짧게
/// 잡아도 진행 중 리스가 먼저 만료되지 않고, 스트림 중 앱이
/// 종료돼 반납을 못 해도 최대 이 시간 뒤 자동 회수된다(옛 1800초
/// 잔존으로 재실행 뒤 최대 30분 전송이 잠기던 문제 차단).
pub const STREAM_LEASE_TTL_SECS: i64 = 120;

/// 리스 하트비트 간격(초). TTL의 1/12이라 갱신 실패를 빨리
/// 알아채고 만료 전에 재시도·취소할 여유가 있다(DF2).
const LEASE_HEARTBEAT_SECS: u64 = 10;

/// 갱신 실패가 이만큼 이어지면 만료(TTL) 전에 작업을 취소한다(초).
/// 마지막 성공 뒤 TTL이 지나면 다른 프로세스가 슬롯을 가져가 상한을
/// 넘는 중복 실행이 된다. 취소 시점에 진행 중인 비스트림 호출이
/// 최대 타임아웃(60초)까지 더 가도 만료(120초) 전에 끝나도록
/// 50초에서 멈춘다(50+60<120, DF2).
const LEASE_CANCEL_AFTER_SECS: u64 = 50;

/// 리스 하트비트 설정(시험 주입용 분리).
struct LeaseHeartbeatConfig {
    interval: std::time::Duration,
    retry: std::time::Duration,
    ttl_secs: i64,
    cancel_after: std::time::Duration,
}

impl Default for LeaseHeartbeatConfig {
    fn default() -> Self {
        Self {
            interval: std::time::Duration::from_secs(LEASE_HEARTBEAT_SECS),
            retry: std::time::Duration::from_secs(1),
            ttl_secs: STREAM_LEASE_TTL_SECS,
            cancel_after: std::time::Duration::from_secs(LEASE_CANCEL_AFTER_SECS),
        }
    }
}

/// 리스 하트비트 스레드 가드. 떨어질 때 스레드를 멈추고 합류한다.
///
/// 갱신 실패를 무음으로 넘기지 않는다(DF2): 실패하면 1초 간격으로
/// 재시도하고 진단 로그를 남기며, 마지막 성공 뒤 cancel_after가
/// 지나면(만료 전) lost를 세우고 취소 토큰을 걸어 작업을 멈춘다.
/// 갱신 행 수가 슬롯 수와 다르면 리스를 이미 잃은 것이라 즉시
/// 같은 조치를 한다.
struct LeaseHeartbeat {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    /// 스레드를 실제로 띄웠는지(RP 결함15). spawn 실패를 무음으로
    /// 넘기면 하트비트 없는 리스가 TTL(120초) 만료 뒤 슬롯을
    /// 빼앗긴 채 작업이 계속된다. 획득 쪽이 이 값을 보고 리스를
    /// 반납하고 시작을 거부한다.
    started: bool,
}

impl LeaseHeartbeat {
    fn start(
        db: Arc<Db>,
        lease_id: String,
        slots: usize,
        lost: Arc<AtomicBool>,
        cancel: Option<CancelToken>,
    ) -> Self {
        Self::start_with(
            db,
            lease_id,
            slots,
            lost,
            cancel,
            LeaseHeartbeatConfig::default(),
        )
    }

    fn start_with(
        db: Arc<Db>,
        lease_id: String,
        slots: usize,
        lost: Arc<AtomicBool>,
        cancel: Option<CancelToken>,
        config: LeaseHeartbeatConfig,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let lost_on_panic = Arc::clone(&lost);
        let lost_on_spawn_fail = Arc::clone(&lost);
        let cancel_on_panic = cancel.clone();
        let cancel_on_spawn_fail = cancel.clone();
        let handle = std::thread::Builder::new()
            .name("pickzero-lease-heartbeat".to_string())
            .spawn(move || {
            // 하트비트 본체 패닉(RP 결함15): 잡지 않으면 lost가
            // 서지 않아 리스 만료 뒤 슬롯이 탈취돼도 작업이
            // 계속된다. 패닉 시 리스 상실과 같은 조치(취소)를 한다.
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut last_success = Instant::now();
            let mut next_due = config.interval;
            let mut waited = std::time::Duration::ZERO;
            let mut failing = false;
            while !stop_flag.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(10));
                waited += std::time::Duration::from_millis(10);
                // 실패가 만료 전 취소 기준을 넘으면 작업을 멈춘다.
                if last_success.elapsed() >= config.cancel_after {
                    lost.store(true, Ordering::SeqCst);
                    if let Some(token) = &cancel {
                        token.cancel();
                    }
                    crate::diag_log(
                        "[pickzero] 전송 리스 갱신이 계속 실패해 만료 전에 작업을 취소했습니다.",
                    );
                    // lost+취소 뒤에는 갱신을 중단하고 루프를 끝낸다(EH2):
                    // 취소된 작업의 리스를 계속 연장하면 슬롯이 묶이고,
                    // 만료 뒤 갱신이 부활 경로가 될 수 있다.
                    break;
                }
                if waited < next_due {
                    continue;
                }
                waited = std::time::Duration::ZERO;
                match db.lease_renew(&lease_id, config.ttl_secs) {
                    Ok(changed) if changed == slots => {
                        last_success = Instant::now();
                        next_due = config.interval;
                        if failing {
                            failing = false;
                            crate::diag_log("[pickzero] 전송 리스 갱신이 회복됐습니다.");
                        }
                    }
                    Ok(changed) => {
                        // 행이 사라졌거나 일부만 남았다: 리스를 잃었다.
                        lost.store(true, Ordering::SeqCst);
                        if let Some(token) = &cancel {
                            token.cancel();
                        }
                        crate::diag_log(&format!(
                            "[pickzero] 전송 리스를 잃어 작업을 취소했습니다(갱신 {changed}/{slots}행)."
                        ));
                        break;
                    }
                    Err(e) => {
                        if !failing {
                            failing = true;
                            crate::diag_log(&format!(
                                "[pickzero] 전송 리스 갱신 실패, 재시도합니다: {e}"
                            ));
                        }
                        next_due = config.retry;
                    }
                }
            }
            }));
            if run.is_err() {
                lost_on_panic.store(true, Ordering::SeqCst);
                if let Some(token) = &cancel_on_panic {
                    token.cancel();
                }
                crate::diag_log(
                    "[pickzero] 전송 리스 하트비트가 중단돼 작업을 취소했습니다.",
                );
            }
            });
        match handle {
            Ok(handle) => Self {
                stop,
                handle: Some(handle),
                started: true,
            },
            Err(e) => {
                // spawn 패닉·실패(RP 결함15): 리스를 잃은 것으로
                // 표시하고 획득 쪽이 반납·거부하게 한다.
                lost_on_spawn_fail.store(true, Ordering::SeqCst);
                if let Some(token) = &cancel_on_spawn_fail {
                    token.cancel();
                }
                crate::diag_log(&format!(
                    "[pickzero] 전송 리스 하트비트를 시작하지 못했습니다: {e}"
                ));
                Self {
                    stop,
                    handle: None,
                    started: false,
                }
            }
        }
    }
}

impl Drop for LeaseHeartbeat {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// 동시 제한 슬롯 리스 가드(BE2 공용). 일반/비교 전송·스트림·업체
/// 테스트가 같은 합산 상한(MAX_CONCURRENT_STREAMS)을 공유한다.
/// Drop에서 하트비트를 먼저 멈춘 뒤 취소 등록(세대 일치 시에만)·
/// DB 리스·프로세스 카운터를 반납한다(반납 뒤 갱신이 리스 상실로
/// 오인되지 않게).
struct SlotLeaseGuard {
    db: Arc<Db>,
    lease_id: String,
    active_streams: Arc<AtomicUsize>,
    /// 진행 중 작업 수(전송 1건=1). 슬롯 수와 분리해 비교 전송
    /// (슬롯 전부 점유)이 닫기 확인에 여러 건으로 보이지 않게 한다(DN2 결함2).
    active_jobs: Arc<AtomicUsize>,
    /// 전송 admitted 계수(EQ2 결함1). 준비 구간 게이트에서
    /// 인계받은 경우에만 있으며 Drop에서 반납한다.
    send_admitted: Option<Arc<AtomicUsize>>,
    slots: usize,
    cancel: Option<(Arc<CancelRegistry>, String, CancelToken)>,
    lost: Arc<AtomicBool>,
    heartbeat: Option<LeaseHeartbeat>,
}

impl SlotLeaseGuard {
    /// 하트비트가 리스 상실·갱신 지속 실패를 감지했는지(DF2).
    /// 취소 토큰이 없는 경로(업체 테스트)가 기록 전에 확인한다.
    fn lease_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }
}

impl Drop for SlotLeaseGuard {
    fn drop(&mut self) {
        // 반납 단계 하나의 패닉이 카운터 반납까지 막으면 active_jobs가
        // 영원히 남아 닫기 확인·종료 대기가 끝나지 않는다(EN2 N8).
        // 각 단계를 따로 잡아내고 카운터는 마지막에 반드시 반납한다.
        let heartbeat = self.heartbeat.take();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(heartbeat)));
        if let Some((cancels, request_id, token)) = &self.cancel {
            let cancels = Arc::clone(cancels);
            let request_id = request_id.clone();
            let token = token.clone();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                cancels.unregister_if_matches(&request_id, &token);
            }));
        }
        let db = Arc::clone(&self.db);
        let lease_id = self.lease_id.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // 해제 실패 무음 금지(RP 결함15): 한 번 재시도하고,
            // 그래도 실패하면 진단 로그를 남긴다(잔존 리스는
            // TTL 만료로 회수되지만 원인은 남아야 한다).
            if let Err(e) = db.send_lease_release_slots(&lease_id) {
                std::thread::sleep(std::time::Duration::from_millis(50));
                if let Err(e2) = db.send_lease_release_slots(&lease_id) {
                    crate::diag_log(&format!(
                        "[pickzero] 전송 리스 해제에 실패했습니다(만료 회수 대기): {e} / 재시도: {e2}"
                    ));
                }
            }
        }));
        self.active_streams.fetch_sub(self.slots, Ordering::SeqCst);
        self.active_jobs.fetch_sub(1, Ordering::SeqCst);
        if let Some(counter) = &self.send_admitted {
            counter.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// 작업 게이트 가드(EN2 A·N1). 전송 준비·업체 테스트 준비·비리스
/// IPC 쓰기처럼 슬롯 리스 계수 밖에 있던 구간도 active_jobs에
/// 계수해 닫기 확인·종료 대기에 보이게 한다. 떨어질 때 반납하며,
/// 리스 획득에 성공하면 계수를 리스 가드로 넘기고(transfer) 이중
/// 계수하지 않는다. 패닉으로 풀려도 Drop이 반납한다(N8).
pub(crate) struct JobGateGuard {
    active_jobs: Option<Arc<AtomicUsize>>,
    /// 전송 admitted 계수(EQ2 결함1). begin_send_op만 채운다.
    send_admitted: Option<Arc<AtomicUsize>>,
}

impl JobGateGuard {
    /// 계수를 슬롯 리스 가드로 넘긴다. 이후 이 가드는 반납하지
    /// 않고, admitted 계수 핸들을 돌려줘 리스 가드가 이어받는다.
    fn transfer(mut self) -> Option<Arc<AtomicUsize>> {
        self.active_jobs = None;
        self.send_admitted.take()
    }
}

impl Drop for JobGateGuard {
    fn drop(&mut self) {
        if let Some(counter) = &self.active_jobs {
            counter.fetch_sub(1, Ordering::SeqCst);
        }
        if let Some(counter) = &self.send_admitted {
            counter.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// 리스 획득 도중 패닉 시 카운터 누수 방지(EN2 N8). 획득 성공 시
/// disarm하고, 그 밖의 모든 경로(오류·패닉)에서 계수를 되돌린다.
struct LeaseCountGuard {
    active_jobs: Arc<AtomicUsize>,
    send_admitted: Option<Arc<AtomicUsize>>,
    active_streams: Arc<AtomicUsize>,
    slots: usize,
    /// true면 active_jobs 계수는 호출 쪽 작업 게이트가 이미 올린
    /// 것이라 실패 시에도 여기서 되돌린다(게이트는 transfer로
    /// 반납 책임을 넘긴 상태). 성공 시 리스 가드가 반납한다.
    armed: bool,
}

impl Drop for LeaseCountGuard {
    fn drop(&mut self) {
        if self.armed {
            self.active_streams.fetch_sub(self.slots, Ordering::SeqCst);
            self.active_jobs.fetch_sub(1, Ordering::SeqCst);
            if let Some(counter) = &self.send_admitted {
                counter.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
}

mod chat_api;
mod misc;
mod ollama;
pub mod provider_api;
mod session;

pub use session::SessionStore;
use session::{validate_conversation_id, SessionGuard, SessionSnapshot};
#[cfg(test)]
pub(crate) use session::{MAX_SESSION_CHARS, MAX_SESSION_MESSAGES};

#[cfg(test)]
use ollama::{detect_ollama_at, parse_ollama_tags};

/// route_preview 응답: 기존 필드 + 분류 결과(classify)를 함께 돌려줘
/// 화면이 classify와 route_preview를 따로 불러 중복 분류하지 않게 한다.
/// 기존 필드는 그대로라 하위호환이다(추가 필드만 생김).
#[derive(serde::Serialize, Clone, Debug)]
pub struct RoutePreviewFull {
    #[serde(flatten)]
    pub preview: RoutePreview,
    pub classify: ClassifyView,
}

impl std::ops::Deref for RoutePreviewFull {
    type Target = RoutePreview;
    fn deref(&self) -> &RoutePreview {
        &self.preview
    }
}

/// chat_send 응답: 기존 ChatResult 필드 + conversation_id(세션 전송 시).
#[derive(serde::Serialize, Clone, Debug)]
pub struct ChatSendResult {
    #[serde(flatten)]
    pub result: ChatResult,
    pub conversation_id: Option<String>,
}

impl std::ops::Deref for ChatSendResult {
    type Target = ChatResult;
    fn deref(&self) -> &ChatResult {
        &self.result
    }
}

/// chat_stream_start 응답: request_id + 세션/분류 정보(추가 필드, 하위호환).
#[derive(serde::Serialize, Clone, Debug)]
pub struct StreamStartResult {
    pub request_id: String,
    pub conversation_id: Option<String>,
    pub specialty: String,
    pub label: String,
    pub classify: ClassifyView,
}

/// 비동기 명령(spawn_blocking)·스트리밍 스레드가 공유하므로 복제 가능하게 둔다.
#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Db>,
    pub keys: Arc<KeyStore>,
    mock_env: bool,
    manifests: Arc<Vec<serde_json::Value>>,
    manifest_warning: Option<String>,
    /// 업체별 매니페스트 배너(격리·폴백). 행 표시용이다.
    manifest_provider_warnings: Arc<HashMap<String, String>>,
    /// 업체별 30일 재확인 고지(차단 아님). 격리 배너와 분리한다.
    manifest_provider_notices: Arc<HashMap<String, String>>,
    /// manifest_warning을 전 업체 행에 적용할지(전역 실패·시험 폴백).
    manifest_warning_applies_to_all: bool,
    cancels: Arc<CancelRegistry>,
    stream_seq: Arc<AtomicU64>,
    /// 질문 단위 식별자(request_id) 발급 카운터(라우팅 측정용).
    request_seq: Arc<AtomicU64>,
    active_streams: Arc<AtomicUsize>,
    /// 진행 중 작업 수(비교 1건도 1건). 닫기 확인 표시·종료 대기용(DN2 결함2).
    active_jobs: Arc<AtomicUsize>,
    /// 전송 준비 구간 admitted 수(EQ2 결함1, MAX_SEND_ADMITTED).
    send_admitted: Arc<AtomicUsize>,
    /// 종료 마감 진행 중(DN2 결함5·EN2 A). CloseRequested 접수
    /// 시점에 원자적으로 켜고(begin_close_request) 그 뒤에 진행 중
    /// 작업 수를 판정한다. 켜진 동안 새 전송·쓰기 게이트와 새
    /// 전송 리스를 거부해, 종료 판정 뒤 신규 작업이 유입돼 취소·
    /// 기록 마감 없이 종료에 휩쓸리지 않게 한다. 진행 중 작업이
    /// 있어 확인 창을 띄운 경우 사용자가 취소를 고르면
    /// close_after_cancel(confirm=false)이 꺼서 전송이 영구히
    /// 막히지 않게 한다.
    closing: Arc<AtomicBool>,
    /// MCP 상태(ES2): 조회·변경 모두 읽기 잠금으로 들어가 내부
    /// 직렬화(전역 쓰기 잠금+파일 잠금)에 맡긴다. 배타 Mutex를
    /// 파일 잠금 대기 내내 잡으면 목록·동기 IPC가 함께 멈춘다.
    mcp_state: Arc<RwLock<McpState>>,
    /// 메모리 전용 대화 세션(본문 DB 저장 없음).
    sessions: Arc<SessionStore>,
    /// 설정 묶음 저장·읽기 직렬화(BE2). 쓰기는 배타, 읽기는 공유
    /// 잠금이라 settings_get이 저장 중간 조합을 보지 않는다.
    settings_lock: Arc<RwLock<()>>,
    /// 업체별 설정 변경 락(BE2). 키 저장·삭제의 세대 bump+keyring+
    /// DB 메타를 업체 단위로 직렬화해, 동시 실행 시 keyring과 메타가
    /// 엇갈리거나 보상 삭제가 새 키를 지우는 경합을 막는다.
    provider_config_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    /// 분류 모델 로드 상태: 0=미확인(워밍업 전), 1=정상, 2=실패(저하).
    /// app_info가 로드를 직접 유발해 UI를 막지 않도록 워밍업 스레드가
    /// 결과 플래그만 기록한다.
    classifier_status: Arc<AtomicU8>,
    /// 워밍업 시작 시각(RP 결함6). 워밍업이 행(hang)에 걸리면
    /// 상태가 미확인(0)에 영원히 남아 저하 배너가 뜨지 않으므로,
    /// 시작 뒤 상한을 넘겨도 미확인이면 저하로 판정한다.
    classifier_warmup_started: Arc<Mutex<Option<Instant>>>,
    /// 워밍업 실행 청구(RP 결함5). Once는 spawn 패닉 시 오염돼
    /// 재시도가 영원히 막히므로 CAS 청구로 바꾸고, spawn 실패 시
    /// 청구를 풀어 다음 호출이 다시 시도할 수 있게 한다.
    classifier_warmup_claimed: Arc<AtomicBool>,
    /// 전송 중 창 닫기 요청이 백엔드에 접수된 시각(DI2). CloseRequested
    /// 핸들러만 세우고, app_close_after_cancel(confirm=true)은 이
    /// 표식이 유효 기간 안에 있을 때만 종료 경로를 연다. 확인 창을
    /// 거치지 않은 IPC 직접 호출로는 앱을 닫을 수 없다.
    close_requested_at: Arc<Mutex<Option<Instant>>>,
    /// 닫기 시도 세대(RP 결함3·4). 접수·취소·확정·마감 시작마다
    /// 올려, 옛 닫기 시도의 감시 스레드·재실행 재개가 새 시도를
    /// 건드리지 않게 한다.
    close_generation: Arc<AtomicU64>,
    /// 마지막 닫기 접수·마감 시작 시각(RP 결함3). 작업 0건 닫기가
    /// 완료되지 않아 closing만 남은 경우, 유예 뒤 재실행이 게이트를
    /// 다시 열어 창을 띄울 수 있게 한다.
    close_started_at: Arc<Mutex<Option<Instant>>>,
}

/// 분류 워밍업 실행+상태 기록(DN2 결함7). 패닉을 잡아 저하(2)로
/// 기록하고 false를 돌려준다. 패닉 원문은 패닉 훅이 따로 남긴다.
fn warmup_with<F: FnOnce() -> bool>(status: &AtomicU8, run: F) -> bool {
    let available = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or(false);
    status.store(if available { 1 } else { 2 }, Ordering::SeqCst);
    available
}

impl AppState {
    pub fn new(db: Db) -> Self {
        Self::with_manifest_load(db, load_manifests())
    }

    pub fn with_manifest_load(db: Db, load: ManifestLoad) -> Self {
        let mut state = Self::with_manifests_and_warning(db, load.manifests, load.warning);
        state.manifest_provider_warnings = Arc::new(load.provider_warnings);
        state.manifest_provider_notices = Arc::new(load.provider_notices);
        state.manifest_warning_applies_to_all = load.warning_applies_to_all;
        state
    }

    pub fn with_manifests(db: Db, manifests: Vec<serde_json::Value>) -> Self {
        // 빈 목록은 폴백 상태로 본다(경고+전 업체 격리 차단).
        let warning = if manifests.is_empty() {
            Some(
                "업체 정보(매니페스트)를 불러오지 못해 안전 폴백 중입니다. 전 업체 호출이 차단되고 한도는 보수적으로 적용됩니다."
                    .to_string(),
            )
        } else {
            None
        };
        Self::with_manifests_and_warning(db, manifests, warning)
    }

    pub fn with_manifests_and_warning(
        db: Db,
        manifests: Vec<serde_json::Value>,
        manifest_warning: Option<String>,
    ) -> Self {
        let mock_env = std::env::var("FREEAIHUB_MOCK")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        Self {
            db: Arc::new(db),
            keys: Arc::new(KeyStore::new()),
            mock_env,
            manifests: Arc::new(manifests),
            manifest_warning,
            manifest_provider_warnings: Arc::new(HashMap::new()),
            manifest_provider_notices: Arc::new(HashMap::new()),
            manifest_warning_applies_to_all: true,
            cancels: Arc::new(CancelRegistry::new()),
            stream_seq: Arc::new(AtomicU64::new(0)),
            request_seq: Arc::new(AtomicU64::new(0)),
            active_streams: Arc::new(AtomicUsize::new(0)),
            active_jobs: Arc::new(AtomicUsize::new(0)),
            send_admitted: Arc::new(AtomicUsize::new(0)),
            closing: Arc::new(AtomicBool::new(false)),
            mcp_state: Arc::new(RwLock::new(McpState::new())),
            sessions: Arc::new(SessionStore::new()),
            settings_lock: Arc::new(RwLock::new(())),
            provider_config_locks: Arc::new(Mutex::new(HashMap::new())),
            classifier_status: Arc::new(AtomicU8::new(0)),
            classifier_warmup_started: Arc::new(Mutex::new(None)),
            classifier_warmup_claimed: Arc::new(AtomicBool::new(false)),
            close_requested_at: Arc::new(Mutex::new(None)),
            close_generation: Arc::new(AtomicU64::new(0)),
            close_started_at: Arc::new(Mutex::new(None)),
        }
    }

    fn manifest_for(&self, def: &ProviderDef) -> Option<&serde_json::Value> {
        self.manifests
            .iter()
            .find(|m| m.get("id").and_then(serde_json::Value::as_str) == Some(def.id))
    }

    /// 이 업체가 매니페스트 폴백·격리 상태인지(EO2 결함2·3).
    /// def.isolated(분석 격리)거나 정상 업체 목록에 없으면 참이다.
    /// cross 대조 전용 오류로 목록에서 빠진 업체도 여기서 격리로
    /// 전파되며, conditional 여부와 무관하다. 30일 재확인 경고만
    /// 있는 업체는 목록에 남아 있어 차단으로 번지지 않는다.
    fn manifest_fallback_for(&self, def: &ProviderDef) -> bool {
        def.isolated || self.manifest_for(def).is_none()
    }

    /// 업체 행에 실을 매니페스트 배너. 업체별 격리 경고가
    /// 우선하고, 전역 실패일 때만 전체 경고를 전 행에 적용한다.
    /// 30일 재확인 고지는 여기 섞지 않는다(RQ 결함1).
    pub fn manifest_warning_for(&self, provider_id: &str) -> Option<String> {
        if let Some(warning) = self.manifest_provider_warnings.get(provider_id) {
            return Some(warning.clone());
        }
        if self.manifest_warning_applies_to_all {
            return self.manifest_warning.clone();
        }
        None
    }

    /// 업체 행에 실을 30일 재확인 고지(차단 아님, RQ 결함1).
    pub fn manifest_notice_for(&self, provider_id: &str) -> Option<String> {
        self.manifest_provider_notices.get(provider_id).cloned()
    }

    /// 앱 시작 백그라운드 분류 모델 워밍업(0.6.0). 임베딩 엔진·프로토타입
    /// 인덱스 로드를 첫 classify 전에 전용 스레드에서 미리 수행한다.
    /// 프로세스당 1회만 실행하고, 실패해도 앱 동작에는 영향이 없다
    /// (분류는 모델 없이도 규칙층으로 동작한다).
    pub fn warmup_classifier(&self) {
        // CAS 청구(RP 결함5): Once.call_once 안에서 spawn이
        // 패닉하면 Once가 오염돼 재시도가 영원히 막히고 시작
        // 경로까지 패닉이 전파된다. 청구를 먼저 잡고, spawn
        // 실패 시 청구를 풀어 다음 호출이 다시 시도한다.
        if self
            .classifier_warmup_claimed
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        *self
            .classifier_warmup_started
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        let status = Arc::clone(&self.classifier_status);
        let claimed = Arc::clone(&self.classifier_warmup_claimed);
        let spawned = std::thread::Builder::new()
            .name("pickzero-classifier-warmup".to_string())
            .spawn(move || {
                let started = Instant::now();
                // 워밍업 패닉도 저하로 표시한다(DN2 결함7): 잡지 않으면
                // 상태가 미확인(0)에 남아 배너가 영원히 뜨지 않는다.
                let available = warmup_with(&status, || {
                    // 중립 문장 1건으로 엔진 로드+프로토타입 구축+추론 경로를 데운다.
                    let _ = classify::classify("안녕하세요");
                    crate::embed::is_available()
                });
                crate::diag_log(&format!(
                    "PickZero 분류 모델 워밍업 완료: {}ms (임베딩 사용 가능: {})",
                    started.elapsed().as_millis(),
                    available
                ));
            });
        if let Err(e) = spawned {
            // spawn 실패는 저하로 표시하고 청구를 풀어 재시도를
            // 허용한다(RP 결함5). 시작 경로는 계속 진행한다.
            self.classifier_status.store(2, Ordering::SeqCst);
            claimed.store(false, Ordering::SeqCst);
            crate::diag_log(&format!(
                "PickZero 분류 모델 워밍업 스레드를 시작하지 못했습니다: {e}"
            ));
        }
    }

    /// 워밍업 행 판정 상한(RP 결함6). 정상 로드는 수 초 안에
    /// 끝나므로, 이 시간을 넘겨 미확인(0)이면 행으로 보고
    /// 저하 배너를 띄운다(전송 자체는 규칙층으로 계속 가능).
    pub const CLASSIFIER_WARMUP_HANG_AFTER: std::time::Duration =
        std::time::Duration::from_secs(120);

    /// 분류 모델 로드 실패(저하) 여부. 워밍업 전 미확인 상태는
    /// false지만, 워밍업 시작 뒤 상한을 넘겨도 미확인이면 행으로
    /// 보고 저하다(RP 결함6: ==2만 보면 행 시 배너가 영원히 없다).
    pub fn classifier_degraded(&self) -> bool {
        match self.classifier_status.load(Ordering::SeqCst) {
            2 => true,
            0 => self
                .classifier_warmup_started
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .map(|started| started.elapsed() >= Self::CLASSIFIER_WARMUP_HANG_AFTER)
                .unwrap_or(false),
            _ => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn set_classifier_status_for_test(&self, status: u8) {
        self.classifier_status.store(status, Ordering::SeqCst);
    }

    /// 진행 중 작업 수(창 닫기 확인 판단용). 작업 수(비교 1건=1건,
    /// 전송·업체 테스트 준비와 비리스 쓰기 포함)와 취소 등록 수 중
    /// 큰 쪽이다(업체 테스트처럼 취소 토큰 없는 작업도 포함).
    /// 슬롯 수(active_streams)로 세면 비교 1건이 슬롯 수만큼
    /// 부풀어 보인다(DN2 결함2).
    pub fn inflight_count(&self) -> usize {
        self.active_jobs
            .load(Ordering::SeqCst)
            .max(self.cancels.len())
    }

    /// 종료 마감(closing) 진행 여부. 단일실행 콜백이 종료 중 창을
    /// 다시 띄우지 않게 보는 데 쓴다(EN2 E).
    pub fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// 종료 마감 플래그 핸들. IPC 게이트가 실행 직전 재검사에
    /// 쓴다(EQ2 결함6, commands.rs blocking_limited).
    pub fn closing_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.closing)
    }

    /// 작업 게이트 진입(EN2 A·N1). 계수를 먼저 올리고 종료
    /// 게이트를 본다: 순서가 반대면 게이트 확인과 계수 사이에
    /// 닫기 판정이 0건으로 끝나 신규 작업이 취소·마감 없이
    /// 종료에 휩쓸릴 수 있다. closing이면 계수를 되돌리고
    /// 거부한다. 반환 가드를 작업이 끝날 때까지 들고 있어야
    /// 하며, 슬롯 리스로 이어지는 경로는 acquire_slot_lease_gated에
    /// 넘겨 계수를 인계한다.
    pub(crate) fn begin_op(&self, code: &str, message: &str) -> ApiResult<JobGateGuard> {
        self.active_jobs.fetch_add(1, Ordering::SeqCst);
        if self.closing.load(Ordering::SeqCst) {
            self.active_jobs.fetch_sub(1, Ordering::SeqCst);
            return Err(err(code, message.to_string()));
        }
        Ok(JobGateGuard {
            active_jobs: Some(Arc::clone(&self.active_jobs)),
            send_admitted: None,
        })
    }

    /// 전송·업체 테스트 준비 구간 게이트. 거부 문구는 리스 단계
    /// 거부와 같게 유지한다(화면 분기는 코드로만 한다).
    pub(crate) fn begin_send_op(&self) -> ApiResult<JobGateGuard> {
        // admitted 상한을 먼저 원자적으로 잡는다(EQ2 결함1).
        // 계수를 올린 뒤 상한을 넘으면 되돌리고 즉시 거부한다.
        if self.send_admitted.fetch_add(1, Ordering::SeqCst) >= MAX_SEND_ADMITTED {
            self.send_admitted.fetch_sub(1, Ordering::SeqCst);
            return Err(err(
                "STREAM_LIMIT",
                "지금 동시에 진행 중인 전송이 많습니다. 진행 중인 전송이 끝난 뒤 다시 보내 주세요."
                    .to_string(),
            ));
        }
        match self.begin_op(
            "STREAM_LIMIT",
            "종료 처리 중이라 새 전송을 시작할 수 없습니다.",
        ) {
            Ok(mut guard) => {
                guard.send_admitted = Some(Arc::clone(&self.send_admitted));
                Ok(guard)
            }
            Err(e) => {
                self.send_admitted.fetch_sub(1, Ordering::SeqCst);
                Err(e)
            }
        }
    }

    /// 비리스 IPC 쓰기군 게이트(EN2 N1). 키 저장·삭제, 설정,
    /// 기록·메모리 삭제처럼 리스 없이 DB·키 저장소를 바꾸는
    /// 작업도 닫기 확인·종료 대기에 보이게 하고, 종료 판정 뒤
    /// 시작된 쓰기가 종료에 잘리지 않게 거부한다.
    pub(crate) fn begin_write_op(&self) -> ApiResult<JobGateGuard> {
        self.begin_op(
            "SESSION_BUSY",
            "종료 처리 중이라 변경을 저장할 수 없습니다. 종료를 취소한 뒤 다시 시도해 주세요.",
        )
    }

    /// 창 닫기 요청 접수(EN2 A). 종료 게이트를 먼저 원자적으로
    /// 닫고(swap) 그 뒤에 진행 중 작업 수를 판정해 돌려준다.
    /// 종전에는 작업이 0건이면 closing을 켜지 않고 통과해, 판정
    /// 직후 시작된 전송이 취소·기록 마감 없이 종료에 휩쓸렸다.
    /// 작업이 있으면 확인 표식을 남기고 호출 쪽(lib.rs)이 닫기를
    /// 막아 확인 창을 띄운다. 사용자가 취소를 고르면
    /// close_after_cancel(confirm=false)이 게이트를 다시 연다.
    /// 화면이 이 표식을 만들 IPC는 없으므로 확인 절차 우회
    /// 경로가 되지 않는다(DI2).
    pub fn begin_close_request(&self) -> usize {
        self.closing.swap(true, Ordering::SeqCst);
        self.close_generation.fetch_add(1, Ordering::SeqCst);
        *self
            .close_started_at
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        let active = self.inflight_count();
        if active > 0 {
            // 잠금 오염 시에도 표식을 반드시 기록한다(RP 결함1):
            // 무음으로 생략하면 closing만 켜진 채 확인 절차가
            // 영원히 표식 오류로 실패하고 UI가 잠긴다.
            *self
                .close_requested_at
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
        active
    }

    /// 현재 닫기 시도 세대(RP 결함3·4 감시 스레드용).
    pub fn close_generation(&self) -> u64 {
        self.close_generation.load(Ordering::SeqCst)
    }

    /// 감시 스레드용: 이 세대의 닫기 확인 표식이 아직 유효한
    /// 동안 진행 중 작업 수를 돌려준다. 표식이 소비·취소·만료
    /// 됐거나 세대가 바뀌었으면 None이다(RP 결함4 이벤트 유실
    /// 시 재전송 판정).
    pub fn close_pending_active(&self, generation: u64) -> Option<usize> {
        if self.close_generation() != generation {
            return None;
        }
        let pending = *self
            .close_requested_at
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match pending {
            Some(at) if at.elapsed() <= Self::CLOSE_CONFIRM_VALID => Some(self.inflight_count()),
            _ => None,
        }
    }

    /// 닫기가 완료되지 않은 채 closing만 남은 상태를 다시 연다
    /// (RP 결함3·4). 세대 일치 + (표식 없음: 작업 0건 닫기
    /// 미완료 / 표식 만료: 확인 이벤트 유실·모달 실패)일 때만
    /// 열고, 열었으면 true다. 확정·마감 중인 시도는 세대가
    /// 이미 바뀌어 건드리지 않는다.
    pub fn reopen_unfinished_close(&self, generation: u64) -> bool {
        if self.close_generation() != generation || !self.is_closing() {
            return false;
        }
        let mut slot = self
            .close_requested_at
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let reopenable = match *slot {
            None => true,
            Some(at) => at.elapsed() > Self::CLOSE_CONFIRM_VALID,
        };
        if !reopenable {
            return false;
        }
        *slot = None;
        drop(slot);
        self.close_generation.fetch_add(1, Ordering::SeqCst);
        self.closing.store(false, Ordering::SeqCst);
        crate::diag_log("PickZero 닫기가 완료되지 않아 종료 게이트를 다시 열었습니다.");
        true
    }

    /// 재실행(단일실행) 재개(RP 결함3): closing인데 표식이
    /// 만료됐거나, 표식 없이 유예를 넘겨 닫기가 완료되지 않은
    /// 상태면 게이트를 다시 열어 창을 띄울 수 있게 한다.
    /// 확인 창이 유효하게 떠 있는 동안은 열지 않는다.
    pub fn reopen_stale_close_for_relaunch(&self) -> bool {
        if !self.is_closing() {
            return false;
        }
        let generation = self.close_generation();
        let pending = *self
            .close_requested_at
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let stale = match pending {
            Some(at) => at.elapsed() > Self::CLOSE_CONFIRM_VALID,
            None => self
                .close_started_at
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .map(|at| at.elapsed() >= std::time::Duration::from_secs(15))
                .unwrap_or(false),
        };
        stale && self.reopen_unfinished_close(generation)
    }

    /// 닫기 확인 표식 유효 기간. 확인 창을 오래 열어 둔 경우에도
    /// 무기한 유효하지 않게 하고, 만료되면 창 닫기를 다시 눌러
    /// 새 확인 절차를 거치게 한다.
    pub const CLOSE_CONFIRM_VALID: std::time::Duration = std::time::Duration::from_secs(600);

    /// app_close_after_cancel 본체(DI2·EN2 A). confirm=true 명시와
    /// 백엔드가 접수한 닫기 요청 표식(유효 기간 내, 1회 소비)이
    /// 둘 다 있어야 전 요청 취소+기록 마감 대기로 들어간다.
    /// confirm=false는 확인 창 취소 신호로 표식을 지우고 종료
    /// 게이트(closing)를 다시 열어 거부한다(취소 뒤 표식이 남아
    /// 나중에 닫는 우회와, 취소 뒤 전송이 영구히 막히는 상태를
    /// 함께 막는다). 표식이 없으면 이미 소비·취소된 뒤의 늦은
    /// 신호이므로 게이트를 건드리지 않는다. 표식이 만료됐으면
    /// 닫기 시도는 끝난 것으로 보고 게이트를 다시 연다.
    pub fn close_after_cancel(
        &self,
        confirm: bool,
        timeout: std::time::Duration,
    ) -> ApiResult<bool> {
        if !confirm {
            let pending = self
                .close_requested_at
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if pending.is_some() {
                self.close_generation.fetch_add(1, Ordering::SeqCst);
                self.closing.store(false, Ordering::SeqCst);
            }
            return Err(invalid(
                "종료 확인(confirm=true)이 없어 닫지 않았습니다. 전송은 그대로 진행 중입니다.",
            ));
        }
        // 잠금 오염은 풀어서 쓴다(RP 결함1): 오염 오류 문구는
        // 화면 재시도 판정과 어긋나 재시도 무한+UI 잠금이 됐다.
        let pending = self
            .close_requested_at
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        match pending {
            Some(at) if at.elapsed() <= Self::CLOSE_CONFIRM_VALID => {
                self.close_generation.fetch_add(1, Ordering::SeqCst);
                Ok(self.cancel_all_and_wait(timeout))
            }
            Some(_) => {
                // 만료된 표식: 확인 창이 오래 열려 있던 닫기 시도는
                // 끝났으므로 게이트를 다시 열어 전송 차단을 푼다.
                self.close_generation.fetch_add(1, Ordering::SeqCst);
                self.closing.store(false, Ordering::SeqCst);
                Err(invalid(
                    "창 닫기 확인 절차를 거치지 않았거나 확인 표식이 만료돼 닫지 않았습니다. 이 오류의 다시 시도로는 닫히지 않으니, 창 오른쪽 위 X(닫기)를 다시 눌러 확인 창에서 종료를 확인해 주세요.",
                ))
            }
            None => Err(invalid(
                "창 닫기 확인 절차를 거치지 않았거나 확인 표식이 만료돼 닫지 않았습니다. 이 오류의 다시 시도로는 닫히지 않으니, 창 오른쪽 위 X(닫기)를 다시 눌러 확인 창에서 종료를 확인해 주세요.",
            )),
        }
    }

    /// 전 요청을 취소하고 취소 기록(usage·history 마감)이 끝날
    /// 때까지 기다린다. 시간 안에 전부 끝나면 true. 시간 초과면
    /// 남은 `started` usage 행을 cancelled로 마감하고 false를
    /// 돌려준다(부분답변 기록은 취소 경로가 이미 남긴 것만
    /// 유지된다). 종료 게이트는 여기서도 먼저 닫으므로, 확인
    /// 창을 거치지 않는 종료 경로(화면 이벤트 전송 실패 등)도
    /// 신규 작업 유입 없이 마감한다.
    pub fn cancel_all_and_wait(&self, timeout: std::time::Duration) -> bool {
        // 종료 게이트를 먼저 닫는다(DN2 결함5): 대기 중 신규 전송이
        // 들어오면 취소 대상에서 빠져 기록 마감 없이 종료에 휩쓸린다.
        self.closing.store(true, Ordering::SeqCst);
        self.close_generation.fetch_add(1, Ordering::SeqCst);
        *self
            .close_started_at
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        self.cancels.cancel_all();
        let mut deadline = Instant::now() + timeout;
        // 취소 토큰 없는 작업(쓰기 등)만 남으면 짧은 유예 뒤
        // 마감한다(RP 결함16): 행 걸린 쓰기를 상한 전량 기다려도
        // 결국 절단되므로, 정상 쓰기가 끝날 유예만 주고 종료를
        // 늦추지 않는다. 취소 가능한 전송이 남아 있는 동안은
        // 원래 상한까지 기록 마감을 기다린다.
        let mut write_grace_deadline: Option<Instant> = None;
        while self.inflight_count() > 0 {
            if self.cancels.is_empty() {
                let grace = *write_grace_deadline
                    .get_or_insert_with(|| Instant::now() + std::time::Duration::from_secs(2));
                if grace < deadline {
                    deadline = grace;
                }
            }
            // 게이트 직전에 등록만 되고 리스 획득 전이던 토큰까지 취소한다.
            self.cancels.cancel_all();
            if Instant::now() >= deadline {
                // 전량 마감 조건(EH2): 종료 게이트를 닫고(closing=true)
                // 전 요청 취소를 반복한 뒤 대기 시간을 초과한 경우에만
                // 남은 started 전량을 마감한다. 시작 시 마감과 달리
                // 이 프로세스의 잔존분이 대상이다.
                // usage 마감 실패 무음 금지(RP 결함16).
                if let Err(e) = self.db.usage_finish_started("cancelled") {
                    crate::diag_log(&format!(
                        "PickZero 종료 시 중단 기록 마감에 실패했습니다: {e}"
                    ));
                }
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }

    /// 이전 실행이 강제종료돼 `started`로 남은 usage 행을 마감한다.
    /// 시작 시 1회 호출한다. 이 Db를 연 시각 이전 행만 마감해(EH2),
    /// 다른 인스턴스·프로세스의 실행 중 행(나이 0초 포함)을
    /// 마감하지 않는다.
    pub fn finish_interrupted_usage(&self) -> ApiResult<i64> {
        self.db
            .usage_finish_started_before("cancelled", self.db.opened_at_unix())
    }

    /// 매니페스트 skillScores(분야 24종 -> 0~10)를 후보 점수표로 읽는다.
    /// 직접 JSON을 읽지 않고 manifest::skill_score API로 조회한다(0.6.0 통합).
    /// 매니페스트 폴백(빈 목록) 중에는 빈 표를 돌려줘 rank가 기존
    /// 강점표로 폴백하게 한다(폴백 의미 유지).
    fn skill_scores_for(&self, def: &ProviderDef) -> HashMap<String, f64> {
        if self.manifest_for(def).is_none() {
            return HashMap::new();
        }
        let Some(m) = manifest::typed_for(def.id) else {
            return HashMap::new();
        };
        classify::FIELDS
            .iter()
            .filter_map(|field| {
                let score = manifest::skill_score(m, field.code).filter(|v| v.is_finite())?;
                Some((field.code.to_string(), score.clamp(0.0, 10.0)))
            })
            .collect()
    }

    /// 24분야 코드·라벨 목록(fields_list IPC). 원본은 classify::FIELDS
    /// 하나이며 화면은 이 응답으로 내장 폴백 표를 교체한다.
    pub fn fields_list(&self) -> ApiResult<Vec<FieldView>> {
        Ok(classify::FIELDS
            .iter()
            .map(|field| FieldView {
                code: field.code.to_string(),
                label: field.label.to_string(),
            })
            .collect())
    }

    /// 업체 한도: 매니페스트 limits+selfLimits(quota_limits)가 원본이고,
    /// 비어 있는 차원은 폴백 보수표(manifest::fallback_quota_limits)와
    /// 작은 쪽으로 병합한다. 매니페스트 폴백(빈 목록)에서도 알려진
    /// 검사가 사라지지 않으며, 자체 상한 수치를 service에 따로
    /// 하드코딩하지 않는다(EO2 결함6: 도달 불가였던 중복 표 삭제.
    /// 폴백 표가 타입 매니페스트 한도 또는 보수 상한을 이미 채우므로
    /// 뒤에서 or로 얹는 표는 죽은 코드였다).
    fn limits_for(&self, def: &ProviderDef) -> QuotaLimits {
        let mut limits = self
            .manifest_for(def)
            .map(manifest::quota_limits)
            .unwrap_or_default();
        let fallback = manifest::fallback_quota_limits(def.id);
        // 보수 병합(EJ2 결함5): 비어 있는 차원은 폴백으로 채우되,
        // 매니페스트 값이 폴백 보수값보다 크면 작은 쪽을 쓴다.
        fn capped(a: Option<u64>, b: Option<u64>) -> Option<u64> {
            match (a, b) {
                (Some(x), Some(y)) => Some(x.min(y)),
                (x, y) => x.or(y),
            }
        }
        limits.rpm = capped(limits.rpm, fallback.rpm);
        limits.rpd = capped(limits.rpd, fallback.rpd)
            .or_else(|| def.rpd_limit.and_then(|v| u64::try_from(v).ok()));
        limits.tpm = capped(limits.tpm, fallback.tpm);
        limits.tpd = capped(limits.tpd, fallback.tpd);
        limits.neurons_per_day = capped(limits.neurons_per_day, fallback.neurons_per_day);
        limits.monthly_requests = capped(limits.monthly_requests, fallback.monthly_requests);
        limits.monthly_tokens = capped(limits.monthly_tokens, fallback.monthly_tokens);
        limits.cumulative_tokens = capped(limits.cumulative_tokens, fallback.cumulative_tokens);
        limits
    }

    /// 업체 경고 코드(업체·한도 화면 공통 단일 기준). 매니페스트
    /// 폴백·격리에서도 코드 폴백표로 전 경고 표기를 유지한다
    /// (DK2 결함1: reset·warnings 표기 소실 해소). 로컬 ollama는
    /// 격리 상태에서도 id 기준으로 자동 과금 배지를 붙이지 않는다
    /// (이중 차단). 클라우드 모델 차단은
    /// cloud-model-blocked로 알린다.
    fn warnings_for(&self, def: &ProviderDef) -> Vec<String> {
        let mut warnings = match self.manifest_for(def) {
            Some(m) => manifest::warnings(m),
            None => manifest::fallback_warnings(def.id),
        };
        if def.id == "ollama" {
            warnings.retain(|warning| warning != "auto-charge-risk");
            if !warnings
                .iter()
                .any(|warning| warning == "cloud-model-blocked")
            {
                warnings.push("cloud-model-blocked".to_string());
            }
        }
        warnings
    }

    /// 차원별 한도 근거 코드(공식/자체 상한/보수값/미확인/해당 없음).
    /// 순서는 rpd·rpm·tpm·tpd·월간 요청·월간 토큰·누적 토큰·Neurons다.
    /// 공식 수치는 매니페스트 limits, 자체 상한은 selfLimits가 원본이며
    /// 유효 한도(limits_for 결과)가 어느 쪽에서 왔는지로 판정한다.
    /// Groq 공식 수치는 문서 표기 충돌로 확정값이 아닌 보수값이라
    /// official이 아니라 conservative로 구분한다(수치 자체는 불변).
    /// SambaNova 공식 수치는 모델별인데 이 프로그램은 업체 합산으로
    /// 보수 적용하므로 역시 conservative로 구분한다(EO2 결함8).
    /// 매니페스트 폴백에서는 내장 타입 매니페스트(폴백 한도의 원본)로
    /// 같은 판정을 하고, 그것도 없으면 유효 한도는 코드 보수 상한이라
    /// self_cap으로 표시한다(공식값으로 오인시키지 않음).
    fn limit_origins(&self, def: &ProviderDef, limits: &QuotaLimits) -> [String; 8] {
        // 격리 상태에서도 ollama는 로컬이라 한도 근거는 해당
        // 없음이다(로컬 판정 정본은 id 기준).
        if def.is_local() {
            return std::array::from_fn(|_| "not_applicable".to_string());
        }
        // (공식, 자체 상한, 유효) 8차원. 월간·누적 토큰은 공식 수치가
        // 없어 자체 상한만 있고, Neurons는 공식 수치만 있다.
        // 격리 업체(json 없음)는 변조됐을 수 있는 타입 매니페스트
        // 수치를 근거 판정에 쓰지 않고 코드 정본표로 판정한다
        // (RQ 결함11: 격리 한도 상속 오염).
        let typed = manifest::typed_for(def.id);
        let json = self.manifest_for(def);
        let canonical = manifest::canonical_for(def.id);
        let canonical_official = |key: &str| -> Option<u64> {
            let c = canonical?;
            match key {
                "rpm" => c.limits[0],
                "rpd" => c.limits[1],
                "tpm" => c.limits[2],
                "tpd" => c.limits[3],
                "monthlyCalls" => c.limits[4],
                "neuronsPerDay" => c.limits[5],
                _ => None,
            }
        };
        let canonical_self = |key: &str| -> Option<u64> {
            let s = canonical.and_then(|c| c.self_limits)?;
            match key {
                "rpm" => s[0],
                "rpd" => s[1],
                "tpm" => s[2],
                "tpd" => s[3],
                "monthlyCalls" => s[4],
                "monthlyTokens" => s[5],
                "cumulativeTokens" => s[6],
                _ => None,
            }
        };
        let get = |section: &str, key: &str| -> Option<u64> {
            json.and_then(|m| m.get(section))
                .and_then(|l| l.get(key))
                .and_then(serde_json::Value::as_u64)
        };
        let self_limits = typed.and_then(|m| m.self_limits);
        let official = |key: &str, _typed_value: Option<u64>| -> Option<u64> {
            if json.is_some() {
                get("limits", key)
            } else {
                canonical_official(key)
            }
        };
        let self_cap = |key: &str, _typed_value: Option<u64>| -> Option<u64> {
            if json.is_some() {
                get("selfLimits", key)
            } else {
                canonical_self(key)
            }
        };
        let rows: [(Option<u64>, Option<u64>, Option<u64>); 8] = [
            (
                official("rpd", typed.and_then(|m| m.limits.rpd)),
                self_cap("rpd", self_limits.and_then(|s| s.rpd)),
                limits.rpd,
            ),
            (
                official("rpm", typed.and_then(|m| m.limits.rpm)),
                self_cap("rpm", self_limits.and_then(|s| s.rpm)),
                limits.rpm,
            ),
            (
                official("tpm", typed.and_then(|m| m.limits.tpm)),
                self_cap("tpm", self_limits.and_then(|s| s.tpm)),
                limits.tpm,
            ),
            (
                official("tpd", typed.and_then(|m| m.limits.tpd)),
                self_cap("tpd", self_limits.and_then(|s| s.tpd)),
                limits.tpd,
            ),
            (
                official("monthlyCalls", typed.and_then(|m| m.limits.monthly_calls)),
                self_cap("monthlyCalls", self_limits.and_then(|s| s.monthly_calls)),
                limits.monthly_requests,
            ),
            (
                None,
                self_cap("monthlyTokens", self_limits.and_then(|s| s.monthly_tokens)),
                limits.monthly_tokens,
            ),
            (
                None,
                self_cap(
                    "cumulativeTokens",
                    self_limits.and_then(|s| s.cumulative_tokens),
                ),
                limits.cumulative_tokens,
            ),
            (
                official(
                    "neuronsPerDay",
                    typed.and_then(|m| m.limits.neurons_per_day),
                ),
                None,
                limits.neurons_per_day,
            ),
        ];
        rows.map(|(official, self_limit, effective)| {
            let Some(effective) = effective.filter(|v| *v > 0) else {
                return "unknown".to_string();
            };
            if matches!(def.id, "groq" | "sambanova") && official.is_some() {
                return "conservative".to_string();
            }
            if let Some(self_limit) = self_limit {
                if effective == self_limit && official.map(|o| self_limit < o).unwrap_or(true) {
                    return "self_cap".to_string();
                }
            }
            if official == Some(effective) {
                return "official".to_string();
            }
            // 공식·자체 상한 어느 쪽과도 맞지 않는 유효 한도는 폴백
            // 코드 보수 상한이다. 공식값으로 표시하지 않는다.
            "self_cap".to_string()
        })
    }

    /// 한도 해석 주의 문구(자체 상한·Neurons). 한도 화면에 표시한다.
    fn limit_note(def: &ProviderDef) -> Option<String> {
        match def.id {
            "nvidia" => Some(
                "공식 한도 미공개라 자체 상한 분당 30회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰을 적용합니다. 초기화 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다."
                    .to_string(),
            ),
            "glm" => Some(
                "공식 한도 미공개라 자체 상한 분당 60회·하루 200회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰을 적용합니다. 초기화 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다."
                    .to_string(),
            ),
            "gemini" => Some(
                "공식 한도 미공개라 자체 상한 분당 10회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰을 적용합니다. 태평양 자정(서머타임 반영) 초기화라 그 경계로 검사하며, 초기화 직후부터 전날 사용량은 빠집니다."
                    .to_string(),
            ),
            "custom" => Some(
                "무료 보장 없는 조건부 업체입니다. 자체 상한 분당 10회·하루 100회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰을 적용합니다. 초기화 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다."
                    .to_string(),
            ),
            "cloudflare" => Some(
                "공식 한도는 분당 300회·하루 10,000 Neurons까지 무료 등급이며 결제수단 등록 계정은 초과분이 과금될 수 있습니다. Neurons 자체는 측정하지 못해 자체 상한(하루 50회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰 프록시)으로 호출을 막습니다. 프록시 상한 안이어도 Neurons 사용량에 따라 무료 등급을 넘을 수 있으니 실제 사용량은 업체 화면에서 확인해 주세요."
                    .to_string(),
            ),
            "openrouter" => Some(
                "공식 한도는 분당 20회·하루 50회 수준입니다. 토큰 한도는 미공개라 자체 상한 분당 6만 토큰·하루 50만 토큰·월 200만 토큰을 적용합니다."
                    .to_string(),
            ),
            "sambanova" => Some(
                "공식 한도는 모델별(분당 20회·하루 20회·하루 20만 토큰)이나 이 프로그램은 모델별 수치를 업체 합산으로 보수적으로 적용합니다. 분당·월간 토큰 한도는 미공개라 자체 상한 분당 6만 토큰·월 200만 토큰을 적용합니다. 초기화 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다."
                    .to_string(),
            ),
            "cohere" => Some(
                "공식 한도는 분당 20회·월 1,000회 체험 한도입니다. 일일 횟수·토큰 한도는 미공개라 자체 상한 하루 100회·분당 6만 토큰·하루 20만 토큰·월 200만 토큰을 적용합니다. 하루 자체 상한은 UTC 자정 이후 사용량과 최근 24시간 사용량 중 큰 쪽으로 검사하고, 월간 사용량은 달력월과 최근 31일 중 큰 쪽으로 셉니다."
                    .to_string(),
            ),
            "cerebras" => Some(
                "공식 한도는 분당 5회·하루 100만 토큰입니다. 체험 크레딧 소모를 묶기 위해 자체 상한 하루 200회·분당 12만 토큰·누적 200만 토큰을 적용합니다. 누적은 이 프로그램에 보관된 사용 기록 합계 기준이며, 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다. 누적 합계는 이 PC에 보관된 사용 기록 기준이라 데이터베이스 삭제·빈 데이터베이스 복원·다른 PC 사용·400일 지난 기록 자동 정리 뒤에는 줄어들거나 초기화될 수 있습니다. 실제 체험 크레딧 잔액은 업체 화면에서 직접 확인해 주세요."
                    .to_string(),
            ),
            "groq" => Some(
                "표시 한도(분당 10회·하루 100회·분당 8천 토큰·하루 20만 토큰)는 공식 문서 표기가 서로 충돌해 확정값이 아닌 보수값입니다. 실제 한도는 Groq 콘솔 Limits 페이지 표시가 기준이며, 결제수단 등록 계정은 한도 안에서도 업체 요금제에 따라 과금될 수 있습니다. 초기화 시각 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다. 월간 토큰은 자체 상한 월 200만 토큰을 적용합니다."
                    .to_string(),
            ),
            _ => None,
        }
    }

    /// 화면 전달용 쿨다운(단일 지점): 만료된 값은 null로 바꿔 전달한다.
    /// 후보 판정(candidates)과 같은 기준(파싱한 시각 비교, BC2)이라,
    /// 만료 뒤에도 화면이 영구 제외로 남지 않는다. DB 원값은 건드리지
    /// 않는다(다음 429·키 재등록이 덮어쓴다).
    fn active_cooldown_at(cooldown_until: Option<String>, now_unix: i64) -> Option<String> {
        cooldown_until.filter(|until| cooldown_active(until, now_unix))
    }

    /// 표시·합산용 유효 일간 한도와 자체 상한 여부. 자체 상한
    /// (gemini/custom 하루 100회)을 포함해 업체·한도·메뉴 화면이 같은
    /// 값을 보게 하고, 차단 상태(def 한도 0)는 폴백 한도로 가리지
    /// 않고 0 그대로 전달해 "차단 상태"로 표시하게 한다.
    fn effective_rpd_limit(&self, def: &ProviderDef, limits: &QuotaLimits) -> (Option<i64>, bool) {
        if def.rpd_limit == Some(0) {
            return (Some(0), false);
        }
        // 자체 상한 여부는 한도 화면 근거 판정(limit_origins)과 같은
        // 원본으로 정한다(CU2 결함4). 종전 별도 판정은 매니페스트
        // 폴백에서 nvidia·glm·cloudflare·cohere·cerebras의 코드 자체
        // 상한을 self_cap으로 세지 못해 카드·합산과 한도 화면 근거가
        // 어긋났다. Groq 보수값(conservative)은 자체 상한이 아니다.
        let self_cap = self.limit_origins(def, limits)[0] == "self_cap";
        (
            limits
                .rpd
                .and_then(|v| i64::try_from(v).ok())
                .or(def.rpd_limit),
            self_cap,
        )
    }

    /// 전 업체 경계 적용 사용량 집계(표시용). 후보 생성 때 읽은
    /// 창별 합 스냅샷을 재사용해 usage 전수 스캔을 명령당 1회로
    /// 줄인다(EU2 결함4: 종전 후보 판정+표시로 2회). 사전검사와
    /// 같은 chat::summarize_usage를 써서 막대·합산·메뉴 기준을
    /// 하나로 맞춘다. 사용 기록이 없는 업체는 0이다.
    fn usage_map_from(
        candidates: &[Candidate],
        sums: &HashMap<String, quota::UsageSums>,
    ) -> HashMap<&'static str, quota::QuotaUsage> {
        let empty = quota::UsageSums {
            day_windows: vec![(0, 0); 4],
            ..Default::default()
        };
        candidates
            .iter()
            .map(|candidate| {
                let sums = sums.get(candidate.def.id).unwrap_or(&empty);
                (
                    candidate.def.id,
                    chat::summarize_usage(sums, candidate.legacy_today_count, candidate.reset_kind),
                )
            })
            .collect()
    }

    pub fn mock_active(&self) -> ApiResult<bool> {
        let settings = self.db.settings()?;
        // 저장된 모의 모드도 개발자 모드가 꺼져 있으면 무효다. 옛 DB에
        // developer_mode=0,mock_mode=1 조합이 남아 있어도 모의 답변이
        // 실제 전송처럼 나가지 않는다.
        Ok((settings.mock_mode && settings.developer_mode)
            || mock_env_effective(
                self.mock_env,
                settings.developer_mode,
                cfg!(debug_assertions),
            ))
    }

    /// 질문 1건의 식별자. 같은 질문의 모든 라우팅 시도 기록이 공유해
    /// 하루 질문 수(COUNT DISTINCT request_id)를 셀 수 있다.
    fn next_request_id(&self, prefix: &str) -> String {
        let seq = self.request_seq.fetch_add(1, Ordering::SeqCst) + 1;
        format!(
            "{prefix}-{}-{}-{seq}",
            std::process::id(),
            chrono::Utc::now().timestamp_millis()
        )
    }

    /// 업체별 설정 락 핸들을 돌려준다(BE2). 호출자는 반환된 락을
    /// 잡은 채 세대 bump+keyring+DB 메타 변경 전체를 수행한다.
    fn provider_config_lock(&self, provider: &str) -> Arc<Mutex<()>> {
        let mut map = self
            .provider_config_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            map.entry(provider.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    }

    /// 동시 제한 슬롯 리스 획득(BE2 공용). 프로세스 카운터와 DB
    /// 리스를 함께 잡고 하트비트를 시작한다. cancel을 주면 가드가
    /// Drop 때 세대 일치 조건으로 취소 등록까지 정리한다(등록 자체는
    /// 리스 획득 전에 register_if_absent로 먼저 해야 한다).
    fn acquire_slot_lease(
        &self,
        lease_id: String,
        slots: usize,
        cancel: Option<(String, CancelToken)>,
        limit_message: &str,
    ) -> ApiResult<SlotLeaseGuard> {
        self.acquire_slot_lease_gated(None, lease_id, slots, cancel, limit_message)
    }

    /// 작업 게이트 계수를 인계받는 리스 획득(EN2 A·N1). gate가
    /// 있으면 준비 구간부터 계수된 작업 수를 그대로 이어받아
    /// 이중 계수하지 않고, 실패·패닉 시에는 여기서 되돌린다.
    /// gate가 없으면 여기서 계수를 올린다. 어느 쪽이든 종료
    /// 게이트는 계수 뒤에 다시 본다(준비 중 종료 판정이 났으면
    /// 실호출로 들어가지 않는다).
    fn acquire_slot_lease_gated(
        &self,
        gate: Option<JobGateGuard>,
        lease_id: String,
        slots: usize,
        cancel: Option<(String, CancelToken)>,
        limit_message: &str,
    ) -> ApiResult<SlotLeaseGuard> {
        // 작업 수를 먼저 올리고 종료 게이트를 본다(DN2 결함5): 순서가
        // 반대면 게이트 확인과 계수 사이에 종료 대기가 0건으로 끝나
        // 신규 전송이 취소 없이 종료에 휩쓸릴 수 있다.
        let send_admitted = match gate {
            Some(gate) => gate.transfer(),
            None => {
                self.active_jobs.fetch_add(1, Ordering::SeqCst);
                None
            }
        };
        // 이후 모든 실패·패닉 경로에서 계수를 되돌린다(EN2 N8).
        // 슬롯 계수는 아직 올리지 않았으므로 0으로 시작한다.
        let mut count_guard = LeaseCountGuard {
            active_jobs: Arc::clone(&self.active_jobs),
            send_admitted: send_admitted.clone(),
            active_streams: Arc::clone(&self.active_streams),
            slots: 0,
            armed: true,
        };
        if self.closing.load(Ordering::SeqCst) {
            return Err(err(
                "STREAM_LIMIT",
                "종료 처리 중이라 새 전송을 시작할 수 없습니다.".to_string(),
            ));
        }
        count_guard.slots = slots;
        if self.active_streams.fetch_add(slots, Ordering::SeqCst) + slots > MAX_CONCURRENT_STREAMS {
            return Err(err("STREAM_LIMIT", limit_message.to_string()));
        }
        match self.db.send_lease_acquire_slots(
            &lease_id,
            slots,
            MAX_CONCURRENT_STREAMS,
            STREAM_LEASE_TTL_SECS,
        ) {
            Ok(true) => {
                let lost = Arc::new(AtomicBool::new(false));
                let heartbeat = LeaseHeartbeat::start(
                    Arc::clone(&self.db),
                    lease_id.clone(),
                    slots,
                    Arc::clone(&lost),
                    cancel.as_ref().map(|(_, token)| token.clone()),
                );
                // 계수 반납 책임은 리스 가드 Drop으로 넘어간다.
                count_guard.armed = false;
                if !heartbeat.started {
                    // 하트비트 없는 리스는 TTL 만료 뒤 슬롯을
                    // 빼앗긴 채 작업이 계속되므로(RP 결함15),
                    // 리스·계수를 반납하고 시작을 거부한다.
                    drop(SlotLeaseGuard {
                        heartbeat: Some(heartbeat),
                        lost,
                        db: Arc::clone(&self.db),
                        lease_id,
                        active_streams: Arc::clone(&self.active_streams),
                        active_jobs: Arc::clone(&self.active_jobs),
                        send_admitted,
                        slots,
                        cancel: cancel.map(|(request_id, token)| {
                            (Arc::clone(&self.cancels), request_id, token)
                        }),
                    });
                    return Err(internal(
                        "동시 전송 기록을 유지할 수 없어 전송을 시작하지 않았습니다. 잠시 뒤 다시 시도해 주세요."
                            .to_string(),
                    ));
                }
                Ok(SlotLeaseGuard {
                    heartbeat: Some(heartbeat),
                    lost,
                    db: Arc::clone(&self.db),
                    lease_id,
                    active_streams: Arc::clone(&self.active_streams),
                    active_jobs: Arc::clone(&self.active_jobs),
                    send_admitted,
                    slots,
                    cancel: cancel
                        .map(|(request_id, token)| (Arc::clone(&self.cancels), request_id, token)),
                })
            }
            Ok(false) => Err(err("STREAM_LIMIT", limit_message.to_string())),
            Err(e) => Err(internal(format!(
                "동시 전송 기록을 확인하지 못해 전송을 시작하지 않았습니다. ({e})"
            ))),
        }
    }

    /// 개발자 모드 UI 게이트. 평가·MCP 목록/허용·모의 설정·라우팅
    /// 통계는 DB의 developer_mode가 꺼져 있으면 여기서 거부한다.
    /// 다만 developer_mode 자체를 settings_set IPC로 켤 수 있어
    /// 자기승인이 가능하므로, 이것은 보안 경계가 아니라 실수·
    /// 오조작 방지용 표시 게이트다(AU2). 비밀·과금 보호는 각
    /// 명령의 비용가드·확인 게이트가 따로 맡는다.
    fn require_developer_mode(&self, action: &str) -> ApiResult<()> {
        if self.db.settings()?.developer_mode {
            Ok(())
        } else {
            Err(err(
                "DEVELOPER_MODE_REQUIRED",
                format!(
                    "{action}은(는) 개발자 모드에서만 사용할 수 있습니다. 설정에서 개발자 모드를 켜 주세요."
                ),
            ))
        }
    }

    /// 시도 전에 막힌 질문 1건을 routing_log에 blocked로 남긴다
    /// (하루 질문 수 측정에서 빠지지 않게).
    fn record_blocked_question(
        &self,
        request_id: &str,
        specialty: &str,
        confidence: Option<f64>,
        candidates: Vec<String>,
        mock: bool,
    ) -> ApiResult<()> {
        // 차단 기록은 모의 여부와 무관하게 blocked다(기록 코어 공유).
        chat::record_routing_attempt(
            &self.db,
            &chat::RoutingContext {
                request_id: request_id.to_string(),
                confidence,
                candidates,
            },
            None,
            specialty,
            "blocked",
            0,
            mock,
            None,
        )
    }

    fn def(provider: &str) -> ApiResult<&'static ProviderDef> {
        // 허용목록 실패 오류에 입력 원문을 넣지 않는다(AU2).
        providers::find(provider)
            .ok_or_else(|| invalid("모르는 업체입니다. 업체 목록에서 골라 주세요."))
    }

    pub fn app_info(&self) -> ApiResult<AppInfo> {
        Ok(AppInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: std::env::consts::OS.to_string(),
            mock: self.mock_active()?,
            mock_env: mock_env_effective(
                self.mock_env,
                self.db.settings()?.developer_mode,
                cfg!(debug_assertions),
            ),
            manifest_warning: self.manifest_warning.clone(),
            classifier_degraded: self.classifier_degraded(),
            db_repair_warning: self.db.repair_warning(),
        })
    }

    /// 업체별 현재 상태(주소·모델 오버라이드, 연결, 건강, 오늘 사용량)를 후보로 만든다.
    fn candidates(&self, mock: bool) -> ApiResult<Vec<Candidate>> {
        Ok(self.candidates_at(mock, now_unix(), false)?.0)
    }

    /// 후보와 함께 후보 판정에 쓴 usage 창별 합 스냅샷을 돌려준다
    /// (EU2 결함4). 표시 경로(provider_list·quota_get)는 이 합을
    /// 재사용해 usage 전수 스캔을 다시 하지 않는다.
    /// need_usage_display면 모의 모드에서도 표시용 합을 읽는다
    /// (종전 usage_map이 모의에서도 실제 사용량을 표시했다).
    fn candidates_at(
        &self,
        mock: bool,
        now: i64,
        need_usage_display: bool,
    ) -> ApiResult<(Vec<Candidate>, HashMap<String, quota::UsageSums>)> {
        // 쿨다운 판정과 오늘 횟수는 같은 순간을 기준으로 한다(BC2).
        // 업체별 상태·오늘 횟수는 쿼리 각 1회로 일괄 조회한다(BA2).
        // 세대번호를 상태 읽기 전에 잡는다. 읽는 동안 키·주소가
        // 바뀌면 후보 세대와 현재 세대가 달라져 호출이 차단된다.
        let generations: HashMap<&str, u64> = providers::PROVIDERS
            .iter()
            .map(|def| (def.id, chat::provider_config_generation(def.id)))
            .collect();
        let states = self.db.provider_states_all()?;
        // 오늘 횟수·옛 행 보정 횟수는 쿼리 1회로 함께 읽는다(EU2).
        let (today_counts, legacy_today_counts) = self.db.today_counts_both_all_at(now)?;
        // 한도 제외 판정(CQ2): 가장 작은 질문(최소 pending 4,105토큰)조차
        // 사전검사에서 막히는 업체는 홈·비교 사용 가능 수와 실제 후보에서
        // 함께 뺀다. 사용량은 전 업체 쿼리 1회로 읽고, 모의 모드는 한도를
        // 쓰지 않아 건너뛴다. 집계 실패는 0으로 위장하지 않고 오류로 돌린다.
        let usage_sums = if mock && !need_usage_display {
            HashMap::new()
        } else {
            let boundaries = quota::day_boundaries(now, utc_day_start_unix_at(now));
            self.db
                .usage_sums_all(now, utc_month_start_unix_at(now), &boundaries)?
        };
        let mut out = Vec::new();
        for def in providers::PROVIDERS {
            let config_generation = generations.get(def.id).copied().unwrap_or(0);
            let state = states.get(def.id).cloned().unwrap_or_default();
            let base_url_saved = state.base_url.is_some();
            let model_saved = state.model.is_some();
            let base_url = state
                .base_url
                .clone()
                .unwrap_or_else(|| def.base_url.to_string());
            let model = state.model.clone().unwrap_or_else(|| def.model.to_string());
            // 키 원문 최소화(0.6.0): 후보 생성에서는 키 저장소를 읽지 않는다.
            // 연결 여부는 DB last4(키 등록 표시)/connected_flag(ollama 키 없음
            // 연결)로 판정하고, 키 원문은 실제 호출 직전에 해당 업체만 읽는다.
            // DB 표시와 달리 키가 사라졌으면 호출 직전 검사에서 차단된다.
            // connected_flag(키 없음 연결)는 로컬(ollama) 전용이다.
            // 비로컬 업체에 표시만 남은 행을 연결로 세지 않는다(EA2).
            let real_connected = state.last4.is_some() || (state.connected_flag && def.is_local());
            let connected = real_connected || mock;
            let today_count = today_counts.get(def.id).copied().unwrap_or(0);
            let legacy_today_count = legacy_today_counts.get(def.id).copied().unwrap_or(0);
            let limits = self.limits_for(def);
            // 폴백·격리에서도 초기화 표기를 코드 폴백표로 유지한다
            // (DK2 결함1: gemini 외 전 업체 unknown으로 소실되던 문제).
            let reset_kind = match self.manifest_for(def) {
                Some(m) => quota::ResetKind::from_manifest(manifest::reset_kind(m)),
                None => quota::ResetKind::from_manifest(manifest::fallback_reset_kind(def.id)),
            };
            // 최소 pending 사전검사(CQ2): 분당·일간·토큰·월간·누적 어느
            // 차원이든 가장 작은 질문이 막히면 quota_exceeded로 제외한다.
            // 조건부 판정보다 먼저 봐서 비교 대상에도 들어가지 않는다.
            // 경계 적용 사용량은 후보 순위 여유에도 쓴다(아래에서 채움).
            let boundary_rpd_used = {
                let empty = quota::UsageSums {
                    day_windows: vec![(0, 0); 4],
                    ..Default::default()
                };
                let sums = usage_sums.get(def.id).unwrap_or(&empty);
                chat::summarize_usage(sums, legacy_today_count, reset_kind).rpd_used
            };
            let quota_blocked = !mock && {
                let empty = quota::UsageSums {
                    day_windows: vec![(0, 0); 4],
                    ..Default::default()
                };
                let sums = usage_sums.get(def.id).unwrap_or(&empty);
                let usage = chat::summarize_usage(sums, legacy_today_count, reset_kind);
                quota::precheck(&limits, &usage, chat::MIN_PENDING_TOKENS).is_blocked()
                    // 업체 기본 일간 한도(def)도 경계 적용 사용량으로
                    // 본다. 종전 today_count(UTC 날짜) OR 차단은
                    // 태평양 초기화를 UTC 자정까지 늦췄다(CZ2 결함1).
                    || def
                        .rpd_limit
                        .map(|limit| {
                            i64::try_from(usage.rpd_used).unwrap_or(i64::MAX) >= limit
                        })
                        .unwrap_or(false)
            };
            // 제외 우선순위(EO2 결함3): 매니페스트 격리 > 미연결 >
            // 가드 차단 > 비활성 > 쿨다운 > 한도 소진 > 조건부 확인.
            // 격리·가드는 키 재등록·쿨다운 만료로 풀리지 않으므로
            // disabled/cooldown보다 앞에 둔다. 격리는 conditional
            // 여부와 무관하게 manifest_fallback 종류로 표시한다.
            let excluded = if self.manifest_fallback_for(def) {
                Some(Excluded::ManifestFallback)
            } else if !connected {
                Some(Excluded::NotConnected)
            } else if let Err(e) = guard::check_model(def, &base_url, &model) {
                Some(Excluded::GuardBlocked(e))
            } else if let Some(reason) = &state.disabled_reason {
                Some(Excluded::Disabled(chat::DisabledReason::from_stored(
                    reason,
                )))
            } else if state
                .cooldown_until
                .as_ref()
                .map(|until| cooldown_active(until, now))
                .unwrap_or(false)
            {
                Some(Excluded::Cooldown(
                    state.cooldown_until.clone().unwrap_or_default(),
                ))
            } else if quota_blocked {
                Some(Excluded::QuotaExceeded)
            } else if def.conditional {
                Some(Excluded::NeedsConfirm)
            } else {
                None
            };
            let mut candidate = Candidate::new(
                def,
                base_url,
                model,
                connected,
                state.last4.clone(),
                today_count,
                excluded,
                limits,
            );
            candidate.legacy_today_count = legacy_today_count;
            candidate.rpd_used = i64::try_from(boundary_rpd_used).unwrap_or(i64::MAX);
            candidate.base_url_saved = base_url_saved;
            candidate.model_saved = model_saved;
            candidate.config_generation = config_generation;
            candidate.db_config_generation = Some(state.config_generation);
            candidate.quota_blocked = quota_blocked;
            candidate.connected_flag = state.connected_flag;
            candidate.disabled_reason = state.disabled_reason.clone();
            candidate.cooldown_until = state.cooldown_until.clone();
            candidate.skill_scores = self.skill_scores_for(def);
            candidate.reset_kind = reset_kind;
            if let Some(m) = self.manifest_for(def) {
                candidate.cooldown_secs = manifest::on429_seconds(m);
            }
            out.push(candidate);
        }
        Ok((out, usage_sums))
    }
}

#[cfg(all(test, not(windows)))]
mod tests;
