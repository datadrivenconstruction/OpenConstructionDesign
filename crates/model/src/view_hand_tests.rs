// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::phases::ViewKey;
use crate::views::tests::room_6x4;
use crate::{Model, SectionSpec, ViewKind, ViewPrim};

fn section(m: &mut Model) -> i64 {
    m.add_view_def(&SectionSpec {
        kind: ViewKind::Section,
        name: "1-1".into(),
        a: (3.0, -1.0),
        b: (3.0, 5.0),
        depth: 10.0,
        far_clip: false,
    })
    .unwrap()
}

fn levels(m: &Model, sec: i64) -> Vec<(String, (f64, f64))> {
    let v = m.draw_view_def(sec, &[]).unwrap();
    v.prims
        .iter()
        .flat_map(view_handles)
        .filter(|(k, _)| k.starts_with("level:"))
        .collect()
}

#[test]
fn a_level_mark_moved_by_hand_stays_through_a_redraw_undo_and_reopen() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    let before = levels(&m, sec);
    assert!(!before.is_empty(), "the section makes level marks");
    let (key, at) = before[0].clone();
    let v = ViewKey::Section(sec);
    assert_eq!(m.set_view_hands(v, &[(key.clone(), Some((0.5, 0.25)))]).unwrap(), 1);
    let after = levels(&m, sec);
    let moved = after.iter().find(|(k, _)| *k == key).unwrap().1;
    assert!((moved.0 - at.0 - 0.5).abs() < 1e-9 && (moved.1 - at.1 - 0.25).abs() < 1e-9);
    // drawn again from the model: the same place
    assert_eq!(levels(&m, sec), after);
    // the same value again is no edit
    assert_eq!(m.set_view_hands(v, &[(key.clone(), Some((0.5, 0.25)))]).unwrap(), 0);
    // reopened
    let back = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert_eq!(levels(&back, sec), after);
    // one undo step gives the mark back
    m.undo().unwrap();
    assert_eq!(levels(&m, sec), before);
}

#[test]
fn a_mark_given_back_to_the_program_returns_to_its_place() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    let before = levels(&m, sec);
    let key = before[0].0.clone();
    let v = ViewKey::Section(sec);
    m.set_view_hands(v, &[(key.clone(), Some((1.0, 0.0)))]).unwrap();
    assert_eq!(m.set_view_hands(v, &[(key, None)]).unwrap(), 1);
    assert_eq!(levels(&m, sec), before);
    assert!(m.view_hands(v).unwrap().is_empty());
}

#[test]
fn the_marks_of_one_view_do_not_move_those_of_another() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let (a, b) = (section(&mut m), section(&mut m));
    let before = levels(&m, b);
    let key = levels(&m, a)[0].0.clone();
    m.set_view_hands(ViewKey::Section(a), &[(key, Some((2.0, 2.0)))]).unwrap();
    assert_eq!(levels(&m, b), before);
}

#[test]
fn a_shift_that_is_not_a_number_is_refused() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    let key = levels(&m, sec)[0].0.clone();
    assert!(m.set_view_hands(ViewKey::Section(sec), &[(key, Some((f64::NAN, 0.0)))]).is_err());
    assert!(m.view_hands(ViewKey::Section(sec)).unwrap().is_empty());
}

#[test]
fn an_old_file_gets_the_table_and_opens_unchanged() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let sec = section(&mut m);
    m.sql().execute_batch("DROP TABLE view_hand;").unwrap();
    let back = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    assert!(back.view_hands(ViewKey::Section(sec)).unwrap().is_empty());
    assert!(back.draw_view_def(sec, &[]).unwrap().prims.iter().any(|p| matches!(p, ViewPrim::Level { .. })));
}
