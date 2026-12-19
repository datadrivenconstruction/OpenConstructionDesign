// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What placed components take out of their hosts: a family says `void cuts(host)`, and its
//! instance cuts the wall or floor it stands on, or the floor and roof it stands in when it has
//! no host. The cut runs through the join machinery (`mass`): display, plan, quantities, IFC.
//! For a door or window the void replaces the rectangle of the opening row, which stays for the
//! schedules. Two derived tables, written before and after the components are regenerated:
//! `host_cut` (who cuts whom) and `opening_shape` (openings cut by a shape, with its area).

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use ddc_geom::component::Family;
use ddc_geom::csg::Body;
use ddc_geom::mesh::Mesh;
use ddc_geom::v3;
use rusqlite::{params, Connection};

use crate::{Error, Model};

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS host_cut(comp INTEGER NOT NULL, kind TEXT NOT NULL, ref INTEGER NOT NULL,\
         PRIMARY KEY(comp, kind, ref));\
         CREATE TABLE IF NOT EXISTS opening_shape(opening INTEGER PRIMARY KEY, area REAL NOT NULL);",
    )?;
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

/// Rewrites both tables. True when some instance cuts a host or a cut came or went: the recompute
/// is then a full one.
pub(crate) fn sync(db: &Connection) -> Result<bool, Error> {
    let fams = families(db)?;
    let mut cuts: Vec<(i64, &'static str, i64)> = vec![];
    let mut shaped: Vec<(i64, f64)> = vec![];
    let mut any = false;
    for f in fams {
        type Row = (i64, i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<[f64; 4]>);
        let rows: Vec<Row> = db
            .prepare_cached(
                "SELECT c.id, c.level, c.host_wall, c.host_slab, c.host_ceiling, o.opening, q.x0, q.y0, q.x1, q.y1 \
                 FROM comp c JOIN comp_type t ON t.id=c.ctype LEFT JOIN opening_comp o ON o.comp=c.id \
                 LEFT JOIN comp_qty q ON q.comp=c.id WHERE t.family=?1 ORDER BY c.id",
            )?
            .query_map([f], |r| {
                let b = match r.get::<_, Option<f64>>(6)? {
                    Some(x0) => Some([x0, r.get(7)?, r.get(8)?, r.get(9)?]),
                    None => None,
                };
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, b))
            })?
            .collect::<Result<_, _>>()?;
        for (id, level, wall, slab, ceiling, opening, b) in rows {
            any = true;
            match (wall, slab, ceiling, opening) {
                (Some(w), _, _, Some(o)) => {
                    // a hole that cannot be made keeps the rectangle
                    if let Some(a) = crate::components::host_voids(db, id).ok().and_then(|v| v.area) {
                        cuts.push((id, "wall", w));
                        shaped.push((o, a));
                    }
                }
                (Some(w), ..) => cuts.push((id, "wall", w)),
                (_, Some(s), ..) => cuts.push((id, "slab", s)),
                (_, _, Some(_), _) => {}
                _ => {
                    if let Some(b) = b {
                        cuts.extend(under(db, level, b)?.into_iter().map(|(k, r)| (id, k, r)));
                    }
                }
            }
        }
    }
    cuts.sort();
    shaped.sort_by_key(|s| s.0);
    let old: Vec<(i64, String, i64)> = db
        .prepare_cached("SELECT comp, kind, ref FROM host_cut ORDER BY comp, kind, ref")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut changed = false;
    if old.len() != cuts.len() || old.iter().zip(&cuts).any(|(a, b)| (a.0, a.1.as_str(), a.2) != *b) {
        changed = true;
        db.execute("DELETE FROM host_cut", [])?;
        for c in &cuts {
            db.execute("INSERT INTO host_cut VALUES (?1,?2,?3)", params![c.0, c.1, c.2])?;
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
