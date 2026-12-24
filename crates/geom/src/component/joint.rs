// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Joints: the named ways a family moves (`ddcf 4`).
//!
//! ```text
//! joint Leaf hinge moves(Panel, Handle) at(0, 0, 0) dir(z) range(0deg, 90deg)
//! joint Drawer slide moves(Box, Front) dir(0, -1, 0) range(0, 450mm)
//! joint Right hinge moves(PanelR) at(900mm, 0, 0) dir(-z) drive(Leaf)          # two leaves
//! joint Pinion hinge moves(Wheel2) at(100mm, 0, 0) dir(y) drive(-Leaf * 2)     # a gear ratio
//! joint Latch hinge moves(Grip) at(800mm, 0, 1m) dir(y) range(0deg, 45deg) on(Leaf)
//! ```
//!
//! The family is drawn at `rest` (0 clamped to the range unless given). A positive angle turns
//! by the right hand about `dir`; a positive distance moves along it. `on` carries the axis
//! with an earlier joint; `drive` takes the value from earlier joints and parameters.

use super::expr::Expr;
use super::{ex, items, split_top, Family, FamilyError};
use crate::math::{v3, V3};

/// Instance value key of a joint a person set on a placed part: `joint:<name>=45deg`.
pub const KEY: &str = "joint:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointKind {
    Hinge,
    Slide,
}

impl JointKind {
    pub fn name(self) -> &'static str {
        match self {
            JointKind::Hinge => "hinge",
            JointKind::Slide => "slide",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    pub kind: JointKind,
    /// Bodies, groups and nested parts it carries.
    pub moves: Vec<String>,
    /// A point of the axis; a slide needs none.
    pub at: Option<[Expr; 3]>,
    pub dir: [Expr; 3],
    pub range: Option<[Expr; 2]>,
    pub rest: Option<Expr>,
    pub on: Option<String>,
    pub drive: Option<Expr>,
}

const USAGE: &str = "joint <name> hinge|slide moves(Body, ..) at(x, y, z) dir(z | x, y, z) \
                     range(min, max) [rest(v)] [on(Joint)] [drive(expr)]";

fn three(what: &str, a: &str) -> Result<[Expr; 3], String> {
    let v = split_top(a);
    if v.len() != 3 {
        return Err(format!("{what}() takes 3 values, got {}", v.len()));
    }
    Ok([ex(&v[0])?, ex(&v[1])?, ex(&v[2])?])
}

fn direction(a: &str) -> Result<[Expr; 3], String> {
    let axis = |k: usize, s: &str| -> Result<[Expr; 3], String> {
        let mut v = ["0", "0", "0"];
        v[k] = s;
        Ok([ex(v[0])?, ex(v[1])?, ex(v[2])?])
    };
    match a.trim() {
        "x" => axis(0, "1"),
        "y" => axis(1, "1"),
        "z" => axis(2, "1"),
        "-x" => axis(0, "-1"),
        "-y" => axis(1, "-1"),
        "-z" => axis(2, "-1"),
        o => three("dir", o),
    }
}

pub(super) fn parse(rest: &str) -> Result<Joint, String> {
    let it = items(rest)?;
    let bad = || USAGE.to_string();
    let [(name, None), (kind, None), clauses @ ..] = it.as_slice() else { return Err(bad()) };
    let kind = match kind.as_str() {
        "hinge" => JointKind::Hinge,
        "slide" => JointKind::Slide,
        o => return Err(format!("unknown joint kind '{o}'; one of hinge, slide")),
    };
    if !super::name::is_ident(name) {
        return Err(format!("bad joint name '{name}'"));
    }
    let mut j = Joint {
        name: name.clone(),
        kind,
        moves: vec![],
        at: None,
        dir: direction("z")?,
        range: None,
        rest: None,
        on: None,
        drive: None,
    };
    let mut seen: Vec<&str> = vec![];
    for (word, args) in clauses {
        let Some(a) = args else { return Err(format!("unexpected '{word}'; {USAGE}")) };
        if seen.contains(&word.as_str()) {
            return Err(format!("{word}() is given twice"));
        }
        seen.push(word);
        match word.as_str() {
            "moves" => j.moves = split_top(a).into_iter().filter(|x| !x.is_empty()).collect(),
            "at" => j.at = Some(three("at", a)?),
            "dir" => j.dir = direction(a)?,
            "range" => {
                let v = split_top(a);
                if v.len() != 2 {
                    return Err("range() takes the least and the largest value".into());
                }
                j.range = Some([ex(&v[0])?, ex(&v[1])?]);
            }
            "rest" => j.rest = Some(ex(a)?),
            "on" => j.on = Some(a.trim().to_string()),
            "drive" => j.drive = Some(ex(a)?),
            o => return Err(format!("unknown clause {o}(); {USAGE}")),
        }
    }
    if j.moves.is_empty() {
        return Err(format!("joint {name} moves nothing; name the bodies in moves()"));
    }
    if !seen.contains(&"dir") {
        return Err(format!("joint {name} needs dir()"));
    }
    if kind == JointKind::Hinge && j.at.is_none() {
        return Err(format!("hinge {name} needs at(x, y, z), a point of its axis"));
    }
    if j.drive.is_none() && j.range.is_none() {
        return Err(format!("joint {name} needs range(min, max)"));
    }
    Ok(j)
}

/// Names and references of the joints of one family.
pub(super) fn validate(f: &Family) -> Result<(), FamilyError> {
    let mut moved: Vec<&str> = vec![];
    let joints = &f.ext.joints;
    for (k, j) in joints.iter().enumerate() {
        let err = |msg: String| Err(FamilyError::Param { name: j.name.clone(), msg });
        let earlier = |n: &str| joints[..k].iter().any(|o| o.name == n);
        if f.param(&j.name).is_some() || f.refs.iter().any(|r| r.name == j.name) || earlier(&j.name) {
            return err("name used twice".into());
        }
        for m in &j.moves {
            // a path into a nested family names one of its own bodies
            let head = m.split('/').next().unwrap_or(m);
            let known = f.solids.iter().any(|s| !s.void && s.name == head)
                || f.ext.nests.iter().any(|n| n.name == head)
                || f.ext.groups.iter().any(|g| g.name == head);
            if !known {
                return err(format!("moves unknown body '{m}'; name a body, a group or a nest"));
            }
            if moved.contains(&m.as_str()) {
                return err(format!("'{m}' is already moved by another joint"));
            }
            moved.push(m);
        }
        if let Some(on) = &j.on {
            if !earlier(on) {
                return err(format!("on({on}): write joint {on} before this one"));
            }
        }
        let mut vars = vec![];
        if let Some(d) = &j.drive {
            d.vars(&mut vars);
            if let Some(v) = vars.iter().find(|v| !earlier(v) && f.param(v).is_none()) {
                return err(format!("drive uses '{v}', which is no earlier joint or parameter"));
            }
        }
    }
    Ok(())
}

/// A turn or a slide in family coordinates: `m` (rows) about the origin, then `t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rigid {
    pub m: [[f64; 3]; 3],
    pub t: V3,
}

