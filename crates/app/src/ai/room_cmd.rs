// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_room`: a room as it is built. Its outline becomes walls, where a wall of the level
//! already stands on an edge that wall is used; doors and windows take a free stretch of one
//! wall, clear of corners, wall joints and other openings.

use super::modify_cmds::{add_op, bad, finite, level_arg, name_arg, number, pair, storey_height};
use super::modify_plan::{ToolAct, P2};
use super::plan::PlanOp;
pub use super::room_fixed::{
    opening_type, opening_types_json, Preset, DOOR_PRESETS, SIDES, WINDOW_PRESETS,
};
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_model::true_north::{plan_dir, side_dir};
use ddc_model::{Model, OpeningSpec, RoomSpec};
use serde_json::Value as J;

/// Wall left between an opening and a corner of the room, metres.
pub const CORNER_CLEARANCE: f64 = 0.25;
/// Name of the floor type added to a project that has none.
pub const FLOOR_TYPE: &str = "Floor 200";
pub const POINTS_MOST: usize = 64;
pub const OPENINGS_MOST: usize = 32;
const EPS: f64 = 1e-6;
/// Shorter stretches of wall are not built, metres.
const STUB: f64 = 0.01;
/// How far a wall may stand off an edge and still be that edge's wall, metres.
const ON_LINE: f64 = 1e-3;
const LEAST_AREA: f64 = 0.5;

/// A door or window to place on edge `edge` (from outline point `edge` to the next one).
#[derive(Clone, Debug, PartialEq)]
pub struct OpeningReq {
    pub kind: &'static str,
    pub edge: usize,
    /// Metres from the edge's start to the centre; `None` takes the place nearest the middle.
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
    /// Empty: named after its use and number.
    pub name: String,
    /// Room use word, or empty.
    pub kind: String,
    pub openings: Vec<OpeningReq>,
}

/// The wall of an opening: one this call builds (by its place in `RoomBuild::walls`) or an id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Host {
    New(usize),
    Existing(i64),
}

/// The room with every choice made, so Apply repeats what the preview showed.
#[derive(Clone, Debug)]
pub struct RoomBuild {
    pub level: i64,
    pub height: f64,
    pub wall_type: i64,
    /// `None`: `FLOOR_TYPE` has to be made first.
    pub slab_type: Option<i64>,
    pub walls: Vec<(P2, P2)>,
    pub reused: Vec<i64>,
    pub outline: Vec<P2>,
    pub room: RoomSpec,
    pub kind: String,
    pub openings: Vec<(Host, OpeningSpec)>,
}

/// A line between two points, measured from its start.
#[derive(Clone, Copy)]
struct Line {
    a: P2,
    b: P2,
    len: f64,
    /// Unit direction.
    dir: P2,
}

impl Line {
    fn new(a: P2, b: P2) -> Line {
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let d = len.max(1e-12);
        Line {
            a,
            b,
            len,
            dir: ((b.0 - a.0) / d, (b.1 - a.1) / d),
        }
    }

    fn at(&self, t: f64) -> P2 {
        (self.a.0 + self.dir.0 * t, self.a.1 + self.dir.1 * t)
    }

    /// Distance along the line and distance to its left.
    fn local(&self, q: P2) -> (f64, f64) {
        let (x, y) = (q.0 - self.a.0, q.1 - self.a.1);
        (
            x * self.dir.0 + y * self.dir.1,
            y * self.dir.0 - x * self.dir.1,
        )
    }

    fn touches(&self, q: P2) -> bool {
        let (t, left) = self.local(q);
        left.abs() < STUB && t > -STUB && t < self.len + STUB
    }

    fn crosses(&self, o: &Line) -> bool {
        let parted = |l: &Line, m: &Line| l.local(m.a).1 * l.local(m.b).1 < 0.0;
        parted(self, o) && parted(o, self)
    }
}

