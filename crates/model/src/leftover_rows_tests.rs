// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A deleted element takes its notes with it: SQLite gives the highest freed id to the next
//! element, which must start clean. Undo of the delete brings the rows back under their rowid.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};

use ddc_geom::member::Just;
use rusqlite::params;
use rusqlite::types::Value;
use serde_json::json;

use crate::analytical::ADJ_KINDS;
use crate::walls::{LayerSpec, OpeningSpec, WallSpec};
use crate::{
    AnOverride, AnalyticalAdj, BeamJoin, BeamSpec, CircuitKind, CircuitSpec, ColumnSpec, CompHost, CompSpec,
    Discipline, Edit, Error, MemberShape, Model, PVal, ParamSpec, ParamType, PipeMaterial, RailingHost,
    RailingSpec, RoomSpec, RunSpec, SrcKind, StairSpec, SystemKind, ValueSrc, member_key, panel_key,
};

/// Surroundings the made elements stand on.
struct Cx {
    m: Model,
    lv: i64,
    l2: i64,
    wt: i64,
    mt: i64,
    wall: i64,
    sys: i64,
}

type R = Result<i64, Error>;
type Make = fn(&mut Cx) -> R;
type Del = fn(&mut Cx, i64) -> Result<(), Error>;

fn ring(x: f64, y: f64, w: f64, h: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

fn wall_at(c: &Cx, y: f64) -> WallSpec {
    WallSpec {
        a: (0.0, y),
        b: (10.0, y),
        level: c.lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: c.wt,
        offset0: None,
    }
}

fn beam_at(c: &Cx, y: f64) -> BeamSpec {
    BeamSpec {
        level: c.lv,
        member_type: c.mt,
        a: (30.0, y, 3.0),
        b: (34.0, y, 3.0),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Pos,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
    }
}

fn column_at(c: &Cx, y: f64) -> ColumnSpec {
    ColumnSpec {
        level: c.lv,
        top_level: None,
        member_type: c.mt,
        structural: true,
        at: (20.0, y),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    }
}

fn room_at(c: &Cx, point: (f64, f64)) -> RoomSpec {
    RoomSpec { level: c.lv, name: "R".into(), number: "1".into(), point, height: 3.0 }
}

fn cx() -> Cx {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let lay = |material: &str, thickness: f64| [LayerSpec { material: material.into(), thickness }];
    let wt = m.add_wall_type("W200", &lay("Brick", 0.2)).unwrap();
    let mt = m.add_member_type("C400", &MemberShape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
    let sys = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let mut c = Cx { m, lv, l2, wt, mt, sys, wall: 0 };
    let p = ring(0.0, 0.0, 10.0, 8.0);
    for i in 0..4 {
        let s = WallSpec { a: p[i], b: p[(i + 1) % 4], ..wall_at(&c, 0.0) };
        let w = c.m.add_wall(&s).unwrap();
        c.wall = if c.wall == 0 { w } else { c.wall };
    }
    c
}

fn library_type(c: &mut Cx, family: &str) -> R {
    let f = c.m.load_library_family(family)?;
    Ok(c.m.comp_types(f)?[0].0)
}

fn comp_on(c: &mut Cx, host: CompHost) -> R {
    let t = library_type(c, "Distribution Board")?;
    let mut s = CompSpec::at(c.lv, t, 5.0, 0.1);
    s.host = host;
    c.m.add_component(&s)
}

fn opening(c: &mut Cx) -> R {
    let s = wall_at(c, 30.0);
    let w = c.m.add_wall(&s)?;
    c.m.add_opening(w, &OpeningSpec { along: 5.0, width: 1.2, sill: 0.9, height: 1.2, kind: "window".into() })
}

fn parent(c: &Cx, sql: &str, id: i64) -> R {
    Ok(c.m.sql().query_row(sql, [id], |r| r.get(0))?)
}

struct Case {
    table: &'static str,
    make: Make,
    /// Delete operations of this kind, host cascades included.
    dels: Vec<(&'static str, Del)>,
    /// Whether the selection delete (`delete_items`) takes the kind. It leaves alone what the
    /// clipboard registry does not know (freeform, shell_elem, panel_system).
    items: bool,
}

/// Kinds that stand alone, are hosted, and go with their host.
fn cases() -> Vec<Case> {
    let mut v: Vec<Case> = vec![];
    let mut add = |table, items, make: Make, dels: &[(&'static str, Del)]| {
        v.push(Case { table, make, dels: dels.to_vec(), items });
    };
    add("wall", true, |c| { let s = wall_at(c, 30.0); c.m.add_wall(&s) }, &[
        ("delete_wall", |c, i| c.m.delete_wall(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::Delete { table: "wall", id: i }])),
    ]);
    add("opening", true, opening, &[
        ("delete_opening", |c, i| c.m.delete_opening(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::Delete { table: "opening", id: i }])),
        ("with its wall", |c, i| { let w = parent(c, "SELECT wall FROM opening WHERE id=?1", i)?; c.m.delete_wall(w) }),
    ]);
    add("room", true, |c| { let s = room_at(c, (200.0, 200.0)); c.m.add_room(&s) }, &[
        ("delete_room", |c, i| c.m.delete_room(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::DeleteRoom(i)])),
    ]);
    add("col", true, |c| { let s = column_at(c, 30.0); c.m.add_column(&s) }, &[
        ("delete_column", |c, i| c.m.delete_column(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::DeleteColumn(i)])),
    ]);
    add("beam", true, |c| { let s = beam_at(c, 30.0); c.m.add_beam(&s) }, &[
        ("delete_beam", |c, i| c.m.delete_beam(i)),
        ("bulk edit", |c, i| c.m.apply_edits(&[Edit::DeleteBeam(i)])),
    ]);
    add("railing", true, |c| {
        let stair = c.m.add_stair(&StairSpec::straight(c.lv, c.l2, (50.0, 30.0), 0.0))?;
        c.m.add_railing(&RailingSpec::new(c.lv, RailingHost::Stair { stair, side: 0 }))
    }, &[
        ("delete_railing", |c, i| c.m.delete_railing(i)),
    ]);
    add("comp", true, |c| {
        let t = library_type(c, "Sink")?;
        c.m.add_component(&CompSpec::at(c.lv, t, 80.0, 0.0))
    }, &[("delete_component", |c, i| c.m.delete_component(i))]);
    // hosted by a wall: the cascade deletes it
    add("comp", false, |c| {
        let s = wall_at(c, 30.0);
        let w = c.m.add_wall(&s)?;
        comp_on(c, CompHost::Wall(w))
    }, &[("with its wall", |c, i| { let w = parent(c, "SELECT host_wall FROM comp WHERE id=?1", i)?; c.m.delete_wall(w) })]);
    add("mep_run", true, |c| {
        let s = RunSpec::pipe(c.sys, c.lv, PipeMaterial::Copper, 15, vec![(60.0, 0.0, 1.0), (62.0, 0.0, 1.0)])?;
        c.m.add_mep_run(&s)
    }, &[("delete_mep_run", |c, i| c.m.delete_mep_run(i))]);
    add("elec_circuit", false, |c| {
        let panel = comp_on(c, CompHost::Wall(c.wall))?;
        c.m.add_circuit(&CircuitSpec::new(panel, CircuitKind::Power, vec![]))
    }, &[
        ("delete_circuit", |c, i| c.m.delete_circuit(i)),
        ("with its panel", |c, i| {
            let p = parent(c, "SELECT panel FROM elec_circuit WHERE id=?1", i)?;
            c.m.delete_component(p)
        }),
    ]);
    v
}

