#!/usr/bin/env bash
# PickZero 계약 일치 검사 (0.6.0 레인 E).
#
# 대조 대상 (하나라도 어긋나면 종료코드 1):
#   1. lib.rs generate_handler! 등록 명령
#   2. commands.rs #[tauri::command] 함수
#   3. permissions/pickzero.toml commands.allow + identifier(allow-*)
#   4. capabilities/default.json allow-* 권한 (core:* 제외)
#   5. CONTRACT.md 에 명령명·실제 인자명이 전부 등장하는지
#   6. 프론트 main.ts invoke("...") 호출 명령 (등록 명령 부분집합인지,
#      등록됐는데 프론트에서 안 쓰는 명령은 경고). 작은따옴표·백틱·
#      중첩 제네릭(invoke<Array<string>>('...')) 형태도 인식한다.
#   7. 버전 표기 일치: Cargo.toml = tauri.conf.json = src/package.json
#      = src/contract.ts APP_VERSION = Cargo.lock(pickzero)
#      = src/package-lock.json(루트·packages[""])
#   8. 전 명령 #[tauri::command(rename_all = "snake_case")] 강제
#      (빠지면 다단어 인자가 camelCase로 바뀌어 프론트 호출이 깨진다)
#   9. capabilities windows ⊆ tauri.conf.json 창 label, 권한 항목은
#      문자열·객체형({"identifier": ...}) 모두 처리(크래시 금지)
#  11. 제3자 고지 복사본 동일성·기준 버전: 루트 THIRD_PARTY_NOTICES.md
#      = app/ 복사본 = src-tauri/licenses/ 동봉본(바이트 동일),
#      기준 버전 표기 = 앱 버전, MODEL_NOTICE.md 제목 버전 = 앱 버전.
#      복사본이 어긋나면 설치파일 동봉 고지가 구식으로 나간다.
#  10. --strict-resources 일 때만: tauri.conf.json bundle resources
#      원본 경로·icon 파일 존재 검사. 기본 실행에서는 검사하지 않는다
#      (공개 트리는 모델·런타임 자산 부재가 정상이라 상시 실패 금지).
#  12. dist 오염 가드: app/dist/mock.js가 있으면 실패. 캡처용 개발 빌드
#      (build:dev)가 남긴 dist를 그대로 설치파일에 넣는 사고를 막는다.
#      dist가 아예 없으면(신선한 클론·CI) 통과다. 고치는 법은
#      cd app/src && npm run build (프로덕션 재빌드).
#  13. README 수치 대조: 제공자 수(providers.manifest.json 항목 수),
#      분야 수(contract.ts FALLBACK_SPECIALTIES 항목 수), 권한 총수
#      (capabilities 권한 총개수 = 명령 allow-* + 이벤트 core:*)가
#      README 4종(README.md 영문 요약 포함) 표기와 일치하는지.
#      수치를 바꾸면 README 표기도 같은 변경에서 함께 갱신할 것.
#  14. CSP↔인라인 스크립트 해시 대조: index.html 인라인 <script> 본문의
#      sha256 해시가 tauri.conf.json CSP script-src에 전부 있어야 하고,
#      script-src에 'unsafe-inline'은 금지다. 스크립트를 고치면 해시도
#      같은 변경에서 갱신할 것(안 하면 테마 초기화 스크립트가 차단됨).
#      아울러 창 onNewWindow=deny(외부 새 창 차단) 명시도 대조한다.
#  15. CSP style-src 하드닝(DP2): style-src는 'self'만 허용하고
#      'unsafe-inline'은 금지다. 아울러 프론트 소스(main.ts·index.html)에
#      인라인 style 속성과 <style> 요소가 0건인지 대조한다. 인라인
#      스타일이 필요하면 styles.css 클래스로 옮길 것(CSSOM 변경은
#      CSP에 막히지 않으므로 동적 값은 data 속성+CSSOM으로).
#  16. 설치파일 번들 가드(AB2+BL2 회귀 방지): publisher·license·
#      licenseFile·beforeBuildCommand·installerHooks가 고정값과
#      일치하고, licenseFile·installerHooks 파일이 실재하며,
#      제거 안내창이 동봉되지 않은 문서를 참조하지 않는지 대조한다.
#  17. README 4종 문서 정합: 캡처 이미지 임베드 0건(공개본 PNG 없음),
#      MCP 후보 4종·0.6.6 답변 저장 항목, 첨부 확장자·오류 코드
#      수치(원본 attach.ts·contract.ts 개수와 대조) 표기 존재.
#  18. 하드닝 게이트(RS): capabilities/permissions 파일 집합·형식 고정
#      (추가 파일·객체형 scope·[[set]]·숫자 identifier·공백 변형·scope
#      와일드카드 전부 실패), core 권한 허용목록 정확 일치, CSP 전문
#      고정(중복 지시어·unsafe-eval 포함), tauri.conf 핵심 키 고정
#      (identifier·창 url 부재·frontendDist·devUrl 부재·
#      dangerousDisableAssetCspModification 부재·assetProtocol 부재·
#      targets·installMode·webviewInstallMode·동봉 resources 전문),
#      내비게이션 가드 배선(lib.rs on_navigation), invoke 검사 범위
#      (전 프론트 ts, 브래킷·별칭 우회 실패), mock 참조 층위(dist
#      재귀·index.html), 인라인 style 전 파일, keep-all 예외 고정,
#      CSP 낡은 해시 잔존(해시 집합 = 인라인 스크립트 해시 집합).
# 경고만 (실패 아님):
#   - tauri.conf.json plugins.updater 빈 설정(endpoints=[]·pubkey="")
#     → 제거 권고. 근거는 design/현재구조.md "업데이트" 절.
#
# 사용법: bash app/tools/check_contract.sh [--strict-resources]
#         (어느 폴더에서 실행해도 됨)
# 의존성: bash, grep, sed, python3(표준 라이브러리만). 네트워크 없음.
# 제외 규칙(DT2): 이 검사는 아래 열거된 경로만 읽는다. tmp/**(예:
# tmp/lane1-backup의 옛 .rs 백업)는 명령·인자·수치 계수에 넣지 않는다.
# 파일 삭제는 결정 사항이라 하지 않으며, 제외는 이 규칙으로만 보장한다.
# 음성 시험: app/tools/check_front_selftest.py
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

