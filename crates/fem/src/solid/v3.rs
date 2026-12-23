// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Small vector helpers of the solid module.

pub type P3 = [f64; 3];

pub fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn add(a: P3, b: P3) -> P3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn mul(a: P3, k: f64) -> P3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn len(a: P3) -> f64 {
    dot(a, a).sqrt()
}
pub fn dist(a: P3, b: P3) -> f64 {
    len(sub(a, b))
}
/// Unit vector, or zero for a zero vector.
pub fn unit(a: P3) -> P3 {
    let l = len(a);
    if l > 0.0 {
        mul(a, 1.0 / l)
    } else {
        [0.0; 3]
    }
}
pub fn lerp(a: P3, b: P3, t: f64) -> P3 {
    add(a, mul(sub(b, a), t))
}
pub fn mix(p: [P3; 3], w: P3) -> P3 {
    add(add(mul(p[0], w[0]), mul(p[1], w[1])), mul(p[2], w[2]))
}
/// Six times the signed volume of the tetrahedron.
pub fn vol6(a: P3, b: P3, c: P3, d: P3) -> f64 {
    dot(sub(b, a), cross(sub(c, a), sub(d, a)))
}
/// Lower and upper corner of the box round the points.
pub fn bounds(x: &[P3]) -> (P3, P3) {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in x {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}
/// Rows of the inverse of a 3x3 matrix times its determinant, and the determinant.
pub fn adjugate(m: [P3; 3]) -> ([P3; 3], f64) {
    let (a, b, c) = (cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1]));
    let d = dot(m[0], a);
    ([[a[0], b[0], c[0]], [a[1], b[1], c[1]], [a[2], b[2], c[2]]], d)
}
