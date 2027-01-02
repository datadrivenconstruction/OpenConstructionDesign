// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edit a family in place, without leaving the model. Editing puts the parts of the instance into
//! the model and hides the instance; the ordinary tools edit the parts; Finish puts them back and
//! rebuilds every instance in one undo step, Cancel steps back to where editing began.
//! The family editor window stays: the bar's "Advanced editor" opens it on the same family.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};

use ddc_model::{Error, InPlace, Model, PartScope};
use ddc_ui::widgets::Button;

use crate::editor::{OpFn, Sel};
use crate::family_part_ask::{button, name_off, this_one};
use crate::family_make::{refs, t};
use crate::isolate::TempMode;
use crate::shell::EditorApp;

struct Editing {
    ses: InPlace,
    /// Family name, for the unsaved-work question.
    name: String,
    /// Editor undo depth before the session: Cancel undoes down to it.
    depth: usize,
    /// Temporary hide/isolate before the session; it comes back when the session ends.
    temp: TempMode,
    /// The family has other instances: Finish waits for "all or only this one as a new type",
    /// with the new type name field.
    ask: Option<(usize, String)>,
    /// Came back from a recovery copy: its steps are in the journal, not in the editor's history.
    restored: bool,
}

/// The open edit as plain data, for the recovery copy.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct KeptEdit {
    family: i64,
    inst: i64,
    mark: i64,
    members: Vec<(String, i64)>,
    top: Vec<(String, i64)>,
}

