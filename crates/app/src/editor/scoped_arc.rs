// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A level with arc walls keeps the scoped reload: an edit rebuilds the lists of the touched
//! walls only (`rebuilt`), and they equal a full reload. The last arc going or the first one
//! coming takes the full reload (every wall of the level changes its plan source).

use super::{fallbacks, hits, rebuilt, FOLLOWED_WALL};
use crate::editor::{Editor, OpFn};
use ddc_model::{Edit, LayerSpec, Model, RoomSpec, WallSpec};
use std::sync::Arc;

struct Fix {
    ed: Editor,
    /// Segments of the long row, west to east.
    row: Vec<i64>,
    /// An arc wall at the east end of the row, joined to its last segment.
    arc_near: i64,
    /// An arc wall far from everything.
    arc_far: i64,
    /// The four walls of a closed room.
    room: Vec<i64>,
}

fn set(m: &mut Model, id: i64, f: impl FnOnce(&mut WallSpec)) -> Result<(), ddc_model::Error> {
    let (mut s, bulge) = crate::query::wall_spec(m, id)?;
    f(&mut s);
    m.apply_edits(&[Edit::Wall { id, spec: s, bulge }])
}

fn bend(ed: &mut Editor, id: i64, bulge: f64) {
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        let (spec, _) = crate::query::wall_spec(m, id)?;
        m.apply_edits(&[Edit::Wall { id, spec, bulge }])
    })))
    .unwrap();
}

fn fixture() -> Fix {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let layer = |m: &str, t: f64| LayerSpec { material: m.into(), thickness: t };
    let ty = ed.model.add_wall_type("A two", &[layer("a", 0.1), layer("b", 0.2)]).unwrap();
    let add = |ed: &mut Editor, a: (f64, f64), b: (f64, f64)| {
        ed.model
            .add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None })
            .unwrap()
    };
    let row: Vec<i64> = (0..30).map(|i| add(&mut ed, (i as f64 * 5.0, 0.0), (i as f64 * 5.0 + 5.0, 0.0))).collect();
    for i in 0..30 {
        add(&mut ed, (i as f64 * 5.0, 10.0), (i as f64 * 5.0 + 5.0, 10.0));
    }
    let arc_near = add(&mut ed, (150.0, 0.0), (156.0, 0.0));
    let arc_far = add(&mut ed, (300.0, 0.0), (306.0, 0.0));
    let room = vec![
        add(&mut ed, (400.0, 0.0), (406.0, 0.0)),
        add(&mut ed, (406.0, 0.0), (406.0, 4.0)),
        add(&mut ed, (406.0, 4.0), (400.0, 4.0)),
        add(&mut ed, (400.0, 4.0), (400.0, 0.0)),
    ];
    ed.model
        .add_room(&RoomSpec { level, name: "R".into(), number: "1".into(), point: (403.0, 2.0), height: 2.7 })
        .unwrap();
    ed.reload().unwrap();
    // the first op after a load regenerates everything (and keys the level cache)
    let w = row[0];
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| set(m, w, |s| s.height = 3.0)))).unwrap();
    bend(&mut ed, arc_near, 0.3);
    bend(&mut ed, arc_far, 0.4);
    // one more edit after the bends: the lists now hold a level with arcs
    let w = row[1];
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| set(m, w, |s| s.height = 3.0)))).unwrap();
    assert!(ed.walls.iter().filter(|w| w.bulge != 0.0).count() == 2);
    Fix { ed, row, arc_near, arc_far, room }
}

fn lists(ed: &Editor) -> String {
    let snap: Vec<_> = ed.tool.walls.iter().map(|s| (s.a, s.b, s.half)).collect();
    format!(
        "{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{}",
        ed.walls, ed.plan, ed.otool.walls, snap, ed.selection, ed.rooms, ed.plan_joined
    )
}

/// One edit: scoped, no fallback, the lists equal a full reload; returns the walls rebuilt.
fn scoped_edit(ed: &mut Editor, what: &str, f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) -> u64 {
    let (h, fb, rb) = (hits(), fallbacks(), rebuilt());
    ed.run_op(OpFn(Arc::new(f))).unwrap();
    assert_eq!(hits(), h + 1, "{what}: takes the scoped reload");
    assert_eq!(fallbacks(), fb, "{what}: the scoped reload did not fail");
    let n = rebuilt() - rb;
    let scoped = lists(ed);
    ed.reload().unwrap();
    assert!(scoped == lists(ed), "{what}: the lists differ from a full reload");
    n
}

