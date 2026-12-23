// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` cat anno kind region makes the region the region tool makes, with the tool's
//! own defaults: hatch at 45 degrees, 2 mm step, boundary on.
use super::*;
use crate::annot_text::{self, Kind};
use crate::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_model::AnnoView;
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

const RING: [(f64, f64); 4] = [(21.0, 17.0), (25.0, 17.0), (25.0, 20.0), (21.0, 20.0)];

fn fixture() -> Editor {
    crate::geom_props::tests::fixture().ed
}

fn annos(ed: &Editor) -> Vec<String> {
    let all = ed.model.annos(AnnoView::Plan(ed.level)).unwrap();
    all.into_iter()
        .map(|a| format!("{:?} {:?} {:?}", a.shape, a.text_style, a.line_style))
        .collect()
}

/// The region tool: its fill options (`None`: as it starts), the ring clicked, Enter.
fn by_tool(opts: Option<(u8, f64, f64, bool)>) -> Vec<String> {
    let mut ed = fixture();
    annot_text::arm(&mut ed, Kind::Region, Lang::En);
    if let Some((fill, deg, step, cross)) = opts {
        annot_text::test_region_opts(fill, deg, step, cross);
    }
    for p in RING {
        ed.handle(Event::Click(v2(p.0, p.1)));
    }
    ed.handle(Event::Key(Key::Enter));
    annot_text::cancel(&mut ed);
    annos(&ed)
}

fn by_ai(extra: J) -> Vec<String> {
    let mut ed = fixture();
    let before = annos(&ed);
    let mut item = json!({"kind": "region", "ring": RING.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>()});
    item.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let mut r = PureRun::of_editor(&ed, "acr_region");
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
fn an_ai_region_without_options_matches_the_region_tool_as_it_starts() {
    let manual = by_tool(None);
    assert_eq!(manual.len(), 1, "{manual:?}");
    assert_eq!(by_ai(json!({})), manual);
}

#[test]
fn an_ai_region_with_each_fill_matches_the_region_tool() {
    for (opts, extra) in [
        (
            (2, 30.0, 3.0, true),
            json!({"fill": "hatch", "deg": 30, "step_mm": 3, "cross": true}),
        ),
        ((1, 45.0, 2.0, false), json!({"fill": "mask"})),
        ((0, 45.0, 2.0, false), json!({"fill": "solid"})),
    ] {
        let manual = by_tool(Some(opts));
        assert_eq!(manual.len(), 1, "{manual:?}");
        assert_eq!(by_ai(extra.clone()), manual, "{extra}");
    }
}
