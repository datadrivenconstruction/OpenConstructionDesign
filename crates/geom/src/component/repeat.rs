// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How parts stand and repeat: the placement clauses of a body, a symbol, a nested part or a
//! `group` of them. A group's clauses act on its members together, after their own, so a door
//! leaf with its handle turns and mirrors as one:
//!
//! ```text
//! extrude Tread rect(0, -0.1m, 0.8m, 0.1m) z(0, 40mm) each(i, N) turn(i * Step, 0, 0) move(0, 0, i * Rise)
//! group Leaf parts(Panel, Glass, Handle) turn(Open, Xa, 0) mirror(x, 0)
//! group Bracket parts(Plate, Rib, Bore) subtract     # one body: Plate and Rib less Bore
//! ```

use super::expr::{self, Expr, ANGLE, LENGTH, NUMBER};
use super::outline;
use super::{axis, axis_last, ex, exprs, split_top, Pattern, Resolved, MAX_PATTERN};
use std::borrow::Cow;

/// Words `Repeat::clause` reads.
pub const WORDS: [&str; 10] = ["array", "grid", "polar", "along", "turn", "move", "mirror", "flip", "each", "when"];

/// Where a member stands: clauses in the order they act, its copy counters and its condition.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Repeat {
    pub pattern: Vec<Pattern>,
    /// `each(i, N)`: N copies, each evaluated with its own `i` = 0, 1, .. N - 1 in every formula.
    pub each: Vec<(String, Expr)>,
    /// `when(condition)`: the copy is made only while it holds.
    pub when: Vec<Expr>,
}

impl std::ops::Deref for Repeat {
    type Target = Vec<Pattern>;
    fn deref(&self) -> &Vec<Pattern> {
        &self.pattern
    }
}

/// Clauses alone, as a definition gives them in `pattern`.
pub fn clauses(s: &str) -> Result<Repeat, String> {
    let mut r = Repeat::default();
    for (w, a) in super::items(s)? {
        let known = match &a {
            Some(a) => r.clause(&w, a)?,
            None => false,
        };
        if !known {
            return Err(format!("'{w}' is not one of {}", WORDS.join(", ")));
        }
    }
    Ok(r)
}

/// Members placed together.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    /// Bodies, nested parts, connectors, symbols and other groups.
    pub parts: Vec<String>,
    pub at: Repeat,
    /// `union`, `subtract` (the first part less the others) or `intersect`: the parts become one
    /// body of the group's name, exact on their meshes.
    pub op: Option<crate::csg::BoolOp>,
}

/// Words that make a group one body.
pub const OPS: [(&str, crate::csg::BoolOp); 3] =
    [("union", crate::csg::BoolOp::Union), ("subtract", crate::csg::BoolOp::Subtract), ("intersect", crate::csg::BoolOp::Intersect)];

fn zero(d: expr::Dim) -> Expr {
    Expr::Num(expr::q(0.0, d))
}

