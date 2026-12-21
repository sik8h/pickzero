// PickZero 프론트 계약 타입·내장 폴백 표 (0.6.7).
// 백엔드 IPC 계약 원본은 ../CONTRACT.md입니다. fields IPC가 있으면 그 표를 쓰고,
// 없으면 아래 내장 24분야 표로 폴백합니다.
// 이 파일은 화면용 관대 계약입니다(이름 축약·구버전/모의 대비 선택 필드).
// Rust 구조체의 엄격한 1:1 미러는 ipc.generated.ts(자동 생성)이며,
// 둘의 드리프트는 app/scripts/check_ipc_types.py가 기계 대조합니다.
export const APP_VERSION = "0.6.7";
/** 평가 기준 버전(CX2): 앱 버전과 별개다. 실백엔드 eval.rs
 * EVAL_VERSION 표기를 미러링하며, 모의 eval 응답도 이 값을 쓴다.
 * 평가 구성이 바뀌어 백엔드 표기가 오르면 여기도 함께 올린다. */
export const EVAL_VERSION = "eval-v1.7";

/* ---------- 계약 타입 ---------- */
export interface AppInfo { version: string; os: string; mock: boolean;
  /** 환경변수(FREEAIHUB_MOCK)로 켜진 모의인지(구버전·모의 대비 선택).
   * DB 설정 모의와 구분해 모의 토글 잠금·사유 표시에 씁니다. */
  mock_env?: boolean; manifest_warning?: string | null;
  /** 분류 모델 로드 실패로 규칙층만 동작 중이면 true(구버전·모의 대비 선택). */
  classifier_degraded?: boolean;
  /** 시작 자가복구 실패 배너 문구(정상 시 null, 구버전·모의 대비 선택). */
  db_repair_warning?: string | null }
export interface Provider {
  id: string; name: string; note: string; key_url: string; base_url: string; model: string;
  /** 매니페스트 기본 주소·모델과 저장 여부(저장값·기본값 구분 표시용).
   * 구버전·모의 응답 대비 선택 필드이며 없으면 구분 불가로 표시합니다. */
  default_base_url?: string; default_model?: string;
  base_url_saved?: boolean; model_saved?: boolean;
  connected: boolean; last4: string | null;
  /** 키 저장소와 DB 연결 표시의 일치 상태(FI 감사·EA2). 구버전·모의 대비 선택.
   * saved=표시·키 모두 있고 끝자리 일치, missing=표시만 있고 키 없음,
   * orphan=키만 있고 표시 없음(연결 해제로 삭제 가능),
   * mismatch=표시와 저장 키 끝자리가 다름,
   * none=둘 다 없음(ollama 키 없음 연결 포함), unknown=읽기 실패
   * 확인 불가(로컬·키 표시 유무 무관, EL2). */
  key_state?: "saved" | "missing" | "orphan" | "mismatch" | "none" | "unknown";
  /** 정본 freeTier=conditional 업체만 true입니다. 격리는 여기에
   * 섞지 않고 manifest_warning·excluded_kind로 따로 표시합니다. */
  conditional: boolean;
  /** 로컬 판정 정본(id=ollama만, 격리 중에도 true). */
  local: boolean;
  disabled_reason: string | null; cooldown_until: string | null;
  today_count: number; rpd_limit: number | null;
  /** 경계 적용 일간 사용량(사전검사·한도 화면과 같은 기준). rpd_limit은
   * 자체 상한 포함 유효 한도이며 차단 상태는 0입니다. */
  rpd_used?: number; rpd_limit_is_self_cap?: boolean;
  /** 하루 한도 근거(official|self_cap|conservative|unknown|
   * not_applicable, CU2). 한도 화면과 같은 판정이며, 구버전·모의
   * 대비 선택 필드입니다(없으면 미확인으로 표시). */
  rpd_limit_origin?: string;
  /** 매니페스트 격리·폴백 경고(정상 시 null, CU2). 한도 화면과 같은 값. */
  manifest_warning?: string | null;
  /** verifiedAt 30일 초과 재확인 고지(차단 아님, 정상 시 null).
   * 격리·폴백 경고와 분리해 폴백 오표시를 막습니다(RQ 결함1). */
  manifest_notice?: string | null;
  /** 매니페스트 warnings 코드(예: auto-charge-risk). 업체 화면에 표시합니다. */
  warnings?: string[] | null;
  /** 지금 호출 불가 종류 코드(null=호출 가능, needs_confirm=조건부 확인 대기).
   * 홈·비교 전송 가능 판정의 단일 기준입니다(구버전·모의 대비 선택). */
  excluded_kind?: string | null;
  excluded_reason?: string | null;
}
export interface ClassifyResult {
  code: string; label: string; confidence: number; tags: string[]; evidence: string[];
  /** 교정 학습 뒤집힘 구조화 값(DZ2). true면 confidence는
   * learned_from_code 분야에 대한 값이고 code 분야에는 확신도가
   * 없습니다. evidence 문자열로 추론하지 않습니다. 구버전·모의
   * 응답 대비 선택 필드이며, 없거나 형식이 어긋나면 화면은
   * 확신도 귀속을 미확인으로 표시합니다. */
  learned_flip?: boolean;
  learned_from_code?: string | null;
  learned_from_label?: string | null;
}
export interface Candidate {
  /** 업체 id(고정 대조 기준, EE2 결함2). name은 표시 전용이다. */
  provider: string; name: string; model: string; score: number; connected: boolean;
  excluded_reason?: string | null;
  /** 제외 종류 코드. 동시 비교 포함은 needs_confirm만 허용합니다. */
  excluded_kind?: string | null;
}
export interface RoutePreview { specialty: string; label: string; tags: string[]; candidates: Candidate[] }
export interface Attempt {
  provider: string; name: string; model: string; status: string; message: string;
  /** 실패·차단 시도의 오류 코드(성공·구버전·모의 일부는 null/없음).
   * 전 후보 실패 시 최종 오류 변환의 근거입니다(AD2). */
  error_code?: string | null;
  latency_ms: number;
}
export interface Answer {
  provider: string; name: string; model: string; text: string; latency_ms: number;
  /** 업체 종료 사유 원문(stop·length 등). length 계열이면 잘린 부분 답변입니다. */
  finish_reason?: string | null;
}
export interface ChatResult {
  specialty: string; label: string; tags: string[]; attempts: Attempt[]; answers: Answer[];
  /** 이어묻기 대화 id(0.6.0 선택 필드). 없으면 프론트가 만든 id를 유지합니다. */
  conversation_id?: string | null;
}
export interface Quota {
  provider: string; name: string; today_count: number; rpd_limit: number | null; percent: number | null;
  /** 경계 적용 일간 사용량(막대·합산·메뉴 단일 기준). rpd_limit은 자체
   * 상한 포함 유효 한도(차단 상태 0), local은 내 PC 로컬 업체 표시입니다. */
  rpd_used?: number; rpd_limit_is_self_cap?: boolean; local?: boolean;
  /** 조건부(무료 보장 없음)·매니페스트 경고 코드. 한도 화면 배지용이며
   * 구버전·모의 응답 대비 선택 필드입니다(없으면 업체 목록으로 폴백). */
  conditional?: boolean; warnings?: string[] | null;
  disabled_reason: string | null; cooldown_until: string | null; reset_note: string;
  /** 초기화 기준(pacific-midnight|utc-midnight|monthly|none)과 다음
   * 초기화 경계(unix 초, 미확인이면 null). 구버전 응답 대비 선택 필드. */
  reset_kind?: string; next_reset_at?: number | null;
  // 한도 차원 확장 필드(백엔드 통합 완료). 값이 없으면 null로 와서 "정보 없음"으로 표시합니다.
  rpm_limit?: number | null; rpm_used?: number | null;
  tpm_limit?: number | null; tpm_used?: number | null;
  monthly_limit?: number | null; monthly_used?: number | null;
  tpd_limit?: number | null; tpd_used?: number | null;
  neurons_limit?: number | null;
  /** 월간 토큰·누적 토큰 자체 상한(Cohere·Cerebras). 없으면 null. */
  monthly_tokens_limit?: number | null; monthly_tokens_used?: number | null;
  cumulative_tokens_limit?: number | null; cumulative_tokens_used?: number | null;
  /** 차원별 한도 근거: official|self_cap|conservative|unknown|not_applicable.
   * conservative는 확정값이 아닌 보수값입니다(Groq 표기 충돌,
   * SambaNova 모델별 공식 수치의 업체 합산 적용). */
  rpd_limit_origin?: string; rpm_limit_origin?: string;
  tpm_limit_origin?: string; tpd_limit_origin?: string;
  monthly_limit_origin?: string; monthly_tokens_limit_origin?: string;
  cumulative_tokens_limit_origin?: string; neurons_limit_origin?: string;
  limit_note?: string | null;
  manifest_warning?: string | null;
  /** verifiedAt 30일 초과 재확인 고지(차단 아님, RQ 결함1). */
  manifest_notice?: string | null;
  warning?: boolean | null;
}
export interface Attachment { name: string; text: string }
/** 민감정보 탐지 항목: 종류·라벨·개수만(원문·위치 없음). count는
 * 구버전·모의 응답 대비 선택 필드이며 없으면 1건으로 표시합니다. */
