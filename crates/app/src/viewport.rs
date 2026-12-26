// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! 3D viewport: input (orbit LMB, pan MMB/Shift, wheel zoom toward the cursor, F or double MMB:
//! zoom to fit, click: select), orientation cube in the corner, drawing via a paint callback.

use ddc_render::glam::Vec3;
use ddc_render::{Aabb, FrameUniforms, OrbitCamera, Quality, Scene};
#[cfg(feature = "gui")]
use ddc_render::Renderer;
use egui::{self, PointerButton, Pos2, Sense, Stroke, Vec2};
#[cfg(feature = "gui")]
use eframe::egui_wgpu;

pub struct Viewport {
    pub camera: OrbitCamera,
    pub selected: Option<ddc_render::Hit>,
    /// Ray of the last click (origin, direction): elements without a body are picked by it.
    pub click_ray: Option<([f32; 3], [f32; 3])>,
    /// Highlighted elements [start, end); the editor sets them from the shared selection every frame.
    pub highlight: Option<(u32, u32)>,
    /// Sun of a place and a moment; `None` keeps the studio light.
    pub sun: Option<ddc_render::sun::SunAt>,
    /// Daylight preset of the realistic style (sky painted behind the model); `None`: the
    /// window's background, with the analytic sky of `sun` when one is set.
    pub sky: Option<ddc_render::SkyPreset>,
    /// Render settings of the realistic style (view bar): fewer samples and no screen-space
    /// reflections (`fast`), no glow around highlights (`bloom_off`).
    pub render: RenderLook,
    /// Camera and render settings saved with the 3D view (realistic style).
    pub settings: ddc_model::ViewRender,
    /// `--render` words over the view's own settings, never saved.
    pub render_words: Option<String>,
    /// The whole selection as merged ranges (`sel3d`); `highlight` is its first item.
    pub sel_set: std::sync::Arc<[(u32, u32)]>,
    /// `sel_set` is one shown range (a clash, a picked face) and not the selection.
    lone: bool,
    /// Show-as-built frame (`reveal::Player::current`): change counter and per-element state.
    pub reveal: Option<(u64, std::sync::Arc<crate::reveal::Frame>)>,
    /// Playback scale and frame: the camera smoothly keeps the batch being worked on in view.
    pub follow: Option<(std::sync::Arc<ddc_render::reveal::Timeline>, u32)>,
    pub sel_cache: crate::sel3d::SelCache,
    /// Says that parts of the picture are stand-ins (a paged opening).
    pub simplified: Option<String>,
    /// Element under the cursor and its highlight range (set by the editor: a panel or the whole wall).
    pub hovered: Option<u32>,
    pub hover_range: Option<(u32, u32)>,
    /// Model point under the cursor (a face or the ground plane), for the status bar.
    pub cursor: Option<Vec3>,
    /// Selection color (sRGB), shared with the plan.
    pub accent: [u8; 3],
    /// Background: vertical gradient (top, bottom).
    pub bg: [egui::Color32; 2],
    /// Dark theme: grid, edges and orientation cube use the dark palette.
    pub dark: bool,
    /// Performance level, adaptive hold during motion, fallback state.
    pub gfx: crate::gfx_ui::GfxState,
    pub frame_ms: f32,
    /// Section box: everything outside it is hidden; faces move with handles.
    pub section_box: Option<Aabb>,
    /// Temporary section plane: the box it is made of (`view3d::section_plane`).
    pub section_plane: Option<crate::view3d::section_plane::Cut>,
    /// Section plane at any angle, beside the box (`view3d::free_plane`).
    pub free: Option<crate::view3d::free_plane::FreePlane>,
    /// Turn of the section box about Z, radians.
    pub turn: f32,
    /// "Section on a face" waits for the click.
    pub face_pick: bool,
    /// Gesture and undo log of the section box face handles (`view3d::boxdrag`).
    pub boxed: crate::view3d::boxdrag::BoxEditor,
    /// LMB drag is handed to the tool (push-pull): offset per gesture, release.
    pub capture: bool,
    /// The captured press may still be a click (a frame or body drag not yet moved): report it.
    pub click_through: bool,
    /// A tool owns the pointer: the empty-view card must not take its clicks.
    pub modelling: bool,
    pub grab: Option<Vec2>,
    pub released: bool,
    /// Cursor over the view in the last frame (ray for tools).
    pub pointer: Option<Pos2>,
    /// Rectangle and aspect of the last frame (point projection for tools).
    frame: Option<(egui::Rect, f32)>,
    /// Window rect of the last frame: a canvas change in the same window is the chrome's.
    screen: Option<egui::Rect>,
    /// The chrome is folding: a moved canvas keeps the model under the same pixel.
    pub follow_chrome: bool,
    /// Renderer slot of this view: each 3D pane keeps its own frame targets.
    pub slot: u32,
    fitted: bool,
    /// The box the last automatic fit framed and the camera it left (`cam_key`): until the camera
    /// moves, a scene that grows (other levels, a roof) is framed again.
    auto_fit: Option<(Aabb, [f32; 6])>,
    /// Navigation and 3D view: cube, transitions, walkthrough, style, category rules (`view3d`).
    pub nav: crate::view3d::Nav,
    /// Scene index for ray picking (`spatial`); if it does not match the scene, falls back to brute force.
    pub index: Option<std::sync::Arc<crate::spatial::Index>>,
    /// Direct editing in 3D (`edit3d`, including the 3D handles); like push-pull,
    /// it is given the left button via `capture`.
    pub e3: crate::edit3d::Edit3d,
    /// Cursor over the orientation cube, section box handles or overlays (this frame).
    pub overlay_hover: bool,
    /// Timed frames while the picture still refines with no input (`view3d::settle`).
    pub settle: crate::view3d::settle::Settle,
    indoors: Option<Indoors>,
}

/// The canvas moved from `r0` to `r1` in the same window: the camera follows so that what is
/// at the target's depth stays at the same pixel and the same size.
pub fn keep_on_screen(cam: &mut OrbitCamera, r0: egui::Rect, r1: egui::Rect) {
    if r0 == r1 || r0.height() < 1.0 || r1.height() < 1.0 {
        return;
    }
    cam.distance *= r1.height() / r0.height();
    let d = r1.center() - r0.center();
    cam.pan(-d.x, -d.y, r1.height());
}

impl Default for Viewport {
    fn default() -> Self {
        Self::new()
    }
}

/// What lights the room the camera stands in, kept per scene and eye point.
pub struct Indoors {
    scene: u64,
    panes: Vec<ddc_render::room::Pane>,
    light: ddc_render::room::Adapt,
}

