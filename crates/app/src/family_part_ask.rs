// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The two questions of editing a family from one instance, asked by hand the way the
//! assistant asks them (`elem_set` of a part size): when the family has other instances, "all of them
//! or only this one as a new type"; when a part size is a parameter formula, "keep the formula
//! and change the parameter, or replace it with a number". The part sizes window lists the
//! sizes of a family with parameters (such a family does not open by parts in place).

use std::cell::RefCell;
use std::sync::Arc;

use ddc_model::{Driven, Error, Model, PartDim, PartDimInfo, PartScope};
use ddc_ui::widgets::Button;

use ddc_ui::theme::{Role, Theme};

use crate::editor::{Editor, OpFn};
use crate::family_make::t;
use crate::shell::EditorApp;
use crate::ui_kit::dialog::{Dialog, DialogSize};
use crate::units::{edit_length_mark, parse_typed_signed, typed_error_text, ui_decimal_mark, DecimalMark, Units};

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

/// One size in the list: its text as first shown and as typed.
struct Row {
    dim: PartDim,
    info: PartDimInfo,
    shown: String,
    typed: String,
}

struct Win {
    inst: i64,
    rows: Vec<Row>,
    /// Project units, decimal mark and model revision the rows were written in.
    made: Made,
    /// The change waiting for an answer, the question and the new type name field.
    pending: Option<(Change, Ask, String)>,
}

type Made = (Units, DecimalMark, u64);

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

fn made(ed: &Editor) -> Made {
    (ed.tool.units, ui_decimal_mark(), ed.revision)
}

/// The typed size in metres; `None` while the text is the one shown, the reason when it is
/// not a length. The same reading as every length field: project units, signs and units allowed.
pub(crate) fn typed_size(shown: &str, typed: &str, u: Units, mark: DecimalMark) -> Result<Option<f64>, String> {
    if typed.trim() == shown.trim() {
        return Ok(None);
    }
    parse_typed_signed(typed, u, mark).map(Some).map_err(|e| typed_error_text(&e, typed, crate::ui_is_ru()))
}

/// Why `name` cannot be the new type; `by_type`: a type of the same family, else a family.
pub(crate) fn name_off(m: &Model, inst: i64, by_type: bool, name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return Some(t("fam_part.name_empty"));
    }
    let taken = if by_type {
        m.component(inst)
            .ok()
            .and_then(|s| {
                let q = "SELECT count(*) FROM comp_type WHERE name=?2 AND family=(SELECT family FROM comp_type WHERE id=?1)";
                m.sql().query_row(q, (s.ctype, name), |r| r.get::<_, i64>(0)).ok()
            })
            .is_some_and(|n| n > 0)
    } else {
        m.family_id(name).ok().flatten().is_some()
    };
    taken.then(|| t("fam_part.name_taken"))
}

/// A button with a hover hint; `off` is the reason while it cannot be pressed.
pub(crate) fn button(ui: &mut egui::Ui, th: &Theme, b: Button<'_>, tip: &str, off: Option<&str>) -> bool {
    ui.add_enabled_ui(off.is_none(), |ui| b.tooltip(off.unwrap_or(tip), "").show(ui, th).clicked()).inner
}

/// Text over several lines, in the reading order of its language.
pub(crate) fn line(ui: &mut egui::Ui, th: &Theme, text: &str) {
    let ink = th.sem().text_primary;
    ddc_ui::widgets::text::state_label(ui, text, th.font(Role::Body), ink);
}

fn error_line(ui: &mut egui::Ui, th: &Theme, text: &str) {
    let ink = ui.visuals().error_fg_color;
    ddc_ui::widgets::text::state_label(ui, text, th.font(Role::Body), ink);
}

/// "Only this one, as a new type" with the name field; true when it is pressed.
pub(crate) fn this_one(ui: &mut egui::Ui, th: &Theme, off: Option<String>, name: &mut String) -> bool {
    let (label, tip) = (t("fam_part.this_one"), t("fam_part.tip_this_one"));
    let hit = ui
        .horizontal_wrapped(|ui| {
            let hit = button(ui, th, Button::secondary(&label), &tip, off.as_deref());
            ui.text_edit_singleline(name);
            hit
        })
        .inner;
    if let Some(why) = &off {
        error_line(ui, th, why);
    }
    hit
}

fn rows_of(ed: &Editor, inst: i64) -> Result<Vec<Row>, Error> {
    let (u, mark, _) = made(ed);
    let dims = ed.model.family_part_dims(inst)?;
    Ok(dims
        .into_iter()
        .map(|(dim, info)| {
            let shown = edit_length_mark(info.value, u, mark);
            Row { dim, info, typed: shown.clone(), shown }
        })
        .collect())
}

