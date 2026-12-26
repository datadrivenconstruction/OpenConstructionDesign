# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Scale budget of the perf job: synthetic office models of 100k and 250k elements.

  python tools/perf_budget.py [--sizes 100000,250000] [--ledger bench/perf_budget_ledger.jsonl]
                              [--render] [--set-baseline] [--dashboard perf_dashboard.html]
                              [--ab-ref REF|last-release]
  python tools/perf_budget.py --check LINES.jsonl      # judge lines already measured (no cargo)

Per size it runs the ignored test `elem::scale_budget::scale_budget_line` of crates/app (open, first
frame of the window, plan regeneration, selection latency, memory, save, IFC export) and, with
--render, `ddc-app --bench synthetic:N` (start to the full picture, orbit frames) with 20k
elements, also of the --ab-ref commit, and on Windows with 100k of this tree alone. Every run appends
one line per size to the ledger (JSONL, one record per run, never rewritten). The verdict compares
each metric with the newest `"baseline": true` record of the same size; more than 10 % worse fails
(exit 1). Times are divided by the machine-speed calibration of the same run (`calib_secs`) and their
limit widens by half the machine-speed difference of the two runs; memory is compared as it is, with the
bare 10 %. A metric without a baseline is reported and passes. A baseline is made by `--set-baseline` on
a main run, committed with the ledger.

