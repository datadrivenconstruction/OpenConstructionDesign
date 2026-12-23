// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The same create, move, set, select and delete calls work on element kinds that have no plan
//! item of their own; applying the plan is one undo step that restores the model.
use super::*;
use serde_json::json;

/// Every row of `table` as text.
fn rows_of(ed: &Editor, table: &str) -> Vec<String> {
    let mut st = ed
        .model
        .sql()
        .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
        .unwrap();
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
    r.apply(ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000))
        .unwrap();
}

const KINDS: [&str; 9] = [
    "iso_footing",
    "strip_footing",
    "raft",
    "brace",
    "truss",
    "beam_system",
    "ramp",
    "solid",
    "room_sep",
];

#[test]
fn delete_takes_every_kind_and_undo_brings_it_back() {
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, ids) = (fx.ed, fx.ids);
    for t in KINDS
        .into_iter()
        .chain(["mass", "grid", "ref_plane", "shaft", "toposolid"])
    {
        let before = rows_of(&ed, t);
        let mut r = PureRun::of_editor(&ed, &format!("uni_del_{t}"));
        let o = r.call(
            "delete_elements",
            &json!({"title": "t", "target": {"refs": [format!("{t}:{}", ids[t])]}}),
        );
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
        (
            "railing",
            json!({"path": [[0, 40, 0], [4, 40, 0]], "height": 1.1}),
        ),
        (
            "ramp",
            json!({"path": [[0, 50], [12, 50]], "top_level": "E5 ramp top"}),
        ),
        (
            "iso_footing",
            json!({"at": [0, 60], "size": [1.6, 1.4, 0.6]}),
        ),
        (
            "strip_footing",
            json!({"a": [0, 70], "b": [5, 70], "width": 0.8}),
        ),
        (
            "raft",
            json!({"ring": [[0, 80], [5, 80], [5, 85], [0, 85]], "thickness": 0.3}),
        ),
        (
            "brace",
            json!({"a": [0, 90, 0], "b": [4, 90, 3], "type": "IPE 200"}),
        ),
        (
            "truss",
            json!({"a": [0, 100, 3], "b": [8, 100, 3], "panels": 4, "web": "warren"}),
        ),
        (
            "beam_system",
            json!({"ring": [[0, 110], [6, 110], [6, 116], [0, 116]], "z": 2.5}),
        ),
        (
            "ref_plane",
            json!({"name": "U1", "a": [0, 120], "b": [5, 120]}),
        ),
        ("room_sep", json!({"a": [0, 130], "b": [5, 130]})),
        (
            "zone",
            json!({"name": "U zone", "rooms": [format!("room:{room}")]}),
        ),
    ] {
        let before = rows_of(&ed, t);
        let mut r = PureRun::of_editor(&ed, &format!("uni_new_{t}"));
        let o = r.call("describe_category", &json!({"cat": t}));
        assert!(!o.is_error, "{t}: {}", o.text);
        let o = r.call(
            "create_elements",
            &json!({"title": "t", "cat": t, "items": [item]}),
        );
        assert!(!o.is_error, "{t}: {}", o.text);
        assert!(o.text.contains(&format!("{t}:")), "{t}: {}", o.text);
        applied(&r, &mut ed);
        assert_eq!(rows_of(&ed, t).len(), before.len() + 1, "{t}");
        match t {
            "railing" => {
                let id = ed
                    .model
                    .sql()
                    .query_row("SELECT max(id) FROM railing", [], |r| r.get(0))
                    .unwrap();
                assert!(
                    (num(&ed, "SELECT height FROM railing WHERE id=?1", id) - 1.1).abs() < 1e-9
                );
            }
            "raft" => {
                let id = ed
                    .model
                    .sql()
                    .query_row("SELECT max(id) FROM raft", [], |r| r.get(0))
                    .unwrap();
                assert!(
                    (num(&ed, "SELECT thickness FROM raft WHERE id=?1", id) - 0.3).abs() < 1e-9
                );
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
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "strip_footing", "items": [item]}),
    );
    assert!(o.is_error && o.text.contains("colour_of_joy"), "{}", o.text);
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "strip_footing", "items": [{"wall": "col:1"}]}),
    );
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
        kinds.push((
            if *k == "footing" { "iso_footing" } else { *k },
            Sel::Ext(code, 7),
        ));
    }
    for t in [
        "iso_footing",
        "strip_footing",
        "raft",
        "brace",
        "truss",
        "beam_system",
        "ramp",
        "room_sep",
        "zone",
        "roof",
        "stair",
        "railing",
        "shaft",
        "grid",
        "ref_plane",
    ] {
        assert!(kinds.iter().any(|k| k.0 == t), "the editor lost {t}");
    }
    for (t, sel) in kinds {
        r.core.view.selection = vec![sel];
        let keys = r.core.selection_keys();
        assert_eq!(
            keys.iter().map(|k| (k.table(), k.id)).collect::<Vec<_>>(),
            vec![(t, 7)],
            "{t}"
        );
    }
}

#[test]
fn create_takes_rebar_annotations_and_dimensions_and_undo_removes_them() {
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, ids) = (fx.ed, fx.ids);
    let (beam, slab, wall) = (ids["beam"], ids["slab"], ids["wall"]);
    for (t, item) in [
        (
            "rebar_set",
            json!({"host": format!("beam:{beam}"), "layout": "stirrup", "type": "8", "spacing": 0.15}),
        ),
        (
            "rebar_set",
            json!({"host": format!("beam:{beam}"), "layout": "long", "type": "16", "count": 3, "pos": "top"}),
        ),
        (
            "rebar_set",
            json!({"host": format!("floor:{slab}"), "layout": "area", "type": "10", "faces": "bottom"}),
        ),
        ("anno", json!({"at": [1, 2], "text": "Check on site"})),
        (
            "anno",
            json!({"kind": "region", "ring": [[0, 0], [2, 0], [2, 2]], "fill": "hatch"}),
        ),
        (
            "anno",
            json!({"kind": "cloud", "ring": [[0, 0], [2, 0], [2, 2]], "mark": "A"}),
        ),
        ("dim", json!({"refs": [[0, -2], [4, -2]], "offset": 1.0})),
        (
            "dim",
            json!({"refs": [{"wall": format!("wall:{wall}"), "end": 0}, {"wall": format!("wall:{wall}"), "end": 1}]}),
        ),
    ] {
        let before = rows_of(&ed, t);
        let mut r = PureRun::of_editor(&ed, &format!("uni_new_{t}"));
        let o = r.call("describe_category", &json!({"cat": t}));
        assert!(!o.is_error, "{t}: {}", o.text);
        let o = r.call(
            "create_elements",
            &json!({"title": "t", "cat": t, "items": [item]}),
        );
        assert!(!o.is_error, "{t}: {}", o.text);
        assert!(o.text.contains(&format!("{t}:")), "{t}: {}", o.text);
        applied(&r, &mut ed);
        assert_eq!(rows_of(&ed, t).len(), before.len() + 1, "{t} {item}");
        ed.undo();
        assert_eq!(rows_of(&ed, t), before, "{t}");
    }
    for (t, item, why) in [
        (
            "rebar_set",
            json!({"host": format!("room:{}", ids["room"]), "type": "8"}),
            "cannot hold rebar",
        ),
        (
            "rebar_set",
            json!({"host": format!("beam:{beam}"), "type": "no such bar"}),
            "no rebar type",
        ),
        ("anno", json!({"kind": "poem", "at": [0, 0]}), "poem"),
        (
            "dim",
            json!({"refs": [[0, 0], [1, 0]], "colour_of_joy": 1}),
            "colour_of_joy",
        ),
    ] {
        let mut r = PureRun::of_editor(&ed, "uni_new_bad");
        let o = r.call(
            "create_elements",
            &json!({"title": "t", "cat": t, "items": [item]}),
        );
        assert!(o.is_error && o.text.contains(why), "{t}: {}", o.text);
    }
}

