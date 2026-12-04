# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Statistics over run records (see recorder.py). Standard library only, seeded, deterministic.

Unit of analysis is the task: the headline rate is the mean over tasks of the per-task pass rate,
and every interval resamples tasks first and the runs inside each task second (cluster
bootstrap). Resampling runs alone would understate the spread, because runs of one task are
not independent of each other.
"""
import math
import random
from collections import defaultdict

from .recorder import COUNTS_AS_FAIL

DEFAULT_B = 4000
DEFAULT_SEED = 20261204


def group(records):
    """({task_id: [run record, ...]}, not_run_count). Crash, timeout and budget stops stay in as
    failed runs; only status "not_run" is taken out, and it is counted."""
    tasks, skipped = defaultdict(list), 0
    for r in records:
        if r["status"] == "not_run":
            skipped += 1
        else:
            tasks[r["task_id"]].append(r)
    return dict(tasks), skipped


def ok(r):
    return r["status"] == "pass"


def pass_rate(tasks):
    """Mean over tasks of (passed runs / runs)."""
    if not tasks:
        return None
    return sum(sum(map(ok, rs)) / len(rs) for rs in tasks.values()) / len(tasks)


def pass_hat_k(tasks, k):
    """pass^k: chance that k runs drawn without replacement from a task's n runs all pass,
    C(c,k)/C(n,k) (unbiased), averaged over tasks. It falls as k grows when a model is unreliable.
    Tasks with fewer than k runs cannot say anything about k and are left out; the second value
    is how many were left out. (None, m) if no task has k runs."""
    vals, left_out = [], 0
    for rs in tasks.values():
        n, c = len(rs), sum(map(ok, rs))
        if n < k:
            left_out += 1
            continue
        vals.append(math.comb(c, k) / math.comb(n, k))
    return (sum(vals) / len(vals) if vals else None), left_out


def solved_every_run(tasks):
    """Share of tasks passed in all of their runs (pass^n with n = the task's own run count)."""
    if not tasks:
        return None
    return sum(all(map(ok, rs)) for rs in tasks.values()) / len(tasks)


def oracle_rate(tasks):
    p = t = 0
    for rs in tasks.values():
        for r in rs:
            p += r["oracles"]["passed"]
            t += r["oracles"]["total"]
    return p / t if t else None


def spend(tasks):
    """(usd, runs_unpriced). The sum is None as soon as one run is unpriced: a total that quietly
    skips a run would make that model look cheaper."""
    total, unpriced = 0.0, 0
    for rs in tasks.values():
        for r in rs:
            u = r["cost"].get("usd")
            if u is None:
                unpriced += 1
            else:
                total += u
    return (None if unpriced else total), unpriced


def cost_per_solved(tasks):
    """All money spent on all runs (failed ones too) divided by the runs that passed.
    None if nothing passed or any run is unpriced."""
    usd, _ = spend(tasks)
    passed = sum(sum(map(ok, rs)) for rs in tasks.values())
    if usd is None or passed == 0:
        return None
    return usd / passed


def _runs(rs, rng):
    return [rs[rng.randrange(len(rs))] for _ in rs]


def _resample(tasks, rng):
    ids = list(tasks)
    out = {}
    for i in range(len(ids)):
        rs = tasks[ids[rng.randrange(len(ids))]]
        out[i] = _runs(rs, rng)
    return out


def bootstrap_ci(tasks, stat, b=DEFAULT_B, seed=DEFAULT_SEED, level=0.95):
    """Percentile interval of `stat(tasks)`; replicates where stat is None are dropped, and if more
    than 5 % of them are None the interval is None (the statistic is not defined often enough)."""
    if not tasks:
        return None
    rng = random.Random(seed)
    vals = [v for v in (stat(_resample(tasks, rng)) for _ in range(b)) if v is not None]
    if len(vals) < 0.95 * b:
        return None
    vals.sort()
    lo = vals[int((1 - level) / 2 * (len(vals) - 1))]
    hi = vals[int((1 + level) / 2 * (len(vals) - 1))]
    return (lo, hi)


def paired_diff_ci(a, b_, stat=pass_rate, b=DEFAULT_B, seed=DEFAULT_SEED, level=0.95):
    """stat(a) - stat(b) on the tasks both have, resampling the same task draw for both so the
    task difficulty cancels. Returns (diff, (lo, hi), common_task_count)."""
    ids = sorted(set(a) & set(b_))
    if not ids:
        return None, None, 0
    ta, tb = {i: a[i] for i in ids}, {i: b_[i] for i in ids}
    diff = stat(ta) - stat(tb)
    rng = random.Random(seed)
    vals = []
    for _ in range(b):
        pick = [ids[rng.randrange(len(ids))] for _ in ids]
        ra = {j: _runs(ta[t], rng) for j, t in enumerate(pick)}
        rb = {j: _runs(tb[t], rng) for j, t in enumerate(pick)}
        va, vb = stat(ra), stat(rb)
        if va is not None and vb is not None:
            vals.append(va - vb)
    vals.sort()
    if len(vals) < 0.95 * b:
        return diff, None, len(ids)
    return diff, (vals[int((1 - level) / 2 * (len(vals) - 1))], vals[int((1 + level) / 2 * (len(vals) - 1))]), len(ids)


def verdict(diff, ci):
    """Never names a winner when the interval holds zero."""
    if ci is None:
        return "undetermined"
    if ci[0] > 0:
        return "A better"
    if ci[1] < 0:
        return "B better"
    return "no distinguishable difference"


def mean(xs):
    xs = [x for x in xs if x is not None]
    return sum(xs) / len(xs) if xs else None


def summarize(records, ks=(1, 3), b=DEFAULT_B, seed=DEFAULT_SEED):
    """Everything the results table shows for one (model, setup)."""
    tasks, skipped = group(records)
    runs = [r for rs in tasks.values() for r in rs]
    usd, unpriced = spend(tasks)
    n_runs = [len(rs) for rs in tasks.values()]
    out = {
        "tasks": len(tasks), "runs": len(runs), "not_run": skipped,
        "runs_per_task_min": min(n_runs) if n_runs else 0,
        "failed_runs_by_status": {s: sum(r["status"] == s for r in runs) for s in sorted(COUNTS_AS_FAIL)},
        "solved": pass_rate(tasks), "solved_ci": bootstrap_ci(tasks, pass_rate, b, seed),
        "checks_passed": oracle_rate(tasks),
        "solved_every_run": solved_every_run(tasks),
        "pass_hat_k": {}, "usd_total": usd, "runs_unpriced": unpriced,
        "cost_per_solved": cost_per_solved(tasks),
        "cost_per_solved_ci": bootstrap_ci(tasks, cost_per_solved, b, seed) if unpriced == 0 else None,
        "usd_per_run": mean([r["cost"].get("usd") for r in runs]) if unpriced == 0 else None,
        "time_s_per_run": {k: mean([r["time_s"].get(k) for r in runs]) for k in ("total", "model", "tool")},
        "tokens_per_run": {k: mean([r["tokens"][k] for r in runs])
                           for k in ("input_tokens", "output_tokens", "cache_read_tokens")},
        "tool_calls_per_run": mean([r["calls"]["tool"] for r in runs]),
        "refused_per_run": {k: mean([r["refused"][k] for r in runs]) for k in ("model", "tool", "unclassified")},
        "retries_per_run": mean([r["retries"]["total"] for r in runs]),
        "flagged_runs": sum(bool(r["flags"]) for r in runs),
    }
    for k in ks:
        v, left = pass_hat_k(tasks, k)
        out["pass_hat_k"][k] = {"value": v, "tasks_with_fewer_runs": left,
                                "ci": bootstrap_ci(tasks, lambda t, k=k: pass_hat_k(t, k)[0], b, seed)}
    return out


def pareto_front(points):
    """Indices of points not dominated on (cost low, quality high). Points are (cost, quality);
    a point with cost None cannot be placed and is never on the front."""
    idx = [i for i, p in enumerate(points) if p[0] is not None and p[1] is not None]
    front = []
    for i in idx:
        ci, qi = points[i]
        if not any(points[j][0] <= ci and points[j][1] >= qi and (points[j][0] < ci or points[j][1] > qi)
                   for j in idx if j != i):
            front.append(i)
    return front


def svg_pareto(rows, width=640, height=420):
    """Quality vs cost chart. rows: [{"name", "cost", "quality", "quality_ci"}]. Cost axis is
    log-scale (prices span orders of magnitude); the bar is the 95 % interval of quality; the
    front is drawn as a line. A model without a cost is listed below the chart, not plotted."""
    pts = [r for r in rows if r.get("cost") and r.get("quality") is not None]
    nop = [r["name"] for r in rows if r not in pts]
    if not pts:
        return '<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="40"><text x="8" y="24">no priced runs</text></svg>' % width
    l, r_, t, bt = 60, width - 20, 20, height - 50
    lo = math.log10(min(p["cost"] for p in pts)) - 0.2
    hi = math.log10(max(p["cost"] for p in pts)) + 0.2
    if hi - lo < 0.5:
        hi = lo + 0.5
    X = lambda c: l + (math.log10(c) - lo) / (hi - lo) * (r_ - l)
    Y = lambda q: bt - q * (bt - t)
    front = set(pareto_front([(p["cost"], p["quality"]) for p in pts]))
    s = ['<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d" font-family="sans-serif" font-size="12">' % (width, height),
         '<rect width="100%" height="100%" fill="#fff"/>',
         '<line x1="%d" y1="%d" x2="%d" y2="%d" stroke="#444"/><line x1="%d" y1="%d" x2="%d" y2="%d" stroke="#444"/>' % (l, bt, r_, bt, l, t, l, bt)]
    for q in (0, .25, .5, .75, 1):
        s.append('<text x="%d" y="%d" text-anchor="end">%d%%</text>' % (l - 6, Y(q) + 4, q * 100))
    s.append('<text x="%d" y="%d" text-anchor="middle">cost per solved task, USD (log scale)</text>' % ((l + r_) // 2, height - 8))
    s.append('<text x="14" y="%d" transform="rotate(-90 14 %d)" text-anchor="middle">tasks solved</text>' % ((t + bt) // 2, (t + bt) // 2))
    fl = sorted((X(pts[i]["cost"]), Y(pts[i]["quality"])) for i in front)
    if len(fl) > 1:
        s.append('<polyline fill="none" stroke="#888" stroke-dasharray="4 3" points="%s"/>' % " ".join("%.1f,%.1f" % p for p in fl))
    for i, p in enumerate(pts):
        x, y = X(p["cost"]), Y(p["quality"])
        ci = p.get("quality_ci")
        if ci:
            s.append('<line x1="%.1f" y1="%.1f" x2="%.1f" y2="%.1f" stroke="#c33" stroke-width="2"/>' % (x, Y(ci[0]), x, Y(ci[1])))
        s.append('<circle cx="%.1f" cy="%.1f" r="5" fill="%s"/>' % (x, y, "#1a5fb4" if i in front else "#999"))
        s.append('<text x="%.1f" y="%.1f">%s</text>' % (x + 8, y - 6, p["name"].replace("&", "&amp;").replace("<", "&lt;")))
    if nop:
        s.append('<text x="%d" y="%d" fill="#a00">not plotted, no price: %s</text>' % (l, height - 28, ", ".join(nop).replace("&", "&amp;").replace("<", "&lt;")))
    s.append("</svg>")
    return "\n".join(s)
