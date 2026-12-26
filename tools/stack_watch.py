#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Runs a command; if it is still running after SECONDS, prints once the stacks of all threads of the
processes under it. Nothing else: the command is not stopped and its exit code is kept. Linux only.

  python tools/stack_watch.py SECONDS -- command...
"""
import os
import shutil
import subprocess
import sys


def descendants(root):
    kids = {}
    for d in os.listdir("/proc"):
        if d.isdigit():
            try:
                with open(f"/proc/{d}/stat", encoding="utf-8", errors="replace") as f:
                    parent = int(f.read().rsplit(")", 1)[1].split()[1])
            except OSError:
                continue
            kids.setdefault(parent, []).append(int(d))
    out, todo = [], [root]
    while todo:
        for k in kids.get(todo.pop(), []):
            out.append(k)
            todo.append(k)
    return out


def stacks(root):
    # the deadline is inside sudo: this user cannot kill what root runs, and a test is stopped while gdb is on it
    root_run = ["sudo", "-n", "timeout", "-k", "5"]
    if not shutil.which("gdb"):
        subprocess.run([*root_run, "180", "apt-get", "install", "-y", "--no-install-recommends", "gdb"])
    for pid in [root, *descendants(root)]:
        print(f"--- stack_watch: threads of process {pid}", flush=True)
        # the frames name the test function; libtest's thread name is cut at 15 characters
        try:
            subprocess.run([*root_run, "60", "gdb", "-p", str(pid), "-batch", "-ex", "set pagination off",
                            "-ex", "thread apply all bt 40"])
        except (OSError, subprocess.SubprocessError) as e:
            print(f"stack_watch: no stacks of {pid}: {e}", flush=True)


def main(argv):
    if len(argv) < 3 or argv[1] != "--":
        sys.exit(__doc__)
    child = subprocess.Popen(argv[2:])
    try:
        rc = child.wait(timeout=float(argv[0]))
    except subprocess.TimeoutExpired:
        print(f"stack_watch: still running after {argv[0]} s", flush=True)
        try:
            stacks(child.pid)
        except (OSError, subprocess.SubprocessError) as e:
            print(f"stack_watch: no stacks: {e}", flush=True)
        rc = child.wait()
    return rc if rc >= 0 else 128 - rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
