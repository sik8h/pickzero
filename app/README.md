# PickZero 본편 (Tauri 2 + TypeScript)

> 이름 변경(0.6.4, 2026-12-18): 기존 freeaihub.org 서비스와 충돌해 제품명을 FreeAIHub에서 PickZero로 바꿨습니다. 호환성을 위해 내부 식별자는 유지합니다: Tauri identifier `com.freeaihub.app`, keyring 서비스명 `FreeAIHub`, DB 파일명 `freeaihub.db`, 환경변수 `FREEAIHUB_*`, 빌드 cfg `freeaihub_*`, localStorage 키 `freeaihub.developer_mode`, 스키마 `$id`(`freeaihub.local`). 바꾸면 기존 사용자 키·데이터가 유실될 수 있습니다.

무료 등급·체험·로컬을 포함한 AI 업체 11곳(조건부 2곳 Cerebras·custom은 무료 보장 없음, Cerebras는 결제수단 등록 필요, Ollama 로컬은 키 없음)을 한 프로그램에서 쓰는 Windows 앱. 정확 일치 허용목록 모델만 통과시키지만(패턴형 예외: Ollama 로컬 설치 모델 일반·OpenRouter `:free` 표기 모델·custom은 검증된 무료 모델명 합집합만) 결제수단 등록 계정은 한도 초과·정책 변경 시 과금될 수 있으며, 프로그램은 계정 결제 상태를 알 수 없습니다. IPC 계약은 `CONTRACT.md`가 단일 기준입니다.
프론트는 `window.__TAURI__.core.invoke`로 계약 명령 34개를 호출한다 (`withGlobalTauri: true`).

## 구조

- `src/` — TypeScript 프론트. 빌드 결과는 `dist/`로 나간다.
- `dist/` — 프론트 빌드 산출물. `src-tauri/tauri.conf.json`의 `frontendDist: ../dist`가 여기를 가리킨다. 소스가 아니라 빌드 산출물이므로, 이 트리(공개본 포함)에 사본이 들어 있어도 빌드 전에 `npm run build`로 다시 만들어야 하며 사본을 최신으로 믿으면 안 된다.
- `src-tauri/` — Rust 백엔드. `tauri.conf.json`(productName `PickZero`, identifier `com.freeaihub.app`, 창 1100x760·최소 720x520, 번들 NSIS), `capabilities/default.json`(계약 명령 34개 `allow-*` + `core:event` listen/unlisten 2종 = 권한 총 36개만, `core:default` 미사용), `permissions/pickzero.toml`(계약 명령 34개 전부 `allow-*`), `icons/`(자체 제작 아이콘, `tools/generate_icon.py`로 재생성, MIT).

## 빌드법 (이 VM, Linux → Windows 교차빌드)

스파이크 실측 근거: `../design/08_러스트스파이크_실측.md` (Tauri 2 + NSIS 교차빌드 PASS).

### 1. 프론트 빌드 (먼저, `dist/` 생성)

```bash
cd app/src
npm ci        # 처음 한 번 (잠금 파일 그대로 설치. 의존성을 바꿀 때만 npm install)
npm run build # 프로덕션: tsc + 복사 → ../dist/ (mock.js·소스맵 제외, 설치파일용)
npm run build:dev # 개발/미리보기: mock.js·소스맵 포함 dist (브라우저 미리보기·캡처용)
```

`dist/`가 없으면 Tauri 빌드가 실패한다. `cargo tauri build`의 `beforeBuildCommand`(`npm --prefix src run build`)는 의존성을 설치하지 않으므로, 위 `npm ci`를 먼저 끝내 `app/src/node_modules`를 준비해야 한다. 준비가 없으면 그 단계에서 빌드가 실패한다. 프론트를 고칠 때마다 다시 빌드한다.
설치파일을 만들 때는 반드시 `npm run build`(프로덕션)로 만든 `dist/`를 쓴다.
두 명령 모두 `dist/`를 먼저 비우고 다시 만들므로, 개발 빌드 뒤 프로덕션 빌드를
돌리면 모의 파일이 남지 않는다. 프로덕션 빌드는 `mock.js`가 남아 있으면 실패한다.

### 2. 환경 변수 (TMPDIR 필수)

```bash
# (이 저장소 밖 로컬 도구 경로를 쓰는 환경이면 각자 경로로 교체)
export PATH="$CARGO_HOME/bin:$PATH"
mkdir -p "$TMPDIR"
```

**`TMPDIR` 지정은 필수다.** 이 VM의 `/tmp`는 512MB tmpfs라 지정하지 않으면 `No space left on device`로 실패한다(스파이크 실측).
Rust 도구(rustc/cargo/cargo-xwin/tauri-cli)가 PATH에 있어야 한다.

### 3. 교차빌드 (Windows exe + NSIS 설치파일)

```bash
cd app
rustup target add x86_64-pc-windows-msvc   # 처음 한 번
cargo tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --bundles nsis
```

- 산출물: `src-tauri/target/x86_64-pc-windows-msvc/release/` 아래 exe와 `bundle/nsis/` 아래 `PickZero_<버전>_x64-setup.exe`.
- `llvm-rc` 패닉(`NotAttempted("llvm-rc")`)이 나면 `llvm-rc-23`을 `<로컬 도구 경로>/rust/cargo/bin/llvm-rc`로 심볼릭 링크한다(스파이크에서 해결한 방법, 이미 링크돼 있으면 생략).
- 첫 빌드는 MSVC CRT 다운로드 등으로 수 분 걸리고, 캐시 후 재빌드는 약 1분(스파이크 실측, 본편은 미측정).
- 설치파일은 미서명이다. Windows에서 SmartScreen 경고가 예상되며, 서명 경로는 배포 전에 별도로 정해야 한다.
- **자동업데이트·서명**: 빈 updater 설정은 0.6.0에서 제거했다(업데이터 플러그인 없음). **실배포·업데이트 서버 연결·서명키 생성은 금지**이며, 도입할 때만 서명키·배포 주소와 함께 다시 넣는다.

## 업데이트·되돌리기·제거와 데이터 백업

- **업데이트**: 자동업데이트는 아직 없습니다. 새 버전은 설치파일을 다시 실행해 덮어 설치하며, 기록·설정은 데이터 폴더의 `freeaihub.db`에 그대로 남습니다. 키 원문은 Windows 자격 증명 관리자(keyring 서비스명 `FreeAIHub`)에 있어 설치·제거와 별개로 관리됩니다.
- **DB 버전·백업 위치**: 데이터베이스 형식 버전은 현재 **v5**입니다. 새 버전 앱이 형식을 올릴 때는 같은 데이터 폴더에 `freeaihub.db.bak-<이전버전>` 백업을 먼저 남기고(새 백업을 만든 직후에만 방금 만든 것과 버전이 가장 큰 기존 백업 1개를 합쳐 최대 2개까지 남기도록 정리하므로, 그 밖의 시점·패턴 밖 파일·정리 실패 시에는 2개보다 많이 남을 수 있습니다), 백업에 실패하면 형식을 올리지 않고 시작을 중단합니다. 백업은 기록 본문(본문 저장을 켠 경우)을 포함할 수 있는 DB 복사본입니다.
- **누적 자체 상한 주의**: Cerebras 누적 자체 상한(200만 토큰)의 누적 합계는 이 PC에 보관된 사용 기록 기준이라 데이터베이스 삭제·빈 데이터베이스 복원·다른 PC 사용·400일 지난 기록 자동 정리 뒤에는 줄어들거나 초기화될 수 있습니다. 실제 체험 크레딧 잔액은 업체 화면에서 직접 확인해 주세요.
- **이전 버전으로 되돌리기 주의**: 이전 버전 앱은 더 새 형식(v5보다 새 버전)의 DB를 열지 않고 거부하며 데이터를 바꾸지 않습니다. 되돌리려면 앱을 모두 종료한 뒤 현재 `freeaihub.db`와 `freeaihub.db-wal`·`freeaihub.db-shm`을 따로 복사해 보관하고, `freeaihub.db-wal`·`freeaihub.db-shm`을 지운 다음 백업 파일(`freeaihub.db.bak-*`)을 `freeaihub.db`로 교체해야 하며, 그 사이 쌓인 기록은 사라집니다. wal/shm을 남긴 채 교체하면 옛 WAL이 교체된 파일에 적용돼 다시 손상될 수 있습니다.
- **제거**: 프로그램을 제거해도 데이터 폴더와 자격 증명 관리자의 키는 자동으로 지워지지 않을 수 있습니다. 완전히 지우려면 제거 뒤 데이터 폴더(`freeaihub.db`와 `freeaihub.db.bak-*` 백업 포함)와 Windows 자격 증명 관리자의 `FreeAIHub` 항목을 직접 삭제하세요. 앱 안의 기록 전부삭제는 백업 파일까지 지우지 않으므로, 백업에 남은 옛 기록까지 지우려면 백업 파일을 직접 삭제해야 합니다. 제거 마지막 단계에 뜨는 잔류 데이터 안내창은 영어 전용이며 한국어 번역이 없습니다(업데이트·무인 제거 시에는 표시 생략). 안내창은 고지만 하고 아무것도 삭제하지 않습니다.