/// The positive control: the shared row sweep of every operation cleans it.
const CONTROL: &str = "pparam_val";
const SIDE: [&str; 5] = ["prop", "value_src", "elem_depth", "an_override", "analytical_adj"];

/// Name of `table` in the analytical model.
fn adj_kind(table: &str) -> Option<&'static str> {
    ADJ_KINDS.into_iter().find(|k| k.1 == table).map(|k| k.0)
}

fn target(table: &str, id: i64) -> Option<String> {
    adj_kind(table).map(|k| match k {
        "wall" | "slab" => panel_key(k, id),
        _ => member_key(k, id),
    })
}

/// Element kinds that get properties outside the tests: from the IFC import, the generator, or
/// the key a publish mints on every drawn body.
const WITH_PROPS: [&str; 33] = [
    "wall", "opening", "curtain_wall", "slab", "room", "grid", "room_sep", "comp", "mep_run", "roof", "ceiling",
    "iso_footing", "strip_footing", "stair", "railing", "ramp", "solid", "mesh", "col", "beam", "brace", "raft",
    "level", "wall_spline", "shaft", "elec_circuit", "freeform", "mass", "truss", "beam_system", "sweep", "soffit",
    "skylight",
];
/// Side rows that must go with the element; the others stay (see `leftover`) and are printed apart.
fn reachable(s: &str, table: &str) -> bool {
    s == "prop" && WITH_PROPS.contains(&table)
}

