// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Shadow maps that stay from frame to frame: every change of the model, the sun or the look shows
//! at once in a turning view, exactly as in a renderer that never drew anything before.

use super::*;
use crate::graphics::FrameFx;
use crate::reveal::{ElemAnim, ElemTint};
use crate::style::VisualStyle;
use crate::sun::SunAt;
use crate::test_env::gpu_skipped;
use glam::Vec3;

const TOWER: (Vec3, Vec3) = (Vec3::new(40.0, 42.0, 0.01), Vec3::new(48.0, 50.0, 18.0));
/// Element number of the third body of `site`.
const TOWER_ELEMENT: usize = 5;
type Bodies<'a> = &'a [(Vec3, Vec3)];
const ALL: Bodies = &[POST, BLOCK, TOWER];

/// A post and a block near the eye and a tower the near map does not reach.
fn site(bodies: Bodies) -> Scene {
    post_on_site(bodies).0
}

fn view(turn: f32) -> OrbitCamera {
    let mut c = OrbitCamera { pitch: 0.2, ..post_on_site(&[]).1 };
    c.orbit(turn, 0.0);
    c
}

/// `cpu`: with the savings of a software adapter.
fn views(s: &Scene, cpu: bool) -> Option<Views> {
    let mut v = Views::new(s, 1, (240, 160)).ok()?;
    v.r.set_cpu(cpu);
    v.fx = Some(FrameFx { samples: 1, cascades: 2, ..FrameFx::from_quality(Quality::High) });
    Some(v)
}

fn shot(v: &mut Views, turn: f32) -> Vec<u8> {
    v.frame(&[view(turn)]).remove(0)
}

fn pixels_off(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count()
}

fn set_scene(v: &mut Views, bodies: Bodies) {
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
    shows_while_turning("edited", |v| set_scene(v, &[POST, BLOCK, moved]));
}

#[test]
fn a_hidden_element_takes_its_shadow_along_while_the_view_turns() {
    shows_while_turning("hidden", |v| set_scene(v, &[POST, BLOCK]));
    shows_while_turning("isolated", |v| set_scene(v, &[TOWER]));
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
    shows_while_turning("style", |v| v.tweak = Some(|u| u.with_style(VisualStyle::Realistic)));
    shows_while_turning("category", |v| {
        v.tweak = Some(|u| {
            let mut c = [1.0; 16];
            c[0] = 0.5;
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
        let (Some(mut v), Some(mut fresh)) = (views(&site(&[POST, BLOCK]), cpu), views(&site(ALL), cpu)) else {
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
        let got = shot(&mut v, 24.0);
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

/// The gaps of a crown turn with the eye, and so does its shadow.
#[test]
fn the_shadow_of_a_crown_follows_the_eye() {
    let crowns = |bodies: Bodies| {
        let s = site(bodies);
        let leaves = |m: &std::sync::Arc<SceneMesh>| match m.element as usize {
            TOWER_ELEMENT => SceneMesh { tag: crate::scene::tag_foliage([60, 120, 50]), ..(**m).clone() },
            _ => (**m).clone(),
        };
        Scene::new(s.meshes.iter().map(leaves).collect())
    };
    let (Some(mut v), Some(mut fresh)) = (views(&crowns(ALL), false), views(&crowns(ALL), false)) else {
        return gpu_skipped("no picture");
    };
    for turn in [0.0, 6.0, 12.0] {
        shot(&mut v, turn);
    }
    assert_eq!(pixels_off(&shot(&mut v, 24.0), &shot(&mut fresh, 24.0)), 0);
}

/// Only the camera moves: the large map stays; on a software adapter the near one stays too, asks
/// for one more frame, and is drawn in it.
#[test]
fn a_turning_view_draws_only_the_maps_that_changed() {
    for cpu in [false, true] {
        let (Some(mut v), Some(mut fresh)) = (views(&site(ALL), cpu), views(&site(ALL), cpu)) else {
            return gpu_skipped("no picture");
        };
        shot(&mut v, 0.0);
        assert_eq!(v.r.shadow_maps(), 2, "the first frame draws both");
        for k in 1..=4 {
            shot(&mut v, k as f32 * 0.5);
        }
        let turning = v.r.shadow_maps() - 2;
        assert_eq!(turning, if cpu { 0 } else { 4 }, "software {cpu}");
        assert_eq!(v.r.owes_shadows(), cpu, "a held map asks for its frame");
        let rest = shot(&mut v, 2.0);
        assert_eq!(v.r.shadow_maps() - 2 - turning, u64::from(cpu), "drawn once at rest");
        assert_eq!(pixels_off(&rest, &shot(&mut fresh, 2.0)), 0, "software {cpu}: the resting picture");
        shot(&mut v, 2.0);
        assert_eq!(v.r.shadow_maps() - 2 - turning, u64::from(cpu), "and not again");
    }
}