STRICT_RESOURCES=0
for arg in "$@"; do
  case "$arg" in
    --strict-resources) STRICT_RESOURCES=1 ;;
    *)
      echo "알 수 없는 인자: $arg (사용법: check_contract.sh [--strict-resources])" >&2
      exit 2
      ;;
  esac
done

python3 - "$APP_DIR" "$STRICT_RESOURCES" <<'PYEOF'
import base64
import hashlib
import json
import re
import sys
from pathlib import Path

app = Path(sys.argv[1])
strict_resources = len(sys.argv) > 2 and sys.argv[2] == "1"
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
#    전 명령 rename_all = "snake_case" 강제: 빠지면 Tauri가 다단어
#    인자명을 camelCase로 기대해 프론트의 snake_case 호출이 깨진다.
cmd_src = read(tauri / "src" / "commands.rs")
cmd_fns = {}
for fm in re.finditer(
    r"#\[tauri::command([^\]]*)\]\s*pub (?:async )?fn ([a-z_]+)\((.*?)\)\s*->",
    cmd_src,
    re.S,
):
    attr, name, params = fm.group(1), fm.group(2), fm.group(3)
    if not re.search(r'rename_all\s*=\s*"snake_case"', attr):
        errors.append(
            f'commands.rs: {name}에 #[tauri::command(rename_all = "snake_case")] 없음'
            f" (현재 속성: #[tauri::command{attr}])"
        )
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

# 3. permissions/pickzero.toml
perm = read(tauri / "permissions" / "pickzero.toml")
perm_cmds = re.findall(r'commands\.allow = \["([a-z_]+)"\]', perm)
perm_ids = re.findall(r'identifier = "(allow-[a-z-]+)"', perm)

# 4. capabilities/default.json
#    권한 항목은 문자열과 객체형({"identifier": "...", ...}) 둘 다
#    올 수 있다. 객체형을 문자열로 가정하면 크래시하므로 identifier를
#    추출하고, 형식이 다르면 검사 실패로 보고한다(트레이스백 금지).
cap = json.loads(read(tauri / "capabilities" / "default.json"))
cap_perm_ids = []
for entry in cap.get("permissions", []):
    if isinstance(entry, str):
        cap_perm_ids.append(entry)
    elif isinstance(entry, dict) and isinstance(entry.get("identifier"), str):
        cap_perm_ids.append(entry["identifier"])
    else:
        errors.append(f"capabilities/default.json: 알 수 없는 권한 항목 형식 {entry!r}")
cap_allow = [p for p in cap_perm_ids if p.startswith("allow-")]
cap_core = [p for p in cap_perm_ids if not p.startswith("allow-")]
cap_windows = cap.get("windows", [])

# 5. CONTRACT.md
contract = read(app / "CONTRACT.md")

# 6. 프론트 invoke 호출
#    invoke<Array<string>>('cmd')·invoke(`cmd`)처럼 중첩 제네릭과
#    작은따옴표·백틱을 쓰는 형태까지 인식한다. 정규식 한 줄로는
#    중첩 꺾쇠를 셀 수 없어 invoke 뒤를 직접 스캔한다.
front = read(app / "src" / "main.ts")
front_files = {
    name: read(app / "src" / name)
    for name in ("main.ts", "attach.ts", "contract.ts", "ipc.generated.ts")
}


def scan_invoke_calls(src):
    """(명령명 집합, 동적 호출 수). 함수 정의(function invoke<...>) 제외."""
    names, dynamic = set(), 0
    for m in re.finditer(r"\binvoke\b", src):
        if re.search(r"\bfunction\s*$", src[: m.start()]):
            continue  # invoke 래퍼 함수 정의 자체
        i = m.end()
        while i < len(src) and src[i] in " \t\r\n":
            i += 1
        if i < len(src) and src[i] == "<":  # 제네릭: 꺾쇠 깊이로 짝 찾기
            depth = 0
            while i < len(src):
                if src[i : i + 2] == "=>":  # 함수 타입의 화살표는 꺾쇠가 아님
                    i += 2
                    continue
                if src[i] == "<":
                    depth += 1
                elif src[i] == ">":
                    depth -= 1
                    if depth == 0:
                        i += 1
                        break
                i += 1
            while i < len(src) and src[i] in " \t\r\n":
                i += 1
        if i >= len(src) or src[i] != "(":
            continue  # 호출이 아님(타입 참조·주석 등)
        i += 1
        while i < len(src) and src[i] in " \t\r\n":
            i += 1
        if i < len(src) and src[i] in "\"'`":
            quote = src[i]
            end = src.find(quote, i + 1)
            literal = src[i + 1 : end] if end != -1 else ""
            if re.fullmatch(r"[a-z_]+", literal):
                names.add(literal)
            else:
                dynamic += 1  # 템플릿 보간 등 정적으로 확정 불가
        else:
            dynamic += 1  # 변수로 명령명을 넘기는 동적 호출
    return names, dynamic


