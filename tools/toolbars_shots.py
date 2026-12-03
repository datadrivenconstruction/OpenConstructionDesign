# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: pictures of the corner cards, the bar at a selection, the task list and the model state."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
DRAW = "run arch.wall\nat 0,0\nat 6,0\nat 6,4\nat 0,4\nkey escape\nkey escape\nfit\nframes 8\n"
LONG = "C-Building_Hospital_North_Wing_Architecture_Existing_Conditions_Revision_0047_final_coordinated.ifc"


def go(name, body, limit=240):
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=limit, encoding="utf8", errors="replace")
        open(f"shots/{name}.out", "w", encoding="utf8").write(str(r.returncode) + "\n" + r.stdout[-3000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


def run(name, size, lang, theme):
    head = f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\n"
    b = head + DRAW + f"run arch.wall\nframes 8\nshot {name}_corner.png\n"
    b += f"error Wall 1: the length is not valid\nframes 8\nshot {name}_message.png\nquiet\n"
    b += f"key escape\nkey escape\nat 3,0\nframes 10\nassert selected 1\nshot {name}_sel.png\n"
    b += f"tb longtype\nat 3,4\nframes 10\nshot {name}_seltop.png\nrun app.menu\nframes 6\nshot {name}_menu.png\n"
    go(name + "_a", b)
    b = head + DRAW + f"run view.warnings\nframes 8\nshot {name}_state_never.png\n"
    b += f"tb running\nframes 1\nshot {name}_state_running.png\nframes 8\ntb check\nshot {name}_state_fresh.png\n"
    b += f"tb erp\ntb undo\nframes 8\nshot {name}_state_old.png\ntb warnings off\n"
    b += f"run arch.wall\nat 0,0\nat 6,0\nkey escape\nkey escape\nframes 8\ntb faults\ntb check\nshot {name}_state_faults.png\n"
    b += f"tb show\nframes 10\nshot {name}_state_show.png\n"
    go(name + "_b", b)
    b = head + DRAW + f"tb tasks {LONG}\nframes 10\nshot {name}_tasks_pill.png\ntb list\nframes 8\nshot {name}_tasks_list.png\n"
    go(name + "_c", b)


for lang in ("en", "de", "es", "ar"):
    for theme in ("light", "dark"):
        for size in ("1280x800", "1920x1080"):
            run(f"{lang}_{theme}_{size.split('x')[0]}", size, lang, theme)

big = "size 1280x800\nscale 1\nlang en\ntheme light\ntb walls 10000\nfit\nframes 4\ntb time nothing_selected\n"
big += "tb all\ntb time all_selected_with_bar\nshot big_all.png\ntb hudoff\ntb time all_selected_without_bar\ntb hudoff 0\ntb none\n"
big += "run view.warnings\ntb time window_open\ntb warnings off\ntb time window_closed\nrun view.warnings\ntb check\nframes 4\nshot big_state.png\n"
go("big", big, 1500)