export interface SensitiveFound { kind: string; label: string; count?: number }
export interface StreamPayload {
  request_id: string; type: "delta" | "attempt" | "done" | "error";
  /** 업체 id(표시 이름 아님, EE2 결함2). 구버전은 이름일 수 있어 화면이
   * id 조회 실패 시 값을 그대로 표시한다. */
  provider?: string | null; text?: string | null; message?: string | null;
  specialty?: string | null; label?: string | null;
  /** 실제 호출 모델명(분야 label과 분리). 구버전·일부 모의는 없을 수 있습니다. */
  model?: string | null;
  /** done의 업체 종료 사유 원문(length 계열이면 잘린 부분 답변). */
  finish_reason?: string | null;
  conversation_id?: string | null;
}
export interface HistoryItem { id: number; ts: string; specialty: string; provider: string; model: string; status: string; preview: string }
/** history_snapshot 표시 상한(최근 건수). 백엔드 service::history_snapshot의
 * 200과 같은 값입니다. */
export const HISTORY_LIST_LIMIT = 200;
/** history_snapshot 응답: 최근 목록(items, 표시 상한 200건)과 총건수(total)를
 * 한 번의 조회로 함께 받습니다(목록·총건수 시점 어긋남 방지). */
export interface HistorySnapshot { items: HistoryItem[]; total: number }
export interface Settings {
  theme: "dark" | "light" | "system"; save_body: boolean; mock_mode: boolean; privacy_first: boolean;
  /** 개발자 모드(기본 꺼짐). 백엔드 DB에 저장되며, 구버전·모의 응답
   * 대비 선택 필드입니다(없으면 꺼짐으로 봅니다). */
  developer_mode?: boolean;
}
/** fields IPC 항목(0.6.0). 배열·{fields:[]}·[code,label] 튜플 응답을 모두 정규화합니다. */
export interface FieldInfo { code: string; label: string; description?: string | null }
/* ---------- 3단계 계약: 마법사·평가·메모리·MCP ---------- */
export interface Onboarding { done: boolean; step: number;
  /** 마법사에서 고른 업체 id(구버전·모의 대비 선택). 재실행 때 복원합니다. */
  provider?: string | null }
export interface EvalCategory { category: string; label: string; total: number; top1: number; top3: number }
export interface EvalFailure {
  id: string; category: string; expected: string; got: string;
  /** 미러 채점 상위 후보(최대 3개, got이 1위). 모의·구형식 응답에는 없을 수 있습니다. */
  top3_candidates?: string[];
}
export interface EvalSet {
  id?: string; name?: string; label?: string; title?: string;
  /** 분류기 동결 시점(ISO 8601). 동결 기록 없는 옛 세트·모의 응답은 null/없음. */
  frozen_at?: string | null;
  /** 세트 문항 파일 목록. 모의·구형식 응답에는 없을 수 있습니다. */
  question_files?: string[];
  total: number; top1: number; top3: number;
  top1_percent?: number; top3_percent?: number;
  by_category?: EvalCategory[]; failures?: EvalFailure[];
  note?: string | null; status?: string | null; role?: string | null; kind?: string | null;
  final?: boolean;
}
export interface EvalResult {
  version?: string;
  /** 0.6.0 세트 배열 응답. 있으면 세트 단위로 렌더하고, 없으면 아래 구형식 필드로 폴백합니다. */
  sets?: EvalSet[];
  total: number; top1: number; top3: number;
  top1_percent: number; top3_percent: number;
  by_category: EvalCategory[]; failures: EvalFailure[];
  // 기존 홀드아웃 60문항: 분류 2층 개발에 쓰면서 개발셋으로 강등됐다(따로 표시).
  holdout_total: number; holdout_top1: number; holdout_top3: number;
  holdout_top1_percent: number; holdout_top3_percent: number;
  // 홀드아웃2 60문항: 0.3.1 측정 뒤 개발셋으로 강등됐다(참고값).
  holdout2_total: number; holdout2_top1: number; holdout2_top3: number;
  holdout2_top1_percent: number; holdout2_top3_percent: number;
  // 홀드아웃3 60문항: 실측 미달 뒤 개발셋으로 강등됐다(참고값).
  holdout3_total: number; holdout3_top1: number; holdout3_top3: number;
  holdout3_top1_percent: number; holdout3_top3_percent: number;
  // 홀드아웃4 60문항: 실측 미달 뒤 개발셋으로 강등됐다(참고값).
  holdout4_total: number; holdout4_top1: number; holdout4_top3: number;
  holdout4_top1_percent: number; holdout4_top3_percent: number;
  // 홀드아웃5: 개발셋으로 강등된 참고 수치. 합격 판정에 쓰지 않는다.
  // 세트가 없으면 total=0으로 오고 판정을 보류한다.
  holdout5_total: number; holdout5_top1: number; holdout5_top3: number;
  holdout5_top1_percent: number; holdout5_top3_percent: number;
  // 홀드아웃6: 미달 뒤 개발셋으로 강등된 참고 수치.
  holdout6_total: number; holdout6_top1: number; holdout6_top3: number;
  holdout6_top1_percent: number; holdout6_top3_percent: number;
  // 홀드아웃7: 측정 뒤 개발셋으로 강등된 참고 수치.
  holdout7_total: number; holdout7_top1: number; holdout7_top3: number;
  holdout7_top1_percent: number; holdout7_top3_percent: number;
  // 홀드아웃8·9: 측정 뒤 개발셋으로 강등된 참고 수치(합격 판정 아님).
  holdout8_total: number; holdout8_top1: number; holdout8_top3: number;
  holdout8_top1_percent: number; holdout8_top3_percent: number;
  holdout9_total: number; holdout9_top1: number; holdout9_top3: number;
  holdout9_top1_percent: number; holdout9_top3_percent: number;
  /* 홀드아웃10(개발셋 강등)·11(판정 세트)은 최상위 평면 필드가 없고
   * sets 배열 원소로만 옵니다(EvalSetResult에 by_category·failures도
   * 없음). 분야별·실패 표는 최상위 by_category·failures(개발 문항
   * 기준)가 유일한 원본이라 화면이 세트 요약 뒤에 그 표를 렌더합니다. */
}
export interface MemoryCorrection {
  id: number; from_code: string; to_code: string; count: number;
  /** 분야 표시 이름·갱신 시각. 백엔드·모의 모두 항상 보냅니다(memory.rs Correction). */
  from_label: string; to_label: string; updated_at: string;
}
export interface MemoryPreference {
  code: string; label: string;
  /** 표시 총합(수동+학습을 ±10으로 자른 값, 기록용이라 판정·순서에
   * 직접 적용되지 않음). 성분 합이 상한을 넘으면 총합과 어긋나 보입니다. */
  weight: number;
  /** 수동 성분(개별 해제 대상)·교정 학습 성분(교정 삭제 시 소멸). */
  manual_weight: number; learned_weight: number;
  /** 갱신 시각. 백엔드·모의 모두 항상 보냅니다(memory.rs Preference). */
  updated_at: string;
}
export interface MemoryPreferenceDeleteResult {
  deleted: number; code: string; weight: number;
  manual_weight: number; learned_weight: number;
}
export interface MemoryData { corrections: MemoryCorrection[]; preferences: MemoryPreference[] }
export interface MemoryClearResult { deleted_corrections: number; deleted_preferences: number }
/** 분야 기억 응답 구조·의미 검증(CV2 결함2, DU2 보강): 배열이 아니거나
 * count·id·가중치가 손상된 응답을 그대로 렌더하면 섹션이 "불러오는 중"에
 * 고착되거나 엉뚱한 기록 삭제 대상이 됩니다. 하나라도 어긋나면 전체를
 * 거부해 화면이 오류+재시도를 표시하게 합니다(부분 렌더 금지).
 * 의미 검증(DU2): from==to, 미지 분야 코드, 교정 쌍 중복, 표시 총합
 * ±10 초과·성분 합과 어긋나는 총합, 교정 기록에서 유도되는 학습 성분과
 * 어긋나는 learned_weight, 내장 표와 다른 라벨, 제어문자·과길이 라벨과
 * updated_at은 손상 응답으로 봅니다.
 * 단, from_label·to_label·label 빈 문자열(화면이 코드 표로 폴백)과
 * updated_at 빈 문자열·파싱 불가 값(화면이 "갱신 시각 정보 없음"으로
 * 폴백)은 표시 폴백 대상이라 통과시킵니다(DU2: 빈 updated_at 1건이
 * 분야 기억 전체를 오류로 만들지 않게 합니다). */
