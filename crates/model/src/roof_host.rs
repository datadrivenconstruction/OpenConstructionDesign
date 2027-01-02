// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Components standing on a roof: `comp.host_roof`, x and y in plan, z off the roof surface. One
//! that lies in the slope takes the tilt of its face and measures z along the normal; a plumb one
//! stays vertical. `comp.host_plumb` is the instance's own word, empty: as the family says
//! (`host <kind> plumb`). Only the plan point is stored, so the element follows every change of
//! the roof. `comp_lean` is derived: the whole tilt in the world, written with `comp_qty`.

use std::collections::HashMap;

use ddc_geom::roof::Roof;
use ddc_geom::{v2, V2};
use rusqlite::{params, Connection};

use crate::components::{matrix_quat, quat_matrix};
use crate::{ElementWarning, Error, Model};

/// Oldest format whose build knows a roof host: an older one would leave the element at its level.
const READER: i64 = 68;

/// Word after the host kind in a family text (`Family::plumb`), found without parsing.
const PLUMB_DEF: &str = "(instr({d}, 'none plumb') > 0 OR instr({d}, 'wall plumb') > 0 OR instr({d}, 'floor plumb') > 0 \
     OR instr({d}, 'ceiling plumb') > 0 OR instr({d}, 'face plumb') > 0)";

fn claim_sql() -> String {
    format!("UPDATE meta SET value={READER} WHERE key='min_reader' AND CAST(value AS INTEGER)<{READER}")
}

/// Schema step 68: the two columns, their index and `comp_lean`; a file that comes to hold an
/// element on a roof raises its `min_reader`, by trigger, so that every way a row arrives counts.
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    for c in ["host_roof", "host_plumb"] {
        let have: bool =
            db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('comp') WHERE name=?1)", [c], |r| r.get(0))?;
        if !have {
            db.execute_batch(&format!("ALTER TABLE comp ADD COLUMN {c} INTEGER"))?;
        }
    }
    let (claim, def) = (claim_sql(), PLUMB_DEF.replace("{d}", "NEW.def"));
    db.execute_batch(&format!(
        "CREATE INDEX IF NOT EXISTS comp_host_roof ON comp(host_roof);
         CREATE TABLE IF NOT EXISTS comp_lean(comp INTEGER PRIMARY KEY, tilt TEXT NOT NULL);
         CREATE TRIGGER IF NOT EXISTS comp_roof_new AFTER INSERT ON comp WHEN NEW.host_roof IS NOT NULL BEGIN {claim}; END;
         CREATE TRIGGER IF NOT EXISTS comp_roof_set AFTER UPDATE OF host_roof ON comp WHEN NEW.host_roof IS NOT NULL BEGIN {claim}; END;
         CREATE TRIGGER IF NOT EXISTS comp_plumb_new AFTER INSERT ON comp_family WHEN {def} BEGIN {claim}; END;
         CREATE TRIGGER IF NOT EXISTS comp_plumb_set AFTER UPDATE OF def ON comp_family WHEN {def} BEGIN {claim}; END;"
    ))?;
    Ok(())
}

/// Claims [`READER`] for a file that already holds such rows.
pub(crate) fn claim(db: &Connection) -> Result<(), Error> {
    db.execute(
        &format!(
            "{} AND (EXISTS(SELECT 1 FROM comp WHERE host_roof IS NOT NULL) OR EXISTS(SELECT 1 FROM comp_family WHERE {}))",
            claim_sql(),
            PLUMB_DEF.replace("{d}", "def")
        ),
        [],
    )?;
    Ok(())
}

/// Where an element meets its roof.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoofSeat {
    /// Elevation of the roof surface over the plan point.
    pub z: f64,
    /// Unit normal of the face, upward.
    pub normal: (f64, f64, f64),
    /// False past the eaves: the plane of the nearest face goes on.
    pub over: bool,
    /// Thickness of the roof along the normal.
    pub thickness: f64,
}

impl RoofSeat {
    fn at(roof: &(Roof, f64), x: f64, y: f64) -> Option<RoofSeat> {
        let (z, n, over) = roof.0.seat_at(v2(x, y))?;
        Some(RoofSeat { z, normal: (n.x, n.y, n.z), over, thickness: roof.1 })
    }

    /// World direction of the eaves (rising to the left): the turn that sets local x along them;
    /// 0 on a flat roof.
    pub fn along(&self) -> f64 {
        match self.normal.0.hypot(self.normal.1) < 1e-9 {
            true => 0.0,
            // uphill is -(nx, ny); x is uphill turned clockwise
            false => self.normal.0.atan2(-self.normal.1),
        }
    }

