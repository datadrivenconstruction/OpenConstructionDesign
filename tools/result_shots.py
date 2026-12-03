# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the tabs under an applied result, as pictures."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")

for lang in ("ru", "en", "de", "ar"):
    for theme in ("light", "dark"):
        for size in ("1280x800", "1920x1080"):
            for tab in ("closed", "checks", "changed", "unticked"):
                name = f"{lang}_{theme}_{size}_{tab}"
                f = f"shots/{name}.txt"
                body = (f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nai-demo build\nai-wait 30\n"
                        f"ai-apply\nframes 20\nshot {name}.png\n")
                open(f, "w", encoding="utf8").write(body)
                env = dict(os.environ, DDC_SHOT_TAB=tab)
                try:
                    r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True,
                                       timeout=300, encoding="utf8", errors="replace", env=env)
                    if r.returncode:
                        open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
                    print(name, r.returncode, flush=True)
                except subprocess.TimeoutExpired:
                    print(name, "timeout", flush=True)
