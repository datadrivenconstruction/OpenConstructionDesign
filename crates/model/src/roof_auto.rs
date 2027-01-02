// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall tops by rule: a straight wall whose flat top reaches the roof and whose axis lies under it
//! gets a top following the roof underside (`wall.top_auto = 1`, `top_roof` is the roof over most
//! of the axis). Stretches under several roofs (joints, extensions) take the lowest of the
//! undersides; stretches outside the roof stay flat at `height`, on the free end of a wall
//! that runs through the house no higher than the roof beside them. The profile runs on past the axis ends as far as a corner joint reaches, and a wall
//! thicker than the roof stays under its top on both faces. Editing/deleting a roof and
//! adding/moving a wall recompute the attachment in the same operation; an attachment released by
//! hand (`top_auto = 2`) is left alone by the rule.

use ddc_geom::roof::Roof;
use ddc_geom::v2;
use rusqlite::{params, Connection};

use crate::ops::Inv;
use crate::Error;

const EPS: f64 = 1e-9;

struct Ctx {
    /// Roof `roof.id`; a shell is the negative shell id, a sloped slab [`slab_roof`] of its id.
    id: i64,
    geom: Option<Roof>,
    /// The same roof with its plain openings closed, when it has any.
    closed: Option<Box<Ctx>>,
    shell: Option<Shell>,
    /// Thickness of the roof layers.
    t: f64,
    /// From the top to the underside of the bearing layer: the wall core reaches it.
    ts: f64,
    /// Elevation of the roof planes above the bearing line.
    base_z: f64,
}

struct Cand {
    id: i64,
    level: i64,
    a: (f64, f64),
    b: (f64, f64),
    /// Axis curvature: 0 is straight; for an arc, profile u is the length along the axis.
    bulge: f64,
    base: f64,
    height: f64,
    auto: i64,
    top_roof: Option<i64>,
    /// The faces across the axis, m to the left of it.
    faces: [f64; 2],
    /// The roof over the row this wall stands in: it belongs to that house, however little of it is covered.
    of: Option<i64>,
    /// How the wall leans up to the roof; an arc stands upright.
    lean: crate::Lean,
    /// How far a leaning corner carries the body past the start and the end of the axis at its top, m.
    spread: [f64; 2],
    /// The top as earlier versions took it, over the axis whatever the faces.
    on_axis: bool,
}

/// A straight axis stretch: chord `a`->`b`, starting at length `u0`, `k` is axis length per chord length.
struct Piece {
    a: (f64, f64),
    b: (f64, f64),
    u0: f64,
    k: f64,
}

impl Cand {
    fn arc(&self) -> Option<ddc_geom::arc::ArcAxis> {
        (self.bulge != 0.0)
            .then(|| ddc_geom::arc::ArcAxis::new(v2(self.a.0, self.a.1), v2(self.b.0, self.b.1), self.bulge, ddc_geom::Tol::default()).ok())
            .flatten()
    }

    /// Axis length (along the arc for an arc).
    fn len(&self) -> f64 {
        match self.arc() {
            Some(ax) => ax.length(),
            None => ((self.b.0 - self.a.0).powi(2) + (self.b.1 - self.a.1).powi(2)).sqrt(),
        }
    }

    /// The axis as straight stretches: chords of an arc are at most ~0.25 m, a straight axis is itself.
    fn pieces(&self) -> Vec<Piece> {
        let Some(ax) = self.arc() else {
            return vec![Piece { a: self.a, b: self.b, u0: 0.0, k: 1.0 }];
        };
        let len = ax.length();
        let n = ((len / 0.25).ceil() as usize).clamp(4, 800);
        let pt = |i: usize| ax.point_at(len * i as f64 / n as f64);
        (0..n)
            .filter_map(|i| {
                let (p, q) = (pt(i), pt(i + 1));
                let ch = (q - p).len();
                (ch > EPS).then(|| Piece { a: (p.x, p.y), b: (q.x, q.y), u0: len * i as f64 / n as f64, k: len / n as f64 / ch })
            })
            .collect()
    }

    /// The straight axis moved `by` m to its left.
    fn moved(&self, by: f64) -> Cand {
        let (a, b) = (v2(self.a.0, self.a.1), v2(self.b.0, self.b.1));
        let d = b - a;
        if by == 0.0 || d.len() < EPS {
            return Cand { ..*self };
        }
        let n = v2(-d.y, d.x) * (by / d.len());
        Cand { a: (a.x + n.x, a.y + n.y), b: (b.x + n.x, b.y + n.y), ..*self }
    }

    /// The stretch as a straight wall: its own bounds.
    fn straight(&self, p: &Piece) -> Cand {
        Cand { a: p.a, b: p.b, bulge: 0.0, ..*self }
    }
}

/// Project rules: how far a wall top may be below the roof, the share of the axis under it, the
/// minimum height.
struct Rules {
    reach: f64,
    min_cover: f64,
    min_height: f64,
}

fn rules(db: &Connection) -> Rules {
    use crate::roof_rules::{value, MIN_COVER, MIN_HEIGHT, REACH};
    Rules { reach: value(db, REACH), min_cover: value(db, MIN_COVER), min_height: value(db, MIN_HEIGHT) }
}

fn context(db: &Connection, id: i64) -> Result<Option<Ctx>, Error> {
    #[cfg(test)]
    SHAPES.with(|n| n.set(n.get() + 1));
    let Ok(s) = crate::roofs::load(db, id) else { return Ok(None) };
    // with cutouts: a dormer, shaft and lantern are not roof; the wall does not extend to the slope under them
    let Ok(geom) = crate::roofs::cut_geometry(db, id, &s) else { return Ok(None) };
    let t: f64 = crate::roofs::layer_sum(db, s.slab_type)?;
    let elev: f64 = db.query_row("SELECT elevation FROM level WHERE id=?1", [s.level], |r| r.get(0))?;
    let ts = crate::layer_core::roof_structure_depth(db, s.slab_type)?.min(t);
    let base_z = elev + s.offset;
    let closed = crate::roofs::closed_geometry(db, id, &s).ok().flatten();
    let closed = closed.map(|g| Box::new(Ctx { id, geom: Some(g), closed: None, shell: None, t, ts, base_z }));
    Ok(Some(Ctx { id, geom: Some(geom), closed, shell: None, t, ts, base_z }))
}

/// A curved shell roof: the underside follows the surface, sampled along the wall axis.
struct Shell {
    surf: ddc_geom::nurbs::Surface,
    trim: ddc_geom::nurbs::Trim,
    /// Level elevation.
    z0: f64,
    /// Stack bounds along the surface normal (signed).
    lo_n: f64,
    hi_n: f64,
    /// Surface extent in plan: [x0, y0, x1, y1].
    bb: [f64; 4],
}

/// A shell roof (dome, free form): `id` is the id in `shell_elem`.
fn shell_context(db: &Connection, id: i64) -> Result<Option<Ctx>, Error> {
    let Ok(s) = crate::shell_elem::read(db, id) else { return Ok(None) };
    if s.kind != crate::ShellKind::Roof {
        return Ok(None);
    }
    let Ok(trim) = s.full_trim() else { return Ok(None) };
    let z0: f64 = db.query_row("SELECT elevation FROM level WHERE id=?1", [s.level], |r| r.get(0))?;
    let offs = s.offsets();
    let lo_n = offs.iter().fold(f64::MAX, |m, o| m.min(o.0));
    let hi_n = offs.iter().fold(f64::MIN, |m, o| m.max(o.1));
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in s.surface.ctrl() {
        (x0, y0, x1, y1) = (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y));
    }
    let t = s.thickness();
    let low = s.surface.ctrl().iter().fold(f64::MAX, |m, p| m.min(p.z));
    let sh = Shell { surf: s.surface, trim, z0, lo_n, hi_n, bb: [x0, y0, x1, y1] };
    Ok(Some(Ctx { id: -id, geom: None, closed: None, shell: Some(sh), t, ts: t, base_z: z0 + low }))
}

/// Slabs as roofs have ids below this.
const SLABS: i64 = i64::MIN / 2;

/// The id of the slab `slab` among the roofs of this module.
pub(crate) fn slab_roof(slab: i64) -> i64 {
    i64::MIN + slab
}

/// The clear height under a slab, m: one that starts lower beside a wall is a ramp or a raked floor.
const CLEAR: f64 = 0.5;

/// What decides whether a sloped slab is a roof, read once for all of them.
struct Above {
    /// The middle of every wall and its base.
    walls: Vec<(ddc_geom::V2, f64)>,
    /// Slabs: top elevation and slope.
    slabs: Vec<(i64, f64, Option<ddc_geom::slope::Plane>)>,
    /// Outer rings of the slabs asked for so far.
    rings: std::cell::RefCell<std::collections::HashMap<i64, Vec<ddc_geom::V2>>>,
}

type Roofs = std::collections::HashMap<i64, Option<Ctx>>;

/// The sloped slabs as roofs (nothing for one that is a floor), with the roofs and shells they were
/// measured against. Empty when no slab is steep enough.
fn slab_roofs(db: &Connection) -> Result<Roofs, Error> {
    let mut out = Roofs::default();
    let any: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM slab WHERE slope IS NOT NULL)", [], |r| r.get(0))?;
    if !any {
        return Ok(out);
    }
    let mut st = db.prepare_cached("SELECT s.id, l.elevation + s.offset, s.slope FROM slab s JOIN level l ON l.id = s.level ORDER BY s.id")?;
    let rows: Vec<(i64, f64, Option<String>)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let slabs: Vec<_> = rows.into_iter().map(|(id, z, t)| (id, z, t.and_then(|t| crate::slabs::parse_slope(&t).ok()))).collect();
    let steep: Vec<_> = slabs.iter().filter_map(|&(id, z, p)| p.filter(|p| p.gx.hypot(p.gy) > FLAT).map(|p| (id, z, p))).collect();
    if steep.is_empty() {
        return Ok(out);
    }
    let mut st = db.prepare_cached("SELECT (w.ax + w.bx) / 2, (w.ay + w.by) / 2, l.elevation + w.base_offset FROM wall w JOIN level l ON l.id = w.level")?;
    let walls: Vec<(ddc_geom::V2, f64)> = st.query_map([], |r| Ok((v2(r.get(0)?, r.get(1)?), r.get(2)?)))?.collect::<Result<_, _>>()?;
    let mut st = db.prepare_cached("SELECT id FROM roof UNION ALL SELECT -id FROM shell_elem WHERE kind='roof'")?;
    for id in st.query_map([], |r| r.get(0))?.collect::<Result<Vec<i64>, _>>()? {
        out.insert(id, context_of(db, id)?);
    }
    let above = Above { walls, slabs, rings: Default::default() };
    let made: Vec<(i64, Option<Ctx>)> = steep
        .into_iter()
        .map(|(id, z, plane)| Ok((slab_roof(id), slab_context(db, id, z, &plane, &above, &out)?)))
        .collect::<Result<_, Error>>()?;
    out.extend(made);
    Ok(out)
}

/// The elevation of a roof or shell at `p`.
fn height_over(c: &Ctx, p: ddc_geom::V2) -> Option<f64> {
    if let Some(g) = &c.geom {
        return g.surface_at(p);
    }
    let sh = c.shell.as_ref()?;
    if p.x < sh.bb[0] || p.y < sh.bb[1] || p.x > sh.bb[2] || p.y > sh.bb[3] {
        return None;
    }
    let [u, v] = locate(&sh.surf, p.x, p.y, None)?;
    let ((u0, u1), (v0, v1)) = (sh.surf.domain_u(), sh.surf.domain_v());
    sh.trim.keeps([(u - u0) / (u1 - u0), (v - v0) / (v1 - v0)]).then(|| sh.z0 + sh.surf.point(u, v).z)
}

/// A sloped slab with nothing over it is a roof, whatever it was drawn as. A slab that walls stand
/// on, or with another slab or a roof above it, is a floor.
fn slab_context(db: &Connection, id: i64, z: f64, plane: &ddc_geom::slope::Plane, above: &Above, roofs: &Roofs) -> Result<Option<Ctx>, Error> {
    let mut rings: Vec<Vec<ddc_geom::V2>> = crate::slabs::rings(db, id)?.iter().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).collect();
    if rings.first().is_none_or(|r| r.len() < 3) {
        return Ok(None);
    }
    if ddc_geom::poly::area(&rings[0]) < 0.0 {
        rings[0].reverse();
    }
    let top = |p: ddc_geom::V2| z + plane.rise(p);
    let inside = |p: ddc_geom::V2, r: &[ddc_geom::V2]| ddc_geom::predicates::point_in_ring(p, r) > 0;
    let bb = around(&rings[0], 0.0);
    let within = |p: ddc_geom::V2| p.x >= bb[0] && p.y >= bb[1] && p.x <= bb[2] && p.y <= bb[3];
    if above.walls.iter().any(|&(p, base)| within(p) && base >= top(p) - 0.1 && inside(p, &rings[0])) {
        return Ok(None);
    }
    let mid = ddc_geom::poly::centroid(&rings[0]);
    let over = top(mid) + CLEAR;
    for &(other, z, slope) in &above.slabs {
        if other == id || z + slope.map_or(0.0, |p| p.rise(mid)) <= over {
            continue;
        }
        let mut seen = above.rings.borrow_mut();
        if !seen.contains_key(&other) {
            let r = crate::slabs::rings(db, other)?;
            seen.insert(other, r.first().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).unwrap_or_default());
        }
        if seen[&other].len() >= 3 && inside(mid, &seen[&other]) {
            return Ok(None);
        }
    }
    if roofs.values().flatten().filter_map(|c| height_over(c, mid)).any(|z| z > over) {
        return Ok(None);
    }
    let stype: i64 = db.query_row("SELECT stype FROM slab WHERE id=?1", [id], |r| r.get(0))?;
    let pts = rings[0].iter().map(|&p| ddc_geom::v3(p.x, p.y, top(p))).collect();
    let mut geom = Roof { faces: vec![ddc_geom::roof::RoofFace { pts, sloped: true, edge: 0, phase: 0 }], lines: vec![], eave_z: z };
    // no `closed`: in an opening of a slab, a well or a hatch, a wall ends flush with its top
    // the layers of a slab are measured upright, those of a roof across
    let k = plane.area_factor();
    let t = crate::roofs::layer_sum(db, stype)? / k;
    let ts = (crate::layer_core::roof_structure_depth(db, stype)? / k).min(t);
    let whole = geom.clone();
    let mut holes: Vec<Vec<ddc_geom::V2>> = rings.split_off(1);
    holes.extend(crate::cuts::openings_of(db, "slab", id)?.iter().map(|o| o.ring.iter().map(|p| v2(p.0, p.1)).collect()));
    for hole in holes.iter().filter(|h| h.len() >= 3) {
        for p in ddc_geom::poly::convex_pieces(hole) {
            geom = ddc_geom::shape_edit::cut_roof(&geom, &p, false);
        }
    }
    for (_, pieces, z0, z1) in crate::shafts::shaft_pieces(db)? {
        if crate::roofs::shaft_hits(&whole, &pieces, t, z0, z1) {
            for p in &pieces {
                geom = ddc_geom::shape_edit::cut_roof(&geom, p, false);
            }
        }
    }
    let low = whole.faces[0].pts.iter().fold(f64::INFINITY, |m, p| m.min(p.z));
    Ok(Some(Ctx { id: slab_roof(id), geom: Some(geom), closed: None, shell: None, t, ts, base_z: low }))
}

