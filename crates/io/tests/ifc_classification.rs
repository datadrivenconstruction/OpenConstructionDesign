// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Classification codes of elements and types reach IFC as IfcClassificationReference.

use ddc_io::ifc::export_ifc;
use ddc_model::{LayerSpec, Model, WallSpec};

fn entity_of<'a>(t: &'a str, id: &str) -> &'a str {
    let l = t.lines().find(|l| l.starts_with(&format!("#{id}="))).unwrap();
    l.split('=').nth(1).unwrap().split('(').next().unwrap()
}

/// (code, classes of the related objects) of every IfcRelAssociatesClassification.
fn associations(t: &str) -> Vec<(String, Vec<String>)> {
    let refs: Vec<(String, String)> = t
        .lines()
        .filter_map(|l| {
            let (id, rest) = l.strip_prefix('#')?.split_once("=IFCCLASSIFICATIONREFERENCE(")?;
            Some((id.to_string(), rest.split('\'').nth(1)?.to_string()))
        })
        .collect();
    let mut out = vec![];
    for l in t.lines().filter(|l| l.contains("=IFCRELASSOCIATESCLASSIFICATION(")) {
        let objs = l.split_once("((").or_else(|| l.split_once(",(")).unwrap().1.split(')').next().unwrap();
        let classes: Vec<String> = objs.split(',').map(|o| entity_of(t, o.trim().trim_start_matches('#')).to_string()).collect();
        let refe = l.rsplit('#').next().unwrap().trim_end_matches(");");
        let code = refs.iter().find(|r| r.0 == refe).map(|r| r.1.clone()).unwrap_or_default();
        out.push((code, classes));
    }
    out.sort();
    out
}

#[test]
fn type_and_element_codes_are_exported_as_references() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("ext", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let w = |m: &mut Model, x: f64| {
        let s = WallSpec { a: (x, 0.0), b: (x + 4.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&s).unwrap()
    };
    let (a, b) = (w(&mut m, 0.0), w(&mut m, 10.0));
    let on_type = m.class_rows(&[("wall".into(), a)], true).unwrap();
    m.classify("DIN 276", Some("331"), &on_type).unwrap();
    let both = m.class_rows(&[("wall".into(), a), ("wall".into(), b)], false).unwrap();
    m.classify("Uniclass", Some("Xx_25_10"), &both).unwrap();
    let ifc = export_ifc(&m).unwrap();
    assert_eq!(ifc.matches("=IFCCLASSIFICATION(").count(), 2, "one per system");
    let got = associations(&ifc);
    assert_eq!(
        got,
        [
            ("331".to_string(), vec!["IFCWALLTYPE".to_string()]),
            ("Xx_25_10".to_string(), vec!["IFCWALL".to_string(), "IFCWALL".to_string()]),
        ]
    );
}

#[test]
fn a_model_without_codes_writes_no_classification() {
    let m = Model::open(":memory:").unwrap();
    let ifc = export_ifc(&m).unwrap();
    assert!(!ifc.contains("IFCCLASSIFICATIONREFERENCE"));
}
