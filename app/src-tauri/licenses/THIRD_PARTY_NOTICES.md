# 제3자 고지 (Third-Party Notices)

PickZero 자체 코드와 자체 제작 아이콘은 MIT License(`LICENSE`)로 배포합니다.
아래 구성 요소는 각자의 라이선스가 적용되며, MIT 라이선스의 대상이 아닙니다.
이 문서는 요약 고지입니다. 각 라이선스의 원문이 우선합니다.

기준 버전: PickZero 0.6.7 (2026-12-21)

## 1. 임베딩 모델·토크나이저 — Apache License 2.0

- 모델: `ibm-granite/granite-embedding-97m-multilingual-r2`
- 출처: https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2
- 라이선스: Apache License 2.0
- 동봉 파일: `model_quint8_avx2.onnx`, `tokenizer.json` (공식 저장소 원본, 무수정)
- 소스 저장소에 있는 모델 저장소 유래 설정 파일 4개
  (`app/src-tauri/resources/model/`): `config.json`,
  `pooling_config.json`, `special_tokens_map.json`,
  `tokenizer_config.json`. 같은 모델의 구성 정보로 위 라이선스가
  적용됩니다. 설치파일에는 동봉하지 않습니다. 공식 저장소 원본과
  바이트가 같은지는 미확인입니다.
- 원문·해시·크기: `app/src-tauri/licenses/Apache-2.0.txt`,
  `app/src-tauri/licenses/MODEL_NOTICE.md`,
  설치 폴더의 `licenses/GRANITE_MODEL_LICENSE.txt`
- `prototype_embeddings.bin`은 PickZero 분야 예시문장의 임베딩 사전계산본으로,
  위 모델로 생성한 파생 데이터입니다. 모델 자체의 권리는 원 권리자에게 있습니다.

Apache-2.0 조건에 따라 재배포 시 라이선스 원문과 저작권·귀속 고지를
함께 유지해야 합니다. 모델 파일은 용량이 커서 소스 저장소에 넣지 않고,
`app/tools/fetch_embed_assets.sh`로 공식 출처에서 받아 SHA-256을 대조합니다.

## 2. ONNX Runtime — MIT License

- 구성 요소: Microsoft ONNX Runtime 1.31.0 공식 win-x64 빌드 (`onnxruntime.dll`)
- 출처: https://github.com/microsoft/onnxruntime
- 라이선스: MIT License, Copyright (c) Microsoft Corporation
- 원문: `app/src-tauri/licenses/ONNX_RUNTIME_MIT_LICENSE.txt`
  (설치 폴더 `licenses/`에도 동봉)
- 파일 해시·크기: `app/src-tauri/licenses/MODEL_NOTICE.md`

MIT 조건에 따라 재배포 시 저작권 고지와 허가 고지를 포함해야 합니다.
DLL 바이너리는 소스 저장소에 넣지 않고 공식 릴리스에서 받습니다
(`app/tools/fetch_embed_assets.sh`).

## 3. Microsoft Visual C++ 런타임 — Microsoft 재배포 조건 (오픈소스 아님)

- 구성 요소: Visual Studio 2022 CRT Redistributable x64 14.44.35112의
  런타임 DLL 10종 (`concrt140`, `msvcp140`, `msvcp140_1`, `msvcp140_2`,
  `msvcp140_atomic_wait`, `msvcp140_codecvt_ids`, `vccorlib140`,
  `vcruntime140`, `vcruntime140_1`, `vcruntime140_threads`)
- 권리자: Microsoft Corporation. 이 DLL들은 오픈소스가 아니며
  PickZero의 MIT 라이선스가 적용되지 않습니다.
- 재배포 조건(요약): 유효한 Visual Studio 라이선스를 보유한 배포자가
  Microsoft의 재배포 가능 파일 목록·약관에 따라 무수정본을 자기 프로그램과
  함께 배포하는 경우에 한해 허용됩니다. DLL 단독 재배포나 수정본 배포는
  이 조건에 포함되지 않습니다.
