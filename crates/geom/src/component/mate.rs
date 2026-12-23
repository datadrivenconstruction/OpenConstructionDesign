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
//! round body (its axis) or a connector. Parts only turn in plan, so the turns are solved first
//! and the positions are then linear equations (rank and conflicts by `ddc_solver`). What the
//! mates leave open stays where `at` and `rot` put it, the part named first staying the longest.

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
    /// Index of the mate the equation belongs to.
    mate: usize,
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
    let mut yaw: Vec<Option<(f64, Vec<usize>)>> = vec![None; n];
    let mut rootless = vec![false; n];
    loop {
        let mut moved = false;
        for &(a, b, d, i) in &turns {
            let get = |p: Option<usize>| p.map_or(Some((0.0, vec![])), |k| yaw[k].clone());
            match (get(a), get(b), a, b) {
                (Some((ya, via)), None, _, Some(k)) => {
                    yaw[k] = Some((nearest(ya + d, bodies[k].rot), [via, vec![i]].concat()));
                    moved = true;
                }
                (None, Some((yb, via)), Some(k), _) => {
                    yaw[k] = Some((nearest(yb - d, bodies[k].rot), [via, vec![i]].concat()));
                    moved = true;
                }
                _ => {}
            }
        }
        if !moved {
            let open = turns.iter().flat_map(|t| [t.0, t.1]).flatten().filter(|&k| yaw[k].is_none()).min();
            match open {
                Some(k) => {
                    yaw[k] = Some((bodies[k].rot, vec![]));
                    rootless[k] = true;
                }
                None => break,
            }
        }
    }
    let at_yaw = |p: Option<usize>| p.map_or(0.0, |k| yaw[k].as_ref().map_or(bodies[k].rot, |y| y.0));
    for &(a, b, d, i) in &turns {
        let off = at_yaw(b) - at_yaw(a) - d;
        if (off - (off / PI).round() * PI).abs() > 1e-7 {
            let mut who: Vec<usize> = [a, b].into_iter().flatten().filter_map(|k| yaw[k].as_ref()).flat_map(|y| y.1.clone()).collect();
            who.push(i);
            who.sort_unstable();
            who.dedup();
            return Err(fail(&who.iter().map(|&k| mates[k].label()).collect::<Vec<_>>()));
        }
    }
    // positions: three unknowns per part
    let vars = 3 * n;
    let mut rows: Vec<Row> = vec![];
    for (i, (m, (a, b))) in mates.iter().zip(&ends).enumerate() {
        if matches!(m.kind, MateKind::Angle(_)) {
            continue;
        }
        let u = turn(unit(a.dir()), at_yaw(a.part));
        let (dist, sides) = match &m.kind {
            MateKind::Distance(e) => (length(e, r).map_err(|e| bad(m, e))?, vec![u]),
            MateKind::Axis if a.dir() == Axis::Z => (0.0, vec![unit(Axis::X), unit(Axis::Y)]),
            MateKind::Axis => (0.0, vec![v3(-u.y, u.x, 0.0), unit(Axis::Z)]),
            _ => (0.0, vec![u]),
        };
        let (pa, pb) = (turn(a.point(), at_yaw(a.part)), turn(b.point(), at_yaw(b.part)));
        for e in sides {
            let mut row = vec![0.0; vars];
            for (part, sign) in [(b.part, 1.0), (a.part, -1.0)] {
                if let Some(k) = part {
                    for (j, c) in [e.x, e.y, e.z].into_iter().enumerate() {
                        row[3 * k + j] += sign * c;
                    }
                }
            }
            rows.push(Row { a: row, b: dist - e.dot(pb) + e.dot(pa), mate: i });
        }
    }
    let nominal: Vec<(usize, f64)> = (0..vars).map(|k| (k, bodies[k / 3].at[k % 3])).collect();
    let all: Vec<&Row> = rows.iter().collect();
    let Some(_) = solve_rows(vars, &all, &nominal) else {
        let set = min_conflict_set(rows.len(), |s| solve_rows(vars, &s.iter().map(|&k| &rows[k]).collect::<Vec<_>>(), &nominal).is_some());
        let mut who: Vec<usize> = set.iter().map(|&k| rows[k].mate).collect();
        who.sort_unstable();
        who.dedup();
        return Err(fail(&who.iter().map(|&k| mates[k].label()).collect::<Vec<_>>()));
    };
    // a group not tied to the family's own planes is held by the part named first
    let mut group: Vec<usize> = (0..=n).collect();
    fn root(g: &mut [usize], mut k: usize) -> usize {
        while g[k] != k {
            g[k] = g[g[k]];
            k = g[k];
        }
        k
    }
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
    let mut space = RowSpace::default();
    for row in &rows {
        space.add(&row.a);
    }
    for &k in &anchors {
        for j in 0..3 {
            let mut e = vec![0.0; vars];
            e[3 * k + j] = 1.0;
            space.add(&e);
        }
    }
    let fixed: Vec<Row> = anchors
        .iter()
        .flat_map(|&k| (0..3).map(move |j| (k, j)))
        .map(|(k, j)| {
            let mut a = vec![0.0; vars];
            a[3 * k + j] = 1.0;
            Row { a, b: bodies[k].at[j], mate: usize::MAX }
        })
        .collect();
    // the anchors never conflict: a group without the family's planes can be moved as a whole
    let both: Vec<&Row> = rows.iter().chain(&fixed).collect();
    let x = solve_rows(vars, &both, &nominal).ok_or_else(|| fail(&mates.iter().map(|m| m.label()).collect::<Vec<_>>()))?;
    let mated = |k: usize| ends.iter().any(|(a, b)| a.part == Some(k) || b.part == Some(k));
    let mut out = MateReport::default();
    for (k, body) in bodies.iter().enumerate() {
        out.places.insert(body.name.clone(), ([x[3 * k], x[3 * k + 1], x[3 * k + 2]], at_yaw(Some(k))));
        if !mated(k) || anchors.contains(&k) {
            continue;
        }
        let slide = [0, 1, 2].map(|j| space.coverage(3 * k + j) < 1.0 - 1e-6);
        let spins = yaw[k].is_none() || (rootless[k] && root(&mut group, k) != k);
        if slide.iter().any(|s| *s) || spins {
            out.free.push((body.name.clone(), slide, spins));
        }
    }
    for axes in [true, false] {
        for (m, (a, _)) in mates.iter().zip(&ends) {
            if (m.kind == MateKind::Axis) == axes && !matches!(m.kind, MateKind::Angle(_)) {
                out.joins.push((m.a.part.clone(), m.b.part.clone(), turn(unit(a.dir()), at_yaw(a.part))));
            }
        }
    }
    let mut seen = RowSpace::default();
    for (i, m) in mates.iter().enumerate() {
        let own: Vec<&Row> = rows.iter().filter(|r| r.mate == i).collect();
        let mut fresh = false;
        for r in &own {
            fresh |= seen.add(&r.a);
        }
        let turned = turns.iter().any(|t| t.3 == i) && !yaw.iter().flatten().any(|y| y.1.last() == Some(&i));
        let repeats = if own.is_empty() { turned } else { !fresh };
        if !repeats {
            continue;
        }
        // the fewest earlier mates that still say all of it
        let says = |who: &[usize]| {
            if own.is_empty() {
                return true;
            }
            let mut s = RowSpace::default();
            for r in rows.iter().filter(|r| who.contains(&r.mate)) {
                s.add(&r.a);
            }
            own.iter().all(|r| !s.add(&r.a))
        };
        let mut who: Vec<usize> = (0..i).collect();
        if own.is_empty() {
            who.retain(|&k| turns.iter().any(|t| t.3 == k));
        }
        let mut j = who.len();
        while j > 0 && !own.is_empty() {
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
