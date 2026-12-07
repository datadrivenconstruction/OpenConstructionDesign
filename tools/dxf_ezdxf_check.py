# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Opens the DXF files of crates/io/tests/dxf_samples.rs with ezdxf, an independent parser, and
checks what a CAD user sees: layers with lineweights, hatches, dimensions with their pictures,
blocks and INSERTs, and text in Arabic and Japanese. Usage: dxf_ezdxf_check.py <dir>"""
import sys
from pathlib import Path

import ezdxf
from ezdxf import bbox, recover

fails = []


def check(cond, msg):
    if not cond:
        fails.append(msg)
        print("FAIL", msg)


def load(p):
    doc = ezdxf.readfile(p)
    aud = doc.audit()
    check(not aud.errors, f"{p.name}: audit errors {[e.message for e in aud.errors][:3]}")
    _, rec_auditor = recover.readfile(str(p))
    check(not rec_auditor.errors, f"{p.name}: recover errors {[e.message for e in rec_auditor.errors][:3]}")
    check(doc.header["$INSUNITS"] == 4, f"{p.name}: INSUNITS {doc.header['$INSUNITS']}")
    check(doc.header.get("$LWDISPLAY", 0) == 1, f"{p.name}: lineweights are not shown")
    ext = bbox.extents(doc.modelspace())
    check(ext.has_data and all(abs(v) < 1e9 for v in ext.extmax), f"{p.name}: extents {ext}")
    # ezdxf adds Defpoints on load when the file has none
    for lay in (x for x in doc.layers if x.dxf.name != "Defpoints"):
        check(lay.dxf.lineweight >= 0, f"{p.name}: layer {lay.dxf.name} has no pen ({lay.dxf.lineweight})")
    return doc


def kinds(doc):
    out = {}
    for e in doc.modelspace():
        out[e.dxftype()] = out.get(e.dxftype(), 0) + 1
    return out


def render(doc, name):
    """Every entity must be drawable: draw the file with ezdxf's own renderer to SVG."""
    try:
        from ezdxf.addons.drawing import Frontend, RenderContext, layout, svg
    except ImportError:
        print("skip render", name)
        return
    ctx = RenderContext(doc)
    backend = svg.SVGBackend()
    Frontend(ctx, backend).draw_layout(doc.modelspace())
    page = layout.Page(0, 0, layout.Units.mm)
    text = backend.get_string(page)
    check(text.lstrip().startswith("<svg") or "<svg" in text[:400], f"{name}: render gave no svg")
    check(len(text) > 2000, f"{name}: render is nearly empty ({len(text)} bytes)")


