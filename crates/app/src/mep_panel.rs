// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lower part of the properties of a selected run: the parts joined to it and a size for a given
//! flow. The size is only proposed; the button writes it.

use crate::editor::{Editor, OpFn, Sel};
use crate::{hvac_units, tr, ui_kit};
use ddc_model::{Error, JointAt, MepDomain, MepScope, Model, RunLimit, RunSpec, SizePlan, SizeTry};
use ddc_ui::widgets::field::format_number;
use ddc_ui::widgets::NumberFormat;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Joints listed before the rest is only counted.
const SHOWN: usize = 24;

/// Writes the edited run; the words for the status line.
pub(crate) fn set_run(ed: &mut Editor, id: i64, s: RunSpec) -> String {
    let r = ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.mep_set_run(id, &s))));
    said(r.map(|()| tr("mep3d.changed", &[])))
}

/// Moves the run and all it is joined to into another system.
pub(crate) fn set_system(ed: &mut Editor, id: i64, system: i64) -> String {
    let moved = Arc::new(AtomicUsize::new(0));
    let n = moved.clone();
    let r = ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        n.store(m.mep_set_run_system(id, system)?, Ordering::Relaxed);
        Ok(())
    })));
    said(r.map(|()| match moved.load(Ordering::Relaxed) {
        0 | 1 => tr("mep3d.changed", &[]),
        n => tr("mep.panel.system_moved", &[("n", &n.to_string())]),
    }))
}

fn said(r: Result<String, Error>) -> String {
    r.unwrap_or_else(|e| tr("mep3d.not_changed", &[("e", &crate::elem::mep::explain(&e))]))
}

/// A row of the joined parts: where, what, and the element a click selects.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    at: JointAt,
    text: String,
    sel: Option<Sel>,
}

fn parts(ed: &Editor, id: i64) -> Result<Vec<Part>, Error> {
    let cat = crate::mep3d::cat(crate::ui_lang());
    let mut out = vec![];
    for j in ed.model.mep_run_joints(id)? {
        let mut add = |text: String, sel: Option<Sel>| out.push(Part { at: j.at, text, sel });
        if let Some((comp, connector)) = &j.port {
            let name = crate::fam_swap_ui::family_of(&ed.model, *comp).unwrap_or_else(|| format!("#{comp}"));
            add(format!("{name} \u{b7} {connector}"), Some(Sel::Comp(*comp)));
        }
        for r in &j.runs {
            let size = hvac_units::size_text(&ed.model.mep_run(*r)?.size_label(), ed.tool.units, cat);
            add(format!("{size} #{r}"), Some(Sel::Mep(*r)));
        }
        if j.capped {
            add(tr("fit.capped", &[]), None);
        } else if j.open() {
            add(tr("mep.panel.open", &[]), None);
        }
    }
    Ok(out)
}

/// What the run is joined to at its ends and along it; a click selects the part.
pub(crate) fn joined(ui: &mut egui::Ui, ed: &mut Editor, id: i64) {
    type Kept = ((u64, u64), Arc<Result<Vec<Part>, String>>);
    let key = egui::Id::new(("mep_panel.joined", id));
    let rk = ed.cache_key();
    let rows = match ui.data(|d| d.get_temp::<Kept>(key)).filter(|c| c.0 == rk) {
        Some(c) => c.1,
        None => {
            let v = Arc::new(parts(ed, id).map_err(|e| crate::elem::mep::explain(&e)));
            ui.data_mut(|d| d.insert_temp::<Kept>(key, (rk, v.clone())));
            v
        }
    };
    ui_kit::group_title(ui, &tr("mep.panel.joined", &[]));
    let rows = match rows.as_ref() {
        Ok(r) => r,
        Err(e) => {
            ui_kit::warn_note(ui, e.clone());
            return;
        }
    };
    let mut go = None;
    ui_kit::props(ui, "mep_run_joined", |ui| {
        for (i, p) in rows.iter().take(SHOWN).enumerate() {
            let at = match p.at {
                JointAt::Start => "fit.start",
                JointAt::End => "fit.end",
                JointAt::Branch => "mep.panel.branch",
            };
            ui.push_id(("mep_joint", id, i), |ui| {
                ui_kit::kv_widget(ui, &tr(at, &[]), |ui| match &p.sel {
                    Some(s) => {
                        if ui_kit::link(ui, p.text.as_str()).clicked() {
                            go = Some(*s);
                        }
                    }
                    None => {
                        ui.label(p.text.as_str());
                    }
                });
            });
        }
    });
    if rows.len() > SHOWN {
        ui.label(format!("+{}", rows.len() - SHOWN));
    }
    let level = match &go {
        Some(Sel::Mep(r)) => ed.model.mep_run(*r).ok().map(|s| s.level),
        Some(Sel::Comp(c)) => ed.model.component(*c).ok().map(|s| s.level),
        _ => None,
    };
    if let (Some(s), Some(level)) = (go, level) {
        ed.set_level(level);
        ed.selection = vec![s];
    }
}

