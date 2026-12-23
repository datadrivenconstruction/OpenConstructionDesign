// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Area, plan area and volume of ordinary roofs against formulas, with and without overhang,
//! near the origin, away from it and turned.

use ddc_geom::roof::Footprint;
use ddc_geom::{v2, V2};

const PITCH: f64 = 30.0;
const BASE: f64 = 3.0;

/// Checks a roof in three places. `volume` is counted from the eaves, which lie
/// `overhang * tan(pitch)` below the bearing line.
fn check(name: &str, ring: &[V2], slopes: &[Option<f64>], overhang: f64, plan: f64, volume: f64) {
    let pitch = PITCH.to_radians();
    for (turn, shift) in [
        (0.0, v2(0., 0.)),
        (0.0, v2(37.4, -12.6)),
        (0.3019, v2(37.4, -12.6)),
    ] {
        let (s, c) = f64::sin_cos(turn);
        let roof = Footprint {
            ring: ring
                .iter()
                .map(|p| v2(p.x * c - p.y * s, p.x * s + p.y * c) + shift)
                .collect(),
            slopes: slopes.to_vec(),
            base_z: BASE,
            overhang,
            mansard: None,
        }
        .build()
        .unwrap();
        let q = roof.quantities();
        let eave = BASE - overhang * pitch.tan();
        for (what, got, want) in [
            ("eave_z", roof.eave_z, eave),
            ("plan_area", q.plan_area, plan),
            ("area", q.area, plan / pitch.cos()),
            ("volume_under", q.volume_under, volume),
        ] {
            assert!(
                (got - want).abs() < 1e-7 * want.abs().max(1.0),
                "{name}, overhang {overhang}, turn {turn}, shift {shift:?}: {what} {got} vs {want}"
            );
        }
    }
}

#[test]
fn hip_gable_and_shed_10x6() {
    let ring = [v2(0., 0.), v2(10., 0.), v2(10., 6.), v2(0., 6.)];
    let p = Some(PITCH);
    let t = PITCH.to_radians().tan();
    for o in [0.0, 0.5] {
        // every edge, gable ones too, moves out by the overhang
        let (l, w) = (10.0 + 2.0 * o, 6.0 + 2.0 * o);
        check(
            "hip",
            &ring,
            &[p; 4],
            o,
            l * w,
            t * w * w * (3.0 * l - w) / 12.0,
        );
        // a triangular prism along the long side
        check(
            "gable",
            &ring,
            &[p, None, p, None],
            o,
            l * w,
            0.5 * w * (w / 2.0 * t) * l,
        );
        // one plane rising across the whole width
        check(
            "shed",
            &ring,
            &[p, None, None, None],
            o,
            l * w,
            0.5 * w * (w * t) * l,
        );
    }
}

#[test]
fn l_shaped_hip_with_wings_of_one_width() {
    let (a, b, w) = (12.0, 9.0, 4.0);
    let ring = [
        v2(0., 0.),
        v2(a, 0.),
        v2(a, w),
        v2(w, w),
        v2(w, b),
        v2(0., b),
    ];
    let t = PITCH.to_radians().tan();
    for o in [0.0, 0.5] {
        let (a, b, w) = (a + 2.0 * o, b + 2.0 * o, w + 2.0 * o);
        // the outline drawn in by d has area A - P d + 4 d^2 until both wings close at d = w/2;
        // its integral times the pitch is the volume
        let volume = t * w * w * (3.0 * (a + b) - 4.0 * w) / 12.0;
        check(
            "L hip",
            &ring,
            &[Some(PITCH); 6],
            o,
            w * (a + b - w),
            volume,
        );
    }
}