/// Render settings of the realistic style chosen in the view bar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderLook {
    pub fast: bool,
    pub bloom_off: bool,
}

/// Samples a still realistic frame gathers at the fast setting.
pub const FAST_SAMPLES: u32 = 8;

impl RenderLook {
    pub fn apply(self, mut fx: ddc_render::graphics::FrameFx) -> ddc_render::graphics::FrameFx {
        if self.fast {
            fx.accum = fx.accum.min(FAST_SAMPLES);
            fx.reflections = false;
        }
        if self.bloom_off {
            fx.bloom = false;
        }
        fx
    }
}

impl Viewport {
    pub fn new() -> Self {
        Self {
            camera: OrbitCamera::default(),
            selected: None,
            click_ray: None,
            highlight: None,
            sun: None,
            sky: None,
            render: RenderLook::default(),
            settings: Default::default(),
            render_words: None,
            sel_set: std::sync::Arc::from(Vec::new()),
            lone: false,
            reveal: None,
            follow: None,
            sel_cache: Default::default(),
            simplified: None,
            hovered: None,
            hover_range: None,
            cursor: None,
            accent: {
                let a = ddc_ui::theme::sem(false).accent;
                [a.r(), a.g(), a.b()]
            },
            bg: [
                ddc_ui::theme::sem(false).canvas_bg_top,
                ddc_ui::theme::sem(false).canvas_bg_bottom,
            ],
            dark: false,
            gfx: Default::default(),
            frame_ms: 0.0,
            section_box: None,
            section_plane: None,
            free: None,
            turn: 0.0,
            face_pick: false,
            boxed: Default::default(),
            capture: false,
            click_through: false,
            modelling: false,
            grab: None,
            released: false,
            pointer: None,
            frame: None,
            screen: None,
            follow_chrome: false,
            slot: 0,
            fitted: false,
            auto_fit: None,
            nav: Default::default(),
            index: None,
            e3: Default::default(),
            overlay_hover: false,
            settle: Default::default(),
            indoors: None,
        }
    }

    /// Another 3D view of the same model: this camera, style and section box, renderer `slot`.
    pub fn twin(&self, slot: u32) -> Self {
        let mut v = Self::new();
        v.camera = self.camera.clone();
        v.nav.style = self.nav.style;
        v.section_box = self.section_box;
        v.section_plane = self.section_plane;
        v.free = self.free;
        v.turn = self.turn;
        v.fitted = self.fitted;
        v.slot = slot;
        v
    }

    /// Selection, hover and theme are the editor's: a second view shows them like the first.
    pub fn share_from(&mut self, main: &Viewport) {
        self.highlight = main.highlight;
        self.sel_set = main.sel_set.clone();
        self.lone = main.lone;
        self.reveal = main.reveal.clone();
        self.hovered = main.hovered;
        self.hover_range = main.hover_range;
        self.accent = main.accent;
        self.bg = main.bg;
        self.dark = main.dark;
        self.settings = main.settings.clone();
    }

    /// Zoom to fit on the next frame (after a scene change).
    pub fn refit(&mut self) {
        self.fitted = false;
    }

    /// "Show all" is due on the next frame.
    pub fn needs_fit(&self) -> bool {
        !self.fitted
    }

    /// Cancel "zoom to fit" after a scene change (model edit, restored view).
    pub fn keep_camera(&mut self) {
        self.fitted = true;
        self.auto_fit = None;
    }

    /// Section box of the 3D view (picking and tools ignore what it cuts off).
    pub fn section_box(&self) -> Option<Aabb> {
        self.section_box
    }

    /// Everything the view cuts away.
    pub fn clip(&self) -> ddc_render::Clip {
        ddc_render::Clip {
            bx: self.section_box,
            turn: self.turn,
            plane: self.free.map(|p| p.half_space()),
        }
    }

    /// Box of the model as this view shows it, before the cut.
    fn shown_box(&self, scene: &Scene) -> Option<Aabb> {
        let cov = self.nav.coverage_table();
        scene.visible_box(crate::scene_ids::SITE, |c| cov[usize::from(c)] > 0.0).or(scene.focus)
    }

    /// Box of everything selected, or of the one range shown instead of it.
    fn sel_box(&self, scene: &Scene) -> Option<Aabb> {
        match (scene.bounds_of_set(&self.sel_set), self.nav.picked) {
            (Some(mut a), Some(b)) if !self.lone => {
                a.union(&b);
                Some(a)
            }
            (a, b) => a.or(b),
        }
    }

    /// What an orbit of the default scheme turns around: the centre of the whole selection, else
    /// of the visible model. `None`: the point under the cursor, when the person asked for it.
    pub fn orbit_pivot(&self, scene: &Scene) -> Option<Vec3> {
        let mid = |b: Aabb| (b.min + b.max) * 0.5;
        if let Some(b) = self.sel_box(scene) {
            return Some(mid(b));
        }
        if !self.nav.orbits_centre() {
            return None;
        }
        crate::view3d::Nav::extents(self.shown_box(scene).or(scene.bounds), self.clip()).map(mid)
    }

    /// The point of the model under a ray that a click would hit.
    fn seen_at(&self, scene: &Scene, ray: &ddc_render::Ray) -> Option<Vec3> {
        let (cov, cut) = (self.nav.coverage_table(), self.clip());
        let aids = self.nav.drawn_style() != ddc_render::VisualStyle::Realistic;
        let accept = |h: &ddc_render::Hit| {
            (aids || !scene.meshes.get(h.mesh).is_some_and(|m| ddc_render::scene::is_datum(m.tag)))
                && crate::view3d::pickable(&cov, scene, None, h)
                && cut.keeps(h.point)
        };
        crate::spatial::pick_where(self.index.as_deref(), scene, ray, &accept).map(|h| h.point)
    }

    /// Turns the view like a drag of `d` points does.
    fn turn_by(&mut self, scene: &Scene, d: Vec2) {
        if self.nav.walk.is_none() {
            self.nav.pivot = self.orbit_pivot(scene);
        }
        let k = crate::nav_scheme::pro::ORBIT_RAD_PER_PX / ddc_render::ORBIT_RAD_PER_PX;
        let hit = self.nav.hover_hit;
        self.nav.orbit_drag(&mut self.camera, d * k, hit, None);
    }

