// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Finishes schedule: per room the floor, wall and ceiling finish and the areas they cover.
//! A finish comes from the room's own parameters (`FinishFloor`, `FinishWalls`,
//! `FinishCeiling`) when the project has them, else from a norm-pack assembly with
//! `"role": "finish"` naming the room kind, else from the room-kind rules of
//! `data/finishes.json`. The result carries which of the three decided.

use std::sync::OnceLock;

use ddc_geom::arc::ArcAxis;
use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, Tol, V2};
use serde_json::Value as J;

use crate::area_std::class_of;
use crate::checks::norm_pack::NormPack;
use crate::{Error, Model, PVal, ParamType};

/// Room parameters that set a finish by hand: (name, type, category).
pub const FINISH_PARAMS: [(&str, ParamType, &str); 3] = [
    ("FinishFloor", ParamType::Text, "room"),
    ("FinishWalls", ParamType::Text, "room"),
    ("FinishCeiling", ParamType::Text, "room"),
];

/// What decided the finishes of a room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishSource {
    /// The room's own parameters (the ones left empty follow the rules).
    Param,
    /// A finish assembly of the norm pack.
    Pack,
    /// The room-kind rules of the editor.
    Rule,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoomFinish {
    pub room: i64,
    pub level: i64,
    pub level_name: String,
    pub number: String,
    pub name: String,
    /// Finish ids (`tile`, `paint`, ...) or the free text of a parameter.
    pub floor: String,
    pub walls: String,
    pub ceiling: String,
    /// m2: the room's net area.
    pub floor_area: f64,
    /// m: the outline without its stretches along room separating lines.
    pub walls_perimeter: f64,
    /// m2: the room's sides up to its height or the roof, openings not deducted; niches and holes
    /// drawn in a wall's outline are.
    pub wall_area: f64,
    /// m2: the part of `wall_area` taken by openings; reveals are not counted.
    pub openings_area: f64,
    pub source: FinishSource,
}

type Triple = (String, String, String);

fn rules() -> &'static J {
    static R: OnceLock<J> = OnceLock::new();
    R.get_or_init(|| {
        serde_json::from_str(include_str!("../data/finishes.json")).expect("finishes.json is valid")
    })
}

fn triple(v: &J) -> Triple {
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    (s("floor"), s("walls"), s("ceiling"))
}

fn lists(v: &J, key: &str, what: &str) -> bool {
    match &v[key] {
        J::Array(a) => a.iter().any(|x| x.as_str() == Some(what)),
        J::String(s) => s == what,
        _ => false,
    }
}

