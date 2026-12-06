// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::editor::Editor;

fn room() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::schedule::test_room(&mut ed);
    crate::tools::room::place_all(&mut ed).unwrap();
    let id = ed.rooms.first().expect("a room in the closed walls").id;
    (ed, id)
}

#[test]
fn a_finish_is_written_in_one_undo_step_and_its_parameter_made_with_it() {
    let (mut ed, id) = room();
    assert!(def(&ed.model, "floor_finish").unwrap().is_none());
    let n = ed.undo_len();
    assert!(apply(&mut ed, id, "floor_finish", " Oak parquet "));
    assert_eq!(get(&ed.model, id, "floor_finish").unwrap(), "Oak parquet");
    assert_eq!(get(&ed.model, id, "wall_finish").unwrap(), "");
    let d = def(&ed.model, "floor_finish").unwrap().expect("the parameter is made");
    assert!(is_finish(&d.spec));
    assert_eq!(d.spec.categories, vec!["room".to_string()]);
    assert_eq!(ed.undo_len(), n + 1, "parameter and value are one step");
    // the next value reuses the parameter
    assert!(apply(&mut ed, id, "floor_finish", "Tiles"));
    let count = |ed: &Editor| ed.model.params().unwrap().iter().filter(|d| is_finish(&d.spec)).count();
    assert_eq!(count(&ed), 1);
    assert_eq!(get(&ed.model, id, "floor_finish").unwrap(), "Tiles");
    // empty clears
    assert!(apply(&mut ed, id, "floor_finish", ""));
    assert_eq!(get(&ed.model, id, "floor_finish").unwrap(), "");
    ed.undo();
    ed.undo();
    ed.undo();
    assert!(def(&ed.model, "floor_finish").unwrap().is_none(), "undo takes the parameter back");
}

#[test]
fn every_finish_is_a_room_field() {
    let (mut ed, id) = room();
    for (field, _, _) in FINISHES {
        let f = crate::elem::fields::of("room").find(|f| f.name == field);
        let f = f.unwrap_or_else(|| panic!("{field} is not a room field"));
        assert!(apply(&mut ed, id, field, &format!("{field} text")));
        assert_eq!((f.get)(&ed.model, id).unwrap(), format!("{field} text"));
    }
}
