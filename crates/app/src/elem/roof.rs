// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Roof family of the element contract: plan outline for selection, the move grip, and the
//! non-table part of the properties panel: live measured geometry and the shape fields that
//! depend on the roof form (edge slopes, break, depth, rise).

use crate::fault::Said as _;
use crate::off_why::Why as _;
use crate::editor::{Editor, OpFn};
use crate::units::display_length;
use crate::{tr, ui_kit};
use ddc_model::{Error, Model, RoofKind, RoofSpec};
use std::sync::Arc;

type P = (f64, f64);

/// Closed plan outline: the support ring, or the plan rectangle of an extrusion.
pub fn outline(s: &RoofSpec) -> Vec<P> {
    match &s.kind {
        RoofKind::Footprint { ring, .. } | RoofKind::Arrow { ring, .. } => ring.clone(),
        RoofKind::Extrusion { a, b, depth, .. } => {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = dx.hypot(dy).max(1e-9);
            let n = (-dy / l * depth, dx / l * depth);
            vec![*a, *b, (b.0 + n.0, b.1 + n.1), (a.0 + n.0, a.1 + n.1)]
        }
    }
}

/// Mean of the outline: where the move grip sits.
pub fn center(s: &RoofSpec) -> P {
    let o = outline(s);
    let n = o.len().max(1) as f64;
    (
        o.iter().map(|p| p.0).sum::<f64>() / n,
        o.iter().map(|p| p.1).sum::<f64>() / n,
    )
}

pub fn translated(s: &RoofSpec, d: P) -> RoofSpec {
    fn sh(p: &mut P, d: P) {
        p.0 += d.0;
        p.1 += d.1;
    }
    let mut s = s.clone();
    match &mut s.kind {
        RoofKind::Footprint { ring, .. } => ring.iter_mut().for_each(|p| sh(p, d)),
        RoofKind::Extrusion { a, b, .. } => {
            sh(a, d);
            sh(b, d);
        }
        RoofKind::Arrow {
            ring, tail, head, ..
        } => {
            ring.iter_mut().for_each(|p| sh(p, d));
            sh(tail, d);
            sh(head, d);
        }
    }
    s
}

/// Plan outlines of the roofs of a level, for `StructFp`.
pub fn footprints(m: &Model, level: i64) -> Vec<(i64, Vec<Vec<P>>)> {
    let ids: Vec<i64> = m
        .sql()
        .prepare("SELECT id FROM roof WHERE level=?1 ORDER BY id")
        .and_then(|mut st| st.query_map([level], |r| r.get(0))?.collect())
        .unwrap_or_default();
    ids.into_iter()
        .filter_map(|id| m.roof(id).ok().map(|s| (id, vec![outline(&s)])))
        .collect()
}

/// A number of the roof that depends on its form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// Slope of an edge of the ring, degrees; None in the model is a gable.
    Slope(usize),
    MansardH,
    MansardDeg,
    Depth,
    Rise,
}

/// Fields of the roof form with their values (degrees or metres); a gable edge has none.
pub fn fields(s: &RoofSpec) -> Vec<(Field, Option<f64>)> {
    match &s.kind {
        RoofKind::Footprint {
            slopes, mansard, ..
        } => {
            let mut v: Vec<_> = slopes
                .iter()
                .enumerate()
                .map(|(i, x)| (Field::Slope(i), *x))
                .collect();
            if let Some((h, deg)) = mansard {
                v.push((Field::MansardH, Some(*h)));
                if let Some(d) = deg {
                    v.push((Field::MansardDeg, Some(*d)));
                }
            }
            v
        }
        RoofKind::Extrusion { depth, .. } => vec![(Field::Depth, Some(*depth))],
        RoofKind::Arrow { rise, .. } => vec![(Field::Rise, Some(*rise))],
    }
}

/// False when the roof has no such field.
pub fn set_field(s: &mut RoofSpec, f: Field, v: f64) -> bool {
    match (f, &mut s.kind) {
        (Field::Slope(i), RoofKind::Footprint { slopes, .. }) => {
            slopes.get_mut(i).map(|x| *x = Some(v)).is_some()
        }
        (Field::MansardH, RoofKind::Footprint { mansard: Some(m), .. }) => {
            m.0 = v;
            true
        }
        (Field::MansardDeg, RoofKind::Footprint { mansard: Some(m), .. }) if m.1.is_some() => {
            m.1 = Some(v);
            true
        }
        (Field::Depth, RoofKind::Extrusion { depth, .. }) => {
            *depth = v;
            true
        }
        (Field::Rise, RoofKind::Arrow { rise, .. }) => {
            *rise = v;
            true
        }
        _ => false,
    }
}

/// Slope given to a gable edge of a roof without any slope to follow.
const NEW_SLOPE: f64 = 30.0;

/// Slope for gable edge `i`: that of the nearest edge that has one, so the ridge stays centred.
fn slope_beside(slopes: &[Option<f64>], i: usize) -> f64 {
    let n = slopes.len();
    (1..n).find_map(|k| slopes[(i + k) % n].or(slopes[(i + n - k) % n])).unwrap_or(NEW_SLOPE)
}

/// What the model measures on the built roof.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub plan_area: f64,
    pub area: f64,
    pub volume: f64,
    pub thickness: f64,
    /// Ridge above the eave plane.
    pub height: f64,
    pub eave_z: f64,
    pub ridge: f64,
    pub hip: f64,
    pub valley: f64,
    pub eave: f64,
    pub rake: f64,
    pub gable: f64,
}

