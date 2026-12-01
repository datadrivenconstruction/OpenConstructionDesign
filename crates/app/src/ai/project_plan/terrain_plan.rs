// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ground a brief describes, as a toposolid. `"model"` terrain is the person's own and is
//! never written; the generated one is kept in the project's head record, not in a slot.

use super::super::modify_plan::ToolStep;
use super::*;
use ddc_gen::project::{footprint, site::Terrain};
use ddc_geom::predicates::point_in_ring;
use ddc_geom::topo::{grade, Pad, Tin, TinInput};
use ddc_geom::{v2, v3, V2, V3};
use ddc_model::{PadSpec, TopoSpec, KEY_PROP};

type P2 = (f64, f64);
type Ground = (TopoSpec, PadSpec);

/// Thickness of the solid as the terrain tool makes it, m.
const THICKNESS: f64 = 1.0;
/// Ground shown around a building whose brief names no plot, m.
const AROUND: f64 = 10.0;
/// Cells along a floor when the ground under it is read, and the least cell, m.
const GRID: f64 = 80.0;
const GRID_MIN: f64 = 0.25;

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

/// `ring` with every edge moved out by `d`, corners mitered.
fn grown(ring: &[P2], d: f64) -> Option<Vec<P2>> {
    let r = footprint::clean(ring, true)?;
    let n = r.len();
    let out = |a: P2, b: P2| {
        let l = (b.0 - a.0).hypot(b.1 - a.1);
        ((b.1 - a.1) / l, (a.0 - b.0) / l)
    };
    let at = |i: usize| {
        let (p, q, s) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
        let (u, v) = (out(p, q), out(q, s));
        let k = d / (1.0 + u.0 * v.0 + u.1 * v.1).max(0.1);
        (q.0 + (u.0 + v.0) * k, q.1 + (u.1 + v.1) * k)
    };
    Some((0..n).map(at).collect())
}

fn ring2(r: &[P2]) -> Vec<V2> {
    r.iter().map(|q| v2(q.0, q.1)).collect()
}

/// The pad under the building, at the underside of its lowest floor, out to the outer face of
/// the walls: the ring that holds the ground floor and the basements, else their box.
/// `floor`: the thickness of that floor; on split levels the lower half decides.
fn pad(p: &GProject, base: f64, floor: f64) -> Option<PadSpec> {
    let rings: Vec<&Vec<P2>> =
        p.storeys.first().into_iter().chain(&p.basements).map(|s| &s.layout.slab).filter(|r| r.len() >= 3).collect();
    let holds = |r: &[P2]| {
        let r = ring2(r);
        rings.iter().all(|x| ring2(x).iter().all(|&q| point_in_ring(q, &r) >= 0))
    };
    let th = WallRole::Exterior.thickness();
    let around = rings.iter().filter_map(|r| grown(r, th)).find(|r| holds(r));
    let outline = match around {
        Some(r) => r,
        None => {
            let all: Vec<P2> = rings.iter().flat_map(|r| r.iter().copied()).collect();
            if all.is_empty() {
                return None;
            }
            let (a, b) = footprint::bbox(&all);
            vec![(a.0 - th, a.1 - th), (b.0 + th, a.1 - th), (b.0 + th, b.1 + th), (a.0 - th, b.1 + th)]
        }
    };
    let low = p.basements.iter().map(|s| s.elevation).fold(0.0, f64::min);
    let drop = p.site.split.as_ref().map_or(0.0, |sp| sp.drop);
    Some(PadSpec {
        topo: 0,
        name: "Pad".to_string(),
        elevation: base + low - drop - floor,
        slope: 0.0,
        thickness: 0.0,
        material: crate::topo::EARTH.to_string(),
        outline,
    })
}

