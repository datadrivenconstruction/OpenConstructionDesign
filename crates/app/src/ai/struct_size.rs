// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rules of preliminary sizing: which section carries a span and a load, how large a footing and
//! how many piles a column needs, how many bars a section takes. One utilisation per rule, the
//! largest governs. Strengths are ordinary ones of no particular code; every caller repeats
//! [`PRELIMINARY`] and the assumptions with its result.

use super::member_fit::{steel, up, Stuff, HEA_DEEP, HEB, IPE};
use ddc_geom::section_props::of_shape;
use ddc_model::MemberShape;

/// The words every sized result carries.
pub(super) const PRELIMINARY: &str = "Preliminary sizing, not a code verification and not a structural check: a structural engineer must check it. Not covered: punching and deflection of slabs (flat slabs on columns above all), creep of timber, fire, stability against wind, moments at edge and corner columns.";

/// Steel yield strength, kN/m2, the part of it bending may use between lateral supports, and E.
const FY: f64 = 235e3;
const LTB: f64 = 0.8;
const E_STEEL: f64 = 210e6;
const G_STEEL: f64 = 81e6;
/// Timber: bending, compression along the grain and shear, and E. Own cautious values for a load
/// that stays on for years and for cracked wood, not taken from a standard.
const FM: f64 = 11e3;
const FC0: f64 = 10e3;
const FV: f64 = 1.2e3;
/// Shear a concrete footing without stirrups takes, kN/m2: along a line at its effective depth
/// from the column, and around it at half that. Own cautious values.
const TAU_LINE: f64 = 350.0;
const TAU_RING: f64 = 700.0;
/// Cover and half a bar under the effective depth of a footing, m.
const UNDER_D: f64 = 0.08;
/// A deeper footing is refused: piles, a raft or a pedestal are the answer there.
pub(super) const DEEPEST: f64 = 2.5;
const E_TIMBER: f64 = 11e6;
/// Concrete: mean stress a column works at, bending M/(b d2) and shear V/(b d), kN/m2.
const SIGMA_C: f64 = 12e3;
const MU_C: f64 = 4e3;
const TAU_C: f64 = 3e3;
/// Reinforcing steel design strength, kN/m2.
const FYD: f64 = 435e3;

/// The rules above in words, for the materials that were sized.
pub(super) fn rules(kinds: &[Stuff]) -> Vec<String> {
    let mut out = vec![];
    if kinds.contains(&Stuff::Steel) {
        out.push("steel: yield 235 MPa, 0.8 of it in bending, deflection span/250, columns by buckling with slenderness up to 150; a beam under a drawn slab is taken as held sideways by it, every other one bends by 1 / (1/My + 1/Mcr) with the elastic lateral buckling moment Mcr (warping left out) between the members that meet it".to_string());
    }
    if kinds.contains(&Stuff::Concrete) {
        out.push("concrete: cylinder strength 30 MPa, columns at 12 MPa on the gross section, beams M/(b d2) up to 4 MPa, V/(b d) up to 3 MPa, depth at least span/18".to_string());
    }
    if kinds.contains(&Stuff::Timber) {
        out.push("timber: glulam, own cautious values for permanent load and cracks: 11 MPa bending, 10 MPa compression, 1.2 MPa shear; deflection span/300 without creep, columns by buckling with slenderness up to 120".to_string());
    }
    out
}

/// What a section must carry: design moment kNm, shear and axial force kN, the characteristic
/// moment the deflection follows, span (or buckling length) m.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Demand {
    pub column: bool,
    pub l: f64,
    pub m: f64,
    pub v: f64,
    pub n: f64,
    pub mk: f64,
    /// Deflection of a simple span the member has (frames with stiff knees: 0.6).
    pub bend: f64,
    /// Length of a beam that nothing holds sideways, m; 0 under a slab.
    pub free: f64,
}

/// Elastic deflection of the section under the characteristic moment, mm; None for concrete,
/// whose cracked stiffness is not worked out here.
pub(super) fn sag_mm(stuff: Stuff, s: &MemberShape, d: &Demand) -> Option<f64> {
    let e = match stuff {
        Stuff::Steel => E_STEEL,
        Stuff::Timber => E_TIMBER,
        Stuff::Concrete => return None,
    };
    Some(5.0 / 48.0 * d.mk * d.bend * d.l * d.l / (e * of_shape(s).iy.max(1e-12)) * 1000.0)
}

/// How much of a section the demand uses and what governs; above 1 it does not pass.
pub(super) fn use_of(stuff: Stuff, s: &MemberShape, d: &Demand) -> (f64, &'static str) {
    let p = of_shape(s);
    let (b, h) = s.size();
    let w = p.wy.max(1e-9);
    let i = p.iy.max(1e-12);
    let thin = p.iy.min(p.iz).max(1e-12);
    let slender = d.l / (thin / p.area.max(1e-9)).sqrt();
    let axial = |f: f64, e: f64| buckling(d.n, d.l, p.area, thin, f, e);
    let sag = |e: f64, limit: f64| 5.0 / 48.0 * d.mk * d.bend * d.l * d.l / (e * i) / (d.l / limit).max(1e-9);
    let all: Vec<(f64, &'static str)> = match (stuff, d.column) {
        (Stuff::Steel, true) => vec![
            (axial(FY / 1.1, E_STEEL / 1.1) + d.m / (w * FY), if d.m > 0.0 { "axial force and frame moment" } else { "buckling" }),
            (slender / 150.0, "slenderness"),
        ],
        (Stuff::Steel, false) => vec![
            (d.m / (w * FY * LTB), "bending"),
            (lateral(&p, d), "lateral buckling"),
            (sag(E_STEEL, 250.0), "deflection"),
            (d.v / (shear_area(s) * FY / 3f64.sqrt()), "shear"),
            // stiff knees allow a shallower beam
            (d.l / h / if d.bend < 1.0 { 50.0 } else { 35.0 }, "depth"),
        ],
        (Stuff::Timber, true) => vec![(axial(FC0, E_TIMBER / 1.5) + d.m / (w * FM), "buckling"), (slender / 120.0, "slenderness")],
        (Stuff::Timber, false) => vec![
            (d.m / (w * FM), "bending"),
            (sag(E_TIMBER, 300.0), "deflection"),
            (1.5 * d.v / (p.area * FV), "shear"),
            (d.l / h / 28.0, "depth"),
        ],
        (Stuff::Concrete, true) => vec![
            // a round section has 0.59 of the section modulus of the square around it
            (
                d.n / (p.area * SIGMA_C)
                    + d.m
                        / (MU_C
                            * b
                            * h
                            * h
                            * if matches!(s, MemberShape::Circle { .. }) {
                                0.589
                            } else {
                                1.0
                            }),
                "axial force",
            ),
            (d.l / b.min(h) / 20.0, "slenderness"),
        ],
        (Stuff::Concrete, false) => {
            let eff = (h - 0.05).max(0.05);
            vec![(d.m / (b * eff * eff * MU_C), "bending"), (d.v / (b * eff * TAU_C), "shear"), (d.l / h / 18.0, "depth")]
        }
    };
    all.into_iter().fold((0.0, "nothing"), |a, x| if x.0 > a.0 { x } else { a })
}

