// PickZero 설정·기억 결함(DU2) 회귀 검사.
// 사용법: cd app/src && npm run build:dev   (dist/contract.js·mock.js 생성)
//         node app/tools/check_settings_memory_du2.mjs
//         cd app/src && npm run build       (검사 뒤 프로덕션 dist 복원)
// mock.js가 없는 프로덕션 dist에서는 모의 동작 검사를 건너뛰고
// 정적 검사만 합니다(건너뜀을 출력에 명시합니다).
// 의존성: Node 표준 라이브러리만. 네트워크 없음.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  FALLBACK_SPECIALTIES, isValidSettingsResponse, validateFieldsResponse,
  validateMemoryData, validateQuotaList,
} from "../dist/contract.js";

let checks = 0;
const eq = (a, b, msg) => { checks++; assert.equal(a, b, msg); };
const ok = (v, msg) => { checks++; assert.ok(v, msg); };

const correction = {
  id: 1, from_code: "writing:blog", to_code: "writing:devlog",
  from_label: "블로그 글", to_label: "개발일지", count: 2,
  updated_at: "2026-12-17T17:42:00+09:00",
};
const preferences = [
  { code: "writing:devlog", label: "개발일지", weight: 2,
    manual_weight: 0, learned_weight: 2,
    updated_at: "2026-12-17T17:42:00+09:00" },
  { code: "writing:blog", label: "블로그 글", weight: -1,
    manual_weight: 0, learned_weight: -1,
    updated_at: "2026-12-17T17:42:00+09:00" },
];
const valid = { corrections: [correction], preferences };
eq(validateMemoryData(valid), valid, "정상 응답 통과");
// 빈 updated_at은 전체 오류가 아니라 표시 폴백이다.
ok(validateMemoryData({
  corrections: [{ ...correction, updated_at: "" }],
  preferences: preferences.map((p) => ({ ...p, updated_at: "" })),
}), "빈 updated_at 통과");
// 의미 검증: from==to·미지 코드·쌍 중복·가중치·라벨·updated_at 손상 거부.
for (const bad of [
  { corrections: [{ ...correction, to_code: "writing:blog", to_label: "블로그 글" }], preferences: [] },
  { corrections: [{ ...correction, from_code: "unknown:code" }], preferences: [] },
  { corrections: [correction, { ...correction, id: 2 }], preferences: [] },
  { corrections: [{ ...correction, count: 1_000_001 }], preferences: [] },
  { corrections: [{ ...correction, from_label: "다른 라벨" }], preferences: [] },
  { corrections: [{ ...correction, from_label: "블로그\n글" }], preferences: [] },
  { corrections: [{ ...correction, updated_at: "x".repeat(65) }], preferences: [] },
  { corrections: [correction], preferences: [{ ...preferences[0], code: "unknown:code" }] },
  { corrections: [correction], preferences: [{ ...preferences[0], weight: 11 }] },
  { corrections: [correction], preferences: [{ ...preferences[0], weight: 1 }] },
  { corrections: [correction], preferences: [{ ...preferences[0], learned_weight: 5, weight: 5 }] },
  { corrections: [], preferences: [{ ...preferences[0], learned_weight: 2 }] },
  { corrections: [], preferences: [{ ...preferences[0], label: "다른 라벨" }] },
]) eq(validateMemoryData(bad), null, `의미 손상 거부: ${JSON.stringify(bad)}`);
// RX SV7 역방향: 교정 유도 학습이 있는데 가중치 행이 없으면 거부.
eq(validateMemoryData({ corrections: [correction],
  preferences: [preferences[0]] }), null, "RX SV7 역방향 행 누락 거부");
// RX TN6: 수동 성분 범위 밖(±10 초과)은 손상 응답으로 거부.
eq(validateMemoryData({ corrections: [],
  preferences: [{ code: "writing:blog", label: "블로그 글", weight: 10,
    manual_weight: 15, learned_weight: 0, updated_at: "" }] }), null,
  "RX TN6 수동 범위 밖 거부");
// 성분 합이 상한을 넘는 총합 클램프는 정상이다.
ok(validateMemoryData({
  corrections: [{ ...correction, count: 20 }],
  preferences: [
    { code: "writing:devlog", label: "개발일지", weight: 10,
      manual_weight: 0, learned_weight: 20, updated_at: "" },
    { code: "writing:blog", label: "블로그 글", weight: -10,
      manual_weight: 0, learned_weight: -10, updated_at: "" },
  ],
}), "클램프 총합 통과");

