#!/usr/bin/env python3
"""Compare two PecoFence diagnose.json snapshots for A/B regression checks.

Accepts either raw diagnose.json snapshots or `pecofence-cli diagnose --json`
envelopes (`{"ok": true, "data": {...}}`). Uses only the Python standard library.
"""

from __future__ import annotations

import argparse
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

MIB = 1024.0 * 1024.0

CORE_SECTIONS: tuple[tuple[str, tuple[tuple[str, str, str], ...]], ...] = (
    (
        "memory",
        (
            ("workingSetBytes", "bytes", "memory"),
            ("privateWorkingSetBytes", "bytes", "memory"),
            ("privateUsageBytes", "bytes", "memory"),
            ("sharedCommitBytes", "bytes", "memory"),
            ("pageFaultCount", "count", "memory"),
        ),
    ),
    (
        "systemMemory",
        (
            ("memoryLoadPercent", "percent", "systemMemory"),
            ("commitUsedBytes", "bytes", "systemMemory"),
            ("commitPercent", "percent", "systemMemory"),
        ),
    ),
    (
        "handles",
        (
            ("gdiHandles", "count", "handles"),
            ("userHandles", "count", "handles"),
        ),
    ),
    (
        "runtime",
        (
            ("fences", "count", "runtime"),
            ("dying", "count", "runtime"),
            ("panelMounts", "count", "runtime"),
            ("droppedLogEvents", "count", "runtime_or_root"),
        ),
    ),
)

OPTIONAL_SECTIONS: tuple[str, ...] = (
    "highWater",
    "processPerf",
    "caches",
    "perf",
    "startup",
    "frames",
)


