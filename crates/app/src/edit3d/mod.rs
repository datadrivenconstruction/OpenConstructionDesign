// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Direct editing in 3D: selection of all categories with hover highlight, grips per
//! category ([`grips`]; providers from other modules plug in via [`grips::Provider`]),
//! the move/rotate gizmo ([`gizmo`]), snaps ([`snap`]), work planes
//! ([`plane`]), creation of walls/slabs/columns/beams/roofs on a plane ([`create`]), attach and
//! join/cut by picking ([`host3d`]), window/crossing selection box, measurement ([`measure`]),
//! temporary dimensions with value entry.
//! One action is one undo step: a grip uses `run_op`, a compound move uses `apply_ext`.

pub mod along;
pub mod comp_dims;
pub mod joint_view;
pub mod create;
pub mod del3d;
pub mod detail3d;
pub mod exact;
pub mod gap_live;
pub mod gizmo;
pub mod grips;
pub mod host3d;
pub mod math;
pub use ddc_view::chain as measure;
pub mod measure_saved;
pub mod measure_tool;
#[cfg(test)]
mod measure_tests;
pub mod mep_draw;
pub mod mep_grips;
pub mod mesh_inst;
pub mod mirror_array;
pub mod paint;
pub mod pick;
mod pick_fast;
pub mod plane;
pub mod plan_route;
mod ports;
#[cfg(test)]
#[path = "game_pick_tests.rs"]
mod game_pick_tests;

#[cfg(test)]
#[path = "nav_scheme_tests.rs"]
mod nav_scheme_tests;
pub mod ramp3d;
mod room3d;
pub mod scene3d;
pub mod sel_outline;
pub mod snap;
pub mod snap_exact;
pub mod struct3d;
pub mod wp_win;
mod zone_shaft3d;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_draw3d;
#[cfg(test)]
mod tests_roof_host;
#[cfg(test)]
mod tests_ai_edit;
#[cfg(test)]
mod tests_view3d;
pub mod xform;
#[cfg(test)]
mod xform_fuzz;
#[cfg(test)]
mod xform_once_tests;

use std::sync::{Arc, OnceLock};

use ddc_render::glam::Vec3;
use ddc_render::{Aabb, Ray, Scene};
use ddc_ui::i18n::{Catalog, Lang};
use egui::{self, Modifiers, Pos2, Rect, Sense, Stroke, Vec2};

use crate::editor::{Editor, OpFn, Sel};
use crate::shell::EditorApp;
use crate::viewport::Viewport;
use grips::{Axis3, Grip3};
use math::{ray_line, ray_plane, round_to, Cam};
use pick::{Bodies, Cat, Src, Target};
use plane::WorkPlane;
use snap::{Snap, SnapKind};
use xform::Xform;

static CATALOG: OnceLock<Catalog> = OnceLock::new();

/// Label by key in the UI language.
pub fn tr(ru: bool, key: &str) -> String {
    let lang = crate::flag_lang(ru);
    CATALOG
        .get_or_init(|| Catalog::new(Lang::En))
        .t_in(lang, key)
}

/// Error text for the status line: `e3d.err.*` keys are translated, anything else is shown as is.
pub fn err_text(ru: bool, e: &ddc_model::Error) -> String {
    match e {
        ddc_model::Error::Invalid(k) if k.starts_with("e3d.err.") || k.starts_with("mep.err.") => tr(ru, k),
        e => crate::said(e),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Select,
    /// Box: left to right is a window, right to left is a crossing.
    Box,
    Measure,
    Create(create::Kind),
    /// Work plane from the face under the cursor.
    Face,
    /// Work plane from three points.
    Pick3,
    Mirror,
    Array,
    /// Duct, pipe or cable tray run (`mep_draw`).
    Mep(mep_draw::Kind),
    /// Attach walls, join/unjoin/cut geometry by picking elements.
    Host(host3d::Op),
}

impl Tool {
    fn key(self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Box => "box",
            Tool::Measure => "measure",
            Tool::Create(create::Kind::Wall) => "wall",
            Tool::Create(create::Kind::Floor) => "floor",
            Tool::Create(create::Kind::Column) => "column",
            Tool::Create(create::Kind::Beam) => "beam",
            Tool::Create(create::Kind::Roof) => "roof",
            Tool::Host(op) => op.key(),
            Tool::Face => "face",
            Tool::Pick3 => "pick",
            Tool::Mirror => "mirror",
            Tool::Array => "array",
            Tool::Mep(_) => "mep",
        }
    }

    fn snaps(self) -> bool {
        !matches!(self, Tool::Select | Tool::Box | Tool::Face | Tool::Host(_))
    }

    /// Command the ribbon lights for the tool (resolved id: `mod.measure` aliases
    /// `e3d.measure`; mirror and array share the plan commands, see `mirror_array::route`).
    pub fn command(self) -> Option<&'static str> {
        Some(match self {
            Tool::Select => return None,
            Tool::Box => "e3d.box",
            Tool::Measure => "e3d.measure",
            Tool::Create(create::Kind::Wall) => "e3d.wall",
            Tool::Create(create::Kind::Floor) => "e3d.floor",
            Tool::Create(create::Kind::Column) => "e3d.column",
            Tool::Create(create::Kind::Beam) => "e3d.beam",
            Tool::Create(create::Kind::Roof) => "e3d.roof",
            Tool::Host(op) => op.command(),
            Tool::Face => "e3d.wp_face",
            Tool::Pick3 => "e3d.wp_pick",
            Tool::Mirror => "mod.mirror",
            Tool::Array => "mod.array",
            Tool::Mep(k) => k.command(),
        })
    }
}

/// Keys taken from the shortcuts while 3D is busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key3 {
    Esc,
    Tab,
    Enter,
    Back,
    Delete,
    Copy,
    Char(char),
}

/// What a click or a frame does with the selection there is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SelMods {
    Replace,
    Add,
    Remove,
    /// Ctrl in the other mouse schemes: adds, and takes out what is selected already.
    Toggle,
}

impl SelMods {
    fn of(m: &Modifiers) -> Self {
        match (crate::nav_scheme::is_pro(), m.shift, m.ctrl) {
            (true, true, _) => SelMods::Remove,
            (true, false, true) => SelMods::Add,
            (false, _, true) => SelMods::Toggle,
            _ => SelMods::Replace,
        }
    }
}

/// Action after drag handling (once the borrow of `drag` has ended).
enum After {
    None,
    Grip,
    Gizmo,
    Drop,
    Click,
    Box(Rect, bool),
}

#[derive(Clone, Debug)]
enum Drag3 {
    Grip { g: Grip3, to: Vec3, ok: bool },
    Gizmo { d: gizmo::Drag, x: Option<Xform> },
    Box { from: Pos2 },
}

#[derive(Default)]
pub struct Edit3d {
    /// Dimension arrows of the selected family instance.
    pub comp_dims: comp_dims::CompDims,
    pub tool: Tool,
    /// Show the gizmo at the selection.
    pub gizmo: bool,
    /// Snaps enabled (otherwise only the plane point).
    pub snaps_off: bool,
    pub mask: snap::Mask,
    /// Family profile of the active tool; narrows `mask` (one source with the plan).
    pub profile: crate::snap::SnapProfile,
    /// Selection in 3D: targets of the editor's shared selection and targets without `Sel` (roofs, columns, ...).
    pub sel: Vec<Target>,
    mirror: Vec<Sel>,
    /// Replaces `sel_outline::OUTLINE_SEGMENTS` (tests).
    pub outline_budget: Option<usize>,
    pub hover: Option<Target>,
    /// Scene point under the cursor (body hit, else work plane); the 3D paste anchor.
    pub cursor_pt: Option<Vec3>,
    bodies: Option<Bodies>,
    grids: Vec<((f64, f64), (f64, f64))>,
    /// Exact curves and surfaces behind bodies (rebuilt with the bodies).
    shapes: Vec<exact::Shape3>,
    pub plane: WorkPlane,
    plane_user: bool,
    cycle: usize,
    cycle_at: Option<Pos2>,
    snap: Option<Snap>,
    drag: Option<Drag3>,
    /// Set while the running gizmo drag was started by a press on a selected element.
    body: Option<BodyDrag>,
    /// The frame number and the active level of the last drawn frame: a drag lives between two
    /// frames in a row of one level.
    seen: (u64, i64),
    typing: Option<String>,
    /// The frame whose right click ended a chain: that click opens no menu.
    right_used: Option<u64>,
    /// Temporary hide of the app: what it hides among pick-only bodies (rooms) is not picked.
    pub vis: crate::isolate::Vis,
    pub vis_key: Option<crate::isolate::VisKey>,
    /// The last transform the cursor gave the running gizmo drag.
    drag_dir: Option<Xform>,
    /// Value entry for a grip's temporary dimension (its role: the number changes after undo).
    edit_dim: Option<grips::Role3>,
    create: Option<create::Create>,
    /// Type and options of the element drawn off the level plane.
    own: Option<create::Own>,
    measure: measure::Measure,
    ms: measure_saved::State,
    pick3: Vec<Vec3>,
    /// Snapped points of the measured chain with their model plan coordinates.
    measure_held: Vec<(Vec3, (f64, f64))>,
    keys: Vec<Key3>,
    /// Scope last handed to the editor's interaction (`sync_scope`).
    ix_last: crate::interact::Scope,
    pub ru: bool,
    grip_cache: Option<((u64, [u64; 3]), Target, Vec<Grip3>)>,
    /// Copies just made: what and how.
    made: crate::modify_tools::Series<(Vec<Target>, Xform)>,
    /// Gap rules of the selection (`gap_live`).
    gaps: gap_live::Gaps,
    along: along::Followers,
    /// Targets of `scene3d` parts in the view scene (element `EXT_BASE + k`).
    pub(crate) ext: Vec<Target>,
    /// Scene part builds kept between frames (`scene3d::compose_with`).
    pub cache: scene3d::Cache,
    /// Scene build number: pick bodies are rebuilt for each one.
    gen: u64,
    /// The 3D view rectangle from the last frame (Tab is captured only over it).
    rect: Option<Rect>,
    /// Active level elevation the user's work plane is tied to.
    plane_elev: f64,
    /// Plan point of the model at the scene's zero, for which `plane` is stored.
    plane_zero: (f64, f64),
    /// Mirror and Array tools.
    ma: mirror_array::State,
    mep: mep_draw::State,
    /// Cursor of the last frame in model coordinates (`interact::View3dAdapter`).
    pub pointer: Option<crate::interact::Pointer>,
    /// Plan tool armed for 3D creation on the level plane (`plan_route`), and the screen
    /// position of the last move sent to it.
    plan_tool: Option<create::Kind>,
    plan_last: Option<[f32; 2]>,
    /// What the direction aids hold between two moves of a grip drag.
    aim3: crate::angle_aid::Aim,
    /// Model elevation of the first point of the running modify session (move, rotate…).
    plan_z: Option<f64>,
    /// Picks of the attach and join/cut tools.
    host: host3d::State,
    /// A click on another level's body: selected once that level's scene is built.
    reclick: Option<Reclick>,
    /// The last plain click, for `links_ui::pick`: the scene point on a linked model, or none.
    pub link_click: Option<Option<Vec3>>,
    /// Ray hits of the last frame under their key: an idle cursor and camera cost no pick.
    hit_memo: pick_fast::HitMemo,
    /// The same for the thin element beside the pointer.
    thin_memo: pick_fast::HitMemo,
}

/// Screen distance (px) below which a press and its release are a click and not a drag.
const DRAG_PX: f32 = 4.0;

/// A press on the body of a selected element: a drag only once the pointer has left the press.
#[derive(Clone, Copy, Debug)]
struct BodyDrag {
    press: Pos2,
    live: bool,
}

/// A click that made another level active; `ray` is in model z (the scene frame moves with the level).
#[derive(Clone, Copy, Debug)]
struct Reclick {
    level: i64,
    target: Option<Target>,
    ray: Ray,
    /// The clicked point, model z: what was seen there is what gets selected.
    at: Vec3,
    gen: u64,
    frames: u8,
}

/// Frames a level switch may take to build its scene before the pending click is dropped.
const RECLICK_FRAMES: u8 = 120;

/// The level a click on another level's point `p` under ray `r` makes active, and the scene part
/// hit there: a part names its own level, anything else (walls, slabs) goes by the height of `p`.
fn level_of_click(c: &scene3d::Cache, ed: &Editor, r: &Ray, p: Vec3) -> Option<(i64, Option<Target>)> {
    match c.other_level_part(ed.level, r).filter(|(t, ..)| (r.at(*t) - p).length() < 0.05) {
        Some((_, level, target)) => Some((level, Some(target))),
        None => level_at(ed, p.z as f64 + ed.elevation).map(|l| (l, None)),
    }
}

/// The level of a model height: the highest level at or below it, else the lowest.
fn level_at(ed: &Editor, z: f64) -> Option<i64> {
    let ls = ed.levels();
    ls.iter()
        .filter(|l| l.2 <= z + 1e-6)
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .or_else(|| ls.first())
        .map(|l| l.0)
}

impl Edit3d {
    /// Another project: pick bodies and part builds of the old one go.
    pub(crate) fn release_model(&mut self) -> scene3d::Cache {
        (self.bodies, self.grip_cache, self.vis_key) = (None, None, None);
        self.shapes = Vec::new();
        self.grids = Vec::new();
        self.ext = Vec::new();
        self.gen += 1;
        self.cache.release()
    }

    /// Another project: targets, grips and measurements named elements of the old one.
    pub(crate) fn forget_element_state(&mut self) {
        self.sel.clear();
        self.mirror.clear();
        (self.hover, self.snap, self.drag, self.body, self.create) = (None, None, None, None, None);
        (self.edit_dim, self.grip_cache, self.vis_key, self.cycle_at) = (None, None, None, None);
        self.measure = Default::default();
        self.ms = Default::default();
        self.comp_dims = Default::default();
        self.vis = Default::default();
        self.pick3.clear();
    }

    /// Scene target map from `scene3d::compose` (called when the scene is rebuilt).
    pub fn set_ext(&mut self, ext: Vec<Target>) {
        self.ext = ext;
        self.bodies = None;
        self.gen += 1;
    }

    /// Target of a provider part of the scene (None: not a provider part or no target).
    pub fn ext_target(&self, element: u32) -> Option<Target> {
        scene3d::target_of(element, &self.ext).flatten()
    }

    /// A tool or a drag owns the input (Esc, Tab, Enter, digits).
    pub fn busy(&self) -> bool {
        self.drag.is_some()
            || self.tool != Tool::Select
            || self.typing.is_some()
            || !self.measure.pts.is_empty()
    }

    fn accepts_text(&self) -> bool {
        matches!(self.drag, Some(Drag3::Grip { .. } | Drag3::Gizmo { .. }))
            || self.edit_dim.is_some()
            || self.tool == Tool::Array
            // `x;y` places the first point too, and Space turns a column
            || self.create.as_ref().is_some_and(|c| c.kind != create::Kind::Roof)
            || matches!(self.tool, Tool::Mep(_))
            // the routed plan tool reads typed lengths and Space (roof edge slope)
            || self.plan_tool.is_some()
    }

    /// The right click of this frame has already ended a chain.
    pub(crate) fn took_right_click(&self, ctx: &egui::Context) -> bool {
        self.right_used.is_some_and(|n| n + 1 >= ctx.cumulative_pass_nr())
    }

    /// Typed signs belong to a tool, a size or a handle of the 3D view.
    pub(crate) fn reads_keys(&self, ed: &Editor) -> bool {
        self.accepts_text() || self.typing.is_some() || self.comp_dims.dims.takes_keys() || plan_route::live(ed)
    }

    /// The user's work plane in model coordinates; `None` while it is the active level.
    pub fn world_plane(&self) -> Option<plane::World> {
        self.plane_user.then(|| {
            let mut w = self.plane.to_world(self.plane_elev);
            (w.origin.x, w.origin.y) = (w.origin.x + self.plane_zero.0, w.origin.y + self.plane_zero.1);
            w
        })
    }

    /// Sets the user's work plane from model coordinates; scene z counts from `elev`.
    pub fn set_world_plane(&mut self, w: &plane::World, source: plane::Source, elev: f64) {
        let mut w = *w;
        (w.origin.x, w.origin.y) = (w.origin.x - self.plane_zero.0, w.origin.y - self.plane_zero.1);
        self.plane = w.to_scene(elev, source);
        self.plane_user = true;
        self.plane_elev = elev;
    }

    /// Snap profile of the active 3D tool: a column offers the column family's kinds.
    pub fn tool_profile(&self) -> crate::snap::SnapProfile {
        match self.tool {
            Tool::Create(create::Kind::Column) => {
                crate::elem::by_table("col").map_or(crate::snap::SnapProfile::ALL, |f| f.snap)
            }
            _ => crate::snap::SnapProfile::ALL,
        }
    }

    pub fn set_tool(&mut self, t: Tool) {
        self.tool = t;
        self.drag = None;
        self.typing = None;
        self.edit_dim = None;
        self.measure.clear();
        self.measure_held.clear();
        self.ms.picks.clear();
        self.pick3.clear();
        self.ma.clear();
        self.mep.set_tool(t);
        match t {
            Tool::Host(op) => self.host.start(op, &self.sel),
            _ => {
                self.host.clear();
            }
        }
        self.create = match t {
            Tool::Create(k) => Some(create::Create::new(k)),
            _ => None,
        };
    }

    /// What the next click of a picking tool takes, as the hint card's key, and whether a pick
    /// is already made; None for other tools.
    pub(crate) fn pick_hint(&self) -> Option<(&'static str, bool)> {
        use host3d::Op;
        Some(match self.tool {
            Tool::Face => ("ix.hint.pick_face", false),
            Tool::Pick3 => ("ix.hint.pick_point", !self.pick3.is_empty()),
            Tool::Host(op @ (Op::AttachTop | Op::AttachBase)) if !self.host.walls.is_empty() => {
                let key = if op == Op::AttachTop { "ix.hint.pick_attach_target" } else { "ix.hint.pick_floor" };
                (key, true)
            }
            Tool::Host(Op::AttachTop | Op::AttachBase) => ("ix.hint.pick_wall", false),
            Tool::Host(op) => match (self.host.first.is_some(), op) {
                (false, _) => ("ix.hint.pick_element", false),
                (true, Op::Cut) => ("ix.hint.cut_target", true),
                (true, _) => ("ix.hint.second_element", true),
            },
            _ => return None,
        })
    }

