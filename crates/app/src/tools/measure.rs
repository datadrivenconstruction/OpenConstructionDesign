// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Saved measurements on a plan or section: the same records the 3D tool writes, drawn as the
//! dimension primitives are (line between the measured points, value at its middle).

use crate::fault::Said as _;
use crate::ui_kit::GridExt as _;
use ddc_geom::V2;
use ddc_ui::widgets::field::{dropdown_shown, dropdown_want};
use ddc_ui::widgets::Button;
use ddc_model::{MeasureInfo, MeasureKind, MeasureReason, MeasureState, MeasureValue, ViewKey, ViewPrim};
use egui::{self, Pos2, Stroke};

use crate::edit3d::measure_saved::{self, Anchor, Lens, Mode, Picks};
use crate::editor::Editor;
use crate::snap::{Snap, SnapKind};
use crate::ui_kit::dialog::{Dialog, DialogSize};
use crate::ui_kit::Tokens;

/// The plan and section tool: clicks pick wall faces (or points) and save the same record the
/// 3D tool writes. Esc leaves; a first click is kept until the second completes it.
#[derive(Clone, Debug)]
pub struct MeasureTool {
    pub mode: Mode,
    pub picks: Picks,
    pub cursor: V2,
    /// The object snaps at the cursor and the chosen one (Tab steps through them).
    pub snaps: Vec<Snap>,
    pub snap_idx: usize,
    /// The saved measurement picked by a click on its value: Delete removes it, Ctrl+C copies.
    pub selected: Option<i64>,
    /// The number being typed over a driving measurement (Enter near a dimension opens it).
    pub edit: Option<DriveEdit>,
}

/// The input field of a driving measurement: its text and which support moves.
#[derive(Clone, Debug, PartialEq)]
pub struct DriveEdit {
    pub id: i64,
    pub text: String,
    /// Where the field sits, metres on the view.
    pub at: V2,
    fresh: bool,
    /// The text the field opened with.
    pub shown: String,
}

#[derive(Debug)]
pub enum MeasureOut {
    Nothing,
    Done,
    Exit,
    Refused(String),
    Error(String),
}

impl MeasureTool {
    pub fn new(mode: Mode) -> Self {
        MeasureTool {
            mode,
            picks: Picks::default(),
            cursor: ddc_geom::v2(0.0, 0.0),
            snaps: vec![],
            snap_idx: 0,
            selected: None,
            edit: None,
        }
    }

