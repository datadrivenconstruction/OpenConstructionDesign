// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lays out an annotation into strokes: coordinates are view metres; thicknesses, dashes and text heights are
//! sheet mm. Screen and sheet (PDF, DXF) draw the same result, so label size on paper is the
//! same at any view scale, while detail geometry stays in model dimensions.

use super::{Anno, AnnoShape, DetailFit, DimEnds, LeaderHead, RegionFill, SpotKind, TextAlign, TextNote};

type P = (f64, f64);

/// View scale (denominator), drawing-standard conventions (decimal separator, coordinate-mark axis
/// letters) and the string width function `(text, height mm) -> mm`.
pub struct AnnoCtx<'a> {
    pub scale: f64,
    pub sep: &'a str,
    pub north: &'a str,
    pub east: &'a str,
    pub measure: &'a dyn Fn(&str, f64) -> f64,
    /// Levels, coordinates and dimensions read in feet and inches.
    pub feet: bool,
}

/// Metres in feet and inches to 1/8 inch: `10'-4 1/8"`.
pub fn feet_inches(m: f64) -> String {
    let e = (m / 0.0254 * 8.0).round() as i64;
    let (sign, e) = if e < 0 { ("-", -e) } else { ("", e) };
    let (ft, rem) = (e / 96, e % 96);
    let (inch, fr) = (rem / 8, rem % 8);
    let frac = match fr {
        0 => String::new(),
        2 | 6 => format!(" {}/4", fr / 2),
        4 => " 1/2".to_string(),
        f => format!(" {f}/8"),
    };
    format!("{sign}{ft}'-{inch}{frac}\"")
}

/// A level in feet and inches with its sign: `+10'-0"`, `±0'-0"`.
pub fn level_in_feet(e: f64) -> String {
    let s = feet_inches(e.abs());
    match e {
        _ if s == "0'-0\"" => format!("±{s}"),
        e if e > 0.0 => format!("+{s}"),
        _ => format!("-{s}"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnnoStroke {
    Line {
        pts: Vec<P>,
        closed: bool,
        weight_mm: f64,
        /// Dash, gap, ... in sheet mm; empty means solid.
        dash_mm: Vec<f64>,
    },
    /// Even-odd fill; `mask` uses the sheet colour.
    Fill {
        rings: Vec<Vec<P>>,
        gray: u8,
        mask: bool,
    },
    /// `pos` is the lower-left corner of the first letter.
    Text {
        pos: P,
        h_mm: f64,
        rot_deg: f64,
        s: String,
    },
}

const PITCH: f64 = 1.4;
const SHOULDER_MM: f64 = 2.0;
const ARROW_MM: f64 = 2.5;
const HATCH_WEIGHT_MM: f64 = 0.13;
const CLOUD_ARC_MM: f64 = 10.0;
/// Dimension chain, sheet mm: the gap from the measured point, the overshoot past the dimension
/// line, the line run past the end ticks, the half length of a tick and the text's lift.
const DIM_GAP_MM: f64 = 1.5;
const DIM_OVER_MM: f64 = 2.0;
const DIM_RUN_MM: f64 = 2.0;
const DIM_TICK_MM: f64 = 1.4;
const DIM_LIFT_MM: f64 = 0.8;
/// Between the end of a chain and a figure that stands beside it.
const FIGURE_GAP_MM: f64 = 0.8;
/// Limit on hatch lines per direction: a large region with a fine step does not hang the output.
const MAX_HATCH: f64 = 4000.0;
/// More dashes than this on one run draw it solid: a pattern that fine is a solid line on
/// paper, and the list must stay bounded however long the run is.
pub const MAX_DASHES: f64 = 100_000.0;

fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn mul(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}
fn len(a: P) -> f64 {
    (a.0 * a.0 + a.1 * a.1).sqrt()
}

/// Ideographs, kana and their punctuation: written without spaces, a line ends after any of them.
fn wide(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF01..=0xFFEF | 0x2_0000..=0x3_FFFF)
}

/// Closing marks, dashes, dots, small kana and length marks never begin a line.
fn no_start(c: char) -> bool {
    matches!(c, ',' | '.' | ':' | ';' | '?' | '!' | ')' | ']' | '}' | '%' | '\u{2019}' | '\u{201D}' | '\u{B0}' | '-')
        || matches!(c as u32,
            0x2010..=0x2015 | 0x2025 | 0x2026 | 0x301C | 0xFF0D | 0xFF5E
            | 0x3001..=0x3003 | 0x3005 | 0x3009 | 0x300B | 0x300D | 0x300F | 0x3011 | 0x3015 | 0x3017 | 0x3019
            | 0x3041 | 0x3043 | 0x3045 | 0x3047 | 0x3049 | 0x3063 | 0x3083 | 0x3085 | 0x3087 | 0x308E
            | 0x3099..=0x309E | 0x30A1 | 0x30A3 | 0x30A5 | 0x30A7 | 0x30A9 | 0x30C3 | 0x30E3 | 0x30E5
            | 0x30E7 | 0x30EE | 0x30F5 | 0x30F6 | 0x30FB..=0x30FE
            | 0xFF01 | 0xFF05 | 0xFF09 | 0xFF0C | 0xFF0E | 0xFF1A | 0xFF1B | 0xFF1F | 0xFF3D | 0xFF5D
            | 0xFF60..=0xFF65)
}

/// Opening marks never end a line.
fn no_end(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '\u{2018}' | '\u{201C}')
        || matches!(c as u32,
            0x3008 | 0x300A | 0x300C | 0x300E | 0x3010 | 0x3014 | 0x3016 | 0x3018 | 0xFF08 | 0xFF3B | 0xFF5B | 0xFF5F | 0xFF62)
}

/// Thai and Lao are written without spaces too: a vowel or tone mark stays with its consonant.
fn thai(c: char) -> bool {
    matches!(c as u32, 0x0E01..=0x0EFF)
}

fn thai_split(a: char, b: char) -> bool {
    let leads = matches!(a as u32, 0x0E40..=0x0E44 | 0x0EC0..=0x0EC4);
    let follows = matches!(b as u32,
        0x0E30..=0x0E3A | 0x0E45..=0x0E4E | 0x0EB0..=0x0EBD | 0x0EC6..=0x0ECE);
    thai(a) && thai(b) && !leads && !follows
}

/// A digit of the numbers written in these scripts; the ideographs of numbers are words.
fn digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c as u32, 0xFF10..=0xFF19 | 0x0E50..=0x0E59 | 0x0ED0..=0x0ED9)
}

