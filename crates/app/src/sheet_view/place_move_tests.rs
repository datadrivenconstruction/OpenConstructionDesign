// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Placing, moving, deleting and lining up views on sheets with real pointer and key events.
use super::*;
use crate::modify_tools::ann_edit::tests::{room_with_tag, Rig};
use egui::{Event, PointerButton};

fn sheet(ed: &mut Editor, number: &str, paper: &str) -> i64 {
    let mut def = SheetDef::new(number, "Plan");
    def.paper = paper.into();
    ed.model.add_sheet(&def).unwrap()
}

fn plan(ed: &mut Editor, sheet: i64, center: (f64, f64), crop: Option<[f64; 4]>) -> i64 {
    let view = ViewRef::Plan { level: ed.level, cut: DEFAULT_CUT };
    let v = ViewportDef { sheet, view, scale: 50.0, center, crop, title: "P".into() };
    ed.model.add_viewport(&v).unwrap()
}

fn placed(ed: &Editor, sheet: i64) -> Vec<io::Placed> {
    with(|st| composed(st, ed, sheet)).unwrap().placed.clone()
}

/// One frame of the project browser; the texts on screen with where they are.
fn browse(rig: &mut Rig, ed: &mut Editor, icons: &mut ddc_ui::icons::IconCache, events: Vec<Event>, time: f64) -> Vec<(String, Pos2)> {
    fn texts(s: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
        match s {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), s.visual_bounding_rect().center())),
            egui::Shape::Vec(v) => v.iter().for_each(|x| texts(x, out)),
            _ => {}
        }
    }
    let cat = Catalog::new(Lang::En);
    let raw = egui::RawInput { screen_rect: Some(rig.rect), time: Some(time), events, ..Default::default() };
    let full = rig.ctx.run(raw, |c| {
        egui::CentralPanel::default().show(c, |ui| {
            let th = ddc_ui::theme::of(ui.ctx());
            browser(ui, &th, icons, &cat, ed, "");
        });
    });
    let mut out = vec![];
    full.shapes.iter().for_each(|c| texts(&c.shape, &mut out));
    out
}

fn browser_rig() -> (Rig, ddc_ui::icons::IconCache) {
    let mut rig = Rig::new();
    rig.rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(500.0, 1600.0));
    (rig, ddc_ui::icons::IconCache::default())
}

#[test]
fn a_view_double_clicked_in_the_browser_does_not_land_on_the_one_before() {
    let mut ed = Editor::new_in_memory().unwrap();
    room_with_tag(&mut ed);
    let s = sheet(&mut ed, "A-101", "A0");
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, s);
    });
    let label = place_items(&ed, false).into_iter().find(|i| matches!(i.0, Payload::View(..))).unwrap().1;
    let (mut rig, mut icons) = browser_rig();
    let mut time = 1.0;
    for n in 1..=2 {
        time += 2.0;
        let mut seen = vec![];
        for _ in 0..3 {
            time += 0.05;
            seen = browse(&mut rig, &mut ed, &mut icons, vec![], time);
        }
        // the row to place is below the rows of what already stands on the sheet
        let at = seen.iter().filter(|t| t.0 == label).map(|t| t.1).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        let mut events = vec![vec![Event::PointerMoved(at)]];
        for _ in 0..2 {
            events.push(vec![Rig::button(at, true, PointerButton::Primary)]);
            events.push(vec![Rig::button(at, false, PointerButton::Primary)]);
        }
        for e in events {
            time += 0.05;
            browse(&mut rig, &mut ed, &mut icons, e, time);
        }
        assert_eq!(ed.model.viewports(s).unwrap().len(), n);
    }
    let p = placed(&ed, s);
    let (a, b) = (p[0].rect, p[1].rect);
    let apart = a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0] || a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1];
    assert!(apart, "{a:?} {b:?}");
}

