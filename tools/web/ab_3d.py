# SPDX-License-Identifier: AGPL-3.0-or-later
"""The first 3D picture of web_3 for several bundles in turns: ab_3d.py ROUNDS name=dir ..."""
import base64
import io
import json
import os
import re
import pathlib
import shutil
import statistics
import subprocess
import sys
import time

from playwright.sync_api import sync_playwright

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import editor_test as et  # noqa: E402

COUNT = r"""(() => {
  const G = WebGL2RenderingContext.prototype;
  const S = window.__c = { linked: 0, link_ms: 0, shader_bytes: 0, up_ms: 0, draw_ms: 0 };
  let gen = 0, drawn = -1, tick = 0;
  const reset = () => Object.assign(S, { draws: 0, tris: 0, passes: 0, uploaded: 0, frames: {}, log: [] });
  let view = '', programs = 0, program = '';
  reset(); window.__reset = reset;
  const raf = window.requestAnimationFrame.bind(window);
  let prev = 0;
  window.__gaps = [];
  const beat = t => { if (prev) window.__gaps.push([t - prev, tick]); prev = t; raf(beat); };
  raf(beat);
  window.__at = {}; window.__busy = 0; window.__q = []; window.__l = []; window.__done = {}; window.__tris = {};
  let gl = null, fences = [];
  window.__ddcq = p => window.__q.push([performance.now(), tick, p]);
  window.__ddcl = (p, t) => window.__l.push([performance.now(), tick, p, t]);
  // one fence per frame that drew, made as soon as the frame is submitted
  const fence = k => { if (gl && window.__tris[k] !== undefined) { fences.push([k, gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0)]); gl.flush(); } };
  const poll = () => {
    fences = fences.filter(([k, f]) => {
      if (gl.getSyncParameter(f, gl.SYNC_STATUS) !== gl.SIGNALED) return true;
      window.__done[k] = performance.now(); gl.deleteSync(f); return false;
    });
    setTimeout(poll, 20);
  };
  poll();
  new PerformanceObserver(l => { for (const e of l.getEntries()) window.__busy += e.duration; }).observe({ type: 'longtask' });
  window.__cost = {}; window.__end = {}; window.__shots = [];
  const spent = () => [S.linked, S.link_ms, S.uploaded, S.up_ms, S.draw_ms];
  window.requestAnimationFrame = f => raf(t => {
    tick++; window.__at[tick] = performance.now(); const was = spent(); const r = f(t);
    window.__end[tick] = performance.now(); window.__cost[tick] = spent().map((v, i) => v - was[i]); fence(tick);
    // the canvas as this frame left it; only asked for in the pictures pass, which is not timed
    if (window.__snap && window.__shots.length < 3 && (window.__tris[tick] || 0) > 100000) {
      const c = document.createElement('canvas'); c.width = 800; c.height = 450;
      c.getContext('2d').drawImage(gl.canvas, 0, 0, 800, 450); window.__shots.push([tick, c.toDataURL()]);
    }
    return r;
  });
  const wrap = (name, fn) => { const o = G[name]; G[name] = function (...a) { return fn.call(this, o, a); }; };
  wrap('bindFramebuffer', function (o, a) { if (a[0] !== this.READ_FRAMEBUFFER) gen++; return o.apply(this, a); });
  const timed = function (o, a) { const t = performance.now(); const r = o.apply(this, a); S.link_ms += performance.now() - t; return r; };
  wrap('linkProgram', function (o, a) { S.linked++; return timed.call(this, o, a); });
  wrap('getProgramParameter', timed);
  wrap('getShaderParameter', timed);
  wrap('compileShader', timed);
  wrap('viewport', function (o, a) { view = a[2] + 'x' + a[3]; return o.apply(this, a); });
  wrap('attachShader', function (o, a) { (a[0].__sh ||= []).push(a[1]); return o.apply(this, a); });
  wrap('useProgram', function (o, a) {
    const p = a[0];
    if (p) { p.__name ||= 'p' + (++programs) + ':' + ((p.__sh || [])[1]?.__len || 0); program = p.__name; }
    return o.apply(this, a);
  });
  wrap('shaderSource', function (o, a) { a[0].__len = a[1].length; S.shader_bytes += a[1].length; return o.apply(this, a); });
  for (const name of ['drawArrays', 'drawElements', 'drawArraysInstanced', 'drawElementsInstanced'])
    wrap(name, function (o, a) {
      const count = name.startsWith('drawArrays') ? a[2] : a[1];
      const times = name === 'drawArraysInstanced' ? a[3] : name === 'drawElementsInstanced' ? a[4] : 1;
      const tris = a[0] === this.TRIANGLES ? count / 3 * times : 0;
      S.draws++; S.tris += tris; gl = this; window.__tris[tick] = (window.__tris[tick] || 0) + tris;
      if (gen !== drawn) { S.passes++; drawn = gen; S.log.push([tick, view, 0, 0, [], S.uploaded]); }
      const e = S.log[S.log.length - 1];
      if (e) { e[2]++; e[3] += tris; if (!e[4].includes(program)) e[4].push(program); }
      const f = S.frames[tick] ||= [0, 0]; f[0]++; f[1] += tris;
      const t0 = performance.now(); const r = o.apply(this, a); S.draw_ms += performance.now() - t0; return r;
    });
  wrap('bufferSubData', function (o, a) {
    const d = a[2], size = d.BYTES_PER_ELEMENT || 1;
    S.uploaded += a[4] ? a[4] * size : d.byteLength - (a[3] || 0) * size;
    return o.apply(this, a);
  });
  wrap('bufferData', function (o, a) { if (typeof a[1] !== 'number') S.uploaded += a[4] || a[1].byteLength; return o.apply(this, a); });
  wrap('texSubImage2D', function (o, a) { if (a.length > 7) S.uploaded += a[4] * a[5] * 4; return o.apply(this, a); });
  wrap('texSubImage3D', function (o, a) { if (a.length > 9) S.uploaded += a[5] * a[6] * a[7] * 4; return o.apply(this, a); });
  for (const name of ['bufferData', 'bufferSubData', 'texSubImage2D', 'texSubImage3D']) {
    const o = G[name];
    G[name] = function (...a) { const t0 = performance.now(); const r = o.apply(this, a); S.up_ms += performance.now() - t0; return r; };
  }
})();"""

