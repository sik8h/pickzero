//! 분류기 평가 세트 실행(설계 03: 12분야×10문항=120문항, `eval-v1.2`).
//!
//! 본세트(120문항)는 분류기 개발에 쓴 개발셋이라 수치가 부풀려질 수 있다.
//! 기존 홀드아웃 세트(`eval_questions_holdout.json`, 12분야×5문항=60문항)는
//! 원래 개발에 쓰지 않은 처음 보는 문항이었으나, 분류 2층(예시문장
//! 프로토타입 + 문자 n-gram TF-IDF)을 만들면서 개발에 사용해
//! **개발셋으로 강등**됐다. `holdout_*` 필드 이름은 화면 계약이라
//! 그대로 두지만, 이 수치는 더 이상 처음 보는 문항 기준 정확도가 아니다.
//! 홀드아웃2(`eval_questions_holdout2.json`, 60문항, `holdout2_*`)는
//! 0.3.1에서 처음 보는 문항으로 측정해 Top1 47/60(78.3%),
//! Top3 52/60(86.7%)로 합격선(Top1 90%·Top3 97%)에 미달했다.
//! 0.3.2 분류 개선의 근거로 약한 분야·혼동 쌍 집계만 썼으므로
//! 홀드아웃2도 **개발셋으로 강등**한다.
//! 홀드아웃3(`eval_questions_holdout3.json`, 60문항, `holdout3_*`)은
//! 처음 보는 문항으로 측정해 Top1 52/60(86.7%), Top3 57/60(95.0%)로
//! 합격선(Top1 90%·Top3 97%)에 미달했다. 측정 결과를 확인한 이상
//! 이후 개선의 근거가 되므로 홀드아웃3도 **개발셋으로 강등**해
//! 참고값으로만 표시하고, 합격 판정에는 쓰지 않는다.
//! 홀드아웃4(`eval_questions_holdout4.json`, `holdout4_*`)는 처음
//! 보는 문항으로 측정해 0.3.2에서 Top1 53/60(88.3%), Top3
//! 56/60(93.3%)로 합격선에 미달했다. 0.4.0 임베딩 결합 가중치는
//! 홀드아웃4를 보지 않고 개발셋(개발 120 + 홀드아웃1~3)으로만
//! 정했고, 홀드아웃4는 조정 뒤 참고 측정만 했다. 측정 결과를 본
//! 이상 홀드아웃4도 **개발셋으로 강등**해 참고값으로만 표시한다.
//! 홀드아웃5(`eval_questions_holdout5.json`, `holdout5_*`)는
//! 2026-12-17 실측 Top1 48/60(80.0%)·Top3 52/60(86.7%)로
//! 합격선(Top1 90%·Top3 97%)에 미달했다. 0.5.0 트랜스포머
//! 교체 때 개발셋으로 강등해 참고 수치로만 보고, 결합 파라미터
//! 탐색에는 넣지 않았다(동결 후 참고 측정 49/60·56/60).
//! 홀드아웃6(`eval_questions_holdout6.json`, `holdout6_*`)은
//! 0.5.0 분류기 동결 후 독립 작성 60문항으로 Top1 49/60(81.7%)·
//! Top3 57/60(95.0%)를 측정해 합격선(90%·97%) 미달 뒤 개발셋으로
//! 강등됐다. 0.5.1 결합 헤드 교체 뒤 참고 측정만 하며 판정에 쓰지 않는다.
//! 홀드아웃7(`eval_questions_holdout7.json`, `holdout7_*`)은
//! 0.5.1 분류기 동결(2026-12-18 00:39 KST) 후 독립 작성자가 분류기·
//! 프로토타입 문장을 보지 않고 새로 쓴 60문항이다. 채택 게이트는
//! 문자 n-gram(2~4) TF-IDF 코사인으로 기존 480문항+프로토타입
//! 문자열 대비 최대 유사도 0.5 미만(트랜스포머 코사인 0.5는
//! 분포상 성립 불가라 대체). 측정 뒤 개발셋으로 강등됐고, 홀드아웃8·9도
//! 같은 길을 걸었다(홀드아웃9는 75/86·81/86 미달 뒤 재학습 포함).
//! 홀드아웃10(`eval_questions_holdout10.json`, 82문항)은 분류기
//! 동결(2026-12-18 11:03 KST) 뒤 블라인드 독립 작성 96문항 중
//! 유사도 게이트(참조 1,172문서 대비 최대 0.5 미만) 통과분으로
//! Top1 73/82(89.0%)·Top3 78/82(95.1%) 합격선 미달이라 개발셋으로
//! 강등됐다. 홀드아웃11(`eval_questions_holdout11.json`, 79문항)은
//! 홀드아웃10 문항을 열람하지 않고 강등 세트 교차검증만으로 개선·
//! 동결(2026-12-18 12:02 KST)한 뒤 블라인드 독립 작성 96문항 중
//! 같은 게이트(참조 1,254문서) 통과분으로 Top1 76/79(96.2%)·
//! Top3 77/79(97.5%) 합격선(90%·97%)을 통과한 현재 판정
//! (FinalGate) 세트다. 게이트 참조 코퍼스 구성·한계(프로토타입
//! 전수가 아님)와 블라인드 작성 경위는
//! `CLASSIFIER_FREEZE_HASHES.md` 0.6.1 절과 `tools/holdout_gate.py`에
//! 기록했다. 수치는 실행 시점에 계산하며 하드코딩하지 않는다.
//!
//! Top1은 `classify::classify` 공개 API의 판정 그대로다.
//! Top3 후보는 `classify::ranked`(1층 키워드 + 2층 프로토타입 결합
//! 순위)를 그대로 쓴다. 단위테스트
//! `mirror_top1_matches_classify_for_all_questions`가 전 문항에서
//! ranked 1위 == classify 판정을 강제한다.
//!
//! 후보는 결합 점수가 있는 분야만 담는다(0점 분야를 순서대로 채우면
//! Top3가 인위적으로 부풀려진다). 신호가 전혀 없으면 classify와
//! 같은 폴백인 `general` 하나만 후보로 둔다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::classify::{classify, is_valid_code, label_of};
use crate::error::{internal, ApiResult};

/// 평가 세트 버전(설계 03 §0: 문항 교체 시 버전을 올리고 이전 결과와 직접 비교 금지).
/// eval-v1.1: 본세트(120문항)는 그대로 두고 홀드아웃2·3 세트가
/// 추가돼 평가 구성이 바뀌었으므로 버전을 올렸다. eval-v1.0
/// 결과와 직접 비교하지 않는다.
/// eval-v1.2: 홀드아웃3이 실측 미달 뒤 개발셋으로 강등되고 최종
/// 합격 판정 세트인 홀드아웃4 자리가 추가돼 평가 구성이 바뀌었다.
/// eval-v1.1 결과와 직접 비교하지 않는다.
/// eval-v1.3: 홀드아웃4가 실측 미달 뒤 개발셋으로 강등되고 최종
/// 합격 판정 세트인 홀드아웃5 자리가 추가돼 평가 구성이 바뀌었다.
/// eval-v1.2 결과와 직접 비교하지 않는다.
/// eval-v1.4: 홀드아웃6(동결 후 독립 작성, 당시 판정 세트)이
/// 추가돼 평가 구성이 바뀌었다. eval-v1.3 결과와 직접 비교하지 않는다.
/// eval-v1.5: 홀드아웃6이 미달 뒤 개발셋으로 강등되고 홀드아웃7
/// (0.5.1 동결 후 독립 작성, 당시 판정 세트)이 추가됐다.
/// eval-v1.4 결과와 직접 비교하지 않는다.
/// eval-v1.6: 홀드아웃8(86문항)·홀드아웃9(86문항, 24분야)가 추가되고
/// 세트 목록(EVAL_SETS)·결과 배열(sets)이 생겼다. 홀드아웃9는
/// 0.5.3 2차 동결 뒤 측정해 Top1 75/86(87.2%)·Top3 81/86(94.2%)로
/// 합격선(90%·97%) 미달이었고, 이후 결합 헤드 재학습에 포함돼
/// 개발셋으로 강등됐다. eval-v1.5 결과와 직접 비교하지 않는다.
/// eval-v1.7: 홀드아웃10(82문항, 측정 미달 뒤 개발셋 강등)과
/// 홀드아웃11(79문항, FinalGate, Top1 76/79·Top3 77/79 합격선
/// 통과)이 추가돼 평가 구성이 바뀌었다. eval-v1.6 결과와 직접
/// 비교하지 않는다.
pub const EVAL_VERSION: &str = "eval-v1.7";

/// 평가 문항 내장 여부(0.6.2 분리). 개발·시험 빌드와
/// `FREEAIHUB_INCLUDE_EVAL=1` 릴리스 빌드에서만 문항 JSON
/// 12개(165,354바이트)가 실행파일에 들어간다. 프로덕션 NSIS
/// 빌드는 문항 없이 나가며, 그때 `run_eval`은 전 세트 수치
/// 0을 돌려주고 화면은 "문항 없음" 상태를 정직하게 표시한다
/// (크래시·빈 화면·합격선 미달 오표시 금지). 문항 파일 자체와
/// 분류기·동결 해시는 바꾸지 않았다.
pub const EVAL_QUESTIONS_INCLUDED: bool = cfg!(all(
    freeaihub_eval_main,
    any(test, debug_assertions, freeaihub_include_eval)
));