#[test]
fn detail_lines_and_angular_and_radial_dimensions_are_created_by_the_api() {
    use ddc_model::WallSpec;
    let fx = crate::geom_props::tests::fixture();
    let mut ed = fx.ed;
    let (lv, ty) = (ed.level, ed.types[0].id);
    let spec = |a, b| WallSpec {
        a,
        b,
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ty,
        offset0: None,
    };
    let w = ed
        .model
        .add_walls(&[
            spec((40.0, 0.0), (44.0, 0.0)),
            spec((40.0, 0.0), (40.0, 4.0)),
        ])
        .unwrap();
    let arc = ed
        .model
        .add_arc_wall(&spec((55.0, 0.0), (45.0, 0.0)), 1.0)
        .unwrap();
    ed.reload().unwrap();
    let axis = |i: i64| json!({"wall": format!("wall:{i}")});
    for (t, item) in [
        (
            "anno",
            json!({"kind": "line", "points": [[0, 0], [3, 0], [3, 2]]}),
        ),
        (
            "anno",
            json!({"kind": "line", "points": [[0, 0], [3, 0], [3, 2]], "closed": true}),
        ),
        (
            "dim",
            json!({"kind": "angular", "refs": [axis(w[0]), axis(w[1])], "offset": 1.0}),
        ),
        (
            "dim",
            json!({"kind": "radial", "refs": [{"wall": format!("wall:{arc}"), "face": 1}]}),
        ),
    ] {
        let before = rows_of(&ed, t);
        let mut r = PureRun::of_editor(&ed, &format!("uni_new2_{t}"));
        let o = r.call(
            "create_elements",
            &json!({"title": "t", "cat": t, "items": [item]}),
        );
        assert!(!o.is_error, "{t} {item}: {}", o.text);
        applied(&r, &mut ed);
        assert_eq!(rows_of(&ed, t).len(), before.len() + 1, "{t} {item}");
        if t == "dim" {
            let want = if item["kind"] == "angular" {
                ddc_model::DimKind::Angular
            } else {
                ddc_model::DimKind::Radial
            };
            assert_eq!(
                ed.model.dims(lv).unwrap().last().unwrap().spec.kind,
                want,
                "{item}"
            );
        }
        ed.undo();
        assert_eq!(rows_of(&ed, t), before, "{t} {item}");
    }
}

#[test]
fn edit_mass_makes_walls_curtain_walls_floors_roofs_and_paint_and_undo_removes_them() {
    let fx = crate::geom_props::tests::fixture();
    let mut ed = fx.ed;
    let ring = vec![(40.0, 10.0), (50.0, 10.0), (50.0, 16.0), (40.0, 16.0)];
    let form = ddc_model::Form::Extrude {
        ring,
        z0: 0.0,
        h: 9.0,
        ids: vec![],
    };
    let spec = ddc_model::MassSpec {
        level: ed.level,
        name: "Box".into(),
        void: false,
        inplace: false,
        form,
    };
    let mass = ed.model.add_mass(&spec).unwrap();
    ed.reload().unwrap();
    let painted =
        |ed: &Editor| num(ed, "SELECT count(*) FROM mass_paint WHERE mass=?1", mass) as usize;
    for (table, item) in [
        ("wall", json!({"action": "wall", "faces": ["north"]})),
        (
            "curtain_wall",
            json!({"action": "curtain", "faces": ["south"], "distance": 2.0}),
        ),
        ("slab", json!({"action": "slab", "faces": ["top"]})),
        (
            "roof",
            json!({"action": "roof", "faces": ["top"], "angle": 20}),
        ),
        (
            "mass_paint",
            json!({"action": "paint", "faces": ["east"], "material": "Brick"}),
        ),
    ] {
        let mut args = item.clone();
        args["title"] = json!("t");
        args["mass"] = json!(format!("mass:{mass}"));
        let count = |ed: &Editor| {
            if table == "mass_paint" {
                painted(ed)
            } else {
                rows_of(ed, table).len()
            }
        };
        let before = count(&ed);
        let mut r = PureRun::of_editor(&ed, &format!("uni_mass_{table}"));
        let o = r.call("edit_mass", &args);
        assert!(!o.is_error, "{table}: {}", o.text);
        applied(&r, &mut ed);
        assert_eq!(count(&ed), before + 1, "{table} {item}");
        ed.undo();
        assert_eq!(count(&ed), before, "{table} undo");
    }
    let mut r = PureRun::of_editor(&ed, "uni_mass_noface");
    let o = r.call(
        "edit_mass",
        &json!({"title": "t", "mass": format!("mass:{mass}"), "action": "wall"}),
    );
    assert!(o.is_error && o.text.contains("faces"), "{}", o.text);
}

#[test]
fn edit_mass_floors_make_a_slab_on_each_level_inside_the_form_and_undo_removes_them() {
    let fx = crate::geom_props::tests::fixture();
    let mut ed = fx.ed;
    ed.model.add_level("Up 1", 3.0).unwrap();
    ed.model.add_level("Up 2", 6.0).unwrap();
    let ring = vec![(60.0, 10.0), (70.0, 10.0), (70.0, 16.0), (60.0, 16.0)];
    let form = ddc_model::Form::Extrude {
        ring,
        z0: 0.0,
        h: 9.0,
        ids: vec![],
    };
    let spec = ddc_model::MassSpec {
        level: ed.level,
        name: "Tower".into(),
        void: false,
        inplace: false,
        form,
    };
    let mass = ed.model.add_mass(&spec).unwrap();
    ed.reload().unwrap();
    let before = rows_of(&ed, "slab");
    let mut r = PureRun::of_editor(&ed, "uni_mass_floors");
    let o = r.call(
        "edit_mass",
        &json!({"title": "t", "mass": format!("mass:{mass}"), "action": "floors"}),
    );
    assert!(!o.is_error, "{}", o.text);
    applied(&r, &mut ed);
    assert!(
        rows_of(&ed, "slab").len() > before.len(),
        "no floor was made"
    );
    ed.undo();
    assert_eq!(rows_of(&ed, "slab"), before);
}

