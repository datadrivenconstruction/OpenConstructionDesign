// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the IDS reader asks of the schema tables: attribute names of a class, supertypes, and
//! whether IFC2X3 has the class at all.

use super::schema_graph::{entity, is_a};
use super::schema_names_2x3::NAMES_2X3;
use super::schema_table::CLASSES;

/// Attribute names of the whole supertype chain, ancestors first (IFC4X3 spelling and order).
pub fn schema_attr_names(class: &str) -> Vec<&'static str> {
    entity(class).map(|e| e.attrs.split(';').filter(|a| !a.is_empty()).collect()).unwrap_or_default()
}

/// Attribute names as the schema of the file spells them: IFC2X3 files read the IFC2X3 table, a
/// class that schema lacks and every other schema the IFC4X3 one.
pub fn schema_attr_names_for(class: &str, ifc2x3: bool) -> Vec<&'static str> {
    if ifc2x3 {
        let up = class.to_ascii_uppercase();
        if let Ok(i) = NAMES_2X3.binary_search_by(|(n, _)| (*n).cmp(up.as_str())) {
            return NAMES_2X3[i].1.split(';').filter(|a| !a.is_empty()).collect();
        }
    }
    schema_attr_names(class)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ifc2x3_names_come_from_the_ifc2x3_schema() {
        let n = schema_attr_names_for("IfcWallType", true);
        assert_eq!(n.get(4), Some(&"ApplicableOccurrence"));
        assert!(n.contains(&"HasPropertySets"));
        assert_eq!(schema_attr_names_for("IFCWALL", true).len(), 8);
        // a class IFC2X3 lacks falls back to the newer table
        assert!(!schema_attr_names_for("IFCAIRTERMINAL", true).is_empty());
        assert_eq!(schema_attr_names_for("IFCWALL", false).len(), 9);
    }
}