pub fn measure(m: &Model, id: i64) -> Result<Live, Error> {
    let q = m.roof_quantities(id)?;
    let g = m.roof_geometry(id)?;
    let top = g
        .faces
        .iter()
        .flat_map(|f| f.pts.iter().map(|p| p.z))
        .fold(g.eave_z, f64::max);
    Ok(Live {
        plan_area: q.geom.plan_area,
        area: q.geom.area,
        volume: q.layers.iter().map(|l| l.3).sum(),
        thickness: q.thickness,
        height: top - g.eave_z,
        eave_z: g.eave_z,
        ridge: q.geom.ridge,
        hip: q.geom.hip,
        valley: q.geom.valley,
        eave: q.geom.eave,
        rake: q.geom.rake,
        gable: q.geom.gable_area,
    })
}

fn kind_key(s: &RoofSpec) -> &'static str {
    match s.kind {
        RoofKind::Footprint { .. } => "elem.roof.kind.footprint",
        RoofKind::Extrusion { .. } => "elem.roof.kind.extrusion",
        RoofKind::Arrow { .. } => "elem.roof.kind.arrow",
    }
}

fn label(f: Field) -> String {
    match f {
        Field::Slope(i) => tr("elem.roof.slope", &[("n", (i + 1).to_string().as_str())]),
        Field::MansardH => tr("elem.roof.mansard_h", &[]),
        Field::MansardDeg => tr("elem.roof.mansard_deg", &[]),
        Field::Depth => tr("elem.roof.depth", &[]),
        Field::Rise => tr("elem.roof.rise", &[]),
    }
}

fn is_angle(f: Field) -> bool {
    matches!(f, Field::Slope(_) | Field::MansardDeg)
}

/// Panel part after the table rows (offset, overhang, type): geometry and shape.
pub fn panel(ui: &mut egui::Ui, ed: &mut Editor, id: i64) {
    live(ui, ed, id);
    shape(ui, ed, id);
    // the views draw what the panel names: again when that changed
    let m = marks(ui.ctx());
    if m.lit() != m.was {
        ui.ctx().request_repaint();
    }
}

/// Rows of the common table that stand under "All edges" for a roof with edges.
pub(crate) const OF_EDGES: [&str; 2] = ["geom.overhang", "geom_props.roof_slope"];

/// The roof has a slope and an overhang per edge.
pub(crate) fn by_edges(m: &Model, id: i64) -> bool {
    m.roof(id).is_ok_and(|s| matches!(s.kind, RoofKind::Footprint { .. }))
}

/// The value all of `v` share.
fn common(mut v: impl Iterator<Item = f64>) -> Option<f64> {
    let first = v.next()?;
    v.all(|x| (x - first).abs() < 1e-9).then_some(first)
}

/// Slope and overhang of every edge at once.
pub(crate) fn all_edges(ui: &mut egui::Ui, ed: &mut Editor, id: i64) {
    let (Ok(spec), Ok(own)) = (ed.model.roof(id), ed.model.roof_edge_overhangs(id)) else { return };
    let RoofKind::Footprint { slopes, .. } = &spec.kind else { return };
    begin_marks(ui.ctx(), id);
    let u = ed.tool.units;
    let slope = common(slopes.iter().flatten().copied());
    let over = common(own.iter().map(|o| o.unwrap_or(spec.overhang)));
    let gables = slopes.iter().filter(|s| s.is_none()).count();
    let flat = gables == slopes.len();
    let varies = tr("type_dialog.panels.varies", &[]);
    let hint = |v: Option<f64>| if v.is_some() || flat { "" } else { varies.as_str() };
    let title = tr("fam_params.all_edges", &[]);
    let (mut new_slope, mut new_over) = (None, None);
    ui_kit::group_title(ui, &title);
    ui_kit::props(ui, &format!("elem.roof.all.{id}"), |ui| {
        let (key, name) = (egui::Id::new(("elem.roof.all_slopes", id)), tr("geom_props.roof_slope", &[]));
        new_slope = edge_row(ui, id, None, |ui| {
            ui_kit::kv_opt(ui, key, &name, slope, ui_kit::NumKind::DEG, 1.0, 88.0, "\u{b0}", &title, hint(slope))
        });
        let (key, name) = (egui::Id::new(("elem.roof.all_overhangs", id)), tr("geom.overhang", &[]));
        let (kind, unit) = (ui_kit::NumKind::Len(u), crate::units::unit_label(u));
        let hint = if over.is_some() { "" } else { varies.as_str() };
        new_over = edge_row(ui, id, None, |ui| ui_kit::kv_opt(ui, key, &name, over, kind, 0.0, ddc_model::EAVE_MAX, unit, &title, hint));
    });
    if gables > 0 && !flat {
        let line = tr("fam_params.gables_stay", &[("n", gables.to_string().as_str())]);
        ui.add(egui::Label::new(egui::RichText::new(line).weak()).wrap());
    }
    if let Some(v) = new_slope {
        commit_slopes(ed, id, v);
    }
    if let Some(v) = new_over {
        commit_overhangs(ed, id, v);
    }
}

