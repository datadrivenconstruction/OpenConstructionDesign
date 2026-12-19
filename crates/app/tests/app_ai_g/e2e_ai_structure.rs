// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Structural requests from the chat, sent as a model sends them (scripted tool calls, the slips
//! a model makes included), then read back by one structural sanity check: every member end
//! meets a node or bearing, every floor above the ground stands on something, nothing is placed
//! twice, and every section is sane for its span.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_model::{MemberShape, Model, WallSpec};
use e2e_ai_common::*;
use serde_json::{json, Value as J};
use std::collections::HashMap;

type P = (f64, f64, f64);

/// Ends this close meet, m.
const TOL: f64 = 0.03;

struct Bar {
    kind: &'static str,
    id: i64,
    a: P,
    b: P,
    section: Option<(String, MemberShape, String)>,
}

struct Bearing {
    a: (f64, f64),
    b: (f64, f64),
    half: f64,
    z0: f64,
    z1: f64,
}

struct Floor {
    id: i64,
    top: f64,
    thick: f64,
    lo: (f64, f64),
    hi: (f64, f64),
}

fn rows<T>(m: &Model, sql: &str, f: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Vec<T> {
    let mut st = m.sql().prepare(sql).unwrap();
    let v = st.query_map([], |r| f(r)).unwrap().collect::<Result<Vec<T>, _>>().unwrap();
    v
}

fn dist(a: P, b: P) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt()
}

/// Distance from `p` to the segment `a`-`b`.
fn off(a: P, b: P, p: P) -> f64 {
    let d = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
    let l2 = d.0 * d.0 + d.1 * d.1 + d.2 * d.2;
    let t = if l2 < 1e-12 { 0.0 } else { (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1 + (p.2 - a.2) * d.2) / l2).clamp(0.0, 1.0) };
    dist(p, (a.0 + d.0 * t, a.1 + d.1 * t, a.2 + d.2 * t))
}

fn plan_off(w: &Bearing, p: P) -> f64 {
    off((w.a.0, w.a.1, 0.0), (w.b.0, w.b.1, 0.0), (p.0, p.1, 0.0))
}

fn steel(material: &str) -> bool {
    let m = material.to_lowercase();
    m.contains("steel") || (m.starts_with('s') && m.chars().nth(1).is_some_and(|c| c.is_ascii_digit()))
}

/// What is wrong with a section for a member of `length`, if anything.
fn size_fault(kind: &str, length: f64, s: &(String, MemberShape, String)) -> Option<String> {
    let (name, shape, material) = s;
    if matches!(shape, MemberShape::Rect { .. } | MemberShape::Circle { .. }) && steel(material) && shape.area() > 0.01 {
        return Some(format!("{name} is a solid steel bar of {:.3} m2", shape.area()));
    }
    let (b, h) = shape.size();
    match kind {
        "column" if length / b.max(h) > 45.0 => Some(format!("{name} column {length:.2} m tall is too slender")),
        "beam" if !(3.5..=45.0).contains(&(length / h)) => {
            Some(format!("{name} beam over {length:.2} m: span over depth {:.1}", length / h))
        }
        _ => None,
    }
}

