// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The camera and render settings of a view (`ddc_model::ViewRender`) in the frame of the
//! realistic style: the sun, the air, the picture settings and the lens.

use ddc_model::{Ground, RenderPreset, SunSetting, ViewRender};
use ddc_render::grade::{Grade, ToneCurve};
use ddc_render::{glam::Vec3, FrameUniforms, OrbitCamera, SkyPreset};

/// The picture settings of a view.
pub fn grade(r: &ViewRender) -> Grade {
    Grade {
        ev: r.ev as f32,
        auto_exposure: r.auto_exposure,
        white_k: r.white_k as f32,
        curve: ToneCurve::parse(&r.curve).unwrap_or_default(),
        contrast: r.contrast as f32,
        saturation: r.saturation as f32,
        vignette: r.vignette as f32,
        sun: r.sun_strength as f32,
        sky: r.sky_strength as f32,
        bloom: r.bloom as f32,
    }
}

/// Day of the year of `YYYY-MM-DD`; `None` for anything else.
pub fn day_of_year(date: &str) -> Option<u16> {
    let mut it = date.trim().splitn(3, '-').map(|p| p.parse::<u32>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&m) || d == 0 || d > days[m as usize - 1] {
        return None;
    }
    Some((days[..m as usize - 1].iter().sum::<u32>() + d) as u16)
}

/// Towards the sun from a compass direction (0 north, clockwise) and a height, degrees.
pub fn sun_dir(azimuth: f64, altitude: f64) -> Vec3 {
    let (az, alt) = ((azimuth as f32).to_radians(), (altitude as f32).to_radians());
    Vec3::new(az.sin() * alt.cos(), az.cos() * alt.cos(), alt.sin())
}

/// The frame of the realistic style with the settings `r`; `sky` is the one of the view bar.
/// The default settings give the frame as it was.
pub fn apply(u: FrameUniforms, r: &ViewRender, sky: Option<SkyPreset>, north_deg: f64) -> FrameUniforms {
    let d = ViewRender::default();
    let own_sun = r.sun != SunSetting::Sky;
    let mut u = match &r.sun {
        SunSetting::Sky => u,
        SunSetting::Place { lat, date, hour, .. } => {
            let day = day_of_year(date).unwrap_or(172);
            u.with_sun(ddc_render::sun::SunAt { latitude: *lat as f32, day, hour: *hour as f32 })
        }
        SunSetting::Angle { azimuth, altitude } => u.with_sun_dir(sun_dir(*azimuth, *altitude)),
    };
    // the settings' own sun is given from true north
    if own_sun {
        u = u.with_north(north_deg as f32);
    }
    if own_sun || r.turbidity.is_some() || r.shadow_softness != d.shadow_softness {
        let mut atm = sky.map_or_else(ddc_render::sky::Atmosphere::default, |p| p.atmosphere());
        if let Some(t) = r.turbidity {
            atm.turbidity = t as f32;
        }
        atm.sun_radius *= r.shadow_softness.max(0.0) as f32;
        u = u.with_atmosphere(atm);
    }
    let u = match r.ground {
        Ground::Auto => u,
        Ground::Off => u.without_ground(),
        Ground::Height(z) => u.with_ground_at(z as f32),
    };
    u.with_grade(&grade(r))
        .with_occlusion(r.ao_radius as f32, r.ao_strength as f32)
        .with_air(r.haze_distance as f32, r.mist as f32, r.mist_height as f32)
        .with_water(r.water_waves as f32)
}

/// `--render "k=v ..."` of the command line: the words of the ui-shot `render` step, checked.
pub fn words_arg(words: Option<&str>) -> Result<Option<String>, String> {
    let Some(w) = words else { return Ok(None) };
    if w.starts_with("--") {
        return Err("--render: expected words such as \"ev=0.5 ground=off\"".into());
    }
    parse_words(&ViewRender::default(), w).map_err(|e| format!("--render {e}"))?;
    Ok(Some(w.to_string()))
}

/// As [`words_arg`], from the whole command line.
pub fn render_arg(argv: &[String]) -> Result<Option<String>, String> {
    let Some(i) = argv.iter().position(|s| s == "--render") else { return Ok(None) };
    words_arg(Some(argv.get(i + 1).map_or("--", String::as_str)))
}