## 모의 모드 (mock)

- 계약: `settings_get`/`settings_set`의 `mock_mode`, `app_get_info`의 `mock` 필드로 상태를 확인한다.
- 개발자 모드 UI 게이트(0.6.0 독립검토 수정, AU2 강등 명시): `mock_mode` 설정은 개발자 모드가 꺼져 있으면 거부되고(`DEVELOPER_MODE_REQUIRED`), 개발자 모드를 끄면 모의 모드도 함께 꺼진다. `eval_run`·`mcp_list`·`mcp_set_allowed`·`routing_stats`도 개발자 모드 전용이다. 다만 개발자 모드 자체를 같은 설정 IPC로 켤 수 있어 자기승인이 가능하므로, 이 게이트는 보안 경계가 아니라 실수·오조작 방지용 표시 게이트다. `FREEAIHUB_MOCK=1` 환경변수도 릴리스 빌드에서는 개발자 모드가 꺼져 있으면 무효다(0.6.2 보안 감사 L1, 개발 빌드만 단독 허용).
- 모의 번들 동봉 분리(0.6.2): 프로덕션 빌드(`npm run build`)는 `mock.js`와 소스맵 전부를 `dist/`에서 제외하므로 설치파일에 모의 코드·모의 데이터가 들어가지 않는다. `main.ts` 소스에는 미리보기용 동적 import(`import("./mock.js")`)가 있지만, 프로덕션 빌드(`build.mjs`)가 그 참조 자체를 거부 Promise로 치환하고 `mock.js` 참조가 하나라도 남으면 빌드를 실패시키므로, 프로덕션 `dist/`와 설치본에는 동적 import 경로도 모의 코드도 남지 않는다. 브라우저 미리보기·캡처처럼 Tauri 없이 모의 백엔드가 필요하면 `npm run build:dev`로 `mock.js` 포함 `dist/`를 만들어 쓰고, 끝나면 프로덕션 빌드로 되돌린다.
- 개발자 모드 기능 유지: 설치본에서 개발자 모드를 켜면 모의 모드·MCP 관리·라우팅 통계는 Rust 백엔드가 처리하므로 프론트 모의 번들 없이도 그대로 동작한다. 평가 화면도 열리지만 프로덕션 설치본에는 문항이 없어 문항 없음 상태를 표시한다(아래 평가 문항 분리). 프론트 `src/mock.ts`는 Tauri 없는 미리보기 전용이다.
- 평가 문항 분리(0.6.2 완료): `eval_questions*.json` 12개(165,354바이트)는 개발(debug_assertions)·시험(cfg(test)) 빌드와 빌드 때 `FREEAIHUB_INCLUDE_EVAL=1`을 명시한 릴리스에서만 `include_str!`로 내장된다(`src-tauri/build.rs` cfg 게이트). 프로덕션 NSIS 빌드는 문항 없이 나가며, 그 설치본에서 개발자 모드 평가 화면은 "평가 문항이 포함돼 있지 않습니다"를 표시한다(합격선 미달 오표시·크래시 없음, 라우팅 통계는 그대로 동작). 공개본 기준: 평가문항 파일은 공개본에서 제외했고 원본 트리에만 있다(개발·시험 측정용). 공개본에서는 평가 측정을 그대로 재현할 수 없다.
- 켜면 실제 업체 API를 호출하지 않고 모의 응답으로 동작한다. `provider_test`도 모의 결과를 돌려준다.
- 실제 키 없이 화면·분야 판정·자동전환·비교 흐름을 확인할 때 쓴다. **개발·테스트 중 실제 키 호출은 금지**이며, 테스트는 mock/단위시험만 한다.
- 키는 keyring에 저장하고 원문은 화면·로그·파일에 남기지 않는다. 연결 상태는 `last4`(끝 4자리)만 표시한다.
- 진단 로그(startup-error.log)는 데이터 폴더(알 수 없으면 임시 폴더의 PickZero 아래)에 새 기록을 붙이며, 256KiB를 넘으면 이전 파일을 .old 1개로 밀어내고 새로 쓰되 .old가 링크이거나 회전에 실패하면 제자리에서 비워 새로 써 .old가 새로 남지 않을 수 있고, 로그 경로 자체가 링크이거나 일반 파일이 아니면 기록을 거부한다. 기록 삭제·전부 삭제로는 진단 로그를 지우지 않는다.

## 웹뷰 하드닝 (CSP·내비게이션·예약키·우클릭)

- **CSP** (`src-tauri/tauri.conf.json`): `default-src 'self'`, `script-src 'self'` + 인라인 테마 초기화 스크립트 1건의 sha256 해시만 허용(`'unsafe-inline'` 없음), `style-src 'self'`(DP2에서 인라인 style 속성 전건을 `styles.css` 클래스로 옮겨 `'unsafe-inline'` 제거; 동적 막대 너비는 `data-bar-pct`+CSSOM으로 적용하는데 CSSOM 변경은 CSP에 막히지 않는다), `img-src 'self' data:`, `font-src 'self'`, `connect-src 'self' ipc: http://ipc.localhost`, `object-src 'none'`, `base-uri 'self'`, `form-action 'self'`, `frame-ancestors 'none'`. `check_contract.sh`가 script-src 해시·style-src 고정·인라인 style 0건을 검사한다.
- **내비게이션 가드**: Rust 플러그인 `on_navigation`이 앱 자체 오리진(포트 없는 `tauri://localhost`, 포트 없는 `http(s)://tauri.localhost`, `about:blank`) 밖 이동을 차단하고, 새 창(`target=_blank`·`window.open`)은 창의 `onNewWindow=deny`가 막는다. 외부 링크를 여는 opener 플러그인은 도입하지 않았다(의존성·권한 추가 없음). 그래서 키 발급·설치 페이지 링크는 주소를 화면에 함께 표시해 사용자가 직접 복사해 열 수 있게 한다.
- **예약키**: `Ctrl+R`·`Ctrl+Shift+R`·`F5`·`Shift+F5` 새로고침은 메모리 초안·미저장 입력 소실을 막기 위해 차단하고 이유를 토스트로 알린다. `Alt+T`는 토스트 버튼으로 포커스를 옮기는 예약키로, 대화상자가 열려 있는 동안에도 동작하며 글자 입력 칸(텍스트·검색·비밀번호·숫자·날짜 등)·선택 칸·편집 가능 영역(contenteditable)·IME 조합 중에는 동작하지 않는다. 체크 상자·라디오·슬라이더·파일·색상(color)·버튼(button) 입력 칸에 포커스가 있을 때는 동작하고, `Alt+Shift+T`로는 발동하지 않는다.
- **우클릭 정책**: 입력 칸(`input`·`textarea`·`select`·`contenteditable`) 밖에서는 WebView 기본 메뉴(새로고침·검사 등)를 막아 초안 소실 경로를 닫고, 붙여넣기가 필요한 입력 칸에서는 기본 메뉴를 그대로 둔다.

## 전체 재조사 반영 (2026-12-17)

