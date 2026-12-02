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

/// Whether the project's family of this name hangs on a wall.
fn wall_hosted(m: &ddc_model::Model, name: &str) -> bool {
    use ddc_geom::component::{Family, Hosting};
    super::super::fam_tools::project_def(m, name)
        .and_then(|d| Family::parse(&d).ok())
        .is_some_and(|f| f.hosting == Hosting::Wall)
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

/// The project, the model levels, the fixture counts and the wall ids of [`staged`].
pub type Staged = (GProject, Vec<i64>, Vec<usize>, Vec<Vec<i64>>);

/// The model read back with the stages run on it: the project, each storey's model level
/// (storeys, then basements) and how many fixtures each storey had before the stages.
pub fn staged(m: &Model, input: &J, skip: &BTreeSet<i64>) -> Result<Staged, String> {
    let systems = systems_of(input)?;
    let mut i = gen_import::import_except(m, skip)?;
    let p = &mut i.project;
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
    Ok((i.project, i.levels, had, i.walls))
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
    let (p, levels, had, walls) = staged(&cx.ed.model, &op.input, &own).map_err(PlanError)?;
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
    let mut on_wall: BTreeMap<&'static str, bool> = BTreeMap::new();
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
        let mut g = vec![];
        for (i, (f, t)) in new.iter().zip(types).enumerate() {
            let rel = slots::fixture_base(block) + (had[k] + i) as u32;
            asked.insert(rel);
            // a wall-hosted family stands on its wall: along it, off its axis, turned from it;
            // a floor family beside a wall keeps its plan point
            let hosted = *on_wall.entry(f.family).or_insert_with(|| wall_hosted(&cx.ed.model, f.family));
            let on = f
                .wall
                .filter(|_| hosted)
                .and_then(|w| Some((s.layout.walls.get(w)?, *walls.get(k)?.get(w)?)));
            let (at, rotation, host) = match on {
                Some((w, id)) => {
                    let along = w.along(f.at);
                    let (o, (tx, ty)) = (w.at(along), w.tangent(along));
                    let (px, py) = (f.at.0 - o.0, f.at.1 - o.1);
                    ((along, py * tx - px * ty, f.z), f.rotation - ty.atan2(tx), Some(type_ref("wall", id)))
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
    sync_added(cx, out, &mut sy, &p, &levels, &walls)?;
    for rel in sy.fresh.clone() {
        if let Some(r) = sy.recs.get_mut(&rel) {
            r.row = row_hash(&cx.ed.model, &r.table, r.id)?.unwrap_or(0);
        }
    }
    let head = json!({"input": op.input});
    push(cx, out, ModelStep::Props(recipe_props(&sy, &op.pid, &head)))?;
    Ok(())
}