fn context_of(db: &Connection, id: i64) -> Result<Option<Ctx>, Error> {
    if id < SLABS {
        Ok(slab_roofs(db)?.remove(&id).flatten())
    } else if id < 0 {
        shell_context(db, -id)
    } else {
        context(db, id)
    }
}

/// Parameters of the surface point above (x, y) by Newton from a start, or nothing.
fn newton(sf: &ddc_geom::nurbs::Surface, x: f64, y: f64, [mut u, mut v]: [f64; 2], steps: usize) -> Option<[f64; 2]> {
    let (u0, u1) = sf.domain_u();
    let (v0, v1) = sf.domain_v();
    for _ in 0..steps {
        let d = sf.derivs(u, v, 1);
        let (fx, fy) = (d[0][0].x - x, d[0][0].y - y);
        if (fx * fx + fy * fy).sqrt() <= 1e-9 {
            return Some([u, v]);
        }
        let (a, b, c, e) = (d[1][0].x, d[0][1].x, d[1][0].y, d[0][1].y);
        let det = a * e - b * c;
        if !(det.abs() > 1e-12) {
            return None;
        }
        let (nu, nv) = ((u - (e * fx - b * fy) / det).clamp(u0, u1), (v - (a * fy - c * fx) / det).clamp(v0, v1));
        if (nu - u).abs() + (nv - v).abs() < 1e-15 {
            return None;
        }
        (u, v) = (nu, nv);
    }
    None
}

/// Parameters of the surface point above (x, y): Newton from the previous solution, otherwise a
/// global search.
fn locate(sf: &ddc_geom::nurbs::Surface, x: f64, y: f64, prev: Option<[f64; 2]>) -> Option<[f64; 2]> {
    let (u0, u1) = sf.domain_u();
    let (v0, v1) = sf.domain_v();
    if let Some(uv) = prev.and_then(|p| newton(sf, x, y, p, 12)) {
        return Some(uv);
    }
    if let Some(uv) = sf.at_plan(x, y, 1e-6) {
        return Some(uv);
    }
    // next to a pole (the apex of a dome) one plan step turns the parameters half round and the
    // searches stall on the collapsed edge: start afresh from a grid of seeds, only while a run
    // is under way (an edge of the surface is met once per run, not at every sample past it)
    prev?;
    const SEEDS: usize = 8;
    (0..=SEEDS)
        .flat_map(|i| (0..=SEEDS).map(move |j| (i, j)))
        .map(|(i, j)| [u0 + (u1 - u0) * i as f64 / SEEDS as f64, v0 + (v1 - v0) * j as f64 / SEEDS as f64])
        .find_map(|s| newton(sf, x, y, s, 30))
}

/// How close to the surface edge a stretch ends, m.
const EDGE: f64 = 1e-5;

/// The shell underside along the wall axis as continuous stretches: sampled at a step of at most
/// 0.1 m; gaps outside the surface, outside the trim and on steep spots (near-horizontal normal)
/// break a stretch. `depth` below the top of the stack, or its underside.
fn shell_runs(sh: &Shell, c: &Cand, depth: Option<f64>) -> Vec<Vec<(f64, f64)>> {
    let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
    debug_assert!(c.bulge == 0.0);
    let len = (b - a).len();
    let n = ((len / 0.1).ceil() as usize).clamp(2, 600);
    let (u0, u1) = sh.surf.domain_u();
    let (v0, v1) = sh.surf.domain_v();
    type Find<'a> = &'a dyn Fn(f64, f64) -> Option<[f64; 2]>;
    let probe = |f: f64, find: Find<'_>| -> Option<([f64; 2], f64)> {
        let p = a + (b - a) * f;
        let inside = p.x >= sh.bb[0] - 1e-6 && p.x <= sh.bb[2] + 1e-6 && p.y >= sh.bb[1] - 1e-6 && p.y <= sh.bb[3] + 1e-6;
        let uv = if inside { find(p.x, p.y) } else { None }?;
        let q = [(uv[0] - u0) / (u1 - u0), (uv[1] - v0) / (v1 - v0)];
        if !sh.trim.keeps(q) {
            return None;
        }
        let nrm = sh.surf.normal(uv[0], uv[1])?;
        if nrm.z.abs() < 0.2 {
            return None;
        }
        // stack underside vertically above the point: the offset along the normal divided by its vertical component
        let dz = match (depth, nrm.z > 0.0) {
            (None, true) => sh.lo_n.min(0.0) / nrm.z,
            (None, false) => sh.hi_n.max(0.0) / nrm.z,
            (Some(d), true) => (sh.hi_n.max(0.0) - d) / nrm.z,
            (Some(d), false) => (sh.lo_n.min(0.0) + d) / nrm.z,
        };
        Some((uv, sh.z0 + sh.surf.point(uv[0], uv[1]).z + dz))
    };
    // the end of a stretch between a sample on the surface and its neighbour off it, so that the
    // patches of one roof leave no slot between their last samples. The point sought lies within a
    // step of a known one: Newton from there, never the global search, which costs most off the surface
    let edge = |mut on: f64, mut off: f64, uv: [f64; 2]| -> Option<(f64, f64)> {
        let mut last = None;
        let mut near = uv;
        while (on - off).abs() * len > EDGE {
            let m = (on + off) / 2.0;
            match probe(m, &|x, y| newton(&sh.surf, x, y, near, 12)) {
                Some((q, z)) => {
                    (on, near) = (m, q);
                    last = Some((m * len, z));
                }
                None => off = m,
            }
        }
        last
    };
    let at = |i: usize| i as f64 / n as f64;
    let mut runs: Vec<Vec<(f64, f64)>> = vec![];
    let mut run: Vec<(f64, f64)> = vec![];
    let mut prev: Option<[f64; 2]> = None;
    for i in 0..=n {
        match probe(at(i), &|x, y| locate(&sh.surf, x, y, prev)) {
            Some((uv, z)) => {
                if prev.is_none() && i > 0 {
                    run.extend(edge(at(i), at(i - 1), uv));
                }
                prev = Some(uv);
                run.push((at(i) * len, z));
            }
            None => {
                if let Some(uv) = prev.take() {
                    run.extend(edge(at(i - 1), at(i), uv));
                }
                if run.len() > 1 {
                    runs.push(std::mem::take(&mut run));
                } else {
                    run.clear();
                }
            }
        }
    }
    if run.len() > 1 {
        runs.push(run);
    }
    runs
}

/// Roofs (id, plane elevation) without building shapes.
fn bases(db: &Connection, slabs: &Roofs) -> Result<Vec<(i64, f64)>, Error> {
    let mut st = db.prepare("SELECT r.id, l.elevation + r.offset FROM roof r JOIN level l ON l.id = r.level ORDER BY r.id")?;
    let mut v: Vec<(i64, f64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut sh = db.prepare("SELECT id FROM shell_elem WHERE kind='roof' ORDER BY id")?;
    let ids: Vec<i64> = sh.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let shells: Vec<Ctx> = ids.into_iter().filter_map(|id| shell_context(db, id).ok().flatten()).collect();
    v.extend(shells.iter().zip(joined_bases(&shells)).map(|(c, z)| (c.id, z)));
    let mut sl: Vec<(i64, f64)> = slabs.values().flatten().filter(|c| c.id < SLABS).map(|c| (c.id, c.base_z)).collect();
    sl.sort_unstable_by_key(|s| s.0);
    v.extend(sl);
    Ok(v)
}

/// Distance at which the corners of two shells are one point, m.
const SEAM: f64 = 1e-3;

/// Plane heights of shells: the patches of one roof meet edge to edge (two corners in common)
/// and share the height of the lowest, so a wall under a raised patch is reached like the rest.
fn joined_bases(shells: &[Ctx]) -> Vec<f64> {
    let corners: Vec<Vec<ddc_geom::V3>> = shells.iter().map(|c| c.shell.as_ref().map_or(vec![], corners)).collect();
    let mut base: Vec<f64> = shells.iter().map(|c| c.base_z).collect();
    let mut seen = vec![false; shells.len()];
    for first in 0..shells.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        let mut group = vec![first];
        let mut at = 0;
        while at < group.len() {
            let a = &corners[group[at]];
            for j in 0..shells.len() {
                let meet = !seen[j] && a.iter().filter(|p| corners[j].iter().any(|q| (**p - *q).len() <= SEAM)).count() >= 2;
                if meet {
                    seen[j] = true;
                    group.push(j);
                }
            }
            at += 1;
        }
        let low = group.iter().map(|&i| base[i]).fold(f64::MAX, f64::min);
        group.iter().for_each(|&i| base[i] = low);
    }
    base
}

/// The distinct corners of a shell's surface.
fn corners(s: &Shell) -> Vec<ddc_geom::V3> {
    let (u, v) = (s.surf.domain_u(), s.surf.domain_v());
    let mut out: Vec<ddc_geom::V3> = vec![];
    for (a, b) in [(u.0, v.0), (u.1, v.0), (u.0, v.1), (u.1, v.1)] {
        let p = s.surf.point(a, b) + ddc_geom::v3(0.0, 0.0, s.z0);
        if out.iter().all(|q| (*q - p).len() > SEAM) {
            out.push(p);
        }
    }
    out
}

/// The wall row snapshot for undo is recorded first: the journal is replayed forward, so the
/// pre-operation state must come first, however many times and in whatever order the wall changed.
fn snap(db: &Connection, inv: Inv, wall: i64) -> Result<Inv, Error> {
    Ok(Inv::default().restore(db, "wall", "id", wall)?.then(inv))
}

const CAND_SQL: &str = "SELECT w.id, w.ax, w.ay, w.bx, w.by, l.elevation + w.base_offset, w.height, w.top_auto, w.top_roof, w.bulge, w.offset0, (SELECT total(thickness) FROM wall_type_layer WHERE wtype = w.wtype), w.level, coalesce(w.lean, 0), coalesce(w.top_scale, 1)      FROM wall w JOIN level l ON l.id = w.level      WHERE (w.top_auto = 1 OR (w.top_auto = 0 AND w.top_profile IS NULL AND w.top_roof IS NULL))        AND w.id NOT IN (SELECT wall FROM wall_attach WHERE side='top')        AND w.id NOT IN (SELECT wall FROM wall_attach_level)        AND w.id NOT IN (SELECT wall FROM wall_profile)";

/// Free walls (neither attached yet nor released) and walls driven by the rule.
fn candidates(db: &Connection, only: Option<&[i64]>) -> Result<Vec<Cand>, Error> {
    let row = |r: &rusqlite::Row| {
        Ok(Cand {
            id: r.get(0)?,
            level: r.get(12)?,
            a: (r.get(1)?, r.get(2)?),
            b: (r.get(3)?, r.get(4)?),
            base: r.get(5)?,
            height: r.get(6)?,
            auto: r.get(7)?,
            top_roof: r.get(8)?,
            bulge: r.get(9)?,
            faces: {
                let total: f64 = r.get(11)?;
                let right = crate::walls::wall_offset0_or_centred(r.get(10)?, total);
                [right, right + total]
            },
            of: None,
            lean: {
                let l = crate::Lean::new(r.get(13)?, r.get(14)?);
                if l.valid() && r.get::<_, f64>(9)? == 0.0 { l } else { crate::Lean::PLAIN }
            },
            spread: [0.0; 2],
            on_axis: false,
        })
    };
    let mut out = vec![];
    match only {
        Some(ids) => {
            let mut st = db.prepare_cached(&format!("{CAND_SQL} AND w.id=?1"))?;
            for id in ids {
                for c in st.query_map([id], row)? {
                    out.push(c?);
                }
            }
        }
        None => {
            let mut st = db.prepare_cached(&format!("{CAND_SQL} ORDER BY w.id"))?;
            for c in st.query_map([], row)? {
                out.push(c?);
            }
        }
    }
    Ok(out)
}

/// Slabs lying above the wall top (within reach): (u0, u1, elevation) of the axis stretches under
/// them. A lower-storey wall does not rise above its own slab, and where there is no slab above
/// it (top storey, a one-storey part of the house) it extends all the way to the roof.
fn floor_caps(floors: &[&Floor], c: &Cand, rl: &Rules) -> Vec<(f64, f64, f64)> {
    let mut out = vec![];
    if !c.lean.is_plain() {
        // the axis of a leaning wall meets each floor further out
        for fl in floors {
            let line = c.moved(c.lean.angle.tan() * (fl.z - c.base));
            out.extend(floor_caps_line(&[*fl], &line, rl));
        }
        return out;
    }
    for pc in c.pieces() {
        let sub = c.straight(&pc);
        out.extend(floor_caps_line(floors, &sub, rl).into_iter().map(|(u0, u1, z)| (pc.u0 + u0 * pc.k, pc.u0 + u1 * pc.k, z)));
    }
    out
}

