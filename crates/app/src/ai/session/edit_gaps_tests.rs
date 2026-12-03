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
                let near = if form == "number" { 1e-9 } else { 1e-6 };
                match (by_hand, o.is_error) {
                    (Ok(()), false) => {
                        let want = value(&hand.core.ed.model, table, id, &row.name);
                        match (got, want) {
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
fn every_length_is_stored_as_the_editor_stores_it() {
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

/// Throwaway: prints every stored property that the universal tool refuses to set to its own value.
#[test]
fn probe_not_editable() {
    use crate::elem::{api, fields};
    let fx = fixture();
    let mut kinds: Vec<_> = fx.ids.iter().map(|(t, id)| (*t, *id)).collect();
    kinds.sort_unstable();
    let (mut tried, mut refused) = (0, 0);
    for (table, id) in kinds {
        let m = &fx.ed.model;
        let rows = match api::describe(m, table, id) {
            Ok(r) => r,
            Err(e) => {
                println!("PROBE {table} NO LIST {e}");
                continue;
            }
        };
        let mut st = m.sql().prepare("SELECT name FROM pragma_table_info(?1)").unwrap();
        let cols: Vec<String> = st.query_map([table], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        let mut names: std::collections::BTreeMap<String, String> = rows
            .iter()
            .filter(|r| !r.editable)
            .map(|r| (r.name.clone(), r.value.clone().unwrap_or_default()))
            .collect();
        for c in cols.iter().filter(|c| *c != "id") {
            if fields::stands_for(table, c).is_some() || rows.iter().any(|r| r.name == *c && r.editable) {
                continue;
            }
            let q = format!("SELECT CAST({c} AS TEXT) FROM {table} WHERE id=?1");
            let v: Option<String> = m.sql().query_row(&q, [id], |r| r.get(0)).unwrap_or(None);
            names.insert(c.clone(), v.unwrap_or_default());
        }
        println!("PROBE {table} listed {} editable {}", rows.len(), rows.iter().filter(|r| r.editable).count());
        for (n, v) in names {
            tried += 1;
            let mut r = PureRun::of_editor(&fx.ed, "probe");
            let o = r.call("elem_set", &json!({"title": "t", "ref": format!("{table}:{id}"), "name": n, "value": v}));
            if o.is_error {
                refused += 1;
                println!("PROBE {table}.{n} = {v:.40}: {}", o.text.lines().collect::<Vec<_>>().join(" "));
            } else {
                println!("PROBE {table}.{n} accepted");
            }
        }
    }
    panic!("PROBE tried {tried} refused {refused}");
}
