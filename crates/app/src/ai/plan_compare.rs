// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `place_underlay` with `compare`: a level of the model against a plan picture. The picture's
//! facts are the caller's reading (`plan`), or else the deterministic read of its walls, doors
//! and windows. Differences come back as a numbered list, marked on the tiles of `plan_overlay`.

use super::hand::Hand;
use super::session::Core;
use super::{fmt, plan_extras, plan_fix};
use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol};
use ddc_io::plan_image::{read_plan, Gray, ImageScale};
use serde_json::{json, Value as J};

type P = (f64, f64);

/// Metres a wall axis or an opening may be off and still be the same one.
const TOLERANCE: f64 = 0.15;
/// Metres furniture, stairs and railing ends may be off.
const NEAR: f64 = 0.6;
const MOST: usize = 60;

#[derive(Clone, Copy)]
pub struct Line {
    pub a: P,
    pub b: P,
}

struct Gap {
    door: bool,
    mid: P,
    width: f64,
    hand: Option<(String, String)>,
    id: i64,
}

#[derive(Default)]
struct Facts {
    /// Each wall as the straight pieces it runs along: one, or the chords of an arc.
    walls: Vec<Vec<Line>>,
    gaps: Vec<Gap>,
    /// Name, printed area (0 when none).
    rooms: Option<Vec<(String, f64)>>,
    furniture: Option<Vec<P>>,
    stairs: Option<Vec<P>>,
    railings: Option<Vec<(P, P)>>,
    /// The middle of each terrace drawn.
    terraces: Vec<P>,
}

pub struct Difference {
    pub what: String,
    pub at: P,
}

fn diff(what: impl Into<String>, at: P) -> Difference {
    Difference { what: what.into(), at }
}

fn dist(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}

fn off_line(p: P, l: &Line) -> f64 {
    let (d, q) = ((l.b.0 - l.a.0, l.b.1 - l.a.1), (p.0 - l.a.0, p.1 - l.a.1));
    let len2 = (d.0 * d.0 + d.1 * d.1).max(1e-12);
    let t = ((q.0 * d.0 + q.1 * d.1) / len2).clamp(0.0, 1.0);
    dist(p, (l.a.0 + d.0 * t, l.a.1 + d.1 * t))
}

/// The share of `l` that runs along some line of `others`, ends left out.
fn covered(l: &Line, others: &[Line], tol: f64) -> f64 {
    let len = dist(l.a, l.b);
    let n = ((len / 0.1).ceil() as usize).clamp(1, 400);
    let hits = (0..n)
        .filter(|i| {
            let t = (*i as f64 + 0.5) / n as f64;
            let p = (l.a.0 + (l.b.0 - l.a.0) * t, l.a.1 + (l.b.1 - l.a.1) * t);
            others.iter().any(|o| off_line(p, o) <= tol)
        })
        .count();
    hits as f64 / n as f64
}

/// Walls whose ends vote for a shift; in a larger plan the longest ones speak for it.
const MOST_WALLS: usize = 1000;
/// Cells of the vote looked at closely.
const PEAKS: usize = 32;

/// The distinct ends of the longest walls: the same choice on both sides, however they are listed.
fn ends_of(l: &[Line]) -> Vec<P> {
    let mut walls: Vec<(i64, Line)> = l.iter().map(|w| ((dist(w.a, w.b) * 20.0).round() as i64, *w)).collect();
    walls.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.a.0.total_cmp(&b.1.a.0)).then(a.1.a.1.total_cmp(&b.1.a.1)));
    let mut seen = std::collections::BTreeSet::new();
    let ends = walls.iter().take(MOST_WALLS).flat_map(|w| [w.1.a, w.1.b]);
    ends.filter(|p| seen.insert(((p.0 * 100.0).round() as i64, (p.1 * 100.0).round() as i64))).collect()
}

fn cell(p: P, side: f64) -> (i64, i64) {
    ((p.0 / side).floor() as i64, (p.1 / side).floor() as i64)
}

