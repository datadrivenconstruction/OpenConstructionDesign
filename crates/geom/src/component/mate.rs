// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mates between nested parts by named references:
//! ```text
//! mate flush Leg.Top Plate.Bottom        # two planes coincide
//! mate distance 5mm Base.Right Lid.Left  # B lies this far along A's axis
//! mate axis Plate.Bore Pin.Shank         # two axes in line
//! mate angle 30deg Base.Front Arm.Front  # counter-clockwise in plan
//! ```
//! A side is `<part>.<name>` or a plane of the family itself. A name is a reference plane, a
//! round body (its axis) or a connector. Parts only turn in plan. Face mates say turns outright;
//! what they leave open the places decide (damped Gauss-Newton), and at a given turn the places
//! are linear equations. Held directions and repeats are counted by the rank of all equations in
//! places and turns together, and conflicts found by `ddc_solver`, so the order of the lines does
//! not matter. What the mates leave open stays where `at` and `rot` put it, the part named first
//! staying the longest.

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};

use ddc_solver::{gauss, min_conflict_set, RowSpace};

use super::expr::{self, Expr, ANGLE, LENGTH};
use super::{Axis, Family, FamilyError, Profile, Resolved, Shape};
use crate::math::{v3, V3};

const TOL: f64 = 1e-6;

#[derive(Clone, Debug, PartialEq)]
pub enum MateKind {
    Flush,
    Distance(Expr),
    Axis,
    Angle(Expr),
}

/// One side of a mate; `part` is a nest, `None` the family itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub part: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mate {
    pub kind: MateKind,
    pub a: Side,
    pub b: Side,
}

impl Mate {
    pub fn label(&self) -> String {
        let side = |s: &Side| match &s.part {
            Some(p) => format!("{p}.{}", s.name),
            None => s.name.clone(),
        };
        let v = |e: &Expr| match e {
            Expr::Var(n) => n.clone(),
            Expr::Num(q) => expr::literal(*q),
            _ => "(…)".into(),
        };
        let kind = match &self.kind {
            MateKind::Flush => "flush".to_string(),
            MateKind::Distance(e) => format!("distance {}", v(e)),
            MateKind::Axis => "axis".to_string(),
            MateKind::Angle(e) => format!("angle {}", v(e)),
        };
        format!("mate {kind} {} {}", side(&self.a), side(&self.b))
    }
}

/// `mate <flush | axis> <a> <b>` or `mate <distance | angle> <value> <a> <b>`.
pub(super) fn parse(rest: &str) -> Result<Mate, String> {
    let usage = "mate flush|axis <a> <b>, or mate distance|angle <value> <a> <b>";
    let w: Vec<&str> = rest.split_whitespace().collect();
    let side = |s: &str| match s.split_once('.') {
        Some((p, n)) => Side { part: Some(p.to_string()), name: n.to_string() },
        None => Side { part: None, name: s.to_string() },
    };
    let (kind, a, b) = match w.as_slice() {
        ["flush", a, b] => (MateKind::Flush, *a, *b),
        ["axis", a, b] => (MateKind::Axis, *a, *b),
        ["distance", v, a, b] => (MateKind::Distance(super::ex(v)?), *a, *b),
        ["angle", v, a, b] => (MateKind::Angle(super::ex(v)?), *a, *b),
        _ => return Err(usage.into()),
    };
    let (a, b) = (side(a), side(b));
    if a.part == b.part {
        return Err("a mate joins two different parts, or a part and a plane of the family".into());
    }
    Ok(Mate { kind, a, b })
}

/// What a named reference is, in the coordinates of its own part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RefGeo {
    Plane(Axis, f64),
    Line(V3, Axis),
}

fn unit(a: Axis) -> V3 {
    match a {
        Axis::X => v3(1.0, 0.0, 0.0),
        Axis::Y => v3(0.0, 1.0, 0.0),
        Axis::Z => v3(0.0, 0.0, 1.0),
    }
}

