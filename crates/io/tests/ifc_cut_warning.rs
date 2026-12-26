// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A wall, slab or roof cut by a void form or a joined column is whole in an IFC file: every
//! export and every write into the source file names it.

use ddc_io::ifc::patch::{has_changes, patch_file};
use ddc_io::ifc::{export_ifc_file, export_ifc_with_warnings, import_ifc_file};
use ddc_model::{ColumnSpec, Form, LayerSpec, MassSpec, MemberShape, Model, RoofKind, RoofSpec, SlabSpec, WallSpec};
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
    let src = dir.join("a.ifc");
    std::fs::write(&src, export_ifc_with_warnings(&m).unwrap().0).unwrap();
    src
}

fn hole(m: &mut Model, level: i64) -> i64 {
    m.add_mass(&MassSpec {
        level,
        name: "Hole".into(),
        void: true,
        inplace: false,
        form: Form::Cuboid { lo: (2.0, 2.0, -1.0), hi: (3.0, 4.0, 9.0) },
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
        ("col", "wall", true),
        ("col", "slab", true),
        ("col", "roof", true),
        ("wall", "slab", false),
    ] {
        let mut m = Model::open(":memory:").unwrap();
        import_ifc_file(&mut m, &src).unwrap();
        let id = |m: &Model, k: &str| m.sql().query_row("SELECT ref FROM ext_ref WHERE kind=?1", [k], |r| r.get::<_, i64>(0)).unwrap();
        let (el, level) = (id(&m, kind), m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap());
        assert_eq!(said(&m, &src), (Default::default(), true), "{by} {kind}: before the cut");

        let tool = if by == "void" { ("mass", hole(&mut m, level)) } else { (by, id(&m, by)) };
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
