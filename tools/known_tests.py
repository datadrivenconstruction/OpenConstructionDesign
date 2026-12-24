# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Run cargo tests and decide red or green with the lists tests/unfinished.txt and tests/timing.txt.

  python tools/known_tests.py run <crate> [--out DIR] -- <cargo test arguments>

Runs `cargo test -p <crate> --no-fail-fast <arguments>`; the environment variable CI_TIER
(fast, generator, heavy, all) selects the tests as tools/ci_tiers.py says. A failed test that is listed is printed
and written to the job summary but does not fail the job. Every other failure, a compile error or
a crashed test binary fails it, and so does a test of unfinished.txt that passes. With --out the
results are also appended to failures.txt, unfinished_failed.txt, timing_failed.txt and
build_errors.txt in DIR. Do not pass -q: libtest then names no passed test and the last check
cannot work (the run says so).
"""
import os
import re
import subprocess
import sys
import time

import ci_tiers

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
UNFINISHED = os.path.join(ROOT, "tests", "unfinished.txt")
TIMING = os.path.join(ROOT, "tests", "timing.txt")

ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
PASSED = re.compile(r"test (.+?)(?: - should panic)? \.\.\. ok")
RESULT = re.compile(r"test result: (ok|FAILED)\. (\d+) passed; (\d+) failed;")
RED_TARGET = re.compile(r"error: (?:doc)?test failed, to rerun pass")
CARGO_ERROR = re.compile(r"error(\[E\d+\])?: ")


def load(path):
    """{crate: set of test names}; a line is `<crate> <full test name>`, `#` starts a comment."""
    out = {}
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            entry = line.strip()
            if not entry or entry.startswith("#"):
                continue
            parts = entry.split(None, 1)
            if len(parts) != 2 or parts[1] in out.get(parts[0], ()):
                raise ValueError(f"{path}:{n}: malformed or repeated entry: {entry}")
            out.setdefault(parts[0], set()).add(parts[1])
    return out


def classify(crate, failed, passed, unfinished, timing):
    """(blocking_failures, unfinished_failed, timing_failed, stale_entries), each sorted."""
    u, t = unfinished.get(crate, set()), timing.get(crate, set())
    return (sorted(failed - u - t), sorted(failed & u), sorted((failed & t) - u),
            sorted((passed & u) - failed))


class Outcome:
    """What one or more `cargo test` runs said."""

    def __init__(self):
        self.failed, self.passed, self.problems, self.unnamed = set(), set(), [], 0

    def add(self, lines, rc):
        """Read the output of one run. Anything that ended red without a complete list of failed
        tests (compile error, crash, unreadable output) becomes a problem, so it stays red."""
        names, started, errors, passed = None, False, [], set()
        red_targets = red_results = npassed = 0
        for line in lines:
            line = ANSI.sub("", line).rstrip()
            if re.fullmatch(r"running \d+ tests?", line):
                started = True
            elif line == "failures:":
                names = []  # the second such block of a binary holds the names
            elif m := RESULT.match(line):
                npassed += int(m[2])
                if m[1] == "FAILED":
                    red_results += 1
                    if len(names or []) != int(m[3]):
                        self.problems.append(f"{m[3]} tests failed but {len(names or [])} are named")
                    self.failed.update(names or [])
                names = None
            elif RED_TARGET.match(line):
                red_targets += 1
            elif names is not None:
                if line.startswith("    "):
                    names.append(line[4:])
            elif m := PASSED.fullmatch(line):
                passed.add(m[1])
            elif not started and CARGO_ERROR.match(line):
                errors.append(line)
        self.passed |= passed
        if not passed:
            self.unnamed += npassed
        if rc and not red_targets:
            self.problems.append(f"cargo failed and no test result explains it (exit code {rc})")
            self.problems += errors[:20]
        elif red_targets != red_results:
            self.problems.append(f"{red_targets} test targets failed but {red_results} reported "
                                 "their failed tests (crash?)")

    def run(self, cmd):
        """Run one command with its output shown as it comes."""
        print("+ " + " ".join(cmd), flush=True)
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        lines = []
        for raw in p.stdout:
            sys.stdout.buffer.write(raw)
            sys.stdout.buffer.flush()
            lines.append(raw.decode("utf-8", "replace"))
        self.add(lines, p.wait())


def report(crate, o, unfinished, timing, out=None):
    """Print the verdict of one crate, write the job summary, return the exit code."""
    blocking, unfin, slow, stale = classify(crate, o.failed, o.passed, unfinished, timing)
    problems = [f"{crate}: {p}" for p in o.problems]
    problems += [f"{crate} {t} now passes, remove it from tests/unfinished.txt" for t in stale]
    sections = [
        ("Unfinished features (tests/unfinished.txt): reported, not blocking", unfin),
        ("Timing measurements (tests/timing.txt): reported, not blocking", slow),
        ("Failed tests", blocking),
        ("Problems", problems),
    ]
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="replace")
    print(f"\n==== test verdict for {crate} ====")
    for title, rows in sections:
        if rows:
            print(f"{title}: {len(rows)}")
            print("".join(f"    {r}\n" for r in rows), end="")
    if o.unnamed and unfinished.get(crate):
        print(f"{o.unnamed} tests passed without a name (-q): tests that now pass are not detected")
    red = bool(blocking or problems)
    print(f"verdict: {'FAILED' if red else 'ok'}", flush=True)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary and any(rows for _, rows in sections):
        with open(summary, "a", encoding="utf-8") as f:
            f.write(f"### {crate}: {'failed' if red else 'ok'}\n\n")
            for title, rows in sections:
                if rows:
                    f.write(f"{title}: {len(rows)}\n\n```\n" + "\n".join(rows) + "\n```\n\n")
    if out:
        for name, rows in (("failures", blocking), ("unfinished_failed", unfin),
                           ("timing_failed", slow), ("build_errors", problems)):
            with open(os.path.join(out, name + ".txt"), "a", encoding="utf-8", newline="\n") as f:
                f.writelines(r + "\n" for r in rows)
    return 1 if red else 0


def probe_h01():
    """The revise tower tests and H01, each alone and then the towers together (probe branch only)."""
    base = ["cargo", "test", "-p", "ddc-app", "--locked", "--no-fail-fast", "--test"]
    towers = ["a_fortieth_floor_tower_gets_a_forty_first_in_place_and_undoes",
              "a_tower_grows_from_40_to_41_to_64_storeys_with_two_stairs_per_storey"]
    h01 = "e2e_ai_h01_tower::h01_tower_through_the_tools_meets_every_oracle"
    runs = [(f"{mode} {n} floors", mode, "e2e_ai_project", ["--exact", towers[0]])
            for mode, n in (("debug", 10), ("debug", 20), ("debug", 40), ("release", 10), ("release", 20), ("release", 40))]
    for label, mode, target, rest in runs:
        began = time.time()
        os.environ["PROBE_FLOORS"] = label.split()[1]
        cmd = base[:2] + (["--release"] if mode == "release" else []) + base[2:]
        p = subprocess.Popen(cmd + [target, "--", "--nocapture", *rest], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        with open("check.log", "ab") as log:
            log.write(f"PROBE start '{label}'\n".encode())
            for raw in iter(p.stdout.readline, b""):
                for out in (sys.stdout.buffer, log):
                    out.write(raw)
                    out.flush()
            p.wait()
            log.write(f"PROBE run '{label}' exit {p.returncode} after {time.time() - began:.0f} s\n".encode())
    return 1


def main(argv):
    if argv[1:3] == ["run", "ddc-app"]:
        return probe_h01()
    head = argv[1:argv.index("--")] if "--" in argv else []
    if len(head) not in (2, 4) or head[0] != "run" or (len(head) == 4 and head[2] != "--out"):
        sys.exit(__doc__)
    crate, out = head[1], head[3] if len(head) == 4 else None
    unfinished, timing = load(UNFINISHED), load(TIMING)
    tier = os.environ.get("CI_TIER", "all")  # see tools/ci_tiers.py
    if not ci_tiers.runs_crate(crate, tier):
        print(f"{crate}: no tests in tier {tier}")
        return 0
    cut = ci_tiers.skips(crate, tier) or ci_tiers.filters(crate, tier)
    o = Outcome()
    o.run(["cargo", "test", "-p", crate, "--no-fail-fast", *argv[argv.index("--") + 1:], *(["--", *cut] if cut else [])])
    return report(crate, o, unfinished, timing, out)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
