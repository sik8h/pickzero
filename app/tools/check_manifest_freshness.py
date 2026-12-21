#!/usr/bin/env python3
"""PickZero 업체 매니페스트 신선도 검사 (로컬·오프라인 전용).

사용법:
  python3 app/tools/check_manifest_freshness.py [--today YYYY-MM-DD]
      [--days 30] [--json] [--manifest 경로]
  python3 app/tools/check_manifest_freshness.py --self-test

의존성: python3 표준 라이브러리. 네트워크·실 API 호출 없음.

업체별 verifiedAt(공식 확인일, custom은 작성 기준일)이 기준일로부터
--days일(기본 30일)을 초과해 지난 업체를 "재확인 필요(만료)" 목록으로
산출한다. 경계는 앱(manifest.rs VERIFIED_AT_STALE_DAYS)과 같다:
정확히 30일째는 아직 만료가 아니고 31일째부터 만료다.
기본 기준일은 앱(manifest.rs today_utc)과 같은 UTC 오늘 날짜다.
verifiedAt은 현지 날짜 규약이라 기준일+1일까지 허용하고, 그보다
미래(기준일+2일 이상)는 앱 검증과 같이 오류로 처리한다.

--days는 0~36500일만 허용한다(상한 초과·만료일 계산 오버플로는
오류). 업체 id가 중복돼도 오류다.
종료코드: 0=만료 없음, 1=만료 업체 있음, 2=매니페스트·날짜·인자 오류.
업체 페이지 자동 수집·서명 업데이트 채널은 이 스크립트 범위가 아니다
(후속·미확인, STATE.md 기록).
"""
import argparse
import json
import sys
import tempfile
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
DEFAULT_MANIFEST = ROOT / "app" / "src-tauri" / "providers.manifest.json"
DEFAULT_DAYS = 30
# --days 상한(100년). 거대한 값이 만료일 계산에서 OverflowError로
# 새지 않게 인자 단계에서 오류(종료코드 2)로 막는다.
MAX_DAYS = 36500
# 앱(manifest.rs)과 같은 미래 허용 폭: 현지 날짜 규약으로 기준일+1일까지.
FUTURE_TOLERANCE_DAYS = 1


def today_utc(now=None):
    """오늘 날짜(UTC). 앱 today_utc와 같은 기본 기준일.

    now는 자체 시험용 주입값(시간대 있는 datetime)이다.
    """
    moment = now if now is not None else datetime.now(timezone.utc)
    return moment.astimezone(timezone.utc).date()


def parse_date(text):
    """YYYY-MM-DD를 date로. 형식이 깨지면 ValueError."""
    parts = text.split("-")
    if len(parts) != 3 or len(parts[0]) != 4 or len(parts[1]) != 2 or len(parts[2]) != 2:
        raise ValueError(f"날짜 형식 오류: {text!r} (YYYY-MM-DD 필요)")
    return date(int(parts[0]), int(parts[1]), int(parts[2]))


def evaluate(manifests, today, days=DEFAULT_DAYS):
    """(업체별 결과 목록, 오류 목록) 반환. 만료 판정은 age > days."""
    rows, errors = [], []
    if isinstance(days, bool) or not isinstance(days, int) \
            or days < 0 or days > MAX_DAYS:
        return rows, [f"--days는 0~{MAX_DAYS}일이어야 함: {days!r}"]
    if not isinstance(manifests, list):
        return rows, ["매니페스트 최상위가 배열이 아님"]
    seen_ids = set()
    for entry in manifests:
        if not isinstance(entry, dict):
            errors.append(f"업체 항목이 객체가 아님: {entry!r}")
            continue
        pid = entry.get("id")
        verified = entry.get("verifiedAt")
        if not isinstance(pid, str) or not pid:
            errors.append(f"id 없는 업체 항목: {entry!r}")
            continue
        if pid in seen_ids:
            errors.append(f"id 중복: {pid}")
            continue
        seen_ids.add(pid)
        if not isinstance(verified, str):
            errors.append(f"{pid}: verifiedAt이 문자열이 아님: {verified!r}")
            continue
        try:
            verified_date = parse_date(verified)
        except ValueError as exc:
            errors.append(f"{pid}: {exc}")
            continue
        # 서수 비교: today가 date.max여도 +1일 계산이 넘치지 않는다.
        if verified_date.toordinal() > today.toordinal() \
                + FUTURE_TOLERANCE_DAYS:
            errors.append(
                f"{pid}: verifiedAt {verified}가 기준일 {today.isoformat()}보다 미래임")
            continue
        age = (today - verified_date).days
        # 만료가 시작되는 날짜(age == days + 1 인 날). 표현 가능한
        # 날짜 범위를 넘으면 오버플로 오류로 처리한다(종료코드 2).
        expires_ordinal = verified_date.toordinal() + days + 1
        if expires_ordinal > date.max.toordinal():
            errors.append(
                f"{pid}: 만료일 계산 오버플로(verifiedAt {verified}, "
                f"--days {days})")
            continue
        rows.append({
            "id": pid,
            "verifiedAt": verified,
            "verifiedAtKind": entry.get("verifiedAtKind"),
            "ageDays": age,
            "expired": age > days,
            "expiresOn": date.fromordinal(expires_ordinal).isoformat(),
        })
    return rows, errors