fn lines(p: &[P2]) -> Vec<Line> {
    p.iter()
        .zip(p.iter().cycle().skip(1))
        .map(|(a, b)| Line::new(*a, *b))
        .collect()
}

/// Area, above 0 when the points run anticlockwise.
fn area(p: &[P2]) -> f64 {
    lines(p)
        .iter()
        .map(|l| (l.a.0 * l.b.1 - l.b.0 * l.a.1) / 2.0)
        .sum()
}

/// Whether walls can stand on this outline: no tiny edge, no crossing, no touching itself.
pub fn check_polygon(p: &[P2]) -> Result<(), String> {
    if p.len() < 3 || p.len() > POINTS_MOST {
        return Err(format!(
            "needs 3..={POINTS_MOST} points [x, y] in metres, has {}",
            p.len()
        ));
    }
    let edges = lines(p);
    if let Some(i) = edges.iter().position(|l| l.len < STUB) {
        return Err(format!(
            "edge {i} is shorter than 1 cm: drop one of its points"
        ));
    }
    for (i, l) in edges.iter().enumerate() {
        if let Some(j) = edges.iter().position(|o| l.crosses(o)) {
            return Err(format!(
                "edges {i} and {j} cross: list the corners in order around the room"
            ));
        }
        let ends = [i, (i + 1) % p.len()];
        if let Some(j) = (0..p.len()).find(|j| !ends.contains(j) && l.touches(p[*j])) {
            return Err(format!(
                "point {j} lies on edge {i}: the outline must not touch itself"
            ));
        }
    }
    if area(p).abs() < LEAST_AREA {
        return Err(format!(
            "the outline holds less than {LEAST_AREA} square metres"
        ));
    }
    Ok(())
}

/// The edge that faces a side of the world by the site's true north (`north_deg` from plan +y,
/// counter-clockwise); of equal ones the longest, then the first.
pub fn edge_of_side(p: &[P2], side: &str, north_deg: f64) -> Option<usize> {
    let to: P2 = plan_dir(north_deg, side_dir(side)?);
    let turn = area(p).signum();
    let facing = |l: &Line| turn * (l.dir.1 * to.0 - l.dir.0 * to.1);
    let edges = lines(p);
    let most = edges.iter().map(facing).fold(f64::MIN, f64::max);
    let mut pick: Option<usize> = None;
    for (i, l) in edges
        .iter()
        .enumerate()
        .filter(|(_, l)| facing(l) > most - EPS)
    {
        if pick.is_none_or(|k| l.len > edges[k].len + EPS) {
            pick = Some(i);
        }
    }
    pick.filter(|_| most > 0.5)
}

/// A point inside the outline: the centre of its largest corner triangle free of other points.
pub fn inner_point(p: &[P2]) -> P2 {
    let (n, turn) = (p.len(), area(p).signum());
    let mut best = (0.0, p[0]);
    for i in 0..n {
        let tri = [p[(i + n - 1) % n], p[i], p[(i + 1) % n]];
        let size = area(&tri) * turn;
        let sides = lines(&tri);
        let inside = |q: P2| sides.iter().all(|l| l.local(q).1 * turn > -EPS);
        let free = (0..n)
            .filter(|j| (j + n - i + 1) % n > 2)
            .all(|j| !inside(p[j]));
        if free && size > best.0 {
            let [a, b, c] = tri;
            best = (size, ((a.0 + b.0 + c.0) / 3.0, (a.1 + b.1 + c.1) / 3.0));
        }
    }
    best.1
}

/// A straight wall of the level.
struct Standing {
    id: i64,
    line: Line,
    height: f64,
}

fn standing(m: &Model, level: i64) -> Result<Vec<Standing>, String> {
    let q = "SELECT id, ax, ay, bx, by, height FROM wall WHERE level=?1 AND COALESCE(bulge, 0)=0 ORDER BY id";
    let read = || -> rusqlite::Result<Vec<Standing>> {
        let mut st = m.sql().prepare(q)?;
        let rows = st.query_map([level], |r| {
            let line = Line::new((r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?));
            Ok(Standing {
                id: r.get(0)?,
                line,
                height: r.get(5)?,
            })
        })?;
        rows.collect()
    };
    read().map_err(|e| e.to_string())
}

