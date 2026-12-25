// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edge details that follow from a roof and the walls around it and are not stored: copings on
//! parapets, gutters, rain heads and downpipes. Every view takes them from here.

use std::collections::HashMap;

use ddc_geom::arc::ArcAxis;
use ddc_geom::detail::drain::{stands, Body, Edge, Hole, Site};
use ddc_geom::detail::rules::DetailRules;
use ddc_geom::detail::{roof, Detail, Lod, Mat};
use ddc_geom::mesh::Mesh;
use ddc_geom::roof::{LineKind, Roof};
use ddc_geom::{v2, v3, V2, V3};
use rusqlite::Connection;

use crate::Model;

/// A straight wall in plan with its absolute base and top and its thickness. A wall trimmed by a
/// roof, or with a top that is not level, has no `top`: it is never a parapet.
#[derive(Clone, Copy, Debug)]
struct WallLine {
    a: V2,
    b: V2,
    base: f64,
    top: f64,
    t: f64,
    /// Offset of the right face from the axis.
    right: f64,
    /// The highest point of the body, whatever shape its top has.
    reach: f64,
    /// A curtain wall: never a parapet, and a downpipe keeps off it.
    glass: bool,
    /// A chord of a curved wall: never a parapet.
    chord: bool,
}

impl WallLine {
    fn body(&self) -> Body {
        Body { a: self.a, b: self.b, right: self.right, left: self.right + self.t, z0: self.base, z1: self.reach }
    }
}

/// The bodies of the walls with their corners: two walls that end in one point fill it out to the
/// outer faces of each other.
fn bodies(walls: &[WallLine]) -> Vec<Body> {
    let past = |i: usize, p: V2, d: V2| {
        let ends = |o: &WallLine| (o.a - p).len() < 1e-3 || (o.b - p).len() < 1e-3;
        let met = walls.iter().enumerate().filter(|(k, o)| *k != i && ends(o) && o.base < walls[i].reach && o.reach > walls[i].base);
        met.map(|(_, o)| {
            let u = (o.b - o.a) * (1.0 / (o.b - o.a).len().max(1e-9));
            let across = v2(-u.y, u.x).dot(d);
            // walls nearly in line have no corner to fill
            if across.abs() < 0.3 { 0.0 } else { (o.right / across).max((o.right + o.t) / across) }
        })
        .fold(0.0, f64::max)
    };
    let whole = |(i, w): (usize, &WallLine)| {
        let d = (w.b - w.a) * (1.0 / (w.b - w.a).len().max(1e-9));
        Body { a: w.a - d * past(i, w.a, -d), b: w.b + d * past(i, w.b, d), ..w.body() }
    };
    walls.iter().enumerate().map(whole).collect()
}

/// Doors and windows of a wall: id of the wall, along, width, sill, height.
type Openings = HashMap<i64, Vec<[f64; 4]>>;

fn openings(db: &Connection) -> Openings {
    let mut out = Openings::new();
    let rows: Vec<(i64, [f64; 4])> = db
        .prepare("SELECT wall, along, width, sill, height FROM opening ORDER BY id")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])))?.collect())
        .unwrap_or_default();
    for (w, o) in rows {
        out.entry(w).or_default().push(o);
    }
    out
}

/// The walls in plan, an arc as its chords, and their openings from jamb to jamb.
fn walls(db: &Connection) -> (Vec<WallLine>, Vec<Hole>) {
    type Row = (i64, [f64; 7], f64, Option<String>, bool, Option<f64>);
    let sql = "SELECT w.id, w.ax, w.ay, w.bx, w.by, COALESCE(w.bulge, 0), l.elevation + w.base_offset, w.height, \
               COALESCE((SELECT SUM(thickness) FROM wall_type_layer t WHERE t.wtype=w.wtype), 0.2), \
               w.top_profile, COALESCE(w.top_auto=1, 0) OR w.top_roof IS NOT NULL, w.offset0 \
               FROM wall w JOIN level l ON l.id=w.level";
    let rows: Vec<Row> = db
        .prepare(sql)
        .and_then(|mut st| {
            st.query_map([], |r| {
                let n = [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?];
                Ok((r.get(0)?, n, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?))
            })?
            .collect()
        })
        .unwrap_or_default();
    let doors = openings(db);
    let (mut out, mut holes) = (vec![], vec![]);
    for (id, [ax, ay, bx, by, bulge, base, height], t, profile, by_roof, offset0) in rows {
        let (a, b) = (v2(ax, ay), v2(bx, by));
        let profile = profile.and_then(|p| crate::walls::parse_top_profile(&p)).filter(|p| !p.is_empty());
        let top = match &profile {
            None => height,
            Some(p) if !by_roof && p.iter().all(|q| (q.1 - p[0].1).abs() < 1e-6) => p[0].1,
            Some(_) => f64::NEG_INFINITY,
        };
        let reach = profile.map_or(height, |p| p.iter().map(|q| q.1).fold(f64::NEG_INFINITY, f64::max));
        let line = WallLine {
            a,
            b,
            base,
            top: base + top,
            t,
            right: crate::walls::wall_offset0_or_centred(offset0, t),
            reach: base + reach,
            glass: false,
            chord: false,
        };
        let arc = arc(a, b, bulge);
        let len = (b - a).len();
        let at = |s: f64| match &arc {
            Some(x) => x.point_at(s),
            None => a + (b - a) * (s / len.max(1e-9)),
        };
        for [along, width, sill, h] in doors.get(&id).into_iter().flatten() {
            holes.push(Hole { a: at(*along), b: at(along + width), z0: base + sill, z1: base + sill + h });
        }
        match &arc {
            Some(x) => out.extend(chords(x).windows(2).map(|p| WallLine { a: p[0], b: p[1], chord: true, ..line })),
            None => out.push(line),
        }
    }
    (out, holes)
}

