// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Local check and repair of a floor plan read by a model: wall lines snap to the printed
//! dimensions, pieces cut at openings join again, ends meet at the corners, openings lie on a
//! wall, doubles go. What cannot be made sound is left out and listed. No model, no project.

use ddc_geom::rooms::{arrange, interior_point};
use ddc_geom::{v2, Tol, V2};
use serde_json::{json, Value as J};

type P2 = (f64, f64);

/// A wall line this near a printed dimension line is that line, metres.
const SNAP: f64 = 0.12;
/// A wall end this near the line of another wall ends there.
const CORNER: f64 = 0.3;
const SAME_THICKNESS: f64 = 0.03;
/// Thicknesses this near the common one are read noise of it, metres.
const EVEN_THICKNESS: f64 = 0.010;
/// A thickness that carries this share of all wall length is a type of its own: never evened.
const OWN_TYPE_SHARE: f64 = 0.2;
/// A closed space smaller than this, m2, or narrower on average, m, is a shaft or a gap.
const MIN_SPACE: f64 = 1.0;
const MIN_SPACE_WIDTH: f64 = 0.2;
const MIN_WALL: f64 = 0.2;
const DEFAULT_THICKNESS: f64 = 0.2;
/// Coordinates above this are not metres.
const MAX_EXTENT: f64 = ddc_ai::limits::PLAN_EXTENT.f();

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    pub a: P2,
    pub b: P2,
    pub t: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening {
    pub door: bool,
    /// Index into `Plan::walls`.
    pub wall: usize,
    /// Start of the opening from the wall's `a`.
    pub along: f64,
    pub width: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub name: String,
    pub at: P2,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub walls: Vec<Wall>,
    pub openings: Vec<Opening>,
    pub rooms: Vec<Label>,
    /// A point inside each closed space no label names.
    pub spaces: Vec<P2>,
    /// What was corrected, in words.
    pub fixed: Vec<String>,
    /// The same corrections as catalog key plus arguments, for the person's language.
    pub fixed_keys: Vec<(&'static str, Vec<(&'static str, String)>)>,
    /// What was left out or looks wrong: for the person to look at.
    pub check: Vec<J>,
}

impl Plan {
    fn fix(&mut self, key: &'static str, args: Vec<(&'static str, String)>, en: String) {
        self.fixed.push(en);
        self.fixed_keys.push((key, args));
    }
}

fn sub(a: P2, b: P2) -> P2 {
    (a.0 - b.0, a.1 - b.1)
}

fn dot(a: P2, b: P2) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: P2, b: P2) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn dist(a: P2, b: P2) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn cm(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn mm(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

impl Wall {
    pub fn len(&self) -> f64 {
        dist(self.a, self.b)
    }

    pub fn is_empty(&self) -> bool {
        self.len() < 1e-9
    }

    fn dir(&self) -> P2 {
        let (d, l) = (sub(self.b, self.a), self.len().max(1e-9));
        (d.0 / l, d.1 / l)
    }

    /// Distance along the wall, and off its line.
    fn locate(&self, p: P2) -> (f64, f64) {
        let d = sub(p, self.a);
        (dot(d, self.dir()), cross(self.dir(), d).abs())
    }

    fn at(&self, t: f64) -> P2 {
        let u = self.dir();
        (self.a.0 + u.0 * t, self.a.1 + u.1 * t)
    }

    /// The coordinate a straight wall keeps: 0 for x (a vertical wall), 1 for y.
    fn fixed_axis(&self) -> Option<usize> {
        if (self.a.0 - self.b.0).abs() < 1e-9 {
            Some(0)
        } else if (self.a.1 - self.b.1).abs() < 1e-9 {
            Some(1)
        } else {
            None
        }
    }

    /// The point lies on this wall, its ends included.
    fn has(&self, p: P2) -> bool {
        let (t, d) = self.locate(p);
        d < 0.01 && t > -0.01 && t < self.len() + 0.01
    }

    fn show(&self) -> J {
        json!({"a": [cm(self.a.0), cm(self.a.1)], "b": [cm(self.b.0), cm(self.b.1)], "thickness": cm(self.t)})
    }
}

/// The compact answer inside a model's reply: the outermost braces, whatever stands around them.
pub fn answer_json(text: &str) -> Result<J, String> {
    let (Some(i), Some(j)) = (text.find('{'), text.rfind('}')) else {
        return Err("the answer holds no plan".into());
    };
    if j < i {
        return Err("the answer holds no plan".into());
    }
    serde_json::from_str(&text[i..=j])
        .map_err(|_| "the plan in the answer is cut off or malformed".to_string())
}

fn numbers(v: &J, n: usize) -> Option<Vec<f64>> {
    let r: Vec<f64> = v.as_array()?.iter().map(J::as_f64).collect::<Option<_>>()?;
    (r.len() >= n && r.iter().all(|x| x.is_finite())).then_some(r)
}

fn rows<'a>(p: &'a J, k: &str) -> Result<&'a [J], String> {
    match &p[k] {
        J::Null => Ok(&[]),
        J::Array(a) => Ok(a),
        _ => Err(format!("{k} must be a list")),
    }
}

