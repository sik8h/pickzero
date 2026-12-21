# 기여 가이드 (Contributing)

PickZero에 기여해 주셔서 감사합니다. 버그 신고, 기능 제안, 문서 수정, 코드 기여 모두 환영합니다.

## 시작하기 전에

- 큰 변경(새 업체 추가, 분류기 구조 변경, IPC 계약 변경)은 코드를 쓰기 전에 이슈로 먼저 논의해 주세요.
- 보안 취약점은 공개 이슈가 아니라 [`SECURITY.md`](SECURITY.md)의 절차로 신고해 주세요.
- 이슈·PR 어디에도 실제 API 키, 결제 정보, 개인정보를 올리지 마세요. 로그를 첨부할 때는 키와 개인 식별 정보를 지워 주세요.

## 개발 환경

버전은 아래 값으로 고정돼 있습니다. 다른 버전에서는 빌드·검사 결과가 달라질 수 있습니다.

| 도구 | 요구 버전·조건 | 근거 |
|---|---|---|
| Rust | 1.100.1 (clippy·rustfmt 컴포넌트 포함) | `rust-toolchain.toml`, `app/src-tauri/Cargo.toml`의 `rust-version = "1.100"` |
| Node.js / npm | Node.js >=24 <25, npm >=10 (CI는 Node 24 사용) | `app/src/package.json`의 `engines` |
| Python 3 | 검사 스크립트 실행용. 아이콘 재생성 시 Pillow 추가 필요 | `app/scripts/`, `app/tools/generate_icon.py` |
| bash | 계약·자산 스크립트 실행용. Windows에서는 Git Bash 등 bash 환경 필요 | `app/tools/check_contract.sh`, `app/tools/fetch_embed_assets.sh` |
| tauri-cli | `=2.13.1` — Windows 설치파일 빌드(`cargo tauri build`)에만 필요, `cargo test`에는 불필요 | `app/src-tauri/Cargo.lock`의 tauri 2.13.1과 맞춤 |

Windows에서 앱을 빌드·실행할 때 추가로 필요한 것:

