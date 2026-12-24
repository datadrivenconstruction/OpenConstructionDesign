// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One part on finer and finer meshes. The change from mesh to mesh gives a range for every
//! number; along sharp hollow edges and the rim of held faces the stress has no finite value, so
//! the peak there is reported apart and never as the result.

use super::body::{Body, Curve};
use super::load::{fixed_nodes, node_forces, resultant, Hold, Load};
use super::mesher::{mesh, Density};
use super::quad::Mesh;
use super::stress::{equivalent, field, principal, S6};
use super::system::solve;
use super::v3::*;
use super::{Ctl, Elastic, Limits, Phase, SolidError};

/// Edge length of each mesh against the one before.
pub const REFINE: f64 = 0.7;
/// Safety factor on the difference between the last two meshes.
const CAUTION: f64 = 1.25;
/// Factor on both error estimates of one mesh. Largest true error over estimate in the cases of
/// `verify.rs` with an exact solution: 1.50 for the energy, 1.28 for the stress at its peak.
///
/// Open for an engineer to check before any release:
/// - this factor: fitted to a skew block, a twisted round bar and a tube, no bound for all shapes;
/// - `GROWTH`: a clamped beam grows by 7 to 13 % for Poisson's ratio 0.33 to 0.45, by 0.8 % for 0,
///   a smooth case by none. A weaker endless stress only gets a word of caution
///   ([`Report::edge_peak`]), and not even that while the peak lies elsewhere. With two meshes
///   the growth is smaller. Sliding sides up to 100 degrees count as smooth, facets lean a little;
/// - [`Report::blind`], the distance from sharp edges: the first mesh size, at most a tenth of the
///   diagonal of the part; the stress outside depends on it;
/// - cases covered: those three, a hollow ball (the rule for the movement was chosen on it) and a
///   thick plate on gliding sides (nothing was chosen on it). Not covered against an exact range:
///   notches and fillets, thin walls, Poisson's ratio near 0.5, meshes coarser than in the tests;
/// - RED: `cantilever_without_cross_strain_is_a_beam_with_shear`. The movement range of the beam
///   of 60 mm on the mesh of 9 mm is 4.12 % wide, allowed 4 %. In a trial calculation the edges
///   there were 3.9 mm where the wall asks for 2.65 mm: a mesh that keeps to the asked size is the
///   way out, not a smaller factor or a wider limit;
/// - the limits of 3 and 4 % in that test were 1 and 2 % while the movement took the square of the
///   error. They rest on an estimate of the order of the error, no proof; it stands at the test.
pub const WIDEN: f64 = 1.6;
/// Growth from the first to the last mesh above which a peak at a sharp edge is no noise.
const GROWTH: f64 = 1.05;
/// Smallest share that a range is wide: rounding and the end of the iteration.
const ROUND: f64 = 1e-6;

pub struct Task<'a> {
    pub body: &'a Body,
    pub hold: Vec<Hold>,
    pub loads: Vec<Load>,
    /// Young's modulus, Poisson's ratio, density, yield stress: what is known.
    pub e: Option<f64>,
    pub nu: Option<f64>,
    pub density: Option<f64>,
    pub yield_stress: Option<f64>,
    /// Largest element edge of the first mesh; None takes one from the size of the part.
    pub h: Option<f64>,
    /// Number of meshes, at least 2.
    pub meshes: usize,
    pub limits: Limits,
}

/// A value with the range that the mesh error leaves open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub lo: f64,
    pub value: f64,
    pub hi: f64,
    /// The changes from mesh to mesh get smaller. False: the value is not settled.
    pub settled: bool,
}

/// Numbers of one mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub h: f64,
    pub cells: usize,
    pub nodes: usize,
    /// Largest displacement.
    pub deflection: f64,
    /// Largest equivalent stress away from the lines without a finite value.
    pub stress: f64,
    pub stress_at: P3,
    /// Largest equivalent stress near those lines; grows with every mesh.
    pub edge_stress: Option<(f64, P3)>,
    /// Estimated error in the energy norm, 0 to 1.
    pub error: f64,
    /// Largest jump of stress between cells beside the largest stress, as a share of it.
    pub near: f64,
    pub energy: f64,
    pub steps: usize,
    pub memory: usize,
}