--ab-ref also measures another commit in turn with this one on the same machine (this, other, other,
this, twice) and judges the best value of each side, of saving the second best (on Windows see SAVE_LIMIT). Both comparisons are printed and either one fails
the run: the pair is blind to a slow creep over many releases, the baseline to a machine the calibration
does not describe. A pair that was asked for and
could not be made, and with --render a full 3D picture or orbit that was not measured, fail as well.
"""
import argparse
import html
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCHEMA = "ddc-perf-ledger/1"
LIMIT = 0.10  # 10 % worse than the baseline fails
MISMATCH_CAP = 0.6  # the limit grows by half of the machine-speed difference, at most 30 points
FLOOR_MS = 2.0  # a time metric under this many ms (normalised back) is noise, never a failure
TEST = "elem::scale_budget::scale_budget_line"
LINE = re.compile(r"^SCALE-LINE (\{.*\})$", re.M)
# metric -> (unit, lower is better, scaled by machine speed)
METRICS = {
    "open_ms": ("ms", True, True),
    "open_plan_ms": ("ms", True, True),
    "first_frame_ms": ("ms", True, True),
    "plan_regen_ms": ("ms", True, True),
    "select_click_ms": ("ms", True, True),
    "select_box_ms": ("ms", True, True),
    "save_ms": ("ms", True, True),
    "save_median_ms": ("ms", True, True),
    "save_p90_ms": ("ms", True, True),
    "save_first_ms": ("ms", True, True),
    "ifc_export_ms": ("ms", True, True),
    "peak_memory_mb": ("MB", True, False),
    "peak_private_mb": ("MB", True, False),
    "gpu_first_frame_ms": ("ms", True, True),
    "gpu_full_ms": ("ms", True, True),
    "orbit_fps": ("fps", False, True),
    "gpu_first_frame_100k_ms": ("ms", True, True),
    "gpu_full_100k_ms": ("ms", True, True),
    "orbit_100k_fps": ("fps", False, True),
}
# The working set of Windows also falls when memory was only paged out; private memory does not.
MEMORY = {"peak_memory_mb": "peak_memory_bytes", "peak_private_mb": "peak_private_bytes"}
# Times of one sample under about 5 s: these scatter, so the pair takes SAMPLES of them per side and judges the
# best. The number is fixed: more samples only after a red would favour passing.
SHORT = ("open_ms", "open_plan_ms", "first_frame_ms", "plan_regen_ms", "select_click_ms", "select_box_ms", "save_ms")
SAMPLES, LONG_SAMPLES = 4, 2
# Saves of a run after its first one (the scale test has the same numbers).
LATER_SAVES = {"Windows": 32}
# The pair takes the second best of all saves, but not on Windows, where a save is now and then twice as fast and the
# first of a run takes twice as long. There `save_ms` is the lower quarter of the later saves of a side,
# `save_first_ms` the upper median of the first ones (1 in 16 is fast) with a limit of its own, and the 90th percentile
# is red beyond the limit when those of the single runs lie apart as well. Error rates, for 100k elements on two
# machines: SaveOnWindows in tools/test_perf_budget.py.
SAVE_LIMIT = {"save_first_ms": 0.25}
SCALE_TEST = os.path.join("crates", "app", "src", "elem", "scale_budget.rs")
STEP_MIN = 240  # nothing new is started that would end later: perf.yml cuts the step off at 250
STARTED = time.time()
# Upper bounds of the 3D parts: the other build and two sides of 15 min, each with its last run of up to 10
RENDER_MIN, OWN_MIN = 70, 25
OLD_START_MIN = 40  # two runs of up to 10 min per side
BENCH_START = "DDC_BENCH_START"
# 3D scene of the pair. The software renderer of Linux needs about 20 s for a frame of 100k elements and
# some 77 frames for the full picture, so 100k is measured on Windows only.
PAIR_SCENE = 20_000
# This tree alone: v2.1.2 needs over 600 s for it. From the first release with a 100k figure on, 100k has
# to be a pair again on Windows (list_213).
OWN_SCENE, OWN_SCENE_OS = 100_000, "Windows"
RENDERED = ("gpu_first_frame_ms", "gpu_full_ms", "orbit_fps", "gpu_first_frame_100k_ms", "gpu_full_100k_ms", "orbit_100k_fps")
AT_100K = {"gpu_first_frame_ms": "gpu_first_frame_100k_ms", "gpu_full_ms": "gpu_full_100k_ms",
           "orbit_fps": "orbit_100k_fps", "orbit_noise": "orbit_noise_100k",
           "orbit_samples": "orbit_samples_100k", "full_samples": "full_samples_100k"}
SETTLE_MAX = 2000  # frames after which the bench stops waiting for the full picture (crates/render/src/synth.rs)


def at_100k(line):
    return {AT_100K.get(k, k): v for k, v in line.items()}


def by_scene(line):
    """Ledger lines without `render_elements` drew as many elements as the model has."""
    return at_100k(line) if "render_elements" not in line and line.get("target") == OWN_SCENE else line


def flatten(line):
    """The metrics of one measured line (test line plus optional render line merged in)."""
    line = by_scene(line)
    out = {k: line.get(k) for k in METRICS if k not in MEMORY}
    out.update({k: line[b] / 1048576 for k, b in MEMORY.items() if line.get(b) is not None})
    return {k: v for k, v in out.items() if isinstance(v, (int, float))}


def scaled(name, value, calib):
    """The value as it is compared: time divided by the machine calibration, rate multiplied."""
    unit, lower, by_speed = METRICS[name]
    if not by_speed or not calib:
        return value
    return value / calib if lower else value * calib


def limit_of(name, base, cur):
    """The part of the base value a metric may be worse by."""
    own = SAVE_LIMIT.get(name, LIMIT)
    bc, cc = base.get("calib_secs"), cur.get("calib_secs")
    if not METRICS[name][2] or not bc or not cc:
        return own
    # the calibration workload does not slow down like the real ones (measured: 33 % faster runner,
    # open 31 %, plan regeneration 20 % faster): the less alike the machines, the wider the limit
    return own + 0.5 * min(abs(cc / bc - 1), MISMATCH_CAP)


def orbit_samples(name, line):
    """The orbit rate of every run of a line, as it is compared; a line without them gives the ends of its spread."""
    line, at = by_scene(line), (lambda k: k if name == "orbit_fps" else AT_100K[k])
    got = line.get(at("orbit_samples"))
    if not got:
        noise = line.get(at("orbit_noise")) or 0
        got = [line[name] * (1 - noise / 2), line[name] * (1 + noise / 2)]
    return [scaled(name, x, line.get("calib_secs")) for x in got]


def spread(values):
    med = statistics.median(values)
    return (max(values) - min(values)) / med if med else 0.0


def orbit_by_range(name, base, cur):
    """(status, scatter) where the orbit scatters more than LIMIT on either side, else (None, scatter). A limit
    widened by the scatter would pass a real loss: the ranges have to lie apart, or it is not judged."""
    was, now = orbit_samples(name, base), orbit_samples(name, cur)
    scatter = max(spread(was), spread(now))
    if round(scatter, 6) <= LIMIT:
        return None, scatter
    return "worse" if max(now) < min(was) else "ok" if min(now) > max(was) else "open", scatter


def judge(base, cur, stored=False):
    """Rows (metric, baseline, current, change, status): status ok | worse | none (no baseline) | gone (not measured
    now) | open (an orbit that scatters too much to be judged) | info (only printed) | mixed (`base` is `stored` and
    its 3D came from another start of the bench: a loss is a loss, anything else says nothing)."""
    mixed = stored and base and (base.get("render_start") or "full") != (cur.get("render_start") or "full")
    rows = []
    bc, cc = base.get("calib_secs") if base else None, cur.get("calib_secs")
    bm, cm = (flatten(base) if base else {}), flatten(cur)
    for name in METRICS:
        if name not in cm:
            if name in bm:
                rows.append((name, bm[name], None, None, "gone"))
            continue
        if name not in bm:
            rows.append((name, None, cm[name], None, "none"))
            continue
        b, c = scaled(name, bm[name], bc), scaled(name, cm[name], cc)
        lower = METRICS[name][1]
        change = (c / b - 1) if b else 0.0
        limit = limit_of(name, base, cur)
        worse = change > limit if lower else change < -limit
        if worse and METRICS[name][0] == "ms":  # a few ms on a fast metric is noise
            worse = abs(cm[name] - bm[name] * (cc / bc if bc and cc else 1.0)) > FLOOR_MS
        state = orbit_by_range(name, base, cur)[0] if METRICS[name][0] == "fps" else None
        if name == "save_p90_ms":
            worse = worse and min(cur["save_p90s"]) > max(base["save_p90s"])
        elif name == "save_median_ms":
            state = "info"
        state = state or ("worse" if worse else "ok")
        rows.append((name, bm[name], cm[name], change, "mixed" if mixed and name in RENDERED and state != "worse" else state))
    return rows


def digits(name, value):
    return format(value, ".3f" if METRICS[name][0] == "fps" else ".1f")  # a software-rendered orbit has 0.1 frames a second


def table(size, rows, against="baseline"):
    lines = [f"{size} elements against {against}", f"{'metric':<24} {'before':>12} {'now':>12} {'change':>8}  verdict"]
    for name, b, c, ch, st in rows:
        lines.append(f"{name:<24} {'-' if b is None else digits(name, b):>12} {'-' if c is None else digits(name, c):>12} "
                     f"{'-' if ch is None else format(ch * 100, '+.0f') + '%':>8}  "
                     + {"ok": "under the floor, not judged" if METRICS[name][0] == "ms" and b and b * LIMIT < FLOOR_MS else "ok", "worse": "REGRESSION", "none": "no baseline", "gone": "NOT MEASURED", "open": "NOT JUDGED", "mixed": "NOT JUDGED (mixed start)", "info": "printed only"}[st])
    return "\n".join(lines)


def read_ledger(path):
    if not path or not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as f:
        return [json.loads(x) for x in f if x.strip()]


def baseline_of(ledger, size, os_name=None):
    """Newest baseline record of this size (and, when given, of this operating system)."""
    got = [r for r in ledger if r.get("target") == size and r.get("baseline")
           and (os_name is None or r.get("os", os_name) == os_name)]
    return got[-1] if got else None


def record(line, extra, baseline):
    r = {**line, **extra, "schema": SCHEMA, "baseline": bool(baseline), "unix": int(time.time()),
         "sha": os.environ.get("GITHUB_SHA", "")[:9], "ref": os.environ.get("GITHUB_REF_NAME", ""),
         "run": os.environ.get("GITHUB_RUN_ID", "")}
    return r


def spark(vals, w=120, h=24):
    if len(vals) < 2:
        return ""
    lo, hi = min(vals), max(vals)
    span = (hi - lo) or 1.0
    pts = " ".join(f"{i * w / (len(vals) - 1):.1f},{h - 2 - (v - lo) / span * (h - 4):.1f}" for i, v in enumerate(vals))
    return f'<svg width="{w}" height="{h}" role="img" aria-label="history"><polyline fill="none" stroke="#4a6fa5" stroke-width="1.5" points="{pts}"/></svg>'


def dashboard(ledger, verdicts):
    """One self-contained page: per size, baseline and latest value of each metric, change, history."""
    sizes = sorted({r["target"] for r in ledger if "target" in r})
    out = ["<!doctype html><meta charset=utf-8><title>perf budget</title>",
           "<style>body{font:14px system-ui;margin:2em;color:#222}table{border-collapse:collapse;margin:1em 0}"
           "td,th{padding:4px 10px;border-bottom:1px solid #ddd;text-align:right}td:first-child,th:first-child{text-align:left}"
           ".worse,.gone,.open{color:#b00020;font-weight:600}.ok{color:#1b6e2d}.none,.mixed{color:#777}</style><h1>Scale budget</h1>"]
    for s in sizes:
        runs = [r for r in ledger if r.get("target") == s]
        last, base = runs[-1], baseline_of(ledger, s, runs[-1].get("os"))
        rows = verdicts.get(s) or judge(base, last, stored=True)
        out.append(f"<h2>{s:,} elements</h2><table><tr><th>metric<th>baseline<th>latest<th>change<th>history<th>verdict")
        for name, b, c, ch, st in rows:
            hist = [scaled(name, flatten(r)[name], r.get("calib_secs")) for r in runs if name in flatten(r)]
            out.append(f"<tr><td>{html.escape(name)} ({METRICS[name][0]})<td>{'-' if b is None else f'{b:.1f}'}<td>{'-' if c is None else f'{c:.1f}'}"
                       f"<td>{'-' if ch is None else f'{ch * 100:+.0f}%'}<td>{spark(hist)}<td class={st}>{st}")
        out.append("</table>")
        out.append(f"<p>latest run {html.escape(str(last.get('sha', '')))} {html.escape(str(last.get('ref', '')))}, "
                   f"{len(runs)} records.</p>")
    return "\n".join(out)


def cargo_line(size, reps, cwd=ROOT, target="target"):
    env = {**os.environ, "DDC_SCALE_N": str(size), "DDC_SCALE_REPS": str(reps),
           "CARGO_TARGET_DIR": os.path.join(ROOT, target)}
    # stream the output: a slow phase must show in the job log, not only at the end
    p = subprocess.Popen(["cargo", "test", "--release", "--locked", "-p", "ddc-app", "--lib", "--", "--ignored",
                          "--nocapture", "--exact", TEST], cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         text=True, encoding="utf-8", errors="replace", env=env)
    out = []
    t0 = time.time()
    for row in p.stdout:
        out.append(row)
        if row.startswith("SCALE-") or "panicked" in row or row.startswith("error"):
            print(f"[{time.time() - t0:6.0f}s] {row.rstrip()[:300]}", flush=True)
    p.wait()
    m = LINE.findall("".join(out))
    if p.returncode or not m:
        print("".join(out)[-3000:])
        raise SystemExit(f"scale test for {size} failed (exit {p.returncode})")
    return json.loads(m[-1])


def release_exe(tree=ROOT, target="target"):
    """The release build of ddc-app; that of another tree is built here."""
    if tree != ROOT:
        subprocess.run(["cargo", "build", "-q", "--release", "--locked", "-p", "ddc-app"], cwd=tree, check=True,
                       stderr=subprocess.PIPE, text=True, env={**os.environ, "CARGO_TARGET_DIR": os.path.join(ROOT, target)})
    return os.path.join(ROOT, target, "release", "ddc-app" + (".exe" if os.name == "nt" else ""))


def render_figures(r):
    """What is kept of one line of `ddc-app --bench`: from the start to the full picture, and the orbit."""
    p50 = (r.get("moving") or {}).get("p50_ms") or 0
    cold, first, settle = (r.get(k) for k in ("cold_first_frame_ms", "first_frame_ms", "settle_ms"))
    # the first frame of a large model is nearly empty: its parts follow while the picture settles
    whole = settle and (r.get("settle_frames") or 0) < SETTLE_MAX and None not in (cold, first)
    return {"gpu_first_frame_ms": cold, "gpu_full_ms": cold - first + settle if whole else None,
            "orbit_fps": 1000 / p50 if p50 else None, "render_adapter": r.get("adapter"), "render_start": r.get("start")}


def render_once(size, frames, exe, start="app"):
    """One `ddc-app --bench synthetic:N` of the release build `exe`; None where no adapter is available.
    `start`: "app" as the window starts its renderer, "full" as the bench did before."""
    out = os.path.join(ROOT, "target", f"render_bench_{size}.jsonl")
    if os.path.exists(out):
        os.remove(out)
    try:
        p = subprocess.run([exe, "--bench", f"synthetic:{size}", "--frames", str(frames), "--size", "640x360",
                            "--bench-jsonl", out], cwd=ROOT, capture_output=True, text=True, timeout=600,
                           env={**os.environ, BENCH_START: start})
    except (OSError, subprocess.TimeoutExpired) as e:
        print(f"render bench {size}: {e}")
        return None
    if p.returncode or not os.path.exists(out):
        print(f"render bench {size}: exit {p.returncode}: {(p.stdout + p.stderr)[-400:]}")
        return None
    with open(out, encoding="utf-8") as f:
        r = json.loads(f.read().splitlines()[-1])
    if m := re.search(rf"^{BENCH_START}=(\w+)$", p.stderr, re.M):  # a release patched by `start_like_app`
        r.setdefault("start", m.group(1))
    return render_figures(r)


def render_lines(size, exes, frames=20, runs=5, budget_s=900, start="app"):
    """Per build in `exes` the median of up to `runs` render benches, measured in turn (stops when `budget_s`
    for each is used up), or None; `orbit_noise` is the spread of the orbit rate relative to its median."""
    t0, got, live = time.time(), [[] for _ in exes], list(range(len(exes)))
    for n in range(runs):
        if n and time.time() - t0 >= budget_s * len(exes):
            break
        for i in live[:] if n % 2 == 0 else live[::-1]:
            r = render_once(size, frames, exes[i], start)
            if r:
                got[i].append(r)
            else:
                live.remove(i)
    return [{**aggregate_render(g), "render_elements": size} if g else None for g in got]


def aggregate_render(got):
    fps = [g["orbit_fps"] for g in got if g.get("orbit_fps")]
    starts = {g.get("render_start") for g in got}
    out = {"render_adapter": got[0].get("render_adapter"), "render_runs": len(got),
           "render_start": starts.pop() if len(starts) == 1 else "mixed"}
    if fps:
        out["orbit_fps"] = round(statistics.median(fps), 4)
        out["orbit_noise"] = round(spread(fps), 3)
        out["orbit_samples"] = [round(x, 4) for x in fps]
    out["full_samples"] = [round(g["gpu_full_ms"], 1) for g in got if g.get("gpu_full_ms")]
    for k in ("gpu_first_frame_ms", "gpu_full_ms"):
        ms = [g[k] for g in got if g.get(k)]
        if ms:
            out[k] = round(statistics.median(ms), 1)
    return out


ORBIT = ("orbit_fps", "orbit_noise", "orbit_samples")


def render_judged(scene, exes, names, base, notes):
    """`render_lines`, and once more for the orbit alone when the first set leaves it open against the other build
    or the baseline `base`. The second set is judged by itself: more runs never narrow a range."""
    def say(which, got):
        for name, x in zip(names, got):
            if x:
                notes.append(f"{scene} elements in 3D, {which}, {name}: full picture ms {x.get('full_samples')}, "
                             f"orbit fps {x.get('orbit_samples')}, scatter {(x.get('orbit_noise') or 0) * 100:.0f} %")
    t0 = time.time()
    got = render_lines(scene, exes)
    say("set 1", got)
    pairs = [(base, {**(got[0] or {}), "calib_secs": base.get("calib_secs_now")})] if base else []
    pairs += [(x, got[0]) for x in got[1:]]
    states = [r[4] for b, c in pairs if b and c for r in judge(b, c) if r[0] == "orbit_fps"]
    if "open" not in states or "worse" in states:  # a red of set 1 is never measured away
        return got
    now = time.time()
    if (now - STARTED + now - t0) / 60 > STEP_MIN:
        notes.append(f"{scene} elements in 3D: no time for a second set, {(now - STARTED) / 60:.0f} of {STEP_MIN} min used")
        return got
    again = render_lines(scene, exes)
    say("set 2 for the orbit", again)
    return [x and {**x, **{k: (y or {}).get(k) for k in ORBIT},
                   "render_start": x.get("render_start") if not y or y.get("render_start") == x.get("render_start") else "mixed"}
            for x, y in zip(got, again)]


def too_late(minutes, what, notes):
    used = (time.time() - STARTED) / 60
    if used + minutes <= STEP_MIN:
        return False
    notes.append(f"{what}: no time to measure it, {used:.0f} of {STEP_MIN} min used, up to {minutes} needed")
    return True


def orbit_baseline(ledger_path, line, scene):
    """The orbit of the baseline under the names of one scene, with the calibration of both machines, or None."""
    base = by_scene(baseline_of(read_ledger(ledger_path), line["target"], line.get("os")) or {})
    at = (lambda k: k) if scene == PAIR_SCENE else AT_100K.get
    out = {k: base[at(k)] for k in ORBIT if base.get(at(k)) is not None}
    return {**out, "calib_secs": base.get("calib_secs"), "calib_secs_now": line.get("calib_secs")} if "orbit_fps" in out else None


def not_rendered(size, line):
    gone = [k for k in ("gpu_full_ms", "orbit_fps") if line.get(k) is None]
    return [f"{size}: {', '.join(gone)} NOT MEASURED (see `render bench` above)"] if gone else []


def wrong_start(scene, line, want="app"):
    """A bench that did not start as the app of that version does shows another program than the user sees."""
    got = line.get("render_start")
    return [f"{scene}: 3D NOT MEASURED as the app draws: the bench started as {got}, not {want}"] if line and got != want else []


def old_start(scene, exes, name, now, notes):
    """The bench's start before 2.1.3, printed beside the judged one `now` ([this tree, the release])."""
    if too_late(OLD_START_MIN, f"{scene} elements in 3D with the old start (printed only)", notes):
        return
    old = render_lines(scene, exes, runs=2, start="full")
    if None in old or None in now:
        notes.append(f"{scene} elements in 3D with the old start (printed only): not measured")
        return
    rows = [{r[0]: r for r in judge(there, here)} for here, there in (old, now)]
    for k, (_, was, cur, change, state) in rows[0].items():
        if None in (was, cur):
            continue
        said = f"{digits(k, was)} -> {digits(k, cur)} ({change * 100:+.0f} %)"
        notes.append(f"{scene} elements in 3D with the old start (printed only), {name} -> this tree: {k} {said}")
        app = rows[1].get(k)
        if state == "worse" and app and app[4] != "worse" and app[3] is not None:
            notes.append(f"  {k} is RED with the old start and not with the app's: old {said}, "
                         f"app {digits(k, app[1])} -> {digits(k, app[2])} ({app[3] * 100:+.0f} %, {app[4]})")