#[test]
fn the_browser_writes_the_scale_of_a_feet_project() {
    let mut ed = Editor::new_in_memory().unwrap();
    let s = sheet(&mut ed, "A-101", "A1");
    let view = ViewRef::Plan { level: ed.level, cut: DEFAULT_CUT };
    let v = ViewportDef { sheet: s, view, scale: 48.0, center: (200.0, 200.0), crop: None, title: "P".into() };
    ed.model.add_viewport(&v).unwrap();
    ed.tool.units = Units::Imperial;
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, s);
    });
    let (mut rig, mut icons) = browser_rig();
    let mut seen = vec![];
    for k in 0..3 {
        seen = browse(&mut rig, &mut ed, &mut icons, vec![], 1.0 + 0.05 * f64::from(k));
    }
    let want = io::scale_text(48.0, lu(Units::Imperial));
    assert!(seen.iter().any(|t| t.0 == want), "{want}: {seen:?}");
    assert!(!seen.iter().any(|t| t.0 == "1:48"));
}

#[test]
fn delete_takes_what_is_left_of_a_selection() {
    let mut ed = Editor::new_in_memory().unwrap();
    room_with_tag(&mut ed);
    let s = sheet(&mut ed, "A-101", "A1");
    let (a, b) = (plan(&mut ed, s, (200.0, 300.0), None), plan(&mut ed, s, (550.0, 300.0), None));
    ed.model.delete_viewport(b).unwrap();
    ed.reload().unwrap();
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, s);
        st.sel = vec![PlacedKind::Viewport(a), PlacedKind::Viewport(b)];
    });
    let (t, mut rig) = (crate::ui_kit::light(), Rig::new());
    for _ in 0..3 {
        rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    }
    let over = Event::PointerMoved(rig.rect.center());
    rig.frame(vec![over], |ui| show(ui, &mut ed, &t, false));
    let key = |pressed| Event::Key { key: egui::Key::Delete, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    rig.frame(vec![key(true)], |ui| show(ui, &mut ed, &t, false));
    rig.frame(vec![key(false)], |ui| show(ui, &mut ed, &t, false));
    assert!(ed.model.viewports(s).unwrap().is_empty(), "the view still there was not deleted");
}

