// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a 3D view cuts away: a section box, possibly turned about Z, and one plane at any angle.
//! The shader (`clipped` in common.wgsl), picking, box select, snaps and point clouds agree on it.

use crate::{camera::Ray, Aabb};
use glam::Vec3;

/// Tolerance of the cut near the origin, m: a point on a cut face is kept.
pub const EPS: f32 = 1e-4;

/// The tolerance at coordinates of this size: f32 gets coarser with distance (the shader
/// uses the same).
pub fn tolerance(size: f32) -> f32 {
    EPS.max(size.abs() * 4.0 * f32::EPSILON)
}

/// The side of a plane that is kept: `n · p <= d`, `n` of unit length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HalfSpace {
    pub n: Vec3,
    pub d: f32,
}

impl HalfSpace {
    /// The plane through `point` that removes the side `out` looks to.
    pub fn through(point: Vec3, out: Vec3) -> Option<Self> {
        let n = out.try_normalize()?;
        Some(Self { n, d: n.dot(point) })
    }

    pub fn keeps(&self, p: Vec3) -> bool {
        let size = p.abs().max_element().max(self.d.abs());
        self.n.dot(p) <= self.d + tolerance(size)
    }

    /// The part of a convex polygon on the kept side.
    pub fn cut(&self, poly: &[Vec3]) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(poly.len() + 1);
        let size = poly
            .iter()
            .fold(self.d.abs(), |m, p| m.max(p.abs().max_element()));
        let t = tolerance(size);
        for (i, &a) in poly.iter().enumerate() {
            let b = poly[(i + 1) % poly.len()];
            let (ha, hb) = (self.n.dot(a) - self.d, self.n.dot(b) - self.d);
            if ha <= t {
                out.push(a);
            }
            if (ha < -t && hb > t) || (ha > t && hb < -t) {
                out.push(a.lerp(b, ha / (ha - hb)));
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clip {
    pub bx: Option<Aabb>,
    /// Turn of the box about the Z axis through its centre, radians, counterclockwise.
    pub turn: f32,
    pub plane: Option<HalfSpace>,
}

impl From<Option<Aabb>> for Clip {
    fn from(bx: Option<Aabb>) -> Self {
        Self {
            bx,
            ..Self::default()
        }
    }
}

impl Clip {
    pub fn is_none(&self) -> bool {
        self.bx.is_none() && self.plane.is_none()
    }

    /// Upright bounds of the box as turned, for code that only knows upright boxes.
    pub fn box_bounds(&self) -> Option<Aabb> {
        self.bx.map(|b| {
            if self.turn == 0.0 {
                return b;
            }
            let c = (b.min + b.max) * 0.5;
            let h = (b.max - b.min) * 0.5;
            let (s, co) = (self.turn.sin().abs(), self.turn.cos().abs());
            let half = Vec3::new(co * h.x + s * h.y, s * h.x + co * h.y, h.z);
            Aabb {
                min: c - half,
                max: c + half,
            }
        })
    }

    /// The kept region as half-spaces: six of the box, then the plane.
    pub fn half_spaces(&self) -> impl Iterator<Item = HalfSpace> {
        let turn = self.turn;
        let faces = self.bx.map(|b| {
            let c = (b.min + b.max) * 0.5;
            let half = (b.max - b.min) * 0.5;
            let (s, co) = turn.sin_cos();
            let axes = [Vec3::new(co, s, 0.0), Vec3::new(-s, co, 0.0), Vec3::Z];
            std::array::from_fn::<_, 6, _>(|i| {
                let n = if i % 2 == 0 {
                    -axes[i / 2]
                } else {
                    axes[i / 2]
                };
                HalfSpace {
                    n,
                    d: n.dot(c) + half[i / 2],
                }
            })
        });
        faces.into_iter().flatten().chain(self.plane)
    }

    pub fn keeps(&self, p: Vec3) -> bool {
        self.half_spaces().all(|h| h.keeps(p))
    }

    /// The part of the segment `a`-`b` that is kept.
    pub fn segment(&self, a: Vec3, b: Vec3) -> Option<(Vec3, Vec3)> {
        let (mut from, mut to) = (0f32, 1f32);
        for h in self.half_spaces() {
            let size = a.abs().max(b.abs()).max_element().max(h.d.abs());
            let room = h.d + tolerance(size);
            let (ha, hb) = (h.n.dot(a) - room, h.n.dot(b) - room);
            if ha > 0.0 && hb > 0.0 {
                return None;
            }
            if ha > 0.0 {
                from = from.max(ha / (ha - hb));
            } else if hb > 0.0 {
                to = to.min(ha / (ha - hb));
            }
        }
        (from <= to).then(|| (a.lerp(b, from), a.lerp(b, to)))
    }

    /// Where a ray that starts in the part cut away enters the kept part.
    pub fn entry(&self, r: &Ray) -> Option<f32> {
        let (mut enter, mut leave) = (0f32, f32::INFINITY);
        for h in self.half_spaces() {
            let (gap, along) = (h.d - h.n.dot(r.origin), h.n.dot(r.dir));
            if along < 0.0 {
                enter = enter.max(gap / along);
            } else if along > 0.0 {
                leave = leave.min(gap / along);
            } else if gap < 0.0 {
                return None;
            }
        }
        (enter > 0.0 && enter <= leave).then_some(enter)
    }

    /// False only when the box `a` lies wholly beyond one face of the cut.
    pub fn may_show(&self, a: &Aabb) -> bool {
        self.half_spaces()
            .all(|h| corners(a).iter().any(|&p| h.keeps(p)))
    }

    /// The whole box `a` is kept.
    pub fn holds(&self, a: &Aabb) -> bool {
        self.half_spaces()
            .all(|h| corners(a).iter().all(|&p| h.keeps(p)))
    }

    /// Bounds of the part of `within` that is kept; `None` when nothing of it is.
    pub fn kept_bounds(&self, within: &Aabb) -> Option<Aabb> {
        let mut all: Vec<HalfSpace> = self.half_spaces().collect();
        for (k, n) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
            all.push(HalfSpace {
                n,
                d: within.max[k],
            });
            all.push(HalfSpace {
                n: -n,
                d: -within.min[k],
            });
        }
        // the corners of the kept solid: where three of its faces meet
        let mut out = Aabb::EMPTY;
        for (i, a) in all.iter().enumerate() {
            for (j, b) in all.iter().enumerate().skip(i + 1) {
                for c in all.iter().skip(j + 1) {
                    let det = a.n.dot(b.n.cross(c.n));
                    if det.abs() < 1e-6 {
                        continue;
                    }
                    let p =
                        (b.n.cross(c.n) * a.d + c.n.cross(a.n) * b.d + a.n.cross(b.n) * c.d) / det;
                    if all.iter().all(|h| h.n.dot(p) <= h.d + 1e-3) {
                        out.grow(p);
                    }
                }
            }
        }
        (out.min.x <= out.max.x).then_some(out)
    }

    /// The visible part of a triangle; empty when all of it is cut away.
    pub fn visible(&self, tri: [Vec3; 3]) -> Vec<Vec3> {
        let mut poly = tri.to_vec();
        for h in self.half_spaces() {
            if poly.is_empty() {
                break;
            }
            poly = h.cut(&poly);
        }
        poly
    }
}

fn corners(b: &Aabb) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { b.min.x } else { b.max.x },
            if i & 2 == 0 { b.min.y } else { b.max.y },
            if i & 4 == 0 { b.min.z } else { b.max.z },
        )
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_segment_is_trimmed_to_the_kept_part() {
        use super::{Clip, HalfSpace};
        use glam::Vec3;
        let clip = Clip { plane: HalfSpace::through(Vec3::X, Vec3::X), ..Clip::default() };
        let (a, b) = clip.segment(Vec3::ZERO, Vec3::X * 4.0).unwrap();
        assert!(a == Vec3::ZERO && (b.x - 1.0).abs() < 1e-3, "{a} {b}");
        assert!(clip.segment(Vec3::X * 2.0, Vec3::X * 4.0).is_none());
    }