def without_3d(sizes, system):
    """Said in every run: the sizes nobody may read as checked in 3D."""
    return [f"{n} elements: not measured in 3D" for n in sorted({OWN_SCENE, 250_000, *sizes})
            if n != PAIR_SCENE and (n, system) != (OWN_SCENE, OWN_SCENE_OS)]


def saves(lines):
    """Per run its first save and the later ones."""
    return [[x["save_ms"], *(x.get("later_saves_ms") or [])] for x in lines if x.get("save_ms") is not None]


def saves_missing(lines, system):
    want = [1 + LATER_SAVES.get(system, 1)] * SAMPLES
    got = [len(x) for x in saves(lines)]
    return "" if got == want else f"{sum(got)} of {sum(want)} samples"


def part(values, p):
    """The value below which the part `p` of the values lies."""
    return sorted(values)[max(0, round(p * len(values)) - 1)]


def save_figures(lines, system):
    runs = saves(lines)
    every, later = [v for r in runs for v in r], [r[1:] for r in runs if r[1:]]
    if system not in LATER_SAVES:
        return {"save_ms": sorted(every)[1]} if len(every) > 1 else {}
    if not later:
        return {}
    flat = [v for r in later for v in r]
    return {"save_ms": part(flat, 0.25), "save_median_ms": statistics.median(flat), "save_p90_ms": part(flat, 0.9),
            "save_p90s": [part(r, 0.9) for r in later], "save_first_ms": statistics.median_high(r[0] for r in runs)}


