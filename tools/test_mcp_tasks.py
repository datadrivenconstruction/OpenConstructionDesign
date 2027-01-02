# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/mcp_tasks.py, with no `ddc`: python tools/test_mcp_tasks.py"""
import contextlib
import io
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import mcp_tasks as tasks

REAL_POPEN = subprocess.Popen
SILENT = "import time; time.sleep(60)"
# listens and writes a token, but answers no request
DEAF = """
import socket, sys
a = sys.argv
s = socket.create_server(("127.0.0.1", int(a[a.index("--port") + 1])))
open(a[a.index("--token-file") + 1], "w").write("t" * 43)
while True:
    s.accept()[0].close()
"""


class Case(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = pathlib.Path(tmp.name).resolve()
        env = {k: v for k, v in os.environ.items() if k != "DDC_MCP_TOKEN"}
        patch = mock.patch.dict(os.environ, env, clear=True)
        patch.start()
        self.addCleanup(patch.stop)

    def main(self, *args):
        """Runs main() with a stand-in for `ddc new`; gives the exit value."""
        out = io.StringIO()
        with mock.patch.object(sys, "argv", ["mcp_tasks.py", "--ddc", sys.executable, *args]), \
                mock.patch.object(tasks.subprocess, "run") as run, \
                contextlib.redirect_stdout(out), self.assertRaises(SystemExit) as e:
            tasks.main()
        self.ran, self.said = run.called, out.getvalue()
        return e.exception.code


class Folder(Case):
    def keep(self):
        f = self.dir / "house.ddc"
        f.write_text("mine")
        return f

    def test_a_folder_with_foreign_files_is_refused_and_kept(self):
        f = self.keep()
        code = self.main("--work", str(self.dir))
        self.assertIn("nothing was changed", str(code))
        self.assertFalse(self.ran)
        self.assertEqual(f.read_text(), "mine")

    def test_the_current_folder_is_refused_and_kept(self):
        f, back = self.keep(), os.getcwd()
        os.chdir(self.dir)
        try:
            code = self.main("--work", ".")
        finally:
            os.chdir(back)
        self.assertIn("nothing was changed", str(code))
        self.assertEqual(f.read_text(), "mine")

    def test_a_foreign_marker_name_does_not_open_a_folder(self):
        f = self.keep()
        (self.dir / tasks.MARKER).write_text("something else")
        with self.assertRaises(SystemExit):
            tasks.work_folder(str(self.dir))
        self.assertEqual(f.read_text(), "mine")

    def test_a_file_is_refused_and_kept(self):
        f = self.keep()
        with self.assertRaises(SystemExit):
            tasks.work_folder(str(f))
        self.assertEqual(f.read_text(), "mine")

    def test_the_folder_of_an_earlier_run_is_replaced(self):
        work = tasks.work_folder(str(self.dir / "a" / "b"))
        (work / "old.ddc").write_text("old")
        self.assertEqual(tasks.work_folder(str(work)), work)
        self.assertEqual([p.name for p in work.iterdir()], [tasks.MARKER])

    def test_an_empty_folder_is_used_but_never_removed_later(self):
        own = self.dir / "own"
        own.mkdir()
        self.assertEqual(tasks.work_folder(str(own)), own)
        (own / "house.ddc").write_text("result")
        with self.assertRaises(SystemExit):
            tasks.work_folder(str(own))
        self.assertTrue((own / "house.ddc").exists())

    def test_without_work_every_run_has_a_new_folder(self):
        with mock.patch.object(tempfile, "tempdir", str(self.dir)):
            a, b = tasks.work_folder(None), tasks.work_folder(None)
        self.assertNotEqual(a, b)
        self.assertEqual({a.parent, b.parent}, {self.dir})


class Token(Case):
    def test_a_set_token_is_refused_before_anything_starts(self):
        work = self.dir / "work"
        with mock.patch.dict(os.environ, {"DDC_MCP_TOKEN": "t" * 32}), mock.patch.object(tasks, "Server") as server:
            code = self.main("--work", str(work))
        self.assertIn("DDC_MCP_TOKEN", str(code))
        self.assertFalse(self.ran or server.called or work.exists())


class Stop(Case):
    def start(self, program):
        """Starts a Server whose `ddc` is `program`; gives the process it left."""
        made = []

        def popen(cmd, **kw):
            made.append(REAL_POPEN([sys.executable, "-c", program, *cmd[1:]], **kw))
            self.addCleanup(made[0].stdin.close)
            self.addCleanup(made[0].wait)
            self.addCleanup(made[0].kill)
            return made[0]

        with mock.patch.object(tasks.subprocess, "Popen", popen):
            try:
                tasks.Server("ddc", self.dir, self.dir / "in.ddc", self.dir / "out.ddc")
            finally:
                self.proc = made[0]

    def stopped(self):
        self.assertIsNotNone(self.proc.poll(), "the server process still runs")
        self.assertFalse((self.dir / "token.txt").exists())

    def test_a_server_that_never_listens_is_stopped(self):
        with mock.patch.object(tasks, "START_WAIT", 1), self.assertRaisesRegex(RuntimeError, "did not start"):
            self.start(SILENT)
        self.stopped()

    def test_a_server_that_answers_nothing_is_stopped(self):
        with self.assertRaises(OSError):
            self.start(DEAF)
        self.stopped()

    def test_an_interrupted_start_stops_the_server(self):
        with mock.patch.object(tasks.time, "sleep", side_effect=KeyboardInterrupt), self.assertRaises(KeyboardInterrupt):
            self.start(SILENT)
        self.stopped()

    def test_a_server_that_does_not_end_is_stopped(self):
        with mock.patch.object(tasks.Server, "connect"):
            made = REAL_POPEN([sys.executable, "-c", SILENT], stdin=subprocess.PIPE)
            self.addCleanup(made.wait)
            self.addCleanup(made.kill)
            with mock.patch.object(tasks.subprocess, "Popen", return_value=made):
                server = tasks.Server("ddc", self.dir, self.dir / "in.ddc", self.dir / "out.ddc")
        with mock.patch.object(tasks, "STOP_WAIT", 1), self.assertRaises(subprocess.TimeoutExpired):
            server.close()
        self.assertIsNotNone(made.poll())

    def test_a_failed_call_stops_the_server_of_every_task(self):
        servers = []

        def server(*_):
            servers.append(mock.Mock(**{"tool.side_effect": RuntimeError("refused")}))
            return servers[-1]

        with mock.patch.object(tasks, "Server", server):
            code = self.main("--work", str(self.dir / "work"))
        self.assertEqual(code, 1)
        self.assertEqual(len(servers), len(tasks.TASKS))
        for s in servers:
            s.stop.assert_called_once()
        self.assertEqual(self.said.count("FAIL"), len(tasks.TASKS))


if __name__ == "__main__":
    unittest.main()
