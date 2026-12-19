// PickZero 민감정보 확인 범위 구조화 표식 검사 (CY2 결함3).
// 사용법: cd app/src && npm run build   (dist/contract.js 생성)
//         node app/tools/check_sensitive_scope_cy2.mjs
// 의존성: Node 표준 라이브러리만. 네트워크 없음.
import assert from "node:assert/strict";
import {
  SENSITIVE_SCOPE_CONTEXT_MARKER,
  SENSITIVE_SCOPE_CURRENT_MARKER,
  parseIpcError,
} from "../dist/contract.js";

// 표식 값 자체가 백엔드 error.rs·모의 mock.ts와 같은 문자열이어야 합니다.
assert.equal(SENSITIVE_SCOPE_CURRENT_MARKER, "[범위:현재문] ");
assert.equal(SENSITIVE_SCOPE_CONTEXT_MARKER, "[범위:이전대화] ");

// 현재문 범위: 표식으로 판정하고 표시 메시지에서는 표식을 뗍니다.
const current = parseIpcError(
  "SENSITIVE_CONFIRM_REQUIRED:[범위:현재문] 민감한 정보가 현재 질문·첨부·스킬에서 감지됐습니다: 이메일 주소 1건. 보내기 전에 확인이 필요합니다.");
assert.equal(current.code, "SENSITIVE_CONFIRM_REQUIRED");
assert.equal(current.sensitiveScope, "current");
assert.ok(!current.message.includes("[범위:"), current.message);
assert.ok(current.message.includes("이메일 주소 1건"), current.message);

// 이전 대화 범위.
const context = parseIpcError(
  "SENSITIVE_CONFIRM_REQUIRED:[범위:이전대화] 민감한 정보가 이전 대화에서 감지됐습니다: 전화번호 2건. 보내기 전에 확인이 필요합니다.");
assert.equal(context.sensitiveScope, "context");
assert.ok(!context.message.includes("[범위:"), context.message);

// 표시 문구에 "이전 대화에서 감지"가 있어도 표식이 현재문이면 현재문입니다
// (부분일치 판정 금지: 문구 변경·인용으로 범위가 뒤집히면 안 됩니다).
const quoted = parseIpcError(
  "SENSITIVE_CONFIRM_REQUIRED:[범위:현재문] 민감한 정보가 현재 질문·첨부·스킬에서 감지됐습니다. 이전 대화에서 감지된 내용은 아닙니다.");
assert.equal(quoted.sensitiveScope, "current");

// 표식 없는 SENSITIVE_CONFIRM_REQUIRED는 범위를 알 수 없어 null입니다
// (화면은 확인 창 없이 그대로 막습니다, fail-closed).
const unmarked = parseIpcError(
  "SENSITIVE_CONFIRM_REQUIRED:민감한 정보가 이전 대화에서 감지됐습니다: 전화번호 1건.");
assert.equal(unmarked.sensitiveScope, null);

// 다른 코드는 표식이 있어도 sensitiveScope가 null입니다.
const other = parseIpcError("INVALID_INPUT:[범위:이전대화] 입력 오류");
assert.equal(other.sensitiveScope, null);
const cost = parseIpcError("COST_GUARD_BLOCKED:[확인 가능] 조건부 업체입니다.");
assert.equal(cost.costConfirmable, true);
assert.equal(cost.sensitiveScope, null);

console.log("check_sensitive_scope_cy2: PASS (표식 판정·표식 제거·부분일치 무효·무표식 null)");
