// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A network of the project brought to the plan. A run stored as planned stays; of those that
//! would be deleted and built anew, the ones `same` is sure of are written over in place and keep
//! their id and all that hangs on it.

use super::same::{self, One, P3};
use super::*;
use ddc_model::{MepBuild, RunSpec, SysRef};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

/// How near an end of a run is the connector it serves, m.
const AT_PORT: f64 = 0.01;

pub(super) struct Net {
    /// Slots of the runs and of the circuits.
    pub at: Range<u32>,
    pub circuits: Range<u32>,
    pub build: MepBuild,
    pub what: &'static str,
    /// One intent of the whole network: its runs are recorded in plan order, all its links written.
    pub whole: Option<u64>,
}

/// The connectors of each system by the cell their place is in.
type Ports = HashMap<(SysRef, [i64; 3]), Vec<(String, P3)>>;

fn cell(p: P3) -> [i64; 3] {
    [p.0, p.1, p.2].map(|x| (x / AT_PORT).floor() as i64)
}

/// The connectors of the links where they are in the model, named by component and family.
fn ports_of(cx: &CompileCx<'_>, sy: &mut Sync, links: &[(i64, String, SysRef)]) -> Result<Ports, PlanError> {
    let m = &cx.ed.model;
    let mut out = Ports::new();
    for (comp, name, sys) in links {
        if !sy.ports.contains_key(comp) {
            let sql = "SELECT t.family FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE c.id=?1";
            let family: i64 = m.sql().prepare_cached(sql)?.query_row([*comp], |r| r.get(0)).unwrap_or(0);
            // a component that cannot be read serves nothing
            let at = m.component_ports(Some(*comp)).unwrap_or_default();
            let named = at.into_iter().map(|p| (format!("{comp}:{family}:{}", p.name), p.name, p.at));
            sy.ports.insert(*comp, named.collect());
        }
        for (key, _, at) in sy.ports.get(comp).into_iter().flatten().filter(|p| p.1 == *name) {
            out.entry((*sys, cell(*at))).or_default().push((key.clone(), *at));
        }
    }
    Ok(out)
}

/// The class and the key of a planned run, see [`Rec::what`].
fn what_of(
    storeys: &BTreeMap<i64, String>,
    ports: Option<&Ports>,
    sys: SysRef,
    name: &str,
    s: &RunSpec,
) -> ((u64, Option<u64>), bool) {
    let storey = storeys.get(&s.level).map_or("", String::as_str);
    let class = fnv(&format!("{name}|{storey}|{}", s.section.domain.name()));
    let mut serves: BTreeSet<&str> = BTreeSet::new();
    let mut on = 0;
    for e in s.points.first().into_iter().chain(s.points.last()) {
        let c = cell(*e);
        let mut sits = false;
        for k in 0..27i64 {
            let near = [c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1];
            for (key, at) in ports.and_then(|p| p.get(&(sys, near))).into_iter().flatten() {
                let d = (at.0 - e.0).powi(2) + (at.1 - e.1).powi(2) + (at.2 - e.2).powi(2);
                if d < AT_PORT * AT_PORT {
                    serves.insert(key.as_str());
                    sits = true;
                }
            }
        }
        on += u8::from(sits);
    }
    let key = serves.into_iter().collect::<Vec<_>>().join(",");
    ((class, (!key.is_empty()).then(|| fnv(&format!("{class:x}|{key}")))), on == 2)
}

