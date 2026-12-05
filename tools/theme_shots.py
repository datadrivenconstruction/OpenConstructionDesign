# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: first start, a model and the AI panel in en/de/es/ar, light and dark."""
import json
import shutil
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

VER = sys.argv[1]
OUT = os.path.abspath(f"shots/{VER}")
os.makedirs(OUT, exist_ok=True)
DDC = os.path.abspath("target/debug/ddc.exe")
APP = os.path.abspath("target/debug/ddc-app.exe")
LOG = open(f"{OUT}/log.txt", "w", encoding="utf8")


def sh(cmd, timeout=300, env=None):
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, encoding="utf8", errors="replace", env=env)
    LOG.write(" ".join(cmd[:3]) + f" -> {r.returncode}\n{r.stdout[-1500:]}\n{r.stderr[-1500:]}\n")
    LOG.flush()
    return r


def model():
    cur = f"{OUT}/m0.ddc"
    sh([DDC, "new", cur, "--levels", "2", "--force"])
    steps = [
        ("create_elements", {"title": "Walls", "cat": "wall", "items": [
            {"a": [0, 0], "b": [9, 0]}, {"a": [9, 0], "b": [9, 7]}, {"a": [9, 7], "b": [0, 7]},
            {"a": [0, 7], "b": [0, 0]}, {"a": [5, 0], "b": [5, 7]}]}),
        ("create_elements", {"title": "Rooms", "cat": "room", "items": [
            {"point": [2.5, 3.5], "name": "Living"}, {"point": [7, 3.5], "name": "Kitchen"}]}),
    ]
    for i, (t, a) in enumerate(steps, 1):
        nxt = f"{OUT}/m{i}.ddc"
        sh([DDC, "tool", t, json.dumps(a), "--project", cur, "--out", nxt, "--force"])
        cur = nxt if os.path.exists(nxt) else cur
    return cur


DDCF = model()
SCENES = {
    "start": "frames 20\nshot {n}.png\n",
    "wizard": "onboard 1\nframes 20\nshot {n}.png\n",
    "model": "open {m}\nframes 12\nfit\nat 2.5,0\nframes 12\nshot {n}_plan.png\n"
             "run view.3d\nwait 8\ncam -6,-9,9 4.5,3.5,1\nframes 20\nshot {n}_3d.png\n",
    "ai": "open {m}\nframes 12\nfit\nai-demo steps\nai-wait 10\nframes 30\nshot {n}.png\n",
}


def run(job):
    lang, theme, scene = job
    n = f"{lang}_{theme}_{scene}"
    f = f"{OUT}/{n}.txt"
    m = f"{OUT}/{n}.ddc"  # one copy per process: an open project is locked
    shutil.copy(DDCF, m)
    open(f, "w", encoding="utf8").write(f"size 1400x900\nscale 1\nlang {lang}\ntheme {theme}\n" + SCENES[scene].format(n=n, m=m))
    try:
        r = sh([APP, "--ui-shot", f, "--no-recovery"], 240)
        if r.returncode:
            open(f"{OUT}/{n}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(n, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(n, "timeout", flush=True)


jobs = [(l, t, s) for l in ("en", "de", "es", "ar") for t in ("light", "dark") for s in SCENES if len(sys.argv) < 3 or s in sys.argv[2:]]
with ThreadPoolExecutor(3) as pool:
    list(pool.map(run, jobs))
