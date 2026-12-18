#!/usr/bin/env python3
"""FreeAIHub IPC 타입 생성기: Rust 원본 구조체 -> src/ipc.generated.ts (엄격 미러).

사용법:
  python3 app/scripts/gen_ipc_types.py           # 생성 파일 쓰기
  python3 app/scripts/gen_ipc_types.py --check   # 최신인지 대조만(다르면 종료코드 1)
  python3 app/scripts/gen_ipc_types.py --stdout  # 표준출력으로만
의존성: python3 표준 라이브러리만. 네트워크 없음.

왜 두 벌인가:
  - src/ipc.generated.ts (이 파일이 생성): Rust Serialize 구조체의 엄격한
    1:1 미러. Option은 `T | null` 필수 필드, 이름도 Rust 그대로다.
  - src/contract.ts (손으로 유지): 화면이 쓰는 관대 계약. 이름 축약
    (ProviderView->Provider), 구버전·모의 응답 대비 선택 필드를 유지한다.
  둘의 드리프트는 scripts/check_ipc_types.py가 기계 대조한다(생성본
  최신성 + contract.ts 필드 대조 + 오류 코드·메타 완전성).

새 IPC 구조체를 추가하면 아래 IPC_STRUCTS에 한 줄을 넣고 이 스크립트와
check_ipc_types.py의 MAPPING을 함께 갱신한다. 목록에 없는 Serialize
구조체가 생기면 check_ipc_types.py가 경고한다.
"""
import re
import sys
from pathlib import Path

APP = Path(__file__).resolve().parent.parent
RUST_SRC = APP / "src-tauri" / "src"
GENERATED = APP / "src" / "ipc.generated.ts"

# IPC 경계를 넘는 구조체 전수 목록 (파일, Rust 구조체명).
# commands.rs 반환형과 그 중첩 구조체, chat-stream 이벤트 페이로드,
# 입력 구조체(Attachment)까지 포함한다. 내부 전용 구조체(Db, AppState,
# AdjustedCode 등 Serialize여도 IPC로 나가지 않는 것)는 제외한다.
IPC_STRUCTS = [
    ("types.rs", "AppInfo"),
    ("types.rs", "ProviderView"),
    ("types.rs", "OllamaDetectResult"),
    ("types.rs", "SetKeyResult"),
    ("types.rs", "DeleteKeyResult"),
    ("types.rs", "TestResult"),
    ("types.rs", "ClassifyResult"),
    ("types.rs", "RouteCandidate"),
    ("types.rs", "RoutePreview"),
    ("types.rs", "Attempt"),
    ("types.rs", "Answer"),
    ("types.rs", "ChatResult"),
    ("types.rs", "QuotaView"),
    ("types.rs", "Attachment"),
    ("types.rs", "ChatStreamStartResult"),
    ("types.rs", "ChatCancelResult"),
    ("types.rs", "SensitiveFound"),
    ("types.rs", "SensitiveScanResult"),
    ("types.rs", "StreamEventPayload"),
    ("types.rs", "HistoryView"),
    ("types.rs", "DeleteHistoryResult"),
    ("types.rs", "FieldView"),
    ("types.rs", "Settings"),
    ("types.rs", "ConversationClearResult"),
    ("service.rs", "RoutePreviewFull"),
    ("service.rs", "ChatSendResult"),
    ("service.rs", "StreamStartResult"),
    ("memory.rs", "Onboarding"),
    ("memory.rs", "Correction"),
    ("memory.rs", "Preference"),
    ("memory.rs", "MemoryView"),
    ("memory.rs", "MemoryClearResult"),
    ("mcp.rs", "McpEntryView"),
    ("skills.rs", "SkillMeta"),
    ("skills.rs", "SkillListResult"),
    ("skills.rs", "SkillSensitiveFound"),
    ("skills.rs", "SkillBody"),
    ("db.rs", "RoutingProviderStats"),
    ("db.rs", "RoutingSpecialtyStats"),
    ("db.rs", "RoutingStatusStats"),
    ("db.rs", "RoutingDayStats"),
    ("db.rs", "RoutingStats"),
    ("eval.rs", "CategoryStat"),
    ("eval.rs", "EvalFailure"),
    ("eval.rs", "EvalSetResult"),
    ("eval.rs", "EvalReport"),
]
# serde rename_all="snake_case" 열거형: (파일, 열거형명) -> TS 유니온 별칭.
IPC_ENUMS = [("eval.rs", "EvalSetRole")]
# IPC로 나가지 않는 Serialize 구조체 (검사기의 미등록 경고 제외 목록).
NON_IPC_SERIALIZE = {
    ("memory.rs", "AdjustedCode"),   # 분류 보정 내부 결과, IPC 반환 아님
    ("mcp.rs", "PersistedState"),    # 파일 영속 전용
    ("eval.rs", "EvalQuestion"),     # Deserialize 입력(문항 파일)
}

PRIMITIVE = {
    "String": "string", "&str": "string", "&'static str": "string",
    "bool": "boolean",
    **{t: "number" for t in (
        "i8", "i16", "i32", "i64", "i128", "isize",
        "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64")},
}
KNOWN = {name for _, name in IPC_STRUCTS} | {name for _, name in IPC_ENUMS}


def read(p):
    return p.read_text(encoding="utf-8")


def _body(src, start):
    """start(여는 중괄호 다음)부터 짝 맞는 닫는 중괄호 앞까지."""
    i, depth = start, 1
    while i < len(src) and depth:
        depth += {"{": 1, "}": -1}.get(src[i], 0)
        i += 1
    return src[start:i - 1]


