// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Survey point window: one or two model points, picked on the plan, with their real
//! coordinates; the remaining error before anything is stored; real coordinates of any point.

use crate::off_why::Why as _;
use super::window::{note, num_row, pick_row, report, text_row, LenUnit, NumSpec, SiteBuf};
use super::Tool;
use crate::editor::Editor;
use crate::shell::EditorApp;
use crate::ui_kit as kit;
use crate::units::Units;
use crate::wall_tool::Chain;
use ddc_geom::V2;
use ddc_model::{GeoEdit, SiteProps, SurveyError, SurveyPoint};
use ddc_ui::i18n::Catalog;
use ddc_ui::theme::Theme;

/// What the next click on the plan gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Slot {
    #[default]
    First,
    Second,
    /// A point whose real coordinates are read.
    Read,
}

/// The form until Apply.
#[derive(Clone, Debug, PartialEq)]
pub struct Buf {
    /// What the project held when the form was filled: it is filled again once that changed.
    from: (SiteProps, Vec<SurveyPoint>),
    pub points: [SurveyPoint; 2],
    /// 0: one point and the north angle, 1: two points.
    pub mode: usize,
    pub north: f64,
    pub crs: SiteBuf,
}

#[derive(Default)]
pub struct Win {
    pub open: bool,
    pub slot: Slot,
    pub buf: Option<Buf>,
    /// The point read last, project metres.
    pub read: Option<(f64, f64, f64)>,
}

impl Buf {
    fn of(site: SiteProps, stored: Vec<SurveyPoint>) -> Self {
        // a project that has its place already starts from it
        let origin = SurveyPoint { real: known(&site, (0.0, 0.0, 0.0)), ..Default::default() };
        let at = |k: usize| stored.get(k).cloned().unwrap_or_else(|| origin.clone());
        Buf {
            points: [at(0), at(1)],
            mode: usize::from(stored.len() > 1),
            north: site.north_deg,
            crs: SiteBuf::of(site.clone()),
            from: (site, stored),
        }
    }

    pub fn used(&self) -> &[SurveyPoint] {
        &self.points[..=self.mode.min(1)]
    }

    pub fn edit(&self) -> GeoEdit {
        let t = |s: &str| Some(s.trim().to_string());
        GeoEdit {
            north_deg: (self.mode == 0).then_some(self.north),
            crs_code: t(&self.crs.crs_code),
            crs_name: t(&self.crs.crs_name),
            crs_vertical: t(&self.crs.crs_vertical),
            ..Default::default()
        }
    }

    /// The remaining error, or the text key of what keeps the points from being stored.
    pub fn check(&self) -> Result<SurveyError, &'static str> {
        let site = self.edit().applied(&self.from.0);
        if !ddc_model::crs_code_valid(&site.crs_code) || !ddc_model::crs_code_valid(&site.crs_vertical) {
            return Err("topo.site.crs_bad");
        }
        if site.crs_code.is_empty() && site.crs_name.is_empty() {
            return Err("survey.need_system");
        }
        site.fitted(self.used()).map(|f| f.1).map_err(|_| "survey.bad_points")
    }

    /// Moves point `k` in the model. Real coordinates that only repeated the project's own go
    /// along; typed ones stay.
    fn place(&mut self, k: usize, at: (f64, f64, f64)) {
        let site = &self.from.0;
        let p = &mut self.points[k];
        let (q, r) = (known(site, p.at), p.real);
        if (q.0 - r.0).abs().max((q.1 - r.1).abs()).max((q.2 - r.2).abs()) < 1e-6 {
            p.real = known(site, at);
        }
        p.at = at;
    }
}

/// Real coordinates by the present georeference, zero without one.
fn known(site: &SiteProps, at: (f64, f64, f64)) -> (f64, f64, f64) {
    if site.is_georeferenced() {
        site.to_map(at)
    } else {
        (0.0, 0.0, 0.0)
    }
}

/// Fills the form when it is new or the project changed under it (undo, another window).
pub(super) fn load(ed: &mut Editor) {
    let site = ed.model.site().unwrap_or_default();
    let stored = ed.model.survey_points().unwrap_or_default();
    let w = &mut ed.topo.survey;
    if w.buf.as_ref().is_none_or(|b| b.from.0 != site || b.from.1 != stored) {
        w.buf = Some(Buf::of(site, stored));
    }
}