    /// What the zoom keys and buttons zoom about: the selection while its middle is in the picture,
    /// else what is seen in the middle of the view.
    fn zoom_pivot(&self, scene: &Scene, aspect: f32) -> Vec3 {
        let picked = self.sel_box(scene).map(|b| (b.min + b.max) * 0.5).filter(|p| {
            let n = self.camera.project(*p, aspect);
            n.z > 0.0 && n.z < 1.0 && n.x.abs() <= 1.0 && n.y.abs() <= 1.0
        });
        picked.unwrap_or_else(|| {
            let ray = self.camera.ray(0.0, 0.0, aspect);
            self.seen_at(scene, &ray).unwrap_or_else(|| self.camera.focus_point(&ray))
        })
    }

    /// The zoom keys and buttons, and in the default scheme the arrow keys.
    fn keys(&mut self, ui: &egui::Ui, resp: &egui::Response, scene: &Scene, aspect: f32) {
        let asked = crate::nav_keys::take(ui.ctx(), resp).map_or(0.0, |k| k.0) + std::mem::take(&mut self.nav.zoom_btn);
        if self.nav.walk.is_some() {
            self.nav.arrows = false;
            return;
        }
        if asked != 0.0 {
            self.nav.anim = None;
            let p = self.zoom_pivot(scene, aspect);
            self.camera.zoom_about(p, crate::nav_scheme::pro::WHEEL_STEP.powf(-asked));
        }
        if !crate::nav_scheme::is_pro() {
            return;
        }
        match crate::nav_keys::arrows(ui, resp, &mut self.nav.arrows) {
            Some((d, true)) => {
                self.nav.anim = None;
                self.camera.pan(d.x, d.y, resp.rect.height());
            }
            Some((d, false)) => self.turn_by(scene, d),
            None => {}
        }
    }

