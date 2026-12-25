// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall joins of a level where some joints cannot be built: walls drawn over each other, a stub
//! shorter than its corner. Only the faulty end (or the faulty wall) is left out with a square end;
//! every other joint of the level is solved as if it were not there. Quantities, export and the 3D
//! view solve through here, so they show the same joints.

use crate::arc::{arc_walls, arc_walls_all, remap, Walls};
use crate::grid::Bbox;
use crate::layered::{
    join_all, layer_footprints, plain_pieces, strip_box, Fault, Faults, JoinError, JoinPrefs, Joined, Strip,
};
use crate::math::Tol;
use crate::profile::Profile;
use crate::wall_edit::{EndPrefs, JoinKind};

/// What a tolerant join left out.
#[derive(Debug, Default)]
pub struct LeftOut {
    /// Walls whose common joint is not built: the second one has a square end there, or both ends
    /// square where the two still do not fit.
    pub pairs: Vec<(usize, usize)>,
    /// Walls that cannot stand in the join at all, with the reason: solved alone, square ends.
    pub walls: Vec<(usize, JoinError)>,
}

impl LeftOut {
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty() && self.walls.is_empty()
    }

    /// The pairs, and `(i, i)` for a wall that stands alone.
    pub fn all_pairs(&self) -> Vec<(usize, usize)> {
        self.pairs.iter().copied().chain(self.walls.iter().map(|w| (w.0, w.0))).collect()
    }
}

/// `layered::join_with` that always gives every wall an outline.
#[derive(Debug)]
pub struct Tolerant {
    pub joined: Joined,
    /// `[wall][layer][piece]`; empty only for a wall that has no outline even alone.
    pub footprints: Vec<Vec<Vec<Profile>>>,
    pub left_out: LeftOut,
}

/// `arc::arc_walls_with` that leaves out what it cannot join. A wall with no outline even alone
/// has empty rings.
#[derive(Debug)]
pub struct TolerantArcs {
    pub walls: Walls,
    pub left_out: LeftOut,
}

/// Runs `solve` over the walls still in the join, taking out what it reports, until it succeeds.
/// Gives the solution, the walls it covers and what was left out.
fn relax<T>(
    strips: &[Strip],
    prefs: &[JoinPrefs],
    tol: Tol,
    solve: impl Fn(&[usize], &[Strip], &[JoinPrefs]) -> Result<T, Faults>,
) -> Result<(T, Vec<usize>, LeftOut), JoinError> {
    let mut prefs: Vec<JoinPrefs> = (0..strips.len())
        .map(|i| prefs.get(i).copied().unwrap_or([None, None]))
        .collect();
    let mut kept: Vec<usize> = (0..strips.len()).collect();
    let mut left = LeftOut::default();
    loop {
        let ss: Vec<Strip> = kept.iter().map(|&i| strips[i].clone()).collect();
        let ps: Vec<JoinPrefs> = kept.iter().map(|&i| prefs[i]).collect();
        let faults = match solve(&kept, &ss, &ps) {
            Ok(t) => return Ok((t, kept, left)),
            Err(Faults(f)) => f,
        };
        // faults far from each other are settled in one round; one beside a wall already changed in
        // this round may be gone, so it is looked at again in the next
        let mut changed: Vec<Bbox> = vec![];
        let mut out: Vec<usize> = vec![];
        for Fault { err, ends } in faults {
            let named = match &err {
                JoinError::Overlapping { a, b } | JoinError::NearlyParallel { a, b } => [*a, *b],
                JoinError::NonFinite { strip }
                | JoinError::ZeroLength { strip }
                | JoinError::NoLayers { strip }
                | JoinError::Degenerate { strip, .. }
                | JoinError::CutOverlap { strip, .. }
                | JoinError::Arc { strip, .. } => [*strip, *strip],
                _ => return Err(remap(err, &kept)),
            };
            let boxes = named.map(|k| strip_box(&ss[k], tol));
            if boxes.iter().any(|b| changed.iter().any(|c| meet(b, c))) {
                continue;
            }
            changed.extend(boxes);
            let (a, b) = (kept[named[0]], kept[named[1]]);
            let at: Vec<bool> = ends.iter().filter(|e| e.0 == named[1]).map(|e| e.1).collect();
            if a != b && !at.is_empty() {
                if !left.pairs.contains(&(a, b)) {
                    left.pairs.push((a, b));
                }
                for end in at {
                    let slot = &mut prefs[b][end as usize];
                    let kind = slot.map_or(JoinKind::Miter, |p| p.kind);
                    *slot = Some(EndPrefs { kind, allowed: false });
                }
            } else if let Some(&(_, second)) = left
                .pairs
                .iter()
                .find(|p| (p.0 == b || p.1 == b) && kept.contains(&p.1) && !out.contains(&p.1))
            {
                // the same two walls again, in each other's way beside the open end
                changed.push(strip_box(&strips[second], tol));
                out.push(second);
            } else {
                left.walls.push((b, remap(err, &kept)));
                out.push(b);
            }
        }
        kept.retain(|i| !out.contains(i));
    }
}

