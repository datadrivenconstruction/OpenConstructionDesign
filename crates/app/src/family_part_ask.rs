// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The two questions of editing a family from one instance, asked by hand the way the
//! assistant asks them (`family_part_set`): when the family has other instances, "all of them
//! or only this one as a new type"; when a part size is a parameter formula, "keep the formula
//! and change the parameter, or replace it with a number". The part sizes window lists the
//! sizes of a family with parameters (such a family does not open by parts in place).

use std::cell::RefCell;
use std::sync::Arc;

use ddc_model::{Driven, Error, Model, PartDim, PartDimInfo, PartScope};
use ddc_ui::widgets::Button;

use crate::editor::{Editor, OpFn};
use crate::family_make::t;
use crate::shell::EditorApp;
use crate::ui_kit::dialog::{Dialog, DialogSize};

/// The question waiting for the person.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Scope { users: usize },
    Driven { formula: String, params: String },
    /// A type parameter: the types that would all take the same value.
    Param { param: String, types: String },
}

/// What a change does after the answers so far: done, or one more question.
pub fn ask_of(e: &Error) -> Option<Ask> {
    match e {
        Error::SharedType { users, .. } => Some(Ask::Scope { users: *users }),
        Error::DrivenPart { params, formula, .. } => {
            Some(Ask::Driven { formula: formula.clone(), params: params.join(", ") })
        }
        Error::SharedParam { param, types, .. } => {
            Some(Ask::Param { param: param.clone(), types: types.join(", ") })
        }
        _ => None,
    }
}

/// One size change with the answers given so far, as one undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub inst: i64,
    pub dim: PartDim,
    pub value: f64,
    pub scope: PartScope,
    pub driven: Driven,
}

/// Runs the change: `Ok(None)` done, `Ok(Some(ask))` the next question, nothing written.
pub fn attempt(ed: &mut Editor, c: &Change) -> Result<Option<Ask>, Error> {
    let c2 = c.clone();
    let r = ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        m.family_part_set(c2.inst, &c2.dim, c2.value, &c2.scope, c2.driven).map(|_| ())
    })));
    match r {
        Ok(()) => Ok(None),
        Err(e) => ask_of(&e).map(Some).ok_or(e),
    }
}

/// The default name of the new type: the family name and a number not taken.
pub fn new_type_name(m: &Model, inst: i64) -> String {
    let fam = m
        .component(inst)
        .ok()
        .and_then(|s| m.sql().query_row("SELECT f.name FROM comp_family f JOIN comp_type t ON t.family=f.id WHERE t.id=?1", [s.ctype], |r| r.get::<_, String>(0)).ok())
        .unwrap_or_default();
    (2..)
        .map(|n| format!("{fam} {n}"))
        .find(|n| m.family_id(n).ok().flatten().is_none())
        .expect("a free name")
}

