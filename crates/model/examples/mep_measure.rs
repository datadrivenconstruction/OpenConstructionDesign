// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Findings of a model by the country rules, before and after the repair. Edits the given file.
use std::collections::BTreeMap;

use ddc_model::{MepIssue, Model};

fn count(m: &Model, tag: &str) {
    let mut n: BTreeMap<String, usize> = BTreeMap::new();
    for c in m.mep_check_all().unwrap() {
        for i in &c.issues {
            let key = match i {
                MepIssue::RuleFail { rule, .. } => *rule,
                i => i.key(),
            };
            *n.entry(key.to_string()).or_default() += 1;
        }
    }
    let hits = m.mep_clashes(None, 1e-6).map(|c| c.len());
    println!("{tag} country={} structure_clashes={hits:?} {n:?}", m.mep_profile().unwrap().id);
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut m = Model::open(&a[1]).unwrap();
    count(&m, "as_saved");
    m.set_mep_country(&a[2]).unwrap();
    count(&m, "before");
    let mut runs: Vec<i64> = m
        .mep_check_all()
        .unwrap()
        .iter()
        .flat_map(|c| &c.issues)
        .filter_map(|i| match i {
            MepIssue::RuleFail { run, .. } => Some(*run),
            _ => None,
        })
        .collect();
    runs.sort();
    runs.dedup();
    let mut done: BTreeMap<String, usize> = BTreeMap::new();
    for r in runs {
        match m.mep_repair_run(r) {
            Ok(x) => {
                for k in x.fixed {
                    *done.entry(format!("fixed {k}")).or_default() += 1;
                }
                for k in x.refused {
                    *done.entry(format!("refused {k}")).or_default() += 1;
                }
            }
            Err(e) => *done.entry(format!("run not repaired: {e}")).or_default() += 1,
        }
    }
    println!("repair {done:?}");
    count(&m, "after");
}
