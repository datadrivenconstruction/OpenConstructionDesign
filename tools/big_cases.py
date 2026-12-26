# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Generated IFC4 files for the cases open models do not give (tools/big_bench.py).

  python tools/big_cases.py CASE OUT.ifc    (the cases are the keys of CASES)

services: pipes, ducts and bends as unique tessellated round bodies of about 1 or 10 million
triangles. furniture: 100 000 placements of 50 bodies, shifted, turned, tilted and mirrored.
building: walls, floors and furniture of six storeys, at the origin or 5 000 km away from it.
mixed: 20 or 200 MB of walls with openings, floors, faceted and mapped bodies, pipes, properties.
The same case gives the same bytes every time.
"""
import math
import sys

SIDES = 64  # around a round part
BEND_STEPS = 16  # along a quarter bend
B64 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$"
# 3 000 km east and 4 000 km north: 5 000 km from the origin
FAR = (3_000_000.0, 4_000_000.0, 0.0)


def guid(n):
    s = ""
    for _ in range(22):
        s = B64[n % 64] + s
        n //= 64
    return s


def num(v):
    s = f"{v:.6f}".rstrip("0")
    return "0." if s == "-0." else s


def tup(p):
    return "(" + ",".join(num(c) for c in p) + ")"


class Step:
    """A STEP file written record by record; products collect per storey."""

    def __init__(self, f, site_at=(0.0, 0.0, 0.0), storeys=1):
        self.f, self.n, self.g = f, 0, 0
        self.triangles = 0
        self.products = 0
        self.bytes = 0
        f.write("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'2;1');\n"
                "FILE_NAME('bench.ifc','2026-01-01T00:00:00',(''),(''),'','','');\n"
                "FILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n")
        origin = self.axis()
        self.context = self.add(f"IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#{origin},$)")
        metre = self.add("IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)")
        angle = self.add("IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.)")
        units = self.add(f"IFCUNITASSIGNMENT((#{metre},#{angle}))")
        project = self.add(f"IFCPROJECT({self.gid()},$,'Bench',$,$,$,$,(#{self.context}),#{units})")
        site_pl = self.place(site_at)
        site = self.add(f"IFCSITE({self.gid()},$,'Site',$,$,#{site_pl},$,$,.ELEMENT.,$,$,$,$,$)")
        b_pl = self.place((0.0, 0.0, 0.0), rel=site_pl)
        building = self.add(f"IFCBUILDING({self.gid()},$,'Building',$,$,#{b_pl},$,$,.ELEMENT.,$,$,$)")
        self.aggregate(project, [site])
        self.aggregate(site, [building])
        self.storeys = []
        for k in range(storeys):
            pl = self.place((0.0, 0.0, 3.5 * k), rel=b_pl)
            s = self.add(f"IFCBUILDINGSTOREY({self.gid()},$,'L{k}',$,$,#{pl},$,$,.ELEMENT.,{num(3.5 * k)})")
            self.storeys.append((s, pl, []))
        self.aggregate(building, [s for s, _, _ in self.storeys])

    def add(self, text):
        self.n += 1
        line = f"#{self.n}={text};\n"
        self.bytes += len(line)
        self.f.write(line)
        return self.n

    def gid(self):
        self.g += 1
        return f"'{guid(self.g)}'"

    def aggregate(self, whole, parts):
        refs = ",".join(f"#{p}" for p in parts)
        self.add(f"IFCRELAGGREGATES({self.gid()},$,$,$,#{whole},({refs}))")

    def point(self, p):
        return self.add(f"IFCCARTESIANPOINT({tup(p)})")

    def direction(self, d):
        return self.add(f"IFCDIRECTION({tup(d)})")

    def axis(self, at=(0.0, 0.0, 0.0), z=None, x=None):
        p = self.point(at)
        zs = "$" if z is None else f"#{self.direction(z)}"
        xs = "$" if x is None else f"#{self.direction(x)}"
        return self.add(f"IFCAXIS2PLACEMENT3D(#{p},{zs},{xs})")

    def place(self, at, z=None, x=None, rel=None):
        a = self.axis(at, z, x)
        r = "$" if rel is None else f"#{rel}"
        return self.add(f"IFCLOCALPLACEMENT({r},#{a})")

    def faces(self, points, tris):
        pts = self.add("IFCCARTESIANPOINTLIST3D((" + ",".join(tup(p) for p in points) + "))")
        idx = ",".join(f"({a + 1},{b + 1},{c + 1})" for a, b, c in tris)
        return self.add(f"IFCTRIANGULATEDFACESET(#{pts},$,.T.,({idx}),$)")

    def product(self, cls, name, storey, items, kind="Tessellation", at=(0.0, 0.0, 0.0), z=None, x=None, tail="$,$",
                axis=None):
        _, rel, held = self.storeys[storey]
        pl = self.place(at, z, x, rel)
        refs = ",".join(f"#{i}" for i in items)
        rep = self.add(f"IFCSHAPEREPRESENTATION(#{self.context},'Body','{kind}',({refs}))")
        reps = f"#{rep}"
        if axis is not None:
            ends = ",".join(f"#{self.point(p)}" for p in axis)
            line = self.add(f"IFCPOLYLINE(({ends}))")
            reps = f"#{self.add(f"""IFCSHAPEREPRESENTATION(#{self.context},'Axis','Curve2D',(#{line}))""")},{reps}"
        shape = self.add(f"IFCPRODUCTDEFINITIONSHAPE($,$,({reps}))")
        e = self.add(f"{cls}({self.gid()},$,'{name}',$,$,#{pl},#{shape},{tail})")
        held.append(e)
        value = self.add(f"IFCPROPERTYSINGLEVALUE('Mark',$,IFCLABEL('m{self.products}'),$)")
        pset = self.add(f"IFCPROPERTYSET({self.gid()},$,'Pset_Bench',$,(#{value}))")
        self.add(f"IFCRELDEFINESBYPROPERTIES({self.gid()},$,$,$,(#{e}),#{pset})")
        self.products += 1
        return e

    def finish(self):
        for s, _, held in self.storeys:
            if held:
                refs = ",".join(f"#{e}" for e in held)
                self.add(f"IFCRELCONTAINEDINSPATIALSTRUCTURE({self.gid()},$,$,$,({refs}),#{s})")
        self.f.write("ENDSEC;\nEND-ISO-10303-21;\n")


def cylinder(radius, length, sides=SIDES):
    """Closed cylinder along x: (points, triangles), outward."""
    ring = [(math.cos(2 * math.pi * i / sides) * radius, math.sin(2 * math.pi * i / sides) * radius)
            for i in range(sides)]
    pts = [(0.0, y, z) for y, z in ring] + [(length, y, z) for y, z in ring]
    tris = []
    for i in range(sides):
        j = (i + 1) % sides
        tris += [(i, j, sides + j), (i, sides + j, sides + i)]
    for i in range(1, sides - 1):
        tris += [(0, i + 1, i), (sides, sides + i, sides + i + 1)]
    return pts, tris


def bend(radius, turn, sides=SIDES, steps=BEND_STEPS):
    """Closed quarter bend of a tube of `radius` about z at distance `turn`, outward."""
    pts, tris = [], []
    for k in range(steps + 1):
        a = math.pi / 2 * k / steps
        for i in range(sides):
            b = 2 * math.pi * i / sides
            d = turn + radius * math.cos(b)
            pts.append((d * math.sin(a), turn - d * math.cos(a), radius * math.sin(b)))
    for k in range(steps):
        for i in range(sides):
            j = (i + 1) % sides
            p, q = k * sides, (k + 1) * sides
            tris += [(p + i, q + j, p + j), (p + i, q + i, q + j)]
    last = steps * sides
    for i in range(1, sides - 1):
        tris += [(0, i, i + 1), (last, last + i + 1, last + i)]
    return pts, tris


def box(x0, y0, z0, x1, y1, z1):
    pts = [(x, y, z) for z in (z0, z1) for y in (y0, y1) for x in (x0, x1)]
    quads = [(0, 2, 3, 1), (4, 5, 7, 6), (0, 1, 5, 4), (2, 6, 7, 3), (0, 4, 6, 2), (1, 3, 7, 5)]
    return pts, [t for a, b, c, d in quads for t in ((a, b, c), (a, c, d))]


def join(parts):
    pts, tris = [], []
    for p, t in parts:
        n = len(pts)
        pts += p
        tris += [(a + n, b + n, c + n) for a, b, c in t]
    return pts, tris


def services(step, target):
    """Round parts until `target` triangles: straight pipes and ducts, every fourth a bend;
    every body has its own size, so none is a repeat of another."""
    k = 0
    while step.triangles < target:
        x, y, z = (k % 100) * 2.5, (k // 100 % 100) * 1.2, 2.6 + (k // 10_000) * 0.6
        r = 0.02 + (k % 4) * 0.03 + k * 1e-7
        if k % 4 == 3:
            cls, mesh = "IFCPIPEFITTING", bend(r, 3 * r)
        else:
            cls = "IFCDUCTSEGMENT" if k % 4 == 2 else "IFCPIPESEGMENT"
            mesh = cylinder(r, 1.0 + (k % 100_000) * 1e-5)
        step.triangles += len(mesh[1])
        step.product(cls, f"run {k}", 0, [step.faces(*mesh)], at=(x, y, z))
        k += 1


def body(k):
    """Body `k` of the furniture: a top on four round legs with a back, sizes its own."""
    w, d, h = 0.5 + (k % 10) * 0.08, 0.4 + (k // 10) * 0.09, 0.4 + (k % 7) * 0.05
    parts = [box(0, 0, h, w, d, h + 0.04), box(0, d - 0.04, h + 0.04, w * 0.6, d, h + 0.4)]
    for x, y in ((0.05, 0.05), (w - 0.05, 0.05), (0.05, d - 0.05), (w - 0.05, d - 0.05)):
        pts, tris = cylinder(0.02, h, sides=16)
        # the cylinder runs along x: stood up along z
        parts.append(([(x - pz, y + py, px) for px, py, pz in pts], tris))
    return join(parts)


def furniture_maps(step, bodies):
    """`bodies` representation maps and the operators that use them as drawn and mirrored."""
    origin = step.axis()
    maps = []
    for k in range(bodies):
        pts, tris = body(k)
        rep = step.add(f"IFCSHAPEREPRESENTATION(#{step.context},'Body','Tessellation',(#{step.faces(pts, tris)}))")
        maps.append((step.add(f"IFCREPRESENTATIONMAP(#{origin},#{rep})"), len(tris)))
    zero = step.point((0.0, 0.0, 0.0))
    plain = step.add(f"IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#{zero},$,$)")
    ax, ay, az = (step.direction(v) for v in ((-1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)))
    mirror = step.add(f"IFCCARTESIANTRANSFORMATIONOPERATOR3D(#{ax},#{ay},#{zero},$,#{az})")
    return maps, plain, mirror


def furnish(step, maps, plain, mirror, k, storey, at):
    """Placement `k`: every one shifted; by turns as drawn, turned, tilted, mirrored."""
    mapped, tris = maps[k % len(maps)]
    kind = k % 4
    z = x = None
    turn = 2 * math.pi * (k * 37 % 360) / 360
    if kind == 1:
        x = (math.cos(turn), math.sin(turn), 0.0)
        z = (0.0, 0.0, 1.0)
    elif kind == 2:
        tilt = 0.05 + (k % 5) * 0.05
        z = (math.sin(tilt), 0.0, math.cos(tilt))
        x = (math.cos(tilt), 0.0, -math.sin(tilt))
    op = mirror if kind == 3 else plain
    item = step.add(f"IFCMAPPEDITEM(#{mapped},#{op})")
    step.triangles += tris
    step.product("IFCFURNITURE", f"f {k}", storey, [item], kind="MappedRepresentation", at=at, z=z, x=x)


def furniture(step, count, bodies=50):
    maps, plain, mirror = furniture_maps(step, bodies)
    for k in range(count):
        furnish(step, maps, plain, mirror, k, 0, ((k % 320) * 1.6, (k // 320) * 1.3, 0.0))


def building(step, rooms_x=20, rooms_y=12):
    maps, plain, mirror = furniture_maps(step, 8)
    k = 0
    for s in range(len(step.storeys)):
        def slab(name, pts_tris):
            step.triangles += len(pts_tris[1])
            step.product("IFCWALL" if name == "wall" else "IFCSLAB", name, s, [step.faces(*pts_tris)])

        slab("slab", box(0, 0, -0.25, rooms_x * 5.0, rooms_y * 4.0, 0))
        for j in range(rooms_y + 1):
            for i in range(rooms_x):
                slab("wall", box(i * 5.0, j * 4.0 - 0.1, 0, (i + 1) * 5.0, j * 4.0 + 0.1, 3.2))
        for i in range(rooms_x + 1):
            for j in range(rooms_y):
                slab("wall", box(i * 5.0 - 0.1, j * 4.0 + 0.1, 0, i * 5.0 + 0.1, j * 4.0 + 3.9, 3.2))
        for i in range(rooms_x):
            for j in range(rooms_y):
                for n in range(3):
                    furnish(step, maps, plain, mirror, k, s, (i * 5.0 + 0.6 + n * 1.4, j * 4.0 + 1.2, 0.0))
                    k += 1


def placed_box(step, width, depth, height):
    """An extruded rectangle with its corner at the local origin."""
    at = step.add(f"IFCCARTESIANPOINT(({num(width / 2)},{num(depth / 2)}))")
    pl = step.add(f"IFCAXIS2PLACEMENT2D(#{at},$)")
    profile = step.add(f"IFCRECTANGLEPROFILEDEF(.AREA.,$,#{pl},{num(width)},{num(depth)})")
    up = step.direction((0.0, 0.0, 1.0))
    return step.add(f"IFCEXTRUDEDAREASOLID(#{profile},#{step.axis()},#{up},{num(height)})")


def brep(step, points, tris):
    """A faceted boundary representation: one loop and one face per triangle."""
    ids = [step.point(p) for p in points]
    faces = []
    for a, b, c in tris:
        loop = step.add(f"IFCPOLYLOOP((#{ids[a]},#{ids[b]},#{ids[c]}))")
        bound = step.add(f"IFCFACEOUTERBOUND(#{loop},.T.)")
        faces.append(f"#{step.add(f'IFCFACE((#{bound}))')}")
    shell = step.add(f"IFCCLOSEDSHELL(({','.join(faces)}))")
    return step.add(f"IFCFACETEDBREP(#{shell})")


def properties(step, element, k):
    values = []
    for name, value in (("Reference", f"IFCIDENTIFIER('R{k % 97}')"), ("Phase", "IFCLABEL('New')"),
                        ("LoadBearing", "IFCBOOLEAN(.F.)"), ("Length", f"IFCLENGTHMEASURE({num(1 + k % 13)})"),
                        ("Note", f"IFCTEXT('item {k} of the set')"), ("Count", f"IFCINTEGER({k % 7})")):
        values.append(f"#{step.add(f'IFCPROPERTYSINGLEVALUE({chr(39)}{name}{chr(39)},$,{value},$)')}")
    pset = step.add(f"IFCPROPERTYSET({step.gid()},$,'Pset_Data',$,({','.join(values)}))")
    step.add(f"IFCRELDEFINESBYPROPERTIES({step.gid()},$,$,$,(#{element}),#{pset})")


def mixed(step, target):
    """Bays of a building until the file has `target` bytes: a wall with a window in an opening,
    a faceted part, a piece of furniture from a shared body, a pipe, now and then a floor; every
    element has its own properties. Faceted parts carry most of the bytes, as in exported files."""
    maps, plain, mirror = furniture_maps(step, 40)
    k = 0
    walls = []
    while step.bytes < target:
        s = k % len(step.storeys)
        i = k // len(step.storeys)
        x, y = (i % 40) * 6.0, (i // 40) * 5.0
        # one bay long, so the walls of a row meet end to end
        wall = step.product("IFCWALL", f"wall {k}", s, [placed_box(step, 6.0, 0.2, 3.2)], kind="SweptSolid",
                            at=(x, y, 0.0), axis=((0.0, 0.1), (6.0, 0.1)))
        walls.append(wall)
        properties(step, wall, k)
        wall_place = step.storeys[s][1]
        hole = placed_box(step, 1.2, 0.2, 1.4)
        rep = step.add(f"IFCSHAPEREPRESENTATION(#{step.context},'Body','SweptSolid',(#{hole}))")
        shape = step.add(f"IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))")
        pl = step.place((x + 1.0, y, 0.9), rel=wall_place)
        opening = step.add(f"IFCOPENINGELEMENT({step.gid()},$,'o {k}',$,$,#{pl},#{shape},$,.OPENING.)")
        step.add(f"IFCRELVOIDSELEMENT({step.gid()},$,$,$,#{wall},#{opening})")
        window = step.product("IFCWINDOW", f"window {k}", s, [placed_box(step, 1.2, 0.08, 1.4)], kind="SweptSolid",
                              at=(x + 1.0, y + 0.06, 0.9), tail="$,1.4,1.2,$,$,$")
        step.add(f"IFCRELFILLSELEMENT({step.gid()},$,$,$,#{opening},#{window})")
        mesh = cylinder(0.1 + (k % 9) * 0.01 + k * 1e-7, 0.5 + (k % 5) * 0.1, sides=32)
        part = step.product("IFCBUILDINGELEMENTPROXY", f"part {k}", s, [brep(step, *mesh)], kind="Brep",
                            at=(x + 1.0, y + 2.0, 0.0), tail="$,$")
        properties(step, part, k + 1)
        furnish(step, maps, plain, mirror, k, s, (x + 3.0, y + 1.5, 0.0))
        pipe = cylinder(0.02 + (k % 4) * 0.02 + k * 1e-7, 3.0 + (k % 100) * 1e-3, sides=16)
        run = step.product("IFCPIPESEGMENT", f"pipe {k}", s, [step.faces(*pipe)], at=(x, y + 3.0, 2.7))
        properties(step, run, k + 2)
        step.triangles += len(mesh[1]) + len(pipe[1])
        if k % 20 == 0:
            floor = step.product("IFCSLAB", f"floor {k}", s, [placed_box(step, 6.0, 5.0, 0.25)], kind="SweptSolid",
                                 at=(x, y, -0.25), tail="$,.FLOOR.")
            properties(step, floor, k)
        k += 1
    material = step.add("IFCMATERIAL('Block',$,$)")
    layer = step.add(f"IFCMATERIALLAYER(#{material},0.2,$,$,$,$,$)")
    layers = step.add(f"IFCMATERIALLAYERSET((#{layer}),'W200',$)")
    usage = step.add(f"IFCMATERIALLAYERSETUSAGE(#{layers},.AXIS2.,.POSITIVE.,-0.1,$)")
    refs = ",".join(f"#{w}" for w in walls)
    step.add(f"IFCRELASSOCIATESMATERIAL({step.gid()},$,$,$,({refs}),#{usage})")


# name -> (storeys, site origin, builder)
CASES = {
    "services-1m": (1, (0.0, 0.0, 0.0), lambda s: services(s, 1_000_000)),
    "services-10m": (1, (0.0, 0.0, 0.0), lambda s: services(s, 10_000_000)),
    "furniture-100k": (1, (0.0, 0.0, 0.0), lambda s: furniture(s, 100_000)),
    "building": (6, (0.0, 0.0, 0.0), building),
    "building-5000km": (6, FAR, building),
    "mixed-200m": (8, (0.0, 0.0, 0.0), lambda s: mixed(s, 200_000_000)),
    "mixed-20m": (8, (0.0, 0.0, 0.0), lambda s: mixed(s, 20_000_000)),
}


def write(case, path):
    """Writes `case` to `path`; returns {"triangles", "products"} of what was written."""
    storeys, at, make = CASES[case]
    with open(path, "w", encoding="ascii", newline="\n") as f:
        step = Step(f, at, storeys)
        make(step)
        step.finish()
    return {"triangles": step.triangles, "products": step.products}


def main(argv):
    if len(argv) != 2 or argv[0] not in CASES:
        print(__doc__)
        return 2
    print(write(*argv))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
