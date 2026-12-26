// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Graphics modes in the app: the level from prefs, `Auto` from adapter facts and a cached probe,
//! the motion controller, the working view's style in the project, palette commands, the style
//! switcher button and the status note.

use crate::shell::EditorApp;
use ddc_render::graphics::{self, Budgets, FrameFx, Health, Limits, PerfLevel, Tier};
use ddc_render::perf::GpuClass;
use crate::RenderState;
#[cfg(feature = "gui")]
use ddc_render::{wgpu, Renderer};
use ddc_render::{AdapterFacts, Adaptive, VisualStyle};
use std::path::{Path, PathBuf};
use web_time::{Duration, Instant};

/// How long a passing note stays in the status line.
const NOTE_FOR: Duration = Duration::from_secs(10);
/// Index of the performance page in the settings window.
const SETTINGS_PAGE: u8 = 6;
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
const PROBE_SAMPLES: u32 = 4;

pub struct GfxState {
    pub level: PerfLevel,
    pub facts: AdapterFacts,
    /// Adapter name, backend and driver for problem reports.
    pub adapter: String,
    pub probe: Option<f32>,
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    probed: bool,
    /// Recovery after a driver crash: lowest level, whatever the setting says.
    pub safe: bool,
    pub crashed: bool,
    /// Catalog key of why the start chose its back end (`gfx_guard::cause_key`), for the chip.
    pub why: String,
    /// The user asked for the graphics card at the next start.
    pub card_next: bool,
    pub tier: Tier,
    pub adaptive: Adaptive,
    pub health: Health,
    /// False until the adapter is known; such frames keep the renderer's own defaults.
    ready: bool,
    moved_last: bool,
    lowered_seen: u64,
    lowered_at: Option<Instant>,
    started: Instant,
    /// `None` until the first project; inner `None` is a project without a file.
    loaded_for: Option<Option<PathBuf>>,
    saved_style: VisualStyle,
    pub icons: ddc_ui::icons::IconCache,
}

impl Default for GfxState {
    fn default() -> Self {
        let facts = AdapterFacts::default();
        Self {
            level: PerfLevel::Auto,
            facts,
            adapter: String::new(),
            probe: None,
            probed: false,
            safe: false,
            crashed: false,
            why: String::new(),
            card_next: false,
            tier: Tier::Speed,
            adaptive: Adaptive::new(Budgets::of(Tier::Speed, facts.class)),
            health: Health::default(),
            ready: false,
            moved_last: false,
            lowered_seen: 0,
            lowered_at: None,
            started: Instant::now(),
            loaded_for: None,
            saved_style: VisualStyle::default(),
            icons: Default::default(),
        }
    }
}

impl GfxState {
    /// Tier and budgets for the level; equal budgets leave the controller alone.
    pub fn apply_level(&mut self, level: PerfLevel) {
        self.level = level;
        // the probe is a clock reading: two pictures of one view must not differ by it
        let probe = self.probe.filter(|_| !crate::ai::render_off::capturing());
        self.tier = graphics::resolve(level, &self.facts, probe, self.safe);
        self.adaptive
            .set_budgets(Budgets::of(self.tier, self.facts.class));
    }

    /// One 3D frame. `None` before the adapter is known.
    pub fn frame(&mut self, ms: f32, moving: bool, style: VisualStyle) -> Option<FrameFx> {
        if !self.ready {
            return None;
        }
        let rung = self.adaptive.frame(ms, moving);
        self.moved_last = moving;
        let lowered = self.adaptive.lowered_count();
        if lowered != self.lowered_seen {
            self.lowered_seen = lowered;
            self.lowered_at = Some(Instant::now());
        }
        // limits are applied by the renderer, the only one that knows what failed
        let mut fx = graphics::frame_fx(style, self.adaptive.budgets(), &rung, &Limits::default(), moving);
        // crowns stand still in a picture, or two of one view would differ by the clock
        fx.wind = if crate::ai::render_off::capturing() { 0.0 } else { graphics::WIND_SWAY };
        Some(fx)
    }

