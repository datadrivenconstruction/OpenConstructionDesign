// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One size for a whole line: the runs that carry on from a run up to the next branch or unit, or
//! all runs of its kind in the system. Bends, tees and transitions come from the network itself.

use std::collections::BTreeSet;

use super::invalid;
use crate::{Error, Model};

/// How far a size is carried from one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MepScope {
    /// Along runs that meet end to end, up to a branch (also one in the middle of a run) or a unit.
    Line,
    /// Every run of the same kind in the system.
    System,
}

impl Model {
    /// The runs of the scope, run `id` included, by id.
    pub fn mep_line(&self, id: i64, scope: MepScope) -> Result<Vec<i64>, Error> {
        let s = self.mep_run(id)?;
        let mut same = BTreeSet::new();
        for r in self.mep_runs(Some(s.system))? {
            if self.mep_run(r)?.section.domain == s.section.domain {
                same.insert(r);
            }
        }
        if scope == MepScope::System {
            return Ok(same.into_iter().collect());
        }
        let net = self.mep_network(Some(s.system))?;
        // two run ends and no unit: the line carries on; a tap has three arms
        let links: Vec<(i64, i64)> = net
            .nodes
            .iter()
            .filter(|n| n.port.is_none())
            .filter_map(|n| match n.arms[..] {
                [(a, 0 | 1), (b, 0 | 1)] => Some((a, b)),
                _ => None,
            })
            .collect();
        // a branch in the middle of a run: the run is taken, the line does not go on past it
        let tapped: BTreeSet<i64> =
            net.nodes.iter().flat_map(|n| &n.arms).filter(|a| a.1 == 2).map(|a| a.0).collect();
        let mut line = BTreeSet::from([id]);
        let mut todo = vec![id];
        while let Some(r) = todo.pop() {
            if tapped.contains(&r) {
                continue;
            }
            for &(a, b) in &links {
                let next = if a == r { b } else if b == r { a } else { continue };
                if same.contains(&next) && line.insert(next) {
                    todo.push(next);
                }
            }
        }
        Ok(line.into_iter().collect())
    }

    /// Gives `runs` the section size, material and nominal size of run `from`, in one undo step;
    /// nothing changes when the network has no room for it. Returns how many runs changed.
    pub fn mep_set_line_size(&mut self, from: i64, runs: &[i64]) -> Result<usize, Error> {
        let src = self.mep_run(from)?;
        let mut new = vec![];
        for &id in runs {
            let mut s = self.mep_run(id)?;
            let old = (s.section.shape, s.dn, s.material);
            if s.system != src.system || s.section.domain != src.section.domain {
                return invalid(format!("run {id} is of another network than run {from}"));
            }
            if old == (src.section.shape, src.dn, src.material) {
                continue;
            }
            s.section.shape = src.section.shape;
            s.section.wall = src.section.wall;
            s.material = src.material;
            s.dn = src.dn;
            new.push((id, s));
        }
        if new.is_empty() {
            return Ok(0);
        }
        let was_ok = self.net_builds(src.system);
        self.mep_group("mep_run_edit", |m| {
            for (id, s) in &new {
                m.update_mep_run(*id, s)?;
            }
            m.mep_valid(src.system, was_ok).map_err(|_| Error::Invalid("mep.err.no_room".into()))
        })?;
        Ok(new.len())
    }
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
