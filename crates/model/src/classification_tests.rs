// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Codes used here are made up in each system's form; no publisher table is copied.

use super::*;
use crate::{LayerSpec, WallSpec};

fn two_walls() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("ext", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let w = |m: &mut Model, x: f64| {
        let s = WallSpec { a: (x, 0.0), b: (x + 4.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&s).unwrap()
    };
    let (a, b) = (w(&mut m, 0.0), w(&mut m, 10.0));
    (m, a, b)
}

fn sys(w: &str) -> &'static System {
    system(w).unwrap()
}

#[test]
fn systems_are_found_by_name_id_or_alias() {
    assert_eq!(sys("Uniclass 2015").id, "Uniclass");
    assert_eq!(sys("Classification.DIN276").id, "DIN276");
    assert_eq!(sys("din 276").id, "DIN276");
    assert_eq!(sys("Kostengruppe").id, "DIN276");
    assert_eq!(sys("omniclass").id, "OmniClass");
    assert_eq!(sys("CoClass").id, "CoClass");
    assert_eq!(sys("cci").id, "CCI");
    assert!(system("MasterFormat").is_none());
}

#[test]
fn code_forms() {
    assert!(sys("uniclass").form_ok("Ss_25_10_30"));
    assert!(sys("uniclass").form_ok("EF_25"));
    assert!(!sys("uniclass").form_ok("Ss-25"));
    assert!(sys("omniclass").form_ok("21-02 10 10"));
    assert!(!sys("omniclass").form_ok("2102"));
    assert!(sys("din276").form_ok("KG 331"));
    assert!(!sys("din276").form_ok("931"));
    assert_eq!(sys("din276").clean("KG 331 Tragende Außenwände"), "331");
}

#[test]
fn csv_tables_read_with_header_separator_and_quotes() {
    let t = "\u{feff}Code;Title\nXx_10_20;\"Walls; \"\"outer\"\"\"\n\nXx_10_30;Floors\n";
    let rows = parse_csv(sys("uniclass"), t).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], Row { code: "Xx_10_20".into(), title: "Walls; \"outer\"".into() });
    // no header: code, title
    let rows = parse_csv(sys("din276"), "301,Group A\n302,Group B").unwrap();
    assert_eq!(rows[1].code, "302");
    let e = parse_csv(sys("din276"), "Code,Title\n301,A\nabc,B\n999,C").unwrap_err();
    assert!(e.contains("2 rows") && e.contains("lines 3, 4"), "{e}");
    assert!(parse_csv(sys("cci"), "Code,Title\n").is_err());
}

#[test]
fn search_puts_code_prefix_first() {
    let rows = parse_csv(sys("uniclass"), "Xx_20,Doors\nXx_10,Walls and doors\nXx_10_10,Walls").unwrap();
    let hit: Vec<&str> = search(&rows, "Xx_10", 5).iter().map(|r| r.code.as_str()).collect();
    assert_eq!(hit, ["Xx_10", "Xx_10_10"]);
    let hit: Vec<&str> = search(&rows, "doors", 5).iter().map(|r| r.code.as_str()).collect();
    assert_eq!(hit, ["Xx_20", "Xx_10"]);
}

fn rows(m: &Model, els: &[i64], on_type: bool) -> Vec<ClassRow> {
    let e: Vec<(String, i64)> = els.iter().map(|&i| ("wall".to_string(), i)).collect();
    m.class_rows(&e, on_type).unwrap()
}

fn invalid(e: Error) -> String {
    match e {
        Error::Invalid(k) => k,
        e => panic!("{e}"),
    }
}

#[test]
fn known_systems_take_their_own_parameter_others_stay_as_typed() {
    assert_eq!(param_of("Uniclass 2015"), "Classification.Uniclass");
    assert_eq!(param_of(" din 276 "), "Classification.DIN276");
    assert_eq!(param_of("MasterFormat"), "Classification.MasterFormat");
    assert_eq!(param_of("Classification.CoClass"), "Classification.CoClass");
}

#[test]
fn assigning_on_elements_creates_the_parameter() {
    let (mut m, a, b) = two_walls();
    let p = m.classify_plan("Uniclass 2015", Some("Xx_25_10"), &rows(&m, &[a], false)).unwrap();
    assert!(p.new_param.as_ref().is_some_and(|s| !s.per_type && s.categories == ["wall"]));
    assert_eq!(p.edits.len(), 1);
    m.classify("Uniclass 2015", Some("Xx_25_10"), &rows(&m, &[a], false)).unwrap();
    assert_eq!(m.codes_of("wall", a).unwrap(), [("Uniclass".to_string(), "Xx_25_10".to_string())]);
    assert!(m.codes_of("wall", b).unwrap().is_empty());
    // the parameter exists now: a second assignment only sets values
    let p = m.classify_plan("uniclass", Some("Xx_25_20"), &rows(&m, &[b], false)).unwrap();
    assert!(p.new_param.is_none() && p.widen.is_none());
}

#[test]
fn assigning_on_the_type_reaches_every_wall_of_it() {
    let (mut m, a, b) = two_walls();
    let r = rows(&m, &[a, b], true);
    assert_eq!(r.len(), 1, "both walls share one type row");
    m.classify("DIN 276", Some("KG 331"), &r).unwrap();
    for w in [a, b] {
        assert_eq!(m.codes_of("wall", w).unwrap(), [("DIN276".to_string(), "331".to_string())]);
    }
    // the project keeps DIN 276 per type now: a per-element assignment is refused, not mixed
    let e = m.classify("DIN 276", Some("332"), &rows(&m, &[a], false)).unwrap_err();
    assert_eq!(invalid(e), "cls.err.scope_kind");
}

#[test]
fn a_loaded_table_decides_which_codes_are_allowed() {
    let (mut m, a, _) = two_walls();
    let s = sys("omniclass");
    assert_eq!(m.check_code("OmniClass", "21-02").unwrap(), "21-02", "form only while no table is loaded");
    assert_eq!(invalid(m.check_code("OmniClass", "abc").unwrap_err()), "cls.err.bad_code");
    m.set_class_table(s, &parse_csv(s, "Code,Title
21-02 10,Walls").unwrap()).unwrap();
    assert_eq!(m.class_table(s).unwrap().unwrap()[0].title, "Walls");
    let e = m.classify("OmniClass", Some("21-02"), &rows(&m, &[a], false)).unwrap_err();
    assert_eq!(invalid(e), "cls.err.not_in_table");
    m.classify("OmniClass", Some("21-02 10"), &rows(&m, &[a], false)).unwrap();
    // a system the app does not know is free text
    assert_eq!(m.check_code("MasterFormat", " 04 20 00 ").unwrap(), "04 20 00");
}

#[test]
fn clearing_and_refusals() {
    let (mut m, a, _) = two_walls();
    assert_eq!(invalid(m.classify_plan("cci", Some("AB10"), &[]).unwrap_err()), "cls.err.nothing");
    assert_eq!(invalid(m.classify_plan(" ", Some("AB10"), &rows(&m, &[a], false)).unwrap_err()), "cls.err.no_system");
    assert!(m.classify_plan("cci", None, &rows(&m, &[a], false)).unwrap().edits.is_empty(), "nothing to clear");
    m.classify("cci", Some("AB10"), &rows(&m, &[a], false)).unwrap();
    m.classify("cci", None, &rows(&m, &[a], false)).unwrap();
    assert!(m.codes_of("wall", a).unwrap().is_empty());
    assert!(m.class_rows(&[("nothing".into(), 7)], false).unwrap().is_empty());
}
