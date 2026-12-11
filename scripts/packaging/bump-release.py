"""Strict SemVer bump and workspace version consistency checker for PecoFence."""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

_SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(_SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPTS_DIR))
from repo_root import find_repo_root  # noqa: E402

ROOT = find_repo_root(__file__)
SEMVER_RE = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$"
)
WORKSPACE_VER_RE = re.compile(r'(?ms)^(\[workspace\.package\]\s+.*?^version\s*=\s*")([^"]+)(")')


def parse_semver(raw: str) -> tuple[int, int, int, tuple[str, ...]]:
    text = raw.strip().lstrip("vV")
    match = SEMVER_RE.fullmatch(text)
    if not match:
        raise ValueError(f"Invalid release version: {raw}")
    prerelease = tuple(match.group(4).split(".")) if match.group(4) else ()
    if any(re.fullmatch(r"0\d+", part) for part in prerelease):
        raise ValueError(f"Leading zeros are not allowed in prerelease identifiers: {raw}")
    return (int(match.group(1)), int(match.group(2)), int(match.group(3)), prerelease)


def is_newer(candidate: str, current: str) -> bool:
    a_maj, a_min, a_pat, a_pre = parse_semver(candidate)
    b_maj, b_min, b_pat, b_pre = parse_semver(current)
    if (a_maj, a_min, a_pat) != (b_maj, b_min, b_pat):
        return (a_maj, a_min, a_pat) > (b_maj, b_min, b_pat)
    if not a_pre and not b_pre:
        return False
    if not a_pre:
        return True
    if not b_pre:
        return False
    for pa, pb in zip(a_pre, b_pre, strict=False):
        if pa == pb:
            continue
        a_num, b_num = pa.isdigit(), pb.isdigit()
        if a_num and b_num:
            return int(pa) > int(pb)
        if a_num != b_num:
            return not a_num
        return pa > pb
    return len(a_pre) > len(b_pre)


def compute_next(current: str, bump: str, custom: str = "") -> str:
    maj, min_, pat, pre = parse_semver(current)
    if bump == "custom":
        nxt = custom.strip().lstrip("vV")
        parse_semver(nxt)
    elif bump == "major":
        nxt = f"{maj + 1}.0.0"
    elif bump == "minor":
        nxt = f"{maj}.{min_ + 1}.0"
    elif bump == "patch":
        nxt = f"{maj}.{min_}.{pat}" if pre else f"{maj}.{min_}.{pat + 1}"
    else:
        raise ValueError(f"Unsupported bump type: {bump}")
    if not is_newer(nxt, current):
        raise ValueError(f"Next version {nxt} must be newer than current version {current}")
    return nxt


def workspace_versioned_crates(root: Path) -> tuple[str, list[str]]:
    manifest = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    version = manifest["workspace"]["package"]["version"]
    crates = []
    for member in manifest["workspace"]["members"]:
        member_toml = root / member / "Cargo.toml"
        if not member_toml.is_file():
            continue
        pkg = tomllib.loads(member_toml.read_text(encoding="utf-8")).get("package", {})
        if isinstance(pkg.get("version"), dict) and pkg["version"].get("workspace") is True:
            crates.append(pkg["name"])
    return version, sorted(crates)


def changelog_has_version(changelog_text: str, version: str) -> bool:
    pattern = re.compile(
        rf"^##\s+(?:\[{re.escape(version)}\]|{re.escape(version)})(?:\s|$)",
        re.MULTILINE,
    )
    return pattern.search(changelog_text) is not None


def check_changelog(version: str, root: Path = ROOT) -> None:
    changelog_path = root / "CHANGELOG.md"
    if not changelog_path.is_file():
        raise ValueError("Missing CHANGELOG.md")
    changelog_text = changelog_path.read_text(encoding="utf-8")
    if not changelog_has_version(changelog_text, version):
        raise ValueError(
            f"CHANGELOG.md is missing a heading for version {version} "
            f"(expected '## {version}' or '## [{version}]')"
        )


def check_versions(root: Path = ROOT) -> str:
    version, crates = workspace_versioned_crates(root)
    parse_semver(version)
    lock_path = root / "Cargo.lock"
    if not lock_path.is_file():
        raise ValueError("Missing Cargo.lock")
    lock = tomllib.loads(lock_path.read_text(encoding="utf-8"))
    mismatches = []
    by_name = {
        pkg["name"]: pkg["version"] for pkg in lock.get("package", []) if "source" not in pkg
    }
    for name in crates:
        got = by_name.get(name)
        if got != version:
            mismatches.append(f"{name}: Cargo.lock has {got!r}, expected {version!r}")
    if mismatches:
        raise ValueError("Version mismatch:\n  " + "\n  ".join(mismatches))
    check_changelog(version, root)
    return version


def bump_workspace(bump: str, custom: str = "", root: Path = ROOT) -> str:
    current, crates = workspace_versioned_crates(root)
    nxt = compute_next(current, bump, custom)
    check_changelog(nxt, root)

    cargo_path = root / "Cargo.toml"
    cargo_text = cargo_path.read_text(encoding="utf-8")
    match = WORKSPACE_VER_RE.search(cargo_text)
    if not match:
        raise ValueError("Could not locate [workspace.package] version in Cargo.toml")
    cargo_path.write_text(
        cargo_text[: match.start(2)] + nxt + cargo_text[match.end(2) :],
        encoding="utf-8",
    )

    lock_path = root / "Cargo.lock"
    if lock_path.is_file():
        lock_text = lock_path.read_text(encoding="utf-8")
        for name in crates:
            lock_text = re.sub(
                rf'(\[\[package\]\]\s+name = "{re.escape(name)}"\s+version = )"[^"]+"',
                rf'\1"{nxt}"',
                lock_text,
            )
        lock_path.write_text(lock_text, encoding="utf-8")
    check_versions(root)
    return nxt


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify Cargo.toml, Cargo.lock, and CHANGELOG.md workspace versions agree",
    )
    parser.add_argument("bump", nargs="?", choices=("patch", "minor", "major", "custom"))
    parser.add_argument("custom_version", nargs="?", default="")
    args = parser.parse_args()
    try:
        if args.check:
            version = check_versions(ROOT)
            print(f"versions agree on {version}")
            return 0
        if not args.bump:
            parser.error("bump type is required unless --check is specified")
        print(bump_workspace(args.bump, args.custom_version, ROOT))
        return 0
    except ValueError as error:
        print(str(error), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