def parse_rust_structs(path):
    """{구조체명: [(필드명, 타입, serde속성문자열), ...]} — pub 필드만, 순서 유지."""
    src = read(path)
    structs = {}
    for m in re.finditer(r"pub struct (\w+)(?:<[^>]*>)?\s*\{", src):
        body = _body(src, m.end())
        fields = []
        # 필드 앞 serde 속성(rename/flatten)을 함께 잡는다. doc 주석은 건너뛴다.
        for fm in re.finditer(
                r"(?:#\[serde\(([^]]*)\)\]\s*)?pub (\w+):\s*([^,\n]+),", body):
            fields.append((fm.group(2), fm.group(3).strip(), fm.group(1) or ""))
        structs[m.group(1)] = fields
    return structs


def parse_rust_enum(path, name):
    """rename_all snake_case 열거형의 변형 목록을 snake_case 문자열로."""
    src = read(path)
    m = re.search(r"pub enum " + name + r"\s*\{", src)
    if not m:
        raise SystemExit(f"{path.name} {name} 열거형 없음")
    variants = re.findall(r"^\s*(\w+),", _body(src, m.end()), re.M)
    return [re.sub(r"(?<!^)(?=[A-Z])", "_", v).lower() for v in variants]


def ts_type(rust_type):
    t = rust_type.strip()
    m = re.fullmatch(r"Option<(.+)>", t)
    if m:
        inner = ts_type(m.group(1))
        return f"({inner}) | null" if "|" in inner else f"{inner} | null"
    m = re.fullmatch(r"Vec<(.+)>", t)
    if m:
        inner = ts_type(m.group(1))
        return f"({inner})[]" if "|" in inner else f"{inner}[]"
    if t in PRIMITIVE:
        return PRIMITIVE[t]
    if t in KNOWN:
        return t
    raise SystemExit(f"생성기가 모르는 Rust 타입: {rust_type} "
                     "(PRIMITIVE/IPC_STRUCTS/IPC_ENUMS 갱신 필요)")


def parse_error_codes():
    src = read(RUST_SRC / "error.rs")
    m = re.search(r"pub const ERROR_CODES: &\[&str\]\s*=\s*&\[(.*?)\]", src, re.S)
    if not m:
        raise SystemExit("error.rs ERROR_CODES 목록을 찾지 못함")
    return re.findall(r'"([A-Z][A-Z_]*)"', m.group(1))


def generate():
    """생성 파일 전체 텍스트(결정적: 목록 순서·필드 순서 그대로)."""
    by_file = {}
    lines = [
        "// 자동 생성 파일 — 직접 고치지 마세요.",
        "// 원본: src-tauri/src/*.rs IPC 구조체 + error.rs ERROR_CODES",
        "// 재생성: python3 app/scripts/gen_ipc_types.py",
        "// 화면용 관대 계약은 contract.ts이며, 둘의 대조는",
        "// app/scripts/check_ipc_types.py가 검사합니다.",
        "",
    ]
    for fname, name in IPC_ENUMS:
        by_file.setdefault(fname, parse_rust_structs(RUST_SRC / fname))
        variants = parse_rust_enum(RUST_SRC / fname, name)
        union = " | ".join(f'"{v}"' for v in variants)
        lines.append(f"export type {name} = {union};")
    if IPC_ENUMS:
        lines.append("")
    for fname, name in IPC_STRUCTS:
        by_file.setdefault(fname, parse_rust_structs(RUST_SRC / fname))
        fields = by_file[fname].get(name)
        if fields is None:
            raise SystemExit(f"{fname} {name} 구조체 없음 (IPC_STRUCTS 갱신 필요)")
        flat, own = [], []
        for field, rtype, attr in fields:
            rename = re.search(r'rename\s*=\s*"([^"]+)"', attr)
            ts_name = rename.group(1) if rename else field
            if "flatten" in attr:
                flat.append(ts_type(rtype))
            else:
                own.append(f"  {ts_name}: {ts_type(rtype)};")
        if flat:
            head = " & ".join(flat)
            lines.append(f"export type {name} = {head} & {{")
            lines.extend(own)
            lines.append("};")
        else:
            lines.append(f"export interface {name} {{")
            lines.extend(own)
            lines.append("}")
        lines.append("")
    codes = parse_error_codes()
    lines.append("/** error.rs ERROR_CODES 엄격 미러 (contract.ts와 같은 집합). */")
    lines.append("export const IPC_ERROR_CODES = [")
    for i in range(0, len(codes), 4):
        lines.append("  " + ", ".join(f'"{c}"' for c in codes[i:i + 4]) + ",")
    lines.append("] as const;")
    lines.append("export type IpcErrorCodeStrict = (typeof IPC_ERROR_CODES)[number];")
    lines.append("")
    return "\n".join(lines)


def main(argv):
    text = generate()
    if "--stdout" in argv:
        sys.stdout.write(text)
        return 0
    if "--check" in argv:
        current = GENERATED.read_text(encoding="utf-8") if GENERATED.exists() else None
        if current != text:
            print(f"FAIL: {GENERATED.relative_to(APP)}가 Rust 원본과 다릅니다. "
                  "python3 app/scripts/gen_ipc_types.py 로 재생성하세요.")
            return 1
        print(f"생성본 최신: {GENERATED.relative_to(APP)} "
              f"(구조체 {len(IPC_STRUCTS)}개, 열거형 {len(IPC_ENUMS)}개, "
              f"오류 코드 {len(parse_error_codes())}개)")
        return 0
    GENERATED.write_text(text, encoding="utf-8")
    print(f"생성 완료: {GENERATED.relative_to(APP)} "
          f"(구조체 {len(IPC_STRUCTS)}개, 열거형 {len(IPC_ENUMS)}개, "
          f"오류 코드 {len(parse_error_codes())}개, {len(text.encode())}바이트)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