    pub fn hint_tool(&self) -> &'static str {
        "measure"
    }

    pub fn escape(&mut self) -> MeasureOut {
        if self.edit.take().is_some() {
            return MeasureOut::Nothing;
        }
        if self.selected.take().is_some() {
            return MeasureOut::Nothing;
        }
        if self.picks.is_empty() {
            return MeasureOut::Exit;
        }
        self.picks.anchors.pop();
        if self.picks.anchors.is_empty() {
            self.picks.clear();
        }
        MeasureOut::Nothing
    }

    /// The cursor moved: the plan's object snaps there.
    pub fn hover(&mut self, ed: &Editor, p: V2) {
        if p.x == self.cursor.x && p.y == self.cursor.y && !self.snaps.is_empty() {
            return;
        }
        self.cursor = p;
        let list = ed.snap_list(p, None, ed.tool.radius, None);
        self.snaps = crate::snap_refine::gate(list, p, ed.tool.no_snap);
        self.snap_idx = 0;
    }

    pub fn tab(&mut self) {
        if !self.snaps.is_empty() {
            self.snap_idx = (self.snap_idx + 1) % self.snaps.len();
        }
    }

    /// The point measured from: the chosen snap, else the cursor itself.
    fn snapped(&self) -> V2 {
        self.snaps.get(self.snap_idx).map_or(self.cursor, |s| s.p)
    }

    /// The anchor of the cursor (`hover`): a distance is between snapped points (tied to the wall
    /// end there is at one); the other modes take a wall face within `r`, an angle else the
    /// snapped point.
    pub fn anchor_at(&self, ed: &Editor, r: f64) -> Option<Anchor> {
        let p = self.cursor;
        if self.mode != Mode::Distance {
            if let Some(a) = measure_saved::plan_anchor(&ed.model, ed.level, (p.x, p.y), r) {
                return Some(a);
            }
        }
        matches!(self.mode, Mode::Distance | Mode::Angle).then(|| {
            let z = ed.levels().iter().find(|l| l.0 == ed.level).map_or(0.0, |l| l.2);
            let p = self.snapped();
            crate::edit3d::measure_tool::point_anchor(&ed.model, [p.x, p.y, z], None)
        })
    }

    /// Selects the saved plan measurement whose value is within `r` of `p`, returning its text.
    pub fn select_at(&mut self, ed: &Editor, p: V2, r: f64) -> Option<String> {
        let near = shown(ed, &[ViewKey::Plan(ed.level)])
            .into_iter()
            .filter_map(|i| {
                let (a, b) = (*i.points.first()?, *i.points.get(1).unwrap_or(i.points.first()?));
                let d = ((a[0] + b[0]) / 2.0 - p.x).hypot((a[1] + b[1]) / 2.0 - p.y);
                (d <= r).then_some((d, i))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        // a second click on the picked value places the middle point under it
        let again = near.as_ref().is_some_and(|n| Some(n.1.id) == self.selected)
            && self.snaps.get(self.snap_idx).is_some_and(|s| s.kind == SnapKind::Midpoint);
        let near = near.filter(|_| !again);
        self.selected = near.as_ref().map(|n| n.1.id);
        near.map(|n| label_text(ed, &n.1))
    }

    /// Selects the measurement of `view` whose value is within `r` px of `at`, on a canvas whose
    /// points are placed by `to_screen`.
    pub fn select_on(&mut self, ed: &Editor, view: ViewKey, at: Pos2, to_screen: &dyn Fn([f64; 3]) -> Option<Pos2>, r: f32) -> bool {
        self.selected = shown(ed, &[view])
            .into_iter()
            .filter_map(|i| {
                let a = to_screen(*i.points.first()?)?;
                let b = to_screen(*i.points.get(1).unwrap_or(i.points.first()?))?;
                let d = a.lerp(b, 0.5).distance(at);
                (d <= r).then_some((d, i.id))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|x| x.1);
        self.selected.is_some()
    }

    /// Delete on the selected measurement. False when none is selected.
    pub fn delete_selected(&mut self, ed: &mut Editor) -> bool {
        let Some(id) = self.selected.take() else {
            return false;
        };
        delete(ed, vec![id]);
        true
    }

    /// Backspace: the selected measurement goes; else the last pick is taken back.
    pub fn back(&mut self, ed: &mut Editor) {
        if !self.delete_selected(ed) && !self.picks.is_empty() {
            let _ = self.escape();
        }
    }

    /// The text Ctrl+C copies.
    pub fn selected_text(&self, ed: &Editor) -> Option<String> {
        ed.model.measure_info(self.selected?).ok().map(|i| info_text(ed, &i))
    }

    /// A click near a saved measurement selects it, but not while a point is wanted there: after
    /// a first pick, or on a corner. A label often lies on the middle snap of its own edge.
    pub fn may_select(&mut self, ed: &Editor, p: V2) -> bool {
        self.snaps.clear();
        self.hover(ed, p);
        self.picks.is_empty() && self.snaps.get(self.snap_idx).is_none_or(|s| s.kind != SnapKind::Endpoint)
    }

    /// Over a section a mode that needs faces becomes Distance: its strip offers no other such
    /// mode, so every click would be refused.
    pub fn fit_section(&mut self) {
        if !section_takes(self.mode) {
            *self = MeasureTool::new(Mode::Distance);
        }
    }

    pub fn click(&mut self, ed: &mut Editor, p: V2, r: f64) -> MeasureOut {
        // the model may have changed under a still cursor (undo, another level): snap anew
        self.snaps.clear();
        self.hover(ed, p);
        let Some(a) = self.anchor_at(ed, r) else {
            return MeasureOut::Refused(crate::tr("measure.no_face", &[]));
        };
        self.pick(ed, ViewKey::Plan(ed.level), a)
    }

    /// A click on a section: a point of the cut plane (model metres). Faces are not picked there,
    /// so the modes that need them refuse.
    pub fn click_point(&mut self, ed: &mut Editor, view: ViewKey, p: [f64; 3]) -> MeasureOut {
        if !section_takes(self.mode) {
            return MeasureOut::Refused(crate::tr("measure.no_face", &[]));
        }
        self.pick(ed, view, Anchor::Point(p))
    }

    fn pick(&mut self, ed: &mut Editor, view: ViewKey, a: Anchor) -> MeasureOut {
        let Some(spec) = self.picks.click(&ed.model, self.mode, view, a) else {
            if self.picks.is_empty() {
                return MeasureOut::Refused(crate::tr("measure.no_face", &[]));
            }
            return MeasureOut::Nothing;
        };
        match save(ed, vec![spec]) {
            Ok(()) => MeasureOut::Done,
            Err(e) => MeasureOut::Error(e.in_words()),
        }
    }

    /// Opens the input field on the driving-capable measurement whose label is within `r` of the
    /// cursor. False when there is none.
    pub fn open_edit(&mut self, ed: &Editor, r: f64) -> bool {
        // Enter with the field open is its own Enter (drive), not a second opening
        if self.edit.is_some() {
            return true;
        }
        let Ok(list) = ed.model.measures_in_view(ViewKey::Plan(ed.level)) else { return false };
        let best = list
            .iter()
            .filter(|i| matches!(i.spec.kind, MeasureKind::Distance | MeasureKind::Clear))
            .filter(|i| i.points.len() >= 2)
            .filter_map(|i| {
                let MeasureValue::Ok(v) = i.value else { return None };
                let (a, b) = (i.points[0], i.points[1]);
                let mid = ddc_geom::v2((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
                let d = ((mid.x - self.cursor.x).powi(2) + (mid.y - self.cursor.y).powi(2)).sqrt();
                (d <= r).then_some((d, i.id, v, mid))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let Some((_, id, v, at)) = best else { return false };
        let text = crate::units::format_length(v, ed.tool.units);
        self.edit = Some(DriveEdit { id, shown: text.clone(), text, at, fresh: true });
        true
    }

    /// The field itself: Enter drives (Shift moves the first support instead of the second),
    /// Esc closes it; a refused number stays in the field to be put right. The outcome of a drive
    /// is returned for the caller to report.
    pub fn edit_ui(&mut self, ui: &mut egui::Ui, ed: &mut Editor, to_s: &dyn Fn(V2) -> Pos2) -> MeasureOut {
        let Some(e) = &mut self.edit else { return MeasureOut::Nothing };
        let (mut enter, mut esc, mut first_side) = (false, false, false);
        egui::Area::new(egui::Id::new("measure_drive_edit"))
            .order(ddc_ui::z::Z::Canvas.order())
            .fixed_pos(to_s(e.at) - egui::vec2(40.0, 14.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut e.text).desired_width(80.0));
                    if e.fresh {
                        r.request_focus();
                        e.fresh = false;
                    }
                    let (k_enter, k_esc, shift) =
                        ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape), i.modifiers.shift));
                    enter = k_enter && !k_esc;
                    esc = k_esc;
                    first_side = shift;
                });
            });
        if esc {
            self.edit = None;
            return MeasureOut::Nothing;
        }
        if !enter {
            return MeasureOut::Nothing;
        }
        // Enter over the shown (rounded) value moves nothing
        if e.text.trim() == e.shown {
            self.edit = None;
            return MeasureOut::Nothing;
        }
        let side = if first_side { ddc_model::MeasureSide::A } else { ddc_model::MeasureSide::B };
        let out = drive_text(ed, e.id, &e.text, side);
        if matches!(out, MeasureOut::Refused(_) | MeasureOut::Error(_)) {
            e.fresh = true;
        } else {
            self.edit = None;
        }
        out
    }

    /// The quick value under the cursor, computed and never written.
    pub fn lens(&self, ed: &Editor, r: f64) -> Option<String> {
        let a = self.anchor_at(ed, r)?;
        let view = ViewKey::Plan(ed.level);
        match Lens::over(&ed.model, self.mode, view, &self.picks, &a) {
            Lens::Hover(v) => {
                // a lone face reads as its area
                let k = if self.picks.anchors.len() + 1 == self.mode.arity() {
                    self.mode.kind()?
                } else {
                    MeasureKind::Area
                };
                Some(value_text(ed, k, v))
            }
            Lens::Off => None,
        }
    }
}

/// The running tool on the plan: the picked faces and the quick value at the cursor.
pub fn draw_tool(p: &egui::Painter, ed: &Editor, tool: &MeasureTool, to_s: &dyn Fn(V2) -> Pos2, r: f64, t: &Tokens) {
    if matches!(tool.mode, Mode::Distance | Mode::Angle) {
        if let Some(&sn) = tool.snaps.get(tool.snap_idx) {
            if sn.kind != SnapKind::Free {
                crate::plan_view::snap_marker(p, to_s, sn, &tool.snaps, tool.snap_idx, None, &t.ov());
            }
        }
    }
    let picks = tool.picks.points(&ed.model);
    let picks: Vec<Pos2> = picks.iter().map(|q| to_s(ddc_geom::v2(q[0], q[1]))).collect();
    paint_picks(p, &picks, Some(to_s(tool.cursor)), t);
    if let Some(txt) = tool.lens(ed, r) {
        p.text(
            to_s(tool.cursor) + egui::vec2(16.0, 16.0),
            egui::Align2::LEFT_TOP,
            txt,
            ddc_ui::typo::font(ddc_ui::typo::Role::Small),
            t.text,
        );
    }
}