def best(lines):
    """One line of the best value of every metric over `lines` (calibration neutral: paired runs); long times
    and memory from the first LONG_SAMPLES lines, saving as `save_figures`."""
    flat = [flatten(x) for x in lines]
    out = {"target": lines[0]["target"], "elements": lines[0]["elements"], "calib_secs": 1.0,
           "os": lines[0].get("os"), "runs": len(lines)}
    for k in {k for f in flat for k in f}:
        v = [f[k] for f in (flat if k in SHORT else flat[:LONG_SAMPLES]) if k in f]
        if not v:
            continue
        out[k] = max(v) if not METRICS[k][1] else min(v)
    out.update(save_figures(lines, out["os"]))
    for k, b in MEMORY.items():
        if k in out:
            out[b] = out.pop(k) * 1048576
    return out


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def last_release(run=git):
    """Tag of the newest release (vX.Y.Z) that is not the commit measured here."""
    head, tags = run("rev-parse", "HEAD").strip(), {}
    for row in run("ls-remote", "--tags", "origin").splitlines():
        sha, name = row.split()
        m = re.fullmatch(r"refs/tags/v(\d+)\.(\d+)\.(\d+)(\^\{\})?", name)
        if m:  # the peeled row of an annotated tag follows its own row and names the commit
            tags[tuple(int(x) for x in m.groups()[:3])] = sha
    old = [v for v, sha in tags.items() if sha != head]
    if not old:
        raise SystemExit("no release tag to compare with")
    return "v{}.{}.{}".format(*max(old))


