# PickZero 1차 본편 IPC 계약 (통합 기준. 변경 시 이 문서·구현·테스트를 함께 갱신)

> 이름 변경(0.6.4, 2026-12-18): 기존 freeaihub.org 서비스와 충돌해 제품명을 FreeAIHub에서 PickZero로 바꿨습니다. 호환성을 위해 내부 식별자는 유지합니다: Tauri identifier `com.freeaihub.app`, keyring 서비스명 `FreeAIHub`, DB 파일명 `freeaihub.db`, 환경변수 `FREEAIHUB_*`, 빌드 cfg `freeaihub_*`, localStorage 키 `freeaihub.developer_mode`, 스키마 `$id`(`freeaihub.local`). 바꾸면 기존 사용자 키·데이터가 유실될 수 있습니다.
Tauri2+TypeScript, frontendDist=../dist, withGlobalTauri=true, invoke via window.__TAURI__.core.invoke
명령(전부 snake_case, 성공=데이터, 실패=Err("CODE:한국어메시지")):
- app_get_info() -> {version, os, mock, mock_env, manifest_warning?, classifier_degraded, db_repair_warning?} // mock은 전체 모의(DB 설정 또는 환경변수), mock_env는 환경변수(FREEAIHUB_MOCK)로 지금 켜진 모의만 분리한 값으로 화면 모의 토글 잠금·사유 표시에 쓴다(AM2+BZ2) // manifest_warning은 매니페스트 격리·폴백·verifiedAt 30일 재확인 배너(정상 시 null, 30일 경고는 차단 아님). classifier_degraded는 분류 모델 로드 실패로 규칙층만 동작 중이면 true(로드 성공 여부 플래그만, 워밍업 전에는 false일 수 있어 화면이 잠시 뒤 재확인). db_repair_warning은 시작 자가복구(부분 스키마 중복 병합·유일 인덱스 생성) 실패 항목 배너 문구로 정상 시 null이며, 실패해도 조회·전송은 계속 쓸 수 있다(EM2)
- provider_list() -> [{id,name,note,key_url,base_url,model,default_base_url,default_model,base_url_saved,model_saved,connected,last4,key_state,conditional,local,disabled_reason,cooldown_until,today_count,rpd_limit,rpd_used,rpd_limit_is_self_cap,rpd_limit_origin,manifest_warning,manifest_notice,warnings[],excluded_kind,excluded_reason}] // excluded_kind는 지금 호출 불가 종류 코드(not_connected|disabled|cooldown|quota_exceeded|guard_blocked|needs_confirm|manifest_fallback, 호출 가능이면 null)이고 excluded_reason은 사유 문구(호출 가능이면 null)다. 홈·비교 화면 전송 가능 판정과 비교 2개 게이트는 이 종류 하나로 통일한다(자동=null만, 비교=null+needs_confirm만). warnings는 매니페스트 경고 코드(auto-charge-risk 등, 0.5.2). cooldown_until은 만료 시 null(전달 전 단일 지점에서 거름, 화면은 내 PC 시간대로 변환 표시). rpd_limit은 자체 상한 포함 유효 한도(차단 상태 0), rpd_used는 경계 적용 일간 사용량(사전검사·한도 화면·메뉴 합산 단일 기준), rpd_limit_is_self_cap은 자체 상한 표시(rpd_limit_origin=self_cap과 동일 판정). rpd_limit_origin은 하루 한도 근거(official|self_cap|conservative|unknown|not_applicable)로 한도 화면 quota_get과 같은 판정 원본이라 카드·한도 화면 표기가 일치하고, manifest_warning은 그 업체의 격리·폴백 배너(전역 폴백이면 전 행, 정상 시 null, 한도 화면과 같은 판정)이고, manifest_notice는 verifiedAt 30일 초과 재확인 고지(차단 아님, 정상 시 null)로 격리 경고와 분리해 카드·마법사가 폴백 차단으로 오표시하지 않는다(RQ 결함1). 로컬 업체는 폴백·격리에서도 warnings에 auto-charge-risk를 받지 않는다(cloud-model-blocked로 표시, id 기준 이중 차단). 폴백에서도 warnings·reset_kind 표기는 코드 폴백표로 유지된다. default_base_url/default_model은 매니페스트 기본값(custom은 빈 문자열), base_url_saved/model_saved는 주소·모델이 DB 저장값인지 기본값인지 구분하는 표시용 플래그다. key_state는 keyring 실존과 DB 연결 표시의 일치 상태(saved|missing|orphan|mismatch|none|unknown, EA2)로, missing·unknown·mismatch면 connected=false·excluded_kind=not_connected로 표시하고 orphan은 연결 해제로 고아 키를 지울 수 있다. 목록은 업체별 설정 락 안에서 DB 메타와 키 판정을 한 스냅샷으로 읽으며, 판정은 존재·끝자리만 확정한다(Windows keyring API는 존재 확인 전용 호출이 없어 전문을 수신할 수밖에 없으므로 수신 즉시 수동 소거하고 판정만 남긴다). 빈 문자열 키는 실존이 아니며, 표시 끝자리와 실제 키 끝자리가 다르면 mismatch다. 키 없는 ollama 연결도 저장소 읽기 실패면 unknown으로 분리해 connected=false로 표시하고 확인 뒤 저장·강제 해제 경로를 연다(EL2, 고아 키 은폐 차단). 송신 local은 로컬 판정 정본(id=ollama만)이라 격리 중에도 ollama만 true이며, conditional은 정본 freeTier=conditional 업체만 true이고 격리는 manifest_warning·excluded_kind(manifest_fallback)로 따로 표시한다. 제외 우선순위는 manifest_fallback > not_connected > guard_blocked > disabled > cooldown > quota_exceeded > needs_confirm이다. 모의 모드에서는 실제 저장소를 읽지 않고 DB 표시만으로 정하되 last4는 ****로 가려 보낸다. 8자 이하 짧은 키의 last4는 끝자리를 드러내지 않게 ****로 가리고, 구 DB에 남은 임의 길이 last4는 열 때·읽을 때·표시할 때 ****로 가려 전량 표시하지 않는다(짧은 키 표시 교정은 목록 조회 때 DB에도 반영)
- provider_set_key({provider, key, base_url?, model?, billing_confirm?, force?, expected_last4?, expected_key_state?}) -> {connected:true,last4,verified}  // 키 원문 반환 금지, keyring 저장. 로컬(ollama) 외 업체는 billing_confirm=true 없으면(생략 포함) BILLING_CONFIRM_REQUIRED로 저장 차단. 확인 내용은 ① 결제수단 없음 확인 또는 ② 결제수단 있음/필수(Cerebras 등)라 과금 상한·알림 설정 확인. 입력 검증: key 4096바이트 이하·공백/제어/서식(Cf) 문자 금지, base_url 2048바이트 이하·같은 문자 금지, model 200자 이하·영문/숫자와 . _ - / : @ + ~만 허용(위반은 INVALID_INPUT, 오류에 원문 미포함). 고정 업체 주소는 공식 호스트뿐 아니라 매니페스트 기준 공식 경로까지 정확히 일치해야 저장·호출 가능(cloudflare 계정 구간만 가변, 자리표시자 차단). custom·ollama는 경로 자유인 예외이며 화면에서 등록 절차를 고지한다. 키 원문은 Windows 자격 증명 관리자(keyring 서비스명 FreeAIHub)에, 주소·모델·끝4자리는 로컬 DB(freeaihub.db)에 저장한다. 모의 모드에서는 실제 키·연결 표시를 바꾸지 않고 MOCK_MODE_BLOCKED로 차단한다. 교체·삭제 전 옛 키를 백업해 DB 메타 실패 시 옛 키를 복원하고, 복원까지 실패하면 현재 상태를 오류 문구로 고지한다. force=true는 key_state=unknown(키 저장소 읽기 실패 지속) 강제 교체 전용 선택 인자로, 화면 확인 창 고지 뒤에만 보내며 옛 키 백업 없이 저장해 복원이 보장되지 않음을 오류 문구로 고지한다(CU2, 명령 수 불변). 실행 시점에 키 저장소를 읽을 수 있으면 unknown이 아니므로 백엔드가 INVALID_INPUT으로 거부하고 아무것도 바꾸지 않는다(DI2, 낡은 목록·IPC 직접 호출로 정상 업체에 force를 거는 우회 차단). base_url·model이 생략·빈 문자열·공백만이면 기존 저장값을 유지하고 저장값이 없으면 업체 기본값을 쓴다(빈 값으로 기본값에 되돌리는 경로 없음, 기본값 없는 custom은 빈 값 저장 불가, DI2). key·base_url 앞뒤 공백은 trim해 지우고 안쪽 공백·제어·서식 문자는 거부하며, 길이 상한은 key 4096바이트·base_url 2048바이트·model 200자다(오류 문구도 같은 단위, DI2). expected_last4·expected_key_state는 확인 창에서 본 상태 결합(CAS, EA2) 선택 인자로, 화면은 둘 다 보내며 실행 직전 스냅샷과 다르면 아무것도 바꾸지 않고 INVALID_INPUT으로 거부한다. force 조건도 실행 직전에 다시 검사한다. 변경 전에 의도(끝자리·주소·모델만, 키 원문 없음)를 DB에 기록해 중간 종료 뒤 다음 목록·변경에서 실제 상태와 대조해 완료하거나 버린다(스키마 v5 불변). 저장 뒤 재조회로 확정된 경우에만 verified=true이며, 읽기 실패로 확정할 수 없으면 verified=false, 의도한 키가 아니면 오류로 알린다
- provider_delete_key({provider, confirm, force?, expected_last4?, expected_key_state?}) -> {connected:false,key_deleted,key_delete_state} // confirm=true 필수(CO2, 생략은 역직렬화 거부·false는 INVALID_INPUT). keyring 키와 DB 연결 표시만 삭제하고 저장 주소·모델은 남긴다. 모의 모드에서는 MOCK_MODE_BLOCKED로 차단하고, 메타 삭제 실패 시 백업한 키를 복원한다(복원 실패 시 상태 고지). 고아 키(key_state=orphan) 삭제도 이 경로다. force=true는 key_state=unknown 강제 해제 전용 선택 인자로, 화면 확인 창 고지 뒤 옛 키 백업 없이 연결 표시를 지우고 저장소 삭제를 시도하며, 저장소 삭제까지 실패하면 key_deleted=false로 고아 키 잔존 가능성을 알린다(CU2, 명령 수 불변). 실행 시점에 키 저장소를 읽을 수 있으면 백엔드가 거부하고, 저장소 삭제 실패를 넘기는 관용도 force 플래그가 아니라 백업 읽기가 실제로 실패한 unknown 상태에서만 허용한다(DI2). expected_last4·expected_key_state 확인 결합 CAS와 의도 기록·실행 직전 재검사는 provider_set_key와 같다(EA2). key_deleted는 실제 키 삭제가 사후 재조회로 확정된 경우에만 true이며, key_delete_state가 deleted(삭제 확정)|absent(원래 실제 키 없음)|remaining(삭제 뒤 키 잔존·외부 재삽입 등)|unknown(확정 불가)을 구분한다. 키 값은 반환·표시하지 않는다
- provider_test({provider, confirm?}) -> {ok,kind,error_code,latency_ms,model,message} // kind는 success|failed|blocked(화면 집계가 성공·실패·차단을 구분). error_code는 ok:false 차단·실패의 오류 코드(성공은 null)로 화면 복구 목적지 판정 근거다(DQ2: 비활성 NOT_CONNECTED·쿨다운/한도/사전검사 QUOTA_EXCEEDED·매니페스트 폴백 MANIFEST_FALLBACK·호출 실패는 그 코드). mock이면 모의, 조건부(cerebras/custom)는 confirm 없으면 COST_GUARD_BLOCKED, 비활성·쿨다운·rpd 초과 시 재호출 없이 ok:false·kind=blocked
- classify({prompt}) -> {code,label,confidence,tags[],evidence[],learned_flip,learned_from_code,learned_from_label} // learned_flip은 교정 학습 뒤집힘 구조화 값(DZ2). true면 confidence는 learned_from_code 분야에 대한 값이고 code 분야에는 확신도가 없으며, 화면은 evidence 문자열을 파싱해 추론하지 않는다. 뒤집히지 않았으면 learned_from_*는 null
- route_preview({prompt, specialty?}) -> {specialty,label,tags,candidates:[{provider(업체 id),name(표시 이름),model,score,connected,excluded_reason,excluded_kind}],classify:{code,label,confidence,tags,evidence,learned_flip,learned_from_code,learned_from_label}} // classify 동봉(RoutePreviewFull, 분류 1회 공유). excluded_kind는 provider_list와 같은 종류 코드이며 동시 비교 대상 표시는 needs_confirm만 포함하고 나머지는 제외 사유를 표시한다. specialty 생략·"auto"·빈 문자열이면 분류 결과, 모르는 분야 코드는 INVALID_INPUT
- chat_send({prompt, specialty?, mode:"auto"|"compare", confirm:bool, attachments?:[{name,text}], sensitive_confirm?, sensitive_context_confirm?, conversation_id?, request_id?, confirmed_providers?}) // confirmed_providers(비교 전용 업체 id 목록)를 주면 확인 창에서 고지한 업체만 호출하고, 확인 뒤 늘어난 업체는 호출하지 않고 blocked 시도로 남긴다(CR2 결함6). 목록을 주지 않으면(None) 고지 근거가 없어 조건부·비조건부 모두 blocked로 남기고 한 곳도 호출하지 않으며, 후보별 check_call도 고지 목록에 있는 경우에만 confirm을 인정한다(DG2 결함1·EJ2 결함4). auto에서는 무시한다. request_id(send-로 시작)를 주면 chat_cancel로 아직 시작하지 않은 후보를 막을 수 있음(이미 보낸 호출은 중단 불가, T2). conversation_id를 주면 메모리 대화 세션으로 이어 보낸다(본문 DB 미저장, 0.6.0). 세션 중 specialty를 명시하면(수동 코드 또는 "auto" 재선택) 이번 턴 분야를 바꾸고 성공 시 고정을 갱신하며, 생략하면 기존 고정을 유지한다(CR2 결함3) // attachments 본문은 기록에 저장하지 않음. 민감정보 확인 범위는 현재문(질문·첨부·스킬, sensitive_confirm)과 이전 대화 맥락(sensitive_context_confirm)으로 분리되며, 감지된 범위의 확인 플래그가 없으면 SENSITIVE_CONFIRM_REQUIRED로 전송 차단(오류 메시지는 구조화 범위 표식 [범위:현재문] 또는 [범위:이전대화]로 시작하고 출처 범위·종류·개수만 담으며 원문 없음. 화면은 표시 문구 부분일치가 아니라 표식으로 범위를 판정하고 표식이 없으면 확인 창 없이 막음, CY2 결함3). 한쪽 확인이 다른 쪽을 면제하지 않음 -> {specialty,label,tags,attempts:[{provider,name,model,status,message,error_code,latency_ms}],answers:[{provider,name,model,text,latency_ms}],conversation_id} // conversation_id는 세션 전송 시에만 값, 단발은 null(ChatSendResult)
  auto=최대4후보 순차전환 60초타임아웃, compare=지금 호출 가능한 연결 업체 전부(제외 없음+조건부 needs_confirm, confirm 필수). 쿨다운·꺼짐·가드 차단·매니페스트 폴백·한도 소진 업체는 비교에서도 호출하지 않고 blocked 시도로 남긴다. 화면은 동시 비교에 conversation_id를 보내지 않으므로 이전 대화 맥락·업체 고정이 적용되지 않고 비교 결과는 이어묻기 세션에 추가되지 않는다(배지·미리보기·확인 창에 명시)
