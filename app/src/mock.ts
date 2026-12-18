// FreeAIHub 미리보기 모의 백엔드 (0.6.0 분리, 0.6.2 동봉 분리).
// Tauri 백엔드가 없을 때만 main.ts가 동적 import로 불러옵니다. 실제 AI 호출·키 저장은 없습니다.
// 프로덕션 빌드(npm run build)는 이 파일의 산출물(mock.js·소스맵)을 dist에서 제외하므로
// 설치파일에 들어가지 않습니다. 미리보기·캡처·개발자 모드 연습은 npm run build:dev로
// mock.js를 포함한 dist를 만들어 씁니다. 설치본의 개발자 모드·모의 모드·평가 화면은
// Rust 백엔드(settings/eval_run 등)가 담당하므로 이 파일이 없어도 그대로 동작합니다.
import { APP_VERSION, FALLBACK_SPECIALTIES } from "./contract.js";
import type {
  Answer, AppInfo, Attachment, Attempt, Candidate, ChatResult, ClassifyResult,
  EvalSet, HistoryItem, McpItem, MemoryData, OllamaDetect, Onboarding, Provider,
  Quota, RoutePreview, RoutingStats, SensitiveFound, Settings, SkillBody, SkillListResult,
  SkillMeta, StreamPayload,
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
  { id: "gemini", name: "Google Gemini", note: "허용목록 모델(gemini-3.5-flash-lite)만 통과합니다. 조사·요약·글쓰기 강함. 무료 입력은 제품 개선에 쓰일 수 있고, 결제수단 등록 계정은 한도 초과 시 과금될 수 있습니다. 공식 한도 미공개라 자체 상한(분당 10회·하루 100회)을 적용합니다.", key_url: "https://aistudio.google.com/apikey", base_url: "https://generativelanguage.googleapis.com/v1beta/openai", model: "gemini-3.5-flash-lite", connected: true, last4: "8f2a", conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 34, rpd_limit: 100, warnings: ["training-use", "human-review-possible", "auto-charge-risk"] },
  { id: "groq", name: "Groq", note: "허용목록 모델(openai/gpt-oss-120b)만 통과합니다. 매우 빠름. 코딩·추론 강함. 결제수단 등록 계정은 한도 초과 시 과금될 수 있습니다. 하루 한도 주의.", key_url: "https://console.groq.com/keys", base_url: "https://api.groq.com/openai/v1", model: "openai/gpt-oss-120b", connected: true, last4: "c41d", conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 61, rpd_limit: 100, warnings: ["auto-charge-risk"] },
  { id: "openrouter", name: "OpenRouter (무료 표기 모델만)", note: "무료 표기 모델(openrouter/free 또는 업체/모델:free)만 통과합니다. 하루 50회 수준. 다만 결제수단 등록 계정은 업체 정책·조건 변경에 따라 과금될 수 있으며, 이 프로그램은 계정 결제 상태를 알 수 없습니다.", key_url: "https://openrouter.ai/settings/keys", base_url: "https://openrouter.ai/api/v1", model: "openrouter/free", connected: true, last4: "77b0", conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 44, rpd_limit: 50, warnings: ["free-models-not-for-production", "auto-charge-risk"] },
  { id: "cloudflare", name: "Cloudflare Workers AI", note: "허용목록 모델(@cf/openai/gpt-oss-120b)만 통과합니다. 하루 10,000 Neurons까지 무료 등급이며, 결제수단 등록 계정은 초과분이 과금될 수 있습니다. Neurons는 토큰과 단위가 달라 자동 차단하지 않고 한도 화면에 경고로 표시합니다. 주소의 계정ID를 본인 것으로 바꾸세요.", key_url: "https://dash.cloudflare.com", base_url: "https://api.cloudflare.com/client/v4/accounts/계정ID/ai/v1", model: "@cf/openai/gpt-oss-120b", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: null, warnings: ["auto-charge-risk"] },
  { id: "nvidia", name: "NVIDIA API Catalog", note: "허용목록 모델(openai/gpt-oss-120b)만 통과합니다. 프로토타이핑·개인 실험용. 기밀 입력 금지. 결제수단 등록 계정은 정책 변경 시 과금될 수 있습니다. 공식 한도 미공개라 자체 상한(분당 30회)을 적용합니다.", key_url: "https://build.nvidia.com", base_url: "https://integrate.api.nvidia.com/v1", model: "openai/gpt-oss-120b", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: null, warnings: ["experimental-only", "confidential-input-prohibited", "auto-charge-risk"] },
  { id: "sambanova", name: "SambaNova", note: "허용목록 모델(gpt-oss-120b, gemma-4-31B-it)만 통과합니다. 모델별 하루 20회 수준. 결제수단 등록 계정은 한도 초과 시 과금될 수 있습니다.", key_url: "https://cloud.sambanova.ai", base_url: "https://api.sambanova.ai/v1", model: "gpt-oss-120b", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: 20, warnings: ["experimental-only", "auto-charge-risk"] },
  { id: "glm", name: "GLM (Z.ai, 허용 Flash만)", note: "Flash라고 전부 무료가 아닙니다. 검증된 무료 Flash 정확 모델명(glm-4.7-flash·glm-4.5-flash·glm-4.6v-flash)만 통과하고 유료 glm-5.3-flash는 차단합니다. 결제수단 등록 계정은 한도 초과 시 과금될 수 있습니다. 한국 가입 가능 여부는 미확인. 공식 한도 미공개라 자체 상한(분당 60회)을 적용합니다.", key_url: "https://z.ai/manage-apikey/apikey-list", base_url: "https://api.z.ai/api/openai/v1", model: "glm-4.7-flash", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: null, warnings: ["auto-charge-risk"] },
  { id: "cohere", name: "Cohere Trial", note: "허용목록 모델(command-a-03-2025)만 통과합니다. 월 1,000회 체험 한도이며 상업 사용 불가. 운영 키·결제수단 등록 계정은 과금될 수 있습니다.", key_url: "https://dashboard.cohere.com/api-keys", base_url: "https://api.cohere.com/v2", model: "command-a-03-2025", connected: false, last4: null, conditional: false, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: null, warnings: ["commercial-use-prohibited", "auto-charge-risk"] },
  { id: "cerebras", name: "Cerebras 체험 (조건부)", note: "상시 무료 아님. $5 체험·30일·결제수단 필요. 허용목록 모델(gpt-oss-120b)만 통과하며, 체험 만료·한도 초과 시 등록된 결제수단으로 과금될 수 있습니다.", key_url: "https://cloud.cerebras.ai", base_url: "https://api.cerebras.ai/v1", model: "gpt-oss-120b", connected: false, last4: null, conditional: true, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: null, warnings: ["payment-method-required", "auto-charge-risk"] },
  { id: "ollama", name: "내 PC Ollama", note: "내 PC에 설치하면 키 없이 쓸 수 있습니다. 개인정보 보호에 강합니다.", key_url: "https://ollama.com/download", base_url: "http://localhost:11434/v1", model: "qwen3:8b", connected: true, last4: null, conditional: false, local: true, disabled_reason: null, cooldown_until: null, today_count: 5, rpd_limit: null, warnings: ["model-license-check"] },
  { id: "custom", name: "기타 OpenAI 호환 API", note: "주소와 모델명을 직접 입력하는 확장 칸입니다. 무료 보장 없음. 모델명은 검증된 허용목록 합집합 또는 openrouter/free만 통과하며, 임의 업체/모델:free 표기는 통과하지 않습니다. 자체 상한(분당 10회·하루 100회)을 적용합니다.", key_url: "", base_url: "", model: "", connected: false, last4: null, conditional: true, local: false, disabled_reason: null, cooldown_until: null, today_count: 0, rpd_limit: null, warnings: ["auto-charge-risk"] },
];
let mockSettings: Settings = { theme: "system", save_body: false, mock_mode: true, privacy_first: false, developer_mode: false };
let mockHistory: HistoryItem[] = [
  { id: 3, ts: "2026-12-17T17:42:00+09:00", specialty: "writing:devlog", provider: "gemini", model: "gemini-3.5-flash-lite", status: "success", preview: "개발일지 · Google Gemini" },
  { id: 2, ts: "2026-12-17T16:05:00+09:00", specialty: "code:debug", provider: "groq", model: "openai/gpt-oss-120b", status: "success", preview: "버그 수정 · Groq" },
  { id: 1, ts: "2026-12-16T21:18:00+09:00", specialty: "game:design", provider: "openrouter", model: "openrouter/free", status: "success", preview: "게임 기획 · OpenRouter (무료 표기 모델만)" },
];