/// Finishes of a room kind and use class by the rules, and the pack assembly when it has one.
fn rule_for(pack: &NormPack, kind: Option<&str>, class: &str) -> (Triple, FinishSource) {
    if let Some(k) = kind {
        if let Some(a) = pack
            .assemblies
            .iter()
            .find(|a| a["role"] == "finish" && lists(a, "room_kind", k))
        {
            return (triple(a), FinishSource::Pack);
        }
    }
    let rs = rules();
    let by = |key: &str, what: &str| {
        rs["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| lists(r, key, what))
    };
    let hit = kind
        .and_then(|k| by("kinds", k))
        .or_else(|| by("classes", class))
        .unwrap_or(&rs["default"]);
    (triple(hit), FinishSource::Rule)
}

fn outline_length(rings: &[Vec<(f64, f64)>]) -> f64 {
    let ring = |r: &Vec<(f64, f64)>| -> f64 {
        (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).map(|(a, b)| (b.0 - a.0).hypot(b.1 - a.1)).sum()
    };
    rings.iter().map(ring).sum()
}

/// Area of the upright faces of `body` that stand on the outline; a step of the roof inside the
/// room is none of its walls. Faces looking into the room count negative: where the body is made of
/// prisms side by side, the two faces between them cancel. `open`: edges of the outline with no wall.
pub(crate) fn side_area(body: &Mesh, rings: &[Vec<(f64, f64)>], open: &[(V2, V2)]) -> f64 {
    // edges with the room on their left: the outline counter-clockwise, holes clockwise
    let mut edges: Vec<(V2, V2)> = vec![];
    for (k, r) in rings.iter().enumerate() {
        let pairs = || (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).map(|(a, b)| (v2(a.0, a.1), v2(b.0, b.1)));
        let twice: f64 = pairs().map(|(a, b)| (a - v2(r[0].0, r[0].1)).cross(b - a)).sum();
        let left = (twice > 0.0) == (k == 0);
        let walled = pairs().filter(|e| !open.contains(e));
        edges.extend(walled.map(|(a, b)| if left { (a, b - a) } else { (b, a - b) }));
    }
    let away = |p: V2, (a, d): (V2, V2)| {
        let t = ((p - a).dot(d) / d.dot(d).max(1e-300)).clamp(0.0, 1.0);
        (p - a - d * t).len()
    };
    let mut sum = 0.0;
    for t in &body.triangles {
        let [a, b, c] = t.map(|i| body.positions[i as usize]);
        let n = (b - a).cross(c - a);
        if n.z.abs() > 1e-6 * n.len() {
            continue;
        }
        let mid = v2((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
        let near = edges.iter().map(|&e| (away(mid, e), e.1)).min_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((_, d)) = near.filter(|e| e.0 < 1e-4) {
            sum += v2(n.x, n.y).dot(v2(d.y, -d.x)) / d.len().max(1e-300) / 2.0;
        }
    }
    sum
}

fn seg_dist(p: V2, a: V2, b: V2) -> f64 {
    let d = b - a;
    (p - a - d * ((p - a).dot(d) / d.dot(d).max(1e-300)).clamp(0.0, 1.0)).len()
}

/// The edges of `rings` that run along a separating line with no wall or column there.
fn open_edges(rings: &[Vec<(f64, f64)>], lines: &[(V2, V2)], solid: &[Vec<V2>]) -> Vec<(V2, V2)> {
    const ON: f64 = 1e-4;
    let in_solid = |m: V2| {
        solid.iter().any(|p| {
            ddc_geom::predicates::point_in_ring(m, p) >= 0 || (0..p.len()).any(|i| seg_dist(m, p[i], p[(i + 1) % p.len()]) < ON)
        })
    };
    let mut out = vec![];
    for r in rings {
        for i in 0..r.len() {
            let (p, q) = (r[i], r[(i + 1) % r.len()]);
            let (p, q) = (v2(p.0, p.1), v2(q.0, q.1));
            let m = (p + q) * 0.5;
            if lines.iter().any(|l| [p, q, m].iter().all(|x| seg_dist(*x, l.0, l.1) < ON)) && !in_solid(m) {
                out.push((p, q));
            }
        }
    }
    out
}

/// (wall, axis ends, bulge, base height, openings) of the walls with openings between two heights.
type Holed = (i64, V2, V2, f64, f64, Vec<ddc_geom::layered::Opening>);

fn holed_walls(db: &rusqlite::Connection, low: f64, high: f64) -> Result<Vec<Holed>, Error> {
    let mut st = db.prepare_cached(
        "SELECT w.id, w.ax, w.ay, w.bx, w.by, w.bulge, l.elevation + w.base_offset \
         FROM wall w JOIN level l ON l.id=w.level \
         WHERE l.elevation + w.base_offset < ?2 \
         AND (l.elevation + w.base_offset + w.height > ?1 OR w.top_profile IS NOT NULL) \
         AND EXISTS(SELECT 1 FROM opening o WHERE o.wall=w.id)",
    )?;
    let walls = st
        .query_map([low, high], |r| {
            let p = |k: usize| Ok::<_, rusqlite::Error>(v2(r.get(k)?, r.get(k + 1)?));
            Ok((r.get::<_, i64>(0)?, p(1)?, p(3)?, r.get::<_, f64>(5)?, r.get::<_, f64>(6)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    walls
        .into_iter()
        .map(|(id, a, b, bulge, base)| -> Result<Holed, Error> {
            let holes = crate::walls::wall_openings(db, id)?.into_iter().map(|o| o.1).collect();
            Ok((id, a, b, bulge, base, holes))
        })
        .collect()
}

/// m2 of openings in the wall faces that `rings` run along, between the floor at `floor` and
/// `height` above it. `feet`: whose footprint each stretch of the outline lies on.
fn openings_area(
    walls: &[Holed],
    floor: f64,
    rings: &[Vec<(f64, f64)>],
    height: f64,
    feet: &[(i64, Vec<V2>)],
) -> f64 {
    let mut sum = 0.0;
    for &(wall, a, b, bulge, base, ref holes) in walls {
        let arc = ArcAxis::new(a, b, bulge, Tol::default()).ok();
        let own: Vec<&Vec<V2>> = feet.iter().filter(|f| f.0 == wall).map(|f| &f.1).collect();
        // the outline is cut from the footprints, so a face of this wall lies on one of them
        let on = |x: V2| move |p: &Vec<V2>| (0..p.len()).any(|i| seg_dist(x, p[i], p[(i + 1) % p.len()]) < 1e-4);
        for o in holes {
            let high = (base + o.sill + o.height).min(floor + height) - (base + o.sill).max(floor);
            if high <= 0.0 {
                continue;
            }
            // in a curved wall the sides of the hole are square to the chord at its middle
            let (p0, p1) = arc.map_or((a, b), |x| x.opening_axis(o.along, o.width));
            let d = (p1 - p0) * (1.0 / (p1 - p0).len().max(1e-300));
            for r in rings {
                for i in 0..r.len() {
                    let (p, q) = (r[i], r[(i + 1) % r.len()]);
                    let (p, q) = (v2(p.0, p.1), v2(q.0, q.1));
                    let len = (q - p).len();
                    let m = (p + q) * 0.5;
                    if !own.iter().any(|f| on(p)(f) && on(q)(f) && on(m)(f)) {
                        continue;
                    }
                    if let Some(x) = arc {
                        // the far side of a circle lies behind the same chord
                        if (x.param_of((p + q) * 0.5) - o.along - o.width / 2.0).abs() > o.width / 2.0 + len {
                            continue;
                        }
                    }
                    let (s, t) = ((p - p0).dot(d), (q - p0).dot(d));
                    let (lo, hi) = (s.min(t), s.max(t));
                    let over = hi.min(o.along + o.width) - lo.max(o.along);
                    // an edge across the wall (its end cap) is no face
                    if over > 0.0 && hi - lo > len / 2.0 && len > 1e-9 {
                        sum += len * over / (hi - lo) * high;
                    }
                }
            }
        }
    }
    sum
}

impl Model {
    /// Finishes of one storey by the project's pack, else generic; empty when the rules cannot be read.
    pub fn project_room_finishes(&self, level: i64) -> Result<Vec<RoomFinish>, Error> {
        let set = crate::checks::norm_pack::PackSet::shipped();
        let stored = self.norm_locale().map(|l| l.pack).unwrap_or_default();
        let id = if set.has(&stored) { stored } else { "generic".to_string() };
        let Ok(pack) = set.resolve(&id) else { return Ok(vec![]) };
        self.room_finishes_at(&pack, Some(level))
    }

    /// Floor finish of each room of a storey for its tag: by the project's pack, else generic.
    /// Empty when the rules cannot be read; a tag then carries no finish.
    pub(crate) fn plan_room_finishes(&self, level: i64) -> std::collections::BTreeMap<i64, String> {
        let set = crate::checks::norm_pack::PackSet::shipped();
        let stored = self.norm_locale().map(|l| l.pack).unwrap_or_default();
        let id = if set.has(&stored) { stored } else { "generic".to_string() };
        let Ok(pack) = set.resolve(&id) else { return Default::default() };
        self.finish_rows(&pack, Some(level), false)
            .unwrap_or_default()
            .into_iter()
            .filter(|f| !f.floor.is_empty())
            .map(|f| (f.room, f.floor))
            .collect()
    }

    /// Adds the missing finish parameters in one undoable step; returns how many were added.
    pub fn ensure_finish_params(&mut self) -> Result<usize, Error> {
        let mut specs = vec![];
        for (name, ptype, cat) in FINISH_PARAMS {
            if self.param_by_name(name)?.is_none() {
                specs.push(crate::ParamSpec {
                    name: name.to_string(),
                    ptype,
                    per_type: false,
                    unit: String::new(),
                    group: "Finishes".to_string(),
                    guid: None,
                    categories: vec![cat.to_string()],
                });
            }
        }
        if specs.is_empty() {
            return Ok(0);
        }
        Ok(self.add_params(&specs)?.len())
    }

    /// Finish of every room with a closed outline, by storey then room.
    pub fn room_finishes(&self, pack: &NormPack) -> Result<Vec<RoomFinish>, Error> {
        self.room_finishes_at(pack, None)
    }

    /// As `room_finishes`, for one storey when `only` is set.
    pub fn room_finishes_at(
        &self,
        pack: &NormPack,
        only: Option<i64>,
    ) -> Result<Vec<RoomFinish>, Error> {
        self.finish_rows(pack, only, true)
    }

    /// m2 cut out of the room's sides up to `height` by the outlines of its walls; `floor` and
    /// `room` (its own height) pick the walls of other levels that stand beside it.
    fn void_face_area(
        &self,
        level: i64,
        rings: &[Vec<(f64, f64)>],
        floor: f64,
        room: f64,
        height: f64,
    ) -> Result<f64, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT w.id, w.ax, w.ay, w.bx, w.by, w.offset0, l.elevation + w.base_offset - ?2, \
             (SELECT total(thickness) FROM wall_type_layer t WHERE t.wtype = w.wtype) \
             FROM wall w JOIN wall_profile p ON p.wall = w.id JOIN level l ON l.id = w.level \
             WHERE w.level = ?1 OR (l.elevation + w.base_offset < ?2 + ?3 - 1e-6 \
             AND (l.elevation + w.base_offset + w.height > ?2 + 1e-6 OR w.top_profile IS NOT NULL)) ORDER BY w.id",
        )?;
        type Row = (i64, f64, f64, f64, f64, Option<f64>, f64, f64);
        let walls: Vec<Row> = st
            .query_map(rusqlite::params![level, floor, room], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))
            })?
            .collect::<Result<_, _>>()?;
        let mut sum = 0.0;
        for (id, ax, ay, bx, by, off, base, t) in walls {
            let voids = self.wall_voids(id)?.0;
            let (a, run) = (v2(ax, ay), v2(bx - ax, by - ay));
            let len = run.len();
            if voids.is_empty() || len < 1e-9 {
                continue;
            }
            let (dir, off) = (run * (1.0 / len), off.unwrap_or(-t / 2.0));
            let n = v2(-dir.y, dir.x);
            for ring in rings {
                for i in 0..ring.len() {
                    let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
                    let (p, q) = (v2(p.0, p.1) - a, v2(q.0, q.1) - a);
                    // a side of the room on this wall: along it, within its thickness
                    let y = p.dot(n);
                    if (q.dot(n) - y).abs() > 1e-4 || y < off - 1e-4 || y > off + t + 1e-4 {
                        continue;
                    }
                    let (u0, u1) = (p.dot(dir).min(q.dot(dir)).max(0.0), p.dot(dir).max(q.dot(dir)).min(len));
                    if u1 - u0 < 1e-9 {
                        continue;
                    }
                    let side = [v2(u0, -base), v2(u1, -base), v2(u1, height - base), v2(u0, height - base)];
                    for void in &voids {
                        let void: Vec<_> = void.iter().map(|q| v2(q.0, q.1)).collect();
                        sum += ddc_geom::poly::area(&ddc_geom::poly::clip_convex(&void, &side)).abs();
                    }
                }
            }
        }
        Ok(sum)
    }

    /// Without `roofs` the wall areas are those of full-height rooms: a plan tag shows none.
    fn finish_rows(&self, pack: &NormPack, only: Option<i64>, roofs: bool) -> Result<Vec<RoomFinish>, Error> {
        let defs: Vec<_> = FINISH_PARAMS
            .iter()
            .map(|(n, ..)| self.param_by_name(n))
            .collect::<Result<_, _>>()?;
        let purpose = self.param_by_name("Purpose")?;
        let text = |d: &Option<crate::ParamDef>, id: i64| -> Result<Option<String>, Error> {
            Ok(match d {
                Some(d) => match self.param_value_of(d, "room", id)? {
                    Some(PVal::Text(t)) if !t.trim().is_empty() => Some(t.trim().to_string()),
                    _ => None,
                },
                None => None,
            })
        };
        // the tags of a plan follow the option the plan shows, the schedule the primary ones
        let off = if roofs { self.not_counted()? } else { Default::default() };
        let mut out = vec![];
        for (level, level_name, elevation) in self.level_list()? {
            if only.is_some_and(|o| o != level) {
                continue;
            }
            let mut st = self.db.prepare(
                "SELECT r.id, r.number, r.name, r.height FROM room r JOIN room_qty q ON q.room=r.id \
                 WHERE r.level=?1 ORDER BY r.id",
            )?;
            let rows: Vec<(i64, String, String, f64)> = st
                .query_map([level], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)))?
                .collect::<Result<_, _>>()?;
            let under = if roofs { self.room_bodies(level)? } else { Default::default() };
            // a plan tag shows no wall figure: neither lines nor openings are read for it
            let walled = roofs && !rows.is_empty();
            let top = rows.iter().map(|r| r.3).fold(0.0, f64::max);
            let (mut lines, mut solid, mut feet, mut holed) = (vec![], vec![], vec![], vec![]);
            if walled {
                let mut st = self.db.prepare_cached("SELECT ax,ay,bx,by FROM room_sep WHERE level=?1")?;
                let v = st.query_map([level], |r| Ok((v2(r.get(0)?, r.get(1)?), v2(r.get(2)?, r.get(3)?))))?;
                lines = v.collect::<Result<Vec<_>, _>>()?;
                holed = holed_walls(&self.db, elevation, elevation + top)?;
                if !holed.is_empty() {
                    feet = crate::walls::room_wall_rings(&self.db, level, elevation, top)?;
                }
            }
            // a line drawn along a wall face still has the wall behind it
            if !lines.is_empty() {
                solid = crate::walls::room_wall_polys(&self.db, level, elevation)?;
                solid.extend(crate::structure::room_columns(&self.db, elevation + crate::walls::ROOM_CUT)?);
            }
            for (id, number, name, height) in rows.into_iter().filter(|r| !crate::left_out(&off, "room", r.0)) {
                let Some(q) = self.room_quantities(id)? else { continue };
                let p = text(&purpose, id)?;
                let kind = p
                    .as_deref()
                    .and_then(|p| pack.purpose.get(p).map(String::as_str))
                    .or_else(|| pack.kind_of_name(&name));
                let class = class_of(pack, p.as_deref(), &name);
                let ((f, w, c), mut source) = rule_for(pack, kind, &class);
                let mine = [text(&defs[0], id)?, text(&defs[1], id)?, text(&defs[2], id)?];
                if mine.iter().any(Option::is_some) {
                    source = FinishSource::Param;
                }
                let [mf, mw, mc] = mine;
                let open = open_edges(&q.rings, &lines, &solid);
                let open_len: f64 = open.iter().map(|e| (e.1 - e.0).len()).sum();
                let walls_perimeter = (q.perimeter - open_len).max(0.0);
                let wall_area = (match under.get(&id) {
                    None => walls_perimeter * height,
                    // by the room's own perimeter: true arcs, and none for a second room of the region
                    Some(Some(b)) if q.perimeter > 0.0 => {
                        side_area(b, &q.rings, &open) * q.perimeter / outline_length(&q.rings).max(1e-300)
                    }
                    Some(_) => 0.0,
                } - self.void_face_area(level, &q.rings, elevation, height, under.get(&id).map_or(height, |_| 1e4))?)
                .max(0.0);
                out.push(RoomFinish {
                    room: id,
                    level,
                    level_name: level_name.clone(),
                    number,
                    name,
                    floor: mf.unwrap_or(f),
                    walls: mw.unwrap_or(w),
                    ceiling: mc.unwrap_or(c),
                    floor_area: q.area,
                    wall_area,
                    walls_perimeter,
                    openings_area: openings_area(&holed, elevation, &q.rings, height, &feet).min(wall_area),
                    source,
                });
            }
        }
        Ok(out)
    }
}
