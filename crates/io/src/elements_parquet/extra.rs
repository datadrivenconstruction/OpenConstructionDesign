// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rows of the elements whose quantities come from model functions, not from a select:
//! profile sweeps (fascia, gutter, cornice), soffits, shafts, shell elements and freeform
//! surfaces. Also the boxes of trusses, beam systems, grid shells and skylights, which a select
//! cannot give. A caller's `geo` always wins over the box taken from the model.

use std::collections::HashMap;

use ddc_geom::mesh::Mesh;
use ddc_geom::sweep::SweepKind;
use ddc_model::Model;

use super::rows::{glb_box, key_of, props_json, short_hash, Collected, GeoMap, Provs, GEOMETRY_NONE};
use super::{key_ok, ElementRow, Note};
use crate::takeoff::{f, i, run, s};

type Levels = HashMap<i64, (String, f64)>;

fn mesh_box(ms: &[&Mesh], dz: f64) -> Option<[f64; 6]> {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut any = false;
    for p in ms.iter().flat_map(|m| m.positions.iter()) {
        any = true;
        for (k, v) in [p.x, p.y, p.z + dz].into_iter().enumerate() {
            b[k] = b[k].min(v);
            b[k + 3] = b[k + 3].max(v);
        }
    }
    (any && b.iter().all(|x| x.is_finite())).then_some(b)
}

fn first(m: &Model, sql: &str) -> Option<Vec<rusqlite::types::Value>> {
    run(m, sql).ok().and_then(|r| r.into_iter().next())
}

fn elev(levels: &Levels, level: Option<i64>) -> f64 {
    level.and_then(|l| levels.get(&l)).map_or(0.0, |l| l.1)
}