/// Angle of an axis in plan; `None` for the vertical.
fn heading(a: Axis) -> Option<f64> {
    match a {
        Axis::X => Some(0.0),
        Axis::Y => Some(FRAC_PI_2),
        Axis::Z => None,
    }
}

fn turn(p: V3, yaw: f64) -> V3 {
    let (s, c) = yaw.sin_cos();
    v3(c * p.x - s * p.y, s * p.x + c * p.y, p.z)
}

/// A point of an axis along `dir` from its two cross coordinates.
fn on_axis(dir: Axis, c1: f64, c2: f64) -> V3 {
    match dir {
        Axis::Z => v3(c1, c2, 0.0),
        Axis::X => v3(0.0, c1, c2),
        Axis::Y => v3(c1, 0.0, c2),
    }
}

fn length(e: &Expr, r: &Resolved) -> Result<f64, String> {
    let q = e.eval(&|s| r.nums.get(s).copied())?;
    if !expr::zero_fits(q, LENGTH) {
        return Err(format!("expected a length, got {}", q.d));
    }
    Ok(q.v)
}

/// The named reference of family `f`: a plane, the axis of a round body or of a connector.
pub fn named(f: &Family, r: &Resolved, name: &str) -> Result<RefGeo, String> {
    let planes = f.refs.iter().map(|p| (&p.name, p.axis)).chain(f.ext.free_refs.iter().map(|p| (&p.name, p.axis)));
    if let Some((_, axis)) = planes.into_iter().find(|p| p.0 == name) {
        let c = r.num(name).ok_or_else(|| format!("{name} has no value"))?;
        return Ok(RefGeo::Plane(axis, c));
    }
    if let Some(s) = f.solids.iter().find(|s| s.name == name) {
        let found = match &s.shape {
            Shape::Extrude { profile: Profile::Circle([x, y, _]), dir, .. }
            | Shape::Extrude { profile: Profile::Ring([x, y, _, _]), dir, .. } => Some((*dir, x, y)),
            Shape::Loft { sections, dir, skin: None, .. } => match sections.first() {
                Some(Profile::Circle([x, y, _])) | Some(Profile::Ring([x, y, _, _])) => Some((*dir, x, y)),
                _ => None,
            },
            Shape::Revolve { axis: [x, y], dir, skin: None, .. } => Some((*dir, x, y)),
            _ => None,
        };
        let (dir, x, y) = found.ok_or_else(|| format!("{name} is not round, so it has no axis"))?;
        return Ok(RefGeo::Line(on_axis(dir, length(x, r)?, length(y, r)?), dir));
    }
    if let Some(c) = f.connectors.iter().find(|c| c.name == name) {
        let at = v3(length(&c.at[0], r)?, length(&c.at[1], r)?, length(&c.at[2], r)?);
        let mut d = [0.0; 3];
        for (k, e) in c.dir.iter().enumerate() {
            d[k] = e.eval(&|s| r.nums.get(s).copied())?.v.abs();
        }
        let l = d[0].hypot(d[1]).hypot(d[2]);
        let dir = [Axis::X, Axis::Y, Axis::Z]
            .into_iter()
            .zip(d)
            .find(|x| l > 0.0 && x.1 / l > 1.0 - 1e-9)
            .ok_or_else(|| format!("connector {name} does not point along x, y or z"))?;
        return Ok(RefGeo::Line(at, dir.0));
    }
    Err(format!("{} has no reference plane, round body or connector named {name}", f.name))
}

/// A part a mate or the family places, before the mates move it.
pub(super) struct Body {
    pub name: String,
    pub at: [f64; 3],
    pub rot: f64,
}

/// A side of a mate with its part's index (`None`: the family) and its geometry.
struct End {
    part: Option<usize>,
    geo: RefGeo,
}

