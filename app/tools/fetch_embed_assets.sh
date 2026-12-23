#!/usr/bin/env bash
# 분류 3층 자산 확보 (0.6.0 레인 E: 실제 다운로드+SHA-256 검사 형태).
#
# 자산과 출처:
#   - 임베딩 모델·토크나이저·라이선스: ibm-granite/granite-embedding-97m-
#     multilingual-r2 (Apache-2.0), Hugging Face 공식 저장소 원본 그대로.
#   - onnxruntime.dll: Microsoft ONNX Runtime 1.31.0 win-x64 공식 릴리스
#     zip에서 lib/onnxruntime.dll만 추출 (MIT).
#   - prototype_embeddings.bin: 다운로드 대상 아님. 프로토타입 문장으로
#     로컬 생성한다(cargo test --lib write_prototype_embeddings -- --ignored).
#     이 스크립트는 파일이 있으면 해시를 검사하고, 없으면 건너뛴다
#     (공개본 빌드는 app/src-tauri/tauri.public.conf.json 으로 뺀다).
#   - VC++ 런타임 DLL 10종: 기본은 해시 검사만. --with-vc를 주면 Visual
#     Studio 채널 매니페스트에서 공식 CRT Redist 패키지(vsix)를 받아
#     추출을 시도한다(미실행 검증 — 실패하면 수동 확보로 돌아간다).
#     재배포 조건은 design/현재구조.md "라이선스" 절 참조.
#   - resources/runtime/libonnxruntime.so는 Linux 개발·시험용 공식
#     1.31.0 라이브러리이며 Windows 번들에 포함되지 않아 대상이 아니다.
#
# 사용법:
#   bash app/tools/fetch_embed_assets.sh [--dry-run] [--verify-only]
#                                        [--with-vc] [--force] [--dest DIR]
#   --dry-run     네트워크·쓰기 없이 계획과 기존 파일 해시 상태만 출력
#   --verify-only 다운로드 없이 기존 파일 해시만 검사 (없으면 실패)
#   --with-vc     VC 런타임 DLL도 공식 패키지에서 받기 시도
#   --force       해시가 맞아도 다시 받기
#   --dest DIR    resources 폴더 위치 (기본: app/src-tauri/resources)
#
# 동작: 이미 있고 해시가 맞으면 건너뛴다. 받을 때는 임시 파일(.part)에
# 받고 SHA-256이 고정값과 같을 때만 제자리로 옮긴다. 해시가 다르면
# 임시 파일을 지우고 실패로 끝난다(손상본을 남기지 않는다).
# 의존성: bash, curl, sha256sum(또는 shasum), unzip(또는 python3).
set -euo pipefail

DRY_RUN=0; VERIFY_ONLY=0; WITH_VC=0; FORCE=0; DEST=""
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY_RUN=1 ;;
    --verify-only) VERIFY_ONLY=1 ;;
    --with-vc) WITH_VC=1 ;;
    --force) FORCE=1 ;;
    --dest)
      shift
      # 다음 옵션을 경로로 삼키지 않는다(경로가 --로 시작하면 ./ 를 붙일 것).
      if [ $# -eq 0 ] || [ -z "$1" ]; then
        echo "--dest 뒤에 경로가 필요합니다" >&2; exit 2
      fi
      case "$1" in
        --*) echo "--dest 뒤에 경로가 필요합니다 (받은 값: $1)" >&2; exit 2 ;;
      esac
      DEST="$1" ;;
    -h|--help) sed -n '2,32p' "$0"; exit 0 ;;
    *) echo "알 수 없는 옵션: $1" >&2; exit 2 ;;
  esac
  shift
done
# --dry-run은 상태와 무관하게 0으로 끝나므로 --verify-only와 겹치면
# 검사 실패가 성공으로 오인된다. 조합 자체를 거부한다.
if [ "$DRY_RUN" = 1 ] && [ "$VERIFY_ONLY" = 1 ]; then
  echo "--dry-run과 --verify-only는 함께 쓸 수 없습니다" >&2; exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[ -n "$DEST" ] || DEST="$SCRIPT_DIR/../src-tauri/resources"

