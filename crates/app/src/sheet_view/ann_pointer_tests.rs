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

/// The plan placed over the title block, so it is drawn beside its stored centre.
fn plan_over_the_title_block() -> (Editor, i64, i64, i64, ViewportDef, Rig) {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, tag) = room_with_tag(&mut ed);
    let sheet = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let def = ViewportDef { sheet, view: ViewRef::Plan { level: ed.level, cut: 1.2 }, scale: 50.0, center: (330.0, 40.0), crop: None, title: "Plan".into() };
    let vp = ed.model.add_viewport(&def).unwrap();
    ed.reload().unwrap();
    with(|st| {
        st.active = Some(sheet);
        st.active_vp = None;
        st.sel.clear();
    });
    let (t, mut rig) = (crate::ui_kit::light(), Rig::new());
    for _ in 0..4 {
        rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    }
    (ed, tag, sheet, vp, def, rig)
}

/// The rectangle the viewport is drawn at and the centre of it.
fn drawn_rect(ed: &Editor, sheet: i64, vp: i64, rig: &Rig) -> (io::Placed, [f64; 2]) {
    let c = with(|st| composed_live(st, ed, sheet, &rig.ctx)).unwrap().expect("the sheet is composed");
    let p = c.placed.iter().find(|p| p.kind == PlacedKind::Viewport(vp)).expect("the viewport is placed").clone();
    let at = [p.rect[0] + p.rect[2] / 2.0, p.rect[1] + p.rect[3] / 2.0];
    (p, at)
}

#[test]
fn a_tag_is_dragged_where_it_is_drawn_in_a_view_kept_off_the_title_block() {
    let (mut ed, tag, sheet, vp, def, mut rig) = plan_over_the_title_block();
    let t = crate::ui_kit::light();
    with(|st| st.active_vp = Some(vp));
    rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    let (pl, at) = drawn_rect(&ed, sheet, vp, &rig);
    assert!((at[0] - def.center.0).hypot(at[1] - def.center.1) > 5.0, "the view stands where it was put: {at:?}");
    let (cen, k) = with(|st| st.cam.map(|c| (c.1, c.2))).expect("the camera is set");
    let h = head(&now(&ed, tag));
    // 1:50: a metre of the plan is 20 mm of the sheet
    let s = [at[0] + (h.x - pl.model_c[0]) * 20.0, at[1] + (h.y - pl.model_c[1]) * 20.0];
    let c0 = rig.rect.center();
    let from = Pos2::new(c0.x + ((s[0] - cen[0]) as f32) * k, c0.y - ((s[1] - cen[1]) as f32) * k);
    let steps = ed.undo_len();
    rig.drag(from, from + egui::vec2(-50.0, -30.0), 4, |ui| show(ui, &mut ed, &t, false));
    assert_eq!(ed.undo_len(), steps + 1, "the tag was not under the pointer");
    let per_px = 0.05 / f64::from(k);
    let want = h + ddc_geom::v2(-50.0 * per_px, 30.0 * per_px);
    let got = head(&now(&ed, tag));
    assert!((got - want).len() < 0.02, "{got:?} != {want:?}");
}

/// Up and left at once: one of the two was swallowed by the shift off the title block.
#[test]
fn an_arrow_key_moves_a_view_kept_off_the_title_block_by_one_millimetre() {
    let (mut ed, _, sheet, vp, _, mut rig) = plan_over_the_title_block();
    let t = crate::ui_kit::light();
    with(|st| st.sel = vec![PlacedKind::Viewport(vp)]);
    let (_, was) = drawn_rect(&ed, sheet, vp, &rig);
    let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    let over = egui::Event::PointerMoved(rig.rect.center());
    rig.frame(vec![over], |ui| show(ui, &mut ed, &t, false));
    let steps = ed.undo_len();
    rig.frame(vec![key(egui::Key::ArrowUp, true), key(egui::Key::ArrowLeft, true)], |ui| show(ui, &mut ed, &t, false));
    rig.frame(vec![key(egui::Key::ArrowUp, false), key(egui::Key::ArrowLeft, false)], |ui| show(ui, &mut ed, &t, false));
    assert_eq!(ed.undo_len(), steps + 1);
    let (_, at) = drawn_rect(&ed, sheet, vp, &rig);
    assert!((at[0] - was[0] + 1.0).abs() < 1e-6 && (at[1] - was[1] - 1.0).abs() < 1e-6, "{was:?} -> {at:?}");
    ed.undo();
    let (_, back) = drawn_rect(&ed, sheet, vp, &rig);
    assert!((back[0] - was[0]).abs() < 1e-6 && (back[1] - was[1]).abs() < 1e-6);
}

/// Undo or an edit made elsewhere shows in the title field of the view that stays selected.
#[test]
fn the_view_title_field_lets_the_old_text_go() {
    let (mut ed, _, _, vp, _, mut rig) = plan_over_the_title_block();
    rig.rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1900.0, 900.0));
    with(|st| {
        st.sel = vec![PlacedKind::Viewport(vp)];
        st.title_buf = Some((vp, "Before undo".into()));
    });
    let t = crate::ui_kit::light();
    for _ in 0..3 {
        rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    }
    assert_eq!(with(|st| st.title_buf.clone()), None);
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

/// F6 to the sheet: Delete takes the selected viewport with the pointer elsewhere, but not while
/// a text field has the keys.
#[test]
fn delete_after_f6_works_on_the_sheet_and_not_from_a_text_field() {
    use crate::shell::pane_focus;
    let (mut ed, _, _, vps, mut rig) = two_viewports();
    with(|st| {
        st.active_vp = None;
        st.sel = vec![PlacedKind::Viewport(vps[0])];
    });
    let t = crate::ui_kit::light();
    pane_focus::request(false);
    pane_focus::apply(&rig.ctx, [false, true, false, false], false);
    rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    assert!(pane_focus::on_canvas(&rig.ctx), "F6 did not reach the sheet");
    let steps = ed.undo_len();
    let mut text = String::from("12");
    let id = egui::Id::new("a field");
    let del = egui::Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    for events in [vec![], vec![del]] {
        rig.frame(events, |ui| {
            ui.add(egui::TextEdit::singleline(&mut text).id(id)).request_focus();
            show(ui, &mut ed, &t, false);
        });
    }
    assert_eq!(ed.undo_len(), steps, "Delete typed in the field reached the sheet");
    rig.ctx.memory_mut(|m| m.surrender_focus(id));
    // the field shifted the ids of the canvas: F6 goes to the canvas of the frame before it
    rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    pane_focus::request(false);
    pane_focus::apply(&rig.ctx, [false, true, false, false], false);
    rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    press_delete(&mut rig, &mut ed);
    assert_eq!(ed.undo_len(), steps + 1, "Delete after F6 did nothing");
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
