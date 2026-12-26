// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lettering as an outline: `extrude Title letters("Floor {i + 1}", cx, cy, height[, width]) z(a, b)`.
//! Braces hold a text parameter or a formula, the copy number included; (cx, cy) is the middle of
//! the line, `height` that of a capital, `width` the most the line may take. It reads from the side
//! of the second z value. As a void it is engraved.

use super::expr::{Expr, ANGLE, LENGTH};
use super::{ex, split_top, unquote, Resolved};
use crate::math::{v2, V2};
use crate::poly;

/// The browser build's interface draws with these bytes too (`ddc-ui`): one copy, so a static.
pub static SEMIBOLD: &[u8] = include_bytes!("../../../ui/assets/fonts/DDCSans-SemiBold.ttf");

/// Most characters of one line.
pub const MAX_CHARS: usize = 200;

const USAGE: &str = "letters(\"text {Param}\", cx, cy, height[, width])";

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    /// A text parameter or a formula.
    Of(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Letters {
    pub say: Vec<Piece>,
    pub at: [Expr; 2],
    pub height: Expr,
    pub width: Option<Expr>,
}

/// An outline with its holes: the first runs counter-clockwise, the others clockwise.
pub(super) type Region = (Vec<V2>, Vec<Vec<V2>>);

pub(super) fn parse(a: &str) -> Result<Letters, String> {
    let v = split_top(a);
    let (4 | 5, Some(first)) = (v.len(), v.first()) else { return Err(format!("use {USAGE}")) };
    let mut say = vec![];
    match unquote(first) {
        None => say.push(Piece::Of(ex(first)?)),
        Some(t) => {
            let mut rest = t.as_str();
            while let Some((before, after)) = rest.split_once('{') {
                let (inner, tail) = after.split_once('}').ok_or_else(|| format!("letters: a brace is not closed in \"{t}\""))?;
                say.push(Piece::Text(before.into()));
                say.push(Piece::Of(ex(inner)?));
                rest = tail;
            }
            say.push(Piece::Text(rest.into()));
        }
    }
    Ok(Letters { say, at: [ex(&v[1])?, ex(&v[2])?], height: ex(&v[3])?, width: v.get(4).map(|s| ex(s)).transpose()? })
}

impl Letters {
    /// Formulas to check; a lone name may be a text parameter and is read when it is drawn.
    pub(super) fn exprs(&self) -> Vec<&Expr> {
        let own = self.say.iter().filter_map(|p| match p {
            Piece::Of(e) if !matches!(e, Expr::Var(_)) => Some(e),
            _ => None,
        });
        own.chain(&self.at).chain([&self.height]).chain(&self.width).collect()
    }

    /// Names the text itself reads.
    pub(super) fn names(&self, out: &mut Vec<String>) {
        for p in &self.say {
            if let Piece::Of(e) = p {
                e.vars(out);
            }
        }
    }

    pub(super) fn text(&self, r: &Resolved) -> Result<String, String> {
        let mut out = String::new();
        for p in &self.say {
            match p {
                Piece::Text(t) => out.push_str(t),
                Piece::Of(Expr::Var(n)) if r.texts.contains_key(n) => out.push_str(&r.texts[n]),
                Piece::Of(e) => {
                    let q = e.eval(&|s| r.quantity(s))?;
                    let v = match q.d {
                        d if d == LENGTH => q.v * 1000.0,
                        d if d == ANGLE => q.v.to_degrees(),
                        _ => q.v,
                    };
                    let v = (v * 100.0).round() / 100.0;
                    out.push_str(&format!("{}", if v == 0.0 { 0.0 } else { v }));
                }
            }
        }
        match out.chars().count() {
            n if n > MAX_CHARS => Err(format!("letters: {n} characters, {MAX_CHARS} is the limit of one line")),
            _ if out.trim().is_empty() => Err("letters: the text is empty; hide the part with visible instead".into()),
            _ => Ok(out),
        }
    }
}

struct Pen {
    scale: f64,
    x: f64,
    steps: usize,
    at: V2,
    open: Vec<V2>,
    loops: Vec<Vec<V2>>,
}

impl Pen {
    fn p(&self, x: f32, y: f32) -> V2 {
        v2((self.x + f64::from(x)) * self.scale, f64::from(y) * self.scale)
    }
    fn to(&mut self, q: V2) {
        if (q - self.at).len() > 1e-9 {
            self.open.push(q);
            self.at = q;
        }
    }
    fn end(&mut self) {
        let mut l = std::mem::take(&mut self.open);
        while l.len() > 1 && (l[0] - l[l.len() - 1]).len() <= 1e-9 {
            l.pop();
        }
        // a point on the straight line through its neighbours makes sliver triangles in the caps
        let mut k = 0;
        while l.len() >= 3 && k < l.len() {
            let n = l.len();
            let (a, b, c) = (l[(k + n - 1) % n], l[k], l[(k + 1) % n]);
            let (u, w) = (b - a, c - b);
            if (u.x * w.y - u.y * w.x).abs() <= 1e-9 * u.len() * w.len() && u.x * w.x + u.y * w.y > 0.0 {
                l.remove(k);
                k = k.saturating_sub(1);
            } else {
                k += 1;
            }
        }
        if l.len() >= 3 {
            self.loops.push(l);
        }
    }
}

impl ttf_parser::OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.end();
        self.at = self.p(x, y);
        self.open.push(self.at);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let q = self.p(x, y);
        self.to(q);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.at, self.p(x1, y1), self.p(x, y));
        for k in 1..=self.steps {
            let t = k as f64 / self.steps as f64;
            self.to(a * ((1.0 - t) * (1.0 - t)) + b * (2.0 * t * (1.0 - t)) + c * (t * t));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.at, self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        for k in 1..=self.steps {
            let t = k as f64 / self.steps as f64;
            let u = 1.0 - t;
            self.to(a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t));
        }
    }
    fn close(&mut self) {
        self.end();
    }
}

