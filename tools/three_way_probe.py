# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throwaway. build | run <quality> <rounds> <minutes> <size> <set>: every build and mode once per round, order turned each round."""
import json, os, re, shutil, statistics, subprocess, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import perf_budget as b

JOINED = "4fe9f89138fbc5f4539878e294bc9a20f14cc899"
COMMITS = {"joined": JOINED, "v2.0.8": "8b5ee24cd3085bfaf115f25cb5d346989ecfed7f"}
EXE = ".exe" if os.name == "nt" else ""
UP = os.path.dirname(b.ROOT)
BIN = os.path.join(UP, "three_bin")
# the app starts a software adapter on lean programs (`new_on`), the bench does not: "app" in a name = as the app.
# v2.0.8 has one kind only. joined-bench differs from joined-app by that alone, joined-culloff-app by culling alone.
COPIES = {"joined": ["joined-app", "joined-bench", "joined-culloff-app"], "v2.1.2": ["v2.1.2-app"], "v2.0.8": ["v2.0.8"]}
NEW = "    let mut renderer = Renderer::new(&rig.device, rig.targets(), scene);\n    renderer.set_occlusion("
NEW_ON = """    let name = std::env::current_exe().ok().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()));
    let lean = name.is_some_and(|n| n.ends_with("-app"));
    eprintln!("LEAN {lean}");
    let mut renderer = if lean {
        Renderer::new_on(&rig.device, rig.targets(), scene, &info)
    } else {
        Renderer::new(&rig.device, rig.targets(), scene)
    };
    renderer.set_occlusion("""
RIG = "    renderer.set_occlusion(&rig.device, info.backend != wgpu::Backend::Gl);\n    renderer.set_adapter(&info);\n"
CULL = """    let on = !std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains("culloff"));
    renderer.set_placement_cull(&rig.device, on.then_some(rig.down));
    eprintln!("CULLING asked={on} is={}", renderer.chunks.placement_culling());
"""


DOWN = [("    pub(crate) info: wgpu::AdapterInfo,\n", "    pub(crate) info: wgpu::AdapterInfo,\n    down: wgpu::DownlevelFlags,\n"),
        ("    let info = adapter.get_info();\n    let view", "    let info = adapter.get_info();\n    let down = adapter.get_downlevel_capabilities().flags;\n    let view"),
        ("        info,\n        color,\n", "        info,\n        down,\n        color,\n")]


MARK = """
/// Throwaway: ends the passes recorded so far, waits for them and says what they took.
fn mark(device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, t: &mut std::time::Instant, name: &str) {
    if std::env::var_os("DDC_PASSES").is_none() {
        return;
    }
    let cpu = t.elapsed();
    let done = std::mem::replace(enc, device.create_command_encoder(&Default::default()));
    queue.submit([done.finish()]);
    let _ = device.poll(wgpu::PollType::Wait);
    eprintln!("PASS {name} {:.3} {:.3}", cpu.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3);
    *t = std::time::Instant::now();
}

fn skips(what: &str) -> bool {
    std::env::var("DDC_SKIP").is_ok_and(|v| v.split(',').any(|x| x == what))
}
"""
CORNER = 'if skips("pixels") { pass.set_scissor_rect(0, 0, 1, 1); }'
FRAME = """        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let s = r.chunks.frame_stats();
        eprintln!("FRAME {ms:.3} {cpu:.3} {:.3} {} {} {} {}", rest.elapsed().as_secs_f64() * 1e3, s.triangles, s.draws, s.occluded, r.frame_samples().unwrap_or(0));
        (ms, cpu)
"""


def m(name):
    return f'        mark(device, queue, enc, &mut lap, "{name}");\n'


