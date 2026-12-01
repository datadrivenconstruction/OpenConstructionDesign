// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A network of the project brought to the plan in place: every planned run is paired with the
//! stored run it is (`same`), which is written over and keeps its id and all that hangs on it.
//! Only runs nothing paired with are deleted, only planned runs without a pair are built.

use super::same::{pair, One, P3};
use super::*;
use ddc_model::{MepBuild, RunSpec, SysRef};
use std::collections::HashMap;
use std::ops::Range;

/// How near an end of a run is the connector it serves, m.
const AT_PORT: f64 = 0.01;

/// Runs of other systems, levels and domains never stand in each other's place. A run of the
/// roof level is compared in the roof's own frame: the roof moves as floors come and go.
fn class(system: &str, s: &RunSpec, roof: Option<(i64, f64)>) -> String {
    let domain = s.section.domain.name();
    match roof {
        Some(r) if r.0 == s.level => format!("{system}|roof|{domain}"),
        _ => format!("{system}|{}|{domain}", s.level),
    }
}

/// The route as the matcher compares it, see [`class`].
fn place(s: &RunSpec, roof: Option<(i64, f64)>) -> Vec<P3> {
    let z = roof.filter(|r| r.0 == s.level).map_or(0.0, |r| r.1);
    s.points.iter().map(|p| (p.0, p.1, p.2 - z)).collect()
}

fn near(a: P3, b: P3) -> bool {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2) < AT_PORT * AT_PORT
}

/// What a run is besides its place: its class, whether it is a riser, and the connectors its
/// ends serve. A run that serves none has no key.
fn key(system: &str, s: &RunSpec, ports: &[(i64, &str, P3)], roof: Option<(i64, f64)>) -> Option<u64> {
    let ends = [*s.points.first()?, *s.points.last()?];
    let mut serves: Vec<String> = ports
        .iter()
        .filter(|p| ends.iter().any(|e| near(*e, p.2)))
        .map(|p| format!("{}:{}", p.0, p.1))
        .collect();
    if serves.is_empty() {
        return None;
    }
    serves.sort();
    let riser = s.points.iter().all(|p| (p.0 - ends[0].0).hypot(p.1 - ends[0].1) < AT_PORT);
    Some(fnv(&format!("{}|{riser}|{}", class(system, s, roof), serves.join(","))))
}

/// Where the connectors of the linked components are, read once per compile.
fn read_ports(cx: &CompileCx<'_>, sy: &mut Sync, links: &[(i64, String, SysRef)]) -> Result<(), PlanError> {
    for comp in links.iter().map(|l| l.0).collect::<BTreeSet<i64>>() {
        if sy.ports.contains_key(&comp) {
            continue;
        }
        let at = cx.ed.model.component_ports(Some(comp))?;
        sy.ports.insert(comp, at.into_iter().map(|p| (p.name, p.at)).collect());
    }
    Ok(())
}

/// The links a build has to write: of the components new in this step, and of the others where
/// the connector is on a system of this network that is no longer its own. What a person
/// disconnected or joined to another system stays.
fn open_links(
    cx: &CompileCx<'_>,
    sy: &Sync,
    build: &MepBuild,
    mine: &BTreeSet<i64>,
) -> Result<Vec<(i64, String, SysRef)>, PlanError> {
    let m = &cx.ed.model;
    let have = m.mep_systems()?;
    let id_of = |r: SysRef| match r {
        SysRef::Id(i) => Some(i),
        SysRef::New(k) => build.systems.get(k).and_then(|s| have.iter().find(|h| h.name == s.0)).map(|h| h.id),
    };
    let comps = sy.prev.recs.values().filter(|r| r.table == "comp");
    let stood: BTreeSet<i64> = comps.map(|r| r.id).filter(|id| !sy.made.contains(id)).collect();
    let mut st = m.sql().prepare_cached("SELECT system FROM mep_port WHERE comp=?1 AND connector=?2")?;
    let mut out = vec![];
    for l in &build.links {
        if stood.contains(&l.0) {
            let mut rows = st.query(rusqlite::params![l.0, l.1])?;
            let now: Option<i64> = match rows.next()? {
                Some(r) => r.get(0)?,
                None => None,
            };
            if !now.is_some_and(|s| mine.contains(&s) && id_of(l.2) != Some(s)) {
                continue;
            }
        }
        out.push(l.clone());
    }
    Ok(out)
}