/// The structural sanity check: one line per fault.
fn faults(m: &Model) -> Vec<String> {
    let z: HashMap<i64, f64> = rows(m, "SELECT id, elevation FROM level", |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))).into_iter().collect();
    let lz = |id: i64| z[&id];
    let ground = z.values().copied().fold(f64::INFINITY, f64::min).min(0.0);
    let types: HashMap<i64, (String, MemberShape, String)> =
        rows(m, "SELECT id, name, shape, material FROM member_type", |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
        })
        .into_iter()
        .map(|(id, n, s, mat)| (id, (n, MemberShape::parse(&s).expect("a member section"), mat)))
        .collect();
    let mut bars = vec![];
    let cols = rows(m, "SELECT id, level, top_level, mtype, x, y, base_offset, top_offset, COALESCE(tx, x), COALESCE(ty, y) FROM col", |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, Option<i64>>(2)?,
            r.get::<_, i64>(3)?,
            (r.get::<_, f64>(4)?, r.get::<_, f64>(5)?, r.get::<_, f64>(6)?, r.get::<_, f64>(7)?),
            (r.get::<_, f64>(8)?, r.get::<_, f64>(9)?),
        ))
    });
    for (id, l, tl, t, (x, y, bo, to), top) in cols {
        let (a, b) = ((x, y, lz(l) + bo), (top.0, top.1, lz(tl.unwrap_or(l)) + to));
        bars.push(Bar { kind: "column", id, a, b, section: types.get(&t).cloned() });
    }
    for (kind, sql) in [
        ("beam", "SELECT id, level, mtype, ax, ay, az, bx, by, bz FROM beam WHERE bulge = 0"),
        ("brace", "SELECT id, level, mtype, ax, ay, az, bx, by, bz FROM brace"),
        ("truss", "SELECT id, level, chord_type, ax, ay, az, bx, by, bz FROM truss"),
    ] {
        let got = rows(m, sql, |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                (r.get::<_, f64>(3)?, r.get::<_, f64>(4)?, r.get::<_, f64>(5)?),
                (r.get::<_, f64>(6)?, r.get::<_, f64>(7)?, r.get::<_, f64>(8)?),
            ))
        });
        for (id, l, t, a, b) in got {
            let e = lz(l);
            bars.push(Bar { kind, id, a: (a.0, a.1, a.2 + e), b: (b.0, b.1, b.2 + e), section: types.get(&t).cloned() });
        }
    }
    let walls: Vec<Bearing> = rows(
        m,
        "SELECT w.level, w.ax, w.ay, w.bx, w.by, w.base_offset, w.height, \
         COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), 0.2) FROM wall w",
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                (r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?),
                (r.get::<_, f64>(5)?, r.get::<_, f64>(6)?, r.get::<_, f64>(7)?),
            ))
        },
    )
    .into_iter()
    .map(|(l, (ax, ay, bx, by), (bo, h, t))| Bearing { a: (ax, ay), b: (bx, by), half: t / 2.0, z0: lz(l) + bo, z1: lz(l) + bo + h })
    .collect();
    let floors: Vec<Floor> = rows(
        m,
        "SELECT s.id, s.level, s.offset, COALESCE((SELECT SUM(thickness) FROM slab_type_layer WHERE stype=s.stype), 0.2), \
         (SELECT min(x) FROM slab_vertex WHERE slab=s.id AND ring=0), (SELECT min(y) FROM slab_vertex WHERE slab=s.id AND ring=0), \
         (SELECT max(x) FROM slab_vertex WHERE slab=s.id AND ring=0), (SELECT max(y) FROM slab_vertex WHERE slab=s.id AND ring=0) FROM slab s",
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, f64>(3)?,
                (r.get::<_, f64>(4)?, r.get::<_, f64>(5)?, r.get::<_, f64>(6)?, r.get::<_, f64>(7)?),
            ))
        },
    )
    .into_iter()
    .map(|(id, l, o, t, (x0, y0, x1, y1))| Floor { id, top: lz(l) + o, thick: t, lo: (x0, y0), hi: (x1, y1) })
    .collect();

    let on_bar = |p: P, me: (&str, i64)| bars.iter().any(|b| (b.kind, b.id) != me && off(b.a, b.b, p) <= TOL);
    let in_wall = |p: P| walls.iter().any(|w| plan_off(w, p) <= w.half + TOL && p.2 >= w.z0 - TOL && p.2 <= w.z1 + TOL);
    let on_wall_top = |p: P| walls.iter().any(|w| plan_off(w, p) <= w.half + TOL && (p.2 - w.z1).abs() <= TOL);
    let over = |f: &Floor, p: P, margin: f64| {
        p.0 >= f.lo.0 - margin && p.0 <= f.hi.0 + margin && p.1 >= f.lo.1 - margin && p.1 <= f.hi.1 + margin
    };
    let in_floor = |p: P| floors.iter().any(|f| over(f, p, TOL) && p.2 >= f.top - f.thick - TOL && p.2 <= f.top + TOL);
    let on_ground = |p: P| (p.2 - ground).abs() <= TOL;

    let mut out = vec![];
    for (i, x) in bars.iter().enumerate() {
        for y in &bars[..i] {
            let same = (dist(x.a, y.a) < 0.01 && dist(x.b, y.b) < 0.01) || (dist(x.a, y.b) < 0.01 && dist(x.b, y.a) < 0.01);
            if x.kind == y.kind && same {
                out.push(format!("{} {} doubles {} {}", x.kind, x.id, y.kind, y.id));
            }
        }
        let me = (x.kind, x.id);
        let ends = [("a", x.a), ("b", x.b)];
        for (n, p) in ends {
            let held = match x.kind {
                "beam" => on_bar(p, me) || in_wall(p),
                "brace" => on_bar(p, me) || in_wall(p) || on_ground(p),
                "truss" => on_bar(p, me) || on_wall_top(p),
                // a column stands on the ground or on something and carries something
                _ if n == "a" => on_ground(p) || on_bar(p, me) || in_floor(p),
                _ => on_bar(p, me) || in_floor(p) || on_wall_top(p),
            };
            if !held {
                out.push(format!("{} {} end {n} at [{:.2}, {:.2}, {:.2}] meets nothing", x.kind, x.id, p.0, p.1, p.2));
            }
        }
        if let Some(f) = x.section.as_ref().and_then(|s| size_fault(x.kind, dist(x.a, x.b), s)) {
            out.push(format!("{} {}: {f}", x.kind, x.id));
        }
    }
    for f in floors.iter().filter(|f| f.top > ground + 0.5) {
        let under = |p: P| over(f, p, 0.5) && p.2 >= f.top - f.thick - 1.2 && p.2 <= f.top + TOL;
        let n = bars.iter().filter(|b| b.kind == "column" && over(f, b.b, 0.5) && b.b.2 >= f.top - f.thick - TOL && b.b.2 <= f.top + TOL).count()
            + bars.iter().filter(|b| b.kind == "beam" && under(b.a) && under(b.b)).count()
            + walls.iter().filter(|w| (w.z1 - f.top).abs() <= f.thick + TOL && over(f, (w.a.0, w.a.1, f.top), 0.5)).count();
        if n < 3 {
            out.push(format!("floor {} at {:.2} m stands on {n} supports", f.id, f.top));
        }
    }
    out
}