def patch(name, tree):
    src = os.path.join(tree, "crates", "render", "src")
    call = "        r.prepare(&self.device, &self.queue, &mut enc, &u, self.size);\n"
    swap(os.path.join(src, "synth.rs"), (call, call + "        let rest = Instant::now();\n"),
         ("        (t.elapsed().as_secs_f64() * 1000.0, cpu)\n", FRAME), *([(NEW, NEW_ON)] if name != "v2.0.8" else []), *([(RIG, RIG + CULL), *DOWN] if name == "joined" else []))
    path = os.path.join(src, "renderer.rs")
    with open(path, encoding="utf-8") as f:
        text = f.read()
    px = "_" if name == "v2.0.8" else "px"
    top = "        let started = web_time::Instant::now();\n"
    shadow = f"        if let (true, Some(({px}, shadow_view))) = (shadow_due, self.shadow_map.as_ref()) {{\n"
    early = "        self.chunks.run_cull_early(enc);\n"
    pre = "        {\n            let mut pass = depth_pass(enc, &f.depth1"
    late, gate, ssao = "        if two_pass {\n", "        if let Some(sources) = &f.gate_bg {\n", "        if ssao {\n"
    main = '        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {\n            label: Some("ddc-main"),\n'
    hdr = "        if let (Some(h), Some(p)) = (f.hdr.as_ref(), self.hdr_pipes.as_ref()) {\n"
    conv = "        if self.accum.converging(self.accum_max) {\n"
    group = "        pass.set_bind_group(1, &f.main_bg"
    depth = "            pass.set_pipeline(&self.prepass_pipeline);\n"
    lines = re.search(r"self\.chunks\.draw_lines\([^;]*\)", text).group(0)
    joined = name == "joined"
    pairs = [(top, top + "        let mut lap = std::time::Instant::now();\n"),
             ("        let occlusion = self.chunks.cfg.occlusion\n", '        let occlusion = !skips("occlusion") && self.chunks.cfg.occlusion\n'),
             (pre, m("shadow") + pre), (main, m("ssao") + main), ("        drop(pass);\n", "        drop(pass);\n" + m("main")),
             (hdr, m("oit") + hdr), (conv, m("accum") + conv), (group, f"        {CORNER}\n" + group),
             (lines, f'if skips("lines") {{ Default::default() }} else {{ {lines} }}')]
    if joined:
        pairs += [(early, m("prepare") + early + m("cull-early")), (late, m("prepass") + late), (gate, m("prepass-late") + gate), (ssao, m("gate") + ssao)]
    else:
        pairs += [(shadow, m("prepare") + shadow), (ssao, m("prepass") + ssao)]
    swap(path, *pairs)
    swap(path, (depth, depth + f"            {CORNER}\n"), times=2 if joined else 1)
    with open(path, "a", encoding="utf-8", newline="\n") as f:
        f.write(MARK)


def swap(path, *pairs, times=1):
    with open(path, encoding="utf-8", newline="") as f:
        s = f.read().replace("\r\n", "\n")
    for old, new in pairs:
        if s.count(old) != times:
            raise SystemExit(f"{path}: {s.count(old)} times {old!r}")
        s = s.replace(old, new)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(s)


def build(names, check=False):
    os.makedirs(BIN)
    for name, sha in ((n, COMMITS[n]) for n in names):
        tree = os.path.join(UP, "three_" + name)
        subprocess.run(["git", "fetch", "-q", "--depth", "1", "origin", sha], cwd=b.ROOT, check=True)
        subprocess.run(["git", "worktree", "add", "-q", "--detach", tree, "FETCH_HEAD"], cwd=b.ROOT, check=True)
        patch(name, tree)
        t0 = time.time()
        env = {**os.environ, "CARGO_TARGET_DIR": os.path.join(UP, "three_target")}
        if check:
            subprocess.run(["cargo", "check", "-q", "--locked", "-p", "ddc-app", "--bin", "ddc-app"], cwd=tree, env=env, check=True)
            print(f"compiles: {name} {sha} in {(time.time() - t0) / 60:.1f} min", flush=True)
            continue
        subprocess.run(["cargo", "build", "-q", "--release", "--locked", "-p", "ddc-app", "--bin", "ddc-app"], cwd=tree, env=env, check=True)
        made = os.path.join(UP, "three_target", "release", "ddc-app" + EXE)
        for out in COPIES[name]:
            shutil.copy2(made, os.path.join(BIN, out + EXE))
        print(f"built {name} {sha} in {(time.time() - t0) / 60:.1f} min", flush=True)


SPLIT = re.compile(r"generate (\d+) ms \| setup (\d+) ms \| settle (\d+) ms \((\d+) frames\)")
KEYS = ("generate", "setup", "first_frame_ms", "settle", "gpu_full_ms", "orbit_fps", "still")


PLAIN, PASSES = {}, {"DDC_PASSES": "1"}
BOTH = (("plain", PLAIN), ("passes", PASSES))
SETS = {
    "all": [(n, m, e) for n in ("v2.0.8", "joined-app", "joined-culloff-app") for m, e in BOTH] + [("joined-bench", "plain", PLAIN)],
    "releases": [(n, m, e) for n in ("joined-app", "v2.0.8") for m, e in BOTH] + [("joined-bench", "plain", PLAIN)],
    # without pixels nothing hides anything: its partner is the run with occlusion off, same triangles
    "split": [(n, m, {**PASSES, "DDC_SKIP": m}) for n in ("joined-app", "v2.0.8") for m in ("lines", "occlusion", "pixels,occlusion")],
}
ORBIT = 20