/// A taken part of a wall face: along the edge, then up the wall.
struct Taken {
    edge: usize,
    along: (f64, f64),
    up: (f64, f64),
}

/// Openings already in wall `w`, measured along the edge `l` numbered `edge`.
fn taken_in(m: &Model, w: &Standing, l: &Line, edge: usize) -> Result<Vec<Taken>, String> {
    let read = || -> rusqlite::Result<Vec<Taken>> {
        let mut st = m
            .sql()
            .prepare("SELECT along, width, sill, height FROM opening WHERE wall=?1")?;
        let rows = st.query_map([w.id], |r| {
            let (along, width): (f64, f64) = (r.get(0)?, r.get(1)?);
            let (sill, height): (f64, f64) = (r.get(2)?, r.get(3)?);
            let (s, e) = (
                l.local(w.line.at(along)).0,
                l.local(w.line.at(along + width)).0,
            );
            Ok(Taken {
                edge,
                along: (s.min(e), s.max(e)),
                up: (sill, sill + height),
            })
        })?;
        rows.collect()
    };
    read().map_err(|e| e.to_string())
}

/// A part of an edge held by one wall, metres from the edge's start.
#[derive(Clone, Copy)]
struct Stretch {
    from: f64,
    to: f64,
    host: Host,
}

/// Splits an edge between the walls that stand on it and new ones for the rest.
fn stretches(l: &Line, all: &[Standing], walls: &mut Vec<(P2, P2)>) -> Vec<Stretch> {
    let mut on: Vec<Stretch> = vec![];
    for w in all {
        let ((s, off_s), (e, off_e)) = (l.local(w.line.a), l.local(w.line.b));
        let (from, to) = (s.min(e).max(0.0), s.max(e).min(l.len));
        if off_s.abs() < ON_LINE && off_e.abs() < ON_LINE && to - from > STUB {
            on.push(Stretch {
                from,
                to,
                host: Host::Existing(w.id),
            });
        }
    }
    on.sort_by(|x, y| x.from.total_cmp(&y.from));
    let (mut out, mut done) = (vec![], 0.0);
    let mut build = |from: f64, to: f64, end: P2, out: &mut Vec<Stretch>| {
        if to - from > STUB {
            walls.push((l.at(from), end));
            out.push(Stretch {
                from,
                to,
                host: Host::New(walls.len() - 1),
            });
        }
    };
    for s in on {
        if s.to <= done + STUB {
            continue;
        }
        build(done, s.from, l.at(s.from), &mut out);
        out.push(Stretch {
            from: s.from.max(done),
            ..s
        });
        done = s.to;
    }
    build(done, l.len, l.b, &mut out);
    out
}

/// The centre a `width` opening gets on an edge of `len`, as near the wanted one as corners let.
pub fn clamp_centre(len: f64, width: f64, offset: Option<f64>) -> Result<f64, String> {
    let room = len - 2.0 * CORNER_CLEARANCE - width;
    if room < -EPS {
        let least = width + 2.0 * CORNER_CLEARANCE;
        return Err(format!(
            "the edge is {len:.2} m long and a {width:.2} m opening needs {least:.2} m"
        ));
    }
    let first = CORNER_CLEARANCE + width / 2.0;
    Ok(offset
        .unwrap_or(len / 2.0)
        .clamp(first, first + room.max(0.0)))
}

/// Centres an opening may have: first, last, and the stretch that holds it.
type Place = (f64, f64, Stretch);

