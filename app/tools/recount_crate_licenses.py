#!/usr/bin/env python3
"""전이 고지 수치 재현 스크립트 (ST2).

Cargo.lock에 잠긴 패키지 수와, 로컬 cargo 레지스트리 캐시
(~/.cargo/registry/src, ~/.cargo/registry/cache의 .crate)에서
실측 가능한 라이선스 선언 분포를 다시 계산한다. 네트워크 없음.
캐시에 없는 패키지는 '미확인'으로 분리해 이름을 전부 출력한다.
MPL-2.0 선언 크레이트는 전종 이름·버전·crates.io 소스 경로를 출력한다.

사용법: python3 app/tools/recount_crate_licenses.py [--lock 경로]
의존성: Python 3.11+ 표준 라이브러리만.
"""
import os
import re
import sys
import tarfile
import tomllib
from collections import Counter
from pathlib import Path

APP_DIR = Path(__file__).resolve().parent.parent
SELF_PACKAGE = "pickzero"


def registry_roots():
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    src = cargo_home / "registry" / "src"
    cache = cargo_home / "registry" / "cache"
    src_dirs = sorted(p for p in src.glob("*") if p.is_dir()) if src.is_dir() else []
    cache_dirs = sorted(p for p in cache.glob("*") if p.is_dir()) if cache.is_dir() else []
    return src_dirs, cache_dirs


def license_from_toml_text(text):
    try:
        data = tomllib.loads(text)
    except tomllib.TOMLDecodeError:
        return None
    pkg = data.get("package", {})
    if pkg.get("license"):
        return str(pkg["license"]).strip()
    if pkg.get("license-file"):
        return f"license-file:{pkg['license-file']}"
    return None


def lookup_license(name, version, src_dirs, cache_dirs):
    dirname = f"{name}-{version}"
    for root in src_dirs:
        manifest = root / dirname / "Cargo.toml"
        if manifest.is_file():
            lic = license_from_toml_text(manifest.read_text(encoding="utf-8", errors="replace"))
            if lic:
                return lic
    for root in cache_dirs:
        crate_file = root / f"{dirname}.crate"
        if crate_file.is_file():
            try:
                with tarfile.open(crate_file, "r:gz") as tf:
                    member = tf.extractfile(f"{dirname}/Cargo.toml")
                    if member is not None:
                        lic = license_from_toml_text(member.read().decode("utf-8", "replace"))
                        if lic:
                            return lic
            except (tarfile.TarError, OSError):
                pass
    return None


def main():
    lock_path = APP_DIR / "src-tauri" / "Cargo.lock"
    if "--lock" in sys.argv:
        lock_path = Path(sys.argv[sys.argv.index("--lock") + 1])
    with lock_path.open("rb") as fh:
        lock = tomllib.load(fh)
    packages = lock.get("package", [])
    third_party = [p for p in packages if p["name"] != SELF_PACKAGE]
    src_dirs, cache_dirs = registry_roots()

    verified = {}
    unverified = []
    for pkg in third_party:
        lic = lookup_license(pkg["name"], pkg["version"], src_dirs, cache_dirs)
        if lic:
            verified[(pkg["name"], pkg["version"])] = lic
        else:
            unverified.append((pkg["name"], pkg["version"]))

    print(f"Cargo.lock 전체 패키지: {len(packages)}")
    print(f"자체 패키지({SELF_PACKAGE}) 제외 제3자: {len(third_party)}")
    print(f"로컬 캐시로 라이선스 선언 확인: {len(verified)}")
    print(f"캐시 부재로 미확인: {len(unverified)}")
    print()
    print("라이선스 선언 분포 (확인분):")
    for lic, count in sorted(Counter(verified.values()).items(), key=lambda kv: (-kv[1], kv[0])):
        print(f"  {count:4d}  {lic}")
    print()
    mpl = sorted((n, v, lic) for (n, v), lic in verified.items() if "MPL-2.0" in lic)
    print(f"MPL-2.0 선언 크레이트: {len(mpl)}종")
    for name, version, lic in mpl:
        print(f"  {name} {version} [{lic}] https://crates.io/crates/{name}/{version}")
    print()
    print(f"미확인 패키지 {len(unverified)}종 (이름 버전):")
    for name, version in sorted(unverified):
        print(f"  {name} {version}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
