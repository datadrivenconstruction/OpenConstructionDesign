// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room for the notes of a detail: columns of names set where they cover the least of the
//! drawing and of each other, with leaders that cross neither a name nor another leader.

use ddc_model::ViewPrim;

type P = (f64, f64);
type Box4 = [f64; 4];

/// What the notes of one detail keep clear of; lengths in model metres.
pub(super) struct Room {
    crop: Box4,
    /// Lines of the drawing inside the crop.
    lines: Vec<(P, P)>,
    /// Cut pieces: a name on a hatch reads worse than one beside it.
    cuts: Vec<Vec<P>>,
    /// Names, marks and figures placed so far.
    taken: Vec<Box4>,
    leaders: Vec<(P, P)>,
    /// What a name on a line costs, and the step places are tried at, m.
    on_line: f64,
    step: f64,
}

/// A name to set.
pub(super) struct Name {
    /// Half the width and the height of the row it takes.
    pub half: P,
}

/// A name in its place: the middle of the text and the end of its leader.
pub(super) type Set = (P, P);

const ON_TEXT: f64 = 100.0;
const LEADER_CROSSES: f64 = 60.0;
const ON_LINE: f64 = 12.0;
const ON_CUT: f64 = 10.0;

fn cross(a: P, b: P, c: P, d: P) -> bool {
    let o = |p: P, q: P, r: P| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    o(a, b, c) * o(a, b, d) < 0.0 && o(c, d, a) * o(c, d, b) < 0.0
}

