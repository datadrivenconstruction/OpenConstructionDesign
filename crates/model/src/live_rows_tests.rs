// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::walls::{LayerSpec, OpeningSpec, WallSpec};

fn base(walls: usize) -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("Ground", 0.0).unwrap();
    let ty = m.add_wall_type("W", &[LayerSpec { material: "brick".into(), thickness: 0.3 }]).unwrap();
    for i in 0..walls {
        m.add_wall(&wall(lv, ty, i as f64 * 5.0)).unwrap();
    }
    (m, lv, ty)
}

fn wall(level: i64, wall_type: i64, y: f64) -> WallSpec {
    WallSpec { a: (0.0, y), b: (4.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
}

fn door() -> OpeningSpec {
    OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }
}

/// The same project open at two participants.
fn pair(walls: usize) -> (Model, Model, i64, i64) {
    let (a, lv, ty) = base(walls);
    let mut b = Model::from_bytes(&a.to_bytes().unwrap()).unwrap();
    let mut a = a;
    a.live_watch(Some(4)).unwrap();
    b.live_watch(Some(6)).unwrap();
    (a, b, lv, ty)
}

#[test]
fn ids_given_out_at_the_same_time_do_not_meet_and_both_models_end_equal() {
    let (mut a, mut b, lv, ty) = pair(3);
    let mut ids = BTreeSet::new();
    for (m, slot, y) in [(&mut a, 4, 100.0), (&mut b, 6, 200.0)] {
        for i in 0..3 {
            let w = m.add_wall(&wall(lv, ty, y + f64::from(i) * 5.0)).unwrap();
            let o = m.add_opening(w, &door()).unwrap();
            assert_eq!((participant_of(w), participant_of(o)), (slot, slot), "wall {w}, opening {o}");
            assert!(ids.insert(("wall", w)) && ids.insert(("opening", o)));
        }
        // the first row of a table that was empty at both
        let l = m.add_level(&format!("L{slot}"), f64::from(slot as i32) * 3.0).unwrap();
        assert!(ids.insert(("level", l)));
    }
    let (da, db) = (a.live_take().unwrap(), b.live_take().unwrap());
    assert!(da.refused.is_empty() && db.refused.is_empty(), "{:?} {:?}", da.refused, db.refused);
    b.live_put(&da).unwrap();
    a.live_put(&db).unwrap();
    assert_eq!(first_difference(&a.db, &b.db).unwrap(), "meta or a table outside the shared ones");
    assert_eq!(a.content_hash().unwrap(), b.content_hash().unwrap());
    assert_eq!(crate::regen::derived_diff(&a.db, &b.db).unwrap(), None);
    let n: i64 = a.db.query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 9, "no placeholder row is left");
    assert!(a.check_integrity().unwrap().is_empty());
}

#[test]
fn taking_an_edit_back_leaves_the_rows_of_the_others() {
    let (mut a, mut b, lv, ty) = pair(2);
    let before = a.content_hash().unwrap();
    let mine = a.add_wall(&wall(lv, ty, 50.0)).unwrap();
    let da = a.live_take().unwrap();
    let theirs = b.add_wall(&wall(lv, ty, 90.0)).unwrap();
    a.live_put(&b.live_take().unwrap()).unwrap();
    a.live_take().unwrap();
    a.live_put(&da.inverse()).unwrap();
    let has = |m: &Model, id: i64| -> bool {
        m.db.query_row("SELECT EXISTS(SELECT 1 FROM wall WHERE id=?1)", [id], |r| r.get(0)).unwrap()
    };
    assert!(!has(&a, mine) && has(&a, theirs));
    assert_ne!(a.content_hash().unwrap(), before);
    assert_eq!(a.content_hash().unwrap(), b.content_hash().unwrap());
}

/// Inside a trigger the conflict clause of the outer statement wins: a row replaced twice in one
/// edit is still sent with the values it had before the edit.
#[test]
fn a_row_replaced_twice_keeps_its_first_state() {
    let (mut a, _, _, _) = pair(1);
    let put = "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES('wall',1,'k',?1,'')";
    a.db.execute(put, ["first"]).unwrap();
    a.live_take().unwrap();
    a.db.execute(put, ["second"]).unwrap();
    a.db.execute(put, ["third"]).unwrap();
    let d = a.live_take().unwrap();
    let old: Vec<&RowEdit> = d.rows.iter().filter(|r| r.table == "prop" && r.old.is_some()).collect();
    assert_eq!(old.len(), 1, "{:?}", d.rows);
    assert!(old[0].old.as_ref().unwrap().contains(&Value::Text("first".into())), "{:?}", d.rows);
}

