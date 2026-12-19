# 분류기 동결 해시 기록 (0.5.0)

- 동결 선언: 2026-12-17 22:10 KST (결합 파라미터 proto 1.6 ·
  embed 5.0 · unlock 0.04 · min_embed 0.70, `classify.rs`
  DEFAULT_PARAMS). 홀드아웃6 측정(Top1 49/60 · Top3 57/60)은
  동결 뒤에 했고, 측정 후 분류기·프로토타입·가중치는 무수정이다.
- 이 해시 기록 시각: 2026-12-17 22:51:44 KST (독립검토 지적
  반영으로 사후 기록). 즉 이 파일 자체는 동결 시점의 사전 증거가
  아니라, 기록 시점 파일 상태의 증거다. 이후 파일이 바뀌면 아래
  해시와 달라져 변경을 탐지할 수 있다.
- 검증: `sha256sum -c` 형식으로 아래 블록을 그대로 검사할 수 있다.

```text
34d7c6b3b12bc2b70b9c36f8540b4e0d27412510fb6a02746063880eda5d7ec1  src-tauri/src/classify.rs
7bd63851b88767d8fd793b0e6cad630768b418067758071761f3de5c5f699db6  src-tauri/src/classify_proto.rs
b7ec614ab39c1bcc9d28649cf2025767f95d8a5b6d5c69ad032456d01728e8df  src-tauri/src/embed.rs
41c4eb4091ba37478b5de922168717ff5781ba93c797fc766f225cb828a481ef  src-tauri/resources/model/prototype_embeddings.bin
a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e  src-tauri/resources/model/model_quint8_avx2.onnx
4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f  src-tauri/resources/model/tokenizer.json
b977357ac0a36e551e872935769ac2efa9f9e84a291054b2f19fe5a9618e7fcc  src-tauri/src/eval_questions_holdout6.json
```

- 크기(바이트): classify.rs 45,036 · classify_proto.rs 51,528 ·
  embed.rs 20,848 · prototype_embeddings.bin 718,872 ·
  model_quint8_avx2.onnx 98,247,878 · tokenizer.json 25,301,672 ·
  eval_questions_holdout6.json 12,746.

## 0.5.1 동결 (홀드아웃7 측정 전)

- 동결 선언: 2026-12-18 00:39 KST. 지적 3건 수정(키ring
  windows-native, 비용가드 정확일치+glm-5.3-flash 차단, 학습형
  로지스틱 결합 헤드 HEAD_WEIGHTS 13개) 반영 상태의 분류기를
  동결한다. 이 시점 이후 홀드아웃7 측정까지 분류기·프로토타입·
  가중치·임베딩 자산을 수정하지 않으며, 측정 후에도 수정하면
  홀드아웃7은 개발셋으로 강등하고 새 홀드아웃으로 재측정한다.
- 홀드아웃7 작성자: 분류기 제작자가 아닌 통합 세션이 작성했다.
  외부 독립 작성 경로(agy 인증 없음, OpenCode 무료 모델 100초
  무응답)를 먼저 시도했으나 실패해 통합 세션이 분야 정의만으로
  새로 썼다. 프로토타입 문장은 열람하지 않았으나, 통합 과정에서
  키워드 목록 앞부분과 기존 홀드아웃3·4 문항 일부가 grep 출력으로
  노출된 사실이 있다(완전 블라인드 아님, 정직 표기). 유사도
  게이트(기존 480문항+프로토타입 대비 0.5 미만)가 근접 중복을
  기계적으로 걸러낸다.
  후보 원문은 `eval_holdout7_candidates.json`, 게이트 기록은
  `eval_holdout7_gate.json`에 보존한다(재현 가능).
- 검증: `sha256sum -c` 형식.

```text
9e4e0ce199029ad79233c5460e94e3aee10dd137299050c2143ef87a5e59038f  src-tauri/src/classify.rs
7bd63851b88767d8fd793b0e6cad630768b418067758071761f3de5c5f699db6  src-tauri/src/classify_proto.rs
b7ec614ab39c1bcc9d28649cf2025767f95d8a5b6d5c69ad032456d01728e8df  src-tauri/src/embed.rs
41c4eb4091ba37478b5de922168717ff5781ba93c797fc766f225cb828a481ef  src-tauri/resources/model/prototype_embeddings.bin
a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e  src-tauri/resources/model/model_quint8_avx2.onnx
4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f  src-tauri/resources/model/tokenizer.json
```

