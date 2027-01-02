// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pinned rows with real clicks: the button, the menu, closed sections, editing, Tab, languages.
use super::super::{find, heading, key_log_id, kv, kv_opt, probed, props, section_id, section_keyed, KeyRow, NumKind};
use super::*;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};

const SIZE: &str = "props.wall.props.instance";
const OTHER: &str = "props.wall.props.type_head";

struct Panel {
    ctx: egui::Context,
    pins: Vec<String>,
    height: Option<f64>,
    width: f32,
    rtl: bool,
    texts: Vec<(String, Rect)>,
    /// Rows named Height are in the second section too.
    twice: bool,
    /// Two more fields in the second section and a button below the rows.
    tail: bool,
    t: f64,
}

fn texts(s: &egui::Shape, out: &mut Vec<(String, Rect)>) {
    match s {
        egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.visual_bounding_rect())),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

impl Panel {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut p = Panel { ctx, pins: vec![], height: Some(5.0), width: 340.0, rtl: false, texts: vec![], twice: false, tail: false, t: 0.0 };
        p.idle();
        p
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.1;
        let modifiers = events.iter().find_map(|e| if let Event::Key { modifiers, .. } = e { Some(*modifiers) } else { None });
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(self.width, 600.0))),
            time: Some(self.t),
            modifiers: modifiers.unwrap_or_default(),
            events,
            ..Default::default()
        };
        let cat = ddc_ui::Catalog::new(ddc_ui::i18n::Lang::En);
        let ctx = self.ctx.clone();
        let out = ctx.run(input, |ctx| {
            ctx.data_mut(|d| d.remove::<Vec<KeyRow>>(key_log_id()));
            let frame = egui::Frame::new().inner_margin(egui::Margin::same(space::MD as i8));
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                let side = if self.rtl { egui::Align::Max } else { egui::Align::Min };
                ui.with_layout(egui::Layout::top_down(side), |ui| self.rows(ui, &cat));
            });
        });
        self.texts.clear();
        out.shapes.iter().for_each(|s| texts(&s.shape, &mut self.texts));
    }

    fn rows(&mut self, ui: &mut egui::Ui, cat: &ddc_ui::Catalog) {
        find::want_slot(ui.ctx(), false);
        let pins = self.pins.clone();
        let (height, twice, tail) = (&mut self.height, self.twice, self.tail);
        let new = pinning(ui, &pins, |ui| {
            find::finding(ui, |ui| {
                find::slot(ui, cat);
                let t = |k: &str| crate::tr(k, &[]);
                if let Some(mut s) = section_keyed(ui, SIZE, &t("props.instance"), None) {
                    props(s.ui(), "size", |ui| {
                        kv(ui, &t("props.length"), "4 m");
                        let hint = if height.is_none() { "varies" } else { "" };
                        let id = Id::new("pins.height");
                        if let Some(v) = kv_opt(ui, id, &t("props.height"), *height, NumKind::COUNT, 0.0, 99.0, "", "", hint) {
                            *height = Some(v);
                        }
                    });
                }
                if let Some(mut s) = section_keyed(ui, OTHER, &t("props.type_head"), None) {
                    props(s.ui(), "type", |ui| {
                        own_name("Fire | class");
                        kv(ui, "Fire | class (type)", "R 60");
                        if twice {
                            kv(ui, &t("props.height"), "other");
                        }
                        for k in ["Upper", "Lower"].into_iter().filter(|_| tail) {
                            kv_opt(ui, Id::new(k), k, Some(1.0), NumKind::COUNT, 0.0, 99.0, "", "", "");
                        }
                    });
                }
            });
        });
        if tail {
            let r = ui.button("After");
            ui.data_mut(|d| d.insert_temp(Id::new("pins.after"), r.id));
        }
        if let Some(new) = new {
            self.pins = new;
        }
    }

    fn idle(&mut self) {
        for _ in 0..5 {
            self.frame(vec![]);
        }
    }

    /// Where the name `k` is drawn, once for each time.
    fn names(&self, k: &str) -> Vec<Rect> {
        let log: Vec<KeyRow> = self.ctx.data(|d| d.get_temp(key_log_id())).unwrap_or_default();
        log.iter().filter(|r| r.0 == k && r.1.is_positive()).map(|r| r.1).collect()
    }

    fn shown(&self, text: &str) -> Vec<Rect> {
        self.texts.iter().filter(|t| t.0 == text).map(|t| t.1).collect()
    }

    fn click(&mut self, pos: Pos2, button: PointerButton) {
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }]);
        }
        self.idle();
    }

    /// The pin button beside the row named `k`.
    fn pin(&mut self, k: &str) {
        let y = self.names(k)[0].center().y;
        self.click(Pos2::new(space::MD / 2.0, y), PointerButton::Primary);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
        self.idle();
    }

    fn set(&mut self, key: &str, open: bool) {
        self.ctx.data_mut(|d| d.insert_persisted(section_id(key), open));
        self.idle();
    }
}