/// Runs the calls, applies the plan and returns the replies; every call but those in `may_fail`
/// must be taken.
fn build(ed: &mut Editor, calls: Vec<ddc_ai::fake::Script>, may_fail: &[usize]) -> Vec<(String, bool)> {
    let (mut s, p) = run(ed, calls);
    let r = tool_results(&p);
    for (i, (text, err)) in r.iter().enumerate() {
        assert!(!err || may_fail.contains(&i), "call {i} refused: {text}");
    }
    apply_and_check(&mut s, ed);
    r
}

pub fn sound(ed: &Editor) {
    let f = faults(&ed.model);
    assert!(f.is_empty(), "{} structural faults:\n{}", f.len(), f.join("\n"));
}

pub fn n(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn create(title: &str, cat: &str, items: Vec<J>) -> ddc_ai::fake::Script {
    tool("create_elements", json!({"title": title, "cat": cat, "items": items}))
}

fn level(name: &str, z: f64) -> ddc_ai::fake::Script {
    tool("create_level", json!({"title": name, "name": name, "elevation": z}))
}

fn member_type(name: &str, shape: &str, material: &str) -> ddc_ai::fake::Script {
    create("Types", "member_type", vec![json!({"name": name, "fields": {"shape": shape, "material": material}})])
}

/// "Steel portal frame warehouse 60 x 30 m, 6 m bays, 8 m eaves, purlins and bracing": no sizes
/// asked, purlins set on top of the rafters, X bracing in the end bays of walls and roof.
#[test]
fn portal_frame_warehouse_stands_connected() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ridge = |y: f64| 8.0 + 0.1 * if y <= 15.0 { y } else { 30.0 - y };
    let frames: Vec<f64> = (0..=10).map(|i| 6.0 * i as f64).collect();
    let cols = frames.iter().flat_map(|x| [json!({"at": [x, 0.0], "top_offset": 8.0}), json!({"at": [x, 30.0], "top_offset": 8.0})]).collect();
    let rafters = frames
        .iter()
        .flat_map(|x| [json!({"a": [x, 0.0, 8.0], "b": [x, 15.0, 9.5]}), json!({"a": [x, 15.0, 9.5], "b": [x, 30.0, 8.0]})])
        .collect();
    let mut calls = vec![create("Columns", "column", cols), create("Rafters", "beam", rafters)];
    for side in [0.0, 17.5] {
        let mut purlins = vec![];
        for k in 0..if side == 0.0 { 7 } else { 6 } {
            let y = side + 2.5 * k as f64;
            for x in &frames[..10] {
                // on top of the rafter: half its depth and half the purlin's above the axis
                purlins.push(json!({"a": [x, y, ridge(y) + 0.25], "b": [x + 6.0, y, ridge(y) + 0.25]}));
            }
        }
        calls.push(create("Purlins", "beam", purlins));
    }
    let mut braces = vec![];
    for x in [0.0, 54.0] {
        for y in [0.0, 30.0] {
            braces.push(json!({"a": [x, y, 0.0], "b": [x + 6.0, y, 8.0], "pattern": "x", "type": "CHS 88.9x5"}));
        }
        braces.push(json!({"a": [x, 0.0, 8.0], "b": [x + 6.0, 15.0, 9.5], "pattern": "x", "type": "CHS 88.9x5"}));
        braces.push(json!({"a": [x, 15.0, 9.5], "b": [x + 6.0, 30.0, 8.0], "pattern": "x", "type": "CHS 88.9x5"}));
    }
    calls.push(create("Bracing", "brace", braces));
    build(&mut ed, calls, &[]);
    assert_eq!((n(&ed.model, "col"), n(&ed.model, "beam"), n(&ed.model, "brace")), (22, 22 + 130, 16));
    sound(&ed);
}

