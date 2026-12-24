# SPDX-License-Identifier: AGPL-3.0-only
# Writes drawing.json: the calls that turn the reducer model into its section sheet.
#   ddc run --new gearbox.lua --out full.ddc --param cutaway=0
#   python drawing.py && ddc tool --batch drawing.json --project full.ddc --out drawing.ddc
import json
call = lambda tool, **a: {"tool": tool, "args": a}
# (number, label, point on the part, balloon position), metres
items = [
    ("Input pinion shaft, z 19, mn 2", (-0.030, 0.004), (-0.165, 0.035)),
    ("Wheel, z 73, mn 2", (-0.040, 0.135), (-0.165, 0.140)),
    ("Intermediate pinion shaft, z 20, mn 3", (0.020, 0.096), (-0.165, 0.085)),
    ("Wheel, z 61, mn 3", (0.020, 0.270), (-0.165, 0.285)),
    ("Output shaft", (0.150, 0.224), (0.185, 0.265)),
    ("Deep groove ball bearing 6206", (0.072, 0.014), (0.185, 0.020)),
    ("Taper roller bearing 30207", (0.072, 0.118), (0.185, 0.115)),
    ("Taper roller bearing 30210", (0.072, 0.256), (0.185, 0.305)),
    ("Bearing cover", (0.100, 0.070), (0.185, 0.068)),
    ("Lip seal", (0.098, 0.246), (0.185, 0.225)),
    ("Shim set", (0.0925, 0.127), (0.185, 0.160)),
    ("Flange bolt M10", (0.070, -0.065), (0.185, -0.040)),
    ("Housing, cast iron", (-0.082, 0.300), (-0.165, 0.335)),
]
calls = [call("set_view_props", title="cut at the shaft plane", view="level:1", cut=0.14, bottom=0, depth=0.2, scale=2, detail="fine"),
         call("edit_level", title="name", level="level:1", name="Section at the shaft axes")]
for i, (label, to, at) in enumerate(items, 1):
    calls.append(call("add_annotation", title="balloon", kind="leader", head="dot", text=str(i),
                      at=list(at), to=list(to), align="right" if at[0] < 0 else "left"))
calls.append(call("add_annotation", title="parts list", kind="text", at=[0.220, 0.345],
                  text="\n".join(["PARTS"] + [f"{i}   {l}" for i, (l, _, _) in enumerate(items, 1)])))
calls += [call("create_views", action="level_sheets", title="sheet"),
          call("edit_sheets", title="sheet", views=["level:1"], scale=2, paper="A2", name="Two-stage helical gear reducer",
               fields=[{"name": "title", "value": "Two-stage helical gear reducer"}])]
json.dump(calls, open("drawing.json", "w"), indent=1)
