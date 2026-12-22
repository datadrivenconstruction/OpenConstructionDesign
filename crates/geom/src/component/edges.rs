// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rounded and chamfered edges of an extrusion, loft or sweep, chosen by general rules:
//! `edges(round|chamfer, size[, size2], rule, ...)`. Side edges (along the body) become rounded
//! or cut corners of the outline before it is extruded or swept; the edges of the ends are
//! rounded or cut as one ring. A size too big for the body is cut down to fit and reported.

use super::expr::Expr;
use super::Axis;
use crate::math::{v2, V2};
use std::f64::consts::{PI, TAU};

pub const USAGE: &str =
    "edges(round|chamfer, size[, size2], all|top|bottom|side|convex|along(x|y|z)|longer(L), ...)";

/// Parsed `edges(..)`: the operation, its sizes and which edges it takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Edges {
    pub chamfer: bool,
    /// Radius, or the chamfer setback; the second is the other setback of an uneven chamfer.
    pub size: Vec<Expr>,
    pub top: bool,
    pub bottom: bool,
    pub side: bool,
    pub convex: bool,
    pub along: Option<Axis>,
    pub longer: Option<Expr>,
}

impl Edges {
    /// `args` are the comma-separated parts inside the brackets.
    pub fn parse(args: &[String], ex: &dyn Fn(&str) -> Result<Expr, String>) -> Result<Edges, String> {
        let bad = |why: &str| format!("{why}; use {USAGE}");
        let chamfer = match args.first().map(|s| s.trim()) {
            Some("round" | "fillet") => false,
            Some("chamfer" | "bevel") => true,
            _ => return Err(bad("first say round or chamfer")),
        };
        let mut e = Edges { chamfer, size: vec![], top: false, bottom: false, side: false, convex: false, along: None, longer: None };
        let inner = |w: &str, head: &str| w.strip_prefix(head).and_then(|r| r.strip_prefix('(')).and_then(|r| r.strip_suffix(')')).map(str::trim).map(String::from);
        for a in &args[1..] {
            let w = a.trim();
            match w {
                "all" => (e.top, e.bottom, e.side) = (true, true, true),
                "top" => e.top = true,
                "bottom" => e.bottom = true,
                "side" | "sides" => e.side = true,
                "convex" => e.convex = true,
                _ => {
                    if let Some(x) = inner(w, "along") {
                        e.along = Some(match x.as_str() {
                            "x" => Axis::X,
                            "y" => Axis::Y,
                            "z" => Axis::Z,
                            _ => return Err(bad("along() takes x, y or z")),
                        });
                    } else if let Some(x) = inner(w, "longer") {
                        e.longer = Some(ex(&x)?);
                    } else if (e.size.is_empty() || (chamfer && e.size.len() < 2)) && !e.top && !e.bottom && !e.side && !e.convex && e.along.is_none() && e.longer.is_none() {
                        e.size.push(ex(w)?);
                    } else {
                        let why = if chamfer || e.size.is_empty() { "" } else { " (a round takes one radius)" };
                        return Err(bad(&format!("unknown edge rule '{w}'{why}")));
                    }
                }
            }
        }
        if e.size.is_empty() {
            return Err(bad("give the size"));
        }
        if !(e.top || e.bottom || e.side) {
            (e.top, e.bottom, e.side) = (true, true, true);
        }
        Ok(e)
    }

    pub fn exprs(&self) -> impl Iterator<Item = &Expr> {
        self.size.iter().chain(&self.longer)
    }
}

/// `Edges` with evaluated sizes (m) for one body along `dir` of length `len`.
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub chamfer: bool,
    pub a: f64,
    pub b: f64,
    pub top: bool,
    pub bottom: bool,
    pub side: bool,
    pub convex: bool,
    pub along: Option<Axis>,
    pub longer: f64,
}

impl Rule {
    /// Side edges (along the body, length `len`) are taken.
    pub fn sides(&self, dir: Option<Axis>, len: f64) -> bool {
        self.side && len > self.longer && self.along.is_none_or(|a| Some(a) == dir)
    }

    /// Which end edges of an outline (edge k runs from point k to k + 1) the rule takes, 0 or 1
    /// each; a smooth outline (`smooth`) is one closed edge, its length the perimeter.
    pub fn end_edges(&self, outline: &[V2], dir: Axis, smooth: bool) -> Vec<f64> {
        let n = outline.len();
        let seg = |k: usize| outline[(k + 1) % n] - outline[k];
        if smooth {
            let perim: f64 = (0..n).map(|k| seg(k).len()).sum();
            let on = self.along.is_none() && perim > self.longer;
            return vec![if on { 1.0 } else { 0.0 }; n];
        }
        (0..n)
            .map(|k| {
                let e = seg(k);
                let l = e.len();
                let par = match (self.along, dir) {
                    (None, _) => true,
                    (Some(a), d) if a == d => false,
                    // in-plane axes of the outline: z: (x, y); x: (y, z); y: (x, z)
                    (Some(a), d) => {
                        let u = matches!((a, d), (Axis::X, _) | (Axis::Y, Axis::X));
                        let t = if u { v2(1.0, 0.0) } else { v2(0.0, 1.0) };
                        l > 0.0 && e.cross(t).abs() < 1e-6 * l
                    }
                };
                if par && l > self.longer { 1.0 } else { 0.0 }
            })
            .collect()
    }
}

