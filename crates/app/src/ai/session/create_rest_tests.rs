// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` makes detail components, spot marks and analytical axis adjustments with
//! the calls of the manual tools: on the same fixture both give the same rows.
use super::*;
use crate::annot_text::{self, Kind};
use crate::wall_tool::Event;
use ddc_geom::v2;
use ddc_model::{AnalyticalAdj, AnnoView, DetailFit};
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

fn fixture() -> (Editor, std::collections::HashMap<&'static str, i64>) {
    let fx = crate::geom_props::tests::fixture();
    (fx.ed, fx.ids)
}

/// Every plan annotation, without its row id.
fn annos(ed: &Editor) -> Vec<String> {
    let all = ed.model.annos(AnnoView::Plan(ed.level)).unwrap();
    all.into_iter().map(|a| format!("{:?} {:?} {:?}", a.shape, a.text_style, a.line_style)).collect()
}

/// The manual tool, armed and clicked at `pts`.
fn by_tool(kind: Kind, pts: &[(f64, f64)], def: Option<i64>, rot: f64) -> Vec<String> {
    let (mut ed, _) = fixture();
    annot_text::test_opts(def, rot, false);
    annot_text::arm(&mut ed, kind, Lang::En);
    for p in pts {
        ed.handle(Event::Click(v2(p.0, p.1)));
    }
    annot_text::cancel(&mut ed);
    annos(&ed)
}

/// `create_elements` applied on a fresh fixture; undo takes it back.
fn by_ai(cat: &str, item: J) -> (Vec<String>, Editor) {
    let (mut ed, _) = fixture();
    let before = annos(&ed);
    let mut r = PureRun::of_editor(&ed, &format!("acr_{cat}"));
    let o = r.call("create_elements", &json!({"title": "t", "cat": cat, "items": [item]}));
    assert!(!o.is_error, "{}", o.text);
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    let after = annos(&ed);
    ed.undo();
    assert_eq!(annos(&ed), before, "{cat}: undo");
    (after, ed)
}

#[test]
fn ai_spot_marks_match_the_spot_tools() {
    for (kind, word) in [(Kind::SpotElev, "spot_elev"), (Kind::SpotCoord, "spot_coord")] {
        let manual = by_tool(kind, &[(21.0, 17.0), (23.0, 19.0)], None, 0.0);
        assert_eq!(manual.len(), 1, "{word}: {manual:?}");
        let (ai, _) = by_ai("anno", json!({"kind": word, "at": [21, 17], "head": [23, 19]}));
        assert_eq!(ai, manual, "{word}");
    }
}

#[test]
fn ai_detail_components_match_the_detail_tool() {
    let (ed, _) = fixture();
    let defs = ed.model.detail_defs().unwrap();
    let fixed = defs.iter().find(|d| d.fit == DetailFit::Fixed).unwrap();
    let long = defs.iter().find(|d| d.fit != DetailFit::Fixed).unwrap();
    let manual = by_tool(Kind::Detail, &[(21.0, 17.0)], Some(fixed.id), 30.0);
    assert_eq!(manual.len(), 1, "{manual:?}");
    let (ai, _) = by_ai("anno", json!({"kind": "detail", "def": fixed.name, "at": [21, 17], "rotation": 30}));
    assert_eq!(ai, manual, "fixed");
    let manual = by_tool(Kind::Detail, &[(21.0, 17.0), (24.0, 21.0)], Some(long.id), 0.0);
    assert_eq!(manual.len(), 1, "{manual:?}");
    let (ai, _) = by_ai("anno", json!({"kind": "detail", "def": long.id, "at": [21, 17], "to": [24, 21]}));
    assert_eq!(ai, manual, "stretched");
    let mut ed = ed;
    for (item, why) in [
        (json!({"kind": "detail", "def": long.name, "at": [0, 0]}), "give to"),
        (json!({"kind": "detail", "def": "no such part", "at": [0, 0]}), "no detail component"),
    ] {
        refused(&mut ed, "anno", item, why);
    }
}

/// The call is refused, or its apply fails, naming `why`; the model is left as it was.
fn refused(ed: &mut Editor, cat: &str, item: J, why: &str) {
    let mut r = PureRun::of_editor(ed, "acr_bad");
    let o = r.call("create_elements", &json!({"title": "t", "cat": cat, "items": [item]}));
    if o.is_error {
        assert!(o.text.contains(why), "{why}: {}", o.text);
        return;
    }
    let e = r.apply(ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1)).expect_err(why);
    assert!(format!("{e:?}").contains(why), "{why}: {e:?}");
}

