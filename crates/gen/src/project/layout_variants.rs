// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Layout variants by strategy: each strategy is a set of layout rules (corridor type, core
//! arrangement, sun orientation, unit mix, grid and band) the brief leaves open. Every strategy
//! is built and gated; the best are picked greedily so no two plans overlap past `max_iou`.
//! Deterministic: no seed, no randomness. Each variant carries comparable plan metrics.

use super::gates::check_project;
use super::rules;
use super::score::{score, Score};
use super::variants::{axes, build};
use super::{build_project, parse_spec, GProject, PRole, PStorey, ProjectSpec, RoomKind};
use crate::WallRole;
use serde_json::{json, Map, Value as J};
use std::collections::BTreeMap;

type P = (f64, f64);

/// One named strategy: the rule values it writes into the brief.
#[derive(Clone, Debug, PartialEq)]
pub struct Strategy {
    pub id: String,
    pub rules: Vec<(String, J)>,
}

/// A built strategy with its metrics.
#[derive(Clone, Debug)]
pub struct LayoutVariant {
    pub strategy: Strategy,
    pub brief: J,
    pub spec: ProjectSpec,
    pub project: GProject,
    pub score: Score,
    pub metrics: Metrics,
}

/// What the strategy search gives.
#[derive(Clone, Debug)]
pub struct LayoutVariants {
    pub chosen: Vec<LayoutVariant>,
    /// Strategies refused, with the reason (a fixed rule, a failed gate, a twin plan).
    pub refused: Vec<(String, String)>,
}

/// Comparable numbers of one built project. Areas m2, lengths m.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    /// Slab area of every storey above ground, courtyard and shafts holes taken off.
    pub gfa: f64,
    /// Room area that is not circulation, stair or lift.
    pub net: f64,
    pub net_gross: f64,
    /// Apartments by bedroom count (`studio`, `1br`, `2br`, ...).
    pub units: BTreeMap<String, u32>,
    /// Length of every exterior wall axis, all storeys.
    pub facade: f64,
    /// Window area over floor area of the habitable rooms: least and mean.
    pub daylight_min: f64,
    pub daylight_mean: f64,
    /// Circulation, stair and lift area over all room area.
    pub circulation: f64,
    /// 1 for equal bays in both directions, less as the grid spacings spread (1 - variation).
    pub grid_regularity: f64,
    /// Estimated route length of the services: from the core to every serviced room along the
    /// plan axes, plus the risers over the storeys.
    pub mep_route: f64,
    /// Gate failures, gate warnings and fit-out issues.
    pub issues: usize,
}

impl Metrics {
    pub fn to_json(&self) -> J {
        let r = |x: f64, d: f64| (x * d).round() / d;
        json!({
            "gfa": r(self.gfa, 10.0), "net": r(self.net, 10.0), "net_gross": r(self.net_gross, 1000.0),
            "units": self.units, "facade": r(self.facade, 10.0),
            "daylight_min": r(self.daylight_min, 1000.0), "daylight_mean": r(self.daylight_mean, 1000.0),
            "circulation": r(self.circulation, 1000.0), "grid_regularity": r(self.grid_regularity, 1000.0),
            "mep_route": r(self.mep_route, 10.0), "issues": self.issues,
        })
    }

    /// Whether more is better for a metric key; `None` for a key without a direction.
    pub fn higher_is_better(key: &str) -> Option<bool> {
        match key {
            "gfa" | "net" | "net_gross" | "daylight_min" | "daylight_mean" | "grid_regularity" => Some(true),
            "circulation" | "mep_route" | "issues" | "facade" => Some(false),
            _ => None,
        }
    }
}

pub(crate) fn area(poly: &[P]) -> f64 {
    let n = poly.len();
    let s: f64 = (0..n).map(|i| {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        a.0 * b.1 - b.0 * a.1
    }).sum();
    s.abs() / 2.0
}

