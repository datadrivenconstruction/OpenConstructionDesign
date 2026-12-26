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


def main(argv):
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
    # probe, not for merge: plan sheets, edit times on 1,200 walls, tests without their repair
    if crate == "ddc-geom":
        import hashlib
        import json
        import shutil
        env = dict(os.environ, CARGO_TARGET_DIR=os.path.join(ROOT, "target"))
        env.pop("RUSTC_WRAPPER", None)
        up = os.path.dirname(ROOT)
        sides = {"after": ROOT}
        for name, ref in (("before", "0ef721dc979d47b1e52568cffa3aa0cd432cf127"), ("early", "HEAD"),
                          ("unrepaired", "3d1066a210a2477d714d12d8a4aa7c016de1ef5c")):
            sides[name] = os.path.join(up, "side_" + name)
            subprocess.run(["git", "worktree", "add", "--detach", sides[name], ref], cwd=ROOT, check=True)
        for p in ("crates/io/tests/golden_sheets.rs", "crates/model/tests/cross_time.rs"):
            shutil.copyfile(os.path.join(ROOT, p), os.path.join(sides["before"], p))
        walls = os.path.join(sides["early"], "crates/model/src/walls.rs")
        with open(walls, encoding="utf-8") as a:
            text = a.read()
        mark = "    let found: Vec<(i64, [f64; 4])> = pieces\n"
        assert text.count(mark) == 1
        with open(walls, "w", encoding="utf-8") as a:
            a.write(text.replace(mark, "    if keep.len() > NEAR_LIMIT && keep.len() * 2 > pieces.len() {\n        return Ok(None);\n    }\n" + mark))
        seen = {}

        def build(name, what, *args):
            """Compiles the side's own sources and keeps its program apart: the sides share one
            target folder, where cargo takes the program of one side for that of another."""
            for top, _, files in os.walk(os.path.join(sides[name], "crates")):
                for f in files:
                    os.utime(os.path.join(top, f))
            r = subprocess.run(["cargo", "test", "--locked", "--no-run", "--message-format=json", *args], cwd=sides[name], env=env,
                               stdout=subprocess.PIPE, text=True)
            exes, own = [], False
            for line in r.stdout.splitlines():
                m = json.loads(line) if line.startswith("{") else {}
                if m.get("reason") == "compiler-artifact":
                    if m["target"]["name"].replace("-", "_") == "ddc_model" and not m["fresh"] and m["target"]["src_path"].startswith(sides[name] + os.sep):
                        own = True
                    if m.get("executable") and m["profile"]["test"]:
                        exes.append(m["executable"])
            assert r.returncode == 0 and len(exes) == 1 and own, (name, what, r.returncode, exes, own)
            to = os.path.join(up, f"{what}_{name}")
            shutil.copy2(exes[0], to)
            with open(to, "rb") as a:
                h = hashlib.sha256(a.read()).hexdigest()[:16]
            assert h not in seen, (name, what, h, seen[h])
            seen[h] = (name, what)
            print("== built", name, what, h, flush=True)

        def side(name, what, crate_dir, *args):
            print("== side", name, what, flush=True)
            subprocess.run([os.path.join(up, f"{what}_{name}"), *args], cwd=os.path.join(sides[name], crate_dir), env=env,
                           stderr=subprocess.STDOUT)

        for name in ("before", "after"):
            build(name, "sheets", "--release", "-p", "ddc-io", "--test", "golden_sheets")
            side(name, "sheets", "crates/io", "--nocapture", "--test-threads=1", "matches_its_fingerprints")
        for name in ("before", "after", "early"):
            build(name, "time", "--release", "-p", "ddc-model", "--test", "cross_time")
        for r in range(3):
            for name in ("before", "after", "early"):
                side(name, "time", "crates/model", "--nocapture", "--test-threads=1")
        for name in ("unrepaired", "after"):
            build(name, "cross", "-p", "ddc-model", "--lib")
            side(name, "cross", "crates/model", "wall_cross_tests")
        subprocess.run(["rustup", "component", "add", "clippy"], cwd=ROOT)
        print("== clippy ddc-app", flush=True)
        subprocess.run(["cargo", "clippy", "--locked", "-p", "ddc-app", "--tests", "--color", "never", "--message-format=short"],
                       cwd=ROOT, stderr=subprocess.STDOUT)
        for top, _, files in os.walk(os.path.join(ROOT, "crates")):
            for f in files:
                os.utime(os.path.join(top, f))
    o.run(["cargo", "test", "-p", crate, "--no-fail-fast", *argv[argv.index("--") + 1:], *(["--", *cut] if cut else [])])
    return report(crate, o, unfinished, timing, out)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
