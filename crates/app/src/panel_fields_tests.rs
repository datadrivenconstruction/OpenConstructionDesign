// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Number rows of the Properties panel on the whole window, by click and key: the row shows the
//! stored value after undo, a wrong value is refused with a reason and the old one returns.
use crate::editor::{Editor, Sel};
use crate::geom_props::tests::fixture;
use crate::shell::EditorApp;
use ddc_ui::i18n::Lang;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    out: egui::FullOutput,
}

impl Rig {
    fn new(ed: Editor, sel: Vec<Sel>) -> Rig {
        crate::layout_contract::own_folder();
        crate::file_pick::script_picks(vec![]);
        let mut a = crate::layout_contract::app_in(Lang::En);
        a.chrome.start.open = false;
        a.ed = ed;
        a.ed.reload().unwrap();
        a.ed.selection = sel;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { a, ctx, t: 1.0, out: Default::default() };
        r.settle(8);
        r
    }

    fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(self.t),
            modifiers,
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        self.out = self.ctx.run(input, |c| a.ui(c, None));
    }

    fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(vec![], Modifiers::NONE);
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            let ev = Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
            self.frame(vec![ev], modifiers);
        }
    }

    fn row(&self, label: &str) -> egui::Rect {
        crate::ui_kit::probed(&self.ctx, label).unwrap_or_else(|| panic!("no row {label:?}"))
    }

    /// Clicks into the row, types over its text and presses `end`.
    fn enter(&mut self, label: &str, text: &str, end: Key) {
        // clear of the stepper at the far end of the field
        let r = self.row(label);
        let pos = Pos2::new(r.left() + r.width() * 0.4, r.center().y);
        self.frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        for pressed in [true, false] {
            let ev = Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.frame(vec![ev], Modifiers::NONE);
        }
        if !text.is_empty() {
            self.key(Key::A, Modifiers::COMMAND);
            self.frame(vec![Event::Text(text.into())], Modifiers::NONE);
        }
        self.key(end, Modifiers::NONE);
        self.settle(3);
    }

    /// The text drawn in the row's field, without group marks.
    fn shown(&self, label: &str) -> String {
        let r = self.row(label).expand(1.0);
        let mut s = String::new();
        for c in &self.out.shapes {
            if let egui::Shape::Text(t) = &c.shape {
                if r.contains(t.visual_bounding_rect().center()) {
                    s.push_str(t.galley.text());
                }
            }
        }
        s.replace([',', ' ', '\u{a0}', '\u{202f}'], "")
    }

    fn said(&self) -> String {
        self.a.ed.status.clone().unwrap_or_default()
    }

    fn height(&self, id: i64) -> f64 {
        self.a.ed.walls.iter().find(|w| w.id == id).unwrap().height
    }
}

fn two_walls() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory_in(Lang::En).unwrap();
    crate::modify_tools::tests::walls(&mut ed, &[((-3.0, -2.0), (3.0, -2.0)), ((-3.0, 2.0), (3.0, 2.0))]);
    let (a, b) = (ed.walls[0].id, ed.walls[1].id);
    (ed, a, b)
}

#[test]
fn a_height_row_shows_the_stored_value_after_undo() {
    for many in [false, true] {
        let (ed, a, b) = two_walls();
        let sel = if many { vec![Sel::Wall(a), Sel::Wall(b)] } else { vec![Sel::Wall(a)] };
        let mut r = Rig::new(ed, sel);
        assert_eq!(r.shown("Height"), "3000", "many {many}");
        r.enter("Height", "3500", Key::Tab);
        assert_eq!(r.height(a), 3.5, "many {many}: {}", r.said());
        assert_eq!(r.shown("Height"), "3500", "many {many}");
        r.a.ed.undo();
        r.settle(3);
        assert_eq!(r.height(a), 3.0, "one undo, many {many}");
        assert_eq!(r.shown("Height"), "3000", "many {many}");
    }
}

#[test]
fn a_wrong_height_is_refused_with_a_reason_and_the_old_one_returns() {
    for many in [false, true] {
        for bad in ["abc", "0", "-5", "99999999"] {
            let (ed, a, b) = two_walls();
            let sel = if many { vec![Sel::Wall(a), Sel::Wall(b)] } else { vec![Sel::Wall(a)] };
            let mut r = Rig::new(ed, sel);
            r.a.ed.status = None;
            r.enter("Height", bad, Key::Tab);
            assert_eq!(r.height(a), 3.0, "{bad}, many {many}");
            assert_eq!(r.shown("Height"), "3000", "{bad}, many {many}");
            assert!(r.said().contains("Height"), "{bad}, many {many}: {:?}", r.said());
        }
    }
}

