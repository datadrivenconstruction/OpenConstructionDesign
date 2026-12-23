// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where an item of `place_fixtures` lands in its project: snapped to a grid crossing, a wall or
//! a room's centre, turned to face a wall, a door or an element, laid out around a table or along
//! a wall, and kept clear of walls, door swings and what stands there already. Any family, any
//! category: only its plan size and hosting are read.

use super::fam_find::Known;
use super::furnish_tool::{areas, doors, size_of, Size};
use ddc_geom::arc::ArcAxis;
use ddc_geom::component::Hosting;
use ddc_geom::{v2, Tol};
use ddc_model::Model;
use serde_json::{json, Value as J};

type P = (f64, f64);

/// How far a snap looks for a grid crossing or a wall, m.
const SNAP_REACH: f64 = 1.5;
/// A face family this close to a wall is hosted on it, m.
pub const FACE_WALL: f64 = 0.3;
/// Free radius kept around a door's middle, m.
const DOOR_FREE: f64 = 0.8;
/// Gap between a seat and the table it is laid around, m.
const SEAT_GAP: f64 = 0.05;
/// How far a free spot is looked for, m.
const FREE_REACH: f64 = 3.0;
/// Touching is not overlapping, m.
const TOUCH: f64 = 0.005;
/// Items one `around` or `along` lays out at most.
const ROW_MAX: usize = ddc_ai::limits::FIXTURES.us();

pub const SNAPS: [&str; 3] = ["grid", "wall", "room_center"];

/// A wall of a level: id, axis ends, bulge (0 straight, else tan of a quarter of the arc's
/// angle), thickness.
#[derive(Clone, Debug)]
pub struct Wall {
    pub id: i64,
    pub level: i64,
    pub a: P,
    pub b: P,
    pub bulge: f64,
    pub thick: f64,
    arc: Option<ArcAxis>,
}

impl Wall {
    fn new(id: i64, level: i64, a: P, b: P, bulge: f64, thick: f64) -> Wall {
        let arc = (bulge.abs() > 1e-9)
            .then(|| ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()).ok())
            .flatten();
        Wall {
            id,
            level,
            a,
            b,
            bulge,
            thick,
            arc,
        }
    }
    /// Axis length: the arc's along a curved wall.
    pub fn len(&self) -> f64 {
        match &self.arc {
            Some(ax) => ax.length(),
            None => (self.b.0 - self.a.0).hypot(self.b.1 - self.a.1),
        }
    }
    fn tangent(&self, t: f64) -> P {
        match &self.arc {
            Some(ax) => {
                let u = ax.tangent_at(t);
                (u.x, u.y)
            }
            None => {
                let l = self.len().max(1e-9);
                ((self.b.0 - self.a.0) / l, (self.b.1 - self.a.1) / l)
            }
        }
    }
    /// Unit normal to the left of the axis at `t` along it.
    pub fn normal(&self, t: f64) -> P {
        let u = self.tangent(t);
        (-u.1, u.0)
    }
    /// The axis point at `t` along it.
    pub fn at(&self, t: f64) -> P {
        match &self.arc {
            Some(ax) => {
                let p = ax.point_at(t);
                (p.x, p.y)
            }
            None => {
                let u = self.tangent(0.0);
                (self.a.0 + u.0 * t, self.a.1 + u.1 * t)
            }
        }
    }
    /// Along the axis, signed offset to the left, distance to the axis.
    pub fn foot(&self, p: P) -> (f64, f64, f64) {
        let Some(ax) = &self.arc else {
            return super::advice::on_wall(p, self.a, self.b);
        };
        let t = ax.param_of(v2(p.0, p.1)).clamp(0.0, ax.length());
        let (q, n) = (self.at(t), self.normal(t));
        let d = (p.0 - q.0, p.1 - q.1);
        (t, d.0 * n.0 + d.1 * n.1, d.0.hypot(d.1))
    }
    /// The wall's plan body: one box, or one per short chord of an arc.
    fn rects(&self) -> Vec<[P; 4]> {
        let h = self.thick.max(0.05) / 2.0;
        let l = self.len();
        let k = if self.arc.is_some() {
            ((l / 0.25).ceil() as usize).clamp(2, 400)
        } else {
            1
        };
        (0..k)
            .map(|i| {
                let (t0, t1) = (l * i as f64 / k as f64, l * (i + 1) as f64 / k as f64);
                let (p, q) = (self.at(t0), self.at(t1));
                let (n0, n1) = (self.normal(t0), self.normal(t1));
                [
                    (p.0 + n0.0 * h, p.1 + n0.1 * h),
                    (q.0 + n1.0 * h, q.1 + n1.1 * h),
                    (q.0 - n1.0 * h, q.1 - n1.1 * h),
                    (p.0 - n0.0 * h, p.1 - n0.1 * h),
                ]
            })
            .collect()
    }
}

