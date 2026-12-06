# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the DWG export window while it composes the sheets, in en, de and ar."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
for lang in ("en", "de", "ar"):
    for theme in ("light", "dark"):
        name = f"dwg_{lang}_{theme}"
        f = f"shots/{name}.txt"
        open(f, "w", encoding="utf8").write(
            f"size 1280x800\nscale 1\nlang {lang}\ntheme {theme}\nframes 1\nsheet-demo canvas\ndwg-export\nshot {name}.png\n"
        )
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=200, encoding="utf8", errors="replace")
        print(name, r.returncode, flush=True)
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