/// The gap before `chars[k]` lies inside a number: between digits, at its point, comma or slash, or
/// after its sign.
fn in_number(chars: &[(usize, char)], k: usize) -> bool {
    let is = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(|c| digit(c.1));
    let mark = |c: char| matches!(c, '.' | ',' | '/' | ':' | '\u{FF0E}' | '\u{FF0C}' | '\u{FF0F}' | '\u{FF1A}');
    let (a, b) = (chars[k - 1].1, chars[k].1);
    match (digit(a), digit(b)) {
        (true, true) => true,
        (true, false) => mark(b) && is(Some(k + 1)),
        (false, true) => matches!(a, '\u{FF0B}' | '\u{FF0D}') || (mark(a) && is(k.checked_sub(2))),
        _ => false,
    }
}

/// The parts of `word` a line may be broken between; a word of a script with spaces is one part.
fn parts(word: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut from = 0;
    let chars: Vec<(usize, char)> = word.char_indices().collect();
    for (k, w) in chars.windows(2).enumerate() {
        let ((_, a), (at, b)) = (w[0], w[1]);
        let free = ((wide(a) || wide(b)) && !no_end(a) && !no_start(b)) || thai_split(a, b);
        if free && !in_number(&chars, k + 1) {
            out.push(&word[from..at]);
            from = at;
        }
    }
    out.push(&word[from..]);
    out
}

/// Length of the mark a list item begins with, its spaces included: a dash, a dot, `1.`, `a)`.
fn list_mark(para: &str) -> usize {
    let body = para.trim_start_matches(' ');
    let (mark, rest) = body.split_once(' ').unwrap_or((body, ""));
    let counts = |s: &str| {
        let n = s.chars().count();
        (1..=3).contains(&n) && s.chars().all(char::is_numeric) || n == 1 && s.chars().all(char::is_alphabetic)
    };
    let bullet = matches!(mark, "-" | "*" | "\u{2013}" | "\u{2014}" | "\u{2022}" | "\u{00B7}" | "\u{25E6}" | "\u{25AA}" | "\u{25CF}");
    let numbered = mark.strip_suffix(')').is_some_and(counts)
        || mark.strip_suffix('.').is_some_and(|s| counts(s) && s.chars().all(char::is_numeric));
    if (bullet || numbered) && !rest.trim().is_empty() {
        para.len() - rest.trim_start_matches(' ').len()
    } else {
        0
    }
}