- **MSVC 빌드 도구**: Windows 네이티브 빌드에 필요합니다([Tauri 2 사전 요구사항](https://v2.tauri.app/start/prerequisites/)). Linux에서는 Rust 코어 시험만 되고 Windows 셸·NSIS 설치파일은 만들 수 없습니다(교차빌드는 [`app/README.md`](app/README.md) 참조).
- **WebView2 런타임**: 앱 실행에 필요합니다. 설치파일에는 WebView2 부트스트랩이 동봉돼 있어(`app/src-tauri/tauri.conf.json`의 `embedBootstrapper`), 런타임이 없는 PC에서는 설치 중 다운로드에 인터넷 연결이 필요합니다(완전 오프라인 설치가 아닙니다).
- **VC++ 런타임 DLL 10종**: onnxruntime 의존성으로 설치파일에 동봉되며, 시스템에 별도로 설치하는 것이 아니라 아래 자산 확보 스크립트(`--with-vc`)로 공식 패키지에서 받아 동봉합니다. 빌드용 MSVC 도구와는 별개입니다. 공식 `vc_redist` 동봉 배포도 재배포라 Visual Studio 라이선스 자격이 필요하며 대안이 아닙니다. 자격 보유는 미확인이라 확인 전까지 VC 런타임 포함 설치파일의 공개 배포는 보류합니다(상세는 `THIRD_PARTY_NOTICES.md` 3절).
- tauri-cli가 없으면 한 번 설치합니다: `cargo install tauri-cli --locked --version "=2.13.1"`

```bash
# 프론트 빌드 (의존성은 잠금 파일 그대로 설치하는 npm ci가 기준입니다.
# npm install은 의존성을 의도적으로 바꿀 때만 쓰고, 바뀐 package-lock.json을 함께 커밋하세요)
cd app/src
npm ci
npm run typecheck
npm run build        # 프로덕션 (모의 번들 제외)
npm run build:dev    # 개발/미리보기 (모의 번들 포함)

# Rust 코어 시험 (Linux에서도 가능. --locked로 Cargo.lock 그대로 빌드)
cd ../src-tauri
cargo test --locked
cargo clippy --locked --all-targets
```

- Windows 앱 빌드·교차빌드 절차는 [`app/README.md`](app/README.md)를 보세요.
- 자산 확보는 README 「소스에서 빌드」 1~3번을 따르세요(아이콘 재생성, 프론트 빌드, `bash app/tools/fetch_embed_assets.sh --with-vc` — `--with-vc` 필수, 빼면 FAIL). `prototype_embeddings.bin` 전제조건도 README 빌드 절을 확인하세요. 대용량 바이너리는 저장소에 커밋하지 마세요.
- **실제 API 키로 개발·시험하지 마세요.** 시험은 모의(mock) 모드와 단위시험으로 합니다. 실제 키 호출은 과금될 수 있습니다.

## 지켜야 할 규칙

1. **IPC 계약이 단일 기준입니다.** 명령을 추가·변경하면 `app/CONTRACT.md`, Rust 등록·권한 파일, 프론트 호출을 함께 맞추고 `bash app/tools/check_contract.sh`가 통과해야 합니다.
2. **과금 고지를 약화하지 마세요.** "무료 보장"처럼 읽히는 문구는 넣지 않습니다. 결제수단 등록 계정은 과금될 수 있다는 고지는 README·화면·매니페스트에서 유지해야 합니다.
3. **비용가드는 정확 일치 허용목록만 통과시킵니다.** 접두사·접미사 계열 규칙으로 허용 범위를 넓히지 마세요. 허용 모델을 추가할 때는 업체 공식 문서 근거(가격·한도·정책 확인일)를 PR에 적어 주세요.
4. **조건부 업체(Cerebras·custom)는 자동 전환 대상이 아닙니다.** 이 경계를 바꾸는 변경은 사전 논의가 필요합니다.
5. **분류기 정확도는 블라인드 홀드아웃으로만 판정합니다.** 측정 결과를 본 세트로 튜닝하면 그 세트는 개발셋으로 강등하고, 합격 판정은 새 홀드아웃으로 합니다. 절차와 기록은 `app/CLASSIFIER_FREEZE_HASHES.md`를 보세요.
6. **비밀값을 커밋하지 마세요.** 현재 이 저장소에는 gitleaks 같은 자동 비밀값 스캐너 설정이나 pre-commit 훅이 없습니다. `.gitignore`(`.env*`, `*.key`, `*.pem`, `*.p12`, `*.pfx` 등)는 실수를 줄여 줄 뿐 보장이 아니며, 이미 추적 중인 파일은 막지 못합니다. 커밋 전에 아래 수동 확인을 직접 하세요(탐지 보장은 없습니다).
   - `git status --short`와 `git diff --cached --stat`으로 커밋될 파일 목록을 확인합니다.
   - `git diff --cached`로 실제 변경 내용을 눈으로 확인합니다.
   - 보조로 `git diff --cached | grep -nE '(sk-[A-Za-z0-9]|ghp_|github_pat_|AKIA[0-9A-Z]{16}|BEGIN [A-Z ]*PRIVATE KEY)'` 같은 패턴 검사를 돌릴 수 있습니다(오탐·미탐 모두 가능).
   - 비밀값이 이미 커밋·공개됐다면 파일 삭제만으로 끝내지 말고, 먼저 해당 키를 폐기·재발급한 뒤 [`SECURITY.md`](SECURITY.md) 절차로 알려 주세요. 이력 삭제 여부는 관리자가 정합니다.
7. 화면 캡처를 문서에 쓸 때는 모의 미리보기인지 실화면인지 반드시 표기하세요(`app/screenshots/README.md`).

## PR 절차

1. 저장소를 포크하고 주제별 브랜치를 만듭니다.
2. 변경 범위를 작게 유지하고, 관련 없는 파일은 건드리지 않습니다.
3. 아래 검사를 통과시킵니다. 이 목록은 원본 트리의 CI 정의(`.github/workflows/ci.yml`) 주요 단계와 맞춘 것이며, CI에는 이 목록 외에 자산 스크립트 dry-run, 프론트 mjs 검사 14종(prod 12종+dev 2종), 검사 스크립트 음성 시험(`check_front_selftest.py`, 양성 3건·음성 36건·제외 규칙 2건), `cargo fmt --check`, Windows NSIS 빌드 단계가 더 있습니다(RS 정정: 1:1 아님). 계약·IPC 검사는 IPC를 건드리지 않아도 버전 표기·제3자 고지 동일성까지 검사하므로 항상 실행합니다. 문서만 바꾼 PR도 최소한 링크·명령 실재를 확인하고, 돌리지 못한 검사는 PR에 미확인으로 적어 주세요.
   - `bash app/tools/check_contract.sh`
   - `python3 app/scripts/check_ipc_types.py`
   - `python3 app/scripts/gen_ipc_types.py --check`
   - `bash -n app/tools/fetch_embed_assets.sh` 및 `bash app/tools/fetch_embed_assets.sh --dry-run` (다운로드 없음)
   - `npm ci`, `npm run typecheck`, `npm run build` (app/src)
   - `cargo test --locked` (app/src-tauri)
   - `cargo fmt --check` (app/src-tauri)
   - `cargo clippy --locked --all-targets` (app/src-tauri, 새 경고 추가 금지)
   - 프론트 mjs 검사 14종: prod 빌드 뒤 `node app/tools/check_*.mjs` 중 prod 12종, `npm run build:dev` 뒤 `check_sensitive_sync_ep2.mjs`·`check_settings_memory_du2.mjs`, 끝나면 `npm run build`로 prod dist 복원
   - Windows 설치파일을 만드는 변경이면 추가로 README 「소스에서 빌드」 순서(아이콘 재생성, `bash app/tools/fetch_embed_assets.sh --with-vc`, `cargo tauri build --bundles nsis`)까지 확인합니다.

   강제 수준을 정확히 적습니다. 공개본에는 `.github/workflows/ci.yml`이 포함되지 않아 공개본을 클론하는 것만으로는 CI가 실행되지 않습니다. 원본 트리에는 CI 정의가 있지만, 공개 저장소에서 CI·브랜치 보호·필수 검사가 실제로 강제되는지는 미확인입니다. 또 CI의 clippy 단계에는 `-D warnings`가 없어 기존 경고만으로는 CI가 실패하지 않습니다. "새 경고 추가 금지"는 자동 강제가 아니라 리뷰에서 확인하는 규칙입니다. 어느 경우든 PR 전에 위 검사를 로컬에서 직접 실행해 주세요.
4. PR 양식의 체크리스트를 채우고, 검증한 것과 확인하지 못한 것을 구분해 적어 주세요.
5. 리뷰에서 요청받은 수정은 같은 브랜치에 이어서 커밋합니다.

## 라이선스

- 기여물(코드·문서·번역·자산)은 프로젝트와 같은 [MIT 라이선스](LICENSE)로 배포됩니다(inbound = outbound). PR을 제출하면 기여물을 MIT로 배포하는 데 동의한 것으로 봅니다.
- 기여물의 저작권은 기여자에게 남습니다. `LICENSE`의 저작권·허가 고지는 복사본과 실질적 부분에 유지해야 합니다.
- 현재 이 프로젝트는 별도 CLA(기여자 라이선스 계약) 서명을 요구하지 않고, DCO `Signed-off-by` 서명도 요구하지 않습니다. 이 정책이 바뀌면 이 문서에 먼저 명시합니다.
- 본인이 권리를 가진 기여물만 제출해 주세요. 제3자 코드·자산·문서를 포함하면 출처와 라이선스를 PR에 적고, MIT와 양립하지 않거나 출처를 확인할 수 없는 것은 넣지 마세요. AI 도구로 생성한 부분도 출처·라이선스 확인 책임은 제출자에게 있습니다.