#[cfg(all(
    freeaihub_eval_main,
    any(test, debug_assertions, freeaihub_include_eval)
))]
pub const EVAL_QUESTIONS_JSON: Option<&str> = Some(include_str!("eval_questions.json"));
#[cfg(not(all(
    freeaihub_eval_main,
    any(test, debug_assertions, freeaihub_include_eval)
)))]
pub const EVAL_QUESTIONS_JSON: Option<&str> = None;

/// 기존 홀드아웃 평가 세트(12분야×5문항=60문항). 분류 2층 개발에 쓰면서
/// 개발셋으로 강등됐다. 새 홀드아웃 측정 전까지 개발셋 수치로만 본다.
#[cfg(all(
    freeaihub_eval_holdout,
    any(test, debug_assertions, freeaihub_include_eval)
))]
pub const EVAL_HOLDOUT_QUESTIONS_JSON: Option<&str> = Some(include_str!("eval_questions_holdout.json"));
#[cfg(not(all(
    freeaihub_eval_holdout,
    any(test, debug_assertions, freeaihub_include_eval)
)))]
pub const EVAL_HOLDOUT_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃2 평가 세트(60문항). 0.3.1 측정 뒤 개발셋으로 강등됐다.
#[cfg(all(
    freeaihub_eval_holdout2,
    any(test, debug_assertions, freeaihub_include_eval)
))]
pub const EVAL_HOLDOUT2_QUESTIONS_JSON: Option<&str> = Some(include_str!("eval_questions_holdout2.json"));
#[cfg(not(all(
    freeaihub_eval_holdout2,
    any(test, debug_assertions, freeaihub_include_eval)
)))]
pub const EVAL_HOLDOUT2_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃3 평가 세트(60문항). 실측 미달 뒤 개발셋으로 강등됐다.
/// 파일이 없으면 None이라 수치가 0으로 표시된다(참고값이라 판정 무관).
#[cfg(all(freeaihub_holdout3, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT3_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout3.json"));
#[cfg(not(all(freeaihub_holdout3, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT3_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃4 평가 세트(60문항). 실측 미달 뒤 개발셋으로 강등됐다.
/// 파일이 없으면 None이라 수치가 0으로 표시된다(참고값이라 판정 무관).
#[cfg(all(freeaihub_holdout4, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT4_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout4.json"));
#[cfg(not(all(freeaihub_holdout4, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT4_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃5 평가 세트(개발셋 강등, 참고값). 파일이 없으면
/// None이라 수치가 0으로 표시된다.
#[cfg(all(freeaihub_holdout5, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT5_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout5.json"));
#[cfg(not(all(freeaihub_holdout5, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT5_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃6 평가 세트(개발셋 강등, 참고값).
/// 파일이 없으면 None이라 수치가 0으로 표시된다.
#[cfg(all(freeaihub_holdout6, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT6_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout6.json"));
#[cfg(not(all(freeaihub_holdout6, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT6_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃7 평가 세트(개발셋 강등, 참고값).
/// 파일이 없으면 None이라 수치가 0으로 표시된다.
#[cfg(all(freeaihub_holdout7, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT7_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout7.json"));
#[cfg(not(all(freeaihub_holdout7, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT7_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃8 평가 세트(개발셋 강등, 참고값, 24분야 86문항).
#[cfg(all(freeaihub_holdout8, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT8_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout8.json"));
#[cfg(not(all(freeaihub_holdout8, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT8_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃9 평가 세트(개발셋 강등, 참고값). 처음 보는 문항 측정
/// (75/86·81/86, 합격선 미달) 뒤 재학습에 포함돼 강등됐다.
#[cfg(all(freeaihub_holdout9, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT9_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout9.json"));
#[cfg(not(all(freeaihub_holdout9, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT9_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃10 평가 세트(측정 미달 뒤 개발셋 강등). 분류기 동결
/// (2026-12-18, 해시 CLASSIFIER_FREEZE_HASHES.md 0.6.0 절) 뒤
/// 블라인드 독립 작성 96문항 중 유사도 게이트(최대 0.5 미만)
/// 통과 82문항. 합격선 Top1>=90%·Top3>=97%.
#[cfg(all(freeaihub_holdout10, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT10_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout10.json"));
#[cfg(not(all(freeaihub_holdout10, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT10_QUESTIONS_JSON: Option<&str> = None;

/// 홀드아웃11 평가 세트(최종 판정, FinalGate). 개선 동결 뒤
/// 블라인드 독립 작성 96문항 중 유사도 게이트 통과 79문항.
#[cfg(all(freeaihub_holdout11, any(test, debug_assertions, freeaihub_include_eval)))]
pub const EVAL_HOLDOUT11_QUESTIONS_JSON: Option<&str> =
    Some(include_str!("eval_questions_holdout11.json"));
#[cfg(not(all(freeaihub_holdout11, any(test, debug_assertions, freeaihub_include_eval))))]
pub const EVAL_HOLDOUT11_QUESTIONS_JSON: Option<&str> = None;

/// 평가 세트의 역할. 합격 판정은 `FinalGate` 세트 하나로만 하고,
/// 나머지는 개발셋(측정 뒤 강등된 옛 홀드아웃 포함) 참고값이다.
/// 현재 FinalGate는 홀드아웃11이다(홀드아웃10까지 전부 강등). 새
/// 홀드아웃을 동결·독립 작성한 뒤에만 FinalGate로 등록한다.
/// FinalGate는 최대 1개만 허용한다(시험 강제).
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvalSetRole {
    Development,
    FinalGate,
}

/// 평가 세트 하나의 메타데이터(0.6.0 목록화). 새 세트는 이 표에
/// 한 줄을 추가하는 것으로 등록한다. `frozen_at`은 동결 기록
/// (`CLASSIFIER_FREEZE_HASHES.md`)이 있는 세트만 적고, 기록이 없는
/// 옛 세트는 추측하지 않고 `None`으로 둔다.
pub struct EvalSet {
    /// 세트 이름. 기존 `holdoutN_*` 필드 접두사와 같다(본세트는 `main`).
    pub name: &'static str,
    /// 분류기 동결 시점(ISO 8601, KST). 기록이 없으면 `None`.
    pub frozen_at: Option<&'static str>,
    pub role: EvalSetRole,
    /// 문항 파일 목록(소스 트리 상대 파일명).
    pub question_files: &'static [&'static str],
    /// 컴파일 시점에 포함된 문항 JSON. 파일이 없으면 `None`(수치 0).
    json: Option<&'static str>,
}

/// 전체 평가 세트 목록. 순서가 결과 배열(`EvalReport::sets`) 순서다.
pub const EVAL_SETS: &[EvalSet] = &[
    EvalSet {
        name: "main",
        frozen_at: None,
        role: EvalSetRole::Development,
        question_files: &["eval_questions.json"],
        json: EVAL_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout",
        frozen_at: None,
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout.json"],
        json: EVAL_HOLDOUT_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout2",
        frozen_at: None,
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout2.json"],
        json: EVAL_HOLDOUT2_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout3",
        frozen_at: None,
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout3.json"],
        json: EVAL_HOLDOUT3_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout4",
        frozen_at: None,
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout4.json"],
        json: EVAL_HOLDOUT4_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout5",
        frozen_at: None,
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout5.json"],
        json: EVAL_HOLDOUT5_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout6",
        frozen_at: Some("2026-12-17T22:10:00+09:00"),
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout6.json"],
        json: EVAL_HOLDOUT6_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout7",
        frozen_at: Some("2026-12-18T00:39:00+09:00"),
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout7.json"],
        json: EVAL_HOLDOUT7_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout8",
        frozen_at: Some("2026-12-18T03:12:00+09:00"),
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout8.json"],
        json: EVAL_HOLDOUT8_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout9",
        frozen_at: Some("2026-12-18T03:41:00+09:00"),
        // 측정(미달) 뒤 재학습 포함으로 개발셋 강등.
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout9.json"],
        json: EVAL_HOLDOUT9_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout10",
        frozen_at: Some("2026-12-18T11:03:00+09:00"),
        role: EvalSetRole::Development,
        question_files: &["eval_questions_holdout10.json"],
        json: EVAL_HOLDOUT10_QUESTIONS_JSON,
    },
    EvalSet {
        name: "holdout11",
        frozen_at: Some("2026-12-18T12:02:00+09:00"),
        role: EvalSetRole::FinalGate,
        question_files: &["eval_questions_holdout11.json"],
        json: EVAL_HOLDOUT11_QUESTIONS_JSON,
    },
];

