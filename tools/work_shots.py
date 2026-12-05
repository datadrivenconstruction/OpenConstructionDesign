# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: pictures of the bar over the selection through --ui-shot."""
import os
import subprocess

OUT = os.path.abspath("out/after")
os.makedirs(OUT, exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
SHOTS = [
    ("roof", "en", "light", "ribbon", ""),
    ("roof", "de", "dark", "ribbon", ""),
    ("roof", "es", "light", "rail", ""),
    ("roof", "ar", "dark", "ribbon", ""),
    ("roof", "en", "dark", "ribbon", "3d"),
    ("roof", "ja", "light", "minimal", ""),
    ("roof", "en", "light", "ribbon", "edge"),
    ("walls", "en", "light", "ribbon", ""),
    ("walls", "ar", "light", "ribbon", ""),
    ("walls", "de", "dark", "ribbon", "3600"),
    ("walls", "en", "light", "ribbon", "abc"),
    ("walls", "es", "dark", "ribbon", "esc"),
    ("mixed", "en", "dark", "ribbon", ""),
    ("mixed", "es", "light", "rail", ""),
    ("mixed", "ar", "dark", "minimal", ""),
]
for scene, lang, theme, mode, extra in SHOTS:
    name = f"{scene}_{lang}_{theme}_{mode}" + (f"_{extra}" if extra else "")
    body = f"size 1366x800\nscale 1\nlang {lang}\ntheme {theme}\nui-mode {mode}\nclick-demo {scene}\nframes 10\nwait 6\n"
    if extra == "3d":
        body += "run view.3d\nwait 8\n"
    elif extra == "edge":
        body += "focus edge.1\nwait 2\nkey backspace\nkey backspace\nkey backspace\nkey delete\nkey delete\nkey delete\ntype 45\nwait 4\n"
    elif extra:
        body += "focus height\nwait 2\n" + "key backspace\nkey delete\n" * 8 + f"type {'3600' if extra == 'esc' else extra}\nwait 4\n"
        if extra == "esc":
            body += "key escape\nwait 4\n"
    body += f"shot {OUT}/{name}.png\n"
    f = f"out/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240, encoding="utf8", errors="replace")
        if r.returncode:
            open(f"out/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)
