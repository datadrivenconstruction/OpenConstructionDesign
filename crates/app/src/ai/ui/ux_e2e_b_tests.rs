// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant end to end, from a waiting question to an applied plan (theme T7: view, toast, restored chat).
use super::*;
use crate::editor::Editor;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ui::i18n::Catalog;
use ddc_ui::Lang;
use serde_json::json;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(60);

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


/// T7.1: after an Apply the same view is open as before the request.
#[test]
fn applying_a_plan_leaves_the_active_view_alone() {
    let mut a = waiting_card();
    a.view3d = true;
    let before = (a.view3d, a.section, a.ed.level, crate::sheet_view::active());
    with(|st| st.run(&mut a, Action::Apply));
    let ended = with_session(|x| x.take());
    drop(ended);
    assert_eq!(walls(&a), 1, "the plan was applied");
    assert_eq!((a.view3d, a.section, a.ed.level, crate::sheet_view::active()), before);
}

/// T7.2: an Apply gives one toast, and its undo step is named after the batch.
#[test]
fn applying_a_plan_gives_one_toast_and_names_the_undo_step() {
    let mut a = waiting_card();
    let toasts = a.sh.toasts.live.len();
    with(|st| st.run(&mut a, Action::Apply));
    let ended = with_session(|x| x.take());
    drop(ended);
    assert_eq!(walls(&a), 1, "the plan was applied");
    assert_eq!(a.sh.toasts.live.len(), toasts + 1, "one toast from the Apply");
    assert!(a.ed.status.is_none() && a.ed.undo_offer.is_none(), "no second toast waits in the status line");
    let step = a.ed.next_label(true).unwrap_or_default();
    assert!(step.starts_with("AI"), "the step reads like an AI step: {step}");
    assert_ne!(step, crate::tr("undo.ai_applied", &[]));
}

/// T7.2: Apply run as a command (Ctrl+Enter, the palette) adds no command toast beside its own.
#[test]
fn apply_as_a_command_adds_no_second_toast() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let pushes = a.ed.pushes;
    a.ed.run_op(crate::editor::OpFn(Arc::new(|m: &mut Model| m.add_level("applied", 3.0).map(|_| ())))).unwrap();
    let entry = a.ed.entry_since(pushes).expect("the Apply wrote a step");
    let n = a.sh.toasts.live.len();
    a.quick.ran = Some(("ai.apply".to_string(), entry));
    crate::quick::track_runs(&mut a);
    assert_eq!(a.sh.toasts.live.len(), n, "the Apply's own toast is the only one");
    // any other command still offers Undo for its step
    a.quick.ran = Some(("arch.level".to_string(), entry));
    crate::quick::track_runs(&mut a);
    assert_eq!(a.sh.toasts.live.len(), n + 1);
}

/// T7.2: the step label exists in every language, with the title in it.
#[test]
fn the_ai_step_label_is_in_every_language() {
    for lang in Lang::ALL {
        let t = Catalog::new(*lang).tf("undo.ai_step", &[("title", "H11")]);
        assert!(t.contains("H11") && !t.contains("{title}") && t != "undo.ai_step", "{lang:?}: {t}");
    }
}

/// T7.3: a conversation read from the project file is folded and waits for no one.
#[test]
fn restored_chat_is_folded_and_not_waiting() {
    let a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.ed.model
        .chat_save(&[("user".to_string(), "Furnish the house".to_string()), ("assistant".to_string(), ASKED.to_string())])
        .unwrap();
    let mut st = PanelUi::default();
    st.card.prefs = card::CardPrefs::fresh();
    st.watch_project(&a);
    assert_eq!(st.log.len(), 2);
    assert_eq!(st.card.prefs.mode, card::Mode::Collapsed, "the restored card is folded");
    let waits = |st: &PanelUi| status::derive(&status::from_panel(st, &Facts::default(), 0.0, None)).contains(&status::Status::Waiting);
    assert!(!waits(&st), "a restored question is not waiting");
    st.restored = false;
    assert!(waits(&st), "the same question waits in a live conversation");
}

/// D2: a new process over a file with a question from the previous session: the window title is
/// the file and the product only, and the folded card counts nothing and says where it came from.
#[test]
fn restored_question_leaves_title_plain_and_card_labelled() {
    let a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.ed.model
        .chat_save(&[("user".to_string(), "Furnish the house".to_string()), ("assistant".to_string(), ASKED.to_string())])
        .unwrap();
    let mut st = PanelUi::default();
    st.card.prefs = card::CardPrefs::fresh();
    st.watch_project(&a);
    let i = status::from_panel(&st, &Facts::default(), 0.0, None);
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
        let cat = Catalog::new(lang);
        let base = crate::project_ui::format_title("haus.ddc", false, None);
        assert_eq!(status::window_title(&cat, &i, base), "haus.ddc \u{2014} OpenConstructionDesign", "{lang:?}");
        let label = cat.t("ai.card.restored");
        assert!(!label.is_empty() && label != "ai.card.restored", "{lang:?}: {label}");
    }
    assert_eq!(card::folded_unread(&st, &Facts::default()), (0, true), "a restored question is no unread answer");
    st.restored = false;
    assert_eq!(card::folded_unread(&st, &Facts::default()), (1, false), "the same question is unread in a live conversation");
}

const ASKED: &str = "Which rooms?

```choices
? Which rooms get furniture?
- Living room | sofa
- Both | sofa and bed
```";