#[test]
fn ai_axis_adjustment_matches_the_axis_panel() {
    let adj = AnalyticalAdj {
        start: (0.0, 0.0, 0.1),
        end: (0.05, 0.0, 0.0),
        release_end: ddc_model::AnRelease::parse("pinned"),
        ..AnalyticalAdj::default()
    };
    let (mut manual, ids) = fixture();
    let beam = ids["beam"];
    crate::elem::rebar::commit_axis(&mut manual, "beam", beam, adj);
    let want = manual.model.analytical_adj("beam", beam).unwrap();
    assert_eq!(want, Some(adj));
    let (mut ed, _) = fixture();
    let mut r = PureRun::of_editor(&ed, "acr_axis");
    let item = json!({"member": format!("beam:{beam}"), "start": [0, 0, 0.1], "end": [0.05, 0, 0], "release_end": "pinned"});
    let o = r.call("create_elements", &json!({"title": "t", "cat": "analytical_adj", "items": [item]}));
    assert!(!o.is_error && o.text.contains("analytical_adj:"), "{}", o.text);
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    assert_eq!(ed.model.analytical_adj("beam", beam).unwrap(), want);
    ed.undo();
    assert_eq!(ed.model.analytical_adj("beam", beam).unwrap(), None);
    for (item, why) in [
        (json!({"member": format!("room:{}", ids["room"]), "start": [0, 0, 0.1]}), "no analytical axis"),
        (json!({"member": format!("beam:{beam}")}), "changes nothing"),
        (json!({"member": format!("beam:{beam}"), "release_start": "glued"}), "release"),
    ] {
        refused(&mut ed, "analytical_adj", item, why);
    }
}

/// A beam drawn at a storey's elevation hangs under it, as with the beam tool; one drawn at any
/// other height, sloped or with its own `zjust` lies on its line as it always did.
#[test]
fn ai_beam_at_a_storey_ends_at_its_floor() {
    let mut ed = Editor::new_in_memory().unwrap();
    let l0 = ed.level;
    let z0 = ed.model.level_list().unwrap().iter().find(|l| l.0 == l0).unwrap().2;
    let l1 = ed.model.add_level("Upper", z0 + 3.0).unwrap();
    ed.model.add_member_type("B 300x500", &ddc_model::MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
    ed.reload().unwrap();
    for (k, level, za, zb, just, want) in [
        (0, l0, 3.0, 3.0, None, (2.5, 3.0)),
        (1, l1, 0.0, 0.0, None, (2.5, 3.0)),
        (2, l0, 2.6, 2.6, None, (2.35, 2.85)),
        (3, l0, 3.0, 3.0, Some("center"), (2.75, 3.25)),
        (4, l0, 3.0, 3.0, Some("bottom"), (3.0, 3.5)),
        (5, l0, 2.6, 2.6, Some("top"), (2.1, 2.6)),
    ] {
        let y = 10.0 * k as f64;
        let mut item = json!({"a": [0, y, za], "b": [6, y, zb], "level": level, "type": "B 300x500"});
        if let Some(j) = just {
            item["zjust"] = json!(j);
        }
        let mut r = PureRun::of_editor(&ed, &format!("acr_beam_{k}"));
        let o = r.call("create_elements", &json!({"title": "t", "cat": "beam", "items": [item]}));
        assert!(!o.is_error, "{k}: {}", o.text);
        r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
        let id: i64 = ed.model.sql().query_row("SELECT max(id) FROM beam", [], |r| r.get(0)).unwrap();
        let mesh = ed.model.member_mesh("beam", id).unwrap();
        let (lo, hi) = mesh.positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.z), h.max(p.z)));
        assert!((lo - z0 - want.0).abs() < 1e-6 && (hi - z0 - want.1).abs() < 1e-6, "{k}: {lo}..{hi}, wanted {want:?} over {z0}");
    }
    refused(&mut ed, "beam", json!({"a": [0, 90, 3], "b": [6, 90, 3], "zjust": "upper"}), "bottom, center or top");
}
