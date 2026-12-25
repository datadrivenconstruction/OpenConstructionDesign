// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "How much concrete on floor 2": an answer from data, and nothing done to the model.

use crate::{e2e_ai_common, e2e_common};

use ddc_ai::fake::ScriptedProvider;
use ddc_ai::Mode;
use ddc_app::ai::UiEvent;
use ddc_app::editor::Editor;
use ddc_model::{SlabSpec, WallSpec};
use e2e_ai_common::*;
use e2e_common::count;
use serde_json::json;

/// Floor 2: slab 10 x 8 x 0.25 = 20 m³, wall 5 x 3 x 0.2 = 3 m³; floor 1 only adds noise.
fn model() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let first = ed.level;
    let floor2 = add_level(&mut ed, "Floor 2", 3.0);
    let st = ed.model.add_slab_type("S250", &concrete(0.25)).unwrap();
    let wt = ed.model.add_wall_type("W200", &concrete(0.2)).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    ed.model
        .add_slab(&SlabSpec {
            level: floor2,
            slab_type: st,
            offset: 0.0,
            outer: ring.clone(),
            holes: vec![],
        })
        .unwrap();
    ed.model
        .add_slab(&SlabSpec {
            level: first,
            slab_type: st,
            offset: 0.0,
            outer: ring,
            holes: vec![],
        })
        .unwrap();
    let wall = |level, y| WallSpec {
        a: (0.0, y),
        b: (5.0, y),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    };
    ed.model
        .add_walls(&[wall(floor2, 20.0), wall(first, 20.0)])
        .unwrap();
    ed.reload().unwrap();
    (ed, floor2)
}

fn ask(ed: &mut Editor) -> (ddc_app::ai::UiSession, std::sync::Arc<ScriptedProvider>) {
    let provider = ScriptedProvider::new(script(vec![tool(
        "quantities",
        json!({"target": {"filter": "level=2"}, "group_by": "material"}),
    )]));
    let mut s = start(ed, cfg(provider.clone()));
    turn(&mut s, ed, "how much concrete on floor 2", Mode::ReadOnly);
    (s, provider)
}

#[test]
fn concrete_of_floor_2_matches_the_hand_calculation() {
    let (mut ed, floor2) = model();
    let (_s, provider) = ask(&mut ed);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{}", results[0].0);
    let reply = parsed(&results[0].0);
    let groups = reply["groups"].as_array().expect("groups");
    let got = groups
        .iter()
        .find(|g| g["key"] == json!("Concrete"))
        .expect("concrete")["volume"]
        .as_f64()
        .unwrap();
    assert!((got - 23.0).abs() < 0.01, "{got}");

    let totals = ed.model.material_totals(Some(floor2)).unwrap();
    let want: f64 = totals
        .iter()
        .filter(|m| m.material == "Concrete")
        .map(|m| m.volume)
        .sum();
    assert!((got - want).abs() < 0.01, "{got} against {want}");
}

#[test]
fn a_question_changes_nothing_and_makes_no_plan() {
    let (mut ed, _) = model();
    let before = live_hash(&ed.model);
    let ops = count(&ed.model, "op");
    let (mut s, _provider) = ask(&mut ed);
    assert_eq!(live_hash(&ed.model), before);
    assert_eq!(count(&ed.model, "op"), ops);
    assert!(s.plan().is_none());
    assert!(!s.can_apply());
    assert_eq!(s.apply(&mut ed), Err(ddc_app::ai::AiError::EmptyPlan));
}

#[test]
fn a_schedule_export_is_only_an_offer_to_the_person() {
    let (mut ed, _) = model();
    let before = live_hash(&ed.model);
    let provider = ScriptedProvider::new(script(vec![tool(
        "export_schedule",
        json!({"cat": "wall", "filter": "level=2"}),
    )]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    turn(&mut s, &mut ed, "export", Mode::ReadOnly);
    let events = s.drain_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, UiEvent::ExportOffer { cat, .. } if cat == "wall")),
        "{events:?}"
    );
    assert_eq!(
        parsed(&tool_results(&provider)[0].0)["status"],
        json!("offered")
    );
    assert_eq!(live_hash(&ed.model), before);
}

fn one_call(ed: &mut Editor, name: &str, args: serde_json::Value) -> serde_json::Value {
    let provider = ScriptedProvider::new(script(vec![tool(name, args)]));
    let mut s = start(ed, cfg(provider.clone()));
    turn(&mut s, ed, "measure", Mode::ReadOnly);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    parsed(&results[0].0)
}