    /// A later frame must come even with no input: quality is below full or motion just ended.
    pub fn needs_repaint(&self) -> bool {
        self.ready && (self.moved_last || self.adaptive.needs_repaint())
    }

    fn lowered_age(&self) -> Option<Duration> {
        self.lowered_at.map(|t| t.elapsed())
    }

    /// The window draws on a software adapter (the processor), not on a graphics card.
    pub fn software(&self) -> bool {
        self.ready && self.facts.class == GpuClass::Cpu
    }

    /// Marks the adapter as known (tests and headless shots have no device).
    pub fn set_adapter_for_test(&mut self, facts: AdapterFacts) {
        self.facts = facts;
        self.ready = true;
    }
}

/// The always-visible status chip while drawing on the processor: label, tooltip, and whether
/// a click still does something (it asks for the graphics card at the next start).
pub fn soft_chip(g: &GfxState, c: &ddc_ui::Catalog) -> Option<(String, String, bool)> {
    if !g.software() {
        return None;
    }
    if g.card_next {
        return Some((c.t("gfx.chip.next"), c.t("gfx.chip.next.tip"), false));
    }
    let why = c.t(if g.why.is_empty() {
        "gfx.chip.why_unknown"
    } else {
        &g.why
    });
    Some((
        c.t("gfx.chip.soft"),
        c.tf("gfx.chip.soft.tip", &[("why", why.as_str())]),
        true,
    ))
}

/// What a click on the status note does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteAct {
    OpenSettings,
    NormalStart,
    SaferStart,
    /// From the software chip: the graphics card at the next start.
    TryCard,
}

/// Catalog key of the note and its action; the most important one wins.
pub fn note_key(
    safe: bool,
    health: &Health,
    level: PerfLevel,
    style: VisualStyle,
    lowered_age: Option<Duration>,
    low_tier_fresh: bool,
    flat: bool,
) -> Option<(&'static str, NoteAct)> {
    if !health.usable {
        return Some(("gfx.note.unusable", NoteAct::SaferStart));
    }
    if safe {
        return Some(("gfx.note.safe", NoteAct::NormalStart));
    }
    if style == VisualStyle::Realistic && health.realistic_failed {
        return Some(("gfx.note.realistic", NoteAct::OpenSettings));
    }
    if health.out_of_memory {
        return Some(("gfx.note.memory", NoteAct::OpenSettings));
    }
    if health.effects_failed && style.effects() {
        return Some(("gfx.note.effects", NoteAct::OpenSettings));
    }
    // the Speed level draws flat colours: say so for as long as the realistic style is on
    if style == VisualStyle::Realistic && flat {
        return Some(("gfx.note.flat", NoteAct::OpenSettings));
    }
    if level == PerfLevel::Auto {
        if lowered_age.is_some_and(|a| a < NOTE_FOR) {
            return Some(("gfx.note.lowered", NoteAct::OpenSettings));
        }
        if low_tier_fresh {
            return Some(("gfx.note.low_tier", NoteAct::OpenSettings));
        }
    }
    None
}

/// The status line's note: text, tooltip and what a click does.
pub fn status_note(a: &EditorApp, c: &ddc_ui::Catalog) -> Option<(String, String, NoteAct)> {
    let g = &a.view.gfx;
    let low = g.ready && g.tier == Tier::Speed && g.started.elapsed() < NOTE_FOR;
    let (key, act) = note_key(
        g.safe,
        &g.health,
        g.level,
        a.view.nav.style,
        g.lowered_age(),
        low,
        g.ready && g.tier == Tier::Speed,
    )?;
    Some((c.t(key), c.t(&format!("{key}.tip")), act))
}