def frames(text):
    """One dict per frame: its own line and the passes that came before it."""
    out, passes = [], {}
    for line in text.splitlines():
        w = line.split()
        if w[:1] == ["PASS"] and len(w) == 4:
            passes[w[1]] = float(w[3])
        elif w[:1] == ["FRAME"] and len(w) == 8:
            ms, cpu, rest = map(float, w[1:4])
            out.append({"total": ms, "cpu": cpu, **passes, "rest": rest, **dict(zip(("triangles", "draws", "occluded", "samples"), map(int, w[4:])))})
            passes = {}
    return out


def phases(fr, settle):
    if len(fr) < settle + 2 * ORBIT + 1:
        raise ValueError(f"{len(fr)} frames, {settle} of them the first picture")
    keys = list(dict.fromkeys(k for f in fr for k in f))
    counts = ("triangles", "draws", "occluded", "samples")
    first = {k: (max if k in counts else sum)(f.get(k, 0) for f in fr[:settle]) for k in keys}
    mid = lambda rows: {k: statistics.median(f.get(k, 0) for f in rows) for k in keys}
    return {"frame1": fr[0], "picture": first, "orbit": mid(fr[settle:settle + ORBIT]), "still": mid(fr[-ORBIT:])}


def once(name, quality, size, extra):
    out = os.path.join(BIN, "out.jsonl")
    if os.path.exists(out):
        os.remove(out)
    try:
        p = subprocess.run([os.path.join(BIN, name + EXE), "--bench", f"synthetic:{size}", "--frames", str(ORBIT), "--size", "640x360",
                            "--synthetic-quality", quality, "--bench-jsonl", out], capture_output=True, text=True, timeout=900, env={**os.environ, **extra})
    except subprocess.TimeoutExpired:
        return None, "over 900 s"
    text = p.stdout + "\n" + p.stderr
    said = " ".join(x for x in text.splitlines() if x.startswith(("CULLING", "LEAN")))
    if p.returncode or not os.path.exists(out):
        return None, f"exit {p.returncode}: {text[-300:]}"
    with open(out, encoding="utf-8") as f:
        r = json.loads(f.read().splitlines()[-1])
    part = SPLIT.search(text)
    if not part or r.get("first_frame_ms") is None:
        return None, f"no split: {text[-300:]}"
    split = dict(zip(("generate", "setup", "settle", "settle_frames"), map(int, part.groups())))
    try:
        ph = phases(frames(p.stderr), split["settle_frames"])
    except ValueError as e:
        return None, str(e)
    top = {**split, "first_frame_ms": r["first_frame_ms"], **b.render_figures(r), "still": (r.get("still") or {}).get("p50_ms")}
    return {**top, "phases": ph}, said


def run(quality, rounds, minutes, size, which):
    t0 = time.time()
    todo = [x for x in SETS[which] if os.path.exists(os.path.join(BIN, x[0] + EXE))]
    for name in sorted({x[0] for x in SETS[which]} - {x[0] for x in todo}):
        print(f"THREE {quality} {size}: {name} NOT MEASURED, it was not built")
    got = {(n, m): [] for n, m, _ in todo}
    for n in range(rounds):
        if n and (time.time() - t0) * (n + 1) / n > minutes * 60:
            print(f"THREE {quality} {size}: stopped after {n} rounds, no time for another")
            break
        for name, mode, extra in todo if n % 2 == 0 else todo[::-1]:
            t1 = time.time()
            r, said = once(name, quality, size, extra)
            print(f"THREE {quality} {size} round {n + 1} {name} {mode}: {json.dumps(r)} {said} ({time.time() - t1:.0f} s)", flush=True)
            if r:
                got[name, mode].append(r)
    for (name, mode), rows in got.items():
        head = f"THREE {quality} {size} MEDIAN {name:<18} {mode:<16}"
        for k in KEYS:
            v = [x[k] for x in rows if x.get(k)]
            if v:
                print(f"{head} {k:<14} {statistics.median(v):10.3f}  scatter {(max(v) - min(v)) / statistics.median(v) * 100:4.0f} %  n={len(v)}")
        for ph in ("frame1", "picture", "orbit", "still") if rows else ():
            keys = dict.fromkeys(k for x in rows for k in x["phases"][ph])
            print(f"{head} {ph:<8} " + " ".join(f"{k}={statistics.median(x['phases'][ph].get(k, 0) for x in rows):.1f}" for k in keys))
    return len(todo) < len(SETS[which]) or any(len(v) < 2 for v in got.values())


if __name__ == "__main__":
    a = sys.argv
    sys.exit(build(a[2:], a[1] == "check") if a[1] in ("build", "check") else run(a[2], int(a[3]), float(a[4]), int(a[5]), a[6]))