impl End {
    fn dir(&self) -> Axis {
        match self.geo {
            RefGeo::Plane(a, _) | RefGeo::Line(_, a) => a,
        }
    }
    /// The point the equations hold on, in the part's own coordinates.
    fn point(&self) -> V3 {
        match self.geo {
            RefGeo::Plane(a, c) => unit(a) * c,
            RefGeo::Line(p, _) => p,
        }
    }
}

/// What the mates make of the parts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MateReport {
    /// Part name to position (definition coordinates) and turn in plan, rad.
    pub places: BTreeMap<String, ([f64; 3], f64)>,
    /// Parts not fully held: directions they can still slide in (x, y, z) and whether they can turn.
    pub free: Vec<(String, [bool; 3], bool)>,
    /// Mates that say again what earlier ones say, with those earlier ones.
    pub redundant: Vec<(String, Vec<String>)>,
    /// What each mate joins (`None`: the family) and the direction it holds along, axes first:
    /// the way the two come apart.
    pub joins: Vec<(Option<String>, Option<String>, V3)>,
}

fn fail(labels: &[String]) -> FamilyError {
    FamilyError::Param { name: "mate".into(), msg: format!("mates conflict: {}", labels.join("; ")) }
}

fn bad(m: &Mate, msg: impl std::fmt::Display) -> FamilyError {
    FamilyError::Param { name: m.label(), msg: msg.to_string() }
}

/// The angle equal to `a` modulo a half turn that is nearest to `near`.
fn nearest(a: f64, near: f64) -> f64 {
    a + ((near - a) / PI).round() * PI
}

struct Row {
    a: Vec<f64>,
    b: f64,
}

/// Solves `rows` (some of them dependent) with what they leave open taken from `prefer`
/// (variable, value) in order; `None` when an equation cannot hold.
fn solve_rows(n: usize, rows: &[&Row], prefer: &[(usize, f64)]) -> Option<Vec<f64>> {
    let mut space = RowSpace::default();
    let (mut a, mut b) = (vec![], vec![]);
    for r in rows {
        if space.add(&r.a) {
            a.extend_from_slice(&r.a);
            b.push(r.b);
        }
    }
    for &(k, v) in prefer {
        let mut e = vec![0.0; n];
        e[k] = 1.0;
        if space.add(&e) {
            a.extend(e);
            b.push(v);
        }
    }
    let x = gauss(a, b, n);
    let holds = rows.iter().all(|r| (r.a.iter().zip(&x).map(|(p, q)| p * q).sum::<f64>() - r.b).abs() < TOL);
    holds.then_some(x)
}

/// The order mates are read in, so that the result and its words do not depend on the text's.
fn rank_of(m: &Mate) -> (u8, String) {
    let k = match m.kind {
        MateKind::Axis => 0,
        MateKind::Flush => 1,
        MateKind::Distance(_) => 2,
        MateKind::Angle(_) => 3,
    };
    (k, m.label())
}

fn root(g: &mut [usize], mut k: usize) -> usize {
    while g[k] != k {
        g[k] = g[g[k]];
        k = g[k];
    }
    k
}

/// The equations in the positions that mate `i` puts on parts turned by `yaw`.
fn position_rows(i: usize, m: &Mate, a: &End, b: &End, dist: f64, yaw: &[f64]) -> Vec<Row> {
    if matches!(m.kind, MateKind::Angle(_)) {
        return vec![];
    }
    let at = |p: Option<usize>| p.map_or(0.0, |k| yaw[k]);
    let u = turn(unit(a.dir()), at(a.part));
    let sides = match m.kind {
        MateKind::Axis if a.dir() == Axis::Z => vec![unit(Axis::X), unit(Axis::Y)],
        MateKind::Axis => vec![v3(-u.y, u.x, 0.0), unit(Axis::Z)],
        _ => vec![u],
    };
    let (pa, pb) = (turn(a.point(), at(a.part)), turn(b.point(), at(b.part)));
    sides
        .into_iter()
        .map(|e| {
            let mut row = vec![0.0; 3 * yaw.len()];
            for (part, sign) in [(b.part, 1.0), (a.part, -1.0)] {
                if let Some(k) = part {
                    for (j, c) in [e.x, e.y, e.z].into_iter().enumerate() {
                        row[3 * k + j] += sign * c;
                    }
                }
            }
            Row { a: row, b: dist - e.dot(pb) + e.dot(pa) }
        })
        .collect()
}

