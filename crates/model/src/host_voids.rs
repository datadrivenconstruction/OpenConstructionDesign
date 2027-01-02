// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What placed components take out of their hosts: a family says `void cuts(host)`, and its
//! instance cuts the wall, floor or roof it stands on, or the floor and roof it stands in when it has
//! no host. The cut runs through the join machinery (`mass`): display, plan, quantities, IFC.
//! For a door or window the void replaces the rectangle of the opening row, which stays for the
//! schedules. Two derived tables, written before and after the components are regenerated:
//! `host_cut` (who cuts whom, also a door or window with a rebate: `opening_reveal`) and `opening_shape` (openings cut by a shape, with its area).

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use ddc_geom::component::Family;
use ddc_geom::csg::Body;
use ddc_geom::mesh::Mesh;
use ddc_geom::v3;
use rusqlite::{params, Connection};

use crate::{CompHost, Error, Model};

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS host_cut(comp INTEGER NOT NULL, kind TEXT NOT NULL, ref INTEGER NOT NULL,\
         PRIMARY KEY(comp, kind, ref));\
         CREATE TABLE IF NOT EXISTS opening_shape(opening INTEGER PRIMARY KEY, area REAL NOT NULL);",
    )?;
    // cuts of `host_cut` that are the hole of `opening_reveal`, measured with the walls. A table of
    // its own: earlier versions write rows of three values into `host_cut`
    db.execute_batch("CREATE TABLE IF NOT EXISTS host_cut_reveal(comp INTEGER PRIMARY KEY, wall INTEGER NOT NULL)")?;
    Ok(())
}

/// Families of the project with a void that cuts the host.
fn families(db: &Connection) -> Result<Vec<i64>, Error> {
    static KNOWN: Mutex<Option<HashMap<u64, bool>>> = Mutex::new(None);
    let mut st = db.prepare_cached("SELECT id, def FROM comp_family WHERE instr(def, 'cuts') > 0 ORDER BY id")?;
    let defs = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    let mut out = vec![];
    for (id, def) in defs {
        let mut h = DefaultHasher::new();
        def.hash(&mut h);
        let mut g = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let known = g.get_or_insert_with(HashMap::new);
        if known.len() > 4096 {
            known.clear();
        }
        let yes = *known
            .entry(h.finish())
            .or_insert_with(|| Family::parse(&def).is_ok_and(|f| f.solids.iter().any(|s| f.cuts_host(s))));
        if yes {
            out.push(id);
        }
    }
    Ok(out)
}

/// Roofs and floors of a level under the plan box of an instance without a host.
fn under(db: &Connection, level: i64, b: [f64; 4]) -> Result<Vec<(&'static str, i64)>, Error> {
    let mut out = vec![];
    let mut st = db.prepare_cached(
        "SELECT t.id FROM slab t JOIN slab_vertex v ON v.slab=t.id AND v.ring=0 WHERE t.level=?1 GROUP BY t.id \
         HAVING MIN(v.x)<?4 AND MAX(v.x)>?2 AND MIN(v.y)<?5 AND MAX(v.y)>?3 ORDER BY t.id",
    )?;
    for id in st.query_map(params![level, b[0], b[1], b[2], b[3]], |r| r.get(0))? {
        out.push(("slab", id?));
    }
    // the vertices of a roof are a profile or an arrow for some kinds: its body gives the plan box
    let roofs: Vec<i64> =
        db.prepare_cached("SELECT id FROM roof WHERE level=?1 ORDER BY id")?.query_map([level], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for id in roofs {
        let Ok(m) = crate::roofs::mesh_db(db, id) else { continue };
        let (lo, hi) = m.positions.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| {
            ([lo[0].min(p.x), lo[1].min(p.y)], [hi[0].max(p.x), hi[1].max(p.y)])
        });
        if lo[0] < b[2] && hi[0] > b[0] && lo[1] < b[3] && hi[1] > b[1] {
            out.push(("roof", id));
        }
    }
    Ok(out)
}