def main(d):
    d = Path(d)
    plan = load(d / "plan.dxf")
    k = kinds(plan)
    print("plan", k)
    check(k.get("LINE", 0) > 100, "plan: no cut lines")
    check(k.get("HATCH", 0) >= 4, "plan: no hatches")
    check(k.get("DIMENSION", 0) == 8, f"plan: {k.get('DIMENSION', 0)} dimensions")
    check(k.get("INSERT", 0) == 22, f"plan: {k.get('INSERT', 0)} inserts")
    faces = k.get("3DFACE", 0) + sum(len(b.query("3DFACE")) for b in plan.blocks)
    check(faces > 0, "plan: no 3D faces in the model or its blocks")
    for h in plan.modelspace().query("HATCH"):
        check(h.dxf.pattern_name == "ANSI31" and not h.dxf.solid_fill, "plan: hatch is not ANSI31")
        check(len(h.paths) >= 1, "plan: hatch without a boundary")
    for dim in plan.modelspace().query("DIMENSION"):
        check(dim.dxf.geometry in plan.blocks, f"plan: dimension block {dim.dxf.geometry} missing")
        check(dim.dxf.dimtype & 7 == 0 and dim.dxf.actual_measurement > 0, "plan: not a linear dimension")
    for ins in plan.modelspace().query("INSERT"):
        blk = plan.blocks.get(ins.dxf.name)
        check(blk is not None and len(blk.query("3DFACE")) > 0, f"plan: insert of {ins.dxf.name} has no faces")
    check(any(e.dxf.layer == "VIEW-TITLES" and e.dxf.text.startswith("Plan Level 1") for e in plan.modelspace().query("TEXT")),
          "plan: no title of Level 1")
    for lay in plan.layers:
        if lay.dxf.name.startswith("HATCH-") or lay.dxf.name in ("Walls", "Slabs", "Columns"):
            check(lay.dxf.lineweight in (13, 50), f"plan: layer {lay.dxf.name} pen {lay.dxf.lineweight}")
    render(plan, "plan.dxf")

    sheet = load(d / "sheet.dxf")
    k = kinds(sheet)
    print("sheet", k)
    # dxf_samples.rs: two frames, one open two-point line, one text; the zero-length line is dropped
    check(k.get("LWPOLYLINE", 0) == 2 and k.get("LINE", 0) == 1 and k.get("TEXT", 0) == 1, f"sheet: {k}")
    check(k.get("HATCH") == 1, "sheet: fill is not one hatch")
    h = sheet.modelspace().query("HATCH").first
    check(h.dxf.solid_fill == 1 and len(h.paths) == 2, "sheet: solid hatch with a hole expected")
    pens = sorted({e.dxf.lineweight for e in sheet.modelspace().query("LWPOLYLINE")})
    check(pens == [50, 70], f"sheet: pens {pens}")
    check(sheet.layers.get("Hidden").is_off(), "sheet: hidden layer is on")
    render(sheet, "sheet.dxf")

    mi = load(d / "model_i18n.dxf")
    names = {l.dxf.name for l in mi.layers}
    for want in ("جدران", "3D-スラブ", "HATCH-جدران"):
        check(want in names, f"model_i18n: layer {want} missing in {sorted(names)}")
    titles = {e.dxf.text for e in mi.modelspace().query("TEXT")}
    check("Plan الطابق الأول" in titles and "Plan 1階" in titles, f"model_i18n: titles {titles}")
    styles = {e.dxf.text: e.dxf.style for e in mi.modelspace().query("TEXT")}
    check(styles.get("Plan 1階") == "DDC-CJK" and styles.get("Plan الطابق الأول") == "DDC-RTL", f"model_i18n: styles {styles}")
    for s in ("DDC", "DDC-RTL", "DDC-CJK"):
        check(s in mi.styles, f"model_i18n: style {s} missing")
    render(mi, "model_i18n.dxf")

    si = load(d / "sheet_i18n.dxf")
    texts = {e.dxf.text for e in si.modelspace().query("TEXT")}
    for want in ("الطابق الأول", "1階 平面図", "المساحة 42 م²", "面積 42 ㎡"):
        check(want in texts, f"sheet_i18n: text {want!r} missing in {sorted(texts)}")
    check("ملاحظات" in {l.dxf.name for l in si.layers} and "寸法" in {l.dxf.name for l in si.layers}, "sheet_i18n: layer names")
    render(si, "sheet_i18n.dxf")

    if fails:
        print(len(fails), "problem(s)")
        sys.exit(1)
    print("ezdxf: all files open and match")


def generic(files):
    """Files written by the `ddc` binary: they must open, audit clean, draw, and hold geometry."""
    for f in files:
        p = Path(f)
        doc = load(p)
        k = kinds(doc)
        print(p.name, k)
        check(sum(k.values()) > 10, f"{p.name}: nearly empty {k}")
        render(doc, p.name)
    if fails:
        print(len(fails), "problem(s)")
        sys.exit(1)
    print("ezdxf: all files open")


if __name__ == "__main__":
    if len(sys.argv) > 2 and sys.argv[1] == "--files":
        generic(sys.argv[2:])
    else:
        main(sys.argv[1] if len(sys.argv) > 1 else ".")