/// Loads against support forces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Balance {
    pub force: P3,
    pub moment: P3,
    pub reaction: P3,
    pub reaction_moment: P3,
    /// Largest difference as a share of the loads.
    pub off: f64,
}

pub struct Report {
    pub levels: Vec<Level>,
    pub deflection: Range,
    pub stress: Range,
    /// Yield stress over equivalent stress.
    pub safety: Range,
    /// The largest stress of all lies at a line where it has no finite value.
    pub endless_peak: bool,
    /// The largest stress lies at such a line, but by too little to tell it from noise of the mesh.
    pub edge_peak: bool,
    /// Distance from those lines within which no stress is stated.
    pub blind: f64,
    /// A finer mesh was left out: it would need more memory than allowed.
    pub cut_short: bool,
    pub balance: Balance,
    /// Finest mesh with displacements, equivalent stress and largest principal stress.
    pub mesh: Mesh,
    pub u: Vec<P3>,
    pub vm: Vec<f64>,
    pub main: Vec<f64>,
}

/// Range from the values on meshes that get finer by [`REFINE`]; `least` is the share of error
/// that is always added. The order of convergence comes from three meshes, else it is taken as 1.
pub fn range(v: &[f64], least: f64) -> Range {
    let n = v.len();
    let value = v[n - 1];
    // two meshes give a change but no trend
    let mut settled = n > 2;
    let mut off = least * value.abs();
    if n > 1 {
        let last = (v[n - 1] - v[n - 2]).abs();
        let mut order = 1.0;
        if n > 2 && last > 0.0 {
            let before = (v[n - 2] - v[n - 3]).abs();
            // changes this small are noise of the mesh, not a trend
            let noise = last < 0.01 * value.abs() && before < 0.01 * value.abs();
            settled = noise || last < before;
            order = ((before / last).ln() / (1.0 / REFINE).ln()).clamp(0.5, 2.0);
        }
        off = off.max(CAUTION * last / (REFINE.powf(-order) - 1.0));
    }
    Range { lo: (value - off).max(0.0), value, hi: value + off, settled }
}

/// Edge length that gives a first mesh of about a thousand cells for a compact part.
pub fn first_size(b: &Body) -> f64 {
    (b.volume / 160.0).cbrt()
}

/// Polylines along which linear elasticity gives an endless stress.
fn endless(b: &Body, hold: &[Hold]) -> Vec<(P3, P3)> {
    let held = |f: usize| hold.iter().any(|h| h.face == f && h.axes != [false; 3]);
    let plain = |f: usize| !held(f) || glides(b, hold, f);
    let lines = b.curves.iter().filter(|c| {
        let [f, g] = c.faces;
        c.hollow || (held(f) != held(g) && !(plain(f) && plain(g) && upright(b, c)))
    });
    lines.flat_map(|c| c.v.windows(2).map(|w| (b.p[w[0]], b.p[w[1]]))).collect()
}

/// A flat face across one axis, held along that axis alone or along the two others alone. The part
/// goes on behind it as in a mirror, so its rim is no place of endless stress.
fn glides(b: &Body, hold: &[Hold], face: usize) -> bool {
    let mut axes = [false; 3];
    for h in hold.iter().filter(|h| h.face == face) {
        axes = [0, 1, 2].map(|k| axes[k] || h.axes[k]);
    }
    (0..3).any(|k| {
        let flat = b.n.iter().zip(&b.face).all(|(n, &f)| f != face || n[k].abs() > 1.0 - 1e-6);
        flat && (axes == [0, 1, 2].map(|i| i == k) || axes == [0, 1, 2].map(|i| i != k))
    })
}

/// The material angle along the line is at most square; facets of a round side may lean by 10
/// degrees more.
fn upright(b: &Body, c: &Curve) -> bool {
    c.v.iter().all(|&v| dot(b.vertex_normal(v, c.faces[0]), b.vertex_normal(v, c.faces[1])) < 0.17)
}

