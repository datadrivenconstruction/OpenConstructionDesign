// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One undo gives the project back: every table, at once, after the next roof pass and after reopening.
use ddc_model::*;
use rusqlite::types::Value;
use std::collections::BTreeMap;

struct House {
    m: Model,
    path: std::path::PathBuf,
    l2: i64,
    top: i64,
    far: i64,
    walls: [i64; 4],
    slab: i64,
    roof: i64,
    room: i64,
    spec: RoofSpec,
}

/// Two storeys, four upper walls ending under a gable roof, a floor slab and a level far above.
fn house(name: &str) -> House {
    let path = std::env::temp_dir().join(format!("undo_exact_{}_{name}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut m = Model::open(path.to_str().unwrap()).unwrap();
    m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let top = m.add_level("Roof", 6.0).unwrap();
    let far = m.add_level("Far", 40.0).unwrap();
    let t = m.add_wall_type("ext", &[LayerSpec { material: "brick".into(), thickness: 0.3 }]).unwrap();
    let pts = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let walls: [i64; 4] = std::array::from_fn(|i| {
        let w = WallSpec { a: pts[i], b: pts[(i + 1) % 4], level: l2, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&w).unwrap()
    });
    let room = m.add_room(&RoomSpec { level: l2, name: "R".into(), number: "1".into(), point: (4.0, 3.0), height: 3.0 }).unwrap();
    let st = m.add_slab_type("roof", &[LayerSpec { material: "tile".into(), thickness: 0.2 }]).unwrap();
    let slab = m.add_slab(&SlabSpec { level: l2, slab_type: st, offset: 0.0, outer: pts.to_vec(), holes: vec![] }).unwrap();
    let spec = gable(top, st, 30.0);
    let roof = m.add_roof(&spec).unwrap();
    m.set_roof_walls(roof, &walls).unwrap();
    House { m, path, l2, top, far, walls, slab, roof, room, spec }
}

fn gable(level: i64, slab_type: i64, slope: f64) -> RoofSpec {
    let ring = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(slope), None, Some(slope), None], mansard: None };
    RoofSpec { level, slab_type, offset: 0.0, overhang: 0.3, fascia: 0.0, kind }
}

