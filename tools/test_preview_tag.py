# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/preview_tag.py: python tools/test_preview_tag.py"""
import unittest
from datetime import datetime, timezone
from zoneinfo import ZoneInfo

import preview_tag as p

BERLIN = ZoneInfo("Europe/Berlin")


def at(h, m, s=0, month=12):
    return datetime(2026, month, 2, h, m, s, tzinfo=BERLIN)


NIGHT = at(23, 0)


class PreviewTag(unittest.TestCase):
    def test_next_is_one_after_highest(self):
        tags = ["v1.4.1", "v1.5.0-preview.1", "v1.5.0-preview.9", "v1.5.0-preview.10"]
        self.assertEqual(p.next_tag("1.5.0", tags), "v1.5.0-preview.11")

    def test_first_number(self):
        self.assertEqual(p.next_tag("1.5.0", ["v1.4.1", "v1.6.0-preview.3"]), "v1.5.0-preview.1")

    def test_web_and_other_tags_ignored(self):
        self.assertEqual(p.next_tag("1.5.0", ["v1.5.0-preview.2-web.1", "v1.5.0-web.4"]), "v1.5.0-preview.1")

    def test_skip_when_commit_has_preview(self):
        tag, skip = p.decide("1.5.0", ["v1.5.0-preview.1"], ["v1.5.0-preview.1"], NIGHT)
        self.assertTrue(skip)
        self.assertEqual(tag, "v1.5.0-preview.2")

    def test_release_tag_on_commit_is_not_a_preview(self):
        self.assertEqual(p.decide("1.5.0", ["v1.4.1"], ["v1.4.1"], NIGHT)[1], "")

    def test_make_when_clean(self):
        self.assertEqual(p.decide("1.5.0", ["v1.5.0-preview.1"], [], NIGHT), ("v1.5.0-preview.2", ""))

    def test_window_inside(self):
        for t in (at(16, 25), at(16, 25, 59), at(23, 59), at(0, 0), at(3, 0), at(7, 35), at(7, 35, 59)):
            self.assertTrue(p.in_window(t), t)

    def test_window_outside(self):
        for t in (at(7, 36), at(12, 0), at(16, 24), at(16, 24, 59)):
            self.assertFalse(p.in_window(t), t)

    def test_window_uses_berlin_time_not_utc(self):
        # 15:30 UTC is 16:30 Berlin in winter (inside); 14:30 UTC is 15:30 Berlin (outside)
        self.assertTrue(p.in_window(datetime(2026, 12, 2, 15, 30, tzinfo=timezone.utc)))
        self.assertFalse(p.in_window(datetime(2026, 12, 2, 14, 30, tzinfo=timezone.utc)))
        # summer: 14:30 UTC is 16:30 CEST (inside)
        self.assertTrue(p.in_window(datetime(2026, 7, 2, 14, 30, tzinfo=timezone.utc)))

    def test_decide_skips_outside_window(self):
        tag, skip = p.decide("1.5.0", [], [], at(12, 0))
        self.assertEqual(tag, "v1.5.0-preview.1")
        self.assertIn("window", skip)

    def test_decide_makes_inside_window_boundaries(self):
        self.assertEqual(p.decide("1.5.0", [], [], at(16, 25))[1], "")
        self.assertEqual(p.decide("1.5.0", [], [], at(7, 35))[1], "")

    def test_stable_is_base_first_then_next_patch(self):
        self.assertEqual(p.next_stable("1.5.0", ["v1.4.1", "v1.5.0-preview.3"]), "v1.5.0")
        self.assertEqual(p.next_stable("1.5.0", ["v1.4.1", "v1.5.0", "v1.5.1", "v1.5.0-preview.3"]), "v1.5.2")

    def test_stable_respects_window_and_existing_tag(self):
        self.assertEqual(p.decide_stable("1.5.0", [], [], at(12, 0))[1], "outside the publish window 16:25-07:35 Europe/Berlin")
        self.assertEqual(p.decide_stable("1.5.0", ["v1.5.0"], ["v1.5.0"], NIGHT)[1], "commit already has a stable tag")
        self.assertEqual(p.decide_stable("1.5.0", ["v1.5.0"], ["v1.5.0-preview.2"], NIGHT), ("v1.5.1", ""))


if __name__ == "__main__":
    unittest.main()
