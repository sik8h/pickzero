#!/usr/bin/env python3
"""PickZero 업체 매니페스트 두 파일 비교 (로컬·오프라인 전용).

사용법:
  python3 app/tools/diff_manifests.py OLD.json NEW.json [--json]
  python3 app/tools/diff_manifests.py --self-test

의존성: python3 표준 라이브러리. 네트워크·실 API 호출 없음.

업체 id를 키로 비교해 다음만 탐지한다:
  - 업체 추가/삭제
  - 공통 업체의 verifiedAt·limits·warnings·selfLimits 변경
  - 비용가드 핵심 필드 allowModels·denyModelPatterns·defaultModel·
    baseUrl 변경(허용 모델 추가·차단 패턴 삭제·기본 모델/호스트 교체가
    조용히 지나가지 않게 한다)
그 외 필드 변경은 이 도구의 범위 밖이라 차이로 세지 않는다.
limits·selfLimits는 중첩 키 단위(예: limits.rpm)로 보고한다(중첩된
빈 객체 {}의 생김/사라짐도 차이이며, true/false와 1/0은 다른 값으로
구분한다). warnings는 순서를 무시하고 항목 추가/삭제로 보고한다. allowModels·
denyModelPatterns는 항목 추가/삭제에 더해 순서 변경도 차이로 본다. 필드 자체가 생기거나
사라지는 경우도 변경으로 본다(없는 필드와 null은 구분한다).

종료코드: 0=차이 없음, 1=차이 있음, 2=파일·JSON·구조 오류.
"""
import argparse
import json
import sys
import tempfile
from collections import Counter
from pathlib import Path

TRACKED_FIELDS = ("verifiedAt", "limits", "warnings", "selfLimits",
                  "allowModels", "denyModelPatterns", "defaultModel",
                  "baseUrl")
SCALAR_FIELDS = ("verifiedAt", "defaultModel", "baseUrl")
# 순서 변경까지 차이로 보는 문자열 배열(비용가드 핵심). warnings는 제외.
ORDERED_LIST_FIELDS = ("allowModels", "denyModelPatterns")
MISSING = object()  # 필드 없음과 null을 구분하는 표지


def load_manifest(path):
    """매니페스트 파일을 읽어 {id: 항목}으로. 오류면 ValueError."""
    try:
        data = json.loads(Path(path).read_text(encoding="utf-8"))
    except OSError as exc:
        raise ValueError(f"파일을 읽을 수 없음: {path}: {exc}") from exc
    except json.JSONDecodeError as exc:
        raise ValueError(f"JSON 오류: {path}: {exc}") from exc
    return index_manifest(data, str(path))


def index_manifest(data, label="매니페스트"):
    """배열 구조·id 중복·추적 필드 타입을 검증해 {id: 항목} 반환."""
    if not isinstance(data, list):
        raise ValueError(f"{label}: 최상위가 배열이 아님")
    indexed = {}
    for entry in data:
        if not isinstance(entry, dict):
            raise ValueError(f"{label}: 업체 항목이 객체가 아님: {entry!r}")
        pid = entry.get("id")
        if not isinstance(pid, str) or not pid:
            raise ValueError(f"{label}: id 없는 업체 항목: {entry!r}")
        if pid in indexed:
            raise ValueError(f"{label}: id 중복: {pid}")
        _validate_tracked(entry, pid, label)
        indexed[pid] = entry
    return indexed


