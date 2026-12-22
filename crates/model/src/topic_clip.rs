// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Section planes of an issue view, in BCF terms: a point on the plane and a direction that
//! points to the clipped (hidden) side. The editor's section box is six axis-aligned planes;
//! planes from other tools may be oblique and are kept as they are.

use serde::{Deserialize, Serialize};

/// Cosine past which a plane counts as axis-aligned.
const AXIS_COS: f64 = 1.0 - 1e-9;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipPlane {
    pub at: [f64; 3],
    pub dir: [f64; 3],
}

/// The box the section planes cut out; a side without a plane is infinite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipBox {
    pub min: [f64; 3],
    pub max: [f64; 3],
    /// Planes that are not axis-aligned and so are not part of the box.
    pub oblique: usize,
}

impl ClipPlane {
    pub fn is_valid(&self) -> bool {
        let n = self.dir.iter().map(|v| v * v).sum::<f64>().sqrt();
        self.at.iter().chain(&self.dir).all(|v| v.is_finite()) && n > 1e-9
    }

    /// The six planes of a box; a non-finite side gets no plane.
    pub fn of_box(min: [f64; 3], max: [f64; 3]) -> Vec<ClipPlane> {
        let mut out = Vec::with_capacity(6);
        for axis in 0..3 {
            for (v, sign) in [(min[axis], -1.0), (max[axis], 1.0)] {
                if !v.is_finite() {
                    continue;
                }
                let mut at = [0.0; 3];
                let mut dir = [0.0; 3];
                at[axis] = v;
                dir[axis] = sign;
                out.push(ClipPlane { at, dir });
            }
        }
        out
    }

    /// A usable plane that is not along an axis.
    pub fn is_oblique(&self) -> bool {
        self.is_valid() && self.axis().is_none()
    }

    /// Axis and side (`-1` hides below, `1` hides above) of an axis-aligned plane.
    fn axis(&self) -> Option<(usize, f64)> {
        let n = self.dir.iter().map(|v| v * v).sum::<f64>().sqrt();
        if n.is_nan() || n <= 1e-9 {
            return None;
        }
        (0..3).find_map(|i| {
            let c = self.dir[i] / n;
            (c.abs() >= AXIS_COS).then_some((i, c.signum()))
        })
    }
}

/// The box the planes leave visible; `None` without planes. Two planes on the same side keep
/// the tighter one.
pub fn clip_box(planes: &[ClipPlane]) -> Option<ClipBox> {
    if planes.is_empty() {
        return None;
    }
    let mut b = ClipBox {
        min: [f64::NEG_INFINITY; 3],
        max: [f64::INFINITY; 3],
        oblique: 0,
    };
    for p in planes {
        match p.axis() {
            Some((i, s)) if s < 0.0 => b.min[i] = b.min[i].max(p.at[i]),
            Some((i, _)) => b.max[i] = b.max[i].min(p.at[i]),
            None => b.oblique += 1,
        }
    }
    Some(b)
}

/// A section box turned about Z, found among slanted planes.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnedBox {
    /// Counterclockwise about the Z axis through the box centre, radians, in [0, π/2).
    pub turn: f64,
    /// The box before the turn; a side without a plane is infinite (Z only).
    pub min: [f64; 3],
    pub max: [f64; 3],
    /// Slanted planes that are not faces of the box.
    pub rest: Vec<ClipPlane>,
}