fn dist_seg(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

fn dist_poly(p: P, poly: &[P]) -> f64 {
    (0..poly.len()).map(|i| dist_seg(p, poly[i], poly[(i + 1) % poly.len()])).fold(f64::MAX, f64::min)
}

fn centroid(poly: &[P]) -> P {
    let n = poly.len().max(1) as f64;
    (poly.iter().map(|p| p.0).sum::<f64>() / n, poly.iter().map(|p| p.1).sum::<f64>() / n)
}

fn moves(k: RoomKind) -> bool {
    k.circulation() || k == RoomKind::Stair || k == RoomKind::Lift
}

fn rooms(st: &PStorey) -> impl Iterator<Item = (RoomKind, PRole, &[P])> + '_ {
    st.layout.rooms.iter().zip(&st.rooms).map(|(g, r)| (r.kind, r.owner, g.polygon.as_slice()))
}

/// 1 - coefficient of variation of the spacings of parallel grid lines, per direction, averaged.
fn regularity(st: &PStorey) -> Option<f64> {
    let mut dirs: Vec<(f64, Vec<f64>)> = vec![];
    for g in &st.layout.grids {
        let (dx, dy) = (g.b.0 - g.a.0, g.b.1 - g.a.1);
        let l = dx.hypot(dy);
        if l < 1e-6 {
            continue;
        }
        // direction modulo pi, offset along the normal
        let mut ang = dy.atan2(dx);
        if ang < 0.0 {
            ang += std::f64::consts::PI;
        }
        if ang >= std::f64::consts::PI - 1e-3 {
            ang -= std::f64::consts::PI;
        }
        let off = g.a.0 * -ang.sin() + g.a.1 * ang.cos();
        match dirs.iter_mut().find(|d| (d.0 - ang).abs() < 1e-3) {
            Some(d) => d.1.push(off),
            None => dirs.push((ang, vec![off])),
        }
    }
    let mut parts = vec![];
    for (_, mut offs) in dirs {
        offs.sort_by(f64::total_cmp);
        offs.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        let gaps: Vec<f64> = offs.windows(2).map(|w| w[1] - w[0]).collect();
        if gaps.is_empty() {
            continue;
        }
        let m = gaps.iter().sum::<f64>() / gaps.len() as f64;
        let var = gaps.iter().map(|g| (g - m).powi(2)).sum::<f64>() / gaps.len() as f64;
        parts.push((1.0 - var.sqrt() / m.max(1e-9)).clamp(0.0, 1.0));
    }
    (!parts.is_empty()).then(|| parts.iter().sum::<f64>() / parts.len() as f64)
}

/// The metrics of a built project.
pub fn metrics(spec: &ProjectSpec, p: &GProject) -> Metrics {
    let mut m = Metrics::default();
    let (mut all, mut circ) = (0.0, 0.0);
    let mut beds: BTreeMap<(usize, u32), u32> = BTreeMap::new();
    let (mut lit_sum, mut lit_n, mut lit_min) = (0.0, 0usize, f64::MAX);
    let mut regs = vec![];
    for (si, st) in p.storeys.iter().enumerate() {
        let holes: f64 = st.layout.slab_holes.iter().map(|h| area(h)).sum();
        m.gfa += (area(&st.layout.slab) - holes).max(0.0);
        for w in st.layout.walls.iter().filter(|w| w.role == WallRole::Exterior) {
            m.facade += w.length();
        }
        if let Some(r) = regularity(st) {
            regs.push(r);
        }
        let core = st.stair_room.and_then(|i| st.layout.rooms.get(i)).map(|r| centroid(&r.polygon));
        for (k, owner, poly) in rooms(st) {
            let a = area(poly);
            all += a;
            if moves(k) {
                circ += a;
            } else {
                m.net += a;
            }
            if let PRole::Apartment(n) = owner {
                *beds.entry((si, n)).or_insert(0) += u32::from(k == RoomKind::Bedroom);
            }
            if let Some(c) = core.filter(|_| !moves(k)) {
                let q = centroid(poly);
                m.mep_route += (q.0 - c.0).abs() + (q.1 - c.1).abs();
            }
            if k.habitable() && a > 1e-6 {
                let glass: f64 = st
                    .layout
                    .openings
                    .iter()
                    .filter(|o| !o.door)
                    .filter_map(|o| st.layout.walls.get(o.wall).map(|w| (w, o)))
                    .filter(|(w, o)| w.role == WallRole::Exterior && dist_poly(w.at(o.along + o.width / 2.0), poly) < 0.3)
                    .map(|(_, o)| o.width * o.height)
                    .sum();
                let r = glass / a;
                lit_sum += r;
                lit_n += 1;
                lit_min = lit_min.min(r);
            }
        }
    }
    // risers: one per storey height over the building, at the core
    m.mep_route += p.storeys.iter().map(|s| s.height).sum::<f64>();
    for (_, b) in beds {
        let key = if b == 0 { "studio".to_string() } else { format!("{b}br") };
        *m.units.entry(key).or_insert(0) += 1;
    }
    m.net_gross = if m.gfa > 0.0 { m.net / m.gfa } else { 0.0 };
    m.circulation = if all > 0.0 { circ / all } else { 0.0 };
    m.daylight_mean = if lit_n > 0 { lit_sum / lit_n as f64 } else { 0.0 };
    m.daylight_min = if lit_n > 0 { lit_min } else { 0.0 };
    m.grid_regularity = if regs.is_empty() { 0.0 } else { regs.iter().sum::<f64>() / regs.len() as f64 };
    let gates = check_project(spec, p);
    m.issues = gates.failures.len()
        + gates.warnings.len()
        + p.storeys.iter().flat_map(|s| &s.fit).map(|f| f.issues.len()).sum::<usize>();
    m
}

