# PickZero 1차 본편 IPC 계약 (통합 기준. 변경 시 이 문서·구현·테스트를 함께 갱신)

> 이름 변경(0.6.4, 2026-12-18): 기존 freeaihub.org 서비스와 충돌해 제품명을 FreeAIHub에서 PickZero로 바꿨습니다. 호환성을 위해 내부 식별자는 유지합니다: Tauri identifier `com.freeaihub.app`, keyring 서비스명 `FreeAIHub`, DB 파일명 `freeaihub.db`, 환경변수 `FREEAIHUB_*`, 빌드 cfg `freeaihub_*`, localStorage 키 `freeaihub.developer_mode`, 스키마 `$id`(`freeaihub.local`). 바꾸면 기존 사용자 키·데이터가 유실될 수 있습니다.
Tauri2+TypeScript, frontendDist=../dist, withGlobalTauri=true, invoke via window.__TAURI__.core.invoke
명령(전부 snake_case, 성공=데이터, 실패=Err("CODE:한국어메시지")):
- app_get_info() -> {version, os, mock, manifest_warning?} // manifest_warning은 매니페스트 파싱·검증 실패 시 폴백 경고(정상 시 null)
- provider_list() -> [{id,name,note,key_url,base_url,model,connected,last4,conditional,local,disabled_reason,cooldown_until,today_count,rpd_limit,warnings[]}] // warnings는 매니페스트 경고 코드(auto-charge-risk 등, 0.5.2)
- provider_set_key({provider, key, base_url?, model?, billing_confirm?}) -> {connected:true,last4}  // 키 원문 반환 금지, keyring 저장. 로컬(ollama) 외 업체는 billing_confirm=true 없으면(생략 포함) BILLING_CONFIRM_REQUIRED로 저장 차단. 확인 내용은 ① 결제수단 없음 확인 또는 ② 결제수단 있음/필수(Cerebras 등)라 과금 상한·알림 설정 확인
- provider_delete_key({provider}) -> {connected:false}
- provider_test({provider, confirm?}) -> {ok,latency_ms,model,message} // mock이면 모의, 조건부(cerebras/custom)는 confirm 없으면 COST_GUARD_BLOCKED, 비활성·쿨다운·rpd 초과 시 재호출 없이 ok:false
- classify({prompt}) -> {code,label,confidence,tags[],evidence[]}
- route_preview({prompt, specialty?}) -> {specialty,label,tags,candidates:[{provider,name,model,score,connected,excluded_reason?}]}
- chat_send({prompt, specialty?, mode:"auto"|"compare", confirm:bool, attachments?:[{name,text}], sensitive_confirm?, conversation_id?}) // conversation_id를 주면 메모리 대화 세션으로 이어 보낸다(본문 DB 미저장, 0.6.0) // attachments 본문은 기록에 저장하지 않음. 민감정보 감지 시 sensitive_confirm=true 없으면 SENSITIVE_CONFIRM_REQUIRED로 전송 차단 -> {specialty,label,tags,attempts:[{provider,name,model,status,message,latency_ms}],answers:[{provider,name,model,text,latency_ms}]}
  auto=최대4후보 순차전환 60초타임아웃, compare=연결전부(confirm 필수), 조건부(cerebras/custom) 포함 시 confirm 필수