pub fn note_clicked(a: &mut EditorApp, act: NoteAct) {
    match act {
        NoteAct::OpenSettings => {
            a.settings_page = SETTINGS_PAGE;
            a.run("mgr.settings");
        }
        NoteAct::NormalStart => {
            if let Some(d) = crate::gfx::data_dir() {
                crate::gfx_guard::reset(&d);
            }
            a.view.gfx.safe = false;
            a.view.gfx.crashed = false;
        }
        NoteAct::TryCard => {
            if let Some(d) = crate::gfx::data_dir() {
                crate::gfx_guard::reset(&d);
            }
            a.view.gfx.card_next = true;
            let text = crate::tr("gfx.chip.next.tip", &[]);
            a.sh.toasts.push(ddc_ui::notify::Level::Info, text, None);
        }
        // the window's recovery ladder; a headless build has no window to start
        #[cfg(feature = "gui")]
        NoteAct::SaferStart => {
            if let Some(d) = crate::gfx::data_dir() {
                let last = crate::gfx::recovery_ladder().len() as u32 - 1;
                crate::gfx_guard::step_down(&d, last);
            }
        }
        #[cfg(not(feature = "gui"))]
        NoteAct::SaferStart => {}
    }
}

/// Each frame, before the 3D view is drawn.
pub fn sync(a: &mut EditorApp, rs: Option<&RenderState>) {
    let level = PerfLevel::parse(&a.prefs.gfx_level).unwrap_or_default();
    #[cfg(feature = "gui")]
    if let Some(rs) = rs {
        let g = &mut a.view.gfx;
        if !g.ready {
            g.facts = adapter_facts(rs);
            g.adapter = adapter_id(&rs.adapter.get_info());
            g.ready = true;
        }
        // `Auto` alone needs the measurement; it covers startup and a later switch to `Auto`
        if level == PerfLevel::Auto && !g.probed && !g.safe && !crate::ai::render_off::capturing() {
            g.probed = true;
            let id = adapter_id(&rs.adapter.get_info());
            g.probe = cached_probe(&a.prefs.gfx_probe, &id);
            if g.probe.is_none() {
                g.probe = ddc_render::gfx_probe::measure(&rs.device, &rs.queue, PROBE_SAMPLES);
                if let Some(ms) = g.probe {
                    a.prefs.gfx_probe = format!("{ms:.3}|{id}");
                    a.prefs.save();
                }
            }
        }
        let health = rs
            .renderer
            .read()
            .callback_resources
            .get::<Renderer>()
            .map(Renderer::health);
        if let Some(h) = health {
            a.view.gfx.health = h;
        }
    }
    #[cfg(not(feature = "gui"))]
    let _ = rs;
    a.view.gfx.apply_level(level);
    sync_style(a);
}

#[cfg(feature = "gui")]
fn adapter_facts(rs: &RenderState) -> AdapterFacts {
    let info = rs.adapter.get_info();
    let facts = AdapterFacts {
        class: GpuClass::of(info.device_type),
        gl: info.backend == wgpu::Backend::Gl,
        max_texture: rs.device.limits().max_texture_dimension_2d,
        system_ram_mb: system_ram_mb(),
    };
    // layer side of the image textures by the measured memory (the web build keeps 256)
    ddc_render::texture::set_target_px(ddc_render::texture::choose_px(&facts, cfg!(target_arch = "wasm32")));
    facts
}

#[cfg(feature = "gui")]
/// A new driver or adapter measures again. The prefs file is line based.
fn adapter_id(i: &wgpu::AdapterInfo) -> String {
    let id = format!("{} {:?} {}", i.name, i.backend, i.driver_info);
    id.replace(['\n', '\r', '|'], " ").trim().to_string()
}

#[cfg_attr(not(feature = "gui"), allow(dead_code))]
fn cached_probe(saved: &str, id: &str) -> Option<f32> {
    let (ms, who) = saved.split_once('|')?;
    if who != id {
        return None;
    }
    ms.parse().ok().filter(|m: &f32| m.is_finite() && *m > 0.0)
}

#[cfg(windows)]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
fn system_ram_mb() -> u64 {
    memory().map_or(0, |m| m.0 >> 20)
}

/// Physical memory free now, bytes; `None` where the system is not asked.
#[cfg(windows)]
pub(crate) fn free_ram() -> Option<u64> {
    memory().map(|m| m.1)
}