/// The cursor point with the snaps of the plan.
pub(super) fn snapped(ed: &mut Editor, p: V2) -> V2 {
    let z = ed.tool.snap_state.z;
    ed.tool.track_chain(p, Chain::of(&[], z, true));
    ed.wall_snapped()
}

/// A click on the plan: the point at the height of the current level.
pub(super) fn picked(ed: &mut Editor, p: V2) {
    let q = snapped(ed, p);
    let at = (q.x, q.y, ed.elevation);
    super::disarm(ed);
    load(ed);
    let w = &mut ed.topo.survey;
    match (w.slot, &mut w.buf) {
        (Slot::First, Some(b)) => b.place(0, at),
        (Slot::Second, Some(b)) => b.place(1, at),
        _ => w.read = Some(at),
    }
}

/// Stores the points and the site they give.
pub(super) fn apply(ed: &mut Editor) {
    let Some(b) = ed.topo.survey.buf.clone().filter(|b| b.check().is_ok()) else { return };
    let r = ed.run_op(super::op(move |m| m.set_survey(b.used(), &b.edit()).map(|_| ())));
    ed.topo.site_buf = None;
    report(ed, r, "survey.done");
}

/// Real coordinates are given in metres or feet, never in millimetres.
fn real_unit(u: Units) -> LenUnit {
    match u {
        Units::Metric => LenUnit::M,
        Units::Imperial => LenUnit::Ft,
    }
}

enum Act {
    Pick(Slot),
    Apply,
    Clear,
    Label,
}

fn point_rows(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, u: Units, p: &mut SurveyPoint) {
    text_row(ui, th, cat, "topo.site.name", &mut p.name);
    let any = f64::NEG_INFINITY;
    for (key, v) in [("survey.x", &mut p.at.0), ("survey.y", &mut p.at.1), ("survey.z", &mut p.at.2)] {
        num_row(ui, th, cat, &NumSpec::len(cat, key, LenUnit::of(u), 0.1, any), v);
    }
    for (key, v) in [("survey.east", &mut p.real.0), ("survey.north", &mut p.real.1), ("survey.height", &mut p.real.2)] {
        num_row(ui, th, cat, &NumSpec::len(cat, key, real_unit(u), 0.1, any), v);
    }
}