front_invoked, dynamic_invokes = set(), 0
for _fname, _fsrc in front_files.items():
    _names, _dyn = scan_invoke_calls(_fsrc)
    front_invoked |= _names
    dynamic_invokes += _dyn
    # 브래킷 표기·별칭 우회(RS): invoke["cmd"]·core["invoke"]·
    # const alias = invoke·{ invoke: alias } 형태는 정적 대조를
    # 우회하므로 전부 실패로 본다.
    for _pat, _label in (
        (r"\binvoke\s*\[", "invoke 브래킷 표기"),
        (r"\[\s*[\"']invoke[\"']\s*\]", "['invoke'] 브래킷 접근"),
        (r"=\s*invoke\s*[;,)]", "invoke 별칭 대입"),
        (r"\{[^}]*\binvoke\s*:", "invoke 구조분해 별칭"),
        (r"\bcore\s*\.\s*invoke\b(?!\s*\()", "core.invoke 비호출 참조"),
    ):
        if _fname == "main.ts" and _label == "core.invoke 비호출 참조":
            continue  # 래퍼 정의 안의 core.invoke( 호출은 아래에서 별도 대조
        if re.search(_pat, _fsrc):
            errors.append(f"{_fname}: {_label} 금지 (invoke 우회, RS)")
if dynamic_invokes:
    errors.append(
        f"프론트: 정적으로 확정할 수 없는 invoke 호출 {dynamic_invokes}건"
        " (명령명은 문자열 리터럴로 직접 쓸 것)"
    )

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
# 잠금파일 버전까지 대조한다. Cargo.lock의 pickzero 패키지와
# package-lock.json 루트·packages[""]가 어긋나면 --locked 빌드나
# npm ci가 옛 버전을 조용히 쓰게 된다.
cargo_lock = read(tauri / "Cargo.lock")
lock_pkg = re.search(
    r'\[\[package\]\]\s*\nname = "pickzero"\s*\nversion = "([^"]+)"', cargo_lock
)
versions["src-tauri/Cargo.lock pickzero"] = lock_pkg.group(1) if lock_pkg else None
pkg_lock = json.loads(read(app / "src" / "package-lock.json"))
versions["src/package-lock.json"] = pkg_lock.get("version")
versions['src/package-lock.json packages[""]'] = (
    pkg_lock.get("packages", {}).get("", {}).get("version")
)
if len(set(versions.values())) != 1:
    errors.append(f"버전 불일치: {versions}")

# 11. 제3자 고지 복사본 동일성·기준 버전 대조
notice_paths = [
    app.parent / "THIRD_PARTY_NOTICES.md",
    app / "THIRD_PARTY_NOTICES.md",
    tauri / "licenses" / "THIRD_PARTY_NOTICES.md",
]
notice_texts = []
for np_ in notice_paths:
    if np_.exists():
        notice_texts.append(read(np_))
    else:
        errors.append(f"제3자 고지 파일 없음: {np_}")
        notice_texts.append(None)
if len(set(t for t in notice_texts if t is not None)) > 1:
    errors.append(
        "THIRD_PARTY_NOTICES.md 복사본 불일치: 루트·app/·"
        "src-tauri/licenses/ 세 복사본이 바이트 동일해야 함"
    )
app_version = next(iter(set(versions.values())), None)
for np_, text in zip(notice_paths, notice_texts):
    if text is None:
        continue
    bm = re.search(r"기준 버전: PickZero ([0-9][^ \n]*)", text)
    if not bm:
        errors.append(f"{np_.name}({np_.parent.name}): 기준 버전 표기 없음")
    elif app_version and bm.group(1) != app_version:
        errors.append(
            f"THIRD_PARTY_NOTICES.md 기준 버전 {bm.group(1)} != 앱 버전 {app_version}"
        )
model_notice = tauri / "licenses" / "MODEL_NOTICE.md"
if model_notice.exists():
    mm = re.search(r"\(([0-9]+\.[0-9]+\.[0-9]+)\)", read(model_notice))
    if not mm:
        errors.append("MODEL_NOTICE.md: 제목 버전 표기 없음")
    elif app_version and mm.group(1) != app_version:
        errors.append(f"MODEL_NOTICE.md 버전 {mm.group(1)} != 앱 버전 {app_version}")
else:
    errors.append(f"모델 고지 파일 없음: {model_notice}")

# 9. capabilities windows ⊆ tauri.conf.json 창 label
#    창 label이 어긋나면 capability 전체가 무효가 돼 IPC가 전부 막힌다.
conf_labels = {
    w.get("label")
    for w in tauri_conf.get("app", {}).get("windows", [])
    if isinstance(w, dict)
}
unknown_windows = sorted(set(cap_windows) - conf_labels)
if unknown_windows:
    errors.append(
        f"capabilities/default.json: tauri.conf.json에 없는 창 {unknown_windows}"
        f" (conf 창 label: {sorted(x for x in conf_labels if x)})"
    )
if not cap_windows:
    errors.append("capabilities/default.json: windows가 비어 있음 (IPC 권한 무효)")

# 10. --strict-resources: bundle resources 원본·icon 존재 검사.
#     기본 실행에서는 건너뛴다(공개 트리는 자산 부재가 정상).
#     자산 확보(fetch_embed_assets.sh --with-vc) 뒤 NSIS 빌드 전에
#     돌리면 리소스 누락을 빌드 막바지가 아닌 여기서 잡는다.
if strict_resources:
    bundle = tauri_conf.get("bundle", {})
    resources = bundle.get("resources", {})
    resource_srcs = list(resources) if isinstance(resources, dict) else list(resources)
    for rel in resource_srcs + list(bundle.get("icon", [])):
        if not (tauri / rel).exists():
            errors.append(f"tauri.conf.json: 리소스/아이콘 파일 없음 src-tauri/{rel}")

