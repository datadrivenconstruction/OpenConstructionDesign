// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Direction aids of drawing and dragging: orthogonal lock and angle steps, measured against the
//! project axes and against the walls a segment belongs to (a turned building has its own axes).
//!
//! Who wins when aids compete, best first:
//! The default is a pull, not a lock: right-angle axes pull hardest (`AXIS_TOL_DEG`), steps of
//! the configured angle (15 degrees) pull less, and a point of an object wins over both only
//! where the cursor really is on it. The strict lock (status bar) projects everything.
//! 1. a typed angle (`<45`) or a typed length on the held direction;
//! 2. an object snap on a point (end, middle, crossing, centre, foot, tangent): the point is the
//!    point, the direction follows it;
//! 3. a guide the user can see (extension, parallel, angle step, alignment): it is a direction
//!    of its own, so the orthogonal lock lets it through;
//! 4. the orthogonal lock: every other answer (grid, nearest-on-line, free) is projected on the
//!    held axis. A dragged grip keeps to its ray but stops on the line or the grid step under the
//!    cursor (`settle`). Shift held frees the lock and the pull; Alt frees every snap.

use crate::snap::{Snap, SnapKind, SnapWall};
use ddc_geom::{v2, V2};
use std::f64::consts::FRAC_PI_2;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Angle steps the setting offers, degrees; 0: right angles only.
pub const STEPS: [f32; 5] = [0.0, 15.0, 30.0, 45.0, 90.0];
pub const STEP_DEFAULT: f32 = 15.0;
/// A wall whose axis passes this close to the start point is one the segment belongs to, m.
pub const JOIN_M: f64 = 0.3;
/// The wall's own direction wins over the others up to this much worse an angle, degrees.
pub const OWN_BONUS_DEG: f64 = 20.0;
/// A held axis stays until another one is this much nearer to the cursor direction, degrees.
pub const HOLD_DEG: f64 = 4.0;
/// A step snap captures within this angle (and within the capture radius across), degrees.
pub const STEP_TOL_DEG: f64 = 5.0;
/// The pull of a right-angle axis is the strongest: wider than a step's, and wider across.
pub const AXIS_TOL_DEG: f64 = 10.0;
const MAX_BASES: usize = 4;

static ORTHO: AtomicBool = AtomicBool::new(false);
// 15.0f32
static STEP_BITS: AtomicU32 = AtomicU32::new(0x4170_0000);

/// The step in degrees the setting accepts: finite, 0 (off) or 1..=90 in halves.
pub fn clamp_step(s: f32) -> f32 {
    if !s.is_finite() {
        return STEP_DEFAULT;
    }
    if s < 1.0 {
        return 0.0;
    }
    ((s.min(90.0)) * 2.0).round() / 2.0
}

/// Applied from the user preferences (`Prefs::apply`).
pub fn set_prefs(ortho: bool, step: f32) {
    ORTHO.store(ortho, Ordering::Relaxed);
    STEP_BITS.store(clamp_step(step).to_bits(), Ordering::Relaxed);
}

/// The strict orthogonal lock the user last chose (kept between sessions).
pub fn ortho_pref() -> bool {
    ORTHO.load(Ordering::Relaxed)
}

/// The step setting, degrees (0: right angles only).
pub fn step_deg() -> f64 {
    f64::from(f32::from_bits(STEP_BITS.load(Ordering::Relaxed)))
}

/// The step the pull works with: the setting, or the right angles when it is off.
pub fn effective_step() -> f64 {
    let s = step_deg();
    if s >= 1.0 {
        s
    } else {
        90.0
    }
}

fn dir_of(a: f64) -> V2 {
    v2(a.cos(), a.sin())
}

fn angle_of(v: V2) -> f64 {
    v.y.atan2(v.x)
}

/// Smallest angle between two directions, radians in 0..=pi.
fn between(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(std::f64::consts::TAU);
    d.min(std::f64::consts::TAU - d)
}

/// `base` turned by `k` right angles, exact on the axes.
fn quarter(base: f64, k: usize) -> V2 {
    let mut u = if base == 0.0 {
        v2(1.0, 0.0)
    } else {
        dir_of(base)
    };
    for _ in 0..k % 4 {
        u = v2(-u.y, u.x);
    }
    u
}

