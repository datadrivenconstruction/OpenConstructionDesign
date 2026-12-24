// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The upload order of `Chunks::pump` itself, on a real device: which chunk holds buffers after
//! each frame, not a model of the queue.
use super::*;

const N: u32 = 5;

/// Unit cubes in a row away from the eye, one per cell: the farther, the smaller on screen.
fn row() -> Scene {
    Scene::new(
        (0..N)
            .map(|e| {
                let x = e as f32 * 40.0;
                box_mesh(&Aabb { min: Vec3::new(x, 0., 0.), max: Vec3::new(x + 1., 1., 1.) }, e, 0)
            })
            .collect(),
    )
}

/// Every chunk built and waiting, the smallest on screen first; nothing uploaded, no build
/// running. Returns the keys, the largest on screen first.
fn all_ready(c: &mut Chunks, device: &wgpu::Device) -> Vec<u64> {
    c.cfg.sync_tris = 0;
    c.sync(device, &row());
    let eye = Vec3::new(-10., 0.5, 0.5);
    let vp = Mat4::perspective_infinite_reverse_rh(1.0, 1.0, 0.1) * Mat4::look_at_rh(eye, Vec3::splat(0.5), Vec3::Z);
    c.cull(vp, (1000, 1000), eye, None);
    // the requests of this frame would start background builds, whose finish order is not fixed
    c.wanted.clear();
    assert!(c.list.iter().all(|x| x.gpu.is_none()), "nothing is uploaded yet");
    let mut order: Vec<(f32, u64)> = c.list.iter().map(|x| (c.want_rank[&x.key], x.key)).collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    assert_eq!(order.len(), N as usize);
    assert!(order.windows(2).all(|w| w[0].0 > w[1].0), "every size on screen differs: {order:?}");
    for (_, key) in order.iter().rev() {
        let chunk = &c.list[c.by_key[key] as usize];
        let Src::Meshes(list) = &chunk.src else { panic!("a chunk of meshes") };
        let built = build_meshes(list, chunk.glass, usize::MAX, c.provoke_last);
        c.ready.push_back(Ready::Meshes { key: *key, stamp: chunk.stamp, built });
    }
    order.into_iter().map(|x| x.1).collect()
}

fn on_gpu(c: &Chunks, keys: &[u64]) -> Vec<bool> {
    keys.iter().map(|k| c.list[c.by_key[k] as usize].gpu.is_some()).collect()
}

fn device() -> Option<crate::synth::Rig> {
    let rig = crate::synth::rig(crate::synth::env_backends(), (16, 16), crate::renderer::Quality::Off, Default::default());
    match pollster::block_on(rig) {
        Ok(r) => Some(r),
        Err(e) => {
            crate::reveal_export::gpu_skipped(&e);
            None
        }
    }
}

/// With room for one item a frame, the chunks arrive by screen size though they were built in the
/// opposite order.
#[test]
fn pump_uploads_the_biggest_on_screen_first() {
    let Some(rig) = device() else { return };
    let mut c = Chunks::default();
    let keys = all_ready(&mut c, &rig.device);
    c.cfg.upload_per_frame = 1;
    for frame in 1..=keys.len() {
        c.pump(&rig.device, &rig.queue);
        let want: Vec<bool> = (0..keys.len()).map(|i| i < frame).collect();
        assert_eq!(on_gpu(&c, &keys), want, "frame {frame}, chunks from the biggest to the smallest");
        assert_eq!(c.ready.len(), keys.len() - frame, "one item a frame");
    }
}

/// The byte budget of a frame takes the two biggest and leaves the rest waiting.
#[test]
fn pump_fills_the_budget_with_the_biggest() {
    let Some(rig) = device() else { return };
    let mut c = Chunks::default();
    let keys = all_ready(&mut c, &rig.device);
    let size = |c: &Chunks, k: u64| c.ready.iter().find(|r| r.key() == k).map(Ready::bytes).unwrap();
    let two = size(&c, keys[0]) + size(&c, keys[1]);
    c.cfg.upload_per_frame = two;
    c.pump(&rig.device, &rig.queue);
    assert_eq!(on_gpu(&c, &keys), [true, true, false, false, false]);
    assert_eq!(c.frame_stats().uploaded_bytes, two);
    assert!(c.frame_stats().polling, "the waiting chunks ask for another frame");
}

