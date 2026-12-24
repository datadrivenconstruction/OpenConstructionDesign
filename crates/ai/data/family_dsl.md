# Family definition text (reference for family_draft)

`#` starts a comment. Lengths carry units (`mm`, `m`, `in`), angles `deg`. Origin is the insertion point:
x right, y deep, z up. Check with `family_validate`, offer with `family_draft`. After a refusal send only
`patch: ["<line>", "-<head> <name>"]`: same head and name is replaced, `-` removes, others are added.

## Statements

One statement per line:

```text
family Table
category furniture # furniture generic casework plumbing lighting equipment air_terminal electrical
host none # none wall floor ceiling face
ifc IfcFurniture TABLE
param Width length type 1600mm
param LegH length type = Height - Top # formula
param Material material type "Oak"
table Sizes cols(key DN length mm, D length mm, N int) rows(50, 165, 4; 80, 200, 8) # see `table`
param D length type = lookup(Sizes, D, DN) # also lookup_lower, lookup_upper, lookup_linear
ref Left x = -Width / 2
type "1600x800" Width=1600mm, Depth=800mm
extrude Top rect(Left, Front, Right, Back) z(LegH, Height) mat(Material) show(medium, fine, 3d)
revolve Bowl poly(0,0, 250mm,0, 250mm,180mm) axis(0, 0) angle(360deg)
sweep Rail circle(0, 0, 15mm) path(0,0,0, 1m,0,0, 1m,1m,0) round(5cm) # bend radius; round(r, whole) may take a whole end leg
sweep Grip circle(0,0,9mm) path(0,0,0, 6cm,0,8cm, 0,0,16cm) curve(spline) # curve(arc) bulge(b) coil(r,pitch,turns) up(x,y,z) closed
blend Leg rect(-30mm,-30mm,30mm,30mm) rect(-20mm,-20mm,20mm,20mm) z(0, LegH)
loft Horn egg(..) circle(0,0,r) path(0,0,0, 0,0,H) follow smooth(1|2|3)
revolve Hood poly(2m,0, 2m,3m) open axis(x,y,z, dx,dy,dz) thick(t) side(out|in|both) cap(first|last|both)
symbol rect(Left, Front, Right, Back) show(coarse, medium, fine, plan)
connector Waste pipe sanitary at(0, 100mm, 0) dir(0, 0, -1) size(50mm)
mesh Body data(eJx...) scale(Width / 900mm, 1, 1) mat("Oak")
feature Body data(eJx...)
plant Crown part(foliage) form(Form) height(H) crown(W) trunk(D) clear(C) leaf(1) seed(Seed) mat(Leaves)
# tree: part(wood | foliage), form round oval conical columnar weeping palm vase spreading
```

`void` on a body subtracts its volume, `void cuts(Door, Handles)` only from what it names; on a wall a void is the
opening and spares the product unless it names bodies: `cuts(host, Frame)`.

A catalogue is one `table`, never nested if(): rows end with `;`, an empty cell is blank, texts are quoted, a length
column names its unit. Several keys: `lookup(T, Col, key1, key2)`. `lookup` wants the exact key, `_lower`/`_upper` the
nearest row, `_linear` interpolates. Only `param` and `ref` formulas read tables.

Systems: supply_air return_air exhaust_air cold_water hot_water sanitary heating chilled_water sprinkler power
medical_gas; networks: pipe duct cable_tray conduit. Yes/no: `param Lid bool type true`. `blend` outlines need
equal point counts; a cut ends with the word `void`.
Smooth: outlines ellipse superellipse egg rrect; round(r) fillet, chamfer(c) bevel, shell(t) (shell(t, 0): open ends) on extrude, loft:
`loft Bowl egg(0,0,200mm,300mm,0.2) egg(0,0,360mm,480mm,0.2) z(0,H) round(9mm) shell(9mm)`
Between coordinates of `poly` and `path`: `arc(angle, c1, c2)` (path: `arc(angle, c1, c2, z, rise)`), `via(mx, my, x, y)`,
`smooth(x, y, ...)`, `corner(x, y, r)`, `each(i, N, x, y, ...)`. Also `ngon(cx, cy, across, n)`, `letters("No {i + 1}", cx, cy, height)`.
A sweep takes several outlines, `at(0, 0.3, 1)`, `scale(1, 0.6)`, `twist(360deg)`, `upright`.
Edges (too big is cut to fit): `edges(round, 8mm)`, `edges(chamfer, 5mm, 3mm, top, convex)`; rules all top bottom side convex along(x) longer(L)
A thread or coil: outline (r, h) with `helix(pitch)` and `z(a, b)` for a path: `sweep Shank poly(R, 0, D/2, 0.44*P, D/2, 0.56*P, R, P) helix(P) z(0, L) core(R)`;
core = the rod in the same body (none: a spring), `starts(2)`, `left`, `taper(1/16)`, `runout(a, b)`; inner thread: the same with `clear(play) void`. Seen at detail fine only.
Parts to nest by name: BoltSet ThreadedRod PipeElbow PipeTee FlushPlate AngleValve Hinge FloorFoot WeldFillet
(`family_read` shows sizes).
Repeat a body, never list copies (counts and steps are formulas, clauses multiply):