- quota_get() -> [{provider,name,today_count,rpd_limit,percent,disabled_reason,cooldown_until,reset_note,rpm_limit?,rpm_used?,tpm_limit?,tpm_used?,monthly_limit?,monthly_used?,tpd_limit?,tpd_used?,neurons_limit?,limit_note?,manifest_warning?,warning}] // ?는 정보 없으면 null. limit_note는 자체 상한·공식 미공개 등 한도 근거 설명, warning은 한도 임박 표시
- history_list() -> [{id,ts,specialty,provider,model,status,preview}] // 본문 기본 미저장, preview는 분야/모델 메타
- history_delete({id?}) -> {deleted} // id 없으면 전체
- settings_get() -> {theme,save_body,mock_mode,privacy_first,developer_mode}
- settings_set({theme?,save_body?,mock_mode?,privacy_first?,developer_mode?}) -> settings // developer_mode는 개발자 모드(평가·모의·MCP 표시, 기본 꺼짐) 백엔드 DB 저장(0.6.0)
- fields_list() -> [{code,label}] // 24분야 코드·라벨, 원본은 classify::FIELDS 하나(0.6.0). 화면은 이 응답으로 내장 폴백 표를 교체
업체 11: gemini,groq,openrouter,cloudflare,nvidia,sambanova,glm,cohere,cerebras(조건부),ollama(로컬,키선택),custom(조건부)
비용가드: base_url 호스트 고정(업체별 공식 호스트 정확 일치, custom만 임의 공개 https+confirm(로컬·사설·예약 표기 차단: localhost·*.localhost·127/8·127.1·0.0.0.0·사설망·[::1]·[::ffff:127.0.0.1] 등), ollama는 localhost/127.0.0.1만, userinfo·쿼리·프래그먼트 거부, 저장·호출 시 재검사),
 모델은 접두사·접미사 계열 규칙이 아니라 업체별 정확 일치 허용목록만 통과(guard.rs exact_allow = 매니페스트 allowModels, 테스트 대조):
 gemini=gemini-3.5-flash-lite, groq/nvidia/cerebras=openai/gpt-oss-120b(cerebras는 gpt-oss-120b), cloudflare=@cf/openai/gpt-oss-120b(+계정ID 자리표시자 차단),
 sambanova=gpt-oss-120b|gemma-4-31B-it, glm=glm-4.7-flash|glm-4.5-flash|glm-4.6v-flash(Flash 전부 무료 아님, 유료 glm-5.3-flash 명시 차단), cohere=command-a-03-2025,
 openrouter 업체 칸만 openrouter/free|<업체>/<모델>:free, custom=전 업체 정확 허용목록 합집합|openrouter/free만(임의 <업체>/<모델>:free 차단),
 ollama=로컬 모델만 허용하되 클라우드 모델명(:cloud 접미사·-cloud 접미사) 명시 차단(별칭·프록시 경유 클라우드는 탐지 불가), custom/cerebras confirm 없으면 COST_GUARD_BLOCKED, max_tokens=4096.
 허용목록을 통과해도 결제수단 등록 계정은 한도 초과·정책 변경 시 과금될 수 있고 프로그램은 계정 결제 상태를 알 수 없다(auto-charge-risk 경고, 매니페스트 폴백 시에도 유지)
402=즉시비활성,429=60초쿨다운,401/403=비활성. 실제 키 호출 금지(테스트는 mock/단위시험만)
분야24 코드: code:generate,code:debug,code:review,code:explain,game:design,game:content,game:art-prompt,
 writing:blog,writing:devlog,writing:edit,research:fact,research:compare,research:price,summary:doc,
 summary:meeting,translate,math,data:table,plan:multi,qa:knowledge,qa:quick,creative:story,vision:image,general
보조태그: long,private,urgent,tool,korean

