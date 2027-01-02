// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Properties of a steel joint: its preliminary check with the forces of the frame calculation.
//! The design strengths are the user's and are kept in the project; none is built in.

use crate::fault::Said as _;
use std::sync::Arc;

use ddc_calc::joint::{joint_forces_watched, missing, verdict, JointError, JointForces, MemberResult, Verdict};
use ddc_fem::{Stage, Watch};
use ddc_geom::steel::load::{covered, Strengths};
use ddc_geom::steel::ConnKind;

use crate::editor::{Editor, OpFn, Sel};
use crate::jobs::{JobView, Progress};
use crate::loads_ui::number;
use crate::shell::EditorApp;
use crate::tr;
use crate::ui_kit::{self, NumKind};
use crate::units::Units;

/// Project setting with the strengths, Pa.
const KEY: &str = "joint.strengths";
/// No steel comes near it: a slip of the unit stays out.
const MAX_PA: f64 = 3e9;

/// (stress, force, moment) as (unit, SI per unit).
fn unit(u: Units) -> [(&'static str, f64); 3] {
    match u {
        Units::Metric => [("MPa", 1e6), ("kN", 1e3), ("kN\u{b7}m", 1e3)],
        Units::Imperial => [("ksi", 6_894_757.3), ("kip", 4448.221_6), ("kip\u{b7}ft", 1355.817_9)],
    }
}

fn with(v: f64, (name, k): (&str, f64), places: usize) -> String {
    format!("{} {name}", number(v / k, places))
}

const FIELDS: [(&str, &str); 4] =
    [("shear", "joint.f_shear"), ("tension", "joint.f_tension"), ("bearing", "joint.f_bearing"), ("weld", "joint.f_weld")];

fn stored(ed: &Editor) -> [f64; 4] {
    let j = ed.model.calc_setting(KEY).ok().flatten().unwrap_or_default();
    FIELDS.map(|(k, _)| j[k].as_f64().filter(|v| *v > 0.0 && *v <= MAX_PA).unwrap_or(0.0))
}

fn strengths(v: [f64; 4]) -> Strengths {
    let [shear, tension, bearing, weld] = v.map(|x| (x > 0.0).then_some(x));
    Strengths { shear, tension, bearing, weld }
}

fn store(ed: &mut Editor, v: [f64; 4]) -> bool {
    let set: serde_json::Map<_, _> =
        FIELDS.iter().zip(v).filter(|x| x.1 > 0.0).map(|(f, x)| (f.0.to_string(), serde_json::json!(x))).collect();
    let j = (!set.is_empty()).then_some(serde_json::Value::Object(set));
    match ed.run_op(OpFn(Arc::new(move |m: &mut ddc_model::Model| m.set_calc_setting(KEY, j.as_ref())))) {
        Ok(()) => {
            ed.revision += 1;
            true
        }
        Err(e) => {
            ed.status = Some(crate::said(&e));
            false
        }
    }
}

/// The last calculation: of which joint, on which state of the model.
#[derive(Clone)]
struct Last {
    conn: i64,
    key: (u64, u64),
    got: Result<Arc<JointForces>, String>,
}

#[derive(Default)]
pub struct State {
    last: Option<Last>,
    /// The joint and the state of the model the running job works on.
    run: Option<(i64, (u64, u64))>,
}

/// What the person pressed in Properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Run(i64),
    Cancel,
}

pub const TITLE: &str = "joint.title";
pub const STAGES: &[&str] =
    &["save.stage.snapshot", "joint.stage.frame", "joint.stage.equations", "joint.stage.cases", "joint.stage.combos"];

/// The strengths do not change the forces: a calculation, done or running, stays good.
fn store_strengths(ed: &mut Editor, st: &mut State, v: [f64; 4]) -> bool {
    let old = ed.cache_key();
    let ok = store(ed, v);
    if ok {
        let keys = st.last.iter_mut().map(|l| &mut l.key).chain(st.run.iter_mut().map(|r| &mut r.1));
        keys.filter(|k| **k == old).for_each(|k| *k = ed.cache_key());
    }
    ok
}

