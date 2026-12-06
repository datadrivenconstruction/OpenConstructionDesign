# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the bSDD section of the Classifications window as pictures."""
import os
import subprocess
import sys
import time

DEADLINE = time.time() + 11 * 60

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
HEAD = "size 1400x1000\nscale 1\nlang {lang}\ntheme {theme}\nmode wall\nat 0,0\nat 6,0\nkey escape\nmode select\nat 3,0\nframes 6\nrun data.classify\nframes 8\n"


def run(name, lang, theme, steps):
    if time.time() > DEADLINE:
        print(name, "skipped: deadline", flush=True)
        return
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(HEAD.format(lang=lang, theme=theme) + steps.replace("NAME", name))
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=45, encoding="utf8", errors="replace")
        open(f"shots/{name}.log", "w", encoding="utf8").write(str(r.returncode) + "\n" + r.stdout[-1500:] + r.stderr[-2500:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


def tabs(n, back=False):
    return ("key shift+tab\n" if back else "key tab\n") * n


def find():
    run("en_light_open", "en", "light", "shot NAME.png\n")
    for n in range(1, 9):
        run(f"en_light_t{n}", "en", "light", tabs(n) + "type wall\nkey enter\nframes 8\nshot NAME.png\n")
        run(f"en_light_online_t{n}", "en", "light", tabs(n) + tabs(6) + "key space\nframes 4\n" + tabs(6, True) + "type wall\nkey enter\nframes 2\nshot NAME_wait.png\nwait 60\nshot NAME_done.png\n")


def final(n):
    for lang in ("en", "de", "ar"):
        for theme in ("light", "dark"):
            base = f"{lang}_{theme}"
            run(base + "_offline", lang, theme, tabs(n) + "type wall\nkey enter\nframes 8\nshot NAME.png\n")
            run(base + "_online", lang, theme, tabs(n) + tabs(6) + "key space\nframes 4\n" + tabs(6, True) + "type wall\nkey enter\nframes 2\nshot NAME_wait.png\nwait 60\nshot NAME_done.png\n")


if len(sys.argv) > 1:
    final(int(sys.argv[1]))
else:
    find()