fn places(len: f64, o: &OpeningReq, parts: &[Stretch], taken: &[Taken]) -> Vec<Place> {
    let half = o.width / 2.0;
    let shares =
        |t: &&Taken| t.edge == o.edge && t.up.0 < o.sill + o.height - EPS && o.sill < t.up.1 - EPS;
    let mut busy: Vec<(f64, f64)> = taken.iter().filter(shares).map(|t| t.along).collect();
    busy.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut out = vec![];
    for s in parts {
        let last = s.to.min(len - CORNER_CLEARANCE) - half;
        let mut first = s.from.max(CORNER_CLEARANCE) + half;
        for (b0, b1) in &busy {
            out.push((first, (b0 - half).min(last), *s));
            first = first.max(b1 + half);
        }
        out.push((first, last, *s));
    }
    out.retain(|r| r.1 >= r.0 - EPS);
    out
}

/// Where an opening goes: its centre and the stretch that holds it.
fn place(
    len: f64,
    o: &OpeningReq,
    parts: &[Stretch],
    taken: &[Taken],
) -> Result<(f64, Stretch), String> {
    let wanted = clamp_centre(len, o.width, o.offset)?;
    let free = places(len, o, parts, taken);
    let near = |r: &Place| wanted.clamp(r.0, r.1.max(r.0));
    let gap = |r: &Place| (near(r) - wanted).abs();
    let Some(best) = free.iter().min_by(|x, y| gap(x).total_cmp(&gap(y))) else {
        return Err(format!(
            "no free {:.2} m on one wall: use another edge or a smaller width",
            o.width
        ));
    };
    // a place asked for by number is not moved off a joint or an opening in silence
    if o.offset.is_some() && gap(best) > ON_LINE {
        let list: Vec<String> = free
            .iter()
            .map(|r| format!("{:.2}..{:.2}", r.0, r.1))
            .collect();
        return Err(format!(
            "offset {wanted:.2} is at a wall joint or another opening; free: {}",
            list.join(", ")
        ));
    }
    Ok((near(best), best.2))
}

/// Makes every choice of the room against the model as it stands.
pub fn resolve(
    m: &Model,
    a: &RoomArgs,
    wall_type: i64,
    slab_type: Option<i64>,
    base_name: &str,
) -> Result<RoomBuild, String> {
    check_polygon(&a.polygon)?;
    let all = standing(m, a.level)?;
    let edges = lines(&a.polygon);
    let mut walls = vec![];
    let parts: Vec<Vec<Stretch>> = edges
        .iter()
        .map(|l| stretches(l, &all, &mut walls))
        .collect();
    let wall_of = |id: i64| all.iter().find(|w| w.id == id);
    let (mut reused, mut taken): (Vec<i64>, Vec<Taken>) = (vec![], vec![]);
    for (i, part) in parts.iter().enumerate() {
        for s in part {
            let Host::Existing(id) = s.host else { continue };
            if !reused.contains(&id) {
                reused.push(id);
            }
            if let Some(w) = wall_of(id) {
                taken.extend(taken_in(m, w, &edges[i], i)?);
            }
        }
    }
    let mut openings = vec![];
    for (k, o) in a.openings.iter().enumerate() {
        let say = |why: String| format!("{} {} on edge {}: {why}", o.kind, k + 1, o.edge);
        let l = &edges[o.edge];
        let (c, s) = place(l.len, o, &parts[o.edge], &taken).map_err(say)?;
        let (t0, t1) = (c - o.width / 2.0, c + o.width / 2.0);
        let (along, high) = match s.host {
            Host::New(_) => (t0 - s.from, a.height),
            Host::Existing(id) => {
                let w = wall_of(id).ok_or_else(|| say(format!("wall:{id} is gone")))?;
                let (x, y) = (w.line.local(l.at(t0)).0, w.line.local(l.at(t1)).0);
                (x.min(y), w.height)
            }
        };
        let top = o.sill + o.height;
        if top > high + EPS {
            return Err(say(format!(
                "its top is at {top:.2} m, the wall is {high:.2} m high"
            )));
        }
        taken.push(Taken {
            edge: o.edge,
            along: (t0, t1),
            up: (o.sill, top),
        });
        let spec = OpeningSpec {
            along,
            width: o.width,
            sill: o.sill,
            height: o.height,
            kind: o.kind.into(),
        };
        openings.push((s.host, spec));
    }
    let number = crate::tools::room::next_number(m, a.level).map_err(|e| e.to_string())?;
    let name = match a.name.as_str() {
        "" => format!("{base_name} {number}"),
        own => own.to_string(),
    };
    let room = RoomSpec {
        level: a.level,
        name,
        number,
        point: inner_point(&a.polygon),
        height: a.height,
    };
    Ok(RoomBuild {
        room,
        openings,
        walls,
        reused,
        wall_type,
        slab_type,
        level: a.level,
        height: a.height,
        outline: a.polygon.clone(),
        kind: a.kind.clone(),
    })
}

