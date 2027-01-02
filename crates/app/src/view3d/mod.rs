// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D views and navigation: the view cube (faces, edges, corners, drag, home), orbit around
//! the selection or the point under the cursor, smooth transitions, perspective/ortho, walk
//! and fly (WASD), the section box (handles, numbers, to selection, to level) with section
//! fills by material, visual styles, category rules (visibility, transparency), temporary
//! hide/isolate/focus of categories, saved 3D views (`view_def` + `prop`, see ddc-model).
//! State is [`Nav`] in the `Viewport`; [`sync`] decorates the scene after the base build.

pub mod boxdrag;
pub mod cube;
#[cfg(test)]
mod cut_tests;
pub(crate) mod cutlines;
pub mod empty;
pub mod focus;
pub mod free_plane;
pub mod index_job;
pub(crate) mod nav_ui;
pub mod overlay;
pub mod perf_overlay;
pub mod picture;
pub mod saved;
pub mod shown;
pub mod scene;
pub mod section_plane;
pub mod settle;
#[cfg(test)]
mod tests;

use crate::editor::Sel;
use crate::shell::EditorApp;
use ddc_render::glam::Vec3;
use ddc_render::nav::{self, Pose, Transition, TRANSITION_S};
use ddc_render::{Aabb, Move, OrbitCamera, Quality, VisualStyle};
use crate::RenderState;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// 3D categories for visibility/transparency rules and temporary hiding.
pub const CATS: [&str; 10] = [
    "wall", "door", "window", "curtain", "floor", "roof", "stair", "structure", "mep", "other",
];
/// Their numbers in a vertex tag; 8 to 10 are `focus::CAT_EQUIPMENT` and its neighbours.
pub(crate) const CAT_NO: [u8; CATS.len()] = [1, 2, 3, 4, 5, 11, 12, 13, 6, 7];
/// Categories that were part of "other" in views saved before they had rules of their own.
pub(crate) const ONCE_OTHER: [&str; 3] = ["roof", "stair", "structure"];

/// Catalog key of a category's name.
pub(crate) fn cat_key(cat: &str) -> String {
    match cat {
        "roof" | "stair" => format!("selcat.{cat}"),
        "structure" => "flt.cat.structure".into(),
        _ => format!("v3d.cat.{cat}"),
    }
}

/// Orbit pivot at the point under the cursor — no farther than this many camera distances.
pub const PIVOT_MAX: f32 = 4.0;
/// Turn speed of the automatic orbit, degrees per second.
pub const AUTO_ORBIT_DEG_S: f32 = 12.0;
/// Coverage below which a category is not picked by the ray (it is see-through).
pub const PICK_COVERAGE: f32 = 0.5;

/// A ray hit is pickable: its category is neither hidden nor transparent (coverage `cov` indexed by
/// mesh category number) and the point is not cut off by the section box.
pub fn pickable(
    cov: &[f32; 16],
    scene: &ddc_render::Scene,
    section: Option<Aabb>,
    h: &ddc_render::Hit,
) -> bool {
    const EPS: f32 = 1e-3;
    let inside = section.is_none_or(|b| {
        (0..3).all(|k| h.point[k] >= b.min[k] - EPS && h.point[k] <= b.max[k] + EPS)
    });
    inside && cov[scene.cat(h.mesh) as usize] >= PICK_COVERAGE
}

/// Default cut height of a level's 3D view above the level (same as the plan), m.
pub const LEVEL_CUT: f64 = 1.2;
/// Bottom of a level's 3D view box below the level (captures the slab), m.
pub const LEVEL_BELOW: f64 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatRule {
    pub visible: bool,
    /// Transparency, %.
    pub transparency: u8,
}

impl Default for CatRule {
    fn default() -> Self {
        Self {
            visible: true,
            transparency: 0,
        }
    }
}

/// Temporary hiding, isolation or focus of categories (3D only; a saved view keeps the focus).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TempCats {
    Hide(BTreeSet<String>),
    Isolate(BTreeSet<String>),
    /// These solid, the rest of the model a pale ghost (`focus`).
    Focus(BTreeSet<String>),
}

/// Walk (horizontal) or fly (along the view direction); speed multiplier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walk {
    pub fly: bool,
    pub mult: f32,
}

/// How a walker stands: the eye over the floor (none: to be measured) and the height still to climb.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gait {
    tall: Option<f32>,
    rise: f32,
}

/// The height of the first surface at or below a point of the scene.
pub type Under<'a> = &'a dyn Fn(Vec3) -> Option<f32>;

/// Saved-view actions from the overlay (executed in `sync`, where the model is available).
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Save(String),
    Overwrite(i64),
    Rename(i64, String),
    Restore(i64),
    Delete(i64),
}

/// 3D UI string keys (i18n `v3d.json`).
pub const LABEL_KEYS: &[&str] = &[
    "v3d.stale.line",
    "v3d.stale.rebuild",
    "v3d.cube.top",
    "v3d.cube.bottom",
    "v3d.cube.front",
    "v3d.cube.back",
    "v3d.cube.right",
    "v3d.cube.left",
    "v3d.cube.tip",
    "v3d.home.set",
    "v3d.home.reset",
    "v3d.home.back",
    "v3d.home.tip",
    "sb.more.title",
    "cmd.view.orbit_center",
    "cmd.view.orbit_auto",
    "cmd.view.zoom_fit",
    "cmd.view.zoom_in",
    "cmd.view.zoom_out",
    "cmd.view.section_box",
    "cmd.view.section_plane",
    "cmd.view.section_flip",
    "v3d.cut.offset",
    "cmd.view.section_face",
    "v3d.cut.angle",
    "v3d.cut.turn",
    "v3d.cut.pick_hint",
    "v3d.cut.remove",
    "orient_cube.cube.up",
    "orient_cube.cube.down",
    "orient_cube.cube.left",
    "orient_cube.cube.right",
    "orient_cube.cube.cw",
    "orient_cube.cube.ccw",
    "orient_cube.cube.persp",
    "orient_cube.cube.ortho",
    "orient_cube.cube.home",
    "orient_cube.cube.fit",
    "v3d.compass.n",
    "v3d.compass.e",
    "v3d.compass.s",
    "v3d.compass.w",
    "v3d.compass.tip",
    "v3d.walk.hud",
    "v3d.walk.stand",
    "v3d.fly.hud",
    "v3d.walk.speed",
    "v3d.walk.unit.m",
    "v3d.walk.unit.ft",
    "v3d.proj.to_ortho",
    "v3d.proj.to_persp",
    "v3d.temp.show_all",
    "cmd.view.services_3d",
    "find_replace.all_levels",
    "mep.browser.empty",
    "v3d.box.title",
    "v3d.box.min",
    "v3d.box.max",
    "v3d.box.caps",
    "v3d.box.sel",
    "v3d.box.off",
    "v3d.box.handle.tip",
    "v3d.box.level",
    "v3d.box.whole",
    "v3d.views",
    "v3d.views.save",
    "v3d.views.name",
    "v3d.views.update",
    "v3d.views.delete",
    "browser.rename",
    "v3d.views.none",
    "v3d.hint.nav",
    "v3d.hint.nav_pro",
    "v3d.hint.nav_game",
    "v3d.hint.nav_keys",
    "v3d.nav.orbit",
    "v3d.nav.orbit_tip",
    "v3d.nav.pan",
    "v3d.nav.pan_tip",
    "v3d.nav.fit",
    "v3d.nav.fit_tip",
    "v3d.nav.card_new",
    "v3d.nav.card_changed",
    "v3d.nav.card_changed_body",
    "v3d.nav.card_ok",
    "v3d.nav.card_game",
    "v3d.nav.card_classic",
    "v3d.nav.card_back",
    "v3d.cluster.off_empty",
    "v3d.style",
    "v3d.style.shaded",
    "v3d.style.consistent",
    "v3d.style.hidden_line",
    "v3d.style.wireframe",
    "v3d.style.xray",
    "v3d.style.shaded_plain",
    "v3d.style.realistic",
    "v3d.style.tip.wireframe",
    "v3d.style.tip.hidden_line",
    "v3d.style.tip.shaded_plain",
    "v3d.style.tip.shaded",
    "v3d.style.tip.realistic",
    "v3d.style.tip.consistent",
    "v3d.style.tip.xray",
    "v3d.gfx.unavailable",
    "v3d.vg.title",
    "v3d.vg.visible",
    "v3d.vg.transparency",
    "v3d.vg.reset",
    "v3d.vg.ports",
    "v3d.vg.ports.tip",
    "v3d.cat.wall",
    "v3d.cat.door",
    "v3d.cat.window",
    "v3d.cat.curtain",
    "v3d.cat.floor",
    "selcat.roof",
    "selcat.stair",
    "flt.cat.structure",
    "v3d.cat.mep",
    "v3d.cat.other",
    "v3d.temp.hide",
    "v3d.temp.isolate",
    "v3d.msg.no_sel",
    "v3d.msg.saved",
    "v3d.msg.deleted",
    "v3d.msg.restored",
    "v3d.msg.empty",
    "v3d.view_name",
    "v3d.perf.title",
    "v3d.perf.frame",
    "v3d.perf.cpu",
    "v3d.perf.draws",
    "v3d.perf.tris",
    "v3d.perf.chunks",
    "v3d.perf.culled",
    "v3d.perf.occluded",
    "v3d.perf.small",
    "v3d.perf.boxes",
    "v3d.perf.dropped",
    "v3d.perf.gpu",
    "v3d.perf.upload",
    "v3d.perf.queue",
    "v3d.perf.evicted",
    "v3d.perf.state",
    "v3d.perf.moving",
    "v3d.perf.refining",
    "v3d.perf.partial",
    "v3d.perf.still",
    "v3d.render.title",
    "v3d.render.sky",
    "v3d.render.sky.studio",
    "v3d.render.sky.morning",
    "v3d.render.sky.noon",
    "v3d.render.sky.evening",
    "v3d.render.sky.overcast",
    "v3d.render.bloom",
    "v3d.render.quality",
    "v3d.render.fast",
    "v3d.render.high",
];