근거: 2026-12-17 전체 재조사 문서(A·B·K, 내부 조사 기록). 가격·정책·한도는 30일 경과 시 재확인 전 결론 사용 금지.

- **Groq 한도**: 공식 문서 내부 충돌로 10 RPM/100 RPD/8K TPM/200K TPD의 Free 귀속이 공식 명시되지 않았다. 매니페스트 수치는 확정 한도가 아닌 **보수값**이며, 확정값으로 하드코딩·표시하지 않는다. 실제 조직 한도는 Groq 콘솔 Limits 페이지 실측으로 확정한다.
- **한국 가입**: NVIDIA·Cohere·Cloudflare·OpenRouter·SambaNova 5곳 모두 한국 제외 근거가 발견되지 않았다. Cloudflare는 한국 가입 가능이 공식 확인됐고, OpenRouter·SambaNova는 공식 국가 목록 자체가 비공개다. 매니페스트 각 항목 `denyNote`에 표기했다.
- **GLM(Z.ai)**: 약관상 한국은 사용 금지 지역이 아니어서 가입 가능. 단 한국 발급 카드 결제 성공은 공식 비공개로 미확정이고, 3DS 인증 미지원이 공식 명시돼 추가 인증이 걸리는 카드는 충전이 막힐 수 있다. 유료 구독·충전은 **환불 불가**(법이 요구하는 경우 제외)이므로 소액 시험 전제로만 취급하며, 유료 충전을 전제로 한 설계는 실결제 시험 성공 전까지 확정 금지. Flash 전부가 무료는 아니다(GLM-5.3-Flash 유료). 매니페스트의 `korea-signup-unverified` 경고는 제거했다.
- **Antigravity 쿼터**: Google은 수치 쿼터를 공개하지 않는다(정성 표기만 공식, 용량 연동·변경 가능). 쿼터 수치를 하드코딩하지 않는다. 실측 추정은 사례보고로만 쓴다.
- **Google AI Ultra 제3자 파일럿**: 2026-12-09~2027-01-09 한정이며 연장 확정 공지가 없다. **2027-01-09 이후 사용을 전제로 한 설계는 금지**한다.
- **게이트웨이 라이선스 기록** (현행 코드 미사용, 후보 비교용): LiteLLM은 `litellm/enterprise/` 디렉터리만 별도 라이선스이고 그 외 전부는 MIT, 릴리스에 cosign 서명 검증 제공. Bifrost는 저장소 전체 Apache-2.0, SECURITY.md 존재. 두 프로젝트 보안 권고 건수 전수는 미확인.

## 분류기 임베딩 (0.5.0, 트랜스포머 교체)

0.4.0 정적 임베딩을 0.5.0에서 트랜스포머 임베딩으로 교체했다.
근거: `../design/10_트랜스포머후보.md`(1순위 granite),
`../design/10_ort교차빌드_실측.md`(ort load-dynamic 확정),
`../design/10_현분류구조.md`(교체 지점).

- 모델: `ibm-granite/granite-embedding-97m-multilingual-r2`
  (Apache-2.0, ModernBERT 97M·384차원, 접두사 없음). 공식 ONNX
  int8 `model_quint8_avx2.onnx` 98,247,878바이트(약 98.2MB)와
  `tokenizer.json` 25,301,672바이트(약 25.3MB)를 설치 폴더
  `model/`에 동봉한다. 해시 고정값·라이선스 고지는
  `src-tauri/licenses/MODEL_NOTICE.md`(설치파일 `licenses/` 동봉),
  확보 절차는 `tools/fetch_embed_assets.sh`.
- 추론: `ort` 2.0.0-rc.15 load-dynamic + 공식
  `onnxruntime.dll` 1.31.0(17,253,176바이트, exe 옆 배치).
  VC++ 런타임 DLL 10종(14.44.35112, 합계 약 1.83MB)도 exe 옆에
  동봉해 깨끗한 PC에서도 뜨게 한다. 토큰화는 `tokenizers`
  크레이트, 풀링은 공식 설정대로 CLS + L2 정규화. 모델·DLL이
  없거나 손상되면 3층만 꺼지고 1·2층으로 계속 동작한다.
- 프로토타입 468문장 임베딩은 사전계산 파일
  `model/prototype_embeddings.bin`(718,872바이트, 문장 해시 포함)
  동봉으로 시작 계산을 없앴다(로드 실측 27ms). 이 양자화
  그래프는 패딩이 CLS 벡터를 흔들어(배치/단일 자기 유사도
  0.96~0.98 실측) 사전계산도 질의와 같은 단일 추론으로 했다.
  단일 추론 실측 약 18~46ms/문장(이 VM, CPU 공유 상태에 따라 변동).
  프로토타입을 고치면 `cargo test --lib write_prototype_embeddings
  -- --ignored`로 파일을 다시 만든다(해시 불일치 시 런타임 재계산).
- 결합 재조정: 개발셋(개발 120 + 홀드아웃1~4 강등셋 240문항)
  격자 탐색에서 proto 1.2~2.2 × embed 4~6 × unlock 0.03~0.05
  고원이 Top1 340~341/360·Top3 353~354/360이라 중심값
  proto 1.6·embed 5.0·unlock 0.04·min_embed 0.70으로
  2026-12-17 22:10 KST에 동결했다(홀드아웃5 수치 확인 전 동결,
  탐색 하네스 `cargo test tune_grid -- --ignored`). 0.4.0
  파라미터는 같은 개발셋에서 337/360·350/360이었다.
- 동결 후 참고 수치(전부 개발셋 강등, 합격 판정 아님):
  개발 120/120·120/120, 홀드아웃1 60/60·60/60,
  홀드아웃2 52/60·58/60, 홀드아웃3 54/60·58/60,
  홀드아웃4 54/60·57/60, 홀드아웃5 49/60(81.7%)·56/60(93.3%).
  홀드아웃5는 0.4.0 실측 48/60·52/60으로 합격선(90%·97%)
  미달 뒤 개발셋으로 강등됐다.
- **홀드아웃6 최종 판정(2026-12-17)**: 동결 후 독립 작성자가
  분류기·프로토타입 문장을 보지 않고 새로 쓴 60문항
  (`eval_questions_holdout6.json`, eval-v1.4) 실측
  **Top1 49/60(81.7%)·Top3 57/60(95.0%)로 합격선
  (90%·97%) 미달**. 측정 후에도 분류기·프로토타입·가중치는
  수정하지 않았다. 분야별 Top1/Top3(각 5문항): 코드생성
  5/5, 버그수정 2/4, 블로그 3/3, 사실조사 5/5, 문서요약
  2/5, 번역 5/5, 수학 4/5, 표·데이터 3/5, 다단계계획 5/5,
  지식질문 5/5, 창작 5/5, 게임기획 5/5. 홀드아웃6은 측정
  결과를 본 이상 다음 개선부터 개발셋으로 강등해 참고값으로만
  쓰고, 다음 합격 판정은 새 독립 홀드아웃으로 한다.
- 크기: NSIS 설치파일 0.4.0 실측 10,652,153바이트(약 10.16MiB)
  -> 0.5.0 실측 79,906,549바이트(약 76.20MiB, 2026-12-17 독립검토
  지적 수정·ONNX MIT 원문 동봉 반영 재빌드). exe는
  14,624,256바이트이며 VCRUNTIME140 import가 없고(UCRT만),
  VC 런타임은 onnxruntime.dll 의존성용 동봉이다.
- 미확인: Windows 실기 설치·실행(모델 로드·추론 속도·AVX2 없는
  구형 CPU에서 quint8_avx2 동작), WebView2 없는 PC.

## 화면 캡처 (`screenshots/`, 실화면 아님)

캡처는 전부 Windows 실기 실화면이 아니라, `dist/` 프론트를 헤드리스
크롬으로 렌더링한 이미지다. 데이터는 모의(mock) 미리보기이거나 IPC
경계에 주입한 값이다. 자세한 구분은 `screenshots/README.md` 참조.
아래와 이 문서 뒤쪽 버전별 기록에서 파일명으로 거론되는 캡처 8장은
내부 원본 트리에만 있고 공개본에는 없다. 공개본에서 그 파일을 열어
보라는 지시가 아니며, 파일이 없는 것이 정상이다.

