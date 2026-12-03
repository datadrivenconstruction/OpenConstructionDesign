// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The same create, move, set, select and delete calls work on element kinds that have no plan
//! item of their own; applying the plan is one undo step that restores the model.
use super::*;
use serde_json::json;

/// Every row of `table` as text.
fn rows_of(ed: &Editor, table: &str) -> Vec<String> {
    let mut st = ed.model.sql().prepare(&format!("SELECT * FROM {table} ORDER BY id")).unwrap();
    let n = st.column_count();
    let rows = st
        .query_map([], |r| {
            let v = (0..n).map(|i| r.get::<_, rusqlite::types::Value>(i));
            Ok(format!("{:?}", v.collect::<Result<Vec<_>, _>>()?))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

fn num(ed: &Editor, sql: &str, id: i64) -> f64 {
    ed.model.sql().query_row(sql, [id], |r| r.get(0)).unwrap()
}

fn applied(r: &PureRun, ed: &mut Editor) {
    r.apply(ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
}

const KINDS: [&str; 9] =
    ["iso_footing", "strip_footing", "raft", "brace", "truss", "beam_system", "ramp", "solid", "room_sep"];

#[test]
fn delete_takes_every_kind_and_undo_brings_it_back() {
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, ids) = (fx.ed, fx.ids);
    for t in KINDS.into_iter().chain(["mass", "grid", "ref_plane", "shaft", "toposolid"]) {
        let before = rows_of(&ed, t);
        let mut r = PureRun::of_editor(&ed, &format!("uni_del_{t}"));
        let o = r.call("delete_elements", &json!({"title": "t", "target": {"refs": [format!("{t}:{}", ids[t])]}}));
        assert!(!o.is_error, "{t}: {}", o.text);
        applied(&r, &mut ed);
        assert_eq!(rows_of(&ed, t).len() + 1, before.len(), "{t}");
        ed.undo();
        assert_eq!(rows_of(&ed, t), before, "{t}");
    }
}

#[test]
fn move_takes_every_kind_and_undo_puts_it_back() {
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, ids) = (fx.ed, fx.ids);
    // table, plan x, height, the lift
    for (t, x, z) in [
        ("iso_footing", "x", Some("top_offset")),
        ("strip_footing", "ax", Some("top_offset")),
        ("brace", "ax", Some("az")),
        ("truss", "bx", Some("bz")),
        ("beam", "ax", Some("az")),
        ("wall", "ax", Some("base_offset")),
        ("col", "x", Some("base_offset")),
        ("ref_plane", "ax", None),
        ("room_sep", "ax", None),
    ] {
        let id = ids[t];
        let before = rows_of(&ed, t);
        let at = |ed: &Editor, c: &str| num(ed, &format!("SELECT {c} FROM {t} WHERE id=?1"), id);
        let (x0, z0) = (at(&ed, x), z.map(|c| at(&ed, c)));
        let mut r = PureRun::of_editor(&ed, &format!("uni_move_{t}"));
        let dz = if z.is_some() { 0.5 } else { 0.0 };
        let o = r.call(
            "move_elements",
            &json!({"title": "t", "target": {"refs": [format!("{t}:{id}")]}, "by": [1.5, 0.0, dz]}),
        );
        assert!(!o.is_error, "{t}: {}", o.text);
        applied(&r, &mut ed);
        assert!((at(&ed, x) - x0 - 1.5).abs() < 1e-9, "{t}");
        if let (Some(c), Some(z0)) = (z, z0) {
            assert!((at(&ed, c) - z0 - 0.5).abs() < 1e-9, "{t}");
        }
        ed.undo();
        assert_eq!(rows_of(&ed, t), before, "{t}");
    }
}

#[test]
fn create_takes_every_kind_with_its_parameters_and_undo_removes_it() {
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, ids) = (fx.ed, fx.ids);
    let room = ids["room"];
    for (t, item) in [
        ("railing", json!({"path": [[0, 40, 0], [4, 40, 0]], "height": 1.1})),
        ("ramp", json!({"path": [[0, 50], [12, 50]], "top_level": "E5 ramp top"})),
        ("iso_footing", json!({"at": [0, 60], "size": [1.6, 1.4, 0.6]})),
        ("strip_footing", json!({"a": [0, 70], "b": [5, 70], "width": 0.8})),
        ("raft", json!({"ring": [[0, 80], [5, 80], [5, 85], [0, 85]], "thickness": 0.3})),
        ("brace", json!({"a": [0, 90, 0], "b": [4, 90, 3], "type": "IPE 200"})),
        ("truss", json!({"a": [0, 100, 3], "b": [8, 100, 3], "panels": 4, "web": "warren"})),
        ("beam_system", json!({"ring": [[0, 110], [6, 110], [6, 116], [0, 116]], "z": 2.5})),
        ("ref_plane", json!({"name": "U1", "a": [0, 120], "b": [5, 120]})),
        ("room_sep", json!({"a": [0, 130], "b": [5, 130]})),
        ("zone", json!({"name": "U zone", "rooms": [format!("room:{room}")]})),
    ] {
        let before = rows_of(&ed, t);
        let mut r = PureRun::of_editor(&ed, &format!("uni_new_{t}"));
        let o = r.call("describe_category", &json!({"cat": t}));
        assert!(!o.is_error, "{t}: {}", o.text);
        let o = r.call("create_elements", &json!({"title": "t", "cat": t, "items": [item]}));
        assert!(!o.is_error, "{t}: {}", o.text);
        assert!(o.text.contains(&format!("{t}:")), "{t}: {}", o.text);
        applied(&r, &mut ed);
        assert_eq!(rows_of(&ed, t).len(), before.len() + 1, "{t}");
        match t {
            "railing" => {
                let id = ed.model.sql().query_row("SELECT max(id) FROM railing", [], |r| r.get(0)).unwrap();
                assert!((num(&ed, "SELECT height FROM railing WHERE id=?1", id) - 1.1).abs() < 1e-9);
            }
            "raft" => {
                let id = ed.model.sql().query_row("SELECT max(id) FROM raft", [], |r| r.get(0)).unwrap();
                assert!((num(&ed, "SELECT thickness FROM raft WHERE id=?1", id) - 0.3).abs() < 1e-9);
            }
            _ => {}
        }
        ed.undo();
        assert_eq!(rows_of(&ed, t), before, "{t}");
    }
}

#[test]
fn a_wrong_field_of_a_new_element_is_refused_by_name() {
    let fx = crate::geom_props::tests::fixture();
    let mut r = PureRun::of_editor(&fx.ed, "uni_bad");
    let item = json!({"a": [0, 0], "b": [5, 0], "colour_of_joy": 3});
    let o = r.call("create_elements", &json!({"title": "t", "cat": "strip_footing", "items": [item]}));
    assert!(o.is_error && o.text.contains("colour_of_joy"), "{}", o.text);
    let o = r.call("create_elements", &json!({"title": "t", "cat": "strip_footing", "items": [{"wall": "col:1"}]}));
    assert!(o.is_error, "{}", o.text);
}

/// Codes come from the editor's own tables, so a kind or a code that goes missing fails here.
#[test]
fn the_selection_names_every_kind() {
    use crate::editor::{structx, Sel};
    use crate::scene_ids::{EXT_ANALYTICAL, EXT_REBAR, EXT_SOLID, EXT_TOPO};
    let fx = crate::geom_props::tests::fixture();
    let mut r = PureRun::of_editor(&fx.ed, "uni_sel");
    let mut kinds = vec![
        ("toposolid", Sel::Ext(EXT_TOPO, 7)),
        ("rebar_set", Sel::Ext(EXT_REBAR, 7)),
        ("analytical_adj", Sel::Ext(EXT_ANALYTICAL, 7)),
        ("solid", Sel::Ext(EXT_SOLID, 7)),
        ("mass", Sel::Mass(7)),
        ("anno", Sel::Anno(7)),
    ];
    for k in ddc_model::STRUCT_KINDS.iter().chain(&structx::CORE_KINDS) {
        let code = structx::code_of(k).unwrap_or_else(|| panic!("{k} has no selection code"));
        kinds.push((if *k == "footing" { "iso_footing" } else { *k }, Sel::Ext(code, 7)));
    }
    for t in [
        "iso_footing", "strip_footing", "raft", "brace", "truss", "beam_system", "ramp", "room_sep", "zone", "roof",
        "stair", "railing", "shaft", "grid", "ref_plane",
    ] {
        assert!(kinds.iter().any(|k| k.0 == t), "the editor lost {t}");
    }
    for (t, sel) in kinds {
        r.core.view.selection = vec![sel];
        let keys = r.core.selection_keys();
        assert_eq!(keys.iter().map(|k| (k.table(), k.id)).collect::<Vec<_>>(), vec![(t, 7)], "{t}");
    }
}
