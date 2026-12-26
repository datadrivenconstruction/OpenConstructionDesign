// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! SQLite gives the id of a deleted last row to the next new one: an element deleted here and a
//! row the import writes under its old id are two elements.

use ddc_io::ifc::{export_ifc, import_ifc, import_plan, plan_bytes};
use ddc_model::merge::prepare_merge;
use ddc_model::source::Pick;
use ddc_model::{
    source::Policy, CompHost, CompSpec, Form, GridSpec, LayerSpec, MassSpec, Model, SlabSpec, Swing, WallSpec,
};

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
fn a_component_deleted_beside_a_deleted_slab_stays_deleted() {
    a_component_deleted_beside_a_deleted_host("slab");
}

#[test]
fn the_last_slab_brought_back_by_undo_has_no_copies_after_an_import() {
    the_last_host_deleted_and_brought_back("slab");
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

/// The mass drawn here equals the deleted one, so nothing but the link tells them apart.
#[test]
fn a_mass_drawn_here_is_not_taken_for_the_one_deleted_here() {
    let mass = |m: &mut Model, name: &str, x: f64| {
        let level = m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
        let form = Form::Cuboid { lo: (x, 0.0, 0.0), hi: (x + 2.0, 3.0, 4.0) };
        m.add_mass(&MassSpec { level, name: name.into(), void: false, inplace: false, form }).unwrap()
    };
    let names = |m: &Model| -> Vec<(i64, String)> {
        let mut st = m.sql().prepare("SELECT id, name FROM mass ORDER BY id").unwrap();
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap();
        v
    };
    let mut p = empty();
    let [_, old] = [("Base", 0.0), ("Tower", 5.0)].map(|(n, x)| mass(&mut p, n, x));
    let before = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE mass SET name='Tower of the file' WHERE id=?1", [old]).unwrap();
    let after = export_ifc(&p).unwrap();

    let mut m = opened(&before);
    let (whole, own) = (names(&m), links(&m));
    assert_eq!(whole.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["Base", "Tower"]);
    let last = whole[1].0;
    m.delete_mass(last).unwrap();
    assert_eq!(mass(&mut m, "Tower", 5.0), last, "the id is free again");
    let drawn = links(&m);
    for round in 0..2 {
        read(&mut m, &after);
        assert_eq!(names(&m), whole, "import {round} does not rename the mass drawn here");
        assert!(!links(&m).iter().any(|l| l.1 == "mass" && l.2 == last), "import {round} links it to nothing");
    }
    for _ in 0..2 {
        m.undo().unwrap();
    }
    assert_eq!((names(&m), links(&m)), (whole.clone(), drawn), "both imports undone");
    for _ in 0..2 {
        m.undo().unwrap();
    }
    assert_eq!((names(&m), links(&m)), (whole.clone(), own), "the deleted mass is back under its own link");
    read(&mut m, &after);
    assert_eq!(names(&m), [whole[0].clone(), (last, "Tower of the file".into())]);
}

/// A new wall of the file keeps its GlobalId on export, whichever row it was given.
#[test]
fn a_new_wall_under_a_freed_id_keeps_its_global_id() {
    let mut p = empty();
    let [_, old] = [0.0, 6.0].map(|y| wall(&mut p, y, 3.0));
    let before = export_ifc(&p).unwrap();
    p.delete_wall(old).unwrap();
    wall(&mut p, 9.0, 3.0);
    let after = export_ifc(&p).unwrap();
    assert_eq!(wall_guids(&after).len(), 2);
    assert_ne!(wall_guids(&after), wall_guids(&before));

    let mut m = opened(&before);
    let last = ids(&m, "wall")[1];
    m.delete_wall(last).unwrap();
    read(&mut m, &after);
    assert_eq!(walls(&m), [(0, 3000), (9000, 3000)]);
    assert_eq!(wall_guids(&export_ifc(&m).unwrap()), wall_guids(&after));
}

/// GlobalIds of the walls in a file, sorted.
fn wall_guids(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text
        .lines()
        .filter(|l| l.contains("=IFCWALL("))
        .map(|l| l.split('\'').nth(1).unwrap().to_string())
        .collect();
    v.sort();
    v
}

struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("ddc-reused-ids-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    fn open(&self, file: &str) -> Model {
        Model::open(self.0.join(file).to_str().unwrap()).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A wall deleted here comes back from another copy of the project as the wall of the file.
fn a_wall_brought_back_by_a_merge(read_between: bool) {
    let d = Dir::new(if read_between { "merge-read" } else { "merge" });
    let mut p = empty();
    for y in [0.0, 20.0, 40.0] {
        wall(&mut p, y, 3.0);
    }
    let file = export_ifc(&p).unwrap();
    let mut mine = d.open("mine.ddc");
    read(&mut mine, &file);
    let guids = wall_guids(&export_ifc(&mine).unwrap());
    assert_eq!(guids, wall_guids(&file));
    mine.snapshot_to(d.0.join("theirs.ddc")).unwrap();
    let last = ids(&mine, "wall")[2];
    let mut theirs = d.open("theirs.ddc");
    theirs.set_wall_axis(last, (0.0, 40.0), (6.0, 40.0)).unwrap();
    drop(theirs);
    mine.delete_wall(last).unwrap();
    if read_between {
        read(&mut mine, &file);
        assert_eq!(ids(&mine, "wall").len(), 2);
    }
    let before = links(&mine);

    let lineage = mine.merge_lineage().unwrap();
    let prepared = prepare_merge(&lineage, &d.0.join("theirs.ddc"), &d.0.join("work")).unwrap();
    let plan = mine.merge_preview(&prepared).unwrap();
    assert_eq!(plan.conflicts.len(), 1, "{:?}", plan.conflicts);
    mine.merge_apply(&prepared, &plan, &[("wall".to_string(), last, Pick::Theirs)]).unwrap();
    assert_eq!(walls(&mine), [(0, 3000), (20000, 3000), (40000, 3000)]);
    assert_eq!(wall_guids(&export_ifc(&mine).unwrap()), guids, "it keeps its GlobalId");
    mine.undo().unwrap();
    assert_eq!(links(&mine), before, "one undo");
    mine.merge_apply(&prepared, &plan, &[("wall".to_string(), last, Pick::Theirs)]).unwrap();

    let old = p.sql().query_row("SELECT max(id) FROM wall", [], |r| r.get::<_, i64>(0)).unwrap();
    p.sql().execute("UPDATE wall SET height=2.5 WHERE id=?1", [old]).unwrap();
    read(&mut mine, &export_ifc(&p).unwrap());
    assert_eq!(walls(&mine), [(0, 3000), (20000, 3000), (40000, 2500)], "the file still knows it");
}

#[test]
fn a_wall_brought_back_by_a_merge_is_the_wall_of_the_file() {
    a_wall_brought_back_by_a_merge(false);
}

#[test]
fn a_wall_brought_back_by_a_merge_after_an_import_is_the_wall_of_the_file() {
    a_wall_brought_back_by_a_merge(true);
}

/// A project as 2.1.2 left it: the wall drawn under a freed id is still linked as the deleted one.
#[test]
fn an_older_project_with_a_wall_drawn_under_a_freed_id() {
    let mut p = empty();
    let [_, old] = [0.0, 6.0].map(|y| wall(&mut p, y, 3.0));
    let before = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE wall SET height=2.5 WHERE id=?1", [old]).unwrap();
    let after = export_ifc(&p).unwrap();

    let d = Dir::new("old-drawn");
    let mut m = d.open("p.ddc");
    read(&mut m, &before);
    let last = ids(&m, "wall")[1];
    m.delete_wall(last).unwrap();
    assert_eq!(wall(&mut m, 9.0, 3.0), last);
    m.sql().execute("UPDATE ext_ref SET ref=-ref WHERE ref<0", []).unwrap();
    m.sql()
        .execute("UPDATE gid_gen SET ext_upto=(SELECT rowid FROM ext_ref WHERE kind='wall' AND ref=?1) WHERE tbl='wall'", [last])
        .unwrap();
    drop(m);
    let mut m = d.open("p.ddc");
    for round in 0..2 {
        read(&mut m, &after);
        assert_eq!(walls(&m), [(0, 3000), (9000, 3000)], "import {round}");
    }
}

/// The other case of the same mark in 2.1.2: the new wall of the file is told by its values.
#[test]
fn an_older_project_with_a_wall_of_the_file_under_a_freed_id() {
    let mut p = empty();
    let [_, old] = [0.0, 6.0].map(|y| wall(&mut p, y, 3.0));
    let before = export_ifc(&p).unwrap();
    p.delete_wall(old).unwrap();
    let new = wall(&mut p, 9.0, 3.0);
    let after = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE wall SET height=2.5 WHERE id=?1", [new]).unwrap();
    let later = export_ifc(&p).unwrap();

    let d = Dir::new("old-file");
    let mut m = d.open("p.ddc");
    read(&mut m, &before);
    let last = ids(&m, "wall")[1];
    m.delete_wall(last).unwrap();
    read(&mut m, &after);
    let new = ids(&m, "wall")[1];
    m.sql().execute("DELETE FROM gid_gen WHERE tbl='wall'", []).unwrap();
    m.sql()
        .execute(
            "INSERT INTO gid_gen(tbl,id,gen,top,ext_upto) SELECT 'wall', ref, 1, 1, rowid FROM ext_ref WHERE kind='wall' AND ref=?1",
            [new],
        )
        .unwrap();
    drop(m);
    let mut m = d.open("p.ddc");
    read(&mut m, &later);
    assert_eq!(walls(&m), [(0, 3000), (9000, 2500)], "the file's change arrives");
    assert_eq!(wall_guids(&export_ifc(&m).unwrap()), wall_guids(&later));
}

/// 2.1.2 kept no note of a deleted grid: its link is found before the id is given out again.
#[test]
fn an_older_project_with_a_deleted_grid() {
    let grid = |m: &mut Model, name: &str, x: f64| m.add_grid(&GridSpec::line(name, (x, 0.0), (x, 9.0))).unwrap();
    let at = |m: &Model| m.sql().query_row("SELECT group_concat(ax) FROM (SELECT ax FROM grid ORDER BY ax)", [], |r| r.get::<_, String>(0)).unwrap();
    let mut p = empty();
    let [_, old] = [("1", 0.0), ("2", 5.0)].map(|(n, x)| grid(&mut p, n, x));
    let before = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE grid SET ax=6, bx=6 WHERE id=?1", [old]).unwrap();
    let after = export_ifc(&p).unwrap();

    let d = Dir::new("old-grid");
    let mut m = d.open("p.ddc");
    read(&mut m, &before);
    let last = ids(&m, "grid")[1];
    m.delete_grid(last).unwrap();
    m.sql().execute("DELETE FROM gid_gen", []).unwrap();
    m.sql().execute("UPDATE ext_ref SET ref=-ref WHERE ref<0", []).unwrap();
    drop(m);
    let mut m = d.open("p.ddc");
    assert_eq!(grid(&mut m, "3", 5.0), last);
    read(&mut m, &after);
    assert_eq!(at(&m), "0.0,5.0");
}

#[test]
fn changes_name_a_deleted_element_by_its_own_id() {
    let mut p = empty();
    for y in [0.0, 6.0] {
        wall(&mut p, y, 3.0);
    }
    let file = export_ifc(&p).unwrap();
    let mut m = opened(&file);
    let last = ids(&m, "wall")[1];
    m.delete_wall(last).unwrap();
    read(&mut m, &file);
    let source: String = m.sql().query_row("SELECT source FROM ext_ref WHERE kind='wall'", [], |r| r.get(0)).unwrap();
    let gone: Vec<i64> = m.local_changes(&source, false).unwrap().iter().filter(|c| c.kind == "wall").map(|c| c.id).collect();
    assert_eq!(gone, [last]);
}

/// A window deleted here with its wall and taken from the file goes on no other wall.
#[test]
fn a_window_taken_from_the_file_is_not_put_on_a_wall_drawn_here() {
    let mut p = empty();
    let [_, w] = [0.0, 6.0].map(|y| wall(&mut p, y, 3.0));
    let family = p.load_family(&ddc_geom::component::gen::window(ddc_geom::component::gen::WindowKind::Fixed)).unwrap();
    let ctype = p.comp_types(family).unwrap()[0].0;
    p.add_opening_component(w, ctype, 2.0, Swing::default()).unwrap();
    let before = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE opening SET along=4", []).unwrap();
    let after = export_ifc(&p).unwrap();
    for drawn_first in [false, true] {
        let mut m = opened(&before);
        let last = ids(&m, "wall")[1];
        m.delete_wall(last).unwrap();
        if drawn_first {
            wall(&mut m, 9.0, 3.0);
        }
        read(&mut m, &after);
        // covers the ids the last import gave out for a moment
        for y in [12.0, 15.0] {
            wall(&mut m, y, 3.0);
        }
        let picks: Vec<_> = m.conflicts(None).unwrap().iter().filter(|c| c.kind == "opening").map(|c| (c.id, Pick::Theirs)).collect();
        assert!(!picks.is_empty(), "the window changed in the file");
        m.resolve_conflicts(&picks).unwrap();
        assert_eq!(ids(&m, "opening"), Vec::<i64>::new(), "drawn first: {drawn_first}");
        read(&mut m, &after);
        assert_eq!(ids(&m, "opening"), Vec::<i64>::new(), "its wall stays deleted");
    }
}

/// The same when the wall that got the id comes from the file too, listed before the old one.
#[test]
fn a_window_taken_from_the_file_is_not_put_on_a_new_wall_of_the_file() {
    let mut p = empty();
    let [_, new, w] = [0.0, 3.0, 6.0].map(|y| wall(&mut p, y, 3.0));
    let family = p.load_family(&ddc_geom::component::gen::window(ddc_geom::component::gen::WindowKind::Fixed)).unwrap();
    let ctype = p.comp_types(family).unwrap()[0].0;
    p.add_opening_component(w, ctype, 2.0, Swing::default()).unwrap();
    p.delete_wall(new).unwrap();
    let before = export_ifc(&p).unwrap();
    p.undo().unwrap();
    p.sql().execute("UPDATE opening SET along=4", []).unwrap();
    let after = export_ifc(&p).unwrap();

    let mut m = opened(&before);
    let last = ids(&m, "wall")[1];
    m.delete_wall(last).unwrap();
    read(&mut m, &after);
    assert_eq!(walls(&m), [(0, 3000), (3000, 3000)]);
    assert_eq!(ids(&m, "wall")[1], last, "the new wall took the id");
    let picks: Vec<_> = m.conflicts(None).unwrap().iter().filter(|c| c.kind == "opening").map(|c| (c.id, Pick::Theirs)).collect();
    assert!(!picks.is_empty(), "the window changed in the file");
    m.resolve_conflicts(&picks).unwrap();
    assert_eq!(ids(&m, "opening"), Vec::<i64>::new());
    read(&mut m, &after);
    assert_eq!(ids(&m, "opening"), Vec::<i64>::new(), "its wall stays deleted");
}
