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
DRAW = "run arch.wall\nat 0,0\nat 6,0\nat 6,4\nat 0,4\nkey escape\nkey escape\nfit\nframes 8\nassert walls 3\n"
for size in ("1024x768", "1280x800", "1920x1080"):
    for lang in ("en", "de", "es", "ar"):
        for theme in ("light", "dark"):
            name = f"{lang}_{theme}_{size.split('x')[0]}"
            body = f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nkey escape\nframes 8\n{DRAW}"
            body += f"at 3,4\nframes 10\nassert selected 1\nshot {name}_lock.png\n"
            body += f"key escape\nkey escape\nat 6,2\nframes 10\nassert selected 1\nshot {name}_lock2.png\n"
            body += f"key escape\nkey escape\nkey ctrl+k\nframes 8\ntype {NAME[lang]}\nframes 12\nshot {name}_find.png\n"
            body += f"key enter\nframes 8\nshot {name}_found.png\n"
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
