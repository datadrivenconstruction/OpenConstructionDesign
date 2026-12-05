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
    assert!(COVERED.contains(&("strip_footing", &["ecc"], "offset")));
    for (table, cols, name) in COVERED {
        let c = ctx(table);
        let rows = api::describe(&c.ed.model, table, c.id).unwrap();
        assert!(rows.iter().any(|r| r.name == *name && r.editable), "{table}: {cols:?} as {name}");
    }
}

#[test]
fn every_property_takes_its_own_text_back_and_undoes() {
    let (mut failed, mut seen) = (vec![], 0);
    for table in FIELDS.iter().map(|f| f.table).collect::<std::collections::BTreeSet<_>>() {
        let mut c = ctx(table);
        let (id, m) = (c.id, &mut c.ed.model);
        for f in of(table) {
            let Ok(text) = (f.get)(m, id) else { continue };
            seen += 1;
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
    assert!(seen >= 100, "only {seen} properties were tried");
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
fn a_run_length_is_typed_like_any_row_and_is_one_undo_step() {
    let mut fx = fixture();
    let (id, m) = (fx.ids["mep_run"], &mut fx.ed.model);
    let len = |m: &ddc_model::Model| ddc_model::run_axis_length(&m.mep_run(id).unwrap());
    let was = len(m);
    set(m, "mep_run", id, "mep.row.length", "8 m").unwrap();
    assert!((len(m) - 8.0).abs() < 1e-6, "{}", len(m));
    m.undo().unwrap();
    assert!((len(m) - was).abs() < 1e-9);
}

#[test]
fn a_run_end_leg_is_turned_by_a_typed_angle_and_one_undo_step() {
    let mut fx = fixture();
    let (id, m) = (fx.ids["mep_run"], &mut fx.ed.model);
    let was = m.mep_run(id).unwrap();
    let before = ddc_model::end_heading(&was, false).expect("a run with a plan direction");
    set(m, "mep_run", id, "mep.row.angle", &format!("{}", before.to_degrees() + 90.0)).unwrap();
    let turned = ddc_model::end_heading(&m.mep_run(id).unwrap(), false).unwrap();
    let d = (turned - before - std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU);
    assert!(d < 1e-6 || (std::f64::consts::TAU - d) < 1e-6, "{turned} vs {before}");
    m.undo().unwrap();
    assert_eq!(m.mep_run(id).unwrap().points, was.points);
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

/// Which properties are still read only, by name: `--nocapture` prints them.
#[test]
fn each_read_only_property_is_absent_here_or_has_a_reason() {
    let mut bare_reason = vec![];
    for f in FAMILIES {
        let Cap::Yes(_) = f.params else { continue };
        let c = ctx(f.table);
        let rows = api::describe(&c.ed.model, f.table, c.id).unwrap();
        let editable = rows.iter().filter(|r| r.editable).count();
        let (mut absent, mut fixed) = (vec![], vec![]);
        for r in rows.iter().filter(|r| r.origin == ParamOrigin::Column) {
            match derived(f.table, &r.name) {
                Some(why) if why.starts_with("only ") => absent.push(r.name.as_str()),
                Some(_) => fixed.push(r.name.as_str()),
                None => bare_reason.push(format!("{}.{}", f.table, r.name)),
            }
        }
        println!("{} | editable {editable} | not on this one {absent:?} | fixed {fixed:?}", f.table);
    }
    assert!(bare_reason.is_empty(), "no reason: {bare_reason:?}");
}

fn add_set(m: &mut Model, like: i64, host: (&str, i64), layout: RebarLayout) -> i64 {
    let rtype = rebar_r(m, like).unwrap().rtype;
    let s = ddc_model::RebarSetSpec { host_kind: host.0.into(), host: host.1, rtype, layout, mark: None };
    m.add_rebar_sets(&[s]).unwrap()[0]
}

/// Sets `name`, sees only `want` differ, undoes, sees the old set.
fn edits_bars(m: &mut Model, id: i64, name: &str, v: &str, want: RebarLayout) {
    let was = rebar_r(m, id).unwrap();
    set(m, "rebar_set", id, name, v).unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut spec = was.clone();
    spec.layout = want;
    assert_eq!(rebar_r(m, id).unwrap(), spec, "{name}");
    assert_eq!(val(m, "rebar_set", id, name), v, "{name}");
    m.undo().unwrap();
    assert_eq!(rebar_r(m, id).unwrap(), was, "{name}: undo");
}

#[test]
fn every_kind_of_rebar_set_is_edited_in_place() {
    let mut c = ctx("rebar_set");
    let (long, m) = (c.id, &mut c.ed.model);
    let beam = rebar_r(m, long).unwrap().host;
    let slab: i64 = m.sql().query_row("SELECT id FROM slab ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
    let bar = |pos, shape, hooks, leg| RebarLayout::Long { pos, count: 2, shape, hooks, leg };
    let (n, h) = (RebarHook::None, RebarHook::H135);
    let (b, s) = (RebarPos::Bottom, RebarShape::Straight);
    edits_bars(m, long, "shape", "11", bar(b, RebarShape::L, (n, n), 0.0));
    edits_bars(m, long, "leg", "0.3", bar(b, s, (n, n), 0.3));
    edits_bars(m, long, "pos", "top", bar(RebarPos::Top, s, (n, n), 0.0));
    edits_bars(m, long, "hook_a", "135", bar(b, s, (h, n), 0.0));
    edits_bars(m, long, "hook_b", "135", bar(b, s, (n, h), 0.0));

    let ties = add_set(m, long, ("beam", beam), RebarLayout::Stirrup { rule: RebarPath::MaxSpacing(0.2), hook: n });
    let tie = |rule, hook| RebarLayout::Stirrup { rule, hook };
    edits_bars(m, ties, "rule", "fixed 12", tie(RebarPath::Fixed(12), n));
    edits_bars(m, ties, "rule", "zones 0.5 0.1 0.2", tie(RebarPath::Zones { end: 0.5, end_s: 0.1, mid_s: 0.2 }, n));
    edits_bars(m, ties, "hook_a", "135", tie(RebarPath::MaxSpacing(0.2), h));

    let rtype = rebar_r(m, long).unwrap().rtype;
    let other: i64 = m.sql().query_row("SELECT id FROM rebar_type WHERE id<>?1 LIMIT 1", [rtype], |r| r.get(0)).unwrap();
    let area = |faces, deg: f64, minor_type, minor_spacing| RebarLayout::Area {
        faces,
        angle: deg.to_radians(),
        spacing: 0.2,
        minor_type,
        minor_spacing,
    };
    let was = rebar_r(m, long).unwrap();
    set(m, "rebar_set", long, "rtype", &other.to_string()).unwrap();
    assert_eq!(rebar_r(m, long).unwrap(), ddc_model::RebarSetSpec { rtype: other, ..was.clone() });
    m.undo().unwrap();
    assert_eq!(rebar_r(m, long).unwrap(), was);
    let mesh = add_set(m, long, ("slab", slab), area(RebarFaces::Both, 0.0, rtype, 0.2));
    edits_bars(m, mesh, "pos", "top", area(RebarFaces::Top, 0.0, rtype, 0.2));
    edits_bars(m, mesh, "angle", "45", area(RebarFaces::Both, 45.0, rtype, 0.2));
    edits_bars(m, mesh, "rtype2", &other.to_string(), area(RebarFaces::Both, 0.0, other, 0.2));
    edits_bars(m, mesh, "spacing2", "0.15", area(RebarFaces::Both, 0.0, rtype, 0.15));

    let free = |a, b| RebarLayout::Free { a, b, hooks: (n, n) };
    let (p, q, r) = ((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.5, 0.0, 0.0));
    let one = add_set(m, long, ("beam", beam), free(p, q));
    edits_bars(m, one, "b", "[1.5,0,0]", free(p, r));
    edits_bars(m, one, "a", "[0.5,0,0]", free((0.5, 0.0, 0.0), q));
}

#[test]
fn a_refused_bar_value_says_why_and_changes_nothing() {
    let mut c = ctx("rebar_set");
    let (id, m) = (c.id, &mut c.ed.model);
    let was = rebar_r(m, id).unwrap();
    for (name, v, says) in [
        ("hook_a", "60", "90, 135 or 180"),
        ("shape", "51", "00, 11, 21"),
        ("pos", "left", "bottom"),
        ("leg", "-1", "leg must be"),
        ("angle", "30", "area mesh"),
        ("rule", "max 0.1", "stirrups"),
        ("rtype", "99999", "rebar type 99999 not found"),
        ("layout", "area", "place a new set"),
        ("host", "1", "place a new set"),
    ] {
        let e = set(m, "rebar_set", id, name, v).unwrap_err().to_string();
        assert!(e.contains(says), "{name}: {e}");
        assert_eq!(rebar_r(m, id).unwrap(), was, "{name}");
    }
}

#[test]
fn a_wall_top_is_put_under_a_roof_and_taken_off() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L0", 0.0).unwrap();
    let layer = |thickness| ddc_model::LayerSpec { material: "Wood".into(), thickness };
    let st = m.add_slab_type("Roof", &[layer(0.2)]).unwrap();
    let wt = m.add_wall_type("W", &[layer(0.2)]).unwrap();
    let w = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (0.0, 6.0),
            level: l,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    let kind = RoofKind::Footprint {
        ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
        slopes: vec![Some(45.0), None, Some(45.0), None],
        mansard: None,
    };
    let r = m
        .add_roof(&ddc_model::RoofSpec { level: l, slab_type: st, offset: 3.0, overhang: 0.0, fascia: 0.0, kind })
        .unwrap();
    if m.wall_top_roof(w).unwrap().is_some() {
        m.detach_wall_top(w).unwrap();
    }
    assert_eq!(val(&m, "wall", w, "top_roof"), "none");
    set(&mut m, "wall", w, "top_roof", &format!("roof:{r}")).unwrap();
    assert_eq!(m.wall_top_roof(w).unwrap(), Some(r));
    let top = m.wall_top_profile(w).unwrap();
    assert_eq!(top.as_ref().map(Vec::len), Some(3));
    m.undo().unwrap();
    assert_eq!((m.wall_top_roof(w).unwrap(), m.wall_top_profile(w).unwrap()), (None, None));
    m.attach_wall_top(w, r).unwrap();
    assert_eq!(m.wall_top_profile(w).unwrap(), top);
    set(&mut m, "wall", w, "top_roof", "none").unwrap();
    assert_eq!((m.wall_top_roof(w).unwrap(), m.wall_top_profile(w).unwrap()), (None, None));
    let e = set(&mut m, "wall", w, "top_roof", "9999").unwrap_err().to_string();
    assert!(e.contains("no roof 9999"), "{e}");
}

#[test]
fn a_stair_becomes_a_spiral_and_back() {
    let mut fx = fixture();
    let (id, m) = (fx.ids["stair"], &mut fx.ed.model);
    let was = m.stair(id).unwrap();
    assert_eq!(val(m, "stair", id, "spiral"), "none");
    set(m, "stair", id, "spiral", "[1.5,0.3,290]").unwrap();
    let mut want = was.clone();
    want.shape = StairShape::Spiral { radius: 1.5, core: 0.3, turn: 290f64.to_radians() };
    assert_eq!(m.stair(id).unwrap(), want);
    assert_eq!(val(m, "stair", id, "spiral"), "[1.5,0.3,290]");
    let e = set(m, "stair", id, "spiral", "none").unwrap_err().to_string();
    assert!(e.contains("stair_shape"), "{e}");
    m.undo().unwrap();
    assert_eq!(m.stair(id).unwrap(), was);
    let e = set(m, "stair", id, "spiral_r", "2").unwrap_err().to_string();
    assert!(e.contains("set spiral"), "{e}");
}

/// A 10 x 6 m ring of 3 m walls under a roof at 3 m: slopes per edge as given. Walls the roof
/// took by its rule are let go, so each test starts with none attached.
fn roofed(slopes: Vec<Option<f64>>) -> (Model, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L0", 0.0).unwrap();
    let layer = |thickness| ddc_model::LayerSpec { material: "Wood".into(), thickness };
    let st = m.add_slab_type("Roof", &[layer(0.2)]).unwrap();
    let wt = m.add_wall_type("W", &[layer(0.2)]).unwrap();
    let c = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let walls: Vec<i64> = (0..4)
        .map(|k| {
            let s = WallSpec { a: c[k], b: c[(k + 1) % 4], level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            m.add_wall(&s).unwrap()
        })
        .collect();
    let kind = RoofKind::Footprint { ring: c.to_vec(), slopes, mansard: None };
    let r = m
        .add_roof(&ddc_model::RoofSpec { level: l, slab_type: st, offset: 3.0, overhang: 0.5, fascia: 0.0, kind })
        .unwrap();
    for &w in &walls {
        if m.wall_top_roof(w).unwrap().is_some() {
            m.detach_wall_top(w).unwrap();
        }
    }
    (m, r, walls)
}

/// The same outlines in the same order; each may start at another corner or run the other way.
fn same_rings(a: &str, b: &str) -> bool {
    let (a, b): (Vec<Vec<P2>>, Vec<Vec<P2>>) = (read(a).unwrap(), read(b).unwrap());
    let same = |x: &[P2], y: &[P2]| {
        let n = x.len();
        let near = |p: P2, q: P2| (p.0 - q.0).hypot(p.1 - q.1) < 1e-6;
        let at = |k: usize, d: bool, i: usize| y[if d { (k + i) % n } else { (k + n - i % n) % n }];
        n == y.len() && (0..n).any(|k| [true, false].iter().any(|&d| (0..n).all(|i| near(x[i], at(k, d, i)))))
    };
    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| same(x, y))
}

fn edge_slopes(m: &Model, id: i64) -> Vec<Option<f64>> {
    match m.roof(id).unwrap().kind {
        RoofKind::Footprint { slopes, .. } => slopes,
        k => panic!("outline roof, not {k:?}"),
    }
}

#[test]
fn a_roof_form_is_one_word_that_keeps_its_slope_and_undoes() {
    let (mut m, r, _) = roofed(vec![Some(35.0); 4]);
    assert_eq!(val(&m, "roof", r, "form"), "hip");
    set(&mut m, "roof", r, "form", "gable").unwrap();
    // the long sides slope at the roof's own 35 degrees, the short ends are gables
    assert_eq!(edge_slopes(&m, r), [Some(35.0), None, Some(35.0), None]);
    assert_eq!(val(&m, "roof", r, "form"), "gable");
    m.undo().unwrap();
    assert_eq!(edge_slopes(&m, r), [Some(35.0); 4]);
    set(&mut m, "roof", r, "form", "shed 12").unwrap();
    assert_eq!(edge_slopes(&m, r).iter().flatten().collect::<Vec<_>>(), [&12.0]);
    assert_eq!(val(&m, "roof", r, "form"), "shed");
    set(&mut m, "roof", r, "form", "mansard").unwrap();
    assert!(matches!(m.roof(r).unwrap().kind, RoofKind::Footprint { mansard: Some(_), .. }));
    assert_eq!(val(&m, "roof", r, "form"), "mansard");
    // edges set one by one are a custom roof; the same form again leaves each edge's angle
    set(&mut m, "roof", r, "slopes", "[30,null,45,null]").unwrap();
    set(&mut m, "roof", r, "mansard", "none").unwrap();
    assert_eq!(val(&m, "roof", r, "form"), "gable");
    let top = m.op_top().unwrap();
    set(&mut m, "roof", r, "form", "gable").unwrap();
    assert_eq!((edge_slopes(&m, r), m.op_top().unwrap()), (vec![Some(30.0), None, Some(45.0), None], top));
    for bad in ["custom", "dome", "gable 95", "gable 30 deg extra"] {
        let e = set(&mut m, "roof", r, "form", bad).unwrap_err().to_string();
        assert!(e.contains("gable, hip, shed"), "{bad}: {e}");
    }
    assert_eq!(m.op_top().unwrap(), top);
}

#[test]
fn a_roof_takes_its_openings_in_one_step_and_one_undo_gives_them_back() {
    let (mut m, r, _) = roofed(vec![Some(30.0), None, Some(30.0), None]);
    let area = |m: &Model| m.roof_quantities(r).unwrap().geom.plan_area;
    let (a0, top) = (area(&m), m.op_top().unwrap());
    assert_eq!(val(&m, "roof", r, "openings"), "[]");
    let two = "[[[2,2],[3,2],[3,3],[2,3]],[[6,1.5],[8,1.5],[8,2.5],[6,2.5]]]";
    set(&mut m, "roof", r, "openings", two).unwrap();
    assert_eq!(m.host_openings(ddc_model::OpeningHost::Roof(r)).unwrap().len(), 2);
    assert!((a0 - area(&m) - 3.0).abs() < 1e-6, "plan area {a0} -> {}", area(&m));
    assert!(same_rings(&val(&m, "roof", r, "openings"), two));
    // still one roof: stair exits are holes in it, not pieces
    assert_eq!(m.sql().query_row("SELECT count(*) FROM roof", [], |x| x.get::<_, i64>(0)).unwrap(), 1);
    m.undo().unwrap();
    assert_eq!((val(&m, "roof", r, "openings"), m.op_top().unwrap()), ("[]".to_string(), top));
    assert!((area(&m) - a0).abs() < 1e-9);
    // a dormer cut is its own list and stays when the openings change
    set(&mut m, "roof", r, "dormers", "[[[4,0.5],[5,0.5],[5,1.5],[4,1.5]]]").unwrap();
    set(&mut m, "roof", r, "openings", two).unwrap();
    set(&mut m, "roof", r, "openings", "[]").unwrap();
    assert_eq!(val(&m, "roof", r, "openings"), "[]");
    assert!(same_rings(&val(&m, "roof", r, "dormers"), "[[[4,0.5],[5,0.5],[5,1.5],[4,1.5]]]"));
    // an outline off the roof is refused by number and nothing is written
    let top = m.op_top().unwrap();
    let e = set(&mut m, "roof", r, "openings", "[[[2,2],[3,2],[3,3]],[[20,20],[21,20],[21,21]]]").unwrap_err().to_string();
    assert!(e.contains("opening 2"), "{e}");
    let e = set(&mut m, "roof", r, "openings", "[[[2,2],[3,2]]]").unwrap_err().to_string();
    assert!(e.contains("three points"), "{e}");
    assert_eq!((val(&m, "roof", r, "openings"), m.op_top().unwrap()), ("[]".to_string(), top));
}

#[test]
fn the_walls_under_a_roof_follow_it_in_one_step() {
    let (mut m, r, walls) = roofed(vec![Some(45.0), None, Some(45.0), None]);
    assert_eq!(val(&m, "roof", r, "walls"), "[]");
    let top = m.op_top().unwrap();
    set(&mut m, "roof", r, "walls", "under").unwrap();
    for &w in &walls {
        assert_eq!(m.wall_top_roof(w).unwrap(), Some(r), "wall {w}");
    }
    // the gable ends rise to the ridge
    assert_eq!(m.wall_top_profile(walls[1]).unwrap().map(|p| p.len()), Some(3));
    m.undo().unwrap();
    assert_eq!(m.op_top().unwrap(), top);
    assert!(walls.iter().all(|&w| m.wall_top_roof(w).unwrap().is_none()));
    set(&mut m, "roof", r, "walls", &format!("[{}]", walls[1])).unwrap();
    assert_eq!(val(&m, "roof", r, "walls"), format!("[{}]", walls[1]));
    // `under` adds to what follows the roof; a list is the whole set
    set(&mut m, "roof", r, "walls", "under").unwrap();
    set(&mut m, "roof", r, "walls", &format!("[{},{}]", walls[0], walls[2])).unwrap();
    assert_eq!(val(&m, "roof", r, "walls"), format!("[{},{}]", walls[0], walls[2]));
    set(&mut m, "roof", r, "walls", "none").unwrap();
    assert_eq!(val(&m, "roof", r, "walls"), "[]");
    let e = set(&mut m, "roof", r, "walls", "[999]").unwrap_err().to_string();
    assert!(e.contains("wall 999"), "{e}");
}