/// 세트 하나의 실행 결과. `EvalReport::sets` 배열 원소이며,
/// 기존 `holdoutN_*` 필드와 같은 수치를 병행해 담는다(하위호환).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EvalSetResult {
    pub name: String,
    pub frozen_at: Option<String>,
    pub role: EvalSetRole,
    pub question_files: Vec<String>,
    pub total: usize,
    pub top1: usize,
    pub top3: usize,
    pub top1_percent: f64,
    pub top3_percent: f64,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct EvalQuestion {
    pub id: String,
    pub category: String,
    pub expected: String,
    pub prompt: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CategoryStat {
    pub category: String,
    pub label: String,
    pub total: usize,
    pub top1: usize,
    pub top3: usize,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EvalFailure {
    pub id: String,
    pub category: String,
    pub expected: String,
    pub got: String,
    /// 미러 채점 상위 후보(최대 3개). got이 1위다.
    pub top3_candidates: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EvalReport {
    pub version: String,
    pub total: usize,
    pub top1: usize,
    pub top3: usize,
    pub top1_percent: f64,
    pub top3_percent: f64,
    pub by_category: Vec<CategoryStat>,
    pub failures: Vec<EvalFailure>,
    /// 세트별 결과 배열(`EVAL_SETS` 순서, 본세트 포함).
    /// 아래 기존 `holdoutN_*` 필드는 화면 계약이라 그대로 병행한다.
    pub sets: Vec<EvalSetResult>,
    /// 기존 홀드아웃 60문항 수치. 개발셋으로 강등됐으므로 본세트와
    /// 섞지 않고 따로 보고하되, 처음 보는 문항 기준 정확도로 해석하지 않는다.
    pub holdout_total: usize,
    pub holdout_top1: usize,
    pub holdout_top3: usize,
    pub holdout_top1_percent: f64,
    pub holdout_top3_percent: f64,
    /// 홀드아웃2 60문항 수치. 개발셋으로 강등됐으므로 참고값이다.
    pub holdout2_total: usize,
    pub holdout2_top1: usize,
    pub holdout2_top3: usize,
    pub holdout2_top1_percent: f64,
    pub holdout2_top3_percent: f64,
    /// 홀드아웃3 수치. 실측 미달 뒤 개발셋으로 강등됐으므로 참고값이다.
    /// 파일이 없으면 전부 0이다.
    pub holdout3_total: usize,
    pub holdout3_top1: usize,
    pub holdout3_top3: usize,
    pub holdout3_top1_percent: f64,
    pub holdout3_top3_percent: f64,
    /// 홀드아웃4 수치. 실측 미달 뒤 개발셋으로 강등됐으므로 참고값이다.
    /// 파일이 없으면 전부 0이다.
    pub holdout4_total: usize,
    pub holdout4_top1: usize,
    pub holdout4_top3: usize,
    pub holdout4_top1_percent: f64,
    pub holdout4_top3_percent: f64,
    /// 홀드아웃5 수치(개발셋 강등, 참고값). 파일이 없으면 전부 0이다.
    pub holdout5_total: usize,
    pub holdout5_top1: usize,
    pub holdout5_top3: usize,
    pub holdout5_top1_percent: f64,
    pub holdout5_top3_percent: f64,
    /// 홀드아웃6 수치(미달 뒤 개발셋 강등, 참고값).
    pub holdout6_total: usize,
    pub holdout6_top1: usize,
    pub holdout6_top3: usize,
    pub holdout6_top1_percent: f64,
    pub holdout6_top3_percent: f64,
    /// 홀드아웃7 수치(개발셋 강등, 참고값). 파일이 없으면 전부 0이다.
    pub holdout7_total: usize,
    pub holdout7_top1: usize,
    pub holdout7_top3: usize,
    pub holdout7_top1_percent: f64,
    pub holdout7_top3_percent: f64,
    /// 홀드아웃8 수치(개발셋 강등, 참고값).
    pub holdout8_total: usize,
    pub holdout8_top1: usize,
    pub holdout8_top3: usize,
    pub holdout8_top1_percent: f64,
    pub holdout8_top3_percent: f64,
    /// 홀드아웃9 수치(개발셋 강등, 참고값. 합격 판정에 쓰지 않는다).
    pub holdout9_total: usize,
    pub holdout9_top1: usize,
    pub holdout9_top3: usize,
    pub holdout9_top1_percent: f64,
    pub holdout9_top3_percent: f64,
}

fn parse_questions(json: &str, set_name: &str) -> ApiResult<Vec<EvalQuestion>> {
    let questions: Vec<EvalQuestion> =
        serde_json::from_str(json).map_err(|e| internal(format!("{set_name} 파싱 실패: {e}")))?;
    for q in &questions {
        if q.id.is_empty() || q.prompt.trim().is_empty() {
            return Err(internal(format!("평가 문항 형식 오류: {}", q.id)));
        }
        if !is_valid_code(&q.category) || !is_valid_code(&q.expected) {
            return Err(internal(format!(
                "평가 문항 분야 코드 오류: {} category={} expected={}",
                q.id, q.category, q.expected
            )));
        }
    }
    Ok(questions)
}

fn eval_set(name: &str) -> &'static EvalSet {
    EVAL_SETS
        .iter()
        .find(|set| set.name == name)
        .expect("EVAL_SETS에 없는 세트 이름")
}

/// 세트 하나의 문항. 파일이 없으면 빈 목록(수치 0 표시)이다.
pub fn load_set_questions(set: &EvalSet) -> ApiResult<Vec<EvalQuestion>> {
    match set.json {
        Some(json) => parse_questions(json, &format!("{} 평가 세트", set.name)),
        None => Ok(Vec::new()),
    }
}

pub fn load_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("main"))
}

pub fn load_holdout_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout"))
}

pub fn load_holdout2_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout2"))
}

/// 홀드아웃3 문항(개발셋 강등, 참고값). 파일이 없으면 빈 목록이다.
pub fn load_holdout3_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout3"))
}

/// 홀드아웃4 문항(개발셋 강등, 참고값). 파일이 없으면 빈 목록이다.
pub fn load_holdout4_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout4"))
}

/// 홀드아웃5 문항(개발셋 강등, 참고값). 파일이 없으면 빈 목록이다.
pub fn load_holdout5_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout5"))
}

/// 홀드아웃6 문항(개발셋 강등, 참고값). 파일이 없으면 빈 목록이다.
pub fn load_holdout6_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout6"))
}

/// 홀드아웃7 문항(개발셋 강등, 참고값). 파일이 없으면 빈 목록이다.
pub fn load_holdout7_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout7"))
}

/// 홀드아웃8 문항(개발셋 강등, 참고값). 파일이 없으면 빈 목록이다.
pub fn load_holdout8_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout8"))
}

/// 홀드아웃9 문항(개발셋 강등, 참고값). 파일이 없으면 빈 목록이다.
pub fn load_holdout9_questions() -> ApiResult<Vec<EvalQuestion>> {
    load_set_questions(eval_set("holdout9"))
}

/// `classify::ranked`의 표시점수(결합 점수×1000 반올림)는 결합 점수가
/// 양수여도 0.0005 미만이면 0으로 반올림돼, 신호 없음(`general` 폴백
/// 0점)과 구분되지 않는다. 폴백이 아닌 후보는 내부 결합 점수가
/// 양수임이 보장되므로, 표시점수 0은 최소 1로 올려 표시한다.
/// 순서와 후보 구성은 바꾸지 않는다. 단독 `general` 0점은 폴백과
/// 구분할 수 없어 그대로 둔다(폴백 표시와 동일).
fn normalize_display_scores(ranked: Vec<(String, i64)>) -> Vec<(String, i64)> {
    if ranked.len() == 1 && ranked[0].0 == "general" && ranked[0].1 == 0 {
        return ranked;
    }
    ranked
        .into_iter()
        .map(|(code, score)| (code, score.max(1)))
        .collect()
}

/// classify와 같은 채점 규칙으로 점수 > 0인 분야를 내림차순 정렬한다.
/// 동점은 FIELDS 배열 순서(구체적인 분야 우선)를 유지한다.
/// 표시점수는 `normalize_display_scores`로 0 반올림을 보정한 값이다.
pub fn ranked_with_display_scores(prompt: &str) -> Vec<(String, i64)> {
    normalize_display_scores(crate::classify::ranked(prompt))
}

pub fn ranked_codes(prompt: &str) -> Vec<String> {
    ranked_with_display_scores(prompt)
        .into_iter()
        .map(|(code, _)| code)
        .collect()
}

fn percent(part: usize, total: usize) -> f64 {
    if total == 0 {
        return 0.0;
    }
    ((part as f64 * 1000.0 / total as f64).round()) / 10.0
}