/// Walls of `0..n` that are not in the ascending `kept`.
fn alone(n: usize, kept: &[usize]) -> impl Iterator<Item = usize> + '_ {
    (0..n).filter(|i| kept.binary_search(i).is_err())
}

fn meet(a: &Bbox, b: &Bbox) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// Straight walls: `join_with`, leaving out only the ends and walls it cannot join.
pub fn join_tolerant(strips: &[Strip], prefs: &[JoinPrefs], tol: Tol) -> Result<Tolerant, JoinError> {
    let ((joined, fps), kept, left_out) = relax(strips, prefs, tol, |_, ss, ps| {
        let j = join_all(ss, ps, tol)?;
        let mut fps = Vec::with_capacity(ss.len());
        let mut bad = vec![];
        for (k, s) in ss.iter().enumerate() {
            match layer_footprints(s, &j.pieces[k], k, tol) {
                Ok(f) => fps.push(f),
                Err(err) => bad.push(Fault { err, ends: vec![] }),
            }
        }
        if bad.is_empty() { Ok((j, fps)) } else { Err(Faults(bad)) }
    })?;
    if kept.len() == strips.len() {
        return Ok(Tolerant { joined, footprints: fps, left_out });
    }
    let mut pieces: Vec<_> = strips.iter().map(plain_pieces).collect();
    let mut footprints = vec![vec![]; strips.len()];
    for ((&i, p), f) in kept.iter().zip(joined.pieces).zip(fps) {
        pieces[i] = p;
        footprints[i] = f;
    }
    for i in alone(strips.len(), &kept) {
        footprints[i] = layer_footprints(&strips[i], &pieces[i], i, tol).unwrap_or_default();
    }
    let filler_owners = joined.filler_owners.iter().map(|&(w, l)| (kept[w], l)).collect();
    Ok(Tolerant {
        joined: Joined { pieces, fillers: joined.fillers, filler_owners },
        footprints,
        left_out,
    })
}

