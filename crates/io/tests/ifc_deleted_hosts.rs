// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A slab, wall, ceiling or roof deleted here, with components on it, and its file read again.

use ddc_io::ifc::{export_ifc, import_ifc};
use ddc_model::{
    CeilingSpec, CompHost, CompSpec, LayerSpec, Model, ParamValue, RoofKind, RoofSpec, SlabSpec, WallSpec,
};
use rusqlite::types::Value;

const TABLES: [&str; 10] = [
    "wall", "slab", "slab_vertex", "ceiling", "ceiling_vertex", "roof", "roof_vertex", "comp", "ext_ref", "src_conflict",
];

fn rect(y: f64) -> Vec<(f64, f64)> {
    vec![(0.0, y), (8.0, y), (8.0, y + 4.0), (0.0, y + 4.0)]
}

/// Two hosts of `kind`: the first carries two components, the second one.
struct Project {
    m: Model,
    hosts: [i64; 2],
    ctype: i64,
    comps: Vec<i64>,
    kind: &'static str,
}

fn on(kind: &str, id: i64) -> CompHost {
    match kind {
        "wall" => CompHost::Wall(id),
        "slab" => CompHost::Floor(id),
        "ceiling" => CompHost::Ceiling(id),
        _ => CompHost::None,
    }
}

impl Project {
    fn new(kind: &'static str) -> Self {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let layers = [LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
        let hosts = [0.0, 6.0].map(|y| match kind {
            "wall" => {
                let wall_type = m.add_wall_type(&format!("W{y}"), &layers).unwrap();
                let (a, b) = ((0.0, y), (8.0, y));
                m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
            }
            "slab" => {
                let slab_type = m.add_slab_type(&format!("S{y}"), &layers).unwrap();
                m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: rect(y), holes: vec![] }).unwrap()
            }
            "ceiling" => {
                let slab_type = m.add_slab_type(&format!("C{y}"), &layers).unwrap();
                m.add_ceiling(&CeilingSpec { level, slab_type, height: 2.6, outer: rect(y), holes: vec![] }).unwrap()
            }
            _ => {
                let slab_type = m.add_slab_type(&format!("R{y}"), &layers).unwrap();
                let kind = RoofKind::Footprint { ring: rect(y), slopes: vec![Some(30.0); 4], mansard: None };
                m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap()
            }
        });
        let hosting = match kind {
            "wall" => "wall",
            "slab" => "floor",
            "ceiling" => "ceiling",
            _ => "none",
        };
        let def = format!(
            r#"{{"name":"Box","category":"equipment","host":"{hosting}","unit":"mm",
            "params":[{{"name":"Height","type":"length","scope":"instance","unit":"mm","default":300}}],"types":[{{"name":"Std","values":{{}}}}],
            "forms":[{{"name":"Body","extrude":{{"rect":[-100,0,100,100]}},"z":[0,"Height"],"material":"Steel"}}]}}"#
        );
        let q = ddc_model::family_compose::prepare_text(&def);
        assert!(q.ok(), "{}", q.problems_text());
        let family = m.define_family_json(&q.def.to_string()).unwrap().unwrap().0;
        let ctype = m.comp_types(family).unwrap()[0].0;
        let mut p = Project { m, hosts, ctype, comps: vec![], kind };
        for (host, x) in [(0, 2.0), (0, 5.0), (1, 3.0)] {
            p.put(host, x);
        }
        p
    }

    fn put(&mut self, host: usize, x: f64) {
        let level = self.m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
        let y = if self.kind == "wall" { 0.1 } else { 1.0 + 6.0 * host as f64 };
        let mut s = CompSpec::at(level, self.ctype, x, y);
        s.host = on(self.kind, self.hosts[host]);
        self.comps.push(self.m.add_component(&s).unwrap());
    }

    fn file(&self) -> String {
        export_ifc(&self.m).unwrap()
    }
}

fn dump(m: &Model) -> Vec<String> {
    let mut out = vec![];
    for t in TABLES {
        let mut st = m.sql().prepare(&format!("SELECT * FROM {t}")).unwrap();
        let n = st.column_count();
        let rows = st
            .query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>())
            .unwrap();
        out.extend(rows.map(|r| format!("{t} {:?}", r.unwrap())));
    }
    out.sort();
    out
}

