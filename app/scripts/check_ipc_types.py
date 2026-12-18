#!/usr/bin/env python3
"""FreeAIHub IPC 타입·오류 코드 대조 검사 (수동 실행, 빌드 자동생성 아님).

사용법: python3 app/scripts/check_ipc_types.py   (어느 폴더에서 실행해도 됨)
의존성: python3 표준 라이브러리만. 네트워크 없음.

두 벌의 타입을 함께 지킨다:
  - src/ipc.generated.ts: gen_ipc_types.py가 Rust 원본에서 생성한 엄격
    미러(구조체 46개+열거형). 이 검사는 생성본이 최신인지 바이트 대조한다.
  - src/contract.ts: 화면용 관대 계약(이름 축약, 구버전·모의 대비 선택
    필드). 필드 단위 대조로 드리프트만 잡는다.

실패(종료코드 1):
  - 생성본(ipc.generated.ts)이 Rust 원본과 다름 (재생성 필요)
  - TS 필수 필드가 Rust 구조체에 없음 (화면이 undefined를 읽게 됨)
  - Rust Option 필드를 TS가 필수·non-null로 선언
  - 기본 타입 범주 불일치 (String/bool/숫자/Vec)
  - 중첩 구조체 참조 불일치 (Vec<RouteCandidate>인데 Candidate[]가 아님 등)
  - error.rs ERROR_CODES와 contract.ts ERROR_CODES 집합 불일치
  - ERROR_META(힌트·재시도·행동)가 28개 코드를 전수 수록하지 않음
  - ParsedIpcError 구조화 필드(code/message/hint/retryable/action/raw) 누락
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
# gen_ipc_types.IPC_STRUCTS 46개 전수와 1:1이어야 한다(아래에서 검사).
MAPPING = [
    ("types.rs", "AppInfo", "AppInfo"),
    ("types.rs", "ProviderView", "Provider"),
    ("types.rs", "OllamaDetectResult", "OllamaDetect"),
    ("types.rs", "SetKeyResult", "SetKeyResult"),
    ("types.rs", "DeleteKeyResult", "DeleteKeyResult"),
    ("types.rs", "TestResult", "TestResult"),
    ("types.rs", "ClassifyResult", "ClassifyResult"),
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
    """{TS필드명: Rust타입} — serde rename 적용, flatten은 대상 구조체로 펼침."""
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

# ERROR_META: 코드 전수 + 힌트 비어있지 않음 + retryable/action 값 검사.
meta_m = re.search(r"export const ERROR_META[^=]*=\s*\{(.*?)\n\};", contract_src, re.S)
meta_entries = {}
if meta_m:
    for em in re.finditer(
            r'(\w+):\s*\{\s*hint:\s*"([^"]*)",\s*retryable:\s*(true|false),'
            r'\s*action:\s*"([\w-]+)"\s*\}', meta_m.group(1)):
        meta_entries[em.group(1)] = em.groups()[1:]
if set(meta_entries) != set(rust_codes):
    errors.append(
        f"ERROR_META 불일치: 누락 {sorted(set(rust_codes) - set(meta_entries))}, "
        f"잉여 {sorted(set(meta_entries) - set(rust_codes))} "
        "(형식이 hint/retryable/action 순서와 다르면 누락으로 잡힘)")
for code, (hint, _retry, action) in sorted(meta_entries.items()):
    if not hint.strip():
        errors.append(f"ERROR_META.{code}: hint 비어 있음")
    if action not in ("confirm", "fix-input", "wait", "check-settings", "none"):
        errors.append(f"ERROR_META.{code}: 알 수 없는 action {action}")

parsed_fields = set(ts_ifaces.get("ParsedIpcError", {}))
for need in ("code", "message", "hint", "retryable", "action", "raw"):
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
