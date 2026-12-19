#!/usr/bin/env python3
"""PickZero IPC 타입·오류 코드 대조 검사 (수동 실행, 빌드 자동생성 아님).

사용법: python3 app/scripts/check_ipc_types.py   (어느 폴더에서 실행해도 됨)
제외 규칙(DT2): Rust 원본은 app/src-tauri/src/**/*.rs만 센다.
tmp/**(tmp/lane1-backup 옛 .rs 포함)는 계수·오류 코드 스캔에서 제외한다.
음성 시험: app/tools/check_front_selftest.py
의존성: python3 표준 라이브러리만. 네트워크 없음.

두 벌의 타입을 함께 지킨다:
  - src/ipc.generated.ts: gen_ipc_types.py가 Rust 원본에서 생성한 엄격
    미러(구조체 49개+열거형). 이 검사는 생성본이 최신인지 바이트 대조한다.
  - src/contract.ts: 화면용 관대 계약(이름 축약, 구버전·모의 대비 선택
    필드). 필드 단위 대조로 드리프트만 잡는다.

실패(종료코드 1):
  - 생성본(ipc.generated.ts)이 Rust 원본과 다름 (재생성 필요)
  - TS 필수 필드가 Rust 구조체에 없음 (화면이 undefined를 읽게 됨)
  - Rust Option 필드를 TS가 필수·non-null로 선언
  - 기본 타입 범주 불일치 (String/bool/숫자/Vec)
  - 중첩 구조체 참조 불일치 (Vec<RouteCandidate>인데 Candidate[]가 아님 등)
  - error.rs ERROR_CODES와 contract.ts ERROR_CODES 집합 불일치
  - ERROR_META(힌트·재시도·행동·복구 목적지·재시도 확인·심각도)가
    30개 코드를 전수 수록하지 않거나, 목적지 오배송·재시도 확인
    집합·심각도(alert 8종) 집합이 어긋남 (BR2·EG2)
  - 전역 UI 정적 바늘(EG2): 토스트 심각도 즉시 고지·병합·대기 상한,
    온보딩 배너 동기화, 빈 상태 다시 확인, 포커스 유효성 검사의
    범위(main.ts 앵커 구간)·횟수가 고정값과 다름
  - ParsedIpcError 구조화 필드(code/message/hint/retryable/action/
    destination/retryConfirm/severity/costConfirmable/sensitiveScope/raw) 누락
  - Rust 코드에 미등록 오류 코드 리터럴 사용
경고만:
  - Rust 필드가 TS에 없음 (백엔드가 더 보내는 경우, 화면은 무시)
  - TS 선택 필드가 Rust에 없음 (허용 목록 밖이면 경고)
  - 프론트(main.ts·mock.ts)의 미등록 오류 코드 리터럴
  - 매핑·미매핑 목록에 없는 새 Rust IPC 구조체 / TS 인터페이스
  - IPC_STRUCTS·NON_IPC_SERIALIZE에 없는 새 Serialize 구조체
정보:
  - 관대 필드 수: Rust 필수인데 contract.ts가 선택으로 둔 필드(모의·구형식
    대비 의도된 완화. 엄격 형태는 ipc.generated.ts가 보장한다)
"""
import re
import sys
from pathlib import Path

sys.dont_write_bytecode = True  # scripts/__pycache__를 남기지 않는다
sys.path.insert(0, str(Path(__file__).resolve().parent))
import gen_ipc_types as gen

APP = gen.APP
RUST_SRC = gen.RUST_SRC
errors, warnings = [], []
lenient = 0