export function validateMemoryData(raw: unknown): MemoryData | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const { corrections, preferences } = raw as {
    corrections?: unknown; preferences?: unknown;
  };
  if (!Array.isArray(corrections) || !Array.isArray(preferences)) return null;
  // 분야 쌍·분야 수 상한을 크게 넘는 목록은 손상 응답으로 봅니다.
  if (corrections.length > 10_000 || preferences.length > 10_000) return null;
  const knownLabel = new Map(FALLBACK_SPECIALTIES);
  const isText = (v: unknown): v is string => typeof v === "string";
  const isLabel = (v: unknown, code: string): v is string =>
    typeof v === "string" && v.length <= 100
    && !/[\u0000-\u001f\u007f]/.test(v)
    && (v.trim() === "" || v === knownLabel.get(code));
  const isUpdatedAt = (v: unknown): v is string =>
    typeof v === "string" && v.length <= 64
    && !/[\u0000-\u001f\u007f]/.test(v);
  const seenIds = new Set<number>();
  const seenPairs = new Set<string>();
  const learnedByCode = new Map<string, number>();
  for (const c of corrections) {
    if (!c || typeof c !== "object" || Array.isArray(c)) return null;
    const o = c as Record<string, unknown>;
    if (!Number.isSafeInteger(o.id) || (o.id as number) <= 0) return null;
    if (seenIds.has(o.id as number)) return null;
    seenIds.add(o.id as number);
    if (!isText(o.from_code) || !isText(o.to_code)) return null;
    if (!knownLabel.has(o.from_code) || !knownLabel.has(o.to_code)) return null;
    if (o.from_code === o.to_code) return null;
    const pair = `${o.from_code}->${o.to_code}`;
    if (seenPairs.has(pair)) return null;
    seenPairs.add(pair);
    if (!isLabel(o.from_label, o.from_code)
      || !isLabel(o.to_label, o.to_code)) return null;
    if (!Number.isSafeInteger(o.count) || (o.count as number) < 1
      || (o.count as number) > 1_000_000) return null;
    if (!isUpdatedAt(o.updated_at)) return null;
    learnedByCode.set(o.to_code,
      (learnedByCode.get(o.to_code) ?? 0) + (o.count as number));
    learnedByCode.set(o.from_code,
      (learnedByCode.get(o.from_code) ?? 0) - (o.count as number) * 0.5);
  }
  const seenCodes = new Set<string>();
  for (const p of preferences) {
    if (!p || typeof p !== "object" || Array.isArray(p)) return null;
    const o = p as Record<string, unknown>;
    if (!isText(o.code) || !knownLabel.has(o.code) || seenCodes.has(o.code))
      return null;
    seenCodes.add(o.code);
    if (!isLabel(o.label, o.code)) return null;
    for (const k of ["weight", "manual_weight", "learned_weight"])
      if (typeof o[k] !== "number" || !Number.isFinite(o[k])) return null;
    const weight = o.weight as number;
    const manual = o.manual_weight as number;
    const learned = o.learned_weight as number;
    // 표시 총합은 성분 합의 ±10 클램프여야 합니다(모의의 소수 2자리
    // 반올림만큼은 허용합니다).
    if (Math.abs(weight) > 10) return null;
    const clamped = Math.max(-10, Math.min(10, manual + learned));
    if (Math.abs(weight - clamped) > 0.011) return null;
    // 학습 성분은 교정 기록에서 유도되는 값과 같아야 합니다.
    if (Math.abs(learned - (learnedByCode.get(o.code) ?? 0)) > 1e-9)
      return null;
    // 수동 성분은 백엔드가 읽기에서 ±10으로 자르므로(RX TN6),
    // 범위 밖 수동값은 표시 클램프와 실제 해제가 어긋나는
    // 손상 응답으로 거부합니다. 학습 성분은 교정 횟수에서
    // 유도돼 ±10을 정당하게 넘을 수 있어 위 유도 대조로만
    // 검증하고, 표시 쪽이 실제 값을 함께 알립니다.
    if (Math.abs(manual) > 10 + 1e-9) return null;
    // 성분이 둘 다 0인 행도 거부하지 않습니다: 비유한 수동 가중치가
    // 백엔드 읽기에서 0으로 정규화된 손상 행이 이 모양으로 올 수
    // 있으며, 전부 지우기 경로를 위해 행을 남깁니다(EM2 결함2).
    if (!isUpdatedAt(o.updated_at)) return null;
  }
  // 역방향 검증(RX SV7): 교정 기록에서 유도되는 학습 성분이
  // 0이 아닌 분야는 가중치 행이 반드시 있어야 합니다. 행이
  // 빠진 응답을 통과시키면 교정 기록은 보이는데 학습 가중치와
  // 해제 경로만 사라진 표시가 됩니다. 유도값이 0으로 상쇄된
  // 분야는 백엔드도 행을 생략할 수 있어 요구하지 않습니다.
  for (const [code, learned] of learnedByCode)
    if (Math.abs(learned) > 1e-9 && !seenCodes.has(code)) return null;
  return raw as MemoryData;
}
/** 설정 응답 형태 검증(DU2): 손상 응답(null·문자열·타입이 어긋난 항목)을
 * 그대로 받아들이면 로컬 저장의 개발자 모드·테마가 닫히지 않은 채
 * 남습니다. 형태가 어긋나면 호출 쪽이 닫는 기본값을 적용합니다.
 * developer_mode는 구버전·모의 대비 선택 필드라 없을 수 있습니다. */
