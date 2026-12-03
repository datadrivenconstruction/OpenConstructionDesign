# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the Parameters and Totals tabs under an applied result, as pictures."""
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
HOUSE = "ai-demo pinned:build\nai-wait 30\nai-apply\nframes 20\n"
# a wall of the person's own first, so that the AI's walls may share its type
STEPS = "run arch.wall\nat 20,0\nat 25,0\nkey escape\nkey escape\nai-demo steps\nai-wait 30\nai-apply\nframes 20\n"
STATES = {
    "params": STEPS,
    "params_house": HOUSE,
    "params_moved": STEPS,
    "params_refused": STEPS,
    "params_share": STEPS,
    "params_all": STEPS,
    "totals": STEPS,
    "totals_house": HOUSE,
    "params_float": STEPS.replace("pinned:", ""),
    "totals_float": STEPS.replace("pinned:", ""),
    "totals_down": HOUSE,
}


def run(job):
    lang, theme, size, state = job
    name = f"{lang}_{theme}_{size}_{state}"
    f = f"shots/{name}.txt"
    w, h = (int(v) for v in size.split("x"))
    x = (w - 480) if lang != "ar" else (200 if w == 1280 else 480)
    extra = f"scroll {x},{h // 2} 0,-900\nframes 20\n" if state.endswith("_down") else ""
    with open(f, "w", encoding="utf8") as out:
        out.write(f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nframes 12\n{STATES[state]}ai-wait 10\n{extra}frames 20\nshot {name}.png\n")
    env = dict(os.environ, DDC_SHOT_TAB=state)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=300, encoding="utf8", errors="replace", env=env)
        if r.returncode:
            with open(f"shots/{name}.err", "w", encoding="utf8") as out:
                out.write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


jobs = [(l, t, s, k) for k in STATES for l in ("en", "de", "es", "ar") for t in ("light", "dark") for s in ("1280x800", "1920x1080")]
with ThreadPoolExecutor(3) as pool:
    list(pool.map(run, jobs))