// RX UI7: percent 손상 1건은 전체 거부 대신 null로 낮춘다.
{
  const q = { provider: "x", name: "X", today_count: 1, rpd_limit: 10,
    percent: "깨짐", disabled_reason: null, cooldown_until: null,
    reset_note: "" };
  const out = validateQuotaList([q]);
  ok(out && out[0].percent === null, "RX UI7 percent만 null 강등");
  eq(validateQuotaList([{ ...q, percent: 0.5, today_count: -1 }]), null,
    "RX UI7 다른 수치 손상은 전체 거부 유지");
}
// fields 응답 순서 정규화: 뒤집힌 응답도 내장 표 순서로 돌아온다.
const reversed = [...FALLBACK_SPECIALTIES].reverse()
  .map(([code, label]) => ({ code, label }));
eq(JSON.stringify(validateFieldsResponse(reversed)),
  JSON.stringify(FALLBACK_SPECIALTIES), "fields 순서 정규화");

// 설정 응답 형태 검증.
ok(isValidSettingsResponse({
  theme: "dark", save_body: false, mock_mode: false,
  privacy_first: true, developer_mode: false,
}), "정상 설정 응답");
for (const bad of [null, "settings", [], {},
  { theme: "blue", save_body: false, mock_mode: false, privacy_first: true },
  { theme: "dark", save_body: "yes", mock_mode: false, privacy_first: true },
  { theme: "dark", save_body: false, mock_mode: false, privacy_first: true, developer_mode: 1 },
]) eq(isValidSettingsResponse(bad), false, `손상 설정 거부: ${JSON.stringify(bad)}`);

// 정적 배선 검사(main.ts·mock.ts).
const here = path.dirname(fileURLToPath(import.meta.url));
const main = fs.readFileSync(path.join(here, "..", "src", "main.ts"), "utf8");
const mock = fs.readFileSync(path.join(here, "..", "src", "mock.ts"), "utf8");
const has = (src, needle, msg) => ok(src.includes(needle), msg);
// 옛 설정 재시도 개발자 되살림 차단.
has(main, 'settingsLatestPatchSeq.set("developer_mode", intentPatchSeq)', "개발자 의도 순번 등록");
has(main, 'settingsLatestPatchSeq.set("mock_mode", intentPatchSeq)', "모의 순번 등록");
// 교정 배지 과장 정정·해시 고지·once_key 한계.
has(main, "자동 반영 후보: 같은 원래 분야 교정 중 횟수가 가장 많을 때만 적용", "배지 정정");
ok(!main.includes("모든 질문</strong>에 전역으로 자동 반영"), "옛 과장 문구 없음");
has(main, "분야 쌍과 질문의 해시(앞 40자리)를 최근 1,000개까지 보관합니다", "해시 저장 고지");
has(main, "1,000개를 넘겨 밀려난 옛 질문은 다시 보내면 다시 셀 수", "once_key 한계 고지");
// 온보딩 조회 저장 큐 대기.
has(main, "await onboardingPersistChain;\n  return withTimeout(invoke<Onboarding>", "온보딩 조회 큐 대기");
// app_get_info·settings_get 타임아웃·해제.
has(main, "mockInfoFailed = true;", "모의 토글 조회 실패 해제");
has(main, 'withTimeout(\n        invoke<AppInfo>("app_get_info"), "앱 정보 조회")', "app_get_info 타임아웃");
has(main, "async function fetchDbSettings()", "설정 조회 경합 가드");
has(main, "settingsPendingPatches.length > 0 || developerChangePending()", "저장 큐 경합 시 adopt 보류");
// 본문 끄기 잔존 고지 보류.
has(main, "pendingSaveBodyOffNotice = true;", "본문 끄기 고지 보류");
has(main, "takeSaveBodyOffNotice()", "본문 끄기 고지 소진");
// 의도·패치 대기 중 재렌더 표시 정합.
has(main, "const developerShownMode", "표시용 개발자 모드 단일 기준");
has(main, "${developerShown ? `<div class=\"switch-row\"><div><label for=\"set-mock\">", "모의 섹션 의도 표시");
// 교정 삭제 후 프론트 기록 비우기.
has(main, "forgetRecordedCorrections(`${target.from_code}->${target.to_code}`)", "삭제 후 기록 비우기");
has(main, "forgetRecordedCorrections();", "전부삭제 후 기록 비우기");
// 성분 가중치 표시 클램프.
has(main, "const fmtComponentWeight", "성분 표시 클램프");
has(main, "const prefLabel", "RX TN3 선호 라벨 공백 폴백");
has(main, "수동 선호 가중치 실제", "RX UO4 확인창 실제값");
// 교정 from 절단 미리보기 오염 방지.
has(main, "&& !previewClassifySample(rawPrompt).truncated) {", "절단 질문 교정 미기록");
// adoptDbSettings syncAppMock 단일화.
const adoptStart = main.indexOf("function adoptDbSettings(");
const adoptBody = main.slice(adoptStart, main.indexOf("type FetchDbSettingsResult", adoptStart));
has(adoptBody, "syncAppMock();", "adopt에서 syncAppMock 단일화");
has(adoptBody, "closeSettingsAuthority();", "손상 응답 닫는 기본값");
// 부트 손상 응답·loadFields 재시도.
has(main, "isValidSettingsResponse(settingsResult.value)", "부트 손상 응답 판정");
has(main, "function scheduleFieldsRetry()", "loadFields 재시도 경로");
has(main, "scheduleFieldsRetry();", "loadFields 재시도 예약");
// 모의 맥락 상한·비교 오염·id·updated_at·once 가지치기.
has(mock, "const MOCK_CONTEXT_MAX_MESSAGES = 20;", "모의 맥락 20메시지");
has(mock, "const MOCK_CONTEXT_MAX_CHARS = 100_000;", "모의 맥락 100,000자");
has(mock, "const MOCK_CONTEXT_TTL_MS = 30 * 60 * 1000;", "모의 맥락 30분");
has(mock, 'args.mode !== "compare"', "비교 맥락 미전송");
has(mock, "mockCorrectionSeq = Math.max(mockCorrectionSeq,", "모의 교정 id 단조 증가");
has(mock, "while (mockCorrectionOnceKeys.size > 1000)", "모의 once 가지치기");
has(mock, "updated_at: unchanged ? prev.updated_at : mockNow()", "모의 선호 시각 보존");