/// UI strings in the current language; without a catalog the keys themselves (visible in checks).
#[derive(Clone, Debug, Default)]
pub struct Labels(HashMap<&'static str, String>);

impl Labels {
    pub fn load(cat: &ddc_ui::Catalog) -> Self {
        Self(LABEL_KEYS.iter().map(|k| (*k, cat.t(k))).collect())
    }
    pub fn get<'a>(&'a self, k: &'a str) -> &'a str {
        self.0.get(k).map_or(k, |s| s.as_str())
    }
}

pub struct Nav {
    /// Frame counters and the background picking index.
    pub perf: perf_overlay::PerfUi,
    pub style: VisualStyle,
    /// The picture no longer matches the model (`true`: a build can be asked for).
    pub stale: Option<bool>,
    /// The button of that line was pressed.
    pub rebuild: bool,
    /// Where that button was drawn.
    pub stale_button: Option<egui::Rect>,
    /// Section-cut fill by the section box.
    pub caps: bool,
    /// View category rules (saved in the 3D view).
    pub rules: BTreeMap<String, CatRule>,
    /// Categories hidden by view graphics overrides (VV).
    pub gfx_hidden: Vec<String>,
    pub temp: Option<TempCats>,
    /// What a focus gives back on leaving; `None` outside one.
    pub focus: Option<focus::Before>,
    pub focus_info: focus::Info,
    /// Click on the empty-state card, run in `sync`.
    pub empty_act: Option<empty::Act>,
    /// A model job or the 3D build runs: `Some(percent)`, `Some(None)` when no amount is known.
    pub loading: Option<Option<u8>>,
    pub walk: Option<Walk>,
    /// A command of this view pressed from another one.
    pub(crate) late: crate::shell::late_3d::Late,
    /// The orthographic camera a walk was entered from, given back when it is left.
    before_walk: Option<OrbitCamera>,
    /// Orbit drags turn around the model centre, not the point under the cursor. `None`: as the
    /// mouse scheme has it (`orbits_centre`).
    pub center_orbit: Option<bool>,
    /// The camera turns around the model centre by itself (presentations).
    pub auto_orbit: bool,
    /// Centre of the visible model, set by the viewport each frame.
    pub centre: Option<Vec3>,
    pub anim: Option<Transition>,
    /// Home view (pose, ortho); `None` — the default angle and "zoom to fit".
    pub home: Option<(Pose, bool)>,
    /// Views left behind (pose, ortho).
    past: crate::view_back::Trail<(Pose, bool)>,
    /// The pose a parallel view began with: while it holds, its eye is that of the perspective.
    pub flat: Option<Pose>,
    /// Pivot of the current orbit (selection or the point under the cursor at press time).
    pub pivot: Option<Vec3>,
    /// The feet of the walker.
    pub gait: Gait,
    /// Box of what the 3D editor has selected, set before each frame: `Viewport::e3` is away then.
    pub picked: Option<Aabb>,
    /// Only rooms are selected: where the lowest ceiling over them begins.
    pub room_top: Option<f32>,
    /// Point of the model held by the current pan or zoom drag.
    pub held: Option<Vec3>,
    /// Hit point under the cursor before the current drag.
    pub press_hit: Option<Vec3>,
    /// The view cube is being dragged: the pivot stays.
    pub cube_turns: bool,
    /// Level 3D view: (level, cut height above it).
    pub level_view: Option<(i64, f64)>,
    pub labels: Labels,
    labels_lang: Option<ddc_ui::Lang>,
    pub units: crate::units::Units,
    /// True north of the site (degrees from +Y, counter-clockwise) for the cube's compass.
    pub north_deg: f64,
    north_rev: u64,
    pub vg_open: bool,
    /// Connectors of the selected equipment are drawn (Graphics window).
    pub ports: bool,
    /// The Systems tab is open: the connectors of all equipment.
    pub ports_all: bool,
    pub save_name: String,
    /// The saved view whose name is being typed over in the list.
    pub renaming: Option<(i64, String)>,
    /// Saved 3D views of the model (id, name) and the revision the list was read at.
    pub saved: Vec<(i64, String)>,
    saved_rev: u64,
    /// Currently open saved view (for "Update").
    pub current: Option<i64>,
    pub pending: Vec<Action>,
    /// Mouse button is down (a box handle is being dragged — fills are recomputed on release).
    pub pointer_down: bool,
    /// Aspect ratio of the last frame — for "show" commands issued outside a frame.
    pub aspect: f32,
    /// Elevation of the current level the scene was built at (scene z is measured from it).
    pub elevation: Option<f64>,
    /// Elements hidden by the open saved view (3D only; the plan is untouched).
    pub view_hidden: HashSet<Sel>,
    /// Change counter of `view_hidden` (the view scene is rebuilt when it changes).
    pub hidden_rev: u64,
    /// Hit point under the cursor in the previous frame (none if nothing was hit).
    pub hover_hit: Option<Vec3>,
    pub(crate) deco: scene::Deco,
    /// Navigation hint is hidden after the first action in the view.
    pub hint_used: bool,
    /// The hint has no spot clear of the selection: the status line says it.
    pub hint_waits: bool,
    /// The strip with a hint at the bottom of the view, as drawn last: the box arrows keep off it.
    pub strip: Option<egui::Rect>,
    /// A sticky navigation button: the left drag orbits or pans (touchpads, mice without a middle button).
    pub hand: Option<crate::nav_scheme::Hand>,
    /// Zoom keys and buttons of the window.
    pub zoom: crate::nav_keys::State,
    /// Notches asked for by the zoom buttons of this view.
    pub zoom_btn: f32,
    /// A zoom button is held: its release is no press.
    pub zoom_btn_held: bool,
    /// Arrow keys turn or move this view.
    pub arrows: bool,
    /// The lens to go back to when the game scheme is left.
    pub lens_saved: Option<f32>,
    /// Walls between the camera and the looked-at storey that the game scheme hides on screen only;
    /// never saved in a view, never in the model.
    pub auto_hidden: HashSet<Sel>,
    /// Hidden by the open view or by the game scheme: what the scene is built without.
    pub hidden_all: HashSet<Sel>,
}

impl Default for Nav {
    fn default() -> Self {
        Self {
            before_walk: None,
            hint_used: false,
            hint_waits: false,
            strip: None,
            hand: None,
            zoom: Default::default(),
            zoom_btn: 0.0,
            zoom_btn_held: false,
            arrows: false,
            lens_saved: None,
            auto_hidden: HashSet::new(),
            hidden_all: HashSet::new(),
            perf: Default::default(),
            style: VisualStyle::ShadedEdges,
            stale: None,
            rebuild: false,
            stale_button: None,
            caps: true,
            rules: BTreeMap::new(),
            gfx_hidden: vec![],
            temp: None,
            focus: None,
            focus_info: Default::default(),
            empty_act: None,
            loading: None,
            walk: None,
            gait: Gait::default(),
            late: Default::default(),
            center_orbit: None,
            picked: None,
            room_top: None,
            held: None,
            press_hit: None,
            cube_turns: false,
            auto_orbit: false,
            centre: None,
            anim: None,
            home: None,
            past: Default::default(),
            pivot: None,
            level_view: None,
            labels: Labels::default(),
            labels_lang: None,
            flat: None,
            units: Default::default(),
            north_deg: 0.0,
            north_rev: u64::MAX,
            vg_open: false,
            ports: true,
            ports_all: false,
            save_name: String::new(),
            renaming: None,
            saved: vec![],
            saved_rev: u64::MAX,
            current: None,
            pending: vec![],
            pointer_down: false,
            aspect: 1.5,
            elevation: None,
            view_hidden: HashSet::new(),
            hidden_rev: 0,
            hover_hit: None,
            deco: Default::default(),
        }
    }
}

/// Turns the camera by `dyaw` radians around the vertical axis through `c`.
pub(crate) fn turn_z(cam: &mut OrbitCamera, c: Vec3, dyaw: f32) {
    cam.yaw += dyaw;
    cam.target = c + ddc_render::glam::Quat::from_rotation_z(dyaw) * (cam.target - c);
}

impl Nav {
    /// The next frame reads the view's settings from the model again.
    pub(crate) fn reread_view(&mut self) {
        self.north_rev = u64::MAX;
    }

    /// Words, units and the compass of the main 3D view, for one drawn beside it.
    pub(crate) fn share_words(&mut self, main: &Nav) {
        if self.labels_lang != main.labels_lang {
            self.labels = main.labels.clone();
            self.labels_lang = main.labels_lang;
        }
        (self.units, self.north_deg) = (main.units, main.north_deg);
    }

    pub fn t<'a>(&'a self, k: &'a str) -> &'a str {
        self.labels.get(k)
    }

    /// Effect quality taking the style into account: shadows and shading apply only to the shaded style.
    pub fn quality(&self, q: Quality) -> Quality {
        if !focus::is_on(self) && self.style.effects() {
            q
        } else {
            Quality::Off
        }
    }

    /// The style on screen: a focus has its own, the chosen one comes back after it.
    pub fn drawn_style(&self) -> VisualStyle {
        if focus::is_on(self) {
            VisualStyle::ShadedEdges
        } else {
            self.style
        }
    }

    /// The view's own rule for a category, whatever temporary mode is on.
    fn rule_visible(&self, cat: &str) -> bool {
        self.rules.get(cat).is_none_or(|r| r.visible) && !self.gfx_hidden.iter().any(|c| c == cat)
    }

    /// Whether a category is visible (view rule and temporary mode).
    pub fn cat_visible(&self, cat: &str) -> bool {
        let focused = matches!(&self.temp, Some(TempCats::Focus(k)) if k.contains(cat));
        focused || self.rule_visible(cat) && match &self.temp {
            None | Some(TempCats::Focus(_)) => true,
            Some(TempCats::Hide(h)) => !h.contains(cat),
            Some(TempCats::Isolate(k)) => k.contains(cat),
        }
    }

    /// Categories switched off in this view's graphics window, in the order of the list.
    pub(crate) fn rule_hidden(&self) -> Vec<&'static str> {
        CATS.iter().copied().filter(|c| self.rules.get(*c).is_some_and(|r| !r.visible)).collect()
    }

    /// They are on again; their transparency stays.
    pub(crate) fn show_rule_cats(&mut self) {
        self.rules.retain(|_, r| {
            r.visible = true;
            r.transparency > 0
        });
    }

    pub fn cat_transparency(&self, cat: &str) -> u8 {
        self.rules.get(cat).map_or(0, |r| r.transparency)
    }

    /// Category coverage by index (`scene::cat_index`) for the frame uniform: view rule and
    /// temporary mode without rebuilding the scene.
    pub fn coverage_table(&self) -> [f32; 16] {
        if let Some(TempCats::Focus(keep)) = &self.temp {
            return focus::coverage(self, keep);
        }
        let mut t = [1.0; 16];
        for (n, c) in CAT_NO.iter().zip(CATS) {
            t[usize::from(*n)] = ddc_render::style::coverage(self.cat_visible(c), self.cat_transparency(c));
        }
        // both are "other" to the rules
        let other = t[scene::cat_index("other") as usize];
        t[focus::CAT_EQUIPMENT as usize] = other;
        t[focus::CAT_SMALL as usize] = other;
        t
    }

    pub(crate) fn forget_element_state(&mut self) {
        self.set_view_hidden(HashSet::new());
        (self.current, self.temp, self.focus, self.level_view) = (None, None, None, None);
        // a place in the closed project
        (self.home, self.walk) = (None, None);
        self.past = Default::default();
        self.rules.clear();
        self.pending.clear();
    }

    /// Hidden elements of the open view (empty — the view hides nothing).
    pub fn set_view_hidden(&mut self, h: HashSet<Sel>) {
        if h != self.view_hidden {
            self.view_hidden = h;
            self.rebuild_hidden();
        }
    }

    /// Walls the game scheme takes off the screen for the current camera.
    pub fn set_auto_hidden(&mut self, h: HashSet<Sel>) {
        if h != self.auto_hidden {
            self.auto_hidden = h;
            self.rebuild_hidden();
        }
    }

    fn rebuild_hidden(&mut self) {
        self.hidden_all = self.view_hidden.union(&self.auto_hidden).copied().collect();
        self.hidden_rev += 1;
    }

    /// Esc is needed by navigation (leaving walk mode): 3D tools do not take it.
    pub fn wants_escape(&self) -> bool {
        self.walk.is_some()
    }

    /// Frame start: transition step (user input interrupts it), pivot reset.
    pub fn begin(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        cam: &mut OrbitCamera,
        aspect: f32,
    ) {
        self.aspect = aspect;
        self.pointer_down = ui.input(|i| i.pointer.any_down());
        if !resp.dragged() {
            self.held = None;
            if !self.cube_turns {
                self.pivot = None;
            }
        }
        let scroll = resp.hovered() && ui.input(crate::nav_cursor::wheel_moved);
        if resp.dragged() || scroll {
            self.anim = None;
        }
        if self.auto_orbit && self.walk.is_none() && self.anim.is_none() && !resp.dragged() {
            let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
            self.spin(cam, AUTO_ORBIT_DEG_S.to_radians() * dt);
            ui.ctx().request_repaint();
        }
        if let Some(a) = &mut self.anim {
            let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
            let (p, done) = a.step(dt);
            cam.set_pose(&p);
            if done {
                self.anim = None;
            } else {
                ui.ctx().request_repaint();
            }
        }
    }

    /// Orbit drags turn around the model centre when nothing is selected: the default scheme does
    /// unless switched off, the others only when switched on.
    pub fn orbits_centre(&self) -> bool {
        self.center_orbit.unwrap_or_else(crate::nav_scheme::is_pro)
    }

    pub fn toggle_orbit_centre(&mut self) {
        self.center_orbit = Some(!self.orbits_centre());
    }

    /// Turns the camera by `dyaw` radians around the vertical axis through the model centre.
    pub fn spin(&self, cam: &mut OrbitCamera, dyaw: f32) {
        turn_z(cam, self.centre.unwrap_or(cam.target), dyaw);
    }

    /// Smooth transition to a pose.
    pub fn go(&mut self, cam: &OrbitCamera, to: Pose) {
        self.anim = Some(Transition::new(cam.pose(), to, TRANSITION_S));
    }

    /// What to fit entirely: the visible part of the model (what the cut keeps).
    pub fn extents(bounds: Option<Aabb>, cut: impl Into<ddc_render::Clip>) -> Option<Aabb> {
        let cut: ddc_render::Clip = cut.into();
        if cut.turn != 0.0 || cut.plane.is_some() {
            return match bounds {
                Some(b) => cut.kept_bounds(&b).or(Some(b)),
                None => cut.bx,
            };
        }
        match (bounds, cut.bx) {
            (Some(b), Some(s)) => nav::intersect(&b, &s).or(Some(s)),
            (b, s) => b.or(s),
        }
    }

    /// What F frames: the selection when there is one, else the whole model.
    pub fn frame_target(
        sel: Option<Aabb>,
        focus: Option<Aabb>,
        bounds: Option<Aabb>,
        cut: impl Into<ddc_render::Clip>,
    ) -> Option<Aabb> {
        sel.or_else(|| Self::extents(focus.or(bounds), cut))
    }

    /// Smooth "zoom to fit" keeping the same view angle; false — nothing to show.
    pub fn fit_animated(&mut self, cam: &mut OrbitCamera, b: Option<Aabb>, aspect: f32) -> bool {
        let Some(b) = b else {
            return false;
        };
        cam.scene_radius = cam.scene_radius.max((b.max - b.min).length() * 0.5);
        let to = cam.fit_pose(&b, aspect, cam.yaw, cam.pitch);
        self.go(cam, to);
        true
    }

    /// Smoothly centre the view on `at` in the part of `pane` the card leaves free; the distance stays.
    pub fn centre_animated_in(&mut self, cam: &mut OrbitCamera, at: ddc_render::glam::Vec3, pane: egui::Rect) {
        let d = crate::ai::ui::card::free_part(pane).center() - pane.center();
        let mut to = cam.clone();
        to.target = at;
        to.pan(d.x, d.y, pane.height());
        self.go(cam, to.pose());
    }

    /// `fit_animated` into the part of `pane` the assistant card leaves free.
    pub fn fit_animated_in(&mut self, cam: &mut OrbitCamera, b: Option<Aabb>, aspect: f32, pane: egui::Rect) -> bool {
        let Some(b) = b else {
            return false;
        };
        cam.scene_radius = cam.scene_radius.max((b.max - b.min).length() * 0.5);
        let mut to = cam.clone();
        crate::ai::ui::card::fit_camera(&mut to, &b, aspect, Some(pane));
        self.go(cam, to.pose());
        true
    }

    /// Smooth zoom that frames `pts` tightly, keeping the view angle.
    pub fn fit_tight_animated(&mut self, cam: &mut OrbitCamera, pts: &[Vec3], aspect: f32) {
        let to = cam.fit_pose_tight(pts, aspect, cam.yaw, cam.pitch);
        cam.scene_radius = cam.scene_radius.max(to.distance * 0.1);
        self.go(cam, to);
    }

    /// View from direction `dir` (target to eye) with "zoom to fit" on `b`.
    pub fn view_from(&mut self, cam: &mut OrbitCamera, dir: Vec3, b: Option<Aabb>, aspect: f32) {
        let (yaw, pitch) = nav::orient(dir, cam.yaw);
        let to = match b {
            Some(b) => {
                cam.scene_radius = cam.scene_radius.max((b.max - b.min).length() * 0.5);
                cam.fit_pose(&b, aspect, yaw, pitch)
            }
            None => Pose {
                yaw,
                pitch,
                ..cam.pose()
            },
        };
        self.go(cam, to);
    }

    /// Each frame, before the camera moves: a view that stood for a while and is left now is one
    /// to come back to. True: the command "Previous view" goes on or off.
    pub(crate) fn remember(&mut self, cam: &OrbitCamera, now: f64) -> bool {
        let moving = self.anim.is_some() || self.auto_orbit || self.walk.is_some();
        self.past.note((cam.pose(), cam.ortho), moving, now)
    }

    pub(crate) fn has_past(&self) -> bool {
        self.past.any()
    }

    /// When a view was left last, if there is one to go back to.
    pub(crate) fn left_at(&self) -> Option<f64> {
        self.past.left()
    }

    /// Back to the view before this one.
    pub(crate) fn back(&mut self, cam: &mut OrbitCamera) {
        if let Some(to) = self.past.back((cam.pose(), cam.ortho)) {
            self.end_walk(cam);
            cam.ortho = to.1;
            self.go(cam, to.0);
        }
    }

    /// The places kept here stay where they are in the model when the scene is measured from a
    /// level `dz` higher.
    pub(crate) fn lower_places(&mut self, dz: f32) {
        for (p, _) in self.home.iter_mut().chain(self.past.iter_mut()) {
            p.target.z -= dz;
        }
        if let Some(a) = &mut self.anim {
            a.lower(dz);
        }
    }

    /// Home view: the saved or default angle with "zoom to fit".
    pub fn go_home(&mut self, cam: &mut OrbitCamera, b: Option<Aabb>, aspect: f32) {
        self.end_walk(cam);
        match self.home {
            Some((p, ortho)) => {
                cam.ortho = ortho;
                self.go(cam, p);
            }
            None => {
                let d = OrbitCamera::default();
                let to = match b {
                    Some(b) => cam.fit_pose(&b, aspect, d.yaw, d.pitch),
                    None => Pose {
                        yaw: d.yaw,
                        pitch: d.pitch,
                        ..cam.pose()
                    },
                };
                self.go(cam, to);
            }
        }
    }

    /// Left-button drag: orbit around the pivot (selection centre or the hit under the cursor at
    /// press time; off the model or too far — the camera target); in walk mode — look around.
    pub fn orbit_drag(
        &mut self,
        cam: &mut OrbitCamera,
        d: egui::Vec2,
        hit: Option<Vec3>,
        selection: Option<Aabb>,
    ) {
        self.anim = None;
        if self.walk.is_some() {
            cam.look(d.x, d.y);
            return;
        }
        if self.pivot.is_none() {
            let near = |p: &Vec3| (*p - cam.eye()).length() <= PIVOT_MAX * cam.distance.max(1.0);
            self.pivot = selection
                .map(|b| (b.min + b.max) * 0.5)
                .or(hit.filter(near))
                .or(Some(cam.target));
        }
        match self.pivot {
            Some(p) => cam.orbit_about(p, d.x, d.y),
            None => cam.orbit(d.x, d.y),
        }
    }

    pub fn toggle_walk(&mut self, cam: &mut OrbitCamera) {
        self.anim = None;
        self.walk = match self.walk {
            Some(_) => {
                self.leave_walk(cam);
                None
            }
            None => {
                self.before_walk = cam.ortho.then(|| cam.clone());
                cam.ortho = false;
                cam.to_first_person(1.0);
                // scene z is measured from the current level
                cam.stand(0.0);
                self.gait = Gait { tall: Some(cam.eye().z), rise: 0.0 };
                Some(Walk {
                    fly: false,
                    mult: 1.0,
                })
            }
        };
    }

    /// Ends a walk, if there is one; `true`: the parallel view it began from is back.
    pub(crate) fn end_walk(&mut self, cam: &mut OrbitCamera) -> bool {
        let flat = self.walk.take().is_some() && self.before_walk.is_some();
        if flat {
            self.leave_walk(cam);
        }
        flat
    }

    fn leave_walk(&mut self, cam: &mut OrbitCamera) {
        if let Some(c) = self.before_walk.take() {
            *cam = c;
        }
    }

    /// Walk mode: WASD/arrows — move, E/Q — up/down, Shift — ×4, [ ] — speed,
    /// G — walk/fly, Esc — exit. While walking, the viewport holds keyboard focus
    /// (letter command shortcuts do not fire).
    pub fn walk_input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        cam: &mut OrbitCamera,
        bounds: Option<&Aabb>,
        under: Under,
    ) {
        let Some(mut w) = self.walk else {
            return;
        };
        use egui::Key;
        // the keyboard belongs to an input field (view name, box numbers): do not take focus and do not move
        if crate::shell::pane_focus::focused(ui.ctx()).is_some_and(|f| f != resp.id) {
            return;
        }
        resp.request_focus();
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
        let held = crate::nav_keys::placed_down(ui.ctx());
        let (keys, dt, esc, toggle, faster, slower, shift) = ui.input(|i| {
            let k = |a: Key, b: Key| f32::from(u8::from(held.contains(&a) || i.key_down(b)));
            (
                Move {
                    fwd: k(Key::W, Key::ArrowUp) - k(Key::S, Key::ArrowDown),
                    right: k(Key::D, Key::ArrowRight) - k(Key::A, Key::ArrowLeft),
                    up: k(Key::E, Key::PageUp) - k(Key::Q, Key::PageDown),
                },
                i.stable_dt.clamp(0.0, 0.1),
                i.key_pressed(Key::Escape),
                crate::nav_keys::placed_pressed(i, Key::G),
                crate::nav_keys::placed_pressed(i, Key::CloseBracket),
                crate::nav_keys::placed_pressed(i, Key::OpenBracket),
                i.modifiers.shift,
            )
        });
        if esc && crate::ui_kit::canvas_owns_keys(ui.ctx()) {
            // the same Esc must not also drop temp hide/isolate in the overlay this frame
            ui.ctx()
                .input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
            self.walk = None;
            self.leave_walk(cam);
            resp.surrender_focus();
            return;
        }
        if toggle {
            w.fly = !w.fly;
            self.gait = Gait::default();
        }
        if faster {
            w.mult = (w.mult * 1.25).min(20.0);
        }
        if slower {
            w.mult = (w.mult / 1.25).max(0.05);
        }
        cam.ortho = false;
        cam.to_first_person(1.0);
        if keys != Move::default() {
            let mult = w.mult * if shift { 4.0 } else { 1.0 };
            let speed = nav::clamped_speed(nav::walk_speed(bounds, w.fly), mult);
            if w.fly {
                cam.walk(keys, speed, dt, true);
            } else {
                self.stride(cam, keys, speed * dt, under);
            }
            ui.ctx().request_repaint();
        }
        if self.climb(cam, dt) {
            ui.ctx().request_repaint();
        }
        self.walk = Some(w);
    }

    /// A walker goes `m` times `way` metres: up and down stairs, steps and ramps with the floor.
    /// Over a shaft or beside the building, where no floor is near, the height stays.
    fn stride(&mut self, cam: &mut OrbitCamera, m: Move, way: f32, under: Under) {
        /// The floor is looked for after so many metres, no more than `MOST` times.
        const PACE: f32 = 0.2;
        const MOST: f32 = 32.0;
        /// What a foot steps up to, and what it steps down.
        const UP: f32 = 0.3;
        const DOWN: f32 = 1.2;
        /// Eye heights of somebody who stands on a floor.
        const TALL: std::ops::RangeInclusive<f32> = 0.3..=4.0;
        let floor = Move { up: 0.0, ..m };
        if floor != Move::default() {
            let e = cam.eye();
            let tall = self.gait.tall.unwrap_or_else(|| {
                under(e).map(|f| e.z - f).filter(|t| TALL.contains(t)).unwrap_or(nav::EYE_HEIGHT)
            });
            self.gait.tall = Some(tall);
            let n = (m.fwd.hypot(m.right) * way / PACE).ceil().clamp(1.0, MOST);
            for _ in 0..n as usize {
                cam.walk(floor, way / n, 1.0, false);
                let e = cam.eye();
                let feet = e.z + self.gait.rise - tall;
                if let Some(f) = under(Vec3::new(e.x, e.y, feet + UP)).filter(|f| feet - f <= DOWN) {
                    self.gait.rise += f - feet;
                }
            }
        }
        if m.up != 0.0 {
            let dz = m.up * way;
            cam.target.z += dz;
            self.gait.tall = self.gait.tall.map(|t| t + dz).filter(|t| TALL.contains(t));
        }
    }

    /// The eye follows the feet smoothly; `true`: there was something to climb or descend.
    fn climb(&mut self, cam: &mut OrbitCamera, dt: f32) -> bool {
        let rise = self.gait.rise;
        if rise == 0.0 {
            return false;
        }
        let dz = if rise.abs() < 2e-3 { rise } else { rise * (1.0 - (-10.0 * dt).exp()) };
        cam.target.z += dz;
        self.gait.rise = rise - dz;
        true
    }

    /// The wheel and two fingers of a walker are steps on the floor; `false`: nobody walks here.
    pub fn walk_wheel(&mut self, cam: &mut OrbitCamera, n: &crate::nav_cursor::WheelNav, under: Under) -> bool {
        /// Metres per notch, and per point of a two-finger scroll.
        const STEP: (f32, f32) = (0.6, 0.01);
        let Some(w) = self.walk.filter(|w| !w.fly) else {
            return false;
        };
        let notches = n.zoom.ln() / crate::nav_scheme::pro::WHEEL_STEP.ln();
        let m = Move {
            fwd: notches * STEP.0 + n.pan.y * STEP.1,
            right: -n.pan.x * STEP.1,
            up: 0.0,
        };
        if m != Move::default() {
            self.stride(cam, m, w.mult, under);
        }
        true
    }

    /// A double click of a walker along `ray`: to the floor hit there, or where nothing is hit to
    /// the ground at the walker's feet. A wall or a ceiling is no place to stand.
    pub fn walk_to(&mut self, cam: &OrbitCamera, ray: &ddc_render::Ray, hit: Option<(Vec3, Vec3)>) {
        const FAR: f32 = 200.0;
        let feet = cam.eye().z - nav::EYE_HEIGHT;
        let to = match hit {
            Some((p, normal)) => (normal.z > 0.7).then_some(p),
            None => (ray.dir.z < -1e-3).then(|| ray.at((feet - ray.origin.z) / ray.dir.z)),
        };
        let Some(p) = to.filter(|p| p.distance(cam.eye()) < FAR) else {
            return;
        };
        let mut c = cam.clone();
        c.stand_on(p);
        self.gait = Gait { tall: Some(nav::EYE_HEIGHT), rise: 0.0 };
        self.go(cam, c.pose());
    }

    /// A double click of a walker on a door at `at`, its threshold at `floor`: to the other side,
    /// square to the wall, whose direction in the plan is `along` (none: straight on).
    pub fn walk_through(&mut self, cam: &OrbitCamera, at: Vec3, floor: f32, along: Option<Vec3>) {
        /// How far behind the door the walker stops, m.
        const PAST: f32 = 1.0;
        let ahead = Vec3::new(at.x - cam.eye().x, at.y - cam.eye().y, 0.0);
        let square = along.map(|u| Vec3::new(-u.y, u.x, 0.0)).and_then(Vec3::try_normalize);
        let Some(n) = square.map(|n| if n.dot(ahead) < 0.0 { -n } else { n }).or(ahead.try_normalize()) else {
            return;
        };
        let mut c = cam.clone();
        c.stand_on(Vec3::new(at.x, at.y, floor) + n * PAST);
        self.gait = Gait { tall: Some(nav::EYE_HEIGHT), rise: 0.0 };
        self.go(cam, c.pose());
    }

    /// Walk speed for the hint, m/s (walking — human pace, flying — scaled to the model).
    pub fn walk_speed(&self, bounds: Option<&Aabb>) -> f32 {
        let (fly, mult) = self.walk.map_or((false, 1.0), |w| (w.fly, w.mult));
        nav::clamped_speed(nav::walk_speed(bounds, fly), mult)
    }
}

