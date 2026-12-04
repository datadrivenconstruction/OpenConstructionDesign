# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: pictures of the corner cards, the bar at a selection, the task list and the model state."""
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
DRAW = "key escape\nframes 8\nrun arch.wall\nat 0,0\nat 6,0\nat 6,4\nat 0,4\nkey escape\nkey escape\nfit\nframes 8\n"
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
    b = head + DRAW + f"""key escape
key escape
at 3,0
frames 10
assert selected 1
shot {name}_sel.png
"""
    b += f"""tb longtype
at 3,4
frames 10
shot {name}_seltop.png
run app.menu
frames 6
shot {name}_menu.png
"""
    go(name + "_a", b)
    b = head + DRAW + f"""run view.warnings
frames 8
shot {name}_state_never.png
"""
    b += f"""tb freeze
tb running
frames 8
shot {name}_state_running.png
tb freeze off
frames 8
tb check
shot {name}_state_fresh.png
"""
    b += f"""tb erp
tb undo
frames 8
shot {name}_state_old.png
"""
    go(name + "_b", b)
    b = head + DRAW + f"""tb faults
tb check
frames 8
shot {name}_state_faults.png
tb show
frames 10
shot {name}_state_show.png
"""
    go(name + "_d", b)
    b = head + DRAW + f"""tb freeze
tb tasks {LONG}
frames 10
shot {name}_tasks_pill.png
tb list
frames 8
shot {name}_tasks_list.png
"""
    go(name + "_c", b)


for lang in ("en", "de", "es", "ar"):
    for theme in ("light", "dark"):
        for size in ("1280x800",):
            run(f"{lang}_{theme}_{size.split('x')[0]}", size, lang, theme)