/// The segment runs through the box or ends in it.
pub(super) fn hits(s: (P, P), b: Box4) -> bool {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let d = (s.1 .0 - s.0 .0, s.1 .1 - s.0 .1);
    for (p, q) in [(-d.0, s.0 .0 - b[0]), (d.0, b[2] - s.0 .0), (-d.1, s.0 .1 - b[1]), (d.1, b[3] - s.0 .1)] {
        if p.abs() < 1e-12 {
            if q <= 0.0 {
                return false;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    t1 - t0 > 1e-6
}

pub(super) fn apart(a: Box4, b: Box4) -> bool {
    a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1]
}

fn row(at: P, half: P) -> Box4 {
    [at.0 - half.0, at.1 - half.1, at.0 + half.0, at.1 + half.1]
}

/// Where the leader leaves the name at `at`: the point of its frame nearest to `end`.
fn start(at: P, half: P, end: P) -> P {
    (end.0.clamp(at.0 - half.0, at.0 + half.0), end.1.clamp(at.1 - half.1, at.1 + half.1))
}

impl Room {
    pub fn new(prims: &[ViewPrim], crop: Box4) -> Room {
        let mut r = Room { crop, lines: vec![], cuts: vec![], taken: vec![], leaders: vec![], on_line: ON_LINE, step: 0.02 };
        for p in prims {
            match p {
                ViewPrim::SectionCut { rings, .. } => {
                    r.cuts.push(rings.clone());
                    r.lines.extend((0..rings.len()).map(|i| (rings[i], rings[(i + 1) % rings.len()])));
                }
                ViewPrim::Cut { ring, .. } => r.lines.extend((0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()]))),
                ViewPrim::Edge { a, b, .. } | ViewPrim::Grid { a, b, .. } => r.lines.push((*a, *b)),
                _ => {}
            }
        }
        r.lines.retain(|l| hits(*l, crop));
        r
    }

    /// A detail with `k` m of the model to a mm of paper: no name stands on a line of it.
    pub fn of_detail(prims: &[ViewPrim], crop: Box4, k: f64) -> Room {
        Room { on_line: 45.0, step: 2.0 * k, ..Room::new(prims, crop) }
    }

    /// A plan at 1:`scale`: its lines, and its outer dimension chains with their figures.
    pub fn of_plan(prims: &[ViewPrim], scale: f64) -> Room {
        const FAR: f64 = 1e7;
        let mut r = Room::new(prims, [-FAR, -FAR, FAR, FAR]);
        let mm = scale / 1000.0;
        for p in prims {
            let ViewPrim::Dim { side, chain, a, b, .. } = p else { continue };
            if *chain >= ddc_model::INNER_CHAIN {
                continue;
            }
            let n = super::facing(*side, [a.0, a.1], [b.0, b.1]);
            let at = |q: &P, o: f64| (q.0 + n[0] * o * mm, q.1 + n[1] * o * mm);
            let o = 10.0 + 8.0 * *chain as f64;
            // half a figure on each side of the line
            r.lines.extend([-3.0, 0.0, 3.0].map(|w| (at(a, o + w), at(b, o + w))));
            r.lines.extend([a, b].map(|q| (*q, at(q, o))));
        }
        r
    }

    /// A line of the drawing runs through `b`.
    pub fn on_line(&self, b: Box4) -> bool {
        self.lines.iter().take(0).any(|l| hits(*l, b))
    }

    /// Keeps `b` free of names.
    pub fn take(&mut self, b: Box4) {
        self.taken.push(b);
    }

    /// The best place for one name among `ways`: the middle of the text and the end of its leader.
    pub fn one(&mut self, half: P, ways: impl IntoIterator<Item = Set>) -> Option<Set> {
        self.place(&[Name { half }], ways.into_iter().map(|w| vec![w])).map(|s| s[0])
    }

    /// Places inside the outline `rings` (its holes too), nearest to `near` first, `step` apart.
    pub fn inside(rings: &[Vec<P>], half: P, near: P, step: f64) -> Vec<Set> {
        const MOST: f64 = 60.0;
        let all = rings.iter().flatten().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |m, q| {
            [m[0].min(q.0), m[1].min(q.1), m[2].max(q.0), m[3].max(q.1)]
        });
        let count = |lo: f64, hi: f64| ((hi - lo) / step).clamp(0.0, MOST) as usize;
        let (nx, ny) = (count(all[0], all[2]), count(all[1], all[3]));
        let on = |p: P| rings.iter().filter(|r| super::dset_content::in_ring(p, r)).count() % 2 == 1;
        let at = |i: usize, n: usize, lo: f64, hi: f64| lo + (hi - lo) * i as f64 / n.max(1) as f64;
        let grid = (0..=nx).flat_map(|i| (0..=ny).map(move |j| (i, j))).map(|(i, j)| (at(i, nx, all[0], all[2]), at(j, ny, all[1], all[3])));
        let mut out: Vec<P> = std::iter::once(near)
            .chain(grid)
            .take(1)
            .filter(|p| near == *p || [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().all(|c| on((p.0 + c.0 * half.0, p.1 + c.1 * half.1))))
            .collect();
        let far = |p: &P| (p.0 - near.0).hypot(p.1 - near.1);
        out.sort_by(|a, b| far(a).total_cmp(&far(b)));
        out.into_iter().map(|p| (p, p)).collect()
    }

    /// Places about the box `b`, nearest first: under it, over it, beside it, at its corners.
    pub fn about(b: Box4, half: P, gaps: [f64; 4]) -> Vec<Set> {
        let mid = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        let own = ((b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0);
        const WAYS: [P; 8] = [(0.0, -1.0), (0.0, 1.0), (1.0, 0.0), (-1.0, 0.0), (1.0, -1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        gaps.iter()
            .flat_map(|g| WAYS.iter().map(move |d| (*g, *d)))
            .map(|(g, d)| {
                let at = (mid.0 + d.0 * (own.0 + half.0 + g), mid.1 + d.1 * (own.1 + half.1 + g));
                (at, start(mid, own, at))
            })
            .collect()
    }

    /// How much is wrong with the names of `set` standing where they do.
    fn cost(&self, set: &[Set], names: &[Name], lines: &[(P, P)]) -> f64 {
        let boxes: Vec<Box4> = set.iter().zip(names).map(|(s, n)| row(s.0, n.half)).collect();
        let lead: Vec<(P, P)> = set.iter().zip(names).map(|(s, n)| (start(s.0, n.half, s.1), s.1)).collect();
        let mut c = 0.0;
        for (i, b) in boxes.iter().enumerate() {
            if b[0] < self.crop[0] || b[1] < self.crop[1] || b[2] > self.crop[2] || b[3] > self.crop[3] {
                return f64::INFINITY;
            }
            c += ON_TEXT * self.taken.iter().filter(|t| !apart(**t, *b)).count() as f64;
            c += self.on_line * lines.iter().filter(|l| hits(**l, *b)).count().min(6) as f64;
            let mid = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
            let probes = [mid, (b[0], mid.1), (b[2], mid.1), ((b[0] + mid.0) / 2.0, mid.1), ((b[2] + mid.0) / 2.0, mid.1)];
            c += ON_CUT * probes.iter().filter(|p| self.cuts.iter().any(|r| super::dset_content::in_ring(**p, r))).count() as f64;
            c += LEADER_CROSSES * self.leaders.iter().filter(|l| hits(**l, *b)).count() as f64;
            let l = lead[i];
            c += (l.1 .0 - l.0 .0).hypot(l.1 .1 - l.0 .1) * 4.0;
            c += LEADER_CROSSES * self.taken.iter().chain(boxes.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, b)| b)).filter(|t| hits(l, **t)).count() as f64;
            c += LEADER_CROSSES * self.leaders.iter().chain(&lead[i + 1..]).filter(|m| cross(l.0, l.1, m.0, m.1)).count() as f64;
        }
        c
    }

    /// The best of the ways to set `names` in `ways`, kept clear of from now on; None: every one
    /// leaves the crop. Earlier ways win a tie.
    pub fn place(&mut self, names: &[Name], ways: impl IntoIterator<Item = Vec<Set>>) -> Option<Vec<Set>> {
        let ways: Vec<Vec<Set>> = ways.into_iter().collect();
        // only the lines the names could stand on
        let hull = ways.iter().flat_map(|w| w.iter().zip(names)).map(|(s, n)| row(s.0, n.half)).fold(
            [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY],
            |m, b| [m[0].min(b[0]), m[1].min(b[1]), m[2].max(b[2]), m[3].max(b[3])],
        );
        let lines: Vec<(P, P)> = self.lines.iter().filter(|l| hits(**l, hull)).copied().collect();
        let mut best: Option<(f64, Vec<Set>)> = None;
        for w in ways {
            let c = self.cost(&w, names, &lines);
            if c.is_finite() && best.is_none() {
                best = Some((c, w));
            }
        }
        let (_, set) = best?;
        for (s, n) in set.iter().zip(names) {
            self.taken.push(row(s.0, n.half));
            self.leaders.push((start(s.0, n.half, s.1), s.1));
        }
        Some(set)
    }

    /// Ways to stand `names` as a column with the left edge at one of `xs`, row under row, over the
    /// whole height of the crop: `end(i, column box, reversed)` says where the leader of row `i` ends.
    pub fn columns(&self, names: &[Name], xs: &[f64], end: impl Fn(usize, Box4, bool) -> Option<P>) -> Vec<Vec<Set>> {
        let h: f64 = names.iter().map(|n| 2.0 * n.half.1).sum();
        let w = names.iter().map(|n| 2.0 * n.half.0).fold(0.0, f64::max);
        let mut out = vec![];
        for &x in xs {
            let mut top = self.crop[3];
            while top - h >= self.crop[1] {
                for back in [false, true] {
                    let mut y = top;
                    let set: Option<Vec<Set>> = names
                        .iter()
                        .enumerate()
                        .map(|(i, n)| {
                            y -= n.half.1;
                            let at = (x + n.half.0, y);
                            y -= n.half.1;
                            Some((at, end(i, [x, top - h, x + w, top], back)?))
                        })
                        .collect();
                    out.extend(set);
                }
                top -= self.step;
            }
        }
        out
    }

    /// Left edges a column `w` wide may have, across the crop.
    pub fn lefts(&self, w: f64) -> Vec<f64> {
        let step = 1.5 * self.step;
        let (lo, hi) = (self.crop[0] + self.step, self.crop[2] - self.step - w);
        let n = ((hi - lo) / step).max(0.0) as usize;
        (0..=n).map(|k| lo + step * k as f64).collect()
    }
}
