// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A still view under the wind of the window: kept while nothing changes, drawn anew by every
//! change. Leaves sway while something moves and stand still with the view.

use super::shadow_tests::{grove, pixels_off, set_scene, site, view, views, ALL, PLATE, TOWER, TOWER_ELEMENT};
use super::*;
use crate::graphics::{FrameFx, WIND_SWAY};
use crate::renderer::WIND_AT;
use crate::style::VisualStyle;
use crate::sun::SunAt;
use crate::test_env::gpu_skipped;
use glam::Vec3;

fn windy(s: &Scene) -> Option<Views> {
    let mut v = views(s, false)?;
    v.fx = v.fx.map(|f| FrameFx { wind: WIND_SWAY, accum: 1, ..f });
    Some(v)
}

fn still_air() -> Option<Views> {
    let mut v = views(&site(ALL), false)?;
    v.fx = v.fx.map(|f| FrameFx { accum: 1, ..f });
    Some(v)
}

/// The picture once the view rests; the next frame draws nothing.
fn rested(v: &mut Views, cam: &OrbitCamera, what: &str) -> Vec<u8> {
    for _ in 0..crate::perf::LADDER + 8 {
        v.frame(std::slice::from_ref(cam));
    }
    let n = v.r.redraws();
    let p = v.frame(std::slice::from_ref(cam)).remove(0);
    assert_eq!(v.r.redraws(), n, "{what}: a still view is kept");
    p
}

/// `change` meets a resting view: the very next frame is drawn, shows what a fresh renderer
/// shows, and the view rests again.
fn wakes(what: &str, turn: f32, change: impl Fn(&mut Views)) {
    let (Some(mut v), Some(mut fresh)) = (windy(&site(ALL)), windy(&site(ALL))) else {
        return gpu_skipped("no picture");
    };
    let before = rested(&mut v, &view(0.0), what);
    let n = v.r.redraws();
    change(&mut v);
    change(&mut fresh);
    let cam = view(turn);
    v.frame(std::slice::from_ref(&cam));
    assert!(v.r.redraws() > n, "{what}: drawn at once");
    let after = rested(&mut v, &cam, what);
    assert!(pixels_off(&before, &after) > 20, "{what}: something is seen");
    assert_eq!(pixels_off(&after, &rested(&mut fresh, &cam, what)), 0, "{what}");
}

#[test]
fn a_turned_camera_wakes_a_resting_view() {
    wakes("camera", 20.0, |_| ());
}

#[test]
fn another_sun_wakes_a_resting_view() {
    wakes("hour", 0.0, |v| v.tweak = |u| u.with_sun(SunAt { latitude: 48.0, day: 172, hour: 9.0 }));
    wakes("date", 0.0, |v| v.tweak = |u| u.with_sun(SunAt { latitude: 48.0, day: 60, hour: 15.0 }));
}

#[test]
fn an_edit_wakes_a_resting_view() {
    let by = Vec3::new(-9.0, 4.0, 0.0);
    let moved = (TOWER.0 + by, TOWER.1 + by);
    wakes("edit", 0.0, |v| set_scene(v, &[POST, BLOCK, moved, PLATE]));
}

#[test]
fn hiding_and_showing_wake_a_resting_view() {
    wakes("hidden", 0.0, |v| set_scene(v, &[POST, BLOCK, PLATE]));
    let hide: fn(FrameUniforms) -> FrameUniforms = |u| {
        let mut c = [1.0; 16];
        c[1] = 0.0;
        u.with_categories(&c)
    };
    wakes("category hidden", 0.0, |v| v.tweak = hide);
    let Some(mut v) = windy(&site(ALL)) else { return };
    let shown = rested(&mut v, &view(0.0), "shown");
    v.tweak = hide;
    rested(&mut v, &view(0.0), "hidden");
    v.tweak = |u| u;
    assert_eq!(pixels_off(&shown, &rested(&mut v, &view(0.0), "shown again")), 0);
}

#[test]
fn a_selection_wakes_a_resting_view() {
    // as the window does: one range goes with the frame, several are looked up in the set
    const E: u32 = TOWER_ELEMENT as u32;
    let one: fn(FrameUniforms) -> FrameUniforms = |u| u.with_ranges(Some((E, E + 1)), None);
    wakes("one selected", 0.0, |v| {
        v.tweak = one;
        v.r.set_selection(vec![(E, E + 1)].into());
    });
    let two = || -> std::sync::Arc<[(u32, u32)]> { vec![(E - 2, E - 1), (E, E + 1)].into() };
    wakes("two selected", 0.0, |v| v.r.set_selection(two()));
    let Some(mut v) = windy(&site(ALL)) else { return };
    let plain = rested(&mut v, &view(0.0), "plain");
    v.r.set_selection(two());
    rested(&mut v, &view(0.0), "selected");
    v.r.set_selection(vec![].into());
    assert_eq!(pixels_off(&plain, &rested(&mut v, &view(0.0), "cleared")), 0);
}