- 크기(바이트): classify.rs 71,255 · classify_proto.rs 51,528 ·
  embed.rs 20,848. 홀드아웃7 채택 파일 해시는 측정 후 아래에
  추가 기록한다.
- 홀드아웃7 측정 결과(2026-12-18, eval-v1.5): Top1 51/60(85.0%)·
  Top3 57/60(95.0%)로 합격선(90%·97%) 미달. 측정 후 분류기
  무수정. 후보 90문항 중 게이트 탈락 7, 채택 60문항 최대
  유사도 0.3805·중앙값 0.2148(참조 948문서=기존 480+프로토타입
  468). 홀드아웃7은 다음 개선부터 개발셋으로 강등한다.

```text
1b2862ab4faaf71099956b35f7dd2e6aabcf8d46f51ea22b1b48088e1f731933  src-tauri/src/eval_questions_holdout7.json
a582e4f607ede47ecb594f12c29dee194248c31fe75751a692a230e81d7657d9  eval_holdout7_candidates.json
97b42e22e26e07398902f15a06cb0149c5e42ecb2f2b8a43842cddccebe228e3  eval_holdout7_gate.json
```

## 0.5.3 동결 (홀드아웃8 측정 전)

- 동결 선언: 2026-12-18 03:12 KST. 변경: 합본가중 0.85, 키워드 dedup,
  pair 규칙 확장, 헤드 재학습(개발셋만), 긴입력 앞+뒤 병합.
  홀드아웃8은 동결 후 독립 작성, 측정 후 분류기 무수정.

```text
f849a47bce87eaba212b8ed76ad611a2bae578c38441c702c73b7986e602cb8c  src-tauri/src/classify.rs
e5bee01948b63bc81e24e6c9852c915ee729198635442004a4b3c5513a2bf828  src-tauri/src/classify_proto.rs
cbb2781dbe7bce8c063e0c9804768a3ba7826676c124240d145e5a9d80fb27ef  src-tauri/src/embed.rs
41c4eb4091ba37478b5de922168717ff5781ba93c797fc766f225cb828a481ef  src-tauri/resources/model/prototype_embeddings.bin
```

## 0.5.3 2차 동결 (홀드아웃9 측정 전, 프로토타입 증강 후)

- 동결 선언: 2026-12-18 03:41 KST. 프로토타입 468→762문장 증강,
  임베딩 bin 재생성, 헤드 재학습. 홀드아웃8은 개발셋 강등.
8be0cf1ac96fa1a1c761382120f81221a492822d0d1da2e32bc7272034a50ea5  src-tauri/src/classify.rs
9658e2872aa7d6716b1a76860d37fb9e22c1b24154fa8810e00ea304f99f0260  src-tauri/src/classify_proto.rs
afdcb8c41b6968df36b577d08c17646a49d1dc3681076aae77aed05b8075bac7  src-tauri/src/embed.rs
79102949f226c7d53ada9b32f98c09875d4d4085a99ac56ced3ff1eba2992991  src-tauri/resources/model/prototype_embeddings.bin

## 강등 전체 재학습 동결 (홀드아웃10 측정 전, 2026-12-18)

- 동결 선언: 2026-12-18 09:53 KST. 홀드아웃9 측정(Top1
  75/86·Top3 81/86, 합격선 미달) 뒤 홀드아웃9를 개발셋으로
  강등했다. 변경: 결합 헤드 재학습 데이터를 개발셋 120문항에서
  개발셋+강등된 홀드아웃1~9 전체 712문항으로 확장(증강·Adam
  2500회·L2 0.003 기존 설정 유지, 임베딩 특징 포함, 이 VM
  모델 자산으로 학습), 가중치 13개 갱신. qa:quick 정의를
  형식 표지+짧은 실시간 사실 질문으로 통일(일반 표현 키워드·
  쌍 규칙), summary:meeting 신호에 대화·통화·상담·카톡·채팅
  등 일반 신호 추가.
