// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A wall with niches drawn in its elevation goes through IFC and back.

use std::fs;

use ddc_geom::sketch::ElevationProfile;
use ddc_io::ifc::patch::{base_rebase, has_changes, patch_file};
use ddc_io::ifc::{export_ifc_with, import_ifc, import_ifc_file, IfcOptions, IfcSchema};
use ddc_model::{LayerSpec, Model, WallSpec};

const SCHEMAS: [IfcSchema; 2] = [IfcSchema::Ifc4, IfcSchema::Ifc2x3];

fn text(m: &Model, schema: IfcSchema) -> String {
    let opts = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    export_ifc_with(m, &opts).unwrap().0
}

fn read(text: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, text.as_bytes()).unwrap();
    m
}

/// A wall 6 m long with a niche at its end from `z` up, its top rising to `peak` in the middle.
fn niche(z: f64, peak: f64) -> ElevationProfile {
    let mut outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, z), (5.0, z), (5.0, z + 0.8), (6.0, z + 0.8), (6.0, 3.0)];
    if peak > 3.0 {
        outer.push((3.0, peak));
    }
    outer.push((0.0, 3.0));
    ElevationProfile { outer, holes: vec![] }
}

/// The wall alone, or with `corner` a second one that mitres its end.
fn walls(p: Option<&ElevationProfile>, corner: bool) -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.5).unwrap();
    let lay = |n: &str, thickness| LayerSpec { material: n.into(), thickness };
    let wall_type = m.add_wall_type("W", &[lay("Brick", 0.2), lay("Plaster", 0.02)]).unwrap();
    let spec = |a, b| WallSpec { level, wall_type, a, b, base_offset: 0.25, height: 3.0, offset0: None };
    let w = m.add_wall(&spec((1.0, 2.0), (7.0, 2.0))).unwrap();
    if corner {
        m.add_wall(&spec((7.0, 2.0), (7.0, 6.0))).unwrap();
    }
    if p.is_some() {
        m.set_wall_profile(w, p).unwrap();
    }
    (m, w)
}

fn first(m: &Model) -> i64 {
    m.sql().query_row("SELECT id FROM wall ORDER BY ay, by LIMIT 1", [], |r| r.get(0)).unwrap()
}

fn volume(m: &Model, w: i64) -> f64 {
    m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap()
}

fn no_changes(m: &Model) {
    let key = m.sources().unwrap().remove(0).source;
    let left = m.local_changes(&key, false).unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert!(m.shapes_behind(&key).unwrap().is_empty(), "the file holds the niche");
}

#[test]
fn a_niche_comes_back_as_it_was_drawn() {
    for schema in SCHEMAS {
        for (peak, corner) in [(3.0, false), (3.0, true), (4.0, false), (4.0, true)] {
            let what = format!("{schema:?}, peak {peak}, corner {corner}");
            let p = niche(1.0, peak);
            let (m, w) = walls(Some(&p), corner);
            let t = text(&m, schema);
            let mut back = read(&t);
            for turn in ["read", "read again"] {
                let there = first(&back);
                assert_eq!(back.wall_profile(there).unwrap().as_ref(), Some(&p), "{what}, {turn}");
                let (a, b) = (volume(&m, w), volume(&back, there));
                assert!((a - b).abs() < 1e-6, "{what}, {turn}: {b} for {a}");
                no_changes(&back);
                import_ifc(&mut back, t.as_bytes()).unwrap();
            }
        }
    }
}

