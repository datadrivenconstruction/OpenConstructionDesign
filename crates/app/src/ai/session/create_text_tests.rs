// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` cat anno kind text makes the note the text tool makes, with its alignment
//! and wrap width options.
use super::*;
use crate::annot_text::{self, Kind};
use crate::wall_tool::Event;
use ddc_geom::v2;
use ddc_model::{AnnoView, TextAlign};
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

fn fixture() -> Editor {
    crate::geom_props::tests::fixture().ed
}

fn annos(ed: &Editor) -> Vec<String> {
    let all = ed.model.annos(AnnoView::Plan(ed.level)).unwrap();
    all.into_iter().map(|a| format!("{:?} {:?} {:?}", a.shape, a.text_style, a.line_style)).collect()
}

/// The text tool with its bar options, one click, the text typed.
fn by_tool(align: TextAlign, wrap_mm: Option<f64>, text: &str) -> Vec<String> {
    let mut ed = fixture();
    annot_text::arm(&mut ed, Kind::Text, Lang::En);
    annot_text::test_text_opts(align, wrap_mm);
    ed.handle(Event::Click(v2(21.0, 17.0)));
    annot_text::test_type(&mut ed, text);
    annot_text::cancel(&mut ed);
    annos(&ed)
}

fn by_ai(item: J) -> Vec<String> {
    let mut ed = fixture();
    let before = annos(&ed);
    let mut r = PureRun::of_editor(&ed, "acr_text");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "anno", "items": [item]}));
    assert!(!o.is_error, "{}", o.text);
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    let after = annos(&ed);
    ed.undo();
    assert_eq!(annos(&ed), before, "undo");
    after
}

#[test]
fn an_ai_note_matches_the_text_tool_with_each_alignment_and_a_wrap_width() {
    for (align, word, wrap) in [
        (TextAlign::Left, "left", None),
        (TextAlign::Center, "center", None),
        (TextAlign::Right, "right", Some(80.0)),
    ] {
        let manual = by_tool(align, wrap, "Check on site\nbefore pour");
        assert_eq!(manual.len(), 1, "{manual:?}");
        let mut item = json!({"kind": "text", "at": [21, 17], "text": "Check on site\nbefore pour", "align": word});
        if let Some(w) = wrap {
            item["wrap_mm"] = json!(w);
        }
        assert_eq!(by_ai(item), manual, "{word} {wrap:?}");
    }
}

#[test]
fn an_unknown_alignment_is_refused_and_changes_nothing() {
    let mut ed = fixture();
    let before = annos(&ed);
    let mut r = PureRun::of_editor(&ed, "acr_text_bad");
    let item = json!({"kind": "text", "at": [21, 17], "text": "x", "align": "middle"});
    let o = r.call("create_elements", &json!({"title": "t", "cat": "anno", "items": [item]}));
    assert!(o.is_error || r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1)).is_err(), "{}", o.text);
    assert_eq!(annos(&ed), before);
}