## 3단계 추가 (0.3.0)
- onboarding_get() -> {done,step}; onboarding_set({done?,step?}) -> {done,step}
- eval_run() -> {version,total,top1,top3,top1_percent,top3_percent,by_category[],failures[],holdout_total,holdout_top1,holdout_top3,holdout_top1_percent,holdout_top3_percent,holdout2_total,holdout2_top1,holdout2_top3,holdout2_top1_percent,holdout2_top3_percent,holdout3_total,holdout3_top1,holdout3_top3,holdout3_top1_percent,holdout3_top3_percent,holdout4_total,holdout4_top1,holdout4_top3,holdout4_top1_percent,holdout4_top3_percent,holdout5_total,holdout5_top1,holdout5_top3,holdout5_top1_percent,holdout5_top3_percent,holdout6_total,holdout6_top1,holdout6_top3,holdout6_top1_percent,holdout6_top3_percent,holdout7_total,holdout7_top1,holdout7_top3,holdout7_top1_percent,holdout7_top3_percent,holdout8_total,holdout8_top1,holdout8_top3,holdout8_top1_percent,holdout8_top3_percent,holdout9_total,holdout9_top1,holdout9_top3,holdout9_top1_percent,holdout9_top3_percent} // 개발 120문항+홀드아웃1·2·3·4·5 각 60문항(전부 개발셋 강등, 참고값; 홀드아웃5는 0.4.0 실측 Top1 48/60·Top3 52/60으로 합격선 미달 뒤 강등, 0.5.0 참고 측정 49/60·56/60)+홀드아웃6 60문항(개발셋 강등, 참고값)+홀드아웃7 60문항(0.5.1 동결 후 독립 작성, 미달 뒤 개발셋 강등)+홀드아웃8 86문항(개발셋 강등)+홀드아웃9 86문항(개발셋 강등, 참고값. 처음 보는 문항 측정 Top1 87.2%·Top3 94.2% 미달 뒤 재학습 포함). API 호출 없음
- memory_get() -> {corrections:[{id,from_code,to_code,from_label,to_label,count,updated_at}],preferences:[{code,label,weight,updated_at}]}; memory_correct({from_code,to_code}) -> correction 항목 1건(위 corrections 원소와 같은 모양); memory_delete({id?}) -> {deleted} // id 없으면 전체 삭제 후 deleted=삭제된 수정 기록 수; memory_clear() -> {deleted_corrections,deleted_preferences}
  본문 저장 금지(코드 쌍+횟수만), 수정 3회 이상 시 classify 자동 반영
- mcp_list() -> [{id,name,description,allowed,verified,blocked_reason}]; mcp_set_allowed({id,allowed}) -> 갱신된 항목 1건(mcp_list 원소와 같은 모양)
  기본 차단, 미검증 허용 거부(MCP_UNVERIFIED), 실연결·실행 없음
- 자동업데이트: 없음(0.6.0에서 빈 updater 설정 제거, 서명키 없음)

## 0.5.2 추가 (2026-12-18)
- ollama_detect() -> {running,models[],version?,message?,mock} // 127.0.0.1:11434 /api/tags 조회(타임아웃 2초, 외부 호출 없음), 실패 시 Err가 아니라 running:false+message. 모의 모드는 mock:true 모의 결과
- provider_list 항목에 warnings[] 추가 // 매니페스트 warnings 코드(auto-charge-risk 등)를 업체 화면에 표시
- 자동 전환(auto·스트리밍)은 조건부 업체(cerebras/custom)를 confirm이 있어도 후보에서 제외. 수동 사용은 동시 비교(compare, confirm 필수)와 provider_test(confirm 필수)로만 유지
- 자동업데이트·서명: 당시에는 빈 구조만 유지(0.6.0에서 제거). 실배포·서명키 생성 금지. 설치파일은 미서명

## 0.5.2 독립검토 FAIL 수정 (2026-12-18)
- 허위·구식 문구 교체: GLM "Flash 모델 무료"·OpenRouter 단정·옛 계열 허용규칙 문구를 현행 정확 허용목록·과금 가능성과 일치하게 교체(providers.rs allow_prefixes 잔존 데이터 삭제).
- custom `:free` 우회 차단: 임의 `<업체>/<모델>:free`는 custom에서 차단하고 정확 허용목록 합집합·`openrouter/free`만 통과.
- 결제 확인 강제: provider_set_key에 billing_confirm 인자 추가(위 참조). 화면 문구는 결제수단 없음 확인 OR 결제수단 필수 업체는 상한·알림 설정 확인으로 분리.
- custom 로컬·사설 호스트 표기 확장 차단, 매니페스트 폴백 시 auto-charge-risk(및 cerebras payment-method-required) 경고 유지.

