// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mode shapes of the newest structural run in the 3D view: the block in the Design values
//! window (mode, play, amplitude) and the overlay that draws the analytical members displaced by
//! the chosen shape. Only the picture is scaled; nothing here is written to the project.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Pos2, Rect, Stroke};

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
        Some(Shapes { run, keys, periods, ratios, data })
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

/// The swing factor at time `t`: sine of one swing per [`SWING_S`]; with reduced motion, or when
/// paused, the still extreme (1).
pub fn phase(t: f64, playing: bool, reduced: bool) -> f64 {
    match playing && !reduced {
        true => (std::f64::consts::TAU * t / SWING_S).sin(),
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
}

impl Default for View {
    fn default() -> Self {
        View { shapes: None, on: false, mode: 0, playing: true, amp: 0.5, reduced: false, seen: 0 }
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
    format!(
        "{} {}: T {:.3} {}, f {:.2} {}, X {:.1} %, Y {:.1} %, Z {:.1} %",
        cat.t("calc.modal.mode"),
        i + 1,
        t,
        cat.t("calc.modal.unit.s"),
        f,
        cat.t("calc.modal.unit.hz"),
        r[0] * 100.0,
        r[1] * 100.0,
        r[2] * 100.0
    )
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
        if v.shapes.as_ref().map(|o| o.run) != Some(s.run) {
            v.mode = 0;
        }
        v.mode = v.mode.min(s.count().saturating_sub(1));
        v.shapes = Some(s.clone());
        v.reduced = th.reduced_motion;
        v.seen = pass;
        cx.text(ui, &cat.t("calc.modal.shapes"), sem.text_primary);
        let _ = ui.checkbox(&mut v.on, cat.t("calc.modal.show")).on_hover_text(cat.t("calc.modal.show_tip"));
        let hidden = cat.t("calc.modal.play_off_hidden");
        ui.horizontal_wrapped(|ui| {
            let r = egui::ComboBox::from_id_salt("modal_mode")
                .selected_text(mode_text(cat, &s, v.mode))
                .show_ui(ui, |ui| {
                    for i in 0..s.count() {
                        ui.selectable_value(&mut v.mode, i, mode_text(cat, &s, i));
                    }
                });
            let _ = r.response.on_hover_text(cat.t("calc.modal.mode_tip"));
        });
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
            if hit.inner.clicked() {
                v.playing = !v.playing;
            }
            ui.label(cat.t("calc.modal.amp"));
            let _ = ui
                .add_enabled(v.on, egui::Slider::new(&mut v.amp, AMP_RANGE).logarithmic(true).suffix(" m").max_decimals(2))
                .on_hover_text(cat.t("calc.modal.amp_tip"))
                .on_disabled_hover_text(cat.t("calc.modal.amp_off"));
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

/// A stand-in run for screenshots (no solver in the app): sway in X, sway in Y and a twist, each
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
    let ph = phase(ui.input(|i| i.time), playing, reduced);
    let painter = ui.painter_at(rect);
    let color = crate::overlay::pal(ui.visuals().dark_mode).selection;
    for [p, q] in segments(&a, &s, mode, amp, ph, ed.elevation, project) {
        painter.line_segment([p, q], Stroke::new(2.5, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(keys: &[&str], periods: &[f64], data: &[f64]) -> Vec<u8> {
        let h = serde_json::json!({ "v": 1, "part": "modes", "rows": keys, "periods": periods,
            "cols": ["ux", "uy", "uz", "rx", "ry", "rz"] })
        .to_string();
        let mut b = b"DDCB".to_vec();
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&(h.len() as u32).to_le_bytes());
        b.extend_from_slice(h.as_bytes());
        for v in data {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    fn two_modes() -> Shapes {
        // mode 1: node b sways 2 in X; mode 2: node b moves 1 in Y and 1 in Z
        let d = [0., 0., 0., 0., 0., 0., 2., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 1., 1., 0., 0., 0.];
        let stats = serde_json::json!({ "modal": { "modes": [ { "ratio": [0.8, 0.0, 0.0] } ] } });
        Shapes::parse(7, &blob(&["a", "b"], &[0.5, 0.25], &d), &stats).unwrap()
    }

    #[test]
    fn a_modes_blob_is_read_with_periods_and_mass_ratios() {
        let s = two_modes();
        assert_eq!((s.run, s.count(), s.keys.clone()), (7, 2, vec!["a".to_string(), "b".into()]));
        assert_eq!(s.ratios, vec![[0.8, 0.0, 0.0], [0.0; 3]]);
        assert_eq!(s.peak(0), 2.0);
        assert!((s.peak(1) - 2f64.sqrt()).abs() < 1e-12);
        let good = blob(&["a"], &[1.0], &[0.0; 6]);
        assert!(Shapes::parse(1, &good[..good.len() - 8], &serde_json::Value::Null).is_none(), "short data");
        assert!(Shapes::parse(1, b"XXXX", &serde_json::Value::Null).is_none());
    }

    #[test]
    fn displaced_nodes_follow_the_shape_scaled_to_the_amplitude_and_phase() {
        let s = two_modes();
        let nodes = [[0.0, 0.0, 0.0], [0.0, 0.0, 3.0], [9.0, 9.0, 9.0]];
        let keys: Vec<String> = ["a", "b", "new"].iter().map(|k| k.to_string()).collect();
        let at = displaced(&nodes, &keys, &s, 0, 0.5, 1.0);
        assert_eq!(at, vec![[0.0, 0.0, 0.0], [0.5, 0.0, 3.0], [9.0, 9.0, 9.0]], "peak is the amplitude; unknown node stays");
        assert_eq!(displaced(&nodes, &keys, &s, 0, 0.5, -1.0)[1], [-0.5, 0.0, 3.0]);
        let y = displaced(&nodes, &keys, &s, 1, 2f64.sqrt(), 1.0)[1];
        assert!((y[1] - 1.0).abs() < 1e-12 && (y[2] - 4.0).abs() < 1e-12);
        assert_eq!(displaced(&nodes, &keys, &s, 5, 1.0, 1.0), nodes.to_vec(), "no such mode: still");
    }

    #[test]
    fn the_screenshot_run_reads_back_and_sways_the_top_most() {
        let a = ddc_model::Analytical {
            nodes: vec![ddc_geom::v3(0.0, 0.0, 0.0), ddc_geom::v3(0.0, 0.0, 6.0)],
            node_keys: vec!["n0".into(), "n1".into()],
            ..Default::default()
        };
        let (b, stats) = shot_run(&a);
        let s = Shapes::parse(3, &b, &stats).unwrap();
        assert_eq!((s.count(), s.ratios[1]), (3, [0.0, 0.74, 0.0]));
        let nodes = [[0.0, 0.0, 0.0], [0.0, 0.0, 6.0]];
        assert_eq!(displaced(&nodes, &a.node_keys, &s, 0, 0.3, 1.0), vec![[0.0, 0.0, 0.0], [0.3, 0.0, 6.0]]);
    }

    #[test]
    fn reduced_motion_and_pause_show_the_still_extreme() {
        assert_eq!(phase(0.3, true, true), 1.0);
        assert_eq!(phase(0.3, false, false), 1.0);
        assert!(phase(0.0, true, false).abs() < 1e-12);
        assert!((phase(SWING_S / 4.0, true, false) - 1.0).abs() < 1e-12);
        assert!((phase(SWING_S * 0.75, true, false) + 1.0).abs() < 1e-12);
    }
}
