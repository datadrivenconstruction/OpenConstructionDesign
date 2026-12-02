// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Systems of the generator on the open model, however it was made: the model is read back as
//! plan semantics, the stages run on it, and the fixtures and networks they give are written
//! in the slots of a project and recorded like a project's elements. A later run reads the
//! model without them and brings them to what the stages give now, keeping their ids.

use super::*;
use ddc_gen::project::on_model;

/// Id of the stored services of a model: one record, so a run again revises it in place.
pub const SERVICES_ID: &str = "S1";
/// Key suffix of the stored services head, apart from the projects' `spec`.
pub(super) const HEAD: &str = "services";

#[derive(Clone, Debug)]
pub struct ServicesOp {
    /// `{systems, rules}` as the tool was called.
    pub input: J,
    pub slot0: u32,
    pub pid: String,
}

/// The systems of an input, checked against what the stages take.
pub fn systems_of(input: &J) -> Result<Vec<String>, String> {
    let all = input["systems"].as_array().ok_or("systems: a list such as [\"sprinkler\", \"furnish\"]")?;
    let mut out = vec![];
    for s in all {
        let s = s.as_str().ok_or("systems: names as text")?;
        if !on_model::SYSTEMS.contains(&s) {
            return Err(format!("unknown system {s}; known: {}", on_model::SYSTEMS.join(", ")));
        }
        if !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    }
    if out.is_empty() {
        return Err("systems: name at least one".into());
    }
    Ok(out)
}

/// The model read back with the stages run on it: the project, each storey's model level
/// (storeys, then basements) and how many fixtures each storey had before the stages.
pub fn staged(m: &Model, input: &J, skip: &BTreeSet<i64>) -> Result<(GProject, Vec<i64>, Vec<usize>), String> {
    let systems = systems_of(input)?;
    let cuts = Cuts::of(&load(m, SERVICES_ID).map_err(|e| e.0)?.head);
    let mut i = gen_import::import_except(m, skip, &cuts.voids)?;
    let p = &mut i.project;
    // the holes cut for these services' own runs are not holes of the building
    for (s, level) in p.storeys.iter_mut().chain(p.basements.iter_mut()).zip(&i.levels) {
        let own: Vec<_> = cuts.holes.iter().filter(|h| h.0 == *level).collect();
        s.layout.slab_holes.retain(|r| !own.iter().any(|h| near_ring(r, (h.1, h.2))));
    }
    let mut brief = json!({
        "typology": i.typology,
        "floors": p.storeys.len().max(1),
        "mep_auto": true,
        "sprinklers": true,
    });
    if !p.basements.is_empty() {
        brief["basements"] = json!(p.basements.len());
    }
    if input["rules"].is_object() {
        brief["rules"] = input["rules"].clone();
    }
    let spec = project::parse_spec(&brief).map_err(|e| e.to_string())?;
    // the stages work from the ground storey's floor; the levels keep their elevations
    let e0 = p.storeys.first().map_or(0.0, |s| s.elevation);
    for s in p.storeys.iter_mut().chain(p.basements.iter_mut()) {
        s.elevation -= e0;
    }
    p.roof.elevation -= e0;
    let had: Vec<usize> = p.storeys.iter().chain(&p.basements).map(|s| s.layout.fixtures.len()).collect();
    on_model::add_services(&spec, p, &systems)?;
    Ok((i.project, i.levels, had))
}

/// Components the stored services placed.
pub fn placed(m: &Model) -> Result<BTreeSet<i64>, PlanError> {
    Ok(load(m, SERVICES_ID)?.recs.values().filter(|r| r.table == "comp").map(|r| r.id).collect())
}

