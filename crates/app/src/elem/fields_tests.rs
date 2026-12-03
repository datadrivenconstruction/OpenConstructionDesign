// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::super::api;
use super::super::matrix::ctx;
use super::super::{Cap, FAMILIES};
use super::*;
use crate::geom_props::tests::fixture;
use ddc_model::{ParamOrigin, TypeScope};

fn rows_text(m: &Model, table: &str, id: i64) -> Vec<String> {
    let rows = api::describe(m, table, id).unwrap();
    rows.iter().map(|r| format!("{}={:?}", r.name, r.value)).collect()
}

fn val(m: &Model, table: &str, id: i64, name: &str) -> String {
    let rows = api::describe(m, table, id).unwrap();
    rows.into_iter().find(|r| r.name == name).and_then(|r| r.value).unwrap_or_else(|| panic!("{table}.{name}"))
}

fn set(m: &mut Model, table: &str, id: i64, name: &str, v: &str) -> Result<(), Error> {
    api::set(m, table, id, name, v, &TypeScope::Auto)
}

/// Every stored value a person sees is settable, or names the reason and the way out.
#[test]
fn every_stored_property_is_editable_or_has_a_reason() {
    let mut open = vec![];
    println!("kind | read only before | read only now, all with a reason");
    for f in FAMILIES {
        let Cap::Yes(_) = f.params else { continue };
        let c = ctx(f.table);
        let m = &c.ed.model;
        let native: Vec<&str> =
            crate::geom_props::rows().iter().filter(|r| r.kind == f.table).flat_map(|r| r.fields.to_vec()).collect();
        let before = m
            .elem_params(f.table, c.id)
            .unwrap()
            .into_iter()
            .filter(|r| r.origin == ParamOrigin::Column && !native.contains(&r.name.as_str()))
            .count();
        let now: Vec<String> = api::describe(m, f.table, c.id)
            .unwrap()
            .into_iter()
            .filter(|r| r.origin == ParamOrigin::Column)
            .map(|r| r.name)
            .collect();
        println!("{} | {before} | {}", f.table, now.len());
        open.extend(now.iter().filter(|n| derived(f.table, n).is_none()).map(|n| format!("{}.{n}", f.table)));
    }
    for (table, name, _) in crate::geom_props::ELSEWHERE {
        let held = of(table).any(|f| f.name == *name || f.cols.contains(name));
        if !held && derived(table, name).is_none() {
            open.push(format!("{table}.{name} (panel)"));
        }
    }
    assert!(open.is_empty(), "neither editable nor explained: {open:#?}");
}

