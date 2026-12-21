// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own IDS cases (the official buildingSMART cases are CC BY-ND and IFC based, so not copied).

use ddc_model::{LayerSpec, Model, PVal, ParamSet, ParamSpec, ParamType, WallSpec, CLASSIFICATION_PREFIX};
use rusqlite::types::Value;

use super::*;

fn ids(specs: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ids:ids xmlns:ids="http://standards.buildingsmart.org/IDS" xmlns:xs="http://www.w3.org/2001/XMLSchema">
  <ids:info><ids:title>Test IDS</ids:title></ids:info>
  <ids:specifications>{specs}</ids:specifications>
</ids:ids>"#
    )
}

fn sv(v: &str) -> String {
    format!("<ids:simpleValue>{v}</ids:simpleValue>")
}

fn spec(name: &str, min: u32, app: &str, req: &str) -> String {
    format!(
        r#"<ids:specification name="{name}" ifcVersion="IFC4">
  <ids:applicability minOccurs="{min}" maxOccurs="unbounded">{app}</ids:applicability>
  <ids:requirements>{req}</ids:requirements>
</ids:specification>"#
    )
}

fn walls() -> String {
    format!("<ids:entity><ids:name>{}</ids:name></ids:entity>", sv("IFCWALL"))
}

/// Two walls of type `ext` (brick and insulation) on `L1`, 6 m and 2 m long: the first is EI30
/// with Uniclass `EF_25_10`, the second EI60 with no code.
fn model() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let layers = [
        LayerSpec { material: "brick".into(), thickness: 0.2 },
        LayerSpec { material: "mineral wool".into(), thickness: 0.1 },
    ];
    let t = m.add_wall_type("ext", &layers).unwrap();
    let wall = |m: &mut Model, len: f64| {
        let s = WallSpec { a: (0.0, 0.0), b: (len, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&s).unwrap()
    };
    let (a, b) = (wall(&mut m, 6.0), wall(&mut m, 2.0));
    let fr = "Pset_WallCommon.FireRating";
    m.set_prop("wall", a, fr, Some((Value::Text("EI30".into()), ""))).unwrap();
    m.set_prop("wall", b, fr, Some((Value::Text("EI60".into()), ""))).unwrap();
    let pid = m
        .add_param(&ParamSpec {
            name: format!("{CLASSIFICATION_PREFIX}Uniclass"),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["wall".into()],
        })
        .unwrap();
    let v = ParamSet { param: pid, kind: "wall".into(), id: a, value: Some(PVal::Text("EF_25_10".into())) };
    m.set_param_values(&[v]).unwrap();
    (m, a, b)
}

fn run(m: &mut Model, specs: &str) -> Report {
    check(m, &parse(&ids(specs)).unwrap()).unwrap()
}

fn failing(r: &SpecResult) -> Vec<i64> {
    r.fails.iter().map(|f| f.key.1).collect()
}

#[test]
fn reads_facets_restrictions_and_cardinality() {
    let req = format!(
        r#"<ids:property cardinality="required"><ids:propertySet>{}</ids:propertySet><ids:baseName>{}</ids:baseName>
             <ids:value><xs:restriction base="xs:string"><xs:enumeration value="EI30"/><xs:enumeration value="EI90"/></xs:restriction></ids:value></ids:property>
           <ids:attribute cardinality="optional"><ids:name>{}</ids:name><ids:value><xs:restriction><xs:pattern value="[A-Z].*"/><xs:minLength value="2"/></xs:restriction></ids:value></ids:attribute>
           <ids:material cardinality="prohibited"><ids:value>{}</ids:value></ids:material>
           <ids:partOf relation="IFCRELCONTAINEDINSPATIALSTRUCTURE"><ids:entity><ids:name>{}</ids:name></ids:entity></ids:partOf>
           <ids:classification><ids:system>{}</ids:system></ids:classification>"#,
        sv("Pset_WallCommon"),
        sv("FireRating"),
        sv("Name"),
        sv("asbestos"),
        sv("IFCBUILDINGSTOREY"),
        sv("Uniclass 2015"),
    );
    let d = parse(&ids(&spec("Walls", 1, &walls(), &req))).unwrap();
    assert_eq!(d.title, "Test IDS");
    let s = &d.specs[0];
    assert_eq!((s.name.as_str(), s.card), ("Walls", Card::Required));
    let cards: Vec<Card> = s.requirements.iter().map(|r| r.1).collect();
    assert_eq!(cards[..3], [Card::Required, Card::Optional, Card::Prohibited]);
    assert_eq!(s.requirements[0].0.text(), "Pset_WallCommon.FireRating = EI30 | EI90");
    assert_eq!(s.requirements[1].0.text(), "Name = /[A-Z].*/, length >= 2");
    assert!(matches!(&s.requirements[3].0, Facet::PartOf { relation: Some(r), .. } if r == super::facts::CONTAINED));
}

