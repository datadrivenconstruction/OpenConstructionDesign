// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Transcendental functions of the generator, the same bits on every OS.
//!
//! `f64::sin` and its kin call the platform's C library, whose last bits differ between Windows
//! and Linux; a near tie in a layout choice then builds another project. These call the portable
//! `libm` port instead, so one brief gives one project everywhere. `sqrt` and the arithmetic are
//! exact under IEEE 754 and stay as they are.

pub(crate) trait Pm: Copy {
    fn sin_p(self) -> f64;
    fn cos_p(self) -> f64;
    fn tan_p(self) -> f64;
    fn sin_cos_p(self) -> (f64, f64);
    fn atan_p(self) -> f64;
    fn atan2_p(self, x: f64) -> f64;
    fn hypot_p(self, o: f64) -> f64;
    fn ln_p(self) -> f64;
    fn log10_p(self) -> f64;
    fn powf_p(self, e: f64) -> f64;
}

impl Pm for f64 {
    fn sin_p(self) -> f64 {
        libm::sin(self)
    }
    fn cos_p(self) -> f64 {
        libm::cos(self)
    }
    fn tan_p(self) -> f64 {
        libm::tan(self)
    }
    fn sin_cos_p(self) -> (f64, f64) {
        (libm::sin(self), libm::cos(self))
    }
    fn atan_p(self) -> f64 {
        libm::atan(self)
    }
    fn atan2_p(self, x: f64) -> f64 {
        libm::atan2(self, x)
    }
    fn hypot_p(self, o: f64) -> f64 {
        libm::hypot(self, o)
    }
    fn ln_p(self) -> f64 {
        libm::log(self)
    }
    fn log10_p(self) -> f64 {
        libm::log10(self)
    }
    fn powf_p(self, e: f64) -> f64 {
        libm::pow(self, e)
    }
}

#[cfg(test)]
mod tests {
    use super::Pm;

    #[test]
    fn the_portable_functions_agree_with_the_platform_to_an_ulp_or_two() {
        for i in 0..2000 {
            let x = (i as f64 - 1000.0) * 0.0137;
            let near = |a: f64, b: f64| (a - b).abs() <= 4.0 * f64::EPSILON * a.abs().max(b.abs()).max(1.0);
            assert!(near(x.sin_p(), x.sin()) && near(x.cos_p(), x.cos()), "{x}");
            assert!(near(x.atan2_p(0.7), x.atan2(0.7)) && near(x.hypot_p(1.3), x.hypot(1.3)), "{x}");
            assert_eq!(x.sin_cos_p(), (x.sin_p(), x.cos_p()));
        }
    }
}
