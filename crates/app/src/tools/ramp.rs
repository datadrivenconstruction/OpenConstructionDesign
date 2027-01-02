// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ramp: axis clicked bottom to top, Enter finishes. Length follows from rise and slope:
//! the last axis segment is extended, a long flight is split by landings.

use super::opt_field;
use super::ui::poly_any;
use super::{tup, Active, Opts, Rec};
use crate::editor::Editor;
use crate::units::{format_length, Units};
use ddc_geom::ramp::{Ramp, RampDef};
use ddc_geom::V2;
use ddc_model::checks::norm_pack::PackSet;
use ddc_model::{Model, RampSpec};
use ddc_ui::i18n::Catalog;
use egui::{self, Color32, FontId, Pos2, Stroke, Vec2};

/// Slope, landing and run between landings of the project's country in place of the 1:12 of the
/// tool. A project without a country, or a pack without the value, keeps the tool's values.
pub fn country_defaults(m: &Model, o: &mut Opts) {
    if m.project_country().unwrap_or_default().is_empty() {
        return;
    }
    let set = PackSet::shipped();
    let Some(pack) = m.effective_norm_pack(&set, "en", None).ok().and_then(|id| set.resolve(&id).ok()) else {
        return;
    };
    let num = |key: &str| pack.dim(key).and_then(|d| d.value.as_f64()).filter(|v| v.is_finite() && *v > 0.0);
    let Some(ratio) = num("ramp.slope_max").filter(|r| *r <= 1.0) else { return };
    o.slope = (ratio * 10_000.0).round() / 100.0;
    if let Some(l) = num("ramp.landing_length_min").filter(|l| (0.3..=20.0).contains(l)) {
        o.landing = l;
    }
    // the run that keeps the rise between landings within the limit, at the slope in use
    if let Some(run) = num("ramp.landing_rise_max").map(|rise| rise / ratio).filter(|r| (0.5..=200.0).contains(r)) {
        o.max_run = (run * 100.0).round() / 100.0;
    }
}

fn spec(a: &Active, pts: &[V2]) -> RampSpec {
    let o = &a.opts;
    let top_level = if o.to_top { a.above.map(|l| l.0) } else { None };
    let mut s = RampSpec::new(a.level, top_level, pts.iter().map(|p| tup(*p)).collect());
    s.base_offset = o.base_off;
    s.top_offset = if top_level.is_some() { 0.0 } else { o.top_off };
    s.width = o.width;
    s.slope = o.slope / 100.0;
    s.thickness = o.thick;
    s.landing = o.landing;
    s.max_run = o.max_run;
    s
}

pub fn rec(a: &Active, pts: &[V2]) -> Result<Rec, String> {
    let s = spec(a, pts);
    Ok(Rec::new("ramp", move |m| {
        let id = m.add_ramp(&s)?;
        // as a stair: a failed cut leaves the ramp as drawn
        let _ = m.cut_ramp_well(id, ddc_model::WELL_MARGIN);
        Ok(1)
    }))
}

/// The ramp along `path` with the values of the option bar.
fn def(a: &Active, path: Vec<V2>) -> RampDef {
    let o = &a.opts;
    let base = a.elevation + o.base_off;
    let top = match (o.to_top, a.above) {
        (true, Some((_, z))) => z,
        _ => base + o.top_off,
    };
    RampDef {
        path,
        base_z: base,
        rise: top - base,
        width: o.width,
        slope: o.slope / 100.0,
        thickness: o.thick,
        landing: o.landing,
        max_run: o.max_run,
    }
}

/// The ramp that ends with a click at `to`.
pub fn drafted(a: &Active, to: V2) -> Option<Ramp> {
    let path: Vec<V2> = a.pts.iter().copied().chain([to]).collect();
    def(a, path).layout().ok()
}

#[allow(clippy::too_many_arguments)]
pub fn preview(
    p: &egui::Painter,
    ed: &Editor,
    a: &Active,
    bad: Color32,
    fill: Color32,
    st: Stroke,
    font: &FontId,
    to_s: &dyn Fn(V2) -> Pos2,
) {
    if a.pts.is_empty() {
        return;
    }
    let mut path = a.pts.clone();
    path.push(a.cur);
    let o = &a.opts;
    let s = |v: &[V2]| v.iter().map(|q| to_s(*q)).collect::<Vec<Pos2>>();
    let at = to_s(a.cur) + Vec2::new(12.0, -12.0);
    let Ok(r) = def(a, path.clone()).layout() else {
        p.add(egui::Shape::line(s(&path), Stroke::new(st.width, bad)));
        // wrapped: the sentence is too long for one line at the pointer
        let words = p.layout(a.t("core_tools.ramp_bad").to_string(), font.clone(), bad, 280.0);
        p.galley(at - Vec2::new(0.0, words.size().y), words, bad);
        return;
    };
    for f in &r.flights {
        poly_any(p, &s(&f.ring(o.width)), fill, st);
    }
    for l in &r.landings {
        poly_any(p, &s(&l.ring), fill, st);
    }
    let plan = r.plan(r.top_z() + 1.0);
    p.add(egui::Shape::line(s(&plan.run_line), st));
    for (x, y) in plan.head {
        p.line_segment([to_s(x), to_s(y)], st);
    }
    let q = r.qty();
    let u = ed.tool.units;
    let label = format!(
        "{}  ↑{}  {:.1} %",
        format_length(q.run, u),
        format_length(q.rise, u),
        o.slope
    );
    p.text(at, egui::Align2::LEFT_BOTTOM, label, font.clone(), st.color);
}

pub fn options(ui: &mut egui::Ui, cat: &Catalog, o: &mut Opts, has_above: bool, u: Units) {
    opt_field::len(ui, &cat.t("opt.width"), &mut o.width, (0.3, 20.0), u);
    opt_field::percent(ui, &cat.t("opt.slope_pct"), &mut o.slope, (0.5, 100.0));
    opt_field::len(ui, &cat.t("sp.thickness"), &mut o.thick, (0.02, 2.0), u);
    opt_field::len(ui, &cat.t("core_tools.landing"), &mut o.landing, (0.3, 20.0), u);
    opt_field::len(ui, &cat.t("core_tools.max_run"), &mut o.max_run, (0.5, 200.0), u);
    opt_field::len(ui, &cat.t("opt.base_off"), &mut o.base_off, (-10.0, 50.0), u);
    crate::off_why::gate(ui, has_above, "no_level_above", |ui| {
        opt_field::toggle(ui, &cat.t("core_tools.to_top"), &mut o.to_top);
    });
    if !o.to_top {
        opt_field::len(ui, &cat.t("core_tools.height"), &mut o.top_off, (0.01, 100.0), u);
    }
}