/// The stored services as one plan item: the components and networks of the stages brought in
/// place, the rest of the model as it is.
pub fn compile(cx: &mut CompileCx<'_>, op: &ServicesOp, out: &mut Vec<ModelStep>) -> Result<(), PlanError> {
    let prev = load(&cx.ed.model, &op.pid)?;
    let own: BTreeSet<i64> = prev.recs.values().filter(|r| r.table == "comp").map(|r| r.id).collect();
    let (p, levels, had) = staged(&cx.ed.model, &op.input, &own).map_err(PlanError)?;
    let prev_head = prev.head.clone();
    let mut sy = Sync {
        slot0: op.slot0,
        prev,
        recs: BTreeMap::new(),
        fresh: BTreeSet::new(),
        roles: BTreeMap::new(),
        sem: BTreeMap::new(),
        opens: BTreeMap::new(),
        fires: BTreeMap::new(),
        door_fires: BTreeMap::new(),
        given: BTreeSet::new(),
        ports: BTreeMap::new(),
        storeys: BTreeMap::new(),
    };
    let n = p.storeys.len();
    sy.storeys.extend(levels.iter().enumerate().map(|(k, id)| (*id, k.to_string())));
    let mut fam_types = BTreeMap::new();
    let mut groups = vec![];
    let mut asked = BTreeSet::new();
    for (k, s) in p.storeys.iter().chain(&p.basements).enumerate() {
        let block = if k < n { slots::storey_block(k, p.basements.len()) } else { slots::basement_block(k - n) };
        let new = &s.layout.fixtures[had[k]..];
        if s.layout.fixtures.len() > slots::FIXTURES_MAX as usize {
            return Err(PlanError(format!(
                "{} fixtures on {}; at most {}",
                s.layout.fixtures.len(),
                s.name,
                slots::FIXTURES_MAX
            )));
        }
        let only = ddc_gen::GLayout { fixtures: new.to_vec(), ..Default::default() };
        let types = fixture_types(cx, out, &mut fam_types, &only)?;
        // the import lists a level's walls by id, so a fixture's wall index names a model wall
        let mut st = cx.ed.model.sql().prepare("SELECT id FROM wall WHERE level=?1 ORDER BY id").map_err(|e| PlanError(e.to_string()))?;
        let wall_ids: Vec<i64> = st
            .query_map(rusqlite::params![levels[k]], |r| r.get(0))
            .and_then(|r| r.collect())
            .map_err(|e| PlanError(e.to_string()))?;
        drop(st);
        let mut g = vec![];
        for (i, (f, t)) in new.iter().zip(types).enumerate() {
            let rel = slots::fixture_base(block) + (had[k] + i) as u32;
            asked.insert(rel);
            let hosted = f.wall.and_then(|w| Some((s.layout.walls.get(w)?, *wall_ids.get(w)?)));
            let (at, rotation, host) = match hosted {
                // a hosted family takes its point along the wall axis and its turn off the wall
                Some((w, id)) => {
                    let along = w.along(f.at);
                    let (o, (tx, ty)) = (w.at(along), w.tangent(along));
                    let (px, py) = (f.at.0 - o.0, f.at.1 - o.1);
                    ((along, py * tx - px * ty, 0.0), f.rotation - ty.atan2(tx), Some(type_ref("wall", id)))
                }
                None => ((f.at.0, f.at.1, f.z), f.rotation, None),
            };
            g.push(Want {
                rel,
                table: "comp",
                elem: NewElem::Comp {
                    level: levels[k],
                    ctype: type_ref("comp_type", t),
                    at,
                    rotation,
                    host,
                    scale: f.scale,
                    min_clear: f.min_clear,
                },
                role: None,
                wall_rel: None,
            });
        }
        groups.push(g);
    }
    delete_gone(cx, out, &mut sy, &asked)?;
    for g in groups {
        sync_group(cx, out, &mut sy, g)?;
    }
    sync_services(cx, out, &mut sy, &p, &levels)?;
    let mut cuts = Cuts::of(&prev_head);
    cut_openings(cx, out, &sy, &mut cuts)?;
    for rel in sy.fresh.clone() {
        if let Some(r) = sy.recs.get_mut(&rel) {
            r.row = row_hash(&cx.ed.model, &r.table, r.id)?.unwrap_or(0);
        }
    }
    let head = json!({"input": op.input, "voids": cuts.voids, "holes": cuts.holes});
    let mut props = recipe_props(&sy, &op.pid, &head);
    // an equal head written again takes a new row id, so it would read as a change
    if prev_head == head {
        props.remove(0);
    }
    if !props.is_empty() {
        push(cx, out, ModelStep::Props(props))?;
    }
    Ok(())
}

