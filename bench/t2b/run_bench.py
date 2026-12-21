# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Text-to-BIM benchmark runner: prompt -> response (cassette or live model) -> model -> metrics.

Offline (free, deterministic, what CI runs):
    python bench/t2b/run_bench.py --ddc target/debug/ddc --model reference
Live (PAID, never run by CI; see README.md):
    T2B_LIVE=1 python bench/t2b/run_bench.py --ddc ddc --live --profile <profile> --budget-usd 5 --yes-paid
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
RESULTS_SCHEMA = "t2b-results/1"
WEIGHTS = {"change": 0.0, "valid": 0.20, "counts": 0.25, "geometry": 0.20, "clash": 0.10, "ifc": 0.15, "ids": 0.10}
ALIASES = {"floor": ["floor", "slab"]}


# ------------------------------------------------------------------ ddc
def last_json(text):
    for line in reversed((text or "").splitlines()):
        line = line.strip()
        if line.startswith("{"):
            try:
                return json.loads(line)
            except ValueError:
                continue
    return None


def cmd_of(exe):
    return [str(x) for x in exe] if isinstance(exe, (list, tuple)) else [str(exe)]


def ddc(exe, *args, timeout=600):
    """Runs the CLI; returns (parsed json or None, exit code, seconds, raw output)."""
    t = time.perf_counter()
    try:
        o = subprocess.run([*cmd_of(exe), *map(str, args), "--json", "--quiet"], capture_output=True, text=True,
                           encoding="utf-8", errors="replace", timeout=timeout)
        return last_json(o.stdout), o.returncode, time.perf_counter() - t, o.stdout + o.stderr
    except (OSError, subprocess.TimeoutExpired) as e:
        return None, -1, time.perf_counter() - t, str(e)


def result_of(j):
    r = (j or {}).get("result")
    return r if isinstance(r, dict) else {}


def batch(exe, calls, out, work, name):
    f = Path(work) / f"{name}.calls.json"
    f.write_text(json.dumps(calls), encoding="utf-8")
    j, code, secs, raw = ddc(exe, "tool", "--batch", f, "--out", out)
    ok = code == 0 and Path(out).is_file()
    err = None if ok else ((j and json.dumps(j)[:400]) or raw[-300:] or f"exit {code}")
    return ok, (str(err) if err else None), secs


# ------------------------------------------------------------------ measuring
def measure(exe, proj, spec, work):
    """Everything the scorer needs from one saved project."""
    m = {"cats": {}, "area": {}, "volume": {}, "raw": {}, "levels": None, "top_z": None, "errors": None, "clash": None, "ids": None}
    j, _, _, _ = ddc(exe, "tool", "quantities", json.dumps({"group_by": "category"}), "--project", proj)
    for g in result_of(j).get("groups", []) or []:
        k = str(g.get("key"))
        m["cats"][k] = m["cats"].get(k, 0) + int(g.get("count") or 0)
        m["area"][k] = m["area"].get(k, 0.0) + float(g.get("area") or 0.0)
        m["volume"][k] = m["volume"].get(k, 0.0) + float(g.get("volume") or 0.0)
    m["raw"]["quantities"] = json.dumps(j)[:700]
    j, _, _, _ = ddc(exe, "tool", "list_levels", "{}", "--project", proj)
    lv = result_of(j).get("levels")
    m["levels"] = len(lv) if isinstance(lv, list) else None
    j, _, _, _ = ddc(exe, "info", proj)
    bb = ((j or {}).get("bbox") or {}).get("max")
    m["top_z"] = bb[2] if isinstance(bb, list) and len(bb) == 3 else None
    j, _, _, _ = ddc(exe, "check", proj, "--fail-on", "never")
    c = (j or {}).get("counts")
    m["errors"] = c.get("error") if isinstance(c, dict) else None
    m["raw"]["check"] = json.dumps(j)[:300]
    m["boxes"] = {}
    for cat in sorted({c["cat"] for c in spec.get("change", []) if c["kind"] in ("shifted", "copies", "positions")}):
        m["boxes"][cat] = boxes_of(exe, proj, cat)
    m["raw"]["boxes"] = json.dumps({k: (v or [])[:2] for k, v in m["boxes"].items()})[:400]
    m["clash"] = []
    for cl in spec.get("clash") or []:
        j, _, _, _ = ddc(exe, "tool", "clash", json.dumps({"a": {"cats": cl["a"]}, "b": {"cats": cl["b"]}, "tolerance": 0}), "--project", proj)
        t = result_of(j).get("total")
        m["clash"].append(t if isinstance(t, int) else None)
        m["raw"]["clash" + "+".join(cl["a"] + cl["b"])] = json.dumps(j)[:300]
    return m


