// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Losses found by the corpus round trip (tools/ifc_roundtrip.py): an element imported as a body
//! keeps its IFC class and its material through import -> export.

use ddc_io::ifc::{export_ifc_with, import_ifc, IfcOptions, IfcSchema};
use ddc_model::Model;

const TRACK: &str = "2Xx$3mW9P0cOdQv1Lq7Tr1";

/// IFC4X3 file: a storey with an untyped track element with its own material and a
/// tessellated body.
fn source() -> String {
    let body = |n: u32| {
        format!(
            "#{a}=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(2.,0.,0.),(0.,1.,0.),(0.,0.,0.5)),$);\n\
             #{b}=IFCTRIANGULATEDFACESET(#{a},$,.T.,((1,3,2),(1,2,4),(1,4,3),(2,3,4)),$);\n\
             #{c}=IFCSHAPEREPRESENTATION(#11,'Body','Tessellation',(#{b}));\n\
             #{d}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{c}));\n\
             #{p}=IFCLOCALPLACEMENT(#32,$);\n",
            a = n,
            b = n + 1,
            c = n + 2,
            d = n + 3,
            p = n + 4
        )
    };
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'2;1');\n\
         FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('IFC4X3_ADD2'));\nENDSEC;\nDATA;\n\
         #1=IFCPROJECT('0YvctVUKr0kugbFTf53O9L',$,'P',$,$,$,$,(#11),#5);\n\
         #2=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#3=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n\
         #4=IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.);\n#5=IFCUNITASSIGNMENT((#2,#3,#4));\n\
         #10=IFCAXIS2PLACEMENT3D(#12,$,$);\n#12=IFCCARTESIANPOINT((0.,0.,0.));\n\
         #11=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#10,$);\n\
         #30=IFCLOCALPLACEMENT($,#10);\n#31=IFCLOCALPLACEMENT(#30,#10);\n#32=IFCLOCALPLACEMENT(#31,#10);\n\
         #20=IFCSITE('1cwlDi_hLEvPsClAelBNnz',$,'S',$,$,#30,$,$,.ELEMENT.,$,$,$,$,$);\n\
         #21=IFCBUILDING('2FCZDorxHDT8NI01kdXi8P',$,'B',$,$,#31,$,$,.ELEMENT.,$,$,$);\n\
         #22=IFCBUILDINGSTOREY('0w984V0GL6yR4z75YWgVfX',$,'L1',$,$,#32,$,$,.ELEMENT.,0.);\n\
         #23=IFCRELAGGREGATES('3rNg_N55v4CRBpQVbZJoHB',$,$,$,#1,(#20));\n\
         #24=IFCRELAGGREGATES('1lB4jC8M50RhVv8IVL6r2y',$,$,$,#20,(#21));\n\
         #25=IFCRELAGGREGATES('0UbEeKvHn3bxCvRCm2TQuO',$,$,$,#21,(#22));\n\
         {b1}\
         #60=IFCTRACKELEMENT('{TRACK}',$,'Sleeper',$,$,#44,#43,$,.SLEEPER.);\n\
         #64=IFCMATERIAL('wood-generic',$,$);\n\
         #66=IFCRELASSOCIATESMATERIAL('3G1v5z0aP1Kv3Mxk6nP5S2',$,$,$,(#60),#64);\n\
         #68=IFCRELCONTAINEDINSPATIALSTRUCTURE('1Yj9Qm3Fr4gO7t2Lw8hP0c',$,$,$,(#60),#22);\n\
         ENDSEC;\nEND-ISO-10303-21;\n",
        b1 = body(40),
    )
}

fn export(schema: IfcSchema) -> String {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, source().as_bytes()).unwrap();
    let o = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    export_ifc_with(&m, &o).unwrap().0
}

/// The line of the entity with GlobalId `g`.
fn line_of<'a>(t: &'a str, g: &str) -> &'a str {
    t.lines().find(|l| l.contains(&format!("('{g}'"))).unwrap_or_else(|| panic!("{g} not written"))
}

