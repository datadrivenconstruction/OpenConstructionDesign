// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Shadow maps that stay from frame to frame: every change of the model, the sun or the look shows
//! at once in a turning view, exactly as in a renderer that never drew anything before.

use super::*;
use crate::graphics::{FrameFx, WIND_SWAY};
use crate::renderer::WIND_AT;
use crate::reveal::{ElemAnim, ElemTint};
use crate::style::VisualStyle;
use crate::sun::SunAt;
use crate::test_env::gpu_skipped;
use glam::Vec3;

/// Slim: its shadow falls away from the eye and shows beside it, on `PLATE`.
pub(super) const TOWER: (Vec3, Vec3) = (Vec3::new(44.0, 44.0, 0.03), Vec3::new(46.0, 46.0, 18.0));
pub(super) const PLATE: (Vec3, Vec3) = (Vec3::new(25.0, 25.0, -0.01), Vec3::new(95.0, 95.0, 0.02));
/// Element number of the third body of `site`.
pub(super) const TOWER_ELEMENT: usize = 5;
pub(super) type Bodies<'a> = &'a [(Vec3, Vec3)];
pub(super) const ALL: Bodies = &[POST, BLOCK, TOWER, PLATE];

/// A post and a block near the eye and a tower the near map does not reach, of category 1.
pub(super) fn site(bodies: Bodies) -> Scene {
    let mut s = post_on_site(bodies).0;
    s.cats = s.meshes.iter().map(|m| u8::from(m.element as usize == TOWER_ELEMENT)).collect();
    s
}

pub(super) fn view(turn: f32) -> OrbitCamera {
    let mut c = OrbitCamera { pitch: 0.2, ..post_on_site(&[]).1 };
    c.orbit(turn, 0.0);
    c
}

/// `cpu`: with the savings of a software adapter.
pub(super) fn views(s: &Scene, cpu: bool) -> Option<Views> {
    panes(s, 1, cpu)
}

fn panes(s: &Scene, n: usize, cpu: bool) -> Option<Views> {
    let mut v = Views::new(s, n, (240, 160)).ok()?;
    v.r.set_cpu(cpu);
    v.fx = Some(FrameFx { samples: 1, cascades: 2, ..FrameFx::from_quality(Quality::High) });
    Some(v)
}

fn shot(v: &mut Views, turn: f32) -> Vec<u8> {
    v.frame(&[view(turn)]).remove(0)
}

pub(super) fn pixels_off(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count()
}

pub(super) fn set_scene(v: &mut Views, bodies: Bodies) {
    v.r.set_scene(&v.device, &site(bodies));
    v.r.chunks.build_all(&v.device);
}

/// `change` comes between two frames of a turning view; the next one shows it in full.
fn shows_while_turning(what: &str, change: impl Fn(&mut Views)) {
    for cpu in [false, true] {
        let (Some(mut v), Some(mut fresh)) = (views(&site(ALL), cpu), views(&site(ALL), cpu)) else {
            return gpu_skipped("no picture");
        };
        for turn in [0.0, 6.0, 12.0] {
            shot(&mut v, turn);
        }
        let before = shot(&mut v, 18.0);
        change(&mut v);
        let after = shot(&mut v, 24.0);
        change(&mut fresh);
        let want = shot(&mut fresh, 24.0);
        assert_eq!(pixels_off(&after, &want), 0, "{what}: the turning view, software {cpu}");
        assert!(pixels_off(&before, &after) > 50, "{what}: something is seen");
    }
}

#[test]
fn an_edited_element_moves_its_shadow_while_the_view_turns() {
    let moved = (TOWER.0 + Vec3::new(-9.0, 4.0, 0.0), TOWER.1 + Vec3::new(-9.0, 4.0, 0.0));
    shows_while_turning("edited", |v| set_scene(v, &[POST, BLOCK, moved, PLATE]));
}

#[test]
fn a_hidden_element_takes_its_shadow_along_while_the_view_turns() {
    shows_while_turning("hidden", |v| set_scene(v, &[POST, BLOCK, PLATE]));
    shows_while_turning("isolated", |v| set_scene(v, &[TOWER, PLATE]));
}

#[test]
fn a_moved_section_box_cuts_the_shadow_while_the_view_turns() {
    shows_while_turning("section", |v| {
        v.tweak = Some(|u| u.with_clip(Some(Aabb { min: Vec3::new(-60.0, -60.0, -1.0), max: Vec3::new(60.0, 60.0, 9.0) })));
    });
}

