//! SQLite 저장소(rusqlite bundled, WAL).
//! 테이블: settings / provider_state / usage / history / routing_log /
//!         corrections / preferences / onboarding(로컬 메모리, memory.rs).
//! 키 원문은 저장하지 않는다(last4 표시값만). 본문은 save_body 설정이 켜졌을 때만 history.body에 둔다.
//! 로컬 메모리 테이블과 routing_log에는 프롬프트 본문을 절대 저장하지 않는다
//! (routing_log는 분야·확신도·후보 업체 순서·선택 업체·지연·성공 여부만 둔다).
//! conversations/messages 같은 본문 테이블은 만들지 않는다(대화 본문 미저장 원칙).
//!
//! 스키마 버전은 `PRAGMA user_version`으로 관리한다.
//!
//! - v1: 기존 스키마(user_version 도입 전 DB는 테이블이 있으면 v1로 간주해 승격한다).
//! - v2: routing_log 신설 + usage.ts_unix 인덱스.
//! - v3: routing_log에 request_id(질문 단위 식별자)·provider(시도 업체)·model·score·status(mock|blocked|failed|success) 컬럼 추가. chosen_provider는 성공한 시도에만 남긴다(옛 실패 행은 마이그레이션에서 provider로 옮기고 chosen을 비운다).
//! - v4: onboarding에 provider(마법사에서 고른 업체 id) 컬럼 추가. 중단 뒤 재실행 때 선택 업체를 복원한다(AM2+BZ2).
//! - v5: provider_state에 config_generation 컬럼 추가. 키·주소·모델이
//!   같아도 키만 교체하면 세대가 올라, 옛 시도의 비활성·쿨다운 전이가
//!   새 키에 적용되지 않는다(DF2, CAS에 세대 포함).
//!
//! 앱 지원 버전보다 새 DB는 열기를 거부하고, 마이그레이션 전에는 같은 폴더에
//! `<파일명>.bak-<기존버전>` 복사 백업을 남긴다(백업 실패 시 마이그레이션 중단).
//! 백업은 본문을 포함할 수 있는 복사본이라 무기한 쌓지 않고 최근
//! `MIGRATION_BACKUP_KEEP`개만 유지한다(전부삭제 시 동반삭제 여부는 미결정).
//! 삭제의 물리 잔존을 줄이기 위해 연결에 `secure_delete=ON`을 걸고,
//! 기록 단건삭제·전부삭제·메모리 clear 뒤에는 WAL을 truncate 체크포인트한다.
//! 시작할 때마다 quick_check 무결성 검사와 usage 보존기간 정리를 한다.
//! user_version만 올라간 부분 적용 DB는 시작 때 v5 핵심 테이블
//! 전수의 누락 테이블·컬럼을 보완하고 onboarding·provider_state
//! 타입 손상값을 정규화해 자가복구한다(CT2·DF2·EB2·ED2, 스키마
//! v5 불변, 다운그레이드 거부는 유지).
//! 자가복구 전체는 단일 트랜잭션으로 수행하고(EX2 결함1·2),
//! 파일 DB에서 실제 변경이 생기는 복구는 롤백 뒤 복구 전 백업을
//! 먼저 남기고 다시 수행한다. 병합·id 재배정은 테이블별
//! 세이브포인트로 원자화해 중간 실패 시 count 이중합산 같은
//! 부분 반영이 남지 않는다.
//! DB 손상 시 자동 복원은 하지 않으며, 열기 실패 오류와 도움말에
//! wal/shm 제거를 포함한 수동 복원 절차를 안내한다(CT2).

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use chrono::{SecondsFormat, Utc};
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use crate::error::{internal, invalid, ApiResult};
use crate::keys::sanitize_last4;
use crate::types::{HistorySnapshot, HistoryView, Settings};

/// 이 앱이 열 수 있는 가장 새 DB 스키마 버전.
pub const SUPPORTED_DB_VERSION: i64 = 5;

/// usage 보존기간(일). 월간 한도 계산에는 이번 달(최대 31일)+직전 경계만
/// 필요하므로 400일이면 충분하고, 그보다 오래된 행은 시작 시 정리한다.
pub const USAGE_RETENTION_DAYS: i64 = 400;

/// routing_log 보존기간(일). 측정 집계는 최근 400일이면 충분하고,
/// 그보다 오래된 행은 시작 시 정리한다(usage와 같은 기준, 0.6.0).
pub const ROUTING_LOG_RETENTION_DAYS: i64 = 400;

/// 보존 정리 시계 이상 유예(일, BC2·CZ2 결함3). 정리 기준 시각은
/// 실제 현재와 "가장 최근 기록+이 유예" 중 이른 쪽으로 고정한다.
/// 종전에는 cutoff가 최근 기록보다 유예 이상 앞설 때만 건너뛰어,
/// 시계가 보존기간+유예(462일) 이내로 미래면 기록 전량이 삭제
/// 대상이 됐다. 고정 방식이면 시계가 아무리 미래여도 최근 기록
/// 기준 보존기간-유예(338일)보다 오래된 행만 지운다.
pub const PRUNE_CLOCK_SKEW_GRACE_DAYS: i64 = 62;

/// 먼 미래 기록 정규화 허용 오차(초, CZ2 결함3). 시작 시 이보다 먼
/// 미래의 usage·routing_log·history 시각은 현재로 당기고, 쿨다운은
/// 아래 상한으로 자른다. 한도 창 제외 기준(quota)과 같은 값이다.
pub const FUTURE_SKEW_ALLOWANCE_SECS: i64 = crate::quota::MAX_FUTURE_SKEW_SECS;

/// 쿨다운 미래 상한(초, CZ2 결함3). 정상 쿨다운은 업체 Retry-After
/// 상한 24시간을 넘지 않으므로, 시작 시 그보다 먼 미래 쿨다운
/// (시계 이상·손상)은 현재+24시간으로 잘라 영구 차단을 막는다.
pub const COOLDOWN_FUTURE_CAP_SECS: i64 = 24 * 3600;

/// 보존 정리 1회 삭제 상한(건, BC2). 시계가 조금 틀어졌거나 오래
/// 쌓인 경우에도 한 번에 지우는 양을 묶고, 나머지는 다음 시작 때
/// 이어서 정리한다.
pub const PRUNE_MAX_DELETE_PER_RUN: i64 = 5_000;

/// 마이그레이션 백업(`<파일명>.bak-<버전>`) 보존 상한(개).
/// 근거: 복구에는 방금 만든 백업과 그 직전 것(한 단계 되돌리기 + 한 번 더
/// 시도)이면 충분하고, 백업은 history 본문까지 담은 DB 복사본이라 개수를
/// 묶지 않으면 삭제한 본문이 옛 백업에 무기한 물리 잔존한다. 상한 초과분은
/// 새 백업을 만든 직후에만 정리한다(시작할 때마다 임의로 지우지 않는다).
/// 전부삭제 시 백업 동반삭제는 사용자 결정 사항이라 여기서 하지 않는다.
pub const MIGRATION_BACKUP_KEEP: usize = 2;

/// config_generation 상한(EX2 결함10). 세대 증가가 i64 오버플로로
/// REAL이 되거나 TEXT·NULL 세대가 동결되지 않게, 저장 SQL과 시작
/// 정규화 모두 이 값에서 캡한다. 키 저장·삭제를 이 횟수만큼
/// 반복하는 것은 현실적으로 불가능해 CAS 구분력은 유지된다.
pub const CONFIG_GENERATION_CAP: i64 = 1_000_000_000;

/// corrections.count 상한(화면 검증 상한과 동일, EX2 결함3·25).
/// 시작 정규화·병합 합산·교정 UPSERT 모두 1~이 값으로 자른다.
pub const CORRECTION_COUNT_CAP: i64 = 1_000_000;

/// DB 손상·교체 시 수동 복원 절차 안내(CT2). 자동 복원은 하지 않으며
/// 열기 실패 오류 문구에 그대로 붙인다. wal/shm을 남긴 채 본 파일만
/// 교체하면 옛 WAL이 교체된 파일에 적용돼 다시 손상될 수 있어,
/// 현재 파일 보관 뒤 wal/shm 제거를 교체보다 먼저 명시한다.
pub const DB_RESTORE_GUIDANCE: &str = "복원하려면 앱을 모두 종료한 뒤, 현재 freeaihub.db와 \
    freeaihub.db-wal·freeaihub.db-shm 파일을 따로 복사해 보관하고, \
    freeaihub.db-wal·freeaihub.db-shm을 지운 다음 백업 파일(freeaihub.db.bak-*)을 \
    freeaihub.db로 교체해 주세요. wal/shm을 남긴 채 교체하면 옛 WAL이 교체된 파일에 \
    적용돼 다시 손상될 수 있습니다. 백업이 없으면 freeaihub.db와 wal/shm을 모두 \
    지우면 빈 DB로 새로 시작하지만 기록·설정은 사라집니다.";

pub fn now_unix() -> i64 {
    Utc::now().timestamp()
}

/// unix 초 1개를 UTC ISO 문자열로 바꾼다. 날짜·시각·ts_unix를 따로
/// 읽으면 자정·월 경계를 사이에 두고 서로 다른 날짜가 섞일 수 있어,
/// 한 기록·한 판정에 쓰는 시각은 전부 같은 unix 초에서 파생한다(BC2).
pub fn iso_at_unix(ts_unix: i64) -> String {
    chrono::DateTime::from_timestamp(ts_unix, 0)
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Secs, true))
        .unwrap_or_default()
}

pub fn now_iso() -> String {
    iso_at_unix(now_unix())
}

