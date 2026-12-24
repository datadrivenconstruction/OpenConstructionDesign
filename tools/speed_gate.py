# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Speed of a candidate against the last release, measured in turns on one machine (perf.yml).

  speed_gate.py web    --base BUNDLE --cand BUNDLE --harness CAND/tools/web --cache DIR --out FILE [--idle]
  speed_gate.py selftest --base BUNDLE --harness CAND/tools/web
  speed_gate.py native --only tower|open --base-bin DIR --cand-bin DIR --base-tree DIR --cand-tree DIR --cache DIR --out FILE
  speed_gate.py patch  TREE                  (prints every AI turn of the tower test; adds the Save of the big file)
  speed_gate.py fail   web|web-idle|tower|open LOG --out FILE   (rows of a job that could not build)
  speed_gate.py same   BASE CAND             (exit 1 when two build results have equal sha256)
  speed_gate.py table  WEB WEB-IDLE TOWER OPEN [--summary F]    (exit 1 when a row is red)

The browser yardstick is "building visible" (tools/web/ab_3d.py, fix/web3d-ab): the first presented
frame with a colour pass of at least 100k triangles. The first frame of any pass is only reported.

A row is red when the candidate's median is more than 15 % over the release's, or when the release
has values and the candidate has none in most runs. Without release values, when the machine itself
failed, or with a release spread over 10 %, it is not conclusive. The reason is printed either way.
The release is known to complete its 3D picture: without that value the measurement is broken, and
the table fails for it in words of its own. The longest frame is noisy: it gives a verdict only when
its release spread is under 15 %, and is only reported otherwise. --idle gives no input after Ctrl+3:
a release that never completes then has no time, and a candidate that does is no worse than it.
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
BUILDING = "browser building visible s"
COMPLETE = "browser complete 3D picture s"
FIRST = "browser first frame s (report only)"
WEB_ROWS = [(BUILDING, "building"), (COMPLETE, "complete"), ("browser longest frame ms", "gap"),
            (FIRST, "first")]
TOWER = "a_fortieth_floor_tower_gets_a_forty_first_in_place_and_undoes"
OPEN = "open_time_of_big_files_per_stage_within_budget"
TOWER_ROWS = [("AI call: tower 40 to 41 floors s", "tower")]
MUST_HAVE_RELEASE = {BUILDING, COMPLETE}
OPEN_ROWS = [("open a 100k-element IFC s", "open"), ("snapshot (autosave) of that project s", "save"),
             ("save that project (Save) s", "project")]
IDLE_ROWS = [("browser complete 3D picture without input s", "idle")]
# rows with a verdict only when the release spread is within this
REPORT_ONLY = {"browser longest frame ms": 0.15}
GROUPS = {"web": WEB_ROWS, "web-idle": IDLE_ROWS, "tower": TOWER_ROWS, "open": OPEN_ROWS}


def spread(values):
    """(max - min) / median; from four samples on, without the single highest and lowest."""
    s = sorted(values)
    if len(s) >= 4:
        s = s[1:-1]
    return (s[-1] - s[0]) / statistics.median(values) if len(s) > 1 else 1.0


def judge(row, limit=SPREAD):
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
    if s > limit:
        return "not conclusive", b, c, s
    return ("RED" if c / b - 1 > LIMIT else "ok"), b, c, s


def idle_status(row, status, b, c):
    """Without input a build may never end: what the release does as well is no regression."""
    done = {side: sum(v is not None for v in row[side]) / len(row[side]) for side in ("base", "cand")}
    if b is None and row.get("release_never"):
        if c is not None:
            return "ok (the release never completes)"
        return "not conclusive (neither completes without input)" if row.get("cand_never") else status
    if status.startswith("RED (no candidate") and row.get("release_never") and done["cand"] >= done["base"]:
        return "not conclusive (the release completes as rarely)"
    return status