- 강등 세트 참고 수치(실사용 경로, 학습에 쓴 세트라 합격
  판정 아님): 전체 Top1 648/712·Top3 697/712. 세트별
  dev 119/120·120/120, holdout1 60/60·60/60, holdout2
  51/60·57/60, holdout3 57/60·60/60, holdout4 52/60·57/60,
  holdout5 48/60·57/60, holdout6 50/60·59/60, holdout7
  55/60·58/60, holdout8 74/86·84/86, holdout9 82/86·85/86.
  5겹 CV 청정 Top1 648/712·Top3 700/712, 오염 5종 합계
  3178/3560(train_head 하네스 실측).
- 합격 판정은 새 홀드아웃10을 독립 작성·유사도 게이트 적용
  뒤 이 동결 상태에서 측정해야 한다. 측정 전까지 분류기·
  프로토타입·가중치·임베딩 자산을 수정하면 이 동결은 무효다.
- 주의: `embed.rs`는 다른 작업 레인이 병행 수정 중이라 아래
  해시는 기록 시점 값이다. 홀드아웃10 측정 전 통합 시점에
  전체 해시를 다시 기록해야 한다.
- 검증: `sha256sum -c` 형식. 문항 파일 해시를 전부 포함한다.

```text
42217a9d2c92f41b389fb6d242c09d20d9c2d39d9e8ad85333d439f342057ccf  src-tauri/src/classify.rs
9658e2872aa7d6716b1a76860d37fb9e22c1b24154fa8810e00ea304f99f0260  src-tauri/src/classify_proto.rs
948839187d71912127b34d11e1935f890eba2c25d7da52d3b93947d24d8eb9fa  src-tauri/src/embed.rs
79102949f226c7d53ada9b32f98c09875d4d4085a99ac56ced3ff1eba2992991  src-tauri/resources/model/prototype_embeddings.bin
a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e  src-tauri/resources/model/model_quint8_avx2.onnx
4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f  src-tauri/resources/model/tokenizer.json
233ae05aba465ba2053e7d0a58df920d0bdf335e6fc070da8a7449e9fdaae6fd  src-tauri/src/eval_questions.json
bb21ebcb33b5768075431be917439f6e3cc167bdbaf46786434e23873e0193db  src-tauri/src/eval_questions_holdout.json
df953ff454054e534d5a6881cc7dd7e8e5d4284fb2ea7d1d9de39da63d2afff7  src-tauri/src/eval_questions_holdout2.json
5eaa9bf5a0d2bc2b33633b8029b146f0e2dca58df78f9464e97ad9c2cdbba4ca  src-tauri/src/eval_questions_holdout3.json
61a73607fabb78e2c06e00044cf197b6c7b4acd3f0ac1636c364d0ceea161e27  src-tauri/src/eval_questions_holdout4.json
b49431a8dc3f307cfc63db26324afba5d0cfaf9a34fdd0966757ede4fa0dddfa  src-tauri/src/eval_questions_holdout5.json
b977357ac0a36e551e872935769ac2efa9f9e84a291054b2f19fe5a9618e7fcc  src-tauri/src/eval_questions_holdout6.json
1b2862ab4faaf71099956b35f7dd2e6aabcf8d46f51ea22b1b48088e1f731933  src-tauri/src/eval_questions_holdout7.json
6f76857009854d2d1f5ab3d5881ae05bc615ddb85ccf546d7188bbe1e4167059  src-tauri/src/eval_questions_holdout8.json
7a03016bbd3d50a8922382c5ea197423ea125e9ee9e817b4f0d718186c5ea9e9  src-tauri/src/eval_questions_holdout9.json
```

- 크기(바이트): classify.rs 95,146 · classify_proto.rs
  83,305 · embed.rs 30,636(기록 시점) ·
  prototype_embeddings.bin 1,170,456.

## 0.6.0 통합 재기록 (홀드아웃10 측정 전, 2026-12-18)

- 재기록 시각: 2026-12-18 10:06 KST. 위 "강등 전체 재학습 동결"
  (09:53 KST) 뒤 통합 단계에서 전체 해시를 다시 기록한다.
- 변경점: `classify.rs`만 해시가 달라졌다(95,146→95,036바이트).
  원인은 통합 중 `cargo fmt` 서식 정리이며 로직·가중치·키워드
  변경은 없다. 근거: 홀드아웃9 강등 참고 수치가 동결 기록과
  같은 Top1 82/86·Top3 85/86으로 재현됐고(오답 4문항:
  h9c36·h9c75·h9c87·h9c90), `cargo test` 235 passed다.
