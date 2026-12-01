// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rows the change journal reports as new elements (`Model::retaken_since`).

use ddc_model::{CurtainSpec, GridLines, LayerSpec, Model, RailingHost, RailingSpec, RoomSpec, WallSpec};
use rusqlite::params;

use crate::editor::{Editor, OpFn};

const SAME_ROW: &str = "INSERT OR REPLACE INTO wall SELECT * FROM wall WHERE id=?1";

fn model(n: usize) -> (Model, WallSpec, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L", 0.0).unwrap();
    let layer = LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let wall_type = m.add_wall_type("T", &[layer]).unwrap();
    let at = |k: usize| {
        let y = k as f64 * 5.0;
        WallSpec { a: (0.0, y), b: (4.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
    };
    let ids = m.add_walls(&(0..n).map(at).collect::<Vec<_>>()).unwrap();
    (m, at(n + 10), ids)
}

fn taken(m: &Model, since: u64, id: i64) -> Option<u64> {
    m.retaken_since(since).get(&("wall".to_string(), id)).copied()
}

#[test]
fn spans_of_the_journal() {
    let (mut m, w, ids) = model(3);
    let last = ids[2];
    let h0 = m.change_head();
    m.delete_wall(last).unwrap();
    assert!(m.retaken_since(h0).is_empty());
    let h1 = m.change_head();
    assert_eq!(m.add_wall(&w).unwrap(), last);
    assert!(taken(&m, h0, last).is_some_and(|gone| gone >= h0));
    assert!(taken(&m, h1, last).is_some_and(|gone| gone < h1), "deleted before this span");
    assert!(m.retaken_since(m.change_head()).is_empty());
}

#[test]
fn an_edit_or_a_row_written_over_is_the_same_wall() {
    let (mut m, _, ids) = model(3);
    let h = m.change_head();
    m.set_wall_axis(ids[2], (0.0, 10.0), (6.0, 10.0)).unwrap();
    m.batch_walls("wall_over", |db| Ok(db.execute(SAME_ROW, [ids[2]])?)).unwrap();
    assert!(m.retaken_since(h).is_empty());
}

#[test]
fn undo_brings_the_same_wall_back() {
    let (mut m, w, ids) = model(3);
    let last = ids[2];
    let h = m.change_head();
    m.delete_wall(last).unwrap();
    m.undo().unwrap();
    assert!(m.retaken_since(h).is_empty(), "delete, undo");
    m.set_wall_axis(last, (0.0, 10.0), (6.0, 10.0)).unwrap();
    m.undo().unwrap();
    assert!(m.retaken_since(h).is_empty(), "edit, undo");
    m.delete_wall(last).unwrap();
    assert_eq!(m.add_wall(&w).unwrap(), last);
    m.undo().unwrap();
    assert!(m.retaken_since(h).is_empty(), "delete, add, undo of the add");
    assert_eq!(m.add_wall(&w).unwrap(), last);
    assert!(taken(&m, h, last).is_some(), "added again");
    m.undo().unwrap();
    m.undo().unwrap();
    assert!(m.retaken_since(h).is_empty(), "everything undone");
    let n: i64 = m.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 3);
}

#[test]
fn a_rollback_to_a_mark_leaves_nothing_and_a_replay_is_seen() {
    let (mut m, w, ids) = model(3);
    let (h, top) = (m.change_head(), m.op_top().unwrap());
    for _ in 0..2 {
        m.delete_wall(ids[2]).unwrap();
        assert_eq!(m.add_wall(&w).unwrap(), ids[2]);
        assert!(taken(&m, h, ids[2]).is_some());
        m.rollback_to(top).unwrap();
        assert!(m.retaken_since(h).is_empty());
    }
}

#[test]
fn a_rolled_back_transaction_leaves_nothing() {
    let (mut m, w, ids) = model(3);
    let h = m.change_head();
    m.trial(|m| {
        m.delete_wall(ids[2])?;
        m.add_wall(&w)
    })
    .unwrap();
    assert!(m.retaken_since(h).is_empty());
    m.batch_walls("wall_over", |db| Ok(db.execute(SAME_ROW, [ids[2]])?)).unwrap();
    assert!(m.retaken_since(h).is_empty());
}

#[test]
fn an_operation_refused_inside_a_plan_deleted_nothing() {
    let (mut m, _, ids) = model(3);
    let h = m.change_head();
    m.atomic("plan", |m| {
        let refused = m.batch_walls("wall_refused", |db| {
            db.execute("DELETE FROM wall WHERE id=?1", params![ids[2]])?;
            Err::<(), _>(ddc_model::Error::Invalid("refused".into()))
        });
        assert!(refused.is_err());
        m.batch_walls("wall_over", |db| Ok(db.execute(SAME_ROW, [ids[2]])?))
    })
    .unwrap();
    assert!(m.retaken_since(h).is_empty());
}

#[test]
fn a_plan_of_thousands_of_rows_keeps_every_id() {
    let n = 5000;
    let (mut m, w, ids) = model(n);
    let h = m.change_head();
    m.atomic("plan", |m| {
        m.delete_walls(&ids[1..])?;
        let specs: Vec<WallSpec> = (1..n)
            .map(|k| {
                let y = (n + k) as f64 * 5.0;
                WallSpec { a: (0.0, y), b: (4.0, y), ..w.clone() }
            })
            .collect();
        m.add_walls(&specs)
    })
    .unwrap();
    let got = m.retaken_since(h);
    assert_eq!(got.keys().filter(|k| k.0 == "wall").count(), n - 1);
}

#[test]
fn an_edited_curtain_wall_is_the_same_curtain_wall() {
    let (mut m, w, _) = model(1);
    let sec = ddc_model::MullionSection::Rect { w: 0.05, d: 0.1 };
    let spec = CurtainSpec {
        level: w.level,
        name: "C".into(),
        a: (0.0, 50.0),
        b: (6.0, 50.0),
        bulge: 0.0,
        base_offset: 0.0,
        height: 3.0,
        u: GridLines::Spacing(1.5),
        v: GridLines::Spacing(1.5),
        interior: sec,
        border: sec,
        lines: Default::default(),
        top: vec![],
    };
    let id = m.add_curtain_wall(&spec).unwrap();
    let h = m.change_head();
    m.set_curtain_wall(id, &CurtainSpec { height: 3.5, ..spec }).unwrap();
    assert!(m.retaken_since(h).is_empty());
}

#[test]
fn recomputed_rooms_are_the_same_rooms() {
    let (mut m, w, _) = model(1);
    let p = [(50.0, 0.0), (54.0, 0.0), (54.0, 4.0), (50.0, 4.0)];
    let side = |k: usize| WallSpec { a: p[k], b: p[(k + 1) % 4], ..w.clone() };
    let ids = m.add_walls(&(0..4).map(side).collect::<Vec<_>>()).unwrap();
    let room = RoomSpec { level: w.level, name: "R".into(), number: "1".into(), point: (52.0, 2.0), height: 3.0 };
    m.add_room(&room).unwrap();
    let h = m.change_head();
    m.set_wall_axis(ids[0], (50.0, -1.0), (54.0, -1.0)).unwrap();
    m.undo().unwrap();
    assert!(m.retaken_since(h).is_empty());
}

#[test]
fn an_undone_replacement_made_again_is_seen_again() {
    let (mut m, w, ids) = model(3);
    let h = m.change_head();
    for _ in 0..2 {
        m.atomic("swap", |m| {
            m.delete_wall(ids[2])?;
            m.add_wall(&w)
        })
        .unwrap();
        assert!(taken(&m, h, ids[2]).is_some());
        m.undo().unwrap();
        assert!(m.retaken_since(h).is_empty());
    }
}

#[test]
fn the_redo_of_the_editor_is_seen_again() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (m, w, ids) = model(3);
    ed.replace_model(m).unwrap();
    let h = ed.model.change_head();
    let last = ids[2];
    ed.run_op(OpFn(std::sync::Arc::new(move |m: &mut Model| {
        m.delete_wall(last)?;
        m.add_wall(&w).map(|_| ())
    })))
    .unwrap();
    let placed = |ed: &Editor| -> f64 {
        ed.model.sql().query_row("SELECT ay FROM wall WHERE id=?1", [last], |r| r.get(0)).unwrap()
    };
    assert_eq!(placed(&ed), 65.0);
    for _ in 0..2 {
        assert!(taken(&ed.model, h, last).is_some());
        ed.undo();
        assert_eq!(placed(&ed), 10.0, "setup: undo");
        assert!(ed.model.retaken_since(h).is_empty());
        ed.redo();
        assert_eq!(placed(&ed), 65.0, "setup: redo");
    }
    assert!(taken(&ed.model, h, last).is_some());
}

#[test]
fn a_railing_put_in_place_is_the_same_railing() {
    let (mut m, w, _) = model(1);
    let spec = RailingSpec::new(w.level, RailingHost::Path(vec![(0.0, 0.0, 0.0), (3.0, 0.0, 0.0)]));
    let id = m.add_railing(&spec).unwrap();
    let h = m.change_head();
    let higher = RailingSpec { height: 1.1, ..spec };
    m.batch_walls("wall_railing", |db| ddc_model::put_railing(db, &higher, Some(id))).unwrap();
    assert!(m.retaken_since(h).is_empty());
}

#[test]
fn a_wall_undo_brought_back_is_not_waiting_for_another() {
    let (mut m, _, ids) = model(3);
    let h = m.change_head();
    m.delete_wall(ids[2]).unwrap();
    m.undo().unwrap();
    m.batch_walls("wall_over", |db| Ok(db.execute(SAME_ROW, [ids[2]])?)).unwrap();
    assert!(m.retaken_since(h).is_empty());
}