#[test]
fn update_elements_sets_one_parameter_on_several_walls_at_once_and_undo_restores_them() {
    use ddc_model::WallSpec;
    let fx = crate::geom_props::tests::fixture();
    let mut ed = fx.ed;
    let (lv, ty) = (ed.level, ed.types[0].id);
    let spec = |y| WallSpec {
        a: (80.0, y),
        b: (84.0, y),
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ty,
        offset0: None,
    };
    let w = ed.model.add_walls(&[spec(0.0), spec(5.0)]).unwrap();
    ed.reload().unwrap();
    let before = rows_of(&ed, "wall");
    let refs: Vec<String> = w.iter().map(|i| format!("wall:{i}")).collect();
    let mut r = PureRun::of_editor(&ed, "uni_paste_params");
    let o = r.call(
        "update_elements",
        &json!({"title": "t", "target": {"refs": refs}, "set": {"height": 2.5}}),
    );
    assert!(!o.is_error, "{}", o.text);
    applied(&r, &mut ed);
    for id in &w {
        assert!(
            (num(&ed, "SELECT height FROM wall WHERE id=?1", *id) - 2.5).abs() < 1e-9,
            "wall {id}"
        );
    }
    ed.undo();
    assert_eq!(rows_of(&ed, "wall"), before);
}

/// The fixture with the kinds it lacks.
fn every_kind() -> (Editor, std::collections::HashMap<&'static str, i64>) {
    use ddc_model::{
        AnnoShape, AnnoView, RebarFaces, RebarLayout, RebarSetSpec, TextNote, ZoneSpec,
    };
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, mut ids) = (fx.ed, fx.ids);
    let (lv, slab) = (ed.level, ids["slab"]);
    let (room, beam) = (ids["room"], ids["beam"]);
    let m = &mut ed.model;
    let zone = ZoneSpec {
        name: "Z".into(),
        rooms: vec![room],
    };
    ids.insert("zone", m.add_zone(&zone).unwrap());
    let rtype = m.rebar_types().unwrap()[0].id;
    let layout = RebarLayout::Area {
        faces: RebarFaces::Both,
        angle: 0.0,
        spacing: 0.2,
        minor_type: rtype,
        minor_spacing: 0.2,
    };
    let set = RebarSetSpec {
        host_kind: "slab".into(),
        host: slab,
        rtype,
        layout,
        mark: None,
    };
    ids.insert("rebar_set", m.add_rebar_sets(&[set]).unwrap()[0]);
    let note = AnnoShape::Text(TextNote::new((1.0, 1.0), "n"));
    ids.insert(
        "anno",
        m.add_anno(AnnoView::Plan(lv), &note, None, None).unwrap(),
    );
    let adj = ddc_model::AnalyticalAdj {
        start: (0.0, 0.0, 0.1),
        ..Default::default()
    };
    m.set_analytical_adj("beam", &[beam], adj).unwrap();
    let id = m
        .sql()
        .query_row("SELECT max(id) FROM analytical_adj", [], |r| r.get(0))
        .unwrap();
    ids.insert("analytical_adj", id);
    ed.reload().unwrap();
    (ed, ids)
}

#[test]
fn filters_and_queries_list_every_kind() {
    use crate::ai::rows;
    let (ed, ids) = every_kind();
    for t in rows::MORE_TABLES {
        let id = ids[t];
        for filter in [format!("category={t}"), t.to_string(), format!("{t}s")] {
            let mut r = PureRun::of_editor(&ed, "uni_list");
            let o = r.call("query_elements", &json!({"filter": filter}));
            assert!(
                !o.is_error && o.text.contains(&format!("{t}:{id}\"")),
                "{filter}: {}",
                o.text
            );
        }
        let mut r = PureRun::of_editor(&ed, "uni_get");
        let o = r.call("get_element", &json!({"ref": format!("{t}:{id}")}));
        assert!(!o.is_error, "{t}: {}", o.text);
        let key = crate::ai::sets::Key { cat: t, id };
        assert!(
            rows::marks(&ed).contains_key(&(t, id)),
            "{t}: a frozen set would lose it"
        );
        assert!(rows::sel_of(key).is_some(), "{t}");
    }
    // every kind of the editor is in exactly one of the two lists
    for f in crate::elem::FAMILIES {
        let n = rows::ELEMENT_TABLES
            .iter()
            .chain(&rows::MORE_TABLES)
            .filter(|t| **t == f.table)
            .count();
        let own = matches!(f.table, "solid" | "mass");
        assert_eq!(n, usize::from(!own), "{}", f.table);
    }
    // the list the totals are made of stays as it was
    assert!(rows::rows(&ed)
        .iter()
        .all(|r| !rows::MORE_TABLES.contains(&r.cat)));
}

#[test]
fn a_filter_moves_and_deletes_the_kinds_outside_the_old_list_and_undo_restores() {
    let (mut ed, ids) = every_kind();
    let id = ids["brace"];
    let before = rows_of(&ed, "brace");
    let mut r = PureRun::of_editor(&ed, "uni_filter_move");
    let o = r.call(
        "move_elements",
        &json!({"title": "t", "target": {"filter": "category=brace"}, "by": [1.5, 0.0, 0.0]}),
    );
    assert!(!o.is_error, "{}", o.text);
    let x0 = num(&ed, "SELECT ax FROM brace WHERE id=?1", id);
    applied(&r, &mut ed);
    assert!((num(&ed, "SELECT ax FROM brace WHERE id=?1", id) - x0 - 1.5).abs() < 1e-9);
    ed.undo();
    assert_eq!(rows_of(&ed, "brace"), before);
    for (filter, t) in [
        ("category=raft", "raft"),
        ("category=annotation", "anno"),
        ("category=footing", "iso_footing"),
    ] {
        let before = rows_of(&ed, t);
        let mut r = PureRun::of_editor(&ed, "uni_filter_del");
        let o = r.call(
            "delete_elements",
            &json!({"title": "t", "target": {"filter": filter}}),
        );
        assert!(!o.is_error, "{filter}: {}", o.text);
        applied(&r, &mut ed);
        assert!(rows_of(&ed, t).is_empty(), "{filter}");
        ed.undo();
        assert_eq!(rows_of(&ed, t), before, "{filter}");
    }
}

/// The fixture with the kinds it lacks and an empty level "Upper".
fn with_upper() -> (Editor, std::collections::HashMap<&'static str, i64>) {
    let (mut ed, ids) = every_kind();
    ed.model.add_level("Upper", 30.0).unwrap();
    ed.reload().unwrap();
    (ed, ids)
}

