// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! SQLite gives the id of a deleted last row to the next new one: an element deleted here and a
//! row the import writes under its old id are two elements.

use ddc_io::ifc::{export_ifc, import_ifc, import_plan, plan_bytes};
use ddc_model::{source::Policy, CompHost, CompSpec, GridSpec, LayerSpec, Model, SlabSpec, Swing, WallSpec};

fn wall(m: &mut Model, y: f64, height: f64) -> i64 {
    let level = m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
    let wall_type = m.sql().query_row("SELECT id FROM wall_type", [], |r| r.get(0)).unwrap();
    let (a, b) = ((0.0, y), (8.0, y));
    m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height, wall_type, offset0: None }).unwrap()
}

/// A level and a wall type.
fn empty() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L1", 0.0).unwrap();
    m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    m
}

/// Two hosts of `kind` and components on them: `(host, x)` each.
fn hosts_with(kind: &str, comps: &[(usize, f64)]) -> String {
    let mut m = empty();
    let level = m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
    let hosts = [0.0, 6.0].map(|y| {
        if kind == "wall" {
            return wall(&mut m, y, 3.0);
        }
        let layers = [LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
        let slab_type = m.add_slab_type(&format!("S{y}"), &layers).unwrap();
        let outer = vec![(0.0, y), (8.0, y), (8.0, y + 4.0), (0.0, y + 4.0)];
        m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap()
    });
    let hosting = if kind == "wall" { "wall" } else { "floor" };
    let def = format!(
        r#"{{"name":"Box","category":"equipment","host":"{hosting}","unit":"mm",
        "params":[{{"name":"Height","type":"length","scope":"instance","unit":"mm","default":300}}],"types":[{{"name":"Std","values":{{}}}}],
        "forms":[{{"name":"Body","extrude":{{"rect":[-100,0,100,100]}},"z":[0,"Height"],"material":"Steel"}}]}}"#
    );
    let q = ddc_model::family_compose::prepare_text(&def);
    assert!(q.ok(), "{}", q.problems_text());
    let family = m.define_family_json(&q.def.to_string()).unwrap().unwrap().0;
    let ctype = m.comp_types(family).unwrap()[0].0;
    for &(host, x) in comps {
        let y = if kind == "wall" { 0.1 } else { 1.0 + 6.0 * host as f64 };
        let mut s = CompSpec::at(level, ctype, x, y);
        s.host = if kind == "wall" { CompHost::Wall(hosts[host]) } else { CompHost::Floor(hosts[host]) };
        m.add_component(&s).unwrap();
    }
    export_ifc(&m).unwrap()
}

fn read(m: &mut Model, file: &str) {
    import_ifc(m, file.as_bytes()).unwrap();
}

fn opened(file: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    read(&mut m, file);
    m
}

fn ids(m: &Model, table: &str) -> Vec<i64> {
    let mut st = m.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id")).unwrap();
    let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    v
}

fn delete(m: &mut Model, kind: &str, id: i64) {
    if kind == "wall" { m.delete_wall(id) } else { m.delete_slab(id) }.unwrap()
}

/// (y, height) of the walls, sorted.
fn walls(m: &Model) -> Vec<(i64, i64)> {
    let mut st = m.sql().prepare("SELECT ay, height FROM wall ORDER BY ay, height").unwrap();
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let v = st.query_map([], |r| Ok((mm(r.get(0)?), mm(r.get(1)?)))).unwrap().collect::<Result<_, _>>().unwrap();
    v
}

/// The component on the host deleted here passes under the id of the one deleted on its own.
fn a_component_deleted_beside_a_deleted_host(kind: &str) {
    let file = hosts_with(kind, &[(0, 2.0), (1, 3.0), (1, 5.0)]);
    let mut m = opened(&file);
    let (hosts, comps) = (ids(&m, kind), ids(&m, "comp"));
    m.delete_component(comps[2]).unwrap();
    delete(&mut m, kind, hosts[0]);
    for round in 0..3 {
        read(&mut m, &file);
        assert_eq!((ids(&m, kind), ids(&m, "comp")), (vec![hosts[1]], vec![comps[1]]), "import {round}");
    }
}

