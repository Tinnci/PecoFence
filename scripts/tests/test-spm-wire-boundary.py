import importlib.util
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "spm_wire_boundary",
    Path(__file__).resolve().parents[1] / "checks" / "check-spm-wire-boundary.py",
)
POLICY = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(POLICY)


class SpmWireBoundaryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.write(
            "crates/plugin-spm/clippy.toml",
            'disallowed-types = [{ path = "serde_json::Value" }]\n'
            'disallowed-macros = [{ path = "serde_json::json" }]\n',
        )
        self.write(
            "crates/plugin-spm/src/lib.rs",
            'pub fn ok() -> &\'static str { "typed" }\n',
        )

    def write(self, rel_path: str, text: str) -> Path:
        path = self.root / rel_path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def test_clean_crate_and_clippy_config_pass(self):
        binary = self.root / "crates/plugin-spm/tests/snapshots/sample.png"
        binary.parent.mkdir(parents=True, exist_ok=True)
        binary.write_bytes(b"\x89PNG\r\n\x1a\n\xff\xfe")
        self.assertEqual(POLICY.check(self.root), [])

    def test_untyped_json_patterns_are_rejected(self):
        samples = (
            "let v: serde_json::Value = todo!();",
            "let v = serde_json::json!({});",
            'let m = obj.get("method");',
            'let id = "requestId";',
            'let scope = "deliveryScope";',
        )
        for sample in samples:
            with self.subTest(sample=sample):
                self.write("crates/plugin-spm/src/bad.rs", f"{sample}\n")
                errors = POLICY.check(self.root)
                self.assertEqual(len(errors), 1)
                self.assertIn("crates/plugin-spm/src/bad.rs:1:", errors[0])


if __name__ == "__main__":
    unittest.main()
