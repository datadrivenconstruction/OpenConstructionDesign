#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Publishing time of a storey of gable houses, programs in turn on one machine.
storey_time.py <rounds> <folder> <label=program> ...
Models: `cut` = 9 m walls under a roof at 1.2 m (they are cut to it), `clear` = the same walls and
roofs with the roofs above the walls (nothing to cut), `empty` = no houses."""
import json, os, statistics, subprocess, sys, time

ROUNDS, DIR = int(sys.argv[1]), sys.argv[2]
PROGRAMS = dict(a.split("=", 1) for a in sys.argv[3:])
CASES = [("empty", 0), ("cut", 10), ("clear", 10), ("cut", 40), ("clear", 40)]
os.makedirs(DIR, exist_ok=True)


def model(kind, n):
    layers = [("Plaster", 0.02), ("Concrete", 0.24), ("Plaster", 0.02)]
    kind_of = {"title": "t", "cat": "wall", "name": "W3", "layers": [{"material": m, "thickness": t} for m, t in layers]}
    walls, roofs, windows = [], [], []
    for i in range(n):
        x, y = (i % 5) * 9, (i // 5) * 14
        r = [[x, y], [x + 6, y], [x + 6, y + 10], [x, y + 10]]
        walls += [{"a": r[k], "b": r[(k + 1) % 4], "height": 9, "type": "W3"} for k in range(4)]
        roofs.append({"ring": r, "slope": 45, "offset": 1.2 if kind == "cut" else 10, "overhang": 0.3})
        windows += [{"wall": f"wall:{4 * i + k}", "along": s, "width": 0.9, "height": 1.2, "sill": 0.9} for k in (1, 3) for s in (1.5, 3.6)]
    call = lambda tool, **a: {"tool": tool, "args": {"title": "step", **a}}
    return [
        [{"tool": "create_type", "args": kind_of}],
        [call("create_elements", cat="wall", items=walls), call("create_elements", cat="roof", items=roofs),
         call("update_elements", target={"filter": "category=roof"}, set={"form": "gable 45"})],
        [call("create_elements", cat="window", items=windows)],
    ]


def run(exe, *a):
    t = time.perf_counter()
    p = subprocess.run([exe, *a], stdin=subprocess.DEVNULL, capture_output=True, text=True, encoding="utf-8", errors="replace")
    d = time.perf_counter() - t
    if p.returncode:
        sys.exit(f"error: {' '.join(a)[:200]}: exit {p.returncode}\n{(p.stdout + p.stderr)[-1500:]}")
    return d, p.stderr


files = {}
for label, exe in PROGRAMS.items():
    for kind, n in CASES:
        cur = f"{DIR}/{label}_{kind}{n}.new.ddc"
        run(exe, "new", cur, "--force")
        t = 0
        for i, calls in enumerate(model(kind, n) if n else []):
            j, out = f"{DIR}/calls.json", f"{DIR}/{label}_{kind}{n}.{i}.ddc"
            json.dump(calls, open(j, "w"))
            t += run(exe, "tool", "--batch", j, "--project", cur, "--out", out, "--force")[0]
            cur = out
        files[label, kind, n] = cur
        print(f"MADE {label} {kind} {n} houses in {t:.2f} s", flush=True)

times = {}
for r in range(ROUNDS + 1):  # round 0 warms the file cache and is not counted
    order = list(PROGRAMS.items())
    for kind, n in CASES:
        for label, exe in order if r % 2 else order[::-1]:
            d, err = run(exe, "publish", files[label, kind, n], "--out", f"{DIR}/t.ddcrev", "--force")
            print(f"PUBLISH round {r} {kind} {n} houses {label} {d:.3f} s", flush=True)
            if r:
                times.setdefault((kind, n, label), []).append(d)
            lines = [l.split() for l in err.splitlines() if l.startswith(("APPLY ", "CUT "))]
            for what in ("APPLY", "CUT"):
                of = [l for l in lines if l[0] == what]
                if of and r:
                    ns = sum(int(l[1]) for l in of)
                    print(f"  {what} calls {len(of)}, different bodies {len({l[2] for l in of})}, {ns / 1e6:.1f} ms in all", flush=True)
for (kind, n, label), t in times.items():
    print(f"RESULT {kind} {n} houses {label}: median {statistics.median(t):.3f} s, min {min(t):.3f}, max {max(t):.3f}, runs {len(t)}")
