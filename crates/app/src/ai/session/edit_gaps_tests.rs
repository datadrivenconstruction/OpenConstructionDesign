// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The AI edits stored properties through the universal tools and gets what the panel writes.
use super::*;
use crate::geom_props::tests::fixture;
use ddc_model::TypeScope;
use serde_json::json;

fn set_by_tool(r: &mut PureRun, target: String, set: J) -> String {
    let o = r.call("update_elements", &json!({"title": "t", "target": {"refs": [target]}, "set": set}));
    assert!(!o.is_error, "{}", o.text);
    o.text
}

fn set_one(r: &mut PureRun, target: String, name: &str, value: &str) -> String {
    let o = r.call("elem_set", &json!({"title": "t", "ref": target, "name": name, "value": value}));
    assert!(!o.is_error, "{}", o.text);
    o.text
}

#[test]
fn a_slab_outline_is_edited_in_place_by_both_tools() {
    let mut fx = fixture();
    let id = fx.ids["slab"];
    let ring = json!([[20, 0], [28, 0], [28, 6], [20, 6]]);
    let mut a = PureRun::of_editor(&fx.ed, "outline_a");
    set_by_tool(&mut a, format!("floor:{id}"), json!({"outer": ring}));
    let mut b = PureRun::of_editor(&fx.ed, "outline_b");
    set_one(&mut b, format!("slab:{id}"), "outer", &ring.to_string());
    let m = &mut fx.ed.model;
    let holes = m.slab_rings(id).unwrap()[1..].to_vec();
    m.set_slab_boundary(id, &[(20.0, 0.0), (28.0, 0.0), (28.0, 6.0), (20.0, 6.0)], &holes).unwrap();
    let want = m.slab_rings(id).unwrap();
    assert_eq!(a.core.ed.model.slab_rings(id).unwrap(), want);
    assert_eq!(b.core.ed.model.slab_rings(id).unwrap(), want);
}

#[test]
fn roof_slope_pipe_slope_and_stair_material_are_set_by_both_tools() {
    let mut fx = fixture();
    let (roof, run, stair) = (fx.ids["roof"], fx.ids["mep_run"], fx.ids["stair"]);
    let mut a = PureRun::of_editor(&fx.ed, "gaps_a");
    set_by_tool(&mut a, format!("roof:{roof}"), json!({"slope": 40}));
    set_by_tool(&mut a, format!("mep:{run}"), json!({"slope": 2}));
    set_by_tool(&mut a, format!("stair:{stair}"), json!({"material": "Oak"}));
    let mut b = PureRun::of_editor(&fx.ed, "gaps_b");
    set_one(&mut b, format!("roof:{roof}"), "slope", "40");
    set_one(&mut b, format!("mep_run:{run}"), "slope", "2");
    set_one(&mut b, format!("stair:{stair}"), "material", "Oak");
    let m = &mut fx.ed.model;
    for (t, id, n, v) in [("roof", roof, "slope", "40"), ("mep_run", run, "mep.row.slope", "2"), ("stair", stair, "material", "Oak")] {
        crate::elem::api::set(m, t, id, n, v, &TypeScope::Auto).unwrap();
    }
    for r in [&a, &b] {
        let got = &r.core.ed.model;
        assert_eq!(got.roof(roof).unwrap(), m.roof(roof).unwrap());
        assert_eq!(got.mep_run(run).unwrap(), m.mep_run(run).unwrap());
        assert_eq!(got.stair(stair).unwrap(), m.stair(stair).unwrap());
    }
}

#[test]
fn a_field_that_cannot_be_set_names_the_way_out() {
    let fx = fixture();
    let mut r = PureRun::of_editor(&fx.ed, "gaps_refusal");
    let stair = fx.ids["stair"];
    let o = r.call("update_elements", &json!({"title": "t", "target": {"refs": [format!("stair:{stair}")]}, "set": {"colour": "red"}}));
    assert!(o.is_error && o.text.contains("material"), "{}", o.text);
    let wall = fx.ids["wall"];
    let o = r.call("elem_set", &json!({"title": "t", "ref": format!("wall:{wall}"), "name": "top_auto", "value": "1"}));
    assert!(o.is_error && o.text.contains("top_profile"), "{}", o.text);
}

#[test]
fn a_stored_shape_that_cannot_be_set_gives_its_reason_by_both_tools() {
    let fx = fixture();
    let mut r = PureRun::of_editor(&fx.ed, "gaps_shape");
    for (table, name, why) in [
        ("mass", "form", "set height, or use the mass edit tools"),
        ("mesh", "indices", "make it editable first"),
        ("mesh", "positions", "make it editable first"),
        ("solid", "def", "set height, or use the edit tools of the solid"),
    ] {
        let target = format!("{table}:{}", fx.ids[table]);
        let o = r.call("elem_set", &json!({"title": "t", "ref": target, "name": name, "value": "1"}));
        assert!(o.is_error && o.text.contains(why) && !o.text.contains("has no parameter"), "{target} {name}: {}", o.text);
        let o = r.call("update_elements", &json!({"title": "t", "target": {"refs": [target]}, "set": {name: "1"}}));
        assert!(o.is_error && o.text.contains(why), "{target} {name}: {}", o.text);
    }
    // a misspelt name still gets the list
    for (table, name) in [("mesh", "positionz"), ("solid", "define")] {
        let target = format!("{table}:{}", fx.ids[table]);
        let o = r.call("elem_set", &json!({"title": "t", "ref": target, "name": name, "value": "1"}));
        assert!(o.is_error && o.text.contains("elem_describe lists them"), "{}", o.text);
    }
}

#[test]
fn a_size_number_is_metres_for_every_kind() {
    let fx = fixture();
    let (stair, raft) = (fx.ids["stair"], fx.ids["raft"]);
    let mut r = PureRun::of_editor(&fx.ed, "gaps_units");
    set_by_tool(&mut r, format!("stair:{stair}"), json!({"width": 1.4}));
    assert!((r.core.ed.model.stair(stair).unwrap().width - 1.4).abs() < 1e-9);
    let o = r.call("elem_set", &json!({"title": "t", "ref": format!("raft:{raft}"), "name": "thickness", "value": "0.5"}));
    assert!(!o.is_error, "{}", o.text);
    assert_eq!(r.core.ed.model.raft(raft).unwrap().thickness, 0.5);
}

