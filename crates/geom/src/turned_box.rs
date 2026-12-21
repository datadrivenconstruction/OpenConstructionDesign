// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A frame turned about its middle (a tag whose text runs along its element or upright): the
//! turned corners and the point of the frame border a leader leaves from.

use crate::{v2, V2};

/// `q` turned counter-clockwise by `angle` (rad) about `c`.
pub fn turn(c: V2, angle: f64, q: V2) -> V2 {
    let (s, co) = angle.sin_cos();
    let d = q - c;
    c + v2(d.x * co - d.y * s, d.x * s + d.y * co)
}

/// Corners of the box of half sizes (`hw`, `hh`) about `c`, turned by `angle`.
pub fn corners(c: V2, hw: f64, hh: f64, angle: f64) -> [V2; 4] {
    [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(x, y)| turn(c, angle, c + v2(x, y)))
}

/// The point of the turned box's border nearest to `aim`: where a leader to `aim` leaves the
/// frame. `aim` inside the box gives `aim` itself.
pub fn border_toward(c: V2, hw: f64, hh: f64, angle: f64, aim: V2) -> V2 {
    let (sn, cs) = angle.sin_cos();
    let (bx, by) = (hw * cs.abs() + hh * sn.abs(), hw * sn.abs() + hh * cs.abs());
    v2(aim.x.clamp(c.x - bx, c.x + bx), aim.y.clamp(c.y - by, c.y + by))
}

/// `q` in the box's own axes (x along the text, y across), origin at the middle.
pub fn local(c: V2, angle: f64, q: V2) -> V2 {
    turn(c, -angle, q) - c
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANGLES: [f64; 5] = [0.0, 0.5235987755982988, 1.0471975511965976, std::f64::consts::FRAC_PI_2, -0.7];

    #[test]
    fn the_corners_keep_the_size_of_the_box_at_any_angle() {
        let c = v2(3.0, -2.0);
        for a in ANGLES {
            let k = corners(c, 2.0, 0.5, a);
            assert!(((k[1] - k[0]).len() - 4.0).abs() < 1e-9 && ((k[2] - k[1]).len() - 1.0).abs() < 1e-9, "{a}");
            let mid = (k[0] + k[2]) * 0.5;
            assert!((mid - c).len() < 1e-9);
        }
    }

    #[test]
    fn a_leader_leaves_a_turned_frame_on_its_border_not_on_the_box_around_it() {
        let c = v2(0.0, 0.0);
        for a in ANGLES {
            for aim in [v2(5.0, 3.0), v2(-4.0, 1.0), v2(0.5, -6.0), v2(-3.0, -3.0)] {
                let p = border_toward(c, 2.0, 0.5, a, aim);
                let l = local(c, a, p);
                assert!(l.x.abs() <= 2.0 + 1e-9 && l.y.abs() <= 0.5 + 1e-9, "inside the frame");
                assert!(((l.x.abs() / 2.0).max(l.y.abs() / 0.5) - 1.0).abs() < 1e-9, "on the border, angle {a}, aim {aim:?}");
            }
        }
    }

    #[test]
    fn an_aim_inside_the_frame_is_not_moved() {
        let aim = v2(0.3, 0.1);
        assert!((border_toward(v2(0.0, 0.0), 2.0, 0.5, 0.4, aim) - aim).len() < 1e-9);
    }
}