    /// The common scope the 3D tool and drag mean now.
    pub fn scope(&self) -> crate::interact::Scope {
        use crate::interact::{ModOp, Scope, Target as IxTarget, ToolId};
        match (&self.drag, self.tool) {
            (Some(Drag3::Grip { g, .. }), _) => match g.target.grip_kind() {
                // (3D grip roles are not numbered as plan roles yet: grip 0)
                Some(k) => Scope::GripDrag { target: IxTarget::Elem(k, g.target.id), grip: 0 },
                None => Scope::Moving { op: ModOp::Move },
            },
            (Some(Drag3::Gizmo { .. }), _) => Scope::Moving { op: ModOp::Move },
            (Some(Drag3::Box { .. }), _) | (None, Tool::Box) => Scope::BoxSelect,
            (None, Tool::Measure) => Scope::Measuring,
            (None, Tool::Create(_)) => Scope::Drafting {
                tool: ToolId(self.tool.command().unwrap_or("e3d")),
                step: if self.create.as_ref().is_none_or(|c| c.pts.is_empty()) { "first" } else { "next" },
            },
            (None, Tool::Mep(k)) => Scope::Drafting {
                tool: ToolId(k.command()),
                step: if self.mep.pts.is_empty() { "first" } else { "next" },
            },
            (None, Tool::Face | Tool::Pick3 | Tool::Host(_)) => Scope::Pointing,
            (None, Tool::Mirror) => Scope::Moving { op: ModOp::Mirror },
            (None, Tool::Array) => Scope::Moving { op: ModOp::Array },
            (None, Tool::Select) if !self.measure.pts.is_empty() => Scope::Measuring,
            (None, Tool::Select) => Scope::Idle,
        }
    }

    /// Bodies snapping leaves out while a drag runs: the scope's row of `SCOPE_TABLE` says
    /// which (the selection under a gizmo move, the element under a grip). Tools keep all.
    fn snap_exclude(&self, bodies: &Bodies) -> Vec<usize> {
        use crate::interact::hotset::SnapSkip;
        let dragged = match &self.drag {
            Some(Drag3::Grip { g, .. }) => Some(g.target),
            Some(_) => None,
            None => return vec![],
        };
        match (SnapSkip::of(&self.scope()), dragged) {
            (SnapSkip::None, _) => vec![],
            // the gizmo moves the selection; a grip without a plan kind moves its one element
            (SnapSkip::Selection, None) => self.sel.iter().filter_map(|t| bodies.of(*t)).collect(),
            (SnapSkip::Selection | SnapSkip::Target, Some(t)) => bodies.of(t).into_iter().collect(),
            (SnapSkip::Target, None) => vec![],
        }
    }

    /// Hand the scope to the editor; a session ended from outside (second Esc, another
    /// session) drops the 3D tool here.
    pub fn sync_scope(&mut self, ed: &mut Editor) {
        // a routed plan tool has its own session: beginning the view's one would replace it
        if self.plan_tool.is_some() {
            // put away elsewhere (Esc on the plan): the 3D tool goes with it
            if !plan_route::live(ed) {
                self.set_tool(Tool::Select);
                (self.plan_tool, self.plan_last) = (None, None);
            }
            self.ix_last = crate::interact::Scope::Idle;
            return;
        }
        // the frame (or the press of a click) that picks for a modify session belongs to that
        // session, also when Enter ends the picking under it: the view's own one would replace it
        if crate::interact::sessions::modify::running(ed) && self.tool == Tool::Select && matches!(self.drag, Some(Drag3::Box { .. })) {
            self.ix_last = crate::interact::Scope::Idle;
            return;
        }
        let want = self.scope();
        if !crate::interact::sessions::view3d::sync(ed, self.ix_last, want) {
            self.set_tool(Tool::Select);
            self.ix_last = crate::interact::Scope::Idle;
            return;
        }
        self.ix_last = want;
    }

    fn t(&self, key: &str) -> String {
        tr(self.ru, key)
    }

    /// The selection here is that of the editor; one made elsewhere is taken over by the next 3D frame.
    pub(crate) fn has_selection_of(&self, ed: &Editor) -> bool {
        self.mirror == ed.selection
    }

    /// As [`Self::has_selection_of`], and the bodies of what is selected are those of `scene`.
    pub(crate) fn follows(&self, ed: &Editor, scene: &Scene) -> bool {
        let bodies = || self.bodies.as_ref().and_then(|b| b.key) == Some(pick::key(ed, scene, self.gen));
        self.has_selection_of(ed) && (self.sel.is_empty() || bodies())
    }

    fn set_sel(&mut self, ed: &mut Editor, ts: Vec<Target>) {
        ed.selection = ts.iter().filter_map(|t| t.sel()).collect();
        ed.grip.focus = ts
            .iter()
            // bodies (`Sel::Body`) are a plan selection, but plan grips still reach them through focus
            .filter(|t| t.sel().is_none_or(|s| matches!(s, Sel::Body(..))))
            .filter_map(|t| t.grip_kind().map(|k| (k, t.id)))
            .collect();
        self.mirror = ed.selection.clone();
        self.sel = ts;
        self.grip_cache = None;
        self.drop_dim();
    }

    /// Text key of what the tool waits for.
    fn hint_key(&self) -> String {
        match self.tool {
            Tool::Mirror if self.ma.has_point() => "e3d.hint.mirror_second".into(),
            Tool::Measure if !self.ms.picks.is_empty() => "measure.hint.next".into(),
            Tool::Measure => "measure.hint.3d".into(),
            Tool::Box if crate::nav_scheme::is_pro() => "e3d.hint.box_pro".into(),
            t => format!("e3d.hint.{}", t.key()),
        }
    }

    /// The same for the status line and the hint card; None when a plan tool does the work.
    pub(crate) fn step_key(&self) -> Option<String> {
        (self.tool != Tool::Select && self.plan_tool.is_none()).then(|| self.hint_key())
    }

    /// An open temporary dimension belongs to the selection it was opened on.
    fn drop_dim(&mut self) {
        if self.edit_dim.take().is_some() {
            self.typing = None;
        }
    }

    /// Something typed that is not a number.
    fn unreadable(&self, angle: bool, ed: &Editor) -> bool {
        let bad = |s: &str| match (&self.create, &self.edit_dim) {
            (Some(c), None) => {
                let mark = crate::units::ui_decimal_mark();
                crate::units::parse_typed_point(s, ed.tool.units, mark, c.pts.is_empty()).is_err()
            }
            _ => parse_value(s, angle, ed).is_none(),
        };
        self.typing.as_deref().is_some_and(|s| !s.trim().is_empty() && bad(s))
    }

    fn grips(&mut self, ed: &Editor) -> Vec<Grip3> {
        let [t] = self.sel.as_slice() else {
            return vec![];
        };
        let t = *t;
        if let Some((rev, ct, g)) = &self.grip_cache {
            if *rev == (ed.revision, ed.scene_origin().key()) && *ct == t {
                return g.clone();
            }
        }
        let g = grips::grips_of(&ed.model, ed.scene_origin(), t);
        self.grip_cache = Some(((ed.revision, ed.scene_origin().key()), t, g.clone()));
        g
    }
}

/// What a Tab for the 3D view is called until [`pre_input`]: egui moves its focus on a Tab before
/// any of our code sees the frame, and the digits typed next would go to a button of the ribbon.
const TAB_3D: egui::Key = egui::Key::F35;

/// Raw-input hook, before egui reads the frame.
pub(crate) fn tab_guard(a: &EditorApp, ctx: &egui::Context, events: &mut [egui::Event]) {
    let e = &a.view.e3;
    // who owns the keys is settled once a pass, so it is asked only when there is a Tab
    if !a.view3d
        || !events.iter().any(|ev| matches!(ev, egui::Event::Key { key: egui::Key::Tab, .. }))
        || !(e.busy() || plan_route::live(&a.ed) || pointer_over(e.rect, ctx))
        || e.comp_dims.dims.takes_keys()
        || a.ed.joint_view.takes_keys()
        || crate::shell::pane_focus::keys_taken(ctx)
        || !crate::ui_kit::canvas_owns_keys(ctx)
    {
        return;
    }
    for ev in events {
        if let egui::Event::Key { key: key @ egui::Key::Tab, modifiers, .. } = ev {
            if !modifiers.command && !modifiers.alt {
                *key = TAB_3D;
            }
        }
    }
}

fn pointer_over(view: Option<Rect>, ctx: &egui::Context) -> bool {
    ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| view.is_some_and(|r| r.contains(p)))
}

/// Key capture before the shell shortcuts (called from `EditorApp::ui` before `shortcuts`).
pub fn pre_input(a: &mut EditorApp, ctx: &egui::Context) {
    let e = &mut a.view.e3;
    e.ru = a.sh.cat.lang == Lang::Ru;
    if !a.view3d || crate::shell::pane_focus::keys_taken(ctx) || !crate::ui_kit::canvas_owns_keys(ctx) {
        return;
    }
    let live = plan_route::live(&a.ed);
    let busy = e.busy() || live;
    let text = e.accepts_text() || live;
    let tab = busy || pointer_over(e.rect, ctx);
    // a selected measurement takes Delete and Ctrl+C from the elements
    let measure_picked = e.tool == Tool::Measure && e.ms.selected.is_some();
    a.ed.joint_view.settle(ctx.cumulative_pass_nr());
    // an arrow or a joint handle that is pulled or focused keeps its keys
    let (handle_keys, joint_esc) = (e.comp_dims.dims.takes_keys() || a.ed.joint_view.takes_keys(), a.ed.joint_view.takes_esc());
    let mut keys = vec![];
    let mut clear_sel = false;
    let mut delete = false;
    let mut undo_drag = false;
    let dragging = e.drag.is_some() || e.body.is_some() || e.has_points();
    // the value as it will read after this frame's keys: `300cm` may come in one frame
    // (a plan tool used in 3D keeps its text in the editor)
    let hosted = (live || e.plan_tool.is_some()).then(|| a.ed.value_text().map(str::to_owned)).flatten();
    let marking = crate::markup_tool::live();
    // Space held is the key of a pan: a tool has it when it is let go without a drag
    let waits = live || e.create.is_some() || e.plan_tool.is_some() || matches!(e.tool, Tool::Mep(_) | Tool::Array);
    let tap = waits && crate::nav_scheme::take_space_tap(ctx, "3d");
    let mut buf = e.typing.clone().or(hosted).unwrap_or_default();
    let mut number = !buf.trim().is_empty();
    ctx.input_mut(|i| {
        i.events.retain(|ev| match ev {
            egui::Event::Copy if measure_picked => {
                keys.push(Key3::Copy);
                false
            }
            egui::Event::Key {
                key: egui::Key::Delete | egui::Key::Backspace,
                pressed,
                ..
            } if measure_picked && !text => {
                if *pressed {
                    keys.push(Key3::Delete);
                }
                false
            }
            egui::Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } => {
                use egui::Key as K;
                // a dimension arrow is being pulled or has the focus: the keys are its own,
                // so that Backspace erases a digit and Esc returns the size
                if handle_keys || (joint_esc && *key == K::Escape) {
                    return true;
                }
                // a markup being drawn takes back its points; the picked elements stay
                if marking && matches!(key, K::Backspace | K::Escape) {
                    return true;
                }
                // undo while something is dragged or drawn takes back the drag or the last point,
                // not the step before it
                if dragging && *key == K::Z && modifiers.command && !modifiers.shift {
                    undo_drag |= *pressed;
                    return false;
                }
                // Delete and Backspace remove the picked elements when no tool is running
                if !busy && modifiers.is_none() && matches!(key, K::Delete | K::Backspace) {
                    delete |= *pressed;
                    return false;
                }
                let k = match *key {
                    K::Escape => Some(Key3::Esc),
                    K::Tab | TAB_3D => Some(Key3::Tab),
                    K::Enter => Some(Key3::Enter),
                    K::Backspace => Some(Key3::Back),
                    _ => None,
                };
                match k {
                    Some(Key3::Esc) if !busy => {
                        clear_sel |= *pressed;
                        true
                    }
                    Some(Key3::Tab) if !tab => true,
                    Some(k) if busy || (k == Key3::Tab) => {
                        if *pressed {
                            match k {
                                Key3::Back => {
                                    buf.pop();
                                }
                                Key3::Enter | Key3::Esc => {
                                    buf.clear();
                                    number = false;
                                }
                                _ => {}
                            }
                            keys.push(k);
                        }
                        false
                    }
                    _ => {
                        let num = matches!(
                            key,
                            K::Num0
                                | K::Num1
                                | K::Num2
                                | K::Num3
                                | K::Num4
                                | K::Num5
                                | K::Num6
                                | K::Num7
                                | K::Num8
                                | K::Num9
                                | K::Period
                                | K::Comma
                                | K::Minus
                        );
                        // the letters and spaces of a value (`300 mm`) start no command
                        let name = key.name();
                        let unit = *key == K::Space || (name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic());
                        !(text && (num || number && unit) && !modifiers.command && !modifiers.alt)
                    }
                }
            }
            egui::Event::Text(t) if text => {
                for c in t.chars() {
                    if c == ' ' && waits && buf.is_empty() {
                        continue;
                    }
                    // A, C, T and Shift+M of a tool drawing on the level, as in plan
                    if live && buf.is_empty() && c.is_alphabetic() && a.ed.tool_armed() {
                        keys.push(Key3::Char(c));
                        continue;
                    }
                    // a letter belongs to a value once one is being typed (`300cm`)
                    if ";/' ".contains(c) || crate::units::typed_char(&buf, c) {
                        buf.push(c);
                        number |= c.is_ascii_digit();
                        keys.push(Key3::Char(c));
                    }
                }
                false
            }
            _ => true,
        })
    });
    if clear_sel {
        e.set_sel(&mut a.ed, vec![]);
    }
    if tap && buf.is_empty() {
        keys.push(Key3::Char(' '));
    }
    e.keys.extend(keys);
    if undo_drag {
        let e = &mut a.view.e3;
        if e.drag.is_some() || e.body.is_some() {
            (e.drag, e.body, e.typing) = (None, None, None);
        } else {
            e.take_back_point(&mut a.ed);
        }
    }
    if delete && !a.defer_step("mod.delete") {
        crate::view_gfx_ui::delete_visible(a);
    }
}

/// 3D view with editing: replaces `view.show` + `select_element`.
pub fn show(ui: &mut egui::Ui, view: &mut Viewport, scene: &Scene, ed: &mut Editor) {
    let mut e = std::mem::take(&mut view.e3);
    let rect = ui.available_rect_before_wrap();
    e.frame(ui, view, scene, ed, rect);
    e.sync_scope(ed);
    // the handles of the selection give way to a tool that takes points
    let free = e.tool == Tool::Select && !plan_route::live(ed);
    let one = match e.sel.as_slice() {
        [t] if t.cat == Cat::Comp && free => Some(t.id),
        _ => None,
    };
    // the arrows measure the drawn shape: not while the part is shown moved
    let one = one.filter(|_| !ed.joint_view.changed() && !plan_route::takes_pointer(ed));
    comp_dims::show(ui, &mut e.comp_dims, view, ed, one, rect);
    joint_view::show(ui, view, scene, ed, rect, free);
    view.e3 = e;
    // map data shown in 3D names its sources there too, as its licence asks
    let v = ui.visuals();
    let (ink, back) = (v.text_color(), v.panel_fill);
    crate::site_ctx::paint_attribution(&ui.painter_at(rect), rect, ed, ink, Some(back));
}

/// The 3D view as a view adapter: camera and rectangle of the frame, model point `o` of the
/// scene's zero (its z is the elevation of the active level), work plane `plane` of the scene.
pub fn adapter_at(
    cam: &ddc_render::OrbitCamera,
    rect: Rect,
    o: crate::scene_origin::SceneOrigin,
    plane: &WorkPlane,
) -> crate::interact::View3dAdapter {
    let mut wp = plane.to_model(o.z);
    let shift = ddc_geom::v3(o.x, o.y, 0.0);
    wp.origin = wp.origin + shift;
    let mut ad = crate::interact::View3dAdapter::new(
        cam,
        [rect.min.x as f64, rect.min.y as f64],
        [rect.width() as f64, rect.height() as f64],
        o.z,
        wp,
    );
    ad.eye = ad.eye + shift;
    ad
}

/// The same with the plan of the scene and of the model at one zero.
#[cfg(test)]
pub fn adapter(cam: &ddc_render::OrbitCamera, rect: Rect, z0: f64, plane: &WorkPlane) -> crate::interact::View3dAdapter {
    adapter_at(cam, rect, crate::scene_origin::SceneOrigin::level(z0), plane)
}

/// The canvas below the overlays along its top edge (the view bar): where a routed tool's
/// option bar and the tool note go.
fn under_bar(ctx: &egui::Context, rect: Rect) -> Rect {
    use ddc_ui::theme::space;
    let edge = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 2.0 * space::SM));
    let top = crate::quick::hud::corner_rects(ctx)
        .iter()
        .filter(|r| r.intersects(edge))
        .fold(rect.top(), |t, r| t.max(r.bottom() + space::XS));
    Rect::from_min_max(egui::pos2(rect.left(), top), rect.max)
}

/// Where a routed tool's option bar goes: [`under_bar`], beside the view cube and its buttons, or
/// under them where the canvas is too narrow for both.
fn bar_room(ctx: &egui::Context, rect: Rect) -> Rect {
    let mut r = under_bar(ctx, rect);
    let cube = crate::view3d::cube::taken(rect, ddc_ui::theme::of(ctx).d().control);
    if r.top() >= cube.bottom() {
        return r;
    }
    if cube.left() - r.left() > BAR_MIN_W {
        r.max.x = cube.left();
    } else {
        r.min.y = cube.bottom().min(r.bottom());
    }
    r
}

/// A canvas narrower than this beside the cube has the bar under the cube.
const BAR_MIN_W: f32 = 320.0;

/// A modify session still collecting its selection takes what was just picked in 3D.
fn hand_picked(ed: &mut Editor) {
    let picked = ed.selection.clone();
    if let Some(m) = crate::interact::sessions::modify::tool_mut(ed).filter(|m| m.selecting) {
        m.targets = picked;
    }
}

