// PickZero 하드닝 정적·빌드 검사 (DP2).
// 사용법: node app/tools/check_hardening_dp2.mjs   (어느 폴더에서 실행해도 됨)
// 의존성: Node 표준 라이브러리만. 네트워크 없음. 임시 폴더에 프론트
// 소스를 복사해 프로덕션 빌드를 1회 돌리므로 수 초 걸릴 수 있습니다.
//
// 검사 대상:
//  1. CSP style-src 'self' 고정('unsafe-inline' 금지), script-src 해시 유지
//  2. 프론트 소스 인라인 style 속성·<style> 요소 0건
//  3. keep-all 예외는 .attach-item(break-all)·.answer-code(normal)뿐
//  4. 토스트 stale 가드(hover/focus/dialog 사유 재동기화, 복원 포커스
//     폐기, 버튼 재렌더 시 포커스 유지) 존재
//  5. build.mjs: 소스맵 주석이 파일 중간·CSS 형태여도 prod dist에
//     sourceMappingURL 0건, mock.js·동적 import 참조 0건
//  6. README 동적 import 서술 정정 + 하드닝 문서화 키워드
import assert from "node:assert/strict";
import cp from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (rel) => fs.readFileSync(path.join(appDir, rel), "utf8");
let checks = 0;
const ok = (cond, label) => { assert.ok(cond, label); checks++; };

// 1. CSP
const conf = JSON.parse(read("src-tauri/tauri.conf.json"));
const csp = conf.app.security.csp;
const directives = Object.fromEntries(
  csp.split(";").map((d) => d.trim()).filter(Boolean)
    .map((d) => [d.split(" ")[0], d]),
);
assert.equal(directives["style-src"], "style-src 'self'"); checks++;
ok(!csp.includes("'unsafe-inline'"), "CSP에 unsafe-inline 없음");
ok(!csp.includes("'unsafe-eval'"), "CSP에 unsafe-eval 없음 (RS)");
ok(directives["script-src"].includes("'sha256-"), "script-src 인라인 해시 유지");
// RS: CSP 전문 고정 + 중복 지시어(첫 지시어 우선 우회) 금지
const EXPECTED_CSP = "default-src 'self'; script-src 'self' "
  + "'sha256-hl6wfC3jlcIQI66qJVB5AP2Wa0Ok4vwhYGNonbDfN8s='; "
  + "style-src 'self'; img-src 'self' data:; font-src 'self'; "
  + "connect-src 'self' ipc: http://ipc.localhost; object-src 'none'; "
  + "base-uri 'self'; form-action 'self'; frame-ancestors 'none'";
ok(csp === EXPECTED_CSP, "CSP 전문 고정 (RS)");
const directiveNames = csp.split(";").map((d) => d.trim().split(" ")[0])
  .filter(Boolean);
ok(new Set(directiveNames).size === directiveNames.length,
  "CSP 중복 지시어 없음 (RS)");

