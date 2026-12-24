// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Loads, load cases and combinations out to IFC and back.

use ddc_model::{BeamJoin, BeamSpec, Just, Load, LoadCase, LoadCombo, MemberShape, Model};
use serde_json::json;

use crate::ifc::{export_ifc, export_ifc_with, import_ifc, IfcOptions, IfcSchema, LengthUnit};

fn project() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let t = m.add_member_type("B", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
    let beam = m
        .add_beam(&BeamSpec {
            top_level: None,
            level: l0,
            member_type: t,
            a: (0.0, 0.0, 3.0),
            b: (6.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Center,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        })
        .unwrap();
    (m, beam)
}

fn case(name: &str, category: &str) -> LoadCase {
    LoadCase {
        id: 0,
        name: name.into(),
        category: category.into(),
        self_weight: category == "permanent",
        note: "from the survey".into(),
        locked: false,
        src: "manual".into(),
    }
}

fn loaded() -> Model {
    let (mut m, beam) = project();
    let g = m.add_load_case(&case("Dead", "permanent")).unwrap();
    let w = m.add_load_case(&case("Wind", "wind")).unwrap();
    let on = format!("m:beam:{beam}");
    let load = |lcase, kind: &str, target: &str, frame: &str, dir: &str, value| Load {
        id: 0,
        lcase,
        kind: kind.into(),
        target: target.into(),
        frame: frame.into(),
        dir: dir.into(),
        value,
        grp: Some("roof".into()),
        locked: false,
        src: "manual".into(),
        why: None,
    };
    m.add_load(&load(g, "line", &on, "global", "-z", json!({"q1": 5000.0, "q2": 8000.0, "x1": 1.0, "x2": 4.5}))).unwrap();
    m.add_load(&load(g, "point", &on, "local", "-lz", json!({"f": 12000.0, "x": 2.0}))).unwrap();
    m.add_load(&load(w, "area", "filter:roofs", "projected", "[1.0,0.0,-1.0]", json!({"p": 750.0}))).unwrap();
    m.add_load_combo(&LoadCombo {
        id: 0,
        name: "ULS 1".into(),
        state: "uls".into(),
        generated: false,
        rule: None,
        locked: true,
        src: "manual".into(),
        terms: vec![(g, 1.35), (w, 1.5)],
    })
    .unwrap();
    m
}

/// Everything of the loads with row ids replaced by what they name.
fn rows(m: &Model) -> Vec<String> {
    let cases = m.load_cases().unwrap();
    let name = |id: i64| cases.iter().find(|c| c.id == id).map_or_else(String::new, |c| c.name.clone());
    let beam = m.analytical().unwrap().members.iter().find(|x| x.kind == "beam").map(|x| x.id);
    let mut out: Vec<String> = cases
        .iter()
        .map(|c| format!("{} {} {} {} {}", c.name, c.category, c.self_weight, c.note, c.src))
        .collect();
    out.extend(m.loads(None).unwrap().iter().map(|l| {
        let target = beam.map_or(l.target.clone(), |b| l.target.replace(&format!("m:beam:{b}"), "the beam"));
        format!("{} {} {target} {} {} {} {:?}", name(l.lcase), l.kind, l.frame, l.dir, l.value, l.grp)
    }));
    out.extend(m.load_combos().unwrap().iter().map(|c| {
        let terms: Vec<String> = c.terms.iter().map(|t| format!("{} x {}", name(t.0), t.1)).collect();
        format!("{} {} {} {}", c.name, c.state, c.locked, terms.join(" + "))
    }));
    out
}

#[test]
fn loads_cases_and_combinations_come_back_as_they_went() {
    let m = loaded();
    for unit in [None, Some(LengthUnit::Millimetre)] {
        let opts = IfcOptions { length_unit: unit, ..Default::default() };
        let (ifc, _) = export_ifc_with(&m, &opts).unwrap();
        assert_eq!(ifc.matches("=IFCSTRUCTURALLOADCASE(").count(), 2);
        assert!(ifc.contains("=IFCSTRUCTURALLOADLINEARFORCE("));
        assert!(ifc.contains("=IFCRELASSIGNSTOGROUPBYFACTOR("));
        assert!(ifc.contains(".NEWTON."), "the force unit is declared");
        let mut to = Model::open(":memory:").unwrap();
        import_ifc(&mut to, ifc.as_bytes()).unwrap();
        assert_eq!(rows(&to), rows(&m), "{unit:?}");
        // the same file again adds nothing
        import_ifc(&mut to, ifc.as_bytes()).unwrap();
        assert_eq!(rows(&to), rows(&m), "{unit:?}");
    }
}

#[test]
fn a_load_deleted_after_an_import_stays_deleted_and_undo_takes_the_loads_back() {
    let ifc = export_ifc(&loaded()).unwrap();
    let mut to = Model::open(":memory:").unwrap();
    import_ifc(&mut to, ifc.as_bytes()).unwrap();
    to.undo().unwrap();
    assert!(to.load_cases().unwrap().is_empty() && to.loads(None).unwrap().is_empty());
    import_ifc(&mut to, ifc.as_bytes()).unwrap();
    let first = to.loads(None).unwrap()[0].id;
    to.delete_load(first, "manual").unwrap();
    let rep = import_ifc(&mut to, ifc.as_bytes()).unwrap();
    assert_eq!(to.loads(None).unwrap().len(), 2);
    assert!(rep.warnings.iter().any(|w| w.contains("stay deleted")), "{:?}", rep.warnings);
}

/// Another program's file in kilonewtons: the case and combination become rows, the action has
/// no element to act on and is kept in SI and written back.
fn foreign_file() -> String {
    "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('a.ifc','',(''),(''),'','','');\n\
     FILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
     #1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
     #2=IFCSIUNIT(*,.FORCEUNIT.,.KILO.,.NEWTON.);\n\
     #3=IFCUNITASSIGNMENT((#1,#2));\n\
     #4=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,$,#3);\n\
     #10=IFCSTRUCTURALLOADCASE('0000000000000000000002',$,'Snow',$,$,.LOAD_CASE.,.VARIABLE_Q.,.SNOW_S.,$,$,$);\n\
     #11=IFCSTRUCTURALLOADSINGLEFORCE($,0.,0.,-5.,$,$,$);\n\
     #12=IFCSTRUCTURALPOINTACTION('0000000000000000000003',$,'Drift',$,$,$,$,#11,.GLOBAL_COORDS.,$);\n\
     #13=IFCRELASSIGNSTOGROUP('0000000000000000000004',$,$,$,(#12),$,#10);\n\
     #14=IFCSTRUCTURALLOADGROUP('0000000000000000000005',$,'C1',$,$,.LOAD_COMBINATION.,.NOTDEFINED.,.NOTDEFINED.,$,$);\n\
     #15=IFCRELASSIGNSTOGROUPBYFACTOR('0000000000000000000006',$,$,$,(#10),$,#14,1.5);\n\
     ENDSEC;\nEND-ISO-10303-21;\n"
        .to_string()
}

#[test]
fn another_programs_loads_are_read_kept_and_reported_in_the_project_language() {
    let mut m = Model::open(":memory:").unwrap();
    m.set_document_lang(Some("de")).unwrap();
    let rep = import_ifc(&mut m, foreign_file().as_bytes()).unwrap();
    let c = &m.load_cases().unwrap()[0];
    assert_eq!((c.name.as_str(), c.category.as_str()), ("Snow", "snow"));
    let combo = &m.load_combos().unwrap()[0];
    assert_eq!((combo.name.as_str(), &combo.terms), ("C1", &vec![(c.id, 1.5)]));
    let kept = crate::words::text_with("de", "io.w.ifcLoadsKept", &[("n", "1")]);
    assert_ne!(kept, crate::words::text_with("en", "io.w.ifcLoadsKept", &[("n", "1")]));
    assert!(rep.warnings.contains(&kept), "{:?}", rep.warnings);
    // entities kept from a file are written by the finishing pass
    let (out, _) = export_ifc_with(&m, &IfcOptions::default()).unwrap();
    assert_eq!(out.matches("=IFCSTRUCTURALPOINTACTION(").count(), 1, "{out}");
    assert!(out.contains("-5000."), "kilonewtons became newtons");
    assert!(out.contains("'0000000000000000000002'"), "the case keeps its GlobalId");
}

fn add(m: &mut Model, kind: &str, target: &str, frame: &str, dir: &str, value: serde_json::Value) -> i64 {
    let lcase = m.load_cases().unwrap()[0].id;
    m.add_load(&Load {
        id: 0,
        lcase,
        kind: kind.into(),
        target: target.into(),
        frame: frame.into(),
        dir: dir.into(),
        value,
        grp: None,
        locked: false,
        src: "manual".into(),
        why: None,
    })
    .unwrap()
}

/// A project with one empty case, and the key of its beam.
fn one_case() -> (Model, String) {
    let (mut m, beam) = project();
    m.add_load_case(&case("Dead", "permanent")).unwrap();
    (m, format!("m:beam:{beam}"))
}

fn there_and_back(m: &Model) -> (String, Model) {
    let ifc = export_ifc(m).unwrap();
    let mut to = Model::open(":memory:").unwrap();
    import_ifc(&mut to, ifc.as_bytes()).unwrap();
    assert_eq!(rows(&to), rows(m));
    (ifc, to)
}

#[test]
fn a_local_frame_makes_a_local_action() {
    let (mut m, beam) = one_case();
    add(&mut m, "line", &beam, "local", "z", json!({"q1": 1000.0}));
    let (ifc, _) = there_and_back(&m);
    assert!(ifc.contains(".LOCAL_COORDS.") && !ifc.contains(".GLOBAL_COORDS."), "{ifc}");
}

#[test]
fn a_point_load_keeps_its_station_and_stays_on_the_member() {
    let (mut m, beam) = one_case();
    add(&mut m, "point", &beam, "global", "-z", json!({"f": 900.0, "x": 2.5}));
    let (ifc, _) = there_and_back(&m);
    assert!(ifc.contains("=IFCRELCONNECTSSTRUCTURALACTIVITY("));
    assert!(ifc.contains("IFCCARTESIANPOINT((2.5,0.,"), "{ifc}");
}

#[test]
fn a_range_with_one_end_given_is_written_over_that_part_of_the_member() {
    let (mut m, beam) = one_case();
    add(&mut m, "line", &beam, "global", "-z", json!({"q1": 1000.0, "x1": 2.0}));
    add(&mut m, "line", &beam, "global", "-z", json!({"q1": 1000.0, "x2": 4.0}));
    let (ifc, _) = there_and_back(&m);
    assert!(ifc.contains("((2.),(6.))") && ifc.contains("((0.),(4.))"), "{ifc}");
}

#[test]
fn a_load_the_view_cannot_attach_is_named_and_the_analysis_model_lists_its_groups() {
    let (mut m, _) = one_case();
    let id = add(&mut m, "area", "filter:roofs", "global", "-z", json!({"p": 10.0}));
    let (ifc, warnings) = export_ifc_with(&m, &IfcOptions::default()).unwrap();
    assert!(warnings.iter().any(|w| w.contains(&format!("{id} (filter:roofs)"))), "{warnings:?}");
    assert!(ifc.contains(".LOADING_3D.,$,(#"), "LoadedBy: {ifc}");
    let opts = IfcOptions { schema: IfcSchema::Ifc2x3, ..Default::default() };
    let (old, warnings) = export_ifc_with(&m, &opts).unwrap();
    assert!(warnings.iter().any(|w| w.contains("IFC2X3") && w.contains("filter:roofs")), "{warnings:?}");
    // IFC2X3 has no Name on a derived unit
    let units: Vec<&str> = old.lines().filter(|l| l.contains("=IFCDERIVEDUNIT(")).collect();
    assert!(!units.is_empty() && units.iter().all(|l| !l.ends_with(".,$,$);")), "{units:?}");
}

#[test]
fn an_edit_is_not_doubled_and_a_row_missing_here_is_added_and_named() {
    let (mut m, beam) = one_case();
    let id = add(&mut m, "line", &beam, "global", "-z", json!({"q1": 1000.0}));
    let gone = add(&mut m, "point", &beam, "global", "-z", json!({"f": 5.0}));
    add(&mut m, "line", &beam, "global", "-z", json!({"q1": 7.0}));
    let ifc = export_ifc(&m).unwrap();
    let mut edited = m.loads(None).unwrap().into_iter().find(|l| l.id == id).unwrap();
    edited.value = json!({"q1": 2000.0});
    m.set_load(id, &edited).unwrap();
    m.delete_load(gone, "manual").unwrap();
    let mut case = m.load_cases().unwrap()[0].clone();
    case.name = "Dead, renamed".into();
    m.set_load_case(case.id, &case).unwrap();
    // a load another copy of the project added looks the same as this deleted one
    let rep = import_ifc(&mut m, ifc.as_bytes()).unwrap();
    assert_eq!(m.load_cases().unwrap().len(), 1);
    let q: Vec<_> = m.loads(None).unwrap().into_iter().map(|l| l.value).collect();
    assert_eq!(q.len(), 3, "{q:?}");
    assert!(q.contains(&json!({"q1": 2000.0})) && !q.contains(&json!({"q1": 1000.0})), "{q:?}");
    assert!(rep.warnings.iter().any(|w| w.contains(&format!("{id} ("))), "{:?}", rep.warnings);
    assert!(rep.warnings.iter().any(|w| w.contains(&format!("{gone} (Dead"))), "{:?}", rep.warnings);
    let want = rows(&m);
    import_ifc(&mut m, ifc.as_bytes()).unwrap();
    assert_eq!(rows(&m), want);
}

#[test]
fn a_case_id_reused_for_something_else_does_not_take_the_files_case() {
    let (mut m, beam) = one_case();
    let id = add(&mut m, "line", &beam, "global", "-z", json!({"q1": 1000.0}));
    let ifc = export_ifc(&m).unwrap();
    m.delete_load(id, "manual").unwrap();
    let mut case = m.load_cases().unwrap()[0].clone();
    case.name = "Snow".into();
    m.set_load_case(case.id, &case).unwrap();
    add(&mut m, "line", &beam, "global", "-z", json!({"q1": 3.0}));
    import_ifc(&mut m, ifc.as_bytes()).unwrap();
    let names: Vec<_> = m.load_cases().unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(names, ["Snow", "Dead"]);
    assert_eq!(m.loads(None).unwrap().len(), 2);
}

/// Another program's case and action appended to a file, the action acting on entity `on`.
fn with_action(ifc: &str, extra: &str, on: &str) -> String {
    let data = format!(
        "{extra}\
         #900001=IFCSTRUCTURALLOADCASE('0000000000000000000012',$,'Snow',$,$,.LOAD_CASE.,.VARIABLE_Q.,.SNOW_S.,$,$,$);\n\
         #900002=IFCSTRUCTURALLOADSINGLEFORCE($,0.,0.,-5.,$,$,$);\n\
         #900003=IFCSTRUCTURALPOINTACTION('0000000000000000000013',$,'Drift',$,$,$,$,#900002,.GLOBAL_COORDS.,$);\n\
         #900004=IFCRELASSIGNSTOGROUP('0000000000000000000014',$,$,$,(#900003),$,#900001);\n\
         #900005=IFCRELCONNECTSSTRUCTURALACTIVITY('0000000000000000000015',$,$,$,{on},#900003);\n"
    );
    let end = ifc.rfind("ENDSEC;").unwrap();
    format!("{}{data}{}", &ifc[..end], &ifc[end..])
}

#[test]
fn a_foreign_load_stays_on_its_element_and_one_on_a_member_is_named() {
    let (m, _) = project();
    let plain = export_ifc(&m).unwrap();
    let beam = plain.lines().find(|l| l.contains("=IFCBEAM(")).unwrap().split('=').next().unwrap();
    let mut to = Model::open(":memory:").unwrap();
    import_ifc(&mut to, with_action(&plain, "", beam).as_bytes()).unwrap();
    let (out, warnings) = export_ifc_with(&to, &IfcOptions::default()).unwrap();
    assert!(out.contains("=IFCRELCONNECTSSTRUCTURALACTIVITY("), "{out}");
    assert!(!warnings.iter().any(|w| w.contains("Drift")), "{warnings:?}");

    let member = "#900000=IFCSTRUCTURALCURVEMEMBER('0000000000000000000011',$,'M7',$,$,$,$,.RIGID_JOINED_MEMBER.,$);\n";
    let mut to = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut to, with_action(&plain, member, "#900000").as_bytes()).unwrap();
    assert!(rep.warnings.iter().any(|w| w.contains("Drift") && w.contains("M7")), "{:?}", rep.warnings);
    let (_, warnings) = export_ifc_with(&to, &IfcOptions::default()).unwrap();
    assert!(warnings.iter().any(|w| w.contains("Drift")), "{warnings:?}");
    let opts = IfcOptions { schema: IfcSchema::Ifc2x3, ..Default::default() };
    let (_, warnings) = export_ifc_with(&to, &opts).unwrap();
    assert!(warnings.iter().any(|w| w.contains("Drift")), "{warnings:?}");
}
