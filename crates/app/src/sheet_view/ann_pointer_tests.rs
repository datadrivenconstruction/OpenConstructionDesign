// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A tag dragged in the active plan viewport of a sheet: real egui frames, the sheet composed
//! again from the model after the edit, undo and the reopened file.
use super::*;
use crate::modify_tools::ann_edit::tests::{head, now, room_with_tag, Rig};
use ddc_model::SheetDef;

#[test]
fn a_tag_dragged_in_the_active_viewport_moves_in_the_model_and_the_sheet_shows_it_again() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, tag) = room_with_tag(&mut ed);
    let sheet = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let lv = ed.level;
    let def = ViewportDef { sheet, view: ViewRef::Plan { level: lv, cut: 1.2 }, scale: 50.0, center: (200.0, 150.0), crop: None, title: "Plan".into() };
    let vp = ed.model.add_viewport(&def).unwrap();
    ed.reload().unwrap();
    with(|st| {
        st.active = Some(sheet);
        st.active_vp = Some(vp);
    });
    let (t, mut rig) = (crate::ui_kit::light(), Rig::new());
    for _ in 0..4 {
        rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    }
    let placed = with(|st| composed_live(st, &ed, sheet, &rig.ctx)).unwrap().expect("the sheet is composed");
    let pl = placed.placed.iter().find(|p| p.kind == PlacedKind::Viewport(vp)).expect("the viewport is placed").clone();
    let (cen, k) = with(|st| st.cam.map(|c| (c.1, c.2))).expect("the camera is set");
    let c0 = rig.rect.center();
    let on_screen = |q: ddc_geom::V2| {
        let s = sheet_at(&pl, &def, q);
        Pos2::new(c0.x + ((s[0] - cen[0]) as f32) * k, c0.y - ((s[1] - cen[1]) as f32) * k)
    };
    let auto = now(&ed, tag);
    let (from, d) = (on_screen(head(&auto)), egui::vec2(70.0, 40.0));
    let steps = ed.undo_len();
    rig.drag(from, from + d, 4, |ui| show(ui, &mut ed, &t, false));
    assert_eq!(ed.undo_len(), steps + 1, "one undo step");
    let g = now(&ed, tag);
    assert!(g.hand && g.spec.leader);
    // a screen pixel is 1/k mm of paper, a paper mm is scale/1000 m of the plan
    let per_px = pl.scale / 1000.0 / f64::from(k);
    let want = head(&auto) + ddc_geom::v2(f64::from(d.x) * per_px, -f64::from(d.y) * per_px);
    assert!((head(&g) - want).len() < 0.02, "{:?} != {:?}", head(&g), want);
    // the sheet is composed again from the model with the tag where it was put
    let back = ddc_model::Model::from_bytes(&ed.model.to_bytes().unwrap()).unwrap();
    assert!(back.tags(lv).unwrap().iter().any(|x| x.id == tag && x.hand));
    ed.undo();
    assert!(!now(&ed, tag).hand);
}

/// A sheet with two viewports of the same plan, the first one active and its tag selected.
fn two_viewports() -> (Editor, i64, i64, [i64; 2], Rig) {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, tag) = room_with_tag(&mut ed);
    let sheet = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let lv = ed.level;
    let vps = [(120.0, 150.0), (300.0, 150.0)].map(|center| {
        let def = ViewportDef { sheet, view: ViewRef::Plan { level: lv, cut: 1.2 }, scale: 50.0, center, crop: None, title: "Plan".into() };
        ed.model.add_viewport(&def).unwrap()
    });
    ed.reload().unwrap();
    ed.selection.clear();
    with(|st| {
        st.active = Some(sheet);
        st.active_vp = Some(vps[0]);
    });
    let (t, mut rig) = (crate::ui_kit::light(), Rig::new());
    for _ in 0..4 {
        rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    }
    with(|st| st.ann.tags.ids = vec![tag]);
    rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    assert_eq!(with(|st| st.ann.tags.ids.clone()), vec![tag], "the selection lasts while its viewport is active");
    (ed, tag, sheet, vps, rig)
}

fn press_delete(rig: &mut Rig, ed: &mut Editor) {
    let t = crate::ui_kit::light();
    let key = |pressed| egui::Event::Key { key: egui::Key::Delete, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    rig.frame(vec![key(true)], |ui| show(ui, ed, &t, false));
    rig.frame(vec![key(false)], |ui| show(ui, ed, &t, false));
}

#[test]
fn delete_after_a_change_of_the_viewport_takes_no_tag_of_the_one_before() {
    let (mut ed, tag, _, vps, mut rig) = two_viewports();
    with(|st| st.active_vp = Some(vps[1]));
    let steps = ed.undo_len();
    press_delete(&mut rig, &mut ed);
    assert_eq!(ed.undo_len(), steps);
    assert!(ed.model.tags(ed.level).unwrap().iter().any(|t| t.id == tag), "the tag is still there");
    assert!(with(|st| !st.ann.has_selection()));
}

#[test]
fn leaving_the_sheet_and_replacing_the_model_let_the_selected_tag_go() {
    let (mut ed, tag, sheet, vps, mut rig) = two_viewports();
    deactivate();
    assert!(with(|st| !st.ann.has_selection()));
    open(sheet);
    with(|st| st.active_vp = Some(vps[0]));
    let steps = ed.undo_len();
    press_delete(&mut rig, &mut ed);
    assert_eq!(ed.undo_len(), steps);
    // another sheet
    with(|st| st.ann.tags.ids = vec![tag]);
    open(sheet + 1000);
    assert!(with(|st| !st.ann.has_selection()));
    // another file
    with(|st| st.ann.tags.ids = vec![tag]);
    ed.replace_model(ddc_model::Model::from_bytes(&ed.model.to_bytes().unwrap()).unwrap()).unwrap();
    assert!(with(|st| !st.ann.has_selection()));
}