fn around(c: (i64, i64)) -> impl Iterator<Item = (i64, i64)> {
    (-1..=1).flat_map(move |x| (-1..=1).map(move |y| (c.0 + x, c.1 + y)))
}

/// The shift that lays the most ends of `from` on ends of `to`; none when fewer than three meet.
/// Every pair of ends votes for its shift on a grid, and only the fullest cells are tried.
pub fn shift_between(from: &[Line], to: &[Line], tol: f64) -> Option<P> {
    let (from, to) = (ends_of(from), ends_of(to));
    let side = tol.max(0.05);
    let mut votes: std::collections::HashMap<(i64, i64), (u32, f64, f64)> = Default::default();
    for f in &from {
        for t in &to {
            let s = (t.0 - f.0, t.1 - f.1);
            let v = votes.entry(cell(s, side)).or_default();
            *v = (v.0 + 1, v.1 + s.0, v.2 + s.1);
        }
    }
    // a shift on the edge of a cell is split between neighbours, so a peak counts them too
    let mut peaks: Vec<(u32, (i64, i64), P)> = votes
        .keys()
        .map(|&k| {
            let n: u32 = around(k).filter_map(|c| votes.get(&c)).map(|v| v.0).sum();
            let own = votes[&k];
            let mid = (own.1 / f64::from(own.0), own.2 / f64::from(own.0));
            (n, k, mid)
        })
        .collect();
    peaks.sort_by(|a, b| b.0.cmp(&a.0).then(a.2 .0.hypot(a.2 .1).total_cmp(&b.2 .0.hypot(b.2 .1))).then(a.1.cmp(&b.1)));
    let reach = 1.5 * side;
    let mut grid: std::collections::HashMap<(i64, i64), Vec<P>> = Default::default();
    for t in &to {
        grid.entry(cell(*t, reach)).or_default().push(*t);
    }
    // how far each end of `from`, moved by `s`, is off the nearest end within `within`
    let met = |s: P, within: f64| -> Vec<P> {
        let off = |q: &P| -> Option<P> {
            let q = add(*q, s);
            let near = around(cell(q, reach)).filter_map(|c| grid.get(&c)).flatten();
            let t = near.min_by(|a, b| dist(q, **a).total_cmp(&dist(q, **b)))?;
            (dist(q, *t) <= within).then_some((t.0 - q.0, t.1 - q.1))
        };
        from.iter().filter_map(off).collect()
    };
    let mut best: Option<(usize, f64, P)> = None;
    for (_, _, s) in peaks.into_iter().take(PEAKS) {
        let near = met(s, reach);
        let k = near.len().max(1) as f64;
        let mean = near.iter().fold((0.0, 0.0), |a, d| add(a, *d));
        let s = (s.0 + mean.0 / k, s.1 + mean.1 / k);
        let (n, size) = (met(s, tol).len(), s.0.hypot(s.1));
        if best.is_none_or(|b| n > b.0 || (n == b.0 && size < b.1)) {
            best = Some((n, size, s));
        }
    }
    best.filter(|b| b.0 >= 3).map(|b| b.2)
}