/// The outline of the call: corners in order, or two opposite corners of a rectangle.
fn outline(a: &J) -> Result<Vec<P2>, String> {
    let (poly, rect) = (&a["polygon"], &a["rect"]);
    if poly.is_null() == rect.is_null() {
        return Err(bad(
            "polygon",
            "give one of polygon [[x, y], ...] and rect [x0, y0, x1, y1]",
        ));
    }
    if !poly.is_null() {
        let points: Option<Vec<P2>> = poly.as_array().and_then(|l| l.iter().map(pair).collect());
        let points = points.ok_or_else(|| bad("polygon", "needs [[x, y], ...] in metres"))?;
        check_polygon(&points).map_err(|why| bad("polygon", &why))?;
        return Ok(points);
    }
    let v: Option<Vec<f64>> = rect.as_array().and_then(|l| l.iter().map(finite).collect());
    match v.unwrap_or_default()[..] {
        [x0, y0, x1, y1] if (x1 - x0).abs() > STUB && (y1 - y0).abs() > STUB => {
            let (w, e, s, n) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
            Ok(vec![(w, s), (e, s), (e, n), (w, n)])
        }
        _ => Err(bad(
            "rect",
            "needs [x0, y0, x1, y1] in metres, opposite corners",
        )),
    }
}

/// One entry of `doors` or `windows`.
fn opening(
    o: &J,
    at: &str,
    kind: &'static str,
    presets: &[Preset],
    poly: &[P2],
    north: f64,
) -> Result<OpeningReq, String> {
    let no = |field: &str, why: String| Err(bad(&format!("{at}.{field}"), &why));
    let (side, index, word) = (&o["wall_side"], &o["wall_index"], &o["preset"]);
    if side.is_null() == index.is_null() {
        return no(
            "wall_side",
            format!(
                "give one of wall_side ({}) and wall_index",
                SIDES.join(", ")
            ),
        );
    }
    let edge = if index.is_null() {
        side.as_str().and_then(|s| edge_of_side(poly, s, north))
    } else {
        index
            .as_u64()
            .map(|k| k as usize)
            .filter(|k| *k < poly.len())
    };
    let Some(edge) = edge else {
        return if index.is_null() {
            no(
                "wall_side",
                format!("needs one of {} that an edge faces", SIDES.join(", ")),
            )
        } else {
            no("wall_index", format!("needs 0..={}", poly.len() - 1))
        };
    };
    let pick = if word.is_null() {
        presets.first()
    } else {
        presets.iter().find(|p| word.as_str() == Some(p.0))
    };
    let Some(&(_, usual, height, sill)) = pick else {
        let names: Vec<&str> = presets.iter().map(|p| p.0).collect();
        return no("preset", format!("needs one of {}", names.join(", ")));
    };
    let metres = |field: &str| -> Result<Option<f64>, String> {
        if o[field].is_null() {
            return Ok(None);
        }
        let x = number(o, field, "metres");
        x.map(Some)
            .map_err(|_| bad(&format!("{at}.{field}"), "needs a number in metres"))
    };
    let width = metres("width")?.unwrap_or(usual);
    if !(0.3..=6.0).contains(&width) {
        return no("width", "needs 0.3..=6 metres".to_string());
    }
    Ok(OpeningReq {
        kind,
        edge,
        offset: metres("offset")?,
        width,
        height,
        sill,
    })
}