fn wall_rows(m: &Model, filter: &str, arg: i64) -> Vec<Wall> {
    let q = format!(
        "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, COALESCE(w.bulge, 0), COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), 0) \
         FROM wall w WHERE {filter} ORDER BY w.id"
    );
    let Ok(mut st) = m.sql().prepare(&q) else {
        return vec![];
    };
    let rows = st.query_map([arg], |r| {
        Ok(Wall::new(
            r.get(0)?,
            r.get(1)?,
            (r.get(2)?, r.get(3)?),
            (r.get(4)?, r.get(5)?),
            r.get(6)?,
            r.get(7)?,
        ))
    });
    let Ok(rows) = rows else { return vec![] };
    rows.filter_map(Result::ok).collect()
}

/// The walls of a level, straight and curved.
pub fn walls(m: &Model, level: i64) -> Vec<Wall> {
    wall_rows(m, "w.level=?1", level)
}

/// One wall by id.
pub fn wall_by_id(m: &Model, id: i64) -> Option<Wall> {
    wall_rows(m, "w.id=?1", id).into_iter().next()
}

fn nearest(ws: &[Wall], p: P) -> Option<(&Wall, f64, f64, f64)> {
    ws.iter()
        .map(|w| (w, w.foot(p)))
        .min_by(|a, b| a.1 .2.total_cmp(&b.1 .2))
        .map(|(w, f)| (w, f.0, f.1, f.2))
}

/// The nearest straight wall of a level within `reach` of a point, as (wall id, distance).
pub fn wall_near(m: &Model, level: i64, p: P, reach: f64) -> Option<i64> {
    let ws = walls(m, level);
    nearest(&ws, p).filter(|n| n.3 <= reach).map(|n| n.0.id)
}

/// A wall named by `wall:ID` or a bare id.
pub fn wall_ref(v: &J) -> Result<Option<i64>, String> {
    match v {
        J::Null => Ok(None),
        J::Number(n) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| "a wall is wall:ID".to_string()),
        J::String(s) => {
            let t = s.trim();
            let id = t.strip_prefix("wall:").unwrap_or(t);
            id.parse::<i64>()
                .map(Some)
                .map_err(|_| format!("{t} is no wall: give wall:ID"))
        }
        _ => Err("a wall is wall:ID".into()),
    }
}

/// The turn that brings a family's front (its local -y) to look along `u`, radians.
pub fn facing(u: P) -> f64 {
    u.0.atan2(-u.1)
}

fn deg(r: f64) -> f64 {
    let d = r.to_degrees().rem_euclid(360.0);
    (d * 1000.0).round() / 1000.0
}

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn fam_size(known: &[Known], family: &str, ty: Option<&str>) -> Size {
    size_of(known, family, ty)
        .or_else(|_| size_of(known, family, None))
        .unwrap_or(Size {
            family: family.to_string(),
            ty: String::new(),
            w: 0.6,
            d: 0.6,
            hosting: Hosting::None,
        })
}

/// A family type's plan box in its own axes: front is local -y, back +y; not always centred on
/// the insertion point.
#[derive(Clone, Copy, Debug)]
pub struct Foot {
    pub lo: P,
    pub hi: P,
    /// Height of the bodies above the insertion point.
    pub z: (f64, f64),
}

impl Foot {
    pub fn w(&self) -> f64 {
        self.hi.0 - self.lo.0
    }
}

/// The plan box of a family type from its built bodies; a box of its plan size round the
/// insertion point when it cannot be built.
pub fn foot_of(known: &[Known], family: &str, ty: &str, size: Option<&Size>) -> Foot {
    let built = known.iter().find(|k| k.fam.name == family).and_then(|k| {
        let vals = k.fam.type_values(ty).unwrap_or(&[]);
        let r = k.fam.resolve(vals, &[]).ok()?;
        let b = k.fam.build(&r, ddc_geom::component::Lod::Coarse).ok()?;
        let [lo, hi] = b.bbox;
        let ok = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]
            .iter()
            .all(|v| v.is_finite())
            && hi.x - lo.x > 1e-6
            && hi.y - lo.y > 1e-6;
        ok.then_some(Foot {
            lo: (lo.x, lo.y),
            hi: (hi.x, hi.y),
            z: (lo.z, hi.z),
        })
    });
    built.unwrap_or_else(|| {
        let (w, d) = size.map_or((0.3, 0.3), |s| (s.w, s.d));
        Foot {
            lo: (-w / 2.0, -d / 2.0),
            hi: (w / 2.0, d / 2.0),
            z: (0.0, w.max(d)),
        }
    })
}

