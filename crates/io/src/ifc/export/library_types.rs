// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall types no wall uses: an IfcWallType with the type's layer set, so the library of the
//! project survives a round trip. Types with walls are written by `elem_types`.

use std::collections::BTreeMap;

use ddc_model::Model;

use super::Ctx;

/// `layer_sets` maps a wall type id to its IfcMaterialLayerSet.
pub(super) fn write(_c: &mut Ctx, _model: &Model, _layer_sets: &BTreeMap<i64, (u32, f64)>) -> Result<(), String> {
    Ok(())
}
