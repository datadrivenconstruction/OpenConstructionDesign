// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a drawing set has of the building services beside their plans: lists of pipes and ducts,
//! fittings, valves and equipment, sections through the room the equipment stands in and an
//! isometric of the services alone.

use std::collections::{BTreeMap, HashSet};

use ddc_model::{CategoryRule, Lod, Model, ParamValue, SectionSpec, View3dCamera, View3dSpec};

use super::dset_blocks::Units;
use super::table::Table;
use super::set::Ctx;
use super::SheetError;

/// Prefix of the keys of the lists.
pub(super) const LISTS: &str = "services:";
const KINDS: [&str; 4] = ["runs", "fittings", "valves", "equipment"];
/// Units this close in plan stand in one room, m.
const ROOM_GAP: f64 = 4.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Valve,
    Fitting,
    Equipment,
}

/// A component that is part of the services: a valve, a fitting or a unit with connectors.
pub(super) struct Unit {
    id: i64,
    kind: Kind,
    name: String,
    mark: String,
    /// Model box: min and max corners, m.
    bbox: [(f64, f64, f64); 2],
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

pub(super) fn units(m: &Model) -> Result<Vec<Unit>, SheetError> {
    let connected: HashSet<i64> = m.component_ports(None).map_err(me)?.iter().map(|p| p.comp).collect();
    let mut out = vec![];
    for row in m.component_schedule().map_err(me)? {
        let (family, ..) = m.component_built(row.id, Lod::Coarse).map_err(me)?;
        let kind = match family.ifc.0.as_str() {
            "IfcValve" | "IfcDamper" => Kind::Valve,
            "IfcPipeFitting" | "IfcDuctFitting" | "IfcCableCarrierFitting" => Kind::Fitting,
            _ if connected.contains(&row.id) => Kind::Equipment,
            _ => continue,
        };
        let mark = row.params.iter().find(|p| p.0 == "Mark").and_then(|p| match &p.2 {
            ParamValue::Text(s) => Some(s.trim().to_string()),
            _ => None,
        });
        let name = match row.type_name == row.family {
            true => row.family,
            false => format!("{}, {}", row.family, row.type_name),
        };
        let bbox = m.component_quantities(row.id).map_err(me)?.bbox;
        out.push(Unit { id: row.id, kind, name, mark: mark.unwrap_or_default(), bbox });
    }
    Ok(out)
}

/// The equipment of the room that holds the most of it by volume: its plan box and the plan
/// centre of its largest unit.
fn plant_room(units: &[Unit]) -> Option<([f64; 4], (f64, f64))> {
    let size = |u: &Unit| (u.bbox[1].0 - u.bbox[0].0) * (u.bbox[1].1 - u.bbox[0].1) * (u.bbox[1].2 - u.bbox[0].2);
    let near = |a: &Unit, b: &Unit| {
        let gap = |lo: f64, hi: f64, l: f64, h: f64| (l - hi).max(lo - h).max(0.0);
        gap(a.bbox[0].0, a.bbox[1].0, b.bbox[0].0, b.bbox[1].0).hypot(gap(a.bbox[0].1, a.bbox[1].1, b.bbox[0].1, b.bbox[1].1)) <= ROOM_GAP
    };
    let mut left: Vec<&Unit> = units.iter().filter(|u| u.kind == Kind::Equipment).collect();
    let mut rooms: Vec<Vec<&Unit>> = vec![];
    while let Some(first) = left.pop() {
        let mut room = vec![first];
        let mut k = 0;
        while k < room.len() {
            let from = room[k];
            let (close, far): (Vec<&Unit>, Vec<&Unit>) = left.into_iter().partition(|u| near(from, u));
            room.extend(close);
            left = far;
            k += 1;
        }
        rooms.push(room);
    }
    let room = rooms.into_iter().max_by(|a, b| a.iter().map(|u| size(u)).sum::<f64>().total_cmp(&b.iter().map(|u| size(u)).sum::<f64>()))?;
    let bb = room.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, u| {
        [b[0].min(u.bbox[0].0), b[1].min(u.bbox[0].1), b[2].max(u.bbox[1].0), b[3].max(u.bbox[1].1)]
    });
    let big = room.iter().max_by(|a, b| size(a).total_cmp(&size(b)))?;
    Some((bb, ((big.bbox[0].0 + big.bbox[1].0) / 2.0, (big.bbox[0].1 + big.bbox[1].1) / 2.0)))
}