/// The slope of every sloped edge, of all edges when none has one; one undo step.
pub fn commit_slopes(ed: &mut Editor, id: i64, v: f64) {
    run(ed, move |m| {
        let mut s = m.roof(id)?;
        let RoofKind::Footprint { slopes, .. } = &mut s.kind else {
            return Err(Error::Invalid("roof: no such field".into()));
        };
        let flat = slopes.iter().all(Option::is_none);
        for x in slopes.iter_mut().filter(|x| flat || x.is_some()) {
            *x = Some(v);
        }
        m.update_roof(id, &s)
    });
}

/// The overhang of every edge, those with one of their own too; one undo step.
pub fn commit_overhangs(ed: &mut Editor, id: i64, v: f64) {
    run(ed, move |m| {
        let mut s = m.roof(id)?;
        s.overhang = v;
        let edges = m.roof_edge_overhangs(id)?.len();
        m.update_roof_eaves(id, &s, Some(&vec![None; edges][..]))
    });
}

/// Which edges the panel and the views point at; the edge None is all of them.
#[derive(Clone, Copy, Default)]
struct Marks {
    roof: i64,
    pass: u64,
    /// The row under the pointer, and the one whose field is edited.
    row: Option<Option<usize>>,
    field: Option<Option<usize>>,
    /// What was lit in the pass before.
    was: Option<Option<usize>>,
    /// The edge under the pointer in a view, with the corner of that view.
    view: Option<(usize, [i32; 2])>,
}

impl Marks {
    fn lit(&self) -> Option<Option<usize>> {
        self.row.or(self.field)
    }
}

fn marks_id() -> egui::Id {
    egui::Id::new("elem.roof.marks")
}

fn marks(ctx: &egui::Context) -> Marks {
    ctx.data(|d| d.get_temp(marks_id())).unwrap_or_default()
}

fn set_marks(ctx: &egui::Context, m: Marks) {
    ctx.data_mut(|d| d.insert_temp(marks_id(), m));
}

fn begin_marks(ctx: &egui::Context, roof: i64) {
    let m = marks(ctx);
    let view = m.view.filter(|_| m.roof == roof);
    set_marks(ctx, Marks { roof, pass: ctx.cumulative_pass_nr(), row: None, field: None, was: m.lit(), view });
}

/// A row that belongs to an edge: it lights the edge in the views, and is tinted while the
/// pointer is on that edge there.
fn edge_row<R>(ui: &mut egui::Ui, id: i64, edge: Option<usize>, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let top = ui.cursor().top();
    let out = add(ui);
    let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
    let mut m = marks(ui.ctx());
    if m.roof != id {
        return out;
    }
    if ui.rect_contains_pointer(row) {
        m.row = Some(edge);
    }
    let focus = ui.memory(|x| x.focused()).and_then(|f| ui.ctx().read_response(f));
    if focus.is_some_and(|f| row.contains(f.rect.center())) {
        m.field = Some(edge);
    }
    set_marks(ui.ctx(), m);
    if edge.is_some() && m.view.map(|v| v.0) == edge {
        let c = ddc_ui::theme::of(ui.ctx()).c("accent");
        ui.painter().rect_filled(row, 2.0, c.gamma_multiply(0.2));
    }
    out
}

/// How near an edge the pointer has to be in a view, points.
const NEAR_PX: f32 = 6.0;

/// The edges of the selected roof that the panel or the pointer names, over a plan or 3D view.
/// `to_s` gives the screen point of a model point; colours are the line and what is behind text.
pub(crate) fn paint_edges(
    ui: &egui::Ui,
    ed: &Editor,
    rect: egui::Rect,
    (line, back): (egui::Color32, egui::Color32),
    to_s: &dyn Fn([f64; 3]) -> Option<egui::Pos2>,
) {
    let [crate::editor::Sel::Ext(crate::editor::structx::ROOF_CODE, id)] = ed.selection[..] else { return };
    let mut m = marks(ui.ctx());
    // the panel is not there: no row to light an edge from, or to be lit
    if m.roof != id || ui.ctx().cumulative_pass_nr().saturating_sub(m.pass) > 1 {
        return;
    }
    let read = || -> Result<Vec<[f64; 3]>, Error> {
        let s = ed.model.roof(id)?;
        let elev: f64 = ed.model.sql().query_row("SELECT elevation FROM level WHERE id=?1", [s.level], |r| r.get(0))?;
        Ok(match &s.kind {
            RoofKind::Footprint { ring, .. } => ring.iter().map(|p| [p.0, p.1, elev + s.offset]).collect(),
            _ => vec![],
        })
    };
    let ring = ed.model.read_cached("roof_edge_line", id, 0, read).unwrap_or_default();
    let ends = |i: usize| Some((to_s(*ring.get(i)?)?, to_s(ring[(i + 1) % ring.len()])?));
    let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|_| ui.rect_contains_pointer(rect) && !ed.tool_armed());
    let near = pointer.and_then(|p| {
        let far = |i: usize| ends(i).map(|(a, b)| (i, to_segment(p, a, b)));
        (0..ring.len()).filter_map(far).filter(|x| x.1 <= NEAR_PX).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
    });
    let corner = [rect.min.x as i32, rect.min.y as i32];
    let view = match near {
        Some(i) => Some((i, corner)),
        None => m.view.filter(|v| v.1 != corner),
    };
    if view != m.view {
        m.view = view;
        set_marks(ui.ctx(), m);
        ui.ctx().request_repaint();
    }
    let painter = ui.painter_at(rect);
    let lit = m.lit().or(m.view.map(|v| Some(v.0)));
    for i in (0..ring.len()).filter(|i| lit.is_some_and(|l| l.is_none_or(|l| l == *i))) {
        let Some((a, b)) = ends(i) else { continue };
        painter.line_segment([a, b], egui::Stroke::new(4.0, line));
        let text = painter.layout_no_wrap((i + 1).to_string(), egui::TextStyle::Body.resolve(ui.style()), line);
        let plate = egui::Rect::from_center_size(a + (b - a) * 0.5, text.size() + egui::vec2(8.0, 2.0));
        painter.rect_filled(plate, 3.0, back);
        painter.galley(plate.center() - text.size() * 0.5, text, line);
    }
}

