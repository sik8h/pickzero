# 기여 가이드 (Contributing)

FreeAIHub에 기여해 주셔서 감사합니다. 버그 신고, 기능 제안, 문서 수정, 코드 기여 모두 환영합니다.

## 시작하기 전에

- 큰 변경(새 업체 추가, 분류기 구조 변경, IPC 계약 변경)은 코드를 쓰기 전에 이슈로 먼저 논의해 주세요.
- 보안 취약점은 공개 이슈가 아니라 [`SECURITY.md`](SECURITY.md)의 절차로 신고해 주세요.
- 이슈·PR 어디에도 실제 API 키, 결제 정보, 개인정보를 올리지 마세요. 로그를 첨부할 때는 키와 개인 식별 정보를 지워 주세요.

## 개발 환경

필요한 것: Rust(안정 버전), Node.js, [Tauri 2 사전 요구사항](https://v2.tauri.app/start/prerequisites/).

```bash
# 프론트 빌드
cd app/src
npm install
npm run build        # 프로덕션 (모의 번들 제외)
npm run build:dev    # 개발/미리보기 (모의 번들 포함)

# Rust 코어 시험 (Linux에서도 가능)
cd ../src-tauri
cargo test
cargo clippy --all-targets
```

- Windows 앱 빌드·교차빌드 절차는 [`app/README.md`](app/README.md)를 보세요.
- 임베딩 자산(모델·토크나이저)은 `app/tools/fetch_embed_assets.sh`로 확보합니다. 대용량 바이너리는 저장소에 커밋하지 마세요.
- **실제 API 키로 개발·시험하지 마세요.** 시험은 모의(mock) 모드와 단위시험으로 합니다. 실제 키 호출은 과금될 수 있습니다.

## 지켜야 할 규칙

1. **IPC 계약이 단일 기준입니다.** 명령을 추가·변경하면 `app/CONTRACT.md`, Rust 등록·권한 파일, 프론트 호출을 함께 맞추고 `bash app/tools/check_contract.sh`가 통과해야 합니다.
2. **과금 고지를 약화하지 마세요.** "무료 보장"처럼 읽히는 문구는 넣지 않습니다. 결제수단 등록 계정은 과금될 수 있다는 고지는 README·화면·매니페스트에서 유지해야 합니다.
3. **비용가드는 정확 일치 허용목록만 통과시킵니다.** 접두사·접미사 계열 규칙으로 허용 범위를 넓히지 마세요. 허용 모델을 추가할 때는 업체 공식 문서 근거(가격·한도·정책 확인일)를 PR에 적어 주세요.
4. **조건부 업체(Cerebras·custom)는 자동 전환 대상이 아닙니다.** 이 경계를 바꾸는 변경은 사전 논의가 필요합니다.
5. **분류기 정확도는 블라인드 홀드아웃으로만 판정합니다.** 측정 결과를 본 세트로 튜닝하면 그 세트는 개발셋으로 강등하고, 합격 판정은 새 홀드아웃으로 합니다. 절차와 기록은 `app/CLASSIFIER_FREEZE_HASHES.md`를 보세요.
6. **비밀값을 커밋하지 마세요.** 키·토큰·개인정보가 들어간 파일은 `.gitignore`로 막혀 있어도 직접 확인해 주세요.
7. 화면 캡처를 문서에 쓸 때는 모의 미리보기인지 실화면인지 반드시 표기하세요(`app/screenshots/README.md`).

## PR 절차

1. 저장소를 포크하고 주제별 브랜치를 만듭니다.
2. 변경 범위를 작게 유지하고, 관련 없는 파일은 건드리지 않습니다.
3. 아래 검사를 통과시킵니다.
   - `cargo test` (app/src-tauri)
   - `cargo clippy --all-targets` (새 경고 추가 금지)
   - `npm run build` (app/src)
   - `bash app/tools/check_contract.sh` (IPC를 건드린 경우)
4. PR 양식의 체크리스트를 채우고, 검증한 것과 확인하지 못한 것을 구분해 적어 주세요.
5. 리뷰에서 요청받은 수정은 같은 브랜치에 이어서 커밋합니다.

## 라이선스

기여하신 코드는 프로젝트와 같은 [MIT 라이선스](LICENSE)로 배포되는 데 동의하신 것으로 봅니다.