- 이 프로젝트의 취급: DLL을 소스 저장소에 포함하지 않습니다
  (`.gitignore`의 `*.dll`). 빌드 시 공식 패키지에서 확보해 설치파일에
  앱 로컬 동봉하는 방식만 사용합니다. 확보 절차는
  `app/tools/fetch_embed_assets.sh --with-vc`(미실행 검증 경로) 참조.
- 미확인: 배포 주체의 Visual Studio 라이선스 보유 여부는 아직 확인되지
  않았습니다. 이 프로젝트는 재배포 자격을 보유하고 있다고 주장하지
  않습니다. 공개 배포 전에 보유 확인이 필요합니다. 공식 `vc_redist`
  설치 패키지를 설치파일에 동봉해 배포하는 것도 재배포이므로 같은
  Visual Studio 라이선스 자격이 필요하며, 자격 확인을 대신하는 대안이
  아닙니다. 자격이 확인되지 않는 동안 VC 런타임을 포함한 설치파일의
  공개 배포(Release 등)는 보류합니다.

## 3-1. Microsoft Edge WebView2 런타임 — Microsoft 조건 (오픈소스 아님)

- PickZero 화면은 Microsoft Edge WebView2 런타임 위에서 동작하므로,
  실행하려면 Windows에 WebView2 런타임이 설치돼 있어야 합니다.
- 현재 설치 설정은 `webviewInstallMode: embedBootstrapper`로,
  Microsoft Evergreen 부트스트랩이 설치파일에 동봉됩니다. 다만
  런타임이 없는 PC에서는 부트스트랩이 설치 중 Microsoft 서버에서
  런타임을 내려받으므로 인터넷 연결이 필요합니다. 완전 오프라인
  설치는 아니며, 인터넷이 없는 환경에서는 런타임이 이미 설치된
  PC가 아니면 설치를 마칠 수 없습니다.
- WebView2는 Microsoft Corporation의 소프트웨어로 오픈소스가 아니며,
  PickZero의 MIT 라이선스가 적용되지 않습니다. 사용 조건은 Microsoft의
  WebView2 약관이 우선합니다.

## 4. Rust 크레이트 (직접 의존성)

버전은 `app/src-tauri/Cargo.lock` 고정값, 라이선스는 각 크레이트의
`Cargo.toml` 선언값입니다(2026-12-23 crates.io에서 재확인).
직접 의존성은 `app/src-tauri/Cargo.toml` 기준 13종(빌드 전용 1종,
일반 9종, Windows 전용 3종)이며 아래 표가 그 전종입니다.

| 크레이트 | 버전 | 라이선스 |
|---|---|---|
| tauri | 2.13.1 | Apache-2.0 OR MIT |
| tauri-build (빌드 전용) | 2.8.1 | Apache-2.0 OR MIT |
| tauri-plugin-single-instance | 2.5.5 | Apache-2.0 OR MIT |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| rusqlite | 0.44.0 | MIT |
| ureq | 3.6.0 | MIT OR Apache-2.0 |
| chrono | 0.4.46 | MIT OR Apache-2.0 |
| ort | 2.0.0-rc.15 | MIT OR Apache-2.0 |
| ndarray | 0.17.2 | MIT OR Apache-2.0 |
| tokenizers | 0.22.2 | Apache-2.0 |
| sha2 | 0.11.3 | MIT OR Apache-2.0 |
| keyring | 3.6.3 | MIT OR Apache-2.0 |

- `libsqlite3-sys` 0.41.0(MIT)은 직접 의존성이 아니라 `rusqlite`를
  경유하는 전이 의존성입니다.
- SQLite 본체: `rusqlite`의 `bundled` 기능으로 `libsqlite3-sys`가 동봉한
  SQLite 3.55.0 amalgamation을 컴파일해 링크합니다. SQLite는 저작자가
  퍼블릭 도메인으로 헌정한 소프트웨어입니다(동봉 소스 머리말의 blessing 고지).