#[test]
fn another_sun_turns_every_shadow_while_the_view_turns() {
    shows_while_turning("hour", |v| v.tweak = Some(|u| u.with_sun(SunAt { latitude: 48.0, day: 172, hour: 9.0 })));
    shows_while_turning("date", |v| v.tweak = Some(|u| u.with_sun(SunAt { latitude: 48.0, day: 60, hour: 15.0 })));
}

#[test]
fn another_style_or_category_shows_while_the_view_turns() {
    shows_while_turning("x-ray", |v| v.tweak = Some(|u| u.with_style(VisualStyle::XRay)));
    shows_while_turning("realistic", |v| v.fx = v.fx.map(|f| FrameFx { realistic: true, bloom: false, ..f }));
    shows_while_turning("category", |v| {
        v.tweak = Some(|u| {
            let mut c = [1.0; 16];
            c[1] = 0.0;
            u.with_categories(&c)
        });
    });
}

/// Show-as-built: the phase takes the tower away, or has it still on its way down.
#[test]
fn a_timeline_step_moves_the_shadow_while_the_view_turns() {
    for (what, step) in [("phase", ElemAnim { offset: [0.0; 3], alpha: 0.0 }), ("lowered", ElemAnim { offset: [0.0, 0.0, 9.0], alpha: 1.0 })] {
        shows_while_turning(what, |v| {
            let mut a = [ElemAnim { offset: [0.0; 3], alpha: 1.0 }; 8];
            a[TOWER_ELEMENT] = step;
            v.r.set_reveal(Some((&a, &[ElemTint::NONE; 8])));
        });
    }
}

