// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Repair of laid runs by the rules of the project country. Only a change with one safe answer is
//! made: insulation, and a drain fall that leaves the network, its joints and the structure as
//! they were. Anything else is refused and stays as it is.

use ddc_geom::mep::{Domain, SystemKind};

use super::std_rules::DRAIN_SLOPE;
use super::{invalid, with_slope, MepIssue, RunSpec};
use crate::{Error, Model};

/// Headroom over the least fall: coordinates are stored rounded.
const FALL_MARGIN: f64 = 0.02;

/// What a repair of one run did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MepRepair {
    /// Message keys of the findings that are gone.
    pub fixed: Vec<&'static str>,
    /// Message keys of the findings left for the designer.
    pub refused: Vec<&'static str>,
}

/// Findings a repair must not add: (key, count) without the ones it is there to fix.
fn harm(issues: &[MepIssue]) -> Vec<(&'static str, usize)> {
    let mut out: Vec<(&'static str, usize)> = vec![];
    for i in issues {
        if matches!(i, MepIssue::RuleFail { .. }) {
            continue;
        }
        match out.iter_mut().find(|x| x.0 == i.key()) {
            Some(x) => x.1 += 1,
            None => out.push((i.key(), 1)),
        }
    }
    out
}

/// Findings of every system: a run laid beside one of another system is reported there.
fn all_issues(m: &Model) -> Result<Vec<MepIssue>, Error> {
    Ok(m.mep_check_all()?.into_iter().flat_map(|c| c.issues).collect())
}

fn no_worse(before: &[MepIssue], after: &[MepIssue]) -> bool {
    let b = harm(before);
    harm(after)
        .iter()
        .all(|x| x.1 <= b.iter().find(|y| y.0 == x.0).map_or(0, |y| y.1))
}

/// The run with fall `pct`, its low end kept, then its high end kept.
fn falls(s: &RunSpec, pct: f64) -> Result<Vec<RunSpec>, Error> {
    let (Some(first), Some(last)) = (s.points.first(), s.points.last()) else {
        return Ok(vec![]);
    };
    let down = first.2 >= last.2;
    let mut src = s.clone();
    if !down {
        src.points.reverse();
    }
    let mut high = with_slope(&src, pct)?;
    let dz = match (src.points.last(), high.points.last()) {
        (Some(a), Some(b)) => a.2 - b.2,
        _ => 0.0,
    };
    let mut low = high.clone();
    for p in &mut low.points {
        p.2 += dz;
    }
    if !down {
        high.points.reverse();
        low.points.reverse();
    }
    Ok(vec![low, high])
}

impl Model {
    /// Repairs the findings of one run by the country rules, in one undo step. An error when
    /// nothing could be repaired; the model is then as before.
    pub fn mep_repair_run(&mut self, run: i64) -> Result<MepRepair, Error> {
        self.mep_group("mep_repair", |m| {
            let mut done = MepRepair::default();
            let mut s = m.mep_run(run)?;
            let sys = s.system;
            let kind = m.mep_systems()?.into_iter().find(|x| x.id == sys).map(|x| x.kind);
            let Some(kind) = kind else { return invalid(format!("no such system {sys}")) };
            let profile = m.mep_profile()?;
            let mine = |m: &Model| -> Result<Vec<MepIssue>, Error> {
                let all = m.mep_check(sys)?.issues;
                Ok(all.into_iter().filter(|i| i.run() == Some(run)).collect())
            };
            let broken: Vec<&'static str> = mine(m)?
                .iter()
                .filter(|i| matches!(i, MepIssue::RuleFail { .. }))
                .map(|i| i.key())
                .collect();
            for key in broken {
                let tries = match key {
                    "mep.issue.rule_insulation" if s.section.domain == Domain::Pipe => {
                        let mm = profile.insulation(kind).and_then(|r| r.of_run(&s));
                        let mut t = s.clone();
                        t.section.insulation = mm.unwrap_or(0.0) / 1000.0;
                        vec![t]
                    }
                    "mep.issue.rule_slope" if kind == SystemKind::Sanitary => {
                        match profile.claim(DRAIN_SLOPE).and_then(|r| r.of_run(&s)) {
                            Some(min) => falls(&s, min + FALL_MARGIN)?,
                            None => vec![],
                        }
                    }
                    _ => vec![],
                };
                let mut ok = false;
                for t in tries {
                    let before = all_issues(m)?;
                    let hits = m.mep_clashes(Some(sys), 1e-6).map_or(0, |c| c.len());
                    if m.update_mep_run(run, &t).is_err() {
                        continue;
                    }
                    let after = all_issues(m)?;
                    let gone = !after.iter().any(|i| i.run() == Some(run) && i.key() == key);
                    let free = m.mep_clashes(Some(sys), 1e-6).is_ok_and(|c| c.len() <= hits);
                    if gone && free && no_worse(&before, &after) {
                        s = t;
                        ok = true;
                        break;
                    }
                    m.update_mep_run(run, &s)?;
                }
                if ok {
                    done.fixed.push(key);
                } else {
                    done.refused.push(key);
                }
            }
            if done.fixed.is_empty() {
                return invalid("mep.err.repair");
            }
            Ok(done)
        })
    }
}
