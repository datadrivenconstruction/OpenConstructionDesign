// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A level at 3.0 m merged into one at 0.0 m: what stood on it keeps its place in the building.

use ddc_geom::gsolid::{Form, Frame, Section};
use ddc_geom::host::Host;
use ddc_geom::member::Shape;
use ddc_geom::nurbs::{clamped_knots, Surface, Trim};
use ddc_geom::{v2, v3};
use rusqlite::types::Value;

use crate::shell_elem::{ShellElemSpec, ShellKind, ShellLayer};
use crate::{
    CeilingSpec, CompHost, CompSpec, DimKind, DimRef, DimSpec, Error, FreeformSpec, GridKind, GridPattern, GridShellSpec,
    GridSupports, LayerSpec, Model, RoofKind, RoofSpec, ShellSide, SlabSpec, SolidSpec, TagHost, WallSpec,
};

fn base() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let to = m.add_level("G", 0.0).unwrap();
    let lv = m.add_level("L1", 3.0).unwrap();
    (m, lv, to)
}

fn wall(m: &mut Model, level: i64) -> i64 {
    let wall_type = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    m.add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
}

fn rows(m: &Model, t: &str) -> Vec<Vec<Value>> {
    let mut st = m.sql().prepare(&format!("SELECT * FROM {t} ORDER BY 1, 2")).unwrap();
    let n = st.column_count();
    let r = st.query_map([], |r| (0..n).map(|i| r.get(i)).collect::<Result<Vec<Value>, _>>()).unwrap();
    r.map(Result::unwrap).collect()
}

fn state(m: &Model, tables: &[&str]) -> Vec<Vec<Vec<Value>>> {
    tables.iter().map(|t| rows(m, t)).collect()
}

fn level_of(m: &Model, t: &str, id: i64) -> i64 {
    m.sql().query_row(&format!("SELECT level FROM {t} WHERE id=?1"), [id], |r| r.get(0)).unwrap()
}

#[test]
fn hosted_and_free_components_keep_their_place() {
    let (mut m, lv, to) = base();
    let w = wall(&mut m, lv);
    let slab_type = m.add_slab_type("Deck", &[LayerSpec { material: "Wood".into(), thickness: 0.2 }]).unwrap();
    let ring = || vec![(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)];
    let floor = m.add_slab(&SlabSpec { level: lv, slab_type, offset: 0.0, outer: ring(), holes: vec![] }).unwrap();
    let ceiling = m.add_ceiling(&CeilingSpec { level: lv, slab_type, height: 2.7, outer: ring(), holes: vec![] }).unwrap();
    let kind = RoofKind::Footprint { ring: ring(), slopes: vec![Some(30.0), None, None, None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level: lv, slab_type, offset: 4.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    let def = r#"{"name":"Plug","category":"generic","host":"face","unit":"mm","params":[],
        "types":[{"name":"Std","values":{}}],"forms":[
        {"name":"Body","extrude":{"rect":[-200,-100,200,100]},"z":[0,300],"material":"Steel"}]}"#;
    let p = crate::family_compose::prepare_text(def);
    assert!(p.ok(), "{}", p.problems_text());
    let family = m.define_family_json(&p.def.to_string()).unwrap().unwrap().0;
    let ctype = m.comp_types(family).unwrap()[0].0;
    let hosts = [CompHost::None, CompHost::Wall(w), CompHost::Floor(floor), CompHost::Ceiling(ceiling), CompHost::roof(roof)];
    let comps: Vec<i64> = hosts
        .iter()
        .map(|h| {
            let mut s = CompSpec::at(lv, ctype, 2.0, 2.0);
            (s.at, s.host) = ((2.0, if matches!(h, CompHost::Wall(_)) { 0.1 } else { 2.0 }, 0.5), *h);
            m.add_component(&s).unwrap()
        })
        .collect();
    let places = |m: &Model| -> Vec<(f64, f64, f64)> {
        comps.iter().map(|c| m.component_quantities(*c).unwrap().placement.origin).collect()
    };
    let (was, before) = (places(&m), rows(&m, "comp"));
    assert!((was[0].2 - 3.5).abs() < 1e-9 && (was[1].2 - 3.5).abs() < 1e-9, "{was:?}");
    m.delete_level_into(lv, to).unwrap();
    for (host, (a, b)) in hosts.iter().zip(was.iter().zip(places(&m))) {
        assert!((a.0 - b.0).abs() + (a.1 - b.1).abs() + (a.2 - b.2).abs() < 1e-6, "{host:?}: {a:?} became {b:?}");
    }
    m.assert_integrity();
    m.undo().unwrap();
    assert_eq!(rows(&m, "comp"), before);
}

/// A door in a wall over two storeys, tagged on both plans: one tag is left on the plan that stays.
#[test]
fn a_door_tagged_on_both_plans_keeps_one_tag() {
    let (mut m, lv, to) = base();
    let wall_type = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let tall = WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: to, base_offset: 0.0, height: 6.0, wall_type, offset0: None };
    let w = m.add_wall(&tall).unwrap();
    let hole = crate::OpeningSpec { kind: "door".into(), along: 2.0, width: 1.0, sill: 3.0, height: 2.1 };
    let door = TagHost::Opening(m.add_opening(w, &hole).unwrap());
    let stays = m.tag_element(to, door, false).unwrap();
    m.tag_element(lv, door, false).unwrap();
    // tagged on the upper plan only: this tag comes along
    let comes = m.tag_element(lv, TagHost::Wall(w), false).unwrap();
    assert_eq!(m.tags(lv).unwrap().len(), 2);
    let before = rows(&m, "dim");
    m.delete_level_into(lv, to).unwrap();
    let left: Vec<i64> = m.tags(to).unwrap().iter().map(|t| t.id).collect();
    assert_eq!(left, [stays, comes]);
    m.assert_integrity();
    m.undo().unwrap();
    assert_eq!(rows(&m, "dim"), before);
}