pub fn run_eval_on(questions: &[EvalQuestion]) -> EvalReport {
    let mut by_category: BTreeMap<String, CategoryStat> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut top1 = 0usize;
    let mut top3 = 0usize;

    for q in questions {
        let got = classify(&q.prompt).code;
        let candidates: Vec<String> = ranked_codes(&q.prompt).into_iter().take(3).collect();
        let hit1 = got == q.expected;
        let hit3 = candidates.iter().any(|c| c == &q.expected);
        if hit1 {
            top1 += 1;
        }
        if hit3 {
            top3 += 1;
        }
        let stat = by_category
            .entry(q.category.clone())
            .or_insert_with(|| CategoryStat {
                category: q.category.clone(),
                label: label_of(&q.category).to_string(),
                total: 0,
                top1: 0,
                top3: 0,
            });
        stat.total += 1;
        if hit1 {
            stat.top1 += 1;
        }
        if hit3 {
            stat.top3 += 1;
        }
        if !hit1 {
            failures.push(EvalFailure {
                id: q.id.clone(),
                category: q.category.clone(),
                expected: q.expected.clone(),
                got,
                top3_candidates: candidates,
            });
        }
    }

    // 분야 순서는 평가 세트 등장 순서를 따른다(BTreeMap 알파벳순 아님).
    let mut ordered: Vec<CategoryStat> = Vec::new();
    for q in questions {
        if !ordered.iter().any(|s| s.category == q.category) {
            if let Some(stat) = by_category.remove(&q.category) {
                ordered.push(stat);
            }
        }
    }

    EvalReport {
        version: EVAL_VERSION.to_string(),
        total: questions.len(),
        top1,
        top3,
        top1_percent: percent(top1, questions.len()),
        top3_percent: percent(top3, questions.len()),
        by_category: ordered,
        failures,
        // 임의 문항 집합은 이름 있는 세트가 아니라 배열을 비운다.
        // 내장 세트 전체 실행(run_eval)만 배열을 채운다.
        sets: Vec::new(),
        // 임의 문항 집합 실행에서는 기존 홀드아웃(개발셋 강등)을 함께
        // 돌리지 않는다. 내장 세트 전체 실행(run_eval)만 그 수치를 채운다.
        holdout_total: 0,
        holdout_top1: 0,
        holdout_top3: 0,
        holdout_top1_percent: 0.0,
        holdout_top3_percent: 0.0,
        holdout2_total: 0,
        holdout2_top1: 0,
        holdout2_top3: 0,
        holdout2_top1_percent: 0.0,
        holdout2_top3_percent: 0.0,
        holdout3_total: 0,
        holdout3_top1: 0,
        holdout3_top3: 0,
        holdout3_top1_percent: 0.0,
        holdout3_top3_percent: 0.0,
        holdout4_total: 0,
        holdout4_top1: 0,
        holdout4_top3: 0,
        holdout4_top1_percent: 0.0,
        holdout4_top3_percent: 0.0,
        holdout5_total: 0,
        holdout5_top1: 0,
        holdout5_top3: 0,
        holdout5_top1_percent: 0.0,
        holdout5_top3_percent: 0.0,
        holdout6_total: 0,
        holdout6_top1: 0,
        holdout6_top3: 0,
        holdout6_top1_percent: 0.0,
        holdout6_top3_percent: 0.0,
        holdout7_total: 0,
        holdout7_top1: 0,
        holdout7_top3: 0,
        holdout7_top1_percent: 0.0,
        holdout7_top3_percent: 0.0,
        holdout8_total: 0,
        holdout8_top1: 0,
        holdout8_top3: 0,
        holdout8_top1_percent: 0.0,
        holdout8_top3_percent: 0.0,
        holdout9_total: 0,
        holdout9_top1: 0,
        holdout9_top3: 0,
        holdout9_top1_percent: 0.0,
        holdout9_top3_percent: 0.0,
    }
}

/// 세트 결과를 기존 `holdoutN_*` 필드에 옮긴다(화면 계약 하위호환).
/// 본세트(`main`) 수치는 보고서 본문에 이미 있어 옮기지 않는다.
fn apply_legacy_fields(report: &mut EvalReport, set_name: &str, sub: &EvalReport) {
    let slot = match set_name {
        "holdout" => (
            &mut report.holdout_total,
            &mut report.holdout_top1,
            &mut report.holdout_top3,
            &mut report.holdout_top1_percent,
            &mut report.holdout_top3_percent,
        ),
        "holdout2" => (
            &mut report.holdout2_total,
            &mut report.holdout2_top1,
            &mut report.holdout2_top3,
            &mut report.holdout2_top1_percent,
            &mut report.holdout2_top3_percent,
        ),
        "holdout3" => (
            &mut report.holdout3_total,
            &mut report.holdout3_top1,
            &mut report.holdout3_top3,
            &mut report.holdout3_top1_percent,
            &mut report.holdout3_top3_percent,
        ),
        "holdout4" => (
            &mut report.holdout4_total,
            &mut report.holdout4_top1,
            &mut report.holdout4_top3,
            &mut report.holdout4_top1_percent,
            &mut report.holdout4_top3_percent,
        ),
        "holdout5" => (
            &mut report.holdout5_total,
            &mut report.holdout5_top1,
            &mut report.holdout5_top3,
            &mut report.holdout5_top1_percent,
            &mut report.holdout5_top3_percent,
        ),
        "holdout6" => (
            &mut report.holdout6_total,
            &mut report.holdout6_top1,
            &mut report.holdout6_top3,
            &mut report.holdout6_top1_percent,
            &mut report.holdout6_top3_percent,
        ),
        "holdout7" => (
            &mut report.holdout7_total,
            &mut report.holdout7_top1,
            &mut report.holdout7_top3,
            &mut report.holdout7_top1_percent,
            &mut report.holdout7_top3_percent,
        ),
        "holdout8" => (
            &mut report.holdout8_total,
            &mut report.holdout8_top1,
            &mut report.holdout8_top3,
            &mut report.holdout8_top1_percent,
            &mut report.holdout8_top3_percent,
        ),
        "holdout9" => (
            &mut report.holdout9_total,
            &mut report.holdout9_top1,
            &mut report.holdout9_top3,
            &mut report.holdout9_top1_percent,
            &mut report.holdout9_top3_percent,
        ),
        _ => return,
    };
    *slot.0 = sub.total;
    *slot.1 = sub.top1;
    *slot.2 = sub.top3;
    *slot.3 = sub.top1_percent;
    *slot.4 = sub.top3_percent;
}