/// Runs marked to take the size of run `from`, waiting for the user's yes.
#[derive(Clone, Debug)]
struct Marked {
    from: i64,
    runs: Vec<i64>,
    /// A fall of the branch (percent, towards the other end); None: the size of run `from`.
    fall: Option<(f64, bool)>,
    /// Every run of the scope; a size goes to those of other levels only when asked.
    every: Vec<i64>,
}

fn marked_id() -> egui::Id {
    egui::Id::new("mep_panel.line")
}

/// The runs of a scope that do not have the size of run `id` yet, and all runs of the scope.
fn other_sizes(m: &Model, id: i64, scope: MepScope) -> Result<(usize, Vec<i64>), Error> {
    let size = |s: RunSpec| (s.section.shape, s.dn, s.material);
    let own = size(m.mep_run(id)?);
    let runs = m.mep_line(id, scope)?;
    let other = runs.iter().filter(|r| m.mep_run(**r).is_ok_and(|s| size(s) != own)).count();
    Ok((other, runs))
}

/// Selects the runs, so that every view shows what would change.
pub(crate) fn mark(ctx: &egui::Context, ed: &mut Editor, from: i64, runs: Vec<i64>, fall: Option<(f64, bool)>) {
    let every = runs.clone();
    // a fall moves the whole branch, or it would come apart
    let runs = if fall.is_none() { on_view_level(ed, from, runs) } else { runs };
    put_mark(ctx, ed, Marked { from, runs, fall, every });
}

fn put_mark(ctx: &egui::Context, ed: &mut Editor, m: Marked) {
    ed.selection = m.runs.iter().map(|&r| Sel::Mep(r)).collect();
    ctx.data_mut(|d| d.insert_temp(marked_id(), m));
}

/// The runs of the level in view, and the run the user started from.
fn on_view_level(ed: &Editor, from: i64, runs: Vec<i64>) -> Vec<i64> {
    runs.into_iter().filter(|&r| r == from || ed.model.mep_run(r).is_ok_and(|s| s.level == ed.level)).collect()
}

/// Names of the levels, other than the shown one, that the runs are on or pass.
fn other_levels(ed: &Editor, runs: &[i64]) -> Vec<String> {
    let levels = ed.levels();
    let mut out: Vec<String> = vec![];
    let mut add = |id: i64| {
        if let Some(l) = levels.iter().find(|l| l.0 == id && id != ed.level) {
            if !out.contains(&l.1) {
                out.push(l.1.clone());
            }
        }
    };
    for s in runs.iter().filter_map(|&r| ed.model.mep_run(r).ok()) {
        add(s.level);
        // a riser passes the levels between its ends
        for w in s.points.windows(2) {
            let (lo, hi) = (w[0].2.min(w[1].2), w[0].2.max(w[1].2));
            if (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) < 1e-3 {
                levels.iter().filter(|l| l.2 > lo + 1e-6 && l.2 < hi - 1e-6).for_each(|l| add(l.0));
            }
        }
    }
    out
}

/// The fall the selected run has, as a positive percent.
fn fall_of(s: &RunSpec) -> f64 {
    if s.slope.abs() > 1e-9 {
        s.slope.abs()
    } else {
        ddc_model::run_slope_pct(s)
    }
}