# 경고: 빈 업데이트 설정
updater = tauri_conf.get("plugins", {}).get("updater")
if updater is not None and not updater.get("endpoints") and not updater.get("pubkey"):
    warnings.append(
        "tauri.conf.json plugins.updater 빈 설정(endpoints=[], pubkey=\"\") "
        "잔존 — 제거 권고(design/현재구조.md)"
    )
if tauri_conf.get("bundle", {}).get("createUpdaterArtifacts") is False:
    warnings.append("bundle.createUpdaterArtifacts=false 잔존 — 업데이트 도입 전까지 제거 권고")

# 12. dist 오염 가드 (mock.js 잔존 = 개발 빌드 dist). 하위 폴더
#     (dist/sub/mock.js)까지 재귀로 본다(RS).
dist_dir = app / "dist"
if dist_dir.exists():
    for mock_path in sorted(dist_dir.rglob("mock.js")):
        errors.append(
            f"app/dist/{mock_path.relative_to(dist_dir)} 잔존 — 개발 빌드"
            "(build:dev) dist다. 설치파일에 모의 번들이 들어가지 않게"
            " cd app/src && npm run build 로 프로덕션 재빌드할 것"
        )
    dist_index = dist_dir / "index.html"
    if dist_index.exists() and "mock.js" in read(dist_index):
        errors.append("app/dist/index.html: mock.js 참조 잔존 (RS)")
if "mock.js" in read(app / "src" / "index.html"):
    errors.append("src/index.html: mock.js 참조 금지 (모의 번들은 동적 import만, RS)")

# 13. README 수치 대조 (제공자·분야·권한 총수)
#     원본을 세어 README 4종 표기와 대조한다. 표기가 아예 없으면
#     (문구 변경으로 패턴이 빗나가면) 조용히 통과하지 않고 실패한다.
manifest = json.loads(read(tauri / "providers.manifest.json"))
n_providers = len(manifest) if isinstance(manifest, list) else None
if n_providers is None:
    errors.append("providers.manifest.json: 최상위가 배열이 아님 (제공자 수 셀 수 없음)")

contract_ts = read(app / "src" / "contract.ts")
fb = re.search(r"FALLBACK_SPECIALTIES[^=]*=\s*\[(.*?)\];", contract_ts, re.S)
n_fields = len(re.findall(r'\["[^"]+",\s*"[^"]+"\]', fb.group(1))) if fb else None
if n_fields is None:
    errors.append("contract.ts: FALLBACK_SPECIALTIES 표를 찾지 못함 (분야 수 셀 수 없음)")

n_perm_cmd = len(cap_allow)
n_perm_event = len(cap_core)
n_perm_total = len(cap_perm_ids)

# (파일, [(패턴, 기대값, 이름)], 권한 패턴(명령·이벤트·총 3그룹))
readme_checks = [
    (
        "README.md",
        [
            (r"업체 (\d+)곳 통합", n_providers, "제공자 수"),
            (r"(\d+) AI providers", n_providers, "제공자 수(영문 요약)"),
            (r"분야 (\d+)종", n_fields, "분야 수"),
            (r"one of (\d+) fields", n_fields, "분야 수(영문 요약)"),
        ],
        r"명령 (\d+)개 \+ 이벤트 (\d+)종 = 총 (\d+)개",
    ),
    (
        "README.es.md",
        [
            (r"(\d+) proveedores", n_providers, "제공자 수"),
            (r"(\d+) campos", n_fields, "분야 수"),
        ],
        r"(\d+) comandos \+ (\d+) de eventos = (\d+)",
    ),
    (
        "README.ja.md",
        [
            (r"(\d+)事業者", n_providers, "제공자 수"),
            (r"(\d+)分野", n_fields, "분야 수"),
        ],
        r"コマンド(\d+)個＋イベント(\d+)種＝計(\d+)個",
    ),
    (
        "README.zh-CN.md",
        [
            (r"(\d+) 家服务商", n_providers, "제공자 수"),
            (r"(\d+) 个领域", n_fields, "분야 수"),
        ],
        r"命令 (\d+) 个＋事件 (\d+) 种＝共 (\d+) 个",
    ),
]
for readme_name, checks, perm_pattern in readme_checks:
    readme_path = app.parent / readme_name
    if not readme_path.exists():
        errors.append(f"{readme_name}: 파일 없음 (README 수치 대조 불가)")
        continue
    readme_text = read(readme_path)
    for pattern, want, label in checks:
        found = [int(x) for x in re.findall(pattern, readme_text)]
        if not found:
            errors.append(f"{readme_name}: {label} 표기 없음 (패턴 {pattern!r})")
        elif want is not None and any(x != want for x in found):
            errors.append(
                f"{readme_name}: {label} 표기 {found} != 원본 {want}"
            )
    perm_found = [
        tuple(int(x) for x in groups)
        for groups in re.findall(perm_pattern, readme_text)
    ]
    if not perm_found:
        errors.append(f"{readme_name}: 권한 총수 표기 없음 (패턴 {perm_pattern!r})")
    elif any(
        groups != (n_perm_cmd, n_perm_event, n_perm_total) for groups in perm_found
    ):
        errors.append(
            f"{readme_name}: 권한 표기 {perm_found} != 원본 "
            f"(명령 {n_perm_cmd}, 이벤트 {n_perm_event}, 총 {n_perm_total})"
        )

# 14. CSP 인라인 스크립트 해시 + onNewWindow=deny 대조
csp = tauri_conf.get("app", {}).get("security", {}).get("csp", "")
script_src = ""
for directive in csp.split(";"):
    directive = directive.strip()
    if directive.startswith("script-src "):
        script_src = directive
if not script_src:
    errors.append("tauri.conf.json CSP: script-src 지시어 없음")
if "'unsafe-inline'" in script_src:
    errors.append("tauri.conf.json CSP: script-src에 'unsafe-inline' 금지 (해시 허용만)")