struct Win {
    inst: i64,
    rows: Vec<(PartDim, PartDimInfo, String)>,
    /// The change waiting for an answer, the question and the new type name field.
    pending: Option<(Change, Ask, String)>,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

/// Opens the part sizes of the family of `inst`.
pub fn open(a: &mut EditorApp, inst: i64) {
    match a.ed.model.family_part_dims(inst) {
        Ok(dims) => {
            let rows = dims.into_iter().map(|(d, i)| {
                let s = format!("{}", (i.value * 1000.0 * 1000.0).round() / 1000.0);
                (d, i, s)
            });
            let rows = rows.collect();
            WIN.with(|w| *w.borrow_mut() = Some(Win { inst, rows, pending: None }));
        }
        Err(e) => crate::constraints_ui::show(&mut a.ed, &e),
    }
}

fn go(a: &mut EditorApp, c: Change, name: String) {
    match attempt(&mut a.ed, &c) {
        Ok(None) => {
            a.ed.revision += 1;
            a.ed.status = Some(t("fam_part.done"));
            let inst = c.inst;
            WIN.with(|w| *w.borrow_mut() = None);
            open(a, inst);
        }
        Ok(Some(ask)) => WIN.with(|w| {
            if let Some(w) = w.borrow_mut().as_mut() {
                w.pending = Some((c, ask, name));
            }
        }),
        Err(e) => crate::constraints_ui::show(&mut a.ed, &e),
    }
}

/// The window and its question.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    if WIN.with(|w| w.borrow().is_none()) {
        return;
    }
    let th = &a.sh.theme;
    let mut act: Option<(Change, String)> = None;
    let mut close = false;
    WIN.with(|w| {
        let mut g = w.borrow_mut();
        let Some(win) = g.as_mut() else { return };
        let mut shown = true;
        let dlg = Dialog::new("fam_part", t("fam_part.title"), DialogSize::Tool).open(&mut shown).scroll_body();
        dlg.show(ctx, |ui| {
            if let Some((c, ask, name)) = win.pending.as_mut() {
                match ask {
                    Ask::Scope { users } => {
                        ui.label(crate::tr("fam_part.ask_scope", &[("n", &users.to_string())]));
                        if Button::primary(&t("fam_part.all")).show(ui, th).clicked() {
                            act = Some((Change { scope: PartScope::All, ..c.clone() }, name.clone()));
                        }
                        ui.horizontal(|ui| {
                            if Button::secondary(&t("fam_part.this_one")).show(ui, th).clicked() {
                                let scope = PartScope::ThisAsNewType(name.clone());
                                act = Some((Change { scope, ..c.clone() }, name.clone()));
                            }
                            ui.text_edit_singleline(name);
                        });
                    }
                    Ask::Param { param, types } => {
                        ui.label(crate::tr("fam_part.ask_param", &[("param", param.as_str()), ("types", types.as_str())]));
                        if Button::primary(&t("fam_part.this_type")).show(ui, th).clicked() {
                            act = Some((Change { scope: PartScope::ThisType, ..c.clone() }, name.clone()));
                        }
                        if Button::secondary(&t("fam_part.all_types")).show(ui, th).clicked() {
                            act = Some((Change { scope: PartScope::All, ..c.clone() }, name.clone()));
                        }
                        ui.horizontal(|ui| {
                            if Button::secondary(&t("fam_part.this_one")).show(ui, th).clicked() {
                                let scope = PartScope::ThisAsNewType(name.clone());
                                act = Some((Change { scope, ..c.clone() }, name.clone()));
                            }
                            ui.text_edit_singleline(name);
                        });
                    }
                    Ask::Driven { formula, params } => {
                        ui.label(crate::tr("fam_part.ask_driven", &[("formula", formula.as_str()), ("params", params.as_str())]));
                        if Button::primary(&t("fam_part.change_param")).show(ui, th).clicked() {
                            act = Some((Change { driven: Driven::ChangeParam, ..c.clone() }, name.clone()));
                        }
                        if Button::secondary(&t("fam_part.fix_number")).show(ui, th).clicked() {
                            act = Some((Change { driven: Driven::FixNumber, ..c.clone() }, name.clone()));
                        }
                    }
                }
                if Button::quiet(&t("fam_part.back")).show(ui, th).clicked() {
                    win.pending = None;
                }
                return;
            }
            egui::Grid::new("fam_part.rows").show(ui, |ui| {
                for (d, info, s) in &mut win.rows {
                    ui.label(format!("{} {}[{}], mm", d.solid, d.clause, d.arg));
                    ui.label(&info.text);
                    ui.text_edit_singleline(s);
                    if Button::secondary(&t("fam_part.apply")).show(ui, th).clicked() {
                        if let Ok(mm) = crate::units::parse_locale_number(s, crate::units::ui_decimal_mark()) {
                            let c = Change {
                                inst: win.inst,
                                dim: d.clone(),
                                value: mm / 1000.0,
                                scope: PartScope::Ask,
                                driven: Driven::Ask,
                            };
                            act = Some((c, String::new()));
                        }
                    }
                    ui.end_row();
                }
            });
            if Button::quiet(&t("fam_part.close")).show(ui, th).clicked() {
                close = true;
            }
        });
        close |= !shown;
    });
    if close {
        WIN.with(|w| *w.borrow_mut() = None);
    }
    if let Some((c, mut name)) = act {
        if name.is_empty() {
            name = new_type_name(&a.ed.model, c.inst);
        }
        go(a, c, name);
    }
}

/// The window over two shelves: the list (0), the scope question (1), the formula question
/// (2), the type parameter question (3).
#[cfg(test)]
pub(crate) fn test_open(a: &mut EditorApp, question: usize) {
    let inst = tests::shelves(&mut a.ed).1;
    open(a, inst);
    let c = match question {
        0 => return,
        1 => tests::change(inst, "Top", "z", 1, 0.45),
        2 => tests::change(inst, "Body", "rect", 2, 0.8),
        _ => Change { driven: Driven::ChangeParam, ..tests::change(inst, "Body", "rect", 2, 0.8) },
    };
    let name = new_type_name(&a.ed.model, inst);
    go(a, c, name);
}

#[cfg(test)]
#[path = "family_part_ask_tests.rs"]
mod tests;
