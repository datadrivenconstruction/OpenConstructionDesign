// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The card and the checks name the elements whose person-made data a plan takes away.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_ai::{Limits, Mode};
use ddc_model::RowKind;
use rusqlite::types::Value;
use serde_json::{json, Value as J};

use crate::ai::validate::IssueLevel;
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;

const WAIT: Duration = Duration::from_secs(120);
const N: usize = 60;

struct Seen {
    /// Walls the card names as deleted.
    card: BTreeSet<i64>,
    gate: Vec<String>,
}

/// The calls in one turn of the chat, then Apply as the person presses it.
fn turn(ed: &mut Editor, calls: &[(&str, J)]) -> Seen {
    let mut script: Vec<Vec<Script>> =
        calls.iter().map(|(t, a)| vec![Script::Tool { name: t.to_string(), args: a.clone() }]).collect();
    script.push(vec![Script::Text("done".into())]);
    let provider = ScriptedProvider::new(script);
    let cfg = SessionCfg {
        provider: provider.clone(),
        profile: fake::profile(),
        limits: Limits::default(),
        session: "equal-row".into(),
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
    let plan = s.plan().unwrap_or_else(|| panic!("setup: no plan")).clone();
    let last = format!("{:?}", provider.requests().last().map(|r| r.messages.clone()));
    assert_eq!(plan.items.len(), calls.len(), "setup: {last}");
    assert!(!plan.truncated, "setup: the card shows a part of the plan");
    if !plan.unreviewed.is_empty() || s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(ed, WAIT));
    }
    if !s.can_apply() {
        s.allow_large(true);
        assert!(s.wait_idle(ed, WAIT));
    }
    s.apply(ed).unwrap_or_else(|e| panic!("setup: apply: {e:?}"));
    assert!(s.wait_idle(ed, WAIT), "setup: the worker did not take the Apply");
    s.end();
    Seen {
        card: plan
            .diff
            .iter()
            .filter(|e| e.kind == RowKind::Deleted && e.key.0 == "wall")
            .map(|e| e.key.1)
            .collect(),
        gate: plan
            .issues
            .iter()
            .filter(|i| i.level == IssueLevel::Block)
            .map(|i| format!("{} {:?}", i.text_key, i.args))
            .collect(),
    }
}

fn draw(from: usize) -> (&'static str, J) {
    let items: Vec<J> =
        (from..from + N).map(|k| json!({"a": [0, k as f64 * 5.0], "b": [4, k as f64 * 5.0]})).collect();
    ("create_elements", json!({"title": "Walls", "cat": "wall", "items": items}))
}

fn walls(ed: &Editor) -> Vec<(i64, String)> {
    let mut st = ed.model.sql().prepare("SELECT * FROM wall ORDER BY id").unwrap();
    let (n, id) = (st.column_count(), st.column_index("id").unwrap());
    let rows = st
        .query_map([], |r| {
            let cells = (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>()?;
            Ok((r.get::<_, i64>(id)?, format!("{cells:?}")))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// `N` walls that stay and `N` that go, each of these with a value the person locked.
fn run(redraw: bool) -> (Seen, BTreeSet<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    turn(&mut ed, &[draw(0)]);
    turn(&mut ed, &[draw(N)]);
    let before = walls(&ed);
    assert_eq!(before.len(), 2 * N, "setup: the walls");
    let gone: BTreeSet<i64> = before[N..].iter().map(|w| w.0).collect();
    let locks: Vec<(&str, i64, &str)> = gone.iter().map(|id| ("wall", *id, "Fire rating")).collect();
    assert_eq!(ed.model.set_param_lock(&locks).unwrap(), N, "setup: the locks");
    ed.reload().unwrap();

    let refs: Vec<String> = gone.iter().map(|id| format!("wall:{id}")).collect();
    let mut calls = vec![("delete_elements", json!({"title": "Delete", "target": {"refs": refs}}))];
    if redraw {
        calls.push(draw(N));
    }
    let s = turn(&mut ed, &calls);
    let after = walls(&ed);
    match redraw {
        true => assert_eq!(after, before, "setup: the rows are equal"),
        false => assert_eq!(after, before[..N], "setup: the deletion"),
    }
    assert!(ed.model.param_locks().unwrap().is_empty(), "setup: the locks are gone");
    (s, gone)
}

fn blocked(s: &Seen) -> bool {
    s.gate.iter().any(|g| g.starts_with(&format!("ai.issue.mass_delete [\"{N}\"")))
}

#[test]
fn a_plain_deletion_names_the_elements_that_lose_a_lock() {
    let (s, gone) = run(false);
    assert_eq!(s.card, gone, "{:?}", s.gate);
    assert!(blocked(&s), "{:?}", s.gate);
}

#[test]
fn equal_rows_name_the_elements_that_lose_a_lock() {
    let (s, gone) = run(true);
    let seen = format!("card {} of {}, checks {:?}", s.card.len(), gone.len(), s.gate);
    assert!(s.card == gone && blocked(&s), "{seen}");
}