/// Four upright slanted planes, a quarter turn apart, are the sides of a turned box.
pub fn turned_box(planes: &[ClipPlane]) -> Option<TurnedBox> {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let slanted: Vec<&ClipPlane> = planes.iter().filter(|p| p.is_oblique()).collect();
    // (quarter, turn) of an upright plane
    let side = |p: &ClipPlane| {
        let a = p.dir[1].atan2(p.dir[0]).rem_euclid(TAU);
        let n = p.dir.iter().map(|v| v * v).sum::<f64>().sqrt();
        ((p.dir[2] / n).abs() < 1e-6).then(|| ((a / FRAC_PI_2) as usize % 4, a % FRAC_PI_2))
    };
    slanted.iter().find_map(|first| {
        let turn = side(first)?.1;
        let mut faces: [Option<usize>; 4] = [None; 4];
        for (i, p) in slanted.iter().enumerate() {
            if let Some((q, t)) = side(p) {
                if (t - turn).abs() < 1e-5 && faces[q].is_none() {
                    faces[q] = Some(i);
                }
            }
        }
        let [Some(e), Some(n), Some(w), Some(s)] = faces else {
            return None;
        };
        let (sin, cos) = turn.sin_cos();
        let (u, v) = ([cos, sin], [-sin, cos]);
        let along = |i: usize, a: [f64; 2]| slanted[i].at[0] * a[0] + slanted[i].at[1] * a[1];
        let (hi_u, lo_u) = (along(e, u), along(w, u));
        let (hi_v, lo_v) = (along(n, v), along(s, v));
        if !(lo_u < hi_u && lo_v < hi_v) {
            return None;
        }
        let (mu, mv) = ((lo_u + hi_u) * 0.5, (lo_v + hi_v) * 0.5);
        let c = [u[0] * mu + v[0] * mv, u[1] * mu + v[1] * mv];
        let half = [(hi_u - lo_u) * 0.5, (hi_v - lo_v) * 0.5];
        let flat: Vec<ClipPlane> = planes.iter().filter(|p| !p.is_oblique()).cloned().collect();
        let z = clip_box(&flat);
        let rest = slanted
            .iter()
            .enumerate()
            .filter(|(i, _)| !faces.contains(&Some(*i)))
            .map(|(_, p)| (*p).clone())
            .collect();
        Some(TurnedBox {
            turn,
            min: [c[0] - half[0], c[1] - half[1], z.map_or(f64::NEG_INFINITY, |b| b.min[2])],
            max: [c[0] + half[0], c[1] + half[1], z.map_or(f64::INFINITY, |b| b.max[2])],
            rest,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_round_trips_through_planes_exactly() {
        let (lo, hi) = ([-1.25, 2.0, -0.5], [10.0, 7.125, 3.3]);
        let planes = ClipPlane::of_box(lo, hi);
        assert_eq!(planes.len(), 6);
        let b = clip_box(&planes).unwrap();
        assert_eq!((b.min, b.max, b.oblique), (lo, hi, 0));
    }

    #[test]
    fn a_turned_box_is_read_back_from_its_planes() {
        let (s, c) = 30f64.to_radians().sin_cos();
        // half sizes 3 and 1 about (5, 2), turned 30 degrees
        let face = |dir: [f64; 2], half: f64| ClipPlane {
            at: [5.0 + dir[0] * half, 2.0 + dir[1] * half, 0.0],
            dir: [dir[0], dir[1], 0.0],
        };
        let planes = vec![
            face([c, s], 3.0),
            face([-c, -s], 3.0),
            face([-s, c], 1.0),
            face([s, -c], 1.0),
            ClipPlane { at: [0.0, 0.0, 4.0], dir: [0.0, 0.0, 1.0] },
        ];
        let b = turned_box(&planes).unwrap();
        assert!((b.turn - 30f64.to_radians()).abs() < 1e-9 && b.rest.is_empty());
        let want = [(b.min[0], 2.0), (b.min[1], 1.0), (b.max[0], 8.0), (b.max[1], 3.0)];
        assert!(want.iter().all(|(a, w)| (a - w).abs() < 1e-9), "{b:?}");
        assert_eq!(b.max[2], 4.0);
        assert!(turned_box(&planes[1..]).is_none(), "three sides are no box");
    }

    #[test]
    fn directions_point_to_the_hidden_side() {
        let planes = ClipPlane::of_box([0.0; 3], [1.0; 3]);
        // the plane at x = 0 hides x < 0
        assert!(planes.iter().any(|p| p.at[0] == 0.0 && p.dir == [-1.0, 0.0, 0.0]));
        assert!(planes.iter().any(|p| p.at[2] == 1.0 && p.dir == [0.0, 0.0, 1.0]));
    }

    #[test]
    fn open_sides_oblique_planes_and_tighter_planes() {
        let mut planes = ClipPlane::of_box(
            [f64::NEG_INFINITY, 0.0, f64::NEG_INFINITY],
            [f64::INFINITY, f64::INFINITY, 4.0],
        );
        assert_eq!(planes.len(), 2);
        planes.push(ClipPlane { at: [0.0, 0.0, 3.0], dir: [0.0, 0.0, 2.0] });
        planes.push(ClipPlane { at: [1.0, 1.0, 1.0], dir: [1.0, 1.0, 0.0] });
        let b = clip_box(&planes).unwrap();
        assert_eq!(b.min[1], 0.0);
        assert_eq!(b.max[2], 3.0, "the tighter top plane wins");
        assert_eq!(b.min[0], f64::NEG_INFINITY);
        assert_eq!(b.oblique, 1);
        assert!(clip_box(&[]).is_none());
        assert!(!ClipPlane { at: [0.0; 3], dir: [0.0; 3] }.is_valid());
        assert!(!ClipPlane { at: [f64::NAN, 0.0, 0.0], dir: [1.0, 0.0, 0.0] }.is_valid());
    }
}
