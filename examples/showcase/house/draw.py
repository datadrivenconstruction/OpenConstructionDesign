# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Notes, dimensions and sheets of the two drawings: python draw.py plan|detail <model.ddc> <out.pdf>"""
import json, os, subprocess, sys

D = os.environ.get("DDC", "ddc")


def run(*a):
    r = subprocess.run([D, *a], capture_output=True, text=True, encoding="utf-8")
    if r.returncode:
        print(a[:3], r.stdout[-600:], r.stderr[-600:])
    return r.stdout


def tool(model, name, args):
    args.setdefault("title", name)
    run("tool", name, json.dumps(args), "--project", model, "--out", model + ".tmp", "--force")
    if os.path.exists(model + ".tmp"):
        os.replace(model + ".tmp", model)


def note(model, at, text, to=None, align="left"):
    a = dict(kind="leader" if to else "text", at=list(at), text=text, align=align)
    if to:
        a.update(to=list(to), head="dot")
    tool(model, "add_annotation", a)


def chain(model, pts, at):
    tool(model, "add_dims", dict(mode="linear", refs=[list(p) for p in pts], at=list(at)))


kind, model, out = sys.argv[1:4]
if kind == "plan":
    chain(model, [(0, 7.98), (3.0, 7.98), (6.1, 7.98), (9.65, 7.98), (12.98, 7.98)], (6, 8.7))
    chain(model, [(0, 7.98), (12.98, 7.98)], (6, 9.3))
    chain(model, [(0, 0), (0, 1.3), (0, 7.73), (0, 7.98)], (-1.0, 4))
    chain(model, [(0, 0), (0, 7.98)], (-1.6, 4))
    for at, text in [((4.9, 5.5), "Living\n45.6 m2"), ((10.9, 4.3), "Dining and kitchen\n33.0 m2"),
                     ((1.5, 3.2), "Entry"), ((2.6, 5.9), "Stair up\n17 risers 188 / 270"),
                     ((8.6, -4.2), "Terrace, larch decking on joists\n50.6 m2")]:
        note(model, at, text, align="center")
    scale, view, paper, sheet_name = 50, "Level 1", "A2", "Ground floor plan"
else:
    # x of the drawing is the depth into the wall (outside left), y the height
    right = [
        ((0.05, 6.384), "Gravel 16/32 on protection fleece"),
        ((0.12, 6.359), "Single-ply roof membrane"),
        ((0.19, 6.30), "PIR insulation laid to fall, 108"),
        ((0.26, 6.19), "PIR insulation, 116"),
        ((0.30, 6.127), "Vapour barrier"),
        ((0.34, 6.112), "OSB deck, 25"),
        ((0.22, 5.96), "Roof joist 60 x 220 and mineral wool"),
        ((0.3, 5.867), "Gypsum board, 15, on vapour barrier"),
        ((-0.475, 5.75), "Gypsum board, 12.5"),
        ((-0.495, 5.68), "Service batten, 28"),
        ((-0.510, 5.62), "Vapour barrier"),
        ((-0.60, 5.56), "Lintel and stud 45 x 195, mineral wool"),
        ((-0.56, 5.448), "Reveal lining and sealing tape"),
        ((-0.62, 5.36), "Aluminium frame with thermal break"),
        ((-0.615, 5.25), "Triple glazing with warm-edge spacers"),
    ]
    left = [
        ((-0.83, 6.624), "Folded metal coping with drips"),
        ((-0.70, 6.58), "Parapet plate cut to fall"),
        ((-0.466, 6.50), "Membrane upturn"),
        ((-0.789, 6.20), "Larch board 95 x 22, stainless screws"),
        ((-0.763, 5.95), "Horizontal batten 30 x 50"),
        ((-0.735, 5.80), "Counter batten 25, ventilated gap"),
        ((-0.722, 5.66), "Breather membrane"),
        ((-0.713, 5.60), "Wood fibre sheathing, 15"),
        ((-0.80, 5.46), "Head flashing with drip"),
    ]
    for i, (to, text) in enumerate(right):
        y = 6.66 - i * 0.108
        note(model, (0.75, y), text, to=to)
    for i, (to, text) in enumerate(left):
        y = 6.66 - i * 0.165
        note(model, (-1.0, y), text, to=to, align="right")
    chain(model, [(-0.8, 4.95), (-0.778, 4.95), (-0.723, 4.95), (-0.706, 4.95), (-0.511, 4.95),
                  (-0.468, 4.95)], (-0.6, 4.86))
    chain(model, [(-0.8, 4.95), (-0.468, 4.95)], (-0.6, 4.76))
    chain(model, [(0.45, 5.45), (0.45, 5.86), (0.45, 6.10), (0.45, 6.385), (0.45, 6.63)], (0.53, 6.0))
    scale, view, paper, sheet_name = 5, "Level 1", "A1", "Wall, window head and roof edge"
tool(model, "set_view_props", dict(view=view, scale=scale, detail="fine"))
tool(model, "edit_sheets", dict(views=["level:1"], sheet="A-101", scale=scale, name=sheet_name,
                                paper=paper, fields=[dict(name="title", value=sheet_name)]))
run("open", model, "--auto-sheets", "--export", "pdf", out, "--force")
import fitz
page = fitz.open(out)[0]
page.get_pixmap(dpi=200).save(out[:-4] + ".png")
print(out, page.rect)
