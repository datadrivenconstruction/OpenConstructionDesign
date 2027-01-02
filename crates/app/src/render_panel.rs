// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Camera and render" block of the Properties panel of the 3D view: the settings of the
//! realistic style, saved with the view, each change one undo step.

use crate::fault::Said as _;
use std::sync::Arc;

use ddc_model::{Ground, Model, RenderPreset, SunSetting, ViewKey, ViewRender};

use crate::editor::{Editor, OpFn};
use crate::ui_kit::{self, NumKind};

fn tr(k: &str) -> String {
    crate::tr(&format!("render_pro.{k}"), &[])
}

const CURVES: [&str; 3] = ["neutral", "filmic", "aces"];

/// One number row; true when it was committed. `k` names the text and the field.
#[allow(clippy::too_many_arguments)]
fn num(ui: &mut egui::Ui, k: &str, v: &mut f64, lo: f64, hi: f64, decimals: usize, step: f64, unit: &str) -> bool {
    let salt = egui::Id::new(("render_pro", k));
    ui_kit::kv_field(ui, salt, &tr(k), v, NumKind::Plain { decimals, step }, lo, hi, unit)
}

/// Rows of the settings; the changed settings when a row was committed.
pub fn rows(ui: &mut egui::Ui, now: &ViewRender) -> Option<ViewRender> {
    // long labels (German, Russian) wrap instead of being cut
    ui_kit::wrapping_keys(|| rows_in(ui, now))
}