// ---------- snapping ----------

/// Crossings of the straight grid lines.
fn grid_crossings(m: &Model) -> Vec<P> {
    let lines: Vec<(P, P)> = {
        let Ok(mut st) = m
            .sql()
            .prepare("SELECT ax, ay, bx, by FROM grid WHERE COALESCE(bulge, 0)=0")
        else {
            return vec![];
        };
        let Ok(rows) = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))
        else {
            return vec![];
        };
        rows.filter_map(Result::ok).collect()
    };
    let mut out = vec![];
    for (i, (a, b)) in lines.iter().enumerate() {
        for (c, d) in &lines[i + 1..] {
            let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
            let den = r.0 * s.1 - r.1 * s.0;
            if den.abs() < 1e-9 * (r.0.hypot(r.1) * s.0.hypot(s.1)).max(1e-12) {
                continue;
            }
            let t = ((c.0 - a.0) * s.1 - (c.1 - a.1) * s.0) / den;
            out.push((a.0 + r.0 * t, a.1 + r.1 * t));
        }
    }
    out
}

fn centroid(ring: &[P]) -> P {
    let (mut a, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..ring.len() {
        let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
        let c = p.0 * q.1 - q.0 * p.1;
        a += c;
        cx += (p.0 + q.0) * c;
        cy += (p.1 + q.1) * c;
    }
    if a.abs() < 1e-12 {
        let n = ring.len().max(1) as f64;
        return (
            ring.iter().map(|p| p.0).sum::<f64>() / n,
            ring.iter().map(|p| p.1).sum::<f64>() / n,
        );
    }
    (cx / (3.0 * a), cy / (3.0 * a))
}

/// The centre of the room (or wall-closed area) of `level` that holds `at`.
fn room_center(m: &Model, level: i64, at: P) -> Result<P, String> {
    let all = areas(m, level, &[])?;
    let a = all.iter().find(|a| a.contains(at)).ok_or_else(|| {
        format!(
            "[{}, {}] is in no room of level {level}",
            r3(at.0),
            r3(at.1)
        )
    })?;
    let c = centroid(&a.outer);
    if a.contains(c) {
        Ok(c)
    } else {
        Err(format!(
            "{} has no centre inside it (its shape bends round it): give at",
            a.label
        ))
    }
}

/// `snap` of an item: the point it moves to, and the turn a wall snap gives it (back to the wall).
pub fn snap(
    m: &Model,
    level: i64,
    how: &str,
    at: P,
    size: &Size,
    ft: &Foot,
) -> Result<(P, Option<f64>), String> {
    match how {
        "grid" => {
            let best = grid_crossings(m).into_iter().min_by(|p, q| {
                (p.0 - at.0)
                    .hypot(p.1 - at.1)
                    .total_cmp(&(q.0 - at.0).hypot(q.1 - at.1))
            });
            match best {
                Some(p) if (p.0 - at.0).hypot(p.1 - at.1) <= SNAP_REACH => Ok((p, None)),
                Some(p) => Err(format!("no grid crossing within {SNAP_REACH} m of [{}, {}]; the nearest is [{}, {}]", r3(at.0), r3(at.1), r3(p.0), r3(p.1))),
                None => Err("snap grid: the project has no two crossing straight grid lines (create_grids makes them)".into()),
            }
        }
        "room_center" => Ok((room_center(m, level, at)?, None)),
        "wall" => {
            if matches!(size.hosting, Hosting::Wall) {
                return Ok((at, None));
            }
            let ws = walls(m, level);
            let Some((w, t, left, d)) = nearest(&ws, at) else {
                return Err(format!("snap wall: level {level} has no wall"));
            };
            if d > SNAP_REACH {
                return Err(format!(
                    "snap wall: no wall within {SNAP_REACH} m of [{}, {}]",
                    r3(at.0),
                    r3(at.1)
                ));
            }
            let side = if left < 0.0 { -1.0 } else { 1.0 };
            let half = ft.w() / 2.0;
            let t = if w.len() > ft.w() {
                t.clamp(half, w.len() - half)
            } else {
                w.len() / 2.0
            };
            let n = {
                let l = w.normal(t);
                (l.0 * side, l.1 * side)
            };
            let f = w.at(t);
            // the back (local +y) on the wall face
            let off = w.thick / 2.0 + ft.hi.1;
            Ok(((f.0 + n.0 * off, f.1 + n.1 * off), Some(facing(n))))
        }
        other => Err(format!("snap {other}: one of {}", SNAPS.join(", "))),
    }
}

// ---------- facing ----------

fn comp_box(m: &Model, id: i64) -> Result<(P, P), String> {
    m.sql()
        .query_row(
            "SELECT x0, y0, x1, y1 FROM comp_qty WHERE comp=?1",
            [id],
            |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))),
        )
        .map_err(|_| format!("no comp:{id}: give an element from the model (comp:ID)"))
}

