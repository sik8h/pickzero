//! CONTRACT.md IPC 반환 구조체. 필드명은 계약 그대로 snake_case다.
//! 키 원문을 담는 필드는 어디에도 없다.

use serde::{Deserialize, Serialize, Serializer};

/// 비유한값(NaN·±Inf)은 serde_json이 `null`로 내보내 프론트 number 타입과
/// 어긋나므로, 직렬화 시점에 0.0으로 대체해 항상 숫자로 나간다.
fn serialize_finite<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_f64(if value.is_finite() { *value } else { 0.0 })
}

/// `Option<f64>`판: Some(비유한값)은 0.0, None은 그대로 null이다.
fn serialize_finite_opt<S: Serializer>(
    value: &Option<f64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(v) => serializer.serialize_some(&if v.is_finite() { *v } else { 0.0 }),
        None => serializer.serialize_none(),
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct AppInfo {
    pub version: String,
    pub os: String,
    pub mock: bool,
    /// 환경변수(FREEAIHUB_MOCK)로 지금 실제로 켜진 모의인지(AM2+BZ2).
    /// DB 설정 모의(mock_mode)와 구분해 화면이 환경 모의일 때 모의
    /// 토글을 비활성화하고 사유를 표시할 수 있게 한다.
    pub mock_env: bool,
    /// 매니페스트 검증 실패로 안전 폴백·격리 중이면 경고 문구(정상 시 null).
    /// 격리 업체는 conditional 여부와 무관하게 차단한다.
    pub manifest_warning: Option<String>,
    /// 분류 모델(임베딩 엔진) 로드 실패로 규칙층만 동작 중이면 true.
    /// 로드 성공 여부 플래그만 노출한다(모델 내부 정보 없음).
    /// 워밍업이 끝나기 전에는 false일 수 있어 화면이 잠시 뒤 재확인한다.
    pub classifier_degraded: bool,
    /// 시작 자가복구(중복 병합·유일 인덱스 생성)가 끝내 실패한
    /// 항목이 있으면 배너 문구(정상 시 null, EM2 결함1). 로그에만
    /// 남기지 않고 화면에 표면화한다.
    pub db_repair_warning: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ProviderView {
    pub id: String,
    pub name: String,
    pub note: String,
    pub key_url: String,
    pub base_url: String,
    pub model: String,
    /// 매니페스트 기본 주소·모델. 화면이 저장값과 기본값을 구분해
    /// 표시하기 위한 값이다(AL2/BY2/BU2 결함6). custom 기본값은 빈 문자열.
    pub default_base_url: String,
    pub default_model: String,
    /// base_url/model이 DB에 저장된 값인지(true) 기본값인지(false).
    pub base_url_saved: bool,
    pub model_saved: bool,
    pub connected: bool,
    pub last4: Option<String>,
    /// 키 저장소(keyring)와 DB 연결 표시의 일치 상태(FI 감사·EA2).
    /// saved=표시·키 모두 있고 끝자리 일치, missing=표시만 있고
    /// 키 없음(빈 키 포함), orphan=키만 있고 표시 없음(연결
    /// 해제로 삭제 가능), mismatch=표시와 저장 키 끝자리가 다름,
    /// none=둘 다 없음(키 없는 ollama 연결 포함), unknown=키
    /// 저장소 읽기 실패로 확인 불가(로컬·키 표시 유무 무관, EL2).
    /// 모의 모드에서는 실제 저장소를 읽지 않고 DB 표시만으로 정하며
    /// 끝자리는 가려서 보낸다. 실제 모드 끝자리는 저장 키에서
    /// 직접 뽑은 값만 보내고, 확인할 수 없으면 ****로 가린다.
    pub key_state: String,
    /// 정본 freeTier=conditional인 업체만 true다. 격리는 여기에
    /// 섞지 않고 manifest_warning·excluded_kind로 따로 표시한다.
    pub conditional: bool,
    /// 로컬 판정 정본(ProviderDef::is_local, id=ollama만). 격리
    /// 중에도 ollama는 true이며, 격리는 manifest_warning·
    /// excluded_kind(manifest_fallback)로 따로 표시한다.
    pub local: bool,
    pub disabled_reason: Option<String>,
    pub cooldown_until: Option<String>,
    pub today_count: i64,
    /// 표시·합산용 유효 일간 한도(자체 상한 포함, 차단 상태는 0).
    pub rpd_limit: Option<i64>,
    /// 경계 적용 일간 사용량(사전검사와 같은 기준: 태평양 자정 업체는
    /// 서머타임을 반영한 태평양 자정 경계). 막대·합산·메뉴가 이 값 하나로 본다.
    pub rpd_used: i64,
    /// rpd_limit이 공식 한도가 아니라 앱 자체 상한이면 true.
    /// rpd_limit_origin == "self_cap"과 같은 판정이다(CU2).
    pub rpd_limit_is_self_cap: bool,
    /// 하루 한도 근거(official|self_cap|conservative|unknown|
    /// not_applicable). 한도 화면 quota_get과 같은 판정 원본
    /// (limit_origins)이라 카드·한도 화면 표기가 어긋나지 않는다(CU2).
    pub rpd_limit_origin: String,
    /// 매니페스트 격리·폴백 경고(정상 시 null). 한도 화면과 같은 값이라
    /// 폴백 중 카드에서도 폴백 사실과 근거를 알 수 있다(CU2).
    /// 30일 재확인(stale) 경고는 차단이 아니므로 여기 섞지 않고
    /// manifest_notice로 따로 보낸다(RQ 결함1).
    pub manifest_warning: Option<String>,
    /// verifiedAt 30일 초과 재확인 고지(차단 아님, 정상 시 null).
    /// manifest_warning(격리·폴백)과 같은 필드면 카드·마법사가
    /// 폴백 차단으로 오표시하므로 분리한다(RQ 결함1).
    pub manifest_notice: Option<String>,
    /// 매니페스트 warnings 코드(예: auto-charge-risk). 업체 화면에 표시한다.
    pub warnings: Vec<String>,
    /// 지금 호출 불가 종류 코드(호출 가능·조건부 확인 대기는 각각
    /// null·needs_confirm). 홈·비교 화면 전송 가능 판정의 단일 기준이다.
    pub excluded_kind: Option<String>,
    /// 제외 사유 문구(호출 가능이면 null). 화면에 그대로 표시한다.
    pub excluded_reason: Option<String>,
}

/// ollama_detect 반환. 프론트 OllamaDetect 인터페이스와 같은 형태다.
#[derive(Serialize, Clone, Debug)]
pub struct OllamaDetectResult {
    pub running: bool,
    pub models: Vec<String>,
    /// 로컬 목록이 200개 상한에서 실제로 잘렸는지(EL2). 정확히
    /// 200개면 false라 절단과 구분된다.
    pub models_truncated: bool,
    /// 클라우드 모델로 제외한 개수(이름 패턴·원격 표시 기준).
    /// models가 비어도 제외 개수가 있으면 화면이 원인을 안내한다.
    pub cloud_excluded: usize,
    pub version: Option<String>,
    pub message: Option<String>,
    /// 모의 모드 결과면 true(실제 로컬 호출 없음).
    pub mock: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct SetKeyResult {
    pub connected: bool,
    pub last4: Option<String>,
    /// 저장 뒤 재조회로 키 저장소·DB 표시가 의도한 값과 같은지
    /// 확정했는지(EA2). 읽기 실패 지속(force)처럼 재조회로 확정할
    /// 수 없으면 false이며, 화면은 저장 완료를 단정하지 않는다.
    pub verified: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct DeleteKeyResult {
    pub connected: bool,
    /// 실제 키가 삭제됐음이 사후 재조회로 확정됐는지(CU2·EA2).
    /// 원래 키가 없었거나, 삭제 뒤 키가 남아 있거나, 재조회로
    /// 확정할 수 없으면 false다. 세부 구분은 key_delete_state다.
    pub key_deleted: bool,
    /// 삭제 결과 구분(EA2): deleted=있던 키 삭제 확정,
    /// absent=원래 실제 키 없음(표시만 정리), remaining=삭제 뒤에도
    /// 키가 남아 있음(외부 재삽입 등), unknown=읽기 실패로 확정 불가.
    pub key_delete_state: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct TestResult {
    pub ok: bool,
    /// 결과 종류(success|failed|blocked). 화면 집계가 메시지 문자열을
    /// 파싱하지 않고 성공·실패·차단을 구분하기 위한 값이다(결함2).
    pub kind: String,
    /// ok:false 차단·실패의 오류 코드(DQ2). 화면이 메시지 문자열을
    /// 파싱하지 않고 복구 목적지(한도·도움말·AI 연결)를 정하는
    /// 근거다. 성공이면 None이다.
    pub error_code: Option<String>,
    pub latency_ms: i64,
    pub model: String,
    pub message: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ClassifyResult {
    pub code: String,
    pub label: String,
    #[serde(serialize_with = "serialize_finite")]
    pub confidence: f64,
    pub tags: Vec<String>,
    pub evidence: Vec<String>,
}

/// IPC로 나가는 분류 결과(DZ2): ClassifyResult 필드에 교정 학습
/// 뒤집힘을 구조화 값으로 덧붙인다. 화면이 evidence 문자열을
/// 정규식으로 파싱해 확신도 귀속을 추론하면 문구 변경·위조된
/// 근거 문구에 취약하므로, 뒤집힘 여부와 원래 분야를 별도
/// 필드로 확정해 보낸다. learned_flip=true면 confidence는
/// learned_from_code 분야에 대한 값이며 code 분야에는
/// 확신도가 없다(CR2 결함4). 뒤집히지 않았으면 from 필드는 null이다.
#[derive(Serialize, Clone, Debug)]
pub struct ClassifyView {
    #[serde(flatten)]
    pub result: ClassifyResult,
    pub learned_flip: bool,
    pub learned_from_code: Option<String>,
    pub learned_from_label: Option<String>,
}

impl std::ops::Deref for ClassifyView {
    type Target = ClassifyResult;
    fn deref(&self) -> &ClassifyResult {
        &self.result
    }
}

impl std::ops::DerefMut for ClassifyView {
    fn deref_mut(&mut self) -> &mut ClassifyResult {
        &mut self.result
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct RouteCandidate {
    pub provider: String,
    pub name: String,
    pub model: String,
    #[serde(serialize_with = "serialize_finite")]
    pub score: f64,
    pub connected: bool,
    pub excluded_reason: Option<String>,
    /// 제외 종류 코드(not_connected|disabled|cooldown|quota_exceeded|
    /// guard_blocked|needs_confirm|manifest_fallback, 제외 없으면 null).
    /// 동시 비교 포함 여부는 needs_confirm만으로 판정한다.
    pub excluded_kind: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct RoutePreview {
    pub specialty: String,
    pub label: String,
    pub tags: Vec<String>,
    pub candidates: Vec<RouteCandidate>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Attempt {
    pub provider: String,
    pub name: String,
    pub model: String,
    pub status: String,
    pub message: String,
    /// 실패·차단 시도의 IPC 오류 코드(성공·코드 없는 차단은 null).
    /// 전 후보 실패 시 프론트가 최종 오류로 변환하는 근거다(AD2).
    /// message 접두사에만 의존하면 코드가 소실되는 경로가 있었다.
    pub error_code: Option<String>,
    pub latency_ms: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct Answer {
    pub provider: String,
    pub name: String,
    pub model: String,
    pub text: String,
    pub latency_ms: i64,
    /// 업체 종료 사유 원문(stop·length·content_filter 등, 없으면 null).
    /// length 계열이면 출력 상한으로 잘린 부분 답변이라 화면이 표시한다.
    pub finish_reason: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ChatResult {
    pub specialty: String,
    pub label: String,
    pub tags: Vec<String>,
    pub attempts: Vec<Attempt>,
    pub answers: Vec<Answer>,
}

#[derive(Serialize, Clone, Debug)]
pub struct QuotaView {
    pub provider: String,
    pub name: String,
    pub today_count: i64,
    /// 표시·합산용 유효 일간 한도(자체 상한 포함, 차단 상태는 0).
    pub rpd_limit: Option<i64>,
    /// 경계 적용 일간 사용량(사전검사와 같은 기준). percent·막대·합산·
    /// 메뉴가 이 값 하나로 본다(today_count는 UTC 날짜 기준 원값).
    pub rpd_used: i64,
    /// rpd_limit이 공식 한도가 아니라 앱 자체 상한이면 true.
    pub rpd_limit_is_self_cap: bool,
    /// 내 PC 로컬 업체(ollama)면 true(격리 중에도 true).
    /// 한도 없음 단일 행 표시용이다.
    pub local: bool,
    /// 정본 freeTier=conditional 업체(무료 보장 없음)만 true다.
    /// 격리 업체를 조건부로 오표기하지 않는다(EO2 결함3).
    pub conditional: bool,
    /// 매니페스트 warnings 코드(auto-charge-risk 등). 한도 화면에서도
    /// 업체 카드와 같은 경고 배지를 표시하기 위해 함께 보낸다.
    pub warnings: Vec<String>,
    #[serde(serialize_with = "serialize_finite_opt")]
    pub percent: Option<f64>,
    pub disabled_reason: Option<String>,
    pub cooldown_until: Option<String>,
    pub reset_note: String,
    /// 초기화 기준 코드: pacific-midnight|utc-midnight|monthly|none(미확인).
    pub reset_kind: String,
    /// 다음 초기화 경계(unix 초). 확정 기준이 없으면 null(미확인).
    /// 월간은 달력월 경계이며 최근 31일 롤링 판정 때문에 그 시각에
    /// 바로 풀린다고 단정할 수 없다(화면 고지, CQ2).
    pub next_reset_at: Option<i64>,
    // 2단계 확장(매니페스트 limits 기준). 한도를 모르면 limit·used 모두 null(정보 없음).
    pub rpm_limit: Option<i64>,
    pub rpm_used: Option<i64>,
    pub tpm_limit: Option<i64>,
    pub tpm_used: Option<i64>,
    /// 월간 요청 수 한도(매니페스트 monthlyCalls).
    pub monthly_limit: Option<i64>,
    pub monthly_used: Option<i64>,
    /// 일일 토큰(TPD) 한도·사용량.
    pub tpd_limit: Option<i64>,
    pub tpd_used: Option<i64>,
    /// Cloudflare Neurons 일일 한도(토큰과 단위가 달라 자동 차단 안 함, 경고 표시용).
    pub neurons_limit: Option<i64>,
    /// 월간 토큰 자체 상한·사용량(Cohere 등). 한도가 없으면 둘 다 null.
    pub monthly_tokens_limit: Option<i64>,
    pub monthly_tokens_used: Option<i64>,
    /// 누적 토큰 자체 상한·사용량(Cerebras 체험 풀 등). 없으면 둘 다 null.
    pub cumulative_tokens_limit: Option<i64>,
    pub cumulative_tokens_used: Option<i64>,
    /// 차원별 한도 근거 코드: official(공식) | self_cap(앱 자체 상한) |
    /// conservative(확정값 아닌 보수값: Groq 표기 충돌·SambaNova
    /// 모델별 공식 수치의 업체 합산 적용) |
    /// unknown(미확인·정보 없음) | not_applicable(로컬 등 해당 없음).
    /// 한도 화면이 차원마다 근거를 표시하는 단일 기준이다.
    pub rpd_limit_origin: String,
    pub rpm_limit_origin: String,
    pub tpm_limit_origin: String,
    pub tpd_limit_origin: String,
    pub monthly_limit_origin: String,
    pub monthly_tokens_limit_origin: String,
    pub cumulative_tokens_limit_origin: String,
    pub neurons_limit_origin: String,
    /// 자체 상한·Neurons 등 한도 해석 주의 문구(없으면 null).
    pub limit_note: Option<String>,
    /// 매니페스트 격리·폴백 경고(정상 시 null).
    pub manifest_warning: Option<String>,
    /// verifiedAt 30일 초과 재확인 고지(차단 아님, 정상 시 null).
    /// 격리·폴백 경고와 분리해 폴백 오표시를 막는다(RQ 결함1).
    pub manifest_notice: Option<String>,
    /// 어느 항목이든 현재 사용량이 한도의 80% 이상이면 true.
    /// percent와 같은 기준(현재 사용량/한도)으로 판정한다.
    pub warning: bool,
}

/// 스트리밍 첨부 파일 1건(프론트 File API로 읽은 텍스트). 본문은 저장하지 않는다.
#[derive(Deserialize, Clone, Debug)]
pub struct Attachment {
    pub name: String,
    pub text: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ChatStreamStartResult {
    pub request_id: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ChatCancelResult {
    pub cancelled: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct SensitiveFound {
    pub kind: String,
    pub label: String,
    /// 겹치지 않는 탐지 건수(원문·위치는 담지 않는다).
    pub count: usize,
}

#[derive(Serialize, Clone, Debug)]
pub struct SensitiveScanResult {
    pub found: Vec<SensitiveFound>,
}

/// 'chat-stream' 이벤트 페이로드. type은 delta|attempt|done|error.
/// provider는 화면 표시용 업체명, model은 실제 호출 모델명이다
/// (분야 label을 모델로 오표기하지 않게 분리한다).
/// finish_reason은 done에만 실리는 업체 종료 사유 원문이다.
/// error의 message는 "CODE:한국어메시지" 형식이다.
#[derive(Serialize, Clone, Debug)]
pub struct StreamEventPayload {
    pub request_id: String,
    #[serde(rename = "type")]
    pub event_type: String,
    /// 업체 id(표시 이름 아님, EE2 결함2). 화면은 업체 목록으로 이름을 찾는다.
    pub provider: Option<String>,
    pub model: Option<String>,
    pub text: Option<String>,
    pub message: Option<String>,
    pub specialty: Option<String>,
    pub label: Option<String>,
    pub finish_reason: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct HistoryView {
    pub id: i64,
    pub ts: String,
    pub specialty: String,
    pub provider: String,
    pub model: String,
    pub status: String,
    pub preview: String,
}

/// history_snapshot 응답: 최근 목록(items, 표시 상한 200건)과 총건수(total)를
/// 한 번의 DB 잠금 안에서 함께 읽은 원자 스냅샷이다. 목록과 총건수를 따로
/// 조회하면 그 사이에 기록이 늘거나 지워져 서로 어긋날 수 있다.
#[derive(Serialize, Clone, Debug)]
pub struct HistorySnapshot {
    pub items: Vec<HistoryView>,
    pub total: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct DeleteHistoryResult {
    pub deleted: i64,
}

/// fields_list 항목: 24분야 코드·라벨(원본 classify::FIELDS).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FieldView {
    pub code: String,
    pub label: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: String,
    pub save_body: bool,
    pub mock_mode: bool,
    pub privacy_first: bool,
    /// 개발자 모드(평가·모의·MCP 화면 표시). 기본 꺼짐, DB 저장(0.6.0).
    pub developer_mode: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".to_string(),
            save_body: false,
            mock_mode: false,
            privacy_first: true,
            developer_mode: false,
        }
    }
}

/// conversation_clear 반환. cleared는 지운 메모리 세션 수다.
#[derive(Serialize, Clone, Debug)]
pub struct ConversationClearResult {
    pub cleared: i64,
    pub conversation_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_f64_serializes_as_zero_not_null() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let r = ClassifyResult {
                code: "x".into(),
                label: "x".into(),
                confidence: bad,
                tags: vec![],
                evidence: vec![],
            };
            let v = serde_json::to_value(&r).unwrap();
            assert_eq!(v["confidence"], serde_json::json!(0.0), "confidence {bad}");

            let c = RouteCandidate {
                provider: "p".into(),
                name: "p".into(),
                model: "m".into(),
                score: bad,
                connected: false,
                excluded_reason: None,
                excluded_kind: None,
            };
            let v = serde_json::to_value(&c).unwrap();
            assert_eq!(v["score"], serde_json::json!(0.0), "score {bad}");
        }
        // 유한값은 그대로 나간다.
        let r = ClassifyResult {
            code: "x".into(),
            label: "x".into(),
            confidence: 0.77,
            tags: vec![],
            evidence: vec![],
        };
        assert_eq!(
            serde_json::to_value(&r).unwrap()["confidence"],
            serde_json::json!(0.77)
        );
    }

    #[test]
    fn classify_view_flattens_result_and_carries_learned_flip() {
        // DZ2: 화면은 evidence 문자열이 아니라 구조화 필드로
        // 확신도 귀속을 판정하므로, flatten 키가 한 객체에 모여야 한다.
        let view = ClassifyView {
            result: ClassifyResult {
                code: "writing:blog".into(),
                label: "블로그 글".into(),
                confidence: 0.77,
                tags: vec![],
                evidence: vec!["수정 학습 3회: 일반 대화 → 블로그 글".into()],
            },
            learned_flip: true,
            learned_from_code: Some("general".into()),
            learned_from_label: Some("일반 대화".into()),
        };
        let v = serde_json::to_value(&view).unwrap();
        assert_eq!(v["code"], serde_json::json!("writing:blog"));
        assert_eq!(v["confidence"], serde_json::json!(0.77));
        assert_eq!(v["learned_flip"], serde_json::json!(true));
        assert_eq!(v["learned_from_code"], serde_json::json!("general"));
        assert_eq!(v["learned_from_label"], serde_json::json!("일반 대화"));
        // 뒤집히지 않은 경우 from 필드는 null로 확정해 보낸다.
        let plain = ClassifyView {
            result: ClassifyResult {
                code: "general".into(),
                label: "일반 대화".into(),
                confidence: 0.55,
                tags: vec![],
                evidence: vec![],
            },
            learned_flip: false,
            learned_from_code: None,
            learned_from_label: None,
        };
        let v = serde_json::to_value(&plain).unwrap();
        assert_eq!(v["learned_flip"], serde_json::json!(false));
        assert!(v["learned_from_code"].is_null());
        assert!(v["learned_from_label"].is_null());
    }

    #[test]
    fn non_finite_percent_serializes_as_zero_and_none_stays_null() {
        let base = QuotaView {
            provider: "p".into(),
            name: "p".into(),
            today_count: 0,
            rpd_limit: Some(0),
            rpd_used: 0,
            rpd_limit_is_self_cap: false,
            local: false,
            conditional: false,
            warnings: vec!["auto-charge-risk".into()],
            percent: Some(f64::NAN),
            disabled_reason: None,
            cooldown_until: None,
            reset_note: String::new(),
            reset_kind: "none".into(),
            next_reset_at: None,
            rpm_limit: None,
            rpm_used: None,
            tpm_limit: None,
            tpm_used: None,
            monthly_limit: None,
            monthly_used: None,
            tpd_limit: None,
            tpd_used: None,
            neurons_limit: None,
            monthly_tokens_limit: None,
            monthly_tokens_used: None,
            cumulative_tokens_limit: None,
            cumulative_tokens_used: None,
            rpd_limit_origin: "unknown".into(),
            rpm_limit_origin: "unknown".into(),
            tpm_limit_origin: "unknown".into(),
            tpd_limit_origin: "unknown".into(),
            monthly_limit_origin: "unknown".into(),
            monthly_tokens_limit_origin: "unknown".into(),
            cumulative_tokens_limit_origin: "unknown".into(),
            neurons_limit_origin: "unknown".into(),
            limit_note: None,
            manifest_warning: None,
            manifest_notice: None,
            warning: false,
        };
        assert_eq!(
            serde_json::to_value(&base).unwrap()["percent"],
            serde_json::json!(0.0)
        );
        let none = QuotaView {
            percent: None,
            ..base
        };
        assert!(serde_json::to_value(&none).unwrap()["percent"].is_null());
    }
}