OLD_RIG = "    let mut renderer = Renderer::new(&rig.device, rig.targets(), scene);\n"
APP_RIG = f"""    let full = std::env::var("{BENCH_START}").is_ok_and(|v| v == "full");
    eprintln!("{BENCH_START}={{}}", if full {{ "full" }} else {{ "app" }});
    let mut renderer = if full {{
        Renderer::new(&rig.device, rig.targets(), scene)
    }} else {{
        Renderer::new_on(&rig.device, rig.targets(), scene, &info)
    }};
"""


def start_like_app(tree):
    """Lets the bench of a release start as its own app does. True when that app has a start of its own."""
    shell, synth = (os.path.join(tree, "crates", *p) for p in (("app", "src", "shell.rs"), ("render", "src", "synth.rs")))
    with open(shell, encoding="utf-8") as f:
        app = f.read()
    if "Renderer::new_on(" not in app:
        return False
    with open(synth, encoding="utf-8") as f:
        text = f.read()
    if BENCH_START in text:
        return True
    if "set_placement_cull(" in app:
        raise ValueError("its app culls placements, which its bench cannot do yet")
    if text.count(OLD_RIG) != 1:
        raise ValueError(f"its bench starts the renderer in {text.count(OLD_RIG)} places")
    with open(synth, "w", encoding="utf-8", newline="\n") as f:
        f.write(text.replace(OLD_RIG, APP_RIG))
    return True


