// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! State machine of the Wall tool (no UI): mouse/key events -> draft -> commit.

use crate::fault::Said as _;
use crate::snap::{candidates, Snap, SnapCtx, SnapKind, SnapWall};
use crate::units::{parse_typed, DecimalMark, Typed, Units};
use ddc_geom::arc::{ArcAxis, BulgeRing, CHORD_SAG};
use ddc_geom::{v2, v3, Tol, V2, V3};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Select,
    Polyline,
    Rect,
    /// Wall on a picked drawing line (`wall_pick`).
    PickLine,
}

/// Point a typed value names from `last`: a length toward `toward` (or at the typed angle), or `dx;dy`.
pub fn typed_target(t: Typed, last: V2, toward: V2) -> Option<V2> {
    match t {
        Typed::Polar(Some(l), ang) => {
            let v = toward - last;
            let d = match ang {
                Some(g) => v2(g.to_radians().cos(), g.to_radians().sin()),
                None if v.len() > 1e-9 => v * (1.0 / v.len()),
                None => v2(1.0, 0.0),
            };
            Some(last + d * l)
        }
        Typed::Pair(dx, dy) => Some(last + v2(dx, dy)),
        Typed::Polar(None, _) => None,
    }
}

/// End of the side typed as `text` from `last` toward `toward`, or why there is none. An angle
/// alone turns the side and keeps the length it has.
pub fn typed_side(text: &str, u: Units, mark: crate::units::DecimalMark, last: V2, toward: V2) -> Result<V2, String> {
    let t = crate::units::parse_typed(text, u, mark).map_err(|e| crate::units::typed_error_text(&e, text, crate::ui_is_ru()))?;
    let t = match t {
        Typed::Polar(None, ang) => Typed::Polar(Some((toward - last).len()), ang),
        Typed::Polar(Some(l), ang) => Typed::Polar(Some(crate::units::sized(text, l, u)?), ang),
        t => t,
    };
    Ok(typed_target(t, last, toward).unwrap_or(toward))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Enter,
    Escape,
    Backspace,
    Tab,
    /// `C`: close the contour.
    Close,
    /// `A`: toggle "Line/Arc".
    Arc,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Move(V2),
    Click(V2),
    Press(V2),
    Release(V2),
    Key(Key),
    Char(char),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    /// Wall axis segments of one gesture (a single model operation).
    Commit(Vec<(V2, V2)>),
    /// Click in selection mode.
    Pick(V2),
    /// Arc wall: chord a→b and bulge (a single undo step).
    Arc {
        a: V2,
        b: V2,
        bulge: f64,
    },
    /// Spline wall through the clicked points (three or more; one undo step).
    Spline(Vec<V2>),
    Error(String),
}

/// Point coincidence tolerance, m.
const SAME: f64 = 1e-6;
/// Wall ends closer than this are one point, m.
const JOINED: f64 = 1e-4;
/// Minimum wall length, m.
pub const MIN_LEN: f64 = 0.01;

/// One snap query's chain: the draft segments, the point the segment starts from
/// and whether the wall's refinements (touch points, inference, hints) apply. The session that
/// draws owns the points; the engine keeps the last query as it keeps `cursor` and `snaps`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chain {
    pub pts: Vec<V2>,
    pub from: Option<V3>,
    pub refine: bool,
    /// The segment from the last point is a straight one: the direction aids (lock, step pull,
    /// closing on the first point) apply. A session that draws something else leaves it off.
    pub aim: bool,
    /// The query of the wall tool itself (`track`): its start point follows its draft live.
    pub own: bool,
    /// What the session draws: a session's chain is a polyline (`of`), the wall's its mode.
    pub kind: Mode,
    /// The wall draft's angle lock is on: a session's chain has none.
    pub locked: bool,
    /// Direction of that lock.
    pub ray: Option<V2>,
}

impl Chain {
    /// A session's chain of points in the plan at `z`: the segment starts at the last one.
    pub fn of(pts: &[V2], z: f64, refine: bool) -> Chain {
        let from = pts.last().map(|p| v3(p.x, p.y, z));
        Chain {
            pts: pts.to_vec(),
            from,
            refine,
            aim: refine,
            own: false,
            kind: Mode::Polyline,
            locked: false,
            ray: None,
        }
    }

    /// The same chain with the direction aids on or off.
    pub fn aimed(mut self, on: bool) -> Chain {
        self.aim = on;
        self
    }

    /// Hold the direction `deg` typed as `<angle`; none leaves the chain free.
    pub fn held(mut self, deg: Option<f64>) -> Chain {
        self.ray = deg.map(dir_deg);
        self.locked = self.ray.is_some();
        self
    }

    pub fn from_xy(&self) -> Option<V2> {
        self.from.map(|f| v2(f.x, f.y))
    }
}

/// The draft of the drawing tools: typed text, chain points, rectangle corner, angle lock.
#[derive(Clone, Debug, Default)]
pub struct WallDraft {
    pub points: Vec<V2>,
    pub input: String,
    /// The typed angle, kept behind the length while that is corrected.
    pub tail: String,
    /// The height or offset typed after the length.
    pub side: Option<Side>,
    pub rect_start: Option<V2>,
    /// Direction set by typing `<angle`.
    pub lock_angle: Option<f64>,
    /// What each drawn segment was placed with, by segment.
    pub looks: Vec<Look>,
    /// First point of a chain whose earlier walls are already in the model: closing ends there.
    pub start: Option<V2>,
    /// Direction the chain runs on in from its last point.
    pub tangent: Option<V2>,
    /// The next arc goes through a point, not smoothly on from `tangent`.
    pub three: bool,
    /// Parts of this chain written to the model, last one at the end: the drafts before them.
    pub back: Vec<Back>,
    /// Pinned hits of the placed points: their rules are written with the walls that meet there.
    pub pins: Vec<crate::snap_core::SnapHit>,
}

/// A value of the wall typed beside its length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideField {
    Height,
    Offset,
}

/// Its text, and the value it had before.
#[derive(Clone, Debug)]
pub struct Side {
    pub field: SideField,
    pub text: String,
    pub was: f64,
}

/// Level, type, height, base and location line of one drawn wall. `flip`: drawn from its end to its start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub level: i64,
    pub ty: i64,
    pub height: f64,
    pub base: f64,
    pub off0: Option<f64>,
    pub flip: bool,
}

/// The chain before a part of it was written, and the undo depth after that step.
#[derive(Clone, Debug)]
pub struct Back {
    pub draft: WallDraft,
    pub arc: bool,
    pub spline: bool,
    pub depth: usize,
}

/// The draft of no drawing session: a session's chain has no wall points, input or lock.
pub static NO_DRAFT: WallDraft = WallDraft {
    points: Vec::new(),
    input: String::new(),
    tail: String::new(),
    side: None,
    rect_start: None,
    lock_angle: None,
    looks: Vec::new(),
    start: None,
    tangent: None,
    three: false,
    back: Vec::new(),
    pins: Vec::new(),
};

pub struct WallTool {
    pub mode: Mode,
    /// The chain of the last snap query.
    pub last: Chain,
    pub units: Units,
    /// Decimal mark of the language the typed text is read in (the plan view sets it).
    pub mark: DecimalMark,
    pub cursor: V2,
    pub snaps: Vec<Snap>,
    pub snap_idx: usize,
    pub walls: Vec<SnapWall>,
    /// `walls` by place, kept with them by the editor.
    pub(crate) near: crate::near::Near,
    /// What `align` was last built from: rebuilding its key walks every wall.
    align_of: Option<(u64, usize, usize)>,
    /// Exact curves of the arc walls, by index in `walls` (whose entry is only the chord).
    pub arcs: Vec<(usize, crate::snap_svc::PlanCurve)>,
    /// Snaps to linked models: its own list, untouched by an editor reload.
    pub link_walls: Vec<SnapWall>,
    pub grid: f64,
    pub radius: f64,
    /// Drawing aids from the status bar: grid points, object snaps, horizontal/vertical only.
    pub grid_on: bool,
    pub snap_on: bool,
    pub ortho: bool,
    /// Shift held: the orthogonal lock and the angle pull are off for as long as it is held.
    pub ortho_flip: bool,
    /// Axis the segment being drawn is held on (project axes and the frames of the walls it
    /// belongs to); recomputed with every candidate update.
    pub ortho_axis: Option<V2>,
    /// The step ray the pull holds between two moves (no flicker on the edge between two steps).
    pub step_held: Option<crate::angle_aid::Held>,
    /// Arc mode in the Wall tool: start, point on the arc, end.
    pub arc: bool,
    /// Wall tool: one click ends a segment and the next starts a new chain (false) or a segment
    /// starts where the last ended (true).
    pub chain: bool,
    /// Spline wall: clicks are points the axis passes through; Enter or Esc ends it.
    pub spline: bool,
    /// Space: the walls drawn from now on run the other way, their body on the other side.
    pub flip: bool,
    /// Curtain wall tool: the axis is drawn as a wall's (the wall tool's draft state, which
    /// its session takes over with the rest of `WallTool`).
    pub curtain: bool,
    /// Layer of model tool elements in the plan (cached by revision).
    pub layer: crate::tools::Layer,
    /// Visible lines of underlay drawings on the current level: snap targets.
    pub underlay_segs: std::sync::Arc<Vec<(V2, V2)>>,
    /// The level's plan slice of the point clouds: snap targets (`pointcloud_fit`).
    pub cloud: Option<std::sync::Arc<ddc_io::pointcloud::analysis::Slice>>,
    /// Remote points for alignment guides (rebuilt when the wall set changes).
    pub align: crate::snap_align::AlignIndex,
    /// No-snap modifier held: the point goes exactly under the cursor.
    pub no_snap: bool,
    /// Held hit, kind override and the hysteresis between moves (the Alt hold is `no_snap`).
    pub snap_state: crate::snap_core::SnapState,
    /// Extension and parallel guides from the walls: the profile of the drawing tools.
    pub guides: bool,
    /// Kinds the family being drawn offers (the session profile).
    pub profile: crate::snap::SnapProfile,
    /// The hit the user pinned with its chip: the next point takes it into the draft.
    pub pin_armed: Option<crate::snap_core::SnapHit>,
    /// Height above the level of the plane the 3D view points on; `None`: a plan view points.
    pub plane: Option<f64>,
    /// The user picked this tool; false while it is only on.
    pub picked: bool,
    /// Half thickness of the wall being placed, m (face location in `PickLine`).
    pub half: f64,
    /// `PickLine`: wall face on the line instead of the axis (`F`).
    pub pick_face: bool,
    /// Ids of `walls` in the same order (refusal names the wall).
    pub wall_ids: Vec<i64>,
    /// `PickLine` for grids and beams (`line_pick`): kind, layers of the lines, taken axes.
    pub lp: crate::line_pick::State,
}

