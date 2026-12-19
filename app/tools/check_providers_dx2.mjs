// PickZero 업체 화면·키 DX2 정적 검사 (MO·KQ·LG·LL 감사 반영).
// 사용법: node app/tools/check_providers_dx2.mjs (어느 폴더에서 실행해도 됨)
// 의존성: Node 표준 라이브러리만. 네트워크·실API 없음.
//
// 검사 대상:
//  1. 업체 테스트(단건·전부) 종료 후 상태 재조회(전부는 1회 합병)
//  2. orphan Ollama 빈 키 삭제 확인(카드·마법사)
//  3. 재조회 실패 단정 문구 3건 정정 + 마법사 신선도·폴백 배너
//  4. 차단 업체 마법사 문구 사유별 구분 + 재렌더 무음 소실 고지
//  5. 링크 버튼명 "페이지 열기 ↗" 단정 0건 + 무반응 고지·주소 병기
//  6. 도움말 순서(과금 확인·주소/모델 확인이 저장보다 먼저)
//  7. safeKeyUrl 정규화 표기 차이 정합(원문 반환)
//  8. 기존 동작 유지(CU2 강제 재조회·unknown 강제, "새 창" 0건 등)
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
const count = (hay, needle) => hay.split(needle).length - 1;

const main = readApp("src/main.ts");

// 1. 테스트 종료 후 재조회
ok(main.includes("await runTest(b.dataset.test as string);")
  && main.includes("await refreshProvidersAfterAction(id);"),
  "단건 테스트 뒤 재조회");
ok(main.includes("if (done > 0) await refreshProvidersAfterAction();"),
  "전부 테스트 뒤 재조회 1회 합병(done>0)");
ok(count(main, "refreshProvidersAfterAction()") === 2,
  "테스트 재조회 호출 단건+전부 2곳");
ok(main.includes("const refreshProvidersAfterAction = async"), "강제 refresh 합병 함수");
ok(main.includes("rec.recovery !== undefined) appendTestRecovery(id, rec.recovery)"),
  "재렌더 뒤 테스트 복구 버튼 재생성");

// 2. orphan 빈 키 확인 (카드·마법사 2곳)
ok(main.includes('isOllamaLocal(provider) && !key && (provider.last4 || forceSave\n          || provider.key_state === "orphan")')
  && main.includes('isOllamaLocal(p) && !key && (p.last4 || forceEmptySave\n      || p.key_state === "orphan")'),
  "orphan 빈 키 확인 조건 카드·마법사");
ok(count(main, "그 고아 키가 삭제되고 키 없이") === 2,
  "orphan 삭제 확인 문구 카드·마법사");

// 3. 재조회 실패 단정 정정 + 마법사 배너
ok(count(main, "${requeryBadgeNote()}") === 3, "배지 문구 3건 조건부 전환");
ok(count(main, "위 배지는 실패 뒤 다시 조회한 상태입니다.") === 1,
  "단정 문구는 재조회 성공 분기 1곳만");
ok(main.includes("현재 키 상태는 확인하지 못했으니 배지를 현재 상태로 단정하지 마세요"),
  "실패 사실과 확인 불가 구분");
ok(main.includes("const wizardStatusBanner") && main.includes("${wizardStatusBanner()}${body}"),
  "마법사 신선도·폴백 배너 삽입");
ok(main.includes("매니페스트 폴백 상태인 업체가 있습니다")
  && main.includes("업체 목록 새로고침에 실패했습니다"),
  "마법사 폴백·신선도 배너 문구");

// 4. 차단 문구 + 무음 소실
ok(main.includes("const wizardBlockedNote"), "차단 사유별 문구 함수");
for (const needle of ["꺼짐은 새 키를 저장해도 풀리지 않습니다",
  "비용 가드 차단은 키 문제가 아니라",
  "매니페스트 폴백 차단은 키 문제가 아니라"])
  ok(main.includes(needle), `차단 오귀속 정정: ${needle}`);
ok(count(main, "wizardBlockedNote(p)") === 2, "차단 문구 안내·빈키 메시지 공용");
ok(main.includes("화면을 다시 그리면서") && main.includes("미저장 키와 과금 확인은 보관하지 않으니"),
  "재렌더 다른 카드 입력·체크 소실 고지");
ok(main.includes('items.push("입력한 키")') && main.includes('items.push("과금 확인 체크")'),
  "소실 항목 수집 키·과금 체크");

// 5. 링크 버튼명
ok(!main.includes("페이지 열기"), '"페이지 열기" 단정 0건');
ok(!main.includes("↗"), "외부 열림 화살표 0건");
ok(count(main, "페이지 주소 (눌러도 열리지 않을 수 있음)") === 3,
  "링크 aria 무반응 고지 카드·마법사2");