export function isValidSettingsResponse(raw: unknown): raw is Settings {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return false;
  const o = raw as Record<string, unknown>;
  return (o.theme === "dark" || o.theme === "light" || o.theme === "system")
    && typeof o.save_body === "boolean"
    && typeof o.mock_mode === "boolean"
    && typeof o.privacy_first === "boolean"
    && (o.developer_mode === undefined
      || typeof o.developer_mode === "boolean");
}
export interface McpItem {
  id: string; name: string; description: string;
  allowed: boolean; verified: boolean;
  /** 저장된 동의 기록 존재 여부(CX2). 미검증·정의 변경으로 무효인
   * 기록도 true이며, 화면은 이때 동의 기록 삭제 경로를 연다.
   * 구버전 백엔드 응답에는 없을 수 있어 선택 필드다. */
  has_consent?: boolean;
  /** 동의·허용 가능 여부(검증 완료+범위·정의 존재, ES2). 화면 토글
   * 활성 판정은 verified만이 아니라 이 값을 쓰며, 구버전 응답에는
   * 없을 수 있어 선택 필드다. */
  consentable?: boolean;
  /** 승인 범위 식별자·정의 해시: 동의가 이 값들에 결합되며 바뀌면 재승인 필요. */
  scope: string; definition_hash: string;
  blocked_reason: string | null;
}
/* ---------- 0.5.3 로컬 스킬(Agent Skills, SKILL.md 읽기 전용) ---------- */
export interface SkillMeta {
  id: string; title: string; description: string; size_bytes: number;
  /** 파일 수정 시각(unix ms, 읽을 수 없으면 0). 선택 뒤 변경 감지 대조용. */
  modified_unix_ms: number;
  /** 본문 SHA-256 해시(hex, 차단 항목은 빈 문자열). 같은 크기·수정시각
   * 편집까지 잡는 변경 감지 기준입니다(CW2). */
  content_hash: string;
  /** 제목·설명에서 감지된 민감정보 종류·건수(CY2 결함5). 본문 검사는 보낼 때 합니다. */
  sensitive_found: SkillSensitiveFound[]; blocked_reason: string | null;
}
export interface SkillListResult {
  root: string; skills: SkillMeta[]; truncated: boolean;
  /** 제외 사유별 수(CW2): 링크 / 권한·읽기 불가 / 경로 문자 문제. */
  skipped_links: number; skipped_unreadable: number; skipped_bad_paths: number;
}
/** 스킬 본문 민감정보 항목. SensitiveFound와 같은 모양의 별도 IPC 구조체입니다. */
export interface SkillSensitiveFound extends SensitiveFound {}
export interface SkillBody {
  id: string; title: string; description: string; body: string;
  size_bytes: number;
  /** 본문 SHA-256 해시(hex). 목록 content_hash와 대조합니다(CW2). */
  content_hash: string;
  /** 읽은 파일의 수정 시각(unix ms, 읽을 수 없으면 0). 목록 값과 대조합니다. */
  modified_unix_ms: number;
  sensitive_found: SkillSensitiveFound[];
}

/* ---------- 라우팅 측정·대화 삭제 (0.6.0 독립검토 수정) ---------- */
export interface RoutingProviderStats {
  provider: string; total: number; succeeded: number; avg_latency_ms: number | null;
}
export interface RoutingSpecialtyStats {
  specialty: string; total: number; succeeded: number; avg_confidence: number | null;
}
export interface RoutingStatusStats { status: string; total: number }
export interface RoutingDayStats {
  day: string; questions: number; attempts: number; succeeded: number;
}
export interface RoutingStats {
  /** 집계 시작 unix 초(UTC)·생성 시각(ISO UTC). 구버전·모의 대비 선택. */
  since_unix?: number; generated_at?: string;
  total: number; questions: number; questions_today: number;
  succeeded: number; failed: number;
  /** 성공률 분모(실제 호출 완료 시도만)와 분리 표기 범주. 구버전 응답이면 없음. */
  eligible_total?: number; eligible_succeeded?: number;
  excluded_blocked?: number; excluded_cancelled?: number;
  excluded_mock?: number; excluded_test?: number;
  success_rate: number;
  avg_latency_ms: number | null; avg_confidence: number | null;
  by_provider: RoutingProviderStats[];
  by_specialty: RoutingSpecialtyStats[];
  by_status: RoutingStatusStats[];
  by_day: RoutingDayStats[];
}
export interface ConversationClearResult { cleared: number; conversation_id: string | null }
export interface OllamaDetect {
  running: boolean; models?: string[];
  /** 200개 상한에서 실제로 잘렸는지(정확히 200개면 false, EL2).
   * 구버전·모의 응답 대비 선택 필드입니다. */
  models_truncated?: boolean; cloud_excluded?: number;
  version?: string | null; message?: string | null; mock?: boolean;
}

/* ---------- 명령 결과 타입 (기존 인라인 수신 타입의 계약 승격) ---------- */
export interface SetKeyResult { connected: boolean; last4: string | null;
  /** 저장 뒤 재조회로 확정했는지(EA2). false면 완료를 단정하지
   * 않습니다. 구버전·모의 대비 선택. */
  verified?: boolean }
export interface DeleteKeyResult {
  connected: boolean;
  /** 실제 키 삭제가 사후 재조회로 확정됐는지(CU2·EA2).
   * 구버전·모의 대비 선택. */
  key_deleted?: boolean;
  /** 삭제 결과 구분(EA2): deleted|absent|remaining|unknown.
   * 구버전·모의 대비 선택. */
  key_delete_state?: string;
}
export interface TestResult { ok: boolean;
  /** success|failed|blocked. 구버전·모의 응답 대비 선택 필드입니다. */
  kind?: string;
  /** ok:false 차단·실패의 오류 코드(DQ2). 화면 복구 목적지 판정
   * 근거이며 성공·구버전 응답은 null/없음입니다. */
  error_code?: string | null;
  latency_ms: number; model: string; message: string }
/** 레거시 단발 스트리밍 결과(types.rs). chat_stream_start 명령의 실제 반환은
 * 아래 StreamStartResult(request_id+세션/분류 정보)입니다. */
export interface ChatStreamStartResult { request_id: string }
export interface ChatCancelResult { cancelled: boolean }
export interface SensitiveScanResult { found: SensitiveFound[] }
export interface DeleteHistoryResult { deleted: number }
/** route_preview 응답: RoutePreview 필드(flatten) + 분류 결과 동봉. */
export interface RoutePreviewFull extends RoutePreview { classify: ClassifyResult }
/** chat_send 응답: ChatResult 필드(flatten) + 대화 id(세션 전송 시에만 값). */
export interface ChatSendResult extends ChatResult { conversation_id: string | null }
/** chat_stream_start 응답: request_id + 세션/분류 정보. */
export interface StreamStartResult {
  request_id: string; conversation_id: string | null;
  specialty: string; label: string; classify: ClassifyResult;
}

/* ---------- 응답 형태·수치 검증 (RS) ----------
 * 숫자형 IPC 필드를 화면에 직접 보간하기 전에 유한·비음수·정수
 * 여부를 검사합니다. NaN·Infinity·음수·문자열 수치가 그대로
 * 표시되거나 막대 너비·합산에 들어가면 화면이 깨지므로, 어긋난
 * 응답은 전체를 거부(null)해 호출 쪽이 기존 값 유지·실패 고지
 * 경로로 보내게 합니다(fail-closed). 선택 필드는 없을 때만
 * 통과하고, 있으면 같은 기준을 적용합니다. */