impl WallDraft {
    /// The typed length and angle.
    pub fn typed(&self) -> String {
        let s = format!("{}{}", self.input, self.tail);
        // an angle not typed yet
        s.strip_suffix('<').filter(|l| !l.is_empty()).map(str::to_string).unwrap_or(s)
    }

    pub fn clear_typed(&mut self) {
        self.input.clear();
        self.tail.clear();
        self.side = None;
    }

    /// The pins of points taken back go with them.
    fn drop_pins(&mut self) {
        let (points, corner) = (&self.points, self.rect_start);
        self.pins.retain(|h| points.iter().copied().chain(corner).any(|q| (q - h.xy()).len() < SAME));
    }
}

impl Default for WallTool {
    fn default() -> Self {
        Self::new()
    }
}

/// Ortho: the point moved onto the horizontal or vertical through `from`, whichever is nearer.
pub fn ortho_point(from: V2, p: V2) -> V2 {
    let d = p - from;
    if d.x.abs() >= d.y.abs() {
        v2(p.x, from.y)
    } else {
        v2(from.x, p.y)
    }
}

/// Typed width and height of a rectangle, on the side of the corner the cursor `c` is on.
pub(crate) fn sized(c: V2, w: f64, h: f64) -> V2 {
    v2(if c.x < 0.0 { -w } else { w }, if c.y < 0.0 { -h } else { h })
}

pub(crate) fn dir_deg(a: f64) -> V2 {
    let r = a.to_radians();
    v2(r.cos(), r.sin())
}

/// The walls the straight-line snaps see: an arc wall is only its two ends there, the rest of it
/// answers through its exact curve.
fn straight_walls<'a>(
    walls: &'a [SnapWall],
    links: &[SnapWall],
    arcs: &[(usize, crate::snap_svc::PlanCurve)],
) -> std::borrow::Cow<'a, [SnapWall]> {
    if links.is_empty() && arcs.is_empty() {
        return std::borrow::Cow::Borrowed(walls);
    }
    let mut out: Vec<SnapWall> = Vec::with_capacity(walls.len() + links.len() + arcs.len());
    let bent: std::collections::HashSet<usize> = arcs.iter().map(|a| a.0).collect();
    for (i, w) in walls.iter().enumerate() {
        if bent.contains(&i) {
            out.extend([w.a, w.b].map(|p| SnapWall { a: p, b: p, half: 0.0, mid: 0.0 }));
        } else {
            out.push(*w);
        }
    }
    out.extend_from_slice(links);
    std::borrow::Cow::Owned(out)
}

