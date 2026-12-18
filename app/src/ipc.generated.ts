// 자동 생성 파일 — 직접 고치지 마세요.
// 원본: src-tauri/src/*.rs IPC 구조체 + error.rs ERROR_CODES
// 재생성: python3 app/scripts/gen_ipc_types.py
// 화면용 관대 계약은 contract.ts이며, 둘의 대조는
// app/scripts/check_ipc_types.py가 검사합니다.

export type EvalSetRole = "development" | "final_gate";

export interface AppInfo {
  version: string;
  os: string;
  mock: boolean;
  manifest_warning: string | null;
}

export interface ProviderView {
  id: string;
  name: string;
  note: string;
  key_url: string;
  base_url: string;
  model: string;
  connected: boolean;
  last4: string | null;
  conditional: boolean;
  local: boolean;
  disabled_reason: string | null;
  cooldown_until: string | null;
  today_count: number;
  rpd_limit: number | null;
  warnings: string[];
}

export interface OllamaDetectResult {
  running: boolean;
  models: string[];
  version: string | null;
  message: string | null;
  mock: boolean;
}

export interface SetKeyResult {
  connected: boolean;
  last4: string | null;
}

export interface DeleteKeyResult {
  connected: boolean;
}

export interface TestResult {
  ok: boolean;
  latency_ms: number;
  model: string;
  message: string;
}

export interface ClassifyResult {
  code: string;
  label: string;
  confidence: number;
  tags: string[];
  evidence: string[];
}

export interface RouteCandidate {
  provider: string;
  name: string;
  model: string;
  score: number;
  connected: boolean;
  excluded_reason: string | null;
}

export interface RoutePreview {
  specialty: string;
  label: string;
  tags: string[];
  candidates: RouteCandidate[];
}

export interface Attempt {
  provider: string;
  name: string;
  model: string;
  status: string;
  message: string;
  latency_ms: number;
}

export interface Answer {
  provider: string;
  name: string;
  model: string;
  text: string;
  latency_ms: number;
}

export interface ChatResult {
  specialty: string;
  label: string;
  tags: string[];
  attempts: Attempt[];
  answers: Answer[];
}

export interface QuotaView {
  provider: string;
  name: string;
  today_count: number;
  rpd_limit: number | null;
  percent: number | null;
  disabled_reason: string | null;
  cooldown_until: string | null;
  reset_note: string;
  rpm_limit: number | null;
  rpm_used: number | null;
  tpm_limit: number | null;
  tpm_used: number | null;
  monthly_limit: number | null;
  monthly_used: number | null;
  tpd_limit: number | null;
  tpd_used: number | null;
  neurons_limit: number | null;
  limit_note: string | null;
  manifest_warning: string | null;
  warning: boolean;
}

export interface Attachment {
  name: string;
  text: string;
}

export interface ChatStreamStartResult {
  request_id: string;
}

export interface ChatCancelResult {
  cancelled: boolean;
}

export interface SensitiveFound {
  kind: string;
  label: string;
}

export interface SensitiveScanResult {
  found: SensitiveFound[];
}

export interface StreamEventPayload {
  request_id: string;
  type: string;
  provider: string | null;
  text: string | null;
  message: string | null;
  specialty: string | null;
  label: string | null;
}

export interface HistoryView {
  id: number;
  ts: string;
  specialty: string;
  provider: string;
  model: string;
  status: string;
  preview: string;
}

export interface DeleteHistoryResult {
  deleted: number;
}

export interface FieldView {
  code: string;
  label: string;
}

export interface Settings {
  theme: string;
  save_body: boolean;
  mock_mode: boolean;
  privacy_first: boolean;
  developer_mode: boolean;
}

export interface ConversationClearResult {
  cleared: number;
  conversation_id: string | null;
}

export type RoutePreviewFull = RoutePreview & {
  classify: ClassifyResult;
};

export type ChatSendResult = ChatResult & {
  conversation_id: string | null;
};

export interface StreamStartResult {
  request_id: string;
  conversation_id: string | null;
  specialty: string;
  label: string;
  classify: ClassifyResult;
}

export interface Onboarding {
  done: boolean;
  step: number;
}

export interface Correction {
  id: number;
  from_code: string;
  to_code: string;
  from_label: string;
  to_label: string;
  count: number;
  updated_at: string;
}

export interface Preference {
  code: string;
  label: string;
  weight: number;
  updated_at: string;
}

export interface MemoryView {
  corrections: Correction[];
  preferences: Preference[];
}

export interface MemoryClearResult {
  deleted_corrections: number;
  deleted_preferences: number;
}

export interface McpEntryView {
  id: string;
  name: string;
  description: string;
  allowed: boolean;
  verified: boolean;
  blocked_reason: string | null;
}