#[test]
fn the_button_moves_a_row_to_the_top_and_back() {
    let mut p = Panel::new();
    let (was, first) = (p.names("Height")[0], p.names("Length")[0]);
    assert!(first.top() < was.top());
    p.pin("Height");
    assert_eq!(p.pins, [format!("{SIZE}>props.height")], "saved by its key");
    let now = p.names("Height");
    assert_eq!(now.len(), 1, "drawn once");
    let field = p.ctx.read_response(find::find_id()).unwrap().rect;
    assert!(now[0].top() >= field.bottom(), "under the search: {now:?} {field:?}");
    assert!(now[0].bottom() < p.names("Length")[0].top(), "above the sections");
    assert!((now[0].left() - was.left()).abs() < 1.0, "in the same column: {now:?} {was:?}");
    assert_eq!(p.shown("Pinned").len(), 1);
    p.pin("Height");
    assert_eq!(p.pins, [] as [String; 0]);
    assert_eq!(p.names("Height"), [was], "back in its place");
    assert!(p.shown("Pinned").is_empty());
}

#[test]
fn the_right_button_pins_and_unpins() {
    let mut p = Panel::new();
    for (item, left) in [("Pin to the top", 1), ("Unpin", 0)] {
        let at = p.names("Length")[0].center();
        p.click(at, PointerButton::Secondary);
        let row = *p.shown(item).last().unwrap_or_else(|| panic!("no {item} in {:?}", p.texts));
        p.click(row.center(), PointerButton::Primary);
        assert_eq!(p.pins.len(), left, "{item}");
        assert!(p.shown(item).is_empty(), "the menu is closed");
    }
}

#[test]
fn a_pinned_row_of_a_closed_section_stays_and_edits() {
    for start in [Some(5.0), None] {
        let mut p = Panel::new();
        p.height = start;
        p.pin("Height");
        p.set(SIZE, false);
        assert_eq!(p.names("Height").len(), 1);
        assert_eq!(p.shown("Height").len(), 1);
        assert!(p.shown("Length").is_empty(), "the rest of the section is closed");
        assert_eq!(p.shown("varies").len(), usize::from(start.is_none()));
        let at = probed(&p.ctx, "Height").unwrap().center();
        p.click(at, PointerButton::Primary);
        p.key(Key::A, Modifiers::COMMAND);
        p.frame(vec![Event::Text("7".into())]);
        p.key(Key::Enter, Modifiers::NONE);
        assert_eq!(p.height, Some(7.0), "from {start:?}");
        p.click(probed(&p.ctx, "Height").unwrap().center(), PointerButton::Primary);
        p.key(Key::A, Modifiers::COMMAND);
        p.frame(vec![Event::Text("9".into())]);
        p.key(Key::Escape, Modifiers::NONE);
        assert_eq!(p.height, Some(7.0), "Esc drops what was typed");
        let open: Option<bool> = p.ctx.data_mut(|d| d.get_persisted(section_id(SIZE)));
        assert_eq!(open, Some(false));
    }
}

#[test]
fn a_closed_section_takes_no_room_for_its_unseen_rows() {
    let mut p = Panel::new();
    p.pin("Length");
    p.set(SIZE, false);
    let with = p.names("Fire | class (type)")[0].top() - p.names("Length")[0].top();
    p.pins = vec![format!("{OTHER}>=Nothing of that name")];
    p.set(SIZE, false);
    let none = p.names("Fire | class (type)")[0].top();
    let field = p.ctx.read_response(find::find_id()).unwrap().rect.bottom();
    assert!(none - field < 90.0, "two titles only: {}", none - field);
    assert!(with < 130.0, "{with}");
}

#[test]
fn tab_reads_the_pinned_rows_from_the_top() {
    let mut p = Panel::new();
    p.pin("Fire | class (type)");
    p.pin("Height");
    assert_eq!(p.pins.len(), 2);
    p.ctx.memory_mut(|m| m.request_focus(find::find_id()));
    p.idle();
    let top = |p: &Panel| {
        let id = p.ctx.memory(|m| m.focused()).expect("something has the focus");
        p.ctx.read_response(id).expect("it is drawn").rect.center().y
    };
    let mut way = vec![top(&p)];
    for _ in 0..6 {
        p.key(Key::Tab, Modifiers::NONE);
        way.push(top(&p));
    }
    assert!(way.windows(2).all(|w| w[0] <= w[1] + 1.0), "down the panel: {way:?}");
    let block = p.names("Height")[0].center().y;
    assert!(way.iter().any(|y| (y - block).abs() < 2.0), "through the pinned rows: {way:?}, {block}");
    assert!(way[6] > p.names("Length")[0].top() - 40.0, "and on to the sections: {way:?}");
    let mut back = vec![top(&p)];
    for _ in 0..6 {
        p.key(Key::Tab, Modifiers::SHIFT);
        back.push(top(&p));
    }
    back.reverse();
    assert_eq!(back, way, "the same way back");
}

