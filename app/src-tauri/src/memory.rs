//! 로컬 메모리(3단계): 사용자 수정 학습 + 분야 선호 + 온보딩 상태.
//!
//! 저장하는 것은 분야 코드 쌍·횟수·가중치·온보딩 단계뿐이다.
//! **프롬프트 본문은 절대 저장하지 않는다**(corrections에 본문 컬럼 자체가 없다).
//! 삭제는 항목 단위(`memory_delete`)와 전체(`memory_clear`)를 모두 제공한다.
//!
//! ## 선호 가중치의 성분 분리
//! 표시 가중치(`preferences.weight`)는 수동 성분(`preference_manual`)과 학습
//! 성분(`corrections`에서 유도: 바꾼 분야 +1.0/회, 원래 분야 -0.5/회)의 합을
//! ±`PREFERENCE_WEIGHT_LIMIT`로 자른 총합이다. 수정 기록을 지우면 학습 성분만
//! 사라지므로, 상한에 닿아 학습분이 반영되지 못했던 수동값도 그대로 남는다.
//! `preference_manual`이 없는 옛 DB는 첫 메모리 접근 때 같은 트랜잭션 안에서
//! 한 번만 분리해 옮긴다(표시 총합은 이전 전과 같게 유지).
//!
//! ## 사용자 수정 학습 적용 지점(코디네이터 연결용)
//! 1. 사용자가 판정 분야를 직접 바꿔 **실제로 전송에 성공했을 때만**
//!    `memory_correct_once(db, 원래코드, 바꾼코드, once_key)`를 한 번 호출한다
//!    (AR2+BW2). 선택 칸만 바꾸거나 토글을 반복해서는 기록하지 않으며,
//!    같은 전송의 `once_key` 재호출은 멱등이라 count가 다시 쌓이지 않는다.
//!    같은 쌍이 서로 다른 전송에서 반복되면 count가 쌓이고, preferences
//!    가중치도 함께 움직인다(바꾼 분야 +1.0, 원래 분야 -0.5).
//! 2. 후보 목록(코드, 점수)이 있는 경로에서는 `rerank_candidates`로
//!    `score_adjustment`를 더해 순서를 다시 매긴다. 다만 현재 전송 경로는
//!    이 함수를 호출하지 않으므로, preferences 가중치는 판정·업체 순서에
//!    직접 적용되지 않는 기록용 수치다(화면도 그렇게 고지한다).
//! 3. 후보 없이 최종 코드 하나만 있는 경로에서는 `adjusted_code`를 쓴다.
//!    본문을 저장하지 않아 수정이 어떤 문맥이었는지 알 수 없으므로,
//!    같은 쌍 수정이 `AUTO_FLIP_THRESHOLD`(3회) 이상 쌓였을 때만 자동으로
//!    뒤집는다. 1~2회 수정으로 모든 판정을 뒤집으면 오학습이 된다.
//!    뒤집힌 경우에도 화면에는 원래 판정과 학습 적용 사실을 함께 보여줄 것
//!    (`AdjustedCode`가 원래 코드·이유를 담는다).

use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Serialize, Serializer};

/// 비유한값(NaN·±Inf)은 serde_json이 `null`로 내보내 프론트 number 타입과
/// 어긋나므로, 직렬화 시점에 0.0으로 대체한다(types.rs serialize_finite와
/// 같은 규칙, V2+BN2). 손상된 DB 가중치가 화면을 깨지 않게 하는 폴백이다.
fn serialize_finite<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_f64(if value.is_finite() { *value } else { 0.0 })
}

use crate::classify::{is_valid_code, label_of};
use crate::db::{now_iso, Db};
use crate::error::{internal, invalid, ApiResult};

/// 같은 (from,to) 수정이 이 횟수 이상 쌓이면 후보 없는 경로에서도 자동 반영한다.
pub const AUTO_FLIP_THRESHOLD: i64 = 3;
/// preferences 가중치 상한/하한(수동 설정·학습 누적 모두 이 범위 안으로 자른다).
pub const PREFERENCE_WEIGHT_LIMIT: f64 = 10.0;

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Onboarding {
    pub done: bool,
    pub step: i64,
    /// 마법사에서 고른 업체 id(AM2+BZ2). 중단 뒤 재실행 때 복원한다.
    /// 아직 고르지 않았으면 None이다.
    pub provider: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Correction {
    pub id: i64,
    pub from_code: String,
    pub to_code: String,
    pub from_label: String,
    pub to_label: String,
    pub count: i64,
    pub updated_at: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Preference {
    pub code: String,
    pub label: String,
    /// 표시 총합(수동+학습, ±상한으로 자른 값). 판정·순서에 직접 적용되지
    /// 않는 기록용 수치이며, 실제 자동 반영은 교정 3회 규칙이 담당한다.
    #[serde(serialize_with = "serialize_finite")]
    pub weight: f64,
    /// 수동 성분(`preference_manual`). 개별 해제 대상은 이 성분이다.
    #[serde(serialize_with = "serialize_finite")]
    pub manual_weight: f64,
    /// 교정 기록에서 유도되는 학습 성분. 교정 기록을 지우면 함께 사라진다.
    #[serde(serialize_with = "serialize_finite")]
    pub learned_weight: f64,
    pub updated_at: String,
}

/// 선호 가중치 개별 해제 결과(수동 성분만 지운다).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PreferenceDeleteResult {
    /// 지운 수동 성분 행 수(없었으면 0, 오류 아님).
    pub deleted: i64,
    pub code: String,
    /// 해제 뒤 남은 표시 총합(학습 성분만 남을 수 있다).
    #[serde(serialize_with = "serialize_finite")]
    pub weight: f64,
    #[serde(serialize_with = "serialize_finite")]
    pub manual_weight: f64,
    #[serde(serialize_with = "serialize_finite")]
    pub learned_weight: f64,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct MemoryView {
    pub corrections: Vec<Correction>,
    pub preferences: Vec<Preference>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct MemoryClearResult {
    pub deleted_corrections: i64,
    pub deleted_preferences: i64,
}

/// 학습이 최종 코드를 바꿨는지와 그 근거. 화면 표시용으로 원래 코드를 남긴다.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AdjustedCode {
    pub code: String,
    pub label: String,
    pub original_code: String,
    pub adjusted: bool,
    /// 예: "수정 학습 3회: 일반 대화 → 블로그 글". 미적용이면 빈 문자열.
    pub reason: String,
}

fn validate_code(code: &str, what: &str) -> ApiResult<()> {
    if is_valid_code(code) {
        Ok(())
    } else {
        // 허용목록 실패 오류에 입력 원문을 넣지 않는다(AU2).
        Err(invalid(format!("알 수 없는 분야 코드입니다({what}).")))
    }
}

fn clamp_weight(weight: f64) -> f64 {
    if !weight.is_finite() {
        return 0.0;
    }
    weight.clamp(-PREFERENCE_WEIGHT_LIMIT, PREFERENCE_WEIGHT_LIMIT)
}

/// 저장값 타입 손상 정규화(DU2, 온보딩과 같은 원칙): SQLite는 컬럼
/// 타입과 다른 값(TEXT '2'·REAL·BLOB 등)도 보관하므로, i64/f64/String
/// 으로 바로 읽으면 분야 기억 조회 전체가 영구히 실패합니다. 값
/// 타입별로 읽어 해석 가능한 값만 살리고, 해석할 수 없는 교정 행
/// (미지 코드·from==to·count<1·id<=0)은 표시·학습에서 제외합니다.
fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        _ => None,
    }
}

fn value_count(value: &Value) -> i64 {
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

fn value_weight(value: &Value) -> f64 {
    // 비유한 수동 가중치(Inf·NaN)는 읽는 시점에 0으로 정규화합니다
    // (EM2 결함2). 종전에는 직렬화에서만 0으로 바뀌어, 학습 성분이
    // 있는 코드에서는 표시 총합(0)과 성분 합(학습분)이 어긋나
    // 프론트 검증이 분야 기억 전체를 거부하고 전부 지우기 경로까지
    // 막혔습니다. 여기서 0으로 맞추면 총합·성분·검증이 일치합니다.
    let weight = match value {
        Value::Integer(v) => *v as f64,
        Value::Real(v) => *v,
        Value::Text(v) => v.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    };
    if weight.is_finite() {
        weight
    } else {
        0.0
    }
}

/// 표시용 갱신 시각 정제(EM2 결함3): 제어문자·과길이(64자 초과)
/// 시각 1건이 프론트 검증에서 분야 기억 전체를 거부하지 않게
/// 빈 문자열(화면 "갱신 시각 정보 없음" 폴백)로 돌립니다.
fn sanitize_updated_at(value: &Value) -> String {
    match value_text(value) {
        Some(text) if text.chars().count() <= 64 && !text.chars().any(|c| c.is_control()) => text,
        _ => String::new(),
    }
}

/// 교정 행 전체를 정규화해 읽습니다(표시·학습·삭제 판정의 단일 기준).
/// 정렬은 기존 memory_get과 같은 횟수·최근·id 내림차순입니다.
fn normalized_corrections(conn: &Connection) -> ApiResult<Vec<Correction>> {
    let mut stmt = conn
        .prepare("SELECT id, from_code, to_code, count, updated_at FROM corrections")
        .map_err(|e| internal(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, Value>(0)?,
                row.get::<_, Value>(1)?,
                row.get::<_, Value>(2)?,
                row.get::<_, Value>(3)?,
                row.get::<_, Value>(4)?,
            ))
        })
        .map_err(|e| internal(e.to_string()))?;
    // 손상 교정 행 정규화(EM2 결함3): 같은 쌍 중복 행은 하나로
    // 병합하고(count 합산), count는 화면 검증 상한(1,000,000)으로
    // 자르며, 갱신 시각은 정제합니다. 종전에는 중복 쌍·과대 count·
    // 제어문자/과길이 시각 1건이 프론트 검증에서 분야 기억 전체
    // 표시를 막았습니다. 병합 행의 id·시각은 가장 최신 행 기준이라
    // 삭제 대상도 그 행을 가리킵니다(memory_delete는 같은 쌍을
    // 함께 지웁니다).
    let mut merged: std::collections::HashMap<(String, String), Correction> =
        std::collections::HashMap::new();
    for row in rows {
        let (id, from, to, count, updated_at) = row.map_err(|e| internal(e.to_string()))?;
        let (Some(from_code), Some(to_code)) = (value_text(&from), value_text(&to)) else {
            continue;
        };
        let id = value_count(&id);
        let count = value_count(&count).min(1_000_000);
        if id <= 0
            || count < 1
            || from_code == to_code
            || !is_valid_code(&from_code)
            || !is_valid_code(&to_code)
        {
            continue;
        }
        let updated_at = sanitize_updated_at(&updated_at);
        let key = (from_code.clone(), to_code.clone());
        match merged.get_mut(&key) {
            Some(existing) => {
                existing.count = existing.count.saturating_add(count).min(1_000_000);
                // 파싱 가능한 ISO만 최신 판정(EX2 결함15).
                let new_rank = Db::iso_rank(&Value::Text(updated_at.clone()));
                let old_rank = Db::iso_rank(&Value::Text(existing.updated_at.clone()));
                if new_rank > old_rank || (new_rank == old_rank && id > existing.id) {
                    existing.id = id;
                    existing.updated_at = updated_at;
                }
            }
            None => {
                merged.insert(
                    key,
                    Correction {
                        id,
                        from_label: label_of(&from_code).to_string(),
                        to_label: label_of(&to_code).to_string(),
                        from_code,
                        to_code,
                        count,
                        updated_at,
                    },
                );
            }
        }
    }
    let mut corrections: Vec<Correction> = merged.into_values().collect();
    // 서로 다른 쌍이 같은 id를 공유하는 손상도 전체 표시를 막지
    // 않게(EM2 결함3), 중복 id는 표시용으로 유일하게 다시 매깁니다.
    // 시작 자가복구가 DB의 중복 id 자체를 재배정하므로(db.rs),
    // 이 합성 id는 시작 뒤 생긴 중복에만 쓰입니다.
    {
        // 합성 id 할당(EX2 결함16): 최대값 다음부터 checked_add로
        // 올리고, i64 상한에 닿으면 빈 id를 찾아 쓴다.
        let mut seen_ids: std::collections::HashSet<i64> =
            corrections.iter().map(|c| c.id).collect();
        let mut next_id: Option<i64> = corrections
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(0)
            .checked_add(1);
        let mut gap_cursor: i64 = 1;
        corrections.sort_by(|a, b| {
            a.id.cmp(&b.id)
                .then(a.from_code.cmp(&b.from_code))
                .then(a.to_code.cmp(&b.to_code))
        });
        let mut kept_ids = std::collections::HashSet::new();
        for correction in &mut corrections {
            if kept_ids.insert(correction.id) {
                continue;
            }
            let synthetic = loop {
                let candidate = match next_id {
                    Some(candidate) => {
                        next_id = candidate.checked_add(1);
                        candidate
                    }
                    None => {
                        let candidate = gap_cursor;
                        gap_cursor = gap_cursor.checked_add(1).unwrap_or(i64::MAX);
                        candidate
                    }
                };
                if candidate > 0 && !seen_ids.contains(&candidate) {
                    break candidate;
                }
            };
            correction.id = synthetic;
            seen_ids.insert(synthetic);
            kept_ids.insert(synthetic);
        }
    }
    corrections.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then(b.updated_at.cmp(&a.updated_at))
            .then(b.id.cmp(&a.id))
    });
    Ok(corrections)
}