def boxes_of(exe, proj, cat):
    """[(min, max)] of every element of a category, from query_elements; None when unreadable."""
    out, off = [], 0
    while True:
        j, _, _, _ = ddc(exe, "tool", "query_elements", json.dumps({"filter": f"category={cat}", "fields": ["bbox"], "limit": 50, "offset": off}), "--project", proj)
        r = result_of(j)
        cols, rows = r.get("cols"), r.get("rows")
        if not isinstance(cols, list) or not isinstance(rows, list) or "bbox" not in cols:
            return None if off == 0 and not rows and r.get("total") != 0 else out
        k = cols.index("bbox")
        for row in rows:
            b = row[k] if isinstance(row, list) and len(row) > k else None
            if isinstance(b, dict) and b.get("min") and b.get("max"):
                out.append((tuple(b["min"]), tuple(b["max"])))
        off += len(rows)
        if not rows or off >= int(r.get("total") or 0):
            return out


def ifc_check(exe, proj, work, storeys_min):
    """(score 0..1, how). Exports IFC4, validates it, and counts storeys."""
    f = Path(work) / "out.ifc4.ifc"  # the validator reads the schema from the name
    _, code, _, _ = ddc(exe, "open", proj, "--export", "ifc4", f)
    if code != 0 or not f.is_file():
        return 0.0, "export failed", ""
    text = f.read_text(encoding="utf-8", errors="replace")
    ok = text.lstrip().startswith("ISO-10303-21;") and "END-ISO-10303-21;" in text and re.search(r"^#\d+=", text, re.M)
    how, detail = "structural", ""
    v = ROOT / "tools" / "validate_ifc.py"
    if ok and v.is_file() and not os.environ.get("T2B_NO_EXTERNAL_IFC") and importable("ifcopenshell"):
        r = subprocess.run([sys.executable, str(v), "--require-external", str(f)], capture_output=True, text=True,
                           env={**os.environ, "DDC_IFC_TOOLKIT": "ifcopenshell"})
        ok, how, detail = r.returncode == 0, "ifcopenshell", (r.stdout + r.stderr)[-400:]
    if ok and storeys_min:
        ok = len(re.findall(r"IFCBUILDINGSTOREY\(", text, re.I)) >= storeys_min
    return (1.0 if ok else 0.0), how, detail


def importable(mod):
    try:
        __import__(mod)
        return True
    except ImportError:
        return False


def ids_check(exe, proj, name):
    """(share of passing specifications or None, raw answer)."""
    f = (HERE / "ids" / name).resolve()
    j, _, _, raw = ddc(exe, "tool", "check_ids", json.dumps({"path": str(f)}), "--project", proj)
    mm = re.match(r"(\d+) of (\d+)", str(result_of(j).get("specs_passed", "")))
    return (int(mm.group(1)) / int(mm.group(2)) if mm and int(mm.group(2)) else None), raw[-600:]


# ------------------------------------------------------------------ scoring (pure)
def cat_value(table, cat):
    keys = ALIASES.get(cat, [cat])
    return sum(table.get(k, 0) for k in keys)


def frac(results):
    return sum(results) / len(results) if results else None


