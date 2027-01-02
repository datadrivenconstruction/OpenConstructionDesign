// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;
use crate::views::tests::room_6x4;

fn section() -> crate::SectionSpec {
    crate::SectionSpec {
        kind: crate::ViewKind::Section,
        name: "A".into(),
        a: (3.0, -2.0),
        b: (3.0, 6.0),
        depth: 8.0,
        far_clip: true,
        steps: vec![],
    }
}

fn room() -> (Model, i64, Vec<i64>) {
    let (m, level) = room_6x4(&[("Brick", 0.2)]);
    let walls = {
        let mut st = m.db.prepare("SELECT id FROM wall ORDER BY id").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<Vec<i64>, _>>().unwrap();
        v
    };
    (m, level, walls)
}

fn wall(id: i64) -> (String, i64) {
    ("wall".to_string(), id)
}

#[test]
fn hidden_in_one_view_only_and_undone_in_one_step() {
    let (mut m, level, walls) = room();
    let (plan, three) = (ViewKey::Plan(level), ViewKey::ThreeD);
    assert!(!m.view_paint(plan).unwrap().hidden("wall", walls[0]));
    assert_eq!(m.hide_in_view(plan, &[wall(walls[0])]).unwrap(), 1);
    assert!(m.view_paint(plan).unwrap().hidden("wall", walls[0]));
    assert!(!m.view_paint(plan).unwrap().hidden("wall", walls[1]));
    assert!(!m.view_paint(three).unwrap().hidden("wall", walls[0]));
    m.undo().unwrap();
    assert!(m.view_hidden(plan).unwrap().is_empty());
    assert!(!m.view_paint(plan).unwrap().hidden("wall", walls[0]));
    assert_eq!(m.hide_in_view(plan, &[wall(walls[0])]).unwrap(), 1);
    assert_eq!(m.view_hidden(plan).unwrap(), [wall(walls[0])]);
    assert_eq!(m.show_in_view(plan).unwrap(), 1);
    assert!(!m.view_paint(plan).unwrap().hidden("wall", walls[0]));
    m.undo().unwrap();
    assert!(m.view_paint(plan).unwrap().hidden("wall", walls[0]));
}

#[test]
fn an_edit_of_a_hidden_element_leaves_it_hidden() {
    let (mut m, level, walls) = room();
    let plan = ViewKey::Plan(level);
    m.hide_in_view(plan, &[wall(walls[0])]).unwrap();
    assert!(m.view_paint(plan).unwrap().hidden("wall", walls[0]));
    let window = crate::OpeningSpec { along: 3.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() };
    m.add_opening(walls[0], &window).unwrap();
    assert!(m.view_paint(plan).unwrap().hidden("wall", walls[0]));
}

#[test]
fn rows_go_with_the_element_and_the_view_and_come_back_with_undo() {
    let (mut m, _, walls) = room();
    let id = m.add_view_def(&section()).unwrap();
    let v = ViewKey::Section(id);
    let last = *walls.last().unwrap();
    m.hide_in_view(v, &[wall(walls[0]), wall(last)]).unwrap();
    m.delete_wall(last).unwrap();
    assert_eq!(m.view_hidden(v).unwrap(), [wall(walls[0])]);
    m.undo().unwrap();
    assert_eq!(m.view_hidden(v).unwrap().len(), 2);
    m.delete_view_def(id).unwrap();
    assert!(m.view_hidden(v).unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(m.view_hidden(v).unwrap().len(), 2);
}

#[test]
fn a_hidden_annotation_leaves_its_view_and_its_row_goes_with_it() {
    let (mut m, level, _) = room();
    let (view, key) = (AnnoView::Plan(level), ViewKey::Plan(level));
    let note = crate::AnnoShape::Line { pts: vec![(0.0, 0.0), (1.0, 0.0)], closed: false };
    let id = m.add_anno(view, &note, None, None).unwrap();
    let drawn = |m: &Model| crate::annot_text::view_prims(m, view).unwrap().len();
    assert_eq!(drawn(&m), 1);
    m.hide_in_view(key, &[("anno".to_string(), id)]).unwrap();
    assert_eq!(drawn(&m), 0);
    m.delete_annos(&[id]).unwrap();
    assert!(m.view_hidden(key).unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(m.view_hidden(key).unwrap().len(), 1);
}

#[test]
fn a_hidden_curtain_panel_is_not_in_the_drawing_of_its_elevation() {
    use ddc_geom::curtain::Section;
    let (mut m, level, _) = room();
    // one cell and no mullions: the outline of the panel is the only line that is its own
    let bar = Section::None;
    let cw = m
        .add_curtain_wall(&crate::CurtainSpec {
            level,
            name: "Front".into(),
            a: (0.0, -1.0),
            b: (6.0, -1.0),
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            u: crate::GridLines::Spacing(6.0),
            v: crate::GridLines::Spacing(3.0),
            interior: bar,
            border: bar,
            lines: Default::default(),
            top: vec![],
        })
        .unwrap();
    let mut spec = section();
    (spec.kind, spec.a, spec.b) = (crate::ViewKind::Elevation, (0.0, -4.0), (6.0, -4.0));
    let id = m.add_view_def(&spec).unwrap();
    let drawn = |m: &Model| format!("{:?}", m.draw_view_def(id, &[]).unwrap().prims);
    let whole = drawn(&m);
    m.hide_in_view(ViewKey::Section(id), &[("panel.0".to_string(), cw)]).unwrap();
    assert_ne!(drawn(&m), whole);
    m.undo().unwrap();
    assert_eq!(drawn(&m), whole);
}