- `eval-mock-light-050.png`: 모의 미리보기 렌더링(홀드아웃5 모의 5문항).
- `eval-holdout5-050-injected-render-light.png`: 2026-12-17
  0.5.0 `cargo test eval_report` 실측 수치를 IPC 응답으로 주입한 렌더링.
  파일명의 `injected-render`가 그 표시이며, 앱이 Windows에서 실제로
  표시한 장면이 아니다. 실화면으로 인용 금지.
- `eval-holdout6-050-injected-render-light.png`: 2026-12-17 홀드아웃6
  실측(Top1 49/60·81.7%, Top3 57/60·95.0%, 합격선 미달)을 IPC 응답으로
  주입한 렌더링(`tools/capture_holdout6.mjs`). 실화면 아님, 인용 시
  주입 렌더링임을 명시.

## 홀드아웃 유사도 게이트 규칙

- 트랜스포머 코사인 0.5 게이트는 성립 불가다: 0.5.0 임베딩으로
  개발셋 420문항끼리 최대 코사인을 실측하면 최소 0.723·중앙값
  0.873이라 0.5 미만 문항이 0개다(`cargo test gate_diag -- --ignored`).
- **대체 게이트(홀드아웃6 적용 완료)**: 문자 n-gram(2~4) TF-IDF
  코사인으로 기존 420문항+프로토타입 문자열(481개, 블라인드 추출)
  대비 **최대 유사도 0.5 미만인 문항만 채택**한다. 홀드아웃6
  실측: 후보 76문항 중 9문항 탈락, 분야별 통과분에서 유사도가
  낮은 순 5문항씩 60문항 채택, 채택분 최대 0.4983·중앙값
  0.2184. 문항별 수치는 `eval_holdout6_gate.json`, 계산 코드는
  `tools/holdout_gate.py`, 후보 기록·재현 한계(탈락·미채택 원문
  미보존, 재구성 최대 0.4925·중앙값 0.2121)는
  `eval_holdout6_candidates.md`에 기록했다. 분류기 동결 해시는
  `CLASSIFIER_FREEZE_HASHES.md`(2026-12-17 22:51:44 KST 사후 기록).
- 게이트는 측정 전에 끝내고, 게이트 통과 문항만으로 합격선
  (Top1 90%·Top3 97%)을 판정한다. 측정 결과를 본 뒤 문항
  교체·분류기 튜닝을 하면 그 홀드아웃은 개발셋으로 강등한다.
- **홀드아웃10·11 게이트 참조 코퍼스(실제 사용법, 2026-12-18
  독립검토 지적으로 명시)**: 참조 = 그 시점에 존재한 기존 평가
  문항 전부(`eval_questions*.json`, 홀드아웃10은 712문항·
  홀드아웃11은 홀드아웃10 채택분 포함 794문항) +
  `classify_proto.rs` 전체에서 정규식 `"[^"\\]{6,}"` 로 뽑은
  한국어 포함 문자열 460개. 합계 참조는 홀드아웃10 1,172문서·
  홀드아웃11 1,254문서다. **한계: 프로토타입 전수가 아니다.**
  분야 코드 `"math"`(4자)가 `{6,}` 조건에 걸려 따옴표 짝이
  뒤집히므로 프로토타입 762문장 중 앞부분 454문장만 들어가고
  뒤쪽 308문장은 빠졌으며 코드·주석 조각 6개가 섞였다. 재현은
  `python3 tools/holdout_gate.py --reproduce 10|11`(탈락·채택 수와
  채택 집합은 기록과 동일, 문항별 수치는 최대 0.0004까지 어긋남 —
  측정 당시 계산 코드 미보존이라 원인 미확인), 전체 참조
  (프로토타입 762 전수) 기준 민감도는 `--sensitivity 11`로
  계산해 `CLASSIFIER_FREEZE_HASHES.md` 0.6.1 절에 기록했다.
  민감도는 기록만 하며 채택 세트를 사후 변경하지 않는다.

## 0.5.1 지적 3건 수정·홀드아웃7 (2026-12-18)

독립검토 지적 3건을 수정하고 분류기를 동결(2026-12-18 00:39 KST,
해시 `CLASSIFIER_FREEZE_HASHES.md`)한 뒤 새 홀드아웃7로 측정했다.

- **지적1 키 저장**: keyring 3.x에 `windows-native` 기능을 켰다
  (`src-tauri/Cargo.toml`). 없으면 Windows에서도 mock(비영속)
  저장소로 떨어져 재시작 시 키가 사라졌다. Windows 실기에서
  Credential Manager 저장·재시작 유지 확인은 아직 미확인이다.
- **지적2 비용가드**: 접두사·접미사 계열 규칙을 폐기하고 업체별
  정확 일치 허용목록만 통과시킨다(`guard.rs exact_allow`,
  매니페스트 `allowModels`와 테스트로 대조). 유료
  `glm-5.3-flash`는 명시 차단 목록으로 custom 우회까지 막는다
  (ollama 로컬만 제외). OpenRouter는 `:free` 표기 형태만,
  custom은 조건부 확인+명시 차단을 적용한다.
  (`providers.rs`의 옛 `allow_prefixes` 잔존 데이터는 0.5.2
  독립검토 수정에서 삭제했다.)
- **지적3 결합 헤드**: 손규칙 결합을 다항 로지스틱 회귀 결합
  헤드(분야 공유 가중치 13개, `HEAD_WEIGHTS`)로 교체했다.
  학습은 개발셋 120문항+신호 증강만 썼고 홀드아웃 문항은
  학습·선택에 쓰지 않았다(상세는 `classify.rs` 주석).
- **홀드아웃7 최종 판정(2026-12-18)**: 동결 뒤 새로 쓴 후보
  90문항(`eval_holdout7_candidates.json` 원문 보존) 중 문자
  n-gram(2~4) TF-IDF 유사도 게이트(기존 480문항+프로토타입
  468문장=참조 948문서 대비 최대 0.5 미만; 탈락 7, 채택분
  최대 0.3805·중앙값 0.2148, 기록 `eval_holdout7_gate.json`)
  통과 60문항 실측 **Top1 51/60(85.0%)·Top3 57/60(95.0%)로
  합격선(90%·97%) 미달**(eval-v1.5). 분야별 Top1/Top3(각
  5문항): 코드생성 5/5, 버그수정 4/4, 블로그 3/5, 사실조사
  2/4, 문서요약 5/5, 번역 5/5, 수학 3/4, 표·데이터 4/5,
  다단계계획 5/5, 지식질문 5/5, 창작 5/5, 게임기획 5/5.
  측정 후 분류기·프로토타입·가중치는 수정하지 않았다.
  홀드아웃7은 다음 개선부터 개발셋으로 강등한다.
- **정확도 개선은 미입증이다.** 강등된 홀드아웃6 참고 측정은
  0.5.0 49/60·57/60에서 0.5.1 51/60·58/60으로 올랐으나,
  처음 보는 홀드아웃7에서는 51/60·57/60으로 합격선에 미달해
  결합 헤드 교체가 실제 정확도를 올렸다고 말할 수 없다.
- **작성 경위 한계(정직 표기)**: 외부 독립 작성 경로(agy 인증
  없음, OpenCode 무료 모델 무응답)가 막혀 분류기 제작자가 아닌
  통합 세션이 분야 정의만으로 후보를 새로 썼다. 프로토타입
  문장은 열람하지 않았으나 통합 중 키워드 목록 앞부분과 기존
  홀드아웃3·4 문항 일부가 노출된 사실이 있어 완전 블라인드는
  아니다. 유사도 게이트가 근접 중복을 기계적으로 걸렀다.
- 검증(2026-12-18): `cargo test` 181 passed·0 failed·8 ignored,
  `cargo clippy --all-targets` 종료코드 0(경고 2건, 분류기
  테스트 코드의 needless_range_loop, 측정 후 분류기 무수정
  원칙으로 미수정), 프론트 `npm run build` 통과.