/// The last host and its component pass under their own old ids.
fn the_last_host_deleted_and_brought_back(kind: &str) {
    let file = hosts_with(kind, &[(0, 2.0), (0, 5.0), (1, 3.0)]);
    let mut m = opened(&file);
    let (hosts, comps) = (ids(&m, kind), ids(&m, "comp"));
    delete(&mut m, kind, hosts[1]);
    for round in 0..2 {
        read(&mut m, &file);
        assert_eq!((ids(&m, kind), ids(&m, "comp")), (vec![hosts[0]], comps[..2].to_vec()), "import {round}");
    }
    for _ in 0..3 {
        m.undo().unwrap();
    }
    for round in 0..2 {
        assert_eq!((ids(&m, kind), ids(&m, "comp")), (hosts.clone(), comps.clone()), "after {round} imports");
        read(&mut m, &file);
    }
}

#[test]
fn a_component_deleted_beside_a_deleted_wall_stays_deleted() {
    a_component_deleted_beside_a_deleted_host("wall");
}

#[test]
fn the_last_wall_brought_back_by_undo_has_no_copies_after_an_import() {
    the_last_host_deleted_and_brought_back("wall");
}

/// The file has a new wall before the one deleted here, which it changed as well.
#[test]
fn a_new_wall_is_not_taken_for_the_one_deleted_here() {
    let mut p = empty();
    let [_, new, old] = [0.0, 6.0, 12.0].map(|y| wall(&mut p, y, 3.0));
    p.delete_wall(new).unwrap();
    let before = export_ifc(&p).unwrap();
    p.undo().unwrap();
    p.sql().execute("UPDATE wall SET height=2.5 WHERE id=?1", [old]).unwrap();
    let after = export_ifc(&p).unwrap();

    let mut m = opened(&before);
    let last = ids(&m, "wall")[1];
    m.delete_wall(last).unwrap();
    for round in 0..2 {
        read(&mut m, &after);
        assert_eq!(walls(&m), [(0, 3000), (6000, 3000)], "import {round}");
        assert_eq!(m.conflicts(None).unwrap().len(), 1, "import {round}: the change of the deleted wall");
    }
}

/// The file replaced the wall deleted here by a new one in the same place.
#[test]
fn a_new_wall_in_the_place_of_one_deleted_on_both_sides_stays() {
    let mut p = empty();
    let [_, old] = [0.0, 6.0].map(|y| wall(&mut p, y, 3.0));
    let before = export_ifc(&p).unwrap();
    p.delete_wall(old).unwrap();
    wall(&mut p, 6.0, 3.0);
    let after = export_ifc(&p).unwrap();

    let mut m = opened(&before);
    let last = ids(&m, "wall")[1];
    m.delete_wall(last).unwrap();
    let policy = Policy { delete_removed: true, ..Default::default() };
    for round in 0..2 {
        import_plan(&mut m, plan_bytes(after.as_bytes()).unwrap(), policy).unwrap();
        assert_eq!(walls(&m), [(0, 3000), (6000, 3000)], "import {round}");
        assert_eq!(m.conflicts(None).unwrap().len(), 0, "import {round}");
    }
}