/// corrections에서 유도되는 학습 성분(바꾼 분야 +1.0/회, 원래 분야 -0.5/회).
/// 따로 저장하지 않으므로 수정 기록 삭제만으로 정확히 역전된다.
/// 타입이 손상된 행은 정규화 기준(normalized_corrections)으로 셉니다.
fn learned_weight(conn: &Connection, code: &str) -> ApiResult<f64> {
    let mut learned = 0.0;
    for correction in normalized_corrections(conn)? {
        if correction.to_code == code {
            learned += correction.count as f64;
        }
        if correction.from_code == code {
            learned -= correction.count as f64 * 0.5;
        }
    }
    Ok(learned)
}

/// 표시 가중치(preferences.weight)를 수동 성분+학습 성분의 합으로 다시 계산한다.
/// 총합이 0이면 표시 행을 지우되 수동 성분(preference_manual)은 남긴다.
/// 호출자는 이미 BEGIN IMMEDIATE 트랜잭션 안에 있어야 한다.
/// 중복 행 중 keeper 행의 가중치를 결정적으로 읽는다(EX2
/// 결함6·20): 파싱 가능한 ISO updated_at 최신, 동점이면 rowid
/// 큰 행. 수동 성분은 상한으로 자른다.
fn keeper_weight(conn: &Connection, table: &str, code: &str) -> ApiResult<Option<f64>> {
    let rowid_expr = if Db::table_has_rowid(conn, table) {
        "rowid"
    } else {
        "0"
    };
    let mut stmt = conn
        .prepare(&format!(
            "SELECT weight, updated_at, {rowid_expr} FROM {table} WHERE code=?1"
        ))
        .map_err(|e| internal(e.to_string()))?;
    let rows = stmt
        .query_map(params![code], |row| {
            Ok((
                row.get::<_, Value>(0)?,
                row.get::<_, Value>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| internal(e.to_string()))?;
    let mut best: Option<((bool, i64, i64), f64)> = None;
    for row in rows {
        let (weight, updated_at, rowid) = row.map_err(|e| internal(e.to_string()))?;
        let (valid, ts) = Db::iso_rank(&updated_at);
        let rank = (valid, ts, rowid);
        if best
            .as_ref()
            .map(|(current, _)| rank > *current)
            .unwrap_or(true)
        {
            best = Some((rank, clamp_weight(value_weight(&weight))));
        }
    }
    Ok(best.map(|(_, weight)| weight))
}

/// code 기준 upsert 폴백(EX2 결함6): 유일 인덱스가 없어
/// ON CONFLICT가 닿지 않으면 keeper 행 UPDATE 또는 plain
/// INSERT로 저장을 이어간다.
fn upsert_weight_row(conn: &Connection, table: &str, code: &str, weight: f64) -> ApiResult<()> {
    let now = now_iso();
    match conn.execute(
        &format!(
            "INSERT INTO {table}(code, weight, updated_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(code) DO UPDATE SET weight=?2, updated_at=?3"
        ),
        params![code, weight, now],
    ) {
        Ok(_) => Ok(()),
        Err(e) if Db::is_conflict_target_error(&e) => {
            match Db::keeper_rowid_conn(conn, table, "code", &Value::Text(code.to_string())) {
                Some(rowid) => {
                    conn.execute(
                        &format!("UPDATE {table} SET weight=?1, updated_at=?2 WHERE rowid=?3"),
                        params![weight, now, rowid],
                    )
                    .map_err(|e| internal(e.to_string()))?;
                }
                None => {
                    let changed = conn
                        .execute(
                            &format!("UPDATE {table} SET weight=?1, updated_at=?2 WHERE code=?3"),
                            params![weight, now, code],
                        )
                        .map_err(|e| internal(e.to_string()))?;
                    if changed == 0 {
                        conn.execute(
                            &format!(
                                "INSERT INTO {table}(code, weight, updated_at) VALUES(?1, ?2, ?3)"
                            ),
                            params![code, weight, now],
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

fn refresh_preference(conn: &Connection, code: &str) -> ApiResult<()> {
    let manual = keeper_weight(conn, "preference_manual", code)?;
    let total = clamp_weight(manual.unwrap_or(0.0) + learned_weight(conn, code)?);
    if total.abs() < f64::EPSILON {
        conn.execute("DELETE FROM preferences WHERE code=?1", params![code])
            .map_err(|e| internal(e.to_string()))?;
    } else {
        upsert_weight_row(conn, "preferences", code, total)?;
    }
    Ok(())
}

/// 수동 성분 테이블이 없는 옛 DB를 한 번만 분리 이전한다.
/// 옛 preferences.weight는 수동+학습이 섞인 총합이라, 표시 총합이 바뀌지
/// 않도록 수동 성분을 총합-학습분으로 역산한다. 총합이 상한/하한에 닿아
/// 학습분이 잘렸던 경우는 수동값을 상한/하한으로 본다(잘린 양은 복원 불가).
/// 표시 행이 없는 코드는 총합 0으로 보고 역산한다.
/// 호출자는 이미 BEGIN IMMEDIATE 트랜잭션 안에 있어야 하며, 테이블 생성과
/// 이전이 같은 트랜잭션이라 중단돼도 다음 접근 때 다시 시도된다.
fn ensure_preference_manual(conn: &Connection) -> ApiResult<()> {
    // 객체 종류 판정(EX2 결함11): preference_manual 이름이 뷰·
    // 인덱스·트리거에 점유돼 있으면 전 메모리 연산이 막히므로,
    // 뷰는 백업 이름으로 옮기고 인덱스·트리거는 지운 뒤
    // 분리 이전을 진행한다. 시작 자가복구가 이미 처리한 경우
    // 여기서는 테이블만 남는다.
    match Db::object_kind(conn, "preference_manual").as_deref() {
        Some("table") => return Ok(()),
        Some("view") => {
            let mut backup_name = "preference_manual_view_backup_ex2".to_string();
            let mut suffix = 2;
            while Db::object_kind(conn, &backup_name).is_some() {
                backup_name = format!("preference_manual_view_backup_ex2_{suffix}");
                suffix += 1;
            }
            Db::rename_view_aside(conn, "preference_manual", &backup_name)
                .map_err(|e| internal(e.to_string()))?;
            crate::diag_log(&format!(
                "[pickzero] preference_manual 뷰를 {backup_name}(으)로 옮겼습니다(자가복구)."
            ));
        }
        Some(other @ ("index" | "trigger")) => {
            let drop_sql = if other == "index" {
                "DROP INDEX preference_manual;"
            } else {
                "DROP TRIGGER preference_manual;"
            };
            conn.execute_batch(drop_sql)
                .map_err(|e| internal(e.to_string()))?;
            crate::diag_log(&format!(
                "[pickzero] preference_manual 이름을 점유한 {other} 객체를 지웠습니다(자가복구)."
            ));
        }
        _ => {}
    }
    conn.execute_batch(
        "CREATE TABLE preference_manual (
             code TEXT PRIMARY KEY,
             weight REAL NOT NULL DEFAULT 0,
             updated_at TEXT NOT NULL
         );",
    )
    .map_err(|e| internal(e.to_string()))?;
    let codes: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT code FROM preferences
                 UNION SELECT from_code FROM corrections
                 UNION SELECT to_code FROM corrections",
            )
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, Value>(0))
            .map_err(|e| internal(e.to_string()))?;
        let mut codes = Vec::new();
        for row in rows {
            let value = row.map_err(|e| internal(e.to_string()))?;
            if let Some(code) = value_text(&value) {
                if is_valid_code(&code) && !codes.contains(&code) {
                    codes.push(code);
                }
            }
        }
        codes.sort();
        codes
    };
    for code in &codes {
        // 중복 표시 행은 keeper 규칙으로 결정적으로 고른다(EX2 결함20).
        let stored = keeper_weight(conn, "preferences", code)?;
        let learned = learned_weight(conn, code)?;
        let manual = match stored {
            Some(weight) if weight >= PREFERENCE_WEIGHT_LIMIT && learned > 0.0 => {
                PREFERENCE_WEIGHT_LIMIT
            }
            Some(weight) if weight <= -PREFERENCE_WEIGHT_LIMIT && learned < 0.0 => {
                -PREFERENCE_WEIGHT_LIMIT
            }
            Some(weight) => weight - learned,
            None => -learned,
        };
        // 수동 성분 무상한 방지(EX2 결함20): 이전값도 표시
        // 상한으로 자른다.
        let manual = clamp_weight(manual);
        if manual.abs() >= f64::EPSILON {
            conn.execute(
                "INSERT INTO preference_manual(code, weight, updated_at) VALUES(?1, ?2, ?3)",
                params![code, manual, now_iso()],
            )
            .map_err(|e| internal(e.to_string()))?;
        }
        refresh_preference(conn, code)?;
    }
    Ok(())
}

/// 메모리 연산 전체를 BEGIN IMMEDIATE 트랜잭션으로 묶는다.
/// 읽기-수정-쓰기가 한 단위라 중간 실패 시 부분 반영이 남지 않고,
/// 다른 연결과의 경합에서도 직렬화된다(프로세스 안 Mutex와 이중 방어).
fn in_memory_tx<T>(db: &Db, op: impl FnOnce(&Connection) -> ApiResult<T>) -> ApiResult<T> {
    in_memory_tx_impl(db, true, op)
}

/// 온보딩 전용 쓰기 트랜잭션(EX2 결함11): preference_manual
/// 분리 이전과 분리해, 수동 성분 테이블 손상이 온보딩
/// 조회·저장까지 막지 않게 한다.
fn in_onboarding_tx<T>(db: &Db, op: impl FnOnce(&Connection) -> ApiResult<T>) -> ApiResult<T> {
    in_memory_tx_impl(db, false, op)
}

fn in_memory_tx_impl<T>(
    db: &Db,
    ensure_manual: bool,
    op: impl FnOnce(&Connection) -> ApiResult<T>,
) -> ApiResult<T> {
    let mut conn = db.lock_conn()?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| internal(e.to_string()))?;
    if ensure_manual {
        ensure_preference_manual(&tx)?;
    }
    let result = op(&tx)?;
    tx.commit().map_err(|e| internal(e.to_string()))?;
    Ok(result)
}

/// 순수 읽기 전용 경로(AS2): BEGIN IMMEDIATE는 쓰기 잠금을 잡아 다른
/// 연결의 쓰기를 막으므로, 읽기만 하는 조회는 지연(Deferred) 읽기
/// 트랜잭션 스냅샷으로 수행한다. 단, 옛 DB라 preference_manual
/// 분리 이전이 아직 필요하면 그 1회만 쓰기 트랜잭션으로 이전한다.
fn in_memory_read<T>(db: &Db, op: impl FnOnce(&Connection) -> ApiResult<T>) -> ApiResult<T> {
    in_memory_read_impl(db, true, op)
}

/// 온보딩 전용 읽기(EX2 결함11): 분리 이전을 강제하지 않는다.
fn in_onboarding_read<T>(db: &Db, op: impl FnOnce(&Connection) -> ApiResult<T>) -> ApiResult<T> {
    in_memory_read_impl(db, false, op)
}

fn in_memory_read_impl<T>(
    db: &Db,
    ensure_manual: bool,
    op: impl FnOnce(&Connection) -> ApiResult<T>,
) -> ApiResult<T> {
    if !ensure_manual {
        let mut conn = db.lock_conn()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .map_err(|e| internal(e.to_string()))?;
        let result = op(&tx)?;
        tx.commit().map_err(|e| internal(e.to_string()))?;
        return Ok(result);
    }
    {
        let mut conn = db.lock_conn()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .map_err(|e| internal(e.to_string()))?;
        let exists = Db::object_kind(&tx, "preference_manual").as_deref() == Some("table");
        if exists {
            let result = op(&tx)?;
            tx.commit().map_err(|e| internal(e.to_string()))?;
            return Ok(result);
        }
        // 이전이 필요한 옛 DB: 읽기 스냅샷을 버리고 아래 쓰기 경로로 간다.
        tx.rollback().map_err(|e| internal(e.to_string()))?;
    }
    in_memory_tx(db, op)
}

// ---- 온보딩 ----

/// 온보딩 업체 id 형식(소문자·숫자·-·_ 64자 이하 식별자). 저장 검증과
/// 조회 정규화가 같은 규칙을 쓴다(V2+BN2).
fn valid_onboarding_provider(provider: &str) -> bool {
    !provider.is_empty()
        && provider.len() <= 64
        && provider
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// 저장값 타입 손상 정규화(CS2 결함6): SQLite는 컬럼 타입과 다른
/// 값(TEXT 'yes'·REAL 2.5·BLOB 등)도 그대로 보관하므로, i64/String
/// 으로 바로 읽으면 조회가 영구히 실패하고 저장 경로까지 막혀
/// 자가복구가 안 된다. 값 타입별로 읽어 해석 가능한 값만 살리고
/// 나머지는 기본값(done=false·step=0·provider=None)으로 돌린다.
/// 시작 자가복구(db.rs ensure_onboarding_columns)도 이 함수를
/// 그대로 써서 읽기 정규화와 기준이 갈라지지 않게 한다(ED2 결함3).
pub(crate) fn onboarding_from_values(done: Value, step: Value, provider: Value) -> Onboarding {
    let done = match done {
        Value::Integer(v) => v != 0,
        Value::Real(v) => v.is_finite() && v != 0.0,
        Value::Text(v) => matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true"),
        _ => false,
    };
    let step = match step {
        Value::Integer(v) => v,
        Value::Real(v) if v.is_finite() && v.fract() == 0.0 => v as i64,
        Value::Text(v) => v.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    };
    let provider = match provider {
        Value::Text(v) if valid_onboarding_provider(&v) => Some(v),
        _ => None,
    };
    Onboarding {
        done,
        // 범위 밖 step은 처음 단계(0)로 돌려 엉뚱한 단계 복원을 막는다.
        step: if (0..=100).contains(&step) { step } else { 0 },
        provider,
    }
}

/// 호출자는 트랜잭션 안에 있어야 한다(읽기 스냅샷·쓰기 공용).
fn read_onboarding(conn: &Connection) -> ApiResult<Onboarding> {
    // id 정규화가 실패해 NULL·비1 id 행이 남아 있어도 keeper
    // 규칙(파싱 가능한 ISO updated_at 최신, 동점이면 rowid 큰
    // 행)으로 결정적으로 읽는다(EX2 결함6·9).
    let rowid_expr = if Db::table_has_rowid(conn, "onboarding") {
        "rowid"
    } else {
        "0"
    };
    let mut stmt = conn
        .prepare(&format!(
            "SELECT done, step, provider, updated_at, {rowid_expr} FROM onboarding"
        ))
        .map_err(|e| internal(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, Value>(0)?,
                row.get::<_, Value>(1)?,
                row.get::<_, Value>(2)?,
                row.get::<_, Value>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })
        .map_err(|e| internal(e.to_string()))?;
    let mut best: Option<((bool, i64, i64), Onboarding)> = None;
    for row in rows {
        let (done, step, provider, updated_at, rowid) = row.map_err(|e| internal(e.to_string()))?;
        let (valid, ts) = Db::iso_rank(&updated_at);
        let rank = (valid, ts, rowid);
        if best
            .as_ref()
            .map(|(current, _)| rank > *current)
            .unwrap_or(true)
        {
            best = Some((rank, onboarding_from_values(done, step, provider)));
        }
    }
    Ok(best.map(|(_, onboarding)| onboarding).unwrap_or_default())
}

pub fn onboarding_get(db: &Db) -> ApiResult<Onboarding> {
    in_onboarding_read(db, read_onboarding)
}

/// 온보딩 패치 병합(CS2 결함6): 현재값 조회와 병합·저장을 한
/// BEGIN IMMEDIATE 트랜잭션 안에서 수행해 동시저장(단계 이동과
/// 업체 선택이 겹치는 경우)이 서로의 값을 덮어쓰지 않는다.
/// 생략(None) 항목은 현재값을 유지하고, provider의 Some(None)은
/// 선택 해제다. 저장 시 정규화된 전체 행을 다시 쓰므로 타입이
/// 손상됐던 행도 이 저장으로 복구된다.
pub fn onboarding_patch(
    db: &Db,
    done: Option<bool>,
    step: Option<i64>,
    provider: Option<Option<&str>>,
) -> ApiResult<Onboarding> {
    if let Some(step) = step {
        if !(0..=100).contains(&step) {
            return Err(invalid("온보딩 단계가 범위를 벗어났습니다."));
        }
    }
    // 업체 id는 목록에서 고른 식별자만 저장한다(AM2+BZ2). 임의 문자열이
    // 들어가면 복원 때 엉뚱한 업체를 가리킬 수 있어 형식을 강제한다.
    if let Some(Some(provider)) = provider {
        if !valid_onboarding_provider(provider) {
            return Err(invalid("온보딩 업체 id 형식이 올바르지 않습니다."));
        }
    }
    let provider_owned = provider.map(|p| p.map(str::to_string));
    in_onboarding_tx(db, |conn| {
        let cur = read_onboarding(conn)?;
        let next = Onboarding {
            done: done.unwrap_or(cur.done),
            step: step.unwrap_or(cur.step),
            provider: provider_owned.unwrap_or(cur.provider),
        };
        // 유일 인덱스가 없어 ON CONFLICT가 닿지 않으면 keeper
        // 행 UPDATE 또는 plain INSERT로 폴백한다(EX2 결함6).
        match conn.execute(
            "INSERT INTO onboarding(id, done, step, provider, updated_at)
             VALUES(1, ?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET done=?1, step=?2, provider=?3, updated_at=?4",
            params![next.done as i64, next.step, next.provider, now_iso()],
        ) {
            Ok(_) => {}
            Err(e) if Db::is_conflict_target_error(&e) => {
                let keeper = Db::keeper_rowid_conn(conn, "onboarding", "id", &Value::Integer(1));
                match keeper {
                    Some(rowid) => {
                        conn.execute(
                            "UPDATE onboarding SET id=1, done=?1, step=?2, provider=?3,
                                    updated_at=?4 WHERE rowid=?5",
                            params![next.done as i64, next.step, next.provider, now_iso(), rowid],
                        )
                        .map_err(|e| internal(e.to_string()))?;
                    }
                    None => {
                        let changed = conn
                            .execute(
                                "UPDATE onboarding SET done=?1, step=?2, provider=?3,
                                        updated_at=?4 WHERE id=1",
                                params![next.done as i64, next.step, next.provider, now_iso()],
                            )
                            .map_err(|e| internal(e.to_string()))?;
                        if changed == 0 {
                            conn.execute(
                                "INSERT INTO onboarding(id, done, step, provider, updated_at)
                                 VALUES(1, ?1, ?2, ?3, ?4)",
                                params![next.done as i64, next.step, next.provider, now_iso()],
                            )
                            .map_err(|e| internal(e.to_string()))?;
                        }
                    }
                }
            }
            Err(e) => return Err(internal(e.to_string())),
        }
        Ok(next)
    })
}

pub fn onboarding_set(
    db: &Db,
    done: bool,
    step: i64,
    provider: Option<&str>,
) -> ApiResult<Onboarding> {
    // 전체 교체 의미는 유지한다(provider None = 선택 해제).
    onboarding_patch(db, Some(done), Some(step), Some(provider))
}

// ---- 수정 학습·선호 ----

/// 사용자가 판정을 from_code에서 to_code로 바꿨음을 기록한다.
/// 본문은 받지 않으며 저장하지도 않는다. 갱신된 수정 행을 돌려준다.
pub fn memory_correct(db: &Db, from_code: &str, to_code: &str) -> ApiResult<Correction> {
    memory_correct_once(db, from_code, to_code, None)
}

fn validate_once_key(key: &str) -> ApiResult<()> {
    if key.len() < 8
        || key.len() > 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(invalid("교정 기록 식별자 형식이 올바르지 않습니다."));
    }
    Ok(())
}

/// 중복 기록 방지 테이블(같은 질문+같은 교정당 키 1개, V2+BN2).
/// 키는 화면이 질문 본문 없이 해시(분야 쌍+질문)로 만드는 결정적
/// 식별자라, 프로그램을 다시 켜 같은 질문을 다시 보내도 count가 다시
/// 쌓이지 않는다. 본문 자체는 저장하지 않으며 해시만 남는다.
fn ensure_correction_once_keys(conn: &Connection) -> ApiResult<()> {
    // 객체 종류 판정(EX2 결함8): 뷰·인덱스·트리거가 이름을
    // 차지하면 CREATE TABLE IF NOT EXISTS가 조용히 무력화된다.
    match Db::object_kind(conn, "correction_once_keys").as_deref() {
        Some("table") => return Ok(()),
        Some("view") => {
            let mut backup_name = "correction_once_keys_view_backup_ex2".to_string();
            let mut suffix = 2;
            while Db::object_kind(conn, &backup_name).is_some() {
                backup_name = format!("correction_once_keys_view_backup_ex2_{suffix}");
                suffix += 1;
            }
            Db::rename_view_aside(conn, "correction_once_keys", &backup_name)
                .map_err(|e| internal(e.to_string()))?;
        }
        Some(other @ ("index" | "trigger")) => {
            let drop_sql = if other == "index" {
                "DROP INDEX correction_once_keys;"
            } else {
                "DROP TRIGGER correction_once_keys;"
            };
            conn.execute_batch(drop_sql)
                .map_err(|e| internal(e.to_string()))?;
        }
        _ => {}
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS correction_once_keys (
             key TEXT PRIMARY KEY,
             from_code TEXT NOT NULL,
             to_code TEXT NOT NULL,
             created_at TEXT NOT NULL
         );",
    )
    .map_err(|e| internal(e.to_string()))
}

/// `memory_correct`의 멱등 버전(AR2+BW2). 같은 `once_key`로 다시 호출하면
/// count를 다시 쌓지 않고 기존 행을 돌려준다(토글·재시도·이중 호출로
/// 가중치가 부풀려지는 것을 막는다). 키를 다른 쌍에 재사용하면 거부한다.
pub fn memory_correct_once(
    db: &Db,
    from_code: &str,
    to_code: &str,
    once_key: Option<&str>,
) -> ApiResult<Correction> {
    validate_code(from_code, "원래 분야")?;
    validate_code(to_code, "바꾼 분야")?;
    if from_code == to_code {
        return Err(invalid("같은 분야로의 수정은 기록하지 않습니다."));
    }
    if let Some(key) = once_key {
        validate_once_key(key)?;
    }
    let once_key_owned = once_key.map(str::to_string);
    in_memory_tx(db, |conn| {
        if let Some(key) = &once_key_owned {
            ensure_correction_once_keys(conn)?;
            // 중복 키 행이 남아 있어도 keeper 규칙으로
            // 결정적으로 판정한다(EX2 결함6).
            let seen: Option<(String, String)> = {
                let rowid_expr = if Db::table_has_rowid(conn, "correction_once_keys") {
                    "rowid"
                } else {
                    "0"
                };
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT from_code, to_code, created_at, {rowid_expr}
                         FROM correction_once_keys WHERE key=?1"
                    ))
                    .map_err(|e| internal(e.to_string()))?;
                let rows = stmt
                    .query_map(params![key], |row| {
                        Ok((
                            row.get::<_, Value>(0)?,
                            row.get::<_, Value>(1)?,
                            row.get::<_, Value>(2)?,
                            row.get::<_, i64>(3)?,
                        ))
                    })
                    .map_err(|e| internal(e.to_string()))?;
                let mut best: Option<((bool, i64, i64), (String, String))> = None;
                for row in rows {
                    let (from, to, created_at, rowid) = row.map_err(|e| internal(e.to_string()))?;
                    let (valid, ts) = Db::iso_rank(&created_at);
                    let rank = (valid, ts, rowid);
                    if best
                        .as_ref()
                        .map(|(current, _)| rank > *current)
                        .unwrap_or(true)
                    {
                        best = Some((
                            rank,
                            (
                                value_text(&from).unwrap_or_default(),
                                value_text(&to).unwrap_or_default(),
                            ),
                        ));
                    }
                }
                best.map(|(_, pair)| pair)
            };
            if let Some((seen_from, seen_to)) = seen {
                if seen_from != from_code || seen_to != to_code {
                    return Err(invalid("교정 기록 식별자가 다른 교정에 이미 쓰였습니다."));
                }
                // 같은 전송의 중복 호출: 다시 쌓지 않고 기존 행만 돌려준다.
                // 기록이 그사이 삭제됐으면 키도 함께 지워졌으므로 여기 오지 않는다.
                return correction_row(conn, from_code, to_code)?
                    .ok_or_else(|| internal("수정 기록을 다시 읽지 못했습니다."));
            }
        }
        // count 정규화 UPSERT(EX2 결함3): NULL·음수·Inf·타입
        // 손상 count도 1~상한으로 복구하며 누적한다.
        match conn.execute(
            "INSERT INTO corrections(from_code, to_code, count, updated_at)
             VALUES(?1, ?2, 1, ?3)
             ON CONFLICT(from_code, to_code)
             DO UPDATE SET count=CASE
                 WHEN typeof(count)='real'
                      AND (count > 1e15 OR count < -1e15) THEN 1
                 WHEN typeof(count) IN ('integer', 'real', 'text')
                      AND CAST(count AS INTEGER) >= 1000000 THEN 1000000
                 WHEN typeof(count) IN ('integer', 'real', 'text')
                      AND CAST(count AS INTEGER) >= 1
                     THEN CAST(count AS INTEGER) + 1
                 ELSE 1 END,
                 updated_at=?3",
            params![from_code, to_code, now_iso()],
        ) {
            Ok(_) => {}
            Err(e) if Db::is_conflict_target_error(&e) => {
                // 유일 인덱스 없음 폴백(EX2 결함6): keeper 행만
                // +1 한다. 정규화 뷰가 중복 행 count를 합산하므로
                // 전체 합계도 정확히 +1 된다.
                let rowid_expr = if Db::table_has_rowid(conn, "corrections") {
                    "rowid"
                } else {
                    "0"
                };
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {rowid_expr}, count, updated_at FROM corrections
                         WHERE from_code=?1 AND to_code=?2"
                    ))
                    .map_err(|e| internal(e.to_string()))?;
                let rows = stmt
                    .query_map(params![from_code, to_code], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, Value>(1)?,
                            row.get::<_, Value>(2)?,
                        ))
                    })
                    .map_err(|e| internal(e.to_string()))?;
                let mut best: Option<((bool, i64, i64), i64, i64)> = None;
                for row in rows {
                    let (rowid, count, updated_at) = row.map_err(|e| internal(e.to_string()))?;
                    let (valid, ts) = Db::iso_rank(&updated_at);
                    let rank = (valid, ts, rowid);
                    if best
                        .as_ref()
                        .map(|(current, _, _)| rank > *current)
                        .unwrap_or(true)
                    {
                        best = Some((rank, rowid, value_count(&count)));
                    }
                }
                match best {
                    Some((_, rowid, count)) if rowid > 0 => {
                        let next = if count >= 1_000_000 {
                            1_000_000
                        } else if count >= 1 {
                            count + 1
                        } else {
                            1
                        };
                        conn.execute(
                            "UPDATE corrections SET count=?1, updated_at=?2 WHERE rowid=?3",
                            params![next, now_iso(), rowid],
                        )
                        .map_err(|e| internal(e.to_string()))?;
                    }
                    Some((_, _, count)) => {
                        // WITHOUT ROWID: 쌍 기준 갱신으로 폴백한다.
                        let next = if count >= 1_000_000 {
                            1_000_000
                        } else if count >= 1 {
                            count + 1
                        } else {
                            1
                        };
                        conn.execute(
                            "UPDATE corrections SET count=?1, updated_at=?2
                             WHERE from_code=?3 AND to_code=?4",
                            params![next, now_iso(), from_code, to_code],
                        )
                        .map_err(|e| internal(e.to_string()))?;
                    }
                    None => {
                        conn.execute(
                            "INSERT INTO corrections(from_code, to_code, count, updated_at)
                             VALUES(?1, ?2, 1, ?3)",
                            params![from_code, to_code, now_iso()],
                        )
                        .map_err(|e| internal(e.to_string()))?;
                    }
                }
            }
            Err(e) => return Err(internal(e.to_string())),
        }
        refresh_preference(conn, to_code)?;
        refresh_preference(conn, from_code)?;
        if let Some(key) = &once_key_owned {
            conn.execute(
                "INSERT INTO correction_once_keys(key, from_code, to_code, created_at)
                 VALUES(?1, ?2, ?3, ?4)",
                params![key, from_code, to_code, now_iso()],
            )
            .map_err(|e| internal(e.to_string()))?;
            // 키가 무한히 쌓이지 않게 최근 1,000개만 남긴다(1,000건을
            // 넘겨 밀려난 옛 질문은 다시 보내면 다시 셀 수 있다).
            if Db::table_has_rowid(conn, "correction_once_keys") {
                conn.execute(
                    "DELETE FROM correction_once_keys WHERE rowid IN
                     (SELECT rowid FROM correction_once_keys ORDER BY rowid DESC LIMIT -1 OFFSET 1000)",
                    [],
                )
                .map_err(|e| internal(e.to_string()))?;
            }
        }
        correction_row(conn, from_code, to_code)?
            .ok_or_else(|| internal("수정 기록을 다시 읽지 못했습니다."))
    })
}