ARGS = ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"]


def full_frames(log):
    """Ticks of the frames that ran every program the last model frame ran."""
    frames = {}
    for tick, _, _, tris, programs, _ in log:
        f = frames.setdefault(tick, [set(), 0])
        f[0].update(programs)
        f[1] += tris
    model = [frames[t] for t in sorted(frames) if frames[t][1] > 100_000]
    return [t for t, f in frames.items() if model and model[-1][0] <= f[0]]


def one(play, path, shot):
    browser = play.chromium.launch(args=ARGS)
    try:
        t = et.T(browser, path, None, set())
        ctx = t.context(et.WIDE)
        ctx.add_init_script(COUNT)
        why = []
        ctx.on("console", lambda m: why.append(m.text) if m.text.startswith("why:") else None)
        start = time.time()
        p = t.demo(ctx)
        load = time.time() - start
        p.g.set_default_timeout(600_000)
        before = p.ev("JSON.stringify([window.__c.linked, window.__c.link_ms])")
        p.ev("window.__reset()")
        why.clear()
        p.ev("window.__gaps = []")
        f0 = p.screen()["frame"]
        t0 = time.time()
        p.key("Control+3")
        while p.screen()["frame"] <= f0:
            p.g.wait_for_timeout(50)
        first = time.time() - t0
        editor = p.settle(0.8, 600)["frame"] - f0
        settled = time.time() - t0
        t1 = time.time()
        p.g.screenshot(path=shot, timeout=600_000)
        read = time.time() - t1
        def building():
            return next((x["t"] for x in p.screen()["texts"] if x["t"].startswith("Building 3D")), "")

        line = building()
        complete = settled
        if line:
            last, since = -1, time.time()
            while building() and time.time() - since < 60:
                frame = p.screen()["frame"]
                if frame != last:
                    last, since = frame, time.time()
                p.g.wait_for_timeout(200)
            if building():
                complete = -1.0  # nothing wakes the build without input
            else:
                p.settle(0.8, 600)
                p.g.screenshot(path=shot.replace(".png", "-complete.png"), timeout=600_000)
                complete = time.time() - t0
        print(f"at the shot: {line or 'no Building line'}", flush=True)
        by_tick = dict(p.ev("(() => { const drawn = new Set(Object.keys(window.__c.frames).map(Number));"
                            " const top = new Map(); for (const [d, t] of window.__gaps) if (drawn.has(t)) top.set(t, Math.max(d, top.get(t) || 0));"
                            " return [...top]; })()"))
        gaps = sorted(by_tick.values()) or [0]
        gap, gap95 = gaps[-1], gaps[min(len(gaps) - 1, int(0.95 * len(gaps)))]
        c = p.ev("window.__c")
        p.g.wait_for_timeout(1000)
        before_idle = len(p.ev("window.__c.frames"))
        p.g.wait_for_timeout(5000)
        idle = len(p.ev("window.__c.frames")) - before_idle
        linked0, ms0 = json.loads(before)
        full = full_frames(c["log"])
        frames = [(d, int(n)) for _, (d, n) in sorted(c["frames"].items(), key=lambda k: int(k[0]))]
        return {
            "load_s": load, "first_frame_s": first, "settled_s": settled, "shot_s": read, "total_s": settled + read,
            "complete_at_shot": 0 if line else 1, "complete_s": complete if line else settled + read,
            "last_frame_tris": frames[-1][1],
            "full_frames": len(full), "ms_per_full_frame": statistics.median([by_tick[t] for t in full if t in by_tick] or [0]), "longest_gap_ms": gap, "p95_gap_ms": gap95, "idle_frames_5s": idle,
            "editor_frames": editor, "drawn_frames": len(frames), "draws": c["draws"], "triangles": int(c["tris"]),
            "passes": c["passes"], "programs_at_load": linked0, "programs_at_3d": c["linked"] - linked0,
            "link_ms_load": ms0, "link_ms_3d": c["link_ms"] - ms0, "shader_bytes": c["shader_bytes"],
            "uploaded_3d": c["uploaded"],
        }, (frames, c["log"], why)
    finally:
        browser.close()


