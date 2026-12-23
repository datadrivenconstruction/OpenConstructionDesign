// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Frame members against each other: which pair of bodies passes through one another. A member
//! that ends on another (a beam on a column, a brace on a rafter or a purlin) meets it and is no
//! crossing; neither are the two bars of an X, which cross in the middle by design. Every other
//! overlap is: a brace that runs through a purlin, a beam through a column.

use crate::links::{clash, Body};
use crate::{Error, Model};
use ddc_geom::mesh::Mesh;
use std::collections::HashMap;

type P = [f64; 3];

/// Two members whose bodies overlap besides their joints: (kind, id) of each and the middle of the
/// common box.
#[derive(Clone, Debug, PartialEq)]
pub struct Crossing {
    pub a: (&'static str, i64),
    pub b: (&'static str, i64),
    pub at: [f64; 3],
}

pub(crate) struct Axis {
    pub(crate) a: P,
    pub(crate) b: P,
    /// How far from the axis the body reaches, m.
    pub(crate) reach: f64,
    pub(crate) brace: bool,
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Nearest points of two segments: distance and the shares (0..1) along each.
pub fn segment_nearest(p1: [f64; 3], q1: [f64; 3], p2: [f64; 3], q2: [f64; 3]) -> (f64, f64, f64) {
    closest(p1, q1, p2, q2)
}

fn closest(p1: P, q1: P, p2: P, q2: P) -> (f64, f64, f64) {
    let (d1, d2, r) = (sub(q1, p1), sub(q2, p2), sub(p1, p2));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let eps = 1e-12;
    let (s, t);
    if a <= eps && e <= eps {
        (s, t) = (0.0, 0.0);
    } else if a <= eps {
        (s, t) = (0.0, (f / e).clamp(0.0, 1.0));
    } else {
        let c = dot(d1, r);
        if e <= eps {
            (s, t) = ((-c / a).clamp(0.0, 1.0), 0.0);
        } else {
            let b = dot(d1, d2);
            let denom = a * e - b * b;
            let mut s1 = if denom > eps { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut t1 = (b * s1 + f) / e;
            if t1 < 0.0 {
                t1 = 0.0;
                s1 = (-c / a).clamp(0.0, 1.0);
            } else if t1 > 1.0 {
                t1 = 1.0;
                s1 = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t) = (s1, t1);
        }
    }
    let c1 = [p1[0] + d1[0] * s, p1[1] + d1[1] * s, p1[2] + d1[2] * s];
    let c2 = [p2[0] + d2[0] * t, p2[1] + d2[1] * t, p2[2] + d2[2] * t];
    let d = sub(c1, c2);
    (dot(d, d).sqrt(), s, t)
}

/// Two members that meet (an end of one within reach of the other's axis) or the two bars of an
/// X, which cross in the middle by design: their overlap is a joint, no crossing.
pub(crate) fn joined(x: &Axis, y: &Axis) -> bool {
    let near = |p: P, o: &Axis| closest(p, p, o.a, o.b).0 <= o.reach;
    if near(x.a, y) || near(x.b, y) || near(y.a, x) || near(y.b, x) {
        return true;
    }
    let (_, s, t) = closest(x.a, x.b, y.a, y.b);
    x.brace && y.brace && (0.2..=0.8).contains(&s) && (0.2..=0.8).contains(&t)
}

/// Two members that both end on one column and overlap only within it: its node, not a crossing. The
/// beam and the brace of a node can end further apart than their own sections reach.
fn inside_shared_column(
    axes: &HashMap<(&'static str, i64), Axis>,
    (x, y): (&Axis, &Axis),
    min: P,
    max: P,
) -> bool {
    let columns = axes.iter().filter(|(k, _)| k.0 == "column");
    columns.map(|(_, c)| c).any(|c| {
        let on = |p: P| closest(p, p, c.a, c.b).0 <= c.reach;
        let ends = |m: &Axis| on(m.a) || on(m.b);
        let mut corners =
            (0..8usize).map(|n| [0, 1, 2].map(|i| if n & (1 << i) == 0 { min[i] } else { max[i] }));
        ends(x) && ends(y) && corners.all(on)
    })
}

fn body(m: &Mesh) -> Body {
    Body { pos: m.positions.iter().map(|p| [p.x, p.y, p.z]).collect(), tri: m.triangles.clone() }
}

impl Model {
    /// Axes of columns, beams and braces with the reach of their sections.
    pub(crate) fn member_axes(&self) -> Result<HashMap<(&'static str, i64), Axis>, Error> {
        let reach: HashMap<i64, f64> = self
            .member_types()?
            .into_iter()
            .map(|t| {
                let (b, h) = t.2.size();
                (t.0, b.hypot(h) / 2.0 + 0.03)
            })
            .collect();
        let z: HashMap<i64, f64> = self.level_list()?.into_iter().map(|l| (l.0, l.2)).collect();
        let lz = |l: i64| z.get(&l).copied().unwrap_or(0.0);
        let mut out = HashMap::new();
        let mut st = self.db.prepare(
            "SELECT id, level, COALESCE(top_level, level), mtype, x, y, base_offset, top_offset, COALESCE(tx, x), COALESCE(ty, y) FROM col",
        )?;
        let cols = st.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, [r.get::<_, f64>(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?]))
        })?;
        for c in cols {
            let (id, l, tl, t, v) = c?;
            let a = [v[0], v[1], lz(l) + v[2]];
            let b = [v[4], v[5], lz(tl) + v[3]];
            out.insert(("column", id), Axis { a, b, reach: reach.get(&t).copied().unwrap_or(0.3), brace: false });
        }
        for (kind, table, only_straight) in [("beam", "beam", true), ("brace", "brace", false)] {
            let filter = if only_straight { " WHERE bulge = 0" } else { "" };
            let mut st = self.db.prepare(&format!("SELECT id, level, mtype, ax, ay, az, bx, by, bz FROM {table}{filter}"))?;
            let rows = st.query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, [r.get::<_, f64>(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?]))
            })?;
            for x in rows {
                let (id, l, t, v) = x?;
                let e = lz(l);
                let (a, b) = ([v[0], v[1], v[2] + e], [v[3], v[4], v[5] + e]);
                out.insert((if kind == "beam" { "beam" } else { "brace" }, id), Axis { a, b, reach: reach.get(&t).copied().unwrap_or(0.3), brace: kind == "brace" });
            }
        }
        Ok(out)
    }

    /// Pairs of columns, beams and braces whose bodies overlap; at most `limit`. Members that meet
    /// (an end within reach of the other's axis) and the two bars of an X are not listed.
    pub fn member_crossings(&self, limit: usize) -> Result<Vec<Crossing>, Error> {
        let axes = self.member_axes()?;
        let (mut keys, mut bodies): (Vec<(&'static str, i64)>, Vec<Body>) = (vec![], vec![]);
        for (k, id, _, m) in self.member_meshes()? {
            keys.push((if k == "column" { "column" } else { "beam" }, id));
            bodies.push(body(&m));
        }
        for (k, id, m) in self.struct_meshes(None)? {
            if k == "brace" {
                keys.push(("brace", id));
                bodies.push(body(&m));
            }
        }
        // the sweep reports every body against itself and every pair twice
        let hits = clash(&bodies, &bodies, 0.005, 3 * bodies.len() + 4 * limit + 64);
        let mut out = vec![];
        for h in hits.into_iter().filter(|h| h.host < h.link) {
            let (ka, kb) = (keys[h.host], keys[h.link]);
            let (Some(x), Some(y)) = (axes.get(&ka), axes.get(&kb)) else {
                continue;
            };
            if joined(x, y) || inside_shared_column(&axes, (x, y), h.min, h.max) {
                continue;
            }
            out.push(Crossing { a: ka, b: kb, at: [0, 1, 2].map(|i| (h.min[i] + h.max[i]) / 2.0) });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use crate::{BeamJoin, BeamSpec, BraceSpec, ColumnSpec, Just, MemberShape, Model};

    /// A shallow beam and a brace that end on one column, further apart than their sections
    /// reach, overlap inside it; without the column the same pair is listed.
    #[test]
    fn a_beam_and_a_brace_meeting_inside_a_column_are_not_a_crossing() {
        let crossings = |column: bool| {
            let mut m = Model::open(":memory:").unwrap();
            let l0 = m.add_level("L1", 0.0).unwrap();
            let ty = |m: &mut Model, name: &str, b: f64, h: f64| {
                m.add_member_type(name, &MemberShape::Rect { b, h }, "Steel")
                    .unwrap()
            };
            let (ct, bt, dt) = (
                ty(&mut m, "c", 0.2, 0.2),
                ty(&mut m, "b", 0.12, 0.18),
                ty(&mut m, "d", 0.14, 0.14),
            );
            if column {
                m.add_column(&ColumnSpec {
                    level: l0,
                    top_level: None,
                    member_type: ct,
                    structural: true,
                    at: (0.0, 0.0),
                    base_offset: 0.0,
                    top_offset: 4.2,
                    rotation: 0.0,
                    top_at: None,
                })
                .unwrap();
            }
            m.add_beam(&BeamSpec {
                level: l0,
                member_type: bt,
                a: (0.0, 0.0, 3.92),
                b: (0.0, 2.6, 3.92),
                yjust: Just::Center,
                zjust: Just::Center,
                join_start: BeamJoin::None,
                join_end: BeamJoin::None,
                ..Default::default()
            })
            .unwrap();
            m.add_brace(&BraceSpec {
                level: l0,
                member_type: dt,
                a: (6.0, 0.0, 0.0),
                b: (0.0, 0.0, 3.78),
                start: None,
                end: None,
                rotation: 0.0,
            })
            .unwrap();
            m.member_crossings(10).unwrap().len()
        };
        assert_eq!((crossings(false), crossings(true)), (1, 0));
    }

    /// Two beams that run on over a column head do not end there: they are listed.
    #[test]
    fn two_beams_crossing_over_a_column_head_are_a_crossing() {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("L1", 0.0).unwrap();
        let shape = |b, h| MemberShape::Rect { b, h };
        let ct = m.add_member_type("c", &shape(0.2, 0.2), "Steel").unwrap();
        let bt = m.add_member_type("b", &shape(0.12, 0.18), "Steel").unwrap();
        m.add_column(&ColumnSpec {
            level: l0,
            top_level: None,
            member_type: ct,
            structural: true,
            at: (0.0, 0.0),
            base_offset: 0.0,
            top_offset: 4.2,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
        for (a, b) in [((-3.0, 0.0), (3.0, 0.0)), ((0.0, -3.0), (0.0, 3.0))] {
            m.add_beam(&BeamSpec {
                level: l0,
                member_type: bt,
                a: (a.0, a.1, 4.2),
                b: (b.0, b.1, 4.2),
                yjust: Just::Center,
                zjust: Just::Center,
                join_start: BeamJoin::None,
                join_end: BeamJoin::None,
                ..Default::default()
            })
            .unwrap();
        }
        assert_eq!(m.member_crossings(10).unwrap().len(), 1);
    }
}