def score_measures(spec, m, base=None, ifc=None, ids=None):
    """Components 0..1 (None = not applicable) and the failed checks as words."""
    fails = []

    def chk(ok, text):
        if not ok:
            fails.append(text)
        return 1.0 if ok else 0.0

    comp = {"valid": chk(m["errors"] == 0, f"model checks: {m['errors']} errors")}
    cs = []
    for c in spec.get("counts", []):
        v = cat_value(m["cats"], c["cat"])
        cs.append(chk(c.get("min", 0) <= v <= c.get("max", 10 ** 9), f"{c['cat']} count {v} not in [{c.get('min', 0)}, {c.get('max', 'inf')}]"))
    for r in spec.get("rel", []):
        if "mult" in r:
            b = cat_value((base or {}).get("cats", {}), r["cat"])
            v = cat_value(m["cats"], r["cat"])
            cs.append(chk(b > 0 and v == b * r["mult"], f"{r['cat']} count {v} is not {r['mult']} x {b}"))
    comp["counts"] = frac(cs)
    g = spec.get("geometry", {})
    gs = []
    for a in g.get("area", []):
        v = cat_value(m["area"], a["cat"])
        gs.append(chk(a["expect"] * a["lo"] <= v <= a["expect"] * a["hi"], f"{a['cat']} area {v:.2f} vs expected {a['expect']}"))
    for a in g.get("volume", []):
        v = cat_value(m["volume"], a["cat"])
        gs.append(chk(a["expect"] * a["lo"] <= v <= a["expect"] * a["hi"], f"{a['cat']} volume {v:.3f} vs expected {a['expect']}"))
    t = g.get("top_z")
    if t:
        z = m["top_z"]
        gs.append(chk(z is not None and t.get("min", -1e9) <= z <= t.get("max", 1e9), f"top height {z} not in [{t.get('min')}, {t.get('max')}]"))
    if g.get("levels_min"):
        gs.append(chk((m["levels"] or 0) >= g["levels_min"], f"levels {m['levels']} < {g['levels_min']}"))
    for r in spec.get("rel", []):
        if "area_ratio" in r:
            b = cat_value((base or {}).get("area", {}), r["cat"])
            v = cat_value(m["area"], r["cat"])
            ok = b > 0 and abs(v / b - r["area_ratio"]) <= r["tol"] * r["area_ratio"]
            gs.append(chk(ok, f"{r['cat']} area ratio {v / b if b else 0:.3f} vs {r['area_ratio']}"))
    comp["geometry"] = frac(gs)
    cl = spec.get("clash")
    if not cl:
        comp["clash"] = None
    else:
        got = m["clash"] or [None] * len(cl)
        comp["clash"] = frac([chk(t is not None and t <= c["max"], f"clash {'+'.join(c['a'] + c['b'])}: {t}") for c, t in zip(cl, got)])
    cf = change_fails(spec, m, base) if spec.get("change") else None
    if cf is not None:
        fails += cf
        comp["change"] = 0.0 if cf else 1.0
    comp["ifc"] = ifc
    if ifc is not None and ifc < 1:
        fails.append("IFC export invalid")
    comp["ids"] = None if not spec.get("ids") else (ids if ids is not None else 0.0)
    if spec.get("ids") and (ids or 0) < 1:
        fails.append("IDS not satisfied")
    if not comp["counts"]:
        # an empty or wrong model gets no credit for being vacuously valid, clash-free or exportable
        for k in ("valid", "clash", "ifc", "ids"):
            if comp[k]:
                comp[k] = 0.0
    return comp, fails


def _sorted(bs):
    return sorted(bs, key=lambda b: (round(b[0][0], 2), round(b[0][1], 2), round(b[0][2], 2), round(b[1][0], 2), round(b[1][1], 2)))


def _near(a, b, tol):
    return all(abs(x - y) <= tol for x, y in zip(a, b))


def change_fails(spec, m, base):
    """The checks an edit must pass: what the prompt asked to change, in the numbers. [] = done."""
    fails = []
    for c in spec.get("change", []):
        k, cat = c["kind"], c["cat"]
        v = cat_value(m["cats"], cat)
        got = (m.get("boxes") or {}).get(cat)
        was = ((base or {}).get("boxes") or {}).get(cat)
        if k == "count":
            if not c.get("min", 0) <= v <= c.get("max", 10 ** 9):
                fails.append(f"{cat} count {v} not in [{c.get('min', 0)}, {c.get('max', 'inf')}]")
        elif k == "area_ratio":
            b = cat_value((base or {}).get("area", {}), cat)
            a = cat_value(m["area"], cat)
            if not (b > 0 and abs(a / b - c["ratio"]) <= c["tol"] * c["ratio"]):
                fails.append(f"{cat} area ratio {a / b if b else 0:.3f} vs {c['ratio']}")
        elif got is None or (k != "positions" and was is None):
            fails.append(f"{cat} positions unreadable")
        elif k == "shifted":
            want = _sorted([(tuple(x + d for x, d in zip(lo, c["by"])), tuple(x + d for x, d in zip(hi, c["by"]))) for lo, hi in was])
            have = _sorted(got)
            if len(have) != len(want) or not all(_near(a[0], b[0], 0.03) and _near(a[1], b[1], 0.03) for a, b in zip(have, want)):
                fails.append(f"{cat} not all moved by {c['by']}")
        elif k == "copies":
            miss = [lo for lo, hi in was if not any(_near(g[0], tuple(x + d for x, d in zip(lo, c["by"])), 0.03) for g in got)]
            if miss or not was:
                fails.append(f"{cat}: {len(miss)} of {len(was)} have no copy at {c['by']}")
        elif k == "positions":
            ctr = sorted((round((lo[0] + hi[0]) / 2, 1), round((lo[1] + hi[1]) / 2, 1)) for lo, hi in got)
            want = sorted((round(x, 1), round(y, 1)) for x, y in c["xy"])
            if len(ctr) != len(want) or not all(_near(a, b, c.get("tol", 0.25)) for a, b in zip(ctr, want)):
                fails.append(f"{cat} at {ctr[:6]} not {want[:6]}")
    return fails


