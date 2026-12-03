// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
//! A function guessed from the material words is shown, but copies and imports of the type do
//! not store it as if a person had chosen it.
use super::*;

fn guessed_type(m: &mut Model, name: &str) -> i64 {
    let raw = [
        LayerSpec { material: "plaster".into(), thickness: 0.01 },
        LayerSpec { material: "concrete".into(), thickness: 0.2 },
        LayerSpec { material: "insulation".into(), thickness: 0.3 },
    ];
    m.add_wall_type(name, &raw).unwrap()
}

/// Rows that say a function was chosen: a stored key or a core flag.
fn chosen(m: &Model, t: i64) -> i64 {
    m.sql()
        .query_row(
            "SELECT count(*) FROM wall_layer_flag WHERE wtype=?1 AND (function IS NOT NULL OR core<>0)",
            [t],
            |r| r.get(0),
        )
        .unwrap_or(0)
}

fn funcs(m: &Model, t: i64) -> Vec<LayerFn> {
    m.wall_type_layers_full(t).unwrap().iter().map(|l| l.function).collect()
}

#[test]
fn duplicate_does_not_store_the_guess() {
    let mut m = Model::open(":memory:").unwrap();
    let t = guessed_type(&mut m, "old");
    let shown = funcs(&m, t);
    assert_eq!(shown, [LayerFn::Finish1, LayerFn::Structure, LayerFn::Insulation]);
    let c = m.duplicate_wall_type(t, "copy").unwrap();
    assert_eq!(chosen(&m, c), 0, "nothing was chosen on the copy");
    assert_eq!(funcs(&m, c), shown, "the copy shows the same guess");
}

#[test]
fn import_does_not_store_the_guess() {
    let p = std::env::temp_dir().join(format!("ddc-guess-{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&p);
    let mut s = Model::open(p.to_str().unwrap()).unwrap();
    let t = guessed_type(&mut s, "old");
    let shown = funcs(&s, t);
    drop(s);
    let pack = read_type_pack(&p).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    guessed_type(&mut m, "other");
    m.import_wall_types(&pack, &[], Conflict::Rename, Align::Core).unwrap();
    let id: i64 = m.sql().query_row("SELECT id FROM wall_type WHERE name='old'", [], |r| r.get(0)).unwrap();
    assert_eq!(chosen(&m, id), 0, "nothing was chosen on the import");
    assert_eq!(funcs(&m, id), shown);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_chosen_function_is_still_stored() {
    let mut m = Model::open(":memory:").unwrap();
    let t = guessed_type(&mut m, "old");
    let mut ls = m.wall_type_layers_full(t).unwrap();
    ls[0] = TypeLayer::new("plaster", 0.01, LayerFn::Finish2);
    m.edit_wall_type(t, "old", &ls, Align::Core).unwrap();
    let c = m.duplicate_wall_type(t, "copy").unwrap();
    assert_eq!(funcs(&m, c)[0], LayerFn::Finish2);
    assert!(chosen(&m, c) >= 1);
}
