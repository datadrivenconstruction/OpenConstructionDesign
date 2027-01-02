// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edit tools over `ddc_model::modify`: move, copy, rotate,
//! mirror (element axis / drawn), array (linear/radial), offset, trim to corner,
//! extend to boundary, split, align. Two flows: pick-first (selection, then command) and
//! tool-first (command, then pick, then Enter). Each commit is one model operation and one undo step
//! (`Editor::run_op`). Also the plan state of these tools (`Lane`): box selection and Tab,
//! filter, temporary isolation, dimensions; `plan_view` calls the input and drawing.

use crate::editor::{Editor, OpFn, Sel};
use crate::isolate::Vis;
use crate::selection::{self, BoxMode, Cycle};
use crate::status::Severity;
use crate::shell::EditorApp;
use crate::ui_kit as kit;
use crate::ui_kit::Tokens;
use crate::interact::sessions::modify;
use ddc_geom::{v2, V2};
use ddc_model::{AlignEdge, LineAt, Model, Reference, Spacing, Target};
use egui::{self, Color32, Pos2, Stroke};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[path = "tools/dims.rs"]
pub mod dims;
use dims::{DimMode, DimOut, DimTool};
#[path = "tools/distribute.rs"]
pub mod distribute;
use distribute::{DistOut, DistTool};
#[path = "tools/match_type.rs"]
pub mod match_type;
use match_type::{MatchOut, MatchTool};
#[cfg(test)]
#[path = "tools/line_tools_tests.rs"]
mod line_tools_tests;
#[path = "tools/tags.rs"]
pub mod tags;
#[path = "tools/tag_hand.rs"]
pub mod tag_hand;
#[path = "tools/tag_types_ui.rs"]
pub mod tag_types_ui;
#[path = "tools/ann_edit.rs"]
pub mod ann_edit;
use tags::{AnnMode, AnnOut, AnnTool, TagAllDlg, TagEdit};
#[path = "tools/sel_panels.rs"]
mod sel_panels;
mod drafting;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Move,
    Copy,
    Rotate,
    Mirror,
    MirrorDraw,
    Array,
    Offset,
    Trim,
    Extend,
    Split,
    Align,
    /// Uniform scale about a base point: reference and target clicks, or a typed factor.
    Scale,
}

impl Op {
    pub fn key(self) -> &'static str {
        match self {
            Op::Move => "move",
            Op::Copy => "copy",
            Op::Rotate => "rotate",
            Op::Mirror => "mirror",
            Op::MirrorDraw => "mirror_draw",
            Op::Array => "array",
            Op::Offset => "offset",
            Op::Trim => "trim",
            Op::Extend => "extend",
            Op::Split => "split",
            Op::Align => "align",
            Op::Scale => "scale",
        }
    }
    /// The tool's ribbon command.
    pub fn command(self) -> &'static str {
        match self {
            Op::Move => "mod.move",
            Op::Copy => "mod.copy",
            Op::Rotate => "mod.rotate",
            Op::Mirror => "mod.mirror",
            Op::MirrorDraw => "mod.mirror_draw",
            Op::Array => "mod.array",
            Op::Offset => "mod.offset",
            Op::Trim => "mod.trim",
            Op::Extend => "mod.extend",
            Op::Split => "mod.split",
            Op::Align => "mod.align",
            Op::Scale => "mod.scale",
        }
    }
    /// Title of the card a long run of this tool shows.
    fn title(self) -> &'static str {
        match self {
            Op::Move => "cmd.mod.move",
            Op::Copy => "cmd.mod.copy",
            Op::Rotate => "cmd.mod.rotate",
            Op::Mirror => "cmd.mod.mirror",
            Op::MirrorDraw => "cmd.mod.mirror_draw",
            Op::Array => "cmd.mod.array",
            Op::Offset => "cmd.mod.offset",
            Op::Trim => "cmd.mod.trim",
            Op::Extend => "cmd.mod.extend",
            Op::Split => "cmd.mod.split",
            Op::Align => "cmd.mod.align",
            Op::Scale => "cmd.mod.scale",
        }
    }

    /// Works on the selection (otherwise on elements clicked).
    pub fn needs_selection(self) -> bool {
        matches!(
            self,
            Op::Move
                | Op::Copy
                | Op::Rotate
                | Op::Mirror
                | Op::MirrorDraw
                | Op::Array
                | Op::Scale
        )
    }
}

/// Tool options (the options panel).
#[derive(Clone, Debug, PartialEq)]
pub struct Opts {
    pub copy: bool,
    /// Orthogonal only.
    pub constrain: bool,
    /// Break connections (the model recomputes joints).
    pub disjoin: bool,
    pub multiple: bool,
    /// Array: the instance count including the original.
    pub count: usize,
    /// Array: the second point is the last instance (otherwise the second).
    pub to_last: bool,
    pub radial: bool,
    /// Offset, m.
    pub dist: f64,
    /// Split: 2 and more divides the picked wall into equal parts; 0 splits at the point.
    pub parts: usize,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            copy: false,
            constrain: false,
            disjoin: false,
            multiple: false,
            count: 4,
            to_last: false,
            radial: false,
            dist: 0.5,
            parts: 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModTool {
    pub op: Op,
    pub opts: Opts,
    pub targets: Vec<Sel>,
    /// Tool-first: elements are being picked (Enter/"Done" moves on).
    pub selecting: bool,
    pub pts: Vec<V2>,
    /// Picked walls (trim, boundary, align reference, mirror axis).
    pub walls: Vec<i64>,
    /// Picked line element that is not a wall (the same roles as `walls`).
    line: Option<LineAt>,
    /// Split: the slab being cut, its line starts at `pts[0]`.
    slab: Option<i64>,
    pub input: String,
    /// Decimal mark of the language `input` is read in (set by the panel that shows the tool).
    pub mark: crate::units::DecimalMark,
    pub cursor: V2,
    /// Pick radius, m.
    pub r: f64,
    /// Snap candidates for the last hovered point (shared service), the Tab choice and that point.
    pub snaps: Vec<crate::snap::Snap>,
    pub snap_idx: usize,
    snap_raw: Option<V2>,
    /// Ghost preview and refusal of the pending edit (`crate::trial`).
    pub trial: crate::trial::Trial,
    /// Kinds `Lane::start` already left out of `targets`; keeps the final status a warning.
    pub held_back: String,
    /// Shifts of the copies made from the same originals.
    laid: Series<V2>,
    /// Shift is held: "Constrain" the other way round.
    flip: bool,
    /// Drafting view: points are not snapped to the (hidden) plan.
    pub free: bool,
    pub ghost: Ghost,
    cut: CutGhost,
    /// A body drag took the cursor past the snap: no marker for a point that is not used.
    pub unbound: bool,
    /// The tool stayed after a result: Enter with nothing typed is done with it.
    made: bool,
    /// Undo steps there were at the first pick: what was written since goes back before it.
    picked_at: usize,
}

/// How a write on the worker ended, told to the click that sent it when it ran inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Came {
    Written,
    Failed,
    /// Something stands there already: nothing was made, the points stay.
    Taken,
}

/// What an array repeats: a displacement, or a sweep (radians) about a centre.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Along {
    Line(V2),
    Turn(V2, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Nothing,
    /// The operation was applied; the tool continues (Multiple/chain).
    Done,
    Exit,
    /// A rule declined the action before anything changed.
    Refused(String),
    /// The operation was tried and failed.
    Error(String),
}

/// Typed canvas length (Move/Copy distance, Offset) read by the length-field rules in the
/// tool's language: `3 000`, `3,5` (ru) and `1,000` (en) mean what they mean everywhere else.
pub(crate) fn typed_length(
    text: &str,
    u: crate::units::Units,
    mark: crate::units::DecimalMark,
) -> Result<f64, crate::units::InputError> {
    crate::units::parse_edit_length_lang(text, u, &crate::expr_field::Scope::none(), mark)
}

/// A typed shift: `distance` along `toward`, or `distance<angle` at that angle (degrees,
/// counter-clockwise from the first axis of the view); else the reason it does not read.
pub(crate) fn typed_shift(
    text: &str,
    toward: V2,
    units: crate::units::Units,
    mark: crate::units::DecimalMark,
) -> Result<V2, String> {
    let (dist, angle) = match text.split_once('<') {
        Some((d, a)) => (d, Some(a)),
        None => (text, None),
    };
    let l = typed_length(dist, units, mark).map_err(|e| bad_length_text(&e, text, mark))?;
    let u = match angle {
        Some(a) => {
            let deg = crate::units::parse_locale_number(a.trim(), mark)
                .map_err(|_| crate::tr("modify_ops.op.not_angle", &[("text", a)]))?;
            let r = deg.to_radians();
            v2(r.cos(), r.sin())
        }
        None => toward,
    };
    Ok(u * l)
}

/// Typed array count read like the count part of the 3D array bar (`count;`): a whole number
/// from 2 to the array maximum, anything else is no count.
pub(crate) fn typed_count(text: &str, mark: crate::units::DecimalMark) -> Option<usize> {
    let t = text.trim();
    if t.is_empty() || t.contains(crate::units::PAIR_SEP) {
        return None;
    }
    let s = format!("{t}{}", crate::units::PAIR_SEP);
    match crate::edit3d::mirror_array::read_typed(&s, false, crate::units::Units::Metric, mark) {
        Ok((Some(n), None)) => Some(n),
        _ => None,
    }
}

pub(crate) fn bad_length_text(e: &crate::units::InputError, text: &str, mark: crate::units::DecimalMark) -> String {
    let ru = mark == crate::units::DecimalMark::Comma;
    let why = crate::units::typed_error_text(e, text, ru);
    let why = crate::tr_lang(ru, "unit_fmt.units.in_field", &[("field", &crate::tr_lang(ru, crate::units::UnitField::Distance.key(), &[])), ("why", &why)]);
    crate::tr_lang(ru, "pair_input.op.bad_length", &[("text", text), ("why", &why)])
}

fn bad_count_text(text: &str, mark: crate::units::DecimalMark) -> String {
    let ru = mark == crate::units::DecimalMark::Comma;
    let (lo, hi) = (crate::modify_opts::COUNT_MIN.to_string(), crate::modify_opts::COUNT_MAX.to_string());
    crate::tr_lang(ru, "pair_input.op.bad_count", &[("text", text.trim()), ("min", &lo), ("max", &hi)])
}

/// A model operation target; masses are separate (moved by their own operation, see `translate`).
/// From `Sel::Ext` a ramp, a divider and a shaft are editable; what is not editable is named by `skipped`.
pub(crate) fn target(s: Sel) -> Option<Target> {
    Some(match s {
        Sel::Wall(id) => Target::Wall(id),
        Sel::Opening(id) => Target::Opening(id),
        Sel::Curtain(id) => Target::Curtain(id),
        Sel::Slab(id) => Target::Slab(id),
        Sel::Room(id) => Target::Room(id),
        Sel::Mep(id) => Target::MepRun(id),
        Sel::Comp(id) => Target::Component(id),
        Sel::Body(k, id) => k.target(id),
        Sel::Ext(c, id) if c == crate::scene_ids::EXT_SOLID => Target::Solid(id),
        Sel::Ext(c, id) if c == crate::scene_ids::EXT_TOPO => Target::Topo(id),
        Sel::Ext(c, id) => match crate::editor::structx::kind_of(c) {
            Some("ramp") => Target::Ramp(id),
            Some("room_sep") => Target::RoomSep(id),
            Some("roof") => Target::Roof(id),
            Some("shaft") => Target::Shaft(id),
            Some("stair") => Target::Stair(id),
            Some("railing") => Target::Railing(id),
            Some("grid") => Target::Grid(id),
            Some("ref_plane") => Target::RefPlane(id),
            Some("footing") => Target::Footing(id),
            Some("strip_footing") => Target::StripFooting(id),
            Some("raft") => Target::Raft(id),
            Some("brace") => Target::Brace(id),
            Some("truss") => Target::Truss(id),
            Some("beam_system") => Target::BeamSystem(id),
            Some("zone") => Target::Zone(id),
            _ => return None,
        },
        // a panel is a sub-element: moving it must never move its wall
        Sel::Mass(_) | Sel::Anno(_) | Sel::Panel(..) => return None,
    })
}

/// Shortest reference or target length the scale tool accepts, m.
const SCALE_EPS: f64 = 1e-6;

/// Clicks nearer than this are one point, m: no distance, no direction, a copy on its original.
const SAME_POINT: f64 = 1e-6;

/// Copies laid one after another, each with the id of its undo entry: none goes twice to one place.
/// An undone copy frees its place; any other edit ends the row, a change of the view does not.
#[derive(Clone, Debug)]
pub(crate) struct Series<T>(Vec<(u64, T)>);

impl<T> Default for Series<T> {
    fn default() -> Self {
        Self(vec![])
    }
}

impl<T> Series<T> {
    pub(crate) fn has(&mut self, ed: &Editor, same: impl Fn(&T) -> bool) -> bool {
        let (_, ids) = ed.undo_entries();
        self.0.retain(|x| ids.contains(&x.0));
        if self.0.last().map(|x| x.0) != ed.last_change() {
            self.0.clear();
        }
        self.0.iter().any(|x| same(&x.1))
    }

    pub(crate) fn push(&mut self, ed: &Editor, place: T) {
        // a copy still on its way has no undo entry: the last one belongs to another edit
        if crate::ai::apply_job::busy() {
            return;
        }
        if let Some(id) = ed.last_change() {
            self.0.push((id, place));
        }
    }
}

/// A copy by `v` of elements and annotations, refused when all of them stand there already.
fn copy_once(m: &mut Model, ts: &[Target], notes: &[i64], v: V2) -> Result<(), ddc_model::Error> {
    let d = (v.x, v.y);
    if notes.is_empty() {
        return crate::clip_tools::copy_unless_there(m, |m| m.copy_elements(ts, &[d]));
    }
    crate::clip_tools::rows_unless_there(m, |m| {
        let made = if ts.is_empty() { vec![] } else { m.copy_elements(ts, &[d])? };
        let mut made: Vec<(&str, i64)> = made.into_iter().map(Target::row).collect();
        let new = m.copy_annos(notes, &[ddc_model::AnnoXf::Move(d)])?;
        made.extend(new.into_iter().map(|id| ("anno", id)));
        Ok(made)
    })
}

/// A turn, mirror or scale; as a copy it is refused like [`copy_once`].
fn placed(copy: bool, lay: impl Fn(&mut Model) -> Result<Vec<Target>, ddc_model::Error> + Send + Sync + 'static) -> OpFn {
    op_fn(move |m| if copy { crate::clip_tools::copy_unless_there(m, &lay) } else { lay(m).map(|_| ()) })
}

/// The same copy already stands there.
pub(crate) fn already_there() -> String {
    crate::tr("clip.why.taken", &[])
}

fn same_point() -> Out {
    Out::Refused(crate::tr("drafting_tools.free.zero", &[]))
}

/// Factor of the scale tool: new length (base to `c`) over reference length (base to `r`).
fn scale_factor(o: V2, r: V2, c: V2) -> Option<f64> {
    let (l0, l1) = ((r - o).len(), (c - o).len());
    (l0 >= SCALE_EPS && l1 >= SCALE_EPS).then(|| l1 / l0)
}

/// Steps of a radial array: at a full circle the last copy does not fall on the original.
fn turn_parts(total: f64, n: usize) -> f64 {
    let full = (total.abs() - std::f64::consts::TAU).abs() < 1e-9;
    (if full { n } else { n - 1 }) as f64
}

/// Two placements of a radial array fall on one another.
fn laps(total: f64, n: usize) -> bool {
    let step = total / turn_parts(total, n) / std::f64::consts::TAU;
    (1..n).map(|k| step * k as f64).any(|t| (t - t.round()).abs() < 1e-9)
}

fn ang(v: V2) -> f64 {
    v.y.atan2(v.x)
}

fn rot(p: V2, c: V2, a: f64) -> V2 {
    let (s, k) = a.sin_cos();
    let d = p - c;
    c + v2(d.x * k - d.y * s, d.x * s + d.y * k)
}

fn reflect(p: V2, a: V2, b: V2) -> V2 {
    let d = b - a;
    let l2 = d.dot(d).max(1e-18);
    let q = a + d * ((p - a).dot(d) / l2);
    q * 2.0 - p
}

/// What the second click of a two-line tool does.
struct Second {
    op: OpFn,
    /// The same for clicks with the same result (see [`crate::trial::Ask::key`]).
    key: u64,
    /// The lines it changes that are no walls.
    lines: Vec<Target>,
}

/// The nearest wall under a point (by face/axis, pick radius `r`).
pub fn wall_at(ed: &Editor, p: V2, r: f64) -> Option<i64> {
    selection::candidates(ed, p, r, |_| true)
        .into_iter()
        .find_map(|c| match c.as_slice() {
            [Sel::Wall(id)] => Some(*id),
            _ => None,
        })
}

/// The line a click of a line tool means: a selected one first, then a wall, else the line
/// element whose axis is nearest.
fn line_at(ed: &Editor, p: V2, r: f64) -> Option<Target> {
    let found: Vec<(Sel, Target)> = selection::candidates(ed, p, r, |_| true)
        .into_iter()
        .filter_map(|c| match c.as_slice() {
            [s] => Some((*s, target(*s)?)),
            _ => None,
        })
        .collect();
    let wall = |t: &Target| matches!(t, Target::Wall(_));
    let mut lines: Vec<(Sel, Target, f64)> = found
        .iter()
        .filter(|x| !wall(&x.1))
        .filter_map(|&(s, t)| Some((s, t, ed.model.line_axis(t)?.distance((p.x, p.y)))))
        .collect();
    lines.sort_by(|a, b| a.2.total_cmp(&b.2));
    let picked = lines.iter().find(|x| ed.selection.contains(&x.0)).map(|x| x.1);
    picked
        .or_else(|| found.iter().map(|x| x.1).find(wall))
        .or_else(|| lines.first().map(|x| x.1))
}

/// Table and id of a line element that is not a wall.
fn line_key(t: Target) -> Option<(&'static str, i64)> {
    Some(match t {
        Target::Beam(i) => ("beam", i),
        Target::Brace(i) => ("brace", i),
        Target::MepRun(i) => ("mep_run", i),
        Target::Railing(i) => ("railing", i),
        Target::StripFooting(i) => ("strip_footing", i),
        Target::Curtain(i) => ("curtain_wall", i),
        Target::RoomSep(i) => ("room_sep", i),
        Target::Grid(i) => ("grid", i),
        Target::RefPlane(i) => ("ref_plane", i),
        Target::Ramp(i) => ("ramp", i),
        _ => return None,
    })
}

/// The slab under a point and whether the point is inside its outline.
fn slab_at(ed: &Editor, p: V2, r: f64) -> Option<(i64, bool)> {
    selection::candidates(ed, p, r, |_| true)
        .into_iter()
        .find_map(|c| match c.as_slice() {
            [s @ Sel::Slab(id)] => {
                let o = selection::outlines(ed, *s);
                Some((*id, o.iter().any(|o| selection::inside_poly(p, o))))
            }
            _ => None,
        })
}

/// Points to draw a line element, `at` is the part between two stations.
pub(crate) fn line_pts(l: &ddc_model::Line, at: Option<(f64, f64)>) -> Vec<V2> {
    let l = match at {
        Some((a, b)) => l.part(a, b),
        None => l.clone(),
    };
    match l.arc() {
        Some(a) => (0..=32)
            .map(|k| a.point_at(a.length() * f64::from(k) / 32.0))
            .collect(),
        None => l.pts.iter().map(|p| v2(p.0, p.1)).collect(),
    }
}

/// Where a split puts its cut: at the click, or at the typed distance from the nearer end.
fn split_point(l: &ddc_model::Line, p: V2, typed: Option<f64>) -> Option<(f64, f64)> {
    let s = l.station((p.x, p.y));
    let s = match typed {
        // a station past the end of an arc would come round to its start
        Some(v) if l.arc().is_some() && v >= l.plan_len() => return None,
        Some(v) if s <= l.plan_len() / 2.0 => v,
        Some(v) => l.plan_len() - v,
        None => s,
    };
    let q = l.point(s);
    Some((q.0, q.1))
}

fn axis(ed: &Editor, id: i64) -> Option<(V2, V2)> {
    ed.walls.iter().find(|w| w.id == id).map(|w| (w.a, w.b))
}

fn op_fn(f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) -> OpFn {
    OpFn(Arc::new(f))
}

impl ModTool {
    pub fn new(op: Op, sel: &[Sel]) -> Self {
        let opts = Opts {
            multiple: op == Op::Copy,
            copy: matches!(op, Op::Mirror | Op::MirrorDraw),
            ..Default::default()
        };
        Self {
            op,
            opts,
            targets: sel.to_vec(),
            selecting: op.needs_selection() && sel.is_empty(),
            pts: vec![],
            walls: vec![],
            line: None,
            slab: None,
            input: String::new(),
            mark: crate::units::ui_decimal_mark(),
            cursor: v2(0.0, 0.0),
            r: 0.1,
            snaps: vec![],
            snap_idx: 0,
            snap_raw: None,
            trial: Default::default(),
            held_back: String::new(),
            laid: Series::default(),
            flip: false,
            free: false,
            ghost: Default::default(),
            cut: Default::default(),
            unbound: false,
            made: false,
            picked_at: 0,
        }
    }

    pub(crate) fn takes_points(&self) -> bool {
        !self.free
            && !self.selecting
            && (matches!(
                self.op,
                Op::Move | Op::Copy | Op::Rotate | Op::MirrorDraw | Op::Array | Op::Scale
            ) || self.ends_free_line())
    }

    /// The next click ends a line begun off any element: a mirror axis or the cut of a slab.
    pub(crate) fn ends_free_line(&self) -> bool {
        !self.pts.is_empty() && (self.op == Op::Mirror || self.op == Op::Split && self.slab.is_some())
    }

    /// Works by clicks on lines, with no selection: its result has no outline of its own to show.
    pub(crate) fn picks_lines(&self) -> bool {
        matches!(self.op, Op::Trim | Op::Extend | Op::Align | Op::Split | Op::Offset)
    }

    /// The axis a click of Mirror on a wall or a straight line means.
    fn mirror_axis(&self, ed: &Editor, p: V2) -> Option<(V2, V2)> {
        if let Some(w) = wall_at(ed, p, self.r) {
            return axis(ed, w);
        }
        let l = ed.model.line_axis(line_at(ed, p, self.r)?).filter(|l| l.bulge == 0.0)?;
        let (a, b) = l.piece((p.x, p.y));
        Some((v2(a.0, a.1), v2(b.0, b.1)))
    }

    /// Cursor snapped like the draw tools; keeps the Tab choice while the pointer stays put.
    fn resolve(&mut self, ed: &Editor, p: V2) -> V2 {
        if !self.takes_points() {
            return p;
        }
        let same = self
            .snap_raw
            .is_some_and(|q| (q - p).len() <= ed.tool.radius * 0.25);
        if !same {
            let mut list = ed.snap_list(p, self.pts.last().copied(), ed.tool.radius, None);
            if !ed.tool.underlay_segs.is_empty() {
                let lines = crate::snap::underlay_candidates(&ed.tool.underlay_segs, p, ed.tool.radius);
                crate::snap::merge(&mut list, lines, p);
            }
            self.snaps = crate::snap_refine::gate(list, p, ed.tool.no_snap);
            self.snap_idx = 0;
            self.snap_raw = Some(p);
        }
        self.snaps.get(self.snap_idx).map_or(p, |s| s.p)
    }

    /// The snap the cursor sits on, if it is more than the free point.
    pub fn snap(&self) -> Option<crate::snap::Snap> {
        self.snaps
            .get(self.snap_idx)
            .copied()
            .filter(|s| s.kind != crate::snap::SnapKind::Free)
            .filter(|_| !self.unbound)
    }

    /// Tab: next candidate under the cursor.
    pub fn tab(&mut self) {
        if self.snaps.len() > 1 {
            self.snap_idx = (self.snap_idx + 1) % self.snaps.len();
            if let Some(s) = self.snaps.get(self.snap_idx) {
                self.cursor = self.constrained(s.p);
            }
        }
    }

    /// Click from the plan: the point is snapped first, then handled as [`ModTool::click`].
    pub fn click_snapped(&mut self, ed: &mut Editor, p: V2) -> Out {
        let p = if self.selecting { p } else { self.resolve(ed, p) };
        self.snap_raw = None;
        let o = self.click(ed, p);
        if o == Out::Nothing && self.picked() {
            self.picked_at = ed.undo_depth();
        }
        o
    }

    /// Ctrl+Z with a line or a slab picked takes the pick back, unless a write followed it
    /// (`depth`: the undo steps now).
    pub(crate) fn undo_pick(&mut self, depth: usize) -> bool {
        if self.selecting || !self.picked() || self.picked_at < depth {
            return false;
        }
        self.drop_picked();
        self.pts.clear();
        self.input.clear();
        true
    }

    /// Does a click at `p`, or Enter, write the selection now? Only a beginning is false.
    pub(crate) fn next_writes(&self, ed: &Editor, p: Option<V2>) -> bool {
        if self.selecting {
            return false;
        }
        let n = self.pts.len();
        match (self.op, p) {
            (Op::Move | Op::Copy | Op::MirrorDraw, Some(_)) => n == 1,
            (Op::Rotate | Op::Scale, Some(_)) => n == 2 || n == 1 && !self.input.is_empty(),
            (Op::Array, Some(_)) => n == if self.opts.radial { 2 } else { 1 },
            (Op::Mirror, Some(p)) => n == 1 || self.mirror_axis(ed, p).is_some(),
            (Op::Array, None) => self.typed_array(ed.tool.units).is_some(),
            (op, None) => op.needs_selection() && !self.input.is_empty(),
            _ => false,
        }
    }

    /// The selection box center (the rotation center by default).
    fn center(&self, ed: &Editor) -> Option<V2> {
        let pts: Vec<V2> = self
            .targets
            .iter()
            .flat_map(|&s| selection::outlines(ed, s))
            .flatten()
            .collect();
        let (mut lo, mut hi) = (v2(f64::MAX, f64::MAX), v2(f64::MIN, f64::MIN));
        for p in &pts {
            lo = v2(lo.x.min(p.x), lo.y.min(p.y));
            hi = v2(hi.x.max(p.x), hi.y.max(p.y));
        }
        (!pts.is_empty()).then(|| (lo + hi) * 0.5)
    }

