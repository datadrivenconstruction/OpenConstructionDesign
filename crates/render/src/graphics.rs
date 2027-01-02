// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Performance levels and frame budgets, without a GPU: tier choice from adapter facts and a
//! measured probe, adaptive motion controller, fallback limits.

use crate::perf::GpuClass;
use crate::style::VisualStyle;

/// The per-machine setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PerfLevel {
    #[default]
    Auto,
    Speed,
    /// For integrated graphics: textures with one sample, the plain sky-ground ambient light,
    /// shadows and occlusion only while the view is still.
    Lite,
    Balanced,
    Quality,
}

impl PerfLevel {
    pub const ALL: [PerfLevel; 5] = [Self::Auto, Self::Speed, Self::Lite, Self::Balanced, Self::Quality];
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Speed => "speed",
            Self::Lite => "lite",
            Self::Balanced => "balanced",
            Self::Quality => "quality",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.key() == s)
    }
    /// The older `effects` preference.
    pub fn from_legacy(effects: &str) -> Self {
        match effects {
            "on" | "high" => Self::Quality,
            "medium" => Self::Balanced,
            "off" => Self::Speed,
            _ => Self::Auto,
        }
    }
}

/// A concrete level after `Auto` is resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Speed,
    Lite,
    Balanced,
    Quality,
}

/// Ambient occlusion: samples and resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AoMode {
    Off,
    /// 6 samples, half resolution.
    Low,
    /// 10 samples, half resolution.
    High,
    /// 10 samples, full resolution.
    Ultra,
}

impl AoMode {
    /// `FrameUniforms::params[2]`: 0 off, 1 six samples, 2 ten samples and the wide shadow filter.
    pub fn code(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Low => 1.0,
            Self::High | Self::Ultra => 2.0,
        }
    }
    pub fn divisor(self) -> u32 {
        if self == Self::Ultra {
            1
        } else {
            2
        }
    }
}

/// Explicit budgets of a level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budgets {
    pub render_scale: f32,
    /// Lowest scale the controller may reach while moving.
    pub min_scale: f32,
    /// 1 or 4.
    pub samples: u32,
    /// Shadow map side, 0 is no shadows.
    pub shadow_px: u32,
    /// Sun shadow cascades (`cascades.rs`): 1 is one map over the visible model.
    pub cascades: u32,
    pub ao: AoMode,
    pub tol_px: f32,
    pub moving_scale: f32,
    pub edges_moving: bool,
    /// While moving, big models only: chunks farther than this share of the scene diagonal are
    /// skipped; 0 is no limit.
    pub draw_distance: f32,
    pub target_ms: f32,
    /// Image textures in the realistic style; the Speed level draws flat colours.
    pub textures: bool,
    /// Shadows and occlusion are drawn only while the camera is still.
    pub still_fx: bool,
    /// Surface relief from the image (two more texture samples per pixel).
    pub relief: bool,
    /// Per-pixel extras of the realistic style (`renderer::Looks`); off, its shader lacks them.
    pub looks: bool,
}

impl Budgets {
    pub fn of(tier: Tier, class: GpuClass) -> Self {
        let mut b = match tier {
            Tier::Speed => Self {
                render_scale: 0.85,
                min_scale: 0.5,
                samples: 1,
                shadow_px: 0,
                cascades: 1,
                ao: AoMode::Off,
                tol_px: 1.5,
                moving_scale: 6.0,
                edges_moving: false,
                draw_distance: 0.6,
                target_ms: 16.7,
                textures: false,
                still_fx: false,
                relief: false,
                looks: false,
            },
            Tier::Lite => Self {
                render_scale: 1.0,
                min_scale: 0.5,
                samples: 1,
                shadow_px: 1024,
                cascades: 1,
                ao: AoMode::Low,
                tol_px: 1.0,
                moving_scale: 4.5,
                edges_moving: false,
                draw_distance: 0.6,
                target_ms: 20.0,
                textures: true,
                still_fx: true,
                relief: false,
                looks: false,
            },
            Tier::Balanced => Self {
                render_scale: 1.0,
                min_scale: 0.6,
                samples: 4,
                shadow_px: 1024,
                cascades: 2,
                ao: AoMode::Low,
                tol_px: 0.5,
                moving_scale: 3.0,
                edges_moving: true,
                draw_distance: 0.0,
                target_ms: 20.0,
                textures: true,
                still_fx: false,
                relief: true,
                looks: true,
            },
            Tier::Quality => Self {
                render_scale: 1.0,
                min_scale: 0.7,
                samples: 4,
                shadow_px: 2048,
                cascades: 3,
                ao: AoMode::Ultra,
                tol_px: 0.25,
                moving_scale: 2.0,
                edges_moving: true,
                draw_distance: 0.0,
                target_ms: 33.0,
                textures: true,
                still_fx: false,
                relief: true,
                looks: true,
            },
        };
        // a CPU rasterizer pays per pixel: stay usable rather than sharp
        if class == GpuClass::Cpu && tier == Tier::Speed {
            b.render_scale = 0.75;
            b.min_scale = 0.4;
            b.target_ms = 33.0;
        }
        b
    }
}

/// What the adapter reports. `system_ram_mb` is 0 when unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdapterFacts {
    pub class: GpuClass,
    pub gl: bool,
    pub max_texture: u32,
    pub system_ram_mb: u64,
}

impl Default for AdapterFacts {
    fn default() -> Self {
        Self {
            class: GpuClass::Integrated,
            gl: false,
            max_texture: 8192,
            system_ram_mb: 0,
        }
    }
}

/// Probe cost at or under this (ms per megapixel) can hold Maximum quality.
pub const PROBE_QUALITY_MS: f32 = 1.2;
/// Probe cost at or under this can hold Balanced.
pub const PROBE_BALANCED_MS: f32 = 4.0;
/// Probe cost at or under this can hold Lite; slower is Speed.
pub const PROBE_LITE_MS: f32 = 8.0;
const LOW_RAM_MB: u64 = 6 * 1024;