/// Pairs each of `a` with the nearest unused of `b` within `reach`.
fn pair_up<A, B>(a: &[A], b: &[B], reach: f64, d: impl Fn(&A, &B) -> f64) -> (Vec<(usize, usize)>, Vec<usize>, Vec<usize>) {
    let mut near: Vec<(f64, usize, usize)> = vec![];
    for (i, x) in a.iter().enumerate() {
        for (k, y) in b.iter().enumerate() {
            let v = d(x, y);
            if v <= reach {
                near.push((v, i, k));
            }
        }
    }
    near.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (mut ua, mut ub, mut pairs) = (vec![false; a.len()], vec![false; b.len()], vec![]);
    for (_, i, k) in near {
        if !ua[i] && !ub[k] {
            (ua[i], ub[k]) = (true, true);
            pairs.push((i, k));
        }
    }
    let left = |u: Vec<bool>| u.iter().enumerate().filter(|x| !*x.1).map(|x| x.0).collect();
    (pairs, left(ua), left(ub))
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn rows<T>(c: &Core, sql: &str, level: i64, f: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>, String> {
    let mut st = c.ed.model.sql().prepare(sql).map_err(err)?;
    let out = st.query_map([level], |r| f(r)).map_err(err)?.collect::<Result<_, _>>().map_err(err);
    out
}

/// Each wall of the level as straight pieces: a curved one as chords that stay on its arc.
pub fn model_walls(c: &Core, level: i64) -> Result<Vec<Vec<Line>>, String> {
    rows(c, "SELECT ax, ay, bx, by, bulge FROM wall WHERE level=?1 ORDER BY id", level, |r| {
        let (a, b, bulge): (P, P, f64) = ((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?), r.get(4)?);
        let arc = (bulge != 0.0).then(|| ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()).ok()).flatten();
        let Some(arc) = arc else { return Ok(vec![Line { a, b }]) };
        let parts = ((arc.sweep.abs() / 0.2).ceil() as usize).clamp(2, 64);
        let at = |k: usize| {
            let p = arc.point_at(arc.length() * k as f64 / parts as f64);
            (p.x, p.y)
        };
        Ok((0..parts).map(|k| Line { a: at(k), b: at(k + 1) }).collect())
    })
}

pub fn flat(walls: &[Vec<Line>]) -> Vec<Line> {
    walls.iter().flatten().copied().collect()
}

/// The deterministic read of the picture, in metres from its lower left corner.
pub struct PictureRead {
    pub walls: Vec<Line>,
    gaps: Vec<(bool, P, f64)>,
}

impl PictureRead {
    /// Turned by `deg` about its lower left corner, as a picture laid rotated is.
    pub fn turn(&mut self, deg: f64) {
        let (s, c) = deg.to_radians().sin_cos();
        let t = |p: P| (p.0 * c - p.1 * s, p.0 * s + p.1 * c);
        for w in &mut self.walls {
            (w.a, w.b) = (t(w.a), t(w.b));
        }
        for g in &mut self.gaps {
            g.1 = t(g.1);
        }
    }
}

pub fn read_picture(c: &Core, bytes: &[u8], m_per_px: f64) -> Result<PictureRead, String> {
    let (w, h, rgba) = crate::mat_tex::decode_image(bytes).ok_or("the picture does not decode")?;
    let g = Gray::from_rgba(w, h, &rgba).ok_or("the picture is empty")?;
    let types = ddc_io::drawing_model::wall_types(&c.ed.model).map_err(err)?;
    let r = read_plan(&g, &ImageScale::PxPerM(1.0 / m_per_px), &types, None)?;
    let p = r.proposals;
    let walls = p.walls.iter().map(|w| Line { a: w.a, b: w.b }).collect();
    let gaps = p
        .openings
        .iter()
        .filter_map(|o| {
            let w = p.walls.iter().find(|w| w.id == o.wall)?;
            let l = dist(w.a, w.b).max(1e-9);
            let t = (o.along + o.width / 2.0) / l;
            Some((o.kind == "door", (w.a.0 + (w.b.0 - w.a.0) * t, w.a.1 + (w.b.1 - w.a.1) * t), o.width))
        })
        .collect();
    Ok(PictureRead { walls, gaps })
}

/// Metres per pixel of the picture found by laying its walls on the walls of a reading, which
/// is in metres; an error says why it cannot be trusted.
pub fn scale_of_reading(c: &Core, bytes: &[u8], (w, h): (u32, u32), walls: &[Line]) -> Result<f64, String> {
    // the reach of the walls along x and along y
    let span = |l: &[Line]| {
        let p = || l.iter().flat_map(|w| [w.a, w.b]);
        let of = |f: fn(P) -> f64| p().map(f).fold(f64::MIN, f64::max) - p().map(f).fold(f64::MAX, f64::min);
        if l.is_empty() {
            (0.0, 0.0)
        } else {
            (of(|q| q.0), of(|q| q.1))
        }
    };
    let real = span(walls);
    if real.0 + real.1 <= 0.0 {
        return Err("the reading has no walls, so no scale can be found from it".into());
    }
    // the plan is taken to fill most of the picture, then measured again at what that gives
    let mut m = (real.0 + real.1) / (0.8 * f64::from(w + h));
    let mut read = read_picture(c, bytes, m)?;
    for _ in 0..2 {
        let drawn = span(&read.walls);
        if drawn.0 + drawn.1 <= 0.0 {
            return Err("no walls read on the picture".into());
        }
        m *= (real.0 + real.1) / (drawn.0 + drawn.1);
        read = read_picture(c, bytes, m)?;
    }
    let drawn = span(&read.walls);
    if real.0 > 1.0 && real.1 > 1.0 && drawn.0 > 1.0 && drawn.1 > 1.0 {
        let (x, y) = (real.0 / drawn.0, real.1 / drawn.1);
        if (x / y - 1.0).abs() > 0.03 {
            return Err(format!("the walls disagree: across they give a scale {:.0}% off the one along", (x / y - 1.0).abs() * 100.0));
        }
    }
    let s = shift_between(&read.walls, walls, 0.3).ok_or("the walls of the picture do not meet those of the plan")?;
    let moved: Vec<Line> = read.walls.iter().map(|w| Line { a: add(w.a, s), b: add(w.b, s) }).collect();
    let met = walls.iter().filter(|w| covered(w, &moved, 0.3) >= 0.6).count();
    if met * 10 < walls.len() * 6 {
        return Err(format!("only {met} of {} walls lie on the picture's", walls.len()));
    }
    Ok(m)
}

fn facts_of_picture(r: PictureRead, s: P) -> Facts {
    Facts {
        walls: r.walls.iter().map(|w| vec![Line { a: add(w.a, s), b: add(w.b, s) }]).collect(),
        gaps: r.gaps.into_iter().map(|(door, mid, width)| Gap { door, mid: add(mid, s), width, hand: None, id: 0 }).collect(),
        ..Facts::default()
    }
}

/// The caller's reading, repaired as `plan_from_image` repairs it and laid on the model.
fn facts_of_reading(plan: &J, model: &[Line], tol: f64) -> Result<Facts, String> {
    let p = plan_fix::repair(plan)?;
    let walls: Vec<Line> = p.walls.iter().map(|w| Line { a: w.a, b: w.b }).collect();
    let s = shift_between(&walls, model, tol).unwrap_or((0.0, 0.0));
    let gaps = p
        .openings
        .iter()
        .map(|o| {
            let w = &p.walls[o.wall];
            let t = (o.along + o.width / 2.0) / w.len().max(1e-9);
            let mid = (w.a.0 + (w.b.0 - w.a.0) * t, w.a.1 + (w.b.1 - w.a.1) * t);
            let hand = o.door.then(|| plan_extras::door_hand(plan_extras::row_of(plan, o.source), 0.0)).flatten();
            Gap { door: o.door, mid: add(mid, s), width: o.width, hand, id: 0 }
        })
        .collect();
    let areas = plan_extras::areas(plan);
    let mut used = vec![false; areas.len()];
    let rooms = p
        .rooms
        .iter()
        .map(|r| {
            let k = (0..areas.len()).find(|&k| !used[k] && areas[k].0 == r.name);
            let area = k.map_or(0.0, |k| {
                used[k] = true;
                areas[k].1
            });
            (r.name.clone(), area)
        })
        .collect::<Vec<_>>();
    let given = |k: &str| plan[k].is_array();
    Ok(Facts {
        walls: walls.iter().map(|w| vec![Line { a: add(w.a, s), b: add(w.b, s) }]).collect(),
        gaps,
        rooms: given("rooms").then_some(rooms),
        furniture: given("furniture").then(|| plan_extras::furniture(plan).iter().filter_map(|f| f.as_ref().ok()).map(|f| add(f.at, s)).collect()),
        stairs: given("stairs").then(|| plan_extras::stairs(plan).iter().filter_map(|f| f.as_ref().ok()).map(|f| add(f.from, s)).collect()),
        terraces: plan_extras::terraces(plan)
            .into_iter()
            .filter_map(Result::ok)
            .map(|t| {
                let n = t.path.len() as f64;
                let sum = t.path.iter().fold((0.0, 0.0), |a, p| add(a, *p));
                add((sum.0 / n, sum.1 / n), s)
            })
            .collect(),
        railings: given("railings").then(|| {
            let ok = plan_extras::railings(plan).into_iter().filter_map(Result::ok);
            ok.filter_map(|r| Some((add(*r.path.first()?, s), add(*r.path.last()?, s)))).collect()
        }),
    })
}

/// Where every piece of furniture and equipment of the level stands.
pub fn furniture(c: &Core, level: i64) -> Result<Vec<P>, String> {
    // a wall-hosted piece keeps x along the wall and y to its left
    rows(
        c,
        "SELECT p.x, p.y, w.ax, w.ay, w.bx, w.by FROM comp p LEFT JOIN wall w ON w.id=p.host_wall WHERE p.level=?1 ORDER BY p.id",
        level,
        |r| {
            let (x, y): (f64, f64) = (r.get(0)?, r.get(1)?);
            let (Some(ax), Some(ay), Some(bx), Some(by)) = (r.get::<_, Option<f64>>(2)?, r.get::<_, Option<f64>>(3)?, r.get::<_, Option<f64>>(4)?, r.get::<_, Option<f64>>(5)?) else {
                return Ok((x, y));
            };
            let l = (bx - ax).hypot(by - ay).max(1e-9);
            let u = ((bx - ax) / l, (by - ay) / l);
            Ok((ax + u.0 * x - u.1 * y, ay + u.1 * x + u.0 * y))
        },
    )
}

fn model_facts(c: &Core, level: i64) -> Result<Facts, String> {
    let m = &c.ed.model;
    let openings: Vec<(i64, bool, f64)> = rows(
        c,
        "SELECT o.id, o.kind, o.width FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 AND o.kind<>'void' ORDER BY o.id",
        level,
        |r| Ok((r.get(0)?, r.get::<_, String>(1)? == "door", r.get(2)?)),
    )?;
    let mut gaps = vec![];
    for (id, door, width) in openings {
        let f = m.opening_frame(id).map_err(err)?;
        gaps.push(Gap { door, mid: (f.mid.x, f.mid.y), width, hand: None, id });
    }
    let rooms: Vec<(i64, String)> = rows(c, "SELECT id, name FROM room WHERE level=?1 ORDER BY id", level, |r| Ok((r.get(0)?, r.get(1)?)))?;
    let mut named = vec![];
    for (id, name) in rooms {
        named.push((name, m.room_quantities(id).map_err(err)?.map_or(0.0, |q| q.area)));
    }
    let furniture = furniture(c, level)?;
    let stairs = rows(c, "SELECT x, y FROM stair WHERE level=?1 ORDER BY id", level, |r| Ok((r.get(0)?, r.get(1)?)))?;
    let points: Vec<(i64, f64, f64)> = rows(
        c,
        "SELECT v.railing, v.x, v.y FROM railing_vertex v JOIN railing g ON g.id=v.railing WHERE g.level=?1 AND g.stair IS NULL ORDER BY v.railing, v.idx",
        level,
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let mut ends: std::collections::BTreeMap<i64, (P, P)> = Default::default();
    for (id, x, y) in points {
        ends.entry(id).or_insert(((x, y), (x, y))).1 = (x, y);
    }
    Ok(Facts {
        walls: model_walls(c, level)?,
        gaps,
        rooms: Some(named),
        furniture: Some(furniture),
        stairs: Some(stairs),
        railings: Some(ends.into_values().collect()),
        terraces: vec![],
    })
}

/// The outer ring of every floor slab of the level.
pub fn floors(c: &Core, level: i64) -> Result<Vec<Vec<P>>, String> {
    let points: Vec<(i64, f64, f64)> = rows(
        c,
        "SELECT v.slab, v.x, v.y FROM slab_vertex v JOIN slab s ON s.id=v.slab WHERE s.level=?1 AND v.ring=0 ORDER BY v.slab, v.idx",
        level,
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let mut rings: std::collections::BTreeMap<i64, Vec<P>> = Default::default();
    for (id, x, y) in points {
        rings.entry(id).or_default().push((x, y));
    }
    Ok(rings.into_values().collect())
}

fn inside(p: P, ring: &[P]) -> bool {
    let mut odd = false;
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            odd = !odd;
        }
    }
    odd
}

fn kind(door: bool) -> &'static str {
    if door {
        "door"
    } else {
        "window"
    }
}