# Rust 구조체 -> TS 인터페이스 매핑. 파일명을 함께 적어 동명 구조체를 구분한다.
# gen_ipc_types.IPC_STRUCTS 49개 전수와 1:1이어야 한다(아래에서 검사).
MAPPING = [
    ("types.rs", "AppInfo", "AppInfo"),
    ("types.rs", "ProviderView", "Provider"),
    ("types.rs", "OllamaDetectResult", "OllamaDetect"),
    ("types.rs", "SetKeyResult", "SetKeyResult"),
    ("types.rs", "DeleteKeyResult", "DeleteKeyResult"),
    ("types.rs", "TestResult", "TestResult"),
    ("types.rs", "ClassifyResult", "ClassifyResult"),
    # DZ2: IPC 실제 반환형은 ClassifyView(flatten+구조화 뒤집힘 필드)이며
    # 화면 계약 ClassifyResult가 그 형태를 받는다.
    ("types.rs", "ClassifyView", "ClassifyResult"),
    ("types.rs", "RouteCandidate", "Candidate"),
    ("types.rs", "RoutePreview", "RoutePreview"),
    ("types.rs", "Attempt", "Attempt"),
    ("types.rs", "Answer", "Answer"),
    ("types.rs", "ChatResult", "ChatResult"),
    ("types.rs", "QuotaView", "Quota"),
    ("types.rs", "Attachment", "Attachment"),
    ("types.rs", "ChatStreamStartResult", "ChatStreamStartResult"),
    ("types.rs", "ChatCancelResult", "ChatCancelResult"),
    ("types.rs", "SensitiveFound", "SensitiveFound"),
    ("types.rs", "SensitiveScanResult", "SensitiveScanResult"),
    ("types.rs", "StreamEventPayload", "StreamPayload"),
    ("types.rs", "HistoryView", "HistoryItem"),
    ("types.rs", "HistorySnapshot", "HistorySnapshot"),
    ("types.rs", "DeleteHistoryResult", "DeleteHistoryResult"),
    ("types.rs", "FieldView", "FieldInfo"),
    ("types.rs", "Settings", "Settings"),
    ("types.rs", "ConversationClearResult", "ConversationClearResult"),
    ("service.rs", "RoutePreviewFull", "RoutePreviewFull"),
    ("service.rs", "ChatSendResult", "ChatSendResult"),
    ("service.rs", "StreamStartResult", "StreamStartResult"),
    ("memory.rs", "Onboarding", "Onboarding"),
    ("memory.rs", "Correction", "MemoryCorrection"),
    ("memory.rs", "Preference", "MemoryPreference"),
    ("memory.rs", "MemoryView", "MemoryData"),
    ("memory.rs", "PreferenceDeleteResult", "MemoryPreferenceDeleteResult"),
    ("memory.rs", "MemoryClearResult", "MemoryClearResult"),
    ("mcp.rs", "McpEntryView", "McpItem"),
    ("skills.rs", "SkillMeta", "SkillMeta"),
    ("skills.rs", "SkillListResult", "SkillListResult"),
    ("skills.rs", "SkillSensitiveFound", "SkillSensitiveFound"),
    ("skills.rs", "SkillBody", "SkillBody"),
    ("db.rs", "RoutingProviderStats", "RoutingProviderStats"),
    ("db.rs", "RoutingSpecialtyStats", "RoutingSpecialtyStats"),
    ("db.rs", "RoutingStatusStats", "RoutingStatusStats"),
    ("db.rs", "RoutingDayStats", "RoutingDayStats"),
    ("db.rs", "RoutingStats", "RoutingStats"),
    ("eval.rs", "CategoryStat", "EvalCategory"),
    ("eval.rs", "EvalFailure", "EvalFailure"),
    ("eval.rs", "EvalSetResult", "EvalSet"),
    ("eval.rs", "EvalReport", "EvalResult"),
]
# TS에만 있는 선택 필드 허용 목록 (이유 명시). 여기 없으면 경고.
TS_EXTRA_ALLOWED = {
    ("ClassifyResult", "learned_flip"): "ClassifyView flatten 구조화 필드(DZ2), 구버전·모의 대비 선택",
    ("ClassifyResult", "learned_from_code"): "ClassifyView flatten 구조화 필드(DZ2), 구버전·모의 대비 선택",
    ("ClassifyResult", "learned_from_label"): "ClassifyView flatten 구조화 필드(DZ2), 구버전·모의 대비 선택",
    ("ChatResult", "conversation_id"): "service.rs ChatSendResult flatten으로 붙음",
    ("StreamPayload", "conversation_id"): "스트림 done 페이로드 확장 대비 선택 필드",
    ("FieldInfo", "description"): "fields IPC 확장 대비 선택 필드",
    ("EvalSet", "id"): "구형식·모의 응답 정규화용 선택 필드",
    ("EvalSet", "label"): "구형식·모의 응답 정규화용 선택 필드",
    ("EvalSet", "title"): "구형식·모의 응답 정규화용 선택 필드",
    ("EvalSet", "by_category"): "세트별 상세는 구형식·모의 응답에만 있을 수 있음",
    ("EvalSet", "failures"): "세트별 상세는 구형식·모의 응답에만 있을 수 있음",
    ("EvalSet", "note"): "세트 설명 정규화용 선택 필드",
    ("EvalSet", "status"): "세트 상태 정규화용 선택 필드",
    ("EvalSet", "kind"): "세트 종류 정규화용 선택 필드",
    ("EvalSet", "final"): "최종 게이트 표시 정규화용 선택 필드 (role과 별도)",
}
# TS 인터페이스가 없어 main.ts 인라인 타입으로 받는 IPC 구조체 (존재 확인만).
# 0.6.2에서 전수 매핑으로 비웠다. 새 구조체는 MAPPING에 넣는 것이 원칙이다.
UNMAPPED_RUST = set()
# 오류 코드 리터럴이 아닌 "대문자:" 문자열 제외 (문서 자리표시자·모델명).
CODE_LITERAL_EXCLUDE = {"CODE", "GEMMA4"}
# 열거형은 contract.ts에서 string으로 완화한다(엄격 유니온은 생성본이 보장).
ENUM_RUST = {name for _, name in gen.IPC_ENUMS}
RUST_TO_TS = {r: t for _, r, t in MAPPING}