/// Category of a pick element (as in the 3D rules).
pub fn sel_category(ed: &crate::editor::Editor, s: Sel) -> &'static str {
    match s {
        Sel::Wall(_) => "wall",
        Sel::Opening(id) => match ed.opening(id).map(|o| o.kind) {
            Some(crate::opening_tool::Kind::Door) => "door",
            Some(crate::opening_tool::Kind::Void) => "other",
            _ => "window",
        },
        Sel::Curtain(_) | Sel::Panel(..) => "curtain",
        Sel::Slab(_) => "floor",
        Sel::Mep(_) => "mep",
        Sel::Body(..) | Sel::Ext(..) => crate::edit3d::pick::Target::from_sel(s)
            .and_then(|t| crate::edit3d::scene3d::rule_cat(t, 0))
            .unwrap_or("other"),
        #[allow(unreachable_patterns)]
        _ => "other",
    }
}

/// Game scheme: the walls of the active storey that stand between the camera and the point it
/// looks at are taken off the screen (the far ones stay). Screen only: not in the model,
/// in print or in a saved view. A selected wall stays, and nothing is cut while a click on another
/// storey still waits for its element.
fn game_cut(a: &mut EditorApp) {
    let on = crate::nav_scheme::current() == crate::nav_scheme::Scheme::Game
        && a.view.nav.walk.is_none()
        && !a.view.camera.ortho
        && !a.view.e3.awaits_click(a.ed.level);
    if !on {
        a.view.nav.set_auto_hidden(HashSet::new());
        return;
    }
    let cam = &a.view.camera;
    let (eye, at) = (cam.eye(), cam.target);
    let half = f64::from(cam.distance * (cam.fov_y * 0.5).tan() * a.view.nav.aspect.max(1.0)) * 0.9;
    let segs: Vec<crate::nav_scheme::Seg> = a
        .ed
        .walls
        .iter()
        .map(|w| crate::nav_scheme::Seg { id: w.id, a: [w.a.x, w.a.y], b: [w.b.x, w.b.y] })
        .collect();
    let mut ids = crate::nav_scheme::near_walls(
        [f64::from(eye.x), f64::from(eye.y)],
        [f64::from(at.x), f64::from(at.y)],
        half,
        cam.pitch,
        &segs,
    );
    // a selected wall, or the wall of a selected door or window, is never invisible
    let wall_of: std::collections::HashMap<i64, i64> = a.ed.openings.iter().map(|o| (o.id, o.wall)).collect();
    let kept: HashSet<i64> = a
        .ed
        .selection
        .iter()
        .filter_map(|s| match a.ed.whole(*s) {
            Sel::Wall(id) => Some(id),
            Sel::Opening(id) => wall_of.get(&id).copied(),
            _ => None,
        })
        .collect();
    ids.retain(|id| !kept.contains(id));
    let mut hide: HashSet<Sel> = ids.iter().map(|id| Sel::Wall(*id)).collect();
    hide.extend(a.ed.openings.iter().filter(|o| ids.contains(&o.wall)).map(|o| Sel::Opening(o.id)));
    a.view.nav.set_auto_hidden(hide);
}