- 설치파일: `FreeAIHub_0.5.1_x64-setup.exe` 79,907,611바이트
  (약 76.21MiB, 2026-12-18 cargo-xwin+NSIS 교차빌드, 미서명).
  makensis는 PATH에 `<로컬 도구 경로>/nsis/usr/bin`을 넣고
  `NSISDIR=<로컬 도구 경로>/nsis/usr/share/nsis`를 지정해야 한다.
- 캡처: `screenshots/eval-holdout7-051-injected-render-light.png`
  (실측 수치 IPC 주입 렌더링, Windows 실화면 아님,
  `tools/capture_holdout7.mjs`).


## 0.5.2 통합 (2026-12-18)

- **Ollama 자동 감지**: 백엔드 명령 `ollama_detect` 구현(계약 명령
  26개). 127.0.0.1:11434 `/api/tags` 조회(타임아웃 2초, 프록시·
  리다이렉트 없음, 외부 호출 없음), `{running,models[],version?,
  message?,mock}` 반환. (과거 기록 주석: 이후 `cloud_excluded`
  필드가 추가돼 현재 반환은 `{running,models[],cloud_excluded,
  version?,message?,mock}`이며, 클라우드 제외 기준도 이름 패턴에
  원격 표시 필드(`remote_host`·`remote_model` 등)가 더해졌다.
  현재 계약은 `app/CONTRACT.md`가 정본이다.) 실패는 Err가 아니라 `running:false`+
  사유 메시지, 버전은 `/api/version` best-effort. 모의 모드는
  실제 로컬 호출 없이 `mock:true` 모의 결과. 시험은 파싱 단위시험+
  로컬 모의 HTTP 서버로만 했다(실 Ollama 호출 없음).
- **과금 경고 표시**: `provider_list`에 매니페스트 `warnings[]`를
  실어 업체 화면에 자동 과금 위험 배지·배너와 업체 경고 목록을
  표시한다. 매니페스트에서 빠져 있던 OpenRouter에
  `auto-charge-risk`와 과금 고지 문구를 추가했고, Ollama
  "완전 무료" 표기를 "로컬 실행"으로, custom/Cerebras 설명에
  자동 전환 제외·과금 가능성을 정직하게 적었다.
- **조건부 자동 전환 제외**: Cerebras·custom은 confirm이 있어도
  자동 전환(auto·스트리밍) 후보에서 제외한다. 수동 사용은 동시
  비교(confirm 필수)와 업체 테스트(confirm 필수)로만 유지한다.
- **자동업데이트·서명**: 구조만 유지(`endpoints: []`, `pubkey: ""`,
  `createUpdaterArtifacts: false`), 실배포·서명키 생성 금지.
  설치파일은 미서명이다.
- 검증(2026-12-18): `cargo test` 189 passed·0 failed·8 ignored,
  `cargo clippy --all-targets` 종료코드 0(경고 2건, 분류기 테스트
  코드 기존 경고), 프론트 `npm run build` 통과, Windows NSIS
  교차빌드 성공.
- 설치파일: `FreeAIHub_0.5.2_x64-setup.exe` 79,934,029바이트
  (79.93MB·76.23MiB, cargo-xwin+NSIS 교차빌드, 미서명,
  SHA-256 `2f1319a753f64d3dafde3b73474833080db8131cd68b5e5ed4ee08d6db2a61b6`).
- 캡처: `screenshots/providers-mock-052-light.png` (헤드리스 크롬
  모의 미리보기 렌더링, Windows 실화면 아님,
  `tools/capture_providers_052.mjs`). 독립검토 수정 뒤 같은
  스크립트로 갱신했다.
- 분류기: 로직·가중치 무수정. `classify.rs`는 제거된 환경변수
  안내 주석·단언 문구만 갱신해 동결 해시와 달라졌다(동작 변경 없음).

### 오픈소스 공개 전 점검 (2026-12-18 당시 기록, 이후 공개 완료)

| 항목 | 점검 결과 | 공개 전 조치 |
|---|---|---|
| 커밋 기록 | 이 프로젝트는 상위 git에서 추적 파일 0개(작업공간 전체가 ignore), 자체 저장소·커밋 기록 없음 | 새 저장소로 시작하면 과거 기록 유출 없음. 단 작업공간 전체를 공개하면 안 됨 |
| 비밀값·개인정보 | 텍스트 90개 파일 패턴 스캔: 실키·주민번호·실전화·실이메일 0건. 적중은 전부 시험 픽스처(`sk-test-*` 등)와 example 도메인 | 공개 전 최종 스캔 1회 재실행 권장 |
| 자체 코드 라이선스 | 0.6.3에서 MIT 확정(루트·app `LICENSE`) | 조치 완료. 이후 0.6.3에서 공개 완료 |
| 임베딩 모델·토크나이저 | Apache-2.0, 라이선스 원문·고지 동봉(`licenses/`) | 재배포 가능(고지 유지). 98MB 바이너리는 git 대신 릴리스 자산·다운로드 스크립트 권장 |
| onnxruntime.dll | MIT, 저작권·허가 원문 동봉 | 재배포 가능(고지 유지) |
| VC 런타임 DLL 10종 | 유효한 Visual Studio 라이선스 보유자가 무수정본을 프로그램과 함께 배포하는 조건부 허용(Microsoft 재배포 목록·약관) | 소스 저장소에 DLL 단독 포함은 피함. 공식 vc_redist 동봉 배포도 재배포라 같은 VS 라이선스 자격이 필요하며 대안이 아님(2026-12-19 정정). 자격 미확인 동안 설치파일 공개 배포 보류, 보유 여부 확인 필요 |
| 아이콘 | 0.6.3에서 자체 제작 아이콘으로 교체·확정(`tools/generate_icon.py`, MIT) | 조치 완료 |
| 설치파일·대용량 바이너리 | 루트 exe/zip, resources 165MB | 저장소에서 제외하고 릴리스 자산으로 분리 |


## 미확인

- Windows 실기 설치·실행 화면 (스파이크도 미확인).
- WebView2가 없는 PC에서의 동작.
- 본편 전체 빌드 시간·산출물 크기 (스파이크 수치와 다를 수 있음).
- 코드 서명, 자동업데이트, MSI/MSIX (이 VM에서는 불가, NSIS만).
- 실제 API 키를 넣은 실호출 동작과 업체별 무료 한도 (계약의 비용가드·쿨다운 규칙으로 방어하되 실측 전).

## 0.5.2 독립검토 FAIL 수정 (2026-12-18)

- **허위·구식 문구**: GLM 노트의 "Flash 모델 무료"(유료
  `glm-5.3-flash` 존재), OpenRouter 노트의 무료 단정, CONTRACT의
  옛 계열 허용규칙(`*-flash`·접두사 등), README 첫 줄, 마법사
  "무료 AI/무료 이용권" 문구를 현행 정확 허용목록·과금 가능성과
  일치하게 교체했다. 업체 노트·모의 데이터도 허용목록 모델명과
  결제수단 등록 시 과금 가능성을 함께 적는다. 옛
  `allow_prefixes` 잔존 데이터는 삭제했다.
- **custom `:free` 우회 차단**: 임의 `<업체>/<모델>:free`는
  custom 칸에서 차단한다. custom은 전 업체 정확 허용목록
  합집합과 `openrouter/free`만 통과한다(`:free` 형태 허용은
  공식 OpenRouter 칸만). 테스트 추가.
- **결제 확인 모순·강제**: 체크 문구를 "① 결제수단 없음 확인
  또는 ② 결제수단 있음/필수라 과금 상한·알림 설정 확인"으로
  분리하고, 결제수단 필수 업체(Cerebras)는 상한·알림 확인만
  받는다. 백엔드 `provider_set_key`에 `billing_confirm` 인자를
  추가해 로컬(ollama) 외 업체는 확인 없으면
  `BILLING_CONFIRM_REQUIRED`로 저장을 막는다(UI 우회 방지).
- **경미**: custom 로컬·사설 호스트 표기 확장 차단(127.1,
  0.0.0.0, ::ffff:127.0.0.1, 사설망 등), 매니페스트 폴백 시에도
  `auto-charge-risk`(Cerebras는 `payment-method-required` 포함)
  경고 유지.
