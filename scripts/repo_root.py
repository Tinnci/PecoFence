"""Locate the PecoFence repository root regardless of script nesting depth."""

from pathlib import Path


def find_repo_root(start: str | Path | None = None) -> Path:
    """Walk upward from `start` (or this file) until `Cargo.toml` is found."""
    origin = Path(start).resolve() if start is not None else Path(__file__).resolve()
    current = origin if origin.is_dir() else origin.parent
    for candidate in (current, *current.parents):
        if (candidate / "Cargo.toml").is_file() and (candidate / "scripts").is_dir():
            return candidate
    raise RuntimeError(f"Could not locate repository root from {origin}")


REPO_ROOT = find_repo_root()
