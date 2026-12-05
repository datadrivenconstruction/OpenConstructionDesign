// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Files of other tools: network segments become native runs in their system, layer functions
//! of a layer set are kept.

use super::*;

const HEAD: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('x'),'2;1');\nFILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#2=IFCUNITASSIGNMENT((#1));\n\
#3=IFCPROJECT('0000000000000000000P01',$,'P',$,$,$,$,$,#2);\n\
#10=IFCCARTESIANPOINT((0.,0.,0.));\n#11=IFCAXIS2PLACEMENT3D(#10,$,$);\n#12=IFCLOCALPLACEMENT($,#11);\n\
#13=IFCBUILDINGSTOREY('0000000000000000000S01',$,'L0',$,$,#12,$,$,.ELEMENT.,0.);\n\
#20=IFCCARTESIANPOINT((0.,0.));\n#21=IFCAXIS2PLACEMENT2D(#20,$);\n#22=IFCDIRECTION((0.,0.,1.));\n";

/// Pipe along +X at z 2.5 (round, d 0.1, 3 m) and duct along +Y at z 3 (rect 0.4 x 0.2, 2 m).
fn network() -> String {
    let mut s = String::from(HEAD);
    s.push_str(
        "#30=IFCCARTESIANPOINT((0.,0.,2.5));\n#31=IFCDIRECTION((1.,0.,0.));\n#32=IFCDIRECTION((0.,1.,0.));\n\
#33=IFCAXIS2PLACEMENT3D(#30,#31,#32);\n#34=IFCCIRCLEPROFILEDEF(.AREA.,$,#21,0.05);\n\
#35=IFCEXTRUDEDAREASOLID(#34,#33,#22,3.);\n#36=IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#35));\n\
#37=IFCPRODUCTDEFINITIONSHAPE($,$,(#36));\n\
#40=IFCCARTESIANPOINT((1.,1.,3.));\n#41=IFCAXIS2PLACEMENT3D(#40,#32,#31);\n#42=IFCRECTANGLEPROFILEDEF(.AREA.,$,#21,0.4,0.2);\n\
#43=IFCEXTRUDEDAREASOLID(#42,#41,#22,2.);\n#44=IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#43));\n\
#45=IFCPRODUCTDEFINITIONSHAPE($,$,(#44));\n\
#50=IFCPIPESEGMENT('0000000000000000000P11',$,'Pipe 1',$,$,#12,#37,$,.RIGIDSEGMENT.);\n\
#51=IFCDUCTSEGMENT('0000000000000000000D11',$,'Duct 1',$,$,#12,#45,$,.RIGIDSEGMENT.);\n\
#60=IFCDISTRIBUTIONSYSTEM('0000000000000000000Y01',$,'Heating Supply',$,$,$,.HEATING.);\n\
#61=IFCDISTRIBUTIONSYSTEM('0000000000000000000Y02',$,'AHU-1',$,$,$,.VENTILATION.);\n\
#62=IFCRELASSIGNSTOGROUP('0000000000000000000G01',$,$,$,(#50),$,#60);\n\
#63=IFCRELASSIGNSTOGROUP('0000000000000000000G02',$,$,$,(#51),$,#61);\n\
#64=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000R01',$,$,$,(#50,#51),#13);\n\
ENDSEC;\nEND-ISO-10303-21;\n",
    );
    s
}