- quota_get() -> [{provider,name,today_count,rpd_limit,rpd_used,rpd_limit_is_self_cap,local,conditional,warnings[],percent,disabled_reason,cooldown_until,reset_note,reset_kind,next_reset_at?,rpm_limit?,rpm_used?,tpm_limit?,tpm_used?,monthly_limit?,monthly_used?,tpd_limit?,tpd_used?,neurons_limit?,monthly_tokens_limit?,monthly_tokens_used?,cumulative_tokens_limit?,cumulative_tokens_used?,rpd_limit_origin,rpm_limit_origin,tpm_limit_origin,tpd_limit_origin,monthly_limit_origin,monthly_tokens_limit_origin,cumulative_tokens_limit_origin,neurons_limit_origin,limit_note?,manifest_warning?,manifest_notice?,warning}] // ?는 정보 없으면 null. rpd_used는 경계 적용 일간 사용량(막대·합산·메뉴 단일 기준, percent도 같은 기준), rpd_limit은 자체 상한 포함 유효 한도(차단 상태 0은 "차단 상태" 표시), local은 내 PC 로컬(한도 없음 단일 행), conditional·warnings는 업체 카드와 같은 조건부·경고 배지를 한도 화면에도 표시하기 위한 필드(폴백에서도 auto-charge-risk 유지). 차원별 *_limit_origin은 official(공식)|self_cap(자체 상한·공식값 아님)|conservative(보수값·확정값 아님: Groq 표기 충돌, SambaNova 모델별 공식 수치의 업체 합산 적용)|unknown(미확인)|not_applicable(로컬) 구분이며 한도 화면이 항목마다 표시한다. 합산은 분당·토큰·월간 요청·월간 토큰·누적 토큰 등 타 한도 도달 업체와 토큰 여유분이 가장 작은 질문의 최소 사전검사 예약(입력 최소 1+메시지 오버헤드 8+출력 예약 4,096=4,105토큰)보다 적은 업체를 제외하고 사유를 표시하며, 같은 최소 pending 사전검사로 막히는 업체는 백엔드 후보 판정에서도 quota_exceeded로 제외돼 홈·비교 사용 가능 수에 포함되지 않는다. 자체 상한 포함 여부는 하루 횟수만이 아니라 전 차원 *_limit_origin의 self_cap으로 판정하고, 자동 과금 위험 업체 포함 시 제목의 "무료" 표현을 조정한다. reset_kind는 pacific-midnight|utc-midnight|monthly|none(미확인)이며 next_reset_at(unix 초)은 확정 기준 업체(gemini 태평양 자정, openrouter·cloudflare UTC 자정, cohere 월간 달력월 경계)만 값이 있고 none은 null이다. 월간 경계는 최근 31일 롤링 판정 때문에 그 시각에 바로 풀린다고 단정할 수 없음을 화면이 고지한다. 한도 화면은 Neurons·월간 토큰·누적 토큰을 포함해 전 차원을 표시하고 값이 없으면 숨기지 않고 정보 없음으로 표시하며, 조회 실패 시 옛 본문을 유지하고 본문에 신선도 경고를 표시한다. 토큰 사용량은 추정·토큰 단위, 월간은 월간 요청(회), 월간·누적 토큰은 자체 상한 업체만 값이 있고 그 외에는 null(정보 없음 표시), Neurons 사용량은 미측정 명시. limit_note는 자체 상한·공식 미공개·보수값 등 한도 근거 설명(Cerebras 누적 자체 상한은 누적 합계는 이 PC에 보관된 사용 기록 기준이라 데이터베이스 삭제·빈 데이터베이스 복원·다른 PC 사용·400일 지난 기록 자동 정리 뒤에는 줄어들거나 초기화될 수 있습니다. 실제 체험 크레딧 잔액은 업체 화면에서 직접 확인해 주세요.), warning은 전송 예상을 더하지 않은 현재 사용량이 하루 요청·분당 요청·분당 토큰·하루 토큰·월간 요청·월간 토큰·누적 토큰 7차원 중 어느 하나라도 한도의 80% 이상일 때의 한도 임박 표시(Neurons 제외, 전송 직전 사전검사의 예상 사용량 80% 경고와 별개). 화면은 *_limit_origin이 없거나 모르는 값이면 무표기로 두지 않고 미확인으로 표시하고, next_reset_at이 이미 지난 시각이면 다음 초기화로 표시하지 않고 미확인으로 표시한다. 업체 목록·한도 부분 실패 시 화면은 부분별 조회 시각을 구분해 표시하며 사용 가능 수는 providerCallable(자동 전환 기준), 합산 포함 수는 별도로 적는다
- history_snapshot() -> {items:[{id,ts,specialty,provider,model,status,preview}],total} // 본문 기본 미저장, preview는 분야/모델 메타. items는 최근 200건만(표시 상한), total은 전체 개수. 목록과 총건수를 한 번의 DB 잠금으로 함께 읽어 시점 어긋남이 없다
- history_delete_one({id, confirm}) -> {deleted} // 기록 1건만 삭제. confirm=true 필수(CO2). id는 필수 양의 정수이며 누락·null·NaN은 인자 역직렬화에서 막히고 0·음수는 INVALID_INPUT으로 거부한다(fail-closed, 전부삭제로 새지 않음). 없는 id면 deleted=0
- history_clear({confirm, expected_total?, expected_max_id?}) -> {deleted} // 기록 전부삭제 전용. confirm=true를 명시하지 않으면 INVALID_INPUT으로 거부하고 아무것도 지우지 않는다. expected_total·expected_max_id를 함께 보내면 현재 총건수·최대 id와 다를 때 아무것도 지우지 않고 INVALID_INPUT으로 거부한다(확인 뒤 기록 변경 경합 차단, ER2)
- settings_get() -> {theme,save_body,mock_mode,privacy_first,developer_mode} // privacy_first 손상값은 명시적 0일 때만 꺼짐이고 그 밖의 무효값은 기본 켜짐으로 폴백한다(fail-open 금지, AM2+BZ2)
- settings_set({theme?,save_body?,mock_mode?,privacy_first?,developer_mode?}) -> settings // developer_mode는 개발자 모드(평가·모의·MCP 표시, 기본 꺼짐) 백엔드 DB 저장(0.6.0)
- fields_list() -> [{code,label}] // 24분야 코드·라벨, 원본은 classify::FIELDS 하나(0.6.0). 화면은 개수(24)·코드 집합·문자열 타입 검증을 통과한 응답으로만 내장 폴백 표를 교체하고, 부분 응답·형식 오류·조회 실패 시 기존 표 유지+배너 고지(CS2)
업체 11: gemini,groq,openrouter,cloudflare,nvidia,sambanova,glm,cohere,cerebras(조건부),ollama(로컬,키선택),custom(조건부)
비용가드: base_url 호스트 고정(업체별 공식 호스트 정확 일치, custom만 임의 공개 https+confirm(로컬·사설·예약 표기 차단: localhost·*.localhost·127/8·127.1·0.0.0.0·사설망·[::1]·[::ffff:127.0.0.1] 등), ollama는 localhost/127.0.0.1만, userinfo·쿼리·프래그먼트 거부, 저장·호출 시 재검사),
 모델은 접두사·접미사 계열 규칙이 아니라 업체별 정확 일치 허용목록만 통과(guard.rs exact_allow = 매니페스트 allowModels, 테스트 대조):
 gemini=gemini-3.5-flash-lite, groq/nvidia/cerebras=openai/gpt-oss-120b(cerebras는 gpt-oss-120b), cloudflare=@cf/openai/gpt-oss-120b(+계정ID 자리표시자 차단),
 sambanova=gpt-oss-120b|gemma-4-31B-it, glm=glm-4.7-flash|glm-4.5-flash|glm-4.6v-flash(Flash 전부 무료 아님, 유료 glm-5.3-flash 명시 차단), cohere=command-a-03-2025,
 openrouter 업체 칸만 openrouter/free|<업체>/<모델>:free, custom=전 업체 정확 허용목록 합집합|openrouter/free만(임의 <업체>/<모델>:free 차단),
 ollama=로컬 모델만 허용하되 클라우드 모델명(:cloud 접미사·-cloud 접미사) 명시 차단, 별칭으로 바꾼 클라우드 모델은 호출 직전 /api/show의 원격 표시(remote_host·remote_model)로 차단하고 확인하지 못하면 보내지 않음(별도 프록시 경유 클라우드는 탐지 불가), custom/cerebras confirm 없으면 COST_GUARD_BLOCKED, max_tokens=4096.
 허용목록을 통과해도 결제수단 등록 계정은 한도 초과·정책 변경 시 과금될 수 있고 프로그램은 계정 결제 상태를 알 수 없다(auto-charge-risk 경고, 매니페스트 폴백 시에도 유지)
402=즉시비활성,429=60초쿨다운,401/403=비활성. 실제 키 호출 금지(테스트는 mock/단위시험만)
분야24 코드: code:generate,code:debug,code:review,code:explain,game:design,game:content,game:art-prompt,
 writing:blog,writing:devlog,writing:edit,research:fact,research:compare,research:price,summary:doc,
 summary:meeting,translate,math,data:table,plan:multi,qa:knowledge,qa:quick,creative:story,vision:image,general
