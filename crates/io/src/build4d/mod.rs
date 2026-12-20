// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Basic 4D/5D on the model side: construction tasks linked to elements, a critical-path
//! schedule, the build state of an element on a day, task cost spread over time, price lists,
//! and exchange with planning tools (MSPDI project XML, IFC4 `IfcTask`). The ERP stays the place
//! for full planning and cost control; this module gives it clean model-side data.
//!
//! Days count from the project start (day 0), in calendar days. A task of duration `d` occupies
//! days `start .. start + d`; a task of duration 0 is a milestone.

mod cashflow;
mod ifc_tasks;
mod mspdi;
mod prices;
mod xlsx_out;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};

pub use cashflow::{cash_flow, CashPoint};
pub use ifc_tasks::write_ifc_tasks;
pub use mspdi::{read_mspdi, write_mspdi, Imported};
pub use prices::{normalize_unit, parse_number, price_list_from_rows, read_price_csv, read_price_xlsx, Price, PriceList, Skipped};
pub use xlsx_out::write_plan_xlsx;

/// How a task depends on its predecessor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepKind {
    FinishStart,
    StartStart,
    FinishFinish,
    StartFinish,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dep {
    pub pred: String,
    pub kind: DepKind,
    /// Days; negative is a lead.
    pub lag: i64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Task {
    pub id: String,
    pub name: String,
    /// Calendar days, >= 0.
    pub duration: i64,
    pub deps: Vec<Dep>,
    /// Element ids (GlobalId or model id as text) built by this task.
    pub elements: Vec<String>,
    /// Cost of the task in the plan currency.
    pub cost: f64,
}

/// A task placed in time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timed {
    pub id: String,
    pub start: i64,
    pub finish: i64,
    /// Total float in days; 0 is on the critical path.
    pub slack: i64,
}

impl Timed {
    pub fn critical(&self) -> bool {
        self.slack == 0
    }
}

/// Earliest start of every task (critical path method), in the order of `tasks`.
/// Fails on a duplicate id, an unknown predecessor, a negative duration or a cycle.
pub fn schedule(tasks: &[Task]) -> Result<Vec<Timed>, String> {
    let mut idx: HashMap<&str, usize> = HashMap::with_capacity(tasks.len());
    for (i, t) in tasks.iter().enumerate() {
        if t.duration < 0 {
            return Err(format!("task {}: negative duration {}", t.id, t.duration));
        }
        if idx.insert(t.id.as_str(), i).is_some() {
            return Err(format!("duplicate task id {}", t.id));
        }
    }
    // succ[p] = (successor, kind, lag)
    let mut succ: Vec<Vec<(usize, DepKind, i64)>> = vec![vec![]; tasks.len()];
    let mut indeg = vec![0usize; tasks.len()];
    for (s, t) in tasks.iter().enumerate() {
        for d in &t.deps {
            let Some(&p) = idx.get(d.pred.as_str()) else {
                return Err(format!("task {}: unknown predecessor {}", t.id, d.pred));
            };
            succ[p].push((s, d.kind, d.lag));
            indeg[s] += 1;
        }
    }
    let mut order: Vec<usize> = Vec::with_capacity(tasks.len());
    let mut ready: Vec<usize> = (0..tasks.len()).rev().filter(|&i| indeg[i] == 0).collect();
    while let Some(i) = ready.pop() {
        order.push(i);
        for &(s, _, _) in succ[i].iter().rev() {
            indeg[s] -= 1;
            if indeg[s] == 0 {
                ready.push(s);
            }
        }
    }
    if order.len() < tasks.len() {
        let stuck = (0..tasks.len()).find(|&i| indeg[i] > 0).map(|i| tasks[i].id.as_str()).unwrap_or("?");
        return Err(format!("dependency cycle through task {stuck}"));
    }
    let dur: Vec<i64> = tasks.iter().map(|t| t.duration).collect();
    let mut es = vec![0i64; tasks.len()];
    for &p in &order {
        for &(s, kind, lag) in &succ[p] {
            let need = match kind {
                DepKind::FinishStart => es[p] + dur[p] + lag,
                DepKind::StartStart => es[p] + lag,
                DepKind::FinishFinish => es[p] + dur[p] + lag - dur[s],
                DepKind::StartFinish => es[p] + lag - dur[s],
            };
            es[s] = es[s].max(need);
        }
    }
    let end = (0..tasks.len()).map(|i| es[i] + dur[i]).max().unwrap_or(0);
    let mut lf = vec![end; tasks.len()];
    for &p in order.iter().rev() {
        for &(s, kind, lag) in &succ[p] {
            let ls_s = lf[s] - dur[s];
            let limit = match kind {
                DepKind::FinishStart => ls_s - lag,
                DepKind::StartStart => ls_s - lag + dur[p],
                DepKind::FinishFinish => lf[s] - lag,
                DepKind::StartFinish => lf[s] - lag + dur[p],
            };
            lf[p] = lf[p].min(limit);
        }
    }
    Ok(tasks
        .iter()
        .enumerate()
        .map(|(i, t)| Timed {
            id: t.id.clone(),
            start: es[i],
            finish: es[i] + dur[i],
            slack: lf[i] - (es[i] + dur[i]),
        })
        .collect())
}