/// The share of a whole wall, straight or curved, that runs along `others`; its length too.
fn wall_covered(w: &[Line], others: &[Line], tol: f64) -> (f64, f64) {
    let len: f64 = w.iter().map(|l| dist(l.a, l.b)).sum();
    let on: f64 = w.iter().map(|l| covered(l, others, tol) * dist(l.a, l.b)).sum();
    (on / len.max(1e-9), len)
}

fn walls_differ(drawn: &[Vec<Line>], built: &[Vec<Line>], tol: f64, out: &mut Vec<Difference>) {
    for (walls, others, what) in [(drawn, flat(built), "wall drawn, not in the model"), (built, flat(drawn), "wall in the model, not drawn")] {
        for w in walls {
            let (on, len) = wall_covered(w, &others, tol);
            if let (true, Some(m)) = (on < 0.8, w.get(w.len() / 2)) {
                let at = if w.len() % 2 == 1 { ((m.a.0 + m.b.0) / 2.0, (m.a.1 + m.b.1) / 2.0) } else { m.a };
                out.push(diff(format!("{what}, {len:.2} m long"), at));
            }
        }
    }
}

/// Why the two plans cannot be compared, when they do not lie on each other at all: a list of
/// differences would then name everything.
fn unmatched(drawn: &[Vec<Line>], built: &[Vec<Line>], tol: f64) -> Option<&'static str> {
    if built.is_empty() {
        return Some("the model has no walls on this level: nothing to compare with yet");
    }
    let share = |walls: &[Vec<Line>], others: Vec<Line>| {
        let on = walls.iter().filter(|w| wall_covered(w, &others, tol).0 >= 0.6).count();
        on as f64 / walls.len().max(1) as f64
    };
    (share(drawn, flat(built)).max(share(built, flat(drawn))) < 0.5)
        .then_some("the walls of the drawing do not meet those of the model, so no differences are listed: give an anchor (place_underlay) or the reading in the model's metres (plan)")
}