/// Invert levels (inside bottom) of a pipe at its first and last point.
fn invert(s: &RunSpec) -> Option<(f64, f64)> {
    let pts = (s.section.domain == MepDomain::Pipe).then(|| s.pts())?;
    let r = s.section.inner().wh().1 / 2.0;
    Some((pts.first()?.z - r, pts.last()?.z - r))
}

/// Writes the fall; what the status line says, with the structure the moved runs go through.
fn give_fall(ed: &mut Editor, from: i64, pct: f64, reverse: bool) -> String {
    let fall = match ed.model.mep_fall_plan(from, pct, reverse) {
        Ok(f) => Arc::new(f),
        Err(e) => return said(Err(e)),
    };
    let plan = fall.clone();
    let r = ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.mep_apply_fall(&plan).map(|_| ()))));
    if r.is_err() {
        return said(r.map(|()| String::new()));
    }
    let mut out = vec![tr("mep.line.fall_done", &[("n", &fall.runs.len().to_string())])];
    let mut through = 0;
    let mut other = vec![];
    for (id, _) in &fall.runs {
        for (key, n) in crate::tools::mep::crossing(ed, *id) {
            match n {
                Some(n) => through += n,
                None if !other.contains(&key) => other.push(key),
                None => {}
            }
        }
    }
    if through > 0 {
        out.push(format!("{}: {through}", tr("clash.title", &[])));
    }
    out.extend(other.into_iter().map(|k| tr(k, &[])));
    out.join(" \u{b7} ")
}

/// Gives the marked runs the size; the words for the status line.
fn give_size(ed: &mut Editor, from: i64, runs: Vec<i64>) -> String {
    let changed = Arc::new(AtomicUsize::new(0));
    let n = changed.clone();
    let r = ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        n.store(m.mep_set_line_size(from, &runs)?, Ordering::Relaxed);
        Ok(())
    })));
    said(r.map(|()| tr("mep.line.done", &[("n", &changed.load(Ordering::Relaxed).to_string())])))
}

