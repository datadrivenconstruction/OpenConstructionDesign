# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Benchmark on large imported IFC files (perf.yml, big_import).

  python tools/big_bench.py list
  python tools/big_bench.py run --cases clinic-hvac,gen:services-1m [--before TREE] [--work DIR]

A case is a model of tools/bigfile_bench/models.json (downloaded and checked by sha256, never
committed) or `gen:NAME` (tools/big_cases.py). Each runs in two processes of the release test
`elem::import_bench::imported_file`: `import` (the app's open of an IFC file, then save) and `view`
(reopen and use), then the stage test of ddc-io. Figures are warm (the files were just read);
`--cold` adds one reopen after the file cache is dropped (Linux with passwordless sudo).
One JSON line per case, tree and round goes to bench/big_ledger.jsonl; with --before the two trees
take turns on this machine. Anything that does not finish is a line with "failed" and exit code 1;
a case that cannot fit the disk or memory is a line with "skipped". `close` adds the missing
lines after a job was stopped. `plan` checks the workflow inputs and prints the case list.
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
import threading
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
VIEW_HARNESS = os.path.join("crates", "app", "src", "elem", "import_bench_view.rs")
# an older tree takes the import phase only: the view harness follows this tree's internals
# the view phase is not comparable across trees: off when a before tree is given
VIEW = True
VIEW_STUB = """// SPDX-License-Identifier: AGPL-3.0-only
pub(super) fn view(_: &std::path::Path) {}
"""
LINE = re.compile(r"IMPORT-BENCH (\S+) (.*)$")
STAGES = re.compile(r"OPEN-TIME local: .*?\| (parse .*) \| total ([0-9.]+) s")
SOFTWARE_NOTE = "software graphics adapter: the gpu_ figures say nothing about a real GPU"
GEOMETRY = ["elements", "meshes", "triangles"]
TABLE = GEOMETRY + [
    "ifc_mb", "file_mb", "bytes_per_triangle", "import_ms", "import_read_ms", "import_plan_ms",
    "import_commit_ms", "import_kernel_ms", "import_meshes_ms", "import_prepare_ms", "import_read_peak_bytes",
    "import_plan_peak_bytes", "import_commit_peak_bytes", "import_kernel_peak_bytes", "import_meshes_peak_bytes",
    "import_prepare_peak_bytes", "import_peak_disk_bytes", "save_ms", "reopen_ms", "first_frame_ms",
    "cold_reopen_ms", "cold_first_frame_ms", "import_peak_memory_bytes", "view_peak_no_gpu_bytes",
    "view_peak_memory_bytes", "orbit_app_p50_ms", "orbit_app_p95_ms", "gpu_orbit_p50_ms", "gpu_orbit_p95_ms",
    "section_move_app_p50_ms", "section_move_app_p95_ms", "snap_p50_ms", "snap_p95_ms",
    "property_of_element_p50_ms", "property_search_ms"]
# sizes of the generated files, for the estimate made before they are written
GEN_BYTES = {"services-1m": 28_170_746, "services-10m": 281_665_346, "furniture-100k": 65_490_129,
             "mixed-200m": 200_385_809, "mixed-20m": 20_041_701,
             "building": 5_300_000, "building-5000km": 5_300_000}
# rough upper bounds per byte of IFC: the project is kept in up to three copies
DISK_PER_BYTE, MEMORY_PER_BYTE = 12, 24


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
         "run": os.environ.get("GITHUB_RUN_ID", ""), "ifc_mb": round(ifc_bytes / 1e6, 2), "warm": True,
         **figures}
    if "file_bytes" in r:
        r["file_mb"] = round(r.pop("file_bytes") / 1e6, 2)
        # the drawn total counts every body of the scene; the cache only the imported meshes
        source = "scene" if r.get("triangles_drawn_total") else "mesh cache"
        tris = r.get("triangles_drawn_total") or r.get("triangles_cached")
        if tris is not None:
            r["triangles"], r["triangles_source"] = tris, source
        if tris:
            r["bytes_per_triangle"] = round(r["file_mb"] * 1e6 / tris, 1)
    if r.get("software_gpu"):
        r["note"] = SOFTWARE_NOTE
    if not failed and not r.get("skipped"):
        lost = [k for k in GEOMETRY if not r.get(k)]
        if r.get("unsettled"):
            failed = "view: the frames did not come to rest in 600 s"
        elif r.get("section_failed"):
            failed = "view: no section plane"
        elif r.get("stages_failed"):
            failed = "stages: " + r["stages_failed"]
        elif lost:
            failed = "no " + ", ".join(lost)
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