#[test]
fn escape_restores_a_height_and_writes_nothing() {
    let (ed, a, b) = two_walls();
    let mut r = Rig::new(ed, vec![Sel::Wall(a), Sel::Wall(b)]);
    let head = r.a.ed.model.change_head();
    r.enter("Height", "4200", Key::Escape);
    assert_eq!(r.a.ed.model.change_head(), head);
    assert_eq!(r.a.ed.selection.len(), 2, "Esc in a field leaves the selection");
    assert_eq!(r.shown("Height"), "3000");
}

#[test]
fn a_sill_can_be_set_to_zero() {
    let fx = fixture();
    let id = fx.ids["opening"];
    let mut r = Rig::new(fx.ed, vec![Sel::Opening(id)]);
    let label = r.a.sh.cat.t("props.sill");
    r.enter(&label, "0", Key::Tab);
    assert_eq!(r.a.ed.opening(id).unwrap().sill, 0.0, "{}", r.said());
}

#[test]
fn a_pipe_can_start_below_its_level() {
    let fx = fixture();
    let id = fx.ids["mep_run"];
    let mut r = Rig::new(fx.ed, vec![Sel::Mep(id)]);
    let label = r.a.sh.cat.t("geom.z_start");
    r.enter(&label, "-600", Key::Tab);
    let spec = r.a.ed.model.mep_run(id).unwrap();
    let level = r.a.ed.model.level_list().unwrap().into_iter().find(|l| l.0 == spec.level).unwrap().2;
    assert!((ddc_model::start_z(&spec) - level + 0.6).abs() < 1e-6, "{}", r.said());
}

/// Two beams turned by 12.345 degrees; the row shows two decimals.
fn turned_beams() -> (Rig, i64, i64) {
    let mut fx = fixture();
    let a = fx.ids["beam"];
    let mut s = fx.ed.model.beam(a).unwrap();
    s.a.1 += 5.0;
    s.b.1 += 5.0;
    let b = fx.ed.model.add_beam(&s).unwrap();
    let row = crate::geom_props::rows().into_iter().find(|r| r.kind == "beam" && r.key == "geom.rotation").unwrap();
    for id in [a, b] {
        (row.set)(&mut fx.ed.model, id, 12.345f64.to_radians()).unwrap();
    }
    let sel = [a, b].map(|id| crate::clip_tools::sel_of("beam", id).unwrap()).to_vec();
    (Rig::new(fx.ed, sel), a, b)
}

fn turn(r: &Rig, id: i64) -> f64 {
    let row = crate::geom_props::rows().into_iter().find(|r| r.kind == "beam" && r.key == "geom.rotation").unwrap();
    (row.get)(&r.a.ed.model, id).unwrap().to_degrees()
}

#[test]
fn enter_on_an_untouched_angle_of_many_writes_nothing() {
    let (mut r, a, b) = turned_beams();
    let label = crate::tr("geom.rotation", &[]);
    let head = r.a.ed.model.change_head();
    r.enter(&label, "", Key::Enter);
    assert_eq!(r.a.ed.model.change_head(), head);
    assert!((turn(&r, a) - 12.345).abs() < 1e-9 && (turn(&r, b) - 12.345).abs() < 1e-9);
}

#[test]
fn an_angle_of_many_is_set_by_tab_and_refused_with_a_reason() {
    let (mut r, a, b) = turned_beams();
    let label = crate::tr("geom.rotation", &[]);
    r.enter(&label, "30", Key::Tab);
    assert!((turn(&r, a) - 30.0).abs() < 1e-9 && (turn(&r, b) - 30.0).abs() < 1e-9, "{}", r.said());
    for bad in ["abc", "99999"] {
        r.a.ed.status = None;
        r.enter(&label, bad, Key::Tab);
        assert!((turn(&r, a) - 30.0).abs() < 1e-9, "{bad}");
        assert_eq!(r.shown(&label), "30", "{bad}");
        assert!(r.said().contains(&label), "{bad}: {:?}", r.said());
    }
}

/// What a drag number holds after a click into it, `text` typed over it and Enter.
fn typed_into_a_drag(text: &str, make: fn(&mut f64) -> egui::DragValue<'_>) -> f64 {
    let ctx = ddc_ui::theme::headless_ctx();
    let (mut v, mut at) = (7.0, Pos2::ZERO);
    let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let mut frame = |events: Vec<Event>| {
        let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0));
        let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |c| {
            egui::CentralPanel::default().show(c, |ui| at = ui.add(make(&mut v)).rect.center());
        });
        at
    };
    frame(vec![]);
    let pos = frame(vec![]);
    frame(vec![Event::PointerMoved(pos)]);
    frame(vec![press(pos, true)]);
    frame(vec![press(pos, false)]);
    frame(vec![]);
    frame(vec![key(Key::A, Modifiers::COMMAND)]);
    frame(vec![Event::Text(text.into())]);
    frame(vec![key(Key::Enter, Modifiers::NONE)]);
    frame(vec![]);
    v
}

