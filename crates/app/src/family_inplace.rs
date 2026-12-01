// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edit a family in place, without leaving the model. Editing puts the parts of the instance into
//! the model and hides the instance; the ordinary tools edit the parts; Finish puts them back and
//! rebuilds every instance in one undo step, Cancel steps back to where editing began.
//! The family editor window stays: the bar's "Advanced editor" opens it on the same family.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use ddc_model::{InPlace, Model};
use ddc_ui::widgets::Button;

use crate::editor::{OpFn, Sel};
use crate::family_make::{refs, t};
use crate::isolate::Temp;
use crate::shell::EditorApp;

struct Editing {
    ses: InPlace,
    /// Editor undo depth before the session: Cancel undoes down to it.
    depth: usize,
    /// Temporary hide/isolate before the session; it comes back when the session ends.
    temp: Temp,
}

thread_local! {
    static STATE: RefCell<Option<Editing>> = const { RefCell::new(None) };
}

fn editing() -> bool {
    STATE.with(|s| s.borrow().is_some())
}

fn edit(a: &mut EditorApp) {
    if editing() {
        a.ed.status = Some(t("fam_inplace.already"));
        return;
    }
    let list: Vec<i64> = crate::clip_tools::items(a)
        .into_iter()
        .filter(|x| x.0 == "comp")
        .map(|x| x.1)
        .collect();
    let [inst] = list.as_slice() else {
        a.ed.status = Some(t("fam_inplace.one_instance"));
        return;
    };
    let inst = *inst;
    let depth = a.ed.undo_depth();
    let out = Arc::new(Mutex::new(None));
    let o = out.clone();
    let r = a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        let s = m.family_edit_begin(inst)?;
        if let Ok(mut g) = o.lock() {
            *g = Some(s);
        }
        Ok(())
    })));
    if let Err(e) = r {
        crate::constraints_ui::show(&mut a.ed, &e);
        return;
    }
    let Some(ses) = out.lock().ok().and_then(|mut g| g.take()) else {
        return;
    };
    let temp = a.plan.b.vis.temp.clone();
    a.plan.b.vis.hide(&[Sel::Comp(inst)]);
    a.ed.selection = ses
        .members
        .iter()
        .filter_map(|(k, id)| crate::clip_tools::sel_of(k, *id))
        .collect();
    a.view.e3.sel.clear();
    a.ed.revision += 1;
    let hint = if ses.parametric { "fam_inplace.edit_hint_param" } else { "fam_inplace.edit_hint" };
    a.ed.status = Some(t(hint));
    STATE.with(|s| *s.borrow_mut() = Some(Editing { ses, depth, temp }));
}

/// Ends the session: the instance shows again.
fn end(a: &mut EditorApp) -> Option<Editing> {
    let e = STATE.with(|s| s.borrow_mut().take())?;
    a.plan.b.vis.temp = e.temp.clone();
    a.ed.selection.clear();
    a.view.e3.sel.clear();
    a.ed.revision += 1;
    Some(e)
}

fn finish(a: &mut EditorApp) {
    let Some(ses) = STATE.with(|s| s.borrow().as_ref().map(|e| e.ses.clone())) else {
        a.ed.status = Some(t("fam_inplace.not_editing"));
        return;
    };
    // selected elements join the parts; parts drawn while editing join without selecting
    let extra = crate::clip_tools::items(a);
    let lits = Arc::new(Mutex::new(Vec::<String>::new()));
    let l2 = lits.clone();
    let r = a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        let (_, names) = m.family_edit_finish_report(&ses, &refs(&extra))?;
        if let Ok(mut g) = l2.lock() {
            *g = names;
        }
        Ok(())
    })));
    match r {
        Ok(()) => {
            if let Some(e) = end(a) {
                a.ed.selection = vec![Sel::Comp(e.ses.inst)];
            }
            let names = lits.lock().map(|g| g.join(", ")).unwrap_or_default();
            a.ed.status = Some(if names.is_empty() {
                t("fam_inplace.updated")
            } else {
                crate::tr("fam_inplace.updated_literals", &[("names", names.as_str())])
            });
        }
        Err(e) => crate::constraints_ui::show(&mut a.ed, &e),
    }
}

/// Undoes every step of the session; the family and its instances are as before.
fn cancel(a: &mut EditorApp) -> bool {
    let Some(e) = end(a) else {
        a.ed.status = Some(t("fam_inplace.not_editing"));
        return false;
    };
    while a.ed.undo_depth() > e.depth {
        let before = a.ed.undo_depth();
        a.ed.undo();
        if a.ed.undo_depth() >= before {
            break;
        }
    }
    a.ed.status = Some(t("fam_inplace.cancelled"));
    true
}

/// Leaves editing in place and opens the family in the family editor.
fn advanced(a: &mut EditorApp) {
    let fam = STATE.with(|s| s.borrow().as_ref().map(|e| e.ses.family));
    let Some(fam) = fam else {
        a.ed.status = Some(t("fam_inplace.not_editing"));
        return;
    };
    if cancel(a) {
        crate::family_editor::open_family(a, fam);
    }
}

pub fn register(app: &mut EditorApp) {
    app.register_command("mod.family_edit", edit);
    app.register_command("mod.family_finish", finish);
    app.register_command("mod.family_cancel", |a| {
        cancel(a);
    });
}

/// The bar shown while a family is edited in place: Finish, Cancel, Advanced editor.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    if !editing() {
        return;
    }
    let mut act: Option<fn(&mut EditorApp)> = None;
    let th = &a.sh.theme;
    egui::Area::new(egui::Id::new("fam_inplace.bar"))
        .anchor(egui::Align2::CENTER_TOP, [0.0, 96.0])
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(t("fam_inplace.bar_title"));
                    if Button::primary(&t("cmd.mod.family_finish"))
                        .show(ui, th)
                        .clicked()
                    {
                        act = Some(finish);
                    }
                    if Button::secondary(&t("cmd.mod.family_cancel"))
                        .show(ui, th)
                        .clicked()
                    {
                        act = Some(|a| {
                            cancel(a);
                        });
                    }
                    if Button::quiet(&t("fam_inplace.advanced"))
                        .show(ui, th)
                        .clicked()
                    {
                        act = Some(advanced);
                    }
                });
            });
        });
    if let Some(f) = act {
        f(a);
    }
}
