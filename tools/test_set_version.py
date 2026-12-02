# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/set_version.py: python tools/test_set_version.py"""
import os
import unittest

import set_version as s

TOML = '[workspace]\nmembers = ["a"]\n\n[workspace.package]\nversion = "1.4.1"\nedition = "2021"\n\n[workspace.dependencies]\nx = { version = "1" }\n'


class SetVersion(unittest.TestCase):
    def test_preview_tag(self):
        out = s.apply(TOML, "v1.6.0-preview.1")
        self.assertIn('[workspace.package]\nversion = "1.6.0-preview.1"\nedition', out)

    def test_dependencies_untouched(self):
        self.assertIn('x = { version = "1" }', s.apply(TOML, "v2.0.0"))

    def test_plain_tag(self):
        self.assertEqual(s.version_of("v1.5.0"), "1.5.0")

    def test_bad_tag(self):
        with self.assertRaises(ValueError):
            s.version_of("nightly")

    def test_repo_cargo_toml_accepts_it(self):
        src = open(os.path.join(os.path.dirname(__file__), "..", "Cargo.toml"), encoding="utf-8").read()
        self.assertIn('version = "9.8.7"', s.apply(src, "v9.8.7"))


if __name__ == "__main__":
    unittest.main()