#[test]
fn a_drag_number_reads_a_decimal_comma_and_a_length_a_minus() {
    use crate::units::{set_ui_decimal_mark, ui_decimal_mark, DecimalMark, Units};
    let back = ui_decimal_mark();
    set_ui_decimal_mark(DecimalMark::Comma);
    let comma = typed_into_a_drag("1,5", |v| crate::ui_kit::local_drag(egui::DragValue::new(v), 0.0, 100.0));
    set_ui_decimal_mark(back);
    assert_eq!(comma, 1.5);
    let minus = typed_into_a_drag("-600", |v| crate::ui_kit::length_drag(v, Units::Metric, -50.0, 50.0));
    assert!((minus + 0.6).abs() < 1e-9, "{minus}");
    let zero = typed_into_a_drag("0", |v| crate::ui_kit::length_drag(v, Units::Metric, 0.0, 50.0));
    assert_eq!(zero, 0.0);
    // past the limit and no number: the old value stays, it does not go to the limit
    for bad in ["99999999", "-5", "abc"] {
        let v = typed_into_a_drag(bad, |v| crate::ui_kit::length_drag(v, Units::Metric, 0.0, 50.0));
        assert_eq!(v, 7.0, "{bad}");
    }
    let feet = typed_into_a_drag("2'", |v| crate::ui_kit::length_drag(v, Units::Imperial, 0.0, 50.0));
    assert!((feet - 0.6096).abs() < 1e-9, "{feet}");
}

#[test]
fn escape_drops_a_typed_grid_name_and_undo_shows_the_old_one() {
    let fx = fixture();
    let id = fx.ids["grid"];
    let was = fx.ed.model.grid(id).unwrap().name;
    let mut r = Rig::new(fx.ed, vec![crate::clip_tools::sel_of("grid", id).unwrap()]);
    let label = r.a.sh.cat.t("core_name.name");
    r.enter(&label, "Q7", Key::Escape);
    assert_eq!(r.a.ed.model.grid(id).unwrap().name, was);
    assert_eq!(r.shown(&label), was);
    r.enter(&label, "Q7", Key::Tab);
    assert_eq!(r.a.ed.model.grid(id).unwrap().name, "Q7", "{}", r.said());
    r.a.ed.undo();
    r.settle(3);
    assert_eq!(r.shown(&label), was);
}

#[test]
fn shaft_grid_plane_and_separator_show_all_their_fields() {
    for kind in ["shaft", "grid", "ref_plane", "room_sep"] {
        let fx = fixture();
        let r = Rig::new(fx.ed, vec![crate::clip_tools::sel_of(kind, fx.ids[kind]).unwrap()]);
        for f in crate::struct_props::fields(kind) {
            r.row(&r.a.sh.cat.t(f.key));
        }
    }
}

#[test]
fn an_undone_shaft_offset_is_shown_and_not_written_back() {
    let fx = fixture();
    let id = fx.ids["shaft"];
    let was = fx.ed.model.shaft(id).unwrap();
    let mut r = Rig::new(fx.ed, vec![crate::clip_tools::sel_of("shaft", id).unwrap()]);
    let (base, top) = (r.a.sh.cat.t("opt.base_off"), r.a.sh.cat.t("opt.top_off"));
    let shown = r.shown(&base);
    r.enter(&base, "-250", Key::Tab);
    let now = r.a.ed.model.shaft(id).unwrap().base_offset;
    assert!((now + 0.25).abs() < 1e-9, "{now} {}", r.said());
    r.a.ed.undo();
    r.settle(3);
    assert_eq!(r.shown(&base), shown);
    r.enter(&top, "150", Key::Tab);
    let s = r.a.ed.model.shaft(id).unwrap();
    assert!((s.top_offset - 0.15).abs() < 1e-9, "{} {}", s.top_offset, r.said());
    assert_eq!(s.base_offset, was.base_offset);
}

/// A window with one number and an OK, driven by hand: the number, how often OK ran, open or not.
struct Ask {
    ctx: egui::Context,
    t: f64,
    v: f64,
    ran: usize,
    open: bool,
    len: bool,
    field: Pos2,
    ok: Pos2,
}

impl Ask {
    fn new(len: bool) -> Ask {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut w = Ask { ctx, t: 1.0, v: 3.0, ran: 0, open: true, len, field: Pos2::ZERO, ok: Pos2::ZERO };
        for _ in 0..4 {
            w.frame(vec![]);
        }
        w
    }