#[test]
fn a_dragged_plan_lines_up_with_the_other_plan_by_the_model() {
    let mut ed = Editor::new_in_memory().unwrap();
    room_with_tag(&mut ed);
    let s = sheet(&mut ed, "A-101", "A1");
    let a = plan(&mut ed, s, (250.0, 420.0), Some([-0.5, -0.5, 6.5, 4.5]));
    let b = plan(&mut ed, s, (330.0, 170.0), Some([1.5, -0.5, 5.5, 4.5]));
    ed.reload().unwrap();
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, s);
    });
    let (t, mut rig) = (crate::ui_kit::light(), Rig::new());
    for _ in 0..4 {
        rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    }
    let of = |p: &[io::Placed], v: i64| p.iter().find(|q| q.kind == PlacedKind::Viewport(v)).unwrap().clone();
    let zero = |p: &io::Placed| p.rect[0] + p.rect[2] / 2.0 - p.model_c[0] * 1000.0 / p.scale;
    let was = placed(&ed, s);
    let (pa, pb) = (of(&was, a), of(&was, b));
    let (cen, k) = with(|st| st.cam.map(|c| (c.1, c.2))).expect("the camera is set");
    let c0 = rig.rect.center();
    let mid = [pb.rect[0] + pb.rect[2] / 2.0, pb.rect[1] + pb.rect[3] / 2.0];
    let from = Pos2::new(c0.x + ((mid[0] - cen[0]) as f32) * k, c0.y - ((mid[1] - cen[1]) as f32) * k);
    // three screen pixels off the exact place
    let dx = ((zero(&pa) - zero(&pb)) as f32) * k + 3.0;
    rig.drag(from, from + egui::vec2(dx, 0.0), 4, |ui| show(ui, &mut ed, &t, false));
    let now = placed(&ed, s);
    let off = zero(&of(&now, b)) - zero(&of(&now, a));
    assert!(off.abs() < 1e-6, "the plans are {off} mm apart");
}
#[test]
fn a_view_is_moved_to_another_sheet_from_its_menu_in_one_undo_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    room_with_tag(&mut ed);
    let (a, b) = (sheet(&mut ed, "A-101", "A1"), sheet(&mut ed, "A-102", "A1"));
    let vp = plan(&mut ed, a, (250.0, 300.0), None);
    // the number 1 is taken on the other sheet
    let other = plan(&mut ed, b, (650.0, 450.0), None);
    ed.reload().unwrap();
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, a);
    });
    let (mut rig, mut icons) = browser_rig();
    let mut time = 1.0;
    let mut step = |rig: &mut Rig, ed: &mut Editor, events: Vec<Event>| {
        time += 0.05;
        browse(rig, ed, &mut icons, events, time)
    };
    let mut seen = vec![];
    for _ in 0..3 {
        seen = step(&mut rig, &mut ed, vec![]);
    }
    let row = seen.iter().find(|t| t.0 == "P").expect("the row of the view").1;
    step(&mut rig, &mut ed, vec![Event::PointerMoved(row)]);
    step(&mut rig, &mut ed, vec![Rig::button(row, true, PointerButton::Secondary)]);
    step(&mut rig, &mut ed, vec![Rig::button(row, false, PointerButton::Secondary)]);
    for _ in 0..3 {
        seen = step(&mut rig, &mut ed, vec![]);
    }
    // the last such text is the menu's: the sheet list stands above the menu
    let item = seen.iter().rev().find(|t| t.0 == "A-102  Plan").expect("the other sheet in the menu").1;
    let undo = ed.undo_len();
    step(&mut rig, &mut ed, vec![Event::PointerMoved(item)]);
    step(&mut rig, &mut ed, vec![Rig::button(item, true, PointerButton::Primary)]);
    step(&mut rig, &mut ed, vec![Rig::button(item, false, PointerButton::Primary)]);
    step(&mut rig, &mut ed, vec![]);
    assert_eq!(ed.model.viewport(vp).unwrap().sheet, b);
    assert_eq!(ed.undo_len(), undo + 1);
    assert_eq!(active(), Some(b));
    let numbers: Vec<String> = ed.model.viewport_details(b).unwrap().into_iter().map(|x| x.1).collect();
    assert_eq!(numbers.len(), 2);
    assert_ne!(numbers[0], numbers[1]);
    assert_eq!(ed.model.viewport(other).unwrap().center, (650.0, 450.0));
    ed.undo();
    assert_eq!(ed.model.viewport(vp).unwrap().sheet, a);
    assert_eq!(ed.model.viewport(vp).unwrap().center, (250.0, 300.0));
}

fn apart(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0] || a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1]
}

fn free(ed: &mut Editor, sheet: i64, what: &Payload) {
    with(|st| place_free(st, ed, sheet, what, 0.0)).unwrap();
}

#[test]
fn a_long_schedule_placed_second_takes_its_real_room() {
    let mut ed = Editor::new_in_memory().unwrap();
    let s = sheet(&mut ed, "A-101", "A0");
    for n in 0..50 {
        sheet(&mut ed, &format!("B-{n}"), "A3");
    }
    ed.reload().unwrap();
    with(|st| *st = Sheets::default());
    let list = Payload::Schedule(io::SHEET_LIST.into());
    free(&mut ed, s, &list);
    let undo = ed.undo_len();
    free(&mut ed, s, &list);
    assert_eq!(ed.undo_len(), undo + 1);
    let p = placed(&ed, s);
    assert_eq!(p.len(), 2);
    assert!(apart(p[0].rect, p[1].rect), "{:?} {:?}", p[0].rect, p[1].rect);
}

#[test]
fn a_dependent_view_placed_second_takes_the_room_of_its_region() {
    let mut ed = Editor::new_in_memory().unwrap();
    room_with_tag(&mut ed);
    let s = sheet(&mut ed, "A-101", "A0");
    ed.model.add_dependent_view(ed.level, "West", [-10.0, -10.0, 10.0, 10.0]).unwrap();
    ed.model.set_anno_scale(ddc_model::AnnoView::Plan(ed.level), 50.0).unwrap();
    ed.reload().unwrap();
    with(|st| *st = Sheets::default());
    let item = |dependent: bool| {
        let all = place_items(&ed, false).into_iter();
        all.map(|i| i.0).find(|p| match p {
            Payload::Dependent(..) => dependent,
            Payload::View(..) => !dependent,
            Payload::Schedule(_) => false,
        })
    };
    let (whole, part) = (item(false).unwrap(), item(true).unwrap());
    free(&mut ed, s, &whole);
    free(&mut ed, s, &part);
    let p = placed(&ed, s);
    assert_eq!(p.len(), 2);
    assert!(apart(p[0].rect, p[1].rect), "{:?} {:?}", p[0].rect, p[1].rect);
}