    /// Draws the scene; on click returns `Some(element or None for empty space)`.
    pub fn show(&mut self, ui: &mut egui::Ui, scene: &Scene) -> Option<Option<u32>> {
        if self.boxed.begin_frame() {
            ui.ctx().request_repaint();
        }
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        crate::shell::pane_focus::land_canvas(ui.ctx(), &resp);
        let screen = ui.ctx().screen_rect();
        let same_window = self.screen.replace(screen) == Some(screen);
        let follow = same_window && self.fitted && self.follow_chrome;
        if let (true, Some((r0, _))) = (follow, self.frame) {
            keep_on_screen(&mut self.camera, r0, rect);
        }
        let aspect = rect.width() / rect.height().max(1.0);
        let ndc = |p: egui::Pos2| {
            (
                (p.x - rect.min.x) / rect.width() * 2.0 - 1.0,
                1.0 - (p.y - rect.min.y) / rect.height() * 2.0,
            )
        };
        self.nav.centre = scene.focus.or(scene.bounds).map(|b| (b.min + b.max) * 0.5);
        self.nav.begin(ui, &resp, &mut self.camera, aspect);
        if let Some((tl, f)) = self.follow.take() {
            let b = tl.active_box(scene, f);
            self.camera = ddc_render::reveal_export::follow_clear(&b, &self.camera, aspect, self.clip().box_bounds().as_ref()).cam;
        }
        let fit = (resp.hovered() && ui.input(|i| i.key_pressed(egui::Key::F)))
            || resp.double_clicked_by(PointerButton::Middle);
        let shown = scene.focus.or(scene.bounds);
        if auto_fit_due(self.fitted, self.auto_fit, &self.camera, shown) && rect.width() > 1.0 {
            if let Some(b) = shown {
                crate::ai::ui::card::fit_camera(&mut self.camera, &b, aspect, Some(rect));
                self.fitted = true;
                self.auto_fit = Some((b, cam_key(&self.camera)));
            }
        } else if fit && self.nav.walk.is_none() {
            // F frames the selection; the double middle click shows the whole model
            let pro = crate::nav_scheme::is_pro();
            let key = !(pro && resp.double_clicked_by(PointerButton::Middle));
            let sel = match (pro, key) {
                (true, true) => self.sel_box(scene),
                (true, false) => None,
                (false, _) => self.highlight.and_then(|r| scene.bounds_of(r)),
            };
            let shown = if key { scene.focus } else { self.shown_box(scene) };
            let b = crate::view3d::Nav::frame_target(sel, shown, scene.bounds, self.clip());
            self.nav.fit_animated_in(&mut self.camera, b, aspect, rect);
        }
        self.frame = Some((rect, aspect));
        self.pointer = ui.input(|i| i.pointer.latest_pos());
        self.nav
            .walk_input(ui, &resp, &mut self.camera, scene.bounds.as_ref());
        let scheme = crate::nav_scheme::current();
        crate::nav_scheme::apply_lens(&mut self.camera, &mut self.nav.lens_saved, scheme);
        let keys = crate::nav_scheme::Keys::read(ui);
        let shift = keys.shift;
        let d = resp.drag_delta();
        self.released = self.grab.is_some() && resp.drag_stopped();
        if !self.capture {
            self.grab = None;
        }
        let down = crate::nav_scheme::Down {
            primary: resp.dragged_by(PointerButton::Primary),
            middle: resp.dragged_by(PointerButton::Middle),
            secondary: resp.dragged_by(PointerButton::Secondary),
        };
        let gesture = crate::nav_scheme::gesture(scheme, down, keys, self.capture, self.nav.hand);
        let pro = scheme == crate::nav_scheme::Scheme::Pro;
        match gesture {
            crate::nav_scheme::Gesture::Tool => *self.grab.get_or_insert(Vec2::ZERO) += d,
            crate::nav_scheme::Gesture::Pan | crate::nav_scheme::Gesture::Zoom if pro => {
                let d = crate::nav_scheme::nav_delta(&resp, ui);
                // where the point was before this step: the press, or where an orbit left the pointer
                let from = resp.interact_pointer_pos().map(|p| p - d);
                let held = self.nav.held.or_else(|| {
                    let (x, y) = ndc(from?);
                    let ray = self.camera.ray(x, y, aspect);
                    Some(self.seen_at(scene, &ray).unwrap_or_else(|| self.camera.focus_point(&ray)))
                });
                self.nav.held = held;
                if gesture == crate::nav_scheme::Gesture::Pan {
                    let depth = held.map_or(self.camera.distance, |p| self.camera.depth_of(p));
                    self.camera.pan_at(depth, d.x, d.y, rect.height());
                } else if let Some(p) = held {
                    self.camera.zoom_about(p, 1.0 / crate::nav_scheme::drag_zoom(d.y));
                }
            }
            crate::nav_scheme::Gesture::Pan | crate::nav_scheme::Gesture::Zoom => self.camera.pan(d.x, d.y, rect.height()),
            crate::nav_scheme::Gesture::Orbit if pro => {
                self.nav.held = None;
                if self.nav.pivot.is_none() && self.nav.walk.is_none() {
                    self.nav.pivot = self.orbit_pivot(scene);
                }
                let d = crate::nav_scheme::nav_delta(&resp, ui);
                let k = crate::nav_scheme::pro::ORBIT_RAD_PER_PX / ddc_render::ORBIT_RAD_PER_PX;
                let hit = self.nav.press_hit;
                self.nav.orbit_drag(&mut self.camera, d * k, hit, None);
            }
            crate::nav_scheme::Gesture::Orbit => {
                let sel = if self.nav.center_orbit.unwrap_or(false) {
                    scene.focus.or(scene.bounds)
                } else {
                    self.highlight.and_then(|r| scene.bounds_of(r))
                };
                let hit = self.nav.hover_hit;
                self.nav.orbit_drag(&mut self.camera, d, hit, sel);
            }
            crate::nav_scheme::Gesture::None => {}
        }
        // game scheme: W A S D (right button held) and the arrow keys move the view point
        if scheme == crate::nav_scheme::Scheme::Game
            && self.nav.walk.is_none()
            && (resp.hovered() || resp.dragged())
            && !ui.memory(|m| m.focused().is_some_and(|f| f != resp.id))
        {
            let letters = ui.input(|i| i.pointer.secondary_down());
            let arrows = self.highlight.is_none();
            let axes = ui.input(|i| crate::nav_scheme::move_axes(i, letters));
            let axes = if arrows || letters { axes } else { (0.0, 0.0, 0.0) };
            if axes != (0.0, 0.0, 0.0) {
                let dt = ui.input(|i| i.stable_dt);
                crate::nav_scheme::step_target(&mut self.camera, axes, dt, shift);
                self.nav.anim = None;
                ui.ctx().request_repaint();
            }
        }
        if resp.hovered() || resp.dragged() {
            let drag = if scheme == crate::nav_scheme::Scheme::Classic {
                crate::nav_cursor::drag_of(down.primary, down.middle, shift, self.capture)
            } else {
                crate::nav_scheme::drag_of(gesture)
            };
            let ready = if scheme == crate::nav_scheme::Scheme::Classic { shift } else { keys.space };
            if let Some(i) = crate::nav_cursor::cursor_for(drag, ready, self.capture, false) {
                ui.ctx().set_cursor_icon(i);
            }
        }
        self.hovered = None;
        let index = self.index.clone();
        let cov = self.nav.coverage_table();
        let cut = self.clip();
        // what the realistic style leaves out is not picked there either
        let aids = self.nav.drawn_style() != ddc_render::VisualStyle::Realistic;
        let accept = |h: &ddc_render::Hit| {
            (aids || !scene.meshes.get(h.mesh).is_some_and(|m| ddc_render::scene::is_datum(m.tag)))
                && crate::view3d::pickable(&cov, scene, None, h)
                && cut.keeps(h.point)
        };
        let pick =
            |r: &ddc_render::Ray| crate::spatial::pick_where(index.as_deref(), scene, r, &accept);
        // no ray needed when orbiting a large scene: the pivot is the gesture start point
        let skip_hover = resp.dragged() && crate::spatial::is_big(scene);
        let mut hover_hit = if skip_hover { self.nav.hover_hit } else { None };
        self.cursor = resp.hover_pos().and_then(|pos| {
            let (x, y) = ndc(pos);
            let ray = self.camera.ray(x, y, aspect);
            let hit = if skip_hover { None } else { pick(&ray) };
            self.hovered = hit.map(|h| h.element);
            if !skip_hover {
                hover_hit = hit.map(|h| h.point);
            }
            hit.map(|h| h.point).or_else(|| {
                (ray.dir.z.abs() > 1e-6)
                    .then(|| -ray.origin.z / ray.dir.z)
                    .filter(|t| *t > 0.0)
                    .map(|t| ray.at(t))
            })
        });
        self.nav.hover_hit = hover_hit;
        if !resp.dragged() {
            self.nav.press_hit = hover_hit;
        }
        if let Some(pos) = resp.hover_pos() {
            let nav = ui.input(crate::nav_cursor::read_wheel_3d);
            if nav.turn != Vec2::ZERO {
                self.turn_by(scene, nav.turn);
            }
            if nav.pan != egui::Vec2::ZERO {
                self.camera.pan(nav.pan.x, nav.pan.y, rect.height());
            }
            if nav.zoom != 1.0 {
                let (x, y) = ndc(pos);
                let ray = self.camera.ray(x, y, aspect);
                let p = pick(&ray)
                    .map(|h| h.point)
                    .unwrap_or_else(|| self.camera.focus_point(&ray));
                self.camera.zoom_about(p, 1.0 / nav.zoom);
            }
        }
        // first: a click on a handle must not also pick the element behind it
        let sbox = crate::view3d::boxdrag::gizmo(self, ui, rect, aspect, scene)
            | crate::view3d::free_plane::gizmo(self, ui, rect, aspect);
        self.keys(ui, &resp, scene, aspect);
        let mut clicked = None;
        if resp.clicked() && !sbox && (!self.capture || self.click_through) && self.reveal.is_none() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let (x, y) = ndc(pos);
                let ray = self.camera.ray(x, y, aspect);
                self.click_ray = Some((
                    [ray.origin[0], ray.origin[1], ray.origin[2]],
                    [ray.dir[0], ray.dir[1], ray.dir[2]],
                ));
                self.selected = crate::spatial::pick_click(index.as_deref(), scene, &ray, &accept);
                let el = self.selected.map(|h| h.element);
                self.highlight_one(el.map(|e| (e, e + 1)));
                clicked = Some(el);
            }
        }
        let dt_ms = ui.input(|i| i.unstable_dt) * 1000.0;
        self.track_frame_time(dt_ms, resp.dragged());
        let ov = crate::overlay::pal(self.dark);
        let u = FrameUniforms::new(&self.camera, aspect, None)
            .with_ranges(
                crate::sel3d::shader_range(self.highlight, &self.sel_set),
                self.hover_range,
            )
            .with_accent(crate::overlay::rgb(ov.selection))
            .with_hover(crate::overlay::rgb(ov.hover))
            .with_theme(self.dark)
            .with_sky(
                [self.bg[0].r(), self.bg[0].g(), self.bg[0].b()],
                [self.bg[1].r(), self.bg[1].g(), self.bg[1].b()],
            )
            .with_quality(self.nav.quality(Quality::High))
            .with_clip(self.section_box)
            .with_cut(self.turn, self.free.map(|p| p.half_space()))
            .with_style(self.nav.drawn_style())
            .with_categories(&cov)
            .with_caps_hidden(self.nav.deco.caps_hidden());
        let u = match self.sun {
            Some(at) => u.with_sun(at),
            None => u,
        };
        // the realistic style takes its light from the sky of the sun's height
        let u = match (self.nav.drawn_style() == ddc_render::VisualStyle::Realistic, self.sky, self.sun) {
            (false, ..) => u,
            (true, Some(p), Some(_)) => u.with_atmosphere(p.atmosphere()).with_painted_sky(true),
            (true, Some(p), None) => u.with_sky_preset(p).with_painted_sky(true),
            (true, None, Some(_)) => u.with_atmosphere(ddc_render::sky::Atmosphere::default()),
            (true, None, None) => u,
        };
        let u = if self.nav.drawn_style() == ddc_render::VisualStyle::Realistic {
            let r = &self.settings;
            let dof = r.dof.map(|(f, n)| (f as f32, n as f32));
            crate::render_look::apply(u, r, self.sky).with_lens(&self.camera, aspect, r.vertical_correction, dof)
        } else {
            u
        };
        let u = if self.nav.drawn_style() == ddc_render::VisualStyle::Realistic {
            if self.indoors.as_ref().is_none_or(|i| i.scene != scene.serial()) {
                self.indoors = Some(Indoors { scene: scene.serial(), panes: ddc_render::room::panes(scene), light: Default::default() });
            }
            match self.indoors.as_mut() {
                Some(i) => {
                    let eye = self.camera.eye();
                    // a ray per side: a big model keeps its last answer while it moves
                    if i.light.eye() != Some(eye) && !(resp.dragged() && crate::spatial::is_big(scene)) {
                        i.light.stand(eye, (!self.camera.ortho).then(|| ddc_render::room::around(scene, &i.panes, eye)).flatten());
                    }
                    if i.light.step(ui.input(|i| i.stable_dt).min(0.1)) {
                        ui.ctx().request_repaint();
                    }
                    u.with_adapted(&i.light)
                }
                None => u,
            }
        } else {
            u
        };
        // one-off camera jump (saved view): without a follow-up frame the motion budgets would linger
        let jumped = self.nav.perf.camera_jumped(u.view_proj);
        if jumped && ddc_render::perf::published().big {
            ui.ctx().request_repaint();
        }
        let fx = self
            .gfx
            .frame(dt_ms, jumped || resp.dragged(), self.nav.drawn_style())
            .map(|f| {
                let full = !self.render.fast && self.gfx.level != ddc_render::graphics::PerfLevel::Speed;
                let moving = jumped || resp.dragged();
                let f = f.with_still_sun(moving, self.nav.drawn_style().effects());
                let f = self.render.apply(if full { f.with_full_still(moving) } else { f });
                crate::render_look::preset_fx(&self.settings, f)
            });
        // a running fill wakes the view itself; refinement gets bounded timed frames
        self.nav.deco.wake = Some(ui.ctx().clone());
        // and so does the renderer's queue; set here, not by the host: the browser has no `main`
        let waker = ui.ctx().clone();
        // one frame per wake: `request_repaint` asks for two
        ddc_render::perf::set_waker(move || waker.request_repaint_after(std::time::Duration::from_millis(1)));
        let stats = ddc_render::perf::published();
        let input = jumped || resp.dragged() || ui.input(|i| !i.events.is_empty());
        let wants = crate::view3d::settle::Wants {
            quality: self.gfx.needs_repaint(),
            refine: stats.polling,
        };
        let now = ui.input(|i| i.time);
        let progress = stats.uploaded_bytes > 0;
        if let Some(d) = self
            .settle
            .next(now, input, scene.serial(), progress, wants)
        {
            ui.ctx().request_repaint_after(d);
        }
        crate::video_badge::note_canvas(ui.ctx(), rect);
        let ppp = ui.ctx().pixels_per_point();
        let px = (
            (rect.width() * ppp).round() as u32,
            (rect.height() * ppp).round() as u32,
        );
        let [top, bottom] = self.bg;
        let bg = crate::overlay::sky_ground(rect, self.horizon_y(rect, aspect), top, bottom);
        ui.painter().add(bg);
        // the 3D pass itself; a headless build has no GPU to run it on
        #[cfg(feature = "gui")]
        let points = {
            let eye = self.camera.eye();
            // the clouds are culled by an upright box: the one around a turned box; the shader cuts exactly
            let turn = self.turn;
            let clip = self.section_box.map(|b| {
                let mut around = Aabb::EMPTY;
                for i in 0..8 {
                    let p = Vec3::new(
                        if i & 1 == 0 { b.min.x } else { b.max.x },
                        if i & 2 == 0 { b.min.y } else { b.max.y },
                        if i & 4 == 0 { b.min.z } else { b.max.z },
                    );
                    around.grow(crate::view3d::boxdrag::turned_point(&b, turn, p));
                }
                (around.min.to_array(), around.max.to_array())
            });
            crate::pointcloud::frame_for(eye.to_array(), clip)
        };
        #[cfg(feature = "gui")]
        ui.painter()
            .add(egui_wgpu::Callback::new_paint_callback(
                rect,
                Draw(u, px, fx, self.sel_set.clone(), self.slot, self.reveal.clone(), points),
            ));
        #[cfg(not(feature = "gui"))]
        let _ = (u, px, fx);
        if let Some(b) = self.section_box {
            self.paint_box(ui, rect, aspect, &b);
        }
        // a captured picture of the model is the canvas alone: no cube, no view toolbar
        let bare = crate::ai::render_off::capturing();
        if !bare {
            paint_queue(ui, rect, stats.pending);
                if let Some(text) = &self.simplified {
                    let at = rect.left_bottom() + Vec2::new(10.0, -28.0);
                    let font = ddc_ui::theme::of(ui.ctx()).font(ddc_ui::theme::Role::CanvasLabel);
                    ui.painter_at(rect).text(at, egui::Align2::LEFT_BOTTOM, text, font, ui.visuals().weak_text_color());
                }
        }
        let cube = !bare && self.orient_cube(ui, rect, scene, aspect);
        if cube {
            clicked = None;
        }
        let elevation = self.nav.elevation.unwrap_or(0.0);
        let over = !bare && crate::view3d::overlay::show(self, ui, rect, scene, aspect, elevation);
        if over {
            clicked = None;
        }
        self.overlay_hover = sbox || cube || over;
        clicked
    }

    /// One highlighted range (a click, a tool pick) instead of the whole selection set.
    pub fn highlight_one(&mut self, r: Option<(u32, u32)>) {
        self.highlight = r;
        self.sel_set = r.into_iter().collect::<Vec<_>>().into();
        self.lone = r.is_some();
    }

    /// The whole selection: `highlight` is its first item, `set` all of it (merged).
    pub fn highlight_set(&mut self, first: Option<(u32, u32)>, set: std::sync::Arc<[(u32, u32)]>) {
        self.highlight = first;
        self.sel_set = set;
        self.lone = false;
    }

    /// 3D view rectangle in the last frame.
    pub fn frame_rect(&self) -> Option<egui::Rect> {
        self.frame.map(|f| f.0)
    }

    /// Screen position of a model point in the last frame.
    pub fn screen_of(&self, p: Vec3) -> Option<Pos2> {
        let (r, a) = self.frame?;
        self.to_screen(r, a, p)
    }

    /// Camera ray through a screen point of the last frame.
    pub fn ray_at(&self, p: Pos2) -> Option<ddc_render::Ray> {
        let (r, a) = self.frame?;
        if r.width() < 1.0 || r.height() < 1.0 {
            return None;
        }
        let x = (p.x - r.min.x) / r.width() * 2.0 - 1.0;
        let y = 1.0 - (p.y - r.min.y) / r.height() * 2.0;
        Some(self.camera.ray(x, y, a))
    }

    /// Smoothed frame time during orbit or pan, when frames come one after another.
    fn track_frame_time(&mut self, dt_ms: f32, active: bool) {
        if !active || dt_ms < 1.0 {
            return;
        }
        // the first frame after idle says nothing: a long sample is capped
        let sample = dt_ms.min(200.0);
        self.frame_ms = if self.frame_ms == 0.0 {
            sample
        } else {
            self.frame_ms * 0.9 + sample * 0.1
        };
    }

    /// Toggle the section box: fitted to bounds `b` (selection or whole model) with a margin.
    pub fn toggle_section_box(&mut self, b: Option<Aabb>) {
        let pad = Vec3::splat(0.3);
        self.turn = 0.0;
        self.section_box = match self.section_box {
            Some(_) => None,
            None => b.map(|b| Aabb {
                min: b.min - pad,
                max: b.max + pad,
            }),
        };
    }

    /// Handles at face centers: (point, axis, top face).
    fn box_handles(b: &Aabb) -> [(Vec3, usize, bool); 6] {
        let c = (b.min + b.max) * 0.5;
        let mut out = [(c, 0, false); 6];
        for axis in 0..3 {
            for (k, hi) in [false, true].into_iter().enumerate() {
                let mut p = c;
                p[axis] = if hi { b.max[axis] } else { b.min[axis] };
                out[axis * 2 + k] = (p, axis, hi);
            }
        }
        out
    }

    fn to_screen(&self, rect: egui::Rect, aspect: f32, p: Vec3) -> Option<Pos2> {
        let n = self.camera.project(p, aspect);
        (n.z > 0.0 && n.z < 1.0).then(|| {
            Pos2::new(
                rect.min.x + (n.x + 1.0) * 0.5 * rect.width(),
                rect.min.y + (1.0 - n.y) * 0.5 * rect.height(),
            )
        })
    }

    /// Screen height of the horizon; there is none in ortho or when looking straight down,
    /// and looking straight up it lies below the frame.
    fn horizon_y(&self, rect: egui::Rect, aspect: f32) -> Option<f32> {
        if self.camera.ortho {
            return None;
        }
        let back = self.camera.back();
        let h = Vec3::new(-back.x, -back.y, 0.0);
        if h.length_squared() < 1e-4 {
            return (back.z < 0.0).then_some(rect.bottom());
        }
        let far = self.camera.eye() + h.normalize() * self.camera.distance.max(1.0) * 1e3;
        let n = self.camera.project(far, aspect);
        n.y.is_finite()
            .then(|| rect.min.y + (1.0 - n.y) * 0.5 * rect.height())
    }

    fn paint_box(&self, ui: &egui::Ui, rect: egui::Rect, aspect: f32, b: &Aabb) {
        let p = ui.painter_at(rect);
        let ov = crate::overlay::pal(self.dark);
        let accent = ov.selection;
        let corner = |i: usize| {
            Vec3::new(
                if i & 1 == 0 { b.min.x } else { b.max.x },
                if i & 2 == 0 { b.min.y } else { b.max.y },
                if i & 4 == 0 { b.min.z } else { b.max.z },
            )
        };
        let line = Stroke::new(1.2, accent.gamma_multiply(0.8));
        let turn = self.turn;
        let turned = |p: Vec3| crate::view3d::boxdrag::turned_point(b, turn, p);
        // a section plane draws its own face only
        let plane = crate::view3d::section_plane::active(self);
        let on_plane = |i: usize| plane.is_none_or(|f| (((i >> f.axis) & 1) == 1) == f.hi);
        for i in 0..8usize {
            for bit in [1usize, 2, 4] {
                if i & bit != 0 || !on_plane(i) || !on_plane(i | bit) {
                    continue;
                }
                let a = self.to_screen(rect, aspect, turned(corner(i)));
                let c = self.to_screen(rect, aspect, turned(corner(i | bit)));
                if let (Some(a), Some(c)) = (a, c) {
                    p.line_segment([a, c], line);
                }
            }
        }
        for (q, axis, hi) in Self::box_handles(b) {
            if plane.is_some_and(|f| f.axis != axis || f.hi != hi) {
                continue;
            }
            let Some(c) = self.to_screen(rect, aspect, turned(q)) else {
                continue;
            };
            // arrows along the face normal on screen, constant size
            let mut step = q;
            step[axis] += (b.max[axis] - b.min[axis]).abs().max(1e-3) * 0.1;
            let dir = self
                .to_screen(rect, aspect, turned(step))
                .map_or(egui::Vec2::ZERO, |e| e - c);
            let hot = self.boxed.is_hot(crate::view3d::boxdrag::Face { axis, hi });
            crate::overlay::grip(&p, c, crate::overlay::Grip::Arrows(dir), hot, ov);
        }
    }

    /// View cube: faces, edges, corners, dragging, home button, projection (`view3d::cube`).
    fn orient_cube(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        scene: &Scene,
        aspect: f32,
    ) -> bool {
        crate::view3d::cube::show(self, ui, rect, scene, aspect)
    }
}