    /// The step for the hint `hint.<op>.<step>`.
    pub fn step(&self) -> &'static str {
        if self.selecting {
            return "select";
        }
        let n = self.pts.len();
        match self.op {
            Op::Move | Op::Copy | Op::MirrorDraw => ["first", "second"][n.min(1)],
            Op::Array if self.opts.radial => ["center", "first", "second"][n.min(2)],
            Op::Array => ["first", "second"][n.min(1)],
            Op::Rotate => ["first", "second"][n.saturating_sub(1).min(1)],
            Op::Mirror => ["pick", "second"][n.min(1)],
            Op::Split if self.opts.parts >= 2 => "parts",
            Op::Split if self.slab.is_some() => "slab",
            Op::Offset | Op::Split => "pick",
            Op::Trim | Op::Align => ["first", "second"][usize::from(self.picked())],
            Op::Extend => ["boundary", "target"][usize::from(self.picked())],
            Op::Scale => ["first", "second", "third"][n.min(2)],
        }
    }

    /// The first line of trim, extend or align is picked.
    fn picked(&self) -> bool {
        !self.walls.is_empty() || self.line.is_some() || self.slab.is_some()
    }

    fn drop_picked(&mut self) {
        self.walls.clear();
        self.line = None;
        self.slab = None;
    }

    /// One first pick serves several second ones.
    fn keeps_first(&self) -> bool {
        self.op == Op::Extend || self.op == Op::Align && self.opts.multiple
    }

    /// Keeps the first line of a two-line tool.
    fn pick_first(&mut self, t: Target, p: V2) {
        // one taken back with Undo is still held
        self.drop_picked();
        match t {
            Target::Wall(w) => self.walls.push(w),
            of => {
                self.line = Some(LineAt {
                    of,
                    at: (p.x, p.y),
                })
            }
        }
    }

    /// The first line and its click, while it is in the model; a wall is one piece, so its middle
    /// serves without a click.
    fn first_line(&self, ed: &Editor) -> Option<LineAt> {
        let Some(&w) = self.walls.first() else {
            return self.line.filter(|l| ed.model.line_axis(l.of).is_some());
        };
        ed.model.line_axis(Target::Wall(w))?;
        let at = match self.pts.first() {
            Some(q) => *q,
            None => {
                axis(ed, w)?;
                let l = ed.model.line_axis(Target::Wall(w))?;
                let m = l.point(l.plan_len() / 2.0);
                v2(m.0, m.1)
            }
        };
        Some(LineAt {
            of: Target::Wall(w),
            at: (at.x, at.y),
        })
    }

    fn no_line() -> Out {
        Out::Refused(crate::tr("modify_ops.op.pick_wall", &[]))
    }

    /// The edit a click at `p` makes once trim, extend or align has its first line, or the cut of
    /// a slab its first point; `None` before that, `Err` its refusal. Click and preview share it.
    fn second_op(&self, ed: &Editor, p: V2) -> Option<Result<Second, Out>> {
        let click = (p.x, p.y);
        if self.op == Op::Split {
            let s = self.slab.filter(|s| ed.slabs.iter().any(|x| x.id == *s))?;
            let a = *self.pts.first()?;
            let op = op_fn(move |m| m.split_slab(s, (a.x, a.y), click).map(|_| ()));
            let key = crate::trial::Key::new("cut").h(ed.model.change_head()).h(s).p(a).p(p).done();
            return Some(Ok(Second { op, key, lines: vec![] }));
        }
        let first = self.first_line(ed)?;
        let Some(t) = line_at(ed, p, self.r) else {
            return Some(Err(Self::no_line()));
        };
        let op = match self.op {
            Op::Trim => match (first.of, t) {
                (Target::Wall(a), Target::Wall(b)) => {
                    op_fn(move |m| m.trim_corner_at(a, b, Some(first.at), Some(click)))
                }
                _ => op_fn(move |m| m.trim_line(first, LineAt { of: t, at: click })),
            },
            Op::Extend => match (first.of, t) {
                (Target::Wall(b), Target::Wall(w)) => {
                    let (Some((a0, a1)), Some((b0, b1))) = (axis(ed, w), axis(ed, b)) else {
                        return Some(Err(Self::no_line()));
                    };
                    let (d1, d2) = (a1 - a0, b1 - b0);
                    let straight = |id| ed.walls.iter().any(|x| x.id == id && x.bulge == 0.0);
                    let both = straight(w) && straight(b);
                    if w == b || both && (d1.x * d2.y - d1.y * d2.x).abs() <= 1e-9 * d1.len() * d2.len() {
                        return Some(Err(Out::Error(crate::tr("tr.parallel", &[]))));
                    }
                    op_fn(move |m| m.trim_to_at(w, Reference::Wall(b), Some(click)))
                }
                _ => op_fn(move |m| m.extend_line(LineAt { of: t, at: click }, first)),
            },
            Op::Align => {
                // a double click on the reference: the element to align is still asked for
                if first.of == t {
                    return Some(Err(Self::no_line()));
                }
                let line = match first.of {
                    Target::Wall(w) => axis(ed, w).map(|(a, b)| ((a.x, a.y), (b.x, b.y))),
                    of => ed.model.line_axis(of).map(|l| l.piece(first.at)),
                };
                let Some((a, b)) = line else {
                    return Some(Err(Self::no_line()));
                };
                let e = match t {
                    Target::Wall(w) => AlignEdge::WallAxis(w),
                    of => AlignEdge::LineAxis(of, click),
                };
                op_fn(move |m| m.align(e, a, b))
            }
            _ => return None,
        };
        let lines = [first.of, t].into_iter().filter(|t| !matches!(t, Target::Wall(_))).collect();
        Some(Ok(Second { op, key: self.second_key(ed, first, t, p), lines }))
    }

    /// The same number for every click that gives the same result: the part of the line clicked
    /// and its side of the first one. An arc is told apart by the point.
    fn second_key(&self, ed: &Editor, first: LineAt, t: Target, p: V2) -> u64 {
        let of = |q: (f64, f64)| v2(q.0, q.1);
        let k = crate::trial::Key::new(self.op.key()).h(ed.model.change_head()).h((first.of, t)).p(of(first.at));
        let (Some(l), Some(o)) = (ed.model.line_axis(t), ed.model.line_axis(first.of)) else {
            return k.p(p).done();
        };
        if l.bulge != 0.0 || o.bulge != 0.0 {
            return k.p(p).done();
        }
        let (a, b) = l.piece((p.x, p.y));
        let (c, d) = o.piece(first.at);
        let q = l.point(l.station((p.x, p.y)));
        let (u, v) = (of(d) - of(c), v2(q.0, q.1) - of(c));
        let side = (u.x * v.y - u.y * v.x) / u.len().max(1e-12);
        k.p(of(a)).p(of(b)).h((side > 1e-6, side < -1e-6)).done()
    }

    /// Runs the second click of a two-line tool. A refusal leaves the first pick for another try;
    /// after a success only the boundary of Extend and the reference of a multiple Align stay.
    fn run_second(&mut self, ed: &mut Editor, op: OpFn) -> Out {
        let kept = (self.walls.clone(), self.line, self.slab, self.pts.clone());
        let out = self.run(ed, op, true);
        if out != Out::Done {
            (self.walls, self.line, self.slab, self.pts) = kept;
        } else if !self.keeps_first() {
            self.drop_picked();
            self.pts.clear();
        }
        out
    }

    /// A click of trim, extend or align: the first line, then what goes to it.
    fn click_lines(&mut self, ed: &mut Editor, p: V2) -> Out {
        match self.second_op(ed, p) {
            Some(Ok(s)) => return self.run_second(ed, s.op),
            Some(Err(o)) => return o,
            None => {}
        }
        let Some(t) = line_at(ed, p, self.r) else {
            return Self::no_line();
        };
        if self.op == Op::Align {
            let bent = ed.model.line_axis(t).is_some_and(|l| l.bulge != 0.0);
            if bent && !matches!(t, Target::Wall(_)) {
                return Out::Refused(crate::tr("modify_ops.line.curved", &[]));
            }
        }
        self.pick_first(t, p);
        self.pts.clear();
        if self.op == Op::Trim {
            self.pts.push(p);
        }
        Out::Nothing
    }

    /// The offset a click at `p` makes: a parallel copy of a line, or a slab outline moved to
    /// the side of the click.
    fn offset_op(&self, ed: &Editor, p: V2, dist: f64) -> Option<OpFn> {
        let Some(t) = line_at(ed, p, self.r) else {
            let (id, inside) = slab_at(ed, p, self.r)?;
            let d = if inside { -dist } else { dist };
            return Some(op_fn(move |m| m.offset_slab(id, d)));
        };
        if let Target::Wall(w) = t {
            let left = ed.model.line_axis(t)?.left_of((p.x, p.y));
            return Some(op_fn(move |m| m.offset_wall(w, dist, left).map(|_| ())));
        }
        let (kind, id) = line_key(t)?;
        let left = ed.model.line_axis(t)?.left_of((p.x, p.y));
        Some(op_fn(move |m| m.offset_line(kind, id, dist, left).map(|_| ())))
    }

    fn click_split(&mut self, ed: &mut Editor, p: V2) -> Out {
        // a slab is cut by a line of two clicks, the first one inside it
        if let Some(Ok(s)) = self.second_op(ed, p) {
            return self.run_second(ed, s.op);
        }
        // one taken back with Undo is still held
        if self.slab.take().is_some() {
            self.pts.clear();
        }
        let Some(t) = line_at(ed, p, self.r) else {
            if let (Some((s, true)), true) = (slab_at(ed, p, self.r), self.opts.parts < 2) {
                self.slab = Some(s);
                self.pts = vec![p];
                return Out::Nothing;
            }
            return Self::no_line();
        };
        let n = self.opts.parts;
        if n < 2 {
            if let Some(o) = self.bad_input(ed) {
                return o;
            }
        }
        let Target::Wall(w) = t else {
            let (Some((kind, id)), Some(l)) = (line_key(t), ed.model.line_axis(t)) else {
                return Self::no_line();
            };
            if n >= 2 {
                return self.run(ed, op_fn(move |m| m.divide_line(kind, id, n).map(|_| ())), true);
            }
            let typed = self.parse(ed);
            self.input.clear();
            let Some(at) = split_point(&l, p, typed) else {
                return self.run(ed, op_fn(move |_| Err(ddc_model::Error::Modify(ddc_model::ModifyError::OffWall(id)))), true);
            };
            return self.run(ed, op_fn(move |m| m.split_line(kind, id, at).map(|_| ())), true);
        };
        if n >= 2 {
            return self.run(ed, op_fn(move |m| m.divide_wall(w, n).map(|_| ())), true);
        }
        let Some(l) = ed.model.line_axis(t) else {
            return Self::no_line();
        };
        let typed = self.parse(ed);
        self.input.clear();
        let Some(at) = split_point(&l, p, typed) else {
            return self.run(ed, op_fn(move |_| Err(ddc_model::Error::Modify(ddc_model::ModifyError::OffWall(w)))), true);
        };
        self.run(ed, op_fn(move |m| m.split_wall_at(w, at).map(|_| ())), true)
    }

    /// The cursor with "Constrain" applied (0/90 degrees from the base or the centre).
    pub fn constrained(&self, p: V2) -> V2 {
        self.pts.first().map_or(p, |&o| self.ortho(o, p))
    }

    fn ortho(&self, o: V2, p: V2) -> V2 {
        let d = p - o;
        if self.opts.constrain == self.flip {
            p
        } else if d.x.abs() >= d.y.abs() {
            v2(p.x, o.y)
        } else {
            v2(o.x, p.y)
        }
    }

    /// The point a typed value is counted from: the one clicked, else the middle of the selection.
    fn base(&self, ed: &Editor) -> Option<V2> {
        self.pts.first().copied().or_else(|| self.center(ed))
    }

    /// The rotation still turns about the middle of the selection, not about a point put there.
    pub fn auto_center(&self, ed: &Editor) -> bool {
        self.op == Op::Rotate
            && self.pts.len() == 1
            && self.center(ed).is_some_and(|c| (c - self.pts[0]).len() < 1e-9)
    }

    /// Unit direction a typed distance goes from `base`: to the cursor, constrained like it.
    fn toward(&self, base: V2) -> V2 {
        let d = self.ortho(base, self.cursor) - base;
        if d.len() > 1e-9 {
            d * (1.0 / d.len())
        } else {
            v2(1.0, 0.0)
        }
    }

    /// The typed number of an angle (degrees) or a factor.
    fn typed_number(&self) -> Option<f64> {
        let text = self.input.trim().trim_end_matches('\u{b0}');
        crate::units::parse_locale_number(text, self.mark).ok().filter(|v| v.is_finite())
    }

    /// Displacement of a move or a copy now: the typed one when it reads, else to the cursor.
    fn vector(&self, ed: &Editor) -> Option<V2> {
        if !self.input.is_empty() {
            let base = self.base(ed)?;
            if let Ok(v) = self.typed_vector(&self.input, base, ed.tool.units) {
                return Some(v);
            }
        }
        Some(self.cursor - *self.pts.first()?)
    }

    /// Centre and angle (radians) of a rotation now, typed or by the two rays.
    fn turn(&self, ed: &Editor) -> Option<(V2, f64)> {
        if let Some(deg) = self.typed_number() {
            return Some((self.base(ed)?, deg.to_radians()));
        }
        match self.pts.as_slice() {
            [o, r1] => Some((*o, ang(self.cursor - *o) - ang(*r1 - *o))),
            _ => None,
        }
    }

    /// Base and factor of a scale now, typed or by the two lengths.
    fn factor(&self, ed: &Editor) -> Option<(V2, f64)> {
        if let Some(k) = self.typed_number() {
            return (k > 0.0).then_some((self.base(ed)?, k));
        }
        match self.pts.as_slice() {
            [o, r] => Some((*o, scale_factor(*o, *r, self.cursor)?)),
            _ => None,
        }
    }

    /// The other end of a mirror axis from `a`: at the typed angle, else the cursor.
    fn axis_end(&self, a: V2) -> V2 {
        self.typed_number().map_or(self.cursor, |deg| {
            let r = deg.to_radians();
            a + v2(r.cos(), r.sin()) * (self.cursor - a).len().max(1.0)
        })
    }

    /// `count;value` as the array bar in 3D takes it: the count and the step (m) or the angle
    /// (degrees). A lone number stays the count.
    fn typed_array(&self, units: crate::units::Units) -> Option<(usize, f64)> {
        use crate::edit3d::mirror_array::read_typed;
        match read_typed(&self.input, self.opts.radial, units, self.mark) {
            Ok((Some(n), Some(v))) => Some((n, v)),
            _ => None,
        }
    }

    /// Count and displacement (or sweep) of an array now, typed or by the points.
    fn array_now(&self, ed: &Editor) -> Option<(usize, Along)> {
        let typed = self.typed_array(ed.tool.units);
        let lone = typed_count(&self.input, self.mark);
        let n = typed.map(|t| t.0).or(lone).unwrap_or(self.opts.count).max(2);
        if self.opts.radial {
            let o = *self.pts.first()?;
            let total = match typed {
                Some((_, deg)) => deg.to_radians(),
                None => {
                    self.pts.get(1)?;
                    self.sweep(self.cursor)
                }
            };
            return Some((n, Along::Turn(o, total)));
        }
        let v = match typed {
            Some((_, l)) => self.toward(self.base(ed)?) * l,
            None => self.cursor - *self.pts.first()?,
        };
        Some((n, Along::Line(v)))
    }

    /// The lines as a click at the cursor would trim or extend them; nothing where it is refused.
    fn trim_ghost(&self, ed: &Editor) -> Vec<(V2, V2)> {
        let hover = line_at(ed, self.cursor, self.r).filter(|_| self.picked());
        let (Some(of), Some(first)) = (hover, self.first_line(ed)) else {
            return vec![];
        };
        let at = (self.cursor.x, self.cursor.y);
        let straight = |t: Target| match t {
            Target::Wall(w) => ed.walls.iter().find(|x| x.id == w && x.bulge == 0.0).map(|x| x.id),
            _ => None,
        };
        let (Some(f), Some(w)) = (straight(first.of), straight(of)) else {
            let at = LineAt { of, at };
            let plan = match self.op {
                Op::Trim => ed.model.trim_plan(first, at),
                _ => ed.model.extend_plan(at, first),
            };
            return plan.map_or(vec![], |p| self.cut.lines(ed, p));
        };
        let click = Some(at);
        let axes = match self.op {
            Op::Trim => ed.model.trim_corner_preview(f, w, Some(first.at), click),
            _ => ed.model.trim_preview(w, Reference::Wall(f), click),
        };
        axes.unwrap_or_default().into_iter().map(|(_, a, b)| (v2(a.0, a.1), v2(b.0, b.1))).collect()
    }

    /// Lines that show the points and the measure of the running tool, for any view: rays, the
    /// axis, the offset copy, the cuts.
    pub fn guides(&self, ed: &Editor) -> Vec<(V2, V2)> {
        let c = self.cursor;
        match (self.op, self.pts.as_slice()) {
            _ if self.selecting => vec![],
            (Op::Move | Op::Copy, _) => match (self.vector(ed), self.base(ed)) {
                (Some(v), Some(p0)) => vec![(p0, p0 + v)],
                _ => vec![],
            },
            (Op::Rotate, [o]) => vec![(*o, c)],
            (Op::Rotate, [o, r1]) => vec![(*o, *r1), (*o, c)],
            (Op::Scale, [o]) => vec![(*o, c)],
            (Op::Scale, [o, r]) => vec![(*o, *r), (*o, c)],
            (Op::Mirror | Op::MirrorDraw, [a]) => vec![(*a, self.axis_end(*a))],
            (Op::Mirror, []) => self.mirror_axis(ed, c).into_iter().collect(),
            (Op::Array, [o, ..]) => vec![(*o, c)],
            (Op::Split, [a]) if self.slab.is_some() => vec![(*a, c)],
            (Op::Trim | Op::Extend, _) => self.trim_ghost(ed),
            (Op::Offset, _) => {
                let Some(l) = line_at(ed, c, self.r).and_then(|t| ed.model.line_axis(t)) else {
                    return vec![];
                };
                let dist = self.parse(ed).unwrap_or(self.opts.dist);
                let d = if l.left_of((c.x, c.y)) { dist } else { -dist };
                l.offset(d).map_or(vec![], |o| line_pts(&o, None).windows(2).map(|w| (w[0], w[1])).collect())
            }
            (Op::Split, _) => {
                let Some(l) = line_at(ed, c, self.r).and_then(|t| ed.model.line_axis(t)) else {
                    return vec![];
                };
                let (k, full) = (self.opts.parts, l.plan_len());
                let cuts: Vec<f64> = if k >= 2 {
                    (1..k).map(|i| full * i as f64 / k as f64).collect()
                } else {
                    split_point(&l, c, self.parse(ed)).map(|q| l.station(q)).into_iter().collect()
                };
                cuts.into_iter()
                    .map(|s| {
                        // the axis direction at the cut, from a short piece around it
                        let h = full * 1e-3;
                        let q = l.part((s - h).max(0.0), (s + h).min(full)).pts;
                        let (a, b) = (q[0], q[q.len() - 1]);
                        let d = v2(b.0 - a.0, b.1 - a.1);
                        let n = v2(-d.y, d.x) * (0.3 / d.len().max(1e-12));
                        let at = l.point(s);
                        let at = v2(at.0, at.1);
                        (at - n, at + n)
                    })
                    .collect()
            }
            _ => vec![],
        }
    }

    /// The measure at the cursor of a view without the plan's own chips.
    pub fn measure(&self, ed: &Editor) -> Option<String> {
        match self.op {
            _ if self.selecting => None,
            Op::Rotate => self.turn(ed).map(|(_, a)| format!("{:.1}\u{b0}", self.shown_turn(a).to_degrees())),
            Op::Scale => self.factor(ed).map(|(_, k)| format!("\u{d7}{k:.3}")),
            Op::Array => self.array_now(ed).map(|(n, by)| {
                let step = match by {
                    Along::Line(v) if self.opts.to_last => display_len(ed, v.len() / (n - 1) as f64),
                    Along::Line(v) => display_len(ed, v.len()),
                    Along::Turn(_, a) => format!("{:.1}\u{b0}", (a / turn_parts(a, n)).to_degrees()),
                };
                format!("{n} \u{d7} {step}")
            }),
            _ => None,
        }
    }

    /// A turn by the rays is shown the short way round, a typed one as typed.
    fn shown_turn(&self, a: f64) -> f64 {
        use std::f64::consts::{PI, TAU};
        if self.typed_number().is_some() {
            return a;
        }
        let r = a.rem_euclid(TAU);
        if r > PI {
            r - TAU
        } else {
            r
        }
    }

    pub fn hover(&mut self, ed: &Editor, p: V2) {
        self.flip = ed.tool.ortho_flip;
        if self.op == Op::Rotate && self.pts.is_empty() && !self.selecting {
            if let Some(c) = self.center(ed) {
                self.pts.push(c);
            }
        }
        let q = self.resolve(ed, p);
        self.cursor = self.constrained(q);
    }

    /// The edit the tool would commit at the cursor now, for a trial; the key holds the model
    /// head, so any commit or undo asks again. Masses and annotations get no trial.
    pub fn ask(&self, ed: &Editor) -> Option<crate::trial::Ask> {
        use crate::trial::{Ask, Field, Key};
        // no `refused` here: it raises a toast offer, and an empty target list asks nothing
        if self.selecting {
            return None;
        }
        match (self.op, self.pts.as_slice()) {
            (Op::Move | Op::Copy, [_]) => {
                if self
                    .targets
                    .iter()
                    .any(|s| matches!(s, Sel::Mass(_) | Sel::Anno(_)))
                    || self.targets.len() > TRIAL_MAX
                {
                    return None;
                }
                let ts: Vec<Target> = self.targets.iter().filter_map(|&s| target(s)).collect();
                let v = self.vector(ed)?;
                if ts.is_empty() || v.len() < 1e-9 {
                    return None;
                }
                let copy = self.op == Op::Copy || self.opts.copy;
                let apart = self.opts.disjoin;
                let size = ts.len();
                let key = Key::new("move")
                    .h(ed.model.change_head())
                    .h(copy)
                    .h(apart)
                    .h(&self.targets)
                    .p(v)
                    .done();
                let op = if copy {
                    op_fn(move |m| copy_once(m, &ts, &[], v))
                } else if apart {
                    op_fn(move |m| m.move_disjoined(&ts, (v.x, v.y)))
                } else {
                    op_fn(move |m| m.move_elements(&ts, (v.x, v.y)))
                };
                Some(Ask {
                    key,
                    field: Field::Point,
                    op,
                    size,
                    lines: vec![],
                })
            }
            (Op::Offset, _) => {
                let p = self.cursor;
                let dist = self.parse(ed).unwrap_or(self.opts.dist);
                let key = match line_at(ed, p, self.r) {
                    Some(t) => {
                        let left = ed.model.line_axis(t)?.left_of((p.x, p.y));
                        Key::new("offset").h(ed.model.change_head()).h(t).h(left).f(dist).done()
                    }
                    None => {
                        let (id, inside) = slab_at(ed, p, self.r)?;
                        let k = Key::new("offset").h(ed.model.change_head());
                        k.h(("slab", id)).h(inside).f(dist).done()
                    }
                };
                Some(Ask {
                    key,
                    field: Field::Distance,
                    op: self.offset_op(ed, p, dist)?,
                    size: 1,
                    lines: vec![],
                })
            }
            (Op::Trim | Op::Extend | Op::Align | Op::Split, _) => {
                let Second { op, key, lines } = self.second_op(ed, self.cursor)?.ok()?;
                Some(Ask { key, field: Field::Target, op, size: 1, lines })
            }
            _ => None,
        }
    }

    /// Once per frame after `hover`: feeds the trial; seconds to the next due trial, if any.
    pub fn pulse(&mut self, ed: &mut Editor, now: f64, frame: u64) -> Option<f64> {
        let ask = self.ask(ed);
        self.trial
            .pulse(&mut ed.model, ed.level, ask.as_ref(), now, frame);
        self.trial.wait(now).or_else(|| self.trial.rest(now))
    }

    /// A refusal found for exactly the edit about to be committed: the commit is blocked.
    fn blocked(&self, ed: &Editor) -> Option<Out> {
        let ask = self.ask(ed)?;
        let (field, why) = self.trial.blocks(ask.key, ed.model.serial())?;
        Some(Out::Error(crate::trial::refusal_text(field, &why)))
    }

    /// The current preview transform (point to point) from the points and cursor.
    pub fn xf(&self, ed: &Editor) -> Option<Box<dyn Fn(V2) -> V2>> {
        if self.selecting {
            return None;
        }
        let c = self.cursor;
        match (self.op, self.pts.as_slice()) {
            (Op::Move | Op::Copy, _) => {
                let v = self.vector(ed)?;
                Some(Box::new(move |p| p + v))
            }
            (Op::Rotate, _) => {
                let (o, a) = self.turn(ed)?;
                Some(Box::new(move |p| rot(p, o, a)))
            }
            (Op::MirrorDraw | Op::Mirror, [a]) => {
                let (a, b) = (*a, self.axis_end(*a));
                Some(Box::new(move |p| reflect(p, a, b)))
            }
            (Op::Mirror, []) => {
                let (a, b) = self.mirror_axis(ed, c)?;
                Some(Box::new(move |p| reflect(p, a, b)))
            }
            (Op::Scale, _) => {
                let (o, k) = self.factor(ed)?;
                Some(Box::new(move |p| o + (p - o) * k))
            }
            _ => None,
        }
    }

    /// Offsets/angles of array instances in the preview (without the original).
    pub fn array_xfs(&self, ed: &Editor) -> Vec<Box<dyn Fn(V2) -> V2>> {
        let mut v: Vec<Box<dyn Fn(V2) -> V2>> = vec![];
        if self.op != Op::Array || self.selecting {
            return v;
        }
        match self.array_now(ed) {
            Some((n, Along::Line(d))) => {
                let step = if self.opts.to_last {
                    d * (1.0 / (n - 1) as f64)
                } else {
                    d
                };
                for k in 1..n {
                    let s = step * k as f64;
                    v.push(Box::new(move |p| p + s));
                }
            }
            Some((n, Along::Turn(o, total))) => {
                let step = total / turn_parts(total, n);
                for k in 1..n {
                    let a = step * k as f64;
                    v.push(Box::new(move |p| rot(p, o, a)));
                }
            }
            None => {}
        }
        v
    }

    /// Radial array: the angle from ray 1 to the cursor, (0, 2pi].
    fn sweep(&self, c: V2) -> f64 {
        let (o, r1) = (self.pts[0], self.pts[1]);
        let mut a = ang(c - o) - ang(r1 - o);
        while a <= 1e-6 {
            a += std::f64::consts::TAU;
        }
        if (a - std::f64::consts::TAU).abs() < 1e-6 {
            a = std::f64::consts::TAU;
        }
        a
    }

    fn parse(&self, ed: &Editor) -> Option<f64> {
        typed_length(&self.input, ed.tool.units, self.mark).ok()
    }

    /// Typed text that is no length: refused by name, never replaced by another distance.
    fn bad_input(&mut self, ed: &Editor) -> Option<Out> {
        if self.input.is_empty() {
            return None;
        }
        let e = typed_length(&self.input, ed.tool.units, self.mark).err()?;
        let text = std::mem::take(&mut self.input);
        if matches!(e, crate::units::InputError::NonPositive) {
            return Some(Out::Refused(crate::tr(crate::modify_opts::Reject::NotPositive.key(), &[])));
        }
        Some(Out::Refused(bad_length_text(&e, &text, self.mark)))
    }

    /// This tool can edit the element (a mass moves and copies, it never turns).
    fn handled(&self, s: Sel) -> bool {
        let moves_mass = matches!(self.op, Op::Move | Op::Copy);
        // annotations follow the transforms only (see `annot_text::tool_step`)
        let annos = self.op.needs_selection() && matches!(s, Sel::Anno(_));
        target(s).is_some() || (moves_mass && matches!(s, Sel::Mass(_))) || annos
    }

    /// Names of picked categories the tool does not edit; without repeats.
    fn skipped(&self, ed: &Editor) -> String {
        let mut names: Vec<String> = vec![];
        let left: Vec<Sel> = self.targets.iter().copied().filter(|s| !self.handled(*s)).collect();
        crate::elem::panel_rule::offer(&left);
        for &s in &left {
            let n = if matches!(s, Sel::Panel(..)) {
                crate::tr("elem.panel", &[])
            } else {
                crate::tr(&selection::name_key(selection::category(ed, s)), &[])
            };
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names.join(", ")
    }

    /// Nothing in the selection is editable by the tool: a refusal naming the categories.
    fn refused(&self, ed: &Editor) -> Option<Out> {
        if self.op == Op::Move && !self.opts.copy {
            if let Some(why) = crate::clip_tools::lone_selected(ed, &self.targets) {
                return Some(Out::Refused(why));
            }
        }
        let none = !self.targets.is_empty() && !self.targets.iter().any(|s| self.handled(*s));
        (self.op.needs_selection() && none).then(|| {
            if let Some(why) = crate::elem::hosted_refusal(&self.targets) {
                return Out::Refused(why);
            }
            // a mass cannot turn: say why, not the generic refusal
            if self.turns_mass() {
                return Out::Refused(crate::tr("elem.no.mass_turn", &[]));
            }
            let kinds = self.skipped(ed);
            Out::Refused(crate::tr("mt.unsupported", &[("kinds", kinds.as_str())]))
        })
    }

    /// The tool turns or mirrors a selection that holds a mass (its form history has no turn).
    fn turns_mass(&self) -> bool {
        matches!(self.op, Op::Rotate | Op::Mirror | Op::MirrorDraw)
            && self.targets.iter().any(|s| matches!(s, Sel::Mass(_)))
    }

    /// Operation outcome: part of the selection stayed in place, and it says so.
    fn done_status(&self, ed: &Editor) -> String {
        let mut kinds = self.skipped(ed);
        if kinds.is_empty() {
            kinds = self.held_back.clone();
        }
        if self.op.needs_selection() && !kinds.is_empty() {
            let said = crate::tr(
                "mt.partial",
                &[("op", &crate::tr(&format!("cmd.{}", self.op.command()), &[])), ("kinds", kinds.as_str())],
            );
            if self.turns_mass() {
                format!("{said} {}", crate::tr("elem.no.mass_turn", &[]))
            } else {
                said
            }
        } else {
            crate::tr("modify_ops.op.done", &[("op", &crate::tr(&format!("cmd.{}", self.op.command()), &[]))])
        }
    }

    /// A partial result is a warning, a full one is news.
    fn say_done(&self, ed: &mut Editor) {
        let sev = if self.op.needs_selection()
            && !(self.skipped(ed).is_empty() && self.held_back.is_empty())
        {
            Severity::Warning
        } else {
            Severity::Info
        };
        let m = self.done_status(ed);
        ed.say(sev, m);
        ed.say_let_go();
    }

    pub fn click(&mut self, ed: &mut Editor, p: V2) -> Out {
        if self.selecting {
            // the same element a Select click takes, by the same filter
            let note = crate::annot_text::hits(ed, p, self.r).into_iter().map(Sel::Anno).find(|s| ed.pick_filter.allows(ed, *s));
            if let Some(s) = note.or_else(|| crate::pick_rules::target_at(ed, p)) {
                if let Some(i) = self.targets.iter().position(|x| *x == s) {
                    self.targets.remove(i);
                } else {
                    self.targets.push(s);
                }
                ed.selection = self.targets.clone();
            }
            return Out::Nothing;
        }
        if let Some(o) = self.refused(ed) {
            return o;
        }
        let p = self.constrained(p);
        self.cursor = p;
        // a typed value counts with a click as with Enter; the click gives the direction
        if !self.input.is_empty() {
            let last = match self.op {
                Op::Move | Op::Copy | Op::Mirror | Op::MirrorDraw => self.pts.len() == 1,
                // the centre is enough: no reference ray or length is asked for
                Op::Rotate | Op::Scale => !self.pts.is_empty(),
                _ => false,
            };
            if last {
                return self.enter(ed);
            }
            // a typed step or angle waits for its base; a typed count is taken at once
            let waits = self.pts.is_empty() && self.typed_array(ed.tool.units).is_some();
            if self.op == Op::Array && !waits {
                match self.enter(ed) {
                    Out::Nothing => {}
                    o => return o,
                }
            }
        }
        let commits = match self.op {
            Op::Move | Op::Copy => !self.pts.is_empty(),
            Op::Offset => true,
            _ => false,
        };
        if commits {
            if let Some(o) = self.blocked(ed) {
                return o;
            }
        }
        let from = match (self.op, self.pts.as_slice()) {
            (Op::Move | Op::Copy, [p0, ..]) => Some(*p0),
            (Op::Array, [p0, ..]) => Some(*p0),
            // a ray needs a point away from the centre
            (Op::Rotate, [o, ..]) => Some(*o),
            _ => None,
        };
        if from.is_some_and(|q| (p - q).len() < SAME_POINT) {
            return same_point();
        }
        let ts: Vec<Target> = self.targets.iter().filter_map(|&s| target(s)).collect();
        match self.op {
            Op::Move | Op::Copy => {
                let Some(&p0) = self.pts.first() else {
                    self.pts.push(p);
                    return Out::Nothing;
                };
                self.translate(ed, ts, p - p0)
            }
            Op::Rotate => {
                if self.pts.len() < 2 {
                    self.pts.push(p);
                    return Out::Nothing;
                }
                let (o, r1) = (self.pts[0], self.pts[1]);
                self.rotate(ed, ts, o, ang(p - o) - ang(r1 - o))
            }
            Op::Mirror => {
                // a click off any wall or line starts a two-point axis
                if let Some(&a) = self.pts.first() {
                    return self.mirror(ed, ts, a, p);
                }
                let Some((a, b)) = self.mirror_axis(ed, p) else {
                    self.pts.push(p);
                    return Out::Nothing;
                };
                self.mirror(ed, ts, a, b)
            }
            Op::MirrorDraw => {
                let Some(&a) = self.pts.first() else {
                    self.pts.push(p);
                    return Out::Nothing;
                };
                self.mirror(ed, ts, a, p)
            }
            Op::Scale => {
                if self.pts.len() == 1 && (p - self.pts[0]).len() < SCALE_EPS {
                    return Out::Error(crate::tr("scl.zero_ref", &[]));
                }
                if self.pts.len() < 2 {
                    self.pts.push(p);
                    return Out::Nothing;
                }
                let (o, r) = (self.pts[0], self.pts[1]);
                match scale_factor(o, r, p) {
                    Some(k) => self.scale(ed, ts, o, k),
                    None => Out::Error(crate::tr("scl.bad_factor", &[])),
                }
            }
            Op::Array => {
                let need = if self.opts.radial { 2 } else { 1 };
                if self.pts.len() < need {
                    self.pts.push(p);
                    return Out::Nothing;
                }
                match self.array_now(ed) {
                    Some((n, by)) => self.array(ed, ts, n, by),
                    None => Out::Nothing,
                }
            }
            Op::Offset => {
                if let Some(o) = self.bad_input(ed) {
                    return o;
                }
                if let Some(v) = self.parse(ed) {
                    if !crate::modify_opts::dist_ok(v) {
                        self.input.clear();
                        return Out::Refused(crate::tr(
                            crate::modify_opts::Reject::NotPositive.key(),
                            &[],
                        ));
                    }
                    self.opts.dist = v;
                    self.input.clear();
                }
                match self.offset_op(ed, p, self.opts.dist) {
                    Some(f) => self.run(ed, f, true),
                    None => Out::Refused(crate::tr("modify_ops.op.pick_offset", &[])),
                }
            }
            Op::Trim | Op::Extend | Op::Align => self.click_lines(ed, p),
            Op::Split => self.click_split(ed, p),
        }
    }

    fn array(&mut self, ed: &mut Editor, ts: Vec<Target>, n: usize, by: Along) -> Out {
        let elems = !ts.is_empty();
        self.opts.count = n;
        let (f, xfs) = match by {
            Along::Line(d) if d.len() < 1e-9 => return same_point(),
            Along::Turn(_, total) if laps(total, n) => return same_point(),
            Along::Turn(o, total) => (
                op_fn(move |m| m.array_radial(&ts, n, (o.x, o.y), total).map(|_| ())),
                crate::annot_text::radial_xfs(o, total, n),
            ),
            Along::Line(d) => {
                let sp = if self.opts.to_last {
                    Spacing::Fit((d.x, d.y))
                } else {
                    Spacing::Step((d.x, d.y))
                };
                (
                    op_fn(move |m| m.array_linear(&ts, n, sp).map(|_| ())),
                    crate::annot_text::linear_xfs(d, n, self.opts.to_last),
                )
            }
        };
        let annos = crate::annot_text::tool_step(&self.targets, xfs, true);
        self.run_with(ed, f, elems, annos, false)
    }

    fn translate(&mut self, ed: &mut Editor, ts: Vec<Target>, v: V2) -> Out {
        let copy = self.op == Op::Copy || self.opts.copy;
        if v.len() < 1e-9 {
            return same_point();
        }
        if copy && self.laid.has(ed, |u| (*u - v).len() < SAME_POINT) {
            return Out::Refused(already_there());
        }
        let masses: Vec<i64> = self
            .targets
            .iter()
            .filter_map(|s| match s {
                Sel::Mass(id) => Some(*id),
                _ => None,
            })
            .collect();
        if !copy && !masses.is_empty() {
            return self.move_masses(ed, ts, masses, v);
        }
        let mut ts = ts;
        ts.extend(masses.into_iter().map(Target::Mass));
        let elems = !ts.is_empty();
        // a copy takes the annotations with it: whether it stands there is asked of both
        let annos = if copy {
            None
        } else {
            crate::annot_text::tool_step(&self.targets, vec![ddc_model::AnnoXf::Move((v.x, v.y))], false)
        };
        let f = if copy {
            let notes = crate::annot_text::ids(&self.targets);
            op_fn(move |m| copy_once(m, &ts, &notes, v))
        } else if self.opts.disjoin {
            op_fn(move |m| m.move_disjoined(&ts, (v.x, v.y)))
        } else {
            op_fn(move |m| m.move_elements(&ts, (v.x, v.y)))
        };
        // Multiple: the base stays, each point is a new copy from the original
        let multi = copy && self.opts.multiple;
        let out = self.run_with(ed, f, elems, annos, multi);
        if out == Out::Done {
            self.laid.push(ed, v);
        }
        out
    }

    /// No note is selected: the notes are not looked for where a copy goes.
    fn plain(&self) -> bool {
        !self.targets.iter().any(|s| matches!(s, Sel::Anno(_)))
    }

    fn rotate(&mut self, ed: &mut Editor, ts: Vec<Target>, o: V2, a: f64) -> Out {
        let copy = self.opts.copy;
        let turns = a / std::f64::consts::TAU;
        if (turns - turns.round()).abs() < 1e-9 {
            return same_point();
        }
        let elems = !ts.is_empty();
        let xf = ddc_model::AnnoXf::Rotate { o: (o.x, o.y), a };
        let annos = crate::annot_text::tool_step(&self.targets, vec![xf], copy);
        self.run_with(
            ed,
            placed(copy && self.plain(), move |m| m.rotate_elements(&ts, (o.x, o.y), a, copy)),
            elems,
            annos,
            false,
        )
    }

    fn scale(&mut self, ed: &mut Editor, ts: Vec<Target>, o: V2, k: f64) -> Out {
        if !(k.is_finite() && k > 0.0) {
            return Out::Error(crate::tr("scl.bad_factor", &[]));
        }
        let copy = self.opts.copy;
        if (k - 1.0).abs() < 1e-9 {
            return same_point();
        }
        let elems = !ts.is_empty();
        let xf = ddc_model::AnnoXf::Scale { o: (o.x, o.y), k };
        let annos = crate::annot_text::tool_step(&self.targets, vec![xf], copy);
        self.run_with(
            ed,
            placed(copy && self.plain(), move |m| m.scale_elements(&ts, (o.x, o.y), k, copy)),
            elems,
            annos,
            false,
        )
    }

    fn mirror(&mut self, ed: &mut Editor, ts: Vec<Target>, a: V2, b: V2) -> Out {
        if (b - a).len() < 1e-9 {
            return Out::Refused(crate::tr("modify_ops.op.zero_axis", &[]));
        }
        let copy = self.opts.copy;
        let elems = !ts.is_empty();
        let xf = ddc_model::AnnoXf::Mirror {
            a: (a.x, a.y),
            b: (b.x, b.y),
        };
        let annos = crate::annot_text::tool_step(&self.targets, vec![xf], copy);
        self.run_with(
            ed,
            placed(copy && self.plain(), move |m| m.mirror_elements(&ts, (a.x, a.y), (b.x, b.y), copy)),
            elems,
            annos,
            false,
        )
    }

    /// Move with masses: they and the elements are one operation (hosts follow, and a storey that
    /// moves whole is seen as one), with the annotations one editor undo step.
    fn move_masses(&mut self, ed: &mut Editor, ts: Vec<Target>, masses: Vec<i64>, v: V2) -> Out {
        let mut ts = ts;
        let alone = ts.is_empty();
        ts.extend(masses.iter().copied().map(Target::Mass));
        let apart = self.opts.disjoin;
        let elems = op_fn(move |m| {
            if alone {
                m.move_masses(&masses, (v.x, v.y, 0.0))
            } else if apart {
                m.move_disjoined(&ts, (v.x, v.y))
            } else {
                m.move_elements(&ts, (v.x, v.y))
            }
        });
        let xf = ddc_model::AnnoXf::Move((v.x, v.y));
        let annos = crate::annot_text::tool_step(&self.targets, vec![xf], false);
        self.write_both(ed, "undo.mass.move", Some(elems), annos, false)
    }

    /// `run` with selection annotations: elements (if any) and annotations are one undo step.
    fn run_with(
        &mut self,
        ed: &mut Editor,
        f: OpFn,
        elems: bool,
        annos: Option<crate::annot_text::SendStep>,
        stay: bool,
    ) -> Out {
        if annos.is_none() {
            return self.run(ed, f, stay);
        }
        self.write_both(ed, "undo.anno.modify", elems.then_some(f), annos, stay)
    }

    /// Elements and the selected annotations as one record on the undo list.
    fn write_both(
        &mut self,
        ed: &mut Editor,
        label: &'static str,
        elems: Option<OpFn>,
        annos: Option<crate::annot_text::SendStep>,
        stay: bool,
    ) -> Out {
        let op = OpFn(Arc::new(move |m: &mut Model| {
            if let Some(f) = &elems {
                (f.0)(m)?;
            }
            let Some(a) = &annos else { return Ok(()) };
            let done = a(m);
            // the elements written above go back with the notes that failed, cancelled or not
            if done.is_err() && elems.is_some() {
                ddc_geom::cancel::shielded(|| m.undo())?;
            }
            done
        }));
        // an array writes its copies, not its originals
        let made = match self.op {
            Op::Array => self.targets.len() * self.opts.count.saturating_sub(1),
            _ => self.targets.len(),
        };
        if crate::ai::apply_job::take_offload() || crate::ai::apply_job::long(ed, made) {
            let (then, came) = self.after_job(stay);
            ed.apply_ext_behind_card(self.op.title(), label, op, then);
            return self.sent(&came, stay);
        }
        match ed.apply_ext(crate::tools::Rec::new(label, move |m| (op.0)(m).map(|()| 1))) {
            Ok(()) => {
                self.say_done(ed);
                if stay {
                    self.made = true;
                    Out::Done
                } else {
                    Out::Exit
                }
            }
            // a taken place: as on the worker path, the points stay
            Err(e) if crate::clip_tools::is_taken(&e) => Out::Refused(already_there()),
            Err(e) => {
                self.pts.clear();
                self.drop_picked();
                Out::Error(Self::failed(ed, &e))
            }
        }
    }

    /// The end of a write that went to the worker. A tool that does not stay ends only once it
    /// is written; after Cancel or a refusal it stays with its elements, as on the direct path.
    /// `Came` tells of a write that ran inside this click, where the session cannot be reached.
    fn after_job(&self, stay: bool) -> (crate::ai::apply_job::Then, Arc<std::sync::OnceLock<Came>>) {
        let tool = self.clone();
        let came = Arc::new(std::sync::OnceLock::new());
        let tell = came.clone();
        let then: crate::ai::apply_job::Then = Box::new(move |ed, r| {
            // a taken place keeps the points: another one can be given at once
            let taken = matches!(&r, Err(e) if crate::clip_tools::is_taken(e));
            let _ = tell.set(match &r {
                Ok(()) => Came::Written,
                Err(_) if taken => Came::Taken,
                Err(_) => Came::Failed,
            });
            match r {
                Ok(()) => {
                    tool.say_done(ed);
                    if !stay {
                        modify::finish(ed);
                    } else if let Some(t) = modify::tool_mut(ed) {
                        t.made = true;
                    }
                }
                Err(_) if taken => ed.say(Severity::Refusal, already_there()),
                Err(e) => {
                    if let Some(t) = modify::tool_mut(ed) {
                        t.pts.clear();
                        t.drop_picked();
                    }
                    match e {
                        ddc_model::Error::Cancelled => ed.status = Some(crate::tr("job.cancelled", &[])),
                        e => ed.say(Severity::Error, Self::failed(ed, &e)),
                    }
                }
            }
        });
        (then, came)
    }

    /// What the click that sent a write to the worker answers.
    fn sent(&mut self, came: &std::sync::OnceLock<Came>, stay: bool) -> Out {
        match came.get() {
            Some(Came::Taken) => Out::Nothing,
            Some(Came::Failed) => {
                self.pts.clear();
                self.drop_picked();
                Out::Nothing
            }
            Some(Came::Written) if !stay => Out::Exit,
            Some(Came::Written) => {
                self.made = true;
                Out::Done
            }
            // still on its way: `after_job` tells the session once it is made
            _ if stay => Out::Done,
            _ => Out::Nothing,
        }
    }

    /// Applies the operation; `stay` keeps the tool (Multiple), otherwise it exits.
    fn run(&mut self, ed: &mut Editor, f: OpFn, stay: bool) -> Out {
        if self.op.needs_selection() && self.targets.is_empty() {
            return Out::Refused(crate::tr("modify_ops.op.nothing_selected", &[]));
        }
        if let Some(o) = self.refused(ed) {
            return o;
        }
        let (made, title) = match self.op {
            Op::Array => (self.targets.len() * self.opts.count.saturating_sub(1), "x3d.op.array"),
            Op::Copy => (self.targets.len(), "mt.copy"),
            Op::Rotate | Op::Mirror | Op::MirrorDraw | Op::Scale if self.opts.copy => (self.targets.len(), self.op.title()),
            _ => (0, self.op.title()),
        };
        // the last click that waited for its card, or a write known to be long
        if crate::ai::apply_job::take_offload() || crate::ai::apply_job::long(ed, made) {
            let (then, came) = self.after_job(stay);
            crate::ai::apply_job::request_op(ed, title, f, then);
            return self.sent(&came, stay);
        }
        match ed.run_op(f) {
            Ok(()) => {
                self.say_done(ed);
                if stay {
                    self.made = true;
                    Out::Done
                } else {
                    Out::Exit
                }
            }
            // another point can be given at once
            Err(e) if crate::clip_tools::is_taken(&e) => Out::Refused(already_there()),
            // model error: the state does not change, points are reset, the tool stays
            Err(e) => {
                self.pts.clear();
                self.drop_picked();
                Out::Error(Self::failed(ed, &e))
            }
        }
    }

    fn failed(ed: &Editor, e: &ddc_model::Error) -> String {
        use crate::constraints_ui::{left_out, pinned};
        let named = pinned(ed, e).or_else(|| left_out(&ed.model, e));
        let why = named.unwrap_or_else(|| crate::elem::mep::explain(e));
        crate::tr("modify_ops.op.failed", &[("why", &why)])
    }

    /// Enter: end of picking (tool-first), number entry (distance, angle, count), or with nothing
    /// typed the end of a tool that has made something and holds no half-picked line.
    pub fn enter(&mut self, ed: &mut Editor) -> Out {
        if self.selecting {
            if self.targets.is_empty() {
                return Out::Refused(crate::tr("modify_ops.op.nothing_selected", &[]));
            }
            self.selecting = false;
            return Out::Nothing;
        }
        let text = std::mem::take(&mut self.input);
        if text.is_empty() {
            let idle = self.op.needs_selection() || (self.pts.is_empty() && (self.keeps_first() || !self.picked()));
            return if self.made && idle { Out::Exit } else { Out::Nothing };
        }
        if let Some(o) = self.refused(ed) {
            return o;
        }
        let ts: Vec<Target> = self.targets.iter().filter_map(|&s| target(s)).collect();
        match (self.op, self.pts.as_slice()) {
            (Op::Array, _) => match typed_count(&text, self.mark) {
                Some(n) => {
                    self.opts.count = n;
                    Out::Nothing
                }
                None => {
                    self.input = text;
                    if self.typed_array(ed.tool.units).is_none() {
                        return Out::Refused(self.bad_array());
                    }
                    let Some((n, by)) = self.array_now(ed) else {
                        return Out::Refused(crate::tr("x3d.need_base", &[]));
                    };
                    self.input.clear();
                    self.array(ed, ts, n, by)
                }
            },
            (Op::Split, _) if self.opts.parts >= 2 => match typed_count(&text, self.mark) {
                Some(n) if (2..=ddc_model::MAX_DIVIDE).contains(&n) => {
                    self.opts.parts = n;
                    Out::Nothing
                }
                _ => Out::Refused(crate::tr(
                    "create_input.divide.bad_parts",
                    &[("text", &text), ("max", &ddc_model::MAX_DIVIDE.to_string())],
                )),
            },
            // a typed angle needs no reference ray: the centre is enough
            (Op::Rotate, pts) => {
                let Some(o) = pts.first().copied().or_else(|| self.center(ed)) else {
                    self.input = text;
                    return Out::Nothing;
                };
                let Ok(deg) = crate::units::parse_locale_number(text.trim().trim_end_matches('\u{b0}'), self.mark) else {
                    return Out::Refused(crate::tr("modify_ops.op.not_angle", &[("text", &text)]));
                };
                self.rotate(ed, ts, o, deg.to_radians())
            }
            (Op::Scale, pts) => {
                let Some(o) = pts.first().copied().or_else(|| self.center(ed)) else {
                    self.input = text;
                    return Out::Nothing;
                };
                match crate::units::parse_locale_number(text.trim(), self.mark) {
                    Ok(k) if k.is_finite() && k > 0.0 => self.scale(ed, ts, o, k),
                    _ => Out::Error(crate::tr("scl.bad_factor", &[])),
                }
            }
            // the axis runs from its first point at the typed angle
            (Op::Mirror | Op::MirrorDraw, pts) => {
                let first = pts.first().copied();
                self.input = text;
                let Some(a) = first else {
                    return Out::Refused(crate::tr("x3d.need_base", &[]));
                };
                if self.typed_number().is_none() {
                    let text = std::mem::take(&mut self.input);
                    return Out::Refused(crate::tr("modify_ops.op.not_angle", &[("text", &text)]));
                }
                let b = self.axis_end(a);
                self.input.clear();
                self.mirror(ed, ts, a, b)
            }
            // a number needs a base: the one clicked, else the middle of the selection
            (Op::Move | Op::Copy, pts) if pts.len() <= 1 => {
                let Some(p0) = pts.first().copied().or_else(|| self.center(ed)) else {
                    self.input = text;
                    return Out::Nothing;
                };
                match self.typed_vector(&text, p0, ed.tool.units) {
                    Ok(v) => self.translate(ed, ts, v),
                    Err(o) => o,
                }
            }
            (Op::Offset, _) => match typed_length(&text, ed.tool.units, self.mark) {
                Ok(v) if crate::modify_opts::dist_ok(v) => {
                    self.opts.dist = v;
                    Out::Nothing
                }
                Ok(_) | Err(crate::units::InputError::NonPositive) => Out::Refused(crate::tr(
                    crate::modify_opts::Reject::NotPositive.key(),
                    &[],
                )),
                Err(e) => Out::Refused(bad_length_text(&e, &text, self.mark)),
            },
            _ => {
                self.input = text;
                Out::Nothing
            }
        }
    }

    /// Typed array text that is no count and no `count;value`, taken out of the tool with its reason.
    fn bad_array(&mut self) -> String {
        let text = std::mem::take(&mut self.input);
        let units = crate::units::Units::Metric;
        match crate::edit3d::mirror_array::read_typed(&text, self.opts.radial, units, self.mark) {
            Err(e) if text.contains(crate::units::PAIR_SEP) => crate::tr(e.key(), &[]),
            _ => bad_count_text(&text, self.mark),
        }
    }

    /// `distance` along the line from `base` to the cursor, or
    /// `distance<angle` along that angle (degrees, counter-clockwise from the x axis).
    fn typed_vector(&self, text: &str, base: V2, units: crate::units::Units) -> Result<V2, Out> {
        typed_shift(text, self.toward(base), units, self.mark).map_err(Out::Refused)
    }

    /// Does Esc still have something to take back before it leaves the tool? The centre a
    /// rotation starts with is none.
    pub fn esc_takes(&self) -> bool {
        let auto_center = self.op == Op::Rotate && self.pts.len() == 1;
        !self.input.is_empty() || self.picked() || !(self.pts.is_empty() || auto_center)
    }

    /// Esc takes back one thing: the typed text, the picked line, the last point; then it exits.
    pub fn escape(&mut self) -> Out {
        if !self.esc_takes() {
            return Out::Exit;
        }
        if !self.input.is_empty() {
            self.input.clear();
        } else if self.picked() {
            self.drop_picked();
            self.pts.clear();
        } else {
            self.pts.pop();
        }
        Out::Nothing
    }

    /// Space: rotate, the center anew (the next click).
    pub fn space(&mut self) {
        if self.op == Op::Rotate {
            self.pts.clear();
            self.pts.push(self.cursor);
        }
    }

    pub fn char(&mut self, ch: char) {
        // Rotate keeps Space for the centre
        let centre = ch == ' ' && self.op == Op::Rotate;
        if !centre && crate::units::typed_char(&self.input, ch) {
            self.input.push(ch);
        }
    }
}

