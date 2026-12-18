// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The scale of a vector plan sheet that prints none: each dimension number is read against the
//! dimension line it sits on, and the usual scale most of them agree on wins.

use crate::pdf::import::{PageDrawing, PathSeg};

/// Usual drawing scales, N of 1:N.
const RATIOS: [f64; 15] = [
    10.0, 20.0, 25.0, 50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0, 400.0, 500.0, 1000.0,
    2000.0,
];
/// A number that gives a scale this near a usual one counts for it.
const NEAR: f64 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DimScale {
    /// N of 1:N.
    pub ratio: f64,
    /// Dimension numbers that agree on it.
    pub votes: usize,
    /// Dimension numbers that sit on a line and give a usual scale.
    pub read: usize,
}

/// A printed length in millimetres: `4200`, `4 200`, `4200 mm`, `4.20`, `4,20 m`.
pub fn dimension_mm(s: &str) -> Option<f64> {
    let t = s.trim().to_lowercase();
    let (body, unit) = if let Some(b) = t.strip_suffix("mm") {
        (b, Some(1.0))
    } else if let Some(b) = t.strip_suffix('m') {
        (b, Some(1000.0))
    } else {
        (t.as_str(), None)
    };
    let body: String = body.trim().chars().filter(|c| !c.is_whitespace()).collect();
    if body.is_empty()
        || !body
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    {
        return None;
    }
    let seps = body.chars().filter(|c| *c == '.' || *c == ',').count();
    let v = match (seps, unit) {
        (0, Some(k)) => body.parse::<f64>().ok()? * k,
        (0, None) => {
            let v: f64 = body.parse().ok()?;
            // a bare small integer is a room number or a count, not millimetres
            if v < 100.0 {
                return None;
            }
            v
        }
        (1, u) => {
            let v: f64 = body.replace(',', ".").parse().ok()?;
            let decimals = body.len() - body.find(['.', ',']).map_or(body.len(), |i| i + 1);
            if u.is_none() && !(1..=3).contains(&decimals) {
                return None;
            }
            v * u.unwrap_or(1000.0)
        }
        _ => return None,
    };
    (300.0..=500_000.0).contains(&v).then_some(v)
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

/// Straight stroked pieces of the page, sheet mm.
fn segments(pg: &PageDrawing) -> Vec<([f64; 2], [f64; 2])> {
    let mut out = vec![];
    for s in pg.shapes.iter().filter(|s| s.stroke) {
        for sp in &s.subpaths {
            let mut at = sp.start;
            for seg in &sp.segs {
                match seg {
                    PathSeg::Line(p) => {
                        out.push((at, *p));
                        at = *p;
                    }
                    PathSeg::Cubic(_, _, p) => at = *p,
                }
            }
            if sp.closed && at != sp.start {
                out.push((at, sp.start));
            }
        }
    }
    out
}

/// The scale most dimension numbers agree on, `None` when none or no clear majority.
pub fn ratio_from_dimensions(pg: &PageDrawing) -> Option<DimScale> {
    let segs = segments(pg);
    let mut votes = vec![0usize; RATIOS.len()];
    for t in &pg.texts {
        let Some(mm) = dimension_mm(&t.string) else {
            continue;
        };
        let h = t.height_mm.max(0.5);
        let (c, s) = (
            t.rotation_deg.to_radians().cos(),
            t.rotation_deg.to_radians().sin(),
        );
        // glyphs are about 0.6 of the height wide; the run starts at its baseline left
        let (dx, dy) = (0.3 * h * t.string.trim().chars().count() as f64, 0.5 * h);
        let mid = [t.pos[0] + dx * c - dy * s, t.pos[1] + dx * s + dy * c];
        let mut best: Option<(f64, f64)> = None;
        for (a, b) in &segs {
            let d = sub(*b, *a);
            let len = d[0].hypot(d[1]);
            if !(3.0..=3000.0).contains(&len) {
                continue;
            }
            let u = [d[0] / len, d[1] / len];
            if (u[0] * s - u[1] * c).abs() > 0.05 {
                continue;
            }
            let r = sub(mid, *a);
            let along = r[0] * u[0] + r[1] * u[1];
            let off = (r[0] * u[1] - r[1] * u[0]).abs();
            if along < 0.15 * len || along > 0.85 * len || off > 3.0 * h + 1.0 {
                continue;
            }
            if best.is_none_or(|(o, _)| off < o) {
                best = Some((off, len));
            }
        }
        let Some((_, len)) = best else { continue };
        let r = mm / len;
        if let Some(i) = RATIOS.iter().position(|k| (r / k - 1.0).abs() <= NEAR) {
            votes[i] += 1;
        }
    }
    let read: usize = votes.iter().sum();
    let (i, &n) = votes
        .iter()
        .enumerate()
        .max_by_key(|(i, n)| (**n, usize::MAX - i))?;
    // one lone number decides only when it is the only one; more need a clear majority
    (n > 0 && (read == 1 || (n >= 2 && n * 5 >= read * 3))).then(|| DimScale {
        ratio: RATIOS[i],
        votes: n,
        read,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::import::{Shape, SubPath, TextRun};

    fn line(a: [f64; 2], b: [f64; 2]) -> Shape {
        Shape {
            subpaths: vec![SubPath {
                start: a,
                segs: vec![PathSeg::Line(b)],
                closed: false,
            }],
            stroke: true,
            fill: false,
            rgb: [0, 0, 0],
            width_mm: 0.18,
            dash: vec![],
            layer: 0,
        }
    }

    /// A horizontal dimension: line from `x0` of `len` sheet mm at `y`, the number over its middle.
    fn dim(pg: &mut PageDrawing, x0: f64, y: f64, len: f64, text: &str) {
        pg.shapes.push(line([x0, y], [x0 + len, y]));
        let w = 0.6 * 2.5 * text.chars().count() as f64;
        pg.texts.push(TextRun {
            pos: [x0 + len / 2.0 - w / 2.0, y + 1.0],
            height_mm: 2.5,
            rotation_deg: 0.0,
            string: text.into(),
            rgb: [0; 3],
            layer: 0,
        });
    }

    #[test]
    fn printed_lengths_parse_and_room_numbers_do_not() {
        for (s, v) in [
            ("4200", Some(4200.0)),
            ("4 200", Some(4200.0)),
            ("4,20", Some(4200.0)),
            ("4.2 m", Some(4200.0)),
            ("900 mm", Some(900.0)),
        ] {
            assert_eq!(dimension_mm(s), v, "{s}");
        }
        for s in ["12", "Kitchen", "1.2.3", "0.2", "4.2000", "1:100", ""] {
            assert_eq!(dimension_mm(s), None, "{s}");
        }
    }

    #[test]
    fn the_scale_comes_from_the_dimension_chain() {
        for ratio in [50.0, 100.0] {
            let mut pg = PageDrawing {
                width_mm: 420.0,
                height_mm: 297.0,
                ..Default::default()
            };
            let k = 1000.0 / ratio;
            let mut x = 20.0;
            for m in [4.2, 3.4, 2.0] {
                dim(&mut pg, x, 10.0, m * k, &format!("{:.0}", m * 1000.0));
                x += m * k;
            }
            // a wall line beside a room name and a room number change nothing
            pg.shapes.push(line([20.0, 30.0], [20.0 + 9.6 * k, 30.0]));
            pg.texts.push(TextRun {
                pos: [40.0, 40.0],
                height_mm: 3.0,
                rotation_deg: 0.0,
                string: "Office".into(),
                rgb: [0; 3],
                layer: 0,
            });
            pg.texts.push(TextRun {
                pos: [40.0, 31.0],
                height_mm: 2.5,
                rotation_deg: 0.0,
                string: "12".into(),
                rgb: [0; 3],
                layer: 0,
            });
            let s = ratio_from_dimensions(&pg).unwrap();
            assert_eq!((s.ratio, s.votes, s.read), (ratio, 3, 3), "1:{ratio}");
        }
    }

    #[test]
    fn no_numbers_or_a_split_vote_give_no_scale() {
        let mut pg = PageDrawing::default();
        pg.shapes.push(line([0.0, 0.0], [100.0, 0.0]));
        assert_eq!(ratio_from_dimensions(&pg), None, "no numbers");
        dim(&mut pg, 0.0, 20.0, 42.0, "4200");
        dim(&mut pg, 0.0, 40.0, 42.0, "2100");
        assert_eq!(ratio_from_dimensions(&pg), None, "1:100 against 1:50");
        dim(&mut pg, 0.0, 60.0, 30.0, "3000");
        dim(&mut pg, 0.0, 80.0, 20.0, "2000");
        assert_eq!(
            ratio_from_dimensions(&pg).map(|s| (s.ratio, s.votes, s.read)),
            Some((100.0, 3, 4))
        );
    }
}