impl Repeat {
    /// Reads one clause; false when the word is not one of these.
    pub(super) fn clause(&mut self, w: &str, a: &str) -> Result<bool, String> {
        match w {
            "array" => self.pattern.push(Pattern::Array(exprs::<4>(w, a)?)),
            "grid" => self.pattern.push(Pattern::Grid(exprs::<4>(w, a)?)),
            "polar" => {
                let (v, ax) = axis_last(split_top(a), &[4, 5]);
                let mut e: Vec<Expr> = v.iter().map(|s| ex(s)).collect::<Result<_, _>>()?;
                if e.len() == 3 {
                    e.push(Expr::Num(expr::q(std::f64::consts::TAU, ANGLE)));
                }
                let e: [Expr; 4] = e.try_into().map_err(|_| "polar(n, cx, cy[, sweep][, x|y])".to_string())?;
                self.pattern.push(Pattern::Polar(e, ax));
            }
            "along" => {
                let usage = "along(n, x0, y0, z0, x1, y1, z1, ...): n copies spread over the path from end to end; draw the part at the origin, its x looks along the path";
                let v = split_top(a);
                let path = outline::parse::<3>(w, v.get(1..).unwrap_or_default())?;
                let mut counts = vec![];
                outline::counters(&path, &mut counts);
                if path.len() < 2 || !counts.is_empty() {
                    return Err(usage.into());
                }
                self.pattern.push(Pattern::Along([ex(&v[0])?, zero(LENGTH), zero(LENGTH), zero(LENGTH)], path));
            }
            "turn" => {
                let (v, ax) = axis_last(split_top(a), &[2, 4]);
                let mut e: Vec<Expr> = v.iter().map(|s| ex(s)).collect::<Result<_, _>>()?;
                if e.len() == 1 {
                    e.extend([zero(LENGTH), zero(LENGTH)]);
                }
                e.push(zero(NUMBER));
                let e: [Expr; 4] = e.try_into().map_err(|_| "turn(angle[, cx, cy][, x|y])".to_string())?;
                self.pattern.push(Pattern::Turn(e, ax));
            }
            "move" => {
                let [x, y, z] = exprs::<3>(w, a)?;
                self.pattern.push(Pattern::Move([x, y, z, zero(LENGTH)]));
            }
            "mirror" | "flip" => {
                let usage = || format!("{w}(x|y|z, at): the plane across that axis at the coordinate `at`; mirror keeps the part and adds its image, flip leaves only the image");
                let v = split_top(a);
                let (ax, at) = match v.as_slice() {
                    [ax] => (ax, zero(LENGTH)),
                    [ax, at] => (ax, ex(at)?),
                    _ => return Err(usage()),
                };
                let ax = axis(&ax.to_lowercase()).map_err(|_| usage())?;
                self.pattern.push(Pattern::Mirror([at, zero(LENGTH), zero(LENGTH), zero(LENGTH)], ax, w == "mirror"));
            }
            "each" => {
                let v = split_top(a);
                let [i, n] = v.as_slice() else {
                    return Err("each(i, N): N copies, the formulas of copy 0, 1, .. N - 1 read its number as i".into());
                };
                if !i.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) || !i.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return Err(format!("each(i, N): '{i}' is no name for the copy number"));
                }
                if self.each.iter().any(|e| e.0 == *i) {
                    return Err(format!("each: {i} counts twice"));
                }
                self.each.push((i.clone(), ex(n)?));
            }
            "when" => self.when.push(ex(a)?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn exprs(&self) -> impl Iterator<Item = &Expr> {
        let paths = self.pattern.iter().flat_map(|p| {
            let mut v = vec![];
            if let Pattern::Along(_, path) = p {
                outline::exprs(path, &mut v);
            }
            v
        });
        self.pattern.iter().flat_map(|p| p.exprs().iter()).chain(paths).chain(self.each.iter().map(|e| &e.1)).chain(&self.when)
    }

    pub fn is_empty(&self) -> bool {
        self.pattern.is_empty() && self.each.is_empty() && self.when.is_empty()
    }
}

/// The clauses that place one member: its own, then those of the groups around it.
pub(super) struct Chain<'a>(pub Vec<&'a Repeat>);

impl<'a> Chain<'a> {
    pub fn patterns(&self) -> impl Iterator<Item = &'a Pattern> + '_ {
        self.0.iter().flat_map(|r| r.pattern.iter())
    }

