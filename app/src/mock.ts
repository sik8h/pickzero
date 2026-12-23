// PickZero 미리보기 모의 백엔드 (0.6.0 분리, 0.6.2 동봉 분리).
// Tauri 백엔드가 없을 때만 main.ts가 동적 import로 불러옵니다. 실제 AI 호출·키 저장은 없습니다.
// 프로덕션 빌드(npm run build)는 이 파일의 산출물(mock.js·소스맵)을 dist에서 제외하므로
// 설치파일에 들어가지 않습니다. 미리보기·캡처·개발자 모드 연습은 npm run build:dev로
// mock.js를 포함한 dist를 만들어 씁니다. 설치본의 개발자 모드·모의 모드·평가 화면은
// Rust 백엔드(settings/eval_run 등)가 담당하므로 이 파일이 없어도 그대로 동작합니다.
import { APP_VERSION, EVAL_VERSION, FALLBACK_SPECIALTIES, HISTORY_LIST_LIMIT, SENSITIVE_SCOPE_CONTEXT_MARKER, SENSITIVE_SCOPE_CURRENT_MARKER } from "./contract.js";
import {
  attachmentExtRejectReason, cleanAttachmentName, isEmptyAttachmentText,
  isLikelyBrokenEncoding, neutralizeAttachmentDelimiters, stripLeadingBom,
} from "./attach.js";
import type {
  Answer, AppInfo, Attachment, Attempt, Candidate, ChatResult, ClassifyResult,
  EvalResult, EvalSet, HistoryItem, McpItem, MemoryData, OllamaDetect, Onboarding, Provider,
  MemoryClearResult, MemoryCorrection, Quota, RoutePreviewFull, RoutingStats, SensitiveFound, Settings, SkillBody, SkillListResult,
  SkillMeta, StreamPayload, StreamStartResult,
} from "./contract.js";

const delay = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
const specialtyLabel = (code: string): string =>
  FALLBACK_SPECIALTIES.find(([c]) => c === code)?.[1] ?? code;

/* ---------- 모의 스트리밍 이벤트 버스 ---------- */
type StreamHandler = (payload: StreamPayload) => void;
const mockStreamListeners = new Set<StreamHandler>();
function mockEmitStream(payload: StreamPayload): void {
  for (const fn of [...mockStreamListeners]) fn(payload);
}
export function listenMockStream(handler: StreamHandler): () => void {
  mockStreamListeners.add(handler);
  return () => { mockStreamListeners.delete(handler); };
}

/* ---------- 모의 데이터 (브라우저 프리뷰·캡처용, 실제 호출 없음) ---------- */
const mockProviders: Provider[] = [
  { id: "gemini", name: "Google Gemini API", note: "허용목록 모델(gemini-3.5-flash-lite)만 통과합니다. 조사·요약·글쓰기 강함. 무료 입력은 제품 개선에 쓰일 수 있고, 결제수단 등록 계정은 한도 안에서도 업체 요금제에 따라 과금될 수 있습니다. 공식 한도 미공개라 자체 상한(분당 10회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰)을 적용합니다.", key_url: "https://aistudio.google.com/apikey", base_url: "https://generativelanguage.googleapis.com/v1beta/openai", model: "gemini-3.5-flash-lite", connected: true, last4: "8f2a", conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 34, rpd_limit: 100, rpd_used: 34, rpd_limit_is_self_cap: true, warnings: ["training-use", "human-review-possible", "auto-charge-risk"] },
  { id: "groq", name: "Groq", note: "허용목록 모델(openai/gpt-oss-120b)만 통과합니다. 매우 빠름. 코딩·추론 강함. 결제수단 등록 계정은 한도 안에서도 업체 요금제에 따라 과금될 수 있습니다. 표시 한도(분당 10회·하루 100회·분당 8천 토큰·하루 20만 토큰)는 공식 문서 표기가 서로 충돌해 확정값이 아닌 보수값이며, 실제 한도는 Groq 콘솔 Limits 페이지 표시가 기준입니다. 월간 토큰은 자체 상한 월 200만 토큰을 적용합니다.", key_url: "https://console.groq.com/keys", base_url: "https://api.groq.com/openai/v1", model: "openai/gpt-oss-120b", connected: true, last4: "c41d", conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 61, rpd_limit: 100, rpd_used: 61, rpd_limit_is_self_cap: false, warnings: ["auto-charge-risk"] },
  { id: "openrouter", name: "OpenRouter (무료 표기 모델만)", note: "무료 표기 모델(openrouter/free 또는 업체/모델:free)만 통과합니다. 공식 한도는 분당 20회·하루 50회 수준입니다. 다만 결제수단 등록 계정은 업체 정책·조건 변경에 따라 과금될 수 있으며, 이 프로그램은 계정 결제 상태를 알 수 없습니다. 토큰 한도는 미공개라 자체 상한(분당 6만 토큰·하루 50만 토큰·월 200만 토큰)을 적용합니다.", key_url: "https://openrouter.ai/settings/keys", base_url: "https://openrouter.ai/api/v1", model: "openrouter/free", connected: true, last4: "77b0", conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 44, rpd_limit: 50, rpd_used: 44, rpd_limit_is_self_cap: false, warnings: ["free-models-not-for-production", "auto-charge-risk"] },
  { id: "cloudflare", name: "Cloudflare Workers AI", note: "허용목록 모델(@cf/openai/gpt-oss-120b)만 통과합니다. 공식 한도는 분당 300회·하루 10,000 Neurons까지 무료 등급이며, 결제수단 등록 계정은 초과분이 과금될 수 있습니다. Neurons 자체는 이 프로그램이 측정하지 못해, 자체 상한(하루 50회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰 프록시)으로 호출을 막습니다. 프록시 상한 안이어도 Neurons 사용량에 따라 무료 등급을 넘을 수 있으니 실제 사용량은 업체 화면에서 확인해 주세요. 주소의 계정ID를 본인 것으로 바꾸세요.", key_url: "https://dash.cloudflare.com", base_url: "https://api.cloudflare.com/client/v4/accounts/계정ID/ai/v1", model: "@cf/openai/gpt-oss-120b", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: 50, rpd_used: 0, rpd_limit_is_self_cap: true, warnings: ["auto-charge-risk"] },
  { id: "nvidia", name: "NVIDIA API Catalog", note: "허용목록 모델(openai/gpt-oss-120b)만 통과합니다. 프로토타이핑·개인 실험용. 기밀 입력 금지. 결제수단 등록 계정은 정책 변경 시 과금될 수 있습니다. 공식 FAQ 약 분당 40회이나 확정 한도가 아니라 자체 상한(분당 30회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰)을 유지합니다.", key_url: "https://build.nvidia.com", base_url: "https://integrate.api.nvidia.com/v1", model: "openai/gpt-oss-120b", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: 100, rpd_used: 0, rpd_limit_is_self_cap: true, warnings: ["experimental-only", "confidential-input-prohibited", "auto-charge-risk"] },
  { id: "sambanova", name: "SambaNova", note: "허용목록 모델(gpt-oss-120b, gemma-4-31B-it)만 통과합니다. 공식 한도는 모델별(분당 20회·하루 20회·하루 20만 토큰)이나 이 프로그램은 모델별 수치를 업체 합산으로 보수적으로 적용합니다. 결제수단 등록 계정은 한도 안에서도 업체 요금제에 따라 과금될 수 있습니다. 분당·월간 토큰 한도는 미공개라 자체 상한 분당 6만 토큰·월 200만 토큰을 적용합니다.", key_url: "https://cloud.sambanova.ai", base_url: "https://api.sambanova.ai/v1", model: "gpt-oss-120b", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: 20, rpd_used: 0, rpd_limit_is_self_cap: false, warnings: ["experimental-only", "auto-charge-risk"] },
  { id: "glm", name: "GLM (Z.ai, 허용 Flash만)", note: "Flash라고 전부 무료가 아닙니다. 검증된 무료 Flash 정확 모델명(glm-4.7-flash·glm-4.5-flash·glm-4.6v-flash)만 통과하고 유료 glm-5.3-flash는 차단합니다. 결제수단 등록 계정은 한도 초과 시 과금될 수 있습니다. 한국은 사용 금지 지역이 아니어서 가입 가능하나 한국 카드 결제 성공은 미확정입니다. 공식 한도 미공개라 자체 상한(분당 60회·하루 200회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰)을 적용합니다.", key_url: "https://z.ai/manage-apikey/apikey-list", base_url: "https://api.z.ai/api/openai/v1", model: "glm-4.7-flash", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: 200, rpd_used: 0, rpd_limit_is_self_cap: true, warnings: ["auto-charge-risk", "korea-payment-unverified"] },
  { id: "cohere", name: "Cohere Trial", note: "허용목록 모델(command-a-03-2025)만 통과합니다. 공식 한도는 분당 20회·월 1,000회 체험 한도이며 상업 사용 불가. 운영 키·결제수단 등록 계정은 과금될 수 있습니다. Trial 모델이 확대됐으나 정확한 모델ID 미확인 모델은 허용목록에 넣지 않습니다. 일일 횟수·토큰 한도는 미공개라 자체 상한(하루 100회·분당 6만 토큰·하루 20만 토큰·월 200만 토큰)을 적용하고, 하루 자체 상한은 UTC 자정 이후 사용량과 최근 24시간 사용량 중 큰 쪽으로 검사합니다.", key_url: "https://dashboard.cohere.com/api-keys", base_url: "https://api.cohere.com/v2", model: "command-a-03-2025", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: 100, rpd_used: 0, rpd_limit_is_self_cap: true, warnings: ["commercial-use-prohibited", "auto-charge-risk"] },
  { id: "cerebras", name: "Cerebras 체험 (조건부)", note: "상시 무료 아님. $5 체험·30일·결제수단 필요. 허용목록 모델(gpt-oss-120b)만 통과하며, 체험 만료·한도 초과 시 등록된 결제수단으로 과금될 수 있습니다. 만료일은 자동 검사하지 않으니 체험 만료일을 직접 확인하세요. 공식 한도는 분당 5회·하루 100만 토큰이며, 체험 크레딧 소모를 묶기 위해 자체 상한(하루 200회·분당 12만 토큰·누적 200만 토큰)을 적용합니다. 누적은 이 프로그램에 보관된 사용 기록 합계 기준입니다. 누적 합계는 이 PC에 보관된 사용 기록 기준이라 데이터베이스 삭제·빈 데이터베이스 복원·다른 PC 사용·400일 지난 기록 자동 정리 뒤에는 줄어들거나 초기화될 수 있습니다. 실제 체험 크레딧 잔액은 업체 화면에서 직접 확인해 주세요.", key_url: "https://cloud.cerebras.ai", base_url: "https://api.cerebras.ai/v1", model: "gpt-oss-120b", connected: false, last4: null, conditional: true, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: 200, rpd_used: 0, rpd_limit_is_self_cap: true, warnings: ["payment-method-required", "auto-charge-risk", "expiry-30d"] },
  { id: "ollama", name: "내 PC Ollama (로컬 실행)", note: "내 PC 설치 시 작동. 키는 필요 없습니다. 로컬 설치 모델만 허용하며, 클라우드 모델은 내 PC 주소를 거쳐도 외부 전송·사용량 과금 대상이라 차단합니다. 저장할 때는 이름 패턴(:cloud·-cloud)으로, 호출 직전에는 Ollama의 원격 표시로 확인하므로 별칭으로 바꾼 클라우드 모델은 저장돼도 호출할 때 막습니다.", key_url: "https://ollama.com/download", base_url: "http://127.0.0.1:11434/v1", model: "qwen3:8b", connected: true, last4: null, conditional: false, local: true, disabled_reason: null, cooldown_until: null, today_count: 5, rpd_limit: null, rpd_used: 5, rpd_limit_is_self_cap: false, warnings: ["model-license-check", "cloud-model-blocked"] },
  { id: "custom", name: "기타 OpenAI 호환 API", note: "주소와 모델명을 직접 입력하는 확장 칸입니다. 무료 보장 없음. 모델명은 검증된 허용목록 합집합 또는 openrouter/free만 통과하며, 임의 업체/모델:free 표기는 통과하지 않습니다. 자체 상한(분당 10회·하루 100회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰)을 적용합니다.", key_url: "", base_url: "", model: "", connected: false, last4: null, conditional: true, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: 100, rpd_used: 0, rpd_limit_is_self_cap: true, warnings: ["auto-charge-risk"] },
];
/* 저장값·기본값 구분(결함6): 모의 초기값은 기본값이며, 저장하면
   base_url_saved/model_saved가 켜지고 연결 해제하면 꺼집니다. */
for (const p of mockProviders) {
  p.default_base_url = p.base_url;
  p.default_model = p.model;
  p.base_url_saved = false;
  p.model_saved = false;
  p.manifest_warning = null;
  p.manifest_notice = null;
}
/* 카드 한도 근거(CU2): 한도 화면 origins 표 첫 값과 같은 구분입니다. */
const MOCK_RPD_ORIGINS: Record<string, string> = {
  gemini: "self_cap", groq: "conservative", openrouter: "official",
  cloudflare: "self_cap", nvidia: "self_cap", sambanova: "conservative",
  glm: "self_cap", cohere: "self_cap", cerebras: "self_cap",
  ollama: "not_applicable", custom: "self_cap",
};
for (const p of mockProviders) p.rpd_limit_origin = MOCK_RPD_ORIGINS[p.id] ?? "unknown";
/* 모의 초기 설정은 백엔드 기본값(types.rs Settings::default)과 같습니다
   (V2+BN2): 개인정보 우선 켜짐, 모의·개발자 꺼짐. 미리보기 모의 자체는
   화면의 IS_PREVIEW 잠금이 표시하므로 mock_mode 기본값을 켤 필요가 없고,
   켜 두면 개발자 꺼짐+모의 켜짐의 어긋난 조합이 됩니다. */
let mockSettings: Settings = { theme: "system", save_body: false, mock_mode: false, privacy_first: true, developer_mode: false };
/** 백엔드 settings_get 마스킹 흉내(V2+BN2): 개발자 모드가 꺼져 있으면
 * 저장된 mock_mode가 켜져 있어도 꺼진 것으로 보여줍니다. */
function mockSettingsView(): Settings {
  return { ...mockSettings, mock_mode: mockSettings.developer_mode ? mockSettings.mock_mode : false };
}
let mockHistory: HistoryItem[] = [
  { id: 3, ts: "2026-12-17T17:42:00+09:00", specialty: "writing:devlog", provider: "gemini", model: "gemini-3.5-flash-lite", status: "success", preview: "모의 · 개발일지 · Google Gemini · gemini-3.5-flash-lite" },
  { id: 2, ts: "2026-12-17T16:05:00+09:00", specialty: "code:debug", provider: "groq", model: "openai/gpt-oss-120b", status: "success", preview: "모의 · 버그 수정 · Groq · openai/gpt-oss-120b" },
  { id: 1, ts: "2026-12-16T21:18:00+09:00", specialty: "game:design", provider: "openrouter", model: "openrouter/free", status: "success", preview: "모의 · 게임 기획 · OpenRouter (무료 표기 모델만) · openrouter/free" },
];
/** 모의 기록 1건 추가(DD2 결함4): 백엔드 모의와 같은 preview 표식
 * ("모의 · …")으로 실제 기록과 구분하고, 성공뿐 아니라 실패·취소도
 * 기록합니다(호출 전 차단·제외는 백엔드와 같이 기록하지 않음). */
function pushMockHistory(p: Provider, specialty: string, status: string): void {
  mockHistory.unshift({
    id: Date.now() + mockHistory.length, ts: new Date().toISOString(), specialty,
    provider: p.id, model: p.model, status,
    preview: `모의 · ${specialtyLabel(specialty)} · ${p.name} · ${p.model}`,
  });
}

/* 3단계 모의 상태(미리보기 전용). 마법사는 첫 실행처럼 done=false로 시작합니다. */
let mockOnboarding: Onboarding = { done: false, step: 1, provider: null };
const mockNow = (): string => new Date().toISOString();
/** 쿨다운 유효 판정(BC2): 백엔드처럼 파싱한 시각으로 비교합니다.
 * 문자열 사전순 비교는 오프셋·소수초 표기에서 어긋납니다. */
const mockCooldownActive = (until: string | null | undefined): boolean => {
  if (!until) return false;
  const t = Date.parse(until);
  return Number.isNaN(t) ? until.trim().length > 0 : t > Date.now();
};
/** 쿨다운 만료 시각을 내 PC 시간으로 표시합니다(UTC 원문 금지, BC2). */
const mockFormatCooldownUntil = (iso: string): string => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "시각 정보 없음" : `${d.toLocaleString("ko-KR")} (내 PC 시간)`;
};
let mockMemory: MemoryData = {
  corrections: [{ id: 1, from_code: "writing:blog", to_code: "writing:devlog",
    from_label: specialtyLabel("writing:blog"), to_label: specialtyLabel("writing:devlog"),
    count: 2, updated_at: "2026-12-17T17:42:00+09:00" }],
  // 백엔드와 같은 성분 분리: 총합=수동+학습(교정 2회면 바꾼 분야 +2, 원래 -1).
  preferences: [
    { code: "writing:devlog", label: specialtyLabel("writing:devlog"), weight: 2,
      manual_weight: 0, learned_weight: 2, updated_at: "2026-12-17T17:42:00+09:00" },
    { code: "game:design", label: specialtyLabel("game:design"), weight: 0.8,
      manual_weight: 0.8, learned_weight: 0, updated_at: "2026-12-17T17:42:00+09:00" },
    { code: "writing:blog", label: specialtyLabel("writing:blog"), weight: -1,
      manual_weight: 0, learned_weight: -1, updated_at: "2026-12-17T17:42:00+09:00" },
  ],
};
/* 모의 교정 멱등 키(AR2+BW2): 백엔드 correction_once_keys 흉내. */
const mockCorrectionOnceKeys = new Map<string, string>();
let mockCorrectionSeq = 0;
/** 모의 선호 성분 재계산: 학습분은 교정 기록에서 유도하고 총합 0 상쇄
 * 성분도 백엔드처럼 표시 목록에 남깁니다. */
function mockRefreshPreferences(): void {
  const prevByCode = new Map(mockMemory.preferences.map((x) => [x.code, x]));
  const manual = new Map(mockMemory.preferences.map((x) => [x.code, x.manual_weight]));
  const codes = new Set<string>([...manual.keys()]);
  for (const c of mockMemory.corrections) { codes.add(c.from_code); codes.add(c.to_code); }
  const next = [];
  for (const code of codes) {
    const learned = mockMemory.corrections.reduce((sum, c) =>
      sum + (c.to_code === code ? c.count : 0) - (c.from_code === code ? c.count * 0.5 : 0), 0);
    const manualWeight = manual.get(code) ?? 0;
    if (manualWeight === 0 && learned === 0) continue;
    // 성분이 그대로인 선호의 updated_at은 일괄 교체하지 않습니다(DU2):
    // 바뀐·새로 생긴 항목만 지금 시각으로 갱신합니다.
    const prev = prevByCode.get(code);
    const unchanged = prev !== undefined
      && prev.manual_weight === manualWeight && prev.learned_weight === learned;
    next.push({ code, label: specialtyLabel(code),
      weight: Math.max(-10, Math.min(10, Math.round((manualWeight + learned) * 100) / 100)),
      manual_weight: manualWeight, learned_weight: learned,
      updated_at: unchanged ? prev.updated_at : mockNow() });
  }
  mockMemory.preferences = next.sort((a, b) => b.weight - a.weight || a.code.localeCompare(b.code));
}
/* 백엔드 내장 카탈로그(mcp.rs MCP_CATALOG 4종)와 동일: 전부
 * verified=false라 허용 자체가 MCP_UNVERIFIED로 거부됩니다.
 * definition_hash는 백엔드와 같은 정규 문자열(id·이름·설명·범위·정의)의
 * SHA-256입니다. 동의는 해시·범위에 결합되며, blocked_reason은 저장값을
 * 그대로 쓰지 않고 매번 다시 계산합니다(백엔드 mcp_list와 같은 규칙). */
const MOCK_MCP_BLOCKED_UNVERIFIED =
  "검증 미완료: 도구 정의 고정·해시 대조 전이라 기본 차단됩니다.";
const MOCK_MCP_BLOCKED_NOT_APPROVED = "사용자 승인 전이라 차단되어 있습니다.";
const MOCK_MCP_BLOCKED_DEFINITION_CHANGED =
  "도구 정의·승인 범위가 바뀌어 이전 승인이 무효입니다. 내용을 확인하고 다시 승인해 주세요.";
const MOCK_MCP_BLOCKED_INCOMPLETE_DEFINITION =
  "검증됐지만 승인 범위·도구 정의가 비어 있어 허용할 수 없습니다. 도구 정의가 완성된 뒤 다시 시도해 주세요.";
let mockMcp: McpItem[] = [
  { id: "you-search", name: "You 검색 MCP", description: "웹 검색 도구 후보(미구현·실연결 없음, 호출 한도 미집행). 도구 정의 검증 전 차단.",
    allowed: false, verified: false, consentable: false, has_consent: false, scope: "web-search:read-only",
    definition_hash: "67e84c995d6c6887d7381ae97776191637014e4a1d08d3278efac6dabcbe0188",
    blocked_reason: MOCK_MCP_BLOCKED_UNVERIFIED },
  { id: "filesystem-readonly", name: "파일 읽기 MCP", description: "파일 읽기 도구 후보(미구현·실연결 없음, 허용 폴더 범위 미집행). 경로 범위 검증 전 차단.",
    allowed: false, verified: false, consentable: false, has_consent: false, scope: "filesystem:read-only:allowed-folders",
    definition_hash: "5375ffa6e8686b10eb8c23614212edb0fb3f02b88f807acf35a6f8bb9c8191bc",
    blocked_reason: MOCK_MCP_BLOCKED_UNVERIFIED },
  { id: "web-fetch", name: "웹 페이지 가져오기 MCP", description: "URL 본문 가져오기 도구 후보(미구현·실연결 없음, 외부 콘텐츠 격리 미집행). 격리 검증 전 차단.",
    allowed: false, verified: false, consentable: false, has_consent: false, scope: "web-fetch:read-only",
    definition_hash: "96901e10b2a782fbac5a58dd825274a344f26be0c589ef47fca2fd9563c05dd7",
    blocked_reason: MOCK_MCP_BLOCKED_UNVERIFIED },
  { id: "sqlite-readonly", name: "SQLite 조회 MCP", description: "로컬 DB 조회 도구 후보(미구현·실연결 없음, 읽기 전용 쿼리 범위 미집행). 쿼리 범위 검증 전 차단.",
    allowed: false, verified: false, consentable: false, has_consent: false, scope: "sqlite:read-only",
    definition_hash: "34bad4cf7ba93f5bf40268e5666744a7d02c334312930ee362a42a578a85d5d5",
    blocked_reason: MOCK_MCP_BLOCKED_UNVERIFIED },
];
/* 모의 동의 기록: 승인 당시 해시·범위를 저장해 백엔드처럼 결합합니다. */
const mockMcpConsents = new Map<string, { definition_hash: string; scope: string }>();
function mockMcpView(item: McpItem): McpItem {
  const consent = mockMcpConsents.get(item.id);
  // 백엔드 consentable과 같은 판정(ES2): 검증 완료+범위 존재.
  // 모의 카탈로그 정의 원문은 비어 있지 않다.
  const consentable = item.verified && !!item.scope.trim();
  const allowed = consentable && !!consent
    && consent.definition_hash === item.definition_hash && consent.scope === item.scope;
  // 백엔드 mcp_list와 같은 병기 규칙(DW2): 미검증 사유가 정의 변경
  // 사실을 가리지 않게 두 사유를 함께 보여줍니다.
  const definitionChanged = !!consent
    && (consent.definition_hash !== item.definition_hash
      || consent.scope !== item.scope);
  const reasons = allowed ? []
    : [...(!item.verified ? [MOCK_MCP_BLOCKED_UNVERIFIED]
        : !consentable ? [MOCK_MCP_BLOCKED_INCOMPLETE_DEFINITION] : []),
       ...(definitionChanged ? [MOCK_MCP_BLOCKED_DEFINITION_CHANGED] : [])];
  const blocked_reason = allowed ? null
    : reasons.length ? reasons.join(" ")
    : MOCK_MCP_BLOCKED_NOT_APPROVED;
  return { ...item, allowed, consentable, has_consent: !!consent, blocked_reason };
}
/* 모의 로컬 스킬(미리보기 전용). 실제 폴더를 읽지 않습니다.
 * 존재 검사는 백엔드와 같은 fail-closed입니다: 모의 폴더(mock-skills)
 * 밖의 경로는 없는 폴더로 보고 SKILL_ROOT_NOT_FOUND로 거부합니다(AD2). */
