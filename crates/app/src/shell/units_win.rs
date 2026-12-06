// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Project units dialog: the length unit of the whole project, with a sample of how lengths,
//! areas and volumes will read. The choice is a draft: Cancel, Esc or the close button leave the
//! project as it was; OK applies it as one undo step. Decimals stay in Settings.

use crate::editor::Editor;
use crate::shell::EditorApp;
use crate::ui_kit as kit;
use crate::units::Units;
use ddc_ui::theme::space;
use ddc_ui::{widgets, Catalog};
use std::cell::RefCell;

#[derive(Default)]
pub struct Win {
    pub open: bool,
    /// Units the person picked, applied only by OK.
    pub draft: Units,
}

/// What the footer buttons did in a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    Keep,
    Cancel,
    Ok,
}

thread_local! {
    static WIN: RefCell<Win> = RefCell::new(Win::default());
}

/// Opens the dialog on the project's current units.
pub fn open(ed: &Editor) {
    WIN.with(|w| *w.borrow_mut() = Win { open: true, draft: ed.tool.units });
}

pub fn is_open() -> bool {
    WIN.with(|w| w.borrow().open)
}

/// Sample line in units `u` and the catalog's language: a length, an area and a volume.
pub fn sample(cat: &Catalog, u: Units) -> String {
    let (a, v) = crate::units::precision();
    let len = crate::units::display_length_lang(3.0, u, cat.lang);
    let area = crate::units::fmt_area_lang(12.5, u, a, false, cat.lang);
    let vol = crate::units::fmt_volume_lang(1.5, u, v, cat.lang);
    cat.tf("units_win.sample", &[("len", &len), ("area", &area), ("vol", &vol)])
}

/// Dialog body: the unit choice, its sample and the footer. Only the draft changes here.
pub fn body(ui: &mut egui::Ui, w: &mut Win, cat: &Catalog) -> Out {
    let th = ddc_ui::theme::of(ui.ctx());
    ui.add(egui::Label::new(cat.t("units_win.hint")).wrap());
    ui.add_space(space::SM);
    kit::section_title(ui, cat.t("settings.units"));
    let labels = [cat.t("settings.units.metric"), cat.t("settings.units.imperial")];
    let items: Vec<&str> = labels.iter().map(String::as_str).collect();
    let sel = usize::from(w.draft == Units::Imperial);
    if let Some(i) = widgets::segmented(ui, &th, &items, sel) {
        w.draft = if i == 1 { Units::Imperial } else { Units::Metric };
    }
    ui.add_space(space::XS);
    ui.add(egui::Label::new(sample(cat, w.draft)).wrap());
    let mut out = Out::Keep;
    kit::dialog_footer(ui, |ui| {
        if kit::primary_action(ui, cat.t("units_win.ok"), None) {
            out = Out::Ok;
        }
        if kit::cancel_button(ui, cat.t("dlg.cancel")).clicked() {
            out = Out::Cancel;
        }
    });
    out
}

/// Ends the dialog: OK puts the draft on the project (one undo step, nothing when unchanged).
/// True when the project units changed.
pub fn finish(ed: &mut Editor, w: &mut Win, out: Out) -> bool {
    if out == Out::Keep {
        return false;
    }
    w.open = false;
    out == Out::Ok && ed.set_project_units(w.draft)
}

/// Called every frame while the dialog is open.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    let mut w = WIN.with(|w| std::mem::take(&mut *w.borrow_mut()));
    if !w.open {
        return;
    }
    let mut open = true;
    let mut out = Out::Keep;
    kit::Dialog::new("units_win", a.sh.cat.t("units_win.title"), kit::DialogSize::Tool)
        .open(&mut open)
        .show(ctx, |ui| {
            out = body(ui, &mut w, &a.sh.cat);
        });
    if !open && out == Out::Keep {
        out = Out::Cancel;
    }
    if finish(&mut a.ed, &mut w, out) {
        let msg = a.sh.cat.t(match w.draft {
            Units::Metric => "cmd_buttons.units.metric",
            Units::Imperial => "cmd_buttons.units.imperial",
        });
        a.ed.status = Some(msg);
    }
    WIN.with(|s| *s.borrow_mut() = w);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::Lang;

    fn ed() -> Editor {
        let mut e = Editor::new_in_memory().unwrap();
        e.set_units(Units::Metric);
        e
    }

    #[test]
    fn cancel_leaves_the_project_unchanged() {
        let mut e = ed();
        let steps = e.undo_len();
        let mut w = Win { open: true, draft: Units::Imperial };
        assert!(!finish(&mut e, &mut w, Out::Keep), "an open dialog changes nothing");
        assert_eq!(e.tool.units, Units::Metric);
        assert!(w.open);
        assert!(!finish(&mut e, &mut w, Out::Cancel));
        assert!(!w.open);
        assert_eq!((e.tool.units, crate::units::active_units()), (Units::Metric, Units::Metric));
        assert_eq!(e.undo_len(), steps, "cancel writes no step");
    }

    #[test]
    fn ok_applies_the_units_as_one_undo_step() {
        let mut e = ed();
        let steps = e.undo_len();
        let mut w = Win { open: true, draft: Units::Imperial };
        assert!(finish(&mut e, &mut w, Out::Ok));
        assert_eq!((e.tool.units, crate::units::active_units()), (Units::Imperial, Units::Imperial));
        assert_eq!(e.undo_len(), steps + 1);
        assert_eq!(e.next_label(true), Some(crate::tr("hist.units", &[]).to_lowercase()));
        e.undo();
        assert_eq!((e.tool.units, crate::units::active_units()), (Units::Metric, Units::Metric));
        e.redo();
        assert_eq!(e.tool.units, Units::Imperial);
        // the units the project already has add no step
        let mut w = Win { open: true, draft: Units::Imperial };
        assert!(!finish(&mut e, &mut w, Out::Ok));
        assert_eq!(e.undo_len(), steps + 1);
        e.set_units(Units::Metric);
    }

    #[test]
    fn the_body_draws_only_the_draft_in_every_shown_language() {
        for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
            let cat = Catalog::new(lang);
            for k in ["units_win.title", "units_win.hint", "units_win.sample", "units_win.ok", "hist.units"] {
                assert_ne!(cat.t(k), k, "{lang:?} {k}");
            }
            let s = sample(&cat, Units::Imperial);
            assert!(s.contains("ft"), "{lang:?} {s}");
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let mut w = Win { open: true, draft: Units::Metric };
            let mut out = Out::Ok;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| out = body(ui, &mut w, &cat));
            });
            assert_eq!((out, w.draft), (Out::Keep, Units::Metric), "{lang:?}");
        }
    }
}