/// Rows of every table but the undo log; an empty table is as good as none.
fn project(m: &Model) -> BTreeMap<String, Vec<String>> {
    let db = m.sql();
    let mut st = db.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'op'").unwrap();
    let tables: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    tables
        .into_iter()
        .map(|t| {
            let mut st = db.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
            let n = st.column_count();
            let v = st.query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>()).unwrap();
            let mut rows: Vec<String> = v.map(|r| format!("{:?}", r.unwrap())).collect();
            rows.sort();
            (t, rows)
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

fn differs(now: &BTreeMap<String, Vec<String>>, was: &BTreeMap<String, Vec<String>>, what: &str, skip: &str, out: &mut Vec<String>) {
    let tables: std::collections::BTreeSet<&String> = now.keys().chain(was.keys()).filter(|t| *t != skip).collect();
    for t in tables {
        let none = vec![];
        let (n, w) = (now.get(t).unwrap_or(&none), was.get(t).unwrap_or(&none));
        if n != w {
            let cut = |r: Option<&String>| r.map_or("-".into(), |r| r.chars().take(220).collect::<String>());
            let more = cut(n.iter().find(|r| !w.contains(r)));
            let less = cut(w.iter().find(|r| !n.contains(r)));
            let count = w.iter().filter(|r| !n.contains(r)).count();
            out.push(format!("{what}: {t} ({count} rows differ, {} now, {} before): now {more}; was {less}", n.len(), w.len()));
        }
    }
}

/// Runs `edit` (one undo step), undoes it, and compares at once, after a roof pass and after reopening.
fn one_undo(name: &str, edit: impl FnOnce(&mut House)) {
    let mut h = house(name);
    let before = project(&h.m);
    edit(&mut h);
    assert!(project(&h.m) != before, "the edit changes something");
    h.m.undo().unwrap();
    let mut out = vec![];
    differs(&project(&h.m), &before, "at once", "", &mut out);
    let path = h.path.clone();
    drop(h.m);
    let mut m = Model::open(path.to_str().unwrap()).unwrap();
    differs(&project(&m), &before, "reopened", "", &mut out);
    // a rename of an empty level runs the roof pass over all walls; only `level` may differ
    m.update_level(h.far, "Far again", 40.0).unwrap();
    differs(&project(&m), &before, "next pass", "level", &mut out);
    drop(m);
    let _ = std::fs::remove_file(&path);
    assert!(out.is_empty(), "{name}:\n{}", out.join("\n"));
}

#[test]
fn undo_exact_one_level_height() {
    one_undo("level", |h| h.m.update_level(h.top, "Roof", 6.6).unwrap());
}

#[test]
fn undo_exact_roof_slope() {
    one_undo("slope", |h| {
        let s = gable(h.spec.level, h.spec.slab_type, 40.0);
        h.m.update_roof(h.roof, &s).unwrap()
    });
}

#[test]
fn undo_exact_slab_move() {
    one_undo("slab", |h| h.m.apply_edits(&[Edit::Slab { id: h.slab, level: h.l2, slab_type: h.spec.slab_type, offset: 0.2 }]).unwrap());
}

#[test]
fn undo_exact_roof_offset_in_batch() {
    one_undo("offset", |h| h.m.apply_edits(&[Edit::Roof { id: h.roof, offset: 0.5, overhang: 0.3, fascia: 0.0 }]).unwrap());
}

#[test]
fn undo_exact_level_in_batch() {
    one_undo("batch_level", |h| h.m.apply_edits(&[Edit::Level { id: h.top, name: "Roof".into(), elevation: 6.6 }]).unwrap());
}

#[test]
fn undo_exact_two_levels_in_batch() {
    one_undo("batch_levels", |h| {
        let e = [
            Edit::Level { id: h.top, name: "Roof".into(), elevation: 6.6 },
            Edit::Level { id: h.l2, name: "L2".into(), elevation: 3.3 },
        ];
        h.m.apply_edits(&e).unwrap()
    });
}

#[test]
fn undo_exact_level_and_roof_in_batch() {
    one_undo("batch_level_roof", |h| {
        let e = [
            Edit::Level { id: h.top, name: "Roof".into(), elevation: 6.6 },
            Edit::Roof { id: h.roof, offset: 0.4, overhang: 0.3, fascia: 0.0 },
        ];
        h.m.apply_edits(&e).unwrap()
    });
}

#[test]
fn undo_exact_wall_and_level_in_batch() {
    one_undo("batch_wall_level", |h| {
        let w = h.walls[1];
        let t: i64 = h.m.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        let spec = WallSpec { a: (8.0, 0.0), b: (8.0, 6.0), level: h.l2, base_offset: 0.0, height: 2.9, wall_type: t, offset0: None };
        let e = [Edit::Wall { id: w, spec, bulge: 0.0 }, Edit::Level { id: h.top, name: "Roof".into(), elevation: 6.6 }];
        h.m.apply_edits(&e).unwrap()
    });
}

#[test]
fn undo_exact_several_steps_in_a_row() {
    let mut h = house("chain");
    let mut states = vec![project(&h.m)];
    h.m.update_level(h.top, "Roof", 6.6).unwrap();
    states.push(project(&h.m));
    h.m.update_roof(h.roof, &gable(h.spec.level, h.spec.slab_type, 40.0)).unwrap();
    states.push(project(&h.m));
    h.m.delete_roof(h.roof).unwrap();
    let mut out = vec![];
    for (i, was) in states.iter().enumerate().rev() {
        h.m.undo().unwrap();
        differs(&project(&h.m), was, &format!("back to step {i}"), "", &mut out);
    }
    let _ = std::fs::remove_file(&h.path);
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The level edit trims the walls before the wall edit of the same step saves its row.
#[test]
fn undo_exact_level_then_wall_in_batch() {
    one_undo("batch_level_wall", |h| {
        let w = h.walls[1];
        let t: i64 = h.m.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        let spec = WallSpec { a: (8.0, 0.0), b: (8.0, 6.0), level: h.l2, base_offset: 0.0, height: 2.9, wall_type: t, offset0: None };
        let e = [Edit::Level { id: h.top, name: "Roof".into(), elevation: 6.6 }, Edit::Wall { id: w, spec, bulge: 0.0 }];
        h.m.apply_edits(&e).unwrap()
    });
}

#[test]
fn undo_exact_roof_delete() {
    one_undo("delete", |h| h.m.delete_roof(h.roof).unwrap());
}

/// The level edit trims a wall drawn earlier in the same step; undo must not bring it back.
#[test]
fn undo_exact_new_wall_then_level_in_batch() {
    one_undo("batch_new_wall", |h| {
        let t: i64 = h.m.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [h.walls[0]], |r| r.get(0)).unwrap();
        let spec = WallSpec { a: (0.0, 0.0), b: (2.0, 2.0), level: h.l2, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        let e = [Edit::NewWall { spec, bulge: 0.0 }, Edit::Level { id: h.top, name: "Roof".into(), elevation: 6.3 }];
        h.m.apply_edits(&e).unwrap()
    });
}

/// Several operations recorded as one step, the roof delete among them.
#[test]
fn undo_exact_level_then_roof_delete_in_one_step() {
    one_undo("step_delete", |h| {
        let (top, roof) = (h.top, h.roof);
        h.m.step(|m| {
            m.apply_edits(&[Edit::Level { id: top, name: "Roof".into(), elevation: 6.6 }])?;
            m.delete_roof(roof)
        })
        .unwrap();
    });
}

fn draw(seed: &mut u64, n: usize) -> usize {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    ((*seed >> 33) % n as u64) as usize
}

fn pick(h: &House, door: i64, seed: &mut u64) -> Edit {
    let w = h.walls[draw(seed, 4)];
    let step = draw(seed, 5) as f64 * 0.1 - 0.2;
    let (a, b, t): ((f64, f64), (f64, f64), i64) = h
        .m
        .sql()
        .query_row("SELECT ax, ay, bx, by, wtype FROM wall WHERE id=?1", [w], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?), r.get(4)?)))
        .unwrap();
    let spec = WallSpec { a, b, level: h.l2, base_offset: 0.0, height: 3.0 + step, wall_type: t, offset0: None };
    let opening = OpeningSpec { along: 2.0 + step, width: 1.0, height: 1.2, sill: 0.9, kind: "window".into() };
    match draw(seed, 13) {
        0 => Edit::Level { id: h.top, name: "Roof".into(), elevation: 6.0 + step * 3.0 },
        1 => Edit::Level { id: h.l2, name: "L2".into(), elevation: 3.0 + step },
        2 => Edit::Roof { id: h.roof, offset: step + 0.3, overhang: 0.3, fascia: 0.0 },
        3 => Edit::Wall { id: w, spec, bulge: 0.0 },
        4 => Edit::Delete { table: "wall", id: w },
        5 => Edit::NewWall { spec: WallSpec { a, b: (a.0 + 2.0 + step, a.1 + 2.0), ..spec }, bulge: 0.0 },
        6 => Edit::NewOpening { wall: w, spec: opening, swing: Swing { side: false, hinge: false } },
        7 => Edit::NewRoom(RoomSpec { level: h.l2, name: "S".into(), number: "2".into(), point: (2.0 + step, 2.0), height: 2.8 }),
        8 => Edit::Delete { table: "opening", id: door },
        9 => Edit::DeleteRoom(h.room),
        10 => Edit::SlabBoundary { id: h.slab, outer: vec![(0.0, 0.0), (8.0 + step, 0.0), (8.0 + step, 6.0), (0.0, 6.0)], holes: vec![] },
        11 => Edit::Delete { table: "slab", id: h.slab },
        _ => Edit::Slab { id: h.slab, level: h.l2, slab_type: h.spec.slab_type, offset: step },
    }
}