    fn frame(&mut self, events: Vec<Event>) {
        use crate::ui_kit::{self as kit, NumKind};
        self.t += 0.05;
        let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0));
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.t), events, ..Default::default() };
        let ctx = self.ctx.clone();
        let _ = ctx.run(input, |c| {
            if !self.open {
                return;
            }
            let mut open = true;
            let (v, ran, len) = (&mut self.v, &mut self.ran, self.len);
            let mut at = (Pos2::ZERO, Pos2::ZERO);
            kit::Dialog::new("t.held", "Title", kit::DialogSize::Form).open(&mut open).show(c, |ui| {
                let kind = if len { NumKind::Len(crate::units::Units::Metric) } else { NumKind::COUNT };
                kit::props(ui, "t.held", |ui| {
                    kit::kv_field_lang(ui, egui::Id::new("t.held.v"), "Number", v, kind, 1.0, 50.0, "", false);
                });
                let r = kit::probed(ui.ctx(), "Number").expect("the field was drawn");
                at.0 = Pos2::new(r.left() + r.width() * 0.4, r.center().y);
                kit::dialog_footer(ui, |ui| {
                    if kit::primary_action(ui, "OK", None) {
                        *ran += 1;
                    }
                    at.1 = Pos2::new(ui.min_rect().right() - 12.0, ui.min_rect().center().y);
                });
            });
            self.open = open;
            (self.field, self.ok) = at;
        });
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
        self.frame(vec![]);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
    }

    fn typed(&mut self, text: &str) {
        self.click(self.field);
        self.over(text);
    }

    fn over(&mut self, text: &str) {
        self.key(Key::A, Modifiers::COMMAND);
        self.frame(vec![Event::Text(text.into())]);
    }
}

#[test]
fn ok_waits_for_a_refused_number_and_cancel_does_not() {
    use ddc_ui::widgets::field::take_refusal;
    for len in [true, false] {
        for bad in ["abc", "99999999"] {
            let tag = format!("length {len}, {bad}");
            let mut w = Ask::new(len);
            w.typed(bad);
            w.click(w.ok);
            assert_eq!((w.ran, w.v, w.open), (0, 3.0, true), "{tag}: OK ran");
            assert!(w.ctx.memory(|m| m.focused()).is_some(), "{tag}: the field has the focus");
            let said = take_refusal(&w.ctx).expect("a reason");
            assert!(said.open && said.label == "Number", "{tag}: {said:?}");
            // again, and by Enter after Tab
            w.click(w.ok);
            assert_eq!(w.ran, 0, "{tag}: the second press ran");
            w.key(Key::Tab, Modifiers::NONE);
            w.click(Pos2::new(5.0, 5.0));
            w.click(w.field);
            w.key(Key::Enter, Modifiers::NONE);
            assert_eq!((w.ran, w.v), (0, 3.0), "{tag}: Enter ran");
            // a right number runs
            w.over(if len { "4000" } else { "4" });
            w.click(w.ok);
            assert_eq!((w.ran, w.v), (1, 4.0), "{tag}: a right number");
            // Esc leaves the field, then the window
            let mut w = Ask::new(len);
            w.typed(bad);
            w.key(Key::Escape, Modifiers::NONE);
            w.frame(vec![]);
            w.key(Key::Escape, Modifiers::NONE);
            assert_eq!((w.open, w.ran, w.v), (false, 0, 3.0), "{tag}: Esc");
        }
    }
}

/// A window (or a panel) with a number in a list on the first of two tabs, and every kind of
/// button beside it. Each press is counted by name.
struct Bench {
    ctx: egui::Context,
    t: f64,
    docked: bool,
    open: bool,
    tab: usize,
    v: f64,
    ran: Vec<&'static str>,
    at: std::collections::HashMap<&'static str, egui::Rect>,
    /// The number stands in the part of the list on the screen.
    seen: bool,
}

const BUTTONS: [&str; 7] = ["Tab 2", "Close", "Help", "Tool", "Add", "Delete", "OK"];

impl Bench {
    fn new(docked: bool) -> Bench {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut b = Bench { ctx, t: 1.0, docked, open: true, tab: 0, v: 3.0, ran: vec![], at: Default::default(), seen: false };
        b.settle();
        b
    }

