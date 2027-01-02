// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Camera and render settings of a view (realistic style): saved with the view's graphics,
//! changed in one undoable step. The default writes nothing to the file.

use serde_json::{json, Value as J};

/// Where the sun stands.
#[derive(Clone, Debug, PartialEq)]
pub enum SunSetting {
    /// The sky chosen in the view bar (morning, noon, evening, overcast).
    Sky,
    /// A place and a moment: latitude and longitude in degrees, local date and clock hour, the
    /// time zone in hours from UTC and whether summer time (one hour ahead) is on.
    Place {
        lat: f64,
        lon: f64,
        date: String,
        hour: f64,
        tz: f64,
        dst: bool,
    },
    /// Compass direction (0 north, clockwise) and height above the horizon, degrees.
    Angle { azimuth: f64, altitude: f64 },
}

impl SunSetting {
    /// The time zone a longitude suggests, hours from UTC.
    pub fn zone_of(lon: f64) -> f64 {
        (lon / 15.0).round()
    }
}

/// Quality of a still picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderPreset {
    /// Fast: one sample, no extras.
    Draft,
    /// The view as it is set.
    Presentation,
    /// Every sample and extra, for export.
    Final,
}

impl RenderPreset {
    pub const ALL: [RenderPreset; 3] = [
        RenderPreset::Draft,
        RenderPreset::Presentation,
        RenderPreset::Final,
    ];

    pub fn key(self) -> &'static str {
        match self {
            RenderPreset::Draft => "draft",
            RenderPreset::Presentation => "presentation",
            RenderPreset::Final => "final",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == s)
    }
}

/// The painted ground round the model (realistic style and the ground shadow of the others).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Ground {
    /// At the level the model stands on.
    #[default]
    Auto,
    /// None, so what lies below zero (water, pits) is seen.
    Off,
    /// At this height, metres.
    Height(f64),
}

impl Ground {
    /// `auto`, `off` or a height in metres.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Ground::Auto),
            "off" => Some(Ground::Off),
            _ => s.parse().ok().filter(|z: &f64| z.is_finite()).map(Ground::Height),
        }
    }
}

/// Settings of a view; ranges in [`ViewRender::clamped`].
#[derive(Clone, Debug, PartialEq)]
pub struct ViewRender {
    /// Exposure compensation, stops.
    pub ev: f64,
    pub auto_exposure: bool,
    /// White balance, kelvin.
    pub white_k: f64,
    /// Tone curve: "neutral", "filmic" or "aces".
    pub curve: String,
    pub contrast: f64,
    pub saturation: f64,
    pub vignette: f64,
    /// Glow around bright light, 0 none, 1 as set by the quality.
    pub bloom: f64,
    pub sun_strength: f64,
    pub sky_strength: f64,
    /// Haze of the air: 2 very clear .. 10 hazy; `None` from the sky.
    pub turbidity: Option<f64>,
    /// Haze with distance: 1 as the sky has it, 0 none.
    pub haze_distance: f64,
    /// Ground mist 0..1, and the height in metres it thins out over.
    pub mist: f64,
    pub mist_height: f64,
    /// Ripples on water, 0 flat.
    pub water_waves: f64,
    pub ground: Ground,
    pub sun: SunSetting,
    /// Shadow softness: 1 the sun's own disc, larger softer.
    pub shadow_softness: f64,
    /// Occlusion in corners: reach and strength, 1 as set by the quality.
    pub ao_radius: f64,
    pub ao_strength: f64,
    /// Lens focal length in mm on a full frame; `None` keeps the view's field of view.
    pub focal_mm: Option<f64>,
    /// Depth of field: focus distance in metres and f-number; `None` sharp everywhere.
    pub dof: Option<(f64, f64)>,
    /// Two-point perspective: vertical lines stay vertical.
    pub vertical_correction: bool,
    /// Glossy finishes and panes mirror the model on screen (where the quality offers it).
    pub reflections: bool,
    pub preset: RenderPreset,
    /// Edges and outlines: `None` follows the view style (on for shaded with edges), `Some` forces.
    pub edges: Option<bool>,
    /// Exported picture: pixels across and down, dots per inch written into it.
    pub export_px: (u32, u32),
    pub dpi: u32,
    /// Exported picture: see-through where nothing of the model stands.
    pub export_clear: bool,
}