fn to_segment(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_sq().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + d * t)
}

fn live(ui: &mut egui::Ui, ed: &Editor, id: i64) {
    // the measure rebuilds the roof: once per model revision, not per frame
    let key = egui::Id::new(("elem.roof.live", id));
    let rev = ed.revision;
    let cached = ui
        .data(|d| d.get_temp::<(u64, Result<Live, String>)>(key))
        .filter(|c| c.0 == rev);
    let got = match cached {
        Some(c) => c.1,
        None => {
            let r = measure(&ed.model, id).map_err(|e| e.to_string());
            ui.data_mut(|d| d.insert_temp(key, (rev, r.clone())));
            r
        }
    };
    let Some(mut rows_ui) = ui_kit::section(ui, &tr("elem.roof.geometry", &[])) else { return };
    let ui = rows_ui.ui();
    let l = match got {
        Ok(l) => l,
        Err(e) => {
            ui.label(tr("elem.roof.not_built", &[("e", e.as_str())]));
            return;
        }
    };
    let u = ed.tool.units;
    let len = |v: f64| display_length(v, u);
    ui_kit::props(ui, &format!("elem.roof.live.{id}"), |ui| {
        ui_kit::kv_num(ui, &tr("elem.roof.plan_area", &[]), crate::unit_text::area_ui(l.plan_area));
        ui_kit::kv_num(ui, &tr("elem.roof.area", &[]), crate::unit_text::area_ui(l.area));
        ui_kit::kv_num(ui, &tr("elem.roof.volume", &[]), crate::unit_text::vol_ui(l.volume));
        ui_kit::kv_num(ui, &tr("elem.roof.thickness", &[]), len(l.thickness));
        ui_kit::kv_num(ui, &tr("elem.roof.height", &[]), len(l.height));
        for (key, v) in [
            ("elem.roof.ridge", l.ridge),
            ("elem.roof.hip", l.hip),
            ("elem.roof.valley", l.valley),
            ("elem.roof.eave", l.eave),
            ("elem.roof.rake", l.rake),
        ] {
            if v > 1e-9 {
                ui_kit::kv_num(ui, &tr(key, &[]), len(v));
            }
        }
        if l.gable > 1e-9 {
            ui_kit::kv_num(ui, &tr("elem.roof.gable", &[]), crate::unit_text::area_ui(l.gable));
        }
    });
}

fn shape(ui: &mut egui::Ui, ed: &mut Editor, id: i64) {
    let Ok(spec) = ed.model.roof(id) else { return };
    let Some(mut rows_ui) = ui_kit::section(ui, &tr("elem.roof.shape", &[])) else { return };
    let ui = rows_ui.ui();
    let (u, rev) = (ed.tool.units, ed.revision);
    let mut pending: Option<(Field, f64)> = None;
    ui_kit::props(ui, &format!("elem.roof.shape.{id}"), |ui| {
        ui_kit::kv(ui, &tr("elem.roof.kind", &[]), tr(kind_key(&spec), &[]));
        for (f, cur) in fields(&spec) {
            let name = label(f);
            let edge = match f {
                Field::Slope(i) => Some(i),
                _ => None,
            };
            let Some(val) = cur else {
                // a gable edge: offer to give it a slope
                let set = edge_row(ui, id, edge, |ui| {
                    let (th, words) = (ddc_ui::theme::of(ui.ctx()), tr("elem.roof.set_slope", &[]));
                    let b = ddc_ui::widgets::Button::secondary(&words);
                    let want = b.width(ui, &th);
                    ui_kit::kv_widget_w(ui, &name, want, |ui, _| b.show(ui, &th).clicked())
                });
                if let (true, Field::Slope(i), RoofKind::Footprint { slopes, .. }) = (set, f, &spec.kind) {
                    pending = Some((f, slope_beside(slopes, i)));
                }
                continue;
            };
            let key = egui::Id::new(("elem.roof.field", id, f));
            let mut v = ui
                .data(|d| d.get_temp::<(u64, f64)>(key))
                .filter(|b| b.0 == rev)
                .map_or(val, |b| b.1);
            let done = if is_angle(f) {
                let mut add = |ui: &mut egui::Ui| ui_kit::kv_field(ui, key, &name, &mut v, ui_kit::NumKind::DEG, 1.0, 88.0, "\u{b0}");
                if edge.is_some() { edge_row(ui, id, edge, add) } else { add(ui) }
            } else {
                let kind = ui_kit::NumKind::Len(u);
                ui_kit::kv_field(ui, key, &name, &mut v, kind, 0.05, 1000.0, crate::units::unit_label(u))
            };
            ui.data_mut(|d| d.insert_temp(key, (rev, v)));
            if done && (v - val).abs() > 1e-9 {
                pending = Some((f, v));
            }
        }
    });
    if let Some((f, v)) = pending {
        commit_field(ed, id, f, v);
    }
    if let RoofKind::Footprint { slopes, .. } = &spec.kind {
        gables(ui, ed, id, slopes);
    }
    overhangs(ui, ed, id, spec.overhang);
    // the outline of the roof as it is, each edge keeping its own slope and overhang
    let footprint = !matches!(spec.kind, ddc_model::RoofKind::Extrusion { .. });
    let tip = tr(if footprint { "elem.roof.edit_footprint_tip" } else { "elem.roof.edit_footprint_off" }, &[]);
    let edit = ui
        .add_enabled(footprint, egui::Button::new(tr("elem.roof.edit_footprint", &[])))
        .on_hover_text(tip.clone())
        .why_hover(tip)
        .clicked();
    if edit {
        crate::sketch_mode::begin(ed, ddc_model::SketchHost::Roof(id));
    }
}