/// The buttons that carry the size of a run along its line or through its system.
pub(crate) fn whole_line(ui: &mut egui::Ui, ed: &mut Editor, id: i64, spec: &RunSpec) {
    type Found = Arc<Vec<(&'static str, Vec<i64>)>>;
    let key = egui::Id::new(("mep_panel.scopes", id));
    let rk = ed.cache_key();
    let found: Found = match ui.data(|d| d.get_temp::<((u64, u64), Found)>(key)).filter(|c| c.0 == rk) {
        Some(c) => c.1,
        None => {
            let mut v = vec![];
            for (scope, text) in [(MepScope::Line, "mep.line.branch"), (MepScope::System, "mep.line.system")] {
                if let Ok((other, runs)) = other_sizes(&ed.model, id, scope) {
                    if other > 0 {
                        v.push((text, runs));
                    }
                }
            }
            let v: Found = Arc::new(v);
            ui.data_mut(|d| d.insert_temp(key, (rk, v.clone())));
            v
        }
    };
    if let Some((a, b)) = invert(spec) {
        let len = |z: f64| crate::units::format_length(z, ed.tool.units);
        ui.label(tr("mep.invert", &[("a", &len(a)), ("b", &len(b))]));
    }
    let pct = fall_of(spec);
    if spec.section.domain == MepDomain::Pipe && pct > 0.0 {
        let th = ddc_ui::theme::of(ui.ctx());
        if ddc_ui::widgets::Button::secondary(&tr("mep.line.fall", &[])).show(ui, &th).clicked() {
            match ed.model.mep_fall_plan(id, pct, false) {
                Ok(f) => {
                    let runs = f.runs.iter().map(|r| r.0).chain([id]).collect::<std::collections::BTreeSet<_>>();
                    mark(ui.ctx(), ed, id, runs.into_iter().collect(), Some((pct, false)));
                }
                Err(e) => ed.status = Some(said(Err(e))),
            }
        }
    }
    if found.is_empty() {
        return;
    }
    ui_kit::group_title(ui, &hvac_units::size_text(&spec.size_label(), ed.tool.units, crate::mep3d::cat(crate::ui_lang())));
    let th = ddc_ui::theme::of(ui.ctx());
    for (text, runs) in found.iter() {
        if ddc_ui::widgets::Button::secondary(&tr(text, &[])).show(ui, &th).clicked() {
            mark(ui.ctx(), ed, id, runs.clone(), None);
        }
    }
}

/// The question about the marked runs, in place of the properties while they stay selected.
pub(crate) fn pending(ui: &mut egui::Ui, ed: &mut Editor) -> bool {
    let Some(p) = ui.data(|d| d.get_temp::<Marked>(marked_id())) else { return false };
    let still = ed.selection.len() == p.runs.len() && ed.selection.iter().zip(&p.runs).all(|(s, r)| *s == Sel::Mep(*r));
    let Some(spec) = still.then(|| ed.model.mep_run(p.from).ok()).flatten() else {
        ui.data_mut(|d| d.remove::<Marked>(marked_id()));
        return false;
    };
    let n = p.runs.len().to_string();
    let text = match p.fall {
        None => {
            let size = hvac_units::size_text(&spec.size_label(), ed.tool.units, crate::mep3d::cat(crate::ui_lang()));
            tr("mep.line.confirm", &[("n", &n), ("size", &size)])
        }
        Some((pct, reverse)) => match ed.model.mep_fall_plan(p.from, pct, reverse) {
            Ok(f) => {
                let z = crate::units::format_length(f.outlet.2, ed.tool.units);
                let pct = crate::units::fmt_num_lang(pct, 1, crate::ui_lang());
                let mut text = tr("mep.line.fall_confirm", &[("n", &n), ("s", &pct), ("z", &z)]);
                if f.odd > 0 {
                    text = format!("{text} {}", tr("mep.line.fall_odd", &[("n", &f.odd.to_string())]));
                }
                text
            }
            Err(e) => said(Err(e)),
        },
    };
    ui.add(egui::Label::new(text).wrap());
    let levels = other_levels(ed, &p.every);
    if !levels.is_empty() {
        let text = tr("mep.line.levels", &[("levels", &levels.join(", "))]);
        if p.fall.is_some() {
            ui.add(egui::Label::new(text).wrap());
        } else {
            let mut all = p.runs.len() == p.every.len();
            let th = ddc_ui::theme::of(ui.ctx());
            // the kit checkbox cuts a long label; this one wraps and still flips on a click
            let flipped = ui.horizontal_top(|ui| {
                let boxed = ddc_ui::widgets::checkbox_bare(ui, &th, &mut all, false, &text).changed();
                let named = ui.add(egui::Label::new(&text).wrap().sense(egui::Sense::CLICK)).clicked();
                if named {
                    all = !all;
                }
                boxed || named
            });
            if flipped.inner {
                let runs = if all { p.every.clone() } else { on_view_level(ed, p.from, p.every.clone()) };
                put_mark(ui.ctx(), ed, Marked { runs, ..p.clone() });
                return true;
            }
        }
    }
    let th = ddc_ui::theme::of(ui.ctx());
    let yes = ddc_ui::widgets::Button::secondary(&tr("mep.line.apply", &[])).show(ui, &th).clicked();
    let turn = p.fall.filter(|_| ddc_ui::widgets::Button::secondary(&tr("mep.line.fall_turn", &[])).show(ui, &th).clicked());
    let no = ddc_ui::widgets::Button::secondary(&tr("mep.line.cancel", &[])).show(ui, &th).clicked();
    if yes {
        ed.status = Some(match p.fall {
            None => give_size(ed, p.from, p.runs.clone()),
            Some((pct, reverse)) => give_fall(ed, p.from, pct, reverse),
        });
        ed.big.edit = None;
    }
    if let Some((pct, reverse)) = turn {
        match ed.model.mep_fall_plan(p.from, pct, !reverse) {
            Ok(f) => {
                let runs = f.runs.iter().map(|r| r.0).chain([p.from]).collect::<std::collections::BTreeSet<_>>();
                mark(ui.ctx(), ed, p.from, runs.into_iter().collect(), Some((pct, !reverse)));
            }
            Err(e) => ed.status = Some(said(Err(e))),
        }
    } else if yes || no {
        ui.data_mut(|d| d.remove::<Marked>(marked_id()));
        ed.selection = vec![Sel::Mep(p.from)];
    }
    true
}

/// What the user asks a size for; kept per run while the program is open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Ask {
    /// Air m3/h, water l/s.
    flow: f64,
    by_loss: bool,
    /// m/s and Pa/m
    speed: f64,
    loss: f64,
}

