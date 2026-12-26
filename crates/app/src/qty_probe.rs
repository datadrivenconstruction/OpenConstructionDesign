// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, never merged: quantities of sample projects as one table.

use ddc_model::{LayerSpec, Model};
use std::fmt::Write;

fn table(out: &mut String, name: &str, m: &Model) {
    for t in m.material_totals(None).unwrap() {
        writeln!(out, "QTY|{name}|material|L{} {}|{:.6}|{:.6}", t.level, t.material, t.volume, t.area).unwrap();
    }
    for (what, sql) in [
        ("wall", "SELECT wall, pos, material, volume, plan_area FROM wall_qty ORDER BY 1,2"),
        ("roof", "SELECT roof, pos, material, volume, area FROM roof_qty ORDER BY 1,2"),
    ] {
        let mut st = m.sql().prepare(sql).unwrap();
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?)))
            .unwrap();
        for (id, pos, material, v, a) in rows.map(Result::unwrap) {
            writeln!(out, "QTY|{name}|{what}|{id}.{pos} {material}|{v:.6}|{a:.6}").unwrap();
        }
    }
}

fn edited(m: &mut Model, layers: Option<&[(&str, f64)]>) {
    let ids: Vec<i64> = m.sql().prepare("SELECT id FROM roof").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert!(!ids.is_empty());
    let new = layers.map(|l| {
        let l: Vec<LayerSpec> = l.iter().map(|(n, t)| LayerSpec { material: (*n).into(), thickness: *t }).collect();
        m.add_slab_type("Probe roof", &l).unwrap()
    });
    for id in ids {
        let mut s = m.roof(id).unwrap();
        s.slab_type = new.unwrap_or(s.slab_type);
        s.offset += 0.01;
        m.update_roof(id, &s).unwrap();
        s.offset -= 0.01;
        m.update_roof(id, &s).unwrap();
    }
}

#[test]
fn qty_probe_table() {
    let mut out = String::new();
    let tiled: &[(&str, f64)] = &[("tile", 0.05), ("insulation", 0.2), ("gypsum", 0.0125)];
    let house = || crate::help::sample::build_in(ddc_ui::i18n::Lang::En).unwrap();
    let file = || {
        let mut m = Model::open(":memory:").unwrap();
        ddc_io::ifc::import_ifc(&mut m, include_bytes!("../../io/tests/data/ifc_samples/gable_house_2_1_1.ifc")).unwrap();
        m
    };
    for (name, make) in [("sample", &house as &dyn Fn() -> Model), ("file", &file as &dyn Fn() -> Model)] {
        let mut m = make();
        table(&mut out, &format!("{name} opened"), &m);
        edited(&mut m, None);
        table(&mut out, &format!("{name} roof edited"), &m);
        edited(&mut m, Some(tiled));
        table(&mut out, &format!("{name} tiled roof"), &m);
    }
    panic!("table\n{out}");
}
