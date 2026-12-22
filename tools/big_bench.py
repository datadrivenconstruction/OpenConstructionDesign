# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Benchmark on large imported IFC files (perf.yml, big_import).

  python tools/big_bench.py list
  python tools/big_bench.py run --cases clinic-hvac,gen:services-1m [--before TREE] [--work DIR]

A case is a model of tools/bigfile_bench/models.json (downloaded and checked by sha256, never
committed) or `gen:NAME` (tools/big_cases.py). Each runs in two processes of the release test
`elem::import_bench::imported_file`: `import` (IFC to project) and `view` (reopen and use), then
the stage test of ddc-io. One JSON line per case and tree is appended to bench/big_ledger.jsonl.
With --before both trees are measured in turn on this machine. A phase that fails or runs out
of time is a line with "failed", and the exit code is 1.
"""
import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile

import big_cases

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MANIFEST = os.path.join(ROOT, "tools", "bigfile_bench", "models.json")
SCHEMA = "ddc-perf-ledger/1"
TEST = "elem::import_bench::imported_file"
STAGE_TEST = "open_time_of_a_local_file_per_stage"
HARNESS = os.path.join("crates", "app", "src", "elem", "import_bench.rs")
LINE = re.compile(r"IMPORT-BENCH (\S+) (.*)$")
STAGES = re.compile(r"OPEN-TIME local: .*?\| (parse .*) \| total ([0-9.]+) s")
SOFTWARE_NOTE = "software graphics adapter: the gpu_ figures say nothing about a real GPU"
TABLE = ["ifc_mb", "file_mb", "bytes_per_triangle", "import_ms", "import_plan_ms", "import_commit_ms",
         "import_views_ms", "import_mesh_cache_ms", "save_ms", "reopen_ms", "first_frame_ms",
         "peak_memory_bytes", "orbit_app_p50_ms", "orbit_app_p95_ms", "gpu_orbit_p50_ms",
         "gpu_orbit_p95_ms", "section_move_app_p50_ms", "section_move_app_p95_ms", "snap_p50_ms",
         "snap_p95_ms", "property_of_element_p50_ms", "property_search_ms"]


def models():
    with open(MANIFEST, encoding="utf-8") as f:
        return {m["id"]: m for m in json.load(f)["models"]}


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def download(model, path):
    """Streams `model` to `path`; more bytes than listed or another hash is an error."""
    req = urllib.request.Request(model["url"], headers={"User-Agent": "ddc-bench"})
    left = model["bytes"]
    with urllib.request.urlopen(req, timeout=120) as r, open(path, "wb") as f:
        while block := r.read(1 << 20):
            left -= len(block)
            if left < 0:
                raise SystemExit(f"{model['id']}: the server sends more than {model['bytes']} bytes")
            f.write(block)
    got = sha256(path)
    if got != model["sha256"]:
        raise SystemExit(f"{model['id']}: sha256 {got}, expected {model['sha256']}")


def fetch(model, cache):
    """The IFC file of `model` under `cache`, downloaded into a new empty directory when absent."""
    home = os.path.join(cache, model["id"])
    path = os.path.join(home, "download")
    if not (os.path.exists(path) and sha256(path) == model["sha256"]):
        os.makedirs(cache, exist_ok=True)
        fresh = tempfile.mkdtemp(dir=cache)
        download(model, os.path.join(fresh, "download"))
        shutil.rmtree(home, ignore_errors=True)
        os.rename(fresh, home)
    if "member" not in model:
        return path
    # one named member written to a fixed name: nothing of the archive chooses a path
    ifc = os.path.join(home, "model.ifc")
    with zipfile.ZipFile(path) as z, z.open(model["member"]) as src, open(ifc, "wb") as out:
        shutil.copyfileobj(src, out)
    return ifc


def parse_lines(text):
    """`IMPORT-BENCH key value` lines as a dict; numbers become numbers."""
    out = {}
    for row in text.splitlines():
        m = LINE.search(row)
        if not m:
            continue
        key, value = m.group(1), m.group(2).strip()
        try:
            out[key] = int(value) if value.lstrip("-").isdigit() else float(value)
        except ValueError:
            out[key] = value
    return out


def parse_stages(text):
    """The phases of the ddc-io stage test as import_<phase>_stage_s."""
    m = STAGES.search(text)
    if not m:
        return {}
    out = {f"stage_{k}_s": float(v) for k, v in (p.split() for p in m.group(1).split(" | "))}
    out["stage_total_s"] = float(m.group(2))
    return out


def record(case, figures, ifc_bytes, failed=None):
    """One ledger line of `case` from the figures of both phases."""
    r = {"schema": SCHEMA, "model": case, "unix": int(time.time()), "os": platform.system(),
         "sha": os.environ.get("GITHUB_SHA", "")[:9], "ref": os.environ.get("GITHUB_REF_NAME", ""),
         "run": os.environ.get("GITHUB_RUN_ID", ""), "ifc_mb": round(ifc_bytes / 1e6, 2), **figures}
    if "file_bytes" in r:
        r["file_mb"] = round(r.pop("file_bytes") / 1e6, 2)
        # the drawn total counts every body of the scene; the cache only the imported meshes
        source = "scene" if r.get("triangles_drawn_total") else "mesh cache"
        tris = r.get("triangles_drawn_total") or r.get("triangles_cached")
        if tris:
            r["triangles"], r["triangles_source"] = tris, source
            r["bytes_per_triangle"] = round(r["file_mb"] * 1e6 / tris, 1)
    peaks = [r[k] for k in ("import_peak_memory_bytes", "peak_memory_bytes") if r.get(k)]
    if peaks:
        r["peak_memory_bytes"] = max(peaks)
    if r.get("software_gpu"):
        r["note"] = SOFTWARE_NOTE
    if failed:
        r["failed"] = failed
    return r


def build(tree, package, target):
    """The release test binary of the library of `package` in `tree`."""
    p = subprocess.run(["cargo", "test", "--release", "--locked", "-p", package, "--lib", "--no-run",
                        "--message-format=json-render-diagnostics"], cwd=tree, stdout=subprocess.PIPE,
                       text=True, encoding="utf-8", env={**os.environ, "CARGO_TARGET_DIR": target})
    exes = [m["executable"] for m in map(json.loads, p.stdout.splitlines())
            if m.get("reason") == "compiler-artifact" and m.get("executable")]
    if p.returncode or not exes:
        raise SystemExit(f"build of {package} in {tree} failed")
    return exes[-1]


def run_test(exe, cwd, name, env, timeout):
    """(output, error or None) of one ignored test of a test binary."""
    args = [exe, name, "--ignored", "--nocapture", "--exact" if "::" in name else "--test-threads=1"]
    with tempfile.TemporaryFile("w+", encoding="utf-8", errors="replace") as log:
        try:
            code = subprocess.run(args, cwd=cwd, env={**os.environ, **env}, stdout=log,
                                  stderr=subprocess.STDOUT, timeout=timeout).returncode
            error = f"exit {code}" if code else None
        except subprocess.TimeoutExpired:
            error = f"no result in {timeout / 60:.0f} min"
        log.seek(0)
        text = log.read()
    # a filter that matches nothing exits 0
    if not error and "running 1 test" not in text:
        error = f"{name} did not run"
    return text, error


def measure(case, ifc, tree, exes, timeout):
    """One case on one tree: import, view, stages."""
    app, io = exes
    figures, failed = {}, None
    with tempfile.TemporaryDirectory() as tmp:
        env = {"DDC_IMPORT_IFC": ifc, "DDC_IMPORT_DDC": os.path.join(tmp, "bench.ddc")}
        for phase in ("import", "view"):
            text, error = run_test(app, os.path.join(tree, "crates", "app"), TEST,
                                   {**env, "DDC_IMPORT_PHASE": phase}, timeout)
            got = parse_lines(text)
            figures.update(got)
            if error:
                last = list(got)[-1] if got else "nothing"
                failed = f"{phase}: {error}, last figure {last}"
                print(text[-3000:])
                break
    if io and not failed:
        name = "ifc::import::tests_any::open_time::" + STAGE_TEST
        text, error = run_test(io, os.path.join(tree, "crates", "io"), name, {"DDC_OPEN_TIME_IFC": ifc}, timeout)
        figures.update(parse_stages(text))
        if error:
            figures["stages_failed"] = error
    return record(case, figures, os.path.getsize(ifc), failed)


def overlay(tree):
    """Puts this tree's harness into `tree`, so that a commit from before it can be measured."""
    shutil.copyfile(os.path.join(ROOT, HARNESS), os.path.join(tree, HARNESS))
    mod = os.path.join(tree, os.path.dirname(HARNESS), "mod.rs")
    with open(mod, encoding="utf-8", newline="") as f:
        text = f.read()
    if "mod import_bench;" not in text:
        with open(mod, "a", encoding="utf-8", newline="\n") as f:
            f.write("\n#[cfg(test)]\nmod import_bench;\n")


