// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The slope arrow of an existing slab: dragging its head in plan and the assistant's `elem_set`
//! of the slab's `slope` store the same slab, one operation each.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::grips::{self, Kind};
use ddc_geom::v2;
use ddc_model::{LayerSpec, SlabSlope, SlabSpec};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

/// A 6x4 slab rising 2 percent along +x from the origin; `sloped` false leaves it flat.
fn fixture(sloped: bool) -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let st = ed.model.add_slab_type("Deck", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let id = ed.model.add_slab(&SlabSpec { level, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    if sloped {
        ed.model.set_slab_slope(id, Some(SlabSlope { p0: v2(0.0, 0.0), gx: 0.02, gy: 0.0 })).unwrap();
    }
    ed.reload().unwrap();
    (ed, id)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL).into_iter().filter(|t| t.0.starts_with("slab")).map(|t| (t.0, t.1)).collect()
}

/// Plan length of the arrow, m.
const ARROW: f64 = 1.5;

/// The arrow head grip (found by its name, so the test builds where the grip is missing).
fn head(ed: &Editor, id: i64) -> Option<grips::Grip> {
    grips::grips(&ed.model, Kind::Slab, id).unwrap().into_iter().find(|g| format!("{:?}", g.role) == "SlopeHead")
}

#[test]
fn an_arrow_turned_by_its_grip_and_a_slope_set_by_the_assistant_are_the_same() {
    for (to, value) in [((0.0, 3.0), "[0, 0, 0, 0.02]"), ((-2.0, 0.0), "[0, 0, -0.02, 0]")] {
        let (mut a, id) = fixture(true);
        let g = head(&a, id).expect("a sloped slab shows its arrow head");
        assert!((g.pos - v2(ARROW, 0.0)).len() < 1e-9, "the head sits along the rise: {:?}", g.pos);
        let (start, ops) = (stored(&a), journal_len(&a.model));
        grips::apply(&mut a.model, &g, v2(to.0, to.1)).unwrap();
        assert_eq!(journal_len(&a.model), ops + 1, "{value}: one operation");
        let done = stored(&a);
        assert_ne!(done, start, "{value}: the grip changed nothing");
        let p = a.model.slab_slope(id).unwrap().unwrap();
        assert!((p.gx.hypot(p.gy) - 0.02).abs() < 1e-12, "{value}: the rise per m stays");
        assert_eq!(p.p0, v2(0.0, 0.0), "{value}: the tail stays");
        a.model.undo().unwrap();
        assert_eq!(stored(&a), start, "{value}: undo takes it back");

        let (mut b, id) = fixture(true);
        let (mut s, provider) = run(
            &mut b,
            vec![tool("elem_set", json!({"title": "Slope", "ref": format!("floor:{id}"), "name": "slope", "value": value}))],
        );
        let results = tool_results(&provider);
        assert_eq!(results.len(), 1);
        assert!(!results[0].1, "{value}: {}", results[0].0);
        apply_and_check(&mut s, &mut b);
        assert_eq!(stored(&b), done, "{value}: the assistant stores what the grip stores");
    }
}

#[test]
fn a_flat_slab_has_no_arrow_and_a_head_on_its_tail_is_refused() {
    let (ed, id) = fixture(false);
    assert!(head(&ed, id).is_none(), "a flat slab has no arrow");
    let (mut ed, id) = fixture(true);
    let g = head(&ed, id).unwrap();
    let (start, ops) = (stored(&ed), journal_len(&ed.model));
    assert!(grips::apply(&mut ed.model, &g, v2(0.0, 0.0)).is_err(), "no direction left");
    assert_eq!((stored(&ed), journal_len(&ed.model)), (start, ops), "a refusal changes nothing");
}