fn comp_id(s: &str) -> Option<i64> {
    s.trim().strip_prefix("comp:").and_then(|x| x.parse().ok())
}

/// `face` of an item: the turn that brings its front to look at a wall, a door, a room's centre,
/// an element or a point.
pub fn face(m: &Model, level: i64, v: &J, at: P) -> Result<f64, String> {
    const FORM: &str = "face is wall, door, center, comp:ID or [x, y]";
    let target: P = match v {
        J::Array(a) => match (a.first().and_then(J::as_f64), a.get(1).and_then(J::as_f64)) {
            (Some(x), Some(y)) => (x, y),
            _ => return Err(FORM.into()),
        },
        J::String(s) => match s.trim() {
            "wall" => {
                let ws = walls(m, level);
                let (w, t, left, _) = nearest(&ws, at)
                    .ok_or_else(|| format!("face wall: level {level} has no wall"))?;
                let n = w.normal(t);
                let side = if left < 0.0 { 1.0 } else { -1.0 };
                return Ok(facing((n.0 * side, n.1 * side)));
            }
            "door" => doors(m, level)
                .into_iter()
                .min_by(|p, q| {
                    (p.0 - at.0)
                        .hypot(p.1 - at.1)
                        .total_cmp(&(q.0 - at.0).hypot(q.1 - at.1))
                })
                .ok_or_else(|| format!("face door: level {level} has no door"))?,
            "center" | "room_center" => room_center(m, level, at)?,
            t => match comp_id(t) {
                Some(id) => {
                    let (lo, hi) = comp_box(m, id)?;
                    ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0)
                }
                None => return Err(FORM.into()),
            },
        },
        _ => return Err(FORM.into()),
    };
    let u = (target.0 - at.0, target.1 - at.1);
    if u.0.hypot(u.1) < 1e-6 {
        return Err(format!(
            "face: the item stands on its target [{}, {}]",
            r3(at.0),
            r3(at.1)
        ));
    }
    Ok(facing(u))
}

// ---------- rows: around a table, along a wall ----------

fn count_of(o: &J) -> Result<Option<usize>, String> {
    match &o["count"] {
        J::Null => Ok(None),
        v => match v.as_u64() {
            Some(n) if n >= 1 && n as usize <= ROW_MAX => Ok(Some(n as usize)),
            _ => Err(format!("count: 1 to {ROW_MAX}")),
        },
    }
}

fn item_like(o: &J, family: &str, ty: &str, at: P, rot: f64) -> J {
    let mut v = o.clone();
    if let Some(m) = v.as_object_mut() {
        for k in [
            "around",
            "along",
            "count",
            "spacing_m",
            "snap",
            "face",
            "rotation_deg",
        ] {
            m.remove(k);
        }
        m.insert("family".into(), json!(family));
        if !ty.is_empty() {
            m.insert("type".into(), json!(ty));
        }
        // the height given with at stays: sockets along a wall keep theirs
        let z = o["at"].get(2).and_then(J::as_f64);
        m.insert(
            "at".into(),
            z.map_or(json!([r3(at.0), r3(at.1)]), |z| {
                json!([r3(at.0), r3(at.1), z])
            }),
        );
        m.insert("rotation_deg".into(), json!(deg(rot)));
    }
    v
}

