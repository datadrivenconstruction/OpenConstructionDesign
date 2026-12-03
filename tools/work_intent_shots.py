# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the work panel and its window, as pictures."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")


def run(name, size, lang, theme, scale):
    w, h = (int(v) / scale for v in size.split("x"))
    body = f"size {size}\nscale {scale}\nlang {lang}\ntheme {theme}\nscope-demo x\nframes 8\nshot {name}_props.png\n"
    for i in range(1, 5):
        body += f"scroll {w - 120:.0f},{h / 2:.0f} 0,-350\nframes 4\nshot {name}_props{i}.png\n"
    body += f"run mgr.scope\nframes 8\nshot {name}_window.png\n"
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240, encoding="utf8", errors="replace")
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


run("en_1600_light", "1600x1000", "en", "light", 1)
run("ru_1280_dark", "1280x800", "ru", "dark", 1)
run("de_1920_light_x15", "1920x1080", "de", "light", 1.5)
run("ar_1600_dark", "1600x1000", "ar", "dark", 1)
run("ja_1600_light", "1600x1000", "ja", "light", 1)
run("en_1280_dark", "1280x800", "en", "dark", 1)
run("de_1280_light", "1280x800", "de", "light", 1)