#[test]
fn a_diagonal_wall_is_measured_along_its_axis_not_its_box() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (l, wt) = (ed.level, ed.types[0].id);
    let id = ed
        .model
        .add_walls(&[WallSpec {
            a: (0.0, 0.0),
            b: (3.0, 4.0),
            level: l,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        }])
        .unwrap()[0];
    ed.reload().unwrap();
    let r = one_call(&mut ed, "measure", json!({"kind": "length", "a": format!("wall:{id}")}));
    assert!((r["value"].as_f64().unwrap() - 5.0).abs() < 1e-3, "{r}");
}

#[test]
fn an_arc_wall_counts_the_arc_in_quantities_and_doors_have_area_and_volume() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (l, wt) = (ed.level, ed.types[0].id);
    let spec = WallSpec {
        a: (0.0, 0.0),
        b: (4.0, 0.0),
        level: l,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    };
    let bulge = 1.0; // half circle: arc length = pi * 2
    let w = ed.model.add_arc_wall(&spec, bulge).unwrap();
    let o = ddc_model::OpeningSpec {
        along: 1.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    };
    ed.model.add_opening(w, &o).unwrap();
    ed.reload().unwrap();
    let r = one_call(&mut ed, "quantities", json!({"target": {"filter": "wall"}, "group_by": "cat"}));
    let len = r["groups"][0]["length"].as_f64().unwrap();
    assert!((len - 2.0 * std::f64::consts::PI).abs() < 0.01, "{r}");
    let r = one_call(&mut ed, "quantities", json!({"target": {"filter": "door"}, "group_by": "cat"}));
    let g = &r["groups"][0];
    let th: f64 = ed.model.sql().query_row(
        "SELECT sum(thickness) FROM wall_type_layer WHERE wtype=?1", [wt], |x| x.get(0)).unwrap();
    assert!((g["area"].as_f64().unwrap() - 0.9 * 2.1).abs() < 0.01, "{r}");
    assert!((g["volume"].as_f64().unwrap() - 0.9 * 2.1 * th).abs() < 0.01, "{r}");
    assert_eq!(r["not_measured"], json!(0), "{r}");
}

#[test]
fn quantities_report_wall_weight_from_layer_density() {
    let (mut ed, _) = model();
    let mats: Vec<String> = {
        let mut q = ed.model.sql().prepare("SELECT DISTINCT material FROM wall_qty").unwrap();
        q.query_map([], |r| r.get(0)).unwrap().flatten().collect()
    };
    for name in &mats {
        let mut s = ed.model.material(name).unwrap().spec;
        s.density = Some(1500.0);
        ed.model.set_material(name, &s).unwrap();
    }
    let r = one_call(&mut ed, "quantities", json!({"target": "wall", "group_by": "category"}));
    let g = &r["groups"][0];
    let v = g["volume"].as_f64().unwrap();
    let kg = g["weight_kg"].as_f64().expect("weight of the walls");
    assert!((kg - v * 1500.0).abs() <= 1.0 + v * 1500.0 * 1e-3, "{r}");
    let want = ed.wall_masses().values().map(|m| m.kg).sum::<f64>();
    assert!((kg - want).abs() <= 1.0 + want * 1e-3, "{kg} != {want}: {r}");
}

#[test]
fn a_layered_slab_reports_its_net_concrete_apart_from_screed_and_insulation() {
    let mut ed = Editor::new_in_memory().unwrap();
    let layer = |m: &str, t: f64| ddc_model::LayerSpec { material: m.to_string(), thickness: t };
    let st = ed
        .model
        .add_slab_type("Floor build-up", &[layer("Screed", 0.05), layer("Impact Insulation", 0.03), layer("Concrete", 0.2)])
        .unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (0.0, 5.0)];
    ed.model.add_slab(&SlabSpec { level: ed.level, slab_type: st, offset: 0.0, outer: ring, holes: vec![] }).unwrap();
    ed.reload().unwrap();
    let r = one_call(&mut ed, "quantities", json!({"target": "slab", "group_by": "category"}));
    let g = &r["groups"][0];
    let all = g["volume"].as_f64().unwrap();
    let concrete = g["concrete_volume"].as_f64().expect("net concrete of the slabs");
    assert!((all - 50.0 * 0.28).abs() < 0.01, "{r}");
    assert!((concrete - 50.0 * 0.2).abs() < 0.01, "{r}");
    // the material breakdown has its own concrete line, and screed is not in it
    let m = one_call(&mut ed, "quantities", json!({"target": "slab", "group_by": "material"}));
    let line = |k: &str| m["groups"].as_array().unwrap().iter().find(|x| x["key"] == json!(k)).map(|x| x["volume"].as_f64().unwrap());
    assert!((line("Concrete").expect("concrete line") - 10.0).abs() < 0.01, "{m}");
    assert!((line("Screed").expect("screed line") - 2.5).abs() < 0.01, "{m}");
}