def _validate_tracked(entry, pid, label):
    verified = entry.get("verifiedAt", MISSING)
    if verified is not MISSING and not isinstance(verified, str):
        raise ValueError(f"{label}: {pid}: verifiedAt이 문자열이 아님: {verified!r}")
    for field in ("limits", "selfLimits"):
        value = entry.get(field, MISSING)
        if value is not MISSING and value is not None \
                and not isinstance(value, dict):
            raise ValueError(f"{label}: {pid}: {field}가 객체가 아님: {value!r}")
    for field in ("warnings",) + ORDERED_LIST_FIELDS:
        value = entry.get(field, MISSING)
        if value is not MISSING and (
                not isinstance(value, list)
                or not all(isinstance(w, str) for w in value)):
            raise ValueError(
                f"{label}: {pid}: {field}가 문자열 배열이 아님: {value!r}")
    for field in ("defaultModel", "baseUrl"):
        value = entry.get(field, MISSING)
        if value is not MISSING and not isinstance(value, str):
            raise ValueError(
                f"{label}: {pid}: {field}가 문자열이 아님: {value!r}")


def _show(value):
    """JSON 출력용 값. 없는 필드는 {'$missing': True}로 표기."""
    return {"$missing": True} if value is MISSING else value


def _values_equal(old, new):
    """JSON 값 동등 비교. bool과 int는 구분한다(True != 1, False != 0).

    파이썬 기본 ==는 True == 1이라 limits 값의 true→1 전이를 놓친다.
    dict·list 안쪽에 중첩된 bool도 재귀로 구분한다.
    """
    if isinstance(old, bool) or isinstance(new, bool):
        return type(old) is type(new) and old == new
    if isinstance(old, dict) and isinstance(new, dict):
        return set(old) == set(new) and all(
            _values_equal(old[key], new[key]) for key in old)
    if isinstance(old, list) and isinstance(new, list):
        return len(old) == len(new) and all(
            _values_equal(a, b) for a, b in zip(old, new))
    if isinstance(old, (dict, list)) or isinstance(new, (dict, list)):
        return False
    return old == new


def _flatten(value, prefix, out):
    """dict를 점 경로 잎으로 펼친다. 중첩 빈 dict도 잎({})으로 남긴다."""
    if isinstance(value, dict) and value:
        for key in sorted(value):
            _flatten(value[key], f"{prefix}.{key}", out)
    else:
        out[prefix] = value


def _diff_value(path, old, new, changes):
    """중첩 값을 재귀로 비교해 변경을 changes에 쌓는다.

    양쪽 다 dict면 키 단위로 내려간다. 그래서 최상위 {}→{"rpm": 10}은
    limits.rpm 추가 1건만, 중첩 {"a": {}}→{"a": {"b": 1}}은
    limits.a.b 추가 1건만 보고하고, {"a": {}}→{}처럼 중첩 빈 dict
    자체가 사라지는 경우도 limits.a 삭제로 탐지한다. 한쪽에만 있는
    하위 dict는 잎 단위로 펼쳐 보고한다.
    """
    if isinstance(old, dict) and isinstance(new, dict):
        for key in sorted(set(old) | set(new)):
            before = old.get(key, MISSING)
            after = new.get(key, MISSING)
            child = f"{path}.{key}"
            if before is MISSING:
                flat = {}
                _flatten(after, child, flat)
                for leaf in sorted(flat):
                    changes.append({"path": leaf,
                                    "old": _show(MISSING),
                                    "new": _show(flat[leaf])})
            elif after is MISSING:
                flat = {}
                _flatten(before, child, flat)
                for leaf in sorted(flat):
                    changes.append({"path": leaf,
                                    "old": _show(flat[leaf]),
                                    "new": _show(MISSING)})
            else:
                _diff_value(child, before, after, changes)
    elif not _values_equal(old, new):
        changes.append({"path": path, "old": _show(old), "new": _show(new)})


def _diff_dict_field(field, old, new):
    """limits·selfLimits 변경을 키 단위 목록으로. 같으면 빈 목록."""
    if old is MISSING or new is MISSING or old is None or new is None:
        if old is new or _values_equal(old, new):
            return []
        return [{"path": field, "old": _show(old), "new": _show(new)}]
    changes = []
    _diff_value(field, old, new, changes)
    return changes