#[cfg(feature = "gui")]
struct Draw(
    FrameUniforms,
    (u32, u32),
    Option<ddc_render::FrameFx>,
    std::sync::Arc<[(u32, u32)]>,
    u32,
    Option<(u64, std::sync::Arc<crate::reveal::Frame>)>,
    Option<ddc_render::points::PointFrame>,
);

#[cfg(feature = "gui")]
impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &ddc_render::wgpu::Device,
        queue: &ddc_render::wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut ddc_render::wgpu::CommandEncoder,
        res: &mut egui_wgpu::CallbackResources,
    ) -> Vec<ddc_render::wgpu::CommandBuffer> {
        if let Some(r) = res.get_mut::<Renderer>() {
            r.select_view(device, self.4);
            r.set_fx(self.2);
            r.set_selection(self.3.clone());
            r.set_points(self.6.clone());
            match &self.5 {
                Some((rev, f)) => r.set_reveal_rev(*rev, Some((&f.anim[..], &f.tint[..]))),
                None => r.set_reveal_rev(0, None),
            }
            if r.view_count() > 1 {
                // buffer writes made for this camera (sorting, impostors) land before the next
                // view's writes only with a submit of its own
                let mut own = device.create_command_encoder(&Default::default());
                r.prepare(device, queue, &mut own, &self.0, self.1);
                queue.submit(Some(own.finish()));
            } else {
                r.prepare(device, queue, encoder, &self.0, self.1);
            }
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut ddc_render::wgpu::RenderPass<'static>,
        res: &egui_wgpu::CallbackResources,
    ) {
        if let Some(r) = res.get::<Renderer>() {
            r.draw_view(pass, self.4);
        }
    }
}