/// What is picked so far: a ring on each point and a line from the last one to the cursor.
pub fn paint_picks(p: &egui::Painter, picks: &[Pos2], cursor: Option<Pos2>, t: &Tokens) {
    let col = t.ov().warning;
    for w in picks.windows(2) {
        p.line_segment([w[0], w[1]], Stroke::new(1.0, col));
    }
    if let (Some(last), Some(c)) = (picks.last(), cursor) {
        p.line_segment([*last, c], Stroke::new(1.0, col));
    }
    for &at in picks {
        p.circle_stroke(at, PICK_RING, Stroke::new(1.5, col));
    }
}

/// Radius of the ring on a picked point, px.
pub const PICK_RING: f32 = 5.0;

/// The point of a section drawing within `r` (metres) of `w`: a line's end first, then its
/// middle, then the nearest point on it.
pub fn section_snap(prims: &[ViewPrim], w: (f64, f64), r: f64) -> Option<Snap> {
    let mut best: Option<(u8, f64, Snap)> = None;
    let mut offer = |rank: u8, p: (f64, f64), kind: SnapKind| {
        let d = (p.0 - w.0).hypot(p.1 - w.1);
        if d <= r && best.is_none_or(|b| rank < b.0 || (rank == b.0 && d < b.1)) {
            best = Some((rank, d, Snap { p: ddc_geom::v2(p.0, p.1), kind }));
        }
    };
    let mut line = |a: (f64, f64), b: (f64, f64)| {
        offer(0, a, SnapKind::Endpoint);
        offer(0, b, SnapKind::Endpoint);
        offer(1, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), SnapKind::Midpoint);
        let d = (b.0 - a.0, b.1 - a.1);
        let s = ((w.0 - a.0) * d.0 + (w.1 - a.1) * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-18);
        let s = s.clamp(0.0, 1.0);
        offer(2, (a.0 + d.0 * s, a.1 + d.1 * s), SnapKind::Nearest);
    };
    for prim in prims {
        match prim {
            // the outline of a cut: its corners and edges
            ViewPrim::Cut { ring: r, .. } => closed(r, &mut line),
            ViewPrim::SectionCut { rings, holes, .. } => {
                std::iter::once(rings).chain(holes).for_each(|r| closed(r, &mut line));
            }
            ViewPrim::Edge { a, b, .. }
            | ViewPrim::DoorLeaf { a, b, .. }
            | ViewPrim::WindowLine { a, b, .. }
            | ViewPrim::CurtainLine { a, b, .. } => line(*a, *b),
            _ => {}
        }
    }
    best.map(|b| b.2)
}

/// The edges of a closed outline.
fn closed(ring: &[(f64, f64)], line: &mut dyn FnMut((f64, f64), (f64, f64))) {
    for (i, &a) in ring.iter().enumerate() {
        line(a, ring[(i + 1) % ring.len()]);
    }
}

/// The typed number of a driving measurement: parsed in the project units, then one journal
/// record moves the geometry. A support that cannot be driven is a refusal, a conflict an error.
pub fn drive_text(ed: &mut Editor, id: i64, text: &str, side: ddc_model::MeasureSide) -> MeasureOut {
    let value = match crate::units::parse_length(text, ed.tool.units) {
        Ok(v) => v,
        Err(e) => {
            return MeasureOut::Refused(e.in_unit_field(crate::units::UnitField::Value, crate::ui_is_ru()));
        }
    };
    match ed.apply_ext(crate::tools::Rec::new("measure_drive", move |m| {
        m.drive_measure(id, value, side).map(|_| 1)
    })) {
        Ok(()) => MeasureOut::Done,
        Err(e) => match &e {
            ddc_model::Error::Invalid(m) if m.starts_with("unsupported") => MeasureOut::Refused(e.in_words()),
            _ => MeasureOut::Error(e.in_words()),
        },
    }
}

/// Saves finished measurements as one step. A read-only model (shared view link) only says
/// their values.
pub fn save(ed: &mut Editor, specs: Vec<ddc_model::MeasureSpec>) -> Result<(), ddc_model::Error> {
    if ed.model.query_only() {
        let text: Vec<String> = specs
            .iter()
            .map(|s| value_text(ed, s.kind, ed.model.eval_measure_spec(s)))
            .collect();
        ed.say(crate::status::Severity::Info, text.join("; "));
        return Ok(());
    }
    ed.apply_ext(crate::tools::Rec::new("measure_add", move |m| {
        m.add_measures(&specs).map(|_| 1)
    }))
    .map(|_| ())
}

/// Deletes saved measurements in one undo step.
pub fn delete(ed: &mut Editor, ids: Vec<i64>) {
    let r = ed.apply_ext(crate::tools::Rec::new("measure_delete", move |m| {
        m.delete_measures(&ids).map(|_| 1)
    }));
    if let Err(e) = r {
        ed.say(crate::status::Severity::Error, e.in_words());
    }
}

/// Puts a value on the clipboard and says so.
pub fn copy(ctx: &egui::Context, ed: &mut Editor, value: &str) {
    ctx.copy_text(value.to_string());
    let text = crate::tr("measure.copied", &[("value", value)]);
    ed.say(crate::status::Severity::Info, text);
}

/// The saved measurements the tool shows: of 3D and of the current level's plan, or of the plan.
pub fn shown(ed: &Editor, views: &[ViewKey]) -> Vec<MeasureInfo> {
    views
        .iter()
        .flat_map(|&v| ed.model.measures_in_view(v).unwrap_or_default())
        .collect()
}

/// What a button of the tool's strip asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripAct {
    Mode(Mode),
    Keep,
    DeleteAll,
}

/// The name of a mode in the strip.
pub fn mode_name(mode: Mode) -> String {
    let key = match mode {
        Mode::Distance => "distance",
        Mode::Clear => "gap",
        Mode::Angle => "angle",
        Mode::Area | Mode::Perimeter => "area",
        Mode::Volume => "volume",
        Mode::Slope => "slope",
        Mode::Chain => "chain",
        Mode::Point => return crate::tr("measure.point", &[]),
        Mode::Radius => return crate::tr("measure.radius", &[]),
    };
    crate::tr(&format!("cmd.e3d.measure.{key}"), &[])
}

/// Width of the strip's mode list, unless a longer name asks for more.
const MODE_W: f32 = 96.0;

