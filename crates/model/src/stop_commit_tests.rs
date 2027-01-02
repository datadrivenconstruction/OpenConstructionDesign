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

/// Paste of the device aside, as one undo step.
fn paste(c: &mut Case) -> Result<(), Error> {
    let clip = c.m.clip_copy(&[("comp", c.first)])?;
    let o = crate::PasteOpts { dx: 3.0, dy: 0.0, level: crate::PlaceLevel::Base(c.level) };
    c.m.step(|m| m.clip_paste(&clip, &o)).map(|_| ())
}

/// Three devices in a row out of one.
fn array(c: &mut Case) -> Result<(), Error> {
    let t = crate::Target::Component(c.first);
    c.m.step(|m| m.array_linear(&[t], 3, crate::Spacing::Step((1.0, 0.0)))).map(|_| ())
}

#[test]
fn a_stop_leaves_a_paste_whole_or_not_at_all() {
    stopped_anywhere(paste);
}

#[test]
fn a_stop_leaves_an_array_whole_or_not_at_all() {
    stopped_anywhere(array);
}

/// What `run` tells of its loops named `what`; a cancel asked for at count `stop` ends it.
fn told(what: &'static str, stop: u64, run: impl FnOnce() -> Result<(), Error>) -> (Result<(), Error>, Vec<(u64, u64)>) {
    let heard = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let tok = std::sync::Arc::new(cancel::Token::new());
    let (h, t) = (heard.clone(), tok.clone());
    let tick: crate::TickFn = std::sync::Arc::new(move |kind, done, total| {
        if kind == what {
            h.lock().unwrap().push((done, total));
            if done == stop {
                t.cancel();
            }
        }
    });
    let r = cancel::scope(&tok, || crate::with_ticks(tick, run));
    let all = heard.lock().unwrap().clone();
    (r, all)
}

/// 5 placements of one device are 4 copies, counted over all of them; a cancel at the second
/// stops before the third.
#[test]
fn an_array_counts_its_copies_and_stops_between_them() {
    let array = |c: &mut Case| {
        let t = crate::Target::Component(c.first);
        c.m.array_linear(&[t], 5, crate::Spacing::Step((1.0, 0.0))).map(|_| ())
    };
    let mut c = case();
    let before = dump(&c.m);
    let (r, heard) = told("copy", 2, || array(&mut c));
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert_eq!(heard, [(1, 4), (2, 4)]);
    assert!(dump(&c.m) == before);
    let (r, heard) = told("copy", 0, || array(&mut c));
    r.unwrap();
    assert_eq!(heard, [(1, 4), (2, 4), (3, 4), (4, 4)]);
}

/// A paste onto three levels is one count that only grows and ends at its total.
#[test]
fn a_paste_to_levels_is_one_count() {
    let mut c = case();
    let levels: Vec<i64> = (1..4).map(|k| c.m.add_level(&format!("U{k}"), 3.0 * f64::from(k)).unwrap()).collect();
    let clip = c.m.clip_copy_at(&[("comp", c.first)], c.level).unwrap();
    let (r, heard) = told("paste", 0, || c.m.clip_paste_levels(&clip, &levels).map(|_| ()));
    r.unwrap();
    let total = heard[0].1;
    assert!(total >= 3 && total % 3 == 0, "{heard:?}");
    assert!(heard.iter().all(|h| h.1 == total) && heard.windows(2).all(|w| w[0].0 < w[1].0), "{heard:?}");
    assert_eq!(heard.first().map(|h| h.0), Some(1));
    let before = dump(&c.m);
    let (r, _) = told("paste", total / 3 + 1, || c.m.clip_paste_levels(&clip, &levels).map(|_| ()));
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert!(dump(&c.m) == before, "the first level is not left pasted");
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
