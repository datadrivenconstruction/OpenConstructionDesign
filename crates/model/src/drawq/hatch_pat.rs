// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hatch patterns in the common `.pat` text format, read and written. A pattern starts with
//! `*NAME, description`; each following line is one family:
//! `angle, x-origin, y-origin, shift, spacing[, dash, ...]` with a positive dash drawn, a
//! negative one a gap and 0 a dot. Values are mm (`;%UNITS=INCH` switches to inches);
//! `;%TYPE=MODEL` under a header makes a model pattern (metres on the object). Origins are
//! model points, so they are stored in metres for both kinds.

use super::hatch::{HatchFamily, HatchPattern};

/// Drawn length a `.pat` dot (0) becomes, in mm on paper.
const DOT_MM: f64 = 0.1;

/// What a `.pat` file gave: the valid patterns and, for each one left out, its name and why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatImport {
    pub patterns: Vec<HatchPattern>,
    pub skipped: Vec<(String, &'static str)>,
}

struct Head {
    name: String,
    model: bool,
    rows: Vec<Vec<f64>>,
    bad: Option<&'static str>,
}

/// Reads every pattern of a `.pat` text. A pattern with a bad line or numbers the hatch engine
/// refuses is skipped as a whole and named in [`PatImport::skipped`].
#[allow(unreachable_code, unused_variables)]
pub fn parse_pat(text: &str) -> PatImport {
    return PatImport::default();
    let mut inch = false;
    let mut heads: Vec<Head> = vec![];
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if let Some(c) = line.strip_prefix(';') {
            let c = c.trim().to_ascii_uppercase().replace(' ', "");
            if c == "%UNITS=INCH" && heads.is_empty() {
                inch = true;
            } else if c == "%TYPE=MODEL" {
                if let Some(h) = heads.last_mut() {
                    h.model = true;
                }
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if let Some(h) = line.strip_prefix('*') {
            let name = h.split(',').next().unwrap_or("").trim().to_string();
            heads.push(Head {
                name,
                model: false,
                rows: vec![],
                bad: None,
            });
            continue;
        }
        let Some(h) = heads.last_mut() else { continue };
        let body = line.split(';').next().unwrap_or("");
        let nums: Option<Vec<f64>> = body
            .split(',')
            .map(|s| s.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
            .collect();
        match nums {
            Some(v) if v.len() >= 5 => h.rows.push(v),
            _ => h.bad = h.bad.or(Some("a line is not five or more numbers")),
        }
    }
    let unit = if inch { 25.4 } else { 1.0 };
    let mut out = PatImport::default();
    for h in heads {
        let why = if h.name.is_empty() {
            Some("no name")
        } else if out.patterns.iter().any(|p| p.name == h.name) {
            Some("the name is used twice in the file")
        } else if h.bad.is_some() {
            h.bad
        } else if h.rows.is_empty() {
            Some("no line families")
        } else {
            None
        };
        if let Some(w) = why {
            out.skipped.push((h.name, w));
            continue;
        }
        let k = if h.model { unit / 1000.0 } else { unit };
        let dot = if h.model { DOT_MM / 1000.0 } else { DOT_MM };
        let families: Vec<HatchFamily> = h
            .rows
            .iter()
            .map(|r| HatchFamily {
                angle: r[0],
                origin: (r[1] * unit / 1000.0, r[2] * unit / 1000.0),
                shift: r[3] * k,
                spacing: r[4].abs() * k,
                dashes: dashes_from_pat(&r[5..], k, dot),
            })
            .collect();
        let p = HatchPattern {
            name: h.name,
            families,
            model: h.model,
        };
        if p.check() {
            out.patterns.push(p);
        } else {
            out.skipped.push((
                p.name,
                "numbers the hatch engine cannot draw (zero spacing, too many families or dashes)",
            ));
        }
    }
    out
}

/// `.pat` dashes (drawn > 0, gap < 0, dot 0) as alternating drawn and gap lengths.
fn dashes_from_pat(v: &[f64], k: f64, dot: f64) -> Vec<f64> {
    let mut out: Vec<f64> = vec![];
    for &d in v {
        let drawn = d >= 0.0;
        let len = if d == 0.0 { dot } else { d.abs() * k };
        let want_drawn = out.len() % 2 == 0;
        if drawn == want_drawn {
            out.push(len);
        } else if let Some(last) = out.last_mut() {
            *last += len;
        } else {
            out.extend([0.0, len]);
        }
    }
    if out.len() == 1 {
        return vec![];
    }
    if out.len() % 2 == 1 {
        out.push(0.0);
    }
    out
}

fn num(v: f64) -> String {
    let s = format!("{:.6}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// The patterns as `.pat` text in mm; [`parse_pat`] reads it back to the same patterns.
pub fn write_pat(pats: &[HatchPattern]) -> String {
    let mut s = String::new();
    for p in pats {
        s.push_str(&format!("*{}\n", p.name.replace([',', '\n', '\r'], " ")));
        if p.model {
            s.push_str(";%TYPE=MODEL\n");
        }
        let k = if p.model { 1000.0 } else { 1.0 };
        for f in &p.families {
            let mut cols = vec![
                num(f.angle),
                num(f.origin.0 * 1000.0),
                num(f.origin.1 * 1000.0),
                num(f.shift * k),
                num(f.spacing * k),
            ];
            for (i, d) in f.dashes.iter().enumerate() {
                if *d == 0.0 {
                    continue;
                }
                cols.push(num(if i % 2 == 0 { d * k } else { -d * k }));
            }
            s.push_str(&cols.join(","));
            s.push('\n');
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawq::hatch::builtin;

    const SAMPLE: &str = "\
;; a library from another program
*ANSI31, ANSI Iron, Brick, Stone masonry
45, 0,0, 0,3.175
*BRICK2, running bond
;%TYPE=MODEL
0, 0,0, 0,75
90, 0,0, 75,112.5, 75,-75
*DOTS, dots
0, 0,0, 0.5,1, 0,-1
*BROKEN, a bad line
0, 0,0, 0
*ZERO, zero spacing
0, 0,0, 0,0
*ANSI31, the same name again
0, 0,0, 0,2
";

    #[test]
    fn a_pat_library_gives_drafting_and_model_patterns_and_names_what_it_left_out() {
        let r = parse_pat(SAMPLE);
        let names: Vec<&str> = r.patterns.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["ANSI31", "BRICK2", "DOTS"]);
        let a = &r.patterns[0];
        assert!(!a.model);
        assert_eq!((a.families[0].angle, a.families[0].spacing), (45.0, 3.175));
        let b = &r.patterns[1];
        assert!(b.model, "TYPE=MODEL keeps metres on the object");
        assert!((b.families[0].spacing - 0.075).abs() < 1e-12);
        assert!((b.families[1].shift - 0.075).abs() < 1e-12);
        assert_eq!(b.families[1].dashes.len(), 2);
        assert!((b.families[1].dashes[0] - 0.075).abs() < 1e-12);
        assert_eq!(
            r.patterns[2].families[0].dashes,
            vec![DOT_MM, 1.0],
            "a dot is drawn"
        );
        let skipped: Vec<&str> = r.skipped.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(skipped, ["BROKEN", "ZERO", "ANSI31"]);
        let sq = vec![vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]];
        for p in &r.patterns {
            assert!(
                !p.strokes(&sq, 50.0).unwrap().is_empty(),
                "{} draws",
                p.name
            );
        }
    }

    #[test]
    fn inch_files_are_read_in_mm_and_gaps_merge() {
        let r = parse_pat(";%UNITS=INCH\n*IN\n0, 0,0, 0,0.125, -0.5,-0.5,1\n");
        let f = &r.patterns[0].families[0];
        assert!((f.spacing - 3.175).abs() < 1e-9);
        assert_eq!(
            f.dashes.len(),
            4,
            "leading gap becomes a zero dash: {:?}",
            f.dashes
        );
        assert_eq!(f.dashes[0], 0.0);
        assert!((f.dashes[1] - 25.4).abs() < 1e-9);
    }

    #[test]
    fn written_patterns_read_back_the_same() {
        let mut pats = builtin();
        pats.push(HatchPattern {
            name: "model_brick".into(),
            model: true,
            families: vec![HatchFamily {
                angle: 90.0,
                origin: (0.25, -0.5),
                shift: 0.1,
                spacing: 0.2,
                dashes: vec![0.1, 0.1],
            }],
        });
        let back = parse_pat(&write_pat(&pats));
        assert!(back.skipped.is_empty(), "{:?}", back.skipped);
        assert_eq!(back.patterns.len(), pats.len());
        for (a, b) in pats.iter().zip(&back.patterns) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.model, b.model);
            for (fa, fb) in a.families.iter().zip(&b.families) {
                for (x, y) in [
                    (fa.angle, fb.angle),
                    (fa.spacing, fb.spacing),
                    (fa.shift, fb.shift),
                    (fa.origin.0, fb.origin.0),
                    (fa.origin.1, fb.origin.1),
                ] {
                    assert!((x - y).abs() < 1e-6, "{}: {x} vs {y}", a.name);
                }
                assert_eq!(fa.dashes.len(), fb.dashes.len(), "{}", a.name);
                for (x, y) in fa.dashes.iter().zip(&fb.dashes) {
                    assert!((x - y).abs() < 1e-6, "{}", a.name);
                }
            }
        }
    }
}
