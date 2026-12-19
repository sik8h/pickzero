// PickZero 접근성·토스트·전역 UI ET2 정적 검사 (감사 QK/RD/RY 후속).
// 사용법: node app/tools/check_global_ui_et2.mjs (어느 폴더에서 실행해도 됨)
// 의존성: Node 표준 라이브러리만. 네트워크·실API 없음.
//
// 검사 대상(결함 15건):
//  1. announce 상한·alert FIFO·polite 기아 방지·타이머 취소 없음
//  2. polite 토스트 지연 상한·폐기 요약 고지
//  3. alert 표시 FIFO·polite 선점·행동 보존
//  4. 대화상자 중 토스트 접근(inert 아님·Alt+T)·행동 폐기 보호
//  5. 토스트 행동 예외 종료·행동 상한
//  6. 토스트 전환 focus 일시정지 유지
//  7. toastReturnFocus stale 차단
//  8. 입력 합산 지연 고지 세대·재계산
//  9. 포커스 기억 오염 변형 차단
// 10. 배너 동일 문구 재렌더 방지·닫기 포커스 유지
// 11. 대화 상태바 동일 내용 무교체·포커스 유지
// 12. checkbox·radio·range·file·color·button Alt+T 허용, contenteditable 차단+도움말 정합
// 13. home-send-note 라이브 제거·변경 시에만 갱신
// 14. trapDialogKeys 선택자 확장
// 15. 배너 닫기 버튼 aria-label 식별
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
// RS: 문자열 존재 검사가 주석 속 상수로 통과하지 않게, .ts 소스는
// 줄 단위 주석(// 줄·/* */ 블록)을 제거한 뒤 대조한다. 코드 뒤
// 꼬리 주석·정규식 리터럴은 건드리지 않는다.
const stripComments = (src) => {
  const out = [];
  let inBlock = false;
  for (const line of src.split("\n")) {
    const trimmed = line.trimStart();
    if (inBlock) {
      if (trimmed.includes("*/")) inBlock = false;
      out.push("");
      continue;
    }
    if (trimmed.startsWith("//")) { out.push(""); continue; }
    if (trimmed.startsWith("/*")) {
      if (!trimmed.includes("*/")) inBlock = true;
      out.push("");
      continue;
    }
    out.push(line);
  }
  return out.join("\n");
};
const readApp = (rel) => {
  const text = fs.readFileSync(path.join(appDir, rel), "utf8");
  return rel.endsWith(".ts") ? stripComments(text) : text;
};
let checks = 0;
const ok = (cond, label) => { assert.ok(cond, label); checks++; };
const count = (src, needle) => src.split(needle).length - 1;

const main = readApp("src/main.ts");
const contractMd = readApp("CONTRACT.md");
const readme = readApp("README.md");

// 1. announce
ok(main.includes("const ANNOUNCE_QUEUE_MAX = 8;"), "announce 대기 상한 8");
ok(main.includes("announceQueue.splice(at, 0, item)"), "assertive FIFO 삽입");
ok(!main.includes("announceQueue.unshift"), "assertive 역순 삽입 0건");
ok(main.includes("q.skipped < 2"), "polite 기아 방지(2회 밀림)");
ok(!main.includes("announceNext"), "진행 중 고지 타이머 취소 경로 0건");
ok(main.includes("announceDropped"), "announce 생략 건수 고지");

// 2·3. 토스트 순서·지연·폐기
ok(main.includes("const TOAST_QUEUE_MAX = 5;"), "토스트 대기 상한 5");
ok(main.includes("function insertToastItem"), "alert FIFO 삽입 함수");
ok(!main.includes("toastQueue.unshift"), "alert 역순 삽입 0건");
ok(main.includes("function preemptShowingPolite"), "alert polite 선점");
ok(main.includes("remainingMs"), "선점 polite 남은 시간 보존");
ok(main.includes("TOAST_AGED_MS = 15_000"), "polite 기아 방지 15초");
ok(main.includes("function capToastBacklog"), "대기 적체 시 표시 시간 상한");
ok(main.includes("noteToastDropped"), "폐기 건수 기록");
ok(main.includes("summary: true"), "폐기 요약 토스트");
ok(main.includes("Math.min(10_000,"), "토스트 최대 표시 10초");

// 4. 대화상자 토스트 접근
ok(main.includes("(toastEl as HTMLElement & { inert: boolean }).inert = false"),
  "대화상자 중 토스트 inert 아님");
ok(!main.includes('["#toast", ".skip-link"]'), "토스트 inert 묶음 잔존 0건");
ok(main.includes("if (!toastShowing) return false;"),
  "Alt+T 대화상자 중 허용(focusToast)");
