// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Formula, default value, tooltip and the types angle, material, reference.

use super::ext::{value, value_in};
use super::*;
use crate::{LayerSpec, WallSpec};

struct Fx {
    m: Model,
    w: [i64; 2],
    t: i64,
}

fn fx_at(path: &str) -> Fx {
    let mut m = Model::open(path).unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let mut wall = |y: f64| {
        let s = WallSpec { a: (0.0, y), b: (5.0, y), level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&s).unwrap()
    };
    let w = [wall(0.0), wall(9.0)];
    Fx { m, w, t }
}

fn fx() -> Fx {
    fx_at(":memory:")
}

fn spec(name: &str, ptype: ParamType) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        ptype,
        per_type: false,
        unit: String::new(),
        group: String::new(),
        guid: None,
        categories: vec!["wall".into()],
    }
}

fn formula(f: &str) -> ParamExt {
    ParamExt { formula: Some(f.into()), ..Default::default() }
}

impl Fx {
    fn add(&mut self, name: &str, t: ParamType) -> i64 {
        self.m.add_param(&spec(name, t)).unwrap()
    }
    fn put(&mut self, p: i64, kind: &str, id: i64, v: PVal) -> Result<(), Error> {
        self.m.set_param_values(&[ParamSet { param: p, kind: kind.into(), id, value: Some(v) }])
    }
    fn get(&self, p: i64) -> Option<PVal> {
        self.m.param_value(p, "wall", self.w[0]).unwrap()
    }
    fn dump(&self) -> Vec<String> {
        let mut out = vec![];
        for t in ["pparam", "pparam_cat", "pparam_val", "material"] {
            let mut st = self.m.db.prepare(&format!("SELECT * FROM {t} ORDER BY rowid")).unwrap();
            let n = st.column_count();
            let rows = st
                .query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>())
                .unwrap();
            out.extend(rows.map(|r| format!("{t} {:?}", r.unwrap())));
        }
        out
    }
    fn reader(&self) -> i64 {
        self.m
            .db
            .query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key='min_reader'", [], |r| r.get(0))
            .unwrap()
    }
}

fn num(v: Option<PVal>) -> f64 {
    v.and_then(|v| v.as_f64()).expect("a number")
}

#[test]
fn a_formula_follows_its_inputs_in_every_reader() {
    let mut f = fx();
    let b = f.add("Width", ParamType::Length);
    let h = f.add("Clear height", ParamType::Length);
    let a = f.m.save_param(None, &spec("Panel", ParamType::Area), &formula("Width * [Clear height] + 0.5m2")).unwrap();
    assert_eq!(f.get(a), None, "no input, no value");
    assert_eq!(f.m.param_fault(a, "wall", f.w[0]).unwrap(), Some(FormulaFault::NoValue("Width".into())));
    let w = f.w[0];
    f.put(b, "wall", w, PVal::Num(2.0)).unwrap();
    f.put(h, "wall", w, PVal::Num(3.0)).unwrap();
    assert!((num(f.get(a)) - 6.5).abs() < 1e-9);
    f.put(b, "wall", w, PVal::Num(4.0)).unwrap();
    assert!((num(f.get(a)) - 12.5).abs() < 1e-9, "read, not stored");
    let all = f.m.param_values(a).unwrap();
    assert_eq!(all.len(), 1, "the second wall has no inputs");
    assert!(all.contains_key(&("wall".to_string(), w)));
    let d = f.m.params().unwrap().into_iter().find(|d| d.id == a).unwrap();
    assert_eq!(f.m.param_value_of(&d, "wall", w).unwrap(), f.get(a));
    // the table a check or a view filter joins
    let sql = format!("SELECT v.value FROM {} v WHERE v.param={a} AND v.kind='wall' AND v.ref={w}", val_table(&f.m.db, a).unwrap());
    let x: f64 = f.m.db.query_row(&sql, [], |r| r.get(0)).unwrap();
    assert!((x - 12.5).abs() < 1e-9);
    let row = f.m.elem_params("wall", w).unwrap().into_iter().find(|r| r.name == "Panel").unwrap();
    assert!(row.formula && !row.editable);
    f.m.undo().unwrap();
    assert!((num(f.get(a)) - 6.5).abs() < 1e-9, "undo of an input");
}