/// 내장 평가 세트 전체 실행. 세트는 컴파일 시점에 포함되며
/// 단위테스트가 로딩을 보장하므로, 파싱 실패는 프로그래밍 오류로 본다.
/// `EVAL_SETS`를 순서대로 같은 채점으로 실행해 결과 배열(`sets`)과
/// 기존 필드를 함께 채운다. 파일이 없는 세트는 수치 0으로 남는다.
pub fn run_eval() -> EvalReport {
    let mut report: Option<EvalReport> = None;
    let mut sets: Vec<EvalSetResult> = Vec::with_capacity(EVAL_SETS.len());
    for set in EVAL_SETS {
        let questions = load_set_questions(set).unwrap_or_else(|e| {
            panic!(
                "내장 평가 세트({}) 로딩 실패: {e:?}",
                set.question_files.join(", ")
            )
        });
        let sub = run_eval_on(&questions);
        sets.push(EvalSetResult {
            name: set.name.to_string(),
            frozen_at: set.frozen_at.map(str::to_string),
            role: set.role,
            question_files: set.question_files.iter().map(|f| f.to_string()).collect(),
            total: sub.total,
            top1: sub.top1,
            top3: sub.top3,
            top1_percent: sub.top1_percent,
            top3_percent: sub.top3_percent,
        });
        match &mut report {
            // 첫 세트(본세트)가 보고서 본문이다.
            None => report = Some(sub),
            Some(report) => apply_legacy_fields(report, set.name, &sub),
        }
    }
    let mut report = report.expect("EVAL_SETS가 비어 있음");
    report.sets = sets;
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn loads_120_questions_12_categories_10_each() {
        // 공개본처럼 문항 파일이 없으면 빈 목록이어야 한다.
        if EVAL_QUESTIONS_JSON.is_none() {
            assert!(load_questions().unwrap().is_empty());
            return;
        }
        let questions = load_questions().unwrap();
        assert_eq!(questions.len(), 120);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for q in &questions {
            *counts.entry(q.category.as_str()).or_default() += 1;
            assert_eq!(q.category, q.expected, "id={}", q.id);
            assert!(is_valid_code(&q.expected), "id={}", q.id);
            assert!(!q.prompt.trim().is_empty(), "id={}", q.id);
        }
        assert_eq!(counts.len(), 12, "{counts:?}");
        for (category, count) in &counts {
            assert_eq!(*count, 10, "category={category}");
        }
        let ids: HashSet<&str> = questions.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids.len(), 120, "문항 id 중복");
        let prompts: HashSet<&str> = questions.iter().map(|q| q.prompt.as_str()).collect();
        assert_eq!(prompts.len(), 120, "문항 본문 중복");
    }

    #[test]
    fn loads_60_holdout_questions_12_categories_5_each() {
        if EVAL_HOLDOUT_QUESTIONS_JSON.is_none() {
            assert!(load_holdout_questions().unwrap().is_empty());
            return;
        }
        let holdout = load_holdout_questions().unwrap();
        assert_eq!(holdout.len(), 60);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for q in &holdout {
            *counts.entry(q.category.as_str()).or_default() += 1;
            assert_eq!(q.category, q.expected, "id={}", q.id);
            assert!(is_valid_code(&q.expected), "id={}", q.id);
            assert!(!q.prompt.trim().is_empty(), "id={}", q.id);
        }
        assert_eq!(counts.len(), 12, "{counts:?}");
        for (category, count) in &counts {
            assert_eq!(*count, 5, "category={category}");
        }
        let ids: HashSet<&str> = holdout.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids.len(), 60, "홀드아웃 문항 id 중복");
        let prompts: HashSet<&str> = holdout.iter().map(|q| q.prompt.as_str()).collect();
        assert_eq!(prompts.len(), 60, "홀드아웃 문항 본문 중복");
        // 본세트와 본문이 겹치면 별도 세트로서 의미가 없다.
        let main_prompts: HashSet<String> = load_questions()
            .unwrap()
            .into_iter()
            .map(|q| q.prompt)
            .collect();
        for q in &holdout {
            assert!(!main_prompts.contains(&q.prompt), "본세트와 중복: {}", q.id);
        }
        // 분야 구성은 본세트와 같아야 비교가 된다.
        let main_categories: HashSet<String> = load_questions()
            .unwrap()
            .into_iter()
            .map(|q| q.category)
            .collect();
        let holdout_categories: HashSet<&str> =
            holdout.iter().map(|q| q.category.as_str()).collect();
        assert_eq!(holdout_categories.len(), main_categories.len());
        for category in &holdout_categories {
            assert!(main_categories.contains(*category), "{category}");
        }
    }

    #[test]
    fn loads_60_holdout3_questions_12_categories_5_each() {
        // 구조만 검증한다. 문항 본문은 출력하지 않으며, 정확도
        // 하한도 강제하지 않는다(홀드아웃2 테스트와 동일 수준).
        if EVAL_HOLDOUT3_QUESTIONS_JSON.is_none() {
            assert!(load_holdout3_questions().unwrap().is_empty());
            return;
        }
        let holdout3 = load_holdout3_questions().unwrap();
        assert_eq!(holdout3.len(), 60);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for q in &holdout3 {
            *counts.entry(q.category.as_str()).or_default() += 1;
            assert_eq!(q.category, q.expected, "id={}", q.id);
            assert!(is_valid_code(&q.category), "id={}", q.id);
            assert!(is_valid_code(&q.expected), "id={}", q.id);
            assert!(!q.prompt.trim().is_empty(), "id={}", q.id);
        }
        assert_eq!(counts.len(), 12, "{counts:?}");
        for (category, count) in &counts {
            assert_eq!(*count, 5, "category={category}");
        }
        let ids: HashSet<&str> = holdout3.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids.len(), 60, "홀드아웃3 문항 id 중복");
        let prompts: HashSet<&str> = holdout3.iter().map(|q| q.prompt.as_str()).collect();
        assert_eq!(prompts.len(), 60, "홀드아웃3 문항 본문 중복");
    }

    #[test]
    fn loads_60_holdout4_questions_12_categories_5_each() {
        // 개발셋 강등 세트. 구조만 검증한다. 문항 본문은 출력하지
        // 않으며, 정확도 하한도 강제하지 않는다. 파일이 없으면
        // 빈 목록이어야 한다.
        if EVAL_HOLDOUT4_QUESTIONS_JSON.is_none() {
            assert!(load_holdout4_questions().unwrap().is_empty());
            return;
        }
        let holdout4 = load_holdout4_questions().unwrap();
        assert_eq!(holdout4.len(), 60);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for q in &holdout4 {
            *counts.entry(q.category.as_str()).or_default() += 1;
            assert_eq!(q.category, q.expected, "id={}", q.id);
            assert!(is_valid_code(&q.category), "id={}", q.id);
            assert!(is_valid_code(&q.expected), "id={}", q.id);
            assert!(!q.prompt.trim().is_empty(), "id={}", q.id);
        }
        assert_eq!(counts.len(), 12, "{counts:?}");
        for (category, count) in &counts {
            assert_eq!(*count, 5, "category={category}");
        }
        let ids: HashSet<&str> = holdout4.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids.len(), 60, "홀드아웃4 문항 id 중복");
        let prompts: HashSet<&str> = holdout4.iter().map(|q| q.prompt.as_str()).collect();
        assert_eq!(prompts.len(), 60, "홀드아웃4 문항 본문 중복");
    }

    #[test]
    fn loads_60_holdout5_questions_12_categories_5_each() {
        // 개발셋 강등 세트. 구조만 검증한다. 문항 본문은 출력하지
        // 않으며, 정확도 하한도 강제하지 않는다(미달이면 미달로
        // 표시하는 것이 목적). 파일이 아직 없으면 빈 목록이어야 한다.
        if EVAL_HOLDOUT5_QUESTIONS_JSON.is_none() {
            assert!(load_holdout5_questions().unwrap().is_empty());
            return;
        }
        let holdout5 = load_holdout5_questions().unwrap();
        assert_eq!(holdout5.len(), 60);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for q in &holdout5 {
            *counts.entry(q.category.as_str()).or_default() += 1;
            assert_eq!(q.category, q.expected, "id={}", q.id);
            assert!(is_valid_code(&q.category), "id={}", q.id);
            assert!(is_valid_code(&q.expected), "id={}", q.id);
            assert!(!q.prompt.trim().is_empty(), "id={}", q.id);
        }
        assert_eq!(counts.len(), 12, "{counts:?}");
        for (category, count) in &counts {
            assert_eq!(*count, 5, "category={category}");
        }
        let ids: HashSet<&str> = holdout5.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids.len(), 60, "홀드아웃5 문항 id 중복");
        let prompts: HashSet<&str> = holdout5.iter().map(|q| q.prompt.as_str()).collect();
        assert_eq!(prompts.len(), 60, "홀드아웃5 문항 본문 중복");
    }

    #[test]
    fn loads_60_holdout6_questions_12_categories_5_each() {
        if EVAL_HOLDOUT6_QUESTIONS_JSON.is_none() {
            assert!(load_holdout6_questions().unwrap().is_empty());
            return;
        }
        let holdout6 = load_holdout6_questions().unwrap();
        assert_eq!(holdout6.len(), 60);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for q in &holdout6 {
            *counts.entry(q.category.as_str()).or_default() += 1;
            assert_eq!(q.category, q.expected, "id={}", q.id);
            assert!(is_valid_code(&q.category), "id={}", q.id);
            assert!(!q.prompt.trim().is_empty(), "id={}", q.id);
        }
        assert_eq!(counts.len(), 12, "{counts:?}");
        for (category, count) in &counts {
            assert_eq!(*count, 5, "category={category}");
        }
        let ids: HashSet<&str> = holdout6.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids.len(), 60, "홀드아웃6 문항 id 중복");
        let prompts: HashSet<&str> = holdout6.iter().map(|q| q.prompt.as_str()).collect();
        assert_eq!(prompts.len(), 60, "홀드아웃6 문항 본문 중복");
    }

    #[test]
    fn loads_60_holdout7_questions_12_categories_5_each() {
        if EVAL_HOLDOUT7_QUESTIONS_JSON.is_none() {
            assert!(load_holdout7_questions().unwrap().is_empty());
            return;
        }
        let holdout7 = load_holdout7_questions().unwrap();
        assert_eq!(holdout7.len(), 60);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for q in &holdout7 {
            *counts.entry(q.category.as_str()).or_default() += 1;
            assert_eq!(q.category, q.expected, "id={}", q.id);
            assert!(is_valid_code(&q.category), "id={}", q.id);
            assert!(!q.prompt.trim().is_empty(), "id={}", q.id);
        }
        assert_eq!(counts.len(), 12, "{counts:?}");
        for (category, count) in &counts {
            assert_eq!(*count, 5, "category={category}");
        }
        let ids: HashSet<&str> = holdout7.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids.len(), 60, "홀드아웃7 문항 id 중복");
        let prompts: HashSet<&str> = holdout7.iter().map(|q| q.prompt.as_str()).collect();
        assert_eq!(prompts.len(), 60, "홀드아웃7 문항 본문 중복");
    }

    #[test]
    fn eval_sets_metadata_is_consistent() {
        // 목록화 표 자체의 무결성: 이름·파일 중복 없음. 판정(FinalGate)
        // 세트는 없을 수 있고(현재 홀드아웃9까지 전부 강등), 있으면
        // 정확히 하나이며 마지막이고 동결 기록이 있어야 한다.
        let names: HashSet<&str> = EVAL_SETS.iter().map(|set| set.name).collect();
        assert_eq!(names.len(), EVAL_SETS.len(), "세트 이름 중복");
        let files: HashSet<&str> = EVAL_SETS
            .iter()
            .flat_map(|set| set.question_files.iter().copied())
            .collect();
        assert_eq!(
            files.len(),
            EVAL_SETS
                .iter()
                .map(|set| set.question_files.len())
                .sum::<usize>(),
            "문항 파일 중복"
        );
        for set in EVAL_SETS {
            assert!(!set.question_files.is_empty(), "{}", set.name);
        }
        let gates: Vec<&EvalSet> = EVAL_SETS
            .iter()
            .filter(|set| set.role == EvalSetRole::FinalGate)
            .collect();
        assert!(
            gates.len() <= 1,
            "판정 세트는 최대 하나여야 한다(없음 허용): {}",
            gates.len()
        );
        if let Some(gate) = gates.first() {
            assert_eq!(gate.name, EVAL_SETS.last().unwrap().name);
            assert!(gate.frozen_at.is_some(), "판정 세트는 동결 기록 필수");
        }
        // 홀드아웃9·10은 측정 뒤 강등됐고 판정 세트는 홀드아웃11이다.
        assert_eq!(eval_set("holdout9").role, EvalSetRole::Development);
        assert_eq!(eval_set("holdout10").role, EvalSetRole::Development);
        assert_eq!(gates.len(), 1);
        assert_eq!(gates[0].name, "holdout11");
        // 문항 내장 여부는 본세트 파일 포함 여부와 같아야 한다.
        // 공개본(문항 제외)에서는 둘 다 거짓/None이고 전 세트
        // 수치는 0이다.
        assert_eq!(EVAL_QUESTIONS_INCLUDED, EVAL_QUESTIONS_JSON.is_some());
    }

    #[test]
    fn mirror_top1_matches_classify_for_all_questions() {
        // 미러 채점이 classify와 어긋나면 Top3 실측을 믿을 수 없다.
        for q in load_questions().unwrap() {
            let ranked = ranked_codes(&q.prompt);
            assert_eq!(
                ranked.first().map(String::as_str),
                Some(classify(&q.prompt).code.as_str()),
                "id={} prompt={}",
                q.id,
                q.prompt
            );
        }
    }

    #[test]
    fn run_eval_numbers_are_consistent() {
        // 공개본(문항 제외): 전 세트 수치 0이어야 한다.
        if EVAL_QUESTIONS_JSON.is_none() {
            let report = run_eval();
            assert_eq!(report.total, 0);
            assert_eq!(report.sets.len(), EVAL_SETS.len());
            assert!(report.sets.iter().all(|set| set.total == 0));
            return;
        }
        let report = run_eval();
        assert_eq!(report.version, EVAL_VERSION);
        assert_eq!(report.total, 120);
        assert!(report.top1 <= report.top3, "{report:?}");
        assert!(report.top3 <= report.total, "{report:?}");
        assert!((0.0..=100.0).contains(&report.top1_percent));
        assert!((0.0..=100.0).contains(&report.top3_percent));
        assert_eq!(report.by_category.len(), 12);
        assert_eq!(
            report.by_category.iter().map(|s| s.total).sum::<usize>(),
            report.total
        );
        assert_eq!(
            report.by_category.iter().map(|s| s.top1).sum::<usize>(),
            report.top1
        );
        assert_eq!(
            report.by_category.iter().map(|s| s.top3).sum::<usize>(),
            report.top3
        );
        for stat in &report.by_category {
            assert_eq!(stat.total, 10, "{}", stat.category);
            assert!(stat.top1 <= stat.top3 && stat.top3 <= stat.total);
            assert_eq!(stat.label, label_of(&stat.category));
        }
        assert_eq!(report.failures.len(), report.total - report.top1);
        for failure in &report.failures {
            assert_ne!(failure.expected, failure.got, "{}", failure.id);
            assert_eq!(
                failure.top3_candidates.first().map(String::as_str),
                Some(failure.got.as_str()),
                "{}",
                failure.id
            );
            assert!(failure.top3_candidates.len() <= 3);
        }
        // 기존 홀드아웃(개발셋 강등) 수치도 같은 기준으로 일관돼야 한다.
        assert_eq!(report.holdout_total, 60);
        assert!(report.holdout_top1 <= report.holdout_top3, "{report:?}");
        assert!(report.holdout_top3 <= report.holdout_total, "{report:?}");
        assert_eq!(
            report.holdout_top1_percent,
            percent(report.holdout_top1, report.holdout_total)
        );
        assert_eq!(
            report.holdout_top3_percent,
            percent(report.holdout_top3, report.holdout_total)
        );
        // 홀드아웃2(개발셋 강등) 수치도 같은 기준으로 일관돼야 한다.
        // 정확도 하한은 강제하지 않는다(미달이면 미달로 표시하는 것이 목적).
        assert_eq!(report.holdout2_total, 60);
        assert!(report.holdout2_top1 <= report.holdout2_top3, "{report:?}");
        assert!(report.holdout2_top3 <= report.holdout2_total, "{report:?}");
        assert_eq!(
            report.holdout2_top1_percent,
            percent(report.holdout2_top1, report.holdout2_total)
        );
        assert_eq!(
            report.holdout2_top3_percent,
            percent(report.holdout2_top3, report.holdout2_total)
        );
        // 홀드아웃3(개발셋 강등)은 파일이 없으면 0, 있으면 같은
        // 기준으로 일관돼야 한다(top3_percent 포함).
        if EVAL_HOLDOUT3_QUESTIONS_JSON.is_none() {
            assert_eq!(report.holdout3_total, 0);
            assert_eq!(report.holdout3_top1_percent, 0.0);
            assert_eq!(report.holdout3_top3_percent, 0.0);
        } else {
            assert!(report.holdout3_total > 0);
            assert!(report.holdout3_top1 <= report.holdout3_top3, "{report:?}");
            assert!(report.holdout3_top3 <= report.holdout3_total, "{report:?}");
            assert_eq!(
                report.holdout3_top1_percent,
                percent(report.holdout3_top1, report.holdout3_total)
            );
            assert_eq!(
                report.holdout3_top3_percent,
                percent(report.holdout3_top3, report.holdout3_total)
            );
        }
        // 홀드아웃4(개발셋 강등)는 파일이 없으면 0, 있으면 같은
        // 기준으로 일관돼야 한다(top3_percent 포함).
        if EVAL_HOLDOUT4_QUESTIONS_JSON.is_none() {
            assert_eq!(report.holdout4_total, 0);
            assert_eq!(report.holdout4_top1, 0);
            assert_eq!(report.holdout4_top3, 0);
            assert_eq!(report.holdout4_top1_percent, 0.0);
            assert_eq!(report.holdout4_top3_percent, 0.0);
        } else {
            assert!(report.holdout4_total > 0);
            assert!(report.holdout4_top1 <= report.holdout4_top3, "{report:?}");
            assert!(report.holdout4_top3 <= report.holdout4_total, "{report:?}");
            assert_eq!(
                report.holdout4_top1_percent,
                percent(report.holdout4_top1, report.holdout4_total)
            );
            assert_eq!(
                report.holdout4_top3_percent,
                percent(report.holdout4_top3, report.holdout4_total)
            );
        }
        // 홀드아웃5(개발셋 강등)는 파일이 없으면 0,
        // 있으면 같은 기준으로 일관돼야 한다(top3_percent 포함).
        if EVAL_HOLDOUT5_QUESTIONS_JSON.is_none() {
            assert_eq!(report.holdout5_total, 0);
            assert_eq!(report.holdout5_top1, 0);
            assert_eq!(report.holdout5_top3, 0);
            assert_eq!(report.holdout5_top1_percent, 0.0);
            assert_eq!(report.holdout5_top3_percent, 0.0);
        } else {
            assert!(report.holdout5_total > 0);
            assert!(report.holdout5_top1 <= report.holdout5_top3, "{report:?}");
            assert!(report.holdout5_top3 <= report.holdout5_total, "{report:?}");
            assert_eq!(
                report.holdout5_top1_percent,
                percent(report.holdout5_top1, report.holdout5_total)
            );
            assert_eq!(
                report.holdout5_top3_percent,
                percent(report.holdout5_top3, report.holdout5_total)
            );
        }
        if EVAL_HOLDOUT6_QUESTIONS_JSON.is_none() {
            assert_eq!(report.holdout6_total, 0);
        } else {
            assert_eq!(report.holdout6_total, 60);
            assert!(report.holdout6_top1 <= report.holdout6_top3, "{report:?}");
            assert_eq!(
                report.holdout6_top1_percent,
                percent(report.holdout6_top1, report.holdout6_total)
            );
            assert_eq!(
                report.holdout6_top3_percent,
                percent(report.holdout6_top3, report.holdout6_total)
            );
        }
        // 홀드아웃7(개발셋 강등)은 파일이 없으면 0.
        // 정확도 하한은 강제하지 않는다(미달이면 미달로 표시).
        if EVAL_HOLDOUT7_QUESTIONS_JSON.is_none() {
            assert_eq!(report.holdout7_total, 0);
            assert_eq!(report.holdout7_top1, 0);
            assert_eq!(report.holdout7_top3, 0);
            assert_eq!(report.holdout7_top1_percent, 0.0);
            assert_eq!(report.holdout7_top3_percent, 0.0);
        } else {
            assert_eq!(report.holdout7_total, 60);
            assert!(report.holdout7_top1 <= report.holdout7_top3, "{report:?}");
            assert_eq!(
                report.holdout7_top1_percent,
                percent(report.holdout7_top1, report.holdout7_total)
            );
            assert_eq!(
                report.holdout7_top3_percent,
                percent(report.holdout7_top3, report.holdout7_total)
            );
        }
        // 결과 배열(sets)은 표 순서 그대로이고 기존 필드와 같은
        // 수치여야 한다(하위호환 병행).
        assert_eq!(report.sets.len(), EVAL_SETS.len());
        for (result, set) in report.sets.iter().zip(EVAL_SETS.iter()) {
            assert_eq!(result.name, set.name);
            assert_eq!(result.role, set.role);
            assert_eq!(result.frozen_at.as_deref(), set.frozen_at);
            assert_eq!(result.question_files.len(), set.question_files.len());
            assert!(result.top1 <= result.top3 && result.top3 <= result.total);
            assert_eq!(result.top1_percent, percent(result.top1, result.total));
            assert_eq!(result.top3_percent, percent(result.top3, result.total));
        }
        assert_eq!(report.sets[0].total, report.total);
        assert_eq!(report.sets[0].top1, report.top1);
        let last = report.sets.last().unwrap();
        // 홀드아웃11은 최종 판정 세트다(블라인드 96문항 중 게이트
        // 통과 79문항, 합격선 Top1>=90%·Top3>=97% 통과 실측).
        assert_eq!(last.name, "holdout11");
        assert_eq!(last.role, EvalSetRole::FinalGate);
        assert_eq!(last.total, 79);
        assert_eq!(last.top1, 76);
        assert_eq!(last.top3, 77);
        // 직렬화 형태(코디네이터 IPC 연결용) 확인.
        let json = serde_json::to_value(&report).unwrap();
        for key in [
            "version",
            "total",
            "top1",
            "top3",
            "top1_percent",
            "top3_percent",
            "by_category",
            "failures",
            "holdout_total",
            "holdout_top1",
            "holdout_top3",
            "holdout_top1_percent",
            "holdout_top3_percent",
            "holdout2_total",
            "holdout2_top1",
            "holdout2_top3",
            "holdout2_top1_percent",
            "holdout2_top3_percent",
            "holdout3_total",
            "holdout3_top1",
            "holdout3_top3",
            "holdout3_top1_percent",
            "holdout3_top3_percent",
            "holdout4_total",
            "holdout4_top1",
            "holdout4_top3",
            "holdout4_top1_percent",
            "holdout4_top3_percent",
            "holdout5_total",
            "holdout5_top1",
            "holdout5_top3",
            "holdout5_top1_percent",
            "holdout5_top3_percent",
            "holdout6_total",
            "holdout6_top1",
            "holdout6_top3",
            "holdout6_top1_percent",
            "holdout6_top3_percent",
            "holdout7_total",
            "holdout7_top1",
            "holdout7_top3",
            "holdout7_top1_percent",
            "holdout7_top3_percent",
            "holdout8_total",
            "holdout8_top1",
            "holdout8_top3",
            "holdout8_top1_percent",
            "holdout8_top3_percent",
            "holdout9_total",
            "holdout9_top1",
            "holdout9_top3",
            "holdout9_top1_percent",
            "holdout9_top3_percent",
            "sets",
        ] {
            assert!(json.get(key).is_some(), "누락 키 {key}");
        }
    }

    #[test]
    fn holdout_mirror_top1_matches_classify() {
        for q in load_holdout_questions().unwrap() {
            let ranked = ranked_codes(&q.prompt);
            assert_eq!(
                ranked.first().map(String::as_str),
                Some(classify(&q.prompt).code.as_str()),
                "id={} prompt={}",
                q.id,
                q.prompt
            );
        }
    }

    #[test]
    fn ranked_codes_fallback_and_order() {
        assert_eq!(ranked_codes("안녕, 오늘 기분 어때?"), vec!["general"]);
        let ranked = ranked_codes("블로그 시작하려는데 단계별 계획 세워줘");
        assert_eq!(ranked.first().map(String::as_str), Some("plan:multi"));
        assert!(ranked.iter().any(|c| c == "writing:blog"), "{ranked:?}");
    }

    #[test]
    fn display_scores_never_round_positive_signal_to_zero() {
        // 양수 결합 점수가 표시점수 0으로 반올림된 후보는 최소 1로
        // 올려, 신호 없음(폴백 0점)과 구분한다. 순서·구성은 불변.
        assert_eq!(
            normalize_display_scores(vec![
                ("writing:blog".to_string(), 0),
                ("plan:multi".to_string(), 5),
            ]),
            vec![
                ("writing:blog".to_string(), 1),
                ("plan:multi".to_string(), 5)
            ]
        );
        // 폴백 단독 general 0점은 그대로 둔다.
        assert_eq!(
            normalize_display_scores(vec![("general".to_string(), 0)]),
            vec![("general".to_string(), 0)]
        );
        assert_eq!(
            ranked_with_display_scores("안녕, 오늘 기분 어때?"),
            vec![("general".to_string(), 0)]
        );
    }

    /// 결합 파라미터 격자 탐색(수동 실행 전용):
    /// `cargo test tune_grid -- --ignored --nocapture`
    /// 개발셋(개발 120 + 홀드아웃1~4 강등셋 240문항)만 쓴다.
    /// 홀드아웃5는 탐색에 넣지 않고 동결 뒤 참고 수치로만 본다.
    #[test]
    #[ignore]
    fn tune_grid_prints_best_params() {
        use crate::classify::{ranked_codes_from_signals, signals, CombineParams};
        let mut questions = load_questions().unwrap();
        questions.extend(load_holdout_questions().unwrap());
        questions.extend(load_holdout2_questions().unwrap());
        questions.extend(load_holdout3_questions().unwrap());
        questions.extend(load_holdout4_questions().unwrap());
        eprintln!("TUNE 개발셋 {}문항 신호 계산 중", questions.len());
        let cached: Vec<_> = questions
            .iter()
            .map(|q| (q.expected.clone(), signals(&q.prompt)))
            .collect();
        let mut results: Vec<(usize, usize, CombineParams)> = Vec::new();
        for proto_weight in [0.0, 0.6, 1.2, 1.6, 2.2] {
            for embed_weight in [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0] {
                for unlock_margin in [0.0, 0.02, 0.03, 0.05, 0.08] {
                    for min_embed_cosine in [0.30] {
                        let params = CombineParams {
                            proto_weight,
                            embed_weight,
                            unlock_margin,
                            min_embed_cosine,
                        };
                        let (mut top1, mut top3) = (0usize, 0usize);
                        for (expected, sig) in &cached {
                            let ranked = ranked_codes_from_signals(sig, &params);
                            if ranked.first() == Some(expected) {
                                top1 += 1;
                            }
                            if ranked.iter().take(3).any(|c| c == expected) {
                                top3 += 1;
                            }
                        }
                        results.push((top1, top3, params));
                    }
                }
            }
        }
        results.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        for (top1, top3, params) in results.iter().take(20) {
            eprintln!(
                "TUNE top1={top1}/{} top3={top3}/{} proto={} embed={} unlock={} min_embed={}",
                cached.len(),
                cached.len(),
                params.proto_weight,
                params.embed_weight,
                params.unlock_margin,
                params.min_embed_cosine
            );
        }
        // 기존 0.4.0 파라미터 기준선도 함께 출력한다.
        let base = CombineParams {
            proto_weight: 2.2,
            embed_weight: 0.5,
            unlock_margin: 0.10,
            min_embed_cosine: 0.25,
        };
        let (mut top1, mut top3) = (0usize, 0usize);
        for (expected, sig) in &cached {
            let ranked = ranked_codes_from_signals(sig, &base);
            if ranked.first() == Some(expected) {
                top1 += 1;
            }
            if ranked.iter().take(3).any(|c| c == expected) {
                top3 += 1;
            }
        }
        eprintln!(
            "TUNE_BASE top1={top1}/{} top3={top3}/{}",
            cached.len(),
            cached.len()
        );
    }

    /// 새 홀드아웃 유사도 게이트 재기준용 분포 실측(수동 전용):
    /// 개발셋 문항끼리 최대 코사인 분포. 0.4.0 정적 임베딩 기준
    /// 게이트 0.5가 0.5.0 트랜스포머에서도 유효한지 확인한다.
    #[test]
    #[ignore]
    fn gate_diag_prints_cosine_distribution() {
        let mut questions = load_questions().unwrap();
        questions.extend(load_holdout_questions().unwrap());
        questions.extend(load_holdout2_questions().unwrap());
        questions.extend(load_holdout3_questions().unwrap());
        questions.extend(load_holdout4_questions().unwrap());
        questions.extend(load_holdout5_questions().unwrap());
        let vectors: Vec<Vec<f32>> = questions
            .iter()
            .map(|q| crate::embed::embed(&q.prompt).expect("임베딩"))
            .collect();
        let mut maxes: Vec<f64> = Vec::new();
        for (i, a) in vectors.iter().enumerate() {
            let mut best = f64::NEG_INFINITY;
            for (j, b) in vectors.iter().enumerate() {
                if i == j {
                    continue;
                }
                let sim: f64 = a
                    .iter()
                    .zip(b.iter())
                    .map(|(x, y)| *x as f64 * *y as f64)
                    .sum();
                best = best.max(sim);
            }
            maxes.push(best);
        }
        maxes.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let pct = |p: f64| maxes[((maxes.len() as f64 - 1.0) * p) as usize];
        eprintln!(
            "GATE n={} min={:.3} p10={:.3} p25={:.3} median={:.3} p75={:.3} p90={:.3} max={:.3} below0.5={}",
            maxes.len(), maxes[0], pct(0.10), pct(0.25), pct(0.50), pct(0.75), pct(0.90),
            maxes[maxes.len() - 1],
            maxes.iter().filter(|m| **m < 0.5).count()
        );
    }

    /// 실측 수치 출력용: `cargo test eval_report -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn eval_report_prints_measured_numbers() {
        let report = run_eval();
        eprintln!(
            "EVAL {} total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.version,
            report.total,
            report.top1,
            report.top1_percent,
            report.top3,
            report.top3_percent
        );
        for stat in &report.by_category {
            eprintln!(
                "EVAL_CATEGORY {} {} total={} top1={} top3={}",
                stat.category, stat.label, stat.total, stat.top1, stat.top3
            );
        }
        for failure in &report.failures {
            eprintln!(
                "EVAL_FAILURE {} expected={} got={} top3={:?}",
                failure.id, failure.expected, failure.got, failure.top3_candidates
            );
        }
        eprintln!(
            "EVAL_HOLDOUT total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout_total,
            report.holdout_top1,
            report.holdout_top1_percent,
            report.holdout_top3,
            report.holdout_top3_percent
        );
        eprintln!(
            "EVAL_HOLDOUT2 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout2_total,
            report.holdout2_top1,
            report.holdout2_top1_percent,
            report.holdout2_top3,
            report.holdout2_top3_percent
        );
        eprintln!(
            "EVAL_HOLDOUT3 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout3_total,
            report.holdout3_top1,
            report.holdout3_top1_percent,
            report.holdout3_top3,
            report.holdout3_top3_percent
        );
        eprintln!(
            "EVAL_HOLDOUT4 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout4_total,
            report.holdout4_top1,
            report.holdout4_top1_percent,
            report.holdout4_top3,
            report.holdout4_top3_percent
        );
        eprintln!(
            "EVAL_HOLDOUT5 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout5_total,
            report.holdout5_top1,
            report.holdout5_top1_percent,
            report.holdout5_top3,
            report.holdout5_top3_percent
        );
        // 홀드아웃5 오답 분야 분포(집계만, 문항 본문 출력 없음).
        // 측정 결과를 분류기 튜닝에 쓰지 않는다.
        if let Ok(holdout5) = load_holdout5_questions() {
            if !holdout5.is_empty() {
                let h5 = run_eval_on(&holdout5);
                for stat in &h5.by_category {
                    eprintln!(
                        "EVAL_HOLDOUT5_CATEGORY {} {} total={} top1={} top3={}",
                        stat.category, stat.label, stat.total, stat.top1, stat.top3
                    );
                }
                for failure in &h5.failures {
                    eprintln!(
                        "EVAL_HOLDOUT5_FAILURE {} expected={} got={} top3={:?}",
                        failure.id, failure.expected, failure.got, failure.top3_candidates
                    );
                }
            }
        }
        eprintln!(
            "EVAL_HOLDOUT6 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout6_total,
            report.holdout6_top1,
            report.holdout6_top1_percent,
            report.holdout6_top3,
            report.holdout6_top3_percent
        );
        if let Ok(holdout6) = load_holdout6_questions() {
            if !holdout6.is_empty() {
                let h6 = run_eval_on(&holdout6);
                for stat in &h6.by_category {
                    eprintln!(
                        "EVAL_HOLDOUT6_CATEGORY {} {} total={} top1={} top3={}",
                        stat.category, stat.label, stat.total, stat.top1, stat.top3
                    );
                }
                for failure in &h6.failures {
                    eprintln!(
                        "EVAL_HOLDOUT6_FAILURE {} expected={} got={} top3={:?}",
                        failure.id, failure.expected, failure.got, failure.top3_candidates
                    );
                }
            }
        }
        eprintln!(
            "EVAL_HOLDOUT7 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout7_total,
            report.holdout7_top1,
            report.holdout7_top1_percent,
            report.holdout7_top3,
            report.holdout7_top3_percent
        );
        if let Ok(holdout7) = load_holdout7_questions() {
            if !holdout7.is_empty() {
                let h7 = run_eval_on(&holdout7);
                for stat in &h7.by_category {
                    eprintln!(
                        "EVAL_HOLDOUT7_CATEGORY {} {} total={} top1={} top3={}",
                        stat.category, stat.label, stat.total, stat.top1, stat.top3
                    );
                }
                for failure in &h7.failures {
                    eprintln!(
                        "EVAL_HOLDOUT7_FAILURE {} expected={} got={} top3={:?}",
                        failure.id, failure.expected, failure.got, failure.top3_candidates
                    );
                }
            }
        }
        eprintln!(
            "EVAL_HOLDOUT8 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout8_total,
            report.holdout8_top1,
            report.holdout8_top1_percent,
            report.holdout8_top3,
            report.holdout8_top3_percent
        );
        if let Ok(holdout8) = load_holdout8_questions() {
            if !holdout8.is_empty() {
                let h8 = run_eval_on(&holdout8);
                for stat in &h8.by_category {
                    eprintln!(
                        "EVAL_HOLDOUT8_CATEGORY {} {} total={} top1={} top3={}",
                        stat.category, stat.label, stat.total, stat.top1, stat.top3
                    );
                }
                for failure in &h8.failures {
                    eprintln!(
                        "EVAL_HOLDOUT8_FAILURE {} expected={} got={} top3={:?}",
                        failure.id, failure.expected, failure.got, failure.top3_candidates
                    );
                }
            }
        }
        eprintln!(
            "EVAL_HOLDOUT9 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.holdout9_total,
            report.holdout9_top1,
            report.holdout9_top1_percent,
            report.holdout9_top3,
            report.holdout9_top3_percent
        );
        // 홀드아웃9 오답 문항별 출력(0.6.0): 합계만으로는 오답 근거를
        // 남길 수 없어 문항 id·정답·판정·상위 후보를 그대로 찍는다.
        if let Ok(holdout9) = load_holdout9_questions() {
            if !holdout9.is_empty() {
                let h9 = run_eval_on(&holdout9);
                for stat in &h9.by_category {
                    eprintln!(
                        "EVAL_HOLDOUT9_CATEGORY {} {} total={} top1={} top3={}",
                        stat.category, stat.label, stat.total, stat.top1, stat.top3
                    );
                }
                for failure in &h9.failures {
                    eprintln!(
                        "EVAL_HOLDOUT9_FAILURE {} expected={} got={} top3={:?}",
                        failure.id, failure.expected, failure.got, failure.top3_candidates
                    );
                }
            }
        }
    }

    /// 홀드아웃9 오답만 문항별로 출력하는 하네스(0.6.0).
    /// `cargo test holdout9_failures -- --ignored --nocapture`
    /// 홀드아웃9는 재학습에 포함돼 개발셋으로 강등됐으므로 이 출력은
    /// 오답 근거 기록용 참고값이며 합격 판정이 아니다.
    #[test]
    #[ignore]
    fn holdout9_failures_print_per_question() {
        let questions = load_holdout9_questions().unwrap();
        assert_eq!(questions.len(), 86);
        let report = run_eval_on(&questions);
        eprintln!(
            "EVAL_HOLDOUT9 total={} top1={} ({:.1}%) top3={} ({:.1}%) failures={}",
            report.total,
            report.top1,
            report.top1_percent,
            report.top3,
            report.top3_percent,
            report.failures.len()
        );
        for failure in &report.failures {
            eprintln!(
                "EVAL_HOLDOUT9_FAILURE {} expected={} got={} top3={:?}",
                failure.id, failure.expected, failure.got, failure.top3_candidates
            );
        }
        assert_eq!(report.failures.len(), report.total - report.top1);
    }

    /// 홀드아웃11 오답만 문항별로 출력하는 하네스(0.6.1 독립검토
    /// 수정). 게이트 민감도(전체 참조에서 0.5 이상 문항 제외 시
    /// 합격선 유지 여부) 기록의 근거로 쓴다. 문항 본문은 찍지 않는다.
    /// `cargo test holdout11_failures -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn holdout11_failures_print_per_question() {
        let questions = load_set_questions(eval_set("holdout11")).unwrap();
        assert_eq!(questions.len(), 79);
        let report = run_eval_on(&questions);
        eprintln!(
            "EVAL_HOLDOUT11 total={} top1={} ({:.1}%) top3={} ({:.1}%) failures={}",
            report.total,
            report.top1,
            report.top1_percent,
            report.top3,
            report.top3_percent,
            report.failures.len()
        );
        for failure in &report.failures {
            eprintln!(
                "EVAL_HOLDOUT11_FAILURE {} expected={} got={} top3={:?}",
                failure.id, failure.expected, failure.got, failure.top3_candidates
            );
        }
        assert_eq!(report.failures.len(), report.total - report.top1);
    }

    /// 홀드아웃2(60문항) 측정 출력. 0.3.1 측정 뒤 개발셋으로
    /// 강등됐으므로 참고값이다. 정확도 하한을 강제하지 않는다:
    /// `cargo test holdout2 -- --nocapture`
    #[test]
    fn holdout2_eval_prints_measured_numbers() {
        if EVAL_HOLDOUT2_QUESTIONS_JSON.is_none() {
            assert!(load_holdout2_questions().unwrap().is_empty());
            return;
        }
        let questions = load_holdout2_questions().unwrap();
        assert_eq!(questions.len(), 60);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for q in &questions {
            *counts.entry(q.category.as_str()).or_default() += 1;
            assert_eq!(q.category, q.expected, "id={}", q.id);
            assert!(is_valid_code(&q.expected), "id={}", q.id);
            assert!(!q.prompt.trim().is_empty(), "id={}", q.id);
        }
        assert_eq!(counts.len(), 12, "{counts:?}");
        for (category, count) in &counts {
            assert_eq!(*count, 5, "category={category}");
        }
        let ids: HashSet<&str> = questions.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids.len(), 60, "holdout2 문항 id 중복");
        let prompts: HashSet<&str> = questions.iter().map(|q| q.prompt.as_str()).collect();
        assert_eq!(prompts.len(), 60, "holdout2 문항 본문 중복");

        let report = run_eval_on(&questions);
        assert_eq!(report.total, 60);
        assert!(report.top1 <= report.top3 && report.top3 <= report.total);
        eprintln!(
            "EVAL_HOLDOUT2 total={} top1={} ({:.1}%) top3={} ({:.1}%)",
            report.total, report.top1, report.top1_percent, report.top3, report.top3_percent
        );
        for stat in &report.by_category {
            eprintln!(
                "EVAL_HOLDOUT2_CATEGORY {} {} total={} top1={} top3={}",
                stat.category, stat.label, stat.total, stat.top1, stat.top3
            );
        }
        // 혼동 쌍(기대→예측) 집계. 문항 원문은 출력하지 않는다.
        let mut confusions: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for failure in &report.failures {
            *confusions
                .entry((failure.expected.as_str(), failure.got.as_str()))
                .or_default() += 1;
        }
        for ((expected, got), count) in &confusions {
            eprintln!("EVAL_HOLDOUT2_CONFUSION {expected} -> {got} count={count}");
        }
    }
}

#[cfg(test)]
mod holdout8_measure {
    #[test]
    #[ignore]
    fn measure_holdout8() {
        let r = super::run_eval();
        for set in &r.sets {
            println!("EVAL_SET {} total={} top1={} top3={} top1%={:.1} top3%={:.1}", set.name, set.total, set.top1, set.top3, set.top1_percent, set.top3_percent);
        }
        println!("HOLDOUT9 total={} top1={} top3={} top1%={:.1} top3%={:.1} HOLDOUT8 total={} top1={} top3={} top1%={:.1} top3%={:.1} HOLDOUT7 top1={}/{} top3={}/{}",
            r.holdout9_total, r.holdout9_top1, r.holdout9_top3,
            r.holdout9_top1_percent, r.holdout9_top3_percent,
            r.holdout8_total, r.holdout8_top1, r.holdout8_top3,
            r.holdout8_top1_percent, r.holdout8_top3_percent,
            r.holdout7_top1, r.holdout7_total, r.holdout7_top3, r.holdout7_total);
    }
}