/// Raster step of the plan overlap, m.
const CELL: f64 = 0.25;

fn inside(p: P, poly: &[P]) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

/// The room kind at each cell of a storey, `None` outside every room.
fn kinds_at(st: &PStorey, cells: &[P]) -> Vec<Option<RoomKind>> {
    cells.iter().map(|q| rooms(st).find(|r| inside(*q, r.2)).map(|r| r.0)).collect()
}

/// Overlap of two plans, storey by storey: cells inside a room of the same kind in both, over
/// cells inside a room in either; a storey only one has counts as no overlap. 1 is the same plan.
pub fn plan_iou(a: &GProject, b: &GProject) -> f64 {
    let (mut both, mut any) = (0usize, 0usize);
    let n = a.storeys.len().max(b.storeys.len());
    for i in 0..n {
        let (sa, sb) = (a.storeys.get(i), b.storeys.get(i));
        let pts: Vec<P> = sa.iter().chain(sb.iter()).flat_map(|s| s.layout.rooms.iter().flat_map(|r| r.polygon.iter().copied())).collect();
        if pts.is_empty() {
            continue;
        }
        let (x0, y0) = pts.iter().fold((f64::MAX, f64::MAX), |m, p| (m.0.min(p.0), m.1.min(p.1)));
        let (x1, y1) = pts.iter().fold((f64::MIN, f64::MIN), |m, p| (m.0.max(p.0), m.1.max(p.1)));
        let (nx, ny) = (((x1 - x0) / CELL).ceil() as usize, ((y1 - y0) / CELL).ceil() as usize);
        let cells: Vec<P> = (0..ny)
            .flat_map(|j| (0..nx).map(move |i| (x0 + (i as f64 + 0.5) * CELL, y0 + (j as f64 + 0.5) * CELL)))
            .collect();
        let ka = sa.map(|s| kinds_at(s, &cells)).unwrap_or_else(|| vec![None; cells.len()]);
        let kb = sb.map(|s| kinds_at(s, &cells)).unwrap_or_else(|| vec![None; cells.len()]);
        for (x, y) in ka.iter().zip(&kb) {
            if x.is_some() || y.is_some() {
                any += 1;
                if x.is_some() && x == y {
                    both += 1;
                }
            }
        }
    }
    if any == 0 {
        1.0
    } else {
        both as f64 / any as f64
    }
}

fn decided(v: &J, id: &str) -> bool {
    let at = |path: &str| {
        let mut x = v;
        for k in path.split('.') {
            match x.get(k) {
                Some(y) => x = y,
                None => return false,
            }
        }
        !x.is_null()
    };
    v["rules"].get(id).is_some_and(|x| !x.is_null()) || rules::def(id).and_then(|d| d.alias.as_deref()).is_some_and(at)
}

fn st(id: &str, r: &[(&str, J)]) -> Strategy {
    Strategy { id: id.into(), rules: r.iter().map(|(k, v)| (k.to_string(), v.clone())).collect() }
}