def report(rows, errors, today, days):
    expired = [r for r in rows if r["expired"]]
    upcoming = [r for r in rows if not r["expired"]]
    next_boundary = min((r["expiresOn"] for r in upcoming), default=None)
    return {
        "today": today.isoformat(),
        "thresholdDays": days,
        "total": len(rows),
        "expiredCount": len(expired),
        "expired": expired,
        "providers": rows,
        "nextExpiryOn": next_boundary,
        "errors": errors,
    }


def print_text(rep):
    print(f"기준일 {rep['today']} · 재확인 기준 {rep['thresholdDays']}일 초과 · "
          f"업체 {rep['total']}곳 중 만료 {rep['expiredCount']}곳")
    for row in rep["providers"]:
        mark = "만료(재확인 필요)" if row["expired"] else "유효"
        print(f"- {row['id']}: verifiedAt {row['verifiedAt']}"
              f"({row['verifiedAtKind']}) · {row['ageDays']}일 경과 · {mark}"
              f" · 만료 시작 {row['expiresOn']}")
    if rep["expired"]:
        print("만료 업체 목록: " + ", ".join(r["id"] for r in rep["expired"]))
    elif rep["nextExpiryOn"]:
        print(f"만료 업체 없음. 다음 만료 시작일: {rep['nextExpiryOn']}")
    for err in rep["errors"]:
        print(f"오류: {err}", file=sys.stderr)


