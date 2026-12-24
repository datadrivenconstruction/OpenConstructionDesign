// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! GPU tests of the screen-space edges, with the `box_on_plate`, `diff` and `Views` of the
//! tests in `headless.rs`.

use super::*;
use crate::graphics::{AoMode, FrameFx};
use crate::scene::{Aabb, SceneMesh};
use crate::test_env::gpu_skipped;
use glam::Vec3;

/// `lines`: crease lines; `id`: the element/plane cues of the composite (the depth contour is on in both).
fn fx(lines: bool, id: bool) -> FrameFx {
    FrameFx { samples: 4, edges: lines, contour: true, id_edges: id, ..FrameFx::from_quality(Quality::High) }
}

fn shot(s: &Scene, cam: &OrbitCamera, fx: FrameFx) -> Option<Vec<u8>> {
    let mut v = Views::new(s, 1, (160, 100)).ok()?;
    v.fx = Some(fx);
    Some(v.frame(std::slice::from_ref(cam)).remove(0))
}

fn frame(lines: bool, id: bool) -> Option<Vec<u8>> {
    let (s, cam) = box_on_plate();
    shot(&s, &cam, fx(lines, id))
}

fn changed(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| diff(x, y) > 12).count()
}

/// Edges on vs off differ only where an outline can be: a thin set, never a filled region.
#[test]
fn the_screen_space_pass_draws_a_thin_line_not_a_fill() {
    let (Some(off), Some(on)) = (frame(false, false), frame(true, true)) else { return gpu_skipped("no picture") };
    let n = changed(&off, &on);
    let total = off.len() / 4;
    assert!(n > 20, "the box outline shows: {n}");
    assert!(n * 10 < total, "a line, not a fill: {n} of {total}");
}

/// A quad of element `e` in the plane z = 0 between x0 and x1. It runs past the picture: at its rim
/// the ground 12 mm below is another element, which has a line of its own.
fn flat(e: u32, x0: f32, x1: f32) -> SceneMesh {
    SceneMesh {
        element: e,
        tag: 0,
        positions: vec![[x0, -80., 0.], [x1, -80., 0.], [x1, 80., 0.], [x0, 80., 0.]],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
    }
}

/// A straight wall split in two (two elements, one plane, no gap) has no contour line at the
/// joint from the id cue; the same two elements in different planes (box on its plate) have one.
#[test]
fn id_contour_skips_a_coplanar_joint_and_keeps_wall_to_slab() {
    let mut cam = OrbitCamera { pitch: 0.5, yaw: 0.8, ..Default::default() };
    cam.fit(&Aabb { min: Vec3::new(-2., -1., 0.), max: Vec3::new(2., 1., 0.1) }, 1.5);
    let split = Scene::new(vec![flat(1, -80., 0.), flat(2, 0., 80.)]);
    let (Some(off), Some(on)) = (shot(&split, &cam, fx(false, false)), shot(&split, &cam, fx(false, true))) else {
        return gpu_skipped("no picture");
    };
    assert_eq!(changed(&off, &on), 0, "no line at the joint of two coplanar elements");
    // a one-element wall for reference: the same picture as the split one
    let whole = Scene::new(vec![flat(1, -80., 80.)]);
    let one = shot(&whole, &cam, fx(false, true)).unwrap();
    assert!(changed(&one, &on) == 0, "split and whole look alike");
    let (Some(a), Some(b)) = (frame(false, false), frame(false, true)) else { return gpu_skipped("no picture") };
    assert!(changed(&a, &b) > 10, "wall-to-slab keeps its line: {}", changed(&a, &b));
    // the foot of the box on the plate itself: no depth jump there, and without occlusion no fold cue
    let (s, cam) = box_on_plate();
    let bare = |id| shot(&s, &cam, FrameFx { ao: AoMode::Off, ..fx(false, id) }).unwrap();
    let (off, on) = (bare(false), bare(true));
    let vp = cam.view_proj(1.6);
    let lined = |p: Vec3| {
        let c = vp * p.extend(1.0);
        let (x, y) = (((c.x / c.w * 0.5 + 0.5) * 160.0) as usize, ((0.5 - c.y / c.w * 0.5) * 100.0) as usize);
        (y - 1..=y + 1).flat_map(|y| (x - 1..=x + 1).map(move |x| (y * 160 + x) * 4)).any(|k| diff(&off[k..k + 4], &on[k..k + 4]) > 12)
    };
    let foot: Vec<Vec3> = (-4..=4).map(|k| k as f32 * 0.1).flat_map(|t| [Vec3::new(0.5, t, 0.0), Vec3::new(t, 0.5, 0.0)]).collect();
    let n = foot.iter().filter(|p| lined(**p)).count();
    assert!(n * 10 >= foot.len() * 8, "the foot of the box has its line at {n} of {} points", foot.len());
}

