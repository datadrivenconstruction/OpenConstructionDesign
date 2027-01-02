// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Window size and position: the first start fits 90 % of the work area, later starts restore
//! the last geometry clamped to the visible desktop. Pure rules here; the file is `window.txt`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub const DEFAULT: (f32, f32) = (1400.0, 900.0);
pub const MIN: (f32, f32) = (800.0, 520.0);
/// Share of the work area a fresh window may take.
pub const SHARE: f32 = 0.9;

/// Inner size and outer position, logical points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geom {
    pub pos: (f32, f32),
    pub size: (f32, f32),
}

/// The title bar and the border of the system around the inner size.
const FRAME_H: f32 = 32.0;
/// The ribbon, the bars and both rails still leave a drawing beside them at this size.
const MIN_SMALL: (f32, f32) = (640.0, 400.0);

/// Smallest inner size on a work area of this size: half of the screen takes the window, and a
/// laptop screen at 150 % shows all of it, the status bar included.
pub fn min_size(work: Option<(f32, f32)>) -> (f32, f32) {
    let Some((w, h)) = work else { return MIN };
    (
        MIN.0.min((w / 2.0).floor()).max(MIN_SMALL.0),
        MIN.1.min((h - FRAME_H).floor()).max(MIN_SMALL.1),
    )
}

/// First-run size on a monitor of this size: the default, but at most 90 % of the screen.
pub fn initial_size(monitor: (f32, f32)) -> (f32, f32) {
    (
        DEFAULT.0.min((monitor.0 * SHARE).floor()),
        DEFAULT.1.min((monitor.1 * SHARE).floor()),
    )
}

/// This much of a window on the desktop is enough to take hold of its title bar.
const REACH: f32 = 200.0;

/// Saved geometry made visible: the size fits the work area, and a window whose title bar
/// could not be reached is pulled inside the desktop (`[left, top, right, bottom]`). One that
/// can be reached stays: on a monitor of another scale its size is not in the desktop's units.
pub fn restore(saved: Geom, work: [f32; 4], desktop: [f32; 4]) -> Geom {
    let (ww, wh) = (work[2] - work[0], work[3] - work[1]);
    let min = min_size(Some((ww, wh)));
    let w = saved.size.0.min(ww).max(min.0.min(ww));
    let h = saved.size.1.min(wh).max(min.1.min(wh));
    let axis = |at: f32, len: f32, lo: f32, hi: f32| match at > hi - REACH {
        true => (hi - len).max(lo),
        false => at.max(lo),
    };
    let x = axis(saved.pos.0, w, desktop[0], desktop[2]);
    let y = axis(saved.pos.1, h, desktop[1], desktop[3]);
    Geom {
        pos: (x, y),
        size: (w, h),
    }
}

/// What to open with: the saved geometry restored, else the first-run size (no position).
pub fn start(
    saved: Option<Geom>,
    screens: Option<([f32; 4], [f32; 4])>,
) -> ((f32, f32), Option<(f32, f32)>) {
    match (saved, screens) {
        (Some(g), Some((work, desk))) => {
            let g = restore(g, work, desk);
            (g.size, Some(g.pos))
        }
        (None, Some((work, _))) => (initial_size((work[2] - work[0], work[3] - work[1])), None),
        (Some(g), None) => (g.size, Some(g.pos)),
        (None, None) => (DEFAULT, None),
    }
}

/// The window position as the next start reads it. A window is placed before it is on any
/// monitor, so its position is scaled by the primary monitor's factor (`system`), not by the
/// factor of the monitor it was saved on (`scale`): store it in those units.
pub fn saved_pos(pos: (f32, f32), scale: f32, system: Option<f32>) -> (f32, f32) {
    match system {
        Some(s) if s > 0.0 && scale.is_finite() && scale > 0.0 => (pos.0 * scale / s, pos.1 * scale / s),
        _ => pos,
    }
}

/// The inner size as the next start reads it. A window is made before the interface scale
/// (`zoom`) is set, so the size is stored without it; the monitor's own factor is left to the
/// system, which keeps the pixels on the monitor the window opens on.
pub fn saved_size(points: (f32, f32), zoom: f32) -> (f32, f32) {
    match zoom.is_finite() && zoom > 0.0 {
        true => (points.0 * zoom, points.1 * zoom),
        false => points,
    }
}

