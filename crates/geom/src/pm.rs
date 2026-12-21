// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Portable math: transcendental functions with the same bits on every OS.
//!
//! `f64::sin` and its kin call the platform's C library, whose last bits differ between Windows
//! and Linux; a near tie then gives another layout, mesh or export. These call the `libm` port
//! instead, so one model gives one geometry and one file everywhere. `sqrt`, `mul_add` and the
//! arithmetic are exact under IEEE 754 and stay as they are.

/// `x.sin_p()` instead of `x.sin()`, and so on: the same call shape, portable bits.
pub trait Pm: Copy {
    fn sin_p(self) -> Self;
    fn cos_p(self) -> Self;
    fn tan_p(self) -> Self;
    fn sin_cos_p(self) -> (Self, Self);
    fn asin_p(self) -> Self;
    fn acos_p(self) -> Self;
    fn atan_p(self) -> Self;
    fn atan2_p(self, x: Self) -> Self;
    fn hypot_p(self, o: Self) -> Self;
    fn exp_p(self) -> Self;
    fn ln_p(self) -> Self;
    fn log10_p(self) -> Self;
    fn log2_p(self) -> Self;
    fn powf_p(self, e: Self) -> Self;
    fn cbrt_p(self) -> Self;
    fn tanh_p(self) -> Self;
}

macro_rules! portable {
    ($t:ty, $sin:ident, $cos:ident, $tan:ident, $asin:ident, $acos:ident, $atan:ident, $atan2:ident, $hypot:ident,
     $exp:ident, $ln:ident, $log10:ident, $log2:ident, $pow:ident, $cbrt:ident, $tanh:ident) => {
        impl Pm for $t {
            fn sin_p(self) -> Self { libm::$sin(self) }
            fn cos_p(self) -> Self { libm::$cos(self) }
            fn tan_p(self) -> Self { libm::$tan(self) }
            fn sin_cos_p(self) -> (Self, Self) { (libm::$sin(self), libm::$cos(self)) }
            fn asin_p(self) -> Self { libm::$asin(self) }
            fn acos_p(self) -> Self { libm::$acos(self) }
            fn atan_p(self) -> Self { libm::$atan(self) }
            fn atan2_p(self, x: Self) -> Self { libm::$atan2(self, x) }
            fn hypot_p(self, o: Self) -> Self { libm::$hypot(self, o) }
            fn exp_p(self) -> Self { libm::$exp(self) }
            fn ln_p(self) -> Self { libm::$ln(self) }
            fn log10_p(self) -> Self { libm::$log10(self) }
            fn log2_p(self) -> Self { libm::$log2(self) }
            fn powf_p(self, e: Self) -> Self { libm::$pow(self, e) }
            fn cbrt_p(self) -> Self { libm::$cbrt(self) }
            fn tanh_p(self) -> Self { libm::$tanh(self) }
        }
    };
}

portable!(f64, sin, cos, tan, asin, acos, atan, atan2, hypot, exp, log, log10, log2, pow, cbrt, tanh);
portable!(f32, sinf, cosf, tanf, asinf, acosf, atanf, atan2f, hypotf, expf, logf, log10f, log2f, powf, cbrtf, tanhf);

#[cfg(test)]
mod tests {
    use super::Pm;

    #[test]
    fn the_portable_functions_agree_with_the_platform_to_a_few_ulps() {
        let near = |a: f64, b: f64| (a - b).abs() <= 4.0 * f64::EPSILON * a.abs().max(b.abs()).max(1.0);
        for i in 0..2000 {
            let x = (i as f64 - 1000.0) * 0.0137;
            assert!(near(x.sin_p(), x.sin()) && near(x.cos_p(), x.cos()) && near(x.tan_p(), x.tan()), "{x}");
            assert!(near(x.atan2_p(0.7), x.atan2(0.7)) && near(x.hypot_p(1.3), x.hypot(1.3)), "{x}");
            assert!(near(x.atan_p(), x.atan()) && near(x.tanh_p(), x.tanh()) && near(x.cbrt_p(), x.cbrt()), "{x}");
            let u = x / 14.0;
            assert!(near(u.asin_p(), u.asin()) && near(u.acos_p(), u.acos()), "{u}");
            assert_eq!(x.sin_cos_p(), (x.sin_p(), x.cos_p()));
        }
        for x in [1e-9, 0.5, 2.0, 10.0, 1e6] {
            assert!(near(x.ln_p(), x.ln()) && near(x.log10_p(), x.log10()) && near(x.log2_p(), x.log2()), "{x}");
            assert!(near(x.exp_p().ln_p(), x.exp().ln()) || x > 700.0, "{x}");
            assert!(near(x.powf_p(1.7), x.powf(1.7)), "{x}");
        }
    }
}