HF_BASE="https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2/resolve/main"
ORT_ZIP_URL="https://github.com/microsoft/onnxruntime/releases/download/v1.31.0/onnxruntime-win-x64-1.31.0.zip"
# zip 자체 해시는 미확인이라 고정하지 않는다. 추출한 dll 해시로 검증한다.

# 형식: 상대경로|URL(빈칸=다운로드 없음)|SHA-256|바이트수
ASSETS=(
  "model/model_quint8_avx2.onnx|$HF_BASE/onnx/model_quint8_avx2.onnx|a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e|98247878"
  "model/tokenizer.json|$HF_BASE/tokenizer.json|4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f|25301672"
  "model/MODEL_LICENSE.txt|$HF_BASE/LICENSE|cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30|11358"
  "runtime/onnxruntime.dll|zip:$ORT_ZIP_URL#onnxruntime-win-x64-1.31.0/lib/onnxruntime.dll|0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c|17253176"
  # 로컬 생성물. 프로토타입 762문장+선형 프로브 기준(0.6.1 이후, MODEL_NOTICE 실측 대조). 문장을 고치면 재생성 뒤
  # 이 해시·크기와 licenses/MODEL_NOTICE.md를 함께 갱신할 것.
  "model/prototype_embeddings.bin||4c49261f8b86f4d68fb02b6449dca3be836edc91c973135e8260289f4deabb55|1207432"
)

# VC++ CRT Redist x64 14.44.35112 DLL 10종 (해시 검사 대상).
# 형식: 상대경로|SHA-256|바이트수
VC_ASSETS=(
  "runtime/concrt140.dll|2405355f0a58067b258f8df33c327e3a3d716eaac5a3a5aebb757842d85bd376|324208"
  "runtime/msvcp140.dll|0f885b509a685d2bbfa652fed26b5fb31d88fbdab0a978c641d1c7b8aa460aa9|557728"
  "runtime/msvcp140_1.dll|bfad5aef4c63a669e3c140655cdfdf395b6c979b400a447bd5dcb65ed8826c3d|35952"
  "runtime/msvcp140_2.dll|3ea06f0ee098b4823cb79599df3780e7f23cce52c19aac31d2a0d47efe33a5e9|280200"
  "runtime/msvcp140_atomic_wait.dll|640b2aefced484d0368eea5bdd06addd0658a3a70a49256e560d6923b404a479|50304"
  "runtime/msvcp140_codecvt_ids.dll|f2069a52880ec885ee7f0511186100eb7fada0411a2b4948fafea7735b878a18|31872"
  "runtime/vccorlib140.dll|19839407c3fdbc824e5bce189bf68ddf8097f12ec28b757797ffa0415c144ddd|352384"
  "runtime/vcruntime140.dll|d5e4d9a3e835fa679450145d6a7d94e36573a509317111904d9b3712c30d9066|124544"
  "runtime/vcruntime140_1.dll|1f2d41c4aa5db0bc33ebf7b66d72943a817d7ce6cbe880502a9403823633093f|49792"
  "runtime/vcruntime140_threads.dll|219915cf20822f34d5e7c1fdd4e21ae7f3396881096c51036225fb8f84b47afa|38528"
)

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

file_state() { # 경로 기대해시 -> ok/missing/mismatch
  [ -f "$1" ] || { echo missing; return; }
  [ "$(sha256_of "$1")" = "$2" ] && echo ok || echo mismatch
}

# https만 허용한다. 리다이렉트로 http·file 등으로 떨어지는 것도 막는다
# (채널 매니페스트가 알려 주는 vsix 주소처럼 외부 입력 URL도 이 경로를 탄다).
# 크기 상한(--max-filesize)과 전체 시간 상한(--max-time)을 반드시 건다:
# 상한이 없으면 잘못된·악의적인 응답이 디스크를 채우거나 영원히 매달린다.
# 사용법: download URL 목적지 최대바이트 최대초
download() {
  curl -fL --proto '=https' --proto-redir '=https' \
    --connect-timeout 30 --max-time "$4" --max-filesize "$3" \
    --retry 3 --retry-delay 2 -o "$2" "$1"
}

