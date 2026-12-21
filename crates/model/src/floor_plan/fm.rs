// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Math of the floor planner made of `+ - * / sqrt` only: the system `exp`, `hypot`, `sin`… differ in
//! the last bit between platforms, and the annealing turns one bit into another plan.

use ddc_geom::pm::Pm;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, LN_2, PI};

pub fn hypot(x: f64, y: f64) -> f64 {
    let m = x.abs().max(y.abs());
    if m == 0.0 || !m.is_finite() {
        return m;
    }
    let (a, b) = (x / m, y / m);
    m * (a * a + b * b).sqrt()
}

fn pow2(k: i64) -> f64 {
    f64::from_bits(((k + 1023) as u64) << 52)
}

pub fn exp(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x > 709.0 {
        return f64::INFINITY;
    }
    if x < -740.0 {
        return 0.0;
    }
    let k = (x / LN_2).round();
    let r = x - k * 6.931_471_803_691_238_164_9e-1 - k * 1.908_214_929_270_587_7e-10;
    let (mut s, mut t) = (1.0, 1.0);
    for n in 1..=16 {
        t = t * r / n as f64;
        s += t;
    }
    let k = k as i64;
    if k < -1000 {
        s * pow2(k + 1000) * pow2(-1000)
    } else {
        s * pow2(k)
    }
}

pub fn ln(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x.is_infinite() {
        return x;
    }
    let (mut x, mut e) = (x, 0i64);
    if x < f64::MIN_POSITIVE {
        x *= pow2(54);
        e -= 54;
    }
    let bits = x.to_bits();
    e += ((bits >> 52) & 0x7FF) as i64 - 1023;
    let mut m = f64::from_bits((bits & !(0x7FF << 52)) | (1023 << 52));
    if m > std::f64::consts::SQRT_2 {
        m /= 2.0;
        e += 1;
    }
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let (mut sum, mut p) = (0.0, s);
    for n in 0..14 {
        sum += p / (2 * n + 1) as f64;
        p *= s2;
    }
    e as f64 * LN_2 + 2.0 * sum
}

pub fn powf(a: f64, b: f64) -> f64 {
    exp(b * ln(a))
}

/// `(sin x, cos x)`.
pub fn sin_cos(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    let k = (x / FRAC_PI_2).round();
    let r = x - k * 1.570_796_326_734_125_6 - k * 6.077_100_506_506_192e-11;
    let r2 = r * r;
    let (mut s, mut c, mut ts, mut tc) = (r, 1.0, r, 1.0);
    for n in 1..=10 {
        ts = -ts * r2 / ((2 * n) * (2 * n + 1)) as f64;
        tc = -tc * r2 / ((2 * n - 1) * (2 * n)) as f64;
        s += ts;
        c += tc;
    }
    match (k as i64).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

pub fn sin(x: f64) -> f64 {
    sin_cos(x).0
}

pub fn cos(x: f64) -> f64 {
    sin_cos(x).1
}

/// `atan z` for `|z| <= 1`.
fn atan_unit(z: f64) -> f64 {
    let (base, t) = if z > 0.414_213_562_373_095_1 {
        (FRAC_PI_4, (z - 1.0) / (z + 1.0))
    } else if z < -0.414_213_562_373_095_1 {
        (-FRAC_PI_4, (z + 1.0) / (1.0 - z))
    } else {
        (0.0, z)
    };
    let t2 = t * t;
    let (mut sum, mut p) = (0.0, t);
    for n in 0..24 {
        let term = p / (2 * n + 1) as f64;
        sum += if n % 2 == 0 { term } else { -term };
        p *= t2;
    }
    base + sum
}

pub fn atan2(y: f64, x: f64) -> f64 {
    if y.is_nan() || x.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 && y == 0.0 {
        return if x.is_sign_negative() { PI.copysign(y) } else { 0.0f64.copysign(y) };
    }
    if y.abs() > x.abs() {
        let a = FRAC_PI_2 - atan_unit(x / y.abs());
        return a.copysign(y);
    }
    let a = atan_unit(y / x);
    if x > 0.0 {
        a
    } else if y.is_sign_negative() {
        a - PI
    } else {
        a + PI
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_math_keeps_to_the_system_math() {
        let mut worst = 0.0f64;
        for i in -2000..=2000 {
            let x = i as f64 * 0.0137;
            worst = worst.max((exp(x / 4.0) - (x / 4.0).exp_p()).abs() / (x / 4.0).exp_p());
            worst = worst.max((sin(x) - x.sin_p()).abs()).max((cos(x) - x.cos_p()).abs());
            worst = worst.max((atan2(x, 1.7) - x.atan2_p(1.7)).abs()).max((atan2(-1.3, x) - (-1.3f64).atan2_p(x)).abs());
            let p = x.abs() + 1e-3;
            worst = worst.max((ln(p) - p.ln_p()).abs()).max((hypot(x, 2.5) - x.hypot_p(2.5)).abs() / x.hypot_p(2.5));
        }
        assert!(worst < 1e-13, "{worst}");
        assert_eq!((exp(0.0), ln(1.0), atan2(0.0, 1.0)), (1.0, 0.0, 0.0));
        assert!((atan2(0.0, -1.0) - PI).abs() < 1e-15 && (atan2(-1.0, 0.0) + FRAC_PI_2).abs() < 1e-15);
        assert!(exp(-800.0) == 0.0 && exp(800.0).is_infinite() && (exp(-720.0) / (-720.0f64).exp_p() - 1.0).abs() < 1e-9);
    }
}