fn correction_row(
    conn: &Connection,
    from_code: &str,
    to_code: &str,
) -> ApiResult<Option<Correction>> {
    Ok(normalized_corrections(conn)?
        .into_iter()
        .find(|c| c.from_code == from_code && c.to_code == to_code))
}

/// 분야 선호 가중치의 수동 성분을 직접 설정한다(온보딩 관심 분야 선택 등).
/// weight가 0이면 수동 성분을 지운다(학습 성분은 그대로 남는다).
/// 범위는 ±PREFERENCE_WEIGHT_LIMIT로 자르며, 표시 총합은 학습 성분과
/// 합쳐 다시 계산된다.
pub fn memory_preference_set(db: &Db, code: &str, weight: f64) -> ApiResult<()> {
    validate_code(code, "선호 분야")?;
    if !weight.is_finite() {
        return Err(invalid("선호 가중치는 숫자여야 합니다."));
    }
    let weight = clamp_weight(weight);
    in_memory_tx(db, |conn| {
        if weight.abs() < f64::EPSILON {
            conn.execute("DELETE FROM preference_manual WHERE code=?1", params![code])
                .map_err(|e| internal(e.to_string()))?;
        } else {
            upsert_weight_row(conn, "preference_manual", code, weight)?;
        }
        refresh_preference(conn, code)
    })
}