/// The strategies a brief leaves open, the unchanged brief first. A strategy that would change
/// a rule the brief decides or `fixed` names is left out.
/// `footprint` is the built width and depth of the unchanged brief: the proportion strategies
/// stretch it at about the same plate area.
pub fn strategies(v: &J, s: &ProjectSpec, fixed: &[String], footprint: Option<(f64, f64)>) -> Vec<Strategy> {
    let mut out = vec![st("as_briefed", &[])];
    if let Some((w, d)) = footprint.filter(|f| f.0 > 0.0 && f.1 > 0.0) {
        let fit = |id: &str, x: f64| rules::def(id).map_or(x, |r| if r.contains(x) { x } else { f64::NAN });
        for (tag, k) in [("slender", PROPORTION), ("compact", 1.0 / PROPORTION)] {
            let (nw, nd) = (fit("massing.width", (w * k * 10.0).round() / 10.0), fit("massing.depth", (d / k * 10.0).round() / 10.0));
            if nw.is_finite() && nd.is_finite() {
                out.push(st(tag, &[("massing.width", json!(nw)), ("massing.depth", json!(nd))]));
            }
        }
    }
    let wide = ((s.corridor + CORRIDOR_STEP) * 10.0).round() / 10.0;
    if rules::def("corridor.width").is_some_and(|r| r.contains(wide)) {
        out.push(st("wide_corridor", &[("corridor.width", json!(wide))]));
    }
    out.push(st("band_corridor", &[("layout.strategy", json!("band"))]));
    out.push(st("free_plan", &[("layout.strategy", json!("free"))]));
    out.push(st("free_south", &[("layout.strategy", json!("free")), ("light.sun_side", json!("south"))]));
    if s.apartments_auto {
        out.push(st("gallery_access", &[("layout.strategy", json!("free")), ("layout.section", json!("gallery"))]));
        out.push(st("double_loaded", &[("layout.strategy", json!("free")), ("layout.section", json!("corridor"))]));
        out.push(st("small_units", &[("typology.mix.one", json!(8.0)), ("typology.mix.two", json!(4.0)), ("typology.mix.three", json!(0.0))]));
        out.push(st("family_units", &[("typology.mix.one", json!(2.0)), ("typology.mix.two", json!(4.0)), ("typology.mix.three", json!(4.0))]));
    }
    out.push(st("paired_cores", &[("egress.core_pair", json!("on"))]));
    for ax in axes(v, s, fixed) {
        let pick = |i: usize| ax.values.get(i).cloned();
        match ax.rule {
            "massing.form" => {
                for f in ax.values.iter().filter(|x| **x != ax.base) {
                    out.push(Strategy { id: format!("massing_{}", f.as_str().unwrap_or("?")), rules: vec![(ax.rule.into(), f.clone())] });
                }
            }
            "grid.span" | "depth.band" => {
                let name = if ax.rule == "grid.span" { "grid" } else { "band" };
                for (tag, x) in [("narrow", pick(0)), ("wide", pick(ax.values.len().saturating_sub(1)))] {
                    if let Some(x) = x.filter(|x| *x != ax.base) {
                        out.push(Strategy { id: format!("{tag}_{name}"), rules: vec![(ax.rule.into(), x)] });
                    }
                }
            }
            _ => {}
        }
    }
    out.retain(|x| x.rules.iter().all(|(id, _)| !decided(v, id) && !fixed.iter().any(|f| f == id)));
    out
}

/// Stretch of the footprint of the proportion strategies.
const PROPORTION: f64 = 1.3;
/// Extra width of the wide-corridor strategy, m.
const CORRIDOR_STEP: f64 = 0.6;

/// Builds and gates one strategy of a brief.
pub fn build_strategy(v: &J, s: &Strategy) -> Result<LayoutVariant, String> {
    let x = build(brief_with(v, s), s.rules.clone())?;
    let metrics = metrics(&x.spec, &x.project);
    Ok(LayoutVariant { strategy: s.clone(), brief: x.brief, spec: x.spec, project: x.project, score: x.score, metrics })
}

