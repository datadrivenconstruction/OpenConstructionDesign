// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The joints of a family evaluated for one set of values: axes, limits, couplings, and the
//! pose of a built family.

use std::sync::Arc;

use super::{Built, Tf};
use crate::component::ext::NestOf;
use crate::component::joint::{JointKind, Rigid, KEY};
use crate::component::expr::{self, Expr, Op, ANGLE, LENGTH};
use crate::component::{Family, FamilyError, Resolved};
use crate::math::{v2, v3, V2, V3};

/// One joint in the coordinates of the built family.
#[derive(Clone, Debug)]
pub struct Axis3 {
    /// `Leaf`, or `Sash/Latch` for a joint of a nested family.
    pub name: String,
    pub kind: JointKind,
    pub point: V3,
    /// Unit vector.
    pub dir: V3,
    /// Limits, rad or m; infinite for a driven joint without `range`.
    pub min: f64,
    pub max: f64,
    /// Value the family is drawn at.
    pub rest: f64,
    /// Joint that carries this one.
    pub parent: Option<usize>,
    pub moves: Vec<String>,
    /// Formula and the values it reads besides earlier joints of its own family.
    drive: Option<(Expr, Arc<Resolved>)>,
}

impl Axis3 {
    pub fn driven(&self) -> bool {
        self.drive.is_some()
    }

    /// Name of the family part the joint belongs to, with the trailing `/`.
    fn scope(&self) -> &str {
        self.name.rfind('/').map_or("", |k| &self.name[..=k])
    }
}

#[derive(Clone, Debug, Default)]
pub struct Motion {
    /// A parent or a driver always stands before what depends on it.
    pub joints: Vec<Axis3>,
}

impl Motion {
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    /// The value of every joint: `set` for free ones (clamped to the limits), the formula for
    /// driven ones, `rest` otherwise.
    pub fn values(&self, set: &[(String, f64)]) -> Vec<f64> {
        let mut out: Vec<f64> = Vec::with_capacity(self.joints.len());
        for j in &self.joints {
            let v = match &j.drive {
                Some((e, r)) => {
                    let env = |s: &str| {
                        let own = format!("{}{s}", j.scope());
                        match self.joints.iter().take(out.len()).position(|o| o.name == own) {
                            Some(k) => Some(expr::q(out[k], dim(self.joints[k].kind))),
                            None => r.quantity(s),
                        }
                    };
                    e.eval(&env).map_or(j.rest, |q| q.v)
                }
                None => set.iter().find(|s| s.0 == j.name).map_or(j.rest, |s| s.1),
            };
            out.push(if v.is_finite() { v.clamp(j.min, j.max) } else { j.rest });
        }
        out
    }

    /// Upper bound of `|d value / du|` of each joint while the free joint `driver` goes `span`
    /// over `u` in 0..1; infinite where its formula is not linear in it.
    pub fn rates(&self, driver: usize, span: f64) -> Vec<f64> {
        let base = self.values(&[]);
        let mut out: Vec<f64> = Vec::with_capacity(self.joints.len());
        for (k, j) in self.joints.iter().enumerate() {
            let rate = match &j.drive {
                Some((e, r)) => self.slope(e, j.scope(), r, &base, &out),
                None if k == driver => span.abs(),
                None => 0.0,
            };
            out.push(rate);
        }
        out
    }

    /// The bound of `rates` for one formula; `rates` holds the joints before it.
    fn slope(&self, e: &Expr, scope: &str, r: &Resolved, base: &[f64], rates: &[f64]) -> f64 {
        let at = |n: &str| {
            let own = format!("{scope}{n}");
            self.joints.iter().take(rates.len()).position(|o| o.name == own)
        };
        let moves = |x: &Expr| {
            let mut vars = vec![];
            x.vars(&mut vars);
            vars.iter().any(|n| at(n).is_some_and(|k| rates[k] > 0.0))
        };
        if !moves(e) {
            return 0.0;
        }
        let constant = |x: &Expr| {
            if moves(x) {
                return None;
            }
            let env = |n: &str| match at(n) {
                Some(k) => Some(expr::q(base[k], dim(self.joints[k].kind))),
                None => r.quantity(n),
            };
            x.eval(&env).ok().map(|q| q.v)
        };
        let of = |x: &Expr| self.slope(x, scope, r, base, rates);
        let times = |c: f64, s: f64| if c == 0.0 { 0.0 } else { c.abs() * s };
        match e {
            Expr::Var(n) => at(n).map_or(0.0, |k| rates[k]),
            Expr::Neg(x) => of(x),
            Expr::Bin(Op::Add | Op::Sub, a, b) => of(a) + of(b),
            Expr::Bin(Op::Mul, a, b) => match (constant(a), constant(b)) {
                (Some(c), _) => times(c, of(b)),
                (_, Some(c)) => times(c, of(a)),
                _ => f64::INFINITY,
            },
            Expr::Bin(Op::Div, a, b) => match constant(b) {
                Some(c) if c != 0.0 => of(a) / c.abs(),
                _ => f64::INFINITY,
            },
            _ => f64::INFINITY,
        }
    }

