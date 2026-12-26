# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""tools/stack_watch.py: the command's exit code is kept, before and past the deadline."""
import sys
import unittest
from unittest import mock

import stack_watch


def child(seconds, code):
    return ["--", sys.executable, "-c", f"import sys,time; time.sleep({seconds}); sys.exit({code})"]


class StackWatch(unittest.TestCase):
    def test_in_time_nothing_is_printed(self):
        with mock.patch.object(stack_watch, "stacks") as stacks:
            self.assertEqual(stack_watch.main(["60", *child(0, 7)]), 7)
        stacks.assert_not_called()

    def test_past_the_deadline_the_code_is_kept(self):
        with mock.patch.object(stack_watch, "stacks") as stacks:
            self.assertEqual(stack_watch.main(["0.2", *child(1, 5)]), 5)
        stacks.assert_called_once()

    def test_a_failed_stack_dump_changes_nothing(self):
        with mock.patch.object(stack_watch, "stacks", side_effect=OSError("no /proc")):
            self.assertEqual(stack_watch.main(["0.2", *child(1, 3)]), 3)

    def test_one_process_without_stacks_does_not_hide_the_next(self):
        with mock.patch.object(stack_watch, "descendants", return_value=[11, 12]), \
                mock.patch.object(stack_watch.shutil, "which", return_value="gdb"), \
                mock.patch.object(stack_watch.subprocess, "run", side_effect=OSError("refused")) as run:
            stack_watch.stacks(1)
        self.assertEqual(run.call_count, 3)  # the command itself and both under it


if __name__ == "__main__":
    unittest.main()
