# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/release_notes.py and of the README download part: python tools/test_release_notes.py"""
import re
import unittest
from pathlib import Path

import release_notes as r

ROOT = Path(__file__).resolve().parent.parent
LOG = "# Changelog\n\n## 1.7.0 (2027-01-01)\n\n### New\n- Roofs.\n\n## 1.6.1 (2026-12-03)\n\n- Walls.\n"


class ReleaseNotes(unittest.TestCase):
    def test_changes_of_the_tagged_version_only(self):
        text = r.notes("v1.7.0", LOG)
        self.assertIn("- Roofs.", text)
        self.assertNotIn("- Walls.", text)

    def test_every_packaged_file_is_named(self):
        text = r.notes("v1.6.1", LOG)
        flow = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        for end in ["windows-x64.zip", "linux-x64.tar.gz"]:
            self.assertIn(f"$name-{end}", flow)
            self.assertIn(f"-{end}", text)
        for arch in ["arm64", "x64"]:
            self.assertIn(f"-macos-{arch}-beta.tar.gz", text)
        self.assertIn("$name-linux-arm64-beta.tar.gz", flow)
        self.assertIn("-linux-arm64-beta.tar.gz", text)

    def test_warning_help_is_there(self):
        text = r.notes("v1.6.1", LOG)
        for part in ["Run anyway", "com.apple.quarantine", "SHA-256"]:
            self.assertIn(part, text)

    def test_preview_tag_says_test_build_and_takes_its_version(self):
        text = r.notes("v1.7.0-preview.3", LOG)
        self.assertTrue(text.startswith("Test build"))
        self.assertIn("- Roofs.", text)

    def test_unknown_version_has_no_empty_heading(self):
        self.assertNotIn("What is new", r.notes("v9.9.9", LOG))

    def test_the_release_workflow_uses_it(self):
        flow = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn('python3 tools/release_notes.py "$TAG" > notes.md', flow)

    def test_the_readme_offers_every_package(self):
        readme = (ROOT / "README.md").read_text(encoding="utf-8")
        for platform, files in (
            ("**Windows** x64", ("-windows-x64-setup.exe", "-windows-x64.zip")),
            ("**macOS** ", (".dmg", ".tar.gz")),
            ("**Linux** x64", (".tar.gz",)),
            ("**Linux** ARM64", (".tar.gz",)),
        ):
            rows = [x for x in readme.splitlines() if x.startswith("| " + platform)]
            self.assertEqual(len(rows), 1, platform)
            for name in files:
                self.assertIn(name, rows[0])
        self.assertIn("(https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/latest)", readme)

    def test_the_readme_names_no_file_size(self):
        """A size goes stale with every release; the release page shows the real one."""
        readme = (ROOT / "README.md").read_text(encoding="utf-8")
        lines = [x for x in readme.splitlines() if re.search(r"releases/latest|images/download-|setup\.exe|\.dmg|\.tar\.gz", x)]
        for x in lines:
            self.assertIsNone(re.search(r"\d+\s*MB", x), x)


if __name__ == "__main__":
    unittest.main()