def _diff_str_list(old, new, order_sensitive=False):
    """문자열 배열 변경. order_sensitive면 순서 변경도 차이로 본다."""
    if old is MISSING or new is MISSING:
        if old is new:
            return None
        return {"old": _show(old), "new": _show(new),
                "added": [], "removed": [], "reordered": False}
    added = sorted((Counter(new) - Counter(old)).elements())
    removed = sorted((Counter(old) - Counter(new)).elements())
    reordered = bool(order_sensitive and old != new
                     and not added and not removed)
    if not added and not removed and not reordered:
        return None
    return {"old": old, "new": new, "added": added, "removed": removed,
            "reordered": reordered}


def diff_manifests(old, new):
    """{id: 항목} 두 개를 비교한 결과 dict 반환."""
    added = sorted(set(new) - set(old))
    removed = sorted(set(old) - set(new))
    changed = {}
    for pid in sorted(set(old) & set(new)):
        fields = {}
        for field in TRACKED_FIELDS:
            before = old[pid].get(field, MISSING)
            after = new[pid].get(field, MISSING)
            if field in SCALAR_FIELDS:
                if before is MISSING or after is MISSING or before != after:
                    if not (before is MISSING and after is MISSING):
                        fields[field] = {"old": _show(before),
                                         "new": _show(after)}
            elif field == "warnings" or field in ORDERED_LIST_FIELDS:
                result = _diff_str_list(
                    before, after,
                    order_sensitive=field in ORDERED_LIST_FIELDS)
                if result is not None:
                    fields[field] = result
            else:
                result = _diff_dict_field(field, before, after)
                if result:
                    fields[field] = result
        if fields:
            changed[pid] = fields
    return {
        "addedProviders": added,
        "removedProviders": removed,
        "changedProviders": changed,
        "summary": {
            "oldCount": len(old),
            "newCount": len(new),
            "addedCount": len(added),
            "removedCount": len(removed),
            "changedCount": len(changed),
        },
        "hasDiff": bool(added or removed or changed),
    }


def _fmt(value):
    if isinstance(value, dict) and value == {"$missing": True}:
        return "(없음)"
    return json.dumps(value, ensure_ascii=False)


def print_text(result):
    summary = result["summary"]
    print(f"업체 {summary['oldCount']}곳 → {summary['newCount']}곳 · "
          f"추가 {summary['addedCount']} · 삭제 {summary['removedCount']} · "
          f"변경 {summary['changedCount']}")
    for pid in result["addedProviders"]:
        print(f"+ 추가: {pid}")
    for pid in result["removedProviders"]:
        print(f"- 삭제: {pid}")
    for pid, fields in result["changedProviders"].items():
        print(f"~ 변경: {pid}")
        for field, change in fields.items():
            if field in SCALAR_FIELDS:
                print(f"  {field}: {_fmt(change['old'])} → "
                      f"{_fmt(change['new'])}")
            elif field == "warnings" or field in ORDERED_LIST_FIELDS:
                parts = [f"+{w}" for w in change["added"]] + \
                        [f"-{w}" for w in change["removed"]]
                if change.get("reordered"):
                    parts.append("(순서 변경)")
                detail = ", ".join(parts) if parts else \
                    f"{_fmt(change['old'])} → {_fmt(change['new'])}"
                print(f"  {field}: {detail}")
            else:
                for item in change:
                    print(f"  {item['path']}: {_fmt(item['old'])} → "
                          f"{_fmt(item['new'])}")
    if not result["hasDiff"]:
        print("차이 없음")


def run(old_path, new_path, as_json):
    try:
        old = load_manifest(old_path)
        new = load_manifest(new_path)
    except ValueError as exc:
        print(f"오류: {exc}", file=sys.stderr)
        return 2
    result = diff_manifests(old, new)
    if as_json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print_text(result)
    return 1 if result["hasDiff"] else 0