fn push_base(out: &mut Vec<f64>, a: f64) {
    let a = a.rem_euclid(FRAC_PI_2);
    let same = |b: f64| between(a * 4.0, b * 4.0) < 0.1_f64.to_radians() * 4.0;
    if out.len() < MAX_BASES && !same(0.0) && !out.iter().any(|&b| same(b)) {
        out.push(a);
    }
}

/// The turned frames a segment starting at `from` lies in: the direction of the last segment of
/// the chain and of every wall the start point sits on (angles in 0..pi/2, the project axes not
/// among them). Anchored on the start, so the choice does not change while the cursor moves.
pub fn frames(from: V2, chain: &[V2], walls: &[SnapWall]) -> Vec<f64> {
    let mut out = vec![];
    if let [.., a, b] = chain {
        if (*b - *a).len() > 1e-6 {
            push_base(&mut out, angle_of(*b - *a));
        }
    }
    for w in walls {
        let d = w.b - w.a;
        if d.len() > 1e-6
            && (crate::snap::closest_on_segment(from, w.a, w.b).0 - from).len() <= JOIN_M
        {
            push_base(&mut out, angle_of(d));
        }
    }
    out
}

/// The axis (unit vector) nearest to the direction of `v` among the project axes, the `bases`
/// turned by right angles, and `own` (a segment's own direction, favoured by `OWN_BONUS_DEG`).
/// `held` keeps its axis until another is `HOLD_DEG` nearer. None for no direction yet.
pub fn nearest_axis(v: V2, bases: &[f64], own: Option<f64>, held: Option<V2>) -> Option<V2> {
    if !(v.len() > 1e-9 && v.x.is_finite() && v.y.is_finite()) {
        return held;
    }
    let a = angle_of(v);
    let score = |d: V2, is_own: bool| {
        between(a, angle_of(d)).to_degrees() - if is_own { OWN_BONUS_DEG } else { 0.0 }
    };
    let mut best: Option<(f64, V2)> = None;
    let all = std::iter::once((0.0, false))
        .chain(bases.iter().map(|&b| (b, false)))
        .chain(own.map(|b| (b, true)));
    for (b, is_own) in all {
        for k in 0..4 {
            let d = quarter(b, k);
            let s = score(d, is_own);
            if best.is_none_or(|(bs, _)| s < bs) {
                best = Some((s, d));
            }
        }
    }
    let (bs, bd) = best?;
    if let Some(h) = held.filter(|h| (h.len() - 1.0).abs() < 1e-6) {
        let is_own =
            own.is_some_and(|o| between((angle_of(h) - o).rem_euclid(FRAC_PI_2) * 4.0, 0.0) < 1e-6);
        if score(h, is_own) <= bs + HOLD_DEG {
            return Some(h);
        }
    }
    Some(bd)
}

/// True for the answers the orthogonal lock leaves alone: the point is where an object is
/// (rank 0..=2) or the answer is a guide that carries its own direction.
pub fn binding(k: SnapKind) -> bool {
    matches!(
        k,
        SnapKind::Endpoint
            | SnapKind::Midpoint
            | SnapKind::Intersection
            | SnapKind::Quadrant
            | SnapKind::Center
            | SnapKind::Param
            | SnapKind::Perpendicular
            | SnapKind::Tangent
            | SnapKind::AlignXY
            | SnapKind::Tracking(_)
            | SnapKind::AlignX
            | SnapKind::AlignY
            | SnapKind::Angle(_)
            | SnapKind::Extension
            | SnapKind::Parallel
    )
}

/// Answers that are the nearest point of a line: on an orthogonal axis they would be projected
/// off their line, so the lock leaves them out and the axis stands.
pub fn on_line(k: SnapKind) -> bool {
    matches!(
        k,
        SnapKind::WallAxis
            | SnapKind::WallFace
            | SnapKind::Nearest
            | SnapKind::GridAxis
            | SnapKind::RefPlane
            | SnapKind::WorkPlane
    )
}

/// `p` moved onto the line through `from` along `axis`.
pub fn project(from: V2, axis: V2, p: V2) -> V2 {
    from + axis * (p - from).dot(axis)
}