/// `count` seats around an element's plan box, long sides first, each facing it.
fn around(m: &Model, known: &[Known], o: &J, id: i64) -> Result<Vec<J>, String> {
    let family = o["family"].as_str().ok_or("family must be text")?;
    let s = fam_size(known, family, o["type"].as_str());
    let ft = foot_of(known, &s.family, &s.ty, Some(&s));
    let n = count_of(o)?.ok_or("around needs count: how many to lay round it")?;
    let (lo, hi) = comp_box(m, id)?;
    let (lx, ly) = (hi.0 - lo.0, hi.1 - lo.1);
    let sw = ft.w();
    let cap = |l: f64| {
        ((l + 1e-9) / (sw + 0.1))
            .floor()
            .max(if l >= sw * 0.8 { 1.0 } else { 0.0 }) as usize
    };
    // the front (local -y, at lo.1) keeps the gap to the table's edge
    let off = SEAT_GAP - ft.lo.1;
    // side: start, direction along it, outward normal, length
    let mut sides: Vec<(P, P, P, f64, usize)> = vec![
        ((lo.0, lo.1 - off), (1.0, 0.0), (0.0, -1.0), lx, cap(lx)),
        ((lo.0, hi.1 + off), (1.0, 0.0), (0.0, 1.0), lx, cap(lx)),
        ((lo.0 - off, lo.1), (0.0, 1.0), (-1.0, 0.0), ly, cap(ly)),
        ((hi.0 + off, lo.1), (0.0, 1.0), (1.0, 0.0), ly, cap(ly)),
    ];
    sides.sort_by(|a, b| b.3.total_cmp(&a.3));
    let total: usize = sides.iter().map(|x| x.4).sum();
    if n > total {
        return Err(format!(
            "around comp:{id} ({} x {} m) fit at most {total} {} of {} m width; give a smaller count or a larger table",
            r3(lx), r3(ly), s.family, r3(sw)
        ));
    }
    let mut on = [0usize; 4];
    let mut k = 0;
    while on.iter().sum::<usize>() < n {
        if on[k % 4] < sides[k % 4].4 {
            on[k % 4] += 1;
        }
        k += 1;
    }
    let mut out = vec![];
    for (i, (start, u, nrm, l, _)) in sides.iter().enumerate() {
        for j in 0..on[i] {
            let t = (j as f64 + 0.5) * l / on[i] as f64;
            let p = (start.0 + u.0 * t, start.1 + u.1 * t);
            out.push(item_like(o, &s.family, &s.ty, p, facing((-nrm.0, -nrm.1))));
        }
    }
    Ok(out)
}

/// Door spans along a wall, as (from, to) along its axis.
fn door_spans(m: &Model, wall: i64) -> Vec<(f64, f64)> {
    let Ok(mut st) = m
        .sql()
        .prepare("SELECT along, width FROM opening WHERE wall=?1 AND kind='door'")
    else {
        return vec![];
    };
    let Ok(rows) = st.query_map([wall], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?))) else {
        return vec![];
    };
    rows.filter_map(Result::ok)
        .map(|(a, w)| (a, a + w))
        .collect()
}

