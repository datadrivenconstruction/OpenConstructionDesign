# Family definition text (reference for family_draft)

`#` starts a comment. Lengths carry units (`mm`, `m`, `in`), angles `deg`. Origin is the insertion point:
x right, y deep, z up. Check with `family_validate`, offer with `family_draft`. After a refusal send only
`patch: ["<line>", "-<head> <name>"]`: same head and name is replaced, `-` removes, others are added.

## Statements and parameters

Parametric families, one statement per line:

```text
family Table
category furniture            # furniture generic casework plumbing lighting equipment air_terminal electrical
host none                     # none wall floor ceiling face
ifc IfcFurniture TABLE        # optional
param Width length type 1600mm
param LegH length type = Height - Top      # formula
param Material material type "Oak"
table Sizes cols(key DN length mm, D length mm, N int) rows(50, 165, 4; 80, 200, 8)  # see `table`
param D length type = lookup(Sizes, D, DN)  # also lookup_lower, lookup_upper, lookup_linear
ref Left x = -Width / 2       # reference plane
type "1600x800" Width=1600mm, Depth=800mm
extrude Top rect(Left, Front, Right, Back) z(LegH, Height) mat(Material) show(medium, fine, 3d)
revolve Bowl poly(0,0, 250mm,0, 250mm,180mm) axis(0, 0) angle(360deg)
sweep Rail circle(0, 0, 15mm) path(0,0,0, 1m,0,0, 1m,1m,0)
blend Leg rect(-30mm,-30mm,30mm,30mm) rect(-20mm,-20mm,20mm,20mm) z(0, LegH)
symbol rect(Left, Front, Right, Back) show(coarse, medium, fine, plan)
connector Waste pipe sanitary at(0, 100mm, 0) dir(0, 0, -1) size(50mm)
mesh Body data(eJx...) scale(Width / 900mm, 1, 1) mat("Oak") # mesh
feature Body data(eJx...)     # feature timeline
plant Crown part(foliage) form(Form) height(H) crown(W) trunk(D) clear(C) leaf(1) seed(Seed) mat(Leaves)
                              # tree: part(wood | foliage), form round oval conical columnar
                              # weeping palm vase spreading
```

`void` on a body subtracts its volume. `void cuts(Door, Handles)` cuts only the bodies or groups it names; in a
family on a wall a void is the opening of the wall unless it names bodies: `cuts(all)`, `cuts(wall, Frame)`.

A catalogue is one `table`, never nested if(): rows end with `;`, an empty cell is blank, a text is quoted, a length
column names its unit. Several `key` columns: `lookup(T, Col, key1, key2)`. `lookup` wants the exact key, `lookup_lower` and
`lookup_upper` take the nearest row, `lookup_linear` interpolates. Only `param` and `ref` formulas read tables.

Systems: supply_air return_air exhaust_air cold_water hot_water sanitary heating chilled_water sprinkler power
medical_gas; networks: pipe duct cable_tray conduit. Yes/no: `param Lid bool type true`. `blend` outlines need
equal point counts; a cut ends with the word `void`.
Smooth: outlines ellipse superellipse egg rrect; round(r) fillet, chamfer(c) bevel, shell(t) or shell(t, floor; 0 opens both ends) on extrude, loft (errors show the form):
`loft Bowl egg(0,0,200mm,300mm,0.2) egg(0,0,360mm,480mm,0.2) z(0,H) round(9mm) shell(9mm)`
Outlines and paths: `poly`, `path`, symbol `poly` and `loop` take between their coordinates `arc(angle, c1, c2)` from the last
point round the centre (path: `arc(angle, c1, c2, z, rise)` is a helix), `via(mx, my, x, y)` an arc through a point,
`smooth(x, y, ...)` a curve, `corner(x, y, r)` one rounded corner, `each(i, N, x, y, ...)` repeated points;
`ngon(cx, cy, across, n)` is a regular polygon by its flats: `extrude Flight poly(0, 0, each(i, N, i*T, (i+1)*R, (i+1)*T, (i+1)*R), N*T, 0) z(0, W) dir(y)`
`along(n, x0, y0, z0, x1, y1, z1, ...)` spreads n copies of a body drawn at the origin over a path, ends included, upright, x along it.
`extrude Title letters("Floor {i + 1}", cx, cy, height, width) z(0, 3mm) dir(y)` is raised text (a void engraves it); it reads from the second z value.
A sweep may change on the way: `sweep Arm circle(0,0,40mm) circle(0,0,18mm) path(...)` tapers, outlines of different kinds join
(`frame(...) ring(...)`: open square to round), `at(0, 0.3, 1)` their places, `scale(1, 0.6, 1)`, `twist(360deg)`, `upright` stays plumb.
Parts to nest by name: BoltSet ThreadedRod PipeElbow PipeTee FlushPlate AngleValve Hinge FloorFoot WeldFillet
(`family_read` shows sizes).
Repeat a body, never list copies (counts and steps are formulas, clauses multiply):

