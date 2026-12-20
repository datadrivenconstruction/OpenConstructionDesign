// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the IDS reader asks of the schema tables: attribute names of a class, supertypes, and
//! whether IFC2X3 has the class at all.

use super::schema_graph::{entity, is_a};
use super::schema_table::CLASSES;

/// Attribute names of the whole supertype chain, ancestors first (IFC4X3 spelling and order,
/// which IFC4 and IFC2X3 files follow for the classes they share).
pub fn schema_attr_names(class: &str) -> Vec<&'static str> {
    entity(class).map(|e| e.attrs.split(';').filter(|a| !a.is_empty()).collect()).unwrap_or_default()
}

/// Whether `class` is `ancestor` or a subtype of it (upper case names).
pub fn schema_is_a(class: &str, ancestor: &str) -> bool {
    is_a(class, ancestor)
}

/// `Some(false)` when the schema table knows the class but IFC2X3 has none like it
/// (`IFCAIRTERMINAL`: IFC2X3 files write `IFCFLOWTERMINAL` with an `IFCAIRTERMINALTYPE`).
pub fn schema_in_ifc2x3(class: &str) -> Option<bool> {
    let up = class.to_ascii_uppercase();
    CLASSES.iter().find(|(n, _)| *n == up).map(|(_, c)| c[0].is_some())
}
