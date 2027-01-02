// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mode shapes of the newest structural run in the 3D view: the block in the Design values
//! window (mode, play, amplitude) and the overlay that draws the analytical members displaced by
//! the chosen shape. Only the picture is scaled; nothing here is written to the project.

use crate::off_why::Why as _;
use std::collections::HashMap;
use std::sync::Arc;

use egui::{Color32, Pos2, Rect, Stroke};

use crate::units::{fmt_full, fmt_num_lang, fmt_percent_lang, parse_locale_number, DecimalMark, Lang};

/// Seconds of one swing in the animation, whatever the real period: 0.05 s or 3 s both read.
pub const SWING_S: f64 = 2.0;
const AMP_RANGE: std::ops::RangeInclusive<f64> = 0.05..=5.0;

/// The `modes` blob of a run with the mode facts of its stats.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shapes {
    pub run: i64,
    /// Node keys of the analytical model, one row per key.
    pub keys: Vec<String>,
    pub periods: Vec<f64>,
    /// Participating mass ratio X, Y, Z per mode (from the run stats; zeros when absent).
    pub ratios: Vec<[f64; 3]>,
    /// What the run leaves out and why it is suspect.
    pub notes: Vec<ddc_model::RunNote>,
    /// set, row, col (ux uy uz rx ry rz).
    data: Vec<f64>,
}

impl Shapes {
    /// Reads the blob (`DDCB`, u32 version 1, u32 header length, JSON header, f64 LE data).
    pub fn parse(run: i64, b: &[u8], stats: &serde_json::Value) -> Option<Shapes> {
        if b.len() < 12 || &b[..4] != b"DDCB" || u32::from_le_bytes(b[4..8].try_into().ok()?) != 1 {
            return None;
        }
        let hl = u32::from_le_bytes(b[8..12].try_into().ok()?) as usize;
        let body = b.get(12 + hl..)?;
        let h: serde_json::Value = serde_json::from_slice(b.get(12..12 + hl)?).ok()?;
        if body.len() % 8 != 0 || h["cols"].as_array().map(Vec::len) != Some(6) {
            return None;
        }
        let keys: Vec<String> = h["rows"].as_array()?.iter().map(|k| k.as_str().unwrap_or("").to_string()).collect();
        let periods: Vec<f64> = h["periods"].as_array()?.iter().map(|p| p.as_f64().unwrap_or(0.0)).collect();
        let data: Vec<f64> = body.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap_or([0; 8]))).collect();
        if periods.is_empty() || data.len() != periods.len() * keys.len() * 6 {
            return None;
        }
        let modes = stats["modal"]["modes"].as_array();
        let ratios = (0..periods.len())
            .map(|i| {
                let r = modes.and_then(|m| m.get(i)).map(|m| &m["ratio"]);
                std::array::from_fn(|d| r.and_then(|r| r[d].as_f64()).unwrap_or(0.0))
            })
            .collect();
        Some(Shapes { run, keys, periods, ratios, notes: vec![], data })
    }

    pub fn count(&self) -> usize {
        self.periods.len()
    }

    fn trans(&self, set: usize, row: usize) -> [f64; 3] {
        let at = (set * self.keys.len() + row) * 6;
        [self.data[at], self.data[at + 1], self.data[at + 2]]
    }

    /// Largest translation of a mode: the shape is drawn so that this one is the amplitude.
    pub fn peak(&self, set: usize) -> f64 {
        (0..self.keys.len())
            .map(|r| self.trans(set, r))
            .map(|t| (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt())
            .fold(0.0, f64::max)
    }
}

/// The real period scaled by a power of ten so one swing lasts 1 to 10 s on screen:
/// (shown period, speed against reality). A period that is not positive swings in [`SWING_S`].
pub fn playback(period: f64) -> (f64, f64) {
    if !(period > 0.0 && period.is_finite()) {
        return (SWING_S, 1.0);
    }
    let k = (1.0 / period).log10().ceil() as i32;
    let rate = 10f64.powi(-k);
    (period / rate, rate)
}

/// "x0.1": the speed of the animation against the real motion.
pub fn rate_text(rate: f64, lang: Lang) -> String {
    format!("\u{00d7}{}", fmt_full(rate, DecimalMark::for_lang(lang)))
}

/// The swing factor at time `t` for a shown period `shown`; with reduced motion, or when
/// paused, the still extreme (1).
pub fn phase(t: f64, shown: f64, playing: bool, reduced: bool) -> f64 {
    match playing && !reduced && shown > 0.0 {
        true => (std::f64::consts::TAU * t / shown).sin(),
        false => 1.0,
    }
}