/// `Auto`: the measured probe decides and the facts cap it. Without a probe, stay conservative.
pub fn pick_tier(f: &AdapterFacts, probe_ms_per_mpx: Option<f32>) -> Tier {
    if f.class == GpuClass::Cpu || f.max_texture < 4096 {
        return Tier::Speed;
    }
    let measured = match probe_ms_per_mpx.filter(|m| m.is_finite() && *m > 0.0) {
        Some(m) if m <= PROBE_QUALITY_MS => Tier::Quality,
        Some(m) if m <= PROBE_BALANCED_MS => Tier::Balanced,
        Some(m) if m <= PROBE_LITE_MS => Tier::Lite,
        Some(_) => Tier::Speed,
        None if f.class == GpuClass::Discrete => Tier::Balanced,
        // integrated graphics without a measurement: textures and light, but no per-frame shadows
        None => Tier::Lite,
    };
    let low_ram = f.system_ram_mb != 0 && f.system_ram_mb < LOW_RAM_MB;
    if f.gl || low_ram {
        measured.min(Tier::Balanced)
    } else {
        measured
    }
}

/// The tier for a level; `safe` is recovery after a driver crash and wins over the setting.
pub fn resolve(level: PerfLevel, f: &AdapterFacts, probe: Option<f32>, safe: bool) -> Tier {
    if safe {
        return Tier::Speed;
    }
    match level {
        PerfLevel::Auto => pick_tier(f, probe),
        PerfLevel::Speed => Tier::Speed,
        PerfLevel::Lite => Tier::Lite,
        PerfLevel::Balanced => Tier::Balanced,
        PerfLevel::Quality => Tier::Quality,
    }
}

/// One step of the motion ladder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rung {
    pub scale: f32,
    pub samples: u32,
    pub ao: bool,
    pub shadows_live: bool,
    pub materials: bool,
    pub edges: bool,
}

/// Full quality first; cheap losses before visible ones, render scale last.
pub fn ladder(b: &Budgets) -> Vec<Rung> {
    let mut r = Rung {
        scale: b.render_scale,
        samples: b.samples,
        ao: b.ao != AoMode::Off,
        shadows_live: b.shadow_px > 0,
        materials: true,
        edges: true,
    };
    let mut v = vec![r];
    let push = |r: Rung, v: &mut Vec<Rung>| {
        if v.last() != Some(&r) {
            v.push(r);
        }
    };
    r.ao = false;
    push(r, &mut v);
    r.shadows_live = false;
    r.materials = false;
    push(r, &mut v);
    r.edges = false;
    push(r, &mut v);
    for f in [0.85, 0.7, 0.6, 0.5, 0.4] {
        let s = b.render_scale * f;
        if s >= b.min_scale - 1e-4 {
            r.scale = s;
            r.samples = 1;
            push(r, &mut v);
        }
    }
    v
}

/// Idle time before quality comes back.
pub const REST_MS: f32 = 150.0;
const EMA: f32 = 0.25;
const DOWN_AT: f32 = 1.1;
const UP_AT: f32 = 0.6;
const DOWN_FRAMES: u32 = 8;
/// This many frames in a row at twice the target lower without waiting for the average.
const SLOW_STREAK: u32 = 3;
const UP_FRAMES: u32 = 30;
const MIN_HOLD: u32 = 4;
/// A frame interval of a display showing every refresh: how much room is left cannot be seen.
const DISPLAY_MS: f32 = 17.2;
/// Each failed try of a higher rung doubles the wait for the next one, up to this many times.
const MAX_BACKOFF: u32 = 4;

/// Holds the frame-time target during navigation and restores everything after it.
#[derive(Clone, Debug)]
pub struct Adaptive {
    budgets: Budgets,
    rungs: Vec<Rung>,
    rung: usize,
    last_rung: usize,
    ema: f32,
    over: u32,
    under: u32,
    /// Frames in a row that held the display rate.
    held: u32,
    streak: u32,
    /// The last change went up: going down again means that rung does not fit.
    climbed: bool,
    backoff: u32,
    hold: u32,
    idle_ms: f32,
    moving: bool,
    lowered: u64,
}

impl Adaptive {
    pub fn new(budgets: Budgets) -> Self {
        Self {
            budgets,
            rungs: ladder(&budgets),
            rung: 0,
            last_rung: 0,
            ema: 0.0,
            over: 0,
            under: 0,
            held: 0,
            streak: 0,
            climbed: false,
            backoff: 0,
            hold: 0,
            idle_ms: 0.0,
            moving: false,
            lowered: 0,
        }
    }

    pub fn budgets(&self) -> &Budgets {
        &self.budgets
    }

    /// New budgets start from full quality; equal ones keep the current state.
    pub fn set_budgets(&mut self, b: Budgets) {
        if self.budgets != b {
            let lowered = self.lowered;
            *self = Self::new(b);
            self.lowered = lowered;
        }
    }

    pub fn current(&self) -> Rung {
        self.rungs[self.rung]
    }

    /// Below full quality: a later frame must come to restore it.
    pub fn needs_repaint(&self) -> bool {
        self.rung > 0
    }

    /// Grows each time the controller lowers quality (for the status note).
    pub fn lowered_count(&self) -> u64 {
        self.lowered
    }

