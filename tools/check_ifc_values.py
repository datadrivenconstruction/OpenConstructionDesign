# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Value checks on exported IFC files (IFC4 and IFC4x3) with ifcopenshell.

Every element of the classes below must carry the quantities and properties a downstream tool
reads, with real numbers and the right measure types. Usage: check_ifc_values.py FILE...
"""
import sys

import ifcopenshell
import ifcopenshell.geom
import ifcopenshell.util.element as el_util
import ifcopenshell.util.shape as shape_util
import ifcopenshell.util.unit as unit_util

# class -> (property or quantity set, [names that must be positive numbers])
REQUIRED = {
    "IfcRoof": ("Qto_RoofBaseQuantities", ["GrossArea", "ProjectedArea"]),
    "IfcCovering": ("Qto_CoveringBaseQuantities", ["GrossArea"]),
    "IfcStairFlight": ("Qto_StairFlightBaseQuantities", ["GrossVolume"]),
    "IfcRampFlight": ("Qto_RampFlightBaseQuantities", ["GrossVolume"]),
    "IfcPipeSegment": ("Qto_PipeSegmentBaseQuantities", ["Length", "GrossCrossSectionArea"]),
    "IfcDuctSegment": ("Qto_DuctSegmentBaseQuantities", ["Length", "GrossCrossSectionArea"]),
}
PIPE_PSET = ("Pset_PipeSegmentTypeCommon", ["NominalDiameter", "InnerDiameter", "OuterDiameter"])
MEP_BODIES = ["IfcPipeSegment", "IfcDuctSegment", "IfcPipeFitting", "IfcDuctFitting"]


def positive(sets, set_name, names):
    got = sets.get(set_name)
    if got is None:
        return [f"{set_name} missing"]
    bad = []
    for n in names:
        v = got.get(n)
        if not isinstance(v, (int, float)) or isinstance(v, bool) or not v > 0:
            bad.append(f"{set_name}.{n} = {v!r}")
    return bad


def cut_hosts(f):
    """Elements an opening of ours cuts for a joined column or void form."""
    rels = f.by_type("IfcRelVoidsElement")
    hosts = {r.RelatingBuildingElement.id() for r in rels if str(r.RelatedOpeningElement.Tag).startswith("DDC_CUT|")}
    return [f.by_id(i) for i in sorted(hosts)]


def cut_volumes(f):
    """The body with its openings taken out, built by ifcopenshell, against the NetVolume written."""
    scale = unit_util.calculate_unit_scale(f, "VOLUMEUNIT")
    for e in cut_hosts(f):
        if e.IsDecomposedBy:
            continue
        net = [s["NetVolume"] for s in el_util.get_psets(e, qtos_only=True).values() if "NetVolume" in s]
        # its geometry is empty once the shape itself is released
        shape = ifcopenshell.geom.create_shape(ifcopenshell.geom.settings(), e)
        body = shape_util.get_volume(shape.geometry)
        if not net:
            yield f"{e.is_a()} #{e.id()} {e.Name}: cut element without NetVolume"
        elif abs(net[0] * scale - body) > 1e-3 * body:
            yield f"{e.is_a()} #{e.id()} {e.Name}: NetVolume {net[0] * scale:.5f}, body {body:.5f}"


def check(path):
    f = ifcopenshell.open(path)
    problems = []
    for cls, (set_name, names) in REQUIRED.items():
        for e in f.by_type(cls):
            sets = el_util.get_psets(e)
            # roofs from freeform surfaces and covering components are not authored roofs/ceilings
            if cls == "IfcRoof" and "DDC_Roof" not in sets:
                continue
            if cls == "IfcCovering" and not str(e.Name).startswith("Ceiling"):
                continue
            for p in positive(sets, set_name, names):
                problems.append(f"{cls} #{e.id()} {e.Name}: {p}")
    for e in f.by_type("IfcPipeSegment"):
        for p in positive(el_util.get_psets(e), *PIPE_PSET):
            problems.append(f"IfcPipeSegment #{e.id()} {e.Name}: {p}")
    for cls in MEP_BODIES:
        for e in f.by_type(cls):
            if e.Representation is None or el_util.get_material(e) is not None:
                continue
            items = [i for r in e.Representation.Representations if r.RepresentationIdentifier == "Body" for i in r.Items]
            if items and not all(i.StyledByItem for i in items):
                problems.append(f"{cls} #{e.id()} {e.Name}: body without a display style")
    problems.extend(cut_volumes(f))
    for s in f.by_type("IfcSlab"):
        if s.PredefinedType is None:
            problems.append(f"IfcSlab #{s.id()}: no PredefinedType")
    return problems


def main(paths):
    bad = 0
    for p in paths:
        problems = check(p)
        for line in problems:
            print(f"{p}: {line}")
        bad += len(problems)
    print(f"{len(paths)} files, {bad} problems")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