impl WallTool {
    /// Grid lines, reference planes and room separators of the level.
    pub fn datum_lines(&self) -> impl Iterator<Item = (V2, V2, SnapKind)> + '_ {
        let l = &self.layer;
        l.grids
            .iter()
            .map(|g| (g.1, g.2, SnapKind::GridAxis))
            .chain(l.refs.iter().map(|r| (r.0, r.1, SnapKind::RefPlane)))
            .chain(l.seps.iter().map(|s| (s.0, s.1, SnapKind::WallAxis)))
    }

    /// Walls of the level and of the links as straight lines (`straight_walls`).
    pub fn snap_walls(&self) -> std::borrow::Cow<'_, [SnapWall]> {
        straight_walls(&self.walls, &self.link_walls, &self.arcs)
    }

    /// A point was placed: the next one chooses its own snap, axis and step.
    pub fn point_placed(&mut self) {
        self.snap_state.clicked();
        self.ortho_axis = None;
        self.step_held = None;
    }

    pub fn new() -> Self {
        Self {
            mode: Mode::Polyline,
            last: Chain::default(),
            units: Units::Metric,
            mark: crate::units::ui_decimal_mark(),
            cursor: v2(0.0, 0.0),
            snaps: vec![],
            snap_idx: 0,
            walls: vec![],
            near: Default::default(),
            align_of: None,
            arcs: vec![],
            link_walls: vec![],
            grid: 1.0,
            radius: 0.15,
            grid_on: true,
            snap_on: true,
            ortho: false,
            ortho_flip: false,
            ortho_axis: None,
            step_held: None,
            arc: false,
            chain: true,
            spline: false,
            flip: false,
            curtain: false,
            layer: Default::default(),
            underlay_segs: Default::default(),
            cloud: None,
            align: Default::default(),
            no_snap: false,
            snap_state: Default::default(),
            guides: true,
            profile: crate::snap::SnapProfile::ALL,
            pin_armed: None,
            plane: None,
            picked: false,
            half: 0.0,
            pick_face: false,
            wall_ids: vec![],
            lp: Default::default(),
        }
    }

    /// No chain, typed number or rectangle in progress: Esc has nothing left to cancel.
    pub fn is_idle_in(&self, dr: &WallDraft) -> bool {
        dr.points.is_empty()
            && dr.input.is_empty()
            && dr.rect_start.is_none()
    }

    /// The wall tool's own arm request (its mode); the wall session begins from it. Whether
    /// any tool draws is `Editor::tool_armed` (the session).
    pub fn armed(&self) -> bool {
        self.mode != Mode::Select
    }

    /// What the last query draws: a session's chain or the wall tool's own mode.
    /// Previews and refinements read this, so a session draws without arming the wall.
    pub fn kind(&self) -> Mode {
        if self.last.own || self.last.kind == Mode::Select {
            self.mode
        } else {
            self.last.kind
        }
    }

    /// The draft is the session's: the editor clears it with the mode (`Editor::set_mode`).
    pub fn set_mode(&mut self, m: Mode) {
        self.reset_state();
        self.mode = m;
        self.picked = false;
        self.flip = false;
    }

    pub fn reset_in(&mut self, dr: &mut WallDraft) {
        *dr = WallDraft::default();
        self.reset_state();
    }

    /// The tool's own drawing state (snaps, pin, pick set, last query) without a draft.
    pub fn reset_state(&mut self) {
        self.lp.pick_chain = false;
        self.snap_idx = 0;
        // a candidate from the last hover would draw its marker after the tool is gone
        self.snaps.clear();
        self.snap_state.acquired.clear();
        self.pin_armed = None;
        // a session's chain from before would keep drawing its preview
        self.last = Chain::default();
        self.ortho_axis = None;
        self.step_held = None;
    }

    pub fn is_drawing_in(&self, dr: &WallDraft) -> bool {
        !dr.points.is_empty() || dr.rect_start.is_some()
    }

    fn from_in(&self, dr: &WallDraft) -> Option<V2> {
        match self.mode {
            Mode::Rect => dr.rect_start,
            _ => dr.points.last().copied(),
        }
    }

    /// Current point with snapping and angle lock applied.
    pub fn snapped_in(&self, dr: &WallDraft) -> V2 {
        let p = self.snaps.get(self.snap_idx).map_or(self.cursor, |s| s.p);
        match (dr.lock_angle, self.query_from_in(dr)) {
            (Some(a), Some(f)) => {
                let d = dir_deg(a);
                f + d * crate::snap::dot(p - f, d).max(0.0)
            }
            // the held axis (a rectangle needs both: `update` leaves it none there); object points and
            // guides keep their place, everything else goes onto the axis (`angle_aid`)
            (None, Some(f)) => match (self.ortho_axis, self.snaps.get(self.snap_idx)) {
                (Some(_), Some(s)) if crate::angle_aid::binding(s.kind) && !s.kind.slides() => p,
                (Some(ax), _) => crate::angle_aid::project(f, ax, p),
                _ => p,
            },
            _ => p,
        }
    }

    pub fn snap(&self) -> Option<Snap> {
        self.snaps
            .get(self.snap_idx)
            .copied()
            .filter(|s| s.kind != SnapKind::Free)
    }

    /// Cursor and snap candidates for the wall draft.
    pub fn track_in(&mut self, dr: &mut WallDraft, p: V2) {
        let from = self.from_in(dr).map(|f| v3(f.x, f.y, self.snap_state.z));
        let pts = dr.points.clone();
        let locked = dr.lock_angle.is_some();
        self.track_chain(
            p,
            Chain {
                pts,
                from,
                refine: true,
                aim: true,
                own: true,
                kind: self.mode,
                locked,
                ray: dr.lock_angle.map(dir_deg),
            },
        );
    }

    /// Cursor and snap candidates for the chain of session `c`.
    pub fn track_chain(&mut self, p: V2, c: Chain) {
        self.last = c;
        self.update(p);
    }

    /// Draft of a session's chain `pts` with the rubber segment to the snapped point.
    pub fn chain_preview(&self, pts: &[V2]) -> Vec<(V2, V2)> {
        if self.kind() != Mode::Polyline || self.arc || self.spline {
            return vec![];
        }
        let e = self.snapped_in(&NO_DRAFT);
        let mut s: Vec<(V2, V2)> = pts.windows(2).map(|w| (w[0], w[1])).collect();
        if let Some(&l) = pts.last() {
            if (e - l).len() >= MIN_LEN {
                s.push((l, e));
            }
        }
        s
    }

    /// The start point of the segment being drawn: the wall's live, a session's from its query.
    pub fn query_from_in(&self, dr: &WallDraft) -> Option<V2> {
        match self.last.own {
            true => self.from_in(dr),
            false => self.last.from_xy(),
        }
    }

    /// The strict orthogonal lock is in force: the status-bar switch, off while Shift is held.
    pub fn ortho_on(&self) -> bool {
        self.ortho && !self.ortho_flip
    }

    /// The segment being drawn is a straight one the direction aids apply to (not an arc, a spline
    /// or a rectangle).
    /// [`Self::snap_walls`] for a cursor move: the walls of the level within `r` of `p` only.
    pub(crate) fn walls_around(&self, p: V2, r: f64) -> Vec<SnapWall> {
        if self.near.len() != self.walls.len() {
            return self.snap_walls().into_owned();
        }
        let slots = self.near.slots(p, r);
        let mut out = Vec::with_capacity(slots.len() + self.link_walls.len());
        for i in slots {
            let w = self.walls[i];
            if self.arcs.iter().any(|a| a.0 == i) {
                out.extend([w.a, w.b].map(|p| SnapWall { a: p, b: p, half: 0.0, mid: 0.0 }));
            } else {
                out.push(w);
            }
        }
        out.extend_from_slice(&self.link_walls);
        out
    }

    fn refresh_align(&mut self) {
        let indexed = self.near.len() == self.walls.len();
        let of = indexed.then(|| (self.near.stamp(), self.link_walls.as_ptr() as usize, self.link_walls.len()));
        if of.is_some() && of == self.align_of {
            return;
        }
        self.align.refresh(&straight_walls(&self.walls, &self.link_walls, &self.arcs));
        self.align_of = of;
    }

    fn straight(&self) -> bool {
        self.last.aim && !self.arc && !self.spline && self.kind() == Mode::Polyline
    }

    /// The axis the segment from the chain's last point is held on, for the cursor `p`.
    fn aim_axis(&mut self, p: V2, frame: Option<(V2, Vec<f64>)>) {
        let held = self.ortho_axis.take();
        let Some((f, bases)) = frame
            .filter(|_| self.straight() && self.ortho_on() && !self.no_snap && !self.last.locked)
        else {
            return;
        };
        self.ortho_axis = crate::angle_aid::nearest_axis(p - f, &bases, None, held);
    }

    fn update(&mut self, p: V2) {
        self.cursor = p;
        if self.mode == Mode::Select && self.last.own {
            // selecting is not drawing: no candidate, no mark, and a click picks under the cursor
            self.snaps = vec![Snap { p, kind: SnapKind::Free }];
            self.snap_idx = 0;
            self.snap_state.held = None;
            self.ortho_axis = None;
            return;
        }
        let grid = if self.grid_on && !self.no_snap { self.grid } else { 0.0 };
        if !self.snap_on {
            // object snaps off: the grid (its own toggle) and the free point stay
            let ctx = SnapCtx {
                walls: &[],
                draft: &[],
                from: None,
                grid,
                radius: self.radius,
            };
            self.snaps = candidates(&ctx, p);
            self.snap_idx = 0;
            let frame = self.last.from_xy().map(|f| (f, crate::angle_aid::frames(f, &self.last.pts, &[])));
            self.aim_axis(p, frame);
            return;
        }
        let close = self.walls_around(p, self.radius);
        let ctx = SnapCtx {
            walls: &close,
            draft: &self.last.pts,
            from: self.last.from_xy(),
            grid,
            radius: self.radius,
        };
        self.snaps = candidates(&ctx, p);
        let frame = self.last.from_xy().map(|f| {
            let joined = self.walls_around(f, crate::angle_aid::JOIN_M);
            (f, crate::angle_aid::frames(f, &self.last.pts, &joined))
        });
        // the fixed 45-degree answer gives way to the configured step, measured from the frames
        // of the chain and of the walls it belongs to (and to the orthogonal lock)
        if let (Some(f), true) = (self.last.from_xy(), self.straight()) {
            self.snaps.retain(|s| !matches!(s.kind, SnapKind::Angle(_)));
            // a locked angle is a typed value: no step moves the point along it
            if !self.ortho && !self.ortho_flip && !self.no_snap && !self.last.locked {
                let bases = frame.as_ref().map_or_else(Vec::new, |(_, b)| b.clone());
                let step = crate::angle_aid::effective_step();
                let pulled = crate::angle_aid::step_candidate(
                    f,
                    p,
                    &bases,
                    step,
                    self.radius,
                    grid,
                    self.step_held,
                );
                self.step_held = pulled.map(|(_, h)| h);
                if let Some((s, _)) = pulled {
                    crate::snap::merge(&mut self.snaps, vec![s], p);
                }
            }
        }
        self.refresh_align();
        let extra = self.align.candidates(&self.last.pts, p, self.radius);
        if !extra.is_empty() {
            crate::snap::merge(&mut self.snaps, extra, p);
        }
        if !self.underlay_segs.is_empty() {
            let extra = crate::snap::underlay_candidates(&self.underlay_segs, p, self.radius);
            crate::snap::merge(&mut self.snaps, extra, p);
        }
        if let Some(s) = &self.cloud {
            let extra = crate::pointcloud_fit::plan_snaps(s, p, self.radius);
            if !extra.is_empty() {
                crate::snap::merge(&mut self.snaps, extra, p);
            }
        }
        let mut bent = vec![];
        for (_, c) in self.arcs.iter().filter(|(_, c)| c.near(p, self.radius)) {
            c.snaps(p, self.last.from_xy(), self.radius, &mut bent);
        }
        if !bent.is_empty() {
            crate::snap::merge(&mut self.snaps, bent, p);
        }
        let datum: Vec<(V2, V2, SnapKind)> = self
            .datum_lines()
            .chain(close.iter().map(|w| (w.a, w.b, SnapKind::WallAxis)))
            .filter(|l| (crate::snap::closest_on_segment(p, l.0, l.1).0 - p).len() <= self.radius)
            .collect();
        if !datum.is_empty() {
            let extra = crate::snap::datum_candidates(&datum, p, self.radius);
            crate::snap::merge(&mut self.snaps, extra, p);
        }
        if self.guides {
            let near: Vec<(V2, V2)> = self
                .walls_around(p, crate::snap::EXT_REACH)
                .iter()
                .filter(|w| (crate::snap::closest_on_segment(p, w.a, w.b).0 - p).len() <= crate::snap::EXT_REACH)
                .map(|w| (w.a, w.b))
                .collect();
            let mut extra = crate::snap::extension_candidates(&near, p, self.radius);
            if let Some(f) = self.last.from_xy() {
                extra.extend(crate::snap::parallel_candidates(&near, f, p, self.radius));
            }
            if !extra.is_empty() {
                crate::snap::merge(&mut self.snaps, extra, p);
            }
        }
        if !self.snap_state.acquired.is_empty() {
            let extra = crate::snap::tracking_candidates(&self.snap_state.acquired_points(), p, self.radius);
            crate::snap::merge(&mut self.snaps, extra, p);
        }
        // the step lies on the cursor ray: under an angle lock it would move the point along the lock
        let step = crate::snap::equal_step_candidate(&self.last.pts, p, self.radius);
        if let Some(s) = step.filter(|_| !self.last.locked) {
            crate::snap::merge(&mut self.snaps, vec![s], p);
        }
        self.aim_axis(p, frame);
        crate::snap_refine::refine_tool(self, p);
        // closing an outline on its first point always wins over the pull
        if let (true, [first, rest @ ..]) = (
            self.straight() && self.last.pts.len() >= 3,
            self.last.pts.as_slice(),
        ) {
            let close = crate::snap_refine::closing_radius(
                *first,
                rest.iter().copied(),
                self.radius.max(1e-3),
            );
            if (*first - p).len() <= close {
                crate::snap::merge(
                    &mut self.snaps,
                    vec![Snap {
                        p: *first,
                        kind: SnapKind::Endpoint,
                    }],
                    p,
                );
            }
        }
        if let (Some(d), Some(f)) = (self.last.ray, self.last.from_xy()) {
            self.on_ray(f, d, p);
        }
        // on the held axis a nearest-on-line answer would be projected off its line: it stays out,
        // and the crossing of the axis with the line takes its place
        if let (Some(ax), Some(f)) = (self.ortho_axis, self.last.from_xy()) {
            self.snaps.retain(|s| !crate::angle_aid::on_line(s.kind));
            let cross = crate::snap_refine::ray_crossings(self, f, crate::angle_aid::project(f, ax, p));
            crate::snap::merge(&mut self.snaps, cross, p);
            // a guide is kept only where the axis crosses it within reach, so the point lies on both
            let (at, reach) = (crate::angle_aid::project(f, ax, p), self.radius);
            self.snaps.retain_mut(|s| {
                if !(s.kind.slides() && crate::angle_aid::binding(s.kind)) {
                    return true;
                }
                let cross = crate::angle_aid::guide_cross(f, ax, s.kind, s.p);
                match cross.filter(|q| (*q - at).len() <= reach) {
                    Some(q) => {
                        s.p = q;
                        true
                    }
                    None => false,
                }
            });
        }
        self.snaps = self.profile.gate(std::mem::take(&mut self.snaps));
        self.hold_best(p);
    }

    /// Answers under a typed angle: each lies on the ray, where the click will place it. Lines
    /// answer with their crossing, points with their foot on the ray.
    fn on_ray(&mut self, f: V2, d: V2, p: V2) {
        let foot = |q: V2| f + d * (q - f).dot(d).max(0.0);
        self.snaps.retain(|s| s.kind == SnapKind::Free || (crate::angle_aid::binding(s.kind) && !s.kind.slides()));
        for s in self.snaps.iter_mut().filter(|s| s.kind != SnapKind::Free) {
            s.p = foot(s.p);
        }
        let cross = crate::snap_refine::ray_crossings(self, f, foot(p));
        crate::snap::merge(&mut self.snaps, cross, p);
    }

    /// Pick the answer through `SnapState` (hysteresis, override, Alt hold) and point `snap_idx` at it;
    /// a held hit that left the radius but not 1.5 r is put back at the front of the list.
    fn hold_best(&mut self, p: V2) {
        use crate::snap_core::{Hold, SnapHit};
        let hits: Vec<SnapHit> = self.snaps.iter().map(|s| SnapHit::at(*s, self.snap_state.z)).collect();
        let hold = Hold { free: self.no_snap };
        let hit = self.snap_state.resolve(p, self.radius, &hits, hold);
        let at = self.snaps.iter().position(|s| s.kind == hit.kind && s.p == hit.xy());
        self.snap_idx = match at {
            Some(i) => i,
            None => {
                self.snaps.insert(0, Snap { p: hit.xy(), kind: hit.kind });
                0
            }
        };
    }

    /// Centre of the pin chip next to the current hit, when its kind can be pinned. The chip sits
    /// inside the 1.5 r hold, so reaching it keeps the hit.
    pub fn pin_chip(&self) -> Option<V2> {
        let s = self.snap()?;
        // the chip is drawn in plan; its rules know straight walls, and not the step of a chain
        let straight = self.mode == Mode::Rect || (self.mode == Mode::Polyline && !self.arc && !self.spline);
        let can = self.plane.is_none() && self.last.own && straight && !self.curtain && s.kind != SnapKind::EqualStep;
        (can && self.profile.pin && crate::snap_pin::pin_kind(s.kind).is_some())
            .then(|| s.p + ddc_geom::v2(0.7 * self.radius, 0.7 * self.radius))
    }

    /// Height above the level of the plane being drawn on.
    pub fn lift(&self) -> f64 {
        self.plane.unwrap_or(0.0)
    }

    fn on_chip(&self, p: V2) -> bool {
        self.pin_chip().is_some_and(|c| (c - p).len() <= 0.5 * self.radius)
    }

    /// The armed pin goes with the point being placed at `p`.
    fn pin_point(&mut self, dr: &mut WallDraft, p: V2) {
        dr.drop_pins();
        if let Some(h) = self.pin_armed.take() {
            dr.pins.push(crate::snap_core::SnapHit::at(Snap { p, kind: h.kind }, h.p.z));
        }
    }

    /// The draft is handed over to be built: only its pins are left, for the step that builds it.
    fn hand_over(&mut self, dr: &mut WallDraft) {
        let pins = std::mem::take(&mut dr.pins);
        self.reset_in(dr);
        dr.pins = pins;
    }

    /// A click on the chip arms (or disarms) the pin of the current hit; true when absorbed.
    fn pin_click(&mut self, p: V2) -> bool {
        match self.snap() {
            Some(s) if self.on_chip(p) => {
                self.pin_armed = match self.pin_armed {
                    Some(_) => None,
                    None => Some(crate::snap_core::SnapHit::at(s, self.snap_state.z)),
                };
                true
            }
            _ => false,
        }
    }

    /// Clock tick (ms): a rest of 300 ms on a point captures it for guides, or releases it.
    pub fn tick(&mut self, now_ms: u64) {
        let hit = self.snap().map(|s| crate::snap_core::SnapHit::at(s, self.snap_state.z));
        if self.snap_state.dwell(hit.as_ref(), now_ms) {
            self.update(self.cursor);
        }
    }

    /// A rest on a point still runs its 300 ms.
    pub fn dwelling(&self) -> bool {
        self.snap_state.waiting()
    }

    /// Shift+M and friends: only this kind answers until the next click (`None` clears it).
    pub fn set_snap_override(&mut self, kind: Option<SnapKind>) {
        self.snap_state.over = kind.map(crate::snap_core::Override);
    }

    pub fn handle_in(&mut self, dr: &mut WallDraft, e: Event) -> Outcome {
        if self.mode == Mode::PickLine {
            return self.pick_handle(e);
        }
        match e {
            Event::Move(p) => {
                self.track_in(dr, p);
                Outcome::Nothing
            }
            Event::Click(p) => {
                if self.pin_click(p) {
                    return Outcome::Nothing;
                }
                self.track_in(dr, p);
                self.click_in(dr)
            }
            // the click on the chip follows: it is no corner
            Event::Press(p) if self.on_chip(p) => Outcome::Nothing,
            Event::Press(p) => {
                self.track_in(dr, p);
                if self.mode == Mode::Rect && dr.rect_start.is_none() {
                    let s = self.snapped_in(dr);
                    self.pin_point(dr, s);
                    dr.rect_start = Some(s);
                }
                Outcome::Nothing
            }
            Event::Release(p) => {
                self.track_in(dr, p);
                match dr.rect_start {
                    Some(s) if self.mode == Mode::Rect && self.rect_ok(s, self.rubber_end_in(dr)) => {
                        let e = self.rubber_end_in(dr);
                        self.commit_rect_in(dr, s, e)
                    }
                    _ => Outcome::Nothing,
                }
            }
            Event::Char(c) => {
                // Shift+M: only midpoints answer, until the next click
                if c == 'M' && dr.input.is_empty() {
                    let on = self.snap_state.over.is_none();
                    self.set_snap_override(on.then_some(SnapKind::Midpoint));
                    self.track_in(dr, self.cursor);
                    return Outcome::Nothing;
                }
                let free = dr.input.is_empty();
                // the same keys on the Cyrillic layout
                if matches!(c, 'c' | 'C' | '\u{441}' | '\u{421}') && free {
                    return self.handle_in(dr, Event::Key(Key::Close));
                }
                if c == ' ' && free && matches!(self.mode, Mode::Polyline | Mode::Rect) {
                    self.flip = !self.flip;
                    return Outcome::Nothing;
                }
                let turns = self.mode == Mode::Polyline && self.arc && dr.tangent.is_some() && !dr.points.is_empty();
                if matches!(c, 't' | 'T' | '\u{435}' | '\u{415}') && free && turns {
                    dr.three = !dr.three;
                    dr.points.truncate(1);
                    self.track_in(dr, self.cursor);
                    return Outcome::Nothing;
                }
                if !c.is_control() && self.mode != Mode::Select && dr.input.len() < 64 {
                    dr.input.push(c);
                }
                Outcome::Nothing
            }
            Event::Key(k) => self.key_in(dr, k),
        }
    }

    fn click_in(&mut self, dr: &mut WallDraft) -> Outcome {
        if matches!(self.mode, Mode::Polyline | Mode::Rect) {
            if let Some(why) = half_typed(&dr.typed(), self.units, self.mark) {
                return Outcome::Error(why);
            }
        }
        // a click with `<30` typed goes along that direction, as after Enter
        let turns = self.mode == Mode::Polyline && !self.arc && !self.spline && !dr.points.is_empty();
        if let (true, Ok(Typed::Polar(None, Some(deg)))) = (turns, parse_typed(&dr.typed(), self.units, self.mark)) {
            dr.lock_angle = Some(deg);
            dr.clear_typed();
            self.track_in(dr, self.cursor);
        }
        // a typed length, pair or radius is what the preview shows, so the click places it
        let typed = parse_typed(&dr.typed(), self.units, self.mark).ok();
        // the arc switch outlives the mode: a rectangle is not drawn by it
        let arc = self.arc && self.mode == Mode::Polyline;
        if let (true, Some(t)) = (arc, typed) {
            return self.apply_typed_in(dr, t);
        }
        let p = if arc { self.snapped_in(dr) } else { self.rubber_end_in(dr) };
        self.point_placed();
        match self.mode {
            Mode::Select => Outcome::Pick(p),
            Mode::Rect => match dr.rect_start {
                None => {
                    self.pin_point(dr, p);
                    dr.rect_start = Some(p);
                    Outcome::Nothing
                }
                Some(s) if self.rect_ok(s, p) => self.commit_rect_in(dr, s, p),
                Some(_) => Outcome::Error("rect zero size".into()),
            },
            Mode::Polyline if self.arc => self.arc_click_in(dr, p),
            Mode::Polyline => self.add_point_in(dr, p),
            Mode::PickLine => self.pick_at(self.cursor),
        }
    }

    /// Arc by points or by typed radius (after start and end).
    fn arc_from_in(&self, dr: &WallDraft, end: V2, radius: Option<f64>) -> Result<ArcAxis, String> {
        self.arc_of_in(dr, &dr.points, end, radius)
    }

    fn arc_of_in(&self, dr: &WallDraft, pts: &[V2], end: V2, radius: Option<f64>) -> Result<ArcAxis, String> {
        let tol = Tol::default();
        let a = pts[0];
        let r = match radius {
            Some(r) => {
                let ccw = (end - a).cross(self.snapped_in(dr) - a) < 0.0;
                ArcAxis::with_radius(a, end, r, ccw, tol)
            }
            None => ArcAxis::through(a, pts[1], end, tol),
        };
        r.map_err(|e| crate::tr("edit_panels.wt.arc_fail", &[("e", e.in_words().as_str())]))
    }

    fn arc_click_in(&mut self, dr: &mut WallDraft, p: V2) -> Outcome {
        if let Some(&last) = dr.points.last() {
            if (p - last).len() < MIN_LEN {
                return Outcome::Error("wall too short".into());
            }
        }
        if let Some((a, t)) = smooth(dr) {
            return match smooth_to(a, t, p) {
                Ok(bulge) => {
                    self.reset_in(dr);
                    if bulge == 0.0 {
                        Outcome::Commit(vec![(a, p)])
                    } else {
                        Outcome::Arc { a, b: p, bulge }
                    }
                }
                Err(m) => Outcome::Error(m),
            };
        }
        if dr.points.is_empty() {
            (dr.tangent, dr.three) = (self.runs_on(p), true);
        }
        if dr.points.len() < 2 {
            dr.points.push(p);
            dr.clear_typed();
            self.track_in(dr, self.cursor);
            return Outcome::Nothing;
        }
        match self.arc_from_in(dr, p, None) {
            Ok(ax) => {
                let a = dr.points[0];
                self.reset_in(dr);
                Outcome::Arc {
                    a,
                    b: p,
                    bulge: ax.bulge,
                }
            }
            Err(m) => Outcome::Error(m),
        }
    }

    /// Arc or spline draft of the chain `pts` (the wall's, a form's or a solid's).
    pub fn arc_preview_of_in(&self, dr: &WallDraft, pts: &[V2]) -> Vec<V2> {
        if self.spline && self.kind() == Mode::Polyline {
            return self.spline_preview_in(dr, pts);
        }
        if !(self.arc && self.kind() == Mode::Polyline) || pts.is_empty() {
            return vec![];
        }
        match self.arc_to_in(dr, pts) {
            Ok((a, b, k)) if k != 0.0 => BulgeRing { pts: vec![a, b], bulges: vec![k, 0.0] }.tessellate(CHORD_SAG),
            Ok((a, b, _)) => vec![a, b],
            Err(line) => line,
        }
    }

    /// Axes of the wall a curve at work makes at the next click: an arc as it is, a spline by its
    /// chords; nothing while the points make no wall yet.
    pub fn curve_axes_in(&self, dr: &WallDraft, pts: &[V2]) -> Vec<(V2, V2, f64)> {
        if self.kind() != Mode::Polyline || pts.is_empty() {
            return vec![];
        }
        if self.spline {
            let line = self.spline_preview_in(dr, pts);
            let wall = pts.len() > 1 && line.len() > 2;
            return line.windows(2).filter(|_| wall).map(|w| (w[0], w[1], 0.0)).collect();
        }
        if !self.arc {
            return vec![];
        }
        let wall = self.arc_to_in(dr, pts).ok();
        wall.filter(|(a, b, _)| (*b - *a).len() >= MIN_LEN).into_iter().collect()
    }

    /// The arc the next click builds, ends and bulge; the plain line through the points when they
    /// make none.
    fn arc_to_in(&self, dr: &WallDraft, pts: &[V2]) -> Result<(V2, V2, f64), Vec<V2>> {
        let e = self.snapped_in(dr);
        if let (1, Some((a, t))) = (pts.len(), smooth(dr)) {
            let typed = parse_typed(&dr.typed(), self.units, self.mark).ok();
            let end = typed.and_then(|v| smooth_end(a, t, e, v).ok()).unwrap_or(e);
            return smooth_to(a, t, end).map(|k| (a, end, k)).map_err(|_| vec![a, end]);
        }
        if pts.len() == 1 {
            return Err(vec![pts[0], e]);
        }
        let radius = match parse_typed(&dr.typed(), self.units, self.mark) {
            Ok(Typed::Polar(Some(r), None)) => Some(r),
            _ => None,
        };
        let end = if radius.is_some() { pts[1] } else { e };
        match self.arc_of_in(dr, pts, end, radius) {
            Ok(ax) => Ok((pts[0], end, ax.bulge)),
            Err(_) => Err(vec![pts[0], pts[1], end]),
        }
    }

    pub fn toggle_arc_in(&mut self, dr: &mut WallDraft) -> Outcome {
        self.switch_in(dr, !self.arc, false)
    }

    pub fn toggle_spline_in(&mut self, dr: &mut WallDraft) -> Outcome {
        self.switch_in(dr, false, !self.spline)
    }

    /// Straight walls, an arc or a spline from here on. What is drawn so far is built and the
    /// chain goes on from its last point.
    fn switch_in(&mut self, dr: &mut WallDraft, arc: bool, spline: bool) -> Outcome {
        let out = self.part_in(dr);
        // the point an arc passes through is no end of a straight wall
        if self.arc && !arc && !spline {
            dr.points.truncate(1);
        }
        (self.arc, self.spline) = (arc, spline);
        if !dr.points.is_empty() {
            self.track_in(dr, self.cursor);
        }
        out
    }

    /// Hands over the whole walls of the chain and leaves it going on from its last point; points
    /// that are no wall yet stay in the draft.
    pub fn part_in(&mut self, dr: &mut WallDraft) -> Outcome {
        let pts = dr.points.clone();
        let n = pts.len();
        if n == 0 {
            self.reset_in(dr);
            return Outcome::Nothing;
        }
        dr.clear_typed();
        dr.lock_angle = None;
        self.point_placed();
        if self.arc || n < 2 || (self.spline && n < 3) {
            return Outcome::Nothing;
        }
        let (l, b) = (pts[n - 2], pts[n - 1]);
        let along = (!self.spline).then(|| (b - l) * (1.0 / (b - l).len()));
        let first = dr.start.unwrap_or(pts[0]);
        dr.drop_pins();
        self.go_on_in(dr, first, b, along);
        match self.spline {
            true => Outcome::Spline(pts),
            false => Outcome::Commit(pts.windows(2).map(|w| (w[0], w[1])).collect()),
        }
    }

    /// The chain begun at `first` goes on from `b`, unless it came back to its start there.
    pub fn go_on_in(&mut self, dr: &mut WallDraft, first: V2, b: V2, tangent: Option<V2>) {
        self.hand_over(dr);
        if !self.chain || (b - first).len() < JOINED {
            return;
        }
        dr.points = vec![b];
        (dr.start, dr.tangent) = (Some(first), tangent);
        self.track_in(dr, self.cursor);
    }

    /// Direction the straight wall that ends at `p` runs on in, when there is exactly one.
    fn runs_on(&self, p: V2) -> Option<V2> {
        let straight = |i: usize| self.arcs.iter().all(|a| a.0 != i);
        let ends = |(i, w): (usize, &SnapWall)| {
            let v = w.b - w.a;
            if !straight(i) || v.len() < MIN_LEN {
                return None;
            }
            let d = v * (1.0 / v.len());
            let at = |q: V2| (q - p).len() < JOINED;
            if at(w.b) { Some(d) } else { at(w.a).then(|| d * -1.0) }
        };
        let mut all = self.walls.iter().enumerate().filter_map(ends);
        let one = all.next()?;
        all.next().is_none().then_some(one)
    }

    /// Axis through the points and the rubber point, as a polyline (straight with two points).
    fn spline_preview_in(&self, dr: &WallDraft, pts: &[V2]) -> Vec<V2> {
        if pts.is_empty() {
            return vec![];
        }
        let mut pts = pts.to_vec();
        let e = self.rubber_end_in(dr);
        if (e - pts[pts.len() - 1]).len() >= MIN_LEN {
            pts.push(e);
        }
        if pts.len() < 3 {
            return pts;
        }
        match ddc_geom::wall_spline::SplineAxis::through(&pts) {
            Ok(ax) => ax.offset_polyline(0.0, CHORD_SAG),
            Err(_) => pts,
        }
    }

    /// End of a spline gesture: three points or more make the wall, fewer are dropped.
    fn finish_spline_in(&mut self, dr: &mut WallDraft) -> Outcome {
        let pts = std::mem::take(&mut dr.points);
        self.reset_in(dr);
        if pts.len() >= 3 {
            Outcome::Spline(pts)
        } else if pts.len() == 2 {
            Outcome::Error(crate::tr("spline.wt.three_points", &[]))
        } else {
            Outcome::Nothing
        }
    }

    fn add_point_in(&mut self, dr: &mut WallDraft, p: V2) -> Outcome {
        if let Some(&last) = dr.points.last() {
            if (p - last).len() < MIN_LEN {
                return Outcome::Error("wall too short".into());
            }
        }
        if self.spline {
            dr.points.push(p);
            dr.lock_angle = None;
            dr.clear_typed();
            self.track_in(dr, self.cursor);
            return Outcome::Nothing;
        }
        let closes = match dr.start {
            Some(s) => !dr.points.is_empty() && (p - s).len() < JOINED,
            None => dr.points.len() >= 3 && (p - dr.points[0]).len() < SAME,
        };
        self.pin_point(dr, p);
        if closes {
            return self.finish_in(dr, true);
        }
        dr.points.push(p);
        // a length typed before the first point is that of the wall from it
        let waits = matches!(parse_typed(&dr.typed(), self.units, self.mark), Ok(Typed::Polar(Some(_), _)));
        if dr.points.len() == 1 && waits {
            self.track_in(dr, self.cursor);
            return Outcome::Nothing;
        }
        if !self.chain && dr.points.len() == 2 {
            return self.finish_in(dr, false);
        }
        // off the level each wall is built as it is drawn, one step each
        if self.lift() != 0.0 && dr.points.len() == 2 {
            return self.part_in(dr);
        }
        dr.lock_angle = None;
        dr.clear_typed();
        self.track_in(dr, self.cursor);
        Outcome::Nothing
    }

    /// An arc or a curve too short to be a wall: Esc takes back its last point. A chain of
    /// straight walls ends instead, and what is drawn stays.
    pub fn esc_takes_point(&self, dr: &WallDraft) -> bool {
        let n = dr.points.len();
        self.mode == Mode::Polyline && ((self.spline && n == 2) || (self.arc && !self.spline && n > 1))
    }

    fn key_in(&mut self, dr: &mut WallDraft, k: Key) -> Outcome {
        match k {
            Key::Tab => {
                if !self.snaps.is_empty() {
                    self.snap_idx = (self.snap_idx + 1) % self.snaps.len();
                }
                Outcome::Nothing
            }
            Key::Backspace => {
                if dr.input.pop().is_none() && std::mem::take(&mut dr.tail).is_empty() {
                    if self.mode == Mode::Rect {
                        dr.rect_start = None;
                    } else {
                        dr.points.pop();
                        if dr.points.is_empty() {
                            self.reset_in(dr);
                        }
                    }
                    dr.lock_angle = None;
                    self.track_in(dr, self.cursor);
                }
                Outcome::Nothing
            }
            Key::Escape => {
                if !dr.typed().is_empty() {
                    dr.clear_typed();
                    Outcome::Nothing
                } else if dr.lock_angle.take().is_some() {
                    self.track_in(dr, self.cursor);
                    Outcome::Nothing
                } else if self.esc_takes_point(dr) {
                    dr.points.pop();
                    self.track_in(dr, self.cursor);
                    Outcome::Nothing
                } else if self.mode == Mode::Polyline && self.spline {
                    self.finish_spline_in(dr)
                } else if self.mode == Mode::Polyline && !self.arc {
                    self.finish_in(dr, false)
                } else {
                    self.reset_in(dr);
                    Outcome::Nothing
                }
            }
            Key::Arc => self.toggle_arc_in(dr),
            // the straight wall back to the start of a chain that has built walls before
            Key::Close if self.mode == Mode::Polyline
                && dr.start.is_some()
                && (dr.points.len() == 1 || !(self.arc || self.spline || dr.points.is_empty())) =>
            {
                self.finish_in(dr, true)
            }
            Key::Close if self.arc || self.spline => Outcome::Nothing,
            Key::Close => match self.mode {
                Mode::Polyline if dr.points.len() >= 3 => self.finish_in(dr, true),
                Mode::Polyline => Outcome::Error("close needs three points".into()),
                _ => Outcome::Nothing,
            },
            Key::Enter => {
                if dr.typed().trim().is_empty() {
                    dr.clear_typed();
                    return match self.mode {
                        // two points are no curve yet: they wait for the third
                        Mode::Polyline if self.spline && dr.points.len() == 2 => {
                            Outcome::Error(crate::tr("spline.wt.three_points", &[]))
                        }
                        Mode::Polyline if self.spline => self.finish_spline_in(dr),
                        Mode::Polyline if !self.arc => self.finish_in(dr, false),
                        Mode::Polyline if dr.start.is_some() && dr.points.len() == 1 => {
                            self.reset_in(dr);
                            Outcome::Nothing
                        }
                        _ => Outcome::Nothing,
                    };
                }
                let r = self.read_typed(dr);
                // a refused entry stays to be corrected; Esc clears it
                match r {
                    Err(e) => Outcome::Error(crate::units::typed_error_text(
                        &e,
                        &dr.typed(),
                        self.mark == DecimalMark::Comma,
                    )),
                    Ok(t) => self.apply_typed_in(dr, t),
                }
            }
        }
    }

    /// The typed text as Enter reads it: the pair of the first point of a line is its place.
    pub fn read_typed(&self, dr: &WallDraft) -> Result<Typed, crate::units::InputError> {
        let first = self.mode == Mode::Polyline && dr.points.is_empty();
        crate::units::parse_typed_point(&dr.typed(), self.units, self.mark, first)
    }

    fn apply_typed_in(&mut self, dr: &mut WallDraft, t: Typed) -> Outcome {
        if self.mode == Mode::Rect {
            let Some(s) = dr.rect_start else {
                return Outcome::Error(crate::tr("edit_panels.wt.rect_corner", &[]));
            };
            let Typed::Pair(w, h) = t else {
                return Outcome::Error(crate::tr("edit_panels.wt.rect_size", &[]));
            };
            let p = s + sized(self.snapped_in(dr) - s, w, h);
            if !self.rect_ok(s, p) {
                return Outcome::Error("rect zero size".into());
            }
            dr.clear_typed();
            return self.commit_rect_in(dr, s, p);
        }
        if self.mode == Mode::Select {
            return Outcome::Nothing;
        }
        if self.arc {
            if let Some((a, along)) = smooth(dr) {
                return match smooth_end(a, along, self.snapped_in(dr), t) {
                    Ok(end) => self.arc_click_in(dr, end),
                    Err(m) => Outcome::Error(m),
                };
            }
            if let Typed::Pair(x, y) = t {
                let p = dr.points.last().map_or(v2(x, y), |&l| l + v2(x, y));
                return self.arc_click_in(dr, p);
            }
            let (Typed::Polar(Some(r), None), 2) = (t, dr.points.len()) else {
                return Outcome::Error(crate::tr("edit_panels.wt.arc_pts", &[]));
            };
            let end = dr.points[1];
            return match self.arc_from_in(dr, end, Some(r)) {
                Ok(ax) => {
                    let a = dr.points[0];
                    self.reset_in(dr);
                    Outcome::Arc {
                        a,
                        b: end,
                        bulge: ax.bulge,
                    }
                }
                Err(m) => Outcome::Error(m),
            };
        }
        let last = dr.points.last().copied();
        let p = match (t, last) {
            (Typed::Pair(x, y), None) => v2(x, y),
            (Typed::Pair(dx, dy), Some(l)) => l + v2(dx, dy),
            (Typed::Polar(_, _), None) => {
                return Outcome::Error(crate::tr("edit_panels.wt.first_pt", &[]))
            }
            (Typed::Polar(None, Some(a)), Some(_)) => {
                dr.lock_angle = Some(a);
                dr.clear_typed();
                return Outcome::Nothing;
            }
            (Typed::Polar(len, ang), Some(l)) => {
                let d = match ang.or(dr.lock_angle) {
                    Some(a) => dir_deg(a),
                    None => {
                        let v = self.snapped_in(dr) - l;
                        if v.len() < SAME {
                            v2(1.0, 0.0)
                        } else {
                            v * (1.0 / v.len())
                        }
                    }
                };
                l + d * len.unwrap_or(0.0)
            }
        };
        self.add_point_in(dr, p)
    }

    fn rect_ok(&self, a: V2, b: V2) -> bool {
        (a.x - b.x).abs() >= MIN_LEN && (a.y - b.y).abs() >= MIN_LEN
    }

    fn commit_rect_in(&mut self, dr: &mut WallDraft, a: V2, b: V2) -> Outcome {
        let c = [a, v2(b.x, a.y), b, v2(a.x, b.y)];
        self.pin_point(dr, b);
        self.hand_over(dr);
        Outcome::Commit((0..4).map(|i| (c[i], c[(i + 1) % 4])).collect())
    }

    fn finish_in(&mut self, dr: &mut WallDraft, close: bool) -> Outcome {
        let mut segs: Vec<(V2, V2)> = dr.points.windows(2).map(|w| (w[0], w[1])).collect();
        if close {
            if let (Some(f), Some(&l)) = (dr.start.or(dr.points.first().copied()), dr.points.last()) {
                if (f - l).len() >= MIN_LEN {
                    segs.push((l, f));
                }
            }
        }
        if segs.is_empty() {
            self.reset_in(dr);
            Outcome::Nothing
        } else {
            dr.drop_pins();
            self.hand_over(dr);
            Outcome::Commit(segs)
        }
    }

    /// Rubber-band point: typed length (if it parses) or the snapped cursor.
    pub fn rubber_end_in(&self, dr: &WallDraft) -> V2 {
        let s = self.snapped_in(dr);
        let Some(l) = self.from_in(dr) else { return s };
        let typed = parse_typed(&dr.typed(), self.units, self.mark);
        match (self.mode, &typed) {
            (Mode::Rect, Ok(Typed::Pair(w, h))) => return l + sized(s - l, *w, *h),
            (Mode::Polyline, Ok(Typed::Pair(dx, dy))) => return l + v2(*dx, *dy),
            _ => {}
        }
        if self.mode == Mode::Polyline {
            if let Ok(Typed::Polar(Some(len), ang)) = typed {
                let v = s - l;
                let d = match ang.or(dr.lock_angle) {
                    Some(a) => dir_deg(a),
                    None if v.len() > SAME => v * (1.0 / v.len()),
                    None => v2(1.0, 0.0),
                };
                return l + d * len;
            }
        }
        s
    }

    /// Draft segments for preview (including the rubber-band one).
    pub fn preview_in(&self, dr: &WallDraft) -> Vec<(V2, V2)> {
        let e = self.rubber_end_in(dr);
        match self.mode {
            Mode::Select => vec![],
            Mode::PickLine => crate::wall_pick::preview(self),
            Mode::Rect => match dr.rect_start {
                Some(a) if self.rect_ok(a, e) => {
                    let c = [a, v2(e.x, a.y), e, v2(a.x, e.y)];
                    (0..4).map(|i| (c[i], c[(i + 1) % 4])).collect()
                }
                _ => vec![],
            },
            Mode::Polyline if self.arc || self.spline => vec![],
            Mode::Polyline => {
                let mut s: Vec<(V2, V2)> = dr.points.windows(2).map(|w| (w[0], w[1])).collect();
                if let Some(&l) = dr.points.last() {
                    if (e - l).len() >= MIN_LEN {
                        s.push((l, e));
                    }
                }
                s
            }
        }
    }
}

