// PickZero 홈·미리보기 EE2 정적 검사 (감사 NR·DC2 후속).
// 사용법: node app/tools/check_home_preview_ee2.mjs (어느 폴더에서 실행해도 됨)
// 의존성: Node 표준 라이브러리만. 네트워크·실API 없음.
//
// 검사 대상:
//  1. 만료 미리보기 낡음 표식(시간 1분·업체/한도 재조회·이어묻기 만료)
//  2. 고정 업체 id 기준 대조(스트림 provider=id, 이름 대조 제거)
//  3. 구버전 제외 종류 사유 기준(가드·매니페스트 오인 방지)
//  4. 빈 질문+스킬/첨부 카운터·합산 구성식(기본 질문 23자 단일 상수)
//  5. 라이브 과잉 고지 디바운스(전문 aria-live 제거, 중요 고지 즉시)
//  6. 빈 간격 배너 DOM 구조 확인(레이아웃 무변경, 구조만 고정)
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const readApp = (rel) => fs.readFileSync(path.join(appDir, rel), "utf8");
let checks = 0;
const ok = (cond, label) => { assert.ok(cond, label); checks++; };

const main = readApp("src/main.ts");
const contract = readApp("src/contract.ts");
const styles = readApp("src/styles.css");
const streamExec = readApp("src-tauri/src/chat/stream_exec.rs");
const contractMd = readApp("CONTRACT.md");

// 1. 낡음 표식
ok(main.includes("const PREVIEW_STALE_MS = 60_000;"), "낡음 기준 1분");
ok(main.includes('markHomePreviewStale?.("판정 뒤 1분이 지났습니다")'),
  "시간 경과 낡음 타이머");
ok(main.includes('markHomePreviewStale?.("업체 상태가 다시 조회됐습니다")')
  && main.includes('markHomePreviewStale?.("한도 상태가 다시 조회됐습니다")')
  && main.includes('markHomePreviewStale?.("업체 상태 새로고침에 실패했습니다")'),
  "업체·한도 상태 변경 낡음");
ok(main.includes('markHomePreviewStale?.("이어묻기 대화가 만료돼 분야·업체 고정이 풀렸습니다")'),
  "이어묻기 만료 낡음(AN2 만료 고지 정합)");
ok(main.includes("낡은 미리보기") && main.includes('id="classify-recheck"')
  && main.includes("다시 판정"),
  "낡음 표식+다시 판정 버튼");
ok(main.includes("at: Date.now()") && main.includes("formatClock(lastPreview.at)"),
  "판정 시각 표시");
ok(main.includes("promptEl.value.trim() !== lastPreview.prompt"),
  "입력 변경 시 옛 미리보기 미표시 유지");

// 2. 고정 업체 id 기준
ok(main.includes("providerId: string;") && main.includes("conversation.providerId"),
  "대화 상태 고정 업체 id 보관");
ok(main.includes("eligible.findIndex((x) => x.provider === pinnedId)"),
  "미리보기 고정 대조 id 기준");
ok(!main.includes("eligible.findIndex((x) => x.name === pinnedName)"),
  "이름 대조 제거");
ok(main.includes("providerId: outcome.provider")
  && main.includes("providerId: result.answers[0]?.provider"),
  "스트림·폴백 고정 id 기록");
ok(!streamExec.includes("Some(candidate.def.name),")
  && streamExec.includes("Some(candidate.def.id),"),
  "백엔드 스트림 provider=id");
ok(main.includes("function providerDisplayName(idOrName: string)"),
  "표시 이름은 id 조회로 분리");
ok(contract.includes("업체 id(고정 대조 기준")
  && contractMd.includes("provider는 업체 id"),
  "계약·CONTRACT id 명시");
ok(main.includes("실제 시도 순서입니다") && main.includes("시도 상한(앞 4곳"),
  "고정+상한 실제 시도 순서 표시 유지(DC2)");

// 3. 제외 종류 사유 기준
ok(main.includes("function excludedKindFromReason(")
  && main.includes('return "manifest_fallback"')
  && main.includes('return "guard_blocked"')
  && main.includes('return "blocked";'),
  "사유→종류 확정+미상 사유 차단 보수 판정");
ok(main.includes("if (p.excluded_kind) return p.excluded_kind;")
  && main.includes("const fromReason = excludedKindFromReason(p.excluded_reason);"),
  "providerExcludedKind 종류 우선·사유 차선");
ok(main.includes("const candidateKind = (x: Candidate)")
  && main.includes("candidateKind(x) ?? \"\""),
  "미리보기 후보도 같은 종류 기준");
ok(main.includes('kind === "needs_confirm"'),
  "비교 포함 needs_confirm만 유지(AN2)");

// 4. 빈 질문 카운터·합산
const defaultPrompt = "첨부한 파일을 읽고 핵심을 정리해 주세요.";
ok([...defaultPrompt].length === 23, "기본 질문 23자");
ok(main.includes(`const DEFAULT_ATTACH_PROMPT = "${defaultPrompt}";`),
  "기본 질문 단일 상수");
ok((main.match(/첨부한 파일을 읽고 핵심을 정리해 주세요/g) ?? []).length === 1,
  "기본 질문 문구 중복 없음(카운터·합산·전송 공용)");