fn reason(e: &JointError) -> String {
    let key = match e {
        JointError::Kind => "joint.err.kind",
        JointError::NoLoads => "joint.err.no_loads",
        JointError::NoForces => "joint.err.no_forces",
        JointError::Calc(ddc_calc::CalcError::Blocked(v)) => {
            let codes: Vec<&str> = v.iter().filter(|i| i.blocking).map(|i| i.code).collect();
            match crate::modal_run::refusal(&codes) {
                "modal.err.other" => "joint.err.calc",
                k => k,
            }
        }
        JointError::Calc(_) => "joint.err.calc",
    };
    tr(key, &[("why", &e.in_words())])
}

fn calculate(ed: &mut Editor, conn: i64, watch: Watch) -> Result<JointForces, JointError> {
    let filters = crate::ai::modify_plan::load_filters(ed);
    ed.model.set_load_filters(filters);
    let filters = ed.model.load_filters();
    let find = |q: &str| {
        filters.iter().find(|f| f.0 == q).map_or_else(|| Err("the query was not run".to_string()), |f| f.1.clone())
    };
    joint_forces_watched(&ed.model, conn, Some(&find), watch)
}

/// Tells the task card what the solver does; false once Cancel was pressed.
fn report(c: &Progress, now: &mut Option<Stage>, s: Stage, done: usize, all: usize) -> bool {
    if *now != Some(s) {
        *now = Some(s);
        let (key, lo, hi) = match s {
            Stage::Equations => (STAGES[2], 0.2, 0.7),
            Stage::Cases => (STAGES[3], 0.7, 0.9),
            Stage::Combos => (STAGES[4], 0.9, 1.0),
        };
        c.phase(key, lo, hi);
        c.set_total(all as u64);
    }
    c.set(done as u64);
    !c.is_cancelled()
}

/// A solve that Cancel stopped is a cancelled job, not a frame that could not be calculated.
fn work(
    ed: &mut Editor,
    conn: i64,
    c: &Progress,
    mut seen: impl FnMut(Stage),
) -> Result<Result<JointForces, JointError>, String> {
    let mut now = None;
    let r = calculate(ed, conn, &mut |s, done, all| {
        seen(s);
        report(c, &mut now, s, done, all)
    });
    if c.is_cancelled() {
        return Err(crate::jobs::CANCELLED.into());
    }
    Ok(r)
}

/// Calculates on a copy of the project off the UI thread, with the task card and its Cancel.
pub fn start(a: &mut EditorApp, conn: i64) -> bool {
    let started = crate::export_job::start_copy(
        a,
        TITLE,
        STAGES,
        None,
        move |ed, c| work(ed, conn, c, |_| {}),
        move |a, r: Result<Result<JointForces, JointError>, String>| {
            let Some((conn, key)) = a.joint_calc.run.take() else { return };
            let got = match r {
                Ok(Ok(f)) => Ok(Arc::new(f)),
                Ok(Err(e)) => Err(reason(&e)),
                Err(e) => Err(tr("joint.err.calc", &[("why", &e)])),
            };
            a.joint_calc.last = Some(Last { conn, key, got });
        },
    );
    if crate::export_job::writes_project(a, started) {
        a.joint_calc.run = Some((conn, a.ed.cache_key()));
    }
    started
}

/// The Properties section; starts and cancels what the person asked for.
pub fn panel(ui: &mut egui::Ui, a: &mut EditorApp) {
    let job = crate::export_job::view(a).filter(|v| v.title == TITLE);
    match props(ui, &a.sh.cat, &mut a.ed, &mut a.joint_calc, job.as_ref()) {
        Some(Act::Run(conn)) => _ = start(a, conn),
        Some(Act::Cancel) => crate::export_job::cancel(a),
        None => {}
    }
}

/// Joints of the one selected element: a part of a joint, or a member with its joints.
fn joints(ed: &Editor) -> Vec<(i64, ConnKind)> {
    let [sel] = ed.selection.as_slice() else { return vec![] };
    let key = match sel {
        Sel::Ext(crate::scene_ids::EXT_SOLID, id) => Some(("solid".to_string(), *id)),
        s => crate::loads_ui::targets(std::slice::from_ref(s))
            .pop()
            .map(|(t, id)| (if t == "col" { "column".to_string() } else { t }, id)),
    };
    let Some((table, id)) = key else { return vec![] };
    ed.model.steel_conns_of(&table, id).unwrap_or_default().into_iter().map(|(id, s)| (id, s.kind)).collect()
}