/// Start and direction of an arc that leaves the chain smoothly: its end is all it still needs.
fn smooth(dr: &WallDraft) -> Option<(V2, V2)> {
    match (dr.points.as_slice(), dr.tangent) {
        ([a], Some(t)) if !dr.three => Some((*a, t)),
        _ => None,
    }
}

/// Bulge of the arc from `a` along `t` to `end`; 0 when `end` lies straight ahead.
fn smooth_to(a: V2, t: V2, end: V2) -> Result<f64, String> {
    let c = end - a;
    let k = (t.cross(c).atan2(t.dot(c)) / 2.0).tan();
    if k.abs() < 1e-6 {
        return Ok(0.0);
    }
    ArcAxis::new(a, end, k, Tol::default())
        .map(|ax| ax.bulge)
        .map_err(|e| crate::tr("edit_panels.wt.arc_fail", &[("e", e.in_words().as_str())]))
}

/// End of that arc for a typed value: a radius turns toward `toward`, a pair is an offset.
fn smooth_end(a: V2, t: V2, toward: V2, v: Typed) -> Result<V2, String> {
    let c = toward - a;
    let s = if c.len() < SAME { 0.0 } else { t.cross(c).abs() / c.len() };
    match v {
        Typed::Pair(x, y) => Ok(a + v2(x, y)),
        // chord of an arc of radius r that leaves at this angle to the chord
        Typed::Polar(Some(r), None) if s > 1e-3 => Ok(a + c * (2.0 * r * s / c.len())),
        _ => Err(crate::tr("edit_panels.wt.arc_pts", &[])),
    }
}