def ab_worktree(ref):
    """The tree of `ref` next to this one, or None when it has no scale test (before this change lands)."""
    d = os.path.join(os.path.dirname(ROOT), "ab_ref_tree")
    subprocess.run(["git", "fetch", "-q", "--depth", "1", "origin", ref], cwd=ROOT, check=True)
    subprocess.run(["git", "worktree", "add", "-q", "--detach", d, "FETCH_HEAD"], cwd=ROOT, check=True)
    if not os.path.exists(os.path.join(d, SCALE_TEST)):
        return None
    shutil.copyfile(os.path.join(ROOT, SCALE_TEST), os.path.join(d, SCALE_TEST))  # one way of measuring for both
    return d


# what a failed build, measurement or git command of the other commit raises
FAILED = (SystemExit, subprocess.CalledProcessError, OSError, ValueError)


def why(e):
    return f"{e} {(getattr(e, 'stderr', None) or '').strip()[-300:]}".strip()


def run_ab(size, reps, ref_dir, rounds):
    """Current tree and `ref_dir` measured alternately on this machine: the machine drops out.
    The third value says why `ref_dir` could not be measured; the current tree has its first line even then."""
    cur, ref, failed, longest = [], [], None, 0.0
    for n in range(rounds):
        # own target dir: cargo takes both trees for one package and would reuse the other one's binary
        pair = [(cur, ROOT, "target"), (ref, ref_dir, "target_ref")]
        for got, tree, target in pair if n % 2 == 0 else reversed(pair):
            t0, at = time.time(), (time.time() - STARTED) / 60
            if n and at + longest > STEP_MIN:
                failed = f"{at:.0f} min used, the next run needs up to {longest:.0f}, limit {STEP_MIN} min"
                break
            try:
                got.append(cargo_line(size, reps, tree, target))
                took = (time.time() - t0) / 60
                longest = max(longest, took) if n else 0.0  # the first run of a tree compiles as well
                print(f"-- {size}: run {len(got)} of {rounds} of {'this' if got is cur else 'the other'} tree took {took:.1f} min, "
                      f"{at + took:.0f} of {STEP_MIN} min used", flush=True)
            except FAILED as e:
                if got is cur and not cur:
                    raise
                failed = why(e)
                break
        if failed:
            break
    for x in cur + ref:
        x["target"] = size
        x["os"] = platform.system()
    return cur, ref, failed