class DiskPeak:
    """Most bytes the disk of `where` lost while the block ran, sampled: the project, its working
    file, the logs beside them and files without a name."""

    def __init__(self, where, every=0.2):
        self.where, self.every, self.bytes = where, every, 0

    def __enter__(self):
        self.stop = threading.Event()
        self.start = shutil.disk_usage(self.where).used

        def watch():
            while not self.stop.wait(self.every):
                self.bytes = max(self.bytes, shutil.disk_usage(self.where).used - self.start)

        self.thread = threading.Thread(target=watch, daemon=True)
        self.thread.start()
        return self

    def __exit__(self, *_):
        self.stop.set()
        self.thread.join()


def drop_caches():
    """True when the file cache of the machine was emptied."""
    if platform.system() != "Linux":
        return False
    cmd = ["sudo", "-n", "sh", "-c", "sync; echo 3 > /proc/sys/vm/drop_caches"]
    return subprocess.run(cmd).returncode == 0


def measure(case, ifc, tree, exes, timeout, deadline, cold):
    """One case on one tree: import, a cold reopen when asked, view, stages."""
    app, io = exes
    figures, failed = {}, None

    def left():
        return min(timeout, deadline - time.monotonic())

    with tempfile.TemporaryDirectory() as tmp:
        # the program's temporary files land in `tmp` too and go with it
        env = {"DDC_IMPORT_IFC": ifc, "DDC_IMPORT_DDC": os.path.join(tmp, "bench.ddc"),
               "TMPDIR": tmp, "TEMP": tmp, "TMP": tmp}
        for phase in ("import", "cold", "view") if VIEW else ("import",):
            if phase == "cold" and not (cold and drop_caches()):
                continue
            if left() <= 0:
                failed = f"{phase}: the time budget of the run is used up"
                break
            with DiskPeak(tmp) as disk:
                text, error = run_test(app, os.path.join(tree, "crates", "app"), TEST,
                                       {**env, "DDC_IMPORT_PHASE": "view" if phase == "cold" else phase}, left())
            got = parse_lines(text)
            if phase == "import":
                got["import_peak_disk_bytes"] = disk.bytes
            if phase == "cold":
                got = {f"cold_{k}": got[k] for k in ("reopen_model_ms", "reopen_ms", "first_frame_ms") if k in got}
            figures.update(got)
            if error:
                last = list(got)[-1] if got else "nothing"
                failed = f"{phase}: {error}, last figure {last}"
                print(text[-3000:])
                break
    if io and not failed:
        name = "ifc::import::tests_any::open_time::" + STAGE_TEST
        if left() <= 0:
            figures["stages_failed"] = "the time budget of the run is used up"
        else:
            text, error = run_test(io, os.path.join(tree, "crates", "io"), name, {"DDC_OPEN_TIME_IFC": ifc}, left())
            figures.update(parse_stages(text))
            if error or "stage_total_s" not in figures:
                figures["stages_failed"] = error or "no stage line"
    return record(case, figures, os.path.getsize(ifc), failed)


def free_memory():
    """Bytes a new process may take, or None where the system does not say."""
    try:
        with open("/proc/meminfo", encoding="ascii") as f:
            return next(int(row.split()[1]) * 1024 for row in f if row.startswith("MemAvailable:"))
    except (OSError, StopIteration):
        return None


def too_big(ifc_bytes, work, disk=None, memory=None):
    """Why a file of `ifc_bytes` cannot fit this machine, or None."""
    disk = shutil.disk_usage(work).free if disk is None else disk
    memory = free_memory() if memory is None else memory
    for what, per_byte, have in (("disk", DISK_PER_BYTE, disk), ("memory", MEMORY_PER_BYTE, memory)):
        if have is not None and ifc_bytes * per_byte > have:
            return f"{what}: about {ifc_bytes * per_byte / 1e9:.1f} GB needed (estimate), {have / 1e9:.1f} GB free"
    return None


def overlay(tree):
    """Puts this tree's harness into `tree`, so that a commit from before it can be measured."""
    shutil.copyfile(os.path.join(ROOT, HARNESS), os.path.join(tree, HARNESS))
    with open(os.path.join(tree, VIEW_HARNESS), "w", encoding="utf-8", newline="\n") as f:
        f.write(VIEW_STUB)
    mod = os.path.join(tree, os.path.dirname(HARNESS), "mod.rs")
    with open(mod, encoding="utf-8", newline="") as f:
        text = f.read()
    if "mod import_bench;" not in text:
        with open(mod, "a", encoding="utf-8", newline="\n") as f:
            f.write("\n#[cfg(test)]\nmod import_bench;\n")


