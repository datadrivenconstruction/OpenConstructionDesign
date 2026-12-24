// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Picture of a loaded part: the moved shape coloured by equivalent stress, with the scale, the
//! factor of the drawn movement and the note.

use std::fmt::Write;

use ddc_fem::solid::v3::{add, bounds, cross, dist, dot, len, lerp, mix, mul, sub, unit, P3};

use crate::part_stress::{Answer, Push, NOTE};

const W: f64 = 1000.0;
const H: f64 = 760.0;
/// Light to dark, so the order survives a print without colour.
const RAMP: [[f64; 3]; 5] = [
    [253.0, 231.0, 37.0],
    [94.0, 201.0, 98.0],
    [33.0, 145.0, 140.0],
    [59.0, 82.0, 139.0],
    [68.0, 1.0, 84.0],
];
/// Above the largest stated stress: the zone without a finite value.
const OVER: &str = "#d62728";

fn colour(share: f64) -> String {
    if share > 1.0 + 1e-9 {
        return OVER.into();
    }
    let s = share.clamp(0.0, 1.0) * 4.0;
    let i = (s as usize).min(3);
    let c = lerp(RAMP[i], RAMP[i + 1], s - i as f64).map(|c| c.round() as u8);
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// 1, 2 or 5 times a power of ten, not above `x`.
fn round_down(x: f64) -> f64 {
    let p = 10f64.powf(x.log10().floor());
    [5.0, 2.0, 1.0].into_iter().map(|k| k * p).find(|v| *v <= x * (1.0 + 1e-12)).unwrap_or(p)
}

/// The note in lines of at most `n` letters.
fn wrap(s: &str, n: usize) -> Vec<String> {
    let mut o = vec![String::new()];
    for w in s.split_whitespace() {
        let i = o.len() - 1;
        if !o[i].is_empty() && o[i].len() + w.len() >= n {
            o.push(w.into());
        } else {
            let gap = if o[i].is_empty() { "" } else { " " };
            o[i] += &format!("{gap}{w}");
        }
    }
    o
}

pub fn svg(a: &Answer) -> String {
    let (r, m) = (&a.report, &a.report.mesh);
    let (lo, hi) = bounds(&m.x);
    let size = dist(lo, hi);
    let most = r.u.iter().map(|&u| len(u)).fold(0.0, f64::max);
    let grow = if most > 0.0 { round_down(0.06 * size / most) } else { 1.0 };
    let x: Vec<P3> = m.x.iter().zip(&r.u).map(|(&x, &u)| add(x, mul(u, grow))).collect();
    // from the front right, a little from above
    let eye = unit([0.55, -0.7, 0.45]);
    let right = unit(cross([0.0, 0.0, 1.0], eye));
    let up = cross(eye, right);
    let flat = |p: P3| [dot(p, right), dot(p, up)];
    let mut span = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for p in x.iter().chain(&a.body.p) {
        let q = flat(*p);
        for k in 0..2 {
            span[0][k] = span[0][k].min(q[k]);
            span[1][k] = span[1][k].max(q[k]);
        }
    }
    let (bw, bh) = (span[1][0] - span[0][0], span[1][1] - span[0][1]);
    let k = (780.0 / bw.max(1e-12)).min(530.0 / bh.max(1e-12));
    let put = |p: P3| {
        let q = flat(p);
        [
            30.0 + (780.0 - k * bw) / 2.0 + k * (q[0] - span[0][0]),
            100.0 + (530.0 - k * bh) / 2.0 + k * (span[1][1] - q[1]),
        ]
    };
    let top = r.stress.value.max(f64::MIN_POSITIVE);
    let mut tri: Vec<(f64, [usize; 3])> = vec![];
    for s in &m.skin {
        let v = s.v;
        for t in [[v[0], v[3], v[5]], [v[3], v[1], v[4]], [v[5], v[4], v[2]], [v[3], v[4], v[5]]] {
            let p = t.map(|v| x[v]);
            if dot(cross(sub(p[1], p[0]), sub(p[2], p[0])), eye) > 0.0 {
                tri.push((dot(mix(p, [1.0 / 3.0; 3]), eye), t));
            }
        }
    }
    tri.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut o = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {W} {H}\" \
         font-family=\"sans-serif\" font-size=\"14\" fill=\"#222\">\n\
         <rect width=\"{W}\" height=\"{H}\" fill=\"#fff\"/>\n"
    );
    let mut say = |x: f64, y: f64, more: &str, s: &str| {
        let s = s.replace('&', "&amp;").replace('<', "&lt;");
        let _ = writeln!(o, "<text x=\"{x:.0}\" y=\"{y:.0}\"{more}>{s}</text>");
    };
    say(
        30.0,
        30.0,
        " font-size=\"18\" font-weight=\"bold\"",
        &format!("{}:{}, {}: estimated stress and movement", a.ask.kind, a.ask.id, a.ask.material),
    );
    let range = |r: &ddc_fem::solid::Range, k: f64| format!("{:.3} to {:.3}", r.lo * k, r.hi * k);
    say(
        30.0,
        52.0,
        "",
        &format!(
            "Largest movement {} mm (estimate, no guarantee), drawn {grow} times larger; thin lines: no load",
            range(&r.deflection, 1e3)
        ),
    );
    if r.endless_peak {
        let s = "Largest stress: no finite value, it lies on a sharp inner edge or the rim of a \
                 held side.";
        say(30.0, 72.0, "", s);
        let s = format!(
            "Highest farther than {:.2} mm from there: {} MPa. Not the largest stress, no proof \
             against yield.",
            r.blind * 1e3,
            range(&r.stress, 1e-6)
        );
        say(30.0, 90.0, "", &s);
    }
    for (i, s) in a.caution().iter().flat_map(|s| wrap(s, 110)).enumerate() {
        say(30.0, 72.0 + 18.0 * i as f64, "", &s);
    }
    say(840.0, 90.0, "", "Equivalent stress");
    say(840.0, 108.0, "", "MPa");
    for i in 0..=5 {
        let y = 124.0 + 40.0 * f64::from(5 - i) + 5.0;
        say(872.0, y, "", &format!("{:.3}", top * 1e-6 * f64::from(i) / 5.0));
    }
    if r.endless_peak {
        for (i, s) in ["above: no finite", "value there,", "no result"].iter().enumerate() {
            say(872.0, 356.0 + 17.0 * i as f64, "", s);
        }
    }
    if let Some(s) = a.values.to_confirm().filter(|_| a.ask.loads.contains(&Push::OwnWeight)) {
        say(30.0, 656.0, "", &s);
    }
    for (i, s) in wrap(NOTE, 125).iter().enumerate() {
        say(30.0, 680.0 + 20.0 * i as f64, " font-weight=\"bold\"", s);
    }
    for i in 0..50 {
        let c = colour(1.0 - (f64::from(i) + 0.5) / 50.0);
        let y = 124.0 + 4.0 * f64::from(i);
        let _ = writeln!(o, "<rect x=\"840\" y=\"{y}\" width=\"24\" height=\"4.5\" fill=\"{c}\"/>");
    }
    if r.endless_peak {
        let _ =
            writeln!(o, "<rect x=\"840\" y=\"342\" width=\"24\" height=\"18\" fill=\"{OVER}\"/>");
    }
    for (_, t) in &tri {
        let p = t.map(|v| put(x[v]));
        let c = colour(t.iter().map(|&v| r.vm[v]).sum::<f64>() / 3.0 / top);
        let _ = writeln!(
            o,
            "<path d=\"M{:.1} {:.1}L{:.1} {:.1}L{:.1} {:.1}Z\" fill=\"{c}\" stroke=\"{c}\" \
             stroke-width=\".6\"/>",
            p[0][0], p[0][1], p[1][0], p[1][1], p[2][0], p[2][1]
        );
    }
    for c in &a.body.curves {
        let mut d = String::new();
        for (i, &v) in c.v.iter().enumerate() {
            let p = put(a.body.p[v]);
            let _ = write!(d, "{}{:.1} {:.1}", if i == 0 { "M" } else { "L" }, p[0], p[1]);
        }
        let _ = writeln!(
            o,
            "<path d=\"{d}\" fill=\"none\" stroke=\"#666\" stroke-width=\".7\" \
             stroke-dasharray=\"4 3\"/>"
        );
    }
    o + "</svg>\n"
}
