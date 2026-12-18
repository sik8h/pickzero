// FreeAIHub 프론트 계약 타입·내장 폴백 표 (0.6.3).
// 백엔드 IPC 계약 원본은 ../CONTRACT.md입니다. fields IPC가 있으면 그 표를 쓰고,
// 없으면 아래 내장 24분야 표로 폴백합니다.
// 이 파일은 화면용 관대 계약입니다(이름 축약·구버전/모의 대비 선택 필드).
// Rust 구조체의 엄격한 1:1 미러는 ipc.generated.ts(자동 생성)이며,
// 둘의 드리프트는 app/scripts/check_ipc_types.py가 기계 대조합니다.
export const APP_VERSION = "0.6.3";

/* ---------- 계약 타입 ---------- */
export interface AppInfo { version: string; os: string; mock: boolean; manifest_warning?: string | null }
export interface Provider {
  id: string; name: string; note: string; key_url: string; base_url: string; model: string;
  connected: boolean; last4: string | null; conditional: boolean; local: boolean;
  disabled_reason: string | null; cooldown_until: string | null;
  today_count: number; rpd_limit: number | null;
  /** 매니페스트 warnings 코드(예: auto-charge-risk). 업체 화면에 표시합니다. */
  warnings?: string[];
}
export interface ClassifyResult { code: string; label: string; confidence: number; tags: string[]; evidence: string[] }
export interface Candidate { provider: string; name: string; model: string; score: number; connected: boolean; excluded_reason?: string | null }
export interface RoutePreview { specialty: string; label: string; tags: string[]; candidates: Candidate[] }
export interface Attempt { provider: string; name: string; model: string; status: string; message: string; latency_ms: number }
export interface Answer { provider: string; name: string; model: string; text: string; latency_ms: number }
export interface ChatResult {
  specialty: string; label: string; tags: string[]; attempts: Attempt[]; answers: Answer[];
  /** 이어묻기 대화 id(0.6.0 선택 필드). 없으면 프론트가 만든 id를 유지합니다. */
  conversation_id?: string | null;
}
export interface Quota {
  provider: string; name: string; today_count: number; rpd_limit: number | null; percent: number | null;
  disabled_reason: string | null; cooldown_until: string | null; reset_note: string;
  // 2단계 확장(백엔드 통합 예정). 값이 없으면 null로 와서 "정보 없음"으로 표시합니다.
  rpm_limit?: number | null; rpm_used?: number | null;
  tpm_limit?: number | null; tpm_used?: number | null;
  monthly_limit?: number | null; monthly_used?: number | null;
  tpd_limit?: number | null; tpd_used?: number | null;
  neurons_limit?: number | null;
  limit_note?: string | null;
  manifest_warning?: string | null;
  warning?: boolean | null;
}
export interface Attachment { name: string; text: string }
export interface SensitiveFound { kind: string; label: string }
export interface StreamPayload {
  request_id: string; type: "delta" | "attempt" | "done" | "error";
  provider?: string | null; text?: string | null; message?: string | null;
  specialty?: string | null; label?: string | null;
  conversation_id?: string | null;
}
export interface HistoryItem { id: number; ts: string; specialty: string; provider: string; model: string; status: string; preview: string }
export interface Settings {
  theme: "dark" | "light" | "system"; save_body: boolean; mock_mode: boolean; privacy_first: boolean;
  /** 개발자 모드(0.6.0 선택 필드, 기본 꺼짐). 백엔드가 모르면 프론트 로컬 저장으로 유지합니다. */
  developer_mode?: boolean;
}
/** fields IPC 항목(0.6.0). 배열·{fields:[]}·[code,label] 튜플 응답을 모두 정규화합니다. */
export interface FieldInfo { code: string; label: string; description?: string | null }
/* ---------- 3단계 계약: 마법사·평가·메모리·MCP ---------- */
export interface Onboarding { done: boolean; step: number }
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
  // 파일이 아직 없으면 total=0으로 오고 판정을 보류한다.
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
}
export interface MemoryCorrection {
  id: number; from_code: string; to_code: string; count: number;
  /** 분야 표시 이름·갱신 시각. 백엔드는 항상 보내고 모의 응답에는 없을 수 있습니다. */
  from_label?: string; to_label?: string; updated_at?: string;
}
export interface MemoryPreference {
  code: string; label: string; weight: number;
  /** 갱신 시각. 백엔드는 항상 보내고 모의 응답에는 없을 수 있습니다. */
  updated_at?: string;
}
export interface MemoryData { corrections: MemoryCorrection[]; preferences: MemoryPreference[] }
export interface MemoryClearResult { deleted_corrections: number; deleted_preferences: number }
export interface McpItem {
  id: string; name: string; description: string;
  allowed: boolean; verified: boolean; blocked_reason: string | null;
}
/* ---------- 0.5.3 로컬 스킬(Agent Skills, SKILL.md 읽기 전용) ---------- */
export interface SkillMeta {
  id: string; title: string; description: string; size_bytes: number;
  sensitive_labels: string[]; blocked_reason: string | null;
}
export interface SkillListResult { root: string; skills: SkillMeta[]; truncated: boolean }
/** 스킬 본문 민감정보 항목. SensitiveFound와 같은 모양의 별도 IPC 구조체입니다. */
export interface SkillSensitiveFound extends SensitiveFound {}
export interface SkillBody {
  id: string; title: string; description: string; body: string;
  size_bytes: number; sensitive_found: SkillSensitiveFound[];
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
  total: number; questions: number; questions_today: number;
  succeeded: number; failed: number; success_rate: number;
  avg_latency_ms: number | null; avg_confidence: number | null;
  by_provider: RoutingProviderStats[];
  by_specialty: RoutingSpecialtyStats[];
  by_status: RoutingStatusStats[];
  by_day: RoutingDayStats[];
}
export interface ConversationClearResult { cleared: number; conversation_id: string | null }
export interface OllamaDetect {
  running: boolean; models?: string[]; version?: string | null;
  message?: string | null; mock?: boolean;
}

