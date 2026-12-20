// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cost over time: the cost of a task is spread evenly over its days; a milestone spends its
//! cost on its day. The cumulative column is the S-curve of the plan.

use super::{Task, Timed};

#[derive(Clone, Debug, PartialEq)]
pub struct CashPoint {
    pub day: i64,
    pub spent: f64,
    pub cumulative: f64,
}

/// One point per day from the first start to the last finish (a milestone at the end adds its
/// day). Empty when no task has a cost or a day.
pub fn cash_flow(tasks: &[Task], timed: &[Timed]) -> Vec<CashPoint> {
    let pairs: Vec<(&Task, &Timed)> = tasks.iter().zip(timed).filter(|(t, _)| t.cost.is_finite()).collect();
    let Some(first) = pairs.iter().map(|(_, tm)| tm.start).min() else {
        return vec![];
    };
    let last = pairs.iter().map(|(_, tm)| tm.finish.max(tm.start + 1)).max().unwrap_or(first + 1);
    let mut spent = vec![0.0f64; (last - first).max(0) as usize];
    for (t, tm) in &pairs {
        let d = tm.finish - tm.start;
        if d <= 0 {
            spent[(tm.start - first) as usize] += t.cost;
        } else {
            let per = t.cost / d as f64;
            for day in tm.start..tm.finish {
                spent[(day - first) as usize] += per;
            }
        }
    }
    let mut cum = 0.0;
    spent
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            cum += s;
            CashPoint { day: first + i as i64, spent: s, cumulative: cum }
        })
        .collect()
}