/// The small strip at the tool of the canvas `salt`: the mode and the `modes` to change it to,
/// keep the running chain, delete the measurements shown, open the list.
pub fn strip(ctx: &egui::Context, salt: &str, at: Pos2, mode: Mode, modes: &[Mode], keep: bool, any: bool) -> Option<StripAct> {
    let mut act = None;
    egui::Area::new(egui::Id::new(("measure_strip", salt)))
        .order(ddc_ui::z::Z::Canvas.order())
        .fixed_pos(at)
        .show(ctx, |ui| {
            let th = ddc_ui::theme::of(ui.ctx());
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let names: Vec<String> = modes.iter().map(|&m| mode_name(m)).collect();
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    let current = mode_name(mode);
                    let mut sel = modes.iter().position(|&m| m == mode).unwrap_or(usize::MAX);
                    // the frame and chevron take a few points more than `dropdown_want` counts
                    let w = dropdown_want(ui, &th, &names, MODE_W) + 2.0 * ddc_ui::theme::space::SM;
                    let salted = ("measure_mode", salt);
                    if ddc_ui::widgets::field::in_row_named(&crate::tr("cmd.e3d.measure", &[]), || dropdown_shown(ui, &th, salted, &mut sel, &names, Some(w), None, None, Some(&current))).changed() {
                        act = modes.get(sel).map(|&m| StripAct::Mode(m));
                    }
                    if keep && Button::secondary(&crate::tr("measure.keep", &[])).show(ui, &th).clicked() {
                        act = Some(StripAct::Keep);
                    }
                    if any && Button::secondary(&crate::tr("measure.delete_all", &[])).show(ui, &th).clicked() {
                        act = Some(StripAct::DeleteAll);
                    }
                    let flag = list_flag(salt);
                    let open = ctx.data(|d| d.get_temp::<bool>(flag).unwrap_or(false));
                    let label = crate::tr("api.cmd.measure_list", &[]);
                    let toggle = if open { Button::primary(&label) } else { Button::quiet(&label) };
                    if toggle.show(ui, &th).clicked() {
                        ctx.data_mut(|d| d.insert_temp(flag, !open));
                    }
                });
            });
        });
    act
}

fn list_flag(salt: &str) -> egui::Id {
    egui::Id::new(("measure_list", salt))
}

/// One line of the list of saved measurements.
#[derive(Clone)]
pub struct Row {
    pub id: i64,
    pub name: String,
    pub value: String,
    pub view: ViewKey,
    pub view_name: String,
    /// The middle of its points, model metres.
    pub at: Option<[f64; 3]>,
}

/// Every saved measurement of the model.
pub fn rows(ed: &Editor) -> Vec<Row> {
    let levels = ed.levels();
    ed.model
        .all_measures()
        .unwrap_or_default()
        .into_iter()
        .map(|i| {
            let mode = match i.spec.kind {
                MeasureKind::Distance => Mode::Distance,
                MeasureKind::Clear => Mode::Clear,
                MeasureKind::Angle => Mode::Angle,
                MeasureKind::Area | MeasureKind::Perimeter => Mode::Area,
                MeasureKind::Volume => Mode::Volume,
                MeasureKind::Slope => Mode::Slope,
            };
            let view_name = match i.spec.view {
                ViewKey::ThreeD => "3D".to_string(),
                ViewKey::Plan(l) => levels.iter().find(|x| x.0 == l).map_or_else(String::new, |x| x.1.clone()),
                ViewKey::Section(s) => ed.view_spec(s).map_or_else(String::new, |x| x.name.clone()),
            };
            let n = i.points.len() as f64;
            let at = (n > 0.0).then(|| std::array::from_fn(|k| i.points.iter().map(|p| p[k]).sum::<f64>() / n));
            Row {
                id: i.id,
                name: if i.spec.label.is_empty() { mode_name(mode) } else { i.spec.label.clone() },
                value: label_text(ed, &i),
                view: i.spec.view,
                view_name,
                at,
            }
        })
        .collect()
}

/// What the rows were read from: the model, the units and the language.
type RowsKey = ((u64, u64), String);

/// `rows`, read again only when the model, the units or the language changed.
fn cached_rows(ctx: &egui::Context, ed: &Editor, id: egui::Id) -> std::sync::Arc<Vec<Row>> {
    // every setting a written number or word depends on
    let look = crate::units::Look {
        units: ed.tool.units,
        ..crate::units::Look::now()
    };
    let key: RowsKey = (ed.cache_key(), format!("{look:?}"));
    let have = ctx.data(|d| d.get_temp::<(RowsKey, std::sync::Arc<Vec<Row>>)>(id));
    if let Some((k, rows)) = have {
        if k == key {
            return rows;
        }
    }
    let rows = std::sync::Arc::new(rows(ed));
    ctx.data_mut(|d| d.insert_temp(id, (key, rows.clone())));
    rows
}

/// The rows as tab-separated text, for a spreadsheet.
pub fn table(rows: &[Row]) -> String {
    rows.iter()
        .map(|r| format!("{}\t{}\t{}\n", r.name, r.value, r.view_name))
        .collect()
}

/// The list window of the canvas `salt`, when its strip opened it. `views` are the ones this
/// canvas draws: only their measurements can be zoomed to.
pub fn list(ctx: &egui::Context, ed: &mut Editor, salt: &str, views: &[ViewKey]) {
    let flag = list_flag(salt);
    if !ctx.data(|d| d.get_temp::<bool>(flag).unwrap_or(false)) {
        return;
    }
    let rows = cached_rows(ctx, ed, flag.with("rows"));
    let (mut open, mut gone, mut copied) = (true, None, None);
    let th = ddc_ui::theme::of(ctx);
    Dialog::new("measure.list", crate::tr("api.cmd.measure_list", &[]), DialogSize::Tool)
        .id(flag.with("window"))
        .open(&mut open)
        .show(ctx, |ui| {
            if rows.is_empty() {
                ui.label(crate::tr("measure.list_empty", &[]));
                return;
            }
            let height = th.d().control;
            // only the rows in sight are laid out
            egui::ScrollArea::vertical().max_height(320.0).show_rows(ui, height, rows.len(), |ui, seen| {
                egui::Grid::new(flag.with("grid")).striped(true).show_sided(ui, flag.with("grid"), |ui| {
                    for r in rows.get(seen).unwrap_or_default() {
                        ui.label(&r.name);
                        ui.label(&r.value);
                        ui.label(&r.view_name);
                        let here = r.at.filter(|_| views.contains(&r.view));
                        let zoom = crate::tr("measure.zoom", &[]);
                        let button = ui.add_enabled_ui(here.is_some(), |ui| whole(Button::secondary(&zoom), ui, &th)).inner;
                        if crate::off_why::Why::why_hover(button, crate::tr("measure.zoom_elsewhere", &[])).clicked() {
                            if let Some(at) = here {
                                ctx.data_mut(|d| d.insert_temp(zoom_id(salt), at));
                            }
                        }
                        if whole(Button::quiet(&crate::tr("ai.chat.copy", &[])), ui, &th).clicked() {
                            copied = Some(r.value.clone());
                        }
                        if whole(Button::quiet(&crate::tr("annot_text.legend.delete", &[])), ui, &th).clicked() {
                            gone = Some(r.id);
                        }
                        ui.end_row();
                    }
                });
            });
            if Button::secondary(&crate::tr("measure.copy_table", &[])).show(ui, &th).clicked() {
                ctx.copy_text(table(&rows));
            }
        });
    if let Some(value) = copied {
        copy(ctx, ed, &value);
    }
    if let Some(id) = gone {
        delete(ed, vec![id]);
    }
    if !open {
        ctx.data_mut(|d| d.insert_temp(flag, false));
    }
}

