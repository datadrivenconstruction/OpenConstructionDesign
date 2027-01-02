// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant end to end, from a waiting question to an applied plan (review AA1, AA2, AA4).
use super::*;
use crate::ai::headless::{run_with, Extras, Request};
use crate::editor::Editor;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ui::i18n::Catalog;
use ddc_ui::Lang;
use serde_json::json;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);
const LANGS: [Lang; 4] = [Lang::En, Lang::De, Lang::Es, Lang::Ar];

fn walls(a: &EditorApp) -> i64 {
    a.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
}

/// An app with a reviewed one-wall card waiting in the session, the panel looking at it.
fn waiting_card() -> EditorApp {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let wall = json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]});
    let provider = ScriptedProvider::new(vec![
        vec![Script::Tool { name: "create_elements".into(), args: wall }],
        vec![Script::Text("done".into())],
    ]);
    let cfg = crate::ai::SessionCfg {
        provider,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: format!("ux-e2e-a-{:?}", std::thread::current().id()),
        allow_snapshots: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = crate::ai::ViewCtx { view: "plan".to_string(), level: a.ed.level, units: a.ed.tool.units, ..Default::default() };
    let mut s = crate::ai::UiSession::start(&a.ed, cfg, view.clone()).unwrap();
    assert!(s.wait_idle(&mut a.ed, WAIT));
    s.send_turn(&a.ed, "a wall".to_string(), view, Mode::Propose).unwrap();
    assert!(s.wait_idle(&mut a.ed, WAIT));
    s.review(Some(s.plan_rev()));
    assert!(s.wait_idle(&mut a.ed, WAIT));
    assert!(s.can_apply(), "{:?}", s.plan().map(|p| &p.issues));
    let rev = s.plan_rev();
    with_session(|x| *x = Some(s));
    with(|st| st.shown_rev = rev);
    a
}

/// AA2: a plan a limit cut short is not written by Apply, a key or a command while the button
/// is off; the explicit "Apply the plan as it is" writes it as one undo step.
#[test]
fn a_cut_plan_waits_for_the_explicit_apply_as_is() {
    let mut a = waiting_card();
    let top = a.ed.model.op_top().unwrap();
    with(|st| {
        st.limit = Some("tokens");
        st.plan_cut = true;
        st.plan_cut_ok = false;
        st.open = false;
        st.run(&mut a, Action::Apply);
        assert!(st.open, "the refused Apply shows the card that says why");
    });
    assert_eq!(walls(&a), 0, "Apply of a cut plan waits like its button");
    assert_eq!(a.ed.model.op_top().unwrap(), top);
    with(|st| st.run(&mut a, Action::ApplyAsIs));
    let ended = with_session(|x| x.take());
    drop(ended);
    assert_eq!(walls(&a), 1);
    assert_eq!(a.ed.model.op_top().unwrap(), top + 1, "one undo step");
}

/// A plan a limit cut stays marked, with the limit named, when the turn that went on is stopped.
#[test]
fn a_stopped_continue_leaves_the_plan_marked_incomplete() {
    let mut st = super::PanelUi { limit: Some("tokens"), ..Default::default() };
    st.note_cut(false);
    assert!(st.plan_cut);
    st.limit = None;
    st.note_cut(true);
    assert!(st.cut_holds(), "Apply waits for the explicit yes");
    assert_eq!(st.cut_at, Some("tokens"));
    st.note_cut(false);
    assert!(!st.plan_cut, "a turn that finished makes it whole");
}

/// AA2: the reason on the off button names the control that is really there, in every language.
#[test]
fn the_cut_reason_names_the_apply_as_is_button() {
    for lang in LANGS {
        let cat = Catalog::new(lang);
        let (why, button) = (cat.t("ai.plan.cut_first"), cat.t("ai.plan.cut_accept"));
        assert!(why.contains(&button), "{lang:?}: {why}");
        let tip = cat.tf("ai.plan.cut_apply_tip", &[("n", "11")]);
        assert!(tip.contains("11") && tip != "ai.plan.cut_apply_tip", "{lang:?}: {tip}");
    }
    let en = Catalog::new(Lang::En).t("ai.plan.cut_first");
    assert!(!en.contains("tick"), "no checkbox is left to tick: {en}");
}

const ASKED: &str = "I would furnish the ground floor.\n\n```choices\n? Which rooms get furniture?\n- Living room and both bedrooms | sofa 2.2 m and a table for 6 in the living room, a double bed 1.6 m in each bedroom\n- Living room only | sofa and table\n```";