/// True when a drawn hand could not tell the sides apart, so only the hinge was compared.
fn gaps_differ(c: &Core, drawn: &[Gap], built: &[Gap], tol: f64, out: &mut Vec<Difference>) -> Result<bool, String> {
    let mut alike = false;
    let (pairs, missing, extra) = pair_up(drawn, built, (2.0 * tol).max(0.3), |a, b| dist(a.mid, b.mid));
    let m = &c.ed.model;
    let site = super::hand::site(m)?;
    for (i, k) in pairs {
        let (d, b) = (&drawn[i], &built[k]);
        if d.door != b.door {
            out.push(diff(format!("{} drawn, {} in the model", kind(d.door), kind(b.door)), d.mid));
            continue;
        }
        if (d.width - b.width).abs() > tol {
            out.push(diff(format!("{} {:.2} m wide, drawn {:.2}", kind(b.door), b.width, d.width), d.mid));
        }
        let Some((hinge, into)) = &d.hand else { continue };
        let now = m.opening_swing(b.id).map_err(err)?;
        let both = super::hand::fits_both(m, &site, b.id, into);
        alike |= both;
        let want = Hand { hinge: Some(hinge.to_lowercase()), opens_into: (!both).then(|| into.clone()) };
        let said = super::hand::words(m, &site, b.id).unwrap_or_default();
        match super::hand::swing_of(m, &site, b.id, &want, now) {
            Ok(s) if s == now => {}
            Ok(_) => out.push(diff(format!("door:{} {said}; drawn opening into {}, hinge {}", b.id, fmt::text(into), fmt::text(hinge)), d.mid)),
            Err(e) => out.push(diff(format!("door:{} {said}; the drawn hand does not fit: {e}", b.id), d.mid)),
        }
    }
    for i in missing {
        out.push(diff(format!("{} drawn, not in the model", kind(drawn[i].door)), drawn[i].mid));
    }
    for k in extra {
        out.push(diff(format!("{} in the model, not drawn", kind(built[k].door)), built[k].mid));
    }
    Ok(alike)
}

