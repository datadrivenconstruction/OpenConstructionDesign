# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: Arabic windows, light and dark, 1280x800."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
VIEWS = [("base", ""), ("drawset", "run view.drawing_set\nframes 4\n"), ("shortcuts", "run help.shortcuts\nframes 4\n"),
         ("settings", "run mgr.settings\nframes 4\n"), ("wallpanel", "")]
for theme in ("light", "dark"):
    for name, extra in VIEWS:
        body = f"size 1280x800\nscale 1\nlang ar\ntheme {theme}\nscope-demo x\nframes 8\n{extra}shot ar_{theme}_{name}.png\n"
        f = f"shots/ar_{theme}_{name}.txt"
        open(f, "w", encoding="utf8").write(body)
        try:
            r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240, encoding="utf8", errors="replace")
            if r.returncode:
                open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
            print(theme, name, r.returncode, flush=True)
        except subprocess.TimeoutExpired:
            print(theme, name, "timeout", flush=True)
