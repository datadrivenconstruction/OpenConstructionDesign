// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Optional price of a material: a rate per unit of area, volume, length, piece or mass, for the
//! offline estimate of the takeoff. Columns of `material`, added in place like the surface
//! values (see `material_surface`), so old files and undo snapshots need no schema step.
//! The ERP stays the source of prices; this rate is only used where no ERP is linked.

use rusqlite::{params, Connection, OptionalExtension};

use crate::materials::{insert_spec_ignore, row_id};
use crate::ops::Inv;
use crate::{material_defaults, Error, Model};

/// Units a rate can be given per.
pub const RATE_UNITS: [&str; 5] = ["m2", "m3", "m", "pcs", "kg"];

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialRate {
    /// Price of one unit, not negative.
    pub value: f64,
    /// One of [`RATE_UNITS`].
    pub unit: String,
}

impl MaterialRate {
    pub fn check(&self) -> Result<(), Error> {
        if !(self.value.is_finite() && self.value >= 0.0 && self.value <= 1e12) {
            return Err(Error::Invalid("rate must be a number from 0 to 1e12".into()));
        }
        if !RATE_UNITS.contains(&self.unit.as_str()) {
            return Err(Error::Invalid(format!("rate unit must be one of {}", RATE_UNITS.join(", "))));
        }
        Ok(())
    }
}

const COLUMNS: [(&str, &str); 2] = [("rate", "REAL"), ("rate_unit", "TEXT")];

/// Additive and idempotent; runs on every open from `materials::migrate` (DDL only).
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    for (col, ty) in COLUMNS {
        let n: i64 =
            db.query_row("SELECT count(*) FROM pragma_table_info('material') WHERE name=?1", [col], |r| r.get(0))?;
        if n == 0 {
            db.execute_batch(&format!("ALTER TABLE material ADD COLUMN {col} {ty}"))?;
        }
    }
    Ok(())
}

impl Model {
    /// Rate of a material; `None` for a text without a row or without a rate.
    pub fn material_rate(&self, name: &str) -> Result<Option<MaterialRate>, Error> {
        let row = self
            .db
            .query_row("SELECT rate, rate_unit FROM material WHERE name=?1", [name], |r| {
                Ok((r.get::<_, Option<f64>>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .optional()?;
        Ok(match row {
            Some((Some(value), Some(unit))) if value.is_finite() => Some(MaterialRate { value, unit }),
            _ => None,
        })
    }

    /// The bytes of a `.ddc` file with every material rate cleared, for a file that leaves for
    /// the ERP; bytes without a rate come back unchanged. The undo history is not rewritten.
    pub fn bytes_without_rates(bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
        let mut db = Model::raw_from_bytes(&bytes)?;
        let n: i64 = db.query_row(
            "SELECT count(*) FROM pragma_table_info('material') WHERE name IN ('rate', 'rate_unit')",
            [],
            |r| r.get(0),
        )?;
        if n < 2 {
            return Ok(bytes);
        }
        db.execute_batch("PRAGMA secure_delete=ON;")?;
        let cleared = db.execute(
            "UPDATE material SET rate=NULL, rate_unit=NULL WHERE rate IS NOT NULL OR rate_unit IS NOT NULL",
            [],
        )?;
        if cleared == 0 {
            return Ok(bytes);
        }
        Ok(db.serialize(rusqlite::MAIN_DB)?.to_vec())
    }

    /// Sets (or with `None` clears) the rate of a material; the row is made when the material so
    /// far exists only as text. One undo step.
    pub fn set_material_rate(&mut self, name: &str, rate: Option<&MaterialRate>) -> Result<(), Error> {
        if let Some(r) = rate {
            r.check()?;
        }
        let (name, rate) = (name.to_string(), rate.cloned());
        self.op("material_rate", move |db| {
            let (id, inv) = match row_id(db, &name)? {
                Some(id) => (id, Inv::default().restore(db, "material", "id", id)?),
                None => {
                    insert_spec_ignore(db, &material_defaults(&name))?;
                    let id = db.last_insert_rowid();
                    (id, Inv::default().delete("material", "id", id))
                }
            };
            db.execute(
                "UPDATE material SET rate=?2, rate_unit=?3 WHERE id=?1",
                params![id, rate.as_ref().map(|r| r.value), rate.as_ref().map(|r| r.unit.clone())],
            )?;
            Ok(((), id, inv))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_round_trips_undoes_and_is_checked() {
        let mut m = Model::open(":memory:").unwrap();
        assert_eq!(m.material_rate("brick").unwrap(), None);
        let r = MaterialRate { value: 185.5, unit: "m3".into() };
        m.set_material_rate("brick", Some(&r)).unwrap();
        assert_eq!(m.material_rate("brick").unwrap(), Some(r));
        m.undo().unwrap();
        assert_eq!(m.material_rate("brick").unwrap(), None);
        for bad in [
            MaterialRate { value: -1.0, unit: "m2".into() },
            MaterialRate { value: f64::NAN, unit: "m2".into() },
            MaterialRate { value: 1.0, unit: "ft".into() },
        ] {
            assert!(m.set_material_rate("brick", Some(&bad)).is_err(), "{bad:?}");
        }
        m.set_material_rate("brick", Some(&MaterialRate { value: 2.0, unit: "kg".into() })).unwrap();
        m.set_material_rate("brick", None).unwrap();
        assert_eq!(m.material_rate("brick").unwrap(), None);
    }

    #[test]
    fn bytes_without_rates_drop_the_rate_and_leave_the_model_alone() {
        let mut m = Model::open(":memory:").unwrap();
        let plain = m.to_bytes().unwrap();
        assert!(Model::bytes_without_rates(plain.clone()).unwrap() == plain, "nothing to clear, same bytes");
        let r = MaterialRate { value: 185.5, unit: "m3".into() };
        m.set_material_rate("brick", Some(&r)).unwrap();
        let out = Model::from_bytes(&Model::bytes_without_rates(m.to_bytes().unwrap()).unwrap()).unwrap();
        assert_eq!(out.material_rate("brick").unwrap(), None);
        assert!(out.material("brick").is_ok(), "the material itself stays");
        assert_eq!(m.material_rate("brick").unwrap(), Some(r), "the person's own model keeps it");
    }
}