def read(p):
    return p.read_text(encoding="utf-8")


def rust_fields(fname, rname, cache):
    """{TS필드명: Rust타입} — serde rename 적용, flatten은 대상 구조체로 펼침.

    컨테이너 rename_all은 gen.parse_rust_structs가 필드명에 이미
    적용해 돌려주므로, 여기서는 필드 단위 rename만 우선 적용하면
    실제 직렬화 이름과 대조하게 된다.
    """
    cache.setdefault(fname, gen.parse_rust_structs(RUST_SRC / fname))
    raw = cache[fname].get(rname)
    if raw is None:
        return None
    fields = {}
    for field, rtype, attr in raw:
        if "flatten" in attr:
            # flatten 대상 파일은 IPC_STRUCTS에서 구조체명으로 찾는다.
            target = next((f for f, n in gen.IPC_STRUCTS if n == rtype), fname)
            fields.update(rust_fields(target, rtype, cache) or {})
            continue
        rename = re.search(r'rename\s*=\s*"([^"]+)"', attr)
        fields[rename.group(1) if rename else field] = rtype
    return fields


def parse_ts_interfaces(path):
    """{인터페이스명: {필드명: (선택여부, 타입문자열)}} — extends 상속 반영."""
    src = read(path)
    ifaces, parents = {}, {}
    for m in re.finditer(r"export interface (\w+)(?:\s+extends\s+([\w,\s]+))?\s*\{", src):
        name, i, depth = m.group(1), m.end(), 1
        start = i
        while i < len(src) and depth:
            depth += {"{": 1, "}": -1}.get(src[i], 0)
            i += 1
        body = re.sub(r"//[^\n]*|/\*.*?\*/", "", src[start:i - 1], flags=re.S)
        fields = {}
        segments, depth, cur = [], 0, ""
        for ch in body:
            depth += {"{": 1, "}": -1}.get(ch, 0)
            if ch == ";" and depth == 0:
                segments.append(cur); cur = ""
            else:
                cur += ch
        segments.append(cur)
        for seg in segments:
            fm = re.match(r"\s*(\w+)(\?)?:\s*(.+)$", seg, re.S)
            if fm:
                fields.setdefault(fm.group(1), (bool(fm.group(2)), fm.group(3).strip()))
        ifaces[name] = fields
        parents[name] = [p.strip() for p in (m.group(2) or "").split(",") if p.strip()]

    def resolve(name, seen):
        merged = {}
        for parent in parents.get(name, []):
            if parent in ifaces and parent not in seen:
                merged.update(resolve(parent, seen | {parent}))
        merged.update(ifaces.get(name, {}))
        return merged

    return {name: resolve(name, {name}) for name in ifaces}


def rust_category(t):
    t = re.sub(r"^Option<(.+)>$", r"\1", t)
    if t in ("String", "&'static str") or t.endswith("str"):
        return "string"
    if t == "bool":
        return "boolean"
    if re.fullmatch(r"[iu]\d+|f32|f64|usize|isize", t):
        return "number"
    if t.startswith("Vec<") or t.startswith("&'static ["):
        return "array"
    return None  # 구조체·열거형 등 범주 검사 제외


def ts_category(t):
    t = t.replace("| null", "").strip()
    if t == "string" or t.startswith('"'):
        return "string"
    if t == "boolean":
        return "boolean"
    if t == "number":
        return "number"
    if t.endswith("[]") or t.startswith("Array<"):
        return "array"
    return None