#[test]
fn an_edit_far_from_the_arcs_rebuilds_its_neighbourhood_only() {
    let mut f = fixture();
    let total = f.ed.walls.len() as u64;
    let w = f.row[14];
    let n = scoped_edit(&mut f.ed, "height far from arcs", move |m| set(m, w, |s| s.height = 3.4));
    assert!(n >= 1 && n <= 6, "{n} of {total} walls rebuilt");
    let w = f.row[15];
    let n = scoped_edit(&mut f.ed, "end moved far from arcs", move |m| set(m, w, |s| s.b = (s.b.0 + 0.5, s.b.1)));
    assert!(n <= 8, "{n} of {total} walls rebuilt");
}

#[test]
fn edits_beside_and_on_an_arc_equal_a_full_reload() {
    let mut f = fixture();
    let (last, near, far) = (f.row[29], f.arc_near, f.arc_far);
    scoped_edit(&mut f.ed, "wall joined to an arc", move |m| set(m, last, |s| s.height = 3.3));
    scoped_edit(&mut f.ed, "the arc wall: height", move |m| set(m, near, |s| s.height = 3.1));
    for (k, b) in [0.5, -0.35, 0.8].into_iter().enumerate() {
        scoped_edit(&mut f.ed, &format!("the arc wall: bulge {k}"), move |m| {
            let (spec, _) = crate::query::wall_spec(m, near)?;
            m.apply_edits(&[Edit::Wall { id: near, spec, bulge: b }])
        });
    }
    scoped_edit(&mut f.ed, "the far arc", move |m| set(m, far, |s| s.b = (s.b.0 + 1.0, s.b.1 + 0.5)));
    // undo and redo of those edits
    let h = hits();
    f.ed.undo();
    assert_eq!(hits(), h + 1, "undo is scoped on a level with arcs");
    let after = lists(&f.ed);
    f.ed.reload().unwrap();
    assert!(after == lists(&f.ed), "undo: the lists differ from a full reload");
}

#[test]
fn a_room_wall_edit_writes_only_followed_tables() {
    let mut f = fixture();
    let w = f.room[0];
    let h = f.ed.model.change_head();
    f.ed.run_op(OpFn(Arc::new(move |m: &mut Model| set(m, w, |s| s.b = (s.b.0 + 0.5, s.b.1))))).unwrap();
    let ch = f.ed.model.changes_since(h);
    let mut extra: Vec<&String> = ch.rows.keys().filter(|t| !FOLLOWED_WALL.contains(&t.as_str())).collect();
    extra.sort();
    assert!(extra.is_empty() && !ch.all, "tables a wall edit writes that the scoped reload does not follow: {extra:?}");
    let w = f.room[1];
    scoped_edit(&mut f.ed, "room wall", move |m| set(m, w, |s| s.height = 3.2));
}

#[test]
fn the_last_arc_going_or_the_first_coming_takes_the_full_reload() {
    let mut f = fixture();
    let (near, far) = (f.arc_near, f.arc_far);
    bend(&mut f.ed, near, 0.0);
    let h = hits();
    bend(&mut f.ed, far, 0.0);
    assert_eq!(hits(), h, "the last arc straightened: full reload");
    assert!(f.ed.walls.iter().all(|w| w.bulge == 0.0));
    let after = lists(&f.ed);
    f.ed.reload().unwrap();
    assert!(after == lists(&f.ed));
    // the level is straight again and keys its cache by the next edit
    let w = f.row[3];
    f.ed.run_op(OpFn(Arc::new(move |m: &mut Model| set(m, w, |s| s.height = 3.1)))).unwrap();
    let h = hits();
    bend(&mut f.ed, near, 0.3);
    assert_eq!(hits(), h, "the first arc coming: full reload");
    let after = lists(&f.ed);
    f.ed.reload().unwrap();
    assert!(after == lists(&f.ed));
}