/// Joint lines fade with the element's size on screen: a field of 2-pixel tiles, each its own
/// element 3 cm off the plane of the next, keeps its tone; 24-pixel tiles are outlined.
#[test]
fn id_contour_fades_on_elements_a_few_pixels_wide() {
    let cam = OrbitCamera { yaw: 0.0, pitch: 1.5, distance: 10.0, ..Default::default() };
    let at = |p: Vec3| cam.project(p, 1.6).truncate() * glam::Vec2::new(80.0, 50.0);
    let px_per_m = at(Vec3::X).distance(at(Vec3::ZERO)).max(at(Vec3::Y).distance(at(Vec3::ZERO)));
    let field = |tile_px: f32| {
        let t = tile_px / px_per_m;
        let n = (120.0 / tile_px).ceil() as i32;
        let cells = (-n..n).flat_map(|i| (-n..n).map(move |j| (i, j)));
        let tiles = cells.enumerate().map(|(e, (i, j))| {
            let (x, y, z) = (i as f32 * t, j as f32 * t, if (i + j) & 1 == 0 { 0.0 } else { 0.03 });
            SceneMesh {
                element: e as u32 + 1,
                tag: 0,
                positions: vec![[x, y, z], [x + t, y, z], [x + t, y + t, z], [x, y + t, z]],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
            }
        });
        Scene::new(tiles.collect())
    };
    let lined = |s: &Scene| Some(changed(&shot(s, &cam, fx(false, false))?, &shot(s, &cam, fx(false, true))?));
    let (Some(tiny), Some(big)) = (lined(&field(2.0)), lined(&field(24.0))) else { return gpu_skipped("no picture") };
    assert!(tiny * 20 < 160 * 100, "2-pixel elements do not darken: {tiny} pixels changed");
    assert!(big > 200, "24-pixel elements are outlined: {big} pixels changed");
}

/// Golden image of the box on its plate with all edges on (raw RGBA, 160x100): mean step < 1.5, few
/// strong outliers. The picture of the run is written to `$OCD_GOLDEN_OUT` (default
/// `target/golden_new` of the workspace) whenever the reference is missing; the test then fails. To
/// make the reference: look at that file, then commit it to `tests/golden` (or run with
/// `OCD_UPDATE_GOLDEN=1`, which writes it there). The Windows software adapter rasterises lines its
/// own way and has its own reference, held to the same limits.
#[test]
fn golden_box_on_plate_with_edges() {
    let (s, cam) = box_on_plate();
    let Ok(mut v) = Views::new(&s, 1, (160, 100)) else { return gpu_skipped("no picture") };
    let name = match v.class {
        crate::perf::GpuClass::Cpu if cfg!(windows) => "edges_box_160x100.windows.rgba",
        _ => "edges_box_160x100.rgba",
    };
    v.fx = Some(fx(true, true));
    let pic = v.frame(std::slice::from_ref(&cam)).remove(0);
    let krate = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = krate.join("tests/golden").join(name);
    // DDC_GOLDEN_UPDATE: branch-check with `bless`, whose artifact holds `tests/golden`
    if std::env::var_os("OCD_UPDATE_GOLDEN").is_some() || std::env::var_os("DDC_GOLDEN_UPDATE").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &pic).unwrap();
    }
    let Ok(gold) = std::fs::read(&path) else {
        let out = std::env::var_os("OCD_GOLDEN_OUT").map_or_else(|| krate.join("../../target/golden_new"), std::path::PathBuf::from);
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join(name), &pic).unwrap();
        panic!("no reference {}: the picture of this run is {}; look at it and commit it", path.display(), out.join(name).display());
    };
    assert_eq!(gold.len(), pic.len());
    // adapters differ in the last bits: mean step under 1.5 and no pixel far off
    let mean = gold.iter().zip(&pic).map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>() as f32 / gold.len() as f32;
    assert!(mean < 1.5, "mean step {mean}");
    let bad = gold.chunks(4).zip(pic.chunks(4)).filter(|(a, b)| diff(a, b) > 48).count();
    assert!(bad < gold.len() / 4 / 200, "{bad} pixels differ strongly");
}

/// Edges (crease lines + silhouette + element/plane pass) on a 10k-element scene cost at most
/// `edges_cost_budget` times the frame without them.
fn edges_cost_budget(class: crate::perf::GpuClass) -> f64 {
    match class {
        crate::perf::GpuClass::Cpu => 2.0,
        crate::perf::GpuClass::Integrated | crate::perf::GpuClass::Discrete => 1.15,
    }
}

