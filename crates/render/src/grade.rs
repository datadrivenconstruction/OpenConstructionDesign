// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Camera and picture settings of the realistic style: exposure, white balance, tone curve,
//! contrast, saturation, vignette and the strength of the sun and the sky. The default changes
//! nothing: `tone_out` in common.wgsl takes the plain curve then.

use crate::renderer::FrameUniforms;

/// Curve from scene light to the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToneCurve {
    /// Material colours stay true; only light near white is compressed.
    #[default]
    Neutral,
    /// A film-like shoulder and toe: more contrast in the mid tones.
    Filmic,
    /// The ACES reference curve: deep shadows, soft highlights, a little warmer.
    Aces,
}

impl ToneCurve {
    pub const ALL: [ToneCurve; 3] = [ToneCurve::Neutral, ToneCurve::Filmic, ToneCurve::Aces];

    pub fn key(self) -> &'static str {
        match self {
            ToneCurve::Neutral => "neutral",
            ToneCurve::Filmic => "filmic",
            ToneCurve::Aces => "aces",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == s)
    }

    fn code(self) -> f32 {
        match self {
            ToneCurve::Neutral => 0.0,
            ToneCurve::Filmic => 1.0,
            ToneCurve::Aces => 2.0,
        }
    }
}

/// Picture settings of a view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    /// Exposure compensation in stops: +1 doubles the light.
    pub ev: f32,
    /// The exposure follows the brightness of the sky (as an eye does); off: `ev` alone.
    pub auto_exposure: bool,
    /// Colour temperature the picture is balanced for, kelvin: a lower value warms it.
    pub white_k: f32,
    pub curve: ToneCurve,
    /// 1 as is; above 1 more contrast around the mid grey.
    pub contrast: f32,
    /// 1 as is, 0 grey.
    pub saturation: f32,
    /// Darkening of the corners, 0 none, 1 strong.
    pub vignette: f32,
    /// Strength of the sunlight and of the sky light, 1 as computed.
    pub sun: f32,
    pub sky: f32,
}

impl Default for Grade {
    fn default() -> Self {
        Grade {
            ev: 0.0,
            auto_exposure: true,
            white_k: NEUTRAL_K,
            curve: ToneCurve::Neutral,
            contrast: 1.0,
            saturation: 1.0,
            vignette: 0.0,
            sun: 1.0,
            sky: 1.0,
        }
    }
}

/// White point of daylight: a picture balanced for it keeps its colours.
pub const NEUTRAL_K: f32 = 6500.0;
/// Range of the settings the panel offers and files may hold.
pub const EV: (f32, f32) = (-5.0, 5.0);
pub const WHITE_K: (f32, f32) = (2000.0, 12000.0);
pub const CONTRAST: (f32, f32) = (0.5, 2.0);
pub const SATURATION: (f32, f32) = (0.0, 2.0);
pub const LIGHT: (f32, f32) = (0.0, 4.0);

impl Grade {
    /// Values clamped into their ranges, not-a-number back to the default.
    pub fn clamped(self) -> Self {
        let d = Grade::default();
        let c = |v: f32, (lo, hi): (f32, f32), def: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                def
            }
        };
        Grade {
            ev: c(self.ev, EV, d.ev),
            white_k: c(self.white_k, WHITE_K, d.white_k),
            contrast: c(self.contrast, CONTRAST, d.contrast),
            saturation: c(self.saturation, SATURATION, d.saturation),
            vignette: c(self.vignette, (0.0, 1.0), d.vignette),
            sun: c(self.sun, LIGHT, d.sun),
            sky: c(self.sky, LIGHT, d.sky),
            ..self
        }
    }

    /// Changes the picture after the light: the shader takes its own path for it.
    fn shapes_picture(&self) -> bool {
        self.white_k != NEUTRAL_K
            || self.curve != ToneCurve::Neutral
            || self.contrast != 1.0
            || self.saturation != 1.0
            || self.vignette != 0.0
    }

    /// Exposure factor of the frame: `sky_factor` is the one the sky asks for (`FrameUniforms::sun[3]`).
    pub fn exposure(&self, sky_factor: f32) -> f32 {
        let base = if self.auto_exposure { sky_factor } else { 1.0 };
        base * self.ev.exp2()
    }
}

/// Gains that balance light of `k` kelvin to white, mean 1 (Planck's law in sRGB primaries).
pub fn white_gains(k: f32) -> [f32; 3] {
    let rgb = |t: f32| blackbody(t);
    let (src, white) = (rgb(k), rgb(NEUTRAL_K));
    let g: [f32; 3] = std::array::from_fn(|c| white[c] / src[c].max(1e-6));
    let y = 0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2];
    g.map(|v| v / y)
}