/// Sections M1 along and M2 across the plant room, through its largest unit, and the room's box.
pub(super) fn plant_sections(units: &[Unit]) -> Option<(Vec<SectionSpec>, [f64; 4])> {
    let (bb, at) = plant_room(units)?;
    let (along, across) = match bb[2] - bb[0] >= bb[3] - bb[1] {
        true => ((1.0, 0.0), (0.0, 1.0)),
        false => ((0.0, 1.0), (1.0, 0.0)),
    };
    let cut = |name: &str, dir| super::dset::section_through(name, at, dir, bb);
    Some((vec![cut("M1", along), cut("M2", across)], bb))
}

/// An isometric of the services alone, as a saved 3D view; None without runs or units.
pub(super) fn isometric(m: &Model, units: &[Unit], name: String) -> Result<Option<View3dSpec>, SheetError> {
    if units.is_empty() && m.mep_runs(None).map_err(me)?.is_empty() {
        return Ok(None);
    }
    let ours: HashSet<i64> = units.iter().map(|u| u.id).collect();
    let camera = View3dCamera {
        yaw: -0.75 * std::f64::consts::PI,
        pitch: std::f64::consts::FRAC_1_SQRT_2.atan(),
        ortho: true,
        ..Default::default()
    };
    Ok(Some(View3dSpec {
        name,
        camera,
        style: "hidden_line".into(),
        categories: ["wall", "floor", "curtain", "stair", "door", "window", "roof", "structure"]
            .map(|c| CategoryRule { category: c.into(), visible: false, transparency: 0 })
            .to_vec(),
        // ceilings and the like have no category of their own and would cover the services
        hidden: m
            .components(None)
            .map_err(me)?
            .into_iter()
            .filter(|id| !ours.contains(id))
            .map(|id| ("comp".to_string(), id))
            .chain(m.view3d_others().map_err(me)?)
            .collect(),
        ..Default::default()
    }))
}

/// The lists that have rows, with their keys.
pub(super) fn tables(m: &Model, ctx: &Ctx) -> Result<Vec<(String, Table)>, SheetError> {
    let units = units(m)?;
    let mut out = vec![];
    for k in KINDS {
        let t = list(m, &units, k, ctx)?;
        if !t.rows.is_empty() {
            out.push((format!("{LISTS}{k}"), t));
        }
    }
    Ok(out)
}

/// The list of one kind, the key without its prefix.
pub(super) fn table(m: &Model, kind: &str, ctx: &Ctx) -> Result<Table, SheetError> {
    list(m, &units(m)?, kind, ctx)
}

fn list(m: &Model, units: &[Unit], kind: &str, ctx: &Ctx) -> Result<Table, SheetError> {
    let (t, u) = (ctx.text, Units::of(ctx));
    let h = |k: &str| t(&format!("dset.col.{k}"));
    // units of one name are one row that says their marks
    let grouped = |which: Kind| {
        let mut by: BTreeMap<&str, (Vec<&str>, usize)> = BTreeMap::new();
        for x in units.iter().filter(|x| x.kind == which) {
            let row = by.entry(x.name.as_str()).or_default();
            row.0.extend((!x.mark.is_empty()).then_some(x.mark.as_str()));
            row.1 += 1;
        }
        by.into_iter().map(|(name, (marks, n))| (marks.join(", "), name.to_string(), n)).collect::<Vec<_>>()
    };
    let (header, rows): (Vec<String>, Vec<Vec<String>>) = match kind {
        "runs" => {
            let systems: BTreeMap<i64, String> = m.mep_systems().map_err(me)?.into_iter().map(|s| (s.id, s.name)).collect();
            let rows = m
                .mep_quantities(None)
                .map_err(me)?
                .sizes
                .into_iter()
                .map(|r| {
                    let material = r.material.map(|x| t(&format!("mep.mat.{}", x.name()))).unwrap_or_default();
                    vec![systems.get(&r.system).cloned().unwrap_or_default(), r.size, material, u.qty(r.length, 1)]
                })
                .collect();
            (vec![h("system"), h("size"), h("material"), u.head(h("length"), 1)], rows)
        }
        "fittings" => {
            let net = m.mep_quantities(None).map_err(me)?.fittings.into_iter();
            let mut rows: Vec<Vec<String>> = net.map(|(k, size, n)| vec![t(&format!("elem.mep_fitting.kind.{k}")), size, n.to_string()]).collect();
            rows.extend(grouped(Kind::Fitting).into_iter().map(|(_, name, n)| vec![name, String::new(), n.to_string()]));
            (vec![h("type"), h("size"), h("count")], rows)
        }
        "valves" | "equipment" => {
            let which = if kind == "valves" { Kind::Valve } else { Kind::Equipment };
            let rows = grouped(which).into_iter().map(|(marks, name, n)| vec![marks, name, n.to_string()]).collect();
            (vec![h("mark"), h("type"), h("count")], rows)
        }
        _ => return Err(SheetError(format!("unknown list '{LISTS}{kind}'"))),
    };
    Ok(Table { title: t(&format!("dset.{kind}.title")), header, rows, swatches: vec![] })
}

