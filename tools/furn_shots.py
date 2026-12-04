# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: tables placed by create_elements with a rotation of 90, plan and 3D.
"before" asks for the rotation the old code read as radians: 90 rad written in degrees."""
import json
import math
import os
import subprocess

os.makedirs("shots", exist_ok=True)
DDC = os.path.abspath("target/debug/ddc.exe")
APP = os.path.abspath("target/debug/ddc-app.exe")
LOG = open("shots/log.txt", "w", encoding="utf8")


def sh(cmd, timeout=300):
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, encoding="utf8", errors="replace")
    LOG.write(" ".join(cmd[:3]) + f" -> {r.returncode}\n{r.stdout[-1500:]}\n{r.stderr[-1500:]}\n")
    LOG.flush()
    return r


def tool(name, args, src, out):
    return sh([DDC, "tool", name, json.dumps(args), "--project", src, "--out", out, "--force"])


def build(name, rot):
    sh([DDC, "new", f"shots/{name}_0.ddc", "--levels", "2", "--force"])
    steps = [
        ("create_elements", {"title": "Walls", "cat": "wall", "items": [
            {"a": [0, 0], "b": [6, 0]}, {"a": [6, 0], "b": [6, 5]},
            {"a": [6, 5], "b": [0, 5]}, {"a": [0, 5], "b": [0, 0]}]}),
        ("create_elements", {"title": "Room", "cat": "room", "items": [{"point": [3, 2.5], "name": "Dining"}]}),
        ("create_type", {"title": "Type", "cat": "comp", "name": "Std", "fields": {"family": "Table"}}),
        ("create_elements", {"title": "Tables", "cat": "comp", "items": [
            {"type": "Std", "at": [1.8, 3.6], "rotation": rot},
            {"type": "Std", "at": [4.2, 1.2]},
            {"type": "Std", "at": [4.2, 3.6], "rotation": rot}]}),
    ]
    cur = f"shots/{name}_0.ddc"
    for i, (t, a) in enumerate(steps, 1):
        nxt = f"shots/{name}_{i}.ddc"
        tool(t, a, cur, nxt)
        cur = nxt if os.path.exists(nxt) else cur
    final = f"shots/{name}.ddc"
    os.replace(cur, final)
    return final


def shoot(name, ddc):
    txt = (f"size 1200x800\nscale 1\nlang en\ntheme light\nopen {os.path.abspath(ddc)}\nframes 12\nfit\nshot {name}_plan.png\n"
           "run view.3d\nwait 8\ncam -3,-4,6 3,2.5,0.4\nframes 20\nshot " + f"{name}_3d.png\n")
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(txt)
    r = sh([APP, "--ui-shot", f, "--no-recovery"], 280)
    print(name, r.returncode, flush=True)


for name, rot in (("before", math.degrees(90.0)), ("after", 90)):
    shoot(name, build(name, rot))
