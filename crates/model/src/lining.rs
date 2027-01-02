// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The layers a roof has below its structure stop at the wall cores that stand in them: the core
//! goes on up to the structure (`wall.top_core`) and is counted in the wall. The cut-outs are worked
//! out once per recompute and kept in `roof_core_qty`; quantities and every body of the roof (view,
//! section, joint, export) read them there.

use std::collections::BTreeSet;

use ddc_geom::arc::ArcAxis;
use ddc_geom::mesh::Mesh;
use ddc_geom::poly::{area as signed_area, clip_convex, convex_pieces};
use ddc_geom::roof::Roof;
use ddc_geom::shape_edit::{is_convex, split_faces};
use ddc_geom::top::height_at;
use ddc_geom::{v2, Tol, V2};
use rusqlite::{params, Connection, OptionalExtension};

use crate::walls::Pieces;
use crate::Error;

/// A wall whose core has a top of its own.
pub(crate) struct Core {
    wall: i64,
    level: i64,
    a: V2,
    b: V2,
    bulge: f64,
    /// Elevation of the wall's bottom.
    base: f64,
    /// When it was built and demolished, as places in the list of phases.
    life: (usize, Option<usize>),
    /// (from, to, bottom, top) of its openings along the axis.
    open: Vec<[f64; 4]>,
    top: Vec<(f64, f64)>,
    layers: Vec<bool>,
}

/// Levels with such walls.
pub(crate) fn levels(db: &Connection) -> Result<BTreeSet<i64>, Error> {
    let mut st = db.prepare_cached("SELECT DISTINCT level FROM wall WHERE top_core IS NOT NULL")?;
    let r = st.query_map([], |r| r.get(0))?;
    Ok(r.collect::<Result<_, _>>()?)
}