#[test]
fn an_element_without_a_level_passes_no_level_filter() {
    let (ed, ids) = with_upper();
    let here: String = ed
        .model
        .sql()
        .query_row("SELECT name FROM level WHERE id=?1", [ed.level], |r| {
            r.get(0)
        })
        .unwrap();
    for filter in [
        "level!=\"Upper\"".to_string(),
        "not level=\"Upper\"".to_string(),
        format!("not (level=\"Upper\" or not level=\"{here}\")"),
    ] {
        let listed = |kind: &str| {
            let mut r = PureRun::of_editor(&ed, "uni_no_level");
            let o = r.call(
                "query_elements",
                &json!({"filter": format!("({filter}) and category={kind}")}),
            );
            o.text.contains(&format!("{kind}:{}\"", ids[kind]))
        };
        assert!(listed("raft") && listed("wall"), "{filter}");
        for kind in [
            "zone",
            "grid",
            "ref_plane",
            "rebar_set",
            "analytical_adj",
            "toposolid",
        ] {
            assert!(!listed(kind), "{filter}: {kind}");
        }
    }
}

#[test]
fn a_delete_by_another_level_keeps_what_has_no_level() {
    let (mut ed, _) = with_upper();
    let free = ["zone", "grid", "ref_plane", "toposolid"];
    let before = free.map(|t| rows_of(&ed, t));
    let mut r = PureRun::of_editor(&ed, "uni_del_level");
    let kinds = "category=raft or category=zone or category=grid or category=ref_plane or category=toposolid";
    let filter = format!("level!=\"Upper\" and ({kinds})");
    let o = r.call(
        "delete_elements",
        &json!({"title": "t", "target": {"filter": filter}}),
    );
    assert!(!o.is_error, "{}", o.text);
    applied(&r, &mut ed);
    assert!(rows_of(&ed, "raft").is_empty());
    assert_eq!(free.map(|t| rows_of(&ed, t)), before);
}

#[test]
fn a_move_by_filter_leaves_rebar_out_and_names_it() {
    let (mut ed, ids) = every_kind();
    let (bars, x0) = (rows_of(&ed, "rebar_set"), rows_of(&ed, "brace"));
    let mut r = PureRun::of_editor(&ed, "uni_move_bars");
    let target = json!({"filter": "category=brace or category=rebar_set"});
    let o = r.call(
        "move_elements",
        &json!({"title": "t", "target": target, "by": [1.5, 0.0, 0.0]}),
    );
    assert!(
        !o.is_error && o.text.contains("it follows its host"),
        "{}",
        o.text
    );
    applied(&r, &mut ed);
    assert_ne!(rows_of(&ed, "brace"), x0);
    assert_eq!(rows_of(&ed, "rebar_set"), bars);
    for target in [
        json!({"filter": "category=rebar_set"}),
        json!({"refs": [format!("rebar_set:{}", ids["rebar_set"])]}),
    ] {
        let mut r = PureRun::of_editor(&ed, "uni_move_bars_only");
        let o = r.call(
            "move_elements",
            &json!({"title": "t", "target": target, "by": [1.5, 0.0, 0.0]}),
        );
        assert!(o.is_error, "{}", o.text);
    }
}

/// The filters of the editor and its line tools together: the line element the filter names is
/// the one line, what has no level or follows its host is not a second one.
#[test]
fn an_offset_by_filter_takes_the_one_line_the_level_filter_leaves() {
    let (mut ed, _) = with_upper();
    let (seps, planes, bars) = (
        rows_of(&ed, "room_sep"),
        rows_of(&ed, "ref_plane"),
        rows_of(&ed, "rebar_set"),
    );
    assert_eq!((seps.len(), planes.is_empty()), (1, false));
    let call = |ed: &Editor, filter: &str, name: &str| {
        let mut r = PureRun::of_editor(ed, name);
        let target = json!({"filter": filter});
        let o = r.call(
            "offset_wall",
            &json!({"title": "t", "target": target, "distance": 0.5, "side": "left"}),
        );
        (r, o)
    };
    for (filter, left_out) in [
        (
            "level!=\"Upper\" and (category=room_sep or category=ref_plane)",
            false,
        ),
        ("category=room_sep or category=rebar_set", true),
    ] {
        let (r, o) = call(&ed, filter, "uni_offset_line");
        assert!(!o.is_error, "{filter}: {}", o.text);
        assert_eq!(
            o.text.contains("it follows its host"),
            left_out,
            "{filter}: {}",
            o.text
        );
        applied(&r, &mut ed);
        assert_eq!(rows_of(&ed, "room_sep").len(), 2, "{filter}");
        assert_eq!(
            (rows_of(&ed, "ref_plane"), rows_of(&ed, "rebar_set")),
            (planes.clone(), bars.clone())
        );
        ed.undo();
        assert_eq!(rows_of(&ed, "room_sep"), seps, "{filter}");
    }
    // without the level term both are lines, which is one too many
    let (_, o) = call(
        &ed,
        "category=room_sep or category=ref_plane",
        "uni_offset_two",
    );
    assert!(
        o.is_error && o.text.contains("exactly one wall or line element"),
        "{}",
        o.text
    );
}

/// The first line of an extend is found by reference, the second stays as it is.
#[test]
fn an_extend_changes_only_its_first_line() {
    let mut ed = Editor::new_in_memory().unwrap();
    let a = ed.model.add_ref_plane("A", (0.0, 0.0), (4.0, 0.0)).unwrap();
    let b = ed
        .model
        .add_ref_plane("B", (6.0, -3.0), (6.0, 3.0))
        .unwrap();
    ed.reload().unwrap();
    let before = rows_of(&ed, "ref_plane");
    let mut r = PureRun::of_editor(&ed, "uni_extend");
    let o = r.call(
        "extend_line",
        &json!({"title": "t", "line": format!("ref_plane:{a}"), "to": format!("ref_plane:{b}"), "line_at": [3.0, 0.0], "to_at": [6.0, 0.0]}),
    );
    assert!(!o.is_error, "{}", o.text);
    applied(&r, &mut ed);
    let after = rows_of(&ed, "ref_plane");
    assert_ne!(after[0], before[0]);
    assert_eq!(after[1], before[1]);
}

/// A raft, and a grid line and a reference plane that are not parts of the building.
fn raft_and_axes() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let m = &mut ed.model;
    let level = m.add_level("L1", 0.0).unwrap();
    let raft = ddc_model::RaftSpec {
        level,
        ring: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)],
        thickness: 0.4,
        edge_width: 0.0,
        edge_depth: 0.0,
        top_offset: 0.0,
        material: "concrete".into(),
    };
    m.add_raft(&raft).unwrap();
    m.add_grid(&ddc_model::GridSpec::line("E1", (40.0, 0.0), (40.0, 10.0)))
        .unwrap();
    m.add_ref_plane("E1", (50.0, 0.0), (50.0, 10.0)).unwrap();
    ed.reload().unwrap();
    ed
}