보조태그: long,private,urgent,tool,korean

## 3단계 추가 (0.3.0)
- onboarding_get() -> {done,step,provider}; onboarding_set({done?,step?,provider?}) -> {done,step,provider} // provider는 마법사에서 고른 업체 id(미선택 null, 생략 시 유지, 빈 문자열이면 해제, DB 스키마 v4에서 추가된 onboarding.provider(현행 스키마 v5)). 중단 뒤 재실행 때 선택 업체를 복원한다(AM2+BZ2). 조회·병합·저장은 한 트랜잭션 패치라 동시저장이 서로를 덮지 않고, 저장값 타입 손상(TEXT·REAL·BLOB)은 조회에서 기본값으로 정규화되며 다음 저장에서 행이 복구된다(CS2). 실제 연결(키 실존 또는 Ollama 키 없음 연결)이 하나도 없으면 done=true 저장은 INVALID_INPUT으로 거부되고 step 4 이상 저장은 3으로 낮아진다(IY 결함1, 모의 연결·표시만 남은 키는 연결로 세지 않음)
- eval_run() -> {version,sets:[{name,frozen_at,role,question_files[],total,top1,top3,top1_percent,top3_percent}],total,top1,top3,top1_percent,top3_percent,by_category[],failures[],holdout_total,holdout_top1,holdout_top3,holdout_top1_percent,holdout_top3_percent,holdout2_total,holdout2_top1,holdout2_top3,holdout2_top1_percent,holdout2_top3_percent,holdout3_total,holdout3_top1,holdout3_top3,holdout3_top1_percent,holdout3_top3_percent,holdout4_total,holdout4_top1,holdout4_top3,holdout4_top1_percent,holdout4_top3_percent,holdout5_total,holdout5_top1,holdout5_top3,holdout5_top1_percent,holdout5_top3_percent,holdout6_total,holdout6_top1,holdout6_top3,holdout6_top1_percent,holdout6_top3_percent,holdout7_total,holdout7_top1,holdout7_top3,holdout7_top1_percent,holdout7_top3_percent,holdout8_total,holdout8_top1,holdout8_top3,holdout8_top1_percent,holdout8_top3_percent,holdout9_total,holdout9_top1,holdout9_top3,holdout9_top1_percent,holdout9_top3_percent} // 개발 120문항+홀드아웃1·2·3·4·5 각 60문항(전부 개발셋 강등, 참고값; 홀드아웃5는 0.4.0 실측 Top1 48/60·Top3 52/60으로 합격선 미달 뒤 강등, 0.5.0 참고 측정 49/60·56/60)+홀드아웃6 60문항(개발셋 강등, 참고값)+홀드아웃7 60문항(0.5.1 동결 후 독립 작성, 미달 뒤 개발셋 강등)+홀드아웃8 86문항(개발셋 강등)+홀드아웃9 86문항(개발셋 강등, 참고값. 처음 보는 문항 측정 Top1 87.2%·Top3 94.2% 미달 뒤 재학습 포함). 홀드아웃10(개발셋 강등)·11(판정 세트)은 최상위 평면 필드(holdout10_*/holdout11_*)가 없고 sets 배열 원소로만 온다(sets 원소는 name,frozen_at,role,question_files,total,top1,top3,top1_percent,top3_percent뿐이라 세트별 by_category·failures는 없음). 분야별·실패 표는 최상위 by_category·failures(개발 문항 기준)가 유일한 원본이며 화면은 세트 요약 뒤에 그 표와 실행 시각·기준 버전(version)을 표시한다. API 호출 없음
- memory_get() -> {corrections:[{id,from_code,to_code,from_label,to_label,count,updated_at}],preferences:[{code,label,weight,manual_weight,learned_weight,updated_at}]}; memory_correct({from_code,to_code,once_key?}) -> correction 항목 1건(위 corrections 원소와 같은 모양) // once_key는 전송 1건당 무작위 식별자로 같은 키 재호출은 멱등(다시 쌓지 않음), 다른 쌍 재사용·형식 오류는 INVALID_INPUT. 화면은 분야 선택 변경만으로는 기록하지 않고 실제 전송 성공 시에만 1회 기록한다; memory_preference_delete({code, confirm}) -> {deleted,code,weight,manual_weight,learned_weight} // confirm=true 필수(CO2). 선호 가중치 수동 성분만 개별 해제, 교정 학습 성분은 남고 교정 기록 삭제로 사라짐; memory_delete({id, confirm}) -> {deleted} // confirm=true 필수(CO2). id 필수 양의 정수, 누락·null·NaN은 역직렬화에서 막히고 0·음수는 INVALID_INPUT(fail-closed, 전부삭제로 새지 않음). 없는 id면 deleted=0이고 화면은 deleted=1일 때만 성공으로 표시; memory_clear({confirm}) -> {deleted_corrections,deleted_preferences} // confirm=true 없으면 INVALID_INPUT으로 거부하고 아무것도 지우지 않음
  본문 저장 금지(코드 쌍+횟수+전송 식별자만), 같은 교정 3회 이상이면 자동 판정이 원래 분야인 모든 질문에 전역 자동 반영(명시 분야 선택 시 그 선택 우선, 학습 뒤집기 뒤 다시 고친 교정은 연쇄 적용. 뒤집힌 경우 confidence는 원래 분야 값이라 화면은 뒤집힌 분야 확신도로 표시하지 않고 라우팅 기록 confidence는 null로 남긴다(CR2 결함4). 선호 가중치만으로 분류가 뒤집히지는 않는다). preferences 가중치는 기록용 수치로 판정·업체 순서에 직접 적용되지 않는다
- mcp_list() -> [{id,name,description,allowed,verified,consentable,has_consent,scope,definition_hash,blocked_reason}] // consentable은 검증 완료+승인 범위·정의 존재로 화면 토글 활성 판정 원본(ES2) // 목록도 개발자 모드 UI 게이트 적용(꺼짐이면 DEVELOPER_MODE_REQUIRED); mcp_set_allowed({id,allowed}) -> 갱신된 항목 1건(mcp_list 원소와 같은 모양). 동의는 승인 당시 definition_hash(SHA-256, id·이름·설명·scope·정의 원문)와 scope에 결합 저장되며, 정의·범위가 바뀌거나 구형식(allowed_ids, 결합 없음)이면 allowed=false+재승인 사유(blocked_reason)로 돌아간다. has_consent는 무효(미검증·정의 변경·구형식) 기록까지 포함한 저장 동의 존재 여부이며, 화면은 allowed=false인데 has_consent=true인 항목에 확인 창을 거치는 동의 기록 삭제 경로를 열고 삭제는 기존 mcp_set_allowed({id,allowed:false})로 수행한다(CX2, 명령 신설 없음) 내장 4종은 전부 미구현 후보(실연결·실행·호출 한도 집행 없음)라 설명에 집행되지 않는 한도 수치를 적지 않는다. blocked_reason 문구는 백엔드 상수(mcp.rs BLOCKED_* 3종)가 단일 원본이고 모의·화면이 같은 문구를 쓰며, 미검증과 정의 변경이 겹치면 우선순위 하나로 가리지 않고 두 상수 문구를 병기한다(DW2). 화면은 definition_hash가 SHA-256 hex 64자리일 때만 앞 12자리를 표시하고 빈 값·형식 오류는 정보 없음으로 표시해 렌더를 중단시키지 않는다
  기본 차단, 미검증 허용 거부(MCP_UNVERIFIED), 실연결·실행 없음
- 자동업데이트: 없음(0.6.0에서 빈 updater 설정 제거, 서명키 없음)

## 0.5.2 추가 (2026-12-18)
- ollama_detect() -> {running,models[],models_truncated,cloud_excluded,version?,message?,mock} // 127.0.0.1:11434 /api/tags 조회(타임아웃 2초, 외부 호출 없음), 실패 시 Err가 아니라 running:false+message. models_truncated는 로컬 목록이 200개 상한에서 실제로 잘렸는지(정확히 200개·중복·제외 항목은 false, EL2)이고, cloud_excluded는 이름 패턴(:cloud/-cloud, name·model 양쪽 검사·표시 이름은 비어 있지 않은 첫 값)·원격 표시 필드 기준 클라우드 제외 개수이다. 모의 모드는 mock:true 모의 결과
- provider_list 항목에 warnings[] 추가 // 매니페스트 warnings 코드(auto-charge-risk 등)를 업체 화면에 표시
- 자동 전환(auto·스트리밍)은 조건부 업체(cerebras/custom)를 confirm이 있어도 후보에서 제외. 수동 사용은 동시 비교(compare, confirm 필수)와 provider_test(confirm 필수)로만 유지
- 자동업데이트·서명: 당시에는 빈 구조만 유지(0.6.0에서 제거). 실배포·서명키 생성 금지. 설치파일은 미서명

## 0.5.2 독립검토 FAIL 수정 (2026-12-18)
- 허위·구식 문구 교체: GLM "Flash 모델 무료"·OpenRouter 단정·옛 계열 허용규칙 문구를 현행 정확 허용목록·과금 가능성과 일치하게 교체(providers.rs allow_prefixes 잔존 데이터 삭제).
- custom `:free` 우회 차단: 임의 `<업체>/<모델>:free`는 custom에서 차단하고 정확 허용목록 합집합·`openrouter/free`만 통과.
- 결제 확인 강제: provider_set_key에 billing_confirm 인자 추가(위 참조). 화면 문구는 결제수단 없음 확인 OR 결제수단 필수 업체는 상한·알림 설정 확인으로 분리.
- custom 로컬·사설 호스트 표기 확장 차단, 매니페스트 폴백 시 auto-charge-risk(및 cerebras payment-method-required) 경고 유지.

## 0.5.3 추가 (2026-12-18)
- skill_list({root}) -> {root,skills:[{id,title,description,size_bytes,modified_unix_ms,content_hash,sensitive_found[{kind,label,count}],blocked_reason}],truncated,skipped_links,skipped_unreadable,skipped_bad_paths} // content_hash는 본문 SHA-256 hex(차단 항목은 빈 문자열)로 선택 뒤 변경 감지 1차 기준, modified_unix_ms는 파일 수정 시각(unix ms, 읽을 수 없으면 0) 보조 대조용. truncated·skipped_*는 목록 불완전 사유(상한 도달/링크 제외/권한·읽기 불가/경로 문자 문제)로 화면이 상시 표시한다(CW2). sensitive_found는 제목·설명에서 감지된 민감정보 종류·건수(본문 검사는 보낼 때, CY2 결함5) // 로컬 폴더 SKILL.md 제목·설명만 표시(점진공개, 목록 단계에서는 해시·UTF-8 판정용으로 상한 이하 전량을 읽되 본문은 버림. 비UTF-8·크기 초과 등은 blocked_reason으로 선택 차단), 스크립트 실행 없음, 경로 탈출·심볼릭 거부, 64KB 상한. root는 사용자가 지정한 로컬 폴더만: UNC·장치 경로·드라이브 상대(C:폴더)·2048자 초과·제어/서식 문자 거부, canonical 결과가 UNC여도 거부(주의: 이 2048자 수치는 코드 상한과 불일치한다는 사실만 고지하며, 정본 수치는 미결정이라 이 문서에서 임의로 바꾸지 않는다)
- skill_read({root,id}) -> {id,title,description,body,size_bytes,content_hash,modified_unix_ms,sensitive_found:[{kind,label,count}]} // 화면은 전송 시작 시점에 고정한 선택 스냅샷의 content_hash와 대조해 다르면 전송 전에 재확인한다(같은 크기·수정시각 편집 포함, CW2). 제목·설명은 목록·읽기 모두 앞 8KiB 바이트 범위에서 추출한다. 전송 중 스킬 선택·해제·경로 편집·목록 재로딩은 화면이 잠근다 // 선택 본문만, 첨부 경로로 전송 전 민감정보 검사 경유, history 본문 미저장. id 깊이는 목록 탐색 상한과 같음(구성요소 7개 이하·1024자 이하, 초과는 SKILL_PATH_BLOCKED/INVALID_INPUT)(주의: 이 1024자 수치는 코드 상한과 불일치한다는 사실만 고지하며, 정본 수치는 미결정이라 이 문서에서 임의로 바꾸지 않는다)
- eval_run 응답에 holdout8_*, holdout9_* 필드 추가 // 홀드아웃8·9 개발셋 강등(홀드아웃9 측정 87.2%/94.2% 미달 뒤 재학습 포함, 참고값)
- chat_stream_start({prompt,specialty?,confirm,attachments?,sensitive_confirm?,sensitive_context_confirm?,conversation_id?}) -> {request_id,conversation_id,specialty,label,classify:{code,label,confidence,tags,evidence,learned_flip,learned_from_code,learned_from_label}} // SSE 스트리밍(StreamStartResult), 부분수신 후 자동전환 금지. sensitive_confirm·sensitive_context_confirm 범위 분리 규칙은 chat_send와 동일. 질문 100,000자 상한·모르는 specialty 코드는 INVALID_INPUT
  이벤트 chat-stream 페이로드: {request_id,type:"delta"|"attempt"|"done"|"error",provider?,model?,text?,message?,specialty?,label?,finish_reason?} // provider는 업체 id(표시 이름 아님, EE2 결함2 — 화면은 업체 목록으로 이름을 찾고 고정 업체 대조도 id로 한다), model은 실제 호출 모델명(분야 label과 분리), finish_reason은 done의 업체 종료 사유 원문(length 계열이면 잘린 부분 답변), error의 message는 "CODE:한국어메시지". chat_send answers[]에도 finish_reason 포함