def no_private(size, of, lines):
    """Without this a side that has no private memory figure would pass as "no baseline"."""
    gone = any(x.get("peak_private_bytes") is None for x in lines[:LONG_SAMPLES])
    return [f"{size}: peak_private_mb NOT MEASURED for {of}"] if gone else []


def raw_samples(size, name, cur, ref):
    """Every sample of the short times, also those the verdict does not use."""
    side = lambda x, k: [x.get(k), *((x.get("later_saves_ms") or [None]) if k == "save_ms" else [])]
    rows = [f"{size} elements, all samples of the short times in the order of each side (this, {name}, {name}, this, and so on)"]
    for k in SHORT:
        mine, other = (" ".join("-" if v is None else f"{v:.1f}" for x in lines for v in side(x, k)) for lines in (cur, ref))
        rows.append(f"{k:<24} this {mine} | {name} {other}")
    return "\n".join(rows) + "\n"


def reds(size, rows, base, cur, against):
    def limit(name):
        if name == "save_p90_ms":
            return f"limit +{limit_of(name, base, cur) * 100:.0f}% and the runs lie apart"
        state, scatter = orbit_by_range(name, base, cur) if METRICS[name][0] == "fps" else (None, 0)
        if state:
            return f"scatter {scatter * 100:.0f} %, the ranges lie apart"
        return f"limit {'+' if METRICS[name][1] else '-'}{limit_of(name, base, cur) * 100:.0f}%"
    gone = [f"{size}: {r[0]} NOT MEASURED ({against} {r[1]:.1f})" for r in rows if r[4] == "gone"]
    gone += [f"{size}: {r[0]} NOT JUDGED, "
             + f"scatter {orbit_by_range(r[0], base, cur)[1] * 100:.0f} % ({against} {digits(r[0], r[1])}, now {digits(r[0], r[2])})" for r in rows if r[4] == "open"]
    return gone + [f"{size}: {r[0]} {r[3] * 100:+.0f}% ({against} {digits(r[0], r[1])}, now {digits(r[0], r[2])}, {limit(r[0])})"
                   for r in rows if r[4] == "worse"]


def not_against_baseline(rows):
    """The 3D figures the stored baseline says nothing about."""
    return [r[0] for r in rows if r[0] in RENDERED and r[4] in ("none", "mixed")]


def tell(key, value):
    """An output of the workflow step: a named step follows it, and tools/release_ready.py asks for that step."""
    if os.environ.get("GITHUB_OUTPUT"):
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as f:
            f.write(f"{key}={value}\n")


