// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_room`: one plan item that builds a whole room with the editor's own model calls:
//! the boundary walls as one chained Wall-tool gesture (an edge an existing wall of the level
//! already covers keeps that wall), the floor slab, the room and its doors and windows from
//! size presets. Openings are centred on their edge unless an offset is given, then clamped so
//! they keep `CORNER_CLEARANCE` from both corners. Apply makes it all one undo step.
//! The idea of a single room operation with preset openings follows pascalorg/editor (MIT);
//! no code of it is ported.

use super::modify_cmds::{add_op, bad, finite, level_arg, name_arg, number, pair, storey_height};
use super::modify_plan::{ToolAct, P2};
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_model::{Model, OpeningSpec, RoomSpec};
use serde_json::Value as J;

/// Free wall between an opening and the corner of its edge, metres.
pub const CORNER_CLEARANCE: f64 = 0.25;
/// Slab type made for the floor when the model has none.
pub const FLOOR_TYPE: &str = "Floor 200";
/// Most outline points one call takes.
pub const POINTS_MOST: usize = 64;
/// Most doors plus windows one call takes.
pub const OPENINGS_MOST: usize = 32;
const EPS: f64 = 1e-6;
/// A wall this close to an edge's line lies on it, metres.
const ON_LINE: f64 = 1e-3;