fn count(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn first(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT min(id) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn no_host_is_missing(m: &Model) {
    for (col, t) in [("host_wall", "wall"), ("host_slab", "slab"), ("host_ceiling", "ceiling")] {
        let lost = count(m, &format!("comp WHERE {col} IS NOT NULL AND {col} NOT IN (SELECT id FROM {t})"));
        assert_eq!(lost, 0, "components on a {t} that is not there");
    }
    let issues = m.check_integrity().unwrap();
    assert!(issues.is_empty(), "{issues:?}");
}

fn delete(m: &mut Model, kind: &str, id: i64) {
    match kind {
        "wall" => m.delete_wall(id),
        "slab" => m.delete_slab(id),
        "ceiling" => m.delete_ceiling(id),
        _ => m.delete_roof(id),
    }
    .unwrap()
}

/// `left`: the components that remain once the first host is gone.
fn deleted_host_stays_deleted(kind: &'static str, left: i64) {
    let t = Project::new(kind).file();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, t.as_bytes()).unwrap();
    assert_eq!((count(&m, kind), count(&m, "comp")), (2, 3), "the file as written");
    let whole = dump(&m);
    let host = first(&m, kind);
    delete(&mut m, kind, host);
    assert_eq!((count(&m, kind), count(&m, "comp")), (1, left), "deleted here");
    let deleted = dump(&m);
    for round in 0..2 {
        let r = import_ifc(&mut m, t.as_bytes()).unwrap();
        assert_eq!((count(&m, kind), count(&m, "comp")), (1, left), "import {round}");
        assert_eq!((r.conflicts, count(&m, "src_conflict")), (0, 0), "import {round}");
        no_host_is_missing(&m);
        if round == 0 {
            m.undo().unwrap();
            assert_eq!(dump(&m), deleted, "one undo takes the import back");
            m.undo().unwrap();
            assert_eq!(dump(&m), whole, "the next brings the host and its components back");
            delete(&mut m, kind, host);
            assert_eq!(dump(&m), deleted);
        }
    }
}

#[test]
fn a_slab_deleted_here_takes_its_components_along() {
    deleted_host_stays_deleted("slab", 1);
}

#[test]
fn a_wall_deleted_here_takes_its_components_along() {
    deleted_host_stays_deleted("wall", 1);
}

/// The file does not say which ceiling a component hangs on: it is free after the import.
#[test]
fn a_ceiling_deleted_here_is_no_conflict_for_what_hung_on_it() {
    deleted_host_stays_deleted("ceiling", 3);
}

/// A roof hosts no components: what stands on it is free.
#[test]
fn a_roof_deleted_here_is_no_conflict_for_what_stands_on_it() {
    deleted_host_stays_deleted("roof", 3);
}

/// The file got a new component on the host that was deleted here.
fn a_new_one_on_a_deleted_host(kind: &'static str) {
    let mut p = Project::new(kind);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, p.file().as_bytes()).unwrap();
    let host = first(&m, kind);
    delete(&mut m, kind, host);
    p.put(0, 6.5);
    let t = p.file();
    for round in 0..2 {
        let r = import_ifc(&mut m, t.as_bytes()).unwrap();
        assert_eq!((count(&m, kind), count(&m, "comp")), (1, 1), "import {round}");
        assert_eq!(r.conflicts, 0, "import {round}");
        no_host_is_missing(&m);
    }
}

#[test]
fn a_new_component_on_a_slab_deleted_here_does_not_come() {
    a_new_one_on_a_deleted_host("slab");
}

#[test]
fn a_new_component_on_a_wall_deleted_here_does_not_come() {
    a_new_one_on_a_deleted_host("wall");
}

/// The file changed a component that went with its host: that is a conflict, and it names the change only.
fn a_changed_one_on_a_deleted_host(kind: &'static str) {
    let mut p = Project::new(kind);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, p.file().as_bytes()).unwrap();
    let host = first(&m, kind);
    delete(&mut m, kind, host);
    let mut s = p.m.component(p.comps[0]).unwrap();
    s.values = vec![("Height".into(), ParamValue::Num(0.5))];
    p.m.update_component(p.comps[0], &s).unwrap();
    import_ifc(&mut m, p.file().as_bytes()).unwrap();
    assert_eq!((count(&m, kind), count(&m, "comp")), (1, 1));
    no_host_is_missing(&m);
    let listed = dump(&m).into_iter().filter(|l| l.starts_with("src_conflict")).collect::<Vec<_>>();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(listed[0].contains("vals") && !listed[0].contains("host_"), "{listed:?}");
}