fn rooms_differ(drawn: &[(String, f64)], built: &[(String, f64)], out: &mut Vec<Difference>) {
    let same = |a: &(String, f64), b: &(String, f64)| {
        if a.0.to_lowercase() != b.0.to_lowercase() {
            f64::INFINITY
        } else if a.1 > 0.0 {
            (a.1 - b.1).abs()
        } else {
            0.0
        }
    };
    let (pairs, missing, extra) = pair_up(drawn, built, f64::MAX, same);
    for (i, k) in pairs {
        let (d, b) = (&drawn[i], &built[k]);
        if d.1 > 0.0 && (d.1 - b.1).abs() > (0.05 * d.1).max(0.5) {
            out.push(diff(format!("room {}: {:.2} m2, drawn {:.2}", fmt::text(&b.0), b.1, d.1), (f64::NAN, f64::NAN)));
        }
    }
    for i in missing {
        out.push(diff(format!("room {} drawn, not in the model", fmt::text(&drawn[i].0)), (f64::NAN, f64::NAN)));
    }
    for k in extra {
        out.push(diff(format!("room {} in the model, not drawn", fmt::text(&built[k].0)), (f64::NAN, f64::NAN)));
    }
}

fn places_differ<T>(what: &str, drawn: &[T], built: &[T], d: impl Fn(&T, &T) -> f64, at: impl Fn(&T) -> P, out: &mut Vec<Difference>) {
    let (_, missing, extra) = pair_up(drawn, built, NEAR, d);
    for i in missing {
        out.push(diff(format!("{what} drawn, not in the model"), at(&drawn[i])));
    }
    for k in extra {
        out.push(diff(format!("{what} in the model, not drawn"), at(&built[k])));
    }
}

