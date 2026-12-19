// PickZero 프론트 빌드 (prod/dev 공통 단일 스크립트).
// 사용법: node build.mjs [prod|dev]  (package.json build/build:dev가 호출)
// prod: mock.js·소스맵 제거 + mock.js 동적 import 참조 자체를 거부
//       Promise로 치환해, 파일 없는 참조가 dist에 남지 않게 한다.
//       (Tauri 실행 시엔 도달하지 않지만, prod dist를 브라우저로 열면
//        모듈 로드 실패 대신 원인 문구가 오류로 드러난다.)
import fs from "node:fs";
import cp from "node:child_process";
import path from "node:path";

const mode = process.argv[2] || "prod";
if (mode !== "prod" && mode !== "dev")
  throw new Error(`알 수 없는 빌드 모드: ${mode} (prod|dev)`);
const dist = path.resolve("..", "dist");
if (
  path.basename(dist) !== "dist" ||
  !fs.existsSync(path.join(path.dirname(dist), "src", "package.json")) ||
  !fs.existsSync("tsconfig.json")
)
  throw new Error(
    "dist 경로 가드: app/src에서 실행해야 합니다 (지우려던 경로: " + dist + ")",
  );
fs.rmSync(dist, { recursive: true, force: true });
cp.execFileSync(
  process.execPath,
  ["node_modules/typescript/bin/tsc", "-p", "tsconfig.json"],
  { stdio: "inherit" },
);
for (const f of ["index.html", "styles.css"])
  fs.copyFileSync(f, path.join(dist, f));
const walk = (d) =>
  fs
    .readdirSync(d, { withFileTypes: true })
    .flatMap((e) =>
      e.isDirectory() ? walk(path.join(d, e.name)) : [path.join(d, e.name)],
    );
if (mode === "prod") {
  for (const p of walk(dist)) {
    const f = path.basename(p);
    if (f === "mock.js" || f.endsWith(".map")) fs.rmSync(p);
    else if (f.endsWith(".js") || f.endsWith(".css"))
      fs.writeFileSync(
        p,
        fs
          .readFileSync(p, "utf8")
          .replace(
            /import\(\s*(["'])\.\/mock\.js\1\s*\)/g,
            'Promise.reject(new Error("INTERNAL:프로덕션 빌드에는 미리보기 모의 백엔드가 없습니다. PickZero 앱으로 실행해 주세요."))',
          )
          // 소스맵 주석은 파일 끝이 아니어도(CRLF·후행 개행·CSS의
          // /*# */ 형태 포함) 전부 지웁니다(DP2). 끝 앵커만 쓰면
          // 주석 뒤에 무엇이든 붙는 순간 잔존합니다.
          .replace(/^[ \t]*\/\/[#@]\s*sourceMappingURL=.*$/gm, "")
          .replace(/\/\*[#@]\s*sourceMappingURL=[^*]*\*\//g, ""),
      );
  }
  const left = walk(dist).filter(
    (p) => path.basename(p) === "mock.js" || p.endsWith(".map"),
  );
  if (left.length) throw new Error("prod dist 오염: " + left.join(", "));
  const refs = walk(dist).filter(
    (p) => p.endsWith(".js") && fs.readFileSync(p, "utf8").includes("mock.js"),
  );
  if (refs.length)
    throw new Error("prod dist에 mock.js 참조 잔존: " + refs.join(", "));
  const mapRefs = walk(dist).filter((p) =>
    fs.readFileSync(p, "utf8").includes("sourceMappingURL"),
  );
  if (mapRefs.length)
    throw new Error("prod dist에 sourceMappingURL 잔존: " + mapRefs.join(", "));
}
const files = walk(dist)
  .map((p) => path.relative(dist, p))
  .sort();
const total = files.reduce(
  (a, f) => a + fs.statSync(path.join(dist, f)).size,
  0,
);
console.log(
  "dist 빌드 완료(" + mode + "): " + files.join(", ") + " / 총 " + total + "바이트",
);