def table(rows):
    out = ["| row | release | candidate | change | release spread | verdict |", "|---|---|---|---|---|---|"]
    red, unsure, broken, why = [], [], [], []
    for name, row in rows.items():
        status, b, c, s = judge(row, REPORT_ONLY.get(name, SPREAD))
        if name in REPORT_ONLY and (s is None or status.startswith("not conclusive")):
            status = "report only"
        if name == FIRST:
            status = "report only"
        if name == IDLE_ROWS[0][0]:
            status = idle_status(row, status, b, c)
        if name in MUST_HAVE_RELEASE and status.startswith("not conclusive (no release"):
            status = "MEASUREMENT BROKEN (no release value)"
        num = lambda v: "-" if v is None else f"{v:.2f}"
        change = f"{(c / b - 1) * 100:+.0f} %" if b and c is not None else "-"
        spr = "-" if s is None else f"{s * 100:.0f} %"
        out.append(f"| {name} | {num(b)} | {num(c)} | {change} | {spr} | {status} |")
        if status.startswith("MEASUREMENT"):
            broken.append(name)
        elif status.startswith("RED"):
            red.append(name)
        elif status.startswith("not conclusive"):
            unsure.append(name)
        if row.get("error"):
            why.append(f"- {name}: {row['error']}")
    return "\n".join(out + ([""] + why if why else [])), red, unsure, broken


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
        for side, key in (("base", "release_never"), ("cand", "cand_never")):
            row[key] = any(e.startswith(side) and "was not complete" in e for e in errors)
        out[title] = row
    return out


# per animation frame: whether it drew, its triangles and whether one colour pass held the building
# (a pass is the draws after a non-READ bindFramebuffer, as in tools/web/ab_3d.py); the time between frames; when the GPU had
# finished it; and the render queue, as tools/web/ab_patch.py makes the program report it
COUNT = r"""(() => {
  const G = WebGL2RenderingContext.prototype;
  let tick = 0, prev = 0, gl = null, stall = 0, held = 0, fences = [];
  let gen = 0, drawn = -1, view = '', pass = null;
  const reset = () => {
    pass = null;
    Object.assign(window, { __gaps: [], __drawn: {}, __tris: {}, __solid: {}, __done: {}, __q: [] });
  };
  reset();
  // the self-test: the first frame after this is `stallMs` late, `hold` chunks never leave the queue
  window.__arm = (stallMs, hold) => { reset(); stall = stallMs; held = hold; };
  window.__ddcq = p => window.__q.push([performance.now(), tick, p + held]);
  window.__ddcl = () => {};
  const raf = window.requestAnimationFrame.bind(window);
  const beat = t => { if (prev) window.__gaps.push([t - prev, tick]); prev = t; raf(beat); };
  raf(beat);
  const fence = k => {
    if (!gl || window.__tris[k] === undefined) return;
    fences.push([k, gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0)]);
    gl.flush();
  };
  const poll = () => {
    fences = fences.filter(([k, f]) => {
      if (gl.getSyncParameter(f, gl.SYNC_STATUS) !== gl.SIGNALED) return true;
      window.__done[k] = performance.now(); gl.deleteSync(f); return false;
    });
    setTimeout(poll, 20);
  };
  poll();
  window.requestAnimationFrame = f => raf(t => {
    const k = ++tick;
    if (stall) { const end = performance.now() + stall; stall = 0; while (performance.now() < end) {} }
    const r = f(t); fence(k); return r;
  });
  const wrap = (name, before) => {
    const o = G[name];
    G[name] = function (...a) { before.call(this, a); return o.apply(this, a); };
  };
  wrap('bindFramebuffer', function (a) { if (a[0] !== this.READ_FRAMEBUFFER) gen++; });
  wrap('viewport', function (a) { view = a[2] + 'x' + a[3]; });
  for (const name of ['drawArrays', 'drawElements', 'drawArraysInstanced', 'drawElementsInstanced']) {
    const o = G[name];
    G[name] = function (...a) {
      const count = name.startsWith('drawArrays') ? a[2] : a[1];
      const times = name === 'drawArraysInstanced' ? a[3] : name === 'drawElementsInstanced' ? a[4] : 1;
      gl = this;
      window.__drawn[tick] = 1;
      const tris = a[0] === this.TRIANGLES ? count / 3 * times : 0;
      window.__tris[tick] = (window.__tris[tick] || 0) + tris;
      if (gen !== drawn) { drawn = gen; pass = { tick, view, tris: 0 }; }
      if (pass) {
        pass.tris += tris;
        // not a shadow or environment map, not the panels
        if (pass.tris >= 100000 && !/^(512x|1024x|2048x|1600x900)/.test(pass.view)) window.__solid[pass.tick] = 1;
      }
      return o.apply(this, a);
    };
  }
})();"""

STATE = "({ q: window.__q, done: window.__done, tris: window.__tris, solid: window.__solid })"
GIVE_UP = 150  # seconds after Ctrl+3; the release takes about 50 s of them
STALL_S = 10  # the self-test's known delay
STILL_S = 30  # without input: no new report and no new frame for this long is the end


