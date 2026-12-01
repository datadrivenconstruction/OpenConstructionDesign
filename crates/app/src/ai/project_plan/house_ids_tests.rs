// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A revision of a house, id by id: what stood there, what stands there now, and what a person
//! had put on it. `OCD_PRINT_IDS` prints every line.

use std::collections::BTreeSet;
use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_ai::{Limits, Mode, Part};
use ddc_model::RowKind;
use rusqlite::types::Value;
use serde_json::{json, Value as J};

use super::item_numbers_tests::{deletes, elements, Key};
use crate::ai::rows::ELEMENT_TABLES;
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;

/// The answer of a tool that an element's pin stopped.
const REFUSED: i64 = -1;

const WAIT: Duration = Duration::from_secs(180);

/// Past the capture of the test harness.
fn say(s: &str) {
    if std::env::var_os("OCD_PRINT_IDS").is_some() {
        let _ = writeln!(std::io::stderr(), "{s}");
    }
}

/// What the card says of locks: the rows it lists, each with its item and its cells before, and
/// the issues that speak of a lock.
struct Locks {
    rows: Vec<(Option<u32>, Vec<Option<String>>)>,
    issues: Vec<String>,
}

/// One tool call, then Apply: the deletions of the answer, of the card and of the steps by name.
fn step(ed: &mut Editor, tool: &str, args: J) -> (i64, BTreeSet<Key>, BTreeSet<Key>, Locks) {
    let provider = ScriptedProvider::new(vec![
        vec![Script::Tool { name: tool.into(), args }],
        vec![Script::Text("done".into())],
    ]);
    let cfg = SessionCfg {
        provider: provider.clone(),
        profile: fake::profile(),
        limits: Limits::default(),
        session: "house-ids".into(),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = crate::ai::headless::plain_view(ed);
    let mut s = UiSession::start(ed, cfg, view).unwrap();
    assert!(s.wait_idle(ed, WAIT), "setup: the session did not open");
    let view = crate::ai::headless::plain_view(ed);
    s.send_turn(ed, "go".to_string(), view, Mode::Propose).unwrap();
    assert!(s.wait_idle(ed, WAIT), "setup: {}", s.idle_report());
    let mut reply = String::new();
    for r in provider.requests().last() {
        for p in r.messages.iter().flat_map(|m| m.parts.iter()) {
            if let Part::ToolResult { content, .. } = p {
                reply = content.clone();
            }
        }
    }
    let parsed: J = serde_json::from_str(&reply).unwrap_or(J::Null);
    if parsed["error"].as_str().is_some_and(|e| e.contains("pinned")) {
        assert!(s.plan().is_none_or(|p| p.items.is_empty()), "a refused revision drafted something");
        s.end();
        return (REFUSED, BTreeSet::new(), BTreeSet::new(), Locks { rows: vec![], issues: vec![] });
    }
    let answer = parsed["changes"]["deleted"].as_i64().unwrap_or_else(|| panic!("setup: {tool}: {reply}"));
    let plan = s.plan().unwrap_or_else(|| panic!("setup: no plan")).clone();
    if !plan.unreviewed.is_empty() || s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(ed, WAIT));
    }
    if !s.can_apply() {
        s.allow_large(true);
        assert!(s.wait_idle(ed, WAIT));
    }
    s.apply(ed).unwrap_or_else(|e| panic!("setup: apply: {e:?}: {:?}", plan.issues));
    assert!(s.wait_idle(ed, WAIT), "setup: Apply");
    s.end();
    assert!(!plan.truncated, "setup: the card shows a part of the plan");
    say(&format!("IDS {tool}: answer {answer}, kept by hand {}", reply.matches("changed by hand").count()));
    let card = plan
        .diff
        .iter()
        .filter(|e| e.kind == RowKind::Deleted && ELEMENT_TABLES.contains(&e.key.0.as_str()))
        .map(|e| e.key.clone())
        .collect();
    let gone = |e: &&crate::ai::plan::ElemDiff| e.key.0 == "param_lock" && e.kind == RowKind::Deleted;
    let rows = plan
        .diff
        .iter()
        .filter(gone)
        .map(|e| (e.item, e.cells.iter().map(|c| c.before.clone()).collect()))
        .collect();
    let issues = plan.issues.iter().map(|i| i.text_key.to_string()).filter(|k| k.contains("lock")).collect();
    (answer, card, deletes(&plan.compiled.steps), Locks { rows, issues })
}

/// What a person put on elements, with its text: (what, element, text).
fn marks(ed: &Editor) -> BTreeSet<(String, Key, String)> {
    let mut out = BTreeSet::new();
    for (table, sql) in [
        ("param_lock", "SELECT 'lock', tbl, id, '' FROM param_lock WHERE name='Fire rating'"),
        ("prop", "SELECT lower(key), kind, ref, CAST(value AS TEXT) FROM prop WHERE key IN ('Note','Mark')"),
        ("el_pin", "SELECT 'pin', kind, ref, '' FROM el_pin"),
    ] {
        let has = "SELECT 1 FROM sqlite_master WHERE name=?1";
        if ed.model.sql().query_row(has, [table], |_| Ok(())).is_err() {
            continue;
        }
        let mut st = ed.model.sql().prepare(sql).unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), r.get(3)?))).unwrap();
        out.extend(rows.map(Result::unwrap));
    }
    out
}

