// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A railing put on a floor edge here stays on it when its file is imported again.

use ddc_io::ifc::{export_ifc, import_ifc, import_plan, plan_bytes};
use ddc_model::source::Policy;
use ddc_model::{LayerSpec, Model, RailingHost, RailingSpec, SlabSpec, Target};

type Path = Vec<(f64, f64, f64)>;

const FAR: [(f64, f64, f64); 2] = [(0.0, 15.0, 0.0), (4.0, 15.0, 0.0)];

/// A floor and a railing, and the railing's id.
fn source(path: Path) -> (Model, i64) {
    let mut p = Model::open(":memory:").unwrap();
    let level = p.add_level("L1", 0.0).unwrap();
    let slab_type = p.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.25 }]).unwrap();
    let outer = vec![(0.0, 0.0), (12.0, 0.0), (12.0, 4.0), (0.0, 4.0)];
    p.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    let rail = p.add_railing(&RailingSpec::new(level, RailingHost::Path(path))).unwrap();
    (p, rail)
}

fn one(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT id FROM {table}"), [], |r| r.get(0)).unwrap()
}

/// Puts the only railing on the front edge of the only floor.
fn put_on_edge(m: &mut Model) {
    let edge = m.railing_edge("slab", one(m, "slab"), 0, Some([(0.0, 0.0), (12.0, 0.0)])).unwrap();
    m.set_railing_host(one(m, "railing"), edge).unwrap();
}

fn host(m: &Model) -> Vec<(i64, String, i64, String)> {
    let mut st = m.sql().prepare("SELECT railing, host_kind, host, ring FROM railing_host").unwrap();
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
    v.collect::<Result<_, _>>().unwrap()
}

fn path(m: &Model) -> Path {
    let mut st = m.sql().prepare("SELECT x, y, z FROM railing_vertex ORDER BY railing, idx").unwrap();
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    v.collect::<Result<_, _>>().unwrap()
}

fn conflicts(m: &Model) -> Vec<String> {
    let mut st = m.sql().prepare("SELECT kind || ' ' || field FROM src_conflict ORDER BY id").unwrap();
    let v = st.query_map([], |r| r.get(0)).unwrap();
    v.collect::<Result<_, _>>().unwrap()
}

/// Properties and phases of the railings.
fn data(m: &Model) -> Vec<String> {
    let mut out = vec![];
    for q in [
        "SELECT key || '=' || coalesce(value,'') || ' ' || unit FROM prop WHERE kind='railing' ORDER BY ref, key",
        "SELECT 'phase ' || created || ' ' || coalesce(demolished,'') FROM elem_phase WHERE kind='railing' ORDER BY ref",
    ] {
        let mut st = m.sql().prepare(q).unwrap();
        out.extend(st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(|r| r.unwrap()));
    }
    out
}

#[test]
fn a_railing_put_on_a_floor_edge_keeps_its_properties_and_phase() {
    let (p, _) = source(FAR.to_vec());
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    // not the phase new elements get
    let phase: i64 = m.sql().query_row("SELECT min(id) FROM phase", [], |r| r.get(0)).unwrap();
    let rail = one(&m, "railing");
    m.sql()
        .execute("INSERT OR REPLACE INTO elem_phase(kind, ref, created, demolished) VALUES ('railing', ?1, ?2, NULL)", [rail, phase])
        .unwrap();
    let was = data(&m);
    assert!(was.len() > 1 && was.iter().any(|r| r.starts_with("phase ")), "{was:?}");
    put_on_edge(&mut m);
    assert_eq!(data(&m), was);
    m.undo().unwrap();
    assert_eq!(data(&m), was);
}

#[test]
fn a_railing_put_on_a_floor_edge_stays_on_it_after_another_import() {
    let (mut p, _) = source(FAR.to_vec());
    let first = export_ifc(&p).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    put_on_edge(&mut m);
    let (on, at) = (host(&m), path(&m));
    assert_eq!(on.len(), 1);

    let level = one(&p, "level");
    p.add_railing(&RailingSpec::new(level, RailingHost::Path(vec![(0.0, 20.0, 0.0), (4.0, 20.0, 0.0)]))).unwrap();
    let second = export_ifc(&p).unwrap();
    for file in [&first, &second, &second] {
        let r = import_ifc(&mut m, file.as_bytes()).unwrap();
        assert_eq!(host(&m), on);
        assert_eq!(path(&m)[..at.len()], at[..]);
        assert!(r.conflicts == 0 && !r.warnings.iter().any(|w| w.contains("railing")), "{:?}", r.warnings);
    }

    let slab = one(&m, "slab");
    m.move_elements(&[Target::Slab(slab)], (0.0, -1.0)).unwrap();
    let moved: Path = at.iter().map(|p| (p.0, p.1 - 1.0, p.2)).collect();
    assert_eq!(path(&m)[..at.len()], moved[..], "it goes with its floor");
}