- 전이 의존성 수치(2026-12-23): `Cargo.lock` 전체 패키지는 자체
  패키지 `pickzero`를 포함해 516개, 제3자 패키지는 515개입니다.
  515개 전부의 라이선스 선언을 crates.io API에서 잠긴 버전 그대로
  조회해 확인했습니다(미확인 0개). 확인한 것은 각 크레이트가 선언한
  라이선스 식별자이며, 소스 안의 라이선스 원문까지 대조한 것은
  아닙니다. `app/tools/recount_crate_licenses.py`는 로컬 레지스트리
  캐시에 받아 둔 크레이트만 셉니다.
- 라이선스 선언 분포(주요): MIT OR Apache-2.0 241, MIT 115,
  Apache-2.0 OR MIT 49, MIT/Apache-2.0 18, Unicode-3.0 18(ICU 계열),
  Zlib OR Apache-2.0 OR MIT 15, MPL-2.0 5, Apache-2.0 5, 그 밖은
  BSD·ISC·Zlib·Unlicense 계열과 CDLA-Permissive-2.0(webpki-roots,
  Mozilla 루트 인증서 데이터) 등 소수입니다. GPL 계열만 선언한
  크레이트는 없습니다(`r-efi` 2개 버전은 MIT·Apache-2.0·
  LGPL-2.1-or-later 중 선택).
- MPL-2.0 선언 크레이트는 아래 5종이 전부입니다.
  소스는 각 crates.io 페이지에서 같은 버전으로 받을 수 있습니다.
  - `cssparser` 0.38.0 — https://crates.io/crates/cssparser/0.38.0
  - `cssparser-macros` 0.7.1 — https://crates.io/crates/cssparser-macros/0.7.1
  - `dtoa-short` 0.3.5 — https://crates.io/crates/dtoa-short/0.3.5
  - `option-ext` 0.2.0 — https://crates.io/crates/option-ext/0.2.0
  - `selectors` 0.41.0 — https://crates.io/crates/selectors/0.41.0
- 주의: `Cargo.lock`은 Linux·macOS·Android 등 다른 플랫폼 전용 의존성까지
  포함하므로, 위 개수는 Windows 설치파일에 실제로 들어가는 구성과 다릅니다.
  바이너리 릴리스를 낼 때는 대상 플랫폼 기준으로 의존성 라이선스 목록을
  다시 생성해 이 문서에 첨부해야 합니다(미완료).

## 5. 프론트엔드 빌드 도구

- TypeScript 5.9.3 (개발 의존성, `app/src/package-lock.json` 고정값):
  Apache-2.0. 빌드 때만 쓰이며 설치파일에 TypeScript 자체는
  포함되지 않습니다.
- Pillow (아이콘 생성 스크립트 `app/tools/generate_icon.py` 전용):
  HPND 계열 라이선스. 빌드·생성 때만 쓰이며 설치파일에 Pillow 자체는
  포함되지 않습니다.
- 화면 글꼴은 시스템 글꼴(`system-ui`, Malgun Gothic 등)만 사용하고
  글꼴 파일을 동봉하지 않습니다.

## 6. 아이콘

`app/src-tauri/icons/`의 아이콘은 이 프로젝트에서 자체 제작한 것입니다
(생성 스크립트: `app/tools/generate_icon.py`). 외부 이미지·글꼴·상표를
사용하지 않았으며, 자체 코드와 같은 MIT License로 배포합니다.
이전 아이콘(출처 기록 없는 스파이크 복사본, 단색 사각형)은 교체했습니다.

## 7. 업체명·상표

앱과 문서에 등장하는 AI 업체명·모델명·상표는 각 소유자의 자산입니다.
PickZero는 해당 업체들과 제휴·후원 관계가 없으며, 이름은 연동 대상을
설명하기 위한 용도로만 사용합니다. 각 업체 API의 이용 조건과 무료 한도는
업체 약관이 우선합니다.