// 2. 인라인 style 0건
for (const rel of ["src/main.ts", "src/attach.ts", "src/contract.ts",
  "src/index.html"]) {
  const text = read(rel);
  ok(!/\sstyle\s*=\s*["'`]/.test(text), `${rel} 인라인 style 속성 0건`);
  ok(!/<style[\s>]/.test(text), `${rel} <style> 요소 0건`);
  ok(!/setAttribute\(\s*["']style["']/.test(text),
    `${rel} setAttribute style 0건 (RS)`);
  ok(!/\.cssText\s*=/.test(text), `${rel} cssText 대입 0건 (RS)`);
}
ok(!read("src/index.html").includes("mock.js"),
  "index.html mock.js 참조 0건 (RS)");

// 3. keep-all 예외 통일
const css = read("src/styles.css");
ok(!css.includes("word-break:break-word"), "word-break:break-word 잔존 0건");
for (const sel of [/^\.answer\{[^}]*word-break:keep-all/m,
  /^#stream-text\{[^}]*word-break:keep-all/m,
  /^\.badge\{[^}]*word-break:keep-all/m])
  ok(sel.test(css), `${sel.source} keep-all`);
ok(css.includes(".attach-item{") && /attach-item\{[^}]*word-break:break-all/.test(css),
  ".attach-item 예외 break-all 유지");
ok(/answer-code\{[^}]*word-break:normal/.test(css),
  ".answer-code 예외 normal 유지");
// RS: keep-all 강제 — 예외 2종 외 word-break 값 금지
for (const m of css.matchAll(/([^{}]+)\{([^{}]*word-break\s*:[^{}]*)}/g)) {
  const sel = m[1].trim().split("\n").at(-1).trim();
  for (const v of m[2].matchAll(/word-break\s*:\s*([a-z-]+)/g)) {
    ok(v[1] === "keep-all"
      || (v[1] === "break-all" && sel === ".attach-item")
      || (v[1] === "normal" && sel === ".answer-code"),
      `keep-all 강제: ${sel} word-break:${v[1]} (RS)`);
  }
}

// 4. 토스트 stale 가드
const main = read("src/main.ts");
for (const needle of [
  'toastPauseReasons.delete("hover")',
  'toastPauseReasons.delete("focus")',
  'toastPauseReasons.delete("dialog")',
  't.matches(":hover")',
  "toastReturnFocus = null;",
  "focusedLabel",
  "data-bar-pct",
  "applyBarWidths();",
]) ok(main.includes(needle), `main.ts 가드 존재: ${needle}`);

// 6. README 정정·문서화
const readme = read("README.md");
ok(!readme.includes("동적 import 경로는 남아 있지만"), "README 동적 import stale 서술 제거");
for (const needle of ["웹뷰 하드닝", "style-src 'self'", "내비게이션 가드",
  "onNewWindow=deny", "opener", "Ctrl+R", "Alt+T", "우클릭 정책"])
  ok(readme.includes(needle), `README 하드닝 문서화: ${needle}`);

// 5. build.mjs 실빌드: 소스맵 주석을 파일 중간에 심어도 prod에 남지 않음
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pickzero-dp2-"));
try {
  const srcCopy = path.join(tmp, "app", "src");
  fs.mkdirSync(srcCopy, { recursive: true });
  for (const f of fs.readdirSync(path.join(appDir, "src"))) {
    if (f === "node_modules") continue;
    fs.copyFileSync(path.join(appDir, "src", f), path.join(srcCopy, f));
  }
  fs.symlinkSync(path.join(appDir, "src", "node_modules"),
    path.join(srcCopy, "node_modules"), "junction");
  // CSS 중간 주석 + TS 중간 주석(컴파일 뒤에도 파일 중간에 남는 형태)
  const cssPath = path.join(srcCopy, "styles.css");
  fs.writeFileSync(cssPath,
    "/*# sourceMappingURL=evil.css.map */\n" + fs.readFileSync(cssPath, "utf8"));
  const attachPath = path.join(srcCopy, "attach.ts");
  fs.writeFileSync(attachPath,
    "//# sourceMappingURL=evil.js.map\n" + fs.readFileSync(attachPath, "utf8"));
  cp.execFileSync(process.execPath, ["build.mjs", "prod"],
    { cwd: srcCopy, stdio: "pipe" });
  const dist = path.join(tmp, "app", "dist");
  const files = fs.readdirSync(dist);
  ok(!files.includes("mock.js"), "prod dist mock.js 없음");
  ok(!files.some((f) => f.endsWith(".map")), "prod dist 소스맵 파일 없음");
  for (const f of files) {
    const text = fs.readFileSync(path.join(dist, f), "utf8");
    ok(!text.includes("sourceMappingURL"), `prod dist/${f} sourceMappingURL 0건`);
    ok(!text.includes("mock.js"), `prod dist/${f} mock.js 참조 0건`);
  }
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}

console.log(`check_hardening_dp2: PASS (${checks}건)`);
