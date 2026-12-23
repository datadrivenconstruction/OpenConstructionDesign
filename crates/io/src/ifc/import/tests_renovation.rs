// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a renovation needs from an exchange: phases, names, foreign geometry and a word about
//! everything the import changed.

use super::*;
use ddc_model::{ElemPhase, LayerSpec, Model, RoomSpec, ViewPrim, ViewRef, ViewportDef, WallSpec};

const HEAD: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('x'),'2;1');\nFILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#2=IFCUNITASSIGNMENT((#1));\n\
#3=IFCPROJECT('0000000000000000000P01',$,'P',$,$,$,$,$,#2);\n\
#10=IFCCARTESIANPOINT((0.,0.,0.));\n#11=IFCAXIS2PLACEMENT3D(#10,$,$);\n#12=IFCLOCALPLACEMENT($,#11);\n\
#13=IFCBUILDINGSTOREY('0000000000000000000S01',$,'L0',$,$,#12,$,$,.ELEMENT.,0.);\n\
#20=IFCCARTESIANPOINT((0.,0.));\n#21=IFCAXIS2PLACEMENT2D(#20,$);\n#22=IFCDIRECTION((0.,0.,1.));\n\
#31=IFCDIRECTION((1.,0.,0.));\n#32=IFCDIRECTION((0.,1.,0.));\n";

fn file(body: &str) -> String {
    format!("{HEAD}{body}ENDSEC;\nEND-ISO-10303-21;\n")
}

/// Two walls of one storey; a fresh model has the standard three phases.
fn walls() -> (Model, i64, [i64; 2]) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("W200", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let w = [0.0, 3.0].map(|y| {
        let spec = WallSpec { a: (0.0, y), b: (5.0, y), level: l, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&spec).unwrap()
    });
    (m, l, w)
}

fn renovated() -> (Model, i64, [i64; 2]) {
    let (mut m, l, w) = walls();
    let p: Vec<i64> = m.phases().unwrap().iter().map(|p| p.id).collect();
    m.set_element_phases(&[("wall", w[0])], Some(p[0]), Some(Some(p[1]))).unwrap();
    m.set_element_phases(&[("wall", w[1])], Some(p[0]), None).unwrap();
    (m, l, w)
}

#[test]
fn a_printed_plan_draws_demolished_walls_dashed() {
    let (m, level, w) = renovated();
    let v = ViewportDef {
        sheet: 0,
        view: ViewRef::Plan { level, cut: 1.2 },
        scale: 50.0,
        center: (0.0, 0.0),
        crop: None,
        title: String::new(),
    };
    let d = crate::sheets::view_drawing(&m, &v).unwrap();
    let filled = |id: i64| d.prims.iter().any(|p| matches!(p, ViewPrim::Cut { wall, .. } if *wall == id));
    let dashed = |id: i64| {
        d.prims.iter().any(|p| {
            matches!(p, ViewPrim::Edge { table: "wall", element, class: ddc_model::LineClass::Overhead, .. } if *element == id)
        })
    };
    assert!(!filled(w[0]) && dashed(w[0]), "the demolished wall");
    assert!(filled(w[1]) && !dashed(w[1]), "the kept wall");
}

fn extrusion(n: u32, profile: &str, depth: f64, placed: &str) -> String {
    let (p, s, r, d) = (n, n + 1, n + 2, n + 3);
    format!(
        "#{p}={profile};\n#{s}=IFCEXTRUDEDAREASOLID(#{p},{placed},#22,{depth});\n\
#{r}=IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#{s}));\n#{d}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{r}));\n"
    )
}

#[test]
fn a_stair_drawn_as_a_block_keeps_its_body() {
    let body = format!(
        "#40=IFCCARTESIANPOINT((0.5,2.25));\n#41=IFCAXIS2PLACEMENT2D(#40,$);\n{}\
#50=IFCSTAIRFLIGHT('0000000000000000000F01',$,'Run 1',$,$,#12,#45,$,17,16,0.176,0.28,.STRAIGHT.);\n\
#60=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000R01',$,$,$,(#50),#13);\n",
        extrusion(42, "IFCRECTANGLEPROFILEDEF(.AREA.,$,#41,1.,4.5)", 3.0, "$")
    );
    let p = plan_bytes(file(&body).as_bytes()).unwrap();
    assert_eq!((p.stairs.len(), p.meshes.len()), (0, 1), "{:?}", p.report.as_mesh);
}

#[test]
fn segments_that_meet_without_a_fitting_are_not_cut_back() {
    let along_x = "#33=IFCCARTESIANPOINT((0.,0.,2.5));\n#34=IFCAXIS2PLACEMENT3D(#33,#31,#32);\n";
    let along_y = "#35=IFCCARTESIANPOINT((3.,0.,2.5));\n#36=IFCAXIS2PLACEMENT3D(#35,#32,#31);\n";
    let circle = "IFCCIRCLEPROFILEDEF(.AREA.,$,#21,0.016)";
    let body = format!(
        "{along_x}{along_y}{}{}\
#50=IFCPIPESEGMENT('0000000000000000000P11',$,'Pipe 1',$,$,#12,#73,$,.RIGIDSEGMENT.);\n\
#51=IFCPIPESEGMENT('0000000000000000000P12',$,'Pipe 2',$,$,#12,#83,$,.RIGIDSEGMENT.);\n\
#64=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000R01',$,$,$,(#50,#51),#13);\n",
        extrusion(70, circle, 3.0, "#34"),
        extrusion(80, circle, 2.0, "#36"),
    );
    let p = plan_bytes(file(&body).as_bytes()).unwrap();
    assert_eq!((p.meps.len(), p.meshes.len()), (0, 2), "{:?}", p.report.as_mesh);
}