/// "Concrete frame, 5 storeys, 7.2 m grid, flat slabs and cores": the columns name their storey
/// and no top, as a model writes them.
#[test]
fn concrete_frame_with_flat_slabs_and_core_stands_on_its_columns() {
    let mut ed = Editor::new_in_memory().unwrap();
    let names = ["L1", "L2", "L3", "L4", "Roof"];
    let mut calls: Vec<_> = names.iter().enumerate().map(|(i, nm)| level(nm, 3.6 * (i + 1) as f64)).collect();
    calls.push(member_type("C 500x500", "rect 0.5 0.5", "concrete"));
    let storeys: Vec<J> = std::iter::once(json!(ed.level)).chain(names[..4].iter().map(|n| json!(n))).collect();
    let core = json!([[9.0, 5.4], [12.6, 5.4], [12.6, 9.0], [9.0, 9.0]]);
    for lv in &storeys {
        let cols = (0..12).map(|k| json!({"at": [7.2 * (k % 4) as f64, 7.2 * (k / 4) as f64], "level": lv, "type": "C 500x500"})).collect();
        calls.push(create("Columns", "column", cols));
        let corners = [(9.0, 5.4), (12.6, 5.4), (12.6, 9.0), (9.0, 9.0)];
        let walls = (0..4).map(|i| json!({"a": [corners[i].0, corners[i].1], "b": [corners[(i + 1) % 4].0, corners[(i + 1) % 4].1], "level": lv})).collect();
        calls.push(create("Core", "wall", walls));
    }
    let outer = json!([[-0.3, -0.3], [21.9, -0.3], [21.9, 14.7], [-0.3, 14.7]]);
    let floors = names.iter().map(|nm| json!({"outer": outer, "holes": [core], "level": nm})).collect();
    calls.push(create("Flat slabs", "floor", floors));
    build(&mut ed, calls, &[]);
    assert_eq!((n(&ed.model, "col"), n(&ed.model, "slab"), n(&ed.model, "wall")), (60, 5, 20));
    sound(&ed);
}

/// "A pitched timber roof truss every 600 mm": the trusses set on a 50 mm wall plate above the
/// 2.7 m walls.
#[test]
fn timber_trusses_every_600_mm_bear_on_the_walls() {
    let mut ed = Editor::new_in_memory().unwrap();
    let c = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let walls = (0..4).map(|i| json!({"a": [c[i].0, c[i].1], "b": [c[(i + 1) % 4].0, c[(i + 1) % 4].1], "height": 2.7})).collect();
    let trusses: Vec<J> = (0..17)
        .map(|i| {
            let x = 0.2 + 0.6 * i as f64;
            json!({"a": [x, 0.0, 2.75], "b": [x, 8.0, 2.75], "type": "C24 45x195", "height": 2.3, "chord": "pitched", "web": "howe", "panels": 4})
        })
        .collect();
    let calls = vec![create("Walls", "wall", walls), member_type("C24 45x195", "rect 0.045 0.195", "timber"), create("Trusses", "truss", trusses)];
    build(&mut ed, calls, &[]);
    assert_eq!(n(&ed.model, "truss"), 17);
    sound(&ed);
}