/// UI labels of the modify tools (taken from the catalog when a command starts).
#[derive(Clone, Debug, Default)]
pub struct Labels(pub HashMap<String, String>);

pub const LABEL_KEYS: &[&str] = &[
    "mt.copy",
    "mt.constrain",
    "mt.disjoin",
    "mt.multiple",
    "mt.count",
    "mt.to_last",
    "mt.radial",
    "mt.dist",
    "mt.done",
    "mt.of",
    "mt.attach_axis",
    "mt.attach_face",
    "iso.isolate",
    "iso.hide",
    "iso.apply",
    "flt.title",
    "flt.only",
    "flt.all",
    "flt.ok",
    "flt.cat.wall",
    "flt.cat.door",
    "flt.cat.window",
    "flt.cat.curtain",
    "flt.cat.floor",
    "flt.cat.room",
    "flt.cat.mass",
    "flt.cat.mep",
    "flt.cat.comp",
    "flt.cat.anno",
    "dt.equal",
    "dt.step",
    "dt.count",
    "dt.margin",
    "dt.stepv",
    "dt.link",
    "dt.release",
    "dt.edit",
    "tg.leader",
    "tg.title",
    "tg.arrange",
    "tg.new",
    "tg.cat.door",
    "tg.cat.window",
    "tg.cat.room",
    "tg.cat.wall",
    "tg.cat.comp",
    "tg.num.start",
    "tg.num.cat",
    "tg.drag",
    "flt.cat.structure",
];

impl Labels {
    pub fn from(cat: &ddc_ui::i18n::Catalog) -> Self {
        Self(
            LABEL_KEYS
                .iter()
                .map(|k| (k.to_string(), cat.t(k)))
                .collect(),
        )
    }
    pub fn t(&self, k: &str) -> String {
        self.0.get(k).cloned().unwrap_or_else(|| k.to_string())
    }
}

/// What the transform `op` can do with `sel`, by the tool's own rules and the family rows.
pub fn gate_for(op: Op, sel: &[Sel]) -> crate::elem::caps::Gate {
    use crate::elem::caps::{gate, xf_op, Gate};
    let Some(xo) = xf_op(op) else {
        return Gate::All;
    };
    let probe = ModTool::new(op, &[]);
    gate(sel, xo, |s| probe.handled(s))
}

/// Keys of a canvas that drives the modify session itself (drafting tab, test harness): the
/// same inputs the plan sends through `Editor::handle`.
fn modify_keys(ui: &mut egui::Ui, ed: &mut Editor) {
    use crate::interact::{Input, Key, Mods};
    let tab = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
    let tap = crate::nav_scheme::take_space_tap(ui.ctx(), "draft");
    let evs = ui.input(|i| i.events.clone());
    if tab {
        ed.input(Input::Key(Key::Tab, Mods::NONE));
    }
    for e in evs {
        match e {
            egui::Event::Text(s) => {
                for c in s.chars() {
                    // Space held is the key of a pan: with nothing typed the tool waits for its tap
                    if c != ' ' || ed.value_text().is_some() {
                        ed.input(Input::Char(c));
                    }
                }
            }
            egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command => {
                let k = match key {
                    egui::Key::Escape => Key::Escape,
                    egui::Key::Enter => Key::Enter,
                    egui::Key::Backspace => Key::Backspace,
                    _ => continue,
                };
                ed.input(Input::Key(k, Mods::NONE));
            }
            _ => {}
        }
    }
    if tap && ed.value_text().is_none() {
        ed.input(Input::Char(' '));
    }
}

