//! 로컬 메모리(3단계): 사용자 수정 학습 + 분야 선호 + 온보딩 상태.
//!
//! 저장하는 것은 분야 코드 쌍·횟수·가중치·온보딩 단계뿐이다.
//! **프롬프트 본문은 절대 저장하지 않는다**(corrections에 본문 컬럼 자체가 없다).
//! 삭제는 항목 단위(`memory_delete`)와 전체(`memory_clear`)를 모두 제공한다.
//!
//! ## 사용자 수정 학습 적용 지점(코디네이터 연결용)
//! 1. 사용자가 판정 분야를 직접 바꾸면 `memory_correct(db, 원래코드, 바꾼코드)`를
//!    한 번 호출한다. 같은 쌍이 반복되면 count가 쌓이고, preferences 가중치도
//!    함께 움직인다(바꾼 분야 +1.0, 원래 분야 -0.5).
//! 2. 후보 목록(코드, 점수)이 있는 경로에서는 `rerank_candidates`로
//!    `score_adjustment`를 더해 순서를 다시 매긴다. 수정 1회부터 반영된다.
//! 3. 후보 없이 최종 코드 하나만 있는 경로에서는 `adjusted_code`를 쓴다.
//!    본문을 저장하지 않아 수정이 어떤 문맥이었는지 알 수 없으므로,
//!    같은 쌍 수정이 `AUTO_FLIP_THRESHOLD`(3회) 이상 쌓였을 때만 자동으로
//!    뒤집는다. 1~2회 수정으로 모든 판정을 뒤집으면 오학습이 된다.
//!    뒤집힌 경우에도 화면에는 원래 판정과 학습 적용 사실을 함께 보여줄 것
//!    (`AdjustedCode`가 원래 코드·이유를 담는다).

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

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
    pub weight: f64,
    pub updated_at: String,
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
        Err(invalid(format!(
            "알 수 없는 분야 코드입니다({what}): {code}"
        )))
    }
}

fn clamp_weight(weight: f64) -> f64 {
    if !weight.is_finite() {
        return 0.0;
    }
    weight.clamp(-PREFERENCE_WEIGHT_LIMIT, PREFERENCE_WEIGHT_LIMIT)
}

/// preferences 한 행의 가중치를 delta만큼 움직인다. 0에 닿으면 행을 지운다.
/// 호출자는 이미 연결 잠금을 쥐고 있어야 한다.
fn bump_preference(conn: &Connection, code: &str, delta: f64) -> ApiResult<()> {
    let current: Option<f64> = conn
        .query_row(
            "SELECT weight FROM preferences WHERE code=?1",
            params![code],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| internal(e.to_string()))?;
    let next = clamp_weight(current.unwrap_or(0.0) + delta);
    if next.abs() < f64::EPSILON {
        conn.execute("DELETE FROM preferences WHERE code=?1", params![code])
            .map_err(|e| internal(e.to_string()))?;
    } else {
        conn.execute(
            "INSERT INTO preferences(code, weight, updated_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(code) DO UPDATE SET weight=?2, updated_at=?3",
            params![code, next, now_iso()],
        )
        .map_err(|e| internal(e.to_string()))?;
    }
    Ok(())
}

// ---- 온보딩 ----

pub fn onboarding_get(db: &Db) -> ApiResult<Onboarding> {
    let conn = db.lock_conn()?;
    let row = conn
        .query_row("SELECT done, step FROM onboarding WHERE id=1", [], |row| {
            Ok(Onboarding {
                done: row.get::<_, i64>(0)? != 0,
                step: row.get(1)?,
            })
        })
        .optional()
        .map_err(|e| internal(e.to_string()))?;
    Ok(row.unwrap_or_default())
}

pub fn onboarding_set(db: &Db, done: bool, step: i64) -> ApiResult<Onboarding> {
    if !(0..=100).contains(&step) {
        return Err(invalid(format!(
            "온보딩 단계가 범위를 벗어났습니다: {step}"
        )));
    }
    let conn = db.lock_conn()?;
    conn.execute(
        "INSERT INTO onboarding(id, done, step, updated_at) VALUES(1, ?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET done=?1, step=?2, updated_at=?3",
        params![done as i64, step, now_iso()],
    )
    .map_err(|e| internal(e.to_string()))?;
    Ok(Onboarding { done, step })
}