#[test]
fn rooms_group_by_their_use_kind() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mk = |ed: &mut Editor, name: &str, x: f64| {
        ed.model
            .add_room(&ddc_model::RoomSpec { level: ed.level, name: name.into(), number: "1".into(), point: (x, 1.0), height: 3.0 })
            .unwrap()
    };
    let (a, b, _c) = (mk(&mut ed, "Room A", 1.0), mk(&mut ed, "Room B", 11.0), mk(&mut ed, "Room C", 21.0));
    let text = |s: &str| Some((rusqlite::types::Value::Text(s.into()), ""));
    ed.model.set_prop("room", a, "RoomKind", text("office")).unwrap();
    ed.model.set_prop("room", b, "RoomKind", text("Office")).unwrap();
    ed.reload().unwrap();
    let r = one_call(&mut ed, "quantities", json!({"target": "room", "group_by": "use"}));
    let groups = r["groups"].as_array().unwrap();
    let n = |k: &str| groups.iter().find(|x| x["key"] == json!(k)).map(|x| x["count"].as_u64().unwrap());
    assert_eq!(n("office"), Some(2), "{r}");
    assert_eq!(n("unset"), Some(1), "{r}");
}

#[test]
fn the_model_overview_names_its_two_area_bases() {
    let (mut ed, _) = model();
    let r = one_call(&mut ed, "get_context", json!({}));
    let note = r["totals"]["area_bases"].as_str().expect("area_bases note");
    assert!(note.contains("net") && note.contains("gross"), "{note}");
}

#[test]
fn quantities_schema_and_handler_agree_on_optional_target_and_group() {
    let (mut ed, _) = model();
    let r = one_call(&mut ed, "quantities", json!({}));
    assert_eq!(r["group_by"], json!("cat"), "{r}");
    let keys: Vec<&str> = r["groups"].as_array().unwrap().iter().map(|g| g["key"].as_str().unwrap()).collect();
    assert!(keys.contains(&"wall") && keys.contains(&"floor"), "whole model: {r}");
    let r = one_call(&mut ed, "quantities", json!({"target": "wall", "group_by": "category"}));
    assert_eq!(r["total"], json!(2), "{r}");
    assert_eq!(r["groups"][0]["key"], json!("wall"), "{r}");
}

fn one_call_raw(ed: &mut Editor, name: &str, args: serde_json::Value) -> (String, bool, Vec<UiEvent>) {
    let provider = ScriptedProvider::new(script(vec![tool(name, args)]));
    let mut s = start(ed, cfg(provider.clone()));
    turn(&mut s, ed, "export", Mode::ReadOnly);
    let events = s.drain_events();
    let r = tool_results(&provider).remove(0);
    (r.0, r.1, events)
}

#[test]
fn export_schedule_takes_the_create_schedule_layout_and_a_project_path() {
    let (mut ed, _) = model();
    let args = json!({"cat": "wall", "columns": ["id", "Length"], "group_by": ["type"],
        "sort": {"col": "len", "desc": true}, "filters": {"len": ">=1"}, "path": "out/walls.xlsx"});
    let (text, err, events) = one_call_raw(&mut ed, "export_schedule", args);
    assert!(!err, "{text}");
    let opts = events
        .iter()
        .find_map(|e| match e {
            UiEvent::ExportOffer { opts, .. } => Some(opts.clone()),
            _ => None,
        })
        .expect("an offer");
    assert_eq!(opts.path.as_deref(), Some("out/walls.xlsx"));
    let p = opts.preset.expect("laid out");
    assert_eq!(p.group, vec!["type"]);
    assert_eq!(p.sort, Some(("len".to_string(), false)));
    assert_eq!(p.filters, vec![("len".to_string(), ">=1".to_string())]);
}

#[test]
fn export_schedule_refuses_a_path_outside_the_project_and_unknown_columns_with_a_hint() {
    let (mut ed, _) = model();
    let (text, err, events) = one_call_raw(&mut ed, "export_schedule", json!({"cat": "wall", "path": "../x.xlsx"}));
    assert!(err && text.contains("inside the project"), "{text}");
    assert!(!events.iter().any(|e| matches!(e, UiEvent::ExportOffer { .. })));
    let (text, err, _) = one_call_raw(&mut ed, "export_schedule", json!({"cat": "wall", "columns": ["lenght"]}));
    assert!(err && text.contains("did you mean lenght -> len") && text.contains("valid keys"), "{text}");
}