def rust_ref(t):
    """중첩 구조체 참조 이름. Option/Vec을 벗긴 안쪽이 구조체면 그 이름."""
    inner = re.sub(r"^(?:Option|Vec)<(.+)>$", r"\1", t.strip())
    inner = re.sub(r"^(?:Option|Vec)<(.+)>$", r"\1", inner)
    return inner if inner in RUST_TO_TS else None


def ts_ref(t):
    """TS 타입의 바탕 이름 (X[]/Array<X>/X|null에서 X)."""
    t = t.replace("| null", "").strip().strip("()")
    m = re.fullmatch(r"Array<(\w+)>", t) or re.fullmatch(r"(\w+)\[\]", t)
    return m.group(1) if m else (t if re.fullmatch(r"\w+", t) else None)


# ---- 0. 생성본 최신성 + 매핑 전수성 ----
try:
    generated_text = gen.generate()
except SystemExit as e:
    errors.append(f"생성 실패: {e}")
    generated_text = None
if generated_text is not None:
    current = gen.GENERATED.read_text(encoding="utf-8") if gen.GENERATED.exists() else None
    if current != generated_text:
        errors.append("src/ipc.generated.ts가 Rust 원본과 다름 "
                      "(python3 app/scripts/gen_ipc_types.py 재생성 필요)")
if {(f, r) for f, r, _ in MAPPING} != set(gen.IPC_STRUCTS):
    errors.append("MAPPING과 gen_ipc_types.IPC_STRUCTS 집합 불일치: "
                  f"매핑에만 {sorted({(f, r) for f, r, _ in MAPPING} - set(gen.IPC_STRUCTS))}, "
                  f"생성목록에만 {sorted(set(gen.IPC_STRUCTS) - {(f, r) for f, r, _ in MAPPING})}")

# Serialize 구조체 전수 스캔: 목록 밖 새 구조체가 IPC로 새는 것을 경고한다.
known_serialize = set(gen.IPC_STRUCTS) | gen.NON_IPC_SERIALIZE
for rs in sorted(RUST_SRC.glob("**/*.rs")):
    src = read(rs)
    rel = rs.relative_to(RUST_SRC).as_posix()
    for m in re.finditer(
            r"#\[derive\([^]]*\bSerialize\b[^]]*\)\]\s*"
            r"(?:#\[[^]]*\]\s*)*(?:pub\s+)?struct\s+(\w+)", src):
        if (rel, m.group(1)) not in known_serialize:
            warnings.append(f"{rel} {m.group(1)}: Serialize 구조체가 "
                            "IPC_STRUCTS/NON_IPC_SERIALIZE에 없음 (분류 필요)")

# ---- 1. 타입 필드 대조 ----
rust_cache = {}
ts_ifaces = parse_ts_interfaces(APP / "src" / "contract.ts")
mapped_ts = set()
for fname, rname, tname in MAPPING:
    rfields = rust_fields(fname, rname, rust_cache)
    tfields = ts_ifaces.get(tname)
    if rfields is None:
        errors.append(f"{fname} {rname} 구조체 없음 (매핑 {tname})")
        continue
    if tfields is None:
        errors.append(f"contract.ts {tname} 인터페이스 없음 (매핑 {rname})")
        continue
    mapped_ts.add(tname)
    for tf, (optional, ttype) in tfields.items():
        if tf not in rfields:
            if not optional:
                errors.append(f"{tname}.{tf}: TS 필수 필드가 {rname}에 없음")
            elif (tname, tf) not in TS_EXTRA_ALLOWED:
                warnings.append(f"{tname}.{tf}: TS 선택 필드가 {rname}에 없음 (허용 목록 밖)")
            continue
        rtype = rfields[tf]
        if rtype.startswith("Option<") and not optional and "null" not in ttype:
            errors.append(f"{tname}.{tf}: Rust Option인데 TS 필수·non-null")
        if optional and not rtype.startswith("Option<"):
            lenient += 1  # 의도된 완화(모의·구형식). 엄격 형태는 생성본 보장.
        rc, tc = rust_category(rtype), ts_category(ttype)
        if rc and tc and rc != tc:
            errors.append(f"{tname}.{tf}: 타입 범주 불일치 Rust {rtype}({rc}) vs TS {ttype}({tc})")
        ref = rust_ref(rtype)
        if ref and ts_ref(ttype) != RUST_TO_TS[ref]:
            errors.append(f"{tname}.{tf}: 중첩 참조 불일치 Rust {rtype} "
                          f"(기대 {RUST_TO_TS[ref]}) vs TS {ttype}")
        if re.sub(r"^Option<(.+)>$", r"\1", rtype) in ENUM_RUST and tc != "string":
            errors.append(f"{tname}.{tf}: 열거형 필드는 TS string 완화여야 함 (현재 {ttype})")
    for rf in rfields:
        if rf not in tfields:
            warnings.append(f"{rname}.{rf}: Rust 필드가 {tname}에 없음 (화면 미사용)")