    /// Where each joint carries its bodies from the drawn position.
    pub fn frames(&self, values: &[f64]) -> Vec<Rigid> {
        let mut out: Vec<Rigid> = Vec::with_capacity(self.joints.len());
        for (j, v) in self.joints.iter().zip(values) {
            let own = match j.kind {
                JointKind::Hinge => Rigid::about(j.point, j.dir, v - j.rest),
                JointKind::Slide => Rigid::moved(j.dir * (v - j.rest)),
            };
            out.push(match j.parent {
                Some(p) => out[p].after(&own),
                None => own,
            });
        }
        out
    }

    /// The joint that carries the body `part`: the most precise `moves` entry wins.
    pub fn joint_of(&self, part: &str) -> Option<usize> {
        self.joints
            .iter()
            .enumerate()
            .flat_map(|(k, j)| j.moves.iter().map(move |m| (k, m)))
            .filter(|(_, m)| part.strip_prefix(m.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('/')))
            .max_by_key(|(_, m)| m.len())
            .map(|x| x.0)
    }

    /// Joint of every vertex of a built mesh.
    pub fn vertex_joints(&self, b: &Built) -> Vec<Option<usize>> {
        let of: Vec<Option<usize>> = b.parts.iter().map(|p| self.joint_of(&p.name)).collect();
        let mut out = vec![None; b.mesh.positions.len()];
        for (t, f) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
            for &i in t {
                if let (Some(slot), Some(j)) = (out.get_mut(i as usize), of.get(*f as usize)) {
                    *slot = *j;
                }
            }
        }
        out
    }

    /// Moves the bodies of a built family from the drawn position to `values`.
    pub fn pose(&self, b: &mut Built, values: &[f64]) {
        let frames = self.frames(values);
        let of = self.vertex_joints(b);
        for (p, j) in b.mesh.positions.iter_mut().zip(of) {
            if let Some(j) = j {
                *p = frames[j].point(*p);
            }
        }
        if let Some(first) = b.mesh.positions.first().copied() {
            let (mut lo, mut hi) = (first, first);
            for p in &b.mesh.positions {
                lo = v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }
            b.bbox = [lo, hi];
        }
    }

    /// Values with every free joint at the far end of its range.
    pub fn opened(&self) -> Vec<f64> {
        let set: Vec<(String, f64)> = self
            .joints
            .iter()
            .filter(|j| !j.driven())
            .map(|j| (j.name.clone(), if j.max - j.rest >= j.rest - j.min { j.max } else { j.min }))
            .collect();
        self.values(&set)
    }

    /// Plan lines of the movement of the family's own joints: the swing arc with the leaf at its
    /// end, or the outline where a slide arrives.
    pub(super) fn plan_symbol(&self, b: &Built, out: &mut Vec<(V2, V2)>) {
        let of = self.vertex_joints(b);
        let open = self.opened();
        for (k, j) in self.joints.iter().enumerate() {
            let turn = open[k] - j.rest;
            if j.name.contains('/') || turn.abs() < 1e-6 {
                continue;
            }
            let pts: Vec<V2> = b.mesh.positions.iter().zip(&of).filter(|x| *x.1 == Some(k)).map(|x| v2(x.0.x, x.0.y)).collect();
            if pts.is_empty() {
                continue;
            }
            match j.kind {
                JointKind::Hinge if j.dir.z.abs() > 0.99 => {
                    let c = v2(j.point.x, j.point.y);
                    let far = pts.iter().map(|p| (*p - c).len()).fold(0.0, f64::max);
                    if far < 0.02 {
                        continue;
                    }
                    let tip: Vec<V2> = pts.iter().copied().filter(|p| (*p - c).len() > 0.98 * far).collect();
                    let n = tip.len() as f64;
                    let tip = tip.iter().fold(v2(0.0, 0.0), |a, p| a + *p) * (1.0 / n) - c;
                    let (radius, from) = (tip.len(), tip.y.atan2(tip.x));
                    let sweep = turn * j.dir.z.signum();
                    let steps = (sweep.abs() / std::f64::consts::FRAC_PI_2 * 16.0).ceil().max(2.0) as usize;
                    let at = |i: usize| {
                        let a = from + sweep * i as f64 / steps as f64;
                        c + v2(a.cos(), a.sin()) * radius
                    };
                    out.extend((0..steps).map(|i| (at(i), at(i + 1))));
                    out.push((c, at(steps)));
                }
                JointKind::Slide if j.dir.z.abs() < 0.1 => {
                    let lo = pts.iter().fold(pts[0], |a, p| v2(a.x.min(p.x), a.y.min(p.y)));
                    let hi = pts.iter().fold(pts[0], |a, p| v2(a.x.max(p.x), a.y.max(p.y)));
                    let d = v2(j.dir.x, j.dir.y) * turn;
                    let q = [lo, v2(hi.x, lo.y), hi, v2(lo.x, hi.y)];
                    out.extend((0..4).map(|i| (q[i] + d, q[(i + 1) % 4] + d)));
                    let mid = (lo + hi) * 0.5;
                    out.push((mid, mid + d));
                }
                _ => {}
            }
        }
    }
}