/// Where the locked axis crosses the alignment guide through `p`; None for a guide without a
/// crossing or of a shape not known from its point.
pub fn guide_cross(from: V2, axis: V2, kind: SnapKind, p: V2) -> Option<V2> {
    let t = match kind {
        SnapKind::AlignX if axis.x.abs() > 1e-9 => (p.x - from.x) / axis.x,
        SnapKind::AlignY if axis.y.abs() > 1e-9 => (p.y - from.y) / axis.y,
        _ => return None,
    };
    Some(from + axis * t)
}

/// What a drag holds between two moves: the axis of the lock and the ray of the step pull.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Aim {
    pub axis: Option<V2>,
    pub step: Option<Held>,
}

/// The segments of `segs` that pass within `JOIN_M` of `from`: the walls a segment from there belongs to.
pub fn joined(from: V2, segs: impl Iterator<Item = (V2, V2)>) -> Vec<SnapWall> {
    segs.filter(|&(a, b)| (crate::snap::closest_on_segment(from, a, b).0 - from).len() <= JOIN_M)
        .map(|(a, b)| SnapWall {
            a,
            b,
            half: 0.0,
            mid: 0.0,
        })
        .collect()
}

/// A held step ray: its direction (radians) and the tolerance it was taken with (degrees).
pub type Held = (f64, f64);
/// A held ray stays while it is within its tolerance plus this fraction, and no more than this
/// fraction of the tolerance worse than the best.
pub const HOLD_FRAC: f64 = 0.25;

fn right_angle(t: f64) -> bool {
    let q = t / FRAC_PI_2;
    (q - q.round()).abs() < 1e-9
}

/// The step pull: the ray from `from` that lies at a multiple of `step_deg` from one of the
/// frames (the project axes and `bases`) nearest to the cursor, always one: the zones of the
/// steps touch, so no direction is left crooked. Right-angle rays pull from further away
/// (`AXIS_TOL_DEG` or half a step, whichever is wider) and so win where the zones overlap. A
/// `held` ray stays until another is clearly nearer, so the answer does not flicker on the edge
/// between two steps. `grid` rounds the length within `r`. Returns the point and the ray held.
pub fn step_candidate(
    from: V2,
    cursor: V2,
    bases: &[f64],
    step_deg: f64,
    r: f64,
    grid: f64,
    held: Option<Held>,
) -> Option<(Snap, Held)> {
    let v = cursor - from;
    let l = v.len();
    if !(step_deg >= 1.0 && l > 1e-9 && v.x.is_finite() && v.y.is_finite()) {
        return None;
    }
    let step = step_deg.to_radians();
    let a = angle_of(v);
    // (step ray, score, direction, tolerance): a right angle in reach beats any other step
    let mut best: Option<(bool, f64, f64, f64)> = None;
    for b in std::iter::once(0.0).chain(bases.iter().copied()) {
        for unit in [FRAC_PI_2, step] {
            let target = b + ((a - b) / unit).round() * unit;
            let dev = between(a, target).to_degrees();
            let skew = !right_angle(target - b);
            // a fine step keeps its own rays next to the axis within reach
            let axis_tol = AXIS_TOL_DEG.min(step_deg * 2.0 / 3.0).max(step_deg / 2.0);
            let tol = if skew { step_deg / 2.0 } else { axis_tol };
            let score = dev / tol;
            if score <= 1.0 + 1e-9 && best.is_none_or(|(k, s, ..)| (skew, score) < (k, s)) {
                best = Some((skew, score, target, tol));
            }
        }
    }
    let (skew, score, mut t, mut tol) = best?;
    if let Some((ht, htol)) = held {
        let hs = between(a, ht).to_degrees() / htol;
        // a held step gives way to a right angle that came into reach
        let held_skew = std::iter::once(0.0).chain(bases.iter().copied()).all(|b| !right_angle(ht - b));
        if (skew || !held_skew) && hs <= 1.0 + HOLD_FRAC && hs <= score + HOLD_FRAC {
            (t, tol) = (ht, htol);
        }
    }
    // exact on the project axes: cos/sin of a right angle leave ~1e-16 off the axis
    let u = if (t / FRAC_PI_2 - (t / FRAC_PI_2).round()).abs() < 1e-12 {
        quarter(0.0, (t / FRAC_PI_2).round().rem_euclid(4.0) as usize)
    } else {
        dir_of(t)
    };
    let mut along = v.dot(u);
    // the length along the ray goes to the grid step when there is a grid
    if grid > 0.0 {
        let q = (along / grid).round() * grid;
        if (q - along).abs() <= r && q > 1e-9 {
            along = q;
        }
    }
    (along > 1e-9).then(|| {
        let deg = (t.to_degrees().round() as i32).rem_euclid(360);
        (
            Snap {
                p: from + u * along,
                kind: SnapKind::Angle(deg),
            },
            (t, tol),
        )
    })
}