/// Fills the keys records lack (a first build reads no connectors, earlier programs stored
/// none) from the model as it stands: called before the revision moves anything.
pub(super) fn keys_before(cx: &CompileCx<'_>, sy: &mut Sync) -> Result<(), PlanError> {
    let lacks = |r: &Rec| r.table == "mep_run" && matches!(r.what, Some((_, None)));
    if !sy.prev.recs.values().any(lacks) {
        return Ok(());
    }
    let (t, lacking) = (std::time::Instant::now(), sy.prev.recs.values().filter(|r| lacks(r)).count());
    let m = &cx.ed.model;
    let linked: HashMap<(i64, String), i64> =
        m.mep_port_links(None)?.into_iter().filter_map(|l| l.system.map(|s| ((l.comp, l.connector), s))).collect();
    let family: HashMap<i64, i64> = {
        let sql = "SELECT c.id, t.family FROM comp c JOIN comp_type t ON t.id=c.ctype";
        let mut st = m.sql().prepare(sql)?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    // all connectors in one read, not one a run
    let mut ports = Ports::new();
    for p in m.component_ports(None)? {
        if let Some(sys) = linked.get(&(p.comp, p.name.clone())) {
            let key = format!("{}:{}:{}", p.comp, family.get(&p.comp).copied().unwrap_or(0), p.name);
            ports.entry((SysRef::Id(*sys), cell(p.at))).or_default().push((key, p.at));
        }
    }
    let names: HashMap<i64, String> = m.mep_systems()?.into_iter().map(|s| (s.id, s.name)).collect();
    for r in sy.prev.recs.values_mut().filter(|r| lacks(r)) {
        let Ok(s) = m.mep_run(r.id) else { continue };
        let name = names.get(&s.system).map_or("", String::as_str);
        let ((_, key), _) = what_of(&sy.storeys, Some(&ports), SysRef::Id(s.system), name, &s);
        r.what = r.what.map(|w| (w.0, key));
    }
    let left = sy.prev.recs.values().filter(|r| lacks(r)).count();
    eprintln!("PROBE keys: lacking {lacking}, still none {left}, {:.3} s", t.elapsed().as_secs_f64());
    Ok(())
}

/// A stored run in the plan: its place there, its slot and its record.
type Held = (usize, u32, Rec);

/// What one build writes: runs in place, new runs and circuits by their place in the plan.
struct Part<'a> {
    build: &'a MepBuild,
    links: &'a [(i64, String, SysRef)],
    over: &'a [Held],
    made: &'a [usize],
    circuits: &'a [usize],
    above: i64,
}

/// How the note on a replaced run begins: it is listed before, and beyond the limit of, the rest.
pub(in crate::ai) const REPLACED: &str = "replaced by the revision with another number";

/// Edits made by hand on a run that its row does not show. The builder writes none of them.
fn hand_edits(m: &Model, id: i64) -> Result<Vec<String>, PlanError> {
    let mut out: Vec<String> = vec![];
    for (table, sql) in [
        (
            "prop",
            "SELECT key || ' = ' || COALESCE(CAST(value AS TEXT),'') || unit FROM prop \
             WHERE kind='mep_run' AND ref=?1 AND substr(key,1,13)<>'DDC_Identity.' ORDER BY key",
        ),
        (
            "pparam_val",
            "SELECT p.name || ' = ' || COALESCE(CAST(v.value AS TEXT),'') FROM pparam_val v \
             JOIN pparam p ON p.id=v.param WHERE v.kind='mep_run' AND v.ref=?1 ORDER BY p.name",
        ),
        ("el_pin", "SELECT 'pin' FROM el_pin WHERE kind='mep_run' AND ref=?1"),
        ("param_lock", "SELECT 'lock on ' || name FROM param_lock WHERE tbl='mep_run' AND id=?1 ORDER BY name"),
        ("option_member", "SELECT 'design option' FROM option_member WHERE kind='mep_run' AND ref=?1"),
        ("group_member", "SELECT 'group' FROM group_member WHERE kind='mep_run' AND ref=?1"),
        ("value_source", "SELECT 'source of ' || name FROM value_source WHERE tbl='mep_run' AND id=?1 ORDER BY name"),
        (
            "elem_phase",
            "SELECT 'demolished' FROM elem_phase WHERE kind='mep_run' AND ref=?1 AND demolished IS NOT NULL",
        ),
    ] {
        let has = "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1";
        if m.sql().prepare_cached(has)?.query_row([table], |r| r.get::<_, i64>(0))? == 0 {
            continue;
        }
        let mut st = m.sql().prepare_cached(sql)?;
        for x in st.query_map([id], |r| r.get::<_, String>(0))? {
            out.push(x?);
        }
    }
    Ok(out)
}

