# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Speed budgets at 50k elements and the superlinear checks, in release, for the perf job of ci.yml.

  python tools/perf_gate.py [--runs N]

The budgets are the `target` values the tests of crates/app/src/elem/budget.rs print; nothing here
sets or relaxes one. Each run of a test gives its own median; the verdict uses the median over N
runs. The limit is the target, times how much slower this machine is than the reference
(`calib_cpu` against tools/perf_ref.json; never below 1), times PERF_HEADROOM (default 1.0).
The scaling checks of crates/io (from_model, 4x elements must not cost much more than 4x time)
pass when most of N runs pass. Any miss exits 1 with a table of measured value, limit and excess.
"""
import json
import os
import re
import statistics
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LINE = re.compile(r"^(?P<name>[\w ]+): (?P<ms>[\d.]+) ms, target (?P<target>[\d.]+) ms bench_secs=(?P<secs>[\d.]+)", re.M)
CALIB = re.compile(r"^calib: bench_secs=([\d.]+)", re.M)
RATIO = re.compile(r"^from_model (\w+) n=\d+: .*ratio ([\d.]+)", re.M)
TEST = re.compile(r"^test (\S+) \.\.\. (ok|FAILED)", re.M)
APP = ["-p", "ddc-app", "--lib"]
# (DDC_BENCH_SIDE, libtest filters): 50k walls; the two commits that assert at 10k walls in budget.rs
PASSES = [
    ("224", ["elem::budget::", "--skip", "elem_property_commit_50k", "--skip", "budget_door_edit_10k"]),
    ("100", ["elem_property_commit_50k", "budget_door_edit_10k"]),
]
SCALE_LIMIT = {"columns": 8.0, "walls": 5.5}  # as asserted in crates/io/src/meshx.rs


def parse_budgets(out):
    """{name: (target_ms, secs)} of one run."""
    return {m["name"]: (float(m["target"]), float(m["secs"])) for m in LINE.finditer(out)}


def judge(runs, calib_ref, calib_now, headroom=1.0):
    """runs: list of {name: (target_ms, secs)}. Rows (name, median_ms, limit_ms, ok, samples_ms)."""
    factor = max(1.0, calib_now / calib_ref) if calib_ref and calib_now else 1.0
    rows = []
    for name in sorted({n for r in runs for n in r}):
        got = [r[name] for r in runs if name in r]
        ms = [s * 1e3 for _, s in got]
        med = statistics.median(ms)
        limit = got[0][0] * factor * headroom
        rows.append((name, med, limit, med < limit and len(got) == len(runs), ms))
    return rows, factor


def table(rows):
    lines = [f"{'budget':<20} {'median ms':>10} {'limit ms':>9} {'excess':>8}  runs"]
    for name, med, limit, ok, ms in rows:
        ex = "ok" if ok else f"+{(med / limit - 1) * 100:.0f}%"
        lines.append(f"{name:<20} {med:>10.3f} {limit:>9.3f} {ex:>8}  {', '.join(f'{x:.3f}' for x in ms)}")
    return "\n".join(lines)


def cargo(args, env=None):
    p = subprocess.run(["cargo", "test", "--release", "--locked", *args], cwd=ROOT, capture_output=True,
                       text=True, encoding="utf-8", errors="replace", env={**os.environ, **(env or {})})
    return p.returncode, p.stdout + "\n" + p.stderr


def main():
    n = int(sys.argv[sys.argv.index("--runs") + 1]) if "--runs" in sys.argv else 3
    headroom = float(os.environ.get("PERF_HEADROOM", "1.0"))
    ref = json.load(open(os.path.join(ROOT, "tools", "perf_ref.json"), encoding="utf-8"))["calib_secs"]
    for pkg in (APP, ["-p", "ddc-io", "--lib"]):
        code, out = cargo([*pkg, "--no-run"])
        if code:
            print(out[-3000:])
            return 1
    summary, bad = [], []
    runs, calibs = [], []
    for i in range(n):
        merged = {}
        for side, flt in PASSES:
            code, out = cargo([*APP, "--", "--ignored", "--nocapture", "--test-threads=1", *flt],
                              {"DDC_BENCH_SIDE": side})
            if code:  # a budget test that asserts itself (property commit, door edit) or panics
                bad.append(f"run {i + 1}, side {side}: cargo test exit {code}: "
                           + "; ".join(re.findall(r"^(?:test \S+ \.\.\. FAILED|.*panicked at.*|\s+(?:property|door).*)$", out, re.M)[:4]))
            merged.update(parse_budgets(out))
            calibs += [float(x) for x in CALIB.findall(out)]
        runs.append(merged)
    calib = statistics.median(calibs) if calibs else None
    rows, factor = judge(runs, ref, calib, headroom)
    head = f"calib_cpu {calib:.4f} s (reference {ref}), machine factor {factor:.2f}, headroom {headroom}, runs {n}"
    summary += [head, table(rows)]
    bad += [f"{r[0]}: median {r[1]:.3f} ms over limit {r[2]:.3f} ms" for r in rows if not r[3]]
    if not rows:
        bad.append("no budget line was printed")
    # superlinear checks: pass when most runs pass
    res = {}
    for i in range(n):
        _, out = cargo(["-p", "ddc-io", "--lib", "--", "--include-ignored", "--nocapture", "scale_linearly"])
        ratios = dict(RATIO.findall(out))
        for name, v in TEST.findall(out):
            res.setdefault(name, []).append((v == "ok", ratios))
    if not res:
        bad.append("scaling checks did not run")
    summary.append(f"{'scaling check':<52} {'ratio per run':<24} limit")
    for name, got in sorted(res.items()):
        kind = "walls" if "walls" in name else "columns"
        rs = [r.get(kind, "?") for _, r in got]
        passed = sum(ok for ok, _ in got)
        summary.append(f"{name.split('::')[-1]:<52} {', '.join(rs):<24} {SCALE_LIMIT[kind]}x  {passed}/{len(got)} ok")
        if passed * 2 <= len(got):
            bad.append(f"{name}: {len(got) - passed} of {len(got)} runs over {SCALE_LIMIT[kind]}x (ratios {', '.join(rs)})")
    text = "\n".join(summary)
    print(text)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write("### perf gate\n```\n" + text + "\n```\n")
    if bad:
        print("\nPERF GATE FAILED:\n  " + "\n  ".join(bad))
        return 1
    print("\nperf gate ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