def median_of(lines):
    """The median of every number over the rounds of one case on one tree."""
    out = {k: v for line in lines for k, v in line.items()}
    for k, v in out.items():
        if isinstance(v, (int, float)) and not isinstance(v, bool):
            out[k] = statistics.median(x[k] for x in lines if k in x)
    out["rounds"] = len(lines)
    failed = [x["failed"] for x in lines if x.get("failed")]
    unlike = [k for k in GEOMETRY if len({x[k] for x in lines if k in x and not x.get("failed")}) > 1]
    if failed:
        out["failed"] = failed[0]
    elif unlike:
        out["failed"] = "rounds differ in " + ", ".join(unlike)
    return out


def geometry_differs(before, after):
    return [k for k in GEOMETRY if before and k in before and k in after and before[k] != after[k]]


def table(case, before, after):
    rows = [f"{case} (warm, median of {after.get('rounds', 1)})"]
    differs = geometry_differs(before, after)
    if differs:
        rows.append("GEOMETRY DIFFERS in " + ", ".join(differs) + ": the times of the two are not comparable")
    rows.append(f"{'metric':<28} {'before':>14} {'after':>14} {'change':>8}")
    for k in TABLE:
        b, a = (before or {}).get(k), after.get(k)
        if a is None and b is None:
            continue
        change = f"{(a / b - 1) * 100:+.0f}%" if a is not None and b else "-"
        if differs and k not in GEOMETRY:
            change = "n/c"
        rows.append(f"{k:<28} {'-' if b is None else b:>14} {'-' if a is None else a:>14} {change:>8}")
    for side, line in (("before", before), ("after", after)):
        for key in ("failed", "skipped"):
            if line and line.get(key):
                rows.append(f"{side} {key.upper()} {line[key]}")
    if after.get("note"):
        rows.append(after["note"])
    return "\n".join(rows)


def emit(ledger, side, line):
    line["side"] = side
    print("BIG-LINE " + json.dumps(line, sort_keys=True), flush=True)
    os.makedirs(os.path.dirname(os.path.abspath(ledger)), exist_ok=True)
    with open(ledger, "a", encoding="utf-8", newline="\n") as f:
        f.write(json.dumps(line, sort_keys=True) + "\n")


def case_list(text, known):
    cases = [c.strip() for c in text.split(",") if c.strip()]
    for c in cases:
        if not (c in known or c.startswith("gen:") and c[4:] in big_cases.CASES):
            raise SystemExit(f"unknown case {c!r}")
    if not cases:
        raise SystemExit("no case")
    return list(dict.fromkeys(cases))


def build_tree(side, tree, work):
    """The two test binaries of one tree."""
    # own target dirs: cargo takes both trees for one package and would reuse a binary
    target = os.path.join(ROOT, "target" if side == "after" else "target_before")
    kept = []
    for package in ("ddc-app", "ddc-io"):
        # both builds of one package share the file name: keep this one aside
        path = os.path.join(work, f"{side}-{package}" + (".exe" if os.name == "nt" else ""))
        shutil.copy2(build(tree, package, target), path)
        kept.append(path)
    return tuple(kept)