/// Frame: strings, units, deferred view actions, level shift, scene decoration.
/// Called from `prepare_3d` after the base scene is built.
pub fn sync(app: &mut EditorApp, rs: Option<&RenderState>, t: &crate::ui_kit::Tokens) {
    let lang = app.sh.cat.lang;
    if app.view.nav.labels_lang != Some(lang) {
        app.view.nav.labels = Labels::load(&app.sh.cat);
        app.view.nav.labels_lang = Some(lang);
    }
    app.view.nav.units = app.ed.tool.units;
    app.view.nav.ports_all = app.sh.ribbon.tab == "systems";
    app.view.nav.loading = match app.big.view() {
        Some(j) => {
            let pct = (j.fraction * 100.0).round().clamp(0.0, 99.0) as u8;
            Some((!j.indeterminate).then_some(pct))
        }
        None => match app.ed.big.storeys.view() {
            Some(j) => Some(Some((j.fraction * 100.0).round().clamp(0.0, 99.0) as u8)),
            None => app.view.nav.deco.busy().then_some(None),
        },
    };
    if app.view.nav.north_rev != app.ed.revision {
        let settings = app.ed.model.view_gfx(ddc_model::ViewKey::ThreeD).map(|s| s.effective.render).unwrap_or_default();
        if settings.focal_mm != app.view.settings.focal_mm {
            crate::render_look::lens_changed(&mut app.view.camera, app.view.settings.focal_mm, &settings);
        }
        app.view.settings = settings;
        app.view.nav.north_deg = app.ed.model.site().map_or(0.0, |s| s.north_deg);
        app.view.nav.north_rev = app.ed.revision;
    }
    if let Some(words) = app.view.render_words.as_deref() {
        let own = app.ed.model.view_gfx(ddc_model::ViewKey::ThreeD).map(|s| s.effective.render).unwrap_or_default();
        if let Ok(r) = crate::render_look::parse_words(&own, words) {
            // every frame: a camera set for the shot would take the lens away
            crate::render_look::set_lens(&mut app.view.camera, &r);
            app.view.settings = r;
        }
    }
    // scene z is measured from the current level: on a level change the camera and box stay
    // in place in model coordinates
    let e = app.ed.scene_elevation();
    app.view.rebase(e);
    focus::refresh(app);
    game_cut(app);
    crate::pointcloud::set_scene_z0(e);
    crate::pointcloud::set_scene_xy([app.ed.plan_origin.x, app.ed.plan_origin.y]);
    for a in std::mem::take(&mut app.view.nav.pending) {
        saved::apply(app, a);
    }
    if let Some(k) = app.view.nav.empty_act.take() {
        empty::apply(app, k);
    }
    if app.view.nav.saved_rev != app.ed.revision {
        app.view.nav.saved = app
            .ed
            .model
            .view3ds()
            .map(|v| v.into_iter().map(|(id, s)| (id, s.name)).collect())
            .unwrap_or_default();
        app.view.nav.saved_rev = app.ed.revision;
        // the open view was deleted (including by undoing its save)
        let nav = &mut app.view.nav;
        if nav
            .current
            .is_some_and(|id| !nav.saved.iter().any(|v| v.0 == id))
        {
            nav.current = None;
            nav.set_view_hidden(HashSet::new());
        }
    }
    scene::decorate(app, rs, t);
}