#[test]
fn what_is_moved_to_smaller_paper_stays_on_it_and_off_the_title_block() {
    let mut ed = Editor::new_in_memory().unwrap();
    room_with_tag(&mut ed);
    let (a, b) = (sheet(&mut ed, "A-001", "A0"), sheet(&mut ed, "A-002", "A3"));
    let vp = plan(&mut ed, a, (1000.0, 700.0), Some([0.0, 0.0, 4.0, 4.0]));
    let place = SchedulePlace { sheet: a, schedule: io::SHEET_LIST.into(), pos: (900.0, 400.0) };
    let table = ed.model.add_schedule_place(&place).unwrap();
    ed.reload().unwrap();
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, a);
    });
    let items = [PlacedKind::Viewport(vp), PlacedKind::Schedule(table)];
    let undo = ed.undo_len();
    with(|st| move_to_sheet(st, &mut ed, false, a, &items, b));
    assert_eq!(ed.undo_len(), undo + 1);
    let p = placed(&ed, b);
    assert_eq!(p.len(), 2);
    for q in &p {
        let r = q.rect;
        assert!(r[0] >= 0.0 && r[1] >= 0.0 && r[0] + r[2] <= 420.0 && r[1] + r[3] <= 297.0, "{r:?}");
        assert!(apart(r, [230.0, 0.0, 190.0, 65.0]), "on the title block: {r:?}");
    }
    assert!(apart(p[0].rect, p[1].rect), "{:?} {:?}", p[0].rect, p[1].rect);
}

/// One frame of the canvas; the texts on screen with where they are.
fn frame(rig: &mut Rig, ed: &mut Editor, events: Vec<Event>, time: f64) -> Vec<(String, Pos2)> {
    fn texts(s: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
        match s {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), s.visual_bounding_rect().center())),
            egui::Shape::Vec(v) => v.iter().for_each(|x| texts(x, out)),
            _ => {}
        }
    }
    let t = crate::ui_kit::light();
    let raw = egui::RawInput { screen_rect: Some(rig.rect), time: Some(time), events, ..Default::default() };
    let full = rig.ctx.run(raw, |c| {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(c, |ui| show(ui, ed, &t, false));
    });
    let mut out = vec![];
    full.shapes.iter().for_each(|c| texts(&c.shape, &mut out));
    out
}

#[test]
fn a_dragged_schedule_is_previewed_where_it_lands() {
    let mut ed = Editor::new_in_memory().unwrap();
    let s = sheet(&mut ed, "A-101", "A1");
    ed.reload().unwrap();
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, s);
    });
    let mut rig = Rig::new();
    for k in 0..4 {
        frame(&mut rig, &mut ed, vec![], 1.0 + 0.05 * f64::from(k));
    }
    let from = rig.rect.center();
    let to = from + egui::vec2(40.0, 30.0);
    let name = item_title(&ed, io::SHEET_LIST, false);
    frame(&mut rig, &mut ed, vec![Event::PointerMoved(from)], 2.0);
    frame(&mut rig, &mut ed, vec![Rig::button(from, true, PointerButton::Primary)], 2.05);
    egui::DragAndDrop::set_payload(&rig.ctx, Payload::Schedule(io::SHEET_LIST.into()));
    frame(&mut rig, &mut ed, vec![Event::PointerMoved(to)], 2.1);
    let seen = frame(&mut rig, &mut ed, vec![], 2.15);
    // dropped there: the outline was the table's own box, hung from the same point
    frame(&mut rig, &mut ed, vec![Rig::button(to, false, PointerButton::Primary)], 2.2);
    let pos = ed.model.schedule_places(s).unwrap()[0].1.pos;
    let r = placed(&ed, s)[0].rect;
    let k = with(|st| st.cam.map(|c| c.2)).expect("the camera is set");
    let (dx, dy) = (r[0] + r[2] / 2.0 - pos.0, pos.1 - r[1] - r[3] / 2.0);
    let want = to + egui::vec2(dx as f32 * k, dy as f32 * k);
    assert!(seen.iter().any(|t| t.0 == name && t.1.distance(want) < 4.0), "{name} at {want:?}: {seen:?}");
}