#[test]
fn frame_with_edges_costs_a_bounded_ratio() {
    let s = crate::synth::generate(&crate::synth::SynthSpec { elements: 10_000, ..Default::default() });
    let Ok(mut v) = Views::new(&s, 1, (256, 128)) else { return gpu_skipped("no picture") };
    v.r.redraw_at_rest = true;
    let mut cam = OrbitCamera::default();
    cam.fit(&s.bounds.unwrap(), 2.0);
    let run = |v: &mut Views, on: bool| {
        v.fx = Some(fx(on, on));
        for _ in 0..3 {
            v.frame(std::slice::from_ref(&cam));
        }
        let t = Instant::now();
        for _ in 0..10 {
            v.frame(std::slice::from_ref(&cam));
        }
        t.elapsed().as_secs_f64() * 100.0 // ms per frame
    };
    // min of 5 alternating runs: noise only adds time
    let (mut off, mut on) = (f64::MAX, f64::MAX);
    for _ in 0..5 {
        off = off.min(run(&mut v, false));
        on = on.min(run(&mut v, true));
    }
    let k = edges_cost_budget(v.class);
    eprintln!("{:?} budget {k}: without {off:.2} ms, with edges {on:.2} ms", v.class);
    assert!(on <= off * k + 0.5, "{:?}: without {off:.2} ms, with edges {on:.2} ms", v.class);
}

/// What a software adapter leaves out (edges of instanced elements a pixel or two wide) does not
/// show: the same picture as with every line, from the whole model and from closer.
#[test]
fn edges_left_out_on_a_software_adapter_change_no_pixel() {
    let s = crate::synth::generate(&crate::synth::SynthSpec { elements: 10_000, ..Default::default() });
    let Ok(mut v) = Views::new(&s, 1, (256, 128)) else { return gpu_skipped("no picture") };
    v.r.redraw_at_rest = true;
    v.fx = Some(fx(true, true));
    let mut cam = OrbitCamera::default();
    cam.fit(&s.bounds.unwrap(), 2.0);
    let far = cam.distance;
    for k in [1.0, 0.5, 0.2] {
        cam.distance = far * k;
        let mut frame = |px: f32| {
            v.r.chunks.inst_edge_px = px;
            for _ in 0..2 {
                v.frame(std::slice::from_ref(&cam));
            }
            v.frame(std::slice::from_ref(&cam)).remove(0)
        };
        let (all, few) = (frame(0.0), frame(crate::chunks::SOFT_INST_EDGE_PX));
        let n = changed(&all, &few);
        eprintln!("software edges at {k} of the fit distance: {n} px differ");
        assert_eq!(n, 0, "at {k} of the fit distance");
    }
}

thread_local! {
    /// Probe: (dark theme, section cut) of the frames of `Views`.
    pub(super) static LOOK: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}

/// A box, or with `sides` > 4 a prism, of size `size` about the origin.
fn prism(size: Vec3, sides: usize) -> SceneMesh {
    let h = size * 0.5;
    let stretch = if sides == 4 { std::f32::consts::SQRT_2 } else { 1.0 };
    let mut positions = vec![];
    for z in [-h.z, h.z] {
        for k in 0..sides {
            let a = (k as f32 + 0.5) / sides as f32 * std::f32::consts::TAU;
            positions.push([a.cos() * h.x * stretch, a.sin() * h.y * stretch, z]);
        }
    }
    let n = sides as u32;
    let mut triangles = vec![];
    for k in 0..n {
        let j = (k + 1) % n;
        triangles.push([k, j, n + j]);
        triangles.push([k, n + j, n + k]);
    }
    for k in 1..n - 1 {
        triangles.push([0, k + 1, k]);
        triangles.push([n, n + k, n + k + 1]);
    }
    SceneMesh { element: 0, tag: 0, positions, triangles }
}

