// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway speed probe: click, selection, edit, undo, opening lookups, 3D scene.
mod speed_common;
use ddc_app::editor::{OpFn, Sel};
use ddc_app::selection::{self, BoxMode};
use ddc_app::wall_tool::{Event, Mode};
use ddc_geom::v2;
use ddc_model::Model;
use speed_common::*;
use std::sync::Arc;

#[test]
#[ignore = "speed probe"]
fn speed_edit() {
    let mut ed = model(false);
    ed.set_mode(Mode::Select);
    let first = ed.walls[0].id;
    row("full_reload", |_| timed(|| ed.reload().unwrap()));
    row("plan_click_wall", |i| {
        let p = v2(1.0 + (i % 5) as f64 * CELL, 0.0);
        timed(|| ed.handle(Event::Click(p)))
    });
    row("door_under_miss", |_| timed(|| ed.opening_at(v2(-500.0, -500.0))));
    row("plan_door_symbols", |_| timed(|| ed.opening_symbols().len()));
    let far = v2(5000.0, 5000.0);
    let all = selection::in_box(&ed, v2(-5.0, -5.0), far, BoxMode::Crossing, |_| true);
    println!("INFO box_all={}", all.len());
    row("box_select_all", |_| {
        timed(|| selection::in_box(&ed, v2(-5.0, -5.0), far, BoxMode::Crossing, |_| true).len())
    });
    row("combine_all", |_| timed(|| selection::combine(&[], &all, false, false).len()));
    let h = ed.walls[0].height;
    let prop = ddc_app::geom_props::rows()
        .into_iter()
        .find(|r| r.kind == "wall" && r.key == "geom.height")
        .expect("wall height row");
    let set = prop.set;
    row("edit_wall_height", |i| {
        let v = h + 0.1 * (i + 1) as f64;
        timed(|| ed.run_op(OpFn(Arc::new(move |m: &mut Model| set(m, first, v)))).unwrap())
    });
    row("undo", |_| timed(|| ed.undo()));
    row("redo", |_| timed(|| ed.redo()));
    row("scene_rebuild", |_| timed(|| ed.scene().meshes.len()));
    ed.selection = vec![Sel::Wall(first)];
    row("chain_select", |_| timed(|| selection::wall_chain(&ed, first).len()));
}