fn residual(r: &Row, x: &[f64]) -> f64 {
    r.a.iter().zip(x).map(|(p, q)| p * q).sum::<f64>() - r.b
}

/// Turns of the groups in `open` (each a cluster of parts turning together) at which the
/// equations hold together with some positions: damped Gauss-Newton from a few starts, the
/// least turn from where the parts are first. `None`: the equations cannot hold.
fn find_turns(
    rows: &dyn Fn(&[f64]) -> Vec<Row>,
    base: &[f64],
    cluster: &[Option<usize>],
    open: &[usize],
    at: &[f64],
) -> Option<Vec<f64>> {
    let (n, np) = (base.len(), 3 * base.len());
    let nominal: Vec<(usize, f64)> = (0..np).map(|k| (k, at[k])).collect();
    let linear = |yaw: &[f64]| {
        let r = rows(yaw);
        solve_rows(np, &r.iter().collect::<Vec<_>>(), &nominal).is_some()
    };
    if linear(base) {
        return Some(base.to_vec());
    }
    if open.is_empty() {
        return None;
    }
    let turned = |d: &[f64]| -> Vec<f64> {
        (0..n).map(|k| base[k] + cluster[k].and_then(|c| open.iter().position(|&o| o == c)).map_or(0.0, |v| d[v])).collect()
    };
    let size = np + open.len();
    for start in [0.0, 1.0, -1.0, 2.5, -2.5, PI] {
        let mut v: Vec<f64> = at.to_vec();
        v.extend(open.iter().map(|_| start));
        let norm = |v: &[f64]| rows(&turned(&v[np..])).iter().map(|r| residual(r, &v[..np]).powi(2)).sum::<f64>();
        let (mut now, mut damping) = (norm(&v), 1e-3);
        for _ in 0..100 {
            if now < 1e-22 {
                break;
            }
            let here = rows(&turned(&v[np..]));
            let res: Vec<f64> = here.iter().map(|r| residual(r, &v[..np])).collect();
            let mut jac: Vec<Vec<f64>> = here.iter().map(|r| r.a.clone()).collect();
            jac.iter_mut().for_each(|r| r.resize(size, 0.0));
            for k in np..size {
                let shifted = |h: f64| {
                    let mut w = v.clone();
                    w[k] += h;
                    rows(&turned(&w[np..])).iter().map(|r| residual(r, &v[..np])).collect::<Vec<_>>()
                };
                for (row, (hi, lo)) in jac.iter_mut().zip(shifted(1e-6).iter().zip(&shifted(-1e-6))) {
                    row[k] = (hi - lo) / 2e-6;
                }
            }
            let (mut jtj, mut jtr) = (vec![0.0; size * size], vec![0.0; size]);
            for (row, e) in jac.iter().zip(&res) {
                for (i, &ri) in row.iter().enumerate() {
                    jtr[i] -= ri * e;
                    for (j, &rj) in row.iter().enumerate() {
                        jtj[i * size + j] += ri * rj;
                    }
                }
            }
            (0..size).for_each(|i| jtj[i * size + i] += damping);
            let step = gauss(jtj, jtr, size);
            let next: Vec<f64> = v.iter().zip(&step).map(|(a, b)| a + b).collect();
            let then = norm(&next);
            if then < now {
                (v, now, damping) = (next, then, f64::max(damping / 10.0, 1e-9));
            } else {
                damping *= 10.0;
                if damping > 1e6 {
                    break;
                }
            }
        }
        let yaw = turned(&v[np..]);
        if now < 1e-16 && linear(&yaw) {
            return Some(yaw);
        }
    }
    None
}