    /// Point `off` above the surface over (x, y): along the normal, or straight up when `plumb`.
    pub fn origin(&self, x: f64, y: f64, off: f64, plumb: bool) -> (f64, f64, f64) {
        let n = if plumb { (0.0, 0.0, 1.0) } else { self.normal };
        (x + n.0 * off, y + n.1 * off, self.z + n.2 * off)
    }

    /// (x, y, off) whose [`Self::origin`] is the world point `p`, on the plane of this face.
    pub fn foot(&self, x: f64, y: f64, p: (f64, f64, f64), plumb: bool) -> (f64, f64, f64) {
        let n = self.normal;
        let plane = |q: (f64, f64)| self.z - (n.0 * (q.0 - x) + n.1 * (q.1 - y)) / n.2;
        if plumb {
            return (p.0, p.1, p.2 - plane((p.0, p.1)));
        }
        let off = (p.2 - plane((p.0, p.1))) * n.2;
        (p.0 - n.0 * off, p.1 - n.1 * off, off)
    }

    /// World placement of an element whose foot is over (x, y).
    pub fn place(&self, (x, y, off): (f64, f64, f64), rotation: f64, plumb: bool) -> crate::Placement {
        let tilt = if plumb { None } else { self.lean(rotation, None) };
        crate::Placement { origin: self.origin(x, y, off, plumb), rotation, mirror: false, tilt }
    }

    /// Tilt in the instance's frame that lays an element turned by `rotation` into the slope,
    /// after its own `tilt`.
    pub(crate) fn lean(&self, rotation: f64, tilt: Option<[f64; 4]>) -> Option<[f64; 4]> {
        let (nx, ny, nz) = self.normal;
        let h = nx.hypot(ny);
        if h < 1e-9 {
            return tilt;
        }
        // about the level line z × n, seen from the frame turned by `rotation`
        let (half, (s, c)) = (h.atan2(nz) / 2.0, rotation.sin_cos());
        let (ax, ay) = (-ny / h, nx / h);
        let q = [(ax * c + ay * s) * half.sin(), (ay * c - ax * s) * half.sin(), 0.0, half.cos()];
        let Some(own) = tilt else { return Some(q) };
        let (a, b) = (quat_matrix(q), quat_matrix(own));
        Some(matrix_quat(std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))))
    }
}

/// Roofs by id, each shaped once: joined to its target, without the holes in it.
#[derive(Default)]
pub(crate) struct Roofs(HashMap<i64, Option<(Roof, f64)>>);

impl Roofs {
    /// `None`: no such roof, or one that cannot be built.
    pub(crate) fn seat(&mut self, db: &Connection, roof: i64, x: f64, y: f64) -> Option<RoofSeat> {
        self.shape(db, roof).and_then(|r| RoofSeat::at(r, x, y))
    }

    /// The faces something can stand on, in plan.
    pub(crate) fn outlines(&mut self, db: &Connection, roof: i64) -> Vec<Vec<V2>> {
        let faces = self.shape(db, roof).map_or(&[][..], |r| &r.0.faces);
        faces.iter().filter(|f| f.sloped).map(|f| f.pts.iter().map(|p| v2(p.x, p.y)).collect()).collect()
    }

    fn shape(&mut self, db: &Connection, roof: i64) -> Option<&(Roof, f64)> {
        self.0
            .entry(roof)
            .or_insert_with(|| {
                let s = crate::roofs::load(db, roof).ok()?;
                Some((crate::roof_edge::shape(db, roof, &s).ok()?, crate::roofs::layer_sum(db, s.slab_type).ok()?))
            })
            .as_ref()
    }
}

/// Lowest and highest z of the roof in the frame of a component over its own plan reach, m:
/// `reach` is the farthest a void stands off the insertion point, `off` the height of that point
/// off the surface.
pub(crate) fn span(seat: &RoofSeat, reach: f64, off: f64, plumb: bool) -> (f64, f64) {
    if !plumb {
        return (-off - seat.thickness, -off);
    }
    let rise = seat.normal.0.hypot(seat.normal.1) / seat.normal.2 * reach;
    (-off - seat.thickness / seat.normal.2 - rise, -off + rise)
}