- chat_cancel({request_id}) -> {cancelled} // 부분답변 유지. request_id 형식 검증(CO2): send-/stream-/chat- 접두사+영문·숫자·하이픈·밑줄 128자 이하만 받고, 형식 위반은 INVALID_INPUT, 형식에 맞는 모르는 id는 cancelled=false
- app_close_after_cancel({confirm}) -> {cancelled} // 전송 중 창 닫기 확인 뒤 종료 경로: 전 요청 취소+취소 기록(usage·history 행) 마감 대기. 본문은 성공 기록에만 저장되므로 취소 부분답변 본문은 history에 남지 않음(최대 10초, 초과 시 started 행 cancelled 마감) 뒤 창 기하 저장·종료. 닫기 요청은 백엔드가 종료 게이트를 먼저 닫고 진행 중 작업(전송·업체 테스트 준비와 비리스 쓰기 포함) 수를 판정한다(EN2). 작업이 있으면 CloseRequested를 막고 app-close-requested 이벤트(active 수)로 화면 확인 창을 띄우며, 그 사이 새 전송·쓰기는 거부된다. confirm=true 필수(생략은 역직렬화 거부)이며, 백엔드가 CloseRequested로 접수한 닫기 요청 표식이 유효 기간(10분) 안에 있을 때만 열린다(DI2). 표식은 1회 소비되고 confirm=false(확인 창 취소)는 표식을 지우고 종료 게이트를 다시 열며, 표식 없이 IPC를 직접 불러 닫는 우회는 INVALID_INPUT으로 거부한다
- sensitive_scan({prompt}) -> {found:[{kind,label,count}]} // 입력 상한 262,144자(CO2, 종전 2,000,000자에서 축소. 화면 출처별 검사의 실제 최대 출처인 첨부 본문 200KB=최대 204,800자·질문 100,000자·스킬 64KB를 모두 덮음, 초과는 INVALID_INPUT). 종류·개수만, 원문 조각·위치 반환 금지. 탐지 8종(API 키·개인키·비밀번호 대입·JWT·주민등록번호 형식·전화번호·카드번호·이메일)뿐이며 계좌번호·주소·여권번호 등은 대상이 아님(무탐지=안전 아님)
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
- routing_stats({days?}) -> {since_unix,generated_at,total,questions,questions_today,succeeded,failed,eligible_total,eligible_succeeded,excluded_blocked,excluded_cancelled,excluded_mock,excluded_test,success_rate,avg_latency_ms,avg_confidence,by_provider[],by_specialty[],by_status[],by_day[]} // days는 오늘 포함 1~400일(기본 7), 날짜 경계·by_day·questions_today는 UTC 기준. questions는 서로 다른 request_id 수. success_rate 분모는 eligible_total(실제 호출 완료 success|failed, 업체 테스트 제외)이며 차단·취소·모의·테스트는 excluded_*로 분리한다(status에 cancelled 추가, 옛 취소 행은 failed로 남아 구분 불가). 개발자 모드 꺼짐이면 DEVELOPER_MODE_REQUIRED
- conversation_clear({conversation_id?, confirm_all?}) -> {cleared,conversation_id} // 메모리 대화 세션 삭제(새 대화 시 화면이 옛 id로 호출). conversation_id 생략·빈 값은 전부삭제이며 confirm_all=true 명시가 없으면 INVALID_INPUT으로 거부하고 아무것도 지우지 않음(CO2 fail-open 제거). 단건 삭제는 id 검증만으로 됨. 본문은 원래 DB에 없음
- 라우팅 측정 완성(DB 스키마 v3): routing_log에 request_id(질문 단위
  식별자, 같은 질문 시도 공유)·provider(시도 업체)·model·score·
  status(mock|blocked|cancelled|failed|success) 추가(취소는 cancelled로 분리 기록). 확신도는 분류 실제값,
  candidates_json은 후보 전체 순서, chosen_provider는 성공 시만
  채운다(실패·차단·모의 실패는 null, v2 옛 실패 행도 마이그레이션에서
  provider로 옮기고 chosen을 비움). 시도 전 차단(연결 없음 등)도
  provider 없는 blocked 1건으로 남겨 하루 질문 수에서 빠지지 않는다.
  provider_test도 같은 표에 기록한다(specialty=provider_test,
  확신도 null, 차단 포함). 본문·키 미저장, 보존 400일 유지.
- 백엔드 개발자 모드 게이트: eval_run·mcp_list·mcp_set_allowed·routing_stats와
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
  `src-tauri/src/error.rs`의 `ERROR_CODES`(30개)이며 `src/contract.ts`의
  `ERROR_CODES`·`IpcErrorCode`·`parseIpcError`가 같은 집합을 미러링한다.
  새 코드 추가 시 error.rs·contract.ts·이 문서를 함께 갱신한다.
- IPC 타입은 0.6.2에서 생성본+관대 계약 이중 구조다(아래
  0.6.2 절). 당시 "자동생성하지 않는다·30쌍·경고 7건" 기록은
  현행 생성본 49쌍·경고 0건으로 대체됐다(ES2 실측).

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
- 오류코드 단일원본: error.rs ERROR_CODES(30개)가 원본이고
  contract.ts가 미러링하며, mock.ts의 MCP 코드도
  MCP_UNVERIFIED로 수정됐다(옛 MCP_NOT_VERIFIED 불일치 해소).
  `python3 app/scripts/check_ipc_types.py`가 타입 30쌍·오류코드
  등록/사용을 대조한다(경고 7건은 화면 미사용 필드).

## 0.6.2 통합 (2026-12-18)

- 버전 0.6.2 전수 동기화: tauri.conf.json·Cargo.toml/lock·
  src/package.json/lock·src/contract.ts APP_VERSION
  (check_contract 버전 4곳 0.6.2 일치). 명령 총 31개 유지.
- IPC 타입 생성: `app/scripts/gen_ipc_types.py`가 Rust 원본에서
  `src/ipc.generated.ts`(당시 구조체 48개·현행 49개+열거형 1개, 엄격 1:1 미러)를
  생성한다. `src/contract.ts`는 이름 축약·구버전/모의 대비 선택
  필드를 유지하는 화면용 관대 계약이며, `ERROR_META`(30개 코드
  전수 hint/retryable/action)+`parseIpcError` 구조화 오류를
  제공한다. main.ts의 friendlyError·errorCode·cleanCodeMessage가
  parseIpcError를 경유하고, 전용 안내가 없는 코드는 ERROR_META
  hint를 함께 표시한다. `python3 app/scripts/check_ipc_types.py`가
  생성본 최신성·49쌍 필드 대조(ES2 실측)·오류 코드 등록/사용처(src/**/*.rs
  전수, chat/call.rs HTTP 튜플 포함)를 기계 대조하며 현행 결과는
  PASS(경고 0건, 등록 30개·Rust 사용 30개)다.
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
  공개본 기준: 평가문항 파일은 공개본에서 제외했고 원본
  트리에만 있다. 공개본에서는 평가 측정을 그대로 재현할 수 없다.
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

## 0.6.3 공개 · 0.6.4 이름 변경 · 0.6.5 변경 (2026-12-18)

- 0.6.3: MIT 라이선스로 오픈소스 공개. 공개본 기준 평가문항은
  제외했고 원본 트리에만 있다. 공개본에서는 평가 측정을 그대로
  재현할 수 없으며, `eval_run` 계약 모양 자체는 그대로다.
- 0.6.4: 제품명을 FreeAIHub에서 PickZero로 변경. IPC 명령 이름·
  인자·오류코드는 바뀌지 않았고, 호환성을 위해 내부 식별자
  (identifier, keyring 서비스명, DB 파일명, `FREEAIHUB_*`
  환경변수)는 유지했다.
- 0.6.5: `classify`·`route_preview` 입력에도 전송과 같은 질문
  100,000자 상한을 적용한다. 상한 초과 입력은 분류·미리보기
  단계에서 거부된다.
- 0.6.5: 첨부 본문 속 첨부 구분자 표기는 무력화해 첨부 밖
  지시로 위조할 수 없게 했다. 첨부 전달 계약 모양은 그대로다.
- 0.6.5: 홈 질문 초안 유지(실행 메모리 전용)와 기록 검색·
  마크다운 내보내기(로컬 파일 생성만)는 프론트엔드 동작으로,
  새 IPC 명령은 추가되지 않았다. 명령 총 31개 유지.

## 모의(mock) 정합 (지속작업 레인 I2)
- 미리보기 모의(src/mock.ts)는 위 계약 모양을 그대로 흉내 낸다:
  route_preview·chat_stream_start의 classify 동봉, memory 응답
  모양(라벨·시각·삭제 수 2종), eval_run 필수 필드 전부(sets 포함).
- provider_set_key 모의도 비용가드를 흉내 낸다: 공식 호스트 고정,. 입력 검증: key 4096바이트 이하·공백/제어/서식(Cf) 문자 금지, base_url 2048바이트 이하·같은 문자 금지, model 200자 이하·영문/숫자와 . _ - / : @ + ~만 허용(위반은 INVALID_INPUT, 오류에 원문 미포함). 고정 업체 주소는 공식 호스트뿐 아니라 매니페스트 기준 공식 경로까지 정확히 일치해야 저장·호출 가능(cloudflare 계정 구간만 가변, 자리표시자 차단). custom·ollama는 경로 자유인 예외이며 화면에서 등록 절차를 고지한다. 키 원문은 Windows 자격 증명 관리자(keyring 서비스명 FreeAIHub)에, 주소·모델·끝4자리는 로컬 DB(freeaihub.db)에 저장한다
  정확 허용목록(openrouter 무료 표기·ollama 클라우드 모델·custom
  합집합 규칙 포함), custom 로컬·사설 주소 차단, 유료 모델
  (glm-5.3-flash) 명시 차단을 COST_GUARD_BLOCKED로 거부한다.
  주소 형식 오류는 INVALID_INPUT이다.
- classify·route_preview·chat_send·chat_stream_start 모의도 질문
  100,000자 상한과 모르는 specialty 코드를 INVALID_INPUT으로
  거부한다. chat_send 집계(today_count·history)는 실제 시도한
  업체만 늘리고, 동시 비교도 업체별 history를 남긴다.

## 기록 스냅샷·삭제 분리 (지속작업 레인 X2, 레인 P의 history_count 대체)
- 목록·총건수는 history_snapshot() 하나로 받는다(최근 200건 items +
  전체 개수 total, 한 번의 DB 잠금). 따로 조회하면 그 사이 기록
  변경으로 목록·총건수·전부삭제 확인 건수가 어긋날 수 있다.
- 삭제는 history_delete_one({id})와 history_clear({confirm})로
  분리했다. 예전 history_delete({id?})는 id 누락·null·NaN이 전부삭제
  로 새는 fail-open이라 폐기했다. 당시 명령 총 32개였고
  현재는 34개다(아래 AR2 절).
  (history_list·history_count·history_delete 3개 -> history_snapshot·
  history_delete_one·history_clear 3개).
