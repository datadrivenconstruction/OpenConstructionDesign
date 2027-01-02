// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::{Near, LOOKED};
use crate::editor::{Editor, OpFn, Sel};
use crate::snap::{candidates, SnapCtx};
use ddc_geom::{v2, V2};
use ddc_model::OpeningSpec;
use std::sync::Arc;

/// The answers with the index and with the walk over everything.
fn same(ed: &mut Editor, p: V2, step: usize) {
    let r = ed.tool.radius;
    let all = ed.tool.snap_walls().into_owned();
    let near = ed.tool.walls_around(p, r);
    let ask = |walls: &[_]| {
        let ctx = SnapCtx { walls, draft: &[], from: Some(v2(1.0, 1.0)), grid: 0.0, radius: r };
        format!("{:?}", candidates(&ctx, p))
    };
    assert_eq!(ask(&near), ask(&all), "snaps at {p:?} after step {step}");
    let frames = crate::angle_aid::frames(p, &[], &ed.tool.walls_around(p, crate::angle_aid::JOIN_M));
    assert_eq!(format!("{frames:?}"), format!("{:?}", crate::angle_aid::frames(p, &[], &all)), "step {step}");
    let with = (ed.pick_at(p, &|_| true), ed.opening_at(p));
    let index = std::mem::take(&mut ed.tool.near);
    let without = (ed.pick_at(p, &|_| true), ed.opening_at(p));
    ed.tool.near = index;
    assert_eq!(with, without, "pick at {p:?} after step {step}");
}

#[test]
fn the_index_answers_as_the_full_walk_after_random_edits() {
    let mut seed = 0x9e37_79b9_u64;
    let mut rnd = move |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let mut ed = Editor::new_in_memory().unwrap();
    let lines: Vec<_> = (0..40)
        .map(|k| {
            let (x, y) = (f64::from(k % 8) * 5.0, f64::from(k / 8) * 5.0);
            (v2(x, y), v2(x + 4.0, y))
        })
        .collect();
    ed.commit_walls(lines);
    assert_eq!(ed.tool.near.len(), ed.tool.walls.len());
    for step in 0..60 {
        let i = rnd(ed.walls.len() as u64) as usize;
        let (id, a, b) = (ed.walls[i].id, ed.walls[i].a, ed.walls[i].b);
        match rnd(6) {
            0 => {
                let d = (rnd(9) as f64 - 4.0, rnd(9) as f64 - 4.0);
                let _ = ed.run_op(OpFn(Arc::new(move |m| m.move_elements(&[ddc_model::Target::Wall(id)], d).map(|_| ()))));
            }
            1 => {
                let along = (b - a).len() / 4.0;
                let spec = OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
                let _ = ed.run_op(OpFn(Arc::new(move |m| m.add_opening(id, &spec).map(|_| ()))));
            }
            2 if ed.walls.len() > 20 => {
                ed.selection = vec![Sel::Wall(id)];
                ed.delete_selection();
            }
            3 => ed.undo(),
            4 => {
                let x = rnd(40) as f64;
                ed.commit_walls(vec![(v2(x, -6.0), v2(x + 90.0, 30.0))]);
            }
            _ => {
                if let Some(o) = ed.openings.first().map(|o| o.id) {
                    ed.selection = vec![Sel::Opening(o)];
                    ed.delete_selection();
                }
            }
        }
        for _ in 0..12 {
            // half of the points lie on a wall
            let p = match ed.walls.get(rnd(ed.walls.len().max(1) as u64) as usize) {
                Some(w) if rnd(2) == 0 => w.a + (w.b - w.a) * (rnd(100) as f64 / 100.0),
                _ => v2(rnd(400) as f64 / 10.0, rnd(250) as f64 / 10.0),
            };
            same(&mut ed, p, step);
        }
    }
}

#[test]
fn a_cursor_move_looks_at_the_walls_around_it_only() {
    let mut ed = Editor::new_in_memory().unwrap();
    let lines: Vec<_> = (0..400)
        .map(|k| {
            let (x, y) = (f64::from(k % 20) * 10.0, f64::from(k / 20) * 10.0);
            (v2(x, y), v2(x + 3.0, y))
        })
        .collect();
    ed.commit_walls(lines);
    LOOKED.with(|c| c.set(0));
    assert!(ed.pick_at(v2(51.0, 50.0), &|_| true).is_some());
    let looked = LOOKED.with(|c| c.get());
    assert!((1..=8).contains(&looked), "{looked} of {}", Near::len(&ed.tool.near));
}
