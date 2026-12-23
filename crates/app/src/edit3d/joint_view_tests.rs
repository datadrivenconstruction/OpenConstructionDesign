// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::units::Units;
use ddc_model::{CompHost, CompSpec, LayerSpec, WallSpec};
use egui::{pos2, vec2};

/// `walls` walls with `each` doors; the first door is selected.
fn doors(walls: usize, each: usize) -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let m = &mut ed.model;
    let family = m.load_family(DOOR).unwrap();
    let ctype = m.comp_types(family).unwrap()[0].0;
    let wall_type = m.add_wall_type("W200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let mut first = None;
    for w in 0..walls {
        let y = 5.0 * w as f64;
        let spec = WallSpec { a: (0.0, y), b: (2.0 * each as f64, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let wall = m.add_wall(&spec).unwrap();
        for d in 0..each {
            let mut s = CompSpec::at(level, ctype, 0.5 + 2.0 * d as f64, y + 0.1);
            s.host = CompHost::Wall(wall);
            let id = m.add_component(&s).unwrap();
            first.get_or_insert(id);
        }
    }
    let id = first.unwrap();
    ed.revision += 1;
    ed.selection = vec![Sel::Comp(id)];
    (ed, id)
}

#[test]
fn an_edit_while_playing_leaves_the_part_where_the_model_has_it() {
    let (mut ed, id) = doors(1, 1);
    follow(&mut ed, id);
    ed.joint_view.toggle_play(0.0);
    ed.joint_view.hold(0.5).unwrap();
    let mut vis = crate::isolate::Vis::default();
    hide_into(&ed, &mut vis);
    assert!(vis.hidden.contains(&Sel::Comp(id)), "the saved shape leaves the scene while it is shown moved");

    // a collaborator or the assistant writes, the window has not looked yet
    ed.model.add_level("L9", 9.0).unwrap();
    let mut vis = crate::isolate::Vis::default();
    hide_into(&ed, &mut vis);
    assert!(vis.hidden.is_empty(), "the part would be drawn nowhere");
    follow(&mut ed, id);
    assert!(!ed.joint_view.changed() && !ed.joint_view.playing() && ed.joint_view.posed().is_none());

    // an edit that only says so through the revision
    ed.joint_view.hold(0.5).unwrap();
    ed.revision += 1;
    follow(&mut ed, id);
    assert!(!ed.joint_view.changed());
}

/// Time the window adds for each slider step and each Play frame among several hundred doors
/// (perf run). One frame is 16.7 ms at 60 Hz; half of it is left for painting the model.
#[test]
#[ignore]
fn joint_frame_time() {
    const BOUND_MS: f64 = 8.0;
    let (mut ed, id) = doors(20, 20);
    let ms = |t: web_time::Instant| t.elapsed().as_secs_f64() * 1e3;
    let at = web_time::Instant::now();
    let mark = ed.model.swing_mark().unwrap();
    let found = ed.model.swing_input(Some(&[id])).unwrap().run(&|_, _| true);
    ed.model.swing_checked(mark, &found);
    println!("JOINT doors=400 check_one_door_ms={:.1}", ms(at));

    let ctx = egui::Context::default();
    let clip = Rect::from_min_size(Pos2::ZERO, vec2(1366.0, 768.0));
    let mut time = 0.0;
    let mut frame = |ed: &mut Editor| {
        time += 1.0 / 60.0;
        let input = egui::RawInput { screen_rect: Some(clip), time: Some(time), ..Default::default() };
        let mut spent = 0.0;
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let at = web_time::Instant::now();
                follow(ed, id);
                let mut jp = std::mem::take(&mut ed.joint_view);
                jp.rows(ui, Units::Metric, true);
                let q = ed.model.component_quantities(id).unwrap();
                let project = |p: ddc_geom::V3| {
                    let w = q.placement.apply((p.x, p.y, p.z));
                    Some((pos2(200.0 + 300.0 * w.0 as f32, 500.0 - 300.0 * w.1 as f32), -w.2 as f32))
                };
                let contacts = ed.model.swing_contacts(id).unwrap();
                let meet = jp.meeting(contacts.as_ref());
                if let Some((b, edges)) = jp.posed() {
                    let ink = egui::Color32::GRAY;
                    paint_shape(&ui.painter_at(clip), b, edges, &project, ink, ink);
                }
                std::hint::black_box(meet);
                jp.handle(ui, egui::Id::new("t"), clip, &project, Units::Metric);
                ed.joint_view = jp;
                spent = ms(at);
            });
        });
        spent
    };
    frame(&mut ed);
    let report = |what: &str, mut all: Vec<f64>| {
        all.sort_by(f64::total_cmp);
        let (median, worst) = (all[all.len() / 2], all[all.len() - 1]);
        println!("JOINT {what} median_ms={median:.2} worst_ms={worst:.2} bound_ms={BOUND_MS}");
        assert!(median < BOUND_MS, "{what}: {median:.2} ms");
    };
    let mut steps = vec![];
    for i in 1..=60 {
        let at = web_time::Instant::now();
        ed.joint_view.hold(i as f64 / 60.0).unwrap();
        let posed = ms(at);
        steps.push(posed + frame(&mut ed));
    }
    report("slider_step", steps);
    ed.joint_view.toggle_play(1.0);
    let play = (0..240).map(|_| frame(&mut ed)).collect();
    assert!(ed.joint_view.playing() && ed.joint_view.changed());
    report("play_frame", play);
}
