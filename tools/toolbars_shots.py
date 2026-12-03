# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: pictures of the bar at a selection at 1280x800, with the start card closed first."""
import os
import subprocess
import sys

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
DRAW = "key escape\nframes 8\nrun arch.wall\nat 0,0\nat 6,0\nat 6,4\nat 0,4\nkey escape\nkey escape\nfit\nframes 8\nassert walls 3\n"
bad = 0
for lang in ("en", "de", "es", "ar"):
    for theme in ("light", "dark"):
        name = f"{lang}_{theme}_1280"
        body = f"size 1280x800\nscale 1\nlang {lang}\ntheme {theme}\n" + DRAW
        body += f"key escape\nkey escape\nat 3,0\nframes 10\nassert selected 1\nshot {name}_sel.png\n"
        body += f"at 3,4\nframes 10\nassert selected 1\nshot {name}_seltop.png\n"
        body += f"run app.menu\nframes 6\nassert walls 3\nshot {name}_menu.png\n"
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
