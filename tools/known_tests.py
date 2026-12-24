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


def probe_apply(tree):
    """Prints the phases of the Apply write in the tower test of one tree."""
    p = os.path.join(tree, "crates", "app", "tests", "e2e_ai_common", "mod.rs")
    s = open(p, encoding="utf-8").read()
    a = "    let t = Instant::now();\n    let seq = s.apply(ed).unwrap();\n    let write_ms = t.elapsed().as_millis();\n"
    assert s.count(a) == 1
    s = s.replace(a, "    ddc_model::perf::enable(true);\n    let _ = ddc_model::perf::take();\n" + a
                  + "    for x in ddc_model::perf::take() {\n        eprintln!(\"PROBE write phase {} {:.0} ms x{}\", x.name, x.ms, x.calls);\n    }\n"
                  + "    ddc_model::perf::enable(false);\n")
    for name in ("undo", "redo"):
        a = f"    ed.{name}();\n    mem_note("
        assert s.count(a) >= 1, a
        s = s.replace(a, f"    ddc_model::perf::enable(true);\n    let _ = ddc_model::perf::take();\n    let at = Instant::now();\n    ed.{name}();\n"
                      f"    eprintln!(\"PROBE write phase {name}.total {{}} ms x1\", at.elapsed().as_millis());\n"
                      f"    for x in ddc_model::perf::take() {{\n        eprintln!(\"PROBE write phase {name}.{{}} {{:.0}} ms x{{}}\", x.name, x.ms, x.calls);\n    }}\n"
                      "    ddc_model::perf::enable(false);\n    mem_note(", 1)
    open(p, "w", encoding="utf-8").write(s)


def probe_floors(tree):
    """The tower of one tree takes its storey count from PROBE_FLOORS."""
    p = os.path.join(tree, "crates", "app", "tests", "e2e_ai_project.rs")
    s = open(p, encoding="utf-8").read()
    for old, new in [('"floors": 40, "floor_height"', '"floors": probe_n(), "floor_height"'),
                     ('json!({"changes": {"floors": 41}})', 'json!({"changes": {"floors": probe_n() + 1}})')]:
        assert s.count(old) == 1, old
        s = s.replace(old, new)
    s += '\nfn probe_n() -> u32 {\n    std::env::var("PROBE_FLOORS").ok().and_then(|v| v.parse().ok()).unwrap_or(40)\n}\n'
    open(p, "w", encoding="utf-8").write(s)


ROUNDS = 1