index_html = read(app / "src" / "index.html")
inline_scripts = re.findall(
    r"<script(?![^>]*\bsrc=)[^>]*>(.*?)</script>", index_html, re.S
)
for body in inline_scripts:
    digest = base64.b64encode(hashlib.sha256(body.encode("utf-8")).digest()).decode()
    if f"'sha256-{digest}'" not in script_src:
        errors.append(
            f"CSP script-src에 인라인 스크립트 해시 'sha256-{digest}' 없음"
            " (index.html 스크립트를 고쳤으면 해시도 갱신할 것)"
        )
for w in tauri_conf.get("app", {}).get("windows", []):
    if isinstance(w, dict) and w.get("onNewWindow", {}).get("action") != "deny":
        errors.append(
            f"tauri.conf.json 창 {w.get('label')}: onNewWindow action=deny 명시 없음"
            " (외부 새 창 차단)"
        )

# 15. CSP style-src 'self' 고정 + 인라인 style 0건 (DP2)
style_src = ""
for directive in csp.split(";"):
    directive = directive.strip()
    if directive.startswith("style-src "):
        style_src = directive
if style_src != "style-src 'self'":
    errors.append(
        f"tauri.conf.json CSP: style-src는 \"style-src 'self'\"만 허용"
        f" (현재 {style_src!r}; 'unsafe-inline' 금지, 인라인 스타일은"
        " styles.css 클래스로 옮길 것)"
    )
inline_style_count = 0
for rel in ("src/main.ts", "src/attach.ts", "src/contract.ts",
            "src/index.html"):
    text = read(app / rel)
    inline_style_count += len(re.findall(r"\sstyle\s*=\s*[\"'`]", text))
    inline_style_count += len(re.findall(r"<style[\s>]", text))
    inline_style_count += len(re.findall(
        r"setAttribute\(\s*[\"']style[\"']", text))
    inline_style_count += len(re.findall(r"\.cssText\s*=", text))
if inline_style_count:
    errors.append(
        f"프론트 소스에 인라인 style 속성/<style> 요소 {inline_style_count}건"
        " (CSP style-src 'self'에서 차단됨; styles.css 클래스로 옮길 것)"
    )

# 16. CONTRACT 현행 수치·토스트 호출 수 대조 (DQ2)
# 현행 수치(명령·권한·오류코드)가 CONTRACT에 적혀 있고, 토스트
# 오류 호출 쪽 개수가 main.ts 실제 호출 수와 일치하는지 본다.
# 옛 총수는 "당시" 표기로만 남아야 한다.
for label, want in (("명령 총", n_handler), ("권한 총", n_perm_total)):
    if f"{label} {want}개" not in contract:
        errors.append(f"CONTRACT.md: 현행 {label} {want}개 표기 없음 (DQ2)")
toast_calls = len(re.findall(r"\btoastError\(", front)) - 1  # 정의 1건 제외
toast_m = re.search(r"호출 쪽 (\d+)곳 전부", contract)
if not toast_m:
    errors.append("CONTRACT.md: 토스트 호출 쪽 개수 표기 없음 (DQ2)")
elif int(toast_m.group(1)) != toast_calls:
    errors.append(
        f"CONTRACT.md: 토스트 호출 쪽 {toast_m.group(1)}곳 != "
        f"main.ts 실제 {toast_calls}곳 (DQ2)")


# 16. 설치파일 번들 가드 (AB2+BL2)
bundle = tauri_conf.get("bundle", {})
if bundle.get("publisher") != "PickZero contributors":
    errors.append(
        f"tauri.conf.json bundle.publisher {bundle.get('publisher')!r}"
        " != 'PickZero contributors' (AB2/BL2)")
if bundle.get("license") != "MIT":
    errors.append(f"tauri.conf.json bundle.license {bundle.get('license')!r} != 'MIT'")
license_file_rel = bundle.get("licenseFile")
if license_file_rel != "licenses/LICENSE-MIT.txt":
    errors.append(
        f"tauri.conf.json bundle.licenseFile {license_file_rel!r}"
        " != 'licenses/LICENSE-MIT.txt'")
else:
    license_file = tauri / license_file_rel
    root_license = app.parent / "LICENSE"
    if not license_file.exists():
        errors.append(f"licenseFile 파일 없음: src-tauri/{license_file_rel}")
    elif root_license.exists() and read(license_file) != read(root_license):
        errors.append("licenseFile 내용이 루트 LICENSE와 다름")
before_build = tauri_conf.get("build", {}).get("beforeBuildCommand")
if before_build != "npm --prefix src run build":
    errors.append(
        f"tauri.conf.json build.beforeBuildCommand {before_build!r}"
        " != 'npm --prefix src run build' (Tauri CLI는 app/에서 실행되고"
        " package.json은 app/src에만 있다. 문서·설정·검사 정본 일치, RS)")
installer_hooks_rel = (
    bundle.get("windows", {}).get("nsis", {}).get("installerHooks"))
if installer_hooks_rel != "installer-hooks.nsh":
    errors.append(
        f"tauri.conf.json nsis.installerHooks {installer_hooks_rel!r}"
        " != 'installer-hooks.nsh' (제거 안내창 소실 방지, AB2/BL2)")
