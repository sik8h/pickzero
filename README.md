# PickZero

[한국어](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [Español](README.es.md)

> 이름 변경(0.6.4, 2026-12-18): 기존 freeaihub.org 서비스와 충돌해 제품명을 FreeAIHub에서 PickZero로 바꿨습니다. 호환성을 위해 내부 식별자는 유지합니다: Tauri identifier `com.freeaihub.app`, keyring 서비스명 `FreeAIHub`, DB 파일명 `freeaihub.db`, 환경변수 `FREEAIHUB_*`, 빌드 cfg `freeaihub_*`, localStorage 키 `freeaihub.developer_mode`, 스키마 `$id`(`freeaihub.local`). 바꾸면 기존 사용자 키·데이터가 유실될 수 있습니다.

무료 등급·체험·로컬 AI 업체를 한 프로그램에서 쓰고, 질문의 전문분야를 자동으로 판정해 알맞은 AI로 보내는 Windows 데스크톱 앱입니다.

> **English summary** — PickZero is a Windows desktop app (Tauri 2 + TypeScript + Rust) that brings 11 AI providers — free tiers, trials, and local Ollama — into one place. It automatically classifies each question into one of 24 fields, routes it to a suitable provider, falls back automatically when a provider is unavailable, and can compare several providers side by side. **It does not guarantee free usage:** only allow-listed models pass its cost guard, but an account with a payment method registered can still be charged if limits are exceeded or provider policies change, and the app cannot see your account's billing status. The field classifier scored Top-1 76/79 (96.2%) and Top-3 77/79 (97.5%) on a blind holdout set (see [분류 정확도](#분류-정확도-962의-근거)). Licensed under [MIT](LICENSE).

## ⚠️ 과금 고지 (꼭 읽어 주세요)

- 이 프로그램은 **무료를 보장하지 않습니다.** 업체별 정확 일치 허용목록에 있는 모델만 통과시키는 비용가드가 있지만, **결제수단이 등록된 계정은 무료 한도 초과·업체 정책 변경 시 실제로 과금될 수 있습니다.**
- 프로그램은 사용자의 계정 결제 상태(결제수단 등록 여부, 잔액, 상한 설정)를 **확인할 수 없습니다.** 키를 등록할 때 결제수단 없음, 또는 과금 상한·알림 설정을 직접 확인했다는 체크를 받아야만 저장됩니다.
- 조건부 업체 2곳(**Cerebras** — 결제수단 등록이 필요할 수 있음, **custom** — 사용자가 직접 지정하는 엔드포인트)은 무료 보장이 없어 자동 전환 대상에서 제외되고, 수동 동시 비교·업체 테스트로만 쓸 수 있습니다.
- 업체별 무료 한도·정책은 수시로 바뀝니다. 각 업체의 공식 요금·한도 페이지를 직접 확인하고, 가능하면 업체 콘솔에서 사용량 상한과 결제 알림을 설정하세요.

## 주요 기능

- **업체 11곳 통합**: Gemini, Groq, OpenRouter, Cloudflare, NVIDIA, SambaNova, GLM(Z.ai), Cohere, Cerebras(조건부), Ollama(로컬), custom(조건부). 업체별 API 키를 한곳에서 등록·관리합니다.
- **분야 24종 자동 판정**: 이미지·3D 프롬프트, 이미지 이해, 버그 수정, 코드 검토, 코드 설명, 코드 생성, 개발일지, 블로그 글, 회의·대화 정리, 문서 요약, 가격·한도 확인, 비교·추천, 사실 조사, 표·데이터 처리, 수학·계산, 번역, 게임 콘텐츠, 게임 기획, 다듬기·교정, 창작·이야기, 다단계 계획, 빠른 단답, 지식 질문, 일반 대화.
- **자동 전환**: 선택된 업체가 한도 초과·오류로 막히면 다음 후보 업체로 자동으로 넘어갑니다(조건부 업체 제외).
- **동시 비교**: 같은 질문을 여러 업체에 보내 답변을 나란히 비교합니다.
- **스트리밍 응답**과 대화 이어묻기(세션 맥락 유지).
- **비용가드**: 업체별 정확 일치 허용목록 모델만 호출을 허용하고, 유료 모델 우회(접두사·`:free` 표기 악용 등)를 차단합니다. 자동 과금 위험이 있는 업체는 화면에 배지·경고로 표시합니다.
- **Ollama 로컬 자동 감지**: `127.0.0.1:11434`의 로컬 Ollama를 감지해 설치된 로컬 모델을 쓸 수 있습니다. 클라우드 모델은 차단합니다.
- **키 보안**: API 키는 OS 자격 증명 저장소(Windows Credential Manager)에 저장하고, 화면에는 끝 4자리만 표시합니다. 라우팅 기록에는 질문 본문·키 원문을 저장하지 않습니다.
- **모의(mock) 모드**: 실제 API 키 없이 화면·분야 판정·자동전환·비교 흐름을 모의 응답으로 확인할 수 있습니다(개발자 모드).
- **Agent Skills 로컬 스킬**: 로컬 `SKILL.md`를 점진공개 방식으로 첨부해 보낼 수 있습니다(스크립트 실행 없음).

## 화면

이 공개본은 텍스트 스냅샷이라 바이너리(PNG 캡처·아이콘·`prototype_embeddings.bin`)가 포함되지 않아 화면 캡처 이미지를 싣지 않았습니다. 캡처는 Windows 실기 실화면이 아니라 프론트 빌드 산출물을 헤드리스 크롬으로 렌더링한 **모의 미리보기**(데이터는 모의(mock) 값)이며, Windows 실기 설치·실행 화면은 아직 미확인입니다. 자세한 구분과 재생성 방법은 [`app/screenshots/README.md`](app/screenshots/README.md)를 보세요. 아이콘은 아래 「소스에서 빌드」 1번의 `generate_icon.py`로 재생성합니다.

## 다운로드·설치

- **다운로드 경로 없음(현재)**: 이 저장소에는 아직 GitHub Release가 없습니다. 현재 소스 버전은 **0.6.5**이지만, 0.6.5 Windows x64 NSIS 설치파일(`PickZero_0.6.5_x64-setup.exe`)은 빌드됐으나 아직 Release 전이라 다운로드할 수 있는 경로가 없습니다. 이전 버전(FreeAIHub 이름의 0.6.3 이하) 설치파일도 Release로 공개된 적이 없어 이 저장소에서 받을 수 없습니다. Release가 공개되기 전까지는 아래 「소스에서 빌드」 절차로 직접 빌드해야 합니다.

- **0.6.5 변경**: 분류·라우팅 미리보기에도 질문 100,000자 상한을 전송과 동일하게 적용하고, 첨부 본문이 첨부 구분자를 위조하지 못하게 무력화했습니다. 홈 질문 초안은 화면 이동 뒤에도 이번 실행 안에서만 유지되며(디스크 저장 없음), 기록 화면에 검색과 마크다운 내보내기(로컬 파일 생성만)를 추가했습니다.
- 설치파일은 **미서명**이라 Windows SmartScreen 경고가 뜰 수 있습니다. 자동업데이트는 아직 없습니다.
- 분류 3층(트랜스포머 임베딩)용 모델·토크나이저와 onnxruntime이 설치파일에 동봉됩니다. 모델 파일이 없거나 손상되면 3층만 꺼지고 1·2층(키워드·프로토타입 유사도)으로 계속 동작합니다.
- Windows 실기 설치·실행, 실제 API 키 호출, 키 저장 실동작은 아직 검증되지 않았습니다(미확인).

## 소스에서 빌드

필요한 것: Rust(안정 버전), Node.js, [Tauri 2 사전 요구사항](https://v2.tauri.app/start/prerequisites/)(Windows에서는 WebView2·MSVC 빌드 도구).

```bash
# 1. 아이콘 재생성 (공개본은 필수 — 아이콘 바이너리 PNG/ICO/ICNS가
#    포함되지 않았으므로 빌드 명령보다 먼저 실행하세요.
#    Pillow 필요: pip install Pillow. 아이콘은 외부 이미지·글꼴·상표를
#    쓰지 않은 자체 제작물(MIT)이며, 기본 출력 app/src-tauri/icons/ 에
#    전 크기가 생성됩니다)
python3 app/tools/generate_icon.py

# 2. 프론트 빌드 (app/dist/ 생성, 프로덕션 빌드는 모의 번들 제외)
cd app/src
npm install
npm run build
cd ../..

# 3. 임베딩 자산 확보 (모델·토크나이저·onnxruntime 다운로드 + 해시 검사,
#    VC++ 런타임 DLL 10종까지 공식 패키지에서 확보 — --with-vc 필수.
#    빼면 VC DLL 부족으로 스크립트가 FAIL로 끝납니다)
bash app/tools/fetch_embed_assets.sh --with-vc

# 4. Windows 앱 빌드 (NSIS 설치파일)
cd app
cargo tauri build --bundles nsis
```

- **`prototype_embeddings.bin` 확보**: 프로토타입 임베딩+선형 프로브 사전계산 파일(`app/src-tauri/resources/model/prototype_embeddings.bin`, 1,207,432바이트)은 자체 생성물이라 git 저장소에는 추적 포함(`.gitignore` 예외)돼 있어 일반 클론에서는 이미 있습니다. 위 3번 스크립트는 이 파일을 다운로드하지 않고 SHA-256만 검사합니다.
- 바이너리가 제외된 사본(예: 텍스트 스냅샷 업로드본)으로 받아 이 파일이 없으면 3번이 모델 등을 받은 뒤 이 파일 검사에서 FAIL로 끝나는 것이 정상적인 중간 상태입니다. 그때는 아래 순서로 재생성한 뒤 3번을 다시 실행해 `결과: OK`를 확인하세요. ① 행렬 생성: `cd app/src-tauri && cargo test --lib write_prototype_embeddings -- --ignored` (모델·토크나이저·onnxruntime이 `resources/`에 있어야 하며, 이 단계만으로는 프로브 구간이 없는 1,170,456바이트 파일이 됩니다) ② 프로브 구간 재작성: `cargo test --lib train_head_demoted_all -- --ignored` (강등 세트+프로토타입으로 프로브를 다시 학습해 파일 뒤쪽에 씁니다. 학습 하네스라 디버그 빌드에서는 오래 걸릴 수 있으니 중간에 끊지 마세요. 출력되는 `HEAD_WEIGHT`가 `classify.rs`의 `HEAD_WEIGHTS`와 다르면 분류기 변경이므로 임의로 교체하지 말고 별도로 검토하세요) ③ `bash app/tools/fetch_embed_assets.sh --with-vc` 재실행으로 해시 일치를 확인합니다. 해시가 고정값과 다르면 동봉본과 다른 파일이므로 그대로 배포하지 마세요.

- Linux에서는 Rust 코어만 빌드·시험됩니다(`cargo test`). Windows 설치파일 교차빌드 절차와 주의사항은 [`app/README.md`](app/README.md)에 있습니다.
- IPC 계약의 단일 기준은 [`app/CONTRACT.md`](app/CONTRACT.md)입니다. 구조 요약은 [`design/현재구조.md`](design/현재구조.md)를 보세요.

## 분류 정확도 96.2%의 근거

분야 자동 판정 정확도는 다음 절차로 측정했습니다. 수치를 부풀리지 않기 위해 합격선 미달 이력까지 함께 적습니다.

- **합격선**: 처음 보는 블라인드 홀드아웃 문항에서 Top1 90% 이상, Top3 97% 이상.
- **홀드아웃10** (동결 뒤 블라인드 96문항 중 유사도 게이트 통과 82문항): Top1 73/82(89.0%)·Top3 78/82(95.1%)로 **합격선 미달**이라 개발셋으로 강등했습니다.
- 이후 홀드아웃10 문항은 열람하지 않고 강등 세트 교차검증만으로 분류기를 개선·동결한 뒤, **홀드아웃11**(블라인드 96문항 중 게이트 통과 79문항)로 판정했습니다: **Top1 76/79(96.2%)·Top3 77/79(97.5%)로 합격선 통과**.
- 게이트는 문자 n-gram(2~4) TF-IDF 유사도로 기존 평가 문항·프로토타입과 너무 닮은 문항을 기계적으로 걸러내는 절차입니다. 참조 코퍼스의 한계(프로토타입 전수가 아님)와 전체 참조 기준 민감도(채택 79문항 중 1건만 경계선, 제외해도 Top1 96.2%·Top3 97.4%로 합격선 유지)는 [`app/CLASSIFIER_FREEZE_HASHES.md`](app/CLASSIFIER_FREEZE_HASHES.md)에 기록했습니다.
- 분류기는 3층 구조입니다: ① 키워드·규칙 ② 프로토타입 유사도 ③ 트랜스포머 임베딩(`ibm-granite/granite-embedding-97m-multilingual-r2`, Apache-2.0) + 선형 프로브 결합 헤드.
- 주의: 79문항 표본이라 신뢰구간이 넓고, 실제 사용 질문 분포와 다를 수 있습니다. 96.2%는 위 절차에서의 측정값이지 모든 질문에서의 보장값이 아닙니다.
- **평가 문항은 이 공개본에서 제외했습니다**: 블라인드 판정 가치를 지키기 위해 평가·홀드아웃 문항·후보·게이트 파일을 공개본에 넣지 않았습니다. 그래서 공개본에서 평가를 실행하면 전 세트 수치가 0으로 표시되고, 문항 의존 시험은 빈 목록 기준으로 통과합니다(문항 파일을 원래 위치에 복원하면 기존 시험이 그대로 동작합니다). 위 정확도 수치는 문항 포함 내부 트리에서 측정한 기록입니다.

## 프로젝트 구조

```
app/
  src/          TypeScript 프론트엔드
  src-tauri/    Rust 백엔드 (Tauri 2, 업체 매니페스트, 분류기)
  CONTRACT.md   IPC 계약 (단일 기준)
  screenshots/  화면 캡처 안내 (공개본에는 PNG 미포함, 모의 미리보기)
design/         설계 문서와 현재 구조 요약
```

## 기여·보안

- 기여 방법: [`CONTRIBUTING.md`](CONTRIBUTING.md)
- 보안 취약점 신고: [`SECURITY.md`](SECURITY.md) (공개 이슈에 키·개인정보를 올리지 마세요)
- 행동 강령: [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)

## 공개본 구성 안내

이 공개본은 소스 중심 구성이라 아래 항목은 포함되지 않습니다.

- **평가 문항**: 블라인드 판정 가치를 지키기 위해 평가·홀드아웃 문항과 후보·게이트 파일을 넣지 않았습니다. 그래서 이 공개본에서 평가를 실행하면 전 세트 수치가 0으로 표시되고, 문항 의존 시험은 빈 목록 기준으로 통과합니다. 위 분류 정확도 수치는 문항이 포함된 트리에서 측정한 기록이라 이 공개본에서는 재현할 수 없습니다.
- **바이너리**: 화면 캡처 PNG, 아이콘 PNG/ICO/ICNS, `prototype_embeddings.bin`은 포함되지 않았습니다. 아이콘은 위 「소스에서 빌드」 1번, 캡처 재생성은 [`app/screenshots/README.md`](app/screenshots/README.md), `prototype_embeddings.bin` 확보·재생성은 위 빌드 절을 보세요.
- **CI 워크플로**: `.github/workflows/ci.yml`은 포함되지 않아, 이 공개본을 클론하는 것만으로는 CI가 실행되지 않습니다.

## 라이선스

이 프로젝트의 자체 코드는 [MIT 라이선스](LICENSE)로 배포합니다.

동봉·사용하는 제3자 구성요소는 각자의 라이선스를 따릅니다. 임베딩 모델·토크나이저는 Apache-2.0, onnxruntime은 MIT이며, 고지는 설치 폴더 `licenses/`와 [`app/src-tauri/licenses/MODEL_NOTICE.md`](app/src-tauri/licenses/MODEL_NOTICE.md)에 있습니다. 각 AI 업체의 서비스 이용은 해당 업체의 약관을 따릅니다.