    /// One frame: `ms` since the previous one, `moving` is camera motion in this frame.
    pub fn frame(&mut self, ms: f32, moving: bool) -> Rung {
        if !moving {
            if self.moving {
                self.moving = false;
                self.last_rung = self.rung;
            }
            self.idle_ms += ms.clamp(0.0, 1000.0);
            if self.idle_ms >= REST_MS {
                self.rung = 0;
            }
            return self.current();
        }
        self.idle_ms = 0.0;
        if !self.moving {
            // this frame's time includes the idle before it: not a measurement
            self.moving = true;
            // a rung that did not fit is not tried again by every new gesture
            let start = self.last_rung.saturating_sub(usize::from(self.backoff == 0));
            self.climbed = start < self.last_rung;
            self.rung = self.rung.max(start);
            self.ema = 0.0;
            self.over = 0;
            self.streak = 0;
            self.hold = 0;
            return self.current();
        }
        if !ms.is_finite() || ms < 1.0 {
            return self.current();
        }
        let target = self.budgets.target_ms;
        // one long frame (an upload, another program) must not weigh like many slow ones
        let s = ms.min(2.0 * target);
        self.ema = if self.ema == 0.0 {
            s
        } else {
            self.ema + (s - self.ema) * EMA
        };
        self.hold = self.hold.saturating_add(1);
        // not reset by one frame on time: a mix of one and two refreshes is slow too
        let slow = self.ema > target * DOWN_AT;
        self.over = if slow { self.over + 1 } else { self.over.saturating_sub(1) };
        self.streak = if ms >= 2.0 * target { self.streak + 1 } else { 0 };
        self.under = if self.ema < target * UP_AT {
            self.under + 1
        } else {
            0
        };
        // counted across gestures: short drags would otherwise never add up
        if self.ema <= DISPLAY_MS.min(target * 1.05) {
            self.held += 1;
        } else if slow {
            self.held = 0;
        }
        // a rung tried and held counts for one failed try less
        if self.climbed && self.hold >= UP_FRAMES && self.over == 0 {
            self.climbed = false;
            self.backoff = self.backoff.saturating_sub(1);
        }
        let top = self.rungs.len() - 1;
        let down = self.over >= DOWN_FRAMES || self.streak >= SLOW_STREAK;
        let up = self.under >= UP_FRAMES << self.backoff || self.held >= (2 * UP_FRAMES) << self.backoff;
        if down && self.hold >= MIN_HOLD && self.rung < top {
            if std::mem::take(&mut self.climbed) {
                self.backoff = (self.backoff + 1).min(MAX_BACKOFF);
            }
            self.rung += 1;
            self.lowered += 1;
            (self.over, self.streak, self.under, self.held, self.hold) = (0, 0, 0, 0, 0);
        } else if up && self.rung > 0 {
            self.rung -= 1;
            self.climbed = true;
            (self.under, self.held, self.hold) = (0, 0, 0);
        }
        self.current()
    }
}

/// Everything the renderer needs for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameFx {
    pub scale: f32,
    pub samples: u32,
    pub shadow_px: u32,
    /// Sun shadow cascades in one atlas, `shadow_px` square each; 1 keeps the single map.
    pub cascades: u32,
    pub shadows_live: bool,
    /// The shadow map is sampled this frame.
    pub shadows: bool,
    /// Image relief on realistic faces; off keeps one texture sample per pixel.
    pub relief: bool,
    /// Per-pixel extras of the realistic style; off, its shader is compiled without them.
    pub looks: bool,
    /// Occlusion this frame, and the mode its targets are allocated for: dropping it during
    /// motion must not reallocate.
    pub ao: AoMode,
    pub ao_alloc: AoMode,
    /// Crease edges of chunks that are not selected.
    pub edges: bool,
    /// Depth-jump silhouette in the composite.
    pub contour: bool,
    /// Element and plane cues of the pre-pass in the composite (needs `contour`).
    pub id_edges: bool,
    pub realistic: bool,
    /// Image textures on realistic faces (flat colours when false).
    pub textures: bool,
    pub materials: bool,
    pub tol_px: f32,
    pub moving_scale: f32,
    pub draw_distance: f32,
    /// Sway of foliage, m at 10 m above the base; 0 keeps it still (headless and report shots).
    pub wind: f32,
    /// Samples a still realistic frame gathers (`accum`); 1 draws it once, as the other styles.
    pub accum: u32,
    /// Glow around HDR highlights of the realistic style.
    pub bloom: bool,
    /// Screen-space reflections of the realistic style (accumulation path, later samples).
    pub reflections: bool,
    /// A moving realistic frame also mirrors the model, from the frame before it (`reflections` must be on).
    pub live_ssr: bool,
    /// Glass is mixed independently of its draw order (`oit.rs`) instead of in order.
    pub oit: bool,
}

/// Shadow map of a still shaded frame on a level that has no shadow budget.
pub const STILL_SUN_PX: u32 = 1024;

impl FrameFx {
    /// The look of the older `Quality` setting, for callers without a level (headless reports).
    pub fn from_quality(q: crate::renderer::Quality) -> Self {
        use crate::renderer::Quality;
        let d = crate::perf::PerfConfig::default();
        Self {
            scale: 1.0,
            samples: 4,
            shadow_px: match q {
                Quality::Off => 0,
                Quality::Medium => 1024,
                Quality::High => 2048,
            },
            cascades: match q {
                Quality::Off => 1,
                Quality::Medium => 2,
                Quality::High => 3,
            },
            shadows_live: true,
            shadows: true,
            relief: true,
            looks: true,
            ao: if q == Quality::High {
                AoMode::High
            } else {
                AoMode::Off
            },
            ao_alloc: AoMode::High,
            edges: true,
            contour: true,
            id_edges: true,
            realistic: false,
            textures: false,
            materials: true,
            tol_px: d.tol_px,
            moving_scale: d.moving_scale,
            draw_distance: 0.0,
            wind: 0.0,
            accum: 1,
            bloom: false,
            reflections: true,
            live_ssr: false,
            oit: q != Quality::Off,
        }
    }

    /// A shaded view at rest stands on the ground: the still frame of a level without a shadow
    /// budget takes one small sun shadow map, so the model never floats; motion stays as light.
    pub fn with_still_sun(mut self, moving: bool, effects: bool) -> Self {
        if !effects || self.realistic || self.shadow_px > 0 {
            return self;
        }
        self.shadow_px = STILL_SUN_PX;
        (self.shadows, self.shadows_live) = (!moving, !moving);
        self
    }