fn brief_with(v: &J, s: &Strategy) -> J {
    let mut b = v.clone();
    if !s.rules.is_empty() && !b["rules"].is_object() {
        b["rules"] = J::Object(Map::new());
    }
    for (id, x) in &s.rules {
        b["rules"][id] = x.clone();
    }
    b
}

/// Up to `n` layout variants of a brief, best score first, every pair overlapping at most
/// `max_iou`. The unchanged brief is always first when it builds.
pub fn layout_variants(v: &J, n: usize, max_iou: f64, fixed: &[String]) -> Result<LayoutVariants, String> {
    let base = parse_spec(v).map_err(|e| e.to_string())?;
    let fp = build_project(&base).ok().map(|p| p.footprint);
    let mut built: Vec<LayoutVariant> = vec![];
    let mut refused = vec![];
    for s in strategies(v, &base, fixed, fp) {
        match build_strategy(v, &s) {
            Ok(x) => built.push(x),
            Err(e) => refused.push((s.id, e)),
        }
    }
    // the unchanged brief leads, the rest best score first (stable: strategy order on ties)
    let head = usize::from(built.first().is_some_and(|x| x.strategy.rules.is_empty()));
    built[head..].sort_by(|a, b| a.score.compare(&b.score));
    let mut chosen: Vec<LayoutVariant> = vec![];
    for c in built {
        if chosen.len() == n {
            break;
        }
        match chosen.iter().map(|o| (o.strategy.id.clone(), plan_iou(&o.project, &c.project))).find(|x| x.1 > max_iou) {
            Some((twin, iou)) => refused.push((c.strategy.id.clone(), format!("plan overlaps {twin} by {iou:.2}"))),
            None => chosen.push(c),
        }
    }
    Ok(LayoutVariants { chosen, refused })
}

/// Recomputes the score of a variant after its storeys changed.
fn rescore(spec: &ProjectSpec, p: &GProject) -> (Score, Metrics) {
    (score(spec, p), metrics(spec, p))
}

/// Variant `a` with storey `level` taken from `b`, its storey-bound services with it. Both must
/// share the storey's level, height, slab, stairs, lifts and shafts, so the core and every riser
/// stack through the storeys; circuits fed from a board on that storey are not moved, so a
/// storey with a board is refused. The mix must pass the gates of `a`.
pub fn mix(a: &LayoutVariant, b: &LayoutVariant, level: usize) -> Result<LayoutVariant, String> {
    let p = swap_storey(&a.project, &b.project, level)?;
    let gates = check_project(&a.spec, &p);
    if !gates.passed() {
        return Err(format!("gates: {}", gates.failures.join("; ")));
    }
    let (score, metrics) = rescore(&a.spec, &p);
    let strategy = Strategy { id: format!("{}+{}@{level}", a.strategy.id, b.strategy.id), rules: a.strategy.rules.clone() };
    Ok(LayoutVariant { strategy, brief: a.brief.clone(), spec: a.spec.clone(), project: p, score, metrics })
}

/// `a` with storey `level` and its storey-bound services from `b`; see [`mix`].
pub(super) fn swap_storey(a: &GProject, b: &GProject, level: usize) -> Result<GProject, String> {
    let (sa, sb) = match (a.storeys.get(level), b.storeys.get(level)) {
        (Some(x), Some(y)) => (x, y),
        _ => return Err(format!("storey {level} is missing in one of the variants")),
    };
    if (sa.elevation - sb.elevation).abs() > 1e-6 || (sa.height - sb.height).abs() > 1e-6 {
        return Err(format!("storey {level}: level or height differ"));
    }
    if !same_ring(&sa.layout.slab, &sb.layout.slab) {
        return Err(format!("storey {level}: the slabs differ, so the storeys cannot be swapped"));
    }
    if !same_rings(&core(sa), &core(sb)) {
        return Err(format!("storey {level}: the stairs and lifts stand elsewhere, so the core would not stack"));
    }
    if !same_rings(&shafts(sa), &shafts(sb)) {
        return Err(format!("storey {level}: the shafts stand elsewhere, so the risers would not stack"));
    }
    let boards = |p: &GProject| p.services.circuits.iter().any(|c| c.board.0 == level);
    if boards(a) || boards(b) {
        return Err(format!("storey {level}: a distribution board feeds circuits from it"));
    }
    let mut p = a.clone();
    p.storeys[level] = sb.clone();
    let q = b;
    macro_rules! swap {
        ($($f:ident).+, $st:expr) => {{
            p.$($f).+.retain(|x| $st(x) != level);
            p.$($f).+.extend(q.$($f).+.iter().filter(|x| $st(*x) == level).cloned());
        }};
    }
    swap!(services.elec, |x: &super::GRun| x.storey);
    swap!(services.water, |x: &super::GRun| x.storey);
    swap!(services.links, |x: &super::GSvcLink| x.storey);
    swap!(services.wires, |x: &super::GWire| x.storey);
    swap!(services.traces, |x: &super::GTrace| x.storey);
    swap!(hvac.ducts, |x: &super::GDuct| x.storey);
    swap!(hvac.links, |x: &super::GAirLink| x.storey);
    swap!(fire.runs, |x: &super::GFireRun| x.run.storey);
    swap!(fire.links, |x: &super::GFireLink| x.storey);
    swap!(fire.gaps, |x: &super::GFireGap| x.storey);
    Ok(p)
}