struct Raw {
    door: bool,
    at: P2,
    width: f64,
}

/// Reads the compact form, then repairs it.
pub fn repair(j: &J) -> Result<Plan, String> {
    let mut p = Plan::default();
    let mut walls = vec![];
    for (i, v) in rows(j, "walls")?.iter().enumerate() {
        let Some(n) = numbers(v, 4) else {
            p.check.push(
                json!({"what": "wall", "index": i, "reason": "not [x0, y0, x1, y1, thickness]"}),
            );
            continue;
        };
        walls.push(Wall {
            a: (n[0], n[1]),
            b: (n[2], n[3]),
            t: n.get(4).copied().unwrap_or(DEFAULT_THICKNESS),
        });
    }
    let mut raw = vec![];
    for (k, door) in [("doors", true), ("windows", false)] {
        for (i, v) in rows(j, k)?.iter().enumerate() {
            match numbers(v, 3) {
                Some(n) => raw.push(Raw {
                    door,
                    at: (n[0], n[1]),
                    width: n[2],
                }),
                None => p
                    .check
                    .push(json!({"what": k, "index": i, "reason": "not [x, y, width]"})),
            }
        }
    }
    let mut labels: Vec<Label> = vec![];
    for (i, v) in rows(j, "rooms")?.iter().enumerate() {
        let name = v[0].as_str().unwrap_or_default().trim();
        match (name.is_empty(), v[1].as_f64(), v[2].as_f64()) {
            (false, Some(x), Some(y)) => labels.push(Label {
                name: name.to_string(),
                at: (x, y),
            }),
            _ => p
                .check
                .push(json!({"what": "room", "index": i, "reason": "not [name, x, y]"})),
        }
    }
    let far = |q: P2| q.0.abs() > MAX_EXTENT || q.1.abs() > MAX_EXTENT;
    if walls.iter().any(|w| far(w.a) || far(w.b)) {
        return Err("plan coordinates must be metres".into());
    }
    for w in walls.iter_mut().filter(|w| !(0.04..=1.5).contains(&w.t)) {
        let mut c = w.show();
        c["what"] = json!("wall");
        c["reason"] = json!("thickness is not plausible, 0.2 m taken");
        p.check.push(c);
        w.t = DEFAULT_THICKNESS;
    }

    let evened = even_thickness(&mut walls);
    if evened > 0 {
        p.fix(
            "ai.att.fix_thickness",
            vec![("n", evened.to_string())],
            format!("{evened} wall thicknesses evened to the common one"),
        );
    }
    let n = walls.len();
    walls.retain(|w| w.len() >= 0.05);
    if walls.len() < n {
        p.fix(
            "ai.att.fix_empty",
            vec![("n", (n - walls.len()).to_string())],
            format!("{} empty walls left out", n - walls.len()),
        );
    }
    straighten(&mut walls);
    snap_to_dims(&mut walls, &j["dims"], &mut p);
    let n = walls.len();
    join_pieces(&mut walls, &raw);
    if walls.len() < n {
        p.fix(
            "ai.att.fix_joined",
            vec![("n", (n - walls.len()).to_string())],
            format!("{} wall pieces joined or doubles left out", n - walls.len()),
        );
    }
    let moved = close_corners(&mut walls);
    if moved > 0 {
        p.fix(
            "ai.att.fix_corners",
            vec![("n", moved.to_string())],
            format!("{moved} wall ends moved to their corners"),
        );
    }
    join_pieces(&mut walls, &raw);
    walls.retain(|w| {
        let keep = w.len() >= MIN_WALL;
        if !keep {
            let mut c = w.show();
            c["what"] = json!("wall");
            c["reason"] = json!("shorter than 0.2 m");
            p.check.push(c);
        }
        keep
    });
    if walls.is_empty() {
        return Err("no usable walls in the plan".into());
    }
    for (i, w) in walls.iter().enumerate() {
        for e in [w.a, w.b] {
            if !walls.iter().enumerate().any(|(k, o)| k != i && o.has(e)) {
                p.check.push(json!({"what": "wall_end", "at": [cm(e.0), cm(e.1)], "reason": "meets no other wall"}));
            }
        }
    }
    p.walls = walls;
    place_openings(&mut p, &raw);
    place_rooms(&mut p, labels);
    Ok(p)
}