#[test]
fn several_dragged_plans_line_up_by_the_one_grabbed() {
    let mut ed = Editor::new_in_memory().unwrap();
    room_with_tag(&mut ed);
    let s = sheet(&mut ed, "A-101", "A1");
    let a = plan(&mut ed, s, (250.0, 420.0), Some([-0.5, -0.5, 6.5, 4.5]));
    let b = plan(&mut ed, s, (330.0, 170.0), Some([1.5, -0.5, 5.5, 4.5]));
    // selected first, and lined up with nothing
    let c = plan(&mut ed, s, (640.0, 171.3), Some([2.7, 0.3, 4.1, 3.1]));
    ed.reload().unwrap();
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, s);
        st.sel = vec![PlacedKind::Viewport(c), PlacedKind::Viewport(b)];
    });
    let (t, mut rig) = (crate::ui_kit::light(), Rig::new());
    for _ in 0..4 {
        rig.frame(vec![], |ui| show(ui, &mut ed, &t, false));
    }
    let of = |p: &[io::Placed], v: i64| p.iter().find(|q| q.kind == PlacedKind::Viewport(v)).unwrap().clone();
    let zero = |p: &io::Placed| p.rect[0] + p.rect[2] / 2.0 - p.model_c[0] * 1000.0 / p.scale;
    let was = placed(&ed, s);
    let (pa, pb) = (of(&was, a), of(&was, b));
    let (cen, k) = with(|st| st.cam.map(|c| (c.1, c.2))).expect("the camera is set");
    let c0 = rig.rect.center();
    let mid = [pb.rect[0] + pb.rect[2] / 2.0, pb.rect[1] + pb.rect[3] / 2.0];
    let from = Pos2::new(c0.x + ((mid[0] - cen[0]) as f32) * k, c0.y - ((mid[1] - cen[1]) as f32) * k);
    // three screen pixels off the exact place
    let dx = ((zero(&pa) - zero(&pb)) as f32) * k + 3.0;
    rig.drag(from, from + egui::vec2(dx, 0.0), 4, |ui| show(ui, &mut ed, &t, false));
    let now = placed(&ed, s);
    let off = zero(&of(&now, b)) - zero(&of(&now, a));
    assert!(off.abs() < 1e-6, "the plans are {off} mm apart");
}

#[test]
fn a_long_schedule_is_split_over_new_sheets_from_its_bar() {
    let mut ed = Editor::new_in_memory().unwrap();
    let s = sheet(&mut ed, "A-101", "A3");
    // one A3 sheet holds some hundreds of rows in columns side by side
    const OTHERS: usize = 600;
    for n in 0..OTHERS {
        sheet(&mut ed, &format!("B-{n}"), "A3");
    }
    let place = SchedulePlace { sheet: s, schedule: io::SHEET_LIST.into(), pos: (20.0, 280.0) };
    let pid = ed.model.add_schedule_place(&place).unwrap();
    ed.reload().unwrap();
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, s);
        st.sel = vec![PlacedKind::Schedule(pid)];
    });
    let mut rig = Rig::new();
    rig.rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(2400.0, 900.0));
    let mut time = 1.0;
    let mut step = |rig: &mut Rig, ed: &mut Editor, events: Vec<Event>| {
        time += 0.05;
        frame(rig, ed, events, time)
    };
    let mut seen = vec![];
    for _ in 0..5 {
        seen = step(&mut rig, &mut ed, vec![]);
    }
    let at = seen.iter().find(|t| t.0 == "Move to new sheets").expect("the button on the bar").1;
    let undo = ed.undo_len();
    step(&mut rig, &mut ed, vec![Event::PointerMoved(at)]);
    step(&mut rig, &mut ed, vec![Rig::button(at, true, PointerButton::Primary)]);
    step(&mut rig, &mut ed, vec![Rig::button(at, false, PointerButton::Primary)]);
    assert_eq!(ed.undo_len(), undo + 1);
    assert!(ed.model.schedule_places(s).unwrap().is_empty(), "the table left its sheet");
    let all: Vec<i64> = ed.model.sheets().unwrap().into_iter().map(|x| x.0).collect();
    // right after the sheet the table left
    let new: Vec<i64> = all[1..all.len() - OTHERS].to_vec();
    assert!(new.len() >= 2, "{} new sheets", new.len());
    let mut next = 0;
    let mut last = String::new();
    for id in &new {
        for (_, p) in ed.model.schedule_places(*id).unwrap() {
            let (base, rows) = io::page_key(&p.schedule);
            let rows = rows.expect("a part of the table");
            assert_eq!((base, rows.start), (io::SHEET_LIST, next));
            next = rows.end;
            last = p.schedule.clone();
        }
    }
    assert!(last.ends_with("-99999"), "rows added later are not lost: {last}");
    ed.undo();
    assert_eq!(ed.model.schedule_places(s).unwrap().len(), 1);
}