/// Places `bodies` so that `mates` hold. `child(k)` is the family and values of part `k`
/// and its origin; the family itself is `f` with `r`.
pub(super) fn solve(
    f: &Family,
    r: &Resolved,
    mates: &[&Mate],
    bodies: &[Body],
    child: &[(std::sync::Arc<Family>, Resolved, V3)],
) -> Result<MateReport, FamilyError> {
    let n = bodies.len();
    let mut mates = mates.to_vec();
    mates.sort_by_key(|m| rank_of(m));
    let mates = &mates[..];
    let end = |m: &Mate, s: &Side| -> Result<End, FamilyError> {
        match &s.part {
            None => Ok(End { part: None, geo: named(f, r, &s.name).map_err(|e| bad(m, e))? }),
            Some(p) => {
                let k = bodies.iter().position(|b| &b.name == p).ok_or_else(|| bad(m, format!("no part named {p}")))?;
                let (cf, cr, o) = &child[k];
                let geo = match named(cf, cr, &s.name).map_err(|e| bad(m, e))? {
                    RefGeo::Plane(a, c) => RefGeo::Plane(a, c - o.dot(unit(a))),
                    RefGeo::Line(p, a) => RefGeo::Line(p - *o, a),
                };
                Ok(End { part: Some(k), geo })
            }
        }
    };
    let mut ends = vec![];
    for m in mates {
        let (a, b) = (end(m, &m.a)?, end(m, &m.b)?);
        let line = |e: &End| matches!(e.geo, RefGeo::Line(..));
        let wants = m.kind == MateKind::Axis;
        if line(&a) != wants || line(&b) != wants {
            return Err(bad(m, if wants { "both sides must be axes" } else { "both sides must be planes" }));
        }
        ends.push((a, b));
    }
    // turns: heading(b) + yaw(b) = heading(a) + yaw(a) + angle, modulo a half turn
    let mut turns: Vec<(Option<usize>, Option<usize>, f64, usize)> = vec![];
    for (i, (m, (a, b))) in mates.iter().zip(&ends).enumerate() {
        match (heading(a.dir()), heading(b.dir())) {
            (Some(x), Some(y)) => {
                let th = match &m.kind {
                    MateKind::Angle(e) => {
                        let q = e.eval(&|s| r.nums.get(s).copied()).map_err(|e| bad(m, e))?;
                        if !expr::zero_fits(q, ANGLE) {
                            return Err(bad(m, "expected an angle"));
                        }
                        q.v
                    }
                    _ => 0.0,
                };
                turns.push((a.part, b.part, x + th - y, i));
            }
            (None, None) if !matches!(m.kind, MateKind::Angle(_)) => {}
            _ => return Err(bad(m, "parts only turn in plan: one side is level and the other upright, or the angle is between level planes")),
        }
    }
    // turns said outright spread from the family and, where none reaches, from the first part
    let mut yaw: Vec<Option<(f64, Option<usize>)>> = vec![None; n];
    loop {
        let mut moved = false;
        for &(a, b, d, _) in &turns {
            let get = |p: Option<usize>| p.map_or(Some((0.0, None)), |k| yaw[k]);
            match (get(a), get(b), a, b) {
                (Some((ya, c)), None, _, Some(k)) => {
                    yaw[k] = Some((nearest(ya + d, bodies[k].rot), c));
                    moved = true;
                }
                (None, Some((yb, c)), Some(k), _) => {
                    yaw[k] = Some((nearest(yb - d, bodies[k].rot), c));
                    moved = true;
                }
                _ => {}
            }
        }
        if !moved {
            match turns.iter().flat_map(|t| [t.0, t.1]).flatten().filter(|&k| yaw[k].is_none()).min() {
                Some(k) => yaw[k] = Some((bodies[k].rot, Some(k))),
                None => break,
            }
        }
    }
    let base: Vec<f64> = (0..n).map(|k| yaw[k].map_or(bodies[k].rot, |y| y.0)).collect();
    let cluster: Vec<Option<usize>> = (0..n).map(|k| yaw[k].map_or(Some(k), |y| y.1)).collect();
    let fixed_turn = |p: Option<usize>| p.map_or(0.0, |k| base[k]);
    for &(a, b, d, i) in &turns {
        let off = fixed_turn(b) - fixed_turn(a) - d;
        if (off - (off / PI).round() * PI).abs() > 1e-7 {
            // the turns read up to the one that cannot hold
            let who: Vec<String> = turns.iter().filter(|t| t.3 <= i).map(|t| mates[t.3].label()).collect();
            return Err(fail(&who));
        }
    }
    // a group not tied to the family's own planes is held by the part named first
    let mut group: Vec<usize> = (0..=n).collect();
    for (a, b) in &ends {
        let (x, y) = (root(&mut group, a.part.unwrap_or(n)), root(&mut group, b.part.unwrap_or(n)));
        group[x.max(y)] = x.min(y);
    }
    let anchors: Vec<usize> = (0..n)
        .filter(|&k| {
            let g = root(&mut group, k);
            g == k && g != root(&mut group, n)
        })
        .collect();
    // the turns the face mates leave open, which the places may still decide
    let open: Vec<usize> = (0..n)
        .filter(|&k| cluster[k] == Some(k) && !anchors.iter().any(|&a| cluster[a] == Some(k)))
        .collect();
    let dists: Vec<f64> = mates
        .iter()
        .map(|m| match &m.kind {
            MateKind::Distance(e) => length(e, r).map_err(|e| bad(m, e)),
            _ => Ok(0.0),
        })
        .collect::<Result<_, _>>()?;
    let rows_of = |i: usize, yaw: &[f64]| position_rows(i, mates[i], &ends[i].0, &ends[i].1, dists[i], yaw);
    let at: Vec<f64> = (0..3 * n).map(|k| bodies[k / 3].at[k % 3]).collect();
    let turns_for = |set: &[usize]| find_turns(&|y| set.iter().flat_map(|&i| rows_of(i, y)).collect(), &base, &cluster, &open, &at);
    let every: Vec<usize> = (0..mates.len()).collect();
    let Some(yaw) = turns_for(&every) else {
        let mut who = min_conflict_set(mates.len(), |s| turns_for(s).is_some());
        who.sort_unstable();
        return Err(fail(&who.iter().map(|&k| mates[k].label()).collect::<Vec<_>>()));
    };
    let yaw: Vec<f64> = (0..n).map(|k| yaw[k] + 2.0 * PI * ((bodies[k].rot - yaw[k]) / (2.0 * PI)).round()).collect();
    let rows: Vec<Row> = every.iter().flat_map(|&i| rows_of(i, &yaw)).collect();
    let held: Vec<Row> = anchors
        .iter()
        .flat_map(|&k| (0..3).map(move |j| (k, j)))
        .map(|(k, j)| {
            let mut a = vec![0.0; 3 * n];
            a[3 * k + j] = 1.0;
            Row { a, b: bodies[k].at[j] }
        })
        .collect();
    let nominal: Vec<(usize, f64)> = (0..3 * n).map(|k| (k, at[k])).collect();
    // the anchors never conflict: a group without the family's planes can be moved as a whole
    let both: Vec<&Row> = rows.iter().chain(&held).collect();
    let x = solve_rows(3 * n, &both, &nominal).ok_or_else(|| fail(&mates.iter().map(|m| m.label()).collect::<Vec<_>>()))?;
    // what is held is counted by rank, places and turns together: the equations of each mate
    // as they change with a small step of every unknown
    let full: Vec<Vec<Vec<f64>>> = every
        .iter()
        .map(|&i| {
            let mut own: Vec<Vec<f64>> = vec![];
            if let Some(&(a, b, ..)) = turns.iter().find(|t| t.3 == i) {
                let mut row = vec![0.0; 4 * n];
                for (part, sign) in [(b, 1.0), (a, -1.0)] {
                    if let Some(k) = part {
                        row[3 * n + k] += sign;
                    }
                }
                own.push(row);
            }
            let shifted = |k: usize, h: f64| {
                let mut y = yaw.clone();
                y[k] += h;
                rows_of(i, &y).iter().map(|r| residual(r, &x)).collect::<Vec<_>>()
            };
            let mut places: Vec<Vec<f64>> = rows_of(i, &yaw).into_iter().map(|r| r.a).collect();
            places.iter_mut().for_each(|r| r.resize(4 * n, 0.0));
            for k in 0..n {
                for (row, (hi, lo)) in places.iter_mut().zip(shifted(k, 1e-6).iter().zip(&shifted(k, -1e-6))) {
                    let d = (hi - lo) / 2e-6;
                    row[3 * n + k] = if d.abs() < 1e-7 { 0.0 } else { d };
                }
            }
            own.extend(places);
            own
        })
        .collect();
    let mut slides = RowSpace::default();
    for row in rows.iter().chain(&held) {
        slides.add(&row.a);
    }
    let mut all = RowSpace::default();
    for row in full.iter().flatten() {
        all.add(row);
    }
    for &k in &anchors {
        for j in [3 * k, 3 * k + 1, 3 * k + 2, 3 * n + k] {
            let mut e = vec![0.0; 4 * n];
            e[j] = 1.0;
            all.add(&e);
        }
    }
    let mated = |k: usize| ends.iter().any(|(a, b)| a.part == Some(k) || b.part == Some(k));
    let mut out = MateReport::default();
    for (k, body) in bodies.iter().enumerate() {
        out.places.insert(body.name.clone(), ([x[3 * k], x[3 * k + 1], x[3 * k + 2]], yaw[k]));
        if !mated(k) || anchors.contains(&k) {
            continue;
        }
        let slide = [0, 1, 2].map(|j| slides.coverage(3 * k + j) < 1.0 - 1e-6);
        let spins = all.coverage(3 * n + k) < 1.0 - 1e-6;
        if slide.iter().any(|s| *s) || spins {
            out.free.push((body.name.clone(), slide, spins));
        }
    }
    for axes in [true, false] {
        for (m, (a, _)) in mates.iter().zip(&ends) {
            if (m.kind == MateKind::Axis) == axes && !matches!(m.kind, MateKind::Angle(_)) {
                let held = a.part.map_or(0.0, |k| yaw[k]);
                out.joins.push((m.a.part.clone(), m.b.part.clone(), turn(unit(a.dir()), held)));
            }
        }
    }
    // a mate repeats when none of its equations adds to the rank of those before it
    let mut seen = RowSpace::default();
    for (i, m) in mates.iter().enumerate() {
        let mut fresh = false;
        for row in &full[i] {
            fresh |= seen.add(row);
        }
        if fresh || full[i].is_empty() {
            continue;
        }
        // the fewest earlier mates that still say all of it
        let says = |who: &[usize]| {
            let mut s = RowSpace::default();
            for row in who.iter().flat_map(|&k| &full[k]) {
                s.add(row);
            }
            full[i].iter().all(|r| !s.add(r))
        };
        let mut who: Vec<usize> = (0..i).collect();
        let mut j = who.len();
        while j > 0 {
            j -= 1;
            let trial: Vec<usize> = who.iter().enumerate().filter(|x| x.0 != j).map(|x| *x.1).collect();
            if says(&trial) {
                who = trial;
            }
        }
        out.redundant.push((m.label(), who.iter().map(|&k| mates[k].label()).collect()));
    }
    Ok(out)
}