// ---- 수정 학습·선호 ----

/// 사용자가 판정을 from_code에서 to_code로 바꿨음을 기록한다.
/// 본문은 받지 않으며 저장하지도 않는다. 갱신된 수정 행을 돌려준다.
pub fn memory_correct(db: &Db, from_code: &str, to_code: &str) -> ApiResult<Correction> {
    validate_code(from_code, "원래 분야")?;
    validate_code(to_code, "바꾼 분야")?;
    if from_code == to_code {
        return Err(invalid("같은 분야로의 수정은 기록하지 않습니다."));
    }
    let conn = db.lock_conn()?;
    conn.execute(
        "INSERT INTO corrections(from_code, to_code, count, updated_at)
         VALUES(?1, ?2, 1, ?3)
         ON CONFLICT(from_code, to_code)
         DO UPDATE SET count=count+1, updated_at=?3",
        params![from_code, to_code, now_iso()],
    )
    .map_err(|e| internal(e.to_string()))?;
    bump_preference(&conn, to_code, 1.0)?;
    bump_preference(&conn, from_code, -0.5)?;
    correction_row(&conn, from_code, to_code)?
        .ok_or_else(|| internal("수정 기록을 다시 읽지 못했습니다."))
}

fn correction_row(
    conn: &Connection,
    from_code: &str,
    to_code: &str,
) -> ApiResult<Option<Correction>> {
    conn.query_row(
        "SELECT id, from_code, to_code, count, updated_at FROM corrections
         WHERE from_code=?1 AND to_code=?2",
        params![from_code, to_code],
        |row| {
            let from: String = row.get(1)?;
            let to: String = row.get(2)?;
            Ok(Correction {
                id: row.get(0)?,
                from_label: label_of(&from).to_string(),
                to_label: label_of(&to).to_string(),
                from_code: from,
                to_code: to,
                count: row.get(3)?,
                updated_at: row.get(4)?,
            })
        },
    )
    .optional()
    .map_err(|e| internal(e.to_string()))
}

/// 분야 선호 가중치를 직접 설정한다(온보딩 관심 분야 선택 등).
/// weight가 0이면 행을 지운다. 범위는 ±PREFERENCE_WEIGHT_LIMIT로 자른다.
pub fn memory_preference_set(db: &Db, code: &str, weight: f64) -> ApiResult<()> {
    validate_code(code, "선호 분야")?;
    if !weight.is_finite() {
        return Err(invalid("선호 가중치는 숫자여야 합니다."));
    }
    let conn = db.lock_conn()?;
    let weight = clamp_weight(weight);
    if weight.abs() < f64::EPSILON {
        conn.execute("DELETE FROM preferences WHERE code=?1", params![code])
            .map_err(|e| internal(e.to_string()))?;
    } else {
        conn.execute(
            "INSERT INTO preferences(code, weight, updated_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(code) DO UPDATE SET weight=?2, updated_at=?3",
            params![code, weight, now_iso()],
        )
        .map_err(|e| internal(e.to_string()))?;
    }
    Ok(())
}

pub fn memory_get(db: &Db) -> ApiResult<MemoryView> {
    let conn = db.lock_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT id, from_code, to_code, count, updated_at FROM corrections
             ORDER BY count DESC, updated_at DESC, id DESC",
        )
        .map_err(|e| internal(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            let from: String = row.get(1)?;
            let to: String = row.get(2)?;
            Ok(Correction {
                id: row.get(0)?,
                from_label: label_of(&from).to_string(),
                to_label: label_of(&to).to_string(),
                from_code: from,
                to_code: to,
                count: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })
        .map_err(|e| internal(e.to_string()))?;
    let mut corrections = Vec::new();
    for row in rows {
        corrections.push(row.map_err(|e| internal(e.to_string()))?);
    }
    drop(stmt);

    let mut stmt = conn
        .prepare(
            "SELECT code, weight, updated_at FROM preferences
             ORDER BY weight DESC, code ASC",
        )
        .map_err(|e| internal(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            let code: String = row.get(0)?;
            Ok(Preference {
                label: label_of(&code).to_string(),
                code,
                weight: row.get(1)?,
                updated_at: row.get(2)?,
            })
        })
        .map_err(|e| internal(e.to_string()))?;
    let mut preferences = Vec::new();
    for row in rows {
        preferences.push(row.map_err(|e| internal(e.to_string()))?);
    }
    Ok(MemoryView {
        corrections,
        preferences,
    })
}

/// 수정 기록 한 건을 지운다. 그 기록이 만든 선호 가중치도 함께 되돌린다.
/// 지운 행 수를 돌려준다(없는 id면 0, 오류 아님).
pub fn memory_delete(db: &Db, id: i64) -> ApiResult<i64> {
    let conn = db.lock_conn()?;
    let row: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT from_code, to_code, count FROM corrections WHERE id=?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|e| internal(e.to_string()))?;
    let Some((from_code, to_code, count)) = row else {
        return Ok(0);
    };
    let deleted = conn
        .execute("DELETE FROM corrections WHERE id=?1", params![id])
        .map_err(|e| internal(e.to_string()))?;
    if deleted > 0 {
        bump_preference(&conn, &to_code, -(count as f64))?;
        bump_preference(&conn, &from_code, 0.5 * count as f64)?;
    }
    Ok(deleted as i64)
}

