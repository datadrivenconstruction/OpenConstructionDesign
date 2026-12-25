# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""opens(path) -> text when the exported file opens, raises when it does not."""
import io, json, re, struct, zipfile
import xml.etree.ElementTree as ET
from pathlib import Path


def opens(path):
    f = Path(path); b = f.read_bytes(); n = f.name
    if n.endswith(".ifc"):
        import ifcopenshell
        m = ifcopenshell.open(str(f))
        w = m.by_type("IfcWall")
        assert w, "no wall"
        assert all(x.Representation for x in w), "wall without geometry"
        return f"{m.schema}, walls {len(w)}"
    if n.endswith(".glb"):
        assert b[:4] == b"glTF" and struct.unpack("<I", b[8:12])[0] == len(b)
        ln = struct.unpack("<I", b[12:16])[0]
        j = json.loads(b[20:20 + ln])
        assert j["meshes"] and j["buffers"]
        return f"meshes {len(j['meshes'])}, accessors {len(j['accessors'])}"
    if n.endswith(".stl"):
        t = struct.unpack("<I", b[80:84])[0]
        assert t > 0 and len(b) == 84 + 50 * t
        return f"binary, {t} triangles"
    if n.endswith(".obj.zip"):
        z = zipfile.ZipFile(io.BytesIO(b)); assert z.testzip() is None
        names = z.namelist()
        o = [x for x in names if x.endswith(".obj")][0]
        v, fc = 0, 0
        for l in z.read(o).decode().splitlines():
            v += l.startswith("v "); fc += l.startswith("f ")
        assert v and fc and any(x.endswith(".mtl") for x in names)
        return f"{names}, vertices {v}, faces {fc}"
    if n.endswith(".step"):
        t = b.decode("ascii", "replace"); ids = set(re.findall(r"^#(\d+)\s*=", t, re.M))
        assert t.rstrip().endswith("END-ISO-10303-21;")
        bad = [r for r in set(re.findall(r"#(\d+)", t)) if r not in ids]
        assert not bad, f"unresolved {bad[:3]}"
        s = len(re.findall(r"MANIFOLD_SOLID_BREP|BREP_WITH_VOIDS|FACETED_BREP", t))
        assert s, "no solid"
        return f"{len(ids)} entities, all references resolve, solids {s}"
    if n.endswith(".3mf"):
        z = zipfile.ZipFile(io.BytesIO(b)); assert z.testzip() is None
        ns = "{http://schemas.microsoft.com/3dmanufacturing/core/2015/02}"
        root = ET.fromstring(z.read("3D/3dmodel.model"))
        tri = len(list(root.iter(ns + "triangle")))
        assert tri and "[Content_Types].xml" in z.namelist()
        return f"{tri} triangles"
    raise ValueError("unknown " + n)