/// Total and free physical memory, bytes.
#[cfg(windows)]
fn memory() -> Option<(u64, u64)> {
    #[repr(C)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page: u64,
        avail_page: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended: u64,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatus) -> i32;
    }
    let mut m = MemoryStatus {
        length: std::mem::size_of::<MemoryStatus>() as u32,
        load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page: 0,
        avail_page: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended: 0,
    };
    // SAFETY: the struct has the documented layout and its length field is set.
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return None;
    }
    Some((m.total_phys, m.avail_phys))
}

#[cfg(not(windows))]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
fn system_ram_mb() -> u64 {
    0
}

#[cfg(not(windows))]
pub(crate) fn free_ram() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kb << 10)
}

/// Stable number of a style in the project file; `VisualStyle::code` is shared by the lit styles.
pub fn style_code(s: VisualStyle) -> i64 {
    match s {
        VisualStyle::ShadedEdges => 0,
        VisualStyle::Wireframe => 1,
        VisualStyle::HiddenLine => 2,
        VisualStyle::Shaded => 3,
        VisualStyle::Realistic => 4,
        VisualStyle::Consistent => 5,
        VisualStyle::XRay => 6,
    }
}

pub fn style_from_code(c: i64) -> VisualStyle {
    VisualStyle::ALL
        .into_iter()
        .find(|s| style_code(*s) == c)
        .unwrap_or_default()
}

/// Style of a project just opened. Without a saved one (older projects) it is the default, except
/// at the very first project, where a style already set from the command line stays.
pub fn style_for_project(stored: Option<i64>, current: VisualStyle, first: bool) -> VisualStyle {
    match stored {
        Some(c) => style_from_code(c),
        None if first => current,
        None => VisualStyle::default(),
    }
}

/// The style the first 3D frame of the open project takes.
pub(crate) fn opening_style(ed: &crate::editor::Editor) -> VisualStyle {
    style_for_project(ed.model.view3d_style_code().ok().flatten(), crate::view3d::Nav::default().style, true)
}

fn sync_style(a: &mut EditorApp) {
    let work = a.ed.project.work_path();
    let same = a
        .view
        .gfx
        .loaded_for
        .as_ref()
        .is_some_and(|p| p.as_deref() == work);
    if !same {
        let path = work.map(Path::to_path_buf);
        let stored = a.ed.model.view3d_style_code().ok().flatten();
        let first = a.view.gfx.loaded_for.is_none();
        let style = style_for_project(stored, a.view.nav.style, first);
        a.view.nav.style = style;
        a.view.gfx.saved_style = style;
        a.view.gfx.loaded_for = Some(path);
        return;
    }
    let style = a.view.nav.style;
    if style != a.view.gfx.saved_style {
        a.view.gfx.saved_style = style;
        // a read-only project keeps the style for this session only
        let _ = a.ed.model.set_view3d_style_code(style_code(style));
    }
}

impl GfxState {
    /// The style the open project was last seen with, to put back between two pictures.
    pub(crate) fn pin(&self) -> (VisualStyle, Option<Option<PathBuf>>) {
        (self.saved_style, self.loaded_for.clone())
    }

    pub(crate) fn set_pin(&mut self, p: &(VisualStyle, Option<Option<PathBuf>>)) {
        (self.saved_style, self.loaded_for) = p.clone();
    }
}

