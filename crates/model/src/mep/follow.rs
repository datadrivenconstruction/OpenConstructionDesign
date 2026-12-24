// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Connections that follow an edit. A connection is geometric: a run end lies on a device
//! connector, or on another run. When a device moves, turns or gets another type, size or
//! definition, or a run is lifted, the ends that touched the old place move to the new one in the
//! same journal record; an end that cannot follow refuses the whole edit with a reason
//! (`mep.err.follow_*`), so nothing is left torn.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use ddc_geom::math::{v3, V3};
use ddc_geom::mep::{apply_slope, Domain, SystemKind};

use super::check::min_fall;
use super::inline::{fits, inline_pairs, RunEnds};
use super::manual::{port_row, same_net};
use super::{
    check_edit, nearest_on, p3, parse_points, read_run, MepIssue, PortLink, RunSpec, WorldPort, PORT_TOL, TOL,
};
use crate::ops::Inv;
use crate::{CompHost, CompSpec, Error, Model, Placement, Target};

/// One connection point: where it was, where it goes, and the network type of the thing moved.
type Move = (V3, V3, Domain, Option<Hold>);

/// The connector a moved end sits on: the way it looks now, and whether its unit is in a line.
#[derive(Clone, Copy)]
struct Hold {
    dir: V3,
    inline: bool,
    comp: i64,
}

impl Hold {
    /// A straight run leaving the connector towards `far` would go back through its device.
    fn refuses(self, from: V3, far: V3) -> bool {
        self.inline || (far - from).normalized().dot(self.dir.normalized()) < -0.5
    }
}

/// Where a run would go if the edit under the cursor were committed.
#[derive(Clone, Debug, PartialEq)]
pub struct FollowGhost {
    pub run: i64,
    pub points: Vec<(f64, f64, f64)>,
}

struct Planned {
    id: i64,
    spec: RunSpec,
    /// Where the moved ends were.
    from: Vec<(V3, i64)>,
}

/// A connection an edit inside [`with_deferred_follow`] could not take along. It counts only if
/// it still stands open when the whole plan is through (`Model::torn_runs`).
#[derive(Clone, Debug, PartialEq)]
pub struct Torn {
    /// The run that kept its place; `None`: a cable drawn without a run.
    pub run: Option<i64>,
    /// The device whose connector the end sat on; 0: the end sat on another run.
    pub comp: i64,
    /// Where the end was and still is.
    pub at: (f64, f64, f64),
    pub domain: Domain,
    /// The connector no longer exists; otherwise the run had no way to follow it.
    pub gone: bool,
    /// The run could not take the size of connector `.0` and is larger than it; `.1`: why.
    pub misfit: Option<(String, String)>,
}

/// The runs a plan's follow has read, so a device costs the rows written since the last one
/// and not the whole model again. Kept only inside [`with_deferred_follow`].
#[derive(Default)]
pub(crate) struct RunCache(Mutex<Kept>);

#[derive(Default)]
pub(super) struct Kept {
    session: u64,
    epoch: u64,
    at: usize,
    runs: HashMap<i64, RunSpec>,
    writes: (u64, u64),
    /// Ids of all runs, sorted; kept up to date with the rows written.
    ids: Option<Arc<Vec<i64>>>,
    /// Ends of all runs, until any run is written.
    pub(super) ends: Option<Arc<RunEnds>>,
    links: Option<Arc<Vec<PortLink>>>,
    /// Cable points sorted by x.
    cables: Option<Arc<Vec<V3>>>,
}

/// Debug: kept runs are compared with their rows, one answer in [`CHECK_EVERY`]: a run is asked
/// for hundreds of times in a big plan, and comparing each time costs what keeping them saves.
static CHECK: AtomicBool = AtomicBool::new(false);
static ANSWERS: AtomicU64 = AtomicU64::new(0);
const CHECK_EVERY: u64 = 61;
static SESSIONS: AtomicU64 = AtomicU64::new(0);

/// For tests: answers of the run cache are sampled against the database from now on.
pub fn check_run_cache(on: bool) {
    CHECK.store(on, Ordering::Relaxed);
}

impl Model {
    /// What a running plan keeps, brought up to the rows written since; None outside a plan.
    pub(super) fn run_kept(&self) -> Result<Option<MutexGuard<'_, Kept>>, Error> {
        let session = SESSION.with(Cell::get);
        #[cfg(test)]
        let session = if OFF.with(Cell::get) { 0 } else { session };
        if session == 0 {
            return Ok(None);
        }
        let mut k = self.run_cache.0.lock().unwrap_or_else(|e| e.into_inner());
        // the tracker is let go before the database is asked
        let (epoch, written, at, writes) = {
            let t = self.tracker.lock().map_err(|_| Error::Invalid("change journal unavailable".into()))?;
            let (epoch, written, at) = t.runs_after(k.epoch, k.at);
            (epoch, written.to_vec(), at, t.follow_writes())
        };
        if k.session != session || k.epoch != epoch {
            k.runs.clear();
            (k.ids, k.ends, k.links, k.cables) = (None, None, None, None);
        } else {
            if !written.is_empty() {
                k.ends = None;
                for row in &written {
                    k.runs.remove(row);
                }
                // the ids are brought up to date row by row: a plan writes a few runs between two asks
                if let Some(ids) = k.ids.as_mut() {
                    let ids = Arc::make_mut(ids);
                    let mut there = self.db.prepare_cached("SELECT 1 FROM mep_run WHERE id=?1")?;
                    for &row in &written {
                        match (ids.binary_search(&row), there.exists([row])?) {
                            (Ok(i), false) => {
                                ids.remove(i);
                            }
                            (Err(i), true) => ids.insert(i, row),
                            _ => {}
                        }
                    }
                }
            }
            if k.writes.0 != writes.0 {
                k.links = None;
            }
            if k.writes.1 != writes.1 {
                k.cables = None;
            }
        }
        (k.session, k.epoch, k.at, k.writes) = (session, epoch, at, writes);
        Ok(Some(k))
    }

    /// [`read_run`], answered from the rows kept while a plan runs.
    pub(super) fn run_now(&self, id: i64) -> Result<RunSpec, Error> {
        let Some(mut k) = self.run_kept()? else { return read_run(&self.db, id) };
        if let Some(s) = k.runs.get(&id) {
            if sampled() {
                assert_eq!(*s, read_run(&self.db, id)?, "stale run {id}");
            }
            return Ok(s.clone());
        }
        let s = read_run(&self.db, id)?;
        k.runs.insert(id, s.clone());
        Ok(s)
    }

    /// Every run by id, as [`Self::mep_runs`] lists them.
    pub(super) fn run_ids_now(&self) -> Result<Arc<Vec<i64>>, Error> {
        if let Some(i) = self.run_kept()?.and_then(|k| k.ids.clone()) {
            if sampled() {
                assert!(*i == self.mep_runs(None)?, "stale run ids");
            }
            return Ok(i);
        }
        let i = Arc::new(self.mep_runs(None)?);
        if let Some(mut k) = self.run_kept()? {
            k.ids = Some(i.clone());
        }
        Ok(i)
    }

    /// Every connection of a port.
    pub(super) fn links_now(&self) -> Result<Arc<Vec<PortLink>>, Error> {
        if let Some(l) = self.run_kept()?.and_then(|k| k.links.clone()) {
            if sampled() {
                assert!(*l == self.mep_port_links(None)?, "stale port links");
            }
            return Ok(l);
        }
        let l = Arc::new(self.mep_port_links(None)?);
        if let Some(mut k) = self.run_kept()? {
            k.links = Some(l.clone());
        }
        Ok(l)
    }

    /// [`Self::cable_points`] sorted by x.
    pub(super) fn cables_now(&self) -> Result<Arc<Vec<V3>>, Error> {
        let read = || -> Result<Vec<V3>, Error> {
            let mut c = self.cable_points()?;
            c.sort_by(|a, b| a.x.total_cmp(&b.x));
            Ok(c)
        };
        if let Some(c) = self.run_kept()?.and_then(|k| k.cables.clone()) {
            if sampled() {
                assert!(*c == read()?, "stale cables");
            }
            return Ok(c);
        }
        let c = Arc::new(read()?);
        if let Some(mut k) = self.run_kept()? {
            k.cables = Some(c.clone());
        }
        Ok(c)
    }
}