pub struct Report {
    pub differences: Vec<Difference>,
    pub not_compared: Vec<&'static str>,
    /// Set when no list could be made at all.
    pub unmatched: Option<&'static str>,
}

/// The model's `level` against `plan`, else against `read` laid at `shift`.
pub fn compare(c: &Core, level: i64, plan: &J, read: Option<PictureRead>, shift: P, tol: Option<f64>) -> Result<Report, String> {
    let tol = tol.filter(|t| *t > 0.0 && t.is_finite()).unwrap_or(TOLERANCE);
    let built = model_facts(c, level)?;
    let drawn = match read {
        _ if plan.is_object() => facts_of_reading(plan, &flat(&built.walls), tol)?,
        Some(r) => facts_of_picture(r, shift),
        None => {
            let not_compared = vec!["everything: the picture does not read as a plan, pass your own reading as plan"];
            return Ok(Report { differences: vec![], not_compared, unmatched: None });
        }
    };
    if let Some(why) = unmatched(&drawn.walls, &built.walls, tol) {
        return Ok(Report { differences: vec![], not_compared: vec![], unmatched: Some(why) });
    }
    let mut out = vec![];
    walls_differ(&drawn.walls, &built.walls, tol, &mut out);
    let mut not_compared = vec![];
    if gaps_differ(c, &drawn.gaps, &built.gaps, tol, &mut out)? {
        not_compared.push("the side a door opens to between rooms of one name");
    }
    if drawn.gaps.iter().all(|g| g.hand.is_none()) && built.gaps.iter().any(|g| g.door) {
        not_compared.push("door swings");
    }
    match (&drawn.rooms, &built.rooms) {
        (Some(d), Some(b)) => rooms_differ(d, b, &mut out),
        _ => not_compared.push("rooms"),
    }
    let point = |a: &P, b: &P| dist(*a, *b);
    for (what, d, b) in [("furniture", &drawn.furniture, &built.furniture), ("stair", &drawn.stairs, &built.stairs)] {
        match (d, b) {
            (Some(d), Some(b)) => places_differ(what, d, b, point, |p| *p, &mut out),
            _ => not_compared.push(what),
        }
    }
    let ends = |a: &(P, P), b: &(P, P)| (dist(a.0, b.0) + dist(a.1, b.1)).min(dist(a.0, b.1) + dist(a.1, b.0)) / 2.0;
    match (&drawn.railings, &built.railings) {
        (Some(d), Some(b)) => places_differ("railing", d, b, ends, |r| r.0, &mut out),
        _ => not_compared.push("railing"),
    }
    let floors = floors(c, level)?;
    for t in &drawn.terraces {
        if !floors.iter().any(|f| inside(*t, f)) {
            out.push(diff("terrace drawn, not in the model", *t));
        }
    }
    Ok(Report { differences: out, not_compared, unmatched: None })
}