- 기록 화면은 총건수를 제목에 표시하고, 목록이 상한에 걸리면
  최근 200건만 표시 중임을 명시한다. 전부삭제는 누른 직후 건수를
  다시 조회해 그 건수로 확인받고, 내보내기 범위 표기(버튼·파일
  머리말·토스트)도 총건수 기준으로 적는다. 검색은 표시 중인 최근
  200건 안에서만, 분야·업체명·업체 id·모델·상태와 기록 미리보기
  문자열(분야·업체명·모델, 모의 기록은 "모의" 표식 포함)을 대상으로
  이뤄지며 질문·답변 내용은 검색되지 않음을 화면·도움말에 알린다.
- 모의(mock)도 같은 모양·같은 fail-closed다: history_snapshot은
  최근 200건+총건수, 잘못된 id와 confirm 없는 전부삭제는 거부한다.
- 기록 고지 정합(DD2): 본문 저장은 성공 기록에만 적용되고(실패·취소·
  호출 전 차단은 본문·기록 없음, 비교는 성공 업체마다 질문 복제,
  모의 성공도 저장), 저장된 본문은 앱 안에서 열람·검색·내보내기
  경로가 없음을 README 4종·설정·도움말·기록 화면에 명시한다. 기록·
  비교 화면의 본문 저장 상태는 캐시로 단정하지 않고 settings_get
  신선 조회로 표시하며, 조회 실패·저장 진행 중이면 조건부로 고지한다.
  모의 기록(백엔드·미리보기 모두)은 preview 접두사 "모의 · "로
  구분해 화면 배지·내보내기·검색에 반영하고, 미리보기 모의의
  실패·취소 시도도 기록한다. 표식 도입 전 모의 기록은 실제 기록과
  구분되지 않을 수 있다. 기록 삭제 토스트에도 마이그레이션 백업
  잔존을 고지한다(명령·권한·오류 코드·스키마 불변).

## 오류 표시 정합 (지속작업 레인 AD2)
- Attempt에 error_code(실패·차단 시도의 IPC 오류 코드, 성공·코드 없는
  차단은 null)를 추가했다. 전 후보가 실패·차단돼 answers가 비면
  성공 결과가 아니라 최종 오류다: 프론트는 마지막 실패 시도의
  error_code·message로 오류 상태를 표시하고 초안을 지우지 않으며,
  재시도·다음 행동 버튼은 ERROR_META의 retryable/action/destination/
  retryConfirm으로 분기한다(BR2 절 참조).
  전환 배너는 실패·차단 뒤 성공 답변이 있을 때만 표시한다(동시 비교
  전부 성공 시 표시 금지). attempt 문구의 "다음 후보로 넘어갑니다"는
  실제로 다음 후보가 있을 때만 붙인다(단독 테스트·비교·마지막 후보 금지).
- 표시 메시지는 공통 redaction(error.rs redact_sensitive)을 거친다:
  현재 키 정확 일치뿐 아니라 부분 마스킹 키·알려진 키 접두사·Bearer·
  라벨 값·이메일·계정ID·URL 사용자정보/쿼리/프래그먼트를 지운다.
  네트워크 오류는 원문 없이 분류 문구만 표시한다. 오류 문자열 조립은
  전부 err() 경유(정제·미등록 코드 INTERNAL 강등)이며, 프론트는
  미등록 오류 원문을 표시하지 않고 일반 안내로 분리한다.
- friendlyError는 백엔드 구체 메시지를 보존하고 ERROR_META hint를
  보충 안내로 덧붙인다(원인 단정 문구로 교체하지 않음).

## IPC 경계·입력 검증 (지속작업 레인 AU2)
- 당시 명령 총 33개(app_close_after_cancel 포함)였고 현재는 34개다(아래 AR2 절). 삭제 분리는
  history와 같은 fail-closed로 맞췄다: memory_delete({id})는
  1건 전용, memory_clear({confirm})는 confirm=true 전용이다.
  화면은 deleted=1일 때만 1건 삭제 성공으로 표시한다.
- skill_list/skill_read root는 로컬 폴더만 허용한다. UNC·장치
  경로·드라이브 상대 경로는 입력 표기와 canonical 결과 양쪽에서
  거부하고, skill_read id 깊이·길이 상한은 목록과 같다.
- provider_set_key 입력 검증: key 4096바이트 이하·공백/제어/서식
  문자 금지, base_url 2048바이트 이하, model 200자 이하·허용
  문자셋(영문·숫자·. _ - / : @ + ~). 모의도 같은 검증이다.
- 중량 읽기 명령 동시성 상한(ipc_gate.rs): 명령군별 세마포어
  (classify/route_preview 2, provider_list/quota_get/routing_stats
  4, skill_list/skill_read 2, sensitive_scan 2, eval_run 1,
  ollama_detect 1)+큐 상한(각각 4/8/4/4/1/2). 실행+대기 합계를
  넘으면 스레드를 만들지 않고 SESSION_BUSY로 즉시 거부한다.
  전송·업체 테스트는 기존 DB 리스 상한이 따로 있다. 모의도
  같은 합계 상한으로 흉내 낸다.
- 오류 에코: err() 정제가 서식 문자(Cf: 양방향 제어·제로폭·
  태그)를 제거하고, 허용목록 실패 오류(업체·분야·테마·사용
  방식·모델·호스트·MCP 항목·첨부 종류 등)는 입력 원문을
  포함하지 않는다. 모의 오류도 같다.
- 개발자 모드 게이트 강등: developer_mode는 settings_set IPC로
  누구나 켤 수 있어 자기승인이 가능하므로 보안 경계가 아니다.
  eval_run·mcp_list·mcp_set_allowed·routing_stats·mock_mode
  설정의 게이트는 실수·오조작 방지용 UI 게이트로만 주장한다.
  비밀·과금 보호는 비용가드·확인 게이트가 따로 맡는다.
  CONTRACT·도움말·설정 화면·README 표기를 이 기준으로 맞췄다.

## 0.6.6 통합 (2026-12-18)

- 당시 명령 총 33개다(app_close_after_cancel 포함, 위 AU2 절 기준).
  이후 memory_preference_delete 추가로 현재 총 34개다(아래 AR2 절).
  권한은 명령 allow-* 34개 + core:event 2종 = 총 36개, 오류코드
  30개, 업체 11곳이 현재 수치다.
  이 절은 계약 모양 변경이 아니라 0.6.6 통합 사실의 기록이다.
  명령·인자·오류코드의 단일 기준은 위 목록과 AU2 절이다.
- 0.6.6 화면·전송 수정(초안·경쟁·기록 내보내기 범위, 답변 파일
  저장, 비교 초안·글자 수·Ctrl+Enter, 미저장 설정 업체 테스트
  차단, 한도 합산 제외, 키·주소 경합 차단, 답변·세션 상한,
  모의 잔존 방지, SSE·프로토타입·민감정보·스킬·MCP·메모리 결함
  수정, 권한 축소(명령 allow-* 34개 + core:event 2종 = 총 36개),
  시작 실패 표시·접근성)은 기존 명령
  모양 안에서 이뤄졌으며 새 명령을 추가하지 않았다.
- AU2 반영 사실: 삭제 fail-closed 분리(history·memory),
  skill root 로컬 폴더 한정, provider_set_key 입력 검증,
  중량 읽기 명령 동시성 상한(ipc_gate), 오류 에코 정제,
  개발자 모드 게이트의 표시 게이트 강등. 상세 수치는 위
  「IPC 경계·입력 검증 (지속작업 레인 AU2)」 절을 따른다.
- 개인정보·전송 고지(질문·첨부·스킬·대화 맥락의 업체 전송,
  본문 저장 기본 꺼짐, 기록 자동 만료 없음, 사용량·라우팅
  400일 보존, 기록 삭제 범위)는 루트 README 4종에 같은 의미로
  명시했다. 계약 동작 자체는 바뀌지 않았다.
- 앱 화면(UI)은 한국어 전용이며 오류 메시지도
  `CODE:한국어메시지` 형식이다. 설치 마법사만 한국어·영어를
  지원한다.

## 분야 교정·선호 학습 (지속작업 레인 AR2+BW2)

- 명령 총 34개다(memory_preference_delete 추가). memory_correct는
  once_key(선택) 인자를 받으며, 같은 키 재호출은 멱등이라 count·가중치가
  다시 쌓이지 않는다. 화면은 분야 선택 변경·토글만으로는 기록하지 않고
  실제 전송 성공 시에만 1회 기록하며, 같은 질문+같은 교정은 실행 안에서
  다시 기록하지 않는다.
- memory_get preferences는 manual_weight·learned_weight 성분을 함께
  보내며 총합 0 상쇄 성분도 표시한다. memory_preference_delete({code, confirm})는
  수동 성분만 개별 해제하고 남은 총합·성분을 돌려준다.
- 같은 교정 3회 이상이면 자동 판정이 원래 분야인 모든 질문에 전역
  자동 반영된다(명시 분야 선택 우선, 학습 뒤집기 뒤 교정은 연쇄
  적용, 순환 방지). preferences 가중치는 기록용 수치로 판정·업체
  순서에 직접 적용되지 않으며 화면도 그렇게 고지한다.

## 평가·개발자 화면 표시·모의 정합 (지속작업 레인 AO2+CF2)
- eval_run sets 구조 표시: 실앱 응답 세트에는 분야별·실패 표가 없으므로
  화면은 세트 요약 뒤에 최상위 by_category·failures(개발 문항 기준) 표를
  렌더하고 세트별 분해 불가임을 명시한다. 옛 결과에는 실행 시각(내 PC
  시간)·기준 버전(version, 없으면 앱 버전으로 대신 채우지 않고 "정보 없음")·세트 동결 시점(frozen_at)을
  표시해 신선도를 알 수 있게 한다.
- 모의 표기 구분: 브라우저 미리보기 fallback만 "미리보기 모의"로 적고,
  실앱 모의 모드(ollama_detect mock:true 포함)는 "모의 모드"로 적는다.
- 모의 routing_stats 수치 정합(AW2 분모 분리): total=eligible_total+
  excluded_blocked+excluded_cancelled+excluded_mock+excluded_test,
  success_rate=eligible_succeeded/eligible_total, failed=total-succeeded,
  by_status·by_day·by_specialty 합계가 total과 일치한다. days 입력
  검증(1~400 정수, 위반 INVALID_INPUT)과 since_unix(UTC 날짜 경계)도
  백엔드와 같다.
- 모의 계약 정합(EQ): app_get_info에 classifier_degraded 포함,
  provider_list는 매니페스트 displayName·note와 자체 상한 포함 유효
  rpd_limit(cloudflare 50·nvidia 100·glm 200·cohere 100·cerebras 200 등
  5업체 자체상한 값·rpd_limit_is_self_cap)를 그대로 따른다. MCP
  카탈로그는 백엔드 내장 4종(you-search·filesystem-readonly·web-fetch·
  sqlite-readonly, 전부 verified=false·기본 차단)과 동일하다. quota_get은
  미연결이어도 오늘 사용량을 0으로 지우지 않고 유지한다. settings_set
  (테마 열거값·불리언 타입)·onboarding_set(step 0~100 정수·provider
  식별자 형식)·routing_stats(days) 입력 검증을 모의에도 반영한다.
- 모의 오류 코드 도달 범위: SKILL_PATH_BLOCKED(경로 탈출 표기)·
  SKILL_TOO_LARGE(64KB 초과 모의 항목)·SESSION_LIMIT(대화 32개 상한)를
  모의에서도 도달 가능하게 했다. 실호출이 있어야만 나는 코드(NETWORK·
  TIMEOUT·KEY_INVALID·PAYMENT_REQUIRED·PROVIDER_ERROR·EMPTY_RESPONSE·
  PARTIAL_RESPONSE·ANSWER_TOO_LARGE), 실제 파일 상태 코드
  (SKILL_INVALID_ENCODING·SKILL_READ_FAILED), 모의에 없는 상태 코드
  (INTERNAL은 모르는 명령 전용이라 화면 경로에서 도달 불가,
  MANIFEST_FALLBACK은 매니페스트 폴백 자체가 모의에 없음,
  MOCK_MODE_BLOCKED는 미리보기 모의가 키 저장을 흉내만 내 도달 불가)는
  미리보기 모의에서 도달할 수 없으며, 이는 모의 한계로 명시한다
  (실앱 백엔드에서는 도달 가능). 모의 비교 차단 시도에서 비활성·
  매니페스트 폴백 종류가 생기지 않으므로 그 오류 코드 분기는 두지
  않는다(BR2 도달불가 분기 정리).

## 오류 코드·복구 안내 정합 (지속작업 레인 BR2)