/// Opens the part sizes of the family of `inst`.
pub fn open(a: &mut EditorApp, inst: i64) {
    match rows_of(&a.ed, inst) {
        Ok(rows) => {
            let made = made(&a.ed);
            WIN.with(|w| *w.borrow_mut() = Some(Win { inst, rows, made, pending: None }));
        }
        Err(e) => crate::constraints_ui::show(&mut a.ed, &e),
    }
}

/// Follows undo, other edits and new units; a size being typed keeps its text while its units
/// stay. The window closes when its element is gone.
fn follow(a: &EditorApp) {
    let now = made(&a.ed);
    WIN.with(|w| {
        let mut g = w.borrow_mut();
        let Some(win) = g.as_mut().filter(|w| w.made != now) else { return };
        let Ok(mut rows) = rows_of(&a.ed, win.inst) else {
            *g = None;
            return;
        };
        if (win.made.0, win.made.1) == (now.0, now.1) {
            for r in &mut rows {
                let old = win.rows.iter().find(|o| o.dim == r.dim && o.typed != o.shown);
                if let Some(o) = old {
                    r.typed = o.typed.clone();
                }
            }
        }
        (win.rows, win.made) = (rows, now);
    });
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
    follow(a);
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
                        line(ui, th, &crate::tr("fam_part.ask_scope", &[("n", &users.to_string())]));
                        if button(ui, th, Button::primary(&t("fam_part.all")), &t("fam_part.tip_all"), None) {
                            act = Some((Change { scope: PartScope::All, ..c.clone() }, name.clone()));
                        }
                        let off = name_off(&a.ed.model, c.inst, false, name);
                        if this_one(ui, th, off, name) {
                            let scope = PartScope::ThisAsNewType(name.clone());
                            act = Some((Change { scope, ..c.clone() }, name.clone()));
                        }
                    }
                    Ask::Param { param, types } => {
                        line(ui, th, &crate::tr("fam_part.ask_param", &[("param", param.as_str()), ("types", types.as_str())]));
                        if button(ui, th, Button::primary(&t("fam_part.this_type")), &t("fam_part.tip_this_type"), None) {
                            act = Some((Change { scope: PartScope::ThisType, ..c.clone() }, name.clone()));
                        }
                        if button(ui, th, Button::secondary(&t("fam_part.all_types")), &t("fam_part.tip_all_types"), None) {
                            act = Some((Change { scope: PartScope::All, ..c.clone() }, name.clone()));
                        }
                        let off = name_off(&a.ed.model, c.inst, true, name);
                        if this_one(ui, th, off, name) {
                            let scope = PartScope::ThisAsNewType(name.clone());
                            act = Some((Change { scope, ..c.clone() }, name.clone()));
                        }
                    }
                    Ask::Driven { formula, params } => {
                        line(ui, th, &crate::tr("fam_part.ask_driven", &[("formula", formula.as_str()), ("params", params.as_str())]));
                        // one number cannot be shared out between two parameters
                        let off = params.contains(", ").then(|| t("fam_part.many_params"));
                        let b = t("fam_part.change_param");
                        if button(ui, th, Button::primary(&b), &t("fam_part.tip_change_param"), off.as_deref()) {
                            act = Some((Change { driven: Driven::ChangeParam, ..c.clone() }, name.clone()));
                        }
                        if button(ui, th, Button::secondary(&t("fam_part.fix_number")), &t("fam_part.tip_fix_number"), None) {
                            act = Some((Change { driven: Driven::FixNumber, ..c.clone() }, name.clone()));
                        }
                    }
                }
                if button(ui, th, Button::quiet(&t("fam_part.back")), &t("fam_part.tip_back"), None) {
                    win.pending = None;
                }
                return;
            }
            let (u, mark, _) = win.made;
            if win.rows.is_empty() {
                line(ui, th, &t("fam_part.none"));
            }
            egui::Grid::new("fam_part.rows").num_columns(4).show(ui, |ui| {
                for r in &mut win.rows {
                    ui.label(r.dim.to_string());
                    ui.label(&r.info.text);
                    let size = typed_size(&r.shown, &r.typed, u, mark);
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut r.typed).desired_width(110.0));
                        ui.label(ddc_ui::rtl::display(crate::units::unit_label(u)).into_owned());
                    });
                    let off = match &size {
                        Ok(Some(_)) => None,
                        Ok(None) => Some(t("fam_part.no_change")),
                        Err(why) => Some(why.clone()),
                    };
                    let (label, tip) = (t("fam_part.apply"), t("fam_part.tip_apply"));
                    let hit = button(ui, th, Button::secondary(&label), &tip, off.as_deref());
                    if let (true, Ok(Some(value))) = (hit, &size) {
                        let c = Change {
                            inst: win.inst,
                            dim: r.dim.clone(),
                            value: *value,
                            scope: PartScope::Ask,
                            driven: Driven::Ask,
                        };
                        act = Some((c, String::new()));
                    }
                    ui.end_row();
                }
            });
            for r in &win.rows {
                if let Err(why) = typed_size(&r.shown, &r.typed, u, mark) {
                    error_line(ui, th, &format!("{}: {why}", r.dim));
                }
            }
            if button(ui, th, Button::quiet(&t("fam_part.close")), &t("fam_part.tip_close"), None) {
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

/// Throw-away: the states of the window for pictures.
pub fn demo(a: &mut EditorApp, n: usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static K: AtomicUsize = AtomicUsize::new(0);
    let k = K.fetch_add(1, Ordering::Relaxed);
    WIN.with(|w| *w.borrow_mut() = None);
    let fam_name = format!("Shelf {}", 10 + k * 10);
    let par = if n == 7 { "" } else { "param W length type 600mm
type \"A\" W=600mm
" };
    let w = if n == 7 { "600mm" } else { "W" };
    let ty = if n == 7 { "type \"A\"
" } else { "" };
    let def = format!("ddcf 2
family {fam_name}
category furniture
host floor
{par}{ty}extrude Body rect(0, 0, {w}, 300mm) z(0, 400mm) show(3d, elev)
extrude Top rect(0, 0, {w}, 300mm) z(400mm, 420mm) show(3d, elev)
");
    let lv = a.ed.level;
    let m = &mut a.ed.model;
    let Ok(fam) = m.load_family(&def) else { return };
    let ct = m.comp_types(fam).unwrap()[0].0;
    let i = m.add_component(&ddc_model::CompSpec::at(lv, ct, k as f64, 0.0)).unwrap();
    m.add_component(&ddc_model::CompSpec::at(lv, ct, k as f64 + 3.0, 0.0)).unwrap();
    a.ed.revision += 1;
    a.ed.tool.units = if n == 6 { Units::Imperial } else { Units::Metric };
    if n == 7 {
        let cat = ddc_geom::component::Category::Furniture;
        let (_, s) = a.ed.model.family_capture("Set", cat, &[("comp", i)]).unwrap();
        let sct = a.ed.model.component(s).unwrap().ctype;
        a.ed.model.add_component(&ddc_model::CompSpec::at(lv, sct, 20.0, 0.0)).unwrap();
        a.ed.revision += 1;
        a.ed.selection = vec![crate::editor::Sel::Comp(s)];
        a.run("mod.family_edit");
        a.run("mod.family_finish");
        return;
    }
    open(a, i);
    let dim = |s: &str, c: &str, arg| PartDim { solid: s.into(), clause: c.into(), arg };
    let ch = |d: PartDim, value| Change { inst: i, dim: d, value, scope: PartScope::Ask, driven: Driven::Ask };
    let c = match n {
        0 | 6 => return,
        4 => {
            WIN.with(|w| w.borrow_mut().as_mut().unwrap().rows[0].typed = "6oo".into());
            return;
        }
        1 | 5 => ch(dim("Top", "z", 1), 0.45),
        2 => ch(dim("Body", "rect", 2), 0.8),
        _ => Change { driven: Driven::ChangeParam, ..ch(dim("Body", "rect", 2), 0.8) },
    };
    let name = if n == 5 { fam_name } else { new_type_name(&a.ed.model, i) };
    go(a, c, name);
}

/// The window over two shelves: the list (0), the scope question (1), the formula question
/// (2), the type parameter question (3), a mistyped size (4), a taken new type name (5).
#[cfg(test)]
pub(crate) fn test_open(a: &mut EditorApp, question: usize) {
    let inst = tests::shelves(&mut a.ed).1;
    open(a, inst);
    let c = match question {
        0 => return,
        4 => return WIN.with(|w| w.borrow_mut().as_mut().unwrap().rows[0].typed = "6oo".into()),
        1 | 5 => tests::change(inst, "Top", "z", 1, 0.45),
        2 => tests::change(inst, "Body", "rect", 2, 0.8),
        _ => Change { driven: Driven::ChangeParam, ..tests::change(inst, "Body", "rect", 2, 0.8) },
    };
    let name = if question == 5 { "Shelf".into() } else { new_type_name(&a.ed.model, inst) };
    go(a, c, name);
}

#[cfg(test)]
#[path = "family_part_ask_tests.rs"]
mod tests;
