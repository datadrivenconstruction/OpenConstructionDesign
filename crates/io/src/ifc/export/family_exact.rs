// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family bodies with an exact form: IfcExtrudedAreaSolid and IfcRevolvedAreaSolid (outlines
//! with holes as IfcArbitraryProfileDefWithVoids, circles as IfcCircleProfileDef),
//! IfcSweptDiskSolid and IfcFixedReferenceSweptAreaSolid along smooth paths. Bodies without
//! one join them as an IfcFacetedBrep: IFC4 allows mixed items only as "SolidModel", and a
//! triangulated face set is no solid model.

use ddc_geom::component::{Exact, Frame, Outline};
use ddc_geom::mesh::Mesh;
use ddc_geom::{V2, V3};
use std::collections::HashMap;

use super::{list, r, real, reals, s, solids, text, Ctx, Geo, NONE};

fn ring(c: &mut Ctx, pts: &[V2]) -> u32 {
    let mut ids: Vec<u32> = pts.iter().map(|q| c.point2(q.x, q.y)).collect();
    ids.push(ids[0]);
    c.s.add("IFCPOLYLINE", &[list(&ids)])
}

fn profile(c: &mut Ctx, o: &Outline) -> u32 {
    if let (Some((m, rad)), true) = (o.circle, o.holes.is_empty()) {
        let p = c.point2(m.x, m.y);
        let at = c.s.add("IFCAXIS2PLACEMENT2D", &[r(p), s(NONE)]);
        return c.s.add("IFCCIRCLEPROFILEDEF", &[s(".AREA."), s(NONE), r(at), real(rad)]);
    }
    let outer = ring(c, &o.outer);
    if o.holes.is_empty() {
        return c.s.add("IFCARBITRARYCLOSEDPROFILEDEF", &[s(".AREA."), s(NONE), r(outer)]);
    }
    let holes: Vec<u32> = o.holes.iter().map(|h| ring(c, h)).collect();
    c.s.add("IFCARBITRARYPROFILEDEFWITHVOIDS", &[s(".AREA."), s(NONE), r(outer), list(&holes)])
}

fn place(c: &mut Ctx, f: &Frame) -> u32 {
    let p = c.point3(f.o.x, f.o.y, f.o.z);
    let z = solids::dir(c, f.z);
    let x = solids::dir(c, f.x);
    c.s.add("IFCAXIS2PLACEMENT3D", &[r(p), r(z), r(x)])
}

fn polyline3(c: &mut Ctx, pts: &[V3]) -> u32 {
    let ids: Vec<u32> = pts.iter().map(|p| c.point3(p.x, p.y, p.z)).collect();
    c.s.add("IFCPOLYLINE", &[list(&ids)])
}

/// Closed faceted brep of the triangles of `mesh` that belong to the parts `rest`.
fn brep(c: &mut Ctx, mesh: &Mesh, rest: &[u32]) -> Option<u32> {
    let mut pts: HashMap<u32, u32> = HashMap::new();
    let mut faces = vec![];
    for (t, f) in mesh.triangles.iter().zip(&mesh.face_of) {
        if !rest.contains(f) {
            continue;
        }
        let ids: Vec<u32> = t
            .iter()
            .map(|&i| {
                *pts.entry(i).or_insert_with(|| {
                    let p = mesh.positions[i as usize];
                    c.point3(p.x, p.y, p.z)
                })
            })
            .collect();
        let lp = c.s.add("IFCPOLYLOOP", &[list(&ids)]);
        let b = c.s.add("IFCFACEOUTERBOUND", &[r(lp), s(".T.")]);
        faces.push(c.s.add("IFCFACE", &[list(&[b])]));
    }
    if faces.is_empty() {
        return None;
    }
    let sh = c.s.add("IFCCLOSEDSHELL", &[list(&faces)]);
    Some(c.s.add("IFCFACETEDBREP", &[r(sh)]))
}

/// Body representation of exact forms, the parts `rest` from `mesh`, or None when this
/// export takes no exact geometry.
pub(super) fn body(c: &mut Ctx, g: &Geo, ex: &[Exact], mesh: &Mesh, rest: &[u32]) -> Option<u32> {
    // IFC2X3 and an export with exact geometry off take triangles
    if ex.is_empty() || solids::sweep::tess_only() {
        return None;
    }
    let mut items = vec![];
    let mut advanced = false;
    for e in ex {
        let item = match e {
            Exact::Extrusion { outline, at, depth } => {
                let p = profile(c, outline);
                let pos = place(c, at);
                let d = c.s.add("IFCDIRECTION", &[reals(&[0.0, 0.0, 1.0])]);
                c.s.add("IFCEXTRUDEDAREASOLID", &[r(p), r(pos), r(d), real(*depth)])
            }
            Exact::Revolution { outline, at, angle, axis } => {
                let p = profile(c, outline);
                let pos = place(c, at);
                let o = c.point3(0.0, 0.0, 0.0);
                let d = c.s.add("IFCDIRECTION", &[reals(&[axis.x, axis.y, 0.0])]);
                let ax = c.s.add("IFCAXIS1PLACEMENT", &[r(o), r(d)]);
                c.s.add("IFCREVOLVEDAREASOLID", &[r(p), r(pos), r(ax), real(*angle)])
            }
            Exact::Disk { path, radius, inner } => {
                advanced = true;
                let d = polyline3(c, path);
                let ri = if *inner > 0.0 { real(*inner) } else { s(NONE) };
                c.s.add("IFCSWEPTDISKSOLID", &[r(d), real(*radius), ri, s(NONE), s(NONE)])
            }
            Exact::Sweep { outline, path, reference } => {
                advanced = true;
                let p = profile(c, outline);
                let o = c.point3(0.0, 0.0, 0.0);
                let pos = c.axis3(o, None);
                let d = polyline3(c, path);
                let rf = solids::dir(c, *reference);
                c.s.add(
                    "IFCFIXEDREFERENCESWEPTAREASOLID",
                    &[r(p), r(pos), r(d), s(NONE), s(NONE), r(rf)],
                )
            }
        };
        items.push(item);
    }
    // parts without triangles (a bare plant organ) leave nothing to add
    let rest = if rest.is_empty() { None } else { brep(c, mesh, rest) };
    let mixed = rest.is_some();
    items.extend(rest);
    let kind = if mixed {
        "SolidModel"
    } else if advanced {
        "AdvancedSweptSolid"
    } else {
        "SweptSolid"
    };
    Some(c.s.add("IFCSHAPEREPRESENTATION", &[r(g.body_ctx), text("Body"), text(kind), list(&items)]))
}