export interface SkillMeta {
  id: string;
  title: string;
  description: string;
  size_bytes: number;
  sensitive_labels: string[];
  blocked_reason: string | null;
}

export interface SkillListResult {
  root: string;
  skills: SkillMeta[];
  truncated: boolean;
}

export interface SkillSensitiveFound {
  kind: string;
  label: string;
}

export interface SkillBody {
  id: string;
  title: string;
  description: string;
  body: string;
  size_bytes: number;
  sensitive_found: SkillSensitiveFound[];
}

export interface RoutingProviderStats {
  provider: string;
  total: number;
  succeeded: number;
  avg_latency_ms: number | null;
}

export interface RoutingSpecialtyStats {
  specialty: string;
  total: number;
  succeeded: number;
  avg_confidence: number | null;
}

export interface RoutingStatusStats {
  status: string;
  total: number;
}

export interface RoutingDayStats {
  day: string;
  questions: number;
  attempts: number;
  succeeded: number;
}

export interface RoutingStats {
  total: number;
  questions: number;
  questions_today: number;
  succeeded: number;
  failed: number;
  success_rate: number;
  avg_latency_ms: number | null;
  avg_confidence: number | null;
  by_provider: RoutingProviderStats[];
  by_specialty: RoutingSpecialtyStats[];
  by_status: RoutingStatusStats[];
  by_day: RoutingDayStats[];
}

export interface CategoryStat {
  category: string;
  label: string;
  total: number;
  top1: number;
  top3: number;
}

export interface EvalFailure {
  id: string;
  category: string;
  expected: string;
  got: string;
  top3_candidates: string[];
}

export interface EvalSetResult {
  name: string;
  frozen_at: string | null;
  role: EvalSetRole;
  question_files: string[];
  total: number;
  top1: number;
  top3: number;
  top1_percent: number;
  top3_percent: number;
}

export interface EvalReport {
  version: string;
  total: number;
  top1: number;
  top3: number;
  top1_percent: number;
  top3_percent: number;
  by_category: CategoryStat[];
  failures: EvalFailure[];
  sets: EvalSetResult[];
  holdout_total: number;
  holdout_top1: number;
  holdout_top3: number;
  holdout_top1_percent: number;
  holdout_top3_percent: number;
  holdout2_total: number;
  holdout2_top1: number;
  holdout2_top3: number;
  holdout2_top1_percent: number;
  holdout2_top3_percent: number;
  holdout3_total: number;
  holdout3_top1: number;
  holdout3_top3: number;
  holdout3_top1_percent: number;
  holdout3_top3_percent: number;
  holdout4_total: number;
  holdout4_top1: number;
  holdout4_top3: number;
  holdout4_top1_percent: number;
  holdout4_top3_percent: number;
  holdout5_total: number;
  holdout5_top1: number;
  holdout5_top3: number;
  holdout5_top1_percent: number;
  holdout5_top3_percent: number;
  holdout6_total: number;
  holdout6_top1: number;
  holdout6_top3: number;
  holdout6_top1_percent: number;
  holdout6_top3_percent: number;
  holdout7_total: number;
  holdout7_top1: number;
  holdout7_top3: number;
  holdout7_top1_percent: number;
  holdout7_top3_percent: number;
  holdout8_total: number;
  holdout8_top1: number;
  holdout8_top3: number;
  holdout8_top1_percent: number;
  holdout8_top3_percent: number;
  holdout9_total: number;
  holdout9_top1: number;
  holdout9_top3: number;
  holdout9_top1_percent: number;
  holdout9_top3_percent: number;
}

/** error.rs ERROR_CODES 엄격 미러 (contract.ts와 같은 집합). */
export const IPC_ERROR_CODES = [
  "BILLING_CONFIRM_REQUIRED", "CANCELLED", "CONFIRM_REQUIRED", "COST_GUARD_BLOCKED",
  "DEVELOPER_MODE_REQUIRED", "EMPTY_RESPONSE", "INTERNAL", "INVALID_INPUT",
  "KEY_INVALID", "MANIFEST_FALLBACK", "MCP_UNVERIFIED", "NETWORK",
  "NOT_CONNECTED", "PARTIAL_RESPONSE", "PAYMENT_REQUIRED", "PROVIDER_ERROR",
  "QUOTA_EXCEEDED", "SENSITIVE_CONFIRM_REQUIRED", "SESSION_BUSY", "SESSION_LIMIT",
  "SKILL_INVALID_ENCODING", "SKILL_NOT_FOUND", "SKILL_PATH_BLOCKED", "SKILL_READ_FAILED",
  "SKILL_ROOT_NOT_FOUND", "SKILL_TOO_LARGE", "STREAM_LIMIT", "TIMEOUT",
] as const;
export type IpcErrorCodeStrict = (typeof IPC_ERROR_CODES)[number];
