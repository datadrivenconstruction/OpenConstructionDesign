// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Overhang per roof edge: the bar over a selected roof and the assistant's `elem_set` give one
//! side its own overhang, slope per side stays; the roof planes stay and only that eave moves;
//! each change is one undo step.

use crate::e2e_ai_common::*;
use ddc_app::click_edit as ce;
use ddc_app::editor::structx::ROOF_CODE;
use ddc_app::editor::{Editor, Sel};
use ddc_app::elem::api;
use serde_json::json;

fn roofs(ed: &Editor) -> Vec<i64> {
    let mut st = ed.model.sql().prepare("SELECT id FROM roof ORDER BY id").unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

/// Plan extent of the roof top: (min x, min y, max x, max y).
fn extent(ed: &Editor, id: i64) -> [f64; 4] {
    let g = ed.model.roof_geometry(id).unwrap();
    let mut e = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in g.faces.iter().flat_map(|f| f.pts.iter()) {
        e = [e[0].min(p.x), e[1].min(p.y), e[2].max(p.x), e[3].max(p.y)];
    }
    e
}

/// Height of the eave line running along y = `y`.
fn eave_z(ed: &Editor, id: i64, y: f64) -> f64 {
    let g = ed.model.roof_geometry(id).unwrap();
    g.lines
        .iter()
        .find(|l| l.kind == ddc_geom::roof::LineKind::Eave && (l.a.y - y).abs() < 1e-6 && (l.b.y - y).abs() < 1e-6)
        .unwrap_or_else(|| panic!("no eave at y={y}: {:?}", g.lines))
        .a
        .z
}

fn near(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

#[test]
fn one_side_gets_its_own_overhang_from_the_bar_and_from_the_assistant_and_undo_takes_it_back() {
    let mut ed = walls();
    let call = json!({"title": "Roofs", "cat": "roof", "items": [
        {"ring": [[0, 0], [10, 0], [10, 6], [0, 6]], "slope": 30, "overhang": 0.5, "offset": 3},
        {"ring": [[0, 20], [10, 20], [10, 26], [0, 26]], "slope": 30, "overhang": 0.5, "offset": 3}]});
    let (mut s, provider) = run(&mut ed, vec![tool("create_elements", call)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "create_elements: {}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    let ids = roofs(&ed);
    let (a, b) = (ids[ids.len() - 2], ids[ids.len() - 1]);
    let before = extent(&ed, a);
    assert!(near(before, [-0.5, -0.5, 10.5, 6.5]), "{before:?}");

    // the bar reads one overhang per edge: none set, the roof's 0.5 shown
    ed.selection = vec![Sel::Ext(ROOF_CODE, a)];
    let items = ce::items(&ed.selection);
    let (own, roof) = ce::roof_eaves(&ed.model, &items).expect("a footprint roof has eaves in the bar");
    assert_eq!(own, vec![None; 4]);
    assert!((roof - 0.5).abs() < 1e-9);

    // the south side (edge 1, y = 0) overhangs 1.2 m; the others keep 0.5
    let want = vec![Some(1.2), None, None, None];
    let n = ed.undo_len();
    ce::run(&mut ed, vec![ce::eaves_step(a, &want)]).unwrap();
    assert_eq!(ed.undo_len(), n + 1, "one undo step");
    assert_eq!(ce::roof_eaves(&ed.model, &items).unwrap().0, want);
    let after = extent(&ed, a);
    assert!(near(after, [-0.5, -1.2, 10.5, 6.5]), "{after:?}");
    // the planes stay: the longer eave sits lower by the extra run times the slope
    let drop = eave_z(&ed, a, 6.5) - eave_z(&ed, a, -1.2);
    assert!((drop - 0.7 * 30f64.to_radians().tan()).abs() < 1e-6, "{drop}");

    // slope per side is still set on its own and keeps the overhangs
    let gabled = vec![Some(30.0), None, Some(30.0), None];
    let n = ed.undo_len();
    ce::run(&mut ed, vec![ce::edges_step(a, &gabled)]).unwrap();
    assert_eq!(ed.undo_len(), n + 1);
    assert_eq!(ce::roof_eaves(&ed.model, &items).unwrap().0, want, "edge overhangs outlive a slope edit");
    ed.undo();

    // one undo takes the overhang back
    ed.undo();
    assert_eq!(ce::roof_eaves(&ed.model, &items).unwrap().0, vec![None; 4]);
    assert!(near(extent(&ed, a), before));
    ed.redo();
    assert!(near(extent(&ed, a), after));

    // refused: a negative overhang and a list of the wrong length change nothing
    let n = ed.undo_len();
    assert!(ce::run(&mut ed, vec![ce::eaves_step(a, &[Some(-1.0), None, None, None])]).is_err());
    assert!(api::set(&mut ed.model, "roof", a, "overhangs", "[1, null]", &ddc_model::TypeScope::Auto).is_err());
    assert_eq!(ed.undo_len(), n);

    // the assistant writes the same list on the other roof: the same eaves, shifted by 20 m
    let call = tool("elem_set", json!({"title": "Eave", "ref": format!("roof:{b}"), "name": "overhangs", "value": "[1.2, null, null, null]"}));
    let (mut s, provider) = run(&mut ed, vec![call]);
    let r = tool_results(&provider);
    assert!(!r[0].1, "elem_set: {}", r[0].0);
    apply_and_check(&mut s, &mut ed);
    let eb = extent(&ed, b);
    assert!(near([eb[0], eb[1] - 20.0, eb[2], eb[3] - 20.0], after), "{eb:?}");
    // the element API spells an unset edge as "none", like a gable in `slopes`
    assert_eq!(api::own_value(&ed.model, "roof", b, "overhangs").and_then(|v| v.value).as_deref(), Some(r#"[1.2,"none","none","none"]"#));
    assert_eq!(ce::roof_eaves(&ed.model, &[("roof", b)]).unwrap().0, want);
}