## 0.5.3 추가 (2026-12-18)
- skill_list({root}) -> {root,skills:[{id,title,description,size_bytes,sensitive_labels[],blocked_reason}],truncated} // 로컬 폴더 SKILL.md 제목·설명만(점진공개), 스크립트 실행 없음, 경로 탈출·심볼릭 거부, 64KB 상한
- skill_read({root,id}) -> {id,title,description,body,size_bytes,sensitive_found:[{kind,label}]} // 선택 본문만, 첨부 경로로 전송 전 민감정보 검사 경유, history 본문 미저장
- eval_run 응답에 holdout8_*, holdout9_* 필드 추가 // 홀드아웃8·9 개발셋 강등(홀드아웃9 측정 87.2%/94.2% 미달 뒤 재학습 포함, 참고값)
- chat_stream_start({prompt,specialty?,confirm,attachments?,sensitive_confirm?,conversation_id?}) -> {request_id} // SSE 스트리밍, 부분수신 후 자동전환 금지. sensitive_confirm 규칙은 chat_send와 동일
  이벤트 chat-stream 페이로드: {request_id,type:"delta"|"attempt"|"done"|"error",provider?,text?,message?,specialty?,label?} // provider는 화면 표시용 업체명, error의 message는 "CODE:한국어메시지"
- chat_cancel({request_id}) -> {cancelled} // 부분답변 유지
- sensitive_scan({prompt}) -> {found:[{kind,label}]} // 종류만, 원문 조각 반환 금지
- 명령 총 28개(0.5.3 기준)

## 0.6.0 문서·CI 정합 (2026-12-18, 레인 E)
- 당시 명령 총 28개 유지(추가·삭제 없음). 위 목록을 실제 구현(commands.rs 인자,
  types.rs·eval.rs·memory.rs·mcp.rs·skills.rs 반환 구조)과 대조해 누락을
  보완했다: app_get_info.manifest_warning, provider_list.warnings,
  chat_send·chat_stream_start의 attachments·sensitive_confirm,
  quota_get 확장 필드, eval_run holdout8·9 필드, memory·mcp 반환 모양,
  chat-stream 이벤트 페이로드(attempt 포함).
- 일치 검사: `bash app/tools/check_contract.sh`가 lib.rs 등록·commands.rs
  함수·permissions·capabilities·이 문서(명령·인자 등장)·프론트 invoke·
  버전 표기를 기계 대조한다. 명령·인자를 바꾸면 이 문서와 검사 통과를
  함께 확인할 것(CI linux·windows 잡 모두 실행).
- 자동업데이트 빈 설정(plugins.updater endpoints=[] pubkey="",
  bundle.createUpdaterArtifacts=false)은 동작하지 않는 죽은 설정이라
  제거를 권고한다. 구조와 이유는 design/현재구조.md "업데이트" 절.

## 0.6.0 통합 (2026-12-18)
- fields_list() 추가: 24분야 코드·라벨을 classify::FIELDS 원본에서
  내려준다. commands·lib 등록·permissions·capabilities·프론트
  invoke까지 일치하며 명령 총 29개다.
- settings에 developer_mode 필드 추가(기본 꺼짐, DB 저장).
  settings_set({developer_mode})로 저장하고 settings_get으로 읽는다.
- tauri.conf.json 빈 updater 설정(plugins.updater·
  bundle.createUpdaterArtifacts) 제거. 업데이트를 실제로 도입할
  때만 서명키·배포 주소와 함께 다시 넣는다.
- 라우팅 측정 기록: 시도마다 routing_log에 분야·후보·선택 업체·
  지연·성공 여부·HTTP 상태를 남긴다(본문·키 미저장). 보존기간
  400일, 시작 시 정리. (아래 독립검토 수정 절에서 측정 완성)
- eval 버전 eval-v1.7(홀드아웃10·11 추가 반영). 홀드아웃10은
  측정(73/82·78/82 미달) 뒤 개발셋 강등, 홀드아웃11(판정 세트)은
  76/79·77/79로 합격선 통과(아래 0.6.1 절).

## 0.6.0 독립검토 FAIL 수정 (2026-12-18)
- 명령 총 31개: routing_stats·conversation_clear 추가(아래).
- eval 역할 강등: 홀드아웃9 role FinalGate→Development. 현재
  final_gate 세트는 없으며(전부 개발셋 참고값), 합격 판정은 새
  홀드아웃10 측정 전까지 보류한다. 화면도 합격 배지 없이
  "합격 판정 보류"로 표시한다.