/// Every length of every kind, as a number in metres and as text in mm: the tool stores what the
/// editor stores.
#[test]
fn every_length_is_stored_as_the_editor_stores_it() {
    use crate::elem::api;
    use ddc_model::{Model, ParamOrigin};
    fn value(m: &Model, table: &str, id: i64, name: &str) -> Option<f64> {
        let rows = api::describe(m, table, id).unwrap();
        rows.into_iter().find(|r| r.name == name)?.value?.parse().ok()
    }
    let fx = fixture();
    let mut kinds: Vec<_> = fx.ids.iter().map(|(t, id)| (*t, *id)).collect();
    kinds.sort_unstable();
    let (mut done, mut wrong) = (vec![], vec![]);
    for (table, id) in kinds {
        let mut tool = PureRun::of_editor(&fx.ed, "lengths_tool");
        let mut hand = PureRun::of_editor(&fx.ed, "lengths_hand");
        let rows = api::describe(&fx.ed.model, table, id).unwrap();
        for row in rows.iter().filter(|r| r.editable && r.origin == ParamOrigin::Native && r.kind == "length") {
            for as_text in [false, true] {
                let Some(now) = value(&hand.core.ed.model, table, id, &row.name) else { continue };
                let v = ((now + 0.01) * 1e6).round() / 1e6;
                let by_hand = api::set(&mut hand.core.ed.model, table, id, &row.name, &v.to_string(), &TypeScope::Auto);
                let mm = (v * 1e6).round() / 1e3;
                let arg = if as_text { json!(format!("{mm} mm")) } else { json!(v) };
                let o = tool.call(
                    "update_elements",
                    &json!({"title": "t", "target": {"refs": [format!("{table}:{id}")]}, "set": {(row.name.as_str()): arg}}),
                );
                let what = format!("{table}.{} text={as_text}", row.name);
                let got = value(&tool.core.ed.model, table, id, &row.name);
                match (by_hand, o.is_error) {
                    (Ok(()), false) => {
                        let want = value(&hand.core.ed.model, table, id, &row.name);
                        match (got, want) {
                            (Some(a), Some(b)) if (a - b).abs() < 1e-6 => done.push(what),
                            _ => wrong.push(format!("{what}: {got:?}, by hand {want:?}")),
                        }
                    }
                    (Err(_), true) => {}
                    (h, _) => wrong.push(format!("{what}: {}, by hand {h:?}", o.text)),
                }
            }
        }
    }
    println!("lengths compared: {}", done.len());
    assert!(wrong.is_empty(), "{wrong:#?}");
    for name in [
        "opening.along", "opening.width", "opening.height", "opening.sill",
        "wall.height", "wall.base_offset", "slab.offset", "stair.width", "raft.thickness",
    ] {
        for as_text in [false, true] {
            let k = format!("{name} text={as_text}");
            assert!(done.contains(&k), "{k} not compared: {done:?}");
        }
    }
}

const LENGTH_FORMS: [&str; 3] = ["number", "mm", "ft"];

/// Every length of every kind, as a number in metres and as text in mm and ft: the tool stores
/// what the editor stores, a number to the last digit.
fn every_length_is_stored(units: crate::units::Units) {
    use crate::elem::api;
    use ddc_model::{Model, ParamOrigin};
    fn value(m: &Model, table: &str, id: i64, name: &str) -> Option<f64> {
        let rows = api::describe(m, table, id).unwrap();
        rows.into_iter().find(|r| r.name == name)?.value?.parse().ok()
    }
    // the property list rounds to 6 digits: the stored row itself is compared too
    fn stored(m: &Model, table: &str, id: i64) -> Vec<(String, f64)> {
        let mut st = m.sql().prepare("SELECT name FROM pragma_table_info(?1)").unwrap();
        let cols: Vec<String> = st.query_map([table], |r| r.get(0)).unwrap().map(|c| c.unwrap()).collect();
        let num = |c: &String| {
            let q = format!("SELECT \"{c}\" FROM \"{table}\" WHERE id=?1 AND typeof(\"{c}\")='real'");
            m.sql().query_row(&q, [id], |r| r.get(0)).ok()
        };
        cols.iter().filter_map(|c| Some((c.clone(), num(c)?))).collect()
    }
    let fx = fixture();
    let mut kinds: Vec<_> = fx.ids.iter().map(|(t, id)| (*t, *id)).collect();
    kinds.sort_unstable();
    let (mut done, mut wrong) = (vec![], vec![]);
    for (table, id) in kinds {
        let mut tool = PureRun::of_editor(&fx.ed, "lengths_tool");
        tool.core_mut().ed.set_units(units);
        let mut hand = PureRun::of_editor(&fx.ed, "lengths_hand");
        let rows = api::describe(&fx.ed.model, table, id).unwrap();
        for row in rows.iter().filter(|r| r.editable && r.origin == ParamOrigin::Native && r.kind == "length") {
            for form in LENGTH_FORMS {
                let Some(now) = value(&hand.core.ed.model, table, id, &row.name) else { continue };
                // 0.4 micrometre past a round value: a rounded number is seen
                let v = ((now + 0.01) * 1e6).round() / 1e6 + 4e-7;
                let by_hand = api::set(&mut hand.core.ed.model, table, id, &row.name, &v.to_string(), &TypeScope::Auto);
                let arg = match form {
                    "number" => json!(v),
                    "mm" => json!(format!("{} mm", v * 1e3)),
                    _ => json!(format!("{} ft", v / crate::units::FOOT)),
                };
                let o = tool.call(
                    "update_elements",
                    &json!({"title": "t", "target": {"refs": [format!("{table}:{id}")]}, "set": {(row.name.as_str()): arg}}),
                );
                let what = format!("{table}.{} {form}", row.name);
                let got = value(&tool.core.ed.model, table, id, &row.name);
                let near = if form == "number" { 1e-8 } else { 1e-6 };
                match (by_hand, o.is_error) {
                    (Ok(()), false) => {
                        let want = value(&hand.core.ed.model, table, id, &row.name);
                        let a = stored(&tool.core.ed.model, table, id);
                        let b = stored(&hand.core.ed.model, table, id);
                        let same = a.len() == b.len()
                            && a.iter().zip(&b).all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < near);
                        match (got, want) {
                            (Some(_), Some(_)) if !same => wrong.push(format!("{what}: stored {a:?}, by hand {b:?}")),
                            (Some(a), Some(b)) if (a - b).abs() < near => done.push(what),
                            _ => wrong.push(format!("{what}: {got:?}, by hand {want:?}")),
                        }
                    }
                    (Err(_), true) => {}
                    (h, _) => wrong.push(format!("{what}: {}, by hand {h:?}", o.text)),
                }
            }
        }
        assert_eq!(tool.core.ed.tool.units, units);
    }
    println!("lengths compared: {} {units:?}", done.len());
    assert!(wrong.is_empty(), "{wrong:#?}");
    for name in [
        "opening.along", "opening.width", "opening.height", "opening.sill",
        "wall.height", "wall.base_offset", "slab.offset", "stair.width", "raft.thickness",
    ] {
        for form in LENGTH_FORMS {
            let k = format!("{name} {form}");
            assert!(done.contains(&k), "{k} not compared: {done:?}");
        }
    }
}

#[test]
fn every_length_is_stored_to_the_last_digit() {
    every_length_is_stored(crate::units::Units::Metric);
}

#[test]
fn every_length_is_stored_in_a_feet_and_inches_project() {
    every_length_is_stored(crate::units::Units::Imperial);
}

