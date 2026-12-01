// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ground a brief describes, as a toposolid. `"model"` terrain is the person's own and is
//! never written; the generated one is kept in the project's head record, not in a slot.

use super::super::modify_plan::ToolStep;
use super::*;
use ddc_gen::project::{footprint, site::Terrain};
use ddc_model::{TopoSpec, KEY_PROP};

/// Thickness of the solid as the terrain tool makes it, m.
const THICKNESS: f64 = 1.0;
/// Ground shown around a building whose brief names no plot, m.
const AROUND: f64 = 10.0;

fn key(pid: &str) -> String {
    format!("b{}/terrain", pid_number(pid).max(1))
}

/// The generated toposolid of a stored project: its id, as long as the row carries the
/// project's key (a deleted row's id may be given to the next toposolid).
fn own(m: &Model, pid: &str, head: &J) -> Result<Option<i64>, PlanError> {
    let Some(id) = head["terrain"]["id"].as_i64() else { return Ok(None) };
    let sql = "SELECT EXISTS(SELECT 1 FROM toposolid t JOIN prop p ON p.ref=t.id \
               WHERE t.id=?1 AND p.kind='toposolid' AND p.key=?2 AND CAST(p.value AS TEXT)=?3)";
    let there: bool = m.sql().query_row(sql, rusqlite::params![id, KEY_PROP, key(pid)], |r| r.get(0))?;
    Ok(there.then_some(id))
}

/// The toposolids a person made or imported, oldest first.
pub(super) fn by_hand(m: &Model) -> Result<Vec<i64>, PlanError> {
    let mut made = BTreeSet::new();
    for (pid, head) in stored(m)? {
        made.extend(own(m, &pid, &head)?);
    }
    Ok(m.toposolids()?.into_iter().map(|t| t.0).filter(|id| !made.contains(id)).collect())
}

/// The row with its points, subregions and pads.
fn hash(m: &Model, id: i64) -> Result<String, PlanError> {
    let mut h = Fnv::new();
    for sql in [
        "SELECT * FROM toposolid WHERE id=?1",
        "SELECT * FROM topo_point WHERE topo=?1 ORDER BY idx",
        "SELECT * FROM topo_region WHERE topo=?1 ORDER BY id",
        "SELECT * FROM topo_pad WHERE topo=?1 ORDER BY id",
    ] {
        feed_rows(m, sql, id, &mut h)?;
    }
    Ok(format!("{:016x}", h.0))
}

/// The brief's terrain in the model: moved by the origin, and in height so that the ground
/// floor's level on it is the elevation of the level the building stands on.
fn wanted(spec: &ProjectSpec, p: &GProject, input: &J, base: f64) -> Option<TopoSpec> {
    if input["site"]["terrain"].as_str() == Some("model") {
        return None;
    }
    let terrain = spec.site.terrain.as_ref()?;
    let (ox, oy) = spec.origin;
    let dz = base - p.site.ground_z;
    let mut boundary: Vec<(f64, f64)> = vec![];
    let points: Vec<(f64, f64, f64)> = match terrain {
        Terrain::Points(pts) => pts.iter().map(|q| (q.0 + ox, q.1 + oy, q.2 + dz)).collect(),
        Terrain::Plane { z, slope, downhill } => {
            boundary = match &spec.site.plot {
                Some(r) => r.iter().map(|q| (q.0 + ox, q.1 + oy)).collect(),
                None => {
                    let mut all: Vec<(f64, f64)> = vec![];
                    p.storeys.iter().for_each(|s| all.extend_from_slice(&s.layout.slab));
                    p.site.pads.iter().for_each(|g| all.extend_from_slice(&g.ring));
                    if all.is_empty() {
                        return None;
                    }
                    let (a, b) = footprint::bbox(&all);
                    let (x0, y0, x1, y1) = (a.0 - AROUND, a.1 - AROUND, b.0 + AROUND, b.1 + AROUND);
                    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
                }
            };
            let l = downhill.0.hypot(downhill.1);
            boundary
                .iter()
                .map(|q| {
                    let run = ((q.0 - ox) * downhill.0 + (q.1 - oy) * downhill.1) / l;
                    (q.0, q.1, *z - *slope * run + dz)
                })
                .collect()
        }
    };
    let name = if spec.lang == "ru" { "Рельеф" } else { "Terrain" };
    Some(TopoSpec {
        name: name.to_string(),
        thickness: THICKNESS,
        material: crate::topo::EARTH.to_string(),
        points,
        breaklines: vec![],
        boundary,
    })
}