/// The bending of a beam nothing holds sideways: its moment against 0.8 of 1 / (1/My + 1/Mcr),
/// yield and elastic critical moment in series (the beam uniformly bent, held at its ends, warping
/// left out: Timoshenko and Gere, Theory of Elastic Stability). It never passes either of them.
fn lateral(p: &ddc_geom::section_props::SectionProps, d: &Demand) -> f64 {
    if d.free <= 0.0 {
        return 0.0;
    }
    let critical =
        std::f64::consts::PI / d.free * (E_STEEL * p.iz.min(p.iy) * G_STEEL * p.j).max(0.0).sqrt();
    let yields = p.wy.max(1e-9) * FY;
    d.m / LTB * (1.0 / yields + 1.0 / critical.max(1e-9))
}

/// Rankine: squash and Euler loads in series.
fn buckling(n: f64, l: f64, area: f64, i: f64, f: f64, e: f64) -> f64 {
    n / (area * f) + n * l * l / (std::f64::consts::PI.powi(2) * e * i)
}

fn shear_area(s: &MemberShape) -> f64 {
    let h = s.size().1;
    match *s {
        MemberShape::Tube { t, .. } => 2.0 * t * h,
        MemberShape::Pipe { .. } => s.area() * 0.6,
        _ => s.web_flange().map_or(s.area() * 0.8, |w| w.0 * h),
    }
}

pub(super) type Section = (String, MemberShape, String);

/// The sections of a family from small to large; `like` keeps its shape (hollow, round, width).
fn series(stuff: Stuff, column: bool, like: &MemberShape) -> Vec<Section> {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let rect = |word: &str, b: f64, h: f64, mat: &str| (format!("{word} {}x{}", mm(b), mm(h)), MemberShape::Rect { b, h }, mat.to_string());
    let round = |word: &str, d: f64, mat: &str| (format!("{word} D{}", mm(d)), MemberShape::Circle { d }, mat.to_string());
    let steps = |from: i64, to: i64, by: i64| (0..=(to - from) / by).map(move |i| (from + i * by) as f64 / 1000.0);
    match (stuff, column, like) {
        (Stuff::Steel, true, MemberShape::Tube { .. }) => [(100, 5), (120, 6), (140, 6), (160, 8), (180, 8), (200, 10), (250, 10), (300, 12), (350, 14), (400, 16)]
            .into_iter()
            .map(|(a, t)| {
                let (s, w) = (a as f64 / 1000.0, t as f64 / 1000.0);
                (format!("SHS {a}x{a}x{t}"), MemberShape::Tube { h: s, b: s, t: w }, "Steel".to_string())
            })
            .collect(),
        (Stuff::Steel, true, MemberShape::Pipe { .. }) => pipes(),
        (Stuff::Steel, true, _) => HEB.iter().map(|h| steel(format!("HEB {h}"))).collect(),
        (Stuff::Steel, false, _) => {
            let deep = HEA_DEEP.iter().map(|h| steel(format!("HEA {h}")));
            IPE.iter().filter(|h| **h >= 160).map(|h| steel(format!("IPE {h}"))).chain(deep).collect()
        }
        (Stuff::Concrete, true, MemberShape::Circle { .. }) => steps(300, 1500, 50).map(|d| round("Concrete", d, "Concrete")).collect(),
        (Stuff::Concrete, true, _) => steps(300, 1500, 50).map(|s| rect("Concrete", s, s, "Concrete")).collect(),
        (Stuff::Concrete, false, _) => steps(300, 1800, 50).map(|h| rect("Concrete", up((h / 2.0).max(0.25), 0.05), h, "Concrete")).collect(),
        (Stuff::Timber, true, MemberShape::Circle { .. }) => steps(160, 600, 20).map(|d| round("Glulam", d, "Timber")).collect(),
        (Stuff::Timber, true, _) => steps(120, 600, 40).map(|s| rect("Glulam", s, s, "Timber")).collect(),
        (Stuff::Timber, false, _) => steps(160, 2000, 40)
            .map(|h| {
                let b = if h <= 0.28 {
                    0.1
                } else if h <= 0.48 {
                    0.14
                } else if h <= 1.0 {
                    0.2
                } else {
                    0.24
                };
                rect("Glulam", b, h, "Timber")
            })
            .collect(),
    }
}

fn pipes() -> Vec<Section> {
    [(88.9, 5.0), (114.3, 6.0), (139.7, 6.0), (168.3, 8.0), (193.7, 8.0), (219.1, 10.0), (273.0, 10.0), (323.9, 12.5), (406.4, 12.5)]
        .into_iter()
        .map(|(d, t): (f64, f64)| (format!("CHS {d}x{t}"), MemberShape::Pipe { d: d / 1000.0, t: t / 1000.0 }, "Steel".to_string()))
        .collect()
}

/// A sized section: what to use, how much of it the worst member needs and what governs.
#[derive(Clone, Debug)]
pub(super) struct Sized {
    pub section: Section,
    pub used: f64,
    pub by: &'static str,
}

