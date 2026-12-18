// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Size tables: reading by key, refusals, the statement text, editing with undo, CSV, types.

use super::doc::FamDoc;
use super::table::{self, Import, Mode, Table};
use super::{catalog, ddcf, Family, Kind, Lod, Value};

const SIZES: &str = "table Sizes cols(key DN length mm, D length mm, N int, Article text) rows(\n\
50, 165, 4, \"A-50\";\n\
80, 200, 8, \"A-80 (long) #2\";\n\
100, , 8, \"\")";

fn plate(table: &str, rest: &str) -> String {
    format!("family Plate\ncategory generic\nhost none\n{table}\nparam DN length type 50mm\n{rest}\nextrude Body rect(0mm, 0mm, DN, DN) z(0mm, 10mm)\n")
}

/// Value of parameter `name` with `DN` set to `dn`, or the refusal.
fn read(formula: &str, kind: &str, dn: f64) -> Result<f64, String> {
    let f = Family::parse(&plate(SIZES, &format!("param X {kind} type = {formula}"))).map_err(|e| e.to_string())?;
    let r = f.resolve(&[("DN".into(), Value::Num(dn / 1000.0))], &[]).map_err(|e| e.to_string())?;
    Ok(r.num("X").unwrap())
}

#[test]
fn a_key_is_read_exactly_nearest_or_between() {
    let mm = |f: &str, dn: f64| read(f, "length", dn).map(|v| (v * 1e7).round() / 1e4);
    assert_eq!(mm("lookup(Sizes, D, DN)", 80.0), Ok(200.0));
    assert_eq!(mm("lookup_lower(Sizes, D, DN)", 79.0), Ok(165.0));
    assert_eq!(mm("lookup_lower(Sizes, D, DN)", 80.0), Ok(200.0));
    assert_eq!(mm("lookup_upper(Sizes, D, DN)", 51.0), Ok(200.0));
    assert_eq!(mm("lookup_linear(Sizes, D, DN)", 65.0), Ok(182.5));
    // inside a formula, and with a computed key
    assert_eq!(mm("lookup(Sizes, D, DN + 30mm) / 2 + 1mm", 50.0), Ok(101.0));
    assert_eq!(read("lookup(Sizes, N, DN)", "int", 80.0), Ok(8.0));
}

#[test]
fn a_refusal_names_the_table_the_key_and_its_neighbours() {
    let miss = |f: &str, dn: f64| read(f, "length", dn).unwrap_err();
    let m = miss("lookup(Sizes, D, DN)", 65.0);
    assert!(m.contains("table Sizes has no row DN = 65 mm; the nearest are 50 mm and 80 mm"), "{m}");
    let m = miss("lookup_lower(Sizes, D, DN)", 40.0);
    assert!(m.contains("the smallest is 50 mm"), "{m}");
    let m = miss("lookup_upper(Sizes, D, DN)", 400.0);
    assert!(m.contains("the largest is 100 mm"), "{m}");
    let m = miss("lookup(Sizes, D, DN)", 100.0);
    assert!(m.contains("table Sizes: D is empty for DN = 100 mm"), "{m}");
    for (f, want) in [
        ("lookup(Other, D, DN)", "no table 'Other'; tables: Sizes"),
        ("lookup(Sizes, Q, DN)", "no column 'Q'; columns: DN, D, N, Article"),
        ("lookup(Sizes, D)", "needs 1 key(s): DN; got 0"),
        ("lookup(Sizes, Article, DN)", "holds texts"),
        ("lookup(Sizes, D, 50)", "the key DN is a length, got number"),
    ] {
        let m = miss(f, 50.0);
        assert!(m.contains(want), "{f}: {m}");
    }
    // a table is read by parameters, not inside a body
    let body = plate(SIZES, "extrude Two rect(0mm, 0mm, lookup(Sizes, D, DN), 1mm) z(0mm, 1mm)");
    let m = Family::parse(&body).unwrap_err().to_string();
    assert!(m.contains("formula of a parameter"), "{m}");
}