#[test]
fn dimensions_and_tags_move_with_the_level_and_go_with_a_deleted_one() {
    let (mut m, lv, to) = base();
    let w = wall(&mut m, lv);
    let dim = |level| DimSpec {
        level,
        kind: DimKind::Linear,
        refs: vec![DimRef::Point((0.0, 0.0)), DimRef::Point((4.0, 0.0))],
        dir: (1.0, 0.0),
        side: 1.0,
        offset: 0.5,
        tier: -1,
        auto: false,
    };
    m.add_dim(&dim(lv)).unwrap();
    m.tag_element(lv, TagHost::Wall(w), false).unwrap();
    let before = rows(&m, "dim");
    m.delete_level_into(lv, to).unwrap();
    assert_eq!((m.dims(to).unwrap().len(), m.tags(to).unwrap().len()), (1, 1));
    m.undo().unwrap();
    assert_eq!(rows(&m, "dim"), before);

    let bare = m.add_level("L2", 6.0).unwrap();
    m.add_dim(&dim(bare)).unwrap();
    let before = rows(&m, "dim");
    m.delete_level(bare).unwrap();
    assert_eq!(rows(&m, "dim").len(), 2);
    let again = m.add_level("L3", 9.0).unwrap();
    assert!(m.dims(again).unwrap().is_empty(), "a new level starts without dimensions");
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(rows(&m, "dim"), before);
}