# where "Building 3D N / M" is painted at 1600x900
LABEL = {"x": 270, "y": 808, "width": 190, "height": 32}
STATE = """(() => ({ frame: JSON.parse(window.ddc.ed.screen() || '{"frame":0}').frame, q: window.__q, l: window.__l,
  done: window.__done, tris: window.__tris, log: window.__c.log.map(e => e.slice(0, 4)), now: performance.now(), error: String(window.ddc.error || ''),
  stopped: !!document.querySelector('#ddc-editor-stopped'), lost: window.__lost || 0 }))()"""


def read(png):
    """The label in a screenshot as tesseract reads it: "45/54", or "" when there is none."""
    from PIL import Image
    im = Image.open(io.BytesIO(png)).convert("L").crop((LABEL["x"], LABEL["y"], LABEL["x"] + LABEL["width"], LABEL["y"] + LABEL["height"]))
    out = io.BytesIO()
    im.resize((im.width * 5, im.height * 5), Image.LANCZOS).save(out, "PNG")
    text = subprocess.run(["tesseract", "-", "-", "--psm", "7"], input=out.getvalue(), capture_output=True).stdout.decode(errors="replace")
    m = re.search(r"(\d+)\s*/\s*(\d+)", text)
    return f"{m[1]}/{m[2]}" if m else ""