def run(a):
    global VIEW
    VIEW = not a.before
    known = models()
    cases = case_list(a.cases, known)
    deadline = time.monotonic() + a.budget_min * 60 if a.budget_min else float("inf")
    os.makedirs(a.work, exist_ok=True)
    cache = os.path.join(a.work, "models")
    if a.prune and os.path.isdir(cache):
        for name in os.listdir(cache):
            if name not in cases:
                shutil.rmtree(os.path.join(cache, name), ignore_errors=True)
    trees = ([("before", os.path.abspath(a.before))] if a.before else []) + [("after", ROOT)]
    exes, unbuilt = {}, {}
    for side, tree in trees:
        try:
            if side == "before":
                overlay(tree)
            exes[side] = build_tree(side, tree, a.work)
        except (Exception, SystemExit) as e:
            unbuilt[side] = f"build: {e}"
    bad, text = [], []
    for case in cases:
        got = {side: [] for side, _ in trees}
        generated = case.startswith("gen:")
        ifc_bytes = GEN_BYTES.get(case[4:], 0) if generated else known[case]["bytes"]
        ifc = os.path.join(a.work, case[4:] + ".ifc") if generated else None
        try:
            why = too_big(ifc_bytes, a.work)
            if why:
                for side, _ in trees:
                    got[side].append(record(case, {"skipped": why}, ifc_bytes))
                    emit(a.ledger, side, got[side][-1])
            elif exes:
                if generated:
                    print(f"{case}: {big_cases.write(case[4:], ifc)}", flush=True)
                else:
                    ifc = fetch(known[case], cache)
            for n in range(0 if why else a.rounds):
                # the order turns round each time, so neither tree always runs first
                for side, tree in trees if n % 2 == 0 else trees[::-1]:
                    if side in unbuilt or any(x.get("failed") for x in got[side]):
                        continue
                    got[side].append(measure(case, ifc, tree, exes[side], a.timeout_min * 60, deadline,
                                             a.cold and n == 0))
                    emit(a.ledger, side, got[side][-1])
            for side, _ in trees:
                if side in unbuilt and not got[side]:
                    got[side].append(record(case, {}, ifc_bytes, unbuilt[side]))
                    emit(a.ledger, side, got[side][-1])
        except (Exception, SystemExit) as e:
            # the download, the hash, the generator or a run: this case only
            for side, _ in trees:
                if not any(x.get("failed") for x in got[side]):
                    got[side].append(record(case, {}, ifc_bytes, f"{type(e).__name__}: {e}"))
                    emit(a.ledger, side, got[side][-1])
        med = {side: median_of(v) for side, v in got.items()}
        differs = geometry_differs(med.get("before"), med["after"])
        if differs:
            emit(a.ledger, "compare", {"schema": SCHEMA, "model": case, "geometry_differs": differs})
        text.append(table(case, med.get("before"), med["after"]))
        bad += [f"{case} {side}: {m['failed']}" for side, m in med.items() if m.get("failed")]
        if generated and ifc and os.path.exists(ifc):
            os.remove(ifc)
    summary = "\n\n".join(text)
    print(summary)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write("### big imported models\n```\n" + summary + "\n```\n")
    for b in bad:
        print("FAILED " + b)
    return 1 if bad else 0


def close(a):
    """A failed line for every case and tree the stopped run left without its rounds."""
    lines = []
    if os.path.exists(a.ledger):
        with open(a.ledger, encoding="utf-8") as f:
            for row in f:
                try:
                    lines.append(json.loads(row))
                except ValueError:
                    pass
    added = 0
    for case in case_list(a.cases, models()):
        for side in (["before"] if a.compare else []) + ["after"]:
            have = [x for x in lines if x.get("model") == case and x.get("side") == side]
            if len(have) >= a.rounds or any(x.get("failed") or x.get("skipped") for x in have):
                continue
            emit(a.ledger, side, record(case, {}, 0, f"no result: stopped after {len(have)} of {a.rounds} rounds"))
            added += 1
    return 1 if added else 0


def main(argv=None):
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("list")
    p = sub.add_parser("plan")
    p.add_argument("--cases", required=True)
    p.add_argument("--before-sha", default="")
    r = sub.add_parser("run")
    c = sub.add_parser("close")
    for q in (r, c):
        q.add_argument("--cases", required=True)
        q.add_argument("--ledger", default=os.path.join(ROOT, "bench", "big_ledger.jsonl"))
        q.add_argument("--rounds", type=int, default=3)
    c.add_argument("--compare", action="store_true", help="the run had a before tree")
    r.add_argument("--before", help="a second source tree, measured in turn with this one")
    r.add_argument("--work", default=os.path.join(tempfile.gettempdir(), "ddc_big_bench"))
    r.add_argument("--timeout-min", type=int, default=45, help="per phase of one case")
    r.add_argument("--budget-min", type=int, default=0, help="for the whole run, builds included")
    r.add_argument("--cold", action="store_true", help="one more reopen with the file cache dropped")
    r.add_argument("--prune", action="store_true", help="remove downloaded models of other cases")
    a = ap.parse_args(argv)
    if a.cmd == "list":
        for m in models().values():
            print(f"{m['id']:<18} {m['bytes'] / 1e6:7.1f} MB  {m['licence']:<12} {m['attribution']}")
        for name in big_cases.CASES:
            print(f"gen:{name}")
        return 0
    if a.cmd == "plan":
        if a.before_sha and not re.fullmatch("[0-9a-f]{40}", a.before_sha):
            raise SystemExit("big_before must be a full commit sha (40 hex digits)")
        print("cases=" + json.dumps(case_list(a.cases, models())))
        return 0
    return close(a) if a.cmd == "close" else run(a)


if __name__ == "__main__":
    sys.exit(main())