/// Linear sRGB colour of a black body at `t` kelvin, green 1 (fit after Kang et al.).
fn blackbody(t: f32) -> [f32; 3] {
    let t = t.clamp(1000.0, 40000.0);
    // CIE 1931 xy of the Planckian locus
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 4000.0 {
        -0.266_123_9e9 / t3 - 0.234_358_9e6 / t2 + 0.877_695_6e3 / t + 0.179_910
    } else {
        -3.025_846_9e9 / t3 + 2.107_037_9e6 / t2 + 0.222_634_7e3 / t + 0.240_390
    };
    let (x2, x3) = (x * x, x * x * x);
    let y = if t <= 2222.0 {
        -1.106_381_4 * x3 - 1.348_110_2 * x2 + 2.185_558_3 * x - 0.202_196_83
    } else if t <= 4000.0 {
        -0.954_947_6 * x3 - 1.374_185_9 * x2 + 2.091_370_2 * x - 0.167_488_6
    } else {
        3.081_758 * x3 - 5.873_386_7 * x2 + 3.751_129_9 * x - 0.370_014_83
    };
    let (cx, cz) = (x / y, (1.0 - x - y) / y);
    let r = 3.240_97 * cx - 1.537_383 - 0.498_611 * cz;
    let g = -0.969_244 * cx + 1.875_968 + 0.041_555 * cz;
    let b = 0.055_63 * cx - 0.203_977 + 1.056_972 * cz;
    [r.max(0.0) / g, 1.0, b.max(0.0) / g]
}

impl FrameUniforms {
    /// The picture settings; after the sky (`with_atmosphere`, `with_sky_preset`), whose light
    /// they scale.
    pub fn with_grade(mut self, g: &Grade) -> Self {
        let g = g.clamped();
        for c in 0..3 {
            self.sun[c] *= g.sun;
        }
        for row in &mut self.sky {
            for v in &mut row[..3] {
                *v *= g.sky;
            }
        }
        let w = white_gains(g.white_k);
        self.grade = [
            [w[0], w[1], w[2], g.curve.code()],
            [
                g.contrast,
                g.saturation,
                g.vignette,
                f32::from(u8::from(g.shapes_picture())),
            ],
            [g.ev, f32::from(u8::from(g.auto_exposure)), 0.0, 1.0],
        ];
        self
    }

    /// Exposure factor of the picture settings (`with_grade`); 1 without them.
    pub(crate) fn grade_exposure(&self) -> f32 {
        if self.grade[2][3] > 0.5 {
            let base = if self.grade[2][1] > 0.5 {
                1.0
            } else {
                1.0 / self.sun[3].max(1e-6)
            };
            base * self.grade[2][0].exp2()
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daylight_is_neutral_and_a_low_temperature_warms() {
        let n = white_gains(NEUTRAL_K);
        assert!(n.iter().all(|v| (v - 1.0).abs() < 1e-3), "{n:?}");
        // balanced for warm light, the picture turns cooler; for cool light, warmer
        let warm_light = white_gains(3200.0);
        assert!(warm_light[2] > warm_light[0], "{warm_light:?}");
        let cool_light = white_gains(10000.0);
        assert!(cool_light[0] > cool_light[2], "{cool_light:?}");
    }

    #[test]
    fn the_default_changes_nothing() {
        let u = FrameUniforms::new(&crate::camera::OrbitCamera::default(), 1.0, None)
            .with_sky_preset(crate::style::SkyPreset::Noon);
        let g = u.with_grade(&Grade::default());
        assert_eq!((g.sun, g.sky), (u.sun, u.sky));
        assert_eq!(g.grade[1][3], 0.0, "the shader keeps its plain path");
        assert!((g.grade_exposure() - 1.0).abs() < 1e-6);
        assert_eq!(u.grade_exposure(), 1.0);
    }

    #[test]
    fn exposure_stops_double_the_light_and_fixed_exposure_ignores_the_sky() {
        let u = FrameUniforms::new(&crate::camera::OrbitCamera::default(), 1.0, None)
            .with_sky_preset(crate::style::SkyPreset::Evening);
        let up = u.with_grade(&Grade {
            ev: 1.0,
            ..Grade::default()
        });
        assert!((up.grade_exposure() - 2.0).abs() < 1e-5);
        let fixed = u.with_grade(&Grade {
            auto_exposure: false,
            ..Grade::default()
        });
        assert!((fixed.grade_exposure() * u.sun[3] - 1.0).abs() < 1e-4);
        let weak = u.with_grade(&Grade {
            sun: 0.5,
            sky: 2.0,
            ..Grade::default()
        });
        assert!(
            (weak.sun[0] - u.sun[0] * 0.5).abs() < 1e-6
                && (weak.sky[0][0] - u.sky[0][0] * 2.0).abs() < 1e-6
        );
    }

    #[test]
    fn values_stay_in_range() {
        let g = Grade {
            ev: 99.0,
            white_k: f32::NAN,
            contrast: 0.0,
            vignette: -1.0,
            ..Grade::default()
        }
        .clamped();
        assert_eq!(
            (g.ev, g.white_k, g.contrast, g.vignette),
            (EV.1, NEUTRAL_K, CONTRAST.0, 0.0)
        );
        for c in ToneCurve::ALL {
            assert_eq!(ToneCurve::parse(c.key()), Some(c));
        }
    }
}