/// 선호 가중치의 수동 성분만 개별 해제한다(AR2+BW2). 교정에서 생긴 학습
/// 성분은 건드리지 않으며, 그쪽은 교정 기록 삭제로 사라진다. 해제 뒤 남은
/// 총합·성분을 돌려줘 화면이 실제 적용 상태와 같은 값을 표시하게 한다.
pub fn memory_preference_delete(db: &Db, code: &str) -> ApiResult<PreferenceDeleteResult> {
    validate_code(code, "선호 분야")?;
    let result = in_memory_tx(db, |conn| {
        let deleted = conn
            .execute("DELETE FROM preference_manual WHERE code=?1", params![code])
            .map_err(|e| internal(e.to_string()))? as i64;
        refresh_preference(conn, code)?;
        let learned = learned_weight(conn, code)?;
        Ok(PreferenceDeleteResult {
            deleted,
            code: code.to_string(),
            weight: clamp_weight(learned),
            manual_weight: 0.0,
            learned_weight: learned,
        })
    })?;
    // 단건삭제 뒤에도 WAL truncate로 물리 잔존을 줄인다(EM2 결함6,
    // 전체삭제와 같은 기준). 체크포인트 실패는 삭제 성공을 바꾸지 않는다.
    if result.deleted > 0 {
        db.wal_checkpoint_truncate_best_effort("메모리 선호 단건삭제");
    }
    Ok(result)
}

pub fn memory_get(db: &Db) -> ApiResult<MemoryView> {
    in_memory_read(db, read_memory_view)
}