fn count(m: &Model, sql: &str) -> i64 {
    m.db.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn outside_a_session_numbers_go_up_by_one_and_nothing_is_noted() {
    let (mut m, lv, ty) = base(2);
    let on = "SELECT count(*) FROM temp.sqlite_master WHERE name LIKE 'live%'";
    let next = |m: &mut Model, y: f64| {
        let top = count(m, "SELECT max(id) FROM wall");
        assert_eq!(m.add_wall(&wall(lv, ty, y)).unwrap(), top + 1);
    };
    assert_eq!(count(&m, on), 0);
    next(&mut m, 100.0);
    m.live_watch(Some(9)).unwrap();
    let first = m.add_wall(&wall(lv, ty, 110.0)).unwrap();
    assert_eq!(participant_of(first), 9);
    assert_eq!(m.add_wall(&wall(lv, ty, 115.0)).unwrap(), first + 1, "in the own block numbers go up by one too");
    m.live_take().unwrap();
    m.live_unwatch().unwrap();
    assert_eq!(count(&m, on), 0, "no trigger and no table is left");
    next(&mut m, 120.0);
    next(&mut m, 130.0);
}

#[test]
fn the_number_of_a_deleted_row_is_not_given_again() {
    let (mut a, mut b, lv, ty) = pair(1);
    let one = a.add_wall(&wall(lv, ty, 50.0)).unwrap();
    b.live_put(&a.live_take().unwrap()).unwrap();
    a.delete_wall(one).unwrap();
    let two = a.add_wall(&wall(lv, ty, 60.0)).unwrap();
    assert_eq!(two, one + 1);
    a.undo().unwrap();
    let three = a.add_wall(&wall(lv, ty, 65.0)).unwrap();
    assert!(three > two, "{three} after {two}");
    a.delete_wall(three).unwrap();
    let d = a.live_take().unwrap();
    b.live_put(&d).unwrap();
    // the file opened again, by the same participant and by the next holder of its number
    for m in [&a, &b] {
        let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
        m.live_watch(Some(4)).unwrap();
        let four = m.add_wall(&wall(lv, ty, 70.0)).unwrap();
        assert!(four > one && participant_of(four) == 4, "{four}");
    }
    let mut a = Model::from_bytes(&a.to_bytes().unwrap()).unwrap();
    a.live_watch(Some(4)).unwrap();
    assert!(a.add_wall(&wall(lv, ty, 70.0)).unwrap() > three);
}

#[test]
fn rows_without_an_id_and_with_keys_of_several_columns_keep_apart() {
    let (mut a, mut b, _, _) = pair(1);
    let put = "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES('wall',1,?1,'v','')";
    for (m, slot) in [(&mut a, 4i64), (&mut b, 6)] {
        for i in 0..3 {
            let l = LayerSpec { material: format!("m{i}"), thickness: 0.1 };
            m.add_wall_type(&format!("T{slot}-{i}"), &[l.clone(), l]).unwrap();
            m.db.execute(put, [format!("k{slot}-{i}")]).unwrap();
        }
        for t in ["wall_type_layer", "prop"] {
            let n = format!("SELECT count(*) FROM {t} WHERE rowid/{BLOCK}%{BLOCK}={slot}");
            assert_eq!(count(m, &n), if t == "prop" { 3 } else { 6 }, "{t}");
        }
    }
    let (da, db) = (a.live_take().unwrap(), b.live_take().unwrap());
    assert_eq!(a.live_meet(&da, &db).unwrap(), vec![]);
    b.live_put(&da).unwrap();
    a.live_put(&db).unwrap();
    assert_eq!(a.content_hash().unwrap(), b.content_hash().unwrap());
    // the same key from both, under two row numbers: seen before anything is written
    a.db.execute(put, ["same"]).unwrap();
    b.db.execute(put, ["same"]).unwrap();
    let (da, db) = (a.live_take().unwrap(), b.live_take().unwrap());
    assert_ne!(da.rows[0].rowid, db.rows[0].rowid);
    assert_eq!(a.live_meet(&da, &db).unwrap(), vec![("prop".to_string(), da.rows[0].rowid)]);
}

/// The same project with numbers above `u32::MAX`, as a long shared project would have.
#[test]
fn numbers_above_32_bits_work_in_the_model() {
    let (mut m, lv, ty) = base(2);
    let high = r#"INSERT INTO meta(key,value) SELECT 'live:high',json_group_object(name,5000000000)
                  FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite%'"#;
    m.db.execute(high, []).unwrap();
    m.live_watch(Some(1023)).unwrap();
    let w = m.add_wall(&wall(lv, ty, 50.0)).unwrap();
    let o = m.add_opening(w, &door()).unwrap();
    assert!(w > i64::from(u32::MAX) && o > i64::from(u32::MAX) && participant_of(w) == 1023, "{w} {o}");
    let area: f64 = m.db.query_row("SELECT sum(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap();
    assert!((area - 0.3 * (12.0 - 0.9 * 2.1)).abs() < 1e-6, "{area}");
    assert!(m.check_integrity().unwrap().is_empty());
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(count(&m, "SELECT count(*) FROM wall"), 2);
}

/// A level prepared in portions gives the same first edit as a level computed at once.
#[test]
fn an_index_prepared_in_portions_is_the_index_of_the_whole() {
    let (mut m, lv, ty) = base(0);
    let mut specs = vec![];
    for i in 0..9 {
        for j in 0..9 {
            let (x, y) = (f64::from(i) * 4.0, f64::from(j) * 4.0);
            for b in [(x + 4.0, y), (x, y + 4.0)] {
                specs.push(WallSpec { a: (x, y), b, ..wall(lv, ty, 0.0) });
            }
        }
    }
    let ids = m.add_walls(&specs).unwrap();
    let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    let mut portions = 1;
    while !m.warm_index(std::time::Duration::ZERO).unwrap() {
        portions += 1;
    }
    assert!(portions > 4, "{portions} portions of {} walls", ids.len());
    let near = crate::regen::near_passes();
    m.set_wall_axis(ids[80], specs[80].a, (specs[80].b.0 - 2.0, specs[80].b.1)).unwrap();
    assert_eq!(crate::regen::near_passes(), near + 1, "the first edit recomputes its neighbours only");
    let full = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    crate::regen::full(&full.db).unwrap();
    assert_eq!(crate::regen::derived_diff(&full.db, &m.db).unwrap(), None);
}

/// A participant that fills its block goes on in its next one; the other is not in the way.
#[test]
fn a_full_block_goes_on_in_the_next_one() {
    let (mut a, mut b, _, _) = pair(1);
    let put = "INSERT INTO prop(kind,ref,key,value,unit) VALUES('wall',1,?1,'v','')";
    for i in 0..1500 {
        a.db.execute(put, [format!("a{i}")]).unwrap();
        b.db.execute(put, [format!("b{i}")]).unwrap();
    }
    for (m, slot) in [(&a, 4), (&b, 6)] {
        assert_eq!(count(m, &format!("SELECT count(*) FROM prop WHERE rowid/{BLOCK}%{BLOCK}={slot}")), 1500);
    }
    let (da, db) = (a.live_take().unwrap(), b.live_take().unwrap());
    assert_eq!(da.rows.len(), 1500);
    assert_eq!(a.live_meet(&da, &db).unwrap(), vec![]);
}

#[test]
fn an_edit_that_failed_or_changed_nothing_sends_nothing() {
    let (mut a, _, lv, ty) = pair(1);
    let mut bad = wall(lv, ty, 10.0);
    bad.wall_type = 999_999;
    assert!(a.add_wall(&bad).is_err());
    assert!(a.live_take().unwrap().is_empty());
    a.add_wall(&wall(lv, ty, 10.0)).unwrap();
    a.undo().unwrap();
    let d = a.live_take().unwrap();
    assert!(d.rows.is_empty(), "{:?}", d.rows);
}

#[test]
fn values_come_back_exactly_from_the_notes() {
    let db = Connection::open_in_memory().unwrap();
    for v in [
        Value::Null,
        Value::Integer(i64::MIN),
        Value::Real(0.1 + 0.2),
        Value::Real(-1.0e-300),
        Value::Text("it's 'X''1'".into()),
        Value::Blob(vec![0, 255, 16]),
    ] {
        let s: String = db.query_row("SELECT quote(?1)", [&v], |r| r.get(0)).unwrap();
        assert_eq!(unquote(&s), Some(v), "{s}");
    }
}

#[test]
fn a_table_outside_the_shared_ones_is_refused() {
    let (mut a, _, _, _) = pair(1);
    let row = RowEdit { table: "op".into(), rowid: 1, old: None, new: None };
    let d = RowDelta { cols: BTreeMap::from([("op".into(), vec!["seq".into()])]), rows: vec![row], refused: BTreeSet::new() };
    assert!(a.live_put(&d).is_err());
}

/// Cost of the notes and of a foreign edit on a large model, in milliseconds (release, by hand).
#[test]
#[ignore]
fn live_rows_cost() {
    let ms = |t: web_time::Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mid = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1])
    };
    for n in [1000usize, 10_000] {
        let (mut m, lv, ty) = base(0);
        let specs: Vec<WallSpec> = (0..n).map(|i| wall(lv, ty, i as f64 * 5.0)).collect();
        m.add_walls(&specs).unwrap();
        let mut b = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
        let add = |m: &mut Model, k: usize| -> Vec<f64> {
            (0..15)
                .map(|i| {
                    let t = web_time::Instant::now();
                    m.add_wall(&wall(lv, ty, (n + k + i) as f64 * 5.0)).unwrap();
                    ms(t)
                })
                .collect()
        };
        let plain = mid(add(&mut m, 0));
        let mut warm = vec![];
        loop {
            let t = web_time::Instant::now();
            let done = b.warm_index(std::time::Duration::from_millis(8)).unwrap();
            warm.push(ms(t));
            if done {
                break;
            }
        }
        println!("LIVE {n} walls: index in {} portions, {:.0} ms in all, longest {:.1}", warm.len(), warm.iter().sum::<f64>(), mid(warm.clone()).1);
        let mut cold = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
        let t = web_time::Instant::now();
        m.live_watch(Some(4)).unwrap();
        let on = ms(t);
        let noted = mid(add(&mut m, 100));
        b.live_watch(Some(6)).unwrap();
        let first = m.live_take().unwrap();
        cold.live_watch(Some(8)).unwrap();
        for (what, m) in [("cold", &mut cold), ("warm", &mut b)] {
            let t = web_time::Instant::now();
            let (r, phases) = crate::perf::scoped(|| m.live_put(&first));
            r.unwrap();
            let p: Vec<String> = phases.iter().map(|p| format!("{} {:.1}", p.name, p.ms)).collect();
            println!("LIVE {n} walls: first foreign edit, {what} index: {:.1} ms ({})", ms(t), p.join(", "));
        }
        let (mut take, mut put) = (vec![], vec![]);
        for i in 0..15 {
            m.add_wall(&wall(lv, ty, (n + 200 + i) as f64 * 5.0)).unwrap();
            let t = web_time::Instant::now();
            let d = m.live_take().unwrap();
            take.push(ms(t));
            let t = web_time::Instant::now();
            b.live_put(&d).unwrap();
            put.push(ms(t));
            b.live_take().unwrap();
        }
        for (what, m) in [("session", &mut m), ("plain", &mut cold)] {
            if what == "plain" {
                m.live_unwatch().unwrap();
            }
            let more: Vec<WallSpec> = (0..1000).map(|i| wall(lv, ty, (n + 1000 + i) as f64 * 5.0)).collect();
            let t = web_time::Instant::now();
            m.add_walls(&more).unwrap();
            println!("LIVE {n} walls: 1000 more in one step, {what}: {:.0} ms", ms(t));
        }
        m.update_level(lv, "Ground floor", 0.0).unwrap();
        let d = m.live_take().unwrap();
        let t = web_time::Instant::now();
        let (r, phases) = crate::perf::scoped(|| b.live_put(&d));
        r.unwrap();
        let p: Vec<String> = phases.iter().map(|p| format!("{} {:.1}", p.name, p.ms)).collect();
        println!("LIVE {n} walls: foreign level edit (whole recompute): {:.1} ms ({})", ms(t), p.join(", "));
        let (take, put) = (mid(take), mid(put));
        println!(
            "LIVE {n} walls: add {:.1}/{:.1} ms, add noted {:.1}/{:.1}, watch on {on:.0}, take {:.1}/{:.1}, put {:.1}/{:.1} (median/max)",
            plain.0, plain.1, noted.0, noted.1, take.0, take.1, put.0, put.1
        );
    }
}