/// Deletes a stored run or circuit; a run edited by hand is named with what it carried.
fn drop_run(cx: &mut CompileCx<'_>, out: &mut Vec<ModelStep>, r: &Rec) -> Result<(), PlanError> {
    let notes = if r.table == "mep_run" { hand_edits(&cx.ed.model, r.id)? } else { vec![] };
    delete(cx, out, r)?;
    if !notes.is_empty() {
        let why = format!("{REPLACED} or removed; its edits made by hand go with it: {}", notes.join(", "));
        let skip = Skip { cat: r.table.clone(), id: r.id, why };
        cx.skips.insert(0, skip);
    }
    Ok(())
}

impl Part<'_> {
    /// Writes it and gives the rows it made.
    fn write(
        &self,
        cx: &mut CompileCx<'_>,
        out: &mut Vec<ModelStep>,
    ) -> Result<Vec<(&'static str, i64)>, PlanError> {
        let mut part = MepBuild {
            systems: self.build.systems.clone(),
            links: self.links.to_vec(),
            sleeves: self.build.sleeves.clone(),
            holes: self.build.holes.clone(),
            circuits: self.circuits.iter().map(|&i| self.build.circuits[i].clone()).collect(),
            retype: self.build.retype.clone(),
            above: self.above,
            ..MepBuild::default()
        };
        for (j, _, r) in self.over {
            part.standing.insert(part.runs.len(), r.id);
            part.runs.push(self.build.runs[*j].clone());
        }
        part.runs.extend(self.made.iter().map(|&j| self.build.runs[j].clone()));
        if part.is_empty() {
            return Ok(vec![]);
        }
        // the links read the components' placement: settle the quantities the item holds back
        cx.ed.model.settle_derived()?;
        cx.ed.model.hold_derived();
        push(cx, out, ModelStep::Mep { build: Box::new(part), expect: vec![] })?;
        match out.last() {
            Some(ModelStep::Mep { expect, .. }) => Ok(expect.clone()),
            _ => Err("the network was not built".into()),
        }
    }
}

/// Planned systems whose name is taken by one of another kind: the project may change the kind
/// only of a system it made and nobody changed, all its runs the project's and its colour as made.
fn retypes(cx: &CompileCx<'_>, sy: &Sync, build: &MepBuild, what: &str) -> Result<BTreeSet<String>, PlanError> {
    let mine: HashSet<i64> = sy.prev.recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect();
    let have = cx.ed.model.mep_systems()?;
    let mut out = BTreeSet::new();
    for (name, kind) in &build.systems {
        let Some(s) = have.iter().find(|s| &s.name == name && s.kind != *kind) else { continue };
        let runs: Vec<i64> = {
            let mut st = cx.ed.model.sql().prepare("SELECT id FROM mep_run WHERE system=?1").map_err(|e| PlanError(e.to_string()))?;
            let ids = st.query_map([s.id], |r| r.get(0)).map_err(|e| PlanError(e.to_string()))?;
            ids.collect::<Result<_, _>>().map_err(|e| PlanError(e.to_string()))?
        };
        let made = ddc_model::material_look::service_rgb(name, s.kind) == s.color;
        if made && !runs.is_empty() && runs.iter().all(|id| mine.contains(id)) {
            out.insert(name.clone());
        } else {
            return Err(PlanError(format!(
                "system {name} was made or changed by hand and is {}; the revised {what} need it as {}. Rename that system, then revise again",
                s.kind.name(),
                kind.name()
            )));
        }
    }
    Ok(out)
}