fn run(what: &str) {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    step(&mut ed, "generate_project", json!({"spec": {"typology": "house", "floors": 2, "lang": "en"}}));
    let keys: Vec<Key> = elements(&ed).into_keys().collect();
    match what {
        "lock" => {
            let l: Vec<(&str, i64, &str)> = keys.iter().map(|k| (k.0.as_str(), k.1, "Fire rating")).collect();
            ed.model.set_param_lock(&l).unwrap();
        }
        "pin" => {
            let p: Vec<(&str, i64)> = keys.iter().filter(|k| k.0 == "mep_run").map(|k| (k.0.as_str(), k.1)).collect();
            ed.model.pin(&p).unwrap();
        }
        "note" | "mark" => {
            let key = if what == "note" { "Note" } else { "Mark" };
            for k in &keys {
                let text = Value::Text(format!("{what} of {} {}", k.0, k.1));
                ed.model.set_prop(&k.0, k.1, key, Some((text, ""))).unwrap();
            }
        }
        _ => {}
    }
    ed.reload().unwrap();
    let before = elements(&ed);
    let mine = |x: &(String, Key, String)| x.0 == what;
    let put: BTreeSet<_> = marks(&ed).into_iter().filter(mine).collect();
    assert!(what == "bare" || !put.is_empty(), "setup: {what}");
    let (answer, card, named, locks) = step(&mut ed, "revise_project", json!({"changes": {"floors": 3}}));
    let after = elements(&ed);
    let kept: BTreeSet<_> = marks(&ed).into_iter().filter(mine).collect();
    // by the commands of the plan and the rows alone
    let real: BTreeSet<Key> =
        before.keys().filter(|k| !after.contains_key(*k) || named.contains(*k)).cloned().collect();
    if what == "pin" {
        // a pinned duct stops the whole revision: nothing is lost
        assert_eq!((answer, after == before, kept == put), (REFUSED, true, true), "{what}");
        return;
    }
    let lost: BTreeSet<Key> = put.difference(&kept).map(|x| x.1.clone()).collect();
    say(&format!(
        "IDS {what}: before {}, answer {answer}, card {}, named or gone {}, put {}, not as put {}",
        before.len(),
        card.len(),
        real.len(),
        put.len(),
        lost.len()
    ));
    let all: BTreeSet<&Key> = card.iter().chain(&real).chain(&lost).collect();
    for k in all {
        let (was, now) = (before.get(k), after.get(k));
        // the row without its id, at another id of the same table
        let body = |r: &String| r.split_once(", ").map(|x| x.1.to_string());
        let moved: Vec<i64> = after
            .iter()
            .filter(|(o, r)| o.0 == k.0 && *o != k && body(r) == was.and_then(body))
            .map(|(o, _)| o.1)
            .collect();
        let data = match (put.iter().any(|p| p.1 == *k), kept.iter().any(|p| p.1 == *k)) {
            (false, _) => "none put",
            (true, false) => "lost",
            (true, true) if real.contains(k) => "now on another element",
            (true, true) => "kept",
        };
        say(&format!(
            "IDS {what} {}:{}: card {}, named {}, gone {}, equal row {}, same row at {moved:?}, data {data}\n  was {}\n  now {}",
            k.0,
            k.1,
            card.contains(k),
            named.contains(k),
            now.is_none(),
            was == now,
            was.map_or("-", |s| s.as_str()),
            now.map_or("-", |s| s.as_str())
        ));
    }
    say(&format!("IDS {what} locks on the card: {} rows, issues {:?}, first {:?}", locks.rows.len(), locks.issues, locks.rows.first()));
    if what == "lock" {
        assert_eq!(lost.len(), 28, "setup: the locks lost");
        // as it is: a row of the lock table for each, under no item, and no issue about locks
        assert_eq!(locks.rows.len(), lost.len());
        assert!(locks.rows.iter().all(|r| r.0.is_none() && r.1.contains(&Some("mep_run".to_string()))));
        assert!(locks.issues.is_empty(), "{:?}", locks.issues);
    }
    let over: Vec<&Key> = card.difference(&real).collect();
    let under: Vec<&Key> = real.difference(&card).collect();
    assert!(
        card == real && answer == real.len() as i64,
        "{what}: answer {answer}, card {}, real {}; only on the card {over:?}; only real {under:?}",
        card.len(),
        real.len()
    );
}

#[test]
fn a_revised_house_by_id() {
    run("bare");
}

#[test]
fn a_revised_house_by_id_with_locks() {
    run("lock");
}

#[test]
fn a_revised_house_by_id_with_pins() {
    run("pin");
}

#[test]
fn a_revised_house_by_id_with_notes() {
    run("note");
}

#[test]
fn a_revised_house_by_id_with_marks() {
    run("mark");
}
