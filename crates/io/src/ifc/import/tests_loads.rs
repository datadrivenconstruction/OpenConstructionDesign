// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Loads, load cases and combinations out to IFC and back.

use ddc_model::{BeamJoin, BeamSpec, Just, Load, LoadCase, LoadCombo, MemberShape, Model};
use serde_json::json;

use crate::ifc::{export_ifc, export_ifc_with, import_ifc, IfcOptions, LengthUnit};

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
    let out = export_ifc(&m).unwrap();
    assert_eq!(out.matches("=IFCSTRUCTURALPOINTACTION(").count(), 1, "{out}");
    assert!(out.contains("-5000."), "kilonewtons became newtons");
    assert!(out.contains("'0000000000000000000002'"), "the case keeps its GlobalId");
}
