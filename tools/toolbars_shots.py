# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the start card, the picked wall tool, the card again, three walls."""
import os
import subprocess
import sys

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
bad = 0
NAME = {"en": "Wall", "de": "Wand", "es": "Muro", "ar": "جدار"}
DRAW = "run arch.wall
at 0,0
at 6,0
at 6,4
at 0,4
key escape
key escape
fit
frames 8
assert walls 3
"
for size in ("1024x768", "1280x800", "1920x1080"):
    for lang in ("en", "de", "es", "ar"):
        for theme in ("light", "dark"):
            name = f"{lang}_{theme}_{size.split('x')[0]}"
            body = f"size {size}
scale 1
lang {lang}
theme {theme}
key escape
frames 8
{DRAW}"
            body += f"at 3,4
frames 10
assert selected 1
shot {name}_lock.png
"
            body += f"key escape
key escape
at 6,2
frames 10
assert selected 1
shot {name}_lock2.png
"
            body += f"key escape
key escape
key ctrl+k
frames 8
type {NAME[lang]}
frames 12
shot {name}_find.png
"
            body += f"key enter
frames 8
shot {name}_found.png
"
            f = f"shots/{name}.txt"
            open(f, "w", encoding="utf8").write(body)
            code, out = "timeout", ""
            try:
                r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240, encoding="utf8", errors="replace")
                code, out = r.returncode, r.stdout[-3000:] + r.stderr[-3000:]
            except subprocess.TimeoutExpired:
                pass
            open(f"shots/{name}.out", "w", encoding="utf8").write(f"{code}\n{out}")
            print(name, code, flush=True)
            bad += code != 0
sys.exit(1 if bad else 0)
