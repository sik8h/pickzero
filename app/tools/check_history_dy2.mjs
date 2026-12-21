// PickZero 기록 화면 DY2 정적 검사 (MP·KR·KX·MH·NJ 감사 반영).
// 사용법: node app/tools/check_history_dy2.mjs (어느 폴더에서 실행해도 됨)
// 의존성: Node 표준 라이브러리만. 네트워크·실API 없음.
//
// 검사 대상:
//  1. 삭제 중 이탈·재진입 시 새 화면 전부삭제 버튼 disabled 잔존 해소
//     (완료·실패·취소 모두 전역 상태 기준 현재 화면 잠금 해제)
//  2. 삭제 버튼 aria 중복 구분(기록 번호 식별 정보)
//  3. 검색 고지 틈 해소(배지 문구·분야 코드 폴백·날짜 검색 불가 고지,
//     실제 검색 필드와 고지 일치)
//  4. 기록 화면 신선도 배너(조회 실패·이전값 시각 표시)
//  5. 본문 고지 범위 정합(saveBody=null 분기 복제·모의 기록 포함)
//  6. 기존 동작 유지(단건/전부 삭제 분리, 최근 200건+total,
//     토큰 AND+NFC, 모의 표식, 백업 고지, 삭제 동작 신설 없음)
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
const histStart = main.indexOf("async function renderHistory");
const histEnd = main.indexOf("async function renderCompare()");
ok(histStart >= 0 && histEnd > histStart, "renderHistory 범위 존재");
const hist = main.slice(histStart, histEnd);

// 1. 전역 잠금 동기화: 최근 기록 화면 등록 + 종료 경로 전부 동기화 해제
ok(main.includes("let historyDeleteLockSync: (() => void) | null = null;")
  && main.includes("function syncHistoryDeleteLock(): void"),
  "전역 잠금 동기화 레지스트리 존재");
ok(hist.includes("historyDeleteLockSync = applyDeleteLock;"),
  "현재 기록 화면이 잠금 적용 함수 등록");
ok(hist.includes("const setDeleting = (on: boolean): void => {\n    historyDeleting = on;\n    syncHistoryDeleteLock();\n  };"),
  "setDeleting이 전역 상태 변경 뒤 현재 화면 동기화");
ok(hist.includes("if (!clearBtn?.isConnected && !exportBtn?.isConnected")
  && hist.includes("setDisabled(clearBtn, historyDeleting || !total)")
  && hist.includes("setDisabled(exportBtn, historyDeleting || !visibleRows.length)"),
  "잠금 적용이 현재 DOM·전역 상태·총건수·표시 범위 기준");
ok(count(hist, "setDeleting(false);") === 8,
  "단건·전부 삭제 전 경로 잠금 해제(재렌더 finally 포함 8지점, SB TO6)");
ok(!hist.includes("historyDeleting = false;"),
  "동기화 없는 전역 플래그 직접 해제 0건(잔존 원인 제거)");
ok(hist.includes("if (historyDeleting) setDeleting(true);"),
  "재진입 화면 잠금 유지(중복 삭제 차단) 유지");

// 2. 삭제 버튼 aria 식별 정보(기록 번호)
ok(hist.includes('aria-label="기록 번호 ${esc(h.id)} ${esc(formatDateTime(h.ts))}'),
  "삭제 버튼 aria에 기록 번호 포함(동일 시각·제목·상태 중복 구분)");

// 3. 검색 고지 = 실제 필드
ok(hist.includes("배지 문구 전체로는 검색되지 않습니다")
  && hist.includes('"상태:"라는 말이나 "모의 기록"의 "기록"은 검색 대상이 아니고'),
  "배지 문구 검색 가능 여부 고지");
ok(hist.includes("분야 표에 없는 분야는 분야 코드가 표시 문구에 들어가 그 코드로도 검색됩니다.")
  && hist.includes("날짜·시각, 질문·답변 내용은 검색되지 않습니다.")
  && hist.includes("차단됨·모의, 표에 없는 미지 상태는 표시 문구 그대로"),
  "분야 코드 폴백·차단됨·모의·미지 상태 검색 가능과 날짜 검색 불가 고지");