/// Word wrap to `wrap` mm, each line with its indent in mm; explicit line breaks are preserved.
/// The further lines of a list item begin under its text, not under its mark.
fn wrap_lines(
    text: &str,
    wrap: Option<f64>,
    h: f64,
    measure: &dyn Fn(&str, f64) -> f64,
) -> Vec<(f64, String)> {
    let mut out = vec![];
    for para in text.split('\n') {
        let Some(w) = wrap.filter(|w| *w > 0.0) else {
            out.push((0.0, para.to_string()));
            continue;
        };
        let (mark, rest) = para.split_at(list_mark(para));
        // a space at the end of a text has no width of its own everywhere
        let hang = (measure(&format!("{mark}x"), h) - measure("x", h)).max(0.0);
        let hang = if mark.is_empty() || hang > w / 2.0 { 0.0 } else { hang };
        let (mut cur, mut fresh, mut indent) = (mark.to_string(), true, 0.0);
        for word in rest.split(' ') {
            for (i, part) in parts(word).into_iter().enumerate() {
                let gap = if fresh || i > 0 { "" } else { " " };
                let cand = format!("{cur}{gap}{part}");
                if !fresh && indent + measure(&cand, h) > w {
                    out.push((indent, std::mem::replace(&mut cur, part.to_string())));
                    (fresh, indent) = (part.is_empty(), hang);
                } else {
                    cur = cand;
                    fresh = fresh && part.is_empty();
                }
            }
        }
        out.push((indent, cur));
    }
    out
}