/// A deleted wall whose window is drawn by a component leaves no link between the two behind.
#[test]
fn a_deleted_wall_leaves_no_window_link_behind() {
    let mut p = empty();
    let w = wall(&mut p, 0.0, 3.0);
    let family = p.load_family(&ddc_geom::component::gen::window(ddc_geom::component::gen::WindowKind::Fixed)).unwrap();
    let ctype = p.comp_types(family).unwrap()[0].0;
    p.add_opening_component(w, ctype, 2.0, Swing::default()).unwrap();
    let file = export_ifc(&p).unwrap();
    let mut m = opened(&file);
    let links = |m: &Model| m.sql().query_row("SELECT count(*) FROM opening_comp", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(links(&m), 1, "the file as written");
    let at = ids(&m, "wall")[0];
    m.delete_wall(at).unwrap();
    assert_eq!(links(&m), 0, "deleted here");
    read(&mut m, &file);
    assert_eq!((ids(&m, "wall").len(), ids(&m, "comp").len(), links(&m)), (0, 0, 0));
}

/// Every link of the project: (guid, kind, row).
fn links(m: &Model) -> Vec<(String, String, i64)> {
    let mut st = m.sql().prepare("SELECT guid, kind, ref FROM ext_ref ORDER BY guid").unwrap();
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<Result<_, _>>().unwrap();
    v
}

/// A wall drawn here after the last one of the file was deleted takes its id, not its identity.
#[test]
fn a_wall_drawn_here_is_not_taken_for_the_one_deleted_here() {
    let mut p = empty();
    let [_, old] = [0.0, 6.0].map(|y| wall(&mut p, y, 3.0));
    let before = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE wall SET height=2.5 WHERE id=?1", [old]).unwrap();
    let after = export_ifc(&p).unwrap();

    let mut m = opened(&before);
    let (last, whole) = (ids(&m, "wall")[1], links(&m));
    m.delete_wall(last).unwrap();
    assert_eq!(wall(&mut m, 9.0, 3.0), last, "the id is free again");
    for round in 0..2 {
        read(&mut m, &after);
        assert_eq!(walls(&m), [(0, 3000), (9000, 3000)], "import {round}");
    }
    for _ in 0..4 {
        m.undo().unwrap();
    }
    assert_eq!(links(&m), whole, "the deleted wall is back under its own link");
    read(&mut m, &before);
    assert_eq!(walls(&m), [(0, 3000), (6000, 3000)]);
}

/// The same for a kind of element without id generations.
#[test]
fn a_grid_drawn_here_is_not_taken_for_the_one_deleted_here() {
    let grid = |m: &mut Model, name: &str, x: f64| m.add_grid(&GridSpec::line(name, (x, 0.0), (x, 9.0))).unwrap();
    let at = |m: &Model| -> Vec<f64> {
        let mut st = m.sql().prepare("SELECT ax FROM grid ORDER BY ax").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        v
    };
    let mut p = empty();
    let [_, old] = [("1", 0.0), ("2", 5.0)].map(|(n, x)| grid(&mut p, n, x));
    let before = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE grid SET ax=6, bx=6 WHERE id=?1", [old]).unwrap();
    let after = export_ifc(&p).unwrap();

    let mut m = opened(&before);
    assert_eq!(at(&m), [0.0, 5.0]);
    let last = ids(&m, "grid")[1];
    m.delete_grid(last).unwrap();
    assert_eq!(grid(&mut m, "3", 5.0), last, "the id is free again");
    read(&mut m, &after);
    assert_eq!(at(&m), [0.0, 5.0], "the grid drawn here does not move with the file's");
}

/// A new wall of the file keeps its GlobalId on export, whichever row it was given.
#[test]
fn a_new_wall_under_a_freed_id_keeps_its_global_id() {
    let guids = |t: &str| {
        let mut v: Vec<String> = t
            .lines()
            .filter(|l| l.contains("=IFCWALL("))
            .map(|l| l.split('\'').nth(1).unwrap().to_string())
            .collect();
        v.sort();
        v
    };
    let mut p = empty();
    let [_, old] = [0.0, 6.0].map(|y| wall(&mut p, y, 3.0));
    let before = export_ifc(&p).unwrap();
    p.delete_wall(old).unwrap();
    wall(&mut p, 9.0, 3.0);
    let after = export_ifc(&p).unwrap();
    assert_eq!(guids(&after).len(), 2);
    assert_ne!(guids(&after), guids(&before));

    let mut m = opened(&before);
    let last = ids(&m, "wall")[1];
    m.delete_wall(last).unwrap();
    read(&mut m, &after);
    assert_eq!(walls(&m), [(0, 3000), (9000, 3000)]);
    assert_eq!(guids(&export_ifc(&m).unwrap()), guids(&after));
}