thread_local! {
    static STATE: RefCell<Option<Editing>> = const { RefCell::new(None) };
    /// The last Finish went through: what a waiting New, Open or Close asks.
    static FINISHED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn editing() -> bool {
    STATE.with(|s| s.borrow().is_some())
}

/// Tells one open edit from another.
pub(crate) fn session_key() -> Option<(i64, i64)> {
    STATE.with(|s| s.borrow().as_ref().map(|e| (e.ses.inst, e.ses.mark)))
}

pub(crate) fn kept() -> Option<KeptEdit> {
    let named = |v: &[(&'static str, i64)]| v.iter().map(|(k, id)| (k.to_string(), *id)).collect();
    STATE.with(|s| {
        s.borrow().as_ref().map(|e| KeptEdit {
            family: e.ses.family,
            inst: e.ses.inst,
            mark: e.ses.mark,
            members: named(&e.ses.members),
            top: named(&e.ses.top),
        })
    })
}

/// Goes on with the edit a recovery copy was taken in.
pub(crate) fn resume(a: &mut EditorApp, k: KeptEdit) {
    match a.ed.model.family_edit_resume(k.family, k.inst, k.mark, &k.members, &k.top) {
        Ok(Some(ses)) => {
            enter(a, ses, 0, true);
            // a part deleted while editing is no element any more; Finish finds the others itself
            a.ed.selection.clear();
        }
        Ok(None) => {}
        Err(e) => crate::constraints_ui::show(&mut a.ed, &e),
    }
}

fn edit(a: &mut EditorApp) {
    if editing() {
        a.ed.status = Some(t("fam_inplace.already"));
        return;
    }
    let list: Vec<i64> = crate::clip_tools::items(a)
        .into_iter()
        // a door or window stands for the family in it
        .filter_map(|(k, id)| crate::editor::family_swap::comp_of(&a.ed.model, &k, id))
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
        // a family with parameters or drawn solids is edited by its part sizes
        if matches!(&e, Error::Invalid(m) if m.contains("open it in the Advanced editor")) {
            crate::family_part_ask::open(a, inst);
            return;
        }
        crate::constraints_ui::show(&mut a.ed, &e);
        return;
    }
    let Some(ses) = out.lock().ok().and_then(|mut g| g.take()) else {
        return;
    };
    enter(a, ses, depth, false);
}

/// The parts are in the model: the instance hides and the bar shows.
fn enter(a: &mut EditorApp, ses: InPlace, depth: usize, restored: bool) {
    let temp = a.plan.b.vis.temp_mode();
    a.plan.b.vis.hide(&[Sel::Comp(ses.inst)]);
    a.ed.selection = ses
        .members
        .iter()
        .filter_map(|(k, id)| crate::clip_tools::sel_of(k, *id))
        .collect();
    a.view.e3.sel.clear();
    a.ed.revision += 1;
    a.ed.status = Some(t("fam_inplace.edit_hint"));
    let name = a.ed.model.family(ses.family).map(|f| f.name).unwrap_or_default();
    STATE.with(|s| *s.borrow_mut() = Some(Editing { ses, name, depth, temp, ask: None, restored }));
}

/// An open edit is unsaved work like any draft: New, Open and Close ask about it.
pub(crate) fn draft_name() -> Option<String> {
    STATE.with(|s| s.borrow().as_ref().map(|e| e.name.clone()))
}

/// The question's Save: finishes the edit. False keeps it open (refused, or the bar now asks
/// whether all instances change).
pub(crate) fn save_draft(a: &mut EditorApp) -> bool {
    FINISHED.set(false);
    if editing() {
        finish(a);
    }
    !editing()
}

/// Whether that Finish went through (false after "back", Cancel, a swap or an error).
pub(crate) fn finished() -> bool {
    FINISHED.get()
}

/// The bar is waiting for "all instances or only this one".
pub(crate) fn asks_scope() -> bool {
    STATE.with(|s| s.borrow().as_ref().is_some_and(|e| e.ask.is_some()))
}

/// The question's Discard: the model goes back to where the edit began.
pub(crate) fn discard(a: &mut EditorApp) {
    if editing() {
        cancel(a);
    }
}

/// Another model is in: the session held ids of the old one, so nothing of it is applied.
pub(crate) fn swapped(a: &mut EditorApp) {
    if let Some(e) = STATE.with(|s| s.borrow_mut().take()) {
        a.plan.b.vis.set_temp_mode(e.temp);
    }
}

#[cfg(test)]
pub(crate) fn begin_for_test(a: &mut EditorApp, inst: i64) -> Vec<(&'static str, i64)> {
    a.ed.selection = vec![Sel::Comp(inst)];
    edit(a);
    STATE.with(|s| s.borrow().as_ref().map(|e| e.ses.members.clone())).unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn finish_for_test(a: &mut EditorApp) {
    finish(a);
}

/// Ends the session: the instance shows again.
fn end(a: &mut EditorApp) -> Option<Editing> {
    let e = STATE.with(|s| s.borrow_mut().take())?;
    a.plan.b.vis.set_temp_mode(e.temp.clone());
    a.ed.selection.clear();
    a.view.e3.sel.clear();
    a.ed.revision += 1;
    Some(e)
}

fn finish(a: &mut EditorApp) {
    finish_as(a, PartScope::Ask);
}

/// Finish with the person's answer; `Ask` raises the question when other instances would change.
fn finish_as(a: &mut EditorApp, scope: PartScope) {
    let Some(ses) = STATE.with(|s| s.borrow().as_ref().map(|e| e.ses.clone())) else {
        a.ed.status = Some(t("fam_inplace.not_editing"));
        return;
    };
    // selected elements join the parts; parts drawn while editing join without selecting
    let extra = crate::clip_tools::items(a);
    match finish_op(&mut a.ed, &ses, &extra, &scope) {
        Err(Error::SharedType { users, .. }) => {
            let name = crate::family_part_ask::new_type_name(&a.ed.model, ses.inst);
            STATE.with(|s| {
                if let Some(e) = s.borrow_mut().as_mut() {
                    e.ask = Some((users, name));
                }
            });
        }
        Ok(()) => {
            FINISHED.set(true);
            if let Some(e) = end(a) {
                a.ed.selection = vec![a.ed.whole(Sel::Comp(e.ses.inst))];
            }
            a.ed.status = Some(t("fam_inplace.updated"));
        }
        Err(e) => crate::constraints_ui::show(&mut a.ed, &e),
    }
}

/// The finishing step itself: one undo step, or `Error::SharedType` for the question.
pub(crate) fn finish_op(
    ed: &mut crate::editor::Editor,
    ses: &InPlace,
    extra: &[(String, i64)],
    scope: &PartScope,
) -> Result<(), Error> {
    let (ses, extra, scope) = (ses.clone(), extra.to_vec(), scope.clone());
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        m.family_edit_finish_as(&ses, &refs(&extra), &scope).map(|_| ())
    })))
}