#[test]
fn an_empty_room_schedule_points_at_the_closed_wall_regions() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (l, wt) = (ed.level, ed.types[0].id);
    let w = |a, b| WallSpec { a, b, level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    ed.model
        .add_walls(&[
            w((0.0, 0.0), (5.0, 0.0)),
            w((5.0, 0.0), (5.0, 4.0)),
            w((5.0, 4.0), (0.0, 4.0)),
            w((0.0, 4.0), (0.0, 0.0)),
        ])
        .unwrap();
    ed.reload().unwrap();
    for (tool_name, args) in [
        ("schedule", json!({"cat": "room"})),
        ("create_schedule", json!({"cat": "room"})),
        ("export_schedule", json!({"cat": "room"})),
    ] {
        let r = one_call(&mut ed, tool_name, args);
        let regions = r["hint"]["closed_wall_regions"][0]["regions"].as_i64();
        assert_eq!(regions, Some(1), "{tool_name}: {r}");
        assert!(r["hint"]["next"].as_str().unwrap().contains("place_rooms"), "{r}");
    }
}

#[test]
fn wall_area_is_the_face_and_a_layered_floor_counts_once_per_level() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (l, wt) = (ed.level, ed.types[0].id);
    let w = ed
        .model
        .add_walls(&[WallSpec {
            a: (0.0, 0.0),
            b: (4.0, 0.0),
            level: l,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        }])
        .unwrap()[0];
    let o = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    ed.model.add_opening(w, &o).unwrap();
    let layers = [("concrete", 0.2), ("screed", 0.05), ("finish", 0.01)]
        .map(|(m, t)| ddc_model::LayerSpec { material: m.into(), thickness: t });
    let st = ed.model.add_slab_type("three layers", &layers).unwrap();
    ed.model
        .add_slab(&SlabSpec {
            level: l,
            slab_type: st,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)],
            holes: vec![],
        })
        .unwrap();
    ed.reload().unwrap();
    let face = 4.0 * 3.0 - 0.9 * 2.1;
    let r = one_call(&mut ed, "quantities", json!({"target": {"filter": "wall"}, "group_by": "cat"}));
    assert!((r["groups"][0]["area"].as_f64().unwrap() - face).abs() < 0.01, "{r}");
    let t = ed.model.model_totals().unwrap();
    assert!((t.wall_face_area - face).abs() < 1e-9);
    let r = one_call(&mut ed, "quantities", json!({"target": {"filter": "floor"}, "group_by": "level"}));
    assert!((r["groups"][0]["area"].as_f64().unwrap() - 20.0).abs() < 0.01, "{r}");
    assert!((t.slab_area - 20.0).abs() < 1e-9);
}

/// Walls of two types whose DIN 276 cost groups sit on the types; on the current level
/// W200 5 m and 3 m, W300 4 m, on the other one W200 5 m. A new schedule lists the whole building.
fn coded() -> Editor {
    use ddc_model::{PVal, ParamSet, ParamSpec, ParamType};
    let (mut ed, _) = model();
    let w200: i64 = ed.model.sql().query_row("SELECT id FROM wall_type WHERE name='W200'", [], |r| r.get(0)).unwrap();
    let w300 = ed.model.add_wall_type("W300", &concrete(0.3)).unwrap();
    let wall = |x: f64, wall_type, y| WallSpec {
        a: (0.0, y),
        b: (x, y),
        level: ed.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: None,
    };
    ed.model.add_walls(&[wall(4.0, w300, 30.0), wall(3.0, w200, 40.0)]).unwrap();
    let spec = ParamSpec {
        name: "Classification.DIN276".into(),
        ptype: ParamType::Text,
        per_type: true,
        unit: String::new(),
        group: "Classification".into(),
        guid: None,
        categories: vec!["wall".into()],
    };
    let p = ed.model.add_param(&spec).unwrap();
    let set = |id: i64, code: &str| ParamSet { param: p, kind: "wall_type".into(), id, value: Some(PVal::Text(code.into())) };
    ed.model.set_param_values(&[set(w200, "331"), set(w300, "332")]).unwrap();
    ed.reload().unwrap();
    ed
}

