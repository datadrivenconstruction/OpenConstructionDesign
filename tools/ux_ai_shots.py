# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Throw-away: pictures of the missing-family bar and the library window through --ui-shot.
import os, subprocess, time
OUT = os.path.abspath("shots"); os.makedirs(OUT, exist_ok=True); os.makedirs("out", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
LOOKS = [("en", "light"), ("de", "dark"), ("es", "light"), ("ar", "dark")]
# the step has 15 minutes: every shot gets a share, the rest is left out and said so
BUDGET, START = 13 * 60, time.time()
for lang, theme in LOOKS:
    head = f"size 1280x900\nscale 1\nlang {lang}\ntheme {theme}\n"
    for name, body in [("nofam", "ai-mode build\nai-demo nofam\nai-wait 60\nframes 10\n"), ("library", "run mgr.library\nframes 10\n")]:
        tag = f"{name}_{lang}_{theme}"
        left = BUDGET - (time.time() - START)
        if left < 30:
            print(tag, "skipped: no time left", flush=True)
            continue
        f = f"out/{tag}.txt"; open(f, "w", encoding="utf8").write(head + body + f"shot {OUT}/{tag}.png\n")
        try:
            r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=min(150, left), encoding="utf8", errors="replace")
            if r.returncode: open(f"{OUT}/{tag}.err.txt", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
            print(tag, r.returncode, round(time.time() - START), flush=True)
        except subprocess.TimeoutExpired:
            print(tag, "timeout", flush=True)
