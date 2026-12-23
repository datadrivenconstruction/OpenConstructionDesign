// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a model reads and sends through the universal tools: dropped fields are named, a query
//! pages by offset without a session, answers say where an element stands, a refusal routes to
//! the tool that does the job, and a family type is named like any other type.
use super::*;
use serde_json::json;

const LAMP: &str = "family Lamp\ncategory furniture\nhost wall\nparam H length type 200mm\n\
extrude Body rect(0, 0, 100mm, 100mm) z(0, H)\ntype \"Small\" H=200mm\ntype \"Big\" H=400mm\n";
const LAMP2: &str = "family Spot\ncategory furniture\nhost wall\nparam H length type 200mm\n\
extrude Body rect(0, 0, 100mm, 100mm) z(0, H)\ntype \"Small\" H=300mm\n";

fn editor_with_walls(n: usize) -> crate::editor::Editor {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let layers = [ddc_model::LayerSpec {
        material: "masonry".into(),
        thickness: 0.2,
    }];
    let wt = ed.model.add_wall_type("W200", &layers).unwrap();
    for k in 0..n {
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
        ed.model.add_wall(&w).unwrap();
    }
    ed.reload().unwrap();
    ed
}

fn json_of(o: &ToolOutcome) -> J {
    serde_json::from_str(&o.text).unwrap_or_else(|e| panic!("{e}: {}", o.text))
}

fn refs(v: &J) -> Vec<String> {
    v["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_field_the_category_does_not_read_is_named_in_the_reply() {
    let ed = editor_with_walls(0);
    let mut r = PureRun::of_editor(&ed, "args_ignored");
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "wall", "items": [
            {"a": [0, 0], "b": [4, 0], "US_Size": "3in"},
            {"a": [0, 3], "b": [4, 3], "name": "South", "height": 2.8},
        ]}),
    );
    // a field the category does not read is refused by name with what it takes: nothing is created
    assert!(o.is_error, "{}", o.text);
    let v = json_of(&o);
    assert_eq!(v["code"], "invalid_args", "{v}");
    let why = v["reason"].as_str().unwrap();
    assert!(why.contains("unknown field US_Size for a wall"), "{v}");
    assert!(
        why.contains("wall takes a, b, base_offset, height, wall_type, bulge, level, type"),
        "{v}"
    );
    assert!(why.contains("describe_category wall"), "{v}");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "wall", "items": [{"a": [0, 0], "b": [4, 0], "name": "North"}]}));
    assert!(
        o.is_error
            && json_of(&o)["reason"]
                .as_str()
                .unwrap()
                .contains("unknown field name for a wall"),
        "{}",
        o.text
    );
    let o = r.call("query_elements", &json!({"filter": "wall"}));
    assert_eq!(
        json_of(&o)["total"],
        0,
        "a refused call creates nothing: {}",
        o.text
    );
    // a call whose fields are all read is made and carries no warning
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "wall", "items": [{"a": [0, 6], "b": [4, 6], "height": 2.8}]}),
    );
    assert!(!o.is_error, "{}", o.text);
    assert!(json_of(&o).get("ignored_fields").is_none(), "{}", o.text);
}

#[test]
fn a_query_pages_by_offset_in_a_fresh_session() {
    let ed = editor_with_walls(5);
    let page = |tag: &str, offset: u64| {
        // each page is its own session: no set of an earlier call is there to page through
        let mut r = PureRun::of_editor(&ed, tag);
        let o = r.call(
            "query_elements",
            &json!({"filter": "wall", "limit": 2, "offset": offset}),
        );
        assert!(!o.is_error, "{}", o.text);
        json_of(&o)
    };
    let (a, b, c) = (
        page("args_page_a", 0),
        page("args_page_b", 2),
        page("args_page_c", 4),
    );
    assert_eq!(a["total"], 5, "{a}");
    assert_eq!(b["total"], 5, "{b}");
    assert_eq!((refs(&a).len(), refs(&b).len(), refs(&c).len()), (2, 2, 1));
    let mut all: Vec<String> = [refs(&a), refs(&b), refs(&c)].concat();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 5, "pages overlap or skip rows: {all:?}");
    assert!(b["next"].as_str().unwrap().ends_with("@4"), "{b}");
    assert!(c.get("next").is_none(), "{c}");
}

#[test]
fn a_read_says_where_the_element_stands() {
    let ed = editor_with_walls(1);
    let mut r = PureRun::of_editor(&ed, "args_bbox");
    let o = r.call("get_element", &json!({"ref": "wall:1"}));
    let v = json_of(&o);
    let (lo, hi) = (&v["bbox"]["min"], &v["bbox"]["max"]);
    assert!(
        lo[0].as_f64().unwrap() <= 0.01 && hi[0].as_f64().unwrap() >= 4.99,
        "{v}"
    );
    assert!((hi[2].as_f64().unwrap() - 3.0).abs() < 0.01, "{v}");
    assert!(
        v.get("outline").is_none(),
        "a wall has a box, no flat outline: {v}"
    );
    let made = r.call("create_elements", &json!({"title": "t", "cat": "floor", "items": [{"outer": [[0, 0], [6, 0], [6, 4], [0, 4]]}]}));
    let floor = json_of(&made)["created"][0].as_str().unwrap().to_string();
    let v = json_of(&r.call("get_element", &json!({"ref": floor})));
    assert_eq!(v["outline"]["points"].as_array().unwrap().len(), 4, "{v}");
    assert_eq!(v["outline"]["holes"], 0, "{v}");
    // the same box and outline are columns of a query
    let q = json_of(&r.call(
        "query_elements",
        &json!({"filter": "category=floor", "fields": ["bbox", "outline"]}),
    ));
    assert_eq!(
        q["cols"],
        json!(["ref", "type", "lvl", "bbox", "outline"]),
        "{q}"
    );
    assert!(q["rows"][0][3]["max"][0].as_f64().unwrap() >= 5.99, "{q}");
    assert_eq!(
        q["rows"][0][4]["points"].as_array().unwrap().len(),
        4,
        "{q}"
    );
}