/// Nodes displaced by mode `set`, scaled so the largest translation is `amp` metres, times
/// `phase`. A node the run did not have (the model changed since) stays where it is.
pub fn displaced(nodes: &[[f64; 3]], keys: &[String], s: &Shapes, set: usize, amp: f64, phase: f64) -> Vec<[f64; 3]> {
    let peak = if set < s.count() { s.peak(set) } else { 0.0 };
    if peak <= 0.0 || !peak.is_finite() {
        return nodes.to_vec();
    }
    let row: HashMap<&str, usize> = s.keys.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
    let f = amp * phase / peak;
    nodes
        .iter()
        .zip(keys)
        .map(|(p, k)| match row.get(k.as_str()) {
            Some(&r) => {
                let u = s.trans(set, r);
                [p[0] + f * u[0], p[1] + f * u[1], p[2] + f * u[2]]
            }
            None => *p,
        })
        .collect()
}

/// Session state of the block, read by the 3D overlay.
pub struct View {
    pub shapes: Option<Arc<Shapes>>,
    pub on: bool,
    pub mode: usize,
    pub playing: bool,
    pub amp: f64,
    pub reduced: bool,
    /// Pass in which the block was last drawn: the overlay lives only while the window is open.
    pub seen: u64,
    /// Mode (from 0) the next shown run opens on: `run_modal_analysis` names it.
    pub want: Option<usize>,
}

impl Default for View {
    fn default() -> Self {
        View { shapes: None, on: false, mode: 0, playing: true, amp: 0.5, reduced: false, seen: 0, want: None }
    }
}

thread_local! {
    static VIEW: std::cell::RefCell<View> = std::cell::RefCell::new(View::default());
}

pub fn with<R>(f: impl FnOnce(&mut View) -> R) -> R {
    VIEW.with(|v| f(&mut v.borrow_mut()))
}

/// The mode as people read it: T, f and the mass ratios.
pub fn mode_text(cat: &ddc_ui::i18n::Catalog, s: &Shapes, i: usize) -> String {
    let t = s.periods.get(i).copied().unwrap_or(0.0);
    let f = if t > 0.0 { 1.0 / t } else { 0.0 };
    let r = s.ratios.get(i).copied().unwrap_or_default();
    let [x, y, z] = r.map(|k| fmt_percent_lang(k * 100.0, cat.lang));
    // in Arabic the last percent sign would jump to the front of the figures
    let mass = ddc_ui::rtl::isolate_ltr_if(&format!("X {x}, Y {y}, Z {z}"), cat.lang.is_rtl());
    format!(
        "{} {}: T {} {}, f {} {}, {mass}",
        cat.t("calc.modal.mode"),
        i + 1,
        fmt_num_lang(t, 3, cat.lang),
        cat.t("calc.modal.unit.s"),
        fmt_num_lang(f, 2, cat.lang),
        cat.t("calc.modal.unit.hz"),
    )
}

/// Mode shown after a frame of the block: a new run opens on its first mode unless a mode is
/// wanted; the choice always stays within the run's modes.
pub fn pick_mode(fresh: bool, mode: usize, want: Option<usize>, count: usize) -> usize {
    let m = want.unwrap_or(if fresh { 0 } else { mode });
    m.min(count.saturating_sub(1))
}

/// Alpha of the rest outline: half seen, so the moving frame reads against where the building stands.
pub const STILL_ALPHA: u8 = 115;

/// Strokes of the rest outline and of the moving frame: the rest outline in the theme's ink
/// (dark on light paper, light on dark), the moving frame in the opaque selection accent.
pub fn styles(p: &crate::overlay::Palette) -> [Stroke; 2] {
    let (k, c) = (p.ink, p.selection);
    let still = Color32::from_rgba_unmultiplied(k.r(), k.g(), k.b(), STILL_ALPHA);
    [Stroke::new(2.0, still), Stroke::new(2.5, Color32::from_rgb(c.r(), c.g(), c.b()))]
}

/// What a reader has to know next to a stored run, in the language of `cat`.
pub fn notes_text(cat: &ddc_ui::i18n::Catalog, notes: &[ddc_model::RunNote]) -> Vec<String> {
    let label = |n: &String| crate::shell::panels::type_dialog::material_label(cat, cat.lang, n);
    let text = |n: &ddc_model::RunNote| {
        let names: Vec<String> = match n.key {
            "calc.modal.left_out" => n.names.iter().map(|k| cat.t(k).to_string()).collect(),
            _ => n.names.iter().map(label).collect(),
        };
        n.fill(&cat.t(n.key), &names, |t| fmt_num_lang(t, 1, cat.lang))
    };
    notes.iter().map(text).collect()
}

