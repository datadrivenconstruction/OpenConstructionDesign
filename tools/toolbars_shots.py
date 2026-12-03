# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: corner cards, the bar at a selected wall and its menu, as pictures."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
DRAW = "run arch.wall\nat 0,0\nat 6,0\nat 6,4\nat 0,4\nkey escape\nkey escape\nfit\nframes 8\n"


def run(name, size, lang, theme):
    body = f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\n" + DRAW
    body += f"run arch.wall\nframes 8\nshot {name}_corner.png\n"
    body += f"error Wall 1: the length is not valid\nframes 8\nshot {name}_message.png\nquiet\n"
    body += f"key escape\nkey escape\nat 3,0\nframes 10\nassert selected 1\nshot {name}_sel.png\n"
    body += f"run app.menu\nframes 6\nshot {name}_menu.png\n"
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240, encoding="utf8", errors="replace")
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


for lang in ("ru", "en", "de", "ar"):
    for theme in ("light", "dark"):
        for size in ("1280x800", "1920x1080"):
            run(f"{lang}_{theme}_{size.split('x')[0]}", size, lang, theme)
