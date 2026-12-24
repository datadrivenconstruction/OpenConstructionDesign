// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The walls schedule looks up openings and types by id; the AI tools build the table once.

use super::*;
use crate::opening_tool::Placed;

/// `n` walls (clones of one drawn wall, distinct ids), `m` openings spread over them.
fn model(n: i64, m: i64) -> Editor {
    let mut e = Editor::new_in_memory().unwrap();
    tests::room(&mut e);
    let proto = e.walls[0].clone();
    let op = Placed {
        id: 0,
        wall: 0,
        along: 1.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: OpKind::Door,
        flip: Default::default(),
    };
    e.walls = (0..n)
        .map(|i| crate::editor::Wall { id: 1000 + i, ..proto.clone() })
        .collect();
    e.openings = (0..m)
        .map(|i| Placed { id: 50_000 + i, wall: 1000 + (i * 7) % n, kind: if i % 3 == 0 { OpKind::Window } else { OpKind::Door }, ..op })
        .collect();
    // an opening on a wall that does not exist, a wall of an unknown type
    e.openings.push(Placed { id: 99_999, wall: -5, ..op });
    e.walls[0].wall_type = 424_242;
    e
}

/// The algorithm before the change: a scan of all openings and types per wall.
fn old_rows(e: &Editor) -> Vec<(i64, String, f64, f64)> {
    e.walls
        .iter()
        .map(|w| {
            let ty = e.types.iter().find(|t| t.id == w.wall_type);
            let ops = e.openings.iter().filter(|o| o.wall == w.id).count();
            (w.id, ty.map_or("\u{2014}".into(), |t| t.name.clone()), ty.map_or(0.0, |t| t.thickness()), ops as f64)
        })
        .collect()
}

fn key(tb: &Table, k: &str) -> usize {
    tb.cols.iter().position(|c| c.key == k).unwrap()
}

#[test]
fn walls_rows_equal_the_old_scan_on_a_small_model() {
    let e = model(40, 130);
    let tb = build_in(&e, Cat::Walls, false);
    let (ty, th, ops) = (key(&tb, "type"), key(&tb, "th"), key(&tb, "ops"));
    let old = old_rows(&e);
    assert_eq!(tb.rows.len(), old.len());
    for (r, (id, name, thick, n)) in tb.rows.iter().zip(&old) {
        assert_eq!(r.id, *id);
        assert_eq!(r.vals[ty], Val::T(name.clone()));
        assert_eq!(r.vals[th], Val::N(*thick));
        assert_eq!(r.vals[ops], Val::N(*n));
    }
    assert_eq!(tb.rows[0].vals[ty], Val::T("\u{2014}".into()), "unknown type");
    assert!(old.iter().any(|o| o.3 > 0.0), "the model has walls with openings");
}

#[test]
fn big_walls_schedule_is_linear() {
    let e = model(5_000, 10_000);
    VISITS.with(|v| v.set(0));
    let tb = build_in(&e, Cat::Walls, false);
    let visits = VISITS.with(|v| v.get());
    assert_eq!(tb.rows.len(), 5_000);
    let ops = key(&tb, "ops");
    let total: f64 = tb.rows.iter().map(|r| if let Val::N(x) = r.vals[ops] { x } else { 0.0 }).sum();
    assert_eq!(total, 10_000.0, "every opening on an existing wall is counted once");
    // each type and each opening once; a scan per wall would look at 5 000 x 10 001 openings alone
    assert_eq!(visits, (e.types.len() + e.openings.len()) as u64);
}

#[test]
fn pair_equals_two_builds_for_every_category() {
    let e = model(30, 60);
    for cat in [Cat::Walls, Cat::Doors, Cat::Windows, Cat::Slabs, Cat::Rooms, Cat::Curtains, Cat::Roofs] {
        let (en, ru) = build_pair(&e, cat, &Scope::Levels(vec![e.level]));
        for (got, lang) in [(&en, false), (&ru, true)] {
            let want = build_in(&e, cat, lang);
            assert_eq!(got.cols.len(), want.cols.len(), "{cat:?}");
            for (a, b) in got.cols.iter().zip(&want.cols) {
                assert_eq!((&a.key, &a.title, a.kind, a.edit, a.width, &a.choices), (&b.key, &b.title, b.kind, b.edit, b.width, &b.choices), "{cat:?} {lang}");
            }
            assert_eq!(got.rows.len(), want.rows.len(), "{cat:?}");
            for (a, b) in got.rows.iter().zip(&want.rows) {
                assert_eq!((a.id, a.sub, &a.vals), (b.id, b.sub, &b.vals), "{cat:?} {lang}");
            }
            assert_eq!(got.phases, want.phases, "{cat:?}");
        }
    }
}