else:
    hooks_file = tauri / installer_hooks_rel
    if not hooks_file.exists():
        errors.append(f"installerHooks 파일 없음: src-tauri/{installer_hooks_rel}")
    else:
        hooks_text = read(hooks_file)
        if "NSIS_HOOK_POSTUNINSTALL" not in hooks_text:
            errors.append("installer-hooks.nsh: NSIS_HOOK_POSTUNINSTALL 없음")
        # 안내창은 자기완결형이어야 한다: 설치본에 동봉되지 않은
        # INSTALLER_NOTICES.md를 사용자에게 참조하라고 하면 안 된다.
        # (주석 속 언급은 허용, MessageBox 본문만 검사)
        for line in hooks_text.splitlines():
            if "MessageBox" in line and "INSTALLER_NOTICES" in line:
                errors.append(
                    "installer-hooks.nsh: 안내창이 동봉되지 않은"
                    " INSTALLER_NOTICES.md를 참조함 (자기완결형 문구로 고칠 것)")
        for needle in ("%APPDATA%", "Credential Manager", "FreeAIHub"):
            if needle not in hooks_text:
                errors.append(f"installer-hooks.nsh: 잔류 고지 {needle!r} 없음")

# 17. README 4종 문서 정합 (캡처 임베드·MCP 후보·0.6.6·수치 표기)
attach_ts = read(app / "src" / "attach.ts")
attach_m = re.search(r"ATTACH_EXTS = new Set\(\[(.*?)\]\)", attach_ts, re.S)
n_attach_exts = len(re.findall(r'"[a-z]+"', attach_m.group(1))) if attach_m else None
if n_attach_exts is None:
    errors.append("attach.ts: ATTACH_EXTS 표를 찾지 못함 (첨부 확장자 수 셀 수 없음)")
error_meta_m = re.search(r"ERROR_META[^=]*= \{(.*?)\n\};", contract_ts, re.S)
n_error_codes = (
    len(re.findall(r"^  [A-Z_]+: \{", error_meta_m.group(1), re.M))
    if error_meta_m else None)
if n_error_codes is None:
    errors.append("contract.ts: ERROR_META 표를 찾지 못함 (오류 코드 수 셀 수 없음)")

readme_doc_checks = [
    ("README.md", [
        "웹 검색·파일 읽기·웹 페이지 가져오기·SQLite 조회",
        "답변 저장·비교 편의(0.6.6)",
        f"첨부 확장자 {n_attach_exts}종",
        f"오류 코드 {n_error_codes}종",
    ]),
    ("README.ja.md", [
        "ウェブ検索・ファイル読み取り・ウェブページ取得・SQLite照会",
        "回答の保存・比較の利便性（0.6.6）",
        f"添付拡張子{n_attach_exts}種",
        f"エラーコード{n_error_codes}種",
    ]),
    ("README.zh-CN.md", [
        "网页搜索·文件读取·网页抓取·SQLite 查询",
        "回答保存·比较便利（0.6.6）",
        f"附件扩展名 {n_attach_exts} 种",
        f"错误代码 {n_error_codes} 种",
    ]),
    ("README.es.md", [
        "búsqueda web·lectura de archivos·obtención de páginas web·consulta SQLite",
        "Guardado de respuestas y comodidad de comparación (0.6.6)",
        f"{n_attach_exts} extensiones de adjunto",
        f"{n_error_codes} códigos de error",
    ]),
]
for readme_name, needles in readme_doc_checks:
    readme_path = app.parent / readme_name
    if not readme_path.exists():
        continue  # 파일 없음은 13번 수치 대조에서 이미 실패 처리
    readme_text = read(readme_path)
    if re.search(r"!\[[^\]]*\]\(app/screenshots/[^)]+\.png\)", readme_text):
        errors.append(
            f"{readme_name}: 캡처 PNG 임베드 잔존"
            " (공개본에는 PNG가 없어 깨진 이미지가 됨)")
    for needle in needles:
        if needle not in readme_text:
            errors.append(f"{readme_name}: 문서 정합 표기 없음 {needle!r}")


# 18. 하드닝 게이트 (RS)
# 18-1. capabilities/permissions 파일 집합·형식 고정
cap_dir = tauri / "capabilities"
cap_files = sorted(p.name for p in cap_dir.iterdir() if p.is_file())
if cap_files != ["default.json"]:
    errors.append(
        f"capabilities/: 파일 집합 {cap_files} != ['default.json']"
        " (추가 capability는 무검사 권한 확장이므로 금지, RS)")
perm_dir = tauri / "permissions"
perm_files = sorted(p.name for p in perm_dir.iterdir() if p.is_file())
if perm_files != ["pickzero.toml"]:
    errors.append(
        f"permissions/: 파일 집합 {perm_files} != ['pickzero.toml']"
        " (추가 permission 파일 금지, RS)")
if set(cap) != {"identifier", "description", "windows", "permissions"}:
    errors.append(f"capabilities/default.json: 키 집합 {sorted(cap)} 고정 위반 (RS)")
if cap.get("identifier") != "default":
    errors.append("capabilities/default.json: identifier != 'default' (RS)")
if cap_windows != ["main"]:
    errors.append(f"capabilities/default.json: windows {cap_windows} != ['main'] (RS)")
for entry in cap.get("permissions", []):
    if not isinstance(entry, str):
        errors.append(
            "capabilities/default.json: 객체형 권한 항목(scope) 금지"
            f" {entry!r} (RS)")
# 18-2. core 권한 허용목록 정확 일치 (개수만 세지 않는다)
if sorted(cap_core) != ["core:event:allow-listen", "core:event:allow-unlisten"]:
    errors.append(
        f"capabilities core 권한 {sorted(cap_core)} !="
        " [core:event:allow-listen, core:event:allow-unlisten] (RS)")
# 18-3. permissions TOML 엄격 문법: [[permission]] 블록마다
# identifier/description/commands.allow 3줄만. 숫자 identifier·공백
# 변형·scope **·[[set]]·commands.deny는 문법 밖이라 전부 실패한다.
perm_blocks = re.split(r"(?m)^\[\[permission\]\]\s*$", perm)
if len(perm_blocks) - 1 != len(handler_set):
    errors.append(
        f"permissions: [[permission]] 블록 {len(perm_blocks) - 1}개 !="
        f" 명령 {len(handler_set)}개 (RS)")