/// Where the open window still has to go, in its own points. It is placed by the factor of
/// the monitor it happens to be on, not the one `at` was stored with (`system`). `outer` is its
/// top left corner now and `scale` its pixels per point; None when it is there already.
pub fn place(at: (f32, f32), system: Option<f32>, outer: (f32, f32), scale: f32) -> Option<(f32, f32)> {
    let s = system.filter(|s| *s > 0.0)?;
    let want = (at.0 * s, at.1 * s);
    let off = (want.0 - outer.0 * scale).abs().max((want.1 - outer.1 * scale).abs());
    (scale.is_finite() && scale > 0.0 && off > 1.0).then(|| (want.0 / scale, want.1 / scale))
}

/// Correction of a fresh window, logical points: the inner size gets smaller by `shrink`, then
/// the outer frame goes to `pos`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub shrink: (f32, f32),
    pub pos: (f32, f32),
}

/// What brings a fresh window inside the work area of its monitor; None when it fits or the
/// area is unknown. `work` and `outer` (title bar and borders included) are
/// `[left, top, right, bottom]` in physical pixels, `scale` is pixels per point.
pub fn fit(work: Option<[f32; 4]>, outer: [f32; 4], scale: f32) -> Option<Fit> {
    let k = work?;
    let usable = k.iter().chain(&outer).all(|v| v.is_finite()) && scale.is_finite() && scale > 0.0;
    // rects come back from points, so a fraction of a pixel is no overhang
    const EPS: f32 = 0.5;
    let inside = outer[0] >= k[0] - EPS && outer[1] >= k[1] - EPS && outer[2] <= k[2] + EPS && outer[3] <= k[3] + EPS;
    if !usable || inside || k[2] <= k[0] || k[3] <= k[1] {
        return None;
    }
    let axis = |lo: f32, hi: f32, from: f32, to: f32| {
        let over = ((hi - lo) - (to - from)).max(0.0).ceil();
        let len = hi - lo - over;
        (over / scale, lo.min(to - len).max(from).floor() / scale)
    };
    let (dw, x) = axis(outer[0], outer[2], k[0], k[2]);
    let (dh, y) = axis(outer[1], outer[3], k[1], k[3]);
    Some(Fit { shrink: (dw, dh), pos: (x, y) })
}

static FRESH: AtomicBool = AtomicBool::new(false);
static AT: Mutex<Option<(f32, f32)>> = Mutex::new(None);

/// Told when the window is made: `at` is the position it opens with, none on a first run.
pub fn opened(at: Option<(f32, f32)>) {
    FRESH.store(at.is_none(), Ordering::Relaxed);
    if let Ok(mut a) = AT.lock() {
        *a = at;
    }
}

/// The stored position the window was opened with.
pub fn opened_at() -> Option<(f32, f32)> {
    AT.lock().ok().and_then(|a| *a)
}

/// True once after a start without a saved position.
pub fn take_fresh() -> bool {
    FRESH.swap(false, Ordering::Relaxed)
}

pub fn parse(text: &str) -> Option<Geom> {
    let v: Vec<f32> = text
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let ok = v.len() == 4 && v.iter().all(|n| n.is_finite()) && v[2] >= 100.0 && v[3] >= 100.0;
    ok.then(|| Geom {
        pos: (v[0], v[1]),
        size: (v[2], v[3]),
    })
}

