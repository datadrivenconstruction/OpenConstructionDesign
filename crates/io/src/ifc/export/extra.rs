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
            (
                "col",
                "IFCCOLUMN",
                ".COLUMN.",
                sp.member_type,
                vec![("Spec", ftext(&spec)), ("TopLevel", ftext(&top))],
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
        let (area, vol) = (mesh.area(), mesh.volume().abs());
        if area.is_finite() && vol.is_finite() {
            let (lo, hi) = ddc_geom::gsolid::bbox(mesh);
            let (dx, dy, dz) = (hi.x - lo.x, hi.y - lo.y, hi.z - lo.z);
            let len = if *kind == "column" { dz } else { dx.max(dy).max(dz) };
            let len = if len.is_finite() { len } else { 0.0 };
            // the net volume of the model: what a slab or a joint takes from a member is counted once
            let net = sql
                .query_row(&format!("SELECT volume FROM member_qty WHERE kind='{kind}' AND ref={id}"), [], |r| r.get::<_, f64>(0))
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(vol);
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
            Ok(m) if !m.triangles.is_empty() => Some(m),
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
        let q = [("GrossArea", 1, gross), ("NetArea", 1, (gross - holes).max(0.0))];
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