impl Default for ViewRender {
    fn default() -> Self {
        ViewRender {
            ev: 0.0,
            auto_exposure: true,
            white_k: 6500.0,
            curve: "neutral".into(),
            contrast: 1.0,
            saturation: 1.0,
            vignette: 0.0,
            bloom: 1.0,
            sun_strength: 1.0,
            sky_strength: 1.0,
            turbidity: None,
            haze_distance: 1.0,
            mist: 0.0,
            mist_height: 8.0,
            water_waves: 0.0,
            ground: Ground::Auto,
            sun: SunSetting::Sky,
            shadow_softness: 1.0,
            ao_radius: 1.0,
            ao_strength: 1.0,
            focal_mm: None,
            dof: None,
            vertical_correction: false,
            reflections: true,
            preset: RenderPreset::Presentation,
            edges: None,
            export_px: (1920, 1080),
            dpi: 150,
            export_clear: false,
        }
    }
}

const CURVES: [&str; 3] = ["neutral", "filmic", "aces"];

fn fit(v: f64, lo: f64, hi: f64, def: f64) -> f64 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        def
    }
}

impl ViewRender {
    /// Every value in its range, unknown words back to the default.
    pub fn clamped(mut self) -> Self {
        let d = ViewRender::default();
        self.ev = fit(self.ev, -5.0, 5.0, d.ev);
        self.white_k = fit(self.white_k, 2000.0, 12000.0, d.white_k);
        if !CURVES.contains(&self.curve.as_str()) {
            self.curve = d.curve;
        }
        self.contrast = fit(self.contrast, 0.5, 2.0, d.contrast);
        self.saturation = fit(self.saturation, 0.0, 2.0, d.saturation);
        self.vignette = fit(self.vignette, 0.0, 1.0, d.vignette);
        self.bloom = fit(self.bloom, 0.0, 3.0, d.bloom);
        self.sun_strength = fit(self.sun_strength, 0.0, 4.0, d.sun_strength);
        self.sky_strength = fit(self.sky_strength, 0.0, 4.0, d.sky_strength);
        self.turbidity = self
            .turbidity
            .filter(|t| t.is_finite())
            .map(|t| t.clamp(1.7, 10.0));
        self.haze_distance = fit(self.haze_distance, 0.0, 4.0, d.haze_distance);
        self.mist = fit(self.mist, 0.0, 1.0, d.mist);
        self.mist_height = fit(self.mist_height, 0.5, 200.0, d.mist_height);
        self.water_waves = fit(self.water_waves, 0.0, 1.0, d.water_waves);
        self.ground = match self.ground {
            Ground::Height(z) if z.is_finite() => Ground::Height(z.clamp(-100_000.0, 100_000.0)),
            Ground::Height(_) => Ground::Auto,
            g => g,
        };
        self.sun = match self.sun {
            SunSetting::Place {
                lat,
                lon,
                date,
                hour,
                tz,
                dst,
            } => SunSetting::Place {
                lat: fit(lat, -90.0, 90.0, 0.0),
                lon: fit(lon, -180.0, 180.0, 0.0),
                date,
                hour: fit(hour, 0.0, 24.0, 12.0),
                tz: fit(tz, -12.0, 14.0, SunSetting::zone_of(fit(lon, -180.0, 180.0, 0.0))),
                dst,
            },
            SunSetting::Angle { azimuth, altitude } => SunSetting::Angle {
                azimuth: fit(azimuth, 0.0, 360.0, 180.0),
                altitude: fit(altitude, -10.0, 90.0, 45.0),
            },
            s => s,
        };
        self.shadow_softness = fit(self.shadow_softness, 0.0, 8.0, d.shadow_softness);
        self.ao_radius = fit(self.ao_radius, 0.25, 4.0, d.ao_radius);
        self.ao_strength = fit(self.ao_strength, 0.0, 2.0, d.ao_strength);
        self.focal_mm = self
            .focal_mm
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(12.0, 300.0));
        self.dof = self
            .dof
            .filter(|(a, b)| a.is_finite() && b.is_finite())
            .map(|(a, b)| (a.clamp(0.1, 1000.0), b.clamp(1.0, 32.0)));
        self.export_px = (
            self.export_px.0.clamp(64, 16384),
            self.export_px.1.clamp(64, 16384),
        );
        self.dpi = self.dpi.clamp(36, 1200);
        self
    }

    pub fn to_json(&self) -> J {
        let sun = match &self.sun {
            SunSetting::Sky => json!({"from": "sky"}),
            SunSetting::Place {
                lat,
                lon,
                date,
                hour,
                tz,
                dst,
            } => json!({"from": "place", "lat": lat, "lon": lon, "date": date, "hour": hour, "tz": tz, "dst": dst}),
            SunSetting::Angle { azimuth, altitude } => {
                json!({"from": "angle", "azimuth": azimuth, "altitude": altitude})
            }
        };
        let mut j = json!({
            "ev": self.ev, "auto_exposure": self.auto_exposure, "white_k": self.white_k, "curve": self.curve,
            "contrast": self.contrast, "saturation": self.saturation, "vignette": self.vignette, "bloom": self.bloom,
            "sun_strength": self.sun_strength, "sky_strength": self.sky_strength, "turbidity": self.turbidity,
            "sun": sun, "shadow_softness": self.shadow_softness, "ao_radius": self.ao_radius, "ao_strength": self.ao_strength,
            "focal_mm": self.focal_mm, "dof": self.dof.map(|(f, n)| json!({"focus": f, "f_number": n})),
            "vertical_correction": self.vertical_correction, "reflections": self.reflections, "preset": self.preset.key(), "edges": self.edges,
            "export": {"w": self.export_px.0, "h": self.export_px.1, "dpi": self.dpi},
        });
        // written only when set, so a view without them is stored as before
        let d = ViewRender::default();
        for (k, v, def) in [
            ("haze_distance", self.haze_distance, d.haze_distance),
            ("mist", self.mist, d.mist),
            ("mist_height", self.mist_height, d.mist_height),
            ("water_waves", self.water_waves, d.water_waves),
        ] {
            if v != def {
                j[k] = json!(v);
            }
        }
        if self.export_clear {
            j["export"]["clear"] = json!(true);
        }
        match self.ground {
            Ground::Auto => {}
            Ground::Off => j["ground"] = json!("off"),
            Ground::Height(z) => j["ground"] = json!(z),
        }
        j
    }

    /// Missing or broken values take their default.
    pub fn from_json(j: &J) -> Self {
        let d = ViewRender::default();
        let f = |k: &str, def: f64| j[k].as_f64().unwrap_or(def);
        let sun = &j["sun"];
        let s = |k: &str, def: f64| sun[k].as_f64().unwrap_or(def);
        ViewRender {
            ev: f("ev", d.ev),
            auto_exposure: j["auto_exposure"].as_bool().unwrap_or(d.auto_exposure),
            white_k: f("white_k", d.white_k),
            curve: j["curve"].as_str().unwrap_or(&d.curve).to_string(),
            contrast: f("contrast", d.contrast),
            saturation: f("saturation", d.saturation),
            vignette: f("vignette", d.vignette),
            bloom: f("bloom", d.bloom),
            sun_strength: f("sun_strength", d.sun_strength),
            sky_strength: f("sky_strength", d.sky_strength),
            turbidity: j["turbidity"].as_f64(),
            haze_distance: f("haze_distance", d.haze_distance),
            mist: f("mist", d.mist),
            mist_height: f("mist_height", d.mist_height),
            water_waves: f("water_waves", d.water_waves),
            ground: match &j["ground"] {
                J::String(s) => Ground::parse(s).unwrap_or_default(),
                g => g.as_f64().map_or(Ground::Auto, Ground::Height),
            },
            sun: match sun["from"].as_str() {
                Some("place") => SunSetting::Place {
                    lat: s("lat", 0.0),
                    lon: s("lon", 0.0),
                    date: sun["date"].as_str().unwrap_or("").to_string(),
                    hour: s("hour", 12.0),
                    // a view saved before time zones takes the one of its longitude
                    tz: s("tz", SunSetting::zone_of(s("lon", 0.0))),
                    dst: sun["dst"].as_bool().unwrap_or(false),
                },
                Some("angle") => SunSetting::Angle {
                    azimuth: s("azimuth", 180.0),
                    altitude: s("altitude", 45.0),
                },
                _ => SunSetting::Sky,
            },
            shadow_softness: f("shadow_softness", d.shadow_softness),
            ao_radius: f("ao_radius", d.ao_radius),
            ao_strength: f("ao_strength", d.ao_strength),
            focal_mm: j["focal_mm"].as_f64(),
            dof: j["dof"]["focus"]
                .as_f64()
                .zip(j["dof"]["f_number"].as_f64()),
            vertical_correction: j["vertical_correction"].as_bool().unwrap_or(false),
            reflections: j["reflections"].as_bool().unwrap_or(d.reflections),
            preset: j["preset"]
                .as_str()
                .and_then(RenderPreset::parse)
                .unwrap_or(d.preset),
            edges: j["edges"].as_bool(),
            export_px: (
                j["export"]["w"]
                    .as_u64()
                    .map_or(d.export_px.0, |v| v.min(u64::from(u32::MAX)) as u32),
                j["export"]["h"]
                    .as_u64()
                    .map_or(d.export_px.1, |v| v.min(u64::from(u32::MAX)) as u32),
            ),
            dpi: j["export"]["dpi"]
                .as_u64()
                .map_or(d.dpi, |v| v.min(u64::from(u32::MAX)) as u32),
            export_clear: j["export"]["clear"].as_bool().unwrap_or(false),
        }
        .clamped()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ground_setting_is_kept_and_the_default_writes_nothing() {
        assert!(ViewRender::default().to_json().get("ground").is_none());
        for g in [Ground::Off, Ground::Height(-4.5)] {
            let r = ViewRender { ground: g, ..ViewRender::default() };
            assert_eq!(ViewRender::from_json(&r.to_json()).ground, g);
        }
        assert_eq!(ViewRender::from_json(&json!({"ground": "-2"})).ground, Ground::Height(-2.0));
        assert_eq!(ViewRender::from_json(&json!({"ground": "sea"})).ground, Ground::Auto);
        assert_eq!(Ground::parse("nan"), None);
    }

    #[test]
    fn settings_survive_the_file_and_stay_in_range() {
        let r = ViewRender {
            ev: 1.5,
            curve: "aces".into(),
            sun: SunSetting::Place {
                lat: 52.5,
                lon: 13.4,
                date: "2026-06-21".into(),
                hour: 18.5,
                tz: 1.0,
                dst: true,
            },
            dof: Some((7.0, 2.8)),
            focal_mm: Some(24.0),
            vertical_correction: true,
            reflections: false,
            haze_distance: 0.5,
            mist: 0.4,
            mist_height: 3.0,
            water_waves: 0.8,
            preset: RenderPreset::Final,
            export_px: (3840, 2160),
            dpi: 300,
            export_clear: true,
            ..ViewRender::default()
        };
        assert_eq!(ViewRender::from_json(&r.to_json()), r);
        assert!(ViewRender::default().to_json()["export"].get("clear").is_none(), "stored as before");
        for edges in [None, Some(true), Some(false)] {
            let r = ViewRender { edges, ..ViewRender::default() };
            assert_eq!(ViewRender::from_json(&r.to_json()).edges, edges);
        }
        let wild = ViewRender::from_json(
            &json!({"ev": 99, "curve": "x", "export": {"dpi": 1}, "sun": {"from": "angle", "altitude": 400}}),
        );
        assert_eq!(
            (wild.ev, wild.curve.as_str(), wild.dpi),
            (5.0, "neutral", 36)
        );
        assert_eq!(
            wild.sun,
            SunSetting::Angle {
                azimuth: 180.0,
                altitude: 90.0
            }
        );
        assert_eq!(ViewRender::from_json(&J::Null), ViewRender::default());
    }
}