fn hall(ed: &mut Editor) {
    let level = ed.level;
    let c = [(0.0, 0.0), (24.0, 0.0), (24.0, 12.0), (0.0, 12.0)];
    let specs: Vec<WallSpec> = (0..4)
        .map(|i| WallSpec { a: c[i], b: c[(i + 1) % 4], level, base_offset: 0.0, height: 7.0, wall_type: ed.types[0].id, offset0: None })
        .collect();
    ed.model.add_walls(&specs).unwrap();
    ed.reload().unwrap();
}

/// "Add a mezzanine with columns and beams" in a hall: joists end at the faces of the main beams.
#[test]
fn mezzanine_columns_beams_and_joists_meet() {
    let mut ed = Editor::new_in_memory().unwrap();
    hall(&mut ed);
    let g = ed.level;
    let cols = [2.0, 8.0, 14.0].iter().flat_map(|x| [2.0, 8.0].map(|y| json!({"at": [x, y], "level": g, "top_level": "Mezzanine"}))).collect();
    let mut beams = vec![];
    for y in [2.0, 8.0] {
        for x in [2.0, 8.0] {
            beams.push(json!({"a": [x, y, 0.0], "b": [x + 6.0, y, 0.0], "level": "Mezzanine"}));
        }
    }
    for x in [2.0, 8.0, 14.0] {
        beams.push(json!({"a": [x, 2.0, 0.0], "b": [x, 8.0, 0.0], "level": "Mezzanine"}));
    }
    for x in [4.0, 6.0, 10.0, 12.0] {
        beams.push(json!({"a": [x, 2.1, 0.0], "b": [x, 7.9, 0.0], "level": "Mezzanine"}));
    }
    let deck = json!({"outer": [[2.0, 2.0], [14.0, 2.0], [14.0, 8.0], [2.0, 8.0]], "level": "Mezzanine"});
    let calls = vec![level("Mezzanine", 3.5), create("Columns", "column", cols), create("Beams", "beam", beams), create("Deck", "floor", vec![deck])];
    build(&mut ed, calls, &[]);
    assert_eq!((n(&ed.model, "col"), n(&ed.model, "beam"), n(&ed.model, "slab")), (6, 11, 1));
    sound(&ed);
}

/// "A pipe rack, 3 levels": tier beams drawn between the column faces, X bracing in one bay.
#[test]
fn pipe_rack_tiers_frame_into_the_columns() {
    let mut ed = Editor::new_in_memory().unwrap();
    let bents: Vec<f64> = (0..7).map(|i| 6.0 * i as f64).collect();
    let cols = bents.iter().flat_map(|x| [json!({"at": [x, 0.0], "top_offset": 8.0}), json!({"at": [x, 6.0], "top_offset": 8.0})]).collect();
    let tiers = bents.iter().flat_map(|x| [4.0, 6.0, 8.0].map(|z| json!({"a": [x, 0.15, z], "b": [x, 5.85, z]}))).collect();
    let mut struts = vec![];
    for x in &bents[..6] {
        for y in [0.0, 6.0] {
            for z in [4.0, 8.0] {
                struts.push(json!({"a": [x, y, z], "b": [x + 6.0, y, z]}));
            }
        }
    }
    let braces = [0.0, 6.0]
        .iter()
        .flat_map(|y| [(0.0, 4.0), (4.0, 8.0)].map(|(z0, z1)| json!({"a": [18.0, y, z0], "b": [24.0, y, z1], "pattern": "x", "type": "CHS 88.9x5"})))
        .collect();
    let calls = vec![create("Columns", "column", cols), create("Tiers", "beam", tiers), create("Struts", "beam", struts), create("Bracing", "brace", braces)];
    build(&mut ed, calls, &[]);
    assert_eq!((n(&ed.model, "col"), n(&ed.model, "beam"), n(&ed.model, "brace")), (14, 21 + 24, 8));
    sound(&ed);
}