fn read_memory_view(conn: &Connection) -> ApiResult<MemoryView> {
    let corrections = normalized_corrections(conn)?;

    // 표시 행(preferences)만이 아니라 수동·학습 성분이 있는 코드 전부를
    // 보여준다(AR2+BW2). 총합이 0으로 상쇄돼 표시 행이 지워진 코드도
    // 성분이 남아 있으면 개별 해제 경로가 보여야 한다. 타입이 손상된
    // 코드 값은 정규화에서 제외합니다(DU2).
    let codes: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT code FROM preferences
                 UNION SELECT code FROM preference_manual
                 UNION SELECT from_code FROM corrections
                 UNION SELECT to_code FROM corrections",
            )
            .map_err(|e| internal(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, Value>(0))
            .map_err(|e| internal(e.to_string()))?;
        let mut codes = Vec::new();
        for row in rows {
            let value = row.map_err(|e| internal(e.to_string()))?;
            if let Some(code) = value_text(&value) {
                if is_valid_code(&code) && !codes.contains(&code) {
                    codes.push(code);
                }
            }
        }
        codes
    };
    let mut preferences = Vec::new();
    for code in codes {
        // 중복 수동 행이 남아 있어도(시작 병합 실패 등) 가장 최신
        // 행 하나로 정규화해 읽습니다(EM2 결함3). 비유한 가중치는
        // value_weight가 0으로 맞추고, 시각은 정제합니다.
        let manual: Option<(f64, String)> = {
            // keeper 규칙으로 결정적 선택 + 수동값 클램프(EX2 결함6·20).
            let rowid_expr = if Db::table_has_rowid(conn, "preference_manual") {
                "rowid"
            } else {
                "0"
            };
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT weight, updated_at, {rowid_expr}
                     FROM preference_manual WHERE code=?1"
                ))
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![code], |row| {
                    Ok((
                        row.get::<_, Value>(0)?,
                        row.get::<_, Value>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })
                .map_err(|e| internal(e.to_string()))?;
            let mut best: Option<((bool, i64, i64), f64, String)> = None;
            for row in rows {
                let (weight, updated, rowid) = row.map_err(|e| internal(e.to_string()))?;
                let (valid, ts) = Db::iso_rank(&updated);
                let rank = (valid, ts, rowid);
                if best
                    .as_ref()
                    .map(|(current, _, _)| rank > *current)
                    .unwrap_or(true)
                {
                    best = Some((
                        rank,
                        clamp_weight(value_weight(&weight)),
                        sanitize_updated_at(&updated),
                    ));
                }
            }
            best.map(|(_, weight, updated)| (weight, updated))
        };
        let learned = learned_weight(conn, &code)?;
        let manual_weight = manual.as_ref().map(|(weight, _)| *weight).unwrap_or(0.0);
        let stored_updated: Option<String> = {
            let rowid_expr = if Db::table_has_rowid(conn, "preferences") {
                "rowid"
            } else {
                "0"
            };
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT updated_at, {rowid_expr} FROM preferences WHERE code=?1"
                ))
                .map_err(|e| internal(e.to_string()))?;
            let rows = stmt
                .query_map(params![code], |row| {
                    Ok((row.get::<_, Value>(0)?, row.get::<_, i64>(1)?))
                })
                .map_err(|e| internal(e.to_string()))?;
            let mut best: Option<((bool, i64, i64), String)> = None;
            for row in rows {
                let (value, rowid) = row.map_err(|e| internal(e.to_string()))?;
                let (valid, ts) = Db::iso_rank(&value);
                let rank = (valid, ts, rowid);
                if best
                    .as_ref()
                    .map(|(current, _)| rank > *current)
                    .unwrap_or(true)
                {
                    best = Some((rank, sanitize_updated_at(&value)));
                }
            }
            best.map(|(_, updated)| updated)
        };
        // 성분이 둘 다 0이어도 수동·표시 행이 실제로 있으면 행을
        // 남깁니다(EM2 결함2): 비유한 수동값이 0으로 정규화된 손상
        // 행이 화면에서 사라지면 전부 지우기 경로까지 닫힙니다.
        if manual_weight.abs() < f64::EPSILON
            && learned.abs() < f64::EPSILON
            && manual.is_none()
            && stored_updated.is_none()
        {
            continue;
        }
        // 빈 updated_at이 분야 기억 전체 오류가 되지 않게(DU2), 표시
        // 행·수동 행에 시각이 없으면 관련 교정의 최근 갱신 시각으로
        // 폴백합니다. 그래도 없으면 빈 문자열(화면 "정보 없음" 폴백).
        let correction_updated = corrections
            .iter()
            .filter(|c| (c.from_code == code || c.to_code == code) && !c.updated_at.is_empty())
            .map(|c| c.updated_at.clone())
            .max();
        let updated_at = stored_updated
            .filter(|v| !v.is_empty())
            .or_else(|| manual.map(|(_, updated)| updated).filter(|v| !v.is_empty()))
            .or(correction_updated)
            .unwrap_or_default();
        preferences.push(Preference {
            label: label_of(&code).to_string(),
            weight: clamp_weight(manual_weight + learned),
            manual_weight,
            learned_weight: learned,
            code,
            updated_at,
        });
    }
    preferences.sort_by(|a, b| {
        b.weight
            .partial_cmp(&a.weight)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.code.cmp(&b.code))
    });
    Ok(MemoryView {
        corrections,
        preferences,
    })
}

/// 수정 기록 한 건을 지운다. 학습 성분은 기록에서 유도되므로 삭제만으로
/// 정확히 역전되고 수동 성분은 건드리지 않는다(상한 상태에서도 보존).
/// 지운 논리 건수를 돌려준다(없는 id면 0, 오류 아님). 같은 쌍 중복
/// 행이 남아 있으면 병합 표시와 같은 논리 1건으로 함께 지운다(EM2
/// 결함3, 한 행만 지우면 나머지가 되살아난다). 삭제 커밋 뒤 WAL
/// truncate 체크포인트로 물리 잔존을 줄인다(EM2 결함6).
pub fn memory_delete(db: &Db, id: i64) -> ApiResult<i64> {
    if id <= 0 {
        return Err(invalid(
            "삭제할 교정 기록 id가 올바르지 않습니다. 목록을 새로 불러와 주세요.",
        ));
    }
    let deleted = in_memory_tx(db, |conn| {
        // 정규화 뷰 기준 쌍 확정(EX2 결함16·21): 중복 id·합성
        // id도 화면에 표시된 그 쌍을 정확히 지운다. 종전에는
        // WHERE id=? 임의 행을 고르거나 합성 id가 DB에 없어
        // 삭제가 불가능했다.
        let target = normalized_corrections(conn)?
            .into_iter()
            .find(|correction| correction.id == id);
        let Some(target) = target else {
            return Ok(0);
        };
        let (from_code, to_code) = (target.from_code, target.to_code);
        let deleted = conn
            .execute(
                "DELETE FROM corrections WHERE from_code=?1 AND to_code=?2",
                params![from_code, to_code],
            )
            .map_err(|e| internal(e.to_string()))?;
        if deleted > 0 {
            // 같은 쌍을 다시 교정하면 새 기록으로 쌓일 수 있게 중복 방지
            // 키도 함께 지운다(삭제한 기록이 키 때문에 되살아나지 않게).
            ensure_correction_once_keys(conn)?;
            conn.execute(
                "DELETE FROM correction_once_keys WHERE from_code=?1 AND to_code=?2",
                params![from_code, to_code],
            )
            .map_err(|e| internal(e.to_string()))?;
            refresh_preference(conn, &to_code)?;
            refresh_preference(conn, &from_code)?;
        }
        Ok(if deleted > 0 { 1 } else { 0 })
    })?;
    if deleted > 0 {
        db.wal_checkpoint_truncate_best_effort("메모리 교정 단건삭제");
    }
    Ok(deleted)
}

/// 학습 기록 전체 삭제(수정 쌍 + 선호 가중치). 온보딩 상태는 건드리지 않는다
/// (초기화하려면 `onboarding_set(db, false, 0, None)`).
/// 삭제 커밋 뒤 WAL truncate 체크포인트로 물리 잔존을 줄이며, 체크포인트
/// 실패는 삭제 성공 보고를 바꾸지 않는다(로그만, db.rs 참조).
pub fn memory_clear(db: &Db) -> ApiResult<MemoryClearResult> {
    let result = in_memory_tx(db, |conn| {
        // 삭제 대상 선호 코드 수로 센다. 정규화 뷰는 타입·코드 손상
        // 행을 제외하므로, 그 행까지 지우는 전체삭제 건수와 어긋난다.
        let deleted_preferences: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM (
                     SELECT code FROM preferences
                     UNION SELECT code FROM preference_manual
                     UNION SELECT from_code FROM corrections
                     UNION SELECT to_code FROM corrections)",
                [],
                |row| row.get(0),
            )
            .map_err(|e| internal(e.to_string()))?;
        let deleted_corrections = conn
            .execute("DELETE FROM corrections", [])
            .map_err(|e| internal(e.to_string()))? as i64;
        conn.execute("DELETE FROM preferences", [])
            .map_err(|e| internal(e.to_string()))?;
        conn.execute("DELETE FROM preference_manual", [])
            .map_err(|e| internal(e.to_string()))?;
        ensure_correction_once_keys(conn)?;
        conn.execute("DELETE FROM correction_once_keys", [])
            .map_err(|e| internal(e.to_string()))?;
        Ok(MemoryClearResult {
            deleted_corrections,
            deleted_preferences,
        })
    })?;
    db.wal_checkpoint_truncate_best_effort("메모리 전체삭제");
    Ok(result)
}

// ---- 학습 적용(순수 함수 + DB 편의 함수) ----

/// 후보 분야 점수에 더할 학습 보정값.
/// - 원래 판정(base)에서 이 후보로 바꾼 수정: 회당 +0.15(최대 5회분)
/// - 이 후보에서 원래 판정으로 바꾼 수정(반대 방향): 회당 -0.15(최대 5회분)
/// - 분야 선호 가중치: ×0.02(가중치 ±10이면 ±0.2)
///
/// 후보 점수 척도가 다르면 코디네이터가 배율을 조정해 쓸 것.
/// 주의(AR2+BW2): 현재 전송 경로는 이 보정을 호출하지 않는다. 가중치는
/// 기록용 수치이고, 실제 자동 반영은 교정 3회 규칙(`apply_adjustment`)뿐이다.
pub fn score_adjustment(memory: &MemoryView, base_code: &str, candidate_code: &str) -> f64 {
    let mut adjustment = 0.0;
    for correction in &memory.corrections {
        let capped = correction.count.min(5) as f64;
        if correction.from_code == base_code && correction.to_code == candidate_code {
            adjustment += 0.15 * capped;
        }
        if correction.from_code == candidate_code && correction.to_code == base_code {
            adjustment -= 0.15 * capped;
        }
    }
    for preference in &memory.preferences {
        if preference.code == candidate_code {
            adjustment += 0.02 * clamp_weight(preference.weight);
        }
    }
    adjustment
}

/// 후보 (코드, 점수) 목록에 학습 보정을 더해 내림차순으로 다시 정렬한다.
/// 동점은 입력 순서를 유지한다.
pub fn rerank_candidates(
    candidates: &[(String, f64)],
    memory: &MemoryView,
    base_code: &str,
) -> Vec<(String, f64)> {
    let mut adjusted: Vec<(usize, String, f64)> = candidates
        .iter()
        .enumerate()
        .map(|(index, (code, score))| {
            (
                index,
                code.clone(),
                score + score_adjustment(memory, base_code, code),
            )
        })
        .collect();
    adjusted.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(&b.0))
    });
    adjusted
        .into_iter()
        .map(|(_, code, score)| (code, score))
        .collect()
}