/// The smallest section of the family that passes every demand; the largest, above 1, when none
/// does.
pub(super) fn smallest(stuff: Stuff, like: &MemberShape, demands: &[Demand]) -> Option<Sized> {
    let column = demands.first()?.column;
    let worst = |s: &MemberShape| demands.iter().map(|d| use_of(stuff, s, d)).fold((0.0, "nothing"), |a, x| if x.0 > a.0 { x } else { a });
    let mut last = None;
    for section in series(stuff, column, like) {
        let (used, by) = worst(&section.1);
        last = Some(Sized { section, used, by });
        if used <= 1.0 {
            break;
        }
    }
    last
}

/// A brace of `l` metres held at its ends: tension or slenderness up to 180 (steel), 150 (timber).
pub(super) fn brace_section(stuff: Stuff, l: f64) -> Section {
    if stuff == Stuff::Timber {
        let s = up((l / 43.0).max(0.12), 0.02);
        let mm = (s * 1000.0).round() as i64;
        return (format!("Glulam {mm}x{mm}"), MemberShape::Rect { b: s, h: s }, "Timber".to_string());
    }
    let all = pipes();
    let fits = |s: &MemberShape| {
        let p = of_shape(s);
        l / (p.iy / p.area.max(1e-9)).sqrt() <= 180.0
    };
    let k = all.iter().position(|s| fits(&s.1)).unwrap_or(all.len() - 1);
    all[k].clone()
}

/// How much of a brace of `l` metres the design axial force `n` kN uses, pressed or pulled.
pub(super) fn brace_use(stuff: Stuff, s: &MemberShape, l: f64, n: f64) -> f64 {
    let p = of_shape(s);
    let (f, e) = if stuff == Stuff::Timber { (FC0, E_TIMBER / 1.5) } else { (FY / 1.1, E_STEEL / 1.1) };
    buckling(n, l, p.area.max(1e-9), p.iy.min(p.iz).max(1e-12), f, e)
}

/// A brace of `l` metres for the design axial force `n` kN: the section of the slenderness rule
/// or the first larger one that carries it; the largest when none does.
pub(super) fn brace_loaded(stuff: Stuff, l: f64, n: f64) -> Section {
    let base = brace_section(stuff, l);
    let passes = |s: &MemberShape| brace_use(stuff, s, l, n) <= 1.0;
    if n <= 0.0 || passes(&base.1) {
        return base;
    }
    if stuff == Stuff::Timber {
        let from = base.1.size().0;
        let side = (1..60).map(|k| from + 0.02 * k as f64).find(|s| passes(&MemberShape::Rect { b: *s, h: *s })).unwrap_or(from + 1.18);
        let side = (side * 1e4).round() / 1e4;
        let mm = (side * 1000.0).round() as i64;
        return (format!("Glulam {mm}x{mm}"), MemberShape::Rect { b: side, h: side }, "Timber".to_string());
    }
    let all = pipes();
    let from = all.iter().position(|s| s.0 == base.0).unwrap_or(0);
    all[from..].iter().find(|s| passes(&s.1)).unwrap_or(&all[all.len() - 1]).clone()
}

/// Rounded up to a step, the step's own error aside.
fn to(v: f64, step: f64) -> f64 {
    (up(v, step) * 1e6).round() / 1e6
}

/// The load a footing's shear is checked for: its characteristic load with the factor.
pub(super) fn factored(n: f64) -> f64 {
    n * super::struct_load::Loads::default().factor
}

/// Side and depth of a square pad for `n` kN (characteristic) on soil that bears `soil` kPa: the area
/// with a tenth for the pad's own weight, the depth of [`pad_depth`].
pub(super) fn pad(n: f64, soil: f64, column: f64) -> (f64, f64) {
    let side = to((1.1 * n / soil).max(0.0).sqrt(), 0.1)
        .max(to(column + 0.3, 0.1))
        .max(0.8);
    (side, pad_depth(side, column, factored(n)))
}

/// Half of what the pad stands out beyond the column, 0.4 m at least, and as much more as shear
/// along a line and around the column ask for under `design` kN. Above [`DEEPEST`] the caller refuses.
pub(super) fn pad_depth(side: f64, column: f64, design: f64) -> f64 {
    let q = design / (side * side);
    let out = ((side - column) / 2.0).max(0.0);
    let holds = |d: f64| {
        let line = q * (out - d).max(0.0) / d;
        let around = (column + d).min(side);
        let ring = q * (side * side - around * around) / (4.0 * around * d);
        line <= TAU_LINE && ring <= TAU_RING
    };
    let least = to((out / 2.0).max(0.4), 0.05);
    let h = (0..200)
        .map(|k| least + 0.05 * k as f64)
        .find(|h| holds(h - UNDER_D));
    to(h.unwrap_or(least + 10.0), 0.05)
}

/// Depth of a combined footing `len` by `width` for shear along its length: `at` are the columns
/// (distance from its end, factored load, column width), the soil pressure linear under them. As a
/// beam without stirrups, along lines beside every column, and in punching around each of them.
pub(super) fn long_depth(len: f64, width: f64, at: &[(f64, f64, f64)], aside: f64) -> f64 {
    let total: f64 = at.iter().map(|c| c.1).sum();
    let off = at.iter().map(|c| c.0 * c.1).sum::<f64>() / total.max(1e-9) - len / 2.0;
    let shear = |x: f64| {
        let soil = total / len * (x + 12.0 * off / (len * len) * (x * x - len * x) / 2.0);
        (soil - at.iter().filter(|c| c.0 < x).map(|c| c.1).sum::<f64>()).abs()
    };
    // at the effective depth from a face, no farther than half way to the next column
    // around each column at half the depth, its own load less the soil inside; a side shared with
    // a column nearer than the depth is not counted
    // only the sides of the control square that lie in the concrete count; `aside` is how far the
    // columns stand off the middle line
    let punches = |d: f64, c: &(f64, f64, f64)| {
        let a = c.2 + d;
        let ends = [c.0 - a / 2.0, c.0 + a / 2.0];
        let flanks = [aside - a / 2.0, aside + a / 2.0];
        let long = ends[1].min(len) - ends[0].max(0.0);
        let cross = flanks[1].min(width / 2.0) - flanks[0].max(-width / 2.0);
        let along = flanks.iter().filter(|y| y.abs() < width / 2.0).count() as f64;
        let near = |way: f64| {
            at.iter().any(|o| {
                let gap = (o.0 - c.0) * way - (o.2 + c.2) / 2.0;
                (o.0 - c.0) * way > 0.0 && gap < d
            })
        };
        let across = [(ends[0], -1.0), (ends[1], 1.0)]
            .iter()
            .filter(|(x, way)| *x > 0.0 && *x < len && !(along > 0.0 && near(*way)))
            .count() as f64;
        let line = across * cross + along * long;
        let soil = total / len * (1.0 + 12.0 * off * (c.0 - len / 2.0) / (len * len)) / width;
        line <= 0.0 || c.1 - soil * long * cross <= TAU_RING * line * d
    };
    let holds = |d: f64| {
        at.iter().all(|c| {
            punches(d, c)
                && [-1.0, 1.0].iter().all(|way| {
                    let face = c.0 + way * c.2 / 2.0;
                    let gaps = at.iter().map(|o| (o.0 - way * o.2 / 2.0 - face) * way);
                    let gap = gaps.filter(|g| *g > 0.0).fold(f64::INFINITY, f64::min);
                    let x = face + way * d.min(gap / 2.0);
                    x <= 0.0 || x >= len || shear(x) <= TAU_LINE * width * d
                })
        })
    };
    let h = (0..200)
        .map(|k| 0.4 + 0.05 * k as f64)
        .find(|h| holds(h - UNDER_D));
    to(h.unwrap_or(10.4), 0.05)
}

