# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Speed benchmark of the speed-bench workflow: measures, writes one JSON, compares with a baseline.

  python tools/speed_bench.py [--runs N] [--out speed.json] [--baseline base/speed.json] [--limit 0.25]
                               [--next next/speed.json]
  python tools/speed_bench.py --selftest
  python tools/speed_bench.py --measured speed.json   exit 1 unless every metric has a figure

Metrics (median of N runs, release build, one test binary per source, run directly so the peak
RSS of the child is its own):
  cold_state_ms, cold_first_frame_ms   crates/app/tests/perf_gate.rs cold_start_stays_inside_its_budget
  ddc_save_ms, ddc_verify_ms,          ddc-io open_time.rs speed_bench_big_ddc: a generated 100k-product
  ddc_reopen_ms                          IFC imported, saved as .ddc, checksum-verified, reopened
  ifc_import_ms, ifc_import_rss_mb     same test: import time and peak RSS of the whole test process
  edit_50k_ms                          elem::budget::elem_property_commit_50k at 50k walls (one edit)
  schedule_50k_ms                      elem::budget::elem_schedule_build_50k at 50k walls
Times are divided by `calib_cpu` of the same machine before they are compared, so a slower runner
is not a regression. A metric fails when it is more than --limit (default 25 %) above the baseline
and more than FLOOR_MS in absolute terms. Exit 1 on a failure, or on a metric that did not run.
--next gets the baseline of the next run: this run when nothing failed, else the baseline it was
compared with, so a regression stays red until it is gone.
"""
import argparse
import json
import os
import re
import statistics
import subprocess
import sys
import tempfile
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCHEMA = "ddc-speed-bench/1"
FLOOR_MS = 5.0
RUN_TIMEOUT = 900
COLD = re.compile(r"cold start: state ([\d.]+) ms, first frame ([\d.]+) ms, sample frame ([\d.]+) ms")
BENCH = re.compile(r"^(?P<name>[\w ]+): (?P<ms>[\d.]+) ms, target [\d.]+ ms bench_secs=(?P<secs>[\d.]+)", re.M)
CALIB = re.compile(r"^calib: bench_secs=([\d.]+)", re.M)
SPEED = re.compile(r"SPEED-BENCH (.*)")
# metric -> (unit, normalised by calib). RSS and sizes are not.
UNITS = {
    "cold_state_ms": ("ms", True), "cold_first_frame_ms": ("ms", True),
    "ddc_save_ms": ("ms", True), "ddc_verify_ms": ("ms", True), "ddc_reopen_ms": ("ms", True),
    "ifc_import_ms": ("ms", True), "ifc_import_rss_mb": ("MB", False),
    "edit_50k_ms": ("ms", True), "schedule_50k_ms": ("ms", True),
}


BUILD = ["cargo", "test", "--release", "--locked", "--no-run", "--message-format=json",
         "-p", "ddc-app", "-p", "ddc-io", "--lib", "--test", "perf_gate"]


def run_exe(exe, args, env=None):
    """(exit code, output, peak RSS of the child in MB). The child is waited for with wait4."""
    p = subprocess.Popen([exe, *args], cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         env={**os.environ, **(env or {})})
    timer = threading.Timer(RUN_TIMEOUT, p.kill)
    timer.start()
    try:
        out = p.stdout.read().decode("utf-8", "replace")
        _, status, ru = os.wait4(p.pid, 0)
    finally:
        timer.cancel()
    p.returncode = os.waitstatus_to_exitcode(status)
    # ru_maxrss: KiB on Linux, bytes on macOS
    return p.returncode, out, ru.ru_maxrss / (1048576 if sys.platform == "darwin" else 1024)


def build():
    """{'app': lib test exe, 'gate': perf_gate exe, 'io': ddc-io lib test exe}."""
    p = subprocess.run(BUILD, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if p.returncode:
        print(p.stderr[-3000:])
        raise SystemExit(1)
    got = {}
    for line in p.stdout.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if m.get("reason") != "compiler-artifact" or not m.get("executable") or not m["profile"]["test"]:
            continue
        t = m["target"]
        key = {("ddc_app", "lib"): "app", ("perf_gate", "test"): "gate", ("ddc_io", "lib"): "io"}.get((t["name"], t["kind"][0]))
        if key:
            got[key] = m["executable"]
    missing = {"app", "gate", "io"} - set(got)
    if missing:
        raise SystemExit(f"no test binary for {sorted(missing)}")
    return got


def parse_speed(out):
    m = SPEED.search(out)
    return {k: float(v) for k, v in (kv.split("=") for kv in m.group(1).split())} if m else {}


def one_run(exe):
    """One pass over every metric: (metrics, calib seconds, problems)."""
    res, bad, calib = {}, [], None

    def go(key, exe_, args, env=None):
        code, out, rss = run_exe(exe_, args, env)
        if code:
            bad.append(f"{key}: exit {code}: " + "; ".join(re.findall(r"^.*panicked at.*$", out, re.M)[:2]))
        print(f"[{key}] exit {code}, rss {rss:.0f} MB", flush=True)
        return out, rss

    out, _ = go("calib", exe["app"], ["--ignored", "--nocapture", "--exact", "elem::budget::calib_cpu"], {"DDC_BENCH_SIDE": "224"})
    c = CALIB.findall(out)
    calib = float(c[0]) if c else None
    out, _ = go("cold", exe["gate"], ["--nocapture", "--exact", "cold_start_stays_inside_its_budget"])
    m = COLD.search(out)
    if m:
        res["cold_state_ms"], res["cold_first_frame_ms"] = float(m[1]), float(m[2])
    for key, test, name, field in [("edit", "elem::budget::elem_property_commit_50k", "property commit", "edit_50k_ms"),
                                   ("sched", "elem::budget::elem_schedule_build_50k", "schedule build", "schedule_50k_ms")]:
        out, _ = go(key, exe["app"], ["--ignored", "--nocapture", "--exact", test], {"DDC_BENCH_SIDE": "224"})
        for b in BENCH.finditer(out):
            if b["name"] == name:
                res[field] = float(b["secs"]) * 1e3
    out, rss = go("big_ddc", exe["io"], ["--ignored", "--nocapture", "speed_bench_big_ddc"])
    s = parse_speed(out)
    for k, f in (("import_s", "ifc_import_ms"), ("save_s", "ddc_save_ms"), ("verify_s", "ddc_verify_ms"), ("reopen_s", "ddc_reopen_ms")):
        if k in s:
            res[f] = s[k] * 1e3
    if s:
        res["ifc_import_rss_mb"] = rss
    return res, calib, bad


def compare(now, base, limit, floor=FLOOR_MS):
    """Rows (metric, now, base, ratio, verdict) and the list of failures.

    `now` and `base` are speed.json documents. Times are compared per calib second."""
    rows, bad = [], []
    cn, cb = now.get("calib_s"), base.get("calib_s") if base else None
    for k, (unit, norm) in UNITS.items():
        v = now["metrics"].get(k)
        if v is None:
            rows.append((k, None, None, None, "NOT MEASURED"))
            bad.append(f"{k}: not measured")
            continue
        b = base["metrics"].get(k) if base else None
        if b is None:
            rows.append((k, v, None, None, "new"))
            continue
        scale = (cn / cb) if norm and cn and cb else 1.0  # base value as if measured on this machine
        ref = b * scale
        ratio = v / ref if ref else 1.0
        slower = ratio > 1 + limit and (unit != "ms" or v - ref > floor)
        rows.append((k, v, ref, ratio, "SLOWER" if slower else "ok"))
        if slower:
            bad.append(f"{k}: {v:.1f} {unit} vs baseline {ref:.1f} {unit} (+{(ratio - 1) * 100:.0f}%, limit {limit * 100:.0f}%)")
    return rows, bad


def unmeasured(path):
    """What has no figure in this speed.json: a run that broke off early measured nothing at all."""
    try:
        with open(path, encoding="utf-8") as f:
            doc = json.load(f)
        got = {**doc["metrics"], "calib_s": doc["calib_s"]}
    except (OSError, ValueError, KeyError, TypeError) as e:
        return [f"nothing was measured: {type(e).__name__}: {e}"]
    return [f"{k}: not measured" for k in (*UNITS, "calib_s") if not got.get(k)]


def next_baseline(doc, base):
    """The document the next run compares with; None when there is no good run yet."""
    return base if doc["compare"]["failures"] else doc


def table(rows):
    f = lambda x: "-" if x is None else f"{x:.1f}"
    lines = [f"{'metric':<22} {'now':>10} {'baseline':>10} {'ratio':>7}  verdict"]
    for k, v, b, r, s in rows:
        lines.append(f"{k:<22} {f(v):>10} {f(b):>10} {('-' if r is None else f'{r:.2f}'):>7}  {s}")
    return "\n".join(lines)


def selftest():
    mk = lambda c, **m: {"calib_s": c, "metrics": {k: 100.0 for k in UNITS} | m}
    base = mk(0.05)
    assert compare(mk(0.05), base, 0.25)[1] == []
    _, bad = compare(mk(0.05, edit_50k_ms=130.0), base, 0.25)
    assert len(bad) == 1 and "edit_50k_ms" in bad[0], bad
    assert compare(mk(0.05, edit_50k_ms=124.0), base, 0.25)[1] == [], "inside the limit"
    # a machine twice as slow (calib doubled) and twice the times: no regression
    slow = mk(0.10) | {"metrics": {k: 200.0 for k in UNITS if k != "ifc_import_rss_mb"} | {"ifc_import_rss_mb": 100.0}}
    assert compare(slow, base, 0.25)[1] == []
    # memory is not scaled by the machine
    assert len(compare(mk(0.05, ifc_import_rss_mb=140.0), base, 0.25)[1]) == 1
    # tiny absolute change is noise
    small = {"calib_s": 0.05, "metrics": {k: 1.0 for k in UNITS}}
    twice = {"calib_s": 0.05, "metrics": {k: 2.0 for k in UNITS} | {"ifc_import_rss_mb": 1.0}}
    assert compare(twice, small, 0.25)[1] == [], "+1 ms is below the floor"
    # a metric that did not run fails; a missing baseline is "new", never a failure
    gone = mk(0.05)
    del gone["metrics"]["schedule_50k_ms"]
    assert any("schedule_50k_ms" in b for b in compare(gone, base, 0.25)[1])
    assert compare(mk(0.05), None, 0.25)[1] == []
    # a run with a regression is never the baseline: the same slow numbers fail again
    slow = mk(0.05, edit_50k_ms=130.0)
    kept = next_baseline(slow | {"compare": {"failures": compare(slow, base, 0.25)[1]}}, base)
    assert kept is base and compare(slow, kept, 0.25)[1], "the regression must stay visible"
    good = mk(0.05) | {"compare": {"failures": []}}
    assert next_baseline(good, base) is good
    assert next_baseline(slow | {"compare": {"failures": ["x"]}}, None) is None
    flags = [x for x in BUILD if x.startswith("--")]
    assert len(flags) == len(set(flags)), "cargo refuses a flag given twice"
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "speed.json")
        assert unmeasured(path), "a run without a result file measured nothing"
        for doc, gone in ((mk(0.05), 0), (slow, 0), (gone, 1), (mk(None), 1), ({"calib_s": None, "metrics": {}}, len(UNITS) + 1), ([], 1)):
            with open(path, "w", encoding="utf-8") as f:
                json.dump(doc, f)
            assert len(unmeasured(path)) == gone, (doc, unmeasured(path))
    print("selftest ok")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--out", default="speed.json")
    ap.add_argument("--baseline")
    ap.add_argument("--next")
    ap.add_argument("--limit", type=float, default=0.25)
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--measured", metavar="FILE")
    a = ap.parse_args()
    if a.measured:
        gone = unmeasured(a.measured)
        print("SPEED BENCH FAILED:\n  " + "\n  ".join(gone) if gone else "every figure was measured")
        return 1 if gone else 0
    if a.selftest:
        return selftest()
    t0 = time.time()
    exe = build()
    print(f"built in {time.time() - t0:.0f} s", flush=True)
    runs, calibs, problems = [], [], []
    for i in range(a.runs):
        r, c, bad = one_run(exe)
        runs.append(r)
        calibs += [c] if c else []
        problems += [f"run {i + 1} {b}" for b in bad]
    metrics = {k: statistics.median([r[k] for r in runs if k in r]) for k in UNITS if any(k in r for r in runs)}
    doc = {"schema": SCHEMA, "sha": os.environ.get("GITHUB_SHA", ""), "ref": os.environ.get("GITHUB_REF_NAME", ""),
           "run_id": os.environ.get("GITHUB_RUN_ID", ""), "unix": int(time.time()), "runs": a.runs,
           "calib_s": statistics.median(calibs) if calibs else None, "metrics": metrics,
           "samples": {k: [r[k] for r in runs if k in r] for k in metrics}, "units": {k: v[0] for k, v in UNITS.items()}}
    base = None
    if a.baseline and os.path.exists(a.baseline):
        base = json.load(open(a.baseline, encoding="utf-8"))
    rows, bad = compare(doc, base, a.limit)
    doc["compare"] = {"baseline_sha": base.get("sha") if base else None, "baseline_run": base.get("run_id") if base else None,
                      "limit": a.limit, "failures": bad + problems}
    json.dump(doc, open(a.out, "w", encoding="utf-8"), indent=1)
    keep = next_baseline(doc, base)
    if a.next and keep:
        os.makedirs(os.path.dirname(a.next) or ".", exist_ok=True)
        json.dump(keep, open(a.next, "w", encoding="utf-8"), indent=1)
    text = table(rows) + f"\ncalib {doc['calib_s']} s (baseline {base.get('calib_s') if base else '-'}), runs {a.runs}"
    print(text)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write("### speed bench\n```\n" + text + "\n```\n")
    if not base:
        print("no baseline: nothing compared")
    if bad or problems:
        print("\nSPEED BENCH FAILED:\n  " + "\n  ".join(bad + problems))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