def finished(s, start):
    """(ms of the first model picture, ms of the complete one) as the GPU presented them, or None.

    Complete (tools/web/ab_3d.py, fix/web3d-ab): the render queue reported empty for good and the GPU
    done with that frame."""
    shown = sorted((int(k), v) for k, v in s["done"].items())
    tick, first = next(((k, v) for k, v in shown if s["tris"].get(str(k), 0) > 100_000), (None, None))
    busy = [i for i, q in enumerate(s["q"]) if q[2] > 0]
    end = next((q for q in s["q"][busy[-1] + 1 if busy else 0:] if q[2] == 0 and tick and q[1] >= tick), None)
    last = next((v for k, v in shown if end and k >= end[1]), None)  # the GPU works in order
    return (None if first is None else first - start), (None if last is None else last - start)


def building(s, start):
    """ms of the first presented frame whose colour pass held the building, or None."""
    return min((v - start for k, v in s["done"].items() if k in s["solid"]), default=None)


def first_3d(play, et, bundle, stall=0, hold=0, hand=True):
    """Ctrl+3 and a 1 px pointer move every 250 ms: building visible, longest frame, complete picture.

    With hand=False no input at all, and the complete picture only."""
    browser = play.chromium.launch(args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader",
                                         "--ignore-gpu-blocklist"])
    try:
        t = et.T(browser, bundle, None, set())
        wide = getattr(et, "WIDE", None)
        ctx = t.context(wide) if wide else t.context()
        ctx.add_init_script(COUNT)
        p = t.demo(ctx)
        p.g.set_default_timeout(600_000)
        if not wide:
            p.g.set_viewport_size({"width": 1600, "height": 900})
            p.settle(0.8, 600)
        # one evaluate: a frame between two would spend the delay before the start
        start = p.ev(f"(window.__arm({stall * 1000}, {hold}), performance.now())")
        t0, moves, reached = time.time(), 0, None
        seen, since = None, t0
        p.key("Control+3")
        while True:
            for _ in range(2):  # state is read every 500 ms, as ab_3d.py does
                p.g.wait_for_timeout(250)
                if hand:
                    moves += 1
                    p.g.mouse.move(600 + moves % 2, 500)
            s = p.ev(STATE)
            first, complete = finished(s, start)
            # a queue may be empty between two batches: what still holds 3 s later is the end
            reached = None if complete is None else reached or time.time()
            if seen != (len(s["q"]), len(s["done"])):
                seen, since = (len(s["q"]), len(s["done"])), time.time()
            still = not hand and not reached and time.time() - since > STILL_S
            if (reached and time.time() - reached > 3) or still or time.time() - t0 > GIVE_UP:
                break
        if not hand:
            if complete is not None:
                return {"idle": complete / 1000}
            left = s["q"][-1][2] if s["q"] else "?"
            return {"error": f"the 3D picture was not complete without input ({left} chunks queued)"}
        got = {"gap": p.ev("Math.max(0, ...window.__gaps.filter(g => window.__drawn[g[1]]).map(g => g[0]))")}
        if first is not None:
            got["first"] = first / 1000
        if complete is not None:
            got["complete"] = complete / 1000
        elif not s["q"]:
            got["error"] = "the program never reported its render queue"
        else:
            got["error"] = f"the 3D picture was not complete after {GIVE_UP} s ({s['q'][-1][2]} chunks queued)"
        seen_at = building(s, start)
        if seen_at is not None:
            got["building"] = seen_at / 1000
        else:
            got.setdefault("error", "no colour pass of 100k triangles was presented")
        return got
    finally:
        browser.close()


def selftest_faults(plain, late, held):
    """What the detector got wrong on one bundle run as it is, run late and with a chunk held back."""
    faults = []
    if "complete" not in plain:
        return [f"the untouched bundle: {plain.get('error', 'no complete picture')}"]
    for key in ("building", "first", "complete"):
        more = late.get(key, 0) - plain.get(key, 0)
        # two single runs differ by the runner's noise, which grows with the time measured
        if abs(more - STALL_S) > max(3, 0.15 * plain.get(key, 0)):
            faults.append(f"{key}: a {STALL_S} s delay shows as {more:+.1f} s")
    if "complete" in held:
        faults.append("a queue that never drains was taken for a complete picture")
    rows = {k: {"base": [plain.get(k)] * ROUNDS, "cand": [held.get(k)] * ROUNDS} for _, k in WEB_ROWS}
    if COMPLETE not in table(named(rows, WEB_ROWS, ["cand run 1: held"]))[1]:
        faults.append("a queue that never drains does not turn the row red")
    return faults