fn msg(a: &mut EditorApp, key: &str) {
    a.ed.status = Some(a.sh.cat.t(key));
}

fn style(a: &mut EditorApp, s: VisualStyle) {
    focus::leave(&mut a.view);
    a.view.nav.style = s;
    a.show_3d();
}
fn h_perf_stats(a: &mut EditorApp) {
    // over another view the counters are not in sight: the press shows them
    let seen = (a.view3d || a.panes.shows_3d()) && crate::sheet_view::active().is_none() && crate::drafting_view::active().is_none();
    a.view.nav.perf.shown = !(seen && a.view.nav.perf.shown);
    a.show_3d();
}
fn h_style_cycle(a: &mut EditorApp) {
    let all = VisualStyle::ALL;
    let i = all.iter().position(|s| *s == a.view.nav.style).unwrap_or(0);
    style(a, all[(i + 1) % all.len()]);
}
fn h_shaded(a: &mut EditorApp) {
    style(a, VisualStyle::ShadedEdges);
}
fn h_consistent(a: &mut EditorApp) {
    style(a, VisualStyle::Consistent);
}
fn h_hidden(a: &mut EditorApp) {
    style(a, VisualStyle::HiddenLine);
}
fn h_wireframe(a: &mut EditorApp) {
    style(a, VisualStyle::Wireframe);
}
fn h_xray(a: &mut EditorApp) {
    style(a, VisualStyle::XRay);
}
fn h_projection(a: &mut EditorApp) {
    let on = !a.view.camera.ortho;
    overlay::set_ortho(&mut a.view, &a.scene, on);
    a.show_3d();
}
/// Pressed from another view, a mode already on here is shown, not switched off unseen.
fn shown_only(a: &mut EditorApp, on: bool) -> bool {
    let only = on && a.view.nav.late.away;
    if only {
        a.show_3d();
    }
    only
}
fn h_walk(a: &mut EditorApp) {
    if shown_only(a, a.view.nav.walk.is_some()) {
        return;
    }
    a.view.nav.toggle_walk(&mut a.view.camera);
    a.show_3d();
}
fn h_orbit_center(a: &mut EditorApp) {
    a.view.nav.toggle_orbit_centre();
    a.show_3d();
    let state = if a.view.nav.orbits_centre() { "sb.on" } else { "sb.off" };
    a.say_outcome("view.orbit_center", state);
}
fn h_orbit_auto(a: &mut EditorApp) {
    if shown_only(a, a.view.nav.auto_orbit) {
        return;
    }
    overlay::switch_auto_orbit(&mut a.view, &a.scene);
    a.show_3d();
}
fn h_home(a: &mut EditorApp) {
    let b = Nav::extents(a.scene.focus.or(a.scene.bounds), a.view.clip());
    let aspect = a.view.nav.aspect;
    a.view.nav.go_home(&mut a.view.camera, b, aspect);
    a.show_3d();
}
/// Box of the `ranges` of the scene and of the bodies picked with them: columns and solids have no
/// range there.
pub(crate) fn box_of(a: &EditorApp, ranges: &[(u32, u32)]) -> Option<Aabb> {
    let bodies = a.view.e3.sel_aabb().filter(|_| a.view.e3.has_selection_of(&a.ed));
    match (a.scene.bounds_of_set(ranges), bodies) {
        (Some(mut r), Some(b)) => {
            r.union(&b);
            Some(r)
        }
        (r, b) => r.or(b),
    }
}
/// As [`box_of`], for a section box: of rooms it ends under the ceiling.
pub(crate) fn cut_box(a: &EditorApp, ranges: &[(u32, u32)]) -> Option<Aabb> {
    let top = a.view.e3.room_top().filter(|_| ranges.is_empty());
    box_of(a, ranges).map(|b| boxdrag::look_in(b, top))
}
fn selection_box(a: &EditorApp) -> Option<Aabb> {
    box_of(a, &a.ed.highlight_all())
}
fn h_zoom_sel(a: &mut EditorApp) {
    let Some(b) = selection_box(a) else {
        return msg(a, "v3d.msg.no_sel");
    };
    let aspect = a.view.nav.aspect;
    a.view.nav.end_walk(&mut a.view.camera);
    // the picked bodies' own vertices when there are any: a diagonal body's box is much larger than it
    let mut pts = a.view.e3.sel_points(&a.scene);
    if pts.is_empty() {
        pts = (0..8)
            .map(|i| {
                Vec3::new(
                    if i & 1 == 0 { b.min.x } else { b.max.x },
                    if i & 2 == 0 { b.min.y } else { b.max.y },
                    if i & 4 == 0 { b.min.z } else { b.max.z },
                )
            })
            .collect();
    }
    a.view.nav.fit_tight_animated(&mut a.view.camera, &pts, aspect);
    a.show_3d();
}
fn h_box_fit(a: &mut EditorApp) {
    let Some(b) = cut_box(a, &a.ed.highlight_all()).or(a.scene.focus).or(a.scene.bounds) else {
        return msg(a, "v3d.msg.empty");
    };
    let pad = Vec3::splat(boxdrag::PAD);
    a.view.change_cut(|v| {
        v.turn = 0.0;
        v.section_box = Some(Aabb {
            min: b.min - pad,
            max: b.max + pad,
        });
        v.nav.level_view = None;
    });
    a.show_3d();
}
/// Temporary section plane through the selection (else the model) facing the camera; again: off.
fn h_section_plane(a: &mut EditorApp) {
    if shown_only(a, section_plane::active(&a.view).is_some()) {
        return;
    }
    let bounds = a.view.nav.deco.base_bounds.or(a.scene.bounds);
    let sel = selection_box(a);
    if a.view.change_cut(|v| section_plane::toggle(v, bounds, sel)) {
        a.show_3d();
    } else if bounds.or(sel).is_none() {
        msg(a, "v3d.msg.empty");
    }
}
/// The section plane cuts its other side.
fn h_section_flip(a: &mut EditorApp) {
    let bounds = a.view.nav.deco.base_bounds.or(a.scene.bounds);
    let flipped = a.view.change_cut(|v| match v.free {
        Some(p) => {
            v.free = Some(p.flipped());
            true
        }
        None => section_plane::flip(v, bounds),
    });
    if flipped {
        a.show_3d();
    } else {
        msg(a, "v3d.msg.no_plane");
    }
}
/// Section on a face: the next click in 3D lays the plane on the face under it. Again while
/// waiting: not after all; with such a plane on the view: it goes.
fn h_section_face(a: &mut EditorApp) {
    if shown_only(a, a.view.face_pick || a.view.free.is_some()) {
        return;
    }
    free_plane::press(&mut a.view);
    a.show_3d();
}
fn h_caps(a: &mut EditorApp) {
    a.show_3d();
    let cut = a.view.clip();
    if cut.bx.is_none() && cut.plane.is_none() {
        return msg(a, "v3d.msg.no_plane");
    }
    a.view.nav.caps = !a.view.nav.caps;
}
/// Box of a level's 3D view: the whole model in plan, in height from just below the level up to the cut.
pub fn level_box(bounds: Aabb, cut: f64) -> Aabb {
    let pad = Vec3::new(0.5, 0.5, 0.0);
    Aabb {
        min: Vec3::new(bounds.min.x, bounds.min.y, -(LEVEL_BELOW as f32)) - pad,
        max: Vec3::new(bounds.max.x, bounds.max.y, (cut as f32).max(0.05)) + pad,
    }
}
fn h_level(a: &mut EditorApp) {
    let Some(b) = a.view.nav.deco.base_bounds.or(a.scene.bounds) else {
        return msg(a, "v3d.msg.empty");
    };
    let cut = a.view.nav.level_view.map_or(LEVEL_CUT, |l| l.1);
    let bx = level_box(b, cut);
    let level = a.ed.level;
    a.view.change_cut(|v| {
        v.turn = 0.0;
        v.section_box = Some(bx);
        v.nav.level_view = Some((level, cut));
        v.nav.caps = true;
    });
    a.view.nav.end_walk(&mut a.view.camera);
    let aspect = a.view.nav.aspect;
    let d = OrbitCamera::default();
    let to = a.view.camera.fit_pose(&bx, aspect, d.yaw, 0.9);
    a.view.nav.go(&a.view.camera, to);
    a.show_3d();
}
/// "3D view N" for a view saved without a name: a number no saved view has.
fn next_view_name(saved: &[(i64, String)], word: &str) -> String {
    (saved.len() + 1..)
        .map(|n| format!("{word} {n}"))
        .find(|t| saved.iter().all(|(_, s)| s != t))
        .unwrap_or_default()
}
fn h_save(a: &mut EditorApp) {
    let name = next_view_name(&a.view.nav.saved, &a.sh.cat.t("v3d.view_name"));
    a.view.nav.pending.push(Action::Save(name));
    a.show_3d();
}
fn h_vg(a: &mut EditorApp) {
    if shown_only(a, a.view.nav.vg_open) {
        return;
    }
    a.view.nav.vg_open = !a.view.nav.vg_open;
    a.show_3d();
}
fn selected_cats(a: &EditorApp) -> BTreeSet<String> {
    a.ed.selection
        .iter()
        .map(|s| sel_category(&a.ed, *s).to_string())
        .collect()
}
/// Columns, beams, railings and the like share a category with things of another kind: when only
/// such things are selected, "category" means everything of the same kind, not the whole class.
fn same_kind(a: &EditorApp) -> Option<Vec<Sel>> {
    let own = |s: &Sel| matches!(s, Sel::Body(..) | Sel::Ext(..) | Sel::Mass(..));
    let sel = &a.ed.selection;
    if sel.is_empty() || !sel.iter().all(own) {
        return None;
    }
    let alike = |x: &Sel, y: &Sel| match (x, y) {
        (Sel::Body(a, _), Sel::Body(b, _)) => a == b,
        (Sel::Ext(a, _), Sel::Ext(b, _)) => a == b,
        (Sel::Mass(..), Sel::Mass(..)) => true,
        _ => false,
    };
    // every level, as walls and floors go
    let drawn = a.view.e3.ext.iter().copied().chain(a.view.e3.cache.drawn()).filter_map(|t| t.sel());
    let mut all: Vec<Sel> = drawn.filter(|x| sel.iter().any(|y| alike(x, y))).collect();
    all.extend(sel.iter().copied());
    Some(all)
}