ok(main.includes("defaultPrompt: boolean;")
  && main.includes("const defaultPrompt = !raw && !!(homeAttachments.length || skill);"),
  "합산 기본 질문 구성");
ok(main.includes("useDefault ? charCount(DEFAULT_ATTACH_PROMPT) : 0")
  && main.includes("빈 질문이라 기본 질문"),
  "카운터 실효 길이 기본 질문 포함");
ok(main.includes("기본 질문 ${charCount(DEFAULT_ATTACH_PROMPT).toLocaleString()}자"),
  "합산 구성식 기본 질문 표기");
ok(main.includes("if (promptEl.isConnected) renderHomePromptCount(promptEl.value);"),
  "첨부·스킬 변경 시 카운터 재표시");

// 5. 라이브 고지 디바운스
ok(!main.includes('id="home-input-total" role="status" aria-live="polite"')
  && !main.includes('id="classify-bar" class="classify-bar" role="status" aria-live="polite"'),
  "합산·미리보기 전문 aria-live 제거");
ok(main.includes("const announcePreview = (summary: string, important: boolean)")
  && main.includes("lastPreview.truncated || noCallable"),
  "미리보기 요약 디바운스+절단·호출불가 즉시");
ok(main.includes("announce(warnSig, true)")
  && main.includes("입력 합산 약 ${estNow.total.toLocaleString()}자")
  && main.includes("seq !== inputTotalAnnounceSeq"),
  "합산 경고 즉시+일반 합산 디바운스 요약(ET2 발화 시점 재계산·세대 검사)");
ok(!main.includes('badge badge-warn" role="alert">${esc(warns.join(" "))}'),
  "합산 경고 반복 alert 제거");
ok(main.includes('announce("분야·AI 순서 판정을 불러오지 못했습니다.'),
  "판정 실패 즉시 고지 유지");

// 6. 빈 간격 DOM 구조(레이아웃 무변경 확인만)
ok(main.includes('id="conversation-bar" role="group" aria-label="대화 상태"'),
  "대화 배너 상시 DOM 존재");
ok(styles.includes(".classify-bar[hidden]{display:flex;visibility:hidden}"),
  "숨긴 classify-bar 자리 유지 CSS(66+80px 구조 원인, 이번 레인 무변경)");
ok(styles.includes("#banner[hidden]{display:block;visibility:hidden}"),
  "숨긴 배너 자리 유지 CSS(무변경)");

// 7. RX 분야·홈·미리보기·첨부 회귀
ok(main.includes("statusSeqAtRequest !== statusChangeSeq")
  && main.includes("판정하는 동안 업체·한도 상태가 다시 조회됐습니다"),
  "RX SV4 판정 중 재조회 낡음");
ok(main.includes('promptEl.dispatchEvent(new Event("input"))')
  && main.includes("RX SV3"),
  "RX SV3 만료·기준 변경 재판정");
ok(main.includes("isNewReason") && main.includes("RX SV5"),
  "RX SV5 이미 낡은 뒤 사유·본문 갱신");
{
  const ann = main.slice(main.indexOf("const announcePreview"),
    main.indexOf("markHomePreviewStale ="));
  ok(ann.indexOf("clearTimeout(previewAnnounceTimer)")
    < ann.indexOf("summary === lastAnnouncedPreview"),
    "RX SV6 동일 요약 타이머 취소");
}
ok(main.includes("knownLabel(c.learned_from_code, c.learned_from_label)"),
  "RX TN4 뒤집힘 의미 검증");
ok(main.includes("후보 목록에 없어(연결 해제 등)"),
  "RX UG5 고정 업체 부재 구분");
ok(!main.includes("보낼 때는 전문으로 다시 판정")
  && main.includes("보낼 때 분야 분류도 같은 표본 기준"),
  "RX UO1 표본 고지 정정");
ok(main.includes("첨부만 보내는 전송은 교정을 기록하지 않습니다")
  && main.includes("첨부만 보낸 전송이라 분야 교정은 기록하지 않았습니다"),
  "RX UO2/UO3 교정 예외 고지");
ok(main.includes("const ATTACH_BATCH_MAX = 50;")
  && main.includes("restContentReads >= 10"),
  "RX TT3 배치·잔여 읽기 상한");
ok(main.includes("attachReadingBatches > 0")
  && main.includes("지금 진행 중인 ${globalSend.kind}에는 포함되지 않으며"),
  "RX TT2 전송 중 첨부·읽기 중 전송 고지");
ok(main.includes("파일로 읽을 수 없는 항목"),
  "RX TT5 드롭 무효 항목 안내");
ok(main.includes("formatAttachmentSize") && main.includes("toFixed(1)"),
  "RX UM5 첨부 크기 표시");
ok(main.includes("attachmentFingerprint") && !main.includes("attachmentNames"),
  "RX UG8 첨부 지문 대조");
ok(main.includes("skillBodyMax") && main.includes("Math.ceil(skill.size_bytes * 2 / 3)"),
  "RX UG9 스킬 본문 최대 추정");
ok(main.includes("구성: 질문") && main.includes("partsNote"),
  "RX UG6 합산 초과 구성 요소");

console.log(`check_home_preview_ee2: ${checks} checks PASS`);