/// Outline points of every raft, in order.
fn raft_points(ed: &Editor) -> Vec<(i64, f64, f64)> {
    let mut st = ed
        .model
        .sql()
        .prepare("SELECT raft, x, y FROM raft_vertex ORDER BY raft, idx")
        .unwrap();
    let v = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    v.map(Result::unwrap).collect()
}

fn changes(text: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(text).unwrap()["changes"].clone()
}

#[test]
fn the_reply_counts_what_it_did_to_every_kind() {
    let (ed0, ids) = every_kind();
    drop(ed0);
    for t in crate::ai::rows::MORE_TABLES {
        let (mut ed, _) = every_kind();
        let tables: Vec<&str> = crate::ai::rows::ELEMENT_TABLES
            .into_iter()
            .chain(crate::ai::rows::MORE_TABLES)
            .chain(crate::ai::rows::GEOMETRY_TABLES)
            .collect();
        let total = |ed: &Editor| tables.iter().map(|t| rows_of(ed, t).len()).sum::<usize>();
        let before = total(&ed);
        let target = json!({"refs": [format!("{t}:{}", ids[t])]});
        let mut r = PureRun::of_editor(&ed, "uni_count_del");
        let o = r.call("delete_elements", &json!({"title": "t", "target": target}));
        assert!(!o.is_error, "{t}: {}", o.text);
        applied(&r, &mut ed);
        let gone = before - total(&ed);
        assert!(gone >= 1, "{t}");
        assert_eq!(changes(&o.text)["deleted"], json!(gone), "{t}: {}", o.text);

        // rebar and analytical ends follow their host, a zone has no place of its own
        if ["rebar_set", "analytical_adj", "zone"].contains(&t) {
            continue;
        }
        let (ed, _) = every_kind();
        let mut r = PureRun::of_editor(&ed, "uni_count_move");
        let o = r.call(
            "move_elements",
            &json!({"title": "t", "target": target, "by": [1.0, 0.0, 0.0]}),
        );
        assert!(!o.is_error, "{t}: {}", o.text);
        assert!(
            changes(&o.text)["changed"].as_u64() >= Some(1),
            "{t}: {}",
            o.text
        );
        assert_eq!(changes(&o.text)["deleted"], json!(0), "{t}: {}", o.text);
    }
    // nothing else in the model: exactly the raft
    let ed = raft_and_axes();
    let mut r = PureRun::of_editor(&ed, "uni_count_raft");
    let o = r.call(
        "move_elements",
        &json!({"title": "t", "target": {"refs": ["raft:1"]}, "by": [1.0, 0.0, 0.0]}),
    );
    assert_eq!(
        changes(&o.text),
        json!({"created": 0, "changed": 1, "deleted": 0}),
        "{}",
        o.text
    );
    let item = json!({"ring": [[0, 80], [5, 80], [5, 85], [0, 85]], "thickness": 0.3});
    let mut r = PureRun::of_editor(&ed, "uni_count_new");
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "raft", "items": [item]}),
    );
    assert!(!o.is_error, "{}", o.text);
    assert_eq!(changes(&o.text)["created"], json!(1), "{}", o.text);
}

#[test]
fn a_filter_that_only_excludes_changes_no_axes() {
    let axes = |ed: &Editor| ["grid", "ref_plane"].map(|t| rows_of(ed, t));
    for filter in [
        "category!=wall",
        "name!=zzz",
        "type!=zzz",
        "not category=wall",
        "not name=zzz",
        "type=*",
    ] {
        let calls = [
            ("delete_elements", json!({"title": "t"})),
            (
                "move_elements",
                json!({"title": "t", "by": [1.0, 0.0, 0.0]}),
            ),
        ];
        for (tool, args) in calls {
            for by_set in [false, true] {
                let mut ed = raft_and_axes();
                let (rafts, points, before) = (rows_of(&ed, "raft"), raft_points(&ed), axes(&ed));
                let mut r = PureRun::of_editor(&ed, "uni_exclude");
                let mut args = args.clone();
                args["target"] = json!({"filter": filter});
                if by_set {
                    let o = r.call("query_elements", &json!({"filter": filter}));
                    assert!(
                        !o.is_error && o.text.contains("grid:"),
                        "{filter}: a query still lists it: {}",
                        o.text
                    );
                    args["target"] = json!({"set": "s1"});
                }
                let o = r.call(tool, &args);
                let what = format!("{tool} {filter} by set {by_set}: {}", o.text);
                assert!(
                    !o.is_error && o.text.contains("only excludes") && o.text.contains("grid:"),
                    "{what}"
                );
                applied(&r, &mut ed);
                let (rafts_now, points_now) = (rows_of(&ed, "raft"), raft_points(&ed));
                if tool == "delete_elements" {
                    assert!(rafts_now.is_empty() && points_now.is_empty(), "{what}");
                } else {
                    assert_eq!(rafts_now.len(), rafts.len(), "{what}");
                    assert!(
                        !points.is_empty() && points_now.len() == points.len(),
                        "{what}"
                    );
                    for (p, q) in points.iter().zip(&points_now) {
                        assert_eq!(p.0, q.0, "{what}");
                        assert!(
                            (q.1 - p.1 - 1.0).abs() < 1e-9 && (q.2 - p.2).abs() < 1e-9,
                            "{what}"
                        );
                    }
                }
                assert_eq!(axes(&ed), before, "{what}");
            }
        }
    }
    // a category or an id that is named is taken
    for target in [
        json!({"filter": "category=grid"}),
        json!({"filter": "grid and name!=zzz"}),
        json!({"refs": ["grid:1"]}),
    ] {
        let mut ed = raft_and_axes();
        let mut r = PureRun::of_editor(&ed, "uni_named");
        let o = r.call("delete_elements", &json!({"title": "t", "target": target}));
        assert!(!o.is_error, "{target}: {}", o.text);
        applied(&r, &mut ed);
        assert!(rows_of(&ed, "grid").is_empty(), "{target}");
        assert_eq!(rows_of(&ed, "ref_plane").len(), 1, "{target}");
    }
}

#[test]
fn only_a_positive_term_asks_for_what_is_not_building() {
    use crate::ai::{plan::unasked_keys, rows};
    let (ed, ids) = every_kind();
    for t in rows::NOT_BUILDING {
        let key = crate::ai::sets::Key { cat: t, id: ids[t] };
        for f in [
            "category!=wall".to_string(),
            "not wall".into(),
            format!("category={t} and name!=zzz or type!=zzz"),
        ] {
            let left = unasked_keys(&ed, &f).contains(&key);
            assert_eq!(left, !f.contains("category="), "{t}: {f}");
        }
    }
    assert!(unasked_keys(&ed, "category!=wall")
        .iter()
        .all(|k| rows::NOT_BUILDING.contains(&k.cat)));
}