/// Categories of a project parameter for the kind (doors and windows are both openings).
fn categories(table: &str) -> Vec<String> {
    crate::params::CATEGORIES.iter().filter(|c| c.1 == table).map(|c| c.0.to_string()).collect()
}

fn fire(table: &str, id: i64) -> Edit {
    Edit::ParamValue { param: "Note".into(), kind: table.into(), id, value: Some(PVal::Text("EI60".into())) }
}

/// One row in every side table that takes the kind, through the public operations.
fn annotate(m: &mut Model, table: &'static str, id: i64) {
    let cats = categories(table);
    if !cats.is_empty() {
        m.add_param(&ParamSpec {
            name: "Note".into(),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: cats,
        })
        .unwrap();
        m.apply_edits(&[fire(table, id)]).unwrap();
    }
    m.set_prop(table, id, "Note", Some((Value::Text("old".into()), ""))).unwrap();
    let src = ValueSrc { kind: SrcKind::Ai, at: 1, session: None, request: None, prompt: None, verified_at: None };
    m.record_value_src(&[(table, id, "Note")], &src).unwrap();
    if Discipline::of_table(table).is_some() {
        m.set_elem_depth(&[(table, id)], 5, None).unwrap();
    }
    if let (Some(k), Some(t)) = (adj_kind(table), target(table, id)) {
        let role = if t.starts_with("p:") { "excluded" } else { "truss" };
        m.set_an_override(&AnOverride {
            id: 0,
            target: t,
            field: "role".into(),
            value: json!(role),
            anchor: None,
            locked: false,
            src: "manual".into(),
            why: None,
        })
        .unwrap();
        m.set_analytical_adj(k, &[id], AnalyticalAdj { start: (0.1, 0.0, 0.0), ..Default::default() }).unwrap();
    }
}

