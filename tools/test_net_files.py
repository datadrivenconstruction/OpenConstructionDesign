# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/net_files.py, without the network: python tools/test_net_files.py"""
import contextlib
import hashlib
import io
import os
import re
import tempfile
import unittest
import urllib.error
from unittest import mock

import fetch_ifc4x3_schema
import net_files as nf

DATA, URL = b"the file", "https://example.org/a"
SHA = hashlib.sha256(DATA).hexdigest()


def http(code):
    return urllib.error.HTTPError(URL, code, "x", {}, None)


class NetFiles(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir, self.asked, self.slept = tmp.name, 0, []
        for p in (mock.patch.object(nf, "listed", return_value=[("tests", SHA, URL)]),
                  mock.patch.dict(os.environ, {"DDC_NET_CACHE": self.dir}), contextlib.redirect_stderr(io.StringIO()),
                  contextlib.redirect_stdout(io.StringIO())):
            p.__enter__()
            self.addCleanup(p.__exit__, None, None, None)

    def how(self, *answers):
        answers = list(answers)

        def read(_):
            self.asked += 1
            a = answers.pop(0)
            if isinstance(a, Exception):
                raise a
            return a
        return {"read": read, "sleep": self.slept.append}

    def test_a_server_that_is_down_is_asked_again(self):
        self.assertEqual(nf.download(URL, SHA, **self.how(http(503), TimeoutError(), DATA)), DATA)
        self.assertEqual(self.slept, [5, 20])

    def test_a_server_that_stays_down_is_red(self):
        with self.assertRaisesRegex(nf.Failed, "cannot fetch"):
            nf.download(URL, SHA, **self.how(*[http(503)] * 4))
        self.assertEqual(self.asked, 4)

    def test_a_missing_or_a_different_file_is_red_at_once(self):
        for answer, why in ((http(404), "cannot fetch"), (b"other", "does not match")):
            self.asked = 0
            with self.assertRaisesRegex(nf.Failed, why):
                nf.download(URL, SHA, **self.how(answer))
            self.assertEqual((self.asked, self.slept), (1, []))

    def test_the_cache_serves_only_the_right_file(self):
        dest = os.path.join(self.dir, "out")
        nf.fill(self.dir, ["tests"], **self.how(DATA))
        nf.get(URL, dest, **self.how())
        with open(os.path.join(self.dir, SHA), "wb") as f:
            f.write(b"damaged")
        nf.get(URL, dest, **self.how(DATA))
        self.assertEqual(self.asked, 2)
        with open(dest, "rb") as f:
            self.assertEqual(f.read(), DATA)

    def test_one_missing_file_does_not_keep_the_others_away(self):
        rows = [("tests", "0" * 64, "https://down.example/a"), ("tests", "1" * 64, "https://down.example/b"), ("tests", SHA, URL)]
        with mock.patch.object(nf, "listed", return_value=rows):
            with self.assertRaisesRegex(nf.Failed, "(?s)cannot fetch https://down.example/a.*not asked.*/b"):
                nf.fill(self.dir, ["tests"], **self.how(http(503), DATA, *[http(503)] * 4))
        self.assertEqual((self.asked, nf.cached(self.dir, SHA)), (6, DATA))

    def test_a_server_that_comes_back_fills_everything(self):
        nf.fill(self.dir, ["tests"], **self.how(http(503), TimeoutError(), DATA))
        self.assertEqual((self.slept, nf.cached(self.dir, SHA)), ([5], DATA))

    def test_an_unlisted_url_is_refused(self):
        with self.assertRaisesRegex(nf.Failed, "not listed"):
            nf.get(URL + "b", os.path.join(self.dir, "out"), **self.how())

    def test_an_unlisted_url_with_its_checksum_is_checked_the_same(self):
        dest = os.path.join(self.dir, "out")
        with self.assertRaisesRegex(nf.Failed, "does not match"):
            nf.get(URL + "b", dest, SHA, **self.how(b"other"))
        self.assertFalse(os.path.exists(dest))
        nf.get(URL + "b", dest, SHA, **self.how(DATA))


class List(unittest.TestCase):
    def test_every_entry_is_pinned_and_known_to_its_user(self):
        rows = nf.listed()
        self.assertEqual(len({u for _, _, u in rows}), len(rows))
        for group, sha, url in rows:
            self.assertIn(group, ("tests", "tools", "large"))
            self.assertRegex(sha, r"^[0-9a-f]{64}$")
            self.assertTrue(url.startswith("https://"))
        self.assertIn((fetch_ifc4x3_schema.SHA256, fetch_ifc4x3_schema.URL), [r[1:] for r in rows])

    def test_the_wasm_tool_of_the_lock_file_is_listed(self):
        with open(os.path.join(os.path.dirname(nf.LIST), "..", "Cargo.lock"), encoding="utf-8") as f:
            v = re.search(r'name = "wasm-bindgen"\nversion = "([^"]+)"', f.read())[1]
        self.assertTrue(any(f"/wasm-bindgen-{v}-x86_64" in u for _, _, u in nf.listed()), v)


if __name__ == "__main__":
    unittest.main()