/// The line `text` with its middle at 0, capitals `height` high, no wider than `width`; `steps`
/// chords for each curve of the font.
pub(super) fn regions(text: &str, height: f64, width: Option<f64>, steps: usize) -> Result<Vec<Region>, String> {
    let face = ttf_parser::Face::parse(SEMIBOLD, 0).map_err(|e| format!("letters: {e}"))?;
    let cap = f64::from(face.capital_height().unwrap_or(1400).max(1));
    if !(height.is_finite() && height > 1e-6) {
        return Err(format!("letters: the height of a capital must be above 0, got {height}"));
    }
    let mut pen = Pen { scale: height / cap, x: 0.0, steps: steps.max(1), at: v2(0.0, 0.0), open: vec![], loops: vec![] };
    for c in text.chars() {
        let c = if c.is_whitespace() { ' ' } else { c };
        let g = face.glyph_index(c).ok_or_else(|| format!("letters: the font has no '{c}'; it writes Latin, Greek and Cyrillic"))?;
        pen.open.clear();
        face.outline_glyph(g, &mut pen);
        pen.end();
        pen.x += f64::from(face.glyph_hor_advance(g).unwrap_or(0));
    }
    let mut loops = pen.loops;
    let (lo, hi) = loops.iter().flatten().fold((f64::MAX, f64::MIN), |b, p| (b.0.min(p.x), b.1.max(p.x)));
    if loops.is_empty() || hi - lo <= 0.0 {
        return Err("letters: the text has nothing to draw".into());
    }
    let fit = match width {
        Some(w) if !(w.is_finite() && w > 1e-6) => return Err(format!("letters: the width must be above 0, got {w}")),
        Some(w) => (w / (hi - lo)).min(1.0),
        None => 1.0,
    };
    let mid = v2((lo + hi) / 2.0, height / 2.0);
    loops.iter_mut().flatten().for_each(|p| *p = (*p - mid) * fit);
    // the largest loop is an outside, and loops that turn its way are too
    let areas: Vec<f64> = loops.iter().map(|l| poly::area(l)).collect();
    let sign = areas.iter().copied().max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(1.0).signum();
    let mut out: Vec<(f64, Region)> = vec![];
    let mut holes = vec![];
    for (mut l, a) in loops.into_iter().zip(areas) {
        let outside = a * sign > 0.0;
        if (a > 0.0) != outside {
            l.reverse();
        }
        match outside {
            true => out.push((a.abs(), (l, vec![]))),
            false => holes.push(l),
        }
    }
    for h in holes {
        let around = out.iter_mut().filter(|o| poly::contains(std::slice::from_ref(&o.1 .0), h[0])).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(o) = around {
            o.1 .1.push(h);
        }
    }
    Ok(out.into_iter().map(|o| o.1).collect())
}

pub(super) fn area(rs: &[Region]) -> f64 {
    rs.iter().map(|(o, h)| poly::area(o) + h.iter().map(|h| poly::area(h)).sum::<f64>()).sum()
}