- 나머지 파일(classify_proto.rs·embed.rs·임베딩 자산·문항 파일
  전부)은 09:53 동결 해시와 동일하다.
- 합격 판정은 새 홀드아웃10을 독립 작성·유사도 게이트 적용 뒤
  이 상태에서 측정해야 한다. 측정 전까지 분류기·프로토타입·
  가중치·임베딩 자산을 수정하면 이 동결은 무효다.
- 검증: `sha256sum -c` 형식.

```text
b68c5027c5bc0ba8cae0dccda14f8e31b26273db2ed99f492380f21025baab0b  src-tauri/src/classify.rs
9658e2872aa7d6716b1a76860d37fb9e22c1b24154fa8810e00ea304f99f0260  src-tauri/src/classify_proto.rs
948839187d71912127b34d11e1935f890eba2c25d7da52d3b93947d24d8eb9fa  src-tauri/src/embed.rs
79102949f226c7d53ada9b32f98c09875d4d4085a99ac56ced3ff1eba2992991  src-tauri/resources/model/prototype_embeddings.bin
a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e  src-tauri/resources/model/model_quint8_avx2.onnx
4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f  src-tauri/resources/model/tokenizer.json
233ae05aba465ba2053e7d0a58df920d0bdf335e6fc070da8a7449e9fdaae6fd  src-tauri/src/eval_questions.json
bb21ebcb33b5768075431be917439f6e3cc167bdbaf46786434e23873e0193db  src-tauri/src/eval_questions_holdout.json
df953ff454054e534d5a6881cc7dd7e8e5d4284fb2ea7d1d9de39da63d2afff7  src-tauri/src/eval_questions_holdout2.json
5eaa9bf5a0d2bc2b33633b8029b146f0e2dca58df78f9464e97ad9c2cdbba4ca  src-tauri/src/eval_questions_holdout3.json
61a73607fabb78e2c06e00044cf197b6c7b4acd3f0ac1636c364d0ceea161e27  src-tauri/src/eval_questions_holdout4.json
b49431a8dc3f307cfc63db26324afba5d0cfaf9a34fdd0966757ede4fa0dddfa  src-tauri/src/eval_questions_holdout5.json
b977357ac0a36e551e872935769ac2efa9f9e84a291054b2f19fe5a9618e7fcc  src-tauri/src/eval_questions_holdout6.json
1b2862ab4faaf71099956b35f7dd2e6aabcf8d46f51ea22b1b48088e1f731933  src-tauri/src/eval_questions_holdout7.json
6f76857009854d2d1f5ab3d5881ae05bc615ddb85ccf546d7188bbe1e4167059  src-tauri/src/eval_questions_holdout8.json
7a03016bbd3d50a8922382c5ea197423ea125e9ee9e817b4f0d718186c5ea9e9  src-tauri/src/eval_questions_holdout9.json
```

- 크기(바이트): classify.rs 95,036 · classify_proto.rs
  83,305 · embed.rs 30,636 · prototype_embeddings.bin
  1,170,456.

## 0.6.1 동결·홀드아웃11 합격 (2026-12-18)

- 경위: 홀드아웃10은 분류기 동결(2026-12-18 11:03 KST) 뒤
  블라인드 독립 작성 96문항 중 문자 n-gram(2~4) TF-IDF 유사도
  게이트(참조 1,172문서 대비 최대 0.5 미만, 탈락 14, 채택분
  최대 0.4828·중앙값 0.2217, 기록 `eval_holdout10_gate.json`)
  통과 82문항 실측 **Top1 73/82(89.0%)·Top3 78/82(95.1%)로
  합격선(90%·97%) 미달**이라 개발셋으로 강등했다.
- 개선: 홀드아웃10 문항은 열람하지 않고 강등 세트 교차검증만으로
  질의 임베딩 선형 프로브(릿지 회귀) 특징을 결합 헤드에 더해
  재학습했다(`classify.rs`·`embed.rs` 주석, 프로브 가중치는
  `prototype_embeddings.bin` 프로브 구간에 동봉, 1,207,432바이트).
  강등 세트 수치는 참고값일 뿐 합격 판정이 아니다.
