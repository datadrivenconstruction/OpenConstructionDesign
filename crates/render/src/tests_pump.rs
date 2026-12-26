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

const FIELD: u32 = 40;

/// Cubes in a grid ahead of `ahead()`, one per cell: more than the threads took in one frame when
/// the queue was as short as two tasks a thread.
fn field() -> Scene {
    Scene::new(
        (0..FIELD)
            .map(|e| {
                let (x, y) = (300. + (e / 8) as f32 * 40.0, (e % 8) as f32 * 40.0 - 140.0);
                box_mesh(&Aabb { min: Vec3::new(x, y, 0.), max: Vec3::new(x + 4., y + 4., 4.) }, e, 0)
            })
            .collect(),
    )
}

fn frame_to(c: &mut Chunks, rig: &crate::synth::Rig, target: Vec3) {
    let eye = Vec3::new(-10., 0.5, 0.5);
    let vp = Mat4::perspective_infinite_reverse_rh(1.0, 1.0, 0.1) * Mat4::look_at_rh(eye, target, Vec3::Z);
    c.cull(vp, (1000, 1000), eye, None);
    c.pump(&rig.device, &rig.queue);
}

/// One frame is enough for the threads to build the whole view: a slow frame does not hold them up.
/// Nothing is built twice, and the last piece asks for the frame that shows it.
#[test]
fn the_threads_build_the_view_without_a_new_frame() {
    let Some(rig) = device() else { return };
    let mut c = Chunks::default();
    c.cfg.sync_tris = 0;
    c.sync(&rig.device, &field());
    assert_eq!(c.list.len(), FIELD as usize, "one chunk a cube");
    let ahead = Vec3::new(100., 0.5, 0.5);
    frame_to(&mut c, &rig, ahead);
    let built = |c: &Chunks| c.workers.as_ref().unwrap().built().0;
    let t = web_time::Instant::now();
    while built(&c) < FIELD as usize && t.elapsed().as_secs() < 20 {
        std::thread::sleep(web_time::Duration::from_millis(2));
    }
    assert_eq!(built(&c), FIELD as usize, "built between two frames");
    let mut frames = 0;
    while c.frame_stats().pending > 0 && frames < 200 {
        frame_to(&mut c, &rig, ahead);
        frames += 1;
    }
    assert!(c.list.iter().all(|x| x.gpu.is_some()));
    assert_eq!(c.frame_stats().drawn, FIELD as usize, "the last frame shows every piece");
    assert_eq!(c.workers.as_ref().unwrap().runs(), u64::from(FIELD), "each piece is built once");
    assert_eq!((c.jobs, c.ready.len()), (0, 0));
}

/// Tasks that have not started follow the newest frame; what it does not ask for waits behind for
/// the other panes' frames and is then dropped, free to be asked for again.
#[test]
fn waiting_builds_follow_the_newest_view() {
    let Some(rig) = device() else { return };
    let mut c = Chunks::default();
    c.cfg.sync_tris = 0;
    c.sync(&rig.device, &field());
    c.workers = Some(crate::chunk_build::Workers::stalled());
    let queued = |c: &Chunks| c.workers.as_ref().unwrap().queued();
    let (ahead, behind) = (Vec3::new(100., 0.5, 0.5), Vec3::new(-100., 0.5, 0.5));
    frame_to(&mut c, &rig, ahead);
    let first = queued(&c);
    let ranks: Vec<f32> = first.iter().map(|k| c.want_rank[k]).collect();
    assert_eq!(first.len(), FIELD as usize);
    assert!(ranks.windows(2).all(|w| w[0] >= w[1]), "the biggest on screen first: {ranks:?}");
    frame_to(&mut c, &rig, ahead);
    assert_eq!(queued(&c), first, "a second frame of the view adds nothing");
    for _ in 0..crate::chunk_build::PASSED_MAX {
        frame_to(&mut c, &rig, behind);
        assert_eq!(queued(&c), first, "kept for a pane that shows them");
    }
    frame_to(&mut c, &rig, behind);
    assert_eq!((queued(&c).len(), c.jobs), (0, 0));
    assert!(c.list.iter().all(|x| x.job.is_none()));
    frame_to(&mut c, &rig, ahead);
    assert_eq!(queued(&c), first);
}

/// Uploads left over fill the memory limit, so the frame leaves finished builds with the threads.
/// If none of the leftovers is of use any more, that frame still asks for the next one.
#[test]
fn a_frame_that_leaves_builds_behind_asks_for_the_next() {
    let Some(rig) = device() else { return };
    let mut c = Chunks::default();
    let keys = all_ready(&mut c, &rig.device);
    c.workers = Some(crate::chunk_build::Workers::stalled());
    c.cfg.upload_per_frame = u64::MAX;
    let key = keys[0];
    let chunk = &c.list[c.by_key[&key] as usize];
    let Src::Meshes(list) = &chunk.src else { panic!("a chunk of meshes") };
    let (list, glass, last, outdated) = (list.clone(), chunk.glass, c.provoke_last, chunk.stamp.wrapping_add(1));
    c.ready.clear();
    let mut bytes = 0;
    while bytes < crate::chunk_build::BUILT_MAX {
        let r = Ready::Meshes { key, stamp: outdated, built: build_meshes(&list, glass, usize::MAX, last) };
        bytes += r.bytes();
        c.ready.push_back(r);
    }
    let wakes = || crate::perf::WAKES.with(std::cell::Cell::get);
    let before = wakes();
    c.pump(&rig.device, &rig.queue);
    assert!(c.ready.is_empty() && !on_gpu(&c, &keys).contains(&true), "outdated pieces are dropped");
    assert!(c.frame_stats().polling && wakes() > before, "the next frame takes the builds");
    let before = wakes();
    c.pump(&rig.device, &rig.queue);
    assert!(!c.frame_stats().polling && wakes() == before, "and is the last one asked for");
}