def total(comp):
    w = {k: WEIGHTS[k] for k, v in comp.items() if v is not None}
    s = sum(w.values())
    return sum(comp[k] * w[k] for k in w) / s if s else 0.0


# ------------------------------------------------------------------ one prompt
def failed_row(p, err, t_wall):
    comp = {k: 0.0 for k in ("valid", "counts", "geometry", "clash", "ifc", "ids")}
    for k, v in (("geometry", not p["spec"].get("geometry")), ("clash", not p["spec"].get("clash")), ("ids", not p["spec"].get("ids"))):
        if v:
            comp[k] = None
    return {"id": p["id"], "group": p["group"], "score": 0.0, "passed": False, "components": comp,
            "failures": [err], "error": err, "time_s": round(t_wall, 2), "tokens_in": None, "tokens_out": None}


def run_prompt(exe, p, resp, work, live=None):
    """live: dict(profile, budget) for a paid run; None replays the recorded `resp`."""
    t0 = time.perf_counter()
    work = Path(work)
    work.mkdir(parents=True, exist_ok=True)
    out = work / "out.ddc"
    base_proj = None
    spec = p["spec"]
    tok_in = tok_out = None
    if live:
        proj = []
        if p["setup"]:
            base_proj = work / "base.ddc"
            ok, err, _ = batch(exe, p["setup"], base_proj, work, "setup")
            if not ok:
                return failed_row(p, f"setup failed: {err}", time.perf_counter() - t0)
            proj = ["--project", base_proj]
        j, code, secs, raw = ddc(exe, "ai", p["prompt"], "--profile", live["profile"], "--apply", "--out", out,
                                 "--budget-usd", live["budget"], *proj, timeout=1800)
        tok_in, tok_out = find_key(j, "tokens_in"), find_key(j, "tokens_out")
        ok, err = out.is_file(), None if out.is_file() else (raw[-300:] or f"exit {code}")
    else:
        if resp is None:
            return failed_row(p, "no recorded response for this prompt", time.perf_counter() - t0)
        ok, err, secs = batch(exe, p["setup"] + resp["calls"], out, work, "main")
        u = resp.get("usage") or {}
        tok_in, tok_out = u.get("input_tokens"), u.get("output_tokens")
    if not ok:
        return failed_row(p, f"model not built: {err}", time.perf_counter() - t0)
    base = None
    if spec.get("rel") or spec.get("change"):
        base_proj = work / "base.ddc"
        if not base_proj.is_file():
            batch(exe, p["setup"], base_proj, work, "setup")
        base = measure(exe, base_proj, spec, work) if base_proj.is_file() else None
    m = measure(exe, out, spec, work)
    ifc, ifc_how, ifc_detail = ifc_check(exe, out, work, spec.get("ifc_storeys_min") or 0)
    m["raw"]["ifc"] = ifc_detail
    ids, ids_raw = ids_check(exe, out, spec["ids"]) if spec.get("ids") else (None, None)
    if ids_raw is not None:
        m["raw"]["ids"] = ids_raw
    comp, fails = score_measures(spec, m, base, ifc, ids)
    s = total(comp)
    if comp.get("change") == 0.0:
        s = 0.0  # an edit that did not make the asked change is no partial success
    return {"id": p["id"], "group": p["group"], "score": round(s, 4), "passed": not fails, "components": comp,
            "failures": fails, "error": None, "time_s": round(secs, 2), "tokens_in": tok_in, "tokens_out": tok_out,
            "ifc_validator": ifc_how,
            **({"raw": m["raw"]} if os.environ.get("T2B_RAW") else {})}


