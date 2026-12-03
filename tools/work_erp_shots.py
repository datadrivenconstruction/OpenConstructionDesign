# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the ERP page and the question before a connection."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath(os.environ.get("EXE", "target/debug/ddc-app.exe"))
SIZES = {'1280x800': ['ask', 'linked', 'left', 'copy', 'unknown'], '1920x1080': ['linked']}
JOBS = [(size, theme, lang, state) for size, states in SIZES.items() for theme in ("light", "dark")
        for lang in ("ar", "de", "en", "es") for state in states]
JOBS += [("1280x800", "light", lang, s) for lang in ("ar", "de", "en") for s in ("many", "askresume", "check")]
for size, theme, lang, state in JOBS:
    name = f"{size}_{theme}_{lang}_{state}"
    f = f"shots/{name}.txt"
    lines = [f"size {size}", "scale 1", f"lang {lang}", f"theme {theme}", "frames 4", f"erp-demo {state}",
             "frames 30", f"shot {name}.png"]
    with open(f, "w", encoding="utf8") as h:
        print(*lines, sep=chr(10), file=h)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240,
                           encoding="utf8", errors="replace")
        if r.returncode:
            with open(f"shots/{name}.err", "w", encoding="utf8") as h:
                h.write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)