/// Elements that a change of their roof left past its edge: they stay where they are.
pub(crate) fn warnings(db: &Connection) -> Result<Vec<ElementWarning>, Error> {
    let rows: Vec<(i64, i64, f64, f64)> = db
        .prepare_cached("SELECT id, host_roof, x, y FROM comp WHERE host_roof IS NOT NULL ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut roofs = Roofs::default();
    let mut out = vec![];
    for (id, roof, x, y) in rows {
        let message = match roofs.seat(db, roof, x, y) {
            Some(s) if s.over => continue,
            Some(_) => format!("stands outside roof {roof}: it stays on the plane of the nearest slope; move it back or delete it"),
            None => format!("roof {roof} under it cannot be built, the element is not shown"),
        };
        out.push(ElementWarning { table: "comp", id, message });
    }
    Ok(out)
}

/// Where a component at `at` on roof `id` stands `dz` higher; None without a seat there. Refused when
/// another face than its own, or none, would carry it.
fn lifted(db: &Connection, id: i64, at: (f64, f64, f64), dz: f64, plumb: bool) -> Result<Option<(f64, f64, f64)>, Error> {
    let mut roofs = Roofs::default();
    let Some(seat) = roofs.seat(db, id, at.0, at.1) else { return Ok(None) };
    let p = seat.origin(at.0, at.1, at.2, plumb);
    let to = (p.0, p.1, p.2 + dz);
    let foot = seat.foot(at.0, at.1, to, plumb);
    let stands = roofs.seat(db, id, foot.0, foot.1).filter(|s| s.over || !seat.over).is_some_and(|s| {
        let q = s.origin(foot.0, foot.1, foot.2, plumb);
        (q.0 - to.0).hypot(q.1 - to.1).hypot(q.2 - to.2) < 1e-6
    });
    match stands {
        true => Ok(Some(foot)),
        false => Err(Error::Invalid("e3d.err.off_slope".into())),
    }
}

/// Shifts a component on a roof by `dz` straight up; false when it stands on no roof.
pub(crate) fn raise(db: &Connection, comp: i64, dz: f64) -> Result<bool, Error> {
    let s = crate::components::spec_of(db, comp)?;
    let crate::CompHost::Roof { id, plumb } = s.host else { return Ok(false) };
    let plumb = crate::components::stands_plumb(db, s.ctype, plumb)?;
    let Some(q) = lifted(db, id, s.at, dz, plumb)? else { return Ok(false) };
    db.execute("UPDATE comp SET x=?2, y=?3, z=?4 WHERE id=?1", params![comp, q.0, q.1, q.2])?;
    Ok(true)
}

/// The highest roof of `level` over plan point (x, y).
pub(crate) fn over(db: &Connection, level: i64, x: f64, y: f64) -> Result<Option<(i64, RoofSeat)>, Error> {
    let ids: Vec<i64> = db
        .prepare_cached("SELECT id FROM roof WHERE level=?1 ORDER BY id")?
        .query_map([level], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut roofs = Roofs::default();
    let seats = ids.into_iter().filter_map(|id| Some((id, roofs.seat(db, id, x, y).filter(|s| s.over)?)));
    Ok(seats.max_by(|a, b| a.1.z.total_cmp(&b.1.z)))
}

/// Hosted components take the level of their roof.
pub(crate) fn follow_level(db: &Connection, roof: i64) -> Result<(), Error> {
    let sql = "UPDATE comp SET level=(SELECT level FROM roof WHERE id=?1) WHERE host_roof=?1 \
               AND level<>(SELECT level FROM roof WHERE id=?1)";
    db.execute(sql, [roof])?;
    Ok(())
}

impl Model {
    /// Where an element placed at plan point (x, y) would sit on roof `id`.
    pub fn roof_seat(&self, id: i64, x: f64, y: f64) -> Option<RoofSeat> {
        Roofs::default().seat(&self.db, id, x, y)
    }

    /// Where a component at `at` (x, y, height off the surface) on roof `id` stands `dz` higher; None
    /// without a seat there, an error past a ridge or an edge.
    pub fn roof_lift(&self, id: i64, at: (f64, f64, f64), dz: f64, plumb: bool) -> Result<Option<(f64, f64, f64)>, Error> {
        lifted(&self.db, id, at, dz, plumb)
    }

    /// The roof over plan point (x, y) on `level`: the highest of those there.
    pub fn roof_over(&self, level: i64, x: f64, y: f64) -> Result<Option<(i64, RoofSeat)>, Error> {
        over(&self.db, level, x, y)
    }

    /// Whether an instance of type `ctype` stands plumb on a roof; `own` is its own word.
    pub fn stands_plumb(&self, ctype: i64, own: Option<bool>) -> Result<bool, Error> {
        crate::components::stands_plumb(&self.db, ctype, own)
    }
}

#[cfg(test)]
#[path = "roof_host_tests.rs"]
mod tests;
