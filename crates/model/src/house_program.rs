// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A whole house from one room program per storey: every storey shares one footprint and a hall
//! strip with the stair, so the stairs stack; rooms are laid out by [`crate::room_program`] beside
//! the hall, every room is reached by a door, outer edges get windows, each storey a floor slab and
//! the top one a roof. Deterministic: the same program and variant always give the same house.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use crate::room_program::{
    layout_program, outline_rooms, shared_wall, Layout, PlacedRoom, PlannedDoor, ProgramRoom, Rect, RoomProgram,
    MIN_SHARED,
};
use crate::Error;

/// Hall strip width: a 1.0 m flight beside a 1.25 m corridor, plus wall allowance.
pub const HALL: f64 = 2.5;
pub const HALL_NAME: &str = "Hall";
pub const HALL_USE: &str = "corridor";
/// Floor a storey's program leaves over, as its own room, so the program's rooms keep their areas.
pub const FREE_NAME: &str = "Open space";
/// Spare floor below this (and below 5 % of the side) widens the rooms instead.
const FREE_MIN: f64 = 4.0;
/// Narrowest side beside a centre hall.
const SIDE_MIN: f64 = 3.0;
pub const STOREY: f64 = 3.0;
pub const MAX_STOREYS: usize = 10;
/// Variants [`plan_house`] knows; a series takes the first n.
pub const VARIANTS: u32 = 6;
/// Clear floor before the stair foot and after its top.
const LANDING: f64 = 1.0;
/// Stair centre line from the hall's outer side: wall allowance plus half the flight.
const FLIGHT_AXIS: f64 = 0.65;
const ENTRY_X: f64 = 1.85;
const EPS: f64 = 1e-6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HouseRoom {
    pub name: String,
    /// Target area, m².
    pub area: f64,
    /// Room use as author_scene takes it (bedroom, living, ...): the house checks go by it.
    #[serde(default, rename = "use")]
    pub kind: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreyProgram {
    #[serde(default)]
    pub name: Option<String>,
    pub rooms: Vec<HouseRoom>,
    #[serde(default)]
    pub adjacent: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HouseProgram {
    /// Lowest first.
    pub storeys: Vec<StoreyProgram>,
    #[serde(default)]
    pub width: Option<f64>,
    #[serde(default)]
    pub depth: Option<f64>,
    /// Floor to floor, metres.
    #[serde(default)]
    pub storey_height: Option<f64>,
    /// gable, hip or flat.
    #[serde(default)]
    pub roof: Option<String>,
    #[serde(default)]
    pub variant: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoreyPlan {
    pub name: String,
    pub elevation: f64,
    /// Hall first, then the program's rooms in their order.
    pub layout: Layout,
    /// Per room: (edge, offset of the centre from the edge's first point, width).
    pub windows: Vec<Vec<(usize, f64, f64)>>,
    /// The program's room uses, in program order (the hall is not among them; spare-floor rooms follow).
    pub kinds: Vec<Option<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HousePlan {
    pub variant: u32,
    pub width: f64,
    pub depth: f64,
    pub storey_height: f64,
    pub roof: String,
    pub storeys: Vec<StoreyPlan>,
    /// Foot of the stair, then a point along its climb; the same on every storey but the top.
    pub stair: ((f64, f64), (f64, f64)),
    pub warnings: Vec<String>,
}

/// How a variant differs: hall at one side or in the middle, footprint aspect, turned or mirrored.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    centre: bool,
    aspect: f64,
    mirror: bool,
    turn: bool,
}

fn shape(v: u32) -> Shape {
    let (centre, aspect, mirror, turn) = match v {
        0 => (false, 1.5, false, false),
        1 => (true, 1.6, false, false),
        2 => (false, 1.25, false, true),
        3 => (true, 1.9, true, false),
        4 => (false, 1.8, true, false),
        _ => (true, 1.3, false, true),
    };
    Shape { centre, aspect, mirror, turn }
}

/// Least short side of a room by use, metres; other uses keep the layout's general minimum.
pub fn min_side(kind: Option<&str>) -> f64 {
    match kind {
        Some("living") => 3.0,
        Some("bedroom") => 2.4,
        Some("kitchen" | "dining") => 2.1,
        Some("bath") => 1.6,
        _ => 0.0,
    }
}

fn invalid<T>(msg: String) -> Result<T, Error> {
    Err(Error::Invalid(format!("house program: {msg}")))
}

/// Length of a straight flight for one storey, kept on the safe side of common stair rules.
pub fn flight_run(h: f64) -> f64 {
    let risers = (h / 0.17).ceil();
    (risers - 1.0) * 0.28
}

fn up(v: f64) -> f64 {
    (v * 10.0 - EPS).ceil() / 10.0
}

fn total(s: &StoreyProgram) -> f64 {
    s.rooms.iter().map(|r| r.area).sum()
}

/// Groups of rooms joined by `adjacent`, largest area first; each keeps its program order.
fn groups(s: &StoreyProgram) -> Vec<Vec<usize>> {
    let n = s.rooms.len();
    let idx = |name: &str| s.rooms.iter().position(|r| r.name == name);
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (a, b) in &s.adjacent {
        if let (Some(i), Some(j)) = (idx(a), idx(b)) {
            let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
            parent[ri.max(rj)] = ri.min(rj);
        }
    }
    let mut out: Vec<Vec<usize>> = vec![];
    let mut seen: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        let r = root(&mut parent, i);
        match seen[r] {
            Some(g) => out[g].push(i),
            None => {
                seen[r] = Some(out.len());
                out.push(vec![i]);
            }
        }
    }
    let area = |g: &Vec<usize>| g.iter().map(|&i| s.rooms[i].area).sum::<f64>();
    out.sort_by(|a, b| area(b).total_cmp(&area(a)).then(a[0].cmp(&b[0])));
    out
}

/// Rooms split in two sides whose areas come near `share` : 1 - `share`; both sides non-empty.
fn split(s: &StoreyProgram, share: f64) -> [Vec<usize>; 2] {
    let all: f64 = total(s);
    let target = [all * share, all * (1.0 - share)];
    let mut side: [Vec<usize>; 2] = [vec![], vec![]];
    let mut got = [0.0, 0.0];
    for g in groups(s) {
        let a: f64 = g.iter().map(|&i| s.rooms[i].area).sum();
        let k = if target[0] - got[0] >= target[1] - got[1] { 0 } else { 1 };
        got[k] += a;
        side[k].extend(g);
    }
    for k in 0..2 {
        if side[k].is_empty() {
            // one group holds every room: the smallest room crosses the hall
            let o = 1 - k;
            let (pos, _) = side[o]
                .iter()
                .enumerate()
                .min_by(|a, b| s.rooms[*a.1].area.total_cmp(&s.rooms[*b.1].area).then(a.0.cmp(&b.0)))
                .expect("two rooms or more");
            let i = side[o].remove(pos);
            side[k].push(i);
        }
    }
    for v in &mut side {
        v.sort_unstable();
    }
    side
}

fn sub_program(s: &StoreyProgram, ids: &[usize], w: f64, d: f64) -> RoomProgram {
    let names: Vec<&str> = ids.iter().map(|&i| s.rooms[i].name.as_str()).collect();
    RoomProgram {
        rooms: ids
            .iter()
            .map(|&i| ProgramRoom {
                name: s.rooms[i].name.clone(),
                area: s.rooms[i].area,
                min_side: Some(min_side(s.rooms[i].kind.as_deref())).filter(|m| *m > 0.0),
            })
            .collect(),
        adjacent: s.adjacent.iter().filter(|(a, b)| names.contains(&a.as_str()) && names.contains(&b.as_str())).cloned().collect(),
        entry: None,
        width: Some(w),
        depth: Some(d),
    }
}

fn shifted(r: Rect, dx: f64) -> Rect {
    Rect { x0: r.x0 + dx, x1: r.x1 + dx, ..r }
}

fn door_mid(a: &Rect, b: &Rect) -> Option<((f64, f64), bool)> {
    let (ax, c, lo, hi) = shared_wall(a, b)?;
    if hi - lo < MIN_SHARED - EPS {
        return None;
    }
    let m = (lo + hi) / 2.0;
    Some((if ax { (m, c) } else { (c, m) }, ax))
}

/// Doors so every room is reached from the hall (index 0): first where a room meets the hall,
/// then through the program's doors, then through any wall long enough for a leaf.
fn connect(rooms: &[PlacedRoom], doors: &mut Vec<PlannedDoor>) -> Vec<usize> {
    let n = rooms.len();
    for i in 1..n {
        if let Some((at, along_x)) = door_mid(&rooms[0].rect, &rooms[i].rect) {
            doors.push(PlannedDoor { rooms: (0, Some(i)), at, along_x });
        }
    }
    loop {
        let mut reached = vec![false; n];
        reached[0] = true;
        let mut q = VecDeque::from([0]);
        while let Some(u) = q.pop_front() {
            for d in doors.iter() {
                let Some(b) = d.rooms.1 else { continue };
                let v = if d.rooms.0 == u { b } else if b == u { d.rooms.0 } else { continue };
                if !reached[v] {
                    reached[v] = true;
                    q.push_back(v);
                }
            }
        }
        let mut added = false;
        'find: for u in (0..n).filter(|&u| !reached[u]) {
            for v in (0..n).filter(|&v| reached[v]) {
                if let Some((at, along_x)) = door_mid(&rooms[u].rect, &rooms[v].rect) {
                    doors.push(PlannedDoor { rooms: (u, Some(v)), at, along_x });
                    added = true;
                    break 'find;
                }
            }
        }
        if !added {
            return (0..n).filter(|&u| !reached[u]).collect();
        }
    }
}

struct Frame {
    w: f64,
    d: f64,
    mirror: bool,
    turn: bool,
    /// Entry and stair at the far end of the hall.
    flip: bool,
}

impl Frame {
    fn p(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let x = if self.mirror { self.w - x } else { x };
        let y = if self.flip { self.d - y } else { y };
        if self.turn {
            (y, x)
        } else {
            (x, y)
        }
    }
    fn r(&self, r: Rect) -> Rect {
        let (a, b) = (self.p((r.x0, r.y0)), self.p((r.x1, r.y1)));
        Rect { x0: a.0.min(b.0), y0: a.1.min(b.1), x1: a.0.max(b.0), y1: a.1.max(b.1) }
    }
    fn size(&self) -> (f64, f64) {
        if self.turn {
            (self.d, self.w)
        } else {
            (self.w, self.d)
        }
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < EPS
}

/// Windows on a room's outer edges (edges 0 south, 1 east, 2 north, 3 west): one in the middle,
/// two on a long edge; small rooms get a small one.
fn windows_of(r: &Rect, w: f64, d: f64) -> Vec<(usize, f64, f64)> {
    let small = r.area() < 6.0;
    let mut out = vec![];
    for (e, on, len) in [(0, near(r.y0, 0.0), r.w()), (1, near(r.x1, w), r.h()), (2, near(r.y1, d), r.w()), (3, near(r.x0, 0.0), r.h())] {
        if !on || len < if small { 1.0 } else { 1.6 } {
            continue;
        }
        let ww = if small { 0.6 } else if len >= 4.0 { 1.5 } else { 1.2 };
        if len >= 7.0 && !small {
            out.push((e, len / 4.0, ww));
            out.push((e, len * 3.0 / 4.0, ww));
        } else {
            out.push((e, len / 2.0, ww));
        }
    }
    out
}

fn check(p: &HouseProgram) -> Result<(f64, String, u32), Error> {
    if p.storeys.is_empty() || p.storeys.len() > MAX_STOREYS {
        return invalid(format!("needs 1 to {MAX_STOREYS} storeys, got {}", p.storeys.len()));
    }
    for (k, s) in p.storeys.iter().enumerate() {
        if s.rooms.is_empty() {
            return invalid(format!("storey {} has no rooms", k + 1));
        }
        if s.rooms.iter().any(|r| r.name.trim() == HALL_NAME) {
            return invalid(format!("storey {}: the hall with the stair is added; leave {HALL_NAME:?} out", k + 1));
        }
        for (i, r) in s.rooms.iter().enumerate() {
            if s.rooms[..i].iter().any(|o| o.name == r.name) {
                return invalid(format!("storey {}: room {:?} is listed twice", k + 1, r.name));
            }
        }
        for n in s.adjacent.iter().flat_map(|(a, b)| [a, b]) {
            if !s.rooms.iter().any(|r| &r.name == n) {
                return invalid(format!("storey {}: unknown room {n:?} in adjacent", k + 1));
            }
        }
    }
    let h = p.storey_height.unwrap_or(STOREY);
    if !(h.is_finite() && (2.4..=6.0).contains(&h)) {
        return invalid(format!("storey_height {h} m: needs 2.4 to 6"));
    }
    let roof = p.roof.as_deref().unwrap_or("gable").trim().to_lowercase();
    if !["gable", "hip", "flat"].contains(&roof.as_str()) {
        return invalid(format!("roof {roof:?}: needs gable, hip or flat"));
    }
    let v = p.variant.unwrap_or(0);
    if v >= VARIANTS {
        return invalid(format!("variant {v}: needs 0 to {}", VARIANTS - 1));
    }
    Ok((h, roof, v))
}

/// Lays the house out; one call per variant.
pub fn plan_house(p: &HouseProgram) -> Result<HousePlan, Error> {
    let (h, roof, variant) = check(p)?;
    let mut sh = shape(variant);
    let mut warnings = vec![];
    if sh.centre && p.storeys.iter().any(|s| s.rooms.len() < 2) {
        sh.centre = false;
    }
    let need_d = LANDING + flight_run(h) + LANDING;
    let biggest = p.storeys.iter().map(total).fold(0.0, f64::max);
    // canonical frame: the hall spans the whole depth d along y
    let (mut w, mut d) = match (p.width, p.depth) {
        (Some(w), Some(d)) if w.is_finite() && d.is_finite() && w > HALL + 2.4 && d >= need_d - EPS => {
            if sh.turn {
                (d, w)
            } else {
                (w, d)
            }
        }
        (None, None) => {
            let a = sh.aspect;
            let d = ((HALL + (HALL * HALL + 4.0 * a * biggest).sqrt()) / (2.0 * a)).max(need_d);
            let d = up(d);
            (up(HALL + biggest / d), d)
        }
        _ => {
            return invalid(format!(
                "width and depth: both or neither; the side the stair climbs along needs {need_d:.1} m and the other {:.1} m",
                HALL + 2.4
            ))
        }
    };
    let mut rest = w - HALL;
    let mut flip = false;
    let ground = &p.storeys[0];
    // centre hall: sides sized by the ground storey's split, kept on every storey so the hall stacks
    let (share, hall_x) = if sh.centre {
        let [l, r] = split(ground, 0.5);
        let al: f64 = l.iter().map(|&i| ground.rooms[i].area).sum();
        let ar: f64 = r.iter().map(|&i| ground.rooms[i].area).sum();
        let share = al / (al + ar);
        // a side too narrow for a room: the hall goes to the side instead
        if rest * share.min(1.0 - share) < SIDE_MIN {
            sh.centre = false;
            // deeper than its side-hall siblings, so the variant still differs from them
            if p.width.is_none() {
                d = up(d * (1.0 + 0.05 * (variant as f64 + 1.0)));
                w = up(HALL + biggest / d);
                rest = w - HALL;
            } else {
                // size fixed: the entry and stair move to the far end, else a side-hall sibling repeats
                flip = false;
            }
            (1.0, 0.0)
        } else {
            (share, rest * share)
        }
    } else {
        (1.0, 0.0)
    };
    let hall = Rect { x0: hall_x, y0: 0.0, x1: hall_x + HALL, y1: d };
    let frame = Frame { w, d, mirror: sh.mirror, turn: sh.turn, flip };
    let (fw, fd) = frame.size();
    let mut storeys = vec![];
    for (k, s) in p.storeys.iter().enumerate() {
        let name = s.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| default_name(k));
        let sides: Vec<(Vec<usize>, f64, f64)> = if sh.centre {
            let [l, r] = split(s, share);
            vec![(l, 0.0, hall_x), (r, hall_x + HALL, rest - hall_x)]
        } else {
            vec![((0..s.rooms.len()).collect(), HALL, rest)]
        };
        let mut rects = vec![Rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 }; s.rooms.len()];
        let mut doors = vec![];
        let mut free: Vec<PlacedRoom> = vec![];
        for (ids, x0, sw) in &sides {
            // a room the layout leaves too narrow asks again with up to 15 % more area
            let mut boost = vec![1.0; ids.len()];
            let (mut l, mut fill, mut spare);
            let mut tries = 0;
            loop {
                let mut pg = sub_program(s, ids, *sw, d);
                for (r, b) in pg.rooms.iter_mut().zip(&boost) {
                    r.area *= b;
                }
                spare = sw * d - pg.rooms.iter().map(|r| r.area).sum::<f64>();
                fill = spare >= FREE_MIN.max(0.05 * sw * d);
                if fill {
                    let mut fname = FREE_NAME.to_string();
                    let mut n = 2;
                    while s.rooms.iter().any(|r| r.name == fname) || free.iter().any(|r| r.name == fname) {
                        fname = format!("{FREE_NAME} {n}");
                        n += 1;
                    }
                    pg.rooms.push(ProgramRoom { name: fname, area: spare, min_side: None });
                }
                l = layout_program(&pg).map_err(|e| Error::Invalid(format!("{name}: {e}")))?;
                let mut again = false;
                for (j, &i) in ids.iter().enumerate() {
                    let lo = l.rooms[j].rect.w().min(l.rooms[j].rect.h());
                    let need = min_side(s.rooms[i].kind.as_deref());
                    if lo < need - 1e-6 && boost[j] < 1.15 - 1e-9 {
                        boost[j] = (boost[j] * (need / lo).powi(2)).min(1.15);
                        again = true;
                    }
                }
                tries += 1;
                if !again || tries >= 4 {
                    break;
                }
            }
            let at = |j: usize| if j < ids.len() { ids[j] + 1 } else { 1 + s.rooms.len() + free.len() };
            for (j, &i) in ids.iter().enumerate() {
                rects[i] = shifted(l.rooms[j].rect, *x0);
            }
            for dr in &l.doors {
                doors.push(PlannedDoor { rooms: (at(dr.rooms.0), dr.rooms.1.map(at)), at: (dr.at.0 + x0, dr.at.1), along_x: dr.along_x });
            }
            for (a, b) in &l.unmet {
                warnings.push(format!("{name}: {a} and {b} share no wall long enough for a door"));
            }
            if fill {
                let r = &l.rooms[ids.len()];
                free.push(PlacedRoom { name: r.name.clone(), target: spare, rect: shifted(r.rect, *x0) });
            }
        }
        let mut rooms = vec![PlacedRoom { name: HALL_NAME.into(), target: HALL * d, rect: hall }];
        rooms.extend(s.rooms.iter().zip(&rects).map(|(r, &rect)| PlacedRoom { name: r.name.clone(), target: r.area, rect }));
        rooms.extend(free);
        for (r, k) in rooms.iter().skip(1).zip(&s.rooms) {
            let need = min_side(k.kind.as_deref());
            if r.rect.w().min(r.rect.h()) < need - 1e-6 {
                warnings.push(format!("{name}: {} is {:.2} m wide, a {} needs {need} m", r.name, r.rect.w().min(r.rect.h()), k.kind.as_deref().unwrap_or("room")));
            }
        }
        for u in connect(&rooms, &mut doors) {
            warnings.push(format!("{name}: no door can reach {}", rooms[u].name));
        }
        if k == 0 {
            doors.push(PlannedDoor { rooms: (0, None), at: (hall_x + ENTRY_X, 0.0), along_x: true });
        }
        for r in rooms.iter().skip(1) {
            let got = r.rect.area();
            if (got / r.target - 1.0).abs() > 0.25 {
                warnings.push(format!("{name}: {} is {got:.1} m² for {:.1} m² asked", r.name, r.target));
            }
        }
        // into the variant's orientation
        let rooms: Vec<PlacedRoom> = rooms.into_iter().map(|r| PlacedRoom { rect: frame.r(r.rect), ..r }).collect();
        let doors: Vec<PlannedDoor> = doors
            .into_iter()
            .map(|dr| PlannedDoor { at: frame.p(dr.at), along_x: dr.along_x != sh.turn, ..dr })
            .collect();
        let windows = rooms.iter().enumerate().map(|(i, r)| if i == 0 { vec![] } else { windows_of(&r.rect, fw, fd) }).collect();
        storeys.push(StoreyPlan {
            name,
            elevation: k as f64 * h,
            layout: Layout { width: fw, depth: fd, rooms, doors, unmet: vec![], warnings: vec![] },
            windows,
            kinds: s.rooms.iter().map(|r| r.kind.clone()).collect(),
        });
    }
    let foot = frame.p((hall_x + FLIGHT_AXIS, LANDING));
    let toward = frame.p((hall_x + FLIGHT_AXIS, LANDING + 1.0));
    Ok(HousePlan { variant, width: fw, depth: fd, storey_height: h, roof, storeys, stair: (foot, toward), warnings })
}