def is_number(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def unwrap_snapshot(payload: Any) -> dict[str, Any]:
    """Return the diagnose snapshot dict from a raw snapshot or CLI envelope."""
    if not isinstance(payload, dict):
        raise ValueError("diagnose JSON root must be an object")
    if "ok" in payload and "data" in payload:
        if payload.get("ok") is False:
            error = payload.get("error") or payload.get("message") or "envelope reported ok=false"
            raise ValueError(f"diagnose envelope failed: {error}")
        data = payload.get("data")
        if not isinstance(data, dict):
            raise ValueError("diagnose envelope 'data' field must be an object")
        return data
    return payload


def load_snapshot(path: Path) -> dict[str, Any]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    return unwrap_snapshot(raw)


def _get_nested_value(snapshot: dict[str, Any], section: str, key: str, source: str) -> Any:
    if source == "runtime_or_root":
        rt = snapshot.get("runtime")
        if isinstance(rt, dict) and key in rt:
            return rt.get(key)
        return snapshot.get(key)
    sec = snapshot.get(section)
    if isinstance(sec, dict):
        return sec.get(key)
    return None


def compute_metric_diff(before: Any, after: Any, unit: str) -> dict[str, Any]:
    b_num = is_number(before)
    a_num = is_number(after)
    delta: float | int | None = None
    pct_change: float | None = None
    delta_mb: float | None = None
    before_mb: float | None = None
    after_mb: float | None = None

    if unit == "bytes":
        if b_num:
            before_mb = round(float(before) / MIB, 3)
        if a_num:
            after_mb = round(float(after) / MIB, 3)

    if b_num and a_num:
        delta = after - before
        if unit == "bytes":
            delta_mb = round(float(delta) / MIB, 3)
        if float(before) != 0.0:
            pct_change = round((float(delta) / abs(float(before))) * 100.0, 2)

    entry: dict[str, Any] = {
        "unit": unit,
        "before": before,
        "after": after,
        "delta": delta,
        "pctChange": pct_change,
    }
    if unit == "bytes":
        entry["beforeMb"] = before_mb
        entry["afterMb"] = after_mb
        entry["deltaMb"] = delta_mb
    return entry


def _flatten_dict(data: Any, prefix: str = "") -> dict[str, Any]:
    flat: dict[str, Any] = {}
    if not isinstance(data, dict):
        if prefix:
            flat[prefix] = data
        return flat
    for key, value in data.items():
        full_key = f"{prefix}.{key}" if prefix else str(key)
        if isinstance(value, dict):
            flat.update(_flatten_dict(value, full_key))
        else:
            flat[full_key] = value
    return flat


def _infer_unit(key: str, before: Any, after: Any) -> str:
    leaf = key.rsplit(".", 1)[-1]
    lower = leaf.lower()
    if lower.endswith("bytes"):
        return "bytes"
    if lower.endswith("percent") or lower.endswith("pct"):
        return "percent"
    if is_number(before) or is_number(after):
        return "count"
    return "value"


def _extract_meta(snapshot: dict[str, Any]) -> dict[str, Any]:
    return {
        "version": snapshot.get("version"),
        "pid": snapshot.get("pid"),
        "generatedAt": snapshot.get("generatedAt"),
        "health": snapshot.get("health"),
    }


def evaluate_regressions(
    sections: dict[str, dict[str, dict[str, Any]]],
    max_private_commit_delta_mb: float | None = None,
    max_handle_delta: int | None = None,
) -> list[dict[str, Any]]:
    regressions: list[dict[str, Any]] = []

    if max_private_commit_delta_mb is not None:
        entry = sections.get("memory", {}).get("privateUsageBytes")
        delta_mb = entry.get("deltaMb") if isinstance(entry, dict) else None
        if delta_mb is None:
            regressions.append(
                {
                    "metric": "memory.privateUsageBytes",
                    "limit": max_private_commit_delta_mb,
                    "actual": None,
                    "message": "memory.privateUsageBytes missing in one or both snapshots",
                }
            )
        elif delta_mb > max_private_commit_delta_mb:
            regressions.append(
                {
                    "metric": "memory.privateUsageBytes",
                    "limit": max_private_commit_delta_mb,
                    "actual": delta_mb,
                    "message": (
                        f"memory.privateUsageBytes delta {delta_mb:+.3f} MB "
                        f"exceeds limit {max_private_commit_delta_mb:.3f} MB"
                    ),
                }
            )

    if max_handle_delta is not None:
        for handle_key in ("gdiHandles", "userHandles"):
            entry = sections.get("handles", {}).get(handle_key)
            delta = entry.get("delta") if isinstance(entry, dict) else None
            if delta is None:
                regressions.append(
                    {
                        "metric": f"handles.{handle_key}",
                        "limit": max_handle_delta,
                        "actual": None,
                        "message": f"handles.{handle_key} missing in one or both snapshots",
                    }
                )
            elif delta > max_handle_delta:
                regressions.append(
                    {
                        "metric": f"handles.{handle_key}",
                        "limit": max_handle_delta,
                        "actual": delta,
                        "message": (
                            f"handles.{handle_key} delta {delta:+d} "
                            f"exceeds limit {max_handle_delta}"
                        ),
                    }
                )

    return regressions


def diff_snapshots(
    before_raw: Any,
    after_raw: Any,
    max_private_commit_delta_mb: float | None = None,
    max_handle_delta: int | None = None,
) -> dict[str, Any]:
    before = unwrap_snapshot(before_raw)
    after = unwrap_snapshot(after_raw)

    sections: dict[str, dict[str, dict[str, Any]]] = {}
    for section_name, metrics in CORE_SECTIONS:
        sec_result: dict[str, dict[str, Any]] = {}
        for key, unit, source in metrics:
            b_val = _get_nested_value(before, section_name, key, source)
            a_val = _get_nested_value(after, section_name, key, source)
            sec_result[key] = compute_metric_diff(b_val, a_val, unit)
        sections[section_name] = sec_result

    optional_present: list[str] = []
    for section_name in OPTIONAL_SECTIONS:
        b_sec = before.get(section_name)
        a_sec = after.get(section_name)
        if b_sec is None and a_sec is None:
            continue
        optional_present.append(section_name)
        b_flat = _flatten_dict(b_sec) if b_sec is not None else {}
        a_flat = _flatten_dict(a_sec) if a_sec is not None else {}
        all_keys: list[str] = list(dict.fromkeys([*b_flat.keys(), *a_flat.keys()]))
        sec_result = {}
        for key in all_keys:
            b_val = b_flat.get(key)
            a_val = a_flat.get(key)
            unit = _infer_unit(key, b_val, a_val)
            sec_result[key] = compute_metric_diff(b_val, a_val, unit)
        sections[section_name] = sec_result

    regressions = evaluate_regressions(
        sections,
        max_private_commit_delta_mb=max_private_commit_delta_mb,
        max_handle_delta=max_handle_delta,
    )

    return {
        "before": _extract_meta(before),
        "after": _extract_meta(after),
        "sections": sections,
        "optionalSectionsPresent": optional_present,
        "regressions": regressions,
        "ok": len(regressions) == 0,
    }


def _fmt_value(value: Any, unit: str) -> str:
    if value is None:
        return "n/a"
    if unit == "bytes" and is_number(value):
        return f"{float(value) / MIB:.2f} MB"
    if unit == "percent" and is_number(value):
        return f"{float(value):.2f}%"
    if isinstance(value, float):
        return f"{value:.2f}"
    return str(value)


def _fmt_delta(entry: dict[str, Any]) -> str:
    delta = entry.get("delta")
    unit = entry.get("unit", "count")
    if delta is None:
        return "n/a"
    if unit == "bytes":
        return f"{float(delta) / MIB:+.2f} MB"
    if unit == "percent":
        return f"{float(delta):+.2f} pp"
    if isinstance(delta, int):
        return f"{delta:+d}"
    if isinstance(delta, float):
        return f"{delta:+.2f}"
    return str(delta)


def _fmt_pct(pct: float | None) -> str:
    if pct is None:
        return "n/a"
    return f"{pct:+.2f}%"


def format_report(diff: dict[str, Any]) -> str:
    lines: list[str] = []
    b_meta = diff["before"]
    a_meta = diff["after"]
    lines.append(
        f"Before: version={b_meta.get('version') or '?'} "
        f"pid={b_meta.get('pid') or '?'} "
        f"health={b_meta.get('health') or '?'} "
        f"ts={b_meta.get('generatedAt') or '?'}"
    )
    lines.append(
        f"After:  version={a_meta.get('version') or '?'} "
        f"pid={a_meta.get('pid') or '?'} "
        f"health={a_meta.get('health') or '?'} "
        f"ts={a_meta.get('generatedAt') or '?'}"
    )

    for section_name, metrics in diff["sections"].items():
        lines.append("")
        lines.append(f"[{section_name}]")
        if not metrics:
            lines.append("  (empty)")
            continue
        name_w = max(len(k) for k in metrics)
        name_w = max(name_w, 6)
        lines.append(
            f"  {'metric':<{name_w}}  {'before':>12}  {'after':>12}  {'delta':>12}  {'change':>9}"
        )
        for key, entry in metrics.items():
            unit = entry.get("unit", "count")
            lines.append(
                f"  {key:<{name_w}}  "
                f"{_fmt_value(entry.get('before'), unit):>12}  "
                f"{_fmt_value(entry.get('after'), unit):>12}  "
                f"{_fmt_delta(entry):>12}  "
                f"{_fmt_pct(entry.get('pctChange')):>9}"
            )

    regressions = diff.get("regressions", [])
    if regressions:
        lines.append("")
        lines.append("REGRESSIONS:")
        for reg in regressions:
            lines.append(f"  - {reg['message']}")
    return "\n".join(lines)


def _sample_snapshot(
    *,
    private_commit_mb: float = 20.0,
    working_set_mb: float = 30.0,
    gdi_handles: int = 100,
    user_handles: int = 80,
    dropped_top_level: int = 0,
    extra: dict[str, Any] | None = None,
) -> dict[str, Any]:
    snap: dict[str, Any] = {
        "schema": 1,
        "health": "healthy",
        "version": "1.0.0",
        "pid": 1234,
        "generatedAt": 1700000000,
        "droppedLogEvents": dropped_top_level,
        "memory": {
            "workingSetBytes": int(working_set_mb * MIB),
            "privateWorkingSetBytes": int((working_set_mb - 5.0) * MIB),
            "privateUsageBytes": int(private_commit_mb * MIB),
            "sharedCommitBytes": int(4.0 * MIB),
            "pageFaultCount": 1000,
        },
        "systemMemory": {
            "memoryLoadPercent": 50,
            "commitUsedBytes": int(8192 * MIB),
            "commitPercent": 45.0,
        },
        "handles": {
            "gdiHandles": gdi_handles,
            "userHandles": user_handles,
        },
        "runtime": {
            "fences": 4,
            "dying": 0,
            "panelMounts": 4,
        },
    }
    if extra:
        snap.update(extra)
    return snap


class DiffDiagnoseTests(unittest.TestCase):
    def test_unwrap_raw_and_envelope(self) -> None:
        raw = _sample_snapshot()
        self.assertIs(unwrap_snapshot(raw), raw)
        env = {"ok": True, "data": raw}
        self.assertIs(unwrap_snapshot(env), raw)
        with self.assertRaises(ValueError):
            unwrap_snapshot({"ok": False, "data": None, "error": "boom"})
        with self.assertRaises(ValueError):
            unwrap_snapshot(["not", "a", "dict"])

    def test_delta_math_and_zero_baseline(self) -> None:
        before = _sample_snapshot(private_commit_mb=20.0, gdi_handles=100, dropped_top_level=0)
        after = _sample_snapshot(private_commit_mb=25.0, gdi_handles=110, dropped_top_level=3)
        after["runtime"]["fences"] = 5

        diff = diff_snapshots(before, after)
        priv = diff["sections"]["memory"]["privateUsageBytes"]
        self.assertEqual(priv["deltaMb"], 5.0)
        self.assertEqual(priv["pctChange"], 25.0)

        gdi = diff["sections"]["handles"]["gdiHandles"]
        self.assertEqual(gdi["delta"], 10)
        self.assertEqual(gdi["pctChange"], 10.0)

        dropped = diff["sections"]["runtime"]["droppedLogEvents"]
        self.assertEqual(dropped["before"], 0)
        self.assertEqual(dropped["after"], 3)
        self.assertEqual(dropped["delta"], 3)
        self.assertIsNone(dropped["pctChange"])

        self.assertEqual(diff["optionalSectionsPresent"], [])
        self.assertNotIn("perf", diff["sections"])

    def test_optional_sections_handled_gracefully(self) -> None:
        before = _sample_snapshot(
            extra={"caches": {"iconEntries": 10, "iconBytes": int(2 * MIB)}}
        )
        after = _sample_snapshot(
            extra={
                "caches": {"iconEntries": 15, "iconBytes": int(3 * MIB)},
                "perf": {"refresh": {"p95Ms": 12.5}},
            }
        )
        diff = diff_snapshots(before, after)
        self.assertEqual(diff["optionalSectionsPresent"], ["caches", "perf"])
        self.assertEqual(diff["sections"]["caches"]["iconEntries"]["delta"], 5)
        self.assertEqual(diff["sections"]["caches"]["iconBytes"]["deltaMb"], 1.0)
        self.assertEqual(diff["sections"]["perf"]["refresh.p95Ms"]["after"], 12.5)
        self.assertIsNone(diff["sections"]["perf"]["refresh.p95Ms"]["before"])
        self.assertNotIn("startup", diff["sections"])

    def test_dropped_log_events_prefers_runtime_key(self) -> None:
        before = _sample_snapshot(dropped_top_level=1)
        before["runtime"]["droppedLogEvents"] = 2
        after = _sample_snapshot(dropped_top_level=1)
        after["runtime"]["droppedLogEvents"] = 4
        diff = diff_snapshots(before, after)
        self.assertEqual(diff["sections"]["runtime"]["droppedLogEvents"]["delta"], 2)

    def test_regression_thresholds_and_cli_exit_codes(self) -> None:
        before = _sample_snapshot(private_commit_mb=20.0, gdi_handles=100, user_handles=80)
        after = _sample_snapshot(private_commit_mb=24.0, gdi_handles=115, user_handles=82)
        env_after = {"ok": True, "data": after}

        with tempfile.TemporaryDirectory() as tmp:
            b_path = Path(tmp) / "before.json"
            a_path = Path(tmp) / "after.json"
            b_path.write_text(json.dumps(before), encoding="utf-8")
            a_path.write_text(json.dumps(env_after), encoding="utf-8")

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = main(
                    [
                        str(b_path),
                        str(a_path),
                        "--max-private-commit-delta-mb",
                        "5.0",
                        "--max-handle-delta",
                        "20",
                        "--json",
                    ]
                )
            self.assertEqual(rc, 0)
            ok_payload = json.loads(buf.getvalue())
            self.assertTrue(ok_payload["ok"])
            self.assertEqual(ok_payload["regressions"], [])

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = main([str(b_path), str(a_path), "--max-private-commit-delta-mb", "3.0"])
            self.assertEqual(rc, 1)
            self.assertIn("REGRESSIONS:", buf.getvalue())
            self.assertIn("privateUsageBytes", buf.getvalue())

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = main([str(b_path), str(a_path), "--max-handle-delta", "10", "--json"])
            self.assertEqual(rc, 1)
            fail_payload = json.loads(buf.getvalue())
            self.assertFalse(fail_payload["ok"])
            self.assertEqual(fail_payload["regressions"][0]["metric"], "handles.gdiHandles")


def run_self_test() -> int:
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(DiffDiagnoseTests)
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Compare two PecoFence diagnose.json snapshots for A/B regression checks."
    )
    parser.add_argument("before", nargs="?", type=Path, help="Baseline diagnose.json path")
    parser.add_argument("after", nargs="?", type=Path, help="Candidate diagnose.json path")
    parser.add_argument("--json", action="store_true", help="Emit structured JSON output")
    parser.add_argument(
        "--max-private-commit-delta-mb",
        type=float,
        default=None,
        help="Fail with exit code 1 if memory.privateUsageBytes delta (MB) exceeds this value",
    )
    parser.add_argument(
        "--max-handle-delta",
        type=int,
        default=None,
        help="Fail with exit code 1 if handles.gdiHandles or handles.userHandles delta exceeds this value",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in unit tests and exit",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    if args.self_test:
        return run_self_test()

    if args.before is None or args.after is None:
        parser.error("before and after paths are required unless --self-test is specified")

    try:
        before = load_snapshot(args.before)
        after = load_snapshot(args.after)
        diff = diff_snapshots(
            before,
            after,
            max_private_commit_delta_mb=args.max_private_commit_delta_mb,
            max_handle_delta=args.max_handle_delta,
        )
    except (OSError, ValueError, json.JSONDecodeError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(diff, indent=2))
    else:
        print(format_report(diff))

    return 0 if diff["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
