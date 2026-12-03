# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: window states where panels, cards and messages meet, as pictures."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
ROOMS = "view 6,4,28\nframes 6\nmode rect\nat 0,0\nat 12,8\nkey escape\nkey escape\nmode select\nrun view.zoom_fit\nframes 10\n"
PICK = "at 6,0\nframes 8\n"
TOAST = "error Level 1: 12 elements changed, 3 keep their own height\n"
SCENES = {
    "plan_work": ROOMS + PICK + "run mod.move\nkey escape\n" + TOAST + "frames 6\n",
    "plan_draw": ROOMS + "run arch.wall\n" + TOAST + "frames 6\n",
    "plan_draft": ROOMS + "ai-demo steps\nai-wait 10\n" + PICK + "run view.zoom_fit\n" + TOAST + "frames 6\n",
    "plan_draft_draw": "ai-demo steps\nai-wait 10\nrun app.tips\nrun arch.wall\n" + TOAST + "frames 6\n",
    "plan_ask": "ai-demo ask\nai-wait 10\n" + TOAST + "frames 6\n",
    "plan_tips": ROOMS + "run app.tips\nframes 8\n",
    "plan_clean": ROOMS + "run ui.clean_screen\nrun app.tips\nframes 8\n",
    "plan_isolated": ROOMS + PICK + "run mod.isolate\n" + TOAST + "frames 6\n",
    "solid_tips": ROOMS + "run view.3d\nrun app.tips\nframes 10\n",
    "solid_clean": ROOMS + "run view.3d\nrun ui.clean_screen\nrun app.tips\nframes 10\n",
    "solid_tools": ROOMS + "run view.3d\nrun view.section_box\nrun view.perf_stats\n" + TOAST + "frames 10\n",
    "solid_draft": ROOMS + "ai-demo steps\nai-wait 10\nrun view.3d\nrun app.tips\n" + TOAST + "frames 10\n",
    "split": ROOMS + "ai-demo steps\nai-wait 10\nrun view.3d\nrun view.tile\n" + TOAST + "frames 10\n",
    "section": ROOMS + "run view.section_here\nrun app.tips\n" + TOAST + "frames 10\n",
    "help_dock": ROOMS + "run help.reference\nai-demo chat\nai-wait 10\nframes 8\n",
    "sheet": "sheet-demo canvas\nai-demo chat\nai-wait 10\n" + TOAST + "frames 8\n",
}


def run(name, size, lang, theme, steps):
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(
        f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nframes 12\n{steps}shot {name}.png\n")
    try:
        r = subprocess.run([EXE, "--ui-shot", os.path.abspath(f), "--no-recovery"], cwd="shots", capture_output=True,
                           text=True, timeout=240, encoding="utf8", errors="replace")
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


for size, lang, theme in (("1024x700", "en", "light"), ("1024x700", "ar", "dark"), ("1280x800", "de", "light")):
    for s, body in SCENES.items():
        run(f"{s}_{lang}_{size}", size, lang, theme, body)