const isObj = (v: unknown): v is Record<string, unknown> =>
  !!v && typeof v === "object" && !Array.isArray(v);
const isCount = (v: unknown): v is number =>
  typeof v === "number" && Number.isSafeInteger(v) && v >= 0;
const isFiniteNonNeg = (v: unknown): v is number =>
  typeof v === "number" && Number.isFinite(v) && v >= 0;
const optCount = (v: unknown): boolean =>
  v === undefined || v === null || isCount(v);
const optText = (v: unknown): boolean =>
  v === undefined || v === null || typeof v === "string";
const optBool = (v: unknown): boolean =>
  v === undefined || typeof v === "boolean";

export function validateSensitiveFoundList(
  raw: unknown,
): SensitiveFound[] | null {
  if (!Array.isArray(raw) || raw.length > 1_000) return null;
  for (const item of raw) {
    if (!isObj(item) || typeof item.kind !== "string" || !item.kind
      || typeof item.label !== "string") return null;
    if (item.count !== undefined
      && !(isCount(item.count) && item.count >= 1)) return null;
  }
  return raw as SensitiveFound[];
}

/** sensitive_scan 응답 검증: {found:[...]} 형태가 아니면 null. */
export function validateSensitiveScanResult(
  raw: unknown,
): SensitiveScanResult | null {
  if (!isObj(raw)) return null;
  const found = validateSensitiveFoundList(raw.found);
  return found ? { found } : null;
}

const QUOTA_COUNT_FIELDS = [
  "rpd_limit", "rpd_used", "rpm_limit", "rpm_used", "tpm_limit",
  "tpm_used", "monthly_limit", "monthly_used", "tpd_limit", "tpd_used",
  "neurons_limit", "monthly_tokens_limit", "monthly_tokens_used",
  "cumulative_tokens_limit", "cumulative_tokens_used", "next_reset_at",
] as const;

/** quota_get 응답 검증: 수치 필드 전부 유한·비음수 정수(또는 null).
 * percent만은 표시용 파생값이라(RX UI7) 한 업체의 percent가
 * 어긋나도 전체 목록을 거부하지 않고 그 값만 null(정보 없음)로
 * 낮춥니다. 나머지 수치·구조 손상은 종전대로 전체 거부합니다. */
export function validateQuotaList(raw: unknown): Quota[] | null {
  if (!Array.isArray(raw) || raw.length > 1_000) return null;
  const out: Quota[] = [];
  for (const q of raw) {
    if (!isObj(q) || typeof q.provider !== "string" || !q.provider
      || typeof q.name !== "string" || typeof q.reset_note !== "string"
      || !optText(q.disabled_reason) || !optText(q.cooldown_until))
      return null;
    if (!isCount(q.today_count)) return null;
    const percentOk = q.percent === null
      || (isFiniteNonNeg(q.percent) && q.percent <= 1_000);
    for (const field of QUOTA_COUNT_FIELDS)
      if (!optCount(q[field])) return null;
    if (!optBool(q.rpd_limit_is_self_cap) || !optBool(q.local)
      || !optBool(q.conditional)) return null;
    if (q.warnings !== undefined && q.warnings !== null
      && !(Array.isArray(q.warnings)
        && q.warnings.every((w) => typeof w === "string"))) return null;
    out.push(percentOk ? q as unknown as Quota
      : { ...(q as unknown as Quota), percent: null });
  }
  return out;
}

function isValidSkillMeta(raw: unknown): boolean {
  return isObj(raw)
    && typeof raw.id === "string" && !!raw.id
    && typeof raw.title === "string"
    && typeof raw.description === "string"
    && isCount(raw.size_bytes) && isCount(raw.modified_unix_ms)
    && typeof raw.content_hash === "string"
    && validateSensitiveFoundList(raw.sensitive_found) !== null
    && optText(raw.blocked_reason);
}

/** skill_list 응답 검증. */
export function validateSkillListResult(
  raw: unknown,
): SkillListResult | null {
  if (!isObj(raw) || typeof raw.root !== "string"
    || !Array.isArray(raw.skills) || raw.skills.length > 10_000
    || typeof raw.truncated !== "boolean"
    || !isCount(raw.skipped_links) || !isCount(raw.skipped_unreadable)
    || !isCount(raw.skipped_bad_paths)) return null;
  if (!raw.skills.every(isValidSkillMeta)) return null;
  return raw as unknown as SkillListResult;
}

/** skill_read 응답 검증. */
export function validateSkillBody(raw: unknown): SkillBody | null {
  if (!isObj(raw) || typeof raw.id !== "string" || !raw.id
    || typeof raw.title !== "string"
    || typeof raw.description !== "string"
    || typeof raw.body !== "string"
    || !isCount(raw.size_bytes) || !isCount(raw.modified_unix_ms)
    || typeof raw.content_hash !== "string"
    || validateSensitiveFoundList(raw.sensitive_found) === null)
    return null;
  return raw as unknown as SkillBody;
}

/** 시도·답변 수치(latency_ms) 검증: 직접 보간 전 유한·비음수 확인. */
export function isValidLatencyMs(raw: unknown): raw is number {
  return isFiniteNonNeg(raw);
}


/* ---------- IPC 오류 코드 (백엔드 error.rs ERROR_CODES와 동일 집합) ---------- */
// 실패는 "CODE:한국어메시지" 문자열로 옵니다. 화면 분기는 코드로만 하고
// 콜론 뒤 메시지는 표시용입니다. 목록이 어긋나면
// app/scripts/check_ipc_types.py 검사가 실패합니다.
export const ERROR_CODES = [
  "ANSWER_TOO_LARGE", "BILLING_CONFIRM_REQUIRED", "CANCELLED", "CONFIRM_REQUIRED", "COST_GUARD_BLOCKED",
  "DEVELOPER_MODE_REQUIRED", "EMPTY_RESPONSE", "INTERNAL", "INVALID_INPUT",
  "KEY_INVALID", "MANIFEST_FALLBACK", "MCP_UNVERIFIED", "MOCK_MODE_BLOCKED", "NETWORK",
  "NOT_CONNECTED", "PARTIAL_RESPONSE", "PAYMENT_REQUIRED", "PROVIDER_ERROR",
  "QUOTA_EXCEEDED", "SENSITIVE_CONFIRM_REQUIRED", "SESSION_BUSY", "SESSION_LIMIT",
  "SKILL_INVALID_ENCODING", "SKILL_NOT_FOUND", "SKILL_PATH_BLOCKED", "SKILL_READ_FAILED",
  "SKILL_ROOT_NOT_FOUND", "SKILL_TOO_LARGE", "STREAM_LIMIT", "TIMEOUT",
] as const;
export type IpcErrorCode = (typeof ERROR_CODES)[number];

/* 구조화 오류 메타: 코드마다 사용자 안내(hint)·재시도 가능 여부·다음 행동을
 * 고정합니다. 화면은 메시지 문자열을 파싱하지 말고 이 표로 분기·안내합니다.
 * 30개 전수 수록 여부는 check_ipc_types.py가 ERROR_CODES와 대조합니다. */
export type IpcErrorAction =
  | "confirm"        // 확인 창에서 승인하면 진행 가능
  | "fix-input"      // 입력·설정을 고쳐야 함
  | "wait"           // 시간을 두고 다시 시도
  | "check-settings" // 업체·키·모드 설정 확인
  | "none";          // 별도 행동 없음(취소·내부 오류 등)
