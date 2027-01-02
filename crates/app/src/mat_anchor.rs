// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Anchors of wall textures in the realistic style. A textured wall projects its pattern in a frame
//! of its own, with the origin at its start and the x axis along the wall, so a moved or turned
//! wall carries the pattern with it. Walls that continue each other in a straight line share the
//! frame of the first, so a run built in place reads as one surface. The vertical origin stays at
//! the world's zero: courses line up from storey to storey.

use ddc_render::anchor::{self, AnchorSet};
use std::collections::HashMap;

/// Ends closer than this (metres) are the same joint.
const JOINT_TOL: f64 = 1e-3;
/// Directions closer than this (cosine) are one straight line, about 0.26 degrees.
const STRAIGHT_COS: f64 = 0.99999;

/// Frame of one wall: origin xy and angle (radians).
pub type Frame = ([f64; 2], f64);

/// Frames of walls given by their end points; `None` for a zero-length wall. A wall that starts
/// where an earlier wall of the same direction ends takes that wall's frame.
pub fn frames(walls: &[([f64; 2], [f64; 2])]) -> Vec<Option<Frame>> {
    frames_from(walls, &[])
}

/// Like `frames`, with the origin of wall `i` moved `starts[i]` metres along its axis (missing
/// entries are 0): the pattern then starts where the finished face starts, not at the axis point.
pub fn frames_from(walls: &[([f64; 2], [f64; 2])], starts: &[f64]) -> Vec<Option<Frame>> {
    let dir = |w: &([f64; 2], [f64; 2])| {
        let (dx, dy) = (w.1[0] - w.0[0], w.1[1] - w.0[1]);
        let len = dx.hypot(dy);
        (len > 1e-9 && len.is_finite()).then(|| (dx / len, dy / len))
    };
    let dirs: Vec<Option<(f64, f64)>> = walls.iter().map(dir).collect();
    // wall ends by cell; twice the tolerance wide, so a joint lies in the cell or next to it
    let cell = |p: [f64; 2]| p.map(|x| (x / (2.0 * JOINT_TOL)).floor() as i64);
    let mut ends: HashMap<[i64; 2], Vec<usize>> = HashMap::new();
    for (j, w) in walls.iter().enumerate().filter(|(j, _)| dirs[*j].is_some()) {
        ends.entry(cell(w.1)).or_default().push(j);
    }
    // the first wall that ends where wall `i` starts and runs the same way
    let before: Vec<Option<usize>> = (0..walls.len())
        .map(|i| {
            let (d, c) = (dirs[i]?, cell(walls[i].0));
            let near = (-1..=1).flat_map(|x| (-1..=1).map(move |y| [c[0].saturating_add(x), c[1].saturating_add(y)]));
            near.filter_map(|k| ends.get(&k))
                .flatten()
                .copied()
                .filter(|&j| {
                    j != i
                        && dirs[j].is_some_and(|e| e.0 * d.0 + e.1 * d.1 > STRAIGHT_COS)
                        && (walls[j].1[0] - walls[i].0[0]).hypot(walls[j].1[1] - walls[i].0[1]) < JOINT_TOL
                })
                .min()
        })
        .collect();
    (0..walls.len())
        .map(|i| {
            dirs[i]?;
            // walk back to the first wall of the run; the step limit stops a malformed loop
            let mut head = i;
            for _ in 0..walls.len() {
                match before[head] {
                    Some(j) if j != i => head = j,
                    _ => break,
                }
            }
            let d = dirs[head]?;
            let k = starts.get(head).copied().filter(|k| k.is_finite()).unwrap_or(0.0);
            Some(([walls[head].0[0] + d.0 * k, walls[head].0[1] + d.1 * k], d.1.atan2(d.0)))
        })
        .collect()
}

/// Anchors for the scene. `element(i)` is the scene element number of wall `i`, `None` when it
/// has no textured faces and needs no anchor.
pub fn anchors(
    walls: &[([f64; 2], [f64; 2])],
    element: impl Fn(usize) -> Option<u32>,
) -> AnchorSet {
    anchors_from(walls, &[], element)
}

/// `anchors` with the face starts of `face_starts`.
pub fn anchors_from(
    walls: &[([f64; 2], [f64; 2])],
    starts: &[f64],
    element: impl Fn(usize) -> Option<u32>,
) -> AnchorSet {
    let items = frames_from(walls, starts)
        .into_iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let (o, a) = f?;
            let e = element(i)?;
            Some((e, [o[0] as f32, o[1] as f32, 0.0], a as f32))
        })
        .collect();
    AnchorSet { items, ..Default::default() }
}

