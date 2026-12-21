// PickZero 민감정보 탐지기 동기화 검사 (EP2 결함3).
// 사용법: cd app/src && npm run build:dev   (dist/mock.js 생성)
//         node app/tools/check_sensitive_sync_ep2.mjs
// 백엔드 sensitive.rs 접두 표·종류·라벨과 모의 mock.ts 표를 기계
// 대조하고, 모의 탐지기 대표 사례(인코딩·카드·전화·JWT·자리표시자·
// 오탐 코퍼스)를 실행합니다. 의존성: Node 표준 라이브러리만.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const rust = fs.readFileSync(
  path.join(appDir, "src-tauri/src/sensitive.rs"), "utf8");
const mock = fs.readFileSync(path.join(appDir, "src/mock.ts"), "utf8");

let checks = 0;
const eq = (actual, expected, label) => {
  assert.deepEqual(actual, expected, label);
  checks++;
};

// 접두 표 대조: ("prefix", min) 쌍 전체가 순서까지 같아야 합니다.
const rustBlock = rust.slice(
  rust.indexOf("const API_KEY_PREFIXES"), rust.indexOf("];", rust.indexOf("const API_KEY_PREFIXES")));
const rustPrefixes = [...rustBlock.matchAll(/\("([^"]+)",\s*(\d+)\)/g)]
  .map((m) => [m[1], Number(m[2])]);
const mockBlock = mock.slice(
  mock.indexOf("const MOCK_API_KEY_PREFIXES"),
  mock.indexOf("];", mock.indexOf("const MOCK_API_KEY_PREFIXES")));
const mockPrefixes = [...mockBlock.matchAll(/\["([^"]+)",\s*(\d+)\]/g)]
  .map((m) => [m[1], Number(m[2])]);
eq(mockPrefixes, rustPrefixes, "API 키 접두 표 동기화");
assert.ok(rustPrefixes.length >= 40, "접두 표 개수");
checks++;

// 종류 코드·라벨 순서 대조.
const rustCodes = [...rust.matchAll(/SensitiveKind::\w+ => "([a-z_]+)",/g)]
  .map((m) => m[1]).slice(0, 8);
const rustLabels = [...rust.matchAll(/SensitiveKind::\w+ => "([^"]*[가-힣][^"]*)",/g)]
  .map((m) => m[1]).slice(0, 8);
const mockKindsBlock = mock.slice(
  mock.indexOf("const MOCK_SENSITIVE_KINDS"),
  mock.indexOf("];", mock.indexOf("const MOCK_SENSITIVE_KINDS")));
const mockKinds = [...mockKindsBlock.matchAll(/\["([a-z_]+)",\s*"([^"]+)"\]/g)]
  .map((m) => [m[1], m[2]]);
eq(mockKinds.map((x) => x[0]), rustCodes, "탐지 종류 코드 순서");
eq(mockKinds.map((x) => x[1]), rustLabels, "탐지 라벨 순서");

// 모의 탐지기 실행 사례(전부 가짜 패턴).
const { mockInvoke } = await import("../dist/mock.js");
const scan = async (prompt) =>
  (await mockInvoke("sensitive_scan", { prompt })).found;
const kinds = async (prompt) => (await scan(prompt)).map((f) => f.kind);

eq(await kinds("%73%6B%2DAb3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "퍼센트 인코딩");
eq(await kinds("SK-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "대문자 접두");
eq(await kinds("SK-exampleexampleexample12"), [], "자리표시자 가드");
eq(await kinds("내 비밀번호는 hunter2secret이다"), ["password"], "서술형");
eq(await kinds("비밀번호는 8자 이상이어야 합니다"), [], "길이 설명 오탐 가드");
eq(await kinds("2223-0000-0000-0007"), ["card"], "Mastercard 2시리즈");
eq(await kinds("9792-0000-0000-0003"), ["card"], "Troy");
eq(await kinds("4000-0000-0000-6"), ["card"], "4-4-4-1");
eq(await kinds("4111-1111-1111-1112"), [], "Luhn 불일치");
eq(await kinds("+82 010-0000-0000"), ["phone"], "+82 0 유지");
eq(await kinds("1588-0000"), ["phone"], "대표번호");
eq(await kinds("0505-0000-0000"), ["phone"], "050 국번");
eq(await kinds(("ey" + "AiYWxnIiA6ICJub25lIiB9.eyJpc3MiOiJ4In0.")), ["jwt"], "JWT 구조");
eq(await kinds("aaaaaaaaaa.bbbbbbbbbb.cccccccccc"), [], "JWT 아님");
eq(await kinds("c2stQWIzZEVmNmhJaktsTW5PcFFyU3RVdld4"), ["api_key"], "base64 속 키");
eq(await kinds("블로그 제목 5개 만들어줘. 2026년 계획도 정리해줘."), [], "일상 문장");
eq(await kinds("주문번호 1234567890123 배송 조회"), [], "주문번호");
eq(await kinds("git 커밋 해시 abcdef1234567890abcdef1234567890abcdef12"), [], "커밋 해시");
eq(await kinds("UUID 123e4567-e89b-12d3-a456-426614174000 예시"), [], "UUID");

// EV2 결함3 확대: 백엔드와 어긋났던 사례를 양쪽 동일 판정으로 고정합니다.
eq(await kinds("3782 822463 10005"), ["card"], "Amex 4-6-5");
eq(await kinds("3056 930902 5904"), ["card"], "Diners 4-6-4");
eq(await kinds("user@example\u3002com"), ["email"], "점 변형 이메일");
eq(await kinds("010\u30020000\u30020000"), ["phone"], "점 변형 전화");
eq(await kinds("user\uFE6Bexample.com"), ["email"], "@ 변형");
eq(await kinds("password\uA78Ahunter2secret"), ["password"], "등호 변형");
eq(await kinds("password\uFE66hunter2secret"), ["password"], "등호 변형2");
eq(await kinds("&#X73;&#X6B;-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "대문자 X 엔티티");
eq(await kinds("%u0073%u006B-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "%u 표기");
eq(await kinds("\\U00000073\\U0000006B-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "역슬래시 U 표기");
eq(await kinds(("ey" + "JhbGciOiJIUzI1NiJ9==.eyJpc3MiOiJ4In0.c2lnbmF0dXJl")), ["jwt"], "JWT 헤더 패딩");
const ev2Jwt = ("ey" + "JhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c");
eq(await kinds(`x.${ev2Jwt}`), ["jwt"], "JWT 앞 구간");
eq(await kinds(`${ev2Jwt}.txt`), ["jwt"], "JWT 뒤 구간");
eq(await kinds(["900", "101-123", "4568 123"].join("")),
  ["resident_registration_number"], "주민번호 뒤 공백+숫자");
eq(await kinds("passwordHASH=abcd1234"), ["password"], "passwordHASH=");
eq(await kinds("pass\u{1D173}word=abcd1234"), ["password"], "astral Cf 삽입");
eq(await kinds("s\u{E0001}k-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "태그 문자 삽입");
// EV2 결함1·2·5·6: 다중 인코딩·동형문자·base64 범위·비밀번호/키.
{
  let encoded = ("sk" + "-Ab3dEf6hIjKlMnOpQrStUvWx");
  for (let i = 0; i < 4; i++)
    encoded = [...encoded].map((c) =>
      `%${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, "0")}`).join("");
  eq(await kinds(encoded), ["api_key"], "4중 퍼센트 인코딩");
}
eq(await kinds("s\u043A-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "키릴 카");
eq(await kinds("\u{1D4C8}\u{1D4C0}-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "수학 script");
eq(await kinds("\u{1D530}\u{1D528}-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "수학 fraktur");
eq(await kinds("\u{1D564}\u{1D55C}-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "수학 double-struck");
eq(await kinds("\u24AE\u24A6-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "괄호문자");
eq(await kinds("\uA731\u1D0B-Ab3dEf6hIjKlMnOpQrStUvWx"), ["api_key"], "small-cap");
eq(await kinds("\u0660\u0661\u0660-\u0660\u0660\u0660\u0660-\u0660\u0660\u0660\u0660"), ["phone"], "아랍숫자 전화");
eq(await kinds("\u24EA\u2460\u24EA-\u24EA\u24EA\u24EA\u24EA-\u24EA\u24EA\u24EA\u24EA"), ["phone"], "원문자 0 전화");
eq(await kinds("YzJzdFFXSXpaRVZtTm1oSmFrdHNUVzVQY0ZGeVUzUlZkbGQ0"), [], "이중 base64 범위 밖");
eq(await kinds("736b2d4162336445663668496a4b6c4d6e4f705172537455765778"), [], "hex 범위 밖");
eq(await kinds("password:\n  hunter2secret"), ["password"], "YAML 개행값");
eq(await kinds("password was hunter2secret"), ["password"], "password was");
eq(await kinds("password is correcthorse"), ["password"], "순수 영문값");
eq(await kinds("password is important123"), [], "설명 오탐 가드");
eq(await kinds("비밀번호는 중요123합니다"), [], "한국어 설명 오탐 가드");
eq(await kinds("bearer Internationalization 개념을 설명해줘"), [], "bearer 긴 영문단어 오탐 가드");
eq(await kinds(("sk" + "-Ab3dexampleEf6hIjKlMnOpQrStUv")), ["api_key"], "접미사 중간 example 실키");
eq(await kinds(("sk" + "-AbCdEfGhIjKlMnOpQrStUvWx")), ["api_key"], "숫자 없는 접두키");

// 모의 스킬 목록 단계 경고 재현(EP2 결함10).
const list = await mockInvoke("skill_list", { root: "mock-skills" });
const practice = list.skills.find((x) => x.id === "sensitive-practice/SKILL.md");
assert.ok(practice, "연습 스킬 존재");
eq(practice.sensitive_found.map((f) => f.kind), ["phone", "email"],
  "목록 단계 민감 경고");

// 모의 첨부 검증(EP2 결함12): 확장자·개수·빈 본문 거부.
for (const attachments of [
  [{ name: "실행.exe", text: "본문" }],
  [{ name: "확장자없음", text: "본문" }],
  [{ name: "메모.", text: "본문" }],
  [{ name: "a.txt", text: "   " }],
  Array.from({ length: 4 }, (_, i) => ({ name: `a${i}.txt`, text: "본문" })),
]) {
  await assert.rejects(
    mockInvoke("chat_send", {
      prompt: "질문", mode: "auto", confirm: true, attachments,
      sensitive_confirm: true, sensitive_context_confirm: true,
    }),
    /INVALID_INPUT:/,
    `모의 첨부 거부: ${JSON.stringify(attachments.map((a) => a.name))}`,
  );
  checks++;
}

console.log(`check_sensitive_sync_ep2: PASS (${checks}건, 접두 ${rustPrefixes.length}종·종류 8종 동기화, 모의 탐지·스킬 경고·첨부 검증)`);