/// Brings the runs stored in `at` and the circuits stored in `circ_at` to `build`.
pub(super) fn sync(
    cx: &mut CompileCx<'_>,
    out: &mut Vec<ModelStep>,
    sy: &mut Sync,
    at: Range<u32>,
    circ_at: Range<u32>,
    build: MepBuild,
    what: &str,
) -> Result<(), PlanError> {
    let full = || PlanError(format!("the {what} are larger than their slot block"));
    if build.runs.len() > at.len() || build.circuits.len() > circ_at.len() {
        return Err(full());
    }
    let stored = |sy: &Sync, r: &Range<u32>, table: &str| -> Vec<(u32, Rec)> {
        sy.prev.recs.range(r.clone()).filter(|x| x.1.table == table).map(|(k, x)| (*k, x.clone())).collect()
    };
    let old_circs = stored(&*sy, &circ_at, "elec_circuit");
    // a run that is gone (deleted by hand, or with what carried it) is planned anew
    let mut old_runs: Vec<(u32, Rec, RunSpec)> = vec![];
    for (rel, r) in stored(&*sy, &at, "mep_run") {
        if !sy.taken(&r) && row_hash(&cx.ed.model, &r.table, r.id)?.is_some() {
            let s = cx.ed.model.mep_run(r.id)?;
            old_runs.push((rel, r, s));
        }
    }
    if old_runs.is_empty() && old_circs.is_empty() && build.is_empty() {
        return Ok(());
    }
    // the connectors and the links read the components: settle what the item holds back
    cx.ed.model.settle_derived()?;
    cx.ed.model.hold_derived();
    read_ports(cx, sy, &build.links)?;
    let names: BTreeMap<i64, String> = cx.ed.model.mep_systems()?.into_iter().map(|s| (s.id, s.name)).collect();
    let sys_name = |r: SysRef| -> String {
        match r {
            SysRef::Id(i) => names.get(&i).cloned().unwrap_or_default(),
            SysRef::New(k) => build.systems.get(k).map(|s| s.0.clone()).unwrap_or_default(),
        }
    };
    let mut ports: HashMap<SysRef, Vec<(i64, &str, P3)>> = HashMap::new();
    for (comp, name, sys) in &build.links {
        for p in sy.ports.get(comp).into_iter().flatten().filter(|p| p.0 == *name) {
            ports.entry(*sys).or_default().push((*comp, name.as_str(), p.1));
        }
    }
    let (roof_was, roof) = (sy.roof_was, sy.roof);
    // both sides as the model stores a run
    let specs: Vec<RunSpec> = build.runs.iter().map(|r| r.1.stored()).collect();
    let new: Vec<One> = build
        .runs
        .iter()
        .zip(&specs)
        .map(|(r, s)| {
            let name = sys_name(r.0);
            One {
                intent: fnv(&format!("{r:?}")),
                key: key(&name, s, ports.get(&r.0).map_or(&[][..], Vec::as_slice), roof),
                class: class(&name, s, roof),
                points: place(s, roof),
            }
        })
        .collect();
    let old: Vec<One> = old_runs
        .iter()
        .map(|(_, r, s)| One {
            intent: r.intent,
            key: r.key,
            class: class(names.get(&s.system).map_or("", String::as_str), s, roof_was),
            points: place(s, roof_was),
        })
        .collect();
    let mine: BTreeSet<i64> = old_runs.iter().map(|x| x.2.system).collect();
    let of = pair(&old, &new);
    let paired: BTreeSet<usize> = of.iter().flatten().copied().collect();
    let (mut made, mut over) = (vec![], vec![]);
    for (j, i) in of.iter().enumerate() {
        let Some((rel, r, was)) = i.map(|i| &old_runs[i]) else {
            made.push(j);
            continue;
        };
        if sy.row_before(r) != Some(r.row) {
            if new[j].intent != r.intent {
                let why = "changed by hand after Apply: kept as it is, the revision would change it";
                skip(cx, &r.table, r.id, why);
            }
            sy.recs.insert(*rel, r.clone());
            continue;
        }
        let same_system = names.get(&was.system).is_some_and(|n| *n == sys_name(build.runs[j].0));
        let rec = Rec { intent: new[j].intent, key: new[j].key, ..r.clone() };
        if !same_system || *was != (RunSpec { system: was.system, ..specs[j].clone() }) {
            over.push((j, *rel, rec));
        } else {
            // a row an earlier part of this step touched is hashed again
            if row_hash(&cx.ed.model, &rec.table, rec.id)? != Some(rec.row) {
                sy.fresh.insert(*rel);
            }
            sy.recs.insert(*rel, rec);
        }
    }
    let mut gone: Vec<(u32, Rec)> = vec![];
    // a circuit is kept when its intent and its row are the stored ones
    let intents: Vec<u64> = build.circuits.iter().map(|c| fnv(&format!("{c:?}"))).collect();
    let mut open = vec![true; intents.len()];
    for (rel, r) in old_circs {
        let same = sy.row_before(&r) == Some(r.row) && row_hash(&cx.ed.model, &r.table, r.id)? == Some(r.row);
        match (0..intents.len()).find(|&i| same && open[i] && intents[i] == r.intent) {
            Some(i) => {
                open[i] = false;
                sy.recs.insert(rel, r);
            }
            None => gone.push((rel, r)),
        }
    }
    let left = old_runs.iter().enumerate().filter(|(i, _)| !paired.contains(i));
    gone.extend(left.map(|(_, x)| (x.0, x.1.clone())));
    for (rel, r) in gone {
        delete_unpaired(cx, out, sy, rel, r)?;
    }
    let mut part = MepBuild {
        systems: build.systems.clone(),
        sleeves: build.sleeves.clone(),
        holes: build.holes.clone(),
        ..MepBuild::default()
    };
    for (j, _, rec) in &over {
        part.standing.insert(part.runs.len(), rec.id);
        part.runs.push(build.runs[*j].clone());
    }
    part.runs.extend(made.iter().map(|&j| build.runs[j].clone()));
    let circs: Vec<usize> = (0..intents.len()).filter(|&i| open[i]).collect();
    part.circuits = circs.iter().map(|&i| build.circuits[i].clone()).collect();
    part.links = open_links(cx, sy, &build, &mine)?;
    if part.is_empty() {
        return Ok(());
    }
    cx.ed.model.settle_derived()?;
    cx.ed.model.hold_derived();
    push(cx, out, ModelStep::Mep { build: Box::new(part), expect: vec![] })?;
    let Some(ModelStep::Mep { expect, .. }) = out.last() else {
        return Err(PlanError(format!("the {what} were not built")));
    };
    let expect = expect.clone();
    for (t, id) in &expect {
        cx.declared.insert((t.to_string(), *id));
    }
    for (_, rel, rec) in over {
        cx.declared.insert((rec.table.clone(), rec.id));
        sy.recs.insert(rel, rec);
        sy.fresh.insert(rel);
    }
    let runs: Vec<(u64, Option<u64>)> = made.iter().map(|&j| (new[j].intent, new[j].key)).collect();
    let circs: Vec<(u64, Option<u64>)> = circs.iter().map(|&i| (intents[i], None)).collect();
    for (table, range, news) in [("mep_run", at, runs), ("elec_circuit", circ_at, circs)] {
        let spare: Vec<u32> = range.filter(|r| !sy.recs.contains_key(r)).collect();
        let mut spare = spare.into_iter();
        let ids = expect.iter().filter(|k| k.0 == table).map(|k| k.1);
        for ((intent, key), id) in news.into_iter().zip(ids) {
            let rel = spare.next().ok_or_else(full)?;
            sy.recs.insert(rel, Rec { table: table.to_string(), id, intent, row: 0, key });
            sy.fresh.insert(rel);
        }
    }
    Ok(())
}