/// Walls within 3 degrees of an axis lie on it; coordinates are rounded to 5 mm.
fn straighten(walls: &mut [Wall]) {
    let r = |x: f64| (x * 200.0).round() / 200.0;
    for w in walls {
        let (dx, dy) = ((w.a.0 - w.b.0).abs(), (w.a.1 - w.b.1).abs());
        if dx <= 0.0524 * dy {
            let x = (w.a.0 + w.b.0) / 2.0;
            (w.a.0, w.b.0) = (x, x);
        } else if dy <= 0.0524 * dx {
            let y = (w.a.1 + w.b.1) / 2.0;
            (w.a.1, w.b.1) = (y, y);
        }
        w.a = (r(w.a.0), r(w.a.1));
        w.b = (r(w.b.0), r(w.b.1));
    }
}

/// `dims: {x: [[4200, 3400, 2000], ...], y: ...}`: chains of printed millimetres from the origin
/// axis. A chain that does not end at the plan's far wall line says nothing about the axes
/// (clear sizes, outer faces, a misread number): it is listed, not used.
fn snap_to_dims(walls: &mut [Wall], dims: &J, p: &mut Plan) {
    for (axis, key) in [(0, "x"), (1, "y")] {
        let line = |w: &Wall| if axis == 0 { w.a.0 } else { w.a.1 };
        let far = walls
            .iter()
            .filter(|w| w.fixed_axis() == Some(axis))
            .map(line)
            .fold(0.0, f64::max);
        let mut lines: Vec<f64> = vec![];
        for chain in dims[key].as_array().into_iter().flatten() {
            let Some(c) = numbers(chain, 1).filter(|c| c.iter().all(|x| *x > 0.0)) else {
                p.check.push(json!({"what": "dimensions", "axis": key, "reason": "not a list of millimetres"}));
                continue;
            };
            let total = c.iter().sum::<f64>() / 1000.0;
            if (total - far).abs() > SNAP {
                p.check.push(json!({"what": "dimensions", "axis": key, "printed_m": cm(total), "plan_m": cm(far),
                    "reason": "the printed chain does not match the walls read"}));
                continue;
            }
            let mut at = 0.0;
            lines.push(at);
            for x in c {
                at += x / 1000.0;
                lines.push(mm(at));
            }
        }
        let mut n = 0;
        for w in walls.iter_mut().filter(|w| w.fixed_axis() == Some(axis)) {
            let v = line(w);
            let near = lines
                .iter()
                .copied()
                .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()));
            let Some(l) = near.filter(|l| (l - v).abs() <= SNAP) else {
                continue;
            };
            n += usize::from((l - v).abs() > 1e-3);
            if axis == 0 {
                (w.a.0, w.b.0) = (l, l);
            } else {
                (w.a.1, w.b.1) = (l, l);
            }
        }
        if n > 0 {
            p.fix(
                "ai.att.fix_dims",
                vec![("n", n.to_string()), ("axis", key.to_string())],
                format!("{n} walls moved to the printed {key} dimensions"),
            );
        }
    }
}

/// Joins pieces on one line that touch, overlap or are cut by an opening read in the gap.
fn join_pieces(walls: &mut Vec<Wall>, raw: &[Raw]) {
    // longest first, so a double gives way to the fuller wall
    walls.sort_by(|a, b| b.len().total_cmp(&a.len()));
    let mut i = 0;
    while i < walls.len() {
        let mut k = i + 1;
        while k < walls.len() {
            match joined(&walls[i], &walls[k], raw) {
                Some(w) => {
                    walls[i] = w;
                    walls.remove(k);
                    k = i + 1;
                }
                None => k += 1,
            }
        }
        i += 1;
    }
}