fn req(prompt: &str, turns: Vec<Vec<Script>>) -> (Request, Arc<ScriptedProvider>) {
    let p = ScriptedProvider::new(turns);
    let r = Request {
        prompt: prompt.into(),
        provider: p.clone(),
        profile: ddc_ai::fake::profile(),
        budget: None,
        apply: true,
        allow_large: false,
        turn_timeout: Duration::from_secs(120),
        max_tokens: None,
        max_time_s: None,
        unlimited: false,
        auto_continue: 0,
        apply_partial: false,
    };
    (r, p)
}

/// AA1: from the waiting question to the first change in one round. The recommended answer is
/// marked already, Send sends it with its meaning and the request to plan now, so a new chat
/// that never saw the question has what it needs and the model is told not to ask again.
#[test]
fn a_recommended_answer_leads_to_a_plan_without_a_second_round() {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let (q, _) = req("Furnish the house", vec![vec![Script::Text(ASKED.into())]]);
    let first = run_with(&mut ed, &q, Extras::default());
    assert!(first.items.is_empty() && first.failed.is_none(), "{first:?}");
    for lang in LANGS {
        let go = Catalog::new(lang).t("ai.ask.go_msg");
        assert_ne!(go, "ai.ask.go_msg");
        let sent = asks::default_reply(ASKED, &go);
        assert!(sent.contains("Living room and both bedrooms: sofa 2.2 m"), "{lang:?}: {sent}");
        assert!(sent.ends_with(&go), "{lang:?}: {sent}");
    }
    let sent = asks::default_reply(ASKED, &Catalog::new(Lang::En).t("ai.ask.go_msg"));
    let wall = json!({"title": "Sofa wall", "cat": "wall", "items": [{"a": [0, 0], "b": [4, 0]}]});
    let turns = vec![vec![Script::Tool { name: "create_elements".into(), args: wall }], vec![Script::Text("Planned.".into())]];
    let (q, p) = req(&sent, turns);
    let second = run_with(&mut ed, &q, Extras::default());
    assert_eq!(second.failed, None, "{second:?}");
    assert!(second.applied.is_some() && !second.answer.contains("```choices"), "{}", second.answer);
    let asked = format!("{:?}", p.requests()[0].messages);
    assert!(asked.contains("sofa 2.2 m"), "the answer reaches the model with its content");
    assert!(asked.contains("no second round of questions"), "the system rule is sent");
}

/// AA4: the norm parameters a project lacks are named in the interface language.
#[test]
fn missing_norm_parameters_are_named_in_the_interface_language() {
    let all: Vec<&str> = ddc_model::checks::norms::NORM_PARAMS.iter().map(|p| p.0).collect();
    for lang in LANGS {
        let cat = Catalog::new(lang);
        let line = norms::missing_line(&cat, &all);
        for (raw, _, _) in ddc_model::checks::norms::NORM_PARAMS {
            let named = cat.t(&format!("norms.param.{raw}"));
            assert_ne!(named, format!("norms.param.{raw}"), "{lang:?}");
            assert!(line.contains(&named), "{lang:?}: {line}");
            if lang != Lang::En {
                assert!(!line.contains(raw), "{lang:?} shows {raw}: {line}");
            }
        }
    }
}

/// AA4: the result card names the category, never its internal code.
#[test]
fn the_found_card_names_the_category_in_the_interface_language() {
    for lang in LANGS {
        let cat = Catalog::new(lang);
        let comps = cat.t("ai.ctx.cat.comp");
        assert_eq!(found::what_text(&cat, "comp"), comps, "{lang:?}");
        let walls = found::what_text(&cat, "category=wall and level=1");
        assert!(walls.starts_with(&cat.t("ai.ctx.cat.wall")) && !walls.contains("category="), "{lang:?}: {walls}");
        assert!(walls.ends_with("and level=1"), "{lang:?}: {walls}");
    }
}

/// AA4 guard: a long question wraps inside a 290 px panel, all of it inside the panel.
#[test]
fn a_long_question_wraps_inside_a_narrow_panel() {
    let ctx = ddc_ui::theme::headless_ctx();
    for lang in LANGS {
        let q = Catalog::new(lang).t("ai.ask.go_msg").repeat(4);
        let mut drawn = egui::Rect::NOTHING;
        let mut start = egui::Pos2::ZERO;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = ui.allocate_ui(egui::vec2(290.0, 2000.0), |ui| {
                    ui.set_width(290.0);
                    start = ui.cursor().min;
                    asks::words(ui, &q, egui::FontId::proportional(14.0), egui::Color32::BLACK);
                });
                drawn = r.response.rect;
            });
        });
        assert!(drawn.width() <= 290.5, "{lang:?}: {drawn:?}");
        assert!(drawn.min.y >= start.y - 0.5, "{lang:?}: cut at the top {drawn:?}");
        assert!(drawn.height() > 2.0 * 14.0, "{lang:?}: wraps to lines, not one cut line {drawn:?}");
    }
}