/// Material names the relations of `t` give the entity on `line`.
fn materials_of(t: &str, line: &str) -> Vec<String> {
    let id = line.split('=').next().unwrap().trim();
    let name = |r: &str| {
        t.lines()
            .find(|l| l.starts_with(&format!("{r}=IFCMATERIAL(")))
            .and_then(|l| l.split('\'').nth(1))
            .map(str::to_string)
    };
    t.lines()
        .filter(|l| l.contains("=IFCRELASSOCIATESMATERIAL("))
        .filter(|l| l.split(['(', ',', ')']).any(|x| x.trim() == id))
        .filter_map(|l| l.trim_end_matches(");").rsplit(',').next().and_then(name))
        .collect()
}

#[test]
fn track_element_keeps_its_class_in_ifc4x3() {
    let t = export(IfcSchema::Ifc4x3);
    let l = line_of(&t, TRACK);
    assert!(l.contains("=IFCTRACKELEMENT("), "{l}");
    assert!(l.contains(".SLEEPER."), "{l}");
}

#[test]
fn track_element_falls_back_to_a_schema_class_in_ifc4() {
    let t = export(IfcSchema::Ifc4);
    let l = line_of(&t, TRACK);
    assert!(!l.contains("IFCTRACKELEMENT"), "IFC4 has no track element: {l}");
}

#[test]
fn body_element_keeps_its_own_material() {
    for schema in [IfcSchema::Ifc4x3, IfcSchema::Ifc4] {
        let t = export(schema);
        let l = line_of(&t, TRACK);
        assert_eq!(materials_of(&t, l), ["wood-generic"], "{schema:?}");
    }
}

const ROAD: &str = "3kR0aD0000000000000001";
const PART: &str = "3kR0aDPart000000000001";

/// [`source`] with a road on the site, a road part in it, and the track element in the part.
fn road_source() -> String {
    source()
        .replace(
            "#68=IFCRELCONTAINEDINSPATIALSTRUCTURE('1Yj9Qm3Fr4gO7t2Lw8hP0c',$,$,$,(#60),#22);",
            &format!(
                "#70=IFCROAD('{ROAD}',$,'Road',$,$,#30,$,$,.ELEMENT.,.NOTDEFINED.);\n\
                 #71=IFCROADPART('{PART}',$,'Carriageway',$,$,#30,$,$,.ELEMENT.,.LONGITUDINAL.,.CARRIAGEWAY.);\n\
                 #72=IFCRELAGGREGATES('2kR0aDAgg0000000000001',$,$,$,#20,(#70));\n\
                 #73=IFCRELAGGREGATES('2kR0aDAgg0000000000002',$,$,$,#70,(#71));\n\
                 #68=IFCRELCONTAINEDINSPATIALSTRUCTURE('1Yj9Qm3Fr4gO7t2Lw8hP0c',$,$,$,(#60),#71);"
            ),
        )
}

fn export_of(src: &str, schema: IfcSchema) -> String {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, src.as_bytes()).unwrap();
    let o = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    export_ifc_with(&m, &o).unwrap().0
}

/// Id (`#n`) of the entity with GlobalId `g`.
fn id_of(t: &str, g: &str) -> String {
    line_of(t, g).split('=').next().unwrap().trim().to_string()
}

#[test]
fn road_and_road_part_keep_their_aggregation_and_contents_in_ifc4x3() {
    let t = export_of(&road_source(), IfcSchema::Ifc4x3);
    assert!(line_of(&t, ROAD).contains("=IFCROAD("));
    assert!(line_of(&t, PART).contains("=IFCROADPART("));
    let (road, part, track) = (id_of(&t, ROAD), id_of(&t, PART), id_of(&t, TRACK));
    let has = |rel: &str, from: &str, to: &str| {
        t.lines().any(|l| {
            l.contains(&format!("={rel}("))
                && l.contains(&format!(",{from},"))
                && l.split(['(', ',', ')']).any(|x| x.trim() == to)
        })
    };
    assert!(has("IFCRELAGGREGATES", &road, &part), "road part not in the road");
    assert!(
        t.lines().any(|l| l.contains("=IFCRELCONTAINEDINSPATIALSTRUCTURE(")
            && l.trim_end_matches(");").ends_with(&format!(",{part}"))
            && l.split(['(', ',', ')']).any(|x| x.trim() == track)),
        "track element not contained in the road part"
    );
}

#[test]
fn road_is_left_out_of_ifc4() {
    let t = export_of(&road_source(), IfcSchema::Ifc4);
    assert!(!t.contains("IFCROAD"), "IFC4 has no road");
    assert!(t.contains(&format!("('{TRACK}'")), "the element stays");
}
