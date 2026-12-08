// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rebar sets and analytical axes changed by the assistant and by hand end the same: the
//! Properties rows, the rebar panel, the axis panel, the bar set form and Delete on the selection.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::{Editor, Sel};
use ddc_app::elem::rebar::{axis_key, commit_axis, edit_set, Edit, Field};
use ddc_app::geom_props;
use ddc_app::scene_ids::{EXT_ANALYTICAL, EXT_REBAR};
use ddc_model::{
    AnRelease, AnalyticalAdj, BeamJoin, BeamSpec, Just, Model, RebarHook, RebarLayout, RebarPath,
    RebarPos, RebarSetSpec, RebarShape,
};
use serde_json::{json, Value as J};

/// Beam, rebar set on it and the row of its axis adjustment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ids {
    beam: i64,
    set: i64,
    adj: i64,
}

fn long_bars(m: &Model, beam: i64, count: usize) -> RebarSetSpec {
    let layout = RebarLayout::Long {
        pos: RebarPos::parse("bottom").unwrap(),
        count,
        shape: RebarShape::parse("00").unwrap(),
        hooks: (RebarHook::None, RebarHook::None),
        leg: 0.0,
    };
    let rtype = m.rebar_types().unwrap()[0].id;
    RebarSetSpec { host_kind: "beam".into(), host: beam, rtype, layout, mark: None }
}

fn fixture() -> (Editor, Ids) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let m = &mut ed.model;
    let mt = m.add_catalog_member_type("R 400x400").unwrap();
    let beam = BeamSpec {
        level,
        member_type: mt,
        a: (5.0, 0.0, 2.75),
        b: (11.0, 0.0, 2.75),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Center,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
    };
    let beam = m.add_beam(&beam).unwrap();
    let spec = long_bars(m, beam, 4);
    let set = m.add_rebar_sets(&[spec]).unwrap()[0];
    let adj = AnalyticalAdj { start: (0.0, 0.0, 0.1), ..Default::default() };
    m.set_analytical_adj("beam", &[beam], adj).unwrap();
    let adj = m.sql().query_row("SELECT max(id) FROM analytical_adj", [], |r| r.get(0)).unwrap();
    ed.reload().unwrap();
    (ed, Ids { beam, set, adj })
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(name: &str, args: impl Fn(Ids) -> J, hand: impl Fn(&mut Editor, Ids)) {
    let (mut ed, ids) = fixture();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args(ids))]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, tids) = fixture();
    assert_eq!(ids, tids);
    let untouched = live_hash(&twin.model);
    hand(&mut twin, tids);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing: {:?}", twin.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
}

fn set_args(r: String, field: &str, v: J) -> J {
    json!({"title": "Set", "target": {"refs": [r]}, "set": {field: v}})
}

#[test]
fn a_rebar_count_set_by_the_ai_matches_the_properties_row() {
    let args = |i: Ids| set_args(format!("rebar_set:{}", i.set), "rebar_count", json!(6));
    same_as_hand("update_elements", args, |ed, i| {
        let row = geom_props::rows().into_iter().find(|r| r.key == "geom.rebar_count").expect("row");
        geom_props::commit(ed, &row, i.set, 6.0);
    });
}

#[test]
fn a_bar_leg_set_by_the_ai_matches_the_rebar_panel() {
    let args = |i: Ids| set_args(format!("rebar_set:{}", i.set), "leg", json!(0.3));
    same_as_hand("update_elements", args, |ed, i| {
        edit_set(&mut ed.model, i.set, Edit::Field(Field::Leg, 0.3)).unwrap();
    });
}

#[test]
fn a_rebar_set_made_by_the_ai_matches_the_bar_set_form() {
    let args = |i: Ids| {
        let (ed, _) = fixture();
        let ty = ed.model.rebar_types().unwrap()[0].name.clone();
        let item = json!({"host": format!("beam:{}", i.beam), "layout": "long", "type": ty, "count": 2, "pos": "bottom"});
        json!({"title": "Bars", "cat": "rebar_set", "items": [item]})
    };
    same_as_hand("create_elements", args, |ed, i| {
        let spec = long_bars(&ed.model, i.beam, 2);
        ed.model.add_rebar_sets(&[spec]).unwrap();
    });
}

#[test]
fn stirrups_made_by_the_ai_take_every_spacing_rule_of_the_bar_set_form() {
    let rules = [
        (json!({"rule": "spacing", "spacing": 0.15}), RebarPath::Spacing(0.15)),
        (
            json!({"rule": "zones", "spacing": 0.2, "end_zone": 0.6, "end_spacing": 0.1}),
            RebarPath::Zones { end: 0.6, end_s: 0.1, mid_s: 0.2 },
        ),
        (json!({"rule": "fixed", "count": 7}), RebarPath::Fixed(7)),
    ];
    for (extra, rule) in rules {
        let args = |i: Ids| {
            let (ed, _) = fixture();
            let ty = ed.model.rebar_types().unwrap()[0].name.clone();
            let mut item = json!({"host": format!("beam:{}", i.beam), "layout": "stirrup", "type": ty});
            for (k, v) in extra.as_object().unwrap() {
                item[k] = v.clone();
            }
            json!({"title": "Stirrups", "cat": "rebar_set", "items": [item]})
        };
        same_as_hand("create_elements", args, |ed, i| {
            let rtype = ed.model.rebar_types().unwrap()[0].id;
            let layout = RebarLayout::Stirrup { rule: rule.clone(), hook: RebarHook::H135 };
            let spec = RebarSetSpec { host_kind: "beam".into(), host: i.beam, rtype, layout, mark: None };
            ed.model.add_rebar_sets(&[spec]).unwrap();
        });
    }
}

#[test]
fn deleting_a_rebar_set_matches_delete_on_the_selection() {
    let args = |i: Ids| json!({"title": "Delete", "target": {"refs": [format!("rebar_set:{}", i.set)]}});
    same_as_hand("delete_elements", args, |ed, i| {
        ed.selection = vec![Sel::Ext(EXT_REBAR, i.set)];
        assert!(ddc_app::elem::delete_selection(ed));
    });
}

#[test]
fn an_axis_release_set_by_the_ai_matches_the_axis_panel() {
    let args = |i: Ids| set_args(format!("analytical_adj:{}", i.adj), "release_end", json!("pinned"));
    same_as_hand("update_elements", args, |ed, i| {
        let adj = AnalyticalAdj {
            start: (0.0, 0.0, 0.1),
            release_end: Some(AnRelease::Pinned),
            ..Default::default()
        };
        commit_axis(ed, "beam", i.beam, adj);
    });
}

#[test]
fn deleting_an_axis_adjustment_matches_delete_on_the_selection() {
    let args = |i: Ids| json!({"title": "Delete", "target": {"refs": [format!("analytical_adj:{}", i.adj)]}});
    same_as_hand("delete_elements", args, |ed, i| {
        let key = axis_key(&ed.model, i.adj).expect("the axis of the row");
        ed.selection = vec![Sel::Ext(EXT_ANALYTICAL, key)];
        assert!(ddc_app::elem::delete_selection(ed));
    });
}