for fname, rname in sorted(UNMAPPED_RUST):
    if rust_fields(fname, rname, rust_cache) is None:
        warnings.append(f"{fname} {rname}: 미매핑 목록에 있으나 구조체 없음 (목록 정리 필요)")
TS_NON_IPC = {"ParsedIpcError", "IpcErrorMeta"}  # IPC 페이로드가 아닌 프론트 내부 타입
for tname in sorted(set(ts_ifaces) - mapped_ts - TS_NON_IPC):
    warnings.append(f"contract.ts {tname}: 매핑에 없는 인터페이스 (MAPPING 추가 필요)")

# ---- 2. 오류 코드·구조화 메타 대조 ----
def parse_code_list(src, marker):
    m = re.search(marker + r"\s*[:=]\s*(?:&)?\[(.*?)\]", src, re.S)
    return re.findall(r'"([A-Z][A-Z_]*)"', m.group(1)) if m else []

contract_src = read(APP / "src" / "contract.ts")
rust_codes = parse_code_list(read(RUST_SRC / "error.rs"), r"pub const ERROR_CODES: &\[&str\]")
ts_codes = parse_code_list(contract_src, r"export const ERROR_CODES")
if not rust_codes:
    errors.append("error.rs ERROR_CODES 목록을 찾지 못함")
if set(rust_codes) != set(ts_codes):
    errors.append(
        f"ERROR_CODES 불일치: Rust에만 {sorted(set(rust_codes) - set(ts_codes))}, "
        f"TS에만 {sorted(set(ts_codes) - set(rust_codes))}")
if len(rust_codes) != len(set(rust_codes)):
    errors.append("error.rs ERROR_CODES 중복")
if ts_codes != sorted(ts_codes):
    errors.append("contract.ts ERROR_CODES 알파벳순 아님 (error.rs와 같은 순서 유지)")

# ERROR_META: 코드 전수 + 힌트 비어있지 않음 + retryable/action/
# destination/retryConfirm/severity 값 검사(BR2·EG2).
meta_m = re.search(r"export const ERROR_META[^=]*=\s*\{(.*?)\n\};", contract_src, re.S)
meta_entries = {}
if meta_m:
    for em in re.finditer(
            r'(\w+):\s*\{\s*hint:\s*"([^"]*)",\s*retryable:\s*(true|false),'
            r'\s*action:\s*"([\w-]+)",\s*destination:\s*"([\w-]+)",'
            r'\s*retryConfirm:\s*(true|false),\s*severity:\s*"(alert|polite)"'
            r'\s*\}', meta_m.group(1)):
        meta_entries[em.group(1)] = em.groups()[1:]
if set(meta_entries) != set(rust_codes):
    errors.append(
        f"ERROR_META 불일치: 누락 {sorted(set(rust_codes) - set(meta_entries))}, "
        f"잉여 {sorted(set(meta_entries) - set(rust_codes))} "
        "(형식이 hint/retryable/action/destination/retryConfirm/severity 순서와 "
        "다르면 누락으로 잡힘)")
for code, (hint, _retry, action, destination, _rc, _sev) in sorted(meta_entries.items()):
    if not hint.strip():
        errors.append(f"ERROR_META.{code}: hint 비어 있음")
    if action not in ("confirm", "fix-input", "wait", "check-settings", "none"):
        errors.append(f"ERROR_META.{code}: 알 수 없는 action {action}")
    if destination not in ("home", "providers", "quota", "settings", "help", "none"):
        errors.append(f"ERROR_META.{code}: 알 수 없는 destination {destination}")
    # BR2 목적지 오배송 회귀 방지: 설정 확인 계열은 목적지가 있어야 하고,
    # 개발자·모의는 설정, 매니페스트는 도움말이다. 대기 계열은
    # 한도 소진(quota) 아니면 현재 화면 대기(none)다(EQ2 결함8:
    # SESSION_BUSY·SESSION_LIMIT·STREAM_LIMIT는 한도 화면으로
    # 보내지 않고 지금 화면에서 기다린다).
    if action == "check-settings" and destination == "none":
        errors.append(f"ERROR_META.{code}: check-settings인데 복구 목적지 없음")
    if action == "wait" and destination not in ("quota", "none"):
        errors.append(f"ERROR_META.{code}: wait 목적지는 quota|none이어야 함 ({destination})")
