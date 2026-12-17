// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Daylight from the sun's height: the colour of the sunlight after its path through the air
//! (Rayleigh and aerosol extinction over the optical air mass) and the clear sky of the
//! Preetham, Shirley and Smits model (SIGGRAPH 1999: zenith luminance and chromaticity, Perez
//! distribution), blended towards the CIE overcast sky by cloud cover. Each band (the upper sky 40 degrees
//! from the zenith, the horizon band at 82) is taken relative to itself at a reference sun. The values are relative:
//! the default studio look of the realistic style is the reference, so a clear sky at the
//! reference height keeps its sun and its sky.

use glam::Vec3;

/// What the air does to daylight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    /// Haze of the air: 2 very clear, 3 clear, 6 hazy.
    pub turbidity: f32,
    /// Cloud cover 0..1: 0 a clear sky, 1 a closed overcast.
    pub cloud: f32,
    /// Angular radius of the light source in radians: the sun's disc on a clear day, a wide
    /// bright patch behind thin cloud (soft shadows).
    pub sun_radius: f32,
}

impl Default for Atmosphere {
    fn default() -> Self {
        Atmosphere { turbidity: 2.5, cloud: 0.0, sun_radius: crate::accum::SUN_RADIUS }
    }
}

/// Light of a sky, linear RGB in the units of the realistic style.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyLight {
    /// Direct sunlight (0 below the horizon).
    pub sun: [f32; 3],
    pub zenith: [f32; 3],
    /// Sky just above the horizon, averaged around it.
    pub horizon: [f32; 3],
    /// Light coming back from the ground.
    pub ground: [f32; 3],
    /// Exposure factor of the camera: partly makes up for a darker sky, as an eye adapts.
    pub exposure: f32,
    /// Haze density towards the horizon (the `sky[1].w` of the frame).
    pub haze: f32,
}

/// The sun of the realistic style's default look, linear RGB.
pub const SUN_DEFAULT: [f32; 3] = [1.15, 1.0925, 0.989];
/// Height of the reference sun (degrees): a clear sky there reproduces the default look.
pub const REF_ELEVATION: f32 = 52.0;

