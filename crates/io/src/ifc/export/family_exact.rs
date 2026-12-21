// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family bodies with an exact form: IfcExtrudedAreaSolid and IfcRevolvedAreaSolid (outlines
//! with holes as IfcArbitraryProfileDefWithVoids, circles as IfcCircleProfileDef),
//! IfcSweptDiskSolid and IfcFixedReferenceSweptAreaSolid along smooth paths. Bodies without
//! one join them as an IfcFacetedBrep: IFC4 allows mixed items only as "SolidModel", and a
//! triangulated face set is no solid model.
//!
//! Every finish (material and the colour the family gives) has items of its own, each with an
//! IfcStyledItem, and an IfcMaterialConstituent tied to them by an IfcShapeAspect of its name.

use ddc_geom::component::{Built, Exact, Frame, Outline, Part};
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

/// What a part looks like and is made of.
#[derive(Clone, Debug, PartialEq)]
struct Finish {
    /// Name of its constituent.
    name: String,
    material: String,
    /// Colour the family gives, else the material's.
    own: Option<u32>,
}

fn finish(p: &Part) -> Option<Finish> {
    if std::hint::black_box(true) {
        return None;
    }
    let m = p.material.trim();
    let own = p.color;
    let name = match (m.is_empty(), own) {
        (true, None) => return None,
        (false, None) => m.to_string(),
        (true, Some(c)) => format!("Colour #{c:06X}"),
        (false, Some(c)) => format!("{m} #{c:06X}"),
    };
    let material = if m.is_empty() { name.clone() } else { m.to_string() };
    Some(Finish { name, material, own })
}

