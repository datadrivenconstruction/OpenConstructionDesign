// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` cat anno kind leader makes the note the leader tool makes: tip click, optional
//! elbow click, then the text position and the typed text.
use super::*;
use crate::annot_text::{self, Kind};
use crate::wall_tool::Event;
use ddc_geom::v2;
use ddc_model::AnnoView;
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

fn fixture() -> Editor {
    crate::geom_props::tests::fixture().ed
}

fn annos(ed: &Editor) -> Vec<String> {
    let all = ed.model.annos(AnnoView::Plan(ed.level)).unwrap();
    all.into_iter()
        .map(|a| format!("{:?} {:?} {:?}", a.shape, a.text_style, a.line_style))
        .collect()
}

/// The leader tool: clicks at `pts` (tip, [elbow,] text position), then `text` typed.
fn by_tool(pts: &[(f64, f64)], elbow: bool, text: &str) -> Vec<String> {
    let mut ed = fixture();
    annot_text::arm(&mut ed, Kind::Leader, Lang::En);
    annot_text::test_elbow(elbow);
    for p in pts {
        ed.handle(Event::Click(v2(p.0, p.1)));
    }
    annot_text::test_type(&mut ed, text);
    annot_text::cancel(&mut ed);
    annos(&ed)
}

fn by_ai(item: J) -> Vec<String> {
    let mut ed = fixture();
    let before = annos(&ed);
    let mut r = PureRun::of_editor(&ed, "acr_leader");
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "anno", "items": [item]}),
    );
    assert!(!o.is_error, "{}", o.text);
    r.apply(
        &mut ed,
        &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000),
    )
    .unwrap();
    let after = annos(&ed);
    ed.undo();
    assert_eq!(annos(&ed), before, "undo");
    after
}

#[test]
fn an_ai_leader_matches_the_leader_tool() {
    let manual = by_tool(&[(21.0, 17.0), (24.0, 19.0)], false, "Fire door");
    assert_eq!(manual.len(), 1, "{manual:?}");
    let ai = by_ai(json!({"kind": "leader", "to": [21, 17], "at": [24, 19], "text": "Fire door"}));
    assert_eq!(ai, manual, "straight");
    let manual = by_tool(
        &[(21.0, 17.0), (22.0, 19.0), (25.0, 19.0)],
        true,
        "Fire door",
    );
    assert_eq!(manual.len(), 1, "{manual:?}");
    let ai = by_ai(
        json!({"kind": "leader", "to": [21, 17], "elbow": [22, 19], "at": [25, 19], "text": "Fire door"}),
    );
    assert_eq!(ai, manual, "with an elbow");
}

#[test]
fn an_ai_leader_without_a_tip_is_refused_and_changes_nothing() {
    let mut ed = fixture();
    let before = annos(&ed);
    let mut r = PureRun::of_editor(&ed, "acr_leader_bad");
    let item = json!({"kind": "leader", "at": [24, 19], "text": "x"});
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "anno", "items": [item]}),
    );
    assert!(
        o.is_error
            || r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1))
                .is_err(),
        "{}",
        o.text
    );
    assert_eq!(annos(&ed), before);
}
