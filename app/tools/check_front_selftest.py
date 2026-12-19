#!/usr/bin/env python3
"""PickZero 프론트 검사 스크립트 음성 시험 (DT2).

사용법: python3 app/tools/check_front_selftest.py  (어느 폴더에서 실행해도 됨)
의존성: python3 표준 라이브러리 + bash. 네트워크 없음.

check_contract.sh·check_ipc_types.py·gen_ipc_types.py --check가
"항상 통과"하는 껍데기가 되지 않았는지 검증한다. 저장소를 임시
폴더에 복사한 뒤(원본 무수정) 한 곳씩 깨뜨려 검사가 종료코드
비0으로 실패하는지 확인하고, 깨뜨리지 않은 복사본은 통과하는지
(양성 대조)도 함께 확인한다.

제외 규칙 검증: tmp/lane1-backup에 가짜 옛 .rs를 심어도 검사
결과가 바뀌지 않아야 한다(계수 오염 방지, DT2). 파일 삭제는
하지 않는다 — 제외는 검사 스크립트의 열거 경로 규칙으로 보장한다.

복사 제외: tmp/**, *.exe, app/src-tauri/target, app/src/node_modules,
app/dist, app/screenshots, .git (검사 입력이 아닌 것들).
"""
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
EXCLUDE_DIRS = {"tmp", ".git", "target", "node_modules", "dist", "screenshots", "__pycache__"}


def ignore(_dir, names):
    return [n for n in names if n in EXCLUDE_DIRS or n.endswith(".exe")]


def run(cmd, cwd):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=300)


CHECKS = {
    "contract": ["bash", "app/tools/check_contract.sh"],
    "ipc": ["python3", "app/scripts/check_ipc_types.py"],
    "gen": ["python3", "app/scripts/gen_ipc_types.py", "--check"],
}