#[test]
fn tab_leaves_the_panel_when_its_last_field_is_pinned() {
    let mut p = Panel::new();
    p.tail = true;
    p.idle();
    p.pin("Lower");
    p.pin("Height");
    assert_eq!(p.pins.len(), 2);
    let focus = |p: &Panel| p.ctx.memory(|m| m.focused());
    let after = p.ctx.data(|d| d.get_temp::<Id>(Id::new("pins.after")));
    assert!(after.is_some());
    p.ctx.memory_mut(|m| m.request_focus(find::find_id()));
    p.idle();
    let mut way = vec![focus(&p)];
    while way.last() != Some(&after) {
        p.key(Key::Tab, Modifiers::NONE);
        assert!(!way.contains(&focus(&p)), "a stop comes twice before the end: {way:?}");
        way.push(focus(&p));
    }
    let y = |k: &str| probed(&p.ctx, k).unwrap().center().y;
    let at = |y: f32| {
        let on = |id: &Option<Id>| (p.ctx.read_response(id.unwrap()).unwrap().rect.center().y - y).abs() < 2.0;
        way.iter().position(on).expect("Tab comes to every field")
    };
    assert!(at(y("Lower")) < at(y("Upper")) && at(y("Height")) < at(y("Upper")));
    let n = way.len();
    let mut back = vec![focus(&p)];
    for _ in 1..n {
        p.key(Key::Tab, Modifiers::SHIFT);
        back.push(focus(&p));
    }
    back.reverse();
    assert_eq!(back, way, "the same way back");
}

#[test]
fn a_pin_holds_in_another_language() {
    let mut p = Panel::new();
    p.pin("Height");
    crate::with_test_lang(true, || {
        p.idle();
        let (h, l) = (crate::tr("props.height", &[]), crate::tr("props.length", &[]));
        assert_ne!(h, "Height");
        assert!(p.names(&h)[0].bottom() < p.names(&l)[0].top());
    });
}

#[test]
fn a_name_a_person_gave_is_kept_as_it_is() {
    let mut p = Panel::new();
    p.pin("Fire | class (type)");
    assert_eq!(p.pins, [format!("{OTHER}>=Fire %7C class")]);
    assert!(p.names("Fire | class (type)")[0].bottom() < p.names("Length")[0].top());
}

#[test]
fn of_two_rows_with_one_name_the_pinned_one_moves() {
    let mut p = Panel::new();
    p.twice = true;
    p.idle();
    let second = p.names("Height")[1].center().y;
    p.click(Pos2::new(space::MD / 2.0, second), PointerButton::Primary);
    assert_eq!(p.pins, [format!("{OTHER}>props.height")]);
    let length = p.names("Length")[0].bottom();
    let mut at: Vec<bool> = p.names("Height").iter().map(|r| r.top() < length).collect();
    at.sort_unstable();
    assert_eq!(at, [false, true], "the other one stays in its section");
    // on an element without that section the row of that name is taken
    p.twice = false;
    p.idle();
    assert_eq!(p.names("Height").len(), 1);
    assert!(p.names("Height")[0].top() < p.names("Length")[0].top());
}

#[test]
fn right_to_left_and_narrow_panels_pin_too() {
    for (rtl, width) in [(true, 340.0), (true, 230.0), (false, 230.0)] {
        let mut p = Panel::new();
        (p.rtl, p.width) = (rtl, width);
        p.idle();
        let was = p.names("Height")[0];
        p.click(Pos2::new(space::MD / 2.0, was.center().y), PointerButton::Primary);
        assert_eq!(p.pins.len(), 1, "{rtl} {width}");
        let now = p.names("Height");
        assert_eq!(now.len(), 1);
        assert!(now[0].bottom() < p.names("Length")[0].top());
        let (a, b) = if rtl { (now[0].right(), was.right()) } else { (now[0].left(), was.left()) };
        assert!((a - b).abs() < 1.0, "{rtl} {width}: {now:?} {was:?}");
        let field = probed(&p.ctx, "Height").unwrap();
        assert!(field.left() >= 0.0 && field.right() <= width, "{field:?}");
        assert!(!field.intersects(now[0]), "{rtl} {width}: {field:?} over {now:?}");
        p.click(field.center(), PointerButton::Primary);
        p.key(Key::A, Modifiers::COMMAND);
        p.frame(vec![Event::Text("8".into())]);
        p.key(Key::Enter, Modifiers::NONE);
        assert_eq!(p.height, Some(8.0), "{rtl} {width}");
    }
}

#[test]
fn nothing_changes_outside_the_properties() {
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            assert!(heading(ui, "Elsewhere"));
            assert!(take(ui, "Height").is_none() && !any());
            assert!(super::super::rows_of(ui, false, "x").is_none(), "a closed section gives no rows");
        });
    });
}