fn place_of(ed: &mut Editor, sheet: i64, key: &str) -> i64 {
    let place = SchedulePlace { sheet, schedule: key.into(), pos: (20.0, 250.0) };
    let id = ed.model.add_schedule_place(&place).unwrap();
    ed.reload().unwrap();
    with(|st| {
        *st = Sheets::default();
        open_sheet(st, sheet);
    });
    id
}

/// Opening types are drawn as cells, not rows: they move to new sheets like any table, which
/// take the paper of the sheet they come from and stand after it.
#[test]
fn opening_types_move_to_upright_sheets_after_their_own() {
    let mut ed = Editor::new_in_memory().unwrap();
    ddc_io::sheets::dset_fixture::build_into(&mut ed.model, 1).unwrap();
    let mut def = SheetDef::new("A-101", "Openings");
    def.landscape = false;
    let a = ed.model.add_sheet(&def).unwrap();
    let last = sheet(&mut ed, "A-900", "A3");
    let pid = place_of(&mut ed, a, io::OPENING_TYPES);
    with(|st| onto_new_sheets(st, &mut ed, false, pid));
    assert!(ed.model.schedule_places(a).unwrap().is_empty(), "the table left its sheet: {:?}", ed.status);
    let all = ed.model.sheets().unwrap();
    assert!(all.len() > 2 && all[0].0 == a && all.last().unwrap().0 == last, "{all:?}");
    for (id, d) in &all[1..all.len() - 1] {
        assert!(!d.landscape && d.paper == "A3");
        assert!(ed.model.schedule_places(*id).unwrap()[0].1.schedule.starts_with(io::OPENING_TYPES));
        assert!(!placed(&ed, *id).is_empty());
    }
}

/// A list of drawings moved to new sheets lists them too and stays on the paper.
#[test]
fn a_split_list_of_drawings_has_room_for_its_new_sheets() {
    let mut ed = Editor::new_in_memory().unwrap();
    let s = sheet(&mut ed, "A-101", "A3");
    for n in 0..60 {
        sheet(&mut ed, &format!("B-{n}"), "A3");
    }
    let pid = place_of(&mut ed, s, io::SHEET_LIST);
    with(|st| onto_new_sheets(st, &mut ed, false, pid));
    let all = ed.model.sheets().unwrap();
    let new: Vec<i64> = all[1..all.len() - 60].iter().map(|x| x.0).collect();
    assert!(!new.is_empty());
    let mut words = String::new();
    for id in &new {
        let c = compose_doc(&ed, *id).unwrap();
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        for (_, m) in c.drawing.marks {
            if let Mark::Text { s, .. } = m {
                words.push_str(&s);
                words.push('\n');
            }
        }
        for p in &c.placed {
            assert!(p.rect[1] >= 0.0 && p.rect[0] + p.rect[2] <= 420.0, "{:?}", p.rect);
        }
    }
    for (_, d) in &all {
        assert!(words.lines().any(|w| w == d.number), "{} is not listed", d.number);
    }
}

