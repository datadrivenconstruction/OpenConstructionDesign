// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe: a file made by the released 1.6.1 command line program, opened here.

use ddc_model::wall_types::{Align, LayerFn};
use ddc_model::{Model, WallSpec};

const NAME: &str = "Exterior 380";

fn id_of(m: &Model) -> i64 {
    m.sql().query_row("SELECT id FROM wall_type WHERE name=?1", [NAME], |r| r.get(0)).unwrap()
}

fn marks(m: &Model, tag: &str) -> Vec<(String, LayerFn, bool)> {
    let v: Vec<_> = m.wall_type_layers_full(id_of(m)).unwrap().into_iter().map(|l| (l.material, l.function, l.guessed)).collect();
    println!("OLD {tag} {v:?}");
    v
}

fn column(m: &Model) -> i64 {
    m.sql().query_row("SELECT count(*) FROM pragma_table_info('wall_layer_flag') WHERE name='function_guess'", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_file_of_1_6_1_opens_and_saves_with_the_same_roles() {
    let path = std::env::var("OLD_FILE").unwrap();
    let mut m = Model::open(&path).unwrap();
    let raw: i64 = m.sql().query_row("SELECT count(*) FROM wall_layer_flag WHERE wtype=?1 AND function IS NOT NULL", [id_of(&m)], |r| r.get(0)).unwrap();
    println!("OLD roles stored in the file {raw}");
    let first = marks(&m, "opened");
    assert_eq!(column(&m), 0, "opening writes no column");
    assert_eq!(raw as usize, first.len());
    assert!(first.iter().any(|l| l.0 == "brick" && l.1 == LayerFn::Membrane && !l.2));
    assert!(first.iter().filter(|l| l.1 != LayerFn::Membrane).all(|l| l.2));
    let flags = m.wall_layer_flags(id_of(&m)).unwrap();
    let same = m.wall_type_layers_full(id_of(&m)).unwrap();
    let t = id_of(&m);
    m.edit_wall_type(t, NAME, &same, Align::Core).unwrap();
    assert_eq!(marks(&m, "saved"), first);
    assert_eq!(m.wall_layer_flags(t).unwrap(), flags);
    drop(m);
    let mut m = Model::open(&path).unwrap();
    assert_eq!(marks(&m, "reopened"), first);
    m.undo().unwrap();
    assert_eq!(marks(&m, "undone"), first);
    let level: i64 = m.sql().query_row("SELECT id FROM level LIMIT 1", [], |r| r.get(0)).unwrap();
    m.add_wall(&WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None }).unwrap();
    for (_, r) in ddc_io::takeoff::collect_layers(&mut m).unwrap() {
        println!("OLD export {} {:?} {:?}", r.material, r.function, r.function_source);
    }
}
