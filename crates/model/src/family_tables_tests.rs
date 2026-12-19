// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Catalogues given to `define_family` as one CSV, and what a long table costs in a project.

use std::io::Write;

use ddc_geom::component::{Family, Lod, Value};
use serde_json::{json, Value as J};
use web_time::Instant;

use crate::family_compose::prepare;
use crate::{CompSpec, Model};

fn coupling(table: J) -> J {
    json!({"name": "Coupling", "category": "generic", "unit": "mm", "tables": [table],
        "params": [{"name": "Gap", "type": "length", "default": 2}],
        "forms": [{"name": "Body", "extrude": {"circle": [0, 0, "D / 2"]}, "z": [0, "L + Gap"]}]})
}

fn stored(def: &J) -> (Model, i64) {
    let p = prepare(def);
    assert!(p.ok(), "{}", p.problems_text());
    let mut m = Model::open(":memory:").unwrap();
    let id = m.define_family_json(&p.def.to_string()).unwrap().unwrap().0;
    (m, id)
}

fn value(f: &Family, ty: &str, p: &str) -> f64 {
    f.resolve(f.type_values(ty).unwrap(), &[]).unwrap().num(p).unwrap()
}

#[test]
fn one_csv_gives_parameters_and_all_types_in_one_call() {
    let csv = "DN (mm),D (mm),L (mm),Bolts,Article\n50,165,60,4,A-50\n80,200,75,8,A-80\n100,220,80,8,\n";
    let (m, id) = stored(&coupling(json!({"name": "Sizes", "csv": csv})));
    let f = m.family(id).unwrap();
    assert_eq!(f.types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["DN50", "DN80", "DN100"]);
    assert!((value(&f, "DN80", "D") - 0.2).abs() < 1e-12);
    assert_eq!(value(&f, "DN100", "Bolts"), 8.0);
    let r = f.resolve(f.type_values("DN80").unwrap(), &[]).unwrap();
    assert_eq!(r.texts["Article"], "A-80");
    // a size no row has is refused in words
    let e = f.resolve(&[("DN".into(), Value::Num(0.065))], &[]).unwrap_err().to_string();
    assert!(e.contains("no row DN = 65 mm; the nearest are 50 mm and 80 mm"), "{e}");
}

#[test]
fn keys_match_and_names_follow_the_request() {
    let csv = "dn,pn,D (mm),L (mm)\n50,10,165,60\n50,16,170,62\n80,10,200,75\n";
    let mut def = coupling(json!({"name": "Sizes", "csv": csv, "key": ["DN", "PN"], "match": "upper", "types": "{DN}/{PN}"}));
    def["params"] = json!([{"name": "Gap", "type": "length", "default": 2}, {"name": "DN", "type": "length"},
        {"name": "PN", "type": "number", "default": 16}]);
    let mut wrong = def.clone();
    wrong["tables"][0]["key"] = json!("NPS");
    let m = prepare(&wrong).problems_text();
    assert!(m.contains("no key column NPS; columns: dn, pn, D, L"), "{m}");
    let (m, id) = stored(&def);
    let f = m.family(id).unwrap();
    assert_eq!(f.types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["50/10", "50/16", "80/10"]);
    let r = f.resolve(&[("DN".into(), Value::Num(0.05)), ("PN".into(), Value::Num(12.0))], &[]).unwrap();
    assert!((r.num("D").unwrap() - 0.17).abs() < 1e-12, "the next pressure up");
}

#[test]
fn own_types_stay_and_a_broken_table_is_one_problem() {
    let csv = "DN (mm),D (mm),L (mm)\n50,165,60\n80,200,75\n";
    let mut def = coupling(json!({"name": "Sizes", "csv": csv}));
    def["types"] = json!([{"name": "Small", "values": {"DN": 50}}]);
    let (m, id) = stored(&def);
    assert_eq!(m.family(id).unwrap().types.len(), 1);
    let p = prepare(&coupling(json!({"name": "Sizes", "csv": "DN (mm),D (mm),L (mm)\n50,165,60\n50,x,75\n"})));
    assert_eq!(p.problems.len(), 1, "{}", p.problems_text());
    assert_eq!(p.problems[0].path, "/tables/0/csv");
    assert!(p.problems[0].msg.contains("line 3: D: 'x' is not a number"), "{}", p.problems[0].msg);
}

