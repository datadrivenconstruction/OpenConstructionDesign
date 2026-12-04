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

`void` on a body subtracts its volume.

Systems: supply_air return_air exhaust_air cold_water hot_water sanitary heating chilled_water sprinkler power
medical_gas gas refrigerant sanitary_vent condensate flue; networks: pipe duct cable_tray conduit. Yes/no: `param Lid bool type true`. `blend` outlines need
equal point counts; a cut ends with the word `void`.
Smooth: outlines ellipse superellipse egg rrect; round(r), shell(t) on extrude, loft (errors show the form):
`loft Bowl egg(0,0,200mm,300mm,0.2) egg(0,0,360mm,480mm,0.2) z(0,H) round(9mm) shell(9mm)`
Parts to nest by name: BoltSet ThreadedRod PipeElbow PipeTee FlushPlate AngleValve Hinge FloorFoot WeldFillet
(`family_read` shows sizes).
Repeat a body, never list copies (counts and steps are formulas, clauses multiply):

```text
extrude Bolt circle(0, 0, 9mm) z(0, 60mm) grid(2, Rows, 120mm, Pitch)   # nx, ny, dx, dy
extrude Rivet circle(0, 0, 8mm) z(0, 9mm) array(N, L / N, 0, 0)         # n, dx, dy, dz
extrude Stud circle(R, 0, 8mm) z(0, 30mm) polar(8, 0, 0)                # n, cx, cy[, sweep]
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