pub(super) fn window(app: &mut EditorApp, ctx: &egui::Context) {
    load(&mut app.ed);
    let cat = &app.sh.cat;
    let ed = &mut app.ed;
    let Some(mut b) = ed.topo.survey.buf.take() else { return };
    let th = ddc_ui::theme::of(ctx);
    let u = ed.tool.units;
    let len = |lu: LenUnit, v: f64| format!("{} {}", lu.format(v, cat.lang), lu.unit_text(cat.lang));
    let armed = (ed.topo.tool == Some(Tool::Survey)).then_some(ed.topo.survey.slot);
    let mut act = None;
    let mut open = true;
    let pick = |ui: &mut egui::Ui, slot: Slot, act: &mut Option<Act>| {
        if kit::secondary_button(ui, cat.t("survey.pick")).clicked() {
            *act = Some(Act::Pick(slot));
        }
        if armed == Some(slot) {
            note(ui, cat.t("hint.topo.survey.pick"));
        }
    };
    kit::Dialog::new("survey_point", cat.t("cmd.site.survey_point"), kit::DialogSize::Tool)
        .size([360.0, 560.0])
        .min_size([320.0, 240.0])
        .open(&mut open)
        .scroll_body()
        .show(ctx, |ui| {
            if !b.from.1.is_empty() && !b.from.0.fits_survey(&b.from.1) {
                kit::warn_note(ui, cat.t("survey.changed"));
            }
            kit::section_title(ui, cat.t("survey.first"));
            pick(ui, Slot::First, &mut act);
            ui.push_id("first", |ui| point_rows(ui, &th, cat, u, &mut b.points[0]));
            let modes = [cat.t("survey.by_angle"), cat.t("survey.by_point")];
            pick_row(ui, &th, &cat.t("survey.given_by"), "survey.mode", &mut b.mode, &modes);
            if b.mode == 0 {
                let s = NumSpec::plain("topo.site.north", 5, 0.1, cat.t("topo.unit.deg"));
                num_row(ui, &th, cat, &s, &mut b.north);
            } else {
                pick(ui, Slot::Second, &mut act);
                ui.push_id("second", |ui| point_rows(ui, &th, cat, u, &mut b.points[1]));
            }
            kit::section_title(ui, cat.t("survey.system"));
            crate::crs_ui::section(ui, &th, cat, &mut ed.crs, &mut b.crs);
            text_row(ui, &th, cat, "topo.site.crs_code", &mut b.crs.crs_code);
            text_row(ui, &th, cat, "topo.site.crs_name", &mut b.crs.crs_name);
            text_row(ui, &th, cat, "topo.site.crs_vertical", &mut b.crs.crs_vertical);
            let ready = b.check();
            match &ready {
                Ok(e) if b.mode == 1 => {
                    let v = |x: f64| len(LenUnit::of(u), x);
                    note(ui, cat.tf("survey.rest", &[("plan", &v(e.plan)), ("height", &v(e.height))]));
                }
                Ok(_) => {}
                Err(key) => note(ui, cat.t(key)),
            }
            ui.with_layout(kit::from_far_end(ui), |ui| {
                let why = ready.as_ref().err().map(|k| cat.t(k)).unwrap_or_default();
                if kit::primary_button(ui, cat.t("topo.btn.apply"), ready.is_ok()).why_text(&why).clicked() {
                    act = Some(Act::Apply);
                }
                if !b.from.1.is_empty() && kit::danger_button(ui, cat.t("survey.clear"), true).clicked() {
                    act = Some(Act::Clear);
                }
            });
            ui.separator();
            kit::section_title(ui, cat.t("survey.read"));
            if !b.from.0.is_georeferenced() {
                note(ui, cat.t("survey.read_none"));
                return;
            }
            pick(ui, Slot::Read, &mut act);
            if let Some(at) = ed.topo.survey.read {
                let q = b.from.0.to_map(at);
                let v = |x: f64| len(real_unit(u), x);
                note(ui, cat.tf("survey.at", &[("e", &v(q.0)), ("n", &v(q.1)), ("h", &v(q.2))]));
            }
            if kit::secondary_button(ui, cat.t("survey.label")).clicked() {
                act = Some(Act::Label);
            }
        });
    let lang = cat.lang;
    ed.topo.survey.buf = Some(b);
    match act {
        Some(Act::Pick(slot)) => {
            super::arm_from(app, Tool::Survey);
            app.ed.topo.survey.slot = slot;
        }
        Some(Act::Apply) => apply(ed),
        Some(Act::Clear) => {
            let r = ed.run_op(super::op(|m| m.clear_survey()));
            report(ed, r, "survey.cleared");
        }
        Some(Act::Label) => crate::annot_text::arm(ed, crate::annot_text::Kind::SpotCoord, lang),
        None => {}
    }
    if !open {
        close(&mut app.ed);
    }
}

pub(super) fn close(ed: &mut Editor) {
    if ed.topo.tool == Some(Tool::Survey) {
        super::disarm(ed);
    }
    ed.topo.survey = Win::default();
}

/// The points of the open form on the plan: a cross in a circle with the name or number.
pub(super) fn paint(p: &egui::Painter, w: &Win, t: &kit::Tokens, to_s: &dyn Fn(V2) -> egui::Pos2) {
    let Some(b) = w.buf.as_ref().filter(|_| w.open) else { return };
    let st = egui::Stroke::new(1.4, t.accent);
    for (k, q) in b.used().iter().enumerate() {
        let c = to_s(ddc_geom::v2(q.at.0, q.at.1));
        p.circle_stroke(c, 6.0, st);
        for d in [egui::vec2(10.0, 0.0), egui::vec2(0.0, 10.0)] {
            p.line_segment([c - d, c + d], st);
        }
        let name = q.name.trim();
        let text = if name.is_empty() { (k + 1).to_string() } else { name.to_string() };
        let font = egui::FontId::proportional(ddc_ui::theme::type_size::CAPTION);
        p.text(c + egui::vec2(9.0, -9.0), egui::Align2::LEFT_BOTTOM, text, font, t.accent);
    }
}
