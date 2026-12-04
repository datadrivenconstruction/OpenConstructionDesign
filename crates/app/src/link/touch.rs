// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The touch sheet of the browser editor: on a phone or tablet the page lists the properties of the
//! selection, edits one value and writes a remark. Everything else stays view only. Rows and writes
//! are the Properties panel's (`imported_props`): typed, unit-aware, one undo step per edit.

use serde_json::{json, Value};

use crate::ai::rows::key_of_sel;
use crate::editor::Editor;
use crate::imported_props::{self as ip, Item, Ty};

/// The remark of an element: a text property, so it travels with the draft and shows in the
/// desktop Properties panel.
pub const REMARK_KEY: &str = "Remark.Note";

/// Above this many selected elements the sheet lists no rows (their common properties would be read
/// element by element on every redraw); the remark still goes to all of them.
pub const MAX_LISTED: usize = 500;

/// Rows the sheet never shows or writes: the element's identity.
fn hidden(key: &str) -> bool {
    key.starts_with("DDC_Identity.")
}

/// Table and id of every selected element, each once, in selection order.
pub fn items(ed: &Editor) -> Vec<Item> {
    let door = |id| match ed.model.opening_kind(id).as_deref() {
        Ok("window") => "window",
        _ => "door",
    };
    let mut out: Vec<Item> = vec![];
    for k in ed.selection.iter().filter_map(|s| key_of_sel(*s, &door)) {
        let it = (k.table(), k.id);
        if !out.contains(&it) {
            out.push(it);
        }
    }
    out
}

fn ty_name(t: Ty) -> &'static str {
    match t {
        Ty::Text => "text",
        Ty::Int => "int",
        Ty::Real => "real",
        Ty::Mixed => "mixed",
        Ty::Other => "other",
    }
}

/// What the sheet shows, JSON: `{n, remark, rows: [{key, value, unit, editable, ty}]}`. `value`
/// is null where the selected elements differ; `n` 0 is no selection.
pub fn sheet(ed: &Editor) -> Value {
    let list = items(ed);
    if list.is_empty() {
        return json!({ "n": 0, "remark": null, "rows": [] });
    }
    if list.len() > MAX_LISTED {
        return json!({ "n": list.len(), "remark": null, "rows": [], "many": true });
    }
    let rows = ip::rows_of(&ed.model, &list, ed.tool.units);
    let remark = rows.iter().find(|r| r.key == REMARK_KEY).map(|r| r.value.clone().unwrap_or_default());
    let shown: Vec<Value> = rows
        .iter()
        .filter(|r| r.key != REMARK_KEY && !hidden(&r.key))
        .map(|r| json!({ "key": r.key, "value": r.value, "unit": r.label, "editable": r.unit.is_some() && r.ty != Ty::Other, "ty": ty_name(r.ty) }))
        .collect();
    json!({ "n": list.len(), "remark": remark, "rows": shown })
}

/// Writes `text` into the row `key` of every selected element (a refusal says why and writes nothing).
pub fn set_prop(ed: &mut Editor, key: &str, text: &str) -> Result<(), String> {
    if hidden(key) || key == REMARK_KEY {
        return Err(ip::Refuse::Locked.text());
    }
    let list = items(ed);
    if list.is_empty() {
        return Err("nothing is selected".into());
    }
    let rows = ip::rows_of(&ed.model, &list, ed.tool.units);
    let row = rows.iter().find(|r| r.key == key).ok_or_else(|| format!("no property {key}"))?;
    ip::commit(ed, &list, row, text).map(|_| ()).map_err(|e| e.text())
}

/// Takes back the last edit; false when there is nothing to take back.
pub fn undo(ed: &mut Editor) -> bool {
    if !ed.can_undo() {
        return false;
    }
    ed.undo();
    true
}