/// A scene point in model coordinates.
fn face_point(v: Vec3, o: crate::scene_origin::SceneOrigin) -> ddc_geom::V3 {
    let [x, y, z] = o.to_world(v);
    ddc_geom::v3(x, y, z)
}

/// A ray hit as `plan_route::on_face` takes it: model point, normal, element.
fn face_of(h: &pick::Hit3, o: crate::scene_origin::SceneOrigin) -> (ddc_geom::V3, ddc_geom::V3, Option<crate::interact::Target>) {
    let t = h.target.grip_kind().map(|k| crate::interact::Target::Elem(k, h.target.id));
    (face_point(h.point, o), face_point(h.normal, Default::default()), t)
}

/// A plan tool picking outline walls (roof, floor) takes the wall face under the ray, not the
/// plane point behind it: the pointer gets that wall as its host (`Pointer::plan` → its axis).
pub(crate) fn wall_pick_pointer(ed: &Editor, mut p: crate::interact::Pointer) -> crate::interact::Pointer {
    if crate::interact::sessions::model_tool::get(ed).is_some_and(|a| a.opts.walls) {
        p.host = crate::interact::host::wall_hit(ed, &p.ray);
    }
    p
}

fn parse_value(s: &str, angle: bool, ed: &Editor) -> Option<f32> {
    if angle {
        crate::units::parse_locale_number(s.trim().trim_end_matches('\u{b0}'), crate::units::ui_decimal_mark())
            .ok()
            .map(|v| v as f32)
    } else {
        crate::units::parse_edit_length(s, ed.tool.units).map(|v| v as f32)
    }
}

/// The value of a gizmo drag: an angle, or a distance whose minus turns it the other way.
fn move_value(s: &str, rotate: bool, ed: &Editor) -> Option<f32> {
    if rotate {
        return parse_value(s, true, ed);
    }
    crate::units::parse_typed_signed(s, ed.tool.units, crate::units::ui_decimal_mark()).ok().map(|v| v as f32)
}

/// The click target while the scene index is still building: exact hits, the same filter
/// and Tab position as hover.
fn exact_target(ed: &Editor, bodies: &Bodies, scene: &Scene, cam: &Cam, at: Option<Pos2>, q: &pick::Query, cycle: usize) -> Option<Target> {
    let hits = at.map_or_else(Vec::new, |p| bodies.pointed(scene, cam, p, q));
    crate::pick_rules::choose(&crate::pick_rules::filter3(ed, hits), cycle).map(|h| h.target)
}

/// Ray parameter and target of the live element whose AI draft ghost is under the ray.
fn ai_ghost_at(r: &Ray, ed: &Editor) -> Option<(f32, Target)> {
    let (t, key) = crate::ai::preview::changed_at(r, ed.scene_origin())?;
    let (sel, part) = crate::ai::preview::hide_of(&key);
    let target = sel
        .and_then(Target::from_sel)
        .or_else(|| part.and_then(|(k, id)| Target::from_grip_kind(k, id)))?;
    Some((t, target))
}

fn fmt_len(v: f32, ed: &Editor) -> String {
    crate::units::format_length(v as f64, ed.tool.units)
}

fn fmt_value(v: f32, angle: bool, ed: &Editor) -> String {
    if angle {
        format!("{v:.1}°")
    } else {
        fmt_len(v, ed)
    }
}

/// Straight grids for snapping and mirroring, from the model into the plan of the scene: a
/// hidden axis still serves both.
fn straight_axes(ed: &Editor) -> Vec<((f64, f64), (f64, f64))> {
    let o = ed.plan_origin;
    let at = |p: (f64, f64)| (p.0 - o.x, p.1 - o.y);
    let grids = ed.model.grids().unwrap_or_default();
    grids.into_iter().filter(|g| g.spec.bulge.abs() < 1e-9).map(|g| (at(g.spec.a), at(g.spec.b))).collect()
}