fn arc(a: V2, b: V2, bulge: f64) -> Option<ArcAxis> {
    (bulge != 0.0).then(|| ArcAxis::new(a, b, bulge, ddc_geom::math::Tol::default()).ok()).flatten()
}

fn chords(x: &ArcAxis) -> Vec<V2> {
    (0..=16).map(|i| x.point_at(x.length() * i as f64 / 16.0)).collect()
}

/// Curtain walls as lines in plan, an arc as its chords.
fn glazing(db: &Connection) -> Vec<WallLine> {
    let sql = "SELECT c.ax, c.ay, c.bx, c.by, c.bulge, l.elevation + c.base_offset, c.height \
               FROM curtain_wall c JOIN level l ON l.id=c.level";
    let rows: Vec<[f64; 7]> = db
        .prepare(sql)
        .and_then(|mut st| {
            st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?]))?.collect()
        })
        .unwrap_or_default();
    let mut out = vec![];
    for [ax, ay, bx, by, bulge, base, h] in rows {
        let (a, b) = (v2(ax, ay), v2(bx, by));
        let arc = arc(a, b, bulge);
        let pts = arc.as_ref().map_or_else(|| vec![a, b], chords);
        let top = base + h;
        out.extend(pts.windows(2).map(|p| WallLine { a: p[0], b: p[1], base, top, t: 0.2, right: -0.1, reach: top, glass: true, chord: arc.is_some() }));
    }
    out
}

/// A straight curtain wall but for its ends: a pipe that has to stand on glass stands at a corner.
fn pane(w: &WallLine) -> Option<Hole> {
    let (l, end) = ((w.b - w.a).len(), 0.35);
    let d = (w.b - w.a) * (1.0 / l.max(1e-9));
    (w.glass && !w.chord && l > 2.0 * end + 0.1).then(|| Hole { a: w.a + d * end, b: w.b - d * end, z0: w.base, z1: w.top })
}

/// Finished ground: the lowest level at or above zero.
fn ground(db: &Connection) -> f64 {
    db.query_row("SELECT MIN(elevation) FROM level WHERE elevation > -0.01", [], |r| r.get::<_, Option<f64>>(0))
        .ok()
        .flatten()
        .unwrap_or(0.0)
}