/// Without threads (the browser) a build goes on by its own wakes to the last piece: no frame
/// after one that asked for nothing, and nothing may be left then.
#[test]
fn a_build_reaches_the_last_piece_without_input() {
    let Some(rig) = device() else { return };
    let mut c = Chunks::default();
    c.cfg.sync_tris = 0;
    c.sync(&rig.device, &row());
    c.workers = Some(crate::chunk_build::Workers::inline());
    let eye = Vec3::new(-10., 0.5, 0.5);
    let vp = Mat4::perspective_infinite_reverse_rh(1.0, 1.0, 0.1) * Mat4::look_at_rh(eye, Vec3::splat(0.5), Vec3::Z);
    for frame in 0.. {
        assert!(frame < 200, "the build never ends");
        let woken = crate::perf::WAKES.with(std::cell::Cell::get);
        c.cull(vp, (1000, 1000), eye, None);
        c.pump(&rig.device, &rig.queue);
        let asked = crate::perf::WAKES.with(std::cell::Cell::get) > woken;
        assert!(asked || c.frame_stats().pending == 0, "frame {frame}: pieces missing, no frame asked for");
        if !asked && !c.frame_stats().polling {
            break;
        }
    }
    assert_eq!(c.frame_stats().pending, 0);
    assert!(c.list.iter().all(|x| x.gpu.is_some()), "every piece is on the GPU");
}

/// Drafts belong to the first build of a model: what a zoom brings into view or a bulk edit
/// rebuilds afterwards is drawn in full. The last part is the control: the same edit drafts when
/// it counts as a first build.
#[test]
fn only_the_first_build_of_a_model_draws_drafts() {
    let Some(rig) = device() else { return };
    let boxes = |high: f32| {
        Scene::new(
            (0..24)
                .map(|e| {
                    let x = e as f32 * 40.0;
                    box_mesh(&Aabb { min: Vec3::new(x, 0., 0.), max: Vec3::new(x + 20., 20., high) }, e, 0)
                })
                .collect(),
        )
    };
    let mut c = Chunks::default();
    c.cfg.sync_tris = 0;
    c.sync(&rig.device, &boxes(20.));
    c.workers = Some(crate::chunk_build::Workers::inline());
    let view = |at: Vec3, away: f32| {
        let eye = at + Vec3::new(0., -away, away * 0.3);
        (Mat4::perspective_infinite_reverse_rh(1.0, 1.0, 0.1) * Mat4::look_at_rh(eye, at, Vec3::Z), eye)
    };
    let drafts = |c: &mut Chunks, (vp, eye): (Mat4, Vec3)| {
        let mut n = 0;
        for frame in 0.. {
            assert!(frame < 200, "the build never ends");
            c.cull(vp, (1000, 1000), eye, None);
            c.pump(&rig.device, &rig.queue);
            n += usize::from(c.draft);
            if c.frame_stats().pending == 0 {
                break;
            }
        }
        n
    };
    let (near, far) = (view(Vec3::new(30., 10., 10.), 60.), view(Vec3::new(470., 10., 10.), 1000.));
    drafts(&mut c, near);
    assert_eq!(drafts(&mut c, far), 0, "a zoom after the first picture");
    c.sync(&rig.device, &boxes(30.));
    assert_eq!(drafts(&mut c, far), 0, "a bulk edit after the first picture");
    c.first_build = true;
    c.sync(&rig.device, &boxes(25.));
    assert!(drafts(&mut c, far) > 0, "the control: the same rebuild as a first build");
}

/// Without threads (the browser) the frames that build ask for the next one; a loaded model asks
/// for none, so an idle view stays idle.
#[test]
fn a_loaded_model_asks_for_no_more_frames() {
    let Some(rig) = device() else { return };
    let mut c = Chunks::default();
    c.cfg.sync_tris = 0;
    c.sync(&rig.device, &row());
    c.workers = Some(crate::chunk_build::Workers::inline());
    let eye = Vec3::new(-10., 0.5, 0.5);
    let vp = Mat4::perspective_infinite_reverse_rh(1.0, 1.0, 0.1) * Mat4::look_at_rh(eye, Vec3::splat(0.5), Vec3::Z);
    let frame = |c: &mut Chunks| {
        c.cull(vp, (1000, 1000), eye, None);
        c.pump(&rig.device, &rig.queue);
    };
    let wakes = || crate::perf::WAKES.with(std::cell::Cell::get);
    let before = wakes();
    frame(&mut c);
    assert!(c.busy.is_some(), "the next frame's budget is measured from this one");
    for _ in 0..20 {
        frame(&mut c);
    }
    assert!(c.busy.is_none(), "nothing is measured across an idle view");
    assert!(wakes() > before, "a build asks for the frame that takes it");
    assert!(c.list.iter().all(|x| x.gpu.is_some()), "every piece is on the GPU");
    let idle = wakes();
    for _ in 0..5 {
        frame(&mut c);
    }
    assert_eq!(wakes(), idle, "a loaded model asks for no frame");
    let st = c.frame_stats();
    assert!(!st.polling && st.pending == 0, "polling {}, pending {}", st.polling, st.pending);
}