/// Straight and arc walls: `arc_walls_with`, leaving out only the ends and walls it cannot join.
pub fn arc_walls_tolerant(
    strips: &[Strip],
    bulges: &[f64],
    prefs: &[JoinPrefs],
    tol: Tol,
) -> Result<TolerantArcs, JoinError> {
    let bulge = |i: usize| bulges.get(i).copied().unwrap_or(0.0);
    let (joined, kept, left_out) = relax(strips, prefs, tol, |kept, ss, ps| {
        let bs: Vec<f64> = kept.iter().map(|&i| bulge(i)).collect();
        arc_walls_all(ss, &bs, ps, tol)
    })?;
    if kept.len() == strips.len() {
        return Ok(TolerantArcs { walls: joined, left_out });
    }
    let mut rings = vec![vec![]; strips.len()];
    for (&i, r) in kept.iter().zip(joined.rings) {
        rings[i] = r;
    }
    for i in alone(strips.len(), &kept) {
        if let Ok(mut alone) = arc_walls(&strips[i..=i], &[bulge(i)], tol) {
            rings[i] = alone.rings.remove(0);
        }
    }
    let filler_owners = joined.filler_owners.iter().map(|&(w, l)| (kept[w], l)).collect();
    Ok(TolerantArcs {
        walls: Walls { rings, fillers: joined.fillers, filler_owners },
        left_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layered::{join, Layer};
    use crate::{v2, V2};

    fn wall(a: V2, b: V2, t: f64) -> Strip {
        Strip { a, b, layers: vec![Layer::new(t)], offset0: -t / 2.0, base: 0.0, height: 3.0 }
    }

    /// An L corner far from everything else: its mitre is what a fault elsewhere must not touch.
    fn far_corner() -> [Strip; 2] {
        [
            wall(v2(0.0, -120.0), v2(6.0, -120.0), 0.2),
            wall(v2(0.0, -120.0), v2(0.0, -115.0), 0.2),
        ]
    }

    fn area(t: &Tolerant, i: usize) -> f64 {
        t.footprints[i].iter().flatten().map(Profile::area).sum()
    }

    /// Straight walls solved by both joins agree outline by outline.
    fn same_as_arcs(strips: &[Strip], t: &Tolerant) {
        let tol = Tol::default();
        let arcs = arc_walls_tolerant(strips, &vec![0.0; strips.len()], &[], tol).unwrap();
        assert_eq!(arcs.left_out.pairs, t.left_out.pairs);
        for (i, (r, f)) in arcs.walls.rings.iter().zip(&t.footprints).enumerate() {
            let rings: Vec<Vec<V2>> = r.iter().flatten().map(|r| r.tessellate(1e-3)).collect();
            let fps: Vec<Vec<V2>> = f.iter().flatten().map(|p| p.outer.clone()).collect();
            assert_eq!(rings, fps, "wall {i}");
        }
    }

    #[test]
    fn a_pair_that_cannot_join_leaves_the_other_corners_joined() {
        let tol = Tol::default();
        let clean = join(&far_corner(), tol).unwrap();
        let cases: [(&str, Vec<Strip>); 4] = [
            ("drawn twice", vec![wall(v2(0., 0.), v2(5., 0.), 0.2), wall(v2(0., 0.), v2(5., 0.), 0.2)]),
            ("one line from one corner", vec![wall(v2(0., 0.), v2(5., 0.), 0.2), wall(v2(0., 0.), v2(2., 0.), 0.2)]),
            (
                "jog shorter than the corner",
                vec![
                    wall(v2(0., 0.), v2(5., 0.), 0.38),
                    wall(v2(5., 0.), v2(5., 0.15), 0.38),
                    wall(v2(5., 0.15), v2(10., 0.15), 0.38),
                ],
            ),
            ("stub in a sharp corner", vec![wall(v2(0., 0.), v2(5., 0.), 0.38), wall(v2(0., 0.), v2(0.15, 0.26), 0.38)]),
        ];
        for (name, near) in cases {
            let mut strips = far_corner().to_vec();
            strips.extend(near);
            assert!(join(&strips, tol).is_err(), "{name}");
            let t = join_tolerant(&strips, &[], tol).unwrap();
            assert!(!t.left_out.is_empty(), "{name}");
            assert_eq!(t.joined.pieces[..2], clean.pieces[..], "{name}: the far corner keeps its mitre");
            for i in 2..strips.len() {
                assert!(area(&t, i) > 0.0, "{name}: wall {i} is drawn");
            }
            same_as_arcs(&strips, &t);
        }
    }

    /// The twin of a wall is left out only where they overlap: the corner at its other end stays.
    #[test]
    fn the_other_end_of_a_left_out_wall_stays_joined() {
        let tol = Tol::default();
        let strips = [
            wall(v2(0., 0.), v2(5., 0.), 0.2),
            wall(v2(0., 0.), v2(2., 0.), 0.2),
            wall(v2(2., 0.), v2(2., 4.), 0.1),
        ];
        let t = join_tolerant(&strips, &[], tol).unwrap();
        assert_eq!(t.left_out.pairs, vec![(0, 1)]);
        assert_eq!(t.joined.pieces[1][0][0][0], None);
        assert!(t.joined.pieces[2][0][0][0].is_some());
    }

    /// Two walls in a sharp wedge lie in each other along their whole length: opening the common end
    /// is not enough, the second one stands alone, and it is still one pair.
    #[test]
    fn a_wedge_of_two_walls_is_one_pair() {
        let tol = Tol::default();
        let left = |a, b| Strip { offset0: 0.0, ..wall(a, b, 0.2) };
        let strips = [left(v2(0., 0.), v2(1., 0.)), left(v2(1., 0.), v2(0., 0.1))];
        let t = join_tolerant(&strips, &[], tol).unwrap();
        assert_eq!(t.left_out.pairs, vec![(0, 1)]);
        assert!(t.left_out.walls.is_empty(), "{:?}", t.left_out);
        assert!(area(&t, 0) > 0.0 && area(&t, 1) > 0.0);
        same_as_arcs(&strips, &t);
    }

    /// Far faults are independent: as many as there are, each is settled on its own.
    #[test]
    fn many_pairs_are_each_left_out_once() {
        let tol = Tol::default();
        let mut strips = far_corner().to_vec();
        for k in 0..40 {
            let y = 10.0 * k as f64;
            strips.push(wall(v2(0., y), v2(5., y), 0.2));
            strips.push(wall(v2(0., y), v2(3., y), 0.2));
        }
        let t = join_tolerant(&strips, &[], tol).unwrap();
        let want: Vec<(usize, usize)> = (0..40).map(|k| (2 + 2 * k, 3 + 2 * k)).collect();
        assert_eq!(t.left_out.pairs, want);
    }

    /// A parapet on a wall and a wall on a plinth share the axis but no height: nothing is left
    /// out and each ring of walls has its own four mitred corners.
    #[test]
    fn walls_one_above_the_other_join_with_their_own_level_only() {
        let tol = Tol::default();
        let c = [v2(0., 0.), v2(6., 0.), v2(6., 5.), v2(0., 5.)];
        let ring = |t: f64, base: f64, height: f64| {
            (0..4).map(move |i| Strip { base, height, ..wall(c[i], c[(i + 1) % 4], t) })
        };
        let strips: Vec<Strip> = ring(0.38, 0.0, 3.0).chain(ring(0.2, 3.0, 0.6)).collect();
        let t = join_tolerant(&strips, &[], tol).unwrap();
        assert!(t.left_out.is_empty(), "{:?}", t.left_out);
        let sum = |r: std::ops::Range<usize>| r.map(|i| area(&t, i)).sum::<f64>();
        assert!((sum(0..4) - 22.0 * 0.38).abs() < 1e-9);
        assert!((sum(4..8) - 22.0 * 0.2).abs() < 1e-9);
        same_as_arcs(&strips, &t);
    }

    /// A tall wall beside a lower one with a parapet on it: the two that stand one above the other
    /// are no pair, in whatever order the walls were drawn.
    #[test]
    fn a_tall_wall_meets_a_wall_and_the_parapet_on_it() {
        let tol = Tol::default();
        let tall = Strip { height: 3.6, ..wall(v2(0., 0.), v2(0., 4.), 0.2) };
        let low = wall(v2(0., 0.), v2(5., 0.), 0.2);
        let parapet = Strip { base: 3.0, height: 0.6, ..low.clone() };
        for strips in [
            [tall.clone(), low.clone(), parapet.clone()],
            [low.clone(), tall.clone(), parapet.clone()],
            [parapet, low, tall],
        ] {
            let t = join_tolerant(&strips, &[], tol).unwrap();
            assert!(t.left_out.is_empty(), "{:?}", t.left_out);
        }
    }

    /// One broken wall (no length) does not take the joints of the level with it.
    #[test]
    fn a_wall_without_length_is_left_out_alone() {
        let tol = Tol::default();
        let clean = join(&far_corner(), tol).unwrap();
        let mut strips = far_corner().to_vec();
        strips.push(wall(v2(1., 1.), v2(1., 1.), 0.2));
        let t = join_tolerant(&strips, &[], tol).unwrap();
        assert_eq!(t.joined.pieces[..2], clean.pieces[..]);
        assert_eq!(t.left_out.walls, vec![(2, JoinError::ZeroLength { strip: 2 })]);
    }
}