#[test]
fn refusals_name_the_line() {
    let bad = ids(&spec("X", 0, &walls(), "<ids:property><ids:baseName><ids:simpleValue>A</ids:simpleValue></ids:baseName></ids:property>"));
    let e = parse(&bad).unwrap_err();
    assert!(e.contains("line ") && e.contains("propertySet"), "{e}");
    assert!(parse("<ifc/>").unwrap_err().contains("not an IDS"));
    assert!(parse(&ids("")).unwrap_err().contains("no specification"));
    let re = r#"<ids:attribute><ids:name><ids:simpleValue>Name</ids:simpleValue></ids:name><ids:value><xs:restriction><xs:pattern value="(["/></xs:restriction></ids:value></ids:attribute>"#;
    assert!(parse(&ids(&spec("X", 0, &walls(), re))).unwrap_err().contains("pattern"));
}

#[test]
fn values_follow_restrictions() {
    let r = Restr { min_inc: Some(2.0), max_exc: Some(6.0), ..Default::default() };
    let v = Val::Restr(r);
    assert!(v.holds("2", false) && v.holds("5.999", false));
    assert!(!v.holds("6", false) && !v.holds("1.5", false) && !v.holds("abc", false));
    let l = Val::Restr(Restr { length: Some(4), ..Default::default() });
    assert!(l.holds("EI30", false) && !l.holds("EI120", false));
    // numbers compare as numbers, booleans by truth, IFC names without case
    assert!(Val::Simple("2.50".into()).holds("2.5", false));
    assert!(Val::Simple("TRUE".into()).holds("true", false));
    assert!(Val::Simple("IFCWALL".into()).holds("IfcWall", true));
    assert!(!Val::Simple("EI30".into()).holds("ei30", false));
}

#[test]
fn property_enumeration_fails_the_wrong_wall_only() {
    let (mut m, a, b) = model();
    let req = format!(
        r#"<ids:property><ids:propertySet>{}</ids:propertySet><ids:baseName>{}</ids:baseName>
           <ids:value><xs:restriction><xs:enumeration value="EI30"/><xs:enumeration value="EI90"/></xs:restriction></ids:value></ids:property>"#,
        sv("Pset_WallCommon"),
        sv("FireRating")
    );
    let rep = run(&mut m, &spec("Fire", 1, &walls(), &req));
    let s = &rep.specs[0];
    assert_eq!(s.applicable.len(), 2);
    assert_eq!(failing(s), [b]);
    assert_eq!(s.fails[0].reasons[0].code, "wrong");
    assert_eq!(s.fails[0].reasons[0].found, ["EI60"]);
    assert!(!s.ok() && s.passed() == 1);
    assert!(!rep.failing().contains(&("wall".into(), a)));
}