/// Clearance around a run in the opening cut for it, m: the one the clash check's fix uses.
const OPENING_GAP: f64 = 0.05;

/// Voids in walls and holes in slabs where the runs of these services cross them. A crossing
/// already open is no clash, so a later run cuts nothing again.
fn cut_openings(cx: &mut CompileCx<'_>, out: &mut Vec<ModelStep>, sy: &Sync, cuts: &mut Cuts) -> Result<(), PlanError> {
    use ddc_model::{ClashItem, ClashParams, ClashSide, ClashStatus};
    let own: BTreeSet<i64> = sy.recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect();
    let p = ClashParams {
        a: ClashSide::cats(&["duct", "pipe", "tray", "conduit"]),
        b: ClashSide::cats(&["wall", "slab"]),
        ..ClashParams::default()
    };
    if own.is_empty() {
        return Ok(());
    }
    cx.ed.model.settle_derived()?;
    for h in cx.ed.model.clash_find(&p)? {
        if !own.contains(&h.a.1) {
            continue;
        }
        let item = ClashItem {
            test: p.test_key(),
            a: h.a.clone(),
            b: h.b.clone(),
            status: ClashStatus::New,
            comment: String::new(),
            volume: h.volume,
            lo: h.lo,
            hi: h.hi,
            level: h.level,
            present: true,
            first_run: 0,
            last_run: 0,
        };
        // a crossing without room for a sleeve stays a finding of the clash check
        if let Ok(fix) = cx.ed.model.clash_fix_sleeve(&item, OPENING_GAP) {
            let top = |cx: &CompileCx<'_>| {
                cx.ed.model.sql().query_row("SELECT COALESCE(MAX(id), 0) FROM opening", [], |r| r.get::<_, i64>(0))
            };
            let was = top(cx)?;
            if let ddc_model::ClashFix::SlabHole { slab, holes, .. } = &fix {
                let level = cx.ed.model.sql().query_row("SELECT level FROM slab WHERE id=?1", [slab], |r| r.get(0))?;
                // the new ring is the last one
                if let Some(r) = holes.last() {
                    let n = r.len().max(1) as f64;
                    let sum = r.iter().fold((0.0, 0.0), |a, q| (a.0 + q.0, a.1 + q.1));
                    cuts.holes.push((level, mm(sum.0 / n), mm(sum.1 / n)));
                }
            }
            push(cx, out, ModelStep::ClashFix(fix))?;
            cuts.voids.extend(was + 1..=top(cx)?);
        }
    }
    cx.ed.model.hold_derived();
    Ok(())
}

/// What the services cut for their runs: wall openings by id, slab holes by level and centre in
/// whole mm, which a stored record gives back exactly.
#[derive(Default)]
struct Cuts {
    voids: BTreeSet<i64>,
    holes: Vec<(i64, i64, i64)>,
}

impl Cuts {
    fn of(head: &J) -> Cuts {
        Cuts {
            voids: serde_json::from_value(head["voids"].clone()).unwrap_or_default(),
            holes: serde_json::from_value(head["holes"].clone()).unwrap_or_default(),
        }
    }
}

/// Whether `r` is the ring with centre `c`.
fn near_ring(r: &[(f64, f64)], c: (i64, i64)) -> bool {
    let n = r.len().max(1) as f64;
    let sum = r.iter().fold((0.0, 0.0), |a, q| (a.0 + q.0, a.1 + q.1));
    (mm(sum.0 / n) - c.0).abs() <= 1 && (mm(sum.1 / n) - c.1).abs() <= 1
}

fn mm(v: f64) -> i64 {
    (v * 1000.0).round() as i64
}