/// Whether the ground with its pad, built as the model builds it, stays under every floor of
/// the building: read on a grid over each storey.
fn clear(t: &TopoSpec, pad: &PadSpec, p: &GProject, base: f64) -> bool {
    let points: Vec<V3> = t.points.iter().map(|q| v3(q.0, q.1, q.2)).collect();
    let edge = ring2(&t.boundary);
    let input = TinInput {
        points: &points,
        boundary: (edge.len() >= 3).then_some(edge.as_slice()),
        ..TinInput::default()
    };
    let Ok(tin) = Tin::build(&input) else { return false };
    let cut = Pad { outline: ring2(&pad.outline), z: pad.elevation, slope: pad.slope };
    let Ok(g) = grade(&tin, &[cut]) else { return false };
    let drop = p.site.split.as_ref().map_or(0.0, |sp| sp.drop);
    // the basements lie in the ground: only the pad they stand on is asked for
    let floors = p.storeys.iter().map(|s| (s, base + s.elevation - drop));
    let floors = floors.chain(p.basements.iter().map(|s| (s, base + s.elevation - drop)));
    for (s, z) in floors.filter(|f| f.0.layout.slab.len() >= 3) {
        let ring = ring2(&s.layout.slab);
        let (a, b) = footprint::bbox(&s.layout.slab);
        let step = ((b.0 - a.0).max(b.1 - a.1) / GRID).max(GRID_MIN);
        let (nx, ny) = (((b.0 - a.0) / step).ceil() as usize, ((b.1 - a.1) / step).ceil() as usize);
        for i in 0..nx {
            for j in 0..ny {
                let q = v2(a.0 + (i as f64 + 0.5) * step, a.1 + (j as f64 + 0.5) * step);
                if point_in_ring(q, &ring) > 0 && g.tin.z_at(q).is_some_and(|h| h > z + 1e-6) {
                    return false;
                }
            }
        }
        if ring.iter().any(|&q| g.tin.z_at(q).is_some_and(|h| h > z + 1e-6)) {
            return false;
        }
    }
    true
}

/// The brief's terrain in the model with the pad under the building: moved by the origin, and
/// in height so that the ground floor's level on it is the elevation of the level the building
/// stands on. A plane ends at the plot; past it when the pad needs the room. `Ok(None)`: the
/// brief gives none; `Err`: the ground cannot be kept out of the building.
fn wanted(spec: &ProjectSpec, p: &GProject, input: &J, base: f64, floor: f64) -> Result<Option<Ground>, ()> {
    if input["site"]["terrain"].as_str() == Some("model") {
        return Ok(None);
    }
    let Some(terrain) = spec.site.terrain.as_ref() else { return Ok(None) };
    let pad = pad(p, base, floor).ok_or(())?;
    let (ox, oy) = spec.origin;
    let dz = base - p.site.ground_z;
    let name = if spec.lang == "ru" { "Рельеф" } else { "Terrain" };
    let solid = |points: Vec<(f64, f64, f64)>, boundary: Vec<P2>| TopoSpec {
        name: name.to_string(),
        thickness: THICKNESS,
        material: crate::topo::EARTH.to_string(),
        points,
        breaklines: vec![],
        boundary,
    };
    let tries: Vec<TopoSpec> = match terrain {
        Terrain::Points(pts) => vec![solid(pts.iter().map(|q| (q.0 + ox, q.1 + oy, q.2 + dz)).collect(), vec![])],
        Terrain::Plane { z, slope, downhill } => {
            let mut all: Vec<P2> = pad.outline.clone();
            p.storeys.iter().for_each(|s| all.extend_from_slice(&s.layout.slab));
            let plot: Option<Vec<P2>> =
                spec.site.plot.as_ref().map(|r| r.iter().map(|q| (q.0 + ox, q.1 + oy)).collect());
            all.extend(plot.iter().flatten().copied());
            let (a, b) = footprint::bbox(&all);
            let (x0, y0, x1, y1) = (a.0 - AROUND, a.1 - AROUND, b.0 + AROUND, b.1 + AROUND);
            let wide = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
            let in_plot = |r: &Vec<P2>| {
                let edge = ring2(r);
                ring2(&pad.outline).iter().all(|&q| point_in_ring(q, &edge) > 0)
            };
            let l = downhill.0.hypot(downhill.1);
            let at = |q: &P2| {
                let run = ((q.0 - ox) * downhill.0 + (q.1 - oy) * downhill.1) / l;
                (q.0, q.1, *z - *slope * run + dz)
            };
            plot.filter(in_plot)
                .into_iter()
                .chain(std::iter::once(wide))
                .map(|ring| solid(ring.iter().map(at).collect(), ring))
                .collect()
        }
    };
    tries.into_iter().find(|t| clear(t, &pad, p, base)).map(|t| Some((t, pad))).ok_or(())
}

