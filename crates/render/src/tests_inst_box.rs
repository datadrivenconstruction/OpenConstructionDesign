// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Instances drawn at their box level, on a real device.
use super::*;

/// Copies too small for their mesh while the camera moves are drawn as their boxes, not left out.
#[test]
fn moving_copies_far_off_are_drawn_as_boxes() {
    let rig = crate::synth::rig(crate::synth::env_backends(), (16, 16), crate::renderer::Quality::Off, Default::default());
    let rig = match pollster::block_on(rig) {
        Ok(r) => r,
        Err(e) => return crate::reveal_export::gpu_skipped(&e),
    };
    // three boxes: its own mesh has 36 triangles, its box 12
    let mut body = SceneMesh { element: 0, tag: 0, positions: vec![], triangles: vec![] };
    for i in 0..3 {
        let min = Vec3::new(0.2 * i as f32, 0.0, 0.0);
        let b = box_mesh(&Aabb { min, max: min + Vec3::new(0.1, 0.5, 1.0) }, 0, 0);
        let base = body.positions.len() as u32;
        body.positions.extend(b.positions);
        body.triangles.extend(b.triangles.iter().map(|t| t.map(|v| v + base)));
    }
    let inst = (0..100u32)
        .map(|e| Inst { m: Mat4::from_translation(Vec3::new((e % 10) as f32, (e / 10) as f32, 0.0)), element: e })
        .collect();
    let scene = Scene::new(vec![]).with_instanced(vec![Instanced::new(1, Arc::new(body), inst)]);
    let mut c = Chunks::default();
    c.cfg.big_tris = 0;
    c.cfg.sync_tris = u64::MAX;
    c.sync(&rig.device, &scene);
    // the box level is built in the background; the eye keeps moving so the frame stays lean
    for i in 0..400 {
        let eye = Vec3::new(-400.0 - (i % 2) as f32, 5.0, 1.0);
        let vp = Mat4::perspective_infinite_reverse_rh(1.0, 1.0, 0.1)
            * Mat4::look_at_rh(eye, Vec3::new(5.0, 5.0, 0.5), Vec3::Z);
        c.cull(vp, (1000, 1000), eye, None);
        let s = c.frame_stats();
        if s.triangles == 1200 && s.boxes == 0 {
            return;
        }
        c.pump(&rig.device, &rig.queue);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let s = c.frame_stats();
    panic!("100 boxes expected: {} triangles, {} chunk boxes, {} skipped", s.triangles, s.boxes, s.lod_skipped);
}