/// Why a click cannot place the typed `text`: a number was begun and does not read. The text is
/// kept to be corrected; without a digit nothing was typed yet.
pub fn half_typed(text: &str, units: Units, mark: DecimalMark) -> Option<String> {
    if !text.contains(char::is_numeric) {
        return None;
    }
    let e = parse_typed(text, units, mark).err()?;
    Some(crate::units::typed_error_text(&e, text, mark == DecimalMark::Comma))
}

/// The engine with a draft of its own, for tests that drive it without a session.
#[cfg(test)]
pub struct Rig {
    pub t: WallTool,
    pub draft: WallDraft,
}

#[cfg(test)]
impl Rig {
    pub fn new() -> Self {
        Self { t: WallTool::new(), draft: WallDraft::default() }
    }
    pub fn handle(&mut self, e: Event) -> Outcome {
        self.t.handle_in(&mut self.draft, e)
    }
    pub fn track(&mut self, p: V2) {
        self.t.track_in(&mut self.draft, p)
    }
    pub fn reset(&mut self) {
        self.t.reset_in(&mut self.draft)
    }
    pub fn toggle_arc(&mut self) {
        self.t.toggle_arc_in(&mut self.draft);
    }
    pub fn toggle_spline(&mut self) {
        self.t.toggle_spline_in(&mut self.draft);
    }
    pub fn snapped(&self) -> V2 {
        self.t.snapped_in(&self.draft)
    }
    pub fn preview(&self) -> Vec<(V2, V2)> {
        self.t.preview_in(&self.draft)
    }
    pub fn arc_preview(&self) -> Vec<V2> {
        self.t.arc_preview_of_in(&self.draft, &self.draft.points)
    }
    pub fn arc_preview_of(&self, pts: &[V2]) -> Vec<V2> {
        self.t.arc_preview_of_in(&self.draft, pts)
    }
    pub fn rubber_end(&self) -> V2 {
        self.t.rubber_end_in(&self.draft)
    }
    pub fn is_idle(&self) -> bool {
        self.t.is_idle_in(&self.draft)
    }
    pub fn is_drawing(&self) -> bool {
        self.t.is_drawing_in(&self.draft)
    }
}

