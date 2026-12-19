// PickZero 분야 응답 검증·예시칩 커버리지 검사 (CS2 결함1·4).
// 사용법: cd app/src && npm run build   (dist/contract.js 생성)
//         node app/tools/check_fields_examples.mjs
// 의존성: Node 표준 라이브러리만. 네트워크 없음.
import assert from "node:assert/strict";
import {
  FALLBACK_SPECIALTIES,
  FIELD_EXAMPLES,
  validateFieldsResponse,
} from "../dist/contract.js";

const valid = FALLBACK_SPECIALTIES.map(([code, label]) => ({ code, label }));

// 정상 응답(객체·튜플·감싸기)은 통과하고 표를 그대로 돌려준다.
assert.deepEqual(validateFieldsResponse(valid), FALLBACK_SPECIALTIES);
assert.deepEqual(
  validateFieldsResponse(FALLBACK_SPECIALTIES.map(([c, l]) => [c, l])),
  FALLBACK_SPECIALTIES,
);
assert.deepEqual(validateFieldsResponse({ fields: valid }), FALLBACK_SPECIALTIES);

// 부분 응답(1건·23건)은 거부한다 — 기존 표 유지 대상.
assert.equal(validateFieldsResponse(valid.slice(0, 1)), null);
assert.equal(validateFieldsResponse(valid.slice(0, 23)), null);
assert.equal(validateFieldsResponse([]), null);
assert.equal(validateFieldsResponse(null), null);
assert.equal(validateFieldsResponse("fields"), null);

// 타입 강제변환 경로 차단: 숫자·null·객체 값은 문자열이 아니므로 거부.
const numeric = valid.map((f, i) => (i === 0 ? { code: 123, label: f.label } : f));
assert.equal(validateFieldsResponse(numeric), null);
const nullLabel = valid.map((f, i) => (i === 0 ? { code: f.code, label: null } : f));
assert.equal(validateFieldsResponse(nullLabel), null);
const objectLabel = valid.map((f, i) =>
  i === 0 ? { code: f.code, label: { toString: () => "x" } } : f);
assert.equal(validateFieldsResponse(objectLabel), null);

// 중복·미지 코드·빈 라벨·과길이 라벨 거부.
const dup = valid.map((f, i) => (i === 1 ? { ...valid[0] } : f));
assert.equal(validateFieldsResponse(dup), null);
const unknown = valid.map((f, i) => (i === 0 ? { code: "unknown:x", label: f.label } : f));
assert.equal(validateFieldsResponse(unknown), null);
const empty = valid.map((f, i) => (i === 0 ? { code: f.code, label: "  " } : f));
assert.equal(validateFieldsResponse(empty), null);
const long = valid.map((f, i) => (i === 0 ? { code: f.code, label: "가".repeat(41) } : f));
assert.equal(validateFieldsResponse(long), null);

// 라벨 의미 검증(ED2 결함5): 서로 바뀐 라벨·개명 라벨은 형식만
// 맞아도 응답 전체를 거부해 내장 표 폴백으로 보낸다.
const swapped = valid.map((f, i) =>
  i === 0 ? { ...f, label: valid[1].label }
    : i === 1 ? { ...f, label: valid[0].label } : f);
assert.equal(validateFieldsResponse(swapped), null);
const renamed = valid.map((f, i) =>
  i === 0 ? { ...f, label: "코드 만들기" } : f);
assert.equal(validateFieldsResponse(renamed), null);

// 재시도 소진 고지·성공 시 부분 갱신 배선(ED2 결함1·2): 소진
// 문구와 홈/도움말 부분 갱신 함수가 main.ts에 있어야 한다.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
const mainTs = fs.readFileSync(
  path.join(path.dirname(fileURLToPath(import.meta.url)),
    "..", "src", "main.ts"), "utf8");
assert.ok(mainTs.includes("자동으로 다시 불러오기는 종료됐습니다"),
  "소진 고지 문구");
assert.ok(mainTs.includes("function refreshFieldsDom()"),
  "성공 시 부분 갱신 함수");
assert.ok(mainTs.includes('id="help-fields-list"'),
  "도움말 분야 목록 부분 갱신 대상");

// 예시칩 커버리지: 24분야 전부 예시 1개, 빈 문구·중복 문구 없음.
const codes = FALLBACK_SPECIALTIES.map(([code]) => code);
assert.equal(codes.length, 24);
for (const code of codes) {
  assert.equal(typeof FIELD_EXAMPLES[code], "string", `예시 없음: ${code}`);
  assert.ok(FIELD_EXAMPLES[code].trim().length > 0, `예시 빈 문구: ${code}`);
}
assert.equal(Object.keys(FIELD_EXAMPLES).length, 24);
assert.equal(new Set(Object.values(FIELD_EXAMPLES)).size, 24);

console.log(
  `결과: PASS (fields 검증 부분응답·강제변환·복제 거부, 예시칩 ${codes.length}/24 커버리지)`,
);
