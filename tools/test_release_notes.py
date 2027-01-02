# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/release_notes.py and of the README download part: python tools/test_release_notes.py"""
import re
import unittest
from pathlib import Path

import release_notes as r
import release_ready

ROOT = Path(__file__).resolve().parent.parent
LOG = "# Changelog\n\n## 1.7.0 (2027-01-01)\n\n### New\n- Roofs.\n\n## 1.6.1 (2026-12-03)\n\n- Walls.\n"


class ReleaseNotes(unittest.TestCase):
    def test_changes_of_the_tagged_version_only(self):
        text = r.notes("v1.7.0", LOG)
        self.assertIn("- Roofs.", text)
        self.assertNotIn("- Walls.", text)

    def test_highlights_stand_for_the_whole_list(self):
        log = "## 1.8.0 (2027-02-01)\n\n### Highlights\n\n- Short.\n\n### New\n\n- Long.\n\n" + LOG
        text = r.notes("v1.8.0", log)
        self.assertIn("## What is new\n- Short.\n\n## Full list\n[All changes", text)
        self.assertIn("/blob/v1.8.0/CHANGELOG.md)", text)
        self.assertNotIn("- Long.", text)
        self.assertNotIn("All changes", r.notes("v1.7.0", log))

    def test_every_packaged_file_is_named(self):
        self.assertEqual(sorted(end for end, _ in r.ROWS), sorted(release_ready.REQUIRED_FILES))
        flow = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        for end in ["windows-x64.zip", "linux-x64.tar.gz", "linux-arm64-beta.tar.gz"]:
            self.assertIn(f"$name-{end}", flow)
        text = r.notes("v2.1.3", LOG)
        for end, _ in r.ROWS:
            self.assertIn(f"`{r.asset_name('v2.1.3', end)}`", text)

    def test_names_are_those_of_a_real_release(self):
        assets = [r.asset_name("v2.1.3", end) for end, _ in r.ROWS]
        self.assertIn("OpenConstructionDesign-2.1.3-windows-x64-setup.exe", assets)
        self.assertIn("OpenConstructionDesign-v2.1.3-windows-x64.zip", assets)
        r.notes("v2.1.3", LOG, assets)

    def test_the_appimage_and_the_start_without_fuse_are_named(self):
        # the page is written before the builds, so the line stands whether or not the file arrives
        text = r.files_table("v2.1.5")
        for part in (".AppImage", "--appimage-extract-and-run", "-appimage-runtime-sources.tar.gz"):
            self.assertIn(part, text)

    def test_a_missing_file_is_an_error(self):
        assets = [r.asset_name("v2.1.3", end) for end, _ in r.ROWS if end != "-setup.exe"]
        with self.assertRaisesRegex(SystemExit, "setup.exe"):
            r.notes("v2.1.3", LOG, assets)

    def test_the_installer_and_the_disk_images_come_first(self):
        table = r.files_table("v2.1.3")
        order = [table.index(x) for x in ("-setup.exe`", "-windows-x64.zip`", "-arm64-beta.dmg`", "-arm64-beta.tar.gz`")]
        self.assertEqual(order, sorted(order))
        self.assertNotIn("No installation and", table)

    def test_warning_help_is_there(self):
        text = r.notes("v1.6.1", LOG)
        for part in ["Run anyway", "com.apple.quarantine", "SHA-256", "glibc 2.35", "leave the protection"]:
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