/// One toggle per edge, numbered as the slopes: on is a gable.
fn gables(ui: &mut egui::Ui, ed: &mut Editor, id: i64, slopes: &[Option<f64>]) {
    let mut hit = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("click.gable_short", &[]));
        for (i, s) in slopes.iter().enumerate() {
            let name = tr("elem.roof.slope", &[("n", (i + 1).to_string().as_str())]);
            if ui.selectable_label(s.is_none(), (i + 1).to_string()).on_hover_text(name).clicked() {
                hit = Some(i);
            }
        }
    });
    if let Some(i) = hit {
        toggle_gable(ed, id, i);
    }
}

/// Edge `i` from sloped to gable or back, as one undo step; a refusal reaches the status line.
pub fn toggle_gable(ed: &mut Editor, id: i64, i: usize) {
    let op = OpFn(Arc::new(move |m: &mut Model| {
        let mut s = m.roof(id)?;
        let RoofKind::Footprint { slopes, .. } = &mut s.kind else {
            return Err(Error::Invalid("roof: no such field".into()));
        };
        let Some(old) = slopes.get(i).copied() else {
            return Err(Error::Invalid("roof: no such edge".into()));
        };
        slopes[i] = if old.is_some() { None } else { Some(slope_beside(slopes, i)) };
        m.update_roof(id, &s)
    }));
    ed.status = Some(match ed.run_op(op) {
        Ok(()) => tr("geom.changed", &[]),
        Err(e) => tr("geom.not_changed", &[("e", e.in_words().as_str())]),
    });
}

/// The overhang of each footprint edge; an edge without its own shows the roof's overhang.
fn overhangs(ui: &mut egui::Ui, ed: &mut Editor, id: i64, roof: f64) {
    let Ok(own) = ed.model.roof_edge_overhangs(id) else { return };
    let (u, rev) = (ed.tool.units, ed.revision);
    let mut pending: Option<(usize, f64)> = None;
    ui_kit::props(ui, &format!("elem.roof.overhangs.{id}"), |ui| {
        for (i, o) in own.iter().enumerate() {
            let val = o.unwrap_or(roof);
            let key = egui::Id::new(("elem.roof.overhang", id, i));
            let mut v = ui
                .data(|d| d.get_temp::<(u64, f64)>(key))
                .filter(|b| b.0 == rev)
                .map_or(val, |b| b.1);
            let name = tr("elem.roof.overhang", &[("n", (i + 1).to_string().as_str())]);
            let kind = ui_kit::NumKind::Len(u);
            let unit = crate::units::unit_label(u);
            let done = edge_row(ui, id, Some(i), |ui| ui_kit::kv_field(ui, key, &name, &mut v, kind, 0.0, ddc_model::EAVE_MAX, unit));
            ui.data_mut(|d| d.insert_temp(key, (rev, v)));
            if done && (v - val).abs() > 1e-9 {
                pending = Some((i, v));
            }
        }
    });
    if let Some((i, v)) = pending {
        commit_overhang(ed, id, i, v);
    }
}

/// One change of the roof as one undo step; a refusal reaches the status line.
fn run(ed: &mut Editor, f: impl Fn(&mut Model) -> Result<(), Error> + Send + Sync + 'static) {
    ed.status = Some(match ed.run_op(OpFn(Arc::new(f))) {
        Ok(()) => tr("geom.changed", &[]),
        Err(e) => tr("geom.not_changed", &[("e", e.in_words().as_str())]),
    });
}

/// The overhang of edge `i` as one undo step; the other edges keep theirs.
pub fn commit_overhang(ed: &mut Editor, id: i64, i: usize, v: f64) {
    run(ed, move |m| {
        let mut eaves = m.roof_edge_overhangs(id)?;
        let Some(e) = eaves.get_mut(i) else {
            return Err(Error::Invalid("roof: no such edge".into()));
        };
        *e = Some(v);
        m.set_roof_edge_overhangs(id, &eaves)
    });
}