fn to_segment(p: P3, (a, b): (P3, P3)) -> f64 {
    let d = sub(b, a);
    let t = (dot(sub(p, a), d) / dot(d, d)).clamp(0.0, 1.0);
    dist(p, lerp(a, b, t))
}

fn check(t: &Task) -> Result<(Elastic, f64), SolidError> {
    let weight = t.loads.iter().any(|l| matches!(l, Load::Weight { .. }));
    let given = [
        ("stiffness E", t.e, true),
        ("Poisson's ratio", t.nu, true),
        ("yield stress", t.yield_stress, true),
        ("density", t.density, weight),
    ];
    let open: Vec<&str> = given.iter().filter(|g| g.2 && g.1.is_none()).map(|g| g.0).collect();
    if !open.is_empty() {
        return Err(SolidError::Missing(open));
    }
    for (name, v, _) in given {
        if v.is_some_and(|v| !v.is_finite() || (v <= 0.0 && name != "Poisson's ratio")) {
            return Err(SolidError::Value(name));
        }
    }
    if t.hold.is_empty() {
        return Err(SolidError::Missing(vec!["held face"]));
    }
    if t.loads.is_empty() {
        return Err(SolidError::Missing(vec!["load"]));
    }
    let faces = t.body.faces;
    if t.hold.iter().any(|h| h.face >= faces) {
        return Err(SolidError::Value("held face"));
    }
    for l in &t.loads {
        if let Load::Force { face, .. } | Load::Pressure { face, .. } | Load::Wrench { face, .. } =
            *l
        {
            // a load on a fully held face would go straight into the support
            let held = t.hold.iter().any(|h| h.face == face && h.axes == [true; 3]);
            if face >= faces || held {
                return Err(SolidError::Value("loaded face"));
            }
        }
    }
    match (t.e, t.nu, t.yield_stress) {
        (Some(e), Some(nu), Some(y)) => Ok((Elastic { e, nu }, y)),
        _ => Err(SolidError::Missing(vec![])),
    }
}

struct Solved {
    level: Level,
    mesh: Mesh,
    u: Vec<P3>,
    s: Vec<S6>,
    balance: Balance,
}

fn one(
    t: &Task,
    mat: Elastic,
    d: Density,
    lines: &[(P3, P3)],
    blind: f64,
    ctl: &mut Ctl,
) -> Result<Solved, SolidError> {
    // about 7 to 8 ten-node points per corner point, 28 blocks of 76 bytes and 500 bytes each
    let limit = t.limits.memory / 20_000;
    let m = Mesh::curved(t.body, &mesh(t.body, d, limit, ctl)?);
    let n = m.pieces();
    if n != 1 {
        return Err(SolidError::Pieces(n));
    }
    let fixed = fixed_nodes(&m, &t.hold);
    let load = node_forces(&m, &t.loads, t.density)?;
    let a = solve(&m, mat, &fixed, &load, t.limits, ctl)?;
    ctl.step(Phase::Stress, 0, 1)?;
    let f = field(&m, mat, &a.u, t.limits.threads);
    let mut stress: (f64, P3) = (0.0, m.x[0]);
    let mut top = 0;
    let mut edge: Option<(f64, P3)> = None;
    let blinded = |x: P3| lines.iter().any(|&l| to_segment(x, l) < blind);
    for (i, (&v, &x)) in f.vm.iter().zip(&m.x).enumerate() {
        if v <= stress.0.min(edge.map_or(0.0, |e| e.0)) {
            continue;
        }
        if blinded(x) {
            if edge.is_none_or(|e| v > e.0) {
                edge = Some((v, x));
            }
        } else if v > stress.0 {
            stress = (v, x);
            top = i;
        }
    }
    let beside = m.t.iter().filter(|t| t.contains(&top)).flatten();
    let near = beside.filter(|&&v| !blinded(m.x[v])).map(|&v| f.jump[v]).fold(0.0, f64::max);
    let (lo, hi) = bounds(&m.x);
    let c = lerp(lo, hi, 0.5);
    let (force, moment) = resultant(&m.x, &load, c);
    let (reaction, reaction_moment) = resultant(&m.x, &a.reaction, c);
    // pairs of forces can cancel out, so the scale is the sum of their sizes
    let scale: f64 = load.iter().map(|&f| len(f)).sum::<f64>().max(f64::MIN_POSITIVE);
    let off = len(add(force, reaction)).max(len(add(moment, reaction_moment)) / dist(lo, hi));
    let level = Level {
        h: d.h,
        cells: m.t.len(),
        nodes: m.x.len(),
        deflection: a.u.iter().map(|&u| len(u)).fold(0.0, f64::max),
        stress: stress.0,
        stress_at: stress.1,
        edge_stress: edge,
        error: f.error,
        near: if stress.0 > 0.0 { near / stress.0 } else { 0.0 },
        energy: f.energy,
        steps: a.steps,
        memory: a.memory,
    };
    let balance = Balance { force, moment, reaction, reaction_moment, off: off / scale };
    Ok(Solved { level, mesh: m, u: a.u, s: f.s, balance })
}