```text
extrude Bolt circle(0, 0, 9mm) z(0, 60mm) grid(2, Rows, 120mm, Pitch)   # nx, ny, dx, dy
extrude Rivet circle(0, 0, 8mm) z(0, 9mm) array(N, L / N, 0, 0)         # n, dx, dy, dz
extrude Stud circle(R, 0, 8mm) z(0, 30mm) polar(8, 0, 0)                # n, cx, cy[, sweep]
extrude Tread rect(R0, -W/2, R, W/2) z(-40mm, 0) each(i, N) turn(i * Step, 0, 0) move(0, 0, (i + 1) * Rise)  # copy number i = 0 .. N - 1 in any formula
extrude Fin rect(0, 0, 2mm, D) z(0, choose(i, 60mm, 80mm, 90mm)) each(i, 3) move(i * P, 0, 0) when(i != 1)     # choose: value i of a list; when: skip copies
group Leaf parts(Panel, Grip, Swing) turn(Open, Hinge, 0) mirror(x, 0)  # bodies, nests, named symbols, groups as one; mirror(axis, at) adds the image, flip leaves only the image, move(dx, dy, dz)
```

## Reference planes, constraints, nesting

Planes solved by a sketch, conditions and nesting:

```text
ref Center x = 0                 # pinned plane
ref Left x ~ -400mm              # free: solved by the sketch
refline Diag at(0, 0) angle(~30deg)   # angle: a formula or ~free
dim Width Left Right             # Right − Left = Width (dimension tied to a parameter)
eq Left Center Right             # equal spacing
align Shelf Top                  # planes coincide (alignment lock)
angle Tilt Front Diag            # counter-clockwise angle from Front to Diag = Tilt
param Finish material type = if(Width > 1200mm, "Steel", "Oak")   # text condition
param Legs familytype type "Leg:Round"   # nested family type
visible Shelf HasShelf and Height > 600mm  # shown only when true
origin Left Front 0              # insertion point
nest LegA Leg type(Round) at(Left, Front, 0) rot(0deg) set(Height = LegH, Mat = Finish)
nest LegB of(Legs) at(Right, Front, 0)     # from the familytype parameter
begin                            # nested definition up to `end` (after the family line)
family Leg
...
end
```

Parameter formulas cannot reference free planes and lines (the sketch solves them
after the parameters); solids, nests and the insertion point can.

Levels of detail: `show(coarse, medium, fine)` on a body or symbol picks the levels it is drawn at (default: all three); a window can be a box at coarse, frame and glass at medium, full profiles at fine. In `define_family` JSON a form takes `"detail": ["medium", "fine"]` (or one level). `family_read` reports the parts of each level in `detail_levels`.

## Recipes and rights (ddcf 3)

A recipe lists the works and resources one family needs, as quantities only. It needs the `ddcf 3` header; a text
without these lines stays `ddcf 2`. Never write a price, a currency or a cost: they live in a separate price layer.
Use only work and resource ids you were given (`source:code`); never invent an id, a norm or a quantity. A recipe
you write has status `draft`; only a person sets `checked`.

```text
ddcf 3
license CC-BY-4.0             # SPDX id: AGPL-3.0-only, CC-BY-4.0 or CC0-1.0
author "Name"                 # optional
provenance "own work"         # where the geometry and norms come from
recipe "Variant" draft pcs 1  # variant, status draft|checked, unit, qty_base formula over the parameters
work "Variant" source:W1 pcs 1                       # work id, unit, quantity per qty_base unit
resource "Variant" source:R1 labour h 0.5            # resource id, kind labour|material|machine, unit, per unit of work
```

Units: pcs set m m2 m3 kg t l h kwh. `qty_base` is `1` for a count or a formula such as `Width * Height`. Write the
`recipe` line before its `work` and `resource` lines; a variant name is unique. In `patch` a recipe line is matched by its
variant, a work or resource line by variant and id: `-work "Variant" source:W1` removes one.
