// PickZero 비교·이어묻기 DZ2 정적 검사 (MQ·KS·LK 감사 반영).
// 사용법: node app/tools/check_compare_dz2.mjs (어느 폴더에서 실행해도 됨)
// 의존성: Node 표준 라이브러리만. 네트워크·실API 없음.
//
// 검사 대상:
//  1. 교정 안내 소실 경합 해소(병합 헬퍼) + 확신도 구조화 값 검증
//     (evidence 정규식 추론 제거, 미확인 fail-closed)
//  2. 사전 고지·중복소모 고지 교집합 정합(대상 교집합만 경고,
//     시도 업체 포함, 고지済 이름 반복 제거, 일반 창 겹침 제거)
//  3. 맥락 절단 시점 고지 + 보관량 추정 기준·만료 정합
//  4. 부분 실패 배너 초안 단정 정정 + 비교 취소 안내 영속화
//  5. 재확인 최소 대상 하향 해소(최초 기준 재사용)
//  6. 기존 동작 유지(confirmed_providers, 비교 conversation_id null,
//     200,000자 문구, 명령·오류 코드 수치 불변 표기)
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
const mock = readApp("src/mock.ts");
const types = readApp("src-tauri/src/types.rs");
const chatApi = readApp("src-tauri/src/service/chat_api.rs");

// 1. 교정 안내 경합 + 확신도 구조화
ok(main.includes("function appendSendCompletionNotice(text: string): void"),
  "완료 안내 병합 헬퍼 존재");
ok(main.includes("const pending = lastSendCompletionNotice;")
  && main.includes("`${token.completionNotice} ${pending}`"),
  "endGlobalSend가 쌓인 안내를 덮지 않고 병합");
ok(main.includes("appendSendCompletionNotice(correctionNotice);")
  && main.includes("appendSendCompletionNotice(failNotice);"),
  "교정 성공·실패 안내 모두 병합 헬퍼 경유");
ok(!main.includes("evidence.find") && !main.includes("수정 학습 \\d+회"),
  "evidence 문자열 정규식 추론 제거");
ok(main.includes("function learnedFlipState(c: ClassifyResult)")
  && main.includes('c.learned_flip === true')
  && main.includes("c.learned_from_code !== c.code")
  && main.includes('return "unknown";'),
  "구조화 뒤집힘 검증 + 미확인 fail-closed");
ok(main.includes("확신도 귀속 미확인")
  && main.includes("확신도 없음 (교정 학습으로 뒤집힘)"),
  "미확인·뒤집힘 확신도 표시 분리(CR2 유지)");
ok(types.includes("pub struct ClassifyView")
  && types.includes("pub learned_flip: bool")
  && types.includes("pub learned_from_code: Option<String>"),
  "백엔드 ClassifyView 구조화 필드");
ok(chatApi.includes("learned_from_code = Some(adj.original_code.clone());"),
  "classify_once가 원래 분야를 구조화 값으로 확정");
ok(contract.includes("learned_flip?: boolean;")
  && mock.includes("learned_flip: adj.code !== adj.original"),
  "계약·모의 구조화 필드 동기화");

// 2. 사전 고지·중복소모 교집합
ok(main.includes("let recentSendRecords: RecentSendRecord[] = [];")
  && main.includes("].slice(0, 5);"),
  "최근 전송 원장 5건 보관(탐지 협소 보완)");
ok(main.includes('a.status === "failed" || a.status === "cancelled"'),
  "시도했지만 실패한 업체도 탐지(차단 제외)");
ok(main.includes("const dupAnswered = prevSend.answered")
  && main.includes("sendableNames.has(name) && !disclosedSet.has(name)"),
  "이번 대상 교집합만 경고하고 고지済 이름 반복 제거(과잉 제거)");
ok(main.includes("앞 시도에서 한도·과금이 소모됐을 수 있고"),
  "시도 업체 소모 가능성 고지");
ok(main.includes("specificNotice ? { retryNeedsConfirm: false } : undefined"),
  "특정 고지가 있으면 일반 중복소모 창 겹침 제거");
ok(main.includes("recordRecentSend(prompt, result);")
  && main.includes("recordRecentSend(rawPrompt, result);"),
  "비교 화면·홈 모두 원장 기록");

// 3. 맥락 절단 고지 + 추정 정합
ok(main.includes("이번 턴은 이어묻기 맥락에 보관하지 않았습니다"),
  "쌍 상한 초과 절단 시점 고지");
ok(main.includes("오래된 대화 ${droppedPairs}턴")
  && main.includes("appendSendCompletionNotice(truncationNotice);"),
  "오래된 쌍 절단 시점 고지 영속화");
ok(main.includes("질문 원문(스킬 안내 문구 포함, 첨부·스킬 본문 제외)과 답변 글자 수 기준"),
  "보관량 추정 기준 명시");
ok(main.includes("function estimateHomeInputTotal(mode: \"auto\" | \"compare\"): HomeInputTotal {\n  // DZ2 보관량 추정 정합")
  && main.includes("expireConversationIfIdle();\n  const promptEl"),
  "추정 전 만료 반영");

// 4. 부분 실패 배너 단정 정정 + 비교 취소 영속화
ok(main.includes("const draftSame = !!s.prompt && homeDraft.trim() === s.prompt.trim();")
  && main.includes("지금 입력란·첨부 목록은 그때와 다릅니다"),
  "홈 부분 실패 배너 초안 대조 후 단정");
ok(main.includes("const draftSame = compareDraft.trim() === s.prompt.trim();"),
  "비교 부분 실패 배너 초안 대조");
ok(!main.includes("질문과 첨부는 입력란에 그대로 두었습니다")
  && !main.includes("질문은 입력란에 그대로 두었습니다"),
  "초안 잔존 단정 문구 제거");
ok(main.includes("비교를 취소했습니다. 아무것도 전송하지 않았고 질문 초안은 지우지 않았습니다.")
  && main.includes("lastSendCompletionNotice = notice;"),
  "비교 취소 안내 완료 배너 영속화");
ok(main.includes("취소를 요청했지만 이미 도착한 동시 비교 결과입니다. 이미 보낸 업체 호출은 중단할 수 없어"),
  "취소 요청 뒤 도착 결과 완료 안내 영속화");

// 5. 재확인 최소 대상 통일
ok(main.includes("const minTargets = opts?.minCompareTargets ?? 1;")
  && main.includes("confirmCompareSend(minTargets,"),
  "재확인이 최초 최소 대상 기준 재사용");
ok(main.includes("minCompareTargets: 2,") && main.includes("minCompareTargets: 1,"),
  "비교 화면 2곳·홈 1곳 기준 각각 전달");
ok(!main.includes('confirmCompareSend(1, "보내기 전에 확인해 주세요"'),
  "재확인 1곳 하향 고정 제거");

// 6. 기존 동작 유지
ok(main.includes("args.confirmed_providers = opts.confirmedProviders;")
  && main.includes("args.confirmed_providers = outcome.targets.sendable.map((p) => p.id);"),
  "confirmed_providers 유지(CR2)");
ok(main.includes("sensitiveFlags, null, compareControl, true, \"home-prompt\"")
  && main.includes("sensitiveFlags, null, compareControl, true, \"compare-prompt\""),
  "비교 conversation_id null 고정 유지");
ok(main.includes("MAX_TOTAL_INPUT_CHARS = 200_000"),
  "비교 200,000자 합산 상한 유지");

console.log(`DZ2 정적 검사 PASS (${checks}건)`);