def self_test():
    """추가/삭제·필드별 변경·오류·종료코드 자체 시험."""
    base = [
        {"id": "alpha", "verifiedAt": "2026-12-18",
         "limits": {"rpm": 10, "rpd": None},
         "warnings": ["auto-charge-risk", "training-use"],
         "selfLimits": {"rpm": 5},
         "allowModels": ["free-a"], "denyModelPatterns": ["paid-x", "*"],
         "defaultModel": "free-a", "baseUrl": "https://api.example.com/v1"},
        {"id": "beta", "verifiedAt": "2026-12-18",
         "limits": {"rpm": 20}, "warnings": []},
        {"id": "gone", "verifiedAt": "2026-12-01",
         "limits": {}, "warnings": [], "selfLimits": None},
    ]
    changed = [
        # alpha: verifiedAt·limits.rpm·limits.tpm(신규 키)·warnings 항목·
        # selfLimits.rpm 변경. 추적 밖 note 변경은 세지 않는다.
        {"id": "alpha", "verifiedAt": "2026-12-20", "note": "바뀜",
         "limits": {"rpm": 15, "rpd": None, "tpm": 8000},
         "warnings": ["training-use", "human-review-possible"],
         "selfLimits": {"rpm": 8},
         "allowModels": ["free-a", "free-b"],
         "denyModelPatterns": ["*"],
         "defaultModel": "free-b",
         "baseUrl": "https://api2.example.com/v1"},
        # beta: warnings 순서만·추적 밖 필드만 다름 → 변경 아님.
        {"id": "beta", "verifiedAt": "2026-12-18", "displayName": "바뀜",
         "limits": {"rpm": 20}, "warnings": []},
        {"id": "fresh", "verifiedAt": "2026-12-20",
         "limits": {}, "warnings": []},
    ]
    result = diff_manifests(index_manifest(base), index_manifest(changed))
    assert result["addedProviders"] == ["fresh"], result
    assert result["removedProviders"] == ["gone"], result
    assert list(result["changedProviders"]) == ["alpha"], result
    fields = result["changedProviders"]["alpha"]
    assert fields["verifiedAt"] == {"old": "2026-12-18", "new": "2026-12-20"}
    assert [c["path"] for c in fields["limits"]] == \
        ["limits.rpm", "limits.tpm"], fields["limits"]
    assert fields["limits"][1]["old"] == {"$missing": True}
    assert fields["warnings"]["added"] == ["human-review-possible"]
    assert fields["warnings"]["removed"] == ["auto-charge-risk"]
    assert fields["selfLimits"] == [
        {"path": "selfLimits.rpm", "old": 5, "new": 8}]
    # 비용가드 핵심: 허용 추가·차단 패턴 삭제·기본 모델·호스트 교체 탐지.
    assert fields["allowModels"]["added"] == ["free-b"], fields
    assert fields["allowModels"]["removed"] == []
    assert fields["denyModelPatterns"]["removed"] == ["paid-x"], fields
    assert fields["defaultModel"] == {"old": "free-a", "new": "free-b"}
    assert fields["baseUrl"] == {
        "old": "https://api.example.com/v1",
        "new": "https://api2.example.com/v1"}
    assert result["summary"] == {"oldCount": 3, "newCount": 3,
                                  "addedCount": 1, "removedCount": 1,
                                  "changedCount": 1}
    assert result["hasDiff"]

    # 동일·warnings 순서 변경만 → 차이 없음. 필드 생김/사라짐 → 차이.
    same = diff_manifests(index_manifest(base), index_manifest(base))
    assert not same["hasDiff"] and same["changedProviders"] == {}
    reordered = json.loads(json.dumps(base))
    reordered[0]["warnings"] = list(reversed(reordered[0]["warnings"]))
    assert not diff_manifests(index_manifest(base),
                              index_manifest(reordered))["hasDiff"]
    # allowModels 순서 변경만으로도 차이(warnings와 다름).
    guard_reordered = json.loads(json.dumps(base))
    guard_reordered[0]["allowModels"] = ["free-a", "free-b"]
    guard_base = json.loads(json.dumps(base))
    guard_base[0]["allowModels"] = ["free-b", "free-a"]
    reorder_fields = diff_manifests(
        index_manifest(guard_base),
        index_manifest(guard_reordered))["changedProviders"]["alpha"]
    assert reorder_fields["allowModels"]["reordered"] is True, reorder_fields
    assert reorder_fields["allowModels"]["added"] == []
    dropped = json.loads(json.dumps(base))
    del dropped[0]["selfLimits"]
    drop_fields = diff_manifests(
        index_manifest(base), index_manifest(dropped))["changedProviders"]
    assert drop_fields["alpha"]["selfLimits"][0]["new"] == {"$missing": True}

    # 빈 dict 전이: limits {}→{"rpm": 10}은 limits.rpm 추가 1건만 보고.
    empty_old = [{"id": "empty", "limits": {}}]
    empty_new = [{"id": "empty", "limits": {"rpm": 10}}]
    empty_fields = diff_manifests(
        index_manifest(empty_old),
        index_manifest(empty_new))["changedProviders"]["empty"]
    assert empty_fields == {"limits": [
        {"path": "limits.rpm", "old": {"$missing": True}, "new": 10}]}, \
        empty_fields
    # 역방향도 limits.rpm 삭제 1건만 보고.
    empty_back = diff_manifests(
        index_manifest(empty_new),
        index_manifest(empty_old))["changedProviders"]["empty"]
    assert empty_back == {"limits": [
        {"path": "limits.rpm", "old": 10, "new": {"$missing": True}}]}, \
        empty_back

    # 중첩 빈 dict: {"a": {}} 자체의 생김/사라짐도 차이로 탐지한다.
    nested_old = [{"id": "nested", "limits": {"a": {}, "rpm": 10}}]
    nested_new = [{"id": "nested", "limits": {"rpm": 10}}]
    nested_fields = diff_manifests(
        index_manifest(nested_old),
        index_manifest(nested_new))["changedProviders"]["nested"]
    assert nested_fields == {"limits": [
        {"path": "limits.a", "old": {}, "new": {"$missing": True}}]}, \
        nested_fields
    nested_back = diff_manifests(
        index_manifest(nested_new),
        index_manifest(nested_old))["changedProviders"]["nested"]
    assert nested_back == {"limits": [
        {"path": "limits.a", "old": {"$missing": True}, "new": {}}]}, \
        nested_back
    # 중첩 빈 dict가 채워지면 잎 추가 1건만(빈 dict 삭제와 중복 보고 없음).
    filled = diff_manifests(
        index_manifest([{"id": "nested", "limits": {"a": {}}}]),
        index_manifest([{"id": "nested", "limits": {"a": {"b": 1}}}])
    )["changedProviders"]["nested"]
    assert filled == {"limits": [
        {"path": "limits.a.b", "old": {"$missing": True}, "new": 1}]}, filled
    # 더 깊은 중첩 빈 dict 삭제도 탐지, 양쪽 다 빈 dict면 차이 없음.
    deep = diff_manifests(
        index_manifest([{"id": "nested", "limits": {"a": {"b": {}}}}]),
        index_manifest([{"id": "nested", "limits": {"a": {}}}])
    )["changedProviders"]["nested"]
    assert deep == {"limits": [
        {"path": "limits.a.b", "old": {}, "new": {"$missing": True}}]}, deep
    assert not diff_manifests(
        index_manifest(nested_old), index_manifest(nested_old))["hasDiff"]

    # bool vs int 구분: true→1·false→0은 변경, true→true·1→1은 무변경.
    for before, after in ((True, 1), (1, True), (False, 0), (0, False)):
        bool_fields = diff_manifests(
            index_manifest([{"id": "flag", "limits": {"enabled": before}}]),
            index_manifest([{"id": "flag", "limits": {"enabled": after}}])
        )["changedProviders"]["flag"]
        assert bool_fields == {"limits": [
            {"path": "limits.enabled", "old": before, "new": after}]}, \
            (before, after, bool_fields)
        # dict 동등 비교는 True==1이라 타입까지 따로 확인한다.
        assert type(bool_fields["limits"][0]["old"]) is type(before)
        assert type(bool_fields["limits"][0]["new"]) is type(after)
    for same_value in (True, False, 1, 0):
        assert not diff_manifests(
            index_manifest([{"id": "flag", "limits": {"enabled": same_value}}]),
            index_manifest([{"id": "flag", "limits": {"enabled": same_value}}])
        )["hasDiff"], same_value
    # 배열·중첩 dict 안쪽 bool도 구분한다.
    assert diff_manifests(
        index_manifest([{"id": "flag", "limits": {"flags": [True]}}]),
        index_manifest([{"id": "flag", "limits": {"flags": [1]}}])
    )["hasDiff"]
    assert diff_manifests(
        index_manifest([{"id": "flag", "selfLimits": {"a": {"on": False}}}]),
        index_manifest([{"id": "flag", "selfLimits": {"a": {"on": 0}}}])
    )["hasDiff"]

    with tempfile.TemporaryDirectory() as tmp:
        old_path, new_path = Path(tmp) / "old.json", Path(tmp) / "new.json"
        old_path.write_text(json.dumps(base), encoding="utf-8")
        new_path.write_text(json.dumps(base), encoding="utf-8")
        assert run(old_path, new_path, as_json=False) == 0
        new_path.write_text(json.dumps(changed), encoding="utf-8")
        assert run(old_path, new_path, as_json=True) == 1
        new_path.write_text("{깨진 json", encoding="utf-8")
        assert run(old_path, new_path, as_json=False) == 2
        new_path.write_text(json.dumps(base + [base[0]]), encoding="utf-8")
        assert run(old_path, new_path, as_json=False) == 2  # id 중복
        new_path.write_text(json.dumps(
            [{"id": "x", "warnings": "배열아님"}]), encoding="utf-8")
        assert run(old_path, new_path, as_json=False) == 2  # 타입 오류
        new_path.write_text(json.dumps(
            [{"id": "x", "allowModels": "배열아님"}]), encoding="utf-8")
        assert run(old_path, new_path, as_json=False) == 2  # 가드 필드 타입
        new_path.write_text(json.dumps(
            [{"id": "x", "baseUrl": 123}]), encoding="utf-8")
        assert run(old_path, new_path, as_json=False) == 2  # 스칼라 타입
        assert run(old_path, Path(tmp) / "없음.json", as_json=False) == 2
    print("self-test PASS (추가1·삭제1·변경1곳/8필드·limits 키2건·"
          "빈dict전이 양방향 각1건·중첩빈dict 생김/사라짐/채움/깊은중첩·"
          "bool-int 구분 4방향+배열/중첩·"
          "warnings 순서무시·allowModels 순서변경 탐지·"
          "allow추가/deny삭제/defaultModel/baseUrl 탐지·필드삭제 탐지·"
          "종료코드 0/1/2·오류 6종: 깨진JSON/id중복/타입3/파일없음)")
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="매니페스트 두 파일 비교(오프라인): 업체 추가/삭제, "
                    "verifiedAt·limits·warnings·selfLimits·allowModels·"
                    "denyModelPatterns·defaultModel·baseUrl 변경")
    parser.add_argument("old", nargs="?", help="비교 기준(옛) 매니페스트 JSON")
    parser.add_argument("new", nargs="?", help="비교 대상(새) 매니페스트 JSON")
    parser.add_argument("--json", action="store_true", help="JSON으로 출력")
    parser.add_argument("--self-test", action="store_true", help="자체 시험 실행")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    if not args.old or not args.new:
        parser.error("OLD와 NEW 매니페스트 경로가 모두 필요합니다")
    return run(args.old, args.new, args.json)


if __name__ == "__main__":
    sys.exit(main())
