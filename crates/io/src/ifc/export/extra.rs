// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Columns, beams, roofs, ceilings and imported meshes -> IfcColumn / IfcBeam / IfcRoof /
//! IfcCovering(.CEILING.) / IfcBuildingElementProxy. Members, roofs and meshes carry a
//! triangulated body; a ceiling is a plan profile swept down from its top face. The exact model
//! rows go to `DDC_Member` / `DDC_Roof` / `DDC_Mesh`, so a round trip is exact.

use std::collections::BTreeMap;

use ddc_geom::mesh::Mesh;
use ddc_model::{ImportedMesh, MemberShape, Model, RoofKind};

use super::mep::{body, pset};
use super::{db, profile_def, r, real, s, swept, text, Ctx, Geo, NONE};

/// Model-wide data read once for all levels.
pub(super) struct Extra {
    members: Vec<(&'static str, i64, i64, Mesh)>,
    meshes: Vec<ImportedMesh>,
    types: BTreeMap<i64, (String, MemberShape, String)>,
    levels: BTreeMap<i64, String>,
    first: Option<i64>,
}

pub(super) fn prepare(model: &Model) -> Result<Extra, String> {
    let e = |e: ddc_model::Error| e.to_string();
    let sql = model.sql();
    let levels: BTreeMap<i64, String> = {
        let mut st = sql
            .prepare("SELECT id, name FROM level ORDER BY id")
            .or_else(db)?;
        let rows = st
            .query_map([], |x| Ok((x.get(0)?, x.get(1)?)))
            .or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    Ok(Extra {
        members: model.member_meshes().map_err(e)?,
        meshes: model.imported_meshes(None).map_err(e)?,
        types: model
            .member_types()
            .map_err(e)?
            .into_iter()
            .map(|(id, n, sh, m)| (id, (n, sh, m)))
            .collect(),
        first: levels.keys().next().copied(),
        levels,
    })
}

fn num(v: f64) -> String {
    format!("{v:?}")
}

fn opt(v: Option<f64>) -> String {
    v.map_or("-".into(), num)
}

fn ftext(v: &str) -> String {
    format!("IFCTEXT({})", text(v))
}

/// IfcRoofTypeEnum of a roof from its slopes.
fn roof_predefined(kind: &RoofKind) -> &'static str {
    match kind {
        RoofKind::Footprint { slopes, mansard, .. } => {
            let sloped = slopes.iter().filter(|x| x.map_or(false, |d| d > 0.0)).count();
            if mansard.is_some() {
                ".MANSARD_ROOF."
            } else if sloped == 0 {
                ".FLAT_ROOF."
            } else if sloped == slopes.len() {
                ".HIP_ROOF."
            } else if sloped == 2 && slopes.len() == 4 {
                ".GABLE_ROOF."
            } else {
                ".NOTDEFINED."
            }
        }
        _ => ".NOTDEFINED.",
    }
}

/// Area of the upward-facing triangles (the weather surface of a roof) and of their plan
/// projection.
fn upper_areas(m: &Mesh) -> (f64, f64) {
    let (mut gross, mut plan) = (0.0, 0.0);
    for t in &m.triangles {
        let [a, b, c] = t.map(|i| m.positions[i as usize]);
        let n = (b - a).cross(c - a);
        if n.z > 0.0 {
            gross += n.len() * 0.5;
            plan += n.z * 0.5;
        }
    }
    (gross, plan)
}

/// Element with an optional triangulated body placed at the storey origin.
#[allow(clippy::too_many_arguments)]
fn element(
    c: &mut Ctx,
    g: &Geo,
    class: &str,
    kind: &str,
    id: i64,
    name: &str,
    object_type: Option<&str>,
    tag: Option<&str>,
    predefined: &str,
    mesh: Option<&Mesh>,
    elev: f64,
) -> u32 {
    let pds = mesh
        .filter(|m| !m.triangles.is_empty())
        .map(|m| body(c, g, m, elev));
    let o = c.point3(0.0, 0.0, 0.0);
    let ax = c.axis3(o, None);
    let pl = c.placement(Some(g.storey_pl), ax);
    c.rooted(
        class,
        kind,
        id,
        name,
        &[
            object_type.map_or(s(NONE), text),
            r(pl),
            pds.map_or(s(NONE), r),
            tag.map_or(s(NONE), text),
            s(predefined),
        ],
    )
}

/// Element classes a body-only element is written back as: the IFC4 attribute list ends with
/// Tag, PredefinedType (the IFC2X3 writer cuts or renames the ones that differ there).
const MESH_CLASSES: [&str; 16] = [
    "IFCSTAIR",
    "IFCRAILING",
    "IFCRAMP",
    "IFCROOF",
    "IFCSLAB",
    "IFCWALL",
    "IFCCOLUMN",
    "IFCBEAM",
    "IFCMEMBER",
    "IFCPLATE",
    "IFCCOVERING",
    "IFCFOOTING",
    "IFCCURTAINWALL",
    "IFCCHIMNEY",
    "IFCSHADINGDEVICE",
    "IFCBUILDINGELEMENTPROXY",
];

/// Any other concrete element class of the schema whose attribute list ends with Tag,
/// PredefinedType like [`MESH_CLASSES`]: an IFC4X3 track element stays one. The schema guard
/// of the writer gives a class a target schema lacks its nearest stand-in.
fn body_only_class(class: &str) -> bool {
    use crate::ifc::schema_graph::{attr_index, entity, is_a};
    use crate::ifc::schema_spec::{attrs, IfcSchema};
    // only classes of the attribute table: the guard can fit those to every schema
    let fitted = matches!(attrs(class, IfcSchema::Ifc4x3.column()), Some(Some(_)));
    fitted && entity(class).is_some_and(|e| {
        !e.r#abstract
            && is_a(class, "IfcElement")
            && !is_a(class, "IfcFeatureElement")
            && attr_index(class, "Tag") == Some(7)
            && attr_index(class, "PredefinedType") == Some(8)
            && e.attrs.split(';').count() == 9
    })
}

/// IFC class, predefined type, object type and Tag of a stored mesh: the class it was imported
/// from (`IFC.Class`), else the class of its category, else a proxy.
fn mesh_class(
    sql: &rusqlite::Connection,
    id: i64,
    category: &str,
) -> (String, String, Option<String>, Option<String>) {
    let prop = |key: &str| -> Option<String> {
        sql.query_row(
            "SELECT value FROM prop WHERE kind='mesh' AND ref=?1 AND key=?2",
            rusqlite::params![id, key],
            |r| r.get::<_, rusqlite::types::Value>(0),
        )
        .ok()
        .and_then(|v| match v {
            rusqlite::types::Value::Text(t) => Some(t),
            _ => None,
        })
    };
    let src = prop("IFC.Class").map(|c| {
        let c = c.to_ascii_uppercase();
        match c.strip_suffix("STANDARDCASE") {
            Some(b) => b.to_string(),
            None => c,
        }
    });
    let class = src
        .as_deref()
        .filter(|c| MESH_CLASSES.contains(c) || body_only_class(c))
        .map(str::to_string)
        .or_else(|| {
            MESH_CLASSES
                .iter()
                .find(|k| crate::ifc::import::category(k) == category)
                .map(|k| k.to_string())
        })
        .unwrap_or_else(|| "IFCBUILDINGELEMENTPROXY".into());
    let same = src.as_deref() == Some(class.as_str());
    let predefined = prop("IFC.PredefinedType")
        .filter(|p| {
            same && !p.is_empty() && p.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
        })
        .unwrap_or_else(|| "NOTDEFINED".into());
    let object_type = prop("IFC.ObjectType").filter(|t| same && !t.is_empty());
    // the source's Tag (a mark or an authoring id) belongs to the element, whatever its class
    let tag = prop("IFC.Tag").filter(|t| !t.is_empty());
    (class, format!(".{predefined}."), object_type, tag)
}

fn layer_usage(c: &mut Ctx, kind: &str, id: i64, ent: u32, set: u32) {
    let usage = c.s.add(
        "IFCMATERIALLAYERSETUSAGE",
        &[r(set), s(".AXIS3."), s(".NEGATIVE."), real(0.0), s(NONE)],
    );
    c.rel(
        "IFCRELASSOCIATESMATERIAL",
        kind,
        id,
        &[super::list(&[ent]), r(usage)],
    );
}

/// Columns, beams, roofs, ceilings and meshes of `level`.
#[allow(clippy::too_many_arguments)]
pub(super) fn all(
    c: &mut Ctx,
    model: &Model,
    x: &Extra,
    sets: &BTreeMap<i64, (u32, f64)>,
    level: i64,
    elev: f64,
    g: &Geo,
    out: &mut Vec<u32>,
) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let sql = model.sql();
    let mut kg_unit: Option<u32> = None;
    let mut density: BTreeMap<String, Option<f64>> = BTreeMap::new();
    for (kind, id, lv, mesh) in &x.members {
        if *lv != level {
            continue;
        }
        let (table, class, pre, mtype, mut fields, bearing) = if *kind == "column" {
            let sp = model.column(*id).map_err(e)?;
            let (tx, ty) = sp.top_at.unzip();
            let spec = [
                num(sp.at.0),
                num(sp.at.1),
                num(sp.base_offset),
                num(sp.top_offset),
                num(sp.rotation),
                (sp.structural as i64).to_string(),
                opt(tx),
                opt(ty),
            ]
            .join(" ");
            let top = sp
                .top_level
                .and_then(|t| x.levels.get(&t))
                .cloned()
                .unwrap_or_default();
            let storey = super::stairs::storey_guid(c, sp.top_level);
            (
                "col",
                "IFCCOLUMN",
                ".COLUMN.",
                sp.member_type,
                vec![("Spec", ftext(&spec)), ("TopLevel", ftext(&top)), ("TopStorey", ftext(&storey))],
                sp.structural,
            )
        } else {
            let sp = model.beam(*id).map_err(e)?;
            let spec = [
                sp.a.0,
                sp.a.1,
                sp.a.2,
                sp.b.0,
                sp.b.1,
                sp.b.2,
                sp.bulge,
                sp.yjust.to_i() as f64,
                sp.zjust.to_i() as f64,
                sp.rotation,
                sp.start_ext,
                sp.end_ext,
            ]
            .map(num)
            .join(" ");
            (
                "beam",
                "IFCBEAM",
                ".BEAM.",
                sp.member_type,
                vec![
                    ("Spec", ftext(&spec)),
                    ("JoinStart", ftext(sp.join_start.text())),
                    ("JoinEnd", ftext(sp.join_end.text())),
                ],
                true,
            )
        };
        let (tname, shape, mat) = x.types.get(&mtype).ok_or("member type missing")?;
        let ent = element(
            c,
            g,
            class,
            table,
            *id,
            tname,
            Some(tname),
            None,
            pre,
            Some(mesh),
            elev,
        );
        let mut all = vec![
            ("Kind", ftext(table)),
            ("Type", ftext(tname)),
            ("Shape", ftext(&shape.text())),
            ("Material", ftext(mat)),
        ];
        all.append(&mut fields);
        pset(c, &format!("{table}-pset"), *id, "DDC_Member", ent, all);
        let (common, qname) = if *kind == "column" {
            ("Pset_ColumnCommon", "Qto_ColumnBaseQuantities")
        } else {
            ("Pset_BeamCommon", "Qto_BeamBaseQuantities")
        };
        let flag = |v: bool| format!("IFCBOOLEAN({})", if v { ".T." } else { ".F." });
        pset(
            c,
            &format!("{table}-common"),
            *id,
            common,
            ent,
            vec![
                ("Reference", format!("IFCIDENTIFIER({})", text(tname))),
                ("IsExternal", flag(false)),
                ("LoadBearing", flag(bearing)),
            ],
        );
        // the outline has no root fillets, the steel does
        let fillets = ddc_geom::steel::rolled::fillet_factor(shape);
        let (area, vol) = (mesh.area(), mesh.volume().abs() * fillets);
        if area.is_finite() && vol.is_finite() {
            let (lo, hi) = ddc_geom::gsolid::bbox(mesh);
            let (dx, dy, dz) = (hi.x - lo.x, hi.y - lo.y, hi.z - lo.z);
            let boxed = if *kind == "column" { dz } else { dx.max(dy).max(dz) };
            // length along the axis and net volume are those of the model: the box of a sloped or
            // turned member is shorter, and what a slab or a joint takes is counted once
            let (len, net) = sql
                .query_row(&format!("SELECT length, volume FROM member_qty WHERE kind='{kind}' AND ref={id}"), [], |r| {
                    Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?))
                })
                .unwrap_or((f64::NAN, f64::NAN));
            let len = if len.is_finite() && len > 0.0 { len } else { boxed };
            let len = if len.is_finite() { len } else { 0.0 };
            let net = if net.is_finite() && net >= 0.0 { net } else { vol };
            let q = [
                ("Length", 0, len),
                ("CrossSectionArea", 1, if len > 0.0 { vol / len } else { 0.0 }),
                ("GrossSurfaceArea", 1, area),
                ("NetSurfaceArea", 1, area),
                ("GrossVolume", 2, vol),
                ("NetVolume", 2, net),
            ];
            let rho = *density.entry(mat.clone()).or_insert_with(|| {
                model.material(mat).ok().and_then(|m| m.spec.density).filter(|d| d.is_finite() && *d > 0.0)
            });
            let weight = rho.map(|d| {
                let unit = *kg_unit.get_or_insert_with(|| {
                    c.s.add("IFCSIUNIT", &[s("*"), s(".MASSUNIT."), s(".KILO."), s(".GRAM.")])
                });
                (unit, vol * d, net * d)
            });
            super::qto_kg(c, g, &format!("{table}-qto"), *id, qname, ent, &q, weight);
        }
        if !mat.is_empty() {
            let m = c.material(mat);
            c.rel("IFCRELASSOCIATESMATERIAL", &format!("{table}-mat"), *id, &[super::list(&[ent]), r(m)]);
        }
        out.push(ent);
    }

    let ids = |q: &str| -> Result<Vec<i64>, String> {
        let mut st = sql.prepare(q).or_else(db)?;
        let rows = st.query_map([level], |x| x.get(0)).or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)
    };
    for id in ids("SELECT id FROM roof WHERE level=?1 ORDER BY id")? {
        let sp = model.roof(id).map_err(e)?;
        let mesh = match model.roof_mesh(id) {
            Ok(m) if !m.triangles.is_empty() => {
                if let Some(gap) = ddc_model::OpenRoof::of(&m) {
                    c.g.warnings.push(format!("roof {id}: {gap}"));
                }
                Some(m)
            }
            Ok(_) => {
                c.g.warnings
                    .push(format!("roof {id}: no geometry exported (empty mesh)"));
                None
            }
            Err(err) => {
                c.g.warnings
                    .push(format!("roof {id}: no geometry exported ({err})"));
                None
            }
        };
        let ent = element(
            c,
            g,
            "IFCROOF",
            "roof",
            id,
            &super::labelled(sql, "Roof", "slab_type", sp.slab_type, id),
            None,
            None,
            roof_predefined(&sp.kind),
            mesh.as_ref(),
            elev,
        );
        c.roof_ent.insert(id, ent);
        if let Some(&(set, _)) = sets.get(&sp.slab_type) {
            layer_usage(c, "roof-mat", id, ent, set);
        }
        let mut fields = vec![(
            "Spec",
            ftext(&[sp.offset, sp.overhang, sp.fascia].map(num).join(" ")),
        )];
        match &sp.kind {
            RoofKind::Footprint {
                ring,
                slopes,
                mansard,
            } => {
                let v = ring
                    .iter()
                    .zip(slopes)
                    .map(|(p, sl)| format!("{} {} {}", num(p.0), num(p.1), opt(*sl)))
                    .collect::<Vec<_>>()
                    .join(";");
                let m = mansard.map_or(String::new(), |(h, d)| format!("{} {}", num(h), opt(d)));
                fields.extend([
                    ("Kind", ftext("footprint")),
                    ("Ring", ftext(&v)),
                    ("Mansard", ftext(&m)),
                ]);
            }
            RoofKind::Extrusion {
                a,
                b,
                profile,
                depth,
            } => {
                let p = profile
                    .iter()
                    .map(|q| format!("{} {}", num(q.0), num(q.1)))
                    .collect::<Vec<_>>()
                    .join(";");
                let axis = [a.0, a.1, b.0, b.1, *depth].map(num).join(" ");
                fields.extend([
                    ("Kind", ftext("extrusion")),
                    ("Axis", ftext(&axis)),
                    ("Profile", ftext(&p)),
                ]);
            }
            RoofKind::Arrow {
                ring,
                tail,
                head,
                rise,
            } => {
                let v = ring
                    .iter()
                    .map(|p| format!("{} {}", num(p.0), num(p.1)))
                    .collect::<Vec<_>>()
                    .join(";");
                let arrow = [tail.0, tail.1, head.0, head.1, *rise].map(num).join(" ");
                fields.extend([
                    ("Kind", ftext("arrow")),
                    ("Ring", ftext(&v)),
                    ("Arrow", ftext(&arrow)),
                ]);
            }
        }
        if let Some((bulges, w0, join)) = model.roof_ext(id).map_err(e)? {
            if !bulges.is_empty() || w0 != 0.0 {
                let v: Vec<String> = std::iter::once(w0).chain(bulges).map(num).collect();
                fields.push(("Arcs", ftext(&v.join(" "))));
            }
            if let Some(target) = join {
                fields.push(("Join", ftext(c.g.get("roof", target).trim_matches('\''))));
            }
        }
        if let Ok(eaves) = model.roof_edge_overhangs(id) {
            if eaves.iter().any(Option::is_some) {
                let v: Vec<String> = eaves.into_iter().map(opt).collect();
                fields.push(("Eaves", ftext(&v.join(" "))));
            }
        }
        let mut holes: Vec<(bool, Vec<(f64, f64)>)> = model
            .host_openings(ddc_model::OpeningHost::Roof(id))
            .map_err(e)?
            .into_iter()
            .map(|o| (o.dormer, o.ring))
            .collect();
        // shafts are not written as elements: what they cut out of the roof is its opening
        holes.extend(model.roof_shaft_rings(id).unwrap_or_default().into_iter().map(|r| (false, r)));
        let openings: Vec<String> = holes
            .iter()
            .map(|(dormer, ring)| {
                let ring: Vec<String> = ring.iter().map(|p| format!("{} {}", num(p.0), num(p.1))).collect();
                format!("{} {}", u8::from(*dormer), ring.join(" "))
            })
            .collect();
        if !openings.is_empty() {
            fields.push(("Openings", ftext(&openings.join("|"))));
        }
        // the body stops at these wall cores: the reader builds the same body to compare
        if let Some((structure, cores)) = model.roof_lining(id).map_err(e)? {
            let ring = |r: &Vec<(f64, f64)>| r.iter().map(|p| format!("{} {}", num(p.0), num(p.1))).collect::<Vec<_>>().join(" ");
            let v: Vec<String> = std::iter::once(num(structure)).chain(cores.iter().map(ring)).collect();
            fields.push(("Lining", ftext(&v.join("|"))));
        }
        let mut lanterns = vec![];
        for k in model.skylights(id).map_err(e)? {
            let k = model.skylight(k).map_err(e)?;
            lanterns.push([k.center.0, k.center.1, k.width, k.length, k.curb].map(num).join(" "));
        }
        if !lanterns.is_empty() {
            fields.push(("Skylights", ftext(&lanterns.join("|"))));
        }
        pset(c, "roof-pset", id, "DDC_Roof", ent, fields);
        if let Some(m) = mesh.as_ref() {
            let (gross, plan) = upper_areas(m);
            if gross > 0.0 {
                let q = [("GrossArea", 1, gross), ("NetArea", 1, gross), ("ProjectedArea", 1, plan)];
                super::qto(c, g, "roof-qto", id, "Qto_RoofBaseQuantities", ent, &q);
            }
        }
        out.push(ent);
    }

    let rows: Vec<(i64, i64, f64)> = {
        let mut st = sql
            .prepare("SELECT id, stype, height FROM ceiling WHERE level=?1 ORDER BY id")
            .or_else(db)?;
        let rows = st
            .query_map([level], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))
            .or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    for (id, stype, height) in rows {
        let &(set, total) = sets.get(&stype).ok_or("ceiling type missing")?;
        let rings = model.ceiling_rings(id).map_err(e)?;
        if rings.is_empty() || !height.is_finite() || total.is_nan() || total <= 0.0 {
            continue;
        }
        // top face at height + thickness, swept down: the bottom lands exactly on `height`
        let p = c.point3(0.0, 0.0, height + total);
        let ax = c.axis3(p, None);
        let spl = c.placement(Some(g.storey_pl), ax);
        let prof = profile_def(c, &rings, (0.0, 0.0));
        let pds = swept(c, g, prof, g.dir_down, total);
        let ent = c.rooted(
            "IFCCOVERING",
            "ceiling",
            id,
            &super::labelled(sql, "Ceiling", "slab_type", stype, id),
            &[s(NONE), r(spl), r(pds), s(NONE), s(".CEILING.")],
        );
        layer_usage(c, "ceiling-mat", id, ent, set);
        let gross = super::ring_area(&rings[0]).abs();
        let holes: f64 = rings.iter().skip(1).map(|h| super::ring_area(h).abs()).sum();
        // shafts and openings take from the net area too, as in the schedule
        let cut: Option<f64> = sql
            .query_row("SELECT MAX(area) FROM ceiling_qty WHERE ceiling=?1", [id], |r| r.get(0))
            .or_else(db)?;
        let q = [("GrossArea", 1, gross), ("NetArea", 1, cut.unwrap_or_else(|| (gross - holes).max(0.0)))];
        super::qto(c, g, "ceiling-qto", id, "Qto_CoveringBaseQuantities", ent, &q);
        out.push(ent);
    }

    for m in &x.meshes {
        if m.level.or(x.first) != Some(level) {
            continue;
        }
        let (class, predefined, object_type, tag) = mesh_class(sql, m.id, &m.category);
        if class == "IFCBUILDINGELEMENTPROXY" {
            let from = sql.query_row(
                "SELECT upper(value) FROM prop WHERE kind='mesh' AND ref=?1 AND key='IFC.Class'",
                [m.id],
                |r| r.get::<_, String>(0),
            );
            if let Some(from) = from.ok().filter(|f| *f != class) {
                *c.proxied.entry(from).or_default() += 1;
            }
        }
        let ent = element(
            c,
            g,
            &class,
            "mesh",
            m.id,
            &m.name,
            Some(object_type.as_deref().unwrap_or(&m.category)),
            tag.as_deref(),
            &predefined,
            Some(&m.mesh),
            elev,
        );
        pset(
            c,
            "mesh-pset",
            m.id,
            "DDC_Mesh",
            ent,
            vec![("Category", ftext(&m.category))],
        );
        // the mesh's own material, else its category's
        let (own, cat) = model.mesh_material_of(m.id).map_err(e)?;
        if let Some(name) = own.or(cat).filter(|n| !n.is_empty()) {
            let mat = c.material(&name);
            c.rel("IFCRELASSOCIATESMATERIAL", "mesh-mat", m.id, &[super::list(&[ent]), r(mat)]);
        }
        out.push(ent);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::ifc::export_ifc_with_warnings;
    use ddc_model::{LayerSpec, Model, RoofKind, RoofSpec};

    fn roof_model() -> (Model, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let st = m
            .add_slab_type(
                "roof",
                &[LayerSpec {
                    material: "deck".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let roof = m
            .add_roof(&RoofSpec {
                level: l,
                slab_type: st,
                offset: 3.0,
                overhang: 0.5,
                fascia: 0.0,
                kind: RoofKind::Footprint {
                    ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                    slopes: vec![Some(30.0); 4],
                    mansard: None,
                },
            })
            .unwrap();
        (m, roof)
    }

    #[test]
    fn an_open_room_warns_on_export() {
        use ddc_model::RoomSpec;
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let room = m
            .add_room(&RoomSpec { level: l, name: "R".into(), number: "1".into(), point: (4.0, 3.0), height: 2.7 })
            .unwrap();
        let (t, w) = export_ifc_with_warnings(&m).unwrap();
        assert!(w.iter().any(|x| x.contains(&format!("room {room} (R): not enclosed"))), "{w:?}");
        assert_eq!(t.matches("=IFCSPACE(").count(), 1);
    }

    #[test]
    fn good_roof_no_warning() {
        let (m, _) = roof_model();
        let (t, w) = export_ifc_with_warnings(&m).unwrap();
        assert!(w.iter().all(|x| !x.contains("roof")), "{w:?}");
        assert_eq!(t.matches("=IFCROOF(").count(), 1);
        assert!(t.contains("IFCPRODUCTDEFINITIONSHAPE"));
    }

    #[test]
    fn broken_roof_export_warns() {
        let (m, roof) = roof_model();
        m.sql()
            .execute("UPDATE roof_vertex SET x=0, y=0 WHERE roof=?1", [roof])
            .unwrap();
        // the tamper must really break the mesh, otherwise the test proves nothing
        assert!(m.roof_mesh(roof).map_or(true, |x| x.triangles.is_empty()));
        let (t, w) = export_ifc_with_warnings(&m).unwrap();
        let tag = format!("roof {roof}: no geometry exported");
        assert!(w.iter().any(|x| x.contains(&tag)), "{w:?}");
        // the element is kept, without a body
        assert_eq!(t.matches("=IFCROOF(").count(), 1);
        assert!(!t.contains("IFCPRODUCTDEFINITIONSHAPE"));
    }

    /// A beam of 4 m in plan that rises by 3 m is 5 m long, one turned 4 by 3 m in plan as well.
    #[test]
    fn a_sloped_or_turned_beam_has_its_length_along_the_axis() {
        use ddc_model::{BeamJoin, BeamSpec, Just, MemberShape};
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let member_type = m.add_member_type("R", &MemberShape::Rect { b: 0.2, h: 0.4 }, "Concrete").unwrap();
        let mut s = BeamSpec {
            top_level: None,
            level,
            member_type,
            a: (0.0, 0.0, 3.0),
            b: (4.0, 0.0, 6.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        };
        let id = m.add_beam(&s).unwrap();
        for (b, want) in [((4.0, 0.0, 6.0), 5.0), ((12.0, 0.0, 8.0), 13.0), ((4.0, 3.0, 3.0), 5.0)] {
            s.b = b;
            m.update_beam(id, &s).unwrap();
            let t = crate::ifc::export::export_ifc(&m).unwrap();
            let said = |name: &str| -> f64 {
                let l = t.lines().find(|l| l.contains(&format!("('{name}'"))).expect("the quantity");
                l.split(',').nth(3).and_then(|v| v.parse().ok()).expect("a number")
            };
            assert!((said("Length") - want).abs() < 1e-6, "{b:?}: {}", said("Length"));
            assert!((said("CrossSectionArea") - 0.08).abs() < 1e-6, "{b:?}: {}", said("CrossSectionArea"));
        }
    }

    /// `Length` and `CrossSectionArea` of every member in the file, in its order.
    fn said(t: &str, name: &str) -> Vec<f64> {
        let of = |l: &str| l.split(',').nth(3).and_then(|v| v.parse().ok()).expect("a number");
        t.lines().filter(|l| l.contains(&format!("('{name}'"))).map(of).collect()
    }

    fn near(got: &[f64], want: &[f64], what: &str) {
        let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6);
        assert!(same, "{what}: {got:?} against {want:?}");
    }

    fn timber(m: &mut Model) -> (i64, i64) {
        let level = m.add_level("L0", 0.0).unwrap();
        let shape = ddc_model::MemberShape::Rect { b: 0.2, h: 0.4 };
        (level, m.add_member_type("R", &shape, "Timber").unwrap())
    }

    /// 4 m up and 3 m aside: the box is 4 m high, the axis 5 m long.
    #[test]
    fn a_leaning_column_has_its_length_along_the_axis() {
        let mut m = Model::open(":memory:").unwrap();
        let (level, member_type) = timber(&mut m);
        m.add_column(&ddc_model::ColumnSpec {
            level,
            top_level: None,
            member_type,
            structural: true,
            at: (0.0, 0.0),
            base_offset: 0.0,
            top_offset: 4.0,
            rotation: 0.0,
            top_at: Some((3.0, 0.0)),
        })
        .unwrap();
        near(&said(&crate::ifc::export::export_ifc(&m).unwrap(), "Length"), &[5.0], "leaning column");
    }

    /// A half circle over a chord of 4 m is 2 pi long.
    #[test]
    fn a_curved_beam_has_its_length_along_the_arc() {
        use ddc_model::{BeamSpec, Just};
        let mut m = Model::open(":memory:").unwrap();
        let (level, member_type) = timber(&mut m);
        let s = BeamSpec { level, member_type, a: (0.0, 0.0, 3.0), b: (4.0, 0.0, 3.0), bulge: 1.0, yjust: Just::Center, ..Default::default() };
        m.add_beam(&s).unwrap();
        near(&said(&crate::ifc::export::export_ifc(&m).unwrap(), "Length"), &[std::f64::consts::TAU], "half circle");
    }

    /// Two beams mitred at a corner: the outer edge runs past the corner, the axis ends in it.
    #[test]
    fn a_mitred_beam_ends_at_the_corner_of_the_axes() {
        use ddc_model::{BeamJoin, BeamSpec, Just};
        let mut m = Model::open(":memory:").unwrap();
        let (level, member_type) = timber(&mut m);
        let corner = (4.0, 0.0, 3.0);
        for (a, b) in [((0.0, 0.0, 3.0), corner), (corner, (4.0, 3.0, 3.0))] {
            let s = BeamSpec { level, member_type, a, b, yjust: Just::Center, join_start: BeamJoin::Miter, join_end: BeamJoin::Miter, ..Default::default() };
            m.add_beam(&s).unwrap();
        }
        let t = crate::ifc::export::export_ifc(&m).unwrap();
        near(&said(&t, "Length"), &[4.0, 3.0], "mitred");
        near(&said(&t, "CrossSectionArea"), &[0.08, 0.08], "mitred");
    }

    /// A file of an earlier version states another Length: read again after a new export, the
    /// beam is no conflict and keeps its shape.
    #[test]
    fn a_length_of_an_earlier_file_is_no_conflict() {
        use crate::ifc::import::import_ifc;
        use ddc_model::{BeamSpec, Just};
        let mut m = Model::open(":memory:").unwrap();
        let (level, member_type) = timber(&mut m);
        let s = BeamSpec { level, member_type, a: (0.0, 0.0, 3.0), b: (4.0, 0.0, 6.0), yjust: Just::Center, ..Default::default() };
        m.add_beam(&s).unwrap();
        let now = crate::ifc::export::export_ifc(&m).unwrap();
        let line = now.lines().find(|l| l.contains("('Length'")).expect("the quantity");
        let mut args: Vec<&str> = line.split(',').collect();
        args[3] = "4.5";
        let before = now.replace(line, &args.join(","));
        assert_ne!(before, now);
        let mut d = Model::open(":memory:").unwrap();
        for t in [&before, &now, &before] {
            let r = import_ifc(&mut d, t.as_bytes()).unwrap();
            assert_eq!(r.conflicts, 0, "{r:?}");
            let id: i64 = d.sql().query_row("SELECT id FROM beam", [], |r| r.get(0)).unwrap();
            near(&[d.beam_quantities(id).unwrap().length], &[5.0], "after the import");
            // the whole export: it makes the sets of one name one, `export_ifc` leaves both
            let again = crate::ifc::export::export_ifc_with(&d, &Default::default()).unwrap().0;
            near(&said(&again, "Length"), &[5.0], "written again");
        }
    }

    fn slab_of(ring: &[(f64, f64)], degrees: f64) -> (Model, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let slab_type = m.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let (s, c) = degrees.to_radians().sin_cos();
        let outer = ring.iter().map(|&(x, y)| (x * c - y * s, x * s + y * c)).collect();
        let id = m.add_slab(&ddc_model::SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
        (m, id)
    }

    const PLATE: [(f64, f64); 4] = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    const ANGLE: [(f64, f64); 6] = [(0.0, 0.0), (6.0, 0.0), (6.0, 2.0), (2.0, 2.0), (2.0, 4.0), (0.0, 4.0)];

    /// Turning the building in plan changes no quantity of a slab; only a rectangle has a Length.
    #[test]
    fn a_slab_has_the_same_quantities_however_it_is_turned() {
        // a point in the middle of a side is no corner
        let halved = [PLATE[0], (3.0, 0.0), PLATE[1], PLATE[2], PLATE[3]];
        for degrees in [0.0, 30.0, 90.0] {
            for (ring, length, around, area) in [
                (&PLATE[..], vec![6.0], 20.0, 24.0),
                (&halved[..], vec![6.0], 20.0, 24.0),
                (&ANGLE[..], vec![], 20.0, 16.0),
            ] {
                let t = crate::ifc::export::export_ifc(&slab_of(ring, degrees).0).unwrap();
                let what = format!("{} points at {degrees}", ring.len());
                near(&said(&t, "Length"), &length, &what);
                near(&said(&t, "Depth"), if length.is_empty() { &[] } else { &[4.0] }, &what);
                near(&said(&t, "Width"), &[0.2], &what);
                near(&said(&t, "Perimeter"), &[around], &what);
                near(&said(&t, "GrossArea"), &[area], &what);
                near(&said(&t, "GrossVolume"), &[area * 0.2], &what);
            }
        }
    }

    /// Four equal sides askew, and a side bowed by short flat steps, are no rectangles.
    #[test]
    fn a_slab_that_is_almost_a_rectangle_has_no_length() {
        let mut bowed = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0)];
        bowed.extend((1..600).map(|i| {
            let t = f64::from(i) / 600.0;
            (6.0 - 6.0 * t, 4.0 + 0.5 * (std::f64::consts::PI * t).sin())
        }));
        bowed.push((0.0, 4.0));
        for ring in [vec![(0.0, 0.0), (5.0, 0.0), (8.0, 4.0), (3.0, 4.0)], bowed] {
            let t = crate::ifc::export::export_ifc(&slab_of(&ring, 0.0).0).unwrap();
            near(&said(&t, "Length"), &[], "no rectangle");
        }
    }

    /// What another program calls `Depth` of a slab stays while it is the slab's thickness, on a
    /// roof slab square to its face; once the thickness is another one the sides are written.
    #[test]
    fn a_thickness_stated_as_depth_is_not_replaced_by_a_side() {
        use crate::ifc::import::import_ifc;
        let now = crate::ifc::export::export_ifc(&slab_of(&PLATE, 30.0).0).unwrap();
        let line = now.lines().find(|l| l.contains("('Depth'")).expect("the quantity");
        let mut args: Vec<&str> = line.split(',').collect();
        args[3] = "0.2";
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, now.replace(line, &args.join(",")).as_bytes()).unwrap();
        let t = crate::ifc::export::export_ifc(&d).unwrap();
        near(&said(&t, "Depth"), &[0.2], "as stated");
        near(&said(&t, "Length"), &[6.0], "the side stays");
        let thicker = d.add_slab_type("T", &[LayerSpec { material: "Concrete".into(), thickness: 0.3 }]).unwrap();
        d.sql().execute("UPDATE slab SET stype=?1", [thicker]).unwrap();
        near(&said(&crate::ifc::export::export_ifc(&d).unwrap(), "Depth"), &[4.0], "another thickness");

        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/ifc_samples/building-architecture.ifc");
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, &std::fs::read(file).unwrap()).unwrap();
        let mut all = said(&crate::ifc::export::export_ifc(&d).unwrap(), "Depth");
        all.sort_by(f64::total_cmp);
        // written in the millimetres of the project
        if all[0] > 1.0 {
            all.iter_mut().for_each(|v| *v /= 1000.0);
        }
        near(&all, &[0.25, 0.3, 0.3], "a floor and two roof slabs");
    }

    /// Other programs round corners to the millimetre: 5 x 3 m at 25 degrees is still a rectangle.
    /// On a slab of a few centimetres a millimetre is no rounding.
    #[test]
    fn a_rectangle_with_rounded_corners_has_its_length() {
        let (s, c) = 25f64.to_radians().sin_cos();
        let mm = |v: f64| (v * 1000.0).round() / 1000.0;
        let ring = [(0.0, 0.0), (5.0, 0.0), (5.0, 3.0), (0.0, 3.0)].map(|(x, y): (f64, f64)| (mm(x * c - y * s), mm(x * s + y * c)));
        let l = said(&crate::ifc::export::export_ifc(&slab_of(&ring, 0.0).0).unwrap(), "Length");
        assert!(l.len() == 1 && (l[0] - 5.0).abs() < 2e-3, "{l:?}");
        let small = [(0.0, 0.0), (0.1, 0.0), (0.101, 0.08), (0.001, 0.08)];
        near(&said(&crate::ifc::export::export_ifc(&slab_of(&small, 0.0).0).unwrap(), "Length"), &[], "askew by 1 mm in 80");
    }

    /// Points within the sides, rounded to the millimetre, leave a turned slab its Length; one that
    /// stands 5 mm off its side does not.
    #[test]
    fn a_rounded_point_within_a_side_is_no_corner() {
        let mm = |v: f64| (v * 1000.0).round() / 1000.0;
        let one = vec![(0.0, 0.0), (2.317, 0.0), (5.0, 0.0), (5.0, 3.0), (0.0, 3.0)];
        let many = vec![(0.0, 0.0), (1.113, 0.0), (3.7, 0.0), (5.0, 0.0), (5.0, 1.291), (5.0, 3.0), (2.459, 3.0), (0.0, 3.0), (0.0, 0.777)];
        let off = vec![(0.0, 0.0), (2.317, -0.005), (5.0, 0.0), (5.0, 3.0), (0.0, 3.0)];
        for degrees in [0.0, 7.0, 13.0, 25.0, 38.0, 45.0, 61.0, 118.0] {
            let (s, c) = f64::to_radians(degrees).sin_cos();
            for (ring, is_one) in [(&one, true), (&many, true), (&off, false)] {
                let ring: Vec<_> = ring.iter().map(|&(x, y)| (mm(x * c - y * s), mm(x * s + y * c))).collect();
                let l = said(&crate::ifc::export::export_ifc(&slab_of(&ring, 0.0).0).unwrap(), "Length");
                let right = if is_one { l.len() == 1 && (l[0] - 5.0).abs() < 2e-3 } else { l.is_empty() };
                assert!(right, "{} points at {degrees}: {l:?}", ring.len());
            }
        }
    }

    /// `now` with a slab Length no export here wrote.
    fn with_length(now: &str, length: &str) -> String {
        let line = |has: &str| now.lines().find(|l| l.contains(has)).expect("the line").to_string();
        let (set, width) = (line("'Qto_SlabBaseQuantities'"), line("('Width'"));
        let mut args: Vec<&str> = width.split(',').collect();
        args[3] = length;
        let said = args.join(",").replace("'Width'", "'Length'");
        let (_, said) = said.split_once('=').expect("an instance");
        now.replace(&set, &format!("#9999999={said}\n{}", set.replacen("(#", "(#9999999,#", 1)))
    }

    /// A rectangle with a cut corner gets no Length here; the one its file states stays as long
    /// as it is the side of the slab.
    #[test]
    fn a_length_of_the_source_stays_on_a_slab_close_to_a_rectangle() {
        let cut = [(0.0, 0.0), (6.0, 0.0), (6.0, 3.9), (5.9, 4.0), (0.0, 4.0)];
        for (ring, stated, want) in [(&cut[..], "6.0", vec![6.0]), (&cut[..], "7.2", vec![]), (&ANGLE[..], "6.0", vec![])] {
            let now = crate::ifc::export::export_ifc(&slab_of(ring, 30.0).0).unwrap();
            near(&said(&now, "Length"), &[], "not written here");
            let mut d = Model::open(":memory:").unwrap();
            let r = crate::ifc::import::import_ifc(&mut d, with_length(&now, stated).as_bytes()).unwrap();
            assert_eq!(r.conflicts, 0, "{r:?}");
            near(&said(&crate::ifc::export::export_ifc(&d).unwrap(), "Length"), &want, &format!("{} points, {stated}", ring.len()));
        }
    }

    /// 6 m in plan rising 4.5 m: the side of the slab itself is 7.5 m long.
    #[test]
    fn a_sloped_slab_has_its_length_along_the_slope() {
        let (mut m, id) = slab_of(&PLATE, 0.0);
        m.set_slab_slope(id, Some(ddc_model::SlabSlope { p0: ddc_geom::v2(0.0, 0.0), gx: 0.75, gy: 0.0 })).unwrap();
        near(&said(&crate::ifc::export::export_ifc(&m).unwrap(), "Length"), &[7.5], "sloped");
    }

    /// Files of an earlier version state the side of the box, for an L shape too: read before and
    /// after a new export they are no conflict.
    #[test]
    fn a_slab_length_of_an_earlier_file_is_no_conflict() {
        use crate::ifc::import::import_ifc;
        for (ring, want) in [(&PLATE[..], vec![6.0]), (&ANGLE[..], vec![])] {
            let now = crate::ifc::export::export_ifc(&slab_of(ring, 30.0).0).unwrap();
            let line = |has: &str| now.lines().find(|l| l.contains(has)).expect("the line").to_string();
            let before = if want.is_empty() {
                with_length(&now, "7.2")
            } else {
                let length = line("('Length'");
                let mut args: Vec<&str> = length.split(',').collect();
                args[3] = "7.2";
                now.replace(&length, &args.join(","))
            };
            near(&said(&before, "Length"), &[7.2], "the earlier file");
            let mut d = Model::open(":memory:").unwrap();
            for t in [&before, &now, &before] {
                let r = import_ifc(&mut d, t.as_bytes()).unwrap();
                assert_eq!(r.conflicts, 0, "{r:?}");
                near(&said(&crate::ifc::export::export_ifc(&d).unwrap(), "Length"), &want, "written again");
            }
        }
    }

    /// A steel beam and a concrete column carry NetWeight and GrossWeight (volume times density)
    /// in their base quantity sets; a material without a density carries none.
    #[test]
    fn members_carry_their_weight_in_the_base_quantities() {
        use ddc_model::{BeamJoin, BeamSpec, Just, MemberShape};
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L0", 0.0).unwrap();
        let steel = m.add_member_type("S", &MemberShape::Rect { b: 0.2, h: 0.3 }, "steel").unwrap();
        let plain = m.add_member_type("P", &MemberShape::Rect { b: 0.2, h: 0.3 }, "zzqx unknown stuff").unwrap();
        for (t, y) in [(steel, 0.0), (plain, 2.0)] {
            m.add_beam(&BeamSpec {
                top_level: None,
                level: l0,
                member_type: t,
                a: (0.0, y, 3.0),
                b: (5.0, y, 3.0),
                bulge: 0.0,
                yjust: Just::Center,
                zjust: Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            })
            .unwrap();
        }
        let rho = m.material("steel").unwrap().spec.density.expect("steel density");
        let t = crate::ifc::export::export_ifc(&m).unwrap();
        let w: Vec<&str> = t.lines().filter(|l| l.contains("IFCQUANTITYWEIGHT('NetWeight'")).collect();
        assert_eq!(w.len(), 1, "{w:?}");
        let kg: f64 = w[0].rsplit(',').nth(1).and_then(|v| v.parse().ok()).expect("a number");
        assert!((kg - 0.2 * 0.3 * 5.0 * rho).abs() / kg < 0.01, "{kg} kg, density {rho}");
        assert_eq!(t.matches("IFCQUANTITYWEIGHT('GrossWeight'").count(), 1);
    }

    #[test]
    fn a_beam_under_a_slab_gives_its_net_volume() {
        use ddc_model::{BeamJoin, BeamSpec, Just, LayerSpec, MemberShape, SlabSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let mt = m.add_member_type("B", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
        let beam = m
            .add_beam(&BeamSpec {
                top_level: None,
                level: lv,
                member_type: mt,
                a: (0.0, 1.0, 3.0),
                b: (4.0, 1.0, 3.0),
                bulge: 0.0,
                yjust: Just::Center,
                zjust: Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            })
            .unwrap();
        let st = m.add_slab_type("D", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: 3.0, outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (0.0, 2.0)], holes: vec![] })
            .unwrap();
        let net: f64 = m
            .sql()
            .query_row("SELECT volume FROM member_qty WHERE kind='beam' AND ref=?1", [beam], |r| r.get(0))
            .unwrap();
        assert!(net < 0.59, "the slab takes its share: {net}");
        let text = crate::ifc::export_ifc(&m).unwrap();
        let said: Vec<f64> = text
            .lines()
            .filter(|l| l.contains("IFCQUANTITYVOLUME('NetVolume'"))
            .filter_map(|l| l.split(',').nth(3)?.parse().ok())
            .collect();
        assert!(said.iter().any(|v| (v - net).abs() < 1e-3), "{net} not in {said:?}");
        assert!(!said.iter().any(|v| (v - 0.6).abs() < 1e-3), "the gross beam as net: {said:?}");
    }

    #[test]
    fn a_beam_under_a_slab_keeps_its_gross_weight() {
        use ddc_model::{BeamJoin, BeamSpec, Just, LayerSpec, MemberShape, SlabSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let mt = m.add_member_type("B", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
        let beam = m
            .add_beam(&BeamSpec {
                top_level: None,
                level: lv,
                member_type: mt,
                a: (0.0, 1.0, 3.0),
                b: (4.0, 1.0, 3.0),
                bulge: 0.0,
                yjust: Just::Center,
                zjust: Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            })
            .unwrap();
        let st = m.add_slab_type("D", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: 3.0, outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (0.0, 2.0)], holes: vec![] })
            .unwrap();
        let text = crate::ifc::export_ifc(&m).unwrap();
        let said = |name: &str| -> f64 {
            let l = text.lines().find(|l| l.contains(&format!("('{name}'"))).expect("the quantity");
            l.split(',').nth(3).and_then(|v| v.parse().ok()).expect("a number")
        };
        let rho = m.material("Concrete").unwrap().spec.density.expect("concrete density");
        let net: f64 = m
            .sql()
            .query_row("SELECT volume FROM member_qty WHERE kind='beam' AND ref=?1", [beam], |r| r.get(0))
            .unwrap();
        for (weight, volume) in [("GrossWeight", 0.3 * 0.5 * 4.0), ("NetWeight", net)] {
            assert!((said(weight) - volume * rho).abs() < 1.0, "{weight} {} of {volume} m3", said(weight));
        }
        assert!(said("NetWeight") < said("GrossWeight"));
    }
}