impl Edit3d {
    fn frame(
        &mut self,
        ui: &mut egui::Ui,
        view: &mut Viewport,
        scene: &Scene,
        ed: &mut Editor,
        rect: Rect,
    ) {
        // a selection changed outside 3D (plan, browser) replaces our own
        if ed.selection != self.mirror {
            self.sel = ed
                .selection
                .iter()
                .filter_map(|s| Target::from_sel(*s))
                .collect();
            self.mirror = ed.selection.clone();
            self.grip_cache = None;
            self.drop_dim();
            // the pressed element is not what would move now
            if self.body.is_some() {
                self.cancel_drag();
            }
        }
        self.drop_lost_drag(ui, ed.level);
        let key = pick::key(ed, scene, self.gen);
        if self.bodies.as_ref().and_then(|b| b.key) != Some(key) {
            // unchanged meshes and placements keep their bodies: an edit rebuilds only its own
            let mut b = Bodies::update(self.bodies.take(), ed, scene, &self.ext);
            b.key = Some(key);
            self.bodies = Some(b);
            self.grids = straight_axes(ed);
            self.shapes = exact::collect(ed);
            if let Some(b) = self.bodies.as_mut() {
                b.add_model_grids(ed);
            }
            self.sel.retain(|t| {
                t.sel().is_some() || self.bodies.as_ref().is_some_and(|b| b.of(*t).is_some())
            });
        }
        self.finish_reclick(ed, scene);
        // the scene frame counts z from the active level: a level change moves nothing in the world
        let dz = (self.plane_elev - ed.scene_elevation()) as f32;
        if dz != 0.0 {
            for p in self.measure.pts.iter_mut().chain(&mut self.pick3) {
                p.z += dz;
            }
        }
        if !self.plane_user {
            self.plane = WorkPlane::level(ed.level, 0.0);
        } else if dz != 0.0 {
            // points on the user's plane stay on it; those on the level plane go to the new level with it
            self.plane.origin.z += dz;
            for p in self.create.iter_mut().flat_map(|c| &mut c.pts) {
                p.z += dz;
            }
            self.ma.shift(dz);
        }
        self.plane_elev = ed.scene_elevation();
        let zero = (ed.plan_origin.x, ed.plan_origin.y);
        if self.plane_user {
            self.plane.origin.x += (self.plane_zero.0 - zero.0) as f32;
            self.plane.origin.y += (self.plane_zero.1 - zero.1) as f32;
        }
        self.plane_zero = zero;
        self.rect = Some(rect);
        view.capture =
            self.tool == Tool::Box || self.drag.is_some() || crate::mass_tools::capturing(ed);
        // press and release come in separate frames: the drag begun on the press must not eat the click
        view.click_through = self.tool == Tool::Select
            && !crate::mass_tools::capturing(ed)
            && (matches!(self.drag, Some(Drag3::Box { .. })) || self.body.is_some_and(|b| !b.live));
        view.modelling = self.busy() || plan_route::live(ed) || crate::markup_tool::live();
        (view.nav.picked, view.nav.room_top) = (self.sel_aabb(), self.room_top());
        view.boxed.picking = !matches!(self.tool, Tool::Select | Tool::Box);
        // the picture may be of the model before the last change: what moved is not picked
        let clicked = view.show(ui, scene).filter(|c| {
            use crate::editor::storeys_bg::Old;
            match (ed.scene_old(), c.and_then(|e| ed.sel_of_element(e))) {
                (None, _) => true,
                (Some(Old::All), _) => false,
                (Some(Old::Some { sels, .. }), s) => s.is_none_or(|s| !sels.contains(&s)),
            }
        });
        crate::view3d::scene::unfilled_notice(ui, rect, &view.nav, ed);
        // "section on a face" takes the click before the selection does; Esc gives it up
        let clicked = if view.face_pick {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                view.face_pick = false;
            } else if clicked.is_some() {
                let cam = Cam::new(&view.camera, rect);
                let q = pick::Query {
                    index: view.index.as_deref(),
                    clip: view.clip(),
                    full: true,
                };
                let hit = ui
                    .input(|i| i.pointer.interact_pos())
                    .and_then(|p| self.bodies.as_ref()?.hits_in(scene, &cam.ray(p), &q).into_iter().next());
                if let Some(h) = hit {
                    crate::view3d::free_plane::on_face(view, h.point, h.normal);
                }
            }
            None
        } else {
            clicked
        };
        // the second click of a walker goes there and selects nothing
        let free = self.tool == Tool::Select && !plan_route::live(ed) && !crate::mass_tools::capturing(ed);
        let twice = ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
        let clicked = if view.nav.walk.is_some() && free && twice && clicked.is_some() {
            if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                let ray = Cam::new(&view.camera, rect).ray(p);
                let q = pick::Query { index: view.index.as_deref(), clip: view.clip(), full: true };
                let hit = self.bodies.as_ref().and_then(|b| b.hits_in(scene, &ray, &q).into_iter().next());
                let door = hit.as_ref().and_then(|h| match ed.whole(h.target.sel()?) {
                    Sel::Opening(id) => ed.opening(id).filter(|o| o.kind == crate::opening_tool::Kind::Door).map(|o| (h, o)),
                    _ => None,
                });
                let bodies = self.bodies.as_ref();
                if let (Some((h, o)), Some(b)) = (door, bodies) {
                    let floor = b.of(h.target).map_or(h.point.z, |i| b.list[i].aabb.min.z);
                    let along = ed.walls.iter().find(|w| w.id == o.wall).map(|w| w.b - w.a);
                    view.nav.walk_through(&view.camera, h.point, floor, along.map(|u| Vec3::new(u.x as f32, u.y as f32, 0.0)));
                } else {
                    // the scene may still be that of the level before the first click
                    let z0 = view.nav.elevation.unwrap_or(ed.elevation);
                    let zero = crate::scene_origin::SceneOrigin { z: z0, ..ed.scene_origin() };
                    let filled = hit.as_ref().is_none_or(|h| matches!(h.target.sel(), Some(Sel::Opening(_) | Sel::Comp(_))));
                    let spot = match &hit {
                        Some(h) => Some((h.point, h.normal)),
                        None => bodies.and_then(|b| b.other_level_hit(scene, &ray, &q)).map(|(p, n, _)| (p, n)),
                    };
                    match spot.filter(|_| filled).and_then(|(p, _)| Some((p, crate::interact::host::door_at(ed, face_point(p, zero))?))) {
                        Some((p, (floor, u))) => {
                            let along = Vec3::new(u.x as f32, u.y as f32, 0.0);
                            view.nav.walk_through(&view.camera, p, (floor - z0) as f32, Some(along));
                        }
                        None => view.nav.walk_to(&view.camera, &ray, spot),
                    }
                }
            }
            None
        } else {
            clicked
        };
        // an armed floor pick (Point clouds window) takes the click for a new level
        let clicked = crate::pointcloud::after_show_3d(ed, view, clicked);
        // push-pull and a click on a shape face come before 3D selection
        let clicked = crate::mass_tools::after_show_3d(ed, view, clicked);
        let mut bodies = self.bodies.take().unwrap_or_default();
        let on_element = free && twice && view.nav.walk.is_none() && !ed.tool_armed() && matches!(clicked, Some(Some(_)));
        self.frame_inner(ui, view, scene, ed, rect, clicked, &mut bodies);
        if on_element {
            crate::edit_here::double_3d(ui.ctx(), ed);
        }
        self.bodies = Some(bodies);
        crate::mass_tools::overlay_3d(ui, ed, view);
        let (cam, origin) = (Cam::new(&view.camera, rect), ed.scene_origin());
        let ov = crate::overlay::pal(view.dark);
        crate::elem::roof::paint_edges(ui, ed, rect, (ov.selection, ov.plate), &|p| cam.to_screen(origin.to_scene(p)));
        // after the keys of this frame, and under the name of the element at the cursor
        let typed = ed.typed_label().or_else(|| ed.value_text().map(|t| (format!("{t}\u{258f}"), false)));
        if let (Some(p), Some((text, bad))) = (view.pointer.filter(|p| rect.contains(*p)), typed) {
            let ov = crate::overlay::pal(view.dark);
            paint::note(&ui.painter_at(rect), p + Vec2::new(14.0, 38.0), &text, if bad { ov.error } else { ov.ink }, ov.plate);
        }
    }

    /// Height above the level of the plane the routed wall tool draws on.
    fn wall_lift(&self) -> f64 {
        let raised = self.plan_tool == Some(create::Kind::Wall) && !plan_route::on_level(&self.plane);
        if raised { create::exact(self.plane.z()) } else { 0.0 }
    }

    fn cancel_drag(&mut self) {
        self.drag = None;
        self.body = None;
        self.typing = None;
    }

    /// Cancels a drag whose release was not seen here: the window lost focus, the view was not
    /// drawn for a while, the level changed, or the button is simply up.
    fn drop_lost_drag(&mut self, ui: &egui::Ui, level: i64) {
        let now = (ui.ctx().cumulative_frame_nr(), level);
        let last = std::mem::replace(&mut self.seen, now);
        if self.drag.is_none() {
            return;
        }
        let (focused, held) = ui.input(|i| (i.focused, i.pointer.primary_down() || i.pointer.primary_released()));
        if !focused || !held || last.1 != level || now.0 > last.0 + 1 {
            self.cancel_drag();
        }
    }

    /// A library card released over the view: the instance at the point under the pointer, on
    /// the wall, floor or ceiling hit there (else by the family's hosting in plan).
    fn drop_component(&mut self, ui: &egui::Ui, ed: &mut Editor, pointer: Option<Pos2>, hit: Option<&pick::Hit3>, o: crate::scene_origin::SceneOrigin) {
        use crate::tools::component::{place_at, HostHint, Pick};
        let on = hit.map(|h| h.target);
        let ctx = ui.ctx();
        let level_at = self.cursor_pt.map(|a| ddc_geom::v2(f64::from(a.x) + o.x, f64::from(a.y) + o.y));
        if pointer.is_some() && crate::shell::panels::type_drag::over_3d(ed, ctx, level_at) {
            return;
        }
        if pointer.is_none() || !egui::DragAndDrop::has_payload_of_type::<Pick>(ctx) {
            return;
        }
        ctx.set_cursor_icon(egui::CursorIcon::Copy);
        if !ui.input(|i| i.pointer.any_released()) {
            return;
        }
        let (Some(p), Some(at)) = (egui::DragAndDrop::take_payload::<Pick>(ctx), self.cursor_pt) else {
            return;
        };
        let hint = match on {
            Some(Target { cat: Cat::Wall, id, .. }) => HostHint::Wall(id),
            Some(Target { cat: Cat::Slab, id, .. }) => HostHint::Slab(id),
            Some(Target { cat: Cat::Ceiling, id, .. }) => HostHint::Ceiling(id),
            Some(Target { cat: Cat::Roof, id, .. }) => HostHint::Roof(id),
            _ => HostHint::Auto,
        };
        let q = ddc_geom::v2(f64::from(at.x) + o.x, f64::from(at.y) + o.y);
        let face = hit.and_then(|h| match face_of(h, o) {
            (p, n, Some(target)) => Some(crate::interact::HostHit { target, feat: crate::interact::Feat::Face, p, n, axis: p }),
            _ => None,
        });
        if let Err(e) = place_at(ed, &p, q, hint, face) {
            ed.status = Some(e);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn frame_inner(
        &mut self,
        ui: &mut egui::Ui,
        view: &mut Viewport,
        scene: &Scene,
        ed: &mut Editor,
        rect: Rect,
        clicked: Option<Option<u32>>,
        bodies: &mut Bodies,
    ) {
        let cam = Cam::new(&view.camera, rect);
        let painter = ui.painter_at(rect);
        let ov = crate::overlay::pal(view.dark);
        let accent = ov.selection;
        let (fg, bg) = (ov.ink, ov.plate);
        let mods: Modifiers = ui.input(|i| i.modifiers);
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| rect.contains(*p) && ui.rect_contains_pointer(rect));
        let z0 = ed.elevation;
        let zero = crate::scene_origin::SceneOrigin { z: z0, ..ed.plan_origin };
        ed.tool.plane = Some(self.wall_lift());
        let ad = adapter_at(&view.camera, rect, zero, &plan_route::plane_for(ed, self.plane, self.plan_z));
        self.pointer = pointer.map(|p| crate::interact::ViewAdapter::pointer(&ad, [p.x, p.y]));

        // Tab cycles candidates in place; moving the cursor resets that first
        if let (Some(p), Some(q)) = (pointer, self.cycle_at) {
            if (p - q).length() > 4.0 {
                self.cycle = 0;
                self.cycle_at = None;
            }
        }
        let keys = std::mem::take(&mut self.keys);
        let mut enter = false;
        // creation on the level plane, and of walls on any level one: the plan tool owns the keys
        let route = match self.tool {
            Tool::Create(k) if plan_route::on_level(&self.plane) => Some(k),
            Tool::Create(create::Kind::Wall) if self.plane.is_horizontal() => Some(create::Kind::Wall),
            _ => None,
        };
        if self.plan_tool.is_some() && self.plan_tool != route {
            plan_route::disarm(ed);
            self.plan_tool = None;
            self.plan_last = None;
        }
        if let Some(k) = route.filter(|k| self.plan_tool != Some(*k)) {
            if crate::interact::script::arm(ed, plan_route::hotkey(k)) {
                self.plan_tool = Some(k);
            }
            ed.tool.plane = Some(self.wall_lift());
        }
        // any plan tool armed from the ribbon (door, room, stair, a modify session…) reads the
        // same pointer and keys as in the plan (`plan_route::live`)
        let hosted = plan_route::live(ed) && matches!(self.tool, Tool::Select);
        if let Some(p) = self.pointer.filter(|_| hosted || self.plan_tool.is_some()) {
            if plan_route::aids(ed, &p, mods.alt, mods.shift) {
                self.plan_last = None;
            }
        }
        for k in keys {
            if hosted {
                plan_route::key(ed, k);
                continue;
            }
            if self.plan_tool.is_some() {
                if plan_route::key(ed, k) {
                    self.plan_tool = None;
                    self.plan_last = None;
                    self.set_tool(Tool::Select);
                }
                continue;
            }
            match k {
                Key3::Esc => self.escape(),
                Key3::Tab => {
                    self.cycle += 1;
                    self.cycle_at = pointer;
                }
                Key3::Enter => enter = true,
                Key3::Back => {
                    if let Some(t) = &mut self.typing {
                        t.pop();
                        // an emptied value of a drawing tool is none: the next Backspace takes a point
                        if t.is_empty() && self.create.is_some() {
                            self.typing = None;
                        }
                    } else {
                        self.take_back_point(ed);
                    }
                }
                Key3::Char(' ') if self.typing.is_none() && self.create.is_some() => {
                    if self.create.as_ref().is_some_and(|c| c.kind == create::Kind::Wall) {
                        ed.tool.flip = !ed.tool.flip;
                    }
                    if let Some(o) = self.own.as_mut().filter(|o| o.a.kind == crate::tools::Kind::Column) {
                        o.a.quarter = (o.a.quarter + 1) % 4;
                    }
                }
                Key3::Char(c) => self.typing.get_or_insert_with(String::new).push(c),
                Key3::Delete => {
                    if let Some(id) = self.ms.selected.take() {
                        crate::tools::measure::delete(ed, vec![id]);
                    }
                }
                Key3::Copy => {
                    let info = self.ms.selected.and_then(|id| ed.model.measure_info(id).ok());
                    if let Some(i) = info {
                        let text = crate::tools::measure::info_text(ed, &i);
                        crate::tools::measure::copy(ui.ctx(), ed, &text);
                    }
                }
            }
        }

        let ray = pointer.map(|p| cam.ray(p));
        let index = view.index.clone();
        let q = pick::Query {
            index: index.as_deref(),
            clip: view.clip(),
            full: false,
        };
        // the large-scene index is being built: click and box compute exactly; a one-off delay beats a miss
        let pending = crate::spatial::index_pending(index.as_deref(), scene);
        let exact = pick::Query { full: true, ..q };
        // hidden and see-through categories neither take the pointer nor give snaps
        let hidden = &view.nav.view_hidden;
        let vis = &self.vis;
        bodies.set_unseen(scene, &view.nav.coverage_table(), &|t| {
            // rooms have no mesh in the scene, so the scene filter cannot take them away
            t.sel().is_some_and(|s| hidden.contains(&s) || matches!(s, Sel::Room(_)) && !vis.visible(ed, s))
        });
        // one ray hit per frame, shared by hover and snaps
        let mut ray_hits = match pointer {
            Some(p) => {
                let key = pick_fast::HitKey::new(bodies, scene, &cam, p, &q);
                match &self.hit_memo {
                    Some((k, v)) if *k == key => v.clone(),
                    _ => {
                        let v = bodies.hits_px(scene, &cam, p, &q, pick::GRID_PX);
                        self.hit_memo = Some((key, v.clone()));
                        v
                    }
                }
            }
            None => vec![],
        };
        // what a click takes: thin elements some pixels away too, while no tool wants the point itself
        let picks = matches!(self.tool, Tool::Select | Tool::Box | Tool::Host(_)) && !plan_route::takes_pointer(ed);
        let mut offered = match pointer.filter(|_| picks) {
            Some(p) => {
                let key = pick_fast::HitKey::new(bodies, scene, &cam, p, &q);
                match &self.thin_memo {
                    Some((k, v)) if *k == key => v.clone(),
                    _ => {
                        let thin = bodies.thin_px(scene, &cam, p, &q, &ray_hits).0;
                        let v = bodies.with_thin(scene, &cam, p, ray_hits.clone(), &thin);
                        self.thin_memo = Some((key, v.clone()));
                        v
                    }
                }
            }
            None => ray_hits.clone(),
        };
        let old = bodies.out_of_date(ed, scene);
        ray_hits.retain(|h| !old.contains(&h.body));
        offered.retain(|h| !old.contains(&h.body));
        // behind a part shown moved nothing is hovered or picked; what is in front of it is
        if let (Some(p), Some(look)) = (pointer, view.ray_at(rect.center())) {
            ray_hits.retain(|h| !ed.joint_view.hides(p, h.point.dot(look.dir)));
            offered.retain(|h| !ed.joint_view.hides(p, h.point.dot(look.dir)));
        }
        // hover, Tab and click share one list: the status bar filter and pins apply to all
        // on a handle of the section and while it is pulled nothing under the pointer is offered
        let pulling = view.section_hover || view.boxed.active().is_some() || view.boxed.hold;
        let hits = match &self.drag {
            None | Some(Drag3::Box { .. }) => crate::pick_rules::filter3(ed, offered),
            // a body not yet moved is still a click: it needs what it was released over
            Some(Drag3::Gizmo { .. }) if self.body.is_some_and(|b| !b.live) => {
                crate::pick_rules::filter3(ed, offered)
            }
            _ => vec![],
        };
        let hits = if pulling { vec![] } else { hits };
        let hit = crate::pick_rules::choose(&hits, self.cycle);
        self.hover = hit.as_ref().map(|h| h.target);
        self.cursor_pt = hit
            .map(|h| h.point)
            .or_else(|| ray.as_ref().and_then(|r| self.plane.hit(r)));
        self.drop_component(ui, ed, pointer, hit.as_ref(), zero);
        view.hovered = hit.as_ref().and_then(|h| match &bodies.list[h.body].src {
            Src::Scene(ms) => ms.first().map(|&i| scene.meshes[i].element),
            Src::Inst { g, k } => scene
                .instanced
                .get(*g)
                .and_then(|grp| grp.inst.get(*k))
                .map(|i| i.element),
            Src::Own { .. } => None,
        });

        // snap for tools and drags
        let mut exclude = self.snap_exclude(bodies);
        exclude.extend(old);
        let moved = matches!(ed.scene_old(), Some(crate::editor::storeys_bg::Old::All));
        // a press on a selected element is a click until it has moved like a drag
        let still = self.body.is_some_and(|b| {
            let far = pointer.is_some_and(|p| (p - b.press).length() > DRAG_PX);
            !b.live && !(far && !ui.input(|i| i.pointer.could_any_button_be_click()))
        });
        // a plan tool drawing here is given the corner under the cursor, not the level behind it
        let to_plan = (self.plan_tool.is_some() || self.tool == Tool::Select) && plan_route::takes_corners(ed);
        let want_snap = !moved
            && !still
            && (self.tool.snaps() || to_plan || matches!(self.drag, Some(Drag3::Grip { .. } | Drag3::Gizmo { .. })));
        let step_at = |p: Vec3| math::nice_step(cam.m_per_px(p) * 8.0);
        self.snap = None;
        let mut snap_list: Vec<Snap> = vec![];
        if let (true, Some(p)) = (want_snap, pointer) {
            let wp = self.ma_plane();
            let step = wp.hit(&cam.ray(p)).map_or(0.1, step_at);
            // Alt held frees the point from object snaps; during a drag it has its own meaning
            let mask = if self.snaps_off || (mods.alt && self.drag.is_none()) {
                snap::Mask(SnapKind::Plane.bit())
            } else {
                self.profile.mask3(self.mask)
            };
            let inp = snap::Input {
                cam: &cam,
                pos: p,
                plane: Some(&wp),
                step,
                radius: snap::RADIUS,
                mask,
                grids: &self.grids,
                exclude: &exclude,
                hits: Some(&ray_hits),
                query: q,
                shapes: &self.shapes,
                from: match &self.drag {
                    Some(Drag3::Grip { g, .. }) => Some(g.pos),
                    _ if self.tool == Tool::Measure => self.measure.pts.last().copied(),
                    _ => None,
                },
            };
            snap_list = snap::candidates(bodies, scene, &inp);
            // what is pulled or drawn follows the cursor on its own axis or plane: the point of a
            // face or of the work plane behind it lies at another depth and is no aim
            let drawing = match self.tool {
                Tool::Create(_) => true,
                Tool::Mirror | Tool::Array => self.ma.has_point(),
                _ => false,
            };
            if self.drag.is_some() || self.plan_tool.is_some() || to_plan {
                snap_list.retain(|s| s.kind.plan_kind().is_some() && (self.drag.is_some() || to_plan));
            } else if drawing {
                snap_list.retain(|s| s.kind.plan_kind().is_some() || matches!(s.kind, SnapKind::Plane | SnapKind::CloudFace));
            }
            // in tools without a drag, Tab cycles snaps
            self.snap = snap::pick(
                &snap_list,
                if self.drag.is_some() || self.tool.snaps() {
                    self.cycle
                } else {
                    0
                },
            );
        }

        crate::rebar_scene::over_3d(&painter, &cam, ed, &self.vis, &view.clip(), ov);
        if self.tool == Tool::Select && self.plan_tool.is_none() && self.drag.is_none() {
            let ad = adapter_at(&view.camera, rect, ed.scene_origin(), &self.plane);
            let project = |p: [f64; 3]| {
                use crate::interact::adapter::ViewAdapter as _;
                ad.project(ddc_geom::v3(p[0], p[1], p[2])).map(|s| Pos2::new(s[0], s[1]))
            };
            crate::sel_dims_views::show(ui.ctx(), &painter, ed, "3d", rect, &project, Stroke::new(1.0, ov.snap));
        }

        // ---- selection, outlines ----
        let sel_bodies: Vec<usize> = self.sel.iter().filter_map(|t| bodies.of(*t)).collect();
        let moving = match &self.drag {
            Some(Drag3::Gizmo { x: Some(x), .. }) => Some(*x),
            _ => None,
        };
        // a moved selection is shown only by its outlines
        let budget = match moving {
            Some(_) => usize::MAX,
            None => self.outline_budget.unwrap_or(sel_outline::OUTLINE_SEGMENTS),
        };
        let active = self.sel.last().and_then(|t| bodies.of(*t));
        let style = view.nav.drawn_style();
        let (drawn, rest) = sel_outline::outlined(bodies, scene, &sel_bodies, active, &view.sel_set, &view.unlit, style, budget);
        if let Some(b) = rest {
            let s = Stroke::new(crate::overlay::OUTLINE_PX, accent);
            paint::edges_kept(&painter, &cam, &sel_outline::box_edges(&b), s, &view.clip());
        }
        for i in drawn {
            let f = &bodies.feature(i, scene).edges;
            let s = Stroke::new(crate::overlay::OUTLINE_PX, accent);
            match moving {
                Some(x) => {
                    paint::edges(
                        &painter,
                        &cam,
                        f,
                        Stroke::new(1.0, accent.gamma_multiply(0.35)),
                        |p| p,
                    );
                    paint::edges(&painter, &cam, f, s, |p| x.point(p));
                }
                None => paint::edges_kept(&painter, &cam, f, s, &view.clip()),
            }
        }
        // a copy leaves everything else where it is
        if let Some(Xform::Move(d)) = moving.filter(|_| !(mods.ctrl || mods.alt)) {
            self.along.sync(ed, &self.sel, d);
            self.along.draw(&painter, &cam, bodies, scene, ed.scene_origin(), accent.gamma_multiply(0.7));
            let left = self.along.left();
            if let (true, Some(p)) = (left > 0, self.gizmo_origin(bodies).and_then(|o| cam.to_screen(o + d))) {
                let txt = crate::tr("ai.ctx.more", &[("n", &left.to_string())]);
                paint::note(&painter, p + Vec2::new(14.0, 14.0), &txt, fg, bg);
            }
        }
        // a grip changes the element itself: its rules are judged on release
        if self.tool == Tool::Select && !matches!(self.drag, Some(Drag3::Grip { .. })) {
            self.gaps.sync(ed, &self.sel);
            // a copy takes no rule, the original stays
            let x = moving.filter(|_| !(mods.ctrl || mods.alt));
            self.gaps.draw(&painter, &cam, ed, x, [fg, ov.error, bg]);
        }
        if let Some(h) = &hit {
            if self.tool == Tool::Select || self.tool == Tool::Box || self.tool == Tool::Face {
                if !sel_bodies.contains(&h.body) {
                    let f = &bodies.feature(h.body, scene).edges;
                    let s = Stroke::new(crate::overlay::OUTLINE_PX, ov.hover);
                    paint::edges_kept(&painter, &cam, f, s, &view.clip());
                }
                if let Some(p) = pointer {
                    let name = self.t(&format!("e3d.cat.{}", h.target.cat.key()));
                    let txt = if hits.len() > 1 {
                        format!(
                            "{name} · {}/{} (Tab)",
                            self.cycle % hits.len() + 1,
                            hits.len()
                        )
                    } else {
                        name
                    };
                    // on a plate: the model behind may be as light as the text
                    paint::note(&painter, p + Vec2::new(14.0, 14.0), &txt, fg, bg);
                }
            }
        }

        ports::show(&painter, view, ed, &cam, self.tool, bodies, pointer, self.drag.is_some(), self.ru);

        // ---- grips ----
        // a running plan tool or modify session takes its points on the handles of the selection
        // too: a grip pressed there would end the session
        let handles = self.tool == Tool::Select && !plan_route::live(ed);
        if !handles && self.tool == Tool::Select {
            self.drop_dim();
        }
        // a press on a dimension arrow is not a press on the model
        let mut over_handle = !plan_route::live(ed)
            && pointer.is_some_and(|p| self.comp_dims.dims.over(p) || ed.joint_view.over(p) || ed.joint_view.over_body(p) && hits.is_empty());
        let gs = if handles {
            self.grips(ed)
        } else {
            vec![]
        };
        let grip_drag = matches!(self.drag, Some(Drag3::Grip { .. }));
        for (k, g) in gs.iter().enumerate() {
            let Some(at) = cam.to_screen(g.pos) else {
                continue;
            };
            if view.boxed.covers(at) {
                continue;
            }
            let resp = ui
                .interact(
                    Rect::from_center_size(at, Vec2::splat(14.0)),
                    ui.id().with(("e3d_grip", k)),
                    Sense::drag(),
                )
                .on_hover_cursor(egui::CursorIcon::Grab);
            let resp = match mep_grips::hint(g) {
                Some(h) => resp.on_hover_text(h),
                None => resp,
            };
            over_handle |= resp.hovered() || resp.dragged();
            if resp.drag_started() && self.drag.is_none() {
                // Alt / Shift held at the press pick the provider's other drag (e.g. weight)
                let g = grips::variant(&ed.model, ed.scene_origin(), g, mods.alt, mods.shift);
                self.aim3 = Default::default();
                self.drag = Some(Drag3::Grip {
                    to: g.pos,
                    g,
                    ok: true,
                });
                self.typing = None;
                self.edit_dim = None;
            }
            let glyph = match g.axis {
                Axis3::Line(_) => paint::Glyph::Arrow,
                Axis3::Ring { .. } => paint::Glyph::Circle,
                Axis3::Plane(_) => paint::Glyph::Square,
            };
            let dir = match g.axis {
                Axis3::Line(d) => cam
                    .to_screen(g.pos + d * cam.m_per_px(g.pos) * 20.0)
                    .map_or(Vec2::ZERO, |b| b - at),
                _ => Vec2::ZERO,
            };
            if !grip_drag {
                paint::grip(&painter, at, glyph, dir, resp.hovered(), accent, ov);
            }
            if resp.drag_stopped() {
                self.finish_grip(ed);
            }
        }
        // the grip went beyond the view edge or behind the camera: it has no widget, so the release is handled here
        if matches!(self.drag, Some(Drag3::Grip { .. })) && !ui.input(|i| i.pointer.primary_down())
        {
            self.finish_grip(ed);
        }
        // temporary dimensions of the selection: a click enters a value
        if self.drag.is_none() {
            for (k, g) in gs.iter().enumerate() {
                if matches!(g.axis, Axis3::Plane(_)) || matches!(g.role, grips::Role3::Plan(_)) {
                    continue;
                }
                // a dimension across a section handle would hide what there is to take
                let near = view.section_box().is_some()
                    && cam.to_screen(g.pos).zip(cam.to_screen(g.anchor)).is_some_and(|(a, b)| {
                        view.boxed.placed.iter().any(|h| {
                            let ab = b - a;
                            let t = ((h.screen - a).dot(ab) / ab.length_sq().max(1.0)).clamp(0.0, 1.0);
                            (a + ab * t).distance(h.screen) < 48.0
                        })
                    });
                if near {
                    continue;
                }
                let v = g.value(g.pos);
                let angle = matches!(g.axis, Axis3::Ring { .. });
                let txt = if self.edit_dim.as_ref() == Some(&g.role) {
                    format!("{}▏", self.typing.clone().unwrap_or_default())
                } else {
                    fmt_value(v, angle, ed)
                };
                let r = if angle {
                    cam.to_screen(g.pos).map(|p| {
                        paint::label(
                            &painter,
                            p + Vec2::new(0.0, -16.0),
                            &txt,
                            fg,
                            bg,
                            Some(accent),
                        )
                    })
                } else {
                    paint::dim(&painter, &cam, g.anchor, g.pos, &txt, fg, bg)
                };
                if let Some(r) = r {
                    let resp = ui.interact(r, ui.id().with(("e3d_dim", k)), Sense::click());
                    over_handle |= resp.hovered();
                    if resp.clicked() {
                        self.edit_dim = Some(g.role.clone());
                        self.typing = Some(String::new());
                    }
                }
            }
            if let (Some(role), true) = (self.edit_dim.clone(), enter) {
                let g = gs.iter().find(|g| g.role == role).cloned();
                let angle = g.as_ref().is_some_and(|g| matches!(g.axis, Axis3::Ring { .. }));
                if self.unreadable(angle, ed) {
                    // the box stays open for a correction
                    self.say_unreadable(ed);
                } else {
                    if let (Some(g), Some(s)) = (g, self.typing.take()) {
                        if let Some(v) = parse_value(&s, angle, ed) {
                            let to = g.typed(v, g.pos);
                            self.commit_typed(ed, g, v, to);
                        }
                    }
                    self.edit_dim = None;
                }
                enter = false;
            }
        }

        // ---- gizmo ----
        let origin = self.gizmo_origin(bodies);
        // tilt (X/Y rings) exists only for beams and columns
        let rings = if !self.sel.is_empty()
            && self
                .sel
                .iter()
                .all(|t| matches!(t.cat, Cat::Beam | Cat::Column))
        {
            gizmo::RINGS_ALL
        } else {
            gizmo::RINGS_Z
        };
        if let (true, Some(o), true) = (self.gizmo, origin, handles) {
            // a drag by the body is not a drag of the widget
            let held = match &self.drag {
                Some(Drag3::Gizmo { d, .. }) if self.body.is_none() => Some(*d),
                _ => None,
            };
            let shape = gizmo::Shape::new(&cam, held.map_or(o, |d| d.origin));
            let hot = match &self.drag {
                Some(_) => held.map(|d| d.handle),
                None => pointer.and_then(|p| shape.hit(&cam, p, rings)),
            };
            let active = held.is_some();
            // an ongoing drag keeps the widget even outside the view
            let at = if active {
                pointer.or(ui.input(|i| i.pointer.interact_pos()))
            } else {
                pointer
            };
            if let (Some(p), true) = (at, active || hot.is_some() && at.is_some_and(|p| !view.boxed.covers(p))) {
                let resp = ui.interact(
                    Rect::from_center_size(p, Vec2::splat(16.0)),
                    ui.id().with("e3d_gizmo"),
                    Sense::drag(),
                );
                over_handle = true;
                if resp.drag_started() && self.drag.is_none() {
                    let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
                    if let Some(h) = shape.hit(&cam, press, rings) {
                        if let Some(d) = gizmo::Drag::begin(h, o, &cam.ray(press)) {
                            self.drag = Some(Drag3::Gizmo { d, x: None });
                            self.drag_dir = None;
                            self.typing = None;
                        }
                    }
                }
                if resp.drag_stopped() {
                    self.finish_gizmo(ed, mods.ctrl || mods.alt);
                }
            } else if active && !ui.input(|i| i.pointer.primary_down()) {
                // the cursor left the view: a release there also ends the drag
                self.finish_gizmo(ed, mods.ctrl || mods.alt);
            }
            paint::gizmo(&painter, &cam, &shape, hot, rings, ov);
        }

        if self.drag.is_none() {
            self.body = None;
        }
        // a held finger opens the menu: what its press began must not go on under it
        if ui.ctx().interaction_snapshot(|s| s.long_touched.is_some()) {
            (self.drag, self.body) = (None, None);
        }
        if let (Some(b), Some(p)) = (&mut self.body, pointer.or(ui.input(|i| i.pointer.interact_pos()))) {
            // one threshold with the click: what egui still counts as one moves nothing
            b.live |= (p - b.press).length() > DRAG_PX && !ui.input(|i| i.pointer.could_any_button_be_click());
        }
        let body = self.body;

        // ---- drag progress ----
        let snap_p = self.snap.map(|s| s.p);
        let mut after = After::None;
        if enter {
            let typed = self.typing.as_deref().filter(|s| !s.trim().is_empty());
            let unreadable = typed.is_some_and(|s| match &self.drag {
                Some(Drag3::Grip { g, .. }) => parse_value(s, matches!(g.axis, Axis3::Ring { .. }), ed).is_none(),
                Some(Drag3::Gizmo { d, .. }) => move_value(s, d.is_rotate(), ed).is_none(),
                _ => false,
            });
            if unreadable {
                self.say_unreadable(ed);
                enter = false;
            }
        }
        // typed text stands in the dimension it changes; the box at the pointer is for the rest
        let mut typed_shown = false;
        let mut bar_h = crate::tools::BAR_H;
        let mut barred = false;
        let entry = self.typing.as_ref().map(|t| format!("{t}▏"));
        match &mut self.drag {
            Some(Drag3::Grip { g, to, ok }) => {
                let typed = self
                    .typing
                    .as_deref()
                    .and_then(|s| parse_value(s, matches!(g.axis, Axis3::Ring { .. }), ed));
                if typed.is_some() || ray.is_some() {
                    let step = step_at(g.pos);
                    let p = match typed {
                        Some(v) => Some(g.typed(v, *to)),
                        None => ray
                            .as_ref()
                            .and_then(|r| grip_to(g, r, self.snap.as_ref(), mods.ctrl, step, mods.shift))
                            .map(|p| grips::snapped(&ed.model, ed.scene_origin(), g, p, cam.m_per_px(p) * 8.0)),
                    };
                    // a plan grip (wall or beam end, wall move) under the plan's direction aids
                    ed.tool.ortho_flip = mods.shift;
                    ed.tool.layer.sync(&ed.model, ed.level, ed.revision, ed.hosted);
                    let on_object = self
                        .snap
                        .is_some_and(|s| s.kind.plan_kind().is_some_and(crate::angle_aid::binding));
                    let p = match (p, typed, on_object) {
                        (Some(p), None, false) => Some(aim_grip(ed, g, p, f64::from(cam.m_per_px(p)) * 8.0, &mut self.aim3, self.snap.as_ref(), step)),
                        (p, ..) => p,
                    };
                    if let Some(p) = p {
                        *to = p;
                    }
                }
                let pv = grips::preview(&ed.model, ed.scene_origin(), g, *to);
                *ok = pv.is_ok();
                let col = if *ok { ov.preview } else { ov.error };
                for l in pv.unwrap_or_default() {
                    paint::polyline(&painter, &cam, &l, Stroke::new(2.0, col));
                }
                if let Some(at) = cam.to_screen(*to) {
                    paint::grip(
                        &painter,
                        at,
                        paint::Glyph::Square,
                        Vec2::ZERO,
                        true,
                        col,
                        ov,
                    );
                    if !*ok {
                        paint::bad(&painter, at, ov);
                    }
                }
                let angle = matches!(g.axis, Axis3::Ring { .. });
                let v = g.value(*to);
                let txt = entry.clone().unwrap_or_else(|| fmt_value(v, angle, ed));
                if angle {
                    if let Some(c) = cam.to_screen(g.anchor) {
                        typed_shown = true;
                        paint::label(
                            &painter,
                            c + Vec2::new(0.0, -18.0),
                            &txt,
                            fg,
                            bg,
                            Some(accent),
                        );
                    }
                } else {
                    typed_shown = paint::dim(&painter, &cam, g.anchor, *to, &txt, fg, bg).is_some();
                }
                if enter {
                    enter = false;
                    after = After::Grip;
                }
            }
            Some(Drag3::Gizmo { d, x }) => {
                let typed = self
                    .typing
                    .as_deref()
                    .and_then(|s| move_value(s, d.is_rotate(), ed));
                let step = step_at(d.origin);
                let ang = if mods.shift { 15.0 } else { 5.0 };
                let cur = ray
                    .as_ref()
                    .and_then(|r| d.xform(r, snap_p, step, ang))
                    .filter(|_| body.is_none_or(|b| b.live));
                // the typed value takes its direction from the cursor, never from its own last result
                if cur.is_some() {
                    self.drag_dir = cur;
                }
                *x = match typed {
                    Some(v) => Some(d.typed(&self.drag_dir.unwrap_or(Xform::Move(Vec3::ZERO)), v)),
                    None => cur.or(*x),
                };
                if let Some(xf) = *x {
                    let txt = entry.clone().unwrap_or_else(|| fmt_value(gizmo::Drag::value(&xf), d.is_rotate(), ed));
                    match xf {
                        Xform::Move(v) => {
                            typed_shown = paint::dim(&painter, &cam, d.origin, d.origin + v, &txt, fg, bg).is_some();
                        }
                        _ => {
                            if let Some(c) = cam.to_screen(d.origin) {
                                typed_shown = true;
                                paint::label(
                                    &painter,
                                    c + Vec2::new(0.0, -22.0),
                                    &txt,
                                    fg,
                                    bg,
                                    Some(accent),
                                );
                            }
                        }
                    }
                }
                // a drag by the body ends with the button: the gizmo's own widget never saw its press
                if enter || (body.is_some() && ui.input(|i| i.pointer.primary_released())) {
                    enter = false;
                    after = After::Gizmo;
                }
            }
            Some(Drag3::Box { from }) => {
                let from = *from;
                if let Some(p) = pointer.or(ui.input(|i| i.pointer.interact_pos())) {
                    paint::rubber(&painter, from, p, ov);
                    if ui.input(|i| i.pointer.primary_released()) {
                        // what egui still counts as a click (a trembling hand) is no frame, also
                        // when a face or floor pick has already taken that click
                        let could_click = ui.input(|i| i.pointer.could_any_button_be_click());
                        after = if (p - from).length() > DRAG_PX && !could_click {
                            After::Box(Rect::from_two_pos(from, p), p.x < from.x)
                        } else if self.tool == Tool::Select {
                            // a click: the Select tool's own click picks it
                            After::Drop
                        } else {
                            After::Click
                        };
                    }
                } else if !ui.input(|i| i.pointer.primary_down()) {
                    after = After::Drop;
                }
            }
            None => {}
        }
        match after {
            After::None => {}
            After::Grip => self.finish_grip(ed),
            After::Gizmo => {
                self.body = None;
                self.finish_gizmo(ed, mods.ctrl || mods.alt);
            }
            After::Drop => self.drag = None,
            After::Click => {
                self.drag = None;
                let t = if pending {
                    exact_target(ed, bodies, scene, &cam, pointer, &exact, self.cycle)
                } else {
                    hit.as_ref().map(|h| h.target)
                };
                // the ghost of an element a pending AI draft changes picks that element
                let t = match (ray.as_ref().and_then(|r| ai_ghost_at(r, ed)), &hit) {
                    (Some((gt, g)), h) if h.is_none_or(|h| gt < h.t) => Some(g),
                    _ => t,
                };
                let how = SelMods::of(&mods);
                self.other_level_click(ed, bodies, scene, ray.as_ref(), &q, t, how != SelMods::Replace);
                self.click_select(ed, t, how);
            }
            After::Box(r, crossing) => {
                self.drag = None;
                let mut ts =
                    bodies.in_box_in(scene, &cam, r, crossing, if pending { &exact } else { &q });
                ts.retain(|t| ed.pick_filter.allows_target(ed, *t));
                if SelMods::of(&mods) == SelMods::Remove {
                    ts = crate::selection::combine(&self.sel, &ts, false, true);
                } else if mods.ctrl {
                    for t in std::mem::take(&mut self.sel) {
                        if !ts.contains(&t) {
                            ts.push(t);
                        }
                    }
                }
                self.set_sel(ed, ts);
                hand_picked(ed);
            }
        }

        // selection box: a press on empty space in the view
        // except a press on the view cube or the section-box grips
        // the plain left drag on empty space frames a selection (the schemes but the classic one)
        let frames = self.tool == Tool::Box
            || (self.tool == Tool::Select
                && crate::nav_scheme::left_selects(view.nav.hand, crate::nav_scheme::key_nav(ui))
                && !plan_route::takes_pointer(ed));
        if frames && self.drag.is_none() && !over_handle && !view.overlay_hover {
            if let Some(p) = pointer {
                if ui.input(|i| i.pointer.primary_pressed()) {
                    // the left drag that starts on a selected element moves it on the level plane
                    // (the snaps and the one undo step of the gizmo, shown or not); elsewhere it frames
                    // (a modify session collecting its selection frames there too)
                    let on_selected = self.tool == Tool::Select
                        && !plan_route::live(ed)
                        && hit.as_ref().is_some_and(|h| self.sel.contains(&h.target));
                    // from the grabbed point: the cursor and a snap both shift that point
                    let grab = match (on_selected, hit.as_ref(), ray.as_ref()) {
                        (true, Some(h), Some(r)) => gizmo::Drag::begin(gizmo::Handle::Plane(2), h.point, r),
                        _ => None,
                    };
                    match grab {
                        Some(d) => {
                            self.drag = Some(Drag3::Gizmo { d, x: None });
                            self.body = Some(BodyDrag { press: p, live: false });
                            self.drag_dir = None;
                            self.typing = None;
                        }
                        // from an element that is not selected the drag frames as from empty space
                        None => self.drag = Some(Drag3::Box { from: p }),
                    }
                }
            }
        }

        // ---- tool clicks ----
        // (a drag by the body that just ended is not a click too)
        let click = clicked.is_some() && !over_handle && !body.is_some_and(|b| b.live);
        let pt = self.snap.map(|s| s.p);
        let selected = self.ms.selected.filter(|_| self.tool == Tool::Measure);
        let labels = measure_saved::draw3d(&painter, &cam, ed, fg, bg, ov.warning, selected);
        // an armed markup takes the click: the surface under the pointer, else the level plane
        // (the scene counts heights from the level, a markup is kept in the coordinates of the model)
        let origin = ed.scene_origin();
        let level_pt = ray.as_ref().and_then(|r| ray_plane(r, Vec3::ZERO, Vec3::Z)).map(|x| x.1);
        let mk_p = hit.as_ref().map(|h| h.point).or(level_pt).map(|v| origin.to_world(v));
        let to3 = |p: [f64; 3]| cam.to_screen(origin.to_scene(p));
        if crate::markup_tool::frame3d(ui, &painter, ed, click, mk_p, &to3) {
            return;
        }
        // an armed plan tool takes the pointer, not the pick
        // (tool-first picking stays the 3D pick: the level plane cannot reach other levels)
        let routed = plan_route::takes_pointer(ed);
        match self.tool {
            Tool::Select if click && !routed => {
                let t = if pending {
                    exact_target(ed, bodies, scene, &cam, pointer, &exact, self.cycle)
                } else {
                    hit.as_ref().map(|h| h.target)
                };
                let how = SelMods::of(&mods);
                self.other_level_click(ed, bodies, scene, ray.as_ref(), &q, t, how != SelMods::Replace);
                self.click_select(ed, t, how);
                hand_picked(ed);
            }
            Tool::Measure => {
                // a click on a value picks that measurement and copies it
                let mut click = click;
                if click {
                    // a begun pick or a snapped corner takes the click as a point; a label often
                    // lies on the middle snap of its own edge, so that one does not
                    let wanted = !self.ms.picks.is_empty()
                        || !self.measure.pts.is_empty()
                        || self.snap.is_some_and(|s| s.kind == SnapKind::Vertex);
                    // a second click on the picked value places the middle point under it
                    let mid = self.snap.is_some_and(|s| s.kind == SnapKind::Mid);
                    let again = |id| mid && self.ms.selected == Some(id);
                    let on = labels
                        .iter()
                        .find(|l| !wanted && !again(l.1) && pointer.is_some_and(|p| l.0.contains(p)));
                    self.ms.selected = on.map(|l| l.1);
                    if let Some(l) = on {
                        ed.selection.clear();
                        let value = ed.model.measure_info(l.1).map_or_else(
                            |_| l.2.clone(),
                            |i| crate::tools::measure::info_text(ed, &i),
                        );
                        crate::tools::measure::copy(ui.ctx(), ed, &value);
                        click = false;
                    }
                }
                let chain = self.ms.mode == measure_saved::Mode::Chain;
                // saved measurements of features; hold Q for the quick lens (writes nothing)
                // a "q" typed into a field is not the lens
                let canvas = ui.data(|d| d.get_temp::<egui::Id>(egui::Id::new("ddc.pane.canvas")));
                let lens_on = ui.input(|i| i.key_down(egui::Key::Q))
                    && crate::nav_keys::keyboard_free(ui.ctx(), canvas);
                if !chain || lens_on {
                    let mode = if chain { measure_saved::Mode::Clear } else { self.ms.mode };
                    // between points: the snapped one; otherwise the face under the cursor
                    let anchor = if measure_tool::by_points(mode) {
                        pt.map(|p| {
                            let p = snap_exact::model(ed, self.snap.as_ref().filter(|_| click), p);
                            measure_tool::point_anchor(&ed.model, p, hit.as_ref().map(|h| h.target))
                        })
                    } else {
                        // a click on the cut face measures the cut, not the element's own face
                        hit.as_ref()
                            .filter(|h| bodies.list.get(h.body).is_some_and(|b| b.fill_at(scene, h).is_empty()))
                            .and_then(|h| measure_saved::feature_of_hit(&ed.model, h, zero))
                            .map(|f| f.anchor)
                    };
                    if !chain && click {
                        let picks = &mut self.ms.picks;
                        let done = if mode == measure_saved::Mode::Point {
                            if let Some(p) = pt {
                                let p = snap_exact::model(ed, self.snap.as_ref(), p);
                                measure_tool::say_point(ed, p);
                            }
                            Ok(())
                        } else if measure_tool::by_points(mode) {
                            anchor.clone().map_or(Ok(()), |a| {
                                measure_tool::point_click(ed, picks, mode, a)
                            })
                        } else {
                            let surface = hit
                                .as_ref()
                                .map(|h| measure_tool::Surface::of(bodies, scene, h, zero));
                            measure_tool::face_click(ed, picks, mode, anchor.clone(), surface)
                        };
                        if let Err(e) = done {
                            let m = self.err(&e);
                            ed.say(crate::status::Severity::Error, m);
                        }
                    }
                    if lens_on {
                        let view3 = ddc_model::ViewKey::ThreeD;
                        let lens = anchor.as_ref().map_or(measure_saved::Lens::Off, |a| {
                            measure_saved::Lens::over(&ed.model, mode, view3, &self.ms.picks, a)
                        });
                        if let (measure_saved::Lens::Hover(v), Some(p), Some(k)) =
                            (lens, pointer, mode.kind())
                        {
                            // a lone face reads as its area
                            let k = if self.ms.picks.anchors.len() + 1 == mode.arity() { k } else { ddc_model::MeasureKind::Area };
                            let txt = crate::tools::measure::value_text(ed, k, v);
                            paint::label(&painter, p + Vec2::new(24.0, 24.0), &txt, fg, bg, Some(ov.snap));
                        }
                    }
                }
                if let (true, true, Some(p)) = (chain, click, pt) {
                    if let Some(on) = snap_exact::at(ed, self.snap.as_ref(), p) {
                        self.measure_held.push((p, on));
                    }
                    self.measure.click(p);
                }
                // right click starts a new chain
                if pointer.is_some() && crate::quick::menu::right_tap(ui.ctx()) {
                    self.measure.clear();
                    self.measure_held.clear();
                    self.ms.picks.clear();
                }
                let cur = if self.measure.pts.is_empty() {
                    None
                } else {
                    pt
                };
                for s in self.measure.segs(cur) {
                    paint::seg(&painter, &cam, s.a, s.b, Stroke::new(2.0, ov.snap));
                    let mut txt = format!(
                        "{}  Δx {} Δy {} Δz {}",
                        fmt_len(s.len, ed),
                        fmt_len(s.d.x, ed),
                        fmt_len(s.d.y, ed),
                        fmt_len(s.d.z, ed)
                    );
                    if s.slope.abs() > 0.05 {
                        txt.push_str(&format!("  {} {:.1}°", self.t("e3d.slope"), s.slope));
                    }
                    paint::dim(&painter, &cam, s.a, s.b, &txt, fg, bg);
                }
                // what is under the cursor, by the pick query: measuring never selects
                if let (true, Some(p), Some(s)) = (
                    self.measure.pts.is_empty(),
                    pointer,
                    self.hover.and_then(|t| t.sel()),
                ) {
                    let txt = crate::pick_rules::describe(ed, &crate::pick_rules::here_of(ed, s));
                    paint::label(&painter, p + Vec2::new(24.0, 24.0), &txt, fg, bg, None);
                }
                if self.measure.segs(cur).len() > 1 {
                    if let Some(p) = pointer {
                        let txt = format!(
                            "{} {}",
                            self.t("e3d.total"),
                            fmt_len(self.measure.total(cur), ed)
                        );
                        paint::label(
                            &painter,
                            p + Vec2::new(24.0, 24.0),
                            &txt,
                            fg,
                            bg,
                            Some(ov.snap),
                        );
                    }
                }
            }
            Tool::Select if routed => {
                // Shift turns "Constrain" of a modify tool over, as in the plan
                let flip = ui.input(|i| i.modifiers.shift);
                if flip != ed.tool.ortho_flip {
                    ed.tool.ortho_flip = flip;
                    self.plan_last = None;
                }
                // height (model) the pointer stands at
                let mut under = z0;
                if let Some(p) = self.pointer {
                    let placing = matches!(ed.ix.scope().kind(), crate::interact::ScopeKind::Placing);
                    let n0 = plan_route::points(ed);
                    let first = matches!(ed.ix.scope().kind(), crate::interact::ScopeKind::Moving)
                        && (n0 == 0 || plan_route::picks_lines(ed));
                    let corner = self.snap.filter(|_| to_plan).map(|s| {
                        let mut at = face_point(s.p, zero);
                        if let Some(e) = click.then(|| snap_exact::exact(ed, &s, zero)).flatten() {
                            (at.x, at.y) = e;
                        }
                        at
                    });
                    let joins = plan_route::joins_network(ed);
                    let face = ray.as_ref().filter(|_| placing || first || joins).and_then(|r| {
                        let hits = bodies.hits_in(scene, r, if pending { &exact } else { &q });
                        hits.into_iter().filter(|h| h.target.cat != Cat::Room).min_by(|a, b| a.t.total_cmp(&b.t))
                    });
                    let net = face.filter(|h| joins && matches!(h.target.cat, Cat::Mep | Cat::Comp));
                    // a face, an edge or the work plane is no place at the height of a run
                    let free = matches!(
                        self.snap.map(|s| s.kind),
                        Some(SnapKind::Plane | SnapKind::Face | SnapKind::Surface | SnapKind::Edge | SnapKind::Curve | SnapKind::Iso)
                    );
                    let p = if let Some(h) = &net {
                        plan_route::at_height(p, Some(face_of(h, zero).0))
                    } else if let Some(at) = corner.filter(|_| !(joins && free)) {
                        plan_route::on_corner(if first { plan_route::at_height(p, Some(at)) } else { p }, at)
                    } else if joins {
                        p
                    } else if first {
                        plan_route::at_height(p, face.map(|h| face_of(&h, zero).0))
                    } else {
                        let p = plan_route::on_face(p, face.map(|h| face_of(&h, zero)));
                        wall_pick_pointer(ed, p)
                    };
                    let sight = ray.as_ref().filter(|_| placing).and_then(|r| self.wall_in_sight(view, ed, bodies, scene, r, &p, zero));
                    let p = plan_route::on_wall(ed, p, sight);
                    // a tool started again or another level under a mouse at rest: shown without a move
                    let (sees, shows) = (ed.otool.in_sight().map(|w| w.wall.id), ed.otool.preview.as_ref().map(|p| p.wall.id));
                    if pointer.is_some() && ed.opening_mode && sees != shows {
                        self.plan_last = None;
                    }
                    let base = p.plane.origin.z;
                    under = base;
                    plan_route::pointer(ed, p, &mut self.plan_last, click);
                    if plan_route::end_chain(ed, p, pointer.is_some() && crate::quick::menu::right_tap(ui.ctx())) {
                        self.right_used = Some(ui.ctx().cumulative_pass_nr());
                    }
                    if click && first && plan_route::points(ed) > 0 {
                        self.plan_z = Some(base);
                    }
                }
                // the selection's ghost at the cursor, and for a move the vector with its length
                if let Some((ts, x, vector)) = plan_route::ghost(ed, z0, self.plan_z) {
                    let idx: Vec<usize> = ts.iter().filter_map(|t| bodies.of(*t)).collect();
                    mirror_array::draw_ghost(&painter, &cam, bodies, scene, &idx, &[x], ov.preview);
                    if let Some((a, b, len)) = vector {
                        paint::dashed(&painter, &cam, a, b, Stroke::new(1.5, ov.snap));
                        if let Some(m) = cam.to_screen((a + b) * 0.5) {
                            let txt = fmt_len(len, ed);
                            paint::label(&painter, m + Vec2::new(12.0, -18.0), &txt, fg, bg, Some(ov.snap));
                        }
                    }
                }
                if let Some((ts, fs)) = plan_route::placements(ed) {
                    let idx: Vec<usize> = ts.iter().filter_map(|t| bodies.of(*t)).collect();
                    let at = |k: usize, p: Vec3| {
                        let w = zero.to_world(p);
                        let q = fs[k](ddc_geom::v2(w[0], w[1]));
                        zero.at(q.x, q.y, p.z)
                    };
                    mirror_array::draw_ghost_by(&painter, &cam, bodies, scene, &idx, fs.len(), at, ov.preview);
                }
                let own = self.plan_z.filter(|_| plan_route::points(ed) > 0);
                let z = (own.unwrap_or(under) - z0) as f32;
                let up = |q: ddc_geom::V2| zero.at(q.x, q.y, z);
                let (now, frame) = (ui.input(|i| i.time), ui.ctx().cumulative_pass_nr());
                if let Some(w) = plan_route::pulse(ed, now, frame) {
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(w));
                }
                let (mut lines, measure) = plan_route::guides(ed);
                for (a, b) in plan_route::result_lines(ed, frame) {
                    let (Some(a), Some(b)) = (cam.to_screen(up(a)), cam.to_screen(up(b))) else { continue };
                    crate::overlay::ghost_line(&painter, a, b, ov.ghost());
                }
                lines.extend(crate::clip_tools::ghost_lines());
                for (a, b) in lines {
                    paint::dashed(&painter, &cam, up(a), up(b), Stroke::new(1.5, ov.snap));
                }
                if let (Some(txt), Some(p)) = (measure, pointer) {
                    paint::label(&painter, p + Vec2::new(24.0, -24.0), &txt, fg, bg, Some(ov.snap));
                }
                bar_h = crate::tools::options_3d(ui, bar_room(ui.ctx(), rect), ed, view.dark);
            }
            Tool::Create(_) if self.plan_tool.is_some() => {
                if let Some(p) = self.pointer {
                    // a point element stands where its ribbon button would put it: on the face hit
                    let placing = matches!(ed.ix.scope().kind(), crate::interact::ScopeKind::Placing);
                    let face = ray.as_ref().filter(|_| placing).and_then(|r| {
                        let hits = bodies.hits_in(scene, r, if pending { &exact } else { &q });
                        hits.into_iter().filter(|h| h.target.cat != Cat::Room).min_by(|a, b| a.t.total_cmp(&b.t))
                    });
                    let p = match self.snap.filter(|_| to_plan) {
                        Some(s) => {
                            let mut at = face_point(s.p, zero);
                            // read on the click only: a hover shows the scene point
                            if let Some(e) = click.then(|| snap_exact::exact(ed, &s, zero)).flatten() {
                                (at.x, at.y) = e;
                            }
                            plan_route::on_corner(p, at)
                        }
                        None if placing => plan_route::on_face(p, face.map(|h| face_of(&h, zero))),
                        None => wall_pick_pointer(ed, p),
                    };
                    plan_route::pointer(ed, p, &mut self.plan_last, click);
                    if plan_route::end_chain(ed, p, pointer.is_some() && crate::quick::menu::right_tap(ui.ctx())) {
                        self.right_used = Some(ui.ctx().cumulative_pass_nr());
                    }
                }
                bar_h = crate::tools::options_3d(ui, bar_room(ui.ctx(), rect), ed, view.dark);
            }
            Tool::Create(_) => {
                use crate::units::Typed;
                let wp = self.plane;
                (ed.tool.no_snap, ed.tool.ortho_flip) = (mods.alt, mods.shift);
                let first = self.create.as_ref().is_some_and(|c| c.pts.is_empty());
                let mark = crate::units::ui_decimal_mark();
                let typed = self
                    .typing
                    .as_deref()
                    .and_then(|s| crate::units::parse_typed_point(s, ed.tool.units, mark, first).ok());
                let turned = match typed {
                    Some(Typed::Polar(None, deg)) => deg,
                    _ => None,
                };
                let typed = typed.filter(|_| turned.is_none());
                if let Some(c) = &mut self.create {
                    self.own = create::Own::now(c.kind, ed, self.own.take());
                    c.half = turned;
                    c.zero = (zero.x, zero.y);
                    c.chain = self.own.as_ref().map_or(ed.tool.chain, |o| o.a.opts.chain);
                    c.turn = self.own.as_ref().map_or(0.0, |o| o.a.rotation() as f32);
                }
                let on_plane = pt.map(|p| wp.project(p));
                // the plan tool's direction aids, unless an object snap holds the point
                let on_object = self
                    .snap
                    .is_some_and(|s| s.kind.plan_kind().is_some_and(crate::angle_aid::binding));
                let on_plane = match (self.create.as_mut(), on_plane) {
                    (Some(c), Some(p)) => {
                        Some(c.aim(ed, &wp, p, f64::from(cam.m_per_px(p)) * 8.0, on_object))
                    }
                    (_, p) => p,
                };
                let given = typed.is_some();
                let mut target = on_plane;
                if let Some(c) = &mut self.create {
                    c.seen = on_plane.or(c.seen);
                    if let Some(t) = typed {
                        target = c.typed(&wp, t);
                    }
                }
                // a plane this element cannot stand on is named at the cursor, not after the click
                let refused = self.create.as_ref().and_then(|c| create::refused(c.kind, &wp)).map(|e| self.err(&e));
                if let (Some(why), Some(p)) = (&refused, pointer) {
                    paint::label(&painter, p + Vec2::new(24.0, 24.0), why, fg, bg, Some(ov.error));
                }
                if let Some(c) = &mut self.create {
                    if let Some(cur) = target.filter(|_| refused.is_none()) {
                        if let (create::Kind::Column, Some(o)) = (c.kind, &self.own) {
                            // every frame: the type, height or level may change while armed
                            c.post = Some(create::column_post(ed, &o.a, f64::from(cur.z)));
                        }
                        if let Some(body) = create::wall_body(ed, c, cur) {
                            let ad = adapter_at(&view.camera, rect, zero, &wp);
                            let draws = crate::interact::preview::draws(&[body], &ad);
                            crate::overlay::paint_preview(&painter, &draws, ov, &|_| String::new());
                        }
                        let pv = c.preview(cur);
                        paint::polyline(&painter, &cam, &pv, Stroke::new(2.0, ov.preview));
                        if let (Some(&last), true) = (c.pts.last(), c.kind != create::Kind::Column)
                        {
                            let txt = self.typing.clone().map_or_else(
                                || fmt_len((cur - last).length(), ed),
                                |t| format!("{t}▏"),
                            );
                            typed_shown = paint::dim(&painter, &cam, last, cur, &txt, fg, bg).is_some();
                        }
                    }
                }
                let mut ctx = create::Ctx::of(ed);
                // outline closing is in screen pixels, at any scale
                if let Some(p) = target {
                    ctx.close_tol = cam.m_per_px(p) * 8.0;
                }
                let ends = pointer.is_some()
                    && crate::quick::menu::right_tap(ui.ctx())
                    && self.create.as_ref().is_some_and(|c| !c.pts.is_empty());
                let mut step = None;
                let before = self.create.as_ref().map_or_else(Vec::new, |c| c.pts.clone());
                if (click || enter) && self.unreadable(false, ed) {
                    // a mistyped length is neither an empty Enter nor the place of the cursor: it
                    // stays to be corrected
                    self.say_unreadable(ed);
                } else if (click || enter) && self.create.as_ref().is_some_and(|c| c.pts.is_empty()) && (turned.is_some() || given && target.is_none()) {
                    ed.say(crate::status::Severity::Refusal, crate::tr("edit_panels.wt.first_pt", &[]));
                } else if let (true, Some(deg)) = (enter, turned) {
                    // the direction holds until the next point; a length may follow
                    if let Some(c) = &mut self.create {
                        c.held = Some(deg);
                    }
                    self.typing = None;
                } else if let (true, Some(p)) = (click || (enter && given), target) {
                    if let (Some(s), Some(c)) = (self.snap, self.create.as_mut()) {
                        let on = (p - s.p).truncate().length() < 1e-4;
                        if let Some(at) = on.then(|| snap_exact::exact(ed, &s, zero)).flatten() {
                            c.hold(p, at);
                        }
                    }
                    step = self.create.as_mut().map(|c| c.click(&ctx, &wp, p));
                    if matches!(step, Some(Ok(_))) {
                        self.typing = None;
                        if let Some(c) = &mut self.create {
                            (c.held, c.half) = (None, None);
                        }
                    }
                } else if enter || ends {
                    if ends {
                        self.right_used = Some(ui.ctx().cumulative_pass_nr());
                    }
                    step = self.create.as_mut().map(|c| {
                        c.held = None;
                        c.finish(&ctx, &wp)
                    });
                }
                match step {
                    Some(Ok(create::Step::Done(n))) => {
                        if let Err(e) = create::commit_of(ed, self.own.as_ref(), n) {
                            ed.status = Some(self.err(&e));
                            // nothing was built: the next one does not start from its end
                            if let Some(c) = &mut self.create {
                                c.pts = before;
                            }
                        } else if let (Some(c), Some(&from)) = (&mut self.create, before.last()) {
                            if c.pts.len() == 1 && before.len() == 1 {
                                c.made.push((from, ed.undo_depth()));
                            } else {
                                c.made.clear();
                            }
                        }
                    }
                    Some(Err(e)) => ed.status = Some(self.err(&e)),
                    _ => {}
                }
                if self.create.as_ref().is_some_and(|c| c.kind != create::Kind::Roof) {
                    let tops_out = create::to_level_above(ed, f64::from(wp.z())).is_some();
                    let own = self.own.as_mut().map(|o| &mut o.a);
                    bar_h = crate::tools::options_raised(ui, bar_room(ui.ctx(), rect), ed, own, tops_out, view.dark);
                    barred = true;
                }
            }
            Tool::Mirror | Tool::Array | Tool::Mep(_) => {
                let fx = mirror_array::Fx {
                    ui: &mut *ui,
                    painter: &painter,
                    cam: &cam,
                    scene,
                    bodies: &mut *bodies,
                    ed: &mut *ed,
                    rect,
                    pointer,
                    pt,
                    hover: hit.as_ref().map(|h| h.target),
                    click,
                    enter,
                    alt: mods.alt,
                    shift: mods.shift,
                    ov,
                };
                match self.tool {
                    Tool::Mep(_) => bar_h = self.mep_frame(fx, view.dark),
                    _ => self.ma_frame(fx),
                }
            }
            Tool::Face if click => {
                if let Some(h) = &hit {
                    // on an exact surface: its tangent plane at the picked point
                    let tp = self
                        .shapes
                        .iter()
                        .find(|s| s.target == h.target)
                        .and_then(|s| s.tangent_plane(h.point, h.normal));
                    let (p, n) = tp.unwrap_or((h.point, h.normal));
                    self.plane = WorkPlane::face(p, n);
                    self.plane_user = true;
                    ed.status = Some(self.t("e3d.wp.set"));
                    self.set_tool(Tool::Select);
                }
            }
            Tool::Pick3 => {
                if let (true, Some(p)) = (click, pt) {
                    self.pick3.push(p);
                    if self.pick3.len() == 3 {
                        let [a, b, c] = [self.pick3[0], self.pick3[1], self.pick3[2]];
                        let n = (b - a).cross(c - a);
                        if n.length() > 1e-6 {
                            self.plane = WorkPlane::face(a, n.normalize());
                            self.plane_user = true;
                            ed.status = Some(self.t("e3d.wp.set"));
                        } else {
                            ed.status = Some(self.t("e3d.wp.collinear"));
                        }
                        self.set_tool(Tool::Select);
                    }
                }
                let mut l = self.pick3.clone();
                if let Some(p) = pt {
                    l.push(p);
                }
                paint::polyline(&painter, &cam, &l, Stroke::new(1.5, ov.preview));
            }
            Tool::Host(op) => {
                let t = if click && pending {
                    exact_target(ed, bodies, scene, &cam, pointer, &exact, self.cycle)
                } else {
                    hit.as_ref().map(|h| h.target)
                };
                for p in self.host.picked() {
                    if let Some(i) = bodies.of(p) {
                        let f = pick::box_edges(&bodies.list[i].aabb);
                        paint::edges(&painter, &cam, &f.edges, Stroke::new(2.0, accent), |v| v);
                    }
                }
                // live validation: what a click does here, or why it is refused
                if let (Some(p), Some(t)) = (pointer, t) {
                    let (txt, warn) = match self.host.check(op, t) {
                        Ok(_) => (self.t(&format!("e3d.cat.{}", t.cat.key())), None),
                        Err(k) => (self.t(k), Some(ov.warning)),
                    };
                    paint::label(&painter, p + Vec2::new(24.0, 24.0), &txt, fg, bg, warn);
                }
                if let (true, Some(t)) = (click, t) {
                    let mut st = std::mem::take(&mut self.host);
                    let r = st.click(ed, op, t);
                    self.host = st;
                    ed.status = Some(match r {
                        Ok(k) => self.t(k),
                        Err(e) => self.err(&e),
                    });
                }
            }
            _ => {}
        }

        // ---- work plane, snap, input, hint ----
        if routed
            || matches!(
                self.tool,
                Tool::Create(_) | Tool::Measure | Tool::Pick3 | Tool::Mirror | Tool::Array
            )
        {
            // a plan tool draws on the active level, whatever plane the 3D tools use
            let wp = plan_route::plane_for(ed, self.plane, self.plan_z);
            if let Some(p) = pointer.and_then(|p| wp.hit(&cam.ray(p))) {
                paint::plane_grid(&painter, &cam, &wp, p, step_at(p), fg);
            }
        }
        // tool preview of the editor (session, else the wall draft of the plan) as volumes
        let seps = room3d::sep_lines(ed);
        if !seps.is_empty() {
            let ad = adapter_at(&view.camera, rect, zero, &plan_route::plane_for(ed, self.plane, self.plan_z));
            for d in crate::interact::preview::draws(&seps, &ad) {
                if let crate::interact::Draw::Path { pts, .. } = d {
                    let pts: Vec<egui::Pos2> = pts.into_iter().map(egui::Pos2::from).collect();
                    for s in pts.windows(2) {
                        painter.line_segment([s[0], s[1]], egui::Stroke::new(2.0, room3d::SEP_LINE));
                    }
                }
            }
        }
        let prims = ed.preview_bodies();
        if !prims.0.is_empty() {
            let units = ed.tool.units;
            let ad = adapter_at(&view.camera, rect, zero, &plan_route::plane_for(ed, self.plane, self.plan_z));
            let draws = crate::interact::preview::draws(&prims.0, &ad);
            crate::overlay::paint_preview(&painter, &draws, ov, &|v| {
                crate::units::display_length(v, units)
            });
        }
        // a boundary sketch and a solid bring the bars they have in the plan
        if self.tool == Tool::Select && routed {
            let (room, t) = (bar_room(ui.ctx(), rect), crate::tools::tokens_3d(view.dark));
            for (q, text) in ed.sketch.as_ref().map(crate::sketch_mode::notes).unwrap_or_default() {
                if let Some(at) = cam.to_screen(zero.to_scene([q.x, q.y, ed.elevation])) {
                    paint::label(&painter, at + Vec2::new(8.0, -8.0), &text, fg, bg, None);
                }
            }
            let own = ui.push_id("own_bar_3d", |ui| match ed.sketch.is_some() {
                true => crate::sketch_mode::bar(ui, room, ed, t),
                false => crate::solid_tools::options(ui, room, ed.tool.units, t),
            });
            bar_h = own.inner.unwrap_or(bar_h);
        }
        if let (Some(s), Some(_)) = (self.snap, pointer) {
            if let Some(at) = cam.to_screen(s.p) {
                let n = snap_list.len();
                let mut label = self.t(&format!("e3d.snap.{}", s.kind.key()));
                if n > 1 {
                    label = format!("{label} · Tab {}/{n}", self.cycle % n + 1);
                }
                paint::snap(&painter, at, s.kind, &label, ov);
            }
        }
        if self.tool == Tool::Measure {
            let picks: Vec<egui::Pos2> = self
                .ms
                .picks
                .points(&ed.model)
                .into_iter()
                .filter_map(|q| cam.to_screen(ed.scene_origin().to_scene(q)))
                .collect();
            crate::tools::measure::paint_picks(&painter, &picks, pointer, &crate::ui_kit::from_theme(&ddc_ui::theme::of(ui.ctx())));
        }
        if let (Some(t), Some(p), None, false) = (&self.typing, pointer, &self.edit_dim, typed_shown) {
            paint::input_box(&painter, p, t, ov);
        }
        let hint = self.t(&self.hint_key());
        // a plan tool armed on the idle view has its own option bar there, and the Select hint
        // would tell of another tool
        let hosted = self.tool == Tool::Select && routed;
        // under the view bar and the routed plan tool's option bar
        let own_bar = hosted || barred || matches!(self.tool, Tool::Mep(_));
        let mut at = if self.plan_tool.is_some() || own_bar {
            bar_room(ui.ctx(), rect).left_top() + Vec2::new(12.0, 12.0 + bar_h)
        } else {
            under_bar(ui.ctx(), rect).left_top() + Vec2::splat(12.0)
        };
        if !hosted && (self.tool != Tool::Select || self.gizmo) {
            at.y = paint::note(&painter, at, &hint, fg, bg).bottom() + 4.0;
        }
        if let Some(on) = self.drawn_on(ed, hosted || (self.plan_tool.is_some() && self.wall_lift() == 0.0)) {
            paint::note(&painter, at, &on, fg, bg);
        }
        if self.tool == Tool::Measure {
            use crate::tools::measure as tm;
            let views = [ddc_model::ViewKey::ThreeD, ddc_model::ViewKey::Plan(ed.level)];
            let keep = self.ms.mode == measure_saved::Mode::Chain && self.measure.pts.len() > 1;
            let at = under_bar(ui.ctx(), rect).left_top() + Vec2::new(12.0, 44.0);
            use measure_saved::Mode as M;
            let modes = [M::Distance, M::Clear, M::Angle, M::Area, M::Volume, M::Slope, M::Point, M::Radius, M::Chain];
            match tm::strip(ui.ctx(), "3d", at, self.ms.mode, &modes, keep, !labels.is_empty()) {
                Some(tm::StripAct::Mode(m)) => {
                    self.ms.mode = m;
                    self.ms.picks.clear();
                    self.measure.clear();
                    self.measure_held.clear();
                }
                Some(tm::StripAct::Keep) => {
                    if let Err(e) = measure_tool::keep_chain_held(ed, &self.measure.pts, &self.measure_held) {
                        let m = self.err(&e);
                        ed.say(crate::status::Severity::Error, m);
                    }
                    self.measure.clear();
                    self.measure_held.clear();
                }
                Some(tm::StripAct::DeleteAll) => {
                    let ids = tm::shown(ed, &views).iter().map(|i| i.id).collect();
                    tm::delete(ed, ids);
                    self.ms.selected = None;
                }
                None => {}
            }
            tm::list(ui.ctx(), ed, "3d", &views);
            if let Some(q) = tm::take_zoom(ui.ctx(), "3d") {
                view.camera.target = ed.scene_origin().to_scene(q);
            }
        }
        // what the hand did now shows in the next frame; a tool that waits asks for none
        if self.drag.is_some() || (self.tool != Tool::Select && ui.input(|i| !i.events.is_empty())) {
            ui.ctx().request_repaint();
        }
    }

    /// The level or plane the next point goes on, said before the click: a plan tool draws on
    /// the active level (past the first point of a move or copy, at that point's height), the
    /// view's own drawing tools on the work plane.
    fn drawn_on(&self, ed: &Editor, plan: bool) -> Option<String> {
        let cat = crate::lang_catalog(crate::flag_lang(self.ru));
        if plan {
            let on = ed.otool.in_sight().filter(|_| ed.opening_mode).map_or(ed.level, |w| w.level);
            let name = ed.levels().into_iter().find(|l| l.0 == on).map(|l| l.1)?;
            let past = self.plan_z.filter(|_| plan_route::points(ed) > 0).map(|z| z - ed.elevation);
            let off = plan_route::run_height(ed).or(past).unwrap_or(0.0);
            if off.abs() < 1e-6 {
                return Some(cat.tf("cmd_buttons.wpw.now.on_level", &[("level", &name)]));
            }
            let off = crate::units::display_length(off, ed.tool.units);
            return Some(cat.tf("wpw.now.level", &[("level", &name), ("offset", &off)]));
        }
        matches!(self.tool, Tool::Create(_) | Tool::Mirror | Tool::Array | Tool::Mep(_))
            .then(|| wp_win::describe(self, ed, cat))
    }

    /// The wall drawn first under the ray, on whatever level, with its model point; `None` when
    /// something else is in front. A wall just drawn has no body yet: its own box is met.
    #[allow(clippy::too_many_arguments)]
    fn wall_in_sight(
        &self,
        view: &Viewport,
        ed: &Editor,
        bodies: &Bodies,
        scene: &Scene,
        r: &Ray,
        p: &crate::interact::Pointer,
        zero: crate::scene_origin::SceneOrigin,
    ) -> Option<(ddc_geom::V3, crate::interact::host::Stand)> {
        use crate::interact::host;
        use crate::view3d::{scene::cat_index, PICK_COVERAGE};
        let off = |s: Sel| view.nav.view_hidden.contains(&s) || !self.vis.visible(ed, s);
        let sel = |e: u32| match scene3d::target_of(e, &self.ext) {
            Some(t) => t.and_then(Target::sel),
            None => ed.sel_of_element(e),
        };
        let seen = view.seen_hit(scene, r, &|e| {
            let e = crate::reveal::unpack(e);
            e != crate::scene_ids::AI_PREVIEW && !sel(e).is_some_and(off)
        });
        let wall = cat_index("wall");
        let new = |id: i64| bodies.of(Target::new(Cat::Wall, id)).is_none() && !off(Sel::Wall(id));
        let shown = view.nav.coverage_table()[usize::from(wall)] >= PICK_COVERAGE;
        let fresh = if shown { host::wall_hit_of(ed, &p.ray, &new) } else { None };
        let far = |q: ddc_geom::V3| (q - p.ray.o).dot(p.ray.d);
        let at = seen.map(|h| face_point(h.point, zero));
        let cut = view.clip();
        let fresh = fresh.filter(|h| cut.keeps(zero.to_scene([h.p.x, h.p.y, h.p.z])));
        if let Some(h) = fresh.filter(|h| at.is_none_or(|a| far(h.p) < far(a))) {
            let crate::interact::Target::Elem(_, id) = h.target else { return None };
            return Some((h.p, host::wall_of(ed, id)?));
        }
        let (hit, at) = (seen?, at?);
        let e = crate::reveal::unpack(hit.element);
        // over a door or window an opening is refused by the wall that has it
        let s = match sel(e).map(|s| if ed.opening_mode { ed.whole(s) } else { s }) {
            Some(Sel::Wall(id)) => host::wall_of(ed, id)?,
            Some(Sel::Opening(id)) if ed.opening_mode => host::wall_of(ed, ed.opening(id)?.wall)?,
            None if crate::scene_ids::is_away(e) => match [0, wall].contains(&scene.cat(hit.mesh)) {
                true => host::wall_at(ed, at)?,
                false if ed.opening_mode => host::filled_at(ed, at)?,
                false => return None,
            },
            _ => return None,
        };
        (!view.nav.view_hidden.contains(&Sel::Wall(s.wall.id))).then_some((at, s))
    }

    /// Status-line text for an edit error.
    fn err(&self, e: &ddc_model::Error) -> String {
        format!("{}: {}", self.t("e3d.err"), err_text(self.ru, e))
    }

    /// Whether a tool of this view holds points not yet written to the model.
    // not the measure chain: it writes nothing and may stay while the model is undone
    fn has_points(&self) -> bool {
        self.create.as_ref().is_some_and(|c| !c.pts.is_empty())
            || !self.mep.pts.is_empty()
            || !self.pick3.is_empty()
            || self.ma.has_point()
    }

    /// Takes back the last clicked point (Backspace, Ctrl+Z while drawing).
    fn take_back_point(&mut self, ed: &mut Editor) {
        self.typing = None;
        // a wall or beam of the chain that is built already goes, and its start is drawn from again
        let depth = ed.undo_depth();
        let built = self.create.as_mut().and_then(|c| c.made.pop().filter(|m| c.pts.len() == 1 && m.1 == depth));
        if let Some((from, _)) = built {
            ed.undo();
            if let Some(c) = self.create.as_mut() {
                c.held = None;
                c.pts = vec![from];
            }
        } else if let Some(c) = self.create.as_mut().filter(|c| !c.pts.is_empty()) {
            c.held = None;
            c.pts.pop();
        } else if self.mep.pts.len() > 1 {
            self.mep.pts.pop();
        } else if !self.mep.pts.is_empty() {
            self.mep.clear();
        } else if self.measure.pts.pop().is_none() && self.pick3.pop().is_none() {
            self.ma.clear_points();
        }
    }

    fn escape(&mut self) {
        // everything at once: a cancelled drag leaves no input field or key capture behind
        let drag = self.drag.take().is_some();
        let typing = self.typing.take().is_some();
        let dim = self.edit_dim.take().is_some();
        if drag || typing || dim {
            return;
        }
        if let Some(c) = &mut self.create {
            if c.held.take().is_some() || c.pts.pop().is_some() {
                return;
            }
        }
        if self.ms.selected.take().is_some() {
            return;
        }
        if !self.measure.pts.is_empty() || !self.ms.picks.is_empty() {
            self.measure.clear();
            self.measure_held.clear();
            self.ms.picks.clear();
            return;
        }
        if !self.pick3.is_empty() {
            self.pick3.clear();
            return;
        }
        if self.mep.pts.pop().is_some() {
            if self.mep.pts.is_empty() {
                self.mep.clear();
            }
            return;
        }
        if self.ma.clear_points() || self.host.clear() {
            return;
        }
        self.link_click = Some(None);
        self.set_tool(Tool::Select);
    }

    /// Makes the level that holds the model height `z` active (the highest one at or below it).
    /// `p` is the other level's point under ray `r`: a scene part there names its own level and
    /// target; anything else (walls, slabs) goes by the height of the point.
    fn go_level_of(&mut self, ed: &mut Editor, r: &Ray, p: Vec3) {
        let Some((level, target)) = level_of_click(&self.cache, ed, r, p) else {
            return;
        };
        let dz = Vec3::Z * ed.elevation as f32;
        ed.set_level(level);
        if ed.level != level {
            return;
        }
        self.reclick = Some(Reclick {
            level,
            target,
            ray: Ray { origin: r.origin + dz, dir: r.dir },
            at: p + dz,
            gen: self.gen,
            frames: 0,
        });
    }

    /// A click that hit nothing pickable but another level's body (the default Select tool and the
    /// box tool alike): that level becomes active and the body is selected once its scene is built.
    #[allow(clippy::too_many_arguments)]
    fn other_level_click(
        &mut self,
        ed: &mut Editor,
        bodies: &Bodies,
        scene: &Scene,
        ray: Option<&Ray>,
        q: &pick::Query,
        t: Option<Target>,
        add: bool,
    ) {
        if add {
            return;
        }
        self.link_click = Some(None);
        if t.is_some() {
            return;
        }
        match ray.and_then(|r| Some((r, bodies.other_level_point(scene, r, q)?))) {
            // a linked model has no level of its own to go to
            Some((_, (p, true))) => self.link_click = Some(Some(p)),
            Some((r, (p, false))) => self.go_level_of(ed, r, p),
            None => {}
        }
    }

    /// The pending click of a level switch, once the new level's scene and bodies are built.
    fn finish_reclick(&mut self, ed: &mut Editor, scene: &Scene) {
        let Some(mut rc) = self.reclick.take() else { return };
        if ed.level != rc.level || rc.frames >= RECLICK_FRAMES {
            return;
        }
        if rc.gen == self.gen {
            rc.frames += 1;
            self.reclick = Some(rc);
            return;
        }
        let Some(bodies) = self.bodies.as_ref() else { return };
        let r = Ray {
            origin: rc.ray.origin - Vec3::Z * ed.elevation as f32,
            dir: rc.ray.dir,
        };
        let full = pick::Query { full: true, ..pick::ALL };
        let t = rc
            .target
            .filter(|t| bodies.of(*t).is_some())
            .or_else(|| {
                let at = rc.at - Vec3::Z * ed.elevation as f32;
                let seen = bodies.hits_at(scene, &r, &full, at);
                crate::pick_rules::choose(&crate::pick_rules::filter3(ed, seen), 0).map(|h| h.target)
            })
            .or_else(|| {
                let seen = bodies.hits_in(scene, &r, &full);
                crate::pick_rules::choose(&crate::pick_rules::filter3(ed, seen), 0).map(|h| h.target)
            });
        if t.is_some() {
            self.click_select(ed, t, SelMods::Replace);
        }
    }

    /// A click made `level` active and its element is not selected yet.
    pub fn awaits_click(&self, level: i64) -> bool {
        self.reclick.as_ref().is_some_and(|r| r.level == level)
    }

    fn click_select(&mut self, ed: &mut Editor, t: Option<Target>, how: SelMods) {
        if matches!(how, SelMods::Add | SelMods::Remove) {
            let new: Vec<Target> = t.into_iter().collect();
            let ts = crate::selection::combine(&self.sel, &new, how == SelMods::Add, how == SelMods::Remove);
            self.set_sel(ed, ts);
            return;
        }
        let mut ts = if how == SelMods::Toggle { self.sel.clone() } else { vec![] };
        if let Some(t) = t {
            if let Some(i) = ts.iter().position(|x| *x == t) {
                ts.remove(i);
            } else {
                ts.push(t);
            }
        }
        self.set_sel(ed, ts);
    }

    /// Box of the picked elements in scene coordinates, bodies of every kind included.
    pub fn sel_aabb(&self) -> Option<Aabb> {
        let bodies = self.bodies.as_ref()?;
        let mut b = ddc_render::Aabb::EMPTY;
        for t in &self.sel {
            if let Some(i) = bodies.of(*t) {
                b.union(&bodies.list[i].aabb);
            }
        }
        (!b.is_empty()).then_some(b)
    }

    /// Where the lowest ceiling or slab over the picked rooms begins, at most their own height;
    /// `None` unless only rooms are picked.
    pub fn room_top(&self) -> Option<f32> {
        let bodies = self.bodies.as_ref()?;
        if self.sel.iter().any(|t| t.cat != Cat::Room) {
            return None;
        }
        let top = |r: &Aabb| {
            let mid = (r.min + r.max) * 0.5;
            let over = bodies.list.iter().filter(|b| matches!(b.target, Some(Target { cat: Cat::Ceiling | Cat::Slab, .. })));
            over.map(|b| &b.aabb)
                .filter(|o| o.min.z > mid.z && (0..2).all(|k| o.min[k] <= mid[k] && mid[k] <= o.max[k]))
                .fold(r.max.z, |z, o| z.min(o.min.z))
        };
        self.sel.iter().filter_map(|t| bodies.of(*t)).map(|i| top(&bodies.list[i].aabb)).reduce(f32::min)
    }

    /// Vertices of the picked bodies in scene coordinates.
    pub fn sel_points(&self, scene: &ddc_render::Scene) -> Vec<Vec3> {
        let Some(bodies) = self.bodies.as_ref() else {
            return vec![];
        };
        let mut v = vec![];
        for t in &self.sel {
            if let Some(i) = bodies.of(*t) {
                bodies.list[i].for_tris(scene, |tri| v.extend(tri));
            }
        }
        v
    }

    fn gizmo_origin(&self, bodies: &Bodies) -> Option<Vec3> {
        let mut b = ddc_render::Aabb::EMPTY;
        for t in &self.sel {
            if let Some(i) = bodies.of(*t) {
                b.union(&bodies.list[i].aabb);
            }
        }
        (!b.is_empty()).then(|| {
            Vec3::new(
                (b.min.x + b.max.x) * 0.5,
                (b.min.y + b.max.y) * 0.5,
                b.min.z,
            )
        })
    }

    fn finish_grip(&mut self, ed: &mut Editor) {
        if !matches!(self.drag, Some(Drag3::Grip { .. })) {
            return;
        }
        let Some(Drag3::Grip { g, to, ok }) = self.drag.take() else {
            return;
        };
        let angle = matches!(g.axis, Axis3::Ring { .. });
        let unreadable = self.unreadable(angle, ed);
        let typed = self.typing.take().and_then(|s| parse_value(&s, angle, ed));
        if unreadable {
            // the button let go on a mistyped value does not take the cursor's place instead
            self.say_unreadable(ed);
        } else if let Some(v) = typed {
            self.commit_typed(ed, g, v, to);
        } else if !ok {
            // say why the element stays where it was
            if let Err(e) = grips::preview(&ed.model, ed.scene_origin(), &g, to) {
                ed.say(crate::status::Severity::Refusal, self.err(&e));
            }
        } else if (to - g.pos).length() > 1e-6 {
            self.commit_grip(ed, g, to);
        }
    }

    fn say_unreadable(&self, ed: &mut Editor) {
        ed.say(crate::status::Severity::Refusal, crate::tr("e3d.err.value", &[]));
    }

    /// A typed value is taken as typed or refused, never quietly cut to what fits.
    fn commit_typed(&mut self, ed: &mut Editor, g: Grip3, v: f32, to: Vec3) {
        use grips::Role3;
        let opening = g.target.cat == Cat::Opening
            && matches!(g.role, Role3::Along | Role3::Sill | Role3::Head | Role3::Width);
        let id = g.target.id;
        let cut = opening
            .then(|| {
                let (wall, o) = grips::opening_row(&ed.model, id).ok()?;
                let c = grips::clamp_opening(&ed.model, wall, &o, &g.role, v as f64).ok()?;
                let got = match g.role {
                    Role3::Along => c.along,
                    Role3::Width => c.width,
                    Role3::Head => c.height,
                    _ => c.sill,
                };
                ((got - v as f64).abs() > 1e-4).then_some((o, got))
            })
            .flatten();
        let Some((o, got)) = cut else {
            if (to - g.pos).length() > 1e-6 {
                self.commit_grip(ed, g, to);
            }
            return;
        };
        let v = v as f64;
        // sizes go the way of the plan and the properties: refused there, with a slide offered
        match g.role {
            Role3::Width => ed.set_opening_dims(id, v, o.height, o.sill),
            Role3::Head => ed.set_opening_dims(id, o.width, v, o.sill),
            Role3::Sill => ed.set_opening_dims(id, o.width, o.sill + o.height - v, v),
            _ => {
                let n = fmt_len(got as f32, ed);
                ed.say(crate::status::Severity::Refusal, crate::tr("e3d.err.nearest", &[("v", &n)]));
            }
        }
        self.grip_cache = None;
    }

    fn commit_grip(&mut self, ed: &mut Editor, g: Grip3, to: Vec3) {
        let origin = ed.scene_origin();
        let target = g.target;
        crate::grips::take_warnings();
        // an end or a point dropped on a snap mark takes the model's own numbers
        let on = snap_exact::at(ed, self.snap.as_ref(), to);
        let r = ed.run_op(OpFn(Arc::new(move |m: &mut ddc_model::Model| match (&g.role, on) {
            (grips::Role3::Plan(p), Some((x, y))) => crate::grips::apply(m, p, ddc_geom::v2(x, y)),
            (grips::Role3::End3(k), Some((x, y))) if g.target.cat == Cat::Beam => {
                grips::apply(m, origin, &g, to)?;
                let mut b = m.beam(g.target.id)?;
                let end = if *k == 0 { &mut b.a } else { &mut b.b };
                (end.0, end.1) = (x, y);
                m.update_beam(g.target.id, &b)
            }
            _ => grips::apply(m, origin, &g, to),
        })));
        match r {
            Err(e) => ed.status = Some(self.err(&e)),
            Ok(()) => {
                if let Some(w) = crate::grips::take_warnings() {
                    ed.status = Some(w);
                }
                crate::gap_ui::report(ed, &gap_live::keys(&[target]));
            }
        }
        self.grip_cache = None;
    }

    fn finish_gizmo(&mut self, ed: &mut Editor, copy: bool) {
        if !matches!(self.drag, Some(Drag3::Gizmo { .. })) {
            return;
        }
        let Some(Drag3::Gizmo { d, x }) = self.drag.take() else {
            return;
        };
        let typed = self.typing.take().filter(|s| !s.trim().is_empty());
        if typed.is_some_and(|s| move_value(&s, d.is_rotate(), ed).is_none()) {
            self.say_unreadable(ed);
            return;
        }
        let Some(x) = x.filter(|x| !x.is_identity()) else {
            return;
        };
        self.commit_xform(ed, x, copy);
    }

    /// One transform of the selection as one undo step; a refusal goes to the status line.
    pub(crate) fn commit_xform(&mut self, ed: &mut Editor, x: Xform, copy: bool) {
        if copy && self.made.has(ed, |m| m.0 == self.sel && m.1 == x) {
            ed.say(crate::status::Severity::Refusal, crate::modify_tools::already_there());
            return;
        }
        let done = commit_sel(ed, &self.sel, x, copy);
        if done && copy {
            self.made.push(ed, (self.sel.clone(), x));
        }
        self.grip_cache = None;
    }
}