#[test]
fn a_change_of_a_component_on_a_slab_deleted_here_is_listed_alone() {
    a_changed_one_on_a_deleted_host("slab");
}

#[test]
fn a_change_of_a_component_on_a_wall_deleted_here_is_listed_alone() {
    a_changed_one_on_a_deleted_host("wall");
}

/// A component moved here to the other host outlives its first one.
fn a_moved_one_stays(kind: &'static str) {
    let t = Project::new(kind).file();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, t.as_bytes()).unwrap();
    let (old, comp) = (first(&m, kind), first(&m, "comp"));
    let new: i64 = m.sql().query_row(&format!("SELECT max(id) FROM {kind}"), [], |r| r.get(0)).unwrap();
    let mut s = m.component(comp).unwrap();
    assert_eq!(s.host, on(kind, old));
    s.host = on(kind, new);
    m.update_component(comp, &s).unwrap();
    delete(&mut m, kind, old);
    for round in 0..2 {
        let r = import_ifc(&mut m, t.as_bytes()).unwrap();
        assert_eq!((count(&m, kind), count(&m, "comp")), (1, 2), "import {round}");
        assert_eq!(m.component(comp).unwrap().host, on(kind, new), "import {round}");
        assert_eq!((r.conflicts, count(&m, "src_conflict")), (0, 0), "import {round}");
        no_host_is_missing(&m);
    }
}

#[test]
fn a_component_moved_to_another_slab_stays() {
    a_moved_one_stays("slab");
}

#[test]
fn a_component_moved_to_another_wall_stays() {
    a_moved_one_stays("wall");
}

/// The file moves a component from the host that is still here to the one deleted here.
fn one_moved_to_a_deleted_host_stays(kind: &'static str) {
    let mut p = Project::new(kind);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, p.file().as_bytes()).unwrap();
    let host = first(&m, kind);
    delete(&mut m, kind, host);
    let comp = first(&m, "comp");
    let before = m.component(comp).unwrap();
    let mut s = p.m.component(p.comps[2]).unwrap();
    (s.host, s.at) = (on(kind, p.hosts[0]), (6.5, if kind == "wall" { 0.1 } else { 2.0 }, 0.0));
    p.m.update_component(p.comps[2], &s).unwrap();
    let t = p.file();
    for round in 0..2 {
        let r = import_ifc(&mut m, t.as_bytes()).unwrap();
        let now = m.component(comp).unwrap();
        assert_eq!((now.host, now.at), (before.host, before.at), "import {round}");
        assert_eq!((count(&m, kind), count(&m, "comp"), r.conflicts), (1, 1, 0), "import {round}");
        assert!(r.warnings.iter().any(|w| w.contains("stays where it is")), "import {round}: {:?}", r.warnings);
        no_host_is_missing(&m);
    }
}

/// The last import left no note of the host: the component keeps the one it has here.
fn one_without_a_known_host_is_not_deleted(kind: &'static str) {
    let mut p = Project::new(kind);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, p.file().as_bytes()).unwrap();
    let host = first(&m, kind);
    delete(&mut m, kind, host);
    let comp = first(&m, "comp");
    let before = m.component(comp).unwrap();
    let mut s = p.m.component(p.comps[2]).unwrap();
    s.host = on(kind, p.hosts[0]);
    p.m.update_component(p.comps[2], &s).unwrap();
    m.sql()
        .execute(&format!("UPDATE src_base SET vals=json_remove(vals, '$.host_{kind}') WHERE kind='comp'"), [])
        .unwrap();
    let t = p.file();
    for round in 0..2 {
        import_ifc(&mut m, t.as_bytes()).unwrap();
        assert_eq!(count(&m, "comp"), 1, "import {round}");
        assert_eq!(m.component(comp).unwrap().host, before.host, "import {round}");
        no_host_is_missing(&m);
    }
}

#[test]
fn a_component_without_a_known_slab_is_not_deleted() {
    one_without_a_known_host_is_not_deleted("slab");
}

#[test]
fn a_component_without_a_known_wall_is_not_deleted() {
    one_without_a_known_host_is_not_deleted("wall");
}

#[test]
fn a_component_the_file_moves_to_a_slab_deleted_here_stays() {
    one_moved_to_a_deleted_host_stays("slab");
}

#[test]
fn a_component_the_file_moves_to_a_wall_deleted_here_stays() {
    one_moved_to_a_deleted_host_stays("wall");
}