/* ---------- 명령 결과 타입 (기존 인라인 수신 타입의 계약 승격) ---------- */
export interface SetKeyResult { connected: boolean; last4: string | null }
export interface DeleteKeyResult { connected: boolean }
export interface TestResult { ok: boolean; latency_ms: number; model: string; message: string }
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


/* ---------- IPC 오류 코드 (백엔드 error.rs ERROR_CODES와 동일 집합) ---------- */
// 실패는 "CODE:한국어메시지" 문자열로 옵니다. 화면 분기는 코드로만 하고
// 콜론 뒤 메시지는 표시용입니다. 목록이 어긋나면
// app/scripts/check_ipc_types.py 검사가 실패합니다.
export const ERROR_CODES = [
  "BILLING_CONFIRM_REQUIRED", "CANCELLED", "CONFIRM_REQUIRED", "COST_GUARD_BLOCKED",
  "DEVELOPER_MODE_REQUIRED", "EMPTY_RESPONSE", "INTERNAL", "INVALID_INPUT",
  "KEY_INVALID", "MANIFEST_FALLBACK", "MCP_UNVERIFIED", "NETWORK",
  "NOT_CONNECTED", "PARTIAL_RESPONSE", "PAYMENT_REQUIRED", "PROVIDER_ERROR",
  "QUOTA_EXCEEDED", "SENSITIVE_CONFIRM_REQUIRED", "SESSION_BUSY", "SESSION_LIMIT",
  "SKILL_INVALID_ENCODING", "SKILL_NOT_FOUND", "SKILL_PATH_BLOCKED", "SKILL_READ_FAILED",
  "SKILL_ROOT_NOT_FOUND", "SKILL_TOO_LARGE", "STREAM_LIMIT", "TIMEOUT",
] as const;
export type IpcErrorCode = (typeof ERROR_CODES)[number];

/* 구조화 오류 메타: 코드마다 사용자 안내(hint)·재시도 가능 여부·다음 행동을
 * 고정합니다. 화면은 메시지 문자열을 파싱하지 말고 이 표로 분기·안내합니다.
 * 28개 전수 수록 여부는 check_ipc_types.py가 ERROR_CODES와 대조합니다. */
export type IpcErrorAction =
  | "confirm"        // 확인 창에서 승인하면 진행 가능
  | "fix-input"      // 입력·설정을 고쳐야 함
  | "wait"           // 시간을 두고 다시 시도
  | "check-settings" // 업체·키·모드 설정 확인
  | "none";          // 별도 행동 없음(취소·내부 오류 등)