fn same_ring(x: &[P], y: &[P]) -> bool {
    x.len() == y.len() && (area(x) - area(y)).abs() < 0.01 && x.iter().all(|p| dist_poly(*p, y) < 0.01)
}

pub(super) fn same_rings(x: &[Vec<P>], y: &[Vec<P>]) -> bool {
    x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same_ring(a, b))
}

fn sorted(mut c: Vec<Vec<P>>) -> Vec<Vec<P>> {
    c.sort_by(|x, y| centroid(x).0.total_cmp(&centroid(y).0).then(centroid(x).1.total_cmp(&centroid(y).1)));
    c
}

/// Stair and lift outlines of a storey, in plan order.
pub fn core(s: &PStorey) -> Vec<Vec<P>> {
    sorted(rooms(s).filter(|r| r.0 == RoomKind::Stair || r.0 == RoomKind::Lift).map(|r| r.2.to_vec()).collect())
}

/// Shaft outlines of a storey, in plan order.
pub fn shafts(s: &PStorey) -> Vec<Vec<P>> {
    sorted(s.layout.shafts.iter().map(|x| x.ring.clone()).collect())
}

/// Keys of a brief that name other briefs.
const LINKS: [&str; 2] = ["core_of", "storeys_from"];

fn unlinked(v: &J) -> J {
    let mut out = v.clone();
    if let Some(o) = out.as_object_mut() {
        for k in LINKS {
            o.remove(k);
        }
    }
    out
}

/// The brief storey `level` is built from: `v` alone, patched where `storeys_from` names it.
pub(super) fn storey_brief(v: &J, level: usize) -> J {
    let mut out = unlinked(v);
    let own = v["storeys_from"].as_array().and_then(|l| l.iter().find(|e| e["storey"].as_u64() == Some(level as u64)));
    if let Some(e) = own {
        super::spec::merge_patch(&mut out, &e["patch"]);
        out = unlinked(&out);
    }
    out
}