/// Ring points on the hatch grid: even and odd intersections give segments.
fn hatch_segments(rings: &[Vec<P>], deg: f64, step: f64) -> Vec<(P, P)> {
    let (s, c) = deg.to_radians().sin_cos();
    let rot = |p: P| (p.0 * c + p.1 * s, -p.0 * s + p.1 * c);
    let back = |p: P| (p.0 * c - p.1 * s, p.0 * s + p.1 * c);
    let local: Vec<Vec<P>> = rings
        .iter()
        .map(|r| r.iter().map(|q| rot(*q)).collect())
        .collect();
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for q in local.iter().flatten() {
        lo = lo.min(q.1);
        hi = hi.max(q.1);
    }
    if hi <= lo || !step.is_finite() || step <= 0.0 {
        return vec![];
    }
    let step = step.max((hi - lo) / MAX_HATCH);
    let mut out = vec![];
    let mut k = (lo / step).ceil();
    // counted, not only summed: far from the origin `k += 1.0` may stop growing
    let mut rows = 0usize;
    while k * step < hi && rows <= MAX_HATCH as usize {
        rows += 1;
        let y = k * step;
        let mut xs = vec![];
        for r in &local {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                if (a.1 > y) != (b.1 > y) {
                    xs.push(a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for p in xs.chunks_exact(2) {
            out.push((back((p[0], y)), back((p[1], y))));
        }
        k += 1.0;
    }
    out
}

/// A dashed-line run a→b following the pattern (dash, gap, ...) in coordinate units.
pub fn dash_segments(a: P, b: P, dash: &[f64]) -> Vec<(P, P)> {
    let l = len(sub(b, a));
    let period: f64 = dash.iter().map(|d| d.max(0.0)).sum();
    if !(l > 0.0) || !(period > 0.0) || l / period > MAX_DASHES {
        return vec![(a, b)];
    }
    let at = |t: f64| add(a, mul(sub(b, a), t / l));
    let mut out = vec![];
    let (mut t, mut k) = (0.0, 0usize);
    let most = (MAX_DASHES as usize + 1) * dash.len();
    while t < l && k < most {
        let e = (t + dash[k % dash.len()].max(0.0)).min(l);
        if k % 2 == 0 {
            out.push((at(t), at(e)));
        }
        t = e;
        k += 1;
    }
    out
}

fn circle(c: P, r: f64) -> Vec<P> {
    (0..10)
        .map(|i| {
            let a = i as f64 * std::f64::consts::TAU / 10.0;
            (c.0 + r * a.cos(), c.1 + r * a.sin())
        })
        .collect()
}

fn signed_area(r: &[P]) -> f64 {
    (0..r.len())
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>()
        / 2.0
}

fn cloud_outline(ring: &[P], chord: f64) -> Vec<P> {
    // arcs bulge outward: for a counter-clockwise ring the exterior side is right of the edge
    let out = if signed_area(ring) >= 0.0 { 1.0 } else { -1.0 };
    let mut pts = vec![];
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let d = sub(b, a);
        let l = len(d);
        if l <= 0.0 {
            continue;
        }
        let n = ((l / chord).round() as usize).clamp(1, 400);
        let u = mul(d, 1.0 / l);
        let nrm = (u.1 * out, -u.0 * out);
        let c = l / n as f64;
        for k in 0..n {
            let p0 = add(a, mul(u, c * k as f64));
            for j in 0..6 {
                let t = j as f64 / 6.0;
                let bump = (t * std::f64::consts::PI).sin() * c * 0.3;
                pts.push(add(add(p0, mul(u, c * t)), mul(nrm, bump)));
            }
        }
    }
    pts
}

fn elev_text(e: f64, sep: &str) -> String {
    let num = |v: f64| format!("{v:.3}").replace('.', sep);
    if e.abs() < 5e-4 {
        format!("±{}", num(0.0))
    } else if e > 0.0 {
        format!("+{}", num(e))
    } else {
        format!("-{}", num(-e))
    }
}

struct Out<'a> {
    v: Vec<AnnoStroke>,
    c: &'a AnnoCtx<'a>,
    k: f64,
}

impl Out<'_> {
    fn line(&mut self, pts: Vec<P>, closed: bool, weight_mm: f64, dash_mm: &[f64]) {
        self.v.push(AnnoStroke::Line {
            pts,
            closed,
            weight_mm,
            dash_mm: dash_mm.to_vec(),
        });
    }
    fn fill(&mut self, rings: Vec<Vec<P>>, gray: u8, mask: bool) {
        self.v.push(AnnoStroke::Fill { rings, gray, mask });
    }
    fn text(&mut self, pos: P, h_mm: f64, rot_deg: f64, s: &str, bold: bool) {
        if s.is_empty() {
            return;
        }
        let mut put = |pos: P| {
            self.v.push(AnnoStroke::Text {
                pos,
                h_mm,
                rot_deg,
                s: s.to_string(),
            })
        };
        put(pos);
        if bold {
            let (sn, cs) = rot_deg.to_radians().sin_cos();
            let d = 0.04 * h_mm * self.k;
            put(add(pos, (d * cs, d * sn)));
        }
    }
    /// Arrowhead at `tip`, the line comes from `from`.
    fn head(&mut self, kind: LeaderHead, tip: P, from: P, w: f64) {
        let k = self.k;
        let d = sub(from, tip);
        let l = len(d);
        if l <= 0.0 {
            return;
        }
        let u = mul(d, 1.0 / l);
        let n = (-u.1, u.0);
        match kind {
            LeaderHead::Arrow => {
                let base = add(tip, mul(u, ARROW_MM * k));
                let hw = ARROW_MM / 5.0 * k;
                self.fill(
                    vec![vec![tip, add(base, mul(n, hw)), sub(base, mul(n, hw))]],
                    0,
                    false,
                );
            }
            LeaderHead::Dot => self.fill(vec![circle(tip, 0.6 * k)], 0, false),
            LeaderHead::Tick => {
                let t = mul(add(u, n), 0.9 * k);
                self.line(vec![sub(tip, t), add(tip, t)], false, w * 2.0, &[]);
            }
            LeaderHead::None => {}
        }
    }
}