- COST_GUARD_BLOCKED는 두 종류를 표식으로 구분한다. 확인하면 진행
  가능한 조건부 차단(조건부 업체 confirm 없음)만 메시지 맨 앞에
  `[확인 가능] ` 표식(error.rs COST_CONFIRMABLE_MARKER, contract.ts
  COST_CONFIRMABLE_MARKER, mock.ts 동일 문자열)을 달고, 모델·주소
  경성 차단(허용목록·공식 호스트·명시 차단)은 표식이 없다. 화면은
  표식이 있을 때만 확인 창·"확인하고 다시 시도" 버튼을 내고, 경성
  차단은 확인 유도 없이 사유와 "확인해도 진행할 수 없습니다" 조치만
  안내하며 AI 연결 화면 목적지 버튼을 낸다. 표식은 표시 전에 떼어
  내며, 비용가드 판정 자체(허용목록·호스트·confirm 강제)는 바뀌지
  않는다. CONFIRM_REQUIRED(동시 비교 확인)도 같은 확인 창 흐름이다.
- 복구 목적지는 ERROR_META destination으로 코드마다 고정한다
  (전 30종 분포: AI 연결 5종 BILLING_CONFIRM_REQUIRED·
  COST_GUARD_BLOCKED·KEY_INVALID·NOT_CONNECTED·PAYMENT_REQUIRED,
  설정 3종 DEVELOPER_MODE_REQUIRED·MCP_UNVERIFIED·
  MOCK_MODE_BLOCKED, 도움말 2종 INTERNAL·MANIFEST_FALLBACK,
  한도 9종 EMPTY_RESPONSE·NETWORK·PARTIAL_RESPONSE·
  PROVIDER_ERROR·QUOTA_EXCEEDED·SESSION_BUSY·SESSION_LIMIT·
  STREAM_LIMIT·TIMEOUT, 목적지 없음 11종 ANSWER_TOO_LARGE·
  CANCELLED·CONFIRM_REQUIRED·INVALID_INPUT·
  SENSITIVE_CONFIRM_REQUIRED·스킬 6종). 이 분포는 EQ2 절에서
  quota 6종·none 14종으로 대체됐다(ES2 수치 정정). check-settings를 전부
  AI 연결 화면으로 보내던 오배송은 없으며, check_ipc_types.py가
  전 코드 목적지와 재시도 확인 집합을 기계 검사한다(DQ2에서
  정확고정을 4종에서 전 코드로 확대).
- 토스트 오류는 복구 행동을 함께 낸다. 호출 쪽 16곳 전부가 재시도
  핸들러(삭제류는 확인 창부터 다시 거치는 버튼 재클릭)나 입력 복구
  핸들러(키를 비운 마법사 저장 실패는 입력 칸 포커스)를 전달하고,
  목적지·진단 복사 버튼은 코드 메타에서 자동으로 붙는다.
  fix-input 계열(스킬 6종·INVALID_INPUT·ANSWER_TOO_LARGE·
  BILLING_CONFIRM_REQUIRED)은 토스트와
  일반 패널 모두 "입력 고치기" 버튼을 내며, 핸들러가 없으면 현재
  화면 첫 입력 칸으로 포커스를 옮기는 기본 동작으로 무동작 버튼을
  만들지 않는다. SKILL_NOT_FOUND·SKILL_ROOT_NOT_FOUND도 이 동선이다.
- 중복 소모 가능 6종(CANCELLED·EMPTY_RESPONSE·NETWORK·
  PARTIAL_RESPONSE·PROVIDER_ERROR·TIMEOUT)은 ERROR_META
  retryConfirm=true이며, 패널·토스트 재시도 버튼은 중복 소모 확인
  창을 거친 뒤에만 다시 보낸다. SESSION_BUSY·SESSION_LIMIT·
  STREAM_LIMIT처럼 호출 전 대기로 막힌 코드는 확인 없이 재시도한다.
  업체 소모가 없는 로컬 작업(기록·기억 삭제, 설정 저장 등) 재시도는
  호출 쪽이 확인을 끈다.
- friendlyError는 CANCELLED·INVALID_INPUT에도 다른 코드와 같이
  ERROR_META hint를 붙인다(중복이면 생략).

## 권한·IPC 잔여 결함 수정 (지속작업 레인 CO2)

- 명령 총 34개·권한 총 36개(명령 allow-* 34개 + core:event
  listen/unlisten 2종)·오류코드 30종으로 수치 변경 없음.
  capabilities/default.json description의 옛 표기(명령 33개,
  chat-stream 이벤트만)를 현행(34개, 실사용 이벤트 chat-stream·
  app-close-requested 2종)으로 정정했다.
- core:event listen/unlisten 이벤트명 범위 축소는 Tauri 문법상
  불가해 적용하지 않았다. 근거: acl-manifests.json의
  core:event global_scope_schema가 null이고, tauri 2.13.1
  event plugin의 listen/unlisten 명령은 CommandScope를 받지
  않아 capability에 scope 항목을 적어도 런타임에서 이벤트명을
  제한하지 못한다(적으면 제한되는 것처럼 보이는 거짓 표기가
  된다). emit/emit-to 권한은 계속 주지 않으며, 화면이 구독하는
  이벤트는 위 2종뿐이다. 이 사유를 capabilities description에도
  적었다.
- 파괴적 삭제 confirm 패턴 통일: provider_delete_key·
  history_delete_one·memory_preference_delete·memory_delete는
  history_clear·memory_clear와 같은 confirm=true 필수 인자를
  받는다(생략은 인자 역직렬화 거부, false는 INVALID_INPUT으로
  아무것도 지우지 않음). conversation_clear는 단건(id 지정)은
  그대로이고, id 생략·빈 값 전부삭제만 confirm_all=true 명시를
  요구한다. 화면 호출부는 전부 확인 창 뒤 confirm=true를 보내며
  모의도 같은 강제를 흉내 낸다. 삭제 동작 신설은 없다.
- chat_cancel request_id 형식 검증과 sensitive_scan 상한
  262,144자 축소는 위 명령 줄을 따른다. 축소 고지: 종전
  2,000,000자까지 받던 직접 IPC 호출은 이제 262,144자 초과 시
  INVALID_INPUT이며, 화면 정상 경로(출처별 검사)는 영향이 없다.
- eval_run 자기승인 서술 정합: 개발자 모드는 settings_set으로
  누구나 켤 수 있어 보안 경계가 아니라는 기존 명시를 유지하고,
  평가 화면 배너에도 같은 문구(표시용 게이트·보안 경계 아님)를
  넣어 도움말·설정 화면·README·이 문서와 맞췄다. 게이트 동작
  자체는 바꾸지 않았다.

## IPC 경계 잔여 결함 수정 (지속작업 레인 DI2)

- 명령 총 34개·권한 총 36개·오류코드 30종·버전 0.6.6·스키마
  v5로 수치 변경 없음. app_close_after_cancel에 confirm 인자만
  추가했다(명령 신설 없음).
- 닫기 확인 정합: 위 app_close_after_cancel 줄 참조. 개발자
  모드 게이트 자기승인(settings_set으로 누구나 켤 수 있어 보안
  경계가 아님)은 문서화된 강등으로 기록만 유지하고 동작을
  바꾸지 않았다.
- force 전용 조건 백엔드 강제: 위 provider_set_key·
  provider_delete_key 줄 참조. 모의도 unknown 상태가 없어
  force=true를 항상 거부한다.
- 단위 문구 정정: key 4096바이트·base_url 2048바이트 검사와
  오류 문구(종전 "4096자·2048자")를 맞추고, 앞뒤 공백 trim
  허용·안쪽 공백 거부를 오류 문구와 도움말에 명시했다.
  model 200자는 문자 수 검사가 맞다.
- 빈 주소·모델 폴백: 생략·빈 문자열·공백만이면 기존 저장값
  유지, 저장값이 없으면 업체 기본값, 기본값 없는 custom은
  저장 불가. 도움말 키 발급 절에도 같은 내용을 적었다.
- Attempt.error_code 강등 일관 적용: 명시 코드와 코드 모양
  접두사가 미등록이면 err()와 같은 normalize_error_code로
  INTERNAL 강등한다. 등록 코드·코드 없는 차단(null)·성공은
  그대로다.
- 명령군 세마포어 검토 결과: async blocking 6개 중 업체 키
  쓰기군(provider_set_key·provider_delete_key 실행 2+대기 4)과
  닫기군(app_close_after_cancel 실행 1+대기 0)에 HeavyGate를
  적용했다. 전송군(chat_send·chat_stream_start·provider_test)은
  DB 리스 상한(MAX_CONCURRENT_STREAMS=2)이 실행을 묶고 초과분이
  리스 획득에서 즉시 거부돼 별도 세마포어를 겹치지 않았다.
  동기 명령 18개는 Tauri 메인 스레드 직렬 실행으로 동시 실행이
  없고 전부 짧은 DB·메모리 연산이라, 세마포어 대기를 걸면 UI
  스레드만 멈추므로 적용하지 않았다. 무거운 읽기는 기존 async
  게이트군(classify·읽기·스킬·스캔·eval·ollama)이 맡는다.

## 오류 복구 잔여 결함 수정 (지속작업 레인 DQ2)

- 명령 총 34개·권한 총 36개·오류코드 30종·버전 0.6.6·스키마
  v5로 수치 변경 없음. 오류 코드 신설·삭제 없이 기존 30종
  안에서 재배정·표기 정정만 했다. BR2 조치(COST_GUARD 분리,
  중복소모 확인 6종, 토스트 복구 핸들러)는 유지한다.
- 업체 테스트 목적지: provider_test 결과에 error_code를 실어
  ok:false 차단·실패와 예외 경로 모두 목적지·진단 버튼을 낸다
  (위 provider_test 줄 참조). 모의도 같은 코드를 낸다.
- 토스트 전달=표시: 호출 쪽이 retry·fixInput 핸들러를 명시로
  전달하면 코드 메타 retryable/action과 무관하게 버튼을
  표시한다(과금 확인·경성 비용가드 재시도만 제외). 목적지
  생략 규칙은 errorDestination 단일 판정(목적지 없음 또는
  이미 그 화면이면 생략)으로 패널·토스트·업체 카드·업체
  테스트 네 경로를 통일했다.
- CANCELLED 중복확인 과잉 해소: 취소된 작업의 재시도에는
  중복 소모 확인 창을 다시 묻지 않는다. ERROR_META
  retryConfirm 6종 집합은 그대로 두고 실행 지점에서만
  CANCELLED를 제외하며, 힌트도 확인 창 문구를 빼고 소모
  가능성만 고지한다.
- 코드 없는 차단 attempt 재배정: 전 후보 실패 변환에서 코드
  없는 blocked는 EMPTY_RESPONSE가 아니라 NOT_CONNECTED,
  cancelled는 CANCELLED, 그 밖의 코드 없는 실패는 INTERNAL로
  둔다. EMPTY_RESPONSE는 업체가 실제로 빈 응답을 보낸 경우만
  쓴다.
- BILLING_CONFIRM_REQUIRED 3열 정합(KY): retryable=false·
  action=fix-input(과금 확인 체크 고치기)·destination=
  providers로 맞췄다. 종전 action=confirm은 같은 요청 재시도
  로 풀리는 것처럼 보여 패널·토스트·마법사 세 경로에서 복구
  버튼 분기가 누락됐다.
- CONTRACT 수치·목록 정정: 토스트 호출 쪽 16곳, fix-input
  계열 목록, 목적지 전 30종 분포, 옛 명령 총수 표기의 당시
  표기를 현행(34개)과 구분했다. 평가 신선도 문구는 기준
  버전이 없으면 앱 버전으로 채우지 않고 "정보 없음"으로
  정정했다(MI).

## 키 저장 정합 (지속작업 레인 EA2)

- 명령 총 34개·권한 총 36개·오류코드 30종·버전 0.6.6·스키마
  v5로 수치 변경 없음. provider_set_key·provider_delete_key에
  expected_last4·expected_key_state 선택 인자만 추가했고,
  key_state에 mismatch 값, SetKeyResult에 verified,
  DeleteKeyResult에 key_delete_state를 추가했다(명령 신설 없음).
- last4 소급 마스킹: 구 DB 임의 길이 last4는 열 때 ****/NULL로
  정리하고, 읽기·저장 시점에도 정확히 4자 형식을 강제한다.
  짧은 키의 옛 끝자리 표시는 목록 조회 때 ****로 교정한다.
  표시 끝자리는 실제 키에서 뽑은 값만 보내며 확인할 수 없으면
  ****로 가린다(모의 목록 포함).