fn joined(w: &Wall, o: &Wall, raw: &[Raw]) -> Option<Wall> {
    if cross(w.dir(), o.dir()).abs() > 0.02 {
        return None;
    }
    let (s, ds) = w.locate(o.a);
    let (e, de) = w.locate(o.b);
    let (lo, hi, len) = (s.min(e), s.max(e), w.len());
    let off = ds.max(de);
    // the same wall read twice: the bodies overlap over the whole shorter one
    if off < (w.t + o.t) / 4.0 && lo > -0.1 && hi < len + 0.1 {
        return Some(*w);
    }
    if off > 0.05 || (w.t - o.t).abs() > SAME_THICKNESS {
        return None;
    }
    let (g0, g1) = if lo >= len {
        (len, lo)
    } else if hi <= 0.0 {
        (hi, 0.0)
    } else {
        (0.0, 0.0)
    };
    let gap = g1 - g0;
    let cut = raw.iter().any(|r| {
        let (t, d) = w.locate(r.at);
        d <= w.t / 2.0 + 0.1 && t > g0 && t < g1 && gap <= r.width + 0.2
    });
    if gap > 0.05 && !cut {
        return None;
    }
    Some(Wall {
        a: w.at(lo.min(0.0)),
        b: w.at(hi.max(len)),
        t: w.t,
    })
}

/// Slides each wall end along its own line to the wall it nearly meets; returns how many moved.
fn close_corners(walls: &mut [Wall]) -> usize {
    let old = walls.to_vec();
    let mut n = 0;
    for (i, w) in walls.iter_mut().enumerate() {
        let me = old[i];
        let to = |e: P2| -> P2 {
            let mut best: Option<(f64, P2)> = None;
            for (k, o) in old.iter().enumerate() {
                let den = cross(me.dir(), o.dir());
                if k == i || den.abs() < 0.2 {
                    continue;
                }
                let x = me.at(cross(sub(o.a, me.a), o.dir()) / den);
                let (t, d) = (o.locate(x).0, dist(x, e));
                if d <= CORNER
                    && t >= -CORNER
                    && t <= o.len() + CORNER
                    && best.is_none_or(|b| d < b.0)
                {
                    best = Some((d, x));
                }
            }
            let q = best.map_or(e, |b| b.1);
            (mm(q.0), mm(q.1))
        };
        let next = Wall {
            a: to(me.a),
            b: to(me.b),
            t: me.t,
        };
        if dot(sub(next.b, next.a), me.dir()) < MIN_WALL {
            continue;
        }
        n += [(next.a, me.a), (next.b, me.b)]
            .iter()
            .filter(|(q, r)| dist(*q, *r) > 2e-3)
            .count();
        *w = next;
    }
    n
}

/// Half the thickest wall standing at the end `e` of wall `i`: an opening keeps clear of it.
fn clear_at(walls: &[Wall], i: usize, e: P2) -> f64 {
    walls
        .iter()
        .enumerate()
        .filter(|(k, o)| *k != i && o.has(e))
        .map(|(_, o)| o.t / 2.0)
        .fold(0.05, f64::max)
}

fn place_openings(p: &mut Plan, raw: &[Raw]) {
    let mut moved = 0;
    for r in raw {
        let what = if r.door { "door" } else { "window" };
        let note = |reason: &str| json!({"what": what, "at": [cm(r.at.0), cm(r.at.1)], "width": cm(r.width), "reason": reason});
        if !(0.3..=8.0).contains(&r.width) {
            p.check.push(note("width is not plausible"));
            continue;
        }
        let host = p
            .walls
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                let (t, d) = w.locate(r.at);
                (d <= (w.t / 2.0 + 0.2).max(0.3) && t > -0.1 && t < w.len() + 0.1)
                    .then_some((i, t, d))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((i, t, d)) = host else {
            p.check.push(note("lies on no wall"));
            continue;
        };
        let w = p.walls[i];
        let lo = clear_at(&p.walls, i, w.a);
        let hi = w.len() - clear_at(&p.walls, i, w.b) - r.width;
        if hi < lo {
            p.check.push(note("wider than its wall"));
            continue;
        }
        let along = mm((t - r.width / 2.0).clamp(lo, hi));
        let over = p
            .openings
            .iter()
            .find(|o| {
                o.wall == i && along.max(o.along) < (along + r.width).min(o.along + o.width) - 0.01
            })
            .map(|o| o.door == r.door);
        if let Some(same) = over {
            p.check.push(note(if same {
                "read twice"
            } else {
                "overlaps another opening"
            }));
            continue;
        }
        moved += usize::from((along + r.width / 2.0 - t).hypot(d) > 0.01);
        let crossed = p.walls.iter().enumerate().any(|(k, o)| {
            k != i
                && [o.a, o.b].iter().any(|e| {
                    let (t, d) = w.locate(*e);
                    let h = o.t / 2.0 - 0.01;
                    d < 0.01 && t > along - h && t < along + r.width + h
                })
        });
        if crossed {
            p.check.push(note("drafted, but a wall ends inside it"));
        }
        p.openings.push(Opening {
            door: r.door,
            wall: i,
            along,
            width: r.width,
        });
    }
    if moved > 0 {
        p.fix(
            "ai.att.fix_openings",
            vec![("n", moved.to_string())],
            format!("{moved} openings moved onto their walls"),
        );
    }
}

