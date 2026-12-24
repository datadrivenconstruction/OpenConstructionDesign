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


SIDES = ["cc89bfbf", "12db38a9"]


def probe_patch(tree):
    """Wait long, print the turn time, what the session is busy with, and the tower's digest."""
    def edit(name, f):
        p = os.path.join(tree, "crates", "app", "tests", name)
        s = open(p, encoding="utf-8").read()
        s = f(s)
        open(p, "w", encoding="utf-8", newline="\n").write(s)

    def one(s, a, b):
        assert s.count(a) == 1, a
        return s.replace(a, b)

    def common(s):
        s = one(s, "pub const WAIT: Duration = Duration::from_secs(120);", "pub const WAIT: Duration = Duration::from_secs(900);")
        a = "    let idle = s.wait_idle(ed, WAIT);\n"
        return one(s, a, """    let mut idle = false;
    let mut last = String::new();
    while !idle && t.elapsed() < WAIT {
        idle = s.wait_idle(ed, Duration::from_millis(200));
        let now = s.idle_report();
        if now != last {
            eprintln!("PROBE state {} ms {now}", t.elapsed().as_millis());
            last = now;
        }
    }
    eprintln!("PROBE turn idle {idle} after {} ms", t.elapsed().as_millis());
""")

    def project(s):
        # the first tower of the file is the 40 to 41 one
        for old, new in [('"floors": 40, "floor_height"', '"floors": probe_n(), "floor_height"'),
                         ('json!({"changes": {"floors": 41}})', 'json!({"changes": {"floors": probe_n() + 1}})')]:
            assert old in s, old
            s = s.replace(old, new, 1)
        a = '    apply_and_check(&mut s, &mut ed);\n    assert_eq!(count(&ed.model, "level"), levels40 + 1);\n'
        rust = """    for table in ["mep_run", "mep_port", "elec_cable", "comp"] {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut st = ed.model.sql().prepare(&format!("SELECT * FROM {table} ORDER BY id")).unwrap();
        let cols: Vec<String> = st.column_names().into_iter().map(|c| c.to_string()).collect();
        let mut rows = st.query([]).unwrap();
        let mut n = 0u32;
        while let Some(r) = rows.next().unwrap() {
            n += 1;
            for (i, c) in cols.iter().enumerate() {
                if !["guid", "uid", "created", "modified"].iter().any(|k| c.contains(k)) {
                    format!("{:?}", r.get_ref(i).unwrap()).hash(&mut h);
                }
            }
        }
        eprintln!("PROBE digest {table} rows {n} hash {:x}", h.finish());
    }
"""
        if a in s:
            s = s.replace(a, a + rust, 1)
        else:
            print("PROBE no digest anchor")
        return s + '\nfn probe_n() -> u32 {\n    std::env::var("PROBE_FLOORS").ok().and_then(|v| v.parse().ok()).unwrap_or(40)\n}\n'

    edit(os.path.join("e2e_ai_common", "mod.rs"), common)
    edit("e2e_ai_project.rs", project)


def probe_times():
    """Tower revise in turns, one machine (probe branch only, never merge)."""
    import json
    import shutil
    import statistics
    import time
    log = open("check.log", "ab")

    def say(text):
        print(text, flush=True)
        log.write((text + "\n").encode())
        log.flush()

    tree = os.path.abspath("../probe-tree")
    bins = os.path.abspath("../probe-bins")
    os.makedirs(bins, exist_ok=True)
    env = dict(os.environ, CARGO_TARGET_DIR=os.path.abspath("../probe-target"))
    subprocess.run(["git", "fetch", "origin", "fix/red211-follow-ids", "fix/red211-follow-held", "fix/red211-revise-plain"], check=True)
    subprocess.run(["git", "worktree", "add", "-f", "--detach", tree, SIDES[0]], check=True)
    exes = {}
    for sha in SIDES:
        began = time.time()
        subprocess.run(["git", "checkout", "-qf", sha], cwd=tree, check=True)
        probe_patch(tree)
        p = subprocess.run(["cargo", "test", "--release", "-p", "ddc-app", "--locked", "--test", "e2e_ai_project", "--no-run",
                            "--message-format=json-render-diagnostics"], cwd=tree, env=env, stdout=subprocess.PIPE)
        found = None
        for line in p.stdout.splitlines():
            m = json.loads(line) if line.startswith(b"{") else {}
            if m.get("executable") and m.get("target", {}).get("name") == "e2e_ai_project":
                found = m["executable"]
        say(f"PROBE built {sha} exit {p.returncode} in {time.time() - began:.0f} s")
        if p.returncode != 0 or not found:
            return 1
        exes[sha] = os.path.join(bins, sha + ".exe")
        shutil.copy(found, exes[sha])
    cwd = os.path.join(tree, "crates", "app")
    one = "a_fortieth_floor_tower_gets_a_forty_first_in_place_and_undoes"
    grow = "a_tower_grows_from_40_to_41_to_64_storeys_with_two_stairs_per_storey"
    got = {}
    for label, test, floors, rounds in (("tower40", one, 40, 5), ("grow", grow, 40, 1), ("tower60", one, 60, 1)):
        for i in range(rounds):
            for sha in SIDES:
                began = time.time()
                p = subprocess.run([exes[sha], "--nocapture", "--exact", test], cwd=cwd,
                                   env=dict(env, PROBE_FLOORS=str(floors), CARGO_MANIFEST_DIR=cwd),
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                log.write(p.stdout)
                if label != "tower40" or i == 0:
                    for line in re.findall(rb"PROBE (?:state|digest)[^\r\n]*", p.stdout)[:150]:
                        say(f"PROBE {label} {sha} | " + line.decode(errors="replace")[:260])
                turns = [int(t) / 1000 for t in re.findall(rb"PROBE turn idle true after (\d+) ms", p.stdout)]
                panics = re.findall(rb"panicked at ([^\r\n]*)", p.stdout)
                say(f"PROBE time {label} {i + 1} {sha} exit {p.returncode} turns {turns} total {time.time() - began:.1f} s"
                    f" {panics[:1]}")
                if label == "tower40" and len(turns) >= 2:
                    got.setdefault(sha, []).append(turns[1])
                    say(f"PROBE so far {sha} {sorted(got[sha])}")
    for sha, v in got.items():
        say(f"PROBE median 40to41 {sha} {statistics.median(v)} of {v}")
    return 1


def main(argv):
    if argv[1:3] == ["run", "ddc-app"]:
        return probe_times()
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