// 모의 동작 검사(dev dist에 mock.js가 있을 때만).
const mockDist = path.join(here, "..", "dist", "mock.js");
if (fs.existsSync(mockDist)) {
  const { mockInvoke } = await import("../dist/mock.js");
  const send = (args) => mockInvoke("chat_send", {
    prompt: "블로그 글 제목을 만들어줘", mode: "auto",
    sensitive_confirm: true, sensitive_context_confirm: true, ...args,
  });
  // 비교는 conversation_id가 와도 맥락을 만들지 않는다.
  await send({ mode: "compare", confirm: true, conversation_id: "du2-compare" });
  const cleared = await mockInvoke("conversation_clear",
    { conversation_id: "du2-compare" });
  eq(cleared.cleared, 0, "비교 맥락 미추가");
  // 교정 id 중복 없음 + 선호 updated_at 일괄 교체 없음.
  const before = await mockInvoke("memory_get", {});
  const designBefore = before.preferences.find((p) => p.code === "game:design");
  const c1 = await mockInvoke("memory_correct",
    { from_code: "general", to_code: "math", once_key: "du2-key-0001" });
  const c2 = await mockInvoke("memory_correct",
    { from_code: "general", to_code: "translate", once_key: "du2-key-0002" });
  ok(c1.id !== c2.id, "모의 교정 id 중복 없음");
  const after = await mockInvoke("memory_get", {});
  eq(after.preferences.find((p) => p.code === "game:design").updated_at,
    designBefore.updated_at, "모의 선호 updated_at 보존");
  eq(validateMemoryData(after)?.corrections.length,
    after.corrections.length, "모의 분야 기억 의미 검증 통과");
  // 교정 학습 자동 반영: general->math 3회 뒤 일반 판정이 수학으로 뒤집힌다.
  await mockInvoke("memory_correct",
    { from_code: "general", to_code: "math", once_key: "du2-key-0003" });
  await mockInvoke("memory_correct",
    { from_code: "general", to_code: "math", once_key: "du2-key-0004" });
  const classified = await mockInvoke("classify", { prompt: "안녕" });
  eq(classified.code, "math", "모의 교정 학습 자동 반영");
  ok(classified.evidence.some((e) => e.startsWith("수정 학습 3회")),
    "모의 교정 학습 근거 표기");
} else {
  console.log("주의: dist/mock.js 없음(프로덕션 dist) — 모의 동작 검사 건너뜀. build:dev 뒤 다시 실행할 것");
}

console.log(`결과: PASS (DU2 설정·기억 검사 ${checks}건)`);