def complete(play, path, tag, hand=False, limit=150):
    """Ctrl+3, then no input, or with `hand` a 1 px pointer move every 250 ms. Complete = the renderer's queue reported empty and the GPU done with that frame."""
    browser = play.chromium.launch(args=ARGS)
    try:
        t = et.T(browser, path, None, set())
        ctx = t.context(et.WIDE)
        ctx.add_init_script(COUNT)
        said = []
        ctx.on("console", lambda m: said.append(f"console {m.type}: {m.text[:600]}") if m.type in ("error", "warning") else None)
        ctx.on("weberror", lambda e: said.append(f"pageerror: {str(e.error)[:600]}"))
        ctx.add_init_script("window.__lost = 0; addEventListener('webglcontextlost', () => window.__lost++, true);")
        p = t.demo(ctx)
        p.g.set_default_timeout(600_000)
        p.ev("window.__reset(); window.__q = []; window.__l = []; window.__done = {}; window.__tris = {}")
        start = p.ev("performance.now()")
        t0 = time.time()
        p.key("Control+3")

        def finished(s):
            """(ms of the first model picture, ms of the complete one or None) as presented after Ctrl+3."""
            shown = sorted((int(k), v) for k, v in s["done"].items())
            tick, first = next(((k, v) for k, v in shown if s["tris"].get(str(k), 0) > 100_000), (None, None))
            busy = [i for i, q in enumerate(s["q"]) if q[2] > 0]
            end = next((q for q in s["q"][busy[-1] + 1 if busy else 0:] if q[2] == 0 and tick and q[1] >= tick), None)
            last = next((v for k, v in shown if end and k >= end[1]), None)  # the GPU works in order
            return (first and first - start), (last and last - start)

        last, since, moves, reached = -1, time.time(), 0, None
        while time.time() - t0 < limit:
            for _ in range(2):
                p.g.wait_for_timeout(250)
                if hand:
                    moves += 1
                    p.g.mouse.move(600 + moves % 2, 500)
            s = p.ev(STATE)
            if s["frame"] != last:
                last, since = s["frame"], time.time()
            if set(s["tris"]) - set(s["done"]) and not hand:
                since = time.time()  # submitted frames the GPU has not finished yet
            if finished(s)[1]:
                reached = reached or time.time()
            if hand and reached and time.time() - reached > 3:
                break
            if not hand and time.time() - since > 8:
                break
        s = p.ev(STATE)
        first, done = finished(s)
        total = max([q[2] for q in s["q"]] or [0])
        left = s["q"][-1][2] if s["q"] else None
        # "building visible": the first presented frame whose colour pass (no shadow map, no panels) holds the building
        solid = {str(k) for k, view, _, tris in s["log"] if tris >= 100_000 and not view.startswith(("512x", "1024x", "2048x", "1600x900"))}
        building = min((v for k, v in s["done"].items() if k in solid), default=None)
        still = max((v for k, v in s["done"].items() if s["tris"].get(k, 0) > 100_000), default=None)
        result = {"building_s": building and round((building - start) / 1000, 2), "first_s": first and round(first / 1000, 2), "complete_s": done and round(done / 1000, 2),
                  "still_s": still and not hand and round((still - start) / 1000, 2), "built": None if left is None else total - left,
                  "chunks": total, "queue_left": left}
        shot_a = p.g.screenshot(path=f"shots/{tag}.png", timeout=600_000)
        p.g.wait_for_timeout(6000)
        shot_b = p.g.screenshot(timeout=600_000)
        s = p.ev(STATE)
        line = s["l"][-1] if s["l"] else None
        says = f"{line[3] - line[2]}/{line[3]}" if line and line[3] >= 20 and line[2] else "-"
        for sec in range(int((s["now"] - start) / 1000) + 1):
            upto = [q for q in s["q"] if q[0] - start < (sec + 1) * 1000]
            here = [q for q in upto if q[0] - start >= sec * 1000]
            drawn = sum(1 for k, v in s["done"].items() if sec * 1000 <= v - start < (sec + 1) * 1000)
            total = max([q[2] for q in s["q"]] or [0])
            if here or drawn:
                print(f"sec {tag} t={sec:3} renderer_frames={len(here)} presented={drawn} chunks={total - upto[-1][2] if upto else 0}/{total}", flush=True)
        result.update({"app_line": says, "shot_line": read(shot_a) or "-", "shot_line_6s_later": read(shot_b) or "-",
                       "shots_equal": shot_a == shot_b, "app_frame": s["frame"], "stopped": s["stopped"], "context_lost": s["lost"]})
        if not hand:
            p.g.wait_for_timeout(10_000)
            before = p.ev(STATE)["frame"]
            for k in range(20):
                p.g.mouse.move(600 + k * 4, 500)
                p.g.wait_for_timeout(250)
            p.g.wait_for_timeout(3000)
            after = p.ev(STATE)
            result["frames_from_mouse"] = after["frame"] - before
            result["queue_after_mouse"] = after["q"][-1][2] if after["q"] else None
            result["shot_line_after_mouse"] = read(p.g.screenshot(path=f"shots/{tag}-mouse.png", timeout=600_000)) or "-"
        for message in said[:20]:
            print("said", tag, message, flush=True)
        result["errors"] = len(said)
        return result
    finally:
        browser.close()