- unknown 판정 분리(EL2 절로 대체됨 — 아래 서술은 현행이 아님):
  키 없는 ollama는 읽기 실패여도 unknown이
  아니고, connected_flag만 있는 비로컬 업체는 missing이다.
  현행은 EL2 절 기준이다: 키 없는 ollama도 저장소 읽기 실패면
  unknown으로 분리해 connected=false로 표시한다.
  빈 문자열 키는 saved·orphan·실제 연결로 세지 않으며,
  표시와 실제 키가 다르면 mismatch로 연결 표시를 하지 않는다.
  온보딩 실제 연결 판정도 같은 스냅샷을 써 빈 키·불일치 키·
  비활성 업체를 제외한다.
- 키 전문 최소화: 목록·상태 판정은 존재·끝자리만 확정한다.
  Windows keyring API 한계로 전문 수신이 불가피한 경로는 수신
  즉시 수동 소거하고 판정만 남긴다. IPC로 받은 키와 백업한 옛
  키도 사용 뒤 수동 소거한다(zeroize 의존성 추가 없음).
- 비원자 오표시 완화: 목록·저장·삭제는 업체별 설정 락 안에서
  DB 메타와 키 판정을 한 스냅샷으로 읽는다. 두 저장소 크래시
  창은 변경 전 의도 기록(스키마 변경 없음, 키 원문 없음)과
  다음 조회·변경 때의 대조 복구로 완화하며, 확정할 수 없는
  의도는 버리고 목록 상태로 드러낸다.
- 확인 결합 CAS·사후 검증: expected_last4·expected_key_state가
  실행 직전 상태와 다르면 바꾸지 않고 거부하고, force 조건은
  실행 직전에 다시 검사한다. 저장·삭제 성공은 재조회로 확정된
  경우에만 단정한다(verified·key_delete_state).

## 전역 UI·토스트 결함 수정 (지속작업 레인 EG2, 감사 OH·OU·NJ 후속)

- 명령 총 34개·권한 총 36개·오류코드 30종·버전 0.6.6·스키마
  v5로 수치 변경 없음. 프론트(main.ts·contract.ts·styles.css)와
  검사기만 바꿨고 백엔드 명령·인자·오류 코드는 그대로다.
- 토스트 심각도 계약(OU): 오류 코드별 심각도를 contract.ts
  ERROR_META severity에 고정한다. alert(즉시 고지)는 과금·보안·
  내부 오류 8종(BILLING_CONFIRM_REQUIRED·COST_GUARD_BLOCKED·
  INTERNAL·MANIFEST_FALLBACK·MCP_UNVERIFIED·PAYMENT_REQUIRED·
  SENSITIVE_CONFIRM_REQUIRED·SKILL_PATH_BLOCKED)이며, 미등록
  코드·형식 불일치 오류도 alert다. 나머지는 polite다. alert
  토스트는 접수 즉시 live-alert(role=alert)로 고지하고 대기열
  맨 앞으로 가며, 표시 시 중복 고지하지 않는다. polite는
  live-announcer(role=status)로 순서대로 읽힌다. assertive
  고지는 polite 고지 대기열 뒤에서 기다리지 않는다.
- 토스트 큐 상한·병합 규칙(OU·OF): 대기 상한은 5건 하드
  상한이다(표시 중 1건 별도). 같은 문구는 하나로 병합하되 복구
  행동 버튼은 라벨 기준으로 합쳐 보존하고(같은 라벨은 최신
  행동으로 교체), 심각도는 높은 쪽으로 올리며 alert 승격 시
  즉시 고지하고 대기열 맨 앞으로 옮긴다. 대기 초과 시 버리는
  순서는 polite·행동없음 → alert·행동없음(이미 즉시 고지됨) →
  polite·행동있음(alert+행동 신규일 때만)이며, 전부
  alert+행동이면 신규 표시를 받지 않되 alert 고지는 잃지
  않는다. 행동 있는 토스트를 우선 보존하는 DJ2 기본 동작과
  큐 일시정지(hover·focus·dialog)는 유지한다.
- 정적검사 고정(OU): check_ipc_types.py가 ERROR_META severity
  전수·alert 8종 집합과 main.ts 바늘(즉시 고지·병합·상한·배너
  동기화·다시 확인 버튼·포커스 유효성)의 위치·횟수를 정확히
  대조한다.
- 온보딩 연결 배너 회복(OH): 안내 완료 뒤 업체 목록 조회 실패로
  뜬 "연결된 AI가 있는지 확인하지 못했습니다" 배너는 이후 재조회
  성공(adoptProviders 단일 지점) 시 해제되고, 재실패 시 이전
  조회값 시각을 포함해 갱신된다. 사용자는 "이 안내 닫기"로 숨길
  수 있고, 회복 뒤 재실패처럼 상태·문구가 바뀌면 다시 표시된다.
  모의 상태에서는 표시하지 않는다.
