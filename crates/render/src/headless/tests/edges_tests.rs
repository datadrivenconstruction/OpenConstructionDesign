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

/// The software adapter's lines show what the exact ones show: the far edges of slabs seen from just
/// above their plane, an edge a little behind a pane (tinted by it, not on top of it), and the outline
/// of a body standing on the ground, plain and painted meadow.
#[test]
fn software_lines_match_the_exact_ones() {
    let quad = |element, tag, p: [[f32; 3]; 4]| SceneMesh {
        element,
        tag,
        positions: p.to_vec(),
        triangles: vec![[0, 1, 2], [0, 2, 3]],
    };
    let slabs = (0..24).map(|k| {
        let (x, y) = ((k % 4) as f32 * 4.0 - 8.0, (k / 4) as f32 * 8.0 - 8.0);
        quad(k + 1, 0, [[x, y, 0.], [x + 4., y, 0.], [x + 4., y + 8., 0.], [x, y + 8., 0.]])
    });
    let grazing = Scene::new(slabs.collect());
    let low = OrbitCamera { target: Vec3::new(0., 8., 0.), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.02, distance: 17.0, ..Default::default() };
    // a wall face and a pane 0.2 m in front of it, both seen head on from 20 m
    let wall = quad(1, 0, [[-2., 0., 0.], [2., 0., 0.], [2., 0., 3.], [-2., 0., 3.]]);
    let pane = quad(2, 8, [[-3., -0.2, -0.5], [3., -0.2, -0.5], [3., -0.2, 3.5], [-3., -0.2, 3.5]]);
    let glazed = Scene::new(vec![wall, pane]);
    let front = OrbitCamera { target: Vec3::new(0., 0., 1.5), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.1, distance: 20.0, ..Default::default() };
    let cube = |a: f32, h: f32| {
        let c = [[-a, -a], [a, -a], [a, a], [-a, a]];
        let mut m = vec![quad(1, 0, [[-a, -a, h], [a, -a, h], [a, a, h], [-a, a, h]])];
        for k in 0..4 {
            let (p, q) = (c[k], c[(k + 1) % 4]);
            m.push(quad(1, 0, [[p[0], p[1], 0.], [q[0], q[1], 0.], [q[0], q[1], h], [p[0], p[1], h]]));
        }
        Scene::new(m)
    };
    let above = OrbitCamera { target: Vec3::new(0., 0., 1.), pitch: 0.5, yaw: 0.8, distance: 8.0, ..Default::default() };
    let meadow = Some(crate::style::SkyPreset::Noon);
    for (name, s, cam, sky) in [
        ("grazing", grazing, low, None),
        ("pane", glazed, front, None),
        ("ground", cube(1.0, 2.0), above.clone(), None),
        ("meadow", cube(1.0, 2.0), above, meadow),
    ] {
        let Ok(mut v) = Views::new(&s, 1, (640, 400)) else { return gpu_skipped("no picture") };
        v.r.redraw_at_rest = true;
        let mut pic = |lines: bool, soft: bool| {
            v.r.soft_lines = soft;
            v.fx = Some(FrameFx { realistic: sky.is_some(), ..fx(lines, lines) });
            v.sky = sky;
            v.frame(std::slice::from_ref(&cam));
            v.frame(std::slice::from_ref(&cam)).remove(0)
        };
        let (bare, exact, soft) = (pic(false, false), pic(true, false), pic(true, true));
        let (lines, off) = (changed(&bare, &exact), changed(&exact, &soft));
        eprintln!("{name}: {lines} line pixels, {off} differ");
        assert!(lines > 100, "{name}: the edges show: {lines}");
        assert!(off * 20 <= lines, "{name}: {off} of {lines} line pixels differ");
    }
}

