// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an assembly sheet reads from the model for any set of elements: their common box in the
//! world, the level their middle stands on, the parts they are made of (layers, materials,
//! volumes) and the instances of a family.

use rusqlite::{params, Row};

use crate::{ElKey, Error, Model};

/// One part of an element: a layer of a wall or a floor, or the whole member or component.
#[derive(Clone, Debug, PartialEq)]
pub struct PartQty {
    pub table: String,
    pub id: i64,
    /// Name of the element's type; empty where it has none.
    pub label: String,
    pub material: String,
    /// m3, 0 where the model holds none.
    pub volume: f64,
    /// m2, 0 where the model holds none.
    pub area: f64,
}

/// Query of the parts of one element (`?1` is its id): type name, material, volume, area.
fn parts_sql(table: &str) -> Option<&'static str> {
    Some(match table {
        "wall" => {
            "SELECT t.name, q.material, q.volume, q.plan_area FROM wall_qty q JOIN wall e ON e.id=q.wall \
             JOIN wall_type t ON t.id=e.wtype WHERE q.wall=?1 ORDER BY q.pos"
        }
        "slab" => {
            "SELECT t.name, q.material, q.volume, q.area FROM slab_qty q JOIN slab e ON e.id=q.slab \
             JOIN slab_type t ON t.id=e.stype WHERE q.slab=?1 ORDER BY q.pos"
        }
        "roof" => {
            "SELECT t.name, q.material, q.volume, q.area FROM roof_qty q JOIN roof e ON e.id=q.roof \
             JOIN slab_type t ON t.id=e.stype WHERE q.roof=?1 ORDER BY q.pos"
        }
        "ceiling" => {
            "SELECT t.name, q.material, q.volume, q.area FROM ceiling_qty q JOIN ceiling e ON e.id=q.ceiling \
             JOIN slab_type t ON t.id=e.stype WHERE q.ceiling=?1 ORDER BY q.pos"
        }
        "col" => {
            "SELECT t.name, t.material, q.volume, q.surface FROM member_qty q \
             JOIN col e ON q.kind='column' AND e.id=q.ref JOIN member_type t ON t.id=e.mtype WHERE e.id=?1"
        }
        "beam" => {
            "SELECT t.name, t.material, q.volume, q.surface FROM member_qty q \
             JOIN beam e ON q.kind='beam' AND e.id=q.ref JOIN member_type t ON t.id=e.mtype WHERE e.id=?1"
        }
        "stair" => {
            "SELECT '', e.material, q.volume, 0.0 FROM stair_qty q JOIN stair e ON e.id=q.stair WHERE e.id=?1"
        }
        "comp" => {
            "SELECT t.name, '', q.volume, q.surface FROM comp_qty q JOIN comp e ON e.id=q.comp \
             JOIN comp_type t ON t.id=e.ctype WHERE e.id=?1"
        }
        // tags after `;` in a solid's material are not part of its name
        "solid" => {
            "SELECT e.name, substr(e.material, 1, instr(e.material || ';', ';') - 1), q.volume, q.area \
             FROM solid_qty q JOIN solid e ON e.id=q.solid WHERE q.solid=?1 AND q.error IS NULL"
        }
        _ => return None,
    })
}

fn part_of(table: &str, id: i64, r: &Row) -> rusqlite::Result<PartQty> {
    Ok(PartQty {
        table: table.to_string(),
        id,
        label: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
        material: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        volume: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
        area: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
    })
}

impl Model {
    /// The box [x0, y0, z0, x1, y1, z1], m, round all `keys` together; `None`: none of them has
    /// geometry the model can measure.
    pub fn assembly_box(&self, keys: &[ElKey]) -> Result<Option<[f64; 6]>, Error> {
        let mut out: Option<[f64; 6]> = None;
        for b in self.clash_element_bounds(keys)?.into_iter().flatten() {
            let (lo, hi) = (b.min, b.max);
            let v = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
            if !v.iter().all(|c| c.is_finite()) {
                continue;
            }
            out = Some(match out {
                None => v,
                Some(o) => [
                    o[0].min(v[0]),
                    o[1].min(v[1]),
                    o[2].min(v[2]),
                    o[3].max(v[3]),
                    o[4].max(v[4]),
                    o[5].max(v[5]),
                ],
            });
        }
        Ok(out)
    }

    /// The level a point at height `z` stands on: the highest one at or below it, else the lowest.
    pub fn level_at_height(&self, z: f64) -> Result<Option<i64>, Error> {
        let levels = self.level_list()?;
        let below = levels.iter().rev().find(|l| l.2 <= z + 1e-6);
        Ok(below.or(levels.first()).map(|l| l.0))
    }

    /// The parts of the elements `keys`, one row per layer or member; an element the quantity
    /// tables do not know gives one row with no material and no volume, so it is still listed.
    pub fn assembly_parts(&self, keys: &[ElKey]) -> Result<Vec<PartQty>, Error> {
        let mut out = vec![];
        for (table, id) in keys {
            let mut rows = vec![];
            if let Some(sql) = parts_sql(table) {
                match self.db.prepare(sql) {
                    Ok(mut st) => {
                        rows = st
                            .query_map(params![id], |r| part_of(table, *id, r))?
                            .collect::<Result<Vec<_>, _>>()?;
                    }
                    // a file made before the table existed has no rows of it
                    Err(e) if e.to_string().contains("no such table") => {}
                    Err(e) => return Err(e.into()),
                }
            }
            if rows.is_empty() {
                rows.push(PartQty {
                    table: table.clone(),
                    id: *id,
                    label: String::new(),
                    material: String::new(),
                    volume: 0.0,
                    area: 0.0,
                });
            }
            out.extend(rows);
        }
        Ok(out)
    }

    /// Every placed instance of the component family called `name` (any case), by id.
    pub fn family_instances(&self, name: &str) -> Result<Vec<ElKey>, Error> {
        let mut st = self.db.prepare(
            "SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
             WHERE f.name=?1 COLLATE NOCASE ORDER BY c.id",
        )?;
        let ids = st
            .query_map([name.trim()], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids.into_iter().map(|i| ("comp".to_string(), i)).collect())
    }
}