/// `--style KEY`, `--gfx-level KEY` for screenshots.
pub fn apply_cli(a: &mut EditorApp, argv: &[String]) {
    let val = |f: &str| {
        argv.iter()
            .position(|s| s == f)
            .and_then(|i| argv.get(i + 1))
    };
    if let Some(s) = val("--style").and_then(|k| VisualStyle::parse(k)) {
        a.view.nav.style = s;
    }
    if let Some(l) = val("--gfx-level").and_then(|k| PerfLevel::parse(k)) {
        a.prefs.gfx_level = l.key().into();
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
struct Warm {
    look: Option<(VisualStyle, bool)>,
    /// Frames still asked for: the view starts and takes up its programs while it is drawn.
    frames: u8,
    card: bool,
}

thread_local! {
    static WARM: std::cell::Cell<Warm> = std::cell::Cell::default();
}

/// In the browser the programs of a 3D view or of a style are linked in the background: frames go
/// on until they are in use, with a card meanwhile. Cancel goes back to the shaded style.
pub fn warm_up(a: &mut EditorApp, ctx: &egui::Context) {
    const LOOK: &[&str] = &["web_files.look"];
    if !crate::web_files::in_browser() {
        return;
    }
    let mut w = WARM.get();
    let waiting = ddc_render::prelink::waiting().is_some();
    let look = Some((a.view.nav.style, a.view3d));
    if waiting || w.look != look {
        (w.look, w.frames) = (look, 4);
    }
    if w.frames > 0 {
        w.frames -= 1;
        ctx.request_repaint();
    }
    if !waiting {
        w.card = false;
    } else if !crate::web_files::saving() {
        if !w.card {
            w.card = true;
            let wait: crate::web_files::Step = Box::new(|_, ctl| {
                let now = ddc_render::prelink::waiting();
                if let Some((done, all)) = now {
                    ctl.set_total(all.into());
                    ctl.set(done.into());
                }
                Ok(now.is_none())
            });
            crate::web_files::run_steps(a, LOOK[0], LOOK, String::new(), vec![wait], Box::new(|_, _| {}));
        } else if a.view.nav.style == VisualStyle::Realistic {
            a.view.nav.style = VisualStyle::Shaded;
        }
    }
    WARM.set(w);
}

/// A style chosen on the command line stays over the one saved in the project.
pub fn pin_style(a: &mut EditorApp, s: VisualStyle) {
    a.view.nav.style = s;
    a.view.gfx.saved_style = s;
    a.view.gfx.loaded_for = Some(a.ed.project.work_path().map(Path::to_path_buf));
}

pub fn style_icon(s: VisualStyle) -> &'static str {
    match s {
        VisualStyle::ShadedEdges => "style-shaded",
        VisualStyle::Shaded => "style-plain",
        VisualStyle::Realistic => "style-realistic",
        VisualStyle::Consistent => "style-consistent",
        VisualStyle::HiddenLine => "style-hidden",
        VisualStyle::Wireframe => "style-wire",
        VisualStyle::XRay => "style-xray",
    }
}

/// A switcher button of the view bar: the bar lives inside `Viewport`, without the shell's theme,
/// so colours come from the egui visuals the theme installed, like the bar's other controls.
pub fn style_button(
    ui: &mut egui::Ui,
    icons: &mut ddc_ui::icons::IconCache,
    icon: &str,
    on: bool,
    tip: &str,
) -> egui::Response {
    const SIDE: f32 = 24.0;
    const ICON: f32 = 16.0;
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(SIDE), egui::Sense::click());
    let vis = ui.style().interact_selectable(&resp, on);
    if on || resp.hovered() {
        ui.painter()
            .rect_filled(rect, vis.corner_radius, vis.weak_bg_fill);
    }
    let ic = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(ICON));
    let name = ddc_ui::widgets::icon_name(icon, on);
    icons.paint(ui, &name, ICON as u32, ic, vis.fg_stroke.color);
    resp.on_hover_text(tip)
}

fn set_level(a: &mut EditorApp, l: PerfLevel) {
    a.prefs.gfx_level = l.key().into();
    a.prefs.save();
    a.view.gfx.apply_level(l);
}

fn set_style(a: &mut EditorApp, s: VisualStyle) {
    crate::view3d::focus::leave(&mut a.view);
    a.view.nav.style = s;
    a.view3d = true;
}

fn h_plain(a: &mut EditorApp) {
    set_style(a, VisualStyle::Shaded);
}
fn h_realistic(a: &mut EditorApp) {
    set_style(a, VisualStyle::Realistic);
}
fn h_auto(a: &mut EditorApp) {
    set_level(a, PerfLevel::Auto);
}
fn h_speed(a: &mut EditorApp) {
    set_level(a, PerfLevel::Speed);
}
fn h_lite(a: &mut EditorApp) {
    set_level(a, PerfLevel::Lite);
}
fn h_balanced(a: &mut EditorApp) {
    set_level(a, PerfLevel::Balanced);
}
fn h_quality(a: &mut EditorApp) {
    set_level(a, PerfLevel::Quality);
}

