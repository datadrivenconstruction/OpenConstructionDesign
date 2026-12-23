// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_model::{AuditEntry, WallSpec};

fn wall(ed: &mut Editor, x: f64) -> i64 {
    let w = WallSpec {
        a: (x, 0.0),
        b: (x + 4.0, 0.0),
        level: ed.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ed.types[0].id,
        offset0: None,
    };
    ed.model.add_wall(&w).unwrap()
}

/// A wall by hand, then a wall whose apply the journal records as the assistant's.
fn two_steps() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    wall(&mut ed, 0.0);
    let own = ed.model.last_op_seq().unwrap().unwrap();
    wall(&mut ed, 10.0);
    let top = ed.model.last_op_seq().unwrap().unwrap();
    let e = AuditEntry {
        session: "t".into(),
        actor: "user".into(),
        event: "apply".into(),
        text: Some("Draw a wall\nbecause".into()),
        op_seq: Some(top),
        status: "ok".into(),
        ..AuditEntry::default()
    };
    ed.model.audit_append(&e).unwrap();
    (ed, own, top)
}

fn walls(ed: &Editor) -> i64 {
    ed.model
        .sql()
        .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn the_log_names_who_made_each_step() {
    let (ed, own, top) = two_steps();
    let list = recent(&ed.model, i64::MAX, 3).unwrap();
    assert_eq!((list[0].seq, list[0].who), (top, Who::Assistant));
    assert_eq!(
        list[0].what, "Draw a wall",
        "the first line of the audit text"
    );
    assert_eq!((list[1].seq, list[1].who), (own, Who::Person));
    assert_eq!(list[1].what, "manual edit");
}

#[test]
fn steps_after_the_cap_are_scratch_and_stay_out() {
    let (ed, own, top) = two_steps();
    assert!(own < top);
    let list = recent(&ed.model, own, 5).unwrap();
    assert_eq!(list[0].seq, own, "the cap hides later steps");
}

#[test]
fn only_the_newest_step_can_be_taken_back() {
    let (ed, own, top) = two_steps();
    let e = check_undo(&ed.model, i64::MAX, own, true).unwrap_err();
    assert!(
        e.contains("not the newest") && e.starts_with("conflict"),
        "{e}"
    );
    assert_eq!(
        check_undo(&ed.model, i64::MAX, top, false).unwrap().who,
        Who::Assistant
    );
    let e = check_undo(&ed.model, 0, 1, false).unwrap_err();
    assert!(e.contains("nothing to undo"), "{e}");
}

#[test]
fn a_step_of_the_person_needs_the_word_and_is_named() {
    let (mut ed, _, _) = two_steps();
    wall(&mut ed, 20.0);
    let top = ed.model.last_op_seq().unwrap().unwrap();
    let e = check_undo(&ed.model, i64::MAX, top, false).unwrap_err();
    assert!(
        e.starts_with("not_allowed") && e.contains("the person's own edit"),
        "{e}"
    );
    let ask = check_undo(&ed.model, i64::MAX, top, true).unwrap();
    assert_eq!((ask.who, ask.person_step), (Who::Person, true));
    assert!(ask.title().contains("person"), "{}", ask.title());
}

#[test]
fn undo_on_the_model_takes_the_step_back_and_the_log_follows() {
    let (mut ed, own, top) = two_steps();
    assert_eq!(walls(&ed), 2);
    let ask = check_undo(&ed.model, i64::MAX, top, false).unwrap();
    let lines = undo_on_model(&mut ed, &ask).unwrap();
    assert!(lines[0].starts_with("undone:"), "{lines:?}");
    assert_eq!(walls(&ed), 1);
    let list = recent(&ed.model, i64::MAX, 1).unwrap();
    assert_eq!(
        (list[0].seq, list[0].who),
        (own, Who::Person),
        "the undone apply no longer counts"
    );
    // the same request again is refused: it is not the newest any more
    assert!(undo_on_model(&mut ed, &ask).is_err());
    assert_eq!(walls(&ed), 1);
}
