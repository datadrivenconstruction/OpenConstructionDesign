# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Runs the 8 tasks, then writes one table (table.md) with the measured values behind each problem."""
import collections, json, os, re, shutil, sqlite3, subprocess, sys
from h import BIN, W, P

os.chdir(W)
HERE = os.path.dirname(os.path.abspath(__file__))
out = []


def row(no, what, value):
    out.append(f"| {no} | {what} | {str(value).replace('|', '/').replace(chr(10), ' ')[:900]} |")


def sql(n, q):
    c = sqlite3.connect(n + ".ddc")
    try:
        return c.execute(q).fetchall()
    finally:
        c.close()


def runs(n):
    return [(i, s, [tuple(map(float, t.split())) for t in pts.split(";")], sl, dn) for i, s, pts, sl, dn in sql(n, "select id,system,points,slope,dn from mep_run")]


def ifc(n):
    subprocess.run([BIN, "open", n + ".ddc", "--export", "ifc", n + ".ifc", "--force", "--quiet"], capture_output=True, timeout=180)
    with open(n + ".ifc", encoding="utf8", errors="replace") as f:
        return f.read()


def joints(n):
    return len(re.findall(r"=\s*IFCRELCONNECTSPORTS\(", ifc(n)))


def log(n, pat, tool=None):
    r = []
    if os.path.exists(f"log_{n}.jsonl"):
        with open(f"log_{n}.jsonl", encoding="utf8") as f:
            for l in f:
                d = json.loads(l)
                if re.search(pat, d["title"] or "") and (tool is None or d["tool"] == tool):
                    r.append(d)
    return r


def ans(n, pat, tool=None):
    return " // ".join(f"{'saved' if d['saved'] else 'not saved'}: {d['res'][:170]}" for d in log(n, pat, tool)) or "no such command in the log"


def route(d):
    try:
        j = json.loads(d["res"])
        v = j["variants"][j["chosen"]]
        return f"{'saved' if d['saved'] else 'not saved'} failed={v['failed']} clashes={v['clashes']} z={v['z_min']}..{v['z_max']} runs={v['runs']}"
    except (ValueError, KeyError, TypeError, IndexError):
        return f"{'saved' if d['saved'] else 'not saved'}: {d['res'][:170]}"


def parts(rs):
    """Number of separate pieces: runs joined when an end lies on another run."""
    def dist(p, a, b):
        ab = [b[k] - a[k] for k in range(3)]
        L = sum(x * x for x in ab)
        t = max(0, min(1, sum((p[k] - a[k]) * ab[k] for k in range(3)) / L)) if L else 0
        return sum((p[k] - a[k] - t * ab[k]) ** 2 for k in range(3)) ** .5
    par = list(range(len(rs)))
    def find(i):
        while par[i] != i:
            i = par[i]
        return i
    for i, a in enumerate(rs):
        for j, b in enumerate(rs):
            if i != j and any(dist(e, q[0], q[1]) < .01 for e in (a[2][0], a[2][-1]) for q in zip(b[2], b[2][1:])):
                par[find(i)] = find(j)
    return len({find(i) for i in range(len(rs))})


subprocess.run([BIN, "new", "empty.ddc", "--levels", "3"], check=True, capture_output=True, timeout=120)
for t in "t1 t2 t2b t2c t3 t3b t4 t4b t5 t6 t7 t8".split():
    r = subprocess.run([sys.executable, os.path.join(HERE, t + ".py")], capture_output=True, text=True, encoding="utf8", errors="replace", timeout=900)
    if r.returncode:
        row("-", f"script {t} stopped", r.stderr[-300:])

for n in (f"t{i}" for i in range(1, 9)):
    p = P(n)
    q, c = p.call("run_checks", {}), p.call("clash", {"a": {"cats": ["pipe", "duct"]}, "b": {"cats": ["wall", "slab", "floor", "pipe", "duct", "beam", "column"]}, "tolerance": 0.0})
    fs = q.get("findings", []) if isinstance(q, dict) else []
    t = ifc(n)
    cl = collections.Counter(re.findall(r"=\s*(IFC[A-Z0-9]+)\(", t))
    row("A", f"task {n[1]}", f"runs {len(runs(n))}, devices {sql(n, 'select count(*) from comp')[0][0]}, joints {joints(n)}, clash hits {c.get('total') if isinstance(c, dict) else c}, "
        f"findings {dict(collections.Counter(f['rule'] for f in fs))}, rules run {q.get('rules_ran') if isinstance(q, dict) else q}, ports {cl['IFCDISTRIBUTIONPORT']}, pipe/duct quantity sets {len(re.findall('Qto_(?:Pipe|Duct)Segment', t))}, "
        f"hood {cl['IFCELECTRICAPPLIANCE']}, systems {re.findall(r'IFCDISTRIBUTIONSYSTEM[(][^;]*?[.]([A-Z]+)[.][)];', t)}")

