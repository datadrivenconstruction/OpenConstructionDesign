// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use crate::elem::api;
use ddc_geom::wall_edit::JoinKind;
use ddc_model::{Error, LayerSpec, Model, SlabSpec, SweepHost, TypeScope, WallSpec};

struct Fx {
    m: Model,
    w: i64,
    w2: i64,
    wt: i64,
}

/// Two walls of one 250 mm brick type meeting at a corner on L0 (0 m), L1 at 3.2 m above.
fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L0", 0.0).unwrap();
    m.add_level("L1", 3.2).unwrap();
    let wt = m.add_wall_type("Brick", &[LayerSpec { material: "Brick".into(), thickness: 0.25 }]).unwrap();
    let spec = |a, b| WallSpec { a, b, level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    let w = m.add_wall(&spec((0.0, 0.0), (8.0, 0.0))).unwrap();
    let w2 = m.add_wall(&spec((8.0, 0.0), (8.0, 6.0))).unwrap();
    Fx { m, w, w2, wt }
}

fn get(m: &Model, id: i64, name: &str) -> String {
    api::own_value(m, "wall", id, name).and_then(|r| r.value).unwrap_or_else(|| panic!("wall.{name}"))
}

fn has(m: &Model, id: i64, name: &str) -> bool {
    api::own_value(m, "wall", id, name).is_some()
}

fn set(m: &mut Model, id: i64, name: &str, v: &str) -> Result<(), Error> {
    api::set(m, "wall", id, name, v, &TypeScope::Auto)
}

/// Every listed value of the wall: what an undo must give back.
fn rows(m: &Model, id: i64) -> Vec<String> {
    api::describe(m, "wall", id).unwrap().into_iter().map(|r| format!("{}={:?}", r.name, r.value)).collect()
}

/// A refused value names the way out and writes nothing.
fn refused(m: &mut Model, id: i64, name: &str, v: &str, says: &str) {
    let top = m.op_top().unwrap();
    let e = set(m, id, name, v).unwrap_err().to_string();
    assert!(e.contains(says), "{name} = {v}: '{e}' should say '{says}'");
    assert_eq!(m.op_top().unwrap(), top, "{name} = {v}: a refusal writes nothing");
}

fn top_z(m: &Model, id: i64, along: f64) -> f64 {
    m.wall_extent_at(id, &[along]).unwrap()[0].1
}

#[test]
fn a_wall_top_holds_to_a_level_with_an_offset_and_each_change_is_one_undo_step() {
    let Fx { mut m, w, .. } = fx();
    assert_eq!(get(&m, w, "top"), "none");
    assert!(!has(&m, w, "top_offset"), "no offset without a level");
    let start = rows(&m, w);
    set(&mut m, w, "top", "level L1").unwrap();
    assert_eq!(get(&m, w, "top"), "level L1");
    assert_eq!(get(&m, w, "top_offset"), "0");
    assert!((top_z(&m, w, 4.0) - 3.2).abs() < 1e-6);
    let at_level = rows(&m, w);
    set(&mut m, w, "top_offset", "-0.4").unwrap();
    assert!((top_z(&m, w, 4.0) - 2.8).abs() < 1e-6);
    refused(&mut m, w, "top_offset", "-3.5", "not above the base");
    refused(&mut m, w, "top", "level L0", "not above the base");
    refused(&mut m, w, "top", "level L9", "no level 'L9'");
    refused(&mut m, w, "top", "ceiling 3", "none, auto, level");
    // the same text again writes nothing
    let top = m.op_top().unwrap();
    set(&mut m, w, "top", "level L1").unwrap();
    assert_eq!(m.op_top().unwrap(), top);
    m.undo().unwrap();
    assert_eq!(rows(&m, w), at_level, "one undo takes the offset back");
    set(&mut m, w, "top", "none").unwrap();
    assert_eq!(get(&m, w, "top"), "none");
    assert!(!has(&m, w, "top_offset"));
    assert!((top_z(&m, w, 4.0) - 3.0).abs() < 1e-6, "none: the top at the wall's height");
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(rows(&m, w), start);
}

