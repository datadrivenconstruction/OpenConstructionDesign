// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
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

#[test]
fn a_type_saved_again_keeps_its_guessed_roles_and_core() {
    let mut m = Model::open(":memory:").unwrap();
    let raw = [
        LayerSpec { material: "gypsum".into(), thickness: 0.1 },
        LayerSpec { material: "gypsum".into(), thickness: 0.2 },
    ];
    let t = m.add_wall_type("old", &raw).unwrap();
    // the type has no stored roles, as in a file from an earlier release
    let mut ls = m.wall_type_layers_full(t).unwrap();
    let shown: Vec<LayerFn> = ls.iter().map(|l| l.function).collect();
    assert!(ls.iter().all(|l| l.guessed));
    m.edit_wall_type(t, "old", &ls, Align::Core).unwrap();
    assert_eq!(funcs(&m, t), shown, "saving does not change the roles");
    assert_eq!(chosen(&m, t), 0);
    // one layer gets a chosen role: the other guessed ones keep theirs
    ls[0] = TypeLayer::new("gypsum", 0.1, LayerFn::Finish2);
    m.edit_wall_type(t, "old", &ls, Align::Core).unwrap();
    assert_eq!(funcs(&m, t)[1], shown[1]);
    let flags = m.wall_layer_flags(t).unwrap();
    assert_eq!(flags[1].0, shown[1] == LayerFn::Structure);
    assert_eq!(flags[1].1, m.wall_type_layers_full(t).unwrap()[1].priority);
}

/// A file as an earlier release left it: every role stored, no `function_guess` column.
struct OldFile(std::path::PathBuf);

