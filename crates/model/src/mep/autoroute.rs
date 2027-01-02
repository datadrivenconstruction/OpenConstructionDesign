// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Network planning: a request names a system, a source (a port, a new riser, a run) and target
//! connectors; the planner routes a tree on the 3D lattice of `route3d` against the structure
//! (walls crossed with sleeves, slabs only vertically with holes, columns, beams, doors and
//! windows never) and the runs already there, sizes every piece by the flow downstream, gives
//! gravity drains their fall and yields a `MepBuild` with metrics. Nothing is written: the
//! caller applies the build (one undo step) or shows the variants.

use std::collections::HashMap;

use ddc_geom::math::{v2, v3, V2, V3};
use ddc_geom::mep::clash;
use ddc_geom::mep::route3d::{
    self, EndRun, Index, Obstacle, Pass, Routed, RoutedIndex, Rules, Source, Terminal, Tree,
};
use ddc_geom::mep::{Domain, PipeMaterial, Section, Shape, SystemKind};
use ddc_geom::predicates::point_in_ring;

use super::carrier;
use super::build::{MepBuild, SysRef};
use super::duct_sizing;
use super::circuit::{CircuitDevice, CircuitKind, CircuitSpec};
use super::std_rules::{StdRule, DRAIN_SLOPE, DRAIN_TURN};
use super::riser_join::{foot_of, join_riser, reach_span, stack_of, stand_alone, standing_riser, with_foot, Join, Stack};
use super::{arc_len, arc_points, invalid, read_run, RunSpec, WorldPort};
use crate::{Error, Model, OpeningSpec};

mod exits;
pub use exits::{Blocks, Exit, Stand};

/// Number of route variants: shortest, fewest fittings, along the grid axes.
pub const VARIANTS: usize = 3;
/// Gap kept to structure and other runs, m.
const GAP: f64 = 0.05;

/// Routing numbers kept as data: design velocities, conduit sizes, the cost weights of each
/// variant and the conduit overrides.
#[derive(serde::Deserialize)]
struct RouteTable {
    /// Design velocity of water, m/s (the check's limit is 1.5).
    water_velocity_m_s: f64,
    air_velocity_m_s: f64,
    /// Design velocity of sprinkler pipes, m/s.
    fire_velocity_m_s: f64,
    /// Factor on level metres outside the corridors in a building-wide layout.
    stray: f64,
    max_states: usize,
    /// A riser of the same system this near in plan is the same column, m (one per shaft).
    riser_join_m: f64,
    /// (largest cable count, conduit diameter mm); 0 takes everything above.
    conduit_mm: Vec<(usize, f64)>,
    variants: Vec<VariantCost>,
    power: PowerCost,
}

#[derive(serde::Deserialize)]
struct VariantCost {
    bend_cost: f64,
    axis_gain: Option<f64>,
    wall_cost: Option<f64>,
}

#[derive(serde::Deserialize)]
struct PowerCost {
    in_wall: f64,
    wall_cost: f64,
}

fn route_table() -> &'static RouteTable {
    static T: std::sync::OnceLock<RouteTable> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        serde_json::from_str(include_str!("../../data/route_rules.json"))
            .expect("route_rules.json is valid")
    })
}
/// Simultaneity of drains: Q = K * sqrt(sum of fixture flows), l/s.
const DRAIN_K: f64 = 0.5;
const MANNING_N: f64 = 0.013;
const ROUND_DUCT_MM: [u32; 12] = duct_sizing::ROUND_MM;
/// Devices per circuit at most.
const PER_CIRCUIT: usize = 8;

/// Where a network starts.
#[derive(Clone, Debug, PartialEq)]
pub enum RouteFrom {
    /// A component connector (a panel, an air handling unit, a boiler).
    Port { comp: i64, connector: String },
    /// A new riser at this plan point, through the level.
    Riser { x: f64, y: f64 },
    /// A run already in the model: branches tee into it.
    Run(i64),
}

/// What a storey's network knows of the whole building it belongs to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutPart {
    /// Absolute z of the main's axis.
    pub layer: f64,
    /// Other heights a run may cross other services at.
    pub hops: Vec<f64>,
    /// Absolute z of the underside of the structure above the storey.
    pub ceiling: f64,
    /// The beams the mains run under, or the same.
    pub soffit: f64,
    /// Plan outlines the mains keep to where they can: corridors.
    pub corridors: Vec<Vec<(f64, f64)>>,
    /// What the riser carries past this storey: (summed flow, largest single flow, devices);
    /// for power the largest load of a storey's board, W, and the boards.
    pub riser: (f64, f64, usize),
    /// Nothing of the system is served below: the riser starts just under the mains.
    pub lowest: bool,
    /// Sprinklers: heads taken to open together; more of them do not add to the flow.
    pub heads: Option<usize>,
    /// Power: devices of the storey a later step hangs on the same board; their cables pass the
    /// connection of the board and the riser too.
    pub later: Vec<(i64, String)>,
}

/// What a board feeds: number and load, W, of its lights and of its other devices.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PowerNeed {
    pub lights: (usize, f64),
    pub other: (usize, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct NetReq {
    /// System name: an existing system of that name is extended.
    pub name: String,
    pub kind: SystemKind,
    pub level: i64,
    pub from: RouteFrom,
    /// Target connectors: (component, connector).
    pub to: Vec<(i64, String)>,
    /// Rectangular ducts instead of round ones.
    pub rect: bool,
    /// Fixed size, mm: DN of pipes, diameter or width of ducts, diameter of conduits.
    pub size: Option<f64>,
    /// Fall of gravity drains, %.
    pub slope: f64,
    /// Which of the `VARIANTS`.
    pub variant: usize,
    /// Air ducts: equal-friction rate, Pa/m (None: the fixed velocity of the rules).
    pub friction: Option<f64>,
    /// Air ducts: velocity cap of equal-friction sizing, m/s.
    pub v_max: f64,
    /// Air ducts: thickness of insulation, m; it widens the clearance kept to everything.
    pub insulation: f64,
    /// Ceiling plenum (top of the suspended ceiling, underside of beams/slab), absolute z, m:
    /// horizontal runs stay inside it, terminals below are reached by drops.
    pub plenum: Option<(f64, f64)>,
    /// A part of a building-wide layout: where it runs and what passes through its riser.
    pub part: Option<LayoutPart>,
    /// Pipe insulation of the project country; set by the planner.
    pub(crate) pipe_ins: Option<&'static StdRule>,
    /// Level drain turns are two 45 degree bends; set by the planner.
    pub(crate) easy_turns: bool,
    /// Power: the cables, set by the planner; they size conduits and trays.
    pub(crate) cabling: Option<carrier::Cabling>,
    /// Rectangular ducts up to 0.3 m high, three times as wide as high; set by the planner where
    /// a round main finds no way. With `square` they are up to 0.4 m high, which needs 0.5 m
    /// clear under the structure.
    pub(crate) flat: bool,
    /// Flat ducts as narrow in plan as they are high, for a way a wide one does not have.
    pub(crate) square: bool,
}

impl NetReq {
    pub fn new(name: &str, kind: SystemKind, level: i64, from: RouteFrom) -> Self {
        NetReq {
            name: name.to_string(),
            kind,
            level,
            from,
            to: vec![],
            rect: false,
            size: None,
            slope: 2.0,
            variant: 0,
            friction: None,
            v_max: 8.0,
            insulation: 0.0,
            plenum: None,
            part: None,
            pipe_ins: None,
            easy_turns: false,
            cabling: None,
            flat: false,
            square: false,
        }
    }
}

/// What a planned network costs and how it sits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteMetrics {
    pub variant: usize,
    pub runs: usize,
    pub length: f64,
    pub elbows: usize,
    pub tees: usize,
    pub sleeves: usize,
    pub holes: usize,
    /// Pieces that come closer to a column, beam, door or window than their size allows.
    pub clashes: usize,
    pub z_min: f64,
    pub z_max: f64,
    /// Least fall of a drain piece, %.
    pub min_slope: Option<f64>,
    /// Targets no route reached.
    pub failed: Vec<(i64, String)>,
    /// Why, for each of them the search was asked for.
    pub why: Vec<route3d::Why>,
    /// What closes each of them in.
    pub shut: Vec<route3d::Shut>,
    /// Places the search looked at and searches given up: what the plan cost.
    pub tried: (usize, usize),
    /// Air ducts: friction and elbow loss of the worst path from the source to a terminal, Pa.
    pub critical_pa: Option<f64>,
    /// The terminal at the end of that path.
    pub critical_to: Option<(i64, String)>,
    /// The riser was asked where another system's run or a structure stands: how far it moved
    /// in plan (dx, dy), m.
    pub riser_shift: Option<(f64, f64)>,
    /// Metres laid outside the house.
    pub outdoors: f64,
    /// Runs that would need a slab cut larger than their body and clearance: errors, no cut made.
    pub bad_cuts: Vec<String>,
    /// Metres of level air duct below the ceiling, or below head height where there is none.
    pub low: f64,
}

/// The asked riser spot when `free` accepts it, else the nearest of a ring search round it
/// (0.1 m steps out to 1.5 m, eight directions) that `free` accepts, with the shift made; the
/// asked spot again when none is free, so the refusal stays.
fn free_riser_spot(at: V2, free: &dyn Fn(V2) -> bool) -> (V2, Option<(f64, f64)>) {
    if free(at) {
        return (at, None);
    }
    for k in 1..=15 {
        let r = k as f64 * 0.1;
        for d in 0..8 {
            let a = d as f64 * std::f64::consts::FRAC_PI_4;
            let (dx, dy) = (r * a.cos(), r * a.sin());
            let p = v2(at.x + dx, at.y + dy);
            if free(p) {
                return (p, Some((dx, dy)));
            }
        }
    }
    (at, None)
}

impl RouteMetrics {
    fn add(&mut self, o: &RouteMetrics) {
        let first = self.runs == 0;
        self.runs += o.runs;
        self.length += o.length;
        self.elbows += o.elbows;
        self.tees += o.tees;
        self.clashes += o.clashes;
        self.z_min = if first { o.z_min } else { self.z_min.min(o.z_min) };
        self.z_max = if first { o.z_max } else { self.z_max.max(o.z_max) };
        self.min_slope = match (self.min_slope, o.min_slope) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.failed.extend(o.failed.iter().cloned());
        self.why.extend(&o.why);
        self.shut.extend(&o.shut);
        self.tried = (self.tried.0 + o.tried.0, self.tried.1 + o.tried.1);
        self.riser_shift = self.riser_shift.or(o.riser_shift);
        self.outdoors += o.outdoors;
        self.low += o.low;
        self.bad_cuts.extend(o.bad_cuts.iter().cloned());
        if o.critical_pa > self.critical_pa {
            self.critical_pa = o.critical_pa;
            self.critical_to = o.critical_to.clone();
        }
    }
    /// Lower is better: metres plus fittings and crossings in equivalent metres.
    pub fn score(&self) -> f64 {
        self.length
            + 1.0 * (self.elbows + self.tees) as f64
            + 2.0 * (self.sleeves + self.holes) as f64
            + 1000.0 * (self.failed.len() + self.clashes + self.bad_cuts.len()) as f64
    }
}

/// A planned network: the build to apply and its metrics.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Planned {
    pub build: MepBuild,
    pub metrics: RouteMetrics,
}

#[derive(Clone)]
struct WallInfo {
    id: i64,
    /// Chords: start, end, arc length at the start.
    chords: Vec<(V2, V2, f64)>,
    t: f64,
    off: f64,
    z0: f64,
    h: f64,
}

#[derive(Clone)]
struct SlabInfo {
    id: i64,
    level: i64,
    ring: Vec<V2>,
    holes: Vec<(V2, V2)>,
    z0: f64,
    z1: f64,
}

/// The straight a connector needs before a run of its own size can turn, with that run's size.
fn way_out(p: &WorldPort) -> Option<Routed> {
    let d = pv(p.dir);
    let shape = match p.height {
        Some(h) => Shape::Rect { w: p.size, h },
        None => Shape::Round { d: p.size },
    };
    if d.len() < 1e-9 || !shape.valid() {
        return None;
    }
    let s = Section::new(p.domain, shape);
    let r = ddc_geom::mep::default_bend_radius(&s, false).max(ddc_geom::mep::default_bend_radius(&s, true));
    let c = half(&s);
    let a = pv(p.at);
    Some(Routed { a, b: a + d.normalized() * (r * 1.05 + c + GAP), clearance: c, lift: c })
}

/// The ways out of connectors no run has reached yet, those of `req` aside: a run laid across one
/// would leave its device without a connection. Beside a connector of `req` it is as wide as that
/// one's own run leaves it.
fn kept_ways(site: &Site, req: &NetReq) -> Vec<Routed> {
    let cell = |p: V3| ((p.x * 100.0).round() as i64, (p.y * 100.0).round() as i64, (p.z * 100.0).round() as i64);
    let met: std::collections::HashSet<(i64, i64, i64)> =
        site.others.iter().flat_map(|r| [cell(r.a), cell(r.b)]).collect();
    let taken = |p: V3| {
        let (x, y, z) = cell(p);
        (-1..=1).any(|i| (-1..=1).any(|j| (-1..=1).any(|k| met.contains(&(x + i, y + j, z + k)))))
    };
    let mut mine: std::collections::HashSet<(i64, &str)> = req.to.iter().map(|t| (t.0, t.1.as_str())).collect();
    if let RouteFrom::Port { comp, connector } = &req.from {
        mine.insert((*comp, connector.as_str()));
    }
    let (mut own, mut out) = (vec![], vec![]);
    for ((comp, name), p) in &site.ports {
        let Some(w) = way_out(p) else { continue };
        if mine.contains(&(*comp, name.as_str())) {
            own.push(w);
        } else if !taken(w.a) {
            out.push(w);
        }
    }
    let near = |a: &Routed, b: &Routed| {
        let c = a.clearance + b.clearance + GAP + 0.01;
        let apart = |a0: f64, a1: f64, b0: f64, b1: f64| a0.min(a1) > b0.max(b1) + c || b0.min(b1) > a0.max(a1) + c;
        let far = apart(a.a.x, a.b.x, b.a.x, b.b.x) || apart(a.a.y, a.b.y, b.a.y, b.b.y) || apart(a.a.z, a.b.z, b.a.z, b.b.z);
        let d = if far { c } else { route3d::seg_seg_dist(a.a, a.b, b.a, b.b) };
        (d < c).then(|| d - b.clearance - GAP - 0.01)
    };
    out.retain_mut(|w| {
        let c = own.iter().filter_map(|o| near(w, o)).fold(w.clearance, f64::min);
        (w.clearance, w.lift) = (c, c);
        c > 0.0
    });
    // the order of a map must not reach the plan
    out.sort_by(|a, b| {
        a.a.x.total_cmp(&b.a.x).then(a.a.y.total_cmp(&b.a.y)).then(a.a.z.total_cmp(&b.a.z)).then(a.clearance.total_cmp(&b.clearance))
    });
    out
}

/// The structure and the runs around a plan, read once.
#[derive(Clone)]
struct Site {
    obstacles: Vec<Obstacle>,
    /// Equipment (by its component) and stairs: routes go round them.
    bodies: Vec<(Option<i64>, Obstacle)>,
    walls: Vec<WallInfo>,
    slabs: Vec<SlabInfo>,
    /// Bottom and top of every beam.
    beams: Vec<(f64, f64)>,
    /// Segments of runs in the model and of runs planned so far.
    others: Vec<Routed>,
    /// Ceilings: level, outline, bottom.
    ceilings: Vec<(i64, Vec<V2>, f64)>,
    /// Risers by system name: in the model and planned so far.
    stacks: Vec<Stack>,
    /// Vertical pieces that cross no level: the foot of a layout's riser is one of them.
    feet: Vec<Stack>,
    /// Runs of the model that are one vertical piece ending on no connector.
    risers: Vec<Stack>,
    /// Riser points the requests of this plan ask for (system name, level, plan point, half
    /// size): other systems route clear of them before those risers are laid.
    reserved: Vec<(String, i64, V2, f64)>,
    levels: Vec<(i64, f64)>,
    ports: HashMap<(i64, String), WorldPort>,
    axes: (Vec<f64>, Vec<f64>),
    lo: V2,
    hi: V2,
}

impl Site {
    fn lay_riser(&mut self, system: &str, a: V3, b: V3) {
        let zs: Vec<f64> = self.levels.iter().map(|l| l.1).collect();
        self.stacks.extend(stack_of(system, a, b, &zs));
        self.feet.extend(foot_of(system, a, b, &zs));
    }

    /// How much is laid: segments, stacks, feet.
    fn laid(&self) -> [usize; 3] {
        [self.others.len(), self.stacks.len(), self.feet.len()]
    }

    /// Takes over what `o` laid since `from`.
    fn take_from(&mut self, o: &Site, [n, s, f]: [usize; 3]) {
        self.others.extend_from_slice(&o.others[n..]);
        self.stacks.extend_from_slice(&o.stacks[s..]);
        self.feet.extend_from_slice(&o.feet[f..]);
    }
}

/// What a request needs from the project besides the site, read before it is planned: planning
/// itself touches no database and may run on any thread.
struct Known {
    /// The request's terminals and what each carries.
    ends: (Vec<Terminal>, Vec<Load>),
    /// Height of the top storey.
    top: f64,
    systems: Vec<super::MepSystem>,
    /// The run the route starts from.
    run: Option<RunSpec>,
}

fn pv(p: (f64, f64, f64)) -> V3 {
    v3(p.0, p.1, p.2)
}