/// One kept answer in [`CHECK_EVERY`] is due for comparing, while [`check_run_cache`] is on.
pub(super) fn sampled() -> bool {
    CHECK.load(Ordering::Relaxed) && ANSWERS.fetch_add(1, Ordering::Relaxed) % CHECK_EVERY == 0
}

thread_local! {
    /// The running [`with_deferred_follow`], 0 outside one.
    static SESSION: Cell<u64> = const { Cell::new(0) };
    #[cfg(test)]
    pub(super) static OFF: Cell<bool> = const { Cell::new(false) };
    #[cfg(test)]
    pub(super) static FOLLOW_ALL: Cell<bool> = const { Cell::new(false) };
    #[cfg(test)]
    pub(super) static PASSED_BY: Cell<u64> = const { Cell::new(0) };
    static FOLLOWED: Cell<bool> = const { Cell::new(false) };
    static PROBLEMS: RefCell<Vec<(i64, MepIssue)>> = const { RefCell::new(Vec::new()) };
    static WARNED: RefCell<Vec<(i64, MepIssue)>> = const { RefCell::new(Vec::new()) };
    static HELD: RefCell<Vec<i64>> = const { RefCell::new(Vec::new()) };
    static DEFERRED: RefCell<Option<Vec<Torn>>> = const { RefCell::new(None) };
}

/// Runs `f`, the edits of one plan: a plan moves a device and its run in separate steps, so a
/// connection that cannot follow one step is noted instead of refused, and judged at the end.
/// Returns what `f` noted; a nested call leaves it to the outer one.
pub fn with_deferred_follow<R>(f: impl FnOnce() -> R) -> (R, Vec<Torn>) {
    let outer = DEFERRED.with(|d| d.borrow().is_some());
    if outer {
        return (f(), vec![]);
    }
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            DEFERRED.with(|d| d.borrow_mut().take());
            SESSION.with(|s| s.set(0));
        }
    }
    DEFERRED.with(|d| *d.borrow_mut() = Some(vec![]));
    SESSION.with(|s| s.set(SESSIONS.fetch_add(1, Ordering::Relaxed) + 1));
    let _restore = Restore;
    let r = f();
    (r, DEFERRED.with(|d| d.borrow_mut().take()).unwrap_or_default())
}

fn deferred() -> bool {
    DEFERRED.with(|d| d.borrow().is_some())
}

fn defer(t: Torn) {
    DEFERRED.with(|d| {
        if let Some(v) = d.borrow_mut().as_mut() {
            v.push(t);
        }
    });
}

/// Runs `f` while runs `held` never follow a moved end: a locked storey keeps its runs in place
/// and the moved run parts from them.
pub fn with_held_runs<R>(mut held: Vec<i64>, f: impl FnOnce() -> R) -> R {
    // sorted: a plan holds thousands of runs, and every follow asks about every run
    held.sort();
    let prev = HELD.with(|h| h.replace(held));
    struct Restore(Vec<i64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = std::mem::take(&mut self.0);
            HELD.with(|h| *h.borrow_mut() = prev);
        }
    }
    let _restore = Restore(prev);
    f()
}

/// [`with_held_runs`] that keeps the runs held already.
pub fn with_more_held_runs<R>(more: &[i64], f: impl FnOnce() -> R) -> R {
    let mut all = HELD.with(|h| h.borrow().clone());
    all.extend_from_slice(more);
    with_held_runs(all, f)
}