fn dim(k: JointKind) -> expr::Dim {
    match k {
        JointKind::Hinge => ANGLE,
        JointKind::Slide => LENGTH,
    }
}

fn number(e: &Expr, r: &Resolved, d: expr::Dim, what: &str) -> Result<f64, FamilyError> {
    let err = |msg: String| FamilyError::Geometry { solid: what.into(), msg };
    let q = e.eval(&|s| r.quantity(s)).map_err(err)?;
    if !expr::zero_fits(q, d) {
        return Err(err(format!("expected {d}, got {}", q.d)));
    }
    Ok(q.v)
}

impl Family {
    /// Whether the family or a family nested in it draws a symbol in a plan of detail `lod`.
    pub fn has_plan_symbols(&self, lod: super::Lod) -> bool {
        self.symbols.iter().any(|s| s.vis & super::PLAN != 0 && s.vis & lod.bit() != 0) || self.ext.children.iter().any(|c| c.has_plan_symbols(lod))
    }

    /// Whether the family or a family nested in it has joints.
    pub fn has_joints(&self) -> bool {
        !self.ext.joints.is_empty() || self.ext.children.iter().any(|c| c.has_joints())
    }

    /// Kind of the joint `path` (`Leaf`, `Sash/Latch`).
    pub fn joint_kind(&self, path: &str) -> Option<JointKind> {
        match path.split_once('/') {
            None => self.ext.joints.iter().find(|j| j.name == path).map(|j| j.kind),
            Some((nest, rest)) => {
                let n = self.ext.nests.iter().find(|n| n.name == nest)?;
                match &n.of {
                    NestOf::Family { family, .. } => self.ext.child(family)?.joint_kind(rest),
                    NestOf::Param(_) => self.ext.children.iter().find_map(|c| c.joint_kind(rest)),
                }
            }
        }
    }

    /// The joints evaluated for `r`, those of nested families included. A nest repeated by a
    /// pattern keeps its own joints at rest.
    pub fn motion(&self, r: &Resolved) -> Result<Motion, FamilyError> {
        if !self.has_joints() {
            return Ok(Motion::default());
        }
        let shared = Arc::new(r.clone());
        let origin = self.ext.origin_at(r)?;
        let mut m = Motion::default();
        for j in &self.ext.joints {
            let what = j.name.as_str();
            let three = |e: &[Expr; 3], d: expr::Dim| -> Result<V3, FamilyError> {
                Ok(v3(number(&e[0], r, d, what)?, number(&e[1], r, d, what)?, number(&e[2], r, d, what)?))
            };
            let err = |msg: &str| FamilyError::Geometry { solid: what.into(), msg: msg.into() };
            let dir = three(&j.dir, expr::NUMBER)?;
            if dir.len() < 1e-9 {
                return Err(err("dir() has no length"));
            }
            let point = match &j.at {
                Some(a) => three(a, LENGTH)? - origin,
                None => v3(0.0, 0.0, 0.0),
            };
            let (min, max) = match &j.range {
                Some([a, b]) => (number(a, r, dim(j.kind), what)?, number(b, r, dim(j.kind), what)?),
                None => (f64::NEG_INFINITY, f64::INFINITY),
            };
            if min > max {
                return Err(err("range(): the least value is above the largest"));
            }
            let rest = match &j.rest {
                Some(e) => number(e, r, dim(j.kind), what)?,
                None => 0f64.clamp(min, max),
            };
            if rest < min - 1e-9 || rest > max + 1e-9 {
                return Err(err("rest() lies outside range()"));
            }
            m.joints.push(Axis3 {
                name: j.name.clone(),
                kind: j.kind,
                point,
                dir: dir * (1.0 / dir.len()),
                min,
                max,
                rest,
                parent: j.on.as_ref().and_then(|o| m.find(o)),
                moves: j.moves.clone(),
                drive: j.drive.clone().map(|e| (e, shared.clone())),
            });
        }
        let own = m.joints.len();
        for n in self.ext.nests.iter().filter(|n| !r.hidden.contains(&n.name)) {
            let copies = self.ext.nest_copies(n, r)?;
            let [(p, tfs)] = copies.as_slice() else { continue };
            let [tf] = tfs.as_slice() else { continue };
            if !p.family.has_joints() {
                continue;
            }
            let mut cr = p.family.resolve(&p.values, &[])?;
            cr.sag = r.sag;
            let inner = p.family.motion(&cr)?;
            let tf: Tf = tf.after(&Tf::stood(p.at, p.rot));
            let flip = if tf.mirrored() { -1.0 } else { 1.0 };
            let carried = m.joints[..own].iter().position(|j| j.moves.iter().any(|x| *x == n.name));
            let base = m.joints.len();
            let zero = tf.p3(v3(0.0, 0.0, 0.0));
            for mut j in inner.joints {
                j.name = format!("{}/{}", n.name, j.name);
                j.moves = j.moves.iter().map(|x| format!("{}/{x}", n.name)).collect();
                j.point = tf.p3(j.point) - origin;
                // an image turns the other way round
                let sense = if j.kind == JointKind::Hinge { flip } else { 1.0 };
                j.dir = (tf.p3(j.dir) - zero) * sense;
                j.parent = j.parent.map(|k| k + base).or(carried);
                m.joints.push(j);
            }
        }
        Ok(m)
    }