/// Where the finished faces of each wall begin along its axis, metres from the axis start: the
/// earlier of the two outer faces, so an outside corner starts the pattern at its tip. A square
/// end, a free end or a joint that cannot be computed gives 0.
pub fn face_starts(strips: &[ddc_geom::layered::Strip], joined: &ddc_geom::layered::Joined) -> Vec<f64> {
    strips
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (Some(layers), n) = (joined.pieces.get(i), s.layers.len()) else { return 0.0 };
            let b = s.bounds();
            if n == 0 || b.len() != n + 1 || layers.len() != n {
                return 0.0;
            }
            let d = s.dir();
            let nrm = s.normal();
            let cross = |u: [f64; 2], v: [f64; 2]| u[0] * v[1] - u[1] * v[0];
            let at = |layer: usize, off: f64| -> f64 {
                let Some(Some(cap)) = layers[layer].first().map(|p| p[0]) else { return 0.0 };
                let den = cross([d.x, d.y], [cap.d.x, cap.d.y]);
                if den.abs() < 1e-9 {
                    return 0.0;
                }
                let r = [cap.p.x - s.a.x - nrm.x * off, cap.p.y - s.a.y - nrm.y * off];
                let t = cross(r, [cap.d.x, cap.d.y]) / den;
                if t.is_finite() && t.abs() <= s.length() * 0.5 { t } else { 0.0 }
            };
            at(0, b[0]).min(at(n - 1, b[n]))
        })
        .collect()
}

/// The doors and windows in the walls `at` (id, place in the list) of the active level: their two sides
/// part where the frame stands. One without a component parts with its wall, in the middle, and is
/// listed only where layers return into it. `at` ends with that middle.
fn openings(ed: &crate::editor::Editor, at: &HashMap<i64, (usize, u32, f64)>) -> Vec<anchor::Parting> {
    let lines = ed.model.level_frame_lines(ed.level).unwrap_or_default();
    let built = ed.model.level_returns(ed.level).unwrap_or_default();
    let mut out = vec![];
    for o in &ed.openings {
        let Some(&(i, element, mid)) = at.get(&o.wall) else { continue };
        let line = match lines.get(&o.id) {
            Some(y) => *y,
            None if built.contains_key(&o.id) => mid,
            None => continue,
        };
        let (w, along) = (&ed.walls[i], o.along + o.width / 2.0);
        let c = if w.bulge == 0.0 {
            w.a + (w.b - w.a) * (along / (w.b - w.a).len())
        } else {
            let Ok(ax) = ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()) else { continue };
            ax.point_at(along)
        };
        let z = (w.base_offset + o.sill + o.height / 2.0) as f32;
        out.push(anchor::Parting {
            element,
            at: ed.plan_origin.at(c.x, c.y, z).to_array(),
            half: [o.width / 2.0, o.height / 2.0].map(|v| v as f32),
            line: line as f32,
            built: built.get(&o.id).copied().unwrap_or_default(),
        });
    }
    out
}

/// Publishes the anchors of the walls of `ed` and those of `others` (the levels around it) to the
/// renderer. `slot_of(wall id)` gives the scene element of a wall.
pub fn publish<'a>(
    ed: &crate::editor::Editor,
    others: impl Iterator<Item = &'a AnchorSet>,
    slot_of: impl Fn(i64) -> Option<u32>,
) {
    let mut set = of_level(ed, slot_of);
    for o in others {
        set.items.extend(&o.items);
        set.finishes.extend(&o.finishes);
        set.arcs.extend(&o.arcs);
        set.openings.extend(&o.openings);
    }
    anchor::publish(set);
}