#[test]
fn classification_material_partof_and_bounds() {
    let (mut m, a, b) = model();
    let cls = format!(
        r#"<ids:classification><ids:system>{}</ids:system><ids:value><xs:restriction><xs:pattern value="EF_25_.*"/></xs:restriction></ids:value></ids:classification>"#,
        sv("Uniclass 2015")
    );
    let mat = format!("<ids:material><ids:value>{}</ids:value></ids:material>", sv("mineral wool"));
    let part = format!(
        r#"<ids:partOf relation="IFCRELCONTAINEDINSPATIALSTRUCTURE"><ids:entity><ids:name>{}</ids:name></ids:entity></ids:partOf>"#,
        sv("IFCBUILDINGSTOREY")
    );
    let qto = format!(
        r#"<ids:property><ids:propertySet>{}</ids:propertySet><ids:baseName>{}</ids:baseName><ids:value><xs:restriction><xs:minInclusive value="5"/></xs:restriction></ids:value></ids:property>"#,
        sv("Qto_WallBaseQuantities"),
        sv("Length")
    );
    let all = [
        spec("Codes", 1, &walls(), &cls),
        spec("Layers", 1, &walls(), &mat),
        spec("Storey", 1, &walls(), &part),
        spec("Long", 1, &walls(), &qto),
    ]
    .concat();
    let rep = run(&mut m, &all);
    assert_eq!(failing(&rep.specs[0]), [b], "uncoded wall misses its code");
    assert_eq!(rep.specs[0].fails[0].reasons[0].code, "missing");
    assert!(failing(&rep.specs[1]).is_empty(), "every layer counts as a material");
    assert!(failing(&rep.specs[2]).is_empty());
    assert_eq!(failing(&rep.specs[3]), [b], "2 m wall is below 5 m");
    assert_eq!(rep.passed_specs(), 2);
    assert!(rep.specs[1].applicable.contains(&("wall".into(), a)));
}

#[test]
fn applicability_filters_and_spec_cardinality() {
    let (mut m, a, _) = model();
    // applies only to the EI30 wall; prohibited spec flags it; required spec on doors finds none
    let app = format!(
        "{}<ids:property><ids:propertySet>{}</ids:propertySet><ids:baseName>{}</ids:baseName><ids:value>{}</ids:value></ids:property>",
        walls(),
        sv("Pset_WallCommon"),
        sv("FireRating"),
        sv("EI30")
    );
    let doors = format!("<ids:entity><ids:name>{}</ids:name></ids:entity>", sv("IFCDOOR"));
    let prohibited = format!(
        r#"<ids:specification name="NoEI30"><ids:applicability minOccurs="0" maxOccurs="0">{app}</ids:applicability></ids:specification>"#
    );
    let all = [spec("Doors", 1, &doors, ""), prohibited, spec("Opt", 0, &doors, "")].concat();
    let rep = run(&mut m, &all);
    assert!(rep.specs[0].applicable.is_empty() && !rep.specs[0].ok(), "a required spec needs elements");
    assert_eq!(rep.specs[1].card, Card::Prohibited);
    assert_eq!(failing(&rep.specs[1]), [a]);
    assert!(!rep.specs[1].ok());
    assert!(rep.specs[2].ok(), "an optional spec without elements passes");
}

#[test]
fn checking_leaves_the_model_unchanged() {
    let (mut m, _, _) = model();
    let before = m.element_keys().unwrap().len();
    let rep = run(&mut m, &spec("W", 1, &walls(), ""));
    assert_eq!(rep.specs[0].applicable.len(), 2);
    assert_eq!(m.element_keys().unwrap().len(), before, "no key is minted by a check");
}

#[test]
fn the_ids_is_kept_with_the_project() {
    let (m, _, _) = model();
    assert_eq!(stored(&m).unwrap(), None);
    let x = ids(&spec("W", 1, &walls(), ""));
    assert!(store(&m, "client.ids", "<x/>").is_err(), "a broken file is not kept");
    store(&m, "client.ids", &x).unwrap();
    assert_eq!(stored(&m).unwrap(), Some(("client.ids".into(), x)));
}

#[test]
fn an_applicability_without_min_occurs_needs_an_element() {
    let (mut m, _, _) = model();
    let doors = format!("<ids:entity><ids:name>{}</ids:name></ids:entity>", sv("IFCDOOR"));
    let bare = format!(
        r#"<ids:specification name="Bare" ifcVersion="IFC4"><ids:applicability maxOccurs="unbounded">{doors}</ids:applicability></ids:specification>"#
    );
    let rep = run(&mut m, &bare);
    assert_eq!(rep.specs[0].card, Card::Required, "IDS 1.0: minOccurs defaults to 1");
    assert!(!rep.specs[0].ok());
}