for block in perm_blocks[1:]:
    lines = [ln for ln in block.splitlines()
             if ln.strip() and not ln.strip().startswith("#")]
    if len(lines) != 3:
        errors.append(f"permissions: 블록 줄 수 {len(lines)} != 3: {lines!r} (RS)")
        continue
    if not re.fullmatch(r'identifier = "allow-[a-z-]+"', lines[0]):
        errors.append(f"permissions: identifier 문법 위반 {lines[0]!r} (RS)")
    if not re.fullmatch(r'description = "[^"]+"', lines[1]):
        errors.append(f"permissions: description 문법 위반 {lines[1]!r} (RS)")
    if not re.fullmatch(r'commands\.allow = \["[a-z_]+"\]', lines[2]):
        errors.append(f"permissions: commands.allow 문법 위반 {lines[2]!r} (RS)")
if "[[" in perm.replace("[[permission]]", ""):
    errors.append("permissions: [[set]] 등 추가 테이블 금지 (RS)")
if re.search(r"(?m)^\s*scope\b|\*\*", perm):
    errors.append("permissions: scope/와일드카드 금지 (RS)")
# 18-4. CSP 전문 고정 + 중복 지시어 + 낡은 해시 잔존
EXPECTED_CSP = (
    "default-src 'self'; script-src 'self' "
    "'sha256-hl6wfC3jlcIQI66qJVB5AP2Wa0Ok4vwhYGNonbDfN8s='; "
    "style-src 'self'; img-src 'self' data:; font-src 'self'; "
    "connect-src 'self' ipc: http://ipc.localhost; object-src 'none'; "
    "base-uri 'self'; form-action 'self'; frame-ancestors 'none'")
if csp != EXPECTED_CSP:
    errors.append(
        "tauri.conf.json CSP 전문이 고정값과 다름 (지시어 추가·삭제·"
        f"unsafe-eval·중복 지시어 우회 포함 금지, RS): {csp!r}")
_directive_names = [d.strip().split(" ")[0] for d in csp.split(";") if d.strip()]
if len(_directive_names) != len(set(_directive_names)):
    errors.append(f"CSP 중복 지시어 {_directive_names} (첫 지시어 우선 우회, RS)")
_csp_hashes = set(re.findall(r"'sha256-([A-Za-z0-9+/=]+)'", script_src))
_inline_hashes = {
    base64.b64encode(hashlib.sha256(b.encode("utf-8")).digest()).decode()
    for b in inline_scripts}
if _csp_hashes != _inline_hashes:
    errors.append(
        f"CSP script-src 해시 집합 {sorted(_csp_hashes)} != 인라인 스크립트"
        f" 해시 {sorted(_inline_hashes)} (낡은 해시 잔존 금지, RS)")
# 18-5. tauri.conf 핵심 키 고정
if set(tauri_conf) != {"$schema", "app", "build", "bundle",
                        "identifier", "productName", "version"}:
    errors.append(f"tauri.conf.json: 최상위 키 {sorted(tauri_conf)} 고정 위반 (RS)")
if tauri_conf.get("identifier") != "com.freeaihub.app":
    errors.append("tauri.conf.json: identifier != 'com.freeaihub.app' (RS)")
if tauri_conf.get("productName") != "PickZero":
    errors.append("tauri.conf.json: productName != 'PickZero' (RS)")
_app_conf = tauri_conf.get("app", {})
if set(_app_conf) != {"windows", "withGlobalTauri", "security"}:
    errors.append(f"tauri.conf.json app 키 {sorted(_app_conf)} 고정 위반 (RS)")
if _app_conf.get("withGlobalTauri") is not True:
    errors.append("tauri.conf.json: withGlobalTauri != true (RS)")
_security = _app_conf.get("security", {})
if set(_security) != {"csp"}:
    errors.append(
        f"tauri.conf.json app.security 키 {sorted(_security)} != ['csp']"
        " (dangerousDisableAssetCspModification·assetProtocol 추가 금지, RS)")
_windows = _app_conf.get("windows", [])
if len(_windows) != 1 or not isinstance(_windows[0], dict):
    errors.append("tauri.conf.json: 창은 정확히 1개여야 함 (RS)")
else:
    _w = _windows[0]
    if "url" in _w:
        errors.append("tauri.conf.json: 창 url 키 금지 (외부 URL 로드, RS)")
    if set(_w) != {"center", "height", "label", "minHeight", "minWidth",
                   "resizable", "title", "visible", "onNewWindow", "width"}:
        errors.append(f"tauri.conf.json: 창 키 {sorted(_w)} 고정 위반 (RS)")
    if _w.get("label") != "main" or _w.get("title") != "PickZero":
        errors.append("tauri.conf.json: 창 label/title 고정 위반 (RS)")
_build_conf = tauri_conf.get("build", {})
if set(_build_conf) != {"beforeBuildCommand", "frontendDist"}:
    errors.append(
        f"tauri.conf.json build 키 {sorted(_build_conf)} 고정 위반"
        " (devUrl 추가 금지, RS)")
if _build_conf.get("frontendDist") != "../dist":
    errors.append("tauri.conf.json: frontendDist != '../dist' (RS)")
if bundle.get("targets") != ["nsis"]:
    errors.append(f"tauri.conf.json: bundle.targets {bundle.get('targets')} != ['nsis'] (RS)")
_nsis = bundle.get("windows", {}).get("nsis", {})
if _nsis.get("installMode") != "currentUser":
    errors.append("tauri.conf.json: nsis.installMode != 'currentUser' (RS)")
if bundle.get("windows", {}).get("webviewInstallMode") != {"type": "embedBootstrapper"}:
    errors.append("tauri.conf.json: webviewInstallMode != embedBootstrapper (RS)")
