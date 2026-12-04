// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The type library of the project's country: what the hand UI and the AI offer first when a
//! type is picked. The data lives in the norm packs (`types.json`, see `checks::norm_types`);
//! a country without a library of its own offers nothing, and the caller falls back to the
//! types already in the project.

use rusqlite::OptionalExtension;

use crate::checks::norm_types::{layered, LibType};
use crate::{Error, LayerSpec, Model};

/// The library of country `id` (empty: none chosen or no library yet), in pack order.
pub fn country_library(country: &str) -> Vec<LibType> {
    if country.is_empty() {
        return vec![];
    }
    let pack = crate::country_profile::pack_of(country);
    crate::hvac_profile::pack(&pack).map(|p| p.types.clone()).unwrap_or_default()
}

impl Model {
    /// Types of `kind` ("" for all kinds) the project's country offers; none until a country is
    /// chosen. A new project in country X gets X's types here, nothing of another country.
    pub fn country_types(&self, kind: &str) -> Result<Vec<LibType>, Error> {
        let mut v = country_library(&self.project_country()?);
        v.retain(|t| kind.is_empty() || t.kind == kind);
        Ok(v)
    }

    /// Makes library type `id` a type of the project: a wall type, or a slab type for slabs and
    /// roofs. The type keeps the library name; a project type of that name is reused as it is.
    /// Sized kinds (doors, windows, stairs, pipes, ducts) are read through `country_types`.
    pub fn adopt_country_type(&mut self, id: &str) -> Result<i64, Error> {
        let Some(t) = self.country_types("")?.into_iter().find(|t| t.id == id) else {
            return Err(Error::Invalid(format!("the project's country has no library type {id:?}")));
        };
        if !layered(&t.kind) {
            return Err(Error::Invalid(format!("{} is a {} size, not a layered type", t.name, t.kind)));
        }
        let table = if t.kind == "wall" { "wall_type" } else { "slab_type" };
        let have: Option<i64> = self
            .db
            .query_row(&format!("SELECT id FROM {table} WHERE name=?1"), [&t.name], |r| r.get(0))
            .optional()?;
        if let Some(id) = have {
            return Ok(id);
        }
        let layers: Vec<LayerSpec> =
            t.layers.iter().map(|(m, th)| LayerSpec { material: m.clone(), thickness: *th }).collect();
        if t.kind == "wall" {
            self.add_wall_type(&t.name, &layers)
        } else {
            self.add_slab_type(&t.name, &layers)
        }
    }
}