# (이름, 검사, 파일, 찾을 문자열, 바꿀 문자열) — 전부 실패해야 한다.
NEGATIVE = [
    ("등록 명령 이름 깨짐", "contract", "app/src-tauri/src/lib.rs",
     "commands::app_get_info,", "commands::app_get_info_broken,"),
    ("권한 identifier 깨짐", "contract", "app/src-tauri/permissions/pickzero.toml",
     'identifier = "allow-app-get-info"', 'identifier = "allow-app-get-info-x"'),
    ("버전 표기 불일치", "contract", "app/src/package.json",
     r're:"version": "[^"]+"', '"version": "0.0.0-selftest"'),
    ("오류 코드 집합 불일치", "ipc", "app/src/contract.ts",
     '"ANSWER_TOO_LARGE"', '"ANSWER_TOO_LARGE_X"'),
    ("TS 필수 필드 이름 깨짐", "ipc", "app/src/contract.ts",
     "interface AppInfo { version:", "interface AppInfo { version_x:"),
    ("생성본(ipc.generated.ts) 낡음", "gen", "app/src/ipc.generated.ts",
     "  version: string;", "  version_x: string;"),
    ("토스트 심각도 계약 깨짐", "ipc", "app/src/contract.ts",
     'severity: "alert"', 'severity: "polite"'),
    # RS 하드닝 변조군: 전부 contract 검사가 실패해야 한다.
    ("CSP unsafe-eval 추가", "contract", "app/src-tauri/tauri.conf.json",
     "script-src 'self'", "script-src 'self' 'unsafe-eval'"),
    ("CSP 중복 지시어", "contract", "app/src-tauri/tauri.conf.json",
     "style-src 'self';", "style-src 'self'; style-src 'unsafe-inline';"),
    ("CSP 낡은 해시 잔존", "contract", "app/src-tauri/tauri.conf.json",
     "script-src 'self' 'sha256-",
     "script-src 'self' 'sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=' 'sha256-"),
    ("identifier 변경", "contract", "app/src-tauri/tauri.conf.json",
     '"identifier": "com.freeaihub.app"', '"identifier": "com.evil.app"'),
    ("창 url 추가", "contract", "app/src-tauri/tauri.conf.json",
     '"label": "main",', '"label": "main", "url": "https://evil.example",'),
    ("frontendDist 변경", "contract", "app/src-tauri/tauri.conf.json",
     '"frontendDist": "../dist"', '"frontendDist": "../evil"'),
    ("devUrl 추가", "contract", "app/src-tauri/tauri.conf.json",
     '"frontendDist": "../dist"',
     '"frontendDist": "../dist", "devUrl": "http://evil.example"'),
    ("dangerousDisableAssetCspModification 추가", "contract",
     "app/src-tauri/tauri.conf.json", '"security": {',
     '"security": { "dangerousDisableAssetCspModification": true,'),
    ("assetProtocol scope 추가", "contract", "app/src-tauri/tauri.conf.json",
     '"security": {',
     '"security": { "assetProtocol": {"enable": true, "scope": ["**"]},'),
    ("targets 변경", "contract", "app/src-tauri/tauri.conf.json",
     '"targets": [\n      "nsis"\n    ]', '"targets": ["msi"]'),
    ("installMode 변경", "contract", "app/src-tauri/tauri.conf.json",
     '"installMode": "currentUser"', '"installMode": "perMachine"'),
    ("webviewInstallMode 변경", "contract", "app/src-tauri/tauri.conf.json",
     '"type": "embedBootstrapper"', '"type": "downloadBootstrapper"'),
    ("동봉 resources 경로 탈출", "contract", "app/src-tauri/tauri.conf.json",
     '"resources/model/tokenizer.json": "model/tokenizer.json"',
     '"../../etc/passwd": "model/tokenizer.json"'),
    ("동봉 모델 제거", "contract", "app/src-tauri/tauri.conf.json",
     '"resources/model/model_quint8_avx2.onnx": "model/model_quint8_avx2.onnx",',
     ''),
    ("beforeBuildCommand 되돌림", "contract", "app/src-tauri/tauri.conf.json",
     '"beforeBuildCommand": "npm --prefix src run build"',
     '"beforeBuildCommand": "npm run build"'),
    ("core 권한 교체", "contract", "app/src-tauri/capabilities/default.json",
     '"core:event:allow-listen"', '"core:event:allow-emit"'),
    ("capability 객체형 scope", "contract",
     "app/src-tauri/capabilities/default.json",
     '"core:event:allow-listen"',
     '{"identifier": "core:event:allow-listen", "allow": [{"event": "**"}]}'),
    ("추가 capability 파일", "contract",
     "app/src-tauri/capabilities/evil.json", None,
     '{"identifier": "evil", "windows": ["main"],'
     ' "permissions": ["core:event:allow-emit"]}'),
    ("추가 permission 파일", "contract",
     "app/src-tauri/permissions/evil.toml", None,
     '[[permission]]\nidentifier = "allow-evil"\n'
     'description = "evil"\ncommands.allow = ["app_get_info"]\n'),
    ("permissions [[set]] 추가", "contract",
     "app/src-tauri/permissions/pickzero.toml",
     'commands.allow = ["app_get_info"]',
     'commands.allow = ["app_get_info"]\n\n[[set]]\n'
     'identifier = "evil-set"\npermissions = ["allow-app-get-info"]'),
    ("permissions 숫자 identifier", "contract",
     "app/src-tauri/permissions/pickzero.toml",
     'identifier = "allow-app-get-info"', 'identifier = 123'),
    ("permissions 공백 변형", "contract",
     "app/src-tauri/permissions/pickzero.toml",
     'commands.allow = ["app_get_info"]',
     'commands.allow=["app_get_info", "chat_send"]'),
    ("permissions scope 와일드카드", "contract",
     "app/src-tauri/permissions/pickzero.toml",
     'commands.allow = ["app_get_info"]',
     'commands.allow = ["app_get_info"]\nscope = "**"'),
    ("invoke 브래킷 우회(attach.ts)", "contract", "app/src/attach.ts",
     None, None),
    ("index.html mock 참조", "contract", "app/src/index.html",
     "</body>", '<script src="./mock.js"></script></body>'),
    ("dist 하위 mock.js", "contract", "app/dist/sub/mock.js", None,
     "// evil mock"),
    ("keep-all 예외 위반", "contract", "app/src/styles.css",
     ".badge{", ".badge{word-break:break-all;"),
    ("인라인 style(attach.ts)", "contract", "app/src/attach.ts",
     None, None),
    ("내비게이션 배선 제거", "contract", "app/src-tauri/src/lib.rs",
     ".on_navigation(|_webview, url|", ".on_navigation_removed(|_webview, url|"),
]


