#!/usr/bin/env bash
# FreeAIHub 계약 일치 검사 (0.6.0 레인 E).
#
# 대조 대상 (하나라도 어긋나면 종료코드 1):
#   1. lib.rs generate_handler! 등록 명령
#   2. commands.rs #[tauri::command] 함수
#   3. permissions/freeaihub.toml commands.allow + identifier(allow-*)
#   4. capabilities/default.json allow-* 권한 (core:* 제외)
#   5. CONTRACT.md 에 명령명·실제 인자명이 전부 등장하는지
#   6. 프론트 main.ts invoke("...") 호출 명령 (등록 명령 부분집합인지,
#      등록됐는데 프론트에서 안 쓰는 명령은 경고)
#   7. 버전 표기 일치: Cargo.toml = tauri.conf.json = src/package.json
#      = src/contract.ts APP_VERSION
# 경고만 (실패 아님):
#   - tauri.conf.json plugins.updater 빈 설정(endpoints=[]·pubkey="")
#     → 제거 권고. 근거는 design/현재구조.md "업데이트" 절.
#
# 사용법: bash app/tools/check_contract.sh   (어느 폴더에서 실행해도 됨)
# 의존성: bash, grep, sed, python3(표준 라이브러리만). 네트워크 없음.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

python3 - "$APP_DIR" <<'PYEOF'
import json
import re
import sys
from pathlib import Path

app = Path(sys.argv[1])
tauri = app / "src-tauri"
errors = []
warnings = []


def read(p):
    return p.read_text(encoding="utf-8")


# 1. lib.rs generate_handler! 등록 명령
lib = read(tauri / "src" / "lib.rs")
m = re.search(r"generate_handler!\[(.*?)\]", lib, re.S)
handler = re.findall(r"commands::([a-z_]+)", m.group(1)) if m else []
if not handler:
    errors.append("lib.rs generate_handler! 목록을 찾지 못함")

# 2. commands.rs #[tauri::command] 함수와 인자명
cmd_src = read(tauri / "src" / "commands.rs")
cmd_fns = {}
for fm in re.finditer(
    r"#\[tauri::command[^\]]*\]\s*pub (?:async )?fn ([a-z_]+)\((.*?)\)\s*->",
    cmd_src,
    re.S,
):
    name, params = fm.group(1), fm.group(2)
    args = []
    for part in params.split(","):
        part = part.strip()
        if not part or ":" not in part:
            continue
        pname = part.split(":", 1)[0].strip()
        if pname in ("state", "app"):
            continue
        args.append(pname)
    cmd_fns[name] = args

# 3. permissions/freeaihub.toml
perm = read(tauri / "permissions" / "freeaihub.toml")
perm_cmds = re.findall(r'commands\.allow = \["([a-z_]+)"\]', perm)
perm_ids = re.findall(r'identifier = "(allow-[a-z-]+)"', perm)

# 4. capabilities/default.json
cap = json.loads(read(tauri / "capabilities" / "default.json"))
cap_allow = [p for p in cap.get("permissions", []) if p.startswith("allow-")]
cap_core = [p for p in cap.get("permissions", []) if not p.startswith("allow-")]

# 5. CONTRACT.md
contract = read(app / "CONTRACT.md")

# 6. 프론트 invoke 호출
front = read(app / "src" / "main.ts")
front_invoked = set(re.findall(r'invoke(?:<[^>]*>)?\(\s*"([a-z_]+)"', front))
# 줄바꿈 뒤 인자로 명령명을 넘기는 형태: invoke<...>( \n "provider_test", ...)
front_invoked |= set(re.findall(r'invoke(?:<[^>]*>)?\(\s*\n\s*"([a-z_]+)"', front))

handler_set = set(handler)


