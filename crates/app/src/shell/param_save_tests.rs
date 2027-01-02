// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The parameter window saved by its own Apply button.
use super::*;
use crate::layout_contract::{app_in, driven_ctx, pass_on, Probe};
use ddc_geom::component::Value;
use egui::{Event, Modifiers, PointerButton};

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    th: Theme,
    opening: i64,
    fid: i64,
}

impl Win {
    /// A wall with one window that is a component of a generated family, selected.
    fn new() -> Win {
        crate::layout_contract::own_folder();
        on_model_reset();
        let mut a = app_in(Lang::En);
        let wt = type_dialog::types_of(&a.ed.model, Fam::Wall)[0].0;
        let level = a.ed.level;
        let m = &mut a.ed.model;
        let wall = m
            .add_wall(&ddc_model::WallSpec {
                a: (0.0, 0.0),
                b: (8.0, 0.0),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        let opening = m
            .add_opening(
                wall,
                &ddc_model::OpeningSpec {
                    along: 2.0,
                    width: 1.2,
                    sill: 0.9,
                    height: 1.4,
                    kind: "window".into(),
                },
            )
            .unwrap();
        m.migrate_openings_to_components().unwrap();
        let comp = m.opening_component(opening).unwrap().unwrap();
        let fid = crate::fam_params_ui::family_of(m, comp).unwrap();
        a.ed.selection = vec![Sel::Opening(opening)];
        let (ctx, th) = driven_ctx();
        Win {
            a,
            ctx,
            th,
            opening,
            fid,
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> Probe {
        let id = egui::Id::new(("ddc.dialog", "param_editor"));
        let a = &mut self.a;
        pass_on(
            &self.ctx,
            &mut self.th,
            id,
            (1600.0, 1000.0),
            events,
            &mut |c: &egui::Context| windows(c, a),
        )
    }

    fn ok(&mut self) {
        self.press("Apply");
    }

    /// Clicks the first control whose label starts with `label`.
    fn press(&mut self, label: &str) {
        let pos = self.place(|c| c.label.starts_with(label), label);
        self.click(pos);
    }

    fn place(&mut self, is: impl Fn(&crate::layout_contract::Control) -> bool, what: &str) -> egui::Pos2 {
        for _ in 0..5 {
            self.frame(vec![]);
        }
        let p = self.frame(vec![]);
        p.controls
            .iter()
            .filter(|c| is(c) && !c.clipped_out)
            .min_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))
            .unwrap_or_else(|| panic!("no {what}: {:?}", p.text))
            .rect
            .center()
    }

    /// Types `text` into the leftmost size cell of the row `param`.
    fn size(&mut self, param: &str, text: &str) {
        let role = egui::accesskit::Role::TextInput;
        let pos = self.place(|c| c.role == role && named(&c.label, param), param);
        self.click(pos);
        let key = Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
        self.frame(vec![key]);
        self.frame(vec![Event::Text(text.into())]);
    }

    /// Another window of the selected one's type in the same wall.
    fn beside(&mut self, centre: f64) -> i64 {
        let d = self.reopened();
        with(|s| s.params = None);
        let t = self.placed(&d).0;
        let m = &mut self.a.ed.model;
        let wall = m.sql().query_row("SELECT wall FROM opening WHERE id=?1", [self.opening], |r| r.get(0)).unwrap();
        m.add_opening_component(wall, t, centre, ddc_model::Swing::default()).unwrap().0
    }

    fn width_of(&self, opening: i64) -> f64 {
        let sql = "SELECT width FROM opening WHERE id=?1";
        self.a.ed.model.sql().query_row(sql, [opening], |r| r.get(0)).unwrap()
    }

    fn said(&self) -> String {
        self.a.ed.status.clone().unwrap_or_default()
    }

    fn click(&mut self, pos: egui::Pos2) {
        let btn = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
    }

    /// Opens the window as the command does, lets `edit` change what it holds, presses Apply.
    fn save(&mut self, edit: impl FnOnce(&mut Draft)) -> bool {
        open_params(&mut self.a);
        with(|s| edit(s.params.as_mut().unwrap()));
        self.ok();
        with(|s| s.params.is_none())
    }

    /// The type of the selected window: the family also carries sizes nobody is placed with.
    fn placed(&self, d: &Draft) -> (i64, usize) {
        let m = &self.a.ed.model;
        let t = m
            .component(m.opening_component(self.opening).unwrap().unwrap())
            .unwrap()
            .ctype;
        let name = m
            .comp_types(self.fid)
            .unwrap()
            .into_iter()
            .find(|x| x.0 == t)
            .unwrap()
            .1;
        (t, d.types.iter().position(|x| x.0 == name).unwrap())
    }

    fn width(&self) -> f64 {
        self.a.ed.opening(self.opening).unwrap().width
    }

    fn reopened(&mut self) -> Draft {
        with(|s| s.params = None);
        open_params(&mut self.a);
        with(|s| s.params.take()).unwrap()
    }
}

fn row<'a>(d: &'a mut Draft, name: &str) -> &'a mut param_editor::Row {
    d.rows.iter_mut().find(|r| r.name == name).unwrap()
}