/// `count` items (or one each `spacing_m`) along a wall, on the side of `at` or the room side,
/// clear of its doors: floor items with their back to it, wall items hosted on it.
fn along(m: &Model, known: &[Known], o: &J, wall: i64) -> Result<Vec<J>, String> {
    let family = o["family"].as_str().ok_or("family must be text")?;
    let s = fam_size(known, family, o["type"].as_str());
    let ft = foot_of(known, &s.family, &s.ty, Some(&s));
    let w = wall_by_id(m, wall).ok_or_else(|| format!("no wall:{wall}"))?;
    let l = w.len();
    let n = match (count_of(o)?, o["spacing_m"].as_f64()) {
        (Some(n), _) => n,
        (None, Some(sp)) if sp.is_finite() && sp >= 0.1 => {
            ((l / sp).floor() as usize).clamp(1, ROW_MAX)
        }
        _ => return Err("along needs count or spacing_m (at least 0.1 m)".into()),
    };
    let mid = w.at(l / 2.0);
    let nl = w.normal(l / 2.0);
    let side = match o["at"]
        .as_array()
        .and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)))
    {
        Some(p) => {
            if w.foot(p).1 < 0.0 {
                -1.0
            } else {
                1.0
            }
        }
        None => {
            let probe = |sd: f64| {
                (
                    mid.0 + nl.0 * sd * (w.thick / 2.0 + 0.6),
                    mid.1 + nl.1 * sd * (w.thick / 2.0 + 0.6),
                )
            };
            let rooms = areas(m, w.level, &[]).unwrap_or_default();
            if rooms.iter().any(|a| a.contains(probe(1.0))) {
                1.0
            } else if rooms.iter().any(|a| a.contains(probe(-1.0))) {
                -1.0
            } else {
                1.0
            }
        }
    };
    let pad = ft.w() / 2.0 + 0.05;
    let blocked = door_spans(m, wall);
    let free = |t: f64| {
        t >= pad.min(l / 2.0) - 1e-9
            && t <= (l - pad).max(l / 2.0) + 1e-9
            && blocked.iter().all(|(a, b)| t + pad <= *a || t - pad >= *b)
    };
    let mut ts: Vec<f64> = vec![];
    for i in 0..n {
        let t0 = (i as f64 + 0.5) * l / n as f64;
        let mut best = None;
        let mut d = 0.0;
        while d <= l {
            for t in [t0 + d, t0 - d] {
                if best.is_none() && free(t) && ts.iter().all(|x| (x - t).abs() >= ft.w() - 1e-9) {
                    best = Some(t);
                }
            }
            if best.is_some() {
                break;
            }
            d += 0.05;
        }
        match best {
            Some(t) => ts.push(t),
            None => {
                return Err(format!(
                    "along wall:{wall} ({} m) fit {} {} clear of its doors, not {n}; give a smaller count",
                    r3(l),
                    ts.len(),
                    s.family
                ))
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    let hosted = matches!(s.hosting, Hosting::Wall | Hosting::Face);
    let off = if hosted {
        w.thick / 2.0 + 0.05
    } else {
        w.thick / 2.0 + ft.hi.1
    };
    Ok(ts
        .into_iter()
        .map(|t| {
            let (f, nt) = (w.at(t), w.normal(t));
            let n_out = (nt.0 * side, nt.1 * side);
            let mut v = item_like(
                o,
                &s.family,
                &s.ty,
                (f.0 + n_out.0 * off, f.1 + n_out.1 * off),
                facing(n_out),
            );
            // the row stands on the wall's level, whatever the call's level is
            v["level"] = json!(w.level);
            if hosted {
                v["host"] = json!(format!("wall:{wall}"));
                if let Some(m) = v.as_object_mut() {
                    m.remove("rotation_deg");
                }
            }
            v
        })
        .collect())
}

/// The items of a call with `around` and `along` rows laid out; other items as given.
pub fn expand(m: &Model, known: &[Known], items: &[J]) -> Result<Vec<J>, String> {
    let mut out = vec![];
    for (i, o) in items.iter().enumerate() {
        let tag = |e: String| format!("item {i}: {e}");
        if let Some(t) = o["around"].as_str() {
            let id = comp_id(t).ok_or_else(|| {
                tag("around is comp:ID, the table or element to lay round".into())
            })?;
            out.extend(around(m, known, o, id).map_err(tag)?);
        } else if !o["along"].is_null() {
            let w = wall_ref(&o["along"])
                .map_err(tag)?
                .ok_or_else(|| tag("along is wall:ID".into()))?;
            out.extend(along(m, known, o, w).map_err(tag)?);
        } else {
            out.push(o.clone());
        }
    }
    Ok(out)
}

// ---------- clearance ----------

/// The plan rectangle of an item at `at` turned by `rot`.
pub fn rect(at: P, ft: &Foot, rot: f64) -> [P; 4] {
    let (c, s) = (rot.cos(), rot.sin());
    let (lo, hi) = (ft.lo, ft.hi);
    [(lo.0, lo.1), (hi.0, lo.1), (hi.0, hi.1), (lo.0, hi.1)]
        .map(|(x, y)| (at.0 + x * c - y * s, at.1 + x * s + y * c))
}

fn proj(r: &[P; 4], ax: P) -> (f64, f64) {
    r.iter()
        .map(|p| p.0 * ax.0 + p.1 * ax.1)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        })
}

/// Two convex quads overlap by more than a touch.
fn overlap(a: &[P; 4], b: &[P; 4]) -> bool {
    for r in [a, b] {
        for i in 0..4 {
            let (p, q) = (r[i], r[(i + 1) % 4]);
            let l = (q.0 - p.0).hypot(q.1 - p.1);
            if l < 1e-12 {
                continue;
            }
            let ax = (-(q.1 - p.1) / l, (q.0 - p.0) / l);
            let (x, y) = (proj(a, ax), proj(b, ax));
            if x.1 <= y.0 + TOUCH || y.1 <= x.0 + TOUCH {
                return false;
            }
        }
    }
    true
}

fn seg_dist(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 < 1e-18 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
    };
    (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
}