#[test]
fn a_section_box_wakes_a_resting_view() {
    wakes("section", 0.0, |v| {
        v.tweak = |u| u.with_clip(Some(Aabb { min: Vec3::new(-60.0, -60.0, -1.0), max: Vec3::new(60.0, 60.0, 9.0) }));
    });
}

#[test]
fn another_style_wakes_a_resting_view() {
    wakes("x-ray", 0.0, |v| v.tweak = |u| u.with_style(VisualStyle::XRay));
    wakes("realistic", 0.0, |v| v.fx = v.fx.map(|f| FrameFx { realistic: true, accum: 1, ..f }));
}

#[test]
fn another_window_size_wakes_a_resting_view() {
    wakes("size", 0.0, |v| v.sizes = vec![(200, 90)]);
}

/// Trees come and go: a still view rests with them too, and they sway while it turns.
#[test]
fn trees_sway_while_the_view_turns_and_rest_with_it() {
    let Some(mut v) = windy(&site(ALL)) else { return gpu_skipped("no picture") };
    let cam = view(0.0);
    let bare = rested(&mut v, &cam, "no trees");
    let trees = grove();
    v.r.set_scene(&v.device, &trees);
    v.r.chunks.build_all(&v.device);
    let standing = rested(&mut v, &cam, "trees");
    assert!(pixels_off(&bare, &standing) > 20, "the trees are seen");
    let mut seen = std::collections::HashSet::new();
    for k in 0..4 {
        WIND_AT.set(Some(1.0 + k as f32));
        v.frame(&[view(20.0)]);
        let n = v.r.redraws();
        seen.insert(v.frame(std::slice::from_ref(&cam)).remove(0));
        assert_eq!(v.r.redraws(), n + 1, "turned back in round {k}: drawn");
    }
    assert!(seen.len() > 1, "the crown moves");
    WIND_AT.set(None);
    set_scene(&mut v, ALL);
    assert_eq!(pixels_off(&bare, &rested(&mut v, &cam, "trees removed")), 0);
}

/// A resting picture holds the crowns where the wind had them as the view stopped: that moment
/// alone decides it, whatever was drawn in between.
#[test]
fn a_view_with_trees_rests_in_the_picture_of_its_stop() {
    for realistic in [false, true] {
        let Some(mut v) = windy(&grove()) else { return gpu_skipped("no picture") };
        if realistic && !v.r.hdr_available() {
            return gpu_skipped("the adapter refuses HDR targets");
        }
        v.fx = v.fx.map(|f| FrameFx { realistic, bloom: false, accum: if realistic { 4 } else { 1 }, ..f });
        v.r.accum_cap = None;
        let cam = view(0.0);
        rested(&mut v, &cam, "settled");
        let mut stop = |at: f32| {
            WIND_AT.set(Some(at + 0.7));
            v.frame(&[view(20.0)]);
            WIND_AT.set(Some(at));
            v.frame(std::slice::from_ref(&cam));
            WIND_AT.set(Some(at + 5.0));
            rested(&mut v, &cam, "stopped")
        };
        let (first, other, again) = (stop(1.0), stop(3.0), stop(1.0));
        WIND_AT.set(None);
        assert_eq!(pixels_off(&first, &again), 0, "realistic {realistic}: the same stop");
        assert!(pixels_off(&first, &other) > 0, "realistic {realistic}: the crown stands elsewhere");
    }
}

/// Without leaves the wind of the window changes no pixel of a plain frame in any style.
#[test]
fn wind_without_leaves_changes_no_picture() {
    for style in VisualStyle::ALL {
        let (Some(mut v), Some(mut calm)) = (windy(&site(ALL)), still_air()) else {
            return gpu_skipped("no picture");
        };
        let real = style == VisualStyle::Realistic;
        for w in [&mut v, &mut calm] {
            w.fx = w.fx.map(|f| FrameFx { realistic: real, ..f });
        }
        let look: fn(FrameUniforms) -> FrameUniforms = match style {
            VisualStyle::ShadedEdges => |u| u.with_style(VisualStyle::ShadedEdges),
            VisualStyle::Shaded => |u| u.with_style(VisualStyle::Shaded),
            VisualStyle::Realistic => |u| u.with_style(VisualStyle::Realistic),
            VisualStyle::Consistent => |u| u.with_style(VisualStyle::Consistent),
            VisualStyle::HiddenLine => |u| u.with_style(VisualStyle::HiddenLine),
            VisualStyle::Wireframe => |u| u.with_style(VisualStyle::Wireframe),
            VisualStyle::XRay => |u| u.with_style(VisualStyle::XRay),
        };
        let draw = |w: &mut Views| -> Vec<Vec<u8>> {
            w.tweak = look;
            (0..crate::perf::LADDER + 8).map(|_| w.frame(&[view(0.0)]).remove(0)).collect()
        };
        assert!(draw(&mut v) == draw(&mut calm), "{style:?}");
    }
}
