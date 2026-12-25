#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Runs the lints and tool tests of the job `names` of ci.yml, all of them, and ends 1 when one is red.

  python tools/repo_checks.py [--skip name_lint.py ...]

ci.yml leaves out pushes that change only text, but these checks read text too (README, CHANGELOG):
.github/workflows/readme-paths.yml runs them on every push to main, and a push script before the push.
"""
import os
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def commands(ci_yml):
    """The scripts of the job `names`, as [script, argument ...]."""
    job = re.search(r"^  names:\n(.*?)(?=^  \S|\Z)", ci_yml, re.M | re.S)
    found = [m.split() for m in re.findall(r"^      - run: python (tools/\S+\.py.*)$", job[1], re.M)] if job else []
    if not found:
        raise SystemExit("repo checks: no check found in the job `names` of ci.yml")
    return found


def run(cmd):
    start = time.time()
    env = {**os.environ, "PYTHONUTF8": "1"}
    p = subprocess.run([sys.executable, *cmd], cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    return p.returncode, time.time() - start, p.stdout.decode("utf-8", "replace")


def main(argv):
    skip = set(argv[1:]) if argv[:1] == ["--skip"] else set()
    if argv and not skip:
        raise SystemExit(__doc__)
    with open(os.path.join(ROOT, ".github", "workflows", "ci.yml"), encoding="utf-8") as f:
        cmds = [c for c in commands(f.read()) if os.path.basename(c[0]) not in skip]
    red = []
    with ThreadPoolExecutor(4) as pool:
        for cmd, (code, secs, out) in zip(cmds, pool.map(run, cmds)):
            print(f"{'ok ' if code == 0 else 'RED'} {secs:5.1f} s  {' '.join(cmd)}", flush=True)
            if code:
                red.append(cmd[0])
                print("\n".join(out.splitlines()[-25:]), flush=True)
    if red:
        raise SystemExit("repo checks red: " + ", ".join(red))
    print(f"repo checks: {len(cmds)} green")


if __name__ == "__main__":
    main(sys.argv[1:])