    use super::*;

    fn unit(max: [f32; 3]) -> Aabb {
        Aabb {
            min: Vec3::ZERO,
            max: Vec3::from(max),
        }
    }

    #[test]
    fn a_plane_at_thirty_degrees_keeps_one_side() {
        let out = Vec3::new(30f32.to_radians().cos(), 30f32.to_radians().sin(), 0.0);
        let c = Clip {
            plane: HalfSpace::through(Vec3::new(2.0, 1.0, 0.0), out),
            ..Clip::default()
        };
        let p = Vec3::new(2.0, 1.0, 0.0);
        assert!(c.keeps(p - out * 0.01) && c.keeps(p) && !c.keeps(p + out * 0.01));
        let v = c.visible([p - out, p + out, p - out + Vec3::Z]);
        assert_eq!(v.len(), 4, "{v:?}");
        assert!(v.iter().all(|&q| c.keeps(q)));
        assert!(c
            .visible([p + out, p + out * 2.0, p + out + Vec3::Z])
            .is_empty());
    }

    #[test]
    fn a_face_a_kilometre_away_keeps_its_own_points() {
        let far = HalfSpace {
            n: Vec3::X,
            d: 1000.0,
        };
        // a few steps of f32 beyond the face, as drawing and picking compute it
        assert!(far.keeps(Vec3::new(1000.0003, 0.0, 0.0)));
        assert!(!far.keeps(Vec3::new(1000.01, 0.0, 0.0)));
        let on = [1000.0003, 1000.0003, 999.0].map(|x| Vec3::new(x, 0.0, 0.0));
        assert_eq!(far.cut(&on).len(), 3);
        let near = HalfSpace { n: Vec3::X, d: 1.0 };
        assert!(!near.keeps(Vec3::new(1.0003, 0.0, 0.0)));
    }