/// Commands of this module (`commands.d/gfx1.json`).
pub fn register(a: &mut EditorApp) {
    let list: &[(&str, crate::shell::Handler)] = &[
        ("view.style_shaded_plain", h_plain),
        ("view.style_realistic", h_realistic),
        ("view.gfx_auto", h_auto),
        ("view.gfx_speed", h_speed),
        ("view.gfx_lite", h_lite),
        ("view.gfx_balanced", h_balanced),
        ("view.gfx_quality", h_quality),
    ];
    for (id, h) in list {
        a.register_command(id, *h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_numbers_are_distinct_and_round_trip() {
        for s in VisualStyle::ALL {
            assert_eq!(style_from_code(style_code(s)), s);
        }
        assert_eq!(style_from_code(99), VisualStyle::default());
    }

    #[test]
    fn a_style_command_leaves_the_focus_and_is_seen() {
        use crate::view3d::focus;
        let commands: [(crate::shell::Handler, VisualStyle); 2] =
            [(h_plain, VisualStyle::Shaded), (h_realistic, VisualStyle::Realistic)];
        for (run, want) in commands {
            let mut a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
            focus::enter(&mut a.view, focus::services());
            assert_eq!(a.view.nav.drawn_style(), VisualStyle::ShadedEdges);
            run(&mut a);
            assert!(!focus::is_on(&a.view.nav) && a.view3d);
            assert_eq!((a.view.nav.style, a.view.nav.drawn_style()), (want, want));
        }
    }

    #[test]
    fn projects_without_a_style_get_the_default() {
        let d = VisualStyle::default();
        assert_eq!(d, VisualStyle::ShadedEdges);
        let r = VisualStyle::Realistic;
        assert_eq!(style_for_project(None, r, false), d);
        // a style from the command line survives the first project
        assert_eq!(style_for_project(None, r, true), r);
        assert_eq!(
            style_for_project(Some(style_code(VisualStyle::Wireframe)), r, true),
            VisualStyle::Wireframe
        );
    }

    #[test]
    fn probe_cache_belongs_to_one_adapter() {
        assert_eq!(cached_probe("1.500|gpu a", "gpu a"), Some(1.5));
        assert_eq!(cached_probe("1.500|gpu a", "gpu b"), None);
        assert_eq!(cached_probe("nan|gpu a", "gpu a"), None);
        assert_eq!(cached_probe("", "gpu a"), None);
        // an empty driver string must not leave a trailing blank: prefs trim it on load
        let mut info = wgpu::AdapterInfo {
            name: "gpu a".into(),
            vendor: 0,
            device: 0,
            device_type: wgpu::DeviceType::DiscreteGpu,
            driver: String::new(),
            driver_info: String::new(),
            backend: wgpu::Backend::Dx12,
        };
        let saved = crate::prefs::Prefs::parse(&format!("gfx_probe=1.500|{}\n", adapter_id(&info)));
        assert_eq!(cached_probe(&saved.gfx_probe, &adapter_id(&info)), Some(1.5));
        info.driver_info = "31.0".into();
        assert_eq!(adapter_id(&info), "gpu a Dx12 31.0");
    }

    #[test]
    fn notes_rank_and_auto_only_speaks_for_itself() {
        let h = Health::default();
        let s = VisualStyle::ShadedEdges;
        let fresh = Some(Duration::from_secs(1));
        let k = |safe, h: &Health, l, st, age, low| note_key(safe, h, l, st, age, low, false).map(|n| n.0);
        assert_eq!(k(false, &h, PerfLevel::Auto, s, None, false), None);
        assert_eq!(
            k(false, &h, PerfLevel::Auto, s, fresh, false),
            Some("gfx.note.lowered")
        );
        assert_eq!(
            k(false, &h, PerfLevel::Auto, s, Some(NOTE_FOR), true),
            Some("gfx.note.low_tier")
        );
        assert_eq!(k(false, &h, PerfLevel::Quality, s, fresh, true), None);
        let bad = Health {
            realistic_failed: true,
            ..h
        };
        assert_eq!(k(false, &bad, PerfLevel::Quality, s, None, false), None);
        assert_eq!(
            k(
                false,
                &bad,
                PerfLevel::Quality,
                VisualStyle::Realistic,
                None,
                false
            ),
            Some("gfx.note.realistic")
        );
        let (key, act) = note_key(true, &bad, PerfLevel::Auto, s, fresh, true, true).unwrap();
        assert_eq!((key, act), ("gfx.note.safe", NoteAct::NormalStart));
        let real = VisualStyle::Realistic;
        let flat = |l| note_key(false, &h, l, real, None, false, true).map(|n| n.0);
        assert_eq!(flat(PerfLevel::Auto), Some("gfx.note.flat"));
        assert_eq!(flat(PerfLevel::Speed), Some("gfx.note.flat"));
        assert_eq!(note_key(false, &h, PerfLevel::Auto, s, None, false, true), None);
    }

    #[test]
    fn frames_keep_renderer_defaults_until_the_adapter_is_known() {
        let mut g = GfxState::default();
        assert_eq!(g.frame(16.0, true, VisualStyle::Shaded), None);
        assert!(!g.needs_repaint());
        g.ready = true;
        g.facts = AdapterFacts {
            class: GpuClass::Discrete,
            ..AdapterFacts::default()
        };
        g.apply_level(PerfLevel::Balanced);
        assert!(g.frame(16.0, true, VisualStyle::Shaded).is_some());
        // the frame after motion must come: edges and effects return there
        assert!(g.needs_repaint());
        g.frame(16.0, false, VisualStyle::Shaded);
        assert!(!g.needs_repaint());
    }

    #[test]
    fn the_wind_blows_in_the_window_and_not_in_headless_frames() {
        use ddc_render::{graphics::FrameFx, Quality};
        for q in [Quality::Off, Quality::Medium, Quality::High] {
            assert_eq!(FrameFx::from_quality(q).wind, 0.0);
        }
        let mut g = GfxState::default();
        g.ready = true;
        g.apply_level(PerfLevel::Balanced);
        let fx = g.frame(16.0, false, VisualStyle::Realistic).unwrap();
        assert!(fx.wind > 0.0 && fx.wind < 0.2, "{}", fx.wind);
        let rung = g.adaptive.frame(16.0, false);
        let bench = graphics::frame_fx(VisualStyle::Realistic, g.adaptive.budgets(), &rung, &Limits::default(), false);
        assert_eq!(bench.wind, 0.0);
    }

    /// Frames of a still view with the settings the window gives: how many of the last ten were
    /// drawn, the samples in the picture (`None`: the adapter gathers none), and whether more are due.
    #[cfg(feature = "gui")]
    fn still_view(style: VisualStyle, tag: u32) -> Option<(u64, Option<u32>, bool)> {
        use ddc_render::{wgpu, FrameUniforms, OrbitCamera, Quality, Renderer, Scene, SceneMesh, Targets};
        let (adapter, device, queue) = crate::gfx::candidates(None, false).into_iter().find_map(|p| crate::gfx::open(p).ok())?;
        let quad = |element, tag, p: [[f32; 3]; 4]| SceneMesh { element, tag, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
        let scene = Scene::new(vec![
            quad(1, ddc_render::TAG_SLAB, [[-8., -8., 0.], [8., -8., 0.], [8., 8., 0.], [-8., 8., 0.]]),
            quad(2, tag, [[-1., 0., 0.], [1., 0., 0.], [1., 0., 4.], [-1., 0., 4.]]),
        ]);
        let info = adapter.get_info();
        let targets = Targets { color: wgpu::TextureFormat::Rgba8UnormSrgb, depth: Some(wgpu::TextureFormat::Depth32Float), samples: 1 };
        let mut r = Renderer::new_on(&device, targets, &scene, &info);
        r.set_adapter(&info);
        let mut g = GfxState::default();
        g.set_adapter_for_test(AdapterFacts { class: GpuClass::of(info.device_type), ..AdapterFacts::default() });
        g.apply_level(PerfLevel::Balanced);
        let mut cam = OrbitCamera::default();
        cam.fit(&scene.bounds?, 1.5);
        let (mut n, mut last) = (0, None);
        for k in 0..130 {
            if k == 120 {
                n = r.redraws();
            }
            // as viewport.rs takes them
            let fx = g.frame(16.0, false, style)?.with_still_sun(false, style.effects()).with_full_still(false);
            assert!(fx.wind > 0.0, "the window's own wind");
            r.set_fx(Some(fx));
            let u = FrameUniforms::new(&cam, 1.5, None).with_quality(Quality::High).with_style(style);
            let mut enc = device.create_command_encoder(&Default::default());
            r.prepare(&device, &queue, &mut enc, &u, (96, 64));
            queue.submit([enc.finish()]);
            let _ = device.poll(wgpu::PollType::Wait);
            last = r.hdr_available().then(|| r.accumulated());
        }
        Some((r.redraws() - n, last, r.accumulating()))
    }

    /// A still view is drawn, gathers its samples and is then only shown, with trees too: their
    /// crowns stand still while it rests.
    #[cfg(feature = "gui")]
    #[test]
    fn a_still_window_view_rests_with_and_without_trees() {
        for style in [VisualStyle::ShadedEdges, VisualStyle::Realistic] {
            let (Some(bare), Some(trees)) = (still_view(style, 0), still_view(style, ddc_render::tag_foliage([60, 120, 40]))) else {
                return ddc_render::test_env::gpu_skipped("no adapter for the window's frames");
            };
            assert_eq!((bare.0, bare.2), (0, false), "{style:?}: at rest");
            assert_eq!((trees.0, trees.2), (0, false), "{style:?}: at rest with trees");
            let full: &[u32] = match style {
                VisualStyle::Realistic => &[ddc_render::accum::ACCUM_FRAMES_CPU, ddc_render::accum::ACCUM_FRAMES],
                _ => &[1],
            };
            for (what, of) in [("bare", bare.1), ("trees", trees.1)] {
                assert!(of.is_none_or(|n| full.contains(&n)), "{style:?}, {what}: {of:?} samples");
            }
        }
    }

    /// The probe is a time measurement: a busy machine reads another level, and with it another
    /// shadow, occlusion and sampling.
    #[test]
    fn pictures_of_one_view_look_alike_whatever_the_probe_read() {
        let of = |probe: f32, style| {
            let mut g = GfxState { probe: Some(probe), ..GfxState::default() };
            g.set_adapter_for_test(AdapterFacts { class: GpuClass::Integrated, ..AdapterFacts::default() });
            g.apply_level(PerfLevel::Auto);
            let fx = g.frame(16.0, false, style).unwrap();
            (g.tier, fx)
        };
        for style in [VisualStyle::Shaded, VisualStyle::Realistic] {
            let window: Vec<_> = [0.8, 3.0, 7.0, 20.0].map(|p| of(p, style)).to_vec();
            assert!(window.windows(2).all(|w| w[0].0 != w[1].0), "the window follows its probe");
            let _picture = crate::ai::render_off::CaptureGuard::on();
            let shots: Vec<_> = [0.8, 3.0, 7.0, 20.0].map(|p| of(p, style)).to_vec();
            assert!(shots.windows(2).all(|w| w[0] == w[1]), "{style:?}: {shots:?}");
            assert!(shots[0].1.shadows && shots[0].1.shadow_px > 0 && shots[0].1.wind == 0.0, "{:?}", shots[0].1);
        }
    }

    #[test]
    fn safe_start_forces_the_lowest_tier() {
        let mut g = GfxState {
            safe: true,
            ..GfxState::default()
        };
        g.apply_level(PerfLevel::Quality);
        assert_eq!(g.tier, Tier::Speed);
        g.safe = false;
        g.apply_level(PerfLevel::Quality);
        assert_eq!(g.tier, Tier::Quality);
    }
}