extract_from_zip() { # zipURL zip안경로 목적지 기대바이트 — 실패 시 임시 zip을 지우고 1 반환
  local tmpzip rc=0
  tmpzip="$(mktemp "${TMPDIR:-/tmp}/pickzero-ort.XXXXXX.zip")" || return 1
  # zip 자체 상한 128MiB(실제 릴리스 zip보다 넉넉히), 시간 상한 900초.
  if ! download "$1" "$tmpzip" 134217728 900; then
    rm -f "$tmpzip"; return 1
  fi
  if command -v unzip >/dev/null 2>&1; then
    # unzip 경로도 기대 크기+1에서 잘라 상한을 강제한다(넘치면 해시에서 실패).
    unzip -p "$tmpzip" "$2" | head -c "$(( $4 + 1 ))" > "$3" || rc=1
  else
    python3 - "$tmpzip" "$2" "$3" "$4" <<'PYEOF' || rc=1
import sys, zipfile
# 압축 해제 폭탄 방지: 기대 크기+1까지만 읽고 넘으면 실패로 끝낸다.
limit = int(sys.argv[4])
with zipfile.ZipFile(sys.argv[1]) as z, z.open(sys.argv[2]) as src:
    data = src.read(limit + 1)
if len(data) > limit:
    raise SystemExit("zip 안 파일이 기대 크기보다 큼")
with open(sys.argv[3], "wb") as f:
    f.write(data)
PYEOF
  fi
  rm -f "$tmpzip"
  return "$rc"
}

FAIL=0
fetch_one() { # 상대경로 URL 해시 크기
  local rel="$1" url="$2" want="$3" size="$4"
  local path="$DEST/$rel" state
  state="$(file_state "$path" "$want")"
  if [ "$DRY_RUN" = 1 ]; then
    if [ -z "$url" ]; then
      echo "[dry-run] $rel ($size바이트) 상태=$state — 로컬 생성물, 다운로드 없음"
    elif [ "$state" = ok ] && [ "$FORCE" = 0 ]; then
      echo "[dry-run] $rel ($size바이트) 상태=ok — 건너뜀"
    else
      echo "[dry-run] $rel ($size바이트) 상태=$state — 받을 예정: $url"
    fi
    return
  fi
  # --verify-only에서는 --force가 있어도 해시가 맞으면 통과다
  # (검사 전용 실행이 정상 파일을 FAIL로 보고하면 안 된다).
  if [ "$state" = ok ] && { [ "$FORCE" = 0 ] || [ "$VERIFY_ONLY" = 1 ]; }; then
    echo "OK(기존) $rel"; return
  fi
  if [ "$state" = missing ] && [ -z "$url" ]; then
    echo "없음 $rel — 공개본은 cargo tauri build 에 --config src-tauri/tauri.public.conf.json 을 붙여 빼고 빌드합니다."
    return
  fi
  if [ "$VERIFY_ONLY" = 1 ] || [ -z "$url" ]; then
    echo "FAIL $rel 상태=$state (기대 SHA-256 $want)" >&2
    [ -z "$url" ] && echo "  로컬 생성물입니다. 원본 파일이 없으면 이 파일을 지우고 --config src-tauri/tauri.public.conf.json 으로 빌드하세요." >&2
    FAIL=1; return
  fi
  mkdir -p "$(dirname "$path")"
  # 고정 .part 이름은 동시 실행끼리 서로 덮고, 실패 시 부분 파일이 남는다.
  # 같은 폴더에 고유 임시 파일을 만들고 어떤 실패에서도 지운다.
  local part
  part="$(mktemp "$(dirname "$path")/.pickzero-part.XXXXXX")" || { FAIL=1; return; }
  echo "받는 중 $rel ($size바이트) ..."
  local fetched=1
  case "$url" in
    zip:*) local rest="${url#zip:}"
      extract_from_zip "${rest%%#*}" "${rest#*#}" "$part" "$size" || fetched=0 ;;
    # 자산은 기대 바이트수를 정확히 아니 그 크기를 상한으로, 시간은 1800초.
    *) download "$url" "$part" "$size" 1800 || fetched=0 ;;
  esac
  if [ "$fetched" = 0 ]; then
    echo "FAIL $rel 다운로드·추출 실패 — 임시 파일 삭제, 다음 자산 계속" >&2
    rm -f "$part"; FAIL=1; return
  fi
  local got; got="$(sha256_of "$part")"
  if [ "$got" != "$want" ]; then
    echo "FAIL $rel SHA-256 불일치: 기대 $want, 실제 $got — 임시 파일 삭제" >&2
    rm -f "$part"; FAIL=1; return
  fi
  chmod 644 "$part"
  mv "$part" "$path"
  echo "OK(받음) $rel"
}