EXPECTED_RESOURCES = {
    "licenses/Apache-2.0.txt": "licenses/Apache-2.0.txt",
    "licenses/LICENSE-MIT.txt": "licenses/LICENSE-MIT.txt",
    "licenses/THIRD_PARTY_NOTICES.md": "licenses/THIRD_PARTY_NOTICES.md",
    "licenses/MODEL_NOTICE.md": "licenses/MODEL_NOTICE.md",
    "licenses/ONNX_RUNTIME_MIT_LICENSE.txt": "licenses/ONNX_RUNTIME_MIT_LICENSE.txt",
    "resources/model/MODEL_LICENSE.txt": "licenses/GRANITE_MODEL_LICENSE.txt",
    "resources/model/model_quint8_avx2.onnx": "model/model_quint8_avx2.onnx",
    "resources/model/tokenizer.json": "model/tokenizer.json",
    "resources/model/prototype_embeddings.bin": "model/prototype_embeddings.bin",
    "resources/runtime/onnxruntime.dll": "onnxruntime.dll",
    "resources/runtime/concrt140.dll": "concrt140.dll",
    "resources/runtime/msvcp140.dll": "msvcp140.dll",
    "resources/runtime/msvcp140_1.dll": "msvcp140_1.dll",
    "resources/runtime/msvcp140_2.dll": "msvcp140_2.dll",
    "resources/runtime/msvcp140_atomic_wait.dll": "msvcp140_atomic_wait.dll",
    "resources/runtime/msvcp140_codecvt_ids.dll": "msvcp140_codecvt_ids.dll",
    "resources/runtime/vccorlib140.dll": "vccorlib140.dll",
    "resources/runtime/vcruntime140.dll": "vcruntime140.dll",
    "resources/runtime/vcruntime140_1.dll": "vcruntime140_1.dll",
    "resources/runtime/vcruntime140_threads.dll": "vcruntime140_threads.dll",
}
if bundle.get("resources") != EXPECTED_RESOURCES:
    errors.append(
        "tauri.conf.json: bundle.resources 동봉 목록이 고정값과 다름"
        " (경로 탈출·모델 제거·추가 동봉 금지, RS)")
if bundle.get("icon") != ["icons/32x32.png", "icons/128x128.png",
                           "icons/128x128@2x.png", "icons/icon.icns",
                           "icons/icon.ico"]:
    errors.append("tauri.conf.json: bundle.icon 고정 위반 (RS)")
# 18-6. 내비게이션 가드 배선 + opener 부재
for needle in ('tauri::plugin::Builder::<_, ()>::new("navigation-guard")',
               ".on_navigation(|_webview, url|",
               "navigation_allowed(url.scheme(), url.host_str(),"
               " url.port(), url.as_str())"):
    if needle not in lib:
        errors.append(f"lib.rs: 내비게이션 가드 배선 없음 {needle!r} (RS)")
cargo_toml = read(tauri / "Cargo.toml")
if "opener" in cargo_toml or "tauri_plugin_opener" in lib:
    errors.append("opener 플러그인 도입 금지 (RS)")
# 18-7. keep-all 강제: word-break 값은 keep-all이 원칙, 예외는
# .attach-item(break-all)·.answer-code(normal)뿐
css_text = read(app / "src" / "styles.css")
for sel, body in re.findall(r"([^{}]+)\{([^{}]*word-break\s*:[^{}]*)}", css_text):
    for value in re.findall(r"word-break\s*:\s*([a-z-]+)", body):
        sel = sel.strip().splitlines()[-1].strip()
        if value == "keep-all":
            continue
        if value == "break-all" and sel == ".attach-item":
            continue
        if value == "normal" and sel == ".answer-code":
            continue
        errors.append(
            f"styles.css: {sel} word-break:{value} 예외 위반"
            " (keep-all 강제, RS)")
if not re.search(r"(?m)^body,[^{]*\{[^}]*word-break:keep-all", css_text):
    errors.append("styles.css: body 계열 keep-all 기본 규칙 없음 (RS)")

print(f"등록 명령(lib.rs): {n_handler}개")
print(f"commands.rs 함수: {len(cmd_fns)}개, 인자 총 {sum(len(v) for v in cmd_fns.values())}개")
print(f"permissions: {len(perm_cmds)}개, capabilities allow-*: {len(cap_allow)}개 "
      f"(core 등 그 외 {len(cap_core)}개: {cap_core})")
print(f"프론트 invoke 호출 명령: {len(front_invoked)}종")
print(f"버전: {versions}")
print(f"제3자 고지 복사본: {len(notice_paths)}개 동일성·기준 버전 대조")
print(f"README 수치 대조: 제공자 {n_providers}·분야 {n_fields}"
      f"·권한 총 {n_perm_total}(명령 {n_perm_cmd}+이벤트 {n_perm_event}), README 4종")
for w in warnings:
    print(f"WARN: {w}")
if errors:
    for e in errors:
        print(f"FAIL: {e}")
    print(f"결과: FAIL ({len(errors)}건)")
    sys.exit(1)
print(f"CSP 인라인 스크립트 해시 대조: {len(inline_scripts)}건, onNewWindow=deny 대조")
print(f"CSP style-src 대조: {style_src!r}, 인라인 style 속성 {inline_style_count}건")
print(f"설치파일 번들 가드: publisher·licenseFile·beforeBuildCommand·installerHooks 대조, "
      f"README 문서 정합: 첨부 확장자 {n_attach_exts}종·오류 코드 {n_error_codes}종·캡처 임베드 0건")
print("결과: PASS (명령·권한·계약·프론트·버전·고지 복사본·dist 가드·README 수치·CSP 해시·style-src·설치파일 번들·README 문서 정합·하드닝 게이트 RS 일치)")
PYEOF