def compare(label, got, want):
    got_set = set(got)
    if len(got) != len(got_set):
        dup = sorted({x for x in got if got.count(x) > 1})
        errors.append(f"{label}: 중복 {dup}")
    missing = sorted(want - got_set)
    extra = sorted(got_set - want)
    if missing:
        errors.append(f"{label}: 누락 {missing}")
    if extra:
        errors.append(f"{label}: 초과 {extra}")
    return len(got_set)


n_handler = compare("lib.rs 등록", handler, handler_set)
compare("commands.rs 함수", list(cmd_fns), handler_set)
compare("permissions commands.allow", perm_cmds, handler_set)
compare(
    "permissions identifier",
    perm_ids,
    {"allow-" + c.replace("_", "-") for c in handler_set},
)
compare(
    "capabilities allow-*",
    cap_allow,
    {"allow-" + c.replace("_", "-") for c in handler_set},
)

# CONTRACT 명령·인자 등장 여부
for cmd in sorted(handler_set):
    if not re.search(rf"\b{re.escape(cmd)}\b", contract):
        errors.append(f"CONTRACT.md: 명령 {cmd} 없음")
    for arg in cmd_fns.get(cmd, []):
        if not re.search(rf"\b{re.escape(arg)}\b", contract):
            errors.append(f"CONTRACT.md: {cmd} 인자 {arg} 없음")

# 프론트 호출: 등록 명령 부분집합이어야 하고, 미사용은 경고
unknown_front = sorted(front_invoked - handler_set)
if unknown_front:
    errors.append(f"main.ts: 등록되지 않은 명령 호출 {unknown_front}")
unused_front = sorted(handler_set - front_invoked)
if unused_front:
    warnings.append(f"main.ts에서 호출하지 않는 등록 명령: {unused_front}")

# 7. 버전 일치
cargo_ver = re.search(r'^version = "([^"]+)"', read(tauri / "Cargo.toml"), re.M)
tauri_conf = json.loads(read(tauri / "tauri.conf.json"))
pkg_ver = json.loads(read(app / "src" / "package.json")).get("version")
contract_ts_ver = re.search(
    r'export const APP_VERSION = "([^"]+)"', read(app / "src" / "contract.ts")
)
versions = {
    "Cargo.toml": cargo_ver.group(1) if cargo_ver else None,
    "tauri.conf.json": tauri_conf.get("version"),
    "src/package.json": pkg_ver,
    "src/contract.ts APP_VERSION": contract_ts_ver.group(1) if contract_ts_ver else None,
}
if len(set(versions.values())) != 1:
    errors.append(f"버전 불일치: {versions}")

# 경고: 빈 업데이트 설정
updater = tauri_conf.get("plugins", {}).get("updater")
if updater is not None and not updater.get("endpoints") and not updater.get("pubkey"):
    warnings.append(
        "tauri.conf.json plugins.updater 빈 설정(endpoints=[], pubkey=\"\") "
        "잔존 — 제거 권고(design/현재구조.md)"
    )
if tauri_conf.get("bundle", {}).get("createUpdaterArtifacts") is False:
    warnings.append("bundle.createUpdaterArtifacts=false 잔존 — 업데이트 도입 전까지 제거 권고")

print(f"등록 명령(lib.rs): {n_handler}개")
print(f"commands.rs 함수: {len(cmd_fns)}개, 인자 총 {sum(len(v) for v in cmd_fns.values())}개")
print(f"permissions: {len(perm_cmds)}개, capabilities allow-*: {len(cap_allow)}개 "
      f"(core 등 그 외 {len(cap_core)}개: {cap_core})")
print(f"프론트 invoke 호출 명령: {len(front_invoked)}종")
print(f"버전: {versions}")
for w in warnings:
    print(f"WARN: {w}")
if errors:
    for e in errors:
        print(f"FAIL: {e}")
    print(f"결과: FAIL ({len(errors)}건)")
    sys.exit(1)
print("결과: PASS (명령·권한·계약·프론트·버전 일치)")
PYEOF