def selftest(a):
    sys.path.insert(0, str(pathlib.Path(a.harness).resolve()))
    import editor_test as et
    from playwright.sync_api import sync_playwright

    bundle = pathlib.Path(a.base).resolve()
    with sync_playwright() as play:
        runs = [first_3d(play, et, bundle, **kw) for kw in ({}, {"stall": STALL_S}, {"hold": 1})]
    for name, r in zip(("as it is", f"{STALL_S} s late", "one chunk held"), runs):
        print(f"self-test, {name}: {r}", flush=True)
    faults = selftest_faults(*runs)
    for f in faults:
        print(f"::error::speed self-test: {f}")
    return 1 if faults else 0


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
    kind = "web-idle" if a.idle else "web"
    with sync_playwright() as play:
        def measure(bundle):
            if not (bundle / "manifest.json").exists():
                return {"error": not_built(f"build-{'base' if bundle == sides['base'] else 'cand'}.log")}
            try:
                return first_3d(play, et, bundle, hand=not a.idle)
            except Exception as e:  # the row says why it has no value; the table is still written
                return {"error": f"{type(e).__name__}: {str(e).strip()[:300]}"}

        rows, errors = turns(sides, measure, a.cache, kind)
        return named(rows, GROUPS[kind], errors)


# the test times a snapshot (autosave); the Save button stamps the file as well
PROJECT_SAVE = """    {
        use std::io::Write as _;
        let dst = std::env::temp_dir().join(format!("ddc-speed-save-{}.ddc", std::process::id()));
        let t = Instant::now();
        o.model.save_project_to(&dst, &mut |_, _| Ok(())).unwrap();
        let took = t.elapsed().as_secs_f64();
        let _ = ddc_model::fs::remove_file(&dst);
        let _ = writeln!(std::io::stderr(), "SPEED project save {took:.2} s");
    }
"""


def patch(tree):
    # the assert after the turn keeps the limit; a slower one is waited for only so that its time is known
    turn = ("    let done = idle || s.wait_idle(ed, WAIT * 4);\n"
            '    eprintln!("SPEED turn {done} {}", t.elapsed().as_millis());\n')
    for file, anchor, add in (
        ("crates/app/tests/e2e_ai_common/mod.rs", "    let idle = s.wait_idle(ed, WAIT);\n", turn),
        ("crates/io/src/ifc/import/tests_any/open_time.rs",
         'OPEN-TIME foreign100k save {save:.2} s, {mb:.1} MB");\n    }\n', PROJECT_SAVE),
    ):
        path = pathlib.Path(tree) / file
        text = path.read_text(encoding="utf-8")
        if text.count(anchor) != 1:
            sys.exit(f"{path}: no single place to take a time")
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
                         ("save", r"OPEN-TIME foreign100k save ([\d.]+) s"),
                         ("project", r"SPEED project save ([\d.]+) s")):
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

    what = {"tower": ("app", ["--exact", TOWER], tower_time), "open": ("io", [OPEN], open_times)}
    rows, errors = once(a.only, *what[a.only])
    return named(rows, GROUPS[a.only], errors)


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("what", choices=["web", "selftest", "native", "patch", "fail", "same", "table"])
    ap.add_argument("files", nargs="*")
    ap.add_argument("--idle", action="store_true")
    for name in ("only", "base", "cand", "harness", "cache", "out", "base-bin", "cand-bin", "base-tree", "cand-tree",
                 "summary"):
        ap.add_argument(f"--{name}")
    a = ap.parse_args(argv)
    if a.what == "patch":
        patch(a.files[0])
        return 0
    if a.what == "selftest":
        return selftest(a)
    if a.what == "same":
        return same(*a.files)
    if a.what == "fail":
        names = GROUPS[a.files[0]]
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
    for f, (job, names) in zip(a.files, GROUPS.items()):
        p = pathlib.Path(f)
        lost = [f"no result file from the {job} job (see its log)"]
        rows.update(json.loads(p.read_text()) if p.exists() else named({}, names, lost))
    text, red, unsure, broken = table(rows)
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
    if broken:
        said = f"measurement broken, not a statement about the candidate: {', '.join(broken)}"
        print(f"::error::speed: {said}")
        if a.summary:
            with open(a.summary, "a", encoding="utf-8") as f:
                f.write(f"\n{said.upper()}\n")
    return 1 if red or broken else 0


if __name__ == "__main__":
    sys.exit(main())