/// The block under the structural run's check: shown only when the run has mode shapes.
pub(crate) fn block(ui: &mut egui::Ui, cx: &crate::hvac_values::Cx, shapes: &Option<Arc<Shapes>>) {
    let Some(s) = shapes.clone() else {
        with(|v| v.shapes = None);
        return;
    };
    let (cat, th) = (cx.cat, cx.th);
    let sem = th.sem();
    let pass = ui.ctx().cumulative_pass_nr();
    with(|v| {
        let fresh = v.shapes.as_ref().map(|o| o.run) != Some(s.run);
        v.mode = pick_mode(fresh, v.mode, v.want.take(), s.count());
        v.shapes = Some(s.clone());
        v.reduced = th.reduced_motion;
        v.seen = pass;
        cx.text(ui, &cat.t("calc.modal.shapes"), sem.text_primary);
        for t in notes_text(cat, &s.notes) {
            cx.text(ui, &t, sem.warning);
        }
        let show = cat.t("calc.modal.show");
        let _ = ddc_ui::widgets::checkbox(ui, th, &mut v.on, &show).on_hover_text(cat.t("calc.modal.show_tip"));
        let hidden = cat.t("calc.modal.play_off_hidden");
        let mut whole = true;
        ui.horizontal_wrapped(|ui| {
            let names: Vec<String> = (0..s.count()).map(|i| mode_text(cat, &s, i)).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let want = ddc_ui::widgets::field::dropdown_want(ui, th, &refs, 0.0);
            let room = ui.available_width();
            whole = want <= room;
            let r = ddc_ui::widgets::field::in_row_named(&cat.t("calc.modal.mode"), || ddc_ui::widgets::dropdown(ui, th, "modal_mode", &mut v.mode, &refs, Some(want.min(room))));
            let _ = r.on_hover_text(cat.t("calc.modal.mode_tip"));
        });
        if !whole {
            cx.text(ui, &mode_text(cat, &s, v.mode), sem.text_primary);
        }
        ui.horizontal_wrapped(|ui| {
            let motion = cat.t("calc.modal.play_off_motion");
            let ok = v.on && !v.reduced;
            let label = if v.playing && ok { cat.t("calc.modal.pause") } else { cat.t("calc.modal.play") };
            let tip = match (v.on, v.reduced) {
                (false, _) => hidden.clone(),
                (true, true) => motion,
                (true, false) => cat.t("calc.modal.play_tip"),
            };
            let hit = ui.add_enabled_ui(ok, |ui| ddc_ui::widgets::Button::secondary(&label).tooltip(&tip, "").show(ui, th));
            if hit.inner.why_text(&tip).clicked() {
                v.playing = !v.playing;
            }
            let (_, rate) = playback(s.periods.get(v.mode).copied().unwrap_or(0.0));
            let rate = rate_text(rate, cat.lang);
            let _ = ui.label(&rate).on_hover_text(cat.t("calc.modal.speed_tip").replace("{n}", &rate));
            ui.label(cat.t("calc.modal.amp"));
            let lang = cat.lang;
            let amp = egui::Slider::new(&mut v.amp, AMP_RANGE)
                .logarithmic(true)
                .suffix(" m")
                .max_decimals(2)
                .custom_formatter(move |n, _| fmt_num_lang(n, 2, lang))
                .custom_parser(move |s| parse_locale_number(s, DecimalMark::for_lang(lang)).ok());
            let _ = ui
                .add_enabled(v.on, amp)
                .on_hover_text(cat.t("calc.modal.amp_tip"))
                .why_hover(cat.t("calc.modal.amp_off"));
        });
        if v.on && v.reduced {
            cx.text(ui, &cat.t("calc.modal.motion_static"), sem.text_secondary);
        }
        cx.text(ui, &cat.t("calc.modal.note"), sem.text_secondary);
    });
    let animating = with(|v| v.on && v.playing && !v.reduced);
    if animating {
        ui.ctx().request_repaint();
    }
}