/// Settings from `key=value` words (`ev=1 white=4500 curve=aces sun=270/8 dof=6/2 preset=final`;
/// `reset` first starts from the defaults), for scripts and the command line.
pub fn parse_words(now: &ViewRender, words: &str) -> Result<ViewRender, String> {
    let mut r = now.clone();
    for w in words.split_whitespace() {
        if w == "reset" {
            r = ViewRender::default();
            continue;
        }
        let (k, v) = w.split_once('=').ok_or_else(|| format!("{w}: key=value"))?;
        let n = |v: &str| ddc_model::parse_stored(v).ok_or_else(|| format!("{k}: a number"));
        let pair = |v: &str| -> Result<(f64, f64), String> {
            let (a, b) = v.split_once('/').ok_or_else(|| format!("{k}: a/b"))?;
            Ok((n(a)?, n(b)?))
        };
        match k {
            "ev" => r.ev = n(v)?,
            "auto" => r.auto_exposure = v == "on",
            "white" => r.white_k = n(v)?,
            "curve" => r.curve = v.to_string(),
            "ground" => r.ground = Ground::parse(v).ok_or_else(|| format!("{k}: auto|off|height in metres"))?,
            "contrast" => r.contrast = n(v)?,
            "saturation" => r.saturation = n(v)?,
            "vignette" => r.vignette = n(v)?,
            "bloom" => r.bloom = n(v)?,
            "sun_strength" => r.sun_strength = n(v)?,
            "sky_strength" => r.sky_strength = n(v)?,
            "haze" => r.turbidity = Some(n(v)?),
            "haze_distance" => r.haze_distance = n(v)?,
            "mist" => r.mist = n(v)?,
            "mist_height" => r.mist_height = n(v)?,
            "waves" => r.water_waves = n(v)?,
            "softness" => r.shadow_softness = n(v)?,
            "ao_radius" => r.ao_radius = n(v)?,
            "ao_strength" => r.ao_strength = n(v)?,
            "focal" => r.focal_mm = Some(n(v)?),
            "vertical" => r.vertical_correction = v == "on",
            "ssr" => r.reflections = v == "on",
            "dof" => r.dof = Some(pair(v)?),
            "sun" => {
                let (azimuth, altitude) = pair(v)?;
                r.sun = SunSetting::Angle { azimuth, altitude };
            }
            "preset" => {
                r.preset = RenderPreset::ALL.into_iter().find(|p| p.key() == v).ok_or_else(|| format!("{k}: draft|presentation|final"))?
            }
            _ => return Err(format!("{k}: unknown setting")),
        }
    }
    Ok(r.clamped())
}

/// The quality preset on the effects of a frame: Presentation keeps the level's own, Draft the
/// fast setting, Final twice the samples. Depth of field needs samples to blur.
pub fn preset_fx(r: &ViewRender, mut fx: ddc_render::graphics::FrameFx) -> ddc_render::graphics::FrameFx {
    match r.preset {
        RenderPreset::Draft => {
            fx.accum = fx.accum.min(crate::viewport::FAST_SAMPLES);
            fx.reflections = false;
        }
        RenderPreset::Presentation => {}
        RenderPreset::Final => fx.accum = (fx.accum * 2).min(512),
    }
    fx.reflections &= r.reflections;
    if let Some(on) = r.edges {
        fx.edges = on;
        fx.contour = on;
        fx.id_edges = on;
    }
    if r.dof.is_some() && fx.accum > 1 {
        fx.accum = fx.accum.max(32);
    }
    fx
}

/// Vertical field of view of a lens of `mm` on a full frame (24 mm high).
pub fn fov_of(mm: f64) -> f32 {
    2.0 * (12.0 / mm.max(1.0) as f32).atan()
}