/// A segment's own direction pulls within `OWN_NEAR_DEG`, or within `OWN_PULL_DEG` and 3 r across.
pub const OWN_PULL_DEG: f64 = 30.0;
pub const OWN_NEAR_DEG: f64 = 5.0;

/// Where a dragged end (or a moved wall) goes under the direction aids, measured from the fixed
/// point `from`: `strict` projects on the nearest axis (the lock); otherwise the element's `own`
/// direction pulls first (an end pulled a few millimetres across keeps its wall's direction), then
/// the steps of the frames, gap free. Returns the point, the axis it rides on and the step ray
/// held (pass it back on the next move); None only for a point on `from` itself.
#[allow(clippy::too_many_arguments)]
pub fn pull(
    from: V2,
    to: V2,
    bases: &[f64],
    own: Option<f64>,
    held: Option<V2>,
    held_step: Option<Held>,
    strict: bool,
    step_deg: f64,
    r: f64,
) -> Option<(V2, Option<V2>, Option<Held>)> {
    let v = to - from;
    let l = v.len();
    if !(l > 1e-9 && v.x.is_finite() && v.y.is_finite()) {
        return None;
    }
    if strict {
        let ax = nearest_axis(v, bases, own, held)?;
        return Some((project(from, ax, to), Some(ax), None));
    }
    if let Some(o) = own {
        let u = dir_of(o);
        for d in [u, v2(-u.x, -u.y)] {
            let dev = between(angle_of(v), angle_of(d));
            if dev.to_degrees() <= OWN_PULL_DEG
                && (dev.to_degrees() <= OWN_NEAR_DEG || l * dev.sin() <= 3.0 * r)
            {
                return Some((project(from, d, to), Some(d), None));
            }
        }
    }
    let mut all = bases.to_vec();
    all.extend(own);
    let step = if step_deg >= 1.0 { step_deg } else { 90.0 };
    let (s, h) = step_candidate(from, to, &all, step, r, 0.0, held_step)?;
    let d = s.p - from;
    Some((s.p, Some(d * (1.0 / d.len())), Some(h)))
}

/// A line this close to the ray's own direction has no usable crossing with it (sine).
const CROSS_MIN: f64 = 0.17;

/// The point `p` of a pull from `from`, moved along its own ray to what lies under the cursor:
/// the crossing with one of `lines` (point, direction) within twice `reach`, else the `grid`
/// step within `reach`. On a ray parallel to a project axis the steps are those of the plan's
/// grid, on a turned one they count from `from`. The direction never changes.
pub fn settle(from: V2, p: V2, lines: &[(V2, V2)], grid: f64, reach: f64) -> V2 {
    let v = p - from;
    let l = v.len();
    if !(l > 1e-9) {
        return p;
    }
    let u = v * (1.0 / l);
    let crossing = lines
        .iter()
        .filter_map(|&(q, d)| {
            let c = u.cross(d);
            let t = (q - from).cross(d) / c;
            (c.abs() > CROSS_MIN * d.len() && t > 1e-6 && (t - l).abs() <= 2.0 * reach).then_some(t)
        })
        .min_by(|a, b| (a - l).abs().total_cmp(&(b - l).abs()));
    let step = || {
        let near = |x: f64| (x / grid).round() * grid;
        let t = if u.y.abs() < 1e-12 {
            (near(p.x) - from.x) * u.x
        } else if u.x.abs() < 1e-12 {
            (near(p.y) - from.y) * u.y
        } else {
            near(l)
        };
        (t > 1e-6 && (t - l).abs() <= reach).then_some(t)
    };
    match crossing.or_else(|| if grid > 0.0 { step() } else { None }) {
        Some(t) => from + u * t,
        None => p,
    }
}

