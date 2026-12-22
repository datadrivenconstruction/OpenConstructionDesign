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