ok(count(main, "주소: ${esc(safeKeyUrl(p.key_url))}") === 3,
  "실제 주소 병기 유지 3곳");
ok(main.includes("KEY_LINK_NOTE"), "무반응 고지 상수 유지");

// 6. 도움말 순서: 과금 확인·주소/모델 확인이 저장 단계보다 먼저
const help = main.slice(main.indexOf('section("키 발급 방법"'));
const iAddr = help.indexOf("저장 전에 주소·모델 칸을 확인합니다");
const iBilling = help.indexOf("저장 전에 카드의");
const iSave = help.indexOf('<li>"저장"을 누릅니다.</li>');
const iTest = help.indexOf('<li>"테스트"를 눌러');
ok(iAddr >= 0 && iBilling > iAddr && iSave > iBilling && iTest > iSave,
  "도움말 순서 주소/모델→과금확인→저장→테스트");

// 7. safeKeyUrl 원문 반환
const safe = main.slice(main.indexOf("const safeKeyUrl"),
  main.indexOf("const ROOT_KEY_GUIDE"));
ok(safe.includes("return url;") && !safe.includes("return parsed.href;"),
  "safeKeyUrl 정규화 없이 원문 반환");

// 8. 기존 동작 유지
ok(!main.includes("새 창"), '"새 창" 문구 0건 유지');
ok(count(main, "await refreshAfterKeyChange(id);") === 4,
  "저장·삭제 강제 재조회 4곳 유지");
ok(main.includes("forceSave") && main.includes("forceDelete"),
  "unknown 강제 해제·교체 유지");
ok(main.includes("hasAutoChargeRisk") && main.includes("isOllamaLocal(p)"),
  "폴백 자동과금 배지 이중 차단 유지");
ok(main.includes("ROOT_KEY_GUIDE"), "keyUrl 루트 안내 유지");

// 9. 키 저장 정합(EA2): mismatch 표시·확인 결합 CAS·사후 검증 문구
ok(main.includes('p.key_state === "mismatch"')
  && main.includes("키 불일치") && main.includes("연결 표시와 키 저장소의 키"),
  "mismatch 배지·안내 문구");
ok(count(main, "expected_last4:") === 3
  && count(main, "expected_key_state:") === 3,
  "확인 결합 CAS 인자 카드 저장·삭제·마법사 저장 3곳");
ok(main.includes('r.key_delete_state === "absent"')
  && main.includes('r.key_delete_state === "remaining"')
  && main.includes('r.key_delete_state === "unknown"'),
  "key_delete_state 구분 토스트");
ok(count(main, "r.verified === false") === 3,
  "저장 사후 검증 미확정 토스트 카드·마법사");
const mock = readApp("src/mock.ts");
ok(mock.includes("mockCheckExpectedKey") && mock.includes("key_delete_state")
  && mock.includes('verified: p.last4 !== "****"'),
  "모의 CAS·삭제 구분·검증 흉내(****는 verified=false, EW2 결함4)");
const contract = readApp("src/contract.ts");
ok(contract.includes('"mismatch"') && contract.includes("key_delete_state")
  && contract.includes("verified"),
  "계약 mismatch·verified·key_delete_state");


// RX 업체·한도 표시 회귀
ok(main.includes("한도 소진(차원별 상세는 한도 화면 확인)")
  && !main.includes("하루 한도 소진"),
  "RX UI4 차단 배지 차원 오표기 정정");
ok(main.includes("초기화 시각이 확인되지 않은 업체는 달력일과 최근 24시간 중 큰 쪽"),
  "RX UI2 사용량 기준 표기");
ok(main.includes("Math.floor(Math.max(0, limit - used) / PRECHECK_MIN_PENDING_TOKENS)"),
  "RX UI3 합산 잔여 토큰 상한");
ok(main.includes("function scheduleCooldownRejudge()")
  && main.includes("쿨다운이 만료돼 업체 상태가 달라졌을 수 있습니다"),
  "RX UI5 쿨다운 만료 재판정");
ok(main.includes("횟수 합산 대상 아님"),
  "RX UI8 로컬만 합산 개수 표기");
ok(main.includes("const warnedNames = sum.included.filter(isWarning)"),
  "RX UI9 80% 배너 대상 축소");
ok(main.includes("전송 전 확정 실패(연결 거부 등 접수 전)는 입력 추정만"),
  "RX UI10 토큰 집계 예외 고지");

console.log(`check_providers_dx2 PASS (${checks} checks)`);