pub(crate) fn inside_convex(p: Pos2, pts: &[Pos2]) -> bool {
    let mut sign = 0.0f32;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let c = (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        if c.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if sign != c.signum() {
            return false;
        }
    }
    true
}

/// Share of the window the model spans on its limiting side after "zoom to fit".
pub const FIT_REACH: f32 = 0.8;

/// "Zoom to fit": the box centre stays in the middle and the distance is set so the box spans
/// [`FIT_REACH`] of the window on its limiting side (width or height), whatever its shape and
/// the view angle; a near corner stays inside the edge. A long body that cannot fill so from its
/// centre (the eye would be inside it) is centred on its projected extent instead.
pub fn frame_box(cam: &mut OrbitCamera, b: &Aabb, aspect: f32) {
    cam.fit(b, aspect);
    let corners: Vec<Vec3> = (0..8)
        .map(|i| {
            let p = |k: usize, lo: f32, hi: f32| if i >> k & 1 == 0 { lo } else { hi };
            Vec3::new(p(0, b.min.x, b.max.x), p(1, b.min.y, b.max.y), p(2, b.min.z, b.max.z))
        })
        .collect();
    // projected extent (x0, x1, y0, y1); none while a corner is behind the eye
    let extent = |c: &OrbitCamera| {
        let (eye, fwd) = (c.eye(), -c.back());
        let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in &corners {
            if !c.ortho && (*p - eye).dot(fwd) < 1e-3 {
                return None;
            }
            let n = c.project(*p, aspect);
            (x0, x1, y0, y1) = (x0.min(n.x), x1.max(n.x), y0.min(n.y), y1.max(n.y));
        }
        Some((x0, x1, y0, y1))
    };
    // (half of the larger projected span, farthest reach from the centre); a corner behind
    // the eye is "too close"
    let spans = |c: &OrbitCamera| match extent(c) {
        Some((x0, x1, y0, y1)) => (((x1 - x0) * 0.5).max((y1 - y0) * 0.5), x0.abs().max(x1).max(y0.abs()).max(y1)),
        None => (f32::MAX, f32::MAX),
    };
    let (mut lo, mut hi) = (cam.distance * 1e-3, cam.distance.max(1e-3));
    for _ in 0..40 {
        cam.distance = hi;
        if spans(cam).0 <= FIT_REACH {
            break;
        }
        hi *= 1.5;
    }
    for _ in 0..40 {
        cam.distance = (lo + hi) * 0.5;
        if spans(cam).0 > FIT_REACH {
            lo = cam.distance;
        } else {
            hi = cam.distance;
        }
    }
    cam.distance = hi;
    let no_clip = |cam: &mut OrbitCamera| {
        for _ in 0..40 {
            if spans(cam).1 <= 0.97 {
                break;
            }
            cam.distance *= 1.02;
        }
    };
    // never clip: a near corner that perspective pushes out keeps a margin
    no_clip(&mut *cam);
    if spans(cam).0 >= 0.75 {
        return;
    }
    // a long body seen along its length: centre its projected extent instead of the box centre
    let (right, up) = (cam.right_axis(), cam.up());
    let tan_v = (cam.fov_y * 0.5).tan();
    let tan_h = tan_v * aspect.max(1e-3);
    for _ in 0..24 {
        let Some((x0, x1, y0, y1)) = extent(cam) else {
            cam.distance *= 1.5;
            continue;
        };
        let half = ((x1 - x0) * 0.5).max((y1 - y0) * 0.5).max(1e-4);
        cam.target += right * ((x0 + x1) * 0.5 * cam.distance * tan_h) + up * ((y0 + y1) * 0.5 * cam.distance * tan_v);
        cam.distance = (cam.distance * half / FIT_REACH).max(0.05);
    }
    no_clip(&mut *cam);
}