#[test]
fn a_raised_bottom_beside_a_niche_keeps_its_height() {
    let mut p = niche(1.0, 3.0);
    (p.outer[0].1, p.outer[1].1) = (0.4, 0.4);
    let (m, w) = walls(Some(&p), false);
    let back = read(&text(&m, IfcSchema::Ifc4));
    let there = first(&back);
    assert_eq!(back.wall_profile(there).unwrap(), Some(p));
    let base = |m: &Model, w: i64| -> f64 { m.sql().query_row("SELECT base_offset FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap() };
    assert!((base(&back, there) - base(&m, w)).abs() < 1e-9);
    assert!((volume(&back, there) - volume(&m, w)).abs() < 1e-6);
}

#[test]
fn a_niche_follows_the_file_unless_it_was_changed_here() {
    let (old, new, mine) = (niche(1.0, 3.0), niche(1.4, 3.0), niche(0.6, 3.0));
    let (mut m, w) = walls(Some(&old), false);
    let t = text(&m, IfcSchema::Ifc4);
    let mut here = read(&t);
    let there = first(&here);
    here.set_wall_profile(there, Some(&mine)).unwrap();
    let mut gone = read(&t);
    gone.set_wall_profile(there, None).unwrap();
    let mut back = read(&t);

    import_ifc(&mut here, t.as_bytes()).unwrap();
    assert_eq!(here.wall_profile(there).unwrap().as_ref(), Some(&mine), "changed here, the same file");
    import_ifc(&mut gone, t.as_bytes()).unwrap();
    assert_eq!(gone.wall_profile(there).unwrap(), None, "taken off here, the same file");

    m.set_wall_profile(w, Some(&new)).unwrap();
    let t = text(&m, IfcSchema::Ifc4);
    import_ifc(&mut back, t.as_bytes()).unwrap();
    assert_eq!(back.wall_profile(there).unwrap().as_ref(), Some(&new), "changed in the file");
    import_ifc(&mut here, t.as_bytes()).unwrap();
    assert_eq!(here.wall_profile(there).unwrap().as_ref(), Some(&mine), "changed on both sides");

    m.set_wall_profile(w, None).unwrap();
    import_ifc(&mut back, text(&m, IfcSchema::Ifc4).as_bytes()).unwrap();
    assert_eq!(back.wall_profile(there).unwrap(), None, "taken off in the file");
    back.undo().unwrap();
    assert_eq!(back.wall_profile(there).unwrap().as_ref(), Some(&new), "the import undone");
}

#[test]
fn a_niche_is_taken_only_from_a_body_that_has_it() {
    let (m, w) = walls(Some(&niche(1.0, 3.0)), false);
    let t = text(&m, IfcSchema::Ifc4);
    let stated = "5 1 5 1.8";
    assert!(t.contains(stated), "the outline as text");
    // the set names another place than the body shows: the body counts
    let back = read(&t.replace(stated, "5 1.2 5 1.8"));
    assert_eq!(back.wall_profile(first(&back)).unwrap(), Some(niche(1.0, 3.0)));
    // a file without the set still gives the wall
    let back = read(&t.replace("'DDC_WallOutline'", "'Other'"));
    assert_eq!(back.wall_profile(first(&back)).unwrap(), None);
    // a niche drawn here stays when such a file is read again
    let (plain, _) = walls(None, false);
    let p = text(&plain, IfcSchema::Ifc4);
    let mut here = read(&p);
    let there = first(&here);
    here.set_wall_profile(there, Some(&niche(1.0, 3.0))).unwrap();
    import_ifc(&mut here, p.as_bytes()).unwrap();
    assert_eq!(here.wall_profile(there).unwrap(), Some(niche(1.0, 3.0)));
    assert!(volume(&here, there) < volume(&plain, w) - 0.1);
}

#[test]
fn a_niche_moved_and_saved_over_the_file_is_read_from_it() {
    for corner in [false, true] {
        let dir = std::env::temp_dir().join(format!("ddc-wall-outline-{corner}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
        let (m, _) = walls(Some(&niche(1.0, 3.0)), corner);
        fs::write(&src, text(&m, IfcSchema::Ifc4)).unwrap();
        let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
        import_ifc_file(&mut m, &src).unwrap();
        let key = m.sources().unwrap().remove(0).source;
        assert_eq!(has_changes(&m, &key, &src), Ok(false), "nothing edited yet");
        let there = first(&m);
        m.set_wall_profile(there, Some(&niche(1.4, 3.0))).unwrap();
        let p = patch_file(&m, &key, &src, &out, None).unwrap();
        assert!(p.will_not.is_empty() && p.unwritten.is_empty(), "{:?}", p.will_not);
        let r = base_rebase(&m, &key, &p).unwrap();
        m.apply_source_rebase(&key, &r).unwrap();
        let back = read(&fs::read_to_string(&out).unwrap());
        assert_eq!(back.wall_profile(first(&back)).unwrap(), Some(niche(1.4, 3.0)), "corner {corner}");
        drop(m);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_niche_changed_by_another_program_comes_with_its_body() {
    let (old, new, mine) = (niche(1.0, 3.0), niche(1.4, 3.0), niche(0.6, 3.0));
    for corner in [false, true] {
        let (mut m, w) = walls(Some(&old), corner);
        let was = text(&m, IfcSchema::Ifc4);
        m.set_wall_profile(w, Some(&new)).unwrap();
        // the body is the new one, the set still tells of the old
        let moved = text(&m, IfcSchema::Ifc4);
        let other = moved.replace("5 1.4 5 2.2", "5 1 5 1.8");
        assert_ne!(other, moved);
        let want = volume(&m, w);
        m.set_wall_profile(w, None).unwrap();
        let plain = text(&m, IfcSchema::Ifc4);

        let (mut back, mut here) = (read(&was), read(&was));
        let there = first(&back);
        here.set_wall_profile(there, Some(&mine)).unwrap();
        for turn in ["read", "read again"] {
            import_ifc(&mut back, other.as_bytes()).unwrap();
            assert_eq!(back.wall_profile(there).unwrap().as_ref(), Some(&new), "corner {corner}, {turn}");
            assert!((volume(&back, there) - want).abs() < 1e-6, "corner {corner}, {turn}");
            no_changes(&back);
        }
        import_ifc(&mut here, other.as_bytes()).unwrap();
        assert_eq!(here.wall_profile(there).unwrap().as_ref(), Some(&mine), "changed on both sides");
        import_ifc(&mut back, plain.as_bytes()).unwrap();
        assert_eq!(back.wall_profile(there).unwrap(), None, "filled in the file");
    }
}

#[test]
fn a_niche_filled_by_another_program_is_no_loss() {
    let (mut m, w) = walls(Some(&niche(1.0, 3.0)), false);
    let was = text(&m, IfcSchema::Ifc4);
    m.set_wall_profile(w, None).unwrap();
    // the set of the niche on a wall with a plain body
    let plain = text(&m, IfcSchema::Ifc4);
    let wall = plain.lines().find(|l| l.contains("=IFCWALL(") || l.contains("=IFCWALLSTANDARDCASE(")).unwrap().split_once('=').unwrap().0;
    let more = format!(
        "#900001=IFCPROPERTYSINGLEVALUE('Outline',$,IFCTEXT('{}'),$);\n\
         #900002=IFCPROPERTYSINGLEVALUE('Height',$,IFCTEXT('3.0'),$);\n\
         #900003=IFCPROPERTYSET('0000000000000000000W01',$,'DDC_WallOutline',$,(#900001,#900002));\n\
         #900004=IFCRELDEFINESBYPROPERTIES('0000000000000000000W02',$,$,$,({wall}),#900003);\nENDSEC;\nEND-ISO",
        "0 0 6 0 6 1 5 1 5 1.8 6 1.8 6 3 0 3"
    );
    let filled = plain.replace("ENDSEC;\nEND-ISO", &more);
    assert_ne!(filled, plain);
    let mut back = read(&was);
    let there = first(&back);
    let said = import_ifc(&mut back, filled.as_bytes()).unwrap();
    assert_eq!(back.wall_profile(there).unwrap(), None);
    assert!(said.approximated.keys().all(|k| !k.contains("niches")), "{:?}", said.approximated);
}

#[test]
fn a_first_niche_saved_over_the_file_is_read_from_it() {
    let dir = std::env::temp_dir().join(format!("ddc-wall-outline-first-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    let (m, _) = walls(None, false);
    fs::write(&src, text(&m, IfcSchema::Ifc4)).unwrap();
    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    let there = first(&m);
    m.set_wall_profile(there, Some(&niche(1.0, 3.0))).unwrap();
    let p = patch_file(&m, &key, &src, &out, None).unwrap();
    assert!(p.will_not.is_empty() && p.unwritten.is_empty(), "{:?}", p.will_not);
    let back = read(&fs::read_to_string(&out).unwrap());
    assert_eq!(back.wall_profile(first(&back)).unwrap(), Some(niche(1.0, 3.0)));
    drop(m);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_set_that_cannot_be_written_is_named() {
    let dir = std::env::temp_dir().join(format!("ddc-wall-outline-named-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    // an IFC2X3 file with no owner history for a new set
    let t = text(&walls(None, false).0, IfcSchema::Ifc2x3);
    let line = t.lines().find(|l| l.contains("=IFCOWNERHISTORY(")).unwrap().to_string();
    let id = line.split_once('=').unwrap().0;
    let bare = t.replace(&format!("{line}\n"), "").replace(&format!(",{id},"), ",$,");
    assert!(!bare.contains("=IFCOWNERHISTORY("));
    fs::write(&src, bare).unwrap();
    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    let there = first(&m);
    m.set_wall_profile(there, Some(&niche(1.0, 3.0))).unwrap();
    let p = patch_file(&m, &key, &src, &out, None).unwrap();
    let named = p.stats.warnings.iter().any(|w| w.contains("DDC_WallOutline"));
    assert!(named || !p.will_not.is_empty(), "the niche is not in the file and nothing says so");
    drop(m);
    let _ = fs::remove_dir_all(&dir);
}