/// (model, revision, level, corner, corner, mode, filter).
type FrameKey = (u64, u64, i64, V2, V2, BoxMode, (bool, std::collections::BTreeSet<&'static str>));

/// Plan state of the modify tools.
#[derive(Default)]
pub struct Lane {
    pub dim: Option<DimTool>,
    pub dist: Option<DistTool>,
    pub mt: Option<MatchTool>,
    pub ann: Option<AnnTool>,
    /// Saved measurements on the plan (wall faces), the same records as the 3D tool.
    pub ms: Option<crate::tools::measure::MeasureTool>,
    pub tag_all: Option<TagAllDlg>,
    /// The tag under the cursor (highlight, Delete in the tag tool).
    pub hot_tag: Option<i64>,
    /// Inline edit of a tag head (double click).
    pub tag_edit: Option<TagEdit>,
    pub vis: Vis,
    pub cycle: Cycle,
    /// Selection box: the start (screen, world) and the current point (screen, world).
    pub drag: Option<(Pos2, V2, Pos2, V2)>,
    /// Another picker of the view owns the box drag.
    pub no_box: bool,
    /// What the frame being dragged would take, kept while neither the frame nor the model moves.
    held: Option<(FrameKey, Vec<Sel>)>,
    /// Elements tested against a frame.
    tested: usize,
    /// The level the last input was on.
    level: Option<i64>,
    /// The plan rectangle in the last frame.
    pub rect: Option<egui::Rect>,
    pub filter_open: bool,
    pub filter_keep: HashSet<&'static str>,
    /// `filter_keep` was filled for the current opening of the filter dialog.
    pub filter_init: bool,
    pub labels: Labels,
    /// Points of the drafting-view dimension/distribute tool.
    free: drafting::FState,
    /// Pick radius of the last frame, m (0 before the first one).
    r: f64,
}

impl Lane {
    /// A tool the lane itself still drives (dimensions, distribute, match type, tags).
    pub fn active(&self) -> bool {
        self.dim.is_some() || self.dist.is_some() || self.mt.is_some() || self.ann.is_some() || self.ms.is_some()
    }

    /// `active`, or the modify session (`interact::sessions::modify`) runs.
    pub fn busy(&self, ed: &Editor) -> bool {
        self.active() || modify::running(ed)
    }

    /// What the frame from `a` to `b` would take on release.
    fn frame_preview(&mut self, ed: &Editor, a: V2, b: V2, mode: BoxMode) -> &[Sel] {
        let filter = (ed.pick_filter.skip_pinned, ed.pick_filter.off.clone());
        let key: FrameKey = (ed.model.serial(), ed.revision, ed.level, a, b, mode, filter);
        if self.held.as_ref().is_none_or(|h| h.0 != key) {
            let tested = std::cell::Cell::new(0);
            let mut v = selection::in_box(ed, a, b, mode, |s| {
                tested.set(tested.get() + 1);
                self.vis.visible(ed, s)
            });
            v.retain(|&s| ed.pick_filter.allows(ed, s));
            self.tested += tested.get();
            self.held = Some((key, v));
        }
        self.held.as_ref().map_or(&[][..], |h| h.1.as_slice())
    }

    /// What a click reaches: previews and Enter find the same as a click there.
    fn reach(&self) -> f64 {
        if self.r > 0.0 { self.r } else { 0.25 }
    }

    pub(crate) fn clear_tools(&mut self, ed: &mut Editor) {
        // the mode change also ends the modify session
        ed.set_mode(crate::wall_tool::Mode::Select);
        self.drop_tools();
    }

    /// The lane's own tools end; what the editor runs stays.
    pub(crate) fn drop_tools(&mut self) {
        self.dim = None;
        self.dist = None;
        self.mt = None;
        self.ann = None;
        self.ms = None;
        self.free = Default::default();
    }

    /// Another level came into view: what was picked on the last one is let go, the tool stays.
    fn on_level(&mut self, level: i64) {
        if self.level.replace(level).is_none_or(|l| l == level) {
            return;
        }
        self.drag = None;
        self.hot_tag = None;
        if let Some(d) = &mut self.dim {
            d.drop_picks();
        }
        if let Some(m) = &mut self.ms {
            m.picks.clear();
            m.selected = None;
        }
        if let Some(d) = &mut self.dist {
            (d.src, d.rule) = (None, None);
            d.input.clear();
        }
        if let Some(a) = &mut self.ann {
            a.drag = None;
        }
    }

    /// Modify tools run as the editor's session: one route for the plan, 3D and scripts.
    pub fn start(&mut self, op: Op, ed: &mut Editor) {
        self.clear_tools(ed);
        modify::start(ed, op);
    }

    pub fn start_dim(&mut self, mode: DimMode, ed: &mut Editor) {
        self.clear_tools(ed);
        self.dim = Some(DimTool::new(mode));
    }

    pub fn start_dist(&mut self, ed: &mut Editor) {
        self.clear_tools(ed);
        self.dist = Some(DistTool::new(ed));
    }

    pub fn start_match(&mut self, ed: &mut Editor) {
        self.clear_tools(ed);
        self.mt = Some(MatchTool::new(ed));
    }

    pub fn start_ann(&mut self, mode: AnnMode, ed: &mut Editor) {
        self.clear_tools(ed);
        self.ann = Some(AnnTool::new(mode));
    }

    pub fn start_measure(&mut self, mode: crate::edit3d::measure_saved::Mode, ed: &mut Editor) {
        self.clear_tools(ed);
        self.ms = Some(crate::tools::measure::MeasureTool::new(mode));
    }

    fn ms_out(&mut self, ed: &mut Editor, o: crate::tools::measure::MeasureOut) {
        use crate::tools::measure::MeasureOut as O;
        match o {
            O::Exit => self.ms = None,
            O::Refused(m) => ed.say(Severity::Refusal, m),
            O::Error(m) => ed.say(Severity::Error, m),
            O::Done | O::Nothing => {}
        }
    }

    /// The step hint for the status bar.
    pub fn hint(&self, ed: &Editor) -> Option<(String, String)> {
        if let Some(t) = modify::tool(ed) {
            return Some((t.op.key().into(), t.step().into()));
        }
        if let Some(d) = &self.dist {
            return Some(("distribute".into(), d.step_key().into()));
        }
        if let Some(m) = &self.mt {
            return Some(("match_type".into(), m.step_key().into()));
        }
        if let Some(a) = &self.ann {
            return Some((a.hint_tool().into(), "first".into()));
        }
        if let Some(m) = &self.ms {
            let step = if m.picks.anchors.is_empty() { "first" } else { "second" };
            return Some((m.hint_tool().into(), step.into()));
        }
        self.dim
            .as_ref()
            .map(|d| (d.hint_tool().into(), d.step().into()))
    }

    fn dist_out(&mut self, ed: &mut Editor, o: DistOut) {
        match o {
            DistOut::Exit => self.dist = None,
            DistOut::Error(m) => ed.say(Severity::Refusal, m),
            DistOut::Done(m) => {
                ed.status = Some(m);
                self.dist = None;
            }
            DistOut::Nothing => {}
        }
    }

    fn mt_out(&mut self, ed: &mut Editor, o: MatchOut) {
        match o {
            MatchOut::Exit => self.mt = None,
            MatchOut::Error(m) => ed.say(Severity::Refusal, m),
            MatchOut::Done(m) => ed.say(Severity::Info, m),
            MatchOut::Nothing => {}
        }
    }

    /// Double click edits a tag in Select mode or with the tag tool; other tools keep the click.
    fn tag_edit_allowed(&self, ed: &Editor) -> bool {
        if modify::running(ed) || self.dim.is_some() || self.dist.is_some() {
            return false;
        }
        match &self.ann {
            Some(a) => a.mode == AnnMode::Tag,
            None => !ed.tool_armed() && !ed.opening_mode,
        }
    }

    /// Opens the inline edit on the tag under the cursor; a read-only or locked tag says why.
    pub fn begin_tag_edit(&mut self, ed: &mut Editor) -> bool {
        let Some(id) = self.hot_tag else {
            return false;
        };
        match TagEdit::begin(ed, id) {
            Ok(e) => self.tag_edit = Some(e),
            Err(why) => ed.say(Severity::Refusal, why),
        }
        true
    }

    /// Opens the inline edit on the plan label of an untagged room under `at`.
    pub fn begin_room_label_edit(
        &mut self,
        ctx: &egui::Context,
        ed: &mut Editor,
        at: Option<Pos2>,
        to_w: &dyn Fn(Pos2) -> V2,
    ) -> bool {
        let Some((room, c)) = at.and_then(|p| crate::plan_view::room_label_at(ctx, p)) else {
            return false;
        };
        match TagEdit::for_room(ed, room, to_w(c)) {
            Ok(e) => self.tag_edit = Some(e),
            Err(why) => ed.say(Severity::Refusal, why),
        }
        true
    }

    /// Enter (`accept`) writes the edit as one operation, Esc drops it.
    pub fn finish_tag_edit(&mut self, ed: &mut Editor, accept: bool) {
        let Some(e) = self.tag_edit.take() else {
            return;
        };
        if accept {
            let o = e.commit(ed);
            self.ann_out(ed, o);
        }
    }

    /// The field over the tag head: host value, duplicate warning, Enter / Esc.
    fn tag_edit_ui(&mut self, ui: &mut egui::Ui, ed: &mut Editor, to_s: &dyn Fn(V2) -> Pos2) {
        let Some(e) = &mut self.tag_edit else {
            return;
        };
        let (mut enter, mut esc) = (false, false);
        let warn = e.warning(ed);
        let at = to_s(e.head);
        egui::Area::new(egui::Id::new("tg1_edit"))
            .order(ddc_ui::z::Z::Canvas.order())
            .fixed_pos(at - egui::vec2(48.0, 14.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let first = ui.add(
                        egui::TextEdit::singleline(&mut e.mark)
                            .desired_width(96.0)
                            .hint_text(crate::tr("tags.hint_mark", &[])),
                    );
                    if e.fresh {
                        first.request_focus();
                        e.fresh = false;
                    }
                    let mut lost = first.lost_focus();
                    let mut has = first.has_focus();
                    if e.is_room() {
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut e.name)
                                .desired_width(160.0)
                                .hint_text(crate::tr("tags.hint_name", &[])),
                        );
                        lost = lost || r.lost_focus();
                        has = has || r.has_focus();
                    }
                    if let Some(w) = &warn {
                        ui.label(egui::RichText::new(w).small());
                    }
                    let (k_enter, k_esc) = ui.input(|i| {
                        (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape))
                    });
                    // Enter and a click elsewhere (blur) both commit; Tab between fields does not
                    enter = (k_enter || !k_esc) && lost && !has;
                    esc = k_esc;
                });
            });
        if esc {
            self.finish_tag_edit(ed, false);
        } else if enter {
            self.finish_tag_edit(ed, true);
        }
    }

    fn ann_out(&mut self, ed: &mut Editor, o: AnnOut) {
        match o {
            AnnOut::Exit => self.ann = None,
            AnnOut::Error(m) => ed.say(Severity::Refusal, m),
            AnnOut::Done(m) => ed.say(Severity::Info, m),
            AnnOut::Nothing => {}
        }
    }

    fn dim_out(&mut self, ed: &mut Editor, o: DimOut) {
        match o {
            DimOut::Exit => self.dim = None,
            DimOut::Error(m) => ed.say(Severity::Refusal, m),
            DimOut::Done(n) => ed.say(Severity::Info, crate::tr("modify_ops.dims.done", &[("n", &n.to_string())])),
            DimOut::Nothing => {}
        }
    }

    /// Plan input by lane B; true means the event was consumed (not passed to the plan).
    pub fn input(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        ed: &mut Editor,
        to_w: &dyn Fn(Pos2) -> V2,
        r: f64,
    ) -> bool {
        let hover = resp.hover_pos();
        self.rect = Some(resp.rect);
        self.on_level(ed.level);
        self.r = r;
        if modify::tool(ed).is_some_and(|t| t.free) {
            // started in a drafting view: its targets are not on this plan
            modify::stop(ed);
        }
        // the modify session gets the pointer and keys through the editor; here only the
        // per-frame trial pulse, which needs the frame clock
        let (now, frame) = (ui.input(|i| i.time), ui.ctx().cumulative_pass_nr());
        if let Some(Some(w)) = modify::with(ed, |t, ed| t.pulse(ed, now, frame)) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(w));
        }
        if let (Some(d), Some(h)) = (&mut self.dim, hover) {
            d.cursor = to_w(h);
            d.r = r;
        }
        if let (Some(d), Some(h)) = (&mut self.dist, hover) {
            d.cursor = to_w(h);
        }
        if let (Some(m), Some(h)) = (&mut self.mt, hover) {
            m.hover(ed, to_w(h), r);
        }
        if let (Some(a), Some(h)) = (&mut self.ann, hover) {
            a.cursor = to_w(h);
        }
        if let (Some(m), Some(h)) = (&mut self.ms, hover) {
            m.hover(ed, to_w(h));
        }
        // a tag under the cursor: highlight; in the tag tool, dragging the head
        self.hot_tag = hover
            .and_then(|h| tags::tag_at(ed, to_w(h), r))
            .map(|t| t.id);
        if resp.double_clicked()
            && self.tag_edit_allowed(ed)
            && (self.begin_tag_edit(ed) || self.begin_room_label_edit(ui.ctx(), ed, hover, to_w))
        {
            return true;
        }
        if let Some(a) = &mut self.ann {
            if a.mode == AnnMode::Tag {
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(p) = resp.interact_pointer_pos() {
                        if let Some(t) = tags::tag_at(ed, to_w(p), r) {
                            a.drag = Some((t.id, t.spec.offset, to_w(p)));
                        }
                    }
                }
                if resp.drag_stopped_by(egui::PointerButton::Primary) && a.drag.is_some() {
                    let at = hover
                        .or(resp.interact_pointer_pos())
                        .map(to_w)
                        .unwrap_or(a.cursor);
                    let o = a.drop_drag(ed, at);
                    self.ann_out(ed, o);
                    return true;
                }
            }
        }
        if self.active() {
            if resp.clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let p = to_w(p);
                    if let Some(d) = &mut self.dim {
                        let o = d.click(ed, p, r);
                        self.dim_out(ed, o);
                    } else if let Some(d) = &mut self.dist {
                        let o = d.click(ed, p, r);
                        self.dist_out(ed, o);
                    } else if let Some(m) = &mut self.mt {
                        let o = m.click(ed, p, r);
                        self.mt_out(ed, o);
                    } else if let Some(a) = &mut self.ann {
                        let o = match a.click(ed, p, r) {
                            // nothing to tag there: say what the tool takes
                            AnnOut::Nothing => AnnOut::Error(crate::tr(&format!("hint.{}.first", a.hint_tool()), &[])),
                            o => o,
                        };
                        self.ann_out(ed, o);
                    } else if let Some(m) = &mut self.ms {
                        // a click on a value picks that measurement and copies it
                        if m.may_select(ed, p) && m.select_at(ed, p, r).is_some() {
                            ed.selection.clear();
                            let value = m.selected_text(ed).unwrap_or_default();
                            crate::tools::measure::copy(ui.ctx(), ed, &value);
                        } else {
                            let o = m.click(ed, p, r);
                            self.ms_out(ed, o);
                        }
                    }
                }
            }
            if self.mt.as_ref().is_some_and(|m| m.src.is_some()) {
                self.mt_window(resp, ed, to_w, r);
            }
            if crate::ui_kit::canvas_owns_keys(ui.ctx()) && !crate::shell::pane_focus::keys_taken(ui.ctx()) {
                self.keys(ui, ed);
            }
            return true;
        }
        // picking: a box from empty space, Tab cycles candidates under the cursor
        if ed.tool_armed() || ed.opening_mode || modify::running(ed) {
            return false;
        }
        // what is selected already stays in hand even when the filter has since left its category out
        let vis = |s| self.vis.visible(ed, s) && (ed.selection.contains(&s) || ed.pick_filter.allows(ed, s));
        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(p) = crate::plan_view::drag_origin(resp) {
                let w = to_w(p);
                if !self.no_box
                    && selection::box_start(ed, w, r, vis)
                    && !crate::annot_text::grabs(ed, w, r)
                {
                    self.drag = Some((p, w, p, w));
                }
            }
        }
        if let Some(d) = &mut self.drag {
            if let Some(h) = hover.or(resp.interact_pointer_pos()) {
                (d.2, d.3) = (h, to_w(h));
            }
            if resp.drag_stopped_by(egui::PointerButton::Primary) {
                let (s0, w0, s1, w1) = *d;
                self.drag = None;
                let mode = BoxMode::from_drag(s0.x, s1.x);
                let found = boxed(&self.vis, ed, w0, w1, mode);
                let m = ui.input(|i| i.modifiers);
                ed.selection = selection::combine(&ed.selection, &found, m.command, m.shift);
            }
            return true;
        }
        // Tab in Select belongs to the plan_view cycle (plan_cycle.rs); the old `cycle` only serves tests
        if let (Some(h), Some(a)) = (hover, self.cycle.at) {
            if (to_w(h) - a).len() > r {
                self.cycle = Cycle::default();
            }
        }
        false
    }

    /// Input of the drafting tab for the edit tool (move, rotate, copy, mirror, array) on that
    /// view's items; true: the tool took the event. Plan-only tools stay out of the tab.
    pub fn drafting_input(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        ed: &mut Editor,
        to_w: &dyn Fn(Pos2) -> V2,
    ) -> bool {
        if let Some(used) = self.drafting_free(ui, resp, ed, to_w) {
            return used;
        }
        let Some(t) = modify::tool(ed) else {
            return false;
        };
        if !t.selecting && !t.targets.iter().all(|s| crate::annot_text::in_tool_view(ed, *s)) {
            // started on the plan: its targets are hidden behind this tab, never edited unseen
            modify::stop(ed);
            return false;
        }
        let targets = crate::annot_text::plan_targets(ed);
        let Some(t) = modify::tool_mut(ed) else {
            return false;
        };
        t.free = true;
        if t.selecting {
            // pick on the canvas; the tool goes on as soon as an item of the view is picked
            t.targets = targets;
            if t.targets.is_empty() {
                return false;
            }
            t.selecting = false;
        }
        // drafting coordinates are not plan points: the tab drives the tool directly
        let hover = resp.hover_pos().map(to_w);
        let click = resp.clicked().then(|| resp.interact_pointer_pos()).flatten().map(to_w);
        let o = modify::with(ed, |t, ed| {
            if let Some(h) = hover {
                t.hover(ed, h);
            }
            click.map(|p| t.click_snapped(ed, p))
        });
        if let Some(Some(o)) = o {
            modify::out(ed, o);
        }
        if crate::ui_kit::canvas_owns_keys(ui.ctx()) && !crate::shell::pane_focus::keys_taken(ui.ctx()) {
            modify_keys(ui, ed);
        }
        true
    }

    /// Match type: a drag from empty space is a window, released it applies to every hit.
    fn mt_window(
        &mut self,
        resp: &egui::Response,
        ed: &mut Editor,
        to_w: &dyn Fn(Pos2) -> V2,
        r: f64,
    ) {
        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let (Some(p), Some(m)) = (resp.interact_pointer_pos(), &self.mt) {
                if m.target_at(ed, to_w(p), r).is_none() {
                    self.drag = Some((p, to_w(p), p, to_w(p)));
                }
            }
        }
        if let Some(d) = &mut self.drag {
            if let Some(h) = resp.hover_pos().or(resp.interact_pointer_pos()) {
                (d.2, d.3) = (h, to_w(h));
            }
            if resp.drag_stopped_by(egui::PointerButton::Primary) {
                let (s0, w0, s1, w1) = *d;
                self.drag = None;
                let mode = BoxMode::from_drag(s0.x, s1.x);
                let hits = boxed(&self.vis, ed, w0, w1, mode);
                if let Some(m) = &mut self.mt {
                    let o = m.apply(ed, &hits);
                    self.mt_out(ed, o);
                }
            }
        }
    }

    pub(crate) fn keys(&mut self, ui: &mut egui::Ui, ed: &mut Editor) {
        if modify::running(ed) {
            modify_keys(ui, ed);
            return;
        }
        let tab = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
        let space = self.dist.is_some() && crate::nav_scheme::take_space_tap(ui.ctx(), "bar");
        if let (true, Some(d)) = (space, &mut self.dist) {
            d.space();
        }
        let evs = ui.input(|i| i.events.clone());
        let reach = self.reach();
        if tab {
            if let Some(m) = &mut self.ms {
                m.tab();
            }
            if let Some(d) = &mut self.dim {
                d.tab();
            }
        }
        for e in evs {
            match e {
                egui::Event::Copy => {
                    if let Some(text) = self.ms.as_ref().and_then(|m| m.selected_text(ed)) {
                        crate::tools::measure::copy(ui.ctx(), ed, &text);
                    }
                }
                egui::Event::Text(s) => {
                    if let Some(d) = &mut self.dist {
                        d.input
                            .extend(s.chars().filter(|c| c.is_ascii_digit()).take(4));
                        d.input.truncate(4);
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.command => match key {
                    egui::Key::Escape => {
                        if let Some(d) = &mut self.dim {
                            let o = d.escape();
                            self.dim_out(ed, o);
                        } else if let Some(d) = &mut self.dist {
                            let o = d.escape();
                            self.dist_out(ed, o);
                        } else if let Some(m) = &mut self.mt {
                            let o = m.escape();
                            self.mt_out(ed, o);
                        } else if let Some(a) = &mut self.ann {
                            let o = a.escape();
                            self.ann_out(ed, o);
                        } else if let Some(m) = &mut self.ms {
                            let o = m.escape();
                            self.ms_out(ed, o);
                        }
                    }
                    egui::Key::Enter => {
                        if let Some(d) = &mut self.dist {
                            let o = d.enter(ed);
                            self.dist_out(ed, o);
                        } else if let Some(m) = &mut self.ms {
                            m.open_edit(ed, reach);
                        }
                    }
                    egui::Key::Delete if self.ms.as_ref().is_some_and(|m| m.selected.is_some()) =>
                    {
                        if let Some(m) = &mut self.ms {
                            m.delete_selected(ed);
                        }
                    }
                    egui::Key::Backspace => {
                        if let Some(d) = &mut self.dist {
                            d.input.pop();
                        } else if let Some(d) = &mut self.dim {
                            // unlike Esc it never ends the tool
                            let _ = d.escape();
                        } else if let Some(m) = &mut self.ms {
                            m.back(ed);
                        }
                    }
                    egui::Key::Delete => {
                        if let (Some(a), Some(id)) = (&mut self.ann, self.hot_tag) {
                            let o = a.delete(ed, id);
                            self.ann_out(ed, o);
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// Drawing over the plan: the tool preview, box, "2 of 3", the isolation frame.
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        p: &egui::Painter,
        ed: &mut Editor,
        to_s: &dyn Fn(V2) -> Pos2,
        rect: egui::Rect,
        t: &Tokens,
    ) {
        let ov = t.ov();
        let (preview, temp) = (ov.preview, ov.snap);
        let font = egui::FontId::proportional(ddc_ui::theme::type_size::LABEL);
        // selection box
        if let Some((s0, w0, s1, w1)) = self.drag {
            let r = egui::Rect::from_two_pos(s0, s1);
            let mode = BoxMode::from_drag(s0.x, s1.x);
            // live preview: what will enter the selection on release
            let hit = self.frame_preview(ed, w0, w1, mode);
            draw_ghost(p, ed, hit, &|q| q, to_s, ov.hover);
            crate::overlay::rubber_band(p, r, matches!(mode, BoxMode::Crossing), ov);
        } else {
            self.held = None;
        }
        // Tab cycle: "2 of 3" at the cursor
        if let (Some((i, n)), Some(at)) = (self.cycle.label(), self.cycle.at) {
            let s = format!("{i} {} {n}", self.labels.t("mt.of"));
            chip(p, to_s(at) + egui::vec2(16.0, -40.0), &s, t, font.clone());
        }
        if let Some(tool) = modify::tool(ed) {
            draw_tool(p, ed, tool, to_s, preview, temp, t);
            let frame = ui.ctx().cumulative_pass_nr();
            if let Some(g) = tool.trial.ghost(ed.model.serial(), frame) {
                crate::trial::paint(p, g, to_s, ov.ghost());
            }
            if let (true, Some(sn)) = (tool.takes_points(), tool.snap()) {
                let from = tool.pts.last().copied();
                let (all, i) = (&tool.snaps, tool.snap_idx);
                crate::plan_view::snap_marker(p, to_s, sn, all, i, from, ov);
            }
        }
        if let Some(d) = &self.dim {
            draw_dim(p, ed, d, to_s, preview, t);
        }
        draw_dims(p, ed, to_s, t);
        tags::draw_tags(p, ed, to_s, t, self.hot_tag);
        self.tag_edit_ui(ui, ed, to_s);
        if let Some(d) = &self.dist {
            draw_dist(p, ed, d, to_s, preview, t);
        }
        if let Some(m) = &self.mt {
            match_type::draw(p, ed, m, to_s, t);
        }
        if let Some(a) = &self.ann {
            tags::draw_ann(p, ed, a, to_s, self.reach(), preview, t);
        }
        if let Some(m) = &self.ms {
            crate::tools::measure::draw_tool(p, ed, m, to_s, self.reach(), t);
        }
        if let Some(mode) = self.ms.as_ref().map(|m| m.mode) {
            use crate::edit3d::measure_saved::Mode;
            use crate::tools::measure as tm;
            let plan = ddc_model::ViewKey::Plan(ed.level);
            let any = !tm::shown(ed, &[plan]).is_empty();
            let at = rect.left_top() + egui::vec2(12.0, 40.0);
            let modes = [Mode::Distance, Mode::Clear, Mode::Angle, Mode::Area];
            match tm::strip(ui.ctx(), "plan", at, mode, &modes, false, any) {
                Some(tm::StripAct::Mode(m)) => self.ms = Some(tm::MeasureTool::new(m)),
                Some(tm::StripAct::DeleteAll) => {
                    let ids = tm::shown(ed, &[plan]).iter().map(|i| i.id).collect();
                    tm::delete(ed, ids);
                }
                Some(tm::StripAct::Keep) | None => {}
            }
            tm::list(ui.ctx(), ed, "plan", &[plan]);
        }
        if let Some(o) = self.ms.as_mut().map(|m| m.edit_ui(ui, ed, to_s)) {
            self.ms_out(ed, o);
        }
        // banner: view frame and the temporary isolate/hide badge
        if self.vis.temp_on() {
            p.rect_stroke(
                rect.shrink(1.5),
                0.0,
                Stroke::new(3.0, temp),
                egui::StrokeKind::Inside,
            );
            let th = ddc_ui::theme::of(ui.ctx());
            let isolate = matches!(self.vis.temp, crate::isolate::Temp::Isolate(_));
            let b = crate::modify_opts::banner(isolate, crate::ui_is_ru());
            let at = rect.left_bottom()
                + egui::vec2(ddc_ui::theme::space::MD, -ddc_ui::theme::space::MD);
            let mut act = (false, false);
            egui::Area::new(egui::Id::new("ddc.b.iso"))
                .pivot(egui::Align2::LEFT_BOTTOM)
                .fixed_pos(at)
                .order(ddc_ui::z::Z::Canvas.order())
                .show(ui.ctx(), |ui| {
                    crate::modify_opts::bar_frame(&th).show(ui, |ui| {
                        act = crate::modify_opts::banner_row(ui, &th, &b);
                    });
                });
            if act.0 {
                let view = ddc_model::ViewKey::Plan(ed.level);
                self.vis.keep_in_view(ed, view);
            }
            if act.1 {
                crate::modify_opts::exit_banner(&mut self.vis);
            }
        }
        self.options(ui, ed, rect, t);
        self.filter_window(ui, ed, crate::ui_is_ru());
    }

    /// One frame of the open selection filter in the given language, for the layout contract.
    #[cfg(test)]
    pub(crate) fn layout_filter(&mut self, ctx: &egui::Context, ed: &mut Editor, ru: bool) {
        self.filter_open = true;
        egui::CentralPanel::default().show(ctx, |ui| self.filter_window(ui, ed, ru));
    }

    /// The options panel of the active tool (top of the plan).
    fn options(&mut self, ui: &mut egui::Ui, ed: &mut Editor, rect: egui::Rect, t: &Tokens) {
        let lb = self.labels.clone();
        if self.dist.is_some() || self.ann.is_some() {
            self.ann_options(ui, ed, rect, t, &lb);
            return;
        }
        let th_arc = ddc_ui::theme::of(ui.ctx());
        let th: &ddc_ui::Theme = &th_arc;
        let ru = crate::ui_is_ru();
        use ddc_ui::widgets;
        if !modify::running(ed) {
            // face/axis snapping belongs to the linear dimension only
            if let Some(d) = self.dim.as_mut().filter(|d| d.mode == DimMode::Linear) {
                use dims::Attach;
                let at = rect.left_top() + egui::vec2(ddc_ui::theme::space::SM, ddc_ui::theme::space::SM);
                egui::Area::new(egui::Id::new("ddc.b.opts"))
                    .fixed_pos(at)
                    .show(ui.ctx(), |ui| {
                        crate::modify_opts::bar_room(ui, rect);
                        crate::modify_opts::bar_frame(th).show(ui, |ui| {
                            crate::modify_opts::row_style(ui, th);
                            let face = lb.t("mt.attach_face");
                            let axis = lb.t("mt.attach_axis");
                            let sel = usize::from(d.attach == Attach::Axis);
                            if let Some(i) = widgets::segmented(ui, th, &[face.as_str(), axis.as_str()], sel) {
                                (d.attach, d.far) = (if i == 0 { Attach::Face } else { Attach::Axis }, false);
                            }
                        });
                    });
            }
            return;
        }
        modify::with(ed, |tool, ed| Self::tool_bar(ui, ed, tool, rect, th, &lb, ru));
    }

    /// Option bar of the running modify tool (top of the plan).
    fn tool_bar(
        ui: &mut egui::Ui,
        ed: &mut Editor,
        tool: &mut ModTool,
        rect: egui::Rect,
        th: &ddc_ui::Theme,
        lb: &Labels,
        ru: bool,
    ) {
        use ddc_ui::widgets;
        // a tool with no option, no typed value and no note draws no bar (it was an empty frame)
        let serial = ed.model.serial();
        let has_content = !crate::modify_opts::opts_of(tool.op).is_empty()
            || !tool.input.is_empty()
            || tool.selecting
            || tool.op == Op::Offset
            || tool.trial.refusal(serial).is_some()
            || tool.trial.off_hint().is_some();
        if !has_content {
            return;
        }
        let at = rect.left_top() + egui::vec2(ddc_ui::theme::space::SM, ddc_ui::theme::space::SM);
        egui::Area::new(egui::Id::new("ddc.b.opts"))
            .fixed_pos(at)
            .show(ui.ctx(), |ui| {
                crate::modify_opts::bar_room(ui, rect);
                crate::modify_opts::bar_frame(th).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        use crate::modify_opts::{self as mo, OptKind};
                        mo::row_style(ui, th);
                        let o = &mut tool.opts;
                        for k in mo::opts_of(tool.op) {
                            let label = lb.t(k.label_key());
                            match k {
                                OptKind::Copy => {
                                    widgets::checkbox(ui, th, &mut o.copy, &label);
                                }
                                OptKind::Constrain => {
                                    widgets::checkbox(ui, th, &mut o.constrain, &label);
                                }
                                OptKind::Disjoin => {
                                    widgets::checkbox(ui, th, &mut o.disjoin, &label);
                                }
                                OptKind::Multiple => {
                                    widgets::checkbox(ui, th, &mut o.multiple, &label);
                                }
                                OptKind::Radial => {
                                    widgets::checkbox(ui, th, &mut o.radial, &label);
                                }
                                OptKind::ToLast => {
                                    widgets::checkbox(ui, th, &mut o.to_last, &label);
                                }
                                OptKind::Count => {
                                    mo::count_field(ui, th, ru, &mut o.count);
                                }
                                OptKind::Dist => {
                                    mo::dist_field(ui, th, ru, ed.tool.units, &mut o.dist);
                                }
                            }
                        }
                        if !tool.input.is_empty() {
                            widgets::vdivider(ui, th, th.d().control);
                            mo::typed_chip(ui, th, &tool.input);
                        }
                        if tool.selecting {
                            widgets::vdivider(ui, th, th.d().control);
                            if mo::done_button(ui, th, ru, &lb.t("mt.done")) {
                                let o = tool.enter(ed);
                                match o {
                                    Out::Refused(m) => ed.say(Severity::Refusal, m),
                                    Out::Error(m) => ed.say(Severity::Error, m),
                                    _ => {}
                                }
                            }
                        }
                    });
                    let cap = th.font(ddc_ui::theme::Role::Caption);
                    ui.set_max_width(ui.available_width().min(crate::modify_opts::NOTE_W));
                    if let Some((f, why)) = tool.trial.refusal(ed.model.serial()) {
                        let line = crate::trial::refusal_text(f, why);
                        widgets::wrapped_label(ui, &line, cap.clone(), th.sem().error, 4);
                    }
                    if let Some(h) = tool.trial.off_hint() {
                        widgets::wrapped_label(ui, &h, cap, th.sem().text_secondary, 4);
                    }
                    if tool.op == Op::Offset {
                        crate::modify_opts::reject_line(ui, th, ru);
                    }
                });
            });
    }

    /// Selection filter: categories with counts, checkboxes, "Only this"/"All".
    fn filter_window(&mut self, ui: &mut egui::Ui, ed: &mut Editor, ru: bool) {
        if !self.filter_open {
            return;
        }
        let counts = selection::counts(ed, &ed.selection);
        // filled once per opening: unticking the last category must not refill the set
        if !self.filter_init {
            self.filter_keep = counts.iter().map(|c| c.0).collect();
            self.filter_init = true;
        }
        // only ticks of categories still in the selection count (it may change while open)
        let mut live: HashSet<&'static str> = HashSet::new();
        let lb = self.labels.clone();
        let th_arc = ddc_ui::theme::of(ui.ctx());
        let th: &ddc_ui::Theme = &th_arc;
        let mut open = true;
        let mut ok = false;
        kit::Dialog::new(
            "selection_filter",
            lb.t("flt.title"),
            kit::DialogSize::Confirm,
        )
        .open(&mut open)
        .show(ui.ctx(), |ui| {
            let rows: Vec<sel_panels::CatRow> = counts
                .iter()
                .map(|(c, n)| sel_panels::CatRow {
                    label: crate::tr(&crate::selection::category_label_key(c), &[]),
                    count: n.to_string(),
                    on: self.filter_keep.contains(c),
                })
                .collect();
            let all = crate::tr_lang(ru, "sel_filter.flt.all_cats", &[]);
            let col = crate::tr_lang(ru, "sel_filter.flt.in_sel", &[]);
            let ev = sel_panels::cat_list(ui, th, "flt", &all, &col, &lb.t("flt.only"), &rows);
            match ev {
                Some(sel_panels::RowEvent::Toggle(i, on)) => {
                    if on {
                        self.filter_keep.insert(counts[i].0);
                    } else {
                        self.filter_keep.remove(counts[i].0);
                    }
                }
                Some(sel_panels::RowEvent::Only(i)) => self.filter_keep = [counts[i].0].into(),
                Some(sel_panels::RowEvent::SetAll(on)) => {
                    self.filter_keep = if on {
                        counts.iter().map(|c| c.0).collect()
                    } else {
                        HashSet::new()
                    };
                }
                None => {}
            }
            live = counts.iter().map(|c| c.0).filter(|c| self.filter_keep.contains(c)).collect();
            let why = sel_panels::filter_ok_block(live.len())
                .map(|k| crate::tr_lang(ru, k, &[]));
            if let Some(w) = &why {
                sel_panels::note(ui, th, w);
            }
            kit::dialog_footer(ui, |ui| {
                ok = kit::primary_action(ui, lb.t("flt.ok"), why.as_deref());
            });
        });
        if ok {
            sel_panels::apply_filter(ed, &live);
        }
        if ok || !open {
            self.filter_open = false;
            self.filter_keep.clear();
            self.filter_init = false;
        }
    }

    /// The panel of distribution parameters and tag tools.
    fn ann_options(
        &mut self,
        ui: &mut egui::Ui,
        ed: &mut Editor,
        rect: egui::Rect,
        _t: &Tokens,
        lb: &Labels,
    ) {
        use ddc_ui::widgets::{self, Button};
        let th_arc = ddc_ui::theme::of(ui.ctx());
        let th: &ddc_ui::Theme = &th_arc;
        let ru = crate::ui_is_ru();
        let units = ed.tool.units;
        let at = rect.left_top() + egui::vec2(ddc_ui::theme::space::SM, ddc_ui::theme::space::SM);
        let mut out = None;
        egui::Area::new(egui::Id::new("ddc.b.opts"))
            .fixed_pos(at)
            .show(ui.ctx(), |ui| {
                crate::modify_opts::bar_room(ui, rect);
                crate::modify_opts::bar_frame(th).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        crate::modify_opts::row_style(ui, th);
                        if let Some(d) = &mut self.dist {
                            let (eq, st) = (lb.t("dt.equal"), lb.t("dt.step"));
                            let sel = usize::from(!d.equal);
                            if let Some(i) = widgets::segmented(ui, th, &[eq.as_str(), st.as_str()], sel) {
                                d.equal = i == 0;
                            }
                            widgets::vdivider(ui, th, th.d().control);
                            sel_panels::count_field(ui, th, ru, &mut d.n);
                            let lbl = lb.t("dt.margin");
                            sel_panels::len_field(ui, th, ru, units, "margin", &lbl, &mut d.margin, 50.0, true);
                            if !d.equal {
                                let lbl = lb.t("dt.stepv");
                                sel_panels::len_field(ui, th, ru, units, "step", &lbl, &mut d.step, 50.0, false);
                            }
                            if !d.input.is_empty() {
                                widgets::vdivider(ui, th, th.d().control);
                                crate::modify_opts::typed_chip(ui, th, &d.input);
                            }
                            widgets::vdivider(ui, th, th.d().control);
                            if d.rule.is_some() {
                                if Button::secondary(&lb.t("dt.release")).small().show(ui, th).clicked() {
                                    out = Some(d.release(ed));
                                }
                            } else {
                                widgets::toggle(ui, th, &mut d.link, &lb.t("dt.link"));
                            }
                            if d.src.is_some()
                                && Button::secondary(&lb.t("dt.edit")).small().show(ui, th).clicked()
                            {
                                out = Some(d.commit(ed));
                            }
                        } else if let Some(a) = &mut self.ann {
                            match a.mode {
                                AnnMode::Tag => {
                                    widgets::checkbox(ui, th, &mut a.leader, &lb.t("tg.leader"));
                                }
                                AnnMode::Number => {
                                    use tags::NumCat;
                                    sel_panels::caption(ui, th, &lb.t("tg.num.cat"));
                                    let cats = [NumCat::Door, NumCat::Window, NumCat::Room];
                                    let names = [lb.t("tg.cat.door"), lb.t("tg.cat.window"), lb.t("tg.cat.room")];
                                    let items = [names[0].as_str(), names[1].as_str(), names[2].as_str()];
                                    let sel = cats.iter().position(|c| *c == a.cat).unwrap_or(0);
                                    if let Some(i) = widgets::segmented(ui, th, &items, sel) {
                                        a.cat = cats[i];
                                    }
                                    widgets::vdivider(ui, th, th.d().control);
                                    sel_panels::start_field(ui, th, &lb.t("tg.num.start"), &mut a.next);
                                }
                            }
                        }
                    });
                });
                sel_panels::count_reject_line(ui, th, ru);
            });
        if let Some(o) = out {
            self.dist_out(ed, o);
        }
    }

    /// "Tag all": categories with the count of untagged elements, a leader, OK.
    pub fn tag_all_window(&mut self, ui: &mut egui::Ui, ed: &mut Editor) {
        let Some(dlg) = &mut self.tag_all else {
            return;
        };
        dlg.refresh(ed);
        let lb = self.labels.clone();
        let (th_arc, ru) = (ddc_ui::theme::of(ui.ctx()), crate::ui_is_ru());
        let th: &ddc_ui::Theme = &th_arc;
        let (mut open, mut ok, mut arrange) = (true, false, false);
        let plan = matches!(dlg.target(ed), ddc_model::ViewKey::Plan(_));
        kit::Dialog::new("tag_all", lb.t("tg.title"), kit::DialogSize::Confirm)
            .open(&mut open)
            .show(ui.ctx(), |ui| {
                let rows: Vec<sel_panels::CatRow> = dlg
                    .cats
                    .iter()
                    .zip(&dlg.counts)
                    .map(|((c, on), n)| sel_panels::CatRow {
                        label: lb.t(tags::cat_key(*c)),
                        count: n.to_string(),
                        on: *on,
                    })
                    .collect();
                let all = crate::tr_lang(ru, "sel_filter.flt.all_cats", &[]);
                let ev = sel_panels::cat_list(ui, th, "tg_all", &all, &lb.t("tg.new"), &lb.t("flt.only"), &rows);
                match ev {
                    Some(sel_panels::RowEvent::Toggle(i, on)) => dlg.cats[i].1 = on,
                    Some(sel_panels::RowEvent::Only(i)) => {
                        for (j, c) in dlg.cats.iter_mut().enumerate() {
                            c.1 = j == i;
                        }
                    }
                    Some(sel_panels::RowEvent::SetAll(on)) => {
                        for c in dlg.cats.iter_mut() {
                            c.1 = on;
                        }
                    }
                    None => {}
                }
                ui.add_space(ddc_ui::theme::space::SM);
                if !dlg.picked.is_empty() {
                    let mut only = dlg.only;
                    let text = crate::tr_lang(ru, "clash_list.only_selected", &[]);
                    ddc_ui::widgets::checkbox(ui, th, &mut only, &text);
                    if only != dlg.only {
                        dlg.set_only(ed, only);
                    }
                }
                ddc_ui::widgets::checkbox(ui, th, &mut dlg.leader, &lb.t("tg.leader"));
                let types = crate::tr_lang(ru, "tagt.menu", &[]);
                if ddc_ui::widgets::Button::quiet(&types).show(ui, th).clicked() {
                    tag_types_ui::open(ed, &[]);
                }
                let why = sel_panels::tag_ok_block(dlg.chosen().len())
                    .map(|k| crate::tr_lang(ru, k, &[]));
                if let Some(w) = &why {
                    sel_panels::note(ui, th, w);
                }
                kit::dialog_footer_split(
                    ui,
                    |ui| arrange = plan && kit::secondary_button(ui, lb.t("tg.arrange")).clicked(),
                    |ui| ok = kit::primary_action(ui, lb.t("flt.ok"), why.as_deref()),
                );
            });
        if ok || arrange {
            let o = if arrange { dlg.arrange(ed) } else { dlg.commit(ed) };
            self.ann_out(ed, o);
        }
        if ok || arrange || !open {
            self.tag_all = None;
        }
    }
}

/// Small framed text on the canvas, for the tools beside this one.
pub(crate) fn text_chip(p: &egui::Painter, at: Pos2, s: &str, t: &Tokens, font: egui::FontId) {
    chip(p, at, s, t, font);
}

fn chip(p: &egui::Painter, at: Pos2, s: &str, t: &Tokens, font: egui::FontId) {
    let g = p.layout_no_wrap(s.to_string(), font, t.text);
    let r = egui::Rect::from_min_size(at, g.size()).expand2(egui::vec2(6.0, 3.0));
    p.rect_filled(r, ddc_ui::theme::radius::MD, t.panel);
    p.rect_stroke(r, 4.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    p.galley(at, g, t.text);
}

/// Above these sizes a move shows its ghost only: joined followers and the trial run on the
/// whole selection every step and would stall the drag (the commit still checks everything).
const FOLLOW_MAX: usize = 200;
const TRIAL_MAX: usize = 1000;

/// The picture of a trim or extend, checked once per model revision and plan, not every frame:
/// the free ends of a pipe are searched among all runs and devices.
#[derive(Clone, Debug, Default)]
struct CutGhost(std::sync::Arc<std::sync::Mutex<Option<CutAt>>>);

type CutAt = (u64, Vec<ddc_model::Kept>, Vec<(V2, V2)>);

impl CutGhost {
    fn lines(&self, ed: &Editor, plan: Vec<ddc_model::Kept>) -> Vec<(V2, V2)> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, v)) = slot.as_ref().filter(|x| x.0 == ed.revision && x.1 == plan) {
            return v.clone();
        }
        let mut v = vec![];
        for (_, l) in ed.model.kept_lines(&plan).unwrap_or_default() {
            v.extend(line_pts(&l, None).windows(2).map(|w| (w[0], w[1])));
        }
        *slot = Some((ed.revision, plan, v.clone()));
        v
    }
}

/// The ghost's outlines, built once per model revision and selection, not every frame.
#[derive(Clone, Debug, Default)]
pub struct Ghost(std::sync::Arc<std::sync::Mutex<Option<GhostAt>>>);

type GhostAt = (u64, Vec<Sel>, std::sync::Arc<Vec<Vec<V2>>>);

impl Ghost {
    pub(crate) fn outlines(&self, ed: &Editor, sel: &[Sel]) -> std::sync::Arc<Vec<Vec<V2>>> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((rev, of, v)) = slot.as_ref() {
            if *rev == ed.revision && of == sel {
                return v.clone();
            }
        }
        let v = std::sync::Arc::new(sel.iter().flat_map(|&s| selection::outlines(ed, s)).collect::<Vec<_>>());
        *slot = Some((ed.revision, sel.to_vec(), v.clone()));
        v
    }
}

fn draw_ghost(
    p: &egui::Painter,
    ed: &Editor,
    sel: &[Sel],
    f: &dyn Fn(V2) -> V2,
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
) {
    for &s in sel {
        paint_ghost(p, &selection::outlines(ed, s), f, to_s, col);
    }
}