def run(manifest_path, today, days, as_json):
    try:
        manifests = json.loads(Path(manifest_path).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        print(f"오류: 매니페스트를 읽을 수 없음: {exc}", file=sys.stderr)
        return 2
    rows, errors = evaluate(manifests, today, days)
    rep = report(rows, errors, today, days)
    if as_json:
        print(json.dumps(rep, ensure_ascii=False, indent=2))
    else:
        print_text(rep)
    if errors:
        return 2
    return 1 if rep["expiredCount"] else 0


def self_test():
    """경계·오류·종료코드 자체 시험. 실패하면 AssertionError."""
    today = date(2027, 1, 18)
    sample = [
        # 정확히 30일째: 아직 만료 아님.
        {"id": "edge30", "verifiedAt": "2026-12-19", "verifiedAtKind": "official"},
        # 31일째: 만료.
        {"id": "edge31", "verifiedAt": "2026-12-18", "verifiedAtKind": "official"},
        {"id": "fresh", "verifiedAt": "2027-01-18", "verifiedAtKind": "authored"},
    ]
    rows, errors = evaluate(sample, today)
    assert not errors, errors
    by_id = {r["id"]: r for r in rows}
    assert by_id["edge30"]["ageDays"] == 30 and not by_id["edge30"]["expired"]
    assert by_id["edge31"]["ageDays"] == 31 and by_id["edge31"]["expired"]
    assert by_id["edge31"]["expiresOn"] == "2027-01-18"
    assert by_id["fresh"]["ageDays"] == 0 and not by_id["fresh"]["expired"]
    rep = report(rows, errors, today, DEFAULT_DAYS)
    assert rep["expiredCount"] == 1 and rep["expired"][0]["id"] == "edge31"
    assert rep["nextExpiryOn"] == "2027-01-19", rep["nextExpiryOn"]

    # 미래 경계(앱 정합): 기준일+1일은 현지 날짜 규약으로 허용(age -1,
    # 만료 아님), 기준일+2일부터는 오류로 제외된다.
    fut_rows, fut_errors = evaluate(
        [{"id": "future1", "verifiedAt": "2027-01-19"},
         {"id": "future2", "verifiedAt": "2027-01-20"}], today)
    assert [r["id"] for r in fut_rows] == ["future1"], fut_rows
    assert fut_rows[0]["ageDays"] == -1 and not fut_rows[0]["expired"]
    assert len(fut_errors) == 1 and "future2" in fut_errors[0] \
        and "미래" in fut_errors[0], fut_errors
    # 기본 기준일 UTC(앱 정합): KST 2027-01-18 00:30은 UTC 2027-01-17.
    assert today_utc(datetime(2027, 1, 18, 0, 30,
                              tzinfo=timezone(timedelta(hours=9)))) == date(2027, 1, 17)
    assert today_utc(datetime(2027, 1, 18, 0, 30,
                              tzinfo=timezone.utc)) == date(2027, 1, 18)

    bad_rows, bad_errors = evaluate(
        [{"id": "broken", "verifiedAt": "2026-02-31"},
         {"id": "missing"},
         {"verifiedAt": "2026-12-18"}], today)
    assert bad_rows == [] and len(bad_errors) == 3, bad_errors

    # id 중복: 두 번째 항목은 오류로 제외(만료 수 이중 집계 방지).
    dup_rows, dup_errors = evaluate(
        [{"id": "dup", "verifiedAt": "2026-12-18"},
         {"id": "dup", "verifiedAt": "2026-12-18"}], today)
    assert [r["id"] for r in dup_rows] == ["dup"], dup_rows
    assert len(dup_errors) == 1 and "중복" in dup_errors[0], dup_errors

    # --days 상한·오버플로: 거대한 값도 예외 없이 오류로 반환.
    for bad_days in (-1, MAX_DAYS + 1, 10 ** 12, True):
        over_rows, over_errors = evaluate(sample, today, days=bad_days)
        assert over_rows == [] and len(over_errors) == 1 \
            and "--days" in over_errors[0], (bad_days, over_errors)
    # 상한 자체는 허용(전부 유효).
    cap_rows, cap_errors = evaluate(sample, today, days=MAX_DAYS)
    assert not cap_errors and not any(r["expired"] for r in cap_rows)
    # 만료일이 표현 범위를 넘는 경우도 오버플로 오류.
    far_rows, far_errors = evaluate(
        [{"id": "far", "verifiedAt": "9999-12-31"}],
        date(9999, 12, 31), days=DEFAULT_DAYS)
    assert far_rows == [] and len(far_errors) == 1 \
        and "오버플로" in far_errors[0], far_errors

    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "manifest.json"
        path.write_text(json.dumps(sample), encoding="utf-8")
        assert run(path, today, DEFAULT_DAYS, as_json=True) == 1
        path.write_text(json.dumps(sample[:1]), encoding="utf-8")
        assert run(path, today, DEFAULT_DAYS, as_json=False) == 0
        path.write_text("{깨진 json", encoding="utf-8")
        assert run(path, today, DEFAULT_DAYS, as_json=False) == 2
        # 미래+2일만 있으면 만료가 아니라 오류 종료코드 2.
        path.write_text(json.dumps(
            [{"id": "future2", "verifiedAt": "2027-01-20"}]), encoding="utf-8")
        assert run(path, today, DEFAULT_DAYS, as_json=False) == 2
        # 미래+1일만 있으면 오류·만료 없이 종료코드 0.
        path.write_text(json.dumps(
            [{"id": "future1", "verifiedAt": "2027-01-19"}]), encoding="utf-8")
        assert run(path, today, DEFAULT_DAYS, as_json=False) == 0
        # id 중복은 만료 여부와 무관하게 종료코드 2.
        path.write_text(json.dumps(
            [{"id": "dup", "verifiedAt": "2027-01-18"},
             {"id": "dup", "verifiedAt": "2027-01-18"}]), encoding="utf-8")
        assert run(path, today, DEFAULT_DAYS, as_json=False) == 2
        # --days 상한 초과·거대 값도 종료코드 2(예외·트레이스백 없음).
        path.write_text(json.dumps(sample), encoding="utf-8")
        assert run(path, today, MAX_DAYS + 1, as_json=False) == 2
        assert run(path, today, 10 ** 12, as_json=False) == 2
        assert run(path, today, MAX_DAYS, as_json=False) == 0
    # CLI 인자 단계에서도 상한 초과는 종료코드 2(argparse 오류).
    for argv in (["--days", str(MAX_DAYS + 1)], ["--days", "-1"],
                 ["--days", "999999999999"]):
        try:
            main(argv)
        except SystemExit as exc:
            assert exc.code == 2, (argv, exc.code)
        else:
            raise AssertionError(f"상한 초과가 통과됨: {argv}")
    print("self-test PASS (경계 30/31일·미래 +1일 허용/+2일 오류·"
          "기본 기준일 UTC·만료 목록·오류 3건·id중복 exit2·"
          "--days 상한/오버플로 exit2·종료코드 0/1/2)")
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description="매니페스트 verifiedAt 신선도 검사(오프라인)")
    parser.add_argument("--today", help="기준일 YYYY-MM-DD (기본: 오늘 UTC 날짜, 앱과 동일)")
    parser.add_argument("--days", type=int, default=DEFAULT_DAYS,
                        help=f"재확인 기준 일수, 초과 시 만료 (기본 30, "
                             f"0~{MAX_DAYS})")
    parser.add_argument("--json", action="store_true", help="JSON으로 출력")
    parser.add_argument("--manifest", default=str(DEFAULT_MANIFEST),
                        help="매니페스트 경로 (기본: app/src-tauri/providers.manifest.json)")
    parser.add_argument("--self-test", action="store_true", help="자체 시험 실행")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    if args.days < 0 or args.days > MAX_DAYS:
        parser.error(f"--days는 0~{MAX_DAYS}일이어야 합니다")
    try:
        today = parse_date(args.today) if args.today else today_utc()
    except ValueError as exc:
        parser.error(str(exc))
    return run(args.manifest, today, args.days, args.json)


if __name__ == "__main__":
    sys.exit(main())