/// The field of `param`: a refused one is read out with the reason after its name.
fn named(label: &str, param: &str) -> bool {
    label.strip_prefix(param).is_some_and(|rest| rest.is_empty() || rest.starts_with(" - "))
}

#[test]
fn a_default_a_formula_and_a_new_parameter_are_saved_and_undone() {
    let mut w = Win::new();
    assert!(w.save(|d| {
        d.rows.push(param_editor::Row {
            name: "Gap".into(),
            kind: ddc_geom::component::Kind::Length,
            instance: false,
            value: "15mm".into(),
            formula: String::new(),
        });
    }));
    let mut d = w.reopened();
    assert_eq!(row(&mut d, "Gap").value, "15mm");
    assert!(w.save(|d| row(d, "Gap").value = "25mm".into()));
    assert_eq!(row(&mut w.reopened(), "Gap").value, "25mm");
    assert!(w.save(|d| row(d, "Gap").formula = "Width / 10".into()));
    assert_eq!(row(&mut w.reopened(), "Gap").formula, "Width / 10");
    w.a.ed.undo();
    assert_eq!(row(&mut w.reopened(), "Gap").formula, "");
    w.a.ed.undo();
    w.a.ed.undo();
    assert!(
        !w.reopened().rows.iter().any(|r| r.name == "Gap"),
        "one step each"
    );
}

#[test]
fn a_type_size_moves_the_hole_and_is_shown_again() {
    let mut w = Win::new();
    let d = w.reopened();
    let at = d.rows.iter().position(|r| r.name == "Width").unwrap();
    let (t, row_of_t) = w.placed(&d);
    assert!(w.save(|d| d.types[row_of_t].1[at] = "1500mm".into()));
    assert!((w.width() - 1.5).abs() < 1e-9, "{}", w.width());
    assert_eq!(w.reopened().types[row_of_t].1[at], "1500mm");
    assert!(w
        .a
        .ed
        .model
        .comp_type_values(t)
        .unwrap()
        .contains(&("Width".into(), Value::Num(1.5))));
    w.a.ed.undo();
    assert!((w.width() - 1.2).abs() < 1e-9);
}

#[test]
fn a_rename_and_a_broken_formula_save_nothing_and_keep_the_window() {
    let mut w = Win::new();
    assert!(w.save(|d| {
        d.rows.push(param_editor::Row {
            name: "Gap".into(),
            kind: ddc_geom::component::Kind::Length,
            instance: false,
            value: "15mm".into(),
            formula: String::new(),
        });
    }));
    let before = w.reopened();
    let at = before.rows.iter().position(|r| r.name == "Width").unwrap();
    let row_of_t = w.placed(&before).1;
    assert!(!w.save(|d| {
        d.types[row_of_t].1[at] = "1500mm".into();
        row(d, "Gap").name = "G2".into();
    }));
    assert!(
        w.a.ed.status.as_deref().is_some_and(|s| s.contains("Gap")),
        "{:?}",
        w.a.ed.status
    );
    assert!((w.width() - 1.2).abs() < 1e-9, "nothing half saved");
    with(|s| s.params = None);
    assert!(!w.save(|d| {
        d.types[row_of_t].1[at] = "1500mm".into();
        row(d, "Gap").formula = "NoSuch * 2".into();
    }));
    assert_eq!(w.reopened(), before);
}

#[test]
fn a_size_typed_for_the_selected_type_is_applied_marked_and_offers_undo() {
    use crate::shell::highlight::{clear, shows};
    let mut w = Win::new();
    clear();
    open_params(&mut w.a);
    let d = with(|s| s.params.clone()).unwrap();
    let (t, col) = w.placed(&d);
    assert_eq!((d.mark.as_ref(), d.tab), (Some(&d.types[col].0), 1), "opens on the selected element's type");
    w.size("Width", "1500mm");
    w.press("Apply (elements: 1)");
    assert!(with(|s| s.params.is_none()), "{}", w.said());
    assert!((w.width() - 1.5).abs() < 1e-9, "{}", w.width());
    assert!(w.said().ends_with("Elements changed: 1"), "{}", w.said());
    assert!(w.a.ed.undo_offer.is_some() && w.a.ed.undo_offer == w.a.ed.top_entry());
    assert!(shows(&[Act::Comp(w.fid, t)]), "only the changed type");
    w.a.ed.undo();
    assert!((w.width() - 1.2).abs() < 1e-9, "one step");
    clear();
}