ok(hist.includes("질문·답변 내용·날짜는 검색되지 않음"),
  "검색 칸 placeholder에도 검색 불가 범위 고지");
const fieldsLine = hist.slice(hist.indexOf("const fields = ["),
  hist.indexOf(".map(normSearch);"));
ok(fieldsLine.includes("historyTitle(h)") && fieldsLine.includes("specialtyLabel(h.specialty)")
  && fieldsLine.includes("historyProviderName(h)") && fieldsLine.includes("h.provider")
  && fieldsLine.includes("h.model") && fieldsLine.includes("statusLabel(h.status)")
  && fieldsLine.includes("h.preview"),
  "실제 검색 필드(분야 이름·업체명·업체 id·모델·상태값·미리보기) 유지");
ok(!/(^|[\s[])h\.specialty\s*,/.test(fieldsLine) && !fieldsLine.includes("h.ts")
  && !fieldsLine.includes("formatDateTime"),
  "분야 코드 원본 필드·날짜는 실제 검색 필드에 직접 없음(표시 문구 폴백으로만 검색)");

// 4. 신선도 배너·이전값 시각
ok(hist.includes("${statusFreshnessBanner()}"),
  "기록 화면 신선도 배너 삽입");
ok(hist.includes('id="history-freshness"')
  && hist.includes("기록 목록은 이 화면을 열 때 새로 조회한 값입니다")
  && hist.includes("formatClock(historyFetchedAt)"),
  "기록 목록 조회 시각 표시");
ok(hist.includes("formatClock(providersCacheAt)")
  && hist.includes("새로고침 실패로 이전 조회값일 수 있음")
  && hist.includes("표시된 업체명을 현재 업체명으로 단정하지 마세요"),
  "업체명 캐시 이전값 시각·단정 금지 고지");

// 5. 본문 고지 정합: null·켜짐 분기 모두 복제·모의 포함, 꺼짐도 명시
ok(count(hist, "동시 비교에서는 성공한 업체 기록마다 질문 본문이 복제 저장되고, 모의 성공 기록도 본문이 저장됩니다.") === 2,
  "saveBody=null·켜짐 두 분기 모두 복제·모의 기록 고지");
ok(hist.includes("동시 비교·모의 성공 기록도 마찬가지이며"),
  "꺼짐 분기도 동시 비교·모의 범위 명시");
ok(hist.includes("실패·취소 기록과 첨부·스킬 본문·이전 대화는 저장되지 않습니다"),
  "실패·취소·첨부·스킬·이전 대화 제외 고지 유지");

// 6. 기존 동작 유지
ok(hist.includes('invoke<{ deleted: number }>("history_delete_one", { id, confirm: true })')
  && hist.includes('invoke<{ deleted: number }>("history_clear", {')
  && hist.includes("confirm: true, expected_total: fresh.total,"),
  "단건/전부 삭제 분리 유지(전부삭제는 확인 건수 결합)");
ok(hist.includes("await fetchHistorySnapshot()")
  && main.includes("function validateHistorySnapshot")
  && hist.includes("const truncated = total > items.length;"),
  "history_snapshot 목록+total 단일 조회+형태 검증 유지(SB UE6)");
ok(hist.includes('v.normalize("NFC")')
  && hist.includes("tokens.every((t) => fields.some((f) => f.includes(t)))"),
  "토큰 AND+NFC 검색 유지");
ok(hist.includes('"모의 기록" 배지로 구분합니다')
  && hist.includes("isMockHistory(h)"),
  "모의 기록 표식 유지");
ok(count(hist, "MEMORY_BACKUP_NOTICE") === 3
  && hist.includes("마이그레이션 백업(freeaihub.db.bak-*)에는 삭제 전 내용이 남아 있을 수 있습니다"),
  "백업 잔존 고지 유지(백업 동반삭제 신설 없음)");
ok(!hist.includes("history_delete_backup") && !hist.includes("backup_delete"),
  "삭제 동작 신설 없음");

console.log(`check_history_dy2 PASS (${checks} checks)`);