fn text_note(o: &mut Out, a: &Anno, t: &TextNote) {
    let (k, st) = (o.k, &a.text);
    let measure = o.c.measure;
    let h = st.height_mm;
    let lines = wrap_lines(&t.text, t.wrap_mm, h, measure);
    // centred and right aligned text has no left edge to hang from
    let hang = |x: f64| if t.align == TextAlign::Left { x } else { 0.0 };
    let widths: Vec<f64> = lines.iter().map(|(x, l)| hang(*x) + measure(l, h)).collect();
    let w = widths.iter().copied().fold(0.0, f64::max);
    let total = h + (lines.len().saturating_sub(1)) as f64 * h * PITCH;
    let x0 = match t.align {
        TextAlign::Left => 0.0,
        TextAlign::Center => -w / 2.0,
        TextAlign::Right => -w,
    };
    let (sn, cs) = t.rot_deg.to_radians().sin_cos();
    let at = |x: f64, y: f64| add(t.pos, mul((x * cs - y * sn, x * sn + y * cs), k));
    for (i, ((indent, l), lw)) in lines.iter().zip(&widths).enumerate() {
        let lx = match t.align {
            TextAlign::Left => x0 + hang(*indent),
            TextAlign::Center => x0 + (w - lw) / 2.0,
            TextAlign::Right => x0 + w - lw,
        };
        let by = -h - i as f64 * h * PITCH;
        o.text(at(lx, by), h, t.rot_deg, l, st.bold);
        if st.underline && *lw > 0.0 {
            let y = by - 0.18 * h;
            o.line(
                vec![at(lx, y), at(lx + lw - hang(*indent), y)],
                false,
                a.line.weight_mm,
                &[],
            );
        }
    }
    let pad = 0.5 * h;
    if st.frame {
        let (l, r, top, bot) = (x0 - pad, x0 + w + pad, pad, -total - pad);
        o.line(
            vec![at(l, bot), at(r, bot), at(r, top), at(l, top)],
            true,
            a.line.weight_mm,
            &[],
        );
    }
    for ld in &t.leaders {
        // the frame side nearest the target, then the shelf, then the bend and the target
        let aim = ld.elbow.unwrap_or(ld.to);
        let d = sub(aim, t.pos);
        let local_x = (d.0 * cs + d.1 * sn) / k.max(1e-12);
        let right = local_x >= x0 + w / 2.0;
        let (sx, dir) = if right {
            (x0 + w + pad, 1.0)
        } else {
            (x0 - pad, -1.0)
        };
        let y = -total / 2.0;
        let mut pts = vec![at(sx, y), at(sx + dir * SHOULDER_MM, y)];
        pts.extend(ld.elbow);
        pts.push(ld.to);
        let n = pts.len();
        let from = pts[n - 2];
        o.line(pts, false, a.line.weight_mm, &[]);
        o.head(t.head, ld.to, from, a.line.weight_mm);
    }
}

fn detail(o: &mut Out, a: &Anno, at: P, rot_deg: f64, length: Option<f64>, flip: bool) {
    let Some(def) = &a.detail else { return };
    let (sn, cs) = rot_deg.to_radians().sin_cos();
    let y = if flip { -1.0 } else { 1.0 };
    let place = |p: P, sx: f64, dx: f64| {
        let (x, py) = (p.0 * sx + dx, p.1 * y);
        add(at, (x * cs - py * sn, x * sn + py * cs))
    };
    let want = length.filter(|l| *l > 0.0).unwrap_or(def.length);
    let (copies, sx) = match def.fit {
        DetailFit::Fixed => (1, 1.0),
        DetailFit::Stretch => (
            1,
            if def.length > 0.0 {
                want / def.length
            } else {
                1.0
            },
        ),
        DetailFit::Repeat => {
            let n = if def.length > 0.0 {
                ((want / def.length).round() as usize).clamp(1, 2000)
            } else {
                1
            };
            (
                n,
                if def.length > 0.0 {
                    want / (n as f64 * def.length)
                } else {
                    1.0
                },
            )
        }
    };
    let step = def.length * sx;
    for i in 0..copies {
        let dx = i as f64 * step;
        for s in &def.strokes {
            let pts: Vec<P> = s.pts.iter().map(|p| place(*p, sx, dx)).collect();
            if s.fill {
                o.fill(vec![pts], 0, false);
            } else {
                o.line(pts, s.closed, a.line.weight_mm, &a.line.dash);
            }
        }
    }
}

fn spot(o: &mut Out, a: &Anno, kind: SpotKind, at: P, head: P) {
    let (k, h) = (o.k, a.text.height_mm);
    let v = a.spot.unwrap_or_default();
    let num = |x: f64| match o.c.feet {
        true => feet_inches(x),
        false => format!("{x:.3}").replace('.', o.c.sep),
    };
    let level = match o.c.feet {
        true => level_in_feet(v.z),
        false => elev_text(v.z, o.c.sep),
    };
    let lines: Vec<String> = match kind {
        SpotKind::Elevation if v.free => vec![format!("~{level}")],
        SpotKind::Elevation => vec![level],
        SpotKind::Coordinate => vec![
            format!("{} {}", o.c.north, num(v.north)),
            format!("{} {}", o.c.east, num(v.east)),
        ],
    };
    let w = lines
        .iter()
        .map(|l| (o.c.measure)(l, h))
        .fold(0.0, f64::max);
    let dir = if head.0 >= at.0 { 1.0 } else { -1.0 };
    let end = add(head, (dir * w * k, 0.0));
    let wt = a.line.weight_mm;
    o.line(vec![at, head, end], false, wt, &[]);
    // triangle with its tip at the point
    let s = 1.4 * k;
    o.line(
        vec![at, add(at, (-s, 2.0 * s)), add(at, (s, 2.0 * s))],
        true,
        wt,
        &[],
    );
    let x = if dir > 0.0 { head.0 } else { head.0 - w * k };
    let gap = 0.6 * k;
    o.text((x, head.1 + gap), h, 0.0, &lines[0], a.text.bold);
    if let Some(second) = lines.get(1) {
        o.text((x, head.1 - gap - h * k), h, 0.0, second, a.text.bold);
    }
}

