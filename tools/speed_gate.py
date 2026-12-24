# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Speed of a candidate against the last release, measured in turns on one machine (perf.yml).

  speed_gate.py web    --base BUNDLE --cand BUNDLE --harness CAND/tools/web --cache DIR --out FILE
  speed_gate.py native --base-bin DIR --cand-bin DIR --base-tree DIR --cand-tree DIR --cache DIR --out FILE
  speed_gate.py patch  TREE                  (prints the time of every AI turn of the tower test)
  speed_gate.py fail   web|native LOG --out FILE   (rows of a job that could not build)
  speed_gate.py same   BASE CAND             (exit 1 when two build results have equal sha256)
  speed_gate.py table  WEB NATIVE [--summary F]    (exit 1 when a row is red)

A row is red when the candidate's median is more than 15 % over the release's, or when the release
has values and the candidate has none in most runs. Without release values, when the machine itself
failed, or with a release spread over 10 %, it is not conclusive. The reason is printed either way.
"""
import argparse
import hashlib
import json
import os
import pathlib
import platform
import re
import statistics
import subprocess
import sys
import time

LIMIT = 0.15
SPREAD = 0.10
ROUNDS = 5
BASE_WITH_CACHE = 2
WEB_ROWS = [("browser first frame s", "first"), ("browser complete 3D picture s", "complete"),
            ("browser longest frame ms", "gap")]
TOWER = "a_fortieth_floor_tower_gets_a_forty_first_in_place_and_undoes"
OPEN = "open_time_of_big_files_per_stage_within_budget"
NATIVE_ROWS = [("AI call: tower 40 to 41 floors s", "tower"), ("open a 100k-element IFC s", "open"),
               ("save that project s", "save")]


def spread(values):
    """(max - min) / median; from four samples on, without the single highest and lowest."""
    s = sorted(values)
    if len(s) >= 4:
        s = s[1:-1]
    return (s[-1] - s[0]) / statistics.median(values) if len(s) > 1 else 1.0


def judge(row):
    """{base, cached, cand, machine} -> (status, base median, candidate median, base spread)."""
    base, cached = [v for v in row["base"] if v is not None], row.get("cached") or []
    cand = [v for v in row["cand"] if v is not None]
    if base and cached and abs(statistics.median(cached) / statistics.median(base) - 1) <= SPREAD:
        base = base + cached
    b = statistics.median(base) if base else None
    c = statistics.median(cand) if cand else None
    if not b or len(base) < 2:
        return "not conclusive (no release value)", b, c, None
    most_lost = len(cand) <= len(row["cand"]) // 2
    if row.get("machine") and (most_lost or c is None):
        return "not conclusive (the machine failed)", b, c, None
    if most_lost:
        return "RED (no candidate value)", b, c, spread(base)
    s = spread(base)
    if s > SPREAD:
        return "not conclusive", b, c, s
    return ("RED" if c / b - 1 > LIMIT else "ok"), b, c, s


def table(rows):
    out = ["| row | release | candidate | change | release spread | verdict |", "|---|---|---|---|---|---|"]
    red, unsure, why = [], [], []
    for name, row in rows.items():
        status, b, c, s = judge(row)
        num = lambda v: "-" if v is None else f"{v:.2f}"
        change = f"{(c / b - 1) * 100:+.0f} %" if b and c is not None else "-"
        spr = "-" if s is None else f"{s * 100:.0f} %"
        out.append(f"| {name} | {num(b)} | {num(c)} | {change} | {spr} | {status} |")
        if status.startswith("RED"):
            red.append(name)
        elif status.startswith("not"):
            unsure.append(name)
        if row.get("error"):
            why.append(f"- {name}: {row['error']}")
    return "\n".join(out + ([""] + why if why else [])), red, unsure


def machine():
    try:
        cpu = next(x.split(":", 1)[1] for x in open("/proc/cpuinfo") if x.startswith("model name"))
    except (OSError, StopIteration):
        cpu = platform.processor()
    return re.sub(r"\W+", "-", f"{platform.machine()} {os.cpu_count()} {cpu.strip()}")


def turns(sides, measure, cache, kind):
    """Base and candidate in turns; {key: {base, cached, cand}}. Fresh base times are cached per machine."""
    path = pathlib.Path(cache) / f"{kind}-{machine()}.json"
    old = json.loads(path.read_text()) if path.exists() else {}
    base_n = BASE_WITH_CACHE if old else ROUNDS
    got, errors, empty = {"base": [], "cand": []}, [], []

    def one(i, side):
        # a candidate that gave nothing in most runs is not started again: a hang would take the job's time
        if side == "cand" and len(empty) > ROUNDS // 2:
            got[side].append({})
            return
        r = measure(sides[side])
        if "error" in r:
            errors.append(f"{side} run {i + 1}: {r.pop('error')}")
        got[side].append(r)
        if side == "cand" and not r:
            empty.append(i)
        print(i, side, r, errors[-1:], flush=True)

    for i in range(ROUNDS):
        # spread the few base runs over the whole time
        if i in (range(ROUNDS) if base_n == ROUNDS else (0, ROUNDS // 2)):
            one(i, "base")
        one(i, "cand")
    keys = {k for side in got.values() for r in side for k in r}
    out = {k: {side: [r.get(k) for r in runs] for side, runs in got.items()} for k in sorted(keys)}
    for k, row in out.items():
        row["cached"] = old.get(k, [])
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({k: ([v for v in r["base"] if v is not None] + r["cached"])[:ROUNDS]
                                for k, r in out.items()}))
    return out, errors


def named(rows, names, errors=()):
    """The table rows of one job; a row with a value missing carries the reason."""
    out = {}
    for title, key in names:
        row = dict(rows.get(key) or {"base": [None], "cand": [None]})
        if None in row["base"] or None in row["cand"]:
            row["error"] = "; ".join(list(errors)[-2:]) or "no value in the output"
            row["machine"] = any(machine_fault(e) or (e.startswith("base") and re.search(MEMORY, e, re.I))
                                 for e in errors)
        out[title] = row
    return out


# marks the animation frames that drew, and the time between frames
COUNT = r"""(() => {
  const G = WebGL2RenderingContext.prototype;
  let tick = 0, prev = 0;
  window.__drawn = {}; window.__gaps = [];
  const raf = window.requestAnimationFrame.bind(window);
  const beat = t => { if (prev) window.__gaps.push([t - prev, tick]); prev = t; raf(beat); };
  raf(beat);
  window.requestAnimationFrame = f => raf(t => { tick++; return f(t); });
  for (const name of ['drawArrays', 'drawElements', 'drawArraysInstanced', 'drawElementsInstanced']) {
    const o = G[name];
    G[name] = function (...a) { window.__drawn[tick] = 1; return o.apply(this, a); };
  }
})();"""


def first_3d(play, et, bundle):
    """The demo building, Ctrl+3: first frame, complete picture (read back), longest drawn frame."""
    browser = play.chromium.launch(args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader",
                                         "--ignore-gpu-blocklist"])
    try:
        t = et.T(browser, bundle, None, set())
        wide = getattr(et, "WIDE", None)
        ctx = t.context(wide) if wide else t.context()
        ctx.add_init_script(COUNT)
        p = t.demo(ctx)
        p.g.set_default_timeout(600_000)
        p.ev("window.__drawn = {}; window.__gaps = []")
        f0 = p.screen()["frame"]
        t0 = time.time()
        p.key("Control+3")
        while p.screen()["frame"] <= f0:
            p.g.wait_for_timeout(50)
        first = time.time() - t0
        p.settle(0.8, 600)

        def building():
            return any(x["t"].startswith("Building 3D") for x in p.screen()["texts"])

        if building():
            last, since = -1, time.time()
            while building() and time.time() - since < 60:
                frame = p.screen()["frame"]
                if frame != last:
                    last, since = frame, time.time()
                p.g.wait_for_timeout(200)
            never = bool(building())
            if not never:
                p.settle(0.8, 600)
        else:
            never = False
        p.g.screenshot(timeout=600_000)
        complete = time.time() - t0
        gap = p.ev("Math.max(0, ...window.__gaps.filter(g => window.__drawn[g[1]]).map(g => g[0]))")
        if never:
            return {"first": first, "gap": gap, "error": "the 3D picture was never complete without input"}
        return {"first": first, "complete": complete, "gap": gap}
    finally:
        browser.close()


# failures of the runner, the network or the tools: they say nothing about the candidate
MACHINE = (r"No space left|Could not resolve|Connection (reset|refused|timed out)|failed to download|"
           r"Temporary failure|HTTP [5]\d\d|rate limit|sccache: error|^E: |never ran|the job stopped")
# a build killed for memory is the machine; a candidate alone killed while measured is a regression
MEMORY = r"Cannot allocate memory|out of memory|signal: 9|SIGKILL|memory allocation of \d+ bytes failed"


def machine_fault(text):
    return bool(re.search(MACHINE, text, re.M | re.I))


def not_built(log):
    """Why a program that should be there is not."""
    path = pathlib.Path(log)
    if not path.exists():
        return "the build never ran"
    text = path.read_text(errors="replace")
    mark = " (machine: the job stopped)" if machine_fault(text) or re.search(MEMORY, text, re.I) else ""
    return f"build failed{mark}: {cause(text)}"


def web(a):
    sys.path.insert(0, str(pathlib.Path(a.harness).resolve()))
    import editor_test as et  # the candidate's harness drives both bundles
    from playwright.sync_api import sync_playwright

    sides = {"base": pathlib.Path(a.base).resolve(), "cand": pathlib.Path(a.cand).resolve()}
    with sync_playwright() as play:
        def measure(bundle):
            if not (bundle / "manifest.json").exists():
                return {"error": not_built(f"build-{'base' if bundle == sides['base'] else 'cand'}.log")}
            try:
                return first_3d(play, et, bundle)
            except Exception as e:  # the row says why it has no value; the table is still written
                return {"error": f"{type(e).__name__}: {str(e).strip()[:300]}"}

        rows, errors = turns(sides, measure, a.cache, "web")
        return named(rows, WEB_ROWS, errors)


def patch(tree):
    path = pathlib.Path(tree) / "crates/app/tests/e2e_ai_common/mod.rs"
    text = path.read_text(encoding="utf-8")
    anchor = "    let idle = s.wait_idle(ed, WAIT);\n"
    if text.count(anchor) != 1:
        sys.exit(f"{path}: no single place to time a turn")
    # the assert below keeps the limit; a slower turn is waited for only so that its time is known
    add = ("    let done = idle || s.wait_idle(ed, WAIT * 4);\n"
           '    eprintln!("SPEED turn {done} {}", t.elapsed().as_millis());\n')
    path.write_text(text.replace(anchor, anchor + add), encoding="utf-8")


def run_bin(exe, tree, crate, args):
    cwd = pathlib.Path(tree).resolve() / "crates" / crate
    try:
        p = subprocess.run([str(pathlib.Path(exe).resolve()), *args, "--nocapture", "--test-threads", "1"], cwd=cwd,
                           env={**os.environ, "CARGO_MANIFEST_DIR": str(cwd)}, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, timeout=600)
    except subprocess.TimeoutExpired:
        return "error: no result after 600 s"
    except OSError as e:
        return f"error: {e}"
    killed = "\nerror: out of memory (killed by signal 9)" if p.returncode == -9 else ""
    return p.stdout.decode(errors="replace") + killed


def tower_time(out):
    """Seconds of the second turn: the call that adds the 41st floor."""
    got = re.findall(r"SPEED turn true (\d+)", out)
    return {"tower": int(got[1]) / 1000} if len(got) >= 2 else {}


def open_times(out):
    found = {}
    for key, pattern in (("open", r"OPEN-TIME foreign100k: .*\| total ([\d.]+) s"),
                         ("save", r"OPEN-TIME foreign100k save ([\d.]+) s")):
        m = re.search(pattern, out)
        if m:
            found[key] = float(m[1])
    return found


def cause(out):
    """The lines of a build or test log that say what went wrong."""
    lines = [x.strip() for x in out.splitlines() if x.strip()]
    said = [i for i, x in enumerate(lines)
            if re.search(r"^error|panicked at|^Error|command not found|memory allocation of", x)]
    picked = lines[said[0]:said[0] + 3] if said else lines[-3:]
    text = " / ".join(picked)[:400].replace("|", "/") or "no output"
    return f"out of memory: {text}" if re.search(MEMORY, "\n".join(lines), re.I) else text


def same(a, b):
    """Two builds of different sources must differ: equal sha256 means one was not rebuilt."""
    one, two = (hashlib.sha256(pathlib.Path(p).read_bytes()).hexdigest() for p in (a, b))
    print(f"{one}  {a}\n{two}  {b}")
    if one == two:
        print(f"::error::speed: {a} and {b} are the same program")
    return 1 if one == two else 0


def native(a):
    sides = {"base": (a.base_bin, a.base_tree), "cand": (a.cand_bin, a.cand_tree)}

    def once(name, crate, args, parse):
        def measure(side):
            exe = pathlib.Path(side[0]) / name
            if not exe.exists():
                which = "base" if side == sides["base"] else "cand"
                return {"error": not_built(f"build-{which}-{name}.log")}
            out = run_bin(exe, side[1], crate, args)
            got = parse(out)
            if not got:
                print(out[-3000:], flush=True)
                got = {"error": cause(out)}
            return got
        return turns(sides, measure, a.cache, name)

    rows, errors = once("tower", "app", ["--exact", TOWER], tower_time)
    more, other = once("open", "io", [OPEN], open_times)
    rows.update(more)
    return named(rows, NATIVE_ROWS, errors + other)


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("what", choices=["web", "native", "patch", "fail", "same", "table"])
    ap.add_argument("files", nargs="*")
    for name in ("base", "cand", "harness", "cache", "out", "base-bin", "cand-bin", "base-tree", "cand-tree",
                 "summary"):
        ap.add_argument(f"--{name}")
    a = ap.parse_args(argv)
    if a.what == "patch":
        patch(a.files[0])
        return 0
    if a.what == "same":
        return same(*a.files)
    if a.what == "fail":
        names = WEB_ROWS if a.files[0] == "web" else NATIVE_ROWS
        log = pathlib.Path(a.files[1])
        said = cause(log.read_text(errors="replace")) if log.exists() else "no log"
        pathlib.Path(a.out).write_text(json.dumps(named({}, names, [f"the job stopped without a result: {said}"])))
        return 0
    if a.what in ("web", "native"):
        rows = web(a) if a.what == "web" else native(a)
        pathlib.Path(a.out).write_text(json.dumps(rows))
        print(table(rows)[0])
        return 0
    rows = {}
    for f, names in zip(a.files, (WEB_ROWS, NATIVE_ROWS)):
        p = pathlib.Path(f)
        job = "browser" if names is WEB_ROWS else "native"
        lost = [f"no result file from the {job} job (see its log)"]
        rows.update(json.loads(p.read_text()) if p.exists() else named({}, names, lost))
    text, red, unsure = table(rows)
    if unsure:
        text += f"\n\nNOT CONCLUSIVE: {', '.join(unsure)}"
        print(f"::warning::not conclusive: {', '.join(unsure)}")
    if red:
        text += f"\n\nRED, more than {LIMIT * 100:.0f} % over the release: {', '.join(red)}"
    print(text)
    if a.summary:
        with open(a.summary, "a", encoding="utf-8") as f:
            f.write(text + "\n")
    for name in red:
        print(f"::error::speed: {name}")
    return 1 if red else 0


if __name__ == "__main__":
    sys.exit(main())
