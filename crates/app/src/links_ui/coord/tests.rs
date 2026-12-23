// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use std::cell::Cell;
use std::path::{Path, PathBuf};

use ddc_model::coord::{coord_link_key, CoordRun, CoordSet, CoordTest};
use ddc_model::links::Transform;

use super::{federation, find, Federation, Reads};
use crate::editor::Editor;
use crate::modify_tools::tests::walls;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-coord-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn drawn(segs: &[((f64, f64), (f64, f64))]) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, segs);
    ed
}

fn export(ed: &Editor, p: &Path) {
    std::fs::write(p, ddc_io::ifc::export_ifc(&ed.model).unwrap()).unwrap();
}

fn link(host: &mut Editor, p: &Path, name: &str) -> i64 {
    host.model.add_link(&p.to_string_lossy(), name, Transform::default()).unwrap()
}

fn read(host: &Editor, cache: Option<PathBuf>, stop: &dyn Fn() -> bool) -> Result<Federation, String> {
    let mut step = |_: &str| {};
    federation(&host.model, &[], &mut Reads { wanted: &|_, _| true, module: &|_| None, cache, step: &mut step, stop })
}

/// Walls of the links named `a` against walls of every other link.
fn test_of(host: &Editor, a: &str) -> CoordTest {
    let keys = |mine: bool| -> Vec<String> {
        host.model.links().unwrap().iter().filter(|l| (l.name == a) == mine).map(coord_link_key).collect()
    };
    CoordTest {
        name: "t".into(),
        a: CoordSet { sources: keys(true), kinds: vec!["wall".into()] },
        b: CoordSet { sources: keys(false), kinds: vec!["wall".into()] },
        ..CoordTest::default()
    }
}

fn run(host: &Editor, test: &CoordTest) -> CoordRun {
    let f = read(host, None, &|| false).unwrap();
    assert!(f.failed.is_empty(), "{:?}", f.failed);
    let hits = find(&host.model, &f, test, None, &|_, _| true).unwrap();
    host.model.coord_store("t", hits, &f.loaded).unwrap()
}

/// Two frame walls across one architecture wall and one services wall.
fn three(d: &Path) -> (Editor, Editor) {
    let arch = drawn(&[((0.0, 0.0), (10.0, 0.0))]);
    let frame = drawn(&[((2.0, -2.0), (2.0, 2.0)), ((6.0, -2.0), (6.0, 2.0))]);
    let mech = drawn(&[((0.0, 1.5), (10.0, 1.5))]);
    let mut host = Editor::new_in_memory().unwrap();
    for (name, ed) in [("arch", &arch), ("frame", &frame), ("mech", &mech)] {
        let p = d.join(format!("{name}.ifc"));
        export(ed, &p);
        link(&mut host, &p, name);
    }
    (host, frame)
}

#[test]
fn three_linked_models_are_checked_and_a_revision_shows_what_is_fixed() {
    let d = dir("rev");
    let (host, mut frame) = three(&d);
    let test = test_of(&host, "frame");
    host.model.coord_save_test(&test).unwrap();
    let first = run(&host, &test);
    assert_eq!((first.new, first.open, first.fixed), (4, 0, 0));
    let gone: i64 = frame.model.sql().query_row("SELECT MAX(id) FROM wall", [], |r| r.get(0)).unwrap();
    frame.model.delete_wall(gone).unwrap();
    export(&frame, &d.join("frame.ifc"));
    let second = run(&host, &test);
    assert_eq!((second.new, second.open, second.fixed), (0, 2, 2));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_new_name_or_a_removed_namesake_keeps_every_clash() {
    let d = dir("name");
    let (mut host, _) = three(&d);
    // a second link of the same name, listed after the first
    let other = drawn(&[((8.0, -2.0), (8.0, 2.0))]);
    let p = d.join("frame2.ifc");
    export(&other, &p);
    link(&mut host, &p, "frame");
    let test = test_of(&host, "frame");
    host.model.coord_save_test(&test).unwrap();
    assert_eq!(run(&host, &test).new, 6);
    let first = host.model.links().unwrap().into_iter().find(|l| l.name == "frame").unwrap();
    host.model.remove_link(first.id).unwrap();
    let sum = run(&host, &test);
    assert_eq!((sum.new, sum.open, sum.fixed, sum.unchecked), (0, 2, 0, 4), "{sum:?}");
    host.model.sql().execute("UPDATE model_link SET name='steel' WHERE name='frame'", []).unwrap();
    let sum = run(&host, &test);
    assert_eq!((sum.new, sum.open), (0, 2), "{sum:?}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_unchanged_link_comes_from_the_cache_a_cancel_stops_and_rvt_is_named() {
    let d = dir("cache");
    let (mut host, _) = three(&d);
    let cache = Some(d.join("cache"));
    let first = read(&host, cache.clone(), &|| false).unwrap();
    assert!(first.reused.is_empty());
    let second = read(&host, cache, &|| false).unwrap();
    assert_eq!(second.reused, ["arch", "frame", "mech"]);
    assert_eq!(second.elems.len(), first.elems.len());
    // the stop comes while the first link is being imported
    let calls = Cell::new(0);
    let stop = || {
        calls.set(calls.get() + 1);
        calls.get() > 1
    };
    assert_eq!(read(&host, None, &stop).err(), Some(crate::jobs::CANCELLED.to_string()));
    let rvt = d.join("site.rvt");
    std::fs::write(&rvt, b"x").unwrap();
    link(&mut host, &rvt, "site");
    let f = read(&host, None, &|| false).unwrap();
    assert_eq!(f.failed, [("site".to_string(), "no module for this format".to_string())]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn every_network_and_footing_has_its_category() {
    for (table, domain, want) in [
        ("mep_run", "duct", "duct"),
        ("mep_run", "pipe", "pipe"),
        ("mep_run", "cable_tray", "tray"),
        ("mep_run", "conduit", "conduit"),
        ("strip_footing", "", "footing"),
        ("raft", "", "footing"),
        ("col", "", "column"),
    ] {
        assert_eq!(super::kind_name(table, domain), want, "{table} {domain}");
    }
}

#[test]
fn a_kind_the_project_check_does_not_know_and_a_touching_pair_are_still_reported() {
    use ddc_model::coord::{CoordElem, HOST};
    let cube = |id: &str, kind: &str, at: [f64; 3]| CoordElem {
        source: HOST.into(),
        id: id.into(),
        kind: kind.into(),
        body: ddc_model::links::Body {
            pos: (0..8).map(|i| std::array::from_fn(|k| at[k] + f64::from((i >> k) & 1))).collect(),
            tri: vec![
                [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
                [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
            ],
        },
        ..CoordElem::default()
    };
    let host = Editor::new_in_memory().unwrap();
    let mut test = CoordTest { name: "t".into(), ..CoordTest::default() };
    test.a.sources = vec![HOST.into()];
    test.b.sources = vec![HOST.into()];
    test.rules.within_source = true;
    let of = |elems: Vec<CoordElem>, test: &CoordTest| {
        let fed = Federation { elems, loaded: [HOST.to_string()].into(), ..Federation::default() };
        find(&host.model, &fed, test, None, &|_, _| true).unwrap().len()
    };
    assert_eq!(of(vec![cube("m", "mesh", [0.0; 3]), cube("c", "curtain_wall", [0.5; 3])], &test), 1);
    test.rules.clearance = 0.05;
    assert_eq!(of(vec![cube("a", "wall", [0.0; 3]), cube("b", "wall", [1.0, 0.0, 0.0])], &test), 1);
}