#[cfg(test)]
impl std::ops::Deref for Rig {
    type Target = WallTool;
    fn deref(&self) -> &WallTool {
        &self.t
    }
}

#[cfg(test)]
impl std::ops::DerefMut for Rig {
    fn deref_mut(&mut self) -> &mut WallTool {
        &mut self.t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(t: &mut Rig, s: &str) -> Outcome {
        for c in s.chars() {
            t.handle(Event::Char(c));
        }
        t.handle(Event::Key(Key::Enter))
    }

    /// The first point typed may lie more than 1000 m from zero; a step from it may not.
    #[test]
    fn a_first_point_is_typed_far_from_zero() {
        let mut t = Rig::new();
        let said = typed(&mut t, "1001000;502000");
        assert_eq!(t.draft.points, vec![v2(1001.0, 502.0)], "{said:?}");
        assert!(matches!(typed(&mut t, "1001000;0"), Outcome::Error(_)));
        assert_eq!(t.draft.points.len(), 1);
    }

    /// A click takes the typed value or says why not; it never drops the text for the cursor.
    #[test]
    fn a_click_keeps_a_mistyped_length_and_follows_a_typed_angle() {
        let mut t = Rig::new();
        t.handle(Event::Click(v2(0.0, 0.0)));
        "3..5".chars().for_each(|c| {
            t.handle(Event::Char(c));
        });
        assert!(matches!(t.handle(Event::Click(v2(4.0, 0.0))), Outcome::Error(_)));
        assert_eq!((t.draft.points.len(), t.draft.input.as_str()), (1, "3..5"));
        t.handle(Event::Key(Key::Escape));
        assert_eq!((t.draft.points.len(), t.draft.input.as_str()), (1, ""));
        "<90".chars().for_each(|c| {
            t.handle(Event::Char(c));
        });
        t.handle(Event::Click(v2(0.4, 3.0)));
        let p = t.draft.points[1];
        assert!(p.x.abs() < 1e-9 && p.y > 2.5, "along the typed direction: {p:?}");
        assert!(t.draft.input.is_empty() && t.draft.lock_angle.is_none());
    }

    #[test]
    fn arc_three_points_bulge_one() {
        let mut t = Rig::new();
        t.handle(Event::Key(Key::Arc));
        assert!(t.arc);
        t.handle(Event::Click(v2(3.0, 0.0)));
        t.handle(Event::Click(v2(0.0, 3.0)));
        let Outcome::Arc { a, b, bulge } = t.handle(Event::Click(v2(-3.0, 0.0))) else {
            panic!("no arc")
        };
        close(a, v2(3.0, 0.0));
        close(b, v2(-3.0, 0.0));
        assert!((bulge - 1.0).abs() < 1e-9, "{bulge}");
        assert!(!t.is_drawing());
    }

    #[test]
    fn arc_collinear_is_error_and_radius_typed() {
        let mut t = Rig::new();
        t.toggle_arc();
        t.handle(Event::Click(v2(0.0, 0.0)));
        t.handle(Event::Click(v2(1.0, 0.0)));
        assert!(matches!(
            t.handle(Event::Click(v2(2.0, 0.0))),
            Outcome::Error(_)
        ));
        assert!(t.is_drawing());
        t.reset();
        t.handle(Event::Click(v2(0.0, 0.0)));
        t.handle(Event::Click(v2(6.0, 0.0)));
        t.handle(Event::Move(v2(3.0, -1.0)));
        let Outcome::Arc { bulge, .. } = typed(&mut t, "3000") else {
            panic!("no arc")
        };
        assert!((bulge.abs() - 1.0).abs() < 1e-9);
        t.handle(Event::Click(v2(0.0, 0.0)));
        t.handle(Event::Click(v2(6.0, 0.0)));
        assert!(matches!(typed(&mut t, "1000"), Outcome::Error(_)));
    }

    fn first_kind(t: &Rig) -> (crate::snap::SnapKind, V2) {
        let s = t.t.snaps[t.t.snap_idx];
        (s.kind, s.p)
    }

    #[test]
    fn wall_draw_snaps_to_grid_axis_and_ref_plane() {
        use crate::snap::SnapKind as K;
        let mut t = Rig::new();
        t.layer.grids = vec![("A".into(), v2(5.0, -10.0), v2(5.0, 10.0))];
        t.track(v2(5.03, 2.0));
        let (k, p) = first_kind(&t);
        assert_eq!(k, K::GridAxis);
        close(p, v2(5.0, 2.0));
        t.layer.grids.clear();
        t.layer.refs = vec![(v2(-10.0, 3.0), v2(10.0, 3.0))];
        t.track(v2(1.0, 3.04));
        let (k, p) = first_kind(&t);
        assert_eq!(k, K::RefPlane);
        close(p, v2(1.0, 3.0));
    }

    #[test]
    fn wall_draw_snaps_to_underlay_line() {
        use crate::snap::SnapKind as K;
        let mut t = Rig::new();
        t.underlay_segs = std::sync::Arc::new(vec![(v2(0.0, 0.0), v2(10.0, 0.0))]);
        t.track(v2(4.1, 0.03));
        let (k, p) = first_kind(&t);
        assert!(matches!(k, K::Nearest), "{k:?}");
        close(p, v2(4.1, 0.0));
    }

    #[test]
    fn wall_draw_face_snap_is_offset_by_half_thickness() {
        use crate::snap::SnapKind as K;
        let mut t = Rig::new();
        t.walls = vec![SnapWall { a: v2(0.0, 0.0), b: v2(10.0, 0.0), half: 0.1, mid: 0.0 }];
        t.track(v2(3.3, 0.11));
        let (k, p) = first_kind(&t);
        assert_eq!(k, K::WallFace);
        close(p, v2(3.3, 0.1));
    }

    fn close(a: V2, b: V2) {
        assert!((a - b).len() < 1e-12, "{a:?} != {b:?}");
    }

    #[test]
    fn polyline_typed_room_and_close() {
        let mut t = Rig::new();
        t.handle(Event::Click(v2(0.0, 0.0)));
        t.handle(Event::Move(v2(2.0, 0.05)));
        assert_eq!(typed(&mut t, "6000"), Outcome::Nothing);
        t.handle(Event::Move(v2(6.02, 1.0)));
        typed(&mut t, "4000");
        t.handle(Event::Move(v2(3.0, 4.03)));
        typed(&mut t, "6000");
        close(t.draft.points[3], v2(0.0, 4.0));
        let Outcome::Commit(s) = t.handle(Event::Char('c')) else {
            panic!("no commit")
        };
        assert_eq!(s.len(), 4);
        close(s[3].1, v2(0.0, 0.0));
        assert!(!t.is_drawing());
    }

    #[test]
    fn leaving_a_tool_clears_the_snap_candidates() {
        let mut t = Rig::new();
        t.track(v2(0.0, 0.0));
        t.handle(Event::Click(v2(1.0, 0.0)));
        t.track(v2(1.0, 0.0));
        t.set_mode(Mode::Select);
        assert!(t.snaps.is_empty() && t.snap().is_none());
    }

    #[test]
    fn a_rejected_length_stays_until_it_is_corrected() {
        let mut t = Rig::new();
        t.handle(Event::Click(v2(0.0, 0.0)));
        for bad in ["0", "-500", "1000000000000", "abc"] {
            assert!(matches!(typed(&mut t, bad), Outcome::Error(_)), "{bad}");
            assert_eq!(t.draft.input, bad, "the refused text stays");
            t.handle(Event::Key(Key::Escape));
            assert!(t.draft.input.is_empty(), "{bad}: left {:?}", t.draft.input);
            assert_eq!(t.draft.points.len(), 1, "{bad}: the start point stays");
        }
        t.handle(Event::Char('5'));
        assert_eq!(t.draft.input, "5", "digits after Esc start fresh");
    }

    #[test]
    fn backspace_escape_and_errors() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut t = Rig::new();
        assert!(matches!(typed(&mut t, "3000"), Outcome::Error(_)));
        t.draft.input.clear();
        t.handle(Event::Click(v2(0.0, 0.0)));
        t.handle(Event::Click(v2(3.0, 0.0)));
        t.handle(Event::Click(v2(3.0, 2.0)));
        t.handle(Event::Key(Key::Backspace));
        assert_eq!(t.draft.points.len(), 2);
        assert!(matches!(typed(&mut t, "abc"), Outcome::Error(m) if m.contains(&crate::app2_fx::fx("wall_position_1"))));
        assert_eq!(t.draft.points.len(), 2, "bad input keeps the draft");
        // a refused entry stays; Esc clears it and an entry still being typed
        assert_eq!(t.draft.input, "abc");
        t.handle(Event::Key(Key::Escape));
        assert!(t.draft.input.is_empty() && t.draft.points.len() == 2);
        t.handle(Event::Char('1'));
        t.handle(Event::Char('2'));
        t.handle(Event::Key(Key::Escape));
        assert!(t.draft.input.is_empty() && t.draft.points.len() == 2);
        assert!(matches!(t.handle(Event::Char('c')), Outcome::Error(_)));
        let Outcome::Commit(s) = t.handle(Event::Key(Key::Escape)) else {
            panic!()
        };
        assert_eq!(s, vec![(v2(0.0, 0.0), v2(3.0, 0.0))]);
        // one point + Esc: cancel without commit
        t.handle(Event::Click(v2(1.0, 1.0)));
        assert_eq!(t.handle(Event::Key(Key::Escape)), Outcome::Nothing);
        assert!(!t.is_drawing());
        // double click on the same point: an error, not a zero-length wall
        t.handle(Event::Click(v2(1.0, 1.0)));
        assert!(matches!(
            t.handle(Event::Click(v2(1.0, 1.0))),
            Outcome::Error(_)
        ));
    }