fetch_vc() {
  # Visual Studio 채널 매니페스트에서 CRT Redist vsix 주소를 찾아 추출.
  # 미실행 검증 경로다. 실패해도 set -e로 즉사하지 않고 1을 반환하며,
  # 임시 폴더를 지우고, 검증 전에는 DEST의 기존 DLL을 건드리지 않는다.
  local channel="https://aka.ms/vs/17/release/channel"
  local pkg="Microsoft.VC.14.44.17.14.CRT.Redist.X64.base"
  if [ "$DRY_RUN" = 1 ]; then
    echo "[dry-run] VC 런타임 10종 — $channel 에서 $pkg 패키지를 찾아 추출 예정 (미실행 검증)"
    return 0
  fi
  echo "VC 런타임 확보 시도: $pkg (미실행 검증 경로)" >&2
  local tmpdir manifest_url vsix_url
  tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/pickzero-vc.XXXXXX")" || return 1
  if ! download "$channel" "$tmpdir/channel.json" 16777216 120; then
    echo "FAIL VC 채널 매니페스트 다운로드 실패" >&2
    rm -rf "$tmpdir"; return 1
  fi
  # 채널 매니페스트에는 패키지 목록이 없고, 패키지 목록(vsman)의 주소만 있다.
  if ! manifest_url="$(python3 - "$tmpdir/channel.json" <<'PYEOF'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8-sig"))
for item in data.get("channelItems", []):
    if item.get("id") == "Microsoft.VisualStudio.Manifests.VisualStudio":
        for payload in item.get("payloads", []):
            url = payload.get("url", "")
            if not url.startswith("https://"):
                raise SystemExit("패키지 목록 주소가 https가 아님: " + url)
            sys.stdout.write(url); raise SystemExit
raise SystemExit("채널 매니페스트에서 패키지 목록 주소를 찾지 못함")
PYEOF
)"; then
    echo "FAIL VC 패키지 목록 주소를 찾지 못함" >&2
    rm -rf "$tmpdir"; return 1
  fi
  if ! download "$manifest_url" "$tmpdir/packages.json" 134217728 600; then
    echo "FAIL VC 패키지 목록 다운로드 실패" >&2
    rm -rf "$tmpdir"; return 1
  fi
  if ! vsix_url="$(python3 - "$tmpdir/packages.json" "$pkg" <<'PYEOF'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8-sig"))
for p in data.get("packages", []):
    if p.get("id") == sys.argv[2]:
        for payload in p.get("payloads", []):
            url = payload.get("url", "")
            if not url.startswith("https://"):
                raise SystemExit("vsix 주소가 https가 아님: " + url)
            sys.stdout.write(url); raise SystemExit
raise SystemExit("패키지를 찾지 못함: " + sys.argv[2])
PYEOF
)"; then
    echo "FAIL VC 패키지 주소를 찾지 못함" >&2
    rm -rf "$tmpdir"; return 1
  fi
  if ! download "$vsix_url" "$tmpdir/crt.vsix" 67108864 900; then
    echo "FAIL VC vsix 다운로드 실패" >&2
    rm -rf "$tmpdir"; return 1
  fi
  # 스테이징에 먼저 풀고 10종 해시가 전부 맞을 때만 제자리로 옮긴다.
  # (검증 전 직접 쓰면 손상본이 정상 DLL을 덮고, 목록 밖 DLL도 설치된다.)
  mkdir -p "$tmpdir/stage"
  if ! python3 - "$tmpdir/crt.vsix" "$tmpdir/stage" <<'PYEOF'