#[test]
fn several_keys_and_text_keys() {
    let t = "table Walls cols(key Series text, key DN length mm, T length mm, Use text) rows(\
             \"light\", 50, 2, \"water\"; \"light\", 100, 3, \"water\"; \"heavy\", 50, 5, \"steam\")";
    let rest = "param Series text type \"light\"\nparam T length type = lookup_upper(Walls, T, Series, DN)\n\
                param Use text type = if(DN > 1m, \"none\", lookup(Walls, Use, \"heavy\", 50mm))";
    let f = Family::parse(&plate(t, rest)).unwrap();
    let at = |s: &str, dn: f64| {
        let v = [("Series".to_string(), Value::Text(s.into())), ("DN".to_string(), Value::Num(dn))];
        f.resolve(&v, &[]).map(|r| (r.num("T").unwrap(), r.texts["Use"].clone())).map_err(|e| e.to_string())
    };
    assert_eq!(at("light", 0.08), Ok((0.003, "steam".into())));
    assert_eq!(at("heavy", 0.05), Ok((0.005, "steam".into())));
    let m = at("medium", 0.05).unwrap_err();
    assert!(m.contains("no row for this Series; it has \"heavy\", \"light\""), "{m}");
    let m = at("heavy", 0.08).unwrap_err();
    assert!(m.contains("no row DN = 80 mm for Series = \"heavy\"; the largest is 50 mm"), "{m}");
}

#[test]
fn a_broken_table_is_refused_with_its_row() {
    let bad = |t: &str| Family::parse(&plate(t, "")).unwrap_err().to_string();
    for (t, want) in [
        ("table T cols(key DN length mm, D length mm) rows(50, 1; 50, 2)", "rows 1 and 2 have the same key DN = 50 mm"),
        ("table T cols(key DN length mm, D length mm) rows(50, 1; 60)", "row 2: 1 cells for 2 columns"),
        ("table T cols(key DN length mm, D length mm) rows(50, x)", "row 1: D: 'x' is not a number"),
        ("table T cols(DN length mm) rows(50)", "mark at least one column as key"),
        ("table T cols(key DN length) rows(50)", "give the unit of the length"),
        ("table T cols(key DN length mm, A text) rows(50, b)", "put the text in quotes"),
        ("table T cols(key DN length mm, D length mm) rows(, 1)", "row 1: the key DN is empty"),
    ] {
        let m = bad(t);
        assert!(m.contains(want), "{t}: {m}");
    }
}

#[test]
fn the_text_reads_back_and_formats_to_itself() {
    let f = Family::parse(&plate(SIZES, "")).unwrap();
    let t = f.tables[0].clone();
    assert_eq!((t.rows(), t.cell(1, 3).as_str(), t.cell(2, 1).as_str()), (3, "A-80 (long) #2", ""));
    let again = Family::parse(&plate(&t.to_text(), "")).unwrap();
    assert_eq!(again.tables, f.tables);
    let once = ddcf::fmt(&plate(SIZES, "param D length type = lookup(Sizes, D, DN)")).unwrap();
    assert_eq!(ddcf::fmt(&once).unwrap(), once);
    assert_eq!(Family::parse(&once).unwrap().tables, f.tables);
    assert!(once.contains("\n80, 200, 8, \"A-80 (long) #2\";\n"), "{once}");
    assert!(t.to_text().contains("\n80, 200, 8, \"A-80 %28long%29 %232\";\n"));
}

fn import(csv: &str, keys: &[&str]) -> Result<(Table, usize), String> {
    let sheet = catalog::read_sheet(csv).map_err(|e| e.to_string())?;
    let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
    let num = catalog::plain_num(&sheet);
    let kind = |n: &str| (n == "L").then_some(Kind::Length);
    table::import(&sheet, &Import { name: "Sizes", keys: &keys, length: "mm", num: &num, kind: &kind })
        .map(|(t, w)| (t, w.len()))
        .map_err(|e| e.to_string())
}