#[test]
fn auto_takes_the_roof_over_the_wall_else_the_level_above_and_a_slab_holds_top_or_base() {
    let Fx { mut m, w, w2, .. } = fx();
    set(&mut m, w2, "top", "auto").unwrap();
    assert_eq!(get(&m, w2, "top"), "level L1", "no roof: the level above");
    let l0: i64 = m.sql().query_row("SELECT id FROM level WHERE name='L0'", [], |r| r.get(0)).unwrap();
    let layer = |thickness| LayerSpec { material: "Wood".into(), thickness };
    let rt = m.add_slab_type("Roof", &[layer(0.2)]).unwrap();
    let kind = ddc_model::RoofKind::Footprint {
        ring: vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 7.0), (-1.0, 7.0)],
        slopes: vec![Some(30.0), None, Some(30.0), None],
        mansard: None,
    };
    let r = m.add_roof(&ddc_model::RoofSpec { level: l0, slab_type: rt, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    if m.wall_top_roof(w).unwrap().is_some() {
        m.detach_wall_top(w).unwrap();
    }
    assert_eq!(get(&m, w, "top"), "none");
    set(&mut m, w, "top", "auto").unwrap();
    assert_eq!(get(&m, w, "top"), format!("roof {r}"));
    assert_eq!(m.wall_top_roof(w).unwrap(), Some(r));
    // a roof and a level are both left for a slab
    let st = m.add_slab_type("Slab", &[layer(0.25)]).unwrap();
    let outer = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 7.0), (-1.0, 7.0)];
    let s = m.add_slab(&SlabSpec { level: l0, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    set(&mut m, w, "base", &format!("slab {s}")).unwrap();
    assert_eq!(get(&m, w, "base"), format!("slab {s}"));
    assert_eq!(get(&m, w, "top"), format!("roof {r}"), "the base leaves the top as it is");
    refused(&mut m, w, "base", "slab 9999", "no slab 9999");
    refused(&mut m, w, "top", "roof 9999", "no roof 9999");
    set(&mut m, w, "base", "level").unwrap();
    assert_eq!(get(&m, w, "base"), "level");
    m.undo().unwrap();
    assert_eq!(get(&m, w, "base"), format!("slab {s}"));
}

#[test]
fn a_wall_profile_is_an_outline_or_a_gable_and_holds_the_top_until_it_goes() {
    let Fx { mut m, w, .. } = fx();
    assert_eq!(get(&m, w, "profile"), "none");
    let start = rows(&m, w);
    set(&mut m, w, "profile", "gable 1.5").unwrap();
    assert_eq!(get(&m, w, "profile"), "[[0,0],[8,0],[8,3],[4,4.5],[0,3]]");
    assert_eq!(get(&m, w, "top"), "profile");
    assert!((top_z(&m, w, 4.0) - 4.5).abs() < 1e-6, "the peak in the middle");
    refused(&mut m, w, "top", "level L1", "set profile none first");
    refused(&mut m, w, "profile", "[[0,0],[9,0],[0,3]]", "outside the wall");
    refused(&mut m, w, "profile", "[[0,0],[8,0]]", "three points");
    refused(&mut m, w, "profile", "gable -1", "more than 0 m");
    set(&mut m, w, "profile", "[[0,0],[8,0],[8,3.5],[0,3]]").unwrap();
    assert_eq!(get(&m, w, "top"), "profile");
    set(&mut m, w, "profile", "none").unwrap();
    assert_eq!((get(&m, w, "profile"), get(&m, w, "top")), ("none".into(), "none".into()));
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(get(&m, w, "profile"), "[[0,0],[8,0],[8,3],[4,4.5],[0,3]]", "one undo per change");
    m.undo().unwrap();
    assert_eq!(rows(&m, w), start);
}

#[test]
fn new_layers_give_the_wall_its_own_type_and_never_change_the_other_walls() {
    let Fx { mut m, w, w2, wt } = fx();
    let types = |m: &Model| m.wall_type_usage().unwrap().len();
    let wtype = |m: &Model, id: i64| crate::edit3d::grips::wall_spec(m, id).unwrap().wall_type;
    let n = types(&m);
    assert_eq!(get(&m, w, "layers"), r#"[["Brick",0.25]]"#);
    let two = r#"[["Brick",0.25],["Insulation",0.1]]"#;
    set(&mut m, w, "layers", two).unwrap();
    // a material is written by the project's own name for it
    assert_eq!(get(&m, w, "layers"), r#"[["Brick",0.25],["insulation",0.1]]"#);
    assert_eq!(get(&m, w2, "layers"), r#"[["Brick",0.25]]"#, "the other wall keeps its type");
    assert_eq!(types(&m), n + 1);
    let new = wtype(&m, w);
    assert_ne!(new, wt);
    let name = m.wall_type_usage().unwrap().into_iter().find(|u| u.id == new).unwrap().name;
    assert_eq!(name, "Brick 350 mm");
    // the same layers on the second wall take that type, no third one
    set(&mut m, w2, "layers", two).unwrap();
    assert_eq!((wtype(&m, w2), types(&m)), (new, n + 1));
    m.undo().unwrap();
    assert_eq!(wtype(&m, w2), wt);
    // a type only this wall uses changes in place, its thickness in the name follows
    set(&mut m, w, "layers", r#"[["Brick",0.25],["Insulation",0.15]]"#).unwrap();
    assert_eq!((wtype(&m, w), types(&m)), (new, n + 1));
    let name = m.wall_type_usage().unwrap().into_iter().find(|u| u.id == new).unwrap().name;
    assert_eq!(name, "Brick 400 mm");
    refused(&mut m, w, "layers", "[]", "at least one layer");
    refused(&mut m, w, "layers", r#"[["Brick",0]]"#, "more than 0");
    refused(&mut m, w, "layers", r#"[["Brick"]]"#, "layer 1");
    m.undo().unwrap();
    assert_eq!(get(&m, w, "layers"), r#"[["Brick",0.25],["insulation",0.1]]"#);
    m.undo().unwrap();
    assert_eq!((get(&m, w, "layers"), wtype(&m, w)), (r#"[["Brick",0.25]]"#.to_string(), wt));
}

#[test]
fn each_end_joins_by_its_own_rule_or_not_at_all() {
    let Fx { mut m, w, .. } = fx();
    assert_eq!((get(&m, w, "join_a"), get(&m, w, "join_b")), ("butt".into(), "butt".into()));
    set(&mut m, w, "join_b", "miter").unwrap();
    assert_eq!(m.wall_join(w, 1).unwrap().kind, JoinKind::Miter);
    set(&mut m, w, "join_a", "none").unwrap();
    assert!(!m.wall_join(w, 0).unwrap().allowed);
    assert_eq!(get(&m, w, "join_a"), "none");
    refused(&mut m, w, "join_a", "glue", "butt, miter, square or none");
    m.undo().unwrap();
    assert_eq!(get(&m, w, "join_a"), "butt");
    assert_eq!(get(&m, w, "join_b"), "miter");
}

#[test]
fn the_openings_list_adds_moves_and_deletes_in_one_undo_step() {
    let Fx { mut m, w, w2, .. } = fx();
    assert_eq!(get(&m, w, "openings"), "[]");
    set(&mut m, w, "openings", r#"[["door",1,0.9,0,2.1],["window",4,1.2,0.9,1.2]]"#).unwrap();
    let ids: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM opening WHERE wall=?1 ORDER BY id").unwrap();
        let v = st.query_map([w], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        v
    };
    assert_eq!(ids.len(), 2);
    let (d, win) = (ids[0], ids[1]);
    assert_eq!(get(&m, w, "openings"), format!(r#"[[{d},"door",1,0.9,0,2.1],[{win},"window",4,1.2,0.9,1.2]]"#));
    m.undo().unwrap();
    assert_eq!(get(&m, w, "openings"), "[]", "both came in one undo step");
    set(&mut m, w, "openings", r#"[["door",1,0.9,0,2.1],["window",4,1.2,0.9,1.2]]"#).unwrap();
    let ids: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM opening WHERE wall=?1 ORDER BY id").unwrap();
        let v = st.query_map([w], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        v
    };
    let d = ids[0];
    let both = get(&m, w, "openings");
    // the door moves and keeps its id, the window goes, a void comes
    set(&mut m, w, "openings", &format!(r#"[[{d},"door",2,0.9,0,2.1],["void",5,1,1,1]]"#)).unwrap();
    let now = get(&m, w, "openings");
    assert!(now.starts_with(&format!(r#"[[{d},"door",2,0.9,0,2.1],["#)), "{now}");
    assert!(now.ends_with(r#","void",5,1,1,1]]"#), "{now}");
    // the window's id may come back for the void: the window is gone by its kind
    assert!(!now.contains("window"), "{now}");
    refused(&mut m, w, "openings", &format!(r#"[[{d},"window",2,0.9,0,2.1]]"#), "delete it and add a window");
    refused(&mut m, w2, "openings", &format!(r#"[[{d},"door",2,0.9,0,2.1]]"#), "not in wall");
    refused(&mut m, w, "openings", r#"[["arch",1,1,1,1]]"#, "door, window or void");
    refused(&mut m, w, "openings", r#"[["door",1,0.9]]"#, "opening 1");
    m.undo().unwrap();
    assert_eq!(get(&m, w, "openings"), both);
}

#[test]
fn sweeps_and_reveals_run_along_one_wall_or_on_along_the_next() {
    let Fx { mut m, w, w2, .. } = fx();
    assert_eq!(get(&m, w, "sweeps"), "[]");
    let one = r#"[["sweep","base_100x20","left",0],["reveal","reveal_20x20","right",1.2]]"#;
    set(&mut m, w, "sweeps", one).unwrap();
    assert_eq!(get(&m, w, "sweeps"), one);
    assert_eq!(m.sweeps(None).unwrap().len(), 2);
    m.undo().unwrap();
    assert!(m.sweeps(None).unwrap().is_empty(), "both in one undo step");
    // a cornice along both walls is one sweep both walls list
    let chain = format!(r#"[["sweep","cornice_ovolo","left",2.7,0,0,[{w},{w2}]]]"#);
    set(&mut m, w, "sweeps", &chain).unwrap();
    let ids = m.sweeps(None).unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(m.sweep(ids[0]).unwrap().host, SweepHost::Walls(vec![w, w2]));
    assert_eq!(get(&m, w2, "sweeps"), chain);
    // left out on the second wall, it goes as a whole
    set(&mut m, w2, "sweeps", "[]").unwrap();
    assert!(m.sweeps(None).unwrap().is_empty());
    refused(&mut m, w, "sweeps", r#"[["sweep","base_100x20","up",0]]"#, "left or right");
    refused(&mut m, w, "sweeps", &format!(r#"[["sweep","base_100x20","left",0,0,0,[{w2}]]]"#), "sweep 1");
    assert!(set(&mut m, w, "sweeps", r#"[["sweep","no_such_profile","left",0]]"#).is_err());
    m.undo().unwrap();
    assert_eq!(get(&m, w, "sweeps"), chain);
}