/// Screen segments of the displaced members; `project` maps a model point to a pixel.
pub fn segments(
    a: &ddc_model::Analytical,
    s: &Shapes,
    set: usize,
    amp: f64,
    phase: f64,
    dz: f64,
    project: &dyn Fn([f64; 3]) -> Option<Pos2>,
) -> Vec<[Pos2; 2]> {
    let nodes: Vec<[f64; 3]> = a.nodes.iter().map(|p| [p.x, p.y, p.z - dz]).collect();
    let moved = displaced(&nodes, &a.node_keys, s, set, amp, phase);
    let at: Vec<Option<Pos2>> = moved.iter().map(|p| project(*p)).collect();
    let mut out = vec![];
    let mut add = |i: usize, j: usize| {
        if let (Some(Some(p)), Some(Some(q))) = (at.get(i), at.get(j)) {
            out.push([*p, *q]);
        }
    };
    for m in &a.members {
        for w in m.nodes.windows(2) {
            add(w[0], w[1]);
        }
    }
    for pn in &a.panels {
        for (i, &n) in pn.nodes.iter().enumerate() {
            add(n, pn.nodes[(i + 1) % pn.nodes.len()]);
        }
    }
    out
}

/// A synthetic run for tests of the overlay: sway in X, sway in Y and a twist, each
/// growing with height, as a `modes` blob with its stats.
pub fn shot_run(a: &ddc_model::Analytical) -> (Vec<u8>, serde_json::Value) {
    let n = a.nodes.len().max(1) as f64;
    let (cx, cy) = (a.nodes.iter().map(|p| p.x).sum::<f64>() / n, a.nodes.iter().map(|p| p.y).sum::<f64>() / n);
    let z0 = a.nodes.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let h = (a.nodes.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max) - z0).max(1e-9);
    let mut data = vec![];
    for set in 0..3 {
        for p in &a.nodes {
            let s = (p.z - z0) / h;
            let u = match set {
                0 => [s, 0.0, 0.0],
                1 => [0.0, s, 0.0],
                _ => [-(p.y - cy) * s, (p.x - cx) * s, 0.0],
            };
            data.extend_from_slice(&[u[0], u[1], u[2], 0.0, 0.0, 0.0]);
        }
    }
    let periods = [0.42, 0.36, 0.21];
    let h = serde_json::json!({ "v": 1, "part": "modes", "layout": "set,row,col", "sets": ["mode:1", "mode:2", "mode:3"],
        "rows": a.node_keys, "cols": ["ux", "uy", "uz", "rx", "ry", "rz"], "units": "SI", "periods": periods });
    let h = h.to_string();
    let mut b = b"DDCB".to_vec();
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&(h.len() as u32).to_le_bytes());
    b.extend_from_slice(h.as_bytes());
    for v in data {
        b.extend_from_slice(&v.to_le_bytes());
    }
    let ratio = [[0.78, 0.0, 0.0], [0.0, 0.74, 0.0], [0.08, 0.1, 0.0]];
    let modes: Vec<_> = (0..3).map(|i| serde_json::json!({ "period": periods[i], "freq": 1.0 / periods[i], "ratio": ratio[i] })).collect();
    let stats = serde_json::json!({ "modal": { "sturm": { "ok": true }, "cum_ratio": [0.86, 0.84, 0.0], "modes": modes } });
    (b, stats)
}

/// Draws the chosen mode over the main 3D view while the block is shown and switched on.
pub fn overlay3d(ed: &crate::editor::Editor, ui: &mut egui::Ui, rect: Rect, project: &dyn Fn([f64; 3]) -> Option<Pos2>) {
    let pass = ui.ctx().cumulative_pass_nr();
    let Some((s, mode, amp, playing, reduced)) =
        with(|v| (v.on && v.seen + 2 >= pass).then(|| v.shapes.clone().map(|s| (s, v.mode, v.amp, v.playing, v.reduced))).flatten())
    else {
        return;
    };
    let Ok(a) = ed.model.analytical() else {
        return;
    };
    let (shown, _) = playback(s.periods.get(mode).copied().unwrap_or(0.0));
    let ph = phase(ui.input(|i| i.time), shown, playing, reduced);
    let painter = ui.painter_at(rect);
    let [still, moving] = styles(crate::overlay::pal(ui.visuals().dark_mode));
    for [p, q] in segments(&a, &s, mode, 0.0, ph, ed.elevation, project) {
        painter.line_segment([p, q], still);
    }
    for [p, q] in segments(&a, &s, mode, amp, ph, ed.elevation, project) {
        painter.line_segment([p, q], moving);
    }
}

/// [`overlay3d`] over the main 3D viewport drawn into `rect`, whichever layout shows it.
pub fn over_view(ed: &crate::editor::Editor, view: &crate::viewport::Viewport, ui: &mut egui::Ui, rect: Rect) {
    let project = |a: [f64; 3]| view.screen_of(ddc_render::glam::Vec3::new(a[0] as f32, a[1] as f32, a[2] as f32));
    overlay3d(ed, ui, rect, &project);
}

#[cfg(test)]
#[path = "mode_shapes_tests.rs"]
mod tests;
