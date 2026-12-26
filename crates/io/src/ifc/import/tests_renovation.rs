// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a renovation needs from an exchange: phases, names, foreign geometry and a word about
//! everything the import changed.

use super::*;
use ddc_model::{
    ElemPhase, LayerSpec, Model, PhaseFilter, RoomSpec, ViewKey, ViewPhase, ViewPrim, ViewRef, ViewportDef, WallSpec,
};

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

fn export(m: &Model) -> String {
    crate::ifc::export_ifc(m).unwrap()
}

fn foreign(text: &str) -> String {
    text.replace(crate::ifc::step::SOFTWARE, "Another program")
}

fn phases_of(m: &Model) -> Vec<(usize, Option<usize>)> {
    let ix = m.phase_index().unwrap();
    let at = |e: ElemPhase| (ix.pos(e.created).unwrap(), e.demolished.and_then(|d| ix.pos(d)));
    let mut st = m.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
    let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    ids.into_iter().map(|id| at(m.element_phase("wall", id).unwrap())).collect()
}

#[test]
fn renovation_status_goes_out_and_comes_back() {
    let (m, _, _) = renovated();
    let text = export(&m);
    for code in ["DEMOLISH", "EXISTING"] {
        let want = format!("IFCPROPERTYENUMERATEDVALUE('Status',$,(IFCLABEL('{code}')),$)");
        assert!(text.contains(&want), "no {code} in the file");
    }
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    assert_eq!(phases_of(&back), vec![(0, Some(1)), (0, None)]);
}

#[test]
fn a_file_without_status_is_not_given_one() {
    let (m, _, _) = walls();
    let text = export(&m);
    assert!(!text.contains("'Status'"), "an all-new model states nothing");

    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, foreign(&text).as_bytes()).unwrap();
    assert_eq!(phases_of(&back), vec![(2, None), (2, None)]);
    assert!(rep.changes().iter().any(|l| l.contains("no status in the file")), "{:?}", rep.changes());
    assert!(!export(&back).contains("'Status'"), "a status the source never gave");

    let ids: Vec<i64> = {
        let mut st = back.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    let p: Vec<i64> = back.phases().unwrap().iter().map(|p| p.id).collect();
    back.set_element_phases(&[("wall", ids[0]), ("wall", ids[1])], Some(p[0]), None).unwrap();
    assert!(export(&back).contains("IFCLABEL('EXISTING')"), "stated for all at once");
    back.undo().unwrap();
    assert!(!export(&back).contains("'Status'"), "undone, not given again");

    let path = std::env::temp_dir().join(format!("ddc_renov_{}.ifc", std::process::id()));
    std::fs::write(&path, foreign(&text)).unwrap();
    let mut asked = Model::open(":memory:").unwrap();
    import_ifc_path_as(&mut asked, &path, "existing").unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(phases_of(&asked), vec![(0, None), (0, None)]);
    assert!(export(&asked).contains("IFCLABEL('EXISTING')"), "the choice at import is a statement");
}

#[test]
fn a_reimport_follows_the_file_and_deletes_what_it_removed() {
    let (mut m, _, w) = walls();
    let p: Vec<i64> = m.phases().unwrap().iter().map(|p| p.id).collect();
    m.set_element_phases(&[("wall", w[0])], Some(p[0]), None).unwrap();
    let path = std::env::temp_dir().join(format!("ddc_renov_re_{}.ifc", std::process::id()));
    let policy = ddc_model::source::Policy { delete_removed: true, allow_mass_change: true };
    let mut back = Model::open(":memory:").unwrap();
    let read = |back: &mut Model, text: String| {
        std::fs::write(&path, foreign(&text)).unwrap();
        import_ifc_file_with(back, &path, policy).unwrap()
    };
    read(&mut back, export(&m));
    assert_eq!(phases_of(&back), vec![(0, None), (2, None)]);

    m.set_element_phases(&[("wall", w[0])], Some(p[0]), Some(Some(p[1]))).unwrap();
    read(&mut back, export(&m));
    assert_eq!(phases_of(&back), vec![(0, Some(1)), (2, None)], "the file demolished it");

    // a wall without a status, removed from the file
    let mut one = Model::open(":memory:").unwrap();
    let (plain, _, both) = walls();
    read(&mut one, export(&plain));
    let rep = read(&mut one, export(&plain));
    assert_eq!(rep.kept_local, 0, "{:?}", rep.warnings);
    let mut less = plain;
    less.delete_wall(both[1]).unwrap();
    let rep = read(&mut one, export(&less));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(phases_of(&one), vec![(2, None)], "{:?}", rep.warnings);
}