fn inside(r: &[P; 4], p: P) -> bool {
    let s = |i: usize| {
        let (a, b) = (r[i], r[(i + 1) % 4]);
        (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
    };
    let v = [s(0), s(1), s(2), s(3)];
    v.iter().all(|x| *x >= 0.0) || v.iter().all(|x| *x <= 0.0)
}

fn near_point(r: &[P; 4], p: P, rad: f64) -> bool {
    inside(r, p) || (0..4).any(|i| seg_dist(p, r[i], r[(i + 1) % 4]) < rad - TOUCH)
}

/// What an item runs into; `soft` when that is only a door swing or the body of a wall, which
/// the hand tools place over too.
pub struct Hit {
    pub what: String,
    pub soft: bool,
}

/// What a new item must keep clear of on its level: walls, door swings and the elements on the
/// floor (or at the ceiling), and the items placed before it in the same call.
pub struct Clear {
    walls: Vec<(String, [P; 4])>,
    boxes: Vec<(String, [P; 4])>,
    doors: Vec<P>,
    rooms: Vec<super::furnish_tool::Area>,
}

impl Clear {
    pub fn of(m: &Model, level: i64, ceiling: bool) -> Clear {
        let elev = m
            .level_list()
            .ok()
            .and_then(|l| l.into_iter().find(|x| x.0 == level).map(|x| x.2))
            .unwrap_or(0.0);
        let wall_boxes: Vec<(String, [P; 4])> = walls(m, level)
            .iter()
            .flat_map(|w| {
                w.rects()
                    .into_iter()
                    .map(move |r| (format!("wall:{}", w.id), r))
            })
            .collect();
        let mut boxes: Vec<(String, [P; 4])> = vec![];
        let q = "SELECT c.id, q.x0, q.y0, q.x1, q.y1, q.z0, q.z1 FROM comp c JOIN comp_qty q ON q.comp=c.id WHERE c.level=?1";
        if let Ok(mut st) = m.sql().prepare(q) {
            let rows = st.query_map([level], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, f64>(4)?,
                    r.get::<_, f64>(5)?,
                    r.get::<_, f64>(6)?,
                ))
            });
            if let Ok(rows) = rows {
                for (id, x0, y0, x1, y1, z0, z1) in rows.filter_map(Result::ok) {
                    let keep = if ceiling {
                        z1 > elev + 1.8
                    } else {
                        z0 < elev + 1.2
                    };
                    if keep {
                        boxes.push((
                            format!("comp:{id}"),
                            [(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
                        ));
                    }
                }
            }
        }
        let doors = if ceiling { vec![] } else { doors(m, level) };
        Clear {
            walls: wall_boxes,
            boxes,
            doors,
            rooms: areas(m, level, &[]).unwrap_or_default(),
        }
    }

    /// What `r` overlaps first, if anything.
    pub fn hit(&self, r: &[P; 4]) -> Option<Hit> {
        if let Some(b) = self.boxes.iter().find(|b| overlap(&b.1, r)) {
            return Some(Hit {
                what: b.0.clone(),
                soft: false,
            });
        }
        if let Some(d) = self.doors.iter().find(|d| near_point(r, **d, DOOR_FREE)) {
            return Some(Hit {
                what: format!("the swing of the door at [{}, {}]", r3(d.0), r3(d.1)),
                soft: true,
            });
        }
        self.walls.iter().find(|b| overlap(&b.1, r)).map(|b| Hit {
            what: b.0.clone(),
            soft: true,
        })
    }

    /// The wall whose body holds the point.
    pub fn in_wall(&self, p: P) -> Option<String> {
        self.walls
            .iter()
            .find(|b| inside(&b.1, p))
            .map(|b| b.0.clone())
    }

    /// The nearest point within reach where an item of this size and turn is clear, in the same
    /// room as `at` when it is in one.
    pub fn free_spot(&self, at: P, ft: &Foot, rot: f64) -> Option<P> {
        let room = self.rooms.iter().find(|a| a.contains(at));
        let mut rad = 0.1;
        while rad <= FREE_REACH + 1e-9 {
            let k = ((2.0 * std::f64::consts::PI * rad / 0.1).ceil() as usize).max(8);
            for i in 0..k {
                let a = i as f64 * 2.0 * std::f64::consts::PI / k as f64;
                let p = (at.0 + rad * a.cos(), at.1 + rad * a.sin());
                let r = rect(p, ft, rot);
                if room.is_none_or(|ar| r.iter().all(|c| ar.contains(*c))) && self.hit(&r).is_none()
                {
                    return Some((r3(p.0), r3(p.1)));
                }
            }
            rad += 0.1;
        }
        None
    }

    pub fn add(&mut self, label: String, r: [P; 4]) {
        self.boxes.push((label, r));
    }
}

/// A wall item over a door, or over a window when it stands at or above the sill: the opening.
/// The stretch of the wall axis a wall item covers: its plan box along the wall, turned with it.
pub fn span(along: f64, rot: f64, ft: &Foot) -> (f64, f64) {
    let c = rot.cos();
    let (a, b) = (along + ft.lo.0 * c, along + ft.hi.0 * c);
    (a.min(b), a.max(b))
}