/// A button in a grid cell at its label's full width: it would fit itself to the column's last
/// width, and the column would then never grow past it.
fn whole(b: Button, ui: &mut egui::Ui, th: &ddc_ui::Theme) -> egui::Response {
    let w = b.width(ui, th);
    b.min_width(w).show(ui, th)
}

/// The list window with two saved measurements, for the layout contract.
#[cfg(test)]
pub(crate) fn layout_probe(ed: &mut Editor) -> crate::layout_contract::Probe {
    let mut t = MeasureTool::new(Mode::Distance);
    for y in [1.0, 2.0] {
        t.click(ed, ddc_geom::v2(0.0, y), 0.25);
        t.click(ed, ddc_geom::v2(4.0, y), 0.25);
    }
    let window = list_flag("t").with("window");
    crate::layout_contract::probe_id(window, |ctx| {
        ctx.data_mut(|d| d.insert_temp(list_flag("t"), true));
        list(ctx, ed, "t", &[]);
    })
}

fn zoom_id(salt: &str) -> egui::Id {
    egui::Id::new(("measure_zoom", salt))
}

/// The point the list of canvas `salt` asked to be shown, once.
pub fn take_zoom(ctx: &egui::Context, salt: &str) -> Option<[f64; 3]> {
    ctx.data_mut(|d| d.remove_temp::<[f64; 3]>(zoom_id(salt)))
}

/// Display text of a value: length, area and volume in the project units, angle, percent.
pub fn value_text(ed: &Editor, kind: MeasureKind, v: MeasureValue) -> String {
    let ru = crate::ui_is_ru();
    match v {
        MeasureValue::Ok(x) => match kind {
            MeasureKind::Distance | MeasureKind::Clear | MeasureKind::Perimeter => {
                crate::units::display_length(x, ed.tool.units)
            }
            MeasureKind::Area => crate::units::fmt_area_in(x, ed.tool.units),
            MeasureKind::Volume => crate::units::fmt_volume_in(x, ed.tool.units),
            MeasureKind::Angle => format!("{x:.1}°"),
            MeasureKind::Slope => format!("{x:.1} %"),
        },
        MeasureValue::Unavailable(r) => {
            let key = match r {
                MeasureReason::Orphan(_) => "measure.orphan",
                MeasureReason::NotPlanar => "measure.not_planar",
                MeasureReason::Unsupported(_) => "measure.unsupported",
            };
            crate::tr_lang(ru, key, &[])
        }
    }
}

/// Text of a stored measurement; an orphan shows its last value with the warning.
pub fn info_text(ed: &Editor, i: &MeasureInfo) -> String {
    match (i.state, i.last) {
        (MeasureState::Orphan, Some(l)) => format!(
            "{} ({})",
            value_text(ed, i.spec.kind, MeasureValue::Ok(l)),
            value_text(ed, i.spec.kind, i.value)
        ),
        _ => value_text(ed, i.spec.kind, i.value),
    }
}

/// The label on a view: the value, marked when it does not follow the elements.
pub fn label_text(ed: &Editor, i: &MeasureInfo) -> String {
    let text = info_text(ed, i);
    if i.spec.follows() {
        text
    } else {
        format!("{text} · {}", crate::tr("measure.fixed", &[]))
    }
}

/// The modes a section can take: they pick points of the cut plane, not faces.
pub fn section_takes(mode: Mode) -> bool {
    matches!(mode, Mode::Distance | Mode::Angle | Mode::Slope)
}

/// Measurements of the level's plan; returns how many were drawn.
pub fn draw(p: &egui::Painter, ed: &Editor, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) -> usize {
    paint(p, ed, ViewKey::Plan(ed.level), &|q| Some(to_s(ddc_geom::v2(q[0], q[1]))), t)
}

/// Where a model point lands on the section's canvas.
pub fn section_screen(ad: &crate::interact::SectionAdapter, q: [f64; 3]) -> Option<Pos2> {
    use crate::interact::ViewAdapter;
    ad.project_at(ddc_geom::v3(q[0], q[1], q[2])).map(|s| Pos2::new(s[0] as f32, s[1] as f32))
}

/// Measurements of a section: model points projected onto the cut by `to_screen`.
pub fn draw_section(p: &egui::Painter, ed: &Editor, id: i64, to_screen: &dyn Fn([f64; 3]) -> Option<Pos2>, t: &Tokens) -> usize {
    paint(p, ed, ViewKey::Section(id), to_screen, t)
}