/// What a command changed in 3D alone is brought in sight.
fn show_if_away(a: &mut EditorApp) {
    if a.view.nav.late.away {
        a.show_3d();
    }
}

fn h_hide_cat(a: &mut EditorApp) {
    if let Some(all) = same_kind(a) {
        a.plan.b.vis.hide(&all);
        a.ed.selection.clear();
        return;
    }
    let c = selected_cats(a);
    if c.is_empty() {
        return msg(a, "v3d.msg.no_sel");
    }
    focus::leave(&mut a.view);
    a.view.nav.temp = Some(match a.view.nav.temp.take() {
        Some(TempCats::Hide(mut h)) => {
            h.extend(c);
            TempCats::Hide(h)
        }
        _ => TempCats::Hide(c),
    });
    a.ed.selection.clear();
    show_if_away(a);
}
fn h_isolate_cat(a: &mut EditorApp) {
    if let Some(all) = same_kind(a) {
        a.plan.b.vis.isolate_parts(&a.ed, &all, &[]);
        return;
    }
    let c = selected_cats(a);
    if c.is_empty() {
        return msg(a, "v3d.msg.no_sel");
    }
    focus::leave(&mut a.view);
    a.view.nav.temp = Some(TempCats::Isolate(c));
    show_if_away(a);
}
/// The building services alone in colour; run again to go back.
fn h_services(a: &mut EditorApp) {
    if shown_only(a, focus::is_on(&a.view.nav)) {
        return;
    }
    if focus::is_on(&a.view.nav) {
        return focus::leave(&mut a.view);
    }
    focus::enter(&mut a.view, focus::services());
    a.show_3d();
}
/// Temporary hiding goes first; with none left, the elements this view keeps hidden come back.
/// Categories switched off are settings without undo: they stay, and it says where they are.
fn h_reveal(a: &mut EditorApp) {
    let v = &a.plan.b.vis;
    let temporary = a.view.nav.temp.is_some() || v.temp_on() || !v.parts.is_empty() || !v.links.is_empty();
    focus::leave(&mut a.view);
    a.view.nav.temp = None;
    a.view.nav.set_view_hidden(HashSet::new());
    if temporary {
        a.plan.b.vis.reset();
    } else {
        a.plan.b.vis.show_all(&mut a.ed, ddc_model::ViewKey::ThreeD);
        let off = a.view.nav.rule_hidden();
        if !off.is_empty() {
            let names: Vec<_> = off.iter().map(|c| a.view.nav.t(&cat_key(c)).to_owned()).collect();
            let what = a.sh.cat.tf("iso.hidden_count", &[("n", names.join(", ").as_str())]);
            let msg = format!("{what} ({})", a.sh.cat.t("cmd.view.vg_3d"));
            a.ed.say(crate::status::Severity::Info, msg);
        }
    }
}