- 홀드아웃11: 개선 동결(2026-12-18 12:02 KST, `eval.rs`
  frozen_at) 뒤 블라인드 독립 작성 96문항 중 같은 게이트
  (참조 1,254문서, 탈락 17, 채택분 최대 0.4965·중앙값 0.2467,
  기록 `eval_holdout11_gate.json`) 통과 79문항 실측
  **Top1 76/79(96.2%)·Top3 77/79(97.5%)로 합격선(90%·97%)
  통과**. 역할은 FinalGate(판정 세트)이며 평가 화면에 합격
  배지를 표시한다. 이 해시 블록은 0.6.1 통합 시점(측정 뒤)
  기록이라 동결 시점의 사전 증거가 아니라 기록 시점 파일
  상태의 증거다(정직 표기). 측정 뒤 분류기·프로토타입·가중치·
  임베딩 자산은 수정하지 않았다(통합 수정은 버전·문서·화면
  배지·낡은 시험 단언 교정뿐).
- 블라인드 작성 경위(2026-12-18 독립검토 지적으로 사후 기록):
  홀드아웃10·11 후보는 모두 분류기 내부(키워드·프로토타입·가중치)를
  열람하지 말라는 지시를 받은 별도 하위작업자가 분야 코드·라벨
  (24분야)만 받고 작성했다. 후보 파일 시각은 홀드아웃10
  `eval_holdout10_candidates.json` 2026-12-18 11:04:30 KST(동결
  11:03 KST 뒤), 홀드아웃11 `eval_holdout11_candidates.json`
  2026-12-18 12:02:45 KST(동결 12:02 KST 뒤)이며 게이트·채택
  파일은 각각 11:04:57·12:02:53 KST에 만들어졌다. 한계: 이 경위와
  아래 해시 블록은 모두 사후 기록이라, 동결·블라인드 작성 시점의
  사전 증거가 아니라 기록 시점 파일 상태와 당시 작업 지시의
  기록이다. 작성자가 실제로 내부를 보지 않았는지는 파일만으로
  증명할 수 없고, 유사도 게이트가 근접 중복을 기계적으로 거르는
  것이 보완 장치다.
- 게이트 참조 코퍼스·한계(같은 지적 반영): 참조는 기존 평가 문항
  전부(홀드아웃10 712문항·홀드아웃11 794문항) + `classify_proto.rs`
  전체에서 정규식 `"[^"\\]{6,}"` 로 뽑은 한국어 포함 문자열
  460개로, 합계 1,172·1,254문서다. 프로토타입 762문장 전수가
  아니다: 분야 코드 `"math"`(4자)에서 따옴표 짝이 뒤집혀 앞부분
  454문장만 포함되고 뒤쪽 308문장은 누락됐으며 코드·주석 조각
  6개가 섞였다. 재현은 `tools/holdout_gate.py --reproduce 10|11`로
  하며 탈락·채택 수와 채택 집합은 기록과 동일하고 문항별
  max_sim은 최대 0.0004까지 어긋난다(측정 당시 계산 코드
  미보존이라 원인 미확인, 경계 0.5를 넘나드는 문항 없음).
- 민감도(전체 참조 기준, 기록만 하고 세트는 바꾸지 않음): 참조를
  기존 평가 문항 794+프로토타입 762문장 전수=1,556문서로 바꿔
  홀드아웃11 후보를 다시 계산하면(`--sensitivity 11`) 탈락은
  17→18문항, 채택 79문항 중 0.5 이상은 h11c11 1문항(0.5052,
  채택분 최대 0.5052·중앙값 0.2676)뿐이다. h11c11은 Top1·Top3
  모두 정답이라 제외하면 Top1 75/78(96.2%)·Top3 76/78(97.4%)로
  합격선(90%·97%)을 그대로 유지한다. 오답 근거는
  `cargo test holdout11_failures -- --ignored --nocapture`
  (오답 h11c35·h11c86·h11c88). 채택 세트 79문항과 합격 판정은
  이 민감도로 사후 변경하지 않았다.
- gate json 해시 갱신: `eval_holdout10_gate.json`·
  `eval_holdout11_gate.json`에 참조 코퍼스 구성·한계(홀드아웃11은
  민감도 포함) 필드를 2026-12-18 사후 추가해 아래 해시가
  바뀌었다. 기존 수치(per_item·failed_items 등)는 바꾸지 않았다.
- 검증: `sha256sum -c` 형식.