    fn settle(&mut self) {
        for _ in 0..5 {
            self.frame(vec![]);
        }
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        use crate::ui_kit as kit;
        use ddc_ui::widgets::{tabs::tab_bar, Button};
        let th = ddc_ui::theme::of(ui.ctx());
        let top = ui.cursor().min;
        tab_bar(ui, &th, &["One", "Two"], &mut self.tab);
        self.at.insert("Tab 2", egui::Rect::from_center_size(Pos2::new(top.x + 80.0, top.y + 12.0), egui::vec2(2.0, 2.0)));
        self.seen = false;
        egui::ScrollArea::vertical().id_salt("t.bench").max_height(120.0).show(ui, |ui| {
            if self.tab == 0 {
                kit::props(ui, "t.bench", |ui| {
                    kit::kv_field_lang(ui, egui::Id::new("t.bench.v"), "Number", &mut self.v, kit::NumKind::COUNT, 1.0, 50.0, "", false);
                });
                let r = kit::probed(ui.ctx(), "Number").expect("the field was drawn");
                self.seen = ui.clip_rect().contains(r.center());
                self.at.insert("Number", r);
            }
            for i in 0..40 {
                ui.label(format!("Row {i}"));
            }
        });
        for name in &BUTTONS[1..] {
            let b = match *name {
                "OK" if self.docked => Button::primary(name).waits(),
                "OK" => Button::primary(name),
                "Add" => Button::primary(name).at_once(),
                "Delete" => Button::danger(name),
                "Close" => Button::quiet(name),
                _ => Button::secondary(name),
            };
            let r = b.show(ui, &th);
            self.at.insert(*name, r.rect);
            if r.clicked() {
                self.ran.push(*name);
            }
        }
        if !self.docked {
            kit::dialog_footer(ui, |ui| {
                if kit::primary_action(ui, "Run", None) {
                    self.ran.push("Run");
                }
            });
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.05;
        let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 900.0));
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.t), events, ..Default::default() };
        let ctx = self.ctx.clone();
        let _ = ctx.run(input, |c| {
            ddc_ui::widgets::field::sweep(c);
            if self.docked {
                egui::SidePanel::left("t.bench.panel").exact_width(400.0).show(c, |ui| self.body(ui));
            } else if self.open {
                crate::ui_kit::Dialog::new("t.bench", "Title", crate::ui_kit::DialogSize::Form).show(c, |ui| self.body(ui));
            }
        });
    }

    fn press(&mut self, name: &str) {
        let pos = self.at[name].center();
        let pos = if name == "Number" { Pos2::new(self.at[name].left() + 20.0, pos.y) } else { pos };
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
        for _ in 0..4 {
            self.frame(vec![]);
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
    }

    fn refuse(&mut self) {
        self.press("Number");
        self.key(Key::A, Modifiers::COMMAND);
        self.frame(vec![Event::Text("abc".into())]);
    }

    fn typing(&self) -> bool {
        self.ctx.memory(|m| m.focused()).is_some_and(|f| egui::TextEdit::load_state(&self.ctx, f).is_some())
    }

    fn reason(&self) -> bool {
        ddc_ui::widgets::field::take_refusal(&self.ctx).is_some()
    }
}

#[test]
fn only_the_action_that_takes_the_number_waits() {
    for docked in [false, true] {
        for name in ["Close", "Help", "Tool", "Add", "Delete"] {
            let mut b = Bench::new(docked);
            b.refuse();
            b.press(name);
            assert_eq!(b.ran, [name], "docked {docked}: {name} works at once");
            assert_eq!(b.v, 3.0, "docked {docked}: {name}");
            assert!(b.reason(), "docked {docked}: {name}: the refused text is told");
        }
        let mut b = Bench::new(docked);
        b.refuse();
        b.press("Tab 2");
        assert_eq!((b.tab, b.v), (1, 3.0), "docked {docked}: another tab opens");
        assert!(b.reason(), "docked {docked}: told on the way to the tab");
        let mut b = Bench::new(docked);
        b.refuse();
        b.press("OK");
        assert_eq!((b.ran.len(), b.v), (0, 3.0), "docked {docked}: OK waits");
        assert!(b.typing() && b.reason(), "docked {docked}: the field is open and the reason told");
        b.key(Key::A, Modifiers::COMMAND);
        b.frame(vec![Event::Text("4".into())]);
        b.press("OK");
        assert_eq!((b.ran.as_slice(), b.v), (&["OK"][..], 4.0), "docked {docked}: a right number runs");
    }
}