#[test]
fn footings_carry_their_status_and_other_kinds_are_named() {
    let (mut m, level, _) = walls();
    let step = |w: f64| ddc_model::FootingStep { w, l: w, h: 0.3 };
    let footing = m
        .add_footing(&ddc_model::FootingSpec {
            level,
            column: None,
            at: (8.0, 8.0),
            rotation: 0.0,
            round: false,
            steps: vec![step(1.8), step(1.0)],
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .unwrap();
    let top = m.add_level("L2", 3.0).unwrap();
    let shaft = m
        .add_shaft(&ddc_model::ShaftSpec {
            level,
            top_level: top,
            base_offset: 0.0,
            top_offset: 0.0,
            ring: vec![(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0)],
        })
        .unwrap();
    let p: Vec<i64> = m.phases().unwrap().iter().map(|p| p.id).collect();
    m.set_element_phases(&[("iso_footing", footing), ("shaft", shaft)], Some(p[0]), Some(Some(p[1]))).unwrap();
    let (text, warnings) = crate::ifc::export_ifc_with_warnings(&m).unwrap();
    assert!(warnings.iter().any(|w| w.contains("DEMOLISH of 1 shaft")), "{warnings:?}");

    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    let id: i64 = back.sql().query_row("SELECT id FROM iso_footing", [], |r| r.get(0)).unwrap();
    assert_eq!(back.element_phase("iso_footing", id).unwrap().demolished, Some(back.phases().unwrap()[1].id));
}

#[test]
fn a_printed_plan_draws_demolished_walls_dashed() {
    let (mut m, level, w) = renovated();
    // past its own phase a demolished wall is gone from the plan
    let phase = m.phases().unwrap()[1].id;
    m.set_view_phase(ViewKey::Plan(level), ViewPhase { phase, filter: PhaseFilter::Off }).unwrap();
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

/// The line of the first `class` entity with its attributes `set` replaced, by position.
fn with_attrs(text: &str, class: &str, set: &[(usize, &str)]) -> String {
    let head = format!("={class}(");
    let line = text.lines().find(|l| l.contains(&head)).expect("entity");
    let (id, rest) = line.split_once('(').unwrap();
    let mut args: Vec<String> = vec![String::new()];
    let (mut depth, mut quoted) = (0, false);
    for c in rest.trim_end_matches(");").chars() {
        match c {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                args.push(String::new());
                continue;
            }
            _ => {}
        }
        args.last_mut().unwrap().push(c);
    }
    for (i, v) in set {
        args[*i] = (*v).to_string();
    }
    text.replace(line, &format!("{id}({});", args.join(",")))
}

#[test]
fn names_of_the_file_go_out_again() {
    let (mut m, level, _) = walls();
    for (a, b) in [((0.0, 0.0), (0.0, 3.0)), ((5.0, 0.0), (5.0, 3.0))] {
        let t = m.sql().query_row("SELECT min(id) FROM wall_type", [], |r| r.get(0)).unwrap();
        m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None }).unwrap();
    }
    let room = RoomSpec { level, name: "Kitchen".into(), number: "12".into(), point: (2.5, 1.5), height: 2.7 };
    m.add_room(&room).unwrap();
    let text = foreign(&export(&m));
    let text = with_attrs(&text, "IFCWALL", &[(2, "'North wall'"), (3, "'load bearing'"), (4, "'Kind A'"), (7, "'T-7'")]);
    let text = with_attrs(&text, "IFCSPACE", &[(3, "'for cooking'"), (4, "'Wet room'")]);
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    let out = export(&back);
    for want in ["'North wall','load bearing','Kind A'", "'T-7'", "'for cooking','Wet room'"] {
        assert!(out.contains(want), "{want} is lost");
    }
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
    let mut m = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut m, file(&body).as_bytes()).unwrap();
    assert_eq!((rep.mep_runs, rep.meshes, rep.open_joints), (2, 0, 1), "{:?}", rep.as_mesh);
    assert!(rep.changes().iter().any(|l| l.contains("open joint")), "{:?}", rep.changes());
    let net = m.mep_network(None).unwrap();
    assert!(net.fittings.is_empty(), "an elbow the file does not have");
    let text = export(&m);
    assert!(!text.contains("IFCPIPEFITTING("));
    assert!(!text.contains("IFCRELCONNECTSPORTS("), "a connection the file does not state");
    let mut again = Model::open(":memory:").unwrap();
    import_ifc(&mut again, text.as_bytes()).unwrap();
    assert!(again.mep_network(None).unwrap().fittings.is_empty());

    // the cut of a split stays joined, the open joint stays open
    let first: i64 = m.sql().query_row("SELECT min(id) FROM mep_run", [], |r| r.get(0)).unwrap();
    let parts = m.mep_network(None).unwrap().parts();
    m.split_line("mep_run", first, (1.5, 0.0)).unwrap();
    assert_eq!(m.mep_network(None).unwrap().parts(), parts);
    m.undo().unwrap();

    // cleared on both runs, they are joined as any two
    let ids: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM mep_run ORDER BY id").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    for id in ids {
        m.set_prop("mep_run", id, ddc_model::OPEN_JOINT, None).unwrap();
    }
    assert_eq!(m.mep_network(None).unwrap().fittings.len(), 1);
}

