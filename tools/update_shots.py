# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the update notice in every state (start card, editor mark, after Hide, the question)."""
import os
import subprocess
import sys

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
bad = 0
for size in ("1280x800", "640x900"):
    for lang in ("en", "de", "es", "ar"):
        for theme in ("light", "dark"):
            name = f"{lang}_{theme}_{size.split('x')[0]}"
            body = f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\n"
            for scene in ("card", "mark", "hidden", "ask"):
                body += f"reset\nupdate-demo {scene}\nframes 8\nshot {name}_{scene}.png\n"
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