/// A row joins the type listed beside the table, and types made again in the editor keep the
/// material a person gave one in the project.
#[test]
fn values_beside_the_table_survive_the_types_of_its_rows() {
    let csv = "DN (mm),D (mm),L (mm)\n50,165,60\n80,200,75\n";
    let mut def = coupling(json!({"name": "Sizes", "csv": csv, "types": "DN{DN}"}));
    def["params"].as_array_mut().unwrap().push(json!({"name": "Finish", "type": "material", "default": "Steel"}));
    def["types"] = json!([{"name": "DN80", "values": {"dn": 80, "Finish": "Brass"}}]);
    let (mut m, id) = stored(&def);
    let finish = |m: &Model, ty: &str| {
        let t = m.comp_type_id(id, ty).unwrap().unwrap();
        let f = m.family(id).unwrap();
        f.resolve(&m.comp_type_values(t).unwrap(), &[]).unwrap().texts["Finish"].clone()
    };
    assert_eq!(m.comp_types(id).unwrap().len(), 2);
    assert_eq!((finish(&m, "DN50").as_str(), finish(&m, "DN80").as_str()), ("Steel", "Brass"));
    let small = m.comp_type_id(id, "DN50").unwrap().unwrap();
    let mut own = m.comp_type_values(small).unwrap();
    own.push(("Finish".into(), Value::Text("Copper".into())));
    m.set_comp_type_values(small, &own).unwrap();
    // the editor: a row more, the types again, back into the project
    let mut d = ddc_geom::component::doc::FamDoc::new(m.family_def(id).unwrap());
    let t = d.family().unwrap().tables[0].with_row(None, &["100".into(), "220".into(), "80".into()]).unwrap();
    d.set_table(&t).unwrap();
    let f = d.family().unwrap();
    let again = ddc_geom::component::table::types_from_rows(&f, &t, None).unwrap();
    assert_eq!((again.added, again.changed(), again.same), (1, 0, 2));
    d.set_types(&f, &again.types).unwrap();
    m.load_family_def(d.text(), false).unwrap();
    assert_eq!(m.comp_types(id).unwrap().len(), 3);
    assert_eq!((finish(&m, "DN50").as_str(), finish(&m, "DN80").as_str(), finish(&m, "DN100").as_str()), ("Copper", "Brass", "Steel"));
    m.undo().unwrap();
    assert_eq!(m.comp_types(id).unwrap().len(), 2);
    assert_eq!(finish(&m, "DN50"), "Copper");
}

/// `rows` sizes with a key and 19 value columns.
fn long_csv(rows: usize) -> String {
    let mut s = String::from("DN (mm)");
    for c in 1..20 {
        s += &format!(",C{c} (mm)");
    }
    for r in 1..=rows {
        s += &format!("\n{r}");
        for c in 1..20 {
            s += &format!(",{}", r as f64 + c as f64 * 10.5);
        }
    }
    s
}

struct Cost {
    create: f64,
    open: f64,
    switch: f64,
    rebuild: f64,
    edit: f64,
}

/// Milliseconds of: the tool call, opening the family, one type switch, a rebuild of 200
/// instances after an edit of the family, one edit in the family editor.
fn cost(rows: usize) -> Cost {
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let def = json!({"name": "Long", "category": "generic", "unit": "mm",
        "tables": [{"name": "Sizes", "csv": long_csv(rows)}],
        "forms": [{"name": "Body", "extrude": {"rect": [0, 0, "C1", "C2"]}, "z": [0, "C19"]}]});
    let t = Instant::now();
    let (mut m, id) = stored(&def);
    let create = ms(t);
    let t = Instant::now();
    for _ in 0..10 {
        m.family(id).unwrap();
    }
    let open = ms(t) / 10.0;
    let level = m.add_level("L", 0.0).unwrap();
    let types = m.comp_types(id).unwrap();
    assert_eq!(types.len(), rows);
    let specs: Vec<CompSpec> = (0..200).map(|k| CompSpec::at(level, types[k % rows].0, k as f64, 0.0)).collect();
    let ids = m.add_components(&specs).unwrap();
    let t = Instant::now();
    for k in 0..10 {
        let spec = CompSpec::at(level, types[rows - 1 - k].0, 0.0, 0.0);
        m.update_component(ids[0], &spec).unwrap();
        m.component_built(ids[0], Lod::Medium).unwrap();
    }
    let switch = ms(t) / 10.0;
    let text = m.family_def(id).unwrap();
    let mut d = ddc_geom::component::doc::FamDoc::new(text);
    let t = Instant::now();
    d.set_text(d.text().replace("(0, 0, C1, C2)", "(0, 0, C1, C3)").replace("0mm, 0mm, C1, C2", "0mm, 0mm, C1, C3")).unwrap();
    let edit = ms(t);
    assert!(d.can_undo(), "the body changed");
    let t = Instant::now();
    m.reload_family(id, d.text()).unwrap();
    let rebuild = ms(t);
    Cost { create, open, switch, rebuild, edit }
}

/// 2000 rows of 20 columns against 40 rows of the same table, in milliseconds. The line goes
/// past the test capture, so a run keeps its numbers.
#[test]
fn a_long_table_costs_little() {
    let (short, long) = (cost(40), cost(2000));
    for (n, c) in [(40, &short), (2000, &long)] {
        let _ = writeln!(
            std::io::stderr(),
            "size table {n}x20 ms: create {:.0}, open {:.1}, type switch {:.1}, rebuild of 200 {:.0}, editor edit {:.1}",
            c.create, c.open, c.switch, c.rebuild, c.edit
        );
    }
    // a debug build on a shared runner; the release build is some ten times faster
    assert!(long.open < 1000.0, "open {:.0} ms", long.open);
    assert!(long.switch < 2000.0, "switch {:.0} ms", long.switch);
    assert!(long.edit < 2000.0, "edit {:.0} ms", long.edit);
}