ok(main.includes("!isDialogOpen()\n        ? [(q: ToastItem)"),
  "대화상자 중 행동 있는 알림 폐기 금지");
ok(main.includes("확인할 알림"), "대화상자 닫힘 뒤 알림 재고지");

// 5. 행동 예외·상한
ok(main.includes("const TOAST_ACTIONS_MAX = 4;"), "행동 상한 4");
ok(main.includes("try { a.run(); } catch { failed = true; }"),
  "행동 예외 포착");
ok(main.includes("알림 버튼 동작에 실패했습니다"), "행동 실패 고지");
ok(main.includes("if (ran) return;"), "행동 이중 실행 차단");

// 6·7. 전환 일시정지·복원 stale
ok(main.includes('if (t.contains(document.activeElement)) toastPauseReasons.add("focus")'),
  "전환 뒤 focus 일시정지 재동기화");
ok(main.includes("if (to) toastReturnFocus = null;"),
  "포커스 이탈 시 복원 대상 폐기");
ok(main.includes("if (!wasShowing) toastReturnFocus = null;"),
  "새 토스트 묶음 옛 복원 대상 폐기");

// 8. 입력 합산 옛 고지
ok(main.includes("inputTotalAnnounceSeq"), "입력 합산 고지 세대");
ok(main.includes("const estNow = estimateHomeInputTotal("),
  "발화 시점 합산 재계산");
ok(!main.includes("const totalNow = est.total;"), "캡처한 옛 합산 고지 0건");
ok(count(main, "window.clearTimeout(inputTotalAnnounceTimer)") >= 3,
  "입력 합산 타이머 취소 지점");

// 9. 포커스 기억 오염
ok(main.includes("renderedScreen !== currentScreen"),
  "이동 중 옛 DOM 포커스 기록 차단");
ok(main.includes("document.querySelectorAll(key).length === 1"),
  "중복 키 기록 차단");
ok(main.includes('el.id === "home-send-note"'), "안내 문구 기억 제외");
ok(main.includes("matches.length === 1"), "중복 키 복원 차단");

// 10·15. 배너
ok(main.includes("existing.text === text"), "배너 동일 문구 재렌더 방지");
ok(main.includes("data-banner-key"), "배너 닫기 포커스 이어붙이기 키");
ok(main.includes("`이 안내 닫기: ${part.text.slice(0, 60)}`"),
  "배너 닫기 aria-label 식별");
ok(!main.includes('btn.setAttribute("aria-label", "이 안내 닫기")'),
  "동일 aria-label 잔존 0건");

// 11. 대화 상태바
ok(main.includes("lastConversationBarHtml"), "상태바 동일 내용 무교체");
ok(main.includes("detailsWasOpen"), "상태바 details 열림 보존");
ok(main.includes("focusInBar"), "상태바 포커스 이어붙이기");

// 12. 입력 과차단+도움말
ok(main.includes('"text", "search", "url", "tel", "email", "password", "number"'),
  "글자 입력 칸만 typing");
ok(!main.includes('target.matches("input, textarea, select")'),
  "전 입력 과차단 잔존 0건");
ok(main.includes("체크 상자·라디오·슬라이더·파일·색상(color)·버튼(button) 입력 칸에")
  && main.includes("편집 가능 영역(contenteditable)에 포커스가 있을 때는 동작하지 않습니다"),
  "도움말 Alt+T 허용 범위·contenteditable 차단 명시");
ok(main.includes("확인 창·마법사가 열려 있는 동안에도 동작해"),
  "도움말 대화상자 Alt+T 명시");
ok(readme.includes("체크 상자·라디오·슬라이더·파일·색상(color)·버튼(button) 입력 칸")
  && readme.includes("편집 가능 영역(contenteditable)")
  && readme.includes("Shift+F5"),
  "README Alt+T 허용 범위·contenteditable 차단·Shift+F5 명시");

// 13. home-send-note 라이브
ok(main.includes('id="home-send-note"></p>'), "home-send-note 라이브 제거");
ok(!main.includes('id="home-send-note" role="status"'),
  "home-send-note role=status 잔존 0건");
ok(main.includes("function setTextIfChanged"), "변경 시에만 텍스트 갱신");

// 14. trapDialogKeys
for (const needle of ["summary", "[contenteditable]", "audio[controls]",
  "video[controls]", "iframe", "[tabindex]", "radioKeep"])
  ok(main.includes(needle), `trap 선택자 포함: ${needle}`);
ok(main.includes("el.tabIndex < 0"), "trap tabindex=-1 제외");

// 계약 문서
ok(contractMd.includes("ET2"), "CONTRACT.md ET2 절");
ok(contractMd.includes("146px"), "CONTRACT.md 빈 간격 사실 분리 유지");

console.log(`check_global_ui_et2: ${checks} checks PASS`);