#[test]
fn foreign_segments_become_runs_in_their_systems() {
    let p = plan_bytes(network().as_bytes()).unwrap();
    assert_eq!(p.meps.len(), 2, "{:?}", p.report.as_mesh);
    assert!(p.meshes.is_empty(), "segments stay out of the meshes");
    let pipe = p.meps.iter().find(|m| m.system == "Heating Supply").expect("pipe system");
    assert_eq!(pipe.kind, ddc_model::SystemKind::Heating);
    match pipe.spec.section.shape {
        ddc_model::MepShape::Round { d } => assert!((d - 0.1).abs() < 1e-9, "{d}"),
        s => panic!("{s:?}"),
    }
    let pts = &pipe.spec.points;
    assert_eq!(pts.len(), 2);
    assert!((pts[0].0).abs() < 1e-9 && (pts[1].0 - 3.0).abs() < 1e-9 && (pts[1].2 - 2.5).abs() < 1e-9, "{pts:?}");
    let duct = p.meps.iter().find(|m| m.system == "AHU-1").expect("duct system");
    assert_eq!(duct.kind, ddc_model::SystemKind::SupplyAir);
    match duct.spec.section.shape {
        ddc_model::MepShape::Rect { w, h } => assert!((w - 0.4).abs() < 1e-9 && (h - 0.2).abs() < 1e-9, "{w} {h}"),
        s => panic!("{s:?}"),
    }
    assert_eq!(p.elems.iter().filter(|e| e.kind == "mep_run").count(), 2);
}

#[test]
fn foreign_segments_land_in_the_model() {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, network().as_bytes()).unwrap();
    let n: i64 = m.sql().query_row("SELECT count(*) FROM mep_run", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2);
    let names: Vec<String> = m
        .sql()
        .prepare("SELECT name FROM mep_system ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(names, ["AHU-1", "Heating Supply"]);
}

#[test]
fn layer_functions_of_the_file_are_kept() {
    let mut s = String::from(HEAD);
    s.push_str(
        "#30=IFCCARTESIANPOINT((0.,0.,0.));\n#33=IFCAXIS2PLACEMENT3D(#30,$,$);\n#34=IFCRECTANGLEPROFILEDEF(.AREA.,$,#21,4.,0.25);\n\
#35=IFCEXTRUDEDAREASOLID(#34,#33,#22,2.8);\n#36=IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#35));\n\
#37=IFCPRODUCTDEFINITIONSHAPE($,$,(#36));\n\
#50=IFCWALL('0000000000000000000W01',$,'W',$,$,#12,#37,$,.STANDARD.);\n\
#70=IFCMATERIAL('Alpha',$,$);\n#71=IFCMATERIAL('Beta',$,$);\n#72=IFCMATERIAL('Gamma',$,$);\n\
#73=IFCMATERIALLAYER(#70,0.01,$,'A',$,'Vapour',$);\n#74=IFCMATERIALLAYER(#71,0.1,$,'B',$,'Structure',$);\n\
#75=IFCMATERIALLAYER(#72,0.14,$,'C',$,'Insulation',$);\n\
#76=IFCMATERIALLAYERSET((#73,#74,#75),'Ext',$);\n#77=IFCMATERIALLAYERSETUSAGE(#76,.AXIS2.,.POSITIVE.,-0.125,$);\n\
#78=IFCRELASSOCIATESMATERIAL('0000000000000000000M01',$,$,$,(#50),#77);\n\
#79=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000R01',$,$,$,(#50),#13);\n\
ENDSEC;\nEND-ISO-10303-21;\n",
    );
    let p = plan_bytes(s.as_bytes()).unwrap();
    assert_eq!(p.types.len(), 1, "{:?}", p.report.warnings);
    assert_eq!(p.types[0].layers.len(), 3);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, s.as_bytes()).unwrap();
    let t: i64 = m.sql().query_row("SELECT id FROM wall_type", [], |r| r.get(0)).unwrap();
    let f = |mat: &str| {
        m.wall_type_layers_full(t)
            .unwrap()
            .into_iter()
            .find(|l| l.material == mat)
            .map(|l| (l.function, l.guessed))
    };
    assert_eq!(f("Alpha"), Some((ddc_model::LayerFn::Membrane, false)));
    assert_eq!(f("Beta"), Some((ddc_model::LayerFn::Structure, false)));
    assert_eq!(f("Gamma"), Some((ddc_model::LayerFn::Insulation, false)));
}