/// Depth of a pile cap under `design` kN on a column `column` wide, its piles at `piles` from the
/// column axis, `w` by `b` in plan: `least` or as much more as the piles outside a line at the
/// effective depth from the column, and outside a ring at half of it, ask for in shear.
pub(super) fn cap_depth(
    design: f64,
    column: f64,
    piles: &[(f64, f64)],
    (w, b): (f64, f64),
    least: f64,
) -> Option<f64> {
    let each = design / piles.len().max(1) as f64;
    let holds = |d: f64| {
        let line = |at: fn(&(f64, f64)) -> f64, across: f64| {
            let past = |sign: f64| {
                piles
                    .iter()
                    .filter(|p| at(p) * sign > column / 2.0 + d + 1e-9)
                    .count() as f64
            };
            past(1.0).max(past(-1.0)) * each / (across * d)
        };
        let half = (column + d) / 2.0;
        let outside = piles
            .iter()
            .filter(|p| p.0.abs() > half + 1e-9 || p.1.abs() > half + 1e-9)
            .count() as f64;
        line(|p| p.0, b) <= TAU_LINE
            && line(|p| p.1, w) <= TAU_LINE
            && outside * each / (8.0 * half * d) <= TAU_RING
    };
    (0..)
        .map(|k| least + 0.05 * k as f64)
        .take_while(|h| *h <= DEEPEST)
        .find(|h| holds(h - UNDER_D - 0.02))
        .map(|h| to(h, 0.05))
}

/// Peak over mean soil pressure under a footing `len` long with `loads` (distance from one end, kN).
pub(super) fn peak_factor(len: f64, loads: &[(f64, f64)]) -> f64 {
    let n: f64 = loads.iter().map(|l| l.1).sum();
    if n <= 0.0 || len <= 0.0 {
        return 1.0;
    }
    let e = (loads.iter().map(|l| l.0 * l.1).sum::<f64>() / n - len / 2.0).abs().min(0.45 * len);
    if e <= len / 6.0 {
        1.0 + 6.0 * e / len
    } else {
        4.0 * len / (3.0 * (len - 2.0 * e))
    }
}

/// Width and depth of a strip for `n` kN per metre under a wall `t` thick.
pub(super) fn strip(n: f64, soil: f64, t: f64) -> (f64, f64) {
    let w = to(1.1 * n / soil, 0.1).max(to(t + 0.2, 0.1)).max(0.5);
    // shear along a line at the effective depth from the wall: q (out - d) <= TAU_LINE d
    let (q, out) = (factored(n) / w, (w - t) / 2.0);
    let shear = q * out / (TAU_LINE + q) + UNDER_D;
    (w, to(out.max(0.4).max(shear), 0.05))
}

/// Load one bored pile takes, kN: shaft 40 kPa and foot 1500 kPa, half of the sum.
pub(super) fn pile_load(d: f64, l: f64) -> f64 {
    use std::f64::consts::PI;
    (40.0 * PI * d * l + 1500.0 * PI * d * d / 4.0) / 2.0
}

/// Rows and columns of the pile group for `n` kN, two piles at least.
pub(super) fn pile_grid(n: f64, each: f64) -> (usize, usize) {
    let need = ((1.1 * n / each).ceil() as usize).max(2);
    (1..=need)
        .flat_map(|r| (r..=need).map(move |c| (r, c)))
        .filter(|(r, c)| r * c >= need && *c <= r + 1)
        .min_by_key(|(r, c)| (r * c, c - r))
        .unwrap_or((1, need))
}

/// Bar diameters a group uses, mm.
const BARS: [i64; 7] = [12, 14, 16, 20, 25, 28, 32];

pub(super) fn bar_area(mm: i64) -> f64 {
    std::f64::consts::PI * (mm as f64 / 1000.0).powi(2) / 4.0
}

/// Steel area of bars, m2, for a design moment `m` kNm at the effective depth `d`.
pub(super) fn steel_for(m: f64, d: f64) -> f64 {
    m / (0.9 * d.max(0.05) * FYD)
}

/// Number and diameter (mm) of bars in one layer of a beam `b` wide that give `area` m2.
pub(super) fn beam_bars(area: f64, b: f64) -> (usize, i64) {
    for mm in BARS {
        let d = mm as f64 / 1000.0;
        let most = (((b - 0.08 + 0.03) / (d + 0.03)).floor() as usize).max(2);
        let need = ((area / bar_area(mm)).ceil() as usize).max(2);
        if need <= most {
            return (need, mm);
        }
    }
    let d = 0.032;
    ((((b - 0.05) / (d + 0.03)).floor() as usize).max(2), 32)
}

/// Steel area, m2, a column needs: 1 % of the section or the axial force beyond the concrete's share.
pub(super) fn column_steel(b: f64, h: f64, n: f64) -> f64 {
    (0.01 * b * h).max((n - 0.45 * 20e3 * b * h) / FYD)
}