```text
a680cfc955d0109b575adf658a1f6c5e1949d74ee80e458aea65b30ea4e3ed77  src-tauri/src/classify.rs
9658e2872aa7d6716b1a76860d37fb9e22c1b24154fa8810e00ea304f99f0260  src-tauri/src/classify_proto.rs
0b832c3de7e818bfe0fd373f9dc7cbe7331114a9c4a0a1d03b5a6bc40686e5bb  src-tauri/src/embed.rs
4c49261f8b86f4d68fb02b6449dca3be836edc91c973135e8260289f4deabb55  src-tauri/resources/model/prototype_embeddings.bin
a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e  src-tauri/resources/model/model_quint8_avx2.onnx
4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f  src-tauri/resources/model/tokenizer.json
233ae05aba465ba2053e7d0a58df920d0bdf335e6fc070da8a7449e9fdaae6fd  src-tauri/src/eval_questions.json
bb21ebcb33b5768075431be917439f6e3cc167bdbaf46786434e23873e0193db  src-tauri/src/eval_questions_holdout.json
df953ff454054e534d5a6881cc7dd7e8e5d4284fb2ea7d1d9de39da63d2afff7  src-tauri/src/eval_questions_holdout2.json
5eaa9bf5a0d2bc2b33633b8029b146f0e2dca58df78f9464e97ad9c2cdbba4ca  src-tauri/src/eval_questions_holdout3.json
61a73607fabb78e2c06e00044cf197b6c7b4acd3f0ac1636c364d0ceea161e27  src-tauri/src/eval_questions_holdout4.json
b49431a8dc3f307cfc63db26324afba5d0cfaf9a34fdd0966757ede4fa0dddfa  src-tauri/src/eval_questions_holdout5.json
b977357ac0a36e551e872935769ac2efa9f9e84a291054b2f19fe5a9618e7fcc  src-tauri/src/eval_questions_holdout6.json
1b2862ab4faaf71099956b35f7dd2e6aabcf8d46f51ea22b1b48088e1f731933  src-tauri/src/eval_questions_holdout7.json
6f76857009854d2d1f5ab3d5881ae05bc615ddb85ccf546d7188bbe1e4167059  src-tauri/src/eval_questions_holdout8.json
7a03016bbd3d50a8922382c5ea197423ea125e9ee9e817b4f0d718186c5ea9e9  src-tauri/src/eval_questions_holdout9.json
c92a5ed304c86fc1ba016653b8c15cfa8250912eedc766fea58220cadb0d6823  src-tauri/src/eval_questions_holdout10.json
ee4aaf5b89f4553c5c31fa7c2d3fadc0d1a314d0e2574492f7af674a21bf6e6e  src-tauri/src/eval_questions_holdout11.json
00f763d1bf9b3a14d8bec5fa5205c6d829628d90cf0775815688c15b65eab0ad  eval_holdout10_candidates.json
3eedc33f636aeea9249fb82c1a7a18850c6e7c808ad75a9c7e565d4841c4c560  eval_holdout10_gate.json
b9182f4748999c22b8c6f9803e7152e61a542c0364c4e6dc9b3b79dc1786125b  eval_holdout11_candidates.json
f0d1179e37779e111b719962679a54f1dfe6ee8982ad317b24f19b0eb3776659  eval_holdout11_gate.json
```

- 크기(바이트): classify.rs 108,585 · classify_proto.rs
  83,305 · embed.rs 38,980 · prototype_embeddings.bin
  1,207,432 · eval_questions_holdout10.json 14,933 ·
  eval_questions_holdout11.json 15,429.

## 0.6.2 재기록 (분류기 무수정, embed 해시 검증만 추가, 2026-12-18)

- 변경: `embed.rs`에 모델·토크나이저·VC 런타임 DLL 10종
  SHA-256 런타임 대조를 추가했다(보안 감사 L2, 불일치 시
  3층만 비활성화). 분류 로직·프로토타입·가중치·임베딩 자산·
  평가 문항은 수정하지 않았으며, 아래 블록에서 이전 0.6.1
  블록과 달라진 파일은 `embed.rs` 1개뿐이다(나머지 21건 동일).
  홀드아웃11 합격 판정(76/79·77/79)은 그대로다.
