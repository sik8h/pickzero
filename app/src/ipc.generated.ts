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
  mock_env: boolean;
  manifest_warning: string | null;
  classifier_degraded: boolean;
  db_repair_warning: string | null;
}

export interface ProviderView {
  id: string;
  name: string;
  note: string;
  key_url: string;
  base_url: string;
  model: string;
  default_base_url: string;
  default_model: string;
  base_url_saved: boolean;
  model_saved: boolean;
  connected: boolean;
  last4: string | null;
  key_state: string;
  conditional: boolean;
  local: boolean;
  disabled_reason: string | null;
  cooldown_until: string | null;
  today_count: number;
  rpd_limit: number | null;
  rpd_used: number;
  rpd_limit_is_self_cap: boolean;
  rpd_limit_origin: string;
  manifest_warning: string | null;
  manifest_notice: string | null;
  warnings: string[];
  excluded_kind: string | null;
  excluded_reason: string | null;
}

export interface OllamaDetectResult {
  running: boolean;
  models: string[];
  models_truncated: boolean;
  cloud_excluded: number;
  version: string | null;
  message: string | null;
  mock: boolean;
}

export interface SetKeyResult {
  connected: boolean;
  last4: string | null;
  verified: boolean;
}

export interface DeleteKeyResult {
  connected: boolean;
  key_deleted: boolean;
  key_delete_state: string;
}

export interface TestResult {
  ok: boolean;
  kind: string;
  error_code: string | null;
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

export type ClassifyView = ClassifyResult & {
  learned_flip: boolean;
  learned_from_code: string | null;
  learned_from_label: string | null;
};

export interface RouteCandidate {
  provider: string;
  name: string;
  model: string;
  score: number;
  connected: boolean;
  excluded_reason: string | null;
  excluded_kind: string | null;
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
  error_code: string | null;
  latency_ms: number;
}

export interface Answer {
  provider: string;
  name: string;
  model: string;
  text: string;
  latency_ms: number;
  finish_reason: string | null;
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
  rpd_used: number;
  rpd_limit_is_self_cap: boolean;
  local: boolean;
  conditional: boolean;
  warnings: string[];
  percent: number | null;
  disabled_reason: string | null;
  cooldown_until: string | null;
  reset_note: string;
  reset_kind: string;
  next_reset_at: number | null;
  rpm_limit: number | null;
  rpm_used: number | null;
  tpm_limit: number | null;
  tpm_used: number | null;
  monthly_limit: number | null;
  monthly_used: number | null;
  tpd_limit: number | null;
  tpd_used: number | null;
  neurons_limit: number | null;
  monthly_tokens_limit: number | null;
  monthly_tokens_used: number | null;
  cumulative_tokens_limit: number | null;
  cumulative_tokens_used: number | null;
  rpd_limit_origin: string;
  rpm_limit_origin: string;
  tpm_limit_origin: string;
  tpd_limit_origin: string;
  monthly_limit_origin: string;
  monthly_tokens_limit_origin: string;
  cumulative_tokens_limit_origin: string;
  neurons_limit_origin: string;
  limit_note: string | null;
  manifest_warning: string | null;
  manifest_notice: string | null;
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
  count: number;
}

export interface SensitiveScanResult {
  found: SensitiveFound[];
}

export interface StreamEventPayload {
  request_id: string;
  type: string;
  provider: string | null;
  model: string | null;
  text: string | null;
  message: string | null;
  specialty: string | null;
  label: string | null;
  finish_reason: string | null;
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

export interface HistorySnapshot {
  items: HistoryView[];
  total: number;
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
  classify: ClassifyView;
};

export type ChatSendResult = ChatResult & {
  conversation_id: string | null;
};

export interface StreamStartResult {
  request_id: string;
  conversation_id: string | null;
  specialty: string;
  label: string;
  classify: ClassifyView;
}

export interface Onboarding {
  done: boolean;
  step: number;
  provider: string | null;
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
  manual_weight: number;
  learned_weight: number;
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

export interface PreferenceDeleteResult {
  deleted: number;
  code: string;
  weight: number;
  manual_weight: number;
  learned_weight: number;
}

export interface McpEntryView {
  id: string;
  name: string;
  description: string;
  allowed: boolean;
  verified: boolean;
  consentable: boolean;
  has_consent: boolean;
  scope: string;
  definition_hash: string;
  blocked_reason: string | null;
}

export interface SkillMeta {
  id: string;
  title: string;
  description: string;
  size_bytes: number;
  modified_unix_ms: number;
  content_hash: string;
  sensitive_found: SkillSensitiveFound[];
  blocked_reason: string | null;
}

export interface SkillListResult {
  root: string;
  skills: SkillMeta[];
  truncated: boolean;
  skipped_links: number;
  skipped_unreadable: number;
  skipped_bad_paths: number;
}

export interface SkillSensitiveFound {
  kind: string;
  label: string;
  count: number;
}

export interface SkillBody {
  id: string;
  title: string;
  description: string;
  body: string;
  size_bytes: number;
  content_hash: string;
  modified_unix_ms: number;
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
  since_unix: number;
  generated_at: string;
  total: number;
  questions: number;
  questions_today: number;
  succeeded: number;
  failed: number;
  eligible_total: number;
  eligible_succeeded: number;
  excluded_blocked: number;
  excluded_cancelled: number;
  excluded_mock: number;
  excluded_test: number;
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
  "ANSWER_TOO_LARGE", "BILLING_CONFIRM_REQUIRED", "CANCELLED", "CONFIRM_REQUIRED",
  "COST_GUARD_BLOCKED", "DEVELOPER_MODE_REQUIRED", "EMPTY_RESPONSE", "INTERNAL",
  "INVALID_INPUT", "KEY_INVALID", "MANIFEST_FALLBACK", "MCP_UNVERIFIED",
  "MOCK_MODE_BLOCKED", "NETWORK", "NOT_CONNECTED", "PARTIAL_RESPONSE",
  "PAYMENT_REQUIRED", "PROVIDER_ERROR", "QUOTA_EXCEEDED", "SENSITIVE_CONFIRM_REQUIRED",
  "SESSION_BUSY", "SESSION_LIMIT", "SKILL_INVALID_ENCODING", "SKILL_NOT_FOUND",
  "SKILL_PATH_BLOCKED", "SKILL_READ_FAILED", "SKILL_ROOT_NOT_FOUND", "SKILL_TOO_LARGE",
  "STREAM_LIMIT", "TIMEOUT",
] as const;
export type IpcErrorCodeStrict = (typeof IPC_ERROR_CODES)[number];