#[test]
fn csv_goes_in_and_out() {
    let (t, warned) = import("DN (mm),Wall size (in),L,N,Angle,Note\n50,0.5,300,4,45deg,=a\n80,1,,8,90deg,\"b, c\"\n", &[]).unwrap();
    assert_eq!(warned, 1, "L names no unit: project units are assumed");
    let kinds: Vec<Kind> = t.cols.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [Kind::Length, Kind::Length, Kind::Length, Kind::Number, Kind::Angle, Kind::Text]);
    assert_eq!(t.cols[1].title(), "Wall_size (in)");
    assert_eq!(t.value(0, 1), Some(Value::Num(0.5 * 0.0254)));
    let (again, _) = import(&t.csv(), &["DN"]).unwrap();
    assert_eq!(again, t);
    // a range pasted from a spreadsheet: tabs, a decimal comma, an empty column at the right
    let (t, _) = import("DN (mm)\tPN\tD (mm)\t\n50\t10\t165,5\t\n50\t16\t170\t\n", &["DN", "PN"]).unwrap();
    assert_eq!((t.rows(), t.keys().count(), t.cell(0, 2).as_str()), (2, 2, "165.5"));
    let m = import("DN (mm),D (mm)\n50,1\nx,2\n", &[]).unwrap_err();
    assert!(m.contains('3') && m.contains("'x' is not a number"), "{m}");
    let m = import("DN (mm),D (mm)\n50,1\n", &["PN"]).unwrap_err();
    assert!(m.contains("no key column PN; columns: DN, D"), "{m}");
}

#[test]
fn rows_become_types_and_columns_parameters_in_single_undo_steps() {
    let mut d = FamDoc::new(plate("param D length type 7mm\ntype \"Old\" DN=50mm, D=9mm", ""));
    let start = d.text().to_string();
    let (t, _) = import("DN (mm),D (mm),Note\n50,165,a\n80,200,b\n", &[]).unwrap();
    d.set_table(&t).unwrap();
    d.link_table(&d.family().unwrap(), &t, Mode::Exact).unwrap();
    let f = d.family().unwrap();
    assert!(f.param("D").unwrap().formula.is_some() && f.ext.has_text_formula("Note"));
    assert_eq!(f.type_values("Old").unwrap().len(), 1, "D comes from the table now");
    let types = table::types_from_rows(&f, &f.tables[0], Some("DN {DN}, {Note}")).unwrap();
    assert_eq!(types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["DN 50, a", "DN 80, b"]);
    d.set_types(&f, &types).unwrap();
    let f = d.family().unwrap();
    let r = f.resolve(f.type_values("DN 80, b").unwrap(), &[]).unwrap();
    assert!((r.num("D").unwrap() - 0.2).abs() < 1e-12);
    // a row edited, a row removed, then everything undone
    d.set_table(&t.with_row(Some(1), &["80".into(), "210".into(), "b".into()]).unwrap()).unwrap();
    assert_eq!(d.family().unwrap().tables[0].cell(1, 1), "210");
    d.set_table(&t.without_row(0).unwrap()).unwrap();
    assert_eq!(d.family().unwrap().tables[0].rows(), 1);
    for _ in 0..5 {
        assert!(d.undo());
    }
    assert_eq!(d.text(), start);
}

/// A family with the old nested-if column gives the same values and text as before, and a
/// parameter may share its name with a table function.
#[test]
fn families_without_tables_stay_as_they_are() {
    let src = plate("param lookup number type 2", "param D length type = if(DN <= 50mm, 165mm, if(DN <= 80mm, 200mm, 220mm)) * lookup / 2");
    let f = Family::parse(&src).unwrap();
    for (dn, want) in [(0.04, 0.165), (0.05, 0.165), (0.06, 0.2), (0.3, 0.22)] {
        let r = f.resolve(&[("DN".into(), Value::Num(dn))], &[]).unwrap();
        assert!((r.num("D").unwrap() - want).abs() < 1e-12);
        f.build(&r, Lod::Medium).unwrap();
    }
    assert!(f.tables.is_empty() && !ddcf::fmt(&src).unwrap().contains("table"));
}
