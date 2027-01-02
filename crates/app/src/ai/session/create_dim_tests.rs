// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` cat dim makes the dimensions the dimension tools make: a linear chain,
//! an angular and a radial one, with the tools' own side and offset.
use super::*;
use crate::modify_tools::dims::{DimMode, DimOut, DimTool};
use ddc_geom::v2;
use ddc_model::WallSpec;
use serde_json::{json, Value as J};

/// Walls: 0 and 1 meet at the origin; 2, 3 and 4 stand in a row; 5 is an arc wall.
fn fixture() -> (Editor, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::modify_tools::tests::walls(
        &mut ed,
        &[
            ((0.0, 0.0), (4.0, 0.0)),
            ((0.0, 0.0), (0.0, 4.0)),
            ((20.0, 0.0), (20.0, 4.0)),
            ((23.0, 0.0), (23.0, 4.0)),
            ((27.0, 0.0), (27.0, 4.0)),
        ],
    );
    let lv = ed.level;
    let ty = ed.current_type().expect("type").id;
    let spec = WallSpec { a: (45.0, 0.0), b: (35.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None };
    let arc = ed.model.add_arc_wall(&spec, 1.0).unwrap();
    ed.reload().unwrap();
    let mut ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    ids.push(arc);
    (ed, ids)
}

/// A wall as the assistant names it.
fn wall(id: i64) -> String {
    format!("wall:{id}")
}

fn dims(ed: &Editor) -> Vec<String> {
    ed.model.dims(ed.level).unwrap().into_iter().map(|d| format!("{:?}", d.spec)).collect()
}

fn by_tool(mode: DimMode, clicks: &[(f64, f64)]) -> Vec<String> {
    let (mut ed, _) = fixture();
    let mut t = DimTool::new(mode);
    t.attach = crate::modify_tools::dims::Attach::Axis;
    for c in clicks {
        let out = t.click(&mut ed, v2(c.0, c.1), 0.1);
        assert!(!matches!(out, DimOut::Error(_)), "{c:?}");
    }
    dims(&ed)
}

fn by_ai(items: impl Fn(&[i64]) -> Vec<J>) -> Vec<String> {
    let (mut ed, ids) = fixture();
    let mut r = PureRun::of_editor(&ed, "acr_dim");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "dim", "items": items(&ids)}));
    assert!(!o.is_error, "{}", o.text);
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    let after = dims(&ed);
    ed.undo();
    assert!(dims(&ed).is_empty(), "undo");
    after
}

#[test]
fn an_ai_angular_dimension_matches_the_angular_tool() {
    let manual = by_tool(DimMode::Angular, &[(2.0, 0.0), (0.0, 2.0)]);
    assert_eq!(manual.len(), 1, "{manual:?}");
    let ai = by_ai(|w| vec![json!({"kind": "angular", "refs": [{"wall": wall(w[0])}, {"wall": wall(w[1])}]})]);
    assert_eq!(ai, manual);
}

#[test]
fn an_ai_radial_dimension_matches_the_radial_tool() {
    let manual = by_tool(DimMode::Radial, &[(40.0, 0.0)]);
    assert_eq!(manual.len(), 1, "{manual:?}");
    let ai = by_ai(|w| vec![json!({"kind": "radial", "refs": [{"wall": wall(w[5]), "face": 1}]})]);
    assert_eq!(ai, manual);
}

#[test]
fn ai_linear_dimensions_match_a_chain_of_the_dimension_tool() {
    let manual = by_tool(DimMode::Linear, &[(20.0, 0.3), (23.0, 0.3), (27.0, 0.3), (23.5, -1.0)]);
    assert_eq!(manual.len(), 2, "{manual:?}");
    let ai = by_ai(|w| {
        let end = |i: usize| json!({"wall": wall(w[i]), "end": 0});
        [(2, 3), (3, 4)]
            .iter()
            .map(|&(a, b)| json!({"kind": "linear", "refs": [end(a), end(b)], "dir": [1, 0], "side": -1, "offset": 1.0}))
            .collect()
    });
    assert_eq!(ai, manual);
}

#[test]
fn an_ai_dimension_along_a_slanted_wall_reads_its_length() {
    let mut ed = Editor::new_in_memory().unwrap();
    // 6 m at 30 degrees: the x projection would read 5.196
    let end = (6.0 * 30.0_f64.to_radians().cos(), 3.0);
    crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), end)]);
    let id = ed.walls[0].id;
    let mut r = PureRun::of_editor(&ed, "acr_dim");
    let refs = json!([{"wall": wall(id), "end": "start"}, {"wall": wall(id), "end": "end"}]);
    let o = r.call("add_dims", &json!({"title": "t", "mode": "linear", "refs": refs, "at": [0.0, 4.0]}));
    assert!(!o.is_error, "{}", o.text);
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    let d = ed.model.dims(ed.level).unwrap().remove(0);
    assert!((d.geom.value() - 6.0).abs() < 1e-6, "{}", d.geom.value());
}
