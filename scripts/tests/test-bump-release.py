import importlib.util
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "bump_release",
    Path(__file__).resolve().parents[1] / "packaging" / "bump-release.py",
)
BUMP = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUMP)


class BumpReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.write(
            "Cargo.toml",
            '[workspace]\nmembers = ["crates/app"]\n\n[workspace.package]\nversion = "0.0.7"\n',
        )
        self.write(
            "crates/app/Cargo.toml",
            '[package]\nname = "pecofence"\nversion.workspace = true\n',
        )
        self.write(
            "Cargo.lock",
            '[[package]]\nname = "pecofence"\nversion = "0.0.7"\n',
        )

    def write(self, rel_path: str, text: str) -> Path:
        path = self.root / rel_path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def test_check_versions_accepts_plain_and_bracketed_changelog_headings(self):
        for heading in ("## 0.0.7", "## 0.0.7 — Release", "## [0.0.7]", "## [0.0.7] - 2026-11-25"):
            with self.subTest(heading=heading):
                self.write("CHANGELOG.md", f"# Changelog\n\n{heading}\n\n- Entry.\n")
                self.assertEqual(BUMP.check_versions(self.root), "0.0.7")

    def test_check_versions_rejects_missing_or_partial_changelog_heading(self):
        self.write("CHANGELOG.md", "# Changelog\n\n## 0.0.70\n\n## 0.0.7-rc.1\n")
        with self.assertRaisesRegex(ValueError, "missing a heading for version 0.0.7"):
            BUMP.check_versions(self.root)

    def test_bump_workspace_requires_changelog_heading_without_mutating_files(self):
        self.write("CHANGELOG.md", "# Changelog\n\n## 0.0.7\n")
        with self.assertRaisesRegex(ValueError, "missing a heading for version 0.0.8"):
            BUMP.bump_workspace("patch", root=self.root)
        self.assertIn('version = "0.0.7"', (self.root / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn('version = "0.0.7"', (self.root / "Cargo.lock").read_text(encoding="utf-8"))

        self.write("CHANGELOG.md", "# Changelog\n\n## [0.0.8]\n\n## 0.0.7\n")
        self.assertEqual(BUMP.bump_workspace("patch", root=self.root), "0.0.8")
        self.assertEqual(BUMP.check_versions(self.root), "0.0.8")


if __name__ == "__main__":
    unittest.main()