/// Undoes every step of the session; the family and its instances are as before.
fn cancel(a: &mut EditorApp) -> bool {
    let from = STATE.with(|s| s.borrow().as_ref().filter(|e| e.restored).map(|e| e.ses.mark));
    if let Some(mark) = from {
        if let Err(e) = a.ed.back_to_op(mark) {
            crate::constraints_ui::show(&mut a.ed, &e);
            return false;
        }
    }
    let Some(e) = end(a) else {
        a.ed.status = Some(t("fam_inplace.not_editing"));
        return false;
    };
    while !e.restored && a.ed.undo_depth() > e.depth {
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

/// The person's answer to "all instances or only this one"; `Ask` is "back".
pub(crate) fn reply_scope(a: &mut EditorApp, scope: PartScope) {
    STATE.with(|s| {
        if let Some(e) = s.borrow_mut().as_mut() {
            e.ask = None;
        }
    });
    if scope != PartScope::Ask {
        finish_as(a, scope);
    }
}

/// The bar shown while a family is edited in place: Finish, Cancel, Advanced editor.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    if !editing() {
        return;
    }
    let mut act: Option<fn(&mut EditorApp)> = None;
    let mut answer: Option<PartScope> = None;
    let th = &a.sh.theme;
    let ask = STATE.with(|s| s.borrow().as_ref().and_then(|e| e.ask.clone().map(|q| (e.ses.inst, q))));
    if let Some((inst, (users, mut name))) = ask {
        egui::Area::new(egui::Id::new("fam_inplace.ask"))
            .anchor(egui::Align2::CENTER_TOP, [0.0, 96.0])
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label(crate::tr("fam_part.ask_scope", &[("n", &users.to_string())]));
                    let (all, tip) = (t("fam_part.all"), t("fam_part.tip_all"));
                    if button(ui, th, Button::primary(&all), &tip, None) {
                        answer = Some(PartScope::All);
                    }
                    if this_one(ui, th, name_off(&a.ed.model, inst, false, &name), &mut name) {
                        answer = Some(PartScope::ThisAsNewType(name.clone()));
                    }
                    if button(ui, th, Button::quiet(&t("fam_part.back")), &t("fam_part.tip_back"), None) {
                        answer = Some(PartScope::Ask);
                    }
                });
            });
        STATE.with(|s| {
            if let Some(e) = s.borrow_mut().as_mut() {
                e.ask = Some((users, name));
            }
        });
        if let Some(scope) = answer {
            reply_scope(a, scope);
        }
        return;
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_geom::component::gen::{window, WindowKind};

    /// In 3D a click on a window gives its opening: from there one sees the family's values and
    /// opens the family.
    #[test]
    fn a_window_leads_to_the_family_in_it() {
        let (ed, opening, comp) = crate::edit3d::pick::tests::family_window(&window(WindowKind::Fixed));
        let m = &ed.model;
        let f = m.family(crate::fam_params_ui::family_of(m, comp).unwrap()).unwrap();
        let s = m.component(comp).unwrap();
        let shown = crate::fam_params_ui::shown(&f, "Width", &m.comp_type_values(s.ctype).unwrap(), &s.values);
        let width: f64 = ed.model.sql().query_row("SELECT width FROM opening WHERE id=?1", [opening], |r| r.get(0)).unwrap();
        assert!(shown.starts_with(&format!("{:.0}", width * 1000.0)), "{shown}");
        let mut a = EditorApp::new(ed, None, "test".into());
        a.ed.selection = vec![Sel::Opening(opening)];
        a.ed.status = None;
        edit(&mut a);
        let open = STATE.with(|s| s.borrow().as_ref().map(|e| e.ses.inst)).or_else(crate::family_part_ask::shown);
        assert_eq!(open, Some(comp), "{:?}", a.ed.status);
    }
}