/// Thicknesses within 1 cm of each other are one reading: clustered once around the one with
/// the most wall length (keys are never reassigned, so the result does not chain), and two
/// thicknesses that both carry a fifth of all length stay two types.
fn even_thickness(walls: &mut [Wall]) -> usize {
    let mut weight: Vec<(f64, f64)> = vec![];
    for w in walls.iter() {
        let t = (w.t * 1000.0).round() / 1000.0;
        match weight.iter_mut().find(|k| (k.0 - t).abs() < 1e-9) {
            Some(k) => k.1 += w.len(),
            None => weight.push((t, w.len())),
        }
    }
    let total: f64 = weight.iter().map(|k| k.1).sum();
    let mut order: Vec<usize> = (0..weight.len()).collect();
    order.sort_by(|&a, &b| {
        weight[b]
            .1
            .total_cmp(&weight[a].1)
            .then(weight[a].0.total_cmp(&weight[b].0))
    });
    let mut to: Vec<Option<f64>> = vec![None; weight.len()];
    for &c in &order {
        if to[c].is_some() {
            continue;
        }
        to[c] = Some(weight[c].0);
        for &o in &order {
            let near = (weight[o].0 - weight[c].0).abs() <= EVEN_THICKNESS + 1e-9;
            let both_big =
                weight[c].1 > OWN_TYPE_SHARE * total && weight[o].1 > OWN_TYPE_SHARE * total;
            if to[o].is_none() && near && !both_big {
                to[o] = Some(weight[c].0);
            }
        }
    }
    let mut moved = 0;
    for w in walls.iter_mut() {
        let t = (w.t * 1000.0).round() / 1000.0;
        let Some(i) = weight.iter().position(|k| (k.0 - t).abs() < 1e-9) else {
            continue;
        };
        if let Some(new) = to[i].filter(|n| (n - w.t).abs() > 5e-4) {
            w.t = new;
            moved += 1;
        }
    }
    moved
}

/// The closed spaces between these walls, bodies `t` thick.
fn spaces(walls: &[Wall]) -> Vec<ddc_geom::rooms::Region> {
    let bodies: Vec<Vec<V2>> = walls
        .iter()
        .filter(|w| w.len() > 1e-6)
        .map(|w| {
            let (u, h) = (w.dir(), w.t / 2.0);
            let c = |q: P2, s: f64| v2(q.0 - u.1 * s, q.1 + u.0 * s);
            vec![c(w.a, -h), c(w.b, -h), c(w.b, h), c(w.a, h)]
        })
        .collect();
    arrange(&bodies, Tol::default()).rooms
}

fn is_room(r: &ddc_geom::rooms::Region) -> bool {
    r.area >= MIN_SPACE && r.area >= MIN_SPACE_WIDTH * r.perimeter
}

fn inside(r: &ddc_geom::rooms::Region) -> Option<P2> {
    let rings: Vec<&[V2]> = std::iter::once(r.outer.as_slice())
        .chain(r.holes.iter().map(Vec::as_slice))
        .collect();
    interior_point(&rings).map(|q| (q.x, q.y))
}