fn at(id: &str) -> egui::Id {
    egui::Id::new(("ddc.joint_calc", id.to_string()))
}

fn props(
    ui: &mut egui::Ui,
    cat: &ddc_ui::Catalog,
    ed: &mut Editor,
    st: &mut State,
    job: Option<&JobView>,
) -> Option<Act> {
    if ed.selection.len() != 1 {
        return None;
    }
    let key = (ed.cache_key(), ed.selection.clone());
    let list = match ui.data(|d| d.get_temp::<(((u64, u64), Vec<Sel>), Vec<(i64, ConnKind)>)>(at("list"))) {
        Some(c) if c.0 == key => c.1,
        _ => {
            let v = joints(ed);
            ui.data_mut(|d| d.insert_temp(at("list"), (key, v.clone())));
            v
        }
    };
    if list.is_empty() {
        return None;
    }
    let mut rows_ui = ui_kit::section(ui, &tr("joint.title", &[]))?;
    let ui = rows_ui.ui();
    let ru = crate::ui_is_ru();
    let mut n = ui.data(|d| d.get_temp::<usize>(at("which"))).unwrap_or(0).min(list.len() - 1);
    if list.len() > 1 {
        let names: Vec<String> =
            list.iter().map(|(id, k)| format!("{} {id}", crate::steel_text::type_name(ru, *k))).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        ui_kit::props(ui, "joint.which", |ui| {
            ui_kit::kv_dropdown(ui, &tr("joint.which", &[]), "joint.which", &mut n, &names);
        });
        ui.data_mut(|d| d.insert_temp(at("which"), n));
    }
    let (conn, kind) = list[n];
    if !covered(kind).0 {
        ui.label(egui::RichText::new(tr("joint.err.kind", &[])).weak());
        return None;
    }
    let u = ed.tool.units;
    let [stress, ..] = unit(u);
    let mut v = stored(ed);
    let mut typed = false;
    ui_kit::props(ui, "joint.strengths", |ui| {
        for ((_, label), x) in FIELDS.iter().zip(&mut v) {
            let mut shown = *x / stress.1;
            let num = NumKind::Plain { decimals: 1, step: 5.0 };
            if ui_kit::kv_field(ui, at(label), &tr(label, &[]), &mut shown, num, 0.0, MAX_PA / stress.1, stress.0) {
                *x = shown * stress.1;
                typed = true;
            }
        }
    });
    ui.label(egui::RichText::new(tr("joint.yours", &[])).weak());
    if typed {
        store_strengths(ed, st, v);
    }
    if let Some(v) = job {
        let clock = crate::jobs::clock(v.elapsed);
        let text = format!("{} \u{b7} {clock}", crate::shell::tasks_ui::run_info(cat, v));
        ui.label(ddc_ui::rtl::display(&text));
        return ui_kit::secondary_button(ui, tr("job.cancel", &[])).clicked().then_some(Act::Cancel);
    }
    if ui_kit::secondary_button(ui, tr("joint.run", &[])).clicked() {
        return Some(Act::Run(conn));
    }
    let l = st.last.as_ref().filter(|l| l.conn == conn)?;
    if l.key != ed.cache_key() {
        ui.label(tr("joint.stale", &[]));
        return None;
    }
    match &l.got {
        Err(why) => {
            ui.colored_label(ui.visuals().error_fg_color, ddc_ui::rtl::display(why));
        }
        Ok(f) => result(ui, f, strengths(v), u),
    }
    None
}

/// The answer for the whole joint: (text, is it a failure). It never says that the joint is fine.
fn overall(f: &JointForces, s: Strengths) -> Vec<(String, bool)> {
    let res = f.check(&s);
    let mut out = vec![];
    if verdict(&res) == Verdict::Fails {
        out.push((tr("joint.fails", &[]), true));
    }
    out.push((tr("joint.open", &[]), false));
    let m = missing(&res, &s);
    let names: Vec<String> = FIELDS
        .iter()
        .zip([m.shear, m.tension, m.bearing, m.weld])
        .filter(|x| x.1)
        .map(|((_, label), _)| tr(label, &[]))
        .collect();
    if !names.is_empty() {
        out.push((tr("joint.open.strengths", &[("list", &names.join(", "))]), false));
    }
    out
}