impl Ask {
    fn limit(&self) -> RunLimit {
        if self.by_loss { RunLimit::Loss(self.loss) } else { RunLimit::Speed(self.speed) }
    }
}

/// The calculation of one size, in SI units.
fn working(t: &SizeTry, nf: NumberFormat) -> String {
    let n = |v: f64, d: usize| format_number(v, d, nf);
    format!(
        "{}: A = {} m\u{b2}, v = Q / A = {} m/s, Re = v \u{b7} d / \u{3bd} = {}, \u{3bb} = {}, R = \u{3bb} / d \u{b7} \u{3c1}v\u{b2} / 2 = {} Pa/m",
        t.label,
        n(t.area, 5),
        n(t.speed, 2),
        n(t.re, 0),
        n(t.lambda, 4),
        n(t.loss, 2),
    )
}

fn constants(p: &SizePlan, nf: NumberFormat) -> String {
    let n = |v: f64, d: usize| format_number(v, d, nf);
    format!(
        "\u{3c1} = {} kg/m\u{b3}, \u{3bd} = {} mm\u{b2}/s, k = {} mm",
        n(p.rho, 1),
        n(p.nu * 1e6, 3),
        n(p.rough * 1e3, 4),
    )
}

/// Size for a flow at an allowed speed or pressure loss, from the sizes the project has.
pub(crate) fn sizing(ui: &mut egui::Ui, ed: &mut Editor, id: i64, spec: &RunSpec) {
    if !matches!(spec.section.domain, MepDomain::Duct | MepDomain::Pipe) {
        return;
    }
    ddc_ui::widgets::Collapsing::new(tr("mep.panel.size", &[]))
        .id_salt("mep_run_size")
        .show(ui, |ui| sizing_body(ui, ed, id, spec));
}