/// Whether toposolid `id` and the wanted one share ground, by their boxes.
fn covered(m: &Model, id: i64, w: &TopoSpec) -> Result<bool, PlanError> {
    let there = m.toposolid(id)?;
    if there.points.is_empty() {
        return Ok(false);
    }
    let plan = |s: &TopoSpec| s.points.iter().map(|q| (q.0, q.1)).collect::<Vec<(f64, f64)>>();
    let (a, b) = footprint::bbox(&plan(&there));
    let (c, d) = footprint::bbox(&plan(w));
    Ok(a.0 < d.0 && c.0 < b.0 && a.1 < d.1 && c.1 < b.1)
}

/// Creates, changes or removes the project's toposolid; the record its head keeps.
pub(super) fn sync(
    cx: &mut CompileCx<'_>,
    out: &mut Vec<ModelStep>,
    prev: &J,
    spec: &ProjectSpec,
    p: &GProject,
    op: &ProjectOp,
    base: f64,
) -> Result<J, PlanError> {
    let want = wanted(spec, p, &op.input, base);
    let rec = prev["terrain"].clone();
    // the name is left out: a change of language alone does not touch the ground
    let shape = want.as_ref().map(|w| (&w.points, &w.boundary));
    let intent = format!("{:016x}", fnv(&format!("{shape:?}")));
    if let Some(stored_id) = rec["id"].as_i64() {
        let same = rec["intent"].as_str() == Some(intent.as_str());
        let Some(id) = own(&cx.ed.model, &op.pid, prev)? else {
            if want.is_none() {
                return Ok(J::Null);
            }
            if !same {
                skip(cx, "toposolid", stored_id, "deleted by hand after Apply: the revision does not bring it back");
            }
            return Ok(rec);
        };
        let now = hash(&cx.ed.model, id)?;
        if rec["row"].as_str() != Some(now.as_str()) {
            if want.is_none() {
                skip(cx, "toposolid", id, "changed by hand after Apply: kept although the revision removes it");
            } else if !same {
                skip(cx, "toposolid", id, "changed by hand after Apply: kept as it is, the revision would change it");
            }
            return Ok(rec);
        }
        let Some(w) = want else {
            push(cx, out, ModelStep::Delete { table: "toposolid", id })?;
            cx.declared.insert(("toposolid".to_string(), id));
            return Ok(J::Null);
        };
        if same {
            return Ok(rec);
        }
        push(cx, out, ModelStep::Tool { step: ToolStep::EditTerrain { id, spec: w }, expect: vec![] })?;
        cx.declared.insert(("toposolid".to_string(), id));
        let row = hash(&cx.ed.model, id)?;
        return Ok(json!({"id": id, "intent": intent, "row": row}));
    }
    let Some(w) = want else { return Ok(J::Null) };
    for id in by_hand(&cx.ed.model)? {
        if covered(&cx.ed.model, id, &w)? {
            skip(cx, "toposolid", id, "a terrain stands here already: the one of the brief is not made over it");
            return Ok(J::Null);
        }
    }
    let made = push(cx, out, ModelStep::Tool { step: ToolStep::AddTerrain(w), expect: vec![] })?;
    let id = *made.first().ok_or("the terrain was not built")?;
    cx.declared.insert(("toposolid".to_string(), id));
    let mark = prop("toposolid", id, KEY_PROP, Some(Value::Text(key(&op.pid))));
    push(cx, out, ModelStep::Props(vec![mark]))?;
    let row = hash(&cx.ed.model, id)?;
    Ok(json!({"id": id, "intent": intent, "row": row}))
}