/// Commands of the 3D views (`commands.d/g8.json`).
pub fn register(a: &mut EditorApp) {
    let list: &[(&str, crate::shell::Handler)] = &[
        ("view.perf_stats", h_perf_stats),
        ("view.style", h_style_cycle),
        ("view.style_shaded", h_shaded),
        ("view.style_consistent", h_consistent),
        ("view.style_hidden", h_hidden),
        ("view.style_wireframe", h_wireframe),
        ("view.style_xray", h_xray),
        ("view.projection", h_projection),
        ("view.walk", h_walk),
        ("view.orbit_center", h_orbit_center),
        ("view.orbit_auto", h_orbit_auto),
        ("view.home_3d", h_home),
        ("view.zoom_sel_3d", h_zoom_sel),
        ("view.section_box_fit", h_box_fit),
        ("view.section_plane", h_section_plane),
        ("view.section_flip", h_section_flip),
        ("view.section_face", h_section_face),
        ("view.section_caps", h_caps),
        ("view.level_3d", h_level),
        ("view.save_3d", h_save),
        ("view.vg_3d", h_vg),
        ("view.hide_cat_3d", h_hide_cat),
        ("view.isolate_cat_3d", h_isolate_cat),
        ("view.reveal_3d", h_reveal),
        ("view.services_3d", h_services),
    ];
    for (id, h) in list {
        a.register_command(id, *h);
    }
}

#[cfg(test)]
mod walk_back_tests {
    use super::*;

    #[test]
    fn leaving_a_walk_gives_the_orthographic_view_back() {
        let (mut nav, mut cam) = (Nav::default(), OrbitCamera { ortho: true, ..OrbitCamera::default() });
        let was = format!("{cam:?}");
        nav.toggle_walk(&mut cam);
        assert!(!cam.ortho);
        nav.toggle_walk(&mut cam);
        assert_eq!(format!("{cam:?}"), was);
        // a walk from a perspective view leaves the camera where it ended
        cam.ortho = false;
        nav.toggle_walk(&mut cam);
        let walking = format!("{cam:?}");
        nav.toggle_walk(&mut cam);
        assert_eq!(format!("{cam:?}"), walking);
    }
}
