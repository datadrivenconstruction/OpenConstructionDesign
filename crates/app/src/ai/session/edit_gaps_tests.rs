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