#[test]
fn an_opening_position_takes_a_step_as_its_size_does() {
    let fx = fixture();
    let id = fx.ids["opening"];
    let along = |m: &ddc_model::Model| -> f64 {
        m.sql().query_row("SELECT along FROM opening WHERE id=?1", [id], |r| r.get(0)).unwrap()
    };
    let was = along(&fx.ed.model);
    let mut r = PureRun::of_editor(&fx.ed, "along_step");
    set_by_tool(&mut r, format!("opening:{id}"), json!({"along": "+100 mm"}));
    assert!((along(&r.core.ed.model) - was - 0.1).abs() < 1e-9);
    assert_eq!(along(&fx.ed.model), was);
}

#[test]
fn a_length_text_keeps_its_sign_and_refuses_a_lone_comma() {
    let fx = fixture();
    let id = fx.ids["wall"];
    let base = |r: &PureRun| -> f64 {
        r.core.ed.model.sql().query_row("SELECT base_offset FROM wall WHERE id=?1", [id], |r| r.get(0)).unwrap()
    };
    let mut r = PureRun::of_editor(&fx.ed, "length_text");
    for (text, want) in [("-0.5", -0.5), ("-300 mm", -0.3), ("0.25", 0.25)] {
        set_by_tool(&mut r, format!("wall:{id}"), json!({"base_offset": text}));
        assert!((base(&r) - want).abs() < 1e-9, "{text}: {}", base(&r));
    }
    let was = base(&r);
    for text in ["1,5", "-1,5", "1,5 m"] {
        let o = r.call(
            "update_elements",
            &json!({"title": "t", "target": {"refs": [format!("wall:{id}")]}, "set": {"base_offset": text}}),
        );
        assert!(o.is_error && o.text.contains("ambiguous"), "{text}: {}", o.text);
        assert_eq!(base(&r), was, "{text}");
    }
}

#[test]
fn bars_and_a_spiral_stair_are_set_by_both_tools() {
    let mut fx = fixture();
    let (beam, stair) = (fx.ids["beam"], fx.ids["stair"]);
    let m = &mut fx.ed.model;
    let rtype = m.add_rebar_type("T8 gaps", 0.008, "A500", 0.032).unwrap();
    let hooks = (ddc_model::RebarHook::None, ddc_model::RebarHook::None);
    let (pos, shape) = (ddc_model::RebarPos::Bottom, ddc_model::RebarShape::Straight);
    let layout = ddc_model::RebarLayout::Long { pos, count: 2, shape, hooks, leg: 0.0 };
    let spec = ddc_model::RebarSetSpec { host_kind: "beam".into(), host: beam, rtype, layout, mark: None };
    let bars = m.add_rebar_sets(&[spec]).unwrap()[0];
    let mut a = PureRun::of_editor(&fx.ed, "bars_a");
    set_by_tool(&mut a, format!("rebar_set:{bars}"), json!({"pos": "top", "hook_a": 90}));
    set_by_tool(&mut a, format!("stair:{stair}"), json!({"spiral": [1.5, 0.3, 290]}));
    let mut b = PureRun::of_editor(&fx.ed, "bars_b");
    set_one(&mut b, format!("rebar_set:{bars}"), "pos", "top");
    set_one(&mut b, format!("rebar_set:{bars}"), "hook_a", "90");
    set_one(&mut b, format!("stair:{stair}"), "spiral", "[1.5,0.3,290]");
    let m = &mut fx.ed.model;
    for (t, id, n, v) in [("rebar_set", bars, "pos", "top"), ("rebar_set", bars, "hook_a", "90"), ("stair", stair, "spiral", "[1.5,0.3,290]")] {
        crate::elem::api::set(m, t, id, n, v, &TypeScope::Auto).unwrap();
    }
    for r in [&a, &b] {
        let got = &r.core.ed.model;
        assert_eq!(got.rebar_set(bars).unwrap(), m.rebar_set(bars).unwrap());
        assert_eq!(got.stair(stair).unwrap(), m.stair(stair).unwrap());
    }
}

/// A bar leg and the second mesh spacing are lengths like the sizes: a bare text is in project units.
#[test]
fn bar_lengths_read_a_bare_text_in_project_units() {
    use crate::elem::api;
    use ddc_model::{RebarHook as H, RebarLayout as L, RebarSetSpec};
    let mut fx = fixture();
    let (beam, slab, stair) = (fx.ids["beam"], fx.ids["slab"], fx.ids["stair"]);
    let m = &mut fx.ed.model;
    let rtype = m.add_rebar_type("T8 units", 0.008, "A500", 0.032).unwrap();
    let (pos, shape, hooks) = (ddc_model::RebarPos::Bottom, ddc_model::RebarShape::L, (H::None, H::None));
    let long = L::Long { pos, count: 2, shape, hooks, leg: 0.0 };
    let mesh = L::Area { faces: ddc_model::RebarFaces::Both, angle: 0.0, spacing: 0.2, minor_type: rtype, minor_spacing: 0.2 };
    let mk = |kind: &str, host, layout| RebarSetSpec { host_kind: kind.into(), host, rtype, layout, mark: None };
    let ids = m.add_rebar_sets(&[mk("beam", beam, long), mk("slab", slab, mesh)]).unwrap();
    let value = |m: &ddc_model::Model, id, name: &str| -> f64 {
        let rows = api::describe(m, "rebar_set", id).unwrap();
        rows.into_iter().find(|r| r.name == name).unwrap().value.unwrap().parse().unwrap()
    };
    // metres per project unit, as the stair width takes it
    let mut r = PureRun::of_editor(&fx.ed, "bar_lengths");
    set_by_tool(&mut r, format!("stair:{stair}"), json!({"width": "1000"}));
    let unit = r.core.ed.model.stair(stair).unwrap().width / 1000.0;
    for (id, name) in [(ids[0], "leg"), (ids[1], "spacing2")] {
        set_by_tool(&mut r, format!("rebar_set:{id}"), json!({(name): "300"}));
        assert!((value(&r.core.ed.model, id, name) - 300.0 * unit).abs() < 1e-9, "{name} bare text");
        set_by_tool(&mut r, format!("rebar_set:{id}"), json!({(name): "150 mm"}));
        assert!((value(&r.core.ed.model, id, name) - 0.15).abs() < 1e-9, "{name} with a unit");
        set_by_tool(&mut r, format!("rebar_set:{id}"), json!({(name): 0.25}));
        assert!((value(&r.core.ed.model, id, name) - 0.25).abs() < 1e-9, "{name} number is metres");
    }
}

/// Room finishes: the assistant's update_elements writes what the room panel writes.
#[test]
fn room_finishes_are_set_by_the_assistant_as_the_panel_sets_them() {
    let mut fx = fixture();
    let id = fx.ids["room"];
    let mut a = PureRun::of_editor(&fx.ed, "room_fin_a");
    set_by_tool(&mut a, format!("room:{id}"), json!({"floor_finish": "Oak parquet", "ceiling_finish": "Gypsum board"}));
    assert!(crate::room_finish::apply(&mut fx.ed, id, "floor_finish", "Oak parquet"));
    assert!(crate::room_finish::apply(&mut fx.ed, id, "ceiling_finish", "Gypsum board"));
    let get = |m: &ddc_model::Model, f: &str| crate::room_finish::get(m, id, f).unwrap();
    assert_eq!(get(&a.core.ed.model, "floor_finish"), "Oak parquet");
    for (f, _, _) in crate::room_finish::FINISHES {
        assert_eq!(get(&a.core.ed.model, f), get(&fx.ed.model, f), "{f}");
    }
}

