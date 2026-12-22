// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Repair of laid runs by the rules of the project country. Only a change with one safe answer is
//! made: insulation, and a drain fall that keeps the joints and the fixed ends and crowds nothing.
//! Anything else is refused with its reason and stays as it is.

use std::collections::{HashMap, HashSet};

use ddc_geom::math::v3;
use ddc_geom::mep::{Domain, SystemKind};

use super::check::min_fall;
use super::std_fall::{outlets, Drains, UNSAFE, WAYS};
use super::std_rules::DRAIN_SLOPE;
use super::{invalid, read_run, ClashParams, ClashSide, MepIssue, RunSpec, CLASH_CATS, CLASH_CORE};
use crate::{Error, Model};

/// Headroom over the least fall: coordinates are stored rounded.
const FALL_MARGIN: f64 = 0.02;
/// An overlap smaller than a cube of this side is no collision, m.
const HIT_SIDE: f64 = 0.01;
/// A collision that was there may not grow by more than this share.
const HIT_GROWTH: f64 = 1.02;

/// What a repair of one run did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MepRepair {
    /// Message keys of the findings that are gone.
    pub fixed: Vec<&'static str>,
    /// Message keys of the findings left for the designer.
    pub refused: Vec<&'static str>,
    /// Message keys of the reasons, one for each of `refused`.
    pub why: Vec<&'static str>,
}

/// Findings of every system, with the system: a run laid beside one of another system is
/// reported there.
fn all_issues(m: &Model) -> Result<Vec<(i64, MepIssue)>, Error> {
    let all = m.mep_check_all()?;
    Ok(all.into_iter().flat_map(|c| c.issues.into_iter().map(move |i| (c.system, i))).collect())
}

/// The same finding on the same thing, whatever its numbers.
fn same(a: &MepIssue, b: &MepIssue) -> bool {
    use MepIssue::{Broken, HotBelowCold, NotConnected, OpenEnd, PortApproach, PortSize, RunClose, WrongSystem};
    let name = |i: &MepIssue| match i {
        NotConnected { connector, .. }
        | WrongSystem { connector, .. }
        | PortSize { connector, .. }
        | PortApproach { connector, .. } => connector.clone(),
        _ => String::new(),
    };
    let other = |i: &MepIssue| match i {
        RunClose { other, .. } | HotBelowCold { other, .. } => Some(*other),
        OpenEnd { end, .. } => Some(i64::from(*end)),
        _ => None,
    };
    let parts = |i: &MepIssue| if let Broken { parts } = i { *parts } else { 0 };
    (a.key(), a.run(), a.comp(), name(a), other(a)) == (b.key(), b.run(), b.comp(), name(b), other(b))
        && parts(a) <= parts(b)
}

/// No finding in `after` that was not there before.
fn no_worse(before: &[(i64, MepIssue)], after: &[(i64, MepIssue)]) -> bool {
    after.iter().all(|a| before.iter().any(|b| a.0 == b.0 && same(&a.1, &b.1)))
}

/// Runs that lie side by side already come no closer.
fn no_closer(before: &[(i64, MepIssue)], after: &[(i64, MepIssue)]) -> bool {
    let gap = |i: &MepIssue| if let MepIssue::RunClose { gap, .. } = i { Some(*gap) } else { None };
    after.iter().all(|a| {
        gap(&a.1).is_none_or(|g| {
            before.iter().any(|b| same(&a.1, &b.1) && gap(&b.1).is_some_and(|o| g + 1e-3 >= o))
        })
    })
}

/// Runs with the paths they get together.
type Laid = Vec<(i64, RunSpec)>;
type Hits = HashMap<((String, i64), (String, i64)), f64>;

/// Collisions of the runs of a system with every other run and the structure.
fn hits(m: &Model, sys: i64) -> Result<Hits, Error> {
    let own = m.mep_runs(Some(sys))?.into_iter().map(|id| ("pipe".to_string(), id)).collect();
    let p = ClashParams {
        a: ClashSide { only: Some(own), ..ClashSide::cats(&["pipe"]) },
        b: ClashSide::cats(&CLASH_CATS[..CLASH_CORE]),
        tolerance: HIT_SIDE,
        clearance: false,
    };
    Ok(m.clash_find(&p)?.into_iter().map(|h| ((h.a, h.b), h.volume)).collect())
}

/// No new collision, and none that grows; joined or overlapping drains of one system may.
fn no_new_hit(before: &Hits, after: &Hits, own: &[i64]) -> bool {
    let mine = |k: &(String, i64)| k.0 == "pipe" && own.contains(&k.1);
    after.iter().all(|(k, v)| {
        before.get(k).is_some_and(|o| (mine(&k.0) && mine(&k.1)) || *v <= o * HIT_GROWTH)
    })
}