/// A chain of linear dimensions: extension lines from the points to the line through `at`, ticks,
/// and each span in millimetres, read from below or from the right as drawings are.
fn dims(o: &mut Out, a: &Anno, pts: &[P], at: P) {
    let ds = a.dim.as_deref();
    let (k, h, wt) = (o.k, ds.map_or(a.text.height_mm, |s| s.height_mm), a.line.weight_mm);
    let (gap_mm, over_mm, lift_mm) = ds.map_or((DIM_GAP_MM, DIM_OVER_MM, DIM_LIFT_MM), |s| (s.gap_mm, s.over_mm, s.text_gap_mm));
    let (Some(&p0), Some(&p1)) = (pts.first(), pts.last()) else {
        return;
    };
    let l = len(sub(p1, p0));
    if l < 1e-9 {
        return;
    }
    let u = mul(sub(p1, p0), 1.0 / l);
    let n = (-u.1, u.0);
    let dot = |p: P, q: P| p.0 * q.0 + p.1 * q.1;
    // the line's distance from the base along n, and the side it lies on
    let off = dot(sub(at, p0), n);
    let side = if off < 0.0 { -1.0 } else { 1.0 };
    let mut ts: Vec<(f64, P)> = pts.iter().map(|&p| (dot(sub(p, p0), u), p)).collect();
    ts.sort_by(|x, y| x.0.total_cmp(&y.0));
    let foot = |t: f64| add(p0, add(mul(u, t), mul(n, off)));
    for (i, &(t, p)) in ts.iter().enumerate() {
        let q = foot(t);
        if ds.is_none_or(|s| s.witness) {
            let gap = (gap_mm * k).min(off.abs());
            o.line(vec![add(p, mul(n, side * gap)), add(q, mul(n, side * over_mm * k))], false, wt, &[]);
        }
        let Some(s) = ds else {
            let tick = mul(add(u, n), DIM_TICK_MM * k / std::f64::consts::SQRT_2);
            o.line(vec![sub(q, tick), add(q, tick)], false, wt * 2.0, &[]);
            continue;
        };
        match s.ends {
            _ if s.ends_mm <= 0.0 => {}
            DimEnds::Tick => {
                let tick = mul(add(u, n), s.ends_mm / 2.0 * k / std::f64::consts::SQRT_2);
                o.line(vec![sub(q, tick), add(q, tick)], false, wt * 2.0, &[]);
            }
            DimEnds::Dot => o.fill(vec![circle(q, s.dot_mm() * k)], 0, false),
            // an arrow points at its end from the inside of every span that ends there
            DimEnds::Arrow => {
                for (there, dir) in [(i + 1 < ts.len(), 1.0), (i > 0, -1.0)] {
                    if there {
                        let base = add(q, mul(u, dir * s.ends_mm * k));
                        let w = mul(n, s.ends_mm / 6.0 * k);
                        o.fill(vec![vec![q, add(base, w), sub(base, w)]], 0, false);
                    }
                }
            }
        }
    }
    let (t0, t1) = (ts[0].0, ts[ts.len() - 1].0);
    // the line runs past ticks, and stops at the tip of an arrow and at a dot
    let run = if ds.is_none_or(|s| s.ends == DimEnds::Tick) { DIM_RUN_MM * k } else { 0.0 };
    // the reading direction: left to right, or bottom to top
    let mut deg = u.1.atan2(u.0).to_degrees();
    let mut r = u;
    if deg > 90.0 + 1e-9 || deg <= -90.0 + 1e-9 {
        deg = norm(deg + 180.0);
        r = mul(u, -1.0);
    }
    let up = (-r.1, r.0);
    let mut figures = vec![];
    for w in ts.windows(2) {
        let v = w[1].0 - w[0].0;
        if v < 5e-4 {
            continue;
        }
        let label = match (ds, o.c.feet) {
            (Some(s), feet) => s.length(v, feet, o.c.sep),
            (None, true) => feet_inches(v),
            (None, false) => format!("{:.0}", v * 1000.0),
        };
        figures.push(Figure { at: (w[0].0, w[1].0), wide: (o.c.measure)(&label, h) * k, label });
    }
    let places = figure_places(&figures, run + FIGURE_GAP_MM * k, r.0 * u.0 + r.1 * u.1 > 0.0);
    // the line runs on under a figure that stands beside its span
    let reach = figures.iter().zip(&places).filter(|(_, p)| p.1 == 0);
    let (lo, hi) = reach.fold((t0 - run, t1 + run), |(lo, hi), (f, p)| (lo.min(p.0 - f.wide / 2.0), hi.max(p.0 + f.wide / 2.0)));
    o.line(vec![foot(lo), foot(hi)], false, wt, &[]);
    for (f, (mid, row)) in figures.iter().zip(places) {
        let lift = (lift_mm + row as f64 * h * PITCH) * k;
        let pos = add(sub(foot(mid), mul(r, f.wide / 2.0)), mul(up, lift));
        o.text(pos, h, deg, &f.label, a.text.bold);
    }
}