    /// A realistic picture is worth its light whatever the level: the still frame always takes the
    /// sun's shadow (one map), occlusion and material images. In motion a level that has no
    /// shadow budget stays as light as before, images aside.
    pub fn with_full_still(mut self, moving: bool) -> Self {
        if !self.realistic {
            return self;
        }
        self.textures = true;
        let bare = self.shadow_px == 0;
        if bare {
            self.shadow_px = 2048;
        }
        if self.ao_alloc == AoMode::Off {
            self.ao_alloc = AoMode::Low;
        }
        if moving {
            self.shadows &= !bare;
            self.shadows_live &= !bare;
        } else {
            (self.shadows, self.shadows_live, self.materials) = (true, true, true);
            self.ao = self.ao_alloc;
        }
        self
    }

    /// Internal target size for a window-sized view.
    pub fn scaled(&self, full: (u32, u32)) -> (u32, u32) {
        let s = self.scale.clamp(0.1, 1.0);
        (
            ((full.0 as f32 * s).round() as u32).max(1),
            ((full.1 as f32 * s).round() as u32).max(1),
        )
    }
}

/// Line-only styles stay readable: scale never drops under this.
const LINE_STYLE_MIN_SCALE: f32 = 0.75;

impl FrameFx {
    /// A line style is nothing but edges: a view setting that takes edges off leaves them there.
    pub fn keep_lines(mut self, style: VisualStyle) -> Self {
        if matches!(style, VisualStyle::Wireframe | VisualStyle::HiddenLine) {
            (self.edges, self.contour, self.id_edges) = (true, true, true);
        }
        self
    }
}

/// Frame settings from the style, the level's budgets, the controller's rung and fallback limits.
pub fn frame_fx(style: VisualStyle, b: &Budgets, r: &Rung, lim: &Limits, moving: bool) -> FrameFx {
    let lines = matches!(style, VisualStyle::Wireframe | VisualStyle::HiddenLine);
    let scale = if lines {
        r.scale.max(LINE_STYLE_MIN_SCALE.min(b.render_scale))
    } else {
        r.scale
    };
    let edges_now = r.edges && (b.edges_moving || !moving);
    let ao_alloc = if lim.ao { b.ao } else { AoMode::Off };
    let still_only = b.still_fx && moving;
    FrameFx {
        scale: scale.min(lim.max_scale),
        samples: r.samples.min(lim.max_samples).max(1),
        shadow_px: b.shadow_px.min(lim.max_shadow),
        cascades: b.cascades.clamp(1, lim.max_cascades.max(1)),
        shadows_live: r.shadows_live && !still_only,
        shadows: !still_only,
        relief: b.relief,
        looks: b.looks,
        ao: if r.ao && !still_only { ao_alloc } else { AoMode::Off },
        ao_alloc,
        edges: style.has_edges() && (lines || edges_now),
        contour: style.has_edges(),
        // not tied to the rung: the joints must not come and go with the motion level
        id_edges: style.has_edges(),
        realistic: style == VisualStyle::Realistic && lim.realistic,
        textures: style == VisualStyle::Realistic && lim.realistic && b.textures,
        materials: r.materials,
        tol_px: b.tol_px,
        moving_scale: b.moving_scale,
        draw_distance: b.draw_distance,
        wind: 0.0,
        accum: if style == VisualStyle::Realistic { crate::accum::ACCUM_FRAMES } else { 1 },
        // glow from Balanced up, moving and at rest alike: a still-only glow would flash on stop.
        // A moving frame mirrors the model from the frame before it at Quality only
        bloom: style == VisualStyle::Realistic && b.looks,
        reflections: style == VisualStyle::Realistic,
        live_ssr: style == VisualStyle::Realistic && moving && b.ao == AoMode::Ultra,
        // Balanced and up; safe graphics runs as Speed
        oit: b.looks,
    }
}

/// Sway of the crowns in the window, m at 10 m above the base.
pub const WIND_SWAY: f32 = 0.06;

/// What failures left available. Starts open; only ever narrows for a device's lifetime.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub max_samples: u32,
    pub max_scale: f32,
    pub max_shadow: u32,
    /// Most sun shadow cascades: 3, 2 on WebGL2 (atlas width within its texture limit).
    pub max_cascades: u32,
    pub ao: bool,
    pub realistic: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_samples: 4,
            max_scale: 1.0,
            max_shadow: 4096,
            max_cascades: crate::cascades::MAX_CASCADES as u32,
            ao: true,
            realistic: true,
        }
    }
}

impl Limits {
    /// A frame's settings within what is still available.
    pub fn apply(&self, mut fx: FrameFx) -> FrameFx {
        fx.scale = fx.scale.min(self.max_scale);
        fx.samples = fx.samples.min(self.max_samples).max(1);
        fx.shadow_px = fx.shadow_px.min(self.max_shadow);
        fx.cascades = fx.cascades.clamp(1, self.max_cascades.max(1));
        if !self.ao {
            fx.ao = AoMode::Off;
            fx.ao_alloc = AoMode::Off;
        }
        fx.realistic = fx.realistic && self.realistic;
        fx.textures = fx.textures && fx.realistic;
        fx
    }

    /// Target allocation failed: give up one thing; false means nothing is left to give up.
    pub fn on_out_of_memory(&mut self, used_shadow: u32) -> bool {
        if self.max_samples > 1 {
            self.max_samples = 1;
        } else if used_shadow > 1024 {
            self.max_shadow = 1024;
        } else if used_shadow > 0 {
            self.max_shadow = 0;
        } else if self.ao {
            self.ao = false;
        } else if self.max_scale > 0.36 {
            self.max_scale *= 0.7;
        } else {
            return false;
        }
        true
    }
}

/// Renderer state the UI reports. `usable` false means nothing can be drawn on this device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Health {
    pub usable: bool,
    pub realistic_failed: bool,
    /// The texture array was refused (memory or limits): flat colours.
    pub textures_failed: bool,
    pub effects_failed: bool,
    pub out_of_memory: bool,
}