/// An outline with rounded or cut corners.
pub struct Rounded {
    pub pts: Vec<V2>,
    /// Exact area change, arcs as true circles.
    pub da: f64,
    /// The largest share a size was cut down to so that it fits its edges; 1 when all fit.
    pub fit: f64,
    /// Per segment (point i to i + 1): the edges of the input it follows, `(e0, e1, t)`: a
    /// straight run is `(k, k, 0)`, a corner run between edge e0 and e1 sits at share t.
    pub tags: Vec<(usize, usize, f64)>,
}

impl Rounded {
    /// Unchanged outline: every segment is its own edge.
    pub fn plain(p: &[V2]) -> Rounded {
        Rounded { pts: p.to_vec(), da: 0.0, fit: 1.0, tags: (0..p.len()).map(|k| (k, k, 0.0)).collect() }
    }

    /// Per-edge values `w` of the input carried to the segments; across a corner they blend.
    pub fn carry(&self, w: &[f64]) -> Vec<f64> {
        self.tags.iter().map(|&(a, b, t)| w[a] * (1.0 - t) + w[b] * t).collect()
    }
}

/// Corners of a counter-clockwise outline rounded on an arc of radius `a`, or cut back `a` along
/// the edge before and `b` along the edge after, where `pick(convex)` says; straight runs stay.
pub fn corners(p: &[V2], chamfer: bool, a: f64, b: f64, seg: usize, pick: &dyn Fn(bool) -> bool) -> Rounded {
    let n = p.len();
    if n < 3 || a <= 0.0 {
        return Rounded::plain(p);
    }
    let geo = |k: usize| {
        let c = p[k];
        let (pr, nx) = (p[(k + n - 1) % n], p[(k + 1) % n]);
        let (li, lo) = ((pr - c).len(), (nx - c).len());
        let (u, w) = ((pr - c) * (1.0 / li.max(1e-15)), (nx - c) * (1.0 / lo.max(1e-15)));
        let th = u.dot(w).clamp(-1.0, 1.0).acos();
        let convex = (c - pr).cross(nx - c) > 0.0;
        (c, u, w, li, lo, th, convex)
    };
    let take: Vec<bool> = (0..n)
        .map(|k| {
            let (.., th, convex) = geo(k);
            PI - th > 1e-3 && th > 1e-6 && pick(convex)
        })
        .collect();
    let (mut out, mut da, mut fit, mut tags) = (vec![], 0.0, 1.0f64, vec![]);
    for k in 0..n {
        let (c, u, w, li, lo, th, convex) = geo(k);
        let before = (k + n - 1) % n;
        if !take[k] {
            out.push(c);
            tags.push((k, k, 0.0));
            continue;
        }
        // an edge is shared with the next corner only when that one is cut too
        let share = |j: usize| if take[j] { 0.5 } else { 0.999 };
        let (ri, ro) = (li * share(before) * 0.999, lo * share((k + 1) % n) * 0.999);
        let sign = if convex { -1.0 } else { 1.0 };
        if chamfer {
            let f = 1f64.min(ri / a).min(ro / b);
            fit = fit.min(f);
            let (ta, tb) = (a * f, b * f);
            out.push(c + u * ta);
            out.push(c + w * tb);
            tags.push((before, k, 0.5));
            da += sign * 0.5 * ta * tb * th.sin();
        } else {
            let half = (th / 2.0).tan();
            let want = a / half;
            let t = want.min(ri).min(ro);
            fit = fit.min(t / want);
            let r = t * half;
            let bis = (u + w) * (1.0 / (u + w).len().max(1e-15));
            let o = c + bis * (r / (th / 2.0).sin());
            let (s, e) = (c + u * t - o, c + w * t - o);
            let sweep = PI - th;
            let dirn = if s.cross(e) >= 0.0 { 1.0 } else { -1.0 };
            let m = ((seg as f64 * sweep / TAU).ceil() as usize).max(1);
            for j in 0..=m {
                let (sn, cs) = (dirn * sweep * j as f64 / m as f64).sin_cos();
                out.push(o + v2(s.x * cs - s.y * sn, s.x * sn + s.y * cs));
                if j < m {
                    tags.push((before, k, (j as f64 + 0.5) / m as f64));
                }
            }
            da += sign * (r * t - r * r * sweep / 2.0);
        }
        tags.push((k, k, 0.0));
    }
    Rounded { pts: out, da, fit, tags }
}