#[test]
fn bodies_and_surfaces_keep_their_height() {
    let (mut m, lv, to) = base();
    let solid = m
        .add_solid(&SolidSpec {
            level: lv,
            name: "box".into(),
            void: false,
            material: "Concrete".into(),
            ifc: None,
            frame: Frame::default(),
            form: Form::Extrusion {
                profile: Section::polygon(vec![v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)]),
                start: 0.0,
                end: 1.0,
            },
        })
        .unwrap();
    let knots = clamped_knots(2, 1);
    let ctrl = vec![v3(0.0, 0.0, 1.0), v3(0.0, 4.0, 1.0), v3(4.0, 0.0, 1.0), v3(4.0, 4.0, 2.0)];
    let surface = Surface::new(1, 1, knots.clone(), knots, 2, 2, ctrl, vec![1.0; 4]).unwrap();
    let free = m
        .add_freeform(&FreeformSpec {
            level: lv,
            name: "Canopy".into(),
            material: "Glulam".into(),
            surface: surface.clone(),
            thickness: 0.0,
            side: ShellSide::Normal,
            trim: Trim::default(),
            origin: "points".into(),
        })
        .unwrap();
    let shell = m
        .add_shell_elem(&ShellElemSpec {
            level: lv,
            kind: ShellKind::Slab,
            name: "Skin".into(),
            host: Some(free),
            orphan: false,
            surface,
            trim: Trim::default(),
            side: ShellSide::Normal,
            layers: vec![ShellLayer { name: "Deck".into(), material: "Wood".into(), thickness: 0.1 }],
            openings: vec![],
        })
        .unwrap();
    let member_type = m.add_member_type("CHS 88.9x5", &Shape::Pipe { d: 0.0889, t: 0.005 }, "S355").unwrap();
    let grid = m
        .add_gridshell(&GridShellSpec {
            level: lv,
            kind: GridKind::ALL[0],
            host: Host::plane_at(v3(10.0, 0.0, 2.0), 6.0, 6.0, 0.0).unwrap(),
            pattern: GridPattern::Quad,
            nu: 3,
            nv: 3,
            supports: GridSupports::Edges,
            member_type,
            edge_type: None,
            node_d: 0.0,
        })
        .unwrap();
    m.sql().execute("INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,'Furniture','Chair',x'',x'')", [lv]).unwrap();

    match m.delete_level(lv) {
        Err(Error::Referenced { by, .. }) => {
            for t in super::HELD.iter().filter(|t| **t != "steel_conn") {
                assert!(by.iter().any(|b| b.0 == *t), "{t} holds its level: {by:?}");
            }
        }
        r => panic!("expected Referenced, got {r:?}"),
    }

    let heights = |m: &Model, z: f64| -> Vec<f64> {
        let q = m.solid_quantities(solid).unwrap().map(|_| ());
        assert!(q.is_some(), "the solid is measured");
        let s: f64 = m.sql().query_row("SELECT z0 FROM solid_qty WHERE solid=?1", [solid], |r| r.get(0)).unwrap();
        let top = |v: &Surface| z + v.ctrl()[3].z;
        let g = m.gridshell(grid).unwrap().host.axes().o.z + z;
        let n = m.gridshell_nodes(grid).unwrap()[0].p.z + z;
        vec![s, top(&m.freeform(free).unwrap().surface), top(&m.shell_elem(shell).unwrap().surface), g, n]
    };
    let tables = ["solid", "freeform", "shell_elem", "gridshell", "gridshell_node", "mesh"];
    let (was, before) = (heights(&m, 3.0), state(&m, &tables));
    m.delete_level_into(lv, to).unwrap();
    for (a, b) in was.iter().zip(heights(&m, 0.0)) {
        assert!((a - b).abs() < 1e-9, "{was:?}: {a} became {b}");
    }
    for (t, id) in [("solid", solid), ("freeform", free), ("shell_elem", shell), ("gridshell", grid), ("mesh", 1)] {
        assert_eq!(level_of(&m, t, id), to, "{t}");
    }
    m.undo().unwrap();
    assert_eq!(state(&m, &tables), before);
}

#[test]
fn a_group_instance_survives_a_merge_of_equal_heights() {
    let (mut m, lv, ground) = base();
    let same = m.add_level("L1b", 3.0).unwrap();
    let w = wall(&mut m, lv);
    let (_, inst) = m.group_create("Bay", &[("wall", w)]).unwrap();
    assert!(m.groups_lost_into(lv, same).unwrap().is_empty());
    assert_eq!(m.groups_lost_into(lv, ground).unwrap(), ["Bay"]);
    m.delete_level_into(lv, ground).unwrap();
    assert_eq!(m.group_of("wall", w).unwrap(), None);
    m.undo().unwrap();
    m.delete_level_into(lv, same).unwrap();
    assert_eq!(m.group_of("wall", w).unwrap(), Some(inst));
    m.undo().unwrap();
    assert_eq!(m.group_of("wall", w).unwrap(), Some(inst));
}