/// Where a move by `v` takes an element that stays on its wall: a door or window slides along
/// the axis, a component on a curved wall turns with it. None for all that simply shifts.
fn hosted_xf(ed: &Editor, sel: &[Sel], s: Sel, v: V2) -> Option<Box<dyn Fn(V2) -> V2>> {
    let (host, at, side) = match s {
        Sel::Opening(id) => {
            let o = ed.opening(id)?;
            (o.wall, o.along + o.width / 2.0, None)
        }
        Sel::Comp(id) => {
            let c = ed.model.component(id).ok()?;
            let ddc_model::CompHost::Wall(w) = c.host else { return None };
            (w, c.at.0, Some(c.at.1))
        }
        _ => return None,
    };
    if sel.contains(&Sel::Wall(host)) {
        return None;
    }
    let w = ed.walls.iter().find(|w| w.id == host)?;
    let Ok(ax) = ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()) else {
        let d = w.b - w.a;
        let along = d * (v.dot(d) / d.dot(d).max(1e-18));
        return side.is_none().then(|| Box::new(move |p: V2| p + along) as Box<dyn Fn(V2) -> V2>);
    };
    let u = ax.tangent_at(at);
    let from = ax.point_at(at) + v2(-u.y, u.x) * side.unwrap_or(0.0);
    let to = from + v;
    if (to - ax.center).len() < 1e-6 {
        return None;
    }
    let turn = ax.angle_at(ax.param_of(to)) - ax.angle_at(at);
    let c = ax.center;
    let f: Box<dyn Fn(V2) -> V2> = match side {
        None => Box::new(move |p: V2| rot(p, c, turn)),
        Some(_) => Box::new(move |p: V2| rot(p, from, turn) + v),
    };
    Some(f)
}

/// The ghost of a selection moved by `v`, hosted elements on their walls.
fn draw_moved(p: &egui::Painter, ed: &Editor, sel: &[Sel], v: V2, to_s: &dyn Fn(V2) -> Pos2, col: Color32) {
    for &s in sel {
        let f = hosted_xf(ed, sel, s, v).unwrap_or_else(|| Box::new(move |q: V2| q + v));
        paint_ghost(p, &selection::outlines(ed, s), &*f, to_s, col);
    }
}

fn paint_ghost(
    p: &egui::Painter,
    outlines: &[Vec<V2>],
    f: &dyn Fn(V2) -> V2,
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
) {
    for o in outlines {
        let pts: Vec<Pos2> = o.iter().map(|&q| to_s(f(q))).collect();
        if pts.len() < 3 {
            continue;
        }
        p.add(egui::Shape::convex_polygon(
            pts.clone(),
            col.gamma_multiply(0.35),
            Stroke::NONE,
        ));
        let mut c = pts.clone();
        c.push(pts[0]);
        p.add(egui::Shape::line(c, Stroke::new(1.5, col)));
    }
}

/// The joined walls that follow a move of `sel` by `v`, at their new axes (the plan shows them
/// during the move: the same `move_preview` the release writes through `move_elements`).
pub(crate) fn followers(ed: &Editor, sel: &[Sel], v: V2) -> Vec<(V2, V2)> {
    let ts: Vec<Target> = sel.iter().filter_map(|s| target(*s)).collect();
    if !ts.iter().any(|t| matches!(t, Target::Wall(_))) || v.len() < 1e-12 {
        return vec![];
    }
    ed.model
        .move_preview(&ts, (v.x, v.y))
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, ..)| !ts.contains(&Target::Wall(*id)))
        .map(|(_, a, b)| (v2(a.0, a.1), v2(b.0, b.1)))
        .collect()
}

/// Whether the ghost has elements that stay on their walls; a large selection shifts as a whole.
fn slides(sel: &[Sel]) -> bool {
    sel.len() <= FOLLOW_MAX && sel.iter().any(|s| matches!(s, Sel::Opening(_) | Sel::Comp(_)))
}

fn draw_tool(
    p: &egui::Painter,
    ed: &Editor,
    tool: &ModTool,
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
    temp: Color32,
    t: &Tokens,
) {
    let font = egui::FontId::proportional(ddc_ui::theme::type_size::LABEL);
    let st = Stroke::new(1.5, col);
    let dash = |a: V2, b: V2| p.extend(egui::Shape::dashed_line(&[to_s(a), to_s(b)], st, 6.0, 4.0));
    let c = tool.cursor;
    for &q in &tool.pts {
        p.circle_stroke(to_s(q), 4.0, Stroke::new(1.5, temp));
    }
    for &w in &tool.walls {
        if let Some(l) = ed.model.line_axis(Target::Wall(w)) {
            let pts = line_pts(&l, None).into_iter().map(to_s).collect();
            p.add(egui::Shape::line(pts, Stroke::new(3.0, temp)));
        }
    }
    if let Some(l) = tool.line.and_then(|x| ed.model.line_axis(x.of)) {
        let pts = line_pts(&l, None).into_iter().map(to_s).collect();
        p.add(egui::Shape::line(pts, Stroke::new(3.0, temp)));
    }
    if let Some(f) = tool.xf(ed) {
        if matches!(tool.op, Op::Move | Op::Copy) && slides(&tool.targets) {
            draw_moved(p, ed, &tool.targets, f(v2(0.0, 0.0)), to_s, col);
        } else {
            paint_ghost(p, &tool.ghost.outlines(ed, &tool.targets), &*f, to_s, col);
        }
    }
    match (tool.op, tool.pts.as_slice()) {
        (Op::Move | Op::Copy, _) => {
            let Some(v) = tool.vector(ed) else { return };
            if tool.op == Op::Move && !tool.opts.copy && !tool.opts.disjoin && tool.targets.len() <= FOLLOW_MAX {
                for (a, b) in followers(ed, &tool.targets, v) {
                    p.line_segment([to_s(a), to_s(b)], Stroke::new(3.0, col));
                }
            }
            for (a, b) in tool.guides(ed) {
                dash(a, b);
                let l = display_len(ed, v.len());
                chip(p, to_s((a + b) * 0.5) + egui::vec2(6.0, 6.0), &l, t, font.clone());
            }
        }
        (Op::Rotate, [o]) if tool.typed_number().is_none() => {
            p.circle_stroke(to_s(*o), 6.0, st);
            dash(*o, c);
        }
        (Op::Scale, _) => {
            tool.guides(ed).into_iter().for_each(|(a, b)| dash(a, b));
            if let Some(lab) = tool.measure(ed) {
                chip(p, to_s(c) + egui::vec2(8.0, 8.0), &lab, t, font);
            }
        }
        (Op::Rotate, pts) => {
            let Some((o, turn)) = tool.turn(ed) else { return };
            let o = &o;
            let reach = (c - *o).len().max(0.5);
            let r1 = pts.get(1).copied().unwrap_or(*o + v2(reach, 0.0));
            let (a0, da) = (ang(r1 - *o), tool.shown_turn(turn));
            dash(*o, r1);
            dash(*o, *o + v2((a0 + da).cos(), (a0 + da).sin()) * reach);
            let rr = ((r1 - *o).len().min(reach) * 0.4).max(0.2);
            let arc: Vec<Pos2> = (0..=32)
                .map(|k| {
                    to_s(
                        *o + v2(
                            (a0 + da * k as f64 / 32.0).cos(),
                            (a0 + da * k as f64 / 32.0).sin(),
                        ) * rr,
                    )
                })
                .collect();
            p.add(egui::Shape::line(arc, st));
            let mid = a0 + da / 2.0;
            let lab = format!("{:.1}°", da.to_degrees());
            chip(
                p,
                to_s(*o + v2(mid.cos(), mid.sin()) * rr * 1.3),
                &lab,
                t,
                font,
            );
        }
        (Op::Mirror | Op::MirrorDraw, _) => tool.guides(ed).into_iter().for_each(|(a, b)| dash(a, b)),
        (Op::Array, _) => {
            let xs = tool.array_xfs(ed);
            for f in &xs {
                if !tool.opts.radial && slides(&tool.targets) {
                    draw_moved(p, ed, &tool.targets, f(v2(0.0, 0.0)), to_s, col);
                } else {
                    draw_ghost(p, ed, &tool.targets, &**f, to_s, col);
                }
            }
            if let Some(&p0) = tool.pts.first() {
                dash(p0, c);
            }
            if let Some(lab) = tool.measure(ed) {
                let at = to_s(c) + egui::vec2(14.0, -20.0);
                let ink = t.paper;
                let g = p.layout_no_wrap(
                    lab,
                    egui::FontId::proportional(ddc_ui::theme::type_size::TITLE),
                    ink,
                );
                let r = egui::Rect::from_min_size(at, g.size()).expand2(egui::vec2(7.0, 3.0));
                p.rect_filled(r, 9.0, col);
                p.galley(at, g, ink);
            }
        }
        (Op::Offset, _) => tool.guides(ed).into_iter().for_each(|(a, b)| dash(a, b)),
        (Op::Trim | Op::Extend, _) => {
            for (a, b) in tool.guides(ed) {
                p.line_segment([to_s(a), to_s(b)], Stroke::new(3.0, col));
            }
        }
        (Op::Split, _) if tool.slab.is_some() => tool.guides(ed).into_iter().for_each(|(a, b)| dash(a, b)),
        (Op::Split, _) => {
            for (a, b) in tool.guides(ed) {
                p.line_segment([to_s(a), to_s(b)], Stroke::new(2.0, temp));
            }
        }
        _ => {}
    }
}

fn display_len(ed: &Editor, l: f64) -> String {
    crate::units::display_length(l, ed.tool.units)
}

/// Distribution preview: slots on the wall axis, conflicts are red with a label.
fn draw_dist(
    p: &egui::Painter,
    ed: &Editor,
    d: &DistTool,
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
    t: &Tokens,
) {
    if d.src.is_none() {
        if let Some(id) = distribute::opening_at(ed, d.cursor, 0.15) {
            if let Some(o) = ed.openings.iter().find(|o| o.id == id) {
                if let Some(w) = ed.walls.iter().find(|w| w.id == o.wall) {
                    let (a, b) = ddc_geom::arc::opening_axis(w.a, w.b, w.bulge, o.along, o.width);
                    let u = (b - a) * (1.0 / (b - a).len().max(1e-9));
                    let c = a + u * (o.along + o.width / 2.0);
                    p.circle_stroke(to_s(c), 8.0, Stroke::new(1.5, col));
                }
            }
        }
        return;
    }
    let Some((wall, width, slots)) = d.preview(ed) else {
        return;
    };
    let Some(w) = ed.walls.iter().find(|w| w.id == wall) else {
        return;
    };
    let ht = ed
        .types
        .iter()
        .find(|x| x.id == w.wall_type)
        .map_or(0.1, |x| x.thickness() / 2.0)
        + 0.05;
    let red = t.ov().error;
    let font = egui::FontId::proportional(ddc_ui::theme::type_size::CAPTION);
    for (i, s) in slots.iter().enumerate() {
        let (a, b) = ddc_geom::arc::opening_axis(w.a, w.b, w.bulge, s.along, width);
        let u = (b - a) * (1.0 / (b - a).len().max(1e-9));
        let n = v2(-u.y, u.x);
        let a = a + u * s.along;
        let b = a + u * width;
        let c = if s.conflict.is_some() { red } else { col };
        let quad = vec![
            to_s(a + n * ht),
            to_s(b + n * ht),
            to_s(b - n * ht),
            to_s(a - n * ht),
        ];
        p.add(egui::Shape::convex_polygon(
            quad,
            c.gamma_multiply(0.25),
            Stroke::new(1.5, c),
        ));
        let label = match s.conflict {
            Some(k) => distribute::conflict_text(k),
            None => (i + 1).to_string(),
        };
        chip(
            p,
            to_s(a + u * (width / 2.0) + n * (ht + 0.35)),
            &label,
            t,
            font.clone(),
        );
    }
}

/// Chain preview: the picked references, a line through the cursor, values.
fn draw_dim(
    p: &egui::Painter,
    ed: &Editor,
    d: &DimTool,
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
    t: &Tokens,
) {
    for (_, q) in &d.refs {
        p.circle_filled(to_s(*q), 3.5, col);
    }
    if let Some((_, q, (a, b))) = d.pick(ed, d.cursor, d.r) {
        // the face or axis a click takes, in the selection colour, with its end ringed
        let sel = t.ov().selection;
        p.line_segment([to_s(a), to_s(b)], Stroke::new(3.0, sel.gamma_multiply(0.6)));
        p.circle_stroke(to_s(q), 6.0, Stroke::new(2.0, sel));
    }
    if d.mode != DimMode::Linear || d.refs.len() < 2 {
        return;
    }
    for s in d.chain(ed.level, d.cursor) {
        let (a, b) = (s.refs[0], s.refs[1]);
        let pa = d.refs.iter().find(|r| r.0 == a).map(|r| r.1);
        let pb = d.refs.iter().find(|r| r.0 == b).map(|r| r.1);
        let (Some(pa), Some(pb)) = (pa, pb) else {
            continue;
        };
        let dir = v2(s.dir.0, s.dir.1);
        if let Some(l) = ddc_model::DimLinear::new(pa, pb, Some(dir), s.side, None, s.offset) {
            linear(p, &l, to_s, col, &display_len(ed, l.value()), t);
        }
    }
}

/// Placed dimensions of the level, every kind.
fn draw_dims(p: &egui::Painter, ed: &Editor, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) {
    dims::draw(p, ed, to_s, t);
    crate::tools::measure::draw(p, ed, to_s, t);
}

fn linear(
    p: &egui::Painter,
    l: &ddc_model::DimLinear,
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
    label: &str,
    t: &Tokens,
) {
    let (a, b) = l.line(0.0);
    let st = Stroke::new(1.0, col);
    p.line_segment([to_s(a), to_s(b)], st);
    for (q, m) in [(l.a, a), (l.b, b)] {
        p.line_segment([to_s(q), to_s(m + l.n * 0.15)], Stroke::new(0.75, col));
        let k = (l.dir + l.n) * 0.08;
        p.line_segment([to_s(m - k), to_s(m + k)], Stroke::new(1.5, col));
    }
    let mid = to_s((a + b) * 0.5 + l.n * 0.12);
    let g = p.layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(ddc_ui::theme::type_size::CAPTION),
        col,
    );
    let r = egui::Rect::from_center_size(mid, g.size());
    p.rect_filled(r.expand(1.0), ddc_ui::theme::radius::SM, t.paper);
    p.galley(r.min, g, col);
}

/// Move and Copy in a section with no plan beside it work on the drawing itself.
fn shift_in_section(a: &mut EditorApp, op: Op) -> bool {
    use crate::view_cmds::{plan_on_screen, view_tabs, ViewTab};
    let ViewTab::Section(id) = view_tabs(a).1 else {
        return false;
    };
    if !matches!(op, Op::Move | Op::Copy) || a.panes.on || plan_on_screen(a) {
        return false;
    }
    a.plan.b.clear_tools(&mut a.ed);
    a.sview.start_shift(&mut a.ed, id, op == Op::Copy);
    true
}

macro_rules! op_handler {
    ($($name:ident => $op:expr),* $(,)?) => {
        $(fn $name(a: &mut EditorApp) {
            // one modify session for the plan and 3D: the 3D view feeds it its pointer;
            // a 3D selection the plan cannot hold keeps the 3D tool and its refusals
            if a.view3d && crate::edit3d::mirror_array::route_3d_only(a, $op) {
                return;
            }
            if shift_in_section(a, $op) {
                return;
            }
            a.plan.b.labels = Labels::from(&a.sh.cat);
            a.plan.b.start($op, &mut a.ed);
        })*
    };
}

op_handler!(
    h_move => Op::Move,
    h_copy => Op::Copy,
    h_rotate => Op::Rotate,
    h_mirror => Op::Mirror,
    h_mirror_draw => Op::MirrorDraw,
    h_array => Op::Array,
    h_offset => Op::Offset,
    h_trim => Op::Trim,
    h_extend => Op::Extend,
    h_split => Op::Split,
    h_align => Op::Align,
    h_scale => Op::Scale,
);

/// Split in divide mode: the picked wall becomes equal parts (2 until a count is typed).
fn h_divide(a: &mut EditorApp) {
    a.plan.b.labels = Labels::from(&a.sh.cat);
    a.plan.b.start(Op::Split, &mut a.ed);
    if let Some(t) = modify::tool_mut(&mut a.ed) {
        t.opts.parts = 2;
    }
}

fn labels(a: &mut EditorApp) {
    a.plan.b.labels = Labels::from(&a.sh.cat);
}

fn h_distribute(a: &mut EditorApp) {
    labels(a);
    a.plan.b.start_dist(&mut a.ed);
}
fn h_match_type(a: &mut EditorApp) {
    labels(a);
    a.plan.b.start_match(&mut a.ed);
}
fn h_tag(a: &mut EditorApp) {
    labels(a);
    a.plan.b.start_ann(AnnMode::Tag, &mut a.ed);
}
fn start_ms(a: &mut EditorApp, mode: crate::edit3d::measure_saved::Mode) {
    labels(a);
    a.plan.b.start_measure(mode, &mut a.ed);
}
fn h_ms_distance(a: &mut EditorApp) {
    start_ms(a, crate::edit3d::measure_saved::Mode::Distance);
}
fn h_ms_clear(a: &mut EditorApp) {
    start_ms(a, crate::edit3d::measure_saved::Mode::Clear);
}
fn h_ms_angle(a: &mut EditorApp) {
    start_ms(a, crate::edit3d::measure_saved::Mode::Angle);
}
fn h_ms_area(a: &mut EditorApp) {
    start_ms(a, crate::edit3d::measure_saved::Mode::Area);
}
fn h_number(a: &mut EditorApp) {
    labels(a);
    a.plan.b.start_ann(AnnMode::Number, &mut a.ed);
}
fn h_tag_all(a: &mut EditorApp) {
    if crate::annot_text::in_drafting(&a.ed) {
        a.ed.say(Severity::Refusal, crate::tr("drafting_tools.free.plan_only", &[]));
        return;
    }
    labels(a);
    let view = match crate::view_gfx_ui::active_view(a) {
        // a 3D view has no tags: the plan of the level is meant
        ddc_model::ViewKey::ThreeD => None,
        ddc_model::ViewKey::Plan(l) if l == a.ed.level => None,
        v => Some(v),
    };
    let mut dlg = TagAllDlg { view, ..TagAllDlg::default() };
    dlg.pick(&a.ed);
    a.plan.b.tag_all = Some(dlg);
}
fn h_dim_auto(a: &mut EditorApp) {
    if crate::annot_text::in_drafting(&a.ed) {
        a.ed.say(Severity::Refusal, crate::tr("drafting_tools.free.plan_only", &[]));
        return;
    }
    let o = tags::dim_auto(&mut a.ed);
    a.plan.b.ann_out(&mut a.ed, o);
}

fn h_dim(a: &mut EditorApp) {
    labels(a);
    a.plan.b.start_dim(DimMode::Linear, &mut a.ed);
}
fn h_dim_angular(a: &mut EditorApp) {
    labels(a);
    a.plan.b.start_dim(DimMode::Angular, &mut a.ed);
}
fn h_dim_radial(a: &mut EditorApp) {
    labels(a);
    a.plan.b.start_dim(DimMode::Radial, &mut a.ed);
}
/// Selection commands that have nothing to act on without a selection.
pub const NEEDS_SELECTION: &[&str] = &[
    "mod.hide",
    "mod.isolate",
    "mod.select_filter",
    "mod.select_similar",
    "mod.select_similar_project",
    // with nothing picked these only say so: dimmed with the reason instead
    "edit.copy",
    "edit.cut",
    "mod.match",
    "mod.join",
    "mod.unjoin",
    "mod.switch_join",
    "mod.unite",
    "mod.pin",
    "mod.unpin",
    "mod.group",
    "mod.ungroup",
    "mod.group_select",
    "mod.group_edit",
    "mod.family_make",
    "mod.family_edit",
    "mod.demolish",
    "mod.wall_edit",
    "mod.curtain_edit",
    "mod.delete",
    "sel.set_save",
    "view.hide_cat_3d",
    "view.isolate_cat_3d",
];

/// Reason a selection command is disabled right now, None when it can run.
pub fn select_first_tip(ed: &Editor, cmd: &str, ru: bool) -> Option<String> {
    if !NEEDS_SELECTION.contains(&cmd) || !ed.selection.is_empty() {
        return None;
    }
    // hide and isolate also take the plan grips in focus
    let by_focus = matches!(cmd, "mod.hide" | "mod.isolate" | "mod.delete") && !ed.grip.focus.is_empty();
    let by_link = matches!(cmd, "mod.hide" | "mod.isolate") && ed.link_pick.is_some();
    if by_focus || by_link {
        return None;
    }
    // something is picked, only not in this file: "select first" would be untrue
    if picked_link(ed).is_some() {
        return Some(crate::links_ui::pick::why_not_here(ru));
    }
    Some(crate::tr_lang(ru, "modify_ops.op.select_first", &[]))
}

/// Toasts the refusal and returns true when `cmd` has no selection to work on.
fn refuse_empty(ed: &mut Editor, cmd: &str) -> bool {
    match select_first_tip(ed, cmd, crate::ui_lang_now()) {
        Some(m) => {
            ed.say(Severity::Refusal, m);
            true
        }
        None => false,
    }
}
/// The elements in grip focus, without a body left over from an earlier selection.
fn focused(ed: &crate::editor::Editor) -> Vec<crate::isolate::Part> {
    let mut parts = ed.grip.focus.clone();
    parts.retain(|&(k, id)| match crate::edit3d::pick::Target::from_grip_kind(k, id).and_then(|t| t.sel()) {
        Some(s @ Sel::Body(..)) => ed.selection.contains(&s),
        _ => true,
    });
    parts
}

/// The picked element of a linked model, when nothing of this model is selected.
fn picked_link(ed: &Editor) -> Option<crate::isolate::LinkEl> {
    ed.link_pick.filter(|_| ed.selection.is_empty() && ed.grip.focus.is_empty())
}

fn h_hide(a: &mut EditorApp) {
    if refuse_empty(&mut a.ed, "mod.hide") {
        return;
    }
    labels(a);
    if let Some(e) = picked_link(&a.ed) {
        a.plan.b.vis.hide_link(e);
        a.ed.link_pick = None;
        return;
    }
    let parts = focused(&a.ed);
    a.plan.b.vis.hide_parts(&a.ed.selection, &parts);
    a.ed.selection.clear();
    a.ed.grip.focus.clear();
}
fn h_isolate(a: &mut EditorApp) {
    if refuse_empty(&mut a.ed, "mod.isolate") {
        return;
    }
    labels(a);
    if let Some(e) = picked_link(&a.ed) {
        a.plan.b.vis.isolate_link(e);
        return;
    }
    let sel = a.ed.selection.clone();
    let parts = focused(&a.ed);
    a.plan.b.vis.isolate_parts(&a.ed, &sel, &parts);
}
fn h_reveal(a: &mut EditorApp) {
    let view = crate::view_gfx_ui::active_view(a);
    if view == ddc_model::ViewKey::ThreeD {
        // temporary first, as in `show_all`: hidden categories, then what the open saved view hides
        let cats = a.view.nav.temp.is_some();
        crate::view3d::focus::leave(&mut a.view);
        a.view.nav.temp = None;
        if cats && !a.plan.b.vis.temp_on() {
            return;
        }
        if !a.plan.b.vis.temp_on() {
            a.view.nav.set_view_hidden(Default::default());
        }
    }
    a.plan.b.vis.show_all(&mut a.ed, view);
}
fn h_apply_hide(a: &mut EditorApp) {
    let view = crate::view_gfx_ui::active_view(a);
    a.plan.b.vis.keep_in_view(&mut a.ed, view);
}
fn similar(a: &mut EditorApp, project: bool) {
    if a.ed.selection.is_empty() {
        a.ed.say(Severity::Refusal, crate::tr("modify_ops.op.nothing_selected", &[]));
        return;
    };
    let v = &a.plan.b.vis;
    let ed = &a.ed;
    // every type in the selection, not only the first one's
    let (mut found, mut seen) = (vec![], std::collections::HashSet::new());
    for &s in &ed.selection {
        if !seen.contains(&s) {
            found.extend(selection::similar(ed, s, project, |x| v.visible(ed, x)).into_iter().filter(|&x| seen.insert(x)));
        }
    }
    a.ed.selection = found;
}
fn h_similar(a: &mut EditorApp) {
    similar(a, false);
}
fn h_similar_project(a: &mut EditorApp) {
    similar(a, true);
}
fn h_filter(a: &mut EditorApp) {
    if refuse_empty(&mut a.ed, "mod.select_filter") {
        a.plan.b.filter_open = false;
        return;
    }
    labels(a);
    let was = a.plan.b.filter_open;
    a.plan.b.filter_open = !a.ed.selection.is_empty();
    if !was || !a.plan.b.filter_open {
        // a fresh opening ticks the current categories again
        a.plan.b.filter_init = false;
        a.plan.b.filter_keep.clear();
    }
}
fn h_select_all(a: &mut EditorApp) {
    let all = in_view(a);
    if all.is_empty() {
        let text = a.sh.cat.t("cmd_buttons.select_all.none");
        a.ed.say(crate::status::Severity::Info, text);
    }
    a.ed.selection = all;
}

/// What the view on screen holds and shows: the universe of select all, invert and previous.
pub(crate) fn in_view(a: &mut EditorApp) -> Vec<Sel> {
    // a section has its own elements: the ones it draws
    let cut = a.section.filter(|_| !a.view3d && crate::annot_text::in_section(&a.ed));
    let cut = cut.map_or_else(Vec::new, |id| a.sview.all(&a.ed, id));
    let v = &a.plan.b.vis;
    let ed = &a.ed;
    let solids = if a.view3d { selection::level_solids(ed) } else { vec![] };
    let beside = crate::view_gfx_ui::plans_beside(a);
    // the texts, dimensions and marks of the view on screen, as the selection box takes them
    let notes = if a.view3d { vec![] } else { crate::annot_text::shown_ids(ed) };
    let notes = notes.into_iter().map(Sel::Anno);
    // behind a section, a drafting view or a sheet the plan is hidden: Delete must not reach it
    let seen = a.view3d || crate::annot_text::on_plan(ed);
    let model = if seen { selection::all(ed) } else { vec![] };
    let hosts: std::collections::HashMap<i64, i64> = ed.openings.iter().map(|o| (o.id, o.wall)).collect();
    let host_of = |id: i64| hosts.get(&id).copied();
    model
        .into_iter()
        .chain(cut)
        .chain(solids)
        .chain(notes)
        .filter(|&s| v.visible_hosted(ed, s, &host_of) && !(a.view3d && crate::view_gfx_ui::unseen_axis(ed, &beside, s)))
        .collect()
}

/// What a selection box takes: seen in the view, and not left out by the status bar filter or pins.
fn boxed(vis: &crate::isolate::Vis, ed: &Editor, a: V2, b: V2, mode: BoxMode) -> Vec<Sel> {
    let mut v = selection::in_box(ed, a, b, mode, |s| vis.visible(ed, s));
    v.retain(|&s| ed.pick_filter.allows(ed, s));
    v
}