fn floor_caps_line(floors: &[&Floor], c: &Cand, rl: &Rules) -> Vec<(f64, f64, f64)> {
    let flat = c.base + c.height;
    let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
    let (d, len) = (b - a, (b - a).len());
    let mut out = vec![];
    for fl in floors.iter().filter(|f| (flat - rl.reach..=flat + rl.reach).contains(&f.z)) {
        let mut ts = vec![0.0, 1.0];
        ts.extend(ddc_geom::poly::crossings(a, b, &fl.rings));
        // a wall lying along a slab edge has no crossings: split at the ring vertices it passes
        let d2 = d.dot(d);
        if d2 > 1e-18 {
            for &v in fl.rings.iter().flatten() {
                let s = (v - a).dot(d) / d2;
                if s > 1e-9 && s < 1.0 - 1e-9 && (a + d * s - v).len() < 1e-9 {
                    ts.push(s);
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        for w in ts.windows(2) {
            if w[1] - w[0] < 1e-9 {
                continue;
            }
            let m = a + d * ((w[0] + w[1]) / 2.0);
            // the edge belongs to the slab; a hole's edge too
            let in_outer = fl.rings.first().is_some_and(|r| ddc_geom::predicates::point_in_ring(m, r) >= 0);
            let in_hole = fl.rings.iter().skip(1).any(|r| ddc_geom::predicates::point_in_ring(m, r) > 0);
            if in_outer && !in_hole {
                out.push((w[0] * len, w[1] * len, fl.z));
            }
        }
    }
    out
}

/// A slab: top elevation and outlines (outer, holes); read once per `sync`.
struct Floor {
    id: i64,
    z: f64,
    rings: Vec<Vec<ddc_geom::V2>>,
}

fn floors(db: &Connection) -> Result<Vec<Floor>, Error> {
    let mut st = db.prepare_cached("SELECT s.id, l.elevation + s.offset FROM slab s JOIN level l ON l.id = s.level")?;
    let slabs: Vec<(i64, f64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut out = vec![];
    for (id, z) in slabs {
        let rings = crate::slabs::rings(db, id)?.iter().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).collect();
        out.push(Floor { id, z, rings });
    }
    Ok(out)
}

/// Top `pts` (u, h), on [u0, u1] no higher than `hc`; intersections with the level are vertices.
fn clamp_top(pts: &[(f64, f64)], u0: f64, u1: f64, hc: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = vec![];
    let mut push = |p: (f64, f64)| {
        if out.last().map_or(true, |l| (l.0 - p.0).abs() > EPS || (l.1 - p.1).abs() > EPS) {
            out.push(p);
        }
    };
    for w in pts.windows(2) {
        let (p, q) = (w[0], w[1]);
        let du = q.0 - p.0;
        if du <= EPS {
            let inside = p.0 >= u0 - EPS && p.0 <= u1 + EPS;
            push(if inside { (p.0, p.1.min(hc)) } else { p });
            push(if inside { (q.0, q.1.min(hc)) } else { q });
            continue;
        }
        let at = |t: f64| (p.0 + du * t, p.1 + (q.1 - p.1) * t);
        let mut cuts = vec![0.0, 1.0];
        for u in [u0, u1] {
            let t = (u - p.0) / du;
            if t > 1e-9 && t < 1.0 - 1e-9 {
                cuts.push(t);
            }
        }
        if (q.1 - p.1).abs() > EPS {
            let t = (hc - p.1) / (q.1 - p.1);
            if t > 1e-9 && t < 1.0 - 1e-9 {
                cuts.push(t);
            }
        }
        cuts.sort_by(f64::total_cmp);
        for s in cuts.windows(2) {
            let (m, x0, x1) = (at((s[0] + s[1]) / 2.0), at(s[0]), at(s[1]));
            let inside = m.0 >= u0 && m.0 <= u1;
            for x in [x0, x1] {
                push(if inside { (x.0, x.1.min(hc)) } else { x });
            }
        }
    }
    if out.is_empty() {
        pts.to_vec()
    } else {
        out
    }
}

/// Segments (u0, z0, u1, z1) of the roof underside along the axis.
fn segments(r: &Ctx, c: &Cand, core: bool) -> Vec<[f64; 4]> {
    segments_at(r, c, 0.0, if core { r.ts } else { r.t }, None)
}

/// The underside of `r` over the straight axis of `c` in continuous stretches (u, z).
fn runs_over(r: &Ctx, c: &Cand, t: f64, shell: Option<f64>) -> Vec<Vec<(f64, f64)>> {
    match (&r.geom, &r.shell) {
        (Some(g), _) => g.underside_runs(v2(c.a.0, c.a.1), v2(c.b.0, c.b.1), t),
        (None, Some(sh)) => shell_runs(sh, c, shell),
        _ => vec![],
    }
}

/// Elevation of the highest point of a roof (a bound for a shell).
fn highest(r: &Ctx) -> f64 {
    let of = |z: f64, p: &ddc_geom::V3| z.max(p.z);
    match (&r.geom, &r.shell) {
        (Some(g), _) => g.faces.iter().flat_map(|f| &f.pts).fold(f64::NEG_INFINITY, of),
        (None, Some(sh)) => sh.z0 + sh.surf.ctrl().iter().fold(f64::NEG_INFINITY, of) + sh.hi_n.max(0.0),
        _ => f64::NEG_INFINITY,
    }
}

/// [`segments_at`] of a leaning wall: at every place along it the height at which its face, going up
/// as it leans, first meets the underside. None for an upright face.
fn leaning_segments(r: &Ctx, c: &Cand, side: f64, t: f64, shell: Option<f64>) -> Option<Vec<[f64; 4]>> {
    if c.lean.is_plain() || c.bulge != 0.0 || c.height < EPS {
        return None;
    }
    // m sideways per m up: the lean, and the taper of a face off the axis
    let out = c.lean.angle.tan() + side * (c.lean.top_scale - 1.0) / c.height;
    let far = out * (highest(r) - c.base);
    if !far.is_finite() || far * out <= 0.0 || far.abs() < 1e-4 {
        return None;
    }
    let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
    let len = (b - a).len();
    if len < EPS {
        return Some(vec![]);
    }
    let dir = (b - a) * (1.0 / len);
    let left = v2(-dir.y, dir.x);
    let steep = 1.0 / out.abs();
    let up = |u: f64| -> Option<f64> {
        let p = a + dir * u + left * side;
        let q = p + left * far;
        let ray = Cand { a: (p.x, p.y), b: (q.x, q.y), lean: crate::Lean::PLAIN, ..*c };
        let runs = runs_over(r, &ray, t, shell);
        // under the roof at `w` m out while this is positive
        let under = |p: &(f64, f64)| p.1 - (c.base + p.0 * steep);
        let first = runs.first().and_then(|r| r.first()).filter(|p| p.0 < 1e-9 && under(p) <= 0.0);
        if let Some(p) = first {
            return Some(p.1);
        }
        runs.iter().flat_map(|r| r.windows(2)).find_map(|w| {
            let (f, g) = (under(&w[0]), under(&w[1]));
            (f >= 0.0 && g <= 0.0).then(|| c.base + (w[0].0 + (w[1].0 - w[0].0) * if f - g > 0.0 { f / (f - g) } else { 0.0 }) * steep)
        })
    };
    // the planes of a roof give straight lines: a step is cut in half only where one breaks
    let near = if r.geom.is_some() { 1e-7 } else { 2e-3 };
    let n = ((len / 0.25).ceil() as usize).clamp(2, 400);
    let mut todo: Vec<((f64, Option<f64>), (f64, Option<f64>))> = vec![];
    let at: Vec<(f64, Option<f64>)> = (0..=n).map(|i| len * i as f64 / n as f64).map(|u| (u, up(u))).collect();
    todo.extend(at.windows(2).rev().map(|w| (w[0], w[1])));
    let mut segs: Vec<[f64; 4]> = vec![];
    while let Some((p, q)) = todo.pop() {
        let mids: Vec<(f64, Option<f64>)> = [0.31, 0.5, 0.77].iter().map(|k| p.0 + (q.0 - p.0) * k).map(|u| (u, up(u))).collect();
        if p.1.is_none() && q.1.is_none() && mids.iter().all(|m| m.1.is_none()) {
            continue;
        }
        if let (Some(z0), Some(z1)) = (p.1, q.1) {
            let s = [p.0, z0, q.0, z1];
            if mids.iter().all(|m| m.1.is_some_and(|z| (z - z_at(&s, m.0)).abs() < near)) {
                segs.push(s);
                continue;
            }
        }
        if q.0 - p.0 > EDGE {
            todo.push((mids[1], q));
            todo.push((p, mids[1]));
        }
    }
    let mut out: Vec<[f64; 4]> = vec![];
    for mut s in segs {
        if let Some(l) = out.last_mut() {
            let gap = s[0] - l[2];
            if gap < EPS && (s[1] - l[3]).abs() < near && (z_at(l, s[2]) - s[3]).abs() < near * ((s[2] - l[0]) / (l[2] - l[0])).max(1.0) {
                (l[2], l[3]) = (s[2], s[3]);
                continue;
            }
            // the break between two stretches: where their lines cross, or a step
            if gap > EPS && gap <= 4.0 * EDGE {
                let (f, g) = (z_at(l, l[2]) - z_at(&s, l[2]), z_at(l, s[0]) - z_at(&s, s[0]));
                let u = if f * g < 0.0 { l[2] + gap * f / (f - g) } else { (l[2] + s[0]) / 2.0 };
                (l[3], s[1]) = (z_at(l, u), z_at(&s, u));
                (l[2], s[0]) = (u, u);
            }
        }
        out.push(s);
    }
    Some(out)
}

/// The underside over the middle of the wall's thickness, which gives its volume under a slope;
/// over the axis where the two do not see the same length of roof.
fn middle(r: &Ctx, c: &Cand, core: bool) -> Vec<[f64; 4]> {
    let axis = segments(r, c, core);
    #[cfg(test)]
    if AXIS_TOPS.get() {
        return axis;
    }
    let side = (c.faces[0] + c.faces[1]) / 2.0;
    if c.on_axis || side.abs() < EPS {
        return axis;
    }
    let mid = segments_at(r, c, side, if core { r.ts } else { r.t }, None);
    // the stretches of the wall under the roof, whatever the faces cut them into
    let spans = |s: &[[f64; 4]]| {
        let mut all: Vec<(f64, f64)> = s.iter().map(|s| (s[0], s[2])).collect();
        all.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut out: Vec<(f64, f64)> = vec![];
        for (lo, hi) in all {
            match out.last_mut() {
                Some(l) if lo <= l.1 + 1e-6 => l.1 = l.1.max(hi),
                _ => out.push((lo, hi)),
            }
        }
        out
    };
    let (m, a) = (spans(&mid), spans(&axis));
    let same = m.len() == a.len() && m.iter().zip(&a).all(|(m, a)| (m.0 - a.0).abs() < 1e-6 && (m.1 - a.1).abs() < 1e-6);
    if same { mid } else { axis }
}

/// The same on the line `side` m to the left of the axis, `t` below the planes of the roof
/// (`shell`: the depth in a shell, None is its underside).
fn segments_at(r: &Ctx, c: &Cand, side: f64, t: f64, shell: Option<f64>) -> Vec<[f64; 4]> {
    if let Some(segs) = leaning_segments(r, c, side, t, shell) {
        return segs;
    }
    // continuous roof stretches separately: the top does not extend across a cutout or void
    let mut runs: Vec<Vec<(f64, f64)>> = vec![];
    for pc in c.pieces() {
        let part = runs_over(r, &c.straight(&pc).moved(side), t, shell);
        // stretch chord -> length along the axis
        runs.extend(part.into_iter().map(|run| run.into_iter().map(|(u, z)| (pc.u0 + u * pc.k, z)).collect()));
    }
    runs.iter()
        .flat_map(|run| run.windows(2))
        .filter(|w| w[1].0 - w[0].0 > EPS)
        .map(|w| [w[0].0, w[0].1, w[1].0, w[1].1])
        .collect()
}

fn z_at(s: &[f64; 4], u: f64) -> f64 {
    s[1] + (s[3] - s[1]) * (u - s[0]) / (s[2] - s[0])
}

/// How far a roof reaches past both sides of a wall that runs through its house, m: more than
/// the usual overhang, with which a lean-to roof can reach behind the facade it leans on.
const THROUGH: f64 = 1.0;

/// How far from a facade the walls that go off from its ends are looked at, m.
const FIRST: f64 = 2.0;

/// The roof lies on both sides of the wall, not only against it.
fn runs_through(r: &Ctx, c: &Cand) -> bool {
    let long = |side: f64| segments_at(r, c, side, r.t, None).iter().map(|s| s[2] - s[0]).sum::<f64>();
    let half = long(0.0) / 2.0;
    long(c.faces[0] - THROUGH) > half && long(c.faces[1] + THROUGH) > half
}

/// Share of the roof thickness left over a wall face, so that no edge lies in the roof's surface.
const COVER: f64 = 0.05;
/// A drop across the wall steeper than this is a step between two parts of a roof, not a slope.
const STEEPEST: f64 = 4.0;

/// The underside along the axis, kept below the top of the roof on both faces of the wall:
/// across a slope the low face of a wall thicker than the roof would come out of it.
fn covered(r: &Ctx, c: &Cand, core: bool) -> Vec<[f64; 4]> {
    let mut segs = middle(r, c, core);
    for side in c.faces {
        // on a slope the face comes out only where |side| * sin(slope) is over the thickness
        if segs.is_empty() || side.abs() <= (1.0 - COVER) * r.t {
            continue;
        }
        let depth = COVER * r.t;
        segs = below(segs, &segments_at(r, c, side, depth, Some(depth)), side.abs() * STEEPEST);
    }
    segs
}

/// `segs` lowered to `lid` where they rise above it by no more than `step`.
fn below(segs: Vec<[f64; 4]>, lid: &[[f64; 4]], step: f64) -> Vec<[f64; 4]> {
    let mut out = vec![];
    for s in segs {
        let mut us = vec![s[0], s[2]];
        for l in lid {
            let (lo, hi) = (l[0].max(s[0]), l[2].min(s[2]));
            if hi - lo < EPS {
                continue;
            }
            us.extend([lo, hi]);
            let (p, q) = (z_at(&s, lo) - z_at(l, lo), z_at(&s, hi) - z_at(l, hi));
            if p * q < 0.0 {
                us.push(lo + (hi - lo) * p / (p - q));
            }
        }
        us.sort_by(f64::total_cmp);
        us.dedup_by(|x, y| (*x - *y).abs() < EPS);
        let mut parts = vec![];
        let mut cut = false;
        for w in us.windows(2) {
            let m = (w[0] + w[1]) / 2.0;
            let low = lid.iter().filter(|l| l[0] <= m && m <= l[2]).min_by(|x, y| z_at(x, m).total_cmp(&z_at(y, m)));
            let from = match low {
                Some(l) if (EPS..=step).contains(&(z_at(&s, m) - z_at(l, m))) => {
                    cut = true;
                    l
                }
                _ => &s,
            };
            parts.push([w[0], z_at(from, w[0]), w[1], z_at(from, w[1])]);
        }
        if cut {
            out.extend(parts);
        } else {
            out.push(s);
        }
    }
    out
}

/// The top past the end `at` of the profile (`start`: before it) to `joint` m past the axis end,
/// as (u, h) in ascending u. A corner joint carries the body there; the top follows `r` down and never rises
/// above `end`, the height at that end. Past the edge of the roof its last slope goes on.
fn past_end(r: &Ctx, c: &Cand, core: bool, start: bool, joint: f64, (at, end): (f64, f64), slope: f64) -> Vec<(f64, f64)> {
    let len = c.len();
    // a wall may end a little past the roof: the profile then ends at the roof
    let reach = joint + if start { at } else { len - at };
    // a corner carries an arc on along its tangent
    let (from, dir) = match c.arc() {
        Some(ax) => (ax.point_at(at), ax.tangent_at(at)),
        None => {
            let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
            let dir = (b - a) * (1.0 / len);
            (a + dir * at, dir)
        }
    };
    let (p, q) = if start { (from - dir * reach, from) } else { (from, from + dir * reach) };
    let ext = Cand { a: (p.x, p.y), b: (q.x, q.y), bulge: 0.0, ..*c };
    // distance from the axis end outward -> height
    let mut run: Vec<(f64, f64)> = covered(r, &ext, core)
        .iter()
        .flat_map(|s| [(s[0], s[1]), (s[2], s[3])])
        .map(|(u, z)| (if start { reach - u } else { u }, z - c.base))
        .collect();
    if start {
        run.reverse();
    }
    // only what joins the end without a gap belongs to the same stretch of roof
    let mut out = vec![(0.0, end)];
    for (k, &(u, h)) in run.iter().enumerate() {
        let prev = if k == 0 { 0.0 } else { run[k - 1].0 };
        if u - prev > EPS && k % 2 == 0 {
            break;
        }
        out.push((u, h));
    }
    let &(u, h) = out.last().unwrap_or(&(0.0, end));
    if reach - u > EPS {
        let fall = if out.len() > 2 {
            let (v, g) = out[out.len() - 2];
            if u - v > EPS { (h - g) / (u - v) } else { 0.0 }
        } else {
            slope
        };
        out.push((reach, h + fall.min(0.0) * (reach - u)));
    }
    let mut out = clamp_top(&out, 0.0, reach, end);
    if start {
        out.reverse();
        out.iter_mut().for_each(|p| p.0 = at - p.0);
    } else {
        out.iter_mut().for_each(|p| p.0 += at);
    }
    out
}

/// The underside `r` would have over its plain openings, where `r` cuts the wall on both sides of
/// them: what the wall's top follows there. Not where a roof of `segs` or a slab of `caps` lies over it,
/// nor over an opening of the wall (`holes`) that would not fit under it: the wall stands up there.
fn across_openings<'h>(r: &Ctx, c: &Cand, core: bool, segs: &[(i64, [f64; 4])], caps: &[(f64, f64, f64)], holes: &dyn Fn() -> &'h [Hole]) -> Vec<[f64; 4]> {
    let Some(closed) = &r.closed else { return vec![] };
    let mut own: Vec<[f64; 4]> = segs.iter().filter(|s| s.0 == r.id).map(|s| s.1).collect();
    own.sort_by(|x, y| x[0].total_cmp(&y[0]));
    let whole = covered(closed, c, core);
    // the finish ends lowest: it decides for the core as well, so both stand up together
    let finish = if core { covered(closed, c, false) } else { whole.clone() };
    let taken: Vec<(f64, f64)> = segs.iter().map(|s| (s.1[0], s.1[2])).chain(caps.iter().map(|q| (q.0, q.1))).collect();
    let mut out = vec![];
    for (from, to) in own.windows(2).map(|w| (w[0][2], w[1][0])).filter(|g| g.1 - g.0 > 1e-6) {
        let parts: Vec<([f64; 4], f64, f64)> =
            whole.iter().map(|s| (*s, s[0].max(from), s[2].min(to))).filter(|p| p.2 - p.1 > EPS).collect();
        // a dormer, a shaft or the roof's own edge takes a part of the gap
        if parts.iter().map(|p| p.2 - p.1).sum::<f64>() < to - from - 1e-6 {
            continue;
        }
        let low = |h: &Hole| {
            let over = finish.iter().map(|s| (s, s[0].max(from).max(h.0), s[2].min(to).min(h.1))).filter(|p| p.2 - p.1 > EPS);
            over.map(|(s, lo, hi)| z_at(s, lo).min(z_at(s, hi))).fold(f64::MAX, f64::min)
        };
        if holes().iter().any(|h| c.base + h.2 > low(h) + 1e-9) {
            continue;
        }
        for (s, lo, hi) in parts {
            let mut us = vec![lo, hi];
            us.extend(taken.iter().flat_map(|q| [q.0, q.1]).filter(|u| *u > lo && *u < hi));
            us.sort_by(f64::total_cmp);
            for w in us.windows(2).filter(|w| w[1] - w[0] > EPS) {
                let m = (w[0] + w[1]) / 2.0;
                if !taken.iter().any(|q| q.0 <= m && m <= q.1) {
                    out.push([w[0], z_at(&s, w[0]), w[1], z_at(&s, w[1])]);
                }
            }
        }
    }
    out
}

/// A stretch along the edge of a roof shorter than this is only where its outline crosses the wall, m.
const CROSSING: f64 = 0.2;

/// `segs` without the stretches where a roof ends at the axis (at its outline or in an opening) and
/// another one lies higher over both sides of the wall: there the wall stands beside the first and
/// carries the second.
fn beside_edges(segs: Vec<(i64, [f64; 4])>, c: &Cand, roofs: &[&Ctx]) -> Vec<(i64, [f64; 4])> {
    if roofs.len() < 2 || segs.iter().all(|s| s.0 == segs[0].0) {
        return segs;
    }
    let lies = |r: &Ctx| [-TOUCH, TOUCH].map(|side| segments_at(r, c, side, r.t, None).iter().map(|s| (s[0], s[2])).collect::<Vec<_>>());
    let sides: Vec<(i64, [Vec<(f64, f64)>; 2])> = roofs.iter().map(|r| (r.id, lies(r))).collect();
    let on = |id: i64, m: f64| {
        let of = sides.iter().find(|s| s.0 == id);
        [0, 1].map(|k| of.is_some_and(|s| s.1[k].iter().any(|q| q.0 <= m && m <= q.1)))
    };
    let mut out = vec![];
    for (id, s) in &segs {
        let mut us = vec![s[0], s[2]];
        us.extend(sides.iter().flat_map(|q| q.1.iter().flatten()).flat_map(|q| [q.0, q.1]));
        us.extend(segs.iter().flat_map(|q| [q.1[0], q.1[2]]));
        us.retain(|u| (s[0]..=s[2]).contains(u));
        us.sort_by(f64::total_cmp);
        us.dedup_by(|x, y| (*x - *y).abs() < EPS);
        // (from, to, the wall stands beside the roof there)
        let mut parts: Vec<(f64, f64, bool)> = vec![];
        for w in us.windows(2) {
            let m = (w[0] + w[1]) / 2.0;
            let [left, right] = on(*id, m);
            let higher = |(o, q): &(i64, [f64; 4])| o != id && q[0] <= m && m <= q[2] && z_at(q, m) > z_at(s, m) + EPS && on(*o, m) == [true, true];
            let off = left != right && segs.iter().any(higher);
            match parts.last_mut() {
                Some(p) if p.2 == off => p.1 = w[1],
                _ => parts.push((w[0], w[1], off)),
            }
        }
        if !parts.iter().any(|p| p.2 && p.1 - p.0 > CROSSING) {
            out.push((*id, *s));
            continue;
        }
        out.extend(parts.iter().filter(|p| !p.2 || p.1 - p.0 <= CROSSING).map(|p| (*id, [p.0, z_at(s, p.0), p.1, z_at(s, p.1)])));
    }
    out
}

/// Top profile (u, h above the bottom) by the lowest of the roofs; None means the wall is not under a roof.
/// `now`: how far a corner joint carries the wall past the start and the end of its axis; None gives the shape of older versions.
/// `holes`: the openings of the wall, asked for only where a stretch comes down past the roof or in an opening of it.
/// `across`: the top goes on across the roof's plain openings, and at the edge of a roof up to a higher one.
fn profile<'h>(c: &Cand, roofs: &[&Ctx], core: bool, rl: &Rules, caps: &[(f64, f64, f64)], now: Option<[f64; 2]>, holes: &dyn Fn() -> &'h [Hole], across: bool) -> Option<(Vec<(f64, f64)>, i64)> {
    let len = c.len();
    if len < EPS {
        return None;
    }
    // a roof whose underside stays at or below the wall's base all along it (a lower annex roof
    // against an upper storey) stands beside the wall, not over it
    let over = |s: &[[f64; 4]]| s.iter().any(|s| s[1].max(s[3]) > c.base + rl.min_height.max(EPS) + EPS);
    let mut segs: Vec<(i64, [f64; 4])> = roofs
        .iter()
        .map(|r| (r.id, if now.is_some() { covered(r, c, core) } else { segments(r, c, core) }))
        .filter(|(_, s)| over(s))
        .flat_map(|(id, s)| s.into_iter().map(move |s| (id, s)))
        .collect();
    if now.is_some() && across {
        segs = beside_edges(segs, c, roofs);
    }
    if segs.is_empty() {
        return None;
    }
    // no roof lies there: these stretches do not count as covered
    let bridged: Vec<(i64, [f64; 4])> = roofs
        .iter()
        .filter(|_| now.is_some() && across)
        .flat_map(|r| across_openings(r, c, core, &segs, caps, holes).into_iter().map(|s| (r.id, s)))
        .collect();
    segs.extend(&bridged);
    let mut us = vec![0.0, len];
    for (_, s) in &segs {
        us.push(s[0]);
        us.push(s[2]);
    }
    // intersections of slopes of different roofs within a shared stretch
    for (i, (ri, a)) in segs.iter().enumerate() {
        for (rj, b) in &segs[i + 1..] {
            let (lo, hi) = (a[0].max(b[0]), a[2].min(b[2]));
            if ri == rj || hi - lo < EPS {
                continue;
            }
            let (da, db_) = (z_at(a, lo) - z_at(b, lo), z_at(a, hi) - z_at(b, hi));
            if da * db_ < 0.0 {
                us.push(lo + (hi - lo) * da / (da - db_));
            }
        }
    }
    us.retain(|u| *u >= -EPS && *u <= len + EPS);
    us.sort_by(f64::total_cmp);
    us.dedup_by(|x, y| (*x - *y).abs() < EPS);
    let flat = c.base + c.height;
    let mut pts: Vec<(f64, f64)> = vec![];
    let mut push = |u: f64, z: f64| {
        let h = z - c.base;
        match pts.last() {
            Some(l) if (l.0 - u).abs() < EPS && (l.1 - h).abs() < EPS => {}
            _ => pts.push((u, h)),
        }
    };
    let mut cover = 0.0;
    let mut by_roof: Vec<(i64, f64)> = vec![];
    let spans: Vec<(f64, f64, Option<&(i64, [f64; 4])>)> = us
        .windows(2)
        .map(|w| {
            let m = (w[0] + w[1]) / 2.0;
            let best = segs
                .iter()
                .filter(|(_, s)| s[0] - EPS <= m && m <= s[2] + EPS)
                .min_by(|x, y| z_at(&x.1, m).total_cmp(&z_at(&y.1, m)));
            (w[0], w[1], best)
        })
        .collect();
    // the top of a roof the wall runs through over a span at `u`, its end beside a stretch without a roof
    let lid = |span: Option<&(f64, f64, Option<&(i64, [f64; 4])>)>, u: f64| -> Option<f64> {
        let id = span?.2?.0;
        let r = roofs.iter().find(|r| r.id == id).filter(|r| c.of == Some(r.id) || runs_through(r, c))?;
        let tops = segments_at(r, c, 0.0, 0.0, Some(0.0));
        let near = tops.iter().filter(|s| s[0] - 1e-6 <= u && u <= s[2] + 1e-6);
        near.map(|s| z_at(s, u.clamp(s[0], s[2]))).max_by(f64::total_cmp)
    };
    // a wall that ends within a corner's depth past the roof has only its corner there
    let corner = |s: &(f64, f64, Option<&(i64, [f64; 4])>), end: usize| {
        s.2.is_none() && s.1 - s.0 <= now.map_or(0.0, |j| j[end] + EPS) && !caps.iter().any(|q| q.0 < s.1 && q.1 > s.0)
    };
    let from = spans.iter().take(1).filter(|s| corner(s, 0)).count();
    let to = spans.len() - spans.iter().skip(1).rev().take(1).filter(|s| corner(s, 1)).count();
    let ends = spans.len();
    let spans = &spans[from..to];
    for (k, &(ua, ub, best)) in spans.iter().enumerate() {
        if let Some((r, s)) = best {
            let m = (ua + ub) / 2.0;
            if !bridged.iter().any(|(_, b)| b[0] <= m && m <= b[2]) {
                cover += ub - ua;
                match by_roof.iter_mut().find(|e| e.0 == *r) {
                    Some(e) => e.1 += ub - ua,
                    None => by_roof.push((*r, ub - ua)),
                }
            }
            push(ua, z_at(s, ua));
            push(ub, z_at(s, ub));
            continue;
        }
        let before = k.checked_sub(1).and_then(|i| lid(spans.get(i), ua));
        let after = lid(spans.get(k + 1), ub);
        // where other walls go on from the stretch it is the facade of a building behind the roof
        let first = k == 0 && from == 0;
        let last = k + 1 == spans.len() && to == ends;
        let met = |j: [f64; 2]| (j[0] > 0.0 && !last) || (j[1] > 0.0 && !first);
        let free = now.is_some_and(|j| !met(j));
        let beside = before.into_iter().chain(after).max_by(f64::total_cmp).filter(|_| free).map_or(flat, |z| z.min(flat));
        // an opening that would not fit under the lowered top keeps the stretch at its height
        let cut = beside < flat && holes().iter().any(|h| h.0 < ub - EPS && h.1 > ua + EPS && c.base + h.2 > beside + 1e-9);
        let beside = if cut { flat } else { beside };
        // under a slab of the next storey the wall still reaches the slab
        let mut cuts = vec![ua, ub];
        cuts.extend(caps.iter().flat_map(|q| [q.0, q.1]).filter(|u| *u > ua + EPS && *u < ub - EPS));
        cuts.sort_by(f64::total_cmp);
        for w in cuts.windows(2) {
            let m = (w[0] + w[1]) / 2.0;
            let z = if caps.iter().any(|q| q.0 <= m && m <= q.1) { flat } else { beside };
            push(w[0], z);
            push(w[1], z);
        }
    }
    // the wall is below the minimum height everywhere (the roof is under its base): not under this roof
    let of_house = by_roof.iter().any(|e| c.of == Some(e.0));
    if (cover < rl.min_cover * len && !of_house) || pts.iter().all(|p| p.1 < rl.min_height - EPS) {
        return None;
    }
    // the next storey's slab above the wall: the top is no higher than it, above it are that storey's walls;
    // when it hits the base, the wall stays at the minimum height instead of losing its trim
    for &(u0, u1, z) in caps {
        pts = clamp_top(&pts, u0, u1, z - c.base);
    }
    for p in pts.iter_mut() {
        // a profile needs a positive height: a zero minimum still leaves a hair
        p.1 = p.1.max(rl.min_height).max(1e-6);
    }
    let mut joints = now.unwrap_or([0.0; 2]).map(|j| j.min(len));
    for (j, more) in joints.iter_mut().zip(c.spread).filter(|(j, _)| **j > EPS) {
        *j += more;
    }
    if joints.iter().any(|j| *j > EPS) {
        let least = rl.min_height.max(1e-6);
        let mut side = |start: bool| {
            let joint = joints[usize::from(!start)];
            if joint <= EPS {
                return;
            }
            let span = if start { spans.first() } else { spans.last() };
            let (Some((_, _, Some((id, s)))), Some(&end)) = (span, if start { pts.first() } else { pts.last() }) else { return };
            let Some(r) = roofs.iter().find(|r| r.id == *id) else { return };
            let slope = (s[3] - s[1]) / (s[2] - s[0]) * if start { -1.0 } else { 1.0 };
            let more = past_end(r, c, core, start, joint, end, slope);
            if more.iter().all(|p| p.1 >= end.1 - 1e-6) {
                return;
            }
            let more = more.into_iter().map(|p| (p.0, p.1.max(least)));
            pts = if start { more.chain(pts.iter().copied()).collect() } else { pts.iter().copied().chain(more).collect() };
        };
        side(true);
        side(false);
        pts.dedup_by(|x, y| (x.0 - y.0).abs() < EPS && (x.1 - y.1).abs() < EPS);
    }
    // collinear points
    let mut i = 1;
    while i + 1 < pts.len() {
        let (p, q, r) = (pts[i - 1], pts[i], pts[i + 1]);
        if ((q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)).abs() < 1e-12 && q.0 > p.0 && r.0 > q.0 {
            pts.remove(i);
        } else {
            i += 1;
        }
    }
    let primary = by_roof.iter().max_by(|x, y| x.1.total_cmp(&y.1))?.0;
    Some((pts, primary))
}

/// An opening: its start and end along the axis, its head above the bottom of the wall.
type Hole = (f64, f64, f64);

/// The head of an opening from its sill, height and the lean of its wall in the columns from `at`: a
/// leaning wall carries its openings along its surface.
fn head(r: &rusqlite::Row, at: usize) -> Result<f64, rusqlite::Error> {
    Ok(r.get::<_, f64>(at)? + r.get::<_, f64>(at + 1)? * r.get::<_, f64>(at + 2)?.cos())
}

fn holes_of(db: &Connection, wall: i64) -> Result<Vec<Hole>, Error> {
    let mut st = db.prepare_cached(
        "SELECT o.along, o.along + o.width, o.sill, o.height, CASE WHEN w.bulge = 0 THEN coalesce(w.lean, 0) ELSE 0 END \
         FROM opening o JOIN wall w ON w.id = o.wall WHERE o.wall=?1",
    )?;
    let rows = st.query_map([wall], |r| Ok((r.get(0)?, r.get(1)?, head(r, 2)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// An opening that can change the trimmed top of its wall.
pub(crate) struct Cause {
    wall: i64,
    hole: Hole,
    /// It stood in a stretch of full height before an edit; otherwise it rises above the top now.
    left: bool,
}

fn cause(db: &Connection, opening: i64, left: bool) -> Result<Option<Cause>, Error> {
    use rusqlite::OptionalExtension;
    let row: Option<(i64, Hole, f64, String)> = db
        .prepare_cached(
            "SELECT w.id, o.along, o.along + o.width, o.sill, o.height, CASE WHEN w.bulge = 0 THEN coalesce(w.lean, 0) ELSE 0 END, \
             w.height, w.top_profile FROM opening o \
             JOIN wall w ON w.id = o.wall WHERE o.id=?1 AND w.top_auto=1 AND w.top_profile IS NOT NULL",
        )?
        .query_row([opening], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, head(r, 3)?), r.get(6)?, r.get(7)?)))
        .optional()?;
    let Some((wall, hole, height, text)) = row else { return Ok(None) };
    let Some(top) = crate::walls::parse_top_profile(&text) else { return Ok(None) };
    let full = |p: &(f64, f64, f64, f64)| (p.1 - height).abs() < EPS && (p.3 - height).abs() < EPS;
    let counts = if left { ddc_geom::top::pieces(&top, hole.0, hole.1).iter().any(full) } else { !under(&hole, &top) };
    Ok(counts.then_some(Cause { wall, hole, left }))
}

fn under(h: &Hole, top: &[(f64, f64)]) -> bool {
    h.2 <= ddc_geom::top::min_height(top, h.0, h.1) + 1e-9
}

/// Asked before an opening is moved, resized or deleted: its stretch of the wall may come down
/// afterwards, see [`sync_openings`].
pub(crate) fn opening_leaves(db: &Connection, opening: i64) -> Result<Option<Cause>, Error> {
    cause(db, opening, true)
}

/// The tops of the walls whose openings were edited: a stretch rises for one of `openings` above
/// it and comes down when one of `left` was all that kept it up. Any other top stays as it is.
pub(crate) fn sync_openings(
    db: &Connection,
    inv: Inv,
    openings: impl IntoIterator<Item = i64>,
    left: impl IntoIterator<Item = Cause>,
) -> Result<Inv, Error> {
    let mut why: Vec<Cause> = left.into_iter().collect();
    for id in openings {
        why.extend(cause(db, id, false)?);
    }
    if why.is_empty() {
        return Ok(inv);
    }
    let mut walls: Vec<i64> = why.iter().map(|w| w.wall).collect();
    walls.sort_unstable();
    walls.dedup();
    sync_after(db, inv, Some(&walls), &[], &[], &[], &why)
}

/// A gap between a wall face and the roof edge that still counts as touching, m.
const TOUCH: f64 = 0.02;
/// The steepest roof still called flat (rise over run): the walls around it are parapets.
const FLAT: f64 = 0.05;

fn sloping(r: &Ctx) -> bool {
    if let Some(sh) = &r.shell {
        const N: usize = 8;
        let ((u0, u1), (v0, v1)) = (sh.surf.domain_u(), sh.surf.domain_v());
        return (0..=N * (N + 2)).map(|i| [(i % (N + 1)) as f64 / N as f64, (i / (N + 1)) as f64 / N as f64]).any(|q| {
            let n = sh.surf.normal(u0 + (u1 - u0) * q[0], v0 + (v1 - v0) * q[1]);
            sh.trim.keeps(q) && n.is_some_and(|n| n.x.hypot(n.y) > FLAT * n.z.abs())
        });
    }
    let Some(g) = &r.geom else { return false };
    g.faces.iter().filter(|f| f.sloped).any(|f| {
        let n = f.pts.iter().zip(f.pts.iter().cycle().skip(1)).fold(ddc_geom::v3(0.0, 0.0, 0.0), |n, (p, q)| n + p.cross(*q));
        n.x.hypot(n.y) > FLAT * n.z.abs()
    })
}

/// A wall as its neighbours see it.
struct Line {
    id: i64,
    a: ddc_geom::V2,
    b: ddc_geom::V2,
    t: f64,
    arc: bool,
    /// Elevation of the drawn height, whatever cuts it.
    top: f64,
    /// Tangent of its lean to the left; 0 for an arc.
    out: f64,
}

/// The walls of a level, found by place.
struct Lines {
    /// First the walls, then the curtain walls by their negative ids: these only show a building.
    all: Vec<Line>,
    walls: usize,
    grid: Grid,
    /// The thickest of them, m: only how far to look, each pair is judged by its own thicknesses.
    most: f64,
}

/// The walls in line with a wall, end to end: how far they reach along it (it is 0..len).
struct Row {
    lo: f64,
    hi: f64,
    walls: Vec<usize>,
}

/// Depth of a curtain wall profile across the wall, m.
fn depth(s: &ddc_geom::curtain::Section) -> f64 {
    match s {
        ddc_geom::curtain::Section::None => 0.0,
        ddc_geom::curtain::Section::Rect { d, .. } | ddc_geom::curtain::Section::Circle { d } => *d,
    }
}

impl Lines {
    fn load(db: &Connection, level: i64) -> Result<Self, Error> {
        #[cfg(test)]
        READS.with(|n| n.set(n.get() + 1));
        let mut st = db.prepare_cached("SELECT wtype, total(thickness) FROM wall_type_layer GROUP BY wtype")?;
        let types: std::collections::HashMap<i64, f64> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let mut st = db.prepare_cached(
            "SELECT w.id, w.ax, w.ay, w.bx, w.by, w.wtype, w.bulge, l.elevation + w.base_offset + w.height, \
             CASE WHEN w.bulge = 0 THEN coalesce(w.lean, 0) ELSE 0 END \
             FROM wall w JOIN level l ON l.id = w.level WHERE w.level=?1 ORDER BY w.id",
        )?;
        let mut all: Vec<Line> = st
            .query_map([level], |r| {
                Ok(Line {
                    id: r.get(0)?,
                    a: v2(r.get(1)?, r.get(2)?),
                    b: v2(r.get(3)?, r.get(4)?),
                    t: types.get(&r.get(5)?).copied().unwrap_or(0.0),
                    arc: r.get::<_, f64>(6)? != 0.0,
                    top: r.get(7)?,
                    out: r.get::<_, f64>(8)?.tan(),
                })
            })?
            .collect::<Result<_, _>>()?;
        let walls = all.len();
        let mut st = db.prepare_cached(
            "SELECT c.id, c.ax, c.ay, c.bx, c.by, c.mullion_border, c.mullion_in, c.bulge, l.elevation + c.base_offset + c.height \
             FROM curtain_wall c JOIN level l ON l.id = c.level WHERE c.level=?1 ORDER BY c.id",
        )?;
        let deep = |t: String| crate::curtain::parse_section(&t).map_or(0.0, |s| depth(&s));
        let glass = st.query_map([level], |r| {
            Ok(Line {
                id: -r.get::<_, i64>(0)?,
                a: v2(r.get(1)?, r.get(2)?),
                b: v2(r.get(3)?, r.get(4)?),
                t: deep(r.get(5)?).max(deep(r.get(6)?)),
                arc: r.get::<_, f64>(7)? != 0.0,
                top: r.get(8)?,
                out: 0.0,
            })
        })?;
        for l in glass {
            all.push(l?);
        }
        let grid = Grid::new(&all.iter().map(|l| Some(around(&[l.a, l.b], 0.0))).collect::<Vec<_>>());
        let most = all.iter().fold(0.0, |m: f64, l| m.max(l.t));
        Ok(Lines { all, walls, grid, most })
    }

    /// The walls within reach of the box around `pts`.
    fn near(&self, pts: &[ddc_geom::V2], t: f64) -> Vec<usize> {
        let mut found = self.near_any(pts, t);
        found.retain(|i| *i < self.walls);
        found
    }

    /// The same with the curtain walls.
    fn near_any(&self, pts: &[ddc_geom::V2], t: f64) -> Vec<usize> {
        self.grid.query(around(pts, t.max(self.most) + EPS))
    }

    /// How far the walls met at the start and the end of the axis of `c`, none of `but`, can carry its body on;
    /// 0 where it meets none.
    fn joints(&self, c: &Cand, but: Option<&std::collections::HashSet<i64>>) -> [f64; 2] {
        let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
        let (own, len) = (c.faces[1] - c.faces[0], (b - a).len());
        if len < EPS {
            return [0.0; 2];
        }
        let dir = (b - a) * (1.0 / len);
        [a, b].map(|e| {
            let mut far = 0.0f64;
            for o in self.near(&[e], own).into_iter().map(|i| &self.all[i]).filter(|o| o.id != c.id && !but.is_some_and(|but| but.contains(&o.id))) {
                let d = o.b - o.a;
                let l = d.len();
                if l < EPS || (e - (o.a + d * ((e - o.a).dot(d) / (l * l)).clamp(0.0, 1.0))).len() > own.max(o.t) + EPS {
                    continue;
                }
                let (sin, cos) = (dir.cross(d).abs() / l, dir.dot(d).abs() / l);
                far = far.max(if c.bulge != 0.0 || o.arc {
                    own.max(o.t)
                } else if sin < 0.05 {
                    f64::MIN_POSITIVE // in line: the bodies butt at the axis end, but the wall goes on
                } else {
                    ((o.t + own * cos) / sin).min(2.0 * (o.t + own))
                });
            }
            far
        })
    }

    /// How far the leaning wall `c` goes past the start and the end of its axis `top` m above its base: there the
    /// leaning axes of the walls it meets cross further out than at the base.
    fn spreads(&self, c: &Cand, top: f64) -> [f64; 2] {
        let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
        let (own, len) = (c.faces[1] - c.faces[0], (b - a).len());
        if len < EPS || c.bulge != 0.0 {
            return [0.0; 2];
        }
        let dir = (b - a) * (1.0 / len);
        let left = v2(-dir.y, dir.x);
        let mine = c.lean.angle.tan();
        [(a, -1.0), (b, 1.0)].map(|(e, way)| {
            let mut far = 0.0f64;
            for o in self.near(&[e], own).into_iter().map(|i| &self.all[i]).filter(|o| o.id != c.id && !o.arc) {
                let d = o.b - o.a;
                let l = d.len();
                if l < EPS || (e - (o.a + d * ((e - o.a).dot(d) / (l * l)).clamp(0.0, 1.0))).len() > own.max(o.t) + EPS {
                    continue;
                }
                let n = v2(-d.y, d.x) * (1.0 / l);
                let across = dir.dot(n);
                if across.abs() >= 0.05 {
                    far = far.max(way * top * (o.out - mine * left.dot(n)) / across);
                }
            }
            far
        })
    }

    /// The row of the wall `id`, as if the walls `but` were not there.
    fn row(&self, id: i64, a: ddc_geom::V2, b: ddc_geom::V2, t: f64, but: Option<&std::collections::HashSet<i64>>) -> Row {
        self.row_of(id, a, b, t, but, Self::near)
    }

    fn row_of(
        &self,
        id: i64,
        a: ddc_geom::V2,
        b: ddc_geom::V2,
        t: f64,
        but: Option<&std::collections::HashSet<i64>>,
        near: fn(&Self, &[ddc_geom::V2], f64) -> Vec<usize>,
    ) -> Row {
        let len = (b - a).len();
        let mut row = Row { lo: 0.0, hi: len, walls: vec![] };
        if len < EPS {
            return row;
        }
        let dir = (b - a) * (1.0 / len);
        let left = v2(-dir.y, dir.x);
        loop {
            let found = row.walls.len();
            for i in near(self, &[a + dir * row.lo, a + dir * row.hi], t) {
                let o = &self.all[i];
                let tol = t.max(o.t) + EPS;
                let (p, q) = (o.a - a, o.b - a);
                let (lo, hi) = (p.dot(dir).min(q.dot(dir)), p.dot(dir).max(q.dot(dir)));
                if o.id == id || but.is_some_and(|but| but.contains(&o.id)) || p.dot(left).abs().max(q.dot(left).abs()) > tol || lo > row.hi + tol || hi < row.lo - tol || row.walls.contains(&i) {
                    continue;
                }
                (row.lo, row.hi) = (row.lo.min(lo), row.hi.max(hi));
                row.walls.push(i);
            }
            if row.walls.len() == found {
                return row;
            }
        }
    }

    /// Another wall, none of `but`, meets the wall `c` or its row and goes on to the side `to`.
    fn meets(&self, c: &Cand, row: &Row, to: ddc_geom::V2, but: Option<&std::collections::HashSet<i64>>) -> bool {
        self.meets_one(c, row, to, |o| !but.is_some_and(|but| but.contains(&o.id)))
    }

    /// The same for a wall that is `like` the one sought.
    fn meets_one(&self, c: &Cand, row: &Row, to: ddc_geom::V2, like: impl Fn(&Line) -> bool) -> bool {
        let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
        let dir = (b - a) * (1.0 / (b - a).len());
        let own = c.faces[1] - c.faces[0];
        self.near(&[a + dir * row.lo, a + dir * row.hi], own).into_iter().map(|i| &self.all[i]).any(|o| {
            if o.id == c.id || !like(o) {
                return false;
            }
            let tol = own.max(o.t) + EPS;
            let (p, q) = (o.a - a, o.b - a);
            let (dp, dq) = (p.dot(to), q.dot(to));
            if dp.max(dq) <= tol {
                return false;
            }
            let near = if dp * dq < 0.0 {
                p + (q - p) * (dp / (dp - dq))
            } else if dp.abs() <= dq.abs() {
                p
            } else {
                q
            };
            near.dot(to).abs() <= tol && (row.lo - tol..=row.hi + tol).contains(&near.dot(dir))
        })
    }

    /// At the end `e` of a row a wall as high as `top` goes off to the side `to`, clear of the roof `r`,
    /// and none goes to the other side: a building stands on this side and turns its corner here.
    fn corner_of_building(&self, e: ddc_geom::V2, to: ddc_geom::V2, own: f64, top: f64, r: &Ctx, but: &std::collections::HashSet<i64>) -> bool {
        let (mut away, mut across) = (false, false);
        for o in self.near_any(&[e], own).into_iter().map(|i| &self.all[i]) {
            let tol = own.max(o.t) + EPS;
            let (d, l) = (o.b - o.a, (o.b - o.a).len());
            if but.contains(&o.id) || o.arc || l < EPS || o.top < top - TOUCH || (e - (o.a + d * ((e - o.a).dot(d) / (l * l)).clamp(0.0, 1.0))).len() > tol {
                continue;
            }
            let (p, q) = ((o.a - e).dot(to), (o.b - e).dot(to));
            across = across || p.min(q) < -tol;
            if p.max(q) > tol {
                // its first metres: the roof over them is the roof of the building, not one beside it
                let (near, far) = if p < q { (o.a, o.b) } else { (o.b, o.a) };
                let far = near + (far - near) * (FIRST / l).min(1.0);
                let start = Cand { id: o.id, level: 0, a: (near.x, near.y), b: (far.x, far.y), bulge: 0.0, base: 0.0, height: 0.0, auto: 0, top_roof: None, faces: [0.0; 2], of: None, lean: crate::Lean::PLAIN, spread: [0.0; 2], on_axis: false };
                let under: f64 = segments(r, &start, false).iter().map(|s| s[2] - s[0]).sum();
                away = away || under < start.len() / 2.0;
            }
        }
        away && !across
    }

    /// The walls that meet a wall of `ids`, and those in line with them: what they belong to can
    /// change with it.
    fn neighbours(&self, ids: &std::collections::HashSet<i64>) -> Vec<i64> {
        self.neighbours_of(ids, Self::near)
    }

    fn neighbours_of(&self, ids: &std::collections::HashSet<i64>, near: fn(&Self, &[ddc_geom::V2], f64) -> Vec<usize>) -> Vec<i64> {
        let mut out = std::collections::BTreeSet::new();
        for s in self.all.iter().filter(|l| ids.contains(&l.id)) {
            for i in near(self, &[s.a, s.b], s.t) {
                let o = &self.all[i];
                if ids.contains(&o.id) || !overlaps(around(&[s.a, s.b], s.t.max(o.t)), around(&[o.a, o.b], 0.0)) || !out.insert(o.id) {
                    continue;
                }
                out.extend(self.row_of(o.id, o.a, o.b, o.t, None, near).walls.into_iter().map(|k| self.all[k].id));
            }
        }
        out.into_iter().filter(|w| !ids.contains(w)).collect()
    }
}

/// The box around `pts`, `by` wider on each side.
fn around(pts: &[ddc_geom::V2], by: f64) -> [f64; 4] {
    let b = pts.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
        [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
    });
    [b[0] - by, b[1] - by, b[2] + by, b[3] + by]
}

/// A wall whose axis lies just outside a sloping roof while its body touches the edge along its
/// length (a roof drawn on the inner faces): the axis moved onto that edge, which the top follows.
/// Only a wall of the building under the roof: walls meet it (or the row it stands in) from the
/// roof's side and none from the other side. In doubt it keeps its top: a facade behind an annex,
/// a fire wall, a wall that stands alone.
/// `new`: the walls just drawn next to `c`; it is attached only when it takes them to show it.
fn beside(ws: &Lines, c: &Cand, roofs: &[&Ctx], rl: &Rules, new: Option<&std::collections::HashSet<i64>>) -> Option<Cand> {
    let len = c.len();
    if c.bulge != 0.0 || len < EPS {
        return None;
    }
    let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
    let dir = (b - a) * (1.0 / len);
    let left = v2(-dir.y, dir.x);
    let mut row = None;
    for r in roofs.iter().filter(|r| sloping(r)) {
        if !segments(r, c, false).is_empty() {
            continue;
        }
        for (face, out) in [(c.faces[0], -1.0), (c.faces[1], 1.0)] {
            let to = face + out * TOUCH;
            let covered: f64 = segments_at(r, c, to, r.t, None).iter().map(|s| s[2] - s[0]).sum();
            if covered < rl.min_cover * len {
                continue;
            }
            let own = c.faces[1] - c.faces[0];
            let row = row.get_or_insert_with(|| ws.row(c.id, a, b, own, None));
            let roof_side = left * out;
            if ws.meets(c, row, left * -out, None) || !ws.meets(c, row, roof_side, None) {
                continue;
            }
            if new.is_some() && ws.meets(c, &ws.row(c.id, a, b, own, new), roof_side, new) {
                continue;
            }
            let d = left * to;
            return Some(Cand {
                a: (c.a.0 + d.x, c.a.1 + d.y),
                b: (c.b.0 + d.x, c.b.1 + d.y),
                faces: [c.faces[0] - to, c.faces[1] - to],
                ..*c
            });
        }
    }
    None
}

/// A wall that rises above a sloping roof and runs out from under it with a free end, in a row of
/// walls that stands under that roof: the row is judged as one wall. Along the edge of the roof
/// (a gable) the house must show itself: walls meet the row from the roof's side only, and the
/// row holds a wall of the roof's height or the walls that meet it are as high as this one.
/// `new`: as in [`beside`].
fn in_line(ws: &Lines, c: &Cand, roofs: &[&Ctx], rl: &Rules, new: Option<&std::collections::HashSet<i64>>) -> Option<Cand> {
    let len = c.len();
    if c.bulge != 0.0 || len < EPS {
        return None;
    }
    let share = |s: &[[f64; 4]]| s.iter().map(|s| s[2] - s[0]).sum::<f64>();
    let high = |s: &[[f64; 4]]| s.iter().fold(f64::NEG_INFINITY, |m, s| m.max(s[1]).max(s[3]));
    let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
    let dir = (b - a) * (1.0 / len);
    let left = v2(-dir.y, dir.x);
    let own = c.faces[1] - c.faces[0];
    let shows = |r: &Ctx, but: Option<&std::collections::HashSet<i64>>| {
        let along = |row: &Row| {
            let (p, q) = (a + dir * row.lo, a + dir * row.hi);
            Cand { a: (p.x, p.y), b: (q.x, q.y), ..*c }
        };
        // a wall below the roof that does not stand under it (a fence, a garden wall) tells nothing
        let row = ws.row(c.id, a, b, own, but);
        let edge = segments(r, &along(&row), false).iter().fold(f64::INFINITY, |m, s| m.min(s[1]).min(s[3]));
        let fence = |o: &Line| {
            let l = Cand { a: (o.a.x, o.a.y), b: (o.b.x, o.b.y), ..*c };
            o.top < edge && share(&segments(r, &l, false)) < rl.min_cover * l.len()
        };
        let mut none: std::collections::HashSet<i64> = but.cloned().unwrap_or_default();
        none.extend(row.walls.iter().map(|&i| &ws.all[i]).filter(|o| fence(o)).map(|o| o.id));
        let row = ws.row(c.id, a, b, own, Some(&none));
        let whole = along(&row);
        let over = segments(r, &whole, false);
        if share(&over) < rl.min_cover * whole.len() {
            return false;
        }
        if runs_through(r, &whole) {
            return true;
        }
        let half = share(&over) / 2.0;
        let on = |side: f64| share(&segments_at(r, &whole, side, r.t, None)) > half;
        let to = match (on(c.faces[0] - THROUGH), on(c.faces[1] + THROUGH)) {
            (true, false) => left * -1.0,
            (false, true) => left,
            _ => return false,
        };
        let there = |o: &Line| !none.contains(&o.id);
        if ws.meets_one(c, &row, to * -1.0, |o| there(o) && !fence(o)) || !ws.meets_one(c, &row, to, there) {
            return false;
        }
        let low = row.walls.iter().map(|&i| &ws.all[i]).any(|o| {
            let l = Cand { a: (o.a.x, o.a.y), b: (o.b.x, o.b.y), ..*c };
            let s = segments(r, &l, false);
            share(&s) >= rl.min_cover * l.len() && o.top <= high(&s) + rl.reach
        });
        low || ws.meets_one(c, &row, to, |o| there(o) && o.top >= c.base + c.height - TOUCH)
    };
    for r in roofs.iter().filter(|r| sloping(r)) {
        let segs = segments(r, c, false);
        let (from, to) = segs.iter().fold((len, 0.0f64), |(p, q), s| (p.min(s[0]), q.max(s[2])));
        // over the wall's base, in one stretch, and sticking out
        let out = [from > TOUCH, len - to > TOUCH];
        if high(&segs) <= c.base + rl.min_height.max(EPS) + EPS || out == [false; 2] || to - from - share(&segs) > 1e-6 {
            continue;
        }
        // above the roof where it leaves it; a short piece above all of the roof over it, so that nothing rises
        let flat = c.base + c.height;
        let leaves = |e: usize| segs.iter().any(|s| if e == 0 { s[0] - from < EPS && flat > s[1] } else { to - s[2] < EPS && flat > s[3] });
        if (share(&segs) < rl.min_cover * len && flat < high(&segs)) || (0..2).any(|e| out[e] && !leaves(e)) {
            continue;
        }
        let free = ws.joints(c, None).map(|j| j == 0.0);
        if (0..2).any(|e| out[e] && !free[e]) || !shows(r, None) || new.is_some_and(|new| shows(r, Some(new))) {
            continue;
        }
        return Some(Cand { of: Some(r.id), ..*c });
    }
    None
}

/// A parapet: the wall rises past the flat roof `r`, which ends at it (`near`: the roofs around it,
/// so that a wall under the seam of two flat roofs is none).
fn parapet(c: &Cand, r: &Ctx, near: &[&Ctx], rl: &Rules) -> bool {
    if sloping(r) || segments(r, c, false).is_empty() {
        return false;
    }
    let high = segments_at(r, c, 0.0, 0.0, Some(0.0)).iter().fold(f64::NEG_INFINITY, |m, s| m.max(s[1]).max(s[3]));
    let covered = |o: &Ctx, side: f64| segments_at(o, c, side, o.t, None).iter().map(|s| s[2] - s[0]).sum::<f64>();
    let ends = |side: f64| near.iter().all(|o| covered(o, side) < rl.min_cover * c.len());
    c.base + c.height > high + TOUCH && (ends(c.faces[0] - TOUCH) || ends(c.faces[1] + TOUCH))
}

/// The facade of a building that rises above the roof `r`, which only leans on it: the roof lies on
/// one side, and from both ends of the row equally high walls go off to the other. One such wall is no
/// evidence. `but`: walls taken as not there.
fn facade(ws: &Lines, c: &Cand, r: &Ctx, but: Option<&std::collections::HashSet<i64>>) -> bool {
    let len = c.len();
    if c.bulge != 0.0 || len < EPS {
        return false;
    }
    let share = |side: f64| segments_at(r, c, side, r.t, None).iter().map(|s| s[2] - s[0]).sum::<f64>();
    let top = c.base + c.height;
    let skin = segments_at(r, c, 0.0, 0.0, Some(0.0)).iter().fold(f64::NEG_INFINITY, |m, s| m.max(s[1]).max(s[3]));
    let half = share(0.0) / 2.0;
    if half < EPS || top <= skin + TOUCH {
        return false;
    }
    let (a, b) = (v2(c.a.0, c.a.1), v2(c.b.0, c.b.1));
    let dir = (b - a) * (1.0 / len);
    let left = v2(-dir.y, dir.x);
    let reaches = |by: f64| (share(c.faces[0] - by) > half, share(c.faces[1] + by) > half);
    // a canopy may end before that: then the roof lies on the side where it goes further out
    let away = match [THROUGH, 0.75 * THROUGH, 0.5 * THROUGH, 0.25 * THROUGH, TOUCH].into_iter().map(reaches).find(|q| q.0 || q.1) {
        Some((true, false)) => left,
        Some((false, true)) => left * -1.0,
        _ => return false,
    };
    let own = c.faces[1] - c.faces[0];
    // lower walls in line (a fence, the wall of an annex) are not its row
    let mut none = but.cloned().unwrap_or_default();
    none.extend(ws.row_of(c.id, a, b, own, but, Lines::near_any).walls.iter().map(|&i| &ws.all[i]).filter(|o| o.top < top - TOUCH).map(|o| o.id));
    let row = ws.row_of(c.id, a, b, own, Some(&none), Lines::near_any);
    none.extend(row.walls.iter().map(|&i| ws.all[i].id));
    none.insert(c.id);
    [row.lo, row.hi].iter().all(|&u| ws.corner_of_building(a + dir * u, away, own, top, r, &none))
}

fn release(db: &Connection, inv: Inv, w: i64) -> Result<Inv, Error> {
    let inv = snap(db, inv, w)?;
    db.execute(
        "UPDATE wall SET top_profile=NULL, top_core=NULL, top_roof=NULL, top_auto=0 WHERE id=?1",
        [w],
    )?;
    Ok(inv)
}

/// From this many walls in one sync the roofs are found through a grid of their plan boxes.
const GRID_FROM: usize = 32;
/// Side of a grid cell, m.
const CELL: f64 = 20.0;

thread_local! {
    /// (walls measured against a roof, wall-roof pairs measured) since the last [`take_counts`].
    static COUNTS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    /// How often the walls of a level were read for their neighbours.
    #[cfg(test)]
    pub(crate) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How often the shape of a roof was built.
    #[cfg(test)]
    pub(crate) static SHAPES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The work counters of this thread since the last call, reset: a guard against a sync that
/// measures walls against roofs far from them.
pub(crate) fn take_counts() -> (usize, usize) {
    COUNTS.with(|n| n.replace((0, 0)))
}

/// Plan box of a roof: its faces, or the plan box of a shell.
fn plan_box(c: &Ctx) -> Option<[f64; 4]> {
    if let Some(sh) = &c.shell {
        return Some(sh.bb);
    }
    let g = c.geom.as_ref()?;
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in g.faces.iter().flat_map(|f| &f.pts) {
        b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
    }
    (b[0] <= b[2]).then_some(b)
}

/// Plan box of a wall axis; a leaning wall goes out of it at its top, an arc bulges out of its chord box by at most |bulge| * chord / 2.
fn wall_box(c: &Cand) -> [f64; 4] {
    let arc = c.bulge.abs() * ((c.b.0 - c.a.0).abs() + (c.b.1 - c.a.1).abs()) / 2.0;
    let half = c.faces[0].abs().max(c.faces[1].abs());
    let s = arc + c.lean.angle.tan().abs() * (c.height + 1.0) + half * (c.lean.top_scale - 1.0).max(0.0) + EPS;
    [c.a.0.min(c.b.0) - s, c.a.1.min(c.b.1) - s, c.a.0.max(c.b.0) + s, c.a.1.max(c.b.1) + s]
}

fn overlaps(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// Uniform grid of roof plan boxes: cell -> indices of the roofs over it.
struct Grid {
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
}

impl Grid {
    fn span(b: [f64; 4]) -> ((i64, i64), (i64, i64)) {
        let c = |v: f64| (v / CELL).floor() as i64;
        ((c(b[0]), c(b[1])), (c(b[2]), c(b[3])))
    }

    fn new(boxes: &[Option<[f64; 4]>]) -> Self {
        let mut cells: std::collections::HashMap<(i64, i64), Vec<usize>> = Default::default();
        for (k, b) in boxes.iter().enumerate() {
            let Some(b) = b else { continue };
            let ((x0, y0), (x1, y1)) = Self::span(*b);
            for x in x0..=x1 {
                for y in y0..=y1 {
                    cells.entry((x, y)).or_default().push(k);
                }
            }
        }
        Grid { cells }
    }

    /// Roofs over any cell of `b`, each once, in their order.
    fn query(&self, b: [f64; 4]) -> Vec<usize> {
        let ((x0, y0), (x1, y1)) = Self::span(b);
        let mut out: Vec<usize> = (x0..=x1)
            .flat_map(|x| (y0..=y1).map(move |y| (x, y)))
            .filter_map(|k| self.cells.get(&k))
            .flatten()
            .copied()
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Lowest point of a roof's underside (its contour's bottom); `None` for a shell, which is
/// measured from its plane height.
fn bottom(c: &Ctx) -> Option<f64> {
    let g = c.geom.as_ref()?;
    let lo = g.faces.iter().flat_map(|f| &f.pts).map(|p| p.z).fold(f64::INFINITY, f64::min);
    lo.is_finite().then(|| lo - c.t)
}

/// Attaches by the rule and recomputes the walls driven by it (all or `only`).
pub(crate) fn sync(db: &Connection, inv: Inv, only: Option<&[i64]>) -> Result<Inv, Error> {
    sync_after(db, inv, only, only.unwrap_or(&[]), &[], &[], &[])
}

/// [`sync`] of all walls after `roof` was drawn or edited.
pub(crate) fn sync_roof(db: &Connection, inv: Inv, roof: i64) -> Result<Inv, Error> {
    sync_after(db, inv, None, &[], &[], &[roof], &[])
}

/// [`sync`] of the walls `ids`, just drawn.
pub(crate) fn sync_new(db: &Connection, inv: Inv, ids: &[i64]) -> Result<Inv, Error> {
    sync_after(db, inv, Some(ids), ids, ids, &[], &[])
}

/// [`sync`] of all walls after a batch that drew or edited `walls` and `roofs` (a shell: its
/// negative id, a sloped slab: [`slab_roof`]); `new`: those of the walls that it drew.
pub(crate) fn sync_batch(db: &Connection, inv: Inv, walls: &[i64], new: &[i64], roofs: &[i64]) -> Result<Inv, Error> {
    sync_after(db, inv, None, walls, new, roofs, &[])
}

#[cfg(test)]
thread_local! {
    /// Tops are written in the shape of older versions, as a file of theirs holds them.
    pub(crate) static OLDER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tops are taken over the axis, as 2.1.3 took them.
    pub(crate) static AXIS_TOPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn older() -> bool {
    OLDER.get()
}

#[cfg(not(test))]
fn older() -> bool {
    false
}

/// `own`, `edited`: the walls and roofs this follows, `new`: those of the walls just drawn. A free
/// wall beside a roof is attached only when it or that roof was drawn or edited, or when a new wall
/// closes its house, so an older file keeps its parapets. `why`: the openings that ask, if any; a
/// top that changes nothing for them stays.
fn sync_after(
    db: &Connection,
    mut inv: Inv,
    only: Option<&[i64]>,
    own: &[i64],
    new: &[i64],
    edited: &[i64],
    why: &[Cause],
) -> Result<Inv, Error> {
    let mut cands = candidates(db, only)?;
    if cands.is_empty() {
        return Ok(inv);
    }
    let mut cache = slab_roofs(db)?;
    let roofs = bases(db, &cache)?;
    let rl = rules(db);
    let asked = cands.len();
    let own: std::collections::HashSet<i64> = own.iter().copied().collect();
    let new: std::collections::HashSet<i64> = new.iter().copied().collect();
    let mut levels: std::collections::HashMap<i64, Lines> = Default::default();
    let mut met: std::collections::HashSet<i64> = Default::default();
    let mut met_new: std::collections::HashSet<i64> = Default::default();
    if !roofs.is_empty() && !own.is_empty() {
        let on: std::collections::BTreeSet<i64> = cands.iter().filter(|c| own.contains(&c.id)).map(|c| c.level).collect();
        for level in on {
            let ws = Lines::load(db, level)?;
            met.extend(ws.neighbours(&own));
            met_new.extend(ws.neighbours(&new));
            levels.insert(level, ws);
        }
        if only.is_some() {
            let here: std::collections::HashSet<i64> = cands.iter().map(|c| c.id).collect();
            let mut more: Vec<i64> = met.iter().copied().filter(|w| !here.contains(w)).collect();
            more.sort_unstable();
            cands.extend(candidates(db, Some(&more))?);
        }
    }
    let older = older();
    let mut floor_cache: Option<Vec<Floor>> = None;
    // many walls at once: every roof's plan box goes into a grid, so a wall meets only the roofs
    // over its own cells; a few walls look at each roof (the shapes are built for the near ones)
    let grid = if cands.len() >= GRID_FROM {
        for &(id, _) in &roofs {
            if !cache.contains_key(&id) {
                cache.insert(id, context_of(db, id)?);
            }
        }
        Some(Grid::new(&roofs.iter().map(|r| cache[&r.0].as_ref().and_then(plan_box)).collect::<Vec<_>>()))
    } else {
        None
    };
    for (n, mut c) in cands.into_iter().enumerate() {
        let flat = c.base + c.height;
        let wb = wall_box(&c);
        let wide = c.faces[0].abs().max(c.faces[1].abs()) + TOUCH;
        let wb = [wb[0] - wide, wb[1] - wide, wb[2] + wide, wb[3] + wide];
        let pool: Vec<usize> = match &grid {
            Some(g) => g.query(wb),
            None => (0..roofs.len()).collect(),
        };
        // roofs the wall top reaches: shapes are built only for them and once per call.
        // The plane height is the eave only for a plain roof: a profile or a slope hanging below
        // it (a lifted piece) reaches lower, so a roof above the wall is measured by its contour
        let mut near_ids = vec![];
        for k in pool {
            let (id, base) = roofs[k];
            let by_plane = flat >= base - rl.reach;
            if !cache.contains_key(&id) && (by_plane || grid.is_none()) {
                cache.insert(id, context_of(db, id)?);
            }
            let Some(ctx) = cache.get(&id).and_then(|x| x.as_ref()) else { continue };
            if !plan_box(ctx).is_some_and(|b| overlaps(b, wb)) {
                continue;
            }
            // the contour's lowest point (an overhang edge) is only a bound: the underside over
            // this wall's own axis must come within reach of its top
            let reaches = by_plane
                || (bottom(ctx).is_some_and(|lo| flat >= lo - rl.reach)
                    && segments(ctx, &c, false).iter().any(|s| flat >= s[1].min(s[3]) - rl.reach));
            // a slab of an older file shapes only the walls that are edited, or all of them when it is;
            // a leaning wall that stands through a roof of an older file waits for the same
            let slab = id < SLABS;
            let asked = (!slab && c.lean.is_plain()) || c.auto == 1 || own.contains(&c.id) || edited.contains(&id);
            let high = !slab || bottom(ctx).is_some_and(|lo| lo >= c.base + CLEAR);
            if reaches && asked && high {
                near_ids.push(id);
            }
        }
        if !near_ids.is_empty() && n < asked {
            COUNTS.with(|n| {
                let (w, p) = n.get();
                n.set((w + 1, p + near_ids.len()));
            });
        }
        if near_ids.is_empty() && c.auto == 0 {
            continue;
        }
        // a leaning arc stands as its lean draws it, without a roof
        let arc = || Ok::<_, Error>(c.bulge != 0.0 && !crate::walls::stored_lean(db, c.id)?.is_plain());
        if c.auto == 0 && (arc()? || crate::wall_spline::refuse_piece(db, c.id).is_err()) {
            continue;
        }
        for id in &near_ids {
            if !cache.contains_key(id) {
                cache.insert(*id, context_of(db, *id)?);
            }
        }
        let near: Vec<&Ctx> = near_ids.iter().filter_map(|id| cache[id].as_ref()).collect();
        if !c.lean.is_plain() && !near.is_empty() {
            if !levels.contains_key(&c.level) {
                levels.insert(c.level, Lines::load(db, c.level)?);
            }
            // the roof may lie higher than the wall is drawn
            let roof = near.iter().flat_map(|r| segments(r, &c, false)).fold(f64::NEG_INFINITY, |z, s| z.max(s[1]).max(s[3]));
            c.spread = levels[&c.level].spreads(&c, c.height.max(roof - c.base) + 1.0);
        }
        let slab_over = near.iter().any(|r| r.id < SLABS);
        let caps_of = |floors: &[Floor], all: bool| {
            // a slab that is a roof is no floor of the next storey
            let floors: Vec<&Floor> = floors.iter().filter(|f| all || !near.iter().any(|r| r.id == slab_roof(f.id))).collect();
            floor_caps(&floors, &c, &rl)
        };
        let (caps, caps_before) = if near.is_empty() {
            (vec![], vec![])
        } else {
            if floor_cache.is_none() {
                floor_cache = Some(floors(db)?);
            }
            let floors = floor_cache.as_deref().unwrap_or(&[]);
            (caps_of(floors, false), if slab_over { caps_of(floors, true) } else { vec![] })
        };
        // the openings are read only for a wall that comes down past or beside a roof
        let read: std::cell::OnceCell<Vec<Hole>> = Default::default();
        let failed: std::cell::Cell<Option<Error>> = Default::default();
        let holes = || {
            let of = || holes_of(db, c.id).unwrap_or_else(|e| {
                failed.set(Some(e));
                vec![]
            });
            read.get_or_init(of).as_slice()
        };
        let fits = |text: &str| {
            let top = crate::walls::parse_top_profile(text).unwrap_or_default();
            holes().iter().all(|h| under(h, &top))
        };
        let shape_as = |l: &Cand, near: &[&Ctx], now: Option<[f64; 2]>, caps: &[(f64, f64, f64)], across: bool| {
            let (top, primary) = profile(l, near, false, &rl, caps, now, &holes, across)?;
            let text = crate::walls::top_profile_text(&top);
            // the wall core follows the underside of the roof's bearing layer; if it matches the finish, there is no separate one
            let core = profile(l, near, true, &rl, caps, now, &holes, across).map(|p| crate::walls::top_profile_text(&p.0)).filter(|t| *t != text);
            Some((text, core, primary))
        };
        let shape = |l: &Cand, near: &[&Ctx], now: Option<[f64; 2]>| shape_as(l, near, now, &caps, true);
        // a free wall that is only met by a new one can become a wall beside a roof, no more
        let by_other = c.auto == 0 && !own.contains(&c.id) && met_new.contains(&c.id);
        let mut got = None;
        // a new wall made a corner with this one
        let mut closed = false;
        let mut shown = false;
        // the tops of versions that left it at full height in every opening and under the lower roof at its edge
        let mut unbridged = vec![];
        // the tops of versions in which a slab was no roof
        let mut before_slabs = vec![];
        if !near.is_empty() {
            if !levels.contains_key(&c.level) {
                levels.insert(c.level, Lines::load(db, c.level)?);
            }
            let ws = &levels[&c.level];
            let now = Some(ws.joints(&c, None)).filter(|_| !older);
            closed = met_new.contains(&c.id)
                && now.is_some_and(|j| j.iter().zip(ws.joints(&c, Some(&new))).any(|(j, was)| (j - was).abs() > EPS));
            let own_edit = own.contains(&c.id) || by_other;
            let may: Vec<&Ctx> = near.iter().copied().filter(|r| c.auto == 1 || own_edit || edited.contains(&r.id)).collect();
            let but = Some(&new).filter(|_| by_other && !may.iter().any(|r| edited.contains(&r.id)));
            let trimmed_as = |c: &Cand, over: &[&Ctx], across: bool| {
                let line = now.and_then(|_| in_line(ws, c, &may, &rl, but)).and_then(|l| shape_as(&l, over, now, &caps, across));
                let alone = || if n < asked || c.auto == 1 { shape_as(c, over, now, &caps, across) } else { None };
                // the row does not bring a wall down onto an opening that fits without it
                match line {
                    Some(l) if !fits(&l.0) => alone().map(|p| if fits(&p.0) { p } else { l }),
                    None => alone(),
                    line => line,
                }
            };
            let trimmed = |over: &[&Ctx]| trimmed_as(&c, over, true);
            let stands = |r: &Ctx| facade(ws, &c, r, None);
            let over: Vec<&Ctx> = near.iter().copied().filter(|r| now.is_none() || !(parapet(&c, r, &near, &rl) || stands(r))).collect();
            // walls just drawn or edited made it the facade of a building
            shown = c.auto == 1
                && now.is_some()
                && met.contains(&c.id)
                && near.iter().any(|r| stands(r) && [&new, &own].into_iter().any(|but| !facade(ws, &c, r, Some(but))));
            got = trimmed(&over);
            // a top cut by an older version comes back only with an edit of its wall or roof
            let touched = c.auto == 0 || shown || own.contains(&c.id) || edited.iter().any(|r| near_ids.contains(r));
            if !touched && over.len() < near.len() {
                let kept = match &got {
                    Some((text, core, primary)) => {
                        c.top_roof == (*primary > 0).then_some(*primary) && same_top(db, c.id, text, core.as_deref())?
                    }
                    None => false,
                };
                // only a top an older version cut stays cut: any other difference follows from what was drawn
                if !kept {
                    let cuts = [trimmed(&near), trimmed_as(&c, &near, false), shape(&c, &near, None)];
                    for (text, core, primary) in cuts.iter().flatten() {
                        if c.top_roof == (*primary > 0).then_some(*primary) && same_top(db, c.id, text, core.as_deref())? {
                            got = cuts[0].clone();
                            break;
                        }
                    }
                }
            }
            // a top that 2.1.3 took over the axis keeps until its own wall or roof changes
            let off = (c.faces[0] + c.faces[1]).abs() > EPS;
            let held = |g: &(String, Option<String>, i64)| {
                Ok::<_, Error>(c.top_roof == (g.2 > 0).then_some(g.2) && same_top(db, c.id, &g.0, g.1.as_deref())?)
            };
            if c.auto == 1 && !touched && !closed && why.is_empty() && !got.as_ref().map_or(Ok(false), held)? {
                let old = Cand { on_axis: true, ..c };
                let mut tops = vec![];
                if off {
                    for over in [&over, &near] {
                        tops.extend([true, false].map(|across| trimmed_as(&old, over, across)));
                    }
                    tops.push(shape(&old, &near, None));
                }
                // a wall beside a roof takes its top off the middle even when its axis is centred
                if now.is_some() {
                    let axis = beside(ws, &old, &may, &rl, but);
                    tops.extend([true, false].map(|across| axis.as_ref().and_then(|l| shape_as(l, &may, now, &caps, across)).filter(|g| fits(&g.0))));
                }
                let mut kept = false;
                for g in tops.iter().flatten() {
                    kept = kept || held(g)?;
                }
                if kept {
                    continue;
                }
            }
            if !touched && (near.len() > 1 || near.iter().any(|r| r.closed.is_some())) {
                let axis = beside(ws, &c, &may, &rl, but);
                unbridged.extend([trimmed_as(&c, &over, false), trimmed_as(&c, &near, false), axis.and_then(|l| shape_as(&l, &may, now, &caps, false))]);
            }
            if !touched && slab_over {
                let roofs: Vec<&Ctx> = over.iter().copied().filter(|r| r.id >= SLABS).collect();
                // over the middle, and over the axis as those versions took it
                for own in [Cand { ..c }, Cand { on_axis: true, ..c }] {
                    let line = in_line(ws, &own, &roofs, &rl, None);
                    before_slabs.extend([true, false].map(|across| {
                        let of = |l: &Cand| shape_as(l, &roofs, now, &caps_before, across);
                        line.as_ref().and_then(of).or_else(|| of(&own))
                    }));
                }
            }
            if got.is_none() && now.is_some() {
                got = beside(ws, &c, &may, &rl, but).and_then(|l| shape(&l, &may, now)).filter(|g| fits(&g.0));
            }
        }
        if let Some(e) = failed.take() {
            return Err(e);
        }
        if !why.is_empty() {
            let top = got.as_ref().and_then(|g| crate::walls::parse_top_profile(&g.0));
            let fit = |h: &Hole| top.as_ref().map_or(h.2 <= c.height + 1e-9, |t| under(h, t));
            // it comes down where the opening was, or fits the one that is there now
            if !why.iter().any(|w| w.wall == c.id && fit(&w.hole) != w.left) {
                continue;
            }
        }
        match got {
            Some((text, core, primary)) => {
                if c.auto == 1 {
                    if c.top_roof == (primary > 0).then_some(primary) && same_top(db, c.id, &text, core.as_deref())? {
                        continue;
                    }
                    // a top in the older shape changes with its own wall or roof, not with others
                    let touched = closed || shown || !why.is_empty() || own.contains(&c.id) || edited.iter().any(|r| near_ids.contains(r));
                    if !touched {
                        let mut kept = false;
                        for (text, core, _) in std::iter::once(shape(&c, &near, None)).chain(unbridged).chain(before_slabs).flatten() {
                            kept = kept || same_top(db, c.id, &text, core.as_deref())?;
                        }
                        if kept {
                            continue;
                        }
                    }
                }
                inv = snap(db, inv, c.id)?;
                db.execute(
                    "UPDATE wall SET top_profile=?2, top_roof=?3, top_auto=1, top_core=?4 WHERE id=?1",
                    params![c.id, text, (primary > 0).then_some(primary), core],
                )?;
            }
            None if c.auto == 1 => inv = release(db, inv, c.id)?,
            None => {}
        }
    }
    Ok(inv)
}

/// What shapes a roof or a floor over a curtain wall, and the walls that show a building behind it.
const COVERS: [&str; 15] = [
    "wall",
    "level", "roof", "roof_vertex", "roof_ext", "shell_elem", "slab", "slab_vertex", "slab_type_layer", "slab_shape", "sketch", "host_opening", "shaft",
    "shaft_vertex", "curtain_wall",
];

/// The tops of curtain walls under roofs, by the rule of the walls. One that is free takes a top when
/// it or the roof is drawn or edited; one that has it follows the roof. A top shaped by hand stays.
pub(crate) fn curtains_after_op(db: &Connection, kind: &str, tracker: &std::sync::Mutex<crate::changes::Tracker>, start: Option<(u64, usize)>, mut inv: Inv) -> Result<Inv, Error> {
    use rusqlite::OptionalExtension;
    // an imported curtain wall keeps the shape of its file, as imported walls do
    if kind.split('_').any(|w| w == "import") {
        return Ok(inv);
    }
    let rows = crate::changes::tx_rows(tracker, start, &COVERS);
    if rows.is_empty() {
        return Ok(inv);
    }
    let of = |t: &str| rows.get(t).cloned().unwrap_or_default();
    let own = of("curtain_wall");
    let mut edited = of("roof");
    edited.extend(of("shell_elem").iter().map(|id| -id));
    edited.extend(of("slab").iter().map(|id| slab_roof(*id)));
    let mut st = db.prepare_cached("SELECT id, top_auto FROM curtain_wall WHERE top_auto=1 OR (top_auto=0 AND top_profile IS NULL) ORDER BY id")?;
    let all: Vec<(i64, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut ask: Vec<(i64, i64)> = all.into_iter().filter(|(id, auto)| *auto == 1 || own.contains(id) || !edited.is_empty()).collect();
    if ask.is_empty() && own.is_empty() {
        return Ok(inv);
    }
    if rows.keys().all(|t| t == "wall") {
        // only walls changed: they can show a building where they meet the row of a curtain wall
        let changed: std::collections::HashSet<i64> = of("wall").iter().copied().collect();
        let mut on = std::collections::BTreeSet::new();
        for id in &changed {
            on.extend(db.prepare_cached("SELECT level FROM wall WHERE id=?1")?.query_row([id], |r| r.get::<_, i64>(0)).optional()?);
        }
        let mut met = std::collections::HashSet::new();
        for level in on {
            met.extend(Lines::load(db, level)?.neighbours_of(&changed, Lines::near_any));
        }
        ask.retain(|q| met.contains(&-q.0));
        if ask.is_empty() {
            return Ok(inv);
        }
    }
    let rl = rules(db);
    let mut read = slab_roofs(db)?;
    let mut roofs: Vec<(Ctx, f64)> = vec![];
    for (id, z) in bases(db, &read)? {
        let ctx = match read.remove(&id) {
            Some(c) => c,
            None => context_of(db, id)?,
        };
        roofs.extend(ctx.map(|c| (c, z)));
    }
    let floors = if roofs.is_empty() { vec![] } else { floors(db)? };
    let mut levels: std::collections::HashMap<i64, Lines> = Default::default();
    for (id, auto) in ask {
        let s = crate::curtain::read(db, id)?;
        let elev: f64 = db.query_row("SELECT elevation FROM level WHERE id=?1", [s.level], |r| r.get(0))?;
        let half = depth(&s.border).max(depth(&s.interior)) / 2.0;
        let c = Cand { id: -id, level: s.level, a: s.a, b: s.b, bulge: s.bulge, base: elev + s.base_offset, height: s.height, auto, top_roof: None, faces: [-half, half], of: None, lean: crate::Lean::PLAIN, spread: [0.0; 2], on_axis: false };
        let wb = wall_box(&c);
        let near: Vec<&Ctx> = roofs
            .iter()
            .filter(|(r, base)| {
                let asked = auto == 1 || own.contains(&id) || edited.contains(&r.id);
                let slab = r.id < SLABS;
                asked
                    && plan_box(r).is_some_and(|b| overlaps(b, wb))
                    && (!slab || bottom(r).is_some_and(|lo| lo >= c.base + CLEAR))
                    && (c.base + c.height >= base - rl.reach || bottom(r).is_some_and(|lo| c.base + c.height >= lo - rl.reach))
            })
            .map(|r| &r.0)
            .collect();
        if !near.is_empty() && !levels.contains_key(&c.level) {
            levels.insert(c.level, Lines::load(db, c.level)?);
        }
        let stands = |r: &Ctx| levels.get(&c.level).is_some_and(|ws| facade(ws, &c, r, None));
        let near: Vec<&Ctx> = near.iter().copied().filter(|r| !(parapet(&c, r, &near, &rl) || stands(r))).collect();
        let under: Vec<&Floor> = floors.iter().filter(|f| !near.iter().any(|r| r.id == slab_roof(f.id))).collect();
        let caps = if near.is_empty() { vec![] } else { floor_caps(&under, &c, &rl) };
        // the grid ends at the height of the curtain wall: a roof above it does not raise it
        let len = c.len();
        let top = profile(&c, &near, false, &rl, &caps, Some([0.0; 2]), &|| &[], true)
            .map(|p| clamp_top(&p.0, 0.0, len, c.height))
            .filter(|t| t.len() >= 2 && t.iter().any(|p| p.1 < c.height - 1e-6));
        let text = top.map(|t| crate::walls::top_profile_text(&t));
        let was = (!s.top.is_empty()).then(|| crate::walls::top_profile_text(&s.top));
        if text == was {
            continue;
        }
        inv = Inv::default().restore(db, "curtain_wall", "id", id)?.then(inv);
        let auto = i64::from(text.is_some());
        db.execute("UPDATE curtain_wall SET top_profile=?2, top_auto=?3 WHERE id=?1", params![id, text, auto])?;
    }
    if own.is_empty() || roofs.is_empty() {
        return Ok(inv);
    }
    // the curtain walls just drawn or edited can show that a wall cut by a roof is the facade of a building
    let glass: std::collections::HashSet<i64> = own.iter().map(|id| -id).collect();
    let mut on = std::collections::BTreeSet::new();
    for id in &own {
        on.extend(db.prepare_cached("SELECT level FROM curtain_wall WHERE id=?1")?.query_row([id], |r| r.get::<_, i64>(0)).optional()?);
    }
    let mut shown = vec![];
    for level in on {
        let ids: Vec<i64> = db
            .prepare_cached("SELECT id FROM wall WHERE level=?1 AND top_auto=1 AND bulge=0 ORDER BY id")?
            .query_map([level], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if ids.is_empty() {
            continue;
        }
        let ws = Lines::load(db, level)?;
        for c in candidates(db, Some(&ids))? {
            let wb = wall_box(&c);
            let mut over = roofs.iter().map(|r| &r.0).filter(|r| plan_box(r).is_some_and(|b| overlaps(b, wb)));
            if over.any(|r| facade(&ws, &c, r, None) && !facade(&ws, &c, r, Some(&glass))) {
                shown.push(c.id);
            }
        }
    }
    if shown.is_empty() {
        return Ok(inv);
    }
    sync_after(db, inv, Some(&shown), &shown, &[], &[], &[])
}

fn same_top(db: &Connection, wall: i64, text: &str, core: Option<&str>) -> Result<bool, Error> {
    let old: (Option<String>, Option<String>) =
        db.query_row("SELECT top_profile, top_core FROM wall WHERE id=?1", [wall], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(old.0.as_deref() == Some(text) && old.1.as_deref() == core)
}

/// `sync` for a batch edit that wrote wall rows itself (the editor's drag path).
/// After a plan edit (move, turn, mirror, scale, copy) of `walls` and `roofs`: retrims the
/// moved walls, the walls the moved roofs drove and the walls under their new extent. Nothing
/// runs when the model has no roof, or when no moved wall is driven or reaches a roof.
/// `new`: the copies, which can show that a wall they meet belongs to a building under a roof.
pub(crate) fn retrim_after_xf(db: &Connection, snaps: &mut crate::Snapshots, walls: &[i64], roofs: &[i64], new: &[i64]) -> Result<(), Error> {
    let any_roof: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM roof) OR EXISTS(SELECT 1 FROM shell_elem WHERE kind='roof') OR EXISTS(SELECT 1 FROM slab WHERE slope IS NOT NULL)",
        [],
        |r| r.get(0),
    )?;
    if !any_roof || (walls.is_empty() && roofs.is_empty()) {
        return Ok(());
    }
    let mut ids = walls.to_vec();
    // a wall beside a roof touches it with its face, so its axis lies outside the roof's box
    let wide: f64 = db.query_row("SELECT ifnull(max(t), 0.0) FROM (SELECT total(thickness) AS t FROM wall_type_layer GROUP BY wtype)", [], |r| r.get(0))?;
    let wide = wide + TOUCH;
    // the walls do not say which slab ends them, so all of these are asked: one moved away releases its own
    let mut slabs = Roofs::default();
    if roofs.iter().any(|r| *r < SLABS) {
        slabs = slab_roofs(db)?;
        let mut st = db.prepare_cached("SELECT id FROM wall WHERE top_auto=1 AND top_roof IS NULL")?;
        ids.extend(st.query_map([], |q| q.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?);
    }
    // a leaning wall can reach a roof with its top while its foot stands beside it
    let mut leaning: Vec<(i64, [f64; 4])> = vec![];
    if !roofs.is_empty() {
        let mut st = db.prepare_cached("SELECT id, ax, ay, bx, by, height, lean, top_scale FROM wall WHERE bulge=0 AND (lean<>0 OR top_scale<>1)")?;
        let rows = st.query_map([], |q| {
            let (a, b) = (v2(q.get(1)?, q.get(2)?), v2(q.get(3)?, q.get(4)?));
            let out = q.get::<_, f64>(6)?.tan().abs() * (q.get::<_, f64>(5)? + 1.0) + wide * q.get::<_, f64>(7)?.max(1.0);
            Ok((q.get(0)?, around(&[a, b], out)))
        })?;
        leaning = rows.collect::<Result<_, _>>()?;
    }
    for &r in roofs {
        let mut st = db.prepare_cached("SELECT id FROM wall WHERE top_roof=?1")?;
        ids.extend(st.query_map([r], |q| q.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?);
        let ctx = if r < SLABS { slabs.remove(&r).flatten() } else { context_of(db, r)? };
        let Some(Ctx { geom: Some(g), .. }) = ctx else { continue };
        let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        for p in g.faces.iter().flat_map(|f| &f.pts) {
            lo = (lo.0.min(p.x), lo.1.min(p.y));
            hi = (hi.0.max(p.x), hi.1.max(p.y));
        }
        if lo.0 > hi.0 {
            continue;
        }
        ids.extend(leaning.iter().filter(|w| overlaps(w.1, [lo.0, lo.1, hi.0, hi.1])).map(|w| w.0));
        // an arc wall bulges out of its chord box by at most |bulge| * chord / 2
        let mut st = db.prepare_cached(
            "SELECT id FROM wall WHERE max(ax,bx) + abs(bulge)*(abs(bx-ax)+abs(by-ay))/2 >= ?1 \
             AND min(ax,bx) - abs(bulge)*(abs(bx-ax)+abs(by-ay))/2 <= ?2 \
             AND max(ay,by) + abs(bulge)*(abs(bx-ax)+abs(by-ay))/2 >= ?3 \
             AND min(ay,by) - abs(bulge)*(abs(bx-ax)+abs(by-ay))/2 <= ?4",
        )?;
        ids.extend(st.query_map(rusqlite::params![lo.0 - wide, hi.0 + wide, lo.1 - wide, hi.1 + wide], |q| q.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?);
    }
    ids.sort_unstable();
    ids.dedup();
    // attached by hand: the rule leaves these alone, `ids` holds those of the moved roofs too
    let inv = crate::roofs::reattach_walls(db, &ids, Inv::default())?;
    let inv = sync_after(db, inv, Some(&ids), walls, new, roofs, &[])?;
    snaps.push_first(inv);
    Ok(())
}

pub fn sync_roof_walls(db: &Connection, snaps: &mut crate::Snapshots, ids: &[i64]) -> Result<(), Error> {
    let inv = sync(db, Inv::default(), Some(ids))?;
    snaps.push_first(inv);
    Ok(())
}

/// Profile, core line, roof, mode and height of a wall.
type TopRow = (Option<String>, Option<String>, Option<i64>, i64, f64);

fn top_rows(db: &Connection) -> Result<std::collections::BTreeMap<i64, TopRow>, Error> {
    let mut st = db.prepare_cached("SELECT id, top_profile, top_core, top_roof, coalesce(top_auto, 0), height FROM wall")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Two top lines agree over an axis of length `l`, within 2 mm; the inside of each stretch is
/// compared, because a step has two heights at one place.
fn same_line(a: &[(f64, f64)], b: &[(f64, f64)], l: f64) -> bool {
    let mut us: Vec<f64> = a.iter().chain(b).map(|p| p.0).filter(|u| *u > 0.0 && *u < l).collect();
    us.extend([0.0, l]);
    us.sort_by(f64::total_cmp);
    us.windows(2).filter(|w| w[1] - w[0] > 1e-3).all(|w| {
        [0.05, 0.5, 0.95].iter().map(|k| w[0] + (w[1] - w[0]) * k).all(|u| {
            (ddc_geom::top::height_at(a, u) - ddc_geom::top::height_at(b, u)).abs() <= 2e-3
        })
    })
}

/// Links each of `walls` to its roof when the rule, asked for a free wall in its place, gives the
/// top the wall already has; the stored line stays. No other row changes. Returns (wall, roof).
pub fn link_matching_tops(db: &Connection, walls: &[i64]) -> Result<Vec<(i64, Option<i64>)>, Error> {
    if walls.is_empty() || bases(db, &slab_roofs(db)?)?.is_empty() {
        return Ok(vec![]);
    }
    let was = top_rows(db)?;
    let line = |t: &Option<String>| t.as_deref().and_then(crate::walls::parse_top_profile);
    let mut asked = std::collections::BTreeSet::new();
    for id in walls {
        let Some(t) = was.get(id).and_then(|w| line(&w.0)) else { continue };
        let high = t.iter().map(|p| p.1).fold(0.0, f64::max);
        db.prepare_cached("UPDATE wall SET top_profile=NULL, top_core=NULL, top_roof=NULL, top_auto=0, height=?2 WHERE id=?1")?
            .execute(params![id, high])?;
        asked.insert(*id);
    }
    // a roof that cannot be built links nothing; the rows go back all the same
    let ruled = sync(db, Inv::default(), Some(&asked.iter().copied().collect::<Vec<_>>())).is_ok();
    let now = top_rows(db)?;
    let mut out = vec![];
    for (id, old) in &was {
        let Some(new) = now.get(id).filter(|n| *n != old) else { continue };
        let mut row = old.clone();
        if ruled && new.3 == 1 && asked.contains(id) {
            let l: f64 = db.query_row(
                "SELECT (bx-ax)*(bx-ax) + (by-ay)*(by-ay) FROM wall WHERE id=?1",
                [id],
                |r| r.get::<_, f64>(0),
            )?;
            if let (Some(a), Some(b)) = (line(&old.0), line(&new.0)) {
                // a core line of its own would add volume the file does not have
                if same_line(&a, &b, l.sqrt()) && line(&new.1).is_none_or(|c| same_line(&a, &c, l.sqrt())) {
                    (row.2, row.3) = (new.2, 1);
                    out.push((*id, new.2));
                }
            }
        }
        db.prepare_cached("UPDATE wall SET top_profile=?2, top_core=?3, top_roof=?4, top_auto=?5, height=?6 WHERE id=?1")?
            .execute(params![id, row.0, row.1, row.2, row.3, row.4])?;
    }
    Ok(out)
}

impl crate::Model {
    /// The roof rule leads this wall's top (it follows the roof by itself).
    pub fn wall_top_auto(&self, wall: i64) -> bool {
        self.db
            .query_row("SELECT top_auto=1 FROM wall WHERE id=?1", [wall], |r| r.get(0))
            .unwrap_or(false)
    }
}
