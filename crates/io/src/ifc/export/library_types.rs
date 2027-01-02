// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall types no wall uses: an IfcWallType with the type's layer set, so the library of the
//! project survives a round trip. Types with walls are written by `elem_types`.

use std::collections::BTreeMap;

use ddc_model::Model;

use super::super::step::{list, r};
use super::{s, Ctx, NONE};

/// `layer_sets` maps a wall type id to its IfcMaterialLayerSet.
pub(super) fn write(c: &mut Ctx, model: &Model, layer_sets: &BTreeMap<i64, (u32, f64)>) -> Result<(), String> {
    let mut q = model
        .sql()
        .prepare("SELECT id, name FROM wall_type WHERE id NOT IN (SELECT wtype FROM wall) ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows = q
        .query_map([], |x| Ok((x.get::<_, i64>(0)?, x.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    for (ty, name) in rows {
        let Some(&(set, _)) = layer_sets.get(&ty) else { continue };
        // ApplicableOccurrence, HasPropertySets, RepresentationMaps, Tag, ElementType, PredefinedType
        let rest = [s(NONE), s(NONE), s(NONE), s(NONE), s(NONE), ".STANDARD.".into()];
        let obj = match super::elem_types::kept_type(model, "wall_type", ty).filter(|g| c.g.claim(g)) {
            Some(g) => c.rooted_as("IFCWALLTYPE", &g, &name, &rest),
            None => c.rooted("IFCWALLTYPE", "wall-type", ty, &name, &rest),
        };
        c.rel("IFCRELASSOCIATESMATERIAL", "wall-type-mat", ty, &[list(&[obj]), r(set)]);
    }
    Ok(())
}