/// Every column of every opening row, in id order.
fn opening_rows(m: &ddc_model::Model) -> Vec<String> {
    let mut st = m.sql().prepare("SELECT * FROM opening ORDER BY id").unwrap();
    let n = st.column_count();
    let rows = st.query_map([], |r| Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|")));
    rows.unwrap().map(Result::unwrap).collect()
}

/// The assistant lays copies of a window along its wall as the Distribute tool lays them:
/// the same openings and the same linked rule, at a fixed spacing and at equal spacing.
#[test]
fn the_assistant_distributes_openings_as_the_tool_does() {
    use crate::modify_tools::distribute::DistTool;
    for (args, equal, step, margin) in [
        (json!({"count": 3, "spacing": 2.0}), false, 2.0, 0.6),
        (json!({"count": 4, "margin": 0.5}), true, 1.5, 0.5),
    ] {
        let mut fx = fixture();
        let id = fx.ids["opening"];
        let mut a = PureRun::of_editor(&fx.ed, "distribute");
        let mut call = args.clone();
        call["title"] = json!("Spread");
        call["opening"] = json!(format!("window:{id}"));
        let o = a.call("distribute_openings", &call);
        assert!(!o.is_error, "{}", o.text);
        let mut t = DistTool::new(&fx.ed);
        t.pick(&fx.ed, id);
        (t.n, t.equal, t.step, t.margin) = (args["count"].as_u64().unwrap() as usize, equal, step, margin);
        assert!(matches!(t.commit(&mut fx.ed), crate::modify_tools::distribute::DistOut::Done(_)));
        let (got, want) = (&a.core.ed.model, &fx.ed.model);
        assert!(opening_rows(want).len() > 1, "the tool placed copies");
        assert_eq!(opening_rows(got), opening_rows(want), "{args}");
        let rule = |m: &ddc_model::Model| m.distribution_of(ddc_model::Target::Opening(id)).unwrap();
        assert!(rule(want).is_some());
        assert_eq!(rule(got), rule(want), "{args}");
    }
}

/// An element moves to another level, and a column or a beam takes another top level, through the
/// assistant as through the properties panel.
#[test]
fn an_element_changes_its_level_by_the_assistant_as_by_the_panel() {
    let mut fx = fixture();
    fx.ed.model.add_level("E2", 6.0).unwrap();
    let cases = [
        ("wall", "wall", "level", "E1 top"),
        ("beam", "beam", "level", "E1 top"),
        ("slab", "floor", "level", "E1 top"),
        ("roof", "roof", "level", "E1 top"),
        ("ceiling", "ceiling", "level", "E1 top"),
        ("mep_run", "mep", "level", "E1 top"),
        ("strip_footing", "strip_footing", "level", "E1 top"),
        ("curtain_wall", "curtain", "level", "E1 top"),
        ("col", "column", "top_level", "E2"),
        ("beam", "beam", "top_level", "E2"),
    ];
    let mut a = PureRun::of_editor(&fx.ed, "level_by_tool");
    for (t, cat, name, to) in cases {
        let mut set = serde_json::Map::new();
        set.insert(name.to_string(), json!(to));
        set_by_tool(&mut a, format!("{cat}:{}", fx.ids[t]), J::Object(set));
    }
    for (t, _, name, to) in cases {
        let f = crate::elem::fields::of(t).find(|f| f.name == name).unwrap_or_else(|| panic!("{t}.{name}"));
        crate::geom_props::commit_text(&mut fx.ed, f, fx.ids[t], to.to_string());
    }
    for (t, _, name, to) in cases {
        let f = crate::elem::fields::of(t).find(|f| f.name == name).unwrap();
        let id = fx.ids[t];
        assert_eq!((f.get)(&fx.ed.model, id).unwrap(), to, "the panel moved {t}");
        let rows = |m: &ddc_model::Model| crate::elem::api::describe(m, t, id).unwrap().into_iter().map(|r| (r.name, r.value)).collect::<Vec<_>>();
        assert_eq!(rows(&a.core.ed.model), rows(&fx.ed.model), "{t}.{name}");
    }
}

/// The assistant reshapes an element (wall and beam ends, arc, outline and path vertices,
/// an outline edge) to the very geometry a grip drag gives, and the element comes out the same.
#[test]
fn the_assistant_reshapes_every_kind_as_its_grip_does() {
    use crate::grips::{Kind, Role};
    let cases = [
        (Kind::Wall, "wall", "wall", Role::End(1), "b"),
        (Kind::Wall, "wall", "wall", Role::Bulge, "bulge"),
        (Kind::Beam, "beam", "beam", Role::End(0), "a"),
        (Kind::Brace, "brace", "brace", Role::End(1), "b"),
        (Kind::Slab, "slab", "floor", Role::Vertex(1), "outer"),
        (Kind::Slab, "slab", "floor", Role::Edge(0), "outer"),
        (Kind::Roof, "roof", "roof", Role::Vertex(2), "ring"),
        (Kind::Ceiling, "ceiling", "ceiling", Role::Vertex(0), "outer"),
        (Kind::Railing, "railing", "railing", Role::Vertex(1), "path"),
        (Kind::Mep, "mep_run", "mep", Role::Vertex(1), "points"),
    ];
    for (kind, t, cat, role, name) in cases {
        let mut fx = fixture();
        let id = fx.ids[t];
        if role == Role::Bulge {
            // an arc wall has the bulge grip; a straight one gets it after this
            fx.ed.model.set_wall_bulge(id, 0.3).unwrap();
            fx.ed.reload().unwrap();
        }
        let mut a = PureRun::of_editor(&fx.ed, "reshape");
        let g = crate::grips::grips(&fx.ed.model, kind, id)
            .unwrap()
            .into_iter()
            .find(|g| g.role == role)
            .unwrap_or_else(|| panic!("{t}: no grip {role:?}"));
        let to = g.pos + ddc_geom::v2(0.3, 0.2);
        let op = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| crate::grips::apply(m, &g, to)));
        fx.ed.run_op(op).unwrap_or_else(|e| panic!("{t} {role:?}: {e}"));
        let f = crate::elem::fields::of(t).find(|f| f.name == name).unwrap_or_else(|| panic!("{t}.{name}"));
        let text = (f.get)(&fx.ed.model, id).unwrap();
        let value = serde_json::from_str::<J>(&text).unwrap_or(J::String(text.clone()));
        let mut set = serde_json::Map::new();
        set.insert(name.to_string(), value);
        set_by_tool(&mut a, format!("{cat}:{id}"), J::Object(set));
        let rows = |m: &ddc_model::Model| {
            crate::elem::api::describe(m, t, id).unwrap().into_iter().map(|r| (r.name, r.value)).collect::<Vec<_>>()
        };
        assert_eq!(rows(&a.core.ed.model), rows(&fx.ed.model), "{t} {role:?} -> {name} = {text}");
    }
}

