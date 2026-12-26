// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Site context layers: neighbouring buildings, parcels and roads read from a site file, kept
//! in project coordinates. The model stores each layer as one text (`data`, written and read by
//! `ddc_io::site`); nothing here looks inside it. Every change is one journal operation.

use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Model};

pub(crate) const DDL: &str = "
CREATE TABLE IF NOT EXISTS site_ctx(id INTEGER PRIMARY KEY, name TEXT NOT NULL,
  source TEXT NOT NULL DEFAULT '', src_crs TEXT NOT NULL DEFAULT '',
  visible INTEGER NOT NULL DEFAULT 1, n_items INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL);
";

/// Largest layer text, bytes (a district of thousands of buildings is a few MB).
pub const MAX_LAYER_BYTES: usize = 256 * 1024 * 1024;

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    Ok(())
}

/// A layer to store.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiteLayerNew {
    pub name: String,
    /// File name the layer was read from.
    pub source: String,
    /// Coordinate system of the file (`AUTHORITY:CODE`), empty when it had none.
    pub src_crs: String,
    pub n_items: i64,
    pub data: String,
}

/// A stored layer without its data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiteLayerInfo {
    pub id: i64,
    pub name: String,
    pub source: String,
    pub src_crs: String,
    pub visible: bool,
    pub n_items: i64,
    /// Bytes of the stored text.
    pub bytes: i64,
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

impl Model {
    /// Adds a layer; its id.
    pub fn add_site_layer(&mut self, l: &SiteLayerNew) -> Result<i64, Error> {
        if l.name.trim().is_empty() {
            return invalid("a site layer needs a name");
        }
        if l.data.len() > MAX_LAYER_BYTES {
            return invalid("the site layer is too large");
        }
        self.op("site_ctx_add", |db| {
            db.execute(
                "INSERT INTO site_ctx(name, source, src_crs, visible, n_items, data)
                 VALUES (?1,?2,?3,1,?4,?5)",
                params![l.name.trim(), l.source, l.src_crs, l.n_items, l.data],
            )?;
            let id = db.last_insert_rowid();
            Ok((id, id, Inv::default().delete("site_ctx", "id", id)))
        })
    }

    /// Removes a layer.
    pub fn delete_site_layer(&mut self, id: i64) -> Result<(), Error> {
        self.op("site_ctx_delete", |db| {
            let inv = Inv::default().restore(db, "site_ctx", "id", id)?;
            if db.execute("DELETE FROM site_ctx WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such site layer {id}"));
            }
            Ok(((), id, inv))
        })
    }

    /// Shows or hides a layer in plans and 3D.
    pub fn set_site_layer_visible(&mut self, id: i64, visible: bool) -> Result<(), Error> {
        self.op("site_ctx_visible", |db| {
            let inv = Inv::default().restore(db, "site_ctx", "id", id)?;
            let n = db.execute(
                "UPDATE site_ctx SET visible=?2 WHERE id=?1",
                params![id, visible as i64],
            )?;
            if n == 0 {
                return invalid(format!("no such site layer {id}"));
            }
            Ok(((), id, inv))
        })
    }

    /// The layers, oldest first.
    pub fn site_layers(&self) -> Result<Vec<SiteLayerInfo>, Error> {
        self.read_cached("site_layers", 0, 0, || {
            let mut st = self.db.prepare_cached(
                "SELECT id, name, source, src_crs, visible, n_items, length(data)
                 FROM site_ctx ORDER BY id",
            )?;
            let rows = st.query_map([], |r| {
                Ok(SiteLayerInfo {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    source: r.get(2)?,
                    src_crs: r.get(3)?,
                    visible: r.get::<_, i64>(4)? != 0,
                    n_items: r.get(5)?,
                    bytes: r.get(6)?,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// The stored text of a layer.
    pub fn site_layer_data(&self, id: i64) -> Result<String, Error> {
        let d: Option<String> = self
            .db
            .query_row("SELECT data FROM site_ctx WHERE id=?1", [id], |r| r.get(0))
            .optional()?;
        match d {
            Some(d) => Ok(d),
            None => invalid(format!("no such site layer {id}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(name: &str) -> SiteLayerNew {
        SiteLayerNew {
            name: name.into(),
            source: "a.geojson".into(),
            src_crs: "EPSG:4326".into(),
            n_items: 2,
            data: "{\"items\":[]}".into(),
        }
    }

    #[test]
    fn a_layer_is_stored_hidden_removed_and_undone() {
        let mut m = Model::open(":memory:").unwrap();
        let id = m.add_site_layer(&layer("Neighbours")).unwrap();
        let l = m.site_layers().unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].id, l[0].n_items, l[0].visible), (id, 2, true));
        assert_eq!(m.site_layer_data(id).unwrap(), "{\"items\":[]}");
        m.set_site_layer_visible(id, false).unwrap();
        assert!(!m.site_layers().unwrap()[0].visible);
        m.undo().unwrap();
        assert!(m.site_layers().unwrap()[0].visible);
        m.delete_site_layer(id).unwrap();
        assert!(m.site_layers().unwrap().is_empty());
        m.undo().unwrap();
        assert_eq!(m.site_layers().unwrap().len(), 1);
        m.undo().unwrap();
        assert!(m.site_layers().unwrap().is_empty());
    }

    #[test]
    fn bad_layers_are_refused() {
        let mut m = Model::open(":memory:").unwrap();
        assert!(m.add_site_layer(&layer("  ")).is_err());
        assert!(m.delete_site_layer(77).is_err());
        assert!(m.set_site_layer_visible(77, true).is_err());
        assert!(m.site_layer_data(77).is_err());
    }
}
