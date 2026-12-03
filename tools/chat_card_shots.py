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


STATES = {
    "empty": "ai-demo empty\nframes 30\n",
    "question": done("ask"),
    "running": "ai-demo stream\nframes 14\n",
    "done": done("steps"),
    "error": done("error"),
    "collapsed": done("collapsed:chat"),
    "collapsed_running": "ai-demo collapsed:stream\nframes 14\n",
    "pinned": done("pinned:ask"),
    "slot": done("chat"),
    "noconnection": "run ai.ask\nframes 30\n",
}


def run(job):
    lang, theme, size, state = job
    name = f"{lang}_{theme}_{size}_{state}"
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nframes 12\n{STATES[state]}shot {name}.png\n")
    env = dict(os.environ, OCD_SHOT_LINE="1") if state == "slot" else dict(os.environ)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=200, encoding="utf8", errors="replace", env=env)
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


jobs = [(l, t, s, k) for l in ("en", "de", "es", "ar") for t in ("light", "dark") for s in ("1280x800", "1920x1080") for k in STATES]
with ThreadPoolExecutor(3) as pool:
    list(pool.map(run, jobs))
