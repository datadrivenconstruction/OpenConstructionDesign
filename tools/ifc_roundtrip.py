# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""IFC round trip against an independent reader (IfcOpenShell).

  fetch   --cache DIR                       download the corpus of tools/ifc_corpus/manifest.json
  compare A.ifc B.ifc [--geom]              print the preservation metrics of B against A
  run     --cache DIR --ddc BIN --out DIR   import -> export -> re-import every file, append the
          [--ledger F] [--baseline F]       ledger, fail when a metric falls below the baseline
          [--update-baseline | --update-baseline-to F]

Every metric is the share (0..1) of what A holds that B keeps: entity counts per class, GlobalIds
of objects and of relations,
property values, quantity values, spatial containment, aggregation, materials, openings and fills,
and per product the world bounding box and mesh volume within tolerance.
"""
import argparse
import hashlib
import json
import math
import os
import subprocess
import sys
import time
import urllib.parse
import urllib.request
from collections import Counter

HERE = os.path.dirname(os.path.abspath(__file__))
MANIFEST = os.path.join(HERE, "ifc_corpus", "manifest.json")
BASELINE = os.path.join(HERE, "ifc_corpus", "baseline.json")
SCHEMA_FLAG = {"IFC2X3": "ifc2x3", "IFC4": "ifc4", "IFC4X3": "ifc4x3"}
BBOX_ABS = 0.002  # metres
REL = 0.01
EPS = 1e-9


def blob_sha(data):
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()


def fetch(cache):
    man = json.load(open(MANIFEST, encoding="utf-8"))
    os.makedirs(cache, exist_ok=True)
    out = []
    for f in man["files"]:
        dst = os.path.join(cache, f["id"] + ".ifc")
        if os.path.exists(dst) and blob_sha(open(dst, "rb").read()).startswith(f["blob"]):
            out.append((f, dst))
            continue
        s = man["sources"][f["src"]]
        url = "https://raw.githubusercontent.com/%s/%s/%s" % (
            s["repo"], s["commit"], urllib.parse.quote(f["path"]))
        data = urllib.request.urlopen(url, timeout=60).read()
        got = blob_sha(data)
        if not got.startswith(f["blob"]):
            sys.exit("%s: blob %s, manifest says %s" % (f["id"], got[:12], f["blob"]))
        open(dst, "wb").write(data)
        out.append((f, dst))
    return out


# ---- facts read with IfcOpenShell -------------------------------------------------------------

def _val(v):
    if v is None:
        return None
    if hasattr(v, "wrappedValue"):
        v = v.wrappedValue
    if isinstance(v, bool) or isinstance(v, str):
        return v
    if isinstance(v, (int, float)):
        return float(v)
    if isinstance(v, (list, tuple)):
        return tuple(_val(x) for x in v)
    if hasattr(v, "is_a"):
        return v.is_a()
    return str(v)


def _same(a, b):
    if isinstance(a, float) and isinstance(b, float):
        return abs(a - b) <= max(1e-6, 1e-6 * max(abs(a), abs(b)))
    if isinstance(a, tuple) and isinstance(b, tuple):
        return len(a) == len(b) and all(_same(x, y) for x, y in zip(a, b))
    if isinstance(a, str) and isinstance(b, str):
        return a.strip() == b.strip()
    return a == b


def facts(path, geom=False):
    import ifcopenshell
    import ifcopenshell.util.element as ue

    f = ifcopenshell.open(path)
    schema = f.schema.upper()
    import ifcopenshell.util.unit as uu

    scale = {q: uu.calculate_unit_scale(f, u) for q, u in (
        ("IfcQuantityLength", "LENGTHUNIT"), ("IfcQuantityArea", "AREAUNIT"),
        ("IfcQuantityVolume", "VOLUMEUNIT"))}
    prods = {p.GlobalId: p for p in f.by_type("IfcProduct")}
    roots = {r.GlobalId: r.is_a() for r in f.by_type("IfcObjectDefinition")}
    rels = {r.GlobalId: r.is_a() for r in f.by_type("IfcRelationship")}
    counts = Counter(r.is_a() for r in f.by_type("IfcRoot"))
    for c in ("IfcMaterial", "IfcPropertySingleValue", "IfcPhysicalSimpleQuantity",
              "IfcMaterialLayer", "IfcMaterialProfile", "IfcMaterialConstituent"):
        try:
            counts[c] = len(f.by_type(c))
        except RuntimeError:
            pass
    props, qtos, cont, agg, mats, voids, fills = {}, {}, {}, {}, {}, {}, {}
    for g, p in prods.items():
        for pn, ps in ue.get_psets(p, psets_only=True).items():
            for k, v in ps.items():
                if k != "id":
                    props[(g, pn, k)] = _val(v)
        for r in getattr(p, "IsDefinedBy", None) or ():
            q = getattr(r, "RelatingPropertyDefinition", None)
            if q is None or not q.is_a("IfcElementQuantity"):
                continue
            for x in q.Quantities or ():
                if not x.is_a("IfcPhysicalSimpleQuantity"):
                    continue
                # in SI, so that a file in millimetres compares with one in metres
                k = scale.get(x.is_a(), 1.0)
                qtos[(g, q.Name, x.Name)] = float(x[3]) * k
        c = ue.get_container(p)
        if c is not None:
            cont[g] = c.GlobalId
        a = ue.get_aggregate(p)
        if a is not None:
            agg[g] = a.GlobalId
        ms = ue.get_materials(p)
        if ms:
            mats[g] = tuple(sorted((m.Name or "") for m in ms))
        for r in getattr(p, "HasOpenings", None) or ():
            voids.setdefault(g, set()).add(r.RelatedOpeningElement.GlobalId)
        for r in getattr(p, "HasFillings", None) or ():
            fills.setdefault(g, set()).add(r.RelatedBuildingElement.GlobalId)
    boxes = mesh_facts(f) if geom else {}
    return dict(schema=schema, roots=roots, rels=rels, counts=counts, props=props, qtos=qtos,
                cont=cont, agg=agg, mats=mats, voids=voids, fills=fills, geom=boxes)


def mesh_facts(f):
    import ifcopenshell.geom

    s = ifcopenshell.geom.settings()
    s.set("use-world-coords", True)
    out = {}
    it = ifcopenshell.geom.iterator(s, f, max(1, os.cpu_count() or 1))
    if not it.initialize():
        return out
    while True:
        sh = it.get()
        v = sh.geometry.verts
        t = sh.geometry.faces
        if v:
            xs, ys, zs = v[0::3], v[1::3], v[2::3]
            vol = 0.0
            for i in range(0, len(t), 3):
                a, b, c = t[i] * 3, t[i + 1] * 3, t[i + 2] * 3
                vol += (v[a] * (v[b + 1] * v[c + 2] - v[b + 2] * v[c + 1])
                        - v[a + 1] * (v[b] * v[c + 2] - v[b + 2] * v[c])
                        + v[a + 2] * (v[b] * v[c + 1] - v[b + 1] * v[c])) / 6.0
            out[sh.guid] = ((min(xs), min(ys), min(zs), max(xs), max(ys), max(zs)), abs(vol))
        if not it.next():
            break
    return out


# ---- comparison --------------------------------------------------------------------------------

def _share(a, b, same=lambda x, y: x == y):
    if not a:
        return 1.0, []
    miss = [k for k, v in a.items() if k not in b or not same(v, b[k])]
    return 1.0 - len(miss) / len(a), miss


def compare(A, B):
    m, lost = {}, {}
    m["guids"], lost["guids"] = _share(A["roots"], B["roots"], lambda x, y: True)
    m["classes"], lost["classes"] = _share(A["roots"], B["roots"])
    m["rel_guids"], lost["rel_guids"] = _share(A["rels"], B["rels"], lambda x, y: True)
    cnt = {k: v for k, v in A["counts"].items() if v}
    m["counts"], lost["counts"] = _share(cnt, B["counts"], lambda x, y: y >= x)
    for k in ("props", "qtos", "cont", "agg", "mats"):
        m[k], lost[k] = _share(A[k], B[k], _same)
    for k in ("voids", "fills"):
        m[k], lost[k] = _share(A[k], B[k], lambda x, y: x <= y)
    if A["geom"]:
        def g_same(x, y):
            (ba, va), (bb, vb) = x, y
            size = max(ba[3] - ba[0], ba[4] - ba[1], ba[5] - ba[2], 1e-9)
            ok_box = all(abs(p - q) <= max(BBOX_ABS, REL * size) for p, q in zip(ba, bb))
            return ok_box and abs(va - vb) <= max(1e-6, REL * max(va, vb))
        m["geom"], lost["geom"] = _share(A["geom"], B["geom"], g_same)
    return {k: round(v, 6) for k, v in m.items()}, lost


def _lost_summary(lost, A):
    out = {}
    for k, keys in lost.items():
        if not keys:
            continue
        if k in ("guids", "classes"):
            c = Counter(A["roots"][g] for g in keys)
        elif k == "rel_guids":
            c = Counter(A["rels"][g] for g in keys)
        elif k == "counts":
            c = Counter({x: A["counts"][x] for x in keys})
        elif k in ("props", "qtos"):
            c = Counter("%s.%s" % (x[1], x[2]) for x in keys)
        else:
            c = Counter(A["roots"].get(g, "?") for g in keys)
        out[k] = dict(c.most_common(8))
    return out


def _schema_of(path):
    head = open(path, "rb").read(4096).decode("latin-1").upper()
    for s in ("IFC4X3", "IFC2X3", "IFC4"):
        if "'%s" % s in head:
            return s
    return "IFC4"


def run(a):
    files = fetch(a.cache)
    os.makedirs(a.out, exist_ok=True)
    base = json.load(open(a.baseline, encoding="utf-8")) if os.path.exists(a.baseline) else {}
    sha = os.environ.get("GITHUB_SHA", "")[:9]
    new_base, worse, rows = {}, [], []
    for f, src in files:
        t0 = time.time()
        flag = SCHEMA_FLAG[_schema_of(src)]
        b = os.path.join(a.out, f["id"] + ".rt1.ifc")
        c = os.path.join(a.out, f["id"] + ".rt2.ifc")
        row = {"file": f["id"], "schema": flag, "sha": sha, "license": "CC-BY-4.0"}
        err = None
        for i, o in ((src, b), (b, c)):
            p = subprocess.run([a.ddc, "open", i, "--export", flag, o, "--quiet"],
                               capture_output=True, text=True, timeout=600)
            if p.returncode != 0 or not os.path.exists(o):
                err = "ddc %s -> %s: exit %d %s" % (os.path.basename(i), os.path.basename(o),
                                                    p.returncode, (p.stderr or "")[-300:])
                break
        if err:
            row["error"] = err
            m, m2, lost = {}, {}, {}
        else:
            FA, FB, FC = facts(src, True), facts(b, True), facts(c, True)
            m, lost = compare(FA, FB)
            m2, _ = compare(FB, FC)
            row["lost"] = _lost_summary(lost, FA)
        row["rt1"] = m
        row["rt2"] = {k: v for k, v in m2.items()}
        row["secs"] = round(time.time() - t0, 1)
        rows.append(row)
        nb = {"rt1." + k: v for k, v in m.items()}
        nb.update({"rt2." + k: v for k, v in m2.items()})
        new_base[f["id"]] = nb
        old = base.get(f["id"], {})
        for k, v in old.items():
            if nb.get(k, 0.0) < v - EPS:
                worse.append("%s %s %.4f < baseline %.4f" % (f["id"], k, nb.get(k, 0.0), v))
        print("%-26s %s %s" % (f["id"], flag, " ".join("%s=%.3f" % kv for kv in sorted(m.items())) or err),
              flush=True)
    if a.ledger:
        with open(a.ledger, "a", encoding="utf-8") as fh:
            for r in rows:
                fh.write(json.dumps(r, sort_keys=True) + "\n")
    for dst in filter(None, (a.baseline if a.update_baseline else None, a.update_baseline_to)):
        with open(dst, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(new_base, fh, indent=1, sort_keys=True)
            fh.write("\n")
    tot = Counter()
    for r in rows:
        for k, v in r["rt1"].items():
            tot[k] += v
    print("mean rt1: " + " ".join("%s=%.3f" % (k, v / len(rows)) for k, v in sorted(tot.items())))
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as fh:
            fh.write("| file | %s |\n" % " | ".join(sorted(tot)))
            fh.write("|---|%s\n" % ("---|" * len(tot)))
            for r in rows:
                fh.write("| %s | %s |\n" % (r["file"], " | ".join(
                    "%.3f" % r["rt1"].get(k, 0.0) for k in sorted(tot))))
    if worse:
        print("\n".join("REGRESSION " + w for w in worse))
        return 1
    if not base and not a.update_baseline:
        print("no baseline: nothing to compare against")
    return 0


def main():
    ap = argparse.ArgumentParser()
    sp = ap.add_subparsers(dest="cmd", required=True)
    p = sp.add_parser("fetch")
    p.add_argument("--cache", required=True)
    p = sp.add_parser("compare")
    p.add_argument("a")
    p.add_argument("b")
    p.add_argument("--geom", action="store_true")
    p = sp.add_parser("run")
    p.add_argument("--cache", required=True)
    p.add_argument("--ddc", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--ledger")
    p.add_argument("--baseline", default=BASELINE)
    p.add_argument("--update-baseline", action="store_true")
    p.add_argument("--update-baseline-to", help="write this run's metrics as a baseline here")
    a = ap.parse_args()
    if a.cmd == "fetch":
        for f, p in fetch(a.cache):
            print(f["id"], p)
        return 0
    if a.cmd == "compare":
        A, B = facts(a.a, a.geom), facts(a.b, a.geom)
        m, lost = compare(A, B)
        print(json.dumps({"metrics": m, "lost": _lost_summary(lost, A)}, indent=1))
        return 0
    return run(a)


if __name__ == "__main__":
    sys.exit(main())