- 평가 문항 분리(0.6.2): `eval.rs`/`build.rs` cfg 게이트로
  프로덕션 릴리스 빌드에서 문항 JSON 내장을 제외했다. 문항
  파일 자체는 무수정이라 해시는 동일하다.
- 검증: `sha256sum -c` 형식(아래 22건).

```text
a680cfc955d0109b575adf658a1f6c5e1949d74ee80e458aea65b30ea4e3ed77  src-tauri/src/classify.rs
9658e2872aa7d6716b1a76860d37fb9e22c1b24154fa8810e00ea304f99f0260  src-tauri/src/classify_proto.rs
85b53fcad919bb1b784b924cf323cb606f915a38ee0140ce696179ac43f49fa9  src-tauri/src/embed.rs
4c49261f8b86f4d68fb02b6449dca3be836edc91c973135e8260289f4deabb55  src-tauri/resources/model/prototype_embeddings.bin
a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e  src-tauri/resources/model/model_quint8_avx2.onnx
4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f  src-tauri/resources/model/tokenizer.json
233ae05aba465ba2053e7d0a58df920d0bdf335e6fc070da8a7449e9fdaae6fd  src-tauri/src/eval_questions.json
bb21ebcb33b5768075431be917439f6e3cc167bdbaf46786434e23873e0193db  src-tauri/src/eval_questions_holdout.json
df953ff454054e534d5a6881cc7dd7e8e5d4284fb2ea7d1d9de39da63d2afff7  src-tauri/src/eval_questions_holdout2.json
5eaa9bf5a0d2bc2b33633b8029b146f0e2dca58df78f9464e97ad9c2cdbba4ca  src-tauri/src/eval_questions_holdout3.json
61a73607fabb78e2c06e00044cf197b6c7b4acd3f0ac1636c364d0ceea161e27  src-tauri/src/eval_questions_holdout4.json
b49431a8dc3f307cfc63db26324afba5d0cfaf9a34fdd0966757ede4fa0dddfa  src-tauri/src/eval_questions_holdout5.json
b977357ac0a36e551e872935769ac2efa9f9e84a291054b2f19fe5a9618e7fcc  src-tauri/src/eval_questions_holdout6.json
1b2862ab4faaf71099956b35f7dd2e6aabcf8d46f51ea22b1b48088e1f731933  src-tauri/src/eval_questions_holdout7.json
6f76857009854d2d1f5ab3d5881ae05bc615ddb85ccf546d7188bbe1e4167059  src-tauri/src/eval_questions_holdout8.json
7a03016bbd3d50a8922382c5ea197423ea125e9ee9e817b4f0d718186c5ea9e9  src-tauri/src/eval_questions_holdout9.json
c92a5ed304c86fc1ba016653b8c15cfa8250912eedc766fea58220cadb0d6823  src-tauri/src/eval_questions_holdout10.json
ee4aaf5b89f4553c5c31fa7c2d3fadc0d1a314d0e2574492f7af674a21bf6e6e  src-tauri/src/eval_questions_holdout11.json
00f763d1bf9b3a14d8bec5fa5205c6d829628d90cf0775815688c15b65eab0ad  eval_holdout10_candidates.json
3eedc33f636aeea9249fb82c1a7a18850c6e7c808ad75a9c7e565d4841c4c560  eval_holdout10_gate.json
b9182f4748999c22b8c6f9803e7152e61a542c0364c4e6dc9b3b79dc1786125b  eval_holdout11_candidates.json
f0d1179e37779e111b719962679a54f1dfe6ee8982ad317b24f19b0eb3776659  eval_holdout11_gate.json
```

- 크기(바이트): embed.rs 43,651 (그 외 위 0.6.1 절과 동일).

## 0.6.6 통합 기록 (2026-12-18)

- embed.rs만 변경: 프로토타입 파일 길이 상한·고정 SHA-256 대조·
  NaN/±Inf 거부 추가(검증 실패 시 분류 3층만 비활성화). 분류
  로직·프로토타입·가중치·임베딩 자산·평가 문항은 무수정이며,
  위 22건 중 나머지 21건 해시 동일을 `sha256sum -c`로 확인했다.
- embed.rs 새 해시: `b87442dc3e44efb8cd834522cfc612fc2a6ddce575836e790199fca7a8db75e9`
  (51,068바이트). 홀드아웃11 합격 판정(76/79·77/79)은 그대로다.