#[test]
fn an_action_goes_to_a_refused_number_out_of_sight() {
    for enter in [false, true] {
        // on another tab
        let mut b = Bench::new(false);
        b.refuse();
        b.press("Tab 2");
        assert_eq!(b.tab, 1);
        b.reason();
        let run = |b: &mut Bench| {
            if enter {
                if let Some(f) = b.ctx.memory(|m| m.focused()) {
                    b.ctx.memory_mut(|m| m.surrender_focus(f));
                }
                b.frame(vec![]);
                b.key(Key::Enter, Modifiers::NONE);
                b.settle();
            } else {
                b.press("OK");
            }
        };
        run(&mut b);
        assert!(b.ran.is_empty(), "enter {enter}: ran with the old value: {:?}", b.ran);
        assert_eq!((b.tab, b.v), (0, 3.0), "enter {enter}: back on the tab of the field");
        assert!(b.typing() && b.seen && b.reason(), "enter {enter}: the field is open and the reason told");
        // scrolled out of the list
        b.press("Help");
        b.ran.clear();
        b.frame(vec![Event::PointerMoved(b.at["Number"].center())]);
        for _ in 0..3 {
            b.frame(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -400.0), modifiers: Modifiers::NONE }]);
        }
        for _ in 0..20 {
            b.frame(vec![]);
        }
        assert!(!b.seen, "enter {enter}: the number is scrolled away");
        run(&mut b);
        for _ in 0..20 {
            b.frame(vec![]);
        }
        assert!(b.ran.is_empty() && b.seen && b.typing(), "enter {enter}: {:?}, seen {}, typing {}", b.ran, b.seen, b.typing());
        // Esc in the field ends it
        b.key(Key::Escape, Modifiers::NONE);
        b.press("OK");
        assert_eq!((b.ran.as_slice(), b.v), (&["OK"][..], 3.0), "enter {enter}: free after Esc");
    }
    // a closed window forgets
    let mut b = Bench::new(false);
    b.refuse();
    b.press("Help");
    b.ran.clear();
    b.open = false;
    b.settle();
    b.open = true;
    b.settle();
    b.press("OK");
    assert_eq!(b.ran, ["OK"], "opened anew");
}

const CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };

/// A saved project with one wall selected, and `text` typed into its Height; the field has the keys.
fn typing_in_a_saved_project(tag: &str, text: &str) -> (Rig, std::path::PathBuf, i64) {
    let d = std::env::temp_dir().join(format!("ddc-typed-save-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let mut ed = Editor::start_project().unwrap();
    crate::modify_tools::tests::walls(&mut ed, &[((-3.0, -2.0), (3.0, -2.0))]);
    let id = ed.walls[0].id;
    let file = d.join("house.ddc");
    ed.save_project_as(&file).unwrap();
    let mut r = Rig::new(ed, vec![Sel::Wall(id)]);
    // a step the file does not hold yet
    r.enter("Height", "3200", Key::Tab);
    assert_eq!((r.height(id), stored_height(&file, id)), (3.2, 3.0), "{}", r.said());
    r.type_only("Height", text);
    (r, file, id)
}

fn stored_height(file: &std::path::Path, id: i64) -> f64 {
    // a copy is read: opening the project itself changes its time, and the next save asks about it
    let seen = file.with_extension("seen");
    std::fs::copy(file, &seen).unwrap();
    let m = ddc_model::Model::open_copy(seen.to_str().unwrap()).unwrap();
    m.sql().query_row("SELECT height FROM wall WHERE id=?1", [id], |r| r.get(0)).unwrap()
}

impl Rig {
    /// Clicks into the row and types over its text; the field keeps the focus.
    fn type_only(&mut self, label: &str, text: &str) {
        let r = self.row(label);
        let pos = Pos2::new(r.left() + r.width() * 0.4, r.center().y);
        self.frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        for pressed in [true, false] {
            let ev = Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.frame(vec![ev], Modifiers::NONE);
        }
        self.key(Key::A, Modifiers::COMMAND);
        self.frame(vec![Event::Text(text.into())], Modifiers::NONE);
    }

    fn ctrl_s(&mut self) {
        self.key(Key::S, CTRL);
        self.settle(4);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while self.a.project_ui.busy() {
            assert!(std::time::Instant::now() < end, "the save did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.settle(1);
        }
        self.settle(2);
    }
}

#[test]
fn ctrl_s_in_a_field_saves_the_typed_value() {
    let (mut r, file, id) = typing_in_a_saved_project("value", "3500");
    r.ctrl_s();
    assert_eq!(r.height(id), 3.5, "{}", r.said());
    assert_eq!(stored_height(&file, id), 3.5, "in the file: {}", r.said());
    assert!(!r.a.ed.is_dirty());
    assert!(r.ctx.memory(|m| m.focused()).is_some(), "the typing goes on in the field");
    r.key(Key::Tab, Modifiers::NONE);
    r.settle(3);
    assert!(!r.a.ed.is_dirty(), "leaving the field writes nothing again");
    r.a.ed.undo();
    assert_eq!(r.height(id), 3.2, "one undo step");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn ctrl_s_with_a_refused_value_says_so_and_does_not_save() {
    for bad in ["abc", "0"] {
        let (mut r, file, id) = typing_in_a_saved_project("refused", bad);
        r.ctrl_s();
        assert_eq!((r.height(id), stored_height(&file, id)), (3.2, 3.0), "{bad}: nothing written");
        assert!(r.a.ed.is_dirty(), "{bad}");
        let title = r.a.sh.cat.t("save_fail.save_fail.title");
        let told = r.a.sh.toasts.history.iter().any(|t| t.1.contains(&title));
        assert!(told, "{bad}: {}", r.said());
        // the next Ctrl+S has a sound value and saves
        r.type_only("Height", "3400");
        r.ctrl_s();
        assert_eq!(stored_height(&file, id), 3.4, "{bad}: {}", r.said());
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }
}

/// Pressed Ctrl+S with a refused value: it is told, the file keeps the old state and no save ran.
fn not_saved(r: &Rig, what: &str) {
    assert!(r.a.ed.is_dirty(), "{what}: saved without the value");
    let title = r.a.sh.cat.t("save_fail.save_fail.title");
    let told = r.a.sh.toasts.history.iter().any(|t| t.1.contains(&title));
    assert!(told, "{what}: {}", r.said());
}

/// A saved project with an unsaved step and no field typed in.
fn idle_project(tag: &str) -> (Rig, std::path::PathBuf, i64) {
    let (mut r, file, id) = typing_in_a_saved_project(tag, "3200");
    r.key(Key::Tab, Modifiers::NONE);
    r.settle(3);
    (r, file, id)
}

#[test]
fn ctrl_s_in_a_schedule_cell_takes_the_value_or_does_not_save() {
    let (mut r, file, id) = idle_project("cell");
    r.a.table.cat = crate::schedule::Cat::Walls;
    assert!(r.a.run("view.schedule"));
    r.settle(3);
    r.a.table.edit_first(Some("h"), "abc");
    r.settle(2);
    r.ctrl_s();
    assert_eq!((r.height(id), stored_height(&file, id)), (3.2, 3.0));
    not_saved(&r, "schedule cell");
    r.a.table.edit_first(Some("h"), "3400");
    r.settle(2);
    r.ctrl_s();
    assert_eq!((r.height(id), stored_height(&file, id)), (3.4, 3.4), "{}", r.said());
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn a_save_without_a_field_does_not_pass_over_a_refused_cell() {
    let (mut r, file, id) = idle_project("cellbutton");
    r.a.table.cat = crate::schedule::Cat::Walls;
    assert!(r.a.run("view.schedule"));
    r.settle(3);
    r.a.table.edit_first(Some("h"), "abc");
    r.a.run("file.save");
    while r.a.project_ui.busy() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        r.settle(1);
    }
    r.settle(2);
    assert_eq!(stored_height(&file, id), 3.0);
    not_saved(&r, "schedule cell, save button");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn ctrl_s_in_a_project_parameter_takes_the_value_or_does_not_save() {
    let (mut r, file, id) = idle_project("param");
    let spec = ddc_model::ParamSpec {
        name: "Ratio of test".into(),
        ptype: ddc_model::ParamType::Number,
        per_type: false,
        unit: String::new(),
        group: String::new(),
        guid: None,
        categories: vec!["wall".into()],
    };
    let pid = r.a.ed.model.add_param(&spec).unwrap();
    r.a.ed.reload().unwrap();
    r.settle(3);
    // the row may be below the lower edge of the panel
    for _ in 0..60 {
        let at = r.row("Ratio of test").center();
        if (150.0..850.0).contains(&at.y) {
            break;
        }
        let delta = egui::vec2(0.0, if at.y > 850.0 { -120.0 } else { 120.0 });
        let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers: Modifiers::NONE };
        r.frame(vec![Event::PointerMoved(Pos2::new(at.x, 500.0)), wheel], Modifiers::NONE);
        r.settle(4);
    }
    let held = |r: &Rig| r.a.ed.model.param_value(pid, "wall", id).unwrap();
    r.type_only("Ratio of test", "abc");
    r.ctrl_s();
    assert_eq!(held(&r), None);
    not_saved(&r, "project parameter");
    r.type_only("Ratio of test", "2.5");
    r.ctrl_s();
    assert_eq!(held(&r), Some(ddc_model::PVal::Num(2.5)), "{}", r.said());
    assert!(!r.a.ed.is_dirty(), "{}", r.said());
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn ctrl_s_with_an_unreadable_phase_date_says_so_and_does_not_save() {
    let (mut r, file, _) = idle_project("date");
    crate::phase_ui::open_window();
    r.settle(4);
    let at = r.out.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == "YYYY-MM-DD" => Some(t.visual_bounding_rect().center()),
        _ => None,
    });
    let pos = at.expect("an empty date field");
    r.frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
    for pressed in [true, false] {
        let ev = Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        r.frame(vec![ev], Modifiers::NONE);
    }
    r.frame(vec![Event::Text("2027-13-45".into())], Modifiers::NONE);
    r.ctrl_s();
    let phase = r.a.ed.model.phases().unwrap()[0].id;
    assert_eq!(r.a.ed.model.phase_dates(phase).unwrap(), None);
    not_saved(&r, "phase date");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn ctrl_s_in_a_source_parameter_takes_the_value_or_does_not_save() {
    let (mut r, file, id) = idle_project("source");
    let sql = "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',?1,'P.Ratio',0.5,'')";
    r.a.ed.model.sql().execute(sql, [id]).unwrap();
    r.a.ed.reload().unwrap();
    let held = |r: &Rig| {
        let all = r.a.ed.model.props("wall", id).unwrap();
        format!("{:?}", all.into_iter().find(|p| p.0 == "P.Ratio").expect("the parameter").1)
    };
    let was = held(&r);
    r.a.src.panel = true;
    for (text, ok) in [("abc", false), ("1.5", true)] {
        r.a.src.type_param("P.Ratio", text);
        r.settle(3);
        r.ctrl_s();
        if ok {
            assert!(held(&r).contains("1.5"), "{} {}", held(&r), r.said());
            assert!(!r.a.ed.is_dirty(), "{}", r.said());
        } else {
            assert_eq!(held(&r), was);
            not_saved(&r, "source parameter");
        }
    }
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

/// Asks the window to close and gives the program's own requests back to it. `true`: it closes
/// or its save question is up.
fn close_window(r: &mut Rig) -> bool {
    let mut ask = true;
    for _ in 0..8 {
        r.t += 0.05;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(r.t),
            ..Default::default()
        };
        if std::mem::take(&mut ask) {
            input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        }
        let a = &mut r.a;
        r.out = r.ctx.run(input, |c| a.ui(c, None));
        let sent = r.out.viewport_output.get(&egui::ViewportId::ROOT);
        ask = sent.is_some_and(|v| v.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Close)));
    }
    r.a.project_ui.modal()
}

#[test]
fn closing_the_window_takes_the_value_still_typed() {
    let (mut r, file, id) = typing_in_a_saved_project("close", "3500");
    assert!(close_window(&mut r), "the question about unsaved work");
    assert_eq!(r.height(id), 3.5, "{}", r.said());
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn closing_the_window_stays_open_for_a_refused_value() {
    let (mut r, file, id) = typing_in_a_saved_project("closebad", "abc");
    assert!(!close_window(&mut r), "the window stays, nothing is asked over the field");
    assert_eq!(r.height(id), 3.2);
    not_saved(&r, "closing");
    assert!(r.said().contains("Height"), "names the field: {}", r.said());
    assert!(close_window(&mut r), "the next close asks as before");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn ctrl_n_in_a_field_takes_the_value_or_stays() {
    let (mut r, file, id) = typing_in_a_saved_project("new", "3500");
    r.key(Key::N, CTRL);
    r.settle(4);
    assert_eq!(r.height(id), 3.5, "{}", r.said());
    assert!(r.a.project_ui.modal(), "asks about the unsaved work");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
    let (mut r, file, id) = typing_in_a_saved_project("newbad", "abc");
    r.key(Key::N, CTRL);
    r.settle(4);
    assert_eq!(r.height(id), 3.2);
    assert!(!r.a.project_ui.modal(), "the refusal is told first");
    not_saved(&r, "Ctrl+N");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn an_unreadable_phase_date_does_not_hold_the_window() {
    let (mut r, file, _) = idle_project("dateclose");
    crate::phase_ui::open_window();
    r.settle(4);
    let at = r.out.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == "YYYY-MM-DD" => Some(t.visual_bounding_rect().center()),
        _ => None,
    });
    let pos = at.expect("an empty date field");
    r.frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
    for pressed in [true, false] {
        let ev = Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        r.frame(vec![ev], Modifiers::NONE);
    }
    r.frame(vec![Event::Text("2027-13-45".into())], Modifiers::NONE);
    assert!(close_window(&mut r), "the question with its Discard is up");
    assert_eq!(crate::phase_ui::draft_count(&r.a.ed.model), 1, "nothing thrown away unasked");
    crate::phase_ui::discard_drafts();
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn a_height_still_typed_is_in_the_recovery_copy() {
    let (mut r, file, _) = typing_in_a_saved_project("typedcopy", "3777");
    // typing is written every two seconds at most
    std::thread::sleep(std::time::Duration::from_millis(2200));
    r.settle(2);
    let work = r.a.ed.project.work_path().unwrap().display().to_string();
    let kept = std::fs::read_to_string(format!("{work}.drafts")).unwrap_or_default();
    assert!(kept.contains("Height") && kept.contains("3777"), "{kept:?}");
    r.key(Key::Tab, Modifiers::NONE);
    r.settle(3);
    assert!(!std::path::Path::new(&format!("{work}.drafts")).exists(), "it is in the model now");
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}