/// A point inside each closed space of `walls` that holds none of `labels`: rooms a plan shows
/// by its walls alone.
pub fn open_spaces(walls: &[Wall], labels: &[P2]) -> Vec<P2> {
    spaces(walls)
        .iter()
        .filter(|r| is_room(r) && !labels.iter().any(|l| r.contains(v2(l.0, l.1))))
        .filter_map(inside)
        .collect()
}

fn place_rooms(p: &mut Plan, labels: Vec<Label>) {
    let rooms = spaces(&p.walls);
    let mut taken = vec![false; rooms.len()];
    for l in labels {
        let hit = rooms.iter().position(|r| r.contains(v2(l.at.0, l.at.1)));
        let reason = match hit {
            None => "is not inside closed walls",
            Some(i) if taken[i] => "shares a closed space with another label",
            Some(i) => {
                taken[i] = true;
                p.rooms.push(l);
                continue;
            }
        };
        p.check.push(json!({"what": "room", "name": l.name, "at": [cm(l.at.0), cm(l.at.1)], "reason": reason}));
    }
    p.spaces = rooms
        .iter()
        .zip(&taken)
        .filter(|(r, t)| !**t && is_room(r))
        .filter_map(|(r, _)| inside(r))
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> J {
        json!({"walls": [[0, 0, 6, 0, 0.3], [6, 0, 6, 4, 0.3], [6, 4, 0, 4, 0.3], [0, 4, 0, 0, 0.3]],
            "doors": [[3, 0, 0.9]], "windows": [[3, 4, 1.2]], "rooms": [["Room", 3, 2]]})
    }

    #[test]
    fn a_sound_plan_stays_as_it_is() {
        let p = repair(&square()).unwrap();
        assert_eq!((p.walls.len(), p.openings.len(), p.rooms.len()), (4, 2, 1));
        assert!(p.fixed.is_empty() && p.check.is_empty(), "{p:?}");
    }

    #[test]
    fn lines_snap_to_printed_dimensions_and_corners_close() {
        let mut j = square();
        j["walls"] = json!([
            [0.1, 0.02, 5.8, 0.02, 0.3],
            [6.08, 0.1, 6.08, 3.9, 0.3],
            [6, 3.95, 0, 3.95, 0.3],
            [0, 4, 0, 0.2, 0.3]
        ]);
        j["dims"] = json!({"x": [[6000]], "y": [[4000]]});
        let p = repair(&j).unwrap();
        let mut ends: Vec<P2> = p.walls.iter().flat_map(|w| [w.a, w.b]).collect();
        ends.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(ends.len(), 8);
        let want = [(0.0, 0.0), (0.0, 4.0), (6.0, 0.0), (6.0, 4.0)];
        for (i, e) in ends.iter().enumerate() {
            assert!(dist(*e, want[i / 2]) < 1e-9, "{ends:?}");
        }
        assert_eq!(p.rooms.len(), 1, "closed: {:?}", p.check);
    }

    #[test]
    fn a_chain_that_contradicts_the_walls_is_not_used() {
        let mut j = square();
        j["dims"] = json!({"x": [[5500]]});
        let p = repair(&j).unwrap();
        assert!(
            p.check.iter().any(|c| c["what"] == "dimensions"),
            "{:?}",
            p.check
        );
        assert!(p.walls.iter().any(|w| w.a.0 == 6.0));
    }

    #[test]
    fn pieces_join_only_over_an_opening_and_doubles_go() {
        let mut j = square();
        j["walls"] = json!([
            [0, 0, 2.5, 0, 0.3],
            [3.5, 0, 6, 0, 0.3],
            [6, 0, 6, 4, 0.3],
            [6, 4, 0, 4, 0.3],
            [0, 4.05, 6, 4.05, 0.3],
            [0, 4, 0, 0, 0.3],
            [2, 0, 2, 1, 0.1],
            [2, 3, 2, 4, 0.1]
        ]);
        let p = repair(&j).unwrap();
        assert_eq!(p.walls.len(), 6, "{:?}", p.walls);
        assert_eq!(
            p.walls.iter().filter(|w| w.t < 0.2).count(),
            2,
            "a real gap stays open"
        );
    }

    #[test]
    fn loose_openings_and_labels_are_listed() {
        let mut j = square();
        j["doors"] = json!([[3, 0.1, 0.9], [3.1, 0, 0.9], [3, 2, 0.9], [5.9, 0, 0.9]]);
        j["rooms"] = json!([["Room", 3, 2], ["Again", 2, 2], ["Out", 9, 9]]);
        let p = repair(&j).unwrap();
        assert_eq!(p.openings.iter().filter(|o| o.door).count(), 2);
        let last = p
            .openings
            .iter()
            .filter(|o| o.door)
            .map(|o| o.along)
            .fold(0.0, f64::max);
        assert!(
            (last - (6.0 - 0.15 - 0.9)).abs() < 1e-9,
            "clear of the corner wall: {last}"
        );
        assert_eq!(p.rooms.len(), 1);
        assert_eq!(p.check.len(), 4, "{:?}", p.check);
    }

    #[test]
    fn a_wavering_thickness_is_evened() {
        let mut j = square();
        j["walls"] = json!([
            [0, 0, 6, 0, 0.3],
            [6, 0, 6, 4, 0.29],
            [6, 4, 0, 4, 0.3],
            [0, 4, 0, 0, 0.31],
            [3, 0, 3, 4, 0.1]
        ]);
        j["rooms"] = json!([["Left", 1.5, 2], ["Right", 4.5, 2]]);
        j["doors"] = json!([]);
        j["windows"] = json!([]);
        let p = repair(&j).unwrap();
        let mut t: Vec<f64> = p.walls.iter().map(|w| w.t).collect();
        t.sort_by(f64::total_cmp);
        assert_eq!(t, [0.1, 0.3, 0.3, 0.3, 0.3], "{:?}", p.walls);
        assert!(
            p.fixed
                .iter()
                .any(|f| f.starts_with("2 wall thicknesses evened")),
            "{:?}",
            p.fixed
        );
        assert!(p.check.is_empty(), "{:?}", p.check);
    }

    #[test]
    fn different_wall_types_stay_and_clusters_do_not_chain() {
        let thick = |ts: &[(f64, f64)]| {
            let mut w: Vec<Wall> = ts
                .iter()
                .map(|&(t, len)| Wall {
                    a: (0.0, 0.0),
                    b: (len, 0.0),
                    t,
                })
                .collect();
            even_thickness(&mut w);
            w.iter().map(|w| w.t).collect::<Vec<_>>()
        };
        // 240 and 250 mm, both heavy: two real types
        assert_eq!(thick(&[(0.24, 10.0), (0.25, 10.0)]), [0.24, 0.25]);
        // 300 / 308 / 316: 316 is 16 mm from the heaviest, so it is not pulled along through 308
        assert_eq!(
            thick(&[(0.3, 10.0), (0.308, 2.0), (0.316, 1.0)]),
            [0.3, 0.3, 0.316]
        );
        // a light reading next to a heavy type still joins it
        assert_eq!(thick(&[(0.3, 20.0), (0.29, 1.0)]), [0.3, 0.3]);
    }

    #[test]
    fn closed_spaces_without_a_label_are_found() {
        let mut j = square();
        j["walls"] = json!([
            [0, 0, 6, 0, 0.3],
            [6, 0, 6, 4, 0.3],
            [6, 4, 0, 4, 0.3],
            [0, 4, 0, 0, 0.3],
            [3, 0, 3, 4, 0.1],
            [4.5, 0, 4.5, 4, 0.1]
        ]);
        j["rooms"] = json!([["Left", 1.5, 2]]);
        j["doors"] = json!([]);
        j["windows"] = json!([]);
        let p = repair(&j).unwrap();
        assert_eq!(p.rooms.len(), 1);
        let ats: Vec<f64> = p.spaces.iter().map(|q| q.0).collect();
        assert_eq!(ats.len(), 2, "{ats:?}");
        assert!(
            ats.iter().any(|x| (3.0..4.5).contains(x))
                && ats.iter().any(|x| (4.5..6.0).contains(x)),
            "{ats:?}"
        );
        assert!(p.check.is_empty(), "{:?}", p.check);
    }

    #[test]
    fn answers_are_found_in_prose_and_bad_ones_refused() {
        let t = "Here it is:\n```json\n{\"walls\": []}\n```\nDone.";
        assert!(repair(&answer_json(t).unwrap()).is_err(), "no walls");
        assert!(answer_json("no plan").is_err());
        assert!(answer_json("{\"walls\": [[0, 0, 1").is_err());
        assert!(
            repair(&json!({"walls": [[0, 0, 9600, 0, 300]]})).is_err(),
            "millimetres"
        );
    }
}