/// State of an element on a day, for 4D playback colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuildState {
    Future,
    UnderConstruction,
    Built,
}

/// State of every element linked to a task during `day`: built when all its tasks have
/// finished, under construction when one of them has started, future otherwise. Elements not
/// linked to any task are not in the map (the view shows them as they are).
pub fn element_states(tasks: &[Task], timed: &[Timed], day: i64) -> BTreeMap<String, BuildState> {
    let mut out: BTreeMap<String, BuildState> = BTreeMap::new();
    for (t, tm) in tasks.iter().zip(timed) {
        let st = if tm.finish <= day {
            BuildState::Built
        } else if tm.start <= day {
            BuildState::UnderConstruction
        } else {
            BuildState::Future
        };
        for e in &t.elements {
            let cur = out.entry(e.clone()).or_insert(st);
            *cur = combine(*cur, st);
        }
    }
    out
}

fn combine(a: BuildState, b: BuildState) -> BuildState {
    use BuildState::*;
    match (a, b) {
        (Built, Built) => Built,
        (Future, Future) => Future,
        _ => UnderConstruction,
    }
}

/// What an element offers to a link rule.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ElemInfo {
    pub id: String,
    pub storey: String,
    pub category: String,
    pub zone: String,
}

/// Elements of a task chosen by level, category and zone; an empty field matches all.
/// Comparison ignores case and surrounding spaces.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct LinkRule {
    pub storey: String,
    pub category: String,
    pub zone: String,
}

impl LinkRule {
    pub fn matches(&self, e: &ElemInfo) -> bool {
        let ok = |want: &str, have: &str| {
            let w = want.trim();
            w.is_empty() || w.to_lowercase() == have.trim().to_lowercase()
        };
        ok(&self.storey, &e.storey) && ok(&self.category, &e.category) && ok(&self.zone, &e.zone)
    }

    /// Ids of the matching elements, in the order given.
    pub fn select(&self, elems: &[ElemInfo]) -> Vec<String> {
        elems.iter().filter(|e| self.matches(e)).map(|e| e.id.clone()).collect()
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Date of a day count since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `YYYY-MM-DD` (a time part after `T` is ignored) to days since 1970-01-01.
pub fn parse_date(s: &str) -> Option<i64> {
    let date = s.trim().split('T').next()?;
    let mut it = date.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: u32 = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.parse().ok()?;
    if it.next().is_some() || !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let z = days_from_civil(y, m, d);
    (civil_from_days(z) == (y, m, d)).then_some(z)
}

pub fn format_date(z: i64) -> String {
    let (y, m, d) = civil_from_days(z);
    format!("{y:04}-{m:02}-{d:02}")
}
