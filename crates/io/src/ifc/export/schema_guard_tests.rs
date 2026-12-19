// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::ifc::schema_graph::products;
use crate::ifc::validate::validate_ifc;
use crate::ifc::{export_ifc_with, IfcOptions};
use ddc_model::{CompSpec, Model};
use std::collections::BTreeSet;

const SCHEMAS: [IfcSchema; 3] = [IfcSchema::Ifc2x3, IfcSchema::Ifc4, IfcSchema::Ifc4x3];

/// The PredefinedType values `class` has in `schema`.
fn values(class: &str, schema: IfcSchema) -> BTreeSet<&'static str> {
    let list = attrs(class, schema.column()).flatten().unwrap_or_default();
    list.into_iter()
        .skip(8)
        .filter_map(|a| if let Kind::Enum(v) = a.kind { Some(v) } else { None })
        .flatten()
        .collect()
}

/// A family may name any element class and any of its types: the file of each schema holds only
/// classes, attributes and values that schema has.
#[test]
fn every_element_class_is_written_with_what_the_schema_has() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let (mut specs, mut refused) = (vec![], vec![]);
    for p in products().filter(|p| is_a(p.name, "IfcElement")) {
        let class = p.name.to_ascii_uppercase();
        let Some(list) = attrs(&class, IfcSchema::Ifc4x3.column()).flatten() else { continue };
        // a bar or a tendon has sizes a family does not state; a void is no element of a family
        let sized = SCHEMAS.iter().any(|s| {
            let l = attrs(&class, s.column()).flatten().unwrap_or_default();
            l.iter().skip(8).any(|a| !a.optional && !matches!(a.kind, Kind::Enum(_)))
        });
        if sized || list.len() < 8 || is_a(p.name, "IfcFeatureElement") {
            continue;
        }
        let (x4, x43) = (values(&class, IfcSchema::Ifc4), values(&class, IfcSchema::Ifc4x3));
        // one value of both schemas and all that only one of them has
        let mut pre: BTreeSet<&str> = x4.symmetric_difference(&x43).copied().collect();
        pre.extend(x4.intersection(&x43).next());
        pre.insert("NOTDEFINED");
        for pre in pre {
            let n = specs.len();
            let def = format!(
                "family F{n}\ncategory generic\nhost floor\nifc {} {pre}\nparam W length type 1m\n\
                 extrude B rect(0, 0, W, 1m) z(0, 1m)\ntype \"T\" W=1m\n",
                p.name
            );
            match m.load_family(&def) {
                Ok(f) => specs.push(CompSpec::at(lv, m.comp_types(f).unwrap()[0].0, n as f64 * 2.0, 0.0)),
                Err(e) => refused.push(format!("{} {pre}: {e}", p.name)),
            }
        }
    }
    assert!(specs.len() > 60, "{} families, refused {refused:?}", specs.len());
    m.add_components(&specs).unwrap();
    for schema in SCHEMAS {
        let o = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
        let (text, _) = export_ifc_with(&m, &o).unwrap();
        let rep = validate_ifc(text.as_bytes());
        // the other rules ask for more than the schema, as the material of a wall
        let bad: Vec<_> =
            rep.errors.iter().filter(|e| matches!(e.rule, "entity-known" | "arity" | "attr-type")).collect();
        assert!(bad.is_empty(), "{schema:?}: {} findings\n{:#?}", bad.len(), &bad[..bad.len().min(30)]);
    }
}

#[test]
fn a_class_the_schema_lacks_becomes_its_general_one() {
    let row = |pre: &str| {
        let mut a = vec![Value::Null; 8];
        a.push(Value::Enum(pre.into()));
        a
    };
    let mut a = row("CHAIR");
    assert_eq!(fit("IFCFURNITURE", &mut a, IfcSchema::Ifc2x3), ("IFCFURNISHINGELEMENT", true));
    assert_eq!(a.len(), 8);
    let mut a = row("SINK");
    assert_eq!(fit("IFCSANITARYTERMINAL", &mut a, IfcSchema::Ifc2x3).0, "IFCFLOWTERMINAL");
    let mut a = row("CHAIR");
    assert_eq!(fit("IFCFURNITURE", &mut a, IfcSchema::Ifc4x3), ("IFCFURNITURE", false));
    let mut a = row("VEGETATION");
    assert_eq!(fit("IFCGEOGRAPHICELEMENT", &mut a, IfcSchema::Ifc4).0, "IFCGEOGRAPHICELEMENT");
    assert_eq!(a[8], Value::Enum("NOTDEFINED".into()));
}
