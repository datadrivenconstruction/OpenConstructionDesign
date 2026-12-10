// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` cat rebar_set makes the sets the add-rebar form makes: the form's own
//! defaults (3 bars, stirrups at an exact spacing) and each stirrup rule.
use super::*;
use ddc_model::RebarSetSpec;
use serde_json::{json, Value as J};

fn fixture() -> (Editor, i64, i64, String) {
    let fx = crate::geom_props::tests::fixture();
    let ed = fx.ed;
    let t = ed.model.rebar_types().unwrap()[1].clone();
    (ed, fx.ids["beam"], t.id, t.name)
}

fn sets(ed: &Editor, beam: i64) -> Vec<RebarSetSpec> {
    ed.model.rebar_sets_of("beam", Some(beam)).unwrap().into_iter().map(|x| x.1).collect()
}

/// The form's sets for the beam, put in a fresh model.
fn by_form(stirrup: bool, edit: Option<(usize, usize, f64, f64, f64)>) -> Vec<RebarSetSpec> {
    let (mut ed, beam, rtype, _) = fixture();
    let specs = crate::rebar_ui::form_sets(("beam", beam), rtype, stirrup, edit);
    assert_eq!(specs.len(), 1, "{specs:?}");
    ed.model.add_rebar_sets(&specs).unwrap();
    sets(&ed, beam)
}

fn by_ai(extra: J) -> Vec<RebarSetSpec> {
    let (mut ed, beam, _, name) = fixture();
    let before = sets(&ed, beam);
    let mut item = json!({"host": format!("beam:{beam}"), "type": name});
    item.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let mut r = PureRun::of_editor(&ed, "acr_rebar");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "rebar_set", "items": [item]}));
    assert!(!o.is_error, "{}", o.text);
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    let after = sets(&ed, beam);
    ed.undo();
    assert_eq!(sets(&ed, beam), before, "undo");
    after
}

#[test]
fn ai_long_bars_start_as_the_form_does() {
    let manual = by_form(false, None);
    assert_eq!(by_ai(json!({"layout": "long"})), manual);
}

#[test]
fn ai_stirrups_match_the_form_for_every_rule() {
    assert_eq!(by_ai(json!({"layout": "stirrup"})), by_form(true, None), "as the form opens");
    for (edit, extra) in [
        ((0, 8, 200.0, 600.0, 100.0), json!({"rule": "fixed", "count": 8})),
        ((1, 10, 150.0, 600.0, 100.0), json!({"rule": "max_spacing", "spacing": 0.15})),
        ((2, 10, 150.0, 600.0, 100.0), json!({"rule": "spacing", "spacing": 0.15})),
        ((3, 10, 250.0, 500.0, 80.0), json!({"rule": "zones", "spacing": 0.25, "end_zone": 0.5, "end_spacing": 0.08})),
    ] {
        let mut item = json!({"layout": "stirrup"});
        item.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert_eq!(by_ai(item), by_form(true, Some(edit)), "{extra}");
    }
}
