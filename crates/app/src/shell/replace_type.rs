// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Replace type…": all instances of a type in the view (current level) or in the whole
//! project → another type of the same category; preview "N elements on M levels", a single
//! operation (one undo step), summary in the status bar.
use super::browser::Act;
use super::type_dialog::{self, Fam};
use super::type_diff;
use crate::editor::{Editor, OpFn, Sel};
use crate::ui_kit as kit;
use ddc_model::{Model, TypeKind, TypeRef};
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::type_pick::{Pick, PickItem, PickTexts, TypePick};
use ddc_ui::widgets;
use ddc_ui::Theme;
use egui::{self, RichText};
use std::cell::RefCell;
use std::collections::BTreeSet;

/// Open dialog: what is replaced, with what, and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Replace {
    pub act: Act,
    pub to: Option<i64>,
    pub project: bool,
    /// Snapshot for the window (no SQL every frame): key, type name, targets, instances, level.
    cache: Option<Snapshot>,
    /// The two types side by side, of the snapshot and the type it was read for.
    facts: Option<(Key, i64, Vec<type_diff::Fact>)>,
    only_diff: bool,
    /// Some of the elements are pinned: the question what to do with them stands in the window.
    ask_pinned: Option<usize>,
}

/// (key, source type, targets, "N elem. on M lvl." or empty, level name, instances).
type Snapshot = (Key, String, Vec<(i64, String)>, String, String, usize);

/// Model connection, its changes, revision, level, "whole project".
type Key = (usize, u64, u64, i64, bool);

/// Instance: model table, id, level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inst {
    pub table: &'static str,
    pub id: i64,
    pub level: i64,
}

thread_local! {
    static OPEN: RefCell<Option<Replace>> = const { RefCell::new(None) };
}

pub fn open(act: Act) {
    open_with(act, None);
}

/// [`open`] with the new type `to` chosen: the two stand side by side at once.
pub fn open_with(act: Act, to: Option<i64>) {
    OPEN.with(|o| {
        *o.borrow_mut() = Some(Replace {
            act,
            to,
            project: true,
            cache: None,
            facts: None,
            only_diff: false,
            ask_pinned: None,
        })
    });
}

#[cfg(test)]
pub(crate) fn open_pair() -> Option<(Act, Option<i64>)> {
    OPEN.with(|o| o.borrow().as_ref().map(|r| (r.act, r.to)))
}

#[cfg(any(test, feature = "gui"))]
pub(crate) fn close() {
    OPEN.with(|o| *o.borrow_mut() = None);
}

/// Pins the first element of `act`, for the picture of the question.
#[cfg(any(test, feature = "gui"))]
pub(crate) fn pin_first(ed: &mut Editor, act: Act) -> Result<(), String> {
    let first = instances(&ed.model, act, None).into_iter().next().ok_or("no element of the type")?;
    ed.model.pin(&[(first.table, first.id)]).map_err(|e| e.to_string())?;
    ed.reload().map_err(|e| e.to_string())
}

/// The open window at its question about one pinned element.
#[cfg(feature = "gui")]
pub(crate) fn ask_shown() {
    OPEN.with(|o| {
        if let Some(r) = o.borrow_mut().as_mut() {
            r.ask_pinned = Some(1);
        }
    });
}