    /// IFC operation of a door, only where its joints settle it: leaves on upright hinges that
    /// open towards +y, or leaves sliding along x.
    pub fn door_operation(&self, r: &Resolved) -> Option<&'static str> {
        if self.category.name() != "door" || !self.has_joints() {
            return None;
        }
        let m = self.motion(r).ok()?;
        let b = self.build(r, super::Lod::Coarse).ok()?;
        let (of, open) = (m.vertex_joints(&b), m.opened());
        let (mut hinged, mut slid) = (vec![], vec![]);
        for (k, j) in m.joints.iter().enumerate().filter(|(_, j)| j.parent.is_none()) {
            let turn = open[k] - j.rest;
            let pts: Vec<V3> = b.mesh.positions.iter().zip(&of).filter(|x| *x.1 == Some(k)).map(|x| *x.0).collect();
            if pts.is_empty() || turn.abs() < 1e-6 {
                continue;
            }
            let mid = pts.iter().fold(v3(0.0, 0.0, 0.0), |a, p| a + *p) * (1.0 / pts.len() as f64);
            match j.kind {
                JointKind::Hinge if j.dir.z.abs() > 0.99 => {
                    // where the middle of the leaf heads as it starts to open
                    let y = Rigid::about(j.point, j.dir, turn.signum() * 0.01).point(mid).y - mid.y;
                    hinged.push((mid.x > j.point.x, y > 0.0));
                }
                JointKind::Slide if j.dir.x.abs() > 0.99 => slid.push(j.dir.x * turn > 0.0),
                _ => {}
            }
        }
        match (hinged.as_slice(), slid.as_slice()) {
            ([(true, true)], []) => Some("SINGLE_SWING_LEFT"),
            ([(false, true)], []) => Some("SINGLE_SWING_RIGHT"),
            ([(a, true), (b, true)], []) if a != b => Some("DOUBLE_DOOR_SINGLE_SWING"),
            ([], [to_right]) => Some(if *to_right { "SLIDING_TO_RIGHT" } else { "SLIDING_TO_LEFT" }),
            ([], [a, b]) if a != b => Some("DOUBLE_DOOR_SLIDING"),
            _ => None,
        }
    }

    /// Applies the positions a person set (`joint:` values in `r`) to the built bodies and, for
    /// a family without symbols drawn at `lod`, adds the movement to its plan lines.
    pub(super) fn finish_motion(&self, r: &Resolved, lod: super::Lod, b: &mut Built) -> Result<(), FamilyError> {
        if !self.has_joints() {
            return Ok(());
        }
        let m = self.motion(r)?;
        if !self.symbols.iter().any(|s| s.vis & super::PLAN != 0 && s.vis & lod.bit() != 0) {
            let mut lines = std::mem::take(&mut b.plan);
            m.plan_symbol(b, &mut lines);
            b.plan = lines;
        }
        let set: Vec<(String, f64)> = r
            .nums
            .iter()
            .filter_map(|(k, q)| Some((k.strip_prefix(KEY)?.to_string(), q.v)))
            .collect();
        if !set.is_empty() {
            let v = m.values(&set);
            m.pose(b, &v);
        }
        Ok(())
    }
}