- 검증(2026-12-18): `cargo test` 192 passed·0 failed·8 ignored,
  `cargo clippy --all-targets` 종료코드 0(경고 2건 기존 분류기
  테스트), 프론트 `npm run build` 통과, NSIS 재빌드·설치파일
  교체 `FreeAIHub_0.5.2_x64-setup.exe` 79,934,029바이트
  (79.93MB·76.23MiB, 미서명, SHA-256
  `2f1319a753f64d3dafde3b73474833080db8131cd68b5e5ed4ee08d6db2a61b6`).
  캡처 갱신(모의 미리보기, 가로 넘침 0px).

## 0.5.3 최신화·AAA 지속작업 (2026-12-18)

- 최신 조사: 기존 11업체 수치 변경 0건(verifiedAt 2026-12-18). 신규 상시무료 후보
  Kilo Gateway·Requesty·OVHcloud 익명은 학습·상업 조건 미확인이라 연결 추가 보류.
  Ollama Cloud 무료 종료(2026-10~11 Pay-as-you-go 전환)로 클라우드 모델
  (`:cloud`·`-cloud`) 명시 차단, auto-charge-risk 경고 추가.
- 하네스 기능: Agent Skills 로컬 SKILL.md 점진공개(제목·설명 먼저, 선택 본문만
  첨부 경로로 전송, 스크립트 실행 없음, 경로 탈출 차단, 64KB 상한).
- 보안·의존성: ORT_DISABLE_TELEMETRY=1, rusqlite 0.41→0.44(SQLite 3.55),
  typescript 선언 ^5.9.3 정렬. Tauri 2.13.1 최신 유지.
- 분류: 합본가중 0.85, 키워드 dedup, pair 규칙 확장, 긴입력 앞+뒤 병합,
  프로토타입 468→762문장 증강+임베딩 bin 재생성, 헤드 재학습(개발셋만).
  홀드아웃8(24분야 86문항) 79.1%/87.2% 미달 후 강등, 홀드아웃9(86문항)
  **Top1 75/86=87.2%, Top3 81/86=94.2%로 합격선 90%/97% 미달**.
  화면에 미달 배지 표시. 다음 개선은 라벨셋 확장·임베딩 선형 프로브·
  저마진 LLM 폴백(쿼터·지연 실측 후) 순.
- 설치파일: `FreeAIHub_0.5.3_x64-setup.exe` 80,409,382바이트(80.41MB·76.68MiB, 미서명, SHA-256 `8e066838bc04d573a9498d8c2a9a820df5c47a5691bfa365392365b8c0af22f3`).
- 검증: cargo test 207 passed·0 failed·10 ignored, clippy 경고 2건(기존),
  npm build 통과. 캡처 eval-holdout9-053-injected-render-light.png는
  실측 수치 주입 렌더링이며 Windows 실화면 아님.

## 0.6.0 통합 (2026-12-18, 실측)

7개 레인(매니페스트 단일화·DB 마이그레이션/routing_log·키 원문
최소화/대화 세션·분류 재학습·문서/CI·프론트 개발자 모드 등)을
통합했다. GitHub 업로드는 하지 않았다(코디네이터 몫).

- **라우팅 기록 연결**: chat/service의 record_routing TODO를
  `db.record_routing` 실연결로 교체했다. 시도마다 분야·후보(시도
  업체)·선택 업체·지연·성공 여부·HTTP 상태를 routing_log에
  남기고 본문·키 원문은 저장하지 않는다(확신도는 이 층까지
  전달되지 않아 null). 기록 실패는 fail-closed로 중단한다.
  skill_scores 직접 JSON 읽기는 `manifest::skill_score` API
  조회로 교체했다(매니페스트 폴백 시 빈 표→강점표 폴백 유지).
- **fields_list IPC**: 24분야 코드·라벨을 classify::FIELDS
  원본에서 내려준다. commands·lib 등록·capabilities·
  permissions·CONTRACT·프론트 invoke가 일치하며 명령 총
  29개다. developer_mode 설정은 백엔드 DB 저장으로 연결했다
  (기본 꺼짐, settings_get/set 왕복 테스트).
- **버전·업데이트 설정**: tauri.conf·Cargo.toml/lock·
  package.json/lock·contract.ts APP_VERSION 전부 0.6.0.
  tauri.conf의 빈 updater 설정(plugins.updater·
  createUpdaterArtifacts)은 제거했다.
- **스키마·고지·보존·에이전트·평가**: 매니페스트 스키마
  1.2.0(auth·note·resetNote·defaultModel 필수, custom
  defaultModel 빈 문자열 허용) 반영, 업체 11곳 jsonschema
  검증 오류 0건. MODEL_NOTICE 프로토타입 수치를 현행
  1,170,456바이트·762문장·SHA-256
  `79102949f226c7d53ada9b32f98c09875d4d4085a99ac56ced3ff1eba2992991`로
  갱신. routing_log 보존기간 400일(시작 시 정리, usage와 동일
  기준). HTTP 에이전트는 타임아웃 프로필별 공유 재사용
  (일반 60초, 스트리밍 전체 300초·읽기 10초·응답 60초,
  Ollama 감지 2초 분리 유지). EVAL_VERSION은 eval-v1.6,
  홀드아웃9 오답 문항별 출력 하네스
  (`cargo test holdout9_failures -- --ignored --nocapture`)를
  추가했다. 홀드아웃9 강등 참고 수치는 Top1 82/86(95.3%)·
  Top3 85/86(98.8%), 오답 4문항(h9c36·h9c75·h9c87·h9c90)이며
  재학습에 포함된 세트라 합격 판정이 아니다. 합격 판정은 새
  홀드아웃10 독립 작성·동결 뒤 측정으로 한다.
- **검증 실측**: `cargo test` 235 passed·0 failed·12 ignored,
  `cargo clippy --all-targets` 종료코드 0(경고 7건: db 문서
  목록 3건·타입 복잡도 3건·분류기 테스트 루프 1건, 기존 레인),
  프론트 `npm run build` 통과(0.6.0), `bash
  app/tools/check_contract.sh` PASS(등록 29개·인자 42개·권한
  29개·프론트 호출 29종·버전 0.6.0 일치).
- **설치파일**: NSIS 교차빌드(cargo-xwin, makensis
  `<로컬 도구 경로>/nsis/usr/bin` +
  `NSISDIR=<로컬 도구 경로>/nsis/usr/share/nsis`, TMPDIR
  workspace) 성공. `FreeAIHub_0.6.0_x64-setup.exe`
  80,663,210바이트(80.66MB·76.93MiB, 미서명, SHA-256
  `302307009fb17b549bd82613f59864e2870befe691e001052ae34d5c1d034f9e`)를
  저장소 루트에 복사했다.
- **캡처**: `screenshots/settings-mock-060-light.png`는
  헤드리스 크롬 모의 미리보기 렌더링(개발자 모드 토글 기본
  꺼짐·버전 0.6.0·평가 메뉴 숨김·가로 넘침 0px,
  `tools/capture_settings_060.mjs`)이며 Windows 실화면이
  아니다.
- **동결 해시**: `CLASSIFIER_FREEZE_HASHES.md`에 0.6.0 통합
  재기록을 남겼다. classify.rs만 cargo fmt 서식 정리로
  해시가 달라졌고(로직 무변경, 홀드아웃9 강등 수치 재현으로
  확인), 나머지 15건은 동결 해시와 동일하다
  (`sha256sum -c` 16건 OK).
- **CI·자산·문서(레인 산출물 유지)**: `.github/workflows/ci.yml`
  (linux/windows 잡, 이 VM에서는 YAML 검사까지, 첫 실행
  미확인), `tools/fetch_embed_assets.sh`(다운로드+해시 검사,
  dry-run·verify-only 로컬 OK, 대용량 다운로드 미실행),
  `design/현재구조.md` 한 장 요약. LICENSE는 당시 미결정이라
  만들지 않았으나, 0.6.3에서 MIT로 확정해 추가했다(현행 기준).
- **미확인**: Windows 실기 설치·실행, 실 API 호출, keyring
  실동작, CI 첫 실행, 홀드아웃10 합격 판정, GitHub 업로드.