const MOCK_SKILL_ROOT = "mock-skills";
/* 서식 문자(Cf) 판정: 백엔드 error::is_format_char와 같은 범위(AU2). */
const MOCK_CF_RE = /[\u00ad\u0600-\u0605\u061c\u06dd\u070f\u0890-\u0891\u08e2\u180e\u200b-\u200f\u202a-\u202e\u2060-\u2064\u2066-\u206f\ufeff\ufff9-\ufffb\u{110bd}\u{110cd}\u{13430}-\u{1343f}\u{1bca0}-\u{1bca3}\u{1d173}-\u{1d182}\u{e0001}\u{e0020}-\u{e007f}]/u;
function mockSkillRoot(raw: unknown): string {
  // 백엔드와 같이 감싼 따옴표를 반복해서 벗긴 뒤 검사합니다(DV2).
  let root = String(raw ?? "").trim();
  for (;;) {
    if (root.length >= 2 && (root.startsWith('"') || root.startsWith("'"))
      && root.endsWith(root.charAt(0)))
      root = root.slice(1, -1).trim();
    else break;
  }
  if (!root) throw new Error("INVALID_INPUT:스킬 폴더 경로를 입력해 주세요.");
  if ([...root].length > 8192)
    throw new Error("INVALID_INPUT:스킬 폴더 경로가 너무 깁니다. 8192자 이하로 입력해 주세요.");
  if (/[\u0000-\u001f\u007f]/.test(root) || MOCK_CF_RE.test(root))
    throw new Error("INVALID_INPUT:스킬 폴더 경로에 쓸 수 없는 문자가 있습니다.");
  // UNC·장치 경로·드라이브 상대 경로는 백엔드와 같이 거부합니다(AU2).
  if (/^[\\/]{2}/.test(root) || /^\\\?\?\\/.test(root)
      || (/^[A-Za-z]:/.test(root) && !/^[A-Za-z]:[\\/]/.test(root)))
    throw new Error("INVALID_INPUT:네트워크 공유(UNC)·장치 경로는 스킬 폴더로 쓸 수 없습니다. 내 PC의 로컬 폴더를 지정해 주세요.");
  if (root !== MOCK_SKILL_ROOT)
    throw new Error(`SKILL_ROOT_NOT_FOUND:스킬 폴더를 찾지 못했습니다. 경로가 맞는지 확인해 주세요. (미리보기 모의에서는 ${MOCK_SKILL_ROOT} 폴더만 있습니다.)`);
  return root;
}
const mockSkills: SkillMeta[] = [
  { id: "sensitive-practice/SKILL.md", title: "민감정보 경고 연습 (모의)",
    description: "목록 단계 민감 경고를 재현하는 모의 항목입니다. 연락처 예시 user@example.com, 전화 010-0000-0000이 들어 있습니다.",
    size_bytes: 210, modified_unix_ms: 1_700_000_000_000,
    content_hash: "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90a1",
    sensitive_found: [], blocked_reason: null },
  { id: "blog-writing/SKILL.md", title: "블로그 글쓰기 (모의)",
    description: "제목 후보와 도입부를 다듬는 지침입니다. 모의 목록입니다.",
    size_bytes: 182, modified_unix_ms: 1_700_000_000_000,
    content_hash: "989f8d34d13f9d063fe0028846226dab6eff0815acfd624091644c7d9bb3a606",
    sensitive_found: [], blocked_reason: null },
  { id: "devlog/SKILL.md", title: "개발일지 (모의)",
    description: "개발일지 말투와 구성 지침입니다. 모의 목록입니다.",
    size_bytes: 175, modified_unix_ms: 1_700_000_000_000,
    content_hash: "ee543d57ee6871cc7bf91e1de51cc74a0aa3e4eacdf2bb57188e2385f85969ba",
    sensitive_found: [], blocked_reason: null },
  { id: "large/SKILL.md", title: "큰 스킬 (모의)",
    description: "64KB 상한 초과를 흉내 내는 모의 항목입니다. 백엔드와 같이 목록에서 사용 불가로 표시돼 선택할 수 없습니다.",
    size_bytes: 70_000, modified_unix_ms: 1_700_000_000_000,
    content_hash: "",
    sensitive_found: [],
    blocked_reason: "파일이 64KB를 넘어 쓸 수 없습니다. (지금 69KB)" },
  { id: "broken-encoding/SKILL.md", title: "깨진 인코딩 스킬 (모의)",
    description: "UTF-8이 아닌 스킬 파일의 오류 표시를 연습하는 모의 항목입니다.",
    size_bytes: 128, modified_unix_ms: 1_700_000_000_000,
    content_hash: "",
    sensitive_found: [],
    blocked_reason: "UTF-8 텍스트가 아니라 읽을 수 없습니다." },
  { id: "unreadable/SKILL.md", title: "읽기 실패 스킬 (모의)",
    description: "파일 열기 실패 오류 표시를 연습하는 모의 항목입니다.",
    size_bytes: 128, modified_unix_ms: 1_700_000_000_000,
    content_hash: "",
    sensitive_found: [],
    blocked_reason: "파일을 열지 못해 읽을 수 없습니다." },
];
/* 모의 평가 수치(RR 결함6): 실앱 sets 원소 계약(name·frozen_at·role·
   question_files·total·top1·top3·백분율)만 싣고, 분야별·실패 표는
   최상위 by_category·failures(개발 문항 기준)가 유일한 원본입니다.
   세트는 개발+홀드아웃1~11 총 12개이며 홀드아웃10·11도 sets
   원소로만 옵니다(최상위 평면 필드 없음, CONTRACT와 동일).
   수치는 서로 정합합니다: 개발 10문항 중 1순위 7·3순위 9,
   분야별 합계가 같고, 실패 3건 중 3순위 밖은 1건뿐입니다.
   실제 측정값이 아님을 화면 배너로 밝힙니다. */
const mockEvalSet = (name: string, role: string, total: number,
  top1: number, top3: number): EvalSet => ({
  name, frozen_at: null, role, question_files: [], total, top1, top3,
  top1_percent: total ? (top1 / total) * 100 : 0,
  top3_percent: total ? (top3 / total) * 100 : 0,
});
const mockEvalSets: EvalSet[] = [
  mockEvalSet("개발 문항 (모의)", "development", 10, 7, 9),
  mockEvalSet("홀드아웃1 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃2 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃3 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃4 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃5 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃6 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃7 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃8 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃9 (모의)", "development", 5, 3, 4),
  mockEvalSet("홀드아웃10 (모의)", "development", 5, 4, 5),
  mockEvalSet("홀드아웃11 (모의)", "final_gate", 5, 5, 5),
];
const mockEvalByCategory = [
  { category: "code", label: "코딩 (모의)", total: 5, top1: 4, top3: 5 },
  { category: "writing", label: "글쓰기 (모의)", total: 5, top1: 3, top3: 4 },
];
/* 실패 category는 기대 분야(expected)와 같고, top3_candidates
   1위는 got입니다. 3건 중 기대 분야가 3순위 밖인 것은 1건이라
   top3=9(10-1)와 맞습니다. */
const mockEvalFailures = [
  { id: "mock-1", category: "code:debug", expected: "code:debug", got: "code:generate",
    top3_candidates: ["code:generate", "code:debug", "code:review"] },
  { id: "mock-2", category: "writing:devlog", expected: "writing:devlog", got: "writing:blog",
    top3_candidates: ["writing:blog", "writing:devlog", "writing:edit"] },
  { id: "mock-3", category: "writing:blog", expected: "writing:blog", got: "creative:story",
    top3_candidates: ["creative:story", "general", "qa:knowledge"] },
];

const CLASSIFY_RULES: Array<[string, string[]]> = [
  ["code:debug", ["버그", "에러", "오류", "크래시", "왜 안", "디버그"]],
  ["code:review", ["코드 검토", "리뷰해", "보안 검토"]],
  ["code:explain", ["이 함수", "코드 설명", "무슨 뜻"]],
  ["code:generate", ["코드", "함수 만들", "스크립트", "파이썬", "gdscript", "자바스크립트", "프로그램 만들"]],
  ["game:art-prompt", ["프롬프트", "그림체", "3d 모델"]],
  ["game:content", ["퀘스트 대사", "아이템 이름", "npc 대사"]],
  ["game:design", ["게임", "밸런스", "기획", "레벨 디자인", "성장 시스템"]],
  ["writing:devlog", ["개발일지", "쇼츠 대본"]],
  ["writing:edit", ["다듬", "교정", "자연스럽게 고쳐"]],
  ["writing:blog", ["블로그", "제목", "게시글", "글 써"]],
  ["research:price", ["가격", "한도 얼마", "얼마예요", "요금"]],
  ["research:compare", ["비교", "뭐가 좋", "어느 게", "추천해"]],
  ["research:fact", ["조사", "최신", "출처", "찾아줘"]],
  ["summary:meeting", ["회의", "결정 사항"]],
  ["summary:doc", ["요약", "핵심만", "줄여"]],
  ["translate", ["번역", "영어로", "한국어로", "일본어로"]],
  ["math", ["계산", "확률", "수학", "공식", "퍼센트"]],
  ["data:table", ["표로", "csv", "데이터 정리"]],
  ["plan:multi", ["로드맵", "계획 세워", "순서 정해", "단계별"]],
  ["creative:story", ["이야기", "무협 설정", "소설", "캐릭터 설정"]],
  ["vision:image", ["캡처 봐", "사진 설명", "이미지 봐"]],
  ["qa:quick", ["빨리", "한 줄로", "짧게 답"]],
  ["qa:knowledge", ["뭐야", "왜 그래", "알려줘", "무엇"]],
];
/** 교정 학습 자동 반영 흉내(memory.rs apply_adjustment와 같은 규칙, DU2):
 * 같은 원래 분야에서 3회 이상인 교정 중 횟수가 가장 많은 것 하나만
 * 적용하고(동점이면 최근 갱신 우선), 최대 4단계까지 이어서 뒤집되
 * 이미 방문한 분야로는 되돌아가지 않습니다. */
function mockApplyCorrection(base: string): { code: string; reason: string; original: string } {
  let current = base;
  const visited = [current];
  const reasons: string[] = [];
  const ordered = [...mockMemory.corrections].sort((a, b) =>
    b.count - a.count
    || b.updated_at.localeCompare(a.updated_at) || b.id - a.id);
  for (let step = 0; step < 4; step++) {
    const best = ordered
      .filter((c) => c.from_code === current && c.count >= 3
        && !visited.includes(c.to_code))
      .reduce<MemoryCorrection | null>((acc, c) =>
        acc !== null && acc.count >= c.count ? acc : c, null);
    if (!best) break;
    reasons.push(`수정 학습 ${best.count}회: ${specialtyLabel(current)} → ${specialtyLabel(best.to_code)}`);
    current = best.to_code;
    visited.push(current);
  }
  return { code: current, reason: reasons.join("; "), original: base };
}
/* 분류 표본(RR 결함9): 백엔드 preview_classify_sample과 같은
   앞 3,000자+뒤 1,000자(총 4,000자) 표본만 분류합니다. 전문
   중간에만 있는 단서는 미리보기·전송 모두 판정에 닿지 않습니다. */
function mockClassifySample(prompt: string): string {
  const chars = [...prompt];
  if (chars.length <= 4000) return prompt;
  return `${chars.slice(0, 3000).join("")}\n…\n${chars.slice(-1000).join("")}`;
}
function mockClassify(prompt: string): ClassifyResult {
  const sample = mockClassifySample(prompt.trim());
  const p = sample.toLowerCase();
  // 태그는 분야와 무관하게 같은 규칙으로 뽑습니다(RR 결함9:
  // general 판정에서 long·private·urgent가 사라지지 않음).
  const tags: string[] = [];
  if ([...prompt.trim()].length >= 4000) tags.push("long");
  if (/개인정보|비밀번호|미출시/.test(sample)) tags.push("private");
  if (/급해|빨리/.test(sample)) tags.push("urgent");
  if (/[가-힣]/.test(sample)) tags.push("korean");
  const scored = CLASSIFY_RULES
    .map(([code, words], index) => ({
      code, index, hit: words.filter((w) => p.includes(w)),
    }))
    .filter((x) => x.hit.length)
    .sort((a, b) => b.hit.length - a.hit.length || a.index - b.index);
  const best = scored[0];
  if (best) {
    const margin = best.hit.length - (scored[1]?.hit.length ?? 0);
    // 확신도는 단서 수·차순위와의 격차로 정합니다(고정값 아님).
    const confidence = Math.min(0.95,
      Math.round((0.58 + best.hit.length * 0.09 + margin * 0.04) * 100) / 100);
    const adj = mockApplyCorrection(best.code);
    return { code: adj.code, label: specialtyLabel(adj.code),
      confidence, tags,
      evidence: adj.reason ? [...best.hit, adj.reason] : best.hit,
      learned_flip: adj.code !== adj.original,
      learned_from_code: adj.code !== adj.original ? adj.original : null,
      learned_from_label: adj.code !== adj.original
        ? specialtyLabel(adj.original) : null };
  }
  const adj = mockApplyCorrection("general");
  // 단서 없는 general 확신도도 입력 길이에 따라 달라집니다.
  const wordCount = sample.split(/\s+/).filter(Boolean).length;
  const confidence = Math.round(
    (0.4 + Math.min(10, wordCount) * 0.012
      + Math.min(20, [...sample].length) * 0.002) * 100) / 100;
  return { code: adj.code, label: specialtyLabel(adj.code), confidence,
    tags,
    evidence: adj.reason ? [adj.reason] : [],
    learned_flip: adj.code !== adj.original,
    learned_from_code: adj.code !== adj.original ? adj.original : null,
    learned_from_label: adj.code !== adj.original
      ? specialtyLabel(adj.original) : null };
}
function mockCandidates(specialty: string, tags: string[]): Candidate[] {
  return mockRankProviders(specialty, tags).map(({ provider: p, score }) => {
    const excluded = mockExcluded(p);
    return {
      provider: p.id, name: p.name, model: p.model || "(모델 미입력)",
      score, connected: p.connected,
      excluded_reason: excluded?.reason ?? null,
      excluded_kind: excluded?.kind ?? null,
    };
  });
}
/* 모의 민감정보 검사(EP2 결함3): 백엔드 sensitive.rs와 같은 8종·라벨·
   순서·접두 표로 종류·개수만 돌려주고 원문은 반환하지 않습니다.
   접두 표 동기화는 tools/check_sensitive_sync_ep2.mjs가 기계 대조합니다. */
const MOCK_API_KEY_PREFIXES: Array<[string, number]> = [
  ["sk-ant-", 20], ["sk-proj-", 20], ["sk-", 20], ["gsk_", 20], ["xai-", 20],
  ["nvapi-", 20], ["pplx-", 20], ["csk-", 20], ["hf_", 20], ["r8_", 20],
  ["ghp_", 20], ["gho_", 20], ["ghu_", 20], ["ghs_", 20], ["ghr_", 20],
  ["github_pat_", 20], ["glpat-", 16], ["xoxb-", 16], ["xoxp-", 16],
  ["xoxa-", 16], ["AIza", 30], ["xoxr-", 16], ["xoxs-", 16], ["xoxe-", 16],
  ["sk_live_", 16], ["sk_test_", 16], ["rk_live_", 16], ["rk_test_", 16],
  ["whsec_", 16], ["SG.", 20], ["ya29.", 20], ["dop_v1_", 20], ["npm_", 20],
  ["pypi-", 20], ["shpat_", 16], ["sbp_", 20], ["lin_api_", 20], ["ntn_", 20],
  ["secret_", 20], ["fw_", 20], ["gldt-", 16], ["glsoat-", 16],
  ["sq0atp-", 16], ["sq0csp-", 16],
];
const MOCK_SENSITIVE_KINDS: Array<[string, string]> = [
  ["api_key", "API 키"], ["private_key", "개인키"],
  ["password", "비밀번호로 보이는 내용"], ["jwt", "JWT 토큰"],
  ["resident_registration_number", "주민등록번호 형식"],
  ["phone", "전화번호"], ["card", "카드번호"], ["email", "이메일 주소"],
];
/** 백엔드 normalize_for_detection 미러(EV2 결함1·2·3): 인코딩
 * (퍼센트·%u·엔티티·이스케이프 \u·\U·\x)을 최대 8회 풀고,
 * 결합문자·서식 문자(astral Cf 포함)를 지우며, 전각·수학
 * 영숫자(script·fraktur·double-struck 포함)·괄호/원문자·
 * small-cap·아랍 숫자·동형문자·대시/점/@/등호/콜론 변형을
 * ASCII로 접습니다. 총 작업량은 백엔드와 같은 상한으로 묶습니다. */
const MOCK_HOMOGLYPH: Record<string, string> = {
  "\u0430": "a", "\u03B1": "a", "\u0435": "e", "\u043E": "o", "\u03BF": "o",
  "\u0440": "p", "\u03C1": "p", "\u0441": "c", "\u0445": "x", "\u0443": "y",
  "\u043A": "k", "\u0456": "i", "\u03B9": "i", "\u0458": "j", "\u0455": "s",
  "\u04BB": "h", "\u03BA": "k", "\u03BD": "v", "\u03C4": "t", "\u0410": "A",
  "\u0391": "A", "\u0412": "B", "\u0392": "B", "\u0415": "E", "\u0395": "E",
  "\u041A": "K", "\u039A": "K", "\u041C": "M", "\u039C": "M", "\u041D": "H",
  "\u0397": "H", "\u041E": "O", "\u039F": "O", "\u0420": "P", "\u03A1": "P",
  "\u0421": "C", "\u0422": "T", "\u03A4": "T", "\u0425": "X", "\u03A7": "X",
  "\u0406": "I", "\u0399": "I", "\u0405": "S", "\u0396": "Z", "\u039D": "N",
  "\u212C": "B", "\u2130": "E", "\u2131": "F", "\u210B": "H", "\u2110": "I",
  "\u2112": "L", "\u2133": "M", "\u211B": "R", "\u212F": "e", "\u210A": "g",
  "\u2134": "o", "\u212D": "C", "\u210C": "H", "\u2111": "I", "\u211C": "R",
  "\u2128": "Z", "\u2102": "C", "\u210D": "H", "\u2115": "N", "\u2119": "P",
  "\u211A": "Q", "\u211D": "R", "\u2124": "Z", "\u210E": "h",
  "\u1D00": "a", "\u0299": "b", "\u1D04": "c", "\u1D05": "d", "\u1D07": "e",
  "\uA730": "f", "\u0262": "g", "\u029C": "h", "\u026A": "i", "\u1D0A": "j",
  "\u1D0B": "k", "\u029F": "l", "\u1D0D": "m", "\u0274": "n", "\u1D0F": "o",
  "\u1D18": "p", "\uA7AF": "q", "\u0280": "r", "\uA731": "s", "\u1D1B": "t",
  "\u1D1C": "u", "\u1D20": "v", "\u1D21": "w", "\u028F": "y", "\u1D22": "z",
};
const MOCK_MATH_RANGES: Array<[number, number, string]> = [
  [0x1D400, 0x1D419, "A"], [0x1D41A, 0x1D433, "a"],
  [0x1D434, 0x1D44D, "A"], [0x1D44E, 0x1D467, "a"],
  [0x1D468, 0x1D481, "A"], [0x1D482, 0x1D49B, "a"],
  [0x1D49C, 0x1D4B5, "A"], [0x1D4B6, 0x1D4CF, "a"],
  [0x1D4D0, 0x1D4E9, "A"], [0x1D4EA, 0x1D503, "a"],
  [0x1D504, 0x1D51C, "A"], [0x1D51E, 0x1D537, "a"],
  [0x1D538, 0x1D551, "A"], [0x1D552, 0x1D56B, "a"],
  [0x1D56C, 0x1D585, "A"], [0x1D586, 0x1D59F, "a"],
  [0x1D5A0, 0x1D5B9, "A"], [0x1D5BA, 0x1D5D3, "a"],
  [0x1D5D4, 0x1D5ED, "A"], [0x1D5EE, 0x1D607, "a"],
  [0x1D608, 0x1D621, "A"], [0x1D622, 0x1D63B, "a"],
  [0x1D63C, 0x1D655, "A"], [0x1D656, 0x1D66F, "a"],
  [0x1D670, 0x1D689, "A"], [0x1D68A, 0x1D6A3, "a"],
  [0x24B6, 0x24CF, "A"], [0x24D0, 0x24E9, "a"],
  [0x249C, 0x24B5, "a"],
];
const mockIsCombining = (code: number): boolean =>
  (code >= 0x0300 && code <= 0x036F) || (code >= 0x1AB0 && code <= 0x1AFF)
  || (code >= 0x1DC0 && code <= 0x1DFF) || (code >= 0x20D0 && code <= 0x20FF)
  || (code >= 0xFE00 && code <= 0xFE0F) || (code >= 0xFE20 && code <= 0xFE2F)
  || (code >= 0xE0100 && code <= 0xE01EF);
function mockMapLookalike(ch: string): string {
  const code = ch.codePointAt(0) ?? 0;
  if (mockIsCombining(code) || MOCK_CF_RE.test(ch)) return "";
  if (code >= 0xFF01 && code <= 0xFF5E)
    return String.fromCodePoint(code - 0xFEE0);
  if (ch === "\u00A0" || ch === "\u0085" || ch === "\u1680"
    || (code >= 0x2000 && code <= 0x200A) || ch === "\u2028"
    || ch === "\u2029" || ch === "\u202F" || ch === "\u205F"
    || ch === "\u3000") return " ";
  if ("\u058A\u05BE\u1400\u1806\u2010\u2011\u2012\u2013\u2014\u2015\u2212\u2E17\u2E1A\u2E3A\u2E3B\u2E40\u301C\u3030\u30A0\uFE31\uFE32\uFE58\uFE63".includes(ch))
    return "-";
  if ("\u2018\u2019\u201A\u201B".includes(ch)) return "'";
  if ("\u201C\u201D\u201E\u201F".includes(ch)) return '"';
  if ("\u02D0\u2982\uA789\u2236\uFE13\uFE55\u02F8\u205A\u16EC".includes(ch))
    return ":";
  if ("\u2024\u3002\u00B7\u30FB\u2027\uFE52".includes(ch)) return ".";
  if ("\u2044\u2215".includes(ch)) return "/";
  if ("\uA78A\uFE66".includes(ch)) return "=";
  if (ch === "\uFE6B") return "@";
  if (ch === "\u2017") return "_";
  const range = MOCK_MATH_RANGES.find(([lo, hi]) => code >= lo && code <= hi);
  if (range)
    return String.fromCharCode(range[2].charCodeAt(0) + code - range[0]);
  if (code >= 0x1D7CE && code <= 0x1D7FF) return String((code - 0x1D7CE) % 10);
  if (code >= 0x2460 && code <= 0x2468)
    return String.fromCharCode(49 + code - 0x2460);
  if (code >= 0x2474 && code <= 0x247C)
    return String.fromCharCode(49 + code - 0x2474);
  if (code >= 0x2488 && code <= 0x2490)
    return String.fromCharCode(49 + code - 0x2488);
  if (code === 0x24EA || code === 0x24FF) return "0";
  if (code >= 0x0660 && code <= 0x0669) return String(code - 0x0660);
  if (code >= 0x06F0 && code <= 0x06F9) return String(code - 0x06F0);
  return MOCK_HOMOGLYPH[ch] ?? ch;
}
const mockIsHex = (ch: string): boolean => /^[0-9A-Fa-f]$/.test(ch);
const mockIsControl = (code: number): boolean =>
  code < 0x20 || (code >= 0x7F && code <= 0x9F);