# DQ2: 목적지 정확고정을 현행 4종에서 전 코드(30종)로 확대한다.
# 분포(EQ2): providers 5·settings 3·help 2·quota 6·none 14·home 0.
EXPECTED_DESTINATION = {
    "ANSWER_TOO_LARGE": "none",
    "BILLING_CONFIRM_REQUIRED": "providers",
    "CANCELLED": "none",
    "CONFIRM_REQUIRED": "none",
    "COST_GUARD_BLOCKED": "providers",
    "DEVELOPER_MODE_REQUIRED": "settings",
    "EMPTY_RESPONSE": "quota",
    "INTERNAL": "help",
    "INVALID_INPUT": "none",
    "KEY_INVALID": "providers",
    "MANIFEST_FALLBACK": "help",
    "MCP_UNVERIFIED": "settings",
    "MOCK_MODE_BLOCKED": "settings",
    "NETWORK": "quota",
    "NOT_CONNECTED": "providers",
    "PARTIAL_RESPONSE": "quota",
    "PAYMENT_REQUIRED": "providers",
    "PROVIDER_ERROR": "quota",
    "QUOTA_EXCEEDED": "quota",
    "SENSITIVE_CONFIRM_REQUIRED": "none",
    "SESSION_BUSY": "none",
    "SESSION_LIMIT": "none",
    "SKILL_INVALID_ENCODING": "none",
    "SKILL_NOT_FOUND": "none",
    "SKILL_PATH_BLOCKED": "none",
    "SKILL_READ_FAILED": "none",
    "SKILL_ROOT_NOT_FOUND": "none",
    "SKILL_TOO_LARGE": "none",
    "STREAM_LIMIT": "none",
    "TIMEOUT": "quota",
}
if set(EXPECTED_DESTINATION) != set(rust_codes):
    errors.append(
        "EXPECTED_DESTINATION 집합이 오류 코드 전수와 다름: "
        f"누락 {sorted(set(rust_codes) - set(EXPECTED_DESTINATION))}, "
        f"잉여 {sorted(set(EXPECTED_DESTINATION) - set(rust_codes))}")
for code, want in sorted(EXPECTED_DESTINATION.items()):
    got = meta_entries.get(code, (None,) * 6)[3]
    if got != want:
        errors.append(f"ERROR_META.{code}: 목적지 {got} != {want} (DQ2 정확고정)")
# DQ2/KY: BILLING은 retryable/action/destination 3열이 정합해야
# 한다. 같은 요청 재시도로 풀리지 않으므로 confirm이 아니라
# fix-input(과금 확인 체크 고치기)이며 목적지는 AI 연결이다.
billing = meta_entries.get("BILLING_CONFIRM_REQUIRED", (None,) * 6)
if billing[1:] != ("false", "fix-input", "providers", "false", "alert"):
    errors.append(
        f"ERROR_META.BILLING_CONFIRM_REQUIRED: 분기 불일치 {billing[1:]} "
        "!= (false, fix-input, providers, false, alert)")
# BR2: 중복 소모 가능 재시도 확인은 정확히 6종만 true여야 한다.
retry_confirm = {c for c, v in meta_entries.items() if v[4] == "true"}
want_retry_confirm = {"CANCELLED", "EMPTY_RESPONSE", "NETWORK",
                      "PARTIAL_RESPONSE", "PROVIDER_ERROR", "TIMEOUT"}
if retry_confirm != want_retry_confirm:
    errors.append(
        f"ERROR_META retryConfirm 집합 불일치: {sorted(retry_confirm)} "
        f"!= {sorted(want_retry_confirm)}")
# EG2: 토스트 심각도 계약 고정. alert(즉시 고지)는 과금·보안·내부
# 오류 8종만이며 나머지는 polite(순서 고지)다. 집합이 바뀌면
# CONTRACT.md EG2 절과 함께 의도적으로만 바꾼다.
alert_codes = {c for c, v in meta_entries.items() if v[5] == "alert"}
want_alert = {"BILLING_CONFIRM_REQUIRED", "COST_GUARD_BLOCKED",
              "INTERNAL", "MANIFEST_FALLBACK", "MCP_UNVERIFIED",
              "PAYMENT_REQUIRED", "SENSITIVE_CONFIRM_REQUIRED",
              "SKILL_PATH_BLOCKED"}