#[test]
fn curtain_panels_of_a_window_edited_wall_go_through_the_window_edit() {
    use ddc_geom::curtain_edit::PanelType;
    // a wall the curtain window has edited once: its panels come from that edit
    let edited = || {
        let mut fx = fixture();
        let id = fx.ids["curtain_wall"];
        let mut p = crate::edit_bind::CurtainPanel::for_curtain(&fx.ed, id).expect("the curtain window opens");
        p.edit.e.set_panel((2, 0), PanelType::Empty).unwrap();
        assert_eq!(p.flush(&mut fx.ed).unwrap(), 1);
        fx.ed.reload().unwrap();
        (fx, id)
    };
    // by hand: the window again, a door at the bottom left and a solid panel above it
    let (mut hand, id) = edited();
    let mut p = crate::edit_bind::CurtainPanel::for_curtain(&hand.ed, id).unwrap();
    p.edit.e.set_panel((0, 0), PanelType::Door).unwrap();
    p.edit.e.set_panel((0, 1), PanelType::Solid).unwrap();
    assert_eq!(p.flush(&mut hand.ed).unwrap(), 1);
    let want = hand.ed.model.curtain_edit(id).unwrap();

    let (fx, _) = edited();
    let mut r = PureRun::of_editor(&fx.ed, "curtain_panels");
    set_one(&mut r, format!("curtain_wall:{id}"), "panels", r#"[[0, 0, "door"], [0, 1, "Solid"]]"#);
    assert_eq!(r.core.ed.model.curtain_edit(id).unwrap(), want, "the same saved edit as the window");
    let kinds: Vec<_> = r.core.ed.model.curtain_layout(id).unwrap().panels.iter().map(|p| p.kind.as_str()).collect();
    assert!(kinds.contains(&"door") && kinds.contains(&"solid"), "the wall shows them: {kinds:?}");

    // a door that does not reach the bottom is refused with the window's reason
    let mut r = PureRun::of_editor(&fx.ed, "curtain_door_up");
    let o = r.call("elem_set", &json!({"title": "t", "ref": format!("curtain_wall:{id}"), "name": "panels", "value": r#"[[0, 1, "door"]]"#}));
    assert!(o.is_error && o.text.contains("bottom"), "{}", o.text);
}

#[test]
fn curtain_grid_edits_by_the_assistant_are_the_ones_the_curtain_window_makes() {
    use crate::curtain_edit::Hit;
    use ddc_geom::curtain::Section;
    // a wall the window has edited once: its first inner line moved off the even step (and so pinned)
    let start = || {
        let mut fx = fixture();
        let id = fx.ids["curtain_wall"];
        let mut p = crate::edit_bind::CurtainPanel::for_curtain(&fx.ed, id).expect("the curtain window opens");
        let u = p.edit.e.u.clone();
        p.edit.e.move_line(true, 1, u[1] + (u[2] - u[1]) * 0.3).unwrap();
        assert_eq!(p.flush(&mut fx.ed).unwrap(), 1);
        fx.ed.reload().unwrap();
        (fx, id)
    };
    // by hand: merge two cells, click a segment away, a round mullion, free the moved line and pin the
    // next, even spacing
    let (mut hand, id) = start();
    let mut p = crate::edit_bind::CurtainPanel::for_curtain(&hand.ed, id).expect("the curtain window opens");
    p.edit.sel = vec![(0, 0), (1, 0)];
    assert_eq!(p.edit.merge_selected().unwrap(), 1);
    p.edit.click(Hit::Seg((false, 1, 2)), false).unwrap();
    p.edit.e.set_mullion((true, 2, 1), Section::Circle { d: 0.1 }).unwrap();
    p.edit.click(Hit::Pin(true, 1), false).unwrap();
    p.edit.click(Hit::Pin(true, 2), false).unwrap();
    p.edit.e.even_out(true);
    assert_eq!(p.flush(&mut hand.ed).unwrap(), 1);
    let want = hand.ed.model.curtain_edit(id).unwrap().expect("the window saved its edit");
    assert!((want.u[1] - (want.u[0] + want.u[2]) / 2.0).abs() < 1e-9, "even spacing moved the line back");

    let (fx, _) = start();
    let mut r = PureRun::of_editor(&fx.ed, "curtain_grid");
    let t = format!("curtain_wall:{id}");
    set_one(&mut r, t.clone(), "merged", "[[[0, 0], [1, 0]]]");
    set_one(&mut r, t.clone(), "segments_removed", r#"[["u", 1, 0], ["v", 1, 2]]"#);
    set_one(&mut r, t.clone(), "mullions", r#"[["u", 2, 1, 0.1]]"#);
    set_one(&mut r, t.clone(), "pinned_lines", r#"[["u", 2]]"#);
    set_one(&mut r, t.clone(), "even_spacing", r#"["u"]"#);
    assert_eq!(r.core.ed.model.curtain_edit(id).unwrap(), Some(want), "the same saved edit as the window");

    // a border segment cannot go, with the window's reason
    let o = r.call("elem_set", &json!({"title": "t", "ref": t, "name": "segments_removed", "value": r#"[["u", 0, 0]]"#}));
    assert!(o.is_error && o.text.contains("border"), "{}", o.text);
}

#[test]
fn curtain_grid_lines_by_the_assistant_are_the_ones_the_line_tool_makes() {
    // by hand: the window's line tool adds a vertical line in the first cell and a horizontal one
    // in the top row, and removes the second inner vertical line by clicking it
    let mut hand = fixture();
    let id = hand.ids["curtain_wall"];
    let mut p = crate::edit_bind::CurtainPanel::for_curtain(&hand.ed, id).expect("the curtain window opens");
    let (u, v) = (p.edit.e.u.clone(), p.edit.e.v.clone());
    assert!(u.len() >= 4 && v.len() >= 3, "{u:?} {v:?}");
    let (su, zv, low) = ((u[0] + u[1]) / 2.0, (v[v.len() - 2] + v[v.len() - 1]) / 2.0, (v[0] + v[1]) / 2.0);
    p.edit.line_click(true, su, low, 1e-3).unwrap();
    p.edit.line_click(false, (u[1] + u[2]) / 2.0, zv, 1e-3).unwrap();
    p.edit.line_click(true, u[2], low, 1e-3).unwrap();
    assert_eq!(p.edit.e.u.len(), u.len(), "one vertical line in, one out");
    assert_eq!(p.edit.e.v.len(), v.len() + 1);
    assert_eq!(p.flush(&mut hand.ed).unwrap(), 1);
    let want = hand.ed.model.curtain_edit(id).unwrap().expect("the window saved its edit");

    let fx = fixture();
    let mut r = PureRun::of_editor(&fx.ed, "curtain_lines");
    let t = format!("curtain_wall:{id}");
    let mut rows: Vec<J> = vec![json!(["u", su])];
    rows.extend(u[1..u.len() - 1].iter().filter(|&&x| x != u[2]).map(|x| json!(["u", x])));
    rows.extend(v[1..v.len() - 1].iter().map(|x| json!(["v", x])));
    rows.push(json!(["v", zv]));
    set_one(&mut r, t.clone(), "grid_lines", &J::Array(rows).to_string());
    assert_eq!(r.core.ed.model.curtain_edit(id).unwrap(), Some(want), "the same saved edit as the line tool");

    // outside the wall and a wrong direction are refused, nothing changes
    for bad in [format!(r#"[["u", {}]]"#, u[u.len() - 1] + 1.0), r#"[["w", 1.0]]"#.to_string()] {
        let o = r.call("elem_set", &json!({"title": "t", "ref": t, "name": "grid_lines", "value": bad}));
        assert!(o.is_error, "{bad}: {}", o.text);
    }
}

/// Notes: the assistant's update_elements writes text, alignment, styles, cloud mark and region
/// edge through the calls of the note's option bar, one undo step each.
#[test]
fn a_note_is_edited_by_the_assistant_as_its_option_bar_edits_it() {
    use ddc_model::{AnnoShape, AnnoView, LineStyle, RegionFill, TextAlign, TextNote, TextStyle};
    let mut fx = fixture();
    let lv = fx.ed.level;
    let m = &mut fx.ed.model;
    let style = TextStyle { id: 0, name: "Big note".into(), height_mm: 5.0, bold: true, underline: false, frame: false };
    let big = m.add_text_style(&style).unwrap();
    let line = LineStyle { id: 0, name: "Dash note".into(), weight_mm: 0.35, dash: vec![2.0, 1.0] };
    let dash = m.add_line_style(&line).unwrap();
    let view = AnnoView::Plan(lv);
    let note = m.add_anno(view, &AnnoShape::Text(TextNote::new((1.0, 1.0), "Old")), None, None).unwrap();
    let ring = vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0)];
    let marked = |mark: &str| AnnoShape::Cloud { ring: ring.clone(), mark: mark.into() };
    let cloud = m.add_anno(view, &marked("A"), None, None).unwrap();
    let fill = RegionFill::Solid { gray: 128 };
    let region_shape = AnnoShape::Region { rings: vec![ring.clone()], fill, boundary: true };
    let region = m.add_anno(view, &region_shape, None, None).unwrap();
    fx.ed.reload().unwrap();
    let mut r = PureRun::of_editor(&fx.ed, "note_props");
    let text = "Fire exit\nkeep clear";
    set_by_tool(&mut r, format!("anno:{note}"), json!({"text": text, "align": "center", "text_style": "big note"}));
    set_by_tool(&mut r, format!("anno:{cloud}"), json!({"mark": "B2", "line_style": "Dash note"}));
    set_one(&mut r, format!("anno:{region}"), "boundary", "no");
    let m = &r.core.ed.model;
    let a = m.anno(note).unwrap();
    let AnnoShape::Text(n) = &a.shape else { panic!("{:?}", a.shape) };
    assert_eq!((n.text.as_str(), n.align, a.text_style), (text, TextAlign::Center, Some(big)));
    let c = m.anno(cloud).unwrap();
    assert_eq!((c.shape, c.line_style), (marked("B2"), Some(dash)));
    assert!(matches!(m.anno(region).unwrap().shape, AnnoShape::Region { boundary: false, .. }));
    // refusals name the way out and change nothing
    for (target, name, value) in
        [(note, "text", " "), (note, "line_style", "Dash note"), (cloud, "text", "x"), (note, "text_style", "Nope")]
    {
        let args = json!({"title": "t", "ref": format!("anno:{target}"), "name": name, "value": value});
        let o = r.call("elem_set", &args);
        assert!(o.is_error, "{name}={value}: {}", o.text);
    }
    let AnnoShape::Text(n) = r.core.ed.model.anno(note).unwrap().shape else { unreachable!() };
    assert_eq!(n.text, text);
    // one undo takes the region edge back, the next the cloud style
    r.core.ed.model.undo().unwrap();
    assert!(matches!(r.core.ed.model.anno(region).unwrap().shape, AnnoShape::Region { boundary: true, .. }));
}

/// A note's text keeps its line break; every other control character is still stripped.
#[test]
fn a_note_text_keeps_only_the_line_break_of_the_controls() {
    use ddc_model::{AnnoShape, AnnoView, TextNote};
    let mut fx = fixture();
    let view = AnnoView::Plan(fx.ed.level);
    let note = fx.ed.model.add_anno(view, &AnnoShape::Text(TextNote::new((1.0, 1.0), "Old")), None, None).unwrap();
    fx.ed.reload().unwrap();
    let mut r = PureRun::of_editor(&fx.ed, "note_ctrl");
    set_by_tool(&mut r, format!("anno:{note}"), json!({"text": "a\r\u{7}b\nc\td\u{202e}e"}));
    let AnnoShape::Text(n) = r.core.ed.model.anno(note).unwrap().shape else { unreachable!() };
    assert_eq!(n.text, "ab\ncde");
}

#[test]
fn the_assistant_gives_a_din277_category_by_the_same_set_as_the_hand() {
    let (ed, room) = crate::editor::area_plan::tests::boxed();
    let mut r = PureRun::of_editor(&ed, "din277");
    let target = format!("room:{room}");
    // the key as a model writes it, lower-cased and spaced
    set_by_tool(&mut r, target.clone(), json!({"DIN 277": "nuf 3"}));
    assert_eq!(r.core.ed.model.area_category(room).unwrap(), Some(ddc_model::Din277::Nuf3));
    let o = r.call("update_elements", &json!({"title": "t", "target": {"refs": [target]}, "set": {"DIN 277": "NUF9"}}));
    assert!(o.is_error && o.text.contains("NUF1") && o.text.contains("VF"), "{}", o.text);
    assert_eq!(r.core.ed.model.area_category(room).unwrap(), Some(ddc_model::Din277::Nuf3));
}

#[test]
fn the_assistant_draws_an_area_boundary_by_the_hands_command() {
    let (mut ed, _) = crate::editor::area_plan::tests::boxed();
    ed.toggle_area_plan().unwrap();
    let mut r = PureRun::of_editor(&ed, "area_boundary");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "room_sep", "items": [{"a": [2, 0], "b": [2, 4]}]}));
    assert!(!o.is_error, "{}", o.text);
    let a = r.core.ed.model.area_rooms(None).unwrap();
    assert_eq!(a.len(), 2, "the line cut the office into two areas");
    assert!(a.iter().all(|x| x.name == "Office" && x.cat == Some(ddc_model::Din277::Nuf2)));
}

fn last_roof(m: &ddc_model::Model) -> i64 {
    m.sql().query_row("SELECT max(id) FROM roof", [], |r| r.get(0)).unwrap()
}

/// The barrel tool's roof (`add_barrel_roof`) and the extrusion over a wall come from
/// create_elements with a vault; the barrel's arc is the roof's arcs field.
#[test]
fn a_barrel_roof_and_an_extruded_roof_are_made_by_create_elements() {
    let fx = fixture();
    let (lv, ring) = (fx.ed.level, json!([[30, 0], [38, 0], [38, 10], [30, 10]]));
    let vault = |profile: J| json!({"a": [30, 0], "b": [38, 0], "profile": profile, "depth": 10});
    let item = |v: J| json!({"ring": ring, "offset": 3.0, "vault": v});
    let mut r = PureRun::of_editor(&fx.ed, "barrel_a");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "roof", "items": [item(vault(json!([[0, 0], [8, 0]])))]}));
    assert!(!o.is_error, "{}", o.text);
    let id = last_roof(&r.core.ed.model);
    set_one(&mut r, format!("roof:{id}"), "arcs", "[-0.5]");
    // one call: the vault carries its arcs
    let mut one = PureRun::of_editor(&fx.ed, "barrel_one");
    let mut v = vault(json!([[0, 0], [8, 0]]));
    v["arcs"] = json!([-0.5]);
    let o = one.call("create_elements", &json!({"title": "t", "cat": "roof", "items": [item(v)]}));
    assert!(!o.is_error, "{}", o.text);
    let id1 = last_roof(&one.core.ed.model);
    let got = &r.core.ed.model;
    assert_eq!(one.core.ed.model.roof(id1).unwrap(), got.roof(id).unwrap());
    assert_eq!(one.core.ed.model.roof_ext(id1).unwrap(), got.roof_ext(id).unwrap());
    let ty = got.roof(id).unwrap().slab_type;
    let mut b = PureRun::of_editor(&fx.ed, "barrel_b");
    let m = &mut b.core.ed.model;
    let want = m.add_barrel_roof(lv, ty, 3.0, (30.0, 0.0), (38.0, 0.0), 2.0, 10.0).unwrap();
    assert_eq!(got.roof(id).unwrap(), m.roof(want).unwrap());
    assert_eq!(got.roof_ext(id).unwrap(), m.roof_ext(want).unwrap());
    let mut r = PureRun::of_editor(&fx.ed, "extrusion");
    let gable = json!([[0, 0], [4, 2.3], [8, 0]]);
    let o = r.call("create_elements", &json!({"title": "t", "cat": "roof", "items": [item(vault(gable))]}));
    assert!(!o.is_error, "{}", o.text);
    let s = r.core.ed.model.roof(last_roof(&r.core.ed.model)).unwrap();
    let ddc_model::RoofKind::Extrusion { profile, depth, .. } = s.kind else { panic!("{:?}", s.kind) };
    assert_eq!((profile.len(), depth), (3, 10.0));
}

/// Numbering (`set_mark`) and the tag tool (`tag_element`) through elem_set and create_elements:
/// the same model as the tools' own calls.
#[test]
fn a_door_number_and_a_tag_are_set_as_the_numbering_and_tag_tools_do() {
    use ddc_model::TagHost;
    let fx = fixture();
    let (lv, op, room) = (fx.ed.level, fx.ids["opening"], fx.ids["room"]);
    let mut r = PureRun::of_editor(&fx.ed, "number_a");
    set_one(&mut r, format!("opening:{op}"), "mark", "W7");
    for (of, leader) in [(format!("opening:{op}"), true), (format!("room:{room}"), false)] {
        let item = json!({"kind": "tag", "of": of, "leader": leader});
        let o = r.call("create_elements", &json!({"title": "t", "cat": "dim", "items": [item]}));
        assert!(!o.is_error, "{}", o.text);
    }
    let mut b = PureRun::of_editor(&fx.ed, "number_b");
    let m = &mut b.core.ed.model;
    m.set_mark(TagHost::Opening(op), "W7").unwrap();
    m.tag_element(lv, TagHost::Opening(op), true).unwrap();
    m.tag_element(lv, TagHost::Room(room), false).unwrap();
    let got = &r.core.ed.model;
    assert_eq!(got.mark(TagHost::Opening(op)).unwrap(), "W7");
    let specs = |m: &ddc_model::Model| m.tags(lv).unwrap().into_iter().map(|t| (t.spec, t.text)).collect::<Vec<_>>();
    assert_eq!(specs(got).len(), 2);
    assert_eq!(specs(got), specs(m));
    let o = r.call("create_elements", &json!({"title": "t", "cat": "dim", "items": [{"kind": "tag", "of": format!("wall:{}", fx.ids["wall"])}]}));
    assert!(!o.is_error, "{}", o.text);
    let o = r.call("create_elements", &json!({"title": "t", "cat": "dim", "items": [{"kind": "tag", "of": format!("slab:{}", fx.ids["slab"])}]}));
    assert!(o.is_error && o.text.contains("cannot be tagged"), "{}", o.text);
}

/// A wall end changed by the assistant says which corner stayed open.
#[test]
fn the_assistant_is_told_of_a_corner_left_open() {
    let mut fx = fixture();
    let id = fx.ids["wall"];
    let w = crate::edit3d::grips::wall_spec(&fx.ed.model, id).unwrap();
    let neighbour = fx
        .ed
        .model
        .add_wall(&ddc_model::WallSpec { a: w.b, b: (w.b.0 + 2.0, w.b.1 - 2.0), ..w.clone() })
        .unwrap();
    fx.ed.model.pin(&[("wall", neighbour)]).unwrap();
    fx.ed.reload().unwrap();
    let mut run = PureRun::of_editor(&fx.ed, "corner");
    let text = set_one(&mut run, format!("wall:{id}"), "b", &format!("[{}, {}]", w.b.0, w.b.1 + 0.5));
    let want = crate::tr("edit_status.corner.pinned", &[("id", neighbour.to_string().as_str())]);
    assert!(text.contains("corners") && text.contains(&want), "{text}");
}

#[test]
fn delete_elements_takes_dimensions_as_the_delete_key_does() {
    use ddc_model::{DimKind, DimRef, DimSpec};
    let mut fx = fixture();
    let (lv, m) = (fx.ed.level, &mut fx.ed.model);
    let mut dim = |y: f64| {
        let refs = vec![DimRef::Point((0.0, y)), DimRef::Point((4.0, y))];
        m.add_dim(&DimSpec { level: lv, kind: DimKind::Linear, refs, dir: (1.0, 0.0), side: 1.0, offset: 1.0, tier: -1, auto: false }).unwrap()
    };
    let (a, b) = (dim(50.0), dim(52.0));
    fx.ed.reload().unwrap();
    let mut r = PureRun::of_editor(&fx.ed, "dim_delete");
    let mut delete = |refs: J| r.call("delete_elements", &json!({"title": "t", "target": {"refs": refs}}));
    let o = delete(json!([format!("dim:{a}"), "wall:1"]));
    assert!(o.is_error && o.text.contains("of their own"), "{}", o.text);
    let o = r.call("delete_elements", &json!({"title": "t", "target": {"refs": [format!("dim:{a}")], "filter": "cat=wall"}}));
    // a target takes one form: the schema refuses two before the command reads them
    assert!(o.is_error && o.text.contains("args.target: matches no allowed form"), "{}", o.text);
    let mut delete = |refs: J| r.call("delete_elements", &json!({"title": "t", "target": {"refs": refs}}));
    let o = delete(json!(["dim:999999"]));
    assert!(o.is_error && o.text.contains("dim:999999"), "{}", o.text);
    let o = delete(json!([format!("tag:{a}")]));
    assert!(o.is_error, "a dimension is no tag: {}", o.text);
    let o = delete(json!([format!("dim:{a}")]));
    assert!(!o.is_error && o.text.contains("\"dimensions_deleted\":1"), "{}", o.text);
    let left: Vec<i64> = r.core.ed.model.dims(lv).unwrap().iter().map(|d| d.id).collect();
    assert!(!left.contains(&a) && left.contains(&b), "{left:?}");
}

#[test]
fn dimensions_and_texts_take_a_style_from_the_tool_as_from_the_panel() {
    use ddc_model::{AnnoShape, AnnoView, DimKind, DimRef, DimSpec, DimStyle, TextNote, TextStyle};
    let mut fx = fixture();
    let (lv, m) = (fx.ed.level, &mut fx.ed.model);
    let had = m.dims(lv).unwrap().len();
    let mut dim = |y: f64| {
        let refs = vec![DimRef::Point((0.0, y)), DimRef::Point((4.0, y))];
        m.add_dim(&DimSpec { level: lv, kind: DimKind::Linear, refs, dir: (1.0, 0.0), side: 1.0, offset: 1.0, tier: -1, auto: false }).unwrap()
    };
    let (a, b) = (dim(50.0), dim(52.0));
    let note = m.add_anno(AnnoView::Plan(lv), &AnnoShape::Text(TextNote::new((1.0, 50.0), "note")), None, None).unwrap();
    let chain = m.add_anno(AnnoView::Plan(lv), &AnnoShape::Dims { pts: vec![(0.0, 54.0), (4.0, 54.0)], at: (0.0, 55.0) }, None, None).unwrap();
    let walls = m.add_dim_style(&DimStyle { name: "Walls".into(), ..Default::default() }, &[], &[]).unwrap();
    m.set_dim_style(None, &[], &[]).unwrap();
    let big = m.add_text_style_to(&TextStyle { name: "Big".into(), height_mm: 6.0, ..Default::default() }, &[note]).unwrap();
    m.set_text_style(None, &[note]).unwrap();
    fx.ed.reload().unwrap();
    let worn = |m: &ddc_model::Model| (m.dim_styles_of(&[a], &[]).unwrap(), m.dim_styles_of(&[b], &[chain]).unwrap(), m.text_styles_of(&[note]).unwrap());
    let set = |v: Option<i64>| std::collections::BTreeSet::from([v]);

    // one dimension by its reference: the other keeps its look
    let mut r = PureRun::of_editor(&fx.ed, "dim_style_one");
    set_by_tool(&mut r, format!("dim:{a}"), json!({"dim_style": "walls"}));
    let got = worn(&r.core.ed.model);
    assert_eq!(got, (set(Some(walls)), set(None), set(None)));
    let bad = |r: &mut PureRun, target: J, set: J, word: &str| {
        let o = r.call("update_elements", &json!({"title": "t", "target": target, "set": set}));
        assert!(o.is_error && o.text.contains(word), "{word}: {}", o.text);
    };
    bad(&mut r, json!({"refs": [format!("dim:{a}")]}), json!({"dim_style": "Walls"}), "already");
    bad(&mut r, json!({"refs": [format!("dim:{a}")]}), json!({"dim_style": "No such"}), "Walls");
    bad(&mut r, json!({"refs": [format!("dim:{a}")]}), json!({"offset": 2}), "dim_style");
    bad(&mut r, json!({"refs": [format!("dim:{a}")]}), json!({"text_style": "Big"}), "text_style");
    bad(&mut r, json!({"refs": ["dim:999999"]}), json!({"dim_style": "Walls"}), "dim:999999");

    // the whole plan, both styles in one call; Apply is one undo step
    let mut r = PureRun::of_editor(&fx.ed, "dim_style_plan");
    set_by_tool(&mut r, format!("level:{lv}"), json!({"dim_style": "Walls", "text_style": big}));
    let steps = fx.ed.undo_len();
    r.apply(&mut fx.ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    assert_eq!(worn(&fx.ed.model), (set(Some(walls)), set(Some(walls)), set(Some(big))));
    assert_eq!((fx.ed.undo_len(), fx.ed.model.dims(lv).unwrap().len()), (steps + 1, had + 2));
    fx.ed.undo();
    assert_eq!(worn(&fx.ed.model), (set(None), set(None), set(None)));
}

#[test]
fn purge_unused_lists_first_and_removes_what_was_named() {
    let fx = fixture();
    let found = fx.ed.model.purge_candidates().unwrap();
    let first = found.iter().find(|i| i.table != "comp_family").expect("the fixture has an unused type");
    let name = format!("{}:{}", first.table, first.id);
    let mut r = PureRun::of_editor(&fx.ed, "purge");
    let o = r.call("list_unused", &json!({}));
    assert!(!o.is_error && o.text.contains(&name), "{}", o.text);
    let o = r.call("purge_unused", &json!({"title": "t", "items": ["wall_type:999999"]}));
    assert!(o.is_error && o.text.contains("list_unused"), "{}", o.text);
    let o = r.call("purge_unused", &json!({"title": "t", "items": [name.clone()]}));
    assert!(!o.is_error && o.text.contains("\"purged\":1"), "{}", o.text);
    let left = r.core.ed.model.purge_candidates().unwrap();
    assert!(!left.iter().any(|i| format!("{}:{}", i.table, i.id) == name), "{left:?}");
}

fn storeys() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    for (name, z) in [("L1", 0.0), ("L2", 3.2), ("L3", 6.0)] {
        ed.model.add_level(name, z).unwrap();
    }
    ed.reload().unwrap();
    ed
}

fn made(r: &mut PureRun, cat: &str, item: J) -> String {
    let o = r.call("create_elements", &json!({"title": "t", "cat": cat, "level": "L1", "items": [item.clone()]}));
    assert!(!o.is_error, "{cat} {item}: {}", o.text);
    o.text
}

#[test]
fn one_word_for_an_outline_serves_floor_ceiling_and_roof() {
    let mut r = PureRun::of_editor(&storeys(), "gaps_outline");
    let ring = json!([[0, 0], [8, 0], [8, 6], [0, 6]]);
    for cat in ["floor", "ceiling", "roof"] {
        for word in ["outline", "outer", "ring", "boundary"] {
            made(&mut r, cat, json!({word: ring}));
        }
    }
    let said = made(&mut r, "roof", json!({"outline": ring}));
    assert!(said.contains("`outline` read as `ring`"), "{said}");
    // an arc is taken under the borrowed word too
    made(&mut r, "floor", json!({"outline": [[0, 0], [8, 0], {"arc": [10, 3]}, [8, 6], [0, 6]]}));
    let o = r.call("create_elements", &json!({"title": "t", "cat": "floor", "items": [{"outline": ring, "outer": ring}]}));
    assert!(o.is_error, "two outlines are not guessed between: {}", o.text);
}