    /// A typed length from a hand that is a little off the axis still gives a straight wall.
    #[test]
    fn a_typed_wall_is_straight_when_the_hand_is_a_little_off() {
        for step in -13..=13 {
            let a = (f64::from(step) * 0.3).to_radians();
            for far in [1.3, 3.3, 7.7] {
                let mut t = Rig::new();
                t.handle(Event::Click(v2(0.0, 0.0)));
                t.handle(Event::Move(v2(far * a.cos(), far * a.sin())));
                typed(&mut t, "5000");
                close(t.draft.points[1], v2(5.0, 0.0));
            }
        }
    }

    #[test]
    fn angle_typed_and_locked() {
        let mut t = Rig::new();
        t.handle(Event::Click(v2(0.0, 0.0)));
        typed(&mut t, "2000<90");
        close(t.draft.points[1], v2(0.0, 2.0));
        typed(&mut t, "<0");
        assert_eq!(t.draft.lock_angle, Some(0.0));
        // 2.14 m off, within reach of the 2 m equal step: the lock still owns the point
        t.handle(Event::Move(v2(1.3, 3.7)));
        close(t.snapped(), v2(1.3, 2.0));
        assert!(t.snap().is_none_or(|s| s.kind != SnapKind::EqualStep));
        // 3 m from the last point: clear of the equal step (2 m) and of the 45-degree rays
        t.handle(Event::Move(v2(1.3, 4.7)));
        close(t.snapped(), v2(1.3, 2.0));
        typed(&mut t, "1500");
        close(t.draft.points[2], v2(1.5, 2.0));
        typed(&mut t, "@-1500;500");
        close(t.draft.points[3], v2(0.0, 2.5));
    }