- routing_stats({days?}) -> {total,questions,questions_today,succeeded,failed,success_rate,avg_latency_ms,avg_confidence,by_provider[],by_specialty[],by_status[],by_day[]} // days는 오늘 포함 1~400일(기본 7). questions는 서로 다른 request_id 수, questions_today는 오늘(UTC) 질문 수, by_day[]는 {day,questions,attempts,succeeded}. 개발자 모드 꺼짐이면 DEVELOPER_MODE_REQUIRED
- conversation_clear({conversation_id?}) -> {cleared,conversation_id} // 메모리 대화 세션 삭제(새 대화 시 화면이 옛 id로 호출). 생략하면 전부 삭제. 본문은 원래 DB에 없음
- 라우팅 측정 완성(DB 스키마 v3): routing_log에 request_id(질문 단위
  식별자, 같은 질문 시도 공유)·provider(시도 업체)·model·score·
  status(mock|blocked|failed|success) 추가. 확신도는 분류 실제값,
  candidates_json은 후보 전체 순서, chosen_provider는 성공 시만
  채운다(실패·차단·모의 실패는 null, v2 옛 실패 행도 마이그레이션에서
  provider로 옮기고 chosen을 비움). 시도 전 차단(연결 없음 등)도
  provider 없는 blocked 1건으로 남겨 하루 질문 수에서 빠지지 않는다.
  provider_test도 같은 표에 기록한다(specialty=provider_test,
  확신도 null, 차단 포함). 본문·키 미저장, 보존 400일 유지.
- 백엔드 개발자 모드 게이트: eval_run·mcp_set_allowed·routing_stats와
  settings_set의 mock_mode 설정은 DB developer_mode가 꺼져 있으면
  DEVELOPER_MODE_REQUIRED로 거부한다(mock_mode는 같은 호출에서
  developer_mode=true를 함께 켜면 허용). 개발자 모드를 끄면
  mock_mode도 함께 꺼진다. FREEAIHUB_MOCK 환경변수는 0.6.2부터
  릴리스 빌드에서 개발자 모드가 꺼져 있으면 무효다(개발 빌드만
  단독 허용, 아래 0.6.2 절).
- 당시 보류였던 모의 번들·평가 문항 동봉 분리는 0.6.2에서
  완료했다(아래 0.6.2 절: prod dist mock.js 제외, 릴리스
  실행파일 평가 문항 제외).

## 구조화 오류·IPC 타입 대조 (0.6.0 보류항목 레인 C)
- 오류 규약은 기존 `Err("CODE:한국어메시지")` 문자열 유지(프론트가 접두사
  코드로 분기 중: 확인 재시도·폴백 금지·취소 판정). 코드 목록 단일 원본은
  `src-tauri/src/error.rs`의 `ERROR_CODES`(28개)이며 `src/contract.ts`의
  `ERROR_CODES`·`IpcErrorCode`·`parseIpcError`가 같은 집합을 미러링한다.
  새 코드 추가 시 error.rs·contract.ts·이 문서를 함께 갱신한다.
- IPC 타입은 0.6.2에서 생성본+관대 계약 이중 구조다(아래
  0.6.2 절). 당시 "자동생성하지 않는다·30쌍·경고 7건" 기록은
  현행 생성본 46쌍·경고 0건으로 대체됐다.

## 0.6.1 통합 (2026-12-18)
- 버전 0.6.1 전수 동기화: tauri.conf.json·Cargo.toml/lock·
  src/package.json/lock·src/contract.ts APP_VERSION
  (check_contract 버전 4곳 일치 검사 통과). 명령 총 31개 유지.
- eval 판정 확정: 홀드아웃10(블라인드 96문항 중 유사도 게이트
  통과 82문항)은 Top1 73/82(89.0%)·Top3 78/82(95.1%)로
  합격선(90%·97%) 미달이라 Development(개발셋 강등, 참고값).
  문항 미열람·강등 세트 교차검증만으로 임베딩 선형 프로브
  특징을 더해 재학습·동결한 뒤, 홀드아웃11(블라인드 96문항 중
  게이트 통과 79문항)이 FinalGate이며 Top1 76/79(96.2%)·
  Top3 77/79(97.5%)로 합격선 통과. 평가 화면은 판정 세트
  수치로 합격/미달 배지를 표시한다(모의 결과는 판정 제외).
  동결 해시·게이트 수치는 CLASSIFIER_FREEZE_HASHES.md 0.6.1 절.