def median_of(lines):
    """The median of every number over the rounds of one case on one tree."""
    out = dict(lines[-1])
    for k, v in out.items():
        if isinstance(v, (int, float)):
            out[k] = statistics.median(x[k] for x in lines if k in x)
    out["rounds"] = len(lines)
    failed = [x["failed"] for x in lines if x.get("failed")]
    if failed:
        out["failed"] = failed[0]
    return out


def table(case, before, after):
    rows = [f"{case}", f"{'metric':<28} {'before':>14} {'after':>14} {'change':>8}"]
    for k in TABLE:
        b, a = (before or {}).get(k), after.get(k)
        if a is None and b is None:
            continue
        change = f"{(a / b - 1) * 100:+.0f}%" if a is not None and b else "-"
        rows.append(f"{k:<28} {'-' if b is None else b:>14} {'-' if a is None else a:>14} {change:>8}")
    for side, line in (("before", before), ("after", after)):
        if line and line.get("failed"):
            rows.append(f"{side} FAILED {line['failed']}")
    if after.get("note"):
        rows.append(after["note"])
    return "\n".join(rows)


def run(a):
    known = models()
    cases = [c.strip() for c in a.cases.split(",") if c.strip()]
    for c in cases:
        if not (c in known or c.startswith("gen:") and c[4:] in big_cases.CASES):
            raise SystemExit(f"unknown case {c}")
    os.makedirs(a.work, exist_ok=True)
    trees = ([("before", os.path.abspath(a.before))] if a.before else []) + [("after", ROOT)]
    if a.before:
        overlay(trees[0][1])
    exes = {}
    for side, tree in trees:
        # own target dirs: cargo takes both trees for one package and would reuse a binary
        target = os.path.join(ROOT, "target" if side == "after" else "target_before")
        app = build(tree, "ddc-app", target)
        # both builds of one package share the file name: keep this one aside
        kept = os.path.join(a.work, f"{side}-app" + (".exe" if os.name == "nt" else ""))
        shutil.copy2(app, kept)
        io = build(tree, "ddc-io", target)
        kept_io = os.path.join(a.work, f"{side}-io" + (".exe" if os.name == "nt" else ""))
        shutil.copy2(io, kept_io)
        exes[side] = (kept, kept_io)
    bad, text = [], []
    for case in cases:
        if case.startswith("gen:"):
            ifc = os.path.join(a.work, case[4:] + ".ifc")
            written = big_cases.write(case[4:], ifc)
            print(f"{case}: {written}", flush=True)
        else:
            ifc = fetch(known[case], os.path.join(a.work, "models"))
        got = {side: [] for side, _ in trees}
        for _ in range(a.rounds):
            for side, tree in trees:
                line = measure(case, ifc, tree, exes[side], a.timeout_min * 60)
                line["side"] = side
                got[side].append(line)
                print("BIG-LINE " + json.dumps(line, sort_keys=True), flush=True)
                with open(a.ledger, "a", encoding="utf-8", newline="\n") as f:
                    f.write(json.dumps(line, sort_keys=True) + "\n")
        med = {side: median_of(v) for side, v in got.items()}
        text.append(table(case, med.get("before"), med["after"]))
        bad += [f"{case} {side}: {m['failed']}" for side, m in med.items() if m.get("failed")]
        if case.startswith("gen:"):
            os.remove(ifc)
    summary = "\n\n".join(text)
    print(summary)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write("### big imported models\n```\n" + summary + "\n```\n")
    for b in bad:
        print("FAILED " + b)
    return 1 if bad else 0


def main(argv=None):
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("list")
    r = sub.add_parser("run")
    r.add_argument("--cases", required=True)
    r.add_argument("--before", help="a second source tree, measured in turn with this one")
    r.add_argument("--work", default=os.path.join(tempfile.gettempdir(), "ddc_big_bench"))
    r.add_argument("--ledger", default=os.path.join(ROOT, "bench", "big_ledger.jsonl"))
    r.add_argument("--rounds", type=int, default=1)
    r.add_argument("--timeout-min", type=int, default=45, help="per phase of one case")
    a = ap.parse_args(argv)
    if a.cmd == "list":
        for m in models().values():
            print(f"{m['id']:<18} {m['bytes'] / 1e6:7.1f} MB  {m['licence']:<12} {m['attribution']}")
        for name in big_cases.CASES:
            print(f"gen:{name}")
        return 0
    return run(a)


if __name__ == "__main__":
    sys.exit(main())