fn percent(r: f64) -> String {
    // rounded up: 100.2 % never reads as 100 %
    format!("{} %", number((r * 100.0 - 1e-6).ceil().max(0.0), 0))
}

/// The lines under the button, plain: (text, is it a failure).
fn lines(f: &JointForces, s: Strengths, u: Units) -> Vec<(String, bool)> {
    let [stress, force, moment] = unit(u);
    let mut out = vec![];
    let res = f.check(&s);
    if res.is_empty() {
        return vec![(tr("joint.err.kind", &[]), false)];
    }
    for r in &res {
        if res.len() > 1 {
            let (table, id) = &f.members[r.member];
            let table = if table == "column" { "col" } else { table };
            out.push((format!("{} {id}", tr(&format!("elem.{table}.one"), &[])), false));
        }
        member(&mut out, r, u, [stress, force]);
    }
    let pinned = matches!(f.conn.kind, ConnKind::Pinned | ConnKind::StairStringer);
    let m = res.iter().map(|r| r.moment).fold(0.0, f64::max);
    // half a unit is less than anybody designs for
    if pinned && m > 0.5 * moment.1 {
        out.push((tr("joint.note.pin", &[("m", &with(m, moment, 1))]), false));
    }
    if !f.factored {
        out.push((tr("joint.note.cases", &[]), false));
    }
    if f.status != "ok" {
        out.push((tr("joint.note.suspect", &[]), true));
    }
    if !covered(f.conn.kind).1 {
        out.push((tr("joint.note.welds", &[]), false));
    }
    out
}

fn leg(m: f64, u: Units) -> String {
    let n = crate::units::format_length(m, u);
    match u {
        Units::Metric => format!("{n} {}", crate::units::unit_label(u)),
        Units::Imperial => n,
    }
}

fn member(out: &mut Vec<(String, bool)>, r: &MemberResult, u: Units, [stress, force]: [(&str, f64); 2]) {
    let used = |key: &str, x: Option<f64>| x.map(|x| (tr(key, &[("p", &percent(x))]), x > 1.0));
    for b in &r.bolts {
        let key = if b.of.anchor { "joint.anchors" } else { "joint.bolts" };
        let args = [
            ("n", b.of.count.to_string()),
            ("size", b.of.size.clone()),
            ("v", with(b.of.shear, force, 1)),
            ("t", with(b.of.tension, force, 1)),
            ("set", b.set.clone()),
        ];
        out.push((tr(key, &args.each_ref().map(|a| (a.0, a.1.as_str()))), false));
        out.extend(used("joint.use.bolts", b.of.ratio));
        if let Some(w) = &b.bearing {
            let (text, bad) = (tr("joint.use.bearing", &[("p", &percent(w.of))]), w.of > 1.0);
            // the line above names the set of the bolts
            out.push((if w.set == b.set { text } else { format!("{text} ({})", w.set) }, bad));
        }
    }
    if let Some(w) = &r.weld {
        let args = [("leg", leg(w.of.leg, u)), ("s", with(w.of.stress, stress, 1)), ("set", w.set.clone())];
        out.push((tr("joint.weld", &args.each_ref().map(|a| (a.0, a.1.as_str()))), false));
        out.extend(used("joint.use.weld", w.of.ratio));
    }
    if r.unmet {
        out.push((tr("joint.note.unmet", &[]), true));
    }
}

fn result(ui: &mut egui::Ui, f: &JointForces, s: Strengths, u: Units) {
    for (text, bad) in overall(f, s) {
        let v = ui.visuals();
        let color = if bad { v.error_fg_color } else { v.warn_fg_color };
        ui.colored_label(color, egui::RichText::new(ddc_ui::rtl::display(&text)).strong());
    }
    for (text, bad) in lines(f, s, u) {
        let text = ddc_ui::rtl::display(&text);
        match bad {
            true => ui.colored_label(ui.visuals().error_fg_color, text),
            false => ui.label(text),
        };
    }
    ui.label(egui::RichText::new(ddc_ui::rtl::display(&tr("joint.basis", &[]))).weak());
}

#[cfg(test)]
#[path = "joint_calc_tests.rs"]
mod tests;