```text
extrude Bolt circle(0, 0, 9mm) z(0, 60mm) grid(2, Rows, 120mm, Pitch) # nx, ny, dx, dy
extrude Rivet circle(0, 0, 8mm) z(0, 9mm) array(N, L / N, 0, 0) # n, dx, dy, dz
extrude Stud circle(R, 0, 8mm) z(0, 30mm) polar(8, 0, 0) # n, cx, cy[, sweep]
extrude Tread rect(R0, -W/2, R, W/2) z(-40mm, 0) each(i, N) turn(i * Step, 0, 0) move(0, 0, i * Rise) when(i != 2) # i = 0 .. N - 1
extrude Post circle(0, 0, 9mm) z(0, 1m) along(N, 0, 0, 0, L, 0, 0)
group Leaf parts(Panel, Grip) turn(Open, Hinge, 0) mirror(x, 0) # moves as one; flip: the image only
group Plate parts(Sheet, Hole) subtract # Sheet less Hole; or union, intersect
```

Features (keep their meaning; write `rule` lines for what the request requires):

```text
hole H1 cuts(Plate) at(x, y, T) dir(-z) d(PinD + 0.2mm) through csink(12mm, 90deg) # or depth(d), cbore(d, depth)
thread H1 M8x1.25 length(12mm) # nominal; d() may be left out; `real` cuts ridges
thread Bolt M8x1.25 length(20mm) real # outer ridges on a round rod or pipe: left start depth(h) crest(w) root(w) runout(l)
pattern Row of(H1) linear(3, 25mm, 0, 0) # or polar(n, cx, cy)
rule wall Plate >= 1.2mm # or wall all
rule gap Pin H1 >= 0.1mm <= 0.3mm
rule apart all
rule Width - 2 * Board >= 300mm "why"
```

## Reference planes, constraints, nesting

```text
ref Center x = 0 # pinned plane
ref Left x ~ -400mm # free: solved by the sketch
refline Diag at(0, 0) angle(~30deg) # angle: a formula or ~free
dim Width Left Right # Right − Left = Width (dimension tied to a parameter)
eq Left Center Right # equal spacing
align Shelf Top # planes coincide (alignment lock)
angle Tilt Front Diag # counter-clockwise angle from Front to Diag = Tilt
param Finish material type = if(Width > 1200mm, "Steel", "Oak")
param Legs familytype type "Leg:Round" # nested family type
visible Shelf HasShelf and Height > 600mm # shown only when true
origin Left Front 0 # insertion point
nest LegA Leg type(Round) at(Left, Front, 0) rot(0deg) set(Height = LegH, Mat = Finish)
nest LegB of(Legs) at(Right, Front, 0)
begin # nested definition up to `end` (after the family line)
family Leg
...
end
```

Parameter formulas cannot read free planes and lines (the sketch solves them later); solids, nests and the
insertion point can.

## Joints (ddcf 4)

```
joint Leaf hinge moves(Panel, Handle) at(0, 0, 0) dir(z) range(0deg, 90deg)
joint Drawer slide moves(Box) dir(0, -1, 0) range(0, 450mm)
joint Second hinge moves(Panel2) at(1800mm, 0, 0) dir(z) drive(-Leaf) # coupled; a gear: drive(-Leaf * 2)
joint Latch hinge moves(Lever) at(800mm, 0, 1m) dir(y) range(0deg, 45deg) on(Leaf)
```

The family is drawn at `rest` (0 unless `rest(v)`). `moves` names bodies, groups or nests. A positive angle
turns by the right hand about `dir`. A placed part takes `joint:Leaf=45deg`. `define_family`: `"joints": ["Leaf hinge ..."]`.

Detail: `show(coarse, medium, fine)`: levels a body or symbol is drawn at (default all); `define_family`: `"detail": ["fine"]`; `family_read`: `detail_levels`.

## Recipes and rights (ddcf 3)

A recipe lists the works and resources one family needs, as quantities only. It needs the `ddcf 3` header; a text
without these lines stays `ddcf 2`. Never write a price, a currency or a cost: they live in a separate price layer.
Use only work and resource ids you were given (`source:code`); never invent an id, a norm or a quantity. A recipe
you write has status `draft`; only a person sets `checked`.

```text
ddcf 3
license CC-BY-4.0 # SPDX id: AGPL-3.0-only, CC-BY-4.0 or CC0-1.0
author "Name" # optional
provenance "own work" # where the geometry and norms come from
recipe "Variant" draft pcs 1 # variant, status draft|checked, unit, qty_base formula
work "Variant" source:W1 pcs 1 # work id, unit, quantity per qty_base unit
resource "Variant" source:R1 labour h 0.5 # resource id, kind labour|material|machine, unit, per unit of work
```

Units: pcs set m m2 m3 kg t l h kwh. `qty_base` is `1` for a count or a formula such as `Width * Height`. Write the
`recipe` line before its `work` and `resource` lines; a variant name is unique. In `patch` a recipe line is matched by its
variant, a work or resource line by variant and id: `-work "Variant" source:W1` removes one.
