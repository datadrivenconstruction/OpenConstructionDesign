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

#[test]
fn probe_edges_variants() {
    const INK: &str = "o.color = line_ink(i);";
    const DEPTH: &str = "o.depth = line_depth(i, px);";
    let early = |k: &str| format!("{INK}=>{{ let at = vec2<i32>(i.clip.xy); if (textureLoad(depth_tex, at, 0).x > i.clip.z * {k} && textureLoad(id_tex, at, 0).x != i.elem) {{ discard; }} }} {INK}");
    let nofd = "@builtin(frag_depth) depth: f32,=>@location(1) depth: f32,";
    let variants: Vec<(&str, bool, bool, String)> = vec![
        ("full", true, true, String::new()),
        ("base", false, false, String::new()),
        ("lines_only", true, false, String::new()),
        ("screen_only", false, true, String::new()),
        ("discard_at_once", true, true, format!("{INK}=>if (i.clip.x >= 0.0) {{ discard; }} {INK}")),
        ("no_line_depth", true, true, format!("{DEPTH}=>o.depth = i.clip.z;")),
        ("no_ink", true, true, format!("{INK}=>o.color = vec4<f32>(0.0, 0.0, 0.0, 0.6);")),
        ("depth_first", true, true, format!("{INK}=>@@{DEPTH}=>{DEPTH} if (o.depth <= 0.0) {{ discard; }} {INK}")),
        ("early_1.02", true, true, early("1.02")),
        ("early_1.002", true, true, early("1.002")),
        ("early_1.0002", true, true, early("1.0002")),
        ("no_frag_depth", true, true, nofd.to_string()),
        ("no_frag_depth_early", true, true, format!("{}@@{nofd}", early("1.002"))),
    ];
    let s = crate::synth::generate(&crate::synth::SynthSpec { elements: 10_000, ..Default::default() });
    let mut cam = OrbitCamera::default();
    cam.fit(&s.bounds.unwrap(), 2.0);
    let (bs, bcam) = box_on_plate();
    let mut ms = vec![f64::MAX; variants.len()];
    let mut pics: Vec<(Vec<u8>, Vec<u8>)> = vec![];
    for round in 0..3 {
        for (n, (name, lines, id, patch)) in variants.iter().enumerate() {
            std::env::set_var("DDC_PROBE", patch);
            let mut v = Views::new(&s, 1, (256, 128)).expect("adapter");
            v.r.redraw_at_rest = true;
            v.fx = Some(fx(*lines, *id));
            let mut pic = v.frame(std::slice::from_ref(&cam)).remove(0);
            v.frame(std::slice::from_ref(&cam));
            let t = Instant::now();
            for _ in 0..4 {
                pic = v.frame(std::slice::from_ref(&cam)).remove(0);
            }
            ms[n] = ms[n].min(t.elapsed().as_secs_f64() * 250.0);
            if round == 0 {
                pics.push((pic, shot(&bs, &bcam, fx(*lines, *id)).expect("box")));
            }
            eprintln!("PROBE round {round} {name}: {:.0} ms so far", ms[n]);
        }
    }
    std::env::remove_var("DDC_PROBE");
    for (n, v) in variants.iter().enumerate() {
        eprintln!("PROBE RESULT {}: {:.0} ms; differs from full: 10k {} px, box {} px", v.0, ms[n], changed(&pics[0].0, &pics[n].0), changed(&pics[0].1, &pics[n].1));
    }
}
