# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""tools/web/wasm-lints/check.py: a new call that stops the browser editor is an error, a known one is not."""
import pathlib
import subprocess
import sys
import unittest

CHECK = pathlib.Path(__file__).parent / "web" / "wasm-lints" / "check.py"
KNOWN = "crates/model/src/lib.rs:272:9: warning: use of a disallowed method `std::process::id`"
NEW = "crates/app/src/shell/recover_win.rs:304:31: warning: use of a disallowed method `std::process::id`"
END = "    Finished `dev` profile [unoptimized] target(s) in 1m 02s"


def run(*lines):
    r = subprocess.run([sys.executable, str(CHECK)], input="\n".join(lines), capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr


class Lint(unittest.TestCase):
    def test_known_calls_pass(self):
        self.assertEqual(run(KNOWN, KNOWN, END)[0], 0)

    def test_a_new_call_is_named(self):
        code, say = run(KNOWN, NEW, END)
        self.assertEqual(code, 1)
        self.assertIn("recover_win.rs: 1 x std::process::id, 0 known", say)

    def test_a_broken_build_or_a_lint_that_did_not_run_is_no_pass(self):
        self.assertEqual(run("crates/app/src/web.rs:1:1: error[E0425]: cannot find value", END)[0], 1)
        self.assertEqual(run(END)[0], 1)
        self.assertEqual(run("error: the clippy component is not installed")[0], 1)


if __name__ == "__main__":
    unittest.main()