/// The run ends a file connects port to port, by GlobalId and end.
fn stated_pairs(text: &str) -> Vec<[String; 2]> {
    let p = plan_bytes(text.as_bytes()).unwrap();
    let name = |e: &mep_links::PEnd| {
        let mep_links::PEnd::Run { run, end } = e else { panic!("not a run end") };
        let of = p.elems.iter().find(|x| x.kind == "mep_run" && x.index == *run).unwrap();
        format!("{}/{end}", of.guid)
    };
    let mut out: Vec<[String; 2]> = p
        .mep_links
        .iter()
        .map(|l| {
            let mut ends = [name(&l.a), name(&l.b)];
            ends.sort();
            ends
        })
        .collect();
    out.sort();
    out
}

#[test]
fn two_stated_pairs_that_meet_at_one_point_stay_two_pairs() {
    let circle = "IFCCIRCLEPROFILEDEF(.AREA.,$,#21,0.016)";
    let mut body = String::from(
        "#33=IFCCARTESIANPOINT((0.,0.,2.5));\n#34=IFCAXIS2PLACEMENT3D(#33,#31,#32);\n\
#35=IFCCARTESIANPOINT((3.,0.,2.5));\n#36=IFCAXIS2PLACEMENT3D(#35,#31,#32);\n\
#37=IFCAXIS2PLACEMENT3D(#35,#32,#31);\n#38=IFCDIRECTION((0.,-1.,0.));\n#39=IFCAXIS2PLACEMENT3D(#35,#38,#31);\n\
#40=IFCAXIS2PLACEMENT3D(#35,$,$);\n#41=IFCLOCALPLACEMENT($,#40);\n\
#64=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000R01',$,$,$,(#50,#51,#52,#53),#13);\n\
#65=IFCRELCONNECTSPORTS('0000000000000000000C01',$,$,$,#54,#56,$);\n\
#66=IFCRELCONNECTSPORTS('0000000000000000000C02',$,$,$,#55,#57,$);\n",
    );
    // west, east, north and south of the point: west is connected to north, east to south
    for (i, (placed, depth)) in [("#34", 3.0), ("#36", 2.0), ("#37", 2.0), ("#39", 2.0)].into_iter().enumerate() {
        let (seg, port, nest, ext) = (50 + i, 54 + i, 58 + i, 70 + 10 * i as u32);
        body += &extrusion(ext, circle, depth, placed);
        body += &format!(
            "#{seg}=IFCPIPESEGMENT('0000000000000000000P1{i}',$,'Pipe {i}',$,$,#12,#{},$,.RIGIDSEGMENT.);\n\
#{port}=IFCDISTRIBUTIONPORT('0000000000000000000D1{i}',$,'Port',$,$,#41,$,.NOTDEFINED.,.PIPE.,$);\n\
#{nest}=IFCRELNESTS('0000000000000000000N1{i}',$,$,$,#{seg},(#{port}));\n",
            ext + 3
        );
    }
    let text = file(&body);
    let stated = stated_pairs(&text);
    assert_eq!(stated.len(), 2, "{stated:?}");
    let open = |text: &str| {
        let mut m = Model::open(":memory:").unwrap();
        import_ifc(&mut m, text.as_bytes()).unwrap();
        m
    };
    let first = export(&open(&text));
    assert_eq!(stated_pairs(&first), stated);
    let mut m = open(&first);
    assert_eq!(stated_pairs(&export(&m)), stated, "second round trip");

    // a part of a split takes the connection of its end along
    let runs: Vec<i64> = m.mep_runs(None).unwrap();
    let west = *runs.iter().find(|r| m.mep_run(**r).unwrap().points.iter().any(|p| p.0 < 0.5)).unwrap();
    m.split_line("mep_run", west, (1.5, 0.0)).unwrap();
    let own = |text: &str| stated_pairs(text).into_iter().filter(|p| stated.contains(p)).count();
    let cut = export(&m);
    assert!(own(&cut) >= 1, "the pair that was not touched");
    assert_eq!(count_ends_at_point(&cut), 2, "two connections at the point as before");
    m.undo().unwrap();

    // pulled 5 cm off by hand: no connection any more, the other pair is as it was
    let north = *runs.iter().find(|r| m.mep_run(**r).unwrap().points.iter().any(|p| p.1 > 1.0)).unwrap();
    let mut spec = m.mep_run(north).unwrap();
    spec.points.iter_mut().for_each(|p| p.1 += 0.05);
    m.update_mep_run(north, &spec).unwrap();
    let off = stated_pairs(&export(&m));
    assert_eq!(off.len(), 1, "{off:?}");
    assert!(stated.contains(&off[0]), "{off:?}");
    m.undo().unwrap();
    assert_eq!(stated_pairs(&export(&m)), stated);

    // a partner that is gone leaves no connection, least of all one to another pipe
    m.delete_mep_run(west).unwrap();
    let left = stated_pairs(&export(&m));
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(stated.contains(&left[0]), "{left:?}");
}