/// The remark of the selected elements; empty text takes it away.
pub fn set_remark(ed: &mut Editor, text: &str) -> Result<(), String> {
    let list = items(ed);
    if list.is_empty() {
        return Err("nothing is selected".into());
    }
    let text = text.trim();
    let has = list.iter().any(|&(k, id)| ed.model.props(k, id).map(|p| p.iter().any(|r| r.0 == REMARK_KEY)).unwrap_or(false));
    if text.is_empty() {
        return if has { ip::remove_prop(ed, &list, REMARK_KEY).map_err(|e| e.text()) } else { Ok(()) };
    }
    let (set, name) = REMARK_KEY.split_once('.').unwrap_or(("", REMARK_KEY));
    ip::add_prop(ed, &list, set, name, text).map(|_| ()).map_err(|e| e.text())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Sel;

    fn example() -> Editor {
        let brief: Value =
            serde_json::from_str(include_str!("../../../io/contract/examples/brief.de-residential.json")).unwrap();
        crate::link::gen::build(&brief).unwrap().0
    }

    fn walls(ed: &Editor, n: usize) -> Vec<i64> {
        let mut w: Vec<i64> = ed.model.element_keys().unwrap().keys().filter(|(t, _)| t == "wall").map(|(_, id)| *id).collect();
        w.sort();
        w.truncate(n);
        w
    }

    fn prop(ed: &Editor, id: i64, key: &str) -> Option<String> {
        ed.model.props("wall", id).unwrap().into_iter().find(|p| p.0 == key).map(|p| format!("{:?}", p.1))
    }

    #[test]
    fn the_sheet_lists_the_selected_walls_properties_but_never_their_identity() {
        let mut ed = example();
        assert_eq!(sheet(&ed)["n"], 0, "nothing selected, nothing listed");
        let w = walls(&ed, 1)[0];
        ed.model.set_prop("wall", w, "Pset_WallCommon.FireRating", Some((rusqlite::types::Value::Text("EI 60".into()), ""))).unwrap();
        ed.selection = vec![Sel::Wall(w)];
        let s = sheet(&ed);
        assert_eq!(s["n"], 1);
        let rows = s["rows"].as_array().unwrap();
        let fire = rows.iter().find(|r| r["key"] == "Pset_WallCommon.FireRating").expect("the stored property is listed");
        assert_eq!((fire["value"].as_str(), fire["editable"].as_bool(), fire["ty"].as_str()), (Some("EI 60"), Some(true), Some("text")));
        assert!(rows.iter().all(|r| !r["key"].as_str().unwrap().starts_with("DDC_Identity.")), "the element key is not offered for editing");
    }

    #[test]
    fn a_touch_edit_is_one_undo_step_and_a_refused_text_writes_nothing() {
        let mut ed = example();
        let w = walls(&ed, 1)[0];
        ed.model.set_prop("wall", w, "Pset_WallCommon.FireRating", Some((rusqlite::types::Value::Text("EI 60".into()), ""))).unwrap();
        ed.selection = vec![Sel::Wall(w)];
        set_prop(&mut ed, "Pset_WallCommon.FireRating", "EI 90").unwrap();
        assert_eq!(prop(&ed, w, "Pset_WallCommon.FireRating").as_deref(), Some("Text(\"EI 90\")"));
        ed.undo();
        assert_eq!(prop(&ed, w, "Pset_WallCommon.FireRating").as_deref(), Some("Text(\"EI 60\")"), "one undo takes the edit back");
        assert!(set_prop(&mut ed, "No.Such", "1").is_err());
        assert!(set_prop(&mut ed, ddc_model::KEY_PROP, "x").is_err(), "identity is read only");
        assert_eq!(sheet(&ed)["n"], 1);
    }

    #[test]
    fn a_remark_goes_to_every_selected_element_shows_in_the_sheet_and_can_be_taken_away() {
        let mut ed = example();
        let ws = walls(&ed, 2);
        ed.selection = ws.iter().map(|w| Sel::Wall(*w)).collect();
        set_remark(&mut ed, "  check the lintel  ").unwrap();
        for w in &ws {
            assert_eq!(prop(&ed, *w, REMARK_KEY).as_deref(), Some("Text(\"check the lintel\")"));
        }
        let s = sheet(&ed);
        assert_eq!(s["remark"], "check the lintel");
        assert!(s["rows"].as_array().unwrap().iter().all(|r| r["key"] != REMARK_KEY), "the remark has its own field");
        ed.undo();
        assert_eq!(prop(&ed, ws[0], REMARK_KEY), None, "one undo takes it from both");
        set_remark(&mut ed, "again").unwrap();
        set_remark(&mut ed, "   ").unwrap();
        assert_eq!(prop(&ed, ws[0], REMARK_KEY), None, "empty text removes it");
        set_remark(&mut ed, "").unwrap();
    }

    #[test]
    fn a_remark_is_one_step_to_take_back() {
        let mut ed = example();
        let w = walls(&ed, 1)[0];
        ed.selection = vec![Sel::Wall(w)];
        let before = ed.model.props("wall", w).unwrap().len();
        set_remark(&mut ed, "x").unwrap();
        assert_eq!(ed.model.props("wall", w).unwrap().len(), before + 1);
        assert!(undo(&mut ed), "there is a step to take back");
        assert_eq!(ed.model.props("wall", w).unwrap().len(), before);
        assert!(sheet(&ed).get("many").is_none(), "a small selection is listed");
    }

    #[test]
    fn with_nothing_selected_nothing_is_written() {
        let mut ed = example();
        assert!(set_remark(&mut ed, "x").is_err());
        assert!(set_prop(&mut ed, "A.B", "1").is_err());
    }
}