/// Direction of `axis` as text for the cursor: degrees from the project's X axis, 0..360.
pub fn axis_degrees(axis: V2) -> f64 {
    angle_of(axis).to_degrees().rem_euclid(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deg(d: f64) -> V2 {
        dir_of(d.to_radians())
    }

    #[test]
    fn axes_of_the_project_and_of_a_turned_frame() {
        // a building turned by 17 degrees
        let b = 17.0_f64.to_radians();
        let v = deg(19.0) * 5.0;
        let a = nearest_axis(v, &[b], None, None).unwrap();
        assert!((axis_degrees(a) - 17.0).abs() < 1e-9, "{a:?}");
        let v = deg(105.0) * 5.0;
        let a = nearest_axis(v, &[b], None, None).unwrap();
        assert!((axis_degrees(a) - 107.0).abs() < 1e-9, "{a:?}");
        // without the frame the project axis answers
        let a = nearest_axis(deg(19.0) * 5.0, &[], None, None).unwrap();
        assert_eq!(a, v2(1.0, 0.0));
    }

    #[test]
    fn the_held_axis_does_not_flicker_between_two_frames() {
        // frames 0 and 17 degrees: the cursor at 8.5 is equally near both
        let b = 17.0_f64.to_radians();
        let first = nearest_axis(deg(8.0) * 3.0, &[b], None, None).unwrap();
        let mut held = Some(first);
        let mut changes = 0;
        for i in 0..200 {
            // the cursor wobbles around the middle between the frames
            let d = 8.5 + 1.5 * (f64::from(i) * 0.7).sin();
            let a = nearest_axis(deg(d) * 3.0, &[b], None, held);
            if a != held {
                changes += 1;
            }
            held = a;
        }
        assert_eq!(changes, 0, "held axis {held:?}");
    }

    #[test]
    fn own_direction_wins_over_the_project_axes() {
        // a wall turned by 10 degrees; the cursor is 20 from its axis, 10 from the project axis
        let own = 10.0_f64.to_radians();
        let v = deg(30.0) * 4.0;
        assert_eq!(nearest_axis(v, &[], None, None), Some(v2(1.0, 0.0)));
        let a = nearest_axis(v, &[], Some(own), None).unwrap();
        assert!((axis_degrees(a) - 10.0).abs() < 1e-9, "{a:?}");
    }

    #[test]
    fn step_pull_follows_the_configured_step_and_the_frame() {
        let from = v2(1.0, 1.0);
        let r = 0.2;
        let pull = |cur: V2, bases: &[f64], step: f64| {
            step_candidate(from, cur, bases, step, r, 0.0, None)
        };
        // 15 degree steps from the project axes
        let (s, _) = pull(from + deg(31.0) * 4.0, &[], 15.0).unwrap();
        assert_eq!(s.kind, SnapKind::Angle(30));
        assert!(((s.p - from).len() - (deg(31.0) * 4.0).dot(deg(30.0))).abs() < 1e-9);
        // 37 degrees is not left crooked: the nearest step is 30
        assert_eq!(
            pull(from + deg(37.0) * 4.0, &[], 15.0).unwrap().0.kind,
            SnapKind::Angle(30)
        );
        // an axis pulls from 8 degrees where a step is 7 away
        let (s, _) = pull(from + deg(8.0), &[], 15.0).unwrap();
        assert_eq!((s.kind, s.p.y), (SnapKind::Angle(0), from.y));
        // 45 steps of a frame turned by 17: 62 degrees
        let b = 17.0_f64.to_radians();
        let (s, _) = pull(from + deg(63.0) * 4.0, &[b], 45.0).unwrap();
        assert_eq!(s.kind, SnapKind::Angle(62));
        // a step of 0 is the caller's: nothing here
        assert!(pull(from + deg(1.0) * 4.0, &[], 0.0).is_none());
        // exact on a project axis
        let (s, _) = pull(from + v2(5.0, 0.01), &[], 90.0).unwrap();
        assert_eq!(s.p, v2(6.0, 1.0));
    }

    #[test]
    fn a_five_degree_step_keeps_its_rays_next_to_the_axis() {
        let from = v2(0.0, 0.0);
        for (at, want) in [(1.0, 0), (4.9, 5), (10.0, 10)] {
            let (s, _) = step_candidate(from, deg(at) * 4.0, &[], 5.0, 0.1, 0.0, None).unwrap();
            assert_eq!(s.kind, SnapKind::Angle(want), "{at}");
        }
        assert!(step_candidate(from, deg(5.0) * 4.0, &[], 0.0, 0.1, 0.0, None).is_none());
    }

    #[test]
    fn a_locked_axis_meets_a_guide_where_they_cross() {
        let (from, ax) = (v2(1.0, 1.0), deg(30.0));
        let q = guide_cross(from, ax, SnapKind::AlignX, v2(3.0, 9.0)).unwrap();
        assert!((q.x - 3.0).abs() < 1e-9 && ((q - from).y - 2.0 * 30f64.to_radians().tan()).abs() < 1e-9, "{q:?}");
        assert!(guide_cross(from, v2(1.0, 0.0), SnapKind::AlignY, v2(9.0, 3.0)).is_none());
    }

    #[test]
    fn no_direction_is_left_between_the_steps() {
        let from = v2(0.0, 0.0);
        for step in [15.0, 30.0, 45.0, 90.0] {
            for tenth in 0..3600 {
                let a = f64::from(tenth) / 10.0;
                let (s, _) = step_candidate(from, deg(a) * 3.0, &[], step, 0.1, 0.0, None).unwrap();
                let got = (s.p.y.atan2(s.p.x).to_degrees() - a + 540.0).rem_euclid(360.0) - 180.0;
                assert!(
                    got.abs() <= step.max(2.0 * AXIS_TOL_DEG) / 2.0 + 1e-9,
                    "step {step}: {a} went {got} off"
                );
                // the answer is a multiple of the step
                let on = s.p.y.atan2(s.p.x).to_degrees().rem_euclid(step);
                assert!(
                    on < 1e-6 || step - on < 1e-6,
                    "step {step}: {a} landed at {on}"
                );
            }
        }
    }

    #[test]
    fn a_held_step_does_not_flicker_on_the_edge_between_two() {
        let from = v2(0.0, 0.0);
        // 15 degree steps: the edge between 30 and 45 lies at 37.5
        let mut held = None;
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..200 {
            let a = 37.5 + 0.8 * (f64::from(i) * 0.9).sin();
            let (s, h) = step_candidate(from, deg(a) * 3.0, &[], 15.0, 0.1, 0.0, held).unwrap();
            held = Some(h);
            seen.insert(s.kind == SnapKind::Angle(30));
        }
        assert_eq!(seen.len(), 1, "one ray for the whole shake");
    }

    #[test]
    fn a_pulled_point_settles_on_the_line_or_the_grid_along_its_own_ray() {
        let from = v2(0.0, 0.0);
        // a line across the ray at x = 5.03, the point 4 cm short of it
        let p = settle(from, v2(4.99, 0.0), &[(v2(5.03, 1.0), v2(0.0, 1.0))], 0.1, 0.05);
        assert!((p - v2(5.03, 0.0)).len() < 1e-12, "{p:?}");
        // too far for the line: the grid step
        let p = settle(from, v2(4.78, 0.0), &[(v2(5.03, 1.0), v2(0.0, 1.0))], 0.1, 0.05);
        assert!((p - v2(4.8, 0.0)).len() < 1e-12, "{p:?}");
        // a line almost along the ray has no crossing to go to; without a grid the point stays
        let q = v2(4.99, 0.0);
        assert_eq!(settle(from, q, &[(v2(5.0, 0.0), deg(3.0))], 0.0, 0.05), q);
        // an axis ray counts from the plan's grid, a turned one from its start
        let p = settle(v2(0.03, 0.0), v2(4.78, 0.0), &[], 0.1, 0.05);
        assert!((p.x - 4.8).abs() < 1e-12, "{p:?}");
        let p = settle(from, deg(23.0) * 4.78, &[], 0.1, 0.05);
        assert!((p - deg(23.0) * 4.8).len() < 1e-12, "{p:?}");
    }

    #[test]
    fn a_dragged_end_keeps_its_walls_direction() {
        // a wall turned by 23 degrees, fixed end at the origin, grip at 6 m
        let own = 23.0_f64.to_radians();
        let from = v2(0.0, 0.0);
        let r = 0.1;
        // the cursor wanders 3 cm across the axis: the end stays on the axis
        let to = deg(23.0) * 6.2 + deg(113.0) * 0.03;
        let (p, ax, _) = pull(from, to, &[], Some(own), None, None, false, 15.0, r).unwrap();
        assert!(((p - from).len() - 6.2).abs() < 1e-3);
        assert!(
            (axis_degrees(ax.unwrap()) - 23.0).abs() < 1e-9
                || (axis_degrees(ax.unwrap()) - 203.0).abs() < 1e-9
        );
        assert!(
            p.cross(deg(23.0)).abs() < 1e-9,
            "on the wall's line, not rotated by millimetres"
        );
        // pulled 37 degrees away and far: it leaves the own direction and takes the 15 step
        let (p, ..) = pull(
            from,
            deg(60.0) * 6.0,
            &[],
            Some(own),
            None,
            None,
            false,
            15.0,
            r,
        )
        .unwrap();
        assert!((p.y.atan2(p.x).to_degrees() - 60.0).abs() < 1e-9, "{p:?}");
        // between the aids it still lands on a step: 48 degrees goes to 45
        let (p, ..) = pull(
            from,
            deg(48.0) * 6.0,
            &[],
            Some(own),
            None,
            None,
            false,
            15.0,
            r,
        )
        .unwrap();
        assert!((p.y.atan2(p.x).to_degrees() - 45.0).abs() < 1e-9, "{p:?}");
        // the strict lock always projects: 48 degrees goes to the nearest axis, the wall own 23 favoured
        let (p, ax, _) = pull(
            from,
            deg(48.0) * 6.0,
            &[],
            Some(own),
            None,
            None,
            true,
            15.0,
            r,
        )
        .unwrap();
        assert!(
            ax.is_some() && (p.len() - 6.0 * (48.0_f64 - 23.0).to_radians().cos()).abs() < 1e-9,
            "{p:?}"
        );
    }

    #[test]
    fn frames_come_from_the_start_point_not_the_cursor() {
        let w = |a: (f64, f64), b: (f64, f64)| SnapWall {
            a: v2(a.0, a.1),
            b: v2(b.0, b.1),
            half: 0.1,
            mid: 0.0,
        };
        let turned = w((0.0, 0.0), (10.0 * 0.3_f64.cos(), 10.0 * 0.3_f64.sin()));
        let far = w((50.0, 50.0), (60.0, 51.0));
        let f = frames(v2(0.0, 0.0), &[], &[turned, far]);
        assert_eq!(f.len(), 1);
        assert!((f[0] - 0.3).abs() < 1e-9);
        // the chain's last segment and the wall are the same frame: one entry
        let f = frames(v2(5.0, 0.0), &[v2(0.0, 0.0), v2(5.0, 0.0)], &[]);
        assert!(f.is_empty(), "a project-axis segment adds nothing");
        assert_eq!(
            frames(v2(0.0, 0.0), &[v2(0.0, 0.0), v2(2.0, 1.0)], &[]).len(),
            1
        );
    }

    #[test]
    fn object_points_and_guides_are_not_projected() {
        assert!(
            binding(SnapKind::Endpoint)
                && binding(SnapKind::Extension)
                && binding(SnapKind::Parallel)
        );
        assert!(
            !binding(SnapKind::Grid) && !binding(SnapKind::Free) && !binding(SnapKind::WallAxis)
        );
    }

    #[test]
    fn step_setting_is_clamped() {
        assert_eq!(clamp_step(f32::NAN), STEP_DEFAULT);
        assert_eq!(clamp_step(0.4), 0.0);
        assert_eq!(clamp_step(200.0), 90.0);
        assert_eq!(clamp_step(22.3), 22.5);
    }
}
