# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the chat panel in every state, as pictures."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")


def run(name, size, lang, theme, scale, steps, w=None):
    W, _ = map(int, size.split("x"))
    pw = W / scale
    drag = ""
    if w:
        drag = f"drag {pw - 360:.0f},500 {360 - w},0 6\nframes 6\n"
    body = f"size {size}\nscale {scale}\nlang {lang}\ntheme {theme}\nai-demo empty\nframes 12\n{drag}" + steps.replace("NAME", name)
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240, encoding="utf8", errors="replace")
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


def demo(d, wait=10):
    return f"reset\nai-demo {d}\nai-wait {wait}\nframes 8\nshot NAME_{d}.png\n"


EMPTY = "shot NAME_empty.png\n"
MAIN = EMPTY + demo("chat") + demo("ask") + demo("ask-long") + demo("steps") + demo("error")
STREAM = "reset\nai-demo stream\nframes 12\nshot NAME_stream.png\n"
run("ru_1600_light", "1600x1000", "ru", "light", 1, MAIN + demo("grow") + STREAM)
run("ru_1280_dark", "1280x800", "ru", "dark", 1, MAIN)
run("en_1920_light", "1920x1080", "en", "light", 1, MAIN)
run("en_1920_dark_x15", "1920x1080", "en", "dark", 1.5, EMPTY + demo("ask") + demo("steps"))
run("de_1600_light_x125", "1600x1000", "de", "light", 1.25, EMPTY + demo("ask") + demo("steps"))
run("ja_1600_light", "1600x1000", "ja", "light", 1, EMPTY + demo("ask") + demo("steps"))
run("ar_1600_dark", "1600x1000", "ar", "dark", 1, EMPTY + demo("ask") + demo("ask-long") + demo("steps"))
run("ru_1600_narrow", "1600x1000", "ru", "light", 1, MAIN, 280)
run("de_1280_narrow", "1280x800", "de", "dark", 1, EMPTY + demo("ask-long") + demo("steps"), 280)
run("ru_1920_wide", "1920x1080", "ru", "light", 1, EMPTY + demo("ask") + demo("steps"), 640)

run("ru_1600_settings_open", "1600x1000", "ru", "light", 1, "wait 20\ntap 1394,569\nwait 20\nshot NAME.png\n" + demo("steps") + "tap 1523,920\nwait 20\nshot NAME_b.png\n")
run("en_1280_dark_grow", "1280x800", "en", "dark", 1, demo("grow") + STREAM)