function mockDecodePercentRun(
  chars: string[], at: number,
): [string, number] | null {
  const bytes: number[] = [];
  let consumed = 0;
  while (at + consumed + 2 < chars.length
    && chars[at + consumed] === "%"
    && mockIsHex(chars[at + consumed + 1] ?? "")
    && mockIsHex(chars[at + consumed + 2] ?? "")) {
    bytes.push(parseInt(
      `${chars[at + consumed + 1]}${chars[at + consumed + 2]}`, 16));
    consumed += 3;
  }
  if (!bytes.length) return null;
  try {
    const text = new TextDecoder("utf-8", { fatal: true })
      .decode(Uint8Array.from(bytes));
    if ([...text].every((c) => !mockIsControl(c.codePointAt(0) ?? 0)
      || c === "\t" || c === "\n" || c === "\r"))
      return [text, consumed];
    return null;
  } catch {
    let out = "";
    let used = 0;
    for (const [idx, byte] of bytes.entries()) {
      if ((byte >= 0x20 && byte <= 0x7E)
        || byte === 0x09 || byte === 0x0A || byte === 0x0D) {
        out += String.fromCharCode(byte);
        used = (idx + 1) * 3;
      } else break;
    }
    return used > 0 ? [out, used] : null;
  }
}
function mockDecodeEntity(
  chars: string[], at: number,
): [string, number] | null {
  if (chars.length > at + 2 && chars[at + 1] === "#") {
    const isHex = chars[at + 2] === "x" || chars[at + 2] === "X";
    const start = at + (isHex ? 3 : 2);
    let end = start;
    while (end < chars.length && end - start < 8
      && (isHex ? mockIsHex(chars[end] ?? "")
        : /^[0-9]$/.test(chars[end] ?? ""))) end++;
    if (end <= start) return null;
    const code = parseInt(chars.slice(start, end).join(""), isHex ? 16 : 10);
    if (code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF)) return null;
    if (mockIsControl(code) && code !== 0x09 && code !== 0x0A && code !== 0x0D)
      return null;
    return [String.fromCodePoint(code),
      end - at + (chars[end] === ";" ? 1 : 0)];
  }
  const named: Record<string, string> = {
    amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", Tab: "\t",
    NewLine: "\n", colon: ":", equals: "=", sol: "/", bsol: "\\",
    hyphen: "-", dash: "-", lowbar: "_", period: ".", semi: ";",
    commat: "@", dollar: "$", percnt: "%", plus: "+", ast: "*",
    excl: "!", quest: "?", num: "#", lpar: "(", rpar: ")",
    lsqb: "[", rsqb: "]", lcub: "{", rcub: "}", verbar: "|",
    grave: "`", Hat: "^", tilde: "~", nbsp: " ", ensp: " ",
    emsp: " ", thinsp: " ",
  };
  for (const [name, ch] of Object.entries(named)) {
    if (chars.slice(at + 1, at + 1 + name.length).join("") === name
      && chars[at + 1 + name.length] === ";")
      return [ch, name.length + 2];
  }
  return null;
}
function mockDecodeEscape(
  chars: string[], at: number,
): [string, number] | null {
  const kind = chars[at + 1];
  let digits = "";
  let consumed = 0;
  if (kind === "u" && chars[at + 2] === "{") {
    let end = at + 3;
    while (end < chars.length && end - (at + 3) < 6
      && mockIsHex(chars[end] ?? "")) end++;
    if (end === at + 3 || chars[end] !== "}") return null;
    digits = chars.slice(at + 3, end).join("");
    consumed = end - at + 1;
  } else if (kind === "u" || kind === "U" || kind === "x") {
    const len = kind === "u" ? 4 : kind === "U" ? 8 : 2;
    const part = chars.slice(at + 2, at + 2 + len);
    if (part.length < len || !part.every(mockIsHex)) return null;
    digits = part.join("");
    consumed = len + 2;
  } else return null;
  const code = parseInt(digits, 16);
  if (code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF)) return null;
  if (mockIsControl(code) && code !== 0x09 && code !== 0x0A && code !== 0x0D)
    return null;
  return [String.fromCodePoint(code), consumed];
}
function mockNormalizeOnce(text: string): string {
  const chars = [...text];
  let out = "";
  let i = 0;
  while (i < chars.length) {
    const ch = chars[i] ?? "";
    if (ch === "%") {
      const decoded = mockDecodePercentRun(chars, i);
      if (decoded) {
        out += [...decoded[0]].map(mockMapLookalike).join("");
        i += decoded[1];
        continue;
      }
      if (chars[i + 1] === "u"
        && chars.slice(i + 2, i + 6).length === 4
        && chars.slice(i + 2, i + 6).every(mockIsHex)) {
        const code = parseInt(chars.slice(i + 2, i + 6).join(""), 16);
        if (!(code >= 0xD800 && code <= 0xDFFF)) {
          out += mockMapLookalike(String.fromCodePoint(code));
          i += 6;
          continue;
        }
      }
    }
    if (ch === "&") {
      const decoded = mockDecodeEntity(chars, i);
      if (decoded) {
        out += mockMapLookalike(decoded[0]);
        i += decoded[1];
        continue;
      }
    }
    if (ch === "\\") {
      const decoded = mockDecodeEscape(chars, i);
      if (decoded) {
        out += mockMapLookalike(decoded[0]);
        i += decoded[1];
        continue;
      }
    }
    out += mockMapLookalike(ch);
    i++;
  }
  return out;
}
function mockNormalizeSensitive(input: string): string {
  let text = input;
  let budget = Math.min(text.length * 8, 4_194_304);
  for (let round = 0; round < 8; round++) {
    if (round > 0 && !/[%&\\]/.test(text)) break;
    if (text.length > budget) break;
    budget -= text.length;
    const next = mockNormalizeOnce(text);
    if (next === text) break;
    text = next;
  }
  return text;
}
const mockIsPlaceholderSuffix = (suffix: string): boolean => {
  const lower = suffix.toLowerCase();
  // EV2 결함6: 표식으로 시작할 때만 자리표시자(중간 표식 실키 유지).
  if (["example", "placeholder", "your-", "your_", "yourkey", "insert-",
    "insert_", "replace-", "replace_", "changeme", "dummy", "xxxx",
    "000000", "111111"].some((m) => lower.startsWith(m))) return true;
  return new Set(suffix).size <= 3;
};
const mockIsPlaceholderValue = (value: string): boolean => {
  if (/^[<{$%]/.test(value)) return true;
  if (["null", "none", "undefined", "true", "false", "required", "optional"]
    .includes(value)) return true;
  if (value && [...value].every((c) => c === value[0])) return true;
  return ["example", "placeholder", "changeme", "change-me", "change_me",
    "your-", "your_", "your ", "insert-", "insert_", "replace-", "replace_",
    "dummy", "xxxx"].some((m) => value.startsWith(m))
    || ["****", "여기에", "입력하", "입력해", "발급받"]
      .some((m) => value.includes(m));
};
function mockDecodeBase64(core: string): string | null {
  try {
    const padded = core.replace(/-/g, "+").replace(/_/g, "/")
      + "=".repeat((4 - (core.length % 4)) % 4);
    const bin = atob(padded);
    const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch { return null; }
}
const mockLuhnOk = (digits: string): boolean => {
  let sum = 0;
  [...digits].reverse().forEach((ch, i) => {
    let v = ch.charCodeAt(0) - 48;
    if (i % 2 === 1) { v *= 2; if (v > 9) v -= 9; }
    sum += v;
  });
  return sum % 10 === 0;
};
function mockCardBrandOk(digits: string): boolean {
  const num = (n: number): number => parseInt(digits.slice(0, n), 10);
  const len = digits.length;
  switch (digits[0]) {
    case "4": return [13, 16, 19].includes(len);
    case "5": return ((num(2) >= 51 && num(2) <= 55) && len === 16)
      || ([5018, 5020, 5038, 5893].includes(num(4)) && len >= 13 && len <= 19);
    case "2": return ((num(4) >= 2221 && num(4) <= 2720) && len === 16)
      || ((num(4) >= 2200 && num(4) <= 2204) && len >= 16 && len <= 19);
    case "3": return ([34, 37].includes(num(2)) && len === 15)
      || (((num(3) >= 300 && num(3) <= 305) || [36, 38, 39].includes(num(2)))
        && [14, 16].includes(len))
      || ((num(4) >= 3528 && num(4) <= 3589) && len >= 16 && len <= 19);
    case "6": return ((num(4) === 6011 || num(2) === 65
        || (num(3) >= 644 && num(3) <= 649)
        || (num(6) >= 622126 && num(6) <= 622925)) && [16, 19].includes(len))
      || (num(2) === 62 && len >= 16 && len <= 19)
      || (([6304, 6759].includes(num(4)) || (num(4) >= 6761 && num(4) <= 6763))
        && len >= 13 && len <= 19);
    case "9": return num(4) === 9792 && len === 16;
    default: return false;
  }
}
const mockValidCard = (digits: string): boolean =>
  digits.length >= 13 && digits.length <= 19 && mockCardBrandOk(digits)
  && ![...digits].every((d) => d === digits[0]) && mockLuhnOk(digits);
function mockValidRrn(digits: string, requireChecksum: boolean): boolean {
  const n = (i: number): number => digits.charCodeAt(i) - 48;
  const yy = n(0) * 10 + n(1);
  const month = n(2) * 10 + n(3);
  const day = n(4) * 10 + n(5);
  const gender = n(6);
  const century = [1, 2, 5, 6].includes(gender) ? 1900
    : [3, 4, 7, 8].includes(gender) ? 2000 : 0;
  if (!century || month < 1 || month > 12 || day === 0) return false;
  const year = century + yy;
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const dim = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1] ?? 0;
  if (day > dim) return false;
  if (requireChecksum) {
    const weights = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
    const sum = weights.reduce((acc, w, i) => acc + n(i) * w, 0);
    if ((11 - (sum % 11)) % 10 !== n(12)) return false;
  }
  return true;
}
/** 숫자 그룹 파싱(백엔드 parse_digit_groups 미러, EV2 결함3). */
function mockDigitGroups(
  text: string, start: number, maxGroups: number, firstRun?: number,
): { groups: Array<[number, number]>; end: number } | null {
  if (start >= text.length || !/\d/.test(text[start] ?? "")) return null;
  const groups: Array<[number, number]> = [];
  let pos = start;
  let separator: string | null = null;
  for (;;) {
    let len = 0;
    if (firstRun !== undefined && groups.length === 0) len = firstRun;
    else while (pos + len < text.length && /\d/.test(text[pos + len] ?? "")) len++;
    if (len === 0) return null;
    groups.push([pos, pos + len]);
    pos += len;
    if (groups.length >= maxGroups) break;
    const sep = text[pos] ?? "";
    if (pos + 1 < text.length && (sep === "-" || sep === " " || sep === ".")
      && /\d/.test(text[pos + 1] ?? "")) {
      if (separator === null) separator = sep;
      else if (separator !== sep) break;
      pos += 1;
    } else break;
  }
  return { groups, end: pos };
}
const mockHyphenDigitAfter = (text: string, end: number): boolean =>
  end + 1 < text.length
  && (text[end] === "-" || text[end] === ".")
  && /\d/.test(text[end + 1] ?? "");
const mockBoundaryBefore = (text: string, start: number): boolean =>
  start === 0 || !/[A-Za-z0-9]/.test(text[start - 1] ?? "");
/** 종류별 개수(8종 순서). base64 안쪽은 mockSensitiveScan이 더합니다.
 * 각 검사는 백엔드 sensitive.rs와 같은 스캔 규칙을 따릅니다(EV2 결함3). */
function mockSensitiveCounts(text: string): number[] {
  const counts = [0, 0, 0, 0, 0, 0, 0, 0];
  const lower = text.toLowerCase();
  // API 키: 접두 표(대소문자 무시)+자리표시자 가드, AKIA/ASIA, Twilio SK,
  // 텔레그램, Bearer/Basic. 겹치는 구간은 한 건으로 합칩니다.
  const spans: Array<[number, number]> = [];
  for (const [prefix, minSuffix] of MOCK_API_KEY_PREFIXES) {
    let from = 0;
    for (;;) {
      const start = lower.indexOf(prefix.toLowerCase(), from);
      if (start < 0) break;
      from = start + 1;
      const prev = text[start - 1] ?? "";
      if (/[A-Za-z0-9_-]/.test(prev)) continue;
      const rest = text.slice(start + prefix.length);
      const suffix = /^[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*/.exec(rest)?.[0] ?? "";
      const mixedCase = /[A-Z]/.test(suffix) && /[a-z]/.test(suffix);
      if (suffix.length >= minSuffix && (/\d/.test(suffix) || mixedCase)
        && /[A-Za-z]/.test(suffix) && !mockIsPlaceholderSuffix(suffix))
        spans.push([start, start + prefix.length + suffix.length]);
    }
  }
  for (const m of text.matchAll(/(?<![A-Za-z0-9_-])(?:AKIA|ASIA)[A-Za-z0-9]{16}(?![A-Za-z0-9])/gi))
    if (/\d/.test(m[0].slice(4))) spans.push([m.index, m.index + m[0].length]);
  for (const m of text.matchAll(/(?<![A-Za-z0-9_-])SK[0-9A-Fa-f]{32}(?![A-Za-z0-9])/gi))
    if (/\d/.test(m[0].slice(2))) spans.push([m.index, m.index + m[0].length]);
  for (const m of text.matchAll(/(?<![A-Za-z0-9])\d{8,10}:[A-Za-z0-9_-]{35,40}(?![A-Za-z0-9_-])/g)) {
    const token = m[0].split(":")[1] ?? "";
    if (/\d/.test(token) && /[A-Za-z]/.test(token))
      spans.push([m.index, m.index + m[0].length]);
  }
  for (const m of text.matchAll(/(?<![A-Za-z0-9_-])(bearer|basic)(?:[ \t]+|[ \t]*[:=][ \t]*)([A-Za-z0-9_~+/.=-]+)/gi)) {
    const token = m[2] ?? "";
    const min = (m[1] ?? "").toLowerCase() === "bearer" ? 20 : 16;
    const upperCount = [...token].filter((c) => /[A-Z]/.test(c)).length;
    const mixed = upperCount >= 2 && /[a-z]/.test(token);
    if (token.length >= min && /[A-Za-z]/.test(token) && (/\d/.test(token) || mixed)) {
      const start = m.index + m[0].length - token.length;
      spans.push([start, start + token.length]);
    }
  }
  const mergeSpans = (list: Array<[number, number]>): number => {
    list.sort((a, b) => a[0] - b[0]);
    let count = 0;
    let mergedEnd = -1;
    for (const [start, end] of list) {
      if (start >= mergedEnd) { count++; mergedEnd = end; }
      else if (end > mergedEnd) mergedEnd = end;
    }
    return count;
  };
  counts[0] = mergeSpans(spans);
  // 개인키: PEM 쌍·PuTTY·AGE·WireGuard 라벨형(백엔드와 같은 순서).
  const upper = text.toUpperCase();
  {
    let count = 0;
    let from = 0;
    for (;;) {
      const begin = upper.indexOf("-----BEGIN", from);
      if (begin < 0) break;
      const keyAt = upper.indexOf("PRIVATE KEY", begin);
      if (keyAt < 0) break;
      const after = keyAt + "PRIVATE KEY".length;
      const rest = upper.slice(after).replace(/^ BLOCK/, "");
      if (rest.startsWith("-----")) {
        count++;
        from = after;
      } else from = begin + "-----BEGIN".length;
    }
    if (count === 0 && upper.includes("-----BEGIN")
      && upper.includes("PRIVATE KEY")) count = 1;
    count += upper.split("PUTTY-USER-KEY-FILE-").length - 1;
    count += upper.match(/AGE-SECRET-KEY-1[QPZRY9X8GF2TVDW0S3JN54KHCE6MUA7L]{58}(?![A-Z0-9])/g)?.length ?? 0;
    count += upper.match(/(?:PRIVATEKEY|PRESHAREDKEY)\s*=\s*[A-Za-z0-9+/]{43}=(?![A-Za-z0-9+/=])/g)?.length ?? 0;
    counts[1] = count;
  }
  // 비밀번호 대입(YAML 개행값 포함) + 서술형.
  const pwSpans: Array<[number, number]> = [];
  const secretSuffixes = ["hash", "hashed", "value", "values", "text", "field",
    "key", "secret", "token", "code"];
  const keys: Array<[string, number]> = [
    ["password", 4], ["pass word", 4], ["비밀 번호", 4], ["passwd", 4],
    ["비밀번호", 4], ["암호", 4], ["api_key", 8], ["api-key", 8], ["api key", 8],
    ["apikey", 8], ["client_secret", 8], ["client-secret", 8],
    ["client secret", 8], ["access_token", 8], ["access-token", 8],
    ["access token", 8], ["refresh_token", 8], ["auth_token", 8],
    ["bearer_token", 8], ["session_token", 8], ["secret_key", 8],
    ["secret-key", 8], ["secret key", 8], ["private_key", 8],
    ["private-key", 8], ["secret", 8], ["token", 12], ["pwd", 8],
  ];
  for (const [key, minLen] of keys) {
    let from = 0;
    for (;;) {
      const start = lower.indexOf(key, from);
      if (start < 0) break;
      from = start + key.length;
      const prev = lower[start - 1] ?? "";
      if (/[a-z0-9]/.test(prev)) {
        const camel = /[A-Z]/.test(text[start] ?? "") && /[a-z0-9]/.test(prev);
        if (!camel) continue;
      }
      let pos = start + key.length;
      let suffixOk = true;
      for (;;) {
        const rest = lower.slice(pos);
        const seg = /^[_-]([a-z0-9]+)/.exec(rest);
        if (seg) {
          if (secretSuffixes.includes(seg[1] ?? "")
            || (/^\d$/.test(seg[1] ?? ""))) { pos += seg[0].length; continue; }
          suffixOk = false; break;
        }
        // camelCase 접미사(passwordHash·passwordHASH, EV2 결함3).
        if (/[A-Z]/.test(text[pos] ?? "")) {
          const camelSeg = /^[a-z0-9]+/.exec(rest)?.[0] ?? "";
          if (secretSuffixes.includes(camelSeg)) {
            pos += camelSeg.length;
            continue;
          }
          suffixOk = false;
        }
        break;
      }
      if (!suffixOk) continue;
      const tail = lower.slice(pos);
      const assign = /^[ \t]*["']?[ \t]*(?:=>|=|:)(?:[ \t"'`]*|\r?\n[ \t]+(?:-[ \t]+)?["'`]*)([^\s"'`;,}\])]+)/.exec(tail);
      if (!assign) continue;
      const value = assign[1] ?? "";
      if ([...value].length >= minLen
        && !(key === "pwd" && /^[/.~]/.test(value))
        && !mockIsPlaceholderValue(value))
        pwSpans.push([start, pos + assign[0].length]);
    }
  }
  for (const marker of ["비밀번호는", "비밀번호가", "비밀번호은", "암호는", "암호가",
    "password is", "password was", "passwd is", "passwd was"]) {
    let from = 0;
    for (;;) {
      const start = lower.indexOf(marker, from);
      if (start < 0) break;
      from = start + marker.length;
      const rest = lower.slice(start + marker.length)
        .replace(/^[ \t"'`:=]+/, "");
      const rawValue = /^[^\s"'`,;\])]+/.exec(rest)?.[0] ?? "";
      let value = rawValue.replace(/[.!?]+$/, "");
      for (;;) {
        const trimmed = value.replace(/(입니다|이에요|예요|이다|이야|합니다|해요|하다|임)$/, "");
        if (trimmed === value) break;
        value = trimmed;
      }
      const lengthDesc = /^\d+(자|개)/.test(value) || value.startsWith("자리");
      const pureEnglish = [...value].length >= 8
        && /^[A-Za-z_-]+$/.test(value);
      const core = value.replace(/[0-9!@#$%^&*_-]+$/, "");
      const descriptor = ["important", "necessary", "required", "essential",
        "confidential", "unknown", "forgotten", "changed", "expired",
        "incorrect", "invalid", "correct", "accepted", "rejected",
        "protected", "encrypted", "hashed", "stored", "managed", "updated",
        "created", "personal", "private", "strong", "weak", "secure",
        "hidden", "중요", "필요", "비밀", "안전", "강력", "약함", "길게",
        "짧게"].includes(core);
      if ([...value].length >= 4 && !lengthDesc && !descriptor
        && (/\d/.test(value) || /[!@#$%^&*\-_]/.test(value) || pureEnglish)
        && !mockIsPlaceholderValue(value))
        pwSpans.push([start, start + marker.length + value.length]);
    }
  }
  counts[2] = mergeSpans(pwSpans);
  // JWT: 최대 구간 안 연속 3조각 창(EV2 결함4, 백엔드와 동일).
  {
    let count = 0;
    for (const m of text.matchAll(/[A-Za-z0-9_-][A-Za-z0-9_=.-]*/g)) {
      let run = m[0];
      const lastNonDot = run.replace(/\.+$/, "");
      if (run.length - lastNonDot.length > 2) run = lastNonDot;
      const segments = run.split(".");
      let i = 0;
      while (i + 2 < segments.length) {
        const [header, payload, signature] = segments.slice(i, i + 3)
          .map((x) => x.replace(/=+$/, ""));
        const headerJson = mockDecodeBase64(header ?? "")?.trim() ?? "";
        const payloadJson = mockDecodeBase64(payload ?? "")?.trim() ?? "";
        const valid = (header?.length ?? 0) >= 8
          && (payload?.length ?? 0) >= 4
          && ((signature?.length ?? 0) >= 4 || signature === "")
          && headerJson.startsWith("{") && headerJson.endsWith("}")
          && headerJson.includes('"alg"')
          && payloadJson.startsWith("{") && payloadJson.endsWith("}");
        if (valid) { count++; i += 3; } else i++;
      }
    }
    counts[3] = count;
  }
  // 주민등록번호: 구분자형 날짜 검증, 연속형 체크섬까지.
  // 뒤 공백+숫자는 제외 사유가 아닙니다(백엔드와 동일, EV2 결함3).
  {
    let count = 0;
    let start = 0;
    while (start < text.length) {
      if (!/\d/.test(text[start] ?? "")) { start++; continue; }
      let run = 0;
      while (start + run < text.length && /\d/.test(text[start + run] ?? "")) run++;
      if (mockBoundaryBefore(text, start)) {
        if (start + 14 <= text.length && run === 6
          && ["-", " ", "."].includes(text[start + 6] ?? "")
          && /^\d{7}$/.test(text.slice(start + 7, start + 14))
          && !/^\d/.test(text[start + 14] ?? "")
          && !mockHyphenDigitAfter(text, start + 14)) {
          const digits = text.slice(start, start + 6)
            + text.slice(start + 7, start + 14);
          if (mockValidRrn(digits, false)) {
            count++;
            start += 14;
            continue;
          }
        }
        if (run === 13 && mockValidRrn(text.slice(start, start + 13), true))
          count++;
      }
      start += run;
    }
    counts[4] = count;
  }
  // 전화번호: 백엔드 count_phone 스캔 미러(국제·괄호·연속·대표).
  {
    const mobile = ["010", "011", "016", "017", "018", "019"];
    const area = ["031", "032", "033", "041", "042", "043", "044", "051",
      "052", "053", "054", "055", "061", "062", "063", "064", "070"];
    const special = ["080", "060"];
    const domestic = (first: string): boolean => mobile.includes(first)
      || first === "02" || area.includes(first) || special.includes(first)
      || (first.length === 4 && first.startsWith("050"));
    const intl = (first: string): boolean => ["10", "11", "16", "17", "18",
      "19", "2", "31", "32", "33", "41", "42", "43", "44", "51", "52", "53",
      "54", "55", "61", "62", "63", "64", "70", "80", "60"].includes(first)
      || (first.length === 3 && first.startsWith("50"));
    const groupText = (g: [number, number]): string => text.slice(g[0], g[1]);
    let count = 0;
    let start = 0;
    while (start < text.length) {
      if (text.startsWith("+82", start)) {
        let pos = start + 3;
        if (text[pos] === "-" || text[pos] === " ") pos++;
        const parsed = mockDigitGroups(text, pos, 3);
        if (parsed) {
          const { groups, end } = parsed;
          if (groups.length === 3
            && (intl(groupText(groups[0] as [number, number]))
              || domestic(groupText(groups[0] as [number, number])))
            && [3, 4].includes((groups[1] as [number, number])[1]
              - (groups[1] as [number, number])[0])
            && (groups[2] as [number, number])[1]
              - (groups[2] as [number, number])[0] === 4
            && !mockHyphenDigitAfter(text, end)) {
            count++;
            start = end;
            continue;
          }
          if (groups.length === 1) {
            const digits = groupText(groups[0] as [number, number]);
            const intlLen = [2, 3, 4].some((plen) =>
              digits.length > plen
              && (intl(digits.slice(0, plen))
                || domestic(digits.slice(0, plen)))
              && [7, 8].includes(digits.length - plen));
            if (intlLen && !mockHyphenDigitAfter(text, end)) {
              count++;
              start = end;
              continue;
            }
          }
        }
        start++;
        continue;
      }
      if (text[start] === "(") {
        const parsed = mockDigitGroups(text, start + 1, 1);
        if (parsed) {
          const first = groupText(parsed.groups[0] as [number, number]);
          if (domestic(first) && text[parsed.end] === ")") {
            let pos = parsed.end + 1;
            if (text[pos] === " " || text[pos] === "-") pos++;
            const tail = mockDigitGroups(text, pos, 2);
            if (tail && tail.groups.length === 2
              && [3, 4].includes((tail.groups[0] as [number, number])[1]
                - (tail.groups[0] as [number, number])[0])
              && (tail.groups[1] as [number, number])[1]
                - (tail.groups[1] as [number, number])[0] === 4
              && !mockHyphenDigitAfter(text, tail.end)) {
              count++;
              start = tail.end;
              continue;
            }
          }
        }
        start++;
        continue;
      }
      if (!/\d/.test(text[start] ?? "")) { start++; continue; }
      let run = 0;
      while (start + run < text.length && /\d/.test(text[start + run] ?? "")) run++;
      if (mockBoundaryBefore(text, start)) {
        if (run === 2 && text.slice(start, start + 2) === "82") {
          const parsed = mockDigitGroups(text, start, 4, run);
          if (parsed && parsed.groups.length === 4
            && (intl(groupText(parsed.groups[1] as [number, number]))
              || domestic(groupText(parsed.groups[1] as [number, number])))
            && [3, 4].includes((parsed.groups[2] as [number, number])[1]
              - (parsed.groups[2] as [number, number])[0])
            && (parsed.groups[3] as [number, number])[1]
              - (parsed.groups[3] as [number, number])[0] === 4
            && !mockHyphenDigitAfter(text, parsed.end)) {
            count++;
            start = parsed.end;
            continue;
          }
        }
        const d = text.slice(start, start + run);
        const continuous = (run === 11 && mobile.includes(d.slice(0, 3)))
          || ([9, 10].includes(run) && d.startsWith("02"))
          || ([10, 11].includes(run)
            && (area.includes(d.slice(0, 3)) || special.includes(d.slice(0, 3))))
          || ([11, 12].includes(run) && d.startsWith("050"));
        if (continuous) {
          count++;
          start += run;
          continue;
        }
        const parsed = mockDigitGroups(text, start, 3, run);
        if (parsed && !mockHyphenDigitAfter(text, parsed.end)) {
          const first = groupText(parsed.groups[0] as [number, number]);
          if (parsed.groups.length === 2 && first.length === 4
            && (parsed.groups[1] as [number, number])[1]
              - (parsed.groups[1] as [number, number])[0] === 4
            && ["15", "16", "18"].includes(first.slice(0, 2))) {
            count++;
            start = parsed.end;
            continue;
          }
          if (parsed.groups.length === 3 && domestic(first)
            && [3, 4].includes((parsed.groups[1] as [number, number])[1]
              - (parsed.groups[1] as [number, number])[0])
            && (parsed.groups[2] as [number, number])[1]
              - (parsed.groups[2] as [number, number])[0] === 4) {
            count++;
            start = parsed.end;
            continue;
          }
        }
      }
      start += run;
    }
    counts[5] = count;
  }
  // 카드번호: 백엔드 count_card 스캔 미러(Amex 4-6-5·Diners 4-6-4 포함).
  {
    let count = 0;
    let start = 0;
    while (start < text.length) {
      if (!/\d/.test(text[start] ?? "")) { start++; continue; }
      let run = 0;
      while (start + run < text.length && /\d/.test(text[start + run] ?? "")) run++;
      if (!mockBoundaryBefore(text, start)) { start += run; continue; }
      if (run >= 13 && run <= 19
        && mockValidCard(text.slice(start, start + run))) {
        count++;
        start += run;
        continue;
      }
      let matchedEnd: number | null = null;
      const parsed = mockDigitGroups(text, start, 5, run);
      if (parsed && parsed.groups.length >= 3) {
        for (let take = parsed.groups.length; take >= 3; take--) {
          const candidate = parsed.groups.slice(0, take);
          const end = (candidate[take - 1] as [number, number])[1];
          if (mockHyphenDigitAfter(text, end)) continue;
          const lens = candidate.map(([a, b]) => b - a);
          const shapeOk = lens[0] === 4
            && lens.slice(1, take - 1).every((l) => l === 4 || l === 6)
            && (lens[take - 1] ?? 0) >= 1 && (lens[take - 1] ?? 0) <= 5;
          if (!shapeOk) continue;
          const digits = candidate
            .map(([a, b]) => text.slice(a, b)).join("");
          if (mockValidCard(digits)) {
            count++;
            matchedEnd = end;
            break;
          }
        }
      }
      start = matchedEnd ?? start + run;
    }
    counts[6] = count;
  }
  // 이메일: 백엔드 count_email 스캔 미러(@ 기준 로컬·도메인 검증).
  {
    let count = 0;
    let at = 0;
    while (at < text.length) {
      if (text[at] !== "@") { at++; continue; }
      let localStart = at;
      while (localStart > 0
        && /[A-Za-z0-9._%+-]/.test(text[localStart - 1] ?? "")) localStart--;
      const local = text.slice(localStart, at);
      if (!local || local.length > 64 || local.startsWith(".")
        || local.endsWith(".") || local.includes("..")) {
        at++;
        continue;
      }
      let domainEnd = at + 1;
      while (domainEnd < text.length
        && /[A-Za-z0-9.-]/.test(text[domainEnd] ?? "")) domainEnd++;
      const domain = text.slice(at + 1, domainEnd).replace(/\.+$/, "");
      if (!domain || !domain.includes(".")) { at++; continue; }
      const labels = domain.split(".");
      const labelsOk = labels.every((l) => l && !l.startsWith("-")
        && !l.endsWith("-") && /^[A-Za-z0-9-]+$/.test(l));
      const tld = labels[labels.length - 1] ?? "";
      if (labelsOk && tld.length >= 2 && /^[A-Za-z]+$/.test(tld)) {
        count++;
        at = domainEnd;
        continue;
      }
      at++;
    }
    counts[7] = count;
  }
  return counts;
}
function mockSensitiveScan(prompt: string): SensitiveFound[] {
  const normalized = mockNormalizeSensitive(prompt);
  const counts = mockSensitiveCounts(normalized);
  // base64로 감싼 비밀(백엔드와 같은 토큰 구간·가드, EV2 결함3).
  for (const m of normalized.matchAll(/[A-Za-z0-9+/=_-]+/g)) {
    const token = m[0];
    if (token.length < 24 || token.length > 8192) continue;
    const padding = token.length - token.replace(/=+$/, "").length;
    if (padding > 2) continue;
    const core = token.slice(0, token.length - padding);
    if (core.length % 4 === 1 || core.includes("=")) continue;
    const mixed = /[A-Z]/.test(core) && /[a-z]/.test(core) && /\d/.test(core);
    if (!mixed && padding === 0 && !/[+/]/.test(core)) continue;
    const decoded = mockDecodeBase64(core);
    if (!decoded
      || [...decoded].some((c) => mockIsControl(c.codePointAt(0) ?? 0)
        && c !== "\t" && c !== "\n" && c !== "\r")) continue;
    const inner = mockSensitiveCounts(mockNormalizeSensitive(decoded));
    if (inner.some((c) => c > 0))
      inner.forEach((c, i) => { counts[i] = (counts[i] ?? 0) + c; });
  }
  return MOCK_SENSITIVE_KINDS.flatMap(([kind, label], i) =>
    (counts[i] ?? 0) > 0 ? [{ kind, label, count: counts[i] }] : []);
}
/* 목록 단계 민감 경고(EP2 결함10): 고정값이 아니라 백엔드처럼
   제목+설명 검사 결과로 채워 목록 경고를 재현할 수 있게 합니다. */
for (const skill of mockSkills)
  skill.sensitive_found = mockSensitiveScan(`${skill.title}\n${skill.description}`);
/** 백엔드 enforce_sensitive와 같은 차단·문구: 범위(현재문/이전 대화)별로
 * 따로 확인받고, 오류에는 출처 범위·종류·개수만 넣습니다(CK2 결함1·2). */
function mockEnforceSensitive(text: string, confirmed: unknown, context: boolean): void {
  if (confirmed === true) return;
  const found = mockSensitiveScan(text);
  if (!found.length) return;
  const kinds = found.map((f) => `${f.label} ${f.count ?? 1}건`).join(", ");
  // 범위는 백엔드와 같은 구조화 표식으로 전달합니다(CY2 결함3).
  const marker = context
    ? SENSITIVE_SCOPE_CONTEXT_MARKER : SENSITIVE_SCOPE_CURRENT_MARKER;
  const scope = context ? "이전 대화" : "현재 질문·첨부·스킬";
  throw new Error(
    `SENSITIVE_CONFIRM_REQUIRED:${marker}민감한 정보가 ${scope}에서 감지됐습니다: ${kinds}. 보내기 전에 확인이 필요합니다.`);
}
/** 모의 첨부 검증(EP2 결함12): 백엔드 validate_attachments와 같은
 * 규칙(개수·크기·빈 본문·확장자·인코딩·이름 정제·선두 BOM)을
 * attach.ts 순수 로직으로 적용합니다. 통과한 첨부만 돌려줍니다. */
/* 상한까지만 세는 문자 수(EQ2 결함3): 거대 입력을 전량
   펼치지 않고 상한+1에서 멈춥니다. */
function mockCharsExceed(text: string, cap: number): boolean {
  if (text.length <= cap) return false;
  let n = 0;
  for (const _ch of text) { if (++n > cap) return true; }
  return false;
}
function mockCharsCapped(text: string, cap: number): number {
  let n = 0;
  for (const _ch of text) { if (++n > cap) return n; }
  return n;
}
/* 비활성 사유 구조화(EQ2 결함9): 백엔드 DisabledReason과 같은
   매핑. 저장 문자열 "코드:문구"에서 등록 코드를 분리하고,
   코드가 없으면 KEY_INVALID로 봅니다. */
const MOCK_DISABLED_CODES = new Set(["PAYMENT_REQUIRED", "KEY_INVALID"]);
function mockDisabledReason(stored: string): { code: string; message: string } {
  const prefix = stored.split(":")[0] ?? "";
  if (MOCK_DISABLED_CODES.has(prefix))
    return { code: prefix, message: stored.slice(prefix.length).replace(/^:/, "").trim() };
  return { code: "KEY_INVALID", message: stored };
}
function mockValidateAttachments(raw: unknown): Attachment[] {
  const attachments = Array.isArray(raw) ? (raw as Attachment[]) : [];
  if (attachments.length > 3)
    throw new Error(`INVALID_INPUT:첨부 파일은 최대 3개까지 붙일 수 있습니다. (지금 ${attachments.length}개)`);
  return attachments.map((a) => {
    // 이름 상한·본문 바이트 선검사(EQ2 결함3): 거대 이름을
    // 정제하거나 거대 본문을 인코딩 복제하기 전에 막습니다.
    const rawName = String(a?.name ?? "");
    if (mockCharsExceed(rawName, 1024))
      throw new Error("INVALID_INPUT:첨부 파일 이름이 너무 깁니다. 1024자 이하로 줄여 주세요.");
    const text = stripLeadingBom(String(a?.text ?? ""));
    // UTF-8 바이트는 문자당 최대 4바이트: 길이가 상한/4 이하면
    // 인코딩 없이 통과, 문자 수가 상한을 넘으면 인코딩 없이 거부.
    if (mockCharsExceed(text, 200 * 1024)
        || (text.length > 50 * 1024
          && new TextEncoder().encode(text).length > 200 * 1024))
      throw new Error("INVALID_INPUT:첨부 파일이 200KB를 넘습니다. 더 작은 파일로 나눠 주세요.");
    if (isEmptyAttachmentText(text))
      throw new Error("INVALID_INPUT:첨부 파일 내용이 비어 있습니다. 내용이 있는 파일을 첨부해 주세요.");
    const name = cleanAttachmentName(rawName);
    switch (attachmentExtRejectReason(name)) {
      case "empty-stem":
        throw new Error("INVALID_INPUT:첨부 파일 이름이 비어 있습니다. 공백·보이지 않는 문자만 있는 이름은 붙일 수 없습니다.");
      case "no-extension":
        throw new Error("INVALID_INPUT:첨부 파일에 확장자가 없습니다. .txt·.md 같은 확장자가 있는 텍스트·마크다운·코드 파일만 됩니다.");
      case "trailing-dot":
        throw new Error("INVALID_INPUT:첨부 파일 이름이 점으로 끝나 확장자가 없습니다. .txt·.md 같은 확장자를 붙여 주세요.");
      case "unsupported":
        throw new Error("INVALID_INPUT:붙일 수 없는 종류의 첨부 파일입니다. 텍스트·마크다운·코드 파일만 됩니다.");
      default:
        break;
    }
    if (isLikelyBrokenEncoding(text))
      throw new Error("INVALID_INPUT:첨부 파일의 글자가 깨져 보입니다. UTF-8로 저장한 뒤 다시 첨부해 주세요.");
    return { name, text };
  });
}
/** 모의 합본(백엔드 combine_prompt 미러): 구분자 무력화까지 같은 형태. */
function mockCombinePrompt(prompt: string, attachments: Attachment[]): string {
  return prompt + attachments.map((a) =>
    `\n\n--- 첨부 파일 시작: ${a.name} ---\n${neutralizeAttachmentDelimiters(a.text)}\n--- 첨부 파일 끝: ${a.name} ---`).join("");
}
/* 모의 세션 상한(백엔드 session.rs와 동일): 최근 20메시지(10쌍)·
   총 100,000자·30분 유휴 만료. 세션 본체는 아래 mockSessions가
   분야·업체 고정까지 함께 보관합니다(RR 결함4). */
const MOCK_CONTEXT_MAX_MESSAGES = 20;
const MOCK_CONTEXT_MAX_CHARS = 100_000;
const MOCK_CONTEXT_TTL_MS = 30 * 60 * 1000;
const mockCharCount = (text: string): number => [...text].length;
/* ---------- 모의 비용가드: 실제 guard.rs와 같은 판정·오류 코드 ---------- */
const MOCK_OFFICIAL_HOST: Record<string, string> = {
  gemini: "generativelanguage.googleapis.com", groq: "api.groq.com",
  openrouter: "openrouter.ai", cloudflare: "api.cloudflare.com",
  nvidia: "integrate.api.nvidia.com", sambanova: "api.sambanova.ai",
  glm: "api.z.ai", cohere: "api.cohere.com", cerebras: "api.cerebras.ai",
};
/* 업체별 정확 허용 모델(소문자, guard.rs 안전 상한과 동일). */
const MOCK_ALLOW_MODELS: Record<string, string[]> = {
  gemini: ["gemini-3.5-flash-lite"], groq: ["openai/gpt-oss-120b"],
  cloudflare: ["@cf/openai/gpt-oss-120b"], nvidia: ["openai/gpt-oss-120b"],
  sambanova: ["gpt-oss-120b", "gemma-4-31b-it"],
  glm: ["glm-4.7-flash", "glm-4.5-flash", "glm-4.6v-flash"],
  cohere: ["command-a-03-2025"], cerebras: ["gpt-oss-120b"],
};
const MOCK_EXPLICIT_DENY = ["glm-5.3-flash"];
const mockBlocked = (msg: string): Error => new Error(`COST_GUARD_BLOCKED:${msg}`);
/* BR2: 확인하면 진행 가능한 조건부 차단만 표식을 답니다(백엔드
 * error.rs COST_CONFIRMABLE_MARKER·contract.ts와 같은 문자열).
 * 표식 없는 mockBlocked는 모델·주소 경성 차단입니다. */
const mockBlockedConfirmable = (msg: string): Error =>
  new Error(`COST_GUARD_BLOCKED:[확인 가능] ${msg}`);
function mockIpv4Private(a: number, b: number): boolean {
  return a === 0 || a === 10 || a === 127 || (a === 172 && b >= 16 && b <= 31)
    || (a === 192 && b === 168) || (a === 169 && b === 254)
    || (a === 100 && b >= 64 && b <= 127) || (a === 192 && b === 0)
    || (a === 198 && (b === 18 || b === 19 || b === 51)) || (a === 203 && b === 0)
    || a >= 224;
}
function mockIsPrivateHost(host: string): boolean {
  if (host === "localhost" || host.endsWith(".localhost")) return true;
  // URL 파서가 127.1·0x7f.1 같은 느슨한 IPv4 표기를 점 표기로 정규화합니다.
  const m = /^(\d+)\.(\d+)\.(\d+)\.(\d+)$/.exec(host);
  if (m) return mockIpv4Private(Number(m[1]), Number(m[2]));
  if (!host.includes(":")) return false;
  // IPv6: 루프백·미지정·링크로컬(fe80::/10)·고유로컬(fc00::/7)·멀티캐스트
  // (ff00::/8)·IPv4 사상(::ffff:a.b.c.d는 파서가 ::ffff:7f00:1로 정규화).
  const mapped = /^::(?:ffff:)?([0-9a-f]{1,4}):([0-9a-f]{1,4})$/.exec(host);
  if (mapped) {
    const hi = parseInt(mapped[1] as string, 16);
    return mockIpv4Private(hi >> 8, hi & 0xff);
  }
  if (host === "::1" || host === "::") return true;
  const first = parseInt((host.split(":")[0] || "0"), 16);
  return (first & 0xffc0) === 0xfe80 || (first & 0xfe00) === 0xfc00
    || (first & 0xff00) === 0xff00;
}
/* 고정 업체 공식 경로(guard.rs official_path와 동일). 호스트만 맞고
   경로가 틀린 주소는 모의에서도 저장 차단합니다(결함10). */
const MOCK_OFFICIAL_PATH: Record<string, string> = {
  gemini: "/v1beta/openai", groq: "/openai/v1", openrouter: "/api/v1",
  cloudflare: "/client/v4/accounts/{account}/ai/v1", nvidia: "/v1",
  sambanova: "/v1", glm: "/api/openai/v1", cohere: "/v2", cerebras: "/v1",
};
function mockOfficialPathMatches(p: Provider, pathname: string): boolean {
  const expected = MOCK_OFFICIAL_PATH[p.id];
  if (!expected) return true; // custom·ollama 예외(경로 자유)
  const path = pathname.endsWith("/") && pathname.length > 1
    ? pathname.slice(0, -1) : pathname;
  if (path.includes("%") || path.includes("//")
      || path.split("/").some((seg) => seg === "." || seg === "..")) return false;
  if (p.id === "cloudflare") {
    const m = /^\/client\/v4\/accounts\/([^/]+)\/ai\/v1$/.exec(path);
    return !!m && !["계정ID", "{account", "YOUR_", "your-account", "ACCOUNT_ID"]
        .some((ph) => (m[1] as string).includes(ph))
      && /^[A-Za-z0-9._~-]+$/.test(m[1] as string);
  }
  return path === expected;
}
function mockCheckBaseUrl(p: Provider, baseUrl: string): void {
  const base = baseUrl.trim();
  if (!base) throw new Error(`INVALID_INPUT:${p.name}의 API 주소가 비어 있습니다.`);
  let url: URL;
  try {
    if (/[\s\u0000-\u001f\u007f\\#?]/.test(base)) throw new Error("bad");
    if ((base.split("://")[1]?.split("/")[0] ?? "").includes("%")) throw new Error("bad");
    url = new URL(base);
  } catch { throw new Error(`INVALID_INPUT:${p.name} API 주소가 올바르지 않습니다. 주소를 확인해 주세요.`); }
  if (url.protocol !== "https:" && url.protocol !== "http:")
    throw new Error(`INVALID_INPUT:${p.name} API 주소가 올바르지 않습니다(http/https가 아님). 주소를 확인해 주세요.`);
  if (url.username || url.password)
    throw new Error(`INVALID_INPUT:${p.name} API 주소가 올바르지 않습니다(사용자정보(@) 포함). 주소를 확인해 주세요.`);
  const host = url.hostname.toLowerCase().replace(/^\[|\]$/g, "");
  if (p.id === "ollama") {
    if (host !== "localhost" && host !== "127.0.0.1")
      throw mockBlocked(`비용·키 보호: ${p.name} 주소는 내 PC(localhost 또는 127.0.0.1)만 허용합니다. 입력한 주소로는 호출을 막았습니다.`);
    return;
  }
  if (p.id === "custom") {
    if (url.protocol !== "https:")
      throw mockBlocked(`키 보호: ${p.name} 주소는 https만 허용합니다. 키가 평문으로 나가는 http 주소는 막았습니다.`);
    if (Object.values(MOCK_OFFICIAL_HOST).includes(host))
      throw mockBlocked(`비용 방지: ${p.name} 주소로 다른 업체의 공식 호스트를 쓸 수 없습니다. 그 업체 전용 칸에 등록해야 무료 허용 모델 검사를 받습니다.`);
    if (mockIsPrivateHost(host))
      throw mockBlocked(`비용·키 보호: ${p.name} 주소로 내 PC 주소를 쓸 수 없습니다. 로컬 모델은 Ollama 칸을 쓰세요.`);
    return;
  }
  const expected = MOCK_OFFICIAL_HOST[p.id] ?? "";
  const port = url.port ? Number(url.port) : null;
  if (url.protocol === "https:" && host === expected
      && (port === null || port === 443) && !mockOfficialPathMatches(p, url.pathname)) {
    const want = p.id === "cloudflare"
      ? "https://api.cloudflare.com/client/v4/accounts/<본인 계정ID>/ai/v1"
      : `https://${expected}${MOCK_OFFICIAL_PATH[p.id] ?? ""}`;
    throw mockBlocked(`주소 경로 오류: ${p.name} 주소의 호스트는 맞지만 경로가 공식 경로와 다릅니다. 기본 주소(${want}) 그대로 써 주세요. 경로를 고쳐 저장하면 호출이 실패하므로 저장을 막았습니다.`);
  }
  if (url.protocol !== "https:" || host !== expected || (port !== null && port !== 443))
    throw mockBlocked(`키 보호: ${p.name} 주소는 공식 호스트(${expected})의 https 주소만 허용합니다. 입력한 주소로는 키를 보내지 않도록 막았습니다.`);
}
function mockModelAllowed(p: Provider, lower: string): boolean {
  if (p.id === "openrouter") {
    if (lower === "openrouter/free") return true;
    const m = /^[^\s/:]+\/[^\s/:]+:free$/.exec(lower);
    return !!m;
  }
  if (p.id === "ollama") return !lower.endsWith(":cloud") && !lower.endsWith("-cloud");
  if (p.id === "custom")
    return lower === "openrouter/free"
      || Object.values(MOCK_ALLOW_MODELS).some((list) => list.includes(lower));
  return (MOCK_ALLOW_MODELS[p.id] ?? []).includes(lower);
}
function mockCheckModel(p: Provider, baseUrl: string, model: string): void {
  const base = baseUrl.trim(), name = model.trim();
  if (!base || !name)
    throw mockBlocked(`${p.name}의 API 주소와 모델명이 비어 있어 호출을 막았습니다.`);
  const ph = ["계정ID", "{account", "{workspace", "YOUR_", "your-account", "<account", "ACCOUNT_ID"]
    .find((x) => base.includes(x));
  if (ph) throw mockBlocked(`${p.name} 주소에 자리표시자(${ph})가 남아 있습니다. 본인 계정 주소로 바꿔야 호출할 수 있습니다.`);
  mockCheckBaseUrl(p, base);
  const lower = name.toLowerCase();
  if (p.id === "ollama" && (lower.endsWith(":cloud") || lower.endsWith("-cloud")))
    throw mockBlocked(`비용 방지: 입력한 모델은 이름 패턴 기준 Ollama 클라우드 모델이라 차단했습니다. 이 칸은 로컬 설치 모델만 쓸 수 있습니다. 별칭으로 바꾼 클라우드 모델은 저장할 때는 알 수 없지만, 호출 직전에 Ollama의 원격 표시를 확인해 차단합니다.`);
  if (p.id !== "ollama" && MOCK_EXPLICIT_DENY.includes(lower))
    throw mockBlocked(`비용 방지: 입력한 모델은 유료 모델이라 명시 차단 목록에 있습니다. 무료 허용 모델로 바꿔야 호출할 수 있습니다.`);
  if (!mockModelAllowed(p, lower)) {
    if (p.id === "custom")
      throw mockBlocked(`비용 방지: ${p.name} 칸도 무료 허용 모델명 검사를 거칩니다. 입력한 모델은 검증된 무료 모델명 허용목록(전 업체 정확 허용목록 합집합·openrouter/free)에 없어 차단했습니다. 임의 업체/모델:free 표기는 이 칸에서 무료 근거가 되지 않습니다.`);
    throw mockBlocked(`비용 방지: ${p.name}는 무료 허용 모델만 쓸 수 있습니다. 입력한 모델은 허용목록에 없어 호출을 막았습니다.`);
  }
}
function mockCheckCall(p: Provider, baseUrl: string, model: string, confirm: boolean): void {
  mockCheckModel(p, baseUrl, model);
  if (p.conditional && !confirm)
    throw mockBlockedConfirmable(`${p.name}은(는) 무료가 보장되지 않는 조건부 업체입니다. 비용 경고를 확인해야 호출할 수 있습니다.`);
}
/* 모의 한도 표(DL2 결함4): quota_get 표시와 mockExcluded 제외 판정이
   같은 원본을 써서, 타 차원 여유분 부족 업체가 한도 합산에서는
   빠지는데 홈·비교 사용 가능 수에는 남는 일이 없게 합니다. */
type MockQuotaRow = { rpd_limit: number | null; rpm_limit: number | null; rpm_used: number | null;
  tpm_limit: number | null; tpm_used: number | null; tpd_limit: number | null; tpd_used: number | null;
  monthly_limit: number | null; monthly_used: number | null; neurons_limit: number | null;
  monthly_tokens_limit: number | null; monthly_tokens_used: number | null;
  cumulative_tokens_limit: number | null; cumulative_tokens_used: number | null;
  origins: [string, string, string, string, string, string, string, string];
  limit_note: string | null; reset_note: string };
const MOCK_QUOTA_TABLE: Record<string, MockQuotaRow> = {
  gemini: { rpd_limit: 100, rpm_limit: 10, rpm_used: 3, tpm_limit: 60000, tpm_used: 12000, tpd_limit: 500000, tpd_used: 140000, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 140000, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["self_cap", "self_cap", "self_cap", "self_cap", "unknown", "self_cap", "unknown", "unknown"],
    limit_note: "공식 한도 미공개라 자체 상한 분당 10회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰을 적용합니다. 태평양 자정(서머타임 반영) 초기화라 그 경계로 검사하며, 초기화 직후부터 전날 사용량은 빠집니다.",
    reset_note: "태평양 시간 자정(서머타임 반영) 초기화(모델별 한도 미공개). 자체 상한 분당 10회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰, 태평양 자정 경계로 검사하며 초기화 직후부터 전날 사용량은 빠집니다." },
  groq: { rpd_limit: 100, rpm_limit: 10, rpm_used: 8, tpm_limit: 8000, tpm_used: 3000, tpd_limit: 200000, tpd_used: 61200, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 61200, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["conservative", "conservative", "conservative", "conservative", "unknown", "self_cap", "unknown", "unknown"],
    limit_note: "표시 한도(분당 10회·하루 100회·분당 8천 토큰·하루 20만 토큰)는 공식 문서 표기가 서로 충돌해 확정값이 아닌 보수값입니다. 실제 한도는 Groq 콘솔 Limits 페이지 표시가 기준이며, 결제수단 등록 계정은 한도 안에서도 업체 요금제에 따라 과금될 수 있습니다. 초기화 시각 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다. 월간 토큰은 자체 상한 월 200만 토큰을 적용합니다.",
    reset_note: "하루 100회 수준(조직 단위), 초기화 시각 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다. 자체 상한 분당 8천 토큰·월 200만 토큰 적용" },
  openrouter: { rpd_limit: 50, rpm_limit: 20, rpm_used: 18, tpm_limit: 60000, tpm_used: 9000, tpd_limit: 500000, tpd_used: 180000, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 180000, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["official", "official", "self_cap", "self_cap", "unknown", "self_cap", "unknown", "unknown"],
    limit_note: "공식 한도는 분당 20회·하루 50회 수준입니다. 토큰 한도는 미공개라 자체 상한 분당 6만 토큰·하루 50만 토큰·월 200만 토큰을 적용합니다.",
    reset_note: "UTC 자정 초기화, 공식 한도 분당 20회·하루 50회 수준. 토큰은 자체 상한 분당 6만 토큰·하루 50만 토큰·월 200만 토큰 적용" },
  cloudflare: { rpd_limit: 50, rpm_limit: 300, rpm_used: 0, tpm_limit: 30000, tpm_used: 0, tpd_limit: 200000, tpd_used: 0, monthly_limit: null, monthly_used: null, neurons_limit: 10000,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 0, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["self_cap", "official", "self_cap", "self_cap", "unknown", "self_cap", "unknown", "official"],
    limit_note: "공식 한도는 분당 300회·하루 10,000 Neurons까지 무료 등급이며 결제수단 등록 계정은 초과분이 과금될 수 있습니다. Neurons 자체는 측정하지 못해 자체 상한(하루 50회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰 프록시)으로 호출을 막습니다. 프록시 상한 안이어도 Neurons 사용량에 따라 무료 등급을 넘을 수 있으니 실제 사용량은 업체 화면에서 확인해 주세요.",
    reset_note: "UTC 자정 초기화, 공식 한도 분당 300회·하루 10,000 Neurons. Neurons는 측정하지 못하고 자체 상한(하루 50회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰 프록시)으로 차단합니다" },
  nvidia: { rpd_limit: 100, rpm_limit: 30, rpm_used: 0, tpm_limit: 60000, tpm_used: 0, tpd_limit: 500000, tpd_used: 0, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 0, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["self_cap", "self_cap", "self_cap", "self_cap", "unknown", "self_cap", "unknown", "unknown"],
    limit_note: "공식 한도 미공개라 자체 상한 분당 30회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰을 적용합니다. 초기화 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다.",
    reset_note: "한도 미공개(실험용). 자체 상한 분당 30회·하루 100회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰 적용, 초기화 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다." },
  sambanova: { rpd_limit: 20, rpm_limit: 20, rpm_used: 0, tpm_limit: 60000, tpm_used: 0, tpd_limit: 200000, tpd_used: 0, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 0, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["conservative", "conservative", "self_cap", "conservative", "unknown", "self_cap", "unknown", "unknown"],
    limit_note: "공식 한도는 모델별(분당 20회·하루 20회·하루 20만 토큰)이나 이 프로그램은 모델별 수치를 업체 합산으로 보수적으로 적용합니다. 분당·월간 토큰 한도는 미공개라 자체 상한 분당 6만 토큰·월 200만 토큰을 적용합니다. 초기화 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다.",
    reset_note: "공식 모델별 한도(분당 20회·하루 20회·하루 20만 토큰)를 업체 합산으로 보수 적용, 초기화 시각 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다. 분당·월간 토큰은 자체 상한 분당 6만 토큰·월 200만 토큰 적용" },
  glm: { rpd_limit: 200, rpm_limit: 60, rpm_used: 0, tpm_limit: 60000, tpm_used: 0, tpd_limit: 500000, tpd_used: 0, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 0, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["self_cap", "self_cap", "self_cap", "self_cap", "unknown", "self_cap", "unknown", "unknown"],
    limit_note: "공식 한도 미공개라 자체 상한 분당 60회·하루 200회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰을 적용합니다. 초기화 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다.",
    reset_note: "속도 한도 미확인. 자체 상한 분당 60회·하루 200회·분당 6만 토큰·하루 50만 토큰·월 200만 토큰 적용, 초기화 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다." },
  cohere: { rpd_limit: 100, rpm_limit: 20, rpm_used: 0, tpm_limit: 60000, tpm_used: 0, tpd_limit: 200000, tpd_used: 0, monthly_limit: 1000, monthly_used: 0, neurons_limit: null,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 0, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["self_cap", "official", "self_cap", "self_cap", "official", "self_cap", "unknown", "unknown"],
    limit_note: "공식 한도는 분당 20회·월 1,000회 체험 한도입니다. 일일 횟수·토큰 한도는 미공개라 자체 상한 하루 100회·분당 6만 토큰·하루 20만 토큰·월 200만 토큰을 적용합니다. 하루 자체 상한은 UTC 자정 이후 사용량과 최근 24시간 사용량 중 큰 쪽으로 검사하고, 월간 사용량은 달력월과 최근 31일 중 큰 쪽으로 셉니다.",
    reset_note: "공식 한도 분당 20회·월 1,000회 체험 한도. 월간은 달력월과 최근 31일 중 큰 사용량으로 검사하고, 자체 상한 하루 100회·분당 6만 토큰·하루 20만 토큰·월 200만 토큰을 적용합니다. 하루 자체 상한은 UTC 자정 이후 사용량과 최근 24시간 사용량 중 큰 쪽으로 검사합니다" },
  cerebras: { rpd_limit: 200, rpm_limit: 5, rpm_used: 0, tpm_limit: 120000, tpm_used: 0, tpd_limit: 1000000, tpd_used: 0, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: null, monthly_tokens_used: null, cumulative_tokens_limit: 2000000, cumulative_tokens_used: 0,
    origins: ["self_cap", "official", "self_cap", "official", "unknown", "unknown", "self_cap", "unknown"],
    limit_note: "공식 한도는 분당 5회·하루 100만 토큰입니다. 체험 크레딧 소모를 묶기 위해 자체 상한 하루 200회·분당 12만 토큰·누적 200만 토큰을 적용합니다. 누적은 이 프로그램에 보관된 사용 기록 합계 기준이며, 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다. 누적 합계는 이 PC에 보관된 사용 기록 기준이라 데이터베이스 삭제·빈 데이터베이스 복원·다른 PC 사용·400일 지난 기록 자동 정리 뒤에는 줄어들거나 초기화될 수 있습니다. 실제 체험 크레딧 잔액은 업체 화면에서 직접 확인해 주세요.",
    reset_note: "체험 크레딧·30일 만료(조건부)(만료일 자동 검사 없음, 직접 확인 필요). 공식 한도 분당 5회·하루 100만 토큰, 자체 상한 하루 200회·분당 12만 토큰·누적 200만 토큰 적용, 초기화 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다" },
  ollama: { rpd_limit: null, rpm_limit: null, rpm_used: null, tpm_limit: null, tpm_used: null, tpd_limit: null, tpd_used: null, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: null, monthly_tokens_used: null, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["not_applicable", "not_applicable", "not_applicable", "not_applicable", "not_applicable", "not_applicable", "not_applicable", "not_applicable"],
    limit_note: null,
    reset_note: "로컬 설치 모델만, 한도 없음(클라우드 모델은 이름 패턴과 호출 직전 원격 표시 확인으로 차단)" },
  custom: { rpd_limit: 100, rpm_limit: 10, rpm_used: 0, tpm_limit: 30000, tpm_used: 0, tpd_limit: 200000, tpd_used: 0, monthly_limit: null, monthly_used: null, neurons_limit: null,
    monthly_tokens_limit: 2000000, monthly_tokens_used: 0, cumulative_tokens_limit: null, cumulative_tokens_used: null,
    origins: ["self_cap", "self_cap", "self_cap", "self_cap", "unknown", "self_cap", "unknown", "unknown"],
    limit_note: "무료 보장 없는 조건부 업체입니다. 자체 상한 분당 10회·하루 100회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰을 적용합니다. 초기화 미확인이라 하루 사용량은 달력일과 최근 24시간 중 큰 쪽으로 셉니다.",
    reset_note: "직접 입력한 업체 조건 확인 필요(조건부). 자체 상한 분당 10회·하루 100회·분당 3만 토큰·하루 20만 토큰·월 200만 토큰 적용, 초기화 미확인이라 달력일과 최근 24시간 중 큰 사용량으로 검사합니다." },
};
/* 모의 사용량 동적 반영(RQ 결함8+RR 결함7): 초기 표는 시작
   시점 사용량이고, 모의 전송으로 today_count가 늘면 전 차원
   사용량도 함께 늘어납니다. 요청 차원은 +1회, 토큰 차원은
   모의 답변 실측에 가까운 512토큰을 1회분으로 더합니다.
   최소 사전검사 예약 4,105토큰을 사용량으로 더하면 분당
   토큰 한도가 작은 업체가 1회 호출만으로 막혀 연습 화면이
   실제와 어긋납니다. 월간 토큰 초기값은 하루 토큰 사용량과
   같게 맞춰 tpd_used>0인데 monthly_tokens_used=0인 불일치를 없앱니다. */
const MOCK_INITIAL_TODAY: Record<string, number> = Object.fromEntries(
  mockProviders.map((p) => [p.id, p.today_count]));
const MOCK_TOKENS_PER_CALL = 512;
const MOCK_QUOTA_BASELINE_AT = Date.now();
function mockQuotaRow(p: Provider): MockQuotaRow {
  const base = MOCK_QUOTA_TABLE[p.id] as MockQuotaRow;
  const delta = Math.max(0, p.today_count - (MOCK_INITIAL_TODAY[p.id] ?? 0));
  if (!delta && Date.now() - MOCK_QUOTA_BASELINE_AT < 1000) return base;
  const addCalls = (v: number | null): number | null =>
    v == null ? null : v + delta;
  const addTokens = (v: number | null): number | null =>
    v == null ? null : v + delta * MOCK_TOKENS_PER_CALL;
  // 분당 차원(RR 결함7 잔여): 초기 사용량은 60초에 걸쳐 빠지고,
  // 모의 호출은 최근 60초 창 안에서만 셉니다. 누적 delta를
  // 분당 사용량에 계속 더하면 한 번 쓴 업체가 영원히 막힙니다.
  const nowMs = Date.now();
  const baselineLeft = Math.max(0,
    1 - (nowMs - MOCK_QUOTA_BASELINE_AT) / 60_000);
  const recentCalls = mockCallLog.filter((c) =>
    c.provider === p.id && nowMs - c.atMs < 60_000).length;
  const rpmUsed = base.rpm_used == null ? null
    : Math.round(base.rpm_used * baselineLeft) + recentCalls;
  const tpmUsed = base.tpm_used == null ? null
    : Math.round(base.tpm_used * baselineLeft)
      + recentCalls * MOCK_TOKENS_PER_CALL;
  return { ...base,
    rpm_used: rpmUsed, tpm_used: tpmUsed,
    tpd_used: addTokens(base.tpd_used),
    monthly_used: addCalls(base.monthly_used),
    monthly_tokens_used: addTokens(base.monthly_tokens_used),
    cumulative_tokens_used: addTokens(base.cumulative_tokens_used) };
}
/* 백엔드 candidates()와 같은 우선순위·종류 코드(EO2 결함3):
   매니페스트 격리(모의에는 없음) > 미연결 > 가드 차단 > 비활성 >
   쿨다운 > 한도 소진(전 차원 여유분 포함) > 조건부
   (needs_confirm). 동시 비교 포함은 needs_confirm만 허용합니다. */
function mockExcluded(p: Provider): { kind: string; reason: string; error_code: string } | null {
  if (!p.connected) return { kind: "not_connected", reason: "키가 연결되지 않았습니다.", error_code: "NOT_CONNECTED" };
  try { mockCheckModel(p, p.base_url, p.model); }
  catch (e) {
    return { kind: "guard_blocked", error_code: "COST_GUARD_BLOCKED",
      reason: (e instanceof Error ? e.message : String(e)).replace(/^COST_GUARD_BLOCKED:/, "") };
  }
  if (p.disabled_reason) {
    const disabled = mockDisabledReason(p.disabled_reason);
    return { kind: "disabled", error_code: disabled.code,
      reason: disabled.message ? `비활성 상태입니다. ${disabled.message}` : "비활성 상태입니다." };
  }
  if (mockCooldownActive(p.cooldown_until))
    return { kind: "cooldown", error_code: "QUOTA_EXCEEDED", reason: `한도 쿨다운 중입니다. ${mockFormatCooldownUntil(p.cooldown_until as string)} 이후 다시 시도할 수 있습니다.` };
  // 한도 제외는 하루 횟수만이 아니라 전 차원 최소 사전검사
  // 여유분으로 봅니다(DL2 결함4, 백엔드 candidates와 동일):
  // 요청 차원은 +1회, 토큰 차원은 최소 예약 4,105토큰이 들어갈
  // 여유가 없으면 quota_exceeded입니다. 조건부 판정보다 먼저 봐서
  // 비교 대상에도 들어가지 않습니다.
  const quotaRow = MOCK_QUOTA_TABLE[p.id] ? mockQuotaRow(p) : undefined;
  const quotaBlocked = (p.rpd_limit != null
      && (p.rpd_limit === 0 || (p.rpd_used ?? p.today_count) >= p.rpd_limit))
    || (quotaRow !== undefined && ([
      [quotaRow.rpm_used, quotaRow.rpm_limit, 1],
      [quotaRow.tpm_used, quotaRow.tpm_limit, 4105],
      [quotaRow.tpd_used, quotaRow.tpd_limit, 4105],
      [quotaRow.monthly_used, quotaRow.monthly_limit, 1],
      [quotaRow.monthly_tokens_used, quotaRow.monthly_tokens_limit, 4105],
      [quotaRow.cumulative_tokens_used, quotaRow.cumulative_tokens_limit, 4105],
    ] as Array<[number | null, number | null, number]>)
      .some(([used, limit, reserve]) =>
        used != null && limit != null && limit > 0 && used + reserve > limit));
  if (quotaBlocked)
    return { kind: "quota_exceeded", error_code: "QUOTA_EXCEEDED",
      reason: "한도에 도달했거나 가장 작은 질문의 최소 사전검사 여유분(4,105토큰)이 부족해 지금 호출할 수 없습니다." };
  if (p.conditional)
    return { kind: "needs_confirm", error_code: "COST_GUARD_BLOCKED",
      reason: `${p.name}은(는) 무료가 보장되지 않는 조건부 업체라 자동 전환 후보에서 제외됩니다. 동시 비교나 업체 테스트로만 수동 사용할 수 있습니다.` };
  return null;
}
const mockCallable = (p: Provider, compare: boolean): boolean => {
  const kind = mockExcluded(p)?.kind ?? null;
  return kind === null || (compare && kind === "needs_confirm");
};

/* ---------- 모의 라우팅 순위(RR 결함2): 백엔드 chat::rank 거울 ----------
   점수 = 분야 점수(매니페스트 skillScores)*10 + 연결 20
   + 한도 여유(0~10, 한도 없음 5) - 쿨다운 50 - 비활성 100
   - 한도 소진 40 + 태그 보정(privacy_first+private: 로컬 +25,
   gemini -15, nvidia -10 / long: gemini·openrouter·cohere +5).
   동점은 업체 정의 순서를 유지합니다(안정 정렬). */
const MOCK_SKILL_FIELDS = [
  "code:generate", "code:debug", "code:review", "code:explain",
  "game:design", "game:content", "game:art-prompt", "writing:blog",
  "writing:devlog", "writing:edit", "research:fact", "research:compare",
  "research:price", "summary:doc", "summary:meeting", "translate",
  "math", "data:table", "plan:multi", "qa:knowledge", "qa:quick",
  "creative:story", "vision:image", "general",
];
const MOCK_SKILL_SCORES: Record<string, number[]> = {
  gemini: [8, 8, 8, 8, 9, 9, 10, 9, 9, 9, 10, 10, 10, 10, 10, 9, 8, 9, 9, 9, 7, 9, 10, 9],
  groq: [9, 9, 9, 9, 7, 7, 7, 7, 7, 7, 6, 6, 6, 7, 7, 7, 9, 9, 8, 8, 10, 7, 6, 8],
  openrouter: [8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 7, 7, 7, 8, 8, 8, 7, 7, 8, 8, 6, 8, 7, 8],
  cloudflare: [7, 7, 7, 7, 6, 6, 6, 6, 6, 6, 6, 6, 6, 7, 7, 7, 7, 7, 7, 7, 8, 6, 7, 7],
  nvidia: [9, 9, 9, 9, 7, 7, 6, 6, 6, 6, 7, 7, 7, 7, 7, 6, 9, 9, 8, 8, 7, 6, 7, 8],
  sambanova: [8, 8, 8, 8, 7, 7, 7, 7, 7, 7, 6, 6, 6, 7, 7, 7, 8, 8, 8, 8, 9, 7, 6, 8],
  glm: [9, 9, 9, 9, 7, 7, 7, 7, 7, 7, 6, 6, 6, 7, 7, 8, 8, 8, 8, 8, 7, 7, 6, 8],
  cohere: [6, 6, 6, 6, 6, 6, 7, 8, 8, 8, 8, 8, 8, 9, 9, 8, 6, 7, 8, 8, 6, 8, 8, 8],
  cerebras: [9, 9, 9, 9, 7, 7, 7, 7, 7, 7, 6, 6, 6, 7, 7, 7, 8, 8, 8, 8, 10, 7, 6, 8],
  ollama: [7, 7, 7, 7, 6, 6, 6, 6, 6, 6, 4, 4, 4, 6, 6, 6, 6, 6, 7, 7, 5, 6, 4, 7],
  custom: [5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5],
};
interface MockRanked { provider: Provider; score: number }
function mockRankProviders(specialty: string, tags: string[]): MockRanked[] {
  const fieldIndex = MOCK_SKILL_FIELDS.indexOf(specialty);
  const privateTag = tags.includes("private");
  const longTag = tags.includes("long");
  return mockProviders
    .map((p, index) => {
      const base = fieldIndex >= 0
        ? (MOCK_SKILL_SCORES[p.id]?.[fieldIndex] ?? 5) : 5;
      let score = base * 10;
      if (p.connected) score += 20;
      score += p.rpd_limit != null && p.rpd_limit > 0
        ? Math.max(0, p.rpd_limit - (p.rpd_used ?? p.today_count))
          / p.rpd_limit * 10
        : 5;
      const kind = mockExcluded(p)?.kind ?? null;
      if (kind === "cooldown") score -= 50;
      else if (kind === "disabled") score -= 100;
      else if (kind === "quota_exceeded") score -= 40;
      if (mockSettings.privacy_first && privateTag) {
        if (p.id === "ollama") score += 25;
        else if (p.id === "gemini") score -= 15;
        else if (p.id === "nvidia") score -= 10;
      }
      if (longTag && ["gemini", "openrouter", "cohere"].includes(p.id))
        score += 5;
      return { provider: p, score: Math.round(score * 10) / 10, index };
    })
    .sort((a, b) => b.score - a.score || a.index - b.index)
    .map(({ provider, score }) => ({ provider, score }));
}
/** 세션 고정 업체를 맨 앞으로(auto·스트림 전용, 백엔드
 * pin_provider_first 거울): 고정 업체가 제외 상태면 순서를
 * 바꾸지 않아 자동 전환 순서를 따릅니다. */
function mockPinFirst(ranked: MockRanked[], providerId: string | null): MockRanked[] {
  if (!providerId) return ranked;
  const index = ranked.findIndex((r) =>
    r.provider.id === providerId && mockExcluded(r.provider) === null);
  if (index <= 0) return ranked;
  const next = [...ranked];
  const [pinned] = next.splice(index, 1);
  next.unshift(pinned as MockRanked);
  return next;
}
/** 자동 전환 후보(백엔드 eligible_auto 거울): 제외 없음만,
 * 조건부(needs_confirm)는 confirm이 있어도 포함하지 않습니다. */
function mockEligibleAuto(ranked: MockRanked[]): Provider[] {
  return ranked
    .filter((r) => mockExcluded(r.provider) === null)
    .map((r) => r.provider);
}
function mockNotConnectedError(ranked: MockRanked[]): Error {
  const kinds = ranked.map((r) => mockExcluded(r.provider)?.kind ?? null);
  if (kinds.includes("needs_confirm")
      && !kinds.some((k) => k !== null && k !== "needs_confirm"
        && ranked[kinds.indexOf(k)]?.provider.connected))
    return new Error("NOT_CONNECTED:자동 전환으로 쓸 수 있는 AI가 없습니다. 조건부 업체(Cerebras·직접 입력)는 자동 전환 후보에서 제외되며, 동시 비교나 업체 테스트로만 수동 사용할 수 있습니다. 다른 무료 AI를 연결하거나 동시 비교를 선택해 주세요.");
  return new Error("NOT_CONNECTED:지금 쓸 수 있는 연결된 AI가 없습니다. 연결 여부뿐 아니라 꺼짐·쿨다운·한도·조건부 제외·키 저장소 상태를 AI 연결·한도 화면에서 확인해 주세요.");
}

/* ---------- 모의 세션(RR 결함4): 백엔드 SessionStore 거울 ----------
   분야·업체 고정, 동시 전송 SESSION_BUSY, 상한 32(유휴 LRU
   비우기, 전부 진행 중일 때만 SESSION_LIMIT), 30분 유휴 만료,
   성공 턴만 맥락·턴 계수, 실패·취소는 abort(맥락 미추가). */
interface MockSession {
  specialty: string;
  provider: string | null;
  pairs: Array<{ user: string; answer: string }>;
  turns: number;
  lastUsedAt: number;
  inFlight: boolean;
  generation: number;
}
const mockSessions = new Map<string, MockSession>();
let mockSessionGeneration = 0;
function mockPruneSessions(now = Date.now()): void {
  for (const [id, session] of mockSessions)
    if (!session.inFlight && now - session.lastUsedAt >= MOCK_CONTEXT_TTL_MS)
      mockSessions.delete(id);
}
interface MockSessionSnapshot {
  id: string;
  generation: number;
  specialty: string;
  specialtyOverride: boolean;
  provider: string | null;
  contextText: string;
  turn: number;
}
function mockValidateConversationId(raw: unknown): string | null {
  if (raw === undefined || raw === null) return null;
  if (typeof raw !== "string")
    throw new Error("INVALID_INPUT:대화 식별자(conversation_id)는 영문·숫자·하이픈·밑줄 128자 이하만 쓸 수 있습니다.");
  const id = raw.trim();
  if (!id) return null;
  if ([...id].length > 128 || !/^[A-Za-z0-9_-]+$/.test(id))
    throw new Error("INVALID_INPUT:대화 식별자(conversation_id)는 영문·숫자·하이픈·밑줄 128자 이하만 쓸 수 있습니다.");
  return id;
}
function mockSessionBegin(id: string, resolvedCode: string,
  explicitSpecialty: boolean): MockSessionSnapshot {
  mockPruneSessions();
  const existing = mockSessions.get(id);
  if (existing) {
    if (existing.inFlight)
      throw new Error("SESSION_BUSY:이 대화에서 앞 전송이 아직 진행 중입니다. 답변이 끝난 뒤 다시 보내 주세요.");
    existing.inFlight = true;
    existing.lastUsedAt = Date.now();
    existing.generation = ++mockSessionGeneration;
    return {
      id, generation: existing.generation,
      specialty: explicitSpecialty ? resolvedCode : existing.specialty,
      specialtyOverride: explicitSpecialty,
      provider: existing.provider,
      contextText: existing.pairs
        .map((pair) => `${pair.user}\n${pair.answer}`).join("\n"),
      turn: existing.turns + 1,
    };
  }
  if (mockSessions.size >= 32) {
    const idle = [...mockSessions.entries()]
      .filter(([, session]) => !session.inFlight)
      .sort((a, b) => a[1].lastUsedAt - b[1].lastUsedAt)[0];
    if (!idle)
      throw new Error("SESSION_LIMIT:동시에 진행 중인 대화가 상한(32개)에 닿았습니다. 잠시 뒤 다시 보내 주세요.");
    mockSessions.delete(idle[0]);
  }
  const session: MockSession = {
    specialty: resolvedCode, provider: null, pairs: [], turns: 0,
    lastUsedAt: Date.now(), inFlight: true,
    generation: ++mockSessionGeneration,
  };
  mockSessions.set(id, session);
  return {
    id, generation: session.generation, specialty: resolvedCode,
    specialtyOverride: explicitSpecialty, provider: null,
    contextText: "", turn: 1,
  };
}
function mockSessionFinish(snapshot: MockSessionSnapshot | null,
  userText: string, providerId: string, answerText: string,
  pinProvider: boolean): void {
  if (!snapshot) return;
  const session = mockSessions.get(snapshot.id);
  if (!session || session.generation !== snapshot.generation) return;
  if (mockCharCount(userText) + mockCharCount(answerText)
      <= MOCK_CONTEXT_MAX_CHARS) {
    session.pairs.push({ user: userText, answer: answerText });
    const totalChars = (): number => session.pairs.reduce(
      (sum, pair) => sum + mockCharCount(pair.user)
        + mockCharCount(pair.answer), 0);
    while (session.pairs.length * 2 > MOCK_CONTEXT_MAX_MESSAGES
        || totalChars() > MOCK_CONTEXT_MAX_CHARS)
      session.pairs.shift();
  }
  session.turns += 1;
  if (pinProvider) session.provider = providerId;
  if (snapshot.specialtyOverride) session.specialty = snapshot.specialty;
  session.inFlight = false;
  session.lastUsedAt = Date.now();
}
function mockSessionAbort(snapshot: MockSessionSnapshot | null): void {
  if (!snapshot) return;
  const session = mockSessions.get(snapshot.id);
  if (!session || session.generation !== snapshot.generation) return;
  session.inFlight = false;
  session.lastUsedAt = Date.now();
  // 아직 성공 턴이 없는 새 세션은 지워 다음 전송에서 분야를
  // 다시 정합니다(백엔드 abort와 동일).
  if (!session.pairs.length && session.provider === null)
    mockSessions.delete(snapshot.id);
}

/* ---------- 모의 라우팅 기록(RR 결함13): routing_stats 원본 ----------
   미리보기 시도도 백엔드 모의처럼 status=mock(차단·취소는
   blocked·cancelled)으로 남겨 통계가 실제 연습을 반영합니다.
   초기 행은 통계 화면 연습용 기존 기록입니다. */
interface MockRoutingEntry {
  requestId: string;
  specialty: string;
  provider: string | null;
  status: string;
  success: boolean;
  latencyMs: number;
  confidence: number | null;
  atMs: number;
}
const mockRoutingLog: MockRoutingEntry[] = [
  { requestId: "seed-q1", specialty: "general", provider: "groq",
    status: "failed", success: false, latencyMs: 100, confidence: 0.77,
    atMs: Date.now() - 3_600_000 },
  { requestId: "seed-q1", specialty: "general", provider: "gemini",
    status: "success", success: true, latencyMs: 300, confidence: 0.77,
    atMs: Date.now() - 3_590_000 },
  { requestId: "seed-q2", specialty: "general", provider: null,
    status: "blocked", success: false, latencyMs: 0, confidence: 0.77,
    atMs: Date.now() - 3_500_000 },
  { requestId: "seed-q3", specialty: "writing:blog", provider: "openrouter",
    status: "mock", success: true, latencyMs: 420, confidence: 0.86,
    atMs: Date.now() - 3_400_000 },
];
let mockRoutingSeq = 0;
const mockNextRequestId = (prefix: string): string =>
  `${prefix}-${Date.now()}-${++mockRoutingSeq}`;
function mockRecordRouting(requestId: string, specialty: string,
  provider: string | null, kind: string, latencyMs: number,
  confidence: number | null): void {
  const status = kind === "blocked" ? "blocked"
    : kind === "cancelled" ? "cancelled" : "mock";
  mockRoutingLog.push({
    requestId, specialty, provider, status,
    success: kind === "success",
    latencyMs: Math.max(0, Math.round(latencyMs)), confidence,
    atMs: Date.now(),
  });
}

/* ---------- 모의 전송 슬롯(RR 결함16): 백엔드 합산 상한 2 ----------
   일반·스트림·업체 테스트 1슬롯, 동시 비교 2슬롯을 같은
   풀에서 잡습니다. 중복 request_id도 STREAM_LIMIT입니다. */
let mockSlotsUsed = 0;
function mockAcquireSlots(slots: number): void {
  if (mockSlotsUsed + slots > MOCK_MAX_STREAMS)
    throw new Error(`STREAM_LIMIT:지금 동시에 진행 중인 전송이 ${MOCK_MAX_STREAMS}개입니다. 하나가 끝난 뒤 다시 보내 주세요.`);
  mockSlotsUsed += slots;
}
function mockReleaseSlots(slots: number): void {
  mockSlotsUsed = Math.max(0, mockSlotsUsed - slots);
}

/* ---------- 모의 오류 연습 표식(RR 결함10) ----------
   질문에 [모의오류:코드]를 넣으면 첫 후보가 그 오류로
   실패하는 연습을 재현합니다. 부분수신·상한 초과는 전환하지
   않고(terminal), 나머지는 다음 후보로 자동 전환합니다.
   실제 오류가 아니며 모의 기록으로만 남습니다. */
const MOCK_ERROR_MARKER =
  /\[모의오류:(NETWORK|TIMEOUT|PROVIDER_ERROR|EMPTY_RESPONSE|PARTIAL_RESPONSE|ANSWER_TOO_LARGE|MANIFEST_FALLBACK|QUOTA_EXCEEDED|KEY_INVALID|PAYMENT_REQUIRED)\]/;
const mockErrorMarker = (prompt: string): string | null =>
  MOCK_ERROR_MARKER.exec(prompt)?.[1] ?? null;
const MOCK_TERMINAL_ERRORS = new Set(["PARTIAL_RESPONSE", "ANSWER_TOO_LARGE"]);
function mockErrorMessage(code: string, p: Provider): string {
  const messages: Record<string, string> = {
    NETWORK: `${p.name} 연결에 실패했습니다. (모의 오류 연습)`,
    TIMEOUT: `${p.name} 응답이 시간 안에 오지 않았습니다. (모의 오류 연습)`,
    PROVIDER_ERROR: `${p.name}가 오류를 돌려줬습니다. (모의 오류 연습)`,
    EMPTY_RESPONSE: `${p.name}가 빈 답변을 줬습니다. (모의 오류 연습)`,
    PARTIAL_RESPONSE: `${p.name} 답변이 도중 끊겼습니다. 부분수신 뒤에는 다른 AI로 전환하지 않습니다. (모의 오류 연습)`,
    ANSWER_TOO_LARGE: `${p.name} 답변이 상한(100000자)을 넘어 중단했습니다. 중복 한도를 막기 위해 다른 AI로 전환하지 않습니다. 상한까지의 부분 답변만 표시하며 기록 본문에는 남지 않으니 필요하면 복사·파일 저장을 해 주세요. (모의 오류 연습)`,
    QUOTA_EXCEEDED: "오늘 무료 한도에 걸렸습니다. (모의 오류 연습)",
    KEY_INVALID: `${p.name} 키가 유효하지 않습니다. (모의 오류 연습)`,
    PAYMENT_REQUIRED: `${p.name} 결제 확인이 필요합니다. (모의 오류 연습)`,
  };
  return `${code}:${messages[code] ?? "모의 오류 연습입니다."}`;
}
/** 한도 계수 단일 지점: 오늘 횟수·rpd 사용량·분당 창 기록을
 * 함께 올려 quota_get 전 차원이 같은 원본을 봅니다. */
const mockCallLog: Array<{ provider: string; atMs: number }> = [];
function mockCountCall(p: Provider): void {
  p.today_count += 1;
  p.rpd_used = (p.rpd_used ?? p.today_count - 1) + 1;
  mockCallLog.push({ provider: p.id, atMs: Date.now() });
}

/* 질문 상한·분야 코드 검증 흉내: 백엔드 validate_prompt_len/resolve_specialty와
   같은 100,000자(유니코드 문자 수) 상한·오류 코드를 씁니다. */
const MOCK_MAX_PROMPT_CHARS = 100_000;
function mockValidatePromptLen(prompt: string): void {
  if (mockCharsExceed(prompt.trim(), MOCK_MAX_PROMPT_CHARS))
    throw new Error(`INVALID_INPUT:질문이 너무 깁니다. ${MOCK_MAX_PROMPT_CHARS}자 이하로 줄여 주세요.`);
}
/* 입력 총량 상한(EQ2 결함14): 백엔드 MAX_TOTAL_INPUT_CHARS와
   같은 200,000자(질문+첨부 결합본+맥락). 상한까지만 셉니다. */
const MOCK_MAX_TOTAL_INPUT_CHARS = 200_000;
function mockValidateTotalInput(parts: string[]): void {
  let total = 0;
  for (const part of parts) {
    total += mockCharsCapped(part, MOCK_MAX_TOTAL_INPUT_CHARS - total);
    if (total > MOCK_MAX_TOTAL_INPUT_CHARS)
      throw new Error(`INVALID_INPUT:입력 총량(질문+첨부+이전 대화)이 상한 ${MOCK_MAX_TOTAL_INPUT_CHARS}자를 넘습니다. 첨부를 줄이거나 새 대화를 시작해 주세요.`);
  }
}
/* confirmed_providers 검증(EQ2 결함14): 백엔드와 같은 형식·
   개수 상한. 미제출(undefined/null)은 null로 돌려줍니다. */
function mockValidateConfirmedProviders(raw: unknown): string[] | null {
  if (raw === undefined || raw === null) return null;
  if (!Array.isArray(raw) || raw.length > 32
      || raw.some((id) => typeof id !== "string" || !id
        || id.length > 64 || !/^[A-Za-z0-9_-]+$/.test(id)))
    throw new Error("INVALID_INPUT:확인 대상 업체 목록 형식이 올바르지 않습니다. 다시 보내 주세요.");
  return raw as string[];
}
function mockResolveSpecialty(raw: unknown, classified: ClassifyResult): string {
  if (raw === undefined || raw === null || raw === "" || raw === "auto")
    return classified.code;
  if (typeof raw !== "string" || !FALLBACK_SPECIALTIES.some(([c]) => c === raw))
    throw new Error("INVALID_INPUT:모르는 분야 코드입니다. 분야 목록에서 골라 주세요.");
  return raw;
}
let mockStreamSeq = 0;
const mockCancelledStreams = new Set<string>();
/** 동시 전송 합산 상한(백엔드 MAX_CONCURRENT_STREAMS=2와 동일). */
const MOCK_MAX_STREAMS = 2;
const mockActiveStreams = new Set<string>();
const mockActiveSends = new Set<string>();
const mockCancelledSends = new Set<string>();
/** 모의 스트리밍(RR 결함3·14·16): 순위 1위 후보가 그대로
 * 성공하고, 오류 연습 표식이 있을 때만 실패·전환합니다.
 * 취소 이벤트 업체는 실제 시도 중이던 업체이며(시도 전
 * 취소는 업체 없음), 취소·실패는 세션 맥락·턴을 늘리지
 * 않습니다. 성공만 세션 finish로 고정 업체를 갱신합니다. */
async function mockStreamRun(requestId: string, prompt: string,
  specialty: string, attachments: Attachment[],
  snapshot: MockSessionSnapshot | null, eligible: Provider[],
  confidence: number | null): Promise<void> {
  const alive = (): boolean => !mockCancelledStreams.has(requestId);
  const marker = mockErrorMarker(prompt);
  let current: Provider | null = null;
  let settled = false;
  const emitCancelled = (): void => {
    if (settled) return;
    settled = true;
    if (current) {
      pushMockHistory(current, specialty, "cancelled");
      mockRecordRouting(requestId, specialty, current.id,
        "cancelled", 0, confidence);
    } else {
      mockRecordRouting(requestId, specialty, null,
        "blocked", 0, confidence);
    }
    mockSessionAbort(snapshot);
    mockEmitStream({ request_id: requestId, type: "error",
      provider: current?.id ?? null, text: null,
      message: "CANCELLED:전송을 취소했습니다.", specialty,
      label: specialtyLabel(specialty),
      model: current?.model ?? null, finish_reason: null });
  };
  await delay(250);
  if (!alive()) { emitCancelled(); return; }
  const candidates = eligible.slice(0, 4);
  for (let index = 0; index < candidates.length; index++) {
    const provider = candidates[index] as Provider;
    current = provider;
    const startedAt = Date.now();
    mockCountCall(provider);
    mockEmitStream({ request_id: requestId, type: "attempt",
      provider: provider.id, text: null,
      message: "답변을 받는 중입니다.", specialty,
      label: specialtyLabel(specialty), model: provider.model,
      finish_reason: null });
    const failsHere = marker !== null && index === 0;
    if (failsHere && marker !== "PARTIAL_RESPONSE"
        && marker !== "ANSWER_TOO_LARGE") {
      await delay(300);
      if (!alive()) { emitCancelled(); return; }
      const latency = Date.now() - startedAt;
      pushMockHistory(provider, specialty, "failed");
      mockRecordRouting(requestId, specialty, provider.id,
        "failed", latency, confidence);
      const hasNext = index + 1 < candidates.length
        && !MOCK_TERMINAL_ERRORS.has(marker as string);
      mockEmitStream({ request_id: requestId, type: "attempt",
        provider: provider.id, text: null,
        message: mockErrorMessage(marker as string, provider)
          + (hasNext ? " 다음 후보로 넘어갑니다." : ""),
        specialty, label: specialtyLabel(specialty),
        model: provider.model, finish_reason: null });
      if (hasNext) { await delay(250); continue; }
      settled = true;
      mockSessionAbort(snapshot);
      mockEmitStream({ request_id: requestId, type: "error",
        provider: provider.id, text: null,
        message: mockErrorMessage(marker as string, provider),
        specialty, label: specialtyLabel(specialty),
        model: provider.model, finish_reason: null });
      return;
    }
    const attachNote = attachments.length
      ? `\n첨부 파일 ${attachments.length}개(${attachments.map((a) => a.name).join(", ")})를 함께 받았습니다. 첨부 본문은 기록에 저장하지 않습니다.`
      : "";
    const turnNote = snapshot
      ? `\n이어묻기 ${snapshot.turn}번째 질문입니다(대화 id 유지).` : "";
    const full = `모의 스트리밍 답변입니다. 실제 AI 호출은 하지 않았습니다.\n\n질문: ${prompt.slice(0, 200)}\n분야: ${specialtyLabel(specialty)}로 판정했습니다. 실제 프로그램에서는 ${provider.name}(${provider.model})의 답변이 글자 단위로 실시간 표시됩니다.${turnNote}${attachNote}`;
    const partial = failsHere
      ? full.slice(0, Math.max(28, Math.floor(full.length / 3))) : full;
    for (let i = 0; i < partial.length; i += 14) {
      if (!alive()) { emitCancelled(); return; }
      mockEmitStream({ request_id: requestId, type: "delta",
        provider: provider.id, message: null,
        text: partial.slice(i, i + 14), specialty,
        label: specialtyLabel(specialty), model: provider.model,
        finish_reason: null });
      await delay(90);
    }
    if (!alive()) { emitCancelled(); return; }
    const latency = Date.now() - startedAt;
    if (failsHere) {
      // 부분수신·상한 초과는 전환 없이 실패로 마감합니다.
      settled = true;
      pushMockHistory(provider, specialty, "failed");
      mockRecordRouting(requestId, specialty, provider.id,
        "failed", latency, confidence);
      mockSessionAbort(snapshot);
      mockEmitStream({ request_id: requestId, type: "error",
        provider: provider.id, text: null,
        message: mockErrorMessage(marker as string, provider),
        specialty, label: specialtyLabel(specialty),
        model: provider.model,
        finish_reason: marker === "ANSWER_TOO_LARGE"
          ? "answer_too_large" : null });
      return;
    }
    settled = true;
    pushMockHistory(provider, specialty, "success");
    mockRecordRouting(requestId, specialty, provider.id,
      "success", latency, confidence);
    mockSessionFinish(snapshot, prompt, provider.id, full, true);
    // 엄격 계약(StreamEventPayload)에 conversation_id는 없습니다.
    // 대화 id는 chat_stream_start 응답으로만 돌려줍니다.
    mockEmitStream({ request_id: requestId, type: "done",
      provider: provider.id, text: null,
      message: "답변을 모두 받았습니다.", specialty,
      label: specialtyLabel(specialty), model: provider.model,
      finish_reason: "stop" });
    return;
  }
}
/* 중량 읽기 명령군 동시성 상한 흉내(AU2): 백엔드 ipc_gate와 같은
   실행+대기 합계 상한을 넘으면 SESSION_BUSY로 즉시 거부합니다.
   모의는 대기 큐를 따로 두지 않고 진행 중 개수로만 셉니다. */
const MOCK_HEAVY_GROUPS: Record<string, [string, number, string?]> = {
  classify: ["classify", 6], route_preview: ["classify", 6],
  provider_list: ["read", 12], quota_get: ["read", 12], routing_stats: ["read", 12],
  history_snapshot: ["read", 12], settings_get: ["read", 12],
  onboarding_get: ["read", 12], memory_get: ["read", 12], mcp_list: ["read", 12],
  skill_list: ["skill", 6], skill_read: ["skill", 6],
  sensitive_scan: ["scan", 6], eval_run: ["eval", 2], ollama_detect: ["ollama", 3],
  provider_set_key: ["provider-write", 6], provider_delete_key: ["provider-write", 6],
  onboarding_set: ["write", 6], history_delete_one: ["write", 6],
  history_clear: ["write", 6], memory_correct: ["write", 6],
  memory_preference_delete: ["write", 6], memory_delete: ["write", 6],
  memory_clear: ["write", 6], settings_set: ["write", 6],
  mcp_set_allowed: ["write", 6], conversation_clear: ["write", 6],
  // 전송군(EQ2 결함1): 실행 4+대기 0, 초과 즉시 STREAM_LIMIT.
  provider_test: ["send", 4, "STREAM_LIMIT"],
  chat_send: ["send", 4, "STREAM_LIMIT"],
  chat_stream_start: ["send", 4, "STREAM_LIMIT"],
  app_close_after_cancel: ["close", 1],
};
/* IPC 인자 타입 강제(RR 결함11): 백엔드 commands.rs 역직렬화와
   같은 필수·선택·타입을 강제합니다. 숫자·배열 prompt를 문자열로
   바꾸거나, 비배열 attachments를 빈 첨부로 강등하거나, 숫자
   key를 저장하거나, mode 생략을 auto로 보지 않습니다.
   s=필수 문자열 S=선택 문자열 b=필수 bool B=선택 bool
   i=필수 정수 I=선택 정수 a=선택 첨부 배열 v=선택 문자열 배열 */
const MOCK_ARG_SPECS: Record<string, Record<string, string>> = {
  provider_set_key: { provider: "s", key: "s", base_url: "S", model: "S",
    billing_confirm: "B", force: "B", expected_last4: "S",
    expected_key_state: "S" },
  provider_delete_key: { provider: "s", confirm: "b", force: "B",
    expected_last4: "S", expected_key_state: "S" },
  provider_test: { provider: "s", confirm: "B" },
  classify: { prompt: "s" },
  route_preview: { prompt: "s", specialty: "S" },
  chat_send: { prompt: "s", specialty: "S", mode: "s", confirm: "b",
    attachments: "a", sensitive_confirm: "B",
    sensitive_context_confirm: "B", conversation_id: "S",
    request_id: "S", confirmed_providers: "v" },
  chat_stream_start: { prompt: "s", specialty: "S", confirm: "b",
    attachments: "a", sensitive_confirm: "B",
    sensitive_context_confirm: "B", conversation_id: "S" },
  chat_cancel: { request_id: "s" },
  app_close_after_cancel: { confirm: "b" },
  sensitive_scan: { prompt: "s" },
  history_delete_one: { id: "i", confirm: "b" },
  history_clear: { confirm: "b", expected_total: "I",
    expected_max_id: "I" },
  settings_set: { theme: "S", save_body: "B", mock_mode: "B",
    privacy_first: "B", developer_mode: "B" },
  onboarding_set: { done: "B", step: "I", provider: "S" },
  memory_correct: { from_code: "s", to_code: "s", once_key: "S" },
  memory_preference_delete: { code: "s", confirm: "b" },
  memory_delete: { id: "i", confirm: "b" },
  memory_clear: { confirm: "b" },
  mcp_set_allowed: { id: "s", allowed: "b" },
  skill_list: { root: "s" },
  skill_read: { root: "s", id: "s" },
  routing_stats: { days: "I" },
  conversation_clear: { conversation_id: "S", confirm_all: "B" },
};
function mockValidateArgs(cmd: string, args: Record<string, unknown>): void {
  const spec = MOCK_ARG_SPECS[cmd];
  if (!spec) return;
  const bad = (key: string): Error => new Error(
    `INVALID_INPUT:명령 인자(${key}) 형식이 올바르지 않습니다. 다시 시도해 주세요.`);
  for (const [key, kind] of Object.entries(spec)) {
    const value = args[key];
    const optional = "SB Iav".includes(kind);
    if (value === undefined || value === null) {
      if (!optional) throw bad(key);
      continue;
    }
    if ((kind === "s" || kind === "S") && typeof value !== "string")
      throw bad(key);
    else if ((kind === "b" || kind === "B") && typeof value !== "boolean")
      throw bad(key);
    else if ((kind === "i" || kind === "I")
        && (typeof value !== "number" || !Number.isSafeInteger(value)))
      throw bad(key);
    else if (kind === "v"
        && (!Array.isArray(value)
          || value.some((x) => typeof x !== "string")))
      throw bad(key);
    else if (kind === "a") {
      if (!Array.isArray(value)) throw bad(key);
      for (const item of value) {
        if (!item || typeof item !== "object" || Array.isArray(item)
            || typeof (item as Attachment).name !== "string"
            || typeof (item as Attachment).text !== "string")
          throw bad(key);
      }
    }
  }
}
const mockHeavyActive = new Map<string, number>();
export async function mockInvoke(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  mockValidateArgs(cmd, args);
  const heavy = MOCK_HEAVY_GROUPS[cmd];
  if (heavy) {
    const [group, cap, code] = heavy;
    const active = mockHeavyActive.get(group) ?? 0;
    if (active >= cap)
      throw new Error(code === "STREAM_LIMIT"
        ? "STREAM_LIMIT:지금 동시에 진행 중인 전송이 많습니다. 진행 중인 전송이 끝난 뒤 다시 보내 주세요."
        : "SESSION_BUSY:같은 종류의 요청이 이미 많이 진행 중입니다. 잠시 뒤 다시 시도해 주세요.");
    mockHeavyActive.set(group, active + 1);
    try {
      return await mockInvokeInner(cmd, args);
    } finally {
      mockHeavyActive.set(group, (mockHeavyActive.get(group) ?? 1) - 1);
    }
  }
  return mockInvokeInner(cmd, args);
}
/** 확인 결합 CAS 흉내(EA2, EW2 결함1 부분 결합 정의): 보낸
 * 필드만 각각 결합합니다. key_state만 보내면 상태만, last4만
 * 보내면 끝자리만 대조하고, 보내지 않은(null/생략) 필드는
 * 대조하지 않습니다. 형식 오류는 백엔드처럼 뭉개지 않고
 * 필드별 형식 오류로 거부합니다. */
/* 업체 테스트 실패 연습(RR 결함8): 키에 mockfail을 넣어
   등록하면 그 업체 테스트가 kind=failed로 끝납니다.
   키 원문은 보관하지 않고 업체 id만 기억합니다. */
const mockTestFailProviders = new Set<string>();
function mockCheckExpectedKey(
  p: { name: string; last4: string | null; key_state?: string },
  args: Record<string, unknown>,
): void {
  const expectedState = args.expected_key_state;
  if (expectedState !== undefined && expectedState !== null) {
    if (typeof expectedState !== "string"
        || !["saved", "missing", "orphan", "mismatch", "none", "unknown"]
          .includes(expectedState))
      throw new Error(`INVALID_INPUT:${p.name}의 확인 상태(expected_key_state) 형식이 올바르지 않습니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인한 뒤 다시 시도해 주세요.`);
    const currentState = p.key_state ?? (p.last4 ? "saved" : "none");
    if (expectedState !== currentState)
      throw new Error(`INVALID_INPUT:${p.name}의 키 상태가 확인 창을 본 뒤 바뀌었습니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인하고 다시 시도해 주세요.`);
  }
  const expectedLast4 = args.expected_last4;
  if (expectedLast4 !== undefined && expectedLast4 !== null) {
    // 백엔드 sanitize_last4와 같은 형식: 정확히 4자, 공백·제어·서식 문자 없음.
    if (typeof expectedLast4 !== "string" || [...expectedLast4].length !== 4
        || /\s/.test(expectedLast4) || /[\u0000-\u001f\u007f]/.test(expectedLast4)
        || MOCK_CF_RE.test(expectedLast4))
      throw new Error(`INVALID_INPUT:${p.name}의 확인 끝자리(expected_last4) 형식이 올바르지 않습니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인한 뒤 다시 시도해 주세요.`);
    if (expectedLast4 !== (p.last4 ?? null))
      throw new Error(`INVALID_INPUT:${p.name}의 저장 키가 확인 창을 본 뒤 바뀌었습니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인하고 다시 시도해 주세요.`);
  }
}
async function mockInvokeInner(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  await delay(180);
  switch (cmd) {
    case "app_get_info":
      return { version: APP_VERSION, os: "미리보기", mock: true, mock_env: false, manifest_warning: null, classifier_degraded: false, db_repair_warning: null } satisfies AppInfo;
    case "fields_list":
      // 미리보기에서는 내장 폴백 표를 fields IPC 응답처럼 돌려줍니다.
      return FALLBACK_SPECIALTIES.map(([code, label]) => ({ code, label }));
    case "provider_list": {
      const list = structuredClone(mockProviders);
      for (const p of list) {
        // 백엔드 key_state 흉내(FI 감사): 모의 데이터는 표시·키가
        // 어긋난 상태를 만들지 않으므로 last4 유무로 정합니다.
        p.key_state = p.last4 ? "saved" : "none";
        if (p.cooldown_until && !mockCooldownActive(p.cooldown_until))
          p.cooldown_until = null; // 만료 쿨다운은 백엔드처럼 null 전달
        const excluded = mockExcluded(p);
        p.excluded_kind = excluded?.kind ?? null;
        p.excluded_reason = excluded?.reason ?? null;
      }
      return list;
    }
    case "provider_set_key": {
      const p = mockProviders.find((x) => x.id === args.provider);
      if (!p) throw new Error("INVALID_INPUT:모르는 업체입니다. 업체 목록에서 골라 주세요.");
      // 모의 모드에서는 실제 키를 바꾸지 않습니다(백엔드
      // reject_mock_key_change 거울, RR 결함10).
      if (mockSettings.mock_mode && mockSettings.developer_mode)
        throw new Error("MOCK_MODE_BLOCKED:모의 모드에서는 실제 키를 저장하지 않습니다. 실제 저장 키와 연결 표시는 그대로입니다. 모의 모드를 끈 뒤 다시 시도해 주세요.");
      // 백엔드 검사 순서(EW2 결함8): billing → 키 형식 → CAS →
      // 주소·모델·가드·빈 키 → force(백업 단계).
      if (p.id !== "ollama" && args.billing_confirm !== true)
        throw new Error("BILLING_CONFIRM_REQUIRED:결제 확인이 없어 키를 저장하지 않았습니다.");
      const key = String(args.key ?? "").trim();
      // 백엔드와 같은 길이·문자 검증(AU2). 원문은 오류에 넣지 않습니다.
      if (new TextEncoder().encode(key).length > 4096 || /\s/.test(key)
          || /[\u0000-\u001f\u007f]/.test(key) || MOCK_CF_RE.test(key))
        throw new Error(`INVALID_INPUT:${p.name}의 API 키 형식이 올바르지 않습니다. 키 안의 공백·제어문자를 빼고 붙여넣어 주세요. 앞뒤 공백은 자동으로 지웁니다. (최대 4096바이트, 키 안 공백·제어문자 불가)`);
      mockCheckExpectedKey(p, args);
      // 실제 백엔드 순서: 주소·모델 확정(빈 입력은 기존값 유지) → 빈 엔드포인트
      // INVALID_INPUT → 호스트 검사 → 모델 허용목록 검사 → 키 검사.
      // 검사를 통과한 경우에만 상태를 바꿉니다(차단 시 connected 유지).
      const base = (typeof args.base_url === "string" && args.base_url.trim())
        ? args.base_url.trim() : p.base_url;
      const model = (typeof args.model === "string" && args.model.trim())
        ? args.model.trim() : p.model;
      if (new TextEncoder().encode(base).length > 2048 || /\s/.test(base)
          || /[\u0000-\u001f\u007f]/.test(base) || MOCK_CF_RE.test(base))
        throw new Error(`INVALID_INPUT:${p.name}의 API 주소 형식이 올바르지 않습니다. 주소를 확인해 주세요. 앞뒤 공백은 자동으로 지웁니다. (최대 2048바이트, 주소 안 공백·제어문자 불가)`);
      if ([...model].length > 200 || !/^[A-Za-z0-9._\/:@+~-]*$/.test(model))
        throw new Error(`INVALID_INPUT:${p.name}의 모델명 형식이 올바르지 않습니다. 모델명을 확인해 주세요. (최대 200자, 영문·숫자와 . _ - / : @ + ~만 가능)`);
      if (!base || !model)
        throw new Error(`INVALID_INPUT:${p.name}은(는) API 주소와 모델명을 함께 입력해야 합니다.`);
      mockCheckBaseUrl(p, base);
      mockCheckModel(p, base, model);
      if (!key && p.id !== "ollama") throw new Error(`INVALID_INPUT:${p.name}의 API 키가 비어 있습니다.`);
      // 백엔드 force 전용 조건 강제 흉내(DI2): 모의에는 unknown
      // 상태가 없으므로 force=true는 항상 거부합니다.
      if (args.force === true)
        throw new Error(`INVALID_INPUT:${p.name}은(는) 지금 키 저장소를 읽을 수 있어 강제 변경 대상(읽기 실패 지속 상태)이 아닙니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인한 뒤 강제 없이 다시 시도해 주세요.`);
      p.base_url = base;
      p.model = model;
      p.base_url_saved = true;
      p.model_saved = true;
      p.connected = true;
      // 백엔드 save_key_meta처럼 키 재등록은 비활성·쿨다운을 풉니다(EW2 결함8).
      p.disabled_reason = null;
      p.cooldown_until = null;
      // 백엔드 last4와 같은 기준(FI 감사): 8자 이하는 전부 가립니다.
      p.last4 = !key ? null : [...key].length <= 8 ? "****" : [...key].slice(-4).join("");
      p.key_state = key ? "saved" : "none";
      if (key.includes("mockfail")) mockTestFailProviders.add(p.id);
      else mockTestFailProviders.delete(p.id);
      // 백엔드 사후 검증과 같은 기준(EW2 결함4): ****는 확정 불가라 verified=false.
      return { connected: true, last4: p.last4, verified: p.last4 !== "****" };
    }
    case "ollama_detect":
      // 미리보기 모의 감지 결과입니다. 실제 로컬 호출은 하지 않았습니다.
      return { running: true, models: ["qwen3:8b"], models_truncated: false,
        cloud_excluded: 0, version: null, mock: true,
        message: "미리보기 모의 결과입니다. 실제 로컬 호출은 하지 않았습니다." } satisfies OllamaDetect;
    case "provider_delete_key": {
      // 백엔드 검사 순서(EW2 결함8): confirm → 업체 존재 → CAS → force.
      if (args.confirm !== true)
        throw new Error("INVALID_INPUT:연결 해제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.");
      const p = mockProviders.find((x) => x.id === args.provider);
      if (!p) throw new Error("INVALID_INPUT:모르는 업체입니다. 업체 목록에서 골라 주세요.");
      if (mockSettings.mock_mode && mockSettings.developer_mode)
        throw new Error("MOCK_MODE_BLOCKED:모의 모드에서는 실제 키를 삭제하지 않습니다. 실제 저장 키와 연결 표시는 그대로입니다. 모의 모드를 끈 뒤 다시 시도해 주세요.");
      mockCheckExpectedKey(p, args);
      // 백엔드 force 전용 조건 강제 흉내(DI2): 모의에는 unknown
      // 상태가 없으므로 force=true는 항상 거부합니다.
      if (args.force === true)
        throw new Error(`INVALID_INPUT:${p.name}은(는) 지금 키 저장소를 읽을 수 있어 강제 변경 대상(읽기 실패 지속 상태)이 아닙니다. 아무것도 바꾸지 않았습니다. 목록을 새로 확인한 뒤 강제 없이 다시 시도해 주세요.`);
      mockTestFailProviders.delete(p.id);
      const hadKey = !!p.last4;
      p.connected = false; p.last4 = null; p.key_state = "none";
      // 백엔드 clear_key_meta처럼 비활성·쿨다운 표시도 지웁니다(EW2 결함8).
      p.disabled_reason = null;
      p.cooldown_until = null;
      // 백엔드 clear_key_meta처럼 키 표시만 지우고 저장 주소·모델은 남깁니다.
      // 원래 키가 없었으면 deleted로 단정하지 않습니다(EA2).
      return { connected: false, key_deleted: hadKey,
        key_delete_state: hadKey ? "deleted" : "absent" };
    }
    case "provider_test": {
      // 백엔드 순서(RR 결함8·16): 업체 존재 → 미연결 →
      // 조건부 확인 → 제외(가드·비활성·쿨다운·한도) 차단 →
      // 슬롯 → 호출. 모든 경로를 라우팅 기록에 남기고, 실제
      // 시도한 성공·실패만 한도를 계수합니다. 지연은 실측값입니다.
      const p = mockProviders.find((x) => x.id === args.provider);
      if (!p) throw new Error("INVALID_INPUT:모르는 업체입니다. 업체 목록에서 골라 주세요.");
      const testRequestId = mockNextRequestId("test");
      const recordTest = (kind: string, latency: number): void =>
        mockRecordRouting(testRequestId, "provider_test", p.id,
          kind, latency, null);
      if (!p.connected) {
        recordTest("blocked", 0);
        throw new Error(`NOT_CONNECTED:${p.name}에 키가 연결되지 않았습니다. 먼저 키를 등록해 주세요.`);
      }
      if (p.conditional && args.confirm !== true) {
        recordTest("blocked", 0);
        throw mockBlockedConfirmable(`${p.name}은(는) 무료가 보장되지 않는 조건부 업체입니다. 테스트 호출도 비용이 생길 수 있어 확인(confirm)해야 합니다.`);
      }
      const excluded = mockExcluded(p);
      if (excluded?.kind === "guard_blocked") {
        recordTest("blocked", 0);
        throw mockBlocked(excluded.reason);
      }
      if (excluded?.kind === "disabled") {
        recordTest("blocked", 0);
        return { ok: false, kind: "blocked", error_code: excluded.error_code, latency_ms: 0, model: p.model, message: `비활성 상태라 테스트 호출을 하지 않았습니다. ${mockDisabledReason(p.disabled_reason as string).message} 키를 다시 등록하면 풀립니다.` };
      }
      if (excluded?.kind === "cooldown") {
        recordTest("blocked", 0);
        return { ok: false, kind: "blocked", error_code: "QUOTA_EXCEEDED", latency_ms: 0, model: p.model, message: `한도 쿨다운 중이라 테스트 호출을 하지 않았습니다. ${mockFormatCooldownUntil(p.cooldown_until as string)} 이후 다시 시도할 수 있습니다.` };
      }
      if (excluded?.kind === "quota_exceeded") {
        recordTest("blocked", 0);
        return { ok: false, kind: "blocked", error_code: "QUOTA_EXCEEDED", latency_ms: 0, model: p.model, message: "한도에 도달했거나 토큰 여유분이 부족해 테스트 호출을 하지 않았습니다. 한도가 다시 채워진 뒤 시도해 주세요." };
      }
      // 실제 호출 직전 비용가드와 같은 검사: 유료·미허용 모델/주소는 오류로 차단.
      try {
        mockCheckCall(p, p.base_url, p.model, args.confirm === true);
      } catch (e) {
        recordTest("blocked", 0);
        throw e;
      }
      mockAcquireSlots(1);
      try {
        const startedAt = Date.now();
        await delay(140 + (p.id.length * 37) % 160);
        const latencyMs = Date.now() - startedAt;
        mockCountCall(p);
        if (mockTestFailProviders.has(p.id)) {
          recordTest("failed", latencyMs);
          return { ok: false, kind: "failed", error_code: "NETWORK",
            latency_ms: latencyMs, model: p.model,
            message: `NETWORK:${p.name} 연결에 실패했습니다. (모의 오류 연습: mockfail 키)` };
        }
        recordTest("success", latencyMs);
        return { ok: true, kind: "success", error_code: null,
          latency_ms: latencyMs, model: p.model,
          message: "모의 연결 테스트 성공(실제 호출 없음)" };
      } finally {
        mockReleaseSlots(1);
      }
    }
    case "classify": {
      const prompt = String(args.prompt ?? "");
      mockValidatePromptLen(prompt);
      if (!prompt.trim()) throw new Error("INVALID_INPUT:질문이 비어 있습니다.");
      return mockClassify(prompt);
    }
    case "route_preview": {
      const prompt = String(args.prompt ?? "");
      // 분야 코드 저비용 선검사(EQ2 결함3, 백엔드와 같은 순서).
      if (typeof args.specialty === "string" && args.specialty
          && args.specialty !== "auto"
          && !FALLBACK_SPECIALTIES.some(([c]) => c === args.specialty))
        throw new Error("INVALID_INPUT:모르는 분야 코드입니다. 분야 목록에서 골라 주세요.");
      mockValidatePromptLen(prompt);
      if (!prompt.trim()) throw new Error("INVALID_INPUT:질문이 비어 있습니다.");
      const c = mockClassify(prompt);
      const code = mockResolveSpecialty(args.specialty, c);
      return { specialty: code, label: specialtyLabel(code), tags: c.tags, candidates: mockCandidates(code, c.tags), classify: c } satisfies RoutePreviewFull;
    }
    case "chat_send": {
      // 백엔드 prepare_chat+execute 거울(RR 결함2~5·11·15·16):
      // 저비용 형식 → 첨부·질문·총량·민감(현재문) → 분류(표본)
      // → 세션 시작(분야 고정·BUSY) → 맥락 민감 → 순위·고정
      // 업체 → 비교 확인/대상 → 슬롯 → 실행. 성공만 세션
      // finish(비교는 업체 고정 안 함), 그 외 abort입니다.
      const confirmedProviders = mockValidateConfirmedProviders(
        args.confirmed_providers);
      let sendRequestId = "";
      if (args.request_id !== undefined && args.request_id !== null) {
        sendRequestId = args.request_id as string;
        if (!sendRequestId || sendRequestId.length > 128
            || !sendRequestId.startsWith("send-")
            || !/^[A-Za-z0-9_-]+$/.test(sendRequestId))
          throw new Error("INVALID_INPUT:전송 식별자 형식이 올바르지 않습니다. 다시 보내 주세요.");
      }
      if (args.mode !== "auto" && args.mode !== "compare")
        throw new Error("INVALID_INPUT:모르는 사용 방식입니다. auto 또는 compare 중 하나를 골라 주세요.");
      if (typeof args.specialty === "string" && args.specialty
          && args.specialty !== "auto"
          && !FALLBACK_SPECIALTIES.some(([c]) => c === args.specialty))
        throw new Error("INVALID_INPUT:모르는 분야 코드입니다. 분야 목록에서 골라 주세요.");
      const conversationId = mockValidateConversationId(
        args.conversation_id);
      const attachments = mockValidateAttachments(args.attachments);
      const prompt = (args.prompt as string).trim()
        || (attachments.length ? "첨부한 파일을 읽고 핵심을 정리해 주세요." : "");
      if (!prompt) throw new Error("INVALID_INPUT:질문이 비어 있습니다.");
      mockValidatePromptLen(prompt);
      const combinedPrompt = mockCombinePrompt(prompt, attachments);
      mockValidateTotalInput([combinedPrompt]);
      mockEnforceSensitive(combinedPrompt,
        args.sensitive_confirm, false);
      const classified = mockClassify(prompt);
      const resolvedCode = mockResolveSpecialty(args.specialty, classified);
      const explicitSpecialty = typeof args.specialty === "string"
        && args.specialty !== "";
      const snapshot = conversationId
        ? mockSessionBegin(conversationId, resolvedCode, explicitSpecialty)
        : null;
      const code = snapshot?.specialty ?? resolvedCode;
      const confidence = classified.learned_flip
        ? null : classified.confidence;
      const requestId = sendRequestId || mockNextRequestId("chat");
      let slots = 0;
      try {
        if (snapshot?.contextText) {
          mockEnforceSensitive(snapshot.contextText,
            args.sensitive_context_confirm, true);
          mockValidateTotalInput([snapshot.contextText, combinedPrompt]);
        }
        const ranked = mockRankProviders(code, classified.tags);
        const marker = mockErrorMarker(prompt);
        const attachNote = attachments.length
          ? `\n첨부 파일 ${attachments.length}개(${attachments.map((a) => a.name).join(", ")})를 함께 받았습니다. 첨부 본문은 기록에 저장하지 않습니다.`
          : "";
        const turnNote = snapshot
          ? `\n이어묻기 ${snapshot.turn}번째 질문입니다(대화 id 유지).` : "";
        const mkAnswer = (p: Provider, latency: number): Answer => ({
          provider: p.id, name: p.name, model: p.model,
          latency_ms: latency, finish_reason: "stop",
          text: `모의 답변입니다. 실제 AI 호출은 하지 않았습니다.\n\n질문: ${prompt.slice(0, 200)}\n분야: ${specialtyLabel(code)}로 판정했습니다. 실제 프로그램에서는 ${p.name}(${p.model})의 답변이 여기에 표시됩니다.${turnNote}${attachNote}`,
        });
        if (args.mode === "compare") {
          if (args.confirm !== true)
            throw new Error("CONFIRM_REQUIRED:동시 비교는 연결된 AI 전부의 한도를 한 번에 씁니다. 확인 후 다시 보내 주세요.");
          const targets = ranked.filter((r) => r.provider.connected);
          if (!targets.length) {
            mockRecordRouting(requestId, code, null, "blocked", 0,
              confidence);
            throw new Error("NOT_CONNECTED:연결된 AI가 없습니다. 먼저 API 키를 하나 이상 등록해 주세요(업체 조건·결제수단 상태에 따라 과금될 수 있습니다).");
          }
          if (sendRequestId && mockActiveSends.has(sendRequestId))
            throw new Error("STREAM_LIMIT:같은 전송이 이미 진행 중입니다. 끝난 뒤 다시 보내 주세요.");
          slots = MOCK_MAX_STREAMS;
          mockAcquireSlots(slots);
          if (sendRequestId) mockActiveSends.add(sendRequestId);
          await delay(500); // 취소 요청이 닿을 시간(미리보기 흉내)
          if (sendRequestId && mockCancelledSends.has(sendRequestId)) {
            const firstCallable = targets.find((r) =>
              mockCallable(r.provider, true)
              && confirmedProviders !== null
              && confirmedProviders.includes(r.provider.id));
            if (firstCallable) {
              pushMockHistory(firstCallable.provider, code, "cancelled");
              mockRecordRouting(requestId, code,
                firstCallable.provider.id, "cancelled", 0, confidence);
            }
            throw new Error("CANCELLED:전송을 취소했습니다. 아직 시작하지 않은 업체는 호출하지 않았습니다.");
          }
          // 백엔드 execute 순서: 1차 순회(순위순)에서 미고지가
          // 제외 사유보다 먼저 blocked로 남고, 호출 대상은
          // 모아 두었다가 그 뒤에 결과 시도로 붙습니다.
          const attempts: Attempt[] = [];
          const callable: Provider[] = [];
          for (const { provider: p } of targets) {
            const undisclosed = confirmedProviders === null
              || !confirmedProviders.includes(p.id);
            if (undisclosed) {
              mockRecordRouting(requestId, code, p.id, "blocked", 0,
                confidence);
              attempts.push({
                provider: p.id, name: p.name, model: p.model,
                status: "blocked",
                message: confirmedProviders !== null
                  ? "확인 창에서 고지한 대상이 아니라 호출하지 않았습니다. 다시 보내면 확인 창에서 최신 대상을 다시 확인합니다."
                  : "확인 창에서 고지한 대상 목록이 있어야 호출할 수 있어 호출하지 않았습니다. 다시 보내면 확인 창에서 대상을 확인합니다.",
                error_code: null, latency_ms: 0,
              });
              continue;
            }
            if (!mockCallable(p, true)) {
              const excluded = mockExcluded(p);
              mockRecordRouting(requestId, code, p.id, "blocked", 0,
                confidence);
              attempts.push({
                provider: p.id, name: p.name, model: p.model,
                status: "blocked",
                message: excluded?.reason ?? "지금 호출할 수 없습니다.",
                error_code: excluded?.error_code ?? "QUOTA_EXCEEDED",
                latency_ms: 0,
              });
              continue;
            }
            callable.push(p);
          }
          const answers: Answer[] = [];
          for (const p of callable.slice(0, 11)) {
            const startedAt = Date.now();
            await delay(40 + (p.id.length * 29 + prompt.length) % 90);
            const latency = 500 + (Date.now() - startedAt);
            mockCountCall(p);
            if (marker !== null) {
              pushMockHistory(p, code, "failed");
              mockRecordRouting(requestId, code, p.id, "failed",
                latency, confidence);
              attempts.push({
                provider: p.id, name: p.name, model: p.model,
                status: "failed",
                message: mockErrorMessage(marker, p),
                error_code: marker, latency_ms: latency,
              });
              if (marker === "ANSWER_TOO_LARGE") {
                const partial = mkAnswer(p, latency);
                partial.finish_reason = "answer_too_large";
                answers.push(partial);
              }
              continue;
            }
            pushMockHistory(p, code, "success");
            mockRecordRouting(requestId, code, p.id, "success",
              latency, confidence);
            attempts.push({
              provider: p.id, name: p.name, model: p.model,
              status: "success", message: "답변 완료",
              error_code: null, latency_ms: latency,
            });
            answers.push(mkAnswer(p, latency));
          }
          // 전원 미고지·차단이면 답변 0건 성공 응답입니다
          // (백엔드 execute와 동일, RR 결함15).
          const sessionAnswer = answers.find((a) =>
            a.finish_reason !== "answer_too_large");
          if (sessionAnswer)
            mockSessionFinish(snapshot, prompt,
              sessionAnswer.provider, sessionAnswer.text, false);
          else
            mockSessionAbort(snapshot);
          return {
            specialty: code, label: specialtyLabel(code),
            tags: classified.tags, attempts, answers,
            conversation_id: conversationId,
          } satisfies ChatResult;
        }
        // auto: 순위+세션 고정 업체, 최대 4후보 순차 전환.
        const pinned = mockPinFirst(ranked, snapshot?.provider ?? null);
        const eligible = mockEligibleAuto(pinned).slice(0, 4);
        if (marker === "MANIFEST_FALLBACK") {
          mockRecordRouting(requestId, code, null, "blocked", 0,
            confidence);
          throw new Error("MANIFEST_FALLBACK:업체 정보(매니페스트) 검증 실패로 안전 폴백 격리 중인 업체를 차단했습니다. 다른 업체는 정상 사용할 수 있습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요. (모의 오류 연습)");
        }
        if (!eligible.length) {
          mockRecordRouting(requestId, code, null, "blocked", 0,
            confidence);
          throw mockNotConnectedError(ranked);
        }
        if (sendRequestId && mockActiveSends.has(sendRequestId))
          throw new Error("STREAM_LIMIT:같은 전송이 이미 진행 중입니다. 끝난 뒤 다시 보내 주세요.");
        slots = 1;
        mockAcquireSlots(slots);
        if (sendRequestId) mockActiveSends.add(sendRequestId);
        await delay(500); // 취소 요청이 닿을 시간(미리보기 흉내)
        if (sendRequestId && mockCancelledSends.has(sendRequestId)) {
          const first = eligible[0] as Provider;
          pushMockHistory(first, code, "cancelled");
          mockRecordRouting(requestId, code, first.id, "cancelled",
            0, confidence);
          throw new Error("CANCELLED:전송을 취소했습니다. 아직 시작하지 않은 업체는 호출하지 않았습니다.");
        }
        const attempts: Attempt[] = [];
        const answers: Answer[] = [];
        for (let index = 0; index < eligible.length; index++) {
          const p = eligible[index] as Provider;
          const startedAt = Date.now();
          await delay(50 + (p.id.length * 31 + prompt.length) % 110);
          const latency = 500 + (Date.now() - startedAt);
          mockCountCall(p);
          if (marker !== null && index === 0) {
            pushMockHistory(p, code, "failed");
            mockRecordRouting(requestId, code, p.id, "failed",
              latency, confidence);
            attempts.push({
              provider: p.id, name: p.name, model: p.model,
              status: "failed",
              message: mockErrorMessage(marker, p),
              error_code: marker, latency_ms: latency,
            });
            if (marker === "ANSWER_TOO_LARGE") {
              const partial = mkAnswer(p, latency);
              partial.finish_reason = "answer_too_large";
              answers.push(partial);
            }
            if (MOCK_TERMINAL_ERRORS.has(marker)) break;
            continue;
          }
          pushMockHistory(p, code, "success");
          mockRecordRouting(requestId, code, p.id, "success",
            latency, confidence);
          attempts.push({
            provider: p.id, name: p.name, model: p.model,
            status: "success", message: "답변 완료",
            error_code: null, latency_ms: latency,
          });
          answers.push(mkAnswer(p, latency));
          break;
        }
        const sessionAnswer = answers.find((a) =>
          a.finish_reason !== "answer_too_large");
        if (sessionAnswer)
          mockSessionFinish(snapshot, prompt,
            sessionAnswer.provider, sessionAnswer.text, true);
        else
          mockSessionAbort(snapshot);
        return {
          specialty: code, label: specialtyLabel(code),
          tags: classified.tags, attempts, answers,
          conversation_id: conversationId,
        } satisfies ChatResult;
      } catch (e) {
        // 성공 finish 뒤에는 이 경로에 오지 않습니다. 그 외
        // 모든 실패·취소는 세션 진행 표시를 풉니다.
        mockSessionAbort(snapshot);
        throw e;
      } finally {
        if (slots) mockReleaseSlots(slots);
        if (sendRequestId) {
          mockActiveSends.delete(sendRequestId);
          mockCancelledSends.delete(sendRequestId);
        }
      }
    }
    case "skill_list": {
      // 백엔드와 같은 존재 검사: 없는 폴더는 목록을 돌려주지 않습니다(AD2).
      const root = mockSkillRoot(args.root);
      return { root, skills: structuredClone(mockSkills), truncated: false,
        skipped_links: 0, skipped_unreadable: 0, skipped_bad_paths: 0 } satisfies SkillListResult;
    }
    case "skill_read": {
      // 백엔드 순서: 폴더 존재 검사가 스킬 id 검사보다 먼저입니다.
      mockSkillRoot(args.root);
      // id 검증 순서·오류 코드·문구는 백엔드 resolve_skill_path와
      // 같습니다(DV2): 형식 오류는 INVALID_INPUT, 탈출·깊이·파일명
      // 오류는 SKILL_PATH_BLOCKED로 가릅니다.
      // 앞뒤 공백을 trim으로 정규화하지 않는다(ES2, 백엔드와 동일).
      const skillId = String(args.id ?? "");
      if (!skillId || skillId !== skillId.trim()
          || [...skillId].length > 1024 || skillId.includes("\\")
          || /[\u0000-\u001f\u007f]/.test(skillId) || MOCK_CF_RE.test(skillId))
        throw new Error("INVALID_INPUT:스킬 식별자가 올바르지 않습니다. 목록을 다시 불러와 주세요.");
      const segments = skillId.split("/");
      if (segments.some((seg) => seg === ".." || seg === "." || seg === ""))
        throw new Error("SKILL_PATH_BLOCKED:스킬 폴더 밖의 파일은 읽을 수 없습니다.");
      if (segments.length > 7)
        throw new Error("SKILL_PATH_BLOCKED:스킬 폴더에서 너무 깊은 위치의 파일은 읽을 수 없습니다. 목록에서 골라 주세요.");
      if (!/^skill\.md$/i.test(segments[segments.length - 1] ?? ""))
        throw new Error("SKILL_PATH_BLOCKED:SKILL.md 파일만 읽을 수 있습니다. 스크립트 등 다른 파일은 실행·읽기 모두 하지 않습니다.");
      const item = mockSkills.find((x) => x.id === skillId);
      if (!item) throw new Error("SKILL_NOT_FOUND:선택한 스킬 파일을 찾지 못했습니다. 목록을 다시 불러와 주세요.");
      if (item.size_bytes > 65_536)
        throw new Error(`SKILL_TOO_LARGE:스킬 파일이 64KB를 넘어 붙일 수 없습니다. (지금 ${Math.ceil(item.size_bytes / 1024)}KB)`);
      // 오류 표시 연습 항목(RR 결함10): 백엔드와 같은 코드·문구.
      if (item.id.startsWith("broken-encoding/"))
        throw new Error("SKILL_INVALID_ENCODING:스킬 파일이 UTF-8 텍스트가 아니라 읽을 수 없습니다.");
      if (item.id.startsWith("unreadable/"))
        throw new Error("SKILL_READ_FAILED:스킬 파일을 열지 못했습니다: 모의 읽기 실패 연습");
      const body = `# ${item.title}\n\n모의 스킬 본문입니다. 실제 파일은 읽지 않았습니다.\n이 지침을 따르는 척만 하고 실제 AI 호출은 하지 않습니다.`;
      return { id: item.id, title: item.title, description: item.description,
        body, size_bytes: item.size_bytes, content_hash: item.content_hash,
        modified_unix_ms: item.modified_unix_ms,
        sensitive_found: mockSensitiveScan(body) } satisfies SkillBody;
    }
    case "sensitive_scan": {
      // 백엔드와 같은 상한 262,144자(CO2).
      const scanPrompt = String(args.prompt ?? "");
      if (mockCharsExceed(scanPrompt, 262_144))
        throw new Error("INVALID_INPUT:검사할 내용이 너무 깁니다. 262,144자 이하로 줄여 주세요.");
      return { found: mockSensitiveScan(scanPrompt) };
    }
    case "chat_stream_start": {
      // 백엔드 순서: 준비(검증·민감·분류·세션) → 맥락 민감
      // → 순위·고정 → 후보 없음 → 슬롯 1개 → 실행 스레드.
      if (typeof args.specialty === "string" && args.specialty
          && args.specialty !== "auto"
          && !FALLBACK_SPECIALTIES.some(([c]) => c === args.specialty))
        throw new Error("INVALID_INPUT:모르는 분야 코드입니다. 분야 목록에서 골라 주세요.");
      const conversationId = mockValidateConversationId(
        args.conversation_id);
      const attachments = mockValidateAttachments(args.attachments);
      const prompt = (args.prompt as string).trim()
        || (attachments.length ? "첨부한 파일을 읽고 핵심을 정리해 주세요." : "");
      if (!prompt) throw new Error("INVALID_INPUT:질문이 비어 있습니다.");
      mockValidatePromptLen(prompt);
      const streamCombined = mockCombinePrompt(prompt, attachments);
      mockValidateTotalInput([streamCombined]);
      mockEnforceSensitive(streamCombined,
        args.sensitive_confirm, false);
      const classified = mockClassify(prompt);
      const resolvedCode = mockResolveSpecialty(args.specialty, classified);
      const explicitSpecialty = typeof args.specialty === "string"
        && args.specialty !== "";
      const snapshot = conversationId
        ? mockSessionBegin(conversationId, resolvedCode, explicitSpecialty)
        : null;
      const code = snapshot?.specialty ?? resolvedCode;
      try {
        if (snapshot?.contextText) {
          mockEnforceSensitive(snapshot.contextText,
            args.sensitive_context_confirm, true);
          mockValidateTotalInput([snapshot.contextText, streamCombined]);
        }
        const ranked = mockPinFirst(
          mockRankProviders(code, classified.tags),
          snapshot?.provider ?? null);
        const eligible = mockEligibleAuto(ranked);
        // 백엔드 발급 형식 stream-{pid}-{millis}-{seq} 거울.
        const requestId =
          `stream-0-${Date.now()}-${++mockStreamSeq}`;
        if (mockErrorMarker(prompt) === "MANIFEST_FALLBACK") {
          mockRecordRouting(requestId, code, null, "blocked", 0,
            classified.learned_flip ? null : classified.confidence);
          throw new Error("MANIFEST_FALLBACK:업체 정보(매니페스트) 검증 실패로 안전 폴백 격리 중인 업체를 차단했습니다. 다른 업체는 정상 사용할 수 있습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요. (모의 오류 연습)");
        }
        if (!eligible.length) {
          mockRecordRouting(requestId, code, null, "blocked", 0,
            classified.learned_flip ? null : classified.confidence);
          throw mockNotConnectedError(ranked);
        }
        mockAcquireSlots(1);
        mockActiveStreams.add(requestId);
        void mockStreamRun(requestId, prompt, code, attachments,
          snapshot, eligible,
          classified.learned_flip ? null : classified.confidence)
          .finally(() => {
            mockActiveStreams.delete(requestId);
            mockCancelledStreams.delete(requestId);
            mockReleaseSlots(1);
          });
        return { request_id: requestId, conversation_id: conversationId,
          specialty: code, label: specialtyLabel(code),
          classify: classified } satisfies StreamStartResult;
      } catch (e) {
        mockSessionAbort(snapshot);
        throw e;
      }
    }
    case "chat_cancel": {
      // 백엔드와 동일: 발급 접두사(send-/stream-/chat-)와
      // 영문·숫자·하이픈·밑줄 128자 이하만 받고, 형식에 맞는
      // 모르는 id는 cancelled:false입니다(RR 결함16).
      const id = args.request_id as string;
      if (!id || id.length > 128
          || !/^(send|stream|chat)-[A-Za-z0-9_-]+$/.test(id))
        throw new Error("INVALID_INPUT:전송 식별자 형식이 올바르지 않습니다. 다시 시도해 주세요.");
      if (mockActiveSends.has(id)) {
        mockCancelledSends.add(id);
        return { cancelled: true };
      }
      if (!mockActiveStreams.has(id)) return { cancelled: false };
      mockCancelledStreams.add(id);
      return { cancelled: true };
    }
    case "app_close_after_cancel": {
      // 백엔드와 같은 confirm 강제(DI2): 명시 확인 없이는 취소하지
      // 않습니다. 미리보기에는 창·닫기 표식이 없어 표식 검사는
      // 흉내 내지 않고 confirm만 봅니다.
      if (args.confirm !== true)
        throw new Error("INVALID_INPUT:종료 확인(confirm=true)이 없어 닫지 않았습니다. 전송은 그대로 진행 중입니다.");
      // 미리보기에는 창이 없어 종료하지 않고, 진행 중 모의 전송만 전부
      // 취소합니다(백엔드: 전 요청 취소+기록 마감 뒤 종료).
      for (const id of mockActiveSends) mockCancelledSends.add(id);
      for (const id of mockActiveStreams) mockCancelledStreams.add(id);
      return { cancelled: true };
    }
    case "quota_get": {
      // 엄격 계약(QuotaView) 필수 필드를 업체마다 전부 채웁니다. 한도 수치는
      // 매니페스트 limits(공식)와 selfLimits(자체 상한)를 그대로 따르고,
      // 차원별 근거(origin)·경고·조건부도 실백엔드와 같은 모양으로 보냅니다.
      // Groq 공식 수치는 확정값이 아닌 보수값(conservative)입니다.
      // 한도를 모르는 항목은 한도·사용량 모두 null(정보 없음)입니다.
      // 미연결이어도 오늘 사용 기록은 지워지지 않으므로 사용량을 유지합니다.
      const ratio = (used: number | null, limit: number | null): number =>
        used != null && limit ? used / limit : 0;
      // 초기화 기준·다음 경계(CQ2): 실백엔드와 같은 확정 4곳만 값을
      // 싣고 나머지는 none·null(미확인)입니다.
      const resetKindOf = (id: string): string => id === "gemini" ? "pacific-midnight"
        : id === "openrouter" || id === "cloudflare" ? "utc-midnight"
        : id === "cohere" ? "monthly" : "none";
      const nextResetAt = (kind: string): number | null => {
        const now = new Date();
        if (kind === "utc-midnight")
          return Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() + 1) / 1000;
        if (kind === "monthly")
          return Date.UTC(now.getUTCFullYear(), now.getUTCMonth() + 1, 1) / 1000;
        if (kind === "pacific-midnight") {
          const parts = new Intl.DateTimeFormat("en-US", {
            timeZone: "America/Los_Angeles", year: "numeric", month: "numeric", day: "numeric",
          }).formatToParts(now);
          const get = (type: string): number =>
            Number(parts.find((x) => x.type === type)?.value ?? 0);
          // 태평양 다음 날짜 자정의 UTC 시각을 오프셋 반복으로 맞춥니다.
          let candidate = Date.UTC(get("year"), get("month") - 1, get("day") + 1);
          for (let i = 0; i < 3; i++) {
            const local = new Date(candidate).toLocaleString("en-US",
              { timeZone: "America/Los_Angeles" });
            const offset = new Date(local).getTime() - candidate;
            candidate = Date.UTC(get("year"), get("month") - 1, get("day") + 1) - offset;
          }
          return candidate / 1000;
        }
        return null;
      };
      return mockProviders.map((p): Quota => {
        const e = mockQuotaRow(p);
        const today = p.today_count; // 연결 해제해도 오늘 사용량은 유지(백엔드 동일)
        const used = (v: number | null): number | null => v;
        const rpm_used = used(e.rpm_used), tpm_used = used(e.tpm_used);
        const tpd_used = used(e.tpd_used), monthly_used = used(e.monthly_used);
        const monthly_tokens_used = used(e.monthly_tokens_used);
        const cumulative_tokens_used = used(e.cumulative_tokens_used);
        // 백엔드와 같은 기준: 현재 사용량/한도 80% 이상이면 경고.
        const warning = ratio(today, e.rpd_limit) >= 0.8
          || ratio(rpm_used, e.rpm_limit) >= 0.8
          || ratio(tpm_used, e.tpm_limit) >= 0.8
          || ratio(tpd_used, e.tpd_limit) >= 0.8
          || ratio(monthly_used, e.monthly_limit) >= 0.8
          || ratio(monthly_tokens_used, e.monthly_tokens_limit) >= 0.8
          || ratio(cumulative_tokens_used, e.cumulative_tokens_limit) >= 0.8;
        return {
          provider: p.id, name: p.name, today_count: today, rpd_limit: e.rpd_limit,
          rpd_used: today,
          rpd_limit_is_self_cap: e.origins[0] === "self_cap",
          local: p.local, conditional: p.conditional, warnings: [...(p.warnings ?? [])],
          percent: e.rpd_limit ? Math.floor((today / e.rpd_limit) * 1000) / 10 : null,
          disabled_reason: p.disabled_reason,
          cooldown_until: mockCooldownActive(p.cooldown_until)
            ? p.cooldown_until : null,
          reset_note: e.reset_note,
          reset_kind: resetKindOf(p.id),
          next_reset_at: nextResetAt(resetKindOf(p.id)),
          rpm_limit: e.rpm_limit, rpm_used,
          tpm_limit: e.tpm_limit, tpm_used,
          monthly_limit: e.monthly_limit, monthly_used,
          tpd_limit: e.tpd_limit, tpd_used,
          neurons_limit: e.neurons_limit,
          monthly_tokens_limit: e.monthly_tokens_limit, monthly_tokens_used,
          cumulative_tokens_limit: e.cumulative_tokens_limit, cumulative_tokens_used,
          rpd_limit_origin: e.origins[0], rpm_limit_origin: e.origins[1],
          tpm_limit_origin: e.origins[2], tpd_limit_origin: e.origins[3],
          monthly_limit_origin: e.origins[4],
          monthly_tokens_limit_origin: e.origins[5],
          cumulative_tokens_limit_origin: e.origins[6],
          neurons_limit_origin: e.origins[7],
          limit_note: e.limit_note,
          manifest_warning: null, manifest_notice: null, warning,
        };
      });
    }
    case "history_snapshot":
      // 백엔드와 같은 모양: 최근 200건 목록과 총건수를 한 번에 줍니다.
      return {
        items: structuredClone(mockHistory.slice(0, HISTORY_LIST_LIMIT)),
        total: mockHistory.length,
      };
    case "history_delete_one": {
      // 실백엔드와 같은 fail-closed: 양의 정수 id가 아니면 아무것도
      // 지우지 않고 거부합니다(전부삭제로 새지 않습니다).
      if (typeof args.id !== "number" || !Number.isSafeInteger(args.id) || args.id <= 0)
        throw new Error("INVALID_INPUT:삭제할 기록 id가 올바르지 않습니다. 목록을 새로 불러와 주세요.");
      if (args.confirm !== true)
        throw new Error("INVALID_INPUT:기록 삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.");
      const before = mockHistory.length;
      mockHistory = mockHistory.filter((h) => h.id !== args.id);
      return { deleted: before - mockHistory.length };
    }
    case "history_clear": {
      // 실백엔드와 같은 fail-closed: confirm=true 명시가 없으면 거부합니다.
      if (args.confirm !== true)
        throw new Error("INVALID_INPUT:기록 전부삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.");
      // ER2 결함9+SB TO2 거울: 확인값 둘 다 있을 때만 대조하고,
      // 한쪽만 오면 plain 삭제로 강등하지 않고 거부합니다
      // (백엔드 commands.rs와 동일). 타입이 틀리면 인자 검증에서 이미
      // 거부돼 아무것도 지우지 않습니다. 최대 id는 목록 첫
      // 항목이 아니라 실제 최대값으로 봅니다.
      if ((typeof args.expected_total === "number")
          !== (typeof args.expected_max_id === "number"))
        throw new Error("INVALID_INPUT:기록 전부삭제 확인값(expected_total·expected_max_id)은 둘 다 보내거나 둘 다 생략해야 합니다. 아무것도 지우지 않았습니다.");
      if (typeof args.expected_total === "number"
          && typeof args.expected_max_id === "number") {
        if (args.expected_total < 0 || args.expected_max_id < 0)
          throw new Error("INVALID_INPUT:확인한 기록 수 형식이 올바르지 않습니다. 아무것도 지우지 않았습니다. 목록을 새로 불러와 다시 확인해 주세요.");
        const maxId = mockHistory.reduce(
          (max, h) => Math.max(max, h.id), 0);
        if (args.expected_total !== mockHistory.length
            || args.expected_max_id !== maxId)
          throw new Error(`INVALID_INPUT:확인한 기록 수와 달라 아무것도 지우지 않았습니다(확인 ${args.expected_total}개, 현재 ${mockHistory.length}개). 목록을 새로 불러와 다시 확인해 주세요.`);
      }
      const n = mockHistory.length;
      mockHistory = [];
      return { deleted: n };
    }
    case "settings_get":
      return mockSettingsView();
    case "settings_set": {
      // 알려진 키만 반영합니다(RR 결함16: 미지 키가 설정
      // 응답에 오염으로 남지 않음). null은 생략과 같습니다.
      if (args.theme !== undefined && args.theme !== null
          && !["system", "light", "dark"].includes(args.theme as string))
        throw new Error("INVALID_INPUT:모르는 테마입니다. system/light/dark 중 하나를 골라 주세요.");
      const patch: Partial<Settings> = {};
      if (typeof args.theme === "string")
        patch.theme = args.theme as Settings["theme"];
      for (const k of ["save_body", "mock_mode", "privacy_first",
        "developer_mode"] as const)
        if (typeof args[k] === "boolean") patch[k] = args[k] as boolean;
      // 백엔드 개발자 모드 게이트 흉내: mock_mode는 개발자 모드에서만.
      const effectiveDev = patch.developer_mode ?? mockSettings.developer_mode ?? false;
      if (patch.mock_mode !== undefined && !effectiveDev)
        throw new Error("DEVELOPER_MODE_REQUIRED:모의 모드 설정은 개발자 모드에서만 바꿀 수 있습니다.");
      // 백엔드 소거 흉내(V2+BN2): 개발자 모드가 꺼진 상태로 끝나면
      // 저장된 mock_mode도 함께 지워, 나중에 개발자 모드를 켜도 옛
      // 모의 조합이 되살아나지 않습니다(service/misc.rs settings_set).
      const wasDev = mockSettings.developer_mode ?? false;
      const wasMock = mockSettings.mock_mode;
      mockSettings = { ...mockSettings, ...patch };
      if (!effectiveDev) mockSettings.mock_mode = false;
      else if (!wasDev && wasMock && patch.mock_mode === undefined)
        mockSettings.mock_mode = false;
      return mockSettingsView();
    }
    case "onboarding_get":
      return { ...mockOnboarding };
    case "onboarding_set": {
      // 백엔드(memory::onboarding_set) 검증 흉내: step 0~100 정수,
      // provider는 소문자·숫자·-·_ 64자 이하 식별자만 저장합니다.
      if (args.done !== undefined && typeof args.done !== "boolean")
        throw new Error("INVALID_INPUT:온보딩 완료 값은 참/거짓이어야 합니다.");
      if (args.step !== undefined
          && (typeof args.step !== "number" || !Number.isInteger(args.step)
            || args.step < 0 || args.step > 100))
        throw new Error("INVALID_INPUT:온보딩 단계가 범위를 벗어났습니다.");
      if (args.provider !== undefined && args.provider !== null
          && (typeof args.provider !== "string"
            || (args.provider !== "" && (args.provider.length > 64
              || !/^[a-z0-9_-]+$/.test(args.provider)))))
        throw new Error("INVALID_INPUT:온보딩 업체 id 형식이 올바르지 않습니다.");
      // 백엔드 연결 검증 흉내(IY 결함1): 연결된 업체가 없으면
      // done=true를 거부하고 완료 단계(4) 저장은 3단계로 낮춥니다.
      // 완료 판정 기준은 백엔드 has_real_connection·화면
      // wizardUsableConnection과 하나로 맞춘다(ES2 이원화 해소):
      // 연결 표시만으로는 세지 않고 키 상태·제외 종류까지 본다.
      const mockHasConnection = mockProviders.some((p) =>
        p.connected
        && p.key_state !== "missing" && p.key_state !== "unknown"
        && p.key_state !== "orphan" && p.key_state !== "mismatch"
        && !mockExcluded(p));
      if (args.done === true && !mockHasConnection)
        throw new Error("INVALID_INPUT:연결된 AI가 없어 안내 완료로 저장하지 않았습니다. AI를 먼저 연결해 주세요.");
      if (typeof args.done === "boolean") mockOnboarding.done = args.done;
      if (typeof args.step === "number")
        mockOnboarding.step = args.step >= 4 && !mockHasConnection
          ? 3 : args.step;
      // 실백엔드와 같게: provider 생략은 유지, 빈 문자열은 해제입니다.
      if (typeof args.provider === "string")
        mockOnboarding.provider = args.provider === "" ? null : args.provider;
      return { ...mockOnboarding };
    }
    case "eval_run": {
      if (!mockSettings.developer_mode)
        throw new Error("DEVELOPER_MODE_REQUIRED:분류 정확도 평가는 개발자 모드에서만 사용할 수 있습니다.");
      await delay(600); // 실행 중 표시 확인용. 모의 수치이며 실제 측정이 아닙니다.
      // 계약 필수 필드 전부(RR 결함6): 세트 12개(개발+홀드아웃
      // 1~11), 최상위 평면 필드는 홀드아웃9까지만 있고
      // 10·11은 sets 원소로만 옵니다. 분야별·실패 표는
      // 최상위(개발 문항 기준)가 유일한 원본입니다.
      const dev = mockEvalSets[0] as EvalSet;
      const flat = (index: number) => {
        const set = mockEvalSets[index] as EvalSet;
        return { total: set.total, top1: set.top1, top3: set.top3,
          p1: set.top1_percent ?? 0, p3: set.top3_percent ?? 0 };
      };
      const h1 = flat(1), h2 = flat(2), h3 = flat(3), h4 = flat(4);
      const h5 = flat(5), h6 = flat(6), h7 = flat(7), h8 = flat(8);
      const h9 = flat(9);
      return {
        // CX2: 평가 기준 버전은 앱 버전과 별개다. 실백엔드와 같은
        // eval-v1.7 표기를 쓰고, 모의임은 화면 배너로 구분한다.
        version: EVAL_VERSION,
        total: dev.total, top1: dev.top1, top3: dev.top3,
        top1_percent: dev.top1_percent ?? 0,
        top3_percent: dev.top3_percent ?? 0,
        by_category: structuredClone(mockEvalByCategory),
        failures: structuredClone(mockEvalFailures),
        sets: structuredClone(mockEvalSets),
        holdout_total: h1.total, holdout_top1: h1.top1,
        holdout_top3: h1.top3, holdout_top1_percent: h1.p1,
        holdout_top3_percent: h1.p3,
        holdout2_total: h2.total, holdout2_top1: h2.top1,
        holdout2_top3: h2.top3, holdout2_top1_percent: h2.p1,
        holdout2_top3_percent: h2.p3,
        holdout3_total: h3.total, holdout3_top1: h3.top1,
        holdout3_top3: h3.top3, holdout3_top1_percent: h3.p1,
        holdout3_top3_percent: h3.p3,
        holdout4_total: h4.total, holdout4_top1: h4.top1,
        holdout4_top3: h4.top3, holdout4_top1_percent: h4.p1,
        holdout4_top3_percent: h4.p3,
        holdout5_total: h5.total, holdout5_top1: h5.top1,
        holdout5_top3: h5.top3, holdout5_top1_percent: h5.p1,
        holdout5_top3_percent: h5.p3,
        holdout6_total: h6.total, holdout6_top1: h6.top1,
        holdout6_top3: h6.top3, holdout6_top1_percent: h6.p1,
        holdout6_top3_percent: h6.p3,
        holdout7_total: h7.total, holdout7_top1: h7.top1,
        holdout7_top3: h7.top3, holdout7_top1_percent: h7.p1,
        holdout7_top3_percent: h7.p3,
        holdout8_total: h8.total, holdout8_top1: h8.top1,
        holdout8_top3: h8.top3, holdout8_top1_percent: h8.p1,
        holdout8_top3_percent: h8.p3,
        holdout9_total: h9.total, holdout9_top1: h9.top1,
        holdout9_top3: h9.top3, holdout9_top1_percent: h9.p1,
        holdout9_top3_percent: h9.p3,
      } satisfies EvalResult;
    }
    case "routing_stats": {
      if (!mockSettings.developer_mode)
        throw new Error("DEVELOPER_MODE_REQUIRED:라우팅 통계는 개발자 모드에서만 사용할 수 있습니다.");
      // 백엔드 검증 흉내: days는 오늘 포함 1~400일 정수(기본 7).
      const days = args.days === undefined || args.days === null
        ? 7 : args.days;
      if (typeof days !== "number" || !Number.isInteger(days)
          || days < 1 || days > 400)
        throw new Error("INVALID_INPUT:라우팅 통계 기간(days)은 1~400일이어야 합니다.");
      // mockRoutingLog에서 백엔드 db/routing.rs와 같은 식으로
      // 집계합니다(RR 결함13: 정적 수치 아님). 분모는 실제
      // 호출 완료(success|failed, 업체 테스트 제외)뿐입니다.
      const nowMs = Date.now();
      const dayStartMs = Math.floor(nowMs / 86_400_000) * 86_400_000;
      const sinceMs = dayStartMs - (days - 1) * 86_400_000;
      const rows = mockRoutingLog.filter((r) =>
        r.atMs >= sinceMs && r.atMs <= nowMs);
      const eligible = (r: MockRoutingEntry): boolean =>
        (r.status === "success" || r.status === "failed")
        && r.specialty !== "provider_test";
      const eligibleRows = rows.filter(eligible);
      const questionIds = (list: MockRoutingEntry[]): number =>
        new Set(list.filter((r) => r.status !== "mock"
          && r.specialty !== "provider_test")
          .map((r) => r.requestId)).size;
      const avg = (values: number[]): number | null =>
        values.length
          ? values.reduce((a, b) => a + b, 0) / values.length : null;
      const group = <T,>(list: MockRoutingEntry[],
        key: (r: MockRoutingEntry) => string | null,
        make: (name: string, items: MockRoutingEntry[]) => T): T[] => {
        const map = new Map<string, MockRoutingEntry[]>();
        for (const r of list) {
          const name = key(r);
          if (name === null) continue;
          map.set(name, [...(map.get(name) ?? []), r]);
        }
        return [...map.entries()]
          .sort((a, b) => b[1].length - a[1].length
            || a[0].localeCompare(b[0]))
          .map(([name, items]) => make(name, items));
      };
      const byDayMap = new Map<string, MockRoutingEntry[]>();
      for (const r of rows) {
        const day = new Date(r.atMs).toISOString().slice(0, 10);
        byDayMap.set(day, [...(byDayMap.get(day) ?? []), r]);
      }
      const succeeded = rows.filter((r) => r.success).length;
      return {
        since_unix: Math.floor(sinceMs / 1000),
        generated_at: new Date(nowMs).toISOString(),
        total: rows.length,
        questions: questionIds(rows),
        questions_today: questionIds(mockRoutingLog.filter((r) =>
          r.atMs >= dayStartMs && r.atMs <= nowMs)),
        succeeded, failed: rows.length - succeeded,
        eligible_total: eligibleRows.length,
        eligible_succeeded: eligibleRows
          .filter((r) => r.status === "success").length,
        excluded_blocked: rows
          .filter((r) => r.status === "blocked").length,
        excluded_cancelled: rows
          .filter((r) => r.status === "cancelled").length,
        excluded_mock: rows.filter((r) => r.status === "mock").length,
        excluded_test: rows.filter((r) =>
          (r.status === "success" || r.status === "failed")
          && r.specialty === "provider_test").length,
        success_rate: eligibleRows.length
          ? eligibleRows.filter((r) => r.status === "success").length
            / eligibleRows.length
          : 0,
        avg_latency_ms: avg(eligibleRows.map((r) => r.latencyMs)),
        avg_confidence: avg(eligibleRows
          .map((r) => r.confidence)
          .filter((v): v is number => v !== null)),
        by_provider: group(eligibleRows, (r) => r.provider,
          (provider, items) => ({
            provider, total: items.length,
            succeeded: items.filter((r) => r.success).length,
            avg_latency_ms: avg(items.map((r) => r.latencyMs)),
          })),
        by_specialty: group(eligibleRows, (r) => r.specialty,
          (specialty, items) => ({
            specialty, total: items.length,
            succeeded: items.filter((r) => r.success).length,
            avg_confidence: avg(items.map((r) => r.confidence)
              .filter((v): v is number => v !== null)),
          })),
        by_status: group(rows, (r) => r.status,
          (status, items) => ({ status, total: items.length })),
        by_day: [...byDayMap.entries()]
          .sort((a, b) => b[0].localeCompare(a[0]))
          .slice(0, 31)
          .map(([day, items]) => ({
            day, questions: questionIds(items),
            attempts: items.filter(eligible).length,
            succeeded: items.filter((r) => r.status === "success"
              && r.specialty !== "provider_test").length,
          })),
      } satisfies RoutingStats;
    }
    case "conversation_clear": {
      const id = mockValidateConversationId(args.conversation_id);
      // 백엔드와 같은 fail-closed(CO2): id 없는 전부삭제는
      // confirm_all=true 명시가 없으면 거부합니다.
      if (!id && args.confirm_all !== true)
        throw new Error("INVALID_INPUT:대화 전부삭제는 확인(confirm_all=true)이 필요합니다. 아무것도 지우지 않았습니다.");
      mockPruneSessions();
      const cleared = id
        ? Number(mockSessions.delete(id)) : mockSessions.size;
      if (!id) mockSessions.clear();
      return { cleared, conversation_id: id };
    }
    case "memory_get":
      return structuredClone(mockMemory);
    case "memory_correct": {
      const from = String(args.from_code ?? "");
      const to = String(args.to_code ?? "");
      for (const [code, what] of [[from, "원래 분야"], [to, "바꾼 분야"]] as const)
        if (!FALLBACK_SPECIALTIES.some(([c]) => c === code))
          throw new Error(`INVALID_INPUT:알 수 없는 분야 코드입니다(${what}).`);
      if (from === to)
        throw new Error("INVALID_INPUT:같은 분야로의 수정은 기록하지 않습니다.");
      const onceKey = typeof args.once_key === "string" ? args.once_key : null;
      if (onceKey !== null) {
        if (!/^[A-Za-z0-9_-]{8,64}$/.test(onceKey))
          throw new Error("INVALID_INPUT:교정 기록 식별자 형식이 올바르지 않습니다.");
        const seen = mockCorrectionOnceKeys.get(onceKey);
        if (seen !== undefined) {
          if (seen !== `${from}->${to}`)
            throw new Error("INVALID_INPUT:교정 기록 식별자가 다른 교정에 이미 쓰였습니다.");
          const existing = mockMemory.corrections.find(
            (c) => c.from_code === from && c.to_code === to);
          if (existing) return { ...existing } satisfies MemoryCorrection;
        }
      }
      let found = mockMemory.corrections.find((c) => c.from_code === from && c.to_code === to);
      if (found) { found.count += 1; found.updated_at = mockNow(); }
      else {
        // 같은 밀리초에 여러 교정이 생겨도 id가 겹치지 않게 단조
        // 증가 카운터를 씁니다(DU2, Date.now() 중복 해소).
        mockCorrectionSeq = Math.max(mockCorrectionSeq,
          ...mockMemory.corrections.map((c) => c.id)) + 1;
        found = { id: mockCorrectionSeq, from_code: from, to_code: to,
          from_label: specialtyLabel(from), to_label: specialtyLabel(to),
          count: 1, updated_at: mockNow() };
        mockMemory.corrections.push(found);
      }
      if (onceKey !== null) {
        mockCorrectionOnceKeys.set(onceKey, `${from}->${to}`);
        // 백엔드와 같이 최근 1,000개만 남깁니다(DU2 가지치기 정합).
        // 밀려난 옛 질문은 다시 보내면 다시 셀 수 있습니다.
        while (mockCorrectionOnceKeys.size > 1000) {
          const oldest = mockCorrectionOnceKeys.keys().next().value;
          if (oldest === undefined) break;
          mockCorrectionOnceKeys.delete(oldest);
        }
      }
      mockRefreshPreferences();
      return { ...found } satisfies MemoryCorrection;
    }
    case "memory_preference_delete": {
      if (args.confirm !== true)
        throw new Error("INVALID_INPUT:선호 가중치 해제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.");
      const code = String(args.code ?? "");
      if (!FALLBACK_SPECIALTIES.some(([c]) => c === code))
        throw new Error("INVALID_INPUT:알 수 없는 분야 코드입니다(선호 분야).");
      const pref = mockMemory.preferences.find((x) => x.code === code);
      const deleted = pref && pref.manual_weight !== 0 ? 1 : 0;
      if (pref) pref.manual_weight = 0;
      mockRefreshPreferences();
      const after = mockMemory.preferences.find((x) => x.code === code);
      return { deleted, code, weight: after?.weight ?? 0,
        manual_weight: 0, learned_weight: after?.learned_weight ?? 0 };
    }
    case "memory_delete": {
      // id 필수 양의 정수(fail-closed, AU2). 누락·0·음수는 전부삭제로 새지 않습니다.
      if (typeof args.id !== "number" || !Number.isInteger(args.id) || args.id <= 0)
        throw new Error("INVALID_INPUT:삭제할 교정 기록 id가 올바르지 않습니다. 목록을 새로 불러와 주세요.");
      if (args.confirm !== true)
        throw new Error("INVALID_INPUT:교정 기록 삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.");
      {
        const target = mockMemory.corrections.find((c) => c.id === args.id);
        if (!target) return { deleted: 0 };
        mockMemory.corrections = mockMemory.corrections.filter((c) => c.id !== args.id);
        for (const [key, pair] of mockCorrectionOnceKeys)
          if (pair === `${target.from_code}->${target.to_code}`)
            mockCorrectionOnceKeys.delete(key);
        mockRefreshPreferences();
        return { deleted: 1 };
      }
    }
    case "memory_clear": {
      if (args.confirm !== true)
        throw new Error("INVALID_INPUT:분야 기억 전부삭제는 확인(confirm=true)이 필요합니다. 아무것도 지우지 않았습니다.");
      const result: MemoryClearResult = {
        deleted_corrections: mockMemory.corrections.length,
        deleted_preferences: mockMemory.preferences.length,
      };
      mockMemory = { corrections: [], preferences: [] };
      mockCorrectionOnceKeys.clear();
      return result;
    }
    case "mcp_list":
      // 목록도 허용 변경과 같은 개발자 모드 UI 게이트입니다(CZ5).
      if (!mockSettings.developer_mode)
        throw new Error("DEVELOPER_MODE_REQUIRED:MCP 목록은 개발자 모드에서만 사용할 수 있습니다.");
      return mockMcp.map(mockMcpView);
    case "mcp_set_allowed": {
      if (!mockSettings.developer_mode)
        throw new Error("DEVELOPER_MODE_REQUIRED:MCP 허용 변경은 개발자 모드에서만 사용할 수 있습니다.");
      const item = mockMcp.find((m) => m.id === args.id);
      if (!item) throw new Error("INVALID_INPUT:알 수 없는 MCP 항목입니다. 목록을 새로 불러와 주세요.");
      if (typeof args.allowed !== "boolean")
        throw new Error("INVALID_INPUT:MCP 허용 값은 참/거짓이어야 합니다.");
      if (args.allowed === true && !(item.verified && item.scope.trim()))
        throw new Error(`MCP_UNVERIFIED:'${item.name}'은(는) 검증이 끝나지 않아 허용할 수 없습니다. 도구 정의 검증 후 다시 시도하세요.`);
      if (args.allowed === true)
        mockMcpConsents.set(item.id,
          { definition_hash: item.definition_hash, scope: item.scope });
      else mockMcpConsents.delete(item.id);
      return mockMcpView(item);
    }
    default:
      throw new Error(`INTERNAL:모의에서 지원하지 않는 명령입니다: ${cmd}`);
  }
}