/// Probe, never merged: small repeated parts standing free against the background, with every
/// edge line and with the software adapter's limit.
#[test]
fn probe_edge_parts() {
    use crate::chunks::{Inst, Instanced, PROBE_PRIMS, SOFT_INST_EDGE_PX};
    use std::sync::atomic::Ordering::Relaxed;
    let out = std::path::PathBuf::from(std::env::var_os("DDC_PROBE_OUT").expect("DDC_PROBE_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let mut element = 0;
    let mut group = |key: u64, mesh: SceneMesh, at: &[Vec3]| {
        let inst = at.iter().map(|p| {
            element += 1;
            Inst { m: glam::Mat4::from_translation(*p), element }
        });
        Instanced::new(key, std::sync::Arc::new(mesh), inst.collect())
    };
    // rows run 200 m away from the camera: parts cross the limit along the depth
    let (mut posts, mut rails, mut bolts, mut lamps) = (vec![], vec![], vec![], vec![]);
    for row in 0..5 {
        let x = row as f32 * 6.0 - 12.0;
        for k in 0..160 {
            let y = k as f32 * 1.25 - 100.0;
            posts.push(Vec3::new(x, y, 6.55));
            rails.push(Vec3::new(x, y + 0.625, 7.12));
            for b in 0..4 {
                bolts.push(Vec3::new(x + 0.08, y + b as f32 * 0.3, 6.03));
            }
            if k % 3 == 0 {
                lamps.push(Vec3::new(x + 2.0, y, 11.0));
            }
        }
    }
    let groups = vec![
        group(1, prism(Vec3::new(0.06, 0.06, 1.1), 4), &posts),
        group(2, prism(Vec3::new(0.05, 1.25, 0.04), 4), &rails),
        group(3, prism(Vec3::new(0.05, 0.05, 0.04), 6), &bolts),
        group(4, prism(Vec3::new(0.6, 0.18, 0.09), 4), &lamps),
    ];
    let s = Scene::new(vec![]).with_instanced(groups);
    let Ok(mut v) = Views::new(&s, 1, (1600, 900)) else { panic!("no picture") };
    v.r.redraw_at_rest = true;
    v.fx = Some(fx(true, true));
    for dark in [false, true] {
        for cut in [false, true] {
            for distance in [14.0f32, 90.0, 420.0] {
                LOOK.set((dark, cut));
                let cam = OrbitCamera { target: Vec3::new(0.0, 0.0, 8.0), yaw: -std::f32::consts::FRAC_PI_2 + 0.25, pitch: 0.06, distance, ..Default::default() };
                let mut frame = |px: f32| {
                    v.r.chunks.inst_edge_px = px;
                    for _ in 0..2 {
                        v.frame(std::slice::from_ref(&cam));
                    }
                    PROBE_PRIMS.store(0, Relaxed);
                    let p = v.frame(std::slice::from_ref(&cam)).remove(0);
                    (p, PROBE_PRIMS.load(Relaxed))
                };
                let (all, n_all) = frame(0.0);
                let name = format!("{}_{}_{}", if dark { "dark" } else { "white" }, if cut { "cut" } else { "whole" }, distance);
                for px in [SOFT_INST_EDGE_PX, 1.0, 0.5] {
                    let (few, n_few) = frame(px);
                    let d = all.chunks(4).zip(few.chunks(4)).map(|(x, y)| (0..3).map(|c| x[c].abs_diff(y[c])).max().unwrap()).collect::<Vec<u8>>();
                    let n = d.iter().filter(|v| **v > 0).count();
                    let over8 = d.iter().filter(|v| **v > 8).count();
                    eprintln!("PROBE parts {name} limit {px}: lines {n_all} -> {n_few}; {n} px differ, greatest {} levels, {over8} by more than 8", d.iter().max().unwrap());
                }
            }
        }
    }
    // the cost on the test's own model, as `frame_with_edges_costs_a_bounded_ratio` times it
    LOOK.set((false, false));
    let s = crate::synth::generate(&crate::synth::SynthSpec { elements: 10_000, ..Default::default() });
    let mut cam = OrbitCamera::default();
    cam.fit(&s.bounds.unwrap(), 2.0);
    let Ok(mut v) = Views::new(&s, 1, (256, 128)) else { panic!("no picture") };
    v.r.redraw_at_rest = true;
    let variants = [("no edges", false, 0.0), ("all", true, 0.0), ("2 px", true, 2.0), ("1 px", true, 1.0), ("0.5 px", true, 0.5)];
    let mut ms = [f64::MAX; 5];
    for _ in 0..3 {
        for (n, (_, on, px)) in variants.iter().enumerate() {
            v.r.chunks.inst_edge_px = *px;
            v.fx = Some(fx(*on, *on));
            for _ in 0..3 {
                v.frame(std::slice::from_ref(&cam));
            }
            let t = Instant::now();
            for _ in 0..6 {
                v.frame(std::slice::from_ref(&cam));
            }
            ms[n] = ms[n].min(t.elapsed().as_secs_f64() * 1000.0 / 6.0);
        }
    }
    for (n, (name, ..)) in variants.iter().enumerate() {
        eprintln!("PROBE parts cost {name}: {:.0} ms, {:.2} times no edges", ms[n], ms[n] / ms[0]);
    }
}