/// Whether the peak lies at the sharp edges, and whether it is clearly endless: above the range of
/// the largest stress away from them, or growing with finer meshes.
fn edge_peaks(levels: &[Level], hi: f64) -> (bool, bool) {
    let edge: Vec<f64> = levels.iter().map(|l| l.edge_stress.map_or(0.0, |e| e.0)).collect();
    let (Some(&first), Some(&last)) = (edge.first(), edge.last()) else { return (false, false) };
    let above = levels.last().is_some_and(|l| last > l.stress);
    (above, above && (last > hi || last > GROWTH * first))
}

pub fn study(t: &Task, ctl: &mut Ctl) -> Result<Report, SolidError> {
    let (mat, yield_stress) = check(t)?;
    let n = t.body.pieces();
    if n != 1 {
        return Err(SolidError::Pieces(n));
    }
    let h = t.h.unwrap_or_else(|| first_size(t.body));
    if !(h.is_finite() && h > 0.0) {
        return Err(SolidError::Value("element size"));
    }
    let lines = endless(t.body, &t.hold);
    let (lo, hi) = bounds(&t.body.p);
    // the same distance on every mesh, else the values could not be compared
    let blind = h.min(0.1 * dist(lo, hi));
    let mut levels: Vec<Level> = vec![];
    let mut last: Option<Solved> = None;
    let mut cut_short = false;
    let mut d = Density::new(h);
    for _ in 0..t.meshes.max(2) {
        match one(t, mat, d, &lines, blind, ctl) {
            Ok(s) => {
                levels.push(s.level);
                last = Some(s);
            }
            Err(SolidError::TooFine { .. } | SolidError::Memory { .. }) if levels.len() > 1 => {
                cut_short = true;
                break;
            }
            Err(e) => return Err(e),
        }
        d = d.scaled(REFINE);
    }
    let Some(s) = last else {
        return Err(SolidError::Value("number of meshes"));
    };
    let error = WIDEN * s.level.error;
    let peak = WIDEN * s.level.near;
    let all = |f: fn(&Level) -> f64| levels.iter().map(f).collect::<Vec<f64>>();
    // the square of the energy error speaks of the work of the loads, not of the largest node, so
    // the movement takes the error itself; for the stress at one point the jumps there count too
    let deflection = range(&all(|l| l.deflection), ROUND.max(error));
    let stress = range(&all(|l| l.stress), ROUND.max(error).max(peak));
    let ratio = |s: f64| {
        if s > 0.0 {
            yield_stress / s
        } else {
            f64::INFINITY
        }
    };
    let safety = Range {
        lo: ratio(stress.hi),
        value: ratio(stress.value),
        hi: ratio(stress.lo),
        settled: stress.settled,
    };
    let (above, endless_peak) = edge_peaks(&levels, stress.hi);
    Ok(Report {
        endless_peak,
        edge_peak: above && !endless_peak,
        levels,
        deflection,
        stress,
        safety,
        blind,
        cut_short,
        balance: s.balance,
        vm: s.s.iter().map(equivalent).collect(),
        main: s.s.iter().map(principal).collect(),
        mesh: s.mesh,
        u: s.u,
    })
}