def find_key(o, key):
    if isinstance(o, dict):
        if key in o:
            return o[key]
        for v in o.values():
            r = find_key(v, key)
            if r is not None:
                return r
    elif isinstance(o, list):
        for v in o:
            r = find_key(v, key)
            if r is not None:
                return r
    return None


# ------------------------------------------------------------------ suite
def summarize(rows):
    def mean(xs):
        return round(sum(xs) / len(xs), 4) if xs else None
    groups = {}
    for r in rows:
        groups.setdefault(r["group"], []).append(r)
    ti = [r["tokens_in"] for r in rows if r["tokens_in"] is not None]
    to = [r["tokens_out"] for r in rows if r["tokens_out"] is not None]
    return {"prompts": len(rows), "score_mean": mean([r["score"] for r in rows]),
            "pass_rate": mean([1.0 if r["passed"] else 0.0 for r in rows]),
            "by_group": {g: {"score_mean": mean([r["score"] for r in v]), "pass_rate": mean([1.0 if r["passed"] else 0.0 for r in v]), "n": len(v)} for g, v in sorted(groups.items())},
            "time_total_s": round(sum(r["time_s"] for r in rows), 2),
            "ifc_validators": sorted({r.get("ifc_validator") or "none" for r in rows}),
            "tokens_in": sum(ti) if ti else None, "tokens_out": sum(to) if to else None}


def ddc_version(exe):
    try:
        return subprocess.run([*cmd_of(exe), "--version"], capture_output=True, text=True, timeout=60).stdout.strip()
    except (OSError, subprocess.TimeoutExpired):
        return None


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--ddc", required=True, help="path to the ddc CLI")
    ap.add_argument("--model", default="reference", help="cassette name in cassettes/ (offline)")
    ap.add_argument("--only", help="comma list of prompt ids")
    ap.add_argument("--results", default=str(HERE / "results"))
    ap.add_argument("--live", action="store_true", help="PAID: ask a real model through `ddc ai`")
    ap.add_argument("--profile", help="live: connection profile file or id")
    ap.add_argument("--budget-usd", type=float, help="live: spend limit per prompt")
    ap.add_argument("--label", help="live: model name shown on the leaderboard")
    ap.add_argument("--yes-paid", action="store_true", help="live: confirm that real money is spent")
    ap.add_argument("--min-score", type=float, help="offline: exit 1 when the mean score is lower (CI gate)")
    a = ap.parse_args(argv)
    suite = json.loads((HERE / "suite" / "prompts.json").read_text(encoding="utf-8"))
    prompts = suite["prompts"]
    if a.only:
        want = set(a.only.split(","))
        prompts = [p for p in prompts if p["id"] in want]
    live = None
    if a.live:
        if os.environ.get("T2B_LIVE") != "1" or not a.yes_paid or not a.profile or not a.budget_usd or not a.label:
            sys.exit("live mode spends money: set T2B_LIVE=1 and pass --yes-paid --profile --budget-usd --label")
        live = {"profile": a.profile, "budget": a.budget_usd}
        meta = {"model": a.label, "kind": "live", "mode": "live"}
        cas = {}
    else:
        c = json.loads((HERE / "cassettes" / f"{a.model}.json").read_text(encoding="utf-8"))
        meta = {"model": c["model"], "kind": c["kind"], "mode": "offline", "note": c.get("note")}
        cas = c["responses"]
    tmp = Path(tempfile.mkdtemp(prefix="t2b-"))
    rows = []
    try:
        for p in prompts:
            r = run_prompt(a.ddc, p, cas.get(p["id"]), tmp / p["id"], live)
            rows.append(r)
            print(f"{p['id']} {'ok  ' if r['passed'] else 'FAIL'} {r['score']:.2f}  {'; '.join(r['failures'])[:150]}", flush=True)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    doc = {"schema": RESULTS_SCHEMA, "suite": suite["suite"], "ddc": ddc_version(a.ddc), **meta,
           "summary": summarize(rows), "prompts": rows}
    res = Path(a.results)
    res.mkdir(parents=True, exist_ok=True)
    name = re.sub(r"[^A-Za-z0-9_.-]+", "_", meta["model"]) + ".json"
    (res / name).write_text(json.dumps(doc, indent=1) + "\n", encoding="utf-8")
    s = doc["summary"]
    print(f"{meta['model']}: mean score {s['score_mean']}, pass rate {s['pass_rate']}, {s['time_total_s']} s -> {res / name}")
    if a.min_score is not None and (s["score_mean"] or 0) < a.min_score:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