/// Connections of run ends 3 m along x, where the pipes of the test meet.
fn count_ends_at_point(text: &str) -> usize {
    let p = plan_bytes(text.as_bytes()).unwrap();
    let at = |e: &mep_links::PEnd| {
        let mep_links::PEnd::Run { run, end } = e else { return false };
        let pts = &p.meps[*run].spec.points;
        let q = if *end == 0 { pts[0] } else { pts[pts.len() - 1] };
        (q.0 - 3.0).abs() < 1e-3 && q.1.abs() < 1e-3
    };
    p.mep_links.iter().filter(|l| at(&l.a) && at(&l.b)).count()
}

#[test]
fn the_report_names_what_the_import_changed() {
    let body = format!(
        "#40=IFCCARTESIANPOINT((0.,0.));\n#41=IFCAXIS2PLACEMENT2D(#40,$);\n{}\
#50=IFCFURNISHINGELEMENT('0000000000000000000F01',$,'Desk',$,$,#12,#45,$);\n",
        extrusion(42, "IFCRECTANGLEPROFILEDEF(.AREA.,$,#41,40.,20.)", 30.0, "$")
    );
    let inches = file(&body).replace(
        "#1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);",
        "#4=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#5=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(0.0254),#4);\n\
#6=IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0);\n#1=IFCCONVERSIONBASEDUNIT(#6,.LENGTHUNIT.,'INCH',#5);",
    );
    let mut m = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut m, inches.as_bytes()).unwrap();
    let said = rep.changes().join("\n");
    assert!(said.contains("from inches to metres"), "{said}");
    assert!(said.contains("1 IFCFURNISHINGELEMENT: in no storey"), "{said}");
}
