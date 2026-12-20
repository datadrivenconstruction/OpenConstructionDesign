// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Overlap-free label layout: greedy in order; each label has a list of candidate offsets
//! (the first is the original position). The first candidate with no overlap with obstacles and already
//! placed labels is chosen, otherwise the one with the smallest overlap area (ties go to the earlier one).

/// Rectangle [x0, y0, x1, y1].
pub type Rect = [f64; 4];

pub struct Label {
    pub rect: Rect,
    pub moves: Vec<[f64; 2]>,
}

fn overlap(a: &Rect, b: &Rect) -> f64 {
    let w = a[2].min(b[2]) - a[0].max(b[0]);
    let h = a[3].min(b[3]) - a[1].max(b[1]);
    if w > 1e-9 && h > 1e-9 {
        w * h
    } else {
        0.0
    }
}

pub fn shifted(r: &Rect, m: [f64; 2]) -> Rect {
    [r[0] + m[0], r[1] + m[1], r[2] + m[0], r[3] + m[1]]
}

/// Length of segment `a`-`b` inside rectangle `r` (Liang-Barsky clipping); 0 when it only touches.
pub fn inside_len(a: [f64; 2], b: [f64; 2], r: &Rect) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d[0], a[0] - r[0]), (d[0], r[2] - a[0]), (-d[1], a[1] - r[1]), (d[1], r[3] - a[1])] {
        if p.abs() < 1e-12 {
            if q <= 1e-9 {
                return 0.0;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    if t1 - t0 <= 1e-12 {
        return 0.0;
    }
    (t1 - t0) * d[0].hypot(d[1])
}

/// Index of the chosen offset for each label (a label without candidates gets `usize::MAX` and is not placed).
pub fn place(obstacles: &[Rect], labels: &[Label]) -> Vec<usize> {
    place_clear(obstacles, &[], labels)
}

/// [`place`] that also keeps the labels off the line segments `lines`: a millimetre of line under
/// a label weighs as much as a square millimetre of another label.
pub fn place_clear(obstacles: &[Rect], lines: &[[[f64; 2]; 2]], labels: &[Label]) -> Vec<usize> {
    let mut placed: Vec<Rect> = obstacles.to_vec();
    let mut out = Vec::with_capacity(labels.len());
    for l in labels {
        let mut best: Option<(f64, usize)> = None;
        for (k, m) in l.moves.iter().enumerate() {
            let r = shifted(&l.rect, *m);
            let s: f64 = placed.iter().map(|p| overlap(&r, p)).sum::<f64>() + lines.iter().map(|g| inside_len(g[0], g[1], &r)).sum::<f64>();
            if best.is_none_or(|b| s < b.0) {
                best = Some((s, k));
            }
            if s == 0.0 {
                break;
            }
        }
        match best {
            Some((_, k)) => {
                placed.push(shifted(&l.rect, l.moves[k]));
                out.push(k);
            }
            None => out.push(usize::MAX),
        }
    }
    out
}

/// Sum of pairwise overlap areas of rectangles.
pub fn total_overlap(rs: &[Rect]) -> f64 {
    let mut s = 0.0;
    for i in 0..rs.len() {
        for j in i + 1..rs.len() {
            s += overlap(&rs[i], &rs[j]);
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_label_moves_to_first_free_slot() {
        let moves = vec![[0.0, 0.0], [0.0, 2.0], [0.0, -2.0]];
        let ls = [
            Label {
                rect: [0.0, 0.0, 4.0, 1.0],
                moves: moves.clone(),
            },
            Label {
                rect: [1.0, 0.5, 5.0, 1.5],
                moves: moves.clone(),
            },
            Label {
                rect: [10.0, 0.0, 11.0, 1.0],
                moves,
            },
        ];
        // obstacle blocks the upward slot of label 1
        let obs = [[0.0, 2.6, 6.0, 3.0]];
        assert_eq!(place(&obs, &ls), vec![0, 2, 0]);
    }

    #[test]
    fn least_overlap_when_all_blocked() {
        let ls = [Label {
            rect: [0.0, 0.0, 2.0, 1.0],
            moves: vec![[0.0, 0.0], [1.5, 0.0]],
        }];
        let obs = [[-1.0, -1.0, 2.0, 2.0]];
        assert_eq!(place(&obs, &ls), vec![1]);
        assert_eq!(
            total_overlap(&[[0.0, 0.0, 2.0, 1.0], [1.5, 0.0, 3.0, 1.0]]),
            0.5
        );
    }

    #[test]
    fn a_label_steps_off_a_line_and_a_touching_line_is_clear() {
        // a slanted segment crossing the unit square corner to corner lies sqrt(2) inside it
        assert!((inside_len([-1.0, -1.0], [2.0, 2.0], &[0.0, 0.0, 1.0, 1.0]) - 2f64.sqrt()).abs() < 1e-12);
        assert_eq!(inside_len([0.0, 1.0], [5.0, 1.0], &[0.0, 0.0, 1.0, 1.0]), 0.0);
        assert_eq!(inside_len([2.0, 0.0], [3.0, 1.0], &[0.0, 0.0, 1.0, 1.0]), 0.0);
        // a ground line through the default place sends the label to the next candidate
        let l = Label { rect: [0.0, -0.5, 4.0, 1.5], moves: vec![[0.0, 0.0], [0.0, 2.0], [0.0, -3.0]] };
        let ground = [[[-10.0, 0.0], [10.0, 0.0]]];
        assert_eq!(place_clear(&[], &ground, &[l]), vec![1]);
        // without lines the first place stays
        let l = Label { rect: [0.0, -0.5, 4.0, 1.5], moves: vec![[0.0, 0.0], [0.0, 2.0]] };
        assert_eq!(place(&[], &[l]), vec![0]);
    }
}