    pub fn counters(&self) -> impl Iterator<Item = &'a (String, Expr)> + '_ {
        self.0.iter().rev().flat_map(|r| r.each.iter())
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|r| r.is_empty())
    }

    /// The values each copy is evaluated with: `r` itself without counters. Outer counters run
    /// first, so a count inside a group may follow the group's own copy number.
    pub fn copies<'r>(&self, r: &'r Resolved) -> Result<Vec<Cow<'r, Resolved>>, String> {
        let mut out = vec![Cow::Borrowed(r)];
        for (i, n) in self.counters() {
            let mut next = vec![];
            for c in out {
                let q = n.eval(&|s| c.nums.get(s).copied())?;
                if q.d != NUMBER || !q.v.is_finite() || (q.v - q.v.round()).abs() > 1e-6 || q.v < -1e-6 {
                    return Err(format!("each({i}, N): N must be a whole number from 0 to {MAX_PATTERN}, got {}", expr::literal(q)));
                }
                let n = q.v.round() as usize;
                if next.len() + n > MAX_PATTERN {
                    return Err(format!("each({i}, N) makes more than {MAX_PATTERN} copies"));
                }
                next.extend((0..n).map(|k| {
                    let mut c = c.clone();
                    c.to_mut().nums.insert(i.clone(), expr::q(k as f64, NUMBER));
                    c
                }));
            }
            out = next;
        }
        for w in self.0.iter().flat_map(|r| &r.when) {
            let mut kept = vec![];
            for c in out {
                if w.eval(&|s| c.nums.get(s).copied())?.v != 0.0 {
                    kept.push(c);
                }
            }
            out = kept;
        }
        Ok(out)
    }
}

/// `group <name> parts(A, B, ...) <clauses>`.
pub(super) fn group(rest: &str) -> Result<Group, String> {
    let usage = "group <name> parts(A, B, ...) with union, subtract or intersect and any of turn, move, mirror, flip, array, grid, polar, each, when";
    let it = super::items(rest)?;
    let Some((name, None)) = it.first().cloned() else { return Err(usage.into()) };
    let (mut parts, mut at, mut op) = (vec![], Repeat::default(), None);
    for (w, a) in &it[1..] {
        match (w.as_str(), a) {
            ("parts", Some(a)) => parts = split_top(a),
            (w, None) if OPS.iter().any(|o| o.0 == w) => {
                if op.is_some() {
                    return Err(format!("group {name}: one of union, subtract or intersect"));
                }
                op = OPS.iter().find(|o| o.0 == w).map(|o| o.1);
            }
            (w, Some(a)) if at.clause(w, a)? => {}
            (w, _) => return Err(format!("unexpected '{w}' ({usage})")),
        }
    }
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return Err(usage.into());
    }
    if op.is_some() && parts.len() < 2 {
        return Err(format!("group {name}: union, subtract and intersect join two or more bodies"));
    }
    if at.is_empty() && op.is_none() {
        return Err(format!("group {name} does nothing: {usage}"));
    }
    Ok(Group { name, parts, at, op })
}

/// The groups around the member `name`, the nearest first.
pub(super) fn around<'a>(groups: &'a [Group], name: &str) -> Vec<&'a Group> {
    let mut out: Vec<&Group> = vec![];
    let mut of = name;
    while let Some(g) = groups.iter().find(|g| g.parts.iter().any(|p| p == of)) {
        if out.iter().any(|x| x.name == g.name) {
            break;
        }
        out.push(g);
        of = &g.name;
    }
    out
}

/// Every member exists and stands in one group, and no group holds itself.
pub(super) fn check(groups: &[Group], exists: &dyn Fn(&str) -> bool, taken: &dyn Fn(&str) -> bool) -> Result<(), (String, String)> {
    for (k, g) in groups.iter().enumerate() {
        let e = |m: String| Err((g.name.clone(), m));
        if taken(&g.name) || groups[..k].iter().any(|o| o.name == g.name) {
            return e("name used twice".into());
        }
        for (j, p) in g.parts.iter().enumerate() {
            if !exists(p) && !groups.iter().any(|o| o.name == *p) {
                return e(format!("parts: no body, nested part, connector, symbol or group {p}"));
            }
            if g.parts[..j].contains(p) || groups[..k].iter().any(|o| o.parts.contains(p)) {
                return e(format!("parts: {p} is already in a group; a part stands in one group, put that group into this one"));
            }
        }
        if around(groups, &g.name).iter().any(|o| o.name == g.name) {
            return e("the group holds itself".into());
        }
    }
    Ok(())
}
