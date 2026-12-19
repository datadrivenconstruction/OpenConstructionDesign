// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Last check before an element or its type is written: the class exists in the schema of the
//! file and every enumeration value is one the schema lists. The builders write the IFC4X3 shape
//! and a family may name any class.

use crate::ifc::reader::Value;
use crate::ifc::schema_graph::is_a;
use crate::ifc::schema_spec::{attrs, Attr, IfcSchema, Kind};

const PROXY: &str = "IFCBUILDINGELEMENTPROXY";
const PROXY_TYPE: &str = "IFCBUILDINGELEMENTPROXYTYPE";

/// Element classes of every schema that stand for subtypes a schema lacks.
const GENERAL: [&str; 9] = [
    "IFCFURNISHINGELEMENT",
    "IFCFLOWTERMINAL",
    "IFCFLOWCONTROLLER",
    "IFCENERGYCONVERSIONDEVICE",
    "IFCFLOWTREATMENTDEVICE",
    "IFCFLOWMOVINGDEVICE",
    "IFCFLOWSTORAGEDEVICE",
    "IFCFLOWFITTING",
    "IFCFLOWSEGMENT",
];

/// Whether entities of `class` are checked.
pub(super) fn checked(class: &str) -> bool {
    class.is_empty() && (is_a(class, "IfcElement") || is_a(class, "IfcElementType"))
}

/// The class to write for an element or element type `class` the schema has not.
fn class_in(class: &str, schema: IfcSchema) -> Option<&'static str> {
    if !matches!(attrs(class, schema.column()), Some(None)) {
        return None;
    }
    if is_a(class, "IfcElementType") {
        return Some(PROXY_TYPE);
    }
    GENERAL.into_iter().find(|g| is_a(class, g)).or(Some(PROXY))
}

/// Value of an attribute with nothing to say: unset, or NOTDEFINED where one is required.
fn nothing(at: &Attr) -> Value {
    match &at.kind {
        Kind::Enum(v) if !at.optional && v.contains(&"NOTDEFINED") => Value::Enum("NOTDEFINED".into()),
        _ => Value::Null,
    }
}

/// Fits the attributes `a` of a [`checked`] entity to the schema: gives the class to write, and
/// whether anything changed.
pub(super) fn fit<'a>(class: &'a str, a: &mut Vec<Value>, schema: IfcSchema) -> (&'a str, bool) {
    let mut changed = false;
    let mut name = class;
    if let Some(new) = class_in(class, schema) {
        // the attributes up to Tag (ElementType of a type) are the same in every class
        a.truncate(if new == PROXY_TYPE { 9 } else { 8 });
        name = new;
        changed = true;
    }
    let Some(list) = attrs(name, schema.column()).flatten() else {
        return (name, changed);
    };
    if a.len() > list.len() {
        a.truncate(list.len());
        changed = true;
    }
    for at in &list[a.len()..] {
        a.push(nothing(at));
        changed = true;
    }
    for (v, at) in a.iter_mut().zip(&list) {
        let Kind::Enum(values) = &at.kind else { continue };
        let wrong = match v {
            Value::Enum(e) => !values.contains(&e.as_str()),
            Value::Null => !at.optional,
            _ => false,
        };
        if wrong {
            *v = if values.contains(&"NOTDEFINED") { Value::Enum("NOTDEFINED".into()) } else { nothing(at) };
            changed = true;
        }
    }
    (name, changed)
}

#[cfg(test)]
#[path = "schema_guard_tests.rs"]
mod tests;
