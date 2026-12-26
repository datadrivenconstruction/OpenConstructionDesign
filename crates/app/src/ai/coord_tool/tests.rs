// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use ddc_model::links::Transform;
use serde_json::{json, Value as J};

use crate::ai::session::pure_exec::PureRun;
use crate::editor::Editor;
use crate::modify_tools::tests::walls;

fn crossing() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (10.0, 0.0)), ((5.0, -3.0), (5.0, 3.0))]);
    ed
}

fn ask(ed: &Editor, extra: J) -> (bool, String) {
    let mut args = json!({"a": {"cats": ["wall"]}, "b": {"cats": ["wall"]}, "tolerance": 0.0});
    for (k, v) in extra.as_object().unwrap() {
        args[k] = v.clone();
    }
    let o = PureRun::of_editor(ed, "clash-coord").call("clash", &args);
    (o.is_error, o.text)
}

fn total(text: &str) -> u64 {
    serde_json::from_str::<J>(text).unwrap()["total"].as_u64().unwrap()
}

#[test]
fn a_call_without_the_newer_arguments_gives_the_same_clashes() {
    let ed = crossing();
    let (err, plain) = ask(&ed, json!({}));
    assert!(!err && total(&plain) == 1, "{plain}");
    let (err, off) = ask(&ed, json!({"motion": false}));
    assert!(!err && total(&off) == 1, "{off}");
}

#[test]
fn grouping_or_a_clearance_never_narrows_the_search() {
    let ed = crossing();
    let (err, plain) = ask(&ed, json!({}));
    assert!(!err && total(&plain) > 0, "{plain}");
    for extra in [json!({"group_by": "element"}), json!({"clearance": 0.05}), json!({"clearance": 0})] {
        let (err, text) = ask(&ed, extra.clone());
        assert!(!err, "{text}");
        assert!(total(&text) >= total(&plain), "{extra}: {text}");
    }
}

#[test]
fn a_link_that_cannot_be_read_is_named_before_anything_else() {
    let mut ed = crossing();
    ed.model.add_link("/nowhere/gone.ifc", "gone", Transform::default()).unwrap();
    let (err, text) = ask(&ed, json!({"group_by": "element"}));
    assert!(!err && text.contains("not_checked") && text.contains("gone"), "{text}");
    let (err, text) = ask(&ed, json!({"a": {"sources": ["gone"], "cats": ["slabz"]}}));
    assert!(err && text.contains("not checked: gone"), "{text}");
}

#[test]
fn door_travel_is_followed_together_with_grouping_clearance_and_sources() {
    let mut ed = crossing();
    let fam = ed.model.load_family("ddcf 4\nfamily Flap\nextrude Leaf rect(0, 0, 900mm, 40mm) z(10mm, 2100mm)\njoint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)\ntype \"Standard\"\n").unwrap();
    let ty = ed.model.comp_types(fam).unwrap()[0].0;
    let id = ed.model.add_component(&ddc_model::CompSpec::at(ed.level, ty, 50.0, 50.0)).unwrap();
    // in the way of the leaf as it opens, clear of it as drawn
    walls(&mut ed, &[((49.0, 50.6), (52.0, 50.6))]);
    let part = format!("comp:{id}");
    let extras = [json!({}), json!({"group_by": "element"}), json!({"clearance": 0.05}), json!({"a": {"sources": ["host"], "cats": ["wall"]}})];
    for mut extra in extras {
        extra["motion"] = json!(true);
        let (err, text) = ask(&ed, extra.clone());
        assert!(!err && text.contains("motion_blocked") && text.contains(&part), "{extra}: {text}");
    }
    // not asked to follow: the answer says so
    let (err, text) = ask(&ed, json!({"group_by": "element"}));
    assert!(!err && text.contains("motion_not_checked") && text.contains(&part), "{text}");
}

#[test]
fn saved_groups_are_listed_and_a_review_waits_for_save() {
    use ddc_model::coord::{CoordHit, CoordRef, CoordStatus, CoordTest, HOST};
    let ed = crossing();
    ed.model.coord_save_test(&CoordTest { name: "walls".into(), ..CoordTest::default() }).unwrap();
    let side = |id: &str| CoordRef { source: HOST.into(), id: id.into(), kind: "wall".into(), ..CoordRef::default() };
    let hit = CoordHit { a: side("1"), b: side("2"), lo: [0.0; 3], hi: [1.0; 3], gap: 0.0, overlap: true };
    ed.model.coord_store("walls", vec![hit], &[HOST.to_string()].into_iter().collect()).unwrap();

    let mut run = PureRun::of_editor(&ed, "clash-review");
    let text = run.call("list_clashes", &json!({})).text;
    assert!(text.contains("walls"), "{text}");
    let o = run.call("list_clashes", &json!({"test": "walls"}));
    let listed: J = serde_json::from_str(&o.text).unwrap();
    let key = listed["groups"][0]["group"].as_str().unwrap().to_string();

    let o = run.call("review_clashes", &json!({"test": "walls", "group": key, "status": "accepted"}));
    assert!(o.is_error && o.text.contains("why"), "{}", o.text);
    let o = run.call("review_clashes", &json!({"test": "walls", "group": key, "status": "accepted", "why": "as built", "assignee": "Lee", "comment": "seen"}));
    assert!(!o.is_error && o.text.contains("awaiting_confirmation"), "{}", o.text);
    let draft = run
        .sent()
        .into_iter()
        .find_map(|m| match m {
            crate::ai::session::FromWorker::ClashReview(d) => Some(*d),
            _ => None,
        })
        .unwrap();
    // nothing is written before Save
    assert_eq!(ed.model.coord_clashes("walls").unwrap()[0].status, CoordStatus::New);
    assert_eq!(draft.save(&ed.model, "Kim").unwrap(), 1);
    let after = ed.model.coord_clashes("walls").unwrap().remove(0);
    assert_eq!((after.status, after.assignee.as_str()), (CoordStatus::Accepted, "Lee"));
    assert!(after.history.iter().any(|h| h.text == "seen"));
    // the person who saved decided; the assistant is named beside as the drafter
    assert_eq!(after.by, "Kim (pure)");
    // the check was run again and the clash is gone: nothing is written, and the count says so
    // (an accepted clash stays accepted when it is not found, so it is reopened first)
    ed.model.coord_accept("walls", &draft.pairs, false, "Kim", "").unwrap();
    ed.model.coord_store("walls", vec![], &[HOST.to_string()].into_iter().collect()).unwrap();
    assert_eq!(draft.save(&ed.model, "Kim").unwrap(), 0);
}