/// One transform of `ts` as one undo step, for the 3D view and the sections; a refusal goes to
/// the status line. True when something was written.
pub(crate) fn commit_sel(ed: &mut Editor, ts: &[Target], x: Xform, copy: bool) -> bool {
    commit_as(ed, ts, x, copy, false)
}

/// [`commit_sel`]; with `keep` a copy to another level leaves its originals selected, also one
/// the worker writes.
pub(crate) fn commit_as(ed: &mut Editor, ts: &[Target], x: Xform, copy: bool, keep: bool) -> bool {
    if !copy && matches!(x, Xform::Move(_)) {
        let picked: Vec<(String, i64)> =
            ts.iter().filter_map(|t| crate::clip_tools::pick_item(*t)).collect();
        if let Some(why) = crate::clip_tools::lone_member(ed, &picked) {
            ed.say(crate::status::Severity::Refusal, why);
            return false;
        }
    }
    if let (true, Xform::Move(d)) = (copy, x) {
        let picked = gap_live::keys(ts);
        let whole = picked.len() == ts.len() && ts.iter().all(|t| xform::supported(t.cat));
        let by = (math::typed(d.x), math::typed(d.y), math::typed(d.z));
        // a refused one is not laid: the next try says its own reason, not "already there"
        if let Some(put) = whole.then(|| crate::clip_tools::copy_to_storey(ed, &picked, by, keep)).flatten() {
            return put;
        }
    }
    let note = xform::partial_note(ts, &x, copy);
    let keys = gap_live::keys(ts);
    let zero = ed.scene_origin();
    let label = if copy { "edit3d_copy" } else { "edit3d_xform" };
    // a hosted railing is placed by its host, unless the host moves along
    let held = !copy
        && ts.iter().any(|t| {
            t.cat == Cat::Railing
                && ed.model.railing_follows(t.id).ok().flatten().is_some_and(|(_, h)| {
                    !ts.iter().any(|o| o.id == h && o.cat != Cat::Railing)
                })
        });
    let ts = ts.to_vec();
    let r = ed.apply_ext(crate::tools::Rec::new(label, move |m| {
        if copy {
            return crate::clip_tools::copy_unless_there(m, |m| xform::copies_at(m, zero, &ts, &x)).map(|()| 1);
        }
        xform::apply_at(m, zero, &ts, &x, false)
    }));
    match r {
        // nothing was done: no undo step, but the drag did not vanish silently
        Err(ddc_model::Error::Invalid(k)) if k == "e3d.err.noop" => {
            if !x.is_identity() {
                ed.say(crate::status::Severity::Refusal, crate::tr("e3d.err.fixed", &[]));
            }
            false
        }
        Err(e) if crate::clip_tools::is_taken(&e) => {
            ed.say(crate::status::Severity::Refusal, crate::modify_tools::already_there());
            false
        }
        Err(e) => {
            let m = format!("{}: {}", crate::tr("e3d.err", &[]), err_text(crate::ui_is_ru(), &e));
            ed.say(crate::status::Severity::Error, m);
            false
        }
        Ok(()) => {
            if let Some(n) = note {
                ed.say(crate::status::Severity::Warning, n);
            } else if held {
                ed.say(crate::status::Severity::Warning, crate::tr("e3d.err.fixed", &[]));
            }
            if !copy {
                crate::gap_ui::report(ed, &keys);
            }
            ed.say_let_go();
            true
        }
    }
}