    #[test]
    fn imperial_typed() {
        let mut t = Rig::new();
        t.units = Units::Imperial;
        t.handle(Event::Click(v2(0.0, 0.0)));
        t.handle(Event::Move(v2(5.0, 0.0)));
        typed(&mut t, "12'6\"");
        close(t.draft.points[1], v2(3.81, 0.0));
    }

    #[test]
    fn tab_cycles_snaps_and_click_closes_on_start() {
        let mut t = Rig::new();
        t.walls = vec![SnapWall {
            a: v2(0.0, 0.0),
            b: v2(4.0, 0.0),
            half: 0.1, mid: 0.0,
        }];
        t.handle(Event::Move(v2(2.02, 0.05)));
        assert_eq!(t.snap().unwrap().kind, SnapKind::Midpoint);
        t.handle(Event::Key(Key::Tab));
        let k = t.snap().map(|s| s.kind);
        assert_ne!(k, Some(SnapKind::Midpoint));
        for _ in 0..t.snaps.len() - 1 {
            t.handle(Event::Key(Key::Tab));
        }
        assert_eq!(t.snap().unwrap().kind, SnapKind::Midpoint);
        // closing by clicking the start point
        let mut t = Rig::new();
        for p in [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0)] {
            t.handle(Event::Click(v2(p.0, p.1)));
        }
        assert!(
            matches!(t.handle(Event::Click(v2(0.03, 0.02))), Outcome::Commit(s) if s.len() == 3)
        );
    }

    /// Chord 4 m, radius 2.5 m: the arc rises 1 m over the chord, so its bulge is 1 / 2.
    #[test]
    fn a_click_takes_the_typed_radius_of_an_arc_or_says_why_not() {
        let mut t = Rig::new();
        t.toggle_arc();
        let types = |t: &mut Rig, s: &str| s.chars().for_each(|c| drop(t.handle(Event::Char(c))));
        t.handle(Event::Click(v2(0.0, 0.0)));
        types(&mut t, "3000");
        assert!(matches!(t.handle(Event::Click(v2(4.0, 0.0))), Outcome::Error(_)), "a radius before the end");
        assert_eq!((t.draft.points.len(), t.draft.input.as_str()), (1, "3000"));
        t.handle(Event::Key(Key::Escape));
        t.handle(Event::Click(v2(4.0, 0.0)));
        types(&mut t, "2..5");
        assert!(matches!(t.handle(Event::Click(v2(2.0, 1.0))), Outcome::Error(_)));
        assert_eq!((t.draft.points.len(), t.draft.input.as_str()), (2, "2..5"));
        t.handle(Event::Key(Key::Escape));
        for (side, bulge) in [(3.0, -0.5), (-3.0, 0.5)] {
            if t.draft.points.is_empty() {
                t.handle(Event::Click(v2(0.0, 0.0)));
                t.handle(Event::Click(v2(4.0, 0.0)));
            }
            types(&mut t, "2500");
            let Outcome::Arc { a, b, bulge: got } = t.handle(Event::Click(v2(2.0, side))) else { panic!("no arc") };
            close(a, v2(0.0, 0.0));
            close(b, v2(4.0, 0.0));
            assert!((got - bulge).abs() < 1e-9, "{got} on the side {side}");
        }
    }

    /// The same for a rectangle, also when an arc was drawn before it.
    #[test]
    fn a_click_takes_the_typed_size_of_a_rectangle_or_says_why_not() {
        for arc in [false, true] {
            let mut t = Rig::new();
            t.arc = arc;
            t.set_mode(Mode::Rect);
            t.handle(Event::Click(v2(1.0, 1.0)));
            for c in "6000;4..0".chars() {
                t.handle(Event::Char(c));
            }
            assert!(matches!(t.handle(Event::Click(v2(3.0, -1.0))), Outcome::Error(_)));
            assert_eq!((t.draft.rect_start.is_some(), t.draft.input.as_str()), (true, "6000;4..0"));
            t.handle(Event::Key(Key::Escape));
            for c in "6000;4000".chars() {
                t.handle(Event::Char(c));
            }
            let Outcome::Commit(s) = t.handle(Event::Click(v2(3.0, -1.0))) else { panic!("arc {arc}: no walls") };
            let want = [(1.0, 1.0), (7.0, 1.0), (7.0, -3.0), (1.0, -3.0)].map(|p| v2(p.0, p.1));
            assert_eq!(s.len(), 4);
            for (k, (a, b)) in s.into_iter().enumerate() {
                close(a, want[k]);
                close(b, want[(k + 1) % 4]);
            }
        }
    }

    #[test]
    fn rect_drag_and_typed() {
        let mut t = Rig::new();
        t.set_mode(Mode::Rect);
        t.handle(Event::Press(v2(0.0, 0.0)));
        assert_eq!(t.preview().len(), 0);
        t.handle(Event::Move(v2(3.0, 2.0)));
        assert_eq!(t.preview().len(), 4);
        let Outcome::Commit(s) = t.handle(Event::Release(v2(3.0, 2.0))) else {
            panic!()
        };
        assert_eq!(s.len(), 4);
        close(s[1].1, v2(3.0, 2.0));
        // click-click, then typed dimensions toward the cursor
        t.handle(Event::Press(v2(1.0, 1.0)));
        t.handle(Event::Release(v2(1.0, 1.0)));
        t.handle(Event::Move(v2(-2.0, 0.5)));
        // a comma is a decimal or a group in either language, never the size pair
        for mark in [DecimalMark::Point, DecimalMark::Comma] {
            t.mark = mark;
            assert!(matches!(typed(&mut t, "6000,4000"), Outcome::Error(_)), "{mark:?}");
            t.draft.input.clear();
        }
        let Outcome::Commit(s) = typed(&mut t, "6000;4000") else {
            panic!()
        };
        close(s[1].1, v2(-5.0, -3.0));
        t.handle(Event::Press(v2(1.0, 1.0)));
        assert!(matches!(typed(&mut t, "0;4000"), Outcome::Error(_)));
        assert!(matches!(typed(&mut t, "4000"), Outcome::Error(_)));
    }
}