/// Bars per face (corners counted) and diameter (mm) of a column that give 1 % of the section or
/// what the axial force beyond the concrete's share needs.
pub(super) fn column_bars(b: f64, h: f64, n: f64) -> (usize, i64) {
    let area = column_steel(b, h, n);
    let per = ((b.max(h) / 0.25).ceil() as usize + 1).clamp(2, 7);
    for k in per..=8 {
        let total = (4 * k - 4) as f64;
        for mm in [16, 20, 25, 28, 32] {
            if total * bar_area(mm) >= area {
                return (k, mm);
            }
        }
    }
    (8, 32)
}

/// Steel per metre of width, m2/m, in one direction of a pile cap under a column `c` wide that
/// carries `n` kN: the tie of the struts from the column to the piles, whose axes lie `arms` from
/// the column's in that direction, over 0.9 of the effective depth `d`, spread over the `width`.
pub(super) fn cap_steel(n: f64, arms: &[f64], c: f64, d: f64, width: f64) -> f64 {
    let side = |sign: f64| arms.iter().map(|a| (a * sign).max(0.0)).sum::<f64>();
    let moment = n * side(1.0).max(side(-1.0)) / arms.len().max(1) as f64 - n * c / 8.0;
    steel_for(moment.max(0.0), d) / width.max(0.3)
}

/// Bars of a bored pile of diameter `d` for `share` of its section, its cage `cover` inside:
/// number and diameter (mm), six at least, two diameters apart at least.
pub(super) fn pile_bars(d: f64, share: f64, cover: f64) -> Option<(usize, i64)> {
    let need = share * std::f64::consts::PI * d * d / 4.0;
    [16i64, 20, 25, 28, 32].into_iter().find_map(|mm| {
        let bar = mm as f64 / 1000.0;
        let k = ((need / bar_area(mm) - 1e-9).ceil() as usize).max(6);
        let round = std::f64::consts::PI * (d - 2.0 * cover - bar);
        (round / k as f64 >= 3.0 * bar).then_some((k, mm))
    })
}

/// Diameter (mm) and spacing (m) of a mesh giving `area` m2 of steel per metre.
pub(super) fn mesh(area: f64) -> (i64, f64) {
    for mm in [8, 10, 12, 14, 16, 20, 25] {
        for s in [0.2, 0.15, 0.1] {
            if bar_area(mm) / s >= area && !(mm >= 14 && s < 0.12) {
                return (mm, s);
            }
        }
    }
    (25, 0.1)
}

/// The column grid under a raft along `axis`: the longest span over the narrowest bay across it
/// (the larger of both directions, at least 1) and the longest span. `None` when the columns do
/// not form a full grid of two rows both ways: no bay can be read then.
pub(super) fn raft_bay(cols: &[(f64, f64)], axis: (f64, f64)) -> Option<(f64, f64, f64)> {
    const SAME: f64 = 0.3;
    let n = axis.0.hypot(axis.1).max(1e-9);
    let u = (axis.0 / n, axis.1 / n);
    let at: Vec<(f64, f64)> = cols.iter().map(|p| (p.0 * u.0 + p.1 * u.1, p.1 * u.0 - p.0 * u.1)).collect();
    let lines = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < SAME);
        v
    };
    let (xs, ys) = (lines(at.iter().map(|p| p.0).collect()), lines(at.iter().map(|p| p.1).collect()));
    let taken: std::collections::HashSet<(usize, usize)> = at
        .iter()
        .filter_map(|p| Some((xs.iter().position(|x| (x - p.0).abs() < SAME)?, ys.iter().position(|y| (y - p.1).abs() < SAME)?)))
        .collect();
    if xs.len() < 2 || ys.len() < 2 || taken.len() != xs.len() * ys.len() {
        return None;
    }
    let ends = |v: &[f64]| v.windows(2).map(|w| w[1] - w[0]).fold((f64::MAX, 0.0f64), |a, g| (a.0.min(g), a.1.max(g)));
    let ((ax, bx), (ay, by)) = (ends(&xs), ends(&ys));
    Some(((bx / ay).max(by / ax).max(1.0), bx.max(by), ax.min(ay)))
}

/// The moment per metre of a raft mesh: from the factored load `p` of the heaviest column and
/// the bay ratio `r`, never under q L2 / 6 of the mean pressure `q` over the longest span `l`,
/// which a raft of one or two bays needs, nor under the cantilever of the overhang `c`: the column
/// strip, half the `narrow` spacing wide, takes 3/4 of it from a width of half that spacing and `c`.
pub(super) fn raft_moment(p: f64, r: f64, q: f64, l: f64, c: f64, narrow: f64) -> f64 {
    let strip = 1.5 * (0.5 + c / narrow.max(0.1)).max(1.0);
    (p * r / 5.0).max(q * l * l / 6.0).max(strip * q * c * c / 2.0)
}

/// How far the raft outline reaches beyond the outer columns, the most in either direction of `axis`.
pub(super) fn raft_overhang(ring: &[(f64, f64)], cols: &[(f64, f64)], axis: (f64, f64)) -> f64 {
    let n = axis.0.hypot(axis.1).max(1e-9);
    let u = (axis.0 / n, axis.1 / n);
    let ends = |v: &[(f64, f64)], d: (f64, f64)| {
        v.iter().map(|p| p.0 * d.0 + p.1 * d.1).fold((f64::MAX, f64::MIN), |a, x| (a.0.min(x), a.1.max(x)))
    };
    [u, (-u.1, u.0)].into_iter().fold(0.0, |most, d| {
        let (ring, cols) = (ends(ring, d), ends(cols, d));
        most.max(cols.0 - ring.0).max(ring.1 - cols.1)
    })
}

/// The most steel one mesh holds, m2 per metre.
pub(super) fn most_mesh() -> f64 {
    bar_area(25) / 0.1
}

