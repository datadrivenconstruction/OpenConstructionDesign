// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rooms under roofs: the body of a room ends at the underside of the whole roof build-up above
//! it. The volume, the 3D body and the exported space all come from `RoofLids::over`; the floor
//! area of a room stays the area of its outline.

use std::cell::OnceCell;
use std::collections::BTreeMap;

use ddc_geom::mesh::Mesh;
use ddc_geom::nurbs::{tessellate_trimmed, TessTol};
use ddc_geom::under_roof::{under_roof, Lid, UnderRoof};
use ddc_geom::{v2, V2};
use rusqlite::{params, Connection};

use crate::roofs::{RoofKind, RoofSpec, EAVE_MAX};
use crate::{Error, Model, ShellKind};

/// Curved roofs as flat facets: within 5 mm of the surface, at most 64 rows of them.
const CURVED: TessTol = TessTol { chord: 5e-3, angle: 0.2, max_per_dir: 64 };
/// The same for a body that is only picked with the mouse.
const ROUGH: TessTol = TessTol { chord: 5e-2, angle: 0.5, max_per_dir: 16 };

enum Source {
    Roof(Box<RoofSpec>),
    Shell,
}

struct Near {
    id: i64,
    source: Source,
    /// Plan box the roof cannot leave; None when it is not known without building it.
    bb: Option<[f64; 4]>,
    lids: OnceCell<Vec<Lid>>,
}

/// Roofs of the project; each is built only when a room lies under it.
pub(crate) struct RoofLids(Vec<Near>, TessTol);

fn boxed<'a>(pts: impl Iterator<Item = &'a (f64, f64)>, pad: f64) -> [f64; 4] {
    let b = pts.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]);
    [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]
}

impl RoofLids {
    pub(crate) fn read(db: &Connection) -> Result<RoofLids, Error> {
        let ids = |table: &str, sql: &str| -> Result<Vec<i64>, Error> {
            let there: bool = db
                .prepare_cached("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)")?
                .query_row([table], |r| r.get(0))?;
            if !there {
                return Ok(vec![]);
            }
            let mut st = db.prepare_cached(sql)?;
            let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok(v)
        };
        let mut out = vec![];
        for id in ids("roof", "SELECT id FROM roof ORDER BY id")? {
            let Ok(s) = crate::roofs::load(db, id) else { continue };
            let bb = match &s.kind {
                RoofKind::Footprint { ring, .. } | RoofKind::Arrow { ring, .. } => {
                    Some(boxed(ring.iter(), 2.0 * EAVE_MAX.max(s.overhang)))
                }
                RoofKind::Extrusion { .. } => None,
            };
            out.push(Near { id, source: Source::Roof(Box::new(s)), bb, lids: OnceCell::new() });
        }
        for id in ids("shell_elem", "SELECT id FROM shell_elem WHERE kind='roof' ORDER BY id")? {
            out.push(Near { id, source: Source::Shell, bb: None, lids: OnceCell::new() });
        }
        Ok(RoofLids(out, CURVED))
    }

    /// The body of a room over `rings` from `floor` up to `floor + h`; None when no roof reaches
    /// into it and it is a plain prism.
    pub(crate) fn over(&self, db: &Connection, rings: &[Vec<(f64, f64)>], floor: f64, h: f64) -> Option<UnderRoof> {
        let outer = rings.first().filter(|r| r.len() >= 3)?;
        let r = boxed(outer.iter(), 0.0);
        let above: Vec<&Vec<Lid>> = self
            .0
            .iter()
            .filter(|n| n.bb.is_none_or(|b| b[0] < r[2] && r[0] < b[2] && b[1] < r[3] && r[1] < b[3]))
            .map(|n| n.lids.get_or_init(|| n.build(db, &self.1)))
            .filter(|l| !l.is_empty())
            .collect();
        if above.is_empty() {
            return None;
        }
        let rings: Vec<Vec<V2>> = rings.iter().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).collect();
        under_roof(&rings, floor, h, &above)
    }
}

impl Near {
    /// Faces in world height. A roof that cannot be built covers nothing, as for the wall tops.
    fn build(&self, db: &Connection, curved: &TessTol) -> Vec<Lid> {
        match &self.source {
            Source::Roof(s) => {
                let t = crate::roofs::layer_sum(db, s.slab_type).unwrap_or(0.0);
                crate::roofs::cut_geometry(db, self.id, s).map_or(vec![], |g| g.lids(t))
            }
            Source::Shell => shell_lids(db, self.id, curved).unwrap_or_default(),
        }
    }
}