/// The lens of the settings on a camera.
pub fn set_lens(cam: &mut OrbitCamera, r: &ViewRender) {
    if let Some(mm) = r.focal_mm {
        cam.fov_y = fov_of(mm);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_directions() {
        assert_eq!(day_of_year("2026-01-01"), Some(1));
        assert_eq!(day_of_year("2024-12-31"), Some(366));
        assert_eq!(day_of_year("2026-02-29"), None);
        assert_eq!(day_of_year("noon"), None);
        let south = sun_dir(180.0, 30.0);
        assert!(south.y < -0.8 && (south.z - 0.5).abs() < 1e-5, "{south:?}");
        assert!((fov_of(24.0).to_degrees() - 53.13).abs() < 0.1);
    }

    #[test]
    fn default_settings_keep_the_frame() {
        let cam = OrbitCamera::default();
        let u = FrameUniforms::new(&cam, 1.0, None).with_sky_preset(SkyPreset::Noon);
        let a = apply(u, &ViewRender::default(), Some(SkyPreset::Noon), 0.0);
        assert_eq!(a.sun, u.sun);
        assert_eq!(a.light_dir, u.light_dir);
        assert_eq!(a.grade[1][3], 0.0);
        // an evening sun from the west lights from the west and warms the light
        let r = ViewRender { sun: SunSetting::Angle { azimuth: 270.0, altitude: 8.0 }, ..ViewRender::default() };
        let e = apply(u, &r, Some(SkyPreset::Noon), 0.0);
        assert!(e.light_dir[0] > 0.9, "{:?}", e.light_dir);
        assert!(e.sun[2] / e.sun[0] < u.sun[2] / u.sun[0], "a low sun is redder");
    }

    #[test]
    fn air_and_water_reach_the_frame() {
        let u = FrameUniforms::new(&OrbitCamera::default(), 1.0, None).with_sky_preset(SkyPreset::Noon);
        let r = parse_words(&ViewRender::default(), "haze_distance=2 mist=0.5 mist_height=4 waves=1").unwrap();
        let a = apply(u, &r, Some(SkyPreset::Noon), 0.0);
        assert!((a.sky[1][3] - 2.0 * u.sky[1][3]).abs() < 1e-6 && a.sky[0][3] > 0.0 && a.sky[2][3] == 4.0);
        assert_eq!(a.live[1], 1.0);
        assert!((a.live[2] - 0.001).abs() < 1e-7, "haze reaches the model");
        let same = apply(u, &ViewRender::default(), Some(SkyPreset::Noon), 0.0);
        assert_eq!((same.sky, same.live), (u.sky, u.live), "the default keeps the frame");
    }

    #[test]
    fn presets_trade_samples() {
        let fx = ddc_render::graphics::FrameFx::from_quality(ddc_render::Quality::High);
        let at = |p| preset_fx(&ViewRender { preset: p, ..ViewRender::default() }, fx);
        assert_eq!(at(RenderPreset::Presentation), fx, "the default keeps the frame");
        assert!(at(RenderPreset::Draft).accum <= crate::viewport::FAST_SAMPLES && !at(RenderPreset::Draft).reflections);
        assert!(at(RenderPreset::Final).accum >= fx.accum);
        assert!(fx.reflections);
        let off = parse_words(&ViewRender::default(), "ssr=off").unwrap();
        assert!(!preset_fx(&off, fx).reflections, "reflections switched off in the view");
    }

    /// The edges row: automatic leaves the frame to the style, on and off win over it.
    #[test]
    fn the_edges_setting_wins_over_the_style() {
        let on = ddc_render::graphics::FrameFx::from_quality(ddc_render::Quality::High);
        let off = ddc_render::graphics::FrameFx { edges: false, contour: false, id_edges: false, ..on };
        let with = |edges, fx| preset_fx(&ViewRender { edges, ..ViewRender::default() }, fx);
        assert!(on.edges && on.contour && on.id_edges);
        assert_eq!((with(None, on), with(None, off)), (on, off));
        assert_eq!((with(Some(true), off), with(Some(false), on)), (on, off));
    }

    #[test]
    fn the_render_flag_is_checked_before_anything_is_painted() {
        let a = |v: &[&str]| render_arg(&v.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["ddc"]), Ok(None));
        assert_eq!(a(&["ddc", "--render", "ev=1 ground=off"]), Ok(Some("ev=1 ground=off".into())));
        assert!(a(&["ddc", "--render"]).is_err());
        assert!(a(&["ddc", "--render", "--size"]).is_err());
        assert!(a(&["ddc", "--render", "glow=1"]).unwrap_err().starts_with("--render "));
    }

    #[test]
    fn ground_words_reach_the_frame() {
        let u = FrameUniforms::new(&OrbitCamera::default(), 1.0, None);
        let ground = |w: &str| {
            let r = parse_words(&ViewRender::default(), w).unwrap();
            apply(u, &r, None, 0.0).view
        };
        assert_eq!(ground("ground=auto"), u.view);
        assert_eq!(ground("ground=off"), u.without_ground().view);
        assert_eq!(ground("ground=-3.5"), u.with_ground_at(-3.5).view);
        assert_ne!(ground("ground=off"), u.view);
        assert!(parse_words(&ViewRender::default(), "ground=sea").is_err());
    }

    #[test]
    fn words_set_the_settings() {
        let r = parse_words(&ViewRender::default(), "ev=1 curve=aces sun=270/8 dof=6/2 vertical=on").unwrap();
        assert_eq!((r.ev, r.curve.as_str(), r.vertical_correction, r.dof), (1.0, "aces", true, Some((6.0, 2.0))));
        assert_eq!(parse_words(&r, "reset").unwrap(), ViewRender::default());
        assert!(parse_words(&r, "glow=2").is_err());
    }
}