const LAMBDA_UM: [f32; 3] = [0.680, 0.550, 0.440];

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn mul(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Relative optical air mass towards a sun at `elevation` degrees (Kasten and Young 1989).
pub fn air_mass(elevation: f32) -> f32 {
    let e = elevation.clamp(-0.5, 90.0);
    1.0 / ((e.to_radians()).sin() + 0.50572 * (e + 6.07995).powf(-1.6364))
}

/// Share of the sunlight per channel that crosses the air: Rayleigh optical depth (Hansen and
/// Travis) plus aerosol by the Angstrom law with the turbidity mapping of Preetham et al.
pub fn transmittance(elevation: f32, turbidity: f32) -> [f32; 3] {
    let m = air_mass(elevation);
    let beta = (0.04608 * turbidity - 0.04586).max(0.0);
    LAMBDA_UM.map(|l| {
        let rayleigh = 0.008569 * l.powi(-4) * (1.0 + 0.0113 * l.powi(-2) + 0.00013 * l.powi(-4));
        let aerosol = beta * l.powf(-1.3);
        (-(rayleigh + aerosol) * m).exp()
    })
}

fn perez(theta: f32, gamma: f32, c: [f32; 5]) -> f32 {
    let ct = theta.cos().max(0.02);
    (1.0 + c[0] * (c[1] / ct).exp()) * (1.0 + c[2] * (c[3] * gamma).exp() + c[4] * gamma.cos().powi(2))
}

/// Perez coefficients for luminance Y and chromaticity x, y (Preetham et al., appendix A.2).
fn coeffs(t: f32) -> [[f32; 5]; 3] {
    [
        [0.1787 * t - 1.4630, -0.3554 * t + 0.4275, -0.0227 * t + 5.3251, 0.1206 * t - 2.5771, -0.0670 * t + 0.3703],
        [-0.0193 * t - 0.2592, -0.0665 * t + 0.0008, -0.0004 * t + 0.2125, -0.0641 * t - 0.8989, -0.0033 * t + 0.0452],
        [-0.0167 * t - 0.2608, -0.0950 * t + 0.0092, -0.0079 * t + 0.2102, -0.0441 * t - 1.6537, -0.0109 * t + 0.0529],
    ]
}

/// Zenith luminance (kcd/m2) and chromaticity for a sun `ts` radians from the zenith.
fn zenith_xyy(t: f32, ts: f32) -> [f32; 3] {
    let chi = (4.0 / 9.0 - t / 120.0) * (std::f32::consts::PI - 2.0 * ts);
    let y_lum = ((4.0453 * t - 4.9710) * chi.tan() - 0.2155 * t + 2.4192).max(0.0);
    let poly = |a: [f32; 4], b: [f32; 4], c: [f32; 4]| {
        let v = [ts * ts * ts, ts * ts, ts, 1.0];
        let d = |k: [f32; 4]| k[0] * v[0] + k[1] * v[1] + k[2] * v[2] + k[3] * v[3];
        t * t * d(a) + t * d(b) + d(c)
    };
    let x = poly(
        [0.00166, -0.00375, 0.00209, 0.0],
        [-0.02903, 0.06377, -0.03202, 0.00394],
        [0.11693, -0.21196, 0.06052, 0.25886],
    );
    let y = poly(
        [0.00275, -0.00610, 0.00317, 0.0],
        [-0.04214, 0.08970, -0.04153, 0.00516],
        [0.15346, -0.26756, 0.06670, 0.26688],
    );
    [y_lum, x, y]
}

fn xyy_to_rgb([lum, x, y]: [f32; 3]) -> [f32; 3] {
    let y = y.max(1e-4);
    let (cx, cy, cz) = (x / y * lum, lum, (1.0 - x - y) / y * lum);
    [
        (3.2406 * cx - 1.5372 * cy - 0.4986 * cz).max(0.0),
        (-0.9689 * cx + 1.8758 * cy + 0.0415 * cz).max(0.0),
        (0.0557 * cx - 0.2040 * cy + 1.0570 * cz).max(0.0),
    ]
}

/// Clear-sky radiance (linear RGB, unscaled) seen `theta` from the zenith, `gamma` from the sun.
fn clear_sky(t: f32, ts: f32, theta: f32, gamma: f32) -> [f32; 3] {
    let z = zenith_xyy(t, ts);
    let c = coeffs(t);
    let k = |i: usize| perez(theta, gamma, c[i]) / perez(0.0, ts, c[i]);
    xyy_to_rgb([z[0] * k(0), z[1] * k(1), z[2] * k(2)])
}

/// Mean clear sky over a ring `theta_deg` from the zenith (unscaled), sixteen directions; the
/// circumsolar glow within 25 degrees of the sun is left to the direct light.
fn clear_ring(elevation: f32, t: f32, theta_deg: f32) -> [f32; 3] {
    let ts = (90.0 - elevation.clamp(0.0, 89.0)).to_radians();
    let theta = theta_deg.to_radians();
    let mut r = [0.0; 3];
    for k in 0..16 {
        let az = k as f32 * std::f32::consts::FRAC_PI_8;
        // angle between the view direction (theta, az) and the sun (ts, 0)
        let cg = theta.cos() * ts.cos() + theta.sin() * ts.sin() * az.cos();
        let gamma = cg.clamp(-1.0, 1.0).acos().max(25.0_f32.to_radians());
        let c = clear_sky(t, ts, theta, gamma);
        for i in 0..3 {
            r[i] += c[i] / 16.0;
        }
    }
    r
}

/// Upper sky (40 degrees from the zenith) and horizon band (82 degrees) of a clear sky.
fn clear_pair(elevation: f32, t: f32) -> ([f32; 3], [f32; 3]) {
    (clear_ring(elevation, t, 40.0), clear_ring(elevation, t, 82.0))
}

fn horizontal_light(sun: [f32; 3], elevation: f32, zenith: [f32; 3], horizon: [f32; 3]) -> f32 {
    // what a roof receives in the shader: direct sun by the sine, sky ambient by the hemisphere
    luma(sun) * elevation.to_radians().sin().max(0.0) + 0.62 * luma(mix3(horizon, zenith, 0.6))
}

/// The daylight for a sun `to_sun` (unit, z up) through `atm`.
pub fn sky_light(to_sun: Vec3, atm: &Atmosphere) -> SkyLight {
    let def = crate::renderer::SKY_DEFAULT;
    let (dz, dh, dg) = ([def[0][0], def[0][1], def[0][2]], [def[1][0], def[1][1], def[1][2]], [def[2][0], def[2][1], def[2][2]]);
    let t = atm.turbidity.clamp(1.7, 10.0);
    let cloud = atm.cloud.clamp(0.0, 1.0);
    let elevation = to_sun.normalize_or_zero().z.clamp(-1.0, 1.0).asin().to_degrees();
    let (rz, rh) = clear_pair(REF_ELEVATION, 2.5);
    let rel = |d: [f32; 3], c: [f32; 3], r: [f32; 3]| [0, 1, 2].map(|i| d[i] * c[i] / r[i].max(1e-6));
    let tr = transmittance(REF_ELEVATION, 2.5);
    // twilight: the sky fades out over the first six degrees below the horizon
    let day = ((elevation + 6.0) / 6.0).clamp(0.0, 1.0);
    let day = day * day * (3.0 - 2.0 * day);
    let (cz, ch) = clear_pair(elevation, t);
    // each band relative to itself at the reference: the default colours there, their change by
    // the model elsewhere
    let clear_z = mul(rel(dz, cz, rz), day);
    let clear_h = mul(rel(dh, ch, rh), day);
    // CIE overcast, L = Lz (1 + 2 cos theta) / 3: neutral, the band at 82 degrees half as bright as
    // the ring at 40; thick cloud passes about half of a clear sky's light
    let sin_e = elevation.to_radians().sin().max(0.0);
    let grey = luma(dz) * (0.25 + 0.55 * sin_e) * day;
    let over_z = [grey * 0.97, grey * 0.99, grey * 1.04];
    let over_h = mul(over_z, 0.5);
    let zenith = mix3(clear_z, over_z, cloud);
    let horizon = mix3(clear_h, over_h, cloud);
    let sun = if elevation > 0.0 {
        let tm = transmittance(elevation, t);
        let k = (1.0 - cloud).powf(1.5);
        [SUN_DEFAULT[0] * tm[0] / tr[0] * k, SUN_DEFAULT[1] * tm[1] / tr[1] * k, SUN_DEFAULT[2] * tm[2] / tr[2] * k]
    } else {
        [0.0; 3]
    };
    let e_ref = horizontal_light(SUN_DEFAULT, REF_ELEVATION, dz, dh);
    let e = horizontal_light(sun, elevation, zenith, horizon);
    let ground = mul(dg, (e / e_ref).clamp(0.02, 1.5));
    SkyLight {
        sun,
        zenith,
        horizon,
        ground,
        exposure: (e_ref / e.max(1e-4)).sqrt().clamp(1.0, 4.0),
        haze: 1.0 + 0.8 * cloud,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(elevation: f32) -> Vec3 {
        let e = elevation.to_radians();
        Vec3::new(0.0, -e.cos(), e.sin())
    }

    #[test]
    fn the_reference_sun_keeps_the_default_look() {
        let s = sky_light(up(REF_ELEVATION), &Atmosphere::default());
        let def = crate::renderer::SKY_DEFAULT;
        for c in 0..3 {
            assert!((s.sun[c] - SUN_DEFAULT[c]).abs() < 1e-3, "sun {:?}", s.sun);
            assert!((s.zenith[c] - def[0][c]).abs() < 1e-3, "zenith {:?}", s.zenith);
        }
        assert!((s.exposure - 1.0).abs() < 0.2, "{}", s.exposure);
        assert!(s.horizon.iter().all(|v| v.is_finite() && *v > 0.3), "{:?}", s.horizon);
    }

    #[test]
    fn sky_and_sun_brighten_monotonically_as_the_sun_climbs() {
        let atm = Atmosphere::default();
        let mut prev: Option<SkyLight> = None;
        for e in [-8.0_f32, -3.0, 0.5, 2.0, 5.0, 10.0, 20.0, 35.0, 50.0, 70.0, 88.0] {
            let s = sky_light(up(e), &atm);
            if let Some(p) = prev {
                assert!(luma(s.zenith) >= luma(p.zenith) - 1e-4, "zenith at {e}: {:?} < {:?}", s.zenith, p.zenith);
                assert!(luma(s.sun) >= luma(p.sun) - 1e-4, "sun at {e}");
                assert!(luma(s.ground) >= luma(p.ground) - 1e-4, "ground at {e}");
                assert!(s.exposure <= p.exposure + 1e-4, "exposure at {e}");
            }
            prev = Some(s);
        }
        let night = sky_light(up(-8.0), &atm);
        assert_eq!(night.sun, [0.0; 3]);
        assert!(luma(night.zenith) < 1e-3, "no sky light at night");
    }

    #[test]
    fn a_low_sun_is_warm_and_a_high_one_is_white() {
        let atm = Atmosphere::default();
        let low = sky_light(up(4.0), &atm).sun;
        let high = sky_light(up(70.0), &atm).sun;
        let warm = |c: [f32; 3]| c[0] / c[2].max(1e-6);
        assert!(warm(low) > 2.0 * warm(high), "sunset red {low:?} vs noon {high:?}");
        assert!(warm(high) < 1.25, "noon close to white {high:?}");
        // the clear upper sky is blue once the sun stands clear of the horizon haze
        for e in [20.0, 35.0, 80.0] {
            let z = sky_light(up(e), &atm).zenith;
            assert!(z[2] > z[0], "blue sky at {e}: {z:?}");
        }
    }

    #[test]
    fn haze_dims_and_reddens_the_sun() {
        let clear = transmittance(30.0, 2.0);
        let hazy = transmittance(30.0, 8.0);
        assert!(hazy.iter().zip(clear).all(|(h, c)| *h < c));
        assert!(hazy[0] / hazy[2] > clear[0] / clear[2]);
        assert!(air_mass(90.0) > 0.99 && air_mass(90.0) < 1.01);
        assert!(air_mass(0.0) > 30.0 && air_mass(0.0) < 45.0, "{}", air_mass(0.0));
    }

    #[test]
    fn overcast_hides_the_sun_and_greys_the_sky() {
        let s = sky_light(up(40.0), &Atmosphere { cloud: 1.0, turbidity: 6.0, sun_radius: 0.1 });
        assert!(luma(s.sun) < 1e-3);
        let z = s.zenith;
        assert!((z[2] - z[0]) / luma(z) < 0.1, "neutral {z:?}");
        assert!(luma(s.zenith) > luma(s.horizon), "brighter above (CIE overcast)");
        assert!(s.exposure > 1.2, "the camera opens up under cloud: {}", s.exposure);
        assert!(s.haze > 1.0);
    }

    #[test]
    fn presets_and_the_atmosphere_set_the_frame_light() {
        use crate::renderer::{FrameUniforms, POST_SKY, SKY_DEFAULT};
        use crate::style::SkyPreset;
        let cam = crate::camera::OrbitCamera::default();
        let d = FrameUniforms::new(&cam, 1.5, None);
        assert_eq!(d.sky, SKY_DEFAULT, "no preset: the default look");
        assert_eq!(d.sun[..3], SUN_DEFAULT[..]);
        assert_eq!((d.sun[3], d.post[3]), (1.0, crate::accum::SUN_RADIUS));
        let e = d.with_sky_preset(SkyPreset::Evening);
        let to_sun = -Vec3::from_slice(&e.light_dir[..3]);
        assert!((to_sun - SkyPreset::Evening.to_sun()).length() < 1e-5, "the preset's sun");
        assert!(e.sun[3] > 1.0, "the camera opens up for a low sun");
        assert!(e.sun[0] > 2.0 * e.sun[2], "low sun is warm: {:?}", e.sun);
        let o = d.with_sky_preset(SkyPreset::Overcast);
        assert!(o.post[3] > 0.05 && o.sky[1][3] > 1.0, "soft light and more haze under cloud");
        let night = d
            .with_sun(crate::sun::SunAt { latitude: 50.0, day: 355, hour: 0.5 })
            .with_atmosphere(Atmosphere::default());
        assert!(night.sun[..3].iter().all(|v| *v == 0.0) && night.sky[0][2] < 0.01, "no daylight at night");
        assert_eq!(d.with_painted_sky(true).post[0] as u32 & POST_SKY, POST_SKY);
        assert_eq!(d.with_painted_sky(true).with_painted_sky(false).post[0], 0.0);
    }
}
