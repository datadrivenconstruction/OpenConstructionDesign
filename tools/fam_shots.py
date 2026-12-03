# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the part sizes window as pictures."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
for lang in ("en", "de", "ar", "es"):
    for theme in ("light", "dark"):
        name = f"{lang}_{theme}"
        lines = ["size 1280x800", "scale 1", f"lang {lang}", f"theme {theme}", "frames 8"]
        for n in range(8):
            lines += [f"fam-part {n}", "frames 8", f"shot {name}_{n}.png"]
            at = {0: "688,214", 1: "410,250", 4: "688,214", 5: "450,278"}.get(n)
            if at:
                lines += [f"hover {at}", "frames 90", f"shot {name}_{n}h.png", "hover 640,700", "frames 8"]
        body = chr(10).join(lines) + chr(10)
        f = f"shots/{name}.txt"
        open(f, "w", encoding="utf8").write(body)
        try:
            r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=400, encoding="utf8", errors="replace")
            print(name, r.returncode, flush=True)
            if r.returncode:
                open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        except subprocess.TimeoutExpired:
            print(name, "timeout", flush=True)