/// The point `p` of a drag of the plan grip `g` under the plan's direction aids (the same
/// `angle_aid` pull as in the plan view); other grips and an unaimed drag keep `p`. On its ray
/// the point stops at the line of `snap`, on a free plane at the length `step`.
pub fn aim_grip(ed: &Editor, g: &Grip3, p: Vec3, rad: f64, hold: &mut crate::angle_aid::Aim, snap: Option<&Snap>, step: f32) -> Vec3 {
    let grips::Role3::Plan(pg) = &g.role else {
        return p;
    };
    let o = ed.scene_origin();
    let plan = |p: Vec3| {
        let w = o.to_world(p);
        ddc_geom::v2(w[0], w[1])
    };
    let at = plan(p);
    let on = snap
        .filter(|s| s.kind.plan_kind().is_some())
        .map(|s| plan(s.p));
    let free = snap.is_none_or(|s| s.kind == SnapKind::Plane);
    let grid = if free { f64::from(step) } else { 0.0 };
    match crate::grips::aim_point(ed, pg, at, rad, hold, on, grid) {
        Some(q) => o.at(q.x, q.y, p.z),
        None => p,
    }
}

/// Grip point under the ray with constraint, snap and step.
pub fn grip_to(
    g: &Grip3,
    r: &Ray,
    snap: Option<&Snap>,
    ctrl: bool,
    step: f32,
    shift: bool,
) -> Option<Vec3> {
    let on_line = |d: Vec3| -> Option<Vec3> {
        let p = match snap {
            Some(s) => g.pos + d * (s.p - g.pos).dot(d),
            None => g.pos + d * ray_line(r, g.pos, d)?,
        };
        Some(if snap.is_none() && step > 0.0 {
            g.typed(round_to(g.value(p), step), p)
        } else {
            p
        })
    };
    match g.axis {
        Axis3::Line(d) => on_line(d),
        Axis3::Plane(_) if ctrl && g.lifts() => {
            let p = match snap {
                Some(s) => g.pos.with_z(s.p.z),
                None => g.pos + Vec3::Z * ray_line(r, g.pos, Vec3::Z)?,
            };
            Some(if snap.is_none() && step > 0.0 {
                p.with_z(round_to(p.z, step))
            } else {
                p
            })
        }
        Axis3::Plane(n) => {
            let p = match snap {
                Some(s) => s.p - n * (s.p - g.pos).dot(n),
                None => ray_plane(r, g.pos, n)?.1,
            };
            Some(if snap.is_none() && step > 0.0 && n.z.abs() > 0.999 {
                Vec3::new(round_to(p.x, step), round_to(p.y, step), p.z)
            } else {
                p
            })
        }
        Axis3::Ring { center, axis, .. } => {
            let p = match snap {
                Some(s) => s.p - axis * (s.p - center).dot(axis),
                None => ray_plane(r, center, axis)?.1,
            };
            let a = g.value(p);
            let a = if snap.is_none() {
                round_to(a, if shift { 15.0 } else { 5.0 })
            } else {
                a
            };
            Some(g.typed(a, p))
        }
    }
}