/// Moved here and in the file: the place here wins, as for every edit, and the edge with it.
#[test]
fn a_railing_moved_by_the_file_too_stays_on_its_edge_with_a_warning() {
    let (mut p, rail) = source(FAR.to_vec());
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    put_on_edge(&mut m);
    let (on, at) = (host(&m), path(&m));

    p.set_railing_path(rail, &[(0.0, 16.0, 0.0), (4.0, 16.0, 0.0)]).unwrap();
    let r = import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    assert_eq!((host(&m), path(&m)), (on.clone(), at.clone()));
    assert_eq!(r.conflicts, 1, "{:?}", conflicts(&m));
    assert!(r.warnings.iter().any(|w| w.contains("it stays on the edge")), "{:?}", r.warnings);
    m.undo().unwrap();
    assert_eq!((host(&m), path(&m)), (on, at));
}

/// It stood on the edge already, so its place was no edit: the file moves it off the edge.
#[test]
fn a_railing_the_file_moves_off_its_edge_leaves_it_with_a_warning() {
    let (p, _) = source(FAR.to_vec());
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    put_on_edge(&mut m);

    let (mut p, rail) = source(path(&m));
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    let before = path(&m);
    put_on_edge(&mut m);
    let on = host(&m);
    assert_eq!((path(&m), on.len()), (before.clone(), 1), "the edge does not move it");

    p.set_railing_path(rail, &FAR).unwrap();
    let r = import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    assert_eq!((host(&m), path(&m)), (vec![], FAR.to_vec()));
    assert_eq!(r.conflicts, 0, "{:?}", conflicts(&m));
    assert!(r.warnings.iter().any(|w| w.contains("it no longer follows the edge")), "{:?}", r.warnings);
    m.undo().unwrap();
    assert_eq!((host(&m), path(&m)), (on, before));
}

#[test]
fn a_railing_on_a_floor_the_file_moves_goes_with_it_and_back_in_one_undo() {
    let (mut p, _) = source(FAR.to_vec());
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    put_on_edge(&mut m);
    let (on, at) = (host(&m), path(&m));

    p.move_elements(&[Target::Slab(one(&p, "slab"))], (0.0, -1.0)).unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    let now = path(&m);
    assert_eq!((now.len(), host(&m).len()), (at.len(), 1));
    for (a, b) in now.iter().zip(&at) {
        assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1 + 1.0).abs() < 1e-6 && (a.2 - b.2).abs() < 1e-6, "{now:?}");
    }
    m.undo().unwrap();
    assert_eq!((host(&m), path(&m)), (on, at));
}

#[test]
fn a_railing_outlives_a_floor_the_file_drops_and_is_on_it_again_after_an_undo() {
    let (mut p, _) = source(FAR.to_vec());
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    put_on_edge(&mut m);
    let (on, at) = (host(&m), path(&m));

    let slab = one(&p, "slab");
    p.delete_slab(slab).unwrap();
    let policy = Policy { delete_removed: true, allow_mass_change: true };
    import_plan(&mut m, plan_bytes(export_ifc(&p).unwrap().as_bytes()).unwrap(), policy).unwrap();
    let floors: i64 = m.sql().query_row("SELECT count(*) FROM slab", [], |r| r.get(0)).unwrap();
    assert_eq!((floors, host(&m), path(&m)), (0, vec![], at.clone()));
    m.undo().unwrap();
    assert_eq!((host(&m), path(&m)), (on, at));
}

/// A file whose railing runs along the floor, imported and the railing put on that edge here;
/// then the file moves the floor by 1 m and gives the railing the path `with` makes of its old one.
fn floor_and_railing_moved(with: impl Fn(Path) -> Path) -> (Model, Vec<String>, [(usize, Path); 2]) {
    let (p, _) = source(FAR.to_vec());
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    put_on_edge(&mut m);

    let (mut p, rail) = source(path(&m));
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    put_on_edge(&mut m);
    let before = (host(&m).len(), path(&m));
    p.move_elements(&[Target::Slab(one(&p, "slab"))], (0.0, -1.0)).unwrap();
    let new = with(path(&p));
    p.set_railing_path(rail, &new).unwrap();
    let r = import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    (m, r.warnings, [before, (1, new)])
}

#[test]
fn a_railing_the_file_moves_together_with_its_floor_stays_on_the_edge() {
    let (mut m, warnings, [before, new]) = floor_and_railing_moved(|p| p.iter().map(|q| (q.0, q.1 - 1.0, q.2)).collect());
    let now = path(&m);
    assert_eq!((host(&m).len(), now.len()), (1, new.1.len()));
    for (a, b) in now.iter().zip(&new.1) {
        assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6 && (a.2 - b.2).abs() < 1e-6, "{now:?}");
    }
    assert!(!warnings.iter().any(|w| w.contains("railing")), "{warnings:?}");
    m.undo().unwrap();
    assert_eq!((host(&m).len(), path(&m)), before);
}

/// Beside the moved edge by 5 mm, or along half of it only.
#[test]
fn a_railing_the_file_puts_beside_the_moved_edge_leaves_it_with_a_warning() {
    for (dy, part) in [(-1.005, 1.0), (-1.0, 0.5)] {
        let (m, warnings, [_, new]) =
            floor_and_railing_moved(|p| p.iter().map(|q| (q.0 * part, q.1 + dy, q.2)).collect());
        assert_eq!((host(&m), path(&m).len()), (vec![], new.1.len()), "{dy} {part}");
        assert!(warnings.iter().any(|w| w.contains("it no longer follows the edge")), "{warnings:?}");
    }
}