    #[test]
    fn upright_bounds_of_a_turned_box() {
        let mut c = Clip::from(Some(unit([4.0, 2.0, 1.0])));
        c.turn = std::f32::consts::FRAC_PI_2;
        let b = c.box_bounds().unwrap();
        assert!((b.min - Vec3::new(1.0, -1.0, 0.0)).length() < 1e-5, "{b:?}");
        assert!((b.max - Vec3::new(3.0, 3.0, 1.0)).length() < 1e-5, "{b:?}");
    }

    #[test]
    fn a_ray_enters_the_kept_part_through_a_box_a_turned_box_and_a_plane() {
        let ray = |x: f32, dir: Vec3| Ray {
            origin: Vec3::new(x, 0.0, 0.0),
            dir,
        };
        let near = |got: Option<f32>, want: f32| {
            assert!(
                got.is_some_and(|t| (t - want).abs() < 1e-5),
                "{got:?} {want}"
            )
        };
        let bx = Some(Aabb {
            min: Vec3::splat(-1.0),
            max: Vec3::splat(1.0),
        });
        let mut c = Clip::from(bx);
        near(c.entry(&ray(-5.0, Vec3::X)), 4.0);
        assert_eq!(c.entry(&ray(0.0, Vec3::X)), None, "starts inside");
        assert_eq!(c.entry(&ray(-5.0, Vec3::Y)), None, "passes by");
        assert_eq!(c.entry(&ray(-5.0, Vec3::NEG_X)), None, "looks away");
        c.turn = std::f32::consts::FRAC_PI_4;
        near(c.entry(&ray(-5.0, Vec3::X)), 5.0 - 2f32.sqrt());
        // kept: x + z >= 0
        c = Clip {
            plane: HalfSpace::through(Vec3::ZERO, Vec3::new(-1.0, 0.0, -1.0)),
            ..Clip::default()
        };
        near(c.entry(&ray(-5.0, Vec3::X)), 5.0);
        assert_eq!(c.entry(&ray(5.0, Vec3::NEG_X)), None);
        assert_eq!(Clip::default().entry(&ray(0.0, Vec3::X)), None);
    }

    #[test]
    fn a_turned_box_follows_its_turn() {
        let b = unit([4.0, 1.0, 2.0]);
        let mut c = Clip::from(Some(b));
        assert!(c.keeps(Vec3::new(3.9, 0.5, 1.0)));
        assert!(!c.keeps(Vec3::new(2.0, 2.0, 1.0)));
        c.turn = std::f32::consts::FRAC_PI_2;
        assert!(
            c.keeps(Vec3::new(2.0, 2.0, 1.0)),
            "the long side lies along Y"
        );
        assert!(!c.keeps(Vec3::new(3.9, 0.5, 1.0)));
        assert!(c.may_show(&b) && !c.holds(&b));
    }

    #[test]
    fn kept_bounds_of_a_slanted_cut_and_of_nothing() {
        let all = Aabb {
            min: Vec3::ZERO,
            max: Vec3::new(4.0, 4.0, 1.0),
        };
        let cut = |d: f32| Clip {
            bx: None,
            turn: 0.0,
            plane: Some(HalfSpace {
                n: Vec3::new(1.0, 1.0, 0.0).normalize(),
                d,
            }),
        };
        let b = cut(2.0 / 2f32.sqrt()).kept_bounds(&all).unwrap();
        assert!((b.max.x - 2.0).abs() < 2e-3 && (b.max.y - 2.0).abs() < 2e-3);
        assert!(cut(-1.0).kept_bounds(&all).is_none());
    }
}
