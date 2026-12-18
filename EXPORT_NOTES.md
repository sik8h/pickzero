# 공개본 export 기록

이 트리는 텍스트 스냅샷 업로드(UTF-8만 가능)로 공개 저장소에 올리기
위해 내부 export에서 아래를 제외한 공개본이다.

## 제외 목록 (78개)

- `.github/workflows/ci.yml` 1개 — workflows 권한 없음.
- 평가 문항 12개 — `app/src-tauri/src/eval_questions*.json`
  (본세트 + 홀드아웃1~11). 블라인드 판정 가치 보존.
- 홀드아웃 후보·게이트 12개 — `app/eval_holdout{6,7,8,9,10,11}_candidates.*`,
  `app/eval_holdout{6,7,8,9,10,11}_gate.json`.
- 바이너리 53개 — 캡처 PNG 3장(`app/screenshots/*-062.png`),
  아이콘 PNG/ICO/ICNS 50개(`app/src-tauri/icons/**`).
  아이콘은 `python3 app/tools/generate_icon.py`(Pillow 필요)로
  재생성하고, 캡처는 `app/tools/capture_a11y_062.mjs`로 재생성한다.
- 내부 문서(STATE/REVIEW_REQUEST 등)는 원래 export에도 없었다.

## 문항 없음 상태 패치 (공개본에만 적용)

- `app/src-tauri/build.rs`: 본세트·홀드아웃1·2도 파일 존재 시에만
  cfg를 켠다(홀드아웃3~11의 기존 방식과 동일).
- `app/src-tauri/src/eval.rs`: 위 cfg로 문항 상수를 게이트하고,
  문항 의존 시험 4건이 파일 없을 때 빈 목록/전 세트 0을 검증한다.
  문항 파일을 원래 위치에 복원하면 기존 동작·시험이 그대로 산다.
- `app/src-tauri/src/classify.rs`: `#[ignore]` 수동 하네스의
  `include_str!("eval_questions…")` 13곳을 빈 배열 `"[]"`로 교체.
- `README.md`, `app/screenshots/README.md`: 깨진 캡처 이미지 링크
  제거, 문항·바이너리 제외 사실과 재생성 방법 명시.

문항이 없으면 평가 화면·`run_eval`은 전 세트 수치 0을 표시한다.
분류 정확도 수치(홀드아웃11 Top1 76/79·Top3 77/79)는 문항 포함
내부 트리 측정 기록이며 이 공개본에서는 재현할 수 없다.
