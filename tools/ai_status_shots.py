# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the assistant's status set as pictures, one process for each."""
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")


def done(d):
    return f"ai-demo {d}\nai-wait 10\nframes 30\n"


STATES = {
    "connected": "ai-demo empty\nframes 30\n",
    "waiting": done("ask"),
    "working": "ai-demo stream\nframes 14\n",
    "keyrejected": done("error"),
    "steps": done("steps"),
}


def run(job):
    lang, theme, size, state = job
    name = f"{lang}_{theme}_{size}_{state}"
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nframes 12\n{STATES[state]}shot {name}.png\n")
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=200, encoding="utf8", errors="replace")
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


jobs = [(l, t, s, k) for l in ("en", "de", "es", "ar") for t in ("light", "dark") for s in ("320x800", "376x800", "1280x800") for k in STATES]
with ThreadPoolExecutor(3) as pool:
    list(pool.map(run, jobs))