impl Model {
    /// The ways to lay drain `run` and the drains joining it with the fall it needs, its outlet
    /// kept; with the reason when there is none.
    fn drain_ways(&self, run: i64, sys: i64) -> Result<Result<Vec<Laid>, &'static str>, Error> {
        let Ok(net) = self.mep_network(Some(sys)) else { return Ok(Err(UNSAFE)) };
        let profile = self.mep_profile()?;
        let runs: Vec<(i64, RunSpec)> = self
            .mep_runs(None)?
            .into_iter()
            .map(|id| Ok::<_, Error>((id, read_run(&self.db, id)?)))
            .collect::<Result<_, _>>()?;
        let areas: HashMap<i64, f64> = runs.iter().map(|r| (r.0, r.1.section.shape.area())).collect();
        let pct = |s: &RunSpec| {
            let least = profile.claim(DRAIN_SLOPE).and_then(|r| r.of_run(s)).unwrap_or(0.0);
            least.max(min_fall(SystemKind::Sanitary, s)) + FALL_MARGIN
        };
        let ports = self.component_ports(None)?;
        let drains = Drains {
            outlet: outlets(&net, &|id| areas.get(&id).copied().unwrap_or(0.0)),
            ports: ports.iter().map(|p| v3(p.at.0, p.at.1, p.at.2)).collect(),
            runs,
            pct: &pct,
        };
        let (mut out, mut why): (Vec<Laid>, &'static str) = (vec![], UNSAFE);
        for way in WAYS {
            let mut set = vec![];
            match drains.lay(run, None, way, &mut HashSet::new(), &mut set) {
                Ok(()) if !out.contains(&set) => out.push(set),
                Ok(()) => {}
                // a reason of its own says more than the general one
                Err(e) if why == UNSAFE => why = e,
                Err(_) => {}
            }
        }
        Ok(if out.is_empty() { Err(why) } else { Ok(out) })
    }

    /// Repairs the findings of one run by the country rules, in one undo step. An error with the
    /// reason when nothing could be repaired; the model is then as before.
    pub fn mep_repair_run(&mut self, run: i64) -> Result<MepRepair, Error> {
        self.mep_group("mep_repair", |m| {
            let mut done = MepRepair::default();
            let s = m.mep_run(run)?;
            let sys = s.system;
            let kind = m.mep_systems()?.into_iter().find(|x| x.id == sys).map(|x| x.kind);
            let Some(kind) = kind else { return invalid(format!("no such system {sys}")) };
            let profile = m.mep_profile()?;
            let broken: Vec<&'static str> = m
                .mep_check(sys)?
                .issues
                .iter()
                .filter(|i| i.run() == Some(run) && matches!(i, MepIssue::RuleFail { .. }))
                .map(|i| i.key())
                .collect();
            for key in broken {
                let slope = key == "mep.issue.rule_slope" && kind == SystemKind::Sanitary;
                let found = match key {
                    "mep.issue.rule_insulation" if s.section.domain == Domain::Pipe => {
                        let mut t = m.mep_run(run)?;
                        let mm = profile.insulation(kind).and_then(|r| r.of_run(&t));
                        t.section.insulation = mm.unwrap_or(0.0) / 1000.0;
                        Ok(vec![vec![(run, t)]])
                    }
                    _ if slope => m.drain_ways(run, sys)?,
                    _ => Err(UNSAFE),
                };
                let (tries, why) = match found {
                    Ok(t) => (t, UNSAFE),
                    Err(e) => (vec![], e),
                };
                let before = all_issues(m)?;
                let own = m.mep_runs(Some(sys))?;
                let struck = m.mep_clashes(Some(sys), 1e-6).map_or(0, |c| c.len());
                // without it nothing says what the drain would run into
                let hit = if slope { hits(m, sys).ok() } else { Some(Hits::new()) };
                let Some(hit) = hit else {
                    done.refused.push(key);
                    done.why.push(UNSAFE);
                    continue;
                };
                let mut ok = false;
                for set in tries {
                    let laid = m.mep_group("mep_run_edit", |m| {
                        set.iter().try_for_each(|(id, t)| m.update_mep_run(*id, t))
                    });
                    if laid.is_err() {
                        continue;
                    }
                    let after = all_issues(m)?;
                    let gone = !after.iter().any(|(_, i)| i.run() == Some(run) && i.key() == key);
                    let free = m.mep_clashes(Some(sys), 1e-6).is_ok_and(|c| c.len() <= struck);
                    let clear = !slope
                        || (no_closer(&before, &after)
                            && hits(m, sys).is_ok_and(|h| no_new_hit(&hit, &h, &own)));
                    if gone && free && clear && no_worse(&before, &after) {
                        ok = true;
                        break;
                    }
                    m.undo()?;
                }
                if ok {
                    done.fixed.push(key);
                } else {
                    done.refused.push(key);
                    done.why.push(why);
                }
            }
            if done.fixed.is_empty() {
                let why = done.why.iter().find(|w| **w != UNSAFE).unwrap_or(&UNSAFE);
                return invalid(*why);
            }
            Ok(done)
        })
    }
}
