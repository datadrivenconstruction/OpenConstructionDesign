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
//!    held axis. Shift held frees the lock and the pull; Alt frees every snap.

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
    let mut u = if base == 0.0 { v2(1.0, 0.0) } else { dir_of(base) };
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
        if d.len() > 1e-6 && (crate::snap::closest_on_segment(from, w.a, w.b).0 - from).len() <= JOIN_M {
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
    let score = |d: V2, is_own: bool| between(a, angle_of(d)).to_degrees() - if is_own { OWN_BONUS_DEG } else { 0.0 };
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
        let is_own = own.is_some_and(|o| between((angle_of(h) - o).rem_euclid(FRAC_PI_2) * 4.0, 0.0) < 1e-6);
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

/// The step snap: the point on the ray from `from` that lies at a multiple of `step_deg` from
/// one of the frames (the project axes and `bases`), when the cursor is within `STEP_TOL_DEG`
/// of it and within `r` across it (right-angle rays: `AXIS_TOL_DEG` and `2 r`, the strongest pull).
/// The ray nearest to the cursor in units of its pull wins; `grid` rounds the length.
pub fn step_candidate(from: V2, cursor: V2, bases: &[f64], step_deg: f64, r: f64, grid: f64) -> Option<Snap> {
    let v = cursor - from;
    let l = v.len();
    if !(step_deg >= 1.0 && l > 1e-9 && r > 0.0 && v.x.is_finite() && v.y.is_finite()) {
        return None;
    }
    let step = step_deg.to_radians();
    let a = angle_of(v);
    let mut best: Option<(f64, f64)> = None;
    for b in std::iter::once(0.0).chain(bases.iter().copied()) {
        let k = ((a - b) / step).round();
        let target = b + k * step;
        let dev = between(a, target);
        let right = ((target - b) / FRAC_PI_2 - ((target - b) / FRAC_PI_2).round()).abs() < 1e-9;
        let (tol, across) = if right { (AXIS_TOL_DEG, 2.0 * r) } else { (STEP_TOL_DEG, r) };
        // the pull is scored by its tolerance: an axis wins against a step it overlaps
        let score = dev / tol.to_radians();
        if dev.to_degrees() <= tol && l * dev.sin() <= across && best.is_none_or(|(d, _)| score < d) {
            best = Some((score, target));
        }
    }
    let (_, t) = best?;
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
    (along > 1e-9).then(|| Snap {
        p: from + u * along,
        kind: SnapKind::Angle((t.to_degrees().round() as i32).rem_euclid(360)),
    })
}

/// A segment's own direction pulls within this angle (and within 3 r across, or `OWN_NEAR_DEG`).
pub const OWN_PULL_DEG: f64 = 30.0;
pub const OWN_NEAR_DEG: f64 = 5.0;

/// Where a dragged end (or a moved wall) goes under the direction aids, measured from the fixed
/// point `from`: `strict` projects on the nearest axis (the lock); otherwise the element's `own`
/// direction pulls first (an end pulled a few millimetres across keeps its wall's direction), then
/// the right angles and the steps of the frames. The axis it rides on comes with the point;
/// None: no aid applies and the caller keeps its own answer.
#[allow(clippy::too_many_arguments)]
pub fn pull(
    from: V2,
    to: V2,
    bases: &[f64],
    own: Option<f64>,
    held: Option<V2>,
    strict: bool,
    step_deg: f64,
    r: f64,
) -> Option<(V2, Option<V2>)> {
    let v = to - from;
    let l = v.len();
    if !(l > 1e-9 && v.x.is_finite() && v.y.is_finite()) {
        return None;
    }
    if strict {
        let ax = nearest_axis(v, bases, own, held)?;
        return Some((project(from, ax, to), Some(ax)));
    }
    if let Some(o) = own {
        let u = dir_of(o);
        for d in [u, v2(-u.x, -u.y)] {
            let dev = between(angle_of(v), angle_of(d));
            if dev.to_degrees() <= OWN_PULL_DEG && (dev.to_degrees() <= OWN_NEAR_DEG || l * dev.sin() <= 3.0 * r) {
                return Some((project(from, d, to), Some(d)));
            }
        }
    }
    let mut all = bases.to_vec();
    all.extend(own);
    let s = step_candidate(from, to, &all, if step_deg >= 1.0 { step_deg } else { 90.0 }, r, 0.0)?;
    let d = s.p - from;
    Some((s.p, Some(d * (1.0 / d.len()))))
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
    fn step_snap_follows_the_configured_step_and_the_frame() {
        let from = v2(1.0, 1.0);
        let r = 0.2;
        // 15 degree steps from the project axes
        let s = step_candidate(from, from + deg(31.0) * 4.0, &[], 15.0, r, 0.0).unwrap();
        assert_eq!(s.kind, SnapKind::Angle(30));
        assert!(((s.p - from).len() - (deg(31.0) * 4.0).dot(deg(30.0))).abs() < 1e-9);
        assert!(step_candidate(from, from + deg(37.0) * 4.0, &[], 15.0, r, 0.0).is_none(), "7 degrees off");
        // an axis pulls from further than a step: 8 degrees off the project axis still lands on it
        let s = step_candidate(from, from + deg(8.0) * 1.0, &[], 15.0, 0.2, 0.0).unwrap();
        assert_eq!(s.kind, SnapKind::Angle(0));
        assert_eq!(s.p.y, from.y);
        // 45 steps of a frame turned by 17: 62 degrees
        let b = 17.0_f64.to_radians();
        let s = step_candidate(from, from + deg(63.0) * 4.0, &[b], 45.0, r, 0.0).unwrap();
        assert_eq!(s.kind, SnapKind::Angle(62));
        // off, and too far across the ray
        assert!(step_candidate(from, from + deg(1.0) * 4.0, &[], 0.0, r, 0.0).is_none());
        assert!(step_candidate(from, from + deg(4.0) * 40.0, &[], 15.0, r, 0.0).is_none(), "2.8 m across");
        // exact on a project axis
        let s = step_candidate(from, from + v2(5.0, 0.01), &[], 90.0, r, 0.0).unwrap();
        assert_eq!(s.p, v2(6.0, 1.0));
    }

    #[test]
    fn a_dragged_end_keeps_its_walls_direction() {
        // a wall turned by 23 degrees, fixed end at the origin, grip at 6 m
        let own = 23.0_f64.to_radians();
        let from = v2(0.0, 0.0);
        let r = 0.1;
        // the cursor wanders 3 cm across the axis: the end stays on the axis
        let to = deg(23.0) * 6.2 + deg(113.0) * 0.03;
        let (p, ax) = pull(from, to, &[], Some(own), None, false, 15.0, r).unwrap();
        assert!(((p - from).len() - 6.2).abs() < 1e-3);
        assert!((axis_degrees(ax.unwrap()) - 23.0).abs() < 1e-9 || (axis_degrees(ax.unwrap()) - 203.0).abs() < 1e-9);
        assert!(p.cross(deg(23.0)).abs() < 1e-9, "on the wall's line, not rotated by millimetres");
        // pulled 20 degrees away and far: it leaves the own direction and takes the 15 step
        let (p, _) = pull(from, deg(60.0) * 6.0, &[], Some(own), None, false, 15.0, r).unwrap();
        assert!((p.y.atan2(p.x).to_degrees() - 60.0).abs() < 1e-9, "{p:?}");
        // far off every aid: nothing applies
        assert!(pull(from, deg(48.0) * 6.0, &[], Some(own), None, false, 15.0, r).is_none());
        // the strict lock always projects: 48 degrees goes to the nearest axis, the wall own 23 degrees favoured
        let (p, ax) = pull(from, deg(48.0) * 6.0, &[], Some(own), None, true, 15.0, r).unwrap();
        assert!(ax.is_some() && (p.len() - 6.0 * (48.0_f64 - 23.0).to_radians().cos()).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn frames_come_from_the_start_point_not_the_cursor() {
        let w = |a: (f64, f64), b: (f64, f64)| SnapWall { a: v2(a.0, a.1), b: v2(b.0, b.1), half: 0.1, mid: 0.0 };
        let turned = w((0.0, 0.0), (10.0 * 0.3_f64.cos(), 10.0 * 0.3_f64.sin()));
        let far = w((50.0, 50.0), (60.0, 51.0));
        let f = frames(v2(0.0, 0.0), &[], &[turned, far]);
        assert_eq!(f.len(), 1);
        assert!((f[0] - 0.3).abs() < 1e-9);
        // the chain's last segment and the wall are the same frame: one entry
        let f = frames(v2(5.0, 0.0), &[v2(0.0, 0.0), v2(5.0, 0.0)], &[]);
        assert!(f.is_empty(), "a project-axis segment adds nothing");
        assert_eq!(frames(v2(0.0, 0.0), &[v2(0.0, 0.0), v2(2.0, 1.0)], &[]).len(), 1);
    }

    #[test]
    fn object_points_and_guides_are_not_projected() {
        assert!(binding(SnapKind::Endpoint) && binding(SnapKind::Extension) && binding(SnapKind::Parallel));
        assert!(!binding(SnapKind::Grid) && !binding(SnapKind::Free) && !binding(SnapKind::WallAxis));
    }

    #[test]
    fn step_setting_is_clamped() {
        assert_eq!(clamp_step(f32::NAN), STEP_DEFAULT);
        assert_eq!(clamp_step(0.4), 0.0);
        assert_eq!(clamp_step(200.0), 90.0);
        assert_eq!(clamp_step(22.3), 22.5);
    }
}
