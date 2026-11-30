// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The stored runs a revision keeps: exactly as they are, or moved in place with their ids.
//! The stored side is read before the revision moves any component.

use super::{row_hash, CompileCx, PlanError, Rec, Sync};
use ddc_gen::project::rematch::{rematch, Port, Run};
use ddc_model::{MepBuild, Model, RunSpec, SysRef};
use std::collections::{BTreeMap, BTreeSet};

/// The networks of the project as they stood before the revision.
#[derive(Default)]
pub(super) struct Before {
    runs: BTreeMap<i64, RunSpec>,
    systems: BTreeMap<i64, String>,
    ports: Vec<Port>,
}

pub(super) fn capture(cx: &mut CompileCx<'_>, recs: &BTreeMap<u32, Rec>) -> Result<Before, PlanError> {
    let mut b = Before::default();
    let stored: BTreeSet<i64> = recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect();
    if stored.is_empty() {
        return Ok(b);
    }
    cx.ed.model.settle_derived()?;
    cx.ed.model.hold_derived();
    let m = &cx.ed.model;
    let there: BTreeSet<i64> = m.mep_runs(None)?.into_iter().collect();
    for id in stored.intersection(&there) {
        b.runs.insert(*id, m.mep_run(*id)?);
    }
    b.systems = m.mep_systems()?.into_iter().map(|s| (s.id, s.name)).collect();
    b.ports = ports(m, recs)?;
    Ok(b)
}

/// The connectors of the project's components as they stand now.
fn ports(m: &Model, recs: &BTreeMap<u32, Rec>) -> Result<Vec<Port>, PlanError> {
    let own: BTreeSet<i64> = recs.values().filter(|r| r.table == "comp").map(|r| r.id).collect();
    let mut of: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    let mut out = vec![];
    for p in m.component_ports(None)? {
        if !own.contains(&p.comp) {
            continue;
        }
        let (level, ctype) = match of.get(&p.comp) {
            Some(x) => *x,
            None => {
                let c = m.component(p.comp)?;
                of.insert(p.comp, (c.level, c.ctype));
                (c.level, c.ctype)
            }
        };
        out.push(Port {
            group: level.to_string(),
            kind: format!("{ctype} {}", p.name),
            key: format!("{} {}", p.comp, p.name),
            at: p.at,
        });
    }
    Ok(out)
}

fn class(system: &str, s: &RunSpec) -> String {
    format!("{}|{system}|{:?}|{:?}|{:?}|{:?}", s.level, s.section.domain, s.section.shape, s.material, s.dn)
}

/// For every run of the build, the stored record it is; `keys` are the intents of the runs.
pub(super) fn match_runs(
    cx: &mut CompileCx<'_>,
    sy: &Sync,
    prev: &[(u32, Rec)],
    build: &MepBuild,
    keys: &[u64],
) -> Result<Vec<Option<usize>>, PlanError> {
    let none = String::new();
    let (mut at, mut old) = (vec![], vec![]);
    for (k, (_, r)) in prev.iter().enumerate().filter(|(_, p)| p.1.table == "mep_run") {
        let Some(s) = sy.before.runs.get(&r.id) else { continue };
        let Some(now) = row_hash(&cx.ed.model, &r.table, r.id)? else { continue };
        at.push(k);
        old.push(Run {
            class: class(sy.before.systems.get(&s.system).unwrap_or(&none), s),
            spec: r.intent,
            points: s.points.clone(),
            held: now != r.row,
        });
    }
    let new: Vec<Run> = build
        .runs
        .iter()
        .zip(keys)
        .map(|((sys, s), key)| {
            let name = match sys {
                SysRef::New(i) => build.systems.get(*i).map_or(&none, |x| &x.0),
                SysRef::Id(i) => sy.before.systems.get(i).unwrap_or(&none),
            };
            Run { class: class(name, s), spec: *key, points: s.points.clone(), held: false }
        })
        .collect();
    let specs = |runs: &[Run]| {
        let mut v: Vec<u64> = runs.iter().filter(|r| !r.held).map(|r| r.spec).collect();
        v.sort_unstable();
        v
    };
    // an unchanged network, or a first one, needs no connectors
    let now = if old.is_empty() || specs(&old) == specs(&new) {
        vec![]
    } else {
        cx.ed.model.settle_derived()?;
        cx.ed.model.hold_derived();
        ports(&cx.ed.model, &sy.recs)?
    };
    let got = rematch(&old, &sy.before.ports, &new, &now);
    Ok(got.into_iter().map(|i| i.map(|i| at[i])).collect())
}

/// Records the runs of `got`: an unchanged one as it is, a moved one under its new intent. The
/// moved ones are returned for the build to write in place.
pub(super) fn keep_runs(
    cx: &mut CompileCx<'_>,
    sy: &mut Sync,
    prev: &[(u32, Rec)],
    got: &[Option<usize>],
    build: &MepBuild,
    keys: &[u64],
) -> Vec<(i64, SysRef, RunSpec)> {
    let mut moved = vec![];
    for (i, k) in got.iter().enumerate() {
        let Some((rel, r)) = k.map(|k| &prev[k]) else { continue };
        if r.intent == keys[i] {
            sy.recs.insert(*rel, r.clone());
            continue;
        }
        let (sys, spec) = &build.runs[i];
        moved.push((r.id, *sys, spec.clone()));
        cx.declared.insert((r.table.clone(), r.id));
        let rec = Rec { table: r.table.clone(), id: r.id, intent: keys[i], row: 0 };
        sy.recs.insert(*rel, rec);
        sy.fresh.insert(*rel);
    }
    moved
}