/// 학습 기록 전체 삭제(수정 쌍 + 선호 가중치). 온보딩 상태는 건드리지 않는다
/// (초기화하려면 `onboarding_set(db, false, 0)`).
pub fn memory_clear(db: &Db) -> ApiResult<MemoryClearResult> {
    let conn = db.lock_conn()?;
    let deleted_corrections = conn
        .execute("DELETE FROM corrections", [])
        .map_err(|e| internal(e.to_string()))? as i64;
    let deleted_preferences = conn
        .execute("DELETE FROM preferences", [])
        .map_err(|e| internal(e.to_string()))? as i64;
    Ok(MemoryClearResult {
        deleted_corrections,
        deleted_preferences,
    })
}

// ---- 학습 적용(순수 함수 + DB 편의 함수) ----

/// 후보 분야 점수에 더할 학습 보정값.
/// - 원래 판정(base)에서 이 후보로 바꾼 수정: 회당 +0.15(최대 5회분)
/// - 이 후보에서 원래 판정으로 바꾼 수정(반대 방향): 회당 -0.15(최대 5회분)
/// - 분야 선호 가중치: ×0.02(가중치 ±10이면 ±0.2)
///
/// 후보 점수 척도가 다르면 코디네이터가 배율을 조정해 쓸 것.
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
    let best = memory
        .corrections
        .iter()
        .filter(|c| c.from_code == base_code && c.count >= AUTO_FLIP_THRESHOLD)
        .max_by_key(|c| c.count);
    match best {
        Some(correction) => AdjustedCode {
            code: correction.to_code.clone(),
            label: label_of(&correction.to_code).to_string(),
            original_code: base_code.to_string(),
            adjusted: true,
            reason: format!(
                "수정 학습 {}회: {} → {}",
                correction.count,
                label_of(base_code),
                label_of(&correction.to_code)
            ),
        },
        None => AdjustedCode {
            code: base_code.to_string(),
            label: label_of(base_code).to_string(),
            original_code: base_code.to_string(),
            adjusted: false,
            reason: String::new(),
        },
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
        let set = onboarding_set(&db, false, 2).unwrap();
        assert_eq!(
            set,
            Onboarding {
                done: false,
                step: 2
            }
        );
        assert_eq!(onboarding_get(&db).unwrap(), set);
        onboarding_set(&db, true, 3).unwrap();
        assert_eq!(
            onboarding_get(&db).unwrap(),
            Onboarding {
                done: true,
                step: 3
            }
        );
        assert!(onboarding_set(&db, true, -1).is_err());
        assert!(onboarding_set(&db, true, 101).is_err());
        // 실패한 설정은 기존 값을 바꾸지 않는다.
        assert_eq!(onboarding_get(&db).unwrap().step, 3);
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
        onboarding_set(&db, true, 3).unwrap();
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
                step: 3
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
    fn memory_tables_have_no_prompt_body_column() {
        // 본문 저장 금지를 스키마 수준에서 고정한다.
        let db = Db::open_in_memory().unwrap();
        let conn = db.lock_conn().unwrap();
        for table in ["corrections", "preferences", "onboarding"] {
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
}
