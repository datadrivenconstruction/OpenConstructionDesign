# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the chat card in every state, as pictures."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")


def run(name, size, lang, theme, steps):
    body = f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nai-demo empty\nframes 12\n" + steps.replace("NAME", name)
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=300, encoding="utf8", errors="replace")
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


def demo(d, label, wait=10):
    return f"reset\nai-demo {d}\nai-wait {wait}\nframes 10\nshot NAME_{label}.png\n"


def running(d, label):
    return f"reset\nai-demo {d}\nframes 14\nshot NAME_{label}.png\n"


STATES = (
    "shot NAME_empty.png\n"
    + demo("ask", "question")
    + running("stream", "running")
    + demo("steps", "done")
    + demo("error", "error")
    + demo("collapsed:chat", "collapsed")
    + running("collapsed:stream", "collapsed_running")
    + demo("pinned:ask", "pinned")
)
for lang in ("ru", "en", "ar", "de"):
    for theme in ("light", "dark"):
        for size in ("1280x800", "1920x1080"):
            run(f"{lang}_{theme}_{size}", size, lang, theme, STATES)
