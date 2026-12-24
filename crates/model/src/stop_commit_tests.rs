// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A stop at any poll point of a step leaves the model as it was before it or as after all of it.

use crate::{CompSpec, Error, Model};
use ddc_geom::cancel;
use std::collections::BTreeMap;

struct Case {
    m: Model,
    level: i64,
    types: Vec<i64>,
    first: i64,
}

fn case() -> Case {
    let def = serde_json::json!({"name": "Block", "unit": "mm",
        "params": [{"name": "W", "type": "length", "unit": "mm", "default": 200}],
        "parts": [{"use": "box", "name": "Body", "w": "W", "d": 200, "h": 80, "fillet": 20}],
        "types": [{"name": "A", "values": {"W": 200}}, {"name": "B", "values": {"W": 400}}]});
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let (family, _) = m.define_family_json(&def.to_string()).unwrap().unwrap();
    let types: Vec<i64> = m.comp_types(family).unwrap().iter().map(|t| t.0).collect();
    let first = m.add_component(&CompSpec::at(level, types[0], 0.0, 0.0)).unwrap();
    Case { m, level, types, first }
}

/// Every table, rows in a fixed order.
fn dump(m: &Model) -> BTreeMap<String, Vec<String>> {
    let db = m.sql();
    let names: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND sql NOT LIKE 'CREATE VIRTUAL%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    names
        .into_iter()
        .map(|n| {
            let mut st = db.prepare(&format!("SELECT * FROM \"{n}\"")).unwrap();
            let cols = st.column_count();
            let mut rows: Vec<String> = st
                .query_map([], |r| {
                    let row: rusqlite::Result<Vec<rusqlite::types::Value>> = (0..cols).map(|i| r.get(i)).collect();
                    Ok(format!("{:?}", row?))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect();
            rows.sort();
            (n, rows)
        })
        .collect()
}

/// The AI Apply: several operations in one transaction, the recompute once at the end.
fn apply(c: &mut Case) -> Result<(), Error> {
    let (level, ty, first) = (c.level, c.types[1], c.first);
    c.m.atomic("wall_ai_plan", |m| {
        m.with_derived_held(|m| {
            m.add_component(&CompSpec::at(level, ty, 2.0, 0.0))?;
            m.set_components_type(&[first], ty)
        })
    })
}

/// Replace type as the dialog runs it.
fn replace(c: &mut Case) -> Result<(), Error> {
    let (ty, first) = (c.types[1], c.first);
    c.m.step(|m| m.set_components_type(&[first], ty)).map(|_| ())
}

fn stopped_anywhere(run: fn(&mut Case) -> Result<(), Error>) {
    let (mut a, mut b) = (case(), case());
    run(&mut a).unwrap();
    run(&mut b).unwrap();
    let (full, again) = (dump(&a.m), dump(&b.m));
    // tables holding clock or random values differ between two whole runs
    let fixed: Vec<&String> = full.keys().filter(|k| full.get(*k) == again.get(*k)).collect();
    for t in ["comp", "comp_qty"] {
        assert!(fixed.iter().any(|k| *k == t), "{t} is compared");
    }
    let mut c = case();
    let before = dump(&c.m);
    let mut stops = 0;
    for n in 1..100_000 {
        let tok = cancel::Token::new();
        cancel::trip_at(Some(cancel::checks() + n));
        let r = cancel::scope(&tok, || run(&mut c));
        cancel::trip_at(None);
        let now = dump(&c.m);
        match r {
            Err(e) => {
                assert!(now == before, "stop at check {n} ({e}) left a part of the step");
                stops += 1;
            }
            Ok(()) => {
                for t in &fixed {
                    assert_eq!(now.get(*t), full.get(*t), "stop at check {n} was committed: {t}");
                }
                assert!(stops > 0, "nothing was polled");
                return;
            }
        }
    }
    panic!("the step never ran to its end");
}

#[test]
fn a_stop_leaves_the_apply_whole_or_not_at_all() {
    stopped_anywhere(apply);
}

#[test]
fn a_stop_leaves_replace_type_whole_or_not_at_all() {
    stopped_anywhere(replace);
}

/// The time of the step runs out at each poll point in turn: a step that commits is whole.
fn expired_anywhere(run: fn(&mut Case) -> Result<(), Error>) {
    let (mut a, mut b) = (case(), case());
    run(&mut a).unwrap();
    run(&mut b).unwrap();
    let (full, again) = (dump(&a.m), dump(&b.m));
    let fixed: Vec<&String> = full.keys().filter(|k| full.get(*k) == again.get(*k)).collect();
    let mut kept = 0;
    let mut c = case();
    for n in 1..100_000 {
        let before = dump(&c.m);
        let tok = cancel::Token::new();
        cancel::expire_at(Some(cancel::checks() + n));
        let r = cancel::scope(&tok, || run(&mut c));
        let done = !cancel::trip_pending();
        cancel::trip_at(None);
        let now = dump(&c.m);
        match r {
            Err(e) => assert!(now == before, "time out at check {n} ({e}) left a part of the step"),
            Ok(()) => {
                for t in &fixed {
                    assert_eq!(now.get(*t), full.get(*t), "time out at check {n} was committed: {t}");
                }
                if !done {
                    assert!(kept > 0, "a whole result was thrown away for its time alone");
                    return;
                }
                kept += 1;
                c = case();
            }
        }
    }
    panic!("the step never ran to its end");
}

#[test]
fn a_time_out_keeps_a_whole_apply() {
    expired_anywhere(apply);
}

#[test]
fn a_time_out_keeps_a_whole_replace_type() {
    expired_anywhere(replace);
}

#[test]
fn after_a_time_out_a_cancel_or_a_heard_stop_still_takes_the_step_back() {
    let turn = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    for way in ["cancel", "cancel first", "turn", "heard"] {
        let mut c = case();
        let before = dump(&c.m);
        let tok = cancel::Token::new();
        let tok = if way == "turn" { tok.following(turn.clone()) } else { tok };
        if way == "cancel first" {
            tok.cancel();
        }
        tok.expire();
        if way == "cancel" {
            tok.cancel();
        }
        let r = cancel::scope(&tok, || {
            if way == "heard" {
                assert!(cancel::requested());
            }
            replace(&mut c)
        });
        assert!(r.is_err() && dump(&c.m) == before, "{way}: {r:?}");
    }
}
