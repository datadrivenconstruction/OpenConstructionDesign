// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the highlight from the project browser costs in a large model: finding the elements,
//! the look and the boxes of 3D, the marks of the plan. The best of several tries is judged, so a
//! busy machine does not fail it.

use super::big_model::{count, ms, storey, types, NX, NY};
use crate::shell::highlight;
use crate::shell::panels::browser::Act;
use crate::shell::panels::type_dialog::Fam;
use crate::shell::EditorApp;
use ddc_model::Model;
use egui::Rect;
use std::sync::Arc;
use web_time::Instant;

const TRIES: usize = 5;

/// An application on the first of `levels` storeys of `nx` x `ny` rooms, its 3D scene composed,
/// and the rows that name most of it: walls, columns, doors.
fn app(levels: usize, nx: usize, ny: usize) -> (EditorApp, [(&'static str, Act); 3]) {
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let mut first = None;
    for k in 0..levels {
        let lv = m.add_level(&format!("L{k}"), k as f64 * 3.5).unwrap();
        storey(&mut m, lv, ty, nx, ny);
        first.get_or_insert(lv);
    }
    let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
    a.ed.replace_model(m).unwrap();
    a.ed.set_level(first.unwrap());
    a.ed.reload().unwrap();
    let (_, ext) = crate::edit3d::scene3d::compose_with(&mut a.ed, &mut a.view.e3.cache);
    a.view.e3.set_ext(ext);
    let rows = [
        ("walls", Act::Type(Fam::Wall, ty.0)),
        ("columns", Act::Type(Fam::Member, ty.2)),
        ("doors", Act::Size(1, 900, 2100)),
    ];
    (a, rows)
}

/// From the click on a row to its shapes in 3D and in the plan, ms.
fn first_highlight(a: &mut EditorApp, act: Act) -> f64 {
    let ctx = egui::Context::default();
    let _ = ctx.run(Default::default(), |_| {});
    highlight::clear();
    let mut took = 0.0;
    let _ = ctx.run(Default::default(), |cx| {
        egui::CentralPanel::default().show(cx, |ui| {
            let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            let to_s = |p: ddc_geom::V2| egui::pos2((p.x * 4.0) as f32, (800.0 - p.y * 4.0) as f32);
            let th = ddc_ui::theme::of(ui.ctx());
            let (accent, back) = (th.c("accent"), th.c("canvas.paper"));
            let t = Instant::now();
            highlight::set(&a.ed, "row".into(), vec![act]);
            let look = highlight::frame(&a.ed, &a.plan.b.vis, &a.view.e3, 1, accent, back);
            a.view.dim = look.clone();
            highlight::paint_far(&mut a.view, ui, rect);
            highlight::paint_plan(ui.painter(), &a.ed, &a.plan.b.vis, &to_s, rect, (1, 1), accent, back);
            took = ms(t);
            // the next frame finds everything ready
            let again = highlight::frame(&a.ed, &a.plan.b.vis, &a.view.e3, 1, accent, back);
            let (look, again) = (look.expect("a look"), again.expect("a look"));
            assert!(Arc::ptr_eq(&look.marked, &again.marked) && Arc::ptr_eq(&look.far, &again.far));
            assert!(!look.marked.ranges.is_empty() && !look.far.is_empty());
        });
    });
    highlight::clear();
    took
}

fn best(a: &mut EditorApp, act: Act) -> f64 {
    (0..TRIES).map(|_| first_highlight(a, act)).fold(f64::MAX, f64::min)
}

/// Eight times the elements take about eight times as long. A search per element would take
/// sixty-four times; the limit lies between the two.
#[test]
fn the_highlight_grows_with_the_model_and_not_with_its_square() {
    let (mut small, rows) = app(2, 10, 10);
    let (mut large, _) = app(2, 32, 25);
    let grown = count(&large.ed.model) as f64 / count(&small.ed.model) as f64;
    for (name, act) in rows {
        let (s, l) = (best(&mut small, act), best(&mut large, act));
        println!("HIGHLIGHT {name}: {s:.2} ms, {l:.2} ms for {grown:.1} times the elements");
        assert!(l < 4.0 * grown * s.max(0.5), "{name}: {s:.2} ms became {l:.2} ms");
    }
}

/// The first highlight in a project of 100 000 elements, in an optimised build.
#[test]
#[ignore = "heavy, release: 100 000 elements"]
fn the_first_highlight_of_100k_elements_takes_under_200_ms() {
    let (mut a, rows) = app(8, NX, NY);
    let n = count(&a.ed.model);
    assert!(n >= 90_000, "{n} elements");
    for (name, act) in rows {
        let took = best(&mut a, act);
        println!("HIGHLIGHT {name} of {n} elements: {took:.1} ms");
        assert!(took < 200.0, "{name}: {took:.1} ms");
    }
}