def main_complete(rounds, bundles):
    results = {(name, hand): [] for name, _ in bundles for hand in (False, True)}
    with sync_playwright() as play:
        for i in range(rounds):
            for name, path in bundles:
                for hand in (False, True):
                    mode = "input" if hand else "noinput"
                    r = complete(play, pathlib.Path(path).resolve(), f"{name}-{mode}-{i}", hand)
                    results[name, hand].append(r)
                    print("run", i, name, mode, json.dumps(r), flush=True)

    base = {}

    def cell(name, hand, key, against=None):
        rs = results[name, hand]
        v = [r[key] for r in rs if r[key] not in (None, False)]
        if not v:
            return f"never ({len(rs)}/{len(rs)})"
        med = statistics.median(v)
        text = f"{med:.1f} [{min(v):.1f} .. {max(v):.1f}]" + (f", never {len(rs) - len(v)}/{len(rs)}" if len(v) < len(rs) else "")
        if against:
            base.setdefault(against, med)
            text += f" ({100 * (med / base[against] - 1):+.0f} %)"
        return text

    print("\nseconds after Ctrl+3 as presented by the GPU, median [min .. max]; percent against the first bundle")
    print("version | BUILDING VISIBLE, same input | building visible, no input | first >100k any pass, same input | first >100k any pass, no input | still, no input | N of total, queue left when still | complete, same input | complete, no input")
    for name, _ in bundles:
        rs = results[name, False]
        state = " ".join(sorted({f"{r['built']}/{r['chunks']} q{r['queue_left']}" for r in rs}))
        print(f"{name} | {cell(name, True, 'building_s', 'bi')} | {cell(name, False, 'building_s', 'bn')} |"
              f" {cell(name, True, 'first_s', 'fi')} | {cell(name, False, 'first_s', 'fn')} | {cell(name, False, 'still_s')} | {state} |"
              f" {cell(name, True, 'complete_s', 'input')} | {cell(name, False, 'complete_s')}", flush=True)
    print("\nsingle values in run order, seconds")
    for key in ("building_s", "first_s", "complete_s"):
        for (name, hand), rs in results.items():
            print(f"{key} {name} {'same input' if hand else 'no input'}: {[r[key] for r in rs]}", flush=True)


PHASES = """(() => ({ at: window.__at, end: window.__end, cost: window.__cost, done: window.__done, frames: window.__c.frames,
  log: window.__c.log.map(e => e.slice(0, 4)), q: window.__q, shots: window.__shots }))()"""


