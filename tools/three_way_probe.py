# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throwaway. build | run <quality> <rounds> <minutes>: every build once per round, order turned each round."""
import json, os, re, shutil, statistics, subprocess, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import perf_budget as b

JOINED = "4fe9f89138fbc5f4539878e294bc9a20f14cc899"
COMMITS = {"joined": JOINED, "v2.1.2": "0a23952669ad60e5a81d53b024a4e2a550a8ce96", "v2.0.8": "8b5ee24cd3085bfaf115f25cb5d346989ecfed7f"}
EXE = ".exe" if os.name == "nt" else ""
UP = os.path.dirname(b.ROOT)
BIN = os.path.join(UP, "three_bin")
BUILDS = ["joined-cullon", "v2.1.2", "v2.0.8", "joined-culloff"]
RIG = "    renderer.set_occlusion(&rig.device, info.backend != wgpu::Backend::Gl);\n    renderer.set_adapter(&info);\n"
CULL = """    let on = std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains("cullon"));
    renderer.set_placement_cull(&rig.device, on.then_some(rig.down));
    eprintln!("CULLING asked={on} is={}", renderer.chunks.placement_culling());
"""


DOWN = [("    pub(crate) info: wgpu::AdapterInfo,\n", "    pub(crate) info: wgpu::AdapterInfo,\n    down: wgpu::DownlevelFlags,\n"),
        ("    let info = adapter.get_info();\n    let view", "    let info = adapter.get_info();\n    let down = adapter.get_downlevel_capabilities().flags;\n    let view"),
        ("        info,\n        color,\n", "        info,\n        down,\n        color,\n")]


def swap(path, *pairs):
    with open(path, encoding="utf-8", newline="") as f:
        s = f.read().replace("\r\n", "\n")
    for old, new in pairs:
        if s.count(old) != 1:
            raise SystemExit(f"{path}: {s.count(old)} times {old!r}")
        s = s.replace(old, new)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(s)


def build():
    os.makedirs(BIN)
    for name, sha in COMMITS.items():
        tree = os.path.join(UP, "three_" + name)
        subprocess.run(["git", "fetch", "-q", "--depth", "1", "origin", sha], cwd=b.ROOT, check=True)
        subprocess.run(["git", "worktree", "add", "-q", "--detach", tree, "FETCH_HEAD"], cwd=b.ROOT, check=True)
        if name == "joined":
            swap(os.path.join(tree, "crates", "render", "src", "synth.rs"), (RIG, RIG + CULL), *DOWN)
        t0 = time.time()
        env = {**os.environ, "CARGO_TARGET_DIR": os.path.join(UP, "three_target")}
        subprocess.run(["cargo", "build", "-q", "--release", "--locked", "-p", "ddc-app", "--bin", "ddc-app"], cwd=tree, env=env, check=True)
        made = os.path.join(UP, "three_target", "release", "ddc-app" + EXE)
        for out in ([name] if name != "joined" else ["joined-cullon", "joined-culloff"]):
            shutil.copy2(made, os.path.join(BIN, out + EXE))
        print(f"built {name} {sha} in {(time.time() - t0) / 60:.1f} min", flush=True)


SPLIT = re.compile(r"generate (\d+) ms \| setup (\d+) ms \| settle (\d+) ms \((\d+) frames\)")
KEYS = ("generate", "setup", "first_frame_ms", "settle", "gpu_full_ms", "orbit_fps", "still")


def once(name, quality, size):
    out = os.path.join(BIN, "out.jsonl")
    if os.path.exists(out):
        os.remove(out)
    try:
        p = subprocess.run([os.path.join(BIN, name + EXE), "--bench", f"synthetic:{size}", "--frames", "20", "--size", "640x360",
                            "--synthetic-quality", quality, "--bench-jsonl", out], capture_output=True, text=True, timeout=900)
    except subprocess.TimeoutExpired:
        return None, "over 900 s"
    said = " ".join(x for x in (p.stdout + p.stderr).splitlines() if x.startswith("CULLING"))
    if p.returncode or not os.path.exists(out):
        return None, f"exit {p.returncode}: {(p.stdout + p.stderr)[-300:]}"
    with open(out, encoding="utf-8") as f:
        r = json.loads(f.read().splitlines()[-1])
    part = SPLIT.search(p.stdout + p.stderr)
    if not part or r.get("first_frame_ms") is None:
        return None, f"no split: {(p.stdout + p.stderr)[-300:]}"
    split = dict(zip(("generate", "setup", "settle", "settle_frames"), map(int, part.groups())))
    return {**split, "first_frame_ms": r["first_frame_ms"], **b.render_figures(r), "still": (r.get("still") or {}).get("p50_ms")}, said


def run(quality, rounds, minutes, size):
    t0, got = time.time(), {n: [] for n in BUILDS}
    for n in range(rounds):
        if n and (time.time() - t0) * (n + 1) / n > minutes * 60:
            print(f"THREE {quality} {size}: stopped after {n} rounds, no time for another")
            break
        for name in BUILDS if n % 2 == 0 else BUILDS[::-1]:
            t1 = time.time()
            r, said = once(name, quality, size)
            print(f"THREE {quality} {size} round {n + 1} {name}: {json.dumps(r)} {said} ({time.time() - t1:.0f} s)", flush=True)
            if r:
                got[name].append(r)
    for name, rows in got.items():
        for k in KEYS:
            v = [x[k] for x in rows if x.get(k)]
            if v:
                print(f"THREE {quality} {size} MEDIAN {name:<15} {k:<12} {statistics.median(v):10.3f}  scatter {(max(v) - min(v)) / statistics.median(v) * 100:4.0f} %  n={len(v)}")
    return any(len(v) < 2 for v in got.values())


if __name__ == "__main__":
    sys.exit(build() if sys.argv[1] == "build" else run(sys.argv[2], int(sys.argv[3]), float(sys.argv[4]), int(sys.argv[5])))