/// One form field as one undo step; a refusal reaches the status line.
pub fn commit_field(ed: &mut Editor, id: i64, f: Field, v: f64) {
    run(ed, move |m| {
        let mut s = m.roof(id)?;
        if !set_field(&mut s, f, v) {
            return Err(Error::Invalid("roof: no such field".into()));
        }
        m.update_roof(id, &s)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom_props::tests::fixture;

    fn spec(kind: RoofKind) -> RoofSpec {
        RoofSpec {
            level: 1,
            slab_type: 1,
            offset: 0.0,
            overhang: 0.0,
            fascia: 0.0,
            kind,
        }
    }

    fn gable_roof() -> RoofSpec {
        spec(RoofKind::Footprint {
            ring: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)],
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: Some((1.0, Some(60.0))),
        })
    }

    #[test]
    fn fields_follow_the_form_and_set_roundtrips() {
        let mut s = gable_roof();
        let f = fields(&s);
        assert_eq!(f.len(), 4 + 2);
        assert_eq!(f[1], (Field::Slope(1), None), "a gable edge has no value");
        assert!(set_field(&mut s, Field::Slope(1), 40.0));
        assert!(set_field(&mut s, Field::MansardH, 1.5));
        assert!(set_field(&mut s, Field::MansardDeg, 70.0));
        assert!(!set_field(&mut s, Field::Rise, 1.0), "no rise on a footprint");
        assert!(!set_field(&mut s, Field::Slope(9), 40.0));
        let f = fields(&s);
        assert_eq!(f[1].1, Some(40.0));
        assert_eq!(f[4], (Field::MansardH, Some(1.5)));
        assert_eq!(f[5], (Field::MansardDeg, Some(70.0)));

        let mut e = spec(RoofKind::Extrusion {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            profile: vec![(0.0, 0.0), (3.0, 2.0), (6.0, 0.0)],
            depth: 4.0,
        });
        assert_eq!(fields(&e), vec![(Field::Depth, Some(4.0))]);
        assert!(set_field(&mut e, Field::Depth, 5.0));
        let mut a = spec(RoofKind::Arrow {
            ring: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)],
            tail: (0.0, 0.0),
            head: (4.0, 0.0),
            rise: 1.0,
        });
        assert!(set_field(&mut a, Field::Rise, 2.0));
        assert_eq!(fields(&a), vec![(Field::Rise, Some(2.0))]);
    }

    #[test]
    fn extrusion_outline_is_the_plan_rectangle() {
        let e = spec(RoofKind::Extrusion {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            profile: vec![(0.0, 0.0), (3.0, 2.0), (6.0, 0.0)],
            depth: 4.0,
        });
        let o = outline(&e);
        assert_eq!(o.len(), 4);
        assert!((o[2].1 - 4.0).abs() < 1e-9 && (o[3].1 - 4.0).abs() < 1e-9, "left of a -> b");
        assert_eq!(center(&e), (3.0, 2.0));
    }

    #[test]
    fn translation_moves_every_point() {
        let a = spec(RoofKind::Arrow {
            ring: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)],
            tail: (0.0, 0.0),
            head: (4.0, 0.0),
            rise: 1.0,
        });
        let t = translated(&a, (1.0, 2.0));
        let RoofKind::Arrow {
            ring, tail, head, rise,
        } = t.kind
        else {
            panic!()
        };
        assert_eq!((ring[0], tail, head, rise), ((1.0, 2.0), (1.0, 2.0), (5.0, 2.0), 1.0));
    }

    #[test]
    fn measure_gives_live_numbers_and_they_follow_an_edit() {
        let mut fx = fixture();
        let id = fx.ids["roof"];
        let before = measure(&fx.ed.model, id).unwrap();
        assert!(before.area >= before.plan_area && before.height > 0.0 && before.thickness > 0.0);
        let mut s = fx.ed.model.roof(id).unwrap();
        let (f, cur) = fields(&s).into_iter().find_map(|(f, v)| v.map(|v| (f, v))).unwrap();
        let nv = if is_angle(f) { cur + 5.0 } else { cur + 0.5 };
        commit_field(&mut fx.ed, id, f, nv);
        s = fx.ed.model.roof(id).unwrap();
        assert!(fields(&s).iter().any(|x| *x == (f, Some(nv))), "field written");
        let after = measure(&fx.ed.model, id).unwrap();
        assert_ne!(before, after, "live geometry follows the field");
        fx.ed.undo();
        assert_eq!(measure(&fx.ed.model, id).unwrap(), before, "one undo restores it");
    }

    #[test]
    fn an_edge_of_an_l_roof_turns_into_a_gable_and_back_with_the_slope_beside_it() {
        let mut fx = fixture();
        let mut s = fx.ed.model.roof(fx.ids["roof"]).unwrap();
        let ring = vec![(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (5.0, 5.0), (5.0, 10.0), (0.0, 10.0)];
        s.kind = RoofKind::Footprint { ring, slopes: vec![Some(42.0); 6], mansard: None };
        let id = fx.ed.model.add_roof(&s).unwrap();
        let slopes = |ed: &Editor| match ed.model.roof(id).unwrap().kind {
            RoofKind::Footprint { slopes, .. } => slopes,
            _ => vec![],
        };
        toggle_gable(&mut fx.ed, id, 1);
        let mut want = vec![Some(42.0); 6];
        want[1] = None;
        assert_eq!(slopes(&fx.ed), want);
        assert!(measure(&fx.ed.model, id).unwrap().gable > 1.0, "the end is a wall");
        toggle_gable(&mut fx.ed, id, 1);
        assert_eq!(slopes(&fx.ed), vec![Some(42.0); 6], "the slope of the roof, not a fixed one");
        fx.ed.undo();
        assert_eq!(slopes(&fx.ed), want, "one undo step");
    }

    #[test]
    fn the_slope_for_a_gable_edge_is_that_of_the_nearest_sloped_edge() {
        assert_eq!(slope_beside(&[Some(20.0), None, Some(50.0), None], 1), 50.0);
        assert_eq!(slope_beside(&[Some(20.0), None, None, None], 2), 20.0);
        assert_eq!(slope_beside(&[None, None, None], 0), NEW_SLOPE);
    }

    #[test]
    fn the_last_sloped_edge_stays_and_the_refusal_is_told() {
        let mut fx = fixture();
        let mut s = fx.ed.model.roof(fx.ids["roof"]).unwrap();
        let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        s.kind = RoofKind::Footprint { ring, slopes: vec![Some(10.0), None, None, None], mansard: None };
        let id = fx.ed.model.add_roof(&s).unwrap();
        let before = fx.ed.model.roof(id).unwrap();
        fx.ed.status = None;
        toggle_gable(&mut fx.ed, id, 0);
        assert_eq!(fx.ed.model.roof(id).unwrap(), before);
        assert!(fx.ed.status.as_deref().is_some_and(|t| t != tr("geom.changed", &[])));
    }

    #[test]
    fn one_edge_overhang_moves_that_eave_only_and_undoes_in_one_step() {
        let mut fx = fixture();
        let id = fx.ids["roof"];
        let roof = fx.ed.model.roof(id).unwrap().overhang;
        let before = fx.ed.model.roof_edge_overhangs(id).unwrap();
        let plan0 = measure(&fx.ed.model, id).unwrap().plan_area;
        let v = roof + 0.8;
        commit_overhang(&mut fx.ed, id, 0, v);
        let after = fx.ed.model.roof_edge_overhangs(id).unwrap();
        assert_eq!(after[0], Some(v), "edge 1 stored");
        assert_eq!(after[1..], before[1..], "the other edges keep theirs");
        assert!(measure(&fx.ed.model, id).unwrap().plan_area > plan0 + 1e-6, "geometry follows");
        commit_overhang(&mut fx.ed, id, 0, ddc_model::EAVE_MAX + 1.0);
        assert_eq!(fx.ed.model.roof_edge_overhangs(id).unwrap(), after, "out of range refused");
        fx.ed.undo();
        assert_eq!(fx.ed.model.roof_edge_overhangs(id).unwrap(), before, "one undo restores it");
        assert!((measure(&fx.ed.model, id).unwrap().plan_area - plan0).abs() < 1e-9);
    }

    /// A roof 6 x 4 with gables at edges 2 and 4, selected.
    fn gabled() -> (crate::editor::Editor, i64) {
        let mut ed = fixture().ed;
        let slab_type = ed.model.add_slab_type("Deck 200", &[ddc_model::LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
        let mut s = RoofSpec { level: ed.level, slab_type, offset: 3.0, overhang: 0.3, ..gable_roof() };
        if let RoofKind::Footprint { mansard, .. } = &mut s.kind {
            *mansard = None;
        }
        let id = ed.model.add_roof(&s).unwrap();
        ed.reload().unwrap();
        ed.selection = vec![crate::elem::by_table("roof").unwrap().sel(id).unwrap()];
        (ed, id)
    }

    #[test]
    fn all_edges_take_a_slope_and_an_overhang_in_one_step_each() {
        let (mut ed, id) = gabled();
        let slopes = |ed: &Editor| match ed.model.roof(id).unwrap().kind {
            RoofKind::Footprint { slopes, .. } => slopes,
            _ => panic!("a footprint"),
        };
        commit_slopes(&mut ed, id, 40.0);
        assert_eq!(slopes(&ed), [Some(40.0), None, Some(40.0), None], "gables stay gables");
        ed.undo();
        assert_eq!(slopes(&ed), [Some(30.0), None, Some(30.0), None], "one step");
        commit_overhang(&mut ed, id, 1, 0.8);
        let own = ed.model.roof_edge_overhangs(id).unwrap();
        commit_overhangs(&mut ed, id, 0.5);
        assert_eq!(ed.model.roof_edge_overhangs(id).unwrap(), [None; 4], "edge 2 too");
        assert_eq!(ed.model.roof(id).unwrap().overhang, 0.5);
        ed.undo();
        assert_eq!(ed.model.roof_edge_overhangs(id).unwrap(), own, "one step");
        assert_eq!(ed.model.roof(id).unwrap().overhang, 0.3);
    }

    #[test]
    fn an_edge_named_in_the_panel_is_lit_in_the_view_and_the_other_way_round() {
        use crate::layout_contract::{driven_ctx, own_folder, pass_on, Probe};
        own_folder();
        let (mut ed, _) = gabled();
        // no edge is lit while a tool draws; the fixture leaves the wall tool armed
        ed.set_mode(crate::wall_tool::Mode::Select);
        let (ctx, mut th) = driven_ctx();
        let view = egui::Rect::from_min_size(egui::pos2(300.0, 0.0), egui::vec2(300.0, 1600.0));
        let to_s = |p: [f64; 3]| Some(egui::pos2(320.0 + p[0] as f32 * 40.0, 20.0 + p[1] as f32 * 40.0));
        let mut frame = |events: Vec<egui::Event>| -> Probe {
            pass_on(&ctx, &mut th, egui::Id::new("roof_edges"), (600.0, 1600.0), events, &mut |c: &egui::Context| {
                egui::SidePanel::left("props").exact_width(290.0).show(c, |ui| crate::elem::show(ui, &mut ed));
                egui::CentralPanel::default().show(c, |ui| {
                    paint_edges(ui, &ed, view, (egui::Color32::RED, egui::Color32::BLACK), &to_s);
                });
            })
        };
        let lit = |p: &Probe| -> Vec<String> {
            p.spans.iter().filter(|s| view.contains(s.1.center())).map(|s| s.0.clone()).collect()
        };
        (0..4).for_each(|_| _ = frame(vec![]));
        let p = frame(vec![]);
        assert!(lit(&p).is_empty(), "{:?}", lit(&p));
        let row = |name: &str| p.spans.iter().find(|s| s.0 == name).unwrap_or_else(|| panic!("no {name}: {:?}", p.text)).1.center();
        for (name, want) in [("Slope, edge 1", vec!["1"]), ("Overhang, edge 2", vec!["2"]), ("Overhang", vec!["1", "2", "3", "4"])] {
            frame(vec![egui::Event::PointerMoved(row(name))]);
            assert_eq!(lit(&frame(vec![])), want, "{name}");
        }
        // edge 3 runs along y = 4 in the plan
        frame(vec![egui::Event::PointerMoved(to_s([1.0, 4.0, 0.0]).unwrap())]);
        assert_eq!(lit(&frame(vec![])), ["3"]);
        assert_eq!(marks(&ctx).view.map(|v| v.0), Some(2), "its rows are tinted");
        frame(vec![egui::Event::PointerMoved(to_s([1.0, 9.0, 0.0]).unwrap())]);
        assert!(lit(&frame(vec![])).is_empty());
    }

    #[test]
    fn selected_roof_shows_a_move_grip_and_dragging_it_is_one_undo_step() {
        use crate::editor::{structx, Sel};
        use crate::grips::{self, Kind, Role};
        let mut fx = fixture();
        let id = fx.ids["roof"];
        let ed = &mut fx.ed;
        let sel = crate::elem::by_table("roof").unwrap().sel(id).unwrap();
        assert_eq!(sel, Sel::Ext(structx::ROOF_CODE, id));
        assert!(grips::visible(ed).iter().all(|g| g.kind != Kind::Roof), "no grips unselected");
        ed.selection = vec![sel];
        let g = grips::visible(ed)
            .into_iter()
            .find(|g| g.kind == Kind::Roof && g.role == Role::Move)
            .expect("move grip of the selected roof");
        let before = ed.model.roof(id).unwrap();
        let to = g.pos + ddc_geom::v2(1.5, -0.5);
        ed.run_op(OpFn(Arc::new(move |m: &mut Model| grips::apply(m, &g, to))))
            .unwrap();
        let after = ed.model.roof(id).unwrap();
        let (c0, c1) = (center(&before), center(&after));
        assert!((c1.0 - c0.0 - 1.5).abs() < 1e-9 && (c1.1 - c0.1 + 0.5).abs() < 1e-9);
        assert_eq!(outline(&after).len(), outline(&before).len(), "moved whole, not reshaped");
        ed.undo();
        assert_eq!(ed.model.roof(id).unwrap(), before);
    }

    #[test]
    fn delete_takes_roof_alone_or_mixed_in_one_step_and_refuses_panels() {
        use crate::editor::Sel;
        let mut fx = fixture();
        let (id, wall) = (fx.ids["roof"], fx.ids["wall"]);
        let ed = &mut fx.ed;
        let sel = crate::elem::by_table("roof").unwrap().sel(id).unwrap();
        let count = |ed: &Editor, t: &str, i: i64| -> i64 {
            ed.model
                .sql()
                .query_row(&format!("SELECT count(*) FROM {t} WHERE id=?1"), [i], |r| r.get(0))
                .unwrap()
        };
        ed.selection = vec![sel];
        ed.delete_selection();
        assert_eq!(count(ed, "roof", id), 0);
        assert!(ed.selection.is_empty());
        ed.undo();
        assert_eq!(count(ed, "roof", id), 1, "one undo restores the roof");

        ed.selection = vec![sel, Sel::Wall(wall)];
        ed.delete_selection();
        assert_eq!((count(ed, "roof", id), count(ed, "wall", wall)), (0, 0));
        ed.undo();
        assert_eq!((count(ed, "roof", id), count(ed, "wall", wall)), (1, 1), "one step");

        ed.add_curtains(&[(ddc_geom::v2(0.0, 30.0), ddc_geom::v2(6.0, 30.0), 0.0)]);
        let cw = ed.curtains[0].id;
        ed.selection = vec![sel, Sel::Panel(cw, 2)];
        ed.delete_selection();
        assert_eq!(count(ed, "roof", id), 0, "the roof goes, the panel stays");
        assert_eq!(count(ed, "curtain_wall", cw), 1, "the panel never takes its wall");
        assert_eq!(ed.selection, vec![Sel::Panel(cw, 2)]);
        ed.undo();
        assert_eq!(count(ed, "roof", id), 1, "one undo step");
        assert_eq!(count(ed, "curtain_wall", cw), 1);
    }

    #[test]
    fn panel_declines_when_no_migrated_item_is_selected() {
        use crate::editor::Sel;
        let mut fx = fixture();
        fx.ed.selection = vec![Sel::Wall(fx.ids["wall"])];
        let ctx = egui::Context::default();
        let mut shown = true;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                shown = crate::elem::show(ui, &mut fx.ed);
            });
        });
        assert!(!shown);
    }

    #[test]
    fn plan_footprint_lists_each_roof_of_the_level() {
        let fx = fixture();
        let id = fx.ids["roof"];
        let got = footprints(&fx.ed.model, fx.ed.level);
        let one = got.iter().find(|x| x.0 == id).expect("roof listed");
        assert!(one.1[0].len() >= 2);
    }
}
