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

/// The root of the sum of squares: exact IEEE operations, so the same bits everywhere, and several
/// times faster than a library `hypot` (it is the hottest call of picking). `libm` takes the
/// lengths whose squares leave the range.
#[inline]
fn hypot(x: f64, y: f64) -> f64 {
    let s = x * x + y * y;
    if (1e-280..1e300).contains(&s) {
        s.sqrt()
    } else {
        libm::hypot(x, y)
    }
}

/// The squares of `f32` never leave the range of `f64`.
#[inline]
fn hypotf(x: f32, y: f32) -> f32 {
    let (x, y) = (x as f64, y as f64);
    if x.is_infinite() || y.is_infinite() {
        return f32::INFINITY;
    }
    (x * x + y * y).sqrt() as f32
}

/// Probe, not for merge: call sites that take the platform function.
pub mod probe {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::panic::Location;
    pub type At = (&'static str, u32, u32);
    #[derive(Clone, PartialEq)]
    pub enum Std { None, All, Only(At), AllBut(At) }
    thread_local! {
        pub static SEEN: RefCell<BTreeSet<At>> = const { RefCell::new(BTreeSet::new()) };
        pub static STD: RefCell<Std> = const { RefCell::new(Std::None) };
    }
    #[track_caller]
    pub(super) fn std_at() -> bool {
        let l = Location::caller();
        let at = (l.file(), l.line(), l.column());
        SEEN.with(|s| { if !s.borrow().contains(&at) { s.borrow_mut().insert(at); } });
        STD.with(|s| match &*s.borrow() {
            Std::None => false,
            Std::All => true,
            Std::Only(a) => *a == at,
            Std::AllBut(a) => *a != at,
        })
    }
}

macro_rules! portable {
    ($t:ty, $sincos:ident, $sin:ident, $cos:ident, $tan:ident, $asin:ident, $acos:ident, $atan:ident, $atan2:ident, $hypot:ident,
     $exp:ident, $ln:ident, $log10:ident, $log2:ident, $pow:ident, $cbrt:ident, $tanh:ident) => {
        impl Pm for $t {
            #[track_caller]
            fn sin_p(self) -> Self { if probe::std_at() { self.sin() } else { libm::$sin(self) } }
            #[track_caller]
            fn cos_p(self) -> Self { if probe::std_at() { self.cos() } else { libm::$cos(self) } }
            #[track_caller]
            fn tan_p(self) -> Self { if probe::std_at() { self.tan() } else { libm::$tan(self) } }
            #[track_caller]
            fn sin_cos_p(self) -> (Self, Self) { if probe::std_at() { self.sin_cos() } else { libm::$sincos(self) } }
            #[track_caller]
            fn asin_p(self) -> Self { if probe::std_at() { self.asin() } else { libm::$asin(self) } }
            #[track_caller]
            fn acos_p(self) -> Self { if probe::std_at() { self.acos() } else { libm::$acos(self) } }
            #[track_caller]
            fn atan_p(self) -> Self { if probe::std_at() { self.atan() } else { libm::$atan(self) } }
            #[track_caller]
            fn atan2_p(self, x: Self) -> Self { if probe::std_at() { self.atan2(x) } else { libm::$atan2(self, x) } }
            #[track_caller]
            fn hypot_p(self, o: Self) -> Self { if probe::std_at() { self.hypot(o) } else { $hypot(self, o) } }
            #[track_caller]
            fn exp_p(self) -> Self { if probe::std_at() { self.exp() } else { libm::$exp(self) } }
            #[track_caller]
            fn ln_p(self) -> Self { if probe::std_at() { self.ln() } else { libm::$ln(self) } }
            #[track_caller]
            fn log10_p(self) -> Self { if probe::std_at() { self.log10() } else { libm::$log10(self) } }
            #[track_caller]
            fn log2_p(self) -> Self { if probe::std_at() { self.log2() } else { libm::$log2(self) } }
            #[track_caller]
            fn powf_p(self, e: Self) -> Self { if probe::std_at() { self.powf(e) } else { libm::$pow(self, e) } }
            #[track_caller]
            fn cbrt_p(self) -> Self { if probe::std_at() { self.cbrt() } else { libm::$cbrt(self) } }
            #[track_caller]
            fn tanh_p(self) -> Self { if probe::std_at() { self.tanh() } else { libm::$tanh(self) } }
        }
    };
}

portable!(f64, sincos, sin, cos, tan, asin, acos, atan, atan2, hypot, exp, log, log10, log2, pow, cbrt, tanh);
portable!(f32, sincosf, sinf, cosf, tanf, asinf, acosf, atanf, atan2f, hypotf, expf, logf, log10f, log2f, powf, cbrtf, tanhf);

#[cfg(test)]
mod tests {
    use super::Pm;

    #[test]
    fn a_length_is_right_at_the_ends_of_the_range() {
        assert_eq!((3.0f64.hypot_p(4.0), 0.0f64.hypot_p(0.0), (-7.3f64).hypot_p(0.0)), (5.0, 0.0, 7.3));
        for k in [1e-300f64, 1e-160, 1e-140, 1e150, 1e200, 1e300] {
            assert!(((3.0 * k).hypot_p(4.0 * k) / (5.0 * k) - 1.0).abs() < 1e-15, "{k}");
        }
        assert_eq!(f64::INFINITY.hypot_p(f64::NAN), f64::INFINITY);
        assert!(f64::NAN.hypot_p(1.0).is_nan() && f32::NAN.hypot_p(1.0).is_nan());
        assert_eq!((3.0f32.hypot_p(4.0), 3e30f32.hypot_p(4e30)), (5.0, 5e30));
    }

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