/** 복구 목적지 화면(BR2). check-settings를 전부 AI 연결 화면으로 보내던
 * 오배송을 막기 위해 코드마다 실제 고칠 화면을 고정합니다:
 * 개발자·모의 모드는 설정, 매니페스트 폴백은 재시작·재설치 안내가 있는
 * 도움말, 키·연결·결제는 AI 연결, 한도·대기는 한도 화면입니다. */
export type IpcErrorDestination =
  | "home" | "providers" | "quota" | "settings" | "help" | "none";
/** 토스트 심각도 계약(EG2, 감사 OU): alert는 과금·보안·내부 오류처럼
 * 즉시 알아야 하는 오류로 live-alert(role=alert)로 대기 없이 고지하고,
 * polite는 일반 안내로 live-announcer(role=status) 순서대로 읽힙니다.
 * 코드별 값은 아래 ERROR_META에 고정하며 check_ipc_types.py가
 * alert 집합(8종)을 정확히 대조합니다. 미등록 코드는 alert입니다. */
export type IpcErrorSeverity = "alert" | "polite";
export interface IpcErrorMeta {
  /** 사용자에게 보여줄 다음 행동 안내(메시지와 별개로 항상 같은 문구). */
  hint: string;
  /** 같은 요청을 그대로 다시 보내면 성공할 수 있는지. */
  retryable: boolean;
  action: IpcErrorAction;
  /** 복구 버튼이 이동할 화면. fix-input·confirm은 입력·확인 자체가 복구라 none입니다. */
  destination: IpcErrorDestination;
  /** 재시도 전에 중복 소모 확인 창을 거쳐야 하는지(BR2).
   * 이미 접수돼 한도·과금이 소모됐을 수 있는 6종만 true입니다. */
  retryConfirm: boolean;
  /** 토스트 고지 심각도(EG2). alert=즉시 고지, polite=순서 고지. */
  severity: IpcErrorSeverity;
}
/** 조건부 확인 가능 COST_GUARD_BLOCKED 표식(BR2). 백엔드 error.rs
 * COST_CONFIRMABLE_MARKER·모의 mock.ts와 같은 문자열이어야 합니다.
 * 표식이 없는 COST_GUARD_BLOCKED는 모델·주소 경성 차단이라 확인해도
 * 진행할 수 없으며, 화면은 확인 창·확인 재시도 버튼을 내지 않습니다. */
export const COST_CONFIRMABLE_MARKER = "[확인 가능] ";
/** 민감정보 확인 범위 표식(CY2 결함3). 백엔드 error.rs
 * SENSITIVE_SCOPE_CURRENT_MARKER·SENSITIVE_SCOPE_CONTEXT_MARKER,
 * 모의 mock.ts와 같은 문자열이어야 합니다.
 * SENSITIVE_CONFIRM_REQUIRED 메시지 맨 앞에 붙어 확인 범위(현재문/이전
 * 대화)를 구조화해 전달합니다. 화면은 표시 문구 부분일치가 아니라 이
 * 표식으로만 범위를 판정하고, 표식이 없으면 범위를 알 수 없어 확인
 * 창을 내지 않고 그대로 막습니다(fail-closed). */
export const SENSITIVE_SCOPE_CURRENT_MARKER = "[범위:현재문] ";
export const SENSITIVE_SCOPE_CONTEXT_MARKER = "[범위:이전대화] ";
export const COST_CONFIRMABLE_HINT =
  "조건부 업체라 무료가 보장되지 않습니다. 비용 경고를 확인하면 그대로 진행합니다. "
  + "결제수단이 등록된 계정은 업체 정책에 따라 과금될 수 있으며, 이 프로그램은 계정의 결제 상태를 알 수 없습니다.";