pub(super) fn sync(
    cx: &mut CompileCx<'_>,
    out: &mut Vec<ModelStep>,
    sy: &mut Sync,
    net: Net,
) -> Result<(), PlanError> {
    let Net { at, circuits, mut build, what, whole } = net;
    build.retype = retypes(cx, sy, &build, what)?;
    let full = || PlanError(format!("the {what} are larger than their slot block"));
    if build.runs.len() > at.len() || build.circuits.len() > circuits.len() {
        return Err(full());
    }
    let stored = |sy: &Sync, r: &Range<u32>| -> Vec<(u32, Rec)> {
        sy.prev.recs.range(r.clone()).map(|(k, x)| (*k, x.clone())).collect()
    };
    // a run or circuit is kept, with its id, when the planned one is the stored one
    let intents: Vec<u64> =
        build.runs.iter().map(|r| whole.unwrap_or_else(|| fnv(&format!("{r:?}")))).collect();
    let circ_intents: Vec<u64> = build.circuits.iter().map(|c| fnv(&format!("{c:?}"))).collect();
    // a run of a system that changes its kind is not the stored one, however alike
    let retyped = |r: SysRef| {
        matches!(r, SysRef::New(k) if build.systems.get(k).is_some_and(|s| build.retype.contains(&s.0)))
    };
    let mut by: HashMap<u64, VecDeque<usize>> = HashMap::new();
    if whole.is_none() {
        for (j, i) in intents.iter().enumerate().filter(|(j, _)| !retyped(build.runs[*j].0)) {
            by.entry(*i).or_default().push_back(j);
        }
    }
    let mut free = vec![true; intents.len()];
    let mut kept: Vec<(u32, usize)> = vec![];
    let (mut left, mut gone): (Vec<(u32, Rec)>, Vec<(u32, Rec)>) = (vec![], vec![]);
    let mut seen: HashSet<i64> = HashSet::new();
    for (rel, r) in stored(&*sy, &at) {
        // the stored run is gone and its id is another element's of this step
        if sy.given.contains(&r.id) || !seen.insert(r.id) {
            continue;
        }
        let Some(now) = row_hash(&cx.ed.model, &r.table, r.id)? else { continue };
        if now != r.row {
            gone.push((rel, r));
        } else if let Some(j) = by.get_mut(&r.intent).and_then(VecDeque::pop_front) {
            free[j] = false;
            kept.push((rel, j));
            sy.given.insert(r.id);
            sy.recs.insert(rel, r);
        } else {
            left.push((rel, r));
        }
    }
    let mut free_circs = vec![true; circ_intents.len()];
    for (rel, r) in stored(&*sy, &circuits) {
        let same = row_hash(&cx.ed.model, &r.table, r.id)?.is_some_and(|now| now == r.row);
        match (0..circ_intents.len()).find(|&i| same && free_circs[i] && circ_intents[i] == r.intent) {
            Some(i) => {
                free_circs[i] = false;
                sy.recs.insert(rel, r);
            }
            None => gone.push((rel, r)),
        }
    }
    let open: Vec<usize> = (0..free.len()).filter(|&j| free[j]).collect();
    let circs: Vec<usize> = (0..free_circs.len()).filter(|&i| free_circs[i]).collect();

    // what every planned run is: for the matcher, and for the records of the next revision
    let systems = cx.ed.model.mep_systems()?;
    let names: HashMap<i64, String> = systems.into_iter().map(|s| (s.id, s.name)).collect();
    let name_of = |r: SysRef| match r {
        SysRef::Id(i) => names.get(&i).cloned().unwrap_or_default(),
        SysRef::New(k) => build.systems.get(k).map(|s| s.0.clone()).unwrap_or_default(),
    };
    let moved: HashSet<i64> = sy
        .fresh
        .iter()
        .filter_map(|rel| sy.recs.get(rel))
        .filter(|r| r.table == "comp")
        .map(|r| r.id)
        .collect();
    let specs: Vec<RunSpec> = build.runs.iter().map(|r| r.1.stored()).collect();
    // the connectors are read on a revision of the network alone: a first build does not wait for them
    let revised = sy.prev.recs.range(at.clone()).next().is_some();
    let ports = if revised && (!open.is_empty() || build.links.iter().any(|l| moved.contains(&l.0))) {
        cx.ed.model.settle_derived()?;
        cx.ed.model.hold_derived();
        Some(ports_of(&*cx, sy, &build.links)?)
    } else {
        None
    };
    let read: Vec<((u64, Option<u64>), bool)> = specs
        .iter()
        .zip(&build.runs)
        .map(|(s, r)| what_of(&sy.storeys, ports.as_ref(), r.0, &name_of(r.0), s))
        .collect();
    let whats: Vec<Option<(u64, Option<u64>)>> = read.iter().map(|x| Some(x.0)).collect();
    for (rel, j) in &kept {
        if let Some(r) = sy.recs.get_mut(rel) {
            r.what = whats[*j];
        }
    }

    // the stored runs to replace and the planned ones to build, each in the frame of its level
    let (mut old, mut known): (Vec<One>, Vec<usize>) = (vec![], vec![]);
    let mut new: Vec<One> = vec![];
    if !left.is_empty() && !open.is_empty() {
        let mut levels: HashMap<i64, f64> = HashMap::new();
        let mut framed = |cx: &CompileCx<'_>, s: &RunSpec| -> Vec<P3> {
            if let Ok(z) = levels.get(&s.level).copied().map_or_else(|| elevation_of(cx, s.level), Ok) {
                levels.insert(s.level, z);
                s.points.iter().map(|p| (p.0, p.1, p.2 - z)).collect()
            } else {
                vec![]
            }
        };
        for (i, (_, r)) in left.iter().enumerate() {
            // a record of an earlier program does not say what its run is
            let Some((class, key)) = r.what else { continue };
            let Ok(s) = cx.ed.model.mep_run(r.id) else { continue };
            old.push(One { class, key, points: framed(&*cx, &s), both: false });
            known.push(i);
        }
        for &j in &open {
            let (class, key) = whats[j].unwrap_or_default();
            new.push(One { class, key, points: framed(&*cx, &specs[j]), both: read[j].1 });
        }
    }
    let of: Vec<Option<usize>> = if old.is_empty() {
        vec![None; open.len()]
    } else {
        let mut busy: HashSet<u64> = kept.iter().filter_map(|(_, j)| whats[*j].and_then(|w| w.1)).collect();
        // a run changed by hand stays in the model: a twin of it has no key of its own
        busy.extend(gone.iter().filter(|g| g.1.table == "mep_run").filter_map(|g| g.1.what.and_then(|w| w.1)));
        same::pair(&old, &new, &busy)
    };
    let to: Vec<Option<usize>> = of.into_iter().map(|i| i.map(|i| known[i])).collect();
    // a number of this project that goes is not given to another run of the same revision
    let all = cx.ed.model.mep_runs(None)?;
    let ours = sy.prev.recs.values().filter(|r| r.table == "mep_run").map(|r| r.id);
    let above = all.into_iter().chain(ours).max().unwrap_or(0);
    let (mut over, mut pinned): (Vec<Held>, Vec<Held>) = (vec![], vec![]);
    let mut made: Vec<usize> = vec![];
    let mut paired: HashSet<usize> = HashSet::new();
    for (&j, i) in open.iter().zip(to) {
        let Some(i) = i else {
            made.push(j);
            continue;
        };
        let (rel, r) = left[i].clone();
        let Ok(was) = cx.ed.model.mep_run(r.id) else {
            made.push(j);
            continue;
        };
        let rel = if whole.is_some() { at.start + j as u32 } else { rel };
        paired.insert(i);
        sy.given.insert(r.id);
        let now = Rec { intent: intents[j], what: whats[j], ..r.clone() };
        let equal = was == RunSpec { system: was.system, ..specs[j].clone() }
            && names.get(&was.system).is_some_and(|n| *n == name_of(build.runs[j].0))
            && !retyped(build.runs[j].0);
        if equal {
            sy.recs.insert(rel, now);
        } else if cx.ed.model.is_pinned(&r.table, r.id)? {
            pinned.push((j, rel, r));
        } else {
            over.push((j, rel, now));
        }
    }
    eprintln!(
        "PROBE net {what}: planned {} kept {} stored-left {} matchable {} paired {} made {}",
        build.runs.len(), kept.len(), left.len(), old.len(), paired.len(), made.len()
    );
    gone.extend(left.into_iter().enumerate().filter(|(i, _)| !paired.contains(i)).map(|x| x.1));
    let order = |t: &str| DELETE_ORDER.iter().position(|d| *d == t).unwrap_or(99);
    gone.sort_by_key(|g| (order(&g.1.table), g.0));
    for (rel, r) in gone {
        match row_hash(&cx.ed.model, &r.table, r.id)? {
            None => {}
            Some(now) if now != r.row => {
                let why = format!("changed by hand after Apply: kept although the revision rebuilds the {what}");
                skip(cx, &r.table, r.id, &why);
                sy.recs.entry(rel).or_insert(r);
            }
            Some(_) => drop_run(cx, out, &r)?,
        }
    }
    if open.is_empty() && circs.is_empty() {
        return Ok(());
    }
    let mut links = build.links.clone();
    if whole.is_none() {
        // components that stood before keep the links they have
        let stood: HashSet<i64> =
            sy.prev.recs.values().filter(|r| r.table == "comp").map(|r| r.id).collect();
        links.retain(|l| !stood.contains(&l.0));
    }
    let part = Part { build: &build, links: &links, over: &over, made: &made, circuits: &circs, above };
    let mut res = part.write(cx, out);
    if res.is_err() && !(over.is_empty() && pinned.is_empty()) {
        // refused in place: deleted and built anew
        eprintln!("PROBE refused in place {what}: over {} pinned {} {}", over.len(), pinned.len(), res.as_ref().err().map_or("", |e| e.0.as_str()));
        for (j, _, r) in over.drain(..).chain(pinned.drain(..)) {
            drop_run(cx, out, &r)?;
            made.push(j);
        }
        made.sort_unstable();
        let part = Part { build: &build, links: &links, over: &over, made: &made, circuits: &circs, above };
        res = part.write(cx, out);
    }
    let expect = res?;
    for (t, id) in &expect {
        cx.declared.insert((t.to_string(), *id));
    }
    for (_, rel, r) in over {
        cx.declared.insert((r.table.clone(), r.id));
        sy.recs.insert(rel, r);
        sy.fresh.insert(rel);
    }
    for (_, rel, r) in pinned {
        skip(cx, &r.table, r.id, "pinned: kept as it is, the revision would change it");
        // the old intent: once unpinned it is not the planned run yet
        sy.recs.insert(rel, r);
    }
    let runs: Vec<(usize, u64)> = made.iter().map(|&j| (j, intents[j])).collect();
    let news: Vec<(usize, u64)> = circs.iter().map(|&i| (i, circ_intents[i])).collect();
    for (table, range, news) in [("mep_run", at, runs), ("elec_circuit", circuits, news)] {
        let first = range.start;
        let spare: Vec<u32> = range.filter(|r| !sy.recs.contains_key(r)).collect();
        let mut spare = spare.into_iter();
        let run = table == "mep_run";
        let ids = expect.iter().filter(|k| k.0 == table).map(|k| k.1);
        for ((i, intent), id) in news.into_iter().zip(ids) {
            let rel = if run && whole.is_some() { first + i as u32 } else { spare.next().ok_or_else(full)? };
            if run {
                sy.given.insert(id);
            }
            let what = if run { whats[i] } else { None };
            sy.recs.insert(rel, Rec { table: table.to_string(), id, intent, row: 0, what });
            sy.fresh.insert(rel);
        }
    }
    Ok(())
}