fn sizing_body(ui: &mut egui::Ui, ed: &mut Editor, id: i64, spec: &RunSpec) {
    let lang = crate::ui_lang();
    let (cat, nf, u) = (crate::mep3d::cat(lang), NumberFormat::for_lang(lang), ed.tool.units);
    let key = egui::Id::new(("mep_panel.ask", id));
    let mut ask = ui.data(|d| d.get_temp::<Ask>(key)).unwrap_or_else(|| Ask {
        // what the connected devices ask for, when the network knows it
        flow: ed
            .model
            .mep_check(spec.system)
            .ok()
            .and_then(|c| c.runs.into_iter().find(|r| r.run == id))
            .map_or(0.0, |r| r.flow),
        ..Ask::default()
    });
    let water = spec.section.domain == MepDomain::Pipe;
    let flow = hvac_units::of(if water { "l/s" } else { "m3/h" }, u);
    let speed = hvac_units::of("m/s", u);
    let plain = |decimals: usize, step: f64| ui_kit::NumKind::Plain { decimals, step };
    ui_kit::props(ui, "mep_run_size", |ui| {
        let mut q = flow.shown(ask.flow);
        let k = tr("mep.col.flow", &[]);
        if ui_kit::kv_field(ui, key.with("flow"), &k, &mut q, plain(flow.decimals, 1.0), 0.0, 1e7, &flow.name(cat)) {
            ask.flow = flow.stored(q);
        }
        let kinds = [tr("mep.panel.speed", &[]), tr("mep.panel.loss", &[])];
        let mut sel = usize::from(ask.by_loss);
        ui_kit::kv_dropdown(ui, &tr("mep.panel.limit", &[]), ("mep_run_limit", id), &mut sel, &[&kinds[0], &kinds[1]]);
        ask.by_loss = sel == 1;
        if ask.by_loss {
            ui_kit::kv_field(ui, key.with("loss"), &kinds[1], &mut ask.loss, plain(2, 0.1), 0.0, 1e6, "Pa/m");
        } else {
            let mut v = speed.shown(ask.speed);
            if ui_kit::kv_field(ui, key.with("speed"), &kinds[0], &mut v, plain(speed.decimals, 0.1), 0.0, 1e6, &speed.name(cat)) {
                ask.speed = speed.stored(v);
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(key, ask));

    type Kept = ((u64, u64), Ask, Arc<Result<SizePlan, String>>);
    let (rk, pk) = (ed.cache_key(), key.with("plan"));
    let plan = match ui.data(|d| d.get_temp::<Kept>(pk)).filter(|c| c.0 == rk && c.1 == ask) {
        Some(c) => c.2,
        None => {
            let p = ed.model.mep_size_plan(id, ask.flow, ask.limit());
            let p = Arc::new(p.map_err(|e| crate::elem::mep::explain(&e)));
            ui.data_mut(|d| d.insert_temp::<Kept>(pk, (rk, ask, p.clone())));
            p
        }
    };
    let note = |ui: &mut egui::Ui, text: String| {
        ui.add(egui::Label::new(egui::RichText::new(text).small()).wrap());
    };
    let plan = match plan.as_ref() {
        Ok(p) => p,
        Err(e) => return note(ui, e.clone()),
    };
    note(ui, format!("{}: {}", tr("fit.now", &[]), working(&plan.now, nf)));
    let pick = plan.pick.map(|i| &plan.tries[i]);
    match pick {
        None => ui_kit::warn_note(ui, tr("mep.panel.none", &[])),
        Some(t) if (t.shape, t.dn) == (plan.now.shape, plan.now.dn) => note(ui, tr("mep.panel.keep", &[])),
        Some(t) => {
            note(ui, working(t, nf));
            let size = hvac_units::size_text(&t.label, u, cat);
            let th = ddc_ui::theme::of(ui.ctx());
            let text = tr("mep.panel.take", &[("size", &size)]);
            if ddc_ui::widgets::Button::secondary(&text).show(ui, &th).clicked() {
                let said = set_run(ed, id, ddc_model::with_run_size(spec, t));
                ed.big.edit = None;
                ed.status = Some(said);
            }
        }
    }
    note(ui, constants(plan, nf));
}

/// For pictures only: pipes on the shown level and a riser on to two more, marked for one size.
pub(crate) fn demo(ctx: &egui::Context, ed: &mut Editor) -> Result<(), String> {
    let text = |e: Error| e.to_string();
    let base = ed.elevation;
    let names = ["Level 2 - plant room", "Level 3 - roof terrace"];
    ed.model.add_level(names[0], base + 3.0).map_err(text)?;
    ed.model.add_level(names[1], base + 6.0).map_err(text)?;
    ed.reload().map_err(text)?;
    let upper = ed.levels().iter().find(|l| l.1 == names[1]).map(|l| l.0).ok_or("no upper level")?;
    let sys = ed.model.add_mep_system("CW", ddc_model::SystemKind::ColdWater).map_err(text)?;
    let steel = ddc_model::PipeMaterial::Steel;
    let mut ids = vec![];
    for (level, dn, pts) in [
        (ed.level, 25, vec![(0., 0., base + 1.0), (4., 0., base + 1.0)]),
        (ed.level, 25, vec![(4., 0., base + 1.0), (4., 0., base + 7.0)]),
        (upper, 32, vec![(4., 0., base + 7.0), (8., 0., base + 7.0)]),
    ] {
        let spec = RunSpec::pipe(sys, level, steel, dn, pts).map_err(text)?;
        ids.push(ed.model.add_mep_run(&spec).map_err(text)?);
    }
    ed.reload().map_err(text)?;
    mark(ctx, ed, ids[0], ids, None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{MepSection, MepShape, SystemKind};

    fn duct(ed: &mut Editor, sys: i64, d: f64, pts: &[(f64, f64, f64)]) -> i64 {
        let level = ed.level;
        let s = MepSection::new(MepDomain::Duct, MepShape::Round { d });
        ed.model.add_mep_run(&RunSpec::new(sys, level, s, pts.to_vec())).unwrap()
    }

    #[test]
    fn joined_parts_are_named_and_lead_to_the_element() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sa = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let main = duct(&mut ed, sa, 0.3, &[(0., 0., 3.), (8., 0., 3.)]);
        let branch = duct(&mut ed, sa, 0.2, &[(4., 0., 3.), (4., 5., 3.)]);
        let got = parts(&ed, branch).unwrap();
        assert_eq!((got[0].at, &got[0].sel), (JointAt::Start, &Some(Sel::Mep(main))));
        assert!(got[0].text.ends_with(&format!("#{main}")), "{got:?}");
        assert_eq!((got[1].at, &got[1].sel), (JointAt::End, &None));
    }

    #[test]
    fn a_system_change_takes_the_joined_runs_and_undoes_in_one_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sa = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let ea = ed.model.add_mep_system("EA", SystemKind::ExhaustAir).unwrap();
        let main = duct(&mut ed, sa, 0.3, &[(0., 0., 3.), (8., 0., 3.)]);
        let branch = duct(&mut ed, sa, 0.2, &[(4., 0., 3.), (4., 5., 3.)]);
        let said = set_system(&mut ed, branch, ea);
        let sys = |ed: &Editor| [main, branch].map(|r| ed.model.mep_run(r).unwrap().system);
        assert_eq!(sys(&ed), [ea, ea], "{said}");
        assert!(said.contains('2'), "{said}");
        ed.undo();
        assert_eq!(sys(&ed), [sa, sa]);
    }

    #[test]
    fn a_size_is_shown_before_it_is_given_to_the_line() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sa = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let wide = duct(&mut ed, sa, 0.5, &[(0., 0., 3.), (4., 0., 3.)]);
        let narrow = duct(&mut ed, sa, 0.3, &[(4., 0., 3.), (8., 0., 3.)]);
        let (other, runs) = other_sizes(&ed.model, wide, MepScope::Line).unwrap();
        assert_eq!((other, &runs), (1, &vec![wide, narrow]));
        let ctx = egui::Context::default();
        mark(&ctx, &mut ed, wide, runs.clone(), None);
        assert_eq!(ed.selection, vec![Sel::Mep(wide), Sel::Mep(narrow)]);
        let d = |ed: &Editor| ed.model.mep_run(narrow).unwrap().section.shape.wh().0;
        assert_eq!(d(&ed), 0.3, "nothing changes before the yes");
        let said = give_size(&mut ed, wide, runs);
        assert_eq!(d(&ed), 0.5, "{said}");
        ed.undo();
        assert_eq!(d(&ed), 0.3);
    }

    #[test]
    fn a_riser_names_the_levels_it_passes_and_a_branch_gets_its_fall() {
        let mut ed = Editor::new_in_memory().unwrap();
        let base = ed.elevation;
        ed.model.add_level("Upper", base + 3.0).unwrap();
        ed.model.add_level("Top", base + 6.0).unwrap();
        ed.reload().unwrap();
        let sys = ed.model.add_mep_system("SAN", SystemKind::Sanitary).unwrap();
        let steel = ddc_model::PipeMaterial::Steel;
        let pts = vec![(0., 0., base + 1.0), (0., 0., base + 7.0), (5., 0., base + 7.0)];
        let spec = RunSpec::pipe(sys, ed.level, steel, 100, pts).unwrap();
        let run = ed.model.add_mep_run(&spec).unwrap();
        ed.reload().unwrap();
        assert_eq!(other_levels(&ed, &[run]), vec!["Upper".to_string(), "Top".to_string()]);
        let said = give_fall(&mut ed, run, 2.0, false);
        let s = ed.model.mep_run(run).unwrap();
        assert!((s.points[2].2 - (base + 7.1)).abs() < 1e-9, "{said} {:?}", s.points);
        let (a, b) = invert(&s).unwrap();
        assert!(b > a && a < base + 1.0, "{a} {b}");
    }

    #[test]
    fn a_refused_edit_says_why() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sa = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        duct(&mut ed, sa, 0.3, &[(0., 0., 3.), (8., 0., 3.)]);
        let branch = duct(&mut ed, sa, 0.2, &[(4., 0., 3.), (4., 5., 3.)]);
        let up = ddc_model::with_elevation(&ed.model.mep_run(branch).unwrap(), 3.5).unwrap();
        let said = set_run(&mut ed, branch, up);
        let why = tr("mep.err.would_open", &[]);
        assert_ne!(why, "mep.err.would_open", "the key must have a text");
        assert!(said.contains(&why), "{said}");
    }
}