impl Default for Health {
    fn default() -> Self {
        Self {
            usable: true,
            realistic_failed: false,
            textures_failed: false,
            effects_failed: false,
            out_of_memory: false,
        }
    }
}

/// Resting frame limit of the measurement tool, ms.
pub const BENCH_REST_MS: f64 = 250.0;

/// The budgets the measurement tool checks.
pub fn bench_pass(b: &Budgets, moving_p95: f64, still_p95: f64) -> bool {
    moving_p95 <= f64::from(b.target_ms) && still_p95 <= BENCH_REST_MS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::Quality;

    fn facts(class: GpuClass) -> AdapterFacts {
        AdapterFacts {
            class,
            gl: false,
            max_texture: 16384,
            system_ram_mb: 32 * 1024,
        }
    }

    #[test]
    fn level_keys_round_trip_and_legacy_maps() {
        for l in PerfLevel::ALL {
            assert_eq!(PerfLevel::parse(l.key()), Some(l));
        }
        assert_eq!(PerfLevel::parse("ultra"), None);
        assert_eq!(PerfLevel::from_legacy("off"), PerfLevel::Speed);
        assert_eq!(PerfLevel::from_legacy("medium"), PerfLevel::Balanced);
        assert_eq!(PerfLevel::from_legacy("high"), PerfLevel::Quality);
        assert_eq!(PerfLevel::from_legacy("on"), PerfLevel::Quality);
        assert_eq!(PerfLevel::from_legacy("auto"), PerfLevel::Auto);
    }

    #[test]
    fn a_still_realistic_frame_takes_the_light_a_weak_level_has_no_budget_for() {
        let bare = FrameFx {
            realistic: true,
            shadow_px: 0,
            shadows: false,
            shadows_live: false,
            ao: AoMode::Off,
            ao_alloc: AoMode::Off,
            textures: false,
            ..FrameFx::from_quality(Quality::High)
        };
        let still = bare.with_full_still(false);
        assert!(still.shadows && still.shadow_px > 0 && still.textures);
        assert!(still.ao != AoMode::Off);
        let moving = bare.with_full_still(true);
        assert!(!moving.shadows && !moving.shadows_live, "motion stays as light as before");
        assert!(moving.ao == AoMode::Off);
        // the targets stay allocated, so stopping does not rebuild them
        assert_eq!(moving.shadow_px, still.shadow_px);
        assert!(moving.ao_alloc == still.ao_alloc);
        let plain = FrameFx { realistic: false, ..bare }.with_full_still(false);
        assert!(!plain.shadows && plain.shadow_px == 0 && !plain.textures, "other styles are untouched");
    }

    #[test]
    fn a_still_shaded_frame_on_a_weak_level_casts_the_sun_shadow() {
        let bare = FrameFx {
            realistic: false,
            shadow_px: 0,
            shadows: false,
            shadows_live: false,
            ..FrameFx::from_quality(Quality::High)
        };
        let still = bare.with_still_sun(false, true);
        assert!(still.shadows && still.shadow_px == STILL_SUN_PX, "the model stands on its shadow");
        let moving = bare.with_still_sun(true, true);
        assert!(!moving.shadows && !moving.shadows_live, "motion stays as light as before");
        assert_eq!(moving.shadow_px, still.shadow_px, "stopping does not reallocate the map");
        let lines = bare.with_still_sun(false, false);
        assert!(!lines.shadows && lines.shadow_px == 0, "hidden lines and wireframe stay flat");
        let rich = FrameFx { shadow_px: 2048, ..bare }.with_still_sun(false, true);
        assert_eq!(rich.shadow_px, 2048, "a level with a budget keeps its own map");
    }

    #[test]
    fn tier_comes_from_the_measurement_not_the_type() {
        let i = facts(GpuClass::Integrated);
        let d = facts(GpuClass::Discrete);
        assert_eq!(pick_tier(&i, Some(0.8)), Tier::Quality);
        assert_eq!(pick_tier(&d, Some(9.0)), Tier::Speed);
        assert_eq!(pick_tier(&d, Some(2.0)), Tier::Balanced);
    }

    #[test]
    fn tier_caps_and_missing_probe() {
        assert_eq!(pick_tier(&facts(GpuClass::Cpu), Some(0.1)), Tier::Speed);
        let mut f = facts(GpuClass::Discrete);
        assert_eq!(pick_tier(&f, None), Tier::Balanced);
        assert_eq!(pick_tier(&facts(GpuClass::Integrated), None), Tier::Lite);
        assert_eq!(pick_tier(&f, Some(f32::NAN)), Tier::Balanced);
        f.gl = true;
        assert_eq!(pick_tier(&f, Some(0.5)), Tier::Balanced);
        f.gl = false;
        f.system_ram_mb = 4096;
        assert_eq!(pick_tier(&f, Some(0.5)), Tier::Balanced);
        f.system_ram_mb = 0;
        assert_eq!(pick_tier(&f, Some(0.5)), Tier::Quality);
        f.max_texture = 2048;
        assert_eq!(pick_tier(&f, Some(0.5)), Tier::Speed);
    }

    #[test]
    fn safe_start_wins_over_any_level() {
        let f = facts(GpuClass::Discrete);
        for l in PerfLevel::ALL {
            assert_eq!(resolve(l, &f, Some(0.1), true), Tier::Speed);
        }
        assert_eq!(resolve(PerfLevel::Quality, &f, None, false), Tier::Quality);
    }

    #[test]
    fn software_budgets_are_lighter_and_levels_are_ordered() {
        let cpu = Budgets::of(Tier::Speed, GpuClass::Cpu);
        let int = Budgets::of(Tier::Speed, GpuClass::Integrated);
        assert!(cpu.render_scale < int.render_scale && cpu.target_ms > int.target_ms);
        let (b, q) = (
            Budgets::of(Tier::Balanced, GpuClass::Discrete),
            Budgets::of(Tier::Quality, GpuClass::Discrete),
        );
        assert!(int.shadow_px < b.shadow_px && b.shadow_px < q.shadow_px);
        assert!(int.ao < b.ao && b.ao < q.ao);
        assert!(int.samples == 1 && q.samples == 4);
    }

    #[test]
    fn ladder_starts_full_ends_low_and_respects_the_floor() {
        for t in [Tier::Speed, Tier::Lite, Tier::Balanced, Tier::Quality] {
            let b = Budgets::of(t, GpuClass::Discrete);
            let l = ladder(&b);
            assert_eq!(l[0].scale, b.render_scale);
            assert_eq!(l[0].samples, b.samples);
            let last = l[l.len() - 1];
            assert!(last.scale >= b.min_scale - 1e-3 && last.scale < b.render_scale);
            assert!(!last.ao && !last.edges && last.samples == 1);
            assert!(l
                .windows(2)
                .all(|w| w[0] != w[1] && w[1].scale <= w[0].scale));
        }
    }

    fn run(a: &mut Adaptive, ms: f32, n: usize) -> Rung {
        let mut r = a.current();
        for _ in 0..n {
            r = a.frame(ms, true);
        }
        r
    }

    #[test]
    fn slow_frames_lower_and_rest_restores_at_once() {
        let b = Budgets::of(Tier::Balanced, GpuClass::Discrete);
        let mut a = Adaptive::new(b);
        let full = a.current();
        assert!(!a.needs_repaint());
        let low = run(&mut a, 60.0, 80);
        assert!(low.scale < full.scale, "reached scale steps: {low:?}");
        assert!(a.lowered_count() > 0 && a.needs_repaint());
        // a short pause in a drag does not pop
        assert_eq!(a.frame(50.0, false), low);
        assert_eq!(a.frame(120.0, false), full);
        assert!(!a.needs_repaint());
    }

    #[test]
    fn fast_frames_never_lower_and_vsync_is_not_slow() {
        let mut a = Adaptive::new(Budgets::of(Tier::Speed, GpuClass::Discrete));
        let full = a.current();
        assert_eq!(run(&mut a, 16.7, 300), full);
        assert_eq!(a.lowered_count(), 0);
    }

    #[test]
    fn first_frame_after_idle_is_not_measured() {
        let mut a = Adaptive::new(Budgets::of(Tier::Balanced, GpuClass::Discrete));
        let full = a.current();
        a.frame(16.0, false);
        assert_eq!(a.frame(5000.0, true), full);
        assert_eq!(a.frame(16.0, true), full);
    }

    #[test]
    fn no_oscillation_and_recovery_while_moving() {
        let b = Budgets::of(Tier::Balanced, GpuClass::Discrete);
        let mut a = Adaptive::new(b);
        run(&mut a, 30.0, 30);
        let lowered = a.lowered_count();
        // inside the band between the thresholds nothing changes
        let mid = b.target_ms * 0.9;
        let held = run(&mut a, mid, 30);
        let c = a.lowered_count();
        assert_eq!(run(&mut a, mid, 200), held);
        assert_eq!(a.lowered_count(), c);
        assert!(lowered > 0);
        // clearly fast: climbs back rung by rung
        let top = run(&mut a, 5.0, 2000);
        assert_eq!(top, ladder(&b)[0]);
    }

    #[test]
    fn a_single_long_frame_never_lowers() {
        let mut a = Adaptive::new(Budgets::of(Tier::Balanced, GpuClass::Discrete));
        let full = a.current();
        for _ in 0..5 {
            run(&mut a, 16.7, 20);
            run(&mut a, 200.0, 2);
        }
        assert_eq!(run(&mut a, 16.7, 20), full);
        assert_eq!(a.lowered_count(), 0);
    }

    #[test]
    fn a_slow_machine_goes_down_one_rung_at_a_time() {
        let b = Budgets::of(Tier::Balanced, GpuClass::Discrete);
        let l = ladder(&b);
        let mut a = Adaptive::new(b);
        let mut at = 0;
        for _ in 0..200 {
            let r = a.frame(150.0, true);
            let now = l.iter().position(|x| *x == r).unwrap();
            assert!(now == at || now == at + 1, "{at} -> {now}");
            at = now;
        }
        assert_eq!(at, l.len() - 1);
    }

    #[test]
    fn the_display_rate_climbs_back_and_a_failed_try_waits_longer() {
        let b = Budgets::of(Tier::Balanced, GpuClass::Discrete);
        let mut a = Adaptive::new(b);
        run(&mut a, 30.0, 12);
        assert_eq!(a.lowered_count(), 1);
        // frames until the next step up at the pace of a 60 Hz display
        let climb = |a: &mut Adaptive| {
            let was = a.current();
            (1..2000).find(|_| a.frame(16.7, true) != was).expect("never climbs back")
        };
        let first = climb(&mut a);
        assert_eq!(a.current(), ladder(&b)[0]);
        run(&mut a, 30.0, 12);
        assert_eq!(a.lowered_count(), 2);
        let second = climb(&mut a);
        assert!(second > first + first / 2, "{first} then {second}");
        // the try that holds is forgiven
        run(&mut a, 16.7, 40);
        run(&mut a, 30.0, 12);
        assert_eq!(a.lowered_count(), 3);
        let third = climb(&mut a);
        assert!(third < second, "{second} then {third}");
    }

    #[test]
    fn a_mix_of_one_and_two_refreshes_is_slow() {
        let mut a = Adaptive::new(Budgets::of(Tier::Balanced, GpuClass::Discrete));
        for _ in 0..40 {
            run(&mut a, 16.7, 2);
            run(&mut a, 33.3, 1);
        }
        assert!(a.lowered_count() > 0);
    }

    #[test]
    fn next_motion_resumes_one_rung_lower() {
        let b = Budgets::of(Tier::Balanced, GpuClass::Discrete);
        let l = ladder(&b);
        let mut a = Adaptive::new(b);
        let low = run(&mut a, 200.0, 200);
        let i = l.iter().position(|r| *r == low).unwrap();
        a.frame(16.0, false);
        a.frame(200.0, false);
        assert_eq!(a.current(), l[0]);
        assert_eq!(a.frame(16.0, true), l[i - 1]);
    }

    #[test]
    fn budgets_change_resets_only_when_different() {
        let b = Budgets::of(Tier::Balanced, GpuClass::Discrete);
        let mut a = Adaptive::new(b);
        let low = run(&mut a, 200.0, 50);
        a.set_budgets(b);
        assert_eq!(a.current(), low);
        a.set_budgets(Budgets::of(Tier::Speed, GpuClass::Discrete));
        assert_eq!(a.current(), ladder(a.budgets())[0]);
        assert!(a.lowered_count() > 0);
    }

    #[test]
    fn style_decides_edges_and_line_styles_keep_them() {
        let b = Budgets::of(Tier::Speed, GpuClass::Discrete);
        let top = ladder(&b)[0];
        let lim = Limits::default();
        assert!(!frame_fx(VisualStyle::Shaded, &b, &top, &lim, false).id_edges);
        assert!(frame_fx(VisualStyle::ShadedEdges, &b, &top, &lim, false).id_edges);
        for r in ladder(&b) {
            assert!(frame_fx(VisualStyle::ShadedEdges, &b, &r, &lim, true).id_edges, "{r:?}");
        }
        assert!(!frame_fx(VisualStyle::Shaded, &b, &top, &lim, false).edges);
        assert!(frame_fx(VisualStyle::ShadedEdges, &b, &top, &lim, false).edges);
        assert!(!frame_fx(VisualStyle::ShadedEdges, &b, &top, &lim, true).edges);
        for s in [VisualStyle::Wireframe, VisualStyle::HiddenLine] {
            let f = frame_fx(s, &b, ladder(&b).last().unwrap(), &lim, true);
            assert!(f.edges, "{s:?} is nothing but edges");
            let mut off = f;
            (off.edges, off.contour, off.id_edges) = (false, false, false);
            assert_eq!(off.keep_lines(s), f);
            assert_eq!(off.keep_lines(VisualStyle::Shaded), off);
            assert!(f.scale >= 0.75);
        }
    }

    #[test]
    fn realistic_falls_back_and_limits_apply() {
        let b = Budgets::of(Tier::Quality, GpuClass::Discrete);
        let r = ladder(&b)[0];
        let mut lim = Limits::default();
        assert!(frame_fx(VisualStyle::Realistic, &b, &r, &lim, false).realistic);
        lim.realistic = false;
        lim.max_samples = 1;
        lim.max_shadow = 1024;
        lim.ao = false;
        let f = frame_fx(VisualStyle::Realistic, &b, &r, &lim, false);
        assert!(!f.realistic);
        assert_eq!((f.samples, f.shadow_px, f.ao), (1, 1024, AoMode::Off));
    }

    #[test]
    fn textures_follow_level_style_and_limits() {
        let r = |b: &Budgets| ladder(b)[0];
        let lim = Limits::default();
        let speed = Budgets::of(Tier::Speed, GpuClass::Integrated);
        let bal = Budgets::of(Tier::Balanced, GpuClass::Integrated);
        assert!(!frame_fx(VisualStyle::Realistic, &speed, &r(&speed), &lim, false).textures);
        assert!(frame_fx(VisualStyle::Realistic, &bal, &r(&bal), &lim, false).textures);
        assert!(!frame_fx(VisualStyle::Shaded, &bal, &r(&bal), &lim, false).textures);
        let off = Limits {
            realistic: false,
            ..lim
        };
        assert!(!frame_fx(VisualStyle::Realistic, &bal, &r(&bal), &off, false).textures);
        let mut f = frame_fx(VisualStyle::Realistic, &bal, &r(&bal), &lim, false);
        f.realistic = false;
        assert!(!off.apply(f).textures);
    }

    #[test]
    fn out_of_memory_gives_up_in_order_and_ends() {
        let mut l = Limits::default();
        assert!(l.on_out_of_memory(2048));
        assert_eq!(l.max_samples, 1);
        assert!(l.on_out_of_memory(2048));
        assert_eq!(l.max_shadow, 1024);
        assert!(l.on_out_of_memory(1024));
        assert_eq!(l.max_shadow, 0);
        assert!(l.on_out_of_memory(0));
        assert!(!l.ao);
        let mut n = 0;
        while l.on_out_of_memory(0) {
            n += 1;
            assert!(n < 20);
        }
        assert!(l.max_scale > 0.1);
    }

    #[test]
    fn cascades_follow_the_level_and_the_limits() {
        let r = |t| { let b = Budgets::of(t, GpuClass::Integrated); frame_fx(VisualStyle::Shaded, &b, &ladder(&b)[0], &Limits::default(), false).cascades };
        assert_eq!((r(Tier::Speed), r(Tier::Lite), r(Tier::Balanced), r(Tier::Quality)), (1, 1, 2, 3));
        let webgl = Limits { max_cascades: 2, max_shadow: 1024, ..Limits::default() };
        let b = Budgets::of(Tier::Quality, GpuClass::Discrete);
        let f = frame_fx(VisualStyle::Shaded, &b, &ladder(&b)[0], &webgl, false);
        assert_eq!((f.cascades, f.shadow_px), (2, 1024));
        let one = Limits { max_cascades: 0, ..Limits::default() };
        assert_eq!(one.apply(FrameFx::from_quality(Quality::High)).cascades, 1, "never zero");
    }

    #[test]
    fn legacy_quality_keeps_its_look_and_scale_rounds() {
        let f = FrameFx::from_quality(Quality::High);
        assert_eq!((f.scale, f.samples, f.shadow_px), (1.0, 4, 2048));
        assert_eq!(f.ao, AoMode::High);
        assert_eq!(FrameFx::from_quality(Quality::Medium).ao, AoMode::Off);
        assert_eq!(FrameFx::from_quality(Quality::Off).shadow_px, 0);
        assert_eq!(f.scaled((1920, 1080)), (1920, 1080));
        let half = FrameFx { scale: 0.5, ..f };
        assert_eq!(half.scaled((1, 3)), (1, 2));
    }

    #[test]
    fn lite_sits_between_speed_and_balanced_and_is_the_unmeasured_integrated_default() {
        assert!(Tier::Speed < Tier::Lite && Tier::Lite < Tier::Balanced);
        let at = |l| PerfLevel::ALL.iter().position(|x| *x == l).unwrap();
        assert!(at(PerfLevel::Speed) + 1 == at(PerfLevel::Lite) && at(PerfLevel::Lite) + 1 == at(PerfLevel::Balanced));
        let int = facts(GpuClass::Integrated);
        assert_eq!(resolve(PerfLevel::Lite, &int, None, false), Tier::Lite);
        assert_eq!(pick_tier(&int, None), Tier::Lite);
        assert_eq!(pick_tier(&int, Some(6.0)), Tier::Lite);
        assert_eq!(pick_tier(&int, Some(PROBE_LITE_MS + 1.0)), Tier::Speed);
        assert_eq!(pick_tier(&int, Some(2.0)), Tier::Balanced);
        assert_eq!(pick_tier(&facts(GpuClass::Discrete), None), Tier::Balanced);
        assert_eq!(pick_tier(&facts(GpuClass::Cpu), None), Tier::Speed);
        assert_eq!(resolve(PerfLevel::Lite, &int, None, true), Tier::Speed);
        let (s, l, b) = (
            Budgets::of(Tier::Speed, GpuClass::Integrated),
            Budgets::of(Tier::Lite, GpuClass::Integrated),
            Budgets::of(Tier::Balanced, GpuClass::Integrated),
        );
        assert!(!s.textures && l.textures && b.textures);
        assert!(s.shadow_px < l.shadow_px && l.shadow_px <= b.shadow_px);
        assert!(s.ao < l.ao && l.ao <= b.ao);
        assert!(l.samples == 1 && !l.relief && b.relief && l.still_fx && !b.still_fx);
        assert!(l.target_ms >= s.target_ms && l.target_ms <= b.target_ms);
    }

    #[test]
    fn lite_draws_shadows_and_occlusion_only_while_the_camera_is_still() {
        let lim = Limits::default();
        let lite = Budgets::of(Tier::Lite, GpuClass::Integrated);
        let top = ladder(&lite)[0];
        let still = frame_fx(VisualStyle::Realistic, &lite, &top, &lim, false);
        assert!(still.shadows && still.shadows_live && still.ao == AoMode::Low);
        let moving = frame_fx(VisualStyle::Realistic, &lite, &top, &lim, true);
        assert!(!moving.shadows && !moving.shadows_live && moving.ao == AoMode::Off);
        // the targets stay allocated: the return to a still view must not reallocate
        assert_eq!(moving.ao_alloc, still.ao_alloc);
        assert_eq!(moving.shadow_px, still.shadow_px);
        assert!(!moving.relief && !still.relief && still.textures && moving.textures);
        let bal = Budgets::of(Tier::Balanced, GpuClass::Integrated);
        let top = ladder(&bal)[0];
        let b = frame_fx(VisualStyle::Realistic, &bal, &top, &lim, true);
        assert!(b.shadows && b.shadows_live && b.ao == AoMode::Low && b.relief);
    }

    #[test]
    fn bench_budget_check() {
        let b = Budgets::of(Tier::Balanced, GpuClass::Discrete);
        assert!(bench_pass(&b, 20.0, 100.0));
        assert!(!bench_pass(&b, 20.1, 100.0));
        assert!(!bench_pass(&b, 10.0, 251.0));
    }

    #[test]
    fn order_independent_glass_starts_at_balanced_and_never_in_safe_graphics() {
        let on = |t: Tier| {
            let b = Budgets::of(t, GpuClass::Discrete);
            frame_fx(VisualStyle::Shaded, &b, &ladder(&b)[0], &Limits::default(), false).oit
        };
        assert_eq!([Tier::Speed, Tier::Lite, Tier::Balanced, Tier::Quality].map(on), [false, false, true, true]);
        let safe = resolve(PerfLevel::Quality, &facts(GpuClass::Discrete), Some(0.1), true);
        assert!(!on(safe));
    }

    /// Moving realistic frames: Low (Speed, Lite) none of the extras, Medium (Balanced) the glow,
    /// High (Quality) glow and mirrors. The glow is the same at rest; mirrors there come at every level.
    #[test]
    fn live_glow_and_mirrors_follow_the_level() {
        let lim = Limits::default();
        let fx = |t: Tier, moving: bool| {
            let b = Budgets::of(t, GpuClass::Discrete);
            frame_fx(VisualStyle::Realistic, &b, &ladder(&b)[0], &lim, moving)
        };
        let moving: Vec<(bool, bool)> = [Tier::Speed, Tier::Lite, Tier::Balanced, Tier::Quality]
            .map(|t| (fx(t, true).bloom, fx(t, true).live_ssr))
            .to_vec();
        assert_eq!(moving, [(false, false), (false, false), (true, false), (true, true)]);
        for t in [Tier::Speed, Tier::Lite, Tier::Balanced, Tier::Quality] {
            let f = fx(t, false);
            assert_eq!(f.bloom, fx(t, true).bloom, "{t:?}: stopping the camera does not change the glow");
            assert!(f.reflections && !f.live_ssr, "{t:?} at rest");
            assert!(fx(t, true).reflections, "{t:?}: the still frame's mirrors are not a live cost");
        }
        let shaded = {
            let b = Budgets::of(Tier::Quality, GpuClass::Discrete);
            frame_fx(VisualStyle::Shaded, &b, &ladder(&b)[0], &lim, true)
        };
        assert!(!shaded.bloom && !shaded.live_ssr, "only the realistic style has them");
    }
}
