# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Runs the kernel trial and counts what came out.

run.py run OUT.jsonl [--spoil drop|shift] [--jobs N] -- PROGRAM [ARGS]
run.py table MAIN.jsonl [--again X.jsonl] [--drop X.jsonl] [--shift X.jsonl] [--other NAME=X.jsonl ...]
run.py lock OLD_REPO_LOCK TRIAL_LOCK
"""
import argparse
import json
import queue
import subprocess
import sys
import threading
import tomllib
from collections import Counter, defaultdict

SILENCE = 120  # seconds without a line: the case hangs
SLOW = 5000
KERNEL = "492a14fd0cd6528f430eaff9c80067c4f86f1c549cd4434722d75b4eb05092a9"  # checksum of the package that was read


def shard(cmd, first, end, spoil, put):
    while first < end:
        p = subprocess.Popen(cmd + [str(first), str(end)] + ([spoil] if spoil else []), stdout=subprocess.PIPE, text=True, encoding="utf-8")
        q = queue.Queue()
        threading.Thread(target=lambda p=p, q=q: ([q.put(s) for s in p.stdout], q.put(None)), daemon=True).start()
        at, out = first, None
        while True:
            try:
                s = q.get(timeout=SILENCE)
            except queue.Empty:
                p.kill()
                out = "HANG"
                break
            if s is None:
                if p.wait() != 0 or first < end:
                    out = "CRASH"
                break
            if s.startswith("> "):
                at = int(s[2:])
            elif s.startswith("{"):
                try:
                    put(json.loads(s))
                except ValueError:
                    put({"i": at, "out": "CRASH", "why": "unreadable: " + s[:200]})
                first = at + 1
        p.wait()
        if first < end:
            first = max(at, first)
            put({"i": first, "out": out, "why": f"exit {p.returncode}"})
            first += 1


def run(a):
    n = int(subprocess.run(a.cmd, capture_output=True, text=True, check=True).stdout)
    lines, lock, step = {}, threading.Lock(), 25
    todo = queue.Queue()
    for i in range(0, n, step):
        todo.put(i)

    def put(r):
        with lock:
            lines[r["i"]] = r

    def work():
        while True:
            try:
                i = todo.get_nowait()
            except queue.Empty:
                return
            shard(a.cmd, i, min(n, i + step), a.spoil, put)

    ts = [threading.Thread(target=work) for _ in range(a.jobs)]
    [t.start() for t in ts]
    [t.join() for t in ts]
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        for i in range(n):
            f.write(json.dumps(lines.get(i, {"i": i, "out": "MISSING"})) + "\n")
    print(n, "cases:", dict(Counter(r["out"] for r in lines.values())))
    if len(lines) != n:
        sys.exit("cases without a line")


def load(p):
    with open(p, encoding="utf-8") as f:
        return [json.loads(s) for s in f]


def table(a):
    rows, bad = load(a.main), []
    groups = defaultdict(list)
    last = "?"
    for r in rows:
        # a case that took the process down has no group: it stands between its neighbours
        last = r.setdefault("group", last)
        groups[last].append(r)
    groups["all"] = rows
    print("| exact kernel | cases | right | says no | wrong without error | wrong after our check | and after the mesh volume | right but turned down | panic | hang, crash | over 5 s |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")

    def wrong(r):
        return r["out"] == "WRONG"

    def passed(r):
        return not r.get("no")

    def both(r):
        # where our mesh road gives nothing to compare with, only the first check stands
        return passed(r) and r.get("agree", True)

    for g, rs in groups.items():
        c = Counter(r["out"] for r in rs)
        cells = [len(rs), c["right"], c["unsupported"] + c["refused"], c["WRONG"], sum(wrong(r) and passed(r) for r in rs), sum(wrong(r) and both(r) for r in rs)]
        cells += [sum(r["out"] == "right" and not both(r) for r in rs), c["PANIC"], c["HANG"] + c["CRASH"] + c["MISSING"], sum(r.get("ms", 0) > SLOW for r in rs)]
        print(f"| {g} | " + " | ".join(map(str, cells)) + " |")
    print("\n| our mesh boolean | cases | right within its facets | says no | wrong without error | panic |")
    print("|---|---|---|---|---|---|")
    for g, rs in groups.items():
        c = Counter(r["mesh"] for r in rs if r.get("mesh", "none") != "none")
        if c:
            print(f"| {g} | {sum(c.values())} | {c['right']} | {c['refused']} | {c['WRONG']} | {c['panic']} |")
    ms = sorted(r["ms"] for r in rows if "ms" in r)
    if ms:
        print(f"\nTime of a body: median {ms[len(ms) // 2]} ms, 99 of 100 under {ms[len(ms) * 99 // 100]} ms, longest {ms[-1]} ms.")

    oracle = [r for r in rows if "oracle" in r]
    print(f"\nFormulas and quadrature disagree in {len(oracle)} cases.")
    bad += [f"oracle: {r['name']}: {r['oracle']}" for r in oracle]
    for name, path in (("last tool left out", a.drop), ("body shifted", a.shift)):
        if not path:
            continue
        s = [r for r in load(path) if r.get("group") in ("hostile", "random") and r["out"] in ("right", "WRONG") and r.get("vol", 1) > 0]
        found = sum(r["out"] == "WRONG" for r in s)
        caught = sum(bool(r.get("no")) or r.get("agree") is False for r in s)
        print(f"Fault put in, {name}: truth finds {found} of {len(s)}, our acceptance check {caught}.")
        missed = [r["name"] for r in s if r["out"] == "right"]
        print("  not found:", "; ".join(missed[:15]) or "none")
        if not s or found < 0.97 * len(s):
            bad.append(f"the truth misses faults put in: {name}")
    others = ([("again", a.again)] if a.again else []) + [o.split("=", 1) for o in a.other]
    for name, path in others:
        o = load(path)
        if len(o) != len(rows):
            bad.append(f"{name}: {len(o)} cases for {len(rows)}")
            continue
        pairs = [(x, y) for x, y in zip(rows, o) if "vol" in x and "vol" in y]
        verdict = [f"{x.get('name')}: {x['out']}/{y['out']}" for x, y in zip(rows, o) if x["out"] != y["out"]]
        faces = sum(x["faces"] != y["faces"] for x, y in pairs)
        tris = sum(x["tris"] != y["tris"] for x, y in pairs)
        off = max((abs(x["vol"] - y["vol"]) / max(abs(x["vol"]), 1e-3) for x, y in pairs), default=0)
        same = sum(x["bits"] == y["bits"] for x, y in pairs)
        print(f"\nAgainst {name}: {same} of {len(pairs)} bodies the same bit for bit; {len(verdict)} other outcomes, {faces} other face counts, {tris} other triangle counts, volume at most {off:.1e} apart.")
        for v in verdict[:20]:
            print("-", v)
    for title, pick in (
        ("Wrong without error", wrong),
        ("Panic, hang, crash", lambda r: r["out"] in ("PANIC", "HANG", "CRASH", "MISSING")),
        ("Right but turned down", lambda r: r["out"] == "right" and not both(r)),
        ("Says no", lambda r: r["out"] in ("unsupported", "refused")),
        ("Our mesh boolean wrong or stopped", lambda r: r.get("mesh") in ("WRONG", "refused", "panic")),
    ):
        rs = [r for r in rows if pick(r)]
        print(f"\n### {title}: {len(rs)}\n")
        for r in rs[:80]:
            why = r.get("mesh_why") if title.startswith("Our mesh") else r.get("why") or r.get("no") or f"agrees with the mesh: {r.get('agree')}"
            seen = f" [our check: {r.get('no') or ('mesh volume differs' if r.get('agree') is False else 'PASSED')}]" if wrong(r) and title.startswith("Wrong") else ""
            print(f"- {r['i']} {r.get('group')}, {r.get('name')}: {why}{seen}")
    left = sum(wrong(r) and both(r) for r in rows)
    if left:
        bad.append(f"{left} wrong bodies pass our acceptance check")
    print("\n### Verdict\n")
    print("\n".join("- " + b for b in bad) or "- no wrong body passes, the proof of the truth holds")
    sys.stdout.flush()
    sys.exit(1 if bad else 0)


def lock(a):
    """Every package of the trial is the kernel, ours, or in the program's own lock file with the same checksum."""

    def read(p):
        with open(p, "rb") as f:
            return {(p["name"], p["version"]): p.get("checksum") for p in tomllib.load(f)["package"]}

    ours, trial = read(a.old), read(a.new)
    bad = []
    for (name, version), sha in trial.items():
        if sha == KERNEL or (sha is None and (name == "kernel-trial" or name.startswith("ddc-"))):
            continue
        if sha is None or ours.get((name, version)) != sha:
            bad.append(f"{name} {version} {sha}")
    print(len(trial), "packages, unknown:", bad or "none")
    if bad or KERNEL not in trial.values():
        sys.exit(1)


def main():
    argv, cmd = sys.argv[1:], []
    if "--" in argv:
        k = argv.index("--")
        argv, cmd = argv[:k], argv[k + 1 :]
    p = argparse.ArgumentParser()
    s = p.add_subparsers(dest="what", required=True)
    r = s.add_parser("run")
    r.add_argument("out")
    r.add_argument("--spoil")
    r.add_argument("--jobs", type=int, default=4)
    t = s.add_parser("table")
    t.add_argument("main")
    t.add_argument("--again")
    t.add_argument("--drop")
    t.add_argument("--shift")
    t.add_argument("--other", action="append", default=[])
    k = s.add_parser("lock")
    k.add_argument("old")
    k.add_argument("new")
    a = p.parse_args(argv)
    a.cmd = cmd
    {"run": run, "table": table, "lock": lock}[a.what](a)


if __name__ == "__main__":
    main()
