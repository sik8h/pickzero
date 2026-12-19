// PickZero 설정·분야 기억 결함(CV2) 회귀 검사.
// 사용법: cd app/src && npm run build   (dist/contract.js 생성)
//         node app/tools/check_settings_memory_cv2.mjs
// 의존성: Node 표준 라이브러리만. 네트워크 없음.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { validateMemoryData } from "../dist/contract.js";

let checks = 0;
const eq = (a, b, msg) => { checks++; assert.equal(a, b, msg); };
const ok = (v, msg) => { checks++; assert.ok(v, msg); };

const correction = {
  id: 1, from_code: "writing:blog", to_code: "writing:devlog",
  from_label: "블로그 글", to_label: "개발일지", count: 2,
  updated_at: "2026-12-17T17:42:00+09:00",
};
const preference = {
  code: "writing:devlog", label: "개발일지", weight: 2,
  manual_weight: 0, learned_weight: 2,
  updated_at: "2026-12-17T17:42:00+09:00",
};
// RX SV7: 백엔드는 교정 양쪽 분야의 가중치 행을 모두 보냅니다.
const fromPreference = {
  code: "writing:blog", label: "블로그 글", weight: -1,
  manual_weight: 0, learned_weight: -1,
  updated_at: "2026-12-17T17:42:00+09:00",
};
const valid = { corrections: [correction],
  preferences: [preference, fromPreference] };

// 정상·빈 응답 통과.
eq(validateMemoryData(valid), valid, "정상 응답 통과");
ok(validateMemoryData({ corrections: [], preferences: [] }), "빈 응답 통과");
// 라벨 빈 문자열은 화면 폴백 대상이라 통과, updated_at 파싱 실패도 표시 폴백.
ok(validateMemoryData({
  corrections: [{ ...correction, from_label: "", updated_at: "unknown" }],
  preferences: [preference, fromPreference],
}), "빈 라벨·시각 폴백 통과");
// DU2: 빈 updated_at 1건이 분야 기억 전체 오류가 되지 않는다.
ok(validateMemoryData({
  corrections: [{ ...correction, updated_at: "" }],
  preferences: [{ ...preference, updated_at: "" },
    { ...fromPreference, updated_at: "" }],
}), "빈 updated_at 폴백 통과(DU2)");

// 구조 손상 거부(결함2): 배열 아님·항목 아님·count/id/가중치 손상·중복.
for (const bad of [
  null, [], "memory", {},
  { corrections: {}, preferences: [] },
  { corrections: [], preferences: null },
  { corrections: [null], preferences: [] },
  { corrections: [{ ...correction, count: "2" }], preferences: [] },
  { corrections: [{ ...correction, count: 0 }], preferences: [] },
  { corrections: [{ ...correction, count: 1.5 }], preferences: [] },
  { corrections: [{ ...correction, id: 0 }], preferences: [] },
  { corrections: [{ ...correction, id: 2 ** 53 }], preferences: [] },
  { corrections: [{ ...correction, from_code: "" }], preferences: [] },
  { corrections: [{ ...correction, from_label: 3 }], preferences: [] },
  { corrections: [correction, correction], preferences: [] },
  { corrections: [], preferences: [{ ...preference, weight: NaN }] },
  { corrections: [], preferences: [{ ...preference, manual_weight: Infinity }] },
  { corrections: [], preferences: [{ ...preference, learned_weight: "2" }] },
  { corrections: [], preferences: [preference, preference] },
]) eq(validateMemoryData(bad), null, `손상 응답 거부: ${JSON.stringify(bad)}`);

// main.ts 배선 순서·가드 정적 검사(결함1·3·4·5).
const here = path.dirname(fileURLToPath(import.meta.url));
const main = fs.readFileSync(path.join(here, "..", "src", "main.ts"), "utf8");
const settingsStart = main.indexOf("async function renderSettings()");
const settings = main.slice(settingsStart, main.indexOf("/* ---------- 첫 실행 마법사", settingsStart));
ok(settingsStart >= 0, "renderSettings 존재");
// 결함1: 컨트롤 핸들러 연결이 app_get_info 조회 시작보다 앞선다.
ok(settings.indexOf('$<HTMLInputElement>("set-save-body").onchange')
  < settings.indexOf('invoke<AppInfo>("app_get_info")'), "핸들러 선연결");
ok(settings.indexOf("wizardBtn.onclick")
  < settings.indexOf('invoke<AppInfo>("app_get_info")'), "마법사 버튼 선연결");
ok(settings.includes("mockInfoPending"), "모의 토글 조회 전 비활성화");
ok(settings.includes("developerLatestIntent()?.on ?? developerMode"),
  "재렌더 시 최종 의도 표시");
// 결함4: 중간 의도 건너뜀·토스트/재렌더 억제·최종 의도 기준.
ok(main.includes("developerIntents"), "개발자 의도 스택");
ok(main.includes("developerSuppressedOutcome"), "중간 확정 표시 억제");
ok(main.includes("deferUi: superseded"), "중간 내비 재렌더 억제");
// 결함5: 실패 시 settings_get 재조회 + 옛 재시도 차단.
ok(settings.includes('invoke<Settings>("settings_get")'), "실패 롤백 DB 재조회");
ok(settings.includes("settingsLatestPatchSeq"), "재시도 최신 의도 가드");
ok(settings.includes("옛 재시도를 적용하지 않았습니다"), "옛 재시도 차단 안내");
// 결함2·3: 메모리 검증 경유 + 라벨·갱신 시각 사용.
ok(main.includes("validateMemoryData(raw)"), "메모리 응답 검증 경유");
ok(main.includes("c.from_label") && main.includes("c.to_label"), "교정 라벨 사용");
ok(main.includes("fmtUpdatedAt(c.updated_at)"), "교정 갱신 시각 표시");
ok(main.includes("fmtUpdatedAt(p.updated_at)"), "가중치 갱신 시각 표시");
ok(main.includes("memory-retry"), "손상 시 재시도 버튼 경로 유지");

console.log(`결과: PASS (CV2 설정·분야 기억 검사 ${checks}건)`);
