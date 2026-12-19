#!/usr/bin/env python3
"""PickZero IPC 타입 생성기: Rust 원본 구조체 -> src/ipc.generated.ts (엄격 미러).

사용법:
  python3 app/scripts/gen_ipc_types.py           # 생성 파일 쓰기
  python3 app/scripts/gen_ipc_types.py --check   # 최신인지 대조만(다르면 종료코드 1)
  python3 app/scripts/gen_ipc_types.py --stdout  # 표준출력으로만
제외 규칙(DT2): IPC_STRUCTS에 열거된 app/src-tauri/src 파일만 읽는다.
tmp/**(tmp/lane1-backup 옛 .rs 포함)는 생성 입력에 넣지 않는다.
음성 시험: app/tools/check_front_selftest.py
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
import argparse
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
    ("types.rs", "ClassifyView"),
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
    ("types.rs", "HistorySnapshot"),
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
    ("memory.rs", "PreferenceDeleteResult"),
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
# serde rename_all 열거형: (파일, 열거형명) -> TS 유니온 별칭.
# 규칙은 컨테이너 속성에서 읽어 적용한다(없으면 snake_case 기본).
IPC_ENUMS = [("eval.rs", "EvalSetRole")]
# IPC로 나가지 않는 Serialize 구조체 (검사기의 미등록 경고 제외 목록).
NON_IPC_SERIALIZE = {
    ("memory.rs", "AdjustedCode"),   # 분류 보정 내부 결과, IPC 반환 아님
    ("mcp.rs", "PersistedState"),    # 파일 영속 전용
    ("mcp.rs", "ConsentRecord"),     # 파일 영속 전용(동의 결합 기록)
    ("eval.rs", "EvalQuestion"),     # Deserialize 입력(문항 파일)
    ("lib.rs", "WindowGeometry"),    # 창 기하 파일 영속 전용, IPC 반환 아님
    ("service/provider_api.rs", "KeyIntent"),  # 키 변경 의도 DB 기록 전용, IPC 반환 아님(EA2)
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


def _words(name):
    """snake_case·PascalCase·camelCase 이름을 단어 목록으로 쪼갠다."""
    spaced = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name)
    spaced = re.sub(r"(?<=[A-Z])(?=[A-Z][a-z])", "_", spaced)
    return [w.lower() for w in spaced.split("_") if w]


def apply_rename_all(rule, name, where):
    """serde rename_all 규칙을 이름에 적용한다. 모르는 규칙은 명시 실패.

    조용히 무시하면 실제 직렬화 이름과 생성본·계약이 어긋난 채
    검사가 PASS로 통과한다(0.6.5 감사 사각). 그래서 미지원 규칙은
    SystemExit로 크게 실패시킨다.
    """
    words = _words(name)
    if rule == "lowercase":
        return "".join(words)
    if rule == "UPPERCASE":
        return "".join(words).upper()
    if rule == "PascalCase":
        return "".join(w.capitalize() for w in words)
    if rule == "camelCase":
        return words[0] + "".join(w.capitalize() for w in words[1:]) if words else name
    if rule == "snake_case":
        return "_".join(words)
    if rule == "SCREAMING_SNAKE_CASE":
        return "_".join(words).upper()
    if rule == "kebab-case":
        return "-".join(words)
    if rule == "SCREAMING-KEBAB-CASE":
        return "-".join(words).upper()
    raise SystemExit(f"{where}: 지원하지 않는 serde rename_all 규칙 {rule!r} "
                     "(gen_ipc_types.apply_rename_all 갱신 필요)")


def _container_serde_attrs(src, decl_start):
    """선언 바로 앞 연속 속성 줄들에서 serde(...) 내용 목록을 뽑는다."""
    attrs = []
    for line in reversed(src[:decl_start].splitlines()):
        stripped = line.strip()
        if stripped.startswith("#[") and stripped.endswith("]"):
            attrs.extend(re.findall(r"serde\((.*)\)\s*\]$", stripped))
        elif stripped.startswith("///") or stripped == "":
            continue
        else:
            break
    return attrs


def _rename_all_rule(attrs, where):
    """컨테이너 serde 속성에서 rename_all 규칙을 찾는다(없으면 None)."""
    rule = None
    for attr in attrs:
        if re.search(r"\brename_all_fields\s*=", attr):
            raise SystemExit(f"{where}: serde rename_all_fields는 생성기가 "
                             "지원하지 않음 (명시 실패 — 조용한 PASS 금지)")
        m = re.search(r'\brename_all\s*=\s*"([^"]+)"', attr)
        if m:
            rule = m.group(1)
    return rule


def parse_rust_structs(path):
    """{구조체명: [(필드명, 타입, serde속성문자열), ...]} — pub 필드만, 순서 유지.

    컨테이너 #[serde(rename_all = "...")]가 있으면 필드명에 적용한
    이름(실제 직렬화 이름)을 돌려준다. 필드 단위 rename은 호출 쪽
    (generate·check_ipc_types)이 우선 적용한다.
    """
    src = read(path)
    structs = {}
    for m in re.finditer(r"pub struct (\w+)(?:<[^>]*>)?\s*\{", src):
        rule = _rename_all_rule(
            _container_serde_attrs(src, m.start()), f"{path.name} {m.group(1)}")
        body = _body(src, m.end())
        fields = []
        # 필드 앞 serde 속성(rename/flatten)을 함께 잡는다. doc 주석은 건너뛴다.
        for fm in re.finditer(
                r"(?:#\[serde\(([^]]*)\)\]\s*)?pub (\w+):\s*([^,\n]+),", body):
            field = fm.group(2)
            if rule:
                field = apply_rename_all(rule, field, f"{path.name} {m.group(1)}")
            fields.append((field, fm.group(3).strip(), fm.group(1) or ""))
        structs[m.group(1)] = fields
    return structs


def parse_rust_enum(path, name):
    """열거형 변형 목록을 컨테이너 rename_all 규칙(기본 snake_case)으로 변환."""
    src = read(path)
    m = re.search(r"pub enum " + name + r"\s*\{", src)
    if not m:
        raise SystemExit(f"{path.name} {name} 열거형 없음")
    rule = _rename_all_rule(
        _container_serde_attrs(src, m.start()), f"{path.name} {name}") or "snake_case"
    variants = re.findall(r"^\s*(\w+),", _body(src, m.end()), re.M)
    return [apply_rename_all(rule, v, f"{path.name} {name}") for v in variants]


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
    # argparse로 인자를 엄격히 받는다: --chek 같은 오타가 검사 의도인데
    # 파일 쓰기로 실행되는 사고를 막고(미지 인자는 종료코드 2),
    # --check와 --stdout 동시 지정도 오류로 처리한다.
    parser = argparse.ArgumentParser(
        description="Rust IPC 구조체에서 src/ipc.generated.ts 생성")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true",
                      help="생성본이 최신인지 대조만(다르면 종료코드 1)")
    mode.add_argument("--stdout", action="store_true",
                      help="파일에 쓰지 않고 표준출력으로만")
    args = parser.parse_args(argv)
    text = generate()
    if args.stdout:
        sys.stdout.write(text)
        return 0
    if args.check:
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