/* 3단계 모의 상태(미리보기 전용). 마법사는 첫 실행처럼 done=false로 시작합니다. */
let mockOnboarding: Onboarding = { done: false, step: 1 };
let mockMemory: MemoryData = {
  corrections: [{ id: 1, from_code: "writing:blog", to_code: "writing:devlog", count: 2 }],
  preferences: [
    { code: "game:design", label: specialtyLabel("game:design"), weight: 0.8 },
    { code: "writing:devlog", label: specialtyLabel("writing:devlog"), weight: 0.5 },
  ],
};
let mockMcp: McpItem[] = [
  { id: "mock-files", name: "파일 읽기 (모의)", description: "내 PC 파일을 읽는 외부 도구입니다. 모의 목록입니다.",
    allowed: false, verified: false, blocked_reason: "아직 검증되지 않아 기본 차단 상태입니다." },
  { id: "mock-web", name: "웹 검색 (모의)", description: "웹을 검색하는 외부 도구입니다. 모의 목록입니다.",
    allowed: false, verified: true, blocked_reason: null },
];
/* 모의 로컬 스킬(미리보기 전용). 실제 폴더를 읽지 않습니다. */
const mockSkills: SkillMeta[] = [
  { id: "blog-writing/SKILL.md", title: "블로그 글쓰기 (모의)",
    description: "제목 후보와 도입부를 다듬는 지침입니다. 모의 목록입니다.",
    size_bytes: 2048, sensitive_labels: [], blocked_reason: null },
  { id: "devlog/SKILL.md", title: "개발일지 (모의)",
    description: "개발일지 말투와 구성 지침입니다. 모의 목록입니다.",
    size_bytes: 1536, sensitive_labels: [], blocked_reason: null },
];
/* 모의 평가 수치(0.6.0 세트 배열 응답): 실제 측정값이 아님을 화면 배너로 밝힙니다. */
const mockEvalSets: EvalSet[] = [
  {
    id: "dev", label: "개발 문항 (모의)", total: 10, top1: 7, top3: 9,
    top1_percent: 70, top3_percent: 90, status: "개발셋 · 참고값",
    by_category: [
      { category: "code", label: "코딩 (모의)", total: 5, top1: 4, top3: 5 },
      { category: "writing", label: "글쓰기 (모의)", total: 5, top1: 3, top3: 4 },
    ],
    failures: [
      { id: "mock-1", category: "writing:blog", expected: "writing:devlog", got: "writing:blog" },
      { id: "mock-2", category: "code:debug", expected: "code:debug", got: "code:generate" },
      { id: "mock-3", category: "game:design", expected: "game:design", got: "creative:story" },
    ],
  },
  {
    id: "holdout9", label: "홀드아웃9 (모의)", total: 5, top1: 3, top3: 4,
    top1_percent: 60, top3_percent: 80, role: "development",
    note: "미리보기 모의 수치입니다. 실제 측정값이 아닙니다.",
  },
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
function mockClassify(prompt: string): ClassifyResult {
  const p = prompt.toLowerCase();
  for (const [code, words] of CLASSIFY_RULES) {
    const hit = words.filter((w) => p.includes(w));
    if (hit.length) {
      const tags: string[] = [];
      if (prompt.length >= 4000) tags.push("long");
      if (/개인정보|비밀번호|미출시/.test(prompt)) tags.push("private");
      if (/급해|빨리/.test(prompt)) tags.push("urgent");
      if (/[가-힣]/.test(prompt)) tags.push("korean");
      return { code, label: specialtyLabel(code), confidence: 0.86, tags, evidence: hit };
    }
  }
  return { code: "general", label: "일반 대화", confidence: 0.55, tags: /[가-힣]/.test(prompt) ? ["korean"] : [], evidence: [] };
}
function mockCandidates(): Candidate[] {
  return [...mockProviders]
    .sort((a, b) => Number(b.connected) - Number(a.connected))
    .map((p, i) => ({
      provider: p.id, name: p.name, model: p.model || "(모델 미입력)",
      score: Math.max(0.4, 0.95 - i * 0.05), connected: p.connected,
      excluded_reason: !p.connected ? "아직 연결되지 않았습니다"
        : p.conditional ? "조건부 업체라 자동 전환 후보에서 제외됩니다. 동시 비교나 업체 테스트로만 수동 사용할 수 있습니다."
        : null,
    }));
}
/* 모의 민감정보 검사: 종류만 돌려주고 원문은 반환하지 않습니다. */
function mockSensitiveScan(prompt: string): SensitiveFound[] {
  const rules: Array<[string, string, RegExp]> = [
    ["api_key", "API 키로 보이는 문자열", /(sk-[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{20,}|ghp_[A-Za-z0-9]{20,}|xox[baprs]-[A-Za-z0-9-]{10,})/],
    ["password", "비밀번호로 보이는 내용", /(비밀번호|password|passwd)\s*[:=]\s*\S{4,}/i],
    ["private_key", "개인키(PEM)", /-----BEGIN[^-]*PRIVATE KEY-----/],
    ["jwt", "JWT 토큰", /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/],
    ["resident_id", "주민등록번호로 보이는 숫자", /\b\d{6}-[1-4]\d{6}\b/],
    ["card", "카드번호로 보이는 숫자", /\b(?:\d{4}[- ]){3}\d{4}\b/],
    ["phone", "전화번호로 보이는 숫자", /\b01[016789]-?\d{3,4}-?\d{4}\b/],
    ["email", "이메일 주소", /[\w.+-]+@[\w-]+\.[\w.]+/],
  ];
  return rules.filter(([, , re]) => re.test(prompt)).map(([kind, label]) => ({ kind, label }));
}
let mockStreamSeq = 0;
const mockConversationTurns = new Map<string, number>();
const mockNextTurn = (id: string): number => {
  const n = (mockConversationTurns.get(id) ?? 0) + 1;
  mockConversationTurns.set(id, n);
  return n;
};
const mockCancelledStreams = new Set<string>();
/** 모의 스트리밍: attempt → delta 여러 번 → done 순서로 이벤트를 흉내 냅니다. */
async function mockStreamRun(requestId: string, prompt: string, specialty: string, attachments: Attachment[], conversationId: string | null): Promise<void> {
  // 자동 전환 모의: 조건부 업체(cerebras/custom)는 후보에서 제외합니다.
  const connected = mockProviders.filter((p) => p.connected && !p.disabled_reason && !p.conditional);
  const first = connected[0] as Provider;
  const second = connected[1];
  const winner = second ?? first;
  const alive = (): boolean => !mockCancelledStreams.has(requestId);
  await delay(250);
  if (!alive()) return;
  if (second) {
    mockEmitStream({ request_id: requestId, type: "attempt", provider: first.name,
      message: "오늘 무료 한도에 걸려 다음 AI로 바꿨습니다.", specialty, label: specialtyLabel(specialty) });
    await delay(350);
    if (!alive()) return;
  }
  mockEmitStream({ request_id: requestId, type: "attempt", provider: winner.name,
    message: "답변을 받는 중입니다.", specialty, label: specialtyLabel(specialty) });
  const attachNote = attachments.length
    ? `\n첨부 파일 ${attachments.length}개(${attachments.map((a) => a.name).join(", ")})를 함께 받았습니다. 첨부 본문은 기록에 저장하지 않습니다.`
    : "";
  const turnNote = conversationId ? `\n이어묻기 ${mockNextTurn(conversationId)}번째 질문입니다(대화 id 유지).` : "";
  const full = `모의 스트리밍 답변입니다. 실제 AI 호출은 하지 않았습니다.\n\n질문: ${prompt.slice(0, 200)}\n분야: ${specialtyLabel(specialty)}로 판정했습니다. 실제 프로그램에서는 ${winner.name}(${winner.model})의 답변이 글자 단위로 실시간 표시됩니다.${turnNote}${attachNote}`;
  for (let i = 0; i < full.length; i += 14) {
    if (!alive()) return;
    mockEmitStream({ request_id: requestId, type: "delta", provider: winner.name,
      text: full.slice(i, i + 14), specialty, label: specialtyLabel(specialty) });
    await delay(90);
  }
  if (!alive()) return;
  winner.today_count += 1;
  mockHistory.unshift({
    id: Date.now(), ts: new Date().toISOString(), specialty,
    provider: winner.id, model: winner.model, status: "success",
    preview: `${specialtyLabel(specialty)} · ${winner.name}`,
  });
  mockEmitStream({ request_id: requestId, type: "done", provider: winner.name,
    message: "답변을 모두 받았습니다.", specialty, label: specialtyLabel(specialty),
    conversation_id: conversationId });
}
export async function mockInvoke(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  await delay(180);
  switch (cmd) {
    case "app_get_info":
      return { version: APP_VERSION, os: "미리보기", mock: true, manifest_warning: null } satisfies AppInfo;
    case "fields_list":
      // 미리보기에서는 내장 폴백 표를 fields IPC 응답처럼 돌려줍니다.
      return FALLBACK_SPECIALTIES.map(([code, label]) => ({ code, label }));
    case "provider_list":
      return structuredClone(mockProviders);
    case "provider_set_key": {
      const p = mockProviders.find((x) => x.id === args.provider);
      if (!p) throw new Error("INVALID_INPUT:알 수 없는 업체입니다.");
      const key = String(args.key ?? "").trim();
      if (!p.local && args.billing_confirm !== true)
        throw new Error("BILLING_CONFIRM_REQUIRED:결제 확인이 없어 키를 저장하지 않았습니다.");
      if (!key && !p.local) throw new Error("INVALID_INPUT:키를 입력해 주세요.");
      if (typeof args.base_url === "string" && args.base_url) p.base_url = args.base_url;
      if (typeof args.model === "string" && args.model) p.model = args.model;
      p.connected = true;
      p.last4 = key ? key.slice(-4) : null; // 원문은 저장하지 않고 끝 4자리만 흉내 냅니다
      return { connected: true, last4: p.last4 };
    }
    case "ollama_detect":
      // 미리보기 모의 감지 결과입니다. 실제 로컬 호출은 하지 않았습니다.
      return { running: true, models: ["qwen3:8b"], version: null, mock: true,
        message: "미리보기 모의 결과입니다." } satisfies OllamaDetect;
    case "provider_delete_key": {
      const p = mockProviders.find((x) => x.id === args.provider);
      if (p) { p.connected = false; p.last4 = null; }
      return { connected: false };
    }
    case "provider_test": {
      const p = mockProviders.find((x) => x.id === args.provider);
      if (!p?.connected) throw new Error("NOT_CONNECTED:먼저 연결해 주세요.");
      if (p.conditional && args.confirm !== true)
        throw new Error("COST_GUARD_BLOCKED:조건부 업체 테스트는 확인이 필요합니다.");
      if (p.disabled_reason)
        return { ok: false, latency_ms: 0, model: p.model, message: "비활성 상태라 테스트 호출을 하지 않았습니다. 키를 다시 등록하면 풀립니다." };
      if (p.cooldown_until && p.cooldown_until > new Date().toISOString())
        return { ok: false, latency_ms: 0, model: p.model, message: "한도 쿨다운 중이라 테스트 호출을 하지 않았습니다." };
      if (p.rpd_limit && p.today_count >= p.rpd_limit)
        return { ok: false, latency_ms: 0, model: p.model, message: "오늘 무료 한도를 다 써서 테스트 호출을 하지 않았습니다." };
      return { ok: true, latency_ms: 420, model: p.model, message: "모의 테스트에 성공했습니다. 실제 호출은 하지 않았습니다." };
    }
    case "classify":
      return mockClassify(String(args.prompt ?? ""));
    case "route_preview": {
      const c = mockClassify(String(args.prompt ?? ""));
      const code = typeof args.specialty === "string" && args.specialty ? args.specialty : c.code;
      return { specialty: code, label: specialtyLabel(code), tags: c.tags, candidates: mockCandidates() } satisfies RoutePreview;
    }
    case "chat_send": {
      const prompt = String(args.prompt ?? "");
      const attachments = Array.isArray(args.attachments) ? (args.attachments as Attachment[]) : [];
      const scanText = prompt + attachments.map((a) => `\n${a.text}`).join("");
      if (args.sensitive_confirm !== true && mockSensitiveScan(scanText).length)
        throw new Error("SENSITIVE_CONFIRM_REQUIRED:민감한 정보가 감지됐습니다. 보내기 전에 확인이 필요합니다.");
      const c = mockClassify(prompt);
      const code = typeof args.specialty === "string" && args.specialty ? args.specialty : c.code;
      const allConnected = mockProviders.filter((p) => p.connected && !p.disabled_reason);
      if (!allConnected.length) throw new Error("NOT_CONNECTED:연결된 무료 AI가 없습니다.");
      if (args.mode === "compare" && args.confirm !== true)
        throw new Error("CONFIRM_REQUIRED:동시 비교는 확인 후 다시 보내 주세요.");
      // 자동 전환은 조건부 업체를 제외하고, 동시 비교(수동 선택)만 전부 포함합니다.
      const connected = args.mode === "compare"
        ? allConnected
        : allConnected.filter((p) => !p.conditional);
      if (!connected.length)
        throw new Error("NOT_CONNECTED:자동 전환으로 쓸 수 있는 AI가 없습니다. 조건부 업체(Cerebras·직접 입력)는 자동 전환 후보에서 제외되며, 동시 비교나 업체 테스트로만 수동 사용할 수 있습니다.");
      connected.forEach((p) => { p.today_count += 1; });
      const attachNote = attachments.length
        ? `\n첨부 파일 ${attachments.length}개(${attachments.map((a) => a.name).join(", ")})를 함께 받았습니다. 첨부 본문은 기록에 저장하지 않습니다.`
        : "";
      const conversationId = typeof args.conversation_id === "string" && args.conversation_id
        ? args.conversation_id : null;
      const turnNote = conversationId
        ? `\n이어묻기 ${mockNextTurn(conversationId)}번째 질문입니다(대화 id 유지).` : "";
      const mkAnswer = (p: Provider): Answer => ({
        provider: p.id, name: p.name, model: p.model, latency_ms: 900,
        text: `모의 답변입니다. 실제 AI 호출은 하지 않았습니다.\n\n질문: ${prompt.slice(0, 200)}\n분야: ${specialtyLabel(code)}로 판정했습니다. 실제 프로그램에서는 ${p.name}(${p.model})의 답변이 여기에 표시됩니다.${turnNote}${attachNote}`,
      });
      if (args.mode === "compare") {
        return {
          specialty: code, label: specialtyLabel(code), tags: c.tags,
          attempts: connected.map((p) => ({ provider: p.id, name: p.name, model: p.model, status: "success", message: "답변을 받았습니다.", latency_ms: 900 })),
          answers: connected.map(mkAnswer), conversation_id: conversationId,
        } satisfies ChatResult;
      }
      const first = connected[0] as Provider;
      const second = connected[1];
      // 전환 이력이 보이도록 첫 업체는 한도 실패로 흉내 냅니다(연결 2개 이상일 때).
      const attempts: Attempt[] = second
        ? [
            { provider: first.id, name: first.name, model: first.model, status: "failed", message: "오늘 무료 한도에 걸려 다음 AI로 바꿨습니다.", latency_ms: 310 },
            { provider: second.id, name: second.name, model: second.model, status: "success", message: "답변을 받았습니다.", latency_ms: 880 },
          ]
        : [{ provider: first.id, name: first.name, model: first.model, status: "success", message: "답변을 받았습니다.", latency_ms: 880 }];
      const winner = second ?? first;
      mockHistory.unshift({
        id: Date.now(), ts: new Date().toISOString(), specialty: code,
        provider: winner.id, model: winner.model, status: "success",
        preview: `${specialtyLabel(code)} · ${winner.name}`,
      });
      return { specialty: code, label: specialtyLabel(code), tags: c.tags, attempts, answers: [mkAnswer(winner)], conversation_id: conversationId } satisfies ChatResult;
    }
    case "skill_list": {
      const root = String(args.root ?? "").trim();
      if (!root) throw new Error("INVALID_INPUT:스킬 폴더 경로를 입력해 주세요.");
      // 미리보기에서는 실제 폴더를 읽지 않고 모의 목록만 돌려줍니다.
      return { root, skills: structuredClone(mockSkills), truncated: false } satisfies SkillListResult;
    }
    case "skill_read": {
      const item = mockSkills.find((x) => x.id === args.id);
      if (!item) throw new Error("SKILL_NOT_FOUND:선택한 스킬 파일을 찾지 못했습니다.");
      const body = `# ${item.title}\n\n모의 스킬 본문입니다. 실제 파일은 읽지 않았습니다.\n이 지침을 따르는 척만 하고 실제 AI 호출은 하지 않습니다.`;
      return { id: item.id, title: item.title, description: item.description,
        body, size_bytes: item.size_bytes,
        sensitive_found: mockSensitiveScan(body) } satisfies SkillBody;
    }
    case "sensitive_scan":
      return { found: mockSensitiveScan(String(args.prompt ?? "")) };
    case "chat_stream_start": {
      const prompt = String(args.prompt ?? "");
      const scanAttachments = Array.isArray(args.attachments) ? (args.attachments as Attachment[]) : [];
      const scanText = prompt + scanAttachments.map((a) => `\n${a.text}`).join("");
      if (args.sensitive_confirm !== true && mockSensitiveScan(scanText).length)
        throw new Error("SENSITIVE_CONFIRM_REQUIRED:민감한 정보가 감지됐습니다. 보내기 전에 확인이 필요합니다.");
      const c = mockClassify(prompt);
      const code = typeof args.specialty === "string" && args.specialty ? args.specialty : c.code;
      const connected = mockProviders.filter((p) => p.connected && !p.disabled_reason && !p.conditional);
      if (!connected.length)
        throw new Error("NOT_CONNECTED:자동 전환으로 쓸 수 있는 AI가 없습니다. 조건부 업체(Cerebras·직접 입력)는 자동 전환 후보에서 제외되며, 동시 비교나 업체 테스트로만 수동 사용할 수 있습니다.");
      const attachments = Array.isArray(args.attachments) ? (args.attachments as Attachment[]) : [];
      const requestId = `mock-stream-${++mockStreamSeq}`;
      const streamConversationId = typeof args.conversation_id === "string" && args.conversation_id
        ? args.conversation_id : null;
      void mockStreamRun(requestId, prompt, code, attachments, streamConversationId);
      return { request_id: requestId };
    }
    case "chat_cancel": {
      const id = String(args.request_id ?? "");
      mockCancelledStreams.add(id);
      return { cancelled: true };
    }
    case "quota_get": {
      // rpm/tpm/월간 모의값. null인 항목은 화면에 "정보 없음"으로 표시되는지 확인용입니다.
      const extra: Record<string, Partial<Quota>> = {
        gemini: { rpm_limit: 10, rpm_used: 3, tpm_limit: null, tpm_used: null, tpd_limit: null, tpd_used: null, monthly_limit: null, monthly_used: null, limit_note: "공식 한도 미공개라 자체 상한 분당 10회·하루 100회를 적용합니다." },
        groq: { rpm_limit: 10, rpm_used: 8, tpm_limit: 8000, tpm_used: 3000, tpd_limit: 200000, tpd_used: 61200, monthly_limit: null, monthly_used: null },
        openrouter: { rpm_limit: 20, rpm_used: 18, tpm_limit: null, tpm_used: null, tpd_limit: null, tpd_used: null, monthly_limit: null, monthly_used: null },
        cloudflare: { rpm_limit: 300, rpm_used: 2, tpm_limit: null, tpm_used: null, tpd_limit: null, tpd_used: null, neurons_limit: 10000, monthly_limit: null, monthly_used: null, limit_note: "하루 10,000 Neurons까지 무료 등급이며 결제수단 등록 계정은 초과분이 과금될 수 있습니다. Neurons는 토큰과 단위가 달라 자동 차단하지 않습니다." },
        nvidia: { rpm_limit: 30, rpm_used: 1, limit_note: "공식 한도 미공개라 자체 상한 분당 30회를 적용합니다." },
        glm: { rpm_limit: 60, rpm_used: 1, limit_note: "공식 한도 미공개라 자체 상한 분당 60회를 적용합니다." },
        ollama: { rpm_limit: null, rpm_used: null, tpm_limit: null, tpm_used: null, tpd_limit: null, tpd_used: null, monthly_limit: null, monthly_used: null },
      };
      const ratio = (used?: number | null, limit?: number | null): number =>
        used != null && limit ? used / limit : 0;
      return mockProviders.map((p): Quota => {
        const e = extra[p.id] ?? { rpm_limit: null, rpm_used: null, tpm_limit: null, tpm_used: null, tpd_limit: null, tpd_used: null, monthly_limit: null, monthly_used: null };
        // 백엔드와 같은 기준: 현재 사용량/한도 80% 이상이면 경고.
        const warning = ratio(p.today_count, p.rpd_limit) >= 0.8
          || ratio(e.rpm_used, e.rpm_limit) >= 0.8
          || ratio(e.tpm_used, e.tpm_limit) >= 0.8
          || ratio(e.tpd_used, e.tpd_limit) >= 0.8
          || ratio(e.monthly_used, e.monthly_limit) >= 0.8;
        return {
          provider: p.id, name: p.name, today_count: p.today_count, rpd_limit: p.rpd_limit,
          percent: p.rpd_limit ? Math.floor((p.today_count / p.rpd_limit) * 1000) / 10 : null,
          manifest_warning: null,
          disabled_reason: p.disabled_reason, cooldown_until: p.cooldown_until,
          reset_note: p.local ? "내 PC라 한도가 없습니다." : "내일 오전 9시에 다시 채워집니다.",
          ...e, warning,
        };
      });
    }
    case "history_list":
      return structuredClone(mockHistory);
    case "history_delete": {
      if (typeof args.id === "number") {
        const before = mockHistory.length;
        mockHistory = mockHistory.filter((h) => h.id !== args.id);
        return { deleted: before - mockHistory.length };
      }
      const n = mockHistory.length;
      mockHistory = [];
      return { deleted: n };
    }
    case "settings_get":
      return { ...mockSettings };
    case "settings_set": {
      // 백엔드 개발자 모드 게이트 흉내: mock_mode는 개발자 모드에서만.
      const patch = args as Partial<Settings>;
      const effectiveDev = patch.developer_mode ?? mockSettings.developer_mode ?? false;
      if (patch.mock_mode !== undefined && !effectiveDev)
        throw new Error("DEVELOPER_MODE_REQUIRED:모의 모드 설정은 개발자 모드에서만 바꿀 수 있습니다.");
      mockSettings = { ...mockSettings, ...patch };
      if (patch.developer_mode === false) mockSettings.mock_mode = false;
      return { ...mockSettings };
    }
    case "onboarding_get":
      return { ...mockOnboarding };
    case "onboarding_set": {
      if (typeof args.done === "boolean") mockOnboarding.done = args.done;
      if (typeof args.step === "number")
        mockOnboarding.step = Math.min(4, Math.max(1, Math.round(args.step)));
      return { ...mockOnboarding };
    }
    case "eval_run":
      if (!mockSettings.developer_mode)
        throw new Error("DEVELOPER_MODE_REQUIRED:분류 정확도 평가는 개발자 모드에서만 사용할 수 있습니다.");
      await delay(600); // 실행 중 표시 확인용. 모의 수치이며 실제 측정이 아닙니다.
      return { version: APP_VERSION, sets: structuredClone(mockEvalSets) };
    case "routing_stats":
      if (!mockSettings.developer_mode)
        throw new Error("DEVELOPER_MODE_REQUIRED:라우팅 통계는 개발자 모드에서만 사용할 수 있습니다.");
      return {
        total: 3, questions: 2, questions_today: 2, succeeded: 1, failed: 2,
        success_rate: 1 / 3, avg_latency_ms: 133.3, avg_confidence: 0.77,
        by_provider: [
          { provider: "groq", total: 1, succeeded: 0, avg_latency_ms: 100 },
          { provider: "gemini", total: 1, succeeded: 1, avg_latency_ms: 300 },
        ],
        by_specialty: [{ specialty: "general", total: 3, succeeded: 1, avg_confidence: 0.77 }],
        by_status: [
          { status: "blocked", total: 1 },
          { status: "failed", total: 1 },
          { status: "mock", total: 1 },
        ],
        by_day: [{ day: new Date().toISOString().slice(0, 10), questions: 2, attempts: 3, succeeded: 1 }],
      } satisfies RoutingStats;
    case "conversation_clear": {
      const id = typeof args.conversation_id === "string" && args.conversation_id
        ? args.conversation_id : null;
      const cleared = id
        ? Number(mockConversationTurns.delete(id))
        : mockConversationTurns.size;
      if (!id) mockConversationTurns.clear();
      return { cleared, conversation_id: id };
    }
    case "memory_get":
      return structuredClone(mockMemory);
    case "memory_correct": {
      const from = String(args.from_code ?? "");
      const to = String(args.to_code ?? "");
      if (!from || !to || from === to) return { ok: true };
      const found = mockMemory.corrections.find((c) => c.from_code === from && c.to_code === to);
      if (found) found.count += 1;
      else mockMemory.corrections.push({ id: Date.now(), from_code: from, to_code: to, count: 1 });
      const pref = mockMemory.preferences.find((p) => p.code === to);
      if (pref) pref.weight = Math.round((pref.weight + 0.1) * 100) / 100;
      else mockMemory.preferences.push({ code: to, label: specialtyLabel(to), weight: 0.1 });
      return { ok: true, count: found?.count ?? 1 };
    }
    case "memory_delete": {
      if (typeof args.id === "number") {
        const before = mockMemory.corrections.length;
        mockMemory.corrections = mockMemory.corrections.filter((c) => c.id !== args.id);
        return { deleted: before - mockMemory.corrections.length };
      }
      const n = mockMemory.corrections.length;
      mockMemory.corrections = [];
      return { deleted: n };
    }
    case "memory_clear": {
      const n = mockMemory.corrections.length + mockMemory.preferences.length;
      mockMemory = { corrections: [], preferences: [] };
      return { deleted: n };
    }
    case "mcp_list":
      return structuredClone(mockMcp);
    case "mcp_set_allowed": {
      if (!mockSettings.developer_mode)
        throw new Error("DEVELOPER_MODE_REQUIRED:MCP 허용 변경은 개발자 모드에서만 사용할 수 있습니다.");
      const item = mockMcp.find((m) => m.id === args.id);
      if (!item) throw new Error("INVALID_INPUT:알 수 없는 MCP 항목입니다.");
      if (!item.verified && args.allowed === true)
        throw new Error("MCP_UNVERIFIED:검증되지 않은 MCP는 허용할 수 없습니다.");
      item.allowed = args.allowed === true;
      return { ...item };
    }
    default:
      throw new Error(`INTERNAL:모의에서 지원하지 않는 명령입니다: ${cmd}`);
  }
}