export const ERROR_META: Record<IpcErrorCode, IpcErrorMeta> = {
  ANSWER_TOO_LARGE: { hint: "답변이 길이 상한을 넘어 중단했습니다. 중복 한도를 막기 위해 다른 AI로 전환하지 않으니, 질문을 나눠 다시 보내 주세요.", retryable: false, action: "fix-input", destination: "none", retryConfirm: false, severity: "polite" },
  BILLING_CONFIRM_REQUIRED: { hint: "과금 확인 항목에 체크한 뒤 키를 다시 저장해 주세요.", retryable: false, action: "fix-input", destination: "providers", retryConfirm: false, severity: "alert" },
  CANCELLED: { hint: "필요하면 다시 보내 주세요. 이미 접수된 요청은 한도·과금이 소모됐을 수 있어, 다시 보내면 중복 소모될 수 있습니다.", retryable: true, action: "none", destination: "none", retryConfirm: true, severity: "polite" },
  CONFIRM_REQUIRED: { hint: "확인 창에서 승인하면 그대로 진행합니다.", retryable: false, action: "confirm", destination: "none", retryConfirm: false, severity: "polite" },
  COST_GUARD_BLOCKED: { hint: "비용 가드가 이 요청을 막았습니다. 모델·주소 경성 차단이라 확인해도 진행할 수 없습니다. 위 사유대로 무료 허용 모델·공식 주소로 고친 뒤 다시 시도해 주세요. 결제수단이 등록된 계정은 업체 정책에 따라 과금될 수 있으며, 이 프로그램은 계정의 결제 상태를 알 수 없습니다.", retryable: false, action: "check-settings", destination: "providers", retryConfirm: false, severity: "alert" },
  DEVELOPER_MODE_REQUIRED: { hint: "설정에서 개발자 모드를 켠 뒤 다시 시도해 주세요.", retryable: false, action: "check-settings", destination: "settings", retryConfirm: false, severity: "polite" },
  EMPTY_RESPONSE: { hint: "업체가 빈 응답을 보냈습니다. 요청이 이미 접수돼 한도·과금이 소모됐을 수 있으니, 다시 보내면 중복 소모될 수 있음을 확인한 뒤 보내 주세요.", retryable: true, action: "wait", destination: "quota", retryConfirm: true, severity: "polite" },
  INTERNAL: { hint: "프로그램 내부 오류입니다. 다시 시도해도 같으면 오류 메시지를 기록해 주세요.", retryable: false, action: "none", destination: "help", retryConfirm: false, severity: "alert" },
  INVALID_INPUT: { hint: "입력 내용을 확인해 고친 뒤 다시 시도해 주세요.", retryable: false, action: "fix-input", destination: "none", retryConfirm: false, severity: "polite" },
  KEY_INVALID: { hint: "업체가 키 또는 접근 권한을 거부했습니다. 키가 만료·폐기됐거나 다른 업체 키이거나 모델 접근 권한이 없을 수 있으니, 업체 화면에서 키 상태와 모델 접근 권한을 확인하고 필요하면 새 키를 발급해 다시 등록해 주세요.", retryable: false, action: "check-settings", destination: "providers", retryConfirm: false, severity: "polite" },
  MANIFEST_FALLBACK: { hint: "업체 정보 파일을 읽지 못해 안전 모드로 동작 중입니다. 조건부 업체는 쓸 수 없습니다. 프로그램을 다시 시작해 보고, 계속되면 재설치해 주세요.", retryable: false, action: "check-settings", destination: "help", retryConfirm: false, severity: "alert" },
  MCP_UNVERIFIED: { hint: "검증되지 않은 MCP 항목은 허용할 수 없습니다.", retryable: false, action: "none", destination: "settings", retryConfirm: false, severity: "alert" },
  MOCK_MODE_BLOCKED: { hint: "모의 모드에서는 실제 키를 저장·삭제하지 않습니다. 설정에서 모의 모드를 끈 뒤 다시 시도해 주세요.", retryable: false, action: "check-settings", destination: "settings", retryConfirm: false, severity: "polite" },
  NETWORK: { hint: "네트워크 연결을 확인해 주세요. 요청이 이미 접수돼 한도·과금이 소모됐을 수 있으니, 다시 보내면 중복 소모될 수 있음을 확인한 뒤 보내 주세요.", retryable: true, action: "wait", destination: "quota", retryConfirm: true, severity: "polite" },
  NOT_CONNECTED: { hint: "지금 쓸 수 있는 업체가 없습니다. 연결 여부뿐 아니라 꺼짐·쿨다운·조건부 제외·키 저장소 상태가 원인일 수 있으니, AI 연결·한도 화면에서 업체 상태를 확인해 주세요.", retryable: false, action: "check-settings", destination: "providers", retryConfirm: false, severity: "polite" },
  PARTIAL_RESPONSE: { hint: "답변이 도중에 끊겼습니다. 이미 한도·과금이 소모됐을 수 있으니, 부분 답변을 확인하고 다시 보내면 중복 소모될 수 있음을 확인한 뒤 보내 주세요.", retryable: true, action: "wait", destination: "quota", retryConfirm: true, severity: "polite" },
  PAYMENT_REQUIRED: { hint: "업체가 결제를 요구해 비활성화했습니다. 무료 한도·결제 상태를 업체 화면에서 확인해 주세요.", retryable: false, action: "check-settings", destination: "providers", retryConfirm: false, severity: "alert" },
  PROVIDER_ERROR: { hint: "업체 쪽 오류입니다. 요청이 이미 접수돼 한도·과금이 소모됐을 수 있으니, 다시 보내면 중복 소모될 수 있음을 확인한 뒤 보내거나 다른 업체로 바꿔 주세요.", retryable: true, action: "wait", destination: "quota", retryConfirm: true, severity: "polite" },
  QUOTA_EXCEEDED: { hint: "무료 한도를 넘었습니다. 한도가 초기화될 때까지 기다리거나 다른 업체를 써 주세요.", retryable: false, action: "wait", destination: "quota", retryConfirm: false, severity: "polite" },
  SENSITIVE_CONFIRM_REQUIRED: { hint: "민감정보가 감지됐습니다. 내용을 확인하고 승인하면 전송합니다.", retryable: false, action: "confirm", destination: "none", retryConfirm: false, severity: "alert" },
  SESSION_BUSY: { hint: "앞 요청이 처리 중입니다. 끝난 뒤 다시 시도해 주세요.", retryable: true, action: "wait", destination: "none", retryConfirm: false, severity: "polite" },
  SESSION_LIMIT: { hint: "동시에 진행 중인 대화가 상한에 닿았습니다. 진행 중인 답변이 끝난 뒤 다시 보내 주세요.", retryable: true, action: "wait", destination: "none", retryConfirm: false, severity: "polite" },
  SKILL_INVALID_ENCODING: { hint: "SKILL.md 인코딩이 올바르지 않습니다. UTF-8로 저장해 주세요.", retryable: false, action: "fix-input", destination: "none", retryConfirm: false, severity: "polite" },
  SKILL_NOT_FOUND: { hint: "스킬을 찾지 못했습니다. 목록을 새로고침해 주세요.", retryable: false, action: "fix-input", destination: "none", retryConfirm: false, severity: "polite" },
  SKILL_PATH_BLOCKED: { hint: "허용되지 않은 경로입니다. 지정한 스킬 폴더 안의 파일만 읽을 수 있습니다.", retryable: false, action: "fix-input", destination: "none", retryConfirm: false, severity: "alert" },
  SKILL_READ_FAILED: { hint: "스킬 파일을 읽지 못했습니다. 파일 권한과 경로를 확인해 주세요.", retryable: false, action: "fix-input", destination: "none", retryConfirm: false, severity: "polite" },
  SKILL_ROOT_NOT_FOUND: { hint: "스킬 폴더를 찾지 못했습니다. 경로가 맞는지 확인해 주세요.", retryable: false, action: "fix-input", destination: "none", retryConfirm: false, severity: "polite" },
  SKILL_TOO_LARGE: { hint: "SKILL.md가 크기 상한을 넘었습니다. 파일을 줄여 주세요.", retryable: false, action: "fix-input", destination: "none", retryConfirm: false, severity: "polite" },
  STREAM_LIMIT: { hint: "동시에 보낼 수 있는 요청 수를 넘었습니다. 진행 중인 답변이 끝난 뒤 다시 보내 주세요.", retryable: true, action: "wait", destination: "none", retryConfirm: false, severity: "polite" },
  TIMEOUT: { hint: "응답이 늦어 중단했습니다. 요청이 이미 접수돼 한도/과금됐을 수 있습니다. 다시 보내면 중복 소모될 수 있으니 확인한 뒤 보내 주세요.", retryable: true, action: "wait", destination: "quota", retryConfirm: true, severity: "polite" },
};

/** 구조화 오류: 코드·메시지·힌트·재시도·행동·원문을 한 객체로 돌려줍니다. */
export interface ParsedIpcError {
  code: IpcErrorCode | "";
  message: string;
  hint: string;
  retryable: boolean;
  action: IpcErrorAction;
  destination: IpcErrorDestination;
  retryConfirm: boolean;
  /** 토스트 심각도(EG2). ERROR_META severity를 그대로 싣고,
   * 미등록 코드·형식 불일치는 alert입니다. */
  severity: IpcErrorSeverity;
  /** COST_GUARD_BLOCKED 중 확인하면 진행 가능한 조건부 차단인지(BR2).
   * 경성 차단과 그 밖의 코드는 false입니다. */
  costConfirmable: boolean;
  /** SENSITIVE_CONFIRM_REQUIRED의 확인 범위(CY2 결함3): 구조화 표식으로
   * 판정합니다. 표식이 없거나 다른 코드면 null입니다. */
  sensitiveScope: "current" | "context" | null;
  raw: string;
}
/** "CODE:메시지"를 구조화 오류로 나눕니다. 미등록 코드·형식 불일치는 code=""와 원문을 돌려줍니다. */
export function parseIpcError(raw: unknown): ParsedIpcError {
  const text = raw instanceof Error ? raw.message : String(raw);
  const m = /^([A-Z][A-Z_]*):(.*)$/s.exec(text);
  const code = m?.[1] ?? "";
  if ((ERROR_CODES as readonly string[]).includes(code)) {
    const known = code as IpcErrorCode;
    const meta = ERROR_META[known];
    const rawMessage = (m?.[2] ?? "").trim();
    // 조건부 확인 가능 차단만 표식을 달고 옵니다(BR2). 표식은 화면에
    // 내보내지 않고, hint·행동·목적지를 확인 가능 쪽으로 바꿉니다.
    // 표식 없는 COST_GUARD_BLOCKED는 경성 차단이라 확인 유도를 하지 않습니다.
    const costConfirmable = known === "COST_GUARD_BLOCKED"
      && rawMessage.startsWith(COST_CONFIRMABLE_MARKER);
    // 민감정보 확인 범위는 구조화 표식으로만 판정합니다(CY2 결함3).
    // 표시 문구 부분일치로 판정하면 문구 변경 때 범위가 뒤집힐 수 있습니다.
    const sensitiveScope = known !== "SENSITIVE_CONFIRM_REQUIRED" ? null
      : rawMessage.startsWith(SENSITIVE_SCOPE_CONTEXT_MARKER) ? "context" as const
      : rawMessage.startsWith(SENSITIVE_SCOPE_CURRENT_MARKER) ? "current" as const
      : null;
    const sensitiveMarker = sensitiveScope === "context"
      ? SENSITIVE_SCOPE_CONTEXT_MARKER
      : sensitiveScope === "current" ? SENSITIVE_SCOPE_CURRENT_MARKER : "";
    return {
      code: known,
      message: costConfirmable
        ? rawMessage.slice(COST_CONFIRMABLE_MARKER.length).trim()
        : sensitiveMarker
          ? rawMessage.slice(sensitiveMarker.length).trim() : rawMessage,
      hint: costConfirmable ? COST_CONFIRMABLE_HINT : meta.hint,
      retryable: meta.retryable,
      action: costConfirmable ? "confirm" : meta.action,
      // 확인 창이 복구 수단이라 목적지 이동은 하지 않는다(EQ2 결함8).
      destination: costConfirmable ? "none" : meta.destination,
      retryConfirm: meta.retryConfirm,
      severity: meta.severity,
      costConfirmable,
      sensitiveScope,
      raw: text,
    };
  }
  return {
    // 미등록 코드는 복구 목적지를 단정하지 않는다(SB TZ4).
    code: "", message: text.trim(),
    hint: "알 수 없는 오류입니다. 진단 정보를 복사해 신고해 주세요.",
    retryable: false,
    action: "none", destination: "none", retryConfirm: false,
    severity: "alert",
    costConfirmable: false, sensitiveScope: null, raw: text,
  };
}
/* ---------- 24분야 내장 폴백 ---------- */
export const FALLBACK_SPECIALTIES: ReadonlyArray<readonly [string, string]> = [
  ["code:generate", "코드 생성"], ["code:debug", "버그 수정"], ["code:review", "코드 검토"],
  ["code:explain", "코드 설명"], ["game:design", "게임 기획"], ["game:content", "게임 콘텐츠"],
  ["game:art-prompt", "이미지·3D 프롬프트"], ["writing:blog", "블로그 글"], ["writing:devlog", "개발일지"],
  ["writing:edit", "다듬기·교정"], ["research:fact", "사실 조사"], ["research:compare", "비교·추천"],
  ["research:price", "가격·한도 확인"], ["summary:doc", "문서 요약"], ["summary:meeting", "회의·대화 정리"],
  ["translate", "번역"], ["math", "수학·계산"], ["data:table", "표·데이터 처리"],
  ["plan:multi", "다단계 계획"], ["qa:knowledge", "지식 질문"], ["qa:quick", "빠른 단답"],
  ["creative:story", "창작·이야기"], ["vision:image", "이미지 이해"], ["general", "일반 대화"],
];

