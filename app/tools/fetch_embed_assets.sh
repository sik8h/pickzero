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
#     이 스크립트는 해시 검사만 한다.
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
    --dest) shift; DEST="${1:?--dest 뒤에 경로가 필요합니다}" ;;
    -h|--help) sed -n '2,32p' "$0"; exit 0 ;;
    *) echo "알 수 없는 옵션: $1" >&2; exit 2 ;;
  esac
  shift
done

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

download() { curl -fL --retry 3 --retry-delay 2 -o "$2" "$1"; }

extract_from_zip() { # zipURL zip안경로 목적지
  local tmpzip
  tmpzip="$(mktemp "${TMPDIR:-/tmp}/freeaihub-ort.XXXXXX.zip")"
  download "$1" "$tmpzip"
  if command -v unzip >/dev/null 2>&1; then
    unzip -p "$tmpzip" "$2" > "$3"
  else
    python3 - "$tmpzip" "$2" "$3" <<'PYEOF'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z, open(sys.argv[3], "wb") as f:
    f.write(z.read(sys.argv[2]))
PYEOF
  fi
  rm -f "$tmpzip"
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
  if [ "$state" = ok ] && [ "$FORCE" = 0 ]; then
    echo "OK(기존) $rel"; return
  fi
  if [ "$VERIFY_ONLY" = 1 ] || [ -z "$url" ]; then
    echo "FAIL $rel 상태=$state (기대 SHA-256 $want)" >&2
    [ -z "$url" ] && echo "  로컬 생성물입니다: cargo test --lib write_prototype_embeddings -- --ignored 로 재생성하세요." >&2
    FAIL=1; return
  fi
  mkdir -p "$(dirname "$path")"
  local part="$path.part"
  rm -f "$part"
  echo "받는 중 $rel ($size바이트) ..."
  case "$url" in
    zip:*) local rest="${url#zip:}"; extract_from_zip "${rest%%#*}" "${rest#*#}" "$part" ;;
    *) download "$url" "$part" ;;
  esac
  local got; got="$(sha256_of "$part")"
  if [ "$got" != "$want" ]; then
    echo "FAIL $rel SHA-256 불일치: 기대 $want, 실제 $got — 임시 파일 삭제" >&2
    rm -f "$part"; FAIL=1; return
  fi
  mv "$part" "$path"
  echo "OK(받음) $rel"
}

fetch_vc() {
  # Visual Studio 채널 매니페스트에서 CRT Redist vsix 주소를 찾아 추출.
  # 미실행 검증 경로다.
  local channel="https://aka.ms/vs/17/release/channel"
  local pkg="Microsoft.VC.14.44.17.14.CRT.Redist.X64.base"
  if [ "$DRY_RUN" = 1 ]; then
    echo "[dry-run] VC 런타임 10종 — $channel 에서 $pkg 패키지를 찾아 추출 예정 (미실행 검증)"
    return
  fi
  echo "VC 런타임 확보 시도: $pkg (미실행 검증 경로)" >&2
  local tmpdir vsix_url
  tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/freeaihub-vc.XXXXXX")"
  download "$channel" "$tmpdir/channel.json"
  vsix_url="$(python3 - "$tmpdir/channel.json" "$pkg" <<'PYEOF'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
for item in data.get("channelItems", []):
    for p in item.get("packages", []):
        if p.get("id") == sys.argv[2]:
            for payload in p.get("payloads", []):
                print(payload["url"]); raise SystemExit
raise SystemExit("패키지를 찾지 못함: " + sys.argv[2])
PYEOF
)"
  download "$vsix_url" "$tmpdir/crt.vsix"
  mkdir -p "$DEST/runtime"
  python3 - "$tmpdir/crt.vsix" "$DEST/runtime" <<'PYEOF'
import sys, zipfile
from pathlib import Path
prefix = "Contents/VC/Redist/MSVC/14.44.35112/x64/Microsoft.VC143.CRT/"
dest = Path(sys.argv[2])
with zipfile.ZipFile(sys.argv[1]) as z:
    names = [n for n in z.namelist() if n.startswith(prefix) and n.endswith(".dll")]
    if not names:
        raise SystemExit("vsix 안에서 CRT DLL을 찾지 못함")
    for n in names:
        (dest / Path(n).name).write_bytes(z.read(n))
        print("추출", Path(n).name)
PYEOF
  rm -rf "$tmpdir"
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
    fetch_vc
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