#[test]
fn the_stair_help_names_the_unit_of_its_angle_for_create_and_edit() {
    let mut r = PureRun::of_editor(&crate::geom_props::tests::fixture().ed, "uni_stair_help");
    let o = r.call("describe_category", &json!({"cat": "stair"}));
    assert!(
        !o.is_error && o.text.matches("angle in deg").count() == 2,
        "{}",
        o.text
    );
}

fn two_levels() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model.add_level("L1", 0.0).unwrap();
    ed.model.add_level("L2", 3.0).unwrap();
    ed.reload().unwrap();
    ed
}

#[test]
fn a_stair_is_created_in_degrees() {
    let pi = std::f64::consts::PI;
    for (item, angle, turn) in [
        (json!({"origin": [0, 0], "angle": 90}), pi / 2.0, None),
        (
            json!({"origin": [0, 0], "angle": -45, "shape": "l"}),
            -pi / 4.0,
            None,
        ),
        (
            json!({"origin": [0, 0], "angle": 30, "shape": "spiral", "radius": 1.6, "core": 0.3, "turn": 270, "width": 1.3}),
            pi / 6.0,
            Some(1.5 * pi),
        ),
    ] {
        let mut ed = two_levels();
        let mut r = PureRun::of_editor(&ed, "uni_stair_deg");
        let mut it = item.clone();
        it["level"] = json!("L1");
        it["top_level"] = json!("L2");
        let o = r.call(
            "create_elements",
            &json!({"title": "t", "cat": "stair", "items": [it]}),
        );
        assert!(!o.is_error, "{item}: {}", o.text);
        applied(&r, &mut ed);
        let id = ed
            .model
            .sql()
            .query_row("SELECT max(id) FROM stair", [], |r| r.get(0))
            .unwrap();
        let s = ed.model.stair(id).unwrap();
        assert!((s.angle - angle).abs() < 1e-9, "{item}: {}", s.angle);
        if let Some(want) = turn {
            let ddc_model::StairShape::Spiral { turn, .. } = s.shape else {
                panic!("{item}")
            };
            assert!((turn - want).abs() < 1e-9, "{item}: {turn}");
        }
    }
    let mut r = PureRun::of_editor(&two_levels(), "uni_stair_deg_help");
    let o = r.call("describe_category", &json!({"cat": "stair"}));
    assert!(
        o.text.contains("turn in deg") && !o.text.contains("in rad"),
        "{}",
        o.text
    );
}

#[test]
fn a_spiral_of_544_degrees_over_three_metres_is_refused() {
    let mut r = PureRun::of_editor(&two_levels(), "uni_spiral_low");
    let item = json!({"origin": [8, 0], "level": "L1", "top_level": "L2", "angle": 0, "shape": "spiral", "radius": 1.1,
        "core": 0.3, "turn": 544.3, "width": 0.8, "max_riser": 0.15, "landing": 1.2});
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "stair", "items": [item]}),
    );
    // 3 m over 544.3 degrees climb 1.98 m a turn; read as radians it would be 0.03 m
    assert!(
        o.is_error && o.text.contains("rise per turn 1.98 m"),
        "{}",
        o.text
    );
}

#[test]
fn a_rebar_mesh_angle_is_created_in_degrees() {
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, ids) = (fx.ed, fx.ids);
    let mut r = PureRun::of_editor(&ed, "uni_mesh_angle");
    let o = r.call("describe_category", &json!({"cat": "rebar_set"}));
    assert!(o.text.contains("angle degrees"), "{}", o.text);
    let item = json!({"host": format!("floor:{}", ids["slab"]), "layout": "area", "type": "10", "angle": 45});
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "rebar_set", "items": [item]}),
    );
    assert!(!o.is_error, "{}", o.text);
    applied(&r, &mut ed);
    let a = num(
        &ed,
        "SELECT angle FROM rebar_set WHERE host_kind='slab' AND host=?1",
        ids["slab"],
    );
    assert!((a - std::f64::consts::FRAC_PI_4).abs() < 1e-9, "{a}");
}

#[test]
fn a_refused_lift_names_the_host() {
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, ids) = (fx.ed, fx.ids);
    let (stair, lv) = (ids["stair"], ed.level);
    let tpl = ddc_model::RailingSpec::new(lv, ddc_model::RailingHost::Path(vec![]));
    let [id, _] = ed.model.add_stair_railings(stair, &tpl).unwrap();
    ed.reload().unwrap();
    let before = rows_of(&ed, "railing");
    let mut r = PureRun::of_editor(&ed, "uni_lift_host");
    let o = r.call(
        "move_elements",
        &json!({"title": "t", "target": {"refs": [format!("railing:{id}")]}, "by": [0.0, 0.0, 0.5]}),
    );
    assert!(
        o.is_error && o.text.contains(&format!("lift stair {stair} instead")),
        "{}",
        o.text
    );
    assert_eq!(rows_of(&ed, "railing"), before);
}

#[test]
fn set_value_source_locks_and_unlocks_a_value_as_lock_value_does() {
    let fx = crate::geom_props::tests::fixture();
    let (mut ed, ids) = (fx.ed, fx.ids);
    let wall = ids["wall"];
    let r_ = |on: bool| json!({"title": "t", "ref": format!("wall:{wall}"), "name": "height", "lock": on});
    let mut r = PureRun::of_editor(&ed, "lock_on");
    let o = r.call("set_value_source", &r_(true));
    assert!(!o.is_error, "{}", o.text);
    applied(&r, &mut ed);
    assert!(ed.model.param_locked("wall", wall, "height").unwrap());
    let by_ai = rows_of(&ed, "param_lock");
    // the same lock by hand writes the same row
    ed.undo();
    assert!(!ed.model.param_locked("wall", wall, "height").unwrap());
    assert!(crate::shell::prop_rows::toggle_lock(
        &mut ed,
        &("wall".to_string(), wall, "height".to_string())
    ));
    assert_eq!(rows_of(&ed, "param_lock"), by_ai);
    // locked again: no effect; unlock, then one undo locks it back
    let mut r = PureRun::of_editor(&ed, "lock_again");
    let o = r.call("set_value_source", &r_(true));
    assert!(
        o.is_error && o.text.contains("already locked"),
        "{}",
        o.text
    );
    let mut r = PureRun::of_editor(&ed, "lock_off");
    let o = r.call("set_value_source", &r_(false));
    assert!(!o.is_error, "{}", o.text);
    applied(&r, &mut ed);
    assert!(!ed.model.param_locked("wall", wall, "height").unwrap());
    ed.undo();
    assert!(ed.model.param_locked("wall", wall, "height").unwrap());
    let mut r = PureRun::of_editor(&ed, "lock_none");
    let o = r.call(
        "set_value_source",
        &json!({"title": "t", "ref": "wall:999999", "name": "height", "lock": true}),
    );
    assert!(o.is_error, "{}", o.text);
}