/// A three-storey braced steel frame with catalogue sections the model has not got yet, X and
/// chevron bracing.
#[test]
fn braced_steel_office_takes_catalogue_sections() {
    let mut ed = Editor::new_in_memory().unwrap();
    let names = ["L1", "L2", "Roof"];
    let mut calls: Vec<_> = names.iter().enumerate().map(|(i, nm)| level(nm, 4.0 * (i + 1) as f64)).collect();
    let bases: Vec<J> = std::iter::once(json!(ed.level)).chain(names[..2].iter().map(|n| json!(n))).collect();
    let xs = [0.0, 6.0, 12.0, 18.0];
    let ys = [0.0, 8.0, 16.0];
    for (i, base) in bases.iter().enumerate() {
        let cols = ys.iter().flat_map(|y| xs.map(|x| json!({"at": [x, y], "level": base, "top_level": names[i], "type": "HEB 260"}))).collect();
        calls.push(create("Columns", "column", cols));
    }
    for nm in names {
        let mut beams = vec![];
        for y in ys {
            for w in xs.windows(2) {
                beams.push(json!({"a": [w[0], y, 0.0], "b": [w[1], y, 0.0], "level": nm, "type": "IPE 300"}));
            }
        }
        for x in xs {
            for w in ys.windows(2) {
                beams.push(json!({"a": [x, w[0], 0.0], "b": [x, w[1], 0.0], "level": nm, "type": "IPE 400"}));
            }
        }
        calls.push(create("Beams", "beam", beams));
    }
    let outer = json!([[0.0, 0.0], [18.0, 0.0], [18.0, 16.0], [0.0, 16.0]]);
    calls.push(create("Floors", "floor", names.iter().map(|nm| json!({"outer": outer, "level": nm})).collect()));
    let braces = bases
        .iter()
        .flat_map(|b| {
            [
                json!({"a": [0.0, 0.0, 0.0], "b": [6.0, 0.0, 4.0], "level": b, "pattern": "x", "type": "CHS 114.3x6"}),
                json!({"a": [6.0, 16.0, 0.0], "b": [12.0, 16.0, 4.0], "level": b, "pattern": "chevron", "type": "CHS 114.3x6"}),
            ]
        })
        .collect();
    calls.push(create("Bracing", "brace", braces));
    build(&mut ed, calls, &[]);
    assert_eq!((n(&ed.model, "col"), n(&ed.model, "beam"), n(&ed.model, "brace"), n(&ed.model, "slab")), (36, 51, 12, 3));
    sound(&ed);
}

fn small_frame() -> (Vec<J>, Vec<J>) {
    let c = [(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)];
    let cols = c.iter().map(|p| json!({"at": [p.0, p.1], "top_offset": 3.0})).collect();
    let beams = (0..4).map(|i| json!({"a": [c[i].0, c[i].1, 3.0], "b": [c[(i + 1) % 4].0, c[(i + 1) % 4].1, 3.0]})).collect();
    (cols, beams)
}

/// A model that sends the same beams twice (it took the first answer for a failure) gets them once.
#[test]
fn a_repeated_call_places_no_member_twice() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (cols, beams) = small_frame();
    let calls = vec![create("Posts", "column", cols), create("Beams", "beam", beams.clone()), create("Beams", "beam", beams)];
    let r = build(&mut ed, calls, &[2]);
    if r[2].1 {
        assert!(r[2].0.contains("in the model already"), "{}", r[2].0);
    }
    assert_eq!(n(&ed.model, "beam"), 4);
    sound(&ed);
}

/// A canopy whose beams are drawn "on top of" the 3 m posts, 0.2 m above their tops.
#[test]
fn canopy_beams_set_on_the_posts_land_on_them() {
    let mut ed = Editor::new_in_memory().unwrap();
    let xs = [0.0, 5.0, 10.0];
    let cols = xs.iter().flat_map(|x| [0.0, 4.0].map(|y| json!({"at": [x, y], "top_offset": 3.0}))).collect();
    let mut beams = vec![];
    for y in [0.0, 4.0] {
        for w in xs.windows(2) {
            beams.push(json!({"a": [w[0], y, 3.2], "b": [w[1], y, 3.2]}));
        }
    }
    for x in xs {
        beams.push(json!({"a": [x, 0.0, 3.2], "b": [x, 4.0, 3.2]}));
    }
    let r = build(&mut ed, vec![create("Posts", "column", cols), create("Beams", "beam", beams)], &[]);
    assert_eq!(n(&ed.model, "beam"), 7);
    sound(&ed);
    assert!(r[1].0.contains("moved 0.20 m onto a column"), "the reply says what moved: {}", r[1].0);
}

