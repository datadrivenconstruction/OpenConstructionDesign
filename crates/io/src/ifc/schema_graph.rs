// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Questions to the IFC4X3 ADD2 schema: does a class exist, how is it spelled, what is its
//! supertype chain, where is an attribute. The data is the generated `schema_entities.rs`; the
//! importer and the exporter ask here instead of keeping class lists of their own.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::schema_entities::{Ent, ENTITIES};
use super::schema_table::CLASSES;

fn index() -> &'static HashMap<String, &'static Ent> {
    static INDEX: OnceLock<HashMap<String, &'static Ent>> = OnceLock::new();
    INDEX.get_or_init(|| ENTITIES.iter().map(|e| (e.name.to_ascii_uppercase(), e)).collect())
}

/// The entity of a class name in any case.
pub(super) fn entity(class: &str) -> Option<&'static Ent> {
    index().get(&class.to_ascii_uppercase()).copied()
}

/// The schema's spelling of a class (`IFCWALL` -> `IfcWall`).
pub(super) fn spelling(class: &str) -> Option<&'static str> {
    entity(class).map(|e| e.name)
}

/// Direct supertypes of a class.
pub(super) fn supers(class: &str) -> Vec<&'static str> {
    entity(class)
        .map(|e| e.supers.split(',').filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

/// Whether `class` is `ancestor` or one of its subtypes (names in any case).
pub(super) fn is_a(class: &str, ancestor: &str) -> bool {
    let mut stack = vec![class.to_ascii_uppercase()];
    let mut seen = vec![];
    while let Some(c) = stack.pop() {
        if c.eq_ignore_ascii_case(ancestor) {
            return true;
        }
        if seen.contains(&c) {
            continue;
        }
        if let Some(e) = entity(&c) {
            stack.extend(e.supers.split(',').filter(|s| !s.is_empty()).map(str::to_ascii_uppercase));
        }
        seen.push(c);
    }
    false
}

/// Position of an attribute (schema spelling) in the argument list of a class.
pub(super) fn attr_index(class: &str, attr: &str) -> Option<usize> {
    entity(class)?.attrs.split(';').position(|a| a == attr)
}

/// Concrete (instantiable) classes of the schema that are products.
pub(super) fn products() -> impl Iterator<Item = &'static Ent> {
    ENTITIES.iter().filter(|e| !e.r#abstract && is_a(e.name, "IfcProduct"))
}

/// Written classes (upper case) whose IFC4X3 form has one more attribute than IFC4, at the end.
pub(super) fn added_last_attr() -> &'static [&'static str] {
    static V: OnceLock<Vec<&'static str>> = OnceLock::new();
    V.get_or_init(|| {
        let n = |s: &str| s.split(';').count();
        CLASSES
            .iter()
            .filter(|(_, c)| matches!((c[1], c[2]), (Some(a), Some(b)) if n(b) == n(a) + 1))
            .map(|(name, _)| *name)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::discipline::Role;

    /// The classes the services view knows are the schema's own: every distribution element and
    /// nothing else is a service, every furnishing element a small part.
    #[test]
    fn services_are_the_distribution_elements_of_the_schema() {
        let mut seen = 0;
        for e in products() {
            let role = Role::of_class(e.name);
            let service = is_a(e.name, "IfcDistributionElement");
            seen += usize::from(service);
            assert_eq!(role == Role::Service, service, "{}", e.name);
            if is_a(e.name, "IfcFurnishingElement") {
                assert_eq!(role, Role::Small, "{}", e.name);
            }
        }
        assert!(seen > 50, "{seen}");
    }
}