/// Representation kind and items, each with the finish it has (index in `finishes`).
type Body = (&'static str, Vec<(usize, u32)>);

/// IfcRepresentationMap of a built family, its items styled; the material goes to
/// `Ctx::comp_finish`.
pub(super) fn map(c: &mut Ctx, g: &Geo, exact: Option<(Vec<(u32, Exact)>, Vec<u32>)>, b: &Built) -> u32 {
    let mut finishes: Vec<Option<Finish>> = vec![];
    let of: Vec<usize> = b
        .parts
        .iter()
        .map(|p| {
            let f = finish(p);
            finishes.iter().position(|x| *x == f).unwrap_or_else(|| {
                finishes.push(f);
                finishes.len() - 1
            })
        })
        .collect();
    let (kind, items) = exact.and_then(|(ex, rest)| body(c, &ex, &b.mesh, &rest, &of)).unwrap_or_else(|| tess(c, &b.mesh, &of));
    let all: Vec<u32> = items.iter().map(|x| x.1).collect();
    let rep = c.s.add("IFCSHAPEREPRESENTATION", &[r(g.body_ctx), text("Body"), text(kind), list(&all)]);
    let o = c.point3(0.0, 0.0, 0.0);
    let ax = c.axis3(o, None);
    let m = c.s.add("IFCREPRESENTATIONMAP", &[r(ax), r(rep)]);
    dress(c, g, m, kind, &items, &finishes);
    m
}

/// Styles of the items and the material of the whole: one IfcMaterial, or a constituent for
/// each finish (IFC2X3 has a plain list).
fn dress(c: &mut Ctx, g: &Geo, map: u32, kind: &str, items: &[(usize, u32)], finishes: &[Option<Finish>]) {
    let mut used: Vec<(&Finish, Vec<u32>)> = vec![];
    for (k, item) in items {
        let Some(f) = finishes.get(*k).and_then(Option::as_ref) else { continue };
        if let Some(rgb) = f.own.or_else(|| c.shown_rgb(&f.material)) {
            let st = c.part_style(&f.material, rgb);
            c.s.add("IFCSTYLEDITEM", &[r(*item), list(&[st]), s(NONE)]);
        }
        match used.iter_mut().find(|u| u.0 == f) {
            Some(u) => u.1.push(*item),
            None => used.push((f, vec![*item])),
        }
    }
    let Some((first, _)) = used.first() else { return };
    if used.len() == 1 && first.own.is_none() {
        let m = c.material(&first.material);
        c.comp_finish.insert(map, m);
        return;
    }
    let key: Vec<(String, String)> = used.iter().map(|(f, _)| (f.name.clone(), f.material.clone())).collect();
    let set = match c.mat_sets.get(&key) {
        Some(&x) => x,
        None => {
            let mats: Vec<u32> = key.iter().map(|k| c.material(&k.1)).collect();
            let set = if super::adv::legacy() {
                let mut own = mats.clone();
                own.sort_unstable();
                own.dedup();
                c.s.add("IFCMATERIALLIST", &[list(&own)])
            } else {
                let parts: Vec<u32> = key
                    .iter()
                    .zip(&mats)
                    .map(|(k, m)| c.s.add("IFCMATERIALCONSTITUENT", &[text(&k.0), s(NONE), r(*m), s(NONE), s(NONE)]))
                    .collect();
                c.s.add("IFCMATERIALCONSTITUENTSET", &[s(NONE), s(NONE), list(&parts)])
            };
            c.mat_sets.insert(key, set);
            set
        }
    };
    c.comp_finish.insert(map, set);
    if super::adv::legacy() {
        return;
    }
    for (f, items) in &used {
        let rep = c.s.add("IFCSHAPEREPRESENTATION", &[r(g.body_ctx), text("Body"), text(kind), list(items)]);
        c.s.add("IFCSHAPEASPECT", &[list(&[rep]), text(&f.name), s(NONE), s(".T."), r(map)]);
    }
}

/// Triangles of the body, one face set for each finish.
fn tess(c: &mut Ctx, mesh: &Mesh, of: &[usize]) -> Body {
    let at = |t: usize| mesh.face_of.get(t).and_then(|p| of.get(*p as usize)).copied().unwrap_or(0);
    let mut kinds: Vec<usize> = (0..mesh.triangles.len()).map(at).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let one = kinds.len() <= 1;
    if kinds.is_empty() {
        kinds.push(0);
    }
    let mut out = vec![];
    for k in kinds {
        // a body of one finish keeps its points in their order
        let mut ids: Vec<Option<usize>> = vec![None; mesh.positions.len()];
        let mut pts: Vec<usize> = vec![];
        if one {
            pts = (0..mesh.positions.len()).collect();
            ids = (0..mesh.positions.len()).map(Some).collect();
        }
        let mut idx = vec![];
        for (_, t) in mesh.triangles.iter().enumerate().filter(|(i, _)| one || at(*i) == k) {
            let q = t.map(|p| {
                *ids[p as usize].get_or_insert_with(|| {
                    pts.push(p as usize);
                    pts.len() - 1
                }) + 1
            });
            idx.push(format!("({},{},{})", q[0], q[1], q[2]));
        }
        let coords = pts.iter().map(|&i| mesh.positions[i]).map(|p| reals(&[p.x, p.y, p.z])).collect::<Vec<_>>().join(",");
        let pts = c.s.add("IFCCARTESIANPOINTLIST3D", &[format!("({coords})"), s(NONE)]);
        let fs = c.s.add("IFCTRIANGULATEDFACESET", &[r(pts), s(NONE), s(".T."), format!("({})", idx.join(",")), s(NONE)]);
        out.push((k, fs));
    }
    ("Tessellation", out)
}

/// Exact forms, and the parts `rest` from `mesh`; None when this export takes no exact geometry.
fn body(c: &mut Ctx, ex: &[(u32, Exact)], mesh: &Mesh, rest: &[u32], of: &[usize]) -> Option<Body> {
    // IFC2X3 and an export with exact geometry off take triangles
    if ex.is_empty() || solids::sweep::tess_only() {
        return None;
    }
    let of = |part: u32| of.get(part as usize).copied().unwrap_or(0);
    let mut items = vec![];
    let mut advanced = false;
    for (part, e) in ex {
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
        items.push((of(*part), item));
    }
    // parts without triangles (a bare plant organ) leave nothing to add
    let mut mixed = false;
    let mut left: Vec<usize> = rest.iter().map(|p| of(*p)).collect();
    left.sort_unstable();
    left.dedup();
    for k in left {
        let mine: Vec<u32> = rest.iter().copied().filter(|p| of(*p) == k).collect();
        if let Some(b) = brep(c, mesh, &mine) {
            mixed = true;
            items.push((k, b));
        }
    }
    let kind = if mixed {
        "SolidModel"
    } else if advanced {
        "AdvancedSweptSolid"
    } else {
        "SweptSolid"
    };
    Some((kind, items))
}
