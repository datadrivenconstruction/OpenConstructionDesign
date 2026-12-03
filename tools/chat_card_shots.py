# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the chat card in every state, as pictures; one process for each picture."""
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")


def done(d):
    return f"ai-demo {d}\nai-wait 10\nframes 30\n"


NEW = "ai-demo do:new
frames 30
"
STATES = {
    "leave_running": "ai-demo stream
frames 40
" + NEW,
    "leave_draft": done("steps") + NEW,
    "menu": done("chat") + NEW,
    "back": done("chat") + NEW + "ai-demo do:previous
frames 30
",
    "steps": done("steps"),
    "narrow_folded": done("chat"),
    "narrow_open": done("chat") + "ai-demo do:open
frames 30
",
}


def run(job):
    lang, theme, size, state = job
    name = f"{lang}_{theme}_{size}_{state}"
    f = f"shots/{name}.txt"
    s = "620x720" if state.startswith("narrow") else size
    open(f, "w", encoding="utf8").write(f"size {s}
scale 1
lang {lang}
theme {theme}
frames 12
{STATES[state]}shot {name}.png
")
    env = dict(os.environ, OCD_SHOT_MENU="1") if state == "menu" else dict(os.environ)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=200, encoding="utf8", errors="replace", env=env)
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


jobs = [(l, t, s, k) for l in ("en", "de", "es", "ar") for t in ("light", "dark") for s in ("1280x800", "1920x1080") for k in STATES if not (k.startswith("narrow") and s != "1280x800")]
with ThreadPoolExecutor(3) as pool:
    list(pool.map(run, jobs))