/// Preset: name, width, height, sill (metres).
pub type Preset = (&'static str, f64, f64, f64);

pub const DOOR_PRESETS: &[Preset] = &[
    ("single", 0.9, 2.1, 0.0),
    ("narrow", 0.8, 2.1, 0.0),
    ("entry", 1.0, 2.2, 0.0),
    ("double", 1.6, 2.1, 0.0),
    ("sliding", 1.8, 2.1, 0.0),
];

pub const WINDOW_PRESETS: &[Preset] = &[
    ("standard", 1.2, 1.4, 0.9),
    ("wide", 1.8, 1.4, 0.9),
    ("tall", 0.9, 2.1, 0.3),
    ("small", 0.6, 0.6, 1.5),
    ("ribbon", 2.4, 0.6, 1.5),
];

pub const SIDES: &[&str] = &["north", "south", "east", "west"];

/// One asked door or window, its edge resolved: the edge from point `edge` to the next.
#[derive(Clone, Debug, PartialEq)]
pub struct OpeningReq {
    pub kind: &'static str,
    pub edge: usize,
    /// Centre distance from the edge's first point; `None`: centred.
    pub offset: Option<f64>,
    pub width: f64,
    pub height: f64,
    pub sill: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoomArgs {
    pub level: i64,
    pub height: f64,
    pub polygon: Vec<P2>,
    /// Empty: the room word and the next free number.
    pub name: String,
    /// RoomKind word; empty for none.
    pub kind: String,
    pub openings: Vec<OpeningReq>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Host {
    /// Index into `RoomBuild::walls`.
    New(usize),
    Existing(i64),
}

/// Everything fixed on the copy, so Apply replays the preview exactly.
#[derive(Clone, Debug)]
pub struct RoomBuild {
    pub level: i64,
    pub height: f64,
    pub wall_type: i64,
    /// `None`: the model has no slab type yet; `FLOOR_TYPE` is made for the floor.
    pub slab_type: Option<i64>,
    pub walls: Vec<(P2, P2)>,
    pub reused: Vec<i64>,
    pub outline: Vec<P2>,
    pub room: RoomSpec,
    pub kind: String,
    pub openings: Vec<(Host, OpeningSpec)>,
}

fn preset_of(list: &[Preset], name: &str) -> Option<Preset> {
    list.iter().copied().find(|p| p.0 == name)
}

fn signed_area(p: &[P2]) -> f64 {
    let n = p.len();
    (0..n).map(|i| p[i].0 * p[(i + 1) % n].1 - p[(i + 1) % n].0 * p[i].1).sum::<f64>() / 2.0
}

fn sub(a: P2, b: P2) -> P2 {
    (a.0 - b.0, a.1 - b.1)
}

fn cross(a: P2, b: P2) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn dist(a: P2, b: P2) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn segments_cross(a: P2, b: P2, c: P2, d: P2) -> bool {
    let d1 = cross(sub(b, a), sub(c, a));
    let d2 = cross(sub(b, a), sub(d, a));
    let d3 = cross(sub(d, c), sub(a, c));
    let d4 = cross(sub(d, c), sub(b, c));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// A closed simple outline of 3..=POINTS_MOST points with no zero edge and some area.
pub fn check_polygon(p: &[P2]) -> Result<(), String> {
    let n = p.len();
    if !(3..=POINTS_MOST).contains(&n) {
        return Err(format!("needs 3..={POINTS_MOST} [x, y] points in metres"));
    }
    for i in 0..n {
        if dist(p[i], p[(i + 1) % n]) < 0.01 {
            return Err(format!("edge {i} is shorter than 1 cm"));
        }
    }
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if segments_cross(p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]) {
                return Err(format!("edges {i} and {j} cross: the outline must not cross itself"));
            }
        }
    }
    if signed_area(p).abs() < 0.5 {
        return Err("the outline encloses less than 0.5 m²".into());
    }
    Ok(())
}

/// The edge whose outward normal points most towards `side`; the longest of equals, then the
/// first.
pub fn edge_of_side(p: &[P2], side: &str) -> Option<usize> {
    let dir = match side {
        "north" => (0.0, 1.0),
        "south" => (0.0, -1.0),
        "east" => (1.0, 0.0),
        "west" => (-1.0, 0.0),
        _ => return None,
    };
    let s = signed_area(p).signum();
    let n = p.len();
    let mut best: Option<(usize, f64, f64)> = None;
    for i in 0..n {
        let d = sub(p[(i + 1) % n], p[i]);
        let len = d.0.hypot(d.1);
        let out = (s * d.1 / len, -s * d.0 / len);
        let score = out.0 * dir.0 + out.1 * dir.1;
        let better = match best {
            None => true,
            Some((_, bs, bl)) => score > bs + 1e-6 || ((score - bs).abs() <= 1e-6 && len > bl + 1e-6),
        };
        if better {
            best = Some((i, score, len));
        }
    }
    best.filter(|b| b.1 > 0.5).map(|b| b.0)
}

/// A point inside the outline: the middle of the widest inside span on the horizontal lines
/// half way between neighbouring vertex heights.
pub fn inner_point(p: &[P2]) -> P2 {
    let mut ys: Vec<f64> = p.iter().map(|q| q.1).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < EPS);
    let n = p.len();
    let mut best = (f64::NEG_INFINITY, p[0]);
    for w in ys.windows(2) {
        let y = (w[0] + w[1]) / 2.0;
        let mut xs: Vec<f64> = (0..n)
            .filter_map(|i| {
                let (a, b) = (p[i], p[(i + 1) % n]);
                ((a.1 > y) != (b.1 > y)).then(|| a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0))
            })
            .collect();
        xs.sort_by(f64::total_cmp);
        for s in xs.chunks(2).filter(|c| c.len() == 2) {
            if s[1] - s[0] > best.0 {
                best = (s[1] - s[0], ((s[0] + s[1]) / 2.0, y));
            }
        }
    }
    best.1
}