/// Columns of a storey with neither top level nor height reach the level above, where the beams are.
#[test]
fn storey_columns_without_a_top_reach_the_floor_above() {
    let mut ed = Editor::new_in_memory().unwrap();
    let g = ed.level;
    let pts: Vec<(f64, f64)> = (0..9).map(|k| (6.0 * (k % 3) as f64, 6.0 * (k / 3) as f64)).collect();
    let cols = pts.iter().map(|p| json!({"at": [p.0, p.1], "level": g})).collect();
    let mut beams = vec![];
    for i in 0..3 {
        for j in 0..2 {
            let (a, b) = (6.0 * i as f64, 6.0 * j as f64);
            beams.push(json!({"a": [a, b, 0.0], "b": [a, b + 6.0, 0.0], "level": "Level 2"}));
            beams.push(json!({"a": [b, a, 0.0], "b": [b + 6.0, a, 0.0], "level": "Level 2"}));
        }
    }
    let deck = json!({"outer": [[0.0, 0.0], [12.0, 0.0], [12.0, 12.0], [0.0, 12.0]], "level": "Level 2"});
    let calls = vec![level("Level 2", 4.2), create("Columns", "column", cols), create("Beams", "beam", beams), create("Floor", "floor", vec![deck])];
    build(&mut ed, calls, &[]);
    assert_eq!((n(&ed.model, "col"), n(&ed.model, "beam")), (9, 12));
    sound(&ed);
}

/// A flat steel roof built by hand; the chat adds joists between the girder faces and X
/// bracing in the roof plane.
#[test]
fn roof_joists_and_plan_bracing_land_on_the_girders() {
    let mut ed = Editor::new_in_memory().unwrap();
    let g = ed.level;
    let m = &mut ed.model;
    let col = m.add_catalog_member_type("HEB 200").unwrap();
    let girder = m.add_catalog_member_type("IPE 360").unwrap();
    let edge = m.add_catalog_member_type("IPE 400").unwrap();
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 8.0), (0.0, 8.0)];
    let cs: Vec<ddc_model::ColumnSpec> = c
        .iter()
        .map(|&at| ddc_model::ColumnSpec { level: g, top_level: None, member_type: col, structural: true, at, base_offset: 0.0, top_offset: 5.0, rotation: 0.0, top_at: None })
        .collect();
    m.add_columns(&cs).unwrap();
    let beam = |t: i64, a: (f64, f64), b: (f64, f64)| ddc_model::BeamSpec {
        top_level: None,
        level: g,
        member_type: t,
        a: (a.0, a.1, 5.0),
        b: (b.0, b.1, 5.0),
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: ddc_model::BeamJoin::None,
        join_end: ddc_model::BeamJoin::None,
    };
    m.add_beams(&[beam(girder, c[0], c[1]), beam(girder, c[3], c[2]), beam(edge, c[0], c[3]), beam(edge, c[1], c[2])]).unwrap();
    ed.reload().unwrap();
    let joists = [1.5, 3.0, 4.5].iter().map(|x| json!({"a": [x, 0.1, 5.0], "b": [x, 7.9, 5.0]})).collect();
    let brace = json!({"a": [0.0, 0.0, 5.0], "b": [6.0, 8.0, 5.0], "pattern": "x", "type": "L 70x70x7"});
    build(&mut ed, vec![create("Joists", "beam", joists), create("Roof bracing", "brace", vec![brace])], &[]);
    assert_eq!((n(&ed.model, "beam"), n(&ed.model, "brace")), (7, 2));
    sound(&ed);
}

/// A beam end over nothing is named in the reply, and the check sees the same end.
#[test]
fn a_beam_end_over_nothing_is_named_in_the_reply() {
    let mut ed = Editor::new_in_memory().unwrap();
    let cols = vec![json!({"at": [0.0, 0.0], "top_offset": 3.0}), json!({"at": [5.0, 0.0], "top_offset": 3.0})];
    let beams = vec![json!({"a": [0.0, 0.0, 3.0], "b": [5.0, 0.0, 3.0]}), json!({"a": [5.0, 0.0, 3.0], "b": [5.0, 4.0, 3.0]})];
    let r = build(&mut ed, vec![create("Posts", "column", cols), create("Beams", "beam", beams)], &[]);
    assert!(r[1].0.contains("end b at [5.00, 4.00, 3.00] meets no column"), "{}", r[1].0);
    let f = faults(&ed.model);
    assert!(f.len() == 1 && f[0].contains("end b at [5.00, 4.00, 3.00] meets nothing"), "{f:?}");
}
