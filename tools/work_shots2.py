# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: panel, tree, top bar and the recent strip as pictures."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")


def run(name, size, lang, theme):
    w, h = (int(v) for v in size.split("x"))
    body = f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nscope-demo x\nframes 8\nshot {name}_a.png\n"
    for i in range(1, 4):
        body += f"scroll {w - 120},{h // 2} 0,-350\nframes 4\nshot {name}_p{i}.png\n"
    body += "run view.style_xray\nframes 3\nshot " + f"{name}_recent.png\n"
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240, encoding="utf8", errors="replace")
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


for lang in ("ar", "de", "en", "ru"):
    run(f"{lang}_1600", "1600x1000", lang, "dark")
run("de_1280", "1280x800", "de", "light")
run("ar_1280", "1280x800", "ar", "light")