## 0.6.0 독립검토 FAIL 수정 (2026-12-18, 실측)

- **eval 강등**: 홀드아웃9 역할 FinalGate→Development. 현재
  final_gate 세트는 없고 합격 판정은 홀드아웃10 측정 전까지
  보류한다. 프론트 구형식 "최종 합격 판정"·합격 배지를 제거하고
  "합격 판정 보류"로 표기한다(세트 렌더·구형식 폴백 모두).
- **라우팅 측정 완성(스키마 v3)**: routing_log에 request_id(질문
  단위)·provider·model·score·status(mock|blocked|failed|success)
  추가. 확신도 실제값, 후보 전체 순서, chosen은 성공 시만,
  provider_test 전 경로 기록, 하루 질문 수는 서로 다른 request_id
  수로 센다. `routing_stats` IPC(개발자 모드 전용, 평가 화면 표시)
  와 `conversation_clear` IPC(새 대화 시 호출) 추가로 명령 총
  31개다. v2 DB는 백업(bak-2) 뒤 마이그레이션하며 옛 실패 행
  chosen을 provider로 옮기고 비운다.
- **개발자 모드 UI 게이트**: eval_run·mcp_list·mcp_set_allowed·
  routing_stats·mock_mode 설정은 개발자 모드 꺼짐이면
  DEVELOPER_MODE_REQUIRED로 거부한다. 개발자 모드 자체를 켤 수
  있어 보안 경계가 아닌 실수 방지용 표시 게이트다(AU2). 모의 번들·평가 문항 동봉
  분리는 보류(사유는 CONTRACT.md·design/현재구조.md).
- **검증 실측**: cargo test 240 passed·0 failed·12 ignored,
  clippy 종료코드 0(경고 4건 기존), npm build 통과,
  check_contract PASS(31개·인자 44개·프론트 31종·버전 4곳
  0.6.0, contract.ts APP_VERSION 검사 포함), 동결 해시 16건 OK.
- **설치파일**: NSIS 재빌드·루트 교체. 80,693,658바이트
  (80.69MB·76.96MiB, 미서명, SHA-256
  `201f4c4126ee2248dda074a73269e5174e0ab91b7976e9ca38d7b3f51b81b872`).

## 0.6.1 통합 (2026-12-18, 실측)

- **정확도 합격**: 홀드아웃10(동결 뒤 블라인드 96문항 중 문자
  n-gram TF-IDF 유사도 게이트 통과 82문항)은 Top1 73/82
  (89.0%)·Top3 78/82(95.1%)로 합격선(90%·97%) 미달이라
  개발셋으로 강등했다. 홀드아웃10 문항은 열람하지 않고 강등
  세트 교차검증만으로 질의 임베딩 선형 프로브(릿지 회귀)
  특징을 결합 헤드에 더해 재학습·동결한 뒤, 홀드아웃11
  (블라인드 96문항 중 게이트 통과 79문항, FinalGate)이
  **Top1 76/79(96.2%)·Top3 77/79(97.5%)로 합격선 통과**했다.
  게이트 수치·동결 해시는 `CLASSIFIER_FREEZE_HASHES.md`
  0.6.1 절(해시 블록은 통합 시점 사후 기록임을 정직 표기).
  평가 화면은 판정 세트 수치로 합격 배지를 표시한다.
- **단일실행·오류코드**: tauri-plugin-single-instance 2.5.5.
  오류코드 단일 원본은 `error.rs` ERROR_CODES(28개),
  contract.ts 미러링, mock.ts MCP_UNVERIFIED 수정,
  `scripts/check_ipc_types.py` 대조(타입 30쌍, 경고 7건은
  화면 미사용 필드).
- **버전**: tauri.conf·Cargo.toml/lock·package.json/lock·
  contract.ts APP_VERSION 전부 0.6.1. MODEL_NOTICE의
  prototype_embeddings.bin 수치·해시를 현행
  1,207,432바이트·`4c49261f…abb55`로 갱신(프로브 구간 포함).
- **검증 실측**: cargo test 242 passed·0 failed·12 ignored
  (통합 중 낡은 단언 1건 교정: 마지막 세트 holdout11 역할
  Development→FinalGate, 실측 76/77 고정), clippy 종료코드 0(경고 lib 6건·lib test 8건 중 중복 6건, 기존), npm build 통과, check_contract PASS(31개·인자
  44개·프론트 31종·버전 4곳 0.6.1), check_ipc_types PASS
  (경고 7건), 동결 해시 sha256sum -c 22건 OK.
- **설치파일**: NSIS 교차빌드(cargo-xwin, makensis
  `<로컬 도구 경로>/nsis/usr/bin` +
  `NSISDIR=<로컬 도구 경로>/nsis/usr/share/nsis`) 성공.
  `FreeAIHub_0.6.1_x64-setup.exe` 80,753,202바이트(80.75MB·77.01MiB, SHA-256 `123fb818ec7fed5120fcef593ebab920f6045ba31571b12ed90ceea49a94c5de`)를 저장소
  루트에 복사했다(미서명).
- **캡처**: `screenshots/eval-holdout11-061-injected-render-light.png`는
  실측 수치(홀드아웃10 73/82·78/82 강등, 홀드아웃11
  76/79·77/79 합격 배지)를 IPC 응답으로 주입한 렌더링이며
  Windows 실화면이 아니다(가로 넘침 0px,
  `tools/capture_holdout11_061.mjs`).
- **미확인**: Windows 실기 설치·실행, 실 API 호출, keyring
  실동작. 설치파일은 독립검토 수정(eval.rs·main.ts·contract.ts
  표시 문자열·주석) 반영해 2026-12-18 재빌드·루트 교체했고,
  GitHub 비공개 업로드는 같은 레인에서 한다(ci.yml 로컬 보관). (당시 기록, 이후 공개 완료)

## 0.6.2 통합 (2026-12-18, 실측)

- **파일 분할·IPC 생성**: chat/service/db/guard/manifest를 하위
  모듈로 분할. `scripts/gen_ipc_types.py`가
  `src/ipc.generated.ts`(구조체 46개+열거형 1개)를 생성하고,
  contract.ts ERROR_META(28개)+parseIpcError를 main.ts 오류
  표시(friendlyError·errorCode·cleanCodeMessage)에 연결했다.
  check_ipc_types는 src/**/*.rs 전수(chat/call.rs 튜플 포함)
  대조로 PASS(46쌍·경고 0건, 오류코드 등록 28·사용 28).
- **모의 번들 분리**: prod `npm run build` dist에 mock.js 없음
  (contract.js·index.html·main.js·styles.css, 총 176,105바이트).
- **평가 문항 분리**: 문항 12개(165,354바이트)는 개발·시험
  빌드와 `FREEAIHUB_INCLUDE_EVAL=1` 명시 릴리스에서만 내장.
  프로덕션 실행파일에서 문항 프롬프트 873개 전수 검색 결과
  0개 포함을 실측했다. 설치본 평가 화면은 문항 없음 상태를
  표시한다. 분류기·프로토타입·가중치·문항 파일 무수정,
  홀드아웃11 합격(76/79·77/79) 유지.
- **보안 감사 낮음 4건 수정**(내부 보안 감사 기록, 공개 트리 제외):
  ① FREEAIHUB_MOCK 릴리스+개발자 모드 꺼짐이면 무효
  ② 모델·토크나이저·VC DLL 10종(있을 때만) SHA-256 대조,
  불일치 시 3층만 비활성화(실행파일 직접 임포트 VC DLL은
  OS 로더 선행 로드로 사전 검증 범위 밖)
  ③ Ollama 감지 칩 클라우드 모델 백엔드 제외+화면 이중 차단
  ④ app/.gitignore에 .tmp/ 추가.
- **버전**: tauri.conf·Cargo.toml/lock·package.json/lock·
  contract.ts APP_VERSION·MODEL_NOTICE 전부 0.6.2.