def phases(play, path, tag, snap, watch=34):
    """Every frame of the first `watch` seconds after Ctrl+3, with the same pointer input as complete()."""
    browser = play.chromium.launch(args=ARGS)
    try:
        t = et.T(browser, path, None, set())
        ctx = t.context(et.WIDE)
        ctx.add_init_script(COUNT)
        p = t.demo(ctx)
        p.g.set_default_timeout(600_000)
        p.ev(f"window.__reset(); window.__q = []; window.__done = {{}}; window.__tris = {{}}; window.__snap = {str(snap).lower()}")
        start = p.ev("performance.now()")
        t0, moves = time.time(), 0
        p.key("Control+3")
        while time.time() - t0 < watch:
            p.g.wait_for_timeout(250)
            moves += 1
            p.g.mouse.move(600 + moves % 2, 500)
        d = p.ev(PHASES)
    finally:
        browser.close()
    for i, (tick, url) in enumerate(d["shots"]):
        pathlib.Path(f"shots/{tag}-model{i}-tick{tick}.png").write_bytes(base64.b64decode(url.split(",", 1)[1]))
    rows, gpu_free = [], start
    for k in sorted(d["at"], key=int):
        tick, at = int(k), d["at"][k]
        if at < start or k not in d["end"]:
            continue
        draws, tris = d["frames"].get(k, [0, 0])
        linked, link_ms, up, up_ms, draw_ms = d["cost"][k]
        seen = [q for q in d["q"] if q[1] <= tick]
        total = max([q[2] for q in d["q"]] or [0])
        done = d["done"].get(k)
        gpu = done and done - max(d["end"][k], gpu_free)
        gpu_free = done or gpu_free
        rows.append({"tick": tick, "at": round(at - start), "cpu": round(d["end"][k] - at), "link_n": linked, "link_ms": round(link_ms),
                     "up_kb": round(up / 1024), "up_ms": round(up_ms), "draw_ms": round(draw_ms), "draws": draws, "tris": int(tris),
                     "chunks": total - seen[-1][2] if seen else 0, "of": total, "shown": done and round(done - start), "gpu_ms": gpu and round(gpu),
                     "passes": [f"{v}:{n}:{int(x)}" for t_, v, n, x in d["log"] if t_ == tick]})
    return rows


def main_phases(rounds, bundles):
    pathlib.Path("shots").mkdir(exist_ok=True)
    with sync_playwright() as play:
        for i in range(rounds + 1):
            for name, path in bundles:
                tag = f"{name}-pictures" if i == rounds else f"{name}-{i}"
                rows = phases(play, pathlib.Path(path).resolve(), tag, i == rounds)
                print("phases", tag, json.dumps(rows), flush=True)
                model = next((r for r in rows if r["tris"] > 100_000 and r["shown"]), None)
                for r in rows:
                    if (r["draws"] and (not model or r["tick"] <= model["tick"] + 3)) or r["tris"] > 100_000:
                        print(tag, " ".join(f"{k}={v}" for k, v in r.items()), flush=True)


def main():
    if sys.argv[1] == "--phases":
        return main_phases(int(sys.argv[2]), [a.split("=", 1) for a in sys.argv[3:]])
    if sys.argv[1] == "--complete":
        return main_complete(int(sys.argv[2]), [a.split("=", 1) for a in sys.argv[3:]])
    rounds = int(sys.argv[1])
    bundles = [a.split("=", 1) for a in sys.argv[2:]]
    results = {name: [] for name, _ in bundles}
    with sync_playwright() as play:
        for i in range(rounds):
            for name, path in bundles:
                r, (frames, log, why) = one(play, pathlib.Path(path).resolve(), f"shots/{name}-{i}.png")
                results[name].append(r)
                print(i, name, json.dumps({k: round(v, 2) for k, v in r.items()}), flush=True)
                if i == 0:
                    print(i, name, "frames (draws, triangles):", frames, flush=True)
                    ticks = sorted({e[0] for e in log})
                    for tick, view, draws, tris, programs, uploaded in log:
                        print(f"pass {name} frame {ticks.index(tick):2} {view:>10} draws {draws:4} tris {int(tris):8}"
                              f" uploaded_so_far {uploaded:9} {' '.join(programs)}")
                    for line in why:
                        print(name, line)
    print("\nmedian [min .. max]")
    for key in results[bundles[0][0]][0]:
        row = []
        for name, _ in bundles:
            v = [r[key] for r in results[name]]
            row.append(f"{name} {statistics.median(v):.1f} [{min(v):.1f} .. {max(v):.1f}]")
        print(f"{key:18}", " | ".join(row), flush=True)
    for name, path in [] if os.environ.get("NO_WEB3") else bundles:
        run = subprocess.run(
            [sys.executable, str(HERE / "editor_test.py"), path, "--only", "web_3_plan_3d_switch_and_the_project_tree",
             "--shots", f"shots/web3-{name}"],
            capture_output=True, text=True, timeout=900,
        )
        print(f"\n== web_3 itself, {name}: exit {run.returncode}")
        print("\n".join((run.stdout + run.stderr).splitlines()[-12:]), flush=True)


if __name__ == "__main__":
    main()