/// unix 초 기준 UTC 날짜(YYYY-MM-DD).
pub fn today_utc_at(ts_unix: i64) -> String {
    chrono::DateTime::from_timestamp(ts_unix, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

pub fn today_utc() -> String {
    today_utc_at(now_unix())
}

/// 지금부터 secs 뒤 시각(밀리초 정밀도, CZ2 결함4). 종전 초 절단은
/// 시작 순간의 소수초를 버려 쿨다운이 최대 1초 일찍 풀렸다.
/// cooldown_active는 초 단위 현재값과 밀리초 만료를 비교하므로
/// 만료가 밀리초까지 남아 있으면 일찍 풀리지 않는다(최대 1초 늦게
/// 풀리는 보수 방향, 화면의 밀리초 판정과도 1초 이내로 일치).
pub fn iso_after_secs(secs: i64) -> String {
    let target_ms = Utc::now()
        .timestamp_millis()
        .saturating_add(secs.saturating_mul(1000));
    chrono::DateTime::from_timestamp_millis(target_ms)
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_default()
}

/// UTC 자정 경계. 업체별 초기화 기준(태평양 자정 등)은
/// quota::day_boundaries가 따로 계산하고, today_count(UTC 날짜
/// 원값)는 표시용이라 한도 판정에 겹치지 않는다(CZ2 결함1).
pub fn utc_day_start_unix_at(ts_unix: i64) -> i64 {
    ts_unix.div_euclid(86_400) * 86_400
}

#[cfg(test)]
pub fn utc_day_start_unix() -> i64 {
    utc_day_start_unix_at(now_unix())
}

/// unix 초가 속한 달 1일 00:00 UTC(unix 초). 월간 한도 경계도 UTC 기준이다.
pub fn utc_month_start_unix_at(ts_unix: i64) -> i64 {
    use chrono::Datelike;
    let Some(now) = chrono::DateTime::from_timestamp(ts_unix, 0) else {
        return 0;
    };
    chrono::NaiveDate::from_ymd_opt(now.year(), now.month(), 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|dt| dt.and_utc().timestamp())
        .unwrap_or(0)
}

#[cfg(test)]
pub fn utc_month_start_unix() -> i64 {
    utc_month_start_unix_at(now_unix())
}

/// ISO8601/RFC3339 문자열을 unix 초로 파싱한다. 오프셋(+09:00)·
/// 소수초 표기가 섞이면 문자열 사전순 비교가 시간순과 어긋나므로
/// 쿨다운 판정은 전부 이 파싱을 거친다(BC2).
pub fn parse_iso_unix(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text.trim())
        .ok()
        .map(|dt| dt.timestamp())
}

/// 쿨다운이 아직 유효한지 파싱해 판정한다. 파싱할 수 없는 값은
/// 깨진 기록으로 보고 보수적으로 유효한 것으로 취급한다(키 재등록이
/// 지우는 복구 경로가 있다). 만료 경계(같음)는 만료로 본다.
pub fn cooldown_active(until: &str, now_unix: i64) -> bool {
    // 소수초까지 비교한다. 초 단위로 자르면 만료 직전 쿨다운이
    // 최대 1초 일찍 풀린다.
    match chrono::DateTime::parse_from_rfc3339(until.trim()) {
        Ok(dt) => dt.timestamp_millis() > now_unix.saturating_mul(1000),
        Err(_) => !until.trim().is_empty(),
    }
}

/// UTC ISO 원문을 내 PC 시간대 표기로 바꾼다. 화면·오류 문구에
/// UTC 원문을 그대로 내보내면 사용자가 자기 시각으로 오인한다(BC2).
/// 파싱할 수 없으면 원문 대신 안내 문구를 낸다.
pub fn format_iso_local(text: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(text.trim()) {
        Ok(dt) => format!(
            "{} (내 PC 시간)",
            dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S")
        ),
        Err(_) => "시각 정보 없음".to_string(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProviderState {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub last4: Option<String>,
    /// 키 없이 연결로 치는 경우(ollama 키 선택)를 표시한다.
    pub connected_flag: bool,
    pub disabled_reason: Option<String>,
    pub cooldown_until: Option<String>,
    /// 설정 세대(v5). 키 저장·삭제마다 1씩 오르고, 건강 상태 전이
    /// CAS가 이 값을 함께 대조한다(DF2).
    pub config_generation: i64,
}

/// 라우팅 기록 1건(본문 없음). candidates는 후보 업체 코드의 전체
/// 순서 목록이다(시도한 업체 1곳만이 아니다).
#[derive(Clone, Debug)]
pub struct RoutingRecord {
    /// 질문 1건의 식별자. 같은 질문의 시도들은 같은 값을 공유해
    /// 하루 질문 수(COUNT DISTINCT request_id)를 셀 수 있다.
    pub request_id: Option<String>,
    pub specialty: String,
    /// 분류 확신도 0.0~1.0 실제값. 분류를 거치지 않았으면 None.
    pub confidence: Option<f64>,
    pub candidates: Vec<String>,
    /// 이 시도가 향한 업체. 시도 전에 막힌 질문 단위 기록은 None.
    pub provider: Option<String>,
    /// 시도한 모델명. provider가 없으면 None.
    pub model: Option<String>,
    /// 시도 업체의 라우팅 점수.
    pub score: Option<f64>,
    /// mock|blocked|cancelled|failed|success 중 하나.
    pub status: String,
    /// 성공한 업체. 성공(success=true)일 때만 채운다.
    pub chosen_provider: Option<String>,
    pub latency_ms: Option<i64>,
    pub success: bool,
    pub http_status: Option<i64>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingProviderStats {
    pub provider: String,
    pub total: i64,
    pub succeeded: i64,
    pub avg_latency_ms: Option<f64>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingStatusStats {
    pub status: String,
    pub total: i64,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingDayStats {
    /// UTC 날짜(YYYY-MM-DD). ts(UTC ISO)의 날짜 부분이다.
    pub day: String,
    /// 그날 질문 수(서로 다른 request_id 수).
    pub questions: i64,
    pub attempts: i64,
    pub succeeded: i64,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingSpecialtyStats {
    pub specialty: String,
    pub total: i64,
    pub succeeded: i64,
    pub avg_confidence: Option<f64>,
}

/// routing_log 집계. since_unix 이후 기록만 센다(0이면 전체).
/// 날짜 경계·by_day·questions_today는 전부 UTC 기준이다(화면 고지).
#[derive(Serialize, Clone, Debug, Default)]
pub struct RoutingStats {
    /// 집계 시작 시각(unix 초, UTC). 0이면 전체 기간이다.
    pub since_unix: i64,
    /// 집계 생성 시각(ISO 8601 UTC). 화면 신선도 표시용이다.
    pub generated_at: String,
    /// 시도 기록 수(행 수, 제외 범주 포함 전체).
    pub total: i64,
    /// 질문 수(서로 다른 request_id 수, 조회 구간 안).
    pub questions: i64,
    /// 오늘(UTC) 질문 수. 조회 구간과 무관하게 오늘 하루 기준이다.
    pub questions_today: i64,
    pub succeeded: i64,
    pub failed: i64,
    /// 성공률 분모: 실제 호출이 끝난 시도만(status success|failed,
    /// 업체 테스트 제외). 차단·취소·모의·테스트는 아래 excluded_*로
    /// 분리해 분모를 오염시키지 않는다. 옛 행(status 없음)은
    /// success 여부로 success/failed로 간주해 기존 데이터와 호환된다.
    pub eligible_total: i64,
    /// 분모 안 성공 수.
    pub eligible_succeeded: i64,
    /// 분모에서 뺀 차단 시도 수(호출 전 차단 포함).
    pub excluded_blocked: i64,
    /// 분모에서 뺀 취소 시도 수(옛 취소 행은 failed로 남아 구분 불가).
    pub excluded_cancelled: i64,
    /// 분모에서 뺀 모의 시도 수.
    pub excluded_mock: i64,
    /// 분모에서 뺀 업체 테스트(specialty=provider_test) 시도 수.
    /// 차단·취소·모의로 이미 센 테스트 행은 중복해 세지 않는다.
    pub excluded_test: i64,
    /// eligible_succeeded/eligible_total. 분모가 0이면 0.0.
    pub success_rate: f64,
    pub avg_latency_ms: Option<f64>,
    pub avg_confidence: Option<f64>,
    pub by_provider: Vec<RoutingProviderStats>,
    pub by_specialty: Vec<RoutingSpecialtyStats>,
    pub by_status: Vec<RoutingStatusStats>,
    /// 날짜별 질문·시도 수(최근 날짜부터).
    pub by_day: Vec<RoutingDayStats>,
}

pub struct Db {
    conn: Mutex<Connection>,
    /// 이 Db 인스턴스를 연 시각(unix 초, EH2). 시작 시 중단 행 마감은
    /// 이 시각 이전 행만 대상으로 해, 실행 중(나이 0초 포함) 행을
    /// 마감하지 않는다.
    opened_at_unix: i64,
    /// 시작 자가복구에서 끝내 복구하지 못한 항목(EM2 결함1). 중복
    /// 병합·유일 인덱스 생성 실패를 로그에만 남기지 않고 모아 두어,
    /// app_get_info의 db_repair_warning으로 시작 배너에 표면화한다.
    repair_failures: Vec<String>,
    /// 시험 전용 고장 주입(EW2 결함3): provider_state 읽기 횟수와
    /// 실패시킬 순번(-1=꺼짐). 사후 검증 조회 실패를 재현한다.
    #[cfg(test)]
    state_read_calls: std::sync::atomic::AtomicI64,
    #[cfg(test)]
    state_read_fail_at: std::sync::atomic::AtomicI64,
}

/// PRAGMA table_xinfo 한 행 중 복구에 필요한 정보(EX2 결함8).
struct ColumnInfo {
    name: String,
    pk: i64,
    hidden: i64,
}

impl Db {
    /// 이 인스턴스를 연 시각(unix 초). 시작 마감 컷오프 기준이다(EH2).
    pub fn opened_at_unix(&self) -> i64 {
        self.opened_at_unix
    }

    /// 시작 자가복구 실패 목록(EM2 결함1). 비어 있으면 None이다.
    /// 화면 배너 문구로 그대로 쓰며, 실패한 테이블·사유를 함께 알린다.
    pub fn repair_warning(&self) -> Option<String> {
        if self.repair_failures.is_empty() {
            None
        } else {
            Some(format!(
                "데이터베이스 일부 항목을 자동으로 복구하지 못했거나 대체했습니다: {}. \
                 조회와 질문 전송은 계속 쓸 수 있지만, 해당 항목의 저장·갱신이 \
                 실패할 수 있습니다. 프로그램을 다시 시작해 보고, 계속되면 \
                 도움말의 데이터베이스 복원 절차를 확인해 주세요.",
                self.repair_failures.join("; ")
            ))
        }
    }

    pub fn open(path: &Path) -> ApiResult<Self> {
        let conn = Connection::open(path)
            .map_err(|e| internal(format!("DB 열기 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        Self::init(conn, Some(path))
    }

    #[cfg(test)]
    pub fn open_in_memory() -> ApiResult<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| internal(format!("메모리 DB 열기 실패: {e}")))?;
        Self::init(conn, None)
    }

    /// 시작 절차: 무결성 검사 → 버전 확인(새 버전이면 거부) → 백업 → 순차
    /// 마이그레이션 → usage 보존기간 정리. 어느 단계든 실패하면 열지 않는다
    /// (보존기간 정리만 예외: 집안일 실패로 앱 시작을 막지 않는다).
    fn init(mut conn: Connection, path: Option<&Path>) -> ApiResult<Self> {
        let opened_at_unix = now_unix();
        // 백업 임시파일 크래시 잔존 정리(EM2 결함5): 백업 도중
        // 종료되면 같은 폴더에 .*.tmp.* 파일이 본문을 담은 채
        // 남는다. 시작 초반에 지우고 로그를 남긴다(실패해도 시작은
        // 막지 않는다).
        // 자가복구 실패 수집(EM2 결함1): 중복 병합·유일 인덱스
        // 생성이 끝내 실패하면 로그에만 남기지 않고 모아 시작
        // 배너(db_repair_warning)로 표면화한다.
        let mut repair_failures: Vec<String> = Vec::new();
        // 연결 로컬 설정만 먼저 건다. journal_mode=WAL은 파일 헤더를 바꾸므로
        // 새 버전 DB 거부 판정 뒤에 적용해, 거부 시 파일을 건드리지 않는다.
        // secure_delete=ON: 삭제된 페이지 내용을 0으로 덮어, 전부삭제 뒤에도
        // 본문이 freelist 페이지에 물리 잔존하지 않게 한다(연결 단위 설정이라
        // 이 Db 연결의 모든 삭제에 적용된다).
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;
             PRAGMA synchronous=NORMAL;
             PRAGMA secure_delete=ON;",
        )
        .map_err(|e| {
            // 손상 파일은 quick_check 전에 여기서 먼저 실패할 수 있어
            // 복원 안내를 함께 붙인다(CT2).
            internal(format!("DB 초기화 실패: {e}. {DB_RESTORE_GUIDANCE}"))
        })?;
        Self::quick_check(&conn)?;
        let version = Self::effective_version(&conn)?;
        if version > SUPPORTED_DB_VERSION {
            return Err(internal(format!(
                "DB 버전 {version}은(는) 이 앱(지원 버전 {SUPPORTED_DB_VERSION})보다 새 버전이라 열 수 없습니다. \
                 최신 앱으로 업데이트해 주세요. 데이터는 변경하지 않았습니다. \
                 백업으로 되돌리려면 {DB_RESTORE_GUIDANCE}"
            )));
        }
        // 임시파일 정리는 무결성 검사·새 버전 거부를 통과한 뒤에만
        // 한다(EX2 결함12): 거부될 DB의 파일은 건드리지 않는다.
        if let Some(path) = path {
            Self::cleanup_stale_backup_tmp_files(path);
        }
        if version < SUPPORTED_DB_VERSION {
            // 기존 데이터가 있는 DB(version>=1)만 백업한다. 빈 새 DB는 백업할 게 없다.
            // 백업의 wal_checkpoint는 journal_mode=WAL을 건 같은 연결에서는
            // "database table is locked"로 실패하므로 WAL 적용 전에 한다
            // (이미 WAL인 DB는 여는 것만으로 WAL 상태라 체크포인트가 동작한다).
            if let (Some(path), true) = (path, version >= 1) {
                Self::backup_before_migration(&conn, path, version)?;
            }
        }
        // WAL 전환 결과를 검증한다(AS2): PRAGMA는 실패해도 오류 없이
        // 기존 모드(예: delete)를 돌려줄 수 있어, execute_batch만으로는
        // WAL이 아닌 채로 마이그레이션·쓰기가 진행될 수 있다. 파일 DB는
        // "wal"이 아니면 중단하고, 메모리 DB는 "memory"가 정상이다.
        let journal_mode: String = conn
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .map_err(|e| internal(format!("DB 초기화 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        let expected_mode = if path.is_some() { "wal" } else { "memory" };
        if !journal_mode.eq_ignore_ascii_case(expected_mode) {
            return Err(internal(format!(
                "DB를 WAL 모드로 전환하지 못해(현재 {journal_mode}) 열 수 없습니다. \
                 데이터 폴더가 로컬 디스크인지, 다른 프로그램이 DB를 잡고 있지 않은지 확인해 주세요. \
                 {DB_RESTORE_GUIDANCE}"
            )));
        }
        if version < SUPPORTED_DB_VERSION {
            for target in (version + 1)..=SUPPORTED_DB_VERSION {
                Self::migrate_step(&mut conn, target, &mut repair_failures)?;
            }
        }
        // 부분 적용 자가복구(CT2·DF2·EB2·ED2): user_version만
        // 올라가고 핵심 테이블·컬럼 일부가 없는 DB(마이그레이션
        // 중간 종료·수동 교체 등)는 위 마이그레이션을 건너뛰어 이후
        // 조회·저장이 전부 실패한다. v5 핵심 테이블 전수(settings·
        // usage·history·stream_leases·corrections·preferences·
        // routing_log·correction_once_keys·preference_manual(존재
        // 시)·onboarding·provider_state)의 누락 테이블·컬럼을
        // 멱등하게 보완하고 타입 손상값(BLOB·문자열 플래그 등)을
        // 정규화한다. 스키마 버전(v5)은 올리지 않는다. 새 버전 DB
        // 거부는 위에서 이미 끝났으므로 다운그레이드 동작은 바뀌지
        // 않는다.
        //
        // 복구 원자성·백업(EX2 결함1·2): 복구 전체를 단일
        // 트랜잭션으로 수행해 중간 실패 시 부분 병합·삭제가 남지
        // 않게 한다. 파일 DB이고 마이그레이션 백업이 이번 시작에
        // 없었으며(버전 v5) 실제 변경(행 변경 또는 스키마 변경)이
        // 생기는 복구면, 트랜잭션을 롤백하고 복구 전 백업을 먼저
        // 남긴 뒤 같은 복구를 다시 수행한다. 변경이 없는 정상
        // 시작은 백업 churn 없이 그대로 커밋한다. 백업 자체가
        // 실패하면 무백업 파괴적 복구를 하지 않고 시작을 중단한다.
        let had_user_tables = Self::user_table_count(&conn).unwrap_or(0) > 0;
        let needs_backup_probe =
            path.is_some() && version >= SUPPORTED_DB_VERSION && had_user_tables;
        // 마이그레이션 단계에서 모인 실패는 복구 재수행과 무관하게 유지한다.
        let prior_failures = std::mem::take(&mut repair_failures);
        {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| {
                    internal(format!(
                        "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                    ))
                })?;
            let changes_before = tx.total_changes();
            let schema_before = Self::schema_version_conn(&tx);
            let mut run_failures: Vec<String> = Vec::new();
            match Self::run_self_repair(&tx, &mut run_failures) {
                Ok(()) => {}
                Err(e) => {
                    let _ = tx.rollback();
                    return Err(e);
                }
            }
            let changed = tx.total_changes() != changes_before
                || Self::schema_version_conn(&tx) != schema_before;
            if needs_backup_probe && changed {
                // 파괴적일 수 있는 복구: 롤백 → 백업 → 재수행.
                tx.rollback().map_err(|e| {
                    internal(format!(
                        "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                    ))
                })?;
                if let Some(path) = path {
                    match Self::backup_before_migration(&conn, path, version) {
                        Ok(()) => {
                            crate::diag_log("[pickzero] 자가복구 전 백업을 남겼습니다(EX2 결함1).")
                        }
                        Err(e) => {
                            // 무백업 파괴적 복구 금지(EX2 결함1):
                            // 백업에 실패하면 복구를 수행하지 않고
                            // 중단한다(데이터는 복구 전 상태 그대로).
                            return Err(internal(format!(
                                "자가복구 전 백업에 실패해 복구를 중단합니다: {e}.                                  디스크 공간과 데이터 폴더 쓰기 권한을 확인한 뒤 다시 실행해 주세요.                                  {DB_RESTORE_GUIDANCE}"
                            )));
                        }
                    }
                }
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|e| {
                        internal(format!(
                            "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                        ))
                    })?;
                let mut rerun_failures: Vec<String> = Vec::new();
                match Self::run_self_repair(&tx, &mut rerun_failures) {
                    Ok(()) => {}
                    Err(e) => {
                        let _ = tx.rollback();
                        return Err(e);
                    }
                }
                tx.commit().map_err(|e| {
                    internal(format!(
                        "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                    ))
                })?;
                repair_failures = prior_failures;
                for failure in rerun_failures {
                    Self::push_repair_failure(&mut repair_failures, failure);
                }
            } else {
                tx.commit().map_err(|e| {
                    internal(format!(
                        "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                    ))
                })?;
                repair_failures = prior_failures;
                for failure in run_failures {
                    Self::push_repair_failure(&mut repair_failures, failure);
                }
            }
        }
        // 보존정책 호출 지점: 시작할 때마다 usage·routing_log의
        // 보존기간(각 400일) 초과 행을 지운다. 실패해도 시작은 막지
        // 않는다(명시 호출 prune_old_usage/prune_old_routing_log는
        // 오류를 돌려준다).
        // 먼 미래 기록 정규화(CZ2 결함3): 시계가 미래로 틀어진 동안
        // 쌓인 행·쿨다운을 현재 기준으로 당긴 뒤 보존 정리를 한다.
        // 실패해도 시작은 막지 않는다(창 집계의 미래 상한이 다리).
        // 대신 실패를 로그로 남겨(EM2 결함6) 조용히 삼키지 않는다.
        if let Err(e) = Self::normalize_future_timestamps(&conn, now_unix()) {
            crate::diag_log(&format!(
                "[pickzero] 먼 미래 기록 정규화 실패(시작은 계속): {e}"
            ));
        }
        if let Err(e) = Self::prune_usage_conn(&conn, USAGE_RETENTION_DAYS) {
            crate::diag_log(&format!(
                "[pickzero] usage 보존 정리 실패(시작은 계속, 다음 시작 때 재시도): {e}"
            ));
        }
        if let Err(e) = Self::prune_routing_conn(&conn, ROUTING_LOG_RETENTION_DAYS) {
            crate::diag_log(&format!(
                "[pickzero] routing_log 보존 정리 실패(시작은 계속, 다음 시작 때 재시도): {e}"
            ));
        }
        Ok(Self {
            conn: Mutex::new(conn),
            opened_at_unix,
            repair_failures,
            #[cfg(test)]
            state_read_calls: std::sync::atomic::AtomicI64::new(0),
            #[cfg(test)]
            state_read_fail_at: std::sync::atomic::AtomicI64::new(-1),
        })
    }

    /// PRAGMA quick_check. "ok"가 아닌 행이 하나라도 있으면 열기를 거부한다.
    fn quick_check(conn: &Connection) -> ApiResult<()> {
        // 손상 시 자동 복원은 하지 않는다(CT2). 대신 어느 단계에서
        // 실패하든 wal/shm 제거를 포함한 수동 복원 절차를 오류에 붙인다.
        let mut stmt = conn
            .prepare("PRAGMA quick_check")
            .map_err(|e| internal(format!("DB 무결성 검사 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| internal(format!("DB 무결성 검사 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        let mut problems = Vec::new();
        for row in rows {
            let line = row.map_err(|e| {
                internal(format!("DB 무결성 검사 실패: {e}. {DB_RESTORE_GUIDANCE}"))
            })?;
            if line != "ok" {
                problems.push(line);
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(internal(format!(
                "DB 무결성 검사(quick_check)에 실패해 열 수 없습니다: {}. {DB_RESTORE_GUIDANCE}",
                problems.join("; ")
            )))
        }
    }

    /// user_version을 읽되, 도입 전 DB(user_version=0인데 테이블 존재)는
    /// v1로 간주한다. 테이블이 하나도 없는 빈 DB는 v0(신규)이다.
    fn effective_version(conn: &Connection) -> ApiResult<i64> {
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| internal(format!("DB 버전 확인 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        if version < 0 {
            return Err(internal(format!(
                "DB 버전 값이 잘못돼({version}) 열 수 없습니다. {DB_RESTORE_GUIDANCE}"
            )));
        }
        if version > 0 {
            return Ok(version);
        }
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type='table' AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )
            .map_err(|e| internal(format!("DB 버전 확인 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        Ok(if tables > 0 { 1 } else { 0 })
    }

    /// 백업 파일명 접미사(`.bak-` 뒤) 파싱(EX2 결함23·24).
    /// `<버전>` 또는 `<버전>-<세대>`만 인정하고, 선행 0이 있는
    /// 표기(`01`)도 같은 버전으로 정규화해 개수 판정에 쓴다.
    fn parse_backup_suffix(suffix: &str) -> Option<(String, String)> {
        let (version, generation) = match suffix.split_once('-') {
            Some((version, generation)) => (version, generation),
            None => (suffix, "1"),
        };
        if version.is_empty()
            || generation.is_empty()
            || !version.bytes().all(|b| b.is_ascii_digit())
            || !generation.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        // i64를 넘는 접미사도 개수 판정에서 빠지지 않게 선행 0을
        // 지운 문자열로 정규화한다(EX2 결함24). 크기 비교는
        // (길이, 사전순)으로 한다.
        let normalize = |text: &str| {
            let trimmed = text.trim_start_matches('0');
            if trimmed.is_empty() {
                "0".to_string()
            } else {
                trimmed.to_string()
            }
        };
        Some((normalize(version), normalize(generation)))
    }

    /// 정규화된 숫자 문자열 크기 비교(길이 우선, 동길이 사전순).
    fn cmp_numeric_text(a: &str, b: &str) -> std::cmp::Ordering {
        a.len().cmp(&b.len()).then_with(|| a.cmp(b))
    }

    /// 백업 임시파일 크래시 잔존 정리(EM2 결함5, EX2 결함12).
    /// 백업은 같은 폴더에 `.<백업명>.tmp.<pid>.<nanos>.<seq>` 임시
    /// 파일을 만들어 교체하므로, 도중 종료되면 본문을 담은 임시
    /// 파일이 남는다. 종전 `.*.tmp.*` 패턴은 다른 프로그램의
    /// 임시 파일까지 지웠으므로, 자기 DB 파일명 기반 백업명
    /// 접두사와 버전 판정을 통과한 일반 파일만 지운다.
    /// 링크·디렉터리는 건드리지 않으며, 실패해도 시작을 막지 않는다.
    fn cleanup_stale_backup_tmp_files(path: &Path) {
        let Some(file_name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        let prefix = format!(".{file_name}.bak-");
        let dir = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => std::path::PathBuf::from("."),
        };
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                crate::diag_log(&format!(
                    "[pickzero] 백업 임시파일 잔존 확인을 건너뜁니다(폴더 읽기 실패): {e}"
                ));
                return;
            }
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // .<파일명>.bak-<버전>[-<세대>].tmp.<pid>.<nanos>.<seq>만 대상이다.
            let Some(rest) = name.strip_prefix(&prefix) else {
                continue;
            };
            let Some((suffix, tmp_rest)) = rest.split_once(".tmp.") else {
                continue;
            };
            if Self::parse_backup_suffix(suffix).is_none()
                || tmp_rest.is_empty()
                || !tmp_rest.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            {
                continue;
            }
            // 링크를 따라가 엉뚱한 파일을 지우지 않는다.
            let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
            if !is_file {
                continue;
            }
            match std::fs::remove_file(entry.path()) {
                Ok(()) => crate::diag_log(&format!(
                    "[pickzero] 크래시로 남은 백업 임시파일을 지웠습니다: {name}"
                )),
                Err(e) => crate::diag_log(&format!(
                    "[pickzero] 백업 임시파일({name})을 지우지 못했습니다: {e}"
                )),
            }
        }
    }

    /// 마이그레이션·자가복구 전 파일 복사 백업: 같은 폴더
    /// `<파일명>.bak-<기존버전>`(이미 있으면 `-<세대>` 접미사).
    /// WAL 내용을 본 파일에 합친(checkpoint) 뒤 복사하며, 다른 프로세스가
    /// 쓰고 있어 합치지 못하거나 복사에 실패하면 오류로 중단한다.
    ///
    /// 원자화(AS2·EX2 결함23): 기존 백업을 덮어쓰지 않는다.
    /// 같은 폴더 임시 파일에 쓰고 fsync한 뒤, 비어 있는 목적지
    /// 이름에만 hard_link로 연결하고 임시 이름을 지운다(목적지가
    /// 그사이 생겼으면 다음 세대 이름으로 넘어간다). 링크·기존
    /// 파일이 있는 이름은 따라가거나 덮지 않고 건너뛰므로, 옛
    /// 백업이 반쯤 덮인 상태로 남거나 링크 대상이 바뀌지 않는다.
    /// 임시 파일 크기와 SHA-256이 원본과 같은지 검증한 뒤에만
    /// 연결한다. 원본이 복사 도중 바뀌어도 해시 재대조로 잡아 중단한다.
    fn backup_before_migration(conn: &Connection, path: &Path, version: i64) -> ApiResult<()> {
        let busy: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .map_err(|e| {
                internal(format!(
                    "DB 백업 전 WAL 정리 실패: {e}. {DB_RESTORE_GUIDANCE}"
                ))
            })?;
        if busy != 0 {
            return Err(internal(
                "다른 프로세스가 DB를 사용 중이라 마이그레이션 백업을 만들 수 없습니다. \
                 앱을 모두 종료한 뒤 다시 실행해 주세요.",
            ));
        }
        let mut backup_name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        backup_name.push(format!(".bak-{version}"));
        let backup_path = path.with_file_name(&backup_name);
        let dir = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => std::path::PathBuf::from("."),
        };
        // 고유 임시 파일(create_new)에 원본을 스트리밍 복사하며 해시를 잰다.
        use std::io::{Read as _, Write as _};
        use std::sync::atomic::{AtomicU64, Ordering};
        static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
        let mut tmp_path = None;
        let mut tmp_file = None;
        for attempt in 0..16 {
            let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let candidate = dir.join(format!(
                ".{}.tmp.{}.{nanos}.{seq}",
                backup_name.to_string_lossy(),
                std::process::id()
            ));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => {
                    tmp_path = Some(candidate);
                    tmp_file = Some(file);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt + 1 < 16 => {
                    continue;
                }
                Err(e) => {
                    return Err(internal(format!(
                        "DB 마이그레이션 백업({})에 실패해 중단합니다: {e}",
                        backup_path.display()
                    )));
                }
            }
        }
        let (tmp_path, mut tmp_file) = match (tmp_path, tmp_file) {
            (Some(path), Some(file)) => (path, file),
            _ => {
                return Err(internal(format!(
                    "DB 마이그레이션 백업({})에 실패해 중단합니다: 임시 파일 이름을 만들지 못했습니다.",
                    backup_path.display()
                )));
            }
        };
        let copy_result = (|| -> ApiResult<(u64, String)> {
            use sha2::Digest as _;
            let mut source = std::fs::File::open(path).map_err(|e| {
                internal(format!(
                    "DB 마이그레이션 백업({})에 실패해 중단합니다: {e}",
                    backup_path.display()
                ))
            })?;
            let source_len = source
                .metadata()
                .map(|m| m.len())
                .map_err(|e| internal(format!("DB 마이그레이션 백업에 실패해 중단합니다: {e}")))?;
            let mut hasher = sha2::Sha256::new();
            let mut copied: u64 = 0;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = source.read(&mut buf).map_err(|e| {
                    internal(format!(
                        "DB 마이그레이션 백업({})에 실패해 중단합니다: {e}",
                        backup_path.display()
                    ))
                })?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                tmp_file.write_all(&buf[..n]).map_err(|e| {
                    internal(format!(
                        "DB 마이그레이션 백업({})에 실패해 중단합니다: {e}",
                        backup_path.display()
                    ))
                })?;
                copied += n as u64;
            }
            tmp_file.sync_all().map_err(|e| {
                internal(format!(
                    "DB 마이그레이션 백업({})에 실패해 중단합니다: {e}",
                    backup_path.display()
                ))
            })?;
            if copied != source_len {
                return Err(internal(format!(
                    "DB 마이그레이션 백업({})이 불완전해({copied}/{source_len}바이트) 중단합니다.",
                    backup_path.display()
                )));
            }
            Ok((
                copied,
                hasher
                    .finalize()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            ))
        })();
        drop(tmp_file);
        let (copied, source_hash) = match copy_result {
            Ok(done) => done,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(e);
            }
        };
        // 검증: 임시 파일 크기·해시가 원본 복사분과 같고, 원본 자체도
        // 복사 뒤 바뀌지 않았는지 다시 해시해 대조한다.
        let verified = (|| -> ApiResult<()> {
            let tmp_len = std::fs::metadata(&tmp_path).map(|m| m.len()).unwrap_or(0);
            if tmp_len != copied {
                return Err(internal(format!(
                    "DB 마이그레이션 백업({})이 불완전해({tmp_len}/{copied}바이트) 중단합니다.",
                    backup_path.display()
                )));
            }
            if Self::sha256_file(&tmp_path)? != source_hash
                || Self::sha256_file(path)? != source_hash
            {
                return Err(internal(format!(
                    "DB 마이그레이션 백업({})의 해시가 원본과 달라 중단합니다. \
                     앱을 모두 종료한 뒤 다시 실행해 주세요.",
                    backup_path.display()
                )));
            }
            Ok(())
        })();
        if let Err(e) = verified {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }
        // 비어 있는 목적지 이름에만 연결한다(EX2 결함23). 기존
        // 백업·링크·디렉터리가 있는 이름은 덮거나 따라가지 않고
        // 세대 접미사를 올려 건너뛴다. hard_link는 목적지가
        // 그사이 생겼으면 실패하므로 경합에서도 덮어쓰지 않는다.
        let mut chosen_path: Option<std::path::PathBuf> = None;
        let mut link_error: Option<std::io::Error> = None;
        for generation in 1..=1000i64 {
            let candidate = if generation == 1 {
                backup_path.clone()
            } else {
                let mut name = backup_name.clone();
                name.push(format!("-{generation}"));
                path.with_file_name(&name)
            };
            if std::fs::symlink_metadata(&candidate).is_ok() {
                continue;
            }
            match std::fs::hard_link(&tmp_path, &candidate) {
                Ok(()) => {
                    chosen_path = Some(candidate);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    link_error = Some(e);
                    break;
                }
            }
        }
        let Some(chosen_path) = chosen_path else {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(internal(format!(
                "DB 마이그레이션 백업({})에 실패해 중단합니다: {}",
                backup_path.display(),
                link_error
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "비어 있는 백업 파일명이 없습니다.".to_string())
            )));
        };
        let _ = std::fs::remove_file(&tmp_path);
        // 연결 자체가 전원 손실에도 남도록 폴더도 fsync한다(unix).
        // 이미 백업이 끝난 뒤라 실패해도 백업 실패로 되돌리지 않는다.
        #[cfg(unix)]
        {
            if let Ok(dir_file) = std::fs::File::open(&dir) {
                let _ = dir_file.sync_all();
            }
        }
        Self::prune_old_migration_backups(path, &chosen_path);
        Ok(())
    }

    /// 파일 SHA-256(hex). 백업 무결성 대조용 스트리밍 해시.
    fn sha256_file(path: &Path) -> ApiResult<String> {
        use sha2::Digest as _;
        use std::io::Read as _;
        let mut file = std::fs::File::open(path).map_err(|e| {
            internal(format!(
                "DB 마이그레이션 백업 검증({})에 실패해 중단합니다: {e}",
                path.display()
            ))
        })?;
        let mut hasher = sha2::Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf).map_err(|e| {
                internal(format!(
                    "DB 마이그레이션 백업 검증({})에 실패해 중단합니다: {e}",
                    path.display()
                ))
            })?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect())
    }

    /// 백업 보존 상한 적용: 방금 만든 백업(`keep_path`)을 반드시 남기고,
    /// 나머지 `<파일명>.bak-<버전>[-<세대>]` 일반 파일 중 최근 수정
    /// 순으로 합계 `MIGRATION_BACKUP_KEEP`개까지만 유지해 오래된 것을
    /// 지운다(EX2 결함24: `.bak-01`과 `.bak-1`은 같은 버전으로
    /// 정규화해 각각 개수로 세며, 방금 만든 파일 하나만 무조건
    /// 보존한다). 패턴이 다르거나 디렉터리·링크인 항목은 건드리지
    /// 않는다. 정리 실패는 마이그레이션을 막지 않는다(백업 자체는
    /// 이미 성공했고, 옛 백업이 남는 것보다 업그레이드를 막는 쪽이
    /// 더 나쁘다). 대신 로그를 남긴다.
    fn prune_old_migration_backups(path: &Path, keep_path: &Path) {
        let Some(file_name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        let dir = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => std::path::PathBuf::from("."),
        };
        let prefix = format!("{file_name}.bak-");
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                crate::diag_log(&format!(
                    "[pickzero] 마이그레이션 백업 목록을 읽지 못해 정리를 건너뜁니다: {e}"
                ));
                return;
            }
        };
        // (수정 시각, 버전, 세대, 경로). 수정 시각을 읽을 수 없으면
        // 가장 오래된 것으로 본다.
        let mut backups: Vec<(
            Option<std::time::SystemTime>,
            String,
            String,
            std::path::PathBuf,
        )> = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(suffix) = name.strip_prefix(&prefix) else {
                continue;
            };
            let Some((version, generation)) = Self::parse_backup_suffix(suffix) else {
                continue;
            };
            if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                let modified = entry.metadata().and_then(|m| m.modified()).ok();
                backups.push((modified, version, generation, entry.path()));
            }
        }
        // 방금 만든 백업은 상한 계산에 포함해 항상 보존한다(더 새 버전의
        // 백업이 이미 있어도 이번 복구 직전 상태가 복구 기준이다).
        backups.retain(|(_, _, _, candidate)| candidate != keep_path);
        backups.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(Self::cmp_numeric_text(&b.1, &a.1))
                .then(Self::cmp_numeric_text(&b.2, &a.2))
                .then(b.3.cmp(&a.3))
        });
        let others_to_keep = MIGRATION_BACKUP_KEEP.saturating_sub(1);
        for (_, _, _, old) in backups.into_iter().skip(others_to_keep) {
            if let Err(e) = std::fs::remove_file(&old) {
                crate::diag_log(&format!(
                    "[pickzero] 오래된 마이그레이션 백업({})을 지우지 못했습니다: {e}",
                    old.display()
                ));
            }
        }
    }

    /// 삭제 직후 WAL truncate 체크포인트(best-effort).
    /// 삭제 자체는 이미 커밋됐으므로, 다른 연결이 쓰고 있어 busy이거나
    /// 실패해도 삭제 성공으로 보고하고 로그만 남긴다(WAL에 남은 삭제 전
    /// 페이지가 다음 체크포인트·종료 때 정리되는 것까지 막지는 못한다).
    pub(crate) fn wal_checkpoint_truncate_best_effort(&self, context: &str) {
        match self.lock() {
            Ok(conn) => Self::wal_checkpoint_truncate_conn(&conn, context),
            Err(e) => crate::diag_log(&format!(
                "[pickzero] {context} 뒤 WAL 정리를 건너뜁니다: {e}"
            )),
        }
    }

    pub(crate) fn wal_checkpoint_truncate_conn(conn: &Connection, context: &str) {
        match conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            row.get::<_, i64>(0)
        }) {
            Ok(0) => {}
            Ok(busy) => crate::diag_log(&format!(
                "[pickzero] {context} 뒤 WAL 정리를 마치지 못했습니다(busy={busy}). \
                 삭제 자체는 완료됐고, 남은 WAL은 다음 체크포인트 때 정리됩니다."
            )),
            Err(e) => crate::diag_log(&format!(
                "[pickzero] {context} 뒤 WAL 정리에 실패했습니다: {e}. 삭제 자체는 완료됐습니다."
            )),
        }
    }

    /// 한 단계 마이그레이션을 트랜잭션 하나로 적용하고 user_version을 올린다.
    /// 단계는 모두 멱등(IF NOT EXISTS 등)이라 중간에 죽어도 다시 열면 이어진다.
    fn migrate_step(
        conn: &mut Connection,
        target: i64,
        repair_failures: &mut Vec<String>,
    ) -> ApiResult<()> {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        match target {
            1 => Self::migrate_to_v1(&tx)?,
            2 => Self::migrate_to_v2(&tx)?,
            3 => Self::migrate_to_v3(&tx)?,
            4 => Self::migrate_to_v4(&tx)?,
            5 => Self::migrate_to_v5(&tx, repair_failures)?,
            _ => {
                return Err(internal(format!(
                    "알 수 없는 DB 마이그레이션 단계입니다: v{target}. {DB_RESTORE_GUIDANCE}"
                )))
            }
        }
        tx.execute_batch(&format!("PRAGMA user_version = {target};"))
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        tx.commit()
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        Ok(())
    }

    fn migrate_to_v1(conn: &Connection) -> ApiResult<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS provider_state (
                 provider TEXT PRIMARY KEY,
                 base_url TEXT,
                 model TEXT,
                 last4 TEXT,
                 connected_flag INTEGER NOT NULL DEFAULT 0,
                 disabled_reason TEXT,
                 cooldown_until TEXT,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS usage (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 provider TEXT NOT NULL,
                 model TEXT NOT NULL,
                 day TEXT NOT NULL,
                 status TEXT NOT NULL,
                 http_status INTEGER,
                 latency_ms INTEGER,
                 purpose TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 ts_unix INTEGER,
                 tokens_est INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_usage_provider_day ON usage(provider, day);
             CREATE TABLE IF NOT EXISTS history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts TEXT NOT NULL,
                 specialty TEXT NOT NULL,
                 provider TEXT NOT NULL,
                 model TEXT NOT NULL,
                 status TEXT NOT NULL,
                 preview TEXT NOT NULL,
                 body TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_history_ts ON history(ts DESC);
             CREATE TABLE IF NOT EXISTS stream_leases (
                 lease_id TEXT PRIMARY KEY,
                 expires_at_unix INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS corrections (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 from_code TEXT NOT NULL,
                 to_code TEXT NOT NULL,
                 count INTEGER NOT NULL DEFAULT 1,
                 updated_at TEXT NOT NULL,
                 UNIQUE(from_code, to_code)
             );
             CREATE TABLE IF NOT EXISTS preferences (
                 code TEXT PRIMARY KEY,
                 weight REAL NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS onboarding (
                 id INTEGER PRIMARY KEY CHECK(id = 1),
                 done INTEGER NOT NULL DEFAULT 0,
                 step INTEGER NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL
             );",
        )
        .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        Self::ensure_usage_columns(conn)
    }

    /// v1→v2: routing_log 신설(본문 컬럼 없음) + usage 보존 정리용 인덱스.
    /// user_version 도입 전 DB는 v1로 간주돼 이 단계만 거치므로, 옛 usage
    /// 컬럼 보완(ensure_usage_columns)도 여기서 함께 한다.
    fn migrate_to_v2(conn: &Connection) -> ApiResult<()> {
        // v1로 간주된 옛 DB에 일부 기본 테이블이 없을 수 있어 먼저 보완한다(멱등).
        Self::migrate_to_v1(conn)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS routing_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts TEXT NOT NULL,
                 ts_unix INTEGER NOT NULL,
                 specialty TEXT NOT NULL,
                 confidence REAL,
                 candidates_json TEXT NOT NULL,
                 chosen_provider TEXT,
                 latency_ms INTEGER,
                 success INTEGER NOT NULL,
                 http_status INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_routing_log_ts ON routing_log(ts_unix);
             CREATE INDEX IF NOT EXISTS idx_routing_log_specialty_ts
                 ON routing_log(specialty, ts_unix);
             CREATE INDEX IF NOT EXISTS idx_routing_log_provider_ts
                 ON routing_log(chosen_provider, ts_unix);
             CREATE INDEX IF NOT EXISTS idx_usage_ts_unix ON usage(ts_unix);",
        )
        .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        Ok(())
    }

    /// v2→v3: routing_log 측정 컬럼(request_id·provider·model·score·
    /// status) 추가. 옛 행은 status를 success에서 유도하고, 실패 행의
    /// chosen_provider(옛 기록은 시도 업체를 넣었다)를 provider로 옮긴 뒤
    /// chosen을 비워 "chosen은 성공 시만" 규칙을 소급 적용한다.
    fn migrate_to_v3(conn: &Connection) -> ApiResult<()> {
        Self::migrate_to_v2(conn)?;
        // routing_log 이름이 뷰 등 다른 객체면 여기서 건드리지 않고
        // 시작 자가복구(ensure_core_schema)가 복구한다(EX2 결함8).
        if Self::object_kind(conn, "routing_log").as_deref() != Some("table") {
            return Ok(());
        }
        let columns = Self::table_columns(conn, "routing_log")?;
        for (column, decl) in [
            ("request_id", "TEXT"),
            ("provider", "TEXT"),
            ("model", "TEXT"),
            ("score", "REAL"),
            ("status", "TEXT"),
        ] {
            if !Self::has_column(&columns, column) {
                conn.execute_batch(&format!(
                    "ALTER TABLE routing_log ADD COLUMN {column} {decl};"
                ))
                .map_err(|e| {
                    internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}"))
                })?;
            }
        }
        conn.execute_batch(
            "UPDATE routing_log SET provider = chosen_provider
                 WHERE provider IS NULL AND chosen_provider IS NOT NULL;
             UPDATE routing_log SET chosen_provider = NULL WHERE success = 0;
             UPDATE routing_log SET status = CASE WHEN success = 1
                 THEN 'success' ELSE 'failed' END WHERE status IS NULL;
             CREATE INDEX IF NOT EXISTS idx_routing_log_request
                 ON routing_log(request_id);
             CREATE INDEX IF NOT EXISTS idx_routing_log_status_ts
                 ON routing_log(status, ts_unix);
             CREATE INDEX IF NOT EXISTS idx_routing_log_attempt_provider_ts
                 ON routing_log(provider, ts_unix);",
        )
        .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        Ok(())
    }

    /// v3→v4: onboarding.provider 추가(마법사 선택 업체 복원, AM2+BZ2).
    /// 옛 행은 NULL(미선택)로 남는다.
    fn migrate_to_v4(conn: &Connection) -> ApiResult<()> {
        Self::migrate_to_v3(conn)?;
        if Self::object_kind(conn, "onboarding").as_deref() != Some("table") {
            return Ok(());
        }
        let columns = Self::table_columns(conn, "onboarding")?;
        if !Self::has_column(&columns, "provider") {
            conn.execute_batch("ALTER TABLE onboarding ADD COLUMN provider TEXT;")
                .map_err(|e| {
                    internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}"))
                })?;
        }
        Ok(())
    }

    /// v4→v5: provider_state.config_generation 추가(DF2). 옛 행은
    /// 0에서 시작하고, 이후 키 저장·삭제마다 오른다.
    fn migrate_to_v5(conn: &Connection, repair_failures: &mut Vec<String>) -> ApiResult<()> {
        Self::migrate_to_v4(conn)?;
        Self::ensure_provider_state_columns(conn, repair_failures)
    }

    /// 누락 컬럼 멱등 보완(EB2). 테이블·컬럼 이름과 선언은 코드
    /// 상수만 받는다(사용자 입력 아님). 보완한 컬럼명을 돌려준다.
    fn ensure_columns(
        conn: &Connection,
        table: &str,
        columns: &[(&str, &str)],
    ) -> ApiResult<Vec<String>> {
        let existing = Self::table_columns(conn, table)?;
        let mut added = Vec::new();
        for (column, decl) in columns {
            if !Self::has_column(&existing, column) {
                conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl};"))
                    .map_err(|e| {
                        internal(format!(
                            "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                        ))
                    })?;
                added.push(column.to_string());
            }
        }
        if !added.is_empty() {
            crate::diag_log(&format!(
                "[pickzero] {table} 누락 컬럼을 보완했습니다(부분 스키마 자가복구): {}",
                added.join(", ")
            ));
        }
        Ok(added)
    }

    /// 자가복구 실패를 중복 없이 모은다(EM2 결함1). 마이그레이션과
    /// 시작 자가복구가 같은 항목을 두 번 시도해도 배너에 한 번만 뜬다.
    fn push_repair_failure(failures: &mut Vec<String>, message: String) {
        if !failures.contains(&message) {
            failures.push(message);
        }
    }

    /// 컬럼명 대소문자 무시 비교(EX2 결함8). SQLite 식별자는
    /// 대소문자를 구분하지 않으므로 `ID` 컬럼이 있는데 `id`를
    /// 또 추가하려 하면 시작이 실패한다.
    fn has_column(columns: &[String], column: &str) -> bool {
        columns.iter().any(|c| c.eq_ignore_ascii_case(column))
    }

    /// sqlite_master 객체 종류(table/view/index/trigger) 판정
    /// (EX2 결함8·11). 이름은 대소문자 무시로 찾고, 없으면 None.
    pub(crate) fn object_kind(conn: &Connection, name: &str) -> Option<String> {
        conn.query_row(
            "SELECT type FROM sqlite_master WHERE lower(name)=lower(?1)",
            params![name],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    /// 사용자 테이블 수(복구 전 백업 필요 판정용, EX2 결함1).
    fn user_table_count(conn: &Connection) -> ApiResult<i64> {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [],
            |row| row.get(0),
        )
        .map_err(|e| internal(format!("DB 버전 확인 실패: {e}. {DB_RESTORE_GUIDANCE}")))
    }

    /// PRAGMA schema_version(복구 변경 감지용). 실패하면 0.
    fn schema_version_conn(conn: &Connection) -> i64 {
        conn.query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap_or(0)
    }

    /// 시작 자가복구 전체(단일 트랜잭션 안에서 호출한다).
    fn run_self_repair(conn: &Connection, repair_failures: &mut Vec<String>) -> ApiResult<()> {
        Self::ensure_core_schema(conn, repair_failures)?;
        Self::ensure_onboarding_columns(conn, repair_failures)?;
        Self::ensure_provider_state_columns(conn, repair_failures)?;
        // 구 DB last4 소급 마스킹(EA2): 8자 이하 짧은 키의 끝자리를
        // 그대로 저장하던 옛 행과 임의 길이 손상값이 화면에 전량
        // 표시되지 않게 시작 때 가린다. 스키마 버전은 올리지 않는다.
        Self::mask_legacy_last4(conn);
        // 한도 집계 커버링 인덱스(BA2): 창별 COUNT/SUM이 테이블
        // 행을 읽지 않고 인덱스만으로 끝나게 한다. 이름 충돌 시
        // 정의 대조 후 재생성·고지한다(EX2 결함7). 실패해도
        // 집계 자체는 동작하므로 시작을 막지 않는다.
        Self::ensure_index_checked(
            conn,
            "idx_usage_provider_status_ts_tokens",
            "usage",
            "provider, status, ts_unix, tokens_est",
            false,
            repair_failures,
        );
        Ok(())
    }

    /// 테이블이 rowid를 가지는지 판정(EX2 결함8). WITHOUT ROWID
    /// 테이블은 rowid 기준 병합·id 재배정을 할 수 없어, 복구가
    /// 필요하면 실패 목록으로 고지하고 시작은 막지 않는다.
    pub(super) fn table_has_rowid(conn: &Connection, table: &str) -> bool {
        // PRAGMA table_list: schema, name, type, ncol, wr, strict.
        if let Ok(mut stmt) = conn.prepare("PRAGMA table_list") {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(4)?,
                ))
            }) {
                for row in rows.flatten() {
                    if row.0.eq_ignore_ascii_case(table) && row.1 == "table" {
                        return row.2 == 0;
                    }
                }
            }
        }
        // table_list를 못 읽으면 CREATE 문으로 판정한다.
        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master
                 WHERE type='table' AND lower(name)=lower(?1)",
                params![table],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten();
        match sql {
            Some(sql) => {
                let normalized = sql
                    .to_ascii_lowercase()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                !normalized.contains("without rowid")
            }
            None => true,
        }
    }

    /// 세이브포인트 원자 실행(EX2 결함2). 실패하면 이 단위만
    /// 롤백해 count 이중합산 같은 부분 반영이 남지 않는다.
    fn with_savepoint<T>(
        conn: &Connection,
        name: &str,
        op: impl FnOnce(&Connection) -> Result<T, rusqlite::Error>,
    ) -> Result<T, rusqlite::Error> {
        conn.execute_batch(&format!("SAVEPOINT {name};"))?;
        match op(conn) {
            Ok(value) => {
                conn.execute_batch(&format!("RELEASE {name};"))?;
                Ok(value)
            }
            Err(e) => {
                let _ = conn.execute_batch(&format!("ROLLBACK TO {name}; RELEASE {name};"));
                Err(e)
            }
        }
    }

    /// 값의 ISO 시각 순위(EX2 결함15): 파싱 가능한 ISO만 최신
    /// 판정에 쓰고, BLOB·쓰레기 TEXT는 가장 오래된 것으로 본다.
    pub(crate) fn iso_rank(value: &Value) -> (bool, i64) {
        match value {
            Value::Text(text) => match parse_iso_unix(text) {
                Some(ts) => (true, ts),
                None => (false, i64::MIN),
            },
            _ => (false, i64::MIN),
        }
    }

    /// 타입 손상 숫자 파싱(병합·정규화 공용). 해석 불가·비유한은 0.
    fn parse_count_value(value: &Value) -> i64 {
        match value {
            Value::Integer(v) => *v,
            Value::Real(v) if v.is_finite() => v.trunc() as i64,
            Value::Text(v) => v.trim().parse::<i64>().unwrap_or_else(|_| {
                v.trim()
                    .parse::<f64>()
                    .map(|f| if f.is_finite() { f.trunc() as i64 } else { 0 })
                    .unwrap_or(0)
            }),
            _ => 0,
        }
    }

    /// 인덱스 정의 대조 후 생성·재생성(EX2 결함7). 같은 이름의
    /// 인덱스가 다른 정의(컬럼·유일 여부·정렬)로 있으면
    /// CREATE INDEX IF NOT EXISTS가 조용히 무력화되므로,
    /// sqlite_master·index_list·index_xinfo로 대조해 다르면
    /// 지우고 다시 만든다. 이름이 테이블·뷰·트리거에 점유됐거나
    /// 제약 자동 인덱스라 지울 수 없으면 실패 목록으로 고지한다.
    fn ensure_index_checked(
        conn: &Connection,
        name: &str,
        table: &str,
        cols_spec: &str,
        unique: bool,
        repair_failures: &mut Vec<String>,
    ) {
        let expected: Vec<(String, bool)> = cols_spec
            .split(',')
            .map(|part| {
                let part = part.trim();
                let (column, desc) = if let Some(column) = part
                    .strip_suffix(" DESC")
                    .or_else(|| part.strip_suffix(" desc"))
                {
                    (column.trim(), true)
                } else if let Some(column) = part
                    .strip_suffix(" ASC")
                    .or_else(|| part.strip_suffix(" asc"))
                {
                    (column.trim(), false)
                } else {
                    (part, false)
                };
                (
                    column
                        .trim_matches(|c| c == '"' || c == '[' || c == ']' || c == '`')
                        .to_string(),
                    desc,
                )
            })
            .collect();
        let create_sql = format!(
            "CREATE {}INDEX {name} ON {table}({cols_spec});",
            if unique { "UNIQUE " } else { "" }
        );
        let fail = |repair_failures: &mut Vec<String>, message: String| {
            crate::diag_log(&format!("[pickzero] {message}"));
            Self::push_repair_failure(repair_failures, message);
        };
        match Self::object_kind(conn, name).as_deref() {
            None => {
                if let Err(e) = conn.execute_batch(&create_sql) {
                    fail(
                        repair_failures,
                        format!("{table} 인덱스({name}) 생성 실패: {e}"),
                    );
                }
            }
            Some("index") => {
                // 실제 이름·소유 테이블 대조.
                let owner: Option<(String, String, Option<String>)> = conn
                    .query_row(
                        "SELECT name, tbl_name, sql FROM sqlite_master
                         WHERE type='index' AND lower(name)=lower(?1)",
                        params![name],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Option<String>>(2)?,
                            ))
                        },
                    )
                    .optional()
                    .ok()
                    .flatten();
                let Some((actual_name, owner_table, index_sql)) = owner else {
                    return;
                };
                // index_list(table): seq, name, unique, origin, partial.
                let mut listed: Option<(bool, String, bool)> = None;
                if let Ok(mut stmt) = conn.prepare(&format!("PRAGMA index_list({table})")) {
                    if let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, i64>(4)?,
                        ))
                    }) {
                        for row in rows.flatten() {
                            if row.0.eq_ignore_ascii_case(name) {
                                listed = Some((row.1 != 0, row.2, row.3 != 0));
                            }
                        }
                    }
                }
                // index_xinfo: seqno, cid, name, desc, coll, key.
                let mut actual_cols: Vec<(String, bool)> = Vec::new();
                let quoted = actual_name.replace('\'', "''");
                if let Ok(mut stmt) = conn.prepare(&format!("PRAGMA index_xinfo('{quoted}')")) {
                    if let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, i64>(3)?,
                            row.get::<_, i64>(5)?,
                        ))
                    }) {
                        for row in rows.flatten() {
                            if row.2 != 0 {
                                actual_cols.push((row.0.unwrap_or_default(), row.1 != 0));
                            }
                        }
                    }
                }
                let cols_match = actual_cols.len() == expected.len()
                    && actual_cols
                        .iter()
                        .zip(expected.iter())
                        .all(|(a, e)| a.0.eq_ignore_ascii_case(&e.0) && a.1 == e.1);
                // 부분 인덱스·명시 COLLATE는 동등성 판정이 달라
                // 병합·ON CONFLICT와 어긋나므로 정의 불일치로 본다
                // (EX2 결함7·14). 우리가 만든 인덱스는 둘 다 없다.
                let explicit_collate = index_sql
                    .as_deref()
                    .map(|sql| {
                        sql.to_ascii_lowercase()
                            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                            .any(|word| word == "collate")
                    })
                    .unwrap_or(false);
                let definition_matches = owner_table.eq_ignore_ascii_case(table)
                    && listed
                        .as_ref()
                        .map(|(actual_unique, _, partial)| *actual_unique == unique && !*partial)
                        .unwrap_or(false)
                    && !explicit_collate
                    && cols_match;
                if definition_matches {
                    return;
                }
                let origin = listed.map(|(_, origin, _)| origin).unwrap_or_default();
                if origin != "c" {
                    fail(
                        repair_failures,
                        format!(
                            "{table} 인덱스({name}) 정의가 달라 재생성이 필요하지만 제약 인덱스라 지울 수 없습니다."
                        ),
                    );
                    return;
                }
                crate::diag_log(&format!(
                    "[pickzero] {table} 인덱스({name}) 정의가 달라 다시 만듭니다(자가복구)."
                ));
                let dropped = conn.execute_batch(&format!("DROP INDEX {actual_name};"));
                match dropped.and_then(|()| conn.execute_batch(&create_sql)) {
                    Ok(()) => {}
                    Err(e) => fail(
                        repair_failures,
                        format!("{table} 인덱스({name}) 재생성 실패: {e}"),
                    ),
                }
            }
            Some(other) => {
                fail(
                    repair_failures,
                    format!(
                        "{table} 인덱스({name}) 이름이 {other} 객체에 점유돼 만들 수 없습니다."
                    ),
                );
            }
        }
    }

    /// id 채움 트리거 정의 대조 후 생성·재생성(EX2 결함4·7).
    /// 부분 스키마 id 컬럼은 INSERT 때 NULL이 되므로 상시
    /// 트리거로 채우고, 기존 id와 충돌하면 다음 빈 id를 쓴다.
    fn ensure_id_fill_trigger(conn: &Connection, table: &str, repair_failures: &mut Vec<String>) {
        let name = format!("trg_{table}_id_fill_ed2");
        let create_sql = format!(
            "CREATE TRIGGER {name} AFTER INSERT ON {table} WHEN NEW.id IS NULL BEGIN
                 UPDATE {table} SET id = CASE
                     WHEN NEW.rowid > 0 AND NOT EXISTS(
                         SELECT 1 FROM {table}
                         WHERE typeof(id)='integer' AND id=NEW.rowid)
                         THEN NEW.rowid
                     WHEN (SELECT COALESCE(MAX(id), 0) FROM {table}
                           WHERE typeof(id)='integer') < 9223372036854775807
                         THEN (SELECT MAX(COALESCE(MAX(id), 0) + 1, 1) FROM {table}
                               WHERE typeof(id)='integer')
                     ELSE (SELECT MIN(candidate) FROM (
                               SELECT 1 AS candidate
                               UNION SELECT id + 1 FROM {table}
                               WHERE typeof(id)='integer' AND id >= 1
                                 AND id < 9223372036854775807)
                           WHERE candidate NOT IN (
                               SELECT id FROM {table}
                               WHERE typeof(id)='integer'))
                 END WHERE rowid = NEW.rowid;
             END;"
        );
        match Self::object_kind(conn, &name).as_deref() {
            None => {
                if let Err(e) = conn.execute_batch(&create_sql) {
                    Self::push_repair_failure(
                        repair_failures,
                        format!("{table} id 채움 트리거 생성 실패: {e}"),
                    );
                }
            }
            Some("trigger") => {
                let existing: Option<(String, String, Option<String>)> = conn
                    .query_row(
                        "SELECT name, tbl_name, sql FROM sqlite_master
                         WHERE type='trigger' AND lower(name)=lower(?1)",
                        params![name],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Option<String>>(2)?,
                            ))
                        },
                    )
                    .optional()
                    .ok()
                    .flatten();
                let Some((actual_name, owner_table, sql)) = existing else {
                    return;
                };
                let normalized = sql
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let expected_normalized = create_sql
                    .to_ascii_lowercase()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let definition_matches = owner_table.eq_ignore_ascii_case(table)
                    && normalized.trim_end_matches(';')
                        == expected_normalized.trim_end_matches(';');
                if definition_matches {
                    return;
                }
                crate::diag_log(&format!(
                    "[pickzero] {table} id 채움 트리거 정의가 달라 다시 만듭니다(자가복구)."
                ));
                let dropped = conn.execute_batch(&format!("DROP TRIGGER {actual_name};"));
                if let Err(e) = dropped.and_then(|()| conn.execute_batch(&create_sql)) {
                    Self::push_repair_failure(
                        repair_failures,
                        format!("{table} id 채움 트리거 재생성 실패: {e}"),
                    );
                }
            }
            Some(other) => {
                Self::push_repair_failure(
                    repair_failures,
                    format!(
                        "{table} id 채움 트리거({name}) 이름이 {other} 객체에 점유돼 만들 수 없습니다."
                    ),
                );
            }
        }
    }

    /// 부분 스키마 중복 행 병합·정리(EM2 결함1, EX2 결함2·13·14·15·22·25).
    /// PK·유일 제약이 없던 부분 스키마에 같은 키 행이 여럿 쌓이면
    /// 유일 인덱스 생성이 막혀 upsert가 영구히 닿지 않으므로,
    /// 인덱스를 만들기 전에 테이블별 규칙으로 한 행으로 병합한다.
    ///
    /// 중복 키 선별은 SQL GROUP BY로만 한다(전량 메모리 적재 금지,
    /// 구분자 충돌 없음). GROUP BY는 SQLite 동등성(INTEGER 1=REAL
    /// 1.0, 컬럼 COLLATE NOCASE)을 그대로 따르므로 병합 판정과
    /// 유일 인덱스 판정이 어긋나지 않는다. 유지 행은 파싱 가능한
    /// ISO updated_at이 가장 최신인 행(동점이면 rowid 큰 행)이며,
    /// BLOB·쓰레기 TEXT 시각은 가장 오래된 것으로 본다.
    /// stream_leases는 만료가 가장 늦은 행, correction_once_keys는
    /// created_at이 가장 최신인 행을 남긴다. corrections는 양수
    /// count만 합산해 1~상한으로 자르고, provider_state는
    /// config_generation 최대값(상한 캡)과 필드별 최신 비NULL
    /// 값을 유지해 세대(CAS) 후퇴와 필드 소실을 막는다. 키에
    /// NULL이 섞인 행은 유일 인덱스를 막지 않으므로 건드리지
    /// 않는다. 병합 전체는 테이블별 세이브포인트로 원자화하고,
    /// 실패하면 시작을 막지 않고 실패 목록에 모아 배너로 알린다.
    fn merge_duplicate_rows(
        conn: &Connection,
        table: &str,
        key_cols: &[&str],
        repair_failures: &mut Vec<String>,
    ) {
        let columns = match Self::table_columns(conn, table) {
            Ok(columns) => columns,
            Err(_) => return,
        };
        if key_cols.iter().any(|c| !Self::has_column(&columns, c)) {
            return;
        }
        // 중복 키만 SQL로 선별한다(EX2 결함22).
        let dup_keys: Vec<Vec<Value>> = {
            let not_null = key_cols
                .iter()
                .map(|c| format!("{c} IS NOT NULL"))
                .collect::<Vec<_>>()
                .join(" AND ");
            let sql = format!(
                "SELECT {} FROM {table} WHERE {not_null}
                 GROUP BY {} HAVING COUNT(*) > 1",
                key_cols.join(", "),
                key_cols.join(", ")
            );
            let mut stmt = match conn.prepare(&sql) {
                Ok(stmt) => stmt,
                Err(e) => {
                    Self::push_repair_failure(
                        repair_failures,
                        format!("{table} 중복 행 병합 실패: {e}"),
                    );
                    return;
                }
            };
            let rows = stmt.query_map([], |row| {
                let mut values = Vec::with_capacity(key_cols.len());
                for i in 0..key_cols.len() {
                    values.push(row.get::<_, Value>(i)?);
                }
                Ok(values)
            });
            match rows {
                Ok(rows) => match rows.collect::<Result<Vec<_>, _>>() {
                    Ok(keys) => keys,
                    Err(e) => {
                        Self::push_repair_failure(
                            repair_failures,
                            format!("{table} 중복 행 병합 실패: {e}"),
                        );
                        return;
                    }
                },
                Err(e) => {
                    Self::push_repair_failure(
                        repair_failures,
                        format!("{table} 중복 행 병합 실패: {e}"),
                    );
                    return;
                }
            }
        };
        if dup_keys.is_empty() {
            return;
        }
        if !Self::table_has_rowid(conn, table) {
            Self::push_repair_failure(
                repair_failures,
                format!(
                    "{table} 중복 행이 있지만 WITHOUT ROWID 테이블이라 자동 병합할 수 없습니다."
                ),
            );
            return;
        }
        let order_col = match table {
            "stream_leases" => Some("expires_at_unix"),
            "correction_once_keys" => Some("created_at"),
            _ if Self::has_column(&columns, "updated_at") => Some("updated_at"),
            _ => None,
        };
        let extra_col = match table {
            "corrections" if Self::has_column(&columns, "count") => Some("count"),
            "provider_state" if Self::has_column(&columns, "config_generation") => {
                Some("config_generation")
            }
            _ => None,
        };
        // provider_state 필드 병합 대상(EX2 결함15).
        let provider_fields: Vec<&str> = if table == "provider_state" {
            [
                "base_url",
                "model",
                "last4",
                "connected_flag",
                "disabled_reason",
                "cooldown_until",
            ]
            .into_iter()
            .filter(|c| Self::has_column(&columns, c))
            .collect()
        } else {
            Vec::new()
        };
        let mut select_cols: Vec<&str> = key_cols.to_vec();
        for col in [order_col, extra_col].into_iter().flatten() {
            if !select_cols.contains(&col) {
                select_cols.push(col);
            }
        }
        for col in &provider_fields {
            if !select_cols.contains(col) {
                select_cols.push(col);
            }
        }
        let order_idx = order_col.and_then(|col| select_cols.iter().position(|c| *c == col));
        let extra_idx = extra_col.and_then(|col| select_cols.iter().position(|c| *c == col));
        let field_idxs: Vec<(&str, usize)> = provider_fields
            .iter()
            .map(|col| (*col, select_cols.iter().position(|c| c == col).unwrap()))
            .collect();
        let where_clause = key_cols
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} IS ?{}", i + 1))
            .collect::<Vec<_>>()
            .join(" AND ");
        let select_sql = format!(
            "SELECT rowid, {} FROM {table} WHERE {where_clause}",
            select_cols.join(", ")
        );
        let result = Self::with_savepoint(conn, "ex2_merge", |conn| {
            let mut removed = 0usize;
            for key in &dup_keys {
                let group: Vec<(i64, Vec<Value>)> = {
                    let mut stmt = conn.prepare(&select_sql)?;
                    let rows = stmt.query_map(rusqlite::params_from_iter(key.iter()), |row| {
                        let mut values = Vec::with_capacity(select_cols.len());
                        for i in 0..select_cols.len() {
                            values.push(row.get::<_, Value>(i + 1)?);
                        }
                        Ok((row.get::<_, i64>(0)?, values))
                    })?;
                    rows.collect::<Result<Vec<_>, _>>()?
                };
                if group.len() < 2 {
                    continue;
                }
                // 유지 행 순위: 파싱 가능한 ISO만 최신 판정(EX2 결함15).
                // stream_leases 만료는 숫자 파싱값으로 비교한다.
                let rank = |row: &(i64, Vec<Value>)| -> (bool, i64, i64) {
                    let (valid, ts) = match order_idx {
                        Some(idx) if table == "stream_leases" => {
                            let value = &row.1[idx];
                            let parsed = match value {
                                Value::Integer(v) => Some(*v),
                                Value::Real(v) if v.is_finite() => Some(v.trunc() as i64),
                                Value::Text(v) => v.trim().parse::<i64>().ok(),
                                _ => None,
                            };
                            match parsed {
                                Some(ts) => (true, ts),
                                None => (false, i64::MIN),
                            }
                        }
                        Some(idx) => Self::iso_rank(&row.1[idx]),
                        None => (false, i64::MIN),
                    };
                    (valid, ts, row.0)
                };
                let keeper = group
                    .iter()
                    .max_by(|a, b| rank(a).cmp(&rank(b)))
                    .expect("중복 그룹은 비어 있지 않다")
                    .clone();
                // 테이블별 집계값을 유지 행에 먼저 반영한다.
                if let Some(idx) = extra_idx {
                    match table {
                        "corrections" => {
                            // 양수 count만 합산하고 하한 1·상한 캡(EX2 결함25).
                            let total: i64 = group
                                .iter()
                                .map(|(_, values)| Self::parse_count_value(&values[idx]))
                                .filter(|v| *v > 0)
                                .fold(0i64, |acc, v| acc.saturating_add(v))
                                .clamp(1, CORRECTION_COUNT_CAP);
                            // updated_at은 파싱 가능한 ISO 중 가장 최신값으로 정제한다.
                            let latest_text = order_idx.and_then(|oi| {
                                group
                                    .iter()
                                    .filter_map(|(_, values)| match &values[oi] {
                                        Value::Text(text) if parse_iso_unix(text).is_some() => {
                                            Some(text.clone())
                                        }
                                        _ => None,
                                    })
                                    .max_by(|a, b| {
                                        parse_iso_unix(a).cmp(&parse_iso_unix(b)).then(a.cmp(b))
                                    })
                            });
                            match latest_text {
                                Some(text) => {
                                    conn.execute(
                                        "UPDATE corrections SET count=?1, updated_at=?2 WHERE rowid=?3",
                                        params![total, text, keeper.0],
                                    )?;
                                }
                                None => {
                                    conn.execute(
                                        "UPDATE corrections SET count=?1 WHERE rowid=?2",
                                        params![total, keeper.0],
                                    )?;
                                }
                            }
                        }
                        "provider_state" => {
                            let generation = group
                                .iter()
                                .map(|(_, values)| {
                                    Self::parse_count_value(&values[idx])
                                        .clamp(0, CONFIG_GENERATION_CAP)
                                })
                                .max()
                                .unwrap_or(0);
                            // 필드별 최신 비NULL 값 병합(EX2 결함15):
                            // 유지 행 필드가 비어 있으면 그다음 최신
                            // 행의 값을 살린다.
                            let mut sorted: Vec<&(i64, Vec<Value>)> = group.iter().collect();
                            sorted.sort_by(|a, b| rank(b).cmp(&rank(a)));
                            let mut assignments: Vec<String> =
                                vec!["config_generation=?1".to_string()];
                            let mut binds: Vec<Value> = vec![Value::Integer(generation)];
                            for (field, field_idx) in &field_idxs {
                                let chosen = sorted
                                    .iter()
                                    .map(|row| &row.1[*field_idx])
                                    .find(|value| !matches!(value, Value::Null));
                                if let Some(chosen) = chosen {
                                    if *chosen != keeper.1[*field_idx] {
                                        binds.push(chosen.clone());
                                        assignments.push(format!("{field}=?{}", binds.len()));
                                    }
                                }
                            }
                            binds.push(Value::Integer(keeper.0));
                            conn.execute(
                                &format!(
                                    "UPDATE provider_state SET {} WHERE rowid=?{}",
                                    assignments.join(", "),
                                    binds.len()
                                ),
                                rusqlite::params_from_iter(binds.iter()),
                            )?;
                        }
                        _ => {}
                    }
                }
                for (rowid, _) in &group {
                    if *rowid != keeper.0 {
                        removed += conn.execute(
                            &format!("DELETE FROM {table} WHERE rowid=?1"),
                            params![rowid],
                        )?;
                    }
                }
            }
            Ok(removed)
        });
        match result {
            Ok(0) => {}
            Ok(removed) => crate::diag_log(&format!(
                "[pickzero] {table} 중복 행 {removed}건을 최신 행으로 병합했습니다(자가복구)."
            )),
            Err(e) => {
                crate::diag_log(&format!(
                    "[pickzero] {table} 중복 행 병합 실패(자가복구, 조회는 계속 동작): {e}"
                ));
                Self::push_repair_failure(
                    repair_failures,
                    format!("{table} 중복 행 병합 실패: {e}"),
                );
            }
        }
    }

    /// id 컬럼 정규화(EX2 결함4·5·16·26): NULL·비양수·타입 손상
    /// (TEXT/REAL) id와 중복 id를 재배정·타입 변환한다. 대상 행만
    /// SQL로 선별하고, 새 id는 checked_add로 할당하며 최대값이
    /// i64 상한이면 빈 id를 찾아 쓴다. 테이블별 세이브포인트로
    /// 원자화하고 실패하면 고지한다.
    fn normalize_table_ids(conn: &Connection, table: &str, repair_failures: &mut Vec<String>) {
        let columns = match Self::table_columns(conn, table) {
            Ok(columns) => columns,
            Err(_) => return,
        };
        if !Self::has_column(&columns, "id") {
            return;
        }
        if !Self::table_has_rowid(conn, table) {
            let needs: i64 = conn
                .query_row(
                    &format!(
                        "SELECT COUNT(*) FROM {table}
                         WHERE id IS NULL OR typeof(id)<>'integer' OR id<=0
                            OR id IN (SELECT id FROM {table}
                                      WHERE typeof(id)='integer' AND id>0
                                      GROUP BY id HAVING COUNT(*)>1)"
                    ),
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            if needs > 0 {
                Self::push_repair_failure(
                    repair_failures,
                    format!(
                        "{table} id 정규화가 필요하지만 WITHOUT ROWID 테이블이라 자동 복구할 수 없습니다."
                    ),
                );
            }
            return;
        }
        let result = Self::with_savepoint(conn, "ex2_ids", |conn| {
            let candidates: Vec<(i64, Value)> = {
                let mut stmt = conn.prepare(&format!(
                    "SELECT rowid, id FROM {table}
                     WHERE id IS NULL OR typeof(id)<>'integer' OR id<=0
                        OR id IN (SELECT id FROM {table}
                                  WHERE typeof(id)='integer' AND id>0
                                  GROUP BY id HAVING COUNT(*)>1)
                     ORDER BY rowid"
                ))?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Value>(1)?))
                })?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            if candidates.is_empty() {
                return Ok(0usize);
            }
            let max_valid: i64 = conn
                .query_row(
                    &format!(
                        "SELECT COALESCE(MAX(id), 0) FROM {table}
                         WHERE typeof(id)='integer' AND id>0"
                    ),
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            let id_taken = |conn: &Connection, id: i64, self_rowid: i64| -> bool {
                conn.query_row(
                    &format!(
                        "SELECT COUNT(*) FROM {table}
                         WHERE typeof(id)='integer' AND id=?1 AND rowid<>?2"
                    ),
                    params![id, self_rowid],
                    |row| row.get::<_, i64>(0),
                )
                .map(|count| count > 0)
                .unwrap_or(true)
            };
            let mut claimed: std::collections::HashSet<i64> = std::collections::HashSet::new();
            let mut next_candidate: Option<i64> = max_valid.checked_add(1);
            let mut gap_cursor: i64 = 1;
            let mut fixed = 0usize;
            for (rowid, id_value) in candidates {
                let parsed = Self::parse_count_value(&id_value);
                let is_integer = matches!(id_value, Value::Integer(_));
                if parsed > 0 && !claimed.contains(&parsed) {
                    if is_integer {
                        // 중복 그룹 첫 행은 원래 id를 유지한다. 단,
                        // 앞서 변환한 TEXT/REAL id와 겹치면 재배정한다.
                        claimed.insert(parsed);
                        continue;
                    }
                    if !id_taken(conn, parsed, rowid) {
                        // TEXT/REAL id를 정수 타입으로 정규화한다(결함26).
                        conn.execute(
                            &format!("UPDATE {table} SET id=?1 WHERE rowid=?2"),
                            params![parsed, rowid],
                        )?;
                        claimed.insert(parsed);
                        fixed += 1;
                        continue;
                    }
                }
                // 재배정: 최대값 다음부터, 오버플로면 빈 id 탐색(결함16).
                let new_id = loop {
                    let candidate = match next_candidate {
                        Some(candidate) => candidate,
                        None => {
                            let candidate = gap_cursor;
                            gap_cursor = gap_cursor.checked_add(1).unwrap_or(i64::MAX);
                            candidate
                        }
                    };
                    if next_candidate.is_some() {
                        next_candidate = candidate.checked_add(1);
                    }
                    if candidate > 0
                        && !claimed.contains(&candidate)
                        && !id_taken(conn, candidate, rowid)
                    {
                        break candidate;
                    }
                    if candidate == i64::MAX && next_candidate.is_none() && gap_cursor == i64::MAX {
                        // 빈 id가 사실상 없는 극단 상황: 실패로 고지한다.
                        return Err(rusqlite::Error::InvalidQuery);
                    }
                };
                conn.execute(
                    &format!("UPDATE {table} SET id=?1 WHERE rowid=?2"),
                    params![new_id, rowid],
                )?;
                claimed.insert(new_id);
                fixed += 1;
            }
            Ok(fixed)
        });
        match result {
            Ok(0) => {}
            Ok(fixed) => crate::diag_log(&format!(
                "[pickzero] {table} 중복·무효 id {fixed}건을 재배정했습니다(자가복구)."
            )),
            Err(e) => {
                crate::diag_log(&format!(
                    "[pickzero] {table} id 재배정 실패(자가복구, 조회는 계속 동작): {e}"
                ));
                Self::push_repair_failure(repair_failures, format!("{table} id 재배정 실패: {e}"));
            }
        }
    }

    /// corrections.count 시작 정규화(EX2 결함3): NULL·음수·Inf·
    /// 타입 손상 count는 UPSERT count+1로도 영원히 복구되지
    /// 않으므로 1~상한 정수으로 맞춘다. 해석 가능한 TEXT/REAL
    /// 값은 살린다.
    fn normalize_correction_counts(conn: &Connection, repair_failures: &mut Vec<String>) {
        let columns = match Self::table_columns(conn, "corrections") {
            Ok(columns) => columns,
            Err(_) => return,
        };
        if !Self::has_column(&columns, "count") {
            return;
        }
        let result = conn.execute(
            "UPDATE corrections SET count = CASE
                 WHEN typeof(count) = 'real'
                      AND (count > 1e15 OR count < -1e15) THEN 1
                 WHEN typeof(count) IN ('integer', 'real', 'text')
                      AND CAST(count AS INTEGER) >= ?1 THEN ?1
                 WHEN typeof(count) IN ('integer', 'real', 'text')
                      AND CAST(count AS INTEGER) >= 1
                     THEN CAST(count AS INTEGER)
                 ELSE 1 END
             WHERE count IS NULL OR typeof(count) <> 'integer'
                OR count < 1 OR count > ?1",
            params![CORRECTION_COUNT_CAP],
        );
        match result {
            Ok(0) => {}
            Ok(fixed) => crate::diag_log(&format!(
                "[pickzero] corrections 손상 count {fixed}건을 정규화했습니다(자가복구)."
            )),
            Err(e) => Self::push_repair_failure(
                repair_failures,
                format!("corrections count 정규화 실패: {e}"),
            ),
        }
    }

    /// 뷰를 백업 이름으로 옮긴다(EX2 결함8·11). SQLite는 뷰
    /// RENAME을 허용하지 않으므로, 정의를 읽어 백업 이름으로
    /// 다시 만들고 원본 뷰를 지운다.
    pub(crate) fn rename_view_aside(
        conn: &Connection,
        table: &str,
        backup_name: &str,
    ) -> Result<(), rusqlite::Error> {
        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master
                 WHERE type='view' AND lower(name)=lower(?1)",
                params![table],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        // 뷰 정의는 SELECT/WITH로 시작하므로 그 지점부터가 본문이다
        // (AS 뒤 개행·컬럼 별칭 AS와 혼동하지 않는다).
        let select_part = sql.as_deref().and_then(|sql| {
            let lower = sql.to_ascii_lowercase();
            let bytes = lower.as_bytes();
            let word_at = |index: usize, word: &str| -> bool {
                lower[index..].starts_with(word)
                    && (index == 0
                        || !(bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_'))
                    && bytes
                        .get(index + word.len())
                        .map(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
                        .unwrap_or(true)
            };
            (0..lower.len())
                .find(|&index| word_at(index, "select") || word_at(index, "with"))
                .map(|index| sql[index..].trim().trim_end_matches(';').to_string())
        });
        match select_part {
            Some(select_part) if !select_part.is_empty() => {
                conn.execute_batch(&format!(
                    "CREATE VIEW {backup_name} AS {select_part};
                     DROP VIEW {table};"
                ))?;
            }
            _ => {
                conn.execute_batch(&format!("DROP VIEW {table};"))?;
            }
        }
        Ok(())
    }

    /// 핵심 테이블 이름의 객체 종류 복구(EX2 결함8·11): 뷰가
    /// 차지하면 백업 이름으로 옮기고 테이블을 만들며 공통 컬럼
    /// 행을 복사하고, 인덱스·트리거가 차지하면 지우고 만든다.
    /// 테이블이 없으면 create_if_missing일 때만 만든다
    /// (preference_manual은 분리 이전 신호라 없을 때 만들지
    /// 않는다). 테이블로 존재하게 됐으면 true를 돌려준다.
    fn ensure_table_object(
        conn: &Connection,
        repair_failures: &mut Vec<String>,
        table: &str,
        create_sql: &str,
        create_if_missing: bool,
        columns: &[(&str, &str)],
    ) -> ApiResult<bool> {
        let create = |conn: &Connection| -> ApiResult<()> {
            conn.execute_batch(create_sql).map_err(|e| {
                internal(format!(
                    "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                ))
            })?;
            crate::diag_log(&format!(
                "[pickzero] {table} 테이블이 없어 v5 형태로 다시 만들었습니다(자가복구)."
            ));
            Ok(())
        };
        match Self::object_kind(conn, table).as_deref() {
            Some("table") => Ok(true),
            None => {
                if create_if_missing {
                    create(conn)?;
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            Some("view") => {
                // 뷰를 백업 이름으로 옮겨 보존하고 테이블로 복구한다.
                let view_columns = Self::table_columns(conn, table).unwrap_or_default();
                let mut backup_name = format!("{table}_view_backup_ex2");
                let mut suffix = 2;
                while Self::object_kind(conn, &backup_name).is_some() {
                    backup_name = format!("{table}_view_backup_ex2_{suffix}");
                    suffix += 1;
                }
                Self::rename_view_aside(conn, table, &backup_name).map_err(|e| {
                    internal(format!(
                        "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                    ))
                })?;
                Self::push_repair_failure(
                    repair_failures,
                    format!(
                        "{table} 이름의 뷰를 {backup_name}(으)로 옮기고 테이블로 복구했습니다."
                    ),
                );
                create(conn)?;
                // 공통 컬럼 행을 복사한다(제약 위반 행은 건너뛴다).
                let common: Vec<&str> = columns
                    .iter()
                    .map(|(column, _)| *column)
                    .filter(|column| Self::has_column(&view_columns, column))
                    .collect();
                if !common.is_empty() {
                    let copy = Self::with_savepoint(conn, "ex2_view_copy", |conn| {
                        conn.execute(
                            &format!(
                                "INSERT OR IGNORE INTO {table}({}) SELECT {} FROM {backup_name}",
                                common.join(", "),
                                common.join(", ")
                            ),
                            [],
                        )
                    });
                    match copy {
                        Ok(copied) => crate::diag_log(&format!(
                            "[pickzero] {table} 뷰에서 {copied}행을 테이블로 복사했습니다(자가복구)."
                        )),
                        Err(e) => Self::push_repair_failure(
                            repair_failures,
                            format!("{table} 뷰 행 복사 실패(뷰는 {backup_name}에 보존): {e}"),
                        ),
                    }
                }
                Ok(true)
            }
            Some(other @ ("index" | "trigger")) => {
                let drop_sql = if other == "index" {
                    format!("DROP INDEX {table};")
                } else {
                    format!("DROP TRIGGER {table};")
                };
                conn.execute_batch(&drop_sql).map_err(|e| {
                    internal(format!(
                        "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                    ))
                })?;
                Self::push_repair_failure(
                    repair_failures,
                    format!("{table} 이름을 점유한 {other} 객체를 지우고 테이블로 복구했습니다."),
                );
                if create_if_missing {
                    create(conn)?;
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            Some(other) => {
                Self::push_repair_failure(
                    repair_failures,
                    format!("{table} 이름이 {other} 객체에 점유돼 복구할 수 없습니다."),
                );
                Ok(false)
            }
        }
    }

    /// 핵심 테이블 1종의 부분 스키마 자가복구(ED2 결함4, EX2
    /// 결함4·5·7·8): 객체 종류를 판정해 뷰·인덱스·트리거 점유를
    /// 복구하고, 테이블이 없으면 v5 형태로 만들며
    /// (create_if_missing이 거짓이면 만들지 않음), 있으면 누락
    /// 컬럼만 기본값과 함께 추가한다. 기존 행·값은 지우지 않는다.
    /// id 테이블은 기존 id 컬럼의 NULL·타입 손상·중복까지 상시
    /// 정규화하고 채움 트리거와 유일 인덱스를 보장한다
    /// (ADD COLUMN으로는 INTEGER PRIMARY KEY를 만들 수 없어, 이
    /// 보완이 없으면 새 행 id가 NULL이라 id 기준 갱신이 닿지
    /// 않는다).
    #[allow(clippy::too_many_arguments)]
    fn ensure_core_table(
        conn: &Connection,
        repair_failures: &mut Vec<String>,
        table: &str,
        create_sql: &str,
        create_if_missing: bool,
        columns: &[(&str, &str)],
        unique_indexes: &[(&str, &str)],
        indexes: &[(&str, &str)],
        fill_id: bool,
    ) -> ApiResult<Vec<String>> {
        let exists = Self::ensure_table_object(
            conn,
            repair_failures,
            table,
            create_sql,
            create_if_missing,
            columns,
        )?;
        if !exists {
            return Ok(Vec::new());
        }
        let added = Self::ensure_columns(conn, table, columns)?;
        // 필수 컬럼이 생성 컬럼이면 쓰기가 닿지 않으므로 고지한다
        // (시작 실패로 만들지 않는다, EX2 결함8).
        {
            let infos = Self::table_column_infos(conn, table).unwrap_or_default();
            let generated: Vec<&str> = columns
                .iter()
                .map(|(column, _)| *column)
                .filter(|column| {
                    infos
                        .iter()
                        .any(|info| info.name.eq_ignore_ascii_case(column) && info.hidden != 0)
                })
                .collect();
            if !generated.is_empty() {
                Self::push_repair_failure(
                    repair_failures,
                    format!(
                        "{table} 필수 컬럼({})이 생성 컬럼이라 저장·갱신이 실패할 수 있습니다.",
                        generated.join(", ")
                    ),
                );
            }
        }
        for (name, cols) in unique_indexes {
            // 유일 인덱스 생성 전에 중복 행을 병합한다(EM2 결함1).
            let key_cols: Vec<&str> = cols.split(',').map(str::trim).collect();
            Self::merge_duplicate_rows(conn, table, &key_cols, repair_failures);
            Self::ensure_index_checked(conn, name, table, cols, true, repair_failures);
        }
        for (name, cols) in indexes {
            Self::ensure_index_checked(conn, name, table, cols, false, repair_failures);
        }
        if table == "corrections" {
            Self::normalize_correction_counts(conn, repair_failures);
        }
        if fill_id {
            Self::normalize_table_ids(conn, table, repair_failures);
            if Self::table_has_rowid(conn, table) {
                Self::ensure_id_fill_trigger(conn, table, repair_failures);
            } else {
                let id_is_pk = Self::table_column_infos(conn, table)
                    .map(|infos| {
                        infos
                            .iter()
                            .any(|info| info.name.eq_ignore_ascii_case("id") && info.pk > 0)
                    })
                    .unwrap_or(false);
                if !id_is_pk {
                    Self::push_repair_failure(
                        repair_failures,
                        format!(
                            "{table}은(는) WITHOUT ROWID 테이블이라 새 행 id 자동 채움을 보장할 수 없습니다."
                        ),
                    );
                }
            }
            Self::ensure_index_checked(
                conn,
                &format!("idx_{table}_id_ex2"),
                table,
                "id",
                true,
                repair_failures,
            );
        }
        Ok(added)
    }

    /// v5 핵심 테이블 전수 부분 스키마 자가복구(ED2 결함4).
    /// onboarding·provider_state는 타입 정규화가 함께 있어 각자
    /// ensure_*에서 처리하고, 나머지는 여기서 테이블·컬럼 누락을
    /// 보완한다. preference_manual은 없는 상태 자체가 "수동 성분
    /// 분리 이전 전" 신호라 여기서 만들지 않고(만들면 이전이
    /// 건너뛰어져 수동 성분이 사라진다), 존재할 때 누락 컬럼만
    /// 보완한다. correction_once_keys는 지연 생성 테이블이라
    /// 미리 만들어도 의미가 바뀌지 않는다.
    fn ensure_core_schema(conn: &Connection, repair_failures: &mut Vec<String>) -> ApiResult<()> {
        Self::ensure_core_table(
            conn,
            repair_failures,
            "settings",
            "CREATE TABLE IF NOT EXISTS settings (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL,
                     updated_at TEXT NOT NULL
                 );",
            true,
            &[
                ("key", "TEXT"),
                ("value", "TEXT NOT NULL DEFAULT ''"),
                ("updated_at", "TEXT NOT NULL DEFAULT ''"),
            ],
            &[("idx_settings_key_ed2", "key")],
            &[],
            false,
        )?;
        let usage_added = Self::ensure_core_table(
            conn,
            repair_failures,
            "usage",
            "CREATE TABLE IF NOT EXISTS usage (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     provider TEXT NOT NULL,
                     model TEXT NOT NULL,
                     day TEXT NOT NULL,
                     status TEXT NOT NULL,
                     http_status INTEGER,
                     latency_ms INTEGER,
                     purpose TEXT NOT NULL,
                     created_at TEXT NOT NULL,
                     ts_unix INTEGER,
                     tokens_est INTEGER
                 );",
            true,
            &[
                ("id", "INTEGER"),
                ("provider", "TEXT NOT NULL DEFAULT ''"),
                ("model", "TEXT NOT NULL DEFAULT ''"),
                ("day", "TEXT NOT NULL DEFAULT ''"),
                ("status", "TEXT NOT NULL DEFAULT ''"),
                ("http_status", "INTEGER"),
                ("latency_ms", "INTEGER"),
                ("purpose", "TEXT NOT NULL DEFAULT ''"),
                ("created_at", "TEXT NOT NULL DEFAULT ''"),
                ("ts_unix", "INTEGER"),
                ("tokens_est", "INTEGER"),
            ],
            &[],
            &[
                ("idx_usage_provider_day", "provider, day"),
                ("idx_usage_ts_unix", "ts_unix"),
                ("idx_usage_provider_ts", "provider, ts_unix"),
            ],
            true,
        )?;
        if usage_added.iter().any(|c| c == "day" || c == "ts_unix") {
            // day=''·ts_unix NULL로 채운 기존 행이 같은 시작의
            // 보존 정리(day 기준)에 바로 지워지지 않게 현재
            // 시각으로 채운다(routing_log와 같은 이유).
            conn.execute(
                "UPDATE usage SET ts_unix=?1
                 WHERE ts_unix IS NULL AND day=''",
                params![now_unix()],
            )
            .map_err(|e| {
                internal(format!(
                    "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                ))
            })?;
        }
        Self::ensure_core_table(
            conn,
            repair_failures,
            "history",
            "CREATE TABLE IF NOT EXISTS history (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     ts TEXT NOT NULL,
                     specialty TEXT NOT NULL,
                     provider TEXT NOT NULL,
                     model TEXT NOT NULL,
                     status TEXT NOT NULL,
                     preview TEXT NOT NULL,
                     body TEXT
                 );",
            true,
            &[
                ("id", "INTEGER"),
                ("ts", "TEXT NOT NULL DEFAULT ''"),
                ("specialty", "TEXT NOT NULL DEFAULT ''"),
                ("provider", "TEXT NOT NULL DEFAULT ''"),
                ("model", "TEXT NOT NULL DEFAULT ''"),
                ("status", "TEXT NOT NULL DEFAULT ''"),
                ("preview", "TEXT NOT NULL DEFAULT ''"),
                ("body", "TEXT"),
            ],
            &[],
            &[("idx_history_ts", "ts DESC")],
            true,
        )?;
        Self::ensure_core_table(
            conn,
            repair_failures,
            "stream_leases",
            "CREATE TABLE IF NOT EXISTS stream_leases (
                     lease_id TEXT PRIMARY KEY,
                     expires_at_unix INTEGER NOT NULL
                 );",
            true,
            &[
                ("lease_id", "TEXT"),
                ("expires_at_unix", "INTEGER NOT NULL DEFAULT 0"),
            ],
            &[("idx_stream_leases_lease_id_ed2", "lease_id")],
            &[],
            false,
        )?;
        Self::ensure_core_table(
            conn,
            repair_failures,
            "corrections",
            "CREATE TABLE IF NOT EXISTS corrections (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     from_code TEXT NOT NULL,
                     to_code TEXT NOT NULL,
                     count INTEGER NOT NULL DEFAULT 1,
                     updated_at TEXT NOT NULL,
                     UNIQUE(from_code, to_code)
                 );",
            true,
            &[
                ("id", "INTEGER"),
                // 쌍 유일 인덱스를 만들 수 있게 기본값은 NULL이다
                // (''이면 기존 행끼리 중복돼 인덱스 생성이 막힌다).
                ("from_code", "TEXT"),
                ("to_code", "TEXT"),
                ("count", "INTEGER NOT NULL DEFAULT 1"),
                ("updated_at", "TEXT NOT NULL DEFAULT ''"),
            ],
            &[("idx_corrections_pair_ed2", "from_code, to_code")],
            &[],
            true,
        )?;
        for table in ["preferences", "preference_manual"] {
            // preference_manual은 위 주석대로 없을 때 만들지 않되,
            // 뷰가 차지한 경우의 복구용 스키마는 함께 넘긴다(EX2 결함11).
            let create_sql = if table == "preferences" {
                "CREATE TABLE IF NOT EXISTS preferences (
                     code TEXT PRIMARY KEY,
                     weight REAL NOT NULL DEFAULT 0,
                     updated_at TEXT NOT NULL
                 );"
            } else {
                "CREATE TABLE IF NOT EXISTS preference_manual (
                     code TEXT PRIMARY KEY,
                     weight REAL NOT NULL DEFAULT 0,
                     updated_at TEXT NOT NULL
                 );"
            };
            let create_if_missing = table == "preferences";
            let unique_name = if table == "preferences" {
                "idx_preferences_code_ed2"
            } else {
                "idx_preference_manual_code_ed2"
            };
            Self::ensure_core_table(
                conn,
                repair_failures,
                table,
                create_sql,
                create_if_missing,
                &[
                    ("code", "TEXT"),
                    ("weight", "REAL NOT NULL DEFAULT 0"),
                    ("updated_at", "TEXT NOT NULL DEFAULT ''"),
                ],
                &[(unique_name, "code")],
                &[],
                false,
            )?;
        }
        let routing_added = Self::ensure_core_table(
            conn,
            repair_failures,
            "routing_log",
            "CREATE TABLE IF NOT EXISTS routing_log (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     ts TEXT NOT NULL,
                     ts_unix INTEGER NOT NULL,
                     specialty TEXT NOT NULL,
                     confidence REAL,
                     candidates_json TEXT NOT NULL,
                     chosen_provider TEXT,
                     latency_ms INTEGER,
                     success INTEGER NOT NULL,
                     http_status INTEGER,
                     request_id TEXT,
                     provider TEXT,
                     model TEXT,
                     score REAL,
                     status TEXT
                 );",
            true,
            &[
                ("id", "INTEGER"),
                ("ts", "TEXT NOT NULL DEFAULT ''"),
                ("ts_unix", "INTEGER NOT NULL DEFAULT 0"),
                ("specialty", "TEXT NOT NULL DEFAULT ''"),
                ("confidence", "REAL"),
                ("candidates_json", "TEXT NOT NULL DEFAULT '[]'"),
                ("chosen_provider", "TEXT"),
                ("latency_ms", "INTEGER"),
                ("success", "INTEGER NOT NULL DEFAULT 0"),
                ("http_status", "INTEGER"),
                ("request_id", "TEXT"),
                ("provider", "TEXT"),
                ("model", "TEXT"),
                ("score", "REAL"),
                ("status", "TEXT"),
            ],
            &[],
            &[
                ("idx_routing_log_ts", "ts_unix"),
                ("idx_routing_log_specialty_ts", "specialty, ts_unix"),
                ("idx_routing_log_provider_ts", "chosen_provider, ts_unix"),
                ("idx_routing_log_request", "request_id"),
                ("idx_routing_log_status_ts", "status, ts_unix"),
                ("idx_routing_log_attempt_provider_ts", "provider, ts_unix"),
            ],
            true,
        )?;
        if routing_added.iter().any(|c| c == "ts_unix") {
            // 기본값 0으로 채운 기존 행이 같은 시작의 보존 정리
            // (400일)에 바로 지워지지 않게 현재 시각으로 채운다.
            conn.execute(
                "UPDATE routing_log SET ts_unix=?1 WHERE ts_unix=0",
                params![now_unix()],
            )
            .map_err(|e| {
                internal(format!(
                    "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                ))
            })?;
        }
        Self::ensure_core_table(
            conn,
            repair_failures,
            "correction_once_keys",
            "CREATE TABLE IF NOT EXISTS correction_once_keys (
                     key TEXT PRIMARY KEY,
                     from_code TEXT NOT NULL,
                     to_code TEXT NOT NULL,
                     created_at TEXT NOT NULL
                 );",
            true,
            &[
                ("key", "TEXT"),
                ("from_code", "TEXT NOT NULL DEFAULT ''"),
                ("to_code", "TEXT NOT NULL DEFAULT ''"),
                ("created_at", "TEXT NOT NULL DEFAULT ''"),
            ],
            &[("idx_correction_once_keys_key_ed2", "key")],
            &[],
            false,
        )?;
        Ok(())
    }

    /// provider_state 부분 스키마 자가복구(DF2·EB2). 테이블 자체가
    /// 없으면 v5 형태로 만들고, 있으면 base_url·model·last4·
    /// connected_flag·disabled_reason·cooldown_until·
    /// config_generation·updated_at 중 누락분만 추가한다. 이어서
    /// 타입 손상값을 정규화한다: TEXT 컬럼의 비텍스트(BLOB 등)는
    /// NULL로, connected_flag는 0/1 정수로(해석 가능한 값만 1),
    /// config_generation은 음수 아닌 정수로, updated_at의
    /// 비텍스트·빈 값은 현재 시각으로 바꾼다. 해석할 수 없는
    /// 연결 표시를 연결로 되살리지 않는다(connected_flag 손상은
    /// 0). 스키마 버전은 올리지 않는다.
    fn ensure_provider_state_columns(
        conn: &Connection,
        repair_failures: &mut Vec<String>,
    ) -> ApiResult<()> {
        let columns: &[(&str, &str)] = &[
            ("provider", "TEXT"),
            ("base_url", "TEXT"),
            ("model", "TEXT"),
            ("last4", "TEXT"),
            ("connected_flag", "INTEGER NOT NULL DEFAULT 0"),
            ("disabled_reason", "TEXT"),
            ("cooldown_until", "TEXT"),
            ("config_generation", "INTEGER NOT NULL DEFAULT 0"),
            ("updated_at", "TEXT NOT NULL DEFAULT ''"),
        ];
        let exists = Self::ensure_table_object(
            conn,
            repair_failures,
            "provider_state",
            "CREATE TABLE IF NOT EXISTS provider_state (
                 provider TEXT PRIMARY KEY,
                 base_url TEXT,
                 model TEXT,
                 last4 TEXT,
                 connected_flag INTEGER NOT NULL DEFAULT 0,
                 disabled_reason TEXT,
                 cooldown_until TEXT,
                 config_generation INTEGER NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL
             );",
            true,
            columns,
        )?;
        if !exists {
            return Ok(());
        }
        Self::ensure_columns(conn, "provider_state", columns)?;
        // provider PK가 없던 부분 스키마는 ON CONFLICT(provider)
        // upsert가 닿지 않으므로 유일 인덱스로 보완한다(ED2).
        Self::merge_duplicate_rows(conn, "provider_state", &["provider"], repair_failures);
        Self::ensure_index_checked(
            conn,
            "idx_provider_state_provider_ed2",
            "provider_state",
            "provider",
            true,
            repair_failures,
        );
        conn.execute_batch(
            "UPDATE provider_state SET base_url=NULL
                 WHERE base_url IS NOT NULL AND typeof(base_url)<>'text';
             UPDATE provider_state SET model=NULL
                 WHERE model IS NOT NULL AND typeof(model)<>'text';
             UPDATE provider_state SET last4=NULL
                 WHERE last4 IS NOT NULL AND typeof(last4)<>'text';
             UPDATE provider_state SET disabled_reason=NULL
                 WHERE disabled_reason IS NOT NULL
                   AND typeof(disabled_reason)<>'text';
             UPDATE provider_state SET cooldown_until=NULL
                 WHERE cooldown_until IS NOT NULL
                   AND typeof(cooldown_until)<>'text';
             UPDATE provider_state SET connected_flag=CASE
                 WHEN typeof(connected_flag)='integer'
                     THEN (connected_flag<>0)
                 WHEN typeof(connected_flag)='real'
                     THEN (connected_flag<>0.0)
                 WHEN typeof(connected_flag)='text'
                     AND lower(trim(connected_flag)) IN ('1','true') THEN 1
                 ELSE 0 END
                 WHERE connected_flag IS NULL
                    OR typeof(connected_flag)<>'integer'
                    OR connected_flag NOT IN (0,1);",
        )
        .map_err(|e| {
            internal(format!(
                "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
            ))
        })?;
        // config_generation 정규화(EX2 결함10): 상한 캡을 적용하고
        // 해석 가능한 TEXT/REAL 세대는 살리며, NULL·해석 불가는
        // 0으로 돌려 이후 저장 증가가 동결되지 않게 한다.
        conn.execute(
            "UPDATE provider_state SET config_generation=CASE
                 WHEN typeof(config_generation)='real'
                      AND (config_generation > 1e15
                           OR config_generation < -1e15) THEN 0
                 WHEN typeof(config_generation) IN ('integer', 'real', 'text')
                      AND CAST(config_generation AS INTEGER) >= ?1 THEN ?1
                 WHEN typeof(config_generation) IN ('integer', 'real', 'text')
                      AND CAST(config_generation AS INTEGER) >= 0
                     THEN CAST(config_generation AS INTEGER)
                 ELSE 0 END
             WHERE config_generation IS NULL
                OR typeof(config_generation) <> 'integer'
                OR config_generation < 0
                OR config_generation > ?1",
            params![CONFIG_GENERATION_CAP],
        )
        .map_err(|e| {
            internal(format!(
                "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
            ))
        })?;
        conn.execute(
            "UPDATE provider_state SET updated_at=?1
             WHERE updated_at IS NULL OR typeof(updated_at)<>'text'
                OR trim(updated_at)=''",
            params![now_iso()],
        )
        .map_err(|e| {
            internal(format!(
                "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
            ))
        })?;
        Ok(())
    }

    /// 구 DB last4 소급 마스킹(EA2, EW2 결함9). SQL 공백 4종
    /// 검사만으로는 서식 문자·기타 유니코드 공백이 든 4자 값이
    /// DB에 남았다. 읽기 시점과 같은 Rust sanitize_last4 기준으로
    /// 전 행을 대조해 교정한다(정상 4자만 유지, 빈 값은 NULL,
    /// 그 밖은 ****). 실패해도 시작을 막지 않는다(읽기 시점
    /// sanitize_last4가 표시를 다시 가린다).
    fn mask_legacy_last4(conn: &Connection) {
        let rows: Vec<(String, Option<String>)> = {
            let mut stmt = match conn
                .prepare("SELECT provider, last4 FROM provider_state WHERE last4 IS NOT NULL")
            {
                Ok(stmt) => stmt,
                Err(e) => {
                    crate::diag_log(&format!(
                        "[pickzero] 구 DB last4 소급 마스킹 실패(읽기 시점 가림은 유지): {e}"
                    ));
                    return;
                }
            };
            let mapped = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            });
            match mapped {
                Ok(mapped) => mapped.filter_map(|row| row.ok()).collect(),
                Err(e) => {
                    crate::diag_log(&format!(
                        "[pickzero] 구 DB last4 소급 마스킹 실패(읽기 시점 가림은 유지): {e}"
                    ));
                    return;
                }
            }
        };
        for (provider, stored) in rows {
            let sanitized = sanitize_last4(stored.as_deref());
            if sanitized != stored {
                if let Err(e) = conn.execute(
                    "UPDATE provider_state SET last4=?1 WHERE provider=?2",
                    params![sanitized, provider],
                ) {
                    crate::diag_log(&format!(
                        "[pickzero] 구 DB last4 소급 마스킹 실패(읽기 시점 가림은 유지): {e}"
                    ));
                }
            }
        }
    }

    /// onboarding 부분 스키마 자가복구(CT2·EB2·ED2). 테이블 자체가
    /// 없으면 v4 형태(provider 포함)로 만들고, 있으면 id·done·
    /// step·provider·updated_at 중 누락분만 추가한다. 이어서 타입
    /// 손상값을 정규화한다. 기준은 읽기 정규화
    /// (memory.rs onboarding_from_values)와 동일하다: done은 0/1
    /// 정수(정수·유한 실수·TEXT '1'/'true'만 1), step은 0~100
    /// 정수(정수·정수값 실수·숫자 TEXT는 살리고 범위 밖·해석
    /// 불가는 0), provider는 식별자 형식(소문자·숫자·-·_ 64자
    /// 이하)을 벗어나면 NULL, updated_at의 비텍스트·빈 값은
    /// 현재 시각으로 바꾼다. 스키마 버전은 올리지 않는다.
    fn ensure_onboarding_columns(
        conn: &Connection,
        repair_failures: &mut Vec<String>,
    ) -> ApiResult<()> {
        let columns: &[(&str, &str)] = &[
            ("id", "INTEGER"),
            ("done", "INTEGER NOT NULL DEFAULT 0"),
            ("step", "INTEGER NOT NULL DEFAULT 0"),
            ("provider", "TEXT"),
            ("updated_at", "TEXT NOT NULL DEFAULT ''"),
        ];
        let exists = Self::ensure_table_object(
            conn,
            repair_failures,
            "onboarding",
            "CREATE TABLE IF NOT EXISTS onboarding (
                 id INTEGER PRIMARY KEY CHECK(id = 1),
                 done INTEGER NOT NULL DEFAULT 0,
                 step INTEGER NOT NULL DEFAULT 0,
                 provider TEXT,
                 updated_at TEXT NOT NULL
             );",
            true,
            columns,
        )?;
        if !exists {
            return Ok(());
        }
        Self::ensure_columns(conn, "onboarding", columns)?;
        // id 상시 정규화(EX2 결함9): NULL·1이 아닌 id·타입 손상
        // id 행이 있어도 읽기(WHERE id=1)와 ON CONFLICT(id) 저장이
        // 닿도록, 가장 최신 행 하나를 id=1로 확정하고 나머지는
        // 병합 삭제한다. id 컬럼을 새로 붙인 경우만이 아니라
        // 시작할 때마다 수행한다. 실패하면 고지하고 결정적
        // 읽기(memory.rs keeper 규칙)가 다리를 놓는다.
        {
            let has_rowid = Self::table_has_rowid(conn, "onboarding");
            let key_expr = if has_rowid { "rowid" } else { "id" };
            let rows: Vec<(Value, Value, Value)> = {
                let sql = format!("SELECT {key_expr}, id, updated_at FROM onboarding");
                match conn.prepare(&sql) {
                    Ok(mut stmt) => {
                        let mapped = stmt.query_map([], |row| {
                            Ok((
                                row.get::<_, Value>(0)?,
                                row.get::<_, Value>(1)?,
                                row.get::<_, Value>(2)?,
                            ))
                        });
                        match mapped {
                            Ok(mapped) => mapped.filter_map(|row| row.ok()).collect(),
                            Err(_) => Vec::new(),
                        }
                    }
                    Err(_) => Vec::new(),
                }
            };
            let needs_normalize = rows.len() > 1
                || rows
                    .iter()
                    .any(|(_, id, _)| !matches!(id, Value::Integer(1)));
            // WITHOUT ROWID에서 id 키가 중복·NULL이면 행을 특정할
            // 수 없어 삭제가 keeper까지 지울 수 있다. 그 경우
            // 정규화를 건너뛰고 고지하며, 읽기는 keeper 규칙,
            // 저장은 id=1 행 추가로 이어간다(EX2 결함9).
            let key_ambiguous = !has_rowid
                && rows
                    .iter()
                    .enumerate()
                    .any(|(index, row)| rows.iter().skip(index + 1).any(|other| other.0 == row.0));
            if needs_normalize && key_ambiguous {
                // 행 특정은 못 하지만 전 행 id=1로 맞추면 읽기
                // keeper 규칙과 저장 폴백(WHERE id=1 전 행 갱신)이
                // 이어진다. 값 병합은 하지 않는다.
                match Self::with_savepoint(conn, "ex2_onboarding_id_all", |conn| {
                    conn.execute("UPDATE onboarding SET id=1", [])
                }) {
                    Ok(_) => Self::push_repair_failure(
                        repair_failures,
                        "onboarding 중복 행을 WITHOUT ROWID 테이블에서 하나로 병합하지 못해 id만 1로 맞췄습니다."
                            .to_string(),
                    ),
                    Err(e) => Self::push_repair_failure(
                        repair_failures,
                        format!("onboarding id 정규화 실패: {e}"),
                    ),
                }
            }
            if needs_normalize && !rows.is_empty() && !key_ambiguous {
                let rank = |row: &(Value, Value, Value)| {
                    let (valid, ts) = Self::iso_rank(&row.2);
                    let key = match &row.0 {
                        Value::Integer(v) => *v,
                        _ => i64::MIN,
                    };
                    (valid, ts, key)
                };
                let keeper = rows
                    .iter()
                    .max_by(|a, b| rank(a).cmp(&rank(b)))
                    .expect("행이 있다")
                    .clone();
                let where_key = if has_rowid { "rowid" } else { "id" };
                let result = Self::with_savepoint(conn, "ex2_onboarding_id", |conn| {
                    for row in &rows {
                        if row.0 != keeper.0 {
                            conn.execute(
                                &format!("DELETE FROM onboarding WHERE {where_key} IS ?1"),
                                params![row.0],
                            )?;
                        }
                    }
                    conn.execute(
                        &format!("UPDATE onboarding SET id=1 WHERE {where_key} IS ?1"),
                        params![keeper.0],
                    )?;
                    Ok(())
                });
                match result {
                    Ok(()) => {
                        crate::diag_log("[pickzero] onboarding id를 1로 정규화했습니다(자가복구).")
                    }
                    Err(e) => Self::push_repair_failure(
                        repair_failures,
                        format!("onboarding id 정규화 실패: {e}"),
                    ),
                }
            }
        }
        Self::ensure_index_checked(
            conn,
            "idx_onboarding_id_ed2",
            "onboarding",
            "id",
            true,
            repair_failures,
        );
        // 타입 손상 정규화(ED2 결함3): 읽기 정규화와 같은 함수를
        // 그대로 써서 TEXT step "2" 같은 해석 가능한 값을 시작
        // 자가복구가 먼저 0으로 덮지 않게 한다. 값이 실제로
        // 바뀌는 행만 갱신한다(정상 시작에서 복구 변경으로
        // 오인돼 백업이 생기지 않게, EX2 결함1).
        let has_rowid = Self::table_has_rowid(conn, "onboarding");
        let key_expr = if has_rowid { "rowid" } else { "id" };
        let rows: Vec<(Value, Value, Value, Value)> = {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT {key_expr}, done, step, provider FROM onboarding"
                ))
                .map_err(|e| {
                    internal(format!(
                        "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                    ))
                })?;
            let mapped = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, Value>(0)?,
                        row.get::<_, Value>(1)?,
                        row.get::<_, Value>(2)?,
                        row.get::<_, Value>(3)?,
                    ))
                })
                .map_err(|e| {
                    internal(format!(
                        "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                    ))
                })?;
            mapped.collect::<Result<Vec<_>, _>>().map_err(|e| {
                internal(format!(
                    "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                ))
            })?
        };
        for (key, done, step, provider) in rows {
            let normalized =
                crate::memory::onboarding_from_values(done.clone(), step.clone(), provider.clone());
            let unchanged = matches!(&done, Value::Integer(v) if *v == normalized.done as i64)
                && matches!(&step, Value::Integer(v) if *v == normalized.step)
                && match (&provider, &normalized.provider) {
                    (Value::Null, None) => true,
                    (Value::Text(text), Some(expected)) => text == expected,
                    _ => false,
                };
            if unchanged {
                continue;
            }
            conn.execute(
                &format!(
                    "UPDATE onboarding SET done=?1, step=?2, provider=?3
                     WHERE {key_expr} IS ?4"
                ),
                params![
                    normalized.done as i64,
                    normalized.step,
                    normalized.provider,
                    key
                ],
            )
            .map_err(|e| {
                internal(format!(
                    "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
                ))
            })?;
        }
        conn.execute(
            "UPDATE onboarding SET updated_at=?1
             WHERE updated_at IS NULL OR typeof(updated_at)<>'text'
                OR trim(updated_at)=''",
            params![now_iso()],
        )
        .map_err(|e| {
            internal(format!(
                "DB 스키마 자가복구 실패: {e}. {DB_RESTORE_GUIDANCE}"
            ))
        })?;
        Ok(())
    }

    /// 컬럼 정보(name·hidden·pk). table_xinfo를 써서 생성 컬럼
    /// (hidden 2=virtual·3=stored)도 있는 컬럼으로 본다(EX2 결함8:
    /// table_info는 생성 컬럼을 숨겨 중복 ADD COLUMN으로 시작이
    /// 실패했다).
    fn table_column_infos(conn: &Connection, table: &str) -> ApiResult<Vec<ColumnInfo>> {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_xinfo({table})"))
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        let columns = stmt
            .query_map([], |row| {
                Ok(ColumnInfo {
                    name: row.get::<_, String>(1)?,
                    pk: row.get::<_, i64>(5)?,
                    hidden: row.get::<_, i64>(6)?,
                })
            })
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}")))?;
        Ok(columns)
    }

    fn table_columns(conn: &Connection, table: &str) -> ApiResult<Vec<String>> {
        Ok(Self::table_column_infos(conn, table)?
            .into_iter()
            .map(|info| info.name)
            .collect())
    }

    /// 기존 DB의 usage에 ts_unix/tokens_est가 없으면 추가한다.
    /// 옛 행은 두 값이 NULL로 남고, 한도 집계(usage_sums)에서는 제외된다.
    /// (rpd 사전검사는 ts_unix 없는 옛 행만 day 기준으로 따로 세어 함께 본다, CZ2 결함1.)
    fn ensure_usage_columns(conn: &Connection) -> ApiResult<()> {
        // usage 이름이 뷰 등 다른 객체면 시작 자가복구가 복구한다(EX2 결함8).
        if Self::object_kind(conn, "usage").as_deref() != Some("table") {
            return Ok(());
        }
        let columns = Self::table_columns(conn, "usage")?;
        for column in ["ts_unix", "tokens_est"] {
            if !Self::has_column(&columns, column) {
                conn.execute_batch(&format!("ALTER TABLE usage ADD COLUMN {column} INTEGER;"))
                    .map_err(|e| {
                        internal(format!("DB 마이그레이션 실패: {e}. {DB_RESTORE_GUIDANCE}"))
                    })?;
            }
        }
        // 인덱스 이름 충돌은 시작 자가복구의 정의 대조가 고지·재생성한다.
        let mut failures: Vec<String> = Vec::new();
        Self::ensure_index_checked(
            conn,
            "idx_usage_provider_ts",
            "usage",
            "provider, ts_unix",
            false,
            &mut failures,
        );
        Ok(())
    }

    /// 현재 DB 스키마 버전(user_version). 진단·검증용.
    #[cfg(test)]
    pub fn schema_version(&self) -> ApiResult<i64> {
        let conn = self.lock()?;
        conn.query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| internal(e.to_string()))
    }

    fn lock(&self) -> ApiResult<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| internal("DB 잠금이 깨졌습니다. 앱을 다시 시작해 주세요."))
    }

    /// memory.rs(로컬 메모리) 전용 연결 접근. 스키마는 위 init이 만들고,
    /// corrections/preferences/onboarding 질의는 memory.rs가 맡는다.
    pub(crate) fn lock_conn(&self) -> ApiResult<MutexGuard<'_, Connection>> {
        self.lock()
    }

    /// 방금 삽입한 행의 실제 id(EX2 결함4·5): 부분 스키마에서는
    /// 채움 트리거가 rowid와 다른 빈 id를 줄 수 있어
    /// last_insert_rowid를 그대로 반환하면 id 기준 갱신이
    /// 어긋난다. id를 읽을 수 없으면 rowid로 폴백한다.
    pub(super) fn inserted_id(conn: &Connection, table: &str) -> i64 {
        let rowid = conn.last_insert_rowid();
        if !Self::table_has_rowid(conn, table) {
            return rowid;
        }
        conn.query_row(
            &format!("SELECT id FROM {table} WHERE rowid=?1"),
            params![rowid],
            |row| row.get::<_, Value>(0),
        )
        .optional()
        .ok()
        .flatten()
        .map(|value| Self::parse_count_value(&value))
        .filter(|id| *id > 0)
        .unwrap_or(rowid)
    }

    /// ON CONFLICT 대상 인덱스가 없어 upsert가 닿지 않는 오류인지
    /// 판정한다(EX2 결함6). 병합 실패로 유일 인덱스를 못 만든
    /// 부분 스키마에서는 이 오류만 수동 UPDATE/INSERT 폴백으로
    /// 우회하고, 다른 오류는 그대로 전파한다.
    pub(crate) fn is_conflict_target_error(error: &rusqlite::Error) -> bool {
        error
            .to_string()
            .contains("ON CONFLICT clause does not match")
    }

    /// 중복 행 중 유지 행(keeper)의 rowid를 결정적으로 고른다
    /// (EX2 결함6·15): 파싱 가능한 ISO updated_at 최신, 동점이면
    /// rowid 큰 행. rowid가 없거나 조회가 실패하면 None.
    pub(crate) fn keeper_rowid_conn(
        conn: &Connection,
        table: &str,
        key_column: &str,
        key_value: &Value,
    ) -> Option<i64> {
        if !Self::table_has_rowid(conn, table) {
            return None;
        }
        let mut stmt = conn
            .prepare(&format!(
                "SELECT rowid, updated_at FROM {table} WHERE {key_column} IS ?1"
            ))
            .ok()?;
        let rows = stmt
            .query_map(params![key_value], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Value>(1)?))
            })
            .ok()?;
        let mut best: Option<(bool, i64, i64)> = None;
        for row in rows.flatten() {
            let (valid, ts) = Self::iso_rank(&row.1);
            let rank = (valid, ts, row.0);
            if best.map(|current| rank > current).unwrap_or(true) {
                best = Some(rank);
            }
        }
        best.map(|(_, _, rowid)| rowid)
    }

    /// settings 1건 upsert(EX2 결함6): 유일 인덱스가 없으면
    /// keeper 행 UPDATE 또는 plain INSERT로 폴백해 저장이
    /// 영구히 막히지 않게 한다.
    pub(crate) fn upsert_setting_conn(
        conn: &Connection,
        key: &str,
        value: &str,
        now: &str,
    ) -> ApiResult<()> {
        match conn.execute(
            "INSERT INTO settings(key, value, updated_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value=?2, updated_at=?3",
            params![key, value, now],
        ) {
            Ok(_) => Ok(()),
            Err(e) if Self::is_conflict_target_error(&e) => {
                match Self::keeper_rowid_conn(
                    conn,
                    "settings",
                    "key",
                    &Value::Text(key.to_string()),
                ) {
                    Some(rowid) => {
                        conn.execute(
                            "UPDATE settings SET value=?1, updated_at=?2 WHERE rowid=?3",
                            params![value, now, rowid],
                        )
                        .map_err(|e| internal(e.to_string()))?;
                    }
                    None => {
                        // 행이 없거나 rowid가 없는 테이블: 키 기준
                        // UPDATE를 먼저 시도하고 없으면 INSERT한다.
                        let changed = conn
                            .execute(
                                "UPDATE settings SET value=?1, updated_at=?2 WHERE key=?3",
                                params![value, now, key],
                            )
                            .map_err(|e| internal(e.to_string()))?;
                        if changed == 0 {
                            conn.execute(
                                "INSERT INTO settings(key, value, updated_at) VALUES(?1, ?2, ?3)",
                                params![key, value, now],
                            )
                            .map_err(|e| internal(e.to_string()))?;
                        }
                    }
                }
                Ok(())
            }
            Err(e) => Err(internal(e.to_string())),
        }
    }

    /// provider_state 행 보장(EX2 결함6): 유일 인덱스가 없으면
    /// 존재 확인 뒤 plain INSERT로 폴백한다.
    fn ensure_provider_row_conn(conn: &Connection, provider: &str) -> ApiResult<()> {
        match conn.execute(
            "INSERT INTO provider_state(provider, updated_at) VALUES(?1, ?2)
             ON CONFLICT(provider) DO NOTHING",
            params![provider, now_iso()],
        ) {
            Ok(_) => Ok(()),
            Err(e) if Self::is_conflict_target_error(&e) => {
                let exists: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM provider_state WHERE provider=?1",
                        params![provider],
                        |row| row.get(0),
                    )
                    .map_err(|e| internal(e.to_string()))?;
                if exists == 0 {
                    conn.execute(
                        "INSERT INTO provider_state(provider, updated_at) VALUES(?1, ?2)",
                        params![provider, now_iso()],
                    )
                    .map_err(|e| internal(e.to_string()))?;
                }
                Ok(())
            }
            Err(e) => Err(internal(e.to_string())),
        }
    }

    /// config_generation 증가 SQL(EX2 결함10): TEXT·NULL·음수·
    /// 비유한 세대를 정규화하고 상한에서 캡해 오버플로 동결을 막는다.
    const GENERATION_INCREMENT_SQL: &'static str = "config_generation=CASE
        WHEN typeof(config_generation)='real'
             AND (config_generation > 1e15 OR config_generation < -1e15) THEN 1
        WHEN typeof(config_generation) IN ('integer', 'real', 'text')
             AND CAST(config_generation AS INTEGER) >= 1000000000 THEN 1000000000
        WHEN typeof(config_generation) IN ('integer', 'real', 'text')
             AND CAST(config_generation AS INTEGER) >= 0
            THEN CAST(config_generation AS INTEGER) + 1
        ELSE 1 END";

    // ---- settings ----

    pub fn settings(&self) -> ApiResult<Settings> {
        let conn = self.lock()?;
        // 중복 행이 남아 있어도(병합 실패 등) keeper 규칙으로
        // 결정적으로 읽는다(EX2 결함6): 아래에서 순위 오름차순
        // 으로 적용해 가장 최신 행이 마지막에 이긴다.
        let rowid_expr = if Self::table_has_rowid(&conn, "settings") {
            "rowid"
        } else {
            "0"
        };
        let mut stmt = conn
            .prepare(&format!(
                "SELECT key, value, updated_at, {rowid_expr} FROM settings"
            ))
            .map_err(|e| internal(e.to_string()))?;
        // 저장값 타입 손상 정규화(DU2 자가복구): SQLite는 컬럼 타입과
        // 다른 값(INTEGER 1·REAL·BLOB 등)도 보관하므로 String으로
        // 바로 읽으면 조회가 영구히 실패하고, settings_set도 현재값
        // 조회에서 막혀 손상 행을 덮어써 고칠 수 없었습니다. 값
        // 타입별로 읽어 해석 가능한 값만 살리고 나머지는 안전한
        // 기본값으로 돌립니다. 손상 행 자체는 다음 settings_set
        // upsert가 같은 키를 덮어써 복구합니다.
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, Value>(0)?,
                    row.get::<_, Value>(1)?,
                    row.get::<_, Value>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut rows: Vec<(Value, Value, Value, i64)> = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| internal(e.to_string()))?;
        rows.sort_by(|a, b| {
            let (a_valid, a_ts) = Self::iso_rank(&a.2);
            let (b_valid, b_ts) = Self::iso_rank(&b.2);
            (a_valid, a_ts, a.3).cmp(&(b_valid, b_ts, b.3))
        });
        // 명시적 켜짐으로 해석되는 값만 true입니다.
        let explicit_on = |value: &Value| -> bool {
            match value {
                Value::Text(v) => v == "1" || v.eq_ignore_ascii_case("true"),
                Value::Integer(v) => *v == 1,
                Value::Real(v) => *v == 1.0,
                _ => false,
            }
        };
        // 개인정보 우선은 명시적 꺼짐일 때만 false입니다(fail-open 금지).
        let explicit_off = |value: &Value| -> bool {
            match value {
                Value::Text(v) => v == "0" || v.eq_ignore_ascii_case("false"),
                Value::Integer(v) => *v == 0,
                Value::Real(v) => *v == 0.0,
                _ => false,
            }
        };
        let mut s = Settings::default();
        for (key, value, _, _) in rows {
            let Value::Text(key) = key else { continue };
            match key.as_str() {
                "theme" => {
                    if let Value::Text(theme) = &value {
                        if matches!(theme.as_str(), "system" | "light" | "dark") {
                            s.theme = theme.clone();
                        }
                    }
                }
                "save_body" => s.save_body = explicit_on(&value),
                "mock_mode" => s.mock_mode = explicit_on(&value),
                // 개인정보 우선은 손상값에서 fail-open 금지(AM2+BZ2 결함7):
                // 명시적 꺼짐일 때만 꺼지고 그 밖의 무효값은 기본 켜짐.
                "privacy_first" => s.privacy_first = !explicit_off(&value),
                "developer_mode" => s.developer_mode = explicit_on(&value),
                _ => {}
            }
        }
        Ok(s)
    }

    #[cfg(test)]
    pub fn set_setting(&self, key: &str, value: &str) -> ApiResult<()> {
        let conn = self.lock()?;
        Self::upsert_setting_conn(&conn, key, value, &now_iso())
    }

    /// 설정 묶음을 단일 트랜잭션으로 저장한다(BE2). 키별 autocommit이면
    /// 중간에 실패하거나 다른 프로세스가 읽을 때 부분 반영 조합
    /// (예: 개발자 모드 꺼짐+모의 켜짐)이 보일 수 있어, 전부 아니면
    /// 전무로 묶는다. 같은 키가 여러 번 오면 마지막 값이 이긴다.
    pub fn set_settings_batch(&self, entries: &[(&str, &str)]) -> ApiResult<()> {
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(e.to_string()))?;
        let now = now_iso();
        for (key, value) in entries {
            Self::upsert_setting_conn(&tx, key, value, &now)?;
        }
        tx.commit().map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    // ---- provider_state ----

    /// 타입 손상값 읽기 정규화(EB2): 시작 때 정규화가 이미 돌지만,
    /// 실행 중 손상·부분 스키마가 남아 있어도 조회 전체가 실패하지
    /// 않게 값 타입별로 읽는다. 해석할 수 없는 텍스트 컬럼은
    /// None, 플래그는 해석 가능한 값만 true로 본다.
    fn state_text(value: Value) -> Option<String> {
        match value {
            Value::Text(v) => Some(v),
            _ => None,
        }
    }
    fn state_flag(value: Value) -> bool {
        match value {
            Value::Integer(v) => v != 0,
            Value::Real(v) => v.is_finite() && v != 0.0,
            Value::Text(v) => matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true"),
            _ => false,
        }
    }
    fn state_generation(value: Value) -> i64 {
        // 상한 캡·TEXT 세대 해석(EX2 결함10). 해석 불가는 0이다.
        Self::parse_count_value(&value).clamp(0, CONFIG_GENERATION_CAP)
    }
    fn provider_state_from_row(
        row: &rusqlite::Row<'_>,
        offset: usize,
    ) -> rusqlite::Result<ProviderState> {
        Ok(ProviderState {
            base_url: Self::state_text(row.get(offset)?),
            model: Self::state_text(row.get(offset + 1)?),
            // 읽기 시점 형식 검증(EA2): 임의 길이 저장값은
            // 짧은 키 전문일 수 있어 전량 내보내지 않는다.
            last4: sanitize_last4(Self::state_text(row.get(offset + 2)?).as_deref()),
            connected_flag: Self::state_flag(row.get(offset + 3)?),
            disabled_reason: Self::state_text(row.get(offset + 4)?),
            cooldown_until: Self::state_text(row.get(offset + 5)?),
            config_generation: Self::state_generation(row.get(offset + 6)?),
        })
    }

    /// 시험 전용: 지금부터 skip회 뒤의 provider_state 읽기를
    /// 1회 실패시킨다(EW2 결함3 사후 검증 조회 실패 재현).
    #[cfg(test)]
    pub fn fail_provider_state_read_after_for_test(&self, skip: i64) {
        let calls = self
            .state_read_calls
            .load(std::sync::atomic::Ordering::SeqCst);
        self.state_read_fail_at
            .store(calls + skip + 1, std::sync::atomic::Ordering::SeqCst);
    }

    /// 시험 전용: provider_state 읽기 누적 횟수(SZ 쿼리 수 실측).
    #[cfg(test)]
    pub fn provider_state_read_calls_for_test(&self) -> i64 {
        self.state_read_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// 조회 시점 쿨다운 정규화(SU5): 시작 정규화만으로는 실행 중
    /// 시계가 뒤로 가거나 DB가 손상돼 쿨다운이 24시간 넘게 먼
    /// 미래가 되면 다음 재시작까지 영구 차단처럼 남는다. 읽을 때
    /// 상한(now+24시간)을 넘으면 그 값으로 잘라 CAS로 되쓰고
    /// (되쓰지 않으면 조회마다 상한이 밀려 영원히 안 풀린다)
    /// 잘린 값을 돌려준다. 되쓰기 실패는 조회 실패로 만들지 않고
    /// 잘린 값만 돌려준다(다음 조회에서 다시 시도).
    fn normalize_cooldown_on_read(
        conn: &Connection,
        provider: &str,
        state: &mut ProviderState,
    ) {
        let Some(until) = state.cooldown_until.clone() else {
            return;
        };
        let Some(until_unix) = parse_iso_unix(&until) else {
            return;
        };
        let cap = now_unix().saturating_add(COOLDOWN_FUTURE_CAP_SECS);
        if until_unix <= cap {
            return;
        }
        let capped = iso_at_unix(cap);
        let _ = conn.execute(
            "UPDATE provider_state SET cooldown_until=?1
             WHERE provider=?2 AND cooldown_until IS ?3",
            params![capped, provider, until],
        );
        state.cooldown_until = Some(capped);
    }

    pub fn provider_state(&self, provider: &str) -> ApiResult<ProviderState> {
        #[cfg(test)]
        {
            let call = self
                .state_read_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            if call
                == self
                    .state_read_fail_at
                    .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(internal("provider_state 조회 실패: 시험 고장 주입"));
            }
        }
        let conn = self.lock()?;
        // 중복 행이 남아 있어도 keeper 규칙으로 결정적으로
        // 읽는다(EX2 결함6).
        let rowid_expr = if Self::table_has_rowid(&conn, "provider_state") {
            "rowid"
        } else {
            "0"
        };
        let mut stmt = conn
            .prepare(&format!(
                "SELECT base_url, model, last4, connected_flag, disabled_reason,
                        cooldown_until, config_generation, updated_at, {rowid_expr}
                 FROM provider_state WHERE provider=?1"
            ))
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map(params![provider], |row| {
                Ok((
                    Self::provider_state_from_row(row, 0)?,
                    row.get::<_, Value>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut best: Option<((bool, i64, i64), ProviderState)> = None;
        for row in rows {
            let (state, updated_at, rowid) = row.map_err(|e| internal(e.to_string()))?;
            let (valid, ts) = Self::iso_rank(&updated_at);
            let rank = (valid, ts, rowid);
            if best
                .as_ref()
                .map(|(current, _)| rank > *current)
                .unwrap_or(true)
            {
                best = Some((rank, state));
            }
        }
        let mut state = best.map(|(_, state)| state).unwrap_or_default();
        Self::normalize_cooldown_on_read(&conn, provider, &mut state);
        Ok(state)
    }

    /// 전 업체 상태를 쿼리 1회로 읽는다(후보 생성용, BA2).
    /// 행이 없는 업체는 결과에 없으므로 호출 쪽이 기본값으로 본다.
    /// provider가 텍스트가 아닌 손상 행은 그 행만 건너뛴다(EB2).
    pub fn provider_states_all(
        &self,
    ) -> ApiResult<std::collections::HashMap<String, ProviderState>> {
        let conn = self.lock()?;
        let rowid_expr = if Self::table_has_rowid(&conn, "provider_state") {
            "rowid"
        } else {
            "0"
        };
        let mut stmt = conn
            .prepare(&format!(
                "SELECT provider, base_url, model, last4, connected_flag,
                        disabled_reason, cooldown_until, config_generation,
                        updated_at, {rowid_expr}
                 FROM provider_state"
            ))
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    Self::state_text(row.get(0)?),
                    Self::provider_state_from_row(row, 1)?,
                    row.get::<_, Value>(8)?,
                    row.get::<_, i64>(9)?,
                ))
            })
            .map_err(|e| internal(e.to_string()))?;
        // 중복 행은 keeper 순위가 높은 행이 이긴다(EX2 결함6).
        let mut ranked: std::collections::HashMap<String, ((bool, i64, i64), ProviderState)> =
            std::collections::HashMap::new();
        for row in rows {
            let (provider, state, updated_at, rowid) = row.map_err(|e| internal(e.to_string()))?;
            if let Some(provider) = provider {
                let (valid, ts) = Self::iso_rank(&updated_at);
                let rank = (valid, ts, rowid);
                let replace = ranked
                    .get(&provider)
                    .map(|(current, _)| rank > *current)
                    .unwrap_or(true);
                if replace {
                    ranked.insert(provider, (rank, state));
                }
            }
        }
        Ok(ranked
            .into_iter()
            .map(|(provider, (_, mut state))| {
                Self::normalize_cooldown_on_read(&conn, &provider, &mut state);
                (provider, state)
            })
            .collect())
    }

    fn upsert_state(
        &self,
        provider: &str,
        sql_set: &str,
        values: &[&dyn rusqlite::ToSql],
    ) -> ApiResult<()> {
        // 행 보장 INSERT와 값 UPDATE를 한 트랜잭션으로 묶는다(AS2).
        // 따로 실행하면 중간 종료·타 프로세스 개입 시 빈 행만 남거나
        // UPDATE 실패 뒤에도 행이 생긴 상태가 남는다. 프로세스 안
        // Mutex와 이중으로 BEGIN IMMEDIATE로 직렬화한다.
        let mut conn = self.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(e.to_string()))?;
        Self::ensure_provider_row_conn(&tx, provider)?;
        let sql = format!("UPDATE provider_state SET {sql_set}, updated_at=? WHERE provider=?");
        let mut binds: Vec<&dyn rusqlite::ToSql> = values.to_vec();
        let now = now_iso();
        binds.push(&now);
        binds.push(&provider);
        tx.execute(&sql, binds.as_slice())
            .map_err(|e| internal(e.to_string()))?;
        tx.commit().map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    /// 키 저장 메타(주소·모델·last4). 키를 새로 넣으면 비활성·쿨다운을 풀어 수동 복구 경로로 쓴다.
    pub fn save_key_meta(
        &self,
        provider: &str,
        base_url: &str,
        model: &str,
        last4: Option<&str>,
        connected_flag: bool,
    ) -> ApiResult<()> {
        // 저장 시점에도 표시값 형식을 강제한다(EA2).
        let last4 = sanitize_last4(last4);
        self.upsert_state(
            provider,
            &format!(
                "base_url=?, model=?, last4=?, connected_flag=?, disabled_reason=NULL, cooldown_until=NULL, {}",
                Self::GENERATION_INCREMENT_SQL
            ),
            &[
                &base_url,
                &model,
                &last4,
                &(connected_flag as i64),
            ],
        )
    }

    pub fn clear_key_meta(&self, provider: &str) -> ApiResult<()> {
        self.upsert_state(
            provider,
            &format!(
                "last4=NULL, connected_flag=0, disabled_reason=NULL, cooldown_until=NULL, {}",
                Self::GENERATION_INCREMENT_SQL
            ),
            &[],
        )
    }

    /// last4 표시값만 교정한다(EA2 구 DB 소급 마스킹·짧은 키
    /// 표시 일치). 주소·모델·건강 상태·설정 세대는 건드리지
    /// 않아, 표시 교정이 비활성·쿨다운을 풀거나 진행 중 후보의
    /// 세대 판정을 바꾸지 않는다.
    pub fn repair_last4(&self, provider: &str, last4: Option<&str>) -> ApiResult<()> {
        let last4 = sanitize_last4(last4);
        self.upsert_state(provider, "last4=?", &[&last4])
    }

    // ---- 키 변경 의도 기록(EA2) ----
    // 키 저장소와 DB 메타는 한 트랜잭션으로 묶을 수 없어, 변경
    // 전에 의도를 settings 표(스키마 v5 그대로, 새 키만 추가)에
    // 남기고 완료 뒤 지운다. 중간 종료로 의도가 남으면 다음
    // 목록·변경 때 실제 상태와 대조해 완료하거나 버린다.
    // 의도에는 키 원문을 넣지 않는다(끝자리·주소·모델만).

    fn key_intent_setting_key(provider: &str) -> String {
        format!("key_intent:{provider}")
    }

    pub fn key_intent_get(&self, provider: &str) -> ApiResult<Option<String>> {
        let conn = self.lock()?;
        let key = Self::key_intent_setting_key(provider);
        // 타입 손상 의도 행(EX2 결함17): Value로 읽어 keeper
        // 행이 텍스트가 아니면 손상 행을 정리하고 없음으로 본다.
        // 종전에는 String 읽기가 영구히 실패해 복구 경로가 막혔다.
        let rowid_expr = if Self::table_has_rowid(&conn, "settings") {
            "rowid"
        } else {
            "0"
        };
        let mut stmt = conn
            .prepare(&format!(
                "SELECT value, updated_at, {rowid_expr} FROM settings WHERE key=?1"
            ))
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map(params![key], |row| {
                Ok((
                    row.get::<_, Value>(0)?,
                    row.get::<_, Value>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| internal(e.to_string()))?;
        let mut best: Option<((bool, i64, i64), Value)> = None;
        for row in rows {
            let (value, updated_at, rowid) = row.map_err(|e| internal(e.to_string()))?;
            let (valid, ts) = Self::iso_rank(&updated_at);
            let rank = (valid, ts, rowid);
            if best
                .as_ref()
                .map(|(current, _)| rank > *current)
                .unwrap_or(true)
            {
                best = Some((rank, value));
            }
        }
        match best {
            Some((_, Value::Text(value))) => Ok(Some(value)),
            Some(_) => {
                // keeper가 손상 행이면 같은 키의 옛 텍스트 행까지
                // 함께 지운다. 남기면 다음 조회에서 옛 의도가
                // 되살아난다(EX2 결함17).
                conn.execute("DELETE FROM settings WHERE key=?1", params![key])
                    .map_err(|e| internal(e.to_string()))?;
                Ok(None)
            }
            None => Ok(None),
        }
    }

    /// 의도 기록이 남아 있는 업체 목록을 쿼리 1회로 읽는다
    /// (EU2 결함4: 목록 조회마다 업체 11곳을 각각 조회하지
    /// 않는다). 호출 쪽은 업체별 설정 락 안에서 다시 읽어
    /// 대조하므로 이 목록이 낡아도 복구가 어긋나지 않는다.
    pub fn key_intent_providers(&self) -> ApiResult<Vec<String>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT key FROM settings
                 WHERE typeof(key)='text'
                   AND key LIKE 'key\\_intent:%' ESCAPE '\\'",
            )
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, Value>(0))
            .map_err(|e| internal(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let key = row.map_err(|e| internal(e.to_string()))?;
            if let Value::Text(key) = key {
                if let Some(provider) = key.strip_prefix("key_intent:") {
                    if !out.iter().any(|existing: &String| existing == provider) {
                        out.push(provider.to_string());
                    }
                }
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn key_intent_set(&self, provider: &str, value: &str) -> ApiResult<()> {
        let conn = self.lock()?;
        Self::upsert_setting_conn(
            &conn,
            &Self::key_intent_setting_key(provider),
            value,
            &now_iso(),
        )
    }

    pub fn key_intent_clear(&self, provider: &str) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM settings WHERE key=?1",
            params![Self::key_intent_setting_key(provider)],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    #[cfg(test)]
    pub fn set_disabled(&self, provider: &str, reason: Option<&str>) -> ApiResult<()> {
        self.upsert_state(provider, "disabled_reason=?", &[&reason])
    }

    #[cfg(test)]
    pub fn set_cooldown(&self, provider: &str, until: Option<&str>) -> ApiResult<()> {
        self.upsert_state(provider, "cooldown_until=?", &[&until])
    }

    /// 쿨다운 조건부 해제(CAS, T2): 시도 시작 전에 본 값(expected)과
    /// 현재 값이 같을 때만 지운다. 호출 도중 다른 시도가 새로 건
    /// 쿨다운을 성공 기록이 무조건 지우지 못하게 한다. 행이 없으면
    /// 지울 것도 없으므로 성공으로 본다.
    #[cfg(test)]
    pub fn clear_cooldown_if_unchanged(
        &self,
        provider: &str,
        expected: Option<&str>,
    ) -> ApiResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE provider_state SET cooldown_until=NULL, updated_at=?1
             WHERE provider=?2 AND cooldown_until IS ?3",
            params![now_iso(), provider, expected],
        )
        .map_err(|e| internal(e.to_string()))?;
        Ok(())
    }

    /// 업체 설정 스냅샷 일치 조건(BE2 CAS). 시도 시작 시점의
    /// base_url·model·last4와 현재 행이 같을 때만 건강 상태 전이를
    /// 적용한다. 키 재등록 직후 옛 시도의 401·429가 새 키에 적용되는
    /// 경합을, 재대조와 전이 사이 창까지 포함해 원자적으로 막는다.
    /// 설정 세대(config_generation)도 함께 대조한다(DF2): 주소·모델·
    /// last4가 같아도 키만 교체하면 세대가 달라 옛 전이가 새 키에
    /// 적용되지 않는다. 세대 미지정(None, 시험 주입 후보)만 세대
    /// 검사를 건너뛴다.
    /// 행의 주소·모델이 NULL이면 업체 기본값과 대조한다(후보 생성과
    /// 같은 규칙). 설정 메타가 전혀 없는 행(전부 NULL)은 아직 등록된
    /// 설정이 없는 상태라 전이를 허용한다(옛 동작 유지, 새 키가
    /// 등록되면 메타가 채워져 이 예외에 걸리지 않는다).
    const SNAPSHOT_MATCH: &'static str = "((base_url IS NULL AND model IS NULL AND last4 IS NULL)
             OR (COALESCE(base_url, ?{d1}) = ?{b} AND COALESCE(model, ?{d2}) = ?{m}
                 AND last4 IS ?{l}))";

    fn snapshot_condition(
        d1: usize,
        b: usize,
        d2: usize,
        m: usize,
        l: usize,
        generation: usize,
    ) -> String {
        format!(
            "{} AND (?{generation} IS NULL OR config_generation = ?{generation})",
            Self::SNAPSHOT_MATCH
                .replace("{d1}", &d1.to_string())
                .replace("{b}", &b.to_string())
                .replace("{d2}", &d2.to_string())
                .replace("{m}", &m.to_string())
                .replace("{l}", &l.to_string())
        )
    }

    /// 비활성 전이 CAS: 스냅샷이 현재 설정과 같을 때만 적용한다.
    /// 적용됐으면 true, 설정이 바뀌어 건너뛰었으면 false.
    #[allow(clippy::too_many_arguments)]
    pub fn set_disabled_if_snapshot(
        &self,
        provider: &str,
        reason: &str,
        base_url: &str,
        model: &str,
        last4: Option<&str>,
        expected_generation: Option<i64>,
        default_base_url: &str,
        default_model: &str,
    ) -> ApiResult<bool> {
        let mut conn = self.lock()?;
        // 행 보장 INSERT와 CAS UPDATE를 한 트랜잭션으로 묶는다(AS2).
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(e.to_string()))?;
        // 행이 없으면 빈 행을 먼저 둔다(메타 전부 NULL이라 CAS 통과).
        // 키 삭제 뒤에는 행이 남아 주소·모델이 유지되므로 옛 스냅샷은
        // last4 불일치로 막힌다.
        Self::ensure_provider_row_conn(&tx, provider)?;
        let sql = format!(
            "UPDATE provider_state SET disabled_reason=?1, updated_at=?2
             WHERE provider=?3 AND {}",
            Self::snapshot_condition(4, 5, 6, 7, 8, 9)
        );
        let changed = tx
            .execute(
                &sql,
                params![
                    reason,
                    now_iso(),
                    provider,
                    default_base_url,
                    base_url,
                    default_model,
                    model,
                    last4,
                    expected_generation
                ],
            )
            .map_err(|e| internal(e.to_string()))?;
        tx.commit().map_err(|e| internal(e.to_string()))?;
        Ok(changed > 0)
    }

    /// 쿨다운 전이 CAS+MAX(BE2): 스냅샷 일치 시에만 적용하고, 이미
    /// 더 긴 쿨다운이 있으면 짧은 값으로 덮지 않는다(늦게 도착한 옛
    /// 429가 긴 쿨다운을 단축하는 경합 차단). 비교는 문자열 사전순이
    /// 아니라 파싱한 시각으로 한다(오프셋 표기가 섞이면 사전순이
    /// 시간순과 어긋난다, BC2). 기존 값이 파싱 불가면 보수적으로
    /// 기존 값을 유지한다.
    #[allow(clippy::too_many_arguments)]
    pub fn set_cooldown_if_snapshot_max(
        &self,
        provider: &str,
        until: &str,
        base_url: &str,
        model: &str,
        last4: Option<&str>,
        expected_generation: Option<i64>,
        default_base_url: &str,
        default_model: &str,
    ) -> ApiResult<bool> {
        let mut conn = self.lock()?;
        // 행 보장 INSERT와 CAS UPDATE를 한 트랜잭션으로 묶는다(AS2).
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| internal(e.to_string()))?;
        Self::ensure_provider_row_conn(&tx, provider)?;
        // 기존 쿨다운을 같은 트랜잭션에서 읽어 파싱 비교로 늦은 쪽을
        // 고른다. 스냅샷 조건은 UPDATE에서 그대로 강제한다.
        let existing: Option<String> = tx
            .query_row(
                "SELECT cooldown_until FROM provider_state WHERE provider=?1",
                params![provider],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| internal(e.to_string()))?
            .flatten();
        let winner: &str = match existing.as_deref() {
            Some(current) => match (
                chrono::DateTime::parse_from_rfc3339(current.trim()),
                chrono::DateTime::parse_from_rfc3339(until.trim()),
            ) {
                (Ok(current_dt), Ok(until_dt)) => {
                    if current_dt.timestamp_millis() >= until_dt.timestamp_millis() {
                        current
                    } else {
                        until
                    }
                }
                // 기존 값이 깨져 있으면 단축 방향으로 덮지 않는다.
                (Err(_), _) => current,
                (Ok(_), Err(_)) => until,
            },
            None => until,
        };
        let sql = format!(
            "UPDATE provider_state
             SET cooldown_until=?1, updated_at=?2
             WHERE provider=?3 AND {}",
            Self::snapshot_condition(4, 5, 6, 7, 8, 9)
        );
        let changed = tx
            .execute(
                &sql,
                params![
                    winner,
                    now_iso(),
                    provider,
                    default_base_url,
                    base_url,
                    default_model,
                    model,
                    last4,
                    expected_generation
                ],
            )
            .map_err(|e| internal(e.to_string()))?;
        tx.commit().map_err(|e| internal(e.to_string()))?;
        Ok(changed > 0)
    }

    /// 쿨다운 조건부 해제 CAS+스냅샷(BE2): 시작 전 값과 같고 설정
    /// 스냅샷도 현재와 같을 때만 지운다.
    #[allow(clippy::too_many_arguments)]
    pub fn clear_cooldown_if_unchanged_snapshot(
        &self,
        provider: &str,
        expected: Option<&str>,
        base_url: &str,
        model: &str,
        last4: Option<&str>,
        expected_generation: Option<i64>,
        default_base_url: &str,
        default_model: &str,
    ) -> ApiResult<bool> {
        let conn = self.lock()?;
        let sql = format!(
            "UPDATE provider_state SET cooldown_until=NULL, updated_at=?1
             WHERE provider=?2 AND cooldown_until IS ?3 AND {}",
            Self::snapshot_condition(4, 5, 6, 7, 8, 9)
        );
        let changed = conn
            .execute(
                &sql,
                params![
                    now_iso(),
                    provider,
                    expected,
                    default_base_url,
                    base_url,
                    default_model,
                    model,
                    last4,
                    expected_generation
                ],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(changed > 0)
    }

    /// 비활성·쿨다운 조건부 해제 CAS+스냅샷(BE2, 업체 테스트 복구용).
    #[allow(clippy::too_many_arguments)]
    pub fn clear_health_if_unchanged_snapshot(
        &self,
        provider: &str,
        expected_disabled: Option<&str>,
        expected_cooldown: Option<&str>,
        base_url: &str,
        model: &str,
        last4: Option<&str>,
        expected_generation: Option<i64>,
        default_base_url: &str,
        default_model: &str,
    ) -> ApiResult<bool> {
        let conn = self.lock()?;
        let sql = format!(
            "UPDATE provider_state
             SET disabled_reason=NULL, cooldown_until=NULL, updated_at=?1
             WHERE provider=?2 AND disabled_reason IS ?3 AND cooldown_until IS ?4 AND {}",
            Self::snapshot_condition(5, 6, 7, 8, 9, 10)
        );
        let changed = conn
            .execute(
                &sql,
                params![
                    now_iso(),
                    provider,
                    expected_disabled,
                    expected_cooldown,
                    default_base_url,
                    base_url,
                    default_model,
                    model,
                    last4,
                    expected_generation
                ],
            )
            .map_err(|e| internal(e.to_string()))?;
        Ok(changed > 0)
    }
}

mod history;
mod routing;
mod usage;

#[cfg(test)]
mod tests;
