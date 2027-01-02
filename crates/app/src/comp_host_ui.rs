// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Change host" of a placed family, door or window: the command or the button of its properties
//! arms a bar, the user picks a wall, floor, ceiling or roof in plan or 3D as usual and sends the
//! element there. It stays the same element; one undo step (`Model::rehost_component`).

use std::cell::RefCell;
use std::sync::Arc;

use ddc_model::{CompHost, Error, FieldErr, Model};
use ddc_ui::widgets::Button;

use crate::edit3d::pick::{Cat, Target};
use crate::editor::{Editor, OpFn, Sel};
use crate::off_why::Why as _;
use crate::shell::EditorApp;
use crate::status::Severity;
use crate::{rebar_ui, tr};

struct Pick {
    el: Sel,
    /// What `why` was worked out for: model revision, language, picked host.
    seen: Option<(u64, ddc_ui::i18n::Lang, Option<CompHost>)>,
    /// Why the picked host does not take it.
    why: Option<String>,
}

thread_local! {
    static PICK: RefCell<Option<Pick>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Out {
    Wait,
    Move,
    Cancel,
}

fn hosted(s: Sel) -> bool {
    matches!(s, Sel::Comp(_) | Sel::Opening(_))
}

/// Everything selected in the views on screen, once.
fn targets(app: &EditorApp) -> Vec<Target> {
    let plan = app.ed.selection.iter().filter_map(|s| Target::from_sel(*s));
    let mut out: Vec<Target> = vec![];
    for t in plan.chain(crate::view_cmds::sel_3d(app).iter().copied()) {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// The host picked, when it is one.
fn picked(app: &EditorApp) -> Option<CompHost> {
    let hosts: Vec<CompHost> = targets(app)
        .into_iter()
        .filter_map(|t| match t.cat {
            Cat::Wall => Some(CompHost::Wall(t.id)),
            Cat::Slab => Some(CompHost::Floor(t.id)),
            Cat::Ceiling => Some(CompHost::Ceiling(t.id)),
            Cat::Roof => Some(CompHost::roof(t.id)),
            _ => None,
        })
        .collect();
    match hosts[..] {
        [h] => Some(h),
        _ => None,
    }
}

/// Starts the pick of another host for `el`.
pub fn arm(el: Sel) {
    rebar_ui::cancel_pick();
    crate::rebar_host_ui::cancel();
    PICK.with(|p| *p.borrow_mut() = Some(Pick { el, seen: None, why: None }));
}

pub fn cancel() {
    PICK.with(|p| *p.borrow_mut() = None);
}

pub fn register(app: &mut EditorApp) {
    app.register_command("mod.change_host", |a| match targets(a)[..] {
        [t] if t.sel().is_some_and(hosted) => {
            if let Some(s) = t.sel() {
                arm(s);
            }
        }
        _ => a.ed.say(Severity::Refusal, tr("fe.host.change_none", &[])),
    });
}

/// The button in the properties of one selected element.
pub fn props(ui: &mut egui::Ui, ed: &Editor) {
    let [s] = ed.selection[..] else { return };
    if !hosted(s) {
        return;
    }
    let th = ddc_ui::theme::of(ui.ctx());
    if let Sel::Opening(o) = s {
        for r in ed.model.openings_off_type(Some(o)).unwrap_or_default() {
            let mm = |w: f64, h: f64| format!("{:.0} x {:.0}", w * 1000.0, h * 1000.0);
            let own = mm(r.own.width, r.own.height);
            let typed = mm(r.typed.width, r.typed.height);
            ui.label(tr("props.opening_own_size", &[("0", &own), ("1", &typed)]));
        }
    }
    let label = format!("{}…", tr("cmd.mod.change_host", &[]));
    let r = Button::secondary(&label).show(ui, &th);
    if r.on_hover_text(tr("cmd.mod.change_host.desc", &[])).clicked() {
        arm(s);
    }
}

fn text(e: &Error) -> String {
    match e {
        Error::Field(FieldErr::HostKind { family, takes }) => {
            let takes = tr(&format!("fe.host.{takes}"), &[]);
            tr("fe.host.no_kind", &[("family", family), ("takes", &takes)])
        }
        Error::Field(_) => crate::said(e),
        e => crate::elem::mep::explain(e),
    }
}

/// Why `el` cannot go to `host`.
fn refusal(m: &Model, el: Sel, host: CompHost) -> Option<Error> {
    match (el, host) {
        (Sel::Comp(c), h) => m.rehost_refusal(c, h),
        (Sel::Opening(o), CompHost::Wall(w)) => m.rehost_opening_refusal(o, w),
        (Sel::Opening(o), h) => match m.opening_component(o) {
            Ok(Some(c)) => m.rehost_refusal(c, h),
            Ok(None) => Some(FieldErr::HostKind { family: tr("e3d.cat.opening", &[]), takes: "wall" }.into()),
            Err(e) => Some(e),
        },
        _ => None,
    }
}

fn rehost(m: &mut Model, el: Sel, host: CompHost) -> Result<(), Error> {
    if let Some(e) = refusal(m, el, host) {
        return Err(e);
    }
    match (el, host) {
        (Sel::Comp(c), h) => m.rehost_component(c, h, None),
        (Sel::Opening(o), CompHost::Wall(w)) => m.rehost_opening(o, w, None),
        _ => Ok(()),
    }
}

fn bar(ctx: &egui::Context, host: Option<CompHost>, why: Option<&str>) -> Out {
    let mut out = Out::Wait;
    let ready = host.is_some() && why.is_none();
    if !crate::shell::pane_focus::keys_taken(ctx) {
        let key = |k| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        if key(egui::Key::Escape) {
            out = Out::Cancel;
        } else if ready && key(egui::Key::Enter) {
            out = Out::Move;
        }
    }
    let line = tr("cmd.mod.change_host", &[]);
    let pick = tr("rebar_move.why.no_host", &[]);
    // a host that does not take it says why without a hover
    let under = match (host, why) {
        (None, _) => pick.clone(),
        (Some(_), Some(w)) => w.to_string(),
        (Some(_), None) => tr("cmd.mod.change_host.desc", &[]),
    };
    let (mv, no) = (tr("rebar_move.move", &[]), tr("rebar_move.cancel", &[]));
    rebar_ui::corner_bar(ctx, "comp.host_bar", ready, &line, &under, |ui, th| {
        let r = crate::ui_kit::primary_button(ui, mv.as_str(), ready).why_off("pick");
        if r.why_hover(why.map_or(pick, str::to_string)).clicked() {
            out = Out::Move;
        }
        if Button::quiet(&no).show(ui, th).on_hover_text("Esc").clicked() {
            out = Out::Cancel;
        }
    });
    out
}

/// Dimensions that lost what they measure.
pub(crate) fn detached(m: &Model) -> Vec<i64> {
    let rows = || -> rusqlite::Result<Vec<i64>> {
        m.sql().prepare("SELECT dim FROM dim_geo WHERE orphan=1")?.query_map([], |r| r.get(0))?.collect()
    };
    rows().unwrap_or_default()
}

/// The status after the change; `lost` dimensions are named as a deletion names them.
fn done(lost: usize) -> (Severity, String) {
    let text = tr("fe.host.changed", &[]);
    if lost == 0 {
        return (Severity::Info, text);
    }
    let list = crate::tr_n("del.k.dim", lost as u64);
    (Severity::Warning, format!("{text}. {} · Ctrl+Z", tr("del.also", &[("list", &list)])))
}

/// One undo step; false: refused, nothing changed, the reason is in the status.
fn act(app: &mut EditorApp, el: Sel, host: CompHost) -> bool {
    let before = detached(&app.ed.model);
    match app.ed.run_op(OpFn(Arc::new(move |m: &mut Model| rehost(m, el, host)))) {
        Ok(()) => {
            app.ed.selection = vec![el];
            app.view.e3.sel = Target::from_sel(el).into_iter().collect();
            let lost = detached(&app.ed.model).iter().filter(|d| !before.contains(d)).count();
            let (sev, text) = done(lost);
            app.ed.say(sev, text);
            true
        }
        Err(e) => {
            app.ed.say(Severity::Refusal, text(&e));
            false
        }
    }
}

fn exists(m: &Model, el: Sel) -> bool {
    match el {
        Sel::Comp(c) => m.component(c).is_ok(),
        Sel::Opening(o) => m.opening_swing(o).is_ok(),
        _ => false,
    }
}

pub fn ui(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut p) = PICK.with(|p| p.borrow_mut().take()) else { return };
    let host = picked(app);
    let fresh = (app.ed.revision, crate::ui_lang(), host);
    if p.seen != Some(fresh) {
        // an undo, a deletion or another project took it away
        if !exists(&app.ed.model, p.el) {
            return;
        }
        p.why = host.and_then(|h| refusal(&app.ed.model, p.el, h)).map(|e| text(&e));
        p.seen = Some(fresh);
    }
    let done = match (bar(ctx, host, p.why.as_deref()), host) {
        (Out::Cancel, _) => true,
        (Out::Move, Some(h)) => act(app, p.el, h),
        _ => false,
    };
    if !done {
        PICK.with(|s| *s.borrow_mut() = Some(p));
    }
}

#[cfg(test)]
#[path = "comp_host_ui_tests.rs"]
mod tests;