/** fields_list 응답 검증(CS2 결함1): 부분 응답·타입 강제변환으로
 * 24분야 표 전체가 교체되지 않게, 개수·형식·필수 필드를 전부
 * 검사한다. 하나라도 어긋나면 null을 돌려 호출 쪽이 기존(내장
 * 폴백) 표를 유지하고 고지한다. 허용 형식은 계약 그대로
 * [{code,label}]이며, 구형식 [code,label] 튜플·{fields:[]} 감싸기도
 * 받되 값은 반드시 문자열이어야 한다(String() 강제변환 금지).
 * 코드 집합이 내장 표와 정확히 같아야 한다(누락·중복·미지 코드 거부).
 * 라벨도 코드별 내장 라벨과 정확히 같아야 한다(ED2 결함5): 서로
 * 바뀐 라벨·개명된 라벨은 분야 기억 검증과 같은 fail-closed 기준
 * 으로 응답 전체를 거부해 내장 표 폴백·배너·재시도 경로로 보낸다. */
export function validateFieldsResponse(
  raw: unknown,
): Array<readonly [string, string]> | null {
  const list: unknown = Array.isArray(raw) ? raw
    : raw && typeof raw === "object"
      ? ((raw as { fields?: unknown; items?: unknown }).fields
        ?? (raw as { items?: unknown }).items)
      : null;
  if (!Array.isArray(list) || list.length !== FALLBACK_SPECIALTIES.length)
    return null;
  const expectedLabel = new Map(FALLBACK_SPECIALTIES);
  const expected = new Set(expectedLabel.keys());
  const seenCodes = new Set<string>();
  const seenLabels = new Set<string>();
  const out: Array<readonly [string, string]> = [];
  for (const item of list) {
    let code: unknown; let label: unknown;
    if (Array.isArray(item)) {
      if (item.length !== 2) return null;
      [code, label] = item;
    } else if (item && typeof item === "object") {
      const o = item as { code?: unknown; id?: unknown; label?: unknown; name?: unknown };
      code = o.code ?? o.id; label = o.label ?? o.name;
    } else return null;
    if (typeof code !== "string" || typeof label !== "string") return null;
    const codeText = code.trim(); const labelText = label.trim();
    if (!expected.has(codeText) || seenCodes.has(codeText)) return null;
    if (!labelText || labelText.length > 40 || seenLabels.has(labelText)) return null;
    // 의미 검증(ED2 결함5): 형식만 맞는 바뀐·개명 라벨 거부.
    if (label !== expectedLabel.get(codeText)) return null;
    if (/[\u0000-\u001f\u007f]/.test(labelText)) return null;
    seenCodes.add(codeText); seenLabels.add(labelText);
    out.push([codeText, labelText] as const);
  }
  if (seenCodes.size !== expected.size) return null;
  // 응답 순서가 내장 표와 달라도 화면 선택지 순서가 흔들리지 않게
  // 내장 표 순서로 정규화합니다(DU2). 라벨은 응답 값을 유지합니다.
  const labelByCode = new Map(out);
  return FALLBACK_SPECIALTIES.map(
    ([code]) => [code, labelByCode.get(code) as string] as const);

}

/** 분야별 예시 질문(CS2 결함4): 24분야 전부 1개씩. 칩을 누르면
 * 입력창에 채워질 뿐 자동 전송·분류기 학습은 하지 않는다.
 * "이미지 이해" 예시는 이미지 첨부·인식이 아니라 이미지 관련
 * 텍스트 질문임을 문구 자체로 드러낸다. */
export const FIELD_EXAMPLES: Readonly<Record<string, string>> = {
  "code:generate": "파이썬으로 파일 이름을 한꺼번에 바꾸는 함수를 만들어줘",
  "code:debug": "GDScript 점프 함수에서 에러가 나요",
  "code:review": "이 코드에서 성능 문제가 될 부분을 검토해줘",
  "code:explain": "재귀 함수가 어떻게 동작하는지 설명해줘",
  "game:design": "게임 밸런스 기획을 도와줘",
  "game:content": "택배 게임 NPC 대사 5개를 만들어줘",
  "game:art-prompt": "3D 캐릭터 모델 생성 프롬프트를 만들어줘",
  "writing:blog": "블로그 글 제목 5개를 만들어줘",
  "writing:devlog": "택배 게임 개발일지 제목 5개를 만들어줘",
  "writing:edit": "이 문장을 자연스럽게 다듬어줘",
  "research:fact": "인공지능 학습 데이터 저작권 쟁점을 조사해줘",
  "research:compare": "노트북 두 모델 중 어느 쪽이 나은지 비교해줘",
  "research:price": "무료 AI 업체별 한도와 가격을 확인해줘",
  "summary:doc": "이 문서를 세 줄로 요약해줘",
  "summary:meeting": "회의 내용을 결정 사항과 할 일로 정리해줘",
  "translate": "이 문장을 영어로 번역해줘",
  "math": "연이율 3%로 100만원을 2년 맡기면 이자가 얼마야?",
  "data:table": "이 CSV 표를 부서별로 집계해줘",
  "plan:multi": "새 게임 출시까지 단계별 계획을 세워줘",
  "qa:knowledge": "지구가 태양 주위를 도는 데 왜 1년이 걸려?",
  "qa:quick": "대한민국 수도는 어디야?",
  "creative:story": "고양이가 주인공인 짧은 이야기를 써줘",
  "vision:image": "이미지 설명 문장을 잘 쓰는 방법을 알려줘",
  "general": "오늘 기분이 좋은데 가볍게 이야기해줘",
};
