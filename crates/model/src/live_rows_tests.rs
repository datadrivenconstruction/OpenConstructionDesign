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
            assert_eq!((w % STRIDE, o % STRIDE), (slot, slot), "wall {w}, opening {o}");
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
        let t = web_time::Instant::now();
        m.live_watch(Some(4)).unwrap();
        let on = ms(t);
        let noted = mid(add(&mut m, 100));
        b.live_watch(Some(6)).unwrap();
        m.live_take().unwrap();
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
        let (take, put) = (mid(take), mid(put));
        println!(
            "LIVE {n} walls: add {:.1}/{:.1} ms, add noted {:.1}/{:.1}, watch on {on:.0}, take {:.1}/{:.1}, put {:.1}/{:.1} (median/max)",
            plain.0, plain.1, noted.0, noted.1, take.0, take.1, put.0, put.1
        );
    }
}
