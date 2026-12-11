"""Keep crates/plugin-spm free of untyped SPM wire JSON access."""

from __future__ import annotations

import re
import sys
from pathlib import Path

_SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(_SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPTS_DIR))
from repo_root import find_repo_root  # noqa: E402

ROOT = find_repo_root(__file__)
PLUGIN_SPM_DIR = Path("crates/plugin-spm")
EXCLUDED_FILES = frozenset({"clippy.toml"})
FORBIDDEN_PATTERN = re.compile(
    r'serde_json::Value|serde_json::json|\.get\("method"\)|requestId|deliveryScope'
)


def check(root: Path) -> list[str]:
    plugin_root = (root / PLUGIN_SPM_DIR).resolve()
    if not plugin_root.is_dir():
        return [f"missing directory: {PLUGIN_SPM_DIR}"]

    errors: list[str] = []
    for path in sorted(plugin_root.rglob("*")):
        if not path.is_file() or path.name in EXCLUDED_FILES:
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        rel = path.relative_to(root.resolve()).as_posix()
        for lineno, line in enumerate(text.splitlines(), start=1):
            if FORBIDDEN_PATTERN.search(line):
                errors.append(f"{rel}:{lineno}: {line.strip()}")
    return errors


def main() -> int:
    errors = check(ROOT)
    if errors:
        print("\n".join(errors), file=sys.stderr)
        print("SPM wire boundary contains untyped JSON access", file=sys.stderr)
        return 1
    print("SPM wire boundary: no untyped JSON access in crates/plugin-spm")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