/// One undo step: the edits, then the roof delete when asked.
fn run(m: &mut Model, edits: &[Edit], drop_roof: Option<i64>) -> Result<(), Error> {
    m.step(|m| {
        m.apply_edits(edits)?;
        drop_roof.map_or(Ok(()), |r| m.delete_roof(r))
    })
    .map(|_| ())
}

/// Two to five edits in one step, with undo, redo and undo again, for each seed.
fn random_steps(seeds: std::ops::Range<u64>) {
    let (mut out, mut ran, total) = (vec![], 0, seeds.end - seeds.start);
    for case in seeds {
        let mut seed = case;
        let mut h = house(&format!("random{case}"));
        let door = h.m.add_opening(h.walls[0], &OpeningSpec { along: 1.5, width: 0.9, height: 2.1, sill: 0.0, kind: "door".into() }).unwrap();
        let edits: Vec<Edit> = (0..2 + draw(&mut seed, 4)).map(|_| pick(&h, door, &mut seed)).collect();
        let drop_roof = (draw(&mut seed, 4) == 0).then_some(h.roof);
        let before = project(&h.m);
        if run(&mut h.m, &edits, drop_roof).is_ok() {
            ran += 1;
            let after = project(&h.m);
            h.m.undo().unwrap();
            let mut bad = vec![];
            differs(&project(&h.m), &before, "undo", "", &mut bad);
            if bad.is_empty() {
                run(&mut h.m, &edits, drop_roof).unwrap();
                differs(&project(&h.m), &after, "redo", "", &mut bad);
                h.m.undo().unwrap();
                differs(&project(&h.m), &before, "undo after redo", "", &mut bad);
            }
            if !bad.is_empty() {
                out.push(format!("case {case} roof deleted {} {edits:?}:\n{}", drop_roof.is_some(), bad.join("\n")));
            }
        } else {
            let mut bad = vec![];
            differs(&project(&h.m), &before, "refused step", "", &mut bad);
            if !bad.is_empty() {
                out.push(format!("case {case} {edits:?}:\n{}", bad.join("\n")));
            }
        }
        let path = h.path.clone();
        drop(h.m);
        let _ = std::fs::remove_file(path);
    }
    assert!(ran * 4 >= total, "only {ran} of {total} cases were valid");
    assert!(out.is_empty(), "{} of {ran} cases:\n{}", out.len(), out[..out.len().min(4)].join("\n"));
}

#[test]
fn undo_exact_random_edits_in_one_step() {
    random_steps(1..161);
}

#[test]
#[ignore = "nightly: many more seeds"]
fn undo_exact_random_edits_long() {
    random_steps(161..3001);
}