/// Probe, never merged: where the software lines go and where the line pass spends its time.
#[test]
fn probe_edge_diag() {
    let out = std::path::PathBuf::from(std::env::var_os("DDC_PROBE_OUT").expect("DDC_PROBE_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let quad = |element, p: [[f32; 3]; 4]| SceneMesh { element, tag: 0, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] };
    let slabs = (0..24).map(|k| {
        let (x, y) = ((k % 4) as f32 * 4.0 - 8.0, (k / 4) as f32 * 8.0 - 8.0);
        quad(k + 1, [[x, y, 0.], [x + 4., y, 0.], [x + 4., y + 8., 0.], [x, y + 8., 0.]])
    });
    let grazing = Scene::new(slabs.collect());
    let low = OrbitCamera { target: Vec3::new(0., 8., 0.), yaw: -std::f32::consts::FRAC_PI_2, pitch: 0.02, distance: 17.0, ..Default::default() };
    let (bs, bcam) = box_on_plate();

    const WANT: &str = "if (want <= 0.0) { discard; }";
    const HIDE: &str = "if (want < d && i.clip.z >= d) { discard; }";
    const RET: &str = "return color;";
    let off = |a: &str| format!("{a}=>");
    let pictures: Vec<(&str, bool, String)> = vec![
        ("exact", false, String::new()),
        ("soft", true, String::new()),
        ("soft_nolift", true, "LINE_LIFT: f32 = 1.25=>LINE_LIFT: f32 = 1.0".into()),
        ("soft_nohide", true, off(HIDE)),
        ("soft_nodiscard", true, format!("{}@@{}", off(HIDE), off(WANT))),
        ("soft_flags", true, format!("{}@@{}@@{RET}=>return vec4<f32>(f32(want < d), f32(i.clip.z >= d), f32(want <= 0.0), 1.0);", off(HIDE), off(WANT))),
        ("soft_depth", true, format!("{}@@{}@@{RET}=>let zt = max(i.clip.z / LINE_LIFT, 1e-9); return vec4<f32>(d / zt * 0.5, want / zt * 0.5, 0.0, 1.0);", off(HIDE), off(WANT))),
    ];
    for (scene, s, cam, size) in [("grazing", &grazing, &low, (640u32, 400u32)), ("box", &bs, &bcam, (160, 100))] {
        let mut exact = vec![];
        let mut bare = vec![];
        for (name, soft, patch) in &pictures {
            std::env::set_var("DDC_PROBE", patch);
            let mut v = Views::new(s, 1, size).expect("adapter");
            v.r.redraw_at_rest = true;
            let mut pic = |lines: bool| {
                v.r.soft_lines = *soft;
                v.fx = Some(fx(lines, lines));
                v.frame(std::slice::from_ref(cam));
                v.frame(std::slice::from_ref(cam)).remove(0)
            };
            if bare.is_empty() {
                bare = pic(false);
                std::fs::write(out.join(format!("{scene}_bare.rgba")), &bare).unwrap();
            }
            let p = pic(true);
            if exact.is_empty() {
                exact = p.clone();
            }
            std::fs::write(out.join(format!("{scene}_{name}.rgba")), &p).unwrap();
            eprintln!("PROBE {scene} {name}: {} px of lines, {} differ from exact", changed(&bare, &p), changed(&exact, &p));
        }
    }

    let s = crate::synth::generate(&crate::synth::SynthSpec { elements: 10_000, ..Default::default() });
    let mut cam = OrbitCamera::default();
    cam.fit(&s.bounds.unwrap(), 2.0);
    let vp = cam.view_proj(2.0);
    let (mut edges, mut short, mut total) = (0u64, 0u64, 0.0f64);
    for m in &s.meshes {
        for [a, b] in crate::feature_edges::compute(m, crate::feature_edges::CREASE_COS) {
            let at = |p: [f32; 3]| vp * Vec3::from(p).extend(1.0);
            let (a, b) = (at(a), at(b));
            if a.w <= 0.0 || b.w <= 0.0 {
                continue;
            }
            let len = ((a.truncate().truncate() / a.w - b.truncate().truncate() / b.w) * glam::Vec2::new(128.0, 64.0)).length();
            edges += 1;
            short += u64::from(len < 1.0);
            total += f64::from(len);
        }
    }
    eprintln!("PROBE lines: {edges} edges ({} instanced groups apart), {short} shorter than a pixel, {total:.0} px of line in all", s.instanced.len());

    let discard = "var o: LineOut;=>var o: LineOut; if (i.clip.x >= 0.0) { discard; return o; }";
    let early = |k: &str| {
        format!("o.color = line_ink(i);=>{{ let at = vec2<i32>(i.clip.xy); if (textureLoad(depth_tex, at, 0).x > i.clip.z * {k} && textureLoad(id_tex, at, 0).x != i.elem) {{ discard; return o; }} }} o.color = line_ink(i);")
    };
    let timed: Vec<(&str, bool, bool, bool, String)> = vec![
        ("base", false, false, false, String::new()),
        ("screen_only", false, true, false, String::new()),
        ("exact", true, true, false, String::new()),
        ("vertex_only", true, true, false, discard.into()),
        ("no_line_depth", true, true, false, "o.depth = line_depth(i, i.clip.z, px);=>o.depth = i.clip.z;".into()),
        ("no_ink", true, true, false, "o.color = line_ink(i);=>o.color = vec4<f32>(0.0, 0.0, 0.0, 0.6);".into()),
        ("early_return_1.02", true, true, false, early("1.02")),
        ("early_return_1.0002", true, true, false, early("1.0002")),
        ("soft", true, true, true, String::new()),
    ];
    let mut ms = vec![f64::MAX; timed.len()];
    let mut full = vec![];
    for round in 0..3 {
        for (n, (name, lines, id, soft, patch)) in timed.iter().enumerate() {
            std::env::set_var("DDC_PROBE", patch);
            let mut v = Views::new(&s, 1, (256, 128)).expect("adapter");
            v.r.redraw_at_rest = true;
            v.r.soft_lines = *soft;
            v.fx = Some(fx(*lines, *id));
            v.frame(std::slice::from_ref(&cam));
            let mut p = v.frame(std::slice::from_ref(&cam)).remove(0);
            let t = Instant::now();
            for _ in 0..4 {
                p = v.frame(std::slice::from_ref(&cam)).remove(0);
            }
            ms[n] = ms[n].min(t.elapsed().as_secs_f64() * 250.0);
            if round == 0 {
                if *name == "exact" {
                    full = p.clone();
                }
                std::fs::write(out.join(format!("synth_{name}.rgba")), &p).unwrap();
                if !full.is_empty() {
                    eprintln!("PROBE synth {name}: {} px differ from exact, {} line draws", changed(&full, &p), v.r.work().lines);
                }
            }
            eprintln!("PROBE time round {round} {name}: {:.0} ms", ms[n]);
        }
    }
    std::env::remove_var("DDC_PROBE");
}