fn seg_dist(p: V2, a: V2, b: V2) -> f64 {
    let ab = b - a;
    let t = if ab.dot(ab) < 1e-12 { 0.0 } else { ((p - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0) };
    (p - (a + ab * t)).len()
}

/// Edge details of one roof from its outline lines (absolute z), the walls and the ground:
/// copings on the parapets around it, rain heads and downpipes through them; gutters and
/// downpipes on the eaves of a roof without parapets. `under(p)`: the roof covers the point `p`.
/// `low` as in [`Site`].
#[allow(clippy::too_many_arguments)]
fn edges_of(lines: &[(V3, V3, LineKind)], overhang: f64, walls: &[WallLine], holes: &[Hole], taken: &mut [bool], under: &dyn Fn(V2) -> bool, low: &dyn Fn(V2, f64) -> f64, r: &DetailRules, lod: Lod) -> Detail {
    let mut d = Detail::default();
    if lines.is_empty() {
        return d;
    }
    let h = |p: V3| v2(p.x, p.y);
    let n = (2 * lines.len()) as f64;
    let c = lines.iter().fold(v2(0.0, 0.0), |s, l| s + h(l.0) + h(l.1)) * (1.0 / n);
    let top = lines.iter().map(|l| l.0.z.max(l.1.z)).fold(f64::MIN, f64::max);
    let outward = |a: V2, b: V2| {
        let dir = (b - a) * (1.0 / (b - a).len().max(1e-12));
        let (nn, mid) = (v2(dir.y, -dir.x), (a + b) * 0.5);
        // the open side of the edge; the centre decides only where both sides are alike
        let right = match (under(mid + nn * 0.01), under(mid - nn * 0.01)) {
            (true, false) if n < 0.0 => false,
            (false, true) if n < 0.0 => true,
            _ => nn.dot(mid - c) >= 0.0,
        };
        if right { nn } else { -nn }
    };
    let outline: Vec<(V2, V2)> = lines
        .iter()
        .filter(|l| matches!(l.2, LineKind::Eave | LineKind::Rake))
        .map(|l| (h(l.0), h(l.1)))
        .collect();
    // a parapet stands beside the outline: its outer side is that of the outline next to it
    let outer = |w: &WallLine| {
        let (mid, d) = ((w.a + w.b) * 0.5, (w.b - w.a) * (1.0 / (w.b - w.a).len().max(1e-12)));
        let along = outline.iter().filter(|(a, b)| (*b - *a).cross(d).abs() < 0.1 * (*b - *a).len());
        let next = along.min_by(|p, q| seg_dist(mid, p.0, p.1).total_cmp(&seg_dist(mid, q.0, q.1)));
        next.map_or_else(|| outward(w.a, w.b), |(a, b)| outward(*a, *b))
    };
    // a parapet: a wall along the outline that starts below the roof and stands above it
    let mut parapets: Vec<WallLine> = vec![];
    for (i, w) in walls.iter().enumerate() {
        if w.glass || w.chord || taken[i] || w.top < top + 0.15 || w.top > top + 3.0 || w.base > top - 0.5 || (w.b - w.a).len() < 0.05 {
            continue;
        }
        let near = |p: V2| outline.iter().any(|(a, b)| seg_dist(p, *a, *b) <= w.t / 2.0 + overhang + 0.05);
        if near(w.a) && near(w.b) {
            taken[i] = true;
            parapets.push(*w);
        }
    }
    for w in &parapets {
        roof::coping(&mut d, w.a, w.b, w.top, w.t, r.coping_overhang, -outer(w), lod);
    }
    // only what is near this roof can be in the way of its pipes
    let (lo, hi) = lines.iter().flat_map(|l| [h(l.0), h(l.1)]).fold((c, c), |(s, t), p| (v2(s.x.min(p.x), s.y.min(p.y)), v2(t.x.max(p.x), t.y.max(p.y))));
    let near = |a: V2, b: V2| a.x.min(b.x) < hi.x + 2.0 && a.x.max(b.x) > lo.x - 2.0 && a.y.min(b.y) < hi.y + 2.0 && a.y.max(b.y) > lo.y - 2.0;
    let bodies = bodies(&walls.iter().filter(|w| near(w.a, w.b)).copied().collect::<Vec<_>>());
    let mut shut: Vec<Hole> = holes.iter().filter(|o| near(o.a, o.b)).copied().collect();
    shut.extend(walls.iter().filter(|w| near(w.a, w.b)).filter_map(pane));
    let site = Site { bodies: &bodies, holes: &shut, low };
    if !parapets.is_empty() {
        // the outlets run through the parapet just above the roof surface
        let z = top + 0.1;
        let at = |p: V2| v3(p.x, p.y, z - 0.25);
        let edges: Vec<Edge> = parapets.iter().map(|w| Edge { a: at(w.a), b: at(w.b), out: outer(w), inset: 0.0 }).collect();
        for s in stands(&edges, r.downpipe_spacing, &site) {
            let (o, w) = (edges[s.edge].out, &parapets[s.edge]);
            let face = h(s.p) + o * face_of(w, o);
            roof::rain_head(&mut d, face, o, z, lod);
            let at = face + o * (roof::PIPE_OFF + roof::PIPE_R);
            roof::downpipe(&mut d, v3(at.x, at.y, s.p.z), s.face, o, s.foot, lod);
        }
    } else {
        let eaves: Vec<(V3, V3, V2)> = lines
            .iter()
            .filter(|l| l.2 == LineKind::Eave)
            .map(|l| (l.0, l.1, outward(h(l.0), h(l.1))))
            .collect();
        let drop = v3(0.0, 0.0, -0.03);
        for (a, b, o) in &eaves {
            roof::gutter(&mut d, *a + drop, *b + drop, *o, lod);
        }
        // the pipes go down solid walls; only a roof glazed all round has them on the glass
        let glazed = |a: V3, b: V3, o: V2| {
            [0.25, 0.5, 0.75].iter().any(|t| {
                let p = h(a) + (h(b) - h(a)) * *t - o * overhang;
                walls.iter().any(|w| w.glass && w.base < a.z.max(b.z) && seg_dist(p, w.a, w.b) < 0.3)
            })
        };
        let all = eaves.iter().all(|(a, b, o)| glazed(*a, *b, *o));
        let edges: Vec<Edge> = eaves
            .iter()
            .filter(|(a, b, o)| all || !glazed(*a, *b, *o))
            .map(|(a, b, o)| Edge { a: *a + drop, b: *b + drop, out: *o, inset: overhang })
            .collect();
        for s in stands(&edges, r.downpipe_spacing, &site) {
            let o = edges[s.edge].out;
            let outlet = h(s.p) + o * roof::GUTTER_R;
            roof::downpipe(&mut d, v3(outlet.x, outlet.y, s.p.z - roof::GUTTER_R), s.face, o, s.foot, lod);
        }
    }
    d
}

/// Distance of the wall's face on the side `o` from its axis.
fn face_of(w: &WallLine, o: V2) -> f64 {
    let d = w.b - w.a;
    let left = v2(-d.y, d.x);
    if left.dot(o) >= 0.0 {
        w.right + w.t
    } else {
        -w.right
    }
}

/// The rule values of the project the model was last made from, as the 3D view takes them.
fn rules(db: &Connection) -> DetailRules {
    let rows: Vec<(String, Option<String>)> = db
        .prepare("SELECT key, CAST(value AS TEXT) FROM prop WHERE kind='gen_project' AND ref=0 AND key LIKE '%|spec'")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .unwrap_or_default();
    let number = |k: &str| k.trim_end_matches("|spec").trim_start_matches('P').parse::<u64>().unwrap_or(0);
    let last = rows.into_iter().max_by_key(|r| number(&r.0)).and_then(|r| serde_json::from_str::<serde_json::Value>(&r.1?).ok());
    let of = last.map(|v| v["input"]["rules"].clone()).unwrap_or_default();
    DetailRules::from_lookup(|id| of[id].as_f64().or_else(|| of[id]["value"].as_f64()))
}

/// The extent of a roof in plan.
fn extent(g: &Roof) -> (V2, V2) {
    let none = (v2(f64::INFINITY, f64::INFINITY), v2(f64::NEG_INFINITY, f64::NEG_INFINITY));
    g.faces.iter().flat_map(|f| &f.pts).fold(none, |(s, t), p| (v2(s.x.min(p.x), s.y.min(p.y)), v2(t.x.max(p.x), t.y.max(p.y))))
}

impl Model {
    /// Gutters, rain heads and downpipes of every roof, one body for each roof.
    pub(crate) fn roof_drains(&self) -> Vec<(i64, Mesh)> {
        let levels: Vec<i64> = self
            .db
            .prepare("SELECT DISTINCT level FROM roof ORDER BY level")
            .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default();
        if levels.is_empty() {
            return vec![];
        }
        let r = rules(&self.db);
        let all = self.edge_details(&levels, &r, Lod::Medium);
        all.into_iter().filter_map(|(id, d)| Some((id, d.parts.into_iter().find(|p| p.0 == Mat::Metal)?.1))).collect()
    }

    /// Edge details of the level's roofs, absolute: copings, gutters, rain heads and downpipes.
    pub fn roof_edge_details(&self, level: i64, r: &DetailRules, lod: Lod) -> Vec<(i64, Detail)> {
        self.edge_details(&[level], r, lod)
    }

    fn edge_details(&self, levels: &[i64], r: &DetailRules, lod: Lod) -> Vec<(i64, Detail)> {
        let roofs: Vec<(i64, i64)> = self
            .db
            .prepare("SELECT id, level FROM roof ORDER BY id")
            .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .unwrap_or_default();
        if roofs.iter().all(|q| !levels.contains(&q.1)) {
            return vec![];
        }
        let shapes: Vec<(i64, i64, Roof)> = roofs.into_iter().filter_map(|(id, lv)| Some((id, lv, self.roof_geometry(id).ok()?))).collect();
        let ((mut walls, holes), ground) = (walls(&self.db), ground(&self.db));
        walls.extend(glazing(&self.db));
        let boxes: Vec<(V2, V2)> = shapes.iter().map(|s| extent(&s.2)).collect();
        let mut out = vec![];
        for level in levels {
            let mut taken = vec![false; walls.len()];
            for (k, (id, _, g)) in shapes.iter().enumerate().filter(|s| s.1 .1 == *level) {
                let Ok(spec) = self.roof(*id) else { continue };
                let (lo, hi) = boxes[k];
                let meets = |b: &(V2, V2)| b.0.x < hi.x + 2.0 && b.1.x > lo.x - 2.0 && b.0.y < hi.y + 2.0 && b.1.y > lo.y - 2.0;
                let others: Vec<&Roof> = (0..shapes.len()).filter(|&i| i != k && meets(&boxes[i])).map(|i| &shapes[i].2).collect();
                let plans: Vec<Vec<V2>> = g.faces.iter().map(|f| f.pts.iter().map(|q| v2(q.x, q.y)).collect()).collect();
                let under = |p: V2| plans.iter().any(|f| ddc_geom::predicates::point_in_ring(p, f) > 0);
                // a pipe over a lower roof ends on it
                let low = |p: V2, z: f64| others.iter().filter_map(|s| s.surface_at(p)).filter(|s| *s < z).fold(ground, f64::max);
                out.push((*id, edges_of(&g.edges(), spec.overhang, &walls, &holes, &mut taken, &under, &low, r, lod)));
            }
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn ring(w: f64, d: f64, z: f64) -> Vec<(V3, V3, LineKind)> {
        let p = [v3(0.0, 0.0, z), v3(w, 0.0, z), v3(w, d, z), v3(0.0, d, z)];
        (0..4).map(|i| (p[i], p[(i + 1) % 4], LineKind::Eave)).collect()
    }

    fn copings(d: &Detail) -> u32 {
        d.parts.iter().filter(|p| p.0 == Mat::Stone).map(|p| p.1.face_of.last().map_or(0, |f| f + 1)).sum()
    }

    fn wall(a: V2, b: V2, base: f64, top: f64) -> WallLine {
        WallLine { a, b, base, top, t: 0.3, right: -0.15, reach: top, glass: false, chord: false }
    }

    fn box_walls(base: f64, top: f64) -> Vec<WallLine> {
        let p = [v2(0.0, 0.0), v2(20.0, 0.0), v2(20.0, 10.0), v2(0.0, 10.0)];
        (0..4).map(|i| wall(p[i], p[(i + 1) % 4], base, top)).collect()
    }

    #[test]
    fn a_flat_roof_behind_parapets_gets_copings_rain_heads_and_downpipes() {
        let r = DetailRules::default();
        let mut walls = box_walls(6.0, 9.9);
        // an inner wall under the roof and a tower wall standing on it stay bare
        walls.push(wall(v2(10.0, 0.0), v2(10.0, 10.0), 6.0, 9.0));
        walls.push(wall(v2(0.0, 0.0), v2(5.0, 0.0), 9.3, 12.0));
        let mut taken = vec![false; walls.len()];
        for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
            taken.iter_mut().for_each(|t| *t = false);
            let e = edges_of(&ring(20.0, 10.0, 9.3), 0.0, &walls, &[], &mut taken, &|_| false, &|_, _| 0.0, &r, lod);
            assert_eq!(copings(&e), 4, "{lod:?}");
            assert!(e.is_closed());
            let metal = e.parts.iter().find(|p| p.0 == Mat::Metal).unwrap();
            let (lo, hi) = (metal.1.positions.iter().map(|p| p.z).fold(f64::MAX, f64::min), metal.1.positions.iter().map(|p| p.z).fold(f64::MIN, f64::max));
            assert!(lo < 0.3 && hi > 9.3, "{lod:?}: downpipes to the ground {lo} {hi}");
            // 60 m of parapet, a downpipe per 20 m: outside the walls
            assert!(metal.1.positions.iter().all(|p| p.x < -0.1 || p.x > 20.1 || p.y < -0.1 || p.y > 10.1 || p.z > 9.2));
        }
        // a wall already coped by a neighbour roof is not coped twice
        let e = edges_of(&ring(20.0, 10.0, 9.3), 0.0, &walls, &[], &mut taken, &|_| false, &|_, _| 0.0, &r, Lod::Medium);
        assert_eq!(copings(&e), 0);
    }

    #[test]
    fn downpipes_keep_off_a_curtain_wall() {
        let r = DetailRules::default();
        let front = WallLine { glass: true, ..wall(v2(0.0, 0.0), v2(20.0, 0.0), 0.0, 4.0) };
        // pipe points: metal in front of the facade line, below the gutter
        let on_front = |walls: &[WallLine]| {
            let e = edges_of(&ring(20.0, 10.0, 4.0), 0.0, walls, &[], &mut vec![false; walls.len()], &|_| false, &|_, _| 0.0, &r, Lod::Medium);
            e.parts.iter().filter(|p| p.0 != Mat::Stone).flat_map(|p| p.1.positions.iter()).filter(|q| q.y < -0.01 && q.x > 1.0 && q.x < 19.0 && q.z < 2.0).count()
        };
        let solid = WallLine { glass: false, ..front };
        assert!(on_front(&[solid]) > 0, "a solid front carries a pipe");
        assert_eq!(on_front(&[front]), 0, "a glazed front carries none");
    }

    #[test]
    fn a_pitched_roof_gets_gutters_on_its_eaves_and_downpipes_per_rule_length() {
        let r = DetailRules::default();
        let mut lines = ring(16.0, 8.0, 6.0);
        lines.push((v3(4.0, 4.0, 8.0), v3(12.0, 4.0, 8.0), LineKind::Ridge));
        let walls = box_walls(3.0, 6.0);
        let mut taken = vec![false; walls.len()];
        let e = edges_of(&lines, 0.4, &walls, &[], &mut taken, &|_| false, &|_, _| 0.0, &r, Lod::Medium);
        assert_eq!(copings(&e), 0);
        assert!(e.is_closed() && !e.is_plain_box());
        let few = DetailRules { downpipe_spacing: 40.0, ..r };
        let mut t2 = vec![false; walls.len()];
        let fewer = edges_of(&lines, 0.4, &walls, &[], &mut t2, &|_| false, &|_, _| 0.0, &few, Lod::Medium);
        assert!(fewer.shells() < e.shells(), "fewer downpipes for a longer share");
    }

    /// Edge details of a 10 x 8 m house: walls of height `h`, one roof 3 m up, flat without slopes.
    fn house(slopes: [Option<f64>; 4], overhang: f64, h: f64) -> (Detail, f64) {
        use crate::{LayerSpec, RoofKind, RoofSpec, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let layer = |t: f64| [LayerSpec { material: "Brick".into(), thickness: t }];
        let wall_type = m.add_wall_type("W", &layer(0.38)).unwrap();
        let slab_type = m.add_slab_type("R", &layer(0.2)).unwrap();
        let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
        for i in 0..4 {
            m.add_wall(&WallSpec { a: p[i], b: p[(i + 1) % 4], level, base_offset: 0.0, height: h, wall_type, offset0: None }).unwrap();
        }
        let kind = if slopes == [None; 4] {
            RoofKind::Arrow { ring: p.to_vec(), tail: p[0], head: p[1], rise: 0.0 }
        } else {
            RoofKind::Footprint { ring: p.to_vec(), slopes: slopes.to_vec(), mansard: None }
        };
        let id = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang, fascia: 0.0, kind }).unwrap();
        let lines = m.roof_geometry(id).unwrap().edges();
        let ridge = lines.iter().map(|l| l.0.z.max(l.1.z)).fold(f64::MIN, f64::max);
        (m.roof_edge_details(level, &DetailRules::default(), Lod::Medium).remove(0).1, ridge)
    }

    /// Walls drawn past a pitched roof end under it: the roof has the gutters and downpipes it
    /// has over low walls, and nothing hangs above it.
    #[test]
    fn walls_trimmed_by_a_roof_are_no_parapets() {
        let points = |d: &Detail| -> Vec<[f64; 3]> {
            d.parts.iter().flat_map(|p| p.1.positions.iter().map(|q| [q.x, q.y, q.z])).collect()
        };
        let s = Some(35.0);
        for (name, slopes) in [("gable", [s, None, s, None]), ("hip", [s; 4]), ("shed", [Some(15.0), None, None, None])] {
            let (low, _) = house(slopes, 0.6, 3.0);
            assert!(!points(&low).is_empty(), "{name}: gutters");
            for h in [5.0, 6.5, 8.0, 9.0] {
                let (d, ridge) = house(slopes, 0.6, h);
                assert_eq!(copings(&d), 0, "{name}, walls {h} m");
                assert!(points(&d).iter().all(|q| q[2] < ridge), "{name}, walls {h} m: a part above the ridge {ridge}");
                assert_eq!(points(&d), points(&low), "{name}, walls {h} m: drainage as over low walls");
            }
        }
    }

    #[test]
    fn parapets_around_a_flat_roof_keep_their_copings() {
        let (d, _) = house([None; 4], 0.0, 4.0);
        assert_eq!(copings(&d), 4);
        let stone = d.parts.iter().find(|p| p.0 == Mat::Stone).unwrap();
        assert!(stone.1.positions.iter().all(|q| q.z > 3.9), "on top of the walls");
    }

    const THICK: f64 = 0.38;

    /// Walls of 0.38 m along `ring` under one roof 3 m up; `doors`: wall, along, width, sill, height.
    fn drained(ring: &[(f64, f64)], slopes: &[Option<f64>], offset0: Option<f64>, doors: &[(usize, [f64; 4])], lod: Lod) -> Detail {
        drained_by(ring, slopes, offset0, doors, lod, &DetailRules::default())
    }

    fn drained_by(ring: &[(f64, f64)], slopes: &[Option<f64>], offset0: Option<f64>, doors: &[(usize, [f64; 4])], lod: Lod, r: &DetailRules) -> Detail {
        use crate::{LayerSpec, OpeningSpec, RoofKind, RoofSpec, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let layer = |t: f64| [LayerSpec { material: "Brick".into(), thickness: t }];
        let wall_type = m.add_wall_type("W", &layer(THICK)).unwrap();
        let slab_type = m.add_slab_type("R", &layer(0.2)).unwrap();
        let n = ring.len();
        let walls: Vec<i64> = (0..n)
            .map(|i| m.add_wall(&WallSpec { a: ring[i], b: ring[(i + 1) % n], level, base_offset: 0.0, height: 5.0, wall_type, offset0 }).unwrap())
            .collect();
        for (w, [along, width, sill, height]) in doors {
            let kind = if *sill > 0.0 { "window" } else { "door" };
            m.add_opening(walls[*w], &OpeningSpec { along: *along, width: *width, sill: *sill, height: *height, kind: kind.into() }).unwrap();
        }
        let kind = RoofKind::Footprint { ring: ring.to_vec(), slopes: slopes.to_vec(), mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.6, fascia: 0.0, kind }).unwrap();
        m.roof_edge_details(level, r, lod).remove(0).1
    }

    /// The feet of the pipes: their points below 0.5 m, pipe by pipe.
    fn feet(d: &Detail) -> Vec<Vec<V2>> {
        let mut out: Vec<Vec<V2>> = vec![];
        for q in d.parts.iter().filter(|p| p.0 == Mat::Metal).flat_map(|p| p.1.positions.iter()).filter(|q| q.z < 0.5) {
            let q = v2(q.x, q.y);
            match out.iter_mut().find(|f| (f[0] - q).len() < 0.35) {
                Some(f) => f.push(q),
                None => out.push(vec![q]),
            }
        }
        out
    }

    /// Every pipe stands outside the walls, against one of them and beside its openings.
    fn check(name: &str, ring: &[(f64, f64)], faces: (f64, f64), doors: &[(usize, [f64; 4])], d: &Detail, pipes: usize) {
        let feet = feet(d);
        assert_eq!(feet.len(), pipes, "{name}: pipes");
        let n = ring.len();
        for f in &feet {
            let mut near = f64::INFINITY;
            for i in 0..n {
                let (a, b) = (v2(ring[i].0, ring[i].1), v2(ring[(i + 1) % n].0, ring[(i + 1) % n].1));
                let l = (b - a).len();
                let dir = (b - a) * (1.0 / l);
                let left = v2(-dir.y, dir.x);
                let at: Vec<(f64, f64)> = f.iter().map(|q| ((*q - a).dot(dir), (*q - a).dot(left))).collect();
                let (lo, hi) = at.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |s, q| (s.0.min(q.0), s.1.max(q.0)));
                // the wall with its outer corners
                let past = -faces.0;
                let inside = |q: &(f64, f64)| q.0 > -past + 1e-6 && q.0 < l + past - 1e-6 && q.1 > faces.0 + 1e-6 && q.1 < faces.1 - 1e-6;
                assert!(!at.iter().any(inside), "{name}: a pipe in wall {i}: {f:?}");
                // the outside is to the right of a ring that runs anticlockwise
                let off = at.iter().map(|q| faces.0 - q.1).fold(f64::INFINITY, f64::min);
                if hi > -past && lo < l + past && off > -1e-6 && off < 0.3 {
                    near = near.min(off);
                    for (_, [along, width, ..]) in doors.iter().filter(|o| o.0 == i) {
                        assert!(hi < *along || lo > along + width, "{name}: a pipe {lo:.2}..{hi:.2} across the opening at {along} of wall {i}");
                    }
                }
            }
            assert!(near < 0.1, "{name}: a pipe {near} m off its wall");
        }
    }

    /// Every gutter hangs outside the edge of a roof that reaches 0.6 m past `ring`.
    fn gutters_outside(name: &str, ring: &[(f64, f64)], d: &Detail) {
        let p: Vec<V2> = ring.iter().map(|q| v2(q.0, q.1)).collect();
        let metal: Vec<V3> = d.parts.iter().filter(|p| p.0 == Mat::Metal).flat_map(|p| p.1.positions.iter().copied()).collect();
        let top = metal.iter().map(|q| q.z).fold(f64::MIN, f64::max);
        for q in metal.iter().filter(|q| q.z > top - 0.05) {
            let at = v2(q.x, q.y);
            let off = (0..p.len()).map(|i| seg_dist(at, p[i], p[(i + 1) % p.len()])).fold(f64::INFINITY, f64::min);
            assert!(ddc_geom::predicates::point_in_ring(at, &p) < 0 && off > 0.6 - 1e-3, "{name}: a gutter over the roof at {at:?}");
        }
    }

    const S: Option<f64> = Some(35.0);
    const BOX: [(f64, f64); 4] = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    const ELL: [(f64, f64); 6] = [(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (5.0, 5.0), (5.0, 10.0), (0.0, 10.0)];
    const COURT: [(f64, f64); 8] = [(0.0, 0.0), (12.0, 0.0), (12.0, 10.0), (8.0, 10.0), (8.0, 4.0), (4.0, 4.0), (4.0, 10.0), (0.0, 10.0)];

    /// The eaves of a court drain into the court, down its walls.
    #[test]
    fn a_house_round_a_court_drains_into_the_court() {
        let r = DetailRules { downpipe_spacing: 5.0, ..DetailRules::default() };
        let door = |i: usize| (i, [if i == 4 { 1.5 } else { 2.5 }, 1.0, 0.0, 2.1]);
        for (what, doors) in [("plain", vec![]), ("doors", vec![door(3), door(4), door(5)])] {
            for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
                let d = drained_by(&COURT, &[S; 8], None, &doors, lod, &r);
                let name = format!("court, {what}, {lod:?}");
                // 60.8 m of eaves
                check(&name, &COURT, (-THICK / 2.0, THICK / 2.0), &doors, &d, 13);
                gutters_outside(&name, &COURT, &d);
                let inside = feet(&d).iter().filter(|f| f[0].x > 4.0 && f[0].x < 8.0 && f[0].y > 4.0).count();
                assert!(inside >= 2, "{name}: {inside} pipes in the court");
            }
        }
    }

    #[test]
    fn pipes_stand_outside_the_walls_and_beside_their_openings() {
        let shapes: [(&str, &[(f64, f64)], &[Option<f64>], usize); 4] = [
            ("gable", &BOX, &[S, None, S, None], 2),
            ("hip", &BOX, &[S; 4], 3),
            ("shed", &BOX, &[Some(15.0), None, None, None], 1),
            ("L", &ELL, &[S; 6], 3),
        ];
        for (name, ring, slopes, pipes) in shapes {
            let n = ring.len();
            let len = |i: usize| (v2(ring[i].0, ring[i].1) - v2(ring[(i + 1) % n].0, ring[(i + 1) % n].1)).len();
            let door = |w: f64| -> Vec<(usize, [f64; 4])> { (0..n).map(|i| (i, [len(i) / 2.0 - w / 2.0, w, 0.0, 2.1])).collect() };
            let rows: Vec<(usize, [f64; 4])> = (0..n).flat_map(|i| (0..(len(i) / 1.6) as usize).map(move |k| (i, [0.5 + 1.6 * k as f64, 1.0, 0.9, 1.4]))).filter(|o| o.1[0] + 1.3 < len(o.0)).collect();
            for (what, doors) in [("plain", vec![]), ("door", door(1.0)), ("gate", door(3.0)), ("row of windows", rows)] {
                for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
                    // the outline of the roof on the axis, on the outer and on the inner face
                    for right in [-THICK / 2.0, 0.0, -THICK] {
                        let d = drained(ring, slopes, Some(right), &doors, lod);
                        assert!(d.is_closed());
                        check(&format!("{name}, {what}, {lod:?}, {right}"), ring, (right, right + THICK), &doors, &d, pipes);
                        gutters_outside(name, ring, &d);
                    }
                }
            }
        }
    }

    #[test]
    fn a_pipe_in_front_of_a_door_moves_to_the_corner_and_a_free_one_stays() {
        let shed = [Some(15.0), None, None, None];
        let mid = |d: &Detail| {
            let f = feet(d).remove(0);
            f.iter().map(|q| q.x).sum::<f64>() / f.len() as f64
        };
        let at = |doors: &[(usize, [f64; 4])]| mid(&drained(&BOX, &shed, None, doors, Lod::Medium));
        assert!((at(&[]) - 5.0).abs() < 0.02);
        assert!((at(&[(0, [6.0, 1.0, 0.0, 2.1])]) - 5.0).abs() < 0.02, "a door beside it moves nothing");
        // 0.15 m from the outer corner of the house
        let moved = (at(&[(0, [4.6, 1.0, 0.0, 2.1])]) - 5.0).abs();
        assert!((moved - (5.0 + THICK / 2.0 - 0.15)).abs() < 0.02, "{moved} m from the middle");
    }

    #[test]
    fn a_pipe_over_a_lower_roof_ends_on_it() {
        use crate::{LayerSpec, RoofKind, RoofSpec};
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let slab_type = m.add_slab_type("R", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }]).unwrap();
        let mut roof = |ring: [(f64, f64); 4], slopes: [Option<f64>; 4], offset: f64| {
            let kind = RoofKind::Footprint { ring: ring.to_vec(), slopes: slopes.to_vec(), mansard: None };
            m.add_roof(&RoofSpec { level, slab_type, offset, overhang: 0.6, fascia: 0.0, kind }).unwrap()
        };
        let main = roof(BOX, [S, None, S, None], 6.0);
        roof([(2.0, -4.0), (8.0, -4.0), (8.0, 0.0), (2.0, 0.0)], [Some(10.0), None, None, None], 3.0);
        let all = m.roof_edge_details(level, &DetailRules::default(), Lod::Medium);
        let d = &all.iter().find(|e| e.0 == main).unwrap().1;
        let low = |south: bool| {
            let at = d.parts.iter().flat_map(|p| p.1.positions.iter()).filter(|q| (q.y < 4.0) == south);
            at.map(|q| q.z).fold(f64::INFINITY, f64::min)
        };
        assert!(low(true) > 3.0 && low(true) < 5.0, "on the annex: {}", low(true));
        assert!(low(false) < 0.3, "on the ground: {}", low(false));
    }

    /// An elevation shows the pipe where the 3D view has it, and still reads the height of the
    /// eaves from the roof itself.
    #[test]
    fn an_elevation_shows_the_drainage_of_the_3d_view() {
        use crate::views::{LineClass, ViewPrim};
        use crate::{LayerSpec, RoofKind, RoofSpec, SectionSpec, ViewKind, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let layer = |t: f64| [LayerSpec { material: "Brick".into(), thickness: t }];
        let wall_type = m.add_wall_type("W", &layer(THICK)).unwrap();
        let slab_type = m.add_slab_type("R", &layer(0.2)).unwrap();
        for i in 0..4 {
            m.add_wall(&WallSpec { a: BOX[i], b: BOX[(i + 1) % 4], level, base_offset: 0.0, height: 5.0, wall_type, offset0: None }).unwrap();
        }
        let kind = RoofKind::Footprint { ring: BOX.to_vec(), slopes: vec![Some(15.0), None, None, None], mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.6, fascia: 0.0, kind }).unwrap();
        let foot = feet(&m.roof_edge_details(level, &DetailRules::default(), Lod::Medium).remove(0).1).remove(0);
        let x = foot.iter().map(|q| q.x).sum::<f64>() / foot.len() as f64;
        let lines = |m: &Model, a: (f64, f64), b: (f64, f64)| -> Vec<(LineClass, f64, f64)> {
            let spec = SectionSpec { kind: ViewKind::Elevation, name: "E".into(), a, b, depth: 30.0, far_clip: false, steps: vec![] };
            let v = m.section_view(&spec, &[]).unwrap();
            let of = |p: &ViewPrim| match p {
                ViewPrim::Edge { table: "roof", class, a, b, .. } => vec![(*class, a.0, a.1), (*class, b.0, b.1)],
                _ => vec![],
            };
            v.prims.iter().flat_map(of).collect()
        };
        // looking north at the eave: the view runs from west to east
        let front = lines(&m, (-3.0, -5.0), (13.0, -5.0));
        let pipe: Vec<_> = front.iter().filter(|p| p.2 < 1.0).collect();
        assert!(!pipe.is_empty(), "the pipe is drawn");
        assert!(pipe.iter().all(|p| p.0 == LineClass::Beyond && (p.1 - 3.0 - x).abs() < 0.2), "at {x}: {pipe:?}");
        assert!(front.iter().filter(|p| p.0 == LineClass::Projection).all(|p| p.2 > 2.0), "the eaves are the lowest line of the roof");
        // from behind the house hides it
        assert!(lines(&m, (13.0, 13.0), (-3.0, 13.0)).iter().all(|p| p.2 > 1.0));
        // a roof behind the viewer adds no drainage and hides none
        let ring = BOX.iter().map(|p| (p.0, p.1 - 20.0)).collect();
        let kind = RoofKind::Footprint { ring, slopes: vec![Some(15.0), None, None, None], mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.6, fascia: 0.0, kind }).unwrap();
        assert_eq!(m.roof_drains().len(), 2);
        let beyond = |v: Vec<(LineClass, f64, f64)>| v.into_iter().filter(|p| p.0 == LineClass::Beyond).collect::<Vec<_>>();
        assert_eq!(beyond(lines(&m, (-3.0, -5.0), (13.0, -5.0))), beyond(front));
    }
}