fn shell_lids(db: &Connection, id: i64, curved: &TessTol) -> Result<Vec<Lid>, Error> {
    let s = crate::shell_elem::read(db, id)?;
    if s.kind != ShellKind::Roof {
        return Ok(vec![]);
    }
    let z0: f64 = db.query_row("SELECT elevation FROM level WHERE id=?1", [s.level], |r| r.get(0))?;
    let m = tessellate_trimmed(&s.surface, &s.full_trim()?, curved)
        .map_err(|e| Error::Geom(format!("shell: {e}")))?
        .mesh;
    let (lo, hi) = s.offsets().iter().fold((0.0f64, 0.0f64), |b, o| (b.0.min(o.0), b.1.max(o.1)));
    Ok(m.triangles
        .iter()
        .filter_map(|t| {
            let [p, q, r] = t.map(|i| m.positions[i as usize]);
            let n = (q - p).cross(r - p);
            let nz = n.z / n.len().max(1e-300);
            if nz.abs() < 1e-3 {
                return None;
            }
            let (a, b) = (-n.x / n.z, -n.y / n.z);
            let c = p.z + z0 - a * p.x - b * p.y;
            // the build-up measured upright; near a vertical edge no thicker than five times itself
            let up = nz.signum() * nz.abs().max(0.2);
            let (x, y) = (lo / up, hi / up);
            Some(Lid {
                ring: [p, q, r].map(|v| v2(v.x, v.y)).to_vec(),
                top: [a, b, c + x.max(y)],
                under: [a, b, c + x.min(y)],
            })
        })
        .collect())
}

/// Rooms whose stored volume, computed by another version, goes through a roof, with the volume
/// below it. Tables this version computed are right as they are.
fn outdated(db: &Connection) -> Result<Vec<(i64, f64)>, Error> {
    if crate::regen::is_sealed(db)? {
        return Ok(vec![]);
    }
    let roofs = RoofLids::read(db)?;
    if roofs.0.is_empty() {
        return Ok(vec![]);
    }
    let mut st = db.prepare(
        "SELECT q.room, r.height, q.area, q.volume, q.rings, l.elevation FROM room_qty q JOIN room r ON r.id=q.room \
         JOIN level l ON l.id=r.level ORDER BY q.room",
    )?;
    let mut rows = st.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        // a row that cannot be read is left to the next recompute
        let Ok(rings) = serde_json::from_str::<Vec<Vec<(f64, f64)>>>(&r.get::<_, String>(4)?) else { continue };
        let (area, was): (f64, f64) = (r.get(2)?, r.get(3)?);
        if let Some(u) = roofs.over(db, &rings, r.get(5)?, r.get(1)?) {
            let v = area * u.mean_height();
            if (v - was).abs() > 1e-9 * was.abs().max(1.0) {
                out.push((r.get(0)?, v));
            }
        }
    }
    Ok(out)
}

/// As a project opens, before anything reads it and outside the undo history: room volumes of
/// another version end at the roof. A project that cannot be written gets a temporary view in
/// place of `room_qty`. When this fails the project opens with the figures it has.
pub(crate) fn renew_volumes(db: &Connection, read_only: bool) {
    if let Err(e) = renew(db, read_only) {
        eprintln!("room volumes under roofs not renewed: {e}");
    }
}

fn renew(db: &Connection, read_only: bool) -> Result<(), Error> {
    let rows = outdated(db)?;
    if rows.is_empty() {
        return Ok(());
    }
    if read_only {
        db.execute_batch("CREATE TEMP TABLE room_volume(room INTEGER PRIMARY KEY, volume REAL NOT NULL)")?;
        for (id, v) in rows {
            db.execute("INSERT INTO temp.room_volume VALUES (?1,?2)", params![id, v])?;
        }
        db.execute_batch(
            "CREATE TEMP VIEW room_qty AS SELECT q.rowid AS rowid, q.room AS room, q.area AS area, q.perimeter AS perimeter, \
             COALESCE(n.volume, q.volume) AS volume, q.rings AS rings \
             FROM main.room_qty q LEFT JOIN temp.room_volume n ON n.room=q.room",
        )?;
        return Ok(());
    }
    let tx = db.unchecked_transaction()?;
    for (id, v) in rows {
        tx.execute("UPDATE room_qty SET volume=?2 WHERE room=?1", params![id, v])?;
    }
    tx.commit()?;
    Ok(())
}

impl Model {
    /// Bodies of the level's rooms that a roof lowers, floor at height 0. A room without an entry
    /// is the prism of its outline and height; None: the roof leaves nothing of it.
    pub fn room_bodies(&self, level: i64) -> Result<BTreeMap<i64, Option<Mesh>>, Error> {
        self.bodies(level, CURVED)
    }

    /// [`Self::room_bodies`] with curved roofs in few facets, for picking.
    pub fn room_bodies_rough(&self, level: i64) -> Result<BTreeMap<i64, Option<Mesh>>, Error> {
        self.bodies(level, ROUGH)
    }

    fn bodies(&self, level: i64, curved: TessTol) -> Result<BTreeMap<i64, Option<Mesh>>, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT r.id, r.height, q.rings, l.elevation FROM room r JOIN room_qty q ON q.room=r.id \
             JOIN level l ON l.id=r.level WHERE r.level=?1 ORDER BY r.id",
        )?;
        let rows: Vec<(i64, f64, String, f64)> =
            st.query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
        let mut out = BTreeMap::new();
        if rows.is_empty() {
            return Ok(out);
        }
        let roofs = RoofLids(RoofLids::read(&self.db)?.0, curved);
        for (id, h, rings, floor) in rows {
            let rings: Vec<Vec<(f64, f64)>> = serde_json::from_str(&rings)?;
            if let Some(u) = roofs.over(&self.db, &rings, floor, h) {
                out.insert(id, u.mesh(0.0));
            }
        }
        Ok(out)
    }
}
