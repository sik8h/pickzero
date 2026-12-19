// PickZero 전역 UI·토스트 EG2 정적 검사 (감사 OH·OU·NJ 후속).
// 사용법: node app/tools/check_global_ui_eg2.mjs (어느 폴더에서 실행해도 됨)
// 의존성: Node 표준 라이브러리만. 네트워크·실API 없음.
//
// 검사 대상:
//  1. onboarding-connected 배너 회복·닫기·상태변화 재표시
//  2. 포커스 기억 오염 차단(본문 한정·유효성 검사·폴백)
//  3. 홈·비교 빈 상태 다시 확인 버튼+실패 고지
//  4. 토스트 심각도 계약(alert 8종·즉시 고지·큐 하드 상한)
//  5. 토스트 병합 행동 보존·대기 초과 우선 보존
//  6. NJ 빈 간격 자리 유지 의도 주석(레이아웃 무변경)
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const readApp = (rel) => fs.readFileSync(path.join(appDir, rel), "utf8");
let checks = 0;
const ok = (cond, label) => { assert.ok(cond, label); checks++; };
const count = (src, needle) => src.split(needle).length - 1;

const main = readApp("src/main.ts");
const contract = readApp("src/contract.ts");
const styles = readApp("src/styles.css");
const contractMd = readApp("CONTRACT.md");
const ipcCheck = readApp("scripts/check_ipc_types.py");

// 1. 온보딩 배너
ok(main.includes("function syncOnboardingConnectedBanner(ok: boolean)"),
  "배너 동기화 단일 함수");
ok(count(main, "syncOnboardingConnectedBanner(true)") === 1
  && count(main, "syncOnboardingConnectedBanner(false)") === 1,
  "adopt 성공 해제·mark 실패 갱신 각 1곳");
ok(main.includes('"onboarding-connected", { dismissible: true }'),
  "닫을 수 있는 배너 부분");
ok(main.includes("bannerDismissed") && main.includes("이 안내 닫기"),
  "닫기 기록+버튼");
ok(main.includes("onboardingConnectedArmed = true;"),
  "안내 완료 뒤 동기화 켜짐");

// 2. 포커스 오염
ok(main.includes("function isFocusableRestoreTarget("), "유효성 검사 함수");
ok(main.includes('el.closest("[hidden], [inert], [aria-hidden=\'true\']")'),
  "hidden/inert/aria-hidden 제외");
ok(count(main, 'target?.closest("#screen")') === 1, "기억은 본문 한정");
ok(main.includes("screenFocusKey.delete(screen)"), "오염 기억 삭제");
ok(main.includes("restoreDialogFocus") && main.includes("toastReturnFocus"),
  "AQ2/CM2 포커스 복원 유지");

// 3. 빈 상태 다시 확인
ok(count(main, 'id="home-recheck"') === 1, "홈 다시 확인 버튼 1곳");
ok(count(main, 'id="compare-recheck"') === 1, "비교 다시 확인 버튼 1곳");
ok(main.includes("async function recheckStatusFromEmpty("), "재조회 공통 경로");
ok(main.includes('undefined, "alert")'), "재조회 실패 alert 토스트");

// 4. 심각도 계약
const alertCodes = [...contract.matchAll(/(\w+): \{[^}]*severity: "alert"/g)]
  .map((m) => m[1]).sort();
assert.deepEqual(alertCodes, [
  "BILLING_CONFIRM_REQUIRED", "COST_GUARD_BLOCKED", "INTERNAL",
  "MANIFEST_FALLBACK", "MCP_UNVERIFIED", "PAYMENT_REQUIRED",
  "SENSITIVE_CONFIRM_REQUIRED", "SKILL_PATH_BLOCKED",
], "alert 8종 고정");
checks++;
ok(count(contract, 'severity: "polite"') === 22, "polite 22종");
ok(main.includes("toast(friendlyError(raw), actions, parsed.severity)"),
  "toastError 심각도 전달");
ok(count(main, "announce(msg, true)") === 4, "alert 즉시 고지 4지점");
ok(main.includes("announceQueue.splice(at, 0, item)"),
  "assertive 고지 FIFO 삽입(ET2 역순·기아 방지)");
ok(!main.includes("announceQueue.unshift"), "assertive 역순 삽입 잔존 0건");
ok(main.includes("const TOAST_QUEUE_MAX = 5;"), "대기 하드 상한 5");
ok(contractMd.includes("토스트 심각도 계약(OU)")
  && contractMd.includes("대기 상한은 5건 하드"),
  "CONTRACT.md 심각도·상한 명시");
ok(ipcCheck.includes("want_alert") && ipcCheck.includes("EG2"),
  "검사기 alert 집합·바늘 고정");

// 5. 병합 행동 보존
ok(count(main, "mergeToastActions(toastShowingActions, actions)") === 1,
  "표시 중 병합 행동 보존");
ok(count(main, "mergeToastActions(queued.actions, actions)") === 1,
  "대기 중 병합 행동 보존");
ok(main.includes('q.severity === "polite" && !(q.actions?.length)'),
  "대기 초과 행동없음 우선 제거");
ok(main.includes("toastPauseReasons"), "큐 일시정지 유지");

// 6. NJ 자리 유지 의도
ok(styles.includes("#banner[hidden]{display:block;visibility:hidden}"),
  "숨긴 배너 자리 유지 무변경");
ok(styles.includes(".classify-bar[hidden]{display:flex;visibility:hidden}"),
  "숨긴 classify-bar 자리 유지 무변경");
ok(styles.includes("NJ 빈 간격") && styles.includes("흔들리지 않게"),
  "자리 유지 의도 주석");
ok(styles.includes(".banner-dismiss{min-height:44px"),
  "닫기 버튼 44px");

console.log(`check_global_ui_eg2: ${checks} checks PASS`);
