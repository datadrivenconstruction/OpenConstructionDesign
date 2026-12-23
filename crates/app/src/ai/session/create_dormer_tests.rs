// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` cat host_opening makes a dormer in a roof as the dormer tool does: the same
//! `add_host_opening(host, sketch, dormer)` call on Finish, with the dormer flag set.
use super::*;
use ddc_model::OpeningHost;
use serde_json::json;

const RING: [[f64; 2]; 4] = [[31.0, 1.0], [33.0, 1.0], [33.0, 3.0], [31.0, 3.0]];

fn fixture() -> (Editor, i64) {
    let fx = crate::geom_props::tests::fixture();
    (fx.ed, fx.ids["roof"])
}

/// (host kind, host, dormer, outline) of every opening.
fn openings(ed: &Editor) -> Vec<(String, i64, i64, String)> {
    let q = "SELECT o.host_kind, o.host, o.dormer, s.data FROM host_opening o \
             JOIN sketch s ON s.host_kind = 'host_opening' AND s.host = o.id ORDER BY o.id";
    let mut st = ed.model.sql().prepare(q).unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn by_ai(item: serde_json::Value) -> Vec<(String, i64, i64, String)> {
    let (mut ed, _) = fixture();
    let mut r = PureRun::of_editor(&ed, "acr_dormer");
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "host_opening", "items": [item]}),
    );
    assert!(!o.is_error, "{}", o.text);
    r.apply(
        &mut ed,
        &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000),
    )
    .unwrap();
    openings(&ed)
}

#[test]
fn an_ai_dormer_is_the_opening_the_dormer_tool_makes() {
    let (_, roof) = fixture();
    let plain = by_ai(json!({"roof": format!("roof:{roof}"), "ring": RING}));
    let dormer = by_ai(json!({"roof": format!("roof:{roof}"), "ring": RING, "dormer": true}));
    assert_eq!((plain.len(), dormer.len()), (1, 1));
    assert_eq!((plain[0].2, dormer[0].2), (0, 1), "the dormer flag");
    assert_eq!(
        (&plain[0].0, plain[0].1, &plain[0].3),
        (&dormer[0].0, dormer[0].1, &dormer[0].3),
        "same host and outline"
    );
    let (mut hand, roof) = fixture();
    let sk = crate::ai::elem_create::outline_sketch(
        &RING.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>(),
    );
    hand.model
        .add_host_opening(OpeningHost::Roof(roof), &sk, true)
        .unwrap();
    assert_eq!(openings(&hand), dormer);
}

#[test]
fn a_dormer_in_a_floor_is_refused() {
    let (mut ed, _) = fixture();
    let slab = crate::geom_props::tests::fixture().ids["slab"];
    let mut r = PureRun::of_editor(&ed, "acr_dormer_bad");
    let item = json!({"floor": format!("floor:{slab}"), "ring": [[20.5, 0.5], [22.0, 0.5], [22.0, 2.0]], "dormer": true});
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "host_opening", "items": [item]}),
    );
    assert!(
        o.is_error
            || r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1))
                .is_err(),
        "{}",
        o.text
    );
    assert!(openings(&ed).is_empty());
}