- 단일실행: tauri-plugin-single-instance 2.5.5(Cargo.lock 고정).
  두 번째 실행은 기존 창을 앞으로 가져온다.
- 오류코드 단일원본: error.rs ERROR_CODES(28개)가 원본이고
  contract.ts가 미러링하며, mock.ts의 MCP 코드도
  MCP_UNVERIFIED로 수정됐다(옛 MCP_NOT_VERIFIED 불일치 해소).
  `python3 app/scripts/check_ipc_types.py`가 타입 30쌍·오류코드
  등록/사용을 대조한다(경고 7건은 화면 미사용 필드).

## 0.6.2 통합 (2026-12-18)

- 버전 0.6.2 전수 동기화: tauri.conf.json·Cargo.toml/lock·
  src/package.json/lock·src/contract.ts APP_VERSION
  (check_contract 버전 4곳 0.6.2 일치). 명령 총 31개 유지.
- IPC 타입 생성: `app/scripts/gen_ipc_types.py`가 Rust 원본에서
  `src/ipc.generated.ts`(구조체 46개+열거형 1개, 엄격 1:1 미러)를
  생성한다. `src/contract.ts`는 이름 축약·구버전/모의 대비 선택
  필드를 유지하는 화면용 관대 계약이며, `ERROR_META`(28개 코드
  전수 hint/retryable/action)+`parseIpcError` 구조화 오류를
  제공한다. main.ts의 friendlyError·errorCode·cleanCodeMessage가
  parseIpcError를 경유하고, 전용 안내가 없는 코드는 ERROR_META
  hint를 함께 표시한다. `python3 app/scripts/check_ipc_types.py`가
  생성본 최신성·46쌍 필드 대조·오류 코드 등록/사용처(src/**/*.rs
  전수, chat/call.rs HTTP 튜플 포함)를 기계 대조하며 현행 결과는
  PASS(경고 0건, 등록 28개·Rust 사용 28개)다.
- 모의 번들 분리: 프로덕션 프론트 빌드(`npm run build`)는
  `mock.js`·소스맵을 dist에서 제외하고 남아 있으면 실패한다.
  설치파일에 모의 코드가 들어가지 않으며, 미리보기·캡처는
  `npm run build:dev`로 mock 포함 dist를 따로 만든다.
- 평가 문항 분리: `eval_questions*.json` 12개(165,354바이트)는
  개발(debug_assertions)·시험(cfg(test)) 빌드와 빌드 때
  `FREEAIHUB_INCLUDE_EVAL=1`을 명시한 릴리스에서만
  include_str!로 내장된다(build.rs cfg 게이트). 프로덕션 NSIS
  빌드는 문항 없이 나가고, 그 설치본에서 개발자 모드 평가
  화면은 전 세트 문항 0을 받아 "평가 문항이 포함돼 있지
  않습니다"를 표시한다(합격선 미달 오표시·크래시·빈 화면 없음).
  eval_run 계약(응답 모양·개발자 모드 게이트)은 그대로다.
  문항 파일·분류기·가중치는 무수정(동결 해시 0.6.2 재기록 절).
- 보안 감사 낮음 4건 수정(내부 보안 감사 기록, 공개 트리 제외):
  ① FREEAIHUB_MOCK 환경변수는 릴리스에서 개발자 모드 없이
  모의를 켜지 못한다(개발 빌드만 단독 허용).
  ② 모델·토크나이저와 동봉 VC 런타임 DLL 10종(있을 때만)을
  로드 전에 SHA-256 대조하고 불일치 시 분류 3층만 끈다.
  실행파일 직접 임포트 VC DLL은 OS 로더가 먼저 불러올 수 있어
  사전 검증 범위 밖이다(가능 범위 검증).
  ③ ollama_detect 감지 목록에서 클라우드 모델(:cloud/-cloud)을
  백엔드에서 제외하고, 화면 칩도 이중으로 걸러 표시·선택을
  차단한다(제외 개수만 안내). 저장·호출 가드는 기존 그대로다.
  ④ app/.gitignore에 .tmp/ 추가.