/// The figure of one span of a chain: the span and the width of the text, in units of the view.
struct Figure {
    at: (f64, f64),
    wide: f64,
    label: String,
}

/// Where the figures stand: the middle along the line and the row above it. One wider than its span
/// goes beside the chain at either end, `gap` off it, or up to a free row; `ahead`: the text reads the
/// way the chain is measured.
fn figure_places(figures: &[Figure], gap: f64, ahead: bool) -> Vec<(f64, usize)> {
    const ROWS: usize = 3;
    let mid = |f: &Figure| (f.at.0 + f.at.1) / 2.0;
    let fits = |f: &Figure| f.wide <= f.at.1 - f.at.0;
    let mut out: Vec<(f64, usize)> = figures.iter().map(|f| (mid(f), 0)).collect();
    let mut taken: Vec<(f64, f64, usize)> =
        figures.iter().filter(|f| fits(f)).map(|f| (mid(f) - f.wide / 2.0, mid(f) + f.wide / 2.0, 0)).collect();
    let last = figures.len().saturating_sub(1);
    for (i, f) in figures.iter().enumerate().filter(|(_, f)| !fits(f)) {
        let mut tries = vec![];
        if i == 0 {
            tries.push((f.at.0 - gap - f.wide / 2.0, 0));
        }
        if i == last {
            tries.push((f.at.1 + gap + f.wide / 2.0, 0));
        }
        if ahead {
            tries.reverse();
        }
        tries.extend((1..=ROWS).map(|row| (mid(f), row)));
        let free = |&(c, row): &(f64, usize)| taken.iter().all(|t| t.2 != row || c + f.wide / 2.0 <= t.0 || c - f.wide / 2.0 >= t.1);
        if let Some(p) = tries.into_iter().find(free) {
            taken.push((p.0 - f.wide / 2.0, p.0 + f.wide / 2.0, p.1));
            out[i] = p;
        }
    }
    out
}

fn norm(deg: f64) -> f64 {
    (deg + 180.0).rem_euclid(360.0) - 180.0
}

/// Extent of strokes [x0, y0, x1, y1] in view coordinates; a label counts with its width and rotation.
pub fn strokes_bbox(strokes: &[AnnoStroke], c: &AnnoCtx) -> Option<[f64; 4]> {
    let k = c.scale / 1000.0;
    let mut bb = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let mut add_pt = |p: P| {
        bb[0] = bb[0].min(p.0);
        bb[1] = bb[1].min(p.1);
        bb[2] = bb[2].max(p.0);
        bb[3] = bb[3].max(p.1);
    };
    for st in strokes {
        match st {
            AnnoStroke::Line { pts, .. } => pts.iter().for_each(|p| add_pt(*p)),
            AnnoStroke::Fill { rings, .. } => rings.iter().flatten().for_each(|p| add_pt(*p)),
            AnnoStroke::Text {
                pos,
                h_mm,
                rot_deg,
                s,
            } => {
                let (w, h) = ((c.measure)(s, *h_mm) * k, h_mm * k);
                let (sn, cs) = rot_deg.to_radians().sin_cos();
                for (x, y) in [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)] {
                    add_pt((pos.0 + x * cs - y * sn, pos.1 + x * sn + y * cs));
                }
            }
        }
    }
    (bb[0] <= bb[2]).then_some(bb)
}