// ---- commands ----

fn open(a: &mut EditorApp, t: Tool) {
    // a tool left on under another view is shown again, not switched off unseen
    let seen = a.sees_3d();
    a.show_tool_view(true);
    let e = &mut a.view.e3;
    let t = if seen && e.tool == t && t != Tool::Select {
        Tool::Select
    } else {
        t
    };
    e.set_tool(t);
    // a wall starts unturned, as in plan
    if t == Tool::Create(create::Kind::Wall) {
        a.ed.tool.flip = false;
    }
}

/// Another measuring kind keeps the running tool on.
fn open_measure(a: &mut EditorApp) {
    if a.view.e3.tool != Tool::Measure || !a.sees_3d() {
        open(a, Tool::Measure);
    }
}

fn wp_ref(a: &mut EditorApp) {
    a.show_tool_view(true);
    let rps = a.ed.model.ref_planes().unwrap_or_default();
    let e = &mut a.view.e3;
    let cur = match e.plane.source {
        plane::Source::Ref(id) if e.plane_user => rps.iter().position(|r| r.0 == id),
        _ => None,
    };
    let next = cur.map_or(0, |i| i + 1);
    match rps
        .get(next)
        .or(rps.first())
        .and_then(|r| WorkPlane::vertical_at(r.0, r.1, r.2, e.plane_zero))
    {
        Some(mut wp) => {
            wp.origin.z = 0.0;
            e.plane = wp;
            e.plane_user = true;
            e.plane_elev = a.ed.elevation;
            a.ed.status = Some(tr(e.ru, "e3d.wp.set"));
        }
        None => a.ed.status = Some(tr(e.ru, "e3d.wp.no_ref")),
    }
}