/// Network problems the last follow introduced (system, finding); empty when none. Taking
/// clears them, so the status line shows each follow once.
pub fn take_follow_problems() -> Vec<(i64, MepIssue)> {
    PROBLEMS.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// A connection the running edit could not make: reported with the findings of the follow.
pub(super) fn warn(system: i64, issue: MepIssue) {
    FOLLOWED.with(|f| f.set(true));
    WARNED.with(|w| w.borrow_mut().push((system, issue)));
}

/// The running edit changed a network: `follow_end` looks for new findings.
pub(super) fn followed() {
    FOLLOWED.with(|f| f.set(true));
}

/// Run `id` stays as it is: its storey is locked.
pub(super) fn is_held(id: i64) -> bool {
    HELD.with(|h| h.borrow().binary_search(&id).is_ok())
}

/// The same place and turn: what moved the connectors is the type, a size or the definition.
fn same_place(a: &Placement, b: &Placement) -> bool {
    (at(a.origin) - at(b.origin)).len() < 1e-9
        && (a.rotation - b.rotation).abs() < 1e-12
        && a.mirror == b.mirror
        && a.tilt == b.tilt
}

/// One step of a long follow: stops on a cancel, tells the count now and then.
pub(crate) fn step(done: usize, total: usize) -> Result<(), Error> {
    if ddc_geom::cancel::requested() {
        return Err(Error::Cancelled);
    }
    if done % 64 == 0 || done + 1 == total {
        if let Some(t) = crate::tick::current() {
            t("follow", done as u64 + 1, total as u64);
        }
    }
    Ok(())
}

/// A unit turned end for end in its own line (rotated or mirrored by 180 degrees): each run
/// stays on its side and takes the connector that is there now.
fn unflip(pairs: &mut [(WorldPort, WorldPort)], links: &HashMap<(i64, String), Option<i64>>) {
    let before: Vec<WorldPort> = pairs.iter().map(|p| p.0.clone()).collect();
    let index: HashMap<(i64, &str), usize> =
        before.iter().enumerate().map(|(k, p)| ((p.comp, p.name.as_str()), k)).collect();
    let mut used = HashSet::new();
    let system = |p: &WorldPort| links.get(&(p.comp, p.name.clone())).copied().flatten();
    for unit in before.chunk_by(|a, b| a.comp == b.comp) {
        for (a, b) in inline_pairs(unit) {
            let (i, j) = (index[&(a.comp, a.name.as_str())], index[&(b.comp, b.name.as_str())]);
            if used.contains(&i) || used.contains(&j) || system(&a) != system(&b) {
                continue;
            }
            let was = (at(b.at) - at(a.at)).normalized();
            let now = at(pairs[j].1.at) - at(pairs[i].1.at);
            // in plan: on a slope a turn leaves the fall as it was; a riser has no plan to go by
            let flat = |v: V3| if v.x.hypot(v.y) > TOL { v3(v.x, v.y, 0.0) } else { v };
            if now.len() > TOL && flat(now).normalized().dot(flat(was).normalized()) < -0.999 {
                let moved = pairs[i].1.clone();
                pairs[i].1 = std::mem::replace(&mut pairs[j].1, moved);
                used.extend([i, j]);
            }
        }
    }
}

/// The connectors that have their opposite on one axis.
fn inline_names(ports: &[WorldPort]) -> HashSet<(i64, String)> {
    ports
        .chunk_by(|a, b| a.comp == b.comp)
        .flat_map(inline_pairs)
        .flat_map(|(a, b)| [(a.comp, a.name), (b.comp, b.name)])
        .collect()
}

fn blocked(key: &str) -> Error {
    Error::Invalid(key.into())
}

pub(super) fn at(p: (f64, f64, f64)) -> V3 {
    v3(p.0, p.1, p.2)
}

fn comp(v: V3, k: usize) -> f64 {
    [v.x, v.y, v.z][k]
}

fn with(v: V3, k: usize, t: f64) -> V3 {
    match k {
        0 => v3(t, v.y, v.z),
        1 => v3(v.x, t, v.z),
        _ => v3(v.x, v.y, t),
    }
}

/// The world axis a leg runs along, if it runs along one.
fn axis_of(d: V3) -> Option<usize> {
    let a = [d.x.abs(), d.y.abs(), d.z.abs()];
    let k = (0..3).max_by(|&i, &j| a[i].total_cmp(&a[j]))?;
    let rest: f64 = (0..3).filter(|&i| i != k).map(|i| a[i]).sum();
    (a[k] > TOL && rest <= 1e-6).then_some(k)
}

/// Axis-parallel legs from `a` to `b` (excluding `a`); the `last` axis is travelled last.
fn stair(a: V3, b: V3, last: Option<usize>) -> Vec<V3> {
    let mut order: Vec<usize> = (0..3).filter(|k| Some(*k) != last).collect();
    order.extend(last);
    let (mut cur, mut out) = (a, vec![]);
    for k in order {
        if (comp(cur, k) - comp(b, k)).abs() > 1e-9 {
            cur = with(cur, k, comp(b, k));
            out.push(cur);
        }
    }
    out
}

/// Drops repeated points and points in the middle of a straight stretch.
fn tidy(p: Vec<V3>) -> Vec<V3> {
    let mut out: Vec<V3> = Vec::with_capacity(p.len());
    for q in p {
        if out.last().is_some_and(|l| (*l - q).len() < 1e-9) {
            continue;
        }
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let (d1, d2) = (b - a, q - b);
            if d1.len() > 1e-9
                && d2.len() > 1e-9
                && d1.normalized().dot(d2.normalized()) > 1.0 - 1e-9
            {
                out.pop();
            } else {
                break;
            }
        }
        out.push(q);
    }
    out
}

/// A straight run whose end goes from `from` to `to` would point the other way.
fn turns_back(ends: &RunEnds, from: V3, to: V3, dom: Domain) -> bool {
    ends.at(from, dom).any(|e| {
        !is_held(e.run)
            && e.far.is_some_and(|far| (far - to).dot((far - e.at).normalized()) <= TOL)
    })
}

/// Path `p` (moved end first) with its first point sent to `nw`. The leg next to the end keeps
/// its direction: the following corner shifts sideways with the end. When both that leg and the
/// next one run along world axes, the next leg stays on an axis too: the sideways shift is
/// undone by axis-parallel legs (elbows) back to the old corner.
pub(super) fn move_end(p: &[V3], nw: V3, elbows: bool) -> Result<Vec<V3>, Error> {
    let mut out = p.to_vec();
    out[0] = nw;
    if p.len() < 3 {
        return Ok(out);
    }
    let d0 = p[1] - p[0];
    if d0.len() <= TOL {
        return Ok(out);
    }
    let u = d0.normalized();
    let delta = nw - p[0];
    let perp = delta - u * delta.dot(u);
    out[1] = p[1] + perp;
    if (out[1] - out[0]).dot(u) <= TOL {
        return Err(blocked("mep.err.follow_blocked"));
    }
    if !elbows || perp.len() <= TOL || axis_of(d0).is_none() {
        return Ok(out);
    }
    let d1 = p[2] - p[1];
    let Some(kb) = axis_of(d1) else {
        return Ok(out);
    };
    let b = d1.normalized();
    if (perp - b * perp.dot(b)).len() <= TOL {
        // the shift runs along the next leg: it only gets longer or shorter
        if (p[2] - out[1]).dot(b) <= TOL {
            return Err(blocked("mep.err.follow_blocked"));
        }
        return Ok(out);
    }
    // keep the shift along the next leg: returning to the old corner would fold the path back
    let corner = p[1] + b * perp.dot(b);
    if (p[2] - corner).dot(b) <= TOL {
        return Err(blocked("mep.err.follow_blocked"));
    }
    let mut w = vec![out[0], out[1]];
    w.extend(stair(out[1], corner, Some(kb)));
    w.extend_from_slice(&p[2..]);
    Ok(tidy(w))
}

fn structural(i: &MepIssue) -> bool {
    matches!(
        i,
        MepIssue::Network { .. }
            | MepIssue::Broken { .. }
            | MepIssue::OpenEnd { .. }
            | MepIssue::NotConnected { .. }
            | MepIssue::WrongSystem { .. }
            | MepIssue::SlopeLow { .. }
            | MepIssue::SlopeReverse { .. }
            | MepIssue::RuleFail { rule: "mep.issue.rule_slope", .. }
            | MepIssue::PortApproach { .. }
    )
}