impl Anno {
    /// Annotation strokes at scale `c.scale`.
    pub fn strokes(&self, c: &AnnoCtx) -> Vec<AnnoStroke> {
        let k = c.scale / 1000.0;
        let mut o = Out { v: vec![], c, k };
        match &self.shape {
            AnnoShape::Text(t) => text_note(&mut o, self, t),
            AnnoShape::Line { pts, closed } => {
                o.line(pts.clone(), *closed, self.line.weight_mm, &self.line.dash)
            }
            AnnoShape::Region {
                rings,
                fill,
                boundary,
            } => {
                match *fill {
                    RegionFill::Solid { gray } => o.fill(rings.clone(), gray, false),
                    RegionFill::Mask => o.fill(rings.clone(), 255, true),
                    RegionFill::Hatch {
                        deg,
                        step_mm,
                        cross,
                    } => {
                        let step = step_mm * k;
                        let mut segs = hatch_segments(rings, deg, step);
                        if cross {
                            segs.extend(hatch_segments(rings, deg + 90.0, step));
                        }
                        for (a, b) in segs {
                            o.line(vec![a, b], false, HATCH_WEIGHT_MM, &[]);
                        }
                    }
                }
                if *boundary {
                    for r in rings {
                        o.line(r.clone(), true, self.line.weight_mm, &self.line.dash);
                    }
                }
            }
            AnnoShape::Detail {
                at,
                rot_deg,
                length,
                flip,
                ..
            } => detail(&mut o, self, *at, *rot_deg, *length, *flip),
            AnnoShape::Spot { kind, at, head } => spot(&mut o, self, *kind, *at, *head),
            AnnoShape::Dims { pts, at } => dims(&mut o, self, pts, *at),
            AnnoShape::Cloud { ring, mark } => {
                let chord = (CLOUD_ARC_MM * k).max(1e-6);
                o.line(
                    cloud_outline(ring, chord),
                    true,
                    self.line.weight_mm.max(0.35),
                    &[],
                );
                if !mark.is_empty() {
                    let h = self.text.height_mm;
                    let side = (h * 2.6) * k;
                    let c0 = add(ring[0], (side * 0.8, side * 0.8));
                    let tri = vec![
                        add(c0, (-side / 2.0, -side * 0.35)),
                        add(c0, (side / 2.0, -side * 0.35)),
                        add(c0, (0.0, side * 0.55)),
                    ];
                    o.line(tri, true, self.line.weight_mm, &[]);
                    let w = (c.measure)(mark, h) * k;
                    o.text(add(c0, (-w / 2.0, -side * 0.2)), h, 0.0, mark, false);
                }
            }
        }
        o.v
    }
}

fn seg_dist(p: P, a: P, b: P) -> f64 {
    let d = sub(b, a);
    let l2 = d.0 * d.0 + d.1 * d.1;
    let t = if l2 > 0.0 {
        (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    len(sub(p, add(a, mul(d, t))))
}

/// Hit test against strokes: lines within radius `r`, fills inside the outline, text inside its box.
pub fn stroke_hit(strokes: &[AnnoStroke], p: P, r: f64, c: &AnnoCtx) -> bool {
    let k = c.scale / 1000.0;
    strokes.iter().any(|s| match s {
        AnnoStroke::Line { pts, closed, .. } => {
            let n = pts.len();
            let m = if *closed { n } else { n.saturating_sub(1) };
            (0..m).any(|i| seg_dist(p, pts[i], pts[(i + 1) % n]) <= r)
        }
        AnnoStroke::Fill { rings, .. } => super::inside(p, rings),
        AnnoStroke::Text {
            pos,
            h_mm,
            rot_deg,
            s,
        } => {
            let (sn, cs) = rot_deg.to_radians().sin_cos();
            let d = sub(p, *pos);
            let (x, y) = (d.0 * cs + d.1 * sn, -d.0 * sn + d.1 * cs);
            let (w, h) = ((c.measure)(s, *h_mm) * k, h_mm * k);
            x >= -r && x <= w + r && y >= -r && y <= h + r
        }
    })
}