/// Module commands: the ribbon "Modify" tab, and the "3D" and "Work plane" groups.
pub fn register(a: &mut EditorApp) {
    scene3d::connect();
    a.register_command("e3d.gizmo", |a| {
        a.show_tool_view(true);
        let e = &mut a.view.e3;
        e.gizmo = !e.gizmo;
        e.set_tool(Tool::Select);
    });
    a.register_command("e3d.box", |a| open(a, Tool::Box));
    a.register_command("e3d.measure", |a| open(a, Tool::Measure));
    a.register_command("e3d.measure.distance", |a| {
        a.view.e3.ms.mode = measure_saved::Mode::Distance;
        open_measure(a);
    });
    a.register_command("e3d.measure.gap", |a| {
        a.view.e3.ms.mode = measure_saved::Mode::Clear;
        open_measure(a);
    });
    a.register_command("e3d.measure.angle", |a| {
        a.view.e3.ms.mode = measure_saved::Mode::Angle;
        open_measure(a);
    });
    a.register_command("e3d.measure.area", |a| {
        a.view.e3.ms.mode = measure_saved::Mode::Area;
        open_measure(a);
    });
    a.register_command("e3d.measure.volume", |a| {
        a.view.e3.ms.mode = measure_saved::Mode::Volume;
        open_measure(a);
    });
    a.register_command("e3d.measure.slope", |a| {
        a.view.e3.ms.mode = measure_saved::Mode::Slope;
        open_measure(a);
    });
    a.register_command("e3d.measure.chain", |a| {
        a.view.e3.ms.mode = measure_saved::Mode::Chain;
        open_measure(a);
    });
    a.register_command("e3d.snap", |a| {
        // one switch for plan and 3D: the same toggle as F3 in the status bar
        crate::shell::status_bar::h_snap(a);
        let e = &mut a.view.e3;
        a.ed.status = Some(tr(
            e.ru,
            if e.snaps_off {
                "e3d.snap.off"
            } else {
                "e3d.snap.on"
            },
        ));
    });
    a.register_command("e3d.wp_level", |a| {
        a.show_tool_view(true);
        let e = &mut a.view.e3;
        e.plane_user = false;
        e.plane = WorkPlane::level(a.ed.level, 0.0);
        a.ed.status = Some(tr(e.ru, "e3d.wp.set"));
    });
    a.register_command("e3d.wp_face", |a| open(a, Tool::Face));
    a.register_command("e3d.wp_ref", wp_ref);
    a.register_command("e3d.wp_pick", |a| open(a, Tool::Pick3));
    wp_win::register(a);
    a.register_command("e3d.wall", |a| open(a, Tool::Create(create::Kind::Wall)));
    a.register_command("e3d.floor", |a| open(a, Tool::Create(create::Kind::Floor)));
    a.register_command("e3d.column", |a| {
        open(a, Tool::Create(create::Kind::Column))
    });
    a.register_command("e3d.beam", |a| open(a, Tool::Create(create::Kind::Beam)));
    mep_draw::register(a);
    a.register_command("e3d.roof", |a| open(a, Tool::Create(create::Kind::Roof)));
    a.register_command("e3d.attach_top", |a| open(a, Tool::Host(host3d::Op::AttachTop)));
    a.register_command("e3d.attach_base", |a| open(a, Tool::Host(host3d::Op::AttachBase)));
    a.register_command("e3d.join", |a| open(a, Tool::Host(host3d::Op::Join)));
    a.register_command("e3d.unjoin", |a| open(a, Tool::Host(host3d::Op::Unjoin)));
    a.register_command("e3d.cut", |a| open(a, Tool::Host(host3d::Op::Cut)));
}

/// Module command ids (for data checks).
pub const COMMANDS: [&str; 28] = [
    "e3d.gizmo",
    "e3d.box",
    "e3d.measure",
    "e3d.measure.distance",
    "e3d.measure.gap",
    "e3d.measure.angle",
    "e3d.measure.area",
    "e3d.measure.volume",
    "e3d.measure.slope",
    "e3d.measure.chain",
    "e3d.snap",
    "e3d.wp_level",
    "e3d.wp_face",
    "e3d.wp_ref",
    "e3d.wp_pick",
    "e3d.wall",
    "e3d.floor",
    "e3d.column",
    "e3d.beam",
    "e3d.duct",
    "e3d.pipe",
    "e3d.tray",
    "e3d.roof",
    "e3d.attach_top",
    "e3d.attach_base",
    "e3d.join",
    "e3d.unjoin",
    "e3d.cut",
];

#[cfg(test)]
mod pick_hint_tests {
    use super::*;

    /// After the first of the three points Esc only takes the points back.
    #[test]
    fn a_work_plane_by_three_points_says_cancel_after_the_first() {
        let mut e = Edit3d::default();
        e.set_tool(Tool::Pick3);
        assert_eq!(e.pick_hint(), Some(("ix.hint.pick_point", false)));
        e.pick3.push(Vec3::ZERO);
        assert_eq!(e.pick_hint(), Some(("ix.hint.pick_point", true)));
    }
}