if alert_codes != want_alert:
    errors.append(
        f"ERROR_META severity alert 집합 불일치: {sorted(alert_codes)} "
        f"!= {sorted(want_alert)} (EG2 심각도 계약)")

parsed_fields = set(ts_ifaces.get("ParsedIpcError", {}))
for need in ("code", "message", "hint", "retryable", "action",
             "destination", "retryConfirm", "severity", "costConfirmable",
             "sensitiveScope", "raw"):
    if need not in parsed_fields:
        errors.append(f"ParsedIpcError.{need} 필드 없음 (구조화 오류 계약)")

canonical = set(rust_codes)
used_rust = set()
for rs in sorted(RUST_SRC.glob("**/*.rs")):
    src = read(rs)
    rel = rs.relative_to(RUST_SRC).as_posix()
    used_rust |= set(re.findall(r'"([A-Z][A-Z_]+):', src))
    used_rust |= set(re.findall(r'\b\w*err\(\s*"([A-Z][A-Z_]+)"', src))
    used_rust |= set(re.findall(
        r'(?:CallError|Self)::(?:new|terminal)\(\s*'
        r'(?:Some\([^)]*\)|None|\w+)\s*,\s*"([A-Z][A-Z_]+)"', src, re.S))
    if rel in ("chat.rs", "chat/call.rs"):  # HTTP 상태 -> (코드, 안내) 튜플
        used_rust |= set(re.findall(r'\(\s*"([A-Z][A-Z_]+)",\s*\n?\s*"', src))
used_rust -= CODE_LITERAL_EXCLUDE
for code in sorted(used_rust - canonical):
    errors.append(f"Rust 미등록 오류 코드 사용: {code} (error.rs ERROR_CODES에 추가 필요)")
for code in sorted(canonical - used_rust):
    warnings.append(f"등록됐으나 Rust 사용처를 못 찾은 코드: {code}")

for ts_name in ("main.ts", "mock.ts"):
    src = read(APP / "src" / ts_name)
    used = set(re.findall(r'"([A-Z][A-Z_]+):', src))
    used |= set(re.findall(r'===\s*"([A-Z][A-Z_]+)"', src))
    for code in sorted(used - canonical - CODE_LITERAL_EXCLUDE):
        warnings.append(f"{ts_name} 미등록 오류 코드: {code} (백엔드 코드와 다르면 분기 실패)")

# ---- 3. 오류 복구 경로 정적 검사 (DQ2) ----
# 패널·토스트·업체 카드·업체 테스트 네 경로가 목적지 생략 규칙
# 단일 판정(errorDestination)을 쓰고, 토스트 핸들러 전달=표시,
# CANCELLED 중복확인 제외, 코드 없는 차단의 EMPTY_RESPONSE
# 오표기 금지를 기계로 고정한다.
main_src = read(APP / "src" / "main.ts")
for needle, label in (
    ("function errorDestination(", "목적지 생략 규칙 단일 판정 함수"),
    ("errorDestination(parsed, currentScreen)", "패널·토스트 목적지 판정"),
    ('errorDestination(parsed, "providers")', "업체 카드·테스트 목적지 판정"),
    ("appendTestRecovery(id, e)", "업체 테스트 예외 목적지 버튼"),
    ("r.error_code", "업체 테스트 ok:false error_code 판정"),
    ('parsed.code !== "CANCELLED"', "CANCELLED 중복확인 제외"),
    ("parsed.action === \"fix-input\" || opts?.fixInput",
     "토스트 fixInput 핸들러 전달=표시"),
    ('failed.status === "blocked" ? "NOT_CONNECTED"',
     "코드 없는 차단 NOT_CONNECTED 재배정"),
):
    if needle not in main_src:
        errors.append(f"main.ts: {label} 없음 ({needle!r}) (DQ2)")
if '|| "EMPTY_RESPONSE"' in main_src:
    errors.append("main.ts: 코드 없는 시도 EMPTY_RESPONSE 폴백 잔존 (DQ2 오표기)")