/// `n` more walls, every second with a width of its own; the parameters read by the others.
fn many(n: usize) -> (Fx, Vec<i64>) {
    let mut f = fx();
    let t = f.t;
    let level: i64 = f.m.db.query_row("SELECT min(id) FROM level", [], |r| r.get(0)).unwrap();
    let b = f.add("Width", ParamType::Length);
    let h = f.m.add_param(&ParamSpec { per_type: true, ..spec("Clear", ParamType::Length) }).unwrap();
    f.put(h, "wall_type", t, PVal::Num(3.0)).unwrap();
    for i in 0..n {
        let y = 20.0 + 9.0 * i as f64;
        let s = WallSpec { a: (0.0, y), b: (5.0, y), level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        let w = f.m.add_wall(&s).unwrap();
        if i % 2 == 0 {
            f.put(b, "wall", w, PVal::Num(1.0 + i as f64)).unwrap();
        }
    }
    let area = f.m.save_param(None, &spec("Area", ParamType::Area), &formula("Width * Clear")).unwrap();
    let twice = f.m.save_param(None, &spec("Twice", ParamType::Area), &formula("Area * 2")).unwrap();
    let doors = ParamSpec { categories: vec!["wall".into(), "door".into()], ..spec("Count", ParamType::Int) };
    let count = f.m.save_param(None, &doors, &ParamExt { default: Some(PVal::Int(4)), ..Default::default() }).unwrap();
    let on_type = ParamSpec { per_type: true, ..spec("Clear area", ParamType::Area) };
    let on_type = f.m.save_param(None, &on_type, &formula("Clear * Clear")).unwrap();
    let o = crate::OpeningSpec { kind: "door".into(), along: 1.0, width: 0.8, sill: 0.0, height: 2.0 };
    f.m.add_opening(f.w[0], &o).unwrap();
    let o = crate::OpeningSpec { kind: "window".into(), along: 3.0, width: 0.8, sill: 0.9, height: 1.0 };
    f.m.add_opening(f.w[0], &o).unwrap();
    (f, vec![area, twice, count, on_type])
}

#[test]
fn values_read_together_are_those_read_alone() {
    let (f, ps) = many(6);
    for p in ps {
        let mut alone = HashMap::new();
        for t in ["wall", "opening", "wall_type"] {
            let mut st = f.m.db.prepare(&format!("SELECT id FROM {t}")).unwrap();
            for id in st.query_map([], |r| r.get::<_, i64>(0)).unwrap() {
                let id = id.unwrap();
                // a new book for each row, as a caller without a model has it
                let v = value(&f.m.db, p, t, id).unwrap().unwrap_or(None);
                assert_eq!(value_in(&f.m.book().unwrap(), &f.m.db, p, t, id).unwrap().unwrap_or(None), v);
                if let Some(v) = v {
                    alone.insert((t.to_string(), id), v);
                }
            }
        }
        let d = f.m.params().unwrap().into_iter().find(|d| d.id == p).unwrap();
        // the list names the table the value belongs to: a type, or an instance
        alone.retain(|k, _| (k.0 == "wall_type") == d.spec.per_type);
        assert!(!alone.is_empty());
        assert_eq!(f.m.param_values(p).unwrap(), alone, "{}", d.spec.name);
    }
}

#[test]
fn kept_formulas_follow_every_write() {
    let mut f = fx();
    let b = f.add("Width", ParamType::Length);
    f.put(b, "wall", f.w[0], PVal::Num(2.0)).unwrap();
    let a = f.m.save_param(None, &spec("Side", ParamType::Length), &formula("Width * 2")).unwrap();
    assert!((num(f.get(a)) - 4.0).abs() < 1e-9);
    f.m.save_param(Some(a), &spec("Side", ParamType::Length), &formula("Width * 3")).unwrap();
    assert!((num(f.get(a)) - 6.0).abs() < 1e-9);
    f.m.undo().unwrap();
    assert!((num(f.get(a)) - 4.0).abs() < 1e-9);
    f.m.db.execute_batch("BEGIN").unwrap();
    f.m.db.execute("UPDATE pparam SET formula='Width * 5' WHERE id=?1", [a]).unwrap();
    assert!((num(f.get(a)) - 10.0).abs() < 1e-9, "inside a transaction");
    f.m.db.execute_batch("ROLLBACK").unwrap();
    assert!((num(f.get(a)) - 4.0).abs() < 1e-9, "after its rollback");
}

#[cfg(feature = "sql-count")]
#[test]
fn a_formula_takes_the_same_statements_however_many_walls() {
    let taken = |n: usize| {
        let (mut f, ps) = many(n);
        f.m.param_values(ps[1]).unwrap();
        f.m.count_sql().unwrap();
        crate::sql_count::take();
        assert!(!f.m.param_values(ps[1]).unwrap().is_empty());
        let all = crate::sql_count::take().statements;
        f.get(ps[1]);
        crate::sql_count::take();
        f.get(ps[1]);
        (all, crate::sql_count::take().rows)
    };
    let few = taken(2);
    assert!(few.0 > 0);
    assert_eq!(taken(20), few);
}

#[test]
fn a_book_is_shared_only_while_every_definition_is_the_same() {
    use std::sync::Arc;
    let mut f = fx();
    let b = f.add("Width", ParamType::Length);
    let a = f.m.save_param(None, &spec("Side", ParamType::Length), &formula("Width * 2")).unwrap();
    f.put(b, "wall", f.w[0], PVal::Num(2.0)).unwrap();
    let db = &f.m.db;
    db.execute_batch("BEGIN").unwrap();
    let mut last = Book::shared(db).unwrap();
    db.execute("UPDATE pparam_val SET value=3.0", []).unwrap();
    assert!(Arc::ptr_eq(&last, &Book::shared(db).unwrap()), "a value is no definition");
    let slot = (a, "wall".to_string(), f.w[0]);
    assert_eq!(derived(db, a, "wall", f.w[0]).unwrap(), Some(Value::Real(6.0)));
    assert_eq!(settled_sql(db, &slot, &Value::Real(6.0)).unwrap(), Some(true));
    for sql in [
        "UPDATE pparam SET formula='Width * 5' WHERE name='Side'",
        "UPDATE pparam SET dflt=1.5 WHERE name='Width'",
        "UPDATE pparam SET ptype='number' WHERE name='Width'",
        "UPDATE pparam SET per_type=1 WHERE name='Width'",
        "UPDATE pparam SET name='Breadth' WHERE name='Width'",
        "UPDATE pparam_cat SET dflt='1' WHERE param=(SELECT id FROM pparam WHERE name='Breadth')",
        "UPDATE pparam_cat SET category='room' WHERE param=(SELECT id FROM pparam WHERE name='Breadth')",
        "INSERT INTO pparam_cat(param, category) SELECT id, 'slab' FROM pparam WHERE name='Side'",
        "DELETE FROM pparam WHERE name='Breadth'",
    ] {
        assert!(db.execute(sql, []).unwrap() > 0, "{sql}");
        let now = Book::shared(db).unwrap();
        assert!(!Arc::ptr_eq(&last, &now), "{sql}");
        assert!(Arc::ptr_eq(&now, &Book::shared(db).unwrap()), "{sql}");
        last = now;
    }
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(derived(db, a, "wall", f.w[0]).unwrap(), Some(Value::Real(4.0)));
}

#[cfg(feature = "sql-count")]
#[test]
fn a_cell_written_back_does_not_read_the_definitions_again() {
    // rows read for ten more cells
    let more = |others: usize| {
        let (mut f, ps) = many(24);
        for i in 0..others {
            f.add(&format!("Other {i}"), ParamType::Text);
        }
        let mut sets: Vec<ParamSet> = f
            .m
            .param_values(ps[1])
            .unwrap()
            .into_iter()
            .map(|((kind, id), v)| ParamSet { param: ps[1], kind, id, value: Some(v) })
            .collect();
        sets.sort_by_key(|s| s.id);
        assert!(sets.len() >= 12);
        f.m.count_sql().unwrap();
        let mut taken = |n: usize| {
            crate::sql_count::take();
            f.m.set_param_values(&sets[..n]).unwrap();
            crate::sql_count::take().rows
        };
        taken(1);
        let few = taken(2);
        taken(12) - few
    };
    assert_eq!(more(0), more(40));
}

#[test]
fn a_computed_value_cannot_be_typed_but_the_same_one_passes() {
    let mut f = fx();
    let b = f.add("B", ParamType::Length);
    let a = f.m.save_param(None, &spec("A", ParamType::Length), &formula("B * 2")).unwrap();
    let w = f.w[0];
    f.put(b, "wall", w, PVal::Num(1.0 / 3.0)).unwrap();
    f.put(a, "wall", w, PVal::Num(0.666_667)).unwrap();
    let e = f.put(a, "wall", w, PVal::Num(0.7)).unwrap_err().to_string();
    assert!(e.contains("computed by a formula"), "{e}");
    assert_eq!(f.m.db.query_row("SELECT count(*) FROM pparam_val WHERE param=?1", [a], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn circles_unknown_names_and_units_are_named() {
    let mut f = fx();
    let b = f.add("B", ParamType::Length);
    f.add("T", ParamType::Text);
    let c = f.m.save_param(None, &spec("C", ParamType::Length), &formula("B + 1m")).unwrap();
    let before = f.dump();
    let say = |f: &mut Fx, id: Option<i64>, t: ParamType, name: &str, src: &str| {
        let s = spec(name, t);
        let told = f.m.formula_check(id, &s, src).unwrap().unwrap_err();
        let e = f.m.save_param(id, &s, &formula(src)).unwrap_err().to_string();
        assert!(e.contains(&told.to_string()), "{e} / {told}");
        told
    };
    assert_eq!(
        say(&mut f, Some(b), ParamType::Length, "B", "C / 2"),
        FormulaFault::Cycle(vec!["B".into(), "C".into(), "B".into()])
    );
    assert!(matches!(say(&mut f, Some(b), ParamType::Length, "B", "B + 1m"), FormulaFault::Cycle(_)));
    assert_eq!(say(&mut f, None, ParamType::Length, "N", "Nope * 2"), FormulaFault::Unknown("Nope".into()));
    assert_eq!(say(&mut f, None, ParamType::Length, "N", "T * 2"), FormulaFault::NotNumber("T".into()));
    assert!(matches!(say(&mut f, None, ParamType::Area, "N", "B * 2"), FormulaFault::Unit { .. }));
    assert!(matches!(say(&mut f, None, ParamType::Length, "N", "B + 2"), FormulaFault::Expr(_)));
    assert!(matches!(say(&mut f, None, ParamType::Length, "N", "B - B + 2"), FormulaFault::Expr(_)));
    assert!(matches!(say(&mut f, None, ParamType::Length, "N", "B +"), FormulaFault::Syntax(_)));
    assert_eq!(say(&mut f, None, ParamType::Text, "N", "B"), FormulaFault::NoFormulaType(ParamType::Text));
    assert_eq!(f.dump(), before, "a refused save writes nothing");
    let _ = c;
}

#[test]
fn a_type_formula_reads_types_and_an_instance_one_reads_both() {
    let mut f = fx();
    let ty = f.m.add_param(&ParamSpec { per_type: true, ..spec("Rate", ParamType::Number) }).unwrap();
    let own = f.add("Count", ParamType::Int);
    let s = ParamSpec { per_type: true, ..spec("Bad", ParamType::Number) };
    assert_eq!(f.m.formula_check(None, &s, "Count * 2").unwrap(), Err(FormulaFault::TypeReadsInstance("Count".into())));
    let twice = f.m.save_param(None, &ParamSpec { name: "Twice".into(), ..s }, &formula("Rate * 2")).unwrap();
    let cost = f.m.save_param(None, &spec("Cost", ParamType::Number), &formula("Rate * Count")).unwrap();
    let (w, t) = (f.w[0], f.t);
    f.put(ty, "wall_type", t, PVal::Num(1.5)).unwrap();
    f.put(own, "wall", w, PVal::Int(4)).unwrap();
    assert_eq!(f.m.param_value(twice, "wall_type", t).unwrap(), Some(PVal::Num(3.0)));
    assert_eq!(f.m.param_values(twice).unwrap().len(), 1, "one value per type");
    assert_eq!(f.get(cost), Some(PVal::Num(6.0)));
}

#[test]
fn a_formula_follows_a_new_name_and_holds_what_it_reads() {
    let mut f = fx();
    let b = f.add("B", ParamType::Length);
    let a = f.m.save_param(None, &spec("A", ParamType::Length), &formula("max(B, 100mm) + [B]")).unwrap();
    f.m.edit_param(b, &spec("Door width", ParamType::Length)).unwrap();
    assert_eq!(f.m.param_ext(a).unwrap().formula.as_deref(), Some("max([Door width], 100mm) + [Door width]"));
    assert_eq!(f.m.formula_users(b).unwrap(), ["A"]);
    let e = f.m.delete_param(b).unwrap_err().to_string();
    assert!(e.contains("'A'"), "{e}");
    let e = f.m.edit_param(b, &spec("Door width", ParamType::Text)).unwrap_err().to_string();
    assert!(e.contains("'A'"), "{e}");
    f.m.undo().unwrap();
    assert_eq!(f.m.param_ext(a).unwrap().formula.as_deref(), Some("max(B, 100mm) + [B]"), "one undo for both");
    assert!(f.m.param_by_name("B").unwrap().is_some());
}

#[test]
fn a_default_stands_where_nothing_is_written_and_undo_is_one_step() {
    let mut f = fx();
    let p = f.add("Finish", ParamType::Text);
    let w = f.w[0];
    f.put(p, "wall", w, PVal::Text("own".into())).unwrap();
    let before = f.dump();
    let x = ParamExt { default: Some(PVal::Text("plain".into())), tooltip: " How it looks ".into(), ..Default::default() };
    f.m.save_param(Some(p), &spec("Surface", ParamType::Text), &x).unwrap();
    assert_eq!(f.get(p), Some(PVal::Text("own".into())));
    assert_eq!(f.m.param_value(p, "wall", f.w[1]).unwrap(), Some(PVal::Text("plain".into())));
    assert_eq!(f.m.param_values(p).unwrap().len(), 2);
    assert_eq!(f.m.param_ext(p).unwrap().tooltip, "How it looks");
    assert!(f.m.param_is_own(p, "wall", w).unwrap() && !f.m.param_is_own(p, "wall", f.w[1]).unwrap());
    f.m.undo().unwrap();
    assert_eq!(f.dump(), before, "name, default and tooltip in one step");
    // the default written back is not a value of its own
    f.m.save_param(Some(p), &spec("Surface", ParamType::Text), &x).unwrap();
    let other = f.w[1];
    f.put(p, "wall", other, PVal::Text("plain".into())).unwrap();
    assert!(!f.m.param_is_own(p, "wall", other).unwrap());
}

#[test]
fn a_formula_takes_typed_values_and_undo_gives_them_back() {
    let mut f = fx();
    let b = f.add("B", ParamType::Length);
    let a = f.add("A", ParamType::Length);
    let w = f.w[0];
    f.put(b, "wall", w, PVal::Num(2.0)).unwrap();
    f.put(a, "wall", w, PVal::Num(9.0)).unwrap();
    let before = f.dump();
    f.m.save_param(Some(a), &spec("A", ParamType::Length), &formula("B / 2")).unwrap();
    assert_eq!(f.get(a), Some(PVal::Num(1.0)));
    f.m.undo().unwrap();
    assert_eq!(f.dump(), before);
    assert_eq!(f.get(a), Some(PVal::Num(9.0)));
    let x = ParamExt { default: Some(PVal::Num(1.0)), ..formula("B / 2") };
    assert!(f.m.save_param(Some(a), &spec("A", ParamType::Length), &x).is_err(), "formula or default");
}

#[test]
fn angles_are_degrees_outside_and_radians_inside_a_formula() {
    let mut f = fx();
    let g = f.add("Tilt", ParamType::Angle);
    let half = f.m.save_param(None, &spec("Half", ParamType::Angle), &formula("Tilt / 2 + 10deg")).unwrap();
    let rise = f.m.save_param(None, &spec("Rise", ParamType::Length), &formula("2m * sin(Tilt)")).unwrap();
    let w = f.w[0];
    f.put(g, "wall", w, PVal::Num(30.0)).unwrap();
    assert_eq!(f.get(g), Some(PVal::Num(30.0)));
    assert!((num(f.get(half)) - 25.0).abs() < 1e-9);
    assert!((num(f.get(rise)) - 1.0).abs() < 1e-9);
}

#[test]
fn a_material_parameter_names_a_material_and_follows_it() {
    let mut f = fx();
    let p = f.add("Core", ParamType::Material);
    let w = f.w[0];
    assert!(f.put(p, "wall", w, PVal::Text("no such thing".into())).is_err());
    f.put(p, "wall", w, PVal::Text("brick".into())).unwrap();
    let mut s = f.m.materials().unwrap().into_iter().find(|m| m.spec.name == "brick").unwrap().spec;
    s.name = "clinker".into();
    f.m.set_material("brick", &s).unwrap();
    assert_eq!(f.get(p), Some(PVal::Text("clinker".into())));
    f.m.undo().unwrap();
    assert_eq!(f.get(p), Some(PVal::Text("brick".into())));
}

#[test]
fn a_shared_file_and_plain_parameters_are_as_before_and_new_parts_raise_the_reader() {
    let dir = std::env::temp_dir().join(format!("ddc_param_ext_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.ddcm");
    let path = path.to_str().unwrap();
    let mut f = fx_at(path);
    let p = f.add("Mark", ParamType::Text);
    let w = f.w[0];
    f.put(p, "wall", w, PVal::Text("W1".into())).unwrap();
    let (rows, reader) = (f.dump(), f.reader());
    assert!(reader < EXT_READER, "a plain parameter opens in older builds");
    // the file of an older build: no such columns, no such triggers
    f.m.db
        .execute_batch(
            "DROP TRIGGER pparam_ext_new; DROP TRIGGER pparam_ext_set;
             DROP TRIGGER pparam_cat_ext_new; DROP TRIGGER pparam_cat_ext_set; ALTER TABLE pparam_cat DROP COLUMN dflt;
             ALTER TABLE pparam DROP COLUMN formula;
             ALTER TABLE pparam DROP COLUMN dflt; ALTER TABLE pparam DROP COLUMN tip;
             ALTER TABLE pparam DROP COLUMN pset;
             UPDATE meta SET value=66 WHERE key='schema_version'",
        )
        .unwrap();
    drop(f);
    let mut f = Fx { m: Model::open(path).unwrap(), w: [w, w], t: 0 };
    assert_eq!(f.dump(), rows, "values and definitions are untouched");
    assert_eq!(f.reader(), reader);
    f.m.save_param(Some(p), &spec("Mark", ParamType::Text), &ParamExt { tooltip: "x".into(), ..Default::default() }).unwrap();
    assert_eq!(f.reader(), reader, "a tooltip alone asks for nothing");
    f.m.save_param(None, &spec("N", ParamType::Number), &formula("2 * 3")).unwrap();
    assert_eq!(f.reader(), EXT_READER);
    drop(f);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_chosen_property_set_holds_for_the_whole_group_in_one_step() {
    let mut f = fx();
    let grouped = |n: &str| ParamSpec { group: "Fire".into(), ..spec(n, ParamType::Text) };
    let a = f.m.add_param(&grouped("A")).unwrap();
    let b = f.m.add_param(&grouped("B")).unwrap();
    let c = f.add("C", ParamType::Text);
    let set = |f: &Fx, p: i64| {
        let d = f.m.params().unwrap().into_iter().find(|d| d.id == p).unwrap();
        f.m.param_set_name(&d).unwrap()
    };
    assert_eq!([set(&f, a), set(&f, b), set(&f, c)], ["Fire", "Fire", DEFAULT_SET]);
    let before = f.dump();
    let to = |s: &str| ParamExt { pset: Some(s.into()), ..Default::default() };
    f.m.save_param(Some(a), &grouped("A"), &to(" Pset_WallCommon ")).unwrap();
    assert_eq!([set(&f, a), set(&f, b), set(&f, c)], ["Pset_WallCommon", "Pset_WallCommon", DEFAULT_SET]);
    let after = f.dump();
    f.m.undo().unwrap();
    assert_eq!(f.dump(), before);
    f.m.save_param(Some(a), &grouped("A"), &to("Pset_WallCommon")).unwrap();
    assert_eq!(f.dump(), after);
    // a parameter that joins the group goes along, one that leaves it does not
    let d = f.m.add_param(&grouped("D")).unwrap();
    assert_eq!(set(&f, d), "Pset_WallCommon");
    f.m.edit_param(d, &spec("D", ParamType::Text)).unwrap();
    assert_eq!(set(&f, d), DEFAULT_SET);
    // nothing said about the set leaves it
    f.m.save_param(Some(a), &grouped("A"), &ParamExt::default()).unwrap();
    assert_eq!(set(&f, a), "Pset_WallCommon");
    f.m.save_param(Some(b), &grouped("B"), &to("")).unwrap();
    assert_eq!([set(&f, a), set(&f, b)], ["Fire", "Fire"]);
    assert!(f.m.save_param(Some(a), &grouped("A"), &to("DDC_Depth")).is_err(), "a set of the program");
    assert!(f.m.save_param(Some(a), &grouped("A"), &to(&"x".repeat(256))).is_err());
}

#[test]
fn a_join_over_computed_values_is_indexed_by_element() {
    let mut f = fx();
    let x = ParamExt { default: Some(PVal::Num(1.0)), ..Default::default() };
    let a = f.m.save_param(None, &spec("A", ParamType::Length), &x).unwrap();
    let sql = format!(
        "EXPLAIN QUERY PLAN SELECT t.id FROM wall t LEFT JOIN {} v ON v.param={a} AND v.kind='wall' AND v.ref=t.id WHERE v.value IS NULL",
        val_table(&f.m.db, a).unwrap()
    );
    let mut st = f.m.db.prepare(&sql).unwrap();
    let plan: Vec<String> = st.query_map([], |r| r.get(3)).unwrap().map(Result::unwrap).collect();
    assert!(plan.iter().any(|l| l.starts_with("SEARCH v") && l.contains("ref=?")), "{plan:?}");
}

#[test]
fn names_a_formula_cannot_tell_apart_are_refused_by_name() {
    let mut f = fx();
    let b = f.add("Door width", ParamType::Length);
    let a = f.m.save_param(None, &spec("A", ParamType::Length), &formula("[Door width] * 2")).unwrap();
    f.put(b, "wall", f.w[0], PVal::Num(1.0)).unwrap();
    assert!((num(f.get(a)) - 2.0).abs() < 1e-9);
    let twin = f.add("Door_width", ParamType::Length);
    let two = FormulaFault::Ambiguous("Door width".into(), "Door_width".into());
    let got = f.m.formula_check(Some(a), &spec("A", ParamType::Length), "Door_width * 3").unwrap();
    assert!(matches!(&got, Err(FormulaFault::Ambiguous(..))), "{got:?} not {two}");
    assert_eq!(f.get(a), None, "no value instead of a wrong one");
    // the other one gets a new name: the formula still means the first
    f.m.edit_param(twin, &spec("Leaf", ParamType::Length)).unwrap();
    assert_eq!(f.m.param_ext(a).unwrap().formula.as_deref(), Some("[Door width] * 2"));
    assert!((num(f.get(a)) - 2.0).abs() < 1e-9);
}