/// The straight walls of a level: (id, a, b).
fn level_walls(m: &Model, level: i64) -> Result<Vec<(i64, P2, P2)>, String> {
    let mut st = m
        .sql()
        .prepare("SELECT id, ax, ay, bx, by FROM wall WHERE level=?1 AND COALESCE(bulge, 0)=0 ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([level], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?))))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// One piece of an edge, `t0..t1` metres from its first point, and the wall it is.
#[derive(Clone, Copy, Debug)]
struct Piece {
    t0: f64,
    t1: f64,
    host: Host,
}

/// The edge `a..b` cut into pieces: spans of existing walls lying on it, new walls between.
fn pieces(a: P2, b: P2, existing: &[(i64, P2, P2)], walls: &mut Vec<(P2, P2)>, reused: &mut Vec<i64>) -> Vec<Piece> {
    let len = dist(a, b);
    let u = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    let t_of = |q: P2| (q.0 - a.0) * u.0 + (q.1 - a.1) * u.1;
    let off = |q: P2| cross(u, sub(q, a)).abs();
    let mut covered: Vec<Piece> = existing
        .iter()
        .filter(|w| off(w.1) < ON_LINE && off(w.2) < ON_LINE)
        .filter_map(|w| {
            let (s, e) = (t_of(w.1), t_of(w.2));
            let (lo, hi) = (s.min(e).max(0.0), s.max(e).min(len));
            (hi - lo > 0.01).then_some(Piece { t0: lo, t1: hi, host: Host::Existing(w.0) })
        })
        .collect();
    covered.sort_by(|x, y| x.t0.total_cmp(&y.t0));
    let at = |t: f64| (a.0 + u.0 * t, a.1 + u.1 * t);
    let mut out = vec![];
    let mut t = 0.0;
    for c in covered {
        if c.t1 <= t + 0.01 {
            continue;
        }
        if c.t0 > t + 0.01 {
            walls.push((at(t), at(c.t0)));
            out.push(Piece { t0: t, t1: c.t0, host: Host::New(walls.len() - 1) });
        }
        if let Host::Existing(id) = c.host {
            if !reused.contains(&id) {
                reused.push(id);
            }
        }
        out.push(Piece { t0: t.max(c.t0), ..c });
        t = c.t1;
    }
    if len - t > 0.01 {
        walls.push((at(t), b));
        out.push(Piece { t0: t, t1: len, host: Host::New(walls.len() - 1) });
    }
    out
}

/// Centre of an opening of `width` on an edge of `len`: the offset or the middle, clamped to
/// keep `CORNER_CLEARANCE` from both corners.
pub fn clamp_centre(len: f64, width: f64, offset: Option<f64>) -> Result<f64, String> {
    let lo = CORNER_CLEARANCE + width / 2.0;
    let hi = len - CORNER_CLEARANCE - width / 2.0;
    if hi < lo - EPS {
        return Err(format!(
            "a {width:.2} m opening needs an edge of {:.2} m or more, this one is {len:.2} m",
            width + 2.0 * CORNER_CLEARANCE
        ));
    }
    Ok(offset.unwrap_or(len / 2.0).clamp(lo, hi.max(lo)))
}

/// Resolves the room on the model as it stands: which walls are new, which are reused, where
/// every opening goes.
pub fn resolve(m: &Model, a: &RoomArgs, wall_type: i64, slab_type: Option<i64>, base_name: &str) -> Result<RoomBuild, String> {
    check_polygon(&a.polygon)?;
    let existing = level_walls(m, a.level)?;
    let p = &a.polygon;
    let n = p.len();
    let (mut walls, mut reused) = (vec![], vec![]);
    let edges: Vec<Vec<Piece>> =
        (0..n).map(|i| pieces(p[i], p[(i + 1) % n], &existing, &mut walls, &mut reused)).collect();
    let mut openings = vec![];
    for (k, o) in a.openings.iter().enumerate() {
        let (s, e) = (p[o.edge], p[(o.edge + 1) % n]);
        let len = dist(s, e);
        let what = format!("{} {} on edge {}", o.kind, k + 1, o.edge);
        let c = clamp_centre(len, o.width, o.offset).map_err(|w| format!("{what}: {w}"))?;
        if o.sill + o.height > a.height + EPS {
            return Err(format!("{what}: its top at {:.2} m is above the {:.2} m walls", o.sill + o.height, a.height));
        }
        let (t0, t1) = (c - o.width / 2.0, c + o.width / 2.0);
        let piece = edges[o.edge]
            .iter()
            .find(|pc| pc.t0 <= t0 + EPS && t1 <= pc.t1 + EPS)
            .ok_or_else(|| format!("{what}: it would span the joint of two walls; give an offset"))?;
        let along = match piece.host {
            Host::New(_) => t0 - piece.t0,
            Host::Existing(id) => {
                let w = existing.iter().find(|w| w.0 == id).expect("piece of a level wall");
                let u = sub(e, s);
                let at = |t: f64| (s.0 + u.0 / len * t, s.1 + u.1 / len * t);
                dist(w.1, at(t0)).min(dist(w.1, at(t1)))
            }
        };
        let spec = OpeningSpec { along, width: o.width, sill: o.sill, height: o.height, kind: o.kind.to_string() };
        openings.push((piece.host, spec));
    }
    let number = crate::tools::room::next_number(m, a.level).map_err(|e| e.to_string())?;
    let name = if a.name.is_empty() { format!("{base_name} {number}") } else { a.name.clone() };
    let room = RoomSpec { level: a.level, name, number, point: inner_point(p), height: a.height };
    Ok(RoomBuild {
        level: a.level,
        height: a.height,
        wall_type,
        slab_type,
        walls,
        reused,
        outline: p.clone(),
        room,
        kind: a.kind.clone(),
        openings,
    })
}

fn polygon_arg(a: &J) -> Result<Vec<P2>, String> {
    match (&a["polygon"], &a["rect"]) {
        (J::Null, J::Null) => Err(bad("polygon", "give polygon [[x, y], ...] or rect [x0, y0, x1, y1]")),
        (J::Null, r) => {
            let v: Option<Vec<f64>> = r.as_array().and_then(|r| r.iter().map(finite).collect());
            match v.as_deref() {
                Some([x0, y0, x1, y1]) if (x1 - x0).abs() > 0.01 && (y1 - y0).abs() > 0.01 => {
                    let (xa, xb, ya, yb) = (x0.min(*x1), x0.max(*x1), y0.min(*y1), y0.max(*y1));
                    Ok(vec![(xa, ya), (xb, ya), (xb, yb), (xa, yb)])
                }
                _ => Err(bad("rect", "needs [x0, y0, x1, y1] in metres, opposite corners")),
            }
        }
        (p, J::Null) => {
            let ring: Vec<P2> = p
                .as_array()
                .and_then(|r| r.iter().map(pair).collect())
                .ok_or_else(|| bad("polygon", "needs [[x, y], ...] in metres"))?;
            check_polygon(&ring).map_err(|w| bad("polygon", &w))?;
            Ok(ring)
        }
        _ => Err(bad("polygon", "give polygon or rect, not both")),
    }
}

fn openings_arg(a: &J, key: &str, kind: &'static str, presets: &[Preset], poly: &[P2], out: &mut Vec<OpeningReq>) -> Result<(), String> {
    let list = match &a[key] {
        J::Null => return Ok(()),
        v => v.as_array().ok_or_else(|| bad(key, "needs a list"))?,
    };
    for (i, o) in list.iter().enumerate() {
        let path = |f: &str| format!("{key}[{i}].{f}");
        let edge = match (&o["wall_side"], &o["wall_index"]) {
            (J::Null, J::Null) => return Err(bad(&path("wall_side"), "give wall_side or wall_index")),
            (s, J::Null) => {
                let s = s.as_str().unwrap_or_default();
                edge_of_side(poly, s).ok_or_else(|| bad(&path("wall_side"), &format!("needs one of {}", SIDES.join(", "))))?
            }
            (J::Null, k) => match k.as_u64() {
                Some(k) if (k as usize) < poly.len() => k as usize,
                _ => return Err(bad(&path("wall_index"), &format!("needs 0..={}", poly.len() - 1))),
            },
            _ => return Err(bad(&path("wall_side"), "give wall_side or wall_index, not both")),
        };
        let p = match o["preset"].as_str() {
            None if o["preset"].is_null() => presets[0],
            Some(name) => preset_of(presets, name).ok_or_else(|| {
                let names: Vec<&str> = presets.iter().map(|p| p.0).collect();
                bad(&path("preset"), &format!("needs one of {}", names.join(", ")))
            })?,
            None => return Err(bad(&path("preset"), "needs a preset name")),
        };
        let width = match &o["width"] {
            J::Null => p.1,
            _ => number(o, "width", "metres").map_err(|_| bad(&path("width"), "needs a number in metres"))?,
        };
        if !(0.3..=6.0).contains(&width) {
            return Err(bad(&path("width"), "needs 0.3..=6 metres"));
        }
        let offset = match &o["offset"] {
            J::Null => None,
            _ => Some(number(o, "offset", "metres").map_err(|_| bad(&path("offset"), "needs a number in metres"))?),
        };
        out.push(OpeningReq { kind, edge, offset, width, height: p.2, sill: p.3 });
    }
    Ok(())
}

/// Parses the call into `RoomArgs`; the model is only read.
pub fn room_args(c: &Core, a: &J) -> Result<RoomArgs, String> {
    let level = level_arg(c, a, "level")?;
    let height = match &a["height"] {
        J::Null => storey_height(c, level)?,
        _ => number(a, "height", "metres")?,
    };
    if !(height > 0.0 && height <= 30.0) {
        return Err(bad("height", "needs a height above 0 and up to 30 metres"));
    }
    let polygon = polygon_arg(a)?;
    let mut openings = vec![];
    openings_arg(a, "doors", "door", DOOR_PRESETS, &polygon, &mut openings)?;
    openings_arg(a, "windows", "window", WINDOW_PRESETS, &polygon, &mut openings)?;
    if openings.len() > OPENINGS_MOST {
        return Err(bad("doors", &format!("at most {OPENINGS_MOST} doors and windows together")));
    }
    let name = name_arg(a, "name")?.unwrap_or_default();
    let kind = super::gen_import::kind_arg(a, "use")?;
    Ok(RoomArgs { level, height, polygon, name, kind, openings })
}

pub fn create_room(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let args = room_args(c, a)?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::CreateRoom(args)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_centred_door_keeps_off_the_corners() {
        assert!((clamp_centre(4.0, 0.9, None).unwrap() - 2.0).abs() < 1e-9);
        let c = clamp_centre(4.0, 0.9, Some(0.0)).unwrap();
        assert!((c - (CORNER_CLEARANCE + 0.45)).abs() < 1e-9, "{c}");
        let c = clamp_centre(4.0, 0.9, Some(9.0)).unwrap();
        assert!((c - (4.0 - CORNER_CLEARANCE - 0.45)).abs() < 1e-9, "{c}");
        assert!(clamp_centre(1.0, 0.9, None).is_err());
    }

    #[test]
    fn sides_and_inner_points_follow_either_winding() {
        let l = [(0.0, 0.0), (6.0, 0.0), (6.0, 3.0), (3.0, 3.0), (3.0, 6.0), (0.0, 6.0)];
        let mut cw = l.to_vec();
        cw.reverse();
        assert_eq!(edge_of_side(&l, "south"), Some(0));
        assert_eq!(edge_of_side(&l, "east"), Some(1));
        // two north edges of 3 m: the first wins
        assert_eq!(edge_of_side(&l, "north"), Some(2));
        assert_eq!(edge_of_side(&cw, "south"), Some(4));
        let q = inner_point(&l);
        assert!(q.0 > 0.0 && q.1 > 0.0 && !(q.0 > 3.0 && q.1 > 3.0), "{q:?}");
        assert!(check_polygon(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)]).is_err());
    }
}