fn paint(p: &egui::Painter, ed: &Editor, view: ViewKey, to_s: &dyn Fn([f64; 3]) -> Option<Pos2>, t: &Tokens) -> usize {
    let Ok(list) = ed.model.measures_in_view(view) else {
        return 0;
    };
    for i in &list {
        let col = if i.state == MeasureState::Live { t.text } else { t.ov().warning };
        // a measurement with a point off the canvas is skipped whole, not drawn as a lone label
        let Some(pts) = i.points.iter().map(|q| to_s(*q)).collect::<Option<Vec<Pos2>>>() else { continue };
        let text = label_text(ed, i);
        let at = match pts.as_slice() {
            [] => continue,
            [a] => *a,
            // an angle from points: both sides, the value at the corner
            [a, b, c] if i.spec.kind == MeasureKind::Angle => {
                p.line_segment([*a, *b], Stroke::new(1.0, col));
                p.line_segment([*b, *c], Stroke::new(1.0, col));
                *b
            }
            [a, b, ..] => {
                p.line_segment([*a, *b], Stroke::new(1.0, col));
                a.lerp(*b, 0.5)
            }
        };
        p.text(at, egui::Align2::CENTER_BOTTOM, text, ddc_ui::typo::font(ddc_ui::typo::Role::Small), col);
    }
    list.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::MeasureSide;

    fn room() -> (Editor, i64, Vec<i64>) {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0)), ((0.0, 3.0), (6.0, 3.0))]);
        let w: Vec<i64> = {
            let mut st = ed.model.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
            st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        (ed, 0, w)
    }

    fn clear(ed: &mut Editor, w: &[i64]) -> i64 {
        let anchors = [
            Anchor::Dim(ddc_model::DimRef::WallEnd { wall: w[0], face: 1, end: 0 }),
            Anchor::Dim(ddc_model::DimRef::WallEnd { wall: w[1], face: 0, end: 0 }),
        ];
        let spec = ddc_model::MeasureSpec {
            kind: MeasureKind::Clear,
            view: ViewKey::Plan(ed.level),
            pins: ed.model.measure_pins(&anchors).unwrap(),
            label: String::new(),
        };
        ed.model.add_measure(&spec).unwrap()
    }

    #[test]
    fn read_only_model_measures_without_saving() {
        let (mut ed, _, _) = room();
        ed.model.set_query_only(true).unwrap();
        let mut t = MeasureTool::new(Mode::Distance);
        assert!(matches!(t.click(&mut ed, ddc_geom::v2(1.0, 1.0), 0.01), MeasureOut::Nothing));
        assert!(matches!(t.click(&mut ed, ddc_geom::v2(4.0, 1.0), 0.01), MeasureOut::Done));
        let said = ed.status.clone().unwrap_or_default();
        assert!(said.contains('3'), "{said}");
        assert!(ed.model.measures_in_view(ViewKey::Plan(ed.level)).unwrap().is_empty());
    }

    #[test]
    fn plan_distance_is_between_snapped_points() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Select);
        ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0))]);
        let mut t = MeasureTool::new(Mode::Distance);
        // a little off the two ends of the wall axis: the snaps take the ends
        t.click(&mut ed, ddc_geom::v2(0.03, 0.02), 0.25);
        t.click(&mut ed, ddc_geom::v2(5.97, -0.02), 0.25);
        let list = ed.model.measures_in_view(ViewKey::Plan(ed.level)).unwrap();
        let MeasureValue::Ok(v) = list[0].value else { panic!("{:?}", list[0].value) };
        assert!((v - 6.0).abs() < 1e-6, "{v}");
    }

    #[test]
    fn section_points_snap_to_the_drawn_lines() {
        let prims = [ViewPrim::WindowLine { opening: 1, a: (0.0, 0.0), b: (4.0, 0.0) }];
        let at = |w| section_snap(&prims, w, 0.2).map(|s| (s.p.x, s.p.y, s.kind));
        assert_eq!(at((0.1, 0.1)), Some((0.0, 0.0, SnapKind::Endpoint)));
        assert_eq!(at((2.1, 0.1)), Some((2.0, 0.0, SnapKind::Midpoint)));
        assert_eq!(at((1.0, 0.1)), Some((1.0, 0.0, SnapKind::Nearest)));
        assert_eq!(at((1.0, 0.5)), None);
    }

    #[test]
    fn a_saved_measurement_is_selected_copied_and_deleted() {
        let (mut ed, _, w) = room();
        let id = clear(&mut ed, &w);
        let mut t = MeasureTool::new(Mode::Distance);
        let at = at_label(&ed, id);
        assert!(t.select_at(&ed, at, 0.2).is_some());
        assert_eq!(t.selected, Some(id));
        assert!(t.selected_text(&ed).is_some());
        assert!(t.delete_selected(&mut ed));
        assert!(shown(&ed, &[ViewKey::Plan(ed.level)]).is_empty());
        assert!(!t.delete_selected(&mut ed));
    }

    /// A click places a point, not a selection, while one is wanted there; the snap under a
    /// still cursor is computed anew after the model changed.
    #[test]
    fn a_click_snaps_anew_and_places_a_wanted_point() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Select);
        let mut t = MeasureTool::new(Mode::Distance);
        let p = ddc_geom::v2(0.03, 0.02);
        t.hover(&ed, p);
        assert!(t.may_select(&ed, p));
        ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0))]);
        t.click(&mut ed, p, 0.25);
        // a picked first point: the next click is a point, wherever it lands
        assert!(!t.may_select(&ed, ddc_geom::v2(3.0, 2.0)));
        t.click(&mut ed, ddc_geom::v2(5.97, -0.02), 0.25);
        let list = shown(&ed, &[ViewKey::Plan(ed.level)]);
        assert!(list[0].spec.follows(), "{:?}", list[0]);
    }

    /// The label of a measurement along a wall lies on that wall's middle snap: it still selects.
    #[test]
    fn a_label_on_its_own_middle_snap_selects() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Select);
        ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0))]);
        let mut t = MeasureTool::new(Mode::Distance);
        t.click(&mut ed, ddc_geom::v2(0.0, 0.0), 0.25);
        t.click(&mut ed, ddc_geom::v2(6.0, 0.0), 0.25);
        let mid = ddc_geom::v2(3.0, 0.0);
        assert!(t.may_select(&ed, mid));
        assert!(t.select_at(&ed, mid, 0.25).is_some());
        assert!(t.may_select(&ed, mid));
        assert!(t.select_at(&ed, mid, 0.25).is_none() && t.selected.is_none());
        // a corner is a point to place
        assert!(!t.may_select(&ed, ddc_geom::v2(6.0, 0.0)));
    }

    /// The texts a few frames of the list window paint.
    fn list_texts(ctx: &egui::Context, ed: &mut Editor) -> Vec<String> {
        fn walk(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        ctx.data_mut(|d| d.insert_temp(list_flag("t"), true));
        let mut out = vec![];
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                ..Default::default()
            };
            let shapes = ctx.run(input, |c| list(c, ed, "t", &[])).shapes;
            out.clear();
            shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        }
        out
    }

    #[test]
    fn the_list_says_when_empty_reads_on_change_and_draws_what_is_seen() {
        let (mut ed, _, _) = room();
        let ctx = egui::Context::default();
        // the window's title asks for the medium face, which the app installs at start
        ddc_ui::theme::install_fonts(&ctx);
        let empty = crate::tr("measure.list_empty", &[]);
        assert!(list_texts(&ctx, &mut ed).contains(&empty));
        let id = egui::Id::new("rows");
        let first = cached_rows(&ctx, &ed, id);
        assert!(std::sync::Arc::ptr_eq(&first, &cached_rows(&ctx, &ed, id)));
        let mut t = MeasureTool::new(Mode::Distance);
        for k in 0..200 {
            let y = 5.0 + f64::from(k);
            t.click(&mut ed, ddc_geom::v2(0.0, y), 0.25);
            t.click(&mut ed, ddc_geom::v2(3.0, y), 0.25);
        }
        assert_eq!(cached_rows(&ctx, &ed, id).len(), 200);
        let kept = cached_rows(&ctx, &ed, id);
        for change in [
            (|l: &mut crate::units::Look| l.area += 1) as fn(&mut crate::units::Look),
            |l| l.volume += 1,
            |l| l.small_in2 = !l.small_in2,
        ] {
            let mut look = crate::units::Look::now();
            change(&mut look);
            let _look = look.enter();
            assert!(!std::sync::Arc::ptr_eq(&kept, &cached_rows(&ctx, &ed, id)));
        }
        let delete = crate::tr("annot_text.legend.delete", &[]);
        let drawn = list_texts(&ctx, &mut ed).iter().filter(|x| **x == delete).count();
        assert!(drawn > 0 && drawn < 40, "{drawn}");
    }

    #[test]
    fn saved_measurements_are_listed_and_picked_on_any_canvas() {
        let (mut ed, _, w) = room();
        let id = clear(&mut ed, &w);
        let list = rows(&ed);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, id);
        let text = table(&list);
        assert_eq!(text, format!("{}\t{}\t{}\n", list[0].name, list[0].value, list[0].view_name));
        let mut t = MeasureTool::new(Mode::Distance);
        let flat = |q: [f64; 3]| Some(Pos2::new(q[0] as f32 * 100.0, q[1] as f32 * 100.0));
        let pts = shown(&ed, &[ViewKey::Plan(ed.level)])[0].points.clone();
        let mid = flat(pts[0]).unwrap().lerp(flat(pts[1]).unwrap(), 0.5);
        assert!(t.select_on(&ed, ViewKey::Plan(ed.level), mid, &flat, 12.0));
        assert_eq!(t.selected, Some(id));
        assert!(!t.select_on(&ed, ViewKey::Plan(ed.level), mid + egui::vec2(50.0, 0.0), &flat, 12.0));
    }

    #[test]
    fn section_points_snap_to_the_outline_of_a_cut() {
        let ring = vec![(0.0, 0.0), (2.0, 0.0), (2.0, 3.0), (0.0, 3.0)];
        let hole = vec![(0.5, 1.0), (1.5, 1.0), (1.5, 2.0)];
        let prims = [
            ViewPrim::SectionCut {
                table: "slab",
                element: 1,
                material: String::new(),
                rings: ring,
                holes: vec![hole],
            },
            ViewPrim::Cut { wall: 1, layer: 0, material: String::new(), ring: vec![(5.0, 0.0), (6.0, 0.0), (6.0, 1.0)] },
        ];
        let at = |w| section_snap(&prims, w, 0.2).map(|s| (s.p.x, s.p.y, s.kind));
        // the closing edge of the outline, a corner of the hole, a corner of a wall layer
        let (x, y, kind) = at((0.05, 0.9)).expect("the closing edge");
        assert!(x.abs() < 1e-9 && (y - 0.9).abs() < 1e-9 && kind == SnapKind::Nearest, "{x} {y} {kind:?}");
        assert_eq!(at((0.55, 1.05)), Some((0.5, 1.0, SnapKind::Endpoint)));
        assert_eq!(at((6.1, 1.1)), Some((6.0, 1.0, SnapKind::Endpoint)));
    }

    #[test]
    fn area_and_volume_follow_the_project_units() {
        let mut ed = Editor::new_in_memory().unwrap();
        let text = |ed: &Editor, k| value_text(ed, k, MeasureValue::Ok(10.0));
        ed.tool.units = crate::units::Units::Imperial;
        assert!(text(&ed, MeasureKind::Area).contains("107"), "{}", text(&ed, MeasureKind::Area));
        assert!(text(&ed, MeasureKind::Volume).contains("353"), "{}", text(&ed, MeasureKind::Volume));
        ed.tool.units = crate::units::Units::Metric;
        assert!(text(&ed, MeasureKind::Area).contains("10"));
    }

    #[test]
    fn typed_number_drives_in_one_undo_step() {
        let (mut ed, _, w) = room();
        let id = clear(&mut ed, &w);
        let before = ed.model.journal_len().unwrap();
        let v0 = match ed.model.measure_value(id).unwrap() {
            MeasureValue::Ok(x) => x,
            o => panic!("{o:?}"),
        };
        let want = v0 + 0.5;
        let txt = crate::units::format_length(want, ed.tool.units);
        let out = drive_text(&mut ed, id, &txt, MeasureSide::B);
        assert!(matches!(out, MeasureOut::Done), "{out:?}");
        assert_eq!(ed.model.journal_len().unwrap(), before + 1, "one record");
        let now = match ed.model.measure_value(id).unwrap() {
            MeasureValue::Ok(x) => x,
            o => panic!("{o:?}"),
        };
        assert!((now - want).abs() < 1e-3, "{now} vs {want}");
        ed.undo();
        let back = match ed.model.measure_value(id).unwrap() {
            MeasureValue::Ok(x) => x,
            o => panic!("{o:?}"),
        };
        assert!((back - v0).abs() < 1e-9, "undo restores the gap");
    }

    #[test]
    fn unsupported_support_is_a_refusal_and_bad_text_too() {
        let (mut ed, _, w) = room();
        let id = clear(&mut ed, &w);
        assert!(matches!(drive_text(&mut ed, id, "abc", MeasureSide::B), MeasureOut::Refused(_)));
        // a point-to-point distance between wall faces is not drivable
        let anchors = [
            Anchor::Dim(ddc_model::DimRef::WallEnd { wall: w[0], face: 1, end: 0 }),
            Anchor::Dim(ddc_model::DimRef::WallEnd { wall: w[1], face: 0, end: 0 }),
        ];
        let spec = ddc_model::MeasureSpec {
            kind: MeasureKind::Distance,
            view: ViewKey::Plan(ed.level),
            pins: ed.model.measure_pins(&anchors).unwrap(),
            label: String::new(),
        };
        let d = ed.model.add_measure(&spec).unwrap();
        let before = ed.model.journal_len().unwrap();
        let txt = crate::units::format_length(5.0, ed.tool.units);
        assert!(matches!(drive_text(&mut ed, d, &txt, MeasureSide::B), MeasureOut::Refused(_)));
        assert_eq!(ed.model.journal_len().unwrap(), before, "nothing written");
    }

    fn at_label(ed: &Editor, id: i64) -> V2 {
        let i = ed.model.measures_in_view(ViewKey::Plan(ed.level)).unwrap().into_iter().find(|i| i.id == id).unwrap();
        let (a, b) = (i.points[0], i.points[1]);
        ddc_geom::v2((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0)
    }

    #[test]
    fn enter_near_a_label_opens_the_field_and_esc_closes_it() {
        let (mut ed, _, w) = room();
        let id = clear(&mut ed, &w);
        let mut tool = MeasureTool::new(crate::edit3d::measure_saved::Mode::Clear);
        tool.cursor = ddc_geom::v2(20.0, 20.0);
        assert!(!tool.open_edit(&ed, 0.25), "nothing near the cursor");
        tool.cursor = at_label(&ed, id);
        assert!(tool.open_edit(&ed, 0.25));
        assert_eq!(tool.edit.as_ref().map(|e| e.id), Some(id));
        assert!(matches!(tool.escape(), MeasureOut::Nothing));
        assert!(tool.edit.is_none(), "the first Esc closes the field, the tool stays");
    }

    /// Esc takes back one point of an angle, not all of them.
    #[test]
    fn esc_takes_back_the_last_point_only() {
        let mut ed = Editor::new_in_memory().unwrap();
        let view = ViewKey::Plan(ed.level);
        let mut tool = MeasureTool::new(crate::edit3d::measure_saved::Mode::Angle);
        for p in [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0]] {
            let _ = tool.click_point(&mut ed, view, p);
        }
        assert!(matches!(tool.escape(), MeasureOut::Nothing));
        assert_eq!(tool.picks.anchors.len(), 1);
        assert!(matches!(tool.escape(), MeasureOut::Nothing));
        assert!(matches!(tool.escape(), MeasureOut::Exit));
    }

    /// A number that is not taken stays in the field with what was typed.
    #[test]
    fn a_refused_number_keeps_the_field_open() {
        let (mut ed, _, w) = room();
        let id = clear(&mut ed, &w);
        let mut tool = MeasureTool::new(crate::edit3d::measure_saved::Mode::Clear);
        tool.cursor = at_label(&ed, id);
        assert!(tool.open_edit(&ed, 0.25));
        tool.edit.as_mut().unwrap().text = "abc".into();
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut out = MeasureOut::Nothing;
        let to_s = |p: V2| Pos2::new(p.x as f32 * 50.0, p.y as f32 * 50.0);
        let _ = egui::Context::default().run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                out = tool.edit_ui(ui, &mut ed, &to_s);
            });
        });
        assert!(matches!(out, MeasureOut::Refused(_)), "{out:?}");
        assert_eq!(tool.edit.as_ref().map(|e| e.text.as_str()), Some("abc"));
    }

    /// A section has no sides to pick: an angle there is three points, the second the corner.
    #[test]
    fn an_angle_from_points_takes_the_corner_as_the_second() {
        let mut ed = Editor::new_in_memory().unwrap();
        let view = ViewKey::Plan(ed.level);
        let mut tool = MeasureTool::new(crate::edit3d::measure_saved::Mode::Angle);
        assert!(matches!(tool.click_point(&mut ed, view, [1.0, 0.0, 0.0]), MeasureOut::Nothing));
        assert!(matches!(tool.click_point(&mut ed, view, [0.0, 0.0, 0.0]), MeasureOut::Nothing));
        assert!(matches!(tool.click_point(&mut ed, view, [0.0, 0.0, 1.0]), MeasureOut::Done));
        let saved = ed.model.measures_in_view(view).unwrap();
        assert_eq!(saved.len(), 1);
        assert!(matches!(saved[0].value, MeasureValue::Ok(v) if (v - 90.0).abs() < 1e-6), "{:?}", saved[0].value);
    }

    #[test]
    fn area_mode_over_a_section_becomes_distance() {
        let mut tool = MeasureTool::new(crate::edit3d::measure_saved::Mode::Area);
        tool.fit_section();
        assert_eq!(tool.mode, crate::edit3d::measure_saved::Mode::Distance);
        tool = MeasureTool::new(crate::edit3d::measure_saved::Mode::Angle);
        tool.fit_section();
        assert_eq!(tool.mode, crate::edit3d::measure_saved::Mode::Angle);
    }

    #[test]
    fn field_enter_drives_the_measurement() {
        let (mut ed, _, w) = room();
        let id = clear(&mut ed, &w);
        let v0 = match ed.model.measure_value(id).unwrap() {
            MeasureValue::Ok(x) => x,
            o => panic!("{o:?}"),
        };
        let mut tool = MeasureTool::new(crate::edit3d::measure_saved::Mode::Clear);
        tool.cursor = at_label(&ed, id);
        assert!(tool.open_edit(&ed, 0.25));
        tool.edit.as_mut().unwrap().text = crate::units::format_length(v0 + 0.4, ed.tool.units);
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut out = MeasureOut::Nothing;
        let to_s = |p: V2| Pos2::new(p.x as f32 * 50.0, p.y as f32 * 50.0);
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                out = tool.edit_ui(ui, &mut ed, &to_s);
            });
        });
        assert!(matches!(out, MeasureOut::Done), "field Enter drives: {out:?}");
        assert!(tool.edit.is_none());
        match ed.model.measure_value(id).unwrap() {
            MeasureValue::Ok(x) => assert!((x - (v0 + 0.4)).abs() < 1e-3, "{x}"),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn section_click_saves_a_point_measurement_in_that_view() {
        let (mut ed, _, _) = room();
        let view = ViewKey::Section(7);
        let mut tool = MeasureTool::new(crate::edit3d::measure_saved::Mode::Distance);
        assert!(matches!(tool.click_point(&mut ed, view, [1.0, 0.0, 0.0]), MeasureOut::Nothing));
        assert!(matches!(tool.click_point(&mut ed, view, [1.0, 0.0, 2.5]), MeasureOut::Done));
        let list = ed.model.measures_in_view(view).unwrap();
        assert_eq!(list.len(), 1);
        match list[0].value {
            MeasureValue::Ok(x) => assert!((x - 2.5).abs() < 1e-9),
            o => panic!("{o:?}"),
        }
        assert!(ed.model.measures_in_view(ViewKey::Plan(ed.level)).unwrap().is_empty(), "not on the plan");
        // faces are not picked on a section: the modes that need them refuse
        let mut clear = MeasureTool::new(crate::edit3d::measure_saved::Mode::Clear);
        assert!(matches!(clear.click_point(&mut ed, view, [0.0, 0.0, 0.0]), MeasureOut::Refused(_)));
    }

    #[test]
    fn section_points_land_on_the_cut_canvas() {
        // a cut along x from the origin, 50 px per metre, drawing (0, 0) at canvas (100, 100)
        let ad = crate::interact::SectionAdapter::new(7, ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), ddc_geom::v2(0.0, 0.0), 50.0, [100.0, 100.0]).unwrap();
        let p = section_screen(&ad, [3.0, 0.0, 2.0]).unwrap();
        assert!((p.x - 250.0).abs() < 1e-3 && p.y.abs() < 1e-3, "{p:?}");
    }
}
