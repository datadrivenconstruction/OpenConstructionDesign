// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family the assistant drafted and the person changed in the family editor before the next
//! request: the person's text is the one that is read, changed and loaded.

use crate::ai::quick_family::{family_quick, Links, OpenText};
use crate::ai::session::pure_exec::PureRun;
use ddc_ai::fake::{profile, Script, ScriptedProvider};
use ddc_ai::{CallCx, CancelToken, Mode};
use serde_json::json;

const DESK: &str = "family Desk
category furniture
param Width length type 1200mm
param Depth length type 600mm
type \"Small\" Width=1200mm
extrude Board rect(0, 0, Width, Depth) z(0, 40mm) mat(\"Oak\")
";

fn run(tag: &str) -> PureRun {
    let ed = crate::editor::Editor::new_in_memory().unwrap();
    PureRun::of_editor(&ed, tag)
}

/// The assistant drafts `DESK`; the person leaves `text` in its tab and asks again.
fn asked_again(r: &mut PureRun, text: &str) {
    let o = r.call("family_draft", &json!({ "text": DESK }));
    assert!(!o.is_error, "{}", o.text);
    let c = r.core_mut();
    let made = c.kept_draft("Desk").unwrap();
    c.take_open_texts(vec![OpenText { id: "Desk".into(), text: text.into(), made, was: None }]);
    c.fam_repair.reset_all();
}

#[test]
fn a_second_request_builds_on_what_the_person_changed() {
    let mut r = run("fam-edit");
    asked_again(&mut r, &DESK.replace("Depth length type 600mm", "Depth length type 700mm"));
    assert!(r.core_mut().open_note().contains("Desk"));
    let o = r.call("family_read", &json!({ "name": "Desk" }));
    assert!(!o.is_error && o.text.contains("700mm") && o.text.contains("open_in_editor_not_loaded"), "{}", o.text);
    let patch = json!(["param Width length type 1400mm", "type \"Small\" Width=1400mm"]);
    let o = r.call("family_draft", &json!({ "base_family": "Desk", "patch": patch }));
    assert!(!o.is_error, "{}", o.text);
    let now = r.core_mut().kept_draft("Desk").unwrap();
    assert!(now.contains("1400mm") && now.contains("700mm"), "{now}");
    // the next change in the same request goes on from there
    let o = r.call("family_draft", &json!({ "patch": ["param Depth length type 750mm"] }));
    assert!(!o.is_error, "{}", o.text);
    let now = r.core_mut().kept_draft("Desk").unwrap();
    assert!(now.contains("1400mm") && now.contains("750mm"), "{now}");
}

/// The tab of `made` as the family editor tells it, with `text` in it.
fn tab(id: &str, text: &str, made: &str) -> OpenText {
    OpenText { id: id.into(), text: text.into(), made: made.into(), was: None }
}

/// A run on a project that has `DESK`, and the draft of a wider one that is open and not loaded.
fn project_draft(tag: &str) -> (PureRun, String) {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    ed.model.load_family(DESK).unwrap();
    let mut r = PureRun::of_editor(&ed, tag);
    let patch = json!(["param Width length type 1400mm"]);
    let o = r.call("family_draft", &json!({ "base_family": "Desk", "patch": patch }));
    assert!(!o.is_error, "{}", o.text);
    let c = r.core_mut();
    let made = c.kept_draft("Desk").unwrap();
    assert!(made.contains("1400mm"));
    c.take_open_texts(vec![tab("Desk", &made, &made)]);
    c.fam_repair.reset_all();
    (r, made)
}

#[test]
fn an_untouched_draft_of_a_project_family_is_the_base_of_the_next_change() {
    let (mut r, _) = project_draft("fam-project-draft");
    assert!(r.core_mut().open_note().contains("Desk"));
    let o = r.call("family_read", &json!({ "name": "Desk" }));
    assert!(o.text.contains("1400mm") && o.text.contains("open_in_editor_not_loaded"), "{}", o.text);
    let patch = json!(["param Depth length type 700mm"]);
    let o = r.call("family_draft", &json!({ "base_family": "Desk", "patch": patch }));
    assert!(!o.is_error, "{}", o.text);
    let now = r.core_mut().kept_draft("Desk").unwrap();
    assert!(now.contains("1400mm") && now.contains("700mm"), "{now}");
}

#[test]
fn a_patch_without_a_name_edits_the_only_open_draft() {
    let (mut r, _) = project_draft("fam-project-last");
    let o = r.call("family_draft", &json!({ "patch": ["param Depth length type 700mm"] }));
    assert!(!o.is_error, "{}", o.text);
    let now = r.core_mut().kept_draft("Desk").unwrap();
    assert!(now.contains("1400mm") && now.contains("700mm"), "{now}");
}

/// Two drafts made in the order of `names`, both open in the family editor; asked again.
fn two_open(tag: &str, names: [&str; 2]) -> PureRun {
    let mut r = run(tag);
    let text = |n: &str| DESK.replace("family Desk", &format!("family {n}"));
    for n in names {
        let o = r.call("family_draft", &json!({ "text": text(n) }));
        assert!(!o.is_error, "{}", o.text);
    }
    let c = r.core_mut();
    c.take_open_texts(names.map(|n| tab(n, &text(n), &text(n))).to_vec());
    c.fam_repair.reset_all();
    r
}

/// Which of the two is meant is not guessed: the refusal names them.
#[test]
fn a_patch_without_a_name_is_refused_while_two_drafts_are_open() {
    for names in [["Desk", "Chair"], ["Chair", "Desk"]] {
        let mut r = two_open("fam-two-open", names);
        let patch = json!(["param Depth length type 700mm"]);
        let o = r.call("family_draft", &json!({ "patch": patch }));
        assert!(o.is_error && o.text.contains("Desk") && o.text.contains("Chair"), "{}", o.text);
        assert!(o.text.contains("base_family"), "{}", o.text);
        for n in names {
            assert!(r.core_mut().kept_draft(n).unwrap().contains("600mm"), "{n}");
        }
        let o = r.call("family_draft", &json!({ "patch": patch, "base_family": "Desk" }));
        assert!(!o.is_error, "{}", o.text);
        assert!(r.core_mut().kept_draft("Desk").unwrap().contains("700mm"));
        assert!(r.core_mut().kept_draft("Chair").unwrap().contains("600mm"));
    }
}

/// One of the two is loaded: the open one is meant, whichever was made last.
#[test]
fn a_patch_without_a_name_never_edits_a_loaded_draft() {
    for names in [["Desk", "Chair"], ["Chair", "Desk"]] {
        let mut r = two_open("fam-two-loaded", names);
        let o = r.call("load_family", &json!({ "title": "Chair", "why": "asked", "draft": "Chair" }));
        assert!(!o.is_error, "{}", o.text);
        let c = r.core_mut();
        let chair = c.kept_draft("Chair").unwrap();
        c.take_open_texts(vec![tab("Chair", &chair, &chair), tab("Desk", DESK, DESK)]);
        let o = r.call("family_draft", &json!({ "patch": ["param Depth length type 700mm"] }));
        assert!(!o.is_error, "{}", o.text);
        let c = r.core_mut();
        assert!(c.kept_draft("Desk").unwrap().contains("700mm"), "{names:?}");
        assert_eq!(c.kept_draft("Chair").unwrap(), chair, "{names:?}");
    }
}

/// Nothing is open: a draft of an earlier request is not taken for the one that is meant.
#[test]
fn a_patch_without_a_name_needs_an_open_draft() {
    let mut r = two_open("fam-none-open", ["Desk", "Chair"]);
    r.core_mut().take_open_texts(vec![]);
    let o = r.call("family_draft", &json!({ "patch": ["param Depth length type 700mm"] }));
    assert!(o.is_error && o.text.contains("base_family"), "{}", o.text);
}

/// Of two tabs of one name the text the person changed stands, in any order of the tabs.
#[test]
fn the_changed_text_stands_beside_an_untouched_tab_of_its_name() {
    let own = DESK.replace("600mm", "700mm");
    let wider = DESK.replace("1200mm", "1400mm");
    for turned in [false, true] {
        let mut r = run("fam-two-tabs");
        let c = r.core_mut();
        c.keep_draft("Desk", &wider);
        let mut tabs = vec![tab("Desk", &own, DESK), tab("Desk", &wider, &wider)];
        if turned {
            tabs.reverse();
        }
        c.take_open_texts(tabs);
        assert_eq!(c.kept_draft("Desk").as_deref(), Some(own.as_str()));
    }
}

#[test]
fn a_draft_the_person_renamed_goes_by_its_new_name() {
    let mut r = run("fam-renamed");
    asked_again(&mut r, DESK);
    let table = DESK.replace("family Desk", "family Table");
    let c = r.core_mut();
    c.take_open_texts(vec![OpenText { was: Some("Desk".into()), ..tab("Table", &table, DESK) }]);
    assert!(c.open_note().contains("Table") && c.open_note().contains("Desk"));
    // the tab tells the old name once
    c.take_open_texts(vec![tab("Table", &table, DESK)]);
    let o = r.call("family_read", &json!({ "name": "Table" }));
    assert!(!o.is_error && o.text.contains("family Table"), "{}", o.text);
    for (tool, args) in [
        ("family_read", json!({ "name": "Desk" })),
        ("family_draft", json!({ "base_family": "Desk", "patch": ["param Depth length type 700mm"] })),
        ("load_family", json!({ "title": "Desk", "why": "asked", "draft": "Desk" })),
    ] {
        let o = r.call(tool, &args);
        assert!(o.is_error && o.text.contains("Table"), "{tool}: {}", o.text);
    }
    let o = r.call("family_draft", &json!({ "base_family": "Table", "patch": ["param Depth length type 700mm"] }));
    assert!(!o.is_error, "{}", o.text);
    assert!(r.core_mut().kept_draft("Table").unwrap().contains("700mm"));
}

/// Closed without loading, or loaded: the project's text counts again.
#[test]
fn a_closed_or_loaded_draft_gives_way_to_the_project() {
    let (mut r, made) = project_draft("fam-project-closed");
    let c = r.core_mut();
    c.take_open_texts(vec![]);
    assert!(c.open_note().is_empty());
    assert!(c.current_text("Desk").unwrap().contains("Width length type 1200mm"));
    c.take_open_texts(vec![tab("Desk", &made, &made)]);
    let o = r.call("load_family", &json!({ "title": "Desk", "why": "asked", "draft": "Desk" }));
    assert!(!o.is_error, "{}", o.text);
    let c = r.core_mut();
    assert!(c.open_note().is_empty());
    assert!(c.current_text("Desk").unwrap().contains("1400mm"), "the plan's copy has it");
    c.take_open_texts(vec![tab("Desk", &made, &made)]);
    assert!(c.open_note().is_empty(), "the tab shows what is loaded");
}

/// What is open in the editor is for the chat; an agent outside it reads the project.
#[test]
fn an_agent_reads_the_project_not_the_open_tab() {
    let (mut r, _) = project_draft("fam-agent-read");
    let c = r.core_mut();
    c.fam_from_agent = true;
    assert!(c.current_text("Desk").unwrap().contains("Width length type 1200mm"));
    let bare = c.patch_base(&json!({ "patch": [] }), false).unwrap();
    assert!(bare["text"].is_null(), "{bare}");
}

/// A session started anew knows no drafts: the open tab is told whole.
#[test]
fn a_new_session_takes_the_untouched_tab() {
    let mut r = run("fam-new-session");
    let c = r.core_mut();
    c.take_open_texts(vec![tab("Desk", DESK, DESK)]);
    assert_eq!(c.kept_draft("Desk").as_deref(), Some(DESK));
    // the person changes it and takes the change back
    c.take_open_texts(vec![tab("Desk", &DESK.replace("600mm", "700mm"), DESK)]);
    assert!(c.kept_draft("Desk").unwrap().contains("700mm"));
    c.take_open_texts(vec![tab("Desk", DESK, DESK)]);
    assert_eq!(c.kept_draft("Desk").as_deref(), Some(DESK));
}

/// The quick family changes the open text, of a draft that was never loaded too.
#[test]
fn the_quick_family_starts_from_the_open_text() {
    let mut r = run("fam-quick-base");
    asked_again(&mut r, &DESK.replace("Depth length type 600mm", "Depth length type 700mm"));
    let answer = DESK.replace("1200mm", "1400mm").replace("600mm", "700mm");
    let p = ScriptedProvider::new(vec![vec![Script::Text(answer)]]);
    let c = r.core_mut();
    c.quick = Links::new(p.clone(), profile());
    let cancel = CancelToken::new();
    let cx = CallCx { mode: Mode::Propose, cancel: &cancel, actor: ddc_ai::convo::ACTOR_CHAT, lang: c.lang };
    let done = family_quick(c, &json!({ "brief": "wider", "base_family": "Desk" }), &cx);
    assert!(done.is_ok(), "{:?}", done.err());
    assert!(format!("{:?}", p.requests()[0].messages).contains("Depth length type 700mm"));
    assert!(c.kept_draft("Desk").unwrap().contains("1400mm"));
    let none = family_quick(c, &json!({ "brief": "wider", "base_family": "Ghost" }), &cx);
    assert!(none.is_err_and(|e| e.contains("Ghost")));
    assert_eq!(p.requests().len(), 1);
}

#[test]
fn a_draft_nobody_touched_stays_as_it_is() {
    let mut r = run("fam-untouched");
    asked_again(&mut r, DESK);
    assert!(!r.core_mut().draft_unchecked("Desk"));
    // a newer draft of the name stands though the tab still shows the first one
    let c = r.core_mut();
    c.keep_draft("Desk", &DESK.replace("1200mm", "1600mm"));
    c.take_open_texts(vec![tab("Desk", DESK, DESK)]);
    assert!(!c.draft_unchecked("Desk"));
    assert!(c.kept_draft("Desk").unwrap().contains("1600mm"));
}

#[test]
fn a_changed_draft_with_errors_is_not_loaded() {
    let mut r = run("fam-broken");
    asked_again(&mut r, &DESK.replace("Width, Depth)", "Width, Nowhere)"));
    let o = r.call("load_family", &json!({ "title": "Desk", "why": "asked", "draft": "Desk" }));
    assert!(o.is_error && o.text.contains("Nowhere"), "{}", o.text);
    assert_eq!(r.items(), 0);
}

/// The project takes a bend that does not fit with a warning: only the check of a draft refuses it.
#[test]
fn a_changed_draft_is_checked_as_a_draft_before_it_is_loaded() {
    let bar = |r: &str| {
        format!("family Bar\ncategory generic\nsweep P circle(0, 0, 5mm) path(0,0,0, 100mm,0,0, 100mm,100mm,0) round({r})\n")
    };
    let mut r = run("fam-bend-def");
    let o = r.call("load_family", &json!({ "title": "Bar", "why": "asked", "def": bar("500mm") }));
    assert!(!o.is_error, "the project itself takes it: {}", o.text);
    let mut r = run("fam-bend-draft");
    r.core_mut().take_open_texts(vec![tab("Bar", &bar("500mm"), &bar("20mm"))]);
    let o = r.call("load_family", &json!({ "title": "Bar", "why": "asked", "draft": "Bar" }));
    assert!(o.is_error && o.text.contains("largest possible is 50mm"), "{}", o.text);
    assert_eq!(r.items(), 0);
}

#[test]
fn the_changed_draft_is_the_one_loaded() {
    let mut r = run("fam-load-own");
    asked_again(&mut r, &DESK.replace("Depth length type 600mm", "Depth length type 700mm"));
    let o = r.call("load_family", &json!({ "title": "Desk", "why": "asked", "draft": "Desk" }));
    assert!(!o.is_error, "{}", o.text);
    let def = r.core_mut().plan.items.iter().find_map(|i| match &i.op {
        crate::ai::plan::PlanOp::LoadFamily { def } => Some(def.clone()),
        _ => None,
    });
    assert!(def.is_some_and(|d| d.contains("700mm")));
}

#[test]
fn the_answer_to_a_draft_names_its_sizes() {
    let mut r = run("fam-sizes");
    let o = r.call("family_draft", &json!({ "text": DESK }));
    assert!(o.text.contains("Width 1.2 m") && o.text.contains("Depth 0.6 m"), "{}", o.text);
}
