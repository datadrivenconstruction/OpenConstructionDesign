# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: English pictures of the AI control for the product site, on a house that is in the model."""
import os
import shutil
import subprocess
from concurrent.futures import ThreadPoolExecutor

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
HOUSE = os.path.abspath("shots/house.ddc").replace("\\", "/")
BUILD = "ai-demo build\nai-wait 30\n"
SIZE = "1600x1000"  # at scale 2 the pictures are 3200x2000
STATES = {
    "build_draft": ("", BUILD + "frames 30\n", None),
    "ext_running": ("H", "ai-demo ext\nwait 2\nframes 12\n", None),
    "ext_draft": ("H", "ai-demo ext\nai-wait 30\nfit\nframes 30\n", None),
    "tab_changed": ("", BUILD + "ai-apply\nframes 20\n", "changed"),
    "tab_params": ("", BUILD + "ai-apply\nframes 20\n", "params"),
    "tab_checks": ("", BUILD + "ai-apply\nframes 20\n", "checks"),
}


def go(name, body, env_extra=None, limit=900):
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    env = dict(os.environ, **(env_extra or {}))
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=limit, encoding="utf8", errors="replace", env=env)
        open(f"shots/{name}.out", "w", encoding="utf8").write(str(r.returncode) + "\n" + r.stdout[-2500:] + r.stderr[-2500:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


def run(state):
    pre, body, tab = STATES[state]
    name = f"en_light_{state}"
    if pre == "H":  # each picture opens its own copy: one file cannot be open twice
        h = os.path.abspath(f"shots/house_{state}.ddc").replace("\\", "/")
        shutil.copy(HOUSE, h)
        pre = f"open {h}\nfit\n"
    head = f"size {SIZE}\nscale 2\nlang en\ntheme light\n{pre}frames 12\n"
    go(name, head + body + f"shot {name}.png\n", {"DDC_SHOT_TAB": tab} if tab else None)


# the house the AI built and the person applied; the other pictures open copies of it
go("house", f"size {SIZE}\nscale 1\nlang en\ntheme light\nframes 12\n{BUILD}ai-apply\nframes 20\nsave {HOUSE}\nshot house.png\n")
with ThreadPoolExecutor(3) as pool:
    list(pool.map(run, STATES))
for f in os.listdir("shots"):
    if f.startswith("house_") and f.endswith(".ddc"):
        os.remove(f"shots/{f}")