/// 후보 없이 최종 코드만 있을 때의 보수적 적용.
/// 같은 쌍 수정이 AUTO_FLIP_THRESHOLD 이상일 때만 뒤집고, 여럿이면
/// 횟수가 가장 많은 쌍을 택한다(동점이면 최근 수정 우선: memory_get 정렬 기준).
pub fn apply_adjustment(base_code: &str, memory: &MemoryView) -> AdjustedCode {
    // 학습이 이미 뒤집은 결과를 보고 다시 고친 교정(예: A→B 학습 적용 뒤
    // B→C로 고정)도 실제로 적용되도록 최대 4단계까지 이어서 뒤집는다
    // (AR2+BW2, 표시=적용). 이미 방문한 코드로는 되돌아가지 않아 순환
    // 교정(A→B, B→A)이 무한히 돌지 않는다.
    let mut current = base_code.to_string();
    let mut visited = vec![current.clone()];
    let mut reasons: Vec<String> = Vec::new();
    for _ in 0..4 {
        // max_by_key는 동점일 때 마지막 항목을 고르므로 쓰지 않는다.
        // 목록 앞쪽(최근 수정)이 동점에서도 유지되도록 첫 최대값을 남긴다.
        let best = memory
            .corrections
            .iter()
            .filter(|c| {
                c.from_code == current
                    && c.count >= AUTO_FLIP_THRESHOLD
                    && !visited.contains(&c.to_code)
            })
            .fold(None, |best: Option<&Correction>, correction| match best {
                Some(existing) if existing.count >= correction.count => Some(existing),
                _ => Some(correction),
            });
        let Some(correction) = best else { break };
        reasons.push(format!(
            "수정 학습 {}회: {} → {}",
            correction.count,
            label_of(&current),
            label_of(&correction.to_code)
        ));
        current = correction.to_code.clone();
        visited.push(current.clone());
    }
    if reasons.is_empty() {
        AdjustedCode {
            code: base_code.to_string(),
            label: label_of(base_code).to_string(),
            original_code: base_code.to_string(),
            adjusted: false,
            reason: String::new(),
        }
    } else {
        AdjustedCode {
            label: label_of(&current).to_string(),
            code: current,
            original_code: base_code.to_string(),
            adjusted: true,
            reason: reasons.join("; "),
        }
    }
}