fn three_walls() -> (Editor, Vec<i64>) {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let layers = [ddc_model::LayerSpec {
        material: "masonry".into(),
        thickness: 0.2,
    }];
    let wt = ed.model.add_wall_type("W200", &layers).unwrap();
    let ids = (0..3)
        .map(|k| {
            let y = k as f64 * 2.0;
            let w = ddc_model::WallSpec {
                a: (0.0, y),
                b: (5.0, y),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            };
            ed.model.add_wall(&w).unwrap()
        })
        .collect();
    ed.reload().unwrap();
    (ed, ids)
}

fn group_rows(ed: &Editor) -> Vec<Vec<String>> {
    let sorted = |t: &str| {
        let mut st = ed
            .model
            .sql()
            .prepare(&format!("SELECT * FROM {t}"))
            .unwrap();
        let n = st.column_count();
        let mut v: Vec<String> = st
            .query_map([], |r| {
                Ok(format!(
                    "{:?}",
                    (0..n)
                        .map(|i| r.get::<_, rusqlite::types::Value>(i))
                        .collect::<Result<Vec<_>, _>>()?
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        v.sort();
        v
    };
    ["el_group", "group_inst", "group_member", "wall"]
        .iter()
        .map(|t| sorted(t))
        .collect()
}

fn run_groups(ed: &mut Editor, args: J) -> ToolOutcome {
    let mut r = PureRun::of_editor(ed, "groups");
    let mut a = args;
    a["title"] = json!("t");
    let o = r.call("edit_groups", &a);
    if !o.is_error {
        applied(&r, ed);
    }
    o
}

#[test]
fn edit_groups_makes_what_the_group_commands_make_and_each_is_one_undo_step() {
    let (mut ed, w) = three_walls();
    let (mut by_hand, _) = three_walls();
    let refs =
        |ids: &[i64]| json!({"refs": ids.iter().map(|i| format!("wall:{i}")).collect::<Vec<_>>()});
    // create: the same rows as the Group command's model call
    let before = group_rows(&ed);
    let o = run_groups(
        &mut ed,
        json!({"action": "create", "name": "Flat A", "target": refs(&w[..2])}),
    );
    assert!(!o.is_error, "{}", o.text);
    by_hand
        .model
        .group_create("Flat A", &[("wall", w[0]), ("wall", w[1])])
        .unwrap();
    assert_eq!(group_rows(&ed), group_rows(&by_hand));
    let g = ed.model.groups().unwrap()[0].id;
    let inst = ed.model.group_instances(g).unwrap()[0].id;
    // place: a second instance, as Place group does
    let made = group_rows(&ed);
    let lv = ed.model.group_instances(g).unwrap()[0].level;
    let o = run_groups(
        &mut ed,
        json!({"action": "place", "group": "Flat A", "level": format!("level:{lv}"), "at": [20.0, 0.0]}),
    );
    assert!(!o.is_error, "{}", o.text);
    by_hand
        .model
        .group_place_turned(g, lv, 20.0, 0.0, 0.0, false)
        .unwrap();
    assert_eq!(group_rows(&ed), group_rows(&by_hand));
    assert_eq!(ed.model.group_instances(g).unwrap().len(), 2);
    ed.undo();
    assert_eq!(group_rows(&ed), made);
    // members: the third wall joins the first instance
    let o = run_groups(
        &mut ed,
        json!({"action": "members", "instance": format!("group_inst:{inst}"), "target": refs(&w[2..])}),
    );
    assert!(!o.is_error, "{}", o.text);
    assert_eq!(ed.model.group_members(inst).unwrap().len(), 3);
    ed.undo();
    assert_eq!(group_rows(&ed), made);
    // delete is refused while an instance stands; ungroup, then delete
    let o = run_groups(
        &mut ed,
        json!({"action": "delete", "group": format!("group:{g}")}),
    );
    assert!(o.is_error && o.text.contains("instance"), "{}", o.text);
    let o = run_groups(
        &mut ed,
        json!({"action": "ungroup", "target": refs(&w[..1])}),
    );
    assert!(!o.is_error, "{}", o.text);
    assert!(ed.model.group_instances(g).unwrap().is_empty());
    let o = run_groups(
        &mut ed,
        json!({"action": "ungroup", "target": refs(&w[..1])}),
    );
    assert!(o.is_error, "nothing grouped any more: {}", o.text);
    let o = run_groups(
        &mut ed,
        json!({"action": "delete", "group": format!("group:{g}")}),
    );
    assert!(!o.is_error, "{}", o.text);
    assert!(ed.model.groups().unwrap().is_empty());
    ed.undo();
    ed.undo();
    assert_eq!(group_rows(&ed), made);
    ed.undo();
    assert_eq!(group_rows(&ed), before);
}

#[test]
fn list_groups_names_instances_and_members_as_references() {
    let (mut ed, w) = three_walls();
    ed.model
        .group_create("Flat A", &[("wall", w[0]), ("wall", w[1])])
        .unwrap();
    let mut r = PureRun::of_editor(&ed, "list_groups");
    let o = r.call("list_groups", &json!({}));
    assert!(!o.is_error, "{}", o.text);
    for want in [
        "\"group:",
        "Flat A",
        "group_inst:",
        &format!("wall:{}", w[0]),
        &format!("wall:{}", w[1]),
    ] {
        assert!(o.text.contains(want), "{want}: {}", o.text);
    }
    let o = r.call("list_groups", &json!({"group": "Nope"}));
    assert!(o.is_error);
}

/// A 6 x 4 room of four walls and a floor whose sketch follows none of them yet.
fn floor_with_sketch() -> (Editor, i64, Vec<i64>) {
    use ddc_geom::sketch::{Sketch, SketchCurve};
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let layers = [ddc_model::LayerSpec {
        material: "masonry".into(),
        thickness: 0.2,
    }];
    let wt = ed.model.add_wall_type("W200", &layers).unwrap();
    let st = ed.model.add_slab_type("F200", &layers).unwrap();
    let walls: Vec<i64> = (0..4)
        .map(|k| {
            let w = ddc_model::WallSpec {
                a: c[k],
                b: c[(k + 1) % 4],
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            };
            ed.model.add_wall(&w).unwrap()
        })
        .collect();
    let slab = ed
        .model
        .add_slab(&ddc_model::SlabSpec {
            level: lv,
            slab_type: st,
            offset: 0.0,
            outer: c.to_vec(),
            holes: vec![],
        })
        .unwrap();
    let v = |p: (f64, f64)| ddc_geom::v2(p.0, p.1);
    let sk = Sketch {
        curves: (0..4)
            .map(|k| SketchCurve::Line {
                a: v(c[k]),
                b: v(c[(k + 1) % 4]),
            })
            .collect(),
    };
    ed.model
        .finish_linked_sketch(ddc_model::SketchHost::Slab(slab), &sk, &[])
        .unwrap();
    ed.reload().unwrap();
    (ed, slab, walls)
}

fn run_links(ed: &mut Editor, args: J) -> ToolOutcome {
    let mut r = PureRun::of_editor(ed, "links");
    let mut a = args;
    a["title"] = json!("t");
    let o = r.call("edit_boundary_links", &a);
    if !o.is_error {
        applied(&r, ed);
    }
    o
}

#[test]
fn edit_boundary_links_links_unlinks_and_accepts_as_the_sketch_commands_do() {
    let (mut ed, slab, w) = floor_with_sketch();
    let host = ddc_model::SketchHost::Slab(slab);
    let floor = format!("floor:{slab}");
    let walls: Vec<String> = w.iter().map(|i| format!("wall:{i}")).collect();
    // link: the links Pick walls makes from the same walls
    let o = run_links(
        &mut ed,
        json!({"host": floor, "action": "link", "walls": walls}),
    );
    assert!(!o.is_error, "{}", o.text);
    let got: Vec<(usize, i64)> = ed
        .model
        .boundary_links(host)
        .unwrap()
        .iter()
        .map(|e| (e.link.edge, e.link.wall))
        .collect();
    let sk = ed.model.sketch_of(host).unwrap().unwrap();
    let mut st = ed
        .model
        .sql()
        .prepare("SELECT id, ax, ay, bx, by FROM wall")
        .unwrap();
    let axes: Vec<(i64, ddc_geom::V2, ddc_geom::V2)> = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                ddc_geom::v2(r.get(1)?, r.get(2)?),
                ddc_geom::v2(r.get(3)?, r.get(4)?),
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    drop(st);
    assert_eq!(axes.len(), 4);
    let by_hand: Vec<(usize, i64)> = crate::boundary_link_ui::links_for(&sk.curves, 0, &w, &axes)
        .iter()
        .map(|l| (l.edge, l.wall))
        .collect();
    assert_eq!(got, by_hand);
    assert_eq!(got.len(), 4);
    // the list reads them back
    let mut r = PureRun::of_editor(&ed, "list_links");
    let o = r.call("list_boundary_links", &json!({"host": floor}));
    assert!(
        !o.is_error && o.text.contains(&format!("wall:{}", w[0])) && o.text.contains("linked"),
        "{}",
        o.text
    );
    // unlink one edge; one undo brings it back
    let o = run_links(
        &mut ed,
        json!({"host": floor, "action": "unlink", "edges": [0]}),
    );
    assert!(!o.is_error, "{}", o.text);
    assert_eq!(ed.model.boundary_links(host).unwrap().len(), 3);
    ed.undo();
    assert_eq!(ed.model.boundary_links(host).unwrap().len(), 4);
    // nothing lost yet: accept_lost is no_effect; a deleted wall leaves a lost edge to accept
    let o = run_links(&mut ed, json!({"host": floor, "action": "accept_lost"}));
    assert!(
        o.is_error && o.text.contains("nothing to change"),
        "{}",
        o.text
    );
    ed.model
        .delete_items("wall_del", &[("wall", w[1])])
        .unwrap();
    ed.reload().unwrap();
    let o = run_links(&mut ed, json!({"host": floor, "action": "accept_lost"}));
    assert!(!o.is_error, "{}", o.text);
    assert!(ed
        .model
        .boundary_links(host)
        .unwrap()
        .iter()
        .all(|e| e.state == ddc_model::LinkState::Linked));
    // unlink all, then a second unlink changes nothing
    let o = run_links(&mut ed, json!({"host": floor, "action": "unlink"}));
    assert!(!o.is_error, "{}", o.text);
    assert!(ed.model.boundary_links(host).unwrap().is_empty());
    let o = run_links(&mut ed, json!({"host": floor, "action": "unlink"}));
    assert!(o.is_error, "{}", o.text);
}

fn run_tags(ed: &mut Editor, args: J) -> ToolOutcome {
    let mut r = PureRun::of_editor(ed, "tags");
    let mut a = args;
    a["title"] = json!("t");
    let o = r.call("tag_elements", &a);
    if !o.is_error {
        applied(&r, ed);
    }
    o
}

#[test]
fn tag_elements_tags_and_numbers_as_the_tag_and_number_tools_do() {
    let (mut ed, w) = three_walls();
    let lv: i64 = ed
        .model
        .sql()
        .query_row("SELECT level FROM wall WHERE id=?1", [w[0]], |r| r.get(0))
        .unwrap();
    let door = |ed: &mut Editor, at: f64| {
        let o = ddc_model::OpeningSpec {
            along: at,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
            kind: "door".into(),
        };
        ed.model.add_opening(w[0], &o).unwrap()
    };
    let (d1, d2) = (door(&mut ed, 1.0), door(&mut ed, 3.5));
    ed.reload().unwrap();
    // tag: the tags the Tag tool's click makes, on the element's level, with the leader
    let o = run_tags(
        &mut ed,
        json!({"action": "tag", "refs": [format!("door:{d1}"), format!("wall:{}", w[1])], "leader": true}),
    );
    assert!(!o.is_error, "{}", o.text);
    let tags = |m: &ddc_model::Model| {
        m.tags(lv)
            .unwrap()
            .into_iter()
            .map(|t| (t.spec.host, t.spec.leader))
            .collect::<Vec<_>>()
    };
    let want = vec![
        (ddc_model::TagHost::Opening(d1), true),
        (ddc_model::TagHost::Wall(w[1]), true),
    ];
    assert_eq!(tags(&ed.model), want);
    // a second tag on the same door is refused as the tool refuses it
    let o = run_tags(
        &mut ed,
        json!({"action": "tag", "refs": [format!("door:{d1}")]}),
    );
    assert!(
        o.is_error && o.text.contains("already tagged"),
        "{}",
        o.text
    );
    // number: D01 then D02, one undo takes both back
    let before = ed.model.tags(lv).unwrap().len();
    let o = run_tags(
        &mut ed,
        json!({"action": "number", "refs": [format!("door:{d1}"), format!("door:{d2}")], "start": "D01"}),
    );
    assert!(!o.is_error, "{}", o.text);
    let mark = |ed: &Editor, id: i64| {
        crate::modify_tools::tags::taken_marks(ed, ddc_model::TagHost::Opening(id)).len()
    };
    let taken = crate::modify_tools::tags::taken_marks(&ed, ddc_model::TagHost::Opening(d1));
    assert!(taken.contains("D01") && taken.contains("D02"), "{taken:?}");
    ed.undo();
    assert_eq!(mark(&ed, d1), 0);
    assert_eq!(ed.model.tags(lv).unwrap().len(), before);
    let o = run_tags(
        &mut ed,
        json!({"action": "number", "refs": [format!("wall:{}", w[0])], "start": "1"}),
    );
    assert!(o.is_error, "a wall has no mark to number: {}", o.text);
}