impl OldFile {
    fn new(tag: &str, layers: &[TypeLayer]) -> (OldFile, i64) {
        let p = std::env::temp_dir().join(format!("ddc-old-{tag}-{}.ddc", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let mut m = Model::open(p.to_str().unwrap()).unwrap();
        let raw: Vec<LayerSpec> = layers.iter().map(TypeLayer::spec).collect();
        let t = m.add_wall_type("old", &raw).unwrap();
        m.edit_wall_type(t, "old", layers, Align::Core).unwrap();
        m.sql().execute_batch("ALTER TABLE wall_layer_flag DROP COLUMN function_guess").unwrap();
        (OldFile(p), t)
    }

    fn open(&self) -> Model {
        Model::open(self.0.to_str().unwrap()).unwrap()
    }
}

impl Drop for OldFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn marks(m: &Model, t: i64) -> Vec<(LayerFn, bool)> {
    m.wall_type_layers_full(t).unwrap().iter().map(|l| (l.function, l.guessed)).collect()
}

/// Plaster, concrete and wool as the guess gives them, then a board with a role no guess gives.
fn old_layers() -> Vec<TypeLayer> {
    vec![
        TypeLayer::new("plaster", 0.01, LayerFn::Finish1),
        TypeLayer::new("concrete", 0.2, LayerFn::Structure),
        TypeLayer::new("wool", 0.1, LayerFn::Insulation),
        TypeLayer::new("concrete", 0.05, LayerFn::Membrane),
    ]
}

const OLD: [(LayerFn, bool); 4] = [
    (LayerFn::Finish1, true),
    (LayerFn::Structure, true),
    (LayerFn::Insulation, true),
    (LayerFn::Membrane, false),
];

#[test]
fn a_role_of_an_older_file_is_guessed_when_it_equals_the_guess_and_stored_when_not() {
    let (f, t) = OldFile::new("open", &old_layers());
    let m = f.open();
    assert_eq!(marks(&m, t), OLD);
    assert!(!has_col(m.sql(), "wall_layer_flag", "function_guess").unwrap(), "reading writes nothing");
    let flags = m.wall_layer_flags(t).unwrap();
    assert_eq!(flags.iter().map(|x| x.0).collect::<Vec<_>>(), [false, true, false, false]);
}

#[test]
fn an_older_file_keeps_its_roles_after_a_save_an_undo_and_reopening() {
    let (f, t) = OldFile::new("save", &old_layers());
    let mut m = f.open();
    let flags = m.wall_layer_flags(t).unwrap();
    let same = m.wall_type_layers_full(t).unwrap();
    m.edit_wall_type(t, "old", &same, Align::Core).unwrap();
    assert_eq!(marks(&m, t), OLD, "a save by the program chooses nothing");
    assert_eq!(m.wall_layer_flags(t).unwrap(), flags, "the same core and joins");
    drop(m);
    let mut m = f.open();
    assert_eq!(marks(&m, t), OLD);
    let mut ls = old_layers();
    ls[1].function = LayerFn::Substrate;
    m.edit_wall_type(t, "old", &ls, Align::Core).unwrap();
    assert!(marks(&m, t).iter().all(|x| !x.1), "chosen roles stay chosen, equal to the guess or not");
    m.undo().unwrap();
    assert_eq!(marks(&m, t), OLD);
    drop(m);
    assert_eq!(marks(&f.open(), t), OLD);
}

#[test]
fn the_first_edit_of_an_older_file_undone_gives_the_old_marks() {
    let (f, t) = OldFile::new("undo", &old_layers());
    let mut m = f.open();
    m.edit_wall_type(t, "old", &old_layers(), Align::Core).unwrap();
    assert!(marks(&m, t).iter().all(|x| !x.1));
    m.undo().unwrap();
    assert_eq!(marks(&m, t), OLD);
}

#[test]
fn a_role_the_whole_type_is_guessed_by_is_not_taken_for_a_chosen_one() {
    // no layer names a structure by its words: the thickest one is the guess
    let (f, t) = OldFile::new("thick", &[
        TypeLayer::new("gypsum", 0.2, LayerFn::Structure),
        TypeLayer::new("gypsum", 0.1, LayerFn::Structure),
    ]);
    assert_eq!(marks(&f.open(), t), [(LayerFn::Structure, true), (LayerFn::Structure, false)]);
}

fn paste_type(from: &mut Model, t: i64, to: &mut Model) -> Vec<(LayerFn, bool)> {
    let known = from.sql().query_row("SELECT id FROM level WHERE name='EG'", [], |r| r.get(0)).ok();
    let level = known.unwrap_or_else(|| from.add_level("EG", 0.0).unwrap());
    let w = crate::WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
    let wall = from.add_wall(&w).unwrap();
    let clip = from.clip_copy(&[("wall", wall)]).unwrap();
    let o = crate::PasteOpts { dx: 0.0, dy: 0.0, level: crate::PlaceLevel::Same };
    to.clip_paste(&clip, &o).unwrap();
    let id: i64 = to.sql().query_row("SELECT id FROM wall_type WHERE name='old'", [], |r| r.get(0)).unwrap();
    marks(to, id)
}

/// A file whose only type has chosen roles, without the column.
fn old_target(tag: &str) -> (OldFile, Model) {
    let (f, t) = OldFile::new(tag, &old_layers());
    let mut m = f.open();
    m.sql().execute("UPDATE wall_type SET name='other' WHERE id=?1", [t]).unwrap();
    let _ = m.add_level("EG", 0.0).unwrap();
    (f, m)
}

#[test]
fn a_type_pasted_from_an_older_file_keeps_its_marks() {
    let (f, t) = OldFile::new("paste-from", &old_layers());
    let mut from = f.open();
    let mut to = Model::open(":memory:").unwrap();
    to.add_wall_type_with_roles("x", &[LayerSpec { material: "brick".into(), thickness: 0.1 }], &[Some(LayerFn::Structure)]).unwrap();
    assert_eq!(paste_type(&mut from, t, &mut to), OLD);
    let mut empty = Model::open(":memory:").unwrap();
    assert_eq!(paste_type(&mut from, t, &mut empty), OLD, "a file without the table");
}

#[test]
fn a_type_pasted_into_an_older_file_keeps_its_marks() {
    let mut from = Model::open(":memory:").unwrap();
    let raw: Vec<LayerSpec> = old_layers().iter().map(TypeLayer::spec).collect();
    let t = from.add_wall_type("old", &raw).unwrap();
    let mut ls = old_layers();
    ls[2].guessed = true;
    from.edit_wall_type(t, "old", &ls, Align::Core).unwrap();
    let want = marks(&from, t);
    assert_eq!(want.iter().map(|x| x.1).collect::<Vec<_>>(), [false, false, true, false]);
    let (_f, mut to) = old_target("paste-into");
    assert_eq!(paste_type(&mut from, t, &mut to), want);
    let other: i64 = to.sql().query_row("SELECT id FROM wall_type WHERE name='other'", [], |r| r.get(0)).unwrap();
    assert_eq!(marks(&to, other), OLD, "the types of the older file are not changed");
    to.undo().unwrap();
    assert_eq!(marks(&to, other), OLD);
}