def run_check(lines, ledger_path, set_baseline, dash, ab=None, missing=(), notes=()):
    """`ab`: size -> (name of the other commit, its line, the line of this tree), measured in turn.
    `missing`: what was to be measured and was not."""
    ledger = read_ledger(ledger_path)
    verdicts, bad, text = {}, [], []
    new = []
    for line in lines:
        size = line["target"]
        base = baseline_of(ledger, size, line.get("os"))
        rows = verdicts[size] = judge(base, line, stored=True)
        text.append(table(size, rows))
        if gone := not_against_baseline(rows):
            text.append(f"NOT CHECKED: {size}: 3D against the stored baseline ({', '.join(gone)})")
        elif any(r[0] in RENDERED for r in rows):
            tell("baseline_3d", "judged")
        bad += reds(size, rows, base, line, "baseline")
        if size in (ab or {}):
            name, ref, cur = ab[size]
            rows = judge(ref, cur)
            text.append(table(size, rows, f"{name}, same machine"))
            bad += reds(size, rows, ref, cur, name)
        new.append(record(line, {}, set_baseline))
    bad += missing
    if ledger_path and new:
        with open(ledger_path, "a", encoding="utf-8", newline="\n") as f:
            f.writelines(json.dumps(r, sort_keys=True) + "\n" for r in new)
    if dash:
        with open(dash, "w", encoding="utf-8") as f:
            f.write(dashboard(ledger + new, verdicts))
    summary = "\n\n".join([*text, *(["\n".join(notes)] if notes else [])])
    print(summary)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write("### scale budget\n```\n" + summary + "\n```\n")
    if bad:
        print("\nSCALE BUDGET FAILED:\n  " + "\n  ".join(bad))
        return 1
    print("\nscale budget ok")
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--sizes", default="100000,250000")
    ap.add_argument("--ledger", default=os.path.join(ROOT, "bench", "perf_budget_ledger.jsonl"))
    ap.add_argument("--dashboard", default=os.path.join(ROOT, "perf_dashboard.html"))
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--render", action="store_true")
    ap.add_argument("--set-baseline", action="store_true")
    ap.add_argument("--ab-ref", help="git ref (or last-release) measured in turn with this tree in the same job")
    ap.add_argument("--check", help="judge lines of this JSONL instead of running cargo")
    a = ap.parse_args(argv)
    if a.check:
        lines = [json.loads(x) for x in open(a.check, encoding="utf-8") if x.strip()]
    else:
        lines, ab, missing, notes = [], {}, [], []
        name, ref_dir = a.ab_ref, None
        try:
            if name == "last-release":
                name = last_release()
            ref_dir = ab_worktree(name) if name else None
            if name and not ref_dir:
                missing.append(f"{name} NOT COMPARED: it has no scale test")
        except FAILED as e:
            missing.append(f"{name} NOT COMPARED: {why(e)}")
        for size in (int(x) for x in a.sizes.split(",")):
            if ref_dir:
                cur, ref, failed = run_ab(size, a.reps, ref_dir, SAMPLES)
                if failed:
                    missing.append(f"{size}: {name} NOT COMPARED: {failed}")
                else:
                    ab[size] = (name, best(ref), best(cur))
                    missing += no_private(size, name, ref)
                    for of, got in (("this tree", cur), (name, ref)):
                        if gone := saves_missing(got, platform.system()):
                            missing.append(f"{size}: save_ms NOT COMPARED: {gone} of {of}")
                notes.append(raw_samples(size, name, cur, ref))
                missing += no_private(size, "this tree", cur)
                line = dict(cur[0])  # the baseline is one run as well, not the best of several
            else:
                line = cargo_line(size, a.reps)
                missing += no_private(size, "this tree", [line])
                line["target"] = size
                line["os"] = platform.system()
            if a.render:
                scene = PAIR_SCENE
                exes, late = [release_exe()], too_late(RENDER_MIN, f"{PAIR_SCENE} elements in 3D", notes)
                if size in ab and not late:
                    try:
                        ref_start = "app" if start_like_app(ref_dir) else None  # None: that app had one start only
                        exes.append(release_exe(ref_dir, "target_ref"))
                    except FAILED as e:
                        missing.append(f"{scene}: {name} 3D NOT COMPARED: {why(e)}")
                mine, *other = [None] if late else render_judged(scene, exes, ["this tree", name], orbit_baseline(a.ledger, line, scene), notes)
                line.update(mine or {})
                missing += not_rendered(scene, line) + wrong_start(scene, mine or {})
                if other:
                    missing += [f"{name}: {x}" for x in wrong_start(scene, other[0] or {}, ref_start)]
                    whole = [x and not not_rendered(scene, x) and not wrong_start(scene, x, s) for x, s in ((mine, "app"), (other[0], ref_start))]
                    if a.ab_ref == "last-release" and all(whole):
                        tell("pair_3d", "last-release")
                    ab[size][1].update(other[0] or {})
                    ab[size][2].update(mine or {})
                    missing += [x.replace("NOT MEASURED", f"NOT MEASURED for {name}") for x in not_rendered(scene, other[0] or {})]
                if late and size in ab:
                    missing.append(f"{scene}: {name} 3D NOT COMPARED: no time left")
                if platform.system() == OWN_SCENE_OS:
                    own = {} if too_late(OWN_MIN, f"{OWN_SCENE} elements in 3D", notes) else \
                        render_judged(OWN_SCENE, exes[:1], ["this tree"], orbit_baseline(a.ledger, line, OWN_SCENE), notes)[0] or {}
                    line.update({k: own[old] for old, k in AT_100K.items() if old in own})
                    missing += not_rendered(OWN_SCENE, own) + wrong_start(OWN_SCENE, own)
                if other:
                    old_start(scene, exes, name, [mine, other[0]], notes)
            lines.append(line)
        return run_check(lines, a.ledger, a.set_baseline, a.dashboard, ab, missing,
                         notes + without_3d([x["target"] for x in lines], platform.system()))
    return run_check(lines, a.ledger, a.set_baseline, a.dashboard)


if __name__ == "__main__":
    sys.exit(main())