fn pairs(m: &Model, q: &str, id: i64) -> Vec<(i64, String)> {
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

/// Type name for the title.
pub fn type_name(m: &Model, act: Act) -> String {
    match act {
        Act::Type(f, id) => type_dialog::types_of(m, f)
            .into_iter()
            .find(|t| t.0 == id)
            .map(|t| t.1)
            .unwrap_or_default(),
        Act::Comp(fid, tid) => {
            let fam = pairs(m, "SELECT id, name FROM comp_family WHERE id=?1", fid);
            let ty = m.comp_types(fid).unwrap_or_default();
            let t = ty.into_iter().find(|t| t.0 == tid).map(|t| t.1);
            match (fam.first(), t) {
                (Some(f), Some(t)) => format!("{}: {t}", f.1),
                (Some(f), None) => f.1.clone(),
                _ => String::new(),
            }
        }
        _ => String::new(),
    }
}

/// Compatible types: those of the same system category; for components, types of families of the same
/// category (`Family: Type`). The source type is excluded.
pub fn targets(m: &Model, act: Act) -> Vec<(i64, String)> {
    match act {
        Act::Type(Fam::Mep, _) => vec![],
        Act::Type(f, id) => type_dialog::types_by_name(m, f)
            .into_iter()
            .filter(|t| t.0 != id)
            .collect(),
        Act::Comp(fid, tid) => {
            let cat: String = m
                .sql()
                .query_row("SELECT category FROM comp_family WHERE id=?1", [fid], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            let host: String = m
                .sql()
                .query_row("SELECT host FROM comp_family WHERE id=?1", [fid], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            // same category and same kind of host (wall/floor/free-standing)
            let fams: Vec<(i64, String)> = {
                let Ok(mut st) = m.sql().prepare(
                    "SELECT id, name FROM comp_family WHERE category=?1 AND host=?2 ORDER BY name",
                ) else {
                    return vec![];
                };
                st.query_map([&cat, &host], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map(|it| it.flatten().collect())
                    .unwrap_or_default()
            };
            let mut out: Vec<(i64, String)> = fams
                .into_iter()
                .flat_map(|(f, fname)| {
                    m.comp_types(f)
                        .unwrap_or_default()
                        .into_iter()
                        .map(move |(t, n)| (t, format!("{fname}: {n}")))
                })
                .filter(|t| t.0 != tid)
                .collect();
            out.sort_by(|a, b| crate::schedule::natural(&a.1, &b.1));
            out
        }
        _ => vec![],
    }
}

/// The elements that use the type: all, or only those on `level`. The browser counts the same list.
pub fn instances(m: &Model, act: Act, level: Option<i64>) -> Vec<Inst> {
    let Some(t) = type_ref(act) else {
        return vec![];
    };
    let on = |table: &str, id: i64| {
        let mut st = m.sql().prepare_cached(&format!("SELECT level FROM {table} WHERE id=?1")).ok()?;
        st.query_row([id], |r| r.get::<_, i64>(0)).ok()
    };
    let users = m.type_users(t).unwrap_or_default().into_iter();
    users
        .filter_map(|(table, id)| Some(Inst { table, id, level: on(table, id)? }))
        .filter(|i| level.is_none_or(|l| l == i.level))
        .collect()
}

fn type_ref(act: Act) -> Option<TypeRef> {
    let (kind, id) = match act {
        Act::Type(Fam::Wall, id) => (TypeKind::Wall, id),
        Act::Type(Fam::Slab, id) => (TypeKind::Slab, id),
        Act::Type(Fam::Member, id) => (TypeKind::Member, id),
        Act::Comp(_, id) => (TypeKind::Comp, id),
        _ => return None,
    };
    Some(TypeRef::new(kind, id))
}

/// Instances selectable in the plan (walls, floors) as a selection.
pub fn as_selection(insts: &[Inst]) -> Vec<Sel> {
    insts
        .iter()
        .filter_map(|i| match i.table {
            "wall" => Some(Sel::Wall(i.id)),
            "slab" => Some(Sel::Slab(i.id)),
            _ => None,
        })
        .collect()
}

/// "N elements on M levels".
pub fn preview(insts: &[Inst], ru: bool) -> String {
    let lv: BTreeSet<i64> = insts.iter().map(|i| i.level).collect();
    let (n, m) = (insts.len(), lv.len());
    crate::tr_lang(ru, "type_dialog.rt.preview", &[("n", n.to_string().as_str()), ("m", m.to_string().as_str())])
}

/// The pinned ones of `insts`.
fn pinned(m: &Model, insts: &[Inst]) -> usize {
    insts.iter().filter(|i| m.is_pinned(i.table, i.id).unwrap_or(false)).count()
}

/// Replace the type on all instances in one operation (one undo step); returns the number changed.
#[cfg(test)]
pub fn apply(ed: &mut Editor, act: Act, to: i64, project: bool, ru: bool) -> Result<usize, String> {
    let insts = instances(&ed.model, act, (!project).then_some(ed.level));
    apply_to(ed, act, to, &insts, ru)
}

fn apply_to(ed: &mut Editor, act: Act, to: i64, insts: &[Inst], ru: bool) -> Result<usize, String> {
    if insts.is_empty() {
        ed.status = Some(crate::tr_lang(ru, "type_dialog.rt.no_instances", &[]));
        return Ok(0);
    }
    if !targets(&ed.model, act).iter().any(|t| t.0 == to) {
        return Err(crate::tr_lang(ru, "type_dialog.rt.incompatible", &[]));
    }
    let summary = preview(insts, ru);
    let n = if let Act::Comp(..) = act {
        // these are instances of the source type and `to` is a different type: every one is changed
        let ids: Vec<i64> = insts.iter().map(|i| i.id).collect();
        let cnt = ids.len();
        ed.status = None;
        ed.run_op(comp_op(ids, to)).map_err(|e| e.to_string())?;
        cnt
    } else {
        let edits = type_edits(&ed.model, insts, to)?;
        // the elements without an edit row of their own: roofs, ceilings, braces, joists, trusses
        let rest: Vec<(&'static str, i64)> =
            insts.iter().filter(|i| !matches!(i.table, "wall" | "slab" | "col" | "beam")).map(|i| (i.table, i.id)).collect();
        let n = edits.len() + rest.len();
        if let (false, Some(from)) = (rest.is_empty(), type_ref(act)) {
            let op = move |m: &mut Model| {
                if !edits.is_empty() {
                    m.apply_edits(&edits)?;
                }
                m.swap_type(from, &rest, to)
            };
            ed.run_op(OpFn(std::sync::Arc::new(op))).map_err(|e| e.to_string())?;
        } else if n > 0 && pinned(&ed.model, insts) > 0 {
            // a workbook edit leaves pinned elements alone; here the person said to change them
            ed.run_op(OpFn(std::sync::Arc::new(move |m: &mut Model| m.apply_edits(&edits)))).map_err(|e| e.to_string())?;
        } else if n > 0 {
            ed.apply_xlsx(edits, "")?;
        }
        n
    };
    if n == 0 {
        ed.status = Some(crate::tr_lang(ru, "type_dialog.rt.nothing", &[]));
        return Ok(0);
    }
    let note = if let Act::Comp(..) = act { ed.status.take() } else { None };
    say_replaced(ed, ru, n, &summary, note);
    Ok(n)
}

/// One operation over all instances, so the connected runs are read and checked once.
fn comp_op(ids: Vec<i64>, to: i64) -> OpFn {
    OpFn(std::sync::Arc::new(move |m: &mut Model| m.replace_components_type(&ids, to)))
}

/// The status line of a replacement, with what its follow found.
fn say_replaced(ed: &mut Editor, ru: bool, n: usize, summary: &str, note: Option<String>) {
    let done = crate::tr_lang(
        ru,
        "type_dialog.rt.replaced",
        &[("n", n.to_string().as_str()), ("summary", summary)],
    );
    ed.status = Some(match note {
        Some(note) => format!("{done} · {note}"),
        None => done,
    });
}

/// The dialog's "Replace" on `insts`: devices go to the worker, with progress and Cancel.
fn start(ed: &mut Editor, act: Act, to: i64, insts: &[Inst], ru: bool) -> Result<(), String> {
    if !matches!(act, Act::Comp(..)) || insts.is_empty() || !targets(&ed.model, act).iter().any(|t| t.0 == to) {
        return apply_to(ed, act, to, insts, ru).map(|_| ());
    }
    let summary = preview(insts, ru);
    let n = insts.len();
    ed.status = None;
    let then: crate::ai::apply_job::Then = Box::new(move |ed, r| match r {
        Ok(()) => {
            let note = ed.status.take();
            say_replaced(ed, ru, n, &summary, note);
        }
        Err(ddc_model::Error::Cancelled) => {
            ed.status = Some(crate::tr_lang(ru, "type_dialog.rt.nothing", &[]));
        }
        Err(e) => {
            let e = e.to_string();
            ed.status = Some(crate::tr_lang(ru, "type_dialog.rt.not_replaced", &[("e", e.as_str())]));
        }
    });
    let ids = insts.iter().map(|i| i.id).collect();
    crate::ai::apply_job::start_op(ed, "type_dialog.rt.replace_type", comp_op(ids, to), then);
    Ok(())
}

/// "type = `to`" edits by type id (walls, floors, columns, beams).
pub(crate) fn type_edits(
    m: &Model,
    insts: &[Inst],
    to: i64,
) -> Result<Vec<ddc_model::Edit>, String> {
    use ddc_model::Edit;
    let e = |e: ddc_model::Error| e.to_string();
    let mut out = vec![];
    for i in insts {
        match i.table {
            "col" => {
                let mut spec = m.column(i.id).map_err(e)?;
                if spec.member_type != to {
                    spec.member_type = to;
                    out.push(Edit::Column { id: i.id, spec });
                }
            }
            "beam" => {
                let mut spec = m.beam(i.id).map_err(e)?;
                if spec.member_type != to {
                    spec.member_type = to;
                    out.push(Edit::Beam { id: i.id, spec });
                }
            }
            "wall" => {
                let (mut spec, bulge) = crate::query::wall_spec(m, i.id).map_err(e)?;
                if spec.wall_type != to {
                    spec.wall_type = to;
                    out.push(Edit::Wall {
                        id: i.id,
                        spec,
                        bulge,
                    });
                }
            }
            "slab" => {
                let (level, st, offset) = crate::query::slab_spec(m, i.id).map_err(e)?;
                if st != to {
                    out.push(Edit::Slab {
                        id: i.id,
                        level,
                        slab_type: to,
                        offset,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Types above this count get a picker with search; fewer fit a plain dropdown.
const SEARCH_OVER: usize = 12;

pub(crate) fn searchable(types: usize) -> bool {
    types > SEARCH_OVER
}

/// Why "Replace" is off, in the dialog's language; `None` when it can run.
pub(crate) fn blocked(to: Option<i64>, no_instances: bool, ru: bool) -> Option<&'static str> {
    if to.is_none() {
        Some(crate::tr_str(ru, "type_dialog.rt.pick_a_type2"))
    } else if no_instances {
        Some(crate::tr_str(ru, "type_dialog.rt.no_instances_to_replace"))
    } else {
        None
    }
}

/// The "With" control: dropdown, or a searchable picker for a long list.
fn pick_type(ui: &mut egui::Ui, th: &Theme, ru: bool, tg: &[(i64, String)], to: &mut Option<i64>) {
    let tr = |k: &'static str| crate::tr_str(ru, k);
    if searchable(tg.len()) {
        let items: Vec<PickItem> = tg
            .iter()
            .map(|(id, name)| PickItem {
                id: *id,
                name: name.clone(),
                detail: String::new(),
            })
            .collect();
        let texts = PickTexts {
            search: tr("type_dialog.rt.search").to_string(),
            empty: tr("type_dialog.rt.no_match").to_string(),
            edit: String::new(),
            mixed: tr("type_dialog.rt.pick_a_type").to_string(),
        };
        if let Some(Pick::Id(id)) = TypePick::new("u2.rt.to", &items, *to)
            .texts(texts)
            .show(ui, th)
        {
            *to = Some(id);
        }
    } else {
        // row 0 is the placeholder: nothing picked yet
        let mut names: Vec<&str> = vec![tr("type_dialog.rt.pick_a_type")];
        names.extend(tg.iter().map(|t| t.1.as_str()));
        let mut sel = to
            .and_then(|t| tg.iter().position(|x| x.0 == t))
            .map_or(0, |i| i + 1);
        if ddc_ui::widgets::field::in_row_named(tr("type_dialog.rt.replace_type"), || widgets::dropdown(ui, th, "u2.rt.to", &mut sel, &names, None)).changed() {
            *to = sel.checked_sub(1).map(|i| tg[i].0);
        }
    }
}

/// "Replace type" window; called every frame from the window dispatcher.
pub fn show(ctx: &egui::Context, th: &Theme, ru: bool, ed: &mut Editor) {
    let Some(mut r) = OPEN.with(|o| o.borrow().clone()) else {
        return;
    };
    let tr = |k: &'static str| crate::tr_str(ru, k);
    let m = &ed.model;
    let conn = m.sql() as *const rusqlite::Connection as usize;
    // a different project (new model connection): the dialog closes
    if r.cache.as_ref().is_some_and(|c| c.0 .0 != conn) {
        OPEN.with(|o| *o.borrow_mut() = None);
        return;
    }
    let key: Key = (
        conn,
        m.sql().total_changes(),
        ed.revision,
        ed.level,
        r.project,
    );
    if r.cache.as_ref().map(|c| &c.0) != Some(&key) {
        let insts = instances(m, r.act, (!r.project).then_some(ed.level));
        let pv = if insts.is_empty() {
            String::new()
        } else {
            preview(&insts, ru)
        };
        r.cache = Some((
            key,
            type_name(m, r.act),
            targets(m, r.act),
            pv,
            ed.level_name(),
            insts.len(),
        ));
        // the picture of the question asks before the first read
        if r.facts.is_some() {
            r.ask_pinned = None;
        }
    }
    let Some((_, from, tg, pv, level_name, n)) = r.cache.clone() else {
        return;
    };
    match r.to {
        Some(to) if r.facts.as_ref().is_none_or(|f| f.0 != key || f.1 != to) => {
            r.facts = Some((key, to, type_diff::compare(m, r.act, to, ru)));
        }
        None => r.facts = None,
        _ => {}
    }
    // the type was deleted: close
    if from.is_empty() {
        OPEN.with(|o| *o.borrow_mut() = None);
        return;
    }
    let (mut open, mut ok, mut cancel) = (true, false, false);
    // the answer about pinned elements: change them too, or leave them
    let mut answer = None;
    let before = (r.to, r.project);
    kit::Dialog::new(
        "replace_type",
        tr("type_dialog.rt.replace_type"),
        kit::DialogSize::Form,
    )
    .open(&mut open)
    .show(ctx, |ui| {
        kit::labeled_row(ui, tr("type_dialog.rt.replace"), |ui| {
            kit::name_with_tip(ui, &from, &from, true);
        });
        if tg.is_empty() {
            kit::empty_note(ui, tr("type_dialog.rt.no_other_types_in"), None);
        } else {
            kit::labeled_row(ui, tr("type_dialog.rt.with"), |ui| {
                pick_type(ui, th, ru, &tg, &mut r.to)
            });
        }
        if let Some((_, _, facts)) = &r.facts {
            type_diff::table(ui, th, ru, facts, &mut r.only_diff);
            ui.add_space(space::SM);
        }
        kit::labeled_row(ui, tr("type_dialog.rt.where"), |ui| {
            let here = format!("{} ({level_name})", tr("type_dialog.rt.in_view"));
            let items = [tr("type_dialog.rt.whole_project"), here.as_str()];
            if let Some(i) = widgets::segmented(ui, th, &items, usize::from(!r.project)) {
                r.project = i == 0;
            }
        });
        kit::labeled_row(ui, tr("type_dialog.rt.will_change"), |ui| {
            let txt = if pv.is_empty() {
                tr("type_dialog.rt.no_instances").to_string()
            } else {
                pv.clone()
            };
            ui.label(RichText::new(txt).font(th.font(Role::Numeric)));
        });
        ui.add_space(space::SM);
        if let Some(k) = r.ask_pinned {
            kit::warn_note(ui, crate::tr_lang(ru, "type_dialog.rt.pinned", &[("n", k.to_string().as_str())]));
            kit::dialog_footer(ui, |ui| {
                let none = (k >= n).then(|| tr("type_dialog.rt.no_instances_to_replace"));
                if kit::primary_action(ui, tr("type_dialog.rt.pinned_skip"), none) {
                    answer = Some(false);
                }
                if kit::cancel_button(ui, tr("type_dialog.rt.cancel")).clicked() {
                    r.ask_pinned = None;
                }
                if kit::danger_button(ui, tr("type_dialog.rt.pinned_all"), true).clicked() {
                    answer = Some(true);
                }
            });
            return;
        }
        ui.label(
            RichText::new(tr("type_dialog.rt.one_operation_a_single"))
                .font(th.font(Role::Label))
                .color(th.c("text.secondary")),
        );
        kit::dialog_footer(ui, |ui| {
            let why = blocked(r.to, pv.is_empty(), ru);
            let go = match why {
                None => format!("{} ({n})", tr("type_dialog.rt.replace")),
                Some(_) => tr("type_dialog.rt.replace").to_string(),
            };
            ok = kit::primary_action(ui, &go, why);
            cancel = kit::cancel_button(ui, tr("type_dialog.rt.cancel")).clicked();
        });
    });
    if before != (r.to, r.project) {
        (r.ask_pinned, answer) = (None, None);
    }
    let mut keep = open && !cancel;
    if let (true, Some(to)) = (ok || answer.is_some(), r.to) {
        let mut insts = instances(&ed.model, r.act, (!r.project).then_some(ed.level));
        let held = pinned(&ed.model, &insts);
        if held > 0 && answer.is_none() {
            r.ask_pinned = Some(held);
        } else {
            keep = false;
            if answer == Some(false) {
                insts.retain(|i| !ed.model.is_pinned(i.table, i.id).unwrap_or(false));
            }
            if let Err(e) = start(ed, r.act, to, &insts, ru) {
                ed.status = Some(crate::tr_lang(ru, "type_dialog.rt.not_replaced", &[("e", e.as_str())]));
            }
        }
    }
    OPEN.with(|o| *o.borrow_mut() = keep.then_some(r));
}

/// Walls of the default types on two levels, with neutral type and level names.
#[cfg(test)]
pub(crate) fn two_levels() -> Editor {
    use crate::modify_tools::tests::walls;
    let mut ed = Editor::new_in_memory().unwrap();
    ed.current_type = 1;
    walls(
        &mut ed,
        &[((0.0, 0.0), (6.0, 0.0)), ((0.0, 4.0), (6.0, 4.0))],
    );
    let l2 = ed.model.add_level("Upper", 3.0).unwrap();
    ed.reload().unwrap();
    let l1 = ed.level;
    ed.set_level(l2);
    walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0))]);
    ed.current_type = 0;
    walls(&mut ed, &[((0.0, 2.0), (6.0, 2.0))]);
    ed.set_level(l1);
    ed.model.sql().execute("UPDATE level SET name='Ground' WHERE id=?1", [l1]).unwrap();
    ed.model.sql().execute("UPDATE wall_type SET name='Type '||id", []).unwrap();
    ed
}

/// What the layout probe opens the dialog on.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Case {
    /// Source type with two targets, none picked.
    Fresh,
    /// A target picked.
    Chosen,
    /// More targets than the dropdown holds.
    Many,
    /// A category with no other type.
    NoOther,
}

/// The dialog drawn headless in an explicit language, for the layout contract and its tests.
#[cfg(test)]
pub(crate) fn layout_probe(ru: bool, case: Case) -> crate::layout_contract::Probe {
    let mut ed = two_levels();
    let (from, second) = (ed.types[1].id, ed.types[2].id);
    let act = if case == Case::NoOther {
        let id = ed.model.add_mep_system("Sys", ddc_model::SystemKind::ColdWater).unwrap();
        Act::Type(Fam::Mep, id)
    } else {
        Act::Type(Fam::Wall, from)
    };
    if case == Case::Many {
        for i in 0..13 {
            let lay = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
            ed.model.add_wall_type(&format!("Extra {i}"), &[lay]).unwrap();
        }
    }
    open(act);
    if case == Case::Chosen {
        OPEN.with(|o| o.borrow_mut().as_mut().unwrap().to = Some(second));
    }
    let th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
    let p = crate::layout_contract::probe("replace_type", |ctx| show(ctx, &th, ru, &mut ed));
    OPEN.with(|o| *o.borrow_mut() = None);
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role as Ak;

    fn cyr(s: &str) -> bool {
        s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c))
    }

    fn lefts(p: &crate::layout_contract::Probe, role: Ak) -> Vec<f32> {
        p.controls.iter().filter(|c| c.role == role).map(|c| c.rect.left()).collect()
    }

    #[test]
    fn controls_share_one_left_edge_in_both_languages() {
        for ru in [false, true] {
            let p = layout_probe(ru, Case::Chosen);
            let combo = lefts(&p, Ak::ComboBox);
            let pills = lefts(&p, Ak::RadioButton);
            assert!(!combo.is_empty(), "ru={ru}: {:?}", p.controls);
            assert_eq!(pills.len(), 2, "ru={ru}: {:?}", p.controls);
            let x = combo.iter().copied().fold(f32::MAX, f32::min);
            // the sunken track shares the edge; its first pill sits one inset inside it
            let inset = space::XXS;
            // the tree lists nodes by id, not by place: the first pill is the leftmost one
            let first = pills.iter().copied().fold(f32::MAX, f32::min);
            assert!((first - inset - x).abs() < 0.5, "ru={ru}: dropdown {x} pills {pills:?}");
        }
    }

    #[test]
    fn replace_is_off_with_a_reason_until_a_type_is_picked() {
        for ru in [false, true] {
            let pick = blocked(None, false, ru).expect("no type picked");
            let none = blocked(Some(1), true, ru).expect("no instances");
            assert_ne!(pick, none);
            assert_eq!(pick, crate::tr_str(ru, "type_dialog.rt.pick_a_type2"));
            assert_eq!(blocked(Some(1), false, ru), None);
            // the button is drawn in the language of the dialog
            let p = layout_probe(ru, Case::Fresh);
            let want = crate::tr_str(ru, "type_dialog.rt.replace");
            let b = p.controls.iter().find(|c| c.role == Ak::Button && c.label == want);
            assert!(b.is_some(), "ru={ru}: {:?}", p.controls);
        }
        assert_ne!(blocked(None, false, false), blocked(None, false, true));
    }

    #[test]
    fn no_other_types_shows_the_note_and_no_dropdown() {
        for ru in [false, true] {
            let p = layout_probe(ru, Case::NoOther);
            assert!(lefts(&p, Ak::ComboBox).is_empty(), "ru={ru}: {:?}", p.controls);
            assert_eq!(lefts(&p, Ak::RadioButton).len(), 2, "ru={ru}");
            let cancel = crate::tr_str(ru, "type_dialog.rt.cancel");
            assert!(p.controls.iter().any(|c| c.label == cancel), "ru={ru}");
        }
    }

    #[test]
    fn long_lists_get_search_and_still_one_control() {
        assert!(!searchable(SEARCH_OVER));
        assert!(searchable(SEARCH_OVER + 1));
        for ru in [false, true] {
            let p = layout_probe(ru, Case::Many);
            assert!(!lefts(&p, Ak::ComboBox).is_empty(), "ru={ru}: {:?}", p.controls);
        }
    }

    #[test]
    fn dialog_and_status_speak_the_given_language() {
        for ru in [false, true] {
            for case in [Case::Fresh, Case::Chosen, Case::NoOther] {
                let p = layout_probe(ru, case);
                let any = p.controls.iter().any(|c| cyr(&c.label));
                let en_bad: Vec<&str> =
                    p.controls.iter().map(|c| c.label.as_str()).filter(|l| cyr(l)).collect();
                if ru {
                    assert!(any, "{case:?}: no Russian label");
                } else {
                    assert!(en_bad.is_empty(), "{case:?}: {en_bad:?}");
                }
            }
            let mut ed = two_levels();
            let (from, to) = (ed.types[1].id, ed.types[2].id);
            apply(&mut ed, Act::Type(Fam::Wall, from), to, true, ru).unwrap();
            let msg = ed.status.clone().unwrap();
            assert_eq!(cyr(&msg), ru, "status {msg:?}");
        }
    }

    #[test]
    fn source_has_no_raw_grid_combo_literal_width_or_global_language() {
        let src = include_str!("replace_type.rs");
        let code = &src[..src.find("#[cfg(test)]\nmod tests").unwrap()];
        let banned = [
            "egui::Grid",
            "ComboBox",
            "radio_value",
            "selectable_label",
            ".width(260",
            "add_space(6.0)",
            "ui_is_ru",
            "ui_lang_now",
            "crate::tr(",
            "tr_n(",
        ];
        for b in banned {
            assert!(!code.contains(b), "replace_type still uses {b}");
        }
    }

    #[test]
    fn a_click_on_replace_changes_as_many_elements_as_the_button_says() {
        let mut ed = two_levels();
        let (from, to) = (ed.types[1].id, ed.types[2].id);
        let count = |ed: &Editor, id| instances(&ed.model, Act::Type(Fam::Wall, id), None).len();
        let before = count(&ed, to);
        open_with(Act::Type(Fam::Wall, from), Some(to));
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let look = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let id = egui::Id::new(("ddc.dialog", "replace_type"));
        let mut pass = |ed: &mut Editor, events: Vec<egui::Event>| {
            crate::layout_contract::pass(&ctx, &mut th, id, events, &mut |c: &egui::Context| show(c, &look, false, ed))
        };
        let mut seen = pass(&mut ed, vec![]);
        for _ in 0..3 {
            seen = pass(&mut ed, vec![]);
        }
        let word = format!("{} (", crate::tr_str(false, "type_dialog.rt.replace"));
        let b = seen.controls.iter().find(|c| c.role == Ak::Button && c.label.starts_with(&word)).expect("the button with its number");
        let n: usize = b.label[word.len()..].trim_end_matches(')').parse().unwrap();
        assert!(n > 0);
        let pos = b.rect.center();
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![press(true)], vec![press(false)], vec![]] {
            pass(&mut ed, events);
        }
        assert!(open_pair().is_none(), "the window closes");
        assert_eq!(count(&ed, to), before + n);
        ed.undo();
        assert_eq!(count(&ed, to), before, "one step back");
    }

    #[test]
    fn pinned_elements_are_asked_about_and_the_answer_is_kept() {
        for (answer, left) in [("type_dialog.rt.pinned_skip", 1), ("type_dialog.rt.pinned_all", 0)] {
            let mut ed = two_levels();
            let (from, to) = (ed.types[1].id, ed.types[2].id);
            let act = Act::Type(Fam::Wall, from);
            pin_first(&mut ed, act).unwrap();
            let all = instances(&ed.model, act, None).len();
            open_with(act, Some(to));
            let (ctx, mut th) = crate::layout_contract::driven_ctx();
            let look = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
            let id = egui::Id::new(("ddc.dialog", "replace_type"));
            let mut click = |ed: &mut Editor, word: &str| {
                let mut pass = |ed: &mut Editor, events: Vec<egui::Event>| {
                    crate::layout_contract::pass(&ctx, &mut th, id, events, &mut |c: &egui::Context| show(c, &look, false, ed))
                };
                let mut seen = pass(ed, vec![]);
                for _ in 0..3 {
                    seen = pass(ed, vec![]);
                }
                let b = seen.controls.iter().find(|c| c.role == Ak::Button && c.label.starts_with(word));
                let pos = b.unwrap_or_else(|| panic!("{word}: {:?}", seen.controls)).rect.center();
                let press = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                for events in [vec![egui::Event::PointerMoved(pos)], vec![press(true)], vec![press(false)], vec![]] {
                    pass(ed, events);
                }
            };
            click(&mut ed, &format!("{} (", crate::tr_str(false, "type_dialog.rt.replace")));
            assert_eq!(instances(&ed.model, act, None).len(), all, "the question comes first");
            click(&mut ed, crate::tr_str(false, answer));
            assert!(open_pair().is_none(), "the window closes");
            assert_eq!(instances(&ed.model, act, None).len(), left, "{answer}");
            ed.undo();
            assert_eq!(instances(&ed.model, act, None).len(), all, "one step back");
        }
    }

    #[test]
    fn replace_type_in_project_is_one_undo_step() {
        let mut ed = two_levels();
        let from = ed.types[1].id;
        let to = ed.types[2].id;
        let act = Act::Type(Fam::Wall, from);
        let all = instances(&ed.model, act, None);
        assert_eq!(all.len(), 3);
        let pv = crate::tr_lang(true, "type_dialog.rt.preview", &[("n", "3"), ("m", "2")]);
        assert_eq!(preview(&all, true), pv);
        assert_eq!(instances(&ed.model, act, Some(ed.level)).len(), 2);
        let tg = targets(&ed.model, act);
        assert_eq!(tg.len(), 2);
        assert!(!tg.iter().any(|t| t.0 == from));
        let undo0 = ed.can_undo();
        assert_eq!(apply(&mut ed, act, to, true, true).unwrap(), 3);
        assert!(instances(&ed.model, act, None).is_empty());
        assert_eq!(
            instances(&ed.model, Act::Type(Fam::Wall, to), None).len(),
            3
        );
        ed.undo();
        assert_eq!(instances(&ed.model, act, None).len(), 3);
        assert_eq!(ed.can_undo(), undo0);
        ed.redo();
        assert_eq!(instances(&ed.model, act, None).len(), 0);
        ed.undo();
        // in the view only; an incompatible type (floors) is rejected
        assert_eq!(apply(&mut ed, act, to, false, true).unwrap(), 2);
        assert_eq!(instances(&ed.model, act, None).len(), 1);
        assert!(apply(&mut ed, act, from, true, true).is_err());
        assert_eq!(as_selection(&all).len(), 3);
    }

    #[test]
    fn replace_type_changes_every_element_the_browser_counts() {
        use ddc_model::{CeilingSpec, LayerSpec, RoofKind, RoofSpec, SlabSpec, TrussChord, TrussSpec, TrussWeb};
        let mut ed = two_levels();
        let level = ed.level;
        let m = &mut ed.model;
        let layer = [LayerSpec { material: "concrete".into(), thickness: 0.2 }];
        let (from, to) = (m.add_slab_type("Deck A", &layer).unwrap(), m.add_slab_type("Deck B", &layer).unwrap());
        let ring = |x: f64| vec![(x, 20.0), (x + 4.0, 20.0), (x + 4.0, 24.0), (x, 24.0)];
        let kind = RoofKind::Footprint { ring: ring(12.0), slopes: vec![Some(30.0); 4], mansard: None };
        m.add_roof(&RoofSpec { level, slab_type: from, offset: 3.0, overhang: 0.3, fascia: 0.0, kind }).unwrap();
        m.add_ceiling(&CeilingSpec { level, slab_type: from, height: 2.7, outer: ring(6.0), holes: vec![] }).unwrap();
        let (bar, other) = (m.add_member_type("R 100x100", &ddc_geom::member::Shape::Rect { b: 0.1, h: 0.1 }, "Steel").unwrap(), m.add_member_type("R 200x200", &ddc_geom::member::Shape::Rect { b: 0.2, h: 0.2 }, "Steel").unwrap());
        let truss = TrussSpec {
            level,
            web: TrussWeb::parse("pratt"),
            chord: TrussChord::parse("flat"),
            a: (0.0, 40.0, 3.0),
            b: (8.0, 40.0, 3.0),
            height: 1.2,
            heel: 0.2,
            panels: 4,
            chord_type: bar,
            web_type: bar,
        };
        m.add_truss(&truss).unwrap();
        let floor = SlabSpec { level, slab_type: from, offset: 0.0, outer: ring(0.0), holes: vec![] };
        for (fam, from, to, floors) in [(Fam::Slab, from, to, 0), (Fam::Slab, from, to, 1), (Fam::Member, bar, other, 0)] {
            for _ in 0..floors {
                ed.model.add_slab(&floor).unwrap();
            }
            ed.reload().unwrap();
            let act = Act::Type(fam, from);
            let rows = super::super::browser::families(&ed.model, &ddc_ui::Catalog::new(ddc_ui::Lang::En));
            let row = rows.iter().flat_map(|g| &g.kids).find(|n| n.act == act).expect("a type in use");
            let all = instances(&ed.model, act, None);
            assert_eq!(row.right, all.len().to_string());
            let step = ed.top_entry();
            assert_eq!(apply(&mut ed, act, to, true, false).unwrap(), all.len());
            assert!(instances(&ed.model, act, None).is_empty(), "{fam:?}: none is left behind");
            assert_eq!(instances(&ed.model, Act::Type(fam, to), None), all);
            ed.undo();
            assert_eq!((instances(&ed.model, act, None), ed.top_entry()), (all, step), "{fam:?}: one step back");
        }
    }

    #[test]
    fn replace_type_reaches_braces_and_beam_systems_but_not_one_member_of_a_group() {
        use ddc_model::{BeamLayout, BeamSystemSpec, BraceSpec, Just};
        let mut ed = two_levels();
        let level = ed.level;
        let m = &mut ed.model;
        let (bar, other) = (m.add_member_type("R 100x100", &ddc_geom::member::Shape::Rect { b: 0.1, h: 0.1 }, "Steel").unwrap(), m.add_member_type("R 200x200", &ddc_geom::member::Shape::Rect { b: 0.2, h: 0.2 }, "Steel").unwrap());
        let brace = |y: f64| BraceSpec { level, member_type: bar, a: (0.0, y, 0.0), b: (4.0, y, 3.0), start: None, end: None, rotation: 0.0 };
        let braces = [m.add_brace(&brace(40.0)).unwrap(), m.add_brace(&brace(41.0)).unwrap()];
        let joists = BeamSystemSpec {
            level,
            member_type: bar,
            ring: vec![(0.0, 50.0), (6.0, 50.0), (6.0, 54.0), (0.0, 54.0)],
            holes: vec![],
            start_edge: None,
            z: 3.0,
            angle: 0.0,
            spacing: 1.0,
            layout: BeamLayout::FixedStart,
            end_gap: 0.0,
            zjust: Just::Pos,
        };
        let joists = m.add_beam_system(&joists).unwrap();
        ed.reload().unwrap();
        let act = Act::Type(Fam::Member, bar);
        let step = ed.top_entry();
        assert_eq!(apply(&mut ed, act, other, true, false).unwrap(), 3);
        assert_eq!(ed.model.brace(braces[1]).unwrap().member_type, other);
        assert_eq!(ed.model.beam_system(joists).unwrap().member_type, other);
        ed.undo();
        assert_eq!((instances(&ed.model, act, None).len(), ed.top_entry()), (3, step), "one step");
        // a wall of the same group keeps its type: the brace beside it is not changed alone
        let wall = ed.walls[0].id;
        ed.model.group_create("Bay", &[("brace", braces[0]), ("wall", wall)]).unwrap();
        ed.model.guard_groups(true);
        let why = apply(&mut ed, act, other, true, false).unwrap_err();
        assert!(why.contains(ddc_model::GROUP_MEMBER_MSG), "{why}");
        assert_eq!(instances(&ed.model, act, None).len(), 3);
    }

    /// Snapshots Q1–Q4 (light+dark) in docs/design/shots/query/:
    /// `cargo test -p ddc-app shots_query -- --ignored`
    #[test]
    #[ignore]
    fn shots_query() {
        use crate::shell::EditorApp;
        let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
            .expect("graphics adapter");
        let rs = crate::shot::render_state(pick).unwrap();
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/shots/query");
        std::fs::create_dir_all(&dir).unwrap();
        let size = (1440u32, 900u32);
        let render = |app: &mut EditorApp| {
            let ctx = egui::Context::default();
            crate::shot::frame(&rs, &ctx, size, 1.0, 8, None, |c, _| app.ui(c, Some(&rs)))
        };
        for theme in ["light", "dark"] {
            for id in ["Q1", "Q2", "Q3", "Q4"] {
                let mut ed = crate::query::demo_scene();
                ed.status = None;
                ed.set_mode(crate::wall_tool::Mode::Select);
                let (from, to) = (ed.types[1].id, ed.types[2].id);
                let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
                app.prefs.theme = theme.into();
                app.plan.fit(&app.ed);
                render(&mut app);
                super::super::browser::with(|s| s.expand = false);
                crate::query::prepare_demo(&mut app, id);
                if id == "Q4" {
                    open(Act::Type(Fam::Wall, from));
                    OPEN.with(|o| o.borrow_mut().as_mut().unwrap().to = Some(to));
                    super::super::browser::with(|s| s.expand = true);
                }
                let px = render(&mut app);
                OPEN.with(|o| *o.borrow_mut() = None);
                crate::shot::save_png(&dir.join(format!("{id}-{theme}.png")), size, &px).unwrap();
            }
        }
    }
}