/// The box shown while a table is dragged in is the one it is drawn in.
#[test]
fn a_dragged_table_shows_its_real_size() {
    let mut ed = Editor::new_in_memory().unwrap();
    let s = sheet(&mut ed, "A-101", "A1");
    for n in 0..30 {
        sheet(&mut ed, &format!("B-{n}"), "A3");
    }
    ed.reload().unwrap();
    with(|st| *st = Sheets::default());
    let shown = with(|st| table_box(st, &ed, s, io::SHEET_LIST, [60.0, 500.0])).unwrap();
    place(&mut ed, s, &Payload::Schedule(io::SHEET_LIST.into()), (60.0, 500.0), 0.0).unwrap();
    let drawn = placed(&ed, s)[0].rect;
    assert!(shown.iter().zip(drawn).all(|(a, b)| (a - b).abs() < 0.5), "{shown:?} {drawn:?}");
}

/// A revision renamed on one sheet of several: the person is told how many changed.
#[test]
fn renaming_a_shared_revision_says_how_many_sheets() {
    let mut ed = Editor::new_in_memory().unwrap();
    let a = sheet(&mut ed, "A-101", "A3");
    let b = sheet(&mut ed, "A-102", "A3");
    let rev = Revision { mark: "1".into(), date: "01.01.27".into(), description: "Issue".into(), author: "AB".into() };
    ed.model.issue_revision(&[a, b], &rev).unwrap();
    ed.reload().unwrap();
    let mut p = Props::load(&ed, ed.model.sheet(a).unwrap(), Some(a));
    p.revs[0].mark = "A".into();
    props::save_props(&mut ed, false, &p).unwrap();
    assert_eq!(ed.model.revisions(b).unwrap()[0].mark, "A");
    let told = msg(false, "sheets.rev.renamed", &[("n", "2")]);
    assert!(ed.status.as_ref().is_some_and(|s| s.contains(&told)), "{:?}", ed.status);
}

fn said_overlap(ed: &Editor, number: &str) -> bool {
    ed.status == Some(crate::tr("sheets.overlap", &[("number", number)]))
}

/// A list measured high up and placed low is cut into more columns: it covers nothing, or says so.
#[test]
fn a_schedule_placed_under_a_view_is_measured_where_it_lands() {
    for paper in ["A1", "A2", "A3"] {
        let mut ed = Editor::new_in_memory().unwrap();
        let s = sheet(&mut ed, "A-101", paper);
        for n in 0..60 {
            sheet(&mut ed, &format!("B-{n}"), "A3");
        }
        let (w, h) = paper_of(&mut ed, s);
        plan(&mut ed, s, (w / 2.0, h * 0.75), Some([0.0, 0.0, w * 80.0, h * 40.0]));
        ed.reload().unwrap();
        with(|st| *st = Sheets::default());
        free(&mut ed, s, &Payload::Schedule(io::SHEET_LIST.into()));
        let p = placed(&ed, s);
        assert_eq!(p.len(), 2, "{paper}");
        let inside = p.iter().all(|x| {
            x.rect[0] >= 0.0 && x.rect[1] >= 0.0 && x.rect[0] + x.rect[2] <= w && x.rect[1] + x.rect[3] <= h
        });
        assert!((inside && apart(p[0].rect, p[1].rect)) || said_overlap(&ed, "A-101"), "{paper}: {:?} {:?}", p[0].rect, p[1].rect);
    }
}

#[test]
fn a_full_sheet_says_that_the_new_table_overlaps() {
    let mut ed = Editor::new_in_memory().unwrap();
    let s = sheet(&mut ed, "A-101", "A3");
    for n in 0..50 {
        sheet(&mut ed, &format!("B-{n}"), "A3");
    }
    ed.reload().unwrap();
    with(|st| *st = Sheets::default());
    let list = Payload::Schedule(io::SHEET_LIST.into());
    free(&mut ed, s, &list);
    assert!(!said_overlap(&ed, "A-101"), "the first one has the sheet to itself");
    for _ in 0..3 {
        free(&mut ed, s, &list);
    }
    assert_eq!(placed(&ed, s).len(), 4);
    assert!(said_overlap(&ed, "A-101"), "{:?}", ed.status);
}