/// Reads the call; nothing is written.
pub fn room_args(c: &Core, a: &J) -> Result<RoomArgs, String> {
    let level = level_arg(c, a, "level")?;
    let height = if a["height"].is_null() {
        storey_height(c, level)?
    } else {
        number(a, "height", "metres")?
    };
    if height <= 0.0 || height > 30.0 {
        return Err(bad("height", "needs a height above 0 and up to 30 metres"));
    }
    let polygon = outline(a)?;
    let north = c.ed.model.true_north_deg();
    let mut openings = vec![];
    for (key, kind, presets) in [
        ("doors", "door", DOOR_PRESETS),
        ("windows", "window", WINDOW_PRESETS),
    ] {
        if a[key].is_null() {
            continue;
        }
        let list = a[key].as_array().ok_or_else(|| bad(key, "needs a list"))?;
        for (i, o) in list.iter().enumerate() {
            openings.push(opening(
                o,
                &format!("{key}[{i}]"),
                kind,
                presets,
                &polygon,
                north,
            )?);
        }
    }
    if openings.len() > OPENINGS_MOST {
        return Err(bad(
            "doors",
            &format!("at most {OPENINGS_MOST} doors and windows in one room"),
        ));
    }
    let name = name_arg(a, "name")?.unwrap_or_default();
    let kind = super::gen_import::kind_arg(a, "use")?;
    Ok(RoomArgs {
        level,
        height,
        polygon,
        name,
        kind,
        openings,
    })
}

pub fn create_room(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let room = room_args(c, a)?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::CreateRoom(room)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn door(offset: Option<f64>) -> OpeningReq {
        OpeningReq {
            kind: "door",
            edge: 0,
            offset,
            width: 0.9,
            height: 2.1,
            sill: 0.0,
        }
    }

    #[test]
    fn openings_keep_off_joints_and_each_other() {
        let parts = [
            Stretch {
                from: 0.0,
                to: 3.1,
                host: Host::New(0),
            },
            Stretch {
                from: 3.1,
                to: 6.0,
                host: Host::Existing(7),
            },
        ];
        // the middle is the joint: a centred door moves beside it, an asked place is refused
        let (c, s) = place(6.0, &door(None), &parts, &[]).unwrap();
        assert!((c - 2.65).abs() < 1e-9 && s.host == Host::New(0), "{c}");
        let e = place(6.0, &door(Some(3.0)), &parts, &[]).err().unwrap();
        assert!(e.contains("0.70..2.65"), "{e}");
        let beside = Taken {
            edge: 0,
            along: (2.2, 3.1),
            up: (0.0, 2.1),
        };
        let (c, s) = place(6.0, &door(None), &parts, &[beside]).unwrap();
        assert!(
            (c - 3.55).abs() < 1e-9 && s.host == Host::Existing(7),
            "{c}"
        );
        // a window high above a door shares its place
        let above = Taken {
            edge: 0,
            along: (1.0, 2.0),
            up: (2.4, 3.0),
        };
        assert!(place(6.0, &door(Some(1.5)), &parts, &[above]).is_ok());
    }

    #[test]
    fn an_outline_that_touches_itself_is_refused() {
        let pinched = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (2.0, 0.0), (0.0, 4.0)];
        assert!(check_polygon(&pinched).unwrap_err().contains("touch"));
        let spike = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (4.0, 1.0), (0.0, 3.0)];
        assert!(check_polygon(&spike).is_err());
        assert_eq!(
            check_polygon(&[(0.0, 0.0), (0.0, 3.0), (4.0, 3.0), (4.0, 0.0)]),
            Ok(())
        );
    }
}