#[cfg(test)]
mod tests {
    use ddc_model::{DsetRef, Model, RunSpec};

    use super::*;
    use crate::sheets::{plan_drawing_set, DsetOptions, LengthUnits, Stage};

    /// A plant has its plan, sections through the equipment, an isometric and the lists; a list
    /// with nothing in it is left out.
    #[test]
    fn a_plant_has_sections_an_isometric_and_lists() {
        let mut m = crate::sheets::dset_fixture::building(1).unwrap().0;
        let l = m.level_list().unwrap()[0].0;
        let s = m.add_mep_system("Heating", ddc_model::SystemKind::Heating).unwrap();
        m.add_mep_run(&RunSpec::pipe(s, l, ddc_model::PipeMaterial::Steel, 50, vec![(1.0, 3.0, 2.5), (7.0, 3.0, 2.5)]).unwrap()).unwrap();
        let f = m.load_library_family("Radiator").unwrap();
        let ct = m.comp_types(f).unwrap()[0].0;
        // a radiator hangs on a wall; x runs along it
        let wall: i64 = m.sql().query_row("SELECT id FROM wall WHERE level=?1 ORDER BY id LIMIT 1", [l], |r| r.get(0)).unwrap();
        let mut unit = ddc_model::CompSpec::at(l, ct, 2.0, 0.0);
        unit.host = ddc_model::CompHost::Wall(wall);
        m.add_components(&[unit]).unwrap();
        let slab_type = m.add_slab_type("Tiles", &[ddc_model::LayerSpec { material: "Mineral".into(), thickness: 0.02 }]).unwrap();
        let outer = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 4.0), (0.0, 4.0)];
        m.add_ceiling(&ddc_model::CeilingSpec { level: l, slab_type, height: 2.7, outer, holes: vec![] }).unwrap();
        let text = |k: &str| k.to_string();
        let sched = |_: &str| None;
        let ctx = Ctx { units: LengthUnits::Metric, schedules: &sched, index: None, paper: None, text: &text, refs: None };
        let opt = DsetOptions { standard: "iso".into(), stage: Stage::Construction, disciplines: vec!["services".into()], ..Default::default() };
        let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
        let keys: Vec<&str> = p.plan.sheets.iter().map(|s| s.key.as_str()).collect();
        for k in ["service:pipe", "service_sections", "service_iso"] {
            assert!(keys.iter().any(|x| x.starts_with(k)), "{k}: {keys:?}");
        }
        assert_eq!(p.plan.views.len(), 2, "one along the room, one across");
        assert!(p.plan.sheets.iter().flat_map(|s| &s.viewports).any(|v| matches!(v.view, DsetRef::View3d(0))));
        let lists: Vec<&str> = p.plan.sheets.iter().flat_map(|s| &s.schedules).filter(|t| t.key.starts_with(LISTS)).map(|t| t.key.as_str()).collect();
        assert_eq!(lists, ["services:runs", "services:equipment"]);
        m.apply_drawing_set(&p.plan).unwrap();
        m.apply_drawing_set(&p.plan).unwrap();
        assert_eq!(m.view3ds().unwrap().len(), 1, "a second run keeps the 3D view");
        let seen = m.draw_view3d_spec(&p.plan.views3d[0], None).unwrap();
        assert_eq!(seen.count(|p| matches!(p, ddc_model::ViewPrim::Edge { table: "ceiling", .. })), 0, "no ceiling over the services");
    }
}