type Sig = (i64, &'static str, Option<i64>, Option<i64>);

fn sig(sys: i64, i: &MepIssue) -> Sig {
    (sys, i.key(), i.run(), i.comp())
}

impl Model {
    fn port_systems(&self, ports: &[WorldPort]) -> Vec<i64> {
        let pts: Vec<V3> = ports.iter().map(|p| at(p.at)).collect();
        self.touched_systems(&pts, &[], None)
    }

    pub(super) fn any_ports(&self, comps: &[i64]) -> Result<bool, Error> {
        let mut st = self.db.prepare(
            "SELECT 1 FROM comp c JOIN comp_type t ON t.id=c.ctype \
             JOIN comp_family f ON f.id=t.family \
             WHERE c.id=?1 AND instr(f.def, 'connector') > 0",
        )?;
        for c in comps {
            if st.exists([c])? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn ports_before(&self, comps: &[i64]) -> Vec<WorldPort> {
        comps
            .iter()
            .filter_map(|c| self.component_ports(Some(*c)).ok())
            .flatten()
            .collect()
    }

    /// Systems of the runs with an end on one of `pts` (any network type), or on the path
    /// `along`; plus `own`. These are the only networks an edit can touch.
    fn touched_systems(&self, pts: &[V3], along: &[V3], own: Option<i64>) -> Vec<i64> {
        let mut out: Vec<i64> = own.into_iter().collect();
        for id in self.mep_runs(None).unwrap_or_default() {
            let Ok(r) = self.run_now(id) else {
                continue;
            };
            let p = r.pts();
            if p.len() < 2 || out.contains(&r.system) {
                continue;
            }
            let hit = [p[0], p[p.len() - 1]].into_iter().any(|e| {
                pts.iter().any(|q| (e - *q).len() < PORT_TOL)
                    || (along.len() >= 2 && nearest_on(along, e).2 < PORT_TOL)
            });
            if hit {
                out.push(r.system);
            }
        }
        out
    }

    /// Findings that mean a broken network, for the `systems` only.
    fn follow_snapshot(&self, systems: &[i64]) -> Vec<(i64, MepIssue)> {
        let Ok(ports) = self.component_ports(None) else {
            return vec![];
        };
        systems
            .iter()
            .filter_map(|&s| self.mep_check_with_ports(s, &ports).ok())
            .flat_map(|c| {
                let sys = c.system;
                c.issues
                    .into_iter()
                    .filter(structural)
                    .map(move |i| (sys, i))
            })
            .collect()
    }

    pub(super) fn follow_begin(&self, systems: &[i64]) -> Vec<(i64, MepIssue)> {
        FOLLOWED.with(|f| f.set(false));
        WARNED.with(|w| w.borrow_mut().clear());
        // a plan is judged once at its end: no check of the networks around every step of it
        if deferred() {
            return vec![];
        }
        self.follow_snapshot(systems)
    }

    /// After a follow: findings that were not there before wait for `take_follow_problems`.
    pub(super) fn follow_end(&self, systems: &[i64], pre: Vec<(i64, MepIssue)>, ok: bool) {
        if !ok || !FOLLOWED.with(|f| f.replace(false)) || deferred() {
            return;
        }
        let new: Vec<(i64, MepIssue)> = self
            .follow_snapshot(systems)
            .into_iter()
            .filter(|(s, i)| !pre.iter().any(|(ps, pi)| sig(*ps, pi) == sig(*s, i)))
            .chain(WARNED.with(|w| std::mem::take(&mut *w.borrow_mut())))
            .collect();
        // one operation may follow several units before the findings are taken
        PROBLEMS.with(|p| {
            let mut p = p.borrow_mut();
            let mut seen: HashSet<Sig> = p.iter().map(|(s, i)| sig(*s, i)).collect();
            p.extend(new.into_iter().filter(|(s, i)| seen.insert(sig(*s, i))));
        });
    }

    /// An end that stays put is held by a connector or by another run of the network.
    fn end_pinned(
        &self,
        id: i64,
        dom: Domain,
        e: V3,
        skip: &[i64],
        ports: &mut Option<Vec<WorldPort>>,
    ) -> Result<bool, Error> {
        if ports.is_none() {
            *ports = Some(self.component_ports(None)?);
        }
        if ports
            .iter()
            .flatten()
            .any(|p| same_net(p.domain, dom) && (at(p.at) - e).len() < PORT_TOL)
        {
            return Ok(true);
        }
        for oid in self.mep_runs(None)? {
            if oid == id || skip.contains(&oid) {
                continue;
            }
            let o = self.run_now(oid)?;
            if !same_net(o.section.domain, dom) || o.points.len() < 2 {
                continue;
            }
            if nearest_on(&o.pts(), e).2 < PORT_TOL {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn fall_min(
        &self,
        kinds: &mut Option<Vec<(i64, SystemKind)>>,
        s: &RunSpec,
    ) -> Result<f64, Error> {
        if kinds.is_none() {
            *kinds = Some(
                // a system of an unknown kind has no rule of its own and stops no edit
                self.system_kinds()?,
            );
        }
        Ok(kinds
            .iter()
            .flatten()
            .find(|k| k.0 == s.system)
            .map_or(0.0, |k| min_fall(k.1, s)))
    }

    /// New paths of the runs whose ends touched `moves[..].0`, without writing anything. A run
    /// with a fall keeps it: with a free far end the far end takes the height change; with a far
    /// end held by something else the fall is refitted between the two fixed ends, and the edit
    /// is refused (`follow_slope`) only when that fall drops below the system's least.
    fn plan_follow(&self, moves: &[Move], skip: &[i64]) -> Result<Vec<Planned>, Error> {
        let mut out = vec![];
        if moves.is_empty() {
            return Ok(out);
        }
        let mut ports: Option<Vec<WorldPort>> = None;
        let mut kinds: Option<Vec<(i64, SystemKind)>> = None;
        let mut by_x: Vec<usize> = (0..moves.len()).collect();
        by_x.sort_by(|&a, &b| moves[a].0.x.total_cmp(&moves[b].0.x));
        let ids = self.run_ids_now()?;
        // a plan that holds every run has nothing to follow: nothing below is read for it
        if ids.iter().all(|&id| is_held(id)) {
            return Ok(out);
        }
        for (done, &id) in ids.iter().enumerate() {
            step(done, ids.len())?;
            if skip.contains(&id) || is_held(id) {
                continue;
            }
            let mut s = self.run_now(id)?;
            let orig: Vec<V3> = s.points.iter().map(|p| at(*p)).collect();
            let n = orig.len();
            if n < 2 {
                continue;
            }
            // (is the start, where it goes, the device it sits on)
            let mut hits: Vec<(bool, V3, i64)> = vec![];
            let mut hold = None;
            for start in [true, false] {
                let e = if start { orig[0] } else { orig[n - 1] };
                let from = by_x.partition_point(|&k| moves[k].0.x < e.x - PORT_TOL);
                let first = by_x[from..]
                    .iter()
                    .copied()
                    .take_while(|&k| moves[k].0.x <= e.x + PORT_TOL)
                    .filter(|&k| same_net(s.section.domain, moves[k].2) && (e - moves[k].0).len() < PORT_TOL)
                    .min();
                if let Some(k) = first {
                    hits.push((start, moves[k].1, moves[k].3.map_or(0, |h| h.comp)));
                    hold = moves[k].3;
                }
            }
            if hits.is_empty() {
                continue;
            }
            let ends: Vec<(V3, i64)> = hits.iter().map(|h| (orig[if h.0 { 0 } else { n - 1 }], h.2)).collect();
            let dom = s.section.domain;
            let planned = (|| -> Result<RunSpec, Error> {
                let both = hits.len() == 2;
                let mut np = orig.clone();
                for &(start, to, _) in &hits {
                    if !start {
                        np.reverse();
                    }
                    np = move_end(&np, to, !(both && n < 4))?;
                    if !start {
                        np.reverse();
                    }
                }
                // a straight run with one end moved past the other may lie back through its own device;
                // past a main or a branch point alone it only points the other way
                if n == 2 && !both && (np[1] - np[0]).dot((orig[1] - orig[0]).normalized()) <= TOL {
                    let (from, far) = if hits[0].0 { (np[0], np[1]) } else { (np[1], np[0]) };
                    if hold.is_some_and(|h| h.refuses(from, far)) {
                        return Err(blocked("mep.err.follow_blocked"));
                    }
                }
                if s.slope != 0.0 {
                    let last = np.len() - 1;
                    let h0 = hits.iter().any(|h| h.0);
                    let h1 = hits.iter().any(|h| !h.0);
                    let dom = s.section.domain;
                    let mut pinned = false;
                    if !h0 {
                        pinned |= self.end_pinned(id, dom, orig[0], skip, &mut ports)?;
                    }
                    if !h1 {
                        pinned |= self.end_pinned(id, dom, orig[n - 1], skip, &mut ports)?;
                    }
                    // last height = start height + c0 - slope% of h metres of level run
                    let flat = apply_slope(&np, 0.0);
                    let c0 = flat[last].z - np[0].z;
                    let h = flat[last].z - apply_slope(&np, 100.0)[last].z;
                    if h > 1e-9 {
                        if (h0 && h1) || pinned {
                            let pct = 100.0 * (np[0].z + c0 - np[last].z) / h;
                            let min = self.fall_min(&mut kinds, &s)?;
                            if !pct.is_finite() || pct + 1e-9 < min {
                                return Err(blocked("mep.err.follow_slope"));
                            }
                            if pct < 1e-9 {
                                s.slope = 0.0;
                                np = flat;
                            } else {
                                s.slope = pct;
                                np = apply_slope(&np, pct);
                            }
                        } else {
                            if !h0 {
                                let z0 = np[last].z - c0 + s.slope / 100.0 * h;
                                np[0] = v3(np[0].x, np[0].y, z0);
                            }
                            np = apply_slope(&np, s.slope);
                        }
                    }
                }
                s.points = np.into_iter().map(p3).collect();
                check_edit(&self.db, &s, Some(&s)).map_err(|_| blocked("mep.err.follow_blocked"))?;
                let got = s.pts();
                let last = got.len() - 1;
                for &(start, to, _) in &hits {
                    let e = if start { got[0] } else { got[last] };
                    if (e - to).len() > PORT_TOL {
                        return Err(blocked("mep.err.follow_slope"));
                    }
                }
                Ok(s)
            })();
            match planned {
                Ok(spec) => out.push(Planned { id, spec, from: ends }),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(_) if deferred() => {
                    for (e, comp) in ends {
                        defer(Torn { run: Some(id), comp, at: p3(e), domain: dom, gone: false, misfit: None });
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// Ends of other runs that touched `moves[..].0` go to `.1`, in the caller's journal record.
    fn follow_moves(&mut self, moves: &[Move], skip: &[i64]) -> Result<(), Error> {
        let carried: Vec<(V3, V3)> = moves
            .iter()
            .filter(|m| matches!(m.2, Domain::Conduit | Domain::CableTray))
            .map(|m| (m.0, m.1))
            .collect();
        self.follow_traces(&carried)?;
        let plan = self.plan_follow(moves, skip)?;
        if plan.is_empty() {
            return Ok(());
        }
        FOLLOWED.with(|f| f.set(true));
        let total = plan.len();
        for (done, p) in plan.into_iter().enumerate() {
            step(done, total)?;
            match self.update_mep_run(p.id, &p.spec) {
                Ok(_) => {}
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(_) if deferred() => {
                    for (e, comp) in p.from {
                        defer(Torn { run: Some(p.id), comp, at: p3(e), domain: p.spec.section.domain, gone: false, misfit: None });
                    }
                }
                Err(_) => return Err(blocked("mep.err.follow_blocked")),
            }
        }
        Ok(())
    }

    fn ghosts(&self, moves: &[Move], skip: &[i64]) -> Result<Vec<FollowGhost>, Error> {
        Ok(self
            .plan_follow(moves, skip)?
            .into_iter()
            .map(|p| FollowGhost {
                run: p.id,
                points: p.spec.pts().into_iter().map(p3).collect(),
            })
            .collect())
    }

    /// Those of `ports` a run end or a cable piece sits on, or that a system is linked to.
    fn joined_ports(&self, ports: Vec<WorldPort>) -> Result<Vec<WorldPort>, Error> {
        let (cables, ends, links) = (self.cables_now()?, self.run_ends()?, self.links_now()?);
        let linked: HashSet<(i64, &str)> = links.iter().map(|l| (l.comp, l.connector.as_str())).collect();
        let sat_on = |p: V3| {
            let from = cables.partition_point(|e| e.x < p.x - PORT_TOL);
            ends.any_at(p) || cables[from..].iter().take_while(|e| e.x <= p.x + PORT_TOL).any(|e| (*e - p).len() < PORT_TOL)
        };
        Ok(ports
            .into_iter()
            .filter(|p| sat_on(at(p.at)) || linked.contains(&(p.comp, p.name.as_str())))
            .collect())
    }

    pub(super) fn cable_points(&self) -> Result<Vec<V3>, Error> {
        let mut st = self.db.prepare("SELECT points FROM elec_cable")?;
        let rows: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(rows.iter().filter_map(|t| parse_points(t)).flatten().map(at).collect())
    }

    /// The connector that took the place of `b`, whose name its device no longer has: one of the
    /// same network that was not there before, the nearest that looks the same way.
    fn renamed_port(
        &self,
        b: &WorldPort,
        names: &HashSet<(i64, String)>,
        taken: &[(i64, String)],
    ) -> Option<WorldPort> {
        let mut new: Vec<WorldPort> = self
            .component_ports(Some(b.comp))
            .ok()?
            .into_iter()
            .filter(|p| {
                let key = (p.comp, p.name.clone());
                !names.contains(&key)
                    && !taken.contains(&key)
                    && same_net(p.domain, b.domain)
                    && (p.system == b.system || p.system.is_none() || b.system.is_none())
            })
            .collect();
        if new.len() > 1 {
            let d = at(b.dir).normalized();
            new.retain(|p| at(p.dir).normalized().dot(d) > 0.7);
        }
        let far = |p: &WorldPort| (at(p.at) - at(b.at)).len();
        new.into_iter().min_by(|x, y| far(x).total_cmp(&far(y)))
    }

    /// The link of a connector goes to the connector `name` that replaced it.
    fn relink(&mut self, b: &WorldPort, name: &str) -> Result<(), Error> {
        let Some(row) = port_row(&self.db, b.comp, &b.name)? else { return Ok(()) };
        if port_row(&self.db, b.comp, name)?.is_some() {
            return Ok(());
        }
        self.op("mep_port_link", |db| {
            let inv = Inv::default().restore(db, "mep_port", "id", row.id)?;
            db.execute("UPDATE mep_port SET connector=?1 WHERE id=?2", rusqlite::params![name, row.id])?;
            Ok(((), b.comp, inv))
        })
    }

    /// A unit hung in a run whose new type or size has its axis elsewhere shifts back onto the
    /// run. One that stands on its storey or has a host keeps its place, and the runs come to it.
    fn reseat(&mut self, all: &[WorldPort], was: &[(i64, Placement)]) -> Result<(), Error> {
        for (c, old) in was {
            let mut s = self.component(*c)?;
            if s.host != CompHost::None
                || s.at.2.abs() <= TOL
                || !same_place(old, &self.placement_now(*c)?)
            {
                continue;
            }
            let before: Vec<WorldPort> = all.iter().filter(|p| p.comp == *c).cloned().collect();
            let now = self.component_ports(Some(*c))?;
            let find = |n: &str| now.iter().find(|p| p.name == n);
            let shift = inline_pairs(&before).into_iter().find_map(|(a, b)| {
                let (na, nb) = (find(&a.name)?, find(&b.name)?);
                let u = (at(b.at) - at(a.at)).normalized();
                let line = at(nb.at) - at(na.at);
                if line.len() <= TOL || line.normalized().dot(u) < 0.999 {
                    return None;
                }
                let d = at(a.at) - at(na.at);
                Some(d - u * d.dot(u))
            });
            let Some(d) = shift.filter(|d| d.len() > TOL) else { continue };
            s.at = (s.at.0 + d.x, s.at.1 + d.y, s.at.2 + d.z);
            self.update_component(*c, &s)?;
        }
        Ok(())
    }

    /// Connectors of `before` that moved drag the runs that touched them; one whose size changed
    /// gives the run a fitting to the new size. `was` is where the devices stood.
    fn follow_ports(&mut self, before: &[WorldPort], was: &[(i64, Placement)]) -> Result<(), Error> {
        let names: HashSet<(i64, String)> = before.iter().map(|b| (b.comp, b.name.clone())).collect();
        let mut taken: Vec<(i64, String)> = vec![];
        let mut mv: Vec<Move> = vec![];
        let mut sized: Vec<(WorldPort, WorldPort)> = vec![];
        let mut pairs: Vec<(WorldPort, WorldPort)> = vec![];
        let mut ends: Option<Arc<RunEnds>> = None;
        for (done, b) in before.iter().enumerate() {
            step(done, before.len())?;
            let a = match self.world_port(b.comp, &b.name) {
                Ok(a) => a,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(_) => match self.renamed_port(b, &names, &taken) {
                    Some(a) => {
                        self.relink(b, &a.name)?;
                        taken.push((a.comp, a.name.clone()));
                        a
                    }
                    None => {
                        // the connector is gone: what sat on it would be torn off
                        let cable = matches!(b.domain, Domain::Conduit | Domain::CableTray)
                            && self.cable_points()?.iter().any(|p| (*p - at(b.at)).len() < PORT_TOL);
                        if ends.is_none() {
                            ends = Some(self.run_ends()?);
                        }
                        if cable || ends.iter().any(|e| e.any_at(at(b.at))) {
                            if !deferred() {
                                return Err(blocked("mep.err.follow_port_lost"));
                            }
                            let ids = ends.as_ref().map_or_else(Vec::new, |e| e.ids(at(b.at), b.domain));
                            let torn = |run| Torn { run, comp: b.comp, at: b.at, domain: b.domain, gone: true, misfit: None };
                            if ids.is_empty() && cable {
                                defer(torn(None));
                            }
                            ids.into_iter().for_each(|id| defer(torn(Some(id))));
                        }
                        followed();
                        continue;
                    }
                },
            };
            pairs.push((b.clone(), a));
        }
        if pairs.iter().any(|(b, a)| (at(a.at) - at(b.at)).len() > TOL) {
            let links = self
                .links_now()?
                .iter()
                .map(|l| ((l.comp, l.connector.clone()), l.system))
                .collect();
            unflip(&mut pairs, &links);
        }
        let ends = match ends {
            Some(e) => e,
            None => self.run_ends()?,
        };
        let inline = inline_names(before);
        for (b, a) in pairs {
            let b = &b;
            if (at(a.at) - at(b.at)).len() > TOL {
                // `was` is in component order
                let stands = was.binary_search_by_key(&b.comp, |w| w.0).ok().map(|k| &was[k]);
                let same = match stands {
                    Some(w) => same_place(&w.1, &self.placement_now(b.comp)?),
                    None => false,
                };
                if same && turns_back(&ends, at(b.at), at(a.at), b.domain) {
                    if !deferred() {
                        return Err(blocked("mep.err.follow_blocked"));
                    }
                    for id in ends.ids(at(b.at), b.domain) {
                        defer(Torn { run: Some(id), comp: b.comp, at: b.at, domain: b.domain, gone: false, misfit: None });
                    }
                    continue;
                }
                let hold = Hold { dir: at(a.dir), inline: inline.contains(&(a.comp, a.name.clone())), comp: a.comp };
                mv.push((at(b.at), at(a.at), b.domain, Some(hold)));
            }
            let height = |p: &WorldPort| p.height.unwrap_or(-1.0);
            if (a.size - b.size).abs() > 1e-4 || (height(&a) - height(b)).abs() > 1e-4 {
                sized.push((b.clone(), a));
            }
        }
        // read before the move: afterwards another connector may lie where this one was
        let mut unfit: Vec<(i64, WorldPort)> = vec![];
        for (b, a) in sized {
            for id in ends.ids(at(b.at), b.domain) {
                if !is_held(id) && fits(&self.run_now(id)?, &b) {
                    unfit.push((id, a.clone()));
                }
            }
        }
        self.follow_moves(&mv, &[])?;
        for (id, a) in unfit {
            followed();
            match self.fit_end(id, &a) {
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                // a later step of the plan may replace the run: judged at its end
                Err(Error::Invalid(why)) if deferred() => {
                    let misfit = Some((a.name.clone(), why));
                    defer(Torn { run: Some(id), comp: a.comp, at: a.at, domain: a.domain, gone: false, misfit });
                }
                r => r?,
            }
        }
        Ok(())
    }

    /// Those of `torn` that stand open now: the run is there, its end has not moved and no
    /// connector (or, for an end that sat on a run, no other run) is where it ends. One entry a
    /// run and place, by run.
    pub fn torn_runs(&self, torn: &[Torn]) -> Result<Vec<Torn>, Error> {
        if torn.is_empty() {
            return Ok(vec![]);
        }
        let ports = self.component_ports(None)?;
        let ends = self.run_ends()?;
        let cables = self.cable_points()?;
        let mut others = vec![];
        for id in self.mep_runs(None)? {
            let s = self.run_now(id)?;
            if s.points.len() >= 2 {
                others.push((id, s.section.domain, s.pts()));
            }
        }
        let mut seen = HashSet::new();
        let mut out: Vec<Torn> = torn
            .iter()
            .filter(|t| {
                if let Some((connector, _)) = &t.misfit {
                    let larger = t.run.is_some_and(|id| self.mep_misfit(id, t.comp, connector).is_some());
                    return larger && seen.insert((t.run, t.comp, 0, 0));
                }
                let p = at(t.at);
                let there = match t.run {
                    Some(id) => ends.ids(p, t.domain).contains(&id),
                    None => cables.iter().any(|c| (*c - p).len() < PORT_TOL),
                };
                let port = ports.iter().any(|q| same_net(q.domain, t.domain) && (at(q.at) - p).len() < PORT_TOL);
                let on_run = t.comp == 0
                    && others.iter().any(|(id, dom, q)| Some(*id) != t.run && same_net(*dom, t.domain) && nearest_on(q, p).2 < PORT_TOL);
                there && !port && !on_run && seen.insert((t.run, ddc_geom::math::to_mm(p.x), ddc_geom::math::to_mm(p.y), ddc_geom::math::to_mm(p.z)))
            })
            .cloned()
            .collect();
        out.sort_by_key(|t| t.run);
        Ok(out)
    }

    /// Runs `f`, an edit that may move, resize or drop connectors of `comps`: what is connected
    /// to them follows. One undo step of kind `kind` when more than `f` is written.
    pub(crate) fn keep_joined<T>(
        &mut self,
        kind: &str,
        comps: &[i64],
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut comps = comps.to_vec();
        comps.sort_unstable();
        comps.dedup();
        if comps.len() > 8 {
            // read all connectors once instead of device by device
            let _ = self.ports_now();
        }
        let all = self.ports_before(&comps);
        if all.is_empty() {
            return f(self);
        }
        let before = self.joined_ports(all)?;
        if before.is_empty() {
            return self.mep_group(kind, f);
        }
        let mut was: Vec<(i64, Placement)> = vec![];
        for p in &before {
            if was.last().is_none_or(|w| w.0 != p.comp) {
                was.push((p.comp, self.placement_now(p.comp)?));
            }
        }
        let ids: Vec<i64> = was.iter().map(|w| w.0).collect();
        let mut sys = self.port_systems(&before);
        for l in self.mep_port_links(None)? {
            if let Some(s) = l.system.filter(|s| ids.contains(&l.comp) && !sys.contains(s)) {
                sys.push(s);
            }
        }
        let pre = self.follow_begin(&sys);
        let r = self.mep_group(kind, |m| {
            let r = f(m)?;
            if ids.len() > 8 {
                let _ = m.ports_now();
            }
            m.reseat(&before, &was)?;
            m.follow_ports(&before, &was)?;
            Ok(r)
        });
        self.follow_end(&sys, pre, r.is_ok());
        r
    }

    /// Instances whose connectors family `fid` can change: its own and those that nest others.
    pub(crate) fn family_comps(&self, fid: i64) -> Result<Vec<i64>, Error> {
        let mut st = self.db.prepare(
            "SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype \
             JOIN comp_family f ON f.id=t.family \
             WHERE (f.id=?1 OR instr(f.def, 'begin') > 0) AND instr(f.def, 'connector') > 0 \
             ORDER BY c.id",
        )?;
        let r = st.query_map([fid], |r| r.get(0))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    pub(crate) fn type_comps(&self, ctype: i64) -> Result<Vec<i64>, Error> {
        let mut st = self.db.prepare("SELECT id FROM comp WHERE ctype=?1 ORDER BY id")?;
        let r = st.query_map([ctype], |r| r.get(0))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    /// Edits a device; runs connected to its connectors follow. One undo step.
    pub fn mep_update_device(&mut self, id: i64, s: &CompSpec) -> Result<(), Error> {
        if !deferred() {
            return self.keep_joined("comp_edit", &[id], |m| m.update_component(id, s));
        }
        // a plan judges nothing around a step: a connector left as it was takes nothing with it,
        // and the runs are read only for one that changed
        let all = self.ports_before(&[id]);
        if all.is_empty() {
            return self.update_component(id, s);
        }
        let stood = self.placement_now(id)?;
        self.mep_group("comp_edit", |m| {
            m.update_component(id, s)?;
            let after = m.ports_before(&[id]);
            if after == all || m.nothing_follows(id, &stood, &all, &after)? {
                return Ok(());
            }
            let before = m.joined_ports(all)?;
            if before.is_empty() {
                return Ok(());
            }
            let was = [(id, stood)];
            m.reseat(&before, &was)?;
            m.follow_ports(&before, &was)
        })
    }

    /// Whether following device `id` would write and name nothing: it moved or turned (so no unit
    /// is reseated), it kept every connector (so none is relinked or lost), and where they were
    /// lie no cable and only held runs, which never follow.
    fn nothing_follows(&self, id: i64, stood: &Placement, before: &[WorldPort], after: &[WorldPort]) -> Result<bool, Error> {
        #[cfg(test)]
        if FOLLOW_ALL.with(Cell::get) {
            return Ok(false);
        }
        if same_place(stood, &self.placement_now(id)?) || !before.iter().all(|b| after.iter().any(|a| a.name == b.name)) {
            return Ok(false);
        }
        let (ends, cables) = (self.run_ends()?, self.cables_now()?);
        let free = before.iter().all(|b| {
            let p = at(b.at);
            let from = cables.partition_point(|e| e.x < p.x - PORT_TOL);
            ends.ids(p, b.domain).into_iter().all(is_held)
                && !cables[from..].iter().take_while(|e| e.x <= p.x + PORT_TOL).any(|e| (*e - p).len() < PORT_TOL)
        });
        #[cfg(test)]
        if free {
            PASSED_BY.with(|n| n.set(n.get() + 1));
        }
        Ok(free)
    }

    /// Runs `f` (a move, turn or mirror of `ts`); devices among `ts`, or hosted on walls in
    /// `ts`, take their connected runs along. With `copy` nothing follows: copies start free.
    pub(crate) fn mep_follow<T>(
        &mut self,
        kind: &str,
        ts: &[Target],
        copy: bool,
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut comps: Vec<i64> = vec![];
        if !copy {
            for t in ts {
                match *t {
                    Target::Component(c) => comps.push(c),
                    Target::Wall(w) => {
                        let mut st = self.db.prepare("SELECT id FROM comp WHERE host_wall=?1")?;
                        let r = st.query_map([w], |r| r.get::<_, i64>(0))?;
                        for c in r {
                            comps.push(c?);
                        }
                    }
                    _ => {}
                }
            }
        }
        // a lone run takes the runs that join it along, as a drag by hand does
        if let (false, [Target::MepRun(id)]) = (copy, ts) {
            if let Ok(cur) = read_run(&self.db, *id) {
                let (id, old) = (*id, cur.pts());
                let sys = self.touched_systems(&[], &old, Some(cur.system));
                let pre = self.follow_begin(&sys);
                let r = self.mep_group(kind, |m| {
                    let r = f(m)?;
                    let new = read_run(&m.db, id)?.pts();
                    let mv = m.run_moves(id, cur.section.domain, &old, &new)?;
                    m.follow_moves(&mv, &[id])?;
                    Ok(r)
                });
                self.follow_end(&sys, pre, r.is_ok());
                return r;
            }
        }
        self.keep_joined(kind, &comps, f)
    }

    /// Where the ends of the runs on run `id` go when the run takes the path of `new`; refuses
    /// when the run ends on a device connector and moves that end.
    fn run_moves(&self, id: i64, dom: Domain, old: &[V3], new: &[V3]) -> Result<Vec<Move>, Error> {
        if old.len() != new.len() || old.iter().zip(new).all(|(a, b)| (*a - *b).len() <= TOL) {
            return Ok(vec![]);
        }
        let last = old.len() - 1;
        let ends_moved: Vec<V3> = [0, last]
            .into_iter()
            .filter(|&e| (old[e] - new[e]).len() > TOL)
            .map(|e| old[e])
            .collect();
        if !ends_moved.is_empty() {
            let ports = self.component_ports(None)?;
            if ports.iter().any(|p| {
                same_net(p.domain, dom)
                    && ends_moved.iter().any(|e| (at(p.at) - *e).len() < PORT_TOL)
            }) {
                return Err(blocked("mep.err.follow_device"));
            }
        }
        let mut mv: Vec<Move> = vec![];
        for oid in self.mep_runs(None)? {
            if oid == id {
                continue;
            }
            let o = self.run_now(oid)?;
            if !same_net(o.section.domain, dom) || o.points.len() < 2 {
                continue;
            }
            let op = o.pts();
            for e in [op[0], op[op.len() - 1]] {
                let (_, k, dist) = nearest_on(old, e);
                if dist >= PORT_TOL {
                    continue;
                }
                let d = old[k + 1] - old[k];
                let t = ((e - old[k]).dot(d) / d.dot(d)).clamp(0.0, 1.0);
                let to = new[k] + (new[k + 1] - new[k]) * t;
                if (to - e).len() > TOL {
                    mv.push((e, to, o.section.domain, None));
                }
            }
        }
        Ok(mv)
    }

    /// Edits a run; runs that join it follow its new path. A run on a device connector cannot
    /// leave it: that edit is refused, the device moves instead.
    pub fn mep_edit_run(&mut self, id: i64, s: &RunSpec) -> Result<(), Error> {
        let cur = read_run(&self.db, id)?;
        let old = cur.pts();
        let sys = self.touched_systems(&[], &old, Some(cur.system));
        let pre = self.follow_begin(&sys);
        let r = self.mep_group("mep_run_edit", |m| {
            m.update_mep_run(id, s)?;
            let new = read_run(&m.db, id)?.pts();
            let mv = m.run_moves(id, s.section.domain, &old, &new)?;
            m.follow_moves(&mv, &[id])
        });
        self.follow_end(&sys, pre, r.is_ok());
        r
    }

    /// Live preview, nothing written: the runs that would follow run `id` taking the path of
    /// `new`. An error is the refusal the edit would give.
    pub fn mep_follow_ghosts_run(&self, id: i64, new: &RunSpec) -> Result<Vec<FollowGhost>, Error> {
        let old = read_run(&self.db, id)?.pts();
        let new_pts = new.pts();
        let mv = self.run_moves(id, new.section.domain, &old, &new_pts)?;
        self.ghosts(&mv, &[id])
    }

    /// Live preview, nothing written: the runs that would follow device `id` placed as `new`.
    /// Free-standing devices only (a rigid move and turn); others show no ghost.
    pub fn mep_follow_ghosts_device(
        &self,
        id: i64,
        new: &CompSpec,
    ) -> Result<Vec<FollowGhost>, Error> {
        let old = self.component(id)?;
        if !matches!(old.host, CompHost::None)
            || !matches!(new.host, CompHost::None)
            || old.ctype != new.ctype
            || old.level != new.level
            || old.mirror != new.mirror
        {
            return Ok(vec![]);
        }
        let o = self.placement_now(id)?.origin;
        let dr = new.rotation - old.rotation;
        let (sn, cs) = dr.sin_cos();
        let shift = v3(new.at.0 - old.at.0, new.at.1 - old.at.1, new.at.2 - old.at.2);
        let mut pairs: Vec<(WorldPort, WorldPort)> = self
            .ports_before(&[id])
            .into_iter()
            .map(|b| {
                let r = at(b.at) - at(o);
                let to = at(o) + v3(cs * r.x - sn * r.y, sn * r.x + cs * r.y, r.z) + shift;
                let d = at(b.dir);
                let dir = v3(cs * d.x - sn * d.y, sn * d.x + cs * d.y, d.z);
                let a = WorldPort { at: p3(to), dir: p3(dir), ..b.clone() };
                (b, a)
            })
            .collect();
        let links = self
            .mep_port_links(None)?
            .into_iter()
            .map(|l| ((l.comp, l.connector), l.system))
            .collect();
        unflip(&mut pairs, &links);
        let before: Vec<WorldPort> = pairs.iter().map(|p| p.0.clone()).collect();
        let inline = inline_names(&before);
        let mv: Vec<Move> = pairs
            .iter()
            .filter(|(b, a)| (at(a.at) - at(b.at)).len() > TOL)
            .map(|(b, a)| {
                let hold = Hold { dir: at(a.dir), inline: inline.contains(&(a.comp, a.name.clone())), comp: a.comp };
                (at(b.at), at(a.at), b.domain, Some(hold))
            })
            .collect();
        self.ghosts(&mv, &[])
    }
}
