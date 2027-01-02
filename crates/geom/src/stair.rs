// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stairs: straight / L / U-shaped flights, the riser/tread rule (2R + T ∈ [0.60, 0.65] m),
//! landings, stringers; path-following railings with posts, balusters and a handrail.
//!
//! A flight is a profile in the (u along the flight, z) plane with a sawtooth of steps on top and an inclined slab
//! below (thickness along the normal), extruded by the width to the right of the direction. Volume = area × width.

use crate::brep::Solid;
use crate::math::{v2, v3, Tol, V2, V3};
use crate::mesh::Mesh;
use crate::poly;
use crate::profile::Profile;

pub mod run;

/// Bounds of the step rule, m.
pub const COMFORT: (f64, f64) = (0.60, 0.65);
/// Rule target when the tread is not given: T = 0.63 − 2R.
pub const COMFORT_TARGET: f64 = 0.63;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Straight,
    /// 90° turn on a square landing of the flight width.
    L {
        left: bool,
        first: Option<usize>,
    },
    /// 180° turn: landing of depth `landing`, gap between flights `gap`.
    U {
        left: bool,
        first: Option<usize>,
        gap: f64,
    },
    /// Spiral stair: sector treads around the core `core` out to `radius`, `turn` rad in total;
    /// `origin` is the core centre.
    Spiral {
        radius: f64,
        core: f64,
        turn: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StairDef {
    /// Midpoint of the bottom line of the first riser.
    pub origin: V2,
    /// Ascent direction of the first flight, rad.
    pub angle: f64,
    pub base_z: f64,
    pub height: f64,
    pub width: f64,
    pub max_riser: f64,
    /// Tread; None means by the rule 2R + T = 0.63.
    pub tread: Option<f64>,
    /// Landing depth of a U-stair (an L-stair always uses the flight width).
    pub landing: f64,
    /// Thickness of the flight slab (along the normal) and of the landing.
    pub thickness: f64,
    /// Stringers (width, height along the normal) on both sides outside the flight.
    pub stringer: Option<(f64, f64)>,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StairError {
    Input(&'static str),
    /// 2R + T outside [0.60, 0.65] m.
    Comfort {
        riser: f64,
        tread: f64,
        value: f64,
    },
    /// An L/U-stair flight shorter than two risers.
    Split {
        first: usize,
        total: usize,
    },
}

impl std::fmt::Display for StairError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            StairError::Input(why) => f.write_str(why),
            StairError::Comfort { riser, tread, value } => write!(
                f,
                "2 x riser + tread = {value:.3} m is outside the allowed {:.2}..{:.2} m (riser {riser:.3}, tread {tread:.3}); \
                 change the tread or the riser height",
                COMFORT.0, COMFORT.1
            ),
            StairError::Split { first, total } => write!(
                f,
                "each flight needs 2 risers or more: {first} of {total} risers are in the first flight; \
                 change the split, make the stair straight or lower the riser height"
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    /// Lower-left corner (on the first riser line).
    pub start: V2,
    pub dir: V2,
    pub width: f64,
    pub risers: usize,
    /// Elevation of the bottom of the first riser.
    pub z0: f64,
}

impl Flight {
    pub fn right(&self) -> V2 {
        v2(self.dir.y, -self.dir.x)
    }
    pub fn treads(&self) -> usize {
        self.risers - 1
    }
    /// Plan ring, counter-clockwise.
    pub fn ring(&self, tread: f64) -> Vec<V2> {
        let l = tread * self.treads() as f64;
        let (s, d, r) = (self.start, self.dir, self.right() * self.width);
        vec![s, s + r, s + r + d * l, s + d * l].pipe_ccw()
    }
}

trait Ccw {
    fn pipe_ccw(self) -> Vec<V2>;
}
impl Ccw for Vec<V2> {
    fn pipe_ccw(mut self) -> Vec<V2> {
        if poly::area(&self) < 0.0 {
            self.reverse();
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Landing {
    pub ring: Vec<V2>,
    pub top: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stair {
    pub risers: usize,
    pub riser: f64,
    pub tread: f64,
    pub flights: Vec<Flight>,
    pub landings: Vec<Landing>,
    /// Spiral stair treads: sectors around the core, with the top elevation of each.
    pub winders: Vec<Landing>,
    pub thickness: f64,
    pub stringer: Option<(f64, f64)>,
    pub shape: Shape,
    /// Landing depth of a U-stair.
    pub landing_depth: f64,
    /// Bottom and top elevations.
    pub z: (f64, f64),
    /// A spiral stands on a post round its core (see [`Shape::takes_post`]); off unless asked for.
    pub post: bool,
}

/// Widest spiral core, m, that is still a post; a wider one is an open well.
pub const POST_CORE: f64 = 0.2;

impl Shape {
    /// A spiral whose core is narrow enough to be a post.
    pub fn takes_post(&self) -> bool {
        matches!(self, Shape::Spiral { core, .. } if *core <= POST_CORE + 1e-9)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StairQty {
    pub risers: usize,
    pub treads: usize,
    pub riser: f64,
    pub tread: f64,
    /// 2R + T.
    pub comfort: f64,
    pub run_length: f64,
    pub flight_volume: f64,
    pub landing_volume: f64,
    pub stringer_volume: f64,
    /// The whole stair: flights, landings and stringers.
    pub volume: f64,
    /// Plan area of treads and landings.
    pub walk_area: f64,
}

fn right(d: V2) -> V2 {
    v2(d.y, -d.x)
}

impl StairDef {
    pub fn layout(&self) -> Result<Stair, StairError> {
        let fin = [
            self.height,
            self.width,
            self.max_riser,
            self.thickness,
            self.base_z,
            self.angle,
            self.landing,
        ];
        if fin.iter().any(|v| !v.is_finite()) {
            return Err(StairError::Input("non-finite value"));
        }
        if self.height <= 0.0 || self.width <= 0.0 || self.max_riser <= 0.0 || self.thickness <= 0.0
        {
            return Err(StairError::Input(
                "height, width, max riser, thickness must be > 0",
            ));
        }
        let n = (self.height / self.max_riser - 1e-9).ceil().max(1.0) as usize;
        if n > MAX_RISERS {
            return Err(StairError::Input(TOO_MANY_RISERS));
        }
        let r = self.height / n as f64;
        if let Shape::Spiral { radius, core, turn } = self.shape {
            if !(core > 0.0
                && radius > core
                && turn > 0.0
                && radius.is_finite()
                && turn.is_finite())
            {
                return Err(StairError::Input("spiral: 0 < core < radius and turn > 0"));
            }
        }
        // a spiral's going is its arc on the walk line, half way across the treads
        let t = match self.shape {
            Shape::Spiral { radius, core, turn } => (core + radius) / 2.0 * turn / n as f64,
            _ => self.tread.unwrap_or(COMFORT_TARGET - 2.0 * r),
        };
        if !(t.is_finite() && t > 0.0) {
            return Err(StairError::Input("tread must be > 0"));
        }
        let c = 2.0 * r + t;
        if c < COMFORT.0 - 1e-9 || c > COMFORT.1 + 1e-9 {
            return Err(StairError::Comfort {
                riser: r,
                tread: t,
                value: c,
            });
        }
        let d = v2(self.angle.cos(), self.angle.sin());
        let rt = right(d);
        let w = self.width;
        let p0 = self.origin - rt * (w / 2.0);
        let z0 = self.base_z;
        let fl = |start, dir, risers, z0| Flight {
            start,
            dir,
            width: w,
            risers,
            z0,
        };
        let split = |first: Option<usize>| -> Result<(usize, usize), StairError> {
            let k1 = first.unwrap_or(n.div_ceil(2));
            if k1 < 2 || n < k1 + 2 {
                return Err(StairError::Split {
                    first: k1,
                    total: n,
                });
            }
            Ok((k1, n - k1))
        };
        let rect = |o: V2, u: (f64, f64), v: (f64, f64)| -> Vec<V2> {
            vec![
                o + d * u.0 + rt * v.0,
                o + d * u.1 + rt * v.0,
                o + d * u.1 + rt * v.1,
                o + d * u.0 + rt * v.1,
            ]
            .pipe_ccw()
        };
        let winders: Vec<Landing> = match self.shape {
            Shape::Spiral { radius, core, turn } => {
                let theta = turn / n as f64;
                let c = self.origin;
                let arc = |rad: f64, a: f64, b: f64| -> Vec<V2> {
                    (0..=4)
                        .map(|j| {
                            let x = a + (b - a) * j as f64 / 4.0;
                            c + v2(x.cos(), x.sin()) * rad
                        })
                        .collect()
                };
                (0..n)
                    .map(|i| {
                        let a0 = self.angle + theta * i as f64;
                        let a1 = a0 + theta;
                        let mut ring = arc(radius, a0, a1);
                        ring.extend(arc(core, a1, a0));
                        Landing {
                            ring: ring.pipe_ccw(),
                            top: z0 + r * (i + 1) as f64,
                        }
                    })
                    .collect()
            }
            _ => vec![],
        };
        let (flights, landings) = match self.shape {
            Shape::Spiral { .. } => (vec![], vec![]),
            Shape::Straight => {
                if n < 2 {
                    return Err(StairError::Split { first: n, total: n });
                }
                (vec![fl(p0, d, n, z0)], vec![])
            }
            Shape::L { left, first } => {
                let (k1, k2) = split(first)?;
                let l1 = t * (k1 - 1) as f64;
                let zl = z0 + r * k1 as f64;
                let f2 = if left {
                    fl(p0 + d * l1, v2(-d.y, d.x), k2, zl)
                } else {
                    fl(p0 + d * (l1 + w) + rt * w, rt, k2, zl)
                };
                let land = Landing {
                    ring: rect(p0, (l1, l1 + w), (0.0, w)),
                    top: zl,
                };
                (vec![fl(p0, d, k1, z0), f2], vec![land])
            }
            Shape::U { left, first, gap } => {
                if !(gap.is_finite() && gap >= 0.0 && self.landing > 0.0) {
                    return Err(StairError::Input("U stair: gap >= 0, landing > 0"));
                }
                let (k1, k2) = split(first)?;
                let l1 = t * (k1 - 1) as f64;
                let zl = z0 + r * k1 as f64;
                let (s2, across) = if left {
                    (p0 + d * l1 - rt * gap, (-(w + gap), w))
                } else {
                    (p0 + d * l1 + rt * (2.0 * w + gap), (0.0, 2.0 * w + gap))
                };
                let land = Landing {
                    ring: rect(p0, (l1, l1 + self.landing), across),
                    top: zl,
                };
                (vec![fl(p0, d, k1, z0), fl(s2, -d, k2, zl)], vec![land])
            }
        };
        if let Some((sw, sh)) = self.stringer {
            if !(sw > 0.0 && sh > 0.0) {
                return Err(StairError::Input("stringer size must be > 0"));
            }
        }
        Ok(Stair {
            risers: n,
            riser: r,
            tread: t,
            flights,
            landings,
            winders,
            thickness: self.thickness,
            stringer: self.stringer,
            shape: self.shape,
            landing_depth: self.landing,
            z: (z0, z0 + self.height),
            post: false,
        })
    }
}

/// Area by the shoelace (Gauss) formula for points (u, z).
fn shoelace(p: &[(f64, f64)]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>()
        / 2.0
}

impl Stair {
    fn slope(&self) -> f64 {
        self.riser / self.tread
    }

    /// Vertical thickness of the inclined slab.
    fn waist(&self) -> f64 {
        self.thickness * (1.0 + self.slope().powi(2)).sqrt()
    }

    /// Whether the flight starts on a landing, and whether it ends at one.
    fn at_landings(&self, f: &Flight) -> (bool, bool) {
        let at = |z: f64| self.landings.iter().any(|l| (l.top - z).abs() < 1e-9);
        (at(f.z0), at(f.z0 + self.riser * f.risers as f64))
    }

    /// The part of the flight under the landing it ends at: (length, underside of the landing above
    /// the flight bottom). The last tread lies one riser below the landing, so without it the two
    /// touch only where the landing is thicker than a riser.
    fn under_landing(&self, f: &Flight) -> Option<(f64, f64)> {
        let top = self.riser * f.treads() as f64;
        let under = top + self.riser - self.thickness;
        if !self.at_landings(f).1 || under <= 1e-9 {
            return None;
        }
        let depth = match self.shape {
            Shape::U { .. } => self.landing_depth,
            _ => f.width,
        };
        let long = ((under - top + self.waist()) / self.slope()).min(depth);
        (long > 1e-9).then_some((long, under))
    }

    /// Plan ring of the whole flight, with its part under a landing; the walked part is [`Flight::ring`].
    pub fn flight_ring(&self, f: &Flight) -> Vec<V2> {
        let under = self.under_landing(f).map_or(0.0, |u| u.0);
        let l = self.tread * f.treads() as f64 + under;
        let (s, d, r) = (f.start, f.dir, f.right() * f.width);
        vec![s, s + r, s + r + d * l, s + d * l].pipe_ccw()
    }

    /// Flight profile (u, z measured from the flight bottom), counter-clockwise.
    pub fn flight_profile(&self, f: &Flight) -> Vec<(f64, f64)> {
        let (r, t) = (self.riser, self.tread);
        let m = f.treads();
        let (l, top) = (t * m as f64, r * m as f64);
        let mut p = self.flight_bottom(f);
        if let Some((long, under)) = self.under_landing(f) {
            p.extend([(l + long, under), (l, under)]);
        }
        p.push((l, top));
        for i in (1..m).rev() {
            p.push((t * i as f64, r * (i + 1) as f64));
            p.push((t * i as f64, r * i as f64));
        }
        p.push((0.0, r));
        p.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        p
    }

    /// Flight top for sections: polyline (u, h) with vertical risers.
    pub fn flight_top(&self, f: &Flight) -> Vec<(f64, f64)> {
        let (r, t) = (self.riser, self.tread);
        let l = t * f.treads() as f64;
        let mut p = vec![(0.0, r)];
        for i in 1..f.treads() {
            p.push((t * i as f64, r * i as f64));
            p.push((t * i as f64, r * (i + 1) as f64));
        }
        p.push((l, r * f.treads() as f64));
        if let Some((long, under)) = self.under_landing(f) {
            p.extend([(l, under), (l + long, under)]);
        }
        p
    }

    /// Flight underside for sections: polyline (u, h). A flight from a landing starts at the
    /// underside of the landing, one from the floor on the floor.
    pub fn flight_bottom(&self, f: &Flight) -> Vec<(f64, f64)> {
        let end = self.tread * f.treads() as f64 + self.under_landing(f).map_or(0.0, |u| u.0);
        let floor = if self.at_landings(f).0 {
            -self.thickness
        } else {
            0.0
        };
        let (s, dv) = (self.slope(), self.waist());
        let u0 = (dv + floor) / s;
        if u0 < end && s * end - dv > floor {
            vec![(0.0, floor), (u0, floor), (end, s * end - dv)]
        } else {
            vec![(0.0, floor), (end, floor)]
        }
    }

    /// Stringer profile (u, z measured from the flight bottom), counter-clockwise; it ends `cut`
    /// before the flight. One that starts at a landing reaches down beside the landing, so the two meet.
    fn stringer_profile(&self, f: &Flight, (sw, sh): (f64, f64), cut: f64) -> Vec<(f64, f64)> {
        let s = self.slope();
        let l = self.tread * f.treads() as f64 - cut;
        let hv = sh * (1.0 + s * s).sqrt();
        let (r, top_end) = (self.riser, self.riser + s * l);
        let from_landing = self.at_landings(f).0;
        let floor = if from_landing { -sh } else { 0.0 };
        let under = |u: f64| r - hv + s * u;
        let mut p = if under(0.0) < floor {
            let ub = (floor - under(0.0)) / s;
            if ub >= l {
                vec![(0.0, floor), (l, floor)]
            } else {
                vec![(0.0, floor), (ub, floor), (l, under(l))]
            }
        } else if from_landing && under(0.0) > -sh / 2.0 && sw < l {
            // shallower than a riser: a foot as wide as the stringer goes down to the landing
            vec![(0.0, floor), (sw, floor), (sw, under(sw)), (l, under(l))]
        } else {
            vec![(0.0, under(0.0)), (l, under(l))]
        };
        p.extend([(l, top_end), (0.0, r)]);
        p
    }

    /// Side of the flights (0 left, 1 right) that turns round the landing; the other is the well.
    fn outer_side(&self) -> Option<usize> {
        match self.shape {
            Shape::L { left, .. } | Shape::U { left, .. } => Some(left as usize),
            _ => None,
        }
    }

    /// Stringers of a flight: profile, distance of the near face from the left edge, width.
    /// Those in the well of a U share its gap; in an L the lower one stops against the upper one.
    fn stringers(&self, f: &Flight) -> Vec<(Vec<(f64, f64)>, f64, f64)> {
        let Some((sw, sh)) = self.stringer else {
            return vec![];
        };
        let mut out = vec![];
        for side in 0..2 {
            let well = self.outer_side().is_some_and(|o| o != side);
            let (mut w, mut cut) = (sw, 0.0);
            match self.shape {
                Shape::U { gap, .. } if well => w = sw.min(gap / 2.0),
                Shape::L { .. } if well && self.at_landings(f).1 => cut = sw,
                _ => {}
            }
            if w < 1e-3 {
                continue;
            }
            let at = if side == 0 { -w } else { f.width };
            out.push((self.stringer_profile(f, (w, sh), cut), at, w));
        }
        out
    }

    /// Width of the inner stringers of a U whose gap is too small for the width set; 0: left out.
    pub fn narrow_stringer(&self) -> Option<f64> {
        let (Some((sw, _)), Shape::U { gap, .. }) = (self.stringer, self.shape) else {
            return None;
        };
        let w = gap / 2.0;
        (w < sw - 1e-9).then_some(if w < 1e-3 { 0.0 } else { w })
    }

    /// Stringers of one flight, the same for each.
    pub fn stringers_per_flight(&self) -> usize {
        self.flights.first().map_or(0, |f| self.stringers(f).len())
    }

    /// Stringers round the landing, from the end of one flight to the start of the next: plan
    /// ring and top; each is as deep as the stringer section.
    pub fn landing_stringers(&self) -> Vec<(Vec<V2>, f64)> {
        let (Some((sw, _)), Some(outer), Some(f), Some(land)) = (
            self.stringer,
            self.outer_side(),
            self.flights.first(),
            self.landings.first(),
        ) else {
            return vec![];
        };
        // the landing in (u from the flight's end, v from its left edge)
        let (o, d, r) = (
            f.start + f.dir * (self.tread * f.treads() as f64),
            f.dir,
            f.right(),
        );
        let (mut deep, mut v0, mut v1) = (0f64, f64::MAX, f64::MIN);
        for p in &land.ring {
            let q = *p - o;
            deep = deep.max(q.dot(d));
            v0 = v0.min(q.dot(r));
            v1 = v1.max(q.dot(r));
        }
        let rect = |u: (f64, f64), v: (f64, f64)| -> Vec<V2> {
            let at = |u: f64, v: f64| o + d * u + r * v;
            vec![at(u.0, v.0), at(u.0, v.1), at(u.1, v.1), at(u.1, v.0)].pipe_ccw()
        };
        let mut rings = vec![];
        let both = matches!(self.shape, Shape::U { .. });
        if both || outer == 0 {
            rings.push(rect((0.0, deep + sw), (v0 - sw, v0)));
        }
        rings.push(rect((deep, deep + sw), (v0, v1)));
        if both || outer == 1 {
            rings.push(rect((0.0, deep + sw), (v1, v1 + sw)));
        }
        rings.into_iter().map(|ring| (ring, land.top)).collect()
    }

    pub fn quantities(&self) -> StairQty {
        let mut fv = 0.0;
        let mut sv = 0.0;
        let mut run = 0.0;
        let mut walk = 0.0;
        for f in &self.flights {
            fv += shoelace(&self.flight_profile(f)) * f.width;
            sv += self
                .stringers(f)
                .iter()
                .map(|(p, _, w)| shoelace(p) * w)
                .sum::<f64>();
            let l = self.tread * f.treads() as f64;
            run += l;
            walk += l * f.width;
        }
        run += self.tread * self.winders.len() as f64;
        let la: f64 = self
            .landings
            .iter()
            .chain(&self.winders)
            .map(|l| poly::area(&l.ring))
            .sum();
        let lv = la * self.thickness;
        if let Some((_, sh)) = self.stringer {
            sv += self
                .landing_stringers()
                .iter()
                .map(|(ring, _)| poly::area(ring) * sh)
                .sum::<f64>();
        }
        // a spiral's newel carries its treads as stringers carry a flight
        if let Some((r, z0, z1)) = self.spiral_newel() {
            sv += poly::area(&r) * (z1 - z0);
        }
        StairQty {
            risers: self.risers,
            treads: self.flights.iter().map(|f| f.treads()).sum::<usize>() + self.winders.len(),
            riser: self.riser,
            tread: self.tread,
            comfort: 2.0 * self.riser + self.tread,
            run_length: run,
            flight_volume: fv,
            landing_volume: lv,
            stringer_volume: sv,
            volume: fv + lv + sv,
            walk_area: walk + la,
        }
    }

    /// Bodies, one mesh each: every flight with its stringers, landings, winders, stringers round
    /// the landing; a spiral's post is the last.
    pub fn meshes(&self) -> Vec<Mesh> {
        let tol = Tol::default();
        let mut out = vec![];
        // profile (u, z) → extrusion by the width to the right of the direction
        let sweep = |p: &[(f64, f64)], o: V2, d: V2, z0: f64, w: f64| -> Option<Mesh> {
            let pts: Vec<V2> = p.iter().map(|q| v2(q.0, q.1)).collect();
            let pr = Profile::new(pts, vec![], tol).ok()?;
            let m = Solid::extrude(&pr, w, tol).triangulate().ok()?;
            let r = right(d);
            let mut m = m;
            for q in &mut m.positions {
                let xy = o + d * q.x + r * q.z;
                *q = v3(xy.x, xy.y, z0 + q.y);
            }
            Some(m)
        };
        for f in &self.flights {
            out.extend(sweep(
                &self.flight_profile(f),
                f.start,
                f.dir,
                f.z0,
                f.width,
            ));
            for (p, at, w) in self.stringers(f) {
                out.extend(sweep(&p, f.start + f.right() * at, f.dir, f.z0, w));
            }
        }
        for l in self.landings.iter().chain(&self.winders) {
            if let Ok(p) = Profile::new(l.ring.clone(), vec![], tol) {
                if let Ok(m) = Solid::extrude(&p, self.thickness, tol)
                    .translated_z(l.top - self.thickness)
                    .triangulate()
                {
                    out.push(m);
                }
            }
        }
        if let Some((_, sh)) = self.stringer {
            for (ring, top) in self.landing_stringers() {
                if let Ok(p) = Profile::new(ring, vec![], tol) {
                    out.extend(
                        Solid::extrude(&p, sh, tol)
                            .translated_z(top - sh)
                            .triangulate()
                            .ok(),
                    );
                }
            }
        }
        if let Some((r, z0, z1)) = self.spiral_newel() {
            if let Ok(p) = Profile::new(r, vec![], tol) {
                if let Ok(m) = Solid::extrude(&p, z1 - z0, tol)
                    .translated_z(z0)
                    .triangulate()
                {
                    out.push(m);
                }
            }
        }
        out
    }

    /// The core centre of a spiral: a tread ring is its outer arc from the nosing on, then the
    /// core arc back (see layout), so its first and last points lie on one ray from the centre.
    fn spiral_center(&self) -> Option<V2> {
        let Shape::Spiral { radius, core, .. } = self.shape else {
            return None;
        };
        let l = self.winders.first()?;
        let (o, i) = (*l.ring.first()?, *l.ring.last()?);
        Some((o * core - i * radius) * (1.0 / (core - radius)))
    }

    /// Whether a post stands in the core.
    pub fn has_post(&self) -> bool {
        self.post && self.shape.takes_post()
    }

    /// The newel of a spiral: the column round its core, bottom to top (ring, z0, z1).
    fn spiral_newel(&self) -> Option<(Vec<V2>, f64, f64)> {
        let Shape::Spiral { core, .. } = self.shape else {
            return None;
        };
        if !self.has_post() {
            return None;
        }
        let c = self.spiral_center()?;
        let ring = (0..16)
            .map(|k| {
                let a = std::f64::consts::TAU * k as f64 / 16.0;
                c + v2(a.cos(), a.sin()) * core
            })
            .collect();
        Some((ring, self.z.0, self.z.1))
    }

    /// A spiral edge at `rad` from the core centre: the nosing of every tread, then the top tread's end.
    fn spiral_edge(&self, rad: f64) -> Vec<V3> {
        let Some(c) = self.spiral_center() else {
            return vec![];
        };
        let at = |p: V2, z: f64| {
            let d = p - c;
            let q = c + d * (rad / d.len().max(1e-12));
            v3(q.x, q.y, z)
        };
        let mut out: Vec<V3> = self
            .winders
            .iter()
            .filter_map(|l| Some(at(*l.ring.first()?, l.top)))
            .collect();
        // the top tread's outer arc ends half way round its ring
        if let Some(l) = self.winders.last() {
            if let Some(&end) = l.ring.get((l.ring.len() / 2).saturating_sub(1)) {
                out.push(at(end, l.top));
            }
        }
        out
    }

    /// The steps as lines: both edges of every flight, the front of each tread across it, the
    /// rings of the landings and the winders.
    pub fn wire(&self) -> Vec<Vec<V3>> {
        let mut out = vec![];
        for f in &self.flights {
            let at = |u: f64, w: f64, z: f64| {
                let p = f.start + f.dir * u + f.right() * w;
                v3(p.x, p.y, z)
            };
            let z = |i: usize| f.z0 + self.riser * i as f64;
            for w in [0.0, f.width] {
                let step = |i: usize| (self.tread * i as f64, z(i), z(i + 1));
                out.push((0..f.risers).map(step).flat_map(|(u, a, b)| [at(u, w, a), at(u, w, b)]).collect());
            }
            for i in 0..f.risers {
                let u = self.tread * i as f64;
                out.push(vec![at(u, 0.0, z(i + 1)), at(u, f.width, z(i + 1))]);
            }
        }
        for l in self.landings.iter().chain(&self.winders) {
            out.push(l.ring.iter().chain(l.ring.first()).map(|p| v3(p.x, p.y, l.top)).collect());
        }
        out
    }

    /// Railing paths (left, right): the edge paths, and for a spiral its core and outer edges.
    pub fn rail_paths(&self) -> [Vec<V3>; 2] {
        match self.shape {
            // left of the ascent is the core side
            Shape::Spiral { radius, core, .. } => {
                [self.spiral_edge(core), self.spiral_edge(radius)]
            }
            _ => self.edge_paths(),
        }
    }

    /// Railing paths along the edges (left, right): points on the nosing line, landings along the edge.
    pub fn edge_paths(&self) -> [Vec<V3>; 2] {
        let (r, t) = (self.riser, self.tread);
        let edge = |f: &Flight, e: usize| -> (V3, V3) {
            let a = f.start + f.right() * (f.width * e as f64);
            let b = a + f.dir * (t * f.treads() as f64);
            (
                v3(a.x, a.y, f.z0 + r),
                v3(b.x, b.y, f.z0 + r * f.risers as f64),
            )
        };
        let mut out: [Vec<V3>; 2] = [vec![], vec![]];
        let Some(&f1) = self.flights.first() else {
            return out;
        };
        for (e, path) in out.iter_mut().enumerate() {
            let (a, b) = edge(&f1, e);
            path.extend([a, b]);
            let Some(f2) = self.flights.get(1) else {
                continue;
            };
            let zl = self.landings[0].top;
            let d = f1.dir;
            let rt = f1.right();
            let w = f1.width;
            let p0 = f1.start;
            let l1 = t * f1.treads() as f64;
            let corners: Vec<V2> = match self.shape {
                Shape::L { left: true, .. } if e == 1 => vec![p0 + d * (l1 + w) + rt * w],
                Shape::L { left: false, .. } if e == 0 => vec![p0 + d * (l1 + w)],
                Shape::U {
                    left: false, gap, ..
                } if e == 0 => {
                    let ld = self.landing_depth;
                    vec![
                        p0 + d * (l1 + ld),
                        p0 + d * (l1 + ld) + rt * (2.0 * w + gap),
                    ]
                }
                Shape::U {
                    left: true, gap, ..
                } if e == 1 => {
                    let ld = self.landing_depth;
                    vec![
                        p0 + d * (l1 + ld) + rt * w,
                        p0 + d * (l1 + ld) - rt * (gap + w),
                    ]
                }
                _ => vec![],
            };
            path.extend(corners.into_iter().map(|c| v3(c.x, c.y, zl)));
            let (a2, b2) = edge(f2, e);
            // the start of the second flight at the landing edge is at the landing elevation
            path.push(v3(a2.x, a2.y, zl));
            path.push(a2);
            path.push(b2);
            path.dedup_by(|x, y| (*x - *y).len() < 1e-9);
        }
        out
    }

    /// Plan view for cut elevation `cut_z`.
    pub fn plan(&self, cut_z: f64) -> StairPlan {
        if let Shape::Spiral { radius, core, turn } = self.shape {
            return self.spiral_plan(cut_z, radius, core, turn);
        }
        let (r, t) = (self.riser, self.tread);
        let mut p = StairPlan::default();
        let mut walk: Vec<V2> = vec![];
        let mut cut_at: Option<V2> = None;
        for f in &self.flights {
            p.outline.push(f.ring(t));
            let rw = f.right() * f.width;
            let c0 = f.start + rw * 0.5;
            if walk.last().map_or(true, |q| (*q - c0).len() > 1e-9) {
                walk.push(c0);
            }
            for i in 0..f.risers {
                let a = f.start + f.dir * (t * i as f64);
                let z = f.z0 + r * (i + 1) as f64;
                let seg = (a, a + rw);
                if z <= cut_z + 1e-9 {
                    p.below.push(seg);
                } else {
                    if cut_at.is_none() {
                        // break line: a diagonal across half of the tread
                        let u = (t * i as f64 - t * 0.5).max(0.0);
                        let a = f.start + f.dir * u;
                        let b = a + rw + f.dir * t;
                        p.cut = Some([a, a + (b - a) * 0.45 + f.dir * (t * 0.3), b]);
                        cut_at = Some(f.start + rw * 0.5 + f.dir * (u + t * 0.5));
                    }
                    p.above.push(seg);
                }
            }
            walk.push(f.start + rw * 0.5 + f.dir * (t * f.treads() as f64));
        }
        for l in &self.landings {
            p.outline.push(l.ring.clone());
        }
        // ascent arrow: along the walking line up to the break (or to the end)
        if let Some(c) = cut_at {
            let mut path = vec![walk[0]];
            let mut done = false;
            for w in walk.windows(2) {
                let (a, b) = (w[0], w[1]);
                let ab = b - a;
                let l2 = ab.dot(ab);
                let s = if l2 > 0.0 { (c - a).dot(ab) / l2 } else { -1.0 };
                let off = if l2 > 0.0 {
                    (c - a).cross(ab).abs() / l2.sqrt()
                } else {
                    1.0
                };
                if (0.0..=1.0).contains(&s) && off < 1e-6 {
                    path.push(c);
                    done = true;
                    break;
                }
                path.push(b);
            }
            if done {
                walk = path;
            }
        }
        p.head = arrow_head(&walk, t);
        p.arrow = walk;
        p
    }

    /// A spiral has no flights: a riser line per tread, the arrow along the walk line. Treads
    /// hidden by those a full turn away are left out.
    fn spiral_plan(&self, cut_z: f64, radius: f64, core: f64, turn: f64) -> StairPlan {
        use std::f64::consts::TAU;
        let mut p = StairPlan::default();
        let (Some(c), Some(&first)) = (self.spiral_center(), self.winders.first().and_then(|l| l.ring.first())) else {
            return p;
        };
        let n = self.winders.len();
        let theta = turn / n as f64;
        let a0 = (first - c).y.atan2((first - c).x);
        let at = |a: f64, rad: f64| c + v2((a0 + a).cos(), (a0 + a).sin()) * rad;
        let arc = |from: f64, to: f64, rad: f64| -> Vec<V2> {
            let k = ((to - from).abs() / (TAU / 48.0)).ceil().max(1.0) as usize;
            (0..=k).map(|i| at(from + (to - from) * i as f64 / k as f64, rad)).collect()
        };
        p.outline = if turn >= TAU - 1e-9 {
            [radius, core].iter().map(|&r| arc(0.0, TAU, r)[1..].to_vec()).collect()
        } else {
            let mut ring = arc(0.0, turn, radius);
            ring.extend(arc(turn, 0.0, core));
            vec![ring]
        };
        let cut = self.winders.iter().position(|l| l.top > cut_z + 1e-9);
        for (i, l) in self.winders.iter().enumerate() {
            let a = theta * i as f64;
            let hidden = match cut {
                Some(k) => i >= k && a >= TAU - 1e-9,
                None => a < turn - TAU - 1e-9,
            };
            if hidden {
                continue;
            }
            let seg = (at(a, core), at(a, radius));
            if l.top <= cut_z + 1e-9 {
                p.below.push(seg);
            } else {
                p.above.push(seg);
            }
        }
        let walk = (core + radius) / 2.0;
        let end = match cut {
            Some(k) => {
                let a = theta * k as f64;
                p.cut = Some([at(a, core), at(a + theta * 0.75, walk), at(a + theta, radius)]);
                a + theta * 0.5
            }
            None => turn,
        };
        // short of a whole turn, so that its two ends stay apart
        p.arrow = arc((end - TAU * 0.9).max(0.0), end, walk);
        p.head = arrow_head(&p.arrow, self.tread);
        p
    }
}

fn arrow_head(walk: &[V2], tread: f64) -> Option<[V2; 3]> {
    let [.., a, b] = walk[..] else { return None };
    let d = (b - a) * (1.0 / (b - a).len().max(1e-12));
    let n = v2(-d.y, d.x);
    let h = (tread * 0.6).min(0.25);
    Some([b - d * h + n * (h * 0.4), b, b - d * h - n * (h * 0.4)])
}

/// Stair plan: outlines, riser lines below/above the cut, break line, arrow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StairPlan {
    pub outline: Vec<Vec<V2>>,
    pub below: Vec<(V2, V2)>,
    pub above: Vec<(V2, V2)>,
    pub cut: Option<[V2; 3]>,
    pub arrow: Vec<V2>,
    pub head: Option<[V2; 3]>,
}

/// Railing along a path (bottom points: step nosings, landing or floor edge).
#[derive(Clone, Debug, PartialEq)]
pub struct Railing {
    pub path: Vec<V3>,
    pub height: f64,
    pub post_spacing: f64,
    pub baluster_spacing: f64,
    /// Side of the square cross-section of posts and balusters.
    pub post: f64,
    pub baluster: f64,
    /// Handrail: width × height.
    pub rail: (f64, f64),
}

/// Posts and balusters of one railing: 5 km at the usual spacing.
const MAX_BALUSTERS: f64 = 50_000.0;
/// Risers of one stair: a flight up 300 m.
pub(crate) const MAX_RISERS: usize = 2_000;
pub(crate) const TOO_MANY_RISERS: &str =
    "a stair has 1 to 2000 risers: lower the height or raise max_riser";

#[derive(Clone, Debug, PartialEq)]
pub struct RailingLayout {
    pub posts: Vec<V3>,
    pub balusters: Vec<V3>,
    /// Handrail axis (top of the railing).
    pub rail: Vec<V3>,
    pub length: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RailingQty {
    pub length: f64,
    pub posts: usize,
    pub balusters: usize,
    pub post_volume: f64,
    pub baluster_volume: f64,
    pub rail_volume: f64,
    /// The bottom rail between the posts.
    pub bottom_volume: f64,
}

/// Axis of the bottom rail above the path.
pub const BOTTOM_RAIL: f64 = 0.1;

/// From one post to the next: its ends on the path and how many balusters stand between them.
struct Span {
    a: V3,
    b: V3,
    balusters: usize,
}

impl Railing {
    pub fn check(&self) -> Result<(), &'static str> {
        let v = [
            self.height,
            self.post_spacing,
            self.baluster_spacing,
            self.post,
            self.baluster,
            self.rail.0,
            self.rail.1,
        ];
        if v.iter().any(|x| !(x.is_finite() && *x > 0.0)) {
            return Err("railing sizes and spacings must be > 0");
        }
        if self.rail.1 >= self.height {
            return Err("rail higher than railing");
        }
        if self.path.len() < 2
            || self
                .path
                .iter()
                .any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()))
        {
            return Err("railing path needs two finite points");
        }
        let long: f64 = self.path.windows(2).map(|w| (w[1] - w[0]).len()).sum();
        if long / self.post_spacing + long / self.baluster_spacing > MAX_BALUSTERS {
            return Err("a railing has 1 to 50000 posts and balusters: widen post_spacing or baluster_spacing, or shorten the path");
        }
        Ok(())
    }

    /// Half the side of the bottom rail; None for a railing too low to have one.
    pub fn bottom_rail(&self) -> Option<f64> {
        let half = (self.baluster * 0.8).max(0.008);
        (BOTTOM_RAIL + half < self.height - self.rail.1).then_some(half)
    }

    /// The path from post to post; a step straight up (a flight that starts at a landing) has none.
    fn spans(&self) -> Vec<Span> {
        let mut out = vec![];
        for w in self.path.windows(2) {
            let (a, b) = (w[0], w[1]);
            let l = (b - a).len();
            if l < 1e-12 || upright(a, b) {
                continue;
            }
            let n = ((l / self.post_spacing - 1e-9).ceil() as usize).max(1);
            for i in 1..=n {
                let p = a + (b - a) * (i as f64 / n as f64);
                let q = a + (b - a) * ((i - 1) as f64 / n as f64);
                let balusters = ((l / n as f64 / self.baluster_spacing - 1e-9).ceil() as usize).max(1) - 1;
                out.push(Span { a: q, b: p, balusters });
            }
        }
        out
    }

    /// Where a span's balusters stand, and the height their feet have above the path there with the
    /// run of the span in plan and its slope: they stand on the bottom rail, cut to its slope.
    fn feet(&self, s: &Span) -> (Vec<V3>, f64, V2, f64) {
        let p = v2(s.b.x - s.a.x, s.b.y - s.a.y);
        let l = p.len();
        let (d, slope) = (p * (1.0 / l), (s.b.z - s.a.z) / l);
        let low = self.bottom_rail().map_or(0.0, |half| BOTTOM_RAIL + half * (1.0 + slope * slope).sqrt());
        // no height between the bottom rail and the handrail: no baluster, drawn, counted or built
        let n = if self.height - self.rail.1 - low > 1e-9 { s.balusters } else { 0 };
        let at = (1..=n).map(|j| s.a + (s.b - s.a) * (j as f64 / (s.balusters + 1) as f64)).collect();
        (at, low, d, slope)
    }

    /// The pieces of the bottom rail, each from the face of one post to the face of the next.
    fn bottom_links(&self) -> Vec<(Link, f64, f64, f64)> {
        let Some(half) = self.bottom_rail() else { return vec![] };
        let up = v3(0.0, 0.0, BOTTOM_RAIL);
        self.spans()
            .iter()
            .filter_map(|s| {
                let link = Link::new(s.a + up, s.b + up);
                // posts stand square to the axes of the plan, not to the path
                let trim = self.post / 2.0 / link.d.x.abs().max(link.d.y.abs());
                let (from, to) = (trim, link.l - trim);
                (to - from > 1e-6).then_some((link, from, to, half))
            })
            .collect()
    }

    /// Posts at vertices and at spacing no greater than the given one; balusters evenly between posts.
    /// A step straight up stands on the post it has, and a path that comes back to its start has one
    /// post there.
    pub fn layout(&self) -> RailingLayout {
        let mut posts: Vec<V3> = vec![];
        let mut bal = vec![];
        let len: f64 = self.path.windows(2).map(|w| (w[1] - w[0]).len()).filter(|l| *l >= 1e-12).sum();
        if let Some(w) = self.path.windows(2).find(|w| (w[1] - w[0]).len() >= 1e-12) {
            posts.push(w[0]);
        }
        for s in self.spans() {
            bal.extend(self.feet(&s).0);
            posts.push(s.b);
        }
        if posts.len() > 2 && (posts[0] - posts[posts.len() - 1]).len() < 1e-6 {
            posts.pop();
        }
        let up = v3(0.0, 0.0, self.height - self.rail.1 / 2.0);
        RailingLayout {
            rail: self.path.iter().map(|p| *p + up).collect(),
            posts,
            balusters: bal,
            length: len,
        }
    }

    pub fn quantities(&self) -> RailingQty {
        let l = self.layout();
        let below = self.height - self.rail.1;
        let square = self.baluster * self.baluster;
        let baluster_volume: f64 = self
            .spans()
            .iter()
            .map(|s| {
                let (at, low, ..) = self.feet(s);
                square * (below - low) * at.len() as f64
            })
            .sum();
        let bottom_volume: f64 = self
            .bottom_links()
            .iter()
            .map(|(link, from, to, half)| 4.0 * half * half * (to - from) * (1.0 + link.s * link.s).sqrt())
            .sum();
        RailingQty {
            length: l.length,
            posts: l.posts.len(),
            balusters: l.balusters.len(),
            post_volume: l.posts.len() as f64 * self.post * self.post * below,
            baluster_volume,
            rail_volume: self.rail.0 * self.rail.1 * l.length,
            bottom_volume,
        }
    }

    /// Meshes of posts, balusters, the bottom rail and the handrail links (vertical side faces).
    pub fn meshes(&self) -> Vec<Mesh> {
        let l = self.layout();
        let below = self.height - self.rail.1;
        let square = |p: V3, s: f64| {
            let h = s / 2.0;
            [v2(-h, -h), v2(h, -h), v2(h, h), v2(-h, h)].map(|q| v2(p.x, p.y) + q)
        };
        let mut out: Vec<Mesh> = l.posts.iter().map(|p| box_mesh(&square(*p, self.post), &[p.z; 4], below)).collect();
        for s in self.spans() {
            let (at, low, d, slope) = self.feet(&s);
            for p in at {
                let ring = square(p, self.baluster);
                let foot = ring.map(|q| p.z + low + slope * (q - v2(p.x, p.y)).dot(d));
                let mut m = box_mesh(&ring, &foot, 1.0);
                for top in &mut m.positions[4..] {
                    top.z = p.z + below;
                }
                out.push(m);
            }
        }
        for (link, from, to, half) in self.bottom_links() {
            out.push(loft(&[link.section(from, half, half), link.section(to, half, half)], false));
        }
        self.rail_links(&mut out);
        out
    }

    /// One body per link of the handrail. The section stands square to the link, so a link is as big
    /// as section by length on any slope. Links that meet share one end face; where the path steps
    /// straight up, a vertical piece stands between them.
    fn rail_links(&self, out: &mut Vec<Mesh>) {
        let (hw, hh) = (self.rail.0 / 2.0, self.rail.1 / 2.0);
        let up = v3(0.0, 0.0, self.height - hh);
        let links: Vec<Link> = self
            .path
            .windows(2)
            .filter(|w| (w[1] - w[0]).len() > 1e-12)
            .map(|w| Link::new(w[0] + up, w[1] + up))
            .collect();
        let n = links.len();
        let closed = n > 2 && (links[0].a - links[n - 1].b).len() < 1e-6;
        let next = |k: usize| {
            if k + 1 < n {
                Some(k + 1)
            } else {
                closed.then_some(0)
            }
        };
        // sections of each link, from its start to its end
        let mut first: Vec<Vec<Section>> =
            links.iter().map(|l| vec![l.section(0.0, hw, hh)]).collect();
        let mut last: Vec<Vec<Section>> =
            links.iter().map(|l| vec![l.section(l.l, hw, hh)]).collect();
        let mut twisted = vec![false; n];
        for k in 0..n {
            let Some(j) = next(k) else { continue };
            let (a, b) = (&links[k], &links[j]);
            if a.upright || b.upright {
                continue;
            }
            if let Some(m) = Meeting::new(a, b, hw, hh) {
                last[k] = m.before.into_iter().chain([m.face]).collect();
                first[j] = [m.face].into_iter().chain(m.after).collect();
                if m.twisted {
                    twisted[k] = true;
                    twisted[j] = true;
                }
            }
        }
        for k in 0..n {
            if !links[k].upright {
                continue;
            }
            let before = if k > 0 {
                Some(k - 1)
            } else {
                closed.then_some(n - 1)
            }
            .filter(|&i| !links[i].upright);
            let after = next(k).filter(|&i| !links[i].upright);
            let (ring, half) = post_ring(
                &links[k],
                before.map(|i| links[i].d),
                after.map(|i| links[i].d),
                hw,
            );
            let mut z = vec![
                links[k].a.z - hh,
                links[k].a.z + hh,
                links[k].b.z - hh,
                links[k].b.z + hh,
            ];
            if let Some(i) = before {
                let l = &links[i];
                last[i] = vec![l.section(l.l - half.min(l.l / 2.0), hw, hh)];
                z.extend(last[i][0].map(|p| p.z));
            }
            if let Some(i) = after {
                let l = &links[i];
                first[i] = vec![l.section(half.min(l.l / 2.0), hw, hh)];
                z.extend(first[i][0].map(|p| p.z));
            }
            let (lo, hi) = z
                .iter()
                .fold((f64::MAX, f64::MIN), |(lo, hi), z| (lo.min(*z), hi.max(*z)));
            out.push(prism_mesh(&ring, lo, hi));
        }
        for (k, l) in links.iter().enumerate() {
            if !l.upright {
                let all: Vec<Section> = first[k].iter().chain(&last[k]).copied().collect();
                out.push(loft(&all, twisted[k]));
            }
        }
    }
}

/// Corners of a handrail section: right bottom, left bottom, left top, right top.
type Section = [V3; 4];

/// A straight piece of the handrail axis; `d` its direction in plan, `l` its length in plan,
/// `s` its slope.
struct Link {
    a: V3,
    b: V3,
    d: V2,
    l: f64,
    s: f64,
    upright: bool,
}

impl Link {
    fn new(a: V3, b: V3) -> Link {
        let p = v2(b.x - a.x, b.y - a.y);
        let l = p.len();
        if upright(a, b) {
            return Link {
                a,
                b,
                d: v2(1.0, 0.0),
                l: 0.0,
                s: 0.0,
                upright: true,
            };
        }
        Link {
            a,
            b,
            d: p * (1.0 / l),
            l,
            s: (b.z - a.z) / l,
            upright: false,
        }
    }

    fn point(&self, u: f64, left: f64, z: f64) -> V3 {
        let q = v2(self.a.x, self.a.y) + self.d * u + v2(-self.d.y, self.d.x) * left;
        v3(q.x, q.y, z)
    }

    /// Half the height of the section on a vertical line.
    fn tall(&self, hh: f64) -> f64 {
        hh * (1.0 + self.s * self.s).sqrt()
    }

    /// The section cut by a vertical plane square to the link at `u` from its start.
    fn section(&self, u: f64, hw: f64, hh: f64) -> Section {
        let (z, t) = (self.a.z + self.s * u, self.tall(hh));
        [(-hw, -t), (hw, -t), (hw, t), (-hw, t)].map(|(side, t)| self.point(u, side, z + t))
    }
}

/// The face that two links share, and the sections next to it where one runs over into the other.
struct Meeting {
    before: Vec<Section>,
    face: Section,
    after: Vec<Section>,
    twisted: bool,
}

impl Meeting {
    /// `None`: a hairpin, or a link shorter than its mitre; both end square.
    fn new(a: &Link, b: &Link, hw: f64, hh: f64) -> Option<Meeting> {
        let (cross, dot) = (a.d.cross(b.d), a.d.dot(b.d));
        if dot < -0.5 {
            return None;
        }
        let short = a.l.min(b.l);
        if cross.abs() < 1e-9 {
            // one line in plan: the mitre plane halves the angle between the slopes
            let n = |l: &Link| v2(-l.s, 1.0) * (1.0 / (1.0 + l.s * l.s).sqrt());
            let (p, q) = (n(a), n(b));
            let m = (p + q) * (hh / (1.0 + p.dot(q)));
            if m.x.abs() * 2.0 > short {
                return None;
            }
            let face = [(-hw, -1.0), (hw, -1.0), (hw, 1.0), (-hw, 1.0)]
                .map(|(side, t)| a.point(a.l + m.x * t, side, a.b.z + m.y * t));
            return Some(Meeting {
                before: vec![],
                face,
                after: vec![],
                twisted: false,
            });
        }
        // a turn: the upright plane halves the angle in plan
        let run = -hw * cross / (1.0 + dot);
        if run.abs() * 2.0 > short {
            return None;
        }
        let t = (a.tall(hh) + b.tall(hh)) / 2.0;
        let face = [(-1.0, -t), (1.0, -t), (1.0, t), (-1.0, t)].map(|(side, t)| {
            let u = run * side;
            a.point(a.l + u, side * hw, a.b.z + (a.s - b.s) * u / 2.0 + t)
        });
        // two slopes run over into each other within a hand's breadth, as a wreath does
        let twisted = a.s != b.s || a.s.abs() > 1e-9;
        let wreath = run.abs() + 2.0 * hw;
        let room = |l: &Link| twisted && wreath * 2.0 < l.l;
        Some(Meeting {
            before: if room(a) {
                vec![a.section(a.l - wreath, hw, hh)]
            } else {
                vec![]
            },
            face,
            after: if room(b) {
                vec![b.section(wreath, hw, hh)]
            } else {
                vec![]
            },
            twisted,
        })
    }
}

/// Plan ring of the vertical piece between two links, and how far from its axis the links end.
fn post_ring(at: &Link, before: Option<V2>, after: Option<V2>, hw: f64) -> (Vec<V2>, f64) {
    let c = v2(at.a.x, at.a.y);
    let left = |d: V2| v2(-d.y, d.x);
    let d = before.or(after).unwrap_or(v2(1.0, 0.0));
    let e = after.unwrap_or(d);
    let (cross, dot) = (d.cross(e), d.dot(e));
    if dot < -0.85 || cross.abs() < 1e-9 {
        let (u, v) = (d * hw, left(d) * hw);
        return (vec![c - u - v, c + u - v, c + u + v, c - u + v], hw);
    }
    let run = hw * cross.abs() / (1.0 + dot);
    let half = hw.max(run);
    let outside = left(d) * (-hw * cross.signum()) + d * run;
    let pts = vec![
        c - d * half + left(d) * hw,
        c - d * half - left(d) * hw,
        c + e * half + left(e) * hw,
        c + e * half - left(e) * hw,
        c + outside,
    ];
    (hull(pts), half)
}

/// Convex hull, counter-clockwise, without points on its sides.
fn hull(mut p: Vec<V2>) -> Vec<V2> {
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let half = |it: &mut dyn Iterator<Item = V2>| {
        let mut h: Vec<V2> = vec![];
        for q in it {
            while h.len() > 1 && (h[h.len() - 1] - h[h.len() - 2]).cross(q - h[h.len() - 1]) < 1e-9
            {
                h.pop();
            }
            if h.last().is_none_or(|l| (q - *l).len() > 1e-7) {
                h.push(q);
            }
        }
        h.pop();
        h
    };
    let mut lower = half(&mut p.iter().copied());
    lower.extend(half(&mut p.iter().rev().copied()));
    lower
}

/// Upright prism over a convex counter-clockwise ring.
fn prism_mesh(ring: &[V2], z0: f64, z1: f64) -> Mesh {
    let n = ring.len() as u32;
    let mut m = Mesh::default();
    for z in [z0, z1] {
        m.positions.extend(ring.iter().map(|p| v3(p.x, p.y, z)));
    }
    let mut add = |t: [u32; 3], face: u32| {
        m.triangles.push(t);
        m.face_of.push(face);
    };
    for i in 1..n - 1 {
        add([0, i + 1, i], 0);
        add([n, n + i, n + i + 1], 1);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        add([i, j, n + j], 2 + i);
        add([i, n + j, n + i], 2 + i);
    }
    m
}

/// Body through sections one after another. `twisted`: its faces need not be plane, so each is
/// parted at its middle and leans to neither side.
fn loft(all: &[Section], twisted: bool) -> Mesh {
    let mut m = Mesh::default();
    m.positions.extend(all.iter().flatten());
    let mut face = 0;
    let mut quad = |m: &mut Mesh, q: [u32; 4], mid: bool| {
        let t: Vec<[u32; 3]> = if mid {
            let c = q
                .iter()
                .fold(v3(0.0, 0.0, 0.0), |s, i| s + m.positions[*i as usize])
                * 0.25;
            let k = m.positions.len() as u32;
            m.positions.push(c);
            (0..4).map(|i| [q[i], q[(i + 1) % 4], k]).collect()
        } else {
            vec![[q[0], q[1], q[2]], [q[0], q[2], q[3]]]
        };
        m.face_of.extend(t.iter().map(|_| face));
        m.triangles.extend(t);
        face += 1;
    };
    let e = 4 * (all.len() as u32 - 1);
    quad(&mut m, [0, 3, 2, 1], false);
    quad(&mut m, [e, e + 1, e + 2, e + 3], false);
    for k in 0..all.len() as u32 - 1 {
        let (a, b) = (4 * k, 4 * k + 4);
        for i in 0..4 {
            let j = (i + 1) % 4;
            quad(&mut m, [a + i, a + j, b + j, b + i], twisted);
        }
    }
    m
}

/// A step straight up or down.
pub(crate) fn upright(a: V3, b: V3) -> bool {
    v2(b.x - a.x, b.y - a.y).len() < 1e-9
}

/// Prism over a quadrilateral (counter-clockwise) with per-vertex bottom elevations and height h.
fn box_mesh(r: &[V2; 4], z0: &[f64; 4], h: f64) -> Mesh {
    let mut m = Mesh::default();
    for i in 0..4 {
        m.positions.push(v3(r[i].x, r[i].y, z0[i]));
    }
    for i in 0..4 {
        m.positions.push(v3(r[i].x, r[i].y, z0[i] + h));
    }
    let f: [[u32; 3]; 12] = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    m.triangles = f.to_vec();
    m.face_of = (0..12u32).map(|i| i / 2).collect();
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(shape: Shape) -> StairDef {
        StairDef {
            origin: v2(0.0, 0.0),
            angle: 0.0,
            base_z: 0.0,
            height: 3.0,
            width: 1.2,
            max_riser: 0.18,
            tread: None,
            landing: 1.2,
            thickness: 0.15,
            stringer: None,
            shape,
        }
    }

    /// 17 risers: two edges of 34 points and 17 tread fronts, from the floor to 3 m, 16 treads long.
    #[test]
    fn the_wire_of_a_stair_goes_step_by_step_to_the_top() {
        let mut d = def(Shape::Straight);
        d.tread = Some(0.28);
        let w = d.layout().unwrap().wire();
        assert_eq!((w.len(), w[0].len(), w[2].len()), (19, 34, 2));
        let (a, b, c) = (w[0][0], w[0][2], w[0][33]);
        assert!((a.x, a.z) == (0.0, 0.0) && (b.x - 0.28).abs() < 1e-9 && (b.z - 3.0 / 17.0).abs() < 1e-9);
        assert!((c.x - 4.48).abs() < 1e-9 && (c.z - 3.0).abs() < 1e-9, "{c:?}");
        // an L adds the ring of its landing, closed
        d.shape = Shape::L { left: true, first: Some(9) };
        let w = d.layout().unwrap().wire();
        assert_eq!(w.len(), 2 * 2 + 17 + 1);
        assert!(w[21].len() == 5 && w[21].iter().all(|p| (p.z - 9.0 * 3.0 / 17.0).abs() < 1e-9));
    }

    #[test]
    fn straight_3000_gives_17_risers() {
        let s = def(Shape::Straight).layout().unwrap();
        assert_eq!(s.risers, 17);
        assert!((s.riser * 1000.0 - 176.470_588_235).abs() < 1e-6);
        assert_eq!(format!("{:.2}", s.riser * 1000.0), "176.47");
        let t = COMFORT_TARGET - 2.0 * 3.0 / 17.0;
        assert!((s.tread - t).abs() < 1e-15);
        let c = 2.0 * s.riser + s.tread;
        assert!((COMFORT.0..=COMFORT.1).contains(&c));
        let q = s.quantities();
        assert_eq!((q.risers, q.treads), (17, 16));
        assert!((q.run_length - 16.0 * t).abs() < 1e-12);
        // flight volume = profile area × width; matches the body
        let m = &s.meshes()[0];
        assert!(m.is_watertight());
        assert!((m.volume() - q.flight_volume).abs() < 1e-9 * q.flight_volume);
    }

    #[test]
    fn comfort_rule_rejects_bad_tread() {
        let mut d = def(Shape::Straight);
        d.tread = Some(0.20);
        assert!(matches!(d.layout(), Err(StairError::Comfort { .. })));
        d.tread = Some(0.28);
        assert!(d.layout().is_ok());
    }

    #[test]
    fn l_and_u_shapes() {
        for left in [true, false] {
            let s = def(Shape::L { left, first: None }).layout().unwrap();
            assert_eq!(s.flights.len(), 2);
            assert_eq!(s.flights[0].risers + s.flights[1].risers, 17);
            assert_eq!(s.landings.len(), 1);
            assert!((s.landings[0].top - 9.0 * s.riser).abs() < 1e-12);
            let q = s.quantities();
            assert!((q.landing_volume - 1.2 * 1.2 * 0.15).abs() < 1e-12);
            for m in s.meshes() {
                assert!(m.is_watertight());
                assert!(m.volume() > 0.0);
            }
            let p = s.edge_paths();
            // the outer edge goes around the landing corner, the inner one does not
            let (inner, outer) = if left { (0, 1) } else { (1, 0) };
            assert_eq!(p[inner].len(), 4);
            assert_eq!(p[outer].len(), 6);
            assert!((p[0].last().unwrap().z - 3.0).abs() < 1e-12);
            let u = def(Shape::U {
                left,
                first: None,
                gap: 0.1,
            })
            .layout()
            .unwrap();
            let q = u.quantities();
            assert!((q.landing_volume - 1.2 * 2.5 * 0.15).abs() < 1e-12);
            assert_eq!(u.edge_paths()[outer].len(), 7);
        }
    }

    #[test]
    fn spiral_winds_treads_round_the_core() {
        let mut d = def(Shape::Spiral {
            radius: 1.2,
            core: 0.3,
            turn: 4.2,
        });
        d.height = 2.8;
        d.max_riser = 0.2;
        d.base_z = 0.0;
        d.angle = 0.0;
        let s = d.layout().unwrap();
        assert_eq!(s.risers, 14);
        assert_eq!(s.winders.len(), 14);
        assert!(s.flights.is_empty() && s.landings.is_empty());
        assert!((s.winders.last().unwrap().top - 2.8).abs() < 1e-9);
        assert!(s.edge_paths().iter().all(|p| p.is_empty()));
        assert!(!s.meshes().is_empty());
        let q = s.quantities();
        assert!(q.walk_area > 0.0);
        assert!(
            COMFORT.0 <= q.comfort && q.comfort <= COMFORT.1,
            "{}",
            q.comfort
        );
    }

    #[test]
    fn spiral_treads_hang_on_a_newel_from_floor_to_top() {
        let mut d = def(Shape::Spiral {
            radius: 1.4,
            core: 0.2,
            turn: 4.2,
        });
        d.height = 2.8;
        d.max_riser = 0.2;
        d.base_z = 0.0;
        d.angle = 0.0;
        let mut s = d.layout().unwrap();
        let bare = s.quantities().volume;
        assert_eq!(
            s.meshes().len(),
            s.winders.len(),
            "no post unless asked for"
        );
        // a wide core is an open well even when a post is asked for
        let mut open = def(Shape::Spiral {
            radius: 2.2,
            core: 1.0,
            turn: 2.0,
        });
        (open.height, open.max_riser) = (2.8, 0.2);
        let mut open = open.layout().unwrap();
        let v = open.quantities().volume;
        open.post = true;
        assert_eq!(
            (open.meshes().len(), open.quantities().volume),
            (open.winders.len(), v)
        );
        s.post = true;
        assert!(s.quantities().volume > bare);
        let ms = s.meshes();
        let tall: Vec<&Mesh> = ms
            .iter()
            .filter(|m| {
                m.positions.iter().any(|p| p.z < 1e-9)
                    && m.positions.iter().any(|p| (p.z - 2.8).abs() < 1e-9)
            })
            .collect();
        assert_eq!(tall.len(), 1, "one column runs the whole rise");
        let n = tall[0];
        assert!(n.is_watertight());
        let (lo, hi) = n
            .positions
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                (lo.min(p.x), hi.max(p.x))
            });
        assert!(
            (hi - lo - 0.4).abs() < 0.02,
            "the column fills the core: {}",
            hi - lo
        );
        assert!(
            (s.quantities().stringer_volume - n.volume()).abs() < 1e-6,
            "its volume is counted"
        );
    }

    #[test]
    fn spiral_needs_a_core_inside_its_radius() {
        let mut d = def(Shape::Spiral {
            radius: 1.2,
            core: 0.0,
            turn: 4.2,
        });
        d.height = 2.8;
        d.max_riser = 0.2;
        assert!(matches!(d.layout(), Err(StairError::Input(_))));
    }

    #[test]
    fn a_spiral_is_drawn_in_plan() {
        let mut d = def(Shape::Spiral {
            radius: 1.4,
            core: 0.1,
            turn: std::f64::consts::TAU,
        });
        d.height = 2.8;
        d.max_riser = 0.18;
        d.base_z = 0.0;
        d.angle = 0.0;
        let s = d.layout().unwrap();
        let p = s.plan(1.2);
        assert_eq!(p.outline.len(), 2, "outer circle and core");
        assert_eq!((p.below.len(), p.above.len()), (6, 10), "one riser line per tread");
        let c = d.origin;
        assert!(p.below.iter().chain(&p.above).all(|(a, b)| ((*a - c).len() - 0.1).abs() < 1e-9 && ((*b - c).len() - 1.4).abs() < 1e-9));
        assert!(p.cut.is_some() && p.head.is_some());
        assert!(p.arrow.len() > 2 && p.arrow.iter().all(|q| ((*q - c).len() - 0.75).abs() < 1e-9));
        let whole = s.plan(10.0);
        assert_eq!((whole.below.len(), whole.above.len()), (16, 0));
        assert!(whole.cut.is_none() && whole.head.is_some());
    }

    #[test]
    fn plan_has_cut_and_arrow() {
        let s = def(Shape::Straight).layout().unwrap();
        let p = s.plan(1.2);
        // 1.2 / 0.17647 = 6.8 → 6 risers below the cut
        assert_eq!(p.below.len(), 6);
        assert_eq!(p.above.len(), 11);
        assert!(p.cut.is_some() && p.head.is_some());
        assert_eq!(p.arrow.len(), 2);
    }

    #[test]
    fn a_low_steep_railing_counts_the_balusters_it_has() {
        let r = Railing {
            path: vec![v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 2.0)],
            height: 0.17,
            post_spacing: 3.0,
            baluster_spacing: 0.12,
            post: 0.05,
            baluster: 0.02,
            rail: (0.05, 0.04),
        };
        let q = r.quantities();
        assert_eq!((q.posts, q.balusters, q.baluster_volume), (2, 0, 0.0));
        assert!(r.bottom_rail().is_some() && q.bottom_volume > 0.0);
        assert_eq!(r.meshes().len(), 2 + 1 + 1);
    }

    #[test]
    fn railing_posts_for_4_2_m_at_1_0() {
        let r = Railing {
            path: vec![v3(0.0, 0.0, 0.0), v3(4.2, 0.0, 0.0)],
            height: 0.9,
            post_spacing: 1.0,
            baluster_spacing: 0.12,
            post: 0.05,
            baluster: 0.02,
            rail: (0.05, 0.04),
        };
        let q = r.quantities();
        assert_eq!(q.posts, 6);
        // span 0.84 / 0.12 = 7 → 6 balusters in each of the 5 spans
        assert_eq!(q.balusters, 30);
        assert!((q.length - 4.2).abs() < 1e-12);
        assert!((q.rail_volume - 0.05 * 0.04 * 4.2).abs() < 1e-15);
        assert_eq!(r.meshes().len(), 6 + 30 + 5 + 1); // posts, balusters, bottom rail, handrail
        assert!(r
            .meshes()
            .iter()
            .all(|m| m.is_watertight() && m.volume() > 0.0));
    }

    /// A landing thinner than a riser lies above the last tread: the flight runs on under it, and
    /// the next flight starts at its underside, so the stair is one piece.
    #[test]
    fn flights_and_landings_touch() {
        for shape in [
            Shape::L {
                left: true,
                first: None,
            },
            Shape::U {
                left: false,
                first: None,
                gap: 0.1,
            },
        ] {
            for thickness in [0.1, 0.15, 0.25] {
                let mut d = def(shape);
                d.thickness = thickness;
                let s = d.layout().unwrap();
                let under = s.landings[0].top - thickness;
                let f = &s.flights[0];
                let l = s.tread * f.treads() as f64;
                let on_edge = |p: &[(f64, f64)], z0: f64, u: f64| {
                    // height of the profile on the line u, met by the edge of the landing
                    let z: Vec<f64> = p
                        .iter()
                        .filter(|q| (q.0 - u).abs() < 1e-9)
                        .map(|q| z0 + q.1)
                        .collect();
                    (
                        z.iter().copied().fold(f64::MAX, f64::min),
                        z.iter().copied().fold(f64::MIN, f64::max),
                    )
                };
                let p = s.flight_profile(f);
                let lies_under = p
                    .iter()
                    .any(|q| q.0 > l + 0.02 && (f.z0 + q.1 - under).abs() < 1e-9);
                let beside = on_edge(&p, f.z0, l).1 > under + 0.02;
                assert!(
                    lies_under || beside,
                    "{shape:?} {thickness}: flight 1 does not touch the landing"
                );
                let g = &s.flights[1];
                let q = on_edge(&s.flight_profile(g), g.z0, 0.0);
                assert!(
                    (q.0 - under).abs() < 1e-9,
                    "{shape:?} {thickness}: flight 2 starts at {q:?}"
                );
                let q = s.quantities();
                let v: f64 = s.meshes().iter().map(|m| m.volume()).sum();
                assert!((v - q.volume).abs() < 1e-9 * q.volume);
                assert!(s.meshes().iter().all(|m| m.is_watertight()));
            }
        }
    }

    fn rails(path: Vec<V3>) -> Railing {
        Railing {
            path,
            height: 0.9,
            post_spacing: 1.0,
            baluster_spacing: 0.12,
            post: 0.05,
            baluster: 0.02,
            rail: (0.05, 0.04),
        }
    }

    /// 4 m level and 5 m at a slope of 3:4, posts of 5 cm every metre, balusters of 2 cm: the bottom
    /// rail of 3.2 cm runs from post to post, the balusters stand on it.
    #[test]
    fn the_bottom_rail_is_a_body_between_the_posts() {
        let (half, below) = (0.016, 0.9 - 0.04);
        for (end, long, tall) in [(v3(4.0, 0.0, 0.0), 4.0, 1.0), (v3(4.0, 0.0, 3.0), 5.0, 1.25)] {
            let r = rails(vec![v3(0.0, 0.0, 0.0), end]);
            let q = r.quantities();
            let spans = long as usize;
            assert_eq!((q.posts, q.balusters), (spans + 1, spans * 8));
            // each metre of path has 1 / tall of it in plan, the post faces take 5 cm of that
            let run = 4.0 / spans as f64 - 0.05;
            let bottom = 4.0 * half * half * run * tall * spans as f64;
            assert!((q.bottom_volume - bottom).abs() < 1e-12, "{} by hand {bottom}", q.bottom_volume);
            let balusters = 0.0004 * (below - 0.1 - half * tall) * (spans * 8) as f64;
            assert!((q.baluster_volume - balusters).abs() < 1e-12, "{} by hand {balusters}", q.baluster_volume);
            let all: Vec<crate::csg::Body> = r.meshes().iter().map(|m| crate::csg::Body::from_mesh(m, 0)).collect();
            let total = q.post_volume + q.baluster_volume + q.rail_volume + q.bottom_volume;
            let v: f64 = all.iter().map(|b| b.volume()).sum();
            assert!((v - total).abs() < 1e-9, "{v} of {total}");
            // nothing twice along the bottom rail, nothing missing between post and baluster
            for i in 1..4000 {
                let x = 4.0 * (i as f64 + 0.317) / 4000.0;
                let q = v3(x, 0.003, x * end.z / 4.0 + 0.1);
                assert_eq!(all.iter().filter(|b| b.contains(q)).count(), 1, "at {q:?}");
            }
        }
        let low = Railing { height: 0.12, ..rails(vec![v3(0.0, 0.0, 0.0), v3(2.0, 0.0, 0.0)]) };
        assert!(low.bottom_rail().is_none() && low.quantities().bottom_volume == 0.0);
    }

    #[test]
    fn a_closed_railing_has_one_post_where_it_closes() {
        let r = rails(vec![
            v3(0.0, 0.0, 0.0),
            v3(3.0, 0.0, 0.0),
            v3(3.0, 2.0, 0.0),
            v3(0.0, 2.0, 0.0),
            v3(0.0, 0.0, 0.0),
        ]);
        assert_eq!(r.quantities().posts, 10);
    }

    /// Slope 3:4 for 5 m, then a level link at a right angle: the bodies hold what the schedule says.
    #[test]
    fn a_handrail_on_a_slope_is_as_big_as_its_schedule() {
        let r = rails(vec![
            v3(0.0, 0.0, 0.0),
            v3(4.0, 0.0, 3.0),
            v3(4.0, 2.0, 3.0),
        ]);
        let q = r.quantities();
        let mut m = vec![];
        r.rail_links(&mut m);
        let v: f64 = m.iter().map(|m| m.volume()).sum();
        assert!((q.rail_volume - 0.05 * 0.04 * 7.0).abs() < 1e-12);
        assert!((v - q.rail_volume).abs() < 1e-9, "{v} of {}", q.rail_volume);
    }

    /// Every stringer body has a face on the landing or on the stringer before it, and no two
    /// bodies of the stair share any room.
    #[test]
    fn stringers_reach_the_landing() {
        let l = |left| Shape::L { left, first: None };
        let u = |left, gap| Shape::U {
            left,
            first: None,
            gap,
        };
        for shape in [
            l(true),
            l(false),
            u(true, 0.2),
            u(false, 0.2),
            u(true, 0.06),
            u(false, 0.0),
        ] {
            for sh in [0.1, 0.2, 0.3] {
                let mut d = def(shape);
                d.stringer = Some((0.05, sh));
                let s = d.layout().unwrap();
                let what = format!("{shape:?} {sh}");
                let all = s.meshes();
                assert!(
                    all.iter().all(|m| m.is_watertight() && m.volume() > 0.0),
                    "{what}"
                );
                let v: f64 = all.iter().map(|m| m.volume()).sum();
                let q = s.quantities();
                assert!(
                    (v - q.volume).abs() < 1e-9 * q.volume,
                    "{what}: {v} of {}",
                    q.volume
                );
                let per = 1 + s.stringers_per_flight();
                assert_eq!(
                    all.len(),
                    2 * per + 1 + s.landing_stringers().len(),
                    "{what}"
                );
                let bodies: Vec<crate::csg::Body> = all
                    .iter()
                    .map(|m| crate::csg::Body::from_mesh(m, 0))
                    .collect();
                let zl = s.landings[0].top;
                // just inside each stringer where it leaves the landing, 1 mm either side of the joint
                for f in &s.flights {
                    let end = s.tread * f.treads() as f64;
                    let upper = f.z0 > 0.0;
                    for (_, at, w) in s.stringers(f) {
                        let well = s.outer_side() != Some((at > 0.0) as usize);
                        let in_l = well && matches!(shape, Shape::L { .. });
                        if in_l && upper {
                            continue;
                        }
                        // in the well of an L the lower one stops against the side of the upper one
                        let end = if in_l { end - w } else { end };
                        let joint = f.start
                            + f.right() * (at + w / 2.0)
                            + f.dir * if upper { 0.0 } else { end };
                        let meets = (1..100).any(|k| {
                            let z = zl - sh * k as f64 / 100.0;
                            [-1e-3, 1e-3].iter().all(|e| {
                                let q = joint + f.dir * *e;
                                bodies.iter().any(|b| b.contains(v3(q.x, q.y, z)))
                            })
                        });
                        assert!(meets, "{what}: gap at {joint:?}, upper flight {upper}");
                    }
                }
                let (mut lo, mut hi) = (v2(f64::MAX, f64::MAX), v2(f64::MIN, f64::MIN));
                for p in all.iter().flat_map(|m| &m.positions) {
                    lo = v2(lo.x.min(p.x), lo.y.min(p.y));
                    hi = v2(hi.x.max(p.x), hi.y.max(p.y));
                }
                for i in 0..24_000usize {
                    let at = |k: usize, n: usize| ((k % n) as f64 + 0.4137) / n as f64;
                    let q = v3(
                        lo.x + (hi.x - lo.x) * at(i, 40),
                        lo.y + (hi.y - lo.y) * at(i / 40, 40),
                        3.0 * at(i / 1600, 15),
                    );
                    assert!(
                        bodies.iter().filter(|b| b.contains(q)).count() < 2,
                        "{what}: two bodies at {q:?}"
                    );
                }
            }
        }
    }

    /// Each link of a handrail ends on the very corners the next one starts with, or on a vertical piece.
    #[test]
    fn a_handrail_has_no_step_where_slopes_meet() {
        let straight = vec![v3(0.0, 0.0, 0.0), v3(3.0, 0.0, 2.0), v3(5.0, 0.0, 2.0)];
        let turned = vec![
            v3(0.0, 0.0, 0.0),
            v3(3.0, 0.0, 2.0),
            v3(3.0, 2.0, 2.0),
            v3(5.0, 2.0, 0.5),
        ];
        for path in [straight, turned] {
            let r = rails(path);
            let q = r.quantities();
            let mut rail = vec![];
            r.rail_links(&mut rail);
            assert_eq!(rail.len(), r.path.len() - 1);
            for w in rail.windows(2) {
                let same = w[0]
                    .positions
                    .iter()
                    .filter(|p| w[1].positions.iter().any(|o| (**p - *o).len() < 1e-9));
                assert_eq!(same.count(), 4);
            }
            assert!(rail.iter().all(|m| m.is_watertight() && m.volume() > 0.0));
            let v: f64 = rail.iter().map(|m| m.volume()).sum();
            assert!(
                (v / q.rail_volume - 1.0).abs() < 1e-9,
                "{v} of {}",
                q.rail_volume
            );
        }
    }

    /// Both railings of L and U stairs: the step up from the landing is one upright piece that the
    /// links on both sides end on.
    #[test]
    fn a_stair_handrail_steps_up_in_one_vertical_piece() {
        for shape in [
            Shape::L {
                left: true,
                first: None,
            },
            Shape::L {
                left: false,
                first: None,
            },
            Shape::U {
                left: true,
                first: None,
                gap: 0.2,
            },
        ] {
            let s = def(shape).layout().unwrap();
            for path in s.edge_paths() {
                let r = rails(path);
                let q = r.quantities();
                let mut rail = vec![];
                r.rail_links(&mut rail);
                let steps = r.path.windows(2).filter(|w| upright(w[0], w[1])).count();
                assert_eq!(steps, 1);
                assert!(rail.iter().all(|m| m.is_watertight() && m.volume() > 0.0));
                let post = crate::csg::Body::from_mesh(&rail[0], 0);
                let ends = rail[1..]
                    .iter()
                    .filter(|m| {
                        let on = |e: f64| {
                            let k = r.path.windows(2).position(|w| upright(w[0], w[1])).unwrap();
                            let c = r.path[k];
                            m.positions
                                .iter()
                                .filter(|p| {
                                    let mid = v3(c.x, c.y, p.z);
                                    let q = mid + (**p - mid) * e;
                                    let inner = if p.z
                                        > (post_top(&rail[0]) + post_bottom(&rail[0])) / 2.0
                                    {
                                        -1e-4
                                    } else {
                                        1e-4
                                    };
                                    post.contains(v3(q.x, q.y, p.z + inner))
                                })
                                .count()
                        };
                        on(0.98) >= 4
                    })
                    .count();
                assert_eq!(ends, 2, "{shape:?}");
            }
        }
    }

    fn post_top(m: &Mesh) -> f64 {
        m.positions.iter().map(|p| p.z).fold(f64::MIN, f64::max)
    }

    fn post_bottom(m: &Mesh) -> f64 {
        m.positions.iter().map(|p| p.z).fold(f64::MAX, f64::min)
    }
}