fn tp(p: V3) -> (f64, f64, f64) {
    (p.x, p.y, p.z)
}

/// Clear height kept under a level air duct where no ceiling hides it, m.
const HEAD: f64 = 2.1;

/// Outlines of the walls at a level; empty where they enclose no room or most of the targets
/// stand outside them, so "outside the house" says nothing.
fn house_of(obstacles: &[Obstacle], zl: f64, targets: &[Terminal]) -> Vec<Vec<V2>> {
    let z = zl + 1.0;
    let walls: Vec<Vec<V2>> = obstacles
        .iter()
        .filter(|o| o.pass == Pass::Wall && o.z0 <= z && z <= o.z1)
        .map(|o| o.ring.clone())
        .collect();
    let a = ddc_geom::rooms::arrange(&walls, ddc_geom::math::Tol::default());
    let inside = targets.iter().filter(|t| {
        a.outlines.iter().any(|r| point_in_ring(v2(t.at.x, t.at.y), r) >= 0)
    });
    if a.rooms.is_empty() || inside.count() * 2 <= targets.len() {
        return vec![];
    }
    a.outlines
}

/// Half the height of a section.
fn duct_half(s: &Section) -> f64 {
    match s.envelope() {
        Shape::Round { d } => d / 2.0,
        Shape::Rect { h, .. } | Shape::Oval { h, .. } => h / 2.0,
    }
}

/// Half the envelope across, for clearances and sleeves.
fn half(s: &Section) -> f64 {
    match s.envelope() {
        Shape::Round { d } => d / 2.0,
        Shape::Rect { w, h } | Shape::Oval { w, h } => w.hypot(h) / 2.0,
    }
}

/// A straight of a run as others keep clear of it.
fn routed(s: &Section, a: V3, b: V3) -> Routed {
    let clearance = half(s);
    let level = (a.z - b.z).abs() < 1e-6;
    Routed { a, b, clearance, lift: if level { duct_half(s) } else { clearance } }
}

fn material_of(kind: SystemKind) -> PipeMaterial {
    match kind {
        SystemKind::ColdWater | SystemKind::HotWater | SystemKind::MedicalGas => PipeMaterial::Copper,
        SystemKind::Sanitary => PipeMaterial::Pvc,
        _ => PipeMaterial::Steel,
    }
}

fn domain_of(kind: SystemKind) -> Domain {
    match kind {
        SystemKind::Power => Domain::Conduit,
        k => k.domains()[0],
    }
}

/// Cables leave their tray or conduit at any point; ducts and pipes need a fitting with a straight.
fn branches_anywhere(kind: SystemKind) -> bool {
    matches!(domain_of(kind), Domain::Conduit | Domain::CableTray)
}

/// Distance of the kind's layer below the ceiling limit, m: networks stack instead of meeting.
fn layer_drop(kind: SystemKind) -> f64 {
    match kind {
        SystemKind::Power => 0.0,
        SystemKind::Sprinkler => 0.1,
        SystemKind::HotWater => 0.3,
        SystemKind::Heating => 0.2,
        SystemKind::ColdWater => 0.4,
        SystemKind::ChilledWater => 0.45,
        SystemKind::Sanitary => 0.0,
        SystemKind::SupplyAir => 0.5,
        SystemKind::ReturnAir => 0.5,
        SystemKind::ExhaustAir => 0.5,
        SystemKind::MedicalGas => 0.55,
    }
}

/// Half-full capacity of a drain (Manning), l/s.
fn drain_capacity(d: f64, pct: f64) -> f64 {
    let a = std::f64::consts::PI * d * d / 8.0;
    a * (d / 4.0).powf(2.0 / 3.0) * (pct / 100.0).sqrt() / MANNING_N * 1000.0
}

/// The circuits of a planned power network, without the devices no route reached.
fn hang_circuits(build: &mut MepBuild, specs: Vec<CircuitSpec>, failed: &[(i64, String)]) {
    let sys = build.runs.first().map(|r| r.0);
    for mut spec in specs {
        spec.devices.retain(|d| !failed.iter().any(|f| f.0 == d.comp && f.1 == d.connector));
        if !spec.devices.is_empty() {
            build.circuits.push((sys, spec));
        }
    }
}

/// Plans of a power network at most: each sizes the carriers for the cables of the one before.
/// Sections only grow, so it settles; a carrier still overfilled is named by the cable fill check.
const SIZING_ROUNDS: u32 = 8;
/// From this plan on every circuit gets the room of one step more, not only those that outgrew it.
const AHEAD_FROM: u32 = 3;

/// The plan of the last sizing round: `plan` tells whether its cables outgrew their carriers and
/// wants one more. A round that meets the end of the time leaves the plan before it whole.
fn settle<T>(mut plan: impl FnMut(u32) -> Result<(T, bool), Error>) -> Result<T, Error> {
    let (mut best, mut grown) = plan(1)?;
    for round in 2..=SIZING_ROUNDS {
        if !grown {
            break;
        }
        // the owner's end is this round's too, met here without the owner hearing it
        let day = web_time::Instant::now() + std::time::Duration::from_secs(86_400);
        let own = ddc_geom::cancel::current().unwrap_or_default().part(day);
        match ddc_geom::cancel::scope(&own, || plan(round)) {
            Ok(next) if !own.heard() => (best, grown) = next,
            Err(e) if !own.heard() => return Err(e),
            _ => break,
        }
    }
    Ok(best)
}

/// Takes the raised sections of the planned circuits into the cables the carriers are sized for;
/// whether any outgrew them. The next plan runs elsewhere and may ask for one step more, so the
/// carriers get room for it, but a circuit alone in a conduit gets no tray for that.
fn carry_grown(req: &mut NetReq, specs: &mut [CircuitSpec], build: &MepBuild, sections: &[f64], round: u32) -> bool {
    let mut grown = false;
    for (_, c) in &build.circuits {
        let Some(k) = specs.iter().position(|s| c.devices.first().is_some_and(|d| s.devices.contains(d))) else { continue };
        specs[k].cable = specs[k].cable.max(c.cable);
        let Some(a) = req.cabling.as_mut().and_then(|x| x.areas.get_mut(k)) else { continue };
        let now = carrier::cable_area(c.cable, c.poles);
        let outgrown = now > *a + 1e-6;
        if outgrown || round >= AHEAD_FROM {
            let next = sections.iter().find(|x| **x > c.cable + 1e-9).map(|x| carrier::cable_area(*x, c.poles));
            let alike = |n: &f64| carrier::carrier(*n).domain == carrier::carrier(now).domain;
            *a = a.max(next.filter(alike).unwrap_or(now));
            grown |= outgrown;
        }
    }
    grown
}

/// Whether the board (the target of no circuit) is among the targets no run reached.
fn board_lost(failed: &[usize], of: &[Option<usize>]) -> bool {
    failed.iter().any(|i| of[*i].is_none())
}

/// What a plan of a storey leaves without power, to compare two: a target counts one, the board
/// as much as a full circuit more.
fn left_dark(failed: &[usize], of: &[Option<usize>]) -> usize {
    failed.len() + if board_lost(failed, of) { PER_CIRCUIT } else { 0 }
}

/// Whether plan `a` serves more of the request than `b`.
fn serves_more(req: &NetReq, a: &Tree, b: &Tree) -> bool {
    let lost = |t: &Tree| req.cabling.as_ref().map_or(t.failed.len(), |c| left_dark(&t.failed, &c.of));
    lost(a) < lost(b)
}

