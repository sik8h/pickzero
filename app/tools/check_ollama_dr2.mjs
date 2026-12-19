// PickZero Ollama DR2 정적 검사.
// 사용법: node app/tools/check_ollama_dr2.mjs   (어느 폴더에서 실행해도 됨)
// 의존성: Node 표준 라이브러리만. 네트워크·실 Ollama 접속 없음.
//
// 검사 대상:
//  1. 마법사 감지 무한 루프 차단(closeWizard DOM 정리·점유·예약 해제,
//     pending 재감지는 열린 3단계에서만, 단계 재진입 점유 해제)
//  2. 폴백·격리 표기 정합(차단+한도없음 동시 표기 금지, local 배지)
//  3. 제외 개수 dedup(프론트 가산 중복 금지, 200개 절단 고지)
//  4. 비기본 주소 경고(카드·마법사 공통, https·localhost 포함)
//  5. 문서 원격 표시 필드 제외 명시(README 4종·마법사·app/README 주석)
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const rootDir = path.resolve(appDir, "..");
const readApp = (rel) => fs.readFileSync(path.join(appDir, rel), "utf8");
const readRoot = (rel) => fs.readFileSync(path.join(rootDir, rel), "utf8");
let checks = 0;
const ok = (cond, label) => { assert.ok(cond, label); checks++; };

const main = readApp("src/main.ts");

// 1. 무한 루프 차단
const closeWizard = main.slice(main.indexOf("function closeWizard()"),
  main.indexOf("async function skipWizard()"));
for (const needle of ["wizardDetectSeq += 1;", "wizardDetectBusy = false;",
  "wizardDetectPending = false;",
  '$("wizard-content").innerHTML = "";'])
  ok(closeWizard.includes(needle), `closeWizard 정리: ${needle}`);
// EB2 pending 재감지(EL2 낡은 기대값 교체): 예약은 실행 전에 비우고,
// 열린 3단계에 감지 상태 요소가 있을 때만 한 번 더 감지합니다.
ok(main.includes("const pending = wizardDetectPending;")
  && main.includes("wizardDetectPending = false;")
  && main.includes('if (pending && !$("wizard-backdrop").hidden && wizardStep === 3'),
  "pending 재감지 조건(열린 3단계에서만)");
ok(!main.includes('stale() && !$("wizard-backdrop").hidden'),
  "옛 재감지 조건 잔존 0건");
ok(!main.includes("if (stale() && document.getElementById(\"wizard-ollama-status\"))"),
  "옛 재감지 조건 잔존 0건");
// 단계 재진입·열람 시 점유 해제(각각 1곳 이상, closeWizard 포함 3곳)
ok((main.match(/wizardDetectBusy = false;/g) ?? []).length >= 4,
  "wizardDetectBusy 해제 지점 4곳 이상(close·open·step3·finally)");

// 2. 폴백·격리 표기
const nextReset = main.slice(main.indexOf("const nextResetText"),
  main.indexOf('$("screen").innerHTML', main.indexOf("const nextResetText")));
ok(nextReset.indexOf("q.rpd_limit === 0") >= 0
  && nextReset.indexOf("q.rpd_limit === 0")
    < nextReset.indexOf("내 PC 로컬, 한도 없음"),
  "nextResetText 차단 판정이 한도 없음보다 먼저");
ok(main.includes("if (isOllamaLocal(p)) out.push"),
  "카드 로컬 배지 id 기준 정합");
// EL2: 프론트 전 게이트는 isOllamaLocal 정본 하나만 씁니다.
// .local 직접 참조는 isOllamaLocal 정의 1곳뿐이어야 합니다.
ok((main.match(/\.local\b/g) ?? []).length === 1,
  ".local 직접 참조는 isOllamaLocal 정의 1곳뿐");
ok(main.includes("p.conditional && !isOllamaLocal(p)"),
  "격리 ollama 조건부·로컬 배지 동시 표시 금지");
ok(main.indexOf("p.rpd_limit === 0") < main.indexOf("한도 없음 (내 PC 로컬"),
  "카드 사용량 줄 차단 우선");

// 3. 제외 개수·절단
ok(main.includes("Math.max(r.cloud_excluded ?? 0, seenCloud.size)"),
  "프론트 제외 개수 가산 중복 금지");
ok(!main.includes("(r.cloud_excluded ?? 0) + (detected.length - models.length)"),
  "옛 가산식 잔존 0건");
ok(main.includes("최대 200개까지만 표시해 일부가 잘렸습니다")
  && main.includes("r.models_truncated === true"),
  "200개 절단 고지는 models_truncated 플래그 기준(정확히 200개와 구분)");
ok((main.match(/ollamaDetectSummary\(r\)/g) ?? []).length === 2,
  "카드·마법사 공통 감지 정리 사용");

// 4. 비기본 주소 경고
ok((main.match(/ollamaBaseWarning/g) ?? []).length >= 3,
  "ollamaBaseWarning 정의+카드+마법사 사용");
for (const needle of ["localhost 표기", "기본 포트(11434)가 아닌 포트",
  "기본(http)이 아닌 스킴"])
  ok(main.includes(needle), `경고 사유: ${needle}`);

// 5. 문서
for (const rel of ["README.md", "README.ja.md", "README.es.md", "README.zh-CN.md"]) {
  const text = readRoot(rel);
  ok(/remote_host/.test(text) && /remote_model/.test(text),
    `${rel} 원격 표시 필드 제외 명시`);
}
ok(main.includes("클라우드 모델 ${cloudCount}개는 과금 경로라 표시하지 않고 선택도 막았습니다(이름 패턴·원격 표시 기준)"),
  "마법사 제외 근거 표기");
const appReadme = readApp("README.md");
ok(appReadme.includes("cloud_excluded") && appReadme.includes("과거 기록"),
  "app/README 과거 기록 주석");

console.log(`check_ollama_dr2 PASS (${checks} checks)`);
