## 무엇을 바꿨나요?

<!-- 변경 내용과 이유를 적어 주세요. 관련 이슈가 있으면 #번호로 연결해 주세요. -->

## 검증

<!-- 실행한 검사와 결과를 적어 주세요. 확인하지 못한 것은 미확인이라고 적어 주세요. -->

- [ ] `bash app/tools/check_contract.sh` 통과
- [ ] `python3 app/scripts/check_ipc_types.py`·`python3 app/scripts/gen_ipc_types.py --check` 통과 (IPC 변경 시 `app/CONTRACT.md` 동기화)
- [ ] `bash -n app/tools/fetch_embed_assets.sh`·`bash app/tools/fetch_embed_assets.sh --dry-run` 통과
- [ ] `npm ci`·`npm run typecheck`·`npm run build` 통과 (app/src)
- [ ] `cargo test --locked` 통과 (app/src-tauri)
- [ ] `cargo clippy --locked --all-targets` 새 경고 없음 (app/src-tauri)
- [ ] 실제 API 키로 시험하지 않음 (모의 모드·단위시험만 사용)
- [ ] Windows 실기 확인 여부 표기함 (설치·실행·WebView2·키 저장 중 확인한 항목과 미확인 항목을 아래 「미확인·남은 일」에 적음. 확인하지 않았으면 "Windows 실기 미확인"이라고 적음)
- [ ] 화면·설치파일 관련 변경이면 Windows 실화면 캡처인지 모의 미리보기인지 표기함 (모의 캡처를 실화면처럼 첨부하지 않음)
- [ ] `app/dist/mock.js`가 없는 프로덕션 빌드인지 확인함 (`bash app/tools/check_contract.sh`의 dist 가드 통과)

## 안전 체크

- [ ] 실제 API 키·토큰·개인정보가 포함되지 않음 (`git diff --cached` 수동 확인 완료. 자동 비밀값 스캐너·훅 없음)
- [ ] 기여물이 MIT로 배포됨을 확인함. 제3자 코드·자산 포함 시 출처·라이선스 명시함
- [ ] 과금 고지(결제수단 등록 계정은 과금 가능)를 약화하는 문구 없음
- [ ] 비용가드 허용 범위를 접두사·계열 규칙으로 넓히지 않음 (허용 모델 추가 시 공식 문서 근거 첨부)
- [ ] 조건부 업체(Cerebras·custom)를 자동 전환 대상으로 만들지 않음
- [ ] 대용량 바이너리(모델·DLL·설치파일)를 커밋하지 않음
- [ ] 화면 캡처를 첨부한 경우 모의 미리보기/실화면 표기함

## 미확인·남은 일

<!-- 검증하지 못한 항목, 후속 작업이 있으면 적어 주세요. 없으면 "없음"이라고 적어 주세요. -->