fn rows_in(ui: &mut egui::Ui, now: &ViewRender) -> Option<ViewRender> {
    let mut r = now.clone();
    let mut changed = false;
    let presets: Vec<String> = RenderPreset::ALL.iter().map(|p| tr(&format!("preset.{}", p.key()))).collect();
    let refs: Vec<&str> = presets.iter().map(String::as_str).collect();
    let mut i = RenderPreset::ALL.iter().position(|p| *p == r.preset).unwrap_or(1);
    ui_kit::kv_dropdown(ui, &tr("preset"), "render_pro.preset", &mut i, &refs).on_hover_text(tr("preset_tip"));
    if RenderPreset::ALL[i] != r.preset {
        r.preset = RenderPreset::ALL[i];
        changed = true;
    }
    // edges: automatic follows the view style
    let modes = [crate::tr("render_pro.edges.auto", &[]), crate::tr("render_pro.edges.on", &[]), crate::tr("render_pro.edges.off", &[])];
    let refs: Vec<&str> = modes.iter().map(String::as_str).collect();
    let was = match r.edges {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    let mut e = was;
    ui_kit::kv_dropdown(ui, &tr("edges"), "render_pro.edges", &mut e, &refs).on_hover_text(tr("edges_tip"));
    if e != was {
        r.edges = [None, Some(true), Some(false)][e];
        changed = true;
    }
    // light and exposure
    changed |= num(ui, "exposure", &mut r.ev, -5.0, 5.0, 1, 0.5, "EV");
    if let Some(on) = ui_kit::kv_check(ui, &tr("auto_exposure"), Some(r.auto_exposure)) {
        r.auto_exposure = on;
        changed = true;
    }
    changed |= num(ui, "white_balance", &mut r.white_k, 2000.0, 12000.0, 0, 100.0, "K");
    let curves: Vec<String> = CURVES.iter().map(|c| tr(&format!("curve.{c}"))).collect();
    let refs: Vec<&str> = curves.iter().map(String::as_str).collect();
    let mut c = CURVES.iter().position(|c| *c == r.curve).unwrap_or(0);
    ui_kit::kv_dropdown(ui, &tr("curve"), "render_pro.curve", &mut c, &refs);
    if CURVES[c] != r.curve {
        r.curve = CURVES[c].into();
        changed = true;
    }
    changed |= num(ui, "contrast", &mut r.contrast, 0.5, 2.0, 2, 0.05, "");
    changed |= num(ui, "saturation", &mut r.saturation, 0.0, 2.0, 2, 0.05, "");
    changed |= num(ui, "vignette", &mut r.vignette, 0.0, 1.0, 2, 0.05, "");
    changed |= num(ui, "bloom", &mut r.bloom, 0.0, 3.0, 2, 0.1, "");
    // sun and sky
    let suns = [crate::tr("render_pro.sun.sky", &[]), crate::tr("render_pro.sun.place", &[]), crate::tr("render_pro.sun.angle", &[])];
    let refs: Vec<&str> = suns.iter().map(String::as_str).collect();
    let mut s = match r.sun {
        SunSetting::Sky => 0,
        SunSetting::Place { .. } => 1,
        SunSetting::Angle { .. } => 2,
    };
    let was = s;
    ui_kit::kv_dropdown(ui, &tr("sun"), "render_pro.sun", &mut s, &refs);
    if s != was {
        r.sun = match s {
            1 => SunSetting::Place { lat: 48.0, lon: 11.0, date: "2026-06-21".into(), hour: 15.0, tz: 1.0, dst: false },
            2 => SunSetting::Angle { azimuth: 200.0, altitude: 35.0 },
            _ => SunSetting::Sky,
        };
        changed = true;
    }
    match &mut r.sun {
        SunSetting::Place { lat, lon, date, hour, tz, dst } => {
            changed |= num(ui, "latitude", lat, -90.0, 90.0, 2, 1.0, "°");
            let was = *lon;
            changed |= num(ui, "longitude", lon, -180.0, 180.0, 2, 1.0, "°");
            // a zone nobody typed follows the longitude
            if *lon != was && *tz == SunSetting::zone_of(was) {
                *tz = SunSetting::zone_of(*lon);
            }
            // the typed text lives until it is applied; a wrong date is not taken
            let id = egui::Id::new("render_pro.date");
            let mut buf = ui.data_mut(|m| m.get_temp::<String>(id)).unwrap_or_else(|| date.clone());
            match ui_kit::kv_edit(ui, &tr("date"), &mut buf, "", &tr("date_tip")) {
                Some(d) => {
                    ui.data_mut(|m| m.remove_temp::<String>(id));
                    if crate::render_look::day_of_year(&d).is_some() && d != *date {
                        *date = d;
                        changed = true;
                    }
                }
                None => ui.data_mut(|m| m.insert_temp(id, buf)),
            }
            changed |= num(ui, "hour", hour, 0.0, 24.0, 2, 0.25, "h");
            changed |= num(ui, "time_zone", tz, -12.0, 14.0, 2, 1.0, "h");
            if let Some(on) = ui_kit::kv_check(ui, &tr("summer_time"), Some(*dst)) {
                *dst = on;
                changed = true;
            }
        }
        SunSetting::Angle { azimuth, altitude } => {
            changed |= num(ui, "azimuth", azimuth, 0.0, 360.0, 1, 5.0, "°");
            changed |= num(ui, "altitude", altitude, -10.0, 90.0, 1, 1.0, "°");
        }
        SunSetting::Sky => {}
    }
    changed |= num(ui, "sun_strength", &mut r.sun_strength, 0.0, 4.0, 2, 0.1, "");
    changed |= num(ui, "sky_strength", &mut r.sky_strength, 0.0, 4.0, 2, 0.1, "");
    let mut haze = r.turbidity.unwrap_or(0.0);
    if num(ui, "turbidity", &mut haze, 0.0, 10.0, 1, 0.5, "") {
        // 0 leaves it to the sky
        r.turbidity = (haze >= 1.7).then_some(haze);
        changed = true;
    }
    changed |= num(ui, "haze_distance", &mut r.haze_distance, 0.0, 4.0, 2, 0.1, "");
    changed |= num(ui, "mist", &mut r.mist, 0.0, 1.0, 2, 0.05, "");
    changed |= num(ui, "mist_height", &mut r.mist_height, 0.5, 200.0, 1, 1.0, "m");
    changed |= num(ui, "water_waves", &mut r.water_waves, 0.0, 1.0, 2, 0.05, "");
    changed |= num(ui, "shadow_softness", &mut r.shadow_softness, 0.0, 8.0, 2, 0.25, "");
    changed |= num(ui, "ao_radius", &mut r.ao_radius, 0.25, 4.0, 2, 0.25, "");
    changed |= num(ui, "ao_strength", &mut r.ao_strength, 0.0, 2.0, 2, 0.1, "");
    // the painted ground
    let grounds = ["auto", "off", "height"].map(|k| tr(&format!("ground.{k}")));
    let refs: Vec<&str> = grounds.iter().map(String::as_str).collect();
    let mut g = match r.ground {
        Ground::Auto => 0,
        Ground::Off => 1,
        Ground::Height(_) => 2,
    };
    let before = g;
    ui_kit::kv_dropdown(ui, &tr("ground"), "render_pro.ground", &mut g, &refs).on_hover_text(tr("ground_tip"));
    if g != before {
        r.ground = match g {
            1 => Ground::Off,
            2 => Ground::Height(0.0),
            _ => Ground::Auto,
        };
        changed = true;
    }
    if let Ground::Height(z) = &mut r.ground {
        changed |= num(ui, "ground_z", z, -1000.0, 1000.0, 2, 0.5, "m");
    }
    // lens
    let mut mm = r.focal_mm.unwrap_or(0.0);
    if num(ui, "focal", &mut mm, 0.0, 300.0, 0, 1.0, "mm") {
        // 0 keeps the angle the view has
        r.focal_mm = (mm >= 12.0).then_some(mm);
        changed = true;
    }
    if let Some(on) = ui_kit::kv_check(ui, &tr("vertical"), Some(r.vertical_correction)) {
        r.vertical_correction = on;
        changed = true;
    }
    if let Some(on) = ui_kit::kv_check(ui, &tr("reflections"), Some(r.reflections)) {
        r.reflections = on;
        changed = true;
    }
    if let Some(on) = ui_kit::kv_check(ui, &tr("dof"), Some(r.dof.is_some())) {
        r.dof = on.then_some((10.0, 4.0));
        changed = true;
    }
    if let Some((focus, f)) = &mut r.dof {
        changed |= num(ui, "focus", focus, 0.1, 1000.0, 2, 0.5, "m");
        changed |= num(ui, "aperture", f, 1.0, 32.0, 1, 0.5, "f/");
    }
    // export
    let (mut w, mut h, mut dpi) = (f64::from(r.export_px.0), f64::from(r.export_px.1), f64::from(r.dpi));
    if num(ui, "width", &mut w, 64.0, 16384.0, 0, 16.0, "px") | num(ui, "height", &mut h, 64.0, 16384.0, 0, 16.0, "px") | num(ui, "dpi", &mut dpi, 36.0, 1200.0, 0, 1.0, "dpi") {
        r.export_px = (w.round() as u32, h.round() as u32);
        r.dpi = dpi.round() as u32;
        changed = true;
    }
    if let Some(on) = ui_kit::kv_check(ui, &tr("clear"), Some(r.export_clear)) {
        r.export_clear = on;
        changed = true;
    }
    changed.then(|| r.clamped())
}

/// A sun just set to "place and time" starts at the project's own place, when it has one.
fn at_project_place(place: (f64, f64), was: &SunSetting, next: &mut SunSetting) {
    if matches!(was, SunSetting::Place { .. }) || place == (0.0, 0.0) {
        return;
    }
    if let SunSetting::Place { lat, lon, tz, .. } = next {
        (*lat, *lon) = place;
        *tz = SunSetting::zone_of(place.1);
    }
}

/// The block under the view's own properties; nothing for other views.
pub fn panel(ui: &mut egui::Ui, ed: &mut Editor, v: ViewKey) {
    if v != ViewKey::ThreeD || !ui_kit::heading(ui, &tr("title")) {
        return;
    }
    let now = ed.model.view_gfx(v).map(|s| s.effective.render).unwrap_or_default();
    let mut next = None;
    ui_kit::props(ui, "render_pro", |ui| next = rows(ui, &now));
    let th = ddc_ui::theme::of(ui.ctx());
    let reset_label = tr("reset");
    let reset = ddc_ui::widgets::Button::quiet(&reset_label).small();
    if now != ViewRender::default() && reset.show(ui, &th).clicked() {
        next = Some(ViewRender::default());
    }
    if !crate::web_files::in_browser() {
        let label = tr("export");
        if ddc_ui::widgets::Button::secondary(&label).small().show(ui, &th).on_hover_text(tr("export_tip")).clicked() {
            crate::file_pick::later_on_ui(crate::view3d::picture::ask);
        }
        let share = crate::tr("share.button", &[]);
        if ddc_ui::widgets::Button::secondary(&share).small().show(ui, &th).on_hover_text(crate::tr("share.button_tip", &[])).clicked() {
            crate::file_pick::later_on_ui(crate::star::share::open);
        }
    }
    ui.label(egui::RichText::new(tr("tip")).small().weak());
    if let Some(mut r) = next {
        if let Ok(s) = ed.model.site() {
            at_project_place((s.latitude, s.longitude), &now.sun, &mut r.sun);
        }
        if let Err(e) = ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.set_view_render(v, r.clone())))) {
            ed.status = Some(crate::tr("view_props.refused", &[("why", &e.in_words())]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sun_by_place_starts_where_the_project_stands() {
        let place = |lat, lon| SunSetting::Place { lat, lon, date: "2026-06-21".into(), hour: 15.0, tz: SunSetting::zone_of(lon), dst: false };
        let mut next = place(48.0, 11.0);
        at_project_place((-33.9, 151.2), &SunSetting::Sky, &mut next);
        assert_eq!(next, place(-33.9, 151.2));
        // typed by the user: stays
        let mut typed = place(10.0, 20.0);
        at_project_place((-33.9, 151.2), &place(48.0, 11.0), &mut typed);
        assert_eq!(typed, place(10.0, 20.0));
    }
}