pub fn format(g: &Geom) -> String {
    format!("{} {} {} {}
", g.pos.0, g.pos.1, g.size.0, g.size.1)
}

fn file() -> Option<PathBuf> {
    Some(crate::gfx::data_dir()?.join("window.txt"))
}

pub fn load() -> Option<Geom> {
    parse(&std::fs::read_to_string(file()?).ok()?)
}

static LAST: Mutex<Option<Geom>> = Mutex::new(None);

/// Remembers the geometry of the normal (not maximized, not minimized) window; writes it when
/// it changed. Failures to write are ignored.
pub fn track(g: Geom) {
    let Ok(mut last) = LAST.lock() else { return };
    if *last == Some(g) {
        return;
    }
    *last = Some(g);
    if let Some(f) = file() {
        let _ = crate::safe_file::write_atomic_mkdir(&f, format(&g).as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK_720: [f32; 4] = [0.0, 0.0, 1280.0, 680.0];
    const DESK_720: [f32; 4] = [0.0, 0.0, 1280.0, 720.0];

    #[test]
    fn a_position_saved_on_another_scale_opens_at_the_same_pixels() {
        // primary 150 %, the window on a 100 % monitor at pixel (2800, 100)
        let saved = saved_pos((2800.0, 100.0), 1.0, Some(1.5));
        assert_eq!((saved.0 * 1.5, saved.1 * 1.5), (2800.0, 100.0));
        assert_eq!(saved_pos((300.0, 40.0), 1.5, Some(1.5)), (300.0, 40.0));
        assert_eq!(saved_pos((300.0, 40.0), 2.0, None), (300.0, 40.0));
    }

    /// Primary at 150 %, the window on a 100 % monitor, interface scale 125 %.
    #[test]
    fn a_window_comes_back_on_a_monitor_with_another_scale() {
        let (system, monitor, zoom) = (1.5f32, 1.0f32, 1.25f32);
        let (px_pos, px_size, ppp) = ((2800.0f32, 100.0f32), (1500.0f32, 900.0f32), monitor * zoom);
        let pos = saved_pos((px_pos.0 / ppp, px_pos.1 / ppp), ppp, Some(system));
        let size = saved_size((px_size.0 / ppp, px_size.1 / ppp), zoom);
        // at start the factor of that monitor applies to both, without the interface scale
        assert_eq!((size.0 * monitor, size.1 * monitor), px_size);
        let opened = (pos.0 * monitor / ppp, pos.1 * monitor / ppp);
        let to = place(pos, Some(system), opened, ppp).expect("opened elsewhere");
        assert!((to.0 * ppp - px_pos.0).abs() < 0.5 && (to.1 * ppp - px_pos.1).abs() < 0.5, "{to:?}");
        assert_eq!(place(pos, Some(system), to, ppp), None);
        assert_eq!(place(pos, None, opened, ppp), None);
    }

    /// Primary 2560 px at 150 %, a 1920 px monitor at 100 % to its right.
    #[test]
    fn a_window_on_the_right_monitor_is_not_pulled_onto_the_primary() {
        let work = [0.0, 0.0, 2560.0 / 1.5, 920.0];
        let desk = [0.0, 0.0, 4480.0 / 1.5, 960.0];
        for x in [2800.0, 3500.0] {
            let pos = saved_pos((x, 100.0), 1.0, Some(1.5));
            let saved = Geom { pos, size: (1500.0, 900.0) };
            assert_eq!(start(Some(saved), Some((work, desk))), ((1500.0, 900.0), Some(pos)), "{x}");
        }
    }

    /// 1366 x 768 with a taskbar of 48 points, at 100 % and at 150 %.
    #[test]
    fn a_laptop_screen_takes_the_window_whole_and_in_half() {
        let (full, scaled) = ((1366.0, 720.0), (1366.0 / 1.5, 768.0 / 1.5 - 48.0));
        let m = min_size(Some(full));
        assert!(m.0 <= full.0 / 2.0, "half a screen: {m:?}");
        let m = min_size(Some(scaled));
        assert!(m.0 <= scaled.0 && m.1 + FRAME_H <= scaled.1, "the status bar is under the taskbar: {m:?}");
        assert_eq!(min_size(Some((1920.0, 1032.0))), MIN);
        assert_eq!(min_size(None), MIN);
        let half = Geom { pos: (0.0, 0.0), size: (683.0, 688.0) };
        assert_eq!(restore(half, [0.0, 0.0, 1366.0, 720.0], [0.0, 0.0, 1366.0, 768.0]), half, "it opens as it was left");
    }

    #[test]
    fn first_run_fits_small_and_keeps_default_on_large() {
        let (w, h) = initial_size((1280.0, 720.0));
        assert!(w <= 1152.0 && h <= 648.0, "{w}x{h}");
        assert_eq!(initial_size((3840.0, 2160.0)), (1400.0, 900.0));
    }

    #[test]
    fn first_run_on_1280x720_uses_work_area_and_no_position() {
        let (size, pos) = start(None, Some((WORK_720, DESK_720)));
        assert_eq!(pos, None);
        assert!(size.0 <= 1152.0 && size.1 <= 612.0, "{size:?}");
    }

    /// Seen on a 1280x720 screen: the frame reached 101 points under the taskbar.
    #[test]
    fn a_fresh_window_under_the_taskbar_moves_up_and_keeps_its_size() {
        let work = [0.0, 0.0, 1280.0, 672.0];
        let f = fit(Some(work), [130.0, 130.0, 1298.0, 773.0], 1.0).unwrap();
        assert_eq!(f, Fit { shrink: (0.0, 0.0), pos: (112.0, 29.0) });
    }

    #[test]
    fn a_fresh_window_fits_at_every_scale() {
        for (scale, w, h) in [(1.25f32, 1600.0f32, 900.0f32), (1.5, 1920.0, 1080.0), (2.0, 2560.0, 1440.0)] {
            let work = [0.0, 0.0, w, h - 48.0 * scale];
            let outer = [130.0, 130.0, 1298.0, 773.0].map(|v| v * scale);
            let f = fit(Some(work), outer, scale).unwrap();
            assert_eq!(f.shrink, (0.0, 0.0), "{scale}");
            let (right, bottom) = (f.pos.0 * scale + outer[2] - outer[0], f.pos.1 * scale + outer[3] - outer[1]);
            assert!((right - work[2]).abs() <= 1.0 && (bottom - work[3]).abs() <= 1.0, "{scale}: {right} {bottom}");
        }
    }

    #[test]
    fn a_fresh_window_on_a_second_monitor_stays_on_it() {
        let work = [-1920.0, -200.0, 0.0, 840.0];
        let f = fit(Some(work), [-700.0, 300.0, 468.0, 943.0], 1.0).unwrap();
        assert_eq!(f, Fit { shrink: (0.0, 0.0), pos: (-1168.0, 197.0) });
        let f = fit(Some(work), [-2000.0, -260.0, -832.0, 383.0], 1.0).unwrap();
        assert_eq!(f.pos, (-1920.0, -200.0));
    }

    #[test]
    fn a_fresh_window_keeps_clear_of_a_taskbar_on_the_left_or_top() {
        let f = fit(Some([62.0, 0.0, 1280.0, 720.0]), [20.0, 30.0, 1188.0, 673.0], 1.0).unwrap();
        assert_eq!(f.pos, (62.0, 30.0));
        let f = fit(Some([0.0, 48.0, 1280.0, 720.0]), [20.0, 10.0, 1188.0, 653.0], 1.0).unwrap();
        assert_eq!(f.pos, (20.0, 48.0));
    }

    #[test]
    fn a_fresh_window_larger_than_the_area_shrinks_first() {
        let f = fit(Some([0.0, 0.0, 1280.0, 672.0]), [130.0, 130.0, 1530.0, 1030.0], 1.0).unwrap();
        assert_eq!(f, Fit { shrink: (120.0, 228.0), pos: (0.0, 0.0) });
        let f = fit(Some([0.0, 0.0, 1920.0, 1008.0]), [0.0, 0.0, 1800.0, 1200.0], 1.5).unwrap();
        assert_eq!(f, Fit { shrink: (0.0, 128.0), pos: (0.0, 0.0) });
    }

    #[test]
    fn a_fresh_window_that_fits_or_has_no_known_area_is_left_alone() {
        let work = [0.0, 0.0, 1280.0, 672.0];
        assert_eq!(fit(Some(work), [10.0, 10.0, 1178.0, 653.0], 1.0), None);
        assert_eq!(fit(Some(work), [0.0, 0.0, 1280.0, 672.3], 1.0), None);
        assert_eq!(fit(None, [130.0, 130.0, 1298.0, 773.0], 1.0), None);
        assert_eq!(fit(Some(work), [130.0, 130.0, 1298.0, 773.0], 0.0), None);
        assert_eq!(fit(Some([0.0; 4]), [130.0, 130.0, 1298.0, 773.0], 1.0), None);
    }

    #[test]
    fn only_a_start_without_a_saved_place_is_fresh_and_only_once() {
        opened(Some((5.0, 5.0)));
        assert!(!take_fresh());
        opened(None);
        assert!(take_fresh());
        assert!(!take_fresh());
    }

    #[test]
    fn off_screen_position_is_pulled_back() {
        let g = Geom {
            pos: (3000.0, -400.0),
            size: (1000.0, 600.0),
        };
        let r = restore(g, WORK_720, DESK_720);
        assert_eq!(r.pos, (280.0, 0.0));
        let g = Geom {
            pos: (-900.0, 900.0),
            size: (1000.0, 600.0),
        };
        let r = restore(g, WORK_720, DESK_720);
        assert_eq!(r.pos, (0.0, 120.0));
    }

    #[test]
    fn oversized_saved_window_shrinks_to_the_work_area() {
        let g = Geom {
            pos: (0.0, 0.0),
            size: (2500.0, 1400.0),
        };
        assert_eq!(restore(g, WORK_720, DESK_720).size, (1280.0, 680.0));
    }

    #[test]
    fn a_second_monitor_position_stays_when_visible() {
        let desk = [-1920.0, 0.0, 1280.0, 1080.0];
        let g = Geom {
            pos: (-1500.0, 100.0),
            size: (1000.0, 600.0),
        };
        assert_eq!(restore(g, WORK_720, desk).pos, (-1500.0, 100.0));
    }

    #[test]
    fn file_text_round_trips_and_rejects_junk() {
        let g = Geom {
            pos: (-20.0, 30.0),
            size: (1100.0, 700.0),
        };
        assert_eq!(parse(&format(&g)), Some(g));
        assert_eq!(parse("1 2 3"), None);
        assert_eq!(parse("a b c d"), None);
        assert_eq!(parse("0 0 10 10"), None);
    }
}
