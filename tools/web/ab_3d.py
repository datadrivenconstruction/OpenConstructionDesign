# SPDX-License-Identifier: AGPL-3.0-or-later
"""The first 3D picture of web_3 for several bundles in turns: ab_3d.py ROUNDS name=dir ..."""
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
  const S = window.__c = { linked: 0, link_ms: 0, shader_bytes: 0 };
  let gen = 0, drawn = -1, tick = 0;
  const reset = () => Object.assign(S, { draws: 0, tris: 0, passes: 0, uploaded: 0, frames: {}, log: [] });
  let view = '', programs = 0, program = '';
  reset(); window.__reset = reset;
  const raf = window.requestAnimationFrame.bind(window);
  let prev = 0;
  window.__gaps = [];
  const beat = t => { if (prev) window.__gaps.push([t - prev, tick]); prev = t; raf(beat); };
  raf(beat);
  window.__at = {}; window.__busy = 0;
  new PerformanceObserver(l => { for (const e of l.getEntries()) window.__busy += e.duration; }).observe({ type: 'longtask' });
  window.requestAnimationFrame = f => raf(t => { tick++; window.__at[tick] = performance.now(); return f(t); });
  const wrap = (name, fn) => { const o = G[name]; G[name] = function (...a) { return fn.call(this, o, a); }; };
  wrap('bindFramebuffer', function (o, a) { if (a[0] !== this.READ_FRAMEBUFFER) gen++; return o.apply(this, a); });
  const timed = function (o, a) { const t = performance.now(); const r = o.apply(this, a); S.link_ms += performance.now() - t; return r; };
  wrap('linkProgram', function (o, a) { S.linked++; return timed.call(this, o, a); });
  wrap('getProgramParameter', timed);
  wrap('getShaderParameter', timed);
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
      S.draws++; S.tris += tris;
      if (gen !== drawn) { S.passes++; drawn = gen; S.log.push([tick, view, 0, 0, [], S.uploaded]); }
      const e = S.log[S.log.length - 1];
      if (e) { e[2]++; e[3] += tris; if (!e[4].includes(program)) e[4].push(program); }
      const f = S.frames[tick] ||= [0, 0]; f[0]++; f[1] += tris;
      return o.apply(this, a);
    });
  wrap('bufferSubData', function (o, a) {
    const d = a[2], size = d.BYTES_PER_ELEMENT || 1;
    S.uploaded += a[4] ? a[4] * size : d.byteLength - (a[3] || 0) * size;
    return o.apply(this, a);
  });
  wrap('bufferData', function (o, a) { if (typeof a[1] !== 'number') S.uploaded += a[4] || a[1].byteLength; return o.apply(this, a); });
  wrap('texSubImage2D', function (o, a) { if (a.length > 7) S.uploaded += a[4] * a[5] * 4; return o.apply(this, a); });
  wrap('texSubImage3D', function (o, a) { if (a.length > 9) S.uploaded += a[5] * a[6] * a[7] * 4; return o.apply(this, a); });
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
# [app frames drawn, frames that drew, main-thread busy ms, time of the last model frame, its triangles]
PROBE = """(() => { const f = {}; for (const [t, , , n] of window.__c.log) f[t] = (f[t] || 0) + n;
  const m = Object.keys(f).map(Number).sort((a, b) => a - b).filter(t => f[t] > 100000), t = m[m.length - 1];
  return [JSON.parse(window.ddc.ed.screen() || '{"frame":0}').frame, Object.keys(window.__c.frames).length,
          window.__busy, t ? window.__at[t + 1] || window.__at[t] : 0, t ? f[t] : 0,
          m.map(k => [window.__at[k + 1] || window.__at[k], f[k]])]; })()"""


def labelled(crop, ref):
    from PIL import Image, ImageChops
    a, b = (Image.open(io.BytesIO(x)).convert("L") for x in (crop, ref))
    return sum(1 for v in ImageChops.difference(a, b).getdata() if v > 40) > 40


def read(crop):
    """The label as tesseract reads it: "45/54", or "" when there is no label."""
    from PIL import Image
    if not shutil.which("tesseract"):
        return "?"
    im = Image.open(io.BytesIO(crop)).convert("L")
    out = io.BytesIO()
    im.resize((im.width * 5, im.height * 5), Image.LANCZOS).save(out, "PNG")
    text = subprocess.run(["tesseract", "-", "-", "--psm", "7"], input=out.getvalue(), capture_output=True).stdout.decode(errors="replace")
    m = re.search(r"(\d+)\s*/\s*(\d+)", text)
    return f"{m[1]}/{m[2]}" if m else ""