/// Anchors of the walls of the active level of `ed`, in the plan of the scene.
pub fn of_level(ed: &crate::editor::Editor, slot_of: impl Fn(i64) -> Option<u32>) -> AnchorSet {
    let texl = crate::mat_tex::layers(ed);
    let origin = ed.plan_origin;
    let mut stacks: std::collections::HashMap<i64, Option<[u32; 2]>> = Default::default();
    let sides: Vec<Option<[u32; 2]>> = ed
        .walls
        .iter()
        .map(|w| *stacks.entry(w.wall_type).or_insert_with(|| ed.wall_side_tags(&texl, w.wall_type)))
        .collect();
    let ends: Vec<([f64; 2], [f64; 2])> = ed
        .walls
        .iter()
        .map(|w| ([w.a.x - origin.x, w.a.y - origin.y], [w.b.x - origin.x, w.b.y - origin.y]))
        .collect();
    let strips_all = ed.strips(&ed.walls);
    let mut starts = match ddc_geom::join_tolerant::join_tolerant(&strips_all, &ed.join_prefs(), ddc_geom::Tol::default()) {
        Ok(t) => face_starts(&strips_all, &t.joined),
        Err(_) => Vec::new(),
    };
    // an arc wall keeps its axis start: its pattern runs round the arc
    for (k, w) in starts.iter_mut().zip(&ed.walls) {
        if w.bulge != 0.0 {
            *k = 0.0;
        }
    }
    let mut set = anchors_from(&ends, &starts, |i| {
        let w = &ed.walls[i];
        (sides[i].is_some() || texl.wall_textured(w.wall_type)).then(|| slot_of(w.id)).flatten()
    });
    let mut finished = HashMap::new();
    for (i, ((w, st), side)) in ed.walls.iter().zip(&strips_all).zip(&sides).enumerate() {
        let Some(t) = side else { continue };
        let Some(e) = slot_of(w.id) else { continue };
        if w.bulge != 0.0 {
            // the sides of an arc are told apart by the distance from its centre
            let Ok(ax) = ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()) else { continue };
            set.arcs.push((e, origin.at(ax.center.x, ax.center.y, 0.0).truncate().to_array(), (ax.radius * w.bulge.signum()) as f32));
        }
        let thick: f64 = st.layers.iter().map(|l| l.thickness).sum();
        let mid = st.offset0 + thick * 0.5;
        set.finishes.push((e, mid as f32, *t));
        finished.insert(w.id, (i, e, mid));
    }
    set.openings = openings(ed, &finished);
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wall_is_framed_at_its_start_along_its_direction() {
        let f = frames(&[([2.0, 1.0], [2.0, 5.0])]);
        let (o, a) = f[0].unwrap();
        assert_eq!(o, [2.0, 1.0]);
        assert!((a - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }

    #[test]
    fn a_straight_run_shares_the_frame_of_its_first_wall() {
        // listed out of order on purpose
        let w = [
            ([6.5, 0.0], [10.0, 0.0]),
            ([0.0, 0.0], [4.0, 0.0]),
            ([4.0, 0.0], [6.5, 0.0]),
        ];
        let f = frames(&w);
        for x in &f {
            assert_eq!(x.unwrap().0, [0.0, 0.0]);
        }
    }

    /// The frames by definition: every wall compared with every other.
    fn by_search(walls: &[([f64; 2], [f64; 2])]) -> Vec<Option<Frame>> {
        let dir = |w: &([f64; 2], [f64; 2])| {
            let (dx, dy) = (w.1[0] - w.0[0], w.1[1] - w.0[1]);
            let len = dx.hypot(dy);
            (len > 1e-9).then(|| (dx / len, dy / len))
        };
        let before = |i: usize| {
            let d = dir(&walls[i])?;
            (0..walls.len()).find(|&j| {
                j != i
                    && dir(&walls[j]).is_some_and(|e| e.0 * d.0 + e.1 * d.1 > STRAIGHT_COS)
                    && (walls[j].1[0] - walls[i].0[0]).hypot(walls[j].1[1] - walls[i].0[1]) < JOINT_TOL
            })
        };
        (0..walls.len())
            .map(|i| {
                dir(&walls[i])?;
                let mut head = i;
                for _ in 0..walls.len() {
                    match before(head) {
                        Some(j) if j != i => head = j,
                        _ => break,
                    }
                }
                let d = dir(&walls[head])?;
                Some((walls[head].0, d.1.atan2(d.0)))
            })
            .collect()
    }

    #[test]
    fn the_lookup_by_cell_finds_what_a_full_search_finds() {
        // joints a little off on both sides of the tolerance, negative coordinates, doubles
        let mut w = vec![];
        for k in 0..400_i32 {
            let (i, j) = (f64::from(k % 20 - 10), f64::from(k / 20 - 10));
            let off = f64::from(k % 7 - 3) * 0.4e-3;
            w.push(([i * 3.0 + off, j * 3.0], [(i + 1.0) * 3.0, j * 3.0 + off]));
            w.push(([i * 3.0, j * 3.0 - off], [i * 3.0 + off, (j + 1.0) * 3.0]));
            if k % 50 == 0 {
                w.push(([i * 3.0, j * 3.0], [(i + 1.0) * 3.0, j * 3.0]));
                w.push(([i, j], [i, j]));
            }
        }
        assert_eq!(frames(&w), by_search(&w));
    }

    #[test]
    fn corners_and_reversed_walls_start_their_own_frame() {
        let w = [
            ([0.0, 0.0], [4.0, 0.0]),
            ([4.0, 0.0], [4.0, 3.0]),
            ([8.0, 0.0], [4.0, 0.0]),
        ];
        let f = frames(&w);
        assert_eq!(f[1].unwrap().0, [4.0, 0.0]);
        assert_eq!(f[2].unwrap().0, [8.0, 0.0]);
        assert!((f[2].unwrap().1 - std::f64::consts::PI).abs() < 1e-12);
    }

    #[test]
    fn moving_a_wall_moves_its_frame_with_it() {
        let a = frames(&[([0.0, 0.0], [4.0, 0.0])])[0].unwrap();
        let b = frames(&[([10.0, 7.0], [14.0, 7.0])])[0].unwrap();
        assert_eq!((b.0[0] - a.0[0], b.0[1] - a.0[1]), (10.0, 7.0));
        assert_eq!(a.1, b.1);
    }

    #[test]
    fn degenerate_and_looped_input_does_not_hang() {
        let f = frames(&[([1.0, 1.0], [1.0, 1.0]), ([0.0, 0.0], [1.0, 0.0])]);
        assert!(f[0].is_none() && f[1].is_some());
        // two walls that each claim the other as predecessor
        let w = [([0.0, 0.0], [0.0, 0.0]), ([0.0, 0.0], [1.0, 0.0]), ([1.0, 0.0], [0.0, 0.0])];
        assert_eq!(frames(&w).len(), 3);
    }

    #[test]
    fn only_textured_walls_get_anchors() {
        let w = [([0.0, 0.0], [4.0, 0.0]), ([0.0, 5.0], [4.0, 5.0])];
        let set = anchors(&w, |i| (i == 1).then_some(anchor::ELEM_BASE + 9));
        assert_eq!(set.items.len(), 1);
        assert_eq!(set.items[0].0, anchor::ELEM_BASE + 9);
        assert_eq!(anchor::ELEM_BASE, crate::scene_ids::ARCH_BASE);
        assert_eq!(set.items[0].1, [0.0, 5.0, 0.0]);
    }
    #[test]
    fn the_frame_origin_moves_along_the_axis_by_the_face_start() {
        let w = [([0.0, 0.0], [4.0, 0.0]), ([0.0, 3.0], [0.0, 7.0])];
        let f = frames_from(&w, &[-0.15, 0.2]);
        assert_eq!(f[0].unwrap().0, [-0.15, 0.0]);
        let o = f[1].unwrap().0;
        assert!((o[0]).abs() < 1e-12 && (o[1] - 3.2).abs() < 1e-12, "{o:?}");
        // without starts nothing moves; a bad number is ignored
        assert_eq!(frames_from(&w, &[f64::NAN]), frames(&w));
    }

    #[test]
    fn a_run_takes_the_face_start_of_its_first_wall() {
        let w = [([0.0, 0.0], [4.0, 0.0]), ([4.0, 0.0], [6.0, 0.0])];
        let f = frames_from(&w, &[-0.1, 0.5]);
        assert_eq!(f[0].unwrap().0, [-0.1, 0.0]);
        assert_eq!(f[1].unwrap().0, [-0.1, 0.0]);
    }

    /// A closed rectangle of 0.3 m walls: the outside face of each wall begins 0.15 m before its
    /// axis start (the tip of the mitre), measured on the real join.
    #[test]
    fn an_outside_corner_starts_the_pattern_at_the_tip() {
        use ddc_geom::layered::{join_with, Layer, Strip};
        use ddc_geom::{Tol, V2};
        let strip = |a: (f64, f64), b: (f64, f64)| Strip {
            a: V2 { x: a.0, y: a.1 },
            b: V2 { x: b.0, y: b.1 },
            layers: vec![Layer::new(0.3)],
            offset0: -0.15,
            base: 0.0,
            height: 3.0,
        };
        let strips = [
            strip((0.0, 0.0), (6.0, 0.0)),
            strip((6.0, 0.0), (6.0, 5.0)),
            strip((6.0, 5.0), (0.0, 5.0)),
            strip((0.0, 5.0), (0.0, 0.0)),
        ];
        let j = join_with(&strips, &[], Tol::default()).unwrap();
        let st = face_starts(&strips, &j);
        for (i, k) in st.iter().enumerate() {
            assert!((k + 0.15).abs() < 1e-6, "wall {i}: {k}");
        }
        // an unjoined wall starts at its axis point
        let one = [strip((0.0, 0.0), (6.0, 0.0))];
        let j = join_with(&one, &[], Tol::default()).unwrap();
        assert_eq!(face_starts(&one, &j), vec![0.0]);
    }
}
