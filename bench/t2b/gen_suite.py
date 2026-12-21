# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Builds suite/prompts.json (50 prompts + their specs) and cassettes/*.json.

Prompt text and spec come from the same numbers, so they cannot drift apart. Run from anywhere:
    python bench/t2b/gen_suite.py
The cassettes written here are authored tool-call scripts ("reference") and a degraded copy
("truncated"); they are not model output. Recorded model output comes from live runs.
"""
import json
import math
from pathlib import Path

HERE = Path(__file__).resolve().parent
SUITE = 1
G = "Ground"


def rect(x, y, w, d):
    return [[x, y], [x + w, y], [x + w, y + d], [x, y + d]]


def area(poly):
    s = 0.0
    for i, (x0, y0) in enumerate(poly):
        x1, y1 = poly[(i + 1) % len(poly)]
        s += x0 * y1 - x1 * y0
    return abs(s) / 2


def n(v):
    return f"{v:g}"


def call(tool, **args):
    return {"tool": tool, "args": args}


def scene(**a):
    a.setdefault("title", "Scene")
    return call("author_scene", **a)


def window_offsets(k, w):
    """Along the north edge, clear of the door at the middle of the south edge of the room above."""
    return {0: [], 1: [0.8], 2: [0.2 * w, 0.8 * w]}.get(k, [0.2 * w, 0.5 * w, 0.8 * w][:k])


def room(level, name, use, poly, doors=1, windows=1, height=None):
    r = {"level": level, "name": name, "use": use, "polygon": poly,
         "doors": [{"edge": 0, "width": 0.9, "height": 2.1}][:doors],
         "windows": [{"edge": 2, "offset": round(o, 2), "width": 1.2, "height": 1.2, "sill": 0.9}
                     for o in window_offsets(windows, poly[1][0] - poly[0][0])]}
    if height:
        r["height"] = height
    return r


def cnt(cat, lo=None, hi=None):
    c = {"cat": cat}
    if lo is not None:
        c["min"] = lo
    if hi is not None:
        c["max"] = hi
    return c


def eq(cat, v):
    return cnt(cat, v, v)


def prompt(pid, group, text, calls, counts, geometry=None, clash=None, ids=None, setup=None, rel=None, ifc_min=None, change=None):
    return {"id": pid, "group": group, "prompt": text, "setup": setup or [], "calls": calls,
            "spec": {"counts": counts, "geometry": geometry or {}, "clash": clash, "ids": ids,
                     "rel": rel or [], "change": change or [], "ifc_storeys_min": ifc_min}}


# ---------------------------------------------------------------- buildings (20)
def houseplan(pid, kind, cols, rows, w, d, storeys=1, h=3.0, roof=None, names=None, windows=1):
    """cols x rows rooms of w x d metres; storeys stacked; optional roof gable|hip|flat."""
    levels = [{"name": G if i == 0 else f"Level {i + 1}", "elevation": round(i * h, 3), "height": h} for i in range(storeys)]
    rooms, slabs, room_area = [], [], 0.0
    nm = names or ["Room"]
    k = 0
    for s, lv in enumerate(levels):
        for r in range(rows):
            for c in range(cols):
                k += 1
                poly = rect(c * w, r * d, w, d)
                rooms.append(room(lv["name"], f"{nm[(k - 1) % len(nm)]} {k}", "office" if kind == "office" else "living", poly, 1, windows))
                room_area += area(poly)
        slabs.append({"level": lv["name"], "polygon": rect(0, 0, cols * w, rows * d)})
    calls = [scene(title=f"{kind}", levels=levels, rooms=rooms, slabs=slabs)]
    plan = cols * w * rows * d
    if roof:
        calls.append(scene(title="Roof", roofs=[{"level": levels[-1]["name"], "polygon": rect(0, 0, cols * w, rows * d),
                                                 "kind": roof, "slope": 30 if roof != "flat" else 2, "overhang": 0.4,
                                                 "offset": h}]))
    nroom = cols * rows * storeys
    counts = [eq("room", nroom), eq("door", nroom), eq("window", nroom * windows), cnt("wall", 3, 4 * nroom), cnt("floor", storeys)]
    if roof:
        counts.append(eq("roof", 1))
    top = storeys * h
    geo = {"area": [{"cat": "floor", "expect": round(plan * storeys, 2), "lo": 0.97, "hi": 1.05},
                    {"cat": "room", "expect": round(room_area, 2), "lo": 0.75, "hi": 1.03}],
           "levels_min": storeys}
    if not roof:
        geo["top_z"] = {"min": round(top - 0.05, 2), "max": round(top + 0.5, 2)}
    else:
        geo["top_z"] = {"min": round(top - 0.05, 2)}
    word = {1: "one storey", 2: "two storeys", 3: "three storeys", 4: "four storeys", 5: "five storeys"}[storeys]
    rt = {"gable": " with a gable roof of 30 degrees", "hip": " with a hip roof of 30 degrees", "flat": " with a flat roof", None: ""}[roof]
    text = (f"Model {kind} of {word}: {cols * rows} room{'s' if cols * rows > 1 else ''} per floor, each {n(w)} by {n(d)} m, "
            f"laid out {cols} by {rows}, storey height {n(h)} m, one door and {windows} window{'s' if windows > 1 else ''} per room, "
            f"a floor slab per storey{rt}.")
    ids = "elements_named.ids"
    # walls of upper storeys overlap the slab below by design, so only a single storey is checked
    clash = [{"a": ["wall"], "b": ["floor"], "max": 0}] if storeys == 1 else None
    return prompt(pid, "building", text, calls, counts, geo, clash, ids,
                  ifc_min=storeys)


def buildings():
    return [
        houseplan("B01", "a small cabin", 1, 1, 5, 4, roof="gable"),
        houseplan("B02", "a two-room flat", 2, 1, 4, 5),
        houseplan("B03", "a three-room house", 3, 1, 4, 4, roof="gable"),
        houseplan("B04", "a four-room bungalow", 2, 2, 4, 3.5, roof="hip"),
        houseplan("B05", "a six-room house", 3, 2, 4, 4),
        houseplan("B06", "an office floor", 4, 1, 6, 5, h=3.4),
        houseplan("B07", "a three-storey office block", 2, 1, 6, 6, storeys=3, h=3.5),
        houseplan("B08", "a two-storey family house", 2, 1, 5, 4, storeys=2, h=2.8, roof="gable"),
        houseplan("B09", "a four-storey apartment building", 3, 1, 5, 6, storeys=4, h=3.0, windows=2),
        houseplan("B10", "a five-storey residential block", 2, 2, 4.5, 4.5, storeys=5, h=3.0, roof="flat"),
        houseplan("B11", "a single-storey clinic", 4, 2, 4, 4, h=3.2),
        houseplan("B12", "a school wing", 5, 1, 7, 8, h=3.6, windows=2),
        houseplan("B13", "a retail unit", 1, 1, 12, 8, h=4.0, windows=3),
        houseplan("B14", "a storage hall", 1, 1, 30, 20, h=6.0, roof="flat", windows=2),
        houseplan("B15", "a two-storey hotel wing", 3, 2, 4, 5, storeys=2, h=3.0, windows=1),
        houseplan("B16", "a workshop", 2, 1, 10, 8, h=5.0, roof="gable", windows=2),
        houseplan("B17", "a kindergarten", 3, 2, 6, 5, h=3.2, roof="gable", windows=2),
        houseplan("B18", "a library", 2, 1, 15, 10, storeys=2, h=4.0, windows=3),
        houseplan("B19", "a restaurant", 2, 1, 9, 7, h=3.6, roof="flat", windows=3),
        _l_house(),
    ]


def _l_house():
    legs = [rect(0, 0, 10, 4), rect(0, 4, 4, 6)]
    rooms = [room(G, "Hall", "living", legs[0], 1, 0), room(G, "Wing", "bedroom", legs[1], 1, 1)]
    # edge 2 runs east to west: these windows sit east of the wing, whose door shares the hall's north wall
    rooms[0]["windows"] = [{"edge": 2, "offset": o, "width": 1.2, "height": 1.2, "sill": 0.9} for o in (2.5, 4.5)]
    calls = [scene(title="L house", levels=[{"name": G, "elevation": 0, "height": 3.0}], rooms=rooms,
                   slabs=[{"level": G, "polygon": p} for p in legs])]
    plan = sum(area(p) for p in legs)
    text = ("Model an L-shaped single-storey house made of two rectangles: a 10 by 4 m hall and a 4 by 6 m wing attached "
            "at its end, storey height 3 m, one door each, two windows in the hall and one in the wing, a floor slab under each part.")
    return prompt("B20", "building", text, calls,
                  [eq("room", 2), eq("door", 2), eq("window", 3), cnt("wall", 3, 8), cnt("floor", 2)],
                  {"area": [{"cat": "floor", "expect": plan, "lo": 0.97, "hi": 1.05}], "top_z": {"min": 2.95, "max": 3.5},
                   "levels_min": 1},
                  [{"a": ["wall"], "b": ["floor"], "max": 0}], "elements_named.ids", ifc_min=1)


# ---------------------------------------------------------------- structure (8)
def frame(pid, text, nx, ny, bx, by, storeys=1, h=3.5, beams="x", ids=None):
    levels = [{"name": G if i == 0 else f"Level {i + 1}", "elevation": round(i * h, 3), "height": h} for i in range(storeys + 1)]
    cols, bms = [], []
    for s in range(storeys):
        lv, top = levels[s]["name"], levels[s + 1]["name"]
        for i in range(nx):
            for j in range(ny):
                cols.append({"level": lv, "at": [i * bx, j * by], "top_level": top})
        z = 0.0  # relative to the level the beam sits on
        if beams in ("x", "xy"):
            for j in range(ny):
                for i in range(nx - 1):
                    bms.append({"level": top, "a": [i * bx, j * by], "b": [(i + 1) * bx, j * by], "z": z})
        if beams in ("y", "xy"):
            for i in range(nx):
                for j in range(ny - 1):
                    bms.append({"level": top, "a": [i * bx, j * by], "b": [i * bx, (j + 1) * by], "z": z})
    # both directions: an IfcGrid with axes in one direction only is not valid IFC
    grids = [{"name": chr(65 + i), "a": [i * bx, -1], "b": [i * bx, (ny - 1) * by + 1]} for i in range(nx)]
    grids += [{"name": str(j + 1), "a": [-1, j * by], "b": [(nx - 1) * bx + 1, j * by]} for j in range(ny)]
    calls = [scene(title="Frame", levels=levels, grids=grids, structure={"columns": cols, "beams": bms})]
    counts = [eq("column", len(cols)), eq("beam", len(bms))]
    geo = {"top_z": {"min": round(storeys * h - 0.1, 2), "max": round(storeys * h + 0.8, 2)}, "levels_min": storeys + 1}
    return prompt(pid, "structure", text, calls, counts, geo, [{"a": ["column"], "b": ["beam"], "max": 0}], ids,
                  ifc_min=storeys + 1)


def structures():
    return [
        frame("S01", "Create a 3 by 3 grid of columns on 6 m bays, 3.5 m high, joined by beams in the X direction only.", 3, 3, 6, 6, beams="x"),
        frame("S02", "Create a steel-style frame of 4 columns by 3 columns on 5 m by 6 m bays, 4 m high, with beams along both directions at the top.", 4, 3, 5, 6, h=4, beams="xy"),
        frame("S03", "Place a row of 5 columns 7 m apart, 3 m high, with a beam between each neighbouring pair.", 5, 1, 7, 6, h=3, beams="x"),
        frame("S04", "Build three portal frames 6 m apart, each two columns 8 m apart and 5 m high with a beam across the top.", 2, 3, 8, 6, h=5, beams="x"),
        frame("S05", "Model a two-storey concrete frame, 3 columns by 2 columns on 6 m bays, 3.2 m per storey, beams in the long direction on each floor.", 3, 2, 6, 6, storeys=2, h=3.2, beams="x"),
        frame("S06", "A canopy on 6 columns (3 by 2, 8 m by 10 m spacing), 4 m high, with beams linking the columns in both directions.", 3, 2, 8, 10, h=4, beams="xy"),
        frame("S07", "Parking deck frame: 4 by 3 columns on 8 m bays, 3 m high, beams in both directions.", 4, 3, 8, 8, h=3, beams="xy"),
        frame("S08", "Three-storey frame: 2 by 2 columns on 6 m bays, 3.6 m per storey, beams in both directions on every floor.", 2, 2, 6, 6, storeys=3, h=3.6, beams="xy"),
    ]


# ---------------------------------------------------------------- families (8)
def family(pid, name, text, params, forms, total_h_mm, k, vol):
    d = {"name": name, "category": "generic", "host": "none", "params": params, "forms": forms}
    calls = [call("define_family", title=name, family=d),
             call("create_type", title="Type", cat="comp", name="Std", fields={"family": name}),
             call("create_elements", title="Place", cat="comp",
                  items=[{"type": "comp_type:n1", "at": [i * 3.0, 0, 0]} for i in range(k)])]
    geo = {"volume": [{"cat": "comp", "expect": round(vol * k, 4), "lo": 0.95, "hi": 1.05}],
           "top_z": {"min": round(total_h_mm / 1000 - 0.05, 3), "max": round(total_h_mm / 1000 + 0.05, 3)}}
    return prompt(pid, "family", text, calls, [eq("comp", k)], geo, None, None)


def p(name, default, lo=None, hi=None):
    d = {"name": name, "type": "length", "scope": "type", "unit": "mm", "default": default}
    if lo is not None:
        d.update(min=lo, max=hi)
    return d


def box(nm, x0, y0, x1, y1, z0, z1, **kw):
    return {"name": nm, "extrude": {"rect": [x0, y0, x1, y1]}, "z": [z0, z1], **kw}


def families():
    out = []
    out.append(family("F01", "SimpleTable",
                      "Define a parametric table family with length 1600 mm, depth 800 mm, height 750 mm and a 40 mm top slab on four square legs of 60 mm. Place 3 of them 3 m apart.",
                      [p("L", 1600, 800, 3000), p("D", 800, 500, 1200), p("H", 750, 600, 900), p("T", 40, 20, 80), p("Leg", 60, 40, 100)],
                      [box("Top", "0", "0", "L", "D", "H - T", "H"),
                       box("Leg1", "0", "0", "Leg", "Leg", "0", "H - T"), box("Leg2", "L - Leg", "0", "L", "Leg", "0", "H - T"),
                       box("Leg3", "0", "D - Leg", "Leg", "D", "0", "H - T"), box("Leg4", "L - Leg", "D - Leg", "L", "D", "0", "H - T")],
                      750, 3, 0.061424))
    out.append(family("F02", "ParkBench",
                      "Define a parametric bench family 1800 mm long, 450 mm deep, seat height 450 mm and a backrest rising to 850 mm, on two slab supports. Place 2 benches.",
                      [p("L", 1800, 1000, 3000), p("D", 450, 350, 600), p("SeatH", 450, 400, 500), p("TopH", 850, 700, 1000)],
                      [box("Seat", "0", "0", "L", "D", "SeatH - 40mm", "SeatH"),
                       box("Back", "0", "0", "L", "60mm", "SeatH", "TopH"),
                       box("SupA", "100mm", "0", "160mm", "D", "0", "SeatH - 40mm"),
                       box("SupB", "L - 160mm", "0", "L - 100mm", "D", "0", "SeatH - 40mm")],
                      850, 2, 0.09774))
    out.append(family("F03", "Bollard",
                      "Define a round bollard family: diameter 200 mm, height 900 mm, with a 260 mm wide, 50 mm tall base plate. Place 5 bollards.",
                      [p("Dia", 200, 100, 400), p("H", 900, 600, 1200), p("Base", 260, 200, 500)],
                      [{"name": "Post", "extrude": {"circle": ["0", "0", "Dia / 2"]}, "z": ["50mm", "H"]},
                       {"name": "Plate", "extrude": {"circle": ["0", "0", "Base / 2"]}, "z": ["0", "50mm"]}],
                      900, 5, 0.029359))
    out.append(family("F04", "Planter",
                      "Define a planter box family 1200 mm by 500 mm, 600 mm tall with 80 mm walls and an open top (hollow inside, closed bottom). Place 4 planters.",
                      [p("L", 1200, 600, 3000), p("D", 500, 300, 900), p("H", 600, 300, 900), p("Wall", 80, 40, 150)],
                      [box("Shell", "0", "0", "L", "D", "0", "H"),
                       {**box("Cavity", "Wall", "Wall", "L - Wall", "D - Wall", "Wall", "H"), "void": True}],
                      600, 4, 0.176128))
    out.append(family("F05", "Shelf",
                      "Define a freestanding shelf unit family 900 mm wide, 300 mm deep, 1800 mm tall, made of two side panels and three 25 mm shelves. Place 3 units.",
                      [p("W", 900, 400, 1500), p("D", 300, 200, 500), p("H", 1800, 900, 2400), p("T", 25, 15, 40)],
                      [box("SideL", "0", "0", "T", "D", "0", "H"), box("SideR", "W - T", "0", "W", "D", "0", "H"),
                       box("S1", "T", "0", "W - T", "D", "0", "T"), box("S2", "T", "0", "W - T", "D", "H / 2", "H / 2 + T"),
                       box("S3", "T", "0", "W - T", "D", "H - T", "H")],
                      1800, 3, 0.046125))
    out.append(family("F06", "Pedestal",
                      "Define a stepped pedestal family: a 600 mm square base 150 mm tall, a 400 mm square shaft up to 1000 mm and a 500 mm square cap 100 mm thick on top (total height 1100 mm). Place 2 pedestals.",
                      [p("Base", 600, 400, 900), p("Shaft", 400, 200, 700), p("H", 1100, 800, 1500)],
                      [box("Base", "0", "0", "Base", "Base", "0", "150mm"),
                       box("Shaft", "(Base - Shaft) / 2", "(Base - Shaft) / 2", "(Base + Shaft) / 2", "(Base + Shaft) / 2", "150mm", "H - 100mm"),
                       box("Cap", "(Base - 500mm) / 2", "(Base - 500mm) / 2", "(Base + 500mm) / 2", "(Base + 500mm) / 2", "H - 100mm", "H")],
                      1100, 2, 0.215))
    out.append(family("F07", "Kiosk",
                      "Define a small kiosk family 2400 mm by 2000 mm, 2500 mm tall, as a hollow box with 100 mm walls and a 300 mm roof overhang slab 100 mm thick on top (total height 2600 mm). Place 2 kiosks.",
                      [p("L", 2400, 1500, 4000), p("D", 2000, 1500, 3000), p("H", 2500, 2200, 3000), p("Wall", 100, 60, 200), p("Over", 300, 0, 600)],
                      [box("Shell", "0", "0", "L", "D", "0", "H"),
                       {**box("Cavity", "Wall", "Wall", "L - Wall", "D - Wall", "Wall", "H"), "void": True},
                       box("Roof", "-Over", "-Over", "L + Over", "D + Over", "H", "H + 100mm")],
                      2600, 2, 3.276))
    out.append(family("F08", "WaterTank",
                      "Define a cylindrical water tank family: diameter 2000 mm, wall height 1800 mm on a 100 mm round plinth slightly wider (2200 mm). Total height 1900 mm. Place 2 tanks.",
                      [p("Dia", 2000, 1000, 4000), p("H", 1800, 1000, 3000), p("Plinth", 2200, 1200, 4400)],
                      [{"name": "Plinth", "extrude": {"circle": ["0", "0", "Plinth / 2"]}, "z": ["0", "100mm"]},
                       {"name": "Tank", "extrude": {"circle": ["0", "0", "Dia / 2"]}, "z": ["100mm", "H + 100mm"]}],
                      1900, 2, 6.035))
    return out


# ---------------------------------------------------------------- edits (14)
def base_house(cols=3, roof=None, storeys=1, windows=1):
    b = houseplan("x", "house", cols, 1, 4, 4, storeys=storeys, roof=roof, windows=windows)
    return b["calls"], b["spec"]


def edit(pid, text, extra_calls, counts, change, rel=None, cols=3, roof=None, storeys=1, windows=1, geometry=None):
    """`change` is what the prompt asks for, in numbers; an edit that misses it scores 0."""
    setup, spec = base_house(cols, roof, storeys, windows)
    return prompt(pid, "edit", text, extra_calls, counts, geometry, None, None, setup=setup, rel=rel, change=change)


def edits():
    pre = "Given a single-storey house of 3 rooms in a row (4 by 4 m each, 3 m storey height, one door and one window per room): "
    pre_r = "Given a single-storey house of 3 rooms in a row (4 by 4 m each, 3 m storey height, with a gable roof of 30 degrees): "
    cn = lambda cat, lo, hi=None: {"kind": "count", "cat": cat, "min": lo, "max": lo if hi is None else hi}
    at = lambda cat, pts: {"kind": "positions", "cat": cat, "xy": pts}
    rooms3 = [[2, 2], [6, 2], [10, 2]]
    corners = [[0, 0], [12, 0], [12, 4], [0, 4]]
    o = []
    o.append(edit("E01", pre + "remove all windows.", [call("delete_elements", title="No windows", target={"filter": "category=window"})],
                  [eq("door", 3), eq("room", 3)], [cn("window", 0)], [{"cat": "wall", "mult": 1}]))
    o.append(edit("E02", pre + "remove all doors.", [call("delete_elements", title="No doors", target={"filter": "category=door"})],
                  [eq("window", 3), eq("room", 3)], [cn("door", 0)], [{"cat": "wall", "mult": 1}]))
    o.append(edit("E03", pre + "add a second storey by creating a level at 3 m and copying every wall up to it.",
                  [call("create_level", title="Level 2", name="Level 2", elevation=3.0),
                   call("copy_elements", title="Walls up", target={"filter": "category=wall"}, offsets=[[0, 0, 3.0]])],
                  [], [{"kind": "copies", "cat": "wall", "by": [0, 0, 3.0]}], [{"cat": "wall", "mult": 2}],
                  geometry={"top_z": {"min": 5.9, "max": 6.6}, "levels_min": 2}))
    o.append(edit("E04", pre + "add a second storey with three more rooms of the same size directly above the first three, 3 m higher, and a slab over it.",
                  [scene(title="Level 2", levels=[{"name": "Level 2", "elevation": 3.0, "height": 3.0}],
                         rooms=[room("Level 2", f"Room {i + 4}", "living", rect(i * 4, 0, 4, 4)) for i in range(3)],
                         slabs=[{"level": "Level 2", "polygon": rect(0, 0, 12, 4)}])],
                  [eq("door", 6), eq("window", 6)], [cn("room", 6), at("door", [[2, 0], [6, 0], [10, 0]] * 2)],
                  geometry={"top_z": {"min": 5.9, "max": 6.6}, "levels_min": 2}))
    o.append(edit("E05", pre + "shift every wall 0.5 m east. Nothing may be added or lost.",
                  [call("move_elements", title="Shift walls", target={"filter": "category=wall"}, by=[0.5, 0])],
                  [eq("room", 3), eq("door", 3), eq("window", 3)], [{"kind": "shifted", "cat": "wall", "by": [0.5, 0, 0]}], [{"cat": "wall", "mult": 1}]))
    o.append(edit("E06", pre_r + "make the roof flatter: slope 20 degrees instead of 30.",
                  [call("update_elements", title="Slope 20", target={"filter": "category=roof"}, set={"slope": 20})],
                  [eq("roof", 1)], [{"kind": "area_ratio", "cat": "roof", "ratio": round(math.cos(math.radians(30)) / math.cos(math.radians(20)), 4), "tol": 0.08}],
                  roof="gable"))
    o.append(edit("E07", pre + "add a gable roof of 30 degrees with 0.4 m overhang over the whole footprint.",
                  [scene(title="Roof", roofs=[{"level": G, "polygon": rect(0, 0, 12, 4), "kind": "gable", "slope": 30, "overhang": 0.4, "offset": 3.0}])],
                  [eq("room", 3)], [cn("roof", 1), at("roof", [[6, 2]])]))
    o.append(edit("E08", pre + "add four columns, one at each outer corner of the house, 3 m high.",
                  [scene(title="Columns", structure={"columns": [{"level": G, "at": p} for p in corners]})],
                  [eq("room", 3)], [cn("column", 4), at("column", corners)]))
    o.append(edit("E09", pre + "add an attic level at 3 m and copy every wall up onto it.",
                  [call("create_level", title="Attic", name="Attic", elevation=3.0),
                   call("copy_elements", title="Attic walls", target={"filter": "category=wall"}, offsets=[[0, 0, 3.0]])],
                  [eq("room", 3)], [{"kind": "copies", "cat": "wall", "by": [0, 0, 3.0]}], [{"cat": "wall", "mult": 2}], geometry={"levels_min": 2}))
    o.append(edit("E10", pre_r + "remove the roof.", [call("delete_elements", title="No roof", target={"filter": "category=roof"})],
                  [eq("room", 3), eq("door", 3)], [cn("roof", 0)], [{"cat": "wall", "mult": 1}], roof="gable"))
    o.append(edit("E11", pre + "place columns along the south wall at x = 0, 3, 6, 9 and 12 m, delete them all again, then place three columns at x = 0, 6 and 12 m on the same line.",
                  [scene(title="Columns", structure={"columns": [{"level": G, "at": [i * 3, 0]} for i in range(5)]}),
                   call("delete_elements", title="Remove columns", target={"filter": "category=column"}),
                   scene(title="Three columns", structure={"columns": [{"level": G, "at": [i * 6, 0]} for i in range(3)]})],
                  [eq("room", 3)], [cn("column", 3), at("column", [[0, 0], [6, 0], [12, 0]])], [{"cat": "wall", "mult": 1}]))
    o.append(edit("E12", pre + "add two beams at 3 m height, one along each long side, from the first to the last corner.",
                  [scene(title="Beams", structure={"beams": [{"level": G, "a": [0, 0], "b": [12, 0], "z": 3.0},
                                                             {"level": G, "a": [0, 4], "b": [12, 4], "z": 3.0}]})],
                  [eq("room", 3)], [cn("beam", 2), at("beam", [[6, 0], [6, 4]])]))
    o.append(edit("E13", pre + "copy the whole house 20 m to the east to make a second identical house.",
                  [call("copy_elements", title="Second house", target={"all": True}, offsets=[[20, 0, 0]])],
                  [eq("door", 6), eq("window", 6)], [cn("room", 6), {"kind": "copies", "cat": "wall", "by": [20, 0, 0]}], [{"cat": "wall", "mult": 2}]))
    o.append(edit("E14", pre + "shift the whole house 2 m north. Counts must not change.",
                  [call("move_elements", title="Shift", target={"all": True}, by=[0, 2.0, 0])],
                  [eq("room", 3), eq("door", 3), eq("window", 3)],
                  [{"kind": "shifted", "cat": "wall", "by": [0, 2.0, 0]}, {"kind": "shifted", "cat": "floor", "by": [0, 2.0, 0]}],
                  [{"cat": "wall", "mult": 1}, {"cat": "floor", "mult": 1}]))
    return o


# ---------------------------------------------------------------- cassettes
def shell(c):
    """A scene call keeps its levels and grids only; any other call stays whole."""
    if c["tool"] != "author_scene":
        return c
    return {"tool": c["tool"], "args": {k: v for k, v in c["args"].items() if k in ("title", "levels", "grids")}}


def cassette(model, kind, note, items, degrade=False):
    resp = {}
    for it in items:
        calls = it["calls"]
        if degrade:
            calls = [shell(c) for c in calls[:1]] if it["group"] != "edit" else []
        resp[it["id"]] = {"calls": calls, "usage": None}
    return {"schema": "t2b-cassette/1", "suite": SUITE, "model": model, "kind": kind, "note": note, "responses": resp}


def main():
    items = buildings() + structures() + families() + edits()
    assert len(items) == 50, len(items)
    assert len({i["id"] for i in items}) == 50
    (HERE / "suite").mkdir(exist_ok=True)
    (HERE / "cassettes").mkdir(exist_ok=True)
    suite = {"schema": "t2b-suite/1", "suite": SUITE, "prompts": items}
    (HERE / "suite" / "prompts.json").write_text(json.dumps(suite, indent=1) + "\n", encoding="utf-8")
    for fn, c in (("reference", cassette("reference-script", "authored",
                                         "Hand-authored tool-call scripts that follow each prompt exactly. Not model output: the ceiling the scorer can award.", items)),
                  ("truncated", cassette("truncated-script", "synthetic",
                                         "The reference script cut after its first call, a scene reduced to its levels and grids (nothing for edits): a model that stops early.", items, True))):
        (HERE / "cassettes" / f"{fn}.json").write_text(json.dumps(c, indent=1) + "\n", encoding="utf-8")
    by = {}
    for i in items:
        by[i["group"]] = by.get(i["group"], 0) + 1
    print(len(items), by)


if __name__ == "__main__":
    main()
