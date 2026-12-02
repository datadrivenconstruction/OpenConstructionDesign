// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ai.autonomy` driven as a person drives it: a turn makes a card, the frame decides on Apply.
use super::*;
use crate::editor::Editor;
use ddc_ai::catalog::Autonomy;
use ddc_ai::fake::Script;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);

fn walls(a: &EditorApp) -> i64 {
    a.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
}

fn app(mode: Autonomy) -> EditorApp {
    let a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    crate::ai::autonomy::set(&a.ed.model, mode).unwrap();
    a
}

/// `n` separate walls on the row `y` (rows 10 m apart never touch).
fn make(n: usize, y: f64) -> (&'static str, serde_json::Value) {
    let items: Vec<_> = (0..n).map(|i| serde_json::json!({"a": [i as f64 * 6.0, y], "b": [i as f64 * 6.0 + 5.0, y]})).collect();
    ("create_elements", serde_json::json!({"title": "Walls", "cat": "wall", "items": items}))
}

fn delete_walls() -> (&'static str, serde_json::Value) {
    ("delete_elements", serde_json::json!({"title": "Remove", "target": {"filter": "cat=wall"}}))
}

/// One turn with one tool call; the card is up and a frame has run, so the decision was made.
fn turn(a: &mut EditorApp, tool: (&str, serde_json::Value)) {
    let provider = ddc_ai::fake::ScriptedProvider::new(vec![
        vec![Script::Tool { name: tool.0.into(), args: tool.1 }],
        vec![Script::Text("done".into())],
    ]);
    let cfg = crate::ai::SessionCfg {
        provider,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: format!("autonomy-{:?}", std::thread::current().id()),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = crate::ai::ViewCtx {
        view: "plan".to_string(),
        level: a.ed.level,
        units: a.ed.tool.units,
        ..Default::default()
    };
    let mut s = crate::ai::UiSession::start(&a.ed, cfg, view.clone()).unwrap();
    assert!(s.wait_idle(&mut a.ed, WAIT));
    s.send_turn(&a.ed, "go".to_string(), view, Mode::Propose).unwrap();
    assert!(s.wait_idle(&mut a.ed, WAIT));
    let rev = s.plan_rev();
    s.review(Some(rev));
    assert!(s.wait_idle(&mut a.ed, WAIT));
    with_session(|x| *x = Some(s));
    let facts = Facts::read();
    with(|st| {
        st.shown_rev = facts.plan_rev;
        st.auto_rev = None;
        st.auto_apply(a, &facts);
    });
}

fn can_apply() -> bool {
    with_session(|s| s.as_ref().is_some_and(|u| u.can_apply()))
}

fn end() {
    drop(with_session(|x| x.take()));
}

#[test]
fn ask_leaves_the_card_for_the_person() {
    let mut a = app(Autonomy::Ask);
    turn(&mut a, make(1, 0.0));
    assert_eq!(walls(&a), 0);
    assert!(can_apply(), "the card waits for Apply");
    end();
}

#[test]
fn small_applies_a_small_plan_as_one_undo_step() {
    let mut a = app(Autonomy::Small);
    let top = a.ed.model.op_top().unwrap_or(0);
    turn(&mut a, make(3, 0.0));
    assert_eq!(walls(&a), 3);
    assert_eq!(a.ed.model.op_top().unwrap_or(0), top + 1, "one undo step");
    end();
    a.ed.undo();
    assert_eq!(walls(&a), 0);
}

#[test]
fn small_asks_over_its_size() {
    let mut a = app(Autonomy::Small);
    turn(&mut a, make(21, 0.0));
    assert_eq!(walls(&a), 0, "21 elements are over the default of 20");
    end();
    a.ed.model.set_ai_policy(crate::ai::autonomy::SMALL_KEY, "25").unwrap();
    turn(&mut a, make(21, 10.0));
    assert_eq!(walls(&a), 21, "the project's own size");
    end();
}

#[test]
fn a_deletion_waits_in_small_and_goes_in_auto() {
    let mut a = app(Autonomy::Auto);
    turn(&mut a, make(3, 0.0));
    end();
    assert_eq!(walls(&a), 3);
    crate::ai::autonomy::set(&a.ed.model, Autonomy::Small).unwrap();
    turn(&mut a, delete_walls());
    assert_eq!(walls(&a), 3, "a deletion waits for Apply");
    assert!(can_apply());
    end();
    crate::ai::autonomy::set(&a.ed.model, Autonomy::Auto).unwrap();
    turn(&mut a, delete_walls());
    assert_eq!(walls(&a), 0);
    end();
}

#[test]
fn auto_applies_a_big_plan_alone() {
    let mut a = app(Autonomy::Auto);
    turn(&mut a, make(40, 0.0));
    assert_eq!(walls(&a), 40);
    end();
}

#[test]
fn sixty_deletions_wait_in_every_mode() {
    for mode in [Autonomy::Ask, Autonomy::Small, Autonomy::Auto] {
        let mut a = app(Autonomy::Auto);
        turn(&mut a, make(60, 0.0));
        end();
        assert_eq!(walls(&a), 60);
        crate::ai::autonomy::set(&a.ed.model, mode).unwrap();
        turn(&mut a, delete_walls());
        assert_eq!(walls(&a), 60, "{mode:?}: 60 deletions wait for the person");
        end();
    }
}