#[test]
fn a_read_gives_the_axis_of_a_member_solid() {
    use ddc_geom::gsolid::{Form, Frame, Section};
    let mut ed = editor_with_walls(0);
    let lv = ed.levels()[0].0;
    let rect = Section::polygon(vec![
        ddc_geom::v2(0.1, -0.1),
        ddc_geom::v2(0.3, -0.1),
        ddc_geom::v2(0.3, 0.1),
        ddc_geom::v2(0.1, 0.1),
    ]);
    let spec = |form| ddc_model::SolidSpec {
        level: lv,
        name: "bar".into(),
        void: false,
        material: "steel".into(),
        frame: Frame::default(),
        form,
        ifc: None,
    };
    let bar = ed
        .model
        .add_solid(&spec(Form::Extrusion {
            profile: rect.clone(),
            start: 1.0,
            end: 4.0,
        }))
        .unwrap();
    let ring = ddc_geom::arc::BulgeRing::from_polygon(rect.outer.pts.clone());
    let lump = ed
        .model
        .add_solid(&spec(Form::Blend {
            bottom: ring.clone(),
            top: ring,
            height: 1.0,
        }))
        .unwrap();
    ed.reload().unwrap();
    let mut r = PureRun::of_editor(&ed, "args_axis");
    let v = json_of(&r.call("get_element", &json!({"ref": format!("solid:{bar}")})));
    assert_eq!(v["axis"]["start"], json!([0.2, 0, 1]), "{v}");
    assert_eq!(v["axis"]["end"], json!([0.2, 0, 4]), "{v}");
    let v = json_of(&r.call("get_element", &json!({"ref": format!("solid:{lump}")})));
    assert!(
        v["axis"]["none"]
            .as_str()
            .unwrap()
            .contains("not prismatic"),
        "{v}"
    );
    let q = json_of(&r.call(
        "query_elements",
        &json!({"filter": "category=solid", "fields": ["axis"]}),
    ));
    assert_eq!(q["cols"], json!(["ref", "type", "lvl", "axis"]), "{q}");
    assert_eq!(q["rows"][0][3]["length"], json!(3), "{q}");
}

#[test]
fn a_run_refuses_a_name_or_type_with_the_tool_that_does_the_job() {
    let mut ed = editor_with_walls(0);
    ed.model
        .add_mep_system("CW", ddc_geom::mep::SystemKind::ColdWater)
        .unwrap();
    let mut r = PureRun::of_editor(&ed, "args_route");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "mep", "items": [
        {"system": "mep_system:1", "dn": 25, "material": "Steel", "points": [[0, 0, 1], [3, 0, 1]]}]}));
    assert!(!o.is_error, "{}", o.text);
    let run = json_of(&o)["created"][0].as_str().unwrap().to_string();
    let o = r.call(
        "elem_set",
        &json!({"title": "t", "ref": run, "name": "US_Size", "value": "1in"}),
    );
    assert!(o.is_error && o.text.contains("dn for a pipe"), "{}", o.text);
    let o = r.call(
        "elem_set",
        &json!({"title": "t", "ref": run, "name": "mark", "value": "P1"}),
    );
    assert!(
        o.is_error && o.text.contains("known by its system"),
        "{}",
        o.text
    );
    let o = r.call(
        "elem_set_type",
        &json!({"title": "t", "ref": run, "type": "Steel 25"}),
    );
    assert!(
        o.is_error
            && o.text
                .contains("has no types: a run has no type or size name"),
        "{}",
        o.text
    );
}

#[test]
fn a_family_type_is_named_like_any_other_type_and_a_shared_name_is_not_guessed() {
    let mut ed = editor_with_walls(1);
    ed.model.load_family(LAMP).unwrap();
    ed.model.load_family(LAMP2).unwrap();
    ed.reload().unwrap();
    let mut r = PureRun::of_editor(&ed, "args_comp_type");
    let place = |r: &mut PureRun, ty: &str, x: f64| {
        r.call(
            "create_elements",
            &json!({"title": "t", "cat": "comp", "items": [
        {"type": ty, "host": "wall:1", "at": [x, 0, 1.2], "rotation": 90}]}),
        )
    };
    let o = place(&mut r, "Big", 1.0);
    assert!(!o.is_error, "a type of one family by its name: {}", o.text);
    let o = place(&mut r, "Small", 2.0);
    assert!(
        o.is_error && o.text.contains("used by several types") && o.text.contains("comp_type:"),
        "{}",
        o.text
    );
    let id: i64 = ed
        .model
        .sql()
        .query_row(
            "SELECT min(id) FROM comp_type WHERE name='Small'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let o = place(&mut r, &format!("comp_type:{id}"), 3.0);
    assert!(!o.is_error, "{}", o.text);
}