/// The merge patch that makes `b` of `a`; both are objects.
fn patch_between(a: &J, b: &J) -> J {
    let empty = Map::new();
    let (x, y) = (a.as_object().unwrap_or(&empty), b.as_object().unwrap_or(&empty));
    let mut out = Map::new();
    for k in x.keys().filter(|k| !y.contains_key(*k)) {
        out.insert(k.clone(), J::Null);
    }
    for (k, v) in y {
        match x.get(k) {
            Some(u) if u == v => {}
            Some(u) if u.is_object() && v.is_object() => {
                out.insert(k.clone(), patch_between(u, v));
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    J::Object(out)
}

/// Strategy `s` of brief `v` laid out round the core of `base`: storeys change, the stairs,
/// lifts and shafts stay where `base` has them.
pub fn build_on_core(v: &J, s: &Strategy, base: &LayoutVariant) -> Result<LayoutVariant, String> {
    let mut w = brief_with(v, s);
    // a base that itself stands round a core has that core
    w["core_of"] = match &base.brief["core_of"] {
        J::Null => unlinked(&base.brief),
        c => c.clone(),
    };
    let x = build(w, s.rules.clone()).map_err(|e| format!("round the fixed core of {}: {e}", base.strategy.id))?;
    let metrics = metrics(&x.spec, &x.project);
    let strategy = Strategy { id: format!("{}_on_core", s.id), rules: s.rules.clone() };
    Ok(LayoutVariant { strategy, brief: x.brief, spec: x.spec, project: x.project, score: x.score, metrics })
}

/// The brief of a mix: `a`'s brief taking storey `level` from `b`'s, so the brief alone builds
/// the mixed project again (what a draft of it applies). `b` stands on the core of `a`.
pub fn mix_brief(a: &LayoutVariant, b: &LayoutVariant, level: usize) -> Result<J, String> {
    mix(a, b, level)?;
    let mut w = a.brief.clone();
    let mut list: Vec<J> = w["storeys_from"].as_array().cloned().unwrap_or_default();
    list.retain(|e| e["storey"].as_u64() != Some(level as u64));
    list.push(json!({"storey": level, "patch": patch_between(&unlinked(&a.brief), &storey_brief(&b.brief, level))}));
    w["storeys_from"] = J::Array(list);
    Ok(w)
}

/// `a` with storey `level` of `b`'s strategy, that strategy laid out round `a`'s core first: the
/// mixed variant and the brief that builds it again.
pub fn mix_on_core(v: &J, a: &LayoutVariant, b: &LayoutVariant, level: usize) -> Result<(LayoutVariant, J), String> {
    let b2 = build_on_core(v, &b.strategy, a)?;
    if a.project.storeys.get(level) == b2.project.storeys.get(level) {
        return Err(format!("storey {level}: the other layout gives the same storey on this core"));
    }
    Ok((mix(a, &b2, level)?, mix_brief(a, &b2, level)?))
}

/// Every storey of `b`'s strategy that can move into `a`, with the mix it gives.
pub fn mixes_on_core(v: &J, a: &LayoutVariant, b: &LayoutVariant) -> Vec<(usize, LayoutVariant)> {
    let Ok(b2) = build_on_core(v, &b.strategy, a) else { return vec![] };
    (0..a.project.storeys.len())
        .filter(|&k| a.project.storeys.get(k) != b2.project.storeys.get(k))
        .filter_map(|k| Some((k, mix(a, &b2, k).ok()?)))
        .collect()
}

/// Side-by-side table: per variant its strategy, rules and metrics; per metric the index of the
/// best variant (`None` when all are equal or the metric has no direction).
pub fn compare(v: &LayoutVariants) -> J {
    let rows: Vec<J> = v
        .chosen
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let rules: Map<String, J> = x.strategy.rules.iter().cloned().collect();
            json!({"variant": i + 1, "strategy": x.strategy.id, "rules": rules,
                   "metrics": x.metrics.to_json(), "penalty": x.score.to_json()["penalty"]})
        })
        .collect();
    let mut best = Map::new();
    if let Some(first) = rows.first() {
        for key in first["metrics"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
            let Some(up) = Metrics::higher_is_better(&key) else { continue };
            let vals: Vec<f64> = rows.iter().map(|r| r["metrics"][&key].as_f64().unwrap_or(0.0)).collect();
            let pick = vals.iter().enumerate().fold(0, |b, (i, x)| if (up && *x > vals[b]) || (!up && *x < vals[b]) { i } else { b });
            let all_equal = vals.iter().all(|x| (x - vals[0]).abs() < 1e-9);
            best.insert(key, if all_equal { J::Null } else { json!(pick + 1) });
        }
    }
    let ious: Vec<J> = (0..v.chosen.len())
        .flat_map(|i| (i + 1..v.chosen.len()).map(move |j| (i, j)))
        .map(|(i, j)| json!({"a": i + 1, "b": j + 1, "iou": (plan_iou(&v.chosen[i].project, &v.chosen[j].project) * 1000.0).round() / 1000.0}))
        .collect();
    let refused: Vec<J> = v.refused.iter().map(|(s, why)| json!({"strategy": s, "why": why})).collect();
    json!({"variants": rows, "best": best, "plan_iou": ious, "refused": refused})
}