fn default_name(k: usize) -> String {
    if k == 0 {
        "Ground floor".into()
    } else {
        format!("Floor {k}")
    }
}

fn r2(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// `author_scene` arguments for the house moved by `dx` along x. `existing` levels (name,
/// elevation) are reused where a storey stands at their elevation; new names never clash.
pub fn scene_args(h: &HousePlan, existing: &[(String, f64)], dx: f64) -> J {
    let mut names: Vec<String> = vec![];
    let mut levels = vec![];
    let n = h.storeys.len();
    for (k, s) in h.storeys.iter().enumerate() {
        let mut l = match existing.iter().find(|e| (e.1 - s.elevation).abs() < 1e-3) {
            Some(e) => json!({ "name": e.0 }),
            None => {
                let mut name = s.name.clone();
                let mut i = 2;
                while existing.iter().any(|e| e.0 == name) || names.contains(&name) {
                    name = format!("{} ({i})", s.name);
                    i += 1;
                }
                json!({ "name": name, "elevation": r2(s.elevation) })
            }
        };
        l["height"] = json!(r2(h.storey_height));
        if k + 1 < n {
            let ((a, b), (c, d)) = h.stair;
            l["stair"] = json!([r2(a + dx), r2(b), r2(c + dx), r2(d)]);
        }
        names.push(l["name"].as_str().unwrap_or_default().to_string());
        levels.push(l);
    }
    let fp = json!([[r2(dx), 0.0], [r2(dx + h.width), 0.0], [r2(dx + h.width), r2(h.depth)], [r2(dx), r2(h.depth)]]);
    let mut rooms = vec![];
    let mut slabs = vec![];
    for (k, s) in h.storeys.iter().enumerate() {
        for (i, o) in outline_rooms(&s.layout).into_iter().enumerate() {
            let small = s.layout.rooms[i].rect.area() < 6.0;
            let kind = if i == 0 { Some(HALL_USE.to_string()) } else { s.kinds.get(i - 1).cloned().flatten() };
            rooms.push(json!({
                "level": names[k],
                "name": o.name,
                "polygon": o.polygon.iter().map(|p| [r2(p.0 + dx), r2(p.1)]).collect::<Vec<_>>(),
                "doors": o.doors.iter().map(|&(e, off)| json!({ "edge": e, "offset": r2(off) })).collect::<Vec<_>>(),
                "windows": s.windows[i].iter().map(|&(e, off, w)| json!({
                    "edge": e, "offset": r2(off), "width": w,
                    "height": if small { 0.6 } else { 1.3 }, "sill": if small { 1.5 } else { 0.9 },
                })).collect::<Vec<_>>(),
            }));
            if let Some(k) = kind {
                rooms.last_mut().expect("just pushed")["use"] = J::from(k);
            }
        }
        slabs.push(json!({ "level": names[k], "polygon": fp }));
    }
    json!({
        "levels": levels,
        "rooms": rooms,
        "slabs": slabs,
        "roofs": [{ "level": names[n - 1], "polygon": fp, "kind": h.roof, "overhang": 0.5 }],
    })
}

/// One line per variant for comparing a series: footprint, rooms off their area, doors, windows.
pub fn summary(h: &HousePlan) -> String {
    let mut off = 0;
    let (mut doors, mut windows) = (0, 0);
    for s in &h.storeys {
        off += s.layout.rooms.iter().skip(1).filter(|r| (r.rect.area() / r.target - 1.0).abs() > 0.15).count();
        doors += s.layout.doors.len();
        windows += s.windows.iter().map(Vec::len).sum::<usize>();
    }
    format!(
        "variant {}: {:.1} x {:.1} m, {} storeys, {} doors, {} windows, {} rooms more than 15% off their area, {} notes, score {:.1}",
        h.variant,
        h.width,
        h.depth,
        h.storeys.len(),
        doors,
        windows,
        off,
        h.warnings.len(),
        score(h)
    )
}

/// Lower is better: rooms far off their area, notes, missing windows weigh against a variant.
pub fn score(h: &HousePlan) -> f64 {
    let mut s = h.warnings.len() as f64 * 2.0;
    for st in &h.storeys {
        for (i, r) in st.layout.rooms.iter().enumerate().skip(1) {
            s += (r.rect.area() / r.target - 1.0).abs() * 4.0;
            let side = r.rect.w().min(r.rect.h());
            if side < 2.4 && r.rect.area() >= 6.0 {
                s += 2.4 - side;
            }
            if st.windows[i].is_empty() && r.rect.area() >= 6.0 {
                s += 1.0;
            }
        }
    }
    s
}

/// The first `n` variants of the program and the index of the best; `p.variant` is ignored.
pub fn plan_series(p: &HouseProgram, n: u32) -> Result<(Vec<HousePlan>, usize), Error> {
    if !(1..=VARIANTS).contains(&n) {
        return invalid(format!("variants {n}: needs 1 to {VARIANTS}"));
    }
    let plans = (0..n).map(|v| plan_house(&HouseProgram { variant: Some(v), ..p.clone() })).collect::<Result<Vec<_>, _>>()?;
    let best = (0..plans.len()).fold(0, |b, i| if score(&plans[i]) < score(&plans[b]) - EPS { i } else { b });
    Ok((plans, best))
}

#[cfg(test)]
#[path = "house_program_tests.rs"]
mod tests;