pub fn opening_hit(m: &Model, wall: i64, (s0, s1): (f64, f64), z: f64) -> Option<String> {
    let Ok(mut st) = m
        .sql()
        .prepare("SELECT id, along, width, sill, kind FROM opening WHERE wall=?1")
    else {
        return None;
    };
    let Ok(rows) = st.query_map([wall], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, f64>(1)?,
            r.get::<_, f64>(2)?,
            r.get::<_, f64>(3)?,
            r.get::<_, String>(4)?,
        ))
    }) else {
        return None;
    };
    let hit = rows.filter_map(Result::ok).find(|(_, a, wd, sill, kind)| {
        let spans = s1 > a + TOUCH && s0 < a + wd - TOUCH;
        spans && (kind == "door" || z >= sill - 0.05)
    });
    hit.map(|(id, _, _, _, kind)| format!("the {kind} opening:{id} of wall:{wall}"))
}

/// What hangs on one wall already, and the items of the call put on it: plan box and world
/// heights, so two wall items clash only where they share both.
pub struct WallSlot {
    pub wall: Wall,
    bottom: f64,
    items: Vec<(String, [P; 4], f64, f64)>,
}

impl WallSlot {
    pub fn of(m: &Model, wall: i64) -> Option<WallSlot> {
        let w = wall_by_id(m, wall)?;
        let elev = m
            .level_list()
            .ok()
            .and_then(|l| l.into_iter().find(|x| x.0 == w.level).map(|x| x.2))
            .unwrap_or(0.0);
        let base: f64 = m
            .sql()
            .query_row("SELECT base_offset FROM wall WHERE id=?1", [wall], |r| {
                r.get(0)
            })
            .unwrap_or(0.0);
        let q = "SELECT c.id, q.x0, q.y0, q.x1, q.y1, q.z0, q.z1 FROM comp c JOIN comp_qty q ON q.comp=c.id WHERE c.host_wall=?1";
        let mut items = vec![];
        if let Ok(mut st) = m.sql().prepare(q) {
            let rows = st.query_map([wall], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, f64>(4)?,
                    r.get::<_, f64>(5)?,
                    r.get::<_, f64>(6)?,
                ))
            });
            if let Ok(rows) = rows {
                for (id, x0, y0, x1, y1, z0, z1) in rows.filter_map(Result::ok) {
                    items.push((
                        format!("comp:{id}"),
                        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
                        z0,
                        z1,
                    ));
                }
            }
        }
        Some(WallSlot {
            wall: w,
            bottom: elev + base,
            items,
        })
    }

    /// Plan box and world heights of an item at `along`, `off` left of the axis, turned `rot` from it.
    pub fn body(&self, along: f64, off: f64, rot: f64, z: f64, ft: &Foot) -> ([P; 4], f64, f64) {
        let (p, n, u) = (
            self.wall.at(along),
            self.wall.normal(along),
            self.wall.tangent(along),
        );
        let at = (p.0 + n.0 * off, p.1 + n.1 * off);
        let z0 = self.bottom + z;
        (rect(at, ft, u.1.atan2(u.0) + rot), z0 + ft.z.0, z0 + ft.z.1)
    }

    pub fn hit(&self, r: &[P; 4], z0: f64, z1: f64) -> Option<String> {
        self.items
            .iter()
            .find(|o| z0 < o.3 - TOUCH && o.2 < z1 - TOUCH && overlap(&o.1, r))
            .map(|o| o.0.clone())
    }

    /// The nearest point along the wall, on the same face, where the item is clear of the wall's
    /// items and openings, as a plan point to give as `at`.
    pub fn free_at(
        &self,
        m: &Model,
        along: f64,
        off: f64,
        rot: f64,
        z: f64,
        ft: &Foot,
    ) -> Option<P> {
        let l = self.wall.len();
        let half = ft.w() / 2.0;
        let mut d = 0.05;
        while d <= FREE_REACH + 1e-9 {
            for t in [along + d, along - d] {
                if t < half || t > l - half {
                    continue;
                }
                let (r, z0, z1) = self.body(t, off, rot, z, ft);
                if self.hit(&r, z0, z1).is_none()
                    && opening_hit(m, self.wall.id, span(t, rot, ft), z).is_none()
                {
                    let (p, n) = (self.wall.at(t), self.wall.normal(t));
                    let o = off + off.signum() * 0.05;
                    return Some((r3(p.0 + n.0 * o), r3(p.1 + n.1 * o)));
                }
            }
            d += 0.05;
        }
        None
    }

    pub fn add(&mut self, label: String, r: [P; 4], z0: f64, z1: f64) {
        self.items.push((label, r, z0, z1));
    }
}