/// `f` of every index below `n`, in order, on as many threads as the kernel uses. Workers see the
/// caller's stop, and it hears their ticks.
/// The browser has no threads to spawn: it goes through the indices in order.
#[cfg(target_arch = "wasm32")]
fn each_of<R: Send>(n: usize, f: &(dyn Fn(usize) -> R + Sync)) -> Vec<R> {
    (0..n).map(f).collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn each_of<R: Send>(n: usize, f: &(dyn Fn(usize) -> R + Sync)) -> Vec<R> {
    let threads = ddc_geom::layered::threads().min(n);
    if threads <= 1 {
        return (0..n).map(f).collect();
    }
    let token = ddc_geom::cancel::current();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (tell, ticks) = std::sync::mpsc::channel::<()>();
    let (token, next) = (token.as_ref(), &next);
    let mut out: Vec<(usize, R)> = std::thread::scope(|sc| {
        let work: Vec<_> = (0..threads)
            .map(|_| {
                let tell = tell.clone();
                sc.spawn(move || {
                    ddc_geom::cancel::adopt(token, || {
                        let tick = Box::new(move || drop(tell.send(())));
                        route3d::with_ticks(tick, || {
                            let mut own = vec![];
                            loop {
                                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if i >= n {
                                    break own;
                                }
                                own.push((i, f(i)));
                            }
                        })
                    })
                })
            })
            .collect();
        drop(tell);
        for () in ticks {
            route3d::tick();
        }
        work.into_iter().flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    out.sort_by_key(|r| r.0);
    out.into_iter().map(|r| r.1).collect()
}

/// What flows downstream of a piece: summed flow, largest single flow, largest port, devices.
#[derive(Clone, Copy, Debug, Default)]
struct Load {
    flow: f64,
    peak: f64,
    port: f64,
    count: usize,
    /// Space of the cables, mm2. They do not add up over a tree: set by piece.
    cables: f64,
}

impl Load {
    fn plus(self, o: Load) -> Load {
        Load {
            flow: self.flow + o.flow,
            peak: self.peak.max(o.peak),
            port: self.port.max(o.port),
            count: self.count + o.count,
            cables: self.cables.max(o.cables),
        }
    }
}

/// Friction loss, Pa/m, of `q` m3/h in a duct section.
fn duct_friction(sec: &Section, q: f64) -> (f64, f64) {
    match sec.shape {
        Shape::Round { d } => (
            duct_sizing::friction_round(q, d),
            duct_sizing::velocity(q, std::f64::consts::PI * d * d / 4.0),
        ),
        Shape::Rect { w, h } | Shape::Oval { w, h } => {
            (duct_sizing::friction_rect(q, w, h), duct_sizing::velocity(q, w * h))
        }
    }
}

/// Worst source-to-terminal loss of a routed air tree, Pa, and the branch it ends on.
/// Branch points run from the terminal (0) to the join (length); `pieces[i]` holds the cuts
/// and the load between them.
fn critical(
    req: &NetReq,
    tree: &Tree,
    kids: &[Vec<(f64, usize)>],
    pieces: &[(Vec<f64>, Vec<Load>)],
) -> Result<Option<(f64, usize)>, Error> {
    let n = tree.branches.len();
    // loss along branch i from parameter s up to its join
    let from = |i: usize, s: f64| -> Result<f64, Error> {
        let (cuts, loads) = &pieces[i];
        let pts = &tree.branches[i].points;
        let mut sum = 0.0;
        for k in 0..loads.len() {
            let (a, b) = (cuts[k].max(s), cuts[k + 1]);
            if b <= a {
                continue;
            }
            let sec = size_for(req, loads[k])?.0;
            sum += duct_friction(&sec, loads[k].flow).0 * (b - a);
        }
        let mut at = 0.0;
        for w in pts.windows(3) {
            at += (w[1] - w[0]).len();
            let (u, v) = ((w[1] - w[0]).normalized(), (w[2] - w[1]).normalized());
            if at + 1e-9 < s || u.cross(v).len() < 1e-6 {
                continue;
            }
            let k = cuts.iter().rposition(|c| *c <= at + 1e-9).unwrap_or(0).min(loads.len() - 1);
            let sec = size_for(req, loads[k])?.0;
            let vel = duct_friction(&sec, loads[k].flow).1;
            sum += duct_sizing::ZETA_ELBOW * duct_sizing::dynamic(vel);
        }
        Ok(sum)
    };
    let mut join_at = vec![(None, 0.0); n];
    for (p, k) in kids.iter().enumerate() {
        for &(at, c) in k {
            join_at[c] = (Some(p), at);
        }
    }
    let mut best: Option<(f64, usize)> = None;
    for i in 0..n {
        if tree.failed.contains(&tree.branches[i].target) {
            continue;
        }
        let mut sum = from(i, 0.0)?;
        let mut cur = i;
        let mut guard = 0;
        while let (Some(p), at) = join_at[cur] {
            sum += from(p, at)?;
            cur = p;
            guard += 1;
            if guard > n {
                break;
            }
        }
        if best.is_none_or(|b| sum > b.0) {
            best = Some((sum, i));
        }
    }
    Ok(best)
}

/// Replaces level square corners by two 45 degree bends `c` from the corner, where both legs
/// keep `keep` of straight, no branch joins near and `free` allows the new piece.
pub(super) fn ease_turns(
    pts: &mut Vec<V3>,
    c: f64,
    keep: f64,
    joins: &[V3],
    free: &dyn Fn(V3, V3) -> bool,
) {
    let mut out: Vec<V3> = vec![];
    for i in 0..pts.len() {
        let p = pts[i];
        if i == 0 || i + 1 == pts.len() {
            out.push(p);
            continue;
        }
        let (u, w) = (pts[i - 1] - p, pts[i + 1] - p);
        let level = |d: V3| d.z.abs() < 0.2 * d.x.hypot(d.y);
        let square = u.normalized().dot(w.normalized()).abs() < 0.1;
        let room = u.len().min(w.len()) > 2.0 * c + keep;
        let alone = joins.iter().all(|j| (*j - p).len() > c + keep);
        let (a, b) = (p + u.normalized() * c, p + w.normalized() * c);
        if level(u) && level(w) && square && room && alone && free(a, b) {
            out.extend([a, b]);
        } else {
            out.push(p);
        }
    }
    *pts = out;
}

/// Design velocity, m/s, and flow, l/s, of a pressure pipe carrying `l`.
fn pipe_load(req: &NetReq, l: &Load) -> (f64, f64) {
    let t = route_table();
    match req.part.as_ref().and_then(|p| p.heads) {
        Some(n) => (t.fire_velocity_m_s, l.flow.min(n as f64 * l.peak)),
        None => (t.water_velocity_m_s, l.flow),
    }
}

/// The section of the riser of a request: in a building-wide layout round, for the flow that
/// passes it on the way to other storeys; else the trunk's.
fn riser_size(
    req: &NetReq,
    trunk: (Section, Option<PipeMaterial>, Option<u32>),
) -> Result<(Section, Option<PipeMaterial>, Option<u32>), Error> {
    let Some(p) = &req.part else { return Ok(trunk) };
    let mut q = req.clone();
    q.rect = false;
    q.size = None;
    let own = size_for(&q, Load {
        flow: p.riser.0,
        peak: p.riser.1,
        port: 0.0,
        count: p.riser.2,
        cables: req.cabling.as_ref().map_or(0.0, |c| c.in_riser()),
    })?;
    // never narrower than what runs into it; a flat main is wider than its riser
    Ok(if !req.flat && half(&own.0) < half(&trunk.0) { trunk } else { own })
}

/// The section of a piece carrying `l`.
fn size_for(req: &NetReq, l: Load) -> Result<(Section, Option<PipeMaterial>, Option<u32>), Error> {
    let domain = domain_of(req.kind);
    // the plant hangs on the same tree as what it serves: no pipe carries more than the system
    let cap = req.part.as_ref().map(|p| p.riser.0).filter(|q| *q > 0.0).unwrap_or(f64::INFINITY);
    let l = Load { flow: l.flow.min(cap), ..l };
    match domain {
        Domain::Pipe => {
            let m = material_of(req.kind);
            let sizes = m.sizes();
            let fixed = req.size.map(|s| s.round() as u32);
            let min_dn = (l.port * 1000.0 - 1e-6).max(0.0);
            let pick = sizes.iter().find(|x| match fixed {
                Some(dn) => x.dn >= dn,
                None => {
                    let d = x.id();
                    let ok = if req.kind == SystemKind::Sanitary {
                        let q = (DRAIN_K * l.flow.sqrt()).max(l.peak);
                        drain_capacity(d, req.slope.max(0.5)) >= q
                    } else {
                        let (v, q) = pipe_load(req, &l);
                        std::f64::consts::PI * d * d / 4.0 * v * 1000.0 >= q
                    };
                    ok && x.dn as f64 >= min_dn
                }
            });
            let x = pick.or(sizes.last()).copied().ok_or_else(|| {
                Error::Invalid(format!("no sizes in {} catalog", m.name()))
            })?;
            let mut sec = Section::new(Domain::Pipe, Shape::Round { d: x.od });
            sec.wall = x.wall;
            if let Some(rule) = req.pipe_ins {
                let s = spec_of(req.level, (sec, Some(m), Some(x.dn)), &[]);
                sec.insulation = rule.of_run(&s).unwrap_or(0.0) / 1000.0;
            }
            Ok((sec, Some(m), Some(x.dn)))
        }
        Domain::Duct => {
            let area = l.flow / 3600.0 / route_table().air_velocity_m_s;
            let shape = match (req.rect, req.size, req.friction) {
                (false, Some(d), _) => Shape::Round { d: d / 1000.0 },
                (false, None, Some(f)) => Shape::Round {
                    d: duct_sizing::pick_round(l.flow, f, req.v_max, l.port, &ROUND_DUCT_MM),
                },
                (true, None, Some(f)) => {
                    let h_max = req.plenum.map_or(0.4, |(lo, hi)| {
                        (hi - lo - 2.0 * (GAP + req.insulation)).clamp(0.1, 0.4)
                    });
                    let (w, h) = duct_sizing::pick_rect(l.flow, f, req.v_max, h_max, 0.1);
                    Shape::Rect { w: w.max(l.port), h }
                }
                (false, None, None) => {
                    let d = ROUND_DUCT_MM
                        .iter()
                        .map(|d| *d as f64 / 1000.0)
                        .find(|d| std::f64::consts::PI * d * d / 4.0 >= area && *d >= l.port)
                        .unwrap_or(1.0);
                    Shape::Round { d }
                }
                (true, size, _) => {
                    // a branch no higher than a flat duct stays round: the way kept free at its
                    // connector is as wide as the connector, not as a square from corner to corner
                    let round = ROUND_DUCT_MM.iter().map(|d| *d as f64 / 1000.0).find(|d| {
                        std::f64::consts::PI * d * d / 4.0 >= area && *d >= l.port
                    });
                    let h = match req.flat {
                        true if req.square => (area.sqrt() / 0.05).ceil().clamp(4.0, 8.0) * 0.05,
                        true => ((area / 3.0).sqrt() / 0.05).ceil().clamp(4.0, 6.0) * 0.05,
                        false => 0.2f64.max(l.port.min(0.4)),
                    };
                    let w = size.map(|s| s / 1000.0).unwrap_or_else(|| {
                        ((area / h / 0.05).ceil() * 0.05).max(0.1).max(l.port)
                    });
                    match round.filter(|d| req.flat && size.is_none() && *d <= h + 1e-9) {
                        Some(d) => Shape::Round { d },
                        None => Shape::Rect { w, h },
                    }
                }
            };
            let mut sec = Section::new(Domain::Duct, shape);
            sec.wall = 0.0008;
            sec.insulation = req.insulation.max(0.0);
            Ok((sec, None, None))
        }
        _ if req.cabling.is_some() && req.size.is_none() => Ok((carrier::carrier(l.cables), None, None)),
        _ => {
            // circuits not known yet: as many as the devices make
            let cables = l.count.div_ceil(PER_CIRCUIT) as f64 * carrier::cable_area(2.5, 1);
            let sec = carrier::carrier(cables);
            let most = route_table().conduit_mm.iter().map(|x| x.0).max().unwrap_or(0);
            if req.size.is_none() && l.count > most && sec.domain == Domain::CableTray {
                return Ok((sec, None, None));
            }
            let d = req.size.map(|s| s / 1000.0).unwrap_or_else(|| {
                route_table()
                    .conduit_mm
                    .iter()
                    .find(|(n, _)| *n == 0 || l.count <= *n)
                    .map_or(0.05, |x| x.1 / 1000.0)
            });
            Ok((Section::new(Domain::Conduit, Shape::Round { d: d.max(l.port) }), None, None))
        }
    }
}

/// Shortest straight into a tee: the fitting sets the branch back by the main's junction leg,
/// and the branch's elbow takes its tangent after that (a trunk-size branch at most).
pub(super) fn tee_leg(level: i64, sec: (Section, Option<PipeMaterial>, Option<u32>)) -> f64 {
    let s = spec_of(level, sec, &[]);
    ddc_geom::mep::junction_leg(&sec.0) + s.radius(false).max(s.radius(true))
}

fn spec_of(level: i64, sec: (Section, Option<PipeMaterial>, Option<u32>), pts: &[V3]) -> RunSpec {
    let mut r = RunSpec::new(0, level, sec.0, pts.iter().map(|p| tp(*p)).collect());
    r.material = sec.1;
    r.dn = sec.2;
    r
}

/// From where each elbow of a run begins to where it ends.
fn elbow_chords(r: &RunSpec) -> Vec<(V3, V3)> {
    let (p, rad) = (r.pts(), r.radius(false).max(r.radius(true)));
    let turns = p.windows(3).filter_map(|w| {
        let (u, v) = (w[0] - w[1], w[2] - w[1]);
        let half = u.normalized().dot(v.normalized()).clamp(-1.0, 1.0).acos() / 2.0;
        let t = (rad / half.tan()).min(u.len()).min(v.len());
        (t > 1e-6).then(|| (w[1] + u.normalized() * t, w[1] + v.normalized() * t))
    });
    turns.collect()
}

/// Arc length of the point `q` on the polyline.
fn param_on(p: &[V3], q: V3) -> f64 {
    let (mut best, mut at, mut acc) = (f64::INFINITY, 0.0, 0.0);
    for w in p.windows(2) {
        let d = w[1] - w[0];
        let l = d.len();
        let t = if l > 1e-12 {
            ((q - w[0]).dot(d) / (l * l)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let e = (w[0] + d * t - q).len();
        if e < best {
            best = e;
            at = acc + t * l;
        }
        acc += l;
    }
    at
}

/// The polyline between arc lengths s0 and s1.
fn slice(p: &[V3], s0: f64, s1: f64) -> Vec<V3> {
    let mut out = vec![];
    let mut acc = 0.0;
    for w in p.windows(2) {
        let l = (w[1] - w[0]).len();
        let at = |s: f64| w[0] + (w[1] - w[0]) * ((s - acc) / l).clamp(0.0, 1.0);
        if acc + l >= s0 - 1e-9 && acc <= s1 + 1e-9 && l > 1e-12 {
            let a = at(s0.max(acc));
            let b = at(s1.min(acc + l));
            if out.last().is_none_or(|q: &V3| (*q - a).len() > 1e-9) {
                out.push(a);
            }
            if (b - a).len() > 1e-9 {
                out.push(b);
            }
        }
        acc += l;
    }
    route3d::clean(&out)
}

type RunSize = (Section, Option<PipeMaterial>, Option<u32>);

/// The section a connector of size `port` (m) takes, when the run that ends there has another:
/// pipes the catalogue size of that DN, ducts and conduits round at its diameter.
fn port_section(req: &NetReq, port: f64, run: &RunSpec) -> Result<Option<RunSize>, Error> {
    if !(port.is_finite() && port > 0.0) {
        return Ok(None);
    }
    let mut q = req.clone();
    q.size = Some(port * 1000.0);
    q.rect = false;
    q.friction = None;
    let s = size_for(&q, Load { port, ..Load::default() })?;
    let same = match (s.2, run.dn) {
        (Some(a), Some(b)) => a == b,
        _ => {
            let ((a, b), (c, d)) = (s.0.shape.wh(), run.section.shape.wh());
            (a - c).abs() < 5e-4 && (b - d).abs() < 5e-4
        }
    };
    Ok((!same).then_some(s))
}

/// `run` split next to its start (the target connector) into a short piece of section `s` and
/// the rest: the network puts the reducer between them, on the rest. The cut sits in the first
/// straight when the reducer and the next elbow fit after it, else at its corner.
fn port_piece(run: &RunSpec, s: RunSize) -> Vec<RunSpec> {
    let p = run.pts();
    let total = route3d::poly_len(&p);
    let first = (p[1] - p[0]).len();
    let short = (first / 3.0).min(0.15);
    let room = ddc_geom::mep::transition_length(&s.0, &run.section) + run.radius(false).max(run.radius(true));
    let cut = if p.len() == 2 || first - short >= room + 0.02 { short } else { first };
    if cut < 0.02 || total - cut < 0.02 {
        return vec![run.clone()];
    }
    let mut end = spec_of(run.level, s, &slice(&p, 0.0, cut));
    end.slope = run.slope;
    let mut rest = run.clone();
    rest.points = slice(&p, cut, total).iter().map(|q| tp(*q)).collect();
    vec![end, rest]
}

impl Model {
    /// World boxes of equipment and stairs. A run never passes through them by itself.
    pub(super) fn route_bodies(&self) -> Result<Vec<(Option<i64>, Obstacle)>, Error> {
        let mut out = vec![];
        {
            let mut st = self.db.prepare(
                "SELECT q.comp,q.x0,q.y0,q.z0,q.x1,q.y1,q.z1 FROM comp_qty q \
                 JOIN comp c ON c.id=q.comp JOIN comp_type t ON t.id=c.ctype \
                 JOIN comp_family f ON f.id=t.family WHERE f.category='equipment' ORDER BY q.comp",
            )?;
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    v3(r.get(1)?, r.get(2)?, r.get(3)?),
                    v3(r.get(4)?, r.get(5)?, r.get(6)?),
                ))
            })?;
            for x in rows {
                let (id, lo, hi) = x?;
                out.push((Some(id), Obstacle::aabb(lo, hi, Pass::Block, id)));
            }
        }
        for l in self.level_list()? {
            for id in self.stairs(l.0)? {
                let Ok(ms) = self.stair_meshes(id) else { continue };
                let pts: Vec<V3> = ms.iter().flat_map(|m| m.positions.iter().copied()).collect();
                if !pts.is_empty() {
                    let b = clash::Aabb::of(pts);
                    out.push((None, Obstacle::aabb(b.min, b.max, Pass::Block, id)));
                }
            }
        }
        Ok(out)
    }

    /// The bodies a request keeps clear of: not its own components, nor one its ends are in.
    fn bodies_of(site: &Site, req: &NetReq) -> Vec<Obstacle> {
        let mut own: Vec<i64> = req.to.iter().map(|t| t.0).collect();
        let mut ends: Vec<V3> = vec![];
        if let RouteFrom::Port { comp, .. } = &req.from {
            own.push(*comp);
        }
        for ((c, _), p) in &site.ports {
            if own.contains(c) {
                ends.push(pv(p.at));
            }
        }
        let holds = |o: &Obstacle, p: &V3| {
            let (lo, hi) = (o.ring[0], o.ring[2]);
            (lo.x..=hi.x).contains(&p.x)
                && (lo.y..=hi.y).contains(&p.y)
                && (o.z0..=o.z1).contains(&p.z)
        };
        site.bodies
            .iter()
            .filter(|(c, o)| {
                c.is_none_or(|c| !own.contains(&c)) && !ends.iter().any(|p| holds(o, p))
            })
            .map(|(_, o)| o.clone())
            .collect()
    }

    /// One network kept clear of equipment and stairs. Where no such way exists the old one is
    /// taken, and what it hits is counted in the clashes.
    fn plan_one(site: &mut Site, known: &Known, req: &NetReq) -> Result<(MepBuild, RouteMetrics), Error> {
        let bodies = Self::bodies_of(site, req);
        if bodies.is_empty() {
            let before = (domain_of(req.kind) == Domain::Duct).then(|| site.clone());
            let best = Self::plan_clear(site, known, req, (&[], &[]), false);
            return Self::or_flat(site, known, before, req, &[], best);
        }
        let mut tried = site.clone();
        let clear = Self::plan_clear(&mut tried, known, req, (&bodies, &bodies), false);
        if clear.as_ref().is_ok_and(|r| r.1.failed.is_empty()) {
            *site = tried;
            return clear;
        }
        if ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        let before = (domain_of(req.kind) == Domain::Duct).then(|| site.clone());
        // a layout names the end it cannot reach instead of passing through equipment
        if req.part.is_some() && clear.is_ok() {
            *site = tried;
            return Self::or_flat(site, known, before, req, &bodies, clear);
        }
        let through = Self::plan_clear(site, known, req, (&[], &bodies), false);
        let best = match (clear, through) {
            (Ok(c), Ok(t)) if c.1.failed.len() > t.1.failed.len() => Ok(t),
            (Ok(c), _) => {
                *site = tried;
                Ok(c)
            }
            (Err(_), t) => t,
        };
        Self::or_flat(site, known, before, req, &bodies, best)
    }

    /// `best`, or the same network in another section where that serves more of the targets: flat
    /// (a round main takes its whole diameter from a low storey), then in a layout square.
    fn or_flat(
        site: &mut Site,
        known: &Known,
        before: Option<Site>,
        req: &NetReq,
        bodies: &[Obstacle],
        best: Result<(MepBuild, RouteMetrics), Error>,
    ) -> Result<(MepBuild, RouteMetrics), Error> {
        let free = req.size.is_none() && req.plenum.is_none() && req.friction.is_none() && !req.rect;
        let Some(before) = before.filter(|_| free) else { return best };
        // a layout has one way more: its main from a single connector cannot be helped by a second
        let shapes: &[bool] = if req.part.is_some() { &[false, true] } else { &[false] };
        let mut best = best;
        for &square in shapes {
            let missed = best.as_ref().map_or(req.to.len(), |b| b.1.failed.len());
            if missed == 0 {
                break;
            }
            let mut tried = before.clone();
            let flat = NetReq { rect: true, flat: true, square, ..req.clone() };
            match Self::plan_clear(&mut tried, known, &flat, (bodies, bodies), false) {
                Ok(f) if f.1.failed.len() < missed => {
                    *site = tried;
                    best = Ok(f);
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                _ => {}
            }
        }
        best
    }

    fn read_site(&self) -> Result<Site, Error> {
        let _s = crate::perf::span("mep.read_site");
        let mut obstacles = vec![];
        let mut walls = vec![];
        let mut lo = v2(f64::INFINITY, f64::INFINITY);
        let mut hi = v2(f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut grow = |p: V2| {
            lo = v2(lo.x.min(p.x), lo.y.min(p.y));
            hi = v2(hi.x.max(p.x), hi.y.max(p.y));
        };
        let mut opens: HashMap<i64, Vec<([f64; 4], String)>> = HashMap::new();
        {
            let mut so = self
                .db
                .prepare("SELECT wall, along, width, sill, height, kind FROM opening")?;
            let r = so.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    [r.get::<_, f64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
                    r.get::<_, String>(5)?,
                ))
            })?;
            for x in r {
                let (w, o, k) = x?;
                opens.entry(w).or_default().push((o, k));
            }
        }
        let mut st = self.db.prepare(
            "SELECT w.id,w.ax,w.ay,w.bx,w.by,w.base_offset+l.elevation,w.height,w.offset0,w.bulge,\
             (SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype) \
             FROM wall w JOIN level l ON l.id=w.level ORDER BY w.id",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                [r.get::<_, f64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
                (r.get::<_, f64>(5)?, r.get::<_, f64>(6)?),
                r.get::<_, Option<f64>>(7)?,
                r.get::<_, f64>(8)?,
                r.get::<_, Option<f64>>(9)?.unwrap_or(0.0),
            ))
        })?;
        for x in rows {
            let (id, [ax, ay, bx, by], (z0, h), off0, bulge, t) = x?;
            let off = off0.map(|o| o - t / 2.0).unwrap_or(0.0);
            let (a, b) = (v2(ax, ay), v2(bx, by));
            let pts = arc_points(a, b, bulge);
            let seg = arc_len(a, b, bulge) / (pts.len() - 1).max(1) as f64;
            let mut chords = vec![];
            for (k, w) in pts.windows(2).enumerate() {
                let fp = clash::wall_footprint(w[0], w[1], t, off);
                if fp.len() < 3 || !(seg > 1e-9) {
                    continue;
                }
                fp.iter().for_each(|p| grow(*p));
                let s0 = seg * k as f64;
                chords.push((w[0], w[1], s0));
                obstacles.push(Obstacle {
                    ring: fp,
                    z0,
                    z1: z0 + h,
                    pass: Pass::Wall,
                    tag: id,
                });
                // doors and windows are never crossed
                for ([along, width, sill, oh], kind) in opens.get(&id).into_iter().flatten() {
                    if kind == "void" {
                        continue;
                    }
                    let (u0, u1) = (along.max(s0), (along + width).min(s0 + seg));
                    if u1 - u0 > 1e-9 {
                        let at = |u: f64| w[0] + (w[1] - w[0]) * ((u - s0) / seg);
                        // as far before the opening on either side of the wall
                        let ofp = clash::wall_footprint(at(u0), at(u1), t + 0.4, off);
                        obstacles.push(Obstacle {
                            ring: ofp,
                            z0: z0 + sill,
                            z1: z0 + sill + oh,
                            pass: Pass::Block,
                            tag: id,
                        });
                    }
                }
            }
            walls.push(WallInfo {
                id,
                chords,
                t,
                off,
                z0,
                h,
            });
        }
        let mut slabs = vec![];
        let rows: Vec<(i64, i64, f64, f64)> = self
            .db
            .prepare(
                "SELECT s.id, s.level, l.elevation + s.offset, \
                 (SELECT SUM(thickness) FROM slab_type_layer WHERE stype=s.stype) \
                 FROM slab s JOIN level l ON l.id=s.level ORDER BY s.id",
            )?
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
                ))
            })?
            .collect::<Result<_, _>>()?;
        for (id, level, top, t) in rows {
            let rings = self.slab_rings(id)?;
            let Some(outer) = rings.first() else { continue };
            let ring: Vec<V2> = outer.iter().map(|p| v2(p.0, p.1)).collect();
            let bb = |r: &[V2]| {
                r.iter().fold(
                    (v2(f64::INFINITY, f64::INFINITY), v2(f64::NEG_INFINITY, f64::NEG_INFINITY)),
                    |(a, b), p| (v2(a.x.min(p.x), a.y.min(p.y)), v2(b.x.max(p.x), b.y.max(p.y))),
                )
            };
            let (l, h) = bb(&ring);
            grow(l);
            grow(h);
            let holes = rings[1..]
                .iter()
                .map(|r| bb(&r.iter().map(|p| v2(p.0, p.1)).collect::<Vec<_>>()))
                .collect();
            // a concave outline counts by its box: runs only cross slabs vertically anyway
            let (lo, hi) = (v3(l.x, l.y, top - t), v3(h.x, h.y, top));
            obstacles.push(Obstacle::aabb(lo, hi, Pass::Slab, id));
            slabs.push(SlabInfo {
                id,
                level,
                ring,
                holes,
                z0: top - t,
                z1: top,
            });
        }
        let mut beams = vec![];
        for (kind, id, _, m) in self.member_meshes()? {
            let b = clash::Aabb::of(m.positions.iter().copied());
            if kind == "beam" {
                beams.push((b.min.z, b.max.z));
            }
            obstacles.push(Obstacle::aabb(b.min, b.max, Pass::Block, id));
        }
        let mut levels: Vec<(i64, f64)> =
            self.level_list()?.into_iter().map(|l| (l.0, l.2)).collect();
        levels.sort_by(|a, b| a.1.total_cmp(&b.1));
        let zs: Vec<f64> = levels.iter().map(|l| l.1).collect();
        let names: HashMap<i64, String> =
            self.mep_systems()?.into_iter().map(|s| (s.id, s.name)).collect();
        let (mut others, mut stacks, mut feet, mut risers) = (vec![], vec![], vec![], vec![]);
        for id in self.mep_runs(None)? {
            let s = read_run(&self.db, id)?;
            let r = half(&s.section);
            if let ([a, b], Some(n)) = (s.pts().as_slice(), names.get(&s.system)) {
                risers.extend(foot_of(n, *a, *b, &zs));
            }
            for w in s.pts().windows(2) {
                others.push(routed(&s.section, w[0], w[1]));
                if let Some(st) = names.get(&s.system).and_then(|n| stack_of(n, w[0], w[1], &zs)) {
                    stacks.push(st);
                }
                feet.extend(names.get(&s.system).and_then(|n| foot_of(n, w[0], w[1], &zs)));
            }
        }
        let mut ports = HashMap::new();
        for p in self.component_ports(None)? {
            grow(v2(p.at.0, p.at.1));
            ports.insert((p.comp, p.name.clone()), p);
        }
        let at: Vec<V3> = ports.values().map(|p| pv(p.at)).collect();
        let risers = stand_alone(risers, &at);
        let mut axes = (vec![], vec![]);
        for g in self.grids()? {
            let (a, b) = (g.spec.a, g.spec.b);
            if g.spec.bulge != 0.0 {
                continue;
            }
            if (a.0 - b.0).abs() < 1e-6 {
                axes.0.push(a.0);
            } else if (a.1 - b.1).abs() < 1e-6 {
                axes.1.push(a.1);
            }
        }
        if !lo.x.is_finite() {
            lo = v2(0.0, 0.0);
            hi = v2(0.0, 0.0);
        }
        let level_of = |id: i64| -> Result<i64, Error> {
            Ok(self.db.query_row("SELECT level FROM ceiling WHERE id=?1", [id], |r| r.get(0))?)
        };
        let mut ceilings = vec![];
        for (id, _, z) in crate::shafts::ceilings(&self.db)? {
            if let Some(outer) = self.ceiling_rings(id)?.into_iter().next() {
                ceilings.push((level_of(id)?, outer.iter().map(|p| v2(p.0, p.1)).collect(), z));
            }
        }
        Ok(Site {
            obstacles,
            bodies: self.route_bodies()?,
            walls,
            slabs,
            beams,
            others,
            ceilings,
            stacks,
            feet,
            risers,
            reserved: vec![],
            levels,
            ports,
            axes,
            lo: lo - v2(2.0, 2.0),
            hi: hi + v2(2.0, 2.0),
        })
    }

    /// Plans one network; `VARIANTS` gives the alternatives by `req.variant`.
    pub fn mep_plan_net(&self, req: &NetReq) -> Result<Planned, Error> {
        self.mep_plan_all(std::slice::from_ref(req))
    }

    /// The variants of one network, in order.
    pub fn mep_plan_variants(&self, req: &NetReq) -> Result<Vec<Planned>, Error> {
        let site = self.read_site()?;
        (0..VARIANTS)
            .map(|v| {
                let req = NetReq { variant: v, ..req.clone() };
                self.plan_site(std::slice::from_ref(&req), site.clone())
            })
            .collect()
    }

    /// Several networks planned together: each keeps clear of the ones before it.
    pub fn mep_plan_all(&self, reqs: &[NetReq]) -> Result<Planned, Error> {
        self.plan_site(reqs, self.read_site()?)
    }

    fn plan_site(&self, reqs: &[NetReq], mut site: Site) -> Result<Planned, Error> {
        let mut out = Planned::default();
        self.check_one_side(reqs)?;
        let reqs = &self.by_country(&site, reqs)?;
        self.reserve_risers(&mut site, reqs);
        for req in reqs {
            let known = self.known(&site, req)?;
            let (b, m) = Self::plan_one(&mut site, &known, req)?;
            out.build.append(b);
            out.metrics.add(&m);
            out.metrics.variant = req.variant;
        }
        finish(&site, &mut out);
        Ok(out)
    }

    /// Every riser asked for is known before any system routes: an earlier system's branches must
    /// not take the point a later one rises at.
    fn reserve_risers(&self, site: &mut Site, reqs: &[NetReq]) {
        for req in reqs {
            let RouteFrom::Riser { x, y } = &req.from else { continue };
            let Ok((_, loads)) = self.terminals(site, req) else { continue };
            let total = loads.iter().fold(Load::default(), |a, l| a.plus(*l));
            if let Ok(trunk) = size_for(req, total).and_then(|t| riser_size(req, t)) {
                site.reserved.push((req.name.clone(), req.level, v2(*x, *y), half(&trunk.0)));
            }
        }
    }

    fn known(&self, site: &Site, req: &NetReq) -> Result<Known, Error> {
        let ends = self.terminals(site, req)?;
        let li = site.levels.iter().position(|l| l.0 == req.level);
        let top = match li.filter(|i| i + 1 == site.levels.len()) {
            Some(i) => self.top_storey_height(req, site.levels[i].1, &ends.0)?,
            None => 0.0,
        };
        let run = match &req.from {
            RouteFrom::Run(id) => Some(read_run(&self.db, *id)?),
            _ => None,
        };
        Ok(Known { ends, top, systems: self.mep_systems()?, run })
    }

    /// The requests of a layout planned one after another. Storeys meet in their risers alone:
    /// these are laid first, then every storey is searched by itself, on as many threads as there
    /// are, and one that met an earlier storey after all is searched again with it in the way. So
    /// the result never depends on the number of threads.
    #[allow(clippy::type_complexity)]
    fn plan_storeys(&self, site: &mut Site, reqs: &[NetReq]) -> Result<Vec<Result<(MepBuild, RouteMetrics), Error>>, Error> {
        let stop = || if ddc_geom::cancel::requested() { Err(Error::Cancelled) } else { Ok(()) };
        let known: Vec<Result<Known, Error>> = reqs.iter().map(|r| self.known(site, r)).collect();
        let one = |site: &mut Site, i: usize| match &known[i] {
            Ok(k) => Self::plan_one(site, k, &reqs[i]),
            Err(_) => Err(self.known(site, &reqs[i]).err().unwrap_or_else(|| Error::Invalid("mep.err.no_targets".into()))),
        };
        let apart = reqs.len() > 1
            && known.iter().all(|k| k.is_ok())
            && reqs.iter().enumerate().all(|(i, r)| {
                r.part.is_some() && r.kind != SystemKind::Sanitary && reqs[..i].iter().all(|o| o.level != r.level)
            });
        if !apart {
            let mut out = vec![];
            for i in 0..reqs.len() {
                stop()?;
                out.push(one(site, i));
            }
            return Ok(out);
        }
        let known: Vec<Known> = known.into_iter().flatten().collect();
        let riser = |site: &mut Site, i: usize| {
            let bodies = Self::bodies_of(site, &reqs[i]);
            let from = site.laid();
            // one refused here is refused, with its reason, when its storey is planned
            let _ = Self::plan_clear(site, &known[i], &reqs[i], (&bodies, &bodies), true);
            from
        };
        // each storey sees what stood before and the risers of the storeys before it
        let mut risers = site.clone();
        let mut sites: Vec<(Site, [usize; 3], Site)> = vec![];
        for i in 0..reqs.len() {
            stop()?;
            let before = risers.clone();
            let from = riser(&mut risers, i);
            sites.push((before, from, risers.clone()));
        }
        let planned = each_of(reqs.len(), &|i| {
            let mut s = sites[i].0.clone();
            let done = Self::plan_one(&mut s, &known[i], &reqs[i]);
            (done, s)
        });
        let mut out = vec![];
        for (i, (done, s)) in planned.into_iter().enumerate() {
            stop()?;
            let (_, from, foreseen) = &sites[i];
            let mut real = site.clone();
            let now = riser(&mut real, i);
            let as_foreseen = real.stacks[now[1]..] == foreseen.stacks[from[1]..]
                && real.feet[now[2]..] == foreseen.feet[from[2]..]
                && done.is_ok();
            let own = &foreseen.others[from[0]..];
            let met = RoutedIndex::new(site.others.clone());
            let earlier = RoutedIndex::new(sites[i].0.others.clone());
            let free = |r: &Routed| {
                own.iter().any(|o| (o.a - r.a).len() < 1e-9 && (o.b - r.b).len() < 1e-9)
                    || met.clear(r.a, r.b, r.clearance, None)
                    || !earlier.clear(r.a, r.b, r.clearance, None)
            };
            if as_foreseen && s.others[from[0]..].iter().all(free) {
                site.take_from(&s, *from);
                out.push(done);
            } else {
                out.push(Self::plan_one(site, &known[i], &reqs[i]));
            }
        }
        Ok(out)
    }

    /// Networks of a building-wide layout, in order: each keeps clear of the ones before it, and
    /// one that cannot be planned is left out with its reason instead of ending the rest.
    /// `keep`: risers of other systems still to come (system, level, plan point, half size).
    #[allow(clippy::type_complexity)]
    pub fn mep_plan_layout(
        &self,
        reqs: &[NetReq],
        keep: &[(String, i64, (f64, f64), f64)],
    ) -> Result<(MepBuild, Vec<Result<RouteMetrics, Error>>), Error> {
        let mut site = self.read_site()?;
        let reqs = self.by_country(&site, reqs)?;
        site.reserved.extend(keep.iter().map(|k| (k.0.clone(), k.1, v2(k.2 .0, k.2 .1), k.3)));
        self.reserve_risers(&mut site, &reqs);
        let mut out = Planned::default();
        let mut notes = vec![];
        for done in self.plan_storeys(&mut site, &reqs)? {
            notes.push(match done {
                Ok((b, m)) => {
                    out.build.append(b);
                    Ok(m)
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => Err(e),
            });
        }
        finish(&site, &mut out);
        Ok((out.build, notes))
    }

    /// Absolute z under which each of these rooms (plan outlines) is free: the lowest beam over
    /// it, else the underside of the structure above the level.
    pub fn mep_soffits(&self, level: i64, rooms: &[Vec<(f64, f64)>]) -> Result<Vec<f64>, Error> {
        // a beam over a wall shows this much of itself beside it
        const BESIDE: f64 = 0.15;
        let under = self.mep_underside(level)?;
        let (z, _) = self.storey_band(level)?;
        let rooms: Vec<Vec<V2>> = rooms.iter().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).collect();
        let mut low = vec![under; rooms.len()];
        for (kind, _, _, m) in self.member_meshes()? {
            if kind != "beam" {
                continue;
            }
            let b = clash::Aabb::of(m.positions.iter().copied());
            if b.min.z <= z + 1.8 || b.min.z >= under || b.max.z <= under - 0.5 {
                continue;
            }
            let over = |ring: &[V2]| {
                let deep = |p: V2| {
                    inside(ring, p)
                        && (0..ring.len()).all(|i| {
                            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                            let at = v3(p.x, p.y, 0.0);
                            route3d::seg_seg_dist(at, at, v3(a.x, a.y, 0.0), v3(b.x, b.y, 0.0)) > BESIDE
                        })
                };
                m.triangles.iter().any(|t| {
                    (0..3).any(|k| {
                        let (a, b) = (m.positions[t[k] as usize], m.positions[t[(k + 1) % 3] as usize]);
                        let n = ((b - a).len() / 0.25).ceil().max(1.0) as usize;
                        (0..=n).any(|i| {
                            let p = a + (b - a) * (i as f64 / n as f64);
                            deep(v2(p.x, p.y))
                        })
                    })
                })
            };
            for (l, ring) in low.iter_mut().zip(&rooms) {
                if b.min.z < *l && over(ring) {
                    *l = b.min.z;
                }
            }
        }
        Ok(low)
    }

    /// Plan boxes of the columns that stand on a level or pass it: nothing is placed there.
    #[allow(clippy::type_complexity)]
    pub fn mep_columns_on(&self, level: i64) -> Result<Vec<((f64, f64), (f64, f64))>, Error> {
        const PAD: f64 = 0.05;
        let (z, _) = self.storey_band(level)?;
        let mut out = vec![];
        for (kind, _, _, m) in self.member_meshes()? {
            let b = clash::Aabb::of(m.positions.iter().copied());
            if kind == "column" && b.min.z < z + 1.2 && b.max.z > z + 0.2 {
                out.push(((b.min.x - PAD, b.min.y - PAD), (b.max.x + PAD, b.max.y + PAD)));
            }
        }
        Ok(out)
    }

    /// Plan boxes of the beams that carry a level's floor, and of those over it: no drain goes
    /// down through the first, nothing under the second is reached from straight above.
    #[allow(clippy::type_complexity)]
    pub fn mep_beams_at(&self, level: i64) -> Result<[Vec<((f64, f64), (f64, f64))>; 2], Error> {
        let (z, up) = self.storey_band(level)?;
        let mut out = [vec![], vec![]];
        for (kind, _, _, m) in self.member_meshes()? {
            let b = clash::Aabb::of(m.positions.iter().copied());
            // the box of a beam at an angle says nothing of where it lies
            if kind != "beam" || (b.max.x - b.min.x).min(b.max.y - b.min.y) > 1.0 {
                continue;
            }
            for (list, z) in out.iter_mut().zip([z, up]) {
                if b.max.z > z - 0.8 && b.max.z < z + 0.1 {
                    list.push(((b.min.x, b.min.y), (b.max.x, b.max.y)));
                }
            }
        }
        Ok(out)
    }

    /// Absolute z of the underside of the structure above a level: the lowest slab of the storey
    /// above, else just under the tops of the level's walls.
    pub fn mep_underside(&self, level: i64) -> Result<f64, Error> {
        let (z, up) = self.storey_band(level)?;
        let next = self.level_list()?.into_iter().find(|l| (l.2 - up).abs() < 1e-6).map(|l| l.0);
        if let Some(next) = next {
            let site = self.read_site()?;
            let low = site.slabs.iter().filter(|s| s.level == next && s.z0 > z + 1.8).map(|s| s.z0);
            return Ok(low.reduce(f64::min).unwrap_or(up - 0.25));
        }
        let top: Option<f64> =
            self.db.query_row("SELECT max(height) FROM wall WHERE level=?1", [level], |r| r.get(0))?;
        Ok(z + top.filter(|h| *h > 1.8).unwrap_or(up - z) - 0.25)
    }

    /// Plan points for a bank of risers, one per half size of `half`: side by side along the
    /// edges of the first zone that takes them all, clear of walls, columns, openings, stairs,
    /// equipment and `avoid` (plan boxes) over the heights `z`, and inside a room of each of
    /// `storeys` (room outlines). None: no zone has the room.
    #[allow(clippy::type_complexity)]
    pub fn mep_riser_bank(
        &self,
        half: &[f64],
        z: (f64, f64),
        zones: &[Vec<(f64, f64)>],
        avoid: &[((f64, f64), (f64, f64))],
        storeys: &[Vec<Vec<(f64, f64)>>],
    ) -> Result<Option<(usize, Vec<(f64, f64)>)>, Error> {
        let site = self.read_site()?;
        let storeys: Vec<Vec<Vec<V2>>> = storeys
            .iter()
            .map(|s| s.iter().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).collect())
            .collect();
        let bodies: Vec<&Obstacle> = site.bodies.iter().map(|b| &b.1).chain(&site.obstacles).collect();
        let free = |p: V2, r: f64| {
            let gap = |o: &Obstacle| match o.pass {
                Pass::Wall => Some(r + GAP),
                // a door swings and is passed through: its leaf stays free
                Pass::Block => Some(r + 0.3),
                Pass::Slab => None,
            };
            bodies.iter().filter(|o| z.1 > o.z0 && z.0 < o.z1).all(|o| {
                gap(o).is_none_or(|g| route3d::seg_ring_dist(&o.ring, p, p) >= g && !inside(&o.ring, p))
            }) && avoid.iter().all(|(lo, hi)| {
                p.x + r < lo.0 || p.x - r > hi.0 || p.y + r < lo.1 || p.y - r > hi.1
            }) && storeys.iter().all(|s| s.iter().any(|ring| inside(ring, p)))
        };
        const STEP: f64 = 0.1;
        'zone: for (k, zone) in zones.iter().enumerate() {
            let mut ring: Vec<V2> = zone.iter().map(|p| v2(p.0, p.1)).collect();
            let n = ring.len();
            if n < 3 {
                continue;
            }
            let area: f64 = (0..n).map(|i| ring[i].x * ring[(i + 1) % n].y - ring[(i + 1) % n].x * ring[i].y).sum();
            if area < 0.0 {
                ring.reverse();
            }
            let mut out: Vec<(V2, f64)> = vec![];
            for &r in half {
                let spot = (0..n).find_map(|i| {
                    let (a, b) = (ring[i], ring[(i + 1) % n]);
                    let l = (b - a).len();
                    if l < 2.0 * r + 0.2 {
                        return None;
                    }
                    let u = (b - a) * (1.0 / l);
                    let nrm = v2(-u.y, u.x);
                    let steps = (l / STEP) as usize;
                    (1..steps).map(|s| a + u * (s as f64 * STEP) + nrm * (r + 0.08)).find(|p| {
                        inside(&ring, *p)
                            && free(*p, r)
                            && out.iter().all(|(q, o)| (*q - *p).len() >= r + o + 2.0 * GAP + 0.05)
                    })
                });
                match spot {
                    Some(p) => out.push((p, r)),
                    None => continue 'zone,
                }
            }
            return Ok(Some((k, out.into_iter().map(|p| (p.0.x, p.0.y)).collect())));
        }
        Ok(None)
    }

    /// The requests with the numbers of the project country: pipe insulation, and a fall not
    /// under the verified least one of any size in the network.
    fn by_country(&self, site: &Site, reqs: &[NetReq]) -> Result<Vec<NetReq>, Error> {
        let p = self.mep_profile()?;
        reqs.iter()
            .map(|r| {
                let mut q = r.clone();
                q.pipe_ins = p.insulation(q.kind);
                if q.kind != SystemKind::Sanitary {
                    return Ok(q);
                }
                // without the number the gentler turns are planned
                let sharp = |r: &StdRule| r.at(100.0).is_some_and(|deg| deg >= 90.0);
                q.easy_turns = p.national && p.rule(DRAIN_TURN).is_some_and(|r| !sharp(r));
                let Some(rule) = p.claim(DRAIN_SLOPE) else { return Ok(q) };
                let Ok((_, loads)) = self.terminals(site, r) else { return Ok(q) };
                let total = loads.iter().fold(Load::default(), |a, l| a.plus(*l));
                for l in loads.iter().chain([&total]) {
                    let s = spec_of(r.level, size_for(r, *l)?, &[]);
                    if let Some(min) = rule.of_run(&s) {
                        if q.slope.is_finite() && q.slope >= 0.0 {
                            q.slope = q.slope.max(min);
                        }
                    }
                }
                Ok(q)
            })
            .collect()
    }

    /// Height of the top storey to plan under: its lowest wall top where that is higher than a
    /// common storey (a hall, a storey of 3.6 m) and ducts or high targets need it, m.
    fn top_storey_height(&self, req: &NetReq, zl: f64, targets: &[Terminal]) -> Result<f64, Error> {
        const COMMON: f64 = 3.0;
        let high = targets.iter().any(|t| t.at.z > zl + COMMON);
        if domain_of(req.kind) != Domain::Duct && !high {
            return Ok(COMMON);
        }
        let q = "SELECT min(base_offset + height) FROM wall WHERE level=?1 AND base_offset + height > ?2";
        let h: Option<f64> = self.db.query_row(q, rusqlite::params![req.level, COMMON - 0.5], |r| r.get(0))?;
        Ok(h.unwrap_or(COMMON).max(COMMON))
    }

    /// The request's terminals (port point and direction) and what each carries.
    fn terminals(&self, site: &Site, req: &NetReq) -> Result<(Vec<Terminal>, Vec<Load>), Error> {
        let (mut targets, mut loads) = (vec![], vec![]);
        for (comp, conn) in &req.to {
            let p = site
                .ports
                .get(&(*comp, conn.clone()))
                .ok_or_else(|| {
                    Error::Invalid(format!("component {comp} has no connector {conn}"))
                })?;
            if !req.kind.domains().contains(&p.domain) && !(super::manual::same_net(
                p.domain,
                domain_of(req.kind),
            )) {
                return invalid(format!("mep.err.wrong_system {comp} {conn}"));
            }
            let d = pv(p.dir);
            targets.push(Terminal {
                at: pv(p.at),
                dir: (d.len() > 1e-9).then(|| d.normalized()),
            });
            let flow = self.mep_port_flow(*comp, conn)?;
            loads.push(Load {
                flow,
                peak: flow,
                port: p.size,
                count: 1,
                cables: req.cabling.as_ref().map_or(0.0, |c| c.carried(&[loads.len()])),
            });
        }
        Ok((targets, loads))
    }

    /// `avoid` blocks the way, `seen` is counted when hit. `riser_only`: lays the riser of a layout
    /// in `site` and stops there.
    fn plan_clear(
        site: &mut Site,
        known: &Known,
        req: &NetReq,
        (avoid, seen): (&[Obstacle], &[Obstacle]),
        riser_only: bool,
    ) -> Result<(MepBuild, RouteMetrics), Error> {
        if req.to.is_empty() {
            return invalid("mep.err.no_targets");
        }
        let _s = crate::perf::span("mep.plan_clear");
        if !(req.slope.is_finite() && (0.0..=10.0).contains(&req.slope)) {
            return invalid("mep.err.bad_route");
        }
        let li = site
            .levels
            .iter()
            .position(|l| l.0 == req.level)
            .ok_or_else(|| Error::Invalid(format!("no level {}", req.level)))?;
        let zl = site.levels[li].1;
        let zn = site.levels.get(li + 1).map(|l| l.1);
        let below = |level: i64, dflt: f64| {
            site.slabs
                .iter()
                .filter(|s| s.level == level)
                .map(|s| s.z0)
                .fold(None, |a: Option<f64>, z| Some(a.map_or(z, |a| a.min(z))))
                .unwrap_or(dflt)
        };
        let part = req.part.as_ref();
        // targets and what each carries
        let (targets, mut loads) = known.ends.clone();
        let ports: Vec<f64> = loads.iter().map(|l| l.port).collect();
        if let Some(p) = part.filter(|p| p.riser.2 > 1 && req.kind != SystemKind::Sanitary && req.kind != SystemKind::Power) {
            // the wide connector of a plant gets a reducer; it does not widen the main of its storey
            for l in loads.iter_mut().filter(|l| l.flow >= 0.5 * p.riser.0) {
                l.port = 0.0;
            }
        }
        let ceiling = match site.levels.get(li + 1) {
            _ if part.is_some_and(|p| p.ceiling > zl) => part.map_or(zl, |p| p.ceiling),
            Some(n) => below(n.0, n.1 - 0.25),
            None => zl + known.top,
        };
        // pieces that look up from under the beams are served under them: the bays between
        // beams are closed to each other
        let under_beams = site
            .beams
            .iter()
            .filter(|b| b.0 > zl + 2.0 && b.0 < ceiling)
            .map(|b| b.0)
            .fold(f64::INFINITY, f64::min);
        let up = |t: &Terminal| t.dir.is_some_and(|d| d.z > 0.999);
        // a layout brings its own heights and ways to cross beams
        let hung = part.is_none() && targets.iter().any(up) && targets.iter().filter(|t| up(t)).all(|t| t.at.z < under_beams - 0.1);
        let ceiling = if hung { ceiling.min(under_beams) } else { ceiling };
        let floor_under = below(req.level, zl - 0.25);
        let mut total = loads.iter().fold(Load::default(), |a, l| a.plus(*l));
        if let Some(c) = &req.cabling {
            total.cables = c.all();
        }
        let trunk = size_for(req, total)?;
        // the branches of a layout are as wide as what they carry
        let sized = part.is_some() && req.kind != SystemKind::Sanitary;
        // flat ducts are searched at the size of a common branch: only the few metres at the
        // source carry everything
        let lane = match req.flat && !sized {
            true => size_for(req, Load { flow: total.flow / (targets.len() as f64).sqrt(), ..total })?,
            false => trunk,
        };
        let r_max = half(&lane.0);
        // conduits leave a tray and turn wider than it does
        let bend = if trunk.0.domain == Domain::CableTray {
            ddc_geom::mep::default_bend_radius(
                &Section::new(Domain::Conduit, Shape::Round { d: carrier::largest_conduit() }),
                false,
            )
        } else {
            0.0
        };
        let tee = tee_leg(req.level, lane).max(ddc_geom::mep::junction_leg(&trunk.0) + bend);
        // a rectangular section bends with the larger radius about one of its axes
        let ts = spec_of(req.level, lane, &[]);
        let flat_bend = |s: &Section| s.envelope().wh().0 / 2.0 + 0.05;
        let turn = |s: &RunSpec| {
            let r = s.radius(false).max(s.radius(true));
            if req.flat && sized { r.min(flat_bend(&s.section)) } else { r }
        };
        let r_trunk = turn(&ts).max(bend);
        let wide = if req.flat { 2.0 * flat_bend(&trunk.0) } else { 0.0 };
        let min_leg = ts.min_leg().max(0.2).max(2.0 * r_trunk).max(tee).max(wide);
        let clearance = r_max + GAP;
        let rise = riser_size(req, trunk)?;
        // the riser may carry other storeys too: its own clearance
        let r_clear = if sized { half(&rise.0) } else { half(&rise.0).max(r_max) } + GAP;
        let lane_of = |of: &[usize]| {
            let mut l = of.iter().fold(Load::default(), |a, &i| a.plus(loads[i]));
            if let Some(c) = &req.cabling {
                // towards the board the circuits of everything else pass too
                let board = of.iter().any(|t| c.of[*t].is_none());
                l.cables = if board { c.all() } else { c.carried(of) };
            }
            let sec = size_for(req, l).unwrap_or(trunk);
            let s = spec_of(req.level, sec, &[]);
            let r = turn(&s).max(if sec.0.domain == Domain::CableTray { bend } else { 0.0 });
            let main = ddc_geom::mep::junction_leg(&sec.0);
            route3d::Lane {
                clearance: half(&sec.0) + GAP,
                lift: duct_half(&sec.0) + GAP,
                min_leg: s.min_leg().max(0.2).max(2.0 * r),
                tangent: r,
                tee_leg: main + r,
                main,
            }
        };
        let sizing = route3d::Sizing {
            lane: &lane_of,
            source: ddc_geom::mep::junction_leg(&rise.0).max(ddc_geom::mep::junction_leg(&trunk.0)),
            riser: if matches!(req.from, RouteFrom::Riser { .. }) { half(&rise.0) } else { 0.0 },
        };
        let sizing = sized.then_some(&sizing);
        // the straight from each target's port is its own run (sized by its own load, at least
        // its connector), so it is searched at that size; the trunk's size never reaches the port
        let end_runs = loads
            .iter()
            .map(|l| {
                let own = size_for(req, *l)?;
                let os = spec_of(req.level, own, &[]);
                let bend = turn(&os);
                Ok(Some(EndRun {
                    clearance: (half(&own.0) + GAP).min(clearance),
                    // the elbow off the port only needs its own tangent, but all of it
                    tangent: bend,
                }))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let gravity = req.kind == SystemKind::Sanitary;
        let top = if gravity {
            floor_under - clearance
        } else if let Some((lo, hi)) = req.plenum {
            // the trunk with its insulation and hanger gap must fit the plenum height
            let v = match trunk.0.envelope() {
                Shape::Round { d } => d / 2.0,
                Shape::Rect { h, .. } | Shape::Oval { h, .. } => h / 2.0,
            } + GAP;
            if hi.min(ceiling) - v < lo + v - 1e-9 {
                return invalid("mep.err.plenum_low");
            }
            hi.min(ceiling) - v
        } else if let Some(p) = part {
            // the router keeps its gap to the slab over the main as well
            p.layer.min(p.soffit.min(ceiling) - duct_half(&trunk.0) - GAP - 0.005)
        } else if req.flat {
            ceiling - clearance.max(duct_half(&trunk.0) + GAP)
        } else {
            ceiling - clearance - layer_drop(req.kind)
        };
        let mut build = MepBuild::default();
        let systems = known.systems.clone();
        if let (RouteFrom::Run(id), Some(run)) = (&req.from, &known.run) {
            let start = run.system;
            if let Some(s) = systems.iter().find(|s| s.id == start && s.name != req.name) {
                return invalid(format!(
                    "the route starts at run {id} of system \"{}\" and would be saved in system \"{}\": name \"{}\", or start at a connector or riser",
                    s.name, req.name, s.name
                ));
            }
        }
        let sys = match systems.into_iter().find(|s| s.name == req.name) {
            Some(s) if s.kind != req.kind => return invalid("mep.err.system_kind"),
            Some(s) => SysRef::Id(s.id),
            None => {
                build.systems.push((req.name.clone(), req.kind));
                SysRef::New(0)
            }
        };
        let mut extra_runs: Vec<RunSpec> = vec![];
        let src = match &req.from {
            RouteFrom::Port { comp, connector } => site
                .ports
                .get(&(*comp, connector.clone()))
                .map_or(v2(0.0, 0.0), |p| v2(p.at.0, p.at.1)),
            RouteFrom::Riser { x, y } => v2(*x, *y),
            RouteFrom::Run(_) => known.run.as_ref().map_or(v2(0.0, 0.0), |r| {
                let p = r.pts()[0];
                v2(p.x, p.y)
            }),
        };
        // the farthest target along the axes: what the fall has to climb at most
        let reach = targets
            .iter()
            .map(|t| t.at)
            .fold(0.0f64, |a, p| a.max((p.x - src.x).abs() + (p.y - src.y).abs()));
        let mut layer = if gravity {
            top - req.slope / 100.0 * reach.min(40.0) * 1.1
        } else {
            top
        };
        let mut tree = Tree::default();
        let mut house = Rules::new(clearance, min_leg, vec![], (site.lo, site.hi));
        let mut riser: Option<(V3, V3)> = None;
        let mut joints: (Option<V3>, Option<V3>) = (None, None);
        let mut shifted: Option<(f64, f64)> = None;
        let table = route_table();
        let around = crate::perf::span("mep.obstacles");
        let ix = Index::new(site.obstacles.iter().chain(avoid).cloned().collect());
        let mut base_others = RoutedIndex::new(site.others.clone());
        for (name, level, at, r) in &site.reserved {
            if *level == req.level && *name != req.name {
                base_others.push(Routed {
                    a: v3(at.x, at.y, floor_under - 0.5),
                    b: v3(at.x, at.y, ceiling + 0.5),
                    clearance: *r,
                    lift: *r,
                });
            }
        }
        if part.is_some() {
            for w in kept_ways(site, req) {
                base_others.push(w);
            }
        }
        // the riser of the next storey stands on this one: no branch of its own system crosses
        // the axis over the main
        if let (Some(_), RouteFrom::Riser { x, y }) = (part.filter(|_| !gravity), &req.from) {
            let r = half(&rise.0);
            // the riser itself ends under it: it is often wider than the main of its storey
            let from = top + clearance.max(r_clear) + r + 0.01;
            if from < ceiling {
                base_others.push(Routed {
                    a: v3(*x, *y, from),
                    b: v3(*x, *y, ceiling + 0.5),
                    clearance: r,
                    lift: r,
                });
            }
        }
        drop(around);
        // under a port that looks down the main needs the port's straight and a tee's leg
        let under_ports = targets
            .iter()
            .zip(&end_runs)
            .filter(|(t, _)| t.dir.is_some_and(|d| d.z < -0.999))
            .map(|(t, e)| t.at.z - e.map_or(r_trunk, |e| e.tangent) * 1.05 - min_leg - 0.01)
            .fold(f64::INFINITY, f64::min);
        let mut deepened = false;
        let mut attempts = 0..4;
        let mut tried = (0, 0);
        while attempts.next().is_some() {
            let (source, ris, ends) = match &req.from {
                RouteFrom::Port { comp, connector } => {
                    let p = site.ports.get(&(*comp, connector.clone())).ok_or_else(|| {
                        Error::Invalid(format!("component {comp} has no connector {connector}"))
                    })?;
                    let d = pv(p.dir);
                    let t = Terminal {
                        at: pv(p.at),
                        dir: (d.len() > 1e-9).then(|| d.normalized()),
                    };
                    (Source::Terminal(t), None, (None, None))
                }
                RouteFrom::Riser { x, y } => {
                    let (z0, z1) = if gravity {
                        (layer - 0.6, zl + 0.3)
                    } else {
                        let lowest = site
                            .slabs
                            .iter()
                            .filter(|s| s.level == req.level)
                            .map(|s| s.z0)
                            .fold(zl, f64::min);
                        // deep enough to meet the riser that ends in this layer a storey below
                        let dip = (layer_drop(req.kind) + clearance + 0.1).max(0.4);
                        match part {
                            Some(p) if p.lowest => {
                                // an elbow at either end: the main leaves above, plant comes in below
                                let legs = spec_of(req.level, rise, &[]).min_leg();
                                ((top - (3.0 * r_max).max(0.6).max(legs)).max(zl + 0.1), top)
                            }
                            _ => (lowest - dip, top),
                        }
                    };
                    let near = table.riser_join_m;
                    let storey = if part.is_some() {
                        // storeys without the system lie between: the stack passes them
                        (Some(f64::NEG_INFINITY), Some(f64::INFINITY))
                    } else if gravity {
                        (None, None)
                    } else {
                        (li.checked_sub(1).map(|i| site.levels[i].1), zn)
                    };
                    // a part that does not hang its board branches off the riser the board is on
                    let later = part.is_some_and(|p| p.lowest)
                        && !gravity
                        && req.cabling.as_ref().is_some_and(|c| c.of.iter().all(Option::is_some));
                    let standing = later.then(|| standing_riser(&site.risers, &req.name, v2(*x, *y), layer)).flatten();
                    let asked = standing.as_ref().map_or(v2(*x, *y), |s| s.at);
                    let known = match part {
                        Some(p) if !p.lowest && !gravity => {
                            with_foot(&site.stacks, &site.feet, &req.name, asked, near, layer)
                        }
                        _ => site.stacks.iter().cloned().chain(standing).collect(),
                    };
                    let span = |p: V2| reach_span(&known, &req.name, p, near, (z0, z1), storey);
                    let (at, moved) = free_riser_spot(
                        asked,
                        &|p| {
                            let j = join_riser(&known, &req.name, p, near, span(p), layer);
                            let Join::New { a, b, below, above } = j else { return true };
                            let free = match (below, above) {
                                (Some(j0), Some(j1)) => {
                                    let m = v3(a.x, a.y, (a.z + b.z) / 2.0);
                                    base_others.clear(a, m, r_clear, Some(j0))
                                        && base_others.clear(m, b, r_clear, Some(j1))
                                }
                                (j0, j1) => base_others.clear(a, b, r_clear, j0.or(j1)),
                            };
                            free && !ix.obstacles.iter().any(|o| {
                                o.pass == Pass::Block
                                    && b.z > o.z0 - r_clear
                                    && a.z < o.z1 + r_clear
                                    && route3d::seg_ring_dist(&o.ring, v2(a.x, a.y), v2(a.x, a.y)) < r_clear - 1e-6
                            })
                        },
                    );
                    shifted = moved;
                    match join_riser(&known, &req.name, at, near, span(at), layer) {
                        Join::Through(a, b) => (Source::Lines(vec![(a, b)]), None, (None, None)),
                        Join::New { a, b, below, above } => {
                            (Source::Lines(vec![(a, b)]), Some((a, b)), (below, above))
                        }
                    }
                }
                RouteFrom::Run(_) => {
                    let p = known.run.as_ref().map(RunSpec::pts).unwrap_or_default();
                    let lines = p.windows(2).map(|w| (w[0], w[1])).collect();
                    (Source::Lines(lines), None, (None, None))
                }
            };
            let mut rules = Rules::new(clearance, min_leg, vec![layer], (site.lo, site.hi));
            if let Some(p) = part.filter(|_| !gravity) {
                let fits = |z: &f64| *z + duct_half(&trunk.0) < ceiling && *z > zl + 2.0;
                rules.layers.extend(p.hops.iter().copied().filter(fits));
                rules.prefer = p.corridors.iter().map(|r| r.iter().map(|q| v2(q.0, q.1)).collect()).collect();
                rules.stray = table.stray;
            }
            // the riser of this storey ends at the main's height: the main leaves there
            rules.open_end = ris.filter(|_| !gravity && ends.1.is_none()).map(|r| r.1);
            // plant joins the riser at its foot
            let base = part.is_some_and(|p| p.lowest) && !gravity && ends.0.is_none();
            rules.foot = ris.filter(|_| base).map(|r| r.0);
            rules.free_tees = branches_anywhere(req.kind);
            let (w, h) = trunk.0.envelope().wh();
            rules.lie_flat = w > h + 1e-6;
            rules.tee_leg = rules.tee_leg.max(tee);
            rules.tangent = rules.tangent.max(r_trunk);
            if sized {
                // the wide trunk must not thin out the lines its branches go along
                rules.step = rules.step.min(0.5);
            }
            rules.zone = (layer - 0.01, layer + 0.01);
            rules.ends = end_runs.clone();
            rules.axes = site.axes.clone();
            rules.max_states = table.max_states;
            rules.stoppable = true;
            let v = table.variants.get(req.variant).unwrap_or(&table.variants[0]);
            rules.bend_cost = v.bend_cost;
            rules.axis_gain = v.axis_gain.unwrap_or(rules.axis_gain);
            rules.wall_cost = v.wall_cost.unwrap_or(rules.wall_cost);
            if req.kind == SystemKind::Power {
                // conduits are chased in walls
                rules.in_wall = table.power.in_wall;
                rules.wall_cost = table.power.wall_cost;
            }
            rules.house = house_of(&site.obstacles, zl, &targets);
            if domain_of(req.kind) == Domain::Duct {
                let up = duct_half(&trunk.0);
                rules.head = zl + HEAD + up;
                let own = site.ceilings.iter().filter(|c| c.0 == req.level);
                rules.heads = own.map(|c| (c.1.clone(), c.2 + up)).collect();
            }
            let mut others = base_others.clone();
            if let Some((a, b)) = ris {
                // a riser of this system: other systems' risers keep clear of it; the stack it
                // continues meets it at the joints
                let clear = match ends {
                    (Some(j0), Some(j1)) => {
                        let m = v3(a.x, a.y, (a.z + b.z) / 2.0);
                        others.clear(a, m, r_clear, Some(j0))
                            && others.clear(m, b, r_clear, Some(j1))
                    }
                    (j0, j1) => others.clear(a, b, r_clear, j0.or(j1)),
                };
                if !clear {
                    return invalid("mep.err.riser_blocked");
                }
            }
            if riser_only {
                if let Some((a, b)) = ris {
                    site.lay_riser(&req.name, a, b);
                    site.others.push(routed(&rise.0, a, b));
                }
                return Ok((MepBuild::default(), RouteMetrics::default()));
            }
            let search = crate::perf::span("mep.tree");
            tree = route3d::route_tree_sized(&ix, &rules, &source, &targets, &mut others.clone(), sizing);
            drop(search);
            if domain_of(req.kind) == Domain::Duct && std::env::var_os("DDC_LAYOUT_TRACE").is_some() {
                let mut level_z: Vec<i64> = tree.branches.iter().flat_map(|b| b.points.windows(2))
                    .filter(|w| (w[0].z - w[1].z).abs() < 1e-6).map(|w| (w[0].z * 100.0).round() as i64).collect();
                level_z.sort_unstable();
                level_z.dedup();
                let ends: Vec<(f64, Option<V3>)> = targets.iter().map(|t| (t.at.z, t.dir)).collect();
                eprintln!(
                    "MEP-LAYERS {} level {} layers {:.2?} zone {:.2?} head {:.2} heads {:.2?} level runs at {level_z:?} cm, ends {ends:.2?}",
                    req.name, req.level, rules.layers, rules.zone, rules.head, rules.heads.iter().map(|h| h.1).collect::<Vec<_>>()
                );
            }
            tried = (tried.0 + tree.tried.0, tried.1 + tree.tried.1);
            let stop = || if ddc_geom::cancel::requested() { Err(Error::Cancelled) } else { Ok(()) };
            stop()?;
            if gravity && !tree.failed.is_empty() && !deepened && under_ports < layer - 1e-6 {
                deepened = true;
                layer = under_ports;
                attempts = 0..4;
                continue;
            }
            if !tree.failed.is_empty() && targets.len() > 1 && !sized {
                // a short first branch leaves no straight to tee into: the farthest target first
                let far = Rules { far_first: true, ..rules.clone() };
                let _s = crate::perf::span("mep.tree_again");
                let t = route3d::route_tree(&ix, &far, &source, &targets, &mut others.clone());
                if serves_more(req, &t, &tree) {
                    tree = t;
                }
            }
            // a storey whose board hangs on nothing is dark: the board goes before the main then
            let board = |t: &Tree| req.cabling.as_ref().is_some_and(|c| board_lost(&t.failed, &c.of));
            if sized && board(&tree) {
                for bend_cost in [rules.bend_cost, table.variants[1].bend_cost] {
                    stop()?;
                    let first = Rules { far_first: true, bend_cost, ..rules.clone() };
                    let _s = crate::perf::span("mep.tree_again");
                    let t = route3d::route_tree_sized(&ix, &first, &source, &targets, &mut others.clone(), sizing);
                    if serves_more(req, &t, &tree) {
                        tree = t;
                    }
                    if !board(&tree) {
                        break;
                    }
                }
            }
            stop()?;
            if !tree.failed.is_empty() && part.is_none() {
                // the rules of house and head height must not cost a target its route
                let free = Rules { shun: 1.0, ..rules.clone() };
                let _s = crate::perf::span("mep.tree_again");
                let t = route3d::route_tree(&ix, &free, &source, &targets, &mut others);
                if serves_more(req, &t, &tree) {
                    tree = t;
                }
            }
            house = rules;
            riser = ris;
            joints = ends;
            if !gravity {
                break;
            }
            let mut t = tree.clone();
            route3d::apply_fall(&mut t, &[layer], req.slope);
            let zmax = t
                .branches
                .iter()
                .flat_map(|b| b.points.iter())
                .filter(|p| p.z < floor_under)
                .map(|p| p.z)
                .fold(f64::NEG_INFINITY, f64::max);
            // the fall lifts the far end: into a beam the search passed under, at its first height
            let into = t
                .branches
                .iter()
                .flat_map(|b| b.points.windows(2))
                .filter(|w| v2(w[1].x - w[0].x, w[1].y - w[0].y).len() > 0.05)
                .map(|w| {
                    let (a, b) = (v2(w[0].x, w[0].y), v2(w[1].x, w[1].y));
                    let (lo, hi) = (w[0].z.min(w[1].z) - r_max, w[0].z.max(w[1].z) + r_max);
                    let hit = |o: &&Obstacle| {
                        o.pass == Pass::Block && lo < o.z1 && hi > o.z0 && route3d::seg_ring_dist(&o.ring, a, b) < r_max
                    };
                    site.obstacles.iter().filter(hit).map(|o| hi - o.z0).fold(0.0, f64::max)
                })
                .fold(0.0, f64::max);
            tree = t;
            let over = (zmax - top).max(into);
            if over <= 1e-6 {
                break;
            }
            layer -= over + 0.02;
        }
        if let (RouteFrom::Run(id), Some(run), true) = (&req.from, &known.run, tree.branches.is_empty()) {
            let pts = run.pts();
            let longest = pts.windows(2).map(|w| (w[1] - w[0]).len()).fold(0.0, f64::max);
            if longest < 2.0 * min_leg {
                return invalid(format!(
                    "run {id} is too short for a branch: its longest straight is {longest:.2} m, a                      branch here needs {:.2} m; start from another run of the system, from a unit                      or from a riser",
                    2.0 * min_leg
                ));
            }
        }
        if req.easy_turns {
            let c = (0.6 * r_trunk).max(0.06);
            let joins: Vec<V3> = tree.branches.iter().map(|b| b.join).collect();
            for b in &mut tree.branches {
                ease_turns(&mut b.points, c, tee.max(r_trunk), &joins, &|p, q| {
                    base_others.clear(p, q, clearance, None)
                        && !ix.obstacles.iter().any(|o| {
                            o.pass != Pass::Slab
                                && p.z.max(q.z) > o.z0 - clearance
                                && p.z.min(q.z) < o.z1 + clearance
                                && route3d::seg_ring_dist(&o.ring, v2(p.x, p.y), v2(q.x, q.y))
                                    < clearance
                        })
                });
            }
        }
        let _sizes = crate::perf::span("mep.pieces");
        // pieces: each branch split where others join it, sized by what flows downstream
        let n = tree.branches.len();
        let mut kids: Vec<Vec<(f64, usize)>> = vec![vec![]; n];
        for (i, b) in tree.branches.iter().enumerate() {
            if let Some(p) = b.parent {
                kids[p].push((param_on(&tree.branches[p].points, b.join), i));
            }
        }
        for k in &mut kids {
            k.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        let mut sub = vec![Load::default(); n];
        // the targets each branch leads to, itself included: they tell which cables pass
        let mut downs: Vec<Vec<usize>> = tree.branches.iter().map(|b| vec![b.target]).collect();
        if req.cabling.is_some() {
            // a branch joins one laid before it
            for i in (0..n).rev() {
                if let Some(p) = tree.branches[i].parent {
                    let own = downs[i].clone();
                    downs[p].extend(own);
                }
            }
        }
        fn subtree(i: usize, t: &Tree, kids: &[Vec<(f64, usize)>], l: &[Load], s: &mut [Load]) {
            let mut acc = l[t.branches[i].target];
            for &(_, k) in &kids[i] {
                subtree(k, t, kids, l, s);
                acc = acc.plus(s[k]);
            }
            s[i] = acc;
        }
        for i in 0..n {
            if tree.branches[i].parent.is_none() {
                subtree(i, &tree, &kids, &loads, &mut sub);
            }
        }
        let mut runs: Vec<RunSpec> = vec![];
        let mut pieces: Vec<(Vec<f64>, Vec<Load>)> = vec![];
        for (i, b) in tree.branches.iter().enumerate() {
            let total_len = route3d::poly_len(&b.points);
            let mut cuts = vec![0.0];
            let mut load = loads[b.target];
            let mut piece_loads = vec![];
            let mut down = vec![b.target];
            for &(at, k) in &kids[i] {
                piece_loads.push(load);
                cuts.push(at);
                load = load.plus(sub[k]);
                if let Some(c) = &req.cabling {
                    down.extend(&downs[k]);
                    load.cables = c.carried(&down);
                }
            }
            piece_loads.push(load);
            cuts.push(total_len);
            pieces.push((cuts.clone(), piece_loads.clone()));
            let first = runs.len();
            // equal sizes stay one run: the joins become tees on it
            let mut start = 0;
            let mut cur = size_for(req, piece_loads[0])?;
            for j in 1..=piece_loads.len() {
                let next = if j < piece_loads.len() {
                    Some(size_for(req, piece_loads[j])?)
                } else {
                    None
                };
                if next.as_ref().is_some_and(|s| s.0 == cur.0) {
                    continue;
                }
                let pts = slice(&b.points, cuts[start], cuts[j]);
                if pts.len() >= 2 {
                    runs.push(spec_of(req.level, cur, &pts));
                }
                if let Some(s) = next {
                    cur = s;
                    start = j;
                }
            }
            // a run meets a target connector at the connector's own size: a reducer next to it;
            // a size the person fixed runs up to the connectors
            let at_port = runs.get(first).is_some_and(|r| (r.pts()[0] - targets[b.target].at).len() < 0.01);
            if at_port && req.size.is_none() {
                // cables of a tray or a wide conduit do not fit a narrower piece at the connector
                let narrow = req.cabling.is_some()
                    && (runs[first].section.domain == Domain::CableTray
                        || ports[b.target] < runs[first].section.shape.wh().0 - 5e-4);
                let at_size = if narrow { None } else { port_section(req, ports[b.target], &runs[first])? };
                if let Some(s) = at_size {
                    let split = port_piece(&runs[first], s);
                    runs.splice(first..=first, split);
                }
            }
        }
        if let Some((a, b)) = riser {
            let mut r = spec_of(req.level, rise, &[a, b]);
            let left = |p: V3| tree.branches.iter().any(|t| t.parent.is_none() && (t.join - p).len() < 1e-6);
            r.caps = (joints.0.is_none() && !left(a), joints.1.is_none() && !left(b));
            extra_runs.push(r);
            site.lay_riser(&req.name, a, b);
        }
        runs.extend(extra_runs);
        if req.flat {
            for r in &mut runs {
                let tight = flat_bend(&r.section);
                if r.radius(false).max(r.radius(true)) > tight {
                    r.bend = Some(tight);
                }
            }
        }
        // an elbow of a duct cuts its corner: where that meets something it turns as tight as it can
        let mut chords = vec![];
        for r in runs.iter_mut().filter(|r| r.section.domain == Domain::Duct) {
            let c = half(&r.section);
            let met = |q: &(V3, V3)| {
                !base_others.clear(q.0, q.1, c, None) || ix.obstacles.iter().any(|o| o.pass == Pass::Block && o.hit(q.0, q.1, c))
            };
            let mut own = elbow_chords(r);
            if own.iter().any(met) {
                r.bend = Some(flat_bend(&r.section).min(r.radius(false).min(r.radius(true))));
                own = elbow_chords(r);
            }
            chords.extend(own.into_iter().map(|(a, b)| Routed { a, b, clearance: c, lift: c }));
        }
        // metrics and the next request's clearances
        let mut m = RouteMetrics {
            variant: req.variant,
            runs: runs.len(),
            riser_shift: shifted,
            tried,
            ..RouteMetrics::default()
        };
        let (bends, tees) = tree.fittings();
        m.elbows = bends;
        m.tees = tees;
        m.failed = tree.failed.iter().map(|&i| req.to[i].clone()).collect();
        m.why = tree.why.clone();
        m.shut = tree.shut.clone();
        if domain_of(req.kind) == Domain::Duct {
            if let Some((pa, b)) = critical(req, &tree, &kids, &pieces)? {
                m.critical_pa = Some(pa);
                m.critical_to = Some(req.to[tree.branches[b].target].clone());
            }
        }
        let (mut zmin, mut zmax) = (f64::INFINITY, f64::NEG_INFINITY);
        let ix = Index::new(
            site.obstacles
                .iter()
                .chain(seen)
                .filter(|o| o.pass == Pass::Block)
                .cloned()
                .collect(),
        );
        for r in &runs {
            let p = r.pts();
            let rad = half(&r.section);
            m.length += route3d::poly_len(&p);
            for w in p.windows(2) {
                let (c, l) = ((w[0] + w[1]) * 0.5, (w[1] - w[0]).len());
                let at = v2(c.x, c.y);
                if house.outdoors(at) {
                    m.outdoors += l;
                }
                let bottom = c.z - duct_half(&r.section);
                let least = house.head_at(at) - duct_half(&trunk.0);
                if (w[1].z - w[0].z).abs() < 1e-6 && bottom < least - 1e-3 {
                    m.low += l;
                }
            }
            for w in p.windows(2) {
                zmin = zmin.min(w[0].z.min(w[1].z));
                zmax = zmax.max(w[0].z.max(w[1].z));
                site.others.push(routed(&r.section, w[0], w[1]));
                let hit = ix.obstacles.iter().any(|o| {
                    w[0].z.max(w[1].z) > o.z0 - rad
                        && w[0].z.min(w[1].z) < o.z1 + rad
                        && route3d::seg_ring_dist(&o.ring, v2(w[0].x, w[0].y), v2(w[1].x, w[1].y))
                            < rad - 1e-6
                });
                m.clashes += hit as usize;
                let run = v2(w[1].x - w[0].x, w[1].y - w[0].y).len();
                let dz = (w[1].z - w[0].z).abs();
                if gravity && run >= 0.3 && dz < run {
                    let pct = dz / run * 100.0;
                    m.min_slope = Some(m.min_slope.map_or(pct, |s: f64| s.min(pct)));
                }
            }
        }
        site.others.extend(chords);
        m.z_min = if zmin.is_finite() { zmin } else { 0.0 };
        m.z_max = if zmax.is_finite() { zmax } else { 0.0 };
        build.runs = runs.into_iter().map(|r| (sys, r)).collect();
        for (i, (comp, conn)) in req.to.iter().enumerate() {
            if !tree.failed.contains(&i) {
                build.links.push((*comp, conn.clone(), sys));
            }
        }
        if let RouteFrom::Port { comp, connector } = &req.from {
            build.links.push((*comp, connector.clone(), sys));
        }
        Ok((build, m))
    }

    /// Power for devices from a panel: one conduit network routed from the panel's connector,
    /// the devices grouped into circuits (lighting and power apart, at most `PER_CIRCUIT` each,
    /// within 80 % of the breaker), numbered after the panel's circuits.
    pub fn mep_plan_power(
        &self,
        panel: i64,
        devices: &[(i64, String)],
        level: i64,
        variant: usize,
    ) -> Result<Planned, Error> {
        self.mep_plan_power_in(panel, devices, level, variant, None, None)
    }

    /// `mep_plan_power` as a part of a building-wide layout. `feeder`: the system and the plan
    /// point of the riser that feeds the panels of all storeys, and whether the panel is still to be
    /// hung on it.
    #[allow(clippy::too_many_arguments)]
    pub fn mep_plan_power_in(
        &self,
        panel: i64,
        devices: &[(i64, String)],
        level: i64,
        variant: usize,
        part: Option<LayoutPart>,
        feeder: Option<(&str, (f64, f64), bool)>,
    ) -> Result<Planned, Error> {
        let (mut req, mut specs) = self.power_request(panel, devices, level, variant, part, feeder)?;
        let sections = self.cable_rules()?.sections.clone();
        settle(|round| {
            let mut out = self.mep_plan_net(&req)?;
            hang_circuits(&mut out.build, specs.clone(), &out.metrics.failed);
            self.size_planned(&mut out.build)?;
            // the carriers were sized for the cables as they were: thicker ones plan them again
            let grown = carry_grown(&mut req, &mut specs, &out.build, &sections, round);
            Ok((out, grown))
        })
    }

    /// The boards of several storeys with their devices (board, devices, level, part), all on the
    /// riser `feeder`, planned together as the storeys of a layout are. What each storey got comes
    /// back in order; one that cannot be planned is left out with its reason.
    #[allow(clippy::type_complexity)]
    pub fn mep_plan_power_storeys(
        &self,
        storeys: &[(i64, Vec<(i64, String)>, i64, LayoutPart)],
        feeder: (&str, (f64, f64)),
    ) -> Result<(MepBuild, Vec<Result<RouteMetrics, Error>>), Error> {
        let (mut reqs, mut circuits) = (vec![], vec![]);
        for (panel, devices, level, part) in storeys {
            let hung = Some((feeder.0, feeder.1, true));
            let (req, specs) = self.power_request(*panel, devices, *level, 0, Some(part.clone()), hung)?;
            reqs.push(req);
            circuits.push(specs);
        }
        let sections = self.cable_rules()?.sections.clone();
        settle(|round| {
            let (mut build, notes) = self.mep_plan_layout(&reqs, &[])?;
            for (specs, m) in circuits.iter().zip(&notes) {
                if let Ok(m) = m {
                    hang_circuits(&mut build, specs.clone(), &m.failed);
                }
            }
            self.size_planned(&mut build)?;
            let mut grown = false;
            for (req, specs) in reqs.iter_mut().zip(&mut circuits) {
                grown |= carry_grown(req, specs, &build, &sections, round);
            }
            if std::env::var_os("DDC_LAYOUT_TRACE").is_some() {
                eprintln!("MEP-SIZING round {round}: cables outgrew their carriers {grown}");
            }
            Ok(((build, notes), grown))
        })
    }

    /// The request of a board for its devices, and their circuits.
    #[allow(clippy::too_many_arguments)]
    fn power_request(
        &self,
        panel: i64,
        devices: &[(i64, String)],
        level: i64,
        variant: usize,
        part: Option<LayoutPart>,
        feeder: Option<(&str, (f64, f64), bool)>,
    ) -> Result<(NetReq, Vec<CircuitSpec>), Error> {
        let ports = self.component_ports(Some(panel))?;
        let main = ports
            .iter()
            .find(|p| matches!(p.domain, Domain::Conduit | Domain::CableTray))
            .ok_or_else(|| Error::Invalid("mep.err.no_panel_port".into()))?;
        let name = format!("Power {panel}");
        let mut req = NetReq::new(
            &name,
            SystemKind::Power,
            level,
            RouteFrom::Port {
                comp: panel,
                connector: main.name.clone(),
            },
        );
        req.to = devices.to_vec();
        req.variant = variant;
        req.part = part;
        if let Some((name, (x, y), hang)) = feeder {
            req.name = name.to_string();
            req.from = RouteFrom::Riser { x, y };
            if hang {
                req.to.insert(0, (panel, main.name.clone()));
            }
        }
        // devices in the order the tree reaches them keep circuits together in plan
        let mut order: Vec<(f64, usize)> = vec![];
        let at = |c: i64, n: &str| -> Result<V3, Error> { Ok(pv(self.world_port(c, n)?.at)) };
        let o = pv(main.at);
        for (i, (c, n)) in devices.iter().enumerate() {
            let p = at(*c, n)?;
            order.push(((p.y - o.y).atan2(p.x - o.x), i));
        }
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let rules = self.cable_rules()?;
        let mut groups: Vec<(CircuitKind, Vec<CircuitDevice>, f64)> = vec![];
        for (_, i) in order {
            let (c, n) = &devices[i];
            let kind = if self.is_lighting(*c)? {
                CircuitKind::Lighting
            } else {
                CircuitKind::Power
            };
            let load = self.mep_port_flow(*c, n)?;
            let cap = kind.defaults().0 * 230.0 * rules.cos_phi(kind);
            let g = groups
                .iter_mut()
                .rev()
                .find(|g| g.0 == kind)
                .filter(|g| g.1.len() < PER_CIRCUIT && g.2 + load <= cap);
            match g {
                Some(g) => {
                    g.1.push(CircuitDevice {
                        comp: *c,
                        connector: n.clone(),
                        load: None,
                    });
                    g.2 += load;
                }
                None => groups.push((
                    kind,
                    vec![CircuitDevice {
                        comp: *c,
                        connector: n.clone(),
                        load: None,
                    }],
                    load,
                )),
            }
        }
        let mut specs = vec![];
        for (kind, devs, load) in groups {
            let mut spec = CircuitSpec::new(panel, kind, devs);
            // breaker and cable from the table for the load and a first length: the farthest
            // device by axis-parallel distance with the laying slack and reserves
            let mut far = 0.0f64;
            for d in &spec.devices {
                let p = at(d.comp, &d.connector)?;
                far = far.max((p.x - o.x).abs() + (p.y - o.y).abs() + (p.z - o.z).abs());
            }
            let length = rules.cable_length(&spec.laying, far).unwrap_or(far);
            let want = super::CableInput {
                kind,
                standard: self.elec_standard()?,
                voltage: spec.voltage,
                poles: spec.poles,
                load,
                cos_phi: spec.cos_phi,
                material: spec.conductor,
                length,
                breaker: spec.breaker,
                section: spec.cable,
                laying: spec.laying.clone(),
                ambient_c: spec.ambient_c,
                beside: None,
                grouped: spec.grouped,
                max_drop: Some(spec.max_drop),
                measured_drop: None,
            };
            if let Some(z) = rules.size(&want) {
                spec.breaker = z.breaker;
                spec.cable = z.section;
            }
            specs.push(spec);
        }
        // conduits and trays by the cables in them: the circuits, and the feeders of the boards
        let mut cabling = carrier::Cabling {
            of: req
                .to
                .iter()
                .map(|t| specs.iter().position(|s| s.devices.iter().any(|d| d.comp == t.0 && d.connector == t.1)))
                .collect(),
            areas: specs.iter().map(|s| carrier::cable_area(s.cable, s.poles)).collect(),
            ..carrier::Cabling::default()
        };
        if let (Some(p), true) = (&req.part, matches!(req.from, RouteFrom::Riser { .. })) {
            let others = p.riser.2.saturating_sub(1).max(1) as f64;
            let one = carrier::feeder_area(self, p.riser.1)?;
            cabling.riser = others * one;
            // the lowest board passes the feeders of the others on
            cabling.feeder = if p.lowest { others * one } else { one };
            let later = self.circuits_space(&self.mep_power_need(&p.later)?)?;
            cabling.riser += later;
            cabling.feeder += later;
        }
        req.cabling = Some(cabling);
        Ok((req, specs))
    }

    /// Number and load of these devices, lights apart: they have circuits of their own.
    pub fn mep_power_need(&self, devices: &[(i64, String)]) -> Result<PowerNeed, Error> {
        let mut need = PowerNeed::default();
        for (comp, port) in devices {
            let of = if self.is_lighting(*comp)? { &mut need.lights } else { &mut need.other };
            of.0 += 1;
            of.1 += self.mep_port_flow(*comp, port)?;
        }
        Ok(need)
    }

    /// Space the circuits of `need` take before they are planned, mm2. A long one gets a thicker
    /// cable, so each counts one section above the usual.
    fn circuits_space(&self, need: &PowerNeed) -> Result<f64, Error> {
        let rules = self.cable_rules()?;
        let of = |kind: CircuitKind, (count, load): (usize, f64)| {
            let (breaker, section) = kind.defaults();
            let cap = breaker * 230.0 * rules.cos_phi(kind);
            let circuits = count.div_ceil(PER_CIRCUIT).max((load / cap).ceil() as usize);
            let thick = rules.sections.iter().copied().find(|s| *s > section + 1e-9).unwrap_or(section);
            circuits as f64 * carrier::cable_area(thick, 1)
        };
        Ok(of(CircuitKind::Lighting, need.lights) + of(CircuitKind::Power, need.other))
    }

    /// Half the power riser that feeds a board on each of `storeys`, m: the feeders of the
    /// boards, each as the greatest load asks, and the circuits of the fullest storey.
    pub fn mep_power_riser_half(&self, storeys: &[PowerNeed]) -> Result<f64, Error> {
        let (mut peak, mut circuits) = (0.0f64, 0.0f64);
        for s in storeys {
            peak = peak.max(s.lights.1 + s.other.1);
            circuits = circuits.max(self.circuits_space(s)?);
        }
        let others = storeys.len().saturating_sub(1).max(1) as f64;
        Ok(half(&carrier::carrier(others * carrier::feeder_area(self, peak)? + circuits)))
    }

    /// Connectors on a level a network of `kind` can serve, sources (panels, units) left out;
    /// with `room` (number or name) only those in that room or on its walls.
    pub fn mep_targets(
        &self,
        level: i64,
        kind: SystemKind,
        room: Option<&str>,
    ) -> Result<Vec<(i64, String)>, Error> {
        let outline = match room {
            None => None,
            Some(r) => {
                let id: i64 = self
                    .db
                    .query_row(
                        "SELECT id FROM room WHERE level=?1 AND (number=?2 OR name=?2) \
                         ORDER BY id LIMIT 1",
                        rusqlite::params![level, r],
                        |x| x.get(0),
                    )
                    .map_err(|_| Error::Invalid(format!("no room {r} on level {level}")))?;
                // a sketched boundary, else the walls' inner faces that close the room
                let o = match self.room_outline(id)? {
                    Some(o) => o,
                    None => self
                        .room_quantities(id)?
                        .and_then(|q| q.rings.into_iter().next())
                        .ok_or_else(|| Error::Invalid(format!("room {r} is not closed")))?,
                };
                Some(o.into_iter().map(|p| v2(p.0, p.1)).collect::<Vec<_>>())
            }
        };
        let on_level: Vec<i64> = self
            .db
            .prepare("SELECT id FROM comp WHERE level=?1 ORDER BY id")?
            .query_map([level], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut out = vec![];
        let mut sources: HashMap<i64, bool> = HashMap::new();
        for p in self.component_ports(None)? {
            if !on_level.contains(&p.comp) || !super::manual::accepts(&p, kind) {
                continue;
            }
            let src = match sources.get(&p.comp) {
                Some(s) => *s,
                None => {
                    let s = self.port_defaults(p.comp)?.values().any(|d| d.1);
                    sources.insert(p.comp, s);
                    s
                }
            };
            if src {
                continue;
            }
            if let Some(o) = &outline {
                let q = v2(p.at.0, p.at.1);
                let near = (0..o.len()).any(|i| {
                    let (a, b) = (o[i], o[(i + 1) % o.len()]);
                    let d = b - a;
                    let t = ((q - a).dot(d) / d.dot(d).max(1e-18)).clamp(0.0, 1.0);
                    (a + d * t - q).len() < 0.15
                });
                if !inside(o, q) && !near {
                    continue;
                }
            }
            out.push((p.comp, p.name));
        }
        Ok(out)
    }

    /// Highest component id (0 in an empty model): what a placement adds comes after it.
    pub fn last_component(&self) -> Result<i64, Error> {
        Ok(self
            .db
            .query_row("SELECT COALESCE(MAX(id),0) FROM comp", [], |r| r.get(0))?)
    }

    /// A light fitting or a switch: its devices go on lighting circuits.
    fn is_lighting(&self, comp: i64) -> Result<bool, Error> {
        let def: String = self.db.query_row(
            "SELECT f.def FROM comp c JOIN comp_type t ON t.id=c.ctype \
             JOIN comp_family f ON f.id=t.family WHERE c.id=?1",
            [comp],
            |r| r.get(0),
        )?;
        Ok(def.contains("IfcLightFixture") || def.contains("IfcSwitchingDevice"))
    }
}

impl MepBuild {
    /// Appends another build; its new systems follow ours, one we make too is the same system.
    pub fn append(&mut self, o: MepBuild) {
        let mut at: Vec<usize> = vec![];
        for s in o.systems {
            at.push(self.systems.iter().position(|x| *x == s).unwrap_or_else(|| {
                self.systems.push(s);
                self.systems.len() - 1
            }));
        }
        let map = |r: SysRef| match r {
            SysRef::New(k) => SysRef::New(at[k]),
            r => r,
        };
        let first = self.runs.len();
        self.above = self.above.max(o.above);
        self.standing.extend(o.standing.into_iter().map(|(i, id)| (i + first, id)));
        self.runs.extend(o.runs.into_iter().map(|(r, s)| (map(r), s)));
        self.links
            .extend(o.links.into_iter().map(|(c, k, r)| (c, k, map(r))));
        self.flows.extend(o.flows);
        self.sleeves.extend(o.sleeves);
        self.holes.extend(o.holes);
        let first = self.circuits.len();
        self.standing_circuits.extend(o.standing_circuits.into_iter().map(|(i, id)| (i + first, id)));
        self.circuits
            .extend(o.circuits.into_iter().map(|(r, c)| (r.map(map), c)));
    }
}

/// Sleeves in walls and holes in slabs for every run of the build, merged where they overlap.
fn finish(site: &Site, out: &mut Planned) {
    let mut sleeves: Vec<(i64, [f64; 4])> = vec![];
    let mut holes: Vec<(i64, V2, V2)> = vec![];
    let mut bad = vec![];
    for (sys, r) in &out.build.runs {
        let rad = half(&r.section) + GAP;
        let p = r.pts();
        // an elbow cuts its corner: its body lies between the corner and the chord
        let segs: Vec<[V3; 2]> = p.windows(2).map(|w| [w[0], w[1]]).chain(elbow_chords(r).into_iter().map(|c| [c.0, c.1])).collect();
        for w in &segs {
            for wall in &site.walls {
                for &(a, b, s0) in &wall.chords {
                    if let Some(rect) = sleeve(wall, a, b, s0, w[0], w[1], rad) {
                        sleeves.push((wall.id, rect));
                    }
                }
            }
            for s in &site.slabs {
                match slab_cut(s, w[0], w[1], rad, duct_half(&r.section)) {
                    Ok(Some((lo, hi))) => holes.push((s.id, lo, hi)),
                    Ok(None) => {}
                    Err(e) => bad.push(format!("system {sys:?}: {e}")),
                }
            }
        }
    }
    // union of overlapping rectangles, per host
    let merge4 = |v: &mut Vec<(i64, [f64; 4])>| loop {
        let mut done = true;
        'o: for i in 0..v.len() {
            for j in i + 1..v.len() {
                let (a, b) = (v[i].1, v[j].1);
                let meet = a[0] <= b[1] && b[0] <= a[1] && a[2] <= b[3] && b[2] <= a[3];
                if v[i].0 == v[j].0 && meet {
                    v[i].1 = [a[0].min(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].max(b[3])];
                    v.remove(j);
                    done = false;
                    break 'o;
                }
            }
        }
        if done {
            break;
        }
    };
    merge4(&mut sleeves);
    let mut hv: Vec<(i64, [f64; 4])> = holes
        .into_iter()
        .map(|(id, lo, hi)| (id, [lo.x, hi.x, lo.y, hi.y]))
        .collect();
    merge4(&mut hv);
    for (wall, [u0, u1, z0, z1]) in sleeves {
        let w = site.walls.iter().find(|w| w.id == wall);
        let base = w.map_or(0.0, |w| w.z0);
        out.build.sleeves.push((
            wall,
            OpeningSpec {
                along: u0,
                width: u1 - u0,
                sill: z0 - base,
                height: z1 - z0,
                kind: "void".into(),
            },
        ));
    }
    for (slab, [x0, x1, y0, y1]) in hv {
        out.build
            .holes
            .push((slab, vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]));
    }
    out.metrics.sleeves = out.build.sleeves.len();
    out.metrics.holes = out.build.holes.len();
    out.metrics.bad_cuts.extend(bad);
}

/// The cut a piece a..b of a run needs in slab `s`; `rad` is its half across plus clearance,
/// `lv` its half height where the piece is level. A cut never reaches more than
/// STRIP past the piece's own box: where it would, or where the piece lies along the slab
/// instead of through it, the piece is an error and the slab stays whole.
fn slab_cut(s: &SlabInfo, a: V3, b: V3, rad: f64, lv: f64) -> Result<Option<(V2, V2)>, String> {
    let d = b - a;
    let level = d.z.abs() < 1e-9;
    let r = if level { lv.min(rad) } else { rad };
    if a.z.max(b.z) <= s.z0 - r || a.z.min(b.z) >= s.z1 + r {
        return Ok(None);
    }
    let (t0, t1) = if level {
        (0.0, 1.0)
    } else {
        let (ta, tb) = ((s.z0 - rad - a.z) / d.z, (s.z1 + rad - a.z) / d.z);
        (ta.min(tb).max(0.0), ta.max(tb).min(1.0))
    };
    if t1 < t0 {
        return Ok(None);
    }
    let (c0, c1) = (a + d * t0, a + d * t1);
    let (p0, p1) = (v2(c0.x, c0.y), v2(c1.x, c1.y));
    let lo = v2(c0.x.min(c1.x), c0.y.min(c1.y)) - v2(rad, rad);
    let hi = v2(c0.x.max(c1.x), c0.y.max(c1.y)) + v2(rad, rad);
    let mid = v2((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
    let span = (p1 - p0).len();
    // a level piece beside the slab, or a steep one outside it, touches nothing
    let n = (span / 0.05).ceil().max(1.0) as usize;
    let touches = (0..=n).any(|k| {
        let q = p0 + (p1 - p0) * (k as f64 / n as f64);
        inside(&s.ring, q) || ring_dist(&s.ring, q) < r - 1e-6
    });
    if !touches {
        return Ok(None);
    }
    if level || span > (s.z1 - s.z0) + 2.0 * rad + 1e-6 {
        return Err(format!(
            "a run lies along slab {} from ({:.2}, {:.2}) to ({:.2}, {:.2}) at {:.2} m instead of crossing it",
            s.id, p0.x, p0.y, p1.x, p1.y, c0.z
        ));
    }
    // a cut over an opening's edge widens that opening there only, as a hole of its own
    let open = s.holes.iter().any(|h| lo.x >= h.0.x && hi.x <= h.1.x && lo.y >= h.0.y && hi.y <= h.1.y);
    if open {
        return Ok(None);
    }
    let cut = if inside(&s.ring, mid) { within(&s.ring, &s.holes, mid, lo, hi) } else { None };
    let Some((cl, ch)) = cut else {
        if std::env::var_os("DDC_LAYOUT_TRACE").is_some() {
            eprintln!("MEP-NOHOLE slab {} rect {lo:.3?} {hi:.3?} holes {:.3?} outline {:.3?}", s.id, s.holes, s.ring);
        }
        return Ok(None);
    };
    let room = STRIP + 1e-9;
    if cl.x < lo.x - room || cl.y < lo.y - room || ch.x > hi.x + room || ch.y > hi.y + room {
        return Err(format!(
            "the cut in slab {} at ({:.2}, {:.2}) would be {:.2} x {:.2} m, more than the run's {:.2} x {:.2} m and clearance",
            s.id,
            mid.x,
            mid.y,
            ch.x - cl.x,
            ch.y - cl.y,
            hi.x - lo.x,
            hi.y - lo.y
        ));
    }
    Ok(Some((cl, ch)))
}

/// Distance in plan from `q` to the ring's sides.
fn ring_dist(ring: &[V2], q: V2) -> f64 {
    (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let d = b - a;
            let dd = d.dot(d);
            let t = if dd > 1e-18 { ((q - a).dot(d) / dd).clamp(0.0, 1.0) } else { 0.0 };
            (a + d * t - q).len()
        })
        .fold(f64::INFINITY, f64::min)
}

/// A sliver narrower than this between a cut and an opening or the slab's edge goes with the cut.
const STRIP: f64 = 0.05;

/// The hole round `mid` drawn in until it lies inside the slab's outline: a pipe at the edge
/// cuts what slab there is beside it, and one beside a hole stops at it. None where hardly anything is left.
pub(super) fn within(ring: &[V2], holes: &[(V2, V2)], mid: V2, lo: V2, hi: V2) -> Option<(V2, V2)> {
    if !inside(ring, mid) {
        return None;
    }
    // inside an opening already: nothing to cut
    if holes.iter().any(|h| lo.x >= h.0.x && hi.x <= h.1.x && lo.y >= h.0.y && hi.y <= h.1.y) {
        return None;
    }
    // the cut holds the run and its clearance whole; a sliver between it and an opening or the
    // slab's edge goes with the cut, never the opening with it
    let (mut lo, mut hi) = (lo, hi);
    for h in holes {
        let across_y = h.0.y < hi.y && lo.y < h.1.y;
        let across_x = h.0.x < hi.x && lo.x < h.1.x;
        if across_y && h.1.x <= lo.x && lo.x - h.1.x < STRIP {
            lo.x = h.1.x;
        }
        if across_y && h.0.x >= hi.x && h.0.x - hi.x < STRIP {
            hi.x = h.0.x;
        }
        if across_x && h.1.y <= lo.y && lo.y - h.1.y < STRIP {
            lo.y = h.1.y;
        }
        if across_x && h.0.y >= hi.y && h.0.y - hi.y < STRIP {
            hi.y = h.0.y;
        }
    }
    let touches = holes.iter().any(|h| h.0.x <= hi.x && lo.x <= h.1.x && h.0.y <= hi.y && lo.y <= h.1.y);
    let (bl, bh) = ring.iter().fold((v2(f64::INFINITY, f64::INFINITY), v2(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(a, b), p| {
        (v2(a.x.min(p.x), a.y.min(p.y)), v2(b.x.max(p.x), b.y.max(p.y)))
    });
    // a notch in the outline only where the cut meets no opening: it never opens one to the outside
    let edge = |gap: f64| gap < STRIP && (!touches || gap < 0.0);
    if edge(lo.x - bl.x) {
        lo.x = if touches { bl.x.max(lo.x) } else { bl.x };
    }
    if edge(lo.y - bl.y) {
        lo.y = if touches { bl.y.max(lo.y) } else { bl.y };
    }
    if edge(bh.x - hi.x) {
        hi.x = if touches { bh.x.min(hi.x) } else { bh.x };
    }
    if edge(bh.y - hi.y) {
        hi.y = if touches { bh.y.min(hi.y) } else { bh.y };
    }
    let on = |p: V2| ddc_geom::predicates::point_in_ring(p, ring) >= 0;
    let ok = lo.x < hi.x
        && lo.y < hi.y
        && [lo, v2(hi.x, lo.y), hi, v2(lo.x, hi.y)].iter().all(|p| on(*p))
        && !ring.iter().any(|p| p.x > lo.x && p.x < hi.x && p.y > lo.y && p.y < hi.y);
    ok.then_some((lo, hi))
}

/// Strictly inside the ring.
fn inside(ring: &[V2], p: V2) -> bool {
    ddc_geom::predicates::point_in_ring(p, ring) == 1
}

/// The void a segment of radius `rad` needs in one wall chord: [along0, along1, z0, z1].
fn sleeve(w: &WallInfo, a: V2, b: V2, s0: f64, p: V3, q: V3, rad: f64) -> Option<[f64; 4]> {
    let len = (b - a).len();
    let u = (b - a) * (1.0 / len);
    let nrm = v2(-u.y, u.x);
    let fp = clash::wall_footprint(a, b, w.t, w.off);
    let vs: Vec<f64> = fp.iter().map(|x| (*x - a).dot(nrm)).collect();
    let (vmin, vmax) = vs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, v| {
        (m.0.min(*v), m.1.max(*v))
    });
    let (vmin, vmax) = (vmin - rad, vmax + rad);
    let pv_ = |x: V3| (v2(x.x, x.y) - a).dot(nrm);
    let pu = |x: V3| (v2(x.x, x.y) - a).dot(u);
    let (v0, v1) = (pv_(p), pv_(q));
    let (t0, t1) = if (v1 - v0).abs() > 1e-12 {
        let (ta, tb) = ((vmin - v0) / (v1 - v0), (vmax - v0) / (v1 - v0));
        (ta.min(tb).max(0.0), ta.max(tb).min(1.0))
    } else if v0 > vmin && v0 < vmax {
        (0.0, 1.0)
    } else {
        return None;
    };
    if t1 <= t0 + 1e-12 && !(t1 >= t0 && (v1 - v0).abs() <= 1e-12) {
        return None;
    }
    let (c0, c1) = (p + (q - p) * t0, p + (q - p) * t1);
    let (u0, u1) = (pu(c0).min(pu(c1)) - rad, pu(c0).max(pu(c1)) + rad);
    let (z0, z1) = (c0.z.min(c1.z) - rad, c0.z.max(c1.z) + rad);
    let (u0, u1) = (u0.max(0.0), u1.min(len));
    let (z0, z1) = (z0.max(w.z0), z1.min(w.z0 + w.h));
    if u1 - u0 < 1e-6 || z1 - z0 < 1e-6 {
        return None;
    }
    Some([s0 + u0, s0 + u1, z0, z1])
}

#[cfg(test)]
mod sleeve_tests {
    use super::*;

    /// A wide duct turns just before a wall: its elbow passes the wall where the corner does not.
    #[test]
    fn the_sleeve_takes_the_elbow_that_cuts_the_corner() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let layers = vec![crate::LayerSpec { material: "Concrete".into(), thickness: 0.3 }];
        let wall_type = m.add_wall_type("W300", &layers).unwrap();
        let spec = crate::WallSpec { a: (3.0, -2.0), b: (3.0, 2.0), level: l, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        m.add_wall(&spec).unwrap();
        let sec = Section::new(Domain::Duct, Shape::Round { d: 0.5 });
        let run = spec_of(l, (sec, None, None), &[v3(2.45, -3.0, 2.0), v3(2.45, 0.0, 2.0), v3(6.0, 0.0, 2.0)]);
        let mut out = Planned::default();
        out.build.systems.push(("Supply air".into(), SystemKind::SupplyAir));
        out.build.runs.push((SysRef::New(0), run));
        finish(&m.read_site().unwrap(), &mut out);
        m.mep_build(&out.build).unwrap();
        let met = m.mep_crossings().unwrap();
        assert!(met.is_empty(), "{:?}", met.iter().map(|h| (h.a.clone(), h.b.clone(), h.lo, h.hi)).collect::<Vec<_>>());
    }

    /// A slab cut never outgrows the run's box and clearance; a run along a slab is an error, not a cut.
    #[test]
    fn a_slab_cut_is_never_larger_than_the_run() {
        let ring = vec![v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 8.0), v2(0.0, 8.0)];
        let s = SlabInfo { id: 7, level: 1, ring, holes: vec![(v2(6.0, 2.0), v2(8.0, 4.0))], z0: 3.0, z1: 3.2 };
        let rad = 0.1;
        for (x, y) in [(5.0, 5.0), (0.2, 4.0), (5.9, 3.0), (9.8, 7.8)] {
            let (lo, hi) = (v2(x - rad, y - rad), v2(x + rad, y + rad));
            match slab_cut(&s, v3(x, y, 2.0), v3(x, y, 4.0), rad, rad) {
                Ok(Some((a, b))) => assert!(
                    a.x >= lo.x - STRIP - 1e-9 && a.y >= lo.y - STRIP - 1e-9 && b.x <= hi.x + STRIP + 1e-9 && b.y <= hi.y + STRIP + 1e-9,
                    "cut {a:?} {b:?} at {x}, {y}"
                ),
                other => assert!(other.is_err() || other == Ok(None), "{other:?}"),
            }
        }
        assert!(matches!(slab_cut(&s, v3(5.0, 5.0, 2.0), v3(5.0, 5.0, 4.0), rad, rad), Ok(Some(_))));
        // level in the slab: the box would be the whole run
        let along = slab_cut(&s, v3(1.0, 1.0, 3.1), v3(9.0, 1.0, 3.1), rad, 0.05);
        assert!(along.as_ref().is_err_and(|e| e.contains("slab 7")), "{along:?}");
        // a long slant through the slab
        assert!(slab_cut(&s, v3(1.0, 5.0, 3.0), v3(4.0, 5.0, 3.2), rad, rad).is_err());
        // level just under it, or beside it: no cut and no error
        assert_eq!(slab_cut(&s, v3(1.0, 1.0, 2.9), v3(9.0, 1.0, 2.9), rad, 0.1), Ok(None));
        assert_eq!(slab_cut(&s, v3(-1.0, 1.0, 3.1), v3(-1.0, 7.0, 3.1), rad, 0.1), Ok(None));
    }
}

#[cfg(test)]
mod board_tests {
    use super::*;

    /// The board is target 0, the others hang on two circuits.
    #[test]
    fn a_joined_board_is_worth_more_than_another_target() {
        let of: Vec<Option<usize>> = std::iter::once(None).chain((0..40).map(|i| Some(i / 20))).collect();
        let dark = |failed: &[usize]| left_dark(failed, &of);
        assert!(dark(&[7]) < dark(&[0]), "one socket lost for the board");
        assert!(dark(&[]) < dark(&[7]) && dark(&[0]) < dark(&[0, 7]));
        assert!(dark(&[0]) < dark(&(1..=20).collect::<Vec<_>>()), "but not half the storey");
        assert!(board_lost(&[3, 0], &of) && !board_lost(&[3], &of));
        let tree = |failed: &[usize]| Tree { failed: failed.to_vec(), ..Tree::default() };
        let mut req = NetReq::new("Power", SystemKind::Power, 1, RouteFrom::Riser { x: 0.0, y: 0.0 });
        assert!(serves_more(&req, &tree(&[0]), &tree(&[1, 2])), "a net without a board counts its ends");
        req.cabling = Some(carrier::Cabling { of: of.clone(), ..carrier::Cabling::default() });
        assert!(!serves_more(&req, &tree(&[0]), &tree(&[1, 2])) && serves_more(&req, &tree(&[1, 2]), &tree(&[0])));
    }

    /// A board and its main may leave the riser at two places: between them pass the feeders of the
    /// other storeys and every circuit of this one.
    #[test]
    fn a_riser_has_room_for_the_circuits_between_a_board_and_its_main() {
        let mut req = NetReq::new("Power", SystemKind::Power, 1, RouteFrom::Riser { x: 0.0, y: 0.0 });
        req.part = Some(LayoutPart { riser: (0.0, 20_000.0, 5), ..LayoutPart::default() });
        let areas = vec![carrier::cable_area(4.0, 1); 17];
        let one = carrier::cable_area(16.0, 3);
        let c = carrier::Cabling { of: vec![None], feeder: one, riser: 4.0 * one, areas };
        let (circuits, all) = (c.areas.iter().sum::<f64>(), c.all());
        req.cabling = Some(c);
        let trunk = size_for(&req, Load { cables: all, ..Load::default() }).unwrap();
        let (w, h) = riser_size(&req, trunk).unwrap().0.shape.wh();
        assert!(circuits + 4.0 * one <= carrier::cable_fill_limit() * w * h * 1e6 + 1e-6, "{w} x {h}");
    }

    /// Time that ends in a later round costs that round, not the plan that stood before it.
    #[test]
    fn a_sizing_round_out_of_time_leaves_the_plan_before_it() {
        use ddc_geom::cancel::{requested, scope, Token};
        let soon = || Token::new().part(web_time::Instant::now() + std::time::Duration::from_millis(40));
        let until_told = |at: u32| {
            settle(move |round| {
                while round == at && !requested() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                if round == at { Err(Error::Cancelled) } else { Ok((round, true)) }
            })
        };
        let t = soon();
        assert_eq!(scope(&t, || until_told(3)).unwrap(), 2);
        assert!(!t.heard(), "the owner takes the plan as whole");
        let t = soon();
        assert!(scope(&t, || until_told(1)).is_err() && t.heard(), "no plan yet: the end is the owner's");
        assert_eq!(settle(|round| Ok((round, true))).unwrap(), SIZING_ROUNDS);
        assert_eq!(settle(|round| Ok((round, round < 3))).unwrap(), 3);
        assert!(settle(|round| if round == 1 { Ok((round, true)) } else { Err(Error::NothingToUndo) }).is_err());
    }
}

#[cfg(test)]
mod thread_tests {
    use super::each_of;

    #[test]
    fn a_stop_reaches_every_thread_and_the_order_stays() {
        ddc_geom::layered::set_threads(4);
        assert_eq!(each_of(9, &|i| i * i), (0..9).map(|i| i * i).collect::<Vec<_>>());
        let token = ddc_geom::cancel::Token::new();
        let seen = ddc_geom::cancel::scope(&token, || {
            each_of(4, &|_| {
                token.cancel();
                ddc_geom::cancel::requested()
            })
        });
        ddc_geom::layered::set_threads(0);
        assert_eq!(seen, vec![true; 4]);
    }
}