pub(crate) fn cores(db: &Connection) -> Result<Vec<Core>, Error> {
    let rows: Vec<(Core, i64)> = db
        .prepare_cached(
            "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, w.bulge, l.elevation + w.base_offset, w.wtype \
             FROM wall w JOIN level l ON l.id=w.level WHERE w.top_core IS NOT NULL ORDER BY w.id",
        )?
        .query_map([], |r| {
            let core = Core {
                wall: r.get(0)?,
                level: r.get(1)?,
                a: v2(r.get(2)?, r.get(3)?),
                b: v2(r.get(4)?, r.get(5)?),
                bulge: r.get(6)?,
                base: r.get(7)?,
                life: (0, None),
                open: vec![],
                top: vec![],
                layers: vec![],
            };
            Ok((core, r.get(8)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    if rows.is_empty() {
        return Ok(out);
    }
    let phases = crate::phases::load_phases(db)?;
    let mut shaped = db.prepare_cached("SELECT EXISTS(SELECT 1 FROM opening_shape WHERE opening=?1)")?;
    for (c, wtype) in rows {
        if let Some((top, layers)) = crate::layer_core::core_top(db, c.wall, wtype)?.parts() {
            let mut open = vec![];
            for (id, o) in crate::walls::wall_openings(db, c.wall)? {
                // an opening of another shape leaves some core beside it up to its top
                if !shaped.query_row([id], |r| r.get::<_, bool>(0))? {
                    open.push([o.along, o.along + o.width, o.sill, o.sill + o.height]);
                }
            }
            let life = life(db, &phases, "wall", c.wall)?;
            out.push(Core { top, layers, open, life, ..c });
        }
    }
    Ok(out)
}

/// An edit of phases that changes which walls stand in the lining of a roof.
pub(crate) fn follows(db: &Connection, kind: &str) -> Result<bool, Error> {
    let phases = matches!(kind, "phase_set" | "phase_demolish" | "phase_delete" | "phase_move");
    Ok(phases && !levels(db)?.is_empty())
}

/// The phases an element is built and demolished in, as places in the list.
fn life(db: &Connection, phases: &[crate::Phase], kind: &str, id: i64) -> Result<(usize, Option<usize>), Error> {
    let row: Option<(i64, Option<i64>)> = db
        .prepare_cached("SELECT created, demolished FROM elem_phase WHERE kind=?1 AND ref=?2")?
        .query_row(params![kind, id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let at = |p: i64| phases.iter().position(|x| x.id == p);
    Ok(row.map_or((0, None), |(c, d)| (at(c).unwrap_or(0), d.and_then(at))))
}

/// The wall stands under the roof to the roof's end. A roof has one quantity, that of its last
/// state: a wall demolished earlier has left the lining whole.
fn outlives(wall: (usize, Option<usize>), roof: (usize, Option<usize>)) -> bool {
    match (wall.1, roof.1) {
        (None, None) => true,
        (Some(_), None) => false,
        // built in the phase that takes the roof away, a wall never met it, unless the roof is as new
        (w, Some(r)) => (wall.0 < r || wall.0 <= roof.0) && w.map_or(true, |w| w >= r),
    }
}

impl Core {
    /// Stretches (from, to) along the axis where the core stands in the lining of `roof`.
    fn stretches(&self, roof: &Roof, (structure, total): (f64, f64), len: f64, at: impl Fn(f64) -> V2) -> Vec<(f64, f64)> {
        let mut us: Vec<f64> = self.top.iter().map(|p| p.0).chain([0.0, len]).collect();
        us.extend(self.open.iter().flat_map(|o| [o[0], o[1]]));
        us.iter_mut().for_each(|u| *u = u.clamp(0.0, len));
        us.sort_by(f64::total_cmp);
        us.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
        let mut out: Vec<(f64, f64)> = vec![];
        for w in us.windows(2) {
            let mid = (w[0] + w[1]) / 2.0;
            let (p, h) = (at(mid), height_at(&self.top, mid));
            let (Some(finish), Some(under), Some(top)) =
                (roof.underside_at(p, total), roof.underside_at(p, structure), roof.top_at(p))
            else {
                continue;
            };
            // a core over this roof belongs to another one
            if self.base + h <= (finish + under) / 2.0 || self.base + h > top + 1e-6 {
                continue;
            }
            // an opening up to the top of the core leaves nothing of it in the lining
            let high = height_at(&self.top, w[0] + 1e-9).max(height_at(&self.top, w[1] - 1e-9));
            if self.open.iter().any(|o| o[0] <= mid && mid <= o[1] && self.base + o[2] < finish && o[3] > high - 1e-6) {
                continue;
            }
            match out.last_mut() {
                Some(l) if (l.1 - w[0]).abs() < 1e-9 => l.1 = w[1],
                _ => out.push((w[0], w[1])),
            }
        }
        out
    }

    /// The stretches as convex plan pieces across the wall, open at its ends for the joints there.
    fn strips(&self, roof: &Roof, depth: (f64, f64)) -> Vec<Vec<V2>> {
        /// Beyond the ends and faces of any wall.
        const FAR: f64 = 100.0;
        if self.bulge != 0.0 {
            let Ok(ax) = ArcAxis::new(self.a, self.b, self.bulge, Tol::default()) else { return vec![] };
            return self.sectors(roof, depth, &ax, FAR);
        }
        let len = (self.b - self.a).len();
        if len < 1e-9 {
            return vec![];
        }
        let d = (self.b - self.a) * (1.0 / len);
        let side = v2(-d.y, d.x) * FAR;
        let strip = |(from, to): (f64, f64)| {
            let from = self.a + d * if from <= 0.0 { -FAR } else { from };
            let to = self.a + d * if to >= len { len + FAR } else { to };
            vec![from - side, to - side, to + side, from + side]
        };
        self.stretches(roof, depth, len, |u| self.a + d * u).into_iter().map(strip).collect()
    }

    /// The same for an arc wall: sectors of its circle, narrow enough to be convex.
    fn sectors(&self, roof: &Roof, depth: (f64, f64), ax: &ArcAxis, far: f64) -> Vec<Vec<V2>> {
        let (len, reach) = (ax.length(), ax.radius + far);
        // the joints at the ends reach no further than this along the axis, nor round to the other end
        let spare = (std::f64::consts::TAU * ax.radius - len).max(0.0) / 2.0;
        let more = spare.min(2.0).min(ax.radius * std::f64::consts::FRAC_PI_4);
        let mut out = vec![];
        for (from, to) in self.stretches(roof, depth, len, |u| ax.point_at(u)) {
            let from = if from <= 0.0 { -more } else { from };
            let to = if to >= len { len + more } else { to };
            let n = ((to - from) / (ax.radius * std::f64::consts::FRAC_PI_4)).ceil().max(1.0) as usize;
            let step = (to - from) / n as f64;
            for k in 0..n {
                let ray = |u: f64| ax.center + (ax.point_at(u) - ax.center) * (reach / ax.radius);
                let u = from + step * k as f64;
                out.push(vec![ax.center, ray(u), ray(u + step)]);
            }
        }
        out
    }
}

/// Convex plan outlines, counter-clockwise, of the cores in the lining of roof `id`. `whole` is the
/// roof without openings; `depth`: down to the structure's underside and down to the finish.
pub(crate) fn holes<'a>(
    db: &Connection,
    id: i64,
    whole: &Roof,
    depth: (f64, f64),
    cores: &[Core],
    pieces: &impl Fn(i64) -> Option<&'a Pieces>,
) -> Result<Vec<Vec<V2>>, Error> {
    let mut out = vec![];
    let mut joined = db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM geom_join WHERE (winner_kind='wall' AND winner=?1 AND loser_kind='roof' AND loser=?2) \
         OR (winner_kind='roof' AND winner=?2 AND loser_kind='wall' AND loser=?1))",
    )?;
    let own = life(db, &crate::phases::load_phases(db)?, "roof", id)?;
    for c in cores {
        let Some(p) = pieces(c.level).and_then(|p| p.get(&c.wall)) else { continue };
        if !outlives(c.life, own) {
            continue;
        }
        let strips = c.strips(whole, depth);
        // a joint made by hand takes the shared part out by itself
        if strips.is_empty() || joined.query_row([c.wall, id], |r| r.get::<_, bool>(0))? {
            continue;
        }
        let is_core = |k: usize| c.layers.get(k) == Some(&true);
        let rings = p.layers.iter().filter(|l| is_core(l.1 as usize)).flat_map(|l| &l.2);
        for ring in rings.chain(p.fillers.iter().filter(|f| is_core(f.0)).map(|f| &f.1)) {
            let mut ring = ring.clone();
            if signed_area(&ring) < 0.0 {
                ring.reverse();
            }
            let parts = if is_convex(&ring) { vec![ring] } else { convex_pieces(&ring) };
            for part in &parts {
                for s in &strips {
                    let hole = clip_convex(part, s);
                    if signed_area(&hole) > 1e-9 {
                        out.push(hole);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Area of the roof `g` that lies over the `holes`, along the slopes.
pub(crate) fn taken(g: &Roof, holes: &[Vec<V2>]) -> f64 {
    if holes.is_empty() {
        return 0.0;
    }
    // cores that overlap count once: what one has cut is gone for the next
    Roof { faces: split(g, holes).1, ..g.clone() }.quantities().area
}

/// The faces of `g` outside and inside the holes, not welded.
fn split(g: &Roof, holes: &[Vec<V2>]) -> (Vec<ddc_geom::roof::RoofFace>, Vec<ddc_geom::roof::RoofFace>) {
    let mut inside = vec![];
    let outside = holes.iter().fold(g.faces.clone(), |f, h| split_faces(f, h, false, &mut inside));
    (outside, inside)
}

/// Keeps the cut-outs of a roof; a row that stays as it was is not written, so nothing is redrawn.
pub(crate) fn store(db: &Connection, id: i64, holes: &[Vec<V2>]) -> Result<(), Error> {
    if holes.is_empty() {
        db.prepare_cached("DELETE FROM roof_core_qty WHERE roof=?1")?.execute([id])?;
        return Ok(());
    }
    let ring = |h: &Vec<V2>| h.iter().map(|p| format!("{} {}", p.x, p.y)).collect::<Vec<_>>().join(";");
    let text = holes.iter().map(ring).collect::<Vec<_>>().join("|");
    db.prepare_cached(
        "INSERT INTO roof_core_qty VALUES (?1,?2) ON CONFLICT(roof) DO UPDATE SET holes=excluded.holes WHERE holes<>excluded.holes",
    )?
    .execute(params![id, text])?;
    Ok(())
}

pub(crate) fn stored(db: &Connection, id: i64) -> Vec<Vec<V2>> {
    // a file of an older version opened for reading has no such table: its roof is whole, as its quantities
    let text: Option<String> = db
        .prepare_cached("SELECT holes FROM roof_core_qty WHERE roof=?1")
        .and_then(|mut st| st.query_row([id], |r| r.get(0)))
        .ok();
    let point = |p: &str| p.split_once(' ').and_then(|(x, y)| Some(v2(x.parse().ok()?, y.parse().ok()?)));
    text.map_or(vec![], |t| t.split('|').map(|h| h.split(';').filter_map(point).collect()).collect())
}

/// Body of roof `id` of shape `g`: down to the finish, and only to the structure over the cores.
pub(crate) fn body(db: &Connection, id: i64, g: Roof, depth: (f64, f64)) -> Result<Mesh, Error> {
    Ok(body_with(g, &stored(db, id), depth))
}

fn body_with(g: Roof, holes: &[Vec<V2>], (structure, total): (f64, f64)) -> Mesh {
    // a mitred roof keeps its whole body: the quantities alone are cut
    if holes.is_empty() || g.mitres(total) || g.mitres(structure) {
        return g.mesh(total);
    }
    let (mut faces, inside) = split(&g, holes);
    let lined = faces.len();
    faces.extend(inside);
    ddc_geom::roof_shape::weld(&mut faces, 1e-7);
    Roof { faces, ..g }.mesh_by(|i| if i < lined { total } else { structure })
}

impl crate::Model {
    /// Where the lining of roof `id` stops at wall cores: the depth down to the structure's
    /// underside and the plan outlines of the cores; `None` when the lining is whole.
    #[allow(clippy::type_complexity)]
    pub fn roof_lining(&self, id: i64) -> Result<Option<(f64, Vec<Vec<(f64, f64)>>)>, Error> {
        let holes = stored(&self.db, id);
        if holes.is_empty() {
            return Ok(None);
        }
        let structure = crate::layer_core::roof_structure_depth(&self.db, self.roof(id)?.slab_type)?;
        let rings = holes.iter().map(|h| h.iter().map(|p| (p.x, p.y)).collect()).collect();
        Ok(Some((structure, rings)))
    }

    /// Body of roof `id` with its lining cut by stated cores, as `roof_lining` gives them: a file
    /// states them where the walls themselves are not in this project.
    pub fn roof_mesh_lined(&self, id: i64, structure: f64, cores: &[Vec<(f64, f64)>]) -> Result<Mesh, Error> {
        // from the type itself: a roof just put in has no quantities yet
        let total: f64 = self.db.query_row(
            "SELECT coalesce(sum(l.thickness), 0) FROM slab_type_layer l JOIN roof r ON r.stype=l.stype WHERE r.id=?1",
            [id],
            |r| r.get(0),
        )?;
        let holes: Vec<Vec<V2>> = cores.iter().map(|h| h.iter().map(|p| v2(p.0, p.1)).collect()).collect();
        Ok(body_with(self.roof_geometry(id)?, &holes, (structure, total)))
    }
}