fn n(m: &Model, sql: &str) -> i64 {
    m.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Rows of the element in side table `s`: the rowid first, then every column.
fn rows(m: &Model, s: &str, table: &str, id: i64) -> Vec<String> {
    if n(m, &format!("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='{s}'")) == 0 {
        return vec![];
    }
    let (w, k) = match s {
        "prop" => ("kind=?1 AND ref=?2 AND key='Note'", table.to_string()),
        "value_src" => ("tbl=?1 AND id=?2 AND name='Note'", table.to_string()),
        "elem_depth" => ("tbl=?1 AND id=?2", table.to_string()),
        "pparam_val" => ("kind=?1 AND ref=?2", table.to_string()),
        "an_override" => ("target=?1 AND ?2=?2", target(table, id).unwrap_or_default()),
        _ => ("kind=?1 AND ref=?2", adj_kind(table).unwrap_or_default().to_string()),
    };
    let mut st = m.sql().prepare(&format!("SELECT rowid, * FROM {s} WHERE {w} ORDER BY rowid")).unwrap();
    let cols = st.column_count();
    let v = st
        .query_map(params![k, id], |r| {
            let mut t = String::new();
            for i in 0..cols {
                t += &format!("{:?}|", r.get::<_, Value>(i)?);
            }
            Ok(t)
        })
        .unwrap();
    v.map(Result::unwrap).collect()
}

fn all_rows(m: &Model, table: &str, id: i64) -> Vec<(&'static str, Vec<String>)> {
    SIDE.iter().chain([&CONTROL]).map(|s| (*s, rows(m, s, table, id))).filter(|x| !x.1.is_empty()).collect()
}

fn names(v: &[(&'static str, Vec<String>)]) -> Vec<&'static str> {
    v.iter().map(|x| x.0).collect()
}

fn alive(m: &Model, table: &str, id: i64) -> bool {
    n(m, &format!("SELECT count(*) FROM {table} WHERE id={id}")) > 0
}

/// Makes the element and its rows, deletes it: what the checks start from.
struct Deleted {
    c: Cx,
    id: i64,
    /// The rows before the delete.
    had: Vec<(&'static str, Vec<String>)>,
    /// Journal length before the batch that came before the delete.
    top: i64,
}

fn delete_one(k: &Case, del: Option<Del>) -> Result<Deleted, String> {
    let mut c = cx();
    let id = (k.make)(&mut c).map_err(|e| format!("cannot be made: {e}"))?;
    annotate(&mut c.m, k.table, id);
    let had = all_rows(&c.m, k.table, id);
    let want = 2 + usize::from(!categories(k.table).is_empty()) + usize::from(Discipline::of_table(k.table).is_some()) + 2 * usize::from(adj_kind(k.table).is_some());
    assert_eq!(had.len(), want, "the setup writes every side table of the kind: {:?}", names(&had));
    let top = c.m.op_top().unwrap();
    // a later batch write (an import): its undo deletes the rows above its watermark
    c.m.batch_in("wall_import", &SIDE, |db, _| {
        db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('probe',1,'Note','batch','')", [])?;
        db.execute("INSERT INTO value_src(tbl,id,name,kind,at) VALUES ('probe',1,'Note','ai',1)", [])?;
        db.execute("INSERT INTO elem_depth(tbl,id,depth,discipline) VALUES ('probe',1,1,'arch')", [])?;
        db.execute("INSERT INTO an_override(target,field,value) VALUES ('probe','role','1')", [])?;
        db.execute("INSERT INTO analytical_adj(kind,ref) VALUES ('probe',1)", [])?;
        Ok(())
    })
    .map_err(|e| format!("batch: {e}"))?;
    match del {
        Some(d) => d(&mut c, id),
        None => c.m.delete_items("wall_cut", &[(k.table, id)]),
    }
    .map_err(|e| format!("cannot be deleted: {e}"))?;
    if alive(&c.m, k.table, id) {
        return Err("the row is still there after the delete".into());
    }
    Ok(Deleted { c, id, had, top })
}

/// Runs `f` (the side tables that still hold rows, or what is wrong with the path itself) over
/// every kind and delete path and prints the verdict of every cell (kind, path, side table).
/// Returns the failures that count and the number of clean control cells.
fn over_every_kind(f: impl Fn(&Case, Option<Del>) -> Result<Vec<&'static str>, String>) -> (Vec<String>, usize) {
    let (mut bad, mut control) = (vec![], 0);
    let mut sum: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut kinds: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for k in cases() {
        let mut paths: Vec<(&str, Option<Del>)> = k.dels.iter().map(|d| (d.0, Some(d.1))).collect();
        if k.items {
            paths.push(("delete_items", None));
        }
        for (name, del) in paths {
            let left = match catch_unwind(AssertUnwindSafe(|| f(&k, del))) {
                Ok(Ok(left)) => left,
                Ok(Err(e)) => {
                    bad.push(format!("{} / {name}: {e}", k.table));
                    continue;
                }
                Err(p) => {
                    let m = p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string()));
                    bad.push(format!("{} / {name}: SETUP {}", k.table, m.unwrap_or_default()));
                    continue;
                }
            };
            let has = [
                (SIDE[0], true),
                (SIDE[1], true),
                (SIDE[2], Discipline::of_table(k.table).is_some()),
                (SIDE[3], adj_kind(k.table).is_some()),
                (SIDE[4], adj_kind(k.table).is_some()),
                (CONTROL, !categories(k.table).is_empty()),
            ];
            for (s, _) in has.into_iter().filter(|x| x.1) {
                let v = match (left.contains(&s), reachable(s, k.table)) {
                    (false, _) => "clean",
                    (true, true) => "LEFT",
                    (true, false) => "left",
                };
                *sum.entry((s, v)).or_default() += 1;
                kinds.entry((s, v)).or_default().insert(k.table);
                println!("cell {} / {name} / {s}: {v}", k.table);
                if v == "LEFT" {
                    bad.push(format!("{} / {name}: {s} is left", k.table));
                }
                control += usize::from(s == CONTROL && v == "clean");
            }
        }
    }
    for (c, k) in kinds {
        println!("{} {}: {} paths, {} kinds {k:?}", c.0, c.1, sum[&c], k.len());
    }
    (bad, control)
}

/// The next element on the freed id starts with nothing of the deleted one.
#[test]
fn a_new_element_on_a_freed_id_has_nothing_of_the_deleted_one() {
    let (bad, control) = over_every_kind(|k, del| {
        let Deleted { mut c, id, .. } = delete_one(k, del)?;
        let new = (k.make)(&mut c).map_err(|e| format!("SETUP cannot be made again: {e}"))?;
        assert_eq!(new, id, "the freed id was not used again, the case proves nothing");
        let left = names(&all_rows(&c.m, k.table, new));
        // does the old badge show on a value the person gives the new element?
        if !categories(k.table).is_empty() {
            c.m.apply_edits(&[fire(k.table, new)]).unwrap();
            let shown = c.m.value_src(k.table, new, "Note").unwrap().is_some();
            println!("badge {}: {}", k.table, if shown { "SHOWN" } else { "hidden" });
        }
        Ok(left)
    });
    assert!(control > 0, "the control cells were read");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The rows go with the delete, undo brings each back under its rowid, and then the undo of the
/// batch before the delete takes its own rows only.
#[test]
fn undo_of_a_delete_brings_every_row_back_under_its_rowid() {
    let (bad, control) = over_every_kind(|k, del| {
        let Deleted { mut c, id, had, top } = delete_one(k, del)?;
        let left = names(&all_rows(&c.m, k.table, id));
        c.m.undo().map_err(|e| format!("OTHER FAULT, undo of the delete: {e}"))?;
        if !alive(&c.m, k.table, id) {
            return Err("undo did not bring the element back".into());
        }
        let back = all_rows(&c.m, k.table, id);
        if back != had {
            return Err(format!("undo of the delete: {back:?}, had {had:?}"));
        }
        c.m.undo().map_err(|e| format!("undo of the batch: {e}"))?;
        assert_eq!(c.m.op_top().unwrap(), top, "one undo per step");
        let probes: i64 = SIDE
            .iter()
            .zip(["kind", "tbl", "tbl", "target", "kind"])
            .map(|(s, col)| n(&c.m, &format!("SELECT count(*) FROM {s} WHERE {col}='probe'")))
            .sum();
        if probes > 0 {
            return Err(format!("undo of the batch left {probes} of its rows"));
        }
        let back = all_rows(&c.m, k.table, id);
        if back != had {
            return Err(format!("undo of the earlier batch took rows: {back:?}, had {had:?}"));
        }
        Ok(left)
    });
    assert!(control > 0, "the control cells were read");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn note(m: &mut Model, id: i64) -> Vec<String> {
    m.set_prop("wall", id, "Note", Some((Value::Text("old".into()), ""))).unwrap();
    rows(m, "prop", "wall", id)
}

/// A step that deletes an element and makes it again on its id leaves its note, as one operation does.
#[test]
fn an_element_made_again_in_the_same_step_keeps_its_note() {
    for way in ["step", "atomic", "compound", "step in a step"] {
        let mut c = cx();
        let s = wall_at(&c, 30.0);
        let id = c.m.add_wall(&s).unwrap();
        let had = note(&mut c.m, id);
        assert_eq!(had.len(), 1);
        let again = |m: &mut Model| -> R {
            m.delete_wall(id)?;
            m.add_wall(&s)
        };
        let new = match way {
            "step" => c.m.step(again).unwrap().0,
            "atomic" => c.m.atomic("wall_test", again).unwrap(),
            "compound" => c.m.compound("wall_test", again).unwrap(),
            _ => c.m.step(|m| m.step(again).map(|x| x.0)).unwrap().0,
        };
        assert_eq!(new, id, "{way}: setup: the id is given out again");
        assert_eq!(rows(&c.m, "prop", "wall", id), had, "{way}");
        c.m.undo().unwrap();
        assert_eq!(rows(&c.m, "prop", "wall", id), had, "{way}: undo");
    }
}

/// A step that only deletes takes the note along, and one undo brings both back.
#[test]
fn a_step_that_deletes_takes_the_note_and_undo_brings_it_back() {
    for way in ["step", "atomic", "compound"] {
        let mut c = cx();
        let s = wall_at(&c, 30.0);
        let id = c.m.add_wall(&s).unwrap();
        let had = note(&mut c.m, id);
        let gone = |m: &mut Model| -> Result<(), Error> {
            m.delete_wall(id)?;
            m.add_level("L9", 30.0)?;
            Ok(())
        };
        match way {
            "step" => c.m.step(gone).map(|_| ()).unwrap(),
            "atomic" => c.m.atomic("wall_test", gone).unwrap(),
            _ => c.m.compound("wall_test", gone).unwrap(),
        }
        assert!(rows(&c.m, "prop", "wall", id).is_empty(), "{way}");
        c.m.undo().unwrap();
        assert!(alive(&c.m, "wall", id), "{way}");
        assert_eq!(rows(&c.m, "prop", "wall", id), had, "{way}: undo");
    }
}