def complete(play, path, tag, limit=90, stall=20):
    """Ctrl+3, then no input at all; afterwards the pointer is moved to get the reference picture."""
    browser = play.chromium.launch(args=ARGS)
    try:
        t = et.T(browser, path, None, set())
        ctx = t.context(et.WIDE)
        ctx.add_init_script(COUNT)
        said = []
        ctx.on("console", lambda m: said.append(f"console {m.type}: {m.text[:300]}") if m.type in ("error", "warning") else None)
        ctx.on("weberror", lambda e: said.append(f"pageerror: {str(e.error)[:300]}"))
        p = t.demo(ctx)
        p.g.set_default_timeout(600_000)
        p.ev("window.__reset(); window.__busy = 0")
        t0, start = time.time(), p.ev("performance.now()")
        p.key("Control+3")
        samples, last, since, busy = [], None, time.time(), 0
        while time.time() - t0 < limit:
            p.g.wait_for_timeout(max(50, int(1000 * (len(samples) + 1 - (time.time() - t0)))))
            frame, drew, total_busy, _, tris, _ = p.ev(PROBE)
            now = time.time() - t0
            samples.append((now, frame, drew, total_busy - busy, tris, p.g.screenshot(clip=LABEL, timeout=600_000)))
            busy = total_busy
            if frame != last:
                last, since = frame, time.time()
            elif time.time() - since > stall and now > stall + 10:
                break
        model = p.ev(PROBE)[5]

        def state(when):
            frame = p.ev(PROBE)[0]
            crop = p.g.screenshot(clip=LABEL, timeout=600_000)
            print(f"state {tag} {when}: app_frame={frame} t={time.time() - t0:.0f}s ddc_error={p.ev('String(window.ddc.error || null)')}"
                  f" label_crop={read(crop) or '-'}", flush=True)
            return frame

        state("watch ended")
        p.g.wait_for_timeout(30_000)
        asleep = state("30s later, still no input")
        for k in range(20):
            p.g.mouse.move(600 + k * 4, 500)
            p.g.wait_for_timeout(250)
        print(f"state {tag} new app frames from the mouse: {state('after 5s of mouse') - asleep}", flush=True)
        first = p.g.screenshot(path=f"shots/{tag}.png", timeout=600_000)
        p.g.wait_for_timeout(3000)
        still = first == p.g.screenshot(timeout=600_000)
        i, quiet, last, t1 = 0, time.time(), None, time.time()
        while time.time() - t1 < 60 and (time.time() - t1 < 10 or time.time() - quiet < 5):
            p.g.mouse.move(600 + (i % 30) * 4, 500 + (i % 7) * 4)
            i += 1
            p.g.wait_for_timeout(150)
            key = (p.ev(PROBE)[4], p.g.screenshot(clip=LABEL, timeout=600_000))
            if key != last:
                last, quiet = key, time.time()
        p.g.mouse.move(5, 5)
        p.settle(2, 600)
        p.g.screenshot(path=f"shots/{tag}-after-input.png", timeout=600_000)
        ref_crop, ref = p.g.screenshot(clip=LABEL, timeout=600_000), p.ev(PROBE)[4]
        for line in said[:40]:
            print("said", tag, line, flush=True)
        print("said", tag, f"{len(said)} errors/warnings/pageerrors", flush=True)
        drawn = 0
        for now, frame, drew, b, tris, crop in samples:
            print(f"sec {tag} t={now:5.1f} frames_drawn={drew:3} (+{drew - drawn}) app_frame={frame} busy_ms={b:6.0f}"
                  f" label={read(crop) if labelled(crop, ref_crop) else '-'} model_tris={int(tris)}", flush=True)
            drawn = drew
        tail = samples[-3:]
        done = still and not any(labelled(x[5], ref_crop) for x in tail) and abs(tail[-1][4] - ref) <= 0.01 * ref
        at = next((when for when, n in model if n >= 0.99 * ref), None) if done else None
        return {"complete_s": round((at - start) / 1000, 2) if at else None, "end_label": read(samples[-1][5]) if labelled(samples[-1][5], ref_crop) else "-",
                "end_tris": int(tail[-1][4]), "reference_tris": int(ref), "reference_label": read(ref_crop) or "-",
                "picture_still": still, "frames_drawn": samples[-1][2], "busy_s": round(busy / 1000, 1), "watched_s": round(samples[-1][0], 1)}
    finally:
        browser.close()


def main_complete(rounds, bundles):
    results = {name: [] for name, _ in bundles}
    with sync_playwright() as play:
        for i in range(rounds):
            for name, path in bundles:
                r = complete(play, pathlib.Path(path).resolve(), f"{name}-{i}")
                results[name].append(r)
                print("run", i, name, json.dumps(r), flush=True)
    print("\ncomplete with no input, seconds after Ctrl+3")
    for name, rs in results.items():
        times = [r["complete_s"] for r in rs if r["complete_s"] is not None]
        med = f"median {statistics.median(times):.1f} [{min(times):.1f} .. {max(times):.1f}]" if times else "no time"
        print(f"{name}: complete {len(times)}/{len(rs)}, {med}, never complete {len(rs) - len(times)};"
              f" end labels {[r['end_label'] for r in rs]}; frames {[r['frames_drawn'] for r in rs]}", flush=True)


def main():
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