import shutil, sys, zipfile
from pathlib import Path
prefix = "Contents/VC/Redist/MSVC/14.44.35112/x64/Microsoft.VC143.CRT/"
dest = Path(sys.argv[2])
with zipfile.ZipFile(sys.argv[1]) as z:
    names = [n for n in z.namelist() if n.startswith(prefix) and n.endswith(".dll")]
    if not names:
        raise SystemExit("vsix 안에서 CRT DLL을 찾지 못함")
    for n in names:
        # 파일명만 쓴다(zip 안 경로 이탈 차단). 중복 이름은 뒤엣것이 덮지만
        # 아래 해시 검증에서 걸린다.
        # DLL 1개 상한 4MiB(실제 최대 약 0.56MB). 넘으면 추출 실패.
        with z.open(n) as src:
            data = src.read(4194305)
        if len(data) > 4194304:
            raise SystemExit("vsix 안 DLL이 상한보다 큼: " + n)
        with open(dest / Path(n).name, "wb") as f:
            f.write(data)
        print("추출(스테이징)", Path(n).name)
PYEOF
  then
    echo "FAIL VC vsix 추출 실패" >&2
    rm -rf "$tmpdir"; return 1
  fi
  local entry rel want size state bad=0
  for entry in "${VC_ASSETS[@]}"; do
    IFS='|' read -r rel want size <<<"$entry"
    state="$(file_state "$tmpdir/stage/$(basename "$rel")" "$want")"
    if [ "$state" != ok ]; then
      echo "FAIL $rel 스테이징 상태=$state (기대 SHA-256 $want) — 기존 파일 무변경" >&2
      bad=1
    fi
  done
  if [ "$bad" = 1 ]; then
    rm -rf "$tmpdir"; return 1
  fi
  mkdir -p "$DEST/runtime"
  for entry in "${VC_ASSETS[@]}"; do
    IFS='|' read -r rel want size <<<"$entry"
    chmod 644 "$tmpdir/stage/$(basename "$rel")"
    mv "$tmpdir/stage/$(basename "$rel")" "$DEST/$rel"
  done
  rm -rf "$tmpdir"
  return 0
}
echo "대상 폴더: $DEST"
for entry in "${ASSETS[@]}"; do
  IFS='|' read -r rel url want size <<<"$entry"
  fetch_one "$rel" "$url" "$want" "$size"
done

vc_missing=0
for entry in "${VC_ASSETS[@]}"; do
  IFS='|' read -r rel want size <<<"$entry"
  state="$(file_state "$DEST/$rel" "$want")"
  if [ "$DRY_RUN" = 1 ]; then
    echo "[dry-run] $rel ($size바이트) 상태=$state — 해시 검사만 (받으려면 --with-vc)"
  elif [ "$state" = ok ]; then
    echo "OK(기존) $rel"
  else
    echo "부족 $rel 상태=$state" >&2; vc_missing=1
  fi
done
if [ "$vc_missing" = 1 ]; then
  if [ "$WITH_VC" = 1 ] && [ "$VERIFY_ONLY" = 0 ]; then
    fetch_vc || FAIL=1
    for entry in "${VC_ASSETS[@]}"; do
      IFS='|' read -r rel want size <<<"$entry"
      state="$(file_state "$DEST/$rel" "$want")"
      if [ "$state" != ok ]; then
        echo "FAIL $rel 상태=$state (기대 SHA-256 $want)" >&2; FAIL=1
      else
        echo "OK(받음) $rel"
      fi
    done
  else
    echo "FAIL VC 런타임 DLL 부족 — --with-vc로 공식 패키지에서 받거나 수동 확보하세요." >&2
    FAIL=1
  fi
fi
[ "$DRY_RUN" = 1 ] && [ "$WITH_VC" = 1 ] && fetch_vc

if [ "$FAIL" != 0 ]; then echo "결과: FAIL" >&2; exit 1; fi
echo "결과: OK"