/// DB에서 메모리를 읽어 `apply_adjustment`를 적용하는 편의 함수.
pub fn adjusted_code(db: &Db, base_code: &str) -> ApiResult<AdjustedCode> {
    validate_code(base_code, "판정 분야")?;
    let memory = memory_get(db)?;
    Ok(apply_adjustment(base_code, &memory))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weight_of(memory: &MemoryView, code: &str) -> Option<f64> {
        memory
            .preferences
            .iter()
            .find(|p| p.code == code)
            .map(|p| p.weight)
    }

    #[test]
    fn onboarding_default_set_and_validation() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(onboarding_get(&db).unwrap(), Onboarding::default());
        let set = onboarding_set(&db, false, 2, Some("groq")).unwrap();
        assert_eq!(
            set,
            Onboarding {
                done: false,
                step: 2,
                provider: Some("groq".to_string()),
            }
        );
        // 고른 업체 id가 재조회에도 복원된다(AM2+BZ2 결함11).
        assert_eq!(onboarding_get(&db).unwrap(), set);
        onboarding_set(&db, true, 3, Some("groq")).unwrap();
        assert_eq!(
            onboarding_get(&db).unwrap(),
            Onboarding {
                done: true,
                step: 3,
                provider: Some("groq".to_string()),
            }
        );
        assert!(onboarding_set(&db, true, -1, None).is_err());
        assert!(onboarding_set(&db, true, 101, None).is_err());
        assert!(onboarding_set(&db, true, 3, Some("Groq; DROP")).is_err());
        assert!(onboarding_set(&db, true, 3, Some("")).is_err());
        // 실패한 설정은 기존 값을 바꾸지 않는다.
        let kept = onboarding_get(&db).unwrap();
        assert_eq!(kept.step, 3);
        assert_eq!(kept.provider.as_deref(), Some("groq"));
    }

    #[test]
    fn onboarding_get_normalizes_corrupt_stored_values() {
        // V2+BN2: 손상된 step/provider가 그대로 화면에 나가지 않는다.
        let db = Db::open_in_memory().unwrap();
        onboarding_set(&db, false, 2, Some("groq")).unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "UPDATE onboarding SET step=9999, provider='Groq; DROP' WHERE id=1",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            onboarding_get(&db).unwrap(),
            Onboarding {
                done: false,
                step: 0,
                provider: None
            }
        );
        {
            let conn = db.lock_conn().unwrap();
            conn.execute("UPDATE onboarding SET step=-5, provider='' WHERE id=1", [])
                .unwrap();
        }
        assert_eq!(
            onboarding_get(&db).unwrap(),
            Onboarding {
                done: false,
                step: 0,
                provider: None
            }
        );
        // 정상값은 그대로 복원된다.
        onboarding_set(&db, true, 3, Some("ollama")).unwrap();
        assert_eq!(onboarding_get(&db).unwrap().step, 3);
        assert_eq!(
            onboarding_get(&db).unwrap().provider.as_deref(),
            Some("ollama")
        );
    }

    #[test]
    fn onboarding_type_corruption_recovers_and_patch_repairs_row() {
        // CS2 결함6: 컬럼 타입과 다른 저장값(TEXT·REAL·BLOB)이어도
        // 조회가 실패하지 않고 기본값으로 정규화되며, 다음 패치
        // 저장이 행 전체를 정상 타입으로 다시 써 자가복구된다.
        let db = Db::open_in_memory().unwrap();
        onboarding_set(&db, true, 3, Some("groq")).unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "UPDATE onboarding SET done='yes', step=2.5, provider=X'00FF' WHERE id=1",
                [],
            )
            .unwrap();
        }
        assert_eq!(onboarding_get(&db).unwrap(), Onboarding::default());
        // 해석 가능한 텍스트 값은 살린다(done='true', step은 정수 아님).
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "UPDATE onboarding SET done='true', step='x', provider=X'313233' WHERE id=1",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            onboarding_get(&db).unwrap(),
            Onboarding {
                done: true,
                step: 0,
                provider: None
            }
        );
        // 패치 저장이 손상 행을 복구하고 생략 항목은 정규화값을 유지한다.
        let patched = onboarding_patch(&db, None, Some(2), None).unwrap();
        assert_eq!(
            patched,
            Onboarding {
                done: true,
                step: 2,
                provider: None
            }
        );
        assert_eq!(onboarding_get(&db).unwrap(), patched);
        {
            let conn = db.lock_conn().unwrap();
            let types: (String, String) = conn
                .query_row(
                    "SELECT typeof(done), typeof(step) FROM onboarding WHERE id=1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(types, ("integer".to_string(), "integer".to_string()));
        }
    }

    #[test]
    fn onboarding_concurrent_patches_do_not_lose_fields() {
        // CS2 결함6: 서로 다른 항목을 동시에 패치해도 병합이 한
        // 트랜잭션이라 어느 쪽 값도 사라지지 않는다.
        let db = Db::open_in_memory().unwrap();
        onboarding_set(&db, false, 1, None).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..50 {
                    onboarding_patch(&db, None, Some(3), None).unwrap();
                }
            });
            scope.spawn(|| {
                for _ in 0..50 {
                    onboarding_patch(&db, Some(true), None, Some(Some("groq"))).unwrap();
                }
            });
        });
        assert_eq!(
            onboarding_get(&db).unwrap(),
            Onboarding {
                done: true,
                step: 3,
                provider: Some("groq".to_string()),
            }
        );
    }

    #[test]
    fn non_finite_preference_weights_serialize_as_zero() {
        // V2+BN2: 손상 DB의 Inf 가중치가 JSON null로 나가 프론트
        // number 타입을 깨지 않고 0으로 대체된다.
        let db = Db::open_in_memory().unwrap();
        memory_get(&db).unwrap(); // preference_manual 테이블 생성
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO preference_manual(code, weight, updated_at)
                 VALUES('math', 9e999, '2026-12-19T00:00:00Z')",
                [],
            )
            .unwrap();
        }
        let memory = memory_get(&db).unwrap();
        let pref = memory
            .preferences
            .iter()
            .find(|p| p.code == "math")
            .unwrap();
        // EM2 결함2: 비유한 수동값은 읽기에서 0으로 정규화되고,
        // 손상 행 자체는 전부 지우기 경로가 닫히지 않게 남는다.
        assert_eq!(pref.manual_weight, 0.0, "비유한 수동값 0 정규화");
        assert_eq!(pref.weight, 0.0);
        let json = serde_json::to_string(&memory).unwrap();
        assert!(!json.contains("null"), "null 없이 숫자로 직렬화: {json}");
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        let row = &parsed["preferences"][0];
        assert_eq!(row["manual_weight"], serde_json::json!(0.0));
        assert!(row["weight"].is_number() && row["learned_weight"].is_number());
        // 개별 해제 결과도 같은 폴백을 탄다.
        let result = PreferenceDeleteResult {
            deleted: 1,
            code: "math".to_string(),
            weight: f64::INFINITY,
            manual_weight: f64::NAN,
            learned_weight: f64::NEG_INFINITY,
        };
        let json = serde_json::to_string(&result).unwrap();
        assert!(!json.contains("null"), "{json}");
    }

    #[test]
    fn correction_accumulates_and_moves_preferences() {
        let db = Db::open_in_memory().unwrap();
        let first = memory_correct(&db, "general", "writing:blog").unwrap();
        assert_eq!(first.count, 1);
        assert_eq!(first.from_label, "일반 대화");
        assert_eq!(first.to_label, "블로그 글");
        let second = memory_correct(&db, "general", "writing:blog").unwrap();
        assert_eq!(second.id, first.id, "같은 쌍은 한 행에 누적");
        assert_eq!(second.count, 2);

        let memory = memory_get(&db).unwrap();
        assert_eq!(memory.corrections.len(), 1);
        assert_eq!(weight_of(&memory, "writing:blog"), Some(2.0));
        assert_eq!(weight_of(&memory, "general"), Some(-1.0));

        // 잘못된 코드·같은 코드 수정은 거부하고 아무것도 남기지 않는다.
        assert!(memory_correct(&db, "general", "general").is_err());
        assert!(memory_correct(&db, "general", "no:such").is_err());
        assert!(memory_correct(&db, "no:such", "general").is_err());
        assert_eq!(memory_get(&db).unwrap().corrections.len(), 1);
    }

    #[test]
    fn delete_reverses_preference_and_clear_empties_learning_only() {
        let db = Db::open_in_memory().unwrap();
        onboarding_set(&db, true, 3, Some("ollama")).unwrap();
        let correction = memory_correct(&db, "general", "math").unwrap();
        memory_correct(&db, "general", "math").unwrap();
        memory_correct(&db, "qa:knowledge", "math").unwrap();

        assert_eq!(memory_delete(&db, 999_999).unwrap(), 0, "없는 id는 0");
        assert_eq!(memory_delete(&db, correction.id).unwrap(), 1);
        let memory = memory_get(&db).unwrap();
        assert_eq!(memory.corrections.len(), 1);
        // math: +3에서 삭제분 2를 되돌려 +1, general: -1에서 +1 되돌려 행 삭제.
        assert_eq!(weight_of(&memory, "math"), Some(1.0));
        assert_eq!(weight_of(&memory, "general"), None);
        assert_eq!(weight_of(&memory, "qa:knowledge"), Some(-0.5));

        let cleared = memory_clear(&db).unwrap();
        assert_eq!(cleared.deleted_corrections, 1);
        assert!(cleared.deleted_preferences >= 1);
        let memory = memory_get(&db).unwrap();
        assert!(memory.corrections.is_empty());
        assert!(memory.preferences.is_empty());
        // 온보딩은 학습 삭제와 분리돼 유지된다.
        assert_eq!(
            onboarding_get(&db).unwrap(),
            Onboarding {
                done: true,
                step: 3,
                provider: Some("ollama".to_string()),
            }
        );
        // 빈 상태 재삭제도 오류가 아니다.
        assert_eq!(memory_clear(&db).unwrap().deleted_corrections, 0);
    }

    #[test]
    fn preference_set_clamps_and_zero_deletes() {
        let db = Db::open_in_memory().unwrap();
        memory_preference_set(&db, "game:design", 3.0).unwrap();
        memory_preference_set(&db, "math", 999.0).unwrap();
        let memory = memory_get(&db).unwrap();
        assert_eq!(weight_of(&memory, "game:design"), Some(3.0));
        assert_eq!(
            weight_of(&memory, "math"),
            Some(PREFERENCE_WEIGHT_LIMIT),
            "상한으로 잘린다"
        );
        memory_preference_set(&db, "game:design", 0.0).unwrap();
        assert_eq!(weight_of(&memory_get(&db).unwrap(), "game:design"), None);
        assert!(memory_preference_set(&db, "no:such", 1.0).is_err());
        assert!(memory_preference_set(&db, "math", f64::NAN).is_err());
    }

    #[test]
    fn adjustment_threshold_rerank_and_reason() {
        let db = Db::open_in_memory().unwrap();
        // 2회까지는 자동 뒤집기 없음(오학습 방지).
        memory_correct(&db, "general", "writing:blog").unwrap();
        memory_correct(&db, "general", "writing:blog").unwrap();
        let applied = adjusted_code(&db, "general").unwrap();
        assert!(!applied.adjusted);
        assert_eq!(applied.code, "general");

        // 후보 재정렬은 1회 수정부터 반영된다.
        let memory = memory_get(&db).unwrap();
        let candidates = vec![
            ("general".to_string(), 0.50),
            ("writing:blog".to_string(), 0.45),
        ];
        let reranked = rerank_candidates(&candidates, &memory, "general");
        assert_eq!(reranked[0].0, "writing:blog", "{reranked:?}");
        assert!(score_adjustment(&memory, "general", "writing:blog") > 0.3);
        assert!(score_adjustment(&memory, "general", "general") < 0.0);

        // 3회째부터 자동 반영 + 이유 표시.
        memory_correct(&db, "general", "writing:blog").unwrap();
        let applied = adjusted_code(&db, "general").unwrap();
        assert!(applied.adjusted);
        assert_eq!(applied.code, "writing:blog");
        assert_eq!(applied.original_code, "general");
        assert!(applied.reason.contains("3회"), "{}", applied.reason);
        // 다른 원래 코드에는 영향이 없다.
        assert!(!adjusted_code(&db, "math").unwrap().adjusted);
        assert!(adjusted_code(&db, "no:such").is_err());
    }

    #[test]
    fn manual_weight_at_cap_survives_correction_delete() {
        // 상한 수동값 + 학습분은 총합이 상한에 잘리지만, 기록 삭제 후
        // 수동값 10.0이 그대로 남아야 한다(옛 방식은 9.0으로 훼손).
        let db = Db::open_in_memory().unwrap();
        memory_preference_set(&db, "math", PREFERENCE_WEIGHT_LIMIT).unwrap();
        let correction = memory_correct(&db, "general", "math").unwrap();
        assert_eq!(
            weight_of(&memory_get(&db).unwrap(), "math"),
            Some(PREFERENCE_WEIGHT_LIMIT)
        );
        assert_eq!(memory_delete(&db, correction.id).unwrap(), 1);
        let memory = memory_get(&db).unwrap();
        assert_eq!(
            weight_of(&memory, "math"),
            Some(PREFERENCE_WEIGHT_LIMIT),
            "상한 수동값 보존"
        );
        assert_eq!(weight_of(&memory, "general"), None);

        // 하한 수동값이 원래 분야 쪽인 경우도 마찬가지다.
        let db = Db::open_in_memory().unwrap();
        memory_preference_set(&db, "general", -PREFERENCE_WEIGHT_LIMIT).unwrap();
        let correction = memory_correct(&db, "general", "writing:blog").unwrap();
        assert_eq!(
            weight_of(&memory_get(&db).unwrap(), "general"),
            Some(-PREFERENCE_WEIGHT_LIMIT)
        );
        assert_eq!(memory_delete(&db, correction.id).unwrap(), 1);
        let memory = memory_get(&db).unwrap();
        assert_eq!(
            weight_of(&memory, "general"),
            Some(-PREFERENCE_WEIGHT_LIMIT),
            "하한 수동값 보존"
        );
        assert_eq!(weight_of(&memory, "writing:blog"), None);

        // 상한 직전에서 여러 번 쌓여 잘린 경우도 삭제하면 원래 수동값으로 돌아온다.
        let db = Db::open_in_memory().unwrap();
        memory_preference_set(&db, "math", 9.0).unwrap();
        let correction = memory_correct(&db, "general", "math").unwrap();
        memory_correct(&db, "general", "math").unwrap();
        assert_eq!(
            weight_of(&memory_get(&db).unwrap(), "math"),
            Some(PREFERENCE_WEIGHT_LIMIT)
        );
        assert_eq!(memory_delete(&db, correction.id).unwrap(), 1);
        assert_eq!(weight_of(&memory_get(&db).unwrap(), "math"), Some(9.0));

        // 학습 뒤에 설정한 수동값도 기록 삭제에 훼손되지 않는다.
        let db = Db::open_in_memory().unwrap();
        let correction = memory_correct(&db, "general", "math").unwrap();
        memory_correct(&db, "general", "math").unwrap();
        memory_preference_set(&db, "math", 5.0).unwrap();
        assert_eq!(weight_of(&memory_get(&db).unwrap(), "math"), Some(7.0));
        assert_eq!(memory_delete(&db, correction.id).unwrap(), 1);
        assert_eq!(weight_of(&memory_get(&db).unwrap(), "math"), Some(5.0));
    }

    #[test]
    fn legacy_mixed_weight_is_split_without_changing_total() {
        // preference_manual이 없는 옛 DB: 총합에 학습분이 섞여 있다.
        // 첫 접근 때 분리 이전해도 표시 총합은 그대로여야 하고(이중 계산 금지),
        // 이후 기록 삭제는 수동 성분만 남겨야 한다.
        let db = Db::open_in_memory().unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO preferences(code, weight, updated_at) VALUES(?1, ?2, ?3)",
                ("math", 10.0, "2026-01-01T00:00:00Z"),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO corrections(from_code, to_code, count, updated_at)
                 VALUES(?1, ?2, ?3, ?4)",
                ("general", "math", 1, "2026-01-01T00:00:00Z"),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO preferences(code, weight, updated_at) VALUES(?1, ?2, ?3)",
                ("writing:blog", 7.0, "2026-01-01T00:00:00Z"),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO corrections(from_code, to_code, count, updated_at)
                 VALUES(?1, ?2, ?3, ?4)",
                ("qa:knowledge", "writing:blog", 2, "2026-01-01T00:00:00Z"),
            )
            .unwrap();
        }
        let memory = memory_get(&db).unwrap();
        assert_eq!(weight_of(&memory, "math"), Some(10.0), "이전 후 총합 유지");
        assert_eq!(weight_of(&memory, "writing:blog"), Some(7.0));
        for correction in &memory.corrections {
            assert_eq!(memory_delete(&db, correction.id).unwrap(), 1);
        }
        let memory = memory_get(&db).unwrap();
        assert_eq!(
            weight_of(&memory, "math"),
            Some(10.0),
            "상한에 잘렸던 옛 수동값 보존"
        );
        assert_eq!(
            weight_of(&memory, "writing:blog"),
            Some(5.0),
            "총합 7에서 학습분 2를 뺀 수동 성분"
        );
    }

    #[test]
    fn apply_adjustment_tie_keeps_first_recent_correction() {
        // memory_get 정렬(횟수·최근순)에서 앞쪽이 최근 수정이다.
        // 동점이면 마지막이 아니라 첫 최대값(최근)을 골라야 한다.
        let correction = |id: i64, to_code: &str, count: i64| Correction {
            id,
            from_code: "general".to_string(),
            to_code: to_code.to_string(),
            from_label: "일반 대화".to_string(),
            to_label: label_of(to_code).to_string(),
            count,
            updated_at: "2026-01-01T00:00:00Z".to_string(),
        };
        let tied = MemoryView {
            corrections: vec![correction(2, "writing:blog", 3), correction(1, "math", 3)],
            preferences: Vec::new(),
        };
        let applied = apply_adjustment("general", &tied);
        assert!(applied.adjusted);
        assert_eq!(applied.code, "writing:blog", "동점은 최근 항목 유지");

        // 횟수가 더 많은 항목이 뒤에 있으면 그쪽이 이긴다.
        let untied = MemoryView {
            corrections: vec![correction(2, "writing:blog", 3), correction(1, "math", 4)],
            preferences: Vec::new(),
        };
        assert_eq!(apply_adjustment("general", &untied).code, "math");
    }

    #[test]
    fn once_key_makes_correction_idempotent() {
        // AR2+BW2: 같은 전송 키 재호출(토글·재시도·이중 호출)은 다시 쌓지 않는다.
        let db = Db::open_in_memory().unwrap();
        let first =
            memory_correct_once(&db, "general", "writing:blog", Some("send-aaa-1")).unwrap();
        for _ in 0..5 {
            let again =
                memory_correct_once(&db, "general", "writing:blog", Some("send-aaa-1")).unwrap();
            assert_eq!(again.count, 1, "같은 키는 멱등");
            assert_eq!(again.id, first.id);
        }
        let memory = memory_get(&db).unwrap();
        assert_eq!(
            weight_of(&memory, "writing:blog"),
            Some(1.0),
            "가중치 부풀림 없음"
        );
        assert_eq!(weight_of(&memory, "general"), Some(-0.5));
        // 서로 다른 전송(다른 키)은 정상적으로 쌓인다.
        let second =
            memory_correct_once(&db, "general", "writing:blog", Some("send-bbb-2")).unwrap();
        assert_eq!(second.count, 2);
        // 키를 다른 쌍에 재사용하면 거부하고 아무것도 쌓지 않는다.
        assert!(memory_correct_once(&db, "general", "math", Some("send-aaa-1")).is_err());
        assert_eq!(memory_get(&db).unwrap().corrections.len(), 1);
        // 키 형식 검증.
        assert!(memory_correct_once(&db, "general", "math", Some("x")).is_err());
        assert!(memory_correct_once(&db, "general", "math", Some("bad key!")).is_err());
        // 교정 기록을 지우면 키도 지워져 같은 키로 다시 기록할 수 있다.
        assert_eq!(memory_delete(&db, first.id).unwrap(), 1);
        let reborn =
            memory_correct_once(&db, "general", "writing:blog", Some("send-aaa-1")).unwrap();
        assert_eq!(reborn.count, 1);
        // 전부삭제 뒤에도 키가 남아 기록을 막지 않는다.
        memory_clear(&db).unwrap();
        let after_clear =
            memory_correct_once(&db, "general", "writing:blog", Some("send-aaa-1")).unwrap();
        assert_eq!(after_clear.count, 1);
    }

    #[test]
    fn preference_delete_removes_manual_only_and_zero_total_stays_visible() {
        // AR2+BW2: 선호 가중치 개별 해제(수동 성분만), 학습 성분은 남는다.
        let db = Db::open_in_memory().unwrap();
        memory_preference_set(&db, "math", 2.0).unwrap();
        memory_correct(&db, "general", "math").unwrap();
        let memory = memory_get(&db).unwrap();
        let math = memory
            .preferences
            .iter()
            .find(|p| p.code == "math")
            .unwrap();
        assert_eq!(
            (math.weight, math.manual_weight, math.learned_weight),
            (3.0, 2.0, 1.0)
        );

        let result = memory_preference_delete(&db, "math").unwrap();
        assert_eq!(result.deleted, 1);
        assert_eq!(
            (result.weight, result.manual_weight, result.learned_weight),
            (1.0, 0.0, 1.0)
        );
        // 다시 해제하면 지울 수동 성분이 없어 0건(오류 아님), 학습분 유지.
        assert_eq!(memory_preference_delete(&db, "math").unwrap().deleted, 0);
        assert_eq!(weight_of(&memory_get(&db).unwrap(), "math"), Some(1.0));
        assert!(memory_preference_delete(&db, "no:such").is_err());

        // 총합 0 상쇄(수동 -1 + 학습 +1)여도 성분이 보이며 해제할 수 있다.
        let db = Db::open_in_memory().unwrap();
        memory_preference_set(&db, "math", -1.0).unwrap();
        memory_correct(&db, "general", "math").unwrap();
        let memory = memory_get(&db).unwrap();
        let math = memory
            .preferences
            .iter()
            .find(|p| p.code == "math")
            .expect("총합 0이어도 성분이 있으면 표시");
        assert_eq!(
            (math.weight, math.manual_weight, math.learned_weight),
            (0.0, -1.0, 1.0)
        );
        // 전부삭제 건수는 화면 표시 건수와 같은 기준이다.
        let shown = memory.preferences.len() as i64;
        assert_eq!(memory_clear(&db).unwrap().deleted_preferences, shown);
    }

    #[test]
    fn adjustment_chains_learned_flip_then_manual_correction() {
        // AR2+BW2: A→B 학습이 적용된 화면을 보고 B→C로 고친 교정도
        // 실제로 적용돼야 표시와 적용이 일치한다.
        let db = Db::open_in_memory().unwrap();
        for _ in 0..3 {
            memory_correct(&db, "general", "writing:blog").unwrap();
        }
        for _ in 0..3 {
            memory_correct(&db, "writing:blog", "math").unwrap();
        }
        let applied = adjusted_code(&db, "general").unwrap();
        assert!(applied.adjusted);
        assert_eq!(applied.code, "math");
        assert_eq!(applied.original_code, "general");
        assert!(
            applied.reason.contains("일반 대화 → 블로그 글"),
            "{}",
            applied.reason
        );
        assert!(
            applied.reason.contains("블로그 글 → 수학·계산"),
            "{}",
            applied.reason
        );

        // 순환 교정은 방문한 코드로 되돌아가지 않고 멈춘다.
        let db = Db::open_in_memory().unwrap();
        for _ in 0..3 {
            memory_correct(&db, "general", "math").unwrap();
            memory_correct(&db, "math", "general").unwrap();
        }
        let applied = adjusted_code(&db, "general").unwrap();
        assert_eq!(applied.code, "math", "순환에서 되돌아가지 않음");
    }

    #[test]
    fn memory_tables_have_no_prompt_body_column() {
        // 본문 저장 금지를 스키마 수준에서 고정한다.
        let db = Db::open_in_memory().unwrap();
        // preference_manual은 첫 메모리 접근 때, correction_once_keys는
        // 멱등 기록 때 생긴다.
        memory_get(&db).unwrap();
        memory_correct_once(&db, "general", "math", Some("send-schema-1")).unwrap();
        let conn = db.lock_conn().unwrap();
        for table in [
            "corrections",
            "preferences",
            "preference_manual",
            "correction_once_keys",
            "onboarding",
        ] {
            let mut stmt = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap();
            let columns: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(!columns.is_empty(), "{table} 테이블 없음");
            for column in &columns {
                for banned in ["prompt", "body", "text", "preview"] {
                    assert!(
                        !column.contains(banned),
                        "{table}.{column} 본문성 컬럼 금지"
                    );
                }
            }
        }
    }

    #[test]
    fn pure_reads_do_not_take_write_lock() {
        // AS2: 다른 연결이 BEGIN IMMEDIATE 쓰기 잠금을 잡고 있어도
        // 순수 조회(memory_get·onboarding_get)는 읽기 스냅샷으로
        // 동작한다(이전에는 조회도 쓰기 잠금을 잡아 막혔다).
        // DT2: pid 고정명 충돌 방지(pid+나노초).
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pickzero-memory-read-test-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("memory.db");
        let db = Db::open(&path).unwrap();
        // preference_manual 분리 이전을 먼저 끝내 읽기 경로로 만든다.
        let _ = memory_get(&db).unwrap();
        onboarding_set(&db, true, 2, Some("groq")).unwrap();
        let external = rusqlite::Connection::open(&path).unwrap();
        external.execute_batch("BEGIN IMMEDIATE;").unwrap();
        let view = memory_get(&db).unwrap();
        assert!(view.corrections.is_empty());
        assert_eq!(onboarding_get(&db).unwrap().step, 2);
        external.execute_batch("ROLLBACK;").unwrap();
        drop(external);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_get_normalizes_corrupt_stored_types() {
        // DU2: 타입이 손상된 행(TEXT count·BLOB 가중치·빈 updated_at·
        // 미지 코드)이 있어도 조회 전체가 실패하지 않고, 해석 가능한
        // 값만 정규화해 돌려준다.
        let db = Db::open_in_memory().unwrap();
        // preference_manual 분리 이전을 먼저 끝낸다.
        let _ = memory_get(&db).unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO corrections(from_code, to_code, count, updated_at)
                 VALUES('general', 'math', '3', '')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO corrections(from_code, to_code, count, updated_at)
                 VALUES('unknown:code', 'math', 5, '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO corrections(from_code, to_code, count, updated_at)
                 VALUES('math', 'math', 5, '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO preference_manual(code, weight, updated_at)
                 VALUES('math', X'00FF', X'00FF')",
                [],
            )
            .unwrap();
        }
        let view = memory_get(&db).unwrap();
        assert_eq!(view.corrections.len(), 1, "손상 교정 행은 제외");
        assert_eq!(view.corrections[0].count, 3, "TEXT count 정규화");
        let math = view
            .preferences
            .iter()
            .find(|p| p.code == "math")
            .expect("학습 성분 선호 표시");
        assert_eq!(math.learned_weight, 3.0);
        assert_eq!(math.manual_weight, 0.0, "BLOB 가중치는 0으로 정규화");
        // 빈 updated_at은 전체 오류가 아니라 빈 값 폴백으로 남는다.
        assert_eq!(math.updated_at, "");
        // 삭제 경로도 타입 손상 행에서 막히지 않는다.
        assert_eq!(memory_delete(&db, view.corrections[0].id).unwrap(), 1);
    }

    #[test]
    fn preference_updated_at_falls_back_to_correction_time() {
        // DU2: 표시 행·수동 행에 시각이 없어도 관련 교정의 최근
        // 갱신 시각으로 폴백해 빈 updated_at을 내보내지 않는다.
        let db = Db::open_in_memory().unwrap();
        let _ = memory_get(&db).unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO corrections(from_code, to_code, count, updated_at)
                 VALUES('general', 'math', 2, '2026-02-02T00:00:00Z')",
                [],
            )
            .unwrap();
        }
        let view = memory_get(&db).unwrap();
        let math = view
            .preferences
            .iter()
            .find(|p| p.code == "math")
            .expect("학습 성분 선호 표시");
        assert_eq!(math.updated_at, "2026-02-02T00:00:00Z");
    }

    #[test]
    fn non_finite_manual_with_learned_keeps_memory_consistent_em2() {
        // EM2 결함2: 비유한 수동값 + 학습 성분이 있어도 총합과 성분
        // 합이 일치해 분야 기억 전체가 잠기지 않는다.
        let db = Db::open_in_memory().unwrap();
        memory_get(&db).unwrap();
        {
            let conn = db.lock_conn().unwrap();
            conn.execute(
                "INSERT INTO preference_manual(code, weight, updated_at)
                 VALUES('math', 9e999, '2026-12-19T00:00:00Z')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO corrections(from_code, to_code, count, updated_at)
                 VALUES('general', 'math', 2, '2026-12-19T00:00:00Z')",
                [],
            )
            .unwrap();
        }
        let memory = memory_get(&db).unwrap();
        let pref = memory
            .preferences
            .iter()
            .find(|p| p.code == "math")
            .expect("손상 행도 표시 유지");
        assert_eq!(pref.manual_weight, 0.0);
        assert_eq!(pref.learned_weight, 2.0);
        assert_eq!(pref.weight, 2.0, "총합 = 성분 합(프론트 검증 통과 모양)");
        // 전부 지우기 경로도 동작한다.
        let cleared = memory_clear(&db).unwrap();
        assert!(cleared.deleted_corrections >= 1);
        assert!(memory_get(&db).unwrap().preferences.is_empty());
    }

    #[test]
    fn corrupt_corrections_merge_cap_and_sanitize_em2() {
        // EM2 결함3: 중복 쌍·과대 count·제어문자/과길이 시각이
        // 정규화에서 병합·상한·정제돼 전체 표시를 막지 않는다.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE corrections (id INTEGER, from_code TEXT, to_code TEXT,
                 count INTEGER, updated_at TEXT);
             INSERT INTO corrections VALUES(1,'general','math',600000,'2026-01-01T00:00:00Z');
             INSERT INTO corrections VALUES(2,'general','math',600000,'2026-02-01T00:00:00Z');
             INSERT INTO corrections VALUES(3,'general','code:debug',2000000,'bad\u{0001}time');
             INSERT INTO corrections VALUES(4,'code:debug','math',1,printf('%.*c',100,'x'));
             INSERT INTO corrections VALUES(2,'general','writing:blog',1,'2026-02-01T00:00:00Z');",
        )
        .unwrap();
        let corrections = normalized_corrections(&conn).unwrap();
        assert_eq!(corrections.len(), 4, "중복 쌍 병합");
        let math = corrections
            .iter()
            .find(|c| c.from_code == "general" && c.to_code == "math")
            .unwrap();
        assert_eq!(math.count, 1_000_000, "합산 후 상한");
        assert_eq!(math.id, 2, "최신 행 id 유지");
        assert_eq!(math.updated_at, "2026-02-01T00:00:00Z");
        let coding = corrections
            .iter()
            .find(|c| c.to_code == "code:debug")
            .unwrap();
        assert_eq!(coding.count, 1_000_000, "단일 행 count 상한");
        assert_eq!(coding.updated_at, "", "제어문자 시각 정제");
        let long = corrections
            .iter()
            .find(|c| c.from_code == "code:debug")
            .unwrap();
        assert_eq!(long.updated_at, "", "과길이 시각 정제");
        let ids: std::collections::HashSet<i64> = corrections.iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), corrections.len(), "중복 id 표시 정규화");
        // 학습 성분도 상한 적용 count 기준으로 유도된다.
        assert_eq!(learned_weight(&conn, "code:debug").unwrap(), 999_999.5);
    }
}
