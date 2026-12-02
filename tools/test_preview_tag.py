# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/preview_tag.py: python tools/test_preview_tag.py"""
import unittest

import preview_tag as p


class PreviewTag(unittest.TestCase):
    def test_next_is_one_after_highest(self):
        tags = ["v1.4.1", "v1.5.0-preview.1", "v1.5.0-preview.9", "v1.5.0-preview.10"]
        self.assertEqual(p.next_tag("1.5.0", tags), "v1.5.0-preview.11")

    def test_first_number(self):
        self.assertEqual(p.next_tag("1.5.0", ["v1.4.1", "v1.6.0-preview.3"]), "v1.5.0-preview.1")

    def test_web_and_other_tags_ignored(self):
        self.assertEqual(p.next_tag("1.5.0", ["v1.5.0-preview.2-web.1", "v1.5.0-web.4"]), "v1.5.0-preview.1")

    def test_skip_when_commit_has_preview(self):
        tag, skip = p.decide("1.5.0", ["v1.5.0-preview.1"], ["v1.5.0-preview.1"])
        self.assertTrue(skip)
        self.assertEqual(tag, "v1.5.0-preview.2")

    def test_release_tag_on_commit_is_not_a_preview(self):
        self.assertEqual(p.decide("1.5.0", ["v1.4.1"], ["v1.4.1"])[1], "")

    def test_make_when_clean(self):
        self.assertEqual(p.decide("1.5.0", ["v1.5.0-preview.1"], []), ("v1.5.0-preview.2", ""))


if __name__ == "__main__":
    unittest.main()