impl Rigid {
    pub const ID: Rigid = Rigid { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: V3 { x: 0.0, y: 0.0, z: 0.0 } };

    pub fn moved(t: V3) -> Rigid {
        Rigid { t, ..Rigid::ID }
    }

    /// Right-hand turn by `th` about the unit vector `a` through `c`.
    pub fn about(c: V3, a: V3, th: f64) -> Rigid {
        let (s, k) = th.sin_cos();
        let v = 1.0 - k;
        let m = [
            [k + a.x * a.x * v, a.x * a.y * v - a.z * s, a.x * a.z * v + a.y * s],
            [a.y * a.x * v + a.z * s, k + a.y * a.y * v, a.y * a.z * v - a.x * s],
            [a.z * a.x * v - a.y * s, a.z * a.y * v + a.x * s, k + a.z * a.z * v],
        ];
        let r = Rigid { m, t: v3(0.0, 0.0, 0.0) };
        Rigid { m, t: c - r.point(c) }
    }

    pub fn dir(&self, p: V3) -> V3 {
        let m = &self.m;
        v3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z,
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z,
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z,
        )
    }

    pub fn point(&self, p: V3) -> V3 {
        self.dir(p) + self.t
    }

    /// `self` after `a`.
    pub fn after(&self, a: &Rigid) -> Rigid {
        let mut m = [[0.0; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, x) in row.iter_mut().enumerate() {
                *x = (0..3).map(|k| self.m[i][k] * a.m[k][j]).sum();
            }
        }
        Rigid { m, t: self.point(a.t) }
    }
}