/// Parts that arrive while the view turns bring their shadows.
#[test]
fn parts_loaded_while_the_view_turns_have_shadows() {
    for cpu in [false, true] {
        let (Some(mut v), Some(mut fresh)) = (views(&site(&[POST, BLOCK, PLATE]), cpu), views(&site(ALL), cpu)) else {
            return gpu_skipped("no picture");
        };
        v.r.chunks.cfg.sync_tris = 0;
        shot(&mut v, 0.0);
        let empty = shot(&mut v, 6.0);
        v.r.set_scene(&v.device, &site(ALL));
        let (mut turn, mut waited) = (6.0, false);
        for _ in 0..400 {
            turn = 18.0 - turn;
            shot(&mut v, turn);
            if v.r.chunks.frame_stats().pending == 0 {
                break;
            }
            waited = true;
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(waited, "the tower came later than the first frame");
        let mut got = shot(&mut v, 24.0);
        if cpu {
            // the near map of the turn before is read until the view rests
            got = shot(&mut v, 24.0);
        }
        assert_eq!(pixels_off(&got, &shot(&mut fresh, 24.0)), 0, "software {cpu}");
        assert!(pixels_off(&got, &empty) > 50);
    }
}

#[test]
fn a_resized_window_keeps_its_shadows() {
    for cpu in [false, true] {
        let (Some(mut v), Some(mut fresh)) = (views(&site(ALL), cpu), views(&site(ALL), cpu)) else {
            return gpu_skipped("no picture");
        };
        for turn in [0.0, 6.0, 12.0] {
            shot(&mut v, turn);
        }
        (v.sizes, fresh.sizes) = (vec![(200, 90)], vec![(200, 90)]);
        let mut got = shot(&mut v, 24.0);
        if cpu {
            // the near map of the old window is read until the view rests
            got = shot(&mut v, 24.0);
        }
        assert_eq!(pixels_off(&got, &shot(&mut fresh, 24.0)), 0, "software {cpu}");
    }
}

/// Pictures that are kept have every shadow in full, also when taken while the view turns.
#[test]
fn a_kept_picture_while_the_view_turns_has_full_shadows() {
    let (Some(mut v), Some(mut fresh)) = (views(&site(ALL), true), views(&site(ALL), true)) else {
        return gpu_skipped("no picture");
    };
    for turn in [0.0, 60.0, 120.0] {
        shot(&mut v, turn);
    }
    v.r.set_all_edges(true);
    fresh.r.set_all_edges(true);
    assert_eq!(pixels_off(&shot(&mut v, 180.0), &shot(&mut fresh, 180.0)), 0);
}

/// Only the camera moves: the large map stays; on a software adapter the near one stays too, asks
/// for one more frame, and is drawn in it.
#[test]
fn a_turning_view_draws_only_the_maps_that_changed() {
    // the window's frames always carry wind
    for (cpu, wind) in [(false, 0.0), (true, 0.0), (false, WIND_SWAY), (true, WIND_SWAY)] {
        let (Some(mut v), Some(mut fresh)) = (views(&site(ALL), cpu), views(&site(ALL), cpu)) else {
            return gpu_skipped("no picture");
        };
        for w in [&mut v, &mut fresh] {
            w.fx = w.fx.map(|f| FrameFx { wind, ..f });
        }
        shot(&mut v, 0.0);
        assert_eq!(v.r.shadow_maps(), 2, "the first frame draws both");
        for k in 1..=4 {
            shot(&mut v, k as f32 * 0.5);
        }
        let turning = v.r.shadow_maps() - 2;
        assert_eq!(turning, if cpu { 0 } else { 4 }, "software {cpu}, wind {wind}");
        assert_eq!(v.r.owes_shadows(), cpu, "a held map asks for its frame");
        let rest = shot(&mut v, 2.0);
        assert_eq!(v.r.shadow_maps() - 2 - turning, u64::from(cpu), "drawn once at rest");
        assert_eq!(pixels_off(&rest, &shot(&mut fresh, 2.0)), 0, "software {cpu}: the resting picture");
        shot(&mut v, 2.0);
        assert_eq!(v.r.shadow_maps() - 2 - turning, u64::from(cpu), "and not again");
    }
}

/// The site with the tower in leaves.
pub(super) fn grove() -> Scene {
    let mut s = site(ALL);
    for m in s.meshes.iter_mut().filter(|m| m.element as usize == TOWER_ELEMENT) {
        std::sync::Arc::make_mut(m).tag = crate::scene::tag_foliage([60, 120, 40]);
    }
    s
}

/// Leaves sway: every map follows them while the view turns.
#[test]
fn a_swaying_crown_takes_its_shadow_along() {
    for cpu in [false, true] {
        let (Some(mut v), Some(mut fresh)) = (views(&grove(), cpu), views(&grove(), cpu)) else {
            return gpu_skipped("no picture");
        };
        for w in [&mut v, &mut fresh] {
            w.fx = w.fx.map(|f| FrameFx { wind: WIND_SWAY, ..f });
        }
        for k in 0..4 {
            WIND_AT.set(Some(k as f32));
            shot(&mut v, k as f32 * 0.5);
        }
        assert_eq!(v.r.shadow_maps(), 8, "software {cpu}: both maps in each frame");
        WIND_AT.set(Some(4.0));
        let got = shot(&mut v, 2.0);
        assert_eq!(pixels_off(&got, &shot(&mut fresh, 2.0)), 0, "software {cpu}");
        WIND_AT.set(None);
    }
}

/// The timeline and the style change the shadow under a still camera too.
#[test]
fn a_still_view_shows_a_changed_shadow() {
    let gone = |v: &mut Views| {
        let mut a = [ElemAnim { offset: [0.0; 3], alpha: 1.0 }; 8];
        a[TOWER_ELEMENT].alpha = 0.0;
        v.r.set_reveal(Some((&a, &[ElemTint::NONE; 8])));
    };
    let realistic = |v: &mut Views| v.fx = v.fx.map(|f| FrameFx { realistic: true, bloom: false, ..f });
    let changes: [(&str, &dyn Fn(&mut Views)); 2] = [("phase", &gone), ("realistic", &realistic)];
    for (what, change) in changes {
        let (Some(mut v), Some(mut fresh)) = (views(&site(ALL), false), views(&site(ALL), false)) else {
            return gpu_skipped("no picture");
        };
        for _ in 0..3 {
            shot(&mut v, 18.0);
        }
        let drawn = v.r.shadow_maps();
        change(&mut v);
        change(&mut fresh);
        let got = shot(&mut v, 18.0);
        assert_eq!(v.r.shadow_maps(), drawn + 2, "{what}: both maps are drawn");
        assert_eq!(pixels_off(&got, &shot(&mut fresh, 18.0)), 0, "{what}");
        shot(&mut v, 18.0);
        assert_eq!(v.r.shadow_maps(), drawn + 2, "{what}: once");
    }
}

/// A step draws only the maps the changed element casts into, with the picture of a renderer that
/// draws them all: the tower stands outside the near map, the post in both.
#[test]
fn a_timeline_step_draws_only_the_maps_it_changes() {
    const POST_ELEMENT: usize = 3;
    let s = site(ALL);
    let (Some(mut v), Some(mut every)) = (views(&s, false), views(&s, false)) else {
        return gpu_skipped("no picture");
    };
    v.r.set_element_boxes(s.serial(), s.element_boxes());
    for w in [&mut v, &mut every] {
        for _ in 0..3 {
            shot(w, 18.0);
        }
    }
    let mut last = shot(&mut v, 18.0);
    let at = |z, alpha| ElemAnim { offset: [0.0, 0.0, z], alpha };
    for (what, element, pose, maps) in [
        ("tower half there", TOWER_ELEMENT, at(0.0, 0.5), 1),
        ("tower raised", TOWER_ELEMENT, at(9.0, 1.0), 1),
        ("tower gone", TOWER_ELEMENT, at(0.0, 0.0), 1),
        ("tower back, post raised", POST_ELEMENT, at(1.0, 1.0), 2),
        ("post gone", POST_ELEMENT, at(0.0, 0.0), 2),
    ] {
        let mut a = [ElemAnim::REST; 8];
        a[element] = pose;
        let mut drawn = [0; 2];
        let mut got = vec![];
        for (w, n) in [&mut v, &mut every].into_iter().zip(&mut drawn) {
            let before = w.r.shadow_maps();
            w.r.set_reveal(Some((&a, &[ElemTint::NONE; 8])));
            got.push(shot(w, 18.0));
            *n = w.r.shadow_maps() - before;
        }
        assert_eq!(drawn, [maps, 2], "{what}");
        assert_eq!(pixels_off(&got[0], &got[1]), 0, "{what}");
        assert!(pixels_off(&got[0], &last) > 0, "{what}: something is seen");
        last = got.swap_remove(0);
    }
}

/// On a software adapter a playing timeline draws no shadow map; the first frame after its last
/// step has the picture of a renderer that starts there, and the next ones draw none.
#[test]
fn a_playing_timeline_draws_its_shadows_once_it_stops() {
    for cascades in [1, 2] {
        let s = site(ALL);
        let (Some(mut v), Some(mut fresh)) = (views(&s, true), views(&s, true)) else {
            return gpu_skipped("no picture");
        };
        for w in [&mut v, &mut fresh] {
            w.fx = w.fx.map(|f| FrameFx { cascades, ..f });
        }
        for _ in 0..crate::perf::LADDER + 3 {
            shot(&mut v, 18.0);
        }
        let step = |w: &mut Views, z: f32| {
            let mut a = [ElemAnim::REST; 8];
            a[TOWER_ELEMENT].offset[2] = z;
            w.r.set_reveal(Some((&a, &[ElemTint::NONE; 8])));
        };
        let drawn = v.r.shadow_draws();
        for z in [3.0, 6.0, 9.0] {
            step(&mut v, z);
            shot(&mut v, 18.0);
        }
        assert_eq!(v.r.shadow_draws(), drawn, "{cascades} maps, playing");
        assert!(v.r.owes_shadows());
        let got = shot(&mut v, 18.0);
        assert_eq!(v.r.shadow_draws(), drawn + 1, "{cascades} maps, stopped");
        step(&mut fresh, 9.0);
        for _ in 0..crate::perf::LADDER + 3 {
            shot(&mut fresh, 18.0);
        }
        assert_eq!(pixels_off(&got, &shot(&mut fresh, 18.0)), 0, "{cascades} maps");
        shot(&mut v, 18.0);
        assert_eq!((v.r.shadow_draws(), v.r.owes_shadows()), (drawn + 1, false), "{cascades} maps, once");
    }
}

/// Each pane owes its own maps: the one that turned is exact in its next frame at rest, beside a
/// still pane and after another pane was drawn alone.
#[test]
fn a_pane_that_stops_is_exact_beside_another() {
    let (Some(mut v), Some(mut fresh)) = (panes(&site(ALL), 2, true), panes(&site(ALL), 2, true)) else {
        return gpu_skipped("no picture");
    };
    let still = view(-90.0);
    for turn in [0.0, 60.0, 120.0] {
        v.frame(&[view(turn), still.clone()]);
    }
    let got = v.frame(&[view(120.0), still.clone()]);
    let want = fresh.frame(&[view(120.0), still.clone()]);
    for (pane, (a, b)) in got.iter().zip(&want).enumerate() {
        assert_eq!(pixels_off(a, b), 0, "pane {pane}");
    }
    shot(&mut v, 180.0);
    assert!(v.r.owes_shadows(), "the turned pane is left with an older map");
    v.r.select_view(&v.device, 1);
    v.r.set_fx(v.fx);
    let mut enc = v.device.create_command_encoder(&Default::default());
    let u = FrameUniforms::new(&still, 1.5, None).with_quality(Quality::High);
    v.r.prepare(&v.device, &v.queue, &mut enc, &u, v.size);
    v.queue.submit([enc.finish()]);
    let back = shot(&mut v, 180.0);
    let Some(mut fresh) = panes(&site(ALL), 2, true) else { return };
    assert_eq!(pixels_off(&back, &shot(&mut fresh, 180.0)), 0, "back in the turned pane");
}