#[test]
fn grouping_by_a_classification_is_the_same_from_the_menu_and_from_the_assistant() {
    use ddc_app::schedule::{group::Line, ui::View, Cat};
    let mut ed = coded();
    let (text, err, events) = one_call_raw(&mut ed, "create_schedule", json!({"cat": "wall", "classification": "din 276"}));
    assert!(!err, "{text}");
    let made = events
        .iter()
        .find_map(|e| match e {
            UiEvent::ScheduleMade(m) => Some(m.preset.clone()),
            _ => None,
        })
        .expect("a schedule");
    let mut v = View::default();
    v.cat = Cat::Walls;
    v.sync(&ed);
    v.group_by_classification("DIN276", ed.tool.units).unwrap();
    let ui = v.preset_of(Cat::Walls);
    assert_eq!((&ui.group, ui.subtotals), (&made.group, made.subtotals));
    assert_eq!(ui.group.len(), 1, "one level: the codes");
    let tb = v.table.clone().unwrap();
    assert_eq!(v.group_lines(), made.lay(&tb, ed.tool.units).lines.as_slice(), "the same groups and subtotals");
    let w200 = |w: &&ddc_app::editor::Wall| ed.types.iter().any(|t| t.id == w.wall_type && t.name == "W200");
    assert_eq!(ed.walls.iter().filter(w200).count(), 2, "both W200 walls on this level");
    let len = tb.cols.iter().position(|c| c.key == "len").unwrap();
    let (mut heads, mut subs) = (vec![], vec![]);
    for l in v.group_lines() {
        match l {
            Line::Head { text, n, .. } => heads.push((text.rsplit(": ").next().unwrap_or_default().to_string(), *n)),
            Line::Sub { tot, n, .. } => subs.push((*n, (tot[len].unwrap() * 1000.0).round() / 1000.0)),
            _ => {}
        }
    }
    assert_eq!(heads, [("331".to_string(), 3), ("332".to_string(), 1)], "a row per wall");
    assert_eq!(subs, [(3, 13.0), (1, 4.0)], "per code: walls and their summed length");
}

#[test]
fn a_classification_the_category_lacks_is_refused_with_the_ones_present() {
    let mut ed = coded();
    let (text, err, _) = one_call_raw(&mut ed, "create_schedule", json!({"cat": "wall", "classification": "Uniclass"}));
    assert!(err && text.contains("present: DIN276"), "{text}");
    let mut v = ddc_app::schedule::ui::View::default();
    v.sync(&ed);
    assert!(v.group_by_classification("Uniclass", ed.tool.units).is_err());
}

/// A dome turned by a script and a thickened freeform shell are measured by their material, and
/// `freeform` is a query category.
#[test]
fn solids_and_freeform_shells_count_by_material() {
    use ddc_geom::nurbs::{ruled, Curve, Trim};
    let mut ed = Editor::new_in_memory().unwrap();
    let script = "part('dome', revolve_axis({{0, 0}, {3, 0}, {0, 3}}, vec3(0, 0, 0), vec3(0, 0, 1)), 'Marble')";
    let (mut s, provider) = run(&mut ed, vec![tool("run_script", json!({"title": "Dome", "script": script, "params": {}}))]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    let line = |m: &serde_json::Value, k: &str| {
        m["groups"].as_array().unwrap().iter().find(|x| x["key"] == json!(k)).map(|x| x["volume"].as_f64().unwrap())
    };
    let m = one_call(&mut ed, "quantities", json!({"group_by": "material"}));
    // cone r 3, h 3: 9π, the facets a little less
    let dome = line(&m, "Marble").unwrap_or_else(|| panic!("no Marble line: {m}"));
    assert!(dome > 0.97 * 9.0 * std::f64::consts::PI && dome <= 9.0 * std::f64::consts::PI + 1e-6, "{m}");

    let p = |x: f64, y: f64, z: f64| ddc_geom::v3(x, y, z);
    let a = Curve::polyline(&[p(0.0, 0.0, 3.0), p(10.0, 0.0, 3.0)]).unwrap();
    let b = Curve::polyline(&[p(0.0, 4.0, 3.0), p(10.0, 4.0, 3.0)]).unwrap();
    let level = ed.level;
    ed.model
        .add_freeform(&ddc_model::FreeformSpec {
            level,
            name: "Canopy".into(),
            material: "Limestone".into(),
            surface: ruled(&a, &b).unwrap(),
            thickness: 0.2,
            side: ddc_model::ShellSide::Normal,
            trim: Trim::default(),
            origin: "ruled".into(),
        })
        .unwrap();
    ed.reload().unwrap();
    let m = one_call(&mut ed, "quantities", json!({"group_by": "material"}));
    let shell = line(&m, "Limestone").unwrap_or_else(|| panic!("no Limestone line: {m}"));
    assert!((shell - 10.0 * 4.0 * 0.2).abs() < 1e-3, "{m}");
    let q = one_call(&mut ed, "query_elements", json!({"filter": "freeform"}));
    assert_eq!(q["total"], json!(1), "{q}");
}