/// Rewrites both tables. True when some instance cuts a host by its own shape or such a cut came
/// or went: the recompute is then a full one. A reveal couples nothing but its wall.
pub(crate) fn sync(db: &Connection) -> Result<bool, Error> {
    let fams = families(db)?;
    let mut cuts: Vec<(i64, &'static str, i64, bool)> = vec![];
    let mut shaped: Vec<(i64, f64)> = vec![];
    let mut any = false;
    for f in fams {
        type Row = (i64, i64, CompHost, Option<i64>, Option<[f64; 4]>);
        let rows: Vec<Row> = db
            .prepare_cached(
                "SELECT c.id, c.level, c.host_wall, c.host_slab, c.host_ceiling, o.opening, q.x0, q.y0, q.x1, q.y1, c.host_roof \
                 FROM comp c JOIN comp_type t ON t.id=c.ctype LEFT JOIN opening_comp o ON o.comp=c.id \
                 LEFT JOIN comp_qty q ON q.comp=c.id WHERE t.family=?1 ORDER BY c.id",
            )?
            .query_map([f], |r| {
                let b = match r.get::<_, Option<f64>>(6)? {
                    Some(x0) => Some([x0, r.get(7)?, r.get(8)?, r.get(9)?]),
                    None => None,
                };
                let host = crate::components::host_of_cols((r.get(2)?, r.get(3)?, r.get(4)?), r.get(10)?, None);
                Ok((r.get(0)?, r.get(1)?, host, r.get(5)?, b))
            })?
            .collect::<Result<_, _>>()?;
        for (id, level, host, opening, b) in rows {
            any = true;
            match (host, opening) {
                (CompHost::Wall(w), Some(o)) => {
                    // a hole that cannot be made keeps the rectangle
                    if let Some(a) = crate::components::host_voids(db, id).ok().and_then(|v| v.area) {
                        cuts.push((id, "wall", w, false));
                        shaped.push((o, a));
                    }
                }
                (CompHost::Wall(w), None) => cuts.push((id, "wall", w, false)),
                (CompHost::Floor(s), _) => cuts.push((id, "slab", s, false)),
                (CompHost::Roof { id: r, .. }, _) => cuts.push((id, "roof", r, false)),
                (CompHost::Ceiling(_), _) => {}
                (CompHost::None, _) => {
                    if let Some(b) = b {
                        cuts.extend(under(db, level, b)?.into_iter().map(|(k, r)| (id, k, r, false)));
                    }
                }
            }
        }
    }
    // a wall whose hole is not the rectangle takes the same way; a shape its family draws comes first
    for (comp, wall) in crate::opening_reveal::cutters(db)? {
        cuts.push((comp, "wall", wall, true));
    }
    cuts.sort();
    cuts.dedup_by_key(|c| (c.0, c.1, c.2));
    shaped.sort_by_key(|s| s.0);
    let old: Vec<(i64, String, i64, bool)> = db
        .prepare_cached(
            "SELECT h.comp, h.kind, h.ref, EXISTS(SELECT 1 FROM host_cut_reveal r WHERE r.comp=h.comp AND r.wall=h.ref AND h.kind='wall') \
             FROM host_cut h ORDER BY h.comp, h.kind, h.ref",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut changed = false;
    let old: Vec<(i64, &str, i64, bool)> = old.iter().map(|c| (c.0, c.1.as_str(), c.2, c.3)).collect();
    if old != cuts {
        changed = !old.iter().filter(|c| !c.3).eq(cuts.iter().filter(|c| !c.3));
        // only the rows that differ: an edit of one window leaves those of the others alone
        let was: HashSet<(i64, &str, i64)> = old.iter().map(|c| (c.0, c.1, c.2)).collect();
        let now: HashSet<(i64, &str, i64)> = cuts.iter().map(|c| (c.0, c.1, c.2)).collect();
        let mut del = db.prepare_cached("DELETE FROM host_cut WHERE comp=?1 AND kind=?2 AND ref=?3")?;
        for c in old.iter().filter(|c| !now.contains(&(c.0, c.1, c.2))) {
            del.execute(params![c.0, c.1, c.2])?;
        }
        let mut put = db.prepare_cached("INSERT INTO host_cut VALUES (?1,?2,?3)")?;
        for c in cuts.iter().filter(|c| !was.contains(&(c.0, c.1, c.2))) {
            put.execute(params![c.0, c.1, c.2])?;
        }
        let was: HashSet<(i64, i64)> = db
            .prepare_cached("SELECT comp, wall FROM host_cut_reveal")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let now: HashSet<(i64, i64)> = cuts.iter().filter(|c| c.3).map(|c| (c.0, c.2)).collect();
        let mut del = db.prepare_cached("DELETE FROM host_cut_reveal WHERE comp=?1")?;
        for c in was.difference(&now) {
            del.execute([c.0])?;
        }
        let mut put = db.prepare_cached("INSERT INTO host_cut_reveal VALUES (?1,?2)")?;
        for c in now.difference(&was) {
            put.execute(params![c.0, c.1])?;
        }
    }
    let old: Vec<(i64, f64)> = db
        .prepare_cached("SELECT opening, area FROM opening_shape ORDER BY opening")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    if old != shaped {
        changed = true;
        db.execute("DELETE FROM opening_shape", [])?;
        for s in &shaped {
            db.execute("INSERT INTO opening_shape VALUES (?1,?2)", params![s.0, s.1])?;
        }
    }
    Ok(any || changed)
}

/// Voids of an instance for its host: the bodies in world coordinates, and for a door or window
/// the area of the hole in the middle of the wall (`None`: no hole).
#[derive(Default)]
pub(crate) struct Voids {
    pub meshes: Vec<Mesh>,
    pub area: Option<f64>,
}

pub(crate) fn bodies(db: &Connection, comp: i64) -> Result<Vec<Body>, Error> {
    let v = crate::components::host_voids(db, comp)?;
    Ok(v.meshes.iter().map(|m| Body::from_mesh(m, 0)).collect())
}

/// A void as deep as the wall: the ends of one that crosses the middle of the wall move out to
/// `lo` and `hi`, so an opening drawn shallower than this wall still goes through.
pub(crate) fn through(m: &mut Mesh, lo: f64, hi: f64) {
    let (y0, y1) = m.positions.iter().fold((f64::MAX, f64::MIN), |r, p| (r.0.min(p.y), r.1.max(p.y)));
    let mid = (lo + hi) / 2.0;
    if ![0.0, mid].iter().any(|y| y0 < *y && y1 > *y) {
        return;
    }
    for p in &mut m.positions {
        if hi > y1 && p.y > y1 - 1e-6 {
            p.y = hi;
        } else if lo < y0 && p.y < y0 + 1e-6 {
            p.y = lo;
        }
    }
}

/// A void of an element on a roof that passes `mid`, the middle of the thickness, goes through:
/// its lowest and highest ends move out to `lo` and `hi`. A shallower one stays a recess.
pub(crate) fn through_roof(m: &mut Mesh, (lo, hi): (f64, f64), mid: f64) {
    let (z0, z1) = m.positions.iter().fold((f64::MAX, f64::MIN), |r, p| (r.0.min(p.z), r.1.max(p.z)));
    if !(z0 < mid && z1 > mid) {
        return;
    }
    for p in &mut m.positions {
        if p.z > z1 - 1e-6 {
            p.z = z1.max(hi + 0.01);
        } else if p.z < z0 + 1e-6 {
            p.z = z0.min(lo - 0.01);
        }
    }
}

/// Area of the voids together in the plane y = `y`.
pub(crate) fn area_at(ms: &[Mesh], y: f64) -> f64 {
    let mut all = Body::default();
    for m in ms {
        // (x, y, z) -> (x, -z, y): the plane lies flat
        let flat = Mesh {
            positions: m.positions.iter().map(|p| v3(p.x, -p.z, p.y)).collect(),
            triangles: m.triangles.clone(),
            face_of: m.face_of.clone(),
        };
        all = all.union(&Body::from_mesh(&flat, 0), ddc_geom::Tol::default());
    }
    ddc_geom::mass::section_rings(&all, y).iter().map(|r| ddc_geom::poly::area(r)).sum::<f64>().abs()
}

impl Model {
    /// Instances that cut a host: (component, host kind, host).
    pub fn host_cuts(&self) -> Result<Vec<(i64, String, i64)>, Error> {
        let mut st = self.db.prepare_cached("SELECT comp, kind, ref FROM host_cut ORDER BY comp, kind, ref")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Doors and windows whose hole is the shape their family draws, not the rectangle.
    pub fn shaped_openings(&self) -> Result<HashSet<i64>, Error> {
        let mut st = self.db.prepare_cached("SELECT opening FROM opening_shape")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Hole areas of those openings; every other opening's is width × height.
    pub fn shaped_opening_areas(&self) -> Result<std::collections::HashMap<i64, f64>, Error> {
        let mut st = self.db.prepare_cached("SELECT opening, area FROM opening_shape")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The bodies an instance takes out of its host, in world coordinates.
    pub fn host_void_meshes(&self, comp: i64) -> Result<Vec<Mesh>, Error> {
        Ok(crate::components::host_voids(&self.db, comp)?.meshes)
    }

    /// Roof body as shown: with the holes of the components standing in it.
    pub fn roof_mesh_open(&self, id: i64) -> Result<Mesh, Error> {
        let cut: bool = self
            .db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM host_cut WHERE kind='roof' AND ref=?1)")?
            .query_row([id], |r| r.get(0))?;
        match cut {
            true => Ok(self.cut_mesh("roof", id)?.map_or_else(|| self.roof_mesh(id), Ok)?),
            false => self.roof_mesh(id),
        }
    }
}

#[cfg(test)]
#[path = "host_voids_tests.rs"]
mod tests;
