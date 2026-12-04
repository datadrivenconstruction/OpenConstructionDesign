# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: English pictures of the AI control for the product site, on a house that is in the model."""
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
HOUSE = os.path.abspath("shots/house.ddc").replace("\\", "/")
BUILD = "ai-demo build\nai-wait 30\n"
STATES = {
    "build_draft": ("", BUILD + "frames 30\n", None),
    "ext_running": (f"open {HOUSE}\n", "ai-demo ext\nwait 2\nframes 12\n", None),
    "ext_draft": (f"open {HOUSE}\n", "ai-demo ext\nai-wait 30\nframes 30\n", None),
    "tab_changed": ("", BUILD + "ai-apply\nframes 20\n", "changed"),
    "tab_params": ("", BUILD + "ai-apply\nframes 20\n", "params"),
    "tab_checks": ("", BUILD + "ai-apply\nframes 20\n", "checks"),
    "tab_totals": ("", BUILD + "ai-apply\nframes 20\n", "totals"),
    "model_state": (f"open {HOUSE}\n", "run view.warnings\nframes 12\n", None),
}


def go(name, body, env_extra=None, limit=300):
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    env = dict(os.environ, **(env_extra or {}))
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=limit, encoding="utf8", errors="replace", env=env)
        open(f"shots/{name}.out", "w", encoding="utf8").write(str(r.returncode) + "\n" + r.stdout[-2500:] + r.stderr[-2500:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


def run(job):
    theme, size, state = job
    pre, body, tab = STATES[state]
    name = f"en_{theme}_{size}_{state}"
    head = f"size {size}\nscale 1\nlang en\ntheme {theme}\n{pre}frames 12\n"
    go(name, head + body + f"shot {name}.png\n", {"DDC_SHOT_TAB": tab} if tab else None)


# the house the AI built and the person applied; the other pictures open it
go("house", f"size 1920x1080\nscale 1\nlang en\ntheme light\nframes 12\n{BUILD}ai-apply\nframes 20\nsave {HOUSE}\nshot house.png\n")
jobs = [(t, s, k) for k in STATES for t in ("light", "dark") for s in ("1920x1080", "1280x800")]
with ThreadPoolExecutor(3) as pool:
    list(pool.map(run, jobs))