- 포커스 기억 오염(OH): 화면별 포커스 기억은 본문(#screen) 안
  요소만 기록한다(내비·토스트·모달·마법사·배너 제외). 복원 대상은
  연결됨·보임·비활성 아님·hidden/inert/aria-hidden 밖·disabled
  fieldset 밖을 검사하고(isFocusableRestoreTarget), 폴백 순서는
  기억한 본문 요소 → 화면 내 대체 요소 → 화면 제목이다. 유효하지
  않은 기억은 지운다. AQ2 포커스 복원과 CM2 토스트 포커스 복원은
  유지한다.
- 빈 상태 다시 확인(OH): 홈(쓸 수 있는 AI 없음)과 비교(2개
  미만) 빈 상태에 "연결 상태 다시 확인" 버튼을 둔다. 누르면
  캐시를 건너뛰고 업체·한도를 새로 조회해 같은 화면을 다시
  그리며, 실패 시 신선도 배너(role=alert)와 alert 토스트로
  알린다. 초안·첨부는 유지된다.
- NJ 빈 간격(배너 66px+classify-bar 80px=146px): 숨긴 배너와
  classify-bar가 자리를 유지하는 것은 표시·해제 때 아래 내용이
  흔들리지 않게 하는 의도이며 styles.css 주석에 명시했다.
  인쇄에서는 자리를 제거한다. 실화면 판단 항목이라 레이아웃은
  바꾸지 않았다.

## Ollama·키 상태 결함 수정 (지속작업 레인 EL2, 감사 PL·PX·PV·OW 후속)

- 명령 총 34개·권한 총 36개·오류코드 30종·버전 0.6.6·스키마
  v5로 수치 변경 없음. ollama_detect 반환에 models_truncated
  필드만 추가했다(명령·인자 신설 없음).
- unknown 은폐 해소: 키 저장소 읽기 실패(Unreadable)는 로컬·키
  표시 유무와 무관하게 key_state=unknown이다. 키 없는 ollama도
  connected=false·excluded_kind=not_connected로 분리해 카드·
  마법사 확인 뒤 저장(빈 키 포함)·강제 해제 경로를 노출하고,
  온보딩 실제 연결(has_real_connection·wizardUsableConnection)
  로도 세지 않는다. EA2의 "키 없는 ollama는 unknown 아님"은
  이 절로 대체된다.
- local 정본 통일: 로컬 판정은 ProviderDef::is_local 하나이며
  송신 local(provider_list·quota_get)은 격리 중에도 ollama만
  true다. 격리는 conditional·manifest_warning·excluded_kind로
  따로 표시하고, 프론트 전 게이트는 isOllamaLocal 하나로 본다.
  격리 ollama에 조건부·로컬 배지를 동시 표시하지 않으며,
  마법사 모델칸·감지·비기본 주소 경고·빈 키 저장이 격리
  상태에서도 로컬 기준으로 동작한다. auto-charge-risk 이중
  차단은 유지한다.
- 절단 플래그: parse_ollama_tags가 models_truncated를 함께
  돌려주고 types·contract·ipc.generated·mock·감지 정리
  (ollamaDetectSummary)까지 관통한다. 정확히 200개는 절단이
  아니며, 플래그 없는 구버전 응답에서 200개면 가능성만 알린다.
- 이름·원격 판정 경계: 표시 이름은 name·model 중 비어 있지
  않은 첫 값이고 클라우드 패턴은 양쪽을 검사한다. 원격 표시
  필드(remote_host·remote_model 등) 제외와 제외 개수 정합,
  감지 고정 127.0.0.1:11434는 유지한다.
- 모의 문구 통일: 미리보기 모의는 "미리보기 모의 결과입니다.
  실제 로컬 호출은 하지 않았습니다.", 실앱 모의 모드는
  "모의 모드 결과입니다. 실제 로컬 호출은 하지 않았습니다."로
  접미사를 통일한다.

## 매니페스트 정본 격리·업체 문구 (지속작업 레인 EO2, 감사 PW·QM·QY 후속)

- 명령 총 34개·권한 총 36개·오류코드 30종·버전 0.6.6·스키마
  v5로 수치 변경 없음. IPC 필드 신설·삭제도 없다.
- 정본 격리: modality·executor·freeTier·warnings·keyUrl·
  displayName·note·resetNote·auth를 포함한 안전·과금 항목은
  코드 정본표(manifest::PROVIDER_CANONICAL)와 대조하며,
  매니페스트 단독 수정은 그 업체만 격리 차단한다. cross 대조
  전용 오류(순서 셔플 포함)도 후보·가드까지 격리로 전파된다.
- conditional 분리: conditional은 정본 freeTier=conditional
  업체(cerebras·custom)만 true다. 격리는 excluded_kind=
  manifest_fallback와 manifest_warning으로 따로 표시하며,
  local=true와 conditional=true가 함께 나가지 않는다. 격리
  ollama는 다운로드 링크·한도 없음 안내문을 정본으로 유지한다.
  EL2 절의 "격리는 conditional·..." 표기는 이 절로 대체된다.
- 제외 우선순위: manifest_fallback > not_connected >
  guard_blocked > disabled > cooldown > quota_exceeded >
  needs_confirm. 격리·가드 차단은 disabled/cooldown보다 앞선다.
- 한도 근거: SambaNova 공식 수치(모델별)를 업체 합산으로
  적용하는 차원은 conservative로 표시한다(수치 변경 없음).

## IPC 게이트·차단기록·입력상한 (지속작업 레인 EQ2, 감사 QO·RF 후속)

- 명령 총 34개·권한 총 36개·오류코드 30종·버전 0.6.6·스키마
  v5로 수치 변경 없음. IPC 필드 신설·삭제도 없다. confirm
  bool 위협모델은 결정 사항이라 동작을 바꾸지 않았다.
- 전송군 동시성(결함1): chat_send·chat_stream_start·
  provider_test에 전용 SEND_GATE(실행 4+대기 0, 초과 즉시
  STREAM_LIMIT)를 걸어 준비 구간(검증·분류·민감정보·차단기록)
  까지 포함한 IPC 진입을 묶는다. 서비스 begin_send_op에도
  admitted 상한 8(MAX_SEND_ADMITTED)을 두어 내부 호출 경로까지
  같은 경계를 지키며, 계수는 슬롯 리스 가드로 인계돼 실호출
  종료까지 유지된다. 실호출 자체의 DB 리스 상한 2는 그대로다.
- 차단기록 상한(결함2): routing_log blocked 기록은 최근 60초
  60건까지만 남기고 초과분은 기록을 생략한다(record_routing이
  Ok(0) 반환, 0=생략). 차단 응답·오류 자체는 그대로 나가며
  통계는 분당 상한까지만 반영된다. 성공·실패·취소·모의
  기록은 제한하지 않는다.
- 입력상한 선검사(결함3): 문자 수 검사는 바이트 길이 선검사
  뒤 상한+1자까지만 센다(질문 100,000자·총량 200,000자·
  민감정보 262,144자·표본 4,000자). 첨부 원본 이름 상한은
  1,024자이며 정제·복제 전에 거부한다. prepare_chat은
  mode·분야 코드·대화 id·질문 길이·첨부 개수/이름/바이트·
  총량 하한을 결합·분류보다 먼저 보고, confirmed_providers·
  client_request_id 형식과 provider_test 업체 존재 검사도
  준비·게이트보다 먼저 본다. 프론트·모의도 같은 선검사를 한다.
- 동기 명령 전환(결함4): onboarding·history·memory·settings·
  mcp·conversation_clear를 async+게이트(읽기 READ_GATE,
  쓰기 WRITE_GATE 2+4)로 옮겼다. 동기 명령은 app_get_info·
  fields_list·chat_cancel 3개만 남는다. 명령 수·인자·권한은
  그대로다.
- provider_list 복구(결함5): 비모의 목록 조회는 의도 복구·
  last4 교정 구간을 쓰기 작업 게이트로 계수하고 복구를 후보
  생성 전에 끝낸다. 종료 마감 중이면 복구·교정을 연기하고
  목록만 돌려주며 남은 의도는 다음 조회에서 복구된다.
- HeavyGate 대기(결함6): 실행 permit 대기는 30초 상한이 있어
  시간 초과 시 예약을 반납하고 게이트 코드로 거부하며,
  실행 직전 종료 마감을 다시 검사해 종료 판정 뒤 큐에서
  깨어난 작업이 새로 시작되지 않는다(닫기군 자체는 예외).
  게이트 거부 코드는 명령군별로 읽기·쓰기·닫기 SESSION_BUSY,
  전송 STREAM_LIMIT다.
- 전송 분류 표본(결함7): 전송 분류도 미리보기와 같은
  4,000자 앞 3/4+뒤 1/4 표본을 쓴다. 미리보기 판정과 전송
  판정이 긴 질문에서도 어긋나지 않으며, 전송 본문 자체는
  전문이 나간다. 4,000자 초과 질문의 교정 기록 제외는 유지한다.
- 오류 목적지(결함8): SESSION_BUSY·SESSION_LIMIT·
  STREAM_LIMIT의 destination은 quota가 아니라 none이다
  (현재 화면에서 대기·재시도). 목적지 분포는 providers 5·
  settings 3·help 2·quota 6·none 14·home 0이다.
  costConfirmable이면 action=confirm과 함께 destination도
  none으로 강제한다(확인 창이 복구 수단).
- 비활성 코드 보존(결함9): Disabled는 구조화 사유
  (DisabledReason: 코드+문구)로 파싱하며, 차단 시도
  error_code·호출 직전 건강 재조회·업체 테스트 세 경로가
  같은 매핑을 쓴다. PAYMENT_REQUIRED·KEY_INVALID가
  NOT_CONNECTED로 뭉개지지 않고, 코드 없는 옛 사유는
  KEY_INVALID로 본다. DB 저장 문자열과 스키마 v5는 그대로다.
  provider_test 비활성 error_code도 실제 코드를 돌려준다.
- capabilities $schema(결함10): gen/schemas는 빌드 생성물이라
  공개본에 없으므로 dangling 참조인 $schema 키를 양 트리에서
  제거했다. 권한 36개 목록은 그대로다.
- 정적검사 범위화(결함12): check_ipc_types의 main.ts 바늘은
  전체 횟수와 지정 범위(함수·화면 앵커 구간) 안 횟수를 함께
  고정한다.
- 모의 정합(결함13·14): provider_test 모의는 백엔드 제외
  우선순위(가드>비활성>쿨다운>한도 전 차원)를 따르고 비활성
  사유·코드와 쿨다운 종료 시각을 보존한다. 비교 모의는
  confirmed_providers 미제출이면 조건부·비조건부 전부
  차단하고 한 곳도 호출하지 않으며, 형식·개수·id 검증,
  첨부·총량 200,000자 검사, 종류별 blocked error_code
  분리(가드/비활성 저장 코드/쿨다운·한도/미연결)를 백엔드와
  맞췄다. 모의 게이트도 전송·쓰기·닫기군까지 흉내 낸다.
- main.ts(결함15): assertive 고지는 진행 중 polite 고지의
  900ms 간격 타이머를 취소하고 즉시 실행된다. 파일 저장
  실패·종료 중 전송 차단·입력 손실·첨부 전량 거부 등 명확한
  실패·차단 직접 토스트는 alert 심각도로 보낸다. 빈 키
  ollama 저장 문구의 "강제 저장"은 버튼·제목과 맞춰
  "확인 뒤 저장"으로 통일했다(강제 교체·강제 해제 기능과
  고지는 유지).

## 스킬·MCP·온보딩 결함 수정 (지속작업 레인 ES2)

- 명령 총 34개·인자 총 67개·권한 총 36개·오류코드 30종·버전
  0.6.6·스키마 v5로 수치 변경 없음. mcp_list 원소에 consentable
  필드만 추가했다(명령·인자 신설 없음). 타입 대조는 49쌍이다.
- MCP 잠금 경합: 서비스 상태는 읽기 잠금으로 들어가고 허용 잠금은
  파일 잠금 대기·영속 구간에 잡지 않아 목록·동기 IPC가 함께
  멈추지 않는다. 화면 mcp_set_allowed는 15초 타임아웃+타임아웃 시
  목록 재조회로 mcpBusy 고착을 막는다(적용 여부 불명 고지 포함).
- MCP 상태 로드 실패는 빈 허용으로 위장하지 않고 경로·사유를
  보존해 목록에서 오류로 드러내며, 파일이 고쳐지면 다음 조회·
  변경에서 복구된다. 목록은 매번 디스크를 다시 읽어 타 프로세스
  변경을 반영한다(원자 rename이라 잠금 없이 읽어도 전체 단위).
- RestorePending 이중 소유: 정체성 대조는 토큰+길이로 해 하트비트
  수정시각 갱신만으로 복원 창이 생기지 않게 하고, 복원 대기 claim이
  있으면 새 잠금 생성을 막으며, 소유자가 떠난 claim은 되살리지
  않는다. 고아 스윕 own_token 인자는 사문화라 제거했다.
- consentable 표시 정합: 검증됐지만 범위·정의가 비면 미검증
  문구가 아닌 별도 차단 사유를 쓰고 화면 토글·배지가 같은 값을
  본다. 화면은 MCP id 중복·공백을 손상 응답으로 거부하고 차단
  사유 DOM id는 순번으로 만든다.
- 온보딩: verified=false·connected 아님 저장은 실제 연결로 세지
  않고 4단계로 가지 않는다. 실패 패치 재시도는 더 최근 저장이
  성공했으면 옛 패치를 다시 보내지 않는다. 모의 온보딩 완료
  판정은 백엔드·화면과 같은 기준(연결+키 상태+제외 없음)이다.
  조건부 업체만 연결한 기존 done 재오픈 정책과 Ollama 저장만으로
  완료 판정 의도는 결정 사항이라 바꾸지 않았다.
- 타임아웃: provider_list 7곳(15초)·skill_list(35초)·
  skill_read(15초)에 무응답 타임아웃을 걸었다. skill_read 응답
  id가 고정한 선택과 다르면 보내지 않는다.
- 스킬: 목록 조회 실패 시 경로 편집으로 비운 이전 목록·선택을
  복원한다. id 앞뒤 공백·비정규 표기(//·./·끝 공백/점 접힘)는
  정규화하지 않고 거부하며 응답 id는 canonical 표기다. 모의도
  같은 검증이다.
- 도움말: 동의 결합 해시 구성에 항목 id를 명시하고 앞 12자리
  표시를 적었다. 스킬 제외 개수는 하한("최소 N개")임을 명시했다.

## 접근성·토스트·전역 UI 결함 수정 (지속작업 레인 ET2, 감사 QK/RD/RY 후속)

- 명령 총 34개·인자 총 67개·권한 총 36개·오류코드 30종·버전
  0.6.6·스키마 v5로 수치 변경 없음. 프론트(main.ts)와 검사기·
  문서만 바꿨고 백엔드 명령·인자·오류 코드는 그대로다. EG2 절의
  "alert 대기열 맨 앞·assertive 앞 삽입" 서술은 이 절로 대체한다.
- 라이브 고지(announce): 대기 상한 8건 하드 상한, 같은 문구·같은
  심각도 중복 접수 금지. assertive는 기존 assertive 뒤·polite
  앞에 넣어 alert끼리 접수 순서를 지키고, polite가 2회 밀리면
  다음 assertive보다 먼저 읽힌다. 진행 중 고지 타이머는 취소하지
  않아 앞 고지가 절단되지 않으며, 간격은 문구 길이 비례
  0.9~2초이다. 상한 초과 생략분은 건수를 모아 대기열이 비는
  시점에 한 번 알린다.
- 토스트 표시 순서: alert끼리 접수 순서(FIFO), polite보다 먼저
  표시한다. 표시 중 polite는 남은 시간·행동을 보존해 대기열로
  되돌리고 alert를 즉시 표시하되, 포커스·마우스 올림으로 읽는
  중이면 선점하지 않는다. polite가 15초 이상 기다리면 다음
  표시에서 먼저 보여 기아를 막는다. 최대 표시 시간은 10초이며,
  뒤에 대기가 2건 이상 쌓이면 행동 없는 표시 시간을 5초
  (4건 이상이면 3.5초)로 줄여 polite 지연을 묶는다.
- 토스트 폐기: 대기 상한 5건은 유지한다. 초과 시 행동 없는
  오래된 알림부터 버리고, 대화상자가 열려 있는 동안은 행동
  있는 알림을 버리지 않는다. 버리거나 받지 못한 알림과 행동
  상한(4개)으로 밀려난 행동은 건수를 모아 요약 토스트로
  알린다(무음 폐기 금지). 행동 실행이 예외를 던져도 토스트는
  종료되고 실패를 alert로 알리며, 이중 클릭으로 두 번 실행되지
  않는다.
- 대화상자와 토스트: 토스트는 대화상자 위에 표시되며 inert로
  잠그지 않아 Alt+T·클릭으로 행동 버튼에 닿을 수 있다. 타이머는
  대화상자 중 멈추고, 닫힐 때 행동 있는 알림이 남아 있으면
  Alt+T 접근을 다시 고지한다. 알림 버튼에서 Esc는 대화상자 중
  포커스만 대화상자로 돌리고, 대화상자가 없으면 알림을 닫는다.
  전환 뒤에도 포커스가 토스트 안에 있으면 focus 일시정지를
  유지하고, 포커스가 밖으로 나가거나 토스트 묶음이 끝나면
  복원 대상을 지워 stale 복원을 막는다.
- 입력 합산·미리보기 지연 고지: 세대 검사와 발화 시점 재계산을
  거쳐 현재 합산만 읽고, 화면 이탈·전송·초기화 취소 뒤에는
  읽지 않는다. 미리보기가 낡으면 대기 중 옛 요약 고지를 취소한다.
  home-send-note는 라이브 영역이 아니며 변경 시에만 다시 쓴다.
- 포커스 기억: 본문 DOM이 실제로 그려진 화면(renderedScreen)과
  현재 화면이 같을 때만 기록하고, 같은 키 요소가 여럿이거나
  상태 안내·라이브 영역 요소는 기록·복원하지 않는다.
- 배너·대화 상태바: 같은 문구·같은 내용은 다시 그리지 않아
  재고지와 닫기·새 대화 버튼 포커스 소실을 막고, 내용이 바뀌어
  교체될 때는 같은 키 버튼·summary로 포커스를 이어 붙이며
  details 열림 상태를 보존한다. 배너 닫기 버튼 aria-label은
  안내 문구 앞부분을 포함해 구분된다.
- 단축키·포커스 가둠: 글자 입력 칸(텍스트·검색·비밀번호·숫자·
  날짜 등)과 선택 칸·IME 조합 중만 Alt+T·화면 이동 단축키를
  막고, 체크 상자·라디오·슬라이더·파일 선택 칸에서는 동작한다.
  도움말·README 서술을 같은 기준으로 맞췄다. trapDialogKeys는
  summary·contenteditable·미디어 컨트롤·양수 tabindex를 포함하고
  tabindex="-1"·hidden 입력·disabled fieldset·inert/aria-hidden
  안 요소를 제외하며, 라디오 그룹은 그룹당 1개만 순환에 넣는다.
  NJ 빈 간격 146px(배너 66px+classify-bar 80px)는 실화면 판단
  사항이라 동작·레이아웃을 바꾸지 않았다(사실만 분리).
- 진단 로그(startup-error.log)는 데이터 폴더(알 수 없으면 임시 폴더의 PickZero 아래)에 새 기록을 붙이며, 256KiB를 넘으면 이전 파일을 .old 1개로 밀어내고 새로 쓰되 .old가 링크이거나 회전에 실패하면 제자리에서 비워 새로 써 .old가 새로 남지 않을 수 있고, 로그 경로 자체가 링크이거나 일반 파일이 아니면 기록을 거부한다. 기록 삭제·전부 삭제로는 진단 로그를 지우지 않는다.