/// Commands of the modify tools (`shell::REGISTER`).
pub fn register(a: &mut EditorApp) {
    let list: &[(&str, crate::shell::Handler)] = &[
        ("mod.move", h_move),
        ("mod.copy", h_copy),
        ("mod.rotate", h_rotate),
        ("mod.mirror", h_mirror),
        ("mod.mirror_draw", h_mirror_draw),
        ("mod.array", h_array),
        ("mod.offset", h_offset),
        ("mod.trim", h_trim),
        ("mod.extend", h_extend),
        ("mod.split", h_split),
        ("mod.divide", h_divide),
        ("mod.align", h_align),
        ("mod.scale", h_scale),
        ("ann.dim", h_dim),
        ("ann.dim_angular", h_dim_angular),
        ("ann.dim_radial", h_dim_radial),
        ("ann.dim_auto", h_dim_auto),
        ("ann.tag", h_tag),
        ("ann.tag_all", h_tag_all),
        ("ann.tag_types", |a| tag_types_ui::open(&a.ed, &[])),
        ("ann.number", h_number),
        ("ann.measure_distance", h_ms_distance),
        ("ann.measure_gap", h_ms_clear),
        ("ann.measure_angle", h_ms_angle),
        ("ann.measure_area", h_ms_area),
        ("mod.distribute", h_distribute),
        ("mod.match_type", h_match_type),
        ("mod.hide", h_hide),
        ("mod.isolate", h_isolate),
        ("mod.reveal", h_reveal),
        ("mod.apply_hide", h_apply_hide),
        ("mod.select_similar", h_similar),
        ("mod.select_similar_project", h_similar_project),
        ("mod.select_filter", h_filter),
        ("edit.select_all", h_select_all),
    ];
    for (id, h) in list {
        a.register_command(id, *h);
    }
    labels(a);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ddc_model::WallSpec;

    /// Texts the bar of `op` drew cut, on a plan `w` wide after the narrow bar of Rotate.
    fn cut_in_bar(lang: ddc_ui::i18n::Lang, op: Op, w: f32, prep: &dyn Fn(&mut Editor, &mut ModTool)) -> (usize, Vec<String>) {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, bool)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.galley.elided)),
                egui::Shape::Vec(v) => v.iter().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let lb = Labels::from(&ddc_ui::i18n::Catalog::new(lang));
        let mut ed = Editor::new_in_memory().unwrap();
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, 700.0));
        let mut last = vec![];
        for op in [Op::Rotate, Op::Rotate, op, op, op] {
            let mut tool = ModTool::new(op, &[Sel::Wall(1)]);
            prep(&mut ed, &mut tool);
            let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let th = ddc_ui::theme::of(ui.ctx());
                    Lane::tool_bar(ui, &mut ed, &mut tool, rect, &th, &lb, false);
                });
            });
            last.clear();
            out.shapes.iter().for_each(|s| walk(&s.shape, &mut last));
        }
        (last.len(), last.into_iter().filter(|(t, cut)| *cut || t.ends_with('\u{2026}')).map(|t| t.0).collect())
    }

    /// The bar takes the room of the plan, not the width of the tool before it.
    #[test]
    fn no_option_of_the_bar_is_cut_after_a_narrower_tool() {
        let mut bad = vec![];
        for lang in ddc_ui::i18n::Lang::ALL {
            for (op, w) in [(Op::Move, 1280.0), (Op::Copy, 1280.0), (Op::Array, 1280.0), (Op::Move, 360.0), (Op::Array, 360.0)] {
                let (n, cut) = cut_in_bar(*lang, op, w, &|_, _| {});
                assert!(n >= crate::modify_opts::opts_of(op).len(), "{lang:?} {op:?}: {n} texts drawn");
                if !cut.is_empty() {
                    bad.push(format!("{lang:?} {op:?} at {w}: {cut:?}"));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// The reason a preview is paused is read in full, on a narrow plan too.
    #[test]
    fn the_reason_of_a_paused_preview_is_not_cut() {
        use ddc_ui::i18n::Lang;
        let slow = |ed: &mut Editor, t: &mut ModTool| {
            let ask = crate::trial::Ask {
                key: 1,
                field: crate::trial::Field::Point,
                op: OpFn(Arc::new(|_: &mut Model| {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                    Ok(())
                })),
                size: 1,
                lines: vec![],
            };
            t.trial.pulse(&mut ed.model, ed.level, Some(&ask), 0.0, 1);
            t.trial.pulse(&mut ed.model, ed.level, Some(&ask), 0.3, 2);
            assert!(t.trial.off_hint().is_some());
        };
        for lang in [Lang::En, Lang::De, Lang::El, Lang::Ru, Lang::Fil] {
            for w in [360.0, 1280.0] {
                let (_, cut) = crate::with_test_locale(lang, || cut_in_bar(lang, Op::Offset, w, &slow));
                assert!(cut.is_empty(), "{lang:?} at {w}: {cut:?}");
            }
        }
    }

    /// Distribute, match type, tag and number light their command; Esc through `keys` leaves.
    #[test]
    fn lane_tools_report_active_command_until_esc() {
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        for id in ["mod.distribute", "mod.match_type", "ann.tag", "ann.number"] {
            let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
            assert_eq!(a.active_command(), None, "{id}: idle");
            assert!(a.run(id), "{id}");
            assert_eq!(a.active_command(), Some(id));
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                events: vec![esc.clone()],
                ..Default::default()
            };
            let _ = ctx.run(input, |c| {
                egui::CentralPanel::default().show(c, |ui| a.plan.b.keys(ui, &mut a.ed));
            });
            let b = &a.plan.b;
            assert!(b.dist.is_none() && b.mt.is_none() && b.ann.is_none(), "{id}");
            assert_eq!(a.active_command(), None, "{id} after Esc");
        }
    }

    #[test]
    fn refusal_toasts_as_refusal() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut lane = Lane::default();
        let o = ModTool::new(Op::Copy, &[]).enter(&mut ed);
        assert!(matches!(o, Out::Refused(_)), "{o:?}");
        modify::out(&mut ed, o);
        assert_eq!(ed.status_severity(), Some(Severity::Refusal));
        // A refusal at start leaves no older tool waiting for a click.
        // a319e363 gave the stair every transform: a rebar set still refuses alone
        ed.selection = vec![Sel::Ext(crate::scene_ids::EXT_REBAR, 1)];
        modify::begin(&mut ed, ModTool::new(Op::Move, &[]));
        lane.start(Op::Rotate, &mut ed);
        assert!(!modify::running(&ed));
        assert_eq!(ed.status_severity(), Some(Severity::Refusal));
    }

    #[test]
    fn selection_commands_are_blocked_when_empty_en_ru() {
        let mut ed = Editor::new_in_memory().unwrap();
        for cmd in NEEDS_SELECTION {
            let en = select_first_tip(&ed, cmd, false).expect(cmd);
            let ru = select_first_tip(&ed, cmd, true).expect(cmd);
            assert_eq!(en, "Select elements first");
            let want = "\u{421}\u{43d}\u{430}\u{447}\u{430}\u{43b}\u{430} \
                \u{432}\u{44b}\u{434}\u{435}\u{43b}\u{438}\u{442}\u{435} \
                \u{44d}\u{43b}\u{435}\u{43c}\u{435}\u{43d}\u{442}\u{44b}";
            assert_eq!(ru, want);
        }
        assert!(select_first_tip(&ed, "mod.move", false).is_none());
        ed.selection = vec![Sel::Wall(1)];
        for cmd in NEEDS_SELECTION {
            assert!(select_first_tip(&ed, cmd, false).is_none(), "{cmd}");
            assert!(select_first_tip(&ed, cmd, true).is_none(), "{cmd}");
        }
    }

    #[test]
    fn empty_selection_refuses_with_a_toast() {
        let mut ed = Editor::new_in_memory().unwrap();
        for cmd in NEEDS_SELECTION {
            ed.status = None;
            assert!(refuse_empty(&mut ed, cmd), "{cmd}");
            assert_eq!(ed.status_severity(), Some(Severity::Refusal));
            assert!(ed.status.is_some());
        }
        ed.status = None;
        ed.selection = vec![Sel::Wall(1)];
        for cmd in NEEDS_SELECTION {
            assert!(!refuse_empty(&mut ed, cmd), "{cmd}");
        }
        assert!(ed.status.is_none());
    }

    #[test]
    fn failed_op_toasts_as_error() {
        let mut ed = Editor::new_in_memory().unwrap();
        modify::out(&mut ed, Out::Error("boom".into()));
        assert_eq!(ed.status_severity(), Some(Severity::Error));
        assert_eq!(ed.status.as_deref(), Some("boom"));
    }

    #[test]
    fn no_cyrillic_literal_in_these_files() {
        for (name, src) in [
            ("modify_tools.rs", include_str!("modify_tools.rs")),
            ("clip_tools.rs", include_str!("clip_tools.rs")),
            ("editor.rs", include_str!("editor.rs")),
        ] {
            let code = src.split("#[cfg(test)]").next().unwrap();
            for (i, line) in code.lines().enumerate() {
                let line = line.split(" // ").next().unwrap();
                let is_comment = line.trim_start().starts_with("//");
                let cyr = line.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
                assert!(is_comment || !cyr, "{name}:{}: {line}", i + 1);
            }
        }
    }

    /// Straight walls of the current type on the current level.
    pub fn walls(ed: &mut Editor, segs: &[((f64, f64), (f64, f64))]) {
        let ty = ed.current_type().expect("type").id;
        for &(a, b) in segs {
            ed.model
                .add_wall(&WallSpec {
                    a,
                    b,
                    level: ed.level,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: ty,
                    offset0: None,
                })
                .unwrap();
        }
        ed.reload().unwrap();
    }

    fn ends(ed: &Editor, id: i64) -> (V2, V2) {
        axis(ed, id).unwrap()
    }

    fn near(a: V2, b: V2) -> bool {
        (a - b).len() < 1e-6
    }

    #[test]
    fn panel_refuses_every_transform_and_the_model_stays() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.add_curtains(&[(v2(0.0, 0.0), v2(6.0, 0.0), 0.0)]);
        let cw = ed.curtains[0].id;
        ed.selection = vec![Sel::Panel(cw, 2)];
        let head = ed.model.change_head();
        let steps = ed.undo_len();
        for op in [Op::Move, Op::Copy, Op::Rotate, Op::Mirror, Op::Array] {
            let mut t = ModTool::new(op, &ed.selection);
            assert!(matches!(t.click(&mut ed, v2(0.0, 0.0)), Out::Refused(_)));
            assert_eq!(ed.model.change_head(), head);
            assert_eq!(ed.undo_len(), steps);
        }
    }

    #[test]
    fn panel_in_a_mixed_move_stays_with_its_wall() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.add_curtains(&[(v2(0.0, 5.0), v2(6.0, 5.0), 0.0)]);
        let cw = ed.curtains[0].id;
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wall = ed.walls[0].id;
        let before = crate::editor::delete::tests::dump(&ed, "curtain_wall");
        ed.selection = vec![Sel::Panel(cw, 2), Sel::Wall(wall)];
        let mut t = ModTool::new(Op::Move, &ed.selection);
        assert_eq!(t.click(&mut ed, v2(0.0, 0.0)), Out::Nothing);
        assert_eq!(t.click(&mut ed, v2(1.0, 2.0)), Out::Exit);
        assert!(near(ends(&ed, wall).0, v2(1.0, 2.0)));
        assert_eq!(
            crate::editor::delete::tests::dump(&ed, "curtain_wall"),
            before
        );
    }

    #[test]
    fn rotating_a_mass_says_why() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut t = ModTool::new(Op::Rotate, &[Sel::Mass(1)]);
        let want = crate::tr("elem.no.mass_turn", &[]);
        assert_eq!(t.click(&mut ed, v2(1.0, 1.0)), Out::Refused(want));
    }

    #[test]
    fn partial_toast_without_panel_has_no_offer() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.add_curtains(&[(v2(0.0, 5.0), v2(6.0, 5.0), 0.0)]);
        let cw = ed.curtains[0].id;
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wall = ed.walls[0].id;
        let _ = crate::elem::panel_rule::take_offer();
        let t = ModTool::new(Op::Move, &[Sel::Wall(wall)]);
        assert!(t.skipped(&ed).is_empty());
        assert!(!crate::elem::panel_rule::take_offer());
        let t = ModTool::new(Op::Move, &[Sel::Wall(wall), Sel::Panel(cw, 2)]);
        assert!(!t.skipped(&ed).is_empty());
        assert!(crate::elem::panel_rule::take_offer());
    }

    /// One frame of the lane over a plan of 100 px a metre.
    fn lane_frame(ctx: &egui::Context, lane: &mut Lane, ed: &mut Editor, ev: egui::Event) {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::Vec2::splat(1000.0));
        let raw = egui::RawInput { screen_rect: Some(rect), events: vec![ev], ..Default::default() };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                let resp = ui.interact(ui.max_rect(), egui::Id::new("plan"), egui::Sense::click_and_drag());
                let to_w = |p: Pos2| v2(f64::from(p.x) / 100.0, f64::from(p.y) / 100.0);
                lane.input(ui, &resp, ed, &to_w, 0.08);
            });
        });
    }

    fn lane_key(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
    }

    /// A click that finds nothing says what the tool takes.
    #[test]
    fn a_tag_or_number_click_on_nothing_says_what_to_click() {
        for (mode, key) in [(AnnMode::Tag, "hint.tag.first"), (AnnMode::Number, "hint.number.first")] {
            let mut ed = Editor::new_in_memory().unwrap();
            walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
            let ctx = egui::Context::default();
            let mut lane = Lane { ann: Some(AnnTool::new(mode)), ..Default::default() };
            let pos = egui::pos2(700.0, 700.0);
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for ev in [egui::Event::PointerMoved(pos), egui::Event::PointerMoved(pos), press(true), press(false)] {
                lane_frame(&ctx, &mut lane, &mut ed, ev);
            }
            assert_eq!(ed.status.as_deref(), Some(crate::tr(key, &[]).as_str()));
            assert_eq!(ed.status_severity(), Some(Severity::Refusal));
        }
    }

    /// Backspace removes the picked measurement, as Delete does.
    #[test]
    fn backspace_removes_the_picked_measurement() {
        use crate::edit3d::measure_saved::{Anchor, Mode};
        let mut ed = Editor::new_in_memory().unwrap();
        let view = ddc_model::ViewKey::Plan(ed.level);
        let pins = ed.model.measure_pins(&[Anchor::Point([0.0; 3]), Anchor::Point([3.0, 0.0, 0.0])]).unwrap();
        let spec = ddc_model::MeasureSpec { kind: ddc_model::MeasureKind::Distance, view, pins, label: String::new() };
        let id = ed.model.add_measure(&spec).unwrap();
        let mut tool = crate::tools::measure::MeasureTool::new(Mode::Distance);
        tool.selected = Some(id);
        let ctx = egui::Context::default();
        let mut lane = Lane { ms: Some(tool), ..Default::default() };
        lane_frame(&ctx, &mut lane, &mut ed, lane_key(egui::Key::Backspace));
        assert!(ed.model.measures_in_view(view).unwrap().is_empty());
    }

    /// Backspace takes back one pick of a dimension or a measurement and never ends the tool.
    #[test]
    fn backspace_takes_back_one_pick_of_dimensions_and_measuring() {
        use crate::edit3d::measure_saved::Mode;
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (0.0, 4.0)), ((3.0, 0.0), (3.0, 4.0))]);
        let ctx = egui::Context::default();
        let mut dim = DimTool::new(DimMode::Linear);
        for x in [0.0, 3.0] {
            let _ = dim.click(&mut ed, v2(x, 0.3), 0.1);
        }
        assert_eq!(dim.refs.len(), 2);
        let mut lane = Lane { dim: Some(dim), ..Default::default() };
        for left in [1, 0, 0] {
            lane_frame(&ctx, &mut lane, &mut ed, lane_key(egui::Key::Backspace));
            assert_eq!(lane.dim.as_ref().map(|d| d.refs.len()), Some(left));
        }

        let view = ddc_model::ViewKey::Plan(ed.level);
        let mut ms = crate::tools::measure::MeasureTool::new(Mode::Angle);
        for p in [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0]] {
            let _ = ms.click_point(&mut ed, view, p);
        }
        let mut lane = Lane { ms: Some(ms), ..Default::default() };
        for left in [1, 0, 0] {
            lane_frame(&ctx, &mut lane, &mut ed, lane_key(egui::Key::Backspace));
            assert_eq!(lane.ms.as_ref().map(|m| m.picks.anchors.len()), Some(left));
        }
    }

    #[test]
    fn refused_start_clears_tool() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.add_curtains(&[(v2(0.0, 0.0), v2(6.0, 0.0), 0.0)]);
        let cw = ed.curtains[0].id;
        let mut lane = Lane::default();
        modify::begin(&mut ed, ModTool::new(Op::Move, &[]));
        ed.selection = vec![Sel::Panel(cw, 2)];
        lane.start(Op::Move, &mut ed);
        assert!(!modify::running(&ed));
    }

    #[test]
    fn partial_keeps_warning() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.add_curtains(&[(v2(0.0, 5.0), v2(6.0, 5.0), 0.0)]);
        let cw = ed.curtains[0].id;
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        ed.selection = vec![Sel::Panel(cw, 2), Sel::Wall(ed.walls[0].id)];
        let mut lane = Lane::default();
        lane.start(Op::Move, &mut ed);
        let t = modify::with(&mut ed, |t, ed| {
            assert!(!t.held_back.is_empty());
            t.say_done(ed);
        });
        assert!(t.is_some(), "partial start keeps a tool");
        assert_eq!(
            ed.status_sev.as_ref().map(|x| x.0),
            Some(Severity::Warning)
        );
    }

    #[test]
    fn move_pick_first_one_undo_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let id = ed.walls[0].id;
        ed.selection = vec![Sel::Wall(id)];
        let mut t = ModTool::new(Op::Move, &ed.selection);
        assert!(!t.selecting);
        assert_eq!(t.click(&mut ed, v2(0.0, 0.0)), Out::Nothing);
        assert_eq!(t.click(&mut ed, v2(1.0, 2.0)), Out::Exit);
        assert!(near(ends(&ed, id).0, v2(1.0, 2.0)));
        ed.undo();
        assert!(near(ends(&ed, id).0, v2(0.0, 0.0)));
        ed.redo();
        assert!(near(ends(&ed, id).0, v2(1.0, 2.0)));
    }

    #[test]
    fn copy_tool_first_multiple_and_typed_distance() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let mut t = ModTool::new(Op::Copy, &[]);
        assert!(t.selecting && t.step() == "select");
        assert!(matches!(t.enter(&mut ed), Out::Refused(_)));
        t.click(&mut ed, v2(2.0, 0.0));
        assert_eq!(t.targets.len(), 1);
        t.enter(&mut ed);
        t.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(t.click(&mut ed, v2(0.0, 1.0)), Out::Done);
        // input 2000 toward the cursor direction (up) from the base
        t.hover(&ed, v2(0.0, 5.0));
        "2000".chars().for_each(|c| t.char(c));
        assert_eq!(t.enter(&mut ed), Out::Done);
        assert_eq!(ed.walls.len(), 3);
        assert!(ed.walls.iter().any(|w| near(w.a, v2(0.0, 2.0))));
        ed.undo();
        assert_eq!(ed.walls.len(), 2);
    }

    #[test]
    fn move_points_snap_to_wall_ends() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0)), ((10.0, 3.0), (15.0, 3.0))]);
        let id = ed.walls[0].id;
        ed.selection = vec![Sel::Wall(id)];
        let mut t = ModTool::new(Op::Move, &ed.selection);
        assert_eq!(t.click_snapped(&mut ed, v2(0.004, 0.004)), Out::Nothing);
        assert_eq!(t.pts[0], v2(0.0, 0.0));
        t.hover(&ed, v2(9.996, 3.004));
        assert_eq!(t.snap().unwrap().kind, crate::snap::SnapKind::Endpoint);
        assert_eq!(t.click_snapped(&mut ed, v2(9.996, 3.004)), Out::Exit);
        let (a, b) = ends(&ed, id);
        assert!(near(a, v2(10.0, 3.0)) && near(b, v2(15.0, 3.0)));
    }

    #[test]
    fn rotate_base_snaps_to_a_midpoint() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((10.0, 0.0), (10.0, 6.0))]);
        ed.selection = vec![Sel::Wall(ed.walls[0].id)];
        let mut t = ModTool::new(Op::Rotate, &ed.selection);
        t.hover(&ed, v2(10.01, 3.02));
        assert_eq!(t.snap().unwrap().kind, crate::snap::SnapKind::Midpoint);
        assert_eq!(t.click_snapped(&mut ed, v2(10.01, 3.02)), Out::Nothing);
        assert_eq!(t.pts[1], v2(10.0, 3.0));
    }

    #[test]
    fn tab_cycles_modify_snaps() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0)), ((5.05, 0.0), (8.0, 0.0))]);
        ed.selection = vec![Sel::Wall(ed.walls[0].id)];
        let mut t = ModTool::new(Op::Move, &ed.selection);
        t.hover(&ed, v2(5.02, 0.01));
        let n = t.snaps.len();
        assert!(n > 2);
        let first = t.cursor;
        t.tab();
        assert_eq!(t.snap_idx, 1);
        assert_eq!(t.cursor, t.snaps[1].p);
        assert_ne!(t.cursor, first);
        for _ in 1..n {
            t.tab();
        }
        assert_eq!((t.snap_idx, t.cursor), (0, first));
    }

    #[test]
    fn rotate_default_center_with_rays_and_typed_angle() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let id = ed.walls[0].id;
        ed.selection = vec![Sel::Wall(id)];
        let mut t = ModTool::new(Op::Rotate, &ed.selection);
        t.hover(&ed, v2(3.0, 0.0));
        assert_eq!(t.pts.len(), 1, "frame centre by default");
        assert!((t.pts[0].x - 2.0).abs() < 1e-6);
        assert_eq!(t.click(&mut ed, v2(4.0, 0.0)), Out::Nothing);
        assert_eq!(t.step(), "second");
        "90".chars().for_each(|c| t.char(c));
        assert_eq!(t.enter(&mut ed), Out::Exit);
        let (a, b) = ends(&ed, id);
        assert!((a.x - 2.0).abs() < 1e-6 && (b.x - 2.0).abs() < 1e-6);
        assert!(((a - b).len() - 4.0).abs() < 1e-6);
    }

    #[test]
    fn scale_tool_typed_factor_one_undo() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let id = ed.walls[0].id;
        ed.selection = vec![Sel::Wall(id)];
        let steps = ed.undo_len();
        let mut t = ModTool::new(Op::Scale, &ed.selection);
        assert!(!t.selecting);
        assert_eq!(t.step(), "first");
        assert_eq!(t.click(&mut ed, v2(0.0, 0.0)), Out::Nothing);
        assert_eq!(t.step(), "second");
        // a zero or negative factor is refused with the reason and nothing changes
        let bad = Out::Error(crate::tr("scl.bad_factor", &[]));
        for text in ["0", "-2"] {
            text.chars().for_each(|c| t.char(c));
            assert_eq!(t.enter(&mut ed), bad);
            assert_eq!(ed.undo_len(), steps);
        }
        assert!(near(ends(&ed, id).1, v2(4.0, 0.0)));
        "2,5".chars().for_each(|c| t.char(c));
        assert_eq!(t.enter(&mut ed), Out::Exit);
        let (a, b) = ends(&ed, id);
        assert!(near(a, v2(0.0, 0.0)) && near(b, v2(10.0, 0.0)), "{a:?} {b:?}");
        assert_eq!(ed.undo_len(), steps + 1, "one action, one undo step");
        ed.undo();
        assert!(near(ends(&ed, id).1, v2(4.0, 0.0)));
        // clicks: base, reference length 2, new length 3 give a factor of 1.5
        let mut t = ModTool::new(Op::Scale, &ed.selection);
        assert_eq!(t.click(&mut ed, v2(0.0, 0.0)), Out::Nothing);
        assert_eq!(
            t.click(&mut ed, v2(0.0, 0.0)),
            Out::Error(crate::tr("scl.zero_ref", &[]))
        );
        assert_eq!(t.click(&mut ed, v2(2.0, 0.0)), Out::Nothing);
        assert_eq!(t.step(), "third");
        t.hover(&ed, v2(0.0, 3.0));
        let ghost = t.xf(&ed).expect("preview");
        assert!(near(ghost(v2(4.0, 0.0)), v2(6.0, 0.0)));
        assert_eq!(t.click(&mut ed, v2(0.0, 3.0)), Out::Exit);
        assert!(near(ends(&ed, id).1, v2(6.0, 0.0)));
        assert_eq!(ed.undo_len(), steps + 1);
        // the copy option keeps the original and adds a scaled copy in one step
        ed.undo();
        let mut t = ModTool::new(Op::Scale, &ed.selection);
        t.opts.copy = true;
        t.click(&mut ed, v2(0.0, 2.0));
        "0.5".chars().for_each(|c| t.char(c));
        assert_eq!(t.enter(&mut ed), Out::Exit);
        assert_eq!(ed.walls.len(), 2);
        assert!(near(ends(&ed, id).1, v2(4.0, 0.0)));
        assert!(ed.walls.iter().any(|w| near(w.a, v2(0.0, 1.0)) && near(w.b, v2(2.0, 1.0))));
        assert_eq!(ed.undo_len(), steps + 1);
    }

    /// Palette contract: the command is registered, has a handler, a label, a description and
    /// every hint in both languages.
    #[test]
    fn scale_command_in_palette() {
        let a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        assert!(a.sh.reg.get("mod.scale").is_some());
        assert!(a.handlers.contains_key("mod.scale"));
        assert_eq!(Op::Scale.command(), "mod.scale");
        for lang in [ddc_ui::Lang::Ru, ddc_ui::Lang::En] {
            let c = ddc_ui::Catalog::new(lang);
            for k in [
                "cmd.mod.scale",
                "cmd.mod.scale.desc",
                "hint.scale.select",
                "hint.scale.first",
                "hint.scale.second",
                "hint.scale.third",
                "scl.bad_factor",
                "scl.zero_ref",
            ] {
                assert!(c.table(lang).contains_key(k), "{k}");
            }
        }
    }

    #[test]
    fn mirror_draw_copy_and_mirror_pick_axis() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 1.0), (4.0, 1.0)), ((-1.0, 0.0), (5.0, 0.0))],
        );
        let id = ed.walls[0].id;
        ed.selection = vec![Sel::Wall(id)];
        let mut t = ModTool::new(Op::MirrorDraw, &ed.selection);
        assert!(t.opts.copy);
        t.click(&mut ed, v2(0.0, 3.0));
        assert_eq!(t.click(&mut ed, v2(4.0, 3.0)), Out::Exit);
        assert!(ed
            .walls
            .iter()
            .any(|w| near(w.a, v2(0.0, 5.0)) || near(w.b, v2(0.0, 5.0))));
        let mut t = ModTool::new(Op::Mirror, &[Sel::Wall(id)]);
        t.opts.copy = false;
        assert_eq!(t.click(&mut ed, v2(4.5, 0.0)), Out::Exit);
        let (a, _) = ends(&ed, id);
        assert!((a.y + 1.0).abs() < 1e-6);
    }

    /// Mirror takes two clicked points as the axis when the first click is off any wall or line.
    #[test]
    fn mirror_takes_two_points_off_any_wall() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 1.0), (4.0, 1.0))]);
        let id = ed.walls[0].id;
        let mut t = ModTool::new(Op::Mirror, &[Sel::Wall(id)]);
        t.opts.copy = false;
        assert_eq!(t.click(&mut ed, v2(0.0, 3.0)), Out::Nothing);
        assert_eq!(t.step(), "second");
        t.hover(&ed, v2(4.0, 3.0));
        assert!(t.xf(&ed).is_some(), "the ghost follows the second point");
        assert_eq!(t.click(&mut ed, v2(4.0, 3.0)), Out::Exit);
        let (a, _) = ends(&ed, id);
        assert!((a.y - 5.0).abs() < 1e-6, "{a:?}");
    }

    #[test]
    fn array_linear_and_radial_counter() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (0.0, 2.0))]);
        let id = ed.walls[0].id;
        let mut t = ModTool::new(Op::Array, &[Sel::Wall(id)]);
        "5".chars().for_each(|c| t.char(c));
        t.enter(&mut ed);
        assert_eq!(t.opts.count, 5);
        t.opts.to_last = true;
        t.click(&mut ed, v2(0.0, 0.0));
        t.hover(&ed, v2(8.0, 0.0));
        assert_eq!(t.array_xfs(&ed).len(), 4);
        assert_eq!(t.click(&mut ed, v2(8.0, 0.0)), Out::Exit);
        assert_eq!(ed.walls.len(), 5);
        assert!(ed.walls.iter().any(|w| near(w.a, v2(2.0, 0.0))));
        ed.undo();
        assert_eq!(ed.walls.len(), 1);
        let mut t = ModTool::new(Op::Array, &[Sel::Wall(id)]);
        t.opts.radial = true;
        t.opts.count = 4;
        assert_eq!(t.step(), "center");
        t.click(&mut ed, v2(0.0, -1.0));
        t.click(&mut ed, v2(1.0, -1.0));
        assert_eq!(t.click(&mut ed, v2(0.0, 0.0)), Out::Exit);
        assert_eq!(ed.walls.len(), 4);
    }

    /// 100 walls three times are 200 copies: written by the worker, one undo step, or none at all.
    #[test]
    fn a_long_array_runs_behind_the_card_and_can_be_cancelled() {
        use crate::ai::apply_job;
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        a.ed.commit_walls((0..100).map(|k| (v2(0.0, f64::from(k)), v2(3.0, f64::from(k)))).collect());
        let ids: Vec<Sel> = a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        assert_eq!(ids.len(), 100);
        a.ed.bg = true;
        let steps = a.ed.undo_len();
        for (cancel, want) in [(true, 100), (false, 300)] {
            let (go, wait) = std::sync::mpsc::channel();
            apply_job::HOLD.with(|h| *h.borrow_mut() = Some(wait));
            let mut t = ModTool::new(Op::Array, &ids);
            t.opts.count = 3;
            t.click(&mut a.ed, v2(0.0, 0.0));
            // the tool ends when the write is in, not before: Cancel leaves it as it was
            assert_eq!(t.click(&mut a.ed, v2(10.0, 0.0)), Out::Nothing);
            assert_eq!(a.ed.walls.len(), 100, "nothing is written in the frame of the click");
            assert!(apply_job::step(&mut a).is_some());
            if cancel {
                apply_job::cancel();
            }
            go.send(()).unwrap();
            let t0 = web_time::Instant::now();
            while apply_job::step(&mut a).is_some() {
                assert!(t0.elapsed().as_secs() < 60, "the array did not come back");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let n: i64 = a.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
            assert_eq!((n, a.ed.undo_len()), (want, steps + usize::from(!cancel)));
            assert_eq!(a.ed.status == Some(crate::tr("job.cancelled", &[])), cancel, "{:?}", a.ed.status);
        }
    }

    /// A copy the worker writes is not laid a second time on itself, by the same tool or a new one.
    #[test]
    fn a_queued_copy_is_not_laid_twice() {
        use crate::ai::apply_job;
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        a.ed.commit_walls((0..200).map(|k| (v2(0.0, f64::from(k)), v2(3.0, f64::from(k)))).collect());
        let ids: Vec<Sel> = a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        assert_eq!(ids.len(), 200);
        a.ed.bg = true;
        let steps = a.ed.undo_len();
        let mut t = ModTool::new(Op::Copy, &ids);
        t.opts.multiple = true;
        t.click(&mut a.ed, v2(0.0, 0.0));
        let mut new = t.clone();
        for (round, x, want, done) in [(0, 10.0, 400, 1), (1, 10.0, 400, 1), (2, 10.0, 400, 1), (3, 20.0, 600, 2)] {
            let t = if round == 2 { &mut new } else { &mut t };
            assert_eq!(t.click(&mut a.ed, v2(x, 0.0)), Out::Done);
            assert!(apply_job::busy());
            let t0 = web_time::Instant::now();
            while apply_job::step(&mut a).is_some() {
                assert!(t0.elapsed().as_secs() < 60, "the copy did not come back");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let n: i64 = a.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
            assert_eq!((n, a.ed.undo_len()), (want, steps + done), "{round}: {:?}", a.ed.status);
            assert_eq!(a.ed.status == Some(already_there()), round == 1 || round == 2, "{round}: {:?}", a.ed.status);
        }
    }

    /// Another edit between two equal copies: the second is refused, and the point can be given anew.
    #[test]
    fn a_copy_onto_the_same_wall_is_refused_after_another_edit_too() {
        let (mut ed, _, mut t) = one_wall(Op::Copy);
        t.opts.multiple = true;
        t.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Done);
        walls(&mut ed, &[((20.0, 0.0), (24.0, 0.0))]);
        let (n, steps) = (ed.walls.len(), ed.undo_len());
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Refused(already_there()));
        assert_eq!((ed.walls.len(), ed.undo_len()), (n, steps));
        assert_eq!(t.click(&mut ed, v2(0.0, 3.0)), Out::Done, "the first point is kept");
        assert_eq!((ed.walls.len(), ed.undo_len()), (n + 1, steps + 1));
    }

    /// A wall goes with its note: both are looked for where the copy goes, and both are one undo step.
    #[test]
    fn a_copy_with_a_note_is_not_laid_on_itself() {
        let (mut ed, _, mut t) = one_wall(Op::Copy);
        let shape = ddc_model::AnnoShape::Line { pts: vec![(0.0, 0.5), (1.0, 0.5)], closed: false };
        let a = ed.model.add_anno(ddc_model::AnnoView::Plan(ed.level), &shape, None, None).unwrap();
        ed.reload().unwrap();
        let notes = |ed: &Editor| -> Vec<i64> {
            let mut st = ed.model.sql().prepare("SELECT id FROM anno ORDER BY id").unwrap();
            let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
            v
        };
        t.targets.push(Sel::Anno(a));
        t.opts.multiple = true;
        let steps = ed.undo_len();
        t.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Done);
        assert_eq!((ed.walls.len(), notes(&ed).len(), ed.undo_len()), (2, 2, steps + 1));
        walls(&mut ed, &[((20.0, 0.0), (24.0, 0.0))]);
        let steps = ed.undo_len();
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Refused(already_there()));
        assert_eq!((ed.walls.len(), notes(&ed).len(), ed.undo_len()), (3, 2, steps));
        // the note alone
        let mut alone = ModTool::new(Op::Copy, &[Sel::Anno(a)]);
        alone.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(alone.click(&mut ed, v2(0.0, 2.0)), Out::Refused(already_there()));
        // without its note the copy is not all there
        let last = notes(&ed)[1];
        ed.run_op(op_fn(move |m| m.delete_annos(&[last]))).unwrap();
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Done);
        assert_eq!((ed.walls.len(), notes(&ed).len()), (4, 2));
        ed.undo();
        assert_eq!((ed.walls.len(), notes(&ed).len()), (3, 1), "one undo step");
    }

    /// A write on the worker refused for its taken place has made nothing: Enter does not end the tool.
    #[test]
    fn a_taken_place_told_by_the_worker_is_no_copy() {
        let (mut ed, _, mut t) = one_wall(Op::Copy);
        t.opts.multiple = true;
        t.click(&mut ed, v2(0.0, 0.0));
        let taken = || ddc_model::Error::Invalid("clip.why.taken".into());
        assert!(crate::clip_tools::is_taken(&taken()));
        for (r, out, made, pts) in [(Err(taken()), Out::Nothing, false, 1), (Ok(()), Out::Done, true, 1), (Err(taken()), Out::Nothing, true, 1)] {
            let (then, came) = t.after_job(true);
            then(&mut ed, r);
            assert_eq!(t.sent(&came, true), out);
            assert_eq!((t.made, t.pts.len()), (made, pts), "{out:?}");
        }
        let (then, came) = t.after_job(true);
        then(&mut ed, Err(ddc_model::Error::Cancelled));
        assert_eq!((t.sent(&came, true), t.pts.len()), (Out::Nothing, 0), "a failed one starts anew");
    }

    /// The same through the worker: the place was taken, so the tool has made nothing yet.
    #[test]
    fn a_queued_copy_onto_a_taken_place_is_not_made() {
        use crate::ai::apply_job;
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        let row = |x: f64| (0..200).map(|k| (v2(x, f64::from(k)), v2(x + 3.0, f64::from(k)))).collect::<Vec<_>>();
        a.ed.commit_walls(row(0.0));
        let ids: Vec<Sel> = a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        a.ed.bg = true;
        let mut first = ModTool::new(Op::Copy, &ids);
        first.opts.multiple = true;
        let mut t = first.clone();
        for t in [&mut first, &mut t] {
            t.click(&mut a.ed, v2(0.0, 0.0));
            t.click(&mut a.ed, v2(10.0, 0.0));
            apply_job::settle(&mut a);
        }
        assert_eq!(a.ed.status, Some(already_there()));
        assert!(!t.made, "nothing was made");
    }

    /// Space held is the key of a pan: Distribute changes its rule when it is let go.
    #[test]
    fn distribute_waits_for_the_tap_of_space() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        assert!(a.run("mod.distribute"));
        let ctx = egui::Context::default();
        let equal = |a: &EditorApp| a.plan.b.dist.as_ref().unwrap().equal;
        let was = equal(&a);
        for (pressed, want) in [(true, was), (false, !was)] {
            let key = egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            let _ = ctx.run(egui::RawInput { events: vec![key], ..Default::default() }, |c| {
                egui::CentralPanel::default().show(c, |ui| a.plan.b.keys(ui, &mut a.ed));
            });
            assert_eq!(equal(&a), want, "pressed: {pressed}");
        }
    }

    #[test]
    fn tr4_parallel_message() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
        let mut t = ModTool::new(Op::Extend, &[]);
        t.click(&mut ed, v2(2.0, 0.0));
        assert!(matches!(t.click(&mut ed, v2(2.0, 2.0)), Out::Error(_)));
        assert_eq!(t.step(), "target");
    }

    /// Three walls go to one boundary picked once; each is an undo step, Enter ends the tool.
    #[test]
    fn several_walls_are_extended_to_one_boundary() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((6.0, -1.0), (6.0, 9.0)), ((0.0, 0.0), (4.0, 0.0)), ((0.0, 4.0), (5.0, 4.0)), ((0.0, 8.0), (8.0, 8.0))],
        );
        let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
        let steps = ed.undo_len();
        let mut t = ModTool::new(Op::Extend, &[]);
        assert_eq!(t.click(&mut ed, v2(6.0, 2.0)), Out::Nothing);
        for (k, y) in [(1, 0.0), (2, 4.0), (3, 8.0)] {
            assert_eq!(t.click(&mut ed, v2(2.0, y)), Out::Done, "{k}");
            assert_eq!(t.step(), "target");
            let (a, b) = ends(&ed, ids[k]);
            assert!(near(a, v2(0.0, y)) && near(b, v2(6.0, y)), "{k}: {a:?} {b:?}");
            assert_eq!(ed.undo_len(), steps + k);
        }
        assert!(near(ends(&ed, ids[0]).0, v2(6.0, -1.0)) && near(ends(&ed, ids[0]).1, v2(6.0, 9.0)));
        let mut other = t.clone();
        assert_eq!(other.escape(), Out::Nothing);
        assert_eq!(other.step(), "boundary");
        assert_eq!(t.enter(&mut ed), Out::Exit);
        // the boundary is gone: the next click picks a new one
        let mut t = ModTool::new(Op::Extend, &[]);
        t.click(&mut ed, v2(6.0, 2.0));
        ed.selection = vec![Sel::Wall(ids[0])];
        ed.delete_selection();
        assert_eq!(t.click(&mut ed, v2(2.0, 0.0)), Out::Nothing);
        assert_eq!(t.walls, vec![ids[1]]);
    }

    /// Two crossing walls: the picture before the second click is what the click makes.
    #[test]
    fn trim_and_extend_show_the_walls_before_the_click() {
        for (op, want) in [
            (Op::Trim, vec![(v2(0.0, 0.0), v2(5.0, 0.0)), (v2(5.0, 0.0), v2(5.0, 4.0))]),
            (Op::Extend, vec![(v2(5.0, 0.0), v2(5.0, 4.0))]),
        ] {
            let mut ed = Editor::new_in_memory().unwrap();
            walls(&mut ed, &[((0.0, 0.0), (8.0, 0.0)), ((5.0, -2.0), (5.0, 4.0))]);
            let ids = [ed.walls[0].id, ed.walls[1].id];
            let mut t = ModTool::new(op, &[]);
            t.cursor = v2(2.0, 0.0);
            assert!(t.guides(&ed).is_empty(), "{op:?}: nothing picked yet");
            assert_eq!(t.click(&mut ed, v2(2.0, 0.0)), Out::Nothing);
            t.cursor = v2(5.0, 3.0);
            let seen = t.guides(&ed);
            assert_eq!(seen.len(), want.len(), "{op:?}: {seen:?}");
            assert_eq!(t.click(&mut ed, v2(5.0, 3.0)), Out::Done);
            let made = &ids[ids.len() - want.len()..];
            for ((s, w), &id) in seen.iter().zip(&want).zip(made) {
                assert!(near(s.0, w.0) && near(s.1, w.1), "{op:?}: {s:?}");
                assert!(near(ends(&ed, id).0, w.0) && near(ends(&ed, id).1, w.1), "{op:?}: {:?}", ends(&ed, id));
            }
        }
    }

    /// A curved wall is cut along its circle, and the picture before the click shows it.
    #[test]
    fn a_curved_wall_is_trimmed_as_it_was_shown() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (id, ax) = arc_wall(&mut ed);
        walls(&mut ed, &[((2.0, -3.0), (2.0, 3.0))]);
        let (p, steps) = (ax.point_at(ax.length() * 0.8), ed.undo_len());
        for op in [Op::Extend, Op::Trim] {
            let mut t = ModTool::new(op, &[]);
            assert_eq!(t.click(&mut ed, v2(2.0, 2.0)), Out::Nothing, "{op:?}");
            t.cursor = p;
            let seen = t.guides(&ed);
            let arc: Vec<_> = seen.iter().filter(|s| ((s.0 - v2(2.0, 1.5)).len() - 2.5).abs() < 1e-6).collect();
            assert!(arc.len() >= 32, "{op:?}: {seen:?}");
            assert!(seen.iter().any(|s| near(s.0, v2(2.0, -1.0))), "{op:?}: {seen:?}");
            assert!(seen.iter().any(|s| near(s.1, v2(4.0, 0.0))), "{op:?}: {seen:?}");
            assert_eq!(t.click(&mut ed, p), Out::Done, "{op:?}");
            assert!(near(ends(&ed, id).0, v2(2.0, -1.0)) && near(ends(&ed, id).1, v2(4.0, 0.0)), "{op:?}: {:?}", ends(&ed, id));
            assert_eq!(ed.undo_len(), steps + 1, "{op:?}");
            ed.undo();
            assert!(near(ends(&ed, id).0, v2(0.0, 0.0)), "{op:?}");
        }
    }

    #[test]
    fn offset_trim_extend_split_align() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[((0.0, 0.0), (4.0, 0.0)), ((5.0, 1.0), (5.0, 4.0))],
        );
        let (w1, w2) = (ed.walls[0].id, ed.walls[1].id);
        // offset: 1 m to the left (up)
        let mut t = ModTool::new(Op::Offset, &[]);
        t.opts.dist = 1.0;
        assert_eq!(t.click(&mut ed, v2(2.0, 0.05)), Out::Done);
        assert!(ed.walls.iter().any(|w| near(w.a, v2(0.0, 1.0))));
        ed.undo();
        // trim to corner: the ends meet at (5, 0)
        let mut t = ModTool::new(Op::Trim, &[]);
        assert_eq!(t.step(), "first");
        t.click(&mut ed, v2(2.0, 0.0));
        assert_eq!(t.click(&mut ed, v2(5.0, 2.0)), Out::Done);
        assert!(near(ends(&ed, w1).1, v2(5.0, 0.0)));
        assert!(near(ends(&ed, w2).0, v2(5.0, 0.0)));
        ed.undo();
        // extend to boundary
        let mut t = ModTool::new(Op::Extend, &[]);
        t.click(&mut ed, v2(5.0, 2.0));
        assert_eq!(t.step(), "target");
        assert_eq!(t.click(&mut ed, v2(2.0, 0.0)), Out::Done);
        assert!(near(ends(&ed, w1).1, v2(5.0, 0.0)));
        ed.undo();
        // split at distance 1000 from the nearer end
        let mut t = ModTool::new(Op::Split, &[]);
        "1000".chars().for_each(|c| t.char(c));
        assert_eq!(t.click(&mut ed, v2(0.5, 0.0)), Out::Done);
        assert_eq!(ed.walls.len(), 3);
        assert!(near(ends(&ed, w1).1, v2(1.0, 0.0)));
        ed.undo();
        assert_eq!(ed.walls.len(), 2);
        // split into 4 equal parts: the number is the count, a click is the wall, one undo step
        let mut t = ModTool::new(Op::Split, &[]);
        t.opts.parts = 2;
        assert_eq!(t.step(), "parts");
        "4".chars().for_each(|c| t.char(c));
        assert_eq!(t.enter(&mut ed), Out::Nothing);
        assert_eq!(t.opts.parts, 4);
        "1".chars().for_each(|c| t.char(c));
        assert!(matches!(t.enter(&mut ed), Out::Refused(_)));
        assert_eq!(t.opts.parts, 4);
        assert_eq!(t.click(&mut ed, v2(0.5, 0.0)), Out::Done);
        assert_eq!(ed.walls.len(), 5);
        ed.undo();
        assert_eq!(ed.walls.len(), 2);
        // align: wall 2 to the axis x = 6 (the reference is a new parallel wall)
        walls(&mut ed, &[((6.0, 0.0), (6.0, 5.0))]);
        let mut t = ModTool::new(Op::Align, &[]);
        t.click(&mut ed, v2(6.0, 2.5));
        assert_eq!(t.click(&mut ed, v2(5.0, 2.0)), Out::Done);
        assert!((ends(&ed, w2).0.x - 6.0).abs() < 1e-6);
    }

    #[test]
    fn escape_twice_and_model_error_keeps_state() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let id = ed.walls[0].id;
        let mut t = ModTool::new(Op::Move, &[Sel::Wall(id)]);
        t.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(t.escape(), Out::Nothing);
        assert!(t.pts.is_empty());
        assert_eq!(t.escape(), Out::Exit);
        // does mirroring over the wall itself give an empty/degenerate result? the axis has zero length
        let mut t = ModTool::new(Op::MirrorDraw, &[Sel::Wall(id)]);
        t.click(&mut ed, v2(1.0, 1.0));
        assert!(matches!(t.click(&mut ed, v2(1.0, 1.0)), Out::Refused(_)));
        assert!(!ed.can_redo());
        // orthogonal constraint
        let mut t = ModTool::new(Op::Move, &[Sel::Wall(id)]);
        t.opts.constrain = true;
        t.click(&mut ed, v2(0.0, 0.0));
        t.hover(&ed, v2(3.0, 0.4));
        assert!(near(t.cursor, v2(3.0, 0.0)));
    }

    /// An 8x5 room with a partition, a door and a window.
    fn scene(ed: &mut Editor) {
        walls(
            ed,
            &[
                ((0.0, 0.0), (8.0, 0.0)),
                ((8.0, 0.0), (8.0, 5.0)),
                ((8.0, 5.0), (0.0, 5.0)),
                ((0.0, 5.0), (0.0, 0.0)),
                ((4.0, 0.0), (4.0, 5.0)),
            ],
        );
        let (s, n) = (ed.walls[0].id, ed.walls[2].id);
        let op = |along: f64, w: f64, h: f64, sill: f64, kind: &str| ddc_model::OpeningSpec {
            along,
            width: w,
            sill,
            height: h,
            kind: kind.into(),
        };
        ed.model
            .add_opening(s, &op(1.2, 0.9, 2.1, 0.0, "door"))
            .unwrap();
        ed.model
            .add_opening(n, &op(2.0, 1.5, 1.5, 0.9, "window"))
            .unwrap();
        ed.reload().unwrap();
    }

    fn render(
        rs: &crate::RenderState,
        app: &mut EditorApp,
        size: (u32, u32),
    ) -> Vec<u8> {
        let ctx = egui::Context::default();
        crate::shot::frame(rs, &ctx, size, 1.0, 8, None, |c, _| app.ui(c, Some(rs)))
    }

    /// World to plan screen by the last frame rectangle.
    fn scr(app: &EditorApp, p: V2) -> Pos2 {
        let (c, pv) = (app.plan.b.rect.unwrap().center(), &app.plan);
        Pos2::new(
            c.x + ((p.x - pv.center.x) * pv.scale) as f32,
            c.y - ((p.y - pv.center.y) * pv.scale) as f32,
        )
    }

    /// Acceptance snapshots B1-B6 (light+dark) in docs/design/shots/tools/.
    /// `cargo test -p ddc-app shots_b -- --ignored`
    #[test]
    #[ignore]
    fn shots_b() {
        let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
            .expect("graphics adapter");
        let rs = crate::shot::render_state(pick).unwrap();
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/shots/tools");
        std::fs::create_dir_all(&dir).unwrap();
        let size = (1440u32, 900u32);
        for theme in ["light", "dark"] {
            for id in ["B1", "B2", "B3", "B4", "B5", "B6"] {
                let mut ed = Editor::new_in_memory().unwrap();
                scene(&mut ed);
                ed.status = None;
                ed.set_mode(crate::wall_tool::Mode::Select);
                let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
                app.prefs.theme = theme.into();
                app.plan.fit(&app.ed);
                render(&rs, &mut app, size); // layout: the plan rectangle
                let w = |app: &EditorApp, i: usize| app.ed.walls[i].id;
                let px = match id {
                    "B1" => {
                        // left: a window (fully inside only), right: a crossing (touch)
                        let mut halves = vec![];
                        for (a, b) in [(v2(-0.6, -0.6), v2(4.4, 5.6)), (v2(8.6, 2.4), v2(3.6, 5.6))]
                        {
                            let (sa, sb) = (scr(&app, a), scr(&app, b));
                            app.plan.b.drag = Some((sa, a, sb, b));
                            halves.push(render(&rs, &mut app, size));
                        }
                        let row = size.0 as usize * 4;
                        let mut out = halves[0].clone();
                        for y in 0..size.1 as usize {
                            let r = y * row;
                            out[r + row / 2..r + row]
                                .copy_from_slice(&halves[1][r + row / 2..r + row]);
                        }
                        out
                    }
                    "B2" => {
                        let at = v2(1.65, 0.0);
                        let ed = &app.ed;
                        app.plan.b.cycle.next(ed, at, 0.1, |_| true);
                        let c = app
                            .plan
                            .b
                            .cycle
                            .next(ed, at, 0.1, |_| true)
                            .unwrap()
                            .to_vec();
                        app.ed.selection = c;
                        render(&rs, &mut app, size)
                    }
                    "B3" => {
                        app.ed.selection = vec![Sel::Wall(w(&app, 4))];
                        h_rotate(&mut app);
                        let t = modify::tool_mut(&mut app.ed).unwrap();
                        t.pts = vec![v2(4.0, 2.5), v2(4.0, 5.0)];
                        t.cursor = v2(2.4, 4.4);
                        render(&rs, &mut app, size)
                    }
                    "B4" => {
                        app.ed.selection = vec![Sel::Wall(w(&app, 4))];
                        h_array(&mut app);
                        let t = modify::tool_mut(&mut app.ed).unwrap();
                        t.opts.count = 4;
                        t.opts.to_last = true;
                        t.pts = vec![v2(4.0, 2.5)];
                        t.cursor = v2(7.0, 2.5);
                        render(&rs, &mut app, size)
                    }
                    "B5" => {
                        app.ed.selection = vec![Sel::Wall(w(&app, 0)), Sel::Wall(w(&app, 4))];
                        h_isolate(&mut app);
                        app.ed.selection.clear();
                        render(&rs, &mut app, size)
                    }
                    _ => {
                        h_dim(&mut app);
                        let d = app.plan.b.dim.as_mut().unwrap();
                        d.attach = dims::Attach::Axis;
                        for x in [0.0, 4.0, 8.0] {
                            let o = d.click(&mut app.ed, v2(x, 0.4), 0.1);
                            assert!(matches!(o, DimOut::Nothing));
                        }
                        assert!(matches!(
                            d.click(&mut app.ed, v2(4.0, -1.0), 0.1),
                            DimOut::Done(2)
                        ));
                        // a second chain in progress: preview through the cursor
                        for y in [0.0, 5.0] {
                            d.click(
                                &mut app.ed,
                                v2(8.0, y + if y > 0.0 { -0.4 } else { 0.4 }),
                                0.1,
                            );
                        }
                        d.cursor = v2(9.2, 2.5);
                        app.ed.status = None;
                        render(&rs, &mut app, size)
                    }
                };
                let out = dir.join(format!("{id}-{theme}.png"));
                crate::shot::save_png(&out, size, &px).unwrap();
            }
        }
    }

    /// Snapshots of distribution, tags and auto dimensions (light+dark) in docs/design/shots/annot/.
    /// `cargo test -p ddc-app shots_annot -- --ignored`
    #[test]
    #[ignore]
    fn shots_annot() {
        let (pick, desc) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
            .expect("graphics adapter");
        let rs = crate::shot::render_state(pick).unwrap();
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/shots/annot");
        std::fs::create_dir_all(&dir).unwrap();
        let size = (1440u32, 900u32);
        for theme in ["light", "dark"] {
            for id in ["A1", "A2", "A3", "A4"] {
                let mut ed = Editor::new_in_memory().unwrap();
                scene(&mut ed);
                let s = ed.walls[0].id;
                // a window on the south wall: a distribution slot on it is a conflict
                ed.model
                    .add_opening(
                        s,
                        &ddc_model::OpeningSpec {
                            along: 5.4,
                            width: 1.2,
                            sill: 0.9,
                            height: 1.5,
                            kind: "window".into(),
                        },
                    )
                    .unwrap();
                ed.model
                    .add_room(&ddc_model::RoomSpec {
                        level: ed.level,
                        name: "\u{41a}\u{430}\u{431}\u{438}\u{43d}\u{435}\u{442}".into(),
                        number: "101".into(),
                        point: (2.0, 2.5),
                        height: 3.0,
                    })
                    .unwrap();
                ed.reload().unwrap();
                ed.status = None;
                ed.set_mode(crate::wall_tool::Mode::Select);
                let door = ed
                    .openings
                    .iter()
                    .find(|o| o.kind == crate::opening_tool::Kind::Door)
                    .unwrap()
                    .id;
                let mut app = EditorApp::new(ed, Some(&rs), desc.clone());
                app.prefs.theme = theme.into();
                app.plan.fit(&app.ed);
                render(&rs, &mut app, size);
                let px = match id {
                    "A1" => {
                        app.ed.selection = vec![Sel::Opening(door)];
                        h_distribute(&mut app);
                        let d = app.plan.b.dist.as_mut().unwrap();
                        d.margin = 0.4;
                        d.input = "4".into();
                        render(&rs, &mut app, size)
                    }
                    "A2" => {
                        app.ed.selection = vec![Sel::Opening(door)];
                        h_distribute(&mut app);
                        let d = app.plan.b.dist.as_mut().unwrap();
                        d.n = 3;
                        d.margin = 0.4;
                        let o = d.commit(&mut app.ed);
                        assert!(matches!(o, DistOut::Done(_)));
                        app.plan.b.dist = None;
                        let lv = app.ed.level;
                        let cats = [
                            ddc_model::TagCat::Door,
                            ddc_model::TagCat::Window,
                            ddc_model::TagCat::Room,
                        ];
                        app.ed.model.tag_all(lv, &cats, true).unwrap();
                        app.ed.reload().unwrap();
                        h_number(&mut app);
                        let a = app.plan.b.ann.as_mut().unwrap();
                        a.next = "\u{414}1".into();
                        let doors: Vec<V2> = {
                            let ed = &app.ed;
                            let w = &ed.walls[0];
                            let mut v: Vec<_> = ed
                                .openings
                                .iter()
                                .filter(|o| {
                                    o.wall == w.id && o.kind == crate::opening_tool::Kind::Door
                                })
                                .map(|o| v2(o.along + o.width / 2.0, 0.0))
                                .collect();
                            v.sort_by(|a, b| a.x.total_cmp(&b.x));
                            v
                        };
                        for p in &doors[..2] {
                            let o = a.click(&mut app.ed, *p, 0.1);
                            assert!(matches!(o, AnnOut::Done(_)));
                        }
                        a.cursor = doors[2];
                        app.ed.selection.clear();
                        app.ed.status = None;
                        render(&rs, &mut app, size)
                    }
                    "A3" => {
                        h_tag_all(&mut app);
                        render(&rs, &mut app, size);
                        render(&rs, &mut app, size)
                    }
                    _ => {
                        app.ed
                            .model
                            .add_grid(&ddc_model::GridSpec::line("A", (2.0, -3.0), (2.0, 7.0)))
                            .unwrap();
                        app.ed.reload().unwrap();
                        app.ed.selection = vec![Sel::Wall(s)];
                        h_dim_auto(&mut app);
                        app.ed.selection.clear();
                        app.ed.status = None;
                        render(&rs, &mut app, size)
                    }
                };
                let out = dir.join(format!("{id}-{theme}.png"));
                crate::shot::save_png(&out, size, &px).unwrap();
            }
        }
    }

    #[test]
    fn ribbon_move_drags_the_joined_walls_of_l_and_t() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (8.0, 0.0)), ((8.0, 0.0), (8.0, 6.0)), ((4.0, 0.0), (4.0, 4.0))]);
        let (s, e, stem) = (ed.walls[0].id, ed.walls[1].id, ed.walls[2].id);
        let mut t = ModTool::new(Op::Move, &[Sel::Wall(s)]);
        t.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(t.click(&mut ed, v2(0.0, -1.0)), Out::Exit);
        assert!(near(ends(&ed, e).0, v2(8.0, -1.0)), "L corner follows");
        assert!(near(ends(&ed, stem).0, v2(4.0, -1.0)), "T stem follows");
        assert!(near(ends(&ed, e).1, v2(8.0, 6.0)));
        ed.undo();
        assert!(near(ends(&ed, e).0, v2(8.0, 0.0)), "one undo step");
        assert!(near(ends(&ed, stem).0, v2(4.0, 0.0)));
    }

    #[test]
    fn the_move_preview_shows_the_joined_walls_where_the_move_puts_them() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (8.0, 0.0)), ((8.0, 0.0), (8.0, 6.0)), ((4.0, 0.0), (4.0, 4.0))]);
        let (s, e, stem) = (ed.walls[0].id, ed.walls[1].id, ed.walls[2].id);
        let t = ModTool::new(Op::Move, &[Sel::Wall(s)]);
        let mut pre = followers(&ed, &t.targets, v2(0.0, -1.0));
        pre.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        assert_eq!(pre.len(), 2, "{pre:?}");
        let mut t = t;
        t.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(t.click(&mut ed, v2(0.0, -1.0)), Out::Exit);
        assert!(near(pre[0].0, ends(&ed, stem).0) && near(pre[0].1, ends(&ed, stem).1));
        assert!(near(pre[1].0, ends(&ed, e).0) && near(pre[1].1, ends(&ed, e).1));
        assert!(followers(&ed, &[Sel::Wall(s)], v2(0.0, 0.0)).is_empty(), "no move, no ghost");
    }

    #[test]
    fn ribbon_split_cuts_a_slab_by_two_clicks() {
        let mut ed = Editor::new_in_memory().unwrap();
        let st = ed.model.add_slab_type("S", &[ddc_model::LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
        let level = ed.level;
        let s = ed
            .model
            .add_slab(&ddc_model::SlabSpec {
                level,
                slab_type: st,
                offset: 0.0,
                outer: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                holes: vec![],
            })
            .unwrap();
        ed.reload().unwrap();
        let slabs = |ed: &Editor| -> i64 { ed.model.sql().query_row("SELECT count(*) FROM slab", [], |r| r.get(0)).unwrap() };
        let mut t = ModTool::new(Op::Split, &[]);
        assert_eq!(t.click(&mut ed, v2(5.0, 3.0)), Out::Nothing);
        assert_eq!(t.step(), "slab");
        assert_eq!(t.click(&mut ed, v2(5.0, 5.0)), Out::Done);
        assert_eq!(slabs(&ed), 2);
        let xs: (f64, f64) = ed
            .model
            .sql()
            .query_row("SELECT min(x),max(x) FROM slab_vertex WHERE slab=?1", [s], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert!((xs.1 - xs.0 - 5.0).abs() < 1e-6, "{xs:?}");
        ed.undo();
        assert_eq!(slabs(&ed), 1, "one undo step");
    }

    /// One arc wall from (0, 0) to (4, 0): radius 2.5 about (2, 1.5), its middle at (2, -1).
    fn arc_wall(ed: &mut Editor) -> (i64, ddc_geom::arc::ArcAxis) {
        walls(ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let id = ed.walls[0].id;
        ed.model.set_wall_bulge(id, 0.5).unwrap();
        ed.reload().unwrap();
        let ax = ddc_geom::arc::ArcAxis::new(v2(0.0, 0.0), v2(4.0, 0.0), 0.5, ddc_geom::Tol::default()).unwrap();
        assert!(near(ax.point_at(ax.length() / 2.0), v2(2.0, -1.0)));
        (id, ax)
    }

    /// The centre of an element's outlines after `f`.
    fn mid(ed: &Editor, s: Sel, f: &dyn Fn(V2) -> V2) -> V2 {
        let q: Vec<V2> = selection::outlines(ed, s).into_iter().flatten().map(f).collect();
        q.iter().fold(v2(0.0, 0.0), |a, &p| a + p) * (1.0 / q.len() as f64)
    }

    #[test]
    fn the_ghost_of_a_moved_door_stands_where_the_move_puts_it() {
        for curved in [false, true] {
            let mut ed = Editor::new_in_memory().unwrap();
            let id = if curved {
                arc_wall(&mut ed).0
            } else {
                walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0))]);
                ed.walls[0].id
            };
            let door = ddc_model::OpeningSpec { along: 0.8, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
            let o = ed.model.add_opening(id, &door).unwrap();
            ed.reload().unwrap();
            let (s, v) = (Sel::Opening(o), v2(1.2, 0.35));
            let f = hosted_xf(&ed, &[s], s, v).expect("it slides");
            let ghost = mid(&ed, s, &*f);
            assert!(hosted_xf(&ed, &[s, Sel::Wall(id)], s, v).is_none(), "with its wall it shifts");
            let mut t = ModTool::new(Op::Move, &[s]);
            t.click(&mut ed, v2(0.0, 0.0));
            assert_eq!(t.click(&mut ed, v), Out::Exit);
            let now = mid(&ed, s, &|p| p);
            assert!(near(ghost, now), "curved {curved}: {ghost:?} vs {now:?}");
        }
    }

    #[test]
    fn a_corner_left_open_at_a_curved_wall_is_named() {
        let text = crate::status::left_open_text(&[(7, ddc_model::Stayed::Curved)]).unwrap();
        assert_eq!(text, crate::tr("edit_status.corner.curved", &[("id", "7")]));
        assert!(text.contains('7') && !text.contains("edit_status"), "{text}");
    }

    #[test]
    fn of_many_open_corners_three_are_named_and_the_rest_counted() {
        let left: Vec<_> = (71..=75).map(|w| (w, ddc_model::Stayed::Pinned)).collect();
        let text = crate::status::left_open_text(&left).unwrap();
        assert!(["#71", "#72", "#73"].iter().all(|w| text.contains(w)), "{text}");
        assert!(!text.contains("#74") && !text.contains("#75"), "{text}");
        assert!(text.ends_with(&crate::tr("req.more", &[("n", "2")])), "{text}");
        let three = crate::status::left_open_text(&left[..3]).unwrap();
        assert!(three.contains("#73") && !three.contains(&crate::tr("req.more", &[("n", "0")])), "{three}");
    }

    #[test]
    fn an_arc_wall_offsets_to_the_side_of_the_click() {
        for (y, want) in [(-0.95, 2.2), (-1.05, 2.8)] {
            let mut ed = Editor::new_in_memory().unwrap();
            let (id, ax) = arc_wall(&mut ed);
            let mut t = ModTool::new(Op::Offset, &[]);
            t.opts.dist = 0.3;
            assert_eq!(t.click(&mut ed, v2(2.0, y)), Out::Done);
            let n = ed.walls.iter().find(|w| w.id != id).expect("the copy");
            let r = (n.a - ax.center).len();
            assert!((r - want).abs() < 1e-6, "click at y = {y}: radius {r}, not {want}");
        }
    }

    #[test]
    fn an_arc_wall_splits_where_it_is_clicked_and_at_the_typed_length_of_arc() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (id, ax) = arc_wall(&mut ed);
        let at = ax.point_at(ax.length() * 0.25);
        let mut t = ModTool::new(Op::Split, &[]);
        assert_eq!(t.click(&mut ed, at), Out::Done);
        assert_eq!(ed.walls.len(), 2);
        assert!(near(ends(&ed, id).1, at), "{:?} is not {at:?}", ends(&ed, id).1);
        ed.undo();
        "1000".chars().for_each(|c| t.char(c));
        assert_eq!(t.click(&mut ed, at), Out::Done);
        assert!(near(ends(&ed, id).1, ax.point_at(1.0)));
        ed.undo();
        // longer than the wall, and longer than its whole circle
        for text in ["9000", "16000"] {
            t.input = text.into();
            assert!(matches!(t.click(&mut ed, at), Out::Error(_)), "{text}");
            assert_eq!(ed.walls.len(), 1, "{text}");
        }
    }

    #[test]
    fn a_window_in_an_arc_wall_is_boxed_where_it_is_drawn() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (id, ax) = arc_wall(&mut ed);
        let spec = ddc_model::OpeningSpec {
            along: ax.length() / 2.0 - 0.5,
            width: 1.0,
            sill: 0.9,
            height: 1.2,
            kind: "window".into(),
        };
        let o = ed.model.add_opening(id, &spec).unwrap();
        ed.reload().unwrap();
        let mode = selection::BoxMode::Window;
        let got = selection::in_box(&ed, v2(1.2, -1.5), v2(2.8, -0.5), mode, |_| true);
        assert_eq!(got, vec![Sel::Opening(o)]);
    }

    #[test]
    fn a_disjoined_move_leaves_the_joined_wall_where_it_is() {
        for disjoin in [false, true] {
            let mut ed = Editor::new_in_memory().unwrap();
            walls(&mut ed, &[((0.0, 0.0), (8.0, 0.0)), ((8.0, 0.0), (8.0, 6.0))]);
            let (s, e) = (ed.walls[0].id, ed.walls[1].id);
            let mut t = ModTool::new(Op::Move, &[Sel::Wall(s)]);
            t.opts.disjoin = disjoin;
            t.click(&mut ed, v2(0.0, 0.0));
            assert_eq!(t.click(&mut ed, v2(0.0, -1.0)), Out::Exit);
            assert!(near(ends(&ed, s).0, v2(0.0, -1.0)));
            let y = if disjoin { 0.0 } else { -1.0 };
            assert!(near(ends(&ed, e).0, v2(8.0, y)), "disjoin {disjoin}: {:?}", ends(&ed, e));
            ed.undo();
            assert!(near(ends(&ed, s).0, v2(0.0, 0.0)), "one undo step");
        }
    }

    #[test]
    fn a_typed_angle_turns_about_the_centre_without_a_reference_ray() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let id = ed.walls[0].id;
        let mut t = ModTool::new(Op::Rotate, &[Sel::Wall(id)]);
        "90".chars().for_each(|c| t.char(c));
        assert_eq!(t.enter(&mut ed), Out::Exit);
        assert!(near(ends(&ed, id).0, v2(2.0, -2.0)), "{:?}", ends(&ed, id));
    }

    #[test]
    fn a_distance_that_cannot_be_read_is_refused_by_the_click() {
        for op in [Op::Offset, Op::Split] {
            let mut ed = Editor::new_in_memory().unwrap();
            walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
            let mut t = ModTool::new(op, &[]);
            "1..2".chars().for_each(|c| t.char(c));
            assert!(matches!(t.click(&mut ed, v2(1.0, 0.0)), Out::Refused(_)), "{op:?}");
            assert_eq!(ed.walls.len(), 1, "{op:?} went on with another distance");
            assert!(t.input.is_empty());
        }
    }

    fn one_wall(op: Op) -> (Editor, i64, ModTool) {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let id = ed.walls[0].id;
        (ed, id, ModTool::new(op, &[Sel::Wall(id)]))
    }

    fn put(t: &mut ModTool, text: &str) {
        text.chars().for_each(|c| t.char(c));
    }

    #[test]
    fn a_typed_copy_onto_its_original_is_refused_and_the_tool_stays() {
        for (op, text) in [(Op::Rotate, "360"), (Op::Scale, "1")] {
            let (mut ed, _, mut t) = one_wall(op);
            t.opts.copy = true;
            t.pts = vec![v2(0.0, 0.0)];
            let steps = ed.undo_len();
            put(&mut t, text);
            assert!(matches!(t.enter(&mut ed), Out::Refused(_)), "{op:?}");
            assert_eq!((ed.walls.len(), ed.undo_len(), t.pts.len()), (1, steps, 1), "{op:?}");
        }
    }

    /// A turn by nothing and the factor 1 change nothing: no undo step, the tool waits on.
    #[test]
    fn a_turn_by_nothing_and_the_factor_one_are_refused_without_copy_too() {
        for (op, text) in [(Op::Rotate, "360"), (Op::Scale, "1")] {
            let (mut ed, id, mut t) = one_wall(op);
            assert!(!t.opts.copy);
            t.pts = vec![v2(0.0, 0.0), v2(2.0, 0.0)];
            let steps = ed.undo_len();
            assert!(matches!(t.click(&mut ed, v2(2.0, 0.0)), Out::Refused(_)), "{op:?}");
            put(&mut t, text);
            assert!(matches!(t.enter(&mut ed), Out::Refused(_)), "{op:?}");
            assert_eq!((ed.undo_len(), t.pts.len()), (steps, 2), "{op:?}");
            // the tool still takes its point: a quarter turn, twice the length
            assert_eq!(t.click(&mut ed, if op == Op::Rotate { v2(0.0, 2.0) } else { v2(4.0, 0.0) }), Out::Exit);
            let far = if op == Op::Rotate { v2(0.0, 4.0) } else { v2(8.0, 0.0) };
            assert!(near(ends(&ed, id).1, far), "{op:?}: {:?}", ends(&ed, id));
        }
    }

    /// A series of copies fills each place once; a copy taken back frees its place.
    #[test]
    fn a_copy_is_not_put_twice_on_one_place() {
        let (mut ed, _, mut t) = one_wall(Op::Copy);
        t.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(t.click(&mut ed, v2(3.0, 0.0)), Out::Done);
        let steps = ed.undo_len();
        assert_eq!(t.click(&mut ed, v2(3.0, 0.0)), Out::Refused(crate::tr("clip.why.taken", &[])));
        assert_eq!((ed.walls.len(), ed.undo_len(), t.pts.len()), (2, steps, 1));
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Done);
        assert!(matches!(t.click(&mut ed, v2(3.0, 0.0)), Out::Refused(_)), "the first of the series");
        put(&mut t, "3000<0");
        assert!(matches!(t.enter(&mut ed), Out::Refused(_)), "typed");
        assert_eq!((ed.walls.len(), ed.undo_len()), (3, steps + 1));
        ed.undo();
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Done);
        assert_eq!(ed.walls.len(), 3);
        // the cut of the 3D view changes no element: the series goes on
        ed.push_section_box(Default::default(), Default::default());
        assert!(matches!(t.click(&mut ed, v2(0.0, 2.0)), Out::Refused(_)), "after the section box");
        assert_eq!(ed.walls.len(), 3);
        ed.undo();
        // taken back and another edit made in its stead: the place is free as well
        ed.undo();
        ed.run_op(op_fn(|m| m.add_level("U", 9.0).map(|_| ()))).unwrap();
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Done);
        assert_eq!(ed.walls.len(), 3);
    }

    /// A cancelled or undone long copy leaves its place free, one that stands there does not.
    #[test]
    fn a_long_copy_is_not_put_twice_on_one_place() {
        use crate::ai::apply_job;
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        a.ed.commit_walls((0..200).map(|k| (v2(0.0, f64::from(k)), v2(3.0, f64::from(k)))).collect());
        let ids: Vec<Sel> = a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        a.ed.bg = true;
        let steps = a.ed.undo_len();
        let mut t = ModTool::new(Op::Copy, &ids);
        t.opts.multiple = true;
        t.click(&mut a.ed, v2(0.0, 0.0));
        for (x, cancel, laid) in [(10.0, true, 0), (10.0, false, 1), (20.0, false, 2), (20.0, false, 2), (10.0, false, 2)] {
            let (go, wait) = std::sync::mpsc::channel();
            apply_job::HOLD.with(|h| *h.borrow_mut() = Some(wait));
            assert_eq!(t.click(&mut a.ed, v2(x, 0.0)), Out::Done);
            assert!(apply_job::busy() && apply_job::step(&mut a).is_some());
            if cancel {
                apply_job::cancel();
            }
            go.send(()).unwrap();
            let t0 = web_time::Instant::now();
            while apply_job::step(&mut a).is_some() {
                assert!(t0.elapsed().as_secs() < 60, "the copy did not come back");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let n: i64 = a.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
            assert_eq!((n, a.ed.undo_len()), (200 + 200 * laid, steps + laid as usize), "{:?}", a.ed.status);
        }
        assert_eq!(a.ed.status, Some(already_there()));
        a.ed.undo();
        assert_eq!(t.click(&mut a.ed, v2(20.0, 0.0)), Out::Done, "taken back, the place is free");
        apply_job::settle(&mut a);
        assert_eq!(a.ed.undo_len(), steps + 2, "{:?}", a.ed.status);
    }

    /// The tool ends with its copy: started again on the same elements it does not lay a second one,
    /// whatever was done in between.
    #[test]
    fn a_turned_mirrored_or_scaled_copy_is_not_put_twice() {
        for (op, pts, text) in [
            (Op::Rotate, vec![v2(0.0, 0.0), v2(5.0, 0.0), v2(0.0, 5.0)], "90"),
            (Op::Mirror, vec![v2(0.0, 2.0), v2(4.0, 2.0)], ""),
            (Op::MirrorDraw, vec![v2(0.0, 2.0), v2(4.0, 2.0)], ""),
            (Op::Scale, vec![v2(0.0, 5.0), v2(1.0, 5.0), v2(2.0, 5.0)], "2"),
        ] {
            let (mut ed, id, _) = one_wall(op);
            let go = |ed: &mut Editor, pts: &[V2]| {
                let mut t = ModTool::new(op, &[Sel::Wall(id)]);
                t.opts.copy = true;
                pts.iter().map(|p| t.click(ed, *p)).last().unwrap()
            };
            let steps = ed.undo_len();
            assert_eq!(go(&mut ed, &pts), Out::Exit, "{op:?}");
            assert_eq!((ed.walls.len(), ed.undo_len()), (2, steps + 1), "{op:?}");
            walls(&mut ed, &[((20.0, 0.0), (24.0, 0.0))]);
            let now = (ed.walls.len(), ed.undo_len());
            assert_eq!(go(&mut ed, &pts), Out::Refused(already_there()), "{op:?}");
            if !text.is_empty() {
                let mut t = ModTool::new(op, &[Sel::Wall(id)]);
                t.opts.copy = true;
                t.pts = vec![pts[0]];
                put(&mut t, text);
                assert_eq!(t.enter(&mut ed), Out::Refused(already_there()), "{op:?}: typed");
            }
            assert_eq!((ed.walls.len(), ed.undo_len()), now, "{op:?}");
            let other: Vec<V2> = pts.iter().map(|p| *p + v2(0.0, 1.0)).collect();
            assert_eq!(go(&mut ed, &other), Out::Exit, "{op:?}: another place");
        }
        for (op, text) in [(Op::Rotate, "90"), (Op::Scale, "2")] {
            let (mut ed, _, mut t) = one_wall(op);
            t.opts.copy = true;
            for _ in 0..2 {
                let mut t = t.clone();
                t.pts = vec![v2(0.0, 5.0)];
                put(&mut t, text);
                assert_eq!(t.enter(&mut ed), Out::Exit, "{op:?}: taken back, the place is free");
                assert_eq!(ed.walls.len(), 2, "{op:?}");
                ed.undo();
            }
        }
    }

    #[test]
    fn a_radial_array_does_not_lay_copies_on_one_another() {
        // 720 over three steps is 240 each: the last one is on the original
        for (text, walls) in [("4;720", 1), ("3;720", 1), ("4;360", 4), ("4;270", 4)] {
            let (mut ed, _, mut t) = one_wall(Op::Array);
            t.opts.radial = true;
            t.pts = vec![v2(0.0, -2.0)];
            let steps = ed.undo_len();
            put(&mut t, text);
            let out = t.enter(&mut ed);
            assert_eq!(matches!(out, Out::Refused(_)), walls == 1, "{text}: {out:?}");
            assert_eq!((ed.walls.len(), ed.undo_len() > steps), (walls, walls > 1), "{text}");
        }
    }

    #[test]
    fn constrain_is_counted_from_the_centre() {
        for op in [Op::Rotate, Op::Array] {
            let (_, _, mut t) = one_wall(op);
            t.opts.constrain = true;
            t.pts = vec![v2(0.0, 0.0), v2(1.0, 0.0)];
            assert!(near(t.constrained(v2(0.2, 3.0)), v2(0.0, 3.0)), "{op:?}: {:?}", t.constrained(v2(0.2, 3.0)));
        }
    }

    /// The ghost of a typed value is where Enter puts the element, with the pointer elsewhere.
    #[test]
    fn the_preview_follows_the_typed_value() {
        for (op, text) in [(Op::Move, "1500"), (Op::Rotate, "30"), (Op::Scale, "1.5"), (Op::MirrorDraw, "45")] {
            for based in [true, false] {
                let (mut ed, id, mut t) = one_wall(op);
                // a mirror keeps the original unless told otherwise
                t.opts.copy = false;
                if based {
                    t.pts = vec![v2(1.0, 1.0)];
                } else if op == Op::MirrorDraw {
                    continue;
                }
                t.hover(&ed, v2(7.0, 9.0));
                put(&mut t, text);
                let f = t.xf(&ed).unwrap_or_else(|| panic!("{op:?}, base {based}: no preview"));
                let (a, b) = ends(&ed, id);
                let want = (f(a), f(b));
                assert_eq!(t.enter(&mut ed), Out::Exit, "{op:?}, base {based}");
                let got = ends(&ed, id);
                let same = near(got.0, want.0) && near(got.1, want.1) || near(got.0, want.1) && near(got.1, want.0);
                assert!(same, "{op:?}, base {based}: shown {want:?}, made {got:?}");
                assert!(!near(got.0, a) || !near(got.1, b), "{op:?} did nothing");
            }
        }
    }

    /// What the preview shows once the pointer rests.
    fn tried(ed: &mut Editor, t: &mut ModTool) -> Vec<Vec<V2>> {
        t.trial.slack = 60.0;
        t.pulse(ed, 0.0, 1);
        t.pulse(ed, 0.3, 2);
        let serial = ed.model.serial();
        let g = t.trial.ghost(serial, 2).map(<[_]>::to_vec);
        g.unwrap_or_else(|| panic!("{:?}: no preview, {:?}", t.op, t.trial.refusal(serial)))
    }

    /// Where the endless lines a-b and c-d cross, worked out apart from the model.
    fn crossing(a: V2, b: V2, c: V2, d: V2) -> V2 {
        let area = |p: V2, q: V2, r: V2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
        let (s, e) = (area(c, d, a), area(c, d, b));
        a + (b - a) * (s / (s - e))
    }

    fn same_line(l: &[V2], a: V2, b: V2) -> bool {
        l.len() == 2 && (near(l[0], a) && near(l[1], b) || near(l[0], b) && near(l[1], a))
    }

    /// Trim, extend and align show before the second click where the walls will stand.
    #[test]
    fn the_second_click_makes_what_the_preview_shows() {
        let (a, b, c, d) = (v2(0.0, 0.0), v2(4.0, 1.0), v2(6.0, 1.0), v2(7.0, 5.0));
        let x = crossing(a, b, c, d);
        let (low, high) = (v2(2.0, 0.5), v2(6.5, 3.0));
        let up = v2(0.0, 3.0);
        type Case = (Op, [(V2, V2); 2], V2, V2, Vec<(V2, V2)>);
        let cases: [Case; 3] = [
            (Op::Trim, [(a, b), (c, d)], low, high, vec![(a, x), (x, d)]),
            (Op::Extend, [(a, b), (c, d)], high, low, vec![(a, x)]),
            (Op::Align, [(a, v2(4.0, 0.0)), (v2(1.0, 3.0), v2(6.0, 3.0))], v2(5.0, 3.0), v2(2.0, 0.0), vec![(a + up, v2(4.0, 3.0))]),
        ];
        for (op, segs, first, second, want) in cases {
            let mut ed = Editor::new_in_memory().unwrap();
            walls(&mut ed, &segs.map(|(p, q)| ((p.x, p.y), (q.x, q.y))));
            let mut t = ModTool::new(op, &[]);
            assert_eq!(t.click(&mut ed, first), Out::Nothing);
            t.hover(&ed, second);
            let shown = tried(&mut ed, &mut t);
            assert_eq!(shown.len(), want.len(), "{op:?}: {shown:?}");
            let steps = ed.undo_len();
            assert_eq!(t.click(&mut ed, second), Out::Done, "{op:?}");
            assert_eq!(ed.undo_len(), steps + 1, "{op:?}");
            for (p, q) in want {
                assert!(shown.iter().any(|l| same_line(l, p, q)), "{op:?}: {p:?} {q:?} not in {shown:?}");
                assert!(ed.walls.iter().any(|w| same_line(&[w.a, w.b], p, q)), "{op:?}: {p:?} {q:?} not made");
            }
        }
    }

    /// The preview stays while the pointer runs along the same part and changes past the crossing.
    #[test]
    fn the_preview_of_a_trim_is_asked_anew_only_for_another_result() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (8.0, 0.0)), ((4.0, -2.0), (4.0, 2.0))]);
        let mut t = ModTool::new(Op::Trim, &[]);
        t.click(&mut ed, v2(4.0, 1.5));
        let mut key = |x: f64| {
            t.cursor = v2(x, 0.0);
            t.ask(&ed).expect("a trial").key
        };
        assert_eq!(key(1.0), key(2.5));
        assert_ne!(key(2.5), key(6.0));
    }

    #[test]
    fn the_cut_of_a_slab_is_shown_and_its_end_is_held_by_snaps() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (level, slab_type) = (ed.level, ed.model.default_slab_type().unwrap().0);
        let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
        ed.model.add_slab(&ddc_model::SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
        walls(&mut ed, &[((4.0, 8.0), (7.0, 8.0))]);
        let mut t = ModTool::new(Op::Split, &[]);
        assert_eq!(t.click(&mut ed, v2(4.0, 3.0)), Out::Nothing);
        ed.tool.radius = 0.25;
        let at = v2(4.04, 7.97);
        t.hover(&ed, at);
        assert!(near(t.cursor, v2(4.0, 8.0)), "{:?}", t.cursor);
        let areas = |rings: &[Vec<V2>]| {
            let twice = |r: &Vec<V2>| (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).map(|(p, q)| p.x * q.y - p.y * q.x).sum::<f64>();
            let mut v: Vec<i64> = rings.iter().map(|r| (twice(r).abs() * 500.0).round() as i64).collect();
            v.sort_unstable();
            v
        };
        let shown = tried(&mut ed, &mut t);
        assert_eq!(areas(&shown), [24_000, 36_000], "{shown:?}");
        assert_eq!(t.click_snapped(&mut ed, at), Out::Done);
        let made: Vec<Vec<V2>> = ed.slabs.iter().map(|s| selection::outlines(&ed, Sel::Slab(s.id)).remove(0)).collect();
        assert_eq!(areas(&made), [24_000, 36_000]);
    }

    /// The slab is taken back between the two clicks of its cut: the next click picks anew.
    #[test]
    fn a_slab_undone_after_the_first_click_of_its_cut_is_no_pick() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (level, slab_type) = (ed.level, ed.model.default_slab_type().unwrap().0);
        walls(&mut ed, &[((0.0, 8.0), (8.0, 8.0))]);
        let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
        let slab = ddc_model::SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] };
        ed.run_op(op_fn(move |m| m.add_slab(&slab).map(|_| ()))).unwrap();
        let mut t = ModTool::new(Op::Split, &[]);
        assert_eq!(t.click(&mut ed, v2(4.0, 3.0)), Out::Nothing);
        assert!(t.slab.is_some());
        ed.undo();
        assert!(ed.slabs.is_empty());
        assert_eq!(t.click(&mut ed, v2(3.0, 8.0)), Out::Done, "the wall is split");
        assert_eq!((ed.walls.len(), t.slab, t.pts.len()), (2, None, 0));
    }

    /// A line that cannot go to the picked one leaves the pick: the next click is the second again.
    #[test]
    fn a_refused_second_click_keeps_the_first_pick() {
        for (op, other) in [(Op::Trim, v2(1.0, 3.0)), (Op::Extend, v2(1.0, 3.0))] {
            let mut ed = Editor::new_in_memory().unwrap();
            walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 3.0), (4.0, 3.0)), ((6.0, 1.0), (6.0, 5.0))]);
            let id = ed.walls[0].id;
            let steps = ed.undo_len();
            let mut t = ModTool::new(op, &[]);
            assert_eq!(t.click(&mut ed, v2(1.0, 0.0)), Out::Nothing);
            assert!(matches!(t.click(&mut ed, other), Out::Error(_)), "{op:?}: parallel");
            assert_eq!((t.walls.clone(), ed.undo_len()), (vec![id], steps), "{op:?}");
            assert_eq!(t.click(&mut ed, v2(6.0, 3.0)), Out::Done, "{op:?}");
            assert_eq!(ed.undo_len(), steps + 1);
        }
    }

    /// Undo may take the picked wall away: the next click picks first again.
    #[test]
    fn a_first_pick_undone_is_no_pick() {
        for op in [Op::Trim, Op::Extend, Op::Align] {
            let (mut ed, id, _) = one_wall(Op::Move);
            ed.commit_walls(vec![(v2(5.0, 3.0), v2(8.0, 3.0))]);
            let mut t = ModTool::new(op, &[]);
            assert_eq!(t.click(&mut ed, v2(6.0, 3.0)), Out::Nothing);
            ed.undo();
            assert_eq!(ed.walls.len(), 1);
            assert_eq!(t.click(&mut ed, v2(1.0, 0.0)), Out::Nothing, "{op:?}");
            assert_eq!(t.walls, [id], "{op:?}");
        }
    }

    #[test]
    fn several_elements_are_aligned_to_one_reference() {
        for multiple in [false, true] {
            let mut ed = Editor::new_in_memory().unwrap();
            walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0)), ((0.0, 4.0), (4.0, 4.0))]);
            let mut t = ModTool::new(Op::Align, &[]);
            t.opts.multiple = multiple;
            assert_eq!(t.click(&mut ed, v2(1.0, 0.0)), Out::Nothing);
            assert_eq!(t.click(&mut ed, v2(1.0, 2.0)), Out::Done);
            assert_eq!(t.step(), if multiple { "second" } else { "first" });
            assert_eq!(t.click(&mut ed, v2(1.0, 4.0)), if multiple { Out::Done } else { Out::Nothing });
            let left = ed.walls.iter().filter(|w| w.a.y.abs() > 1e-6).count();
            assert_eq!(left, usize::from(!multiple));
            if multiple {
                assert_eq!(t.enter(&mut ed), Out::Exit, "the reference that is kept does not hold the tool");
            }
        }
    }

    /// A typed angle or factor is shown about the centre, and one click makes it.
    #[test]
    fn a_click_takes_the_typed_angle_or_factor_without_a_reference() {
        for (op, text, want) in [(Op::Rotate, "90", (v2(2.0, -2.0), v2(2.0, 2.0))), (Op::Scale, "2", (v2(0.0, 0.0), v2(8.0, 0.0)))] {
            let (mut ed, id, mut t) = one_wall(op);
            t.hover(&ed, v2(3.0, 0.0));
            if op == Op::Scale {
                assert_eq!(t.click(&mut ed, v2(0.0, 0.0)), Out::Nothing);
            }
            let at = v2(3.0, 5.0);
            assert!(!t.next_writes(&ed, Some(at)), "{op:?}: a reference ray first");
            put(&mut t, text);
            assert!(t.next_writes(&ed, Some(at)), "{op:?}");
            let steps = ed.undo_len();
            assert_eq!(t.click(&mut ed, at), Out::Exit, "{op:?}");
            let got = ends(&ed, id);
            assert!(near(got.0, want.0) && near(got.1, want.1), "{op:?}: {got:?}");
            assert_eq!(ed.undo_len(), steps + 1);
        }
    }

    /// Mirror takes a reference plane as its axis, as its hint says, and the ghost shows the result.
    #[test]
    fn a_line_that_is_no_wall_is_a_mirror_axis() {
        let (mut ed, id, mut t) = one_wall(Op::Mirror);
        t.opts.copy = false;
        ed.model.add_ref_plane("P", (-1.0, 3.0), (9.0, 3.0)).unwrap();
        ed.reload().unwrap();
        let at = v2(7.0, 3.0);
        t.hover(&ed, at);
        let f = t.xf(&ed).expect("a preview");
        assert!(near(f(v2(0.0, 0.0)), v2(0.0, 6.0)) && near(f(v2(4.0, 0.0)), v2(4.0, 6.0)));
        assert!(t.next_writes(&ed, Some(at)) && t.guides(&ed).len() == 1);
        assert_eq!(t.click(&mut ed, at), Out::Exit);
        let (a, b) = ends(&ed, id);
        assert!(same_line(&[a, b], v2(0.0, 6.0), v2(4.0, 6.0)), "{a:?} {b:?}");
    }

    #[test]
    fn the_end_of_a_free_mirror_axis_is_held_by_snaps() {
        let (mut ed, id, mut t) = one_wall(Op::Mirror);
        walls(&mut ed, &[((6.0, 3.0), (9.0, 3.0))]);
        t.opts.copy = false;
        assert_eq!(t.click(&mut ed, v2(0.0, 3.0)), Out::Nothing);
        ed.tool.radius = 0.25;
        let at = v2(5.96, 3.03);
        t.hover(&ed, at);
        assert!(near(t.cursor, v2(6.0, 3.0)), "{:?}", t.cursor);
        assert_eq!(t.click_snapped(&mut ed, at), Out::Exit);
        let (a, b) = ends(&ed, id);
        assert!(same_line(&[a, b], v2(0.0, 6.0), v2(4.0, 6.0)), "{a:?} {b:?}");
    }

    /// The count typed with the step decides where a large array runs, not the one in the bar.
    #[test]
    fn a_large_array_typed_with_its_step_goes_to_the_worker() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((5.0, 0.0), (9.0, 0.0))]);
        ed.bg = true;
        let mut t = ModTool::new(Op::Array, &ed.walls.iter().map(|w| Sel::Wall(w.id)).collect::<Vec<_>>());
        t.pts = vec![v2(0.0, 0.0)];
        t.hover(&ed, v2(0.0, 5.0));
        put(&mut t, "150;500");
        assert_eq!(t.enter(&mut ed), Out::Nothing, "it ends once written");
        assert!(crate::ai::apply_job::busy(), "made on the thread of the window");
        assert_eq!(ed.walls.len(), 2);
    }

    #[test]
    fn many_turned_copies_go_to_the_worker() {
        let mut ed = Editor::new_in_memory().unwrap();
        let rows: Vec<_> = (0..200).map(|k| ((0.0, f64::from(k)), (4.0, f64::from(k)))).collect();
        walls(&mut ed, &rows);
        ed.bg = true;
        let mut t = ModTool::new(Op::Rotate, &ed.walls.iter().map(|w| Sel::Wall(w.id)).collect::<Vec<_>>());
        t.opts.copy = true;
        put(&mut t, "90");
        assert_eq!(t.enter(&mut ed), Out::Nothing, "it ends once written");
        assert!(crate::ai::apply_job::busy());
        assert_eq!(ed.walls.len(), 200);
    }

    #[test]
    fn pinned_and_grouped_walls_are_refused_in_words() {
        let said = |o: Out, key: &str| {
            let want = crate::tr(key, &[]);
            assert!(matches!(&o, Out::Error(why) if why.contains(&want)), "{key}: {o:?}");
        };
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((6.0, 1.0), (6.0, 5.0))]);
        let (a, b) = (ed.walls[0].id, ed.walls[1].id);
        ed.model.pin(&[("wall", a)]).unwrap();
        let mut t = ModTool::new(Op::Trim, &[]);
        t.click(&mut ed, v2(1.0, 0.0));
        said(t.click(&mut ed, v2(6.0, 3.0)), "clip.pinned");
        ed.model.unpin(&[("wall", a)]).unwrap();
        ed.model.group_create("G", &[("wall", a), ("wall", b)]).unwrap();
        let steps = ed.undo_len();
        for (op, sel, text, key) in [
            (Op::Rotate, vec![Sel::Wall(a)], "30", "clip.lone_member"),
            (Op::Scale, vec![Sel::Wall(a), Sel::Wall(b)], "2", "clip.group_scale"),
        ] {
            let mut t = ModTool::new(op, &sel);
            put(&mut t, text);
            said(t.enter(&mut ed), key);
        }
        assert_eq!(ed.undo_len(), steps);
        assert!(near(ends(&ed, a).1, v2(4.0, 0.0)));
    }

    #[test]
    fn offset_and_split_show_the_typed_distance() {
        let (ed, _, mut t) = one_wall(Op::Offset);
        t.cursor = v2(2.0, 0.05);
        put(&mut t, "1200");
        let g = t.guides(&ed);
        assert!(!g.is_empty() && g.iter().all(|l| (l.0.y - 1.2).abs() < 1e-6 && (l.1.y - 1.2).abs() < 1e-6), "{g:?}");
        let (ed, _, mut t) = one_wall(Op::Split);
        t.cursor = v2(0.5, 0.0);
        put(&mut t, "1500");
        let g = t.guides(&ed);
        assert!(g.len() == 1 && (g[0].0.x - 1.5).abs() < 1e-6, "{g:?}");
    }

    /// The reference clicked twice is not "aligned" with itself: it waits for another element.
    #[test]
    fn align_does_not_take_its_reference_as_the_element_to_move() {
        let (mut ed, id, _) = one_wall(Op::Move);
        ed.commit_walls(vec![(v2(5.0, 3.0), v2(8.0, 3.0))]);
        let steps = ed.undo_len();
        let mut t = ModTool::new(Op::Align, &[]);
        assert_eq!(t.click(&mut ed, v2(1.0, 0.0)), Out::Nothing);
        assert!(matches!(t.click(&mut ed, v2(1.0, 0.0)), Out::Refused(_)));
        assert_eq!((ed.undo_len(), t.walls.clone()), (steps, vec![id]));
        assert_eq!(t.click(&mut ed, v2(6.0, 3.0)), Out::Done);
        assert_eq!(ed.undo_len(), steps + 1);
        assert!(ed.walls.iter().all(|w| w.a.y.abs() < 1e-9 && w.b.y.abs() < 1e-9));
    }

    /// Shift keeps the second point to an axis for as long as it is held, and frees a constrained one.
    #[test]
    fn shift_is_a_constraint_for_the_time_it_is_held() {
        for (constrain, shift, to) in [(false, true, (0.0, 3.0)), (false, false, (0.5, 3.0)), (true, false, (0.0, 3.0)), (true, true, (0.5, 3.0))] {
            let (mut ed, id, mut t) = one_wall(Op::Move);
            t.opts.constrain = constrain;
            t.click(&mut ed, v2(0.0, 0.0));
            // pressed and let go before the click: only the last state counts
            for held in [!shift, shift] {
                ed.tool.ortho_flip = held;
                t.hover(&ed, v2(0.5, 3.0));
            }
            assert_eq!(t.click(&mut ed, v2(0.5, 3.0)), Out::Exit);
            assert!(near(ends(&ed, id).0, v2(to.0, to.1)), "{constrain} {shift}: {:?}", ends(&ed, id));
        }
        let (mut ed, id, mut t) = one_wall(Op::Move);
        ed.tool.ortho_flip = true;
        t.click(&mut ed, v2(0.0, 0.0));
        t.hover(&ed, v2(0.5, 3.0));
        put(&mut t, "1500");
        assert_eq!(t.enter(&mut ed), Out::Exit);
        assert!(near(ends(&ed, id).0, v2(0.0, 1.5)), "typed: {:?}", ends(&ed, id));
    }

    /// Distribute picks a door of one level: on another level it waits for a new one.
    #[test]
    fn distribute_lets_its_door_go_on_another_level() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut lane = Lane::default();
        lane.on_level(1);
        lane.start_dist(&mut ed);
        let d = lane.dist.as_mut().unwrap();
        (d.src, d.rule, d.n) = (Some(5), Some(6), 7);
        d.input = "12".into();
        lane.on_level(1);
        let d = lane.dist.as_ref().unwrap();
        assert_eq!((d.src, d.rule, d.input.as_str()), (Some(5), Some(6), "12"), "the same level keeps it");
        lane.on_level(2);
        let d = lane.dist.as_ref().expect("the tool stays");
        assert_eq!((d.src, d.rule, d.input.as_str(), d.n), (None, None, "", 7));
    }

    #[test]
    fn a_typed_distance_keeps_to_the_constrained_direction() {
        let (mut ed, id, mut t) = one_wall(Op::Move);
        t.opts.constrain = true;
        // nothing clicked: the direction is from the middle of the wall
        t.cursor = v2(2.3, 5.0);
        put(&mut t, "1000");
        assert_eq!(t.enter(&mut ed), Out::Exit);
        assert!(near(ends(&ed, id).0, v2(0.0, 1.0)), "{:?}", ends(&ed, id));
    }

    #[test]
    fn a_mirror_angle_needs_the_first_point_and_keeps_the_text() {
        let (mut ed, id, mut t) = one_wall(Op::MirrorDraw);
        put(&mut t, "90");
        assert!(matches!(t.enter(&mut ed), Out::Refused(_)));
        assert_eq!(t.input, "90");
        t.pts = vec![v2(5.0, 0.0)];
        // a mirror keeps the original unless told otherwise
        t.opts.copy = false;
        assert_eq!(t.enter(&mut ed), Out::Exit);
        let (a, b) = ends(&ed, id);
        assert!((a.x.max(b.x) - 10.0).abs() < 1e-6 && (a.x.min(b.x) - 6.0).abs() < 1e-6, "{a:?} {b:?}");
    }

    #[test]
    fn an_array_takes_count_and_step_in_one_entry() {
        let (mut ed, _, mut t) = one_wall(Op::Array);
        t.cursor = v2(2.0, 9.0);
        put(&mut t, "4;3000");
        assert_eq!(t.enter(&mut ed), Out::Exit);
        let mut y: Vec<f64> = ed.walls.iter().map(|w| w.a.y).collect();
        y.sort_by(f64::total_cmp);
        assert!(y.len() == 4 && y.iter().enumerate().all(|(k, y)| (y - 3.0 * k as f64).abs() < 1e-6), "{y:?}");

        let (mut ed, _, mut t) = one_wall(Op::Array);
        t.opts.radial = true;
        put(&mut t, "4;270");
        assert!(matches!(t.enter(&mut ed), Out::Refused(_)), "a radial array needs its centre");
        assert_eq!((t.input.as_str(), ed.walls.len()), ("4;270", 1));
        t.pts = vec![v2(0.0, -2.0)];
        assert_eq!(t.enter(&mut ed), Out::Exit);
        assert_eq!(ed.walls.len(), 4);
        assert!(ed.walls.iter().any(|w| near(w.a, v2(-2.0, -2.0))), "a quarter turn each");
    }

    #[test]
    fn enter_ends_a_repeated_copy() {
        let (mut ed, _, mut t) = one_wall(Op::Copy);
        t.opts.multiple = true;
        t.click(&mut ed, v2(0.0, 0.0));
        assert_eq!(t.enter(&mut ed), Out::Nothing, "nothing is made yet");
        assert_eq!(t.click(&mut ed, v2(0.0, 2.0)), Out::Done);
        assert_eq!(t.enter(&mut ed), Out::Exit);
        assert_eq!(ed.walls.len(), 2);
    }

    /// The centre a rotation starts with is no step of the person: Ctrl+Z takes back the edit.
    #[test]
    fn undo_in_a_rotation_not_begun_takes_back_the_last_edit() {
        let (mut ed, id, mut t) = one_wall(Op::Move);
        put(&mut t, "1000<90");
        assert_eq!(t.enter(&mut ed), Out::Exit);
        ed.selection = vec![Sel::Wall(id)];
        assert!(modify::start(&mut ed, Op::Rotate));
        modify::with(&mut ed, |t, ed| t.hover(ed, v2(3.0, 3.0)));
        assert_eq!(modify::tool(&ed).map(|t| t.pts.len()), Some(1), "the centre is set");
        ed.undo();
        assert!(near(ends(&ed, id).0, v2(0.0, 0.0)), "{:?}", ends(&ed, id));
    }

    #[test]
    fn a_result_with_something_left_out_is_a_warning() {
        let (mut ed, _, mut t) = one_wall(Op::Move);
        let shape = ddc_model::AnnoShape::Line { pts: vec![(0.0, 2.0), (1.0, 2.0)], closed: false };
        let a = ed.model.add_anno(ddc_model::AnnoView::Plan(ed.level), &shape, None, None).unwrap();
        ed.reload().unwrap();
        t.targets.push(Sel::Anno(a));
        t.held_back = "rooms".into();
        put(&mut t, "1000<90");
        assert_eq!(t.enter(&mut ed), Out::Exit);
        assert_eq!(ed.status_severity(), Some(Severity::Warning), "{:?}", ed.status);
    }

    #[test]
    fn move_snaps_to_the_end_of_an_underlay_line() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.tool.underlay_segs = std::sync::Arc::new(vec![(v2(3.4, 3.4), v2(5.4, 3.4))]);
        ed.tool.radius = 0.25;
        let mut t = ModTool::new(Op::Move, &[Sel::Wall(1)]);
        assert!(near(t.resolve(&ed, v2(3.45, 3.42)), v2(3.4, 3.4)));
    }

    #[test]
    fn a_still_frame_tests_no_element_twice() {
        let mut ed = Editor::new_in_memory().unwrap();
        let far = |k: i32| f64::from(k) * 10.0;
        ed.commit_walls((0..20).map(|k| (v2(far(k), 0.0), v2(far(k) + 4.0, 0.0))).collect());
        let mut lane = Lane::default();
        let (a, b) = (v2(-1.0, -1.0), v2(15.0, 1.0));
        assert_eq!(lane.frame_preview(&ed, a, b, BoxMode::Crossing).len(), 2);
        // only the elements whose bounds touch the frame are tested
        assert_eq!(lane.tested, 2);
        assert_eq!(lane.frame_preview(&ed, a, b, BoxMode::Crossing).len(), 2);
        assert_eq!(lane.tested, 2);
        // a category switched off while the frame is held shows at once
        ed.pick_filter.off.insert("wall");
        assert!(lane.frame_preview(&ed, a, b, BoxMode::Crossing).is_empty());
    }
}