/// Two-leg stirrups for a factored shear `v` (kN) in a web `b` wide at effective depth `d`, by a
/// 45 degree truss: the diameter and the widest spacing that carries it. `None` when the concrete
/// strut of the section is over its limit, or D12 at 75 mm does not carry it.
pub(super) fn stirrups(v: f64, b: f64, d: f64) -> Option<(i64, f64)> {
    // the sizing's depth is h - 0.05, a centimetre more than the one used here
    if v > TAU_C * b * (d + 0.01) {
        return None;
    }
    [8, 10, 12].into_iter().find_map(|mm| {
        let s = 2.0 * bar_area(mm) * 0.9 * d * FYD / v.max(1.0);
        // and never under 0.09 % of the web
        let s = s.min(2.0 * bar_area(mm) / (0.0009 * b));
        let s = (s / 0.025 + 1e-9).floor() * 0.025;
        (s >= 0.075 - 1e-9).then_some((mm, s))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raft_mesh_follows_bays_and_spans() {
        let grid = |xs: &[f64], ys: &[f64]| -> Vec<(f64, f64)> { xs.iter().flat_map(|x| ys.iter().map(move |y| (*x, *y))).collect() };
        // q = 25 kN/m2, kNm/m: P r / 5 or q L2 / 6, whichever is more
        for (xs, ys, p, want) in [
            // three bays of 6 m each way, P = 900: 180 over 150
            (&[0.0, 6.0, 12.0, 18.0][..], &[0.0, 6.0, 12.0, 18.0][..], 900.0, 180.0),
            // exactly two bays, middle column 1406 kN: 281 over 150
            (&[0.0, 6.0, 12.0], &[0.0, 6.0, 12.0], 1406.25, 281.25),
            // one bay, four columns of 225 kN: 45 under 150
            (&[0.0, 6.0], &[0.0, 6.0], 225.0, 150.0),
            // 9 x 6 m: r = 1.5, 405 over 337.5
            (&[0.0, 9.0, 18.0], &[0.0, 6.0, 12.0], 1350.0, 405.0),
            // spans 6 and 9 m over 6 m: r = 1.5, 436 over 337.5
            (&[0.0, 6.0, 15.0], &[0.0, 6.0], 1453.125, 435.9375),
            // two rows 20 m apart, columns at 6 m: r = 3.33, 1000 under 1666.7
            (&[0.0, 6.0, 12.0], &[0.0, 20.0], 1500.0, 25.0 * 400.0 / 6.0),
        ] {
            let (r, l, n) = raft_bay(&grid(xs, ys), (1.0, 0.0)).unwrap();
            assert!((raft_moment(p, r, 25.0, l, 0.0, n) - want).abs() < 1e-6, "{r} {l}");
        }
        // a single row, two columns, an L of three: no bay
        for bad in [&[(0.0, 0.0), (6.0, 0.0), (12.0, 0.0)][..], &[(0.0, 0.0), (6.0, 6.0)], &[(0.0, 0.0), (4.0, 0.0), (0.0, 8.0)]] {
            assert!(raft_bay(bad, (1.0, 0.0)).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn stirrups_carry_the_shear() {
        // Asw fyd 0.9 d / V with d = 0.44 m: D8 at 150 carries 115 kN only
        assert_eq!(stirrups(100.0, 0.5, 0.44).map(|x| (x.0, (x.1 * 1e3).round())), Some((8, 150.0)));
        assert_eq!(stirrups(200.0, 0.5, 0.44).map(|x| (x.0, (x.1 * 1e3).round())), Some((8, 75.0)));
        assert_eq!(stirrups(400.0, 0.5, 0.44).map(|x| (x.0, (x.1 * 1e3).round())), Some((12, 75.0)));
        assert!(stirrups(1000.0, 0.5, 0.44).is_none());
        // a 300 mm web: 3 MPa x 0.3 x 0.45 = 405 kN is all its concrete takes
        assert!(stirrups(410.0, 0.3, 0.44).is_none());
        assert!(stirrups(400.0, 0.3, 0.44).is_some());
        // a 2 m web with little shear: 0.09 % is 1800 mm2/m, D8 would stand at 56 mm, D10 at 87
        assert_eq!(stirrups(50.0, 2.0, 0.44).map(|x| (x.0, (x.1 * 1e3).round())), Some((10, 75.0)));
    }

    #[test]
    fn a_raft_overhang_is_a_cantilever() {
        let cols = [(0.0, 0.0), (4.0, 0.0), (0.0, 4.0), (4.0, 4.0)];
        let ring = [(-1.0, -0.5), (10.0, -0.5), (10.0, 4.5), (-1.0, 4.5)];
        assert!((raft_overhang(&ring, &cols, (1.0, 0.0)) - 6.0).abs() < 1e-9);
        // q = 25, c = 6 m: q c2 / 2 = 450 kNm/m; strip factor 1.5 x (0.5 + 6 / 4) = 3, so 1350,
        // against q L2 / 6 = 67 and P r / 5 = 45
        assert!((raft_moment(225.0, 1.0, 25.0, 4.0, 6.0, 4.0) - 1350.0).abs() < 1e-6);
        // c = 1 m: 1.5 x 12.5 = 18.75, under q L2 / 6 = 66.7
        assert!((raft_moment(225.0, 1.0, 25.0, 4.0, 1.0, 4.0) - 25.0 * 16.0 / 6.0).abs() < 1e-6);
    }

    const I: MemberShape = MemberShape::Rect { b: 0.2, h: 0.3 };

    fn beam(l: f64, w: f64) -> Demand {
        let mk = w * l * l / 8.0;
        Demand {
            column: false,
            l,
            m: 1.4 * mk,
            v: 1.4 * w * l / 2.0,
            n: 0.0,
            mk,
            bend: 1.0,
            free: 0.0,
        }
    }

    #[test]
    fn a_beam_grows_with_span_and_load() {
        let h = |l: f64, w: f64, s: Stuff| smallest(s, &I, &[beam(l, w)]).unwrap();
        for s in [Stuff::Steel, Stuff::Concrete, Stuff::Timber] {
            let (a, b, c) = (h(5.0, 10.0, s), h(8.0, 10.0, s), h(8.0, 30.0, s));
            let d = |x: &Sized| x.section.1.size().1;
            assert!(d(&a) < d(&b) && d(&b) < d(&c), "{s:?}: {} {} {}", a.section.0, b.section.0, c.section.0);
            assert!(c.used <= 1.0, "{s:?} {}", c.used);
        }
        // 6 m at 25 kN/m: M = 157 kNm needs 840 cm3 at 188 MPa
        assert_eq!(h(6.0, 25.0, Stuff::Steel).section.0, "IPE 360");
        let none = smallest(Stuff::Steel, &I, &[beam(60.0, 60.0)]).unwrap();
        assert!(none.used > 1.0, "past the table the largest is returned with its overuse");
    }

    #[test]
    fn a_column_keeps_its_shape_and_passes_buckling() {
        let d = Demand { column: true, l: 4.0, n: 1500.0, ..Demand::default() };
        let heb = smallest(Stuff::Steel, &steel("HEB 200".into()).1, &[d]).unwrap();
        assert!(heb.section.0.starts_with("HEB "), "{}", heb.section.0);
        let shs = smallest(Stuff::Steel, &MemberShape::Tube { h: 0.1, b: 0.1, t: 0.005 }, &[d]).unwrap();
        assert!(shs.section.0.starts_with("SHS "), "{}", shs.section.0);
        let c = smallest(Stuff::Concrete, &MemberShape::Circle { d: 0.3 }, &[d]).unwrap();
        assert_eq!(c.section.0, "Concrete D400");
        let long = Demand { l: 9.0, ..d };
        assert!(smallest(Stuff::Steel, &I, &[long]).unwrap().section.1.area() > heb.section.1.area());
    }

    #[test]
    fn foundations_follow_the_load_and_the_soil() {
        assert_eq!(pad(1000.0, 150.0, 0.4), (2.8, 0.6));
        assert_eq!(pad(10.0, 150.0, 0.3), (0.8, 0.4));
        assert!(pad(1000.0, 300.0, 0.4).0 < 2.1);
        assert_eq!(strip(100.0, 150.0, 0.2).0, 0.8);
        assert_eq!(pile_grid(100.0, 400.0), (1, 2));
        assert_eq!(pile_grid(1300.0, 400.0), (2, 2));
        assert_eq!(pile_grid(3000.0, 400.0), (3, 3));
        assert!((pile_load(0.4, 12.0) - 395.8).abs() < 1.0, "{}", pile_load(0.4, 12.0));
    }

    #[test]
    fn a_footing_under_a_heavy_load_is_as_deep_as_its_shear_asks() {
        // 7100 kN on 500 kPa soil, 0.4 column: a 4.0 m pad; factored 9940 kN, q = 621 kPa. At
        // h = 1.45 (d = 1.37) the ring of side 1.77 holds 700 x 4 x 1.77 x 1.37 = 6790 of
        // 621 x (16 - 3.13) = 7990 kN, at h = 1.60 (d = 1.52, side 1.92) 8170 of 7650
        let (side, h) = pad(7100.0, 500.0, 0.4);
        assert_eq!(side, 4.0);
        assert!(h > 1.5 && h < 1.7, "{h}");
        assert!(
            pad_depth(4.3, 0.4, 60_000.0) > DEEPEST,
            "past the deepest footing"
        );
        // two piles 0.6 m from the column: at d >= 0.4 both are inside the line at d from its
        // face; the ring at d / 2 lets them in at d >= 0.8
        let piles = [(-0.6, 0.0), (0.6, 0.0)];
        let h = cap_depth(2800.0, 0.4, &piles, (2.0, 0.8), 0.6).unwrap();
        // at d = 0.75 the ring of side 1.15 around the column leaves both piles out and
        // holds 700 x 4 x 1.15 x 0.75 = 2415 of 2800 kN; at d = 0.80 both are inside it
        assert!((h - 0.9).abs() < 1e-9, "{h}");
        assert_eq!(
            cap_depth(100.0, 0.4, &piles, (2.0, 0.8), 0.6),
            Some(0.6),
            "a light cap keeps its depth"
        );
    }

    #[test]
    fn timber_is_taken_cautiously() {
        // 6 m, 10 kN/m: M = 63 kNm needs 5727 cm3 at 11 MPa, 4345 at 14.5: 140x560 to 200x440
        let d = beam(6.0, 10.0);
        let s = MemberShape::Rect { b: 0.14, h: 0.48 };
        let (used, by) = use_of(Stuff::Timber, &s, &d);
        assert!(
            used > 1.0,
            "{used} {by}: 140x480 has 5376 cm3 and carried it at 14.5 MPa"
        );
    }

    #[test]
    fn a_long_steel_beam_with_nothing_beside_it_buckles_sideways() {
        let s = steel("IPE 360".into()).1;
        let held = beam(6.0, 25.0);
        let free = Demand { free: 6.0, ..held };
        assert!(use_of(Stuff::Steel, &s, &held).0 <= 1.0);
        // Iz 1043 cm4, J 37.3 cm4: Mcr = pi / 6 x sqrt(2190 x 30.2) = 135 kNm, My = 904 x 0.235
        // = 212 kNm, 157.5 asked: 157.5 / 0.8 x (1 / 212 + 1 / 135) = 2.4
        let (used, by) = use_of(Stuff::Steel, &s, &free);
        assert_eq!(by, "lateral buckling");
        assert!((2.0..2.8).contains(&used), "{used}");
    }

    #[test]
    fn lateral_buckling_is_below_both_moments_where_they_meet() {
        // at the length where Mcr = My, 1 / (1/My + 1/Mcr) is half of My: a demand of 0.8 of
        // that, 0.4 My, uses the whole section
        let s = steel("IPE 360".into()).1;
        let p = of_shape(&s);
        let yields = p.wy * FY;
        let meet =
            std::f64::consts::PI / yields * (E_STEEL * p.iz.min(p.iy) * G_STEEL * p.j).sqrt();
        let d = Demand {
            l: meet,
            m: 0.4 * yields,
            free: meet,
            ..Demand::default()
        };
        let used = lateral(&p, &d);
        assert!((used - 1.0).abs() < 1e-9, "{used} at {meet} m");
    }

    #[test]
    fn a_combined_footing_holds_the_shear_along_its_length() {
        // 11.6 x 3.4 m, columns 1, 2, 1 m at 2.8, 5.8, 8.8 m with 980, 5600, 980 kN factored:
        // q = 651.7 kN/m. The clear way between two columns is 1.5 m, so past d = 0.75 the line
        // stays at x = 4.05: V = 651.7 x 4.05 - 980 = 1659 kN, held by 350 x 3.4 d from
        // d = 1.394: h = 1.5
        let h = long_depth(
            11.6,
            3.4,
            &[(2.8, 980.0, 1.0), (5.8, 5600.0, 2.0), (8.8, 980.0, 1.0)],
            0.0,
        );
        assert_eq!(h, 1.5);
    }

    #[test]
    fn each_column_of_a_combined_footing_punches_with_its_own_load() {
        // 12 x 6 m, 0.4 columns with 700, 5600, 700 kN: along it d = 1.02 is enough (h = 1.1).
        // Around the middle one, 97 kPa of soil inside: at d = 1.17 5600 - 240 = 5360 kN exceed
        // 700 x 4 x 1.57 x 1.17 = 5143, at d = 1.22 5345 are held by 5534: h = 1.3
        let h = long_depth(
            12.0,
            6.0,
            &[(2.0, 700.0, 0.4), (6.0, 5600.0, 0.4), (10.0, 700.0, 0.4)],
            0.0,
        );
        assert_eq!(h, 1.3);
    }

    #[test]
    fn a_column_at_the_end_of_a_footing_punches_on_the_sides_it_has() {
        // 12 x 6 m, 0.4 columns 0.3 m from both ends, 2000 kN each: along it h = 0.85 is enough.
        // The control square of side 0.4 + d passes the end: one side and two of 0.3 + side / 2.
        // At d = 0.87 they hold 700 x 3.14 x 0.87 = 1912 of 2000 - 65 kN, at d = 0.92 2086: h = 1.0
        let h = long_depth(12.0, 6.0, &[(0.3, 2000.0, 0.4), (11.7, 2000.0, 0.4)], 0.0);
        assert_eq!(h, 1.0);
    }

    #[test]
    fn unequal_columns_press_one_end_of_a_footing_harder() {
        assert!((peak_factor(4.0, &[(1.0, 500.0), (3.0, 500.0)]) - 1.0).abs() < 1e-9);
        // resultant at 1.5 of 4: e = 0.5, 1 + 6 e / l
        assert!((peak_factor(4.0, &[(1.0, 750.0), (3.0, 250.0)]) - 1.75).abs() < 1e-9);
        // past the kern, e = 1: only 3 m of the base press, 2 N / (3 B)
        assert!((peak_factor(4.0, &[(1.0, 100.0)]) - 8.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn bars_give_the_area_they_are_asked_for() {
        let (n, mm) = beam_bars(0.0012, 0.3);
        assert!(n as f64 * bar_area(mm) >= 0.0012 && n <= 6, "{n} of {mm}");
        let (k, mm) = column_bars(0.4, 0.4, 1000.0);
        assert!((4 * k - 4) as f64 * bar_area(mm) >= 0.0016);
        let (mm, s) = mesh(0.0005);
        assert!(bar_area(mm) / s >= 0.0005);
    }

    #[test]
    fn a_brace_is_not_too_slender() {
        assert_eq!(brace_section(Stuff::Steel, 6.5).0, "CHS 114.3x6");
        assert!(brace_section(Stuff::Timber, 5.0).0.starts_with("Glulam 1"));
    }

    #[test]
    fn a_brace_grows_only_when_its_force_asks_for_it() {
        for stuff in [Stuff::Steel, Stuff::Timber] {
            for l in [3.0, 6.5, 8.0] {
                let base = brace_section(stuff, l);
                assert_eq!(brace_loaded(stuff, l, 0.0).0, base.0);
                assert_eq!(brace_loaded(stuff, l, 1.0).0, base.0, "a small force changes nothing");
                let big = brace_loaded(stuff, l, 400.0);
                assert!(big.1.area() > base.1.area() && brace_use(stuff, &big.1, l, 400.0) <= 1.0, "{}", big.0);
            }
        }
        let last = brace_loaded(Stuff::Steel, 8.0, 1e6);
        assert!(brace_use(Stuff::Steel, &last.1, 8.0, 1e6) > 1.0, "the caller sees that the table ended");
    }

    #[test]
    fn the_tie_of_a_cap_follows_the_struts_to_all_its_piles() {
        // two piles s apart: N (2 s - c) / (8 z)
        let (n, s, c, d) = (1000.0, 1.2, 0.4, 0.6);
        let two = n * (2.0 * s - c) / (8.0 * 0.9 * d) / FYD;
        assert!((cap_steel(n, &[-0.6, 0.6], c, d, 1.0) - two).abs() < 1e-9);
        // three rows: a third of the load 1.2 m out, more than two rows 1.2 m apart take
        let three = [-1.2, 0.0, 1.2];
        assert!((cap_steel(n, &three, c, d, 1.0) - (n * 1.2 / 3.0 - n * c / 8.0) / (0.9 * d * FYD)).abs() < 1e-9);
        assert_eq!(cap_steel(n, &[0.0, 0.0], c, d, 1.0), 0.0, "piles in line under the column");
    }

    #[test]
    fn a_pile_takes_the_share_of_steel_it_is_given() {
        for (d, share) in [(0.4, 0.01), (0.6, 0.005), (1.2, 0.02)] {
            let (k, mm) = pile_bars(d, share, 0.05).unwrap();
            assert!(k >= 6 && k as f64 * bar_area(mm) >= share * std::f64::consts::PI * d * d / 4.0, "{k} of {mm}");
        }
        assert_eq!(pile_bars(0.3, 0.2, 0.05), None, "more than fits");
    }

    /// When the table ends, the caller can see that the bars fall short.
    #[test]
    fn bars_past_the_table_fall_short_visibly() {
        let (n, mm) = beam_bars(0.02, 0.3);
        assert!(n as f64 * bar_area(mm) < 0.02 * 0.98);
        let (k, mm) = column_bars(0.3, 0.3, 20_000.0);
        assert!(((4 * k - 4) as f64) * bar_area(mm) < column_steel(0.3, 0.3, 20_000.0) * 0.98);
        let (k, mm) = column_bars(0.4, 0.4, 2000.0);
        assert!(((4 * k - 4) as f64) * bar_area(mm) >= column_steel(0.4, 0.4, 2000.0));
    }
}
