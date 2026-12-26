// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The second process of `import_bench`: the saved project reopened and driven. Kept apart so
//! that an older tree can take the import phase without the view internals of this one.

use super::{num, out, peak};
use crate::editor::Editor;
use crate::elem::big_model::{ms, Bench};
use crate::shell::EditorApp;
use ddc_model::Model;
use ddc_render::glam::Vec3;
use std::path::Path;
use std::time::Duration;
use web_time::Instant;

fn percentiles(prefix: &str, mut v: Vec<f64>) {
    if v.is_empty() {
        return;
    }
    num(
        &format!("{prefix}_p50_ms"),
        crate::perf_bench::percentile(&mut v, 50),
    );
    num(
        &format!("{prefix}_p95_ms"),
        crate::perf_bench::percentile(&mut v, 95),
    );
}

/// Frames until three in a row ask for nothing more: (first frame, time until at rest), ms.
fn settle(b: &mut Bench) -> (f64, f64) {
    let t = Instant::now();
    let (first, _) = b.frame();
    let mut quiet = 0;
    while quiet < 3 && t.elapsed() < Duration::from_secs(600) {
        let (_, soon) = b.frame();
        quiet = if soon || b.a.warnings_stale() {
            0
        } else {
            quiet + 1
        };
        std::thread::sleep(Duration::from_millis(2));
    }
    if quiet < 3 {
        // the driver turns this into a failed line
        out("unsettled", 1);
    }
    (first, ms(t))
}

fn property_query(m: &Model) {
    let rows: Vec<(String, i64)> = {
        let mut st = m
            .sql()
            .prepare("SELECT kind, ref FROM prop GROUP BY kind, ref LIMIT 200")
            .unwrap();
        let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        r.map(Result::unwrap).collect()
    };
    out("property_elements_sampled", rows.len());
    let one = rows
        .iter()
        .map(|(kind, id)| {
            let t = Instant::now();
            assert!(!m.props(kind, *id).unwrap().is_empty());
            ms(t)
        })
        .collect();
    percentiles("property_of_element", one);
    // every element with a given property: the whole table is read
    let t = Instant::now();
    let hits: i64 = m
        .sql()
        .query_row(
            "SELECT COUNT(*) FROM prop WHERE key LIKE '%.Mark'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    num("property_search_ms", ms(t));
    out("property_search_hits", hits);
}

/// Cursor snaps of the 3D view over a grid of screen points, the camera fitted to the model.
fn snapping(b: &Bench) {
    use crate::edit3d::{math::Cam, pick, snap};
    let Some(bounds) = b.a.scene.bounds else {
        return;
    };
    let t = Instant::now();
    let index = crate::spatial::Index::build(&b.a.scene);
    let mut bodies = pick::Bodies::build(&b.a.ed, &b.a.scene);
    num("snap_prepare_ms", ms(t));
    let size = egui::vec2(1600.0, 1000.0);
    let mut camera = b.a.view.camera.clone();
    camera.fit(&bounds, size.x / size.y);
    let cam = Cam::new(&camera, egui::Rect::from_min_size(egui::Pos2::ZERO, size));
    let (mut times, mut found) = (vec![], 0usize);
    for i in 1..=8 {
        for j in 1..=8 {
            let inp = snap::Input {
                cam: &cam,
                pos: egui::pos2(size.x * i as f32 / 9.0, size.y * j as f32 / 9.0),
                plane: None,
                step: 0.1,
                radius: snap::RADIUS,
                mask: snap::Mask::default(),
                grids: &[],
                exclude: &[],
                hits: None,
                query: pick::Query {
                    index: Some(&index),
                    clip: Default::default(),
                    full: false,
                },
                shapes: &[],
                from: None,
            };
            let t = Instant::now();
            let got = snap::candidates(&mut bodies, &b.a.scene, &inp);
            times.push(ms(t));
            found += usize::from(!got.is_empty());
        }
    }
    percentiles("snap", times);
    out("snap_points_with_a_candidate", found);
}

/// The temporary section plane, switched on and moved across the model, one frame per position.
fn section(b: &mut Bench) {
    use crate::view3d::section_plane::plane_box;
    let Some(bounds) = b.a.scene.bounds else {
        return;
    };
    let t = Instant::now();
    b.a.run("view.section_plane");
    settle(b);
    num("section_on_ms", ms(t));
    let Some(face) = b.a.view.section_plane.map(|c| c.face) else {
        out("section_failed", 1);
        return;
    };
    let (lo, hi): (Vec3, Vec3) = (bounds.min, bounds.max);
    let moves = (1..=20)
        .map(|k| {
            let at = lo[face.axis] + (hi[face.axis] - lo[face.axis]) * k as f32 / 21.0;
            b.a.view.section_box = Some(plane_box(bounds, face, at));
            b.frame().0
        })
        .collect();
    percentiles("section_move_app", moves);
    b.a.run("view.section_plane");
    settle(b);
}

/// Frames on the machine's adapter, waited on the GPU.
fn adapter(b: &Bench) {
    let backends = ddc_render::wgpu::Backends::PRIMARY;
    match ddc_render::synth::bench_on(
        &b.a.scene,
        (1600, 1000),
        40,
        ddc_render::Quality::Medium,
        backends,
    ) {
        Ok(r) => {
            let name = r.adapter.to_lowercase();
            let software = [
                "llvmpipe",
                "swiftshader",
                "softpipe",
                "basic render",
                "warp",
            ]
            .iter()
            .any(|s| name.contains(s));
            out("gpu_adapter", &r.adapter);
            out("software_gpu", u8::from(software));
            num("gpu_setup_ms", r.setup_ms);
            num("gpu_first_frame_ms", r.first_frame_ms);
            num("gpu_orbit_p50_ms", r.moving.p50_ms);
            num("gpu_orbit_p95_ms", r.moving.p95_ms);
            out("triangles_drawn_total", r.moving.last.total_triangles);
        }
        Err(e) => out("gpu_adapter", format_args!("none ({e})")),
    }
}

pub(super) fn view(ddc: &Path) {
    crate::update::set_freq(crate::update::Freq::Never);
    let path = ddc.to_str().unwrap();
    let t = Instant::now();
    let m = Model::open(path).unwrap();
    num("reopen_model_ms", ms(t));
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "bench".into());
    a.ed.bg = true;
    a.view3d = true;
    let mut b = Bench {
        a,
        ctx: egui::Context::default(),
        t: 0.0,
    };
    for _ in 0..3 {
        b.frame();
    }
    let t = Instant::now();
    b.a.ed.replace_model(m).unwrap();
    b.a.view3d = true;
    let (first, rest) = settle(&mut b);
    num("reopen_ms", ms(t));
    num("first_frame_ms", first);
    num("at_rest_ms", rest);
    out("scene_meshes", b.a.scene.meshes.len());
    out("scene_instance_groups", b.a.scene.instanced.len());
    let orbit = (0..40)
        .map(|_| {
            b.a.view.camera.yaw += 0.03;
            b.frame().0
        })
        .collect();
    percentiles("orbit_app", orbit);
    section(&mut b);
    snapping(&b);
    property_query(&b.a.ed.model);
    out("view_peak_no_gpu_bytes", peak());
    adapter(&b);
    // read last: the peak of everything this process did
    out("view_peak_memory_bytes", peak());
}