def probe_times():
    """Tower revise (40 to 41) and H01/H11: v2.1.0 and this branch in turns (probe branch only)."""
    import statistics
    import time
    env_base = dict(os.environ, CARGO_TARGET_DIR=os.path.abspath("../probe-target"))
    subprocess.run(["git", "worktree", "add", "-f", "--detach", "../probe-base", "6e551e7f"], check=True)
    subprocess.run(["git", "fetch", "origin", "fix/red211-tower-phases-f29"], check=True)
    subprocess.run(["git", "worktree", "add", "-f", "--detach", "../probe-mid", "0a32a869"], check=True)
    env_mid = dict(os.environ, CARGO_TARGET_DIR=os.path.abspath("../probe-mid-target"))
    sides = [("v2.1.0", "../probe-base", env_base), ("f29d1517", "../probe-mid", env_mid), ("fixed", ".", dict(os.environ))]
    for _, tree, _ in sides:
        probe_apply(tree)
        probe_floors(tree)
    base = ["cargo", "test", "-p", "ddc-app", "--locked", "--no-fail-fast"]
    tower = ["--test", "e2e_ai_project", "--", "--nocapture", "--exact",
             "a_fortieth_floor_tower_gets_a_forty_first_in_place_and_undoes"]
    h01 = ["--test", "app_ai_b", "--", "--nocapture", "e2e_ai_h01_tower"]
    log = open("check.log", "ab")

    def say(text):
        print(text, flush=True)
        log.write((text + "\n").encode())
        log.flush()

    for name, cwd, env in sides:
        for target in ("e2e_ai_project", "app_ai_b"):
            rc = subprocess.run(base + ["--test", target, "--no-run"], cwd=cwd, env=env).returncode
            say(f"PROBE built {name} {target} exit {rc}")
    got = {}
    for floors, args, rounds in ((40, tower, ROUNDS), (30, tower, 1), (60, tower, 1)):
        label = f"tower{floors}"
        for i in range(rounds):
            for name, cwd, env in sides:
                began = time.time()
                p = subprocess.run(base + args, cwd=cwd, env=dict(env, PROBE_FLOORS=str(floors)), stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                log.write(p.stdout)
                for line in re.findall(rb"PROBE (?:write phase|phase|settle from|owed|turn|revise_project)[^\r\n]*|apply timing[^\r\n]*", p.stdout):
                    say(f"PROBE {label} {name} {i + 1} | " + line.decode(errors="replace")[:200])
                secs = time.time() - began
                turns = re.findall(rb"PROBE turn (?:idle true|done true) after (\d+) ms", p.stdout)
                revise = int(turns[-1]) / 1000 if len(turns) >= 2 else None
                got.setdefault((label, name), []).append(revise)
                say(f"PROBE so far median {label} {name} {sorted(x or 0 for x in got[(label, name)])}")
                say(f"PROBE time {label} {i + 1} {name} exit {p.returncode} revise {revise} total {secs:.1f} s")
                if label == "h01":
                    for line in re.findall(rb".*(?:apply timing|ai\.handler|was stopped).*", p.stdout)[:40]:
                        say("PROBE h01 " + line.decode(errors="replace")[:300])
    for (label, name), v in got.items():
        v = [x for x in v if x is not None]
        say(f"PROBE median {label} {name} {statistics.median(v) if v else None} of {v}")
    return 1


def probe_grow():
    """The tower that grows 40, 41, 64 storeys, alone: v2.1.0 and this branch (probe branch only)."""
    import time
    subprocess.run(["git", "worktree", "add", "-f", "--detach", "../probe-base", "6e551e7f"], check=True)
    env_base = dict(os.environ, CARGO_TARGET_DIR=os.path.abspath("../probe-target"))
    sides = [("v2.1.0", "../probe-base", env_base), ("fixed", ".", dict(os.environ))]
    for _, tree, _ in sides:
        probe_apply(tree)
    base = ["cargo", "test", "-p", "ddc-app", "--locked", "--no-fail-fast", "--test", "e2e_ai_project"]
    args = ["--", "--nocapture", "--exact", "a_tower_grows_from_40_to_41_to_64_storeys_with_two_stairs_per_storey"]
    log = open("check.log", "ab")

    def say(text):
        print(text, flush=True)
        log.write((text + "\n").encode())
        log.flush()

    for name, cwd, env in sides:
        say(f"PROBE built {name} exit {subprocess.run(base + ['--no-run'], cwd=cwd, env=env).returncode}")
    for name, cwd, env in sides + [("fixed-nocheck", ".", dict(os.environ))]:
        if name == "fixed-nocheck":
            t = os.path.join("crates", "app", "tests", "e2e_ai_project.rs")
            src = open(t, encoding="utf-8").read()
            assert src.count("ddc_model::check_run_cache(true);") == 1
            open(t, "w", encoding="utf-8").write(src.replace("ddc_model::check_run_cache(true);", ""))
        began = time.time()
        p = subprocess.run(base + args, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        log.write(p.stdout)
        keep = rb"PROBE (?:write phase|phase|settle from|owed|turn|revise_project)[^\r\n]*|apply timing[^\r\n]*|panicked at[^\r\n]*|the turn did not[^\r\n]*"
        for line in re.findall(keep, p.stdout):
            say(f"PROBE grow {name} | " + line.decode(errors="replace")[:200])
        say(f"PROBE grow {name} exit {p.returncode} total {time.time() - began:.1f} s")
    return 1


def main(argv):
    if argv[1:3] == ["run", "ddc-app"]:
        return probe_grow()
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