# problem 2: one move per device, each on a fresh copy
for n in (f"t{i}" for i in range(1, 9)):
    for (c,) in sql(n, "select id from comp")[:12]:
        m = n + "m"
        shutil.copy(n + ".ddc", m + ".ddc")
        j0, p = joints(n), P(m)
        p.call("move_elements", {"title": "mv", "target": {"refs": [f"comp:{c}"]}, "by": [0.2, 0.0]})
        row(2, f"task {n[1]} move comp:{c} by 0.2 m", f"joints {j0} -> {joints(m)}, {'saved' if p.last.get('saved') else 'not saved'}: {json.dumps(p.last.get('result'), ensure_ascii=False)[:130]}")

r1 = runs("t1")
row(1, "task 1: farthest point outside the 10 x 8 house, m", round(max([max(-x, x - 10, -y, y - 8) for r in r1 for x, y, z in r[2]] or [0]), 3))
row(1, "task 1 route answers", " // ".join(route(d) for d in log("t1", "^Heating (flow|return)", "route_mep")))
for s in sorted({r[1] for r in r1}):
    sub = [r for r in r1 if r[1] == s]
    row(4, f"task 1 system {s}: separate pieces (3 floors)", f"{parts(sub)}; vertical z ranges {sorted((round(min(a[2], b[2]), 2), round(max(a[2], b[2]), 2)) for r in sub for a, b in zip(r[2], r[2][1:]) if abs(a[2] - b[2]) > .3)}")
for n, c in (("t2", "ceiling 2.60"), ("t7", "room 3.5 high"), ("t3", "unit at 2.70"), ("t5", "unit at 2.30")):
    row(5, f"task {n[1]} lowest point per system, m ({c})", {s: round(min(p[2] for r in runs(n) if r[1] == s for p in r[2]), 2) for s in sorted({r[1] for r in runs(n)})})
row(5, "task 2 routes", " // ".join(route(d) for d in log("t2", ".", "route_mep")))
row(6, "task 2 WC extract", " // ".join(route(d) for d in log("t2", "^(Extract|Extract via return|WC extract|Plenum)$", "route_mep")))
row(6, "task 3 chiller flow, no targets given", " // ".join(route(d) for d in log("t3", "^CHW flow$", "route_mep")))
row(6, "all routes saved although a target failed", [(n, d["title"], route(d)) for n in (f"t{i}" for i in range(1, 9)) for d in log(n, ".", "route_mep") if d["saved"] and "failed=[]" not in route(d)])
row(7, "task 6 run systems", sql("t6", "select r.id,s.name from mep_run r join mep_system s on s.id=r.system"))
row(7, "task 6 expansion", ans("t6", "^expansion$"))
row(8, "task 5 (system, dn, outside size)", sql("t5", "select s.name,r.dn,r.w,r.material from mep_run r join mep_system s on s.id=r.system"))
row(8, "task 5 routes", " // ".join(f"asked {d['args'].get('size_mm')}: {route(d)}" for d in log("t5", ".", "route_mep")))
row(9, "task 6 pump", ans("t6", "^(to pump|mate)$"))
p = P("t1x", "t1.ddc")
p.call("place_fixtures", {"title": "R", "level": 1, "items": [{"family": "Radiator", "type": "1000x500", "at": [3, .15]}]})
row(10, "place Radiator", ans("t1x", "^R$"))
row(11, "refrigerant family / route", ans("t5", "^(Indoor|Ref)$"))
for f in ("Fan Coil Unit", "Air Handling Unit", "Centrifugal Pump"):
    j = json.dumps(p.call("family_read", {"name": f}), ensure_ascii=False)
    row(12, f + " connectors", re.findall(r"connector (\w+ \w+ \w+)", j))
for f in ("heat pump", "manifold", "buffer", "expansion vessel", "split", "damper"):
    j = p.call("family_find", {"query": f})
    row(12, f"library search: {f}", [x.get("name") for x in j.get("families", [])][:6] if isinstance(j, dict) else j)
row(13, "values", "see rows A")
row(14, "task 8 units", ans("t8", "^(Units|Text|w)$"))
row(14, "task 8 sizes in inches", sorted({(a, round((b or 0) / .0254, 2), round((c or 0) / .0254, 2)) for a, b, c in sql("t8", "select shape,w,h from mep_run")}))
row(15, "task 2 plenum text", ans("t2", "^(Plenum|Supply|Extract)$"))
row(15, "task 1 'same place' findings", sum("same place" in json.dumps(f) for f in (P("t1").call("run_checks", {}) or {}).get("findings", [])))
with open("table.md", "w", encoding="utf8") as f:
    f.write("| problem | what was measured | value |\n|---|---|---|\n" + "\n".join(out) + "\n")
print("rows", len(out))