- **검증 실측**: cargo test 244 passed·0 failed·13 ignored
  (신규 2건: mock 환경변수 게이트, 동봉 해시 전수),
  clippy 종료코드 0(경고 lib 6·lib test 8 중 중복 6, 기존과
  동일해 증가 없음), npm prod build 통과(mock 없음),
  check_contract PASS(31개·인자 44개·프론트 31종·버전 4곳
  0.6.2), check_ipc_types PASS(46쌍·경고 0건), 동결 해시
  sha256sum -c 22건 OK(0.6.2 재기록: embed.rs 해시 검증
  추가만 달라지고 나머지 21건 동일).
- **설치파일**: NSIS 교차빌드(cargo-xwin, makensis+NSISDIR, TMPDIR 지정) 성공.
  `FreeAIHub_0.6.2_x64-setup.exe` 80,517,215바이트(80.52MB·76.79MiB, 미서명, SHA-256 `be76a14ae0648cc55d73d24f4fc50072428c22f92d736c422add5a044fac4a86`)를 저장소 루트에
  배치했다.
- **미확인**: Windows 실기 설치·실행,
  실 API 호출, keyring 실동작, 실 Ollama 감지. GitHub 비공개
  업로드는 이 레인에서 한다(ci.yml 로컬 보관). (당시 기록, 이후 공개 완료)

## 0.6.3 오픈소스 공개 (2026-12-18)

- 자체 코드·자체 제작 아이콘의 라이선스를 MIT로 확정하고 공개
  저장소로 공개했다. 이후 저장소 이름은 0.6.4에서
  `sik8h/pickzero`로 바뀌었다.
- 공개본 기준: 평가문항·바이너리 자산·CI 워크플로는 공개본에서
  제외했다. 평가문항은 원본 트리에만 있어 공개본에서는 분류
  정확도 측정을 그대로 재현할 수 없다.
- GitHub Release·태그는 아직 없어 설치파일 다운로드 경로는 없다.
  설치파일은 미서명이다.

## 0.6.4 PickZero 이름 변경 (2026-12-18)

- 기존 서비스와 이름이 겹쳐 제품명을 FreeAIHub에서 PickZero로
  바꿨다. 표시명·패키지명·설치파일명을 교체했다.
- 기존 키·데이터 유실 방지를 위해 내부 식별자(identifier
  `com.freeaihub.app`, keyring 서비스명, DB 파일명, `FREEAIHUB_*`
  환경변수 등)는 유지했다. IPC 명령·계약 모양은 바뀌지 않았다.
- 검증 실측: cargo test 244 passed·0 failed·13 ignored,
  `PickZero_0.6.4_x64-setup.exe` 80.55MB(미서명) 빌드.

## 0.6.5 보완·기능 추가 (2026-12-18)

- 분류(`classify`)·라우팅 미리보기(`route_preview`)에도 전송과
  같은 질문 100,000자 상한을 적용했다.
- 첨부 본문(파일·로컬 스킬)이 첨부 구분자를 위조해 첨부 밖
  지시처럼 보일 수 있던 것을 본문 속 구분자 표기 무력화로 막았다.
- 홈 질문 초안은 화면을 이동해도 이번 실행 안에서만 유지된다
  (메모리 전용, 디스크 저장 없음).
- 기록 화면에 검색과 마크다운 내보내기를 추가했다(로컬 파일
  생성만, 외부 전송 없음).
- 루트 README에 일본어·중국어 간체·스페인어판을 추가했다.
- 검증 실측: cargo test 246 passed·13 ignored,
  `PickZero_0.6.5_x64-setup.exe` 80.74MB(미서명) 빌드.
  Windows 실기 설치·키 저장·실제 API 호출, Release·서명은
  미확인·별도 승인 사항이다.

## 0.6.6 통합 (2026-12-18)

- **화면·기능**: 초안 부활·분류/화면 이동 경쟁·기록 내보내기
  범위 등 화면 결함을 고치고 홈·비교·스트리밍 답변 마크다운
  파일 저장, 비교 초안 유지·글자 수 경고·Ctrl+Enter를
  추가했다. 저장하지 않은 설정으로 업체 테스트를 막고 한도
  합산에서 꺼진·쿨다운·조건부 업체를 제외했다.
- **전송·상한·잔존 방지**: 전송 중 키·주소 경합 차단, 답변·세션
  상한, 모의 모드 잔존 방지, SSE·프로토타입 SHA 검증·민감정보·
  스킬·MCP·메모리 결함 수정을 반영했다. 앱 권한은 명령 `allow-*`
  34개 + `core:event` 2종 = 총 36개로 축소했고 시작 실패 표시, 강제 색상 등 접근성을
  보완했다.
- **설치 고지**: 설치 마법사 언어는 한국어·영어이며 앱 화면(UI)은
  한국어 전용이다. WebView2 부트스트랩을 동봉하지만 런타임이 없는
  PC는 설치 중 다운로드에 인터넷이 필요해 완전 오프라인이 아니다.
  설치파일은 미서명이고 GitHub Release·다운로드 경로는 아직 없다.
- **IPC 경계·입력 검증(AU2)**: 당시 명령 총 33개였고, 이후
  `memory_preference_delete` 추가로 현재 총 34개다(권한 총 36개,
  오류코드 30개, 업체 11곳). 기록·메모리 삭제는
  1건 전용 명령과 confirm=true 전용 전부삭제 명령으로 분리해
  fail-closed로 맞췄고, 스킬 root는 로컬 폴더만 허용하며,
  provider_set_key 입력 검증(key 4096바이트 이하 등)과 중량 읽기
  명령 동시성 상한, 오류 에코 정제를 반영했다. 개발자 모드
  게이트는 보안 경계가 아니라 실수·오조작 방지용 표시 게이트다.
  상세는 `CONTRACT.md`의 AU2 절이 기준이다.
- **개인정보 고지**: 루트 README 4종(한국어·일본어·중국어 간체·
  스페인어)에 UI 한국어 전용, 질문·첨부·스킬·대화 맥락의 업체
  전송, 본문 저장 기본 꺼짐, 기록 자동 만료 없음·사용량·라우팅
  400일 보존, 기록 삭제 범위(사용량·라우팅·메모리·설정·키·내보낸
  파일·업체 쪽 데이터 제외)를 같은 의미로 명시했다.
- **이력 수치 현행 대조**: 위 버전별 절의 명령·인자·오류코드·
  IPC 쌍·clippy 경고 수치는 각 버전 당시 실측 기록이며 현행값이
  아니다. 현행값은 명령 34개·인자 67개·권한 총 36개·오류코드
  30종·IPC 타입 49쌍(구조체 49개+열거형 1개)·업체 11곳·분야
  24종·첨부 확장자 30종·DB 스키마 v5다. clippy 기존 경고는
  lib 30건·lib test 78건(2026-12-19 로컬 실측)이고 CI는
  `-D warnings`를 걸지 않는다.
- **미확인**: Windows 실기 설치·실행, 실제 API 키 호출, 키 저장
  실동작, Release·서명. 공개 업로드는 별도 승인 사항이다.

## 로컬 누적 (미반영, 버전 0.6.6 유지)

- **매니페스트 신선도 30일 기준(2026-12-20)**: verifiedAt 재확인 경고
  기준을 90일 초과에서 30일 초과(31일째부터)로 앞당겼다
  (`VERIFIED_AT_STALE_DAYS=30`). 만료 업체 목록은
  `manifest::verified_at_expired_on`이 산출하고 경고 문구는 그 목록에서
  만든다. 표시는 종전대로 차단 없는 manifest_notice 고지+전역 배너이며
  격리 경고(manifest_warning)와 섞지 않는다. 오프라인 검사
  `app/tools/check_manifest_freshness.py`(--today/--days/--json/--self-test,
  종료코드 0=만료 없음·1=만료 있음·2=오류)가 같은 경계로 만료 목록을
  산출한다. 현행 번들 11곳 verifiedAt 전부 2026-12-18이라 만료 시작일은
  2027-01-18이다. 업체 페이지 자동 수집·모델 목록 diff·서명 업데이트
  채널은 미구현·미확인 후속이며, 실 API 호출은 하지 않았다.
  GitHub 반영·Release·버전 올리기는 승인 게이트라 하지 않았다.
