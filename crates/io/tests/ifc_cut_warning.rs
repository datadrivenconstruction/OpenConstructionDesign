// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An element cut by a void form or a joined column is whole in an IFC file: every
//! export and every write into the source file names it.

use ddc_io::ifc::patch::{base_rebase, has_changes, patch_file};
use ddc_io::ifc::{export_ifc_file, export_ifc_with_warnings, import_ifc_file};
use ddc_model::{BeamSpec, ColumnSpec, CurtainSpec, Form, GridLines, LayerSpec, MullionSection, MassSpec, MemberShape, Model, RoofKind, RoofSpec, SlabSpec, WallSpec};
use std::path::{Path, PathBuf};

fn source(dir: &Path) -> PathBuf {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let lay = |t: f64| [LayerSpec { material: "concrete".into(), thickness: t }];
    let wall_type = m.add_wall_type("W", &lay(0.3)).unwrap();
    let slab_type = m.add_slab_type("S", &lay(0.2)).unwrap();
    let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.4, h: 0.4 }, "concrete").unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    m.add_wall(&WallSpec { a: (0.0, 3.0), b: (10.0, 3.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: ring.clone(), holes: vec![] }).unwrap();
    m.add_roof(&RoofSpec {
        level,
        slab_type,
        offset: 5.0,
        overhang: 0.3,
        fascia: 0.0,
        kind: RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None },
    })
    .unwrap();
    m.add_column(&ColumnSpec {
        level,
        top_level: None,
        member_type,
        structural: true,
        at: (5.0, 3.0),
        base_offset: -0.5,
        top_offset: 8.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    m.add_beam(&BeamSpec { level, member_type, a: (1.0, 3.0, 4.0), b: (9.0, 3.0, 4.0), ..Default::default() }).unwrap();
    let src = dir.join("a.ifc");
    std::fs::write(&src, export_ifc_with_warnings(&m).unwrap().0).unwrap();
    src
}

/// A void form 1 m wide from `x`, through everything on the axis of the wall.
fn hole(m: &mut Model, level: i64, x: f64) -> i64 {
    m.add_mass(&MassSpec {
        level,
        name: "Hole".into(),
        void: true,
        inplace: false,
        form: Form::Cuboid { lo: (x, 2.0, -1.0), hi: (x + 1.0, 4.0, 9.0) },
    })
    .unwrap()
}

/// What the export in memory, the export to a file and the write into the source say of cuts, and
/// whether the write reports no changes.
fn said(m: &Model, src: &Path) -> ([Vec<String>; 3], bool) {
    let cuts = |v: Vec<String>| v.into_iter().filter(|w| w.contains("the cut by a joined element is left out")).collect::<Vec<_>>();
    let key = m.sources().unwrap().remove(0).source;
    let full = export_ifc_with_warnings(m).unwrap().1;
    let file = export_ifc_file(m, &src.with_file_name("full.ifc"), "full.ifc", None).unwrap().said();
    let p = patch_file(m, &key, src, &src.with_file_name("back.ifc"), None).unwrap();
    ([cuts(full), cuts(file), cuts(p.stats.said())], p.no_changes)
}

#[test]
fn an_ifc_file_names_the_elements_whose_cut_it_lacks() {
    let dir = std::env::temp_dir().join(format!("ddc-cut-warning-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = source(&dir);
    let mut bad = vec![];
    // a wall standing on the slab takes nothing from it
    for (by, kind, cut) in [
        ("void", "wall", true),
        ("void", "slab", true),
        ("void", "roof", true),
        ("void", "col", true),
        ("void", "beam", true),
        ("col", "wall", true),
        ("col", "slab", true),
        ("col", "roof", true),
        ("col", "beam", true),
        ("wall", "slab", false),
    ] {
        let mut m = Model::open(":memory:").unwrap();
        import_ifc_file(&mut m, &src).unwrap();
        let id = |m: &Model, k: &str| m.sql().query_row("SELECT ref FROM ext_ref WHERE kind=?1", [k], |r| r.get::<_, i64>(0)).unwrap();
        let (el, level) = (id(&m, kind), m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap());
        assert_eq!(said(&m, &src), (Default::default(), true), "{by} {kind}: before the cut");

        let tool = if by == "void" { ("mass", hole(&mut m, level, if kind == "col" { 4.5 } else { 2.0 })) } else { (by, id(&m, by)) };
        m.join_geometry(tool, (kind, el)).unwrap();
        let (now, none) = said(&m, &src);
        let named = |v: &Vec<String>| v.len() == 1 && v[0].starts_with(&format!("1 {kind} ")) && v[0].ends_with(&format!(": {el}"));
        let good = if cut { now.iter().all(named) && !none } else { now.iter().all(Vec::is_empty) && none };
        if !good {
            bad.push(format!("{by} {kind} {el}: {now:?}, no changes {none}"));
        }

        // beside an edit that is written
        if (by, kind) == ("void", "wall") {
            m.sql().execute("UPDATE wall SET height=3.5 WHERE id=?1", [el]).unwrap();
            let key = m.sources().unwrap().remove(0).source;
            assert!(has_changes(&m, &key, &src).unwrap());
            let (now, none) = said(&m, &src);
            if !now.iter().all(named) || none {
                bad.push(format!("{by} {kind} and its height: {now:?}, no changes {none}"));
            }
            continue;
        }
        m.unjoin_geometry(tool, (kind, el)).unwrap();
        assert_eq!(said(&m, &src).0, <[Vec<String>; 3]>::default(), "{by} {kind}: after the cut is taken away");
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A save into one source does not name an element that only another source holds.
#[test]
fn a_cut_in_another_source_is_not_named() {
    let dir = std::env::temp_dir().join(format!("ddc-cut-other-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = source(&dir);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let one = |m: &Model, q: &str| m.sql().query_row(q, [], |r| r.get::<_, i64>(0)).unwrap();
    let (level, wall_type) = (one(&m, "SELECT id FROM level"), one(&m, "SELECT id FROM wall_type"));
    let w = m
        .add_wall(&WallSpec { a: (0.0, 13.0), b: (10.0, 13.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    m.sql().execute("INSERT INTO ext_ref(source, guid, kind, ref) VALUES ('other', '0000000000000000000009', 'wall', ?1)", [w]).unwrap();
    let form = Form::Cuboid { lo: (2.0, 12.0, -1.0), hi: (3.0, 14.0, 2.0) };
    let h = m.add_mass(&MassSpec { level, name: "Hole".into(), void: true, inplace: false, form }).unwrap();
    m.join_geometry(("mass", h), ("wall", w)).unwrap();
    let ([full, file, back], none) = said(&m, &src);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((full.len(), file.len()), (1, 1), "{full:?} {file:?}");
    assert!(back.is_empty() && none, "{back:?}, no changes {none}");
}

/// A void form that cuts nothing leaves the source as it is; a solid form is an element to write.
#[test]
fn a_void_form_alone_is_no_change_of_the_file() {
    let dir = std::env::temp_dir().join(format!("ddc-void-alone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = source(&dir);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    let level = m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
    hole(&mut m, level, 2.0);
    let void = (has_changes(&m, &key, &src).unwrap(), said(&m, &src));
    let form = Form::Cuboid { lo: (20.0, 2.0, 0.0), hi: (21.0, 4.0, 3.0) };
    m.add_mass(&MassSpec { level, name: "Block".into(), void: false, inplace: false, form }).unwrap();
    let solid = has_changes(&m, &key, &src).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(void, (false, (Default::default(), true)));
    assert!(solid);
}

fn block(m: &mut Model, level: i64, void: bool, y: f64) -> i64 {
    let form = match void {
        true => Form::Cuboid { lo: (2.0, y - 1.0, -1.0), hi: (3.0, y + 3.0, 9.0) },
        false => Form::Cuboid { lo: (0.0, y, 0.0), hi: (6.0, y + 2.0, 3.0) },
    };
    m.add_mass(&MassSpec { level, name: "Block".into(), void, inplace: false, form }).unwrap()
}

/// Whether there is something to save, whether the write reports no changes, and how many lines
/// say that a solid form keeps its earlier body.
fn told(m: &Model, src: &Path) -> (bool, bool, usize) {
    let key = m.sources().unwrap().remove(0).source;
    let p = patch_file(m, &key, src, &src.with_file_name("back.ifc"), None).unwrap();
    let said = p.stats.said();
    assert!(!said.iter().any(|w| w.contains("mass element(s) are left out")), "{said:?}");
    assert!(p.will_not.is_empty(), "{:?}", p.will_not);
    let kept = said.iter().filter(|w| w.contains("mass element(s) keep their earlier body")).count();
    (has_changes(m, &key, src).unwrap(), p.no_changes, kept)
}

/// The write over the source, as the program does it.
fn save(m: &Model, src: &Path) {
    let key = m.sources().unwrap().remove(0).source;
    let out = src.with_file_name("out.ifc");
    let p = patch_file(m, &key, src, &out, None).unwrap();
    let rebase = base_rebase(m, &key, &p).unwrap();
    std::fs::copy(&out, src).unwrap();
    let hash = ddc_model::source::file::hash_file(src, &|| false).unwrap();
    assert!(m.note_source_written(&key, &hash).unwrap());
    m.apply_source_rebase(&key, &rebase).unwrap();
}

const SAVED: (bool, bool, usize) = (false, true, 0);

/// The write into the source cannot cut a solid form it already holds, and says so.
#[test]
fn a_void_form_through_a_solid_form_of_the_source_is_named() {
    let dir = std::env::temp_dir().join(format!("ddc-void-solid-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let one = |m: &Model, q: &str| m.sql().query_row(q, [], |r| r.get::<_, i64>(0)).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc_file(&mut m, &source(&dir)).unwrap();
    let level = one(&m, "SELECT id FROM level");
    block(&mut m, level, false, 22.0);
    let src = dir.join("solid.ifc");
    std::fs::write(&src, export_ifc_with_warnings(&m).unwrap().0).unwrap();

    let mut m = Model::open(":memory:").unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let solid = one(&m, "SELECT ref FROM ext_ref WHERE kind='mass'");
    let level = one(&m, "SELECT id FROM level");
    let (h, beside) = (block(&mut m, level, true, 22.0), block(&mut m, level, true, 42.0));
    let alone = told(&m, &src);
    m.join_geometry(("mass", beside), ("mass", solid)).unwrap();
    let missed = told(&m, &src);
    m.join_geometry(("mass", h), ("mass", solid)).unwrap();
    let cut = told(&m, &src);
    m.sql().execute("UPDATE wall SET height=3.5", []).unwrap();
    let edit = told(&m, &src);
    save(&m, &src);
    let after = told(&m, &src);
    m.unjoin_geometry(("mass", h), ("mass", solid)).unwrap();
    let whole = told(&m, &src);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((alone, missed), (SAVED, SAVED));
    assert_eq!(cut, (false, false, 1));
    assert_eq!(edit, (true, false, 1), "beside an edit that is written");
    assert_eq!(after, (false, false, 1), "the file still lacks the cut");
    assert_eq!(whole, SAVED);
}

/// A new solid form goes into the source with its cut: nothing is missing and nothing is left to
/// save, until the cut changes.
#[test]
fn a_new_solid_form_written_with_its_cut_is_saved() {
    let dir = std::env::temp_dir().join(format!("ddc-void-new-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = source(&dir);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let level = m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
    let (solid, h) = (block(&mut m, level, false, 22.0), block(&mut m, level, true, 22.0));
    m.join_geometry(("mass", h), ("mass", solid)).unwrap();
    let new = told(&m, &src);
    save(&m, &src);
    let saved = told(&m, &src);
    let mut back = Model::open(":memory:").unwrap();
    import_ifc_file(&mut back, &src).unwrap();
    let id = back.sql().query_row("SELECT id FROM mass", [], |r| r.get(0)).unwrap();
    let volume = back.mass_body(id).unwrap().volume();

    m.move_mass(h, (1.0, 0.0, 0.0)).unwrap();
    let moved = told(&m, &src);
    m.undo().unwrap();
    let undone = told(&m, &src);
    m.unjoin_geometry(("mass", h), ("mass", solid)).unwrap();
    let taken = told(&m, &src);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(new, (true, false, 0));
    assert_eq!(saved, SAVED);
    assert!((volume - 30.0).abs() < 1e-3, "the file holds the cut body: {volume}");
    assert_eq!((moved, undone, taken), ((false, false, 1), SAVED, (false, false, 1)));
}

/// A wall joined to a solid form takes from the form: the same rules as for a void form.
#[test]
fn a_solid_form_cut_by_a_wall_is_named_until_the_file_has_the_cut() {
    let dir = std::env::temp_dir().join(format!("ddc-solid-wall-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let one = |m: &Model, q: &str| m.sql().query_row(q, [], |r| r.get::<_, i64>(0)).unwrap();
    let src = source(&dir);
    let read = |src: &Path| {
        let mut m = Model::open(":memory:").unwrap();
        import_ifc_file(&mut m, src).unwrap();
        m
    };
    let mut m = read(&src);
    let (level, wall) = (one(&m, "SELECT id FROM level"), one(&m, "SELECT id FROM wall"));
    let solid = block(&mut m, level, false, 2.0);
    let whole = dir.join("whole.ifc");
    std::fs::write(&whole, export_ifc_with_warnings(&m).unwrap().0).unwrap();

    m.join_geometry(("wall", wall), ("mass", solid)).unwrap();
    save(&m, &src);
    let saved = told(&m, &src);
    m.sql().execute("UPDATE wall SET height=2.0", []).unwrap();
    let lower = told(&m, &src);

    let mut m = read(&whole);
    let before = told(&m, &whole);
    let (wall, solid) = (one(&m, "SELECT id FROM wall"), one(&m, "SELECT id FROM mass"));
    m.join_geometry(("wall", wall), ("mass", solid)).unwrap();
    let joined = told(&m, &whole);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((saved, lower), (SAVED, (true, false, 1)));
    assert_eq!((before, joined), (SAVED, (false, false, 1)));
}

#[test]
fn a_cut_curtain_wall_is_named() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let sec = MullionSection::Rect { w: 0.05, d: 0.1 };
    let cw = m
        .add_curtain_wall(&CurtainSpec {
            level,
            name: "CW".into(),
            a: (0.0, 3.0),
            b: (8.0, 3.0),
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            u: GridLines::Spacing(1.0),
            v: GridLines::Spacing(1.5),
            interior: sec,
            border: sec,
            lines: Default::default(),
            top: vec![],
        })
        .unwrap();
    let h = hole(&mut m, level, 2.0);
    m.join_geometry(("mass", h), ("curtain_wall", cw)).unwrap();
    let said = export_ifc_with_warnings(&m).unwrap().1;
    assert!(said.iter().any(|w| w.starts_with("1 curtain_wall ") && w.contains("the cut by a joined element")), "{said:?}");
}