/// Whether the brief names another ground than the stored one. Compared as read, so a brief
/// rewritten with the same values is the same ground.
fn terrain_changed(prev: &J, spec: &ProjectSpec, input: &J) -> bool {
    let (old, new) = (&prev["input"]["site"]["terrain"], &input["site"]["terrain"]);
    if old == new {
        return false;
    }
    match project::parse_spec(&prev["input"]) {
        Ok(was) => was.site.terrain != spec.site.terrain,
        Err(_) => true,
    }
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
    floor: f64,
) -> Result<J, PlanError> {
    let rec = prev["terrain"].clone();
    // a project stored without a terrain gets one only from a revision that changes the brief's
    if prev.is_object() && rec["id"].is_null() && !terrain_changed(prev, spec, &op.input) {
        return Ok(J::Null);
    }
    let base = elevation_of(cx, op.level)?;
    let Ok(want) = wanted(spec, p, &op.input, base, floor) else {
        let id = own(&cx.ed.model, &op.pid, prev)?.unwrap_or(0);
        skip(cx, "toposolid", id, "the ground of the brief cannot be kept out of the building: not made or changed");
        return Ok(rec);
    };
    // the name is left out: a change of language alone does not touch the ground
    let shape = want.as_ref().map(|(t, pad)| (&t.points, &t.boundary, pad));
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
        let Some((t, mut pad)) = want else {
            let pads = cx.ed.model.pads(id)?;
            push(cx, out, ModelStep::Delete { table: "toposolid", id })?;
            cx.declared.extend(pads.into_iter().map(|x| ("topo_pad".to_string(), x.0)));
            cx.declared.insert(("toposolid".to_string(), id));
            return Ok(J::Null);
        };
        if same {
            return Ok(rec);
        }
        push(cx, out, ModelStep::Tool { step: ToolStep::EditTerrain { id, spec: t }, expect: vec![] })?;
        pad.topo = id;
        let Some(old) = cx.ed.model.pads(id)?.first().map(|x| x.0) else {
            return Err("the terrain lost its pad".into());
        };
        push(cx, out, ModelStep::Tool { step: ToolStep::EditPad { id: old, spec: pad }, expect: vec![] })?;
        cx.declared.insert(("topo_pad".to_string(), old));
        cx.declared.insert(("toposolid".to_string(), id));
        let row = hash(&cx.ed.model, id)?;
        return Ok(json!({"id": id, "intent": intent, "row": row}));
    }
    let Some((t, mut pad)) = want else { return Ok(J::Null) };
    for id in by_hand(&cx.ed.model)? {
        if covered(&cx.ed.model, id, &t)? {
            skip(cx, "toposolid", id, "a terrain stands here already: the one of the brief is not made over it");
            return Ok(J::Null);
        }
    }
    let made = push(cx, out, ModelStep::Tool { step: ToolStep::AddTerrain(t), expect: vec![] })?;
    let id = *made.first().ok_or("the terrain was not built")?;
    cx.declared.insert(("toposolid".to_string(), id));
    pad.topo = id;
    let pads = push(cx, out, ModelStep::Tool { step: ToolStep::AddPad(pad), expect: vec![] })?;
    cx.declared.extend(pads.into_iter().map(|k| ("topo_pad".to_string(), k)));
    let mark = prop("toposolid", id, KEY_PROP, Some(Value::Text(key(&op.pid))));
    push(cx, out, ModelStep::Props(vec![mark]))?;
    let row = hash(&cx.ed.model, id)?;
    Ok(json!({"id": id, "intent": intent, "row": row}))
}