/// Target, angles and distance: equal keys mean the camera has not moved.
fn cam_key(c: &OrbitCamera) -> [f32; 6] {
    [c.target.x, c.target.y, c.target.z, c.yaw, c.pitch, c.distance]
}

/// First frame with a scene, or the scene grew since the automatic fit and the camera is where
/// that fit left it (the first scene can be one level before the others load).
fn auto_fit_due(fitted: bool, last: Option<(Aabb, [f32; 6])>, cam: &OrbitCamera, now: Option<Aabb>) -> bool {
    let near = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 0.01;
    match (fitted, last, now) {
        (false, ..) => true,
        (true, Some((was, key)), Some(b)) => key == cam_key(cam) && !(near(was.min, b.min) && near(was.max, b.max)),
        _ => false,
    }
}

/// Fewer queued pieces than this are the refinement of a moving camera: not worth a line.
const QUEUE_WORTH_SAYING: usize = 20;

/// "Building 3D 1,234 / 5,678" in the corner while the renderer's queue drains. The total is the
/// longest the queue has been since it was last empty.
fn paint_queue(ui: &egui::Ui, rect: egui::Rect, pending: usize) {
    let id = ui.id().with("build-queue");
    let total = ui.data_mut(|d| {
        let peak = d.get_temp_mut_or_default::<usize>(id);
        *peak = if pending == 0 { 0 } else { (*peak).max(pending) };
        *peak
    });
    if total < QUEUE_WORTH_SAYING {
        return;
    }
    let lang = crate::ui_lang();
    let title = crate::tr("empty.v3d_loading.title", &[]);
    let text = format!(
        "{} {} / {}",
        title.trim_end_matches(['\u{2026}', '.']),
        crate::jobs::count_text(lang, (total - pending) as u64),
        crate::jobs::count_text(lang, total as u64),
    );
    let at = rect.left_bottom() + Vec2::new(10.0, -10.0);
    let font = ddc_ui::theme::of(ui.ctx()).font(ddc_ui::theme::Role::CanvasLabel);
    ui.painter_at(rect).text(at, egui::Align2::LEFT_BOTTOM, text, font, ui.visuals().weak_text_color());
    // the frame that empties the queue asks for nothing: one more takes the line away
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_canvas_keeps_the_model_under_the_same_pixel() {
        for ortho in [false, true] {
            let mut cam = OrbitCamera {
                ortho,
                ..Default::default()
            };
            let r0 = egui::Rect::from_min_size(Pos2::new(240.0, 160.0), Vec2::new(1100.0, 700.0));
            let r1 = egui::Rect::from_min_size(Pos2::new(32.0, 40.0), Vec2::new(1500.0, 820.0));
            let px = |cam: &OrbitCamera, r: egui::Rect, p: Vec3| {
                let n = cam.project(p, r.width() / r.height());
                Pos2::new(
                    r.min.x + (n.x + 1.0) / 2.0 * r.width(),
                    r.min.y + (1.0 - n.y) / 2.0 * r.height(),
                )
            };
            // points at the target's depth, where the pointer works
            let pts = [
                cam.target,
                cam.target + cam.right_axis() * 3.0 - cam.up() * 1.5,
            ];
            let before: Vec<Pos2> = pts.iter().map(|p| px(&cam, r0, *p)).collect();
            keep_on_screen(&mut cam, r0, r1);
            for (p, b) in pts.iter().zip(before) {
                let a = px(&cam, r1, *p);
                assert!((a - b).length() < 0.05, "ortho {ortho}: {b:?} -> {a:?}");
            }
        }
    }

    #[test]
    fn zoom_to_fit_fills_70_to_90_percent_of_the_limiting_side() {
        let boxes = [
            Aabb { min: Vec3::new(0.0, 0.0, 0.0), max: Vec3::new(12.0, 8.0, 9.0) },
            Aabb { min: Vec3::new(-40.0, -2.0, 0.0), max: Vec3::new(40.0, 2.0, 3.0) },
            Aabb { min: Vec3::new(0.0, 0.0, 0.0), max: Vec3::new(4.0, 4.0, 60.0) },
        ];
        for b in boxes {
            for (yaw, pitch, ortho, aspect) in [(0.7, 0.5, false, 1.6), (2.0, 0.2, false, 0.8), (-0.6, 1.2, true, 1.9)] {
                let mut cam = OrbitCamera { yaw, pitch, ortho, ..Default::default() };
                frame_box(&mut cam, &b, aspect);
                let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
                for i in 0..8 {
                    let p = Vec3::new(
                        if i & 1 == 0 { b.min.x } else { b.max.x },
                        if i & 2 == 0 { b.min.y } else { b.max.y },
                        if i & 4 == 0 { b.min.z } else { b.max.z },
                    );
                    let n = cam.project(p, aspect);
                    (x0, x1, y0, y1) = (x0.min(n.x), x1.max(n.x), y0.min(n.y), y1.max(n.y));
                }
                // the limiting side (width or height) is about 80 % filled
                let fill = ((x1 - x0) / 2.0).max((y1 - y0) / 2.0);
                assert!((0.7..=0.9).contains(&fill), "{b:?} yaw {yaw} ortho {ortho}: {fill}");
                assert!(x0 >= -1.0 && x1 <= 1.0 && y0 >= -1.0 && y1 <= 1.0, "clipped: {b:?}");
            }
        }
    }

    #[test]
    fn a_scene_that_grows_is_framed_again_until_the_camera_moves() {
        let one = Aabb { min: Vec3::ZERO, max: Vec3::new(10.0, 8.0, 3.0) };
        let all = Aabb { min: Vec3::ZERO, max: Vec3::new(10.0, 8.0, 12.0) };
        let mut cam = OrbitCamera::default();
        assert!(auto_fit_due(false, None, &cam, Some(one)));
        frame_box(&mut cam, &one, 1.5);
        let last = Some((one, cam_key(&cam)));
        assert!(!auto_fit_due(true, last, &cam, Some(one)), "same scene: stays");
        assert!(auto_fit_due(true, last, &cam, Some(all)), "the other levels came: fit again");
        cam.orbit(30.0, 0.0);
        assert!(!auto_fit_due(true, last, &cam, Some(all)), "the user moved the camera: it stays");
        assert!(!auto_fit_due(true, None, &cam, Some(all)), "a restored view stays");
    }

    #[test]
    fn convex_inside() {
        let sq = [
            Pos2::new(0., 0.),
            Pos2::new(1., 0.),
            Pos2::new(1., 1.),
            Pos2::new(0., 1.),
        ];
        assert!(inside_convex(Pos2::new(0.5, 0.5), &sq));
        assert!(!inside_convex(Pos2::new(1.5, 0.5), &sq));
    }

    /// The browser builds on the frame thread and has no worker whose result wakes it: the view
    /// itself must turn the renderer's "more is queued" into a frame, with no input at all.
    #[test]
    fn queued_build_work_asks_for_a_frame_without_input() {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut view = Viewport::default();
        let scene = Scene::new(vec![]);
        // retried: the waker is global and another test's view may take it in between
        let woke = (0..50).any(|_| {
            for _ in 0..5 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    ..Default::default()
                };
                let _ = ctx.run(input, |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        view.show(ui, &scene);
                    });
                });
            }
            if ctx.has_requested_repaint() {
                return false; // not at rest yet: says nothing
            }
            ddc_render::perf::wake();
            ctx.has_requested_repaint()
        });
        assert!(woke, "the renderer's queue cannot ask for a frame");
    }
}