/// Model-space box (x0 y0 z0 x1 y1 z1, world z) of a truss, beam system, grid shell or skylight.
fn struct_box(m: &Model, levels: &Levels, table: &str, id: i64) -> Option<[f64; 6]> {
    let lvl = |sql: String| first(m, &sql).and_then(|r| i(&r[0]));
    match table {
        "truss" => {
            let r = first(m, &format!("SELECT level, ax, ay, az, bx, by, bz, height, heel FROM truss WHERE id={id}"))?;
            let v: Vec<f64> = r[1..].iter().map(|x| f(x).unwrap_or(0.0)).collect();
            let e = elev(levels, i(&r[0]));
            let top = v[2].max(v[5]) + v[6] + v[7].max(0.0);
            Some([v[0].min(v[3]), v[1].min(v[4]), v[2].min(v[5]) + e, v[0].max(v[3]), v[1].max(v[4]), top + e])
        }
        "beam_system" => {
            let r = first(m, &format!("SELECT level, z FROM beam_system WHERE id={id}"))?;
            let z = f(&r[1])? + elev(levels, i(&r[0]));
            let pts = run(m, &format!("SELECT x, y FROM beam_system_vertex WHERE sys={id}")).ok()?;
            let mut b = [f64::INFINITY, f64::INFINITY, z, f64::NEG_INFINITY, f64::NEG_INFINITY, z];
            for p in &pts {
                let (x, y) = (f(&p[0])?, f(&p[1])?);
                b = [b[0].min(x), b[1].min(y), z, b[3].max(x), b[4].max(y), z];
            }
            (!pts.is_empty()).then_some(b)
        }
        "gridshell" => {
            let e = elev(levels, lvl(format!("SELECT level FROM gridshell WHERE id={id}")));
            let pad = f(&first(m, &format!("SELECT node_d FROM gridshell WHERE id={id}"))?[0]).unwrap_or(0.0) / 2.0;
            let nodes = m.gridshell_nodes(id).ok()?;
            let mut b = [f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            for n in &nodes {
                for (k, v) in [n.p.x, n.p.y, n.p.z + e].into_iter().enumerate() {
                    b[k] = b[k].min(v - pad);
                    b[k + 3] = b[k + 3].max(v + pad);
                }
            }
            (!nodes.is_empty()).then_some(b)
        }
        "skylight" => {
            let e = elev(levels, lvl(format!("SELECT r.level FROM skylight k JOIN roof r ON r.id=k.roof WHERE k.id={id}")));
            let (frame, glass) = m.skylight_mesh(id).ok()?;
            mesh_box(&[&frame, &glass], e)
        }
        _ => None,
    }
}

struct Item {
    table: &'static str,
    id: i64,
    etype: &'static str,
    ifc: &'static str,
    disc: &'static str,
    name: String,
    type_name: String,
    level: Option<i64>,
    material: Option<String>,
    /// length, area, volume
    q: [Option<f64>; 3],
    bbox: Option<[f64; 6]>,
}

fn area(ring: &[(f64, f64)]) -> f64 {
    let n = ring.len();
    (0..n).map(|k| ring[k].0 * ring[(k + 1) % n].1 - ring[(k + 1) % n].0 * ring[k].1).sum::<f64>().abs() / 2.0
}

fn items(m: &Model, levels: &Levels, notes: &mut Vec<Note>) -> Vec<Item> {
    let mut out = vec![];
    let mut fail = |table: &str, id: i64, e: String| notes.push(Note { key: format!("{table}/{id}"), field: "quantities", what: e });
    let rows = |sql: &str| run(m, sql).unwrap_or_default();
    for r in rows("SELECT id, level, kind, profile, material FROM sweep ORDER BY id") {
        let (Some(id), kind) = (i(&r[0]), s(&r[2]).unwrap_or_default()) else { continue };
        let level = i(&r[1]);
        let (etype, ifc) = match SweepKind::parse(&kind) {
            Some(SweepKind::Gutter) => ("Gutter", "IfcPipeSegment"),
            Some(SweepKind::Fascia | SweepKind::WallSweep) => ("Sweep", "IfcCovering"),
            _ => ("Sweep", "IfcBuildingElementProxy"),
        };
        let e = elev(levels, level);
        let (q, bbox) = match (m.sweep_quantities(id), m.sweep_mesh(id)) {
            (Ok(q), mesh) => ([Some(q.length), Some(q.surface), Some(q.volume)], mesh.ok().and_then(|x| mesh_box(&[&x], e))),
            (Err(x), _) => {
                fail("sweep", id, x.to_string());
                ([None; 3], None)
            }
        };
        out.push(Item { table: "sweep", id, etype, ifc, disc: "architecture", name: format!("{kind}:{}", s(&r[3]).unwrap_or_default()), type_name: s(&r[3]).unwrap_or_else(|| kind.clone()), level, material: s(&r[4]), q, bbox });
    }
    for r in rows("SELECT s.id, r.level, s.material, s.thickness FROM soffit s JOIN roof r ON r.id=s.roof ORDER BY s.id") {
        let Some(id) = i(&r[0]) else { continue };
        let level = i(&r[1]);
        let t = f(&r[3]).unwrap_or(0.0);
        let (q, bbox) = match m.soffit_mesh(id) {
            Ok((mesh, a)) => ([None, Some(a), Some(a * t)], mesh_box(&[&mesh], elev(levels, level))),
            Err(x) => {
                fail("soffit", id, x.to_string());
                ([None; 3], None)
            }
        };
        out.push(Item { table: "soffit", id, etype: "Soffit", ifc: "IfcCovering", disc: "architecture", name: "Soffit".into(), type_name: "soffit".into(), level, material: s(&r[2]), q, bbox });
    }
    for r in rows("SELECT id, level, top_level, base_offset, top_offset FROM shaft ORDER BY id") {
        let Some(id) = i(&r[0]) else { continue };
        let level = i(&r[1]);
        let z0 = elev(levels, level) + f(&r[3]).unwrap_or(0.0);
        let z1 = elev(levels, i(&r[2])) + f(&r[4]).unwrap_or(0.0);
        let (q, bbox) = match m.shaft_ring(id) {
            Ok(ring) if ring.len() >= 3 => {
                let a = area(&ring);
                let h = (z1 - z0).max(0.0);
                let x: Vec<f64> = ring.iter().map(|p| p.0).collect();
                let y: Vec<f64> = ring.iter().map(|p| p.1).collect();
                let mn = |v: &[f64]| v.iter().cloned().fold(f64::INFINITY, f64::min);
                let mx = |v: &[f64]| v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                ([Some(h), Some(a), Some(a * h)], Some([mn(&x), mn(&y), z0.min(z1), mx(&x), mx(&y), z0.max(z1)]))
            }
            Ok(_) => ([None; 3], None),
            Err(x) => {
                fail("shaft", id, x.to_string());
                ([None; 3], None)
            }
        };
        out.push(Item { table: "shaft", id, etype: "Shaft", ifc: "IfcOpeningElement", disc: "architecture", name: "Shaft".into(), type_name: "shaft".into(), level, material: None, q, bbox });
    }
    for r in rows("SELECT id, level, kind, name FROM shell_elem ORDER BY id") {
        let Some(id) = i(&r[0]) else { continue };
        let roof = s(&r[2]).as_deref() == Some("roof");
        let (q, bbox) = match m.shell_elem_quantities(id) {
            Ok(q) => ([None, Some(q.area), Some(q.volume)], Some(q.bbox)),
            Err(x) => {
                fail("shell_elem", id, x.to_string());
                ([None; 3], None)
            }
        };
        let name = s(&r[3]).unwrap_or_else(|| "Shell element".into());
        out.push(Item { table: "shell_elem", id, etype: "ShellElement", ifc: if roof { "IfcRoof" } else { "IfcSlab" }, disc: "architecture", type_name: name.clone(), name, level: i(&r[1]), material: None, q, bbox });
    }
    for r in rows("SELECT id, level, name, material FROM freeform ORDER BY id") {
        let Some(id) = i(&r[0]) else { continue };
        let (q, bbox) = match m.freeform_quantities(id) {
            Ok(q) => ([None, Some(q.area), Some(q.volume).filter(|v| *v > 0.0)], Some(q.bbox)),
            Err(x) => {
                fail("freeform", id, x.to_string());
                ([None; 3], None)
            }
        };
        let name = s(&r[2]).unwrap_or_else(|| "Freeform".into());
        out.push(Item { table: "freeform", id, etype: "Freeform", ifc: "IfcBuildingElementProxy", disc: "architecture", type_name: name.clone(), name, level: i(&r[1]), material: s(&r[3]), q, bbox });
    }
    out
}

pub(super) fn add(
    m: &mut Model,
    levels: &Levels,
    prov: &Provs,
    geo: &GeoMap,
    seen: &mut HashMap<String, (String, i64)>,
    out: &mut Collected,
) -> Result<(), String> {
    // boxes of rows the selects left without geometry
    let todo: Vec<(String, String, i64)> =
        seen.iter().filter(|(_, (t, _))| matches!(t.as_str(), "truss" | "beam_system" | "gridshell" | "skylight")).map(|(k, (t, id))| (k.clone(), t.clone(), *id)).collect();
    for (key, table, id) in todo {
        if geo.contains_key(&(table.clone(), id)) {
            continue;
        }
        let Some(b) = struct_box(m, levels, &table, id) else { continue };
        if let Some(r) = out.rows.iter_mut().find(|r| r.key == key && r.geometry_hash == GEOMETRY_NONE) {
            r.bbox = glb_box(b);
            r.geometry_hash = short_hash(format!("{b:?}").as_bytes());
            out.notes.retain(|n| !(n.key == key && n.field == "bbox"));
        }
    }
    for it in items(m, levels, &mut out.notes) {
        let key = key_of(m, it.table, it.table, it.id)?;
        if !key_ok(&key) {
            return Err(format!("{} {}: key '{key}' is not in the contract grammar", it.table, it.id));
        }
        if let Some((t, n)) = seen.insert(key.clone(), (it.table.to_string(), it.id)) {
            return Err(format!("key '{key}' names both {t} {n} and {} {}", it.table, it.id));
        }
        let (bbox, hash) = match geo.get(&(it.table.to_string(), it.id)) {
            Some(g) => (g.bbox, g.hash.clone()),
            None => match it.bbox {
                Some(b) => (glb_box(b), short_hash(format!("{b:?}").as_bytes())),
                None => {
                    out.notes.push(Note { key: key.clone(), field: "bbox", what: "no geometry given".into() });
                    ([0.0; 6], GEOMETRY_NONE.into())
                }
            },
        };
        out.rows.push(ElementRow {
            key,
            element_type: it.etype.into(),
            ifc_class: it.ifc.into(),
            type_key: format!("{}/{}", it.table, super::rows::slug(&it.type_name)),
            name: it.name,
            storey: it.level.and_then(|l| levels.get(&l)).map(|l| l.0.clone()),
            space: None,
            discipline: it.disc.into(),
            material: it.material,
            phase: None,
            space_usage: None,
            geometry_hash: hash,
            length_m: it.q[0],
            area_m2: it.q[1],
            area_gross_m2: None,
            volume_m3: it.q[2],
            volume_gross_m3: None,
            weight_kg: None,
            count: Some(1),
            bbox,
            props: props_json(m, prov, it.table, it.table, it.id, &[])?,
        });
    }
    Ok(())
}