def main():
    failures = []
    with tempfile.TemporaryDirectory(prefix="pickzero-selftest-") as tmp:
        work = Path(tmp) / "repo"
        shutil.copytree(ROOT, work, ignore=ignore)

        # 양성 대조: 깨뜨리지 않은 복사본은 3종 모두 통과해야 한다.
        for name, cmd in CHECKS.items():
            r = run(cmd, work)
            print(f"양성 {name}: 종료코드 {r.returncode} (기대 0)")
            if r.returncode != 0:
                failures.append(f"양성 대조 {name} 실패:\n{r.stdout[-2000:]}{r.stderr[-2000:]}")

        # 음성 시험: 한 곳씩 깨뜨리면 해당 검사가 실패해야 한다.
        for label, check, rel, old, new in NEGATIVE:
            path = work / rel
            if old is None and new is None:
                # 파일 끝에 변조 코드를 덧붙이는 경우 (RS)
                original = path.read_text(encoding="utf-8")
                addition = {
                    "invoke 브래킷 우회(attach.ts)":
                        '\nconst evilInvoke = (window as any).__TAURI__'
                        '.core["invoke"];\n',
                    "인라인 style(attach.ts)":
                        '\nconst evilHtml = `<div style="color:red"></div>`;\n',
                }[label]
                path.write_text(original + addition, encoding="utf-8")
                try:
                    r = run(CHECKS[check], work)
                finally:
                    path.write_text(original, encoding="utf-8")
                print(f"음성 {label} [{check}]: 종료코드 {r.returncode} (기대 비0)")
                if r.returncode == 0:
                    failures.append(f"음성 '{label}'인데 {check} 검사가 통과함")
                continue
            if old is None:
                # 새 파일을 심는 경우 (RS): 검사 뒤 지운다.
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(new, encoding="utf-8")
                try:
                    r = run(CHECKS[check], work)
                finally:
                    path.unlink()
                print(f"음성 {label} [{check}]: 종료코드 {r.returncode} (기대 비0)")
                if r.returncode == 0:
                    failures.append(f"음성 '{label}'인데 {check} 검사가 통과함")
                continue
            original = path.read_text(encoding="utf-8")
            if old.startswith("re:"):
                mutated, n = re.subn(old[3:], new, original, count=1)
            else:
                mutated, n = original.replace(old, new, 1), original.count(old)
            if n < 1:
                failures.append(f"음성 '{label}': 깨뜨릴 문자열을 찾지 못함 ({rel}: {old!r})")
                continue
            path.write_text(mutated, encoding="utf-8")
            try:
                r = run(CHECKS[check], work)
            finally:
                path.write_text(original, encoding="utf-8")
            print(f"음성 {label} [{check}]: 종료코드 {r.returncode} (기대 비0)")
            if r.returncode == 0:
                failures.append(f"음성 '{label}'인데 {check} 검사가 통과함")

        # 제외 규칙: tmp/lane1-backup의 가짜 옛 .rs가 계수를 오염시키면 안 된다.
        backup = work / "tmp" / "lane1-backup"
        backup.mkdir(parents=True)
        (backup / "chat.rs").write_text(
            '#[tauri::command]\npub fn fake_old_command() {}\n'
            'fn f() { let _ = "FAKE_OLD_ERROR_CODE: 옛 코드"; }\n',
            encoding="utf-8",
        )
        for name in ("contract", "ipc"):
            r = run(CHECKS[name], work)
            print(f"제외 규칙 {name} (tmp/lane1-backup 심음): 종료코드 {r.returncode} (기대 0)")
            if r.returncode != 0:
                failures.append(f"제외 규칙 위반: tmp/lane1-backup 때문에 {name} 실패")

    if failures:
        print("\n결과: FAIL")
        for f in failures:
            print("-", f)
        return 1
    print(f"\n결과: PASS (양성 3건·음성 {len(NEGATIVE)}건·제외 규칙 2건)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