/// A shape too long to be listed has its reason under the name it is stored by.
#[test]
fn every_stored_shape_that_is_not_listed_has_a_reason() {
    let (mut seen, mut open) = (vec![], vec![]);
    for f in FAMILIES {
        let Cap::Yes(_) = f.params else { continue };
        let c = ctx(f.table);
        let m = &c.ed.model;
        let cols: Vec<String> = {
            let mut st = m.sql().prepare("SELECT name FROM pragma_table_info(?1)").unwrap();
            let r = st.query_map([f.table], |r| r.get(0)).unwrap();
            r.map(|x| x.unwrap()).collect()
        };
        for col in cols {
            let q = format!("SELECT typeof(\"{col}\"), length(\"{col}\") FROM {} WHERE id=?1", f.table);
            let (kind, len): (String, Option<i64>) =
                m.sql().query_row(&q, [c.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            if kind != "blob" && !(kind == "text" && len.unwrap_or(0) > 120) {
                continue;
            }
            seen.push(format!("{}.{col}", f.table));
            let held = api::listed_name(m, f.table, c.id, &col).is_some()
                || of(f.table).any(|x| x.cols.contains(&col.as_str()));
            if !held && derived(f.table, &col).is_none() {
                open.push(format!("{}.{col}", f.table));
            }
        }
    }
    assert!(seen.iter().any(|s| s == "mesh.positions"), "{seen:?}");
    assert!(open.is_empty(), "neither listed nor explained: {open:#?}");
}

#[test]
fn a_column_shown_under_another_name_is_really_listed() {
    for (table, cols, name) in COVERED {
        let c = ctx(table);
        let rows = api::describe(&c.ed.model, table, c.id).unwrap();
        assert!(rows.iter().any(|r| r.name == *name && r.editable), "{table}: {cols:?} as {name}");
    }
}

#[test]
fn every_property_takes_its_own_text_back_and_undoes() {
    let mut failed = vec![];
    for table in FIELDS.iter().map(|f| f.table).collect::<std::collections::BTreeSet<_>>() {
        let mut c = ctx(table);
        let (id, m) = (c.id, &mut c.ed.model);
        for f in of(table) {
            let Ok(text) = (f.get)(m, id) else { continue };
            let (before, top) = (rows_text(m, table, id), m.op_top().unwrap());
            if let Err(e) = set(m, table, id, f.name, &text) {
                failed.push(format!("{table}.{} = {text}: {e}", f.name));
                continue;
            }
            assert_eq!((f.get)(m, id).unwrap(), text, "{table}.{}", f.name);
            if m.op_top().unwrap() != top {
                m.undo().unwrap();
            }
            assert_eq!(rows_text(m, table, id), before, "{table}.{}", f.name);
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn new_values_change_one_property_and_undo_restores() {
    let cases: &[(&str, &str, &str)] = &[
        ("slab", "level", "E1 top"),
        ("slab", "slope", "[20,0,0.02,0]"),
        ("ceiling", "outer", "[[20,10],[27,10],[27,16],[20,16]]"),
        ("roof", "fascia", "0.3"),
        ("stair", "angle", "90"),
        ("stair", "origin", "[71,2]"),
        ("railing", "material", "Oak"),
        ("railing", "path", "[[80,0,0],[85,0,0]]"),
        ("wall", "bulge", "0.1"),
        ("col", "structural", "no"),
        ("col", "top_at", "[40.5,0]"),
        ("beam", "join_start", "miter"),
        ("curtain_wall", "name", "front"),
        ("mep_run", "dn", "40"),
        ("mep_run", "cap_end", "yes"),
        ("room", "number", "7"),
        ("shaft", "ring", "[[500,0],[503,0],[503,2],[500,2]]"),
        ("iso_footing", "steps", "[[1.5,1.5,0.5],[1,1,0.3]]"),
        ("raft", "edge_width", "0.5"),
        ("brace", "b", "[334,0,2.5]"),
        ("truss", "web", "warren"),
        ("beam_system", "layout", "fixed_count 5"),
        ("ramp", "landing", "1.8"),
        ("solid", "name", "body"),
        ("grid", "name", "Z9"),
        ("ref_plane", "a", "[410,1]"),
        ("comp", "mirror", "yes"),
    ];
    for (table, name, v) in cases {
        let mut fx = fixture();
        let id = fx.ids[table];
        let m = &mut fx.ed.model;
        let before = rows_text(m, table, id);
        set(m, table, id, name, v).unwrap_or_else(|e| panic!("{table}.{name}: {e}"));
        assert_ne!(rows_text(m, table, id), before, "{table}.{name}");
        assert_eq!(val(m, table, id, name), *v, "{table}.{name}");
        m.undo().unwrap();
        assert_eq!(rows_text(m, table, id), before, "{table}.{name}: undo");
    }
}

#[test]
fn a_slab_outline_keeps_the_id_the_hole_and_the_rest() {
    let mut fx = fixture();
    let (id, m) = (fx.ids["slab"], &mut fx.ed.model);
    let hole = vec![vec![(21.0, 1.0), (22.0, 1.0), (22.0, 2.0), (21.0, 2.0)]];
    let (outer, _) = slab_ring(m, id).unwrap();
    m.set_slab_boundary(id, &outer, &hole).unwrap();
    let slabs: i64 = m.sql().query_row("SELECT count(*) FROM slab", [], |r| r.get(0)).unwrap();
    let rest = |m: &Model| -> Vec<String> {
        rows_text(m, "slab", id).into_iter().filter(|t| !t.starts_with("outer=")).collect()
    };
    let (before, rings) = (rest(m), m.slab_rings(id).unwrap());
    set(m, "slab", id, "outer", "[[20,0],[28,0],[28,6],[20,6]]").unwrap();
    assert_eq!(rest(m), before);
    assert!(val(m, "slab", id, "outer").contains("[28,6]"));
    let now: i64 = m.sql().query_row("SELECT count(*) FROM slab", [], |r| r.get(0)).unwrap();
    assert_eq!(now, slabs);
    m.undo().unwrap();
    assert_eq!(m.slab_rings(id).unwrap(), rings);
    // the same call the vertex grips make
    set(m, "slab", id, "outer", "[[20,0],[28,0],[28,6],[20,6]]").unwrap();
    let by_tool = m.slab_rings(id).unwrap();
    m.undo().unwrap();
    let keep = slab_ring(m, id).unwrap().1;
    m.set_slab_boundary(id, &[(20.0, 0.0), (28.0, 0.0), (28.0, 6.0), (20.0, 6.0)], &keep).unwrap();
    assert_eq!(m.slab_rings(id).unwrap(), by_tool);
    m.undo().unwrap();
    let e = set(m, "slab", id, "outer", "[[23,3],[28,3],[28,6],[23,6]]").unwrap_err().to_string();
    assert!(e.contains("set holes first"), "{e}");
    assert_eq!(m.slab_rings(id).unwrap(), rings);
}

#[test]
fn a_roof_slope_is_the_panels_slope_and_undoes() {
    let mut fx = fixture();
    let (id, m) = (fx.ids["roof"], &mut fx.ed.model);
    let was = m.roof(id).unwrap();
    set(m, "roof", id, "slope", "40 deg").unwrap();
    let by_tool = m.roof(id).unwrap();
    assert_ne!(by_tool, was);
    m.undo().unwrap();
    assert_eq!(m.roof(id).unwrap(), was);
    let rows = crate::geom_props::multi_rows("roof");
    let row = rows.iter().find(|r| r.key == "geom_props.roof_slope").unwrap();
    (row.set)(m, id, 40f64.to_radians()).unwrap();
    assert_eq!(m.roof(id).unwrap(), by_tool);
    m.undo().unwrap();
    let e = set(m, "roof", id, "slope", "95").unwrap_err().to_string();
    assert!(e.contains("slopes"), "{e}");
}

#[test]
fn a_moved_roof_outline_keeps_the_slope_of_each_side() {
    let old = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
    let slopes = [Some(30.0), None, Some(20.0), None];
    let new = [(0.0, 0.0), (9.0, 0.0), (9.0, 6.0), (0.0, 6.0)];
    assert_eq!(slopes_on(&old, &slopes, &new), slopes);
    // a fifth corner: the cut edge has no old side
    let cut = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (4.0, 6.0), (0.0, 6.0)];
    assert_eq!(slopes_on(&old, &slopes, &cut), [Some(30.0), None, None, Some(20.0), None]);
    assert_eq!(slopes_on(&old, &[Some(25.0); 4], &cut), [Some(25.0); 5]);
}

#[test]
fn a_pipe_slope_is_percent_also_when_its_system_kind_is_unknown() {
    let mut fx = fixture();
    let (id, m) = (fx.ids["mep_run"], &mut fx.ed.model);
    let sys = m.mep_run(id).unwrap().system;
    let row = api::describe(m, "mep_run", id).unwrap().into_iter().find(|r| r.name == "mep.row.slope").unwrap();
    assert_eq!(row.unit, "%");
    set(m, "mep_run", id, "mep.row.slope", "2 %").unwrap();
    let s = m.mep_run(id).unwrap();
    // 6 m of pipe at 2 percent
    assert!((s.points[0].2 - s.points[1].2 - 0.12).abs() < 1e-9, "{:?}", s.points);
    m.undo().unwrap();
    m.sql().execute("UPDATE mep_system SET kind='domestic_cold_water' WHERE id=?1", [sys]).unwrap();
    set(m, "mep_run", id, "mep.row.slope", "1").unwrap();
    assert_eq!(m.mep_run(id).unwrap().slope, 1.0);
    assert_eq!(api::listed_name(m, "mep_run", id, "slope").as_deref(), Some("mep.row.slope"));
}

#[test]
fn a_stair_material_changes_alone() {
    let mut fx = fixture();
    let (id, ed) = (fx.ids["stair"], &mut fx.ed);
    let was = ed.model.stair(id).unwrap();
    set(&mut ed.model, "stair", id, "material", "Oak").unwrap();
    let mut want = was.clone();
    want.material = "Oak".into();
    assert_eq!(ed.model.stair(id).unwrap(), want);
    ed.model.undo().unwrap();
    assert_eq!(ed.model.stair(id).unwrap(), was);
    // the panel writes the same
    let f = find(&ed.model, "stair", id, "material").unwrap();
    crate::geom_props::commit_text(ed, f, id, "Oak".into());
    assert_eq!(ed.model.stair(id).unwrap(), want);
    assert!(set(&mut ed.model, "stair", id, "material", " ").is_err());
}

#[test]
fn a_refusal_says_what_to_do() {
    let mut fx = fixture();
    let (wall, roof, open) = (fx.ids["wall"], fx.ids["roof"], fx.ids["opening"]);
    let m = &mut fx.ed.model;
    let e = set(m, "wall", wall, "top_auto", "1").unwrap_err().to_string();
    assert!(e.contains("top_profile"), "{e}");
    let e = set(m, "opening", open, "wall", "2").unwrap_err().to_string();
    assert!(e.contains("along"), "{e}");
    let e = set(m, "wall", wall, "level", "attic").unwrap_err().to_string();
    assert!(e.contains("E1 top"), "{e}");
    let e = set(m, "roof", roof, "ring", "big").unwrap_err().to_string();
    assert!(e.contains("[[x,y],...]"), "{e}");
}
