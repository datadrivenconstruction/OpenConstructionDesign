// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Progressive accumulation of a still frame: while the camera, the scene and the look stay the
//! same, every new frame is drawn with a sub-pixel shift of the projection, the sun moved within
//! its disc and the occlusion kernel turned, and averaged into an HDR buffer before the tone curve.
//! Sample 0 is the plain frame, so nothing changes while the camera moves.

use glam::Vec3;

/// Samples a still frame converges to in the window and in headless renders.
pub const ACCUM_FRAMES: u32 = 64;
/// The window on a software rasteriser stops earlier: each sample costs the CPU.
pub const ACCUM_FRAMES_CPU: u32 = 16;
/// Angular radius of the sun's disc, radians (0.2665 degrees).
pub const SUN_RADIUS: f32 = 0.004_651;
/// Share of the bloom in the frame: energy kept, a soft glow spread around bright light.
pub const BLOOM_STRENGTH: f32 = 0.04;

/// How many samples the accumulation buffer holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Accum {
    n: u32,
}

impl Accum {
    /// The sample this frame draws, `None` once `max` samples are in (nothing to draw). A frame
    /// that is not `stable` (camera, scene, look or size changed, or the view is still settling)
    /// starts over at sample 0, which replaces the buffer.
    pub fn step(&mut self, stable: bool, max: u32) -> Option<u32> {
        if !stable {
            self.n = 1;
            return Some(0);
        }
        if self.n >= max.max(1) {
            return None;
        }
        let i = self.n;
        self.n += 1;
        Some(i)
    }

    /// Samples averaged so far.
    pub fn samples(self) -> u32 {
        self.n
    }

    /// More samples are due: the window must draw again although nothing moved.
    pub fn converging(self, max: u32) -> bool {
        self.n > 0 && self.n < max.max(1)
    }

    /// Blend weight of sample `i` into the running mean of the samples before it.
    pub fn weight(i: u32) -> f32 {
        1.0 / (i as f32 + 1.0)
    }
}

/// Radical inverse of `i` in `base` (Halton sequence), in [0, 1).
pub fn halton(mut i: u32, base: u32) -> f32 {
    let (mut f, mut r) = (1.0_f32, 0.0_f32);
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}

/// Sub-pixel shift of sample `i`, pixels in [-0.5, 0.5); none for sample 0.
pub fn pixel_jitter(i: u32) -> (f32, f32) {
    if i == 0 {
        return (0.0, 0.0);
    }
    (halton(i, 2) - 0.5, halton(i, 3) - 0.5)
}

/// Direction towards the sun for sample `i`: evenly over a disc of angular `radius` around
/// `to_sun` (bases 5 and 7, apart from the pixel shift); sample 0 is the centre.
pub fn sun_jitter(to_sun: Vec3, radius: f32, i: u32) -> Vec3 {
    // the plain sample keeps the sun exactly as given
    let s = to_sun.normalize_or_zero();
    if i == 0 || radius <= 0.0 || s == Vec3::ZERO {
        return to_sun;
    }
    let r = radius * halton(i, 5).sqrt();
    let a = std::f32::consts::TAU * halton(i, 7);
    let (b1, b2) = s.any_orthonormal_pair();
    (s + (b1 * a.cos() + b2 * a.sin()) * r.tan()).normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_frame_gathers_samples_then_stops() {
        let mut a = Accum::default();
        assert_eq!(a.step(false, 4), Some(0), "a new frame is the plain sample");
        assert!(a.converging(4));
        assert_eq!((a.step(true, 4), a.step(true, 4), a.step(true, 4)), (Some(1), Some(2), Some(3)));
        assert_eq!(a.samples(), 4);
        assert!(!a.converging(4), "done: the window may rest");
        assert_eq!(a.step(true, 4), None, "nothing is drawn once converged");
        assert_eq!(a.step(true, 4), None);
    }

    #[test]
    fn any_change_starts_over_at_the_plain_sample() {
        let mut a = Accum::default();
        a.step(false, 8);
        a.step(true, 8);
        a.step(true, 8);
        assert_eq!(a.samples(), 3);
        assert_eq!(a.step(false, 8), Some(0), "camera, scene or style changed");
        assert_eq!(a.samples(), 1);
        assert_eq!(a.step(true, 8), Some(1));
        // a moving camera never leaves sample 0
        for _ in 0..5 {
            assert_eq!(a.step(false, 8), Some(0));
        }
    }

    #[test]
    fn one_sample_is_the_old_resting_frame() {
        // accumulation off: draw on change, rest otherwise
        let mut a = Accum::default();
        assert_eq!(a.step(false, 1), Some(0));
        assert!(!a.converging(1));
        assert_eq!(a.step(true, 1), None);
        assert_eq!(a.step(false, 0), Some(0), "0 counts as one sample");
        assert_eq!(a.step(true, 0), None);
    }

    #[test]
    fn weights_make_a_running_mean() {
        let xs = [0.2_f32, 0.9, 0.4, 0.7, 0.1];
        let mut m = 0.0;
        for (i, x) in xs.iter().enumerate() {
            let w = Accum::weight(i as u32);
            m = x * w + m * (1.0 - w);
        }
        let mean = xs.iter().sum::<f32>() / xs.len() as f32;
        assert!((m - mean).abs() < 1e-6, "{m} vs {mean}");
        assert_eq!(Accum::weight(0), 1.0, "sample 0 replaces whatever the buffer held");
    }

    #[test]
    fn jitter_covers_the_pixel_evenly() {
        assert_eq!(pixel_jitter(0), (0.0, 0.0));
        let n = ACCUM_FRAMES;
        let (mut sx, mut sy) = (0.0, 0.0);
        let mut quad = [0u32; 4];
        for i in 1..n {
            let (x, y) = pixel_jitter(i);
            assert!((-0.5..0.5).contains(&x) && (-0.5..0.5).contains(&y));
            sx += x;
            sy += y;
            quad[usize::from(x >= 0.0) + 2 * usize::from(y >= 0.0)] += 1;
        }
        assert!((sx / n as f32).abs() < 0.02 && (sy / n as f32).abs() < 0.02, "centred: {sx} {sy}");
        assert!(quad.iter().all(|&q| q >= 12), "every quarter of the pixel: {quad:?}");
    }

    #[test]
    fn sun_samples_stay_within_the_disc() {
        let s = Vec3::new(0.3, -0.5, 0.8).normalize();
        assert_eq!(sun_jitter(s, SUN_RADIUS, 0), s);
        let mut widest = 0.0_f32;
        let mut mean = Vec3::ZERO;
        for i in 1..ACCUM_FRAMES {
            let d = sun_jitter(s, SUN_RADIUS, i);
            assert!((d.length() - 1.0).abs() < 1e-5);
            let ang = d.dot(s).clamp(-1.0, 1.0).acos();
            assert!(ang <= SUN_RADIUS * 1.001, "sample {i} at {ang}");
            widest = widest.max(ang);
            mean += d;
        }
        assert!(widest > SUN_RADIUS * 0.8, "the disc is used, not its centre: {widest}");
        assert!(mean.normalize().dot(s) > (SUN_RADIUS * 0.15).cos(), "centred on the sun");
        assert_eq!(sun_jitter(s, 0.0, 5), s, "no disc: a point sun");
    }
}
