// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A bSDD class on an element goes out as an IfcClassificationReference whose Location is the
//! class URI, and a file with such a reference gives the same class back.

use std::collections::BTreeMap;

use ddc_io::ifc::{export_ifc_with, import_ifc, validate_ifc, IfcOptions, IfcSchema};
use ddc_model::bsdd::{self, Op, Out};
use ddc_model::{LayerSpec, Model, WallSpec};

const WALL: &str = "https://identifier.buildingsmart.org/uri/buildingsmart/ifc/4.3/class/IfcWall";
const UNI: &str = "https://identifier.buildingsmart.org/uri/nbs/uniclass2015/1/class/Ss_25";

fn two_walls() -> (Model, [i64; 2]) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let mut wall = |x: f64| {
        m.add_wall(&WallSpec { a: (x, 0.0), b: (x + 4.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
            .unwrap()
    };
    let ids = [wall(0.0), wall(10.0)];
    (m, ids)
}

fn assign(m: &mut Model, ids: &[i64], uri: &str, props: &[(&str, &str)]) {
    let props = props.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
    let op = Op::Assign { targets: ids.iter().map(|i| ("wall".to_string(), *i)).collect(), uri: uri.into(), props };
    assert!(matches!(bsdd::run_with(m, op, None).unwrap(), Out::Assigned { .. }));
}

fn export(m: &Model, schema: IfcSchema) -> String {
    let opts = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    let (text, _) = export_ifc_with(m, &opts).unwrap();
    let rep = validate_ifc(text.as_bytes());
    assert!(rep.is_clean(), "{schema:?}: {:?}", rep.errors);
    text
}

fn lines<'a>(t: &'a str, ent: &str) -> Vec<&'a str> {
    let pat = format!("={ent}(");
    t.lines().filter(|l| l.contains(&pat)).collect()
}

#[test]
fn the_class_uri_is_the_location_of_the_classification_reference() {
    let (mut m, ids) = two_walls();
    assign(&mut m, &ids, WALL, &[("Pset_WallCommon.FireRating", "REI 60")]);
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3, IfcSchema::Ifc4x3] {
        let t = export(&m, schema);
        let refs = lines(&t, "IFCCLASSIFICATIONREFERENCE");
        assert_eq!(refs.len(), 1, "{schema:?}: one reference for the class both walls share: {refs:?}");
        assert!(refs[0].contains(&format!("('{WALL}','IfcWall','Wall',#")), "{schema:?}: {}", refs[0]);
        let cls = lines(&t, "IFCCLASSIFICATION");
        assert_eq!(cls.len(), 1, "{schema:?}");
        assert!(cls[0].contains("'buildingSMART International'") && cls[0].contains("'IFC'"), "{}", cls[0]);
        assert_eq!(lines(&t, "IFCRELASSOCIATESCLASSIFICATION").len(), 2, "{schema:?}: one relation per wall");
        assert!(t.contains("'REI 60'"), "{schema:?}: the property values still go out");
        assert!(!t.contains("'bSDD"), "{schema:?}: the class is no property set");
    }
}

#[test]
fn an_element_without_a_class_writes_no_classification() {
    let (m, _) = two_walls();
    let t = export(&m, IfcSchema::Ifc4);
    assert!(lines(&t, "IFCCLASSIFICATIONREFERENCE").is_empty() && lines(&t, "IFCCLASSIFICATION").is_empty());
}

#[test]
fn the_uri_survives_export_and_import() {
    let (mut m, ids) = two_walls();
    assign(&mut m, &ids[..1], WALL, &[]);
    assign(&mut m, &ids[..1], UNI, &[]);
    let t = export(&m, IfcSchema::Ifc4);
    assert_eq!(lines(&t, "IFCCLASSIFICATION").len(), 2, "one classification per dictionary");
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    let rows: Vec<(String, i64)> = {
        let mut st = back.sql().prepare("SELECT DISTINCT kind, ref FROM prop WHERE key LIKE 'bSDD.%' ORDER BY kind, ref").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(rows.len(), 1, "only the classified wall carries a class: {rows:?}");
    let got = bsdd::assigned(&back, &rows[0].0, rows[0].1);
    let want = |dict: &str, uri: &str, code: &str, name: &str| bsdd::Assigned { dictionary: dict.into(), uri: uri.into(), code: code.into(), name: name.into() };
    assert_eq!(got, [want("IFC", WALL, "IfcWall", "Wall"), want("Uniclass", UNI, "Ss_25", "Wall and barrier systems")]);
    // and the second export gives the same class again
    let t2 = export(&back, IfcSchema::Ifc4);
    assert!(lines(&t2, "IFCCLASSIFICATIONREFERENCE").iter().any(|l| l.contains(WALL)), "{t2}");
}