#[test]
fn a_refused_size_says_why_and_how_much_at_its_cell() {
    let mut w = Win::new();
    let step = w.a.ed.top_entry();
    open_params(&mut w.a);
    w.size("Width", "20m");
    w.ok();
    let d = with(|s| s.params.clone()).expect("the window stays");
    assert_eq!(d.fault_at.as_ref().map(|f| (f.1.as_str(), f.2.as_str())), Some(("Width", "20m")));
    assert!(d.fault.as_ref().is_some_and(|f| f.contains("At most ")), "{:?}", d.fault);
    assert_eq!(w.a.ed.top_entry(), step, "the trials left no step");
    w.frame(vec![]);
    let p = w.frame(vec![]);
    // a refused field is read out with the reason after its name
    let cell = p.controls.iter().filter(|c| c.role == egui::accesskit::Role::TextInput && named(&c.label, "Width"));
    let cell = cell.min_by(|a, b| a.rect.left().total_cmp(&b.rect.left())).unwrap().rect;
    let why = p.spans.iter().find(|s| s.0.contains("At most ")).expect("the reason is drawn").1;
    assert!(why.top() >= cell.bottom() - 1.0 && why.top() < cell.bottom() + 20.0, "{cell:?} {why:?}");
    // another text in the cell is not refused any more
    w.size("Width", "1500mm");
    let p = w.frame(vec![]);
    assert!(!p.text.iter().any(|t| t.contains("At most ")), "{:?}", p.text);
    w.ok();
    assert!((w.width() - 1.5).abs() < 1e-9, "{}", w.width());
}

#[test]
fn pinned_windows_are_asked_about_before_the_sizes_are_written() {
    let mut w = Win::new();
    let other = w.beside(5.5);
    w.a.ed.model.pin(&[("opening", w.opening)]).unwrap();
    let step = w.a.ed.top_entry();
    open_params(&mut w.a);
    w.size("Width", "1500mm");
    w.ok();
    assert_eq!(w.a.ed.top_entry(), step, "nothing is written before the answer");
    w.press("Cancel");
    assert!(with(|s| s.params.is_some()), "back to the sizes");
    w.ok();
    w.press("Without pinned");
    assert!(with(|s| s.params.is_none()), "{}", w.said());
    assert!((w.width_of(w.opening) - 1.2).abs() < 1e-9 && (w.width_of(other) - 1.5).abs() < 1e-9);
    assert!(w.said().contains("Elements changed: 1") && w.said().contains("New type: "), "{}", w.said());
    w.a.ed.undo();
    assert!((w.width_of(other) - 1.2).abs() < 1e-9, "one step");

    open_params(&mut w.a);
    w.size("Width", "1500mm");
    w.ok();
    w.press("Change them too");
    assert!(with(|s| s.params.is_none()), "{}", w.said());
    assert!((w.width_of(w.opening) - 1.5).abs() < 1e-9 && (w.width_of(other) - 1.5).abs() < 1e-9);
    assert!(w.a.ed.model.is_pinned("opening", w.opening).unwrap(), "pinned as before");
    w.a.ed.undo();
    assert!((w.width_of(w.opening) - 1.2).abs() < 1e-9 && (w.width_of(other) - 1.2).abs() < 1e-9, "one step");
    assert!(w.a.ed.model.is_pinned("opening", w.opening).unwrap());
}

#[test]
fn a_bad_size_is_explained_under_its_cell_while_typed() {
    let mut w = Win::new();
    open_params(&mut w.a);
    w.size("Width", "2 +");
    let p = w.frame(vec![]);
    let why = param_editor::check_value(ddc_geom::component::Kind::Length, "2 +");
    let ddc_ui::widgets::formula::Check::Err { msg, .. } = why else { panic!("accepted") };
    let start: String = msg.chars().take(8).collect();
    assert!(p.text.iter().any(|t| t.starts_with(&start)), "{msg}: {:?}", p.text);
    // the field keeps the focus while the reason comes: more can be typed
    w.frame(vec![Event::Text(" 1500mm".into())]);
    let d = with(|s| s.params.clone()).unwrap();
    assert!(d.types.iter().any(|t| t.1.iter().any(|c| c == "2 + 1500mm")), "{:?}", d.types);
}