export interface IpcErrorMeta {
  /** 사용자에게 보여줄 다음 행동 안내(메시지와 별개로 항상 같은 문구). */
  hint: string;
  /** 같은 요청을 그대로 다시 보내면 성공할 수 있는지. */
  retryable: boolean;
  action: IpcErrorAction;
}
export const ERROR_META: Record<IpcErrorCode, IpcErrorMeta> = {
  BILLING_CONFIRM_REQUIRED: { hint: "과금 확인 항목에 체크한 뒤 키를 다시 저장해 주세요.", retryable: false, action: "confirm" },
  CANCELLED: { hint: "요청이 취소됐습니다. 필요하면 다시 보내 주세요.", retryable: true, action: "none" },
  CONFIRM_REQUIRED: { hint: "확인 창에서 승인하면 그대로 진행합니다.", retryable: false, action: "confirm" },
  COST_GUARD_BLOCKED: { hint: "과금 가능성이 있어 차단됐습니다. 확인 후 승인하거나 다른 업체를 골라 주세요.", retryable: false, action: "confirm" },
  DEVELOPER_MODE_REQUIRED: { hint: "설정에서 개발자 모드를 켠 뒤 다시 시도해 주세요.", retryable: false, action: "check-settings" },
  EMPTY_RESPONSE: { hint: "업체가 빈 응답을 보냈습니다. 잠시 뒤 다시 보내거나 다른 업체로 바꿔 주세요.", retryable: true, action: "wait" },
  INTERNAL: { hint: "프로그램 내부 오류입니다. 다시 시도해도 같으면 오류 메시지를 기록해 주세요.", retryable: false, action: "none" },
  INVALID_INPUT: { hint: "입력 내용을 확인해 고친 뒤 다시 시도해 주세요.", retryable: false, action: "fix-input" },
  KEY_INVALID: { hint: "키가 올바르지 않습니다. 업체 화면에서 키를 다시 발급해 등록해 주세요.", retryable: false, action: "check-settings" },
  MANIFEST_FALLBACK: { hint: "업체 정보 파일을 읽지 못해 안전 모드로 동작 중입니다. 조건부 업체는 쓸 수 없습니다.", retryable: false, action: "check-settings" },
  MCP_UNVERIFIED: { hint: "검증되지 않은 MCP 항목은 허용할 수 없습니다.", retryable: false, action: "none" },
  NETWORK: { hint: "네트워크 연결을 확인한 뒤 다시 시도해 주세요.", retryable: true, action: "wait" },
  NOT_CONNECTED: { hint: "연결된 업체가 없습니다. 업체 화면에서 키를 등록해 주세요.", retryable: false, action: "check-settings" },
  PARTIAL_RESPONSE: { hint: "답변이 도중에 끊겼습니다. 부분 답변을 확인하고 필요하면 다시 보내 주세요.", retryable: true, action: "wait" },
  PAYMENT_REQUIRED: { hint: "업체가 결제를 요구해 비활성화했습니다. 무료 한도·결제 상태를 업체 화면에서 확인해 주세요.", retryable: false, action: "check-settings" },
  PROVIDER_ERROR: { hint: "업체 쪽 오류입니다. 잠시 뒤 다시 시도하거나 다른 업체로 바꿔 주세요.", retryable: true, action: "wait" },
  QUOTA_EXCEEDED: { hint: "무료 한도를 넘었습니다. 한도가 초기화될 때까지 기다리거나 다른 업체를 써 주세요.", retryable: false, action: "wait" },
  SENSITIVE_CONFIRM_REQUIRED: { hint: "민감정보가 감지됐습니다. 내용을 확인하고 승인하면 전송합니다.", retryable: false, action: "confirm" },
  SESSION_BUSY: { hint: "같은 대화에서 앞 요청이 처리 중입니다. 끝난 뒤 다시 보내 주세요.", retryable: true, action: "wait" },
  SESSION_LIMIT: { hint: "대화 세션이 가득 찼습니다. 새 대화를 시작해 주세요.", retryable: false, action: "fix-input" },
  SKILL_INVALID_ENCODING: { hint: "SKILL.md 인코딩이 올바르지 않습니다. UTF-8로 저장해 주세요.", retryable: false, action: "fix-input" },
  SKILL_NOT_FOUND: { hint: "스킬을 찾지 못했습니다. 목록을 새로고침해 주세요.", retryable: false, action: "fix-input" },
  SKILL_PATH_BLOCKED: { hint: "허용되지 않은 경로입니다. 지정한 스킬 폴더 안의 파일만 읽을 수 있습니다.", retryable: false, action: "fix-input" },
  SKILL_READ_FAILED: { hint: "스킬 파일을 읽지 못했습니다. 파일 권한과 경로를 확인해 주세요.", retryable: false, action: "fix-input" },
  SKILL_ROOT_NOT_FOUND: { hint: "스킬 폴더를 찾지 못했습니다. 경로가 맞는지 확인해 주세요.", retryable: false, action: "fix-input" },
  SKILL_TOO_LARGE: { hint: "SKILL.md가 크기 상한을 넘었습니다. 파일을 줄여 주세요.", retryable: false, action: "fix-input" },
  STREAM_LIMIT: { hint: "동시에 보낼 수 있는 요청 수를 넘었습니다. 진행 중인 답변이 끝난 뒤 다시 보내 주세요.", retryable: true, action: "wait" },
  TIMEOUT: { hint: "응답이 늦어 중단했습니다. 잠시 뒤 다시 보내거나 다른 업체로 바꿔 주세요.", retryable: true, action: "wait" },
};

/** 구조화 오류: 코드·메시지·힌트·재시도·행동·원문을 한 객체로 돌려줍니다. */
export interface ParsedIpcError {
  code: IpcErrorCode | "";
  message: string;
  hint: string;
  retryable: boolean;
  action: IpcErrorAction;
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
    return {
      code: known, message: (m?.[2] ?? "").trim(),
      hint: meta.hint, retryable: meta.retryable, action: meta.action,
      raw: text,
    };
  }
  return {
    code: "", message: text.trim(), hint: "", retryable: false,
    action: "none", raw: text,
  };
}
/** 코드만으로 힌트를 얻습니다. 미등록 코드는 빈 문자열입니다. */
export function ipcErrorHint(code: string): string {
  return (ERROR_CODES as readonly string[]).includes(code)
    ? ERROR_META[code as IpcErrorCode].hint : "";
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