# ---- 4. 전역 UI 정적 검사 (EG2, 감사 OH·OU, EQ2 결함12, ET2) ----
# 바늘은 전체 횟수와 지정 범위(시작·종료 앵커 구간) 안 횟수를
# 함께 고정한다. 전체 파일 count만으로는 바늘이 엉뚱한 함수로
# 옮겨가도 통과하므로, 의도한 함수·화면 구간 안에 있는지를
# 본다. 횟수·범위가 바뀌면 의도한 변경인지 확인하고
# CONTRACT.md EG2·ET2 절과 함께 갱신한다.
for needle, want_count, label, start_anchor, end_anchor in (
    ("announce(msg, true)", 4, "alert 토스트 즉시 고지 지점",
     "function toast(", "function focusToast"),
    ("announceQueue.splice(at, 0, item)", 1,
     "assertive 고지 FIFO 삽입(ET2 역순·기아 방지)",
     "function announce", "function setDisabled"),
    ("const ANNOUNCE_QUEUE_MAX = 8;", 1, "announce 대기 하드 상한(ET2)",
     "interface AnnounceItem", "function setDisabled"),
    ("const TOAST_ACTIONS_MAX = 4;", 1, "토스트 행동 상한(ET2)",
     "interface ToastItem", "function toastDuration"),
    ("function preemptShowingPolite", 1, "alert polite 선점(ET2)",
     "function insertToastItem", "function focusToast"),
    ("renderedScreen !== currentScreen", 1,
     "포커스 기억 이동 중 오염 차단(ET2)",
     "async function init", None),
    ("toast(friendlyError(raw), actions, parsed.severity)", 1,
     "toastError 심각도 계약 전달",
     "function toastError(", "function emptyResultError"),
    ("const TOAST_QUEUE_MAX = 5;", 1, "토스트 대기 하드 상한",
     "interface ToastItem", "function toastDuration"),
    ("mergeToastActions(toastShowingActions, actions)", 1,
     "표시 중 토스트 병합 행동 보존",
     "function toast(", "function focusToast"),
    ("mergeToastActions(queued.actions, actions)", 1,
     "대기 중 토스트 병합 행동 보존",
     "function toast(", "function focusToast"),
    ("syncOnboardingConnectedBanner(true)", 1,
     "온보딩 배너 재조회 성공 해제",
     "function adoptProviders", "function adoptQuotas"),
    ("syncOnboardingConnectedBanner(false)", 1,
     "온보딩 배너 재조회 실패 갱신",
     "function markProvidersLoadFailed", "function markQuotaLoadFailed"),
    ('id="home-recheck"', 1, "홈 빈 상태 다시 확인 버튼",
     "화면 1. 홈", "화면 2. AI 연결"),
    ('id="compare-recheck"', 1, "비교 빈 상태 다시 확인 버튼",
     "화면 5. 비교", "화면 6. 설정"),
    ("function isFocusableRestoreTarget(", 1, "포커스 복원 유효성 검사",
     "function isFocusableRestoreTarget(", "function focusWithScroll"),
    ('target?.closest("#screen")', 1, "포커스 기억 본문 한정",
     "async function init", None),
):
    got_count = main_src.count(needle)
    if got_count != want_count:
        errors.append(
            f"main.ts: {label} 바늘 횟수 {got_count} != {want_count} "
            f"({needle!r}) (EG2)")
        continue
    start = main_src.find(start_anchor)
    end = len(main_src) if end_anchor is None else main_src.find(end_anchor, start + 1)
    if start < 0 or end < 0:
        errors.append(
            f"main.ts: {label} 범위 앵커 없음 "
            f"({start_anchor!r}..{end_anchor!r}) (EQ2)")
        continue
    scoped = main_src[start:end].count(needle)
    if scoped != want_count:
        errors.append(
            f"main.ts: {label} 범위 안 바늘 횟수 {scoped} != {want_count} "
            f"({needle!r} in {start_anchor!r}..{end_anchor!r}) (EQ2)")

print(f"타입 매핑: {len(MAPPING)}쌍, TS 인터페이스 {len(ts_ifaces)}개, "
      f"미매핑 Rust 구조체 {len(UNMAPPED_RUST)}개, 관대 필드 {lenient}개")
print(f"생성본: ipc.generated.ts 구조체 {len(gen.IPC_STRUCTS)}개·"
      f"열거형 {len(gen.IPC_ENUMS)}개 최신 대조")
print(f"오류 코드: 등록 {len(canonical)}개, Rust 사용 {len(used_rust & canonical)}개, "
      f"ERROR_META {len(meta_entries)}개")
for w in warnings:
    print(f"WARN: {w}")
if errors:
    for e in errors:
        print(f"FAIL: {e}")
    print(f"결과: FAIL ({len(errors)}건, 경고 {len(warnings)}건)")
    sys.exit(1)
print(f"결과: PASS (경고 {len(warnings)}건)")