impl Report {
    /// Numbered as the marks on the picture.
    pub fn rows(&self) -> Vec<J> {
        let r2 = |x: f64| (x * 100.0).round() / 100.0;
        let row = |(i, d): (usize, &Difference)| {
            let mut o = json!({"n": i + 1, "what": d.what});
            if d.at.0.is_finite() {
                o["at"] = json!([r2(d.at.0), r2(d.at.1)]);
            }
            o
        };
        self.differences.iter().enumerate().take(MOST).map(row).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: P, b: P) -> Line {
        Line { a, b }
    }

    #[test]
    fn the_shift_is_found_past_a_wall_that_is_not_there() {
        let model = [line((0.0, 0.0), (6.0, 0.0)), line((6.0, 0.0), (6.0, 4.0)), line((6.0, 4.0), (0.0, 4.0))];
        let mut drawn: Vec<Line> = model.iter().map(|w| line(add(w.a, (2.0, 1.0)), add(w.b, (2.0, 1.0)))).collect();
        drawn.push(line((20.0, 20.0), (21.0, 20.0)));
        let s = shift_between(&drawn, &model, 0.15).expect("three walls meet");
        assert!(dist(s, (-2.0, -1.0)) < 1e-9, "{s:?}");
    }

    #[test]
    fn a_thousand_walls_listed_in_any_order_are_still_laid_on_each_other() {
        let at = |i: usize| i as f64 * 2.0 + ((i * i) % 7) as f64 * 0.13;
        let model: Vec<Line> = (0..1000).map(|i| line((at(i), 0.0), (at(i), 3.0 + (i % 11) as f64 * 0.37))).collect();
        let drawn: Vec<Line> = model.iter().rev().map(|w| line(add(w.a, (-5.0, 2.0)), add(w.b, (-5.0, 2.0)))).collect();
        let s = shift_between(&drawn, &model, 0.15).expect("every wall meets");
        assert!(dist(s, (5.0, -2.0)) < 1e-6, "{s:?}");
    }

    #[test]
    fn a_split_wall_is_the_same_wall_and_a_half_drawn_one_is_not() {
        let whole = [line((0.0, 0.0), (6.0, 0.0))];
        let halves = [line((0.0, 0.0), (3.0, 0.0)), line((3.0, 0.0), (6.0, 0.0))];
        let each = |l: &[Line]| l.iter().map(|w| vec![*w]).collect::<Vec<_>>();
        let mut out = vec![];
        walls_differ(&each(&whole), &each(&halves), 0.15, &mut out);
        assert!(out.is_empty());
        walls_differ(&each(&whole), &each(&halves[..1]), 0.15, &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].what.starts_with("wall drawn, not in the model"), "{}", out[0].what);
    }
}
