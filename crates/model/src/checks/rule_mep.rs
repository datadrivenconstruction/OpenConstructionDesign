// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Duct, pipe and cable networks: the findings of the network report as check findings.

use std::collections::HashSet;

use super::util::{key, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{ElKey, Error, MepIssue, MepSystemCheck, Model, SystemKind};

/// Elements listed on a finding that concerns a whole system.
const LISTED: usize = 50;

pub(super) struct Networks;

/// Elements of a finding: the run and device it names, else the whole system.
fn elements(c: &MepSystemCheck, i: &MepIssue) -> Vec<ElKey> {
    let mut v: Vec<ElKey> = i.run().map(|r| key("mep_run", r)).into_iter().collect();
    if let MepIssue::HotBelowCold { other, .. } | MepIssue::RunClose { other, .. } = i {
        v.push(key("mep_run", *other));
    }
    v.extend(i.comp().map(|id| key("comp", id)));
    if v.is_empty() {
        v.extend(c.runs.iter().map(|r| key("mep_run", r.run)));
    }
    v
}

/// The open end itself, else the middle of the first leg of the run.
fn place(m: &Model, i: &MepIssue, els: &[ElKey]) -> Option<[f64; 3]> {
    let run = els.iter().find(|k| k.0 == "mep_run")?;
    let p = m.mep_run(run.1).ok()?.points;
    let (a, b) = match i {
        MepIssue::OpenEnd { end: 0, .. } => (p.first()?, p.first()?),
        MepIssue::OpenEnd { .. } => (p.last()?, p.last()?),
        _ => (p.first()?, p.get(1)?),
    };
    Some([(a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0])
}

impl CheckRule for Networks {
    fn id(&self) -> &'static str {
        "mep_networks"
    }
    fn finished_only(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let any: bool =
            m.db.query_row("SELECT EXISTS(SELECT 1 FROM mep_run)", [], |r| r.get(0))?;
        if !any {
            return Ok(());
        }
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        let all = match m.mep_check_all() {
            Ok(v) => v,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            // a damaged run must not silence the other rules
            Err(e) => {
                s.add(
                    Severity::Error,
                    vec![],
                    None,
                    "mep.issue.network",
                    vec![("message", e.to_string())],
                    Fix::None,
                    Measure::flag(),
                );
                s.done();
                return Ok(());
            }
        };
        let broken = |c: &MepSystemCheck| {
            let is = |i: &MepIssue| matches!(i, MepIssue::Broken { .. });
            c.kind != SystemKind::Power && c.issues.iter().any(is)
        };
        // several risers of one system are no fault; only what is broken asks for the ports again
        let mut apart: HashSet<i64> = HashSet::new();
        if all.iter().any(broken) {
            let ports = m.component_ports(None)?;
            for c in all.iter().filter(|c| broken(c)) {
                if m.mep_parts_independent(c.system, &ports)? {
                    apart.insert(c.system);
                }
            }
        }
        let is_error = |c: &MepSystemCheck, i: &MepIssue| {
            i.is_error() && !(matches!(i, MepIssue::Broken { .. }) && apart.contains(&c.system))
        };
        let mut seen: HashSet<String> = HashSet::new();
        // errors first: they are not the ones to fall over the cap
        for errors in [true, false] {
            for c in all.iter().filter(|c| !c.runs.is_empty()) {
                // a vessel drain with no flow given is a note of the check, not a fault
                let fault = |i: &&MepIssue| !matches!(i, MepIssue::NoDesignFlow) && is_error(c, i) == errors;
                for i in c.issues.iter().filter(fault) {
                    let mut els = elements(c, i);
                    els.retain(|k| w.in_level(m, &k.0, k.1));
                    if !els.iter().any(|k| w.has(&k.0, k.1)) {
                        continue;
                    }
                    els.truncate(LISTED);
                    let mut args = i.args();
                    // the first argument tells findings apart: two connectors of one device
                    if let Some(n) = args.iter().position(|a| a.0 == "connector") {
                        args.swap(0, n);
                    }
                    args.push(("system", c.name.clone()));
                    if !seen.insert(format!("{} {els:?} {args:?}", i.key())) {
                        continue;
                    }
                    let at = place(m, i, &els);
                    let sev = if errors { Severity::Error } else { Severity::Warning };
                    s.add(sev, els, at, i.key(), args, Fix::None, Measure::flag());
                }
            }
        }
        s.done();
        Ok(())
    }
}
