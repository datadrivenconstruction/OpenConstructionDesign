// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! IDS 1.0 behaviour on small IFC files written here (the official cases run in `conformance`).

use super::{check_ifc, parse};

fn ifc(schema: &str, body: &str) -> String {
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('x'),'2;1');\nFILE_NAME('','',(),(),'','','');\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n{body}\nENDSEC;\nEND-ISO-10303-21;\n"
    )
}

fn ids(min: &str, app: &str, req: &str) -> String {
    format!(
        r#"<ids xmlns="http://standards.buildingsmart.org/IDS" xmlns:xs="http://www.w3.org/2001/XMLSchema"><info><title>t</title></info><specifications><specification name="s" ifcVersion="IFC4"><applicability {min} maxOccurs="unbounded">{app}</applicability><requirements>{req}</requirements></specification></specifications></ids>"#
    )
}

fn sv(v: &str) -> String {
    format!("<simpleValue>{v}</simpleValue>")
}

fn entity(name: &str) -> String {
    format!("<entity><name>{}</name></entity>", sv(name))
}

fn prop(dt: &str, set: &str, name: &str, value: &str) -> String {
    let v = if value.is_empty() { String::new() } else { format!("<value>{}</value>", sv(value)) };
    format!(r#"<property dataType="{dt}"><propertySet>{}</propertySet><baseName>{}</baseName>{v}</property>"#, sv(set), sv(name))
}

fn passes(ids_xml: &str, ifc_text: &str) -> bool {
    let d = parse(ids_xml).expect("the IDS reads");
    let rep = check_ifc(&d, ifc_text.as_bytes()).expect("the IFC reads");
    rep.specs.iter().all(|s| s.ok())
}

const WALL: &str = "#10=IFCWALL('1hqIFTRjfV6AWq_bMtnZwI',$,'W1',$,$,$,$,$,$);";
const REL: &str = "#14=IFCRELDEFINESBYPROPERTIES('2hqIFTRjfV6AWq_bMtnZwI',$,$,$,(#10),#11);";

#[test]
fn a_specification_without_min_occurs_needs_an_element() {
    let x = ids("", &entity("IFCSLAB"), "");
    assert!(!passes(&x, &ifc("IFC4", WALL)));
    let x = ids(r#"minOccurs="0""#, &entity("IFCSLAB"), "");
    assert!(passes(&x, &ifc("IFC4", WALL)));
}

#[test]
fn project_units_convert_to_metres() {
    let body = format!(
        "#1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#2=IFCUNITASSIGNMENT((#1));\n{WALL}\n#11=IFCPROPERTYSET('3hqIFTRjfV6AWq_bMtnZwI',$,'Foo_Bar',$,(#12));\n#12=IFCPROPERTYSINGLEVALUE('Foo',$,IFCLENGTHMEASURE(2000.),$);\n{REL}"
    );
    let f = ifc("IFC4", &body);
    let ok = ids("", &entity("IFCWALL"), &prop("IFCLENGTHMEASURE", "Foo_Bar", "Foo", "2"));
    let bad = ids("", &entity("IFCWALL"), &prop("IFCLENGTHMEASURE", "Foo_Bar", "Foo", "2000"));
    assert!(passes(&ok, &f));
    assert!(!passes(&bad, &f));
}

#[test]
fn the_data_type_must_match() {
    let body = format!(
        "{WALL}\n#11=IFCPROPERTYSET('3hqIFTRjfV6AWq_bMtnZwI',$,'Foo_Bar',$,(#12));\n#12=IFCPROPERTYSINGLEVALUE('Foo',$,IFCLABEL('x'),$);\n{REL}"
    );
    let f = ifc("IFC4", &body);
    assert!(passes(&ids("", &entity("IFCWALL"), &prop("IFCLABEL", "Foo_Bar", "Foo", "x")), &f));
    assert!(!passes(&ids("", &entity("IFCWALL"), &prop("IFCTEXT", "Foo_Bar", "Foo", "x")), &f));
}

#[test]
fn a_type_gives_properties_and_the_occurrence_overrides_them() {
    let body = format!(
        "{WALL}\n#20=IFCWALLTYPE('4hqIFTRjfV6AWq_bMtnZwI',$,'T',$,$,(#11),$,$,$,.NOTDEFINED.);\n#21=IFCRELDEFINESBYTYPE('5hqIFTRjfV6AWq_bMtnZwI',$,$,$,(#10),#20);\n#11=IFCPROPERTYSET('3hqIFTRjfV6AWq_bMtnZwI',$,'Foo_Bar',$,(#12));\n#12=IFCPROPERTYSINGLEVALUE('Foo',$,IFCLABEL('type'),$);\n#13=IFCPROPERTYSET('6hqIFTRjfV6AWq_bMtnZwI',$,'Foo_Bar',$,(#15));\n#15=IFCPROPERTYSINGLEVALUE('Foo',$,IFCLABEL('own'),$);\n#14=IFCRELDEFINESBYPROPERTIES('2hqIFTRjfV6AWq_bMtnZwI',$,$,$,(#10),#13);"
    );
    let f = ifc("IFC4", &body);
    assert!(passes(&ids("", &entity("IFCWALL"), &prop("IFCLABEL", "Foo_Bar", "Foo", "own")), &f));
    assert!(!passes(&ids("", &entity("IFCWALL"), &prop("IFCLABEL", "Foo_Bar", "Foo", "type")), &f));
}

#[test]
fn numbers_compare_by_their_type_and_bounds_are_exact() {
    let body = "#1=IFCSURFACESTYLEREFRACTION(0.0000001,$);";
    let f = ifc("IFC4", body);
    let attr = |v: &str| {
        ids("", &entity("IFCSURFACESTYLEREFRACTION"), &format!("<attribute><name>{}</name><value>{}</value></attribute>", sv("RefractionIndex"), v))
    };
    assert!(passes(&attr(&sv("0.")), &f));
    assert!(!passes(&attr(&sv("0.00001")), &f));
    let bound = |b: &str| {
        attr(&format!(r#"<xs:restriction base="xs:double"><xs:{b} value="0."/></xs:restriction>"#))
    };
    assert!(passes(&bound("minExclusive"), &f));
    assert!(!passes(&bound("maxInclusive"), &f));
}

#[test]
fn containment_is_indirect_and_a_whole_is_not_part_of_itself() {
    let body = format!(
        "{WALL}\n#30=IFCBUILDINGSTOREY('7hqIFTRjfV6AWq_bMtnZwI',$,'L1',$,$,$,$,$,.ELEMENT.,$);\n#31=IFCBUILDING('8hqIFTRjfV6AWq_bMtnZwI',$,'B',$,$,$,$,$,.ELEMENT.,$,$,$);\n#32=IFCRELCONTAINEDINSPATIALSTRUCTURE('9hqIFTRjfV6AWq_bMtnZwI',$,$,$,(#10),#30);\n#33=IFCRELAGGREGATES('0hqIFTRjfV6AWq_bMtnZwI',$,$,$,#31,(#30));"
    );
    let f = ifc("IFC4", &body);
    let part = |e: &str| {
        ids("", &entity("IFCWALL"), &format!("<partOf><entity><name>{}</name></entity></partOf>", sv(e)))
    };
    assert!(passes(&part("IFCBUILDINGSTOREY"), &f));
    assert!(passes(&part("IFCBUILDING"), &f));
    assert!(!passes(&part("IFCSITE"), &f));
    let own = ids("", &entity("IFCBUILDINGSTOREY"), &format!("<partOf><entity><name>{}</name></entity></partOf>", sv("IFCBUILDINGSTOREY")));
    assert!(!passes(&own, &f));
}

#[test]
fn classification_codes_of_parents_match_too() {
    let body = format!(
        "{WALL}\n#40=IFCCLASSIFICATION($,$,$,'Uniclass',$,$,$);\n#41=IFCCLASSIFICATIONREFERENCE($,'Ef_25',$,#40,$,$);\n#42=IFCCLASSIFICATIONREFERENCE($,'Ef_25_10',$,#41,$,$);\n#43=IFCRELASSOCIATESCLASSIFICATION('1iqIFTRjfV6AWq_bMtnZwI',$,$,$,(#10),#42);"
    );
    let f = ifc("IFC4", &body);
    let class = |sys: &str, v: &str| {
        ids("", &entity("IFCWALL"), &format!("<classification><value>{}</value><system>{}</system></classification>", sv(v), sv(sys)))
    };
    assert!(passes(&class("Uniclass", "Ef_25"), &f));
    assert!(passes(&class("Uniclass", "Ef_25_10"), &f));
    assert!(!passes(&class("Uniclass", "Ef_30"), &f));
    assert!(!passes(&class("Uniclass 2015", "Ef_25"), &f));
}

#[test]
fn materials_are_found_by_name_and_category_and_inherited_from_the_type() {
    let body = format!(
        "{WALL}\n#50=IFCMATERIAL('Concrete',$,'stone');\n#51=IFCMATERIALLAYER(#50,100.,$,'Core',$,'core',$);\n#52=IFCMATERIALLAYERSET((#51),'Wall build-up',$);\n#53=IFCWALLTYPE('2iqIFTRjfV6AWq_bMtnZwI',$,'T',$,$,$,$,$,$,.NOTDEFINED.);\n#54=IFCRELDEFINESBYTYPE('3iqIFTRjfV6AWq_bMtnZwI',$,$,$,(#10),#53);\n#55=IFCRELASSOCIATESMATERIAL('4iqIFTRjfV6AWq_bMtnZwI',$,$,$,(#53),#52);"
    );
    let f = ifc("IFC4", &body);
    let mat = |v: &str| ids("", &entity("IFCWALL"), &format!("<material><value>{}</value></material>", sv(v)));
    for ok in ["Concrete", "stone", "Wall build-up", "Core", "core"] {
        assert!(passes(&mat(ok), &f), "{ok}");
    }
    assert!(!passes(&mat("Steel"), &f));
}

#[test]
fn in_ifc2x3_an_occurrence_takes_the_class_of_its_type() {
    let body = "#1=IFCFLOWTERMINAL('1hqIFTRjfV6AWq_bMtnZwI',$,$,$,$,$,$,$);\n#2=IFCAIRTERMINALTYPE('2hqIFTRjfV6AWq_bMtnZwI',$,$,$,$,$,$,$,$,.DIFFUSER.);\n#3=IFCRELDEFINESBYTYPE('3hqIFTRjfV6AWq_bMtnZwI',$,$,$,(#1),#2);";
    let f = ifc("IFC2X3", body);
    let x = ids("", &entity("IFCAIRTERMINAL"), "<entity><name><simpleValue>IFCAIRTERMINAL</simpleValue></name><predefinedType><simpleValue>DIFFUSER</simpleValue></predefinedType></entity>");
    assert!(passes(&x, &f));
}

#[test]
fn patterns_of_one_restriction_are_alternatives_and_only_read_text() {
    let attr = |pats: &str| {
        format!(
            r#"<attribute><name>{}</name><value><xs:restriction base="xs:string">{pats}</xs:restriction></value></attribute>"#,
            sv("Name")
        )
    };
    let two = attr(r#"<xs:pattern value="[A-Z]{2}[0-9]{2}"/><xs:pattern value="[a-z]{2}[0-9]{2}"/>"#);
    let wall = "#10=IFCWALL('1hqIFTRjfV6AWq_bMtnZwI',$,'xy99',$,$,$,$,$,$);";
    assert!(passes(&ids("", &entity("IFCWALL"), &two), &ifc("IFC4", wall)));
    let num = attr(r#"<xs:pattern value=".*"/>"#).replace("Name", "RefractionIndex");
    let refr = "#1=IFCSURFACESTYLEREFRACTION(42.,$);";
    assert!(!passes(&ids("", &entity("IFCSURFACESTYLEREFRACTION"), &num), &ifc("IFC4", refr)));
}

#[test]
fn an_optional_attribute_that_is_empty_does_not_match() {
    let want = format!("<attribute cardinality=\"optional\"><name>{}</name><value>{}</value></attribute>", sv("Name"), sv("Foobar"));
    let wall = "#1=IFCWALL('1hqIFTRjfV6AWq_bMtnZwI',$,'',$,$,$,$,$,$);";
    assert!(!passes(&ids("", &entity("IFCWALL"), &want), &ifc("IFC4", wall)));
    let none = "#1=IFCWALL('1hqIFTRjfV6AWq_bMtnZwI',$,$,$,$,$,$,$,$);";
    assert!(passes(&ids("", &entity("IFCWALL"), &want), &ifc("IFC4", none)));
}
