# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: a picture after each step of drawing three walls, and the model's own wall count."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
STEPS = ["run arch.wall", "at 0,0", "at 6,0", "at 6,4", "at 0,4", "key escape", "key escape", "fit"]
DRAW = "\n".join(STEPS) + "\nframes 8\n"


def go(name, body):
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240, encoding="utf8", errors="replace")
        open(f"shots/{name}.out", "w", encoding="utf8").write(str(r.returncode) + "\n" + r.stdout[-3000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


for size in ("1280x800",):
    for kind, pre in (("plain", ""), ("wait", "frames 30\n"), ("fit", "fit\nframes 8\n")):
        w = size.split("x")[0]
        head = f"size {size}\nscale 1\nlang en\ntheme light\n{pre}"
        body = head
        for i, s in enumerate(STEPS):
            body += f"{s}\nframes 2\nshot {w}_{kind}_{i}.png\n"
        go(f"{w}_{kind}_steps", body)
        # no picture between the steps; the wall count is asked of the model, not of the view
        go(f"{w}_{kind}_fast", head + DRAW + f"shot {w}_{kind}_fast.png\nassert walls 3\n")

# the button over the top wall: Spanish, the start card closed first
body = "size 1280x800\nscale 1\nlang es\ntheme light\nkey escape\nframes 8\n" + DRAW
body += "assert walls 3\nkey escape\nkey escape\nat 3,4\nframes 10\nassert selected 1\nshot es_lock.png\n"
go("es_lock", body)
