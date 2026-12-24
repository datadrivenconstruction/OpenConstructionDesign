// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where the notes of a view go: beside its outline, at the shortest leader, clear of the
//! dimensions, the marks and each other, no leader crossing another.

/// `[x0, y0, x1, y1]`, mm of paper.
pub(super) type Rect = [f64; 4];
type Seg = [[f64; 2]; 2];

const GAP: f64 = 3.0;
const STEP: f64 = 3.0;

/// What a sheet has so far.
#[derive(Default)]
pub(super) struct Taken {
    /// Dimensions and marks: notes and leaders keep off them.
    pub busy: Vec<Rect>,
    notes: Vec<Rect>,
    leaders: Vec<Seg>,
}

pub(super) fn overlap(a: Rect, b: Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// A crossing inside both segments; a shared end is not one.
fn crosses(a: Seg, b: Seg) -> bool {
    let side = |p: [f64; 2], s: Seg| {
        (s[1][0] - s[0][0]) * (p[1] - s[0][1]) - (s[1][1] - s[0][1]) * (p[0] - s[0][0])
    };
    side(a[0], b) * side(a[1], b) < -1e-9 && side(b[0], a) * side(b[1], a) < -1e-9
}

fn hits(s: Seg, r: Rect) -> bool {
    let inside = |p: [f64; 2]| p[0] > r[0] && p[0] < r[2] && p[1] > r[1] && p[1] < r[3];
    let c = [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]];
    inside(s[0]) || inside(s[1]) || (0..4).any(|i| crosses(s, [c[i], c[(i + 1) % 4]]))
}

/// The end of the leader on the box: the nearest point of it, or of an underlined text the
/// nearer end of its line.
fn foot(b: Rect, p: [f64; 2], underlined: bool) -> [f64; 2] {
    if underlined {
        let x = if p[0] >= (b[0] + b[2]) / 2.0 {
            b[2]
        } else {
            b[0]
        };
        return [x, b[1]];
    }
    [p[0].clamp(b[0], b[2]), p[1].clamp(b[1], b[3])]
}

/// Lower left corners beside `view` for a box of `size` whose note points at `p`.
fn spots(view: Rect, p: [f64; 2], size: (f64, f64)) -> impl Iterator<Item = [f64; 2]> {
    let (w, h) = size;
    (0..8).flat_map(move |ring| {
        let out = GAP + ring as f64 * STEP;
        (-16..=16).flat_map(move |i| {
            let along = i as f64 * STEP;
            [
                [p[0] + along, view[3] + out],
                [p[0] + along - w, view[3] + out],
                [view[2] + out, p[1] + along - h / 2.0],
                [view[0] - out - w, p[1] + along - h / 2.0],
                [p[0] + along, view[1] - out - h],
                [p[0] + along - w, view[1] - out - h],
            ]
        })
    })
}

impl Taken {
    /// Places the box of one note and remembers it and its leader; the corner and the leader's
    /// start. `None` where no place beside the view stays clear.
    pub(super) fn place(
        &mut self,
        view: Rect,
        cell: Rect,
        p: [f64; 2],
        size: (f64, f64),
        underlined: bool,
    ) -> Option<(Rect, [f64; 2])> {
        let mut best: Option<(f64, Rect, [f64; 2])> = None;
        for [x, y] in spots(view, p, size) {
            let b = [x, y, x + size.0, y + size.1];
            if b[0] < cell[0]
                || b[1] < cell[1]
                || b[2] > cell[2]
                || b[3] > cell[3]
                || overlap(b, view)
            {
                continue;
            }
            let from = foot(b, p, underlined);
            let leader = [from, p];
            let length = (p[0] - from[0]).hypot(p[1] - from[1]);
            if best.is_some_and(|c| c.0 <= length)
                || self
                    .busy
                    .iter()
                    .chain(&self.notes)
                    .any(|r| overlap(b, *r) || hits(leader, *r))
                || self
                    .leaders
                    .iter()
                    .any(|s| crosses(leader, *s) || hits(*s, b))
            {
                continue;
            }
            best = Some((length, b, from));
        }
        let (_, b, from) = best?;
        self.keep(b, from, p);
        Some((b, from))
    }

    /// Remembers a note that stands at `b` with its leader from `from` to `p`.
    pub(super) fn keep(&mut self, b: Rect, from: [f64; 2], p: [f64; 2]) {
        self.notes.push(b);
        self.leaders.push([from, p]);
    }

    /// The first place from `x` on, going by `step`, where the box clears what is busy.
    pub(super) fn clear_x(&mut self, x: f64, step: f64, y: f64, size: (f64, f64)) -> f64 {
        let at = |i: i32| {
            let x = x + i as f64 * step;
            [x, y, x + size.0, y + size.1]
        };
        let i = (0..60)
            .find(|&i| !self.busy.iter().any(|r| overlap(at(i), *r)))
            .unwrap_or(0);
        self.busy.push(at(i));
        at(i)[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_stand_outside_the_outline_clear_of_each_other_and_of_dimensions() {
        let view = [50.0, 50.0, 100.0, 60.0];
        let cell = [0.0, 0.0, 200.0, 120.0];
        let dim = [50.0, 40.0, 100.0, 47.0];
        let mut t = Taken {
            busy: vec![dim],
            ..Taken::default()
        };
        let anchors = [
            [55.0, 60.0],
            [56.0, 60.0],
            [75.0, 55.0],
            [75.0, 55.0],
            [100.0, 52.0],
        ];
        let placed: Vec<(Rect, [f64; 2], [f64; 2])> = anchors
            .iter()
            .map(|&p| {
                let (b, from) = t.place(view, cell, p, (22.0, 5.0), false).expect("a place");
                (b, from, p)
            })
            .collect();
        for (i, a) in placed.iter().enumerate() {
            assert!(!overlap(a.0, view) && !overlap(a.0, dim), "{a:?}");
            assert!(!hits([a.1, a.2], dim), "{a:?}");
            assert!((a.2[0] - a.1[0]).hypot(a.2[1] - a.1[1]) < 30.0, "{a:?}");
            for b in &placed[i + 1..] {
                assert!(!overlap(a.0, b.0), "{a:?} {b:?}");
                assert!(!crosses([a.1, a.2], [b.1, b.2]), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn a_mark_steps_past_a_dimension() {
        let mut t = Taken {
            busy: vec![[40.0, 20.0, 47.0, 40.0]],
            ..Taken::default()
        };
        let x = t.clear_x(43.0, -1.0, 28.0, (3.0, 4.0));
        assert!(x + 3.0 <= 40.0, "{x}");
    }
}
