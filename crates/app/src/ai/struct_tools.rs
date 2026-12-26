// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The structure tools of the assistant: one call sizes the members of a frame, stiffens it, puts
//! foundations under it, joins its member ends or reinforces its concrete, by the load take-down
//! of [`struct_load`](super::struct_load) and the rules of [`struct_size`](super::struct_size).
//! A call is resolved on the model of the moment into plain model specs, so the preview, Apply
//! and a rebuild after an edit go through the same rule. Every reply says what was assumed.

use super::build_tools::{positive, word, BuildStep};
use super::member_fit::{stuff, Stuff, P};
use super::modify_cmds::{add_op, bad, finite, level_arg};
use super::modify_plan::{Made, ToolAct, P2};
use super::plan::PlanOp;
use super::rows::sql_rows;
use super::session::{Core, Done};
use super::struct_brace::{core, stiffen, Found};
use super::struct_cross::clear;
use super::struct_load::{
    at_plan, covered, hull, layers_of, line_weight, ring_area, take_down, take_down_with, Heavier, Kind,
    Loads, TakeDown, Unit, NOT_CARRIED,
};
use super::struct_size as size;
use super::struct_wind as wind;
use crate::tools::structx::{brace_spec, BRACE_SNAP, CONCRETE};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_geom::v2;
use ddc_model::{
    BraceSpec, Error, FootingSpec, FootingStep, Just, LayerSpec, MemberShape, Model, OpeningSpec, RaftSpec, RebarFaces as Faces, RebarHook as Hook,
    RebarLayout, RebarPath as PathLayout, RebarPos as LongPos, RebarSetSpec, RebarShape as ShapeCode, SteelConnSpec, StripFootingSpec, WallSpec,
};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap, HashSet};

/// What the last work of a request found that the card says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Told {
    /// Elements left alone because they have bars or a foundation.
    pub skipped: usize,
    /// Some member does not carry its load.
    pub small: bool,
    /// The load of a floor or roof found no support.
    pub lost: bool,
}

/// A request as given, resolved against the model each time it is compiled.
#[derive(Clone, Debug, PartialEq)]
pub enum Auto {
    Size {
        level: Option<i64>,
        loads: Loads,
        told: Told,
    },
    /// `wind`: the net pressure on the facade the request gave.
    Brace {
        pattern: String,
        core: Option<Option<(P2, P2)>>,
        wind: Option<f64>,
        told: Told,
    },
    Found {
        kind: String,
        soil: f64,
        cover: f64,
        pile: (f64, f64),
        loads: Loads,
        told: Told,
    },
    Join {
        level: Option<i64>,
        precast: bool,
    },
    /// `pile`: the share of a pile's section that is steel, as given.
    Rebar {
        parts: Vec<String>,
        level: Option<i64>,
        loads: Loads,
        pile: Option<f64>,
        told: Told,
    },
}

/// A reinforcement set by bar diameters (mm); the bar types are looked up when it is placed.
#[derive(Clone, Debug, PartialEq)]
pub struct Bars {
    host: (&'static str, i64),
    mm: i64,
    layout: RebarLayout,
}

/// What a request comes to: model specs, types by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    types: Vec<(String, MemberShape, String)>,
    /// Table (`col`, `beam`), id, index into `types`.
    swaps: Vec<(&'static str, i64, usize)>,
    /// Beams on others or under a slab, and how far they go up (m) to fit with the new sections.
    lifts: Vec<(i64, f64)>,
    braces: Vec<(BraceSpec, usize)>,
    /// Walls of concrete with their thickness.
    walls: Vec<(WallSpec, f64)>,
    doors: Vec<(usize, OpeningSpec)>,
    pads: Vec<FootingSpec>,
    strips: Vec<StripFootingSpec>,
    rafts: Vec<RaftSpec>,
    joints: Vec<SteelConnSpec>,
    bars: Vec<Bars>,
}

/// What the reply tells besides the created elements.
#[derive(Debug, Default)]
pub(super) struct Report {
    /// Results, one line per group.
    lines: Vec<String>,
    assumed: Vec<String>,
    pub(super) notes: Vec<String>,
    /// Forces, reactions and deflections per group, with units.
    forces: Vec<String>,
    /// Concrete volume by host kind, m3.
    volume: BTreeMap<&'static str, f64>,
    /// Elements left alone because they have bars.
    skipped: usize,
}

impl Frame {
    /// Elements that change besides the new ones.
    pub fn edited(&self) -> Vec<(String, i64)> {
        let lifted = self.lifts.iter().map(|l| ("beam".to_string(), l.0));
        let mut all: Vec<_> = self.swaps.iter().map(|s| (s.0.to_string(), s.1)).chain(lifted).collect();
        all.sort();
        all.dedup();
        all
    }

    fn type_at(&mut self, s: size::Section) -> usize {
        self.types.iter().position(|t| *t == s).unwrap_or_else(|| {
            self.types.push(s);
            self.types.len() - 1
        })
    }

    /// Places everything; the rows it created.
    pub fn run(&self, m: &mut Model) -> Result<Made, Error> {
        let mut made: Made = vec![];
        let mut types = vec![];
        for (name, shape, material) in &self.types {
            let have = m.member_types()?;
            let same = have.iter().find(|t| t.2.text() == shape.text() && t.3 == *material);
            types.push(match same {
                Some(t) => t.0,
                None => {
                    let taken = |n: &str| have.iter().any(|t| t.1 == n);
                    let free = (2..).map(|k| format!("{name} ({k})")).find(|n| !taken(n));
                    let name = if taken(name) { free.unwrap_or_default() } else { name.clone() };
                    let id = m.add_member_type(&name, shape, material)?;
                    made.push(("member_type", id));
                    id
                }
            });
        }
        for (table, id, t) in &self.swaps {
            if *table == "col" {
                let mut s = m.column(*id)?;
                s.member_type = types[*t];
                m.update_column(*id, &s)?;
            } else {
                let mut s = m.beam(*id)?;
                s.member_type = types[*t];
                m.update_beam(*id, &s)?;
            }
        }
        for (id, up) in &self.lifts {
            let mut s = m.beam(*id)?;
            s.a.2 += up;
            s.b.2 += up;
            m.update_beam(*id, &s)?;
        }
        if !self.braces.is_empty() {
            let specs: Vec<BraceSpec> = self.braces.iter().map(|(s, t)| BraceSpec { member_type: types[*t], ..s.clone() }).collect();
            made.extend(m.add_braces(&specs)?.into_iter().map(|id| ("brace", id)));
        }
        let mut walls = vec![];
        for (s, t) in &self.walls {
            let (wall_type, new) = wall_type(m, *t)?;
            if new {
                made.push(("wall_type", wall_type));
            }
            let id = m.add_walls(&[WallSpec { wall_type, ..s.clone() }])?[0];
            walls.push(id);
            made.push(("wall", id));
        }
        for (w, o) in &self.doors {
            made.push(("opening", m.add_opening(walls[*w], o)?));
        }
        if !self.pads.is_empty() {
            made.extend(m.add_footings(&self.pads)?.into_iter().map(|id| ("iso_footing", id)));
        }
        if !self.strips.is_empty() {
            made.extend(m.add_strip_footings(&self.strips)?.into_iter().map(|id| ("strip_footing", id)));
        }
        for s in &self.rafts {
            made.push(("raft", m.add_raft(s)?));
        }
        if !self.joints.is_empty() {
            made.extend(m.add_steel_conns(&self.joints)?.into_iter().map(|id| ("steel_conn", id)));
        }
        if !self.bars.is_empty() {
            let mut of = HashMap::new();
            for b in &self.bars {
                if let std::collections::hash_map::Entry::Vacant(e) = of.entry(b.mm) {
                    let (id, new) = bar_type(m, b.mm)?;
                    if new {
                        made.push(("rebar_type", id));
                    }
                    e.insert(id);
                }
            }
            let specs: Vec<RebarSetSpec> = self
                .bars
                .iter()
                .map(|b| {
                    let mut layout = b.layout.clone();
                    if let RebarLayout::Area { minor_type, .. } = &mut layout {
                        *minor_type = of[&b.mm];
                    }
                    RebarSetSpec { host_kind: b.host.0.into(), host: b.host.1, rtype: of[&b.mm], layout, mark: None }
                })
                .collect();
            made.extend(m.add_rebar_sets(&specs)?.into_iter().map(|id| ("rebar_set", id)));
        }
        Ok(made)
    }
}

/// The wall type of one concrete layer `t` thick, made when there is none; true when made.
fn wall_type(m: &mut Model, t: f64) -> Result<(i64, bool), Error> {
    let name = format!("Concrete {:.0} mm", t * 1000.0);
    let have: Option<i64> = m.sql().query_row("SELECT id FROM wall_type WHERE name=?1", [&name], |r| r.get(0)).ok();
    Ok(match have {
        Some(id) => (id, false),
        None => (m.add_wall_type(&name, &[LayerSpec { material: CONCRETE.into(), thickness: t }])?, true),
    })
}

fn bar_type(m: &mut Model, mm: i64) -> Result<(i64, bool), Error> {
    let d = mm as f64 / 1000.0;
    if let Some(t) = m.rebar_types()?.into_iter().find(|t| (t.d - d).abs() < 1e-6) {
        return Ok((t.id, false));
    }
    Ok((m.add_rebar_type(&format!("\u{d8}{mm}"), d, "B500", 0.0)?, true))
}

impl Auto {
    /// The specs the request comes to on this model, or why it comes to nothing.
    pub fn resolve(&self, m: &Model) -> Result<Frame, String> {
        self.work(m).map(|r| r.0)
    }

    fn work(&self, m: &Model) -> Result<(Frame, Report), String> {
        if matches!(self, Auto::Size { .. } | Auto::Found { .. } | Auto::Rebar { .. }) {
            if let Some(why) = m.filter_load_failure() {
                return Err(why);
            }
        }
        match self {
            Auto::Size { level, loads, .. } => size_frame(m, *level, loads),
            Auto::Brace {
                pattern,
                core,
                wind: given,
                ..
            } => brace_frame_of(m, pattern, *core, *given),
            Auto::Found {
                kind,
                soil,
                cover,
                pile,
                loads,
                ..
            } => found(m, kind, *soil, *cover, *pile, loads),
            Auto::Join { level, precast } => join(m, *level, *precast),
            Auto::Rebar {
                parts,
                level,
                loads,
                pile,
                ..
            } => reinforce(m, parts, *level, loads, *pile),
        }
    }
}

fn assumed(l: &Loads) -> Vec<String> {
    // what every slab has stored is not named as a number the sizing assumed
    let held = |bit: u8| l.stored & bit != 0 && l.given & bit == 0;
    let dead = if held(1) {
        "the permanent load stored on every slab".to_string()
    } else {
        format!("{:.1} kN/m2 finishes and partitions", l.dead)
    };
    let live = if held(2) { "the imposed load stored on every slab".to_string() } else { format!("{:.1} kN/m2 live load", l.live) };
    vec![
        format!(
            "floors: own weight + {dead} + {live}; light roofs {:.1} kN/m2 in all; factor {:.2} on all loads for strength",
            l.roof, l.factor
        ),
        "loads go to the nearest support and down the frame, beams as simple spans; floor load lies on a beam as the floor nearest to it (triangles and trapezoids of two-way bays), moment, shear and deflection follow that shape and the point loads; spans filled almost evenly (long one-way bays) take their highest load over the whole length; no earthquake or crane loads".to_string(),
        "columns take the reactions of simple spans, with no moment from unequal spans; where one element runs over a support, or separate concrete beams go on in line over a column, wall or girder, the support takes more by the support moment of the loads (a quarter for two equal spans) and the spans shear more; added once per floor, the sum on the soil stays the real load. Uplift (a negative reaction) is not checked".to_string(),
    ]
}

/// A group of members that get one section.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Group {
    column: bool,
    portal: bool,
    /// A column of the outer line, which wind bends.
    bent: bool,
    level: i64,
    mtype: i64,
    span: i64,
}

/// Sizing is repeated with the own weight of what it chose until nothing grows.
const SIZING_PASSES: usize = 5;

fn size_frame(m: &Model, level: Option<i64>, loads: &Loads) -> Result<(Frame, Report), String> {
    let types = m.member_types().map_err(|e| e.to_string())?;
    let weight = |t: i64| {
        types
            .iter()
            .find(|x| x.0 == t)
            .map_or(0.0, |x| line_weight(&x.2, &x.3))
    };
    let mut heavier = Heavier::new();
    let mut pass = 1;
    loop {
        let (out, mut rep) = size_pass(m, level, loads, &heavier)?;
        let mut grown = false;
        for (table, id, t) in &out.swaps {
            let now = if *table == "col" {
                m.column(*id).map(|c| c.member_type)
            } else {
                m.beam(*id).map(|b| b.member_type)
            };
            let new = line_weight(&out.types[*t].1, &out.types[*t].2);
            let used = heavier
                .get(&(*table, *id))
                .copied()
                .unwrap_or(0.0)
                .max(now.map_or(0.0, weight));
            if new > used * 1.001 {
                heavier.insert((*table, *id), new);
                grown = true;
            }
        }
        if !grown {
            return Ok((out, rep));
        }
        if pass == SIZING_PASSES {
            rep.notes.insert(0, format!("sizes still grew after {SIZING_PASSES} passes with their own weight: run size_members again after applying"));
            return Ok((out, rep));
        }
        pass += 1;
    }
}

/// The warning for slabs that lie on columns with no beam under them there.
fn flat_slabs(td: &TakeDown) -> Option<String> {
    let columns: HashSet<usize> = td
        .decks
        .iter()
        .filter(|d| d.slab.is_some())
        .flat_map(|d| {
            d.by.iter()
                .copied()
                .filter(|i| td.units[*i].kind == Kind::Column)
        })
        .collect();
    let n = columns.len();
    (n > 0).then(|| format!("WARNING: a flat slab lies directly on {n} columns: punching at them and the deflection of the slab are not checked, a structural engineer must check both before building"))
}

/// The longest stretch of a beam between places where another member meets it, m.
fn unheld(td: &TakeDown, i: usize) -> f64 {
    let u = &td.units[i];
    let mut at: Vec<f64> = vec![0.0, u.len()];
    at.extend(u.on.iter().map(|o| o.0));
    at.extend(&u.held);
    at.extend(
        td.units
            .iter()
            .flat_map(|o| o.on.iter().filter(|x| x.1 == i).map(|x| x.2)),
    );
    at.sort_by(f64::total_cmp);
    at.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max)
}

fn size_pass(
    m: &Model,
    level: Option<i64>,
    loads: &Loads,
    heavier: &Heavier,
) -> Result<(Frame, Report), String> {
    let td = take_down_with(m, loads, heavier);
    let f = loads.factor;
    // the moment a stiff knee brings into the columns of a clear-span frame
    let mut knee: HashMap<i64, f64> = HashMap::new();
    for u in td.units.iter().filter(|u| td.portal(u) && u.stuff != Stuff::Timber) {
        let mk = u.spans().iter().map(|s| s.fixed).fold(0.0, f64::max);
        for o in &u.on {
            let e = knee.entry(td.units[o.1].ids[0]).or_insert(0.0);
            *e = e.max(mk);
        }
    }
    // columns of the outer line bend under the wind on their share of facade, those at the ends of
    // braced bays are pressed by it
    let q = loads.q();
    let windy = q > 0.0;
    let outer: HashMap<usize, f64> = if windy { wind::outer(&td).into_iter().collect() } else { HashMap::new() };
    let bays = if windy { wind::braced(m) } else { vec![] };
    let ext = wind::Ext::of(&td);
    let pressed = |u: &Unit| ext.as_ref().filter(|_| windy).map_or(0.0, |e| wind::push_pull(e, q, &bays, (u.pts[0].0, u.pts[0].1), u.pts[0].2));
    let mut groups: BTreeMap<Group, (Vec<&Unit>, Vec<size::Demand>)> = BTreeMap::new();
    for (ui, u) in td.units.iter().enumerate().filter(|(_, u)| level.is_none_or(|l| u.level == l)) {
        let mut bent = false;
        let (column, portal, demands) = match u.kind {
            Kind::Column => {
                let k = knee.get(&u.ids[0]).copied().unwrap_or(0.0) * f;
                let w = outer.get(&ui).map_or(0.0, |t| wind::column_moment(q, *t, u.len()) * f);
                bent = w > 0.0;
                let d = size::Demand { column: true, l: u.buckling(), n: (u.design() + pressed(u)) * f, m: k + w, ..Default::default() };
                (true, k > 0.0, vec![d])
            }
            Kind::Beam => {
                let portal = td.portal(u) && u.stuff != Stuff::Timber;
                let mid = u.at(u.len() / 2.0);
                let slabbed = td.decks.iter().any(|d| {
                    d.slab.is_some()
                        && (d.by.contains(&ui) || at_plan(&d.rings, (mid.0, mid.1), 0.05))
                });
                let free = if slabbed { 0.0 } else { unheld(&td, ui) };
                let of = |s: &super::struct_load::Span| size::Demand {
                    column: false,
                    l: if s.cantilever { 2.0 * s.l } else { s.l },
                    m: if portal { s.fixed } else { s.m } * f,
                    v: s.v * f,
                    n: 0.0,
                    mk: if portal && !s.cantilever { s.d * s.fixed / s.m.max(1e-9) } else { s.d },
                    bend: if portal { 0.6 } else { 1.0 },
                    free,
                };
                (false, portal, u.spans().iter().map(of).collect())
            }
            _ => continue,
        };
        if demands.is_empty() {
            continue;
        }
        let long = demands.iter().map(|d| d.l).fold(0.0, f64::max);
        let span = if column { 0 } else { (long / 1.5).round() as i64 };
        let g = groups.entry(Group { column, portal, bent, level: u.level, mtype: u.mtype, span }).or_default();
        g.0.push(u);
        g.1.extend(demands);
    }
    if groups.is_empty() {
        return Err("no column or beam rests on anything there: place the frame first".into());
    }
    let types = m.member_types().map_err(|e| e.to_string())?;
    let (mut out, mut rep) = (Frame::default(), Report { assumed: assumed(loads), notes: td.notes.clone(), ..Default::default() });
    let mut kinds = vec![];
    let names: HashMap<i64, String> = m.level_list().unwrap_or_default().into_iter().map(|l| (l.0, l.1)).collect();
    // the same line of several levels is one, with their names
    let mut lines: Vec<(String, Vec<String>)> = vec![];
    for (g, (units, demands)) in &groups {
        let mut say = |text: String| {
            let level = names.get(&g.level).cloned().unwrap_or_default();
            match lines.iter_mut().find(|l| l.0 == text) {
                Some(l) => l.1.push(level),
                None => lines.push((text, vec![level])),
            }
        };
        let Some((_, name, shape, material)) = types.iter().find(|t| t.0 == g.mtype) else { continue };
        let st = stuff(material);
        if !kinds.contains(&st) {
            kinds.push(st);
        }
        let Some(best) = size::smallest(st, shape, demands) else { continue };
        let now = demands.iter().map(|d| size::use_of(st, shape, d)).fold((0.0, "nothing"), |a, x| if x.0 > a.0 { x } else { a });
        let n: usize = units.iter().map(|u| u.ids.len()).sum();
        let l = demands.iter().map(|d| d.l).fold(0.0, f64::max);
        let what = match (g.column, g.portal) {
            (true, _) => format!("{n} columns up to {l:.1} m, {:.0} kN", demands.iter().map(|d| d.n).fold(0.0, f64::max)),
            (false, true) => format!("{n} rafters of clear frames over {l:.1} m"),
            (false, false) => format!("{n} beam{} over {l:.1} m", if n == 1 { "" } else { "s" }),
        };
        let mut section = best.section.clone();
        section.2 = material.clone();
        let same = section.1.text() == shape.text();
        let keeps = same || (0.45..=1.0).contains(&now.0);
        let chosen = if keeps && now.0 <= 1.0 { shape } else { &section.1 };
        rep.forces.push(forces_of(&what, names.get(&g.level).map_or("", |n| n.as_str()), g.column, st, chosen, demands));
        if keeps && now.0 <= 1.0 {
            say(format!("{what}: {name} stays, {} {:.0} %", now.1, now.0 * 100.0));
            continue;
        }
        if best.used > 1.0 {
            rep.notes.push(format!("{what}: past the section table ({} {:.0} %); use a truss, a deeper built-up girder or a closer grid", best.by, best.used * 100.0));
        }
        if same {
            continue;
        }
        say(format!("{what}: {name} to {}, {} {:.0} %", section.0, best.by, best.used * 100.0));
        let t = out.type_at(section);
        for u in units {
            let table = if g.column { "col" } else { "beam" };
            out.swaps.extend(u.ids.iter().map(|id| (table, *id, t)));
        }
    }
    rep.lines = lines.into_iter().map(|(text, at)| format!("{}: {text}", at.join(", "))).collect();
    rep.assumed.extend(size::rules(&kinds));
    if let Some(w) = flat_slabs(&td) {
        rep.notes.insert(0, w);
    }
    if groups.keys().any(|g| g.portal) {
        rep.assumed.push("clear-span roof frames: stiff knees, the moments of held ends (w L2 / 12 for a uniform load) in rafters and columns".into());
    }
    rep.assumed.push(wind::assumed(loads, "the columns of the outer line, which bend between floors under it on their share of facade (p b h2 / 8), and the columns at braced bays, which its overturning moment presses; the sway of a frame without bracing is not calculated; brace_frame and size_foundations take the same wind"));
    if windy && level.is_none() && outer.is_empty() {
        rep.notes.push("no column stands within 1 m of the outline of a floor or roof: none bends under the wind here".into());
    }
    if windy && bays.is_empty() {
        rep.notes.push("the frame has no braces yet, so no column carries wind from them: size the members again after brace_frame".into());
    }
    out.lifts = lifts(m, &td, &out, level);
    if !out.lifts.is_empty() {
        rep.notes.push(format!("{} beams went up or down with the new depths: they lie on their girders, steel and timber ones under the slab, concrete ones flush with its top", out.lifts.len()));
    }
    if out.swaps.is_empty() {
        let why = if rep
            .notes
            .iter()
            .any(|n| n.contains("past the section table"))
        {
            rep.notes.join("; ")
        } else {
            rep.lines.join("; ")
        };
        let why = format!("nothing to change: every member passes the rule already or no table section does. {why}");
        return Err(lost_first(&td.notes, why));
    }
    Ok((out, rep))
}

/// How far every beam that lies on top of others (purlins on rafters) moves so that it lies on
/// them with the new sections. A beam framed in between, nearer to flush, stays. A beam that
/// carries a slab on the sized `level` and reaches into it ends up flush with its top in concrete, under it else.
fn lifts(m: &Model, td: &TakeDown, f: &Frame, level: Option<i64>) -> Vec<(i64, f64)> {
    let depth = |u: &Unit| {
        let new = f.swaps.iter().find(|s| s.0 == "beam" && u.ids.contains(&s.1));
        new.map_or(u.h, |s| f.types[s.2].1.size().1)
    };
    // height of the middle of a beam of depth `h` above its line
    let mid_up = |u: &Unit, h: f64| match u.ids.first().and_then(|id| m.beam(*id).ok()).map(|b| b.zjust) {
        Some(Just::Pos) => -h / 2.0,
        Some(Just::Neg) => h / 2.0,
        _ => 0.0,
    };
    let mut out = vec![];
    // top and underside of the slab a level beam touches; an upstand beam has none
    let slab = |i: usize, u: &Unit| {
        let flat = level.is_none_or(|l| l == u.level) && u.pts.iter().all(|p| (p.2 - u.pts[0].2).abs() < 0.01);
        let z = u.pts[0].2 + mid_up(u, u.h);
        let mid = u.at(u.len() / 2.0);
        let on_it = td.decks.iter().filter(|d| {
            flat
                && d.slab.is_some()
                && (d.by.contains(&i) || at_plan(&d.rings, (mid.0, mid.1), 0.05))
        });
        on_it
            .map(|d| (d.top, d.top - d.thick))
            .find(|(top, low)| z <= *top && z + u.h / 2.0 >= low - 0.08)
    };
    for (i, u) in td.units.iter().enumerate().filter(|(_, u)| u.kind == Kind::Beam && !u.on.is_empty()) {
        if let Some((top, low)) = slab(i, u) {
            let face = if u.stuff == Stuff::Concrete { top } else { low };
            let v = ((face - depth(u) / 2.0 - mid_up(u, depth(u)) - u.pts[0].2) * 1000.0).round() / 1000.0;
            if v.abs() > 0.005 {
                out.extend(u.ids.iter().map(|id| (*id, v)));
            }
            continue;
        }
        let mut up: Option<f64> = None;
        let mut all = true;
        for (s, j, t) in &u.on {
            let o = &td.units[*j];
            let lines = u.at(*s).2 - o.at(*t).2;
            let dz = lines + mid_up(u, u.h) - mid_up(o, o.h);
            let (flush, top) = ((o.h - u.h) / 2.0, (o.h + u.h) / 2.0);
            if o.kind != Kind::Beam || dz < 0.08 || (dz - top).abs() >= (dz - flush).abs() {
                all = false;
                break;
            }
            let need = (depth(o) + depth(u)) / 2.0 - (lines + mid_up(u, depth(u)) - mid_up(o, depth(o)));
            up = Some(up.map_or(need, |v| v.max(need)));
        }
        if let Some(v) = up.filter(|v| all && v.abs() > 0.005) {
            let v = (v * 1000.0).round() / 1000.0;
            out.extend(u.ids.iter().map(|id| (*id, v)));
        }
    }
    out
}

pub(super) fn brace_frame_of(
    m: &Model,
    pattern: &str,
    rect: Option<Option<(P2, P2)>>,
    given: Option<f64>,
) -> Result<(Frame, Report), String> {
    let loads = Loads {
        wind: given,
        ..Loads::default()
    };
    let td = take_down(m, &loads);
    let ext = wind::Ext::of(&td);
    let Found {
        braces,
        walls,
        doors,
        notes,
    } = match rect {
        Some(r) => core(&td, r).map_err(|why| lost_first(&td.notes, why))?,
        None => stiffen(m, &td, pattern).map_err(|why| lost_first(&td.notes, why))?,
    };
    if braces.is_empty() && walls.is_empty() {
        return Err(lost_first(
            &td.notes,
            format!("nothing to add: {}", notes.join("; ")),
        ));
    }
    let z = levels(m);
    let lz = |l: i64| z.get(&l).copied().unwrap_or(0.0);
    let lost = td
        .notes
        .iter()
        .filter(|n| n.starts_with(NOT_CARRIED))
        .cloned();
    let notes = lost.chain(notes).collect();
    let (mut out, mut rep) = (
        Frame::default(),
        Report {
            notes,
            ..Default::default()
        },
    );
    let long = |b: &(P, P, i64, Stuff, bool)| {
        ((b.1 .0 - b.0 .0).powi(2) + (b.1 .1 - b.0 .1).powi(2) + (b.1 .2 - b.0 .2).powi(2)).sqrt()
    };
    for roof in [false, true] {
        for st in [Stuff::Steel, Stuff::Timber] {
            let mine: Vec<_> = braces.iter().filter(|b| b.4 == roof && (b.3 == st)).collect();
            let Some(l) = mine.iter().map(|b| long(b)).reduce(f64::max) else { continue };
            let pieces: Vec<(P, P)> = mine.iter().map(|b| (b.0, b.1)).collect();
            let force = ext.as_ref().map_or(0.0, |e| wind::brace_force(e, &loads, roof, &pieces));
            let s = size::brace_loaded(st, l, force);
            let used = size::brace_use(st, &s.1, l, force);
            let bh = s.1.size().0.max(s.1.size().1);
            let name = s.0.clone();
            let t = out.type_at(s);
            let (mut n, mut moved, mut cut) = (0, vec![], 0);
            for (a, b, level, _, _) in mine {
                let e = lz(*level);
                let c = clear(&td, *a, *b, bh, roof);
                moved.extend(c.moved);
                cut += c.split;
                for (p, q) in c.pieces {
                    n += 1;
                    let mut sp = brace_spec(m, *level, (p.0, p.1, p.2 - e), (q.0, q.1, q.2 - e), BRACE_SNAP);
                    // an end that was lifted off its member's axis must not snap back onto it
                    let off = |x: P, y: P| (x.0 - y.0).hypot(x.1 - y.1) < 1e-6 && (x.2 - y.2).abs() > 1e-6;
                    if off(p, *a) || off(p, *b) {
                        sp.start = None;
                    }
                    if off(q, *a) || off(q, *b) {
                        sp.end = None;
                    }
                    out.braces.push((sp, t));
                }
            }
            let kn = if force > 0.0 { format!(", up to {force:.0} kN from the wind") } else { String::new() };
            rep.lines.push(format!("{n} {} braces {name} up to {l:.1} m{kn}", if roof { "roof plane" } else { "wall" }));
            if used > 1.0 {
                rep.notes.push(format!("the braces {name} are past the section table ({:.0} %): brace more bays or shorten the diagonals", used * 100.0));
            }
            if !moved.is_empty() {
                let by = moved.iter().fold(0.0f64, |a, d| a.max(d.abs())) * 1000.0;
                rep.notes.push(format!("{} braces would pass through beams between their ends: they lie in a plane of their own up to {by:.0} mm {} the beams", moved.len(), if moved[0] < 0.0 { "below" } else { "above" }));
            }
            if cut > 0 {
                rep.notes.push(format!("{cut} braces are split where they cross a beam: each piece is straight and ends on the beam's axis with its own connection"));
            }
        }
    }
    for (a, b, foot, height, t, level) in &walls {
        let s = WallSpec { a: *a, b: *b, level: *level, base_offset: foot - lz(*level), height: *height, wall_type: 0, offset0: None };
        out.walls.push((s, *t));
    }
    if let Some(t) = walls.iter().map(|w| w.4).reduce(f64::max) {
        rep.lines.push(format!("{} concrete walls up to {:.0} mm through all storeys", walls.len(), t * 1000.0));
    }
    for (w, along, width, height) in doors {
        out.doors.push((w, OpeningSpec { along, width, sill: 0.0, height, kind: "door".into() }));
    }
    rep.assumed.push("placement rule: two lines per direction on the outer columns, clear of doors and windows, through all storeys; braces by slenderness (steel 180, timber 150), walls at least 200 mm and storey height / 25; earthquake was not calculated".into());
    let used = if braces.is_empty() {
        "no member: only shear walls were made, by their thickness rule, and walls and cores are not checked for wind"
    } else {
        "the braces (the shear of the wind above each panel, shared by the braced bays of its direction in that storey, one diagonal carrying all of it; the end panels of a roof truss half of the wind on the roof and the upper half of the columns); braces that stand already are not counted; shear walls and cores keep their thickness rule and are not checked for wind"
    };
    rep.assumed.push(wind::assumed(&loads, used));
    Ok((out, rep))
}

fn levels(m: &Model) -> HashMap<i64, f64> {
    m.level_list().unwrap_or_default().into_iter().map(|l| (l.0, l.2)).collect()
}

/// Height of the terrain at a point, the highest of those there.
pub(super) fn ground(m: &Model, at: P2) -> Option<f64> {
    let z = m
        .toposolids()
        .ok()?
        .into_iter()
        .filter_map(|t| m.topo_built_shared(t.0).ok()?.tin.z_at(v2(at.0, at.1)));
    z.reduce(f64::max)
}

/// The outline `e` metres outside a convex one.
fn grown(r: &[P2], e: f64) -> Vec<P2> {
    let n = r.len();
    let normal = |a: P2, b: P2| {
        let l = (b.0 - a.0).hypot(b.1 - a.1).max(1e-9);
        ((b.1 - a.1) / l, -(b.0 - a.0) / l)
    };
    (0..n)
        .map(|k| {
            let (p, v, q) = (r[(k + n - 1) % n], r[k], r[(k + 1) % n]);
            let (a, b) = (normal(p, v), normal(v, q));
            let s = (1.0 + a.0 * b.0 + a.1 * b.1).max(0.2);
            let at = |x: f64| (x * 1000.0).round() / 1000.0;
            (at(v.0 + (a.0 + b.0) / s * e), at(v.1 + (a.1 + b.1) / s * e))
        })
        .collect()
}

struct Post<'a> {
    u: &'a Unit,
    at: P2,
    n: f64,
    side: f64,
    /// What stands on the concrete: the column, in steel the foot plate around it.
    foot: f64,
    /// Depth of a pad of that side.
    depth: f64,
    /// From the column foot down to the underside the cover asks for.
    down: f64,
    /// What wind lifts it by beyond the weight that stands on it, kN; `held`: the pad holds it.
    up: f64,
    held: bool,
}

/// Column bases grouped by pads that would overlap.
fn clusters(posts: &[Post]) -> Vec<Vec<usize>> {
    let mut of: Vec<usize> = (0..posts.len()).collect();
    for i in 0..posts.len() {
        for j in 0..i {
            let (a, b) = (&posts[i], &posts[j]);
            let reach = (a.side + b.side) / 2.0 + 0.05;
            if (a.at.0 - b.at.0).abs() < reach && (a.at.1 - b.at.1).abs() < reach {
                let (x, y) = (of[i], of[j]);
                of.iter_mut().filter(|v| **v == x).for_each(|v| *v = y);
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, k) in of.into_iter().enumerate() {
        out.entry(k).or_default().push(i);
    }
    out.into_values().collect()
}

fn round_to(v: f64, step: f64) -> f64 {
    ((v / step).round() * step * 1e6).round() / 1e6
}

/// Lines that repeat as one with their count.
fn counted(lines: Vec<String>) -> Vec<String> {
    let mut n: BTreeMap<String, usize> = BTreeMap::new();
    for l in lines {
        *n.entry(l).or_default() += 1;
    }
    n.into_iter().map(|(l, n)| format!("{n} x {l}")).collect()
}

fn found(m: &Model, kind: &str, soil: f64, cover: f64, pile: (f64, f64), loads: &Loads) -> Result<(Frame, Report), String> {
    let td = take_down(m, loads);
    let q = loads.q();
    let ext = wind::Ext::of(&td);
    let bays = if q > 0.0 { wind::braced(m) } else { vec![] };
    let turned = |u: &Unit| ext.as_ref().filter(|_| q > 0.0).map_or(0.0, |e| wind::push_pull(e, q, &bays, (u.pts[0].0, u.pts[0].1), u.pts[0].2));
    // only what surely stands there holds a lift: the frame and its floors, no finishes, no roofing
    let bare = Loads { dead: 0.0, live: 0.0, roof: 0.0, own_only: true, ..*loads };
    let weights = (q > 0.0).then(|| (take_down(m, &bare), take_down(m, &Loads { roof: 1.0, ..bare })));
    let lifted = |u: &Unit| {
        let Some((own, roofed)) = &weights else { return 0.0 };
        let on = |t: &TakeDown| t.of(Kind::Column, u.ids[0]).map_or(0.0, |x| x.total());
        let (hold, area) = (on(own), (on(roofed) - on(own)).max(0.0));
        ((loads.lift.unwrap_or(0.0) * area + turned(u)) * loads.factor - hold).max(0.0)
    };
    let z = levels(m);
    let lz = |l: i64| z.get(&l).copied().unwrap_or(0.0);
    let ids = |sql: &str| sql_rows(m, sql, |r| r.get::<_, i64>(0)).into_iter().collect::<HashSet<_>>();
    let padded = ids("SELECT col FROM iso_footing WHERE col IS NOT NULL");
    let strung = ids("SELECT wall FROM strip_footing WHERE wall IS NOT NULL");
    let mut slabs: Vec<Vec<P2>> = vec![];
    for id in ids("SELECT id FROM raft") {
        slabs.push(m.raft(id).map_err(|e| e.to_string())?.ring);
    }
    // a combined footing has no host: it is an oblong the columns stand in
    let combined: Vec<[f64; 5]> = sql_rows(m, "SELECT ax, ay, bx, by, width FROM strip_footing WHERE wall IS NULL", |r| {
        Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])
    });
    let on_strip = |p: P2| {
        combined.iter().any(|s| {
            let (d, v) = ((s[2] - s[0], s[3] - s[1]), (p.0 - s[0], p.1 - s[1]));
            let l = d.0.hypot(d.1).max(1e-9);
            let (along, off) = ((v.0 * d.0 + v.1 * d.1) / l, (v.0 * d.1 - v.1 * d.0) / l);
            along > -0.1 && along < l + 0.1 && off.abs() <= s[4] / 2.0
        })
    };
    let founded = |u: &Unit| {
        let a = u.at(u.len() / 2.0);
        let p = (a.0, a.1);
        let hosted = if u.kind == Kind::Column {
            padded.contains(&u.ids[0]) || on_strip(p)
        } else {
            strung.contains(&u.ids[0])
        };
        hosted
            || slabs
                .iter()
                .any(|r| at_plan(std::slice::from_ref(r), p, 0.05))
    };
    let all = td.bases();
    let bases: Vec<&Unit> = all.iter().copied().filter(|u| !founded(u)).collect();
    let skipped = all.len() - bases.len();
    if bases.is_empty() {
        let why = if all.is_empty() {
            "no column or bearing wall (140 mm or thicker) reaches the ground".into()
        } else {
            founded_text(skipped)
        };
        return Err(lost_first(&td.notes, why));
    }
    let (mut out, mut rep) = (
        Frame::default(),
        Report {
            notes: td.notes.clone(),
            ..Default::default()
        },
    );
    if let Some(w) = flat_slabs(&td) {
        rep.notes.insert(0, w);
    }
    rep.skipped = skipped;
    let mut slope = false;
    let mut depth_at = |p: P2, foot: f64| {
        let g = ground(m, p);
        slope |= g.is_some_and(|g| (g - foot).abs() > 0.2);
        (foot - g.unwrap_or(foot) + cover).clamp(0.0, 6.0)
    };
    let posts: Vec<Post> = bases
        .iter()
        .filter(|u| u.kind == Kind::Column)
        .map(|u| {
            let f = u.pts[0];
            let n = u.design() + turned(u);
            let foot = u.b.max(u.h) + if u.stuff == Stuff::Steel { 0.3 } else { 0.0 };
            let up = lifted(u);
            let pad = wind::pad_held(n, up, soil, foot);
            let (side, depth) = pad.unwrap_or_else(|| size::pad(n, soil, foot));
            Post { u, at: (f.0, f.1), n, foot, side, depth, down: depth_at((f.0, f.1), f.2), up, held: pad.is_some() }
        })
        .collect();
    let walls: Vec<&Unit> = bases.iter().copied().filter(|u| u.kind == Kind::Wall).collect();
    let per_metre = |u: &Unit| u.design() / u.len().max(0.1);
    let spots: Vec<P2> = posts.iter().map(|p| p.at).chain(walls.iter().flat_map(|w| w.pts.iter().map(|p| (p.0, p.1)))).collect();
    let outline = hull(&spots);
    let plan = if outline.len() < 3 { 0.0 } else { ring_area(&outline) };
    let spread: f64 = posts.iter().map(|p| p.side * p.side).sum::<f64>() + walls.iter().map(|w| size::strip(per_metre(w), soil, w.b).0 * w.len()).sum::<f64>();
    let total: f64 = bases.iter().map(|u| u.total()).sum();
    let kind = match kind {
        "auto" if soil < 75.0 => "pile_cap",
        "auto" if plan > 20.0 && spread > 0.5 * plan => "raft",
        "auto" => "pad",
        k => k,
    };
    rep.assumed.push(format!("soil bears {soil:.0} kPa, the foundation's own weight is a tenth of the load; underside at least {cover:.2} m below the ground"));
    let mut lines = vec![];
    match kind {
        "raft" => {
            if plan <= 0.0 {
                return Err("a raft needs supports that span an area: take pads or strips for one line of columns".into());
            }
            let foot = bases.iter().map(|u| u.pts[0].2).fold(f64::INFINITY, f64::min);
            let high = bases.iter().map(|u| u.pts[0].2).fold(f64::NEG_INFINITY, f64::max);
            if high - foot > 0.3 {
                rep.notes.push(format!("the feet differ by {:.2} m in height: the raft lies under the lowest, check the others", high - foot));
            }
            let ring = grown(&outline, 0.5);
            let span = (plan / bases.len() as f64).sqrt();
            let t = round_to((span / 14.0).clamp(0.3, 1.5), 0.05);
            let p = total / ring_area(&ring);
            lines.push(format!("raft {:.0} m2, {:.0} mm thick, {p:.0} kPa on the soil", ring_area(&ring), t * 1000.0));
            if 1.1 * p > soil {
                rep.notes.push(format!("the raft presses {p:.0} kPa and the soil bears {soil:.0}: take kind pile_cap or a larger outline"));
            }
            let level = bases[0].level;
            let edge = round_to((cover - t).max(0.0), 0.05);
            let (edge_width, edge_depth) = if edge >= 0.1 { (0.5, edge) } else { (0.0, 0.0) };
            // a slab on grade already there fills the same space as the raft
            let under: Vec<i64> = sql_rows(
                m,
                &format!(
                    "SELECT s.id FROM slab s JOIN level l ON l.id=s.level WHERE l.elevation+s.offset>{} AND l.elevation+s.offset<={} ORDER BY s.id",
                    foot - t,
                    foot + 0.05
                ),
                |r| r.get(0),
            );
            if !under.is_empty() {
                let which = under.iter().map(|i| format!("slab {i}")).collect::<Vec<_>>().join(", ");
                rep.notes.push(format!("the raft overlaps {which}, so that concrete is counted twice: delete the slab on grade, or lower the raft and lengthen the columns"));
            }
            out.rafts.push(RaftSpec { level, ring, thickness: t, edge_width, edge_depth, top_offset: foot - lz(level), material: CONCRETE.into() });
            rep.assumed.push("raft thickness: support spacing / 14, 0.3 m at least".into());
        }
        "pile_cap" => {
            let (d, l) = pile;
            let each = size::pile_load(d, l);
            rep.assumed.push(format!("bored piles of {d:.2} m, {l:.1} m long, {each:.0} kN each (shaft 40 kPa, foot 1500 kPa, half of the sum), 3 diameters apart"));
            for p in &posts {
                let (r, c) = size::pile_grid(p.n, each);
                let (w, b) = (
                    (c - 1) as f64 * 3.0 * d + 2.0 * d,
                    (r - 1) as f64 * 3.0 * d + 2.0 * d,
                );
                let axes: Vec<(f64, f64)> = (0..r)
                    .flat_map(|i| {
                        (0..c).map(move |j| {
                            (
                                (j as f64 - (c - 1) as f64 / 2.0) * 3.0 * d,
                                (i as f64 - (r - 1) as f64 / 2.0) * 3.0 * d,
                            )
                        })
                    })
                    .collect();
                let (w, b) = (w.max(p.foot + 0.2), b.max(p.foot + 0.2));
                let least = round_to((1.5 * d).max(0.6), 0.05);
                let h = size::cap_depth(size::factored(p.n), p.foot, &axes, (w, b), least)
                    .ok_or_else(|| {
                        too_deep(
                            "a pile cap",
                            p.n,
                            "use thicker or longer piles, or more columns",
                        )
                    })?;
                let rot = m.column(p.u.ids[0]).map(|c| c.rotation).unwrap_or(0.0);
                out.pads.push(pad_spec(p, w, b, h));
                let deep = p.down.max(h);
                let top = p.u.pts[0].2 - deep - lz(p.u.level);
                for v in &axes {
                    let at = (
                        p.at.0 + v.0 * rot.cos() - v.1 * rot.sin(),
                        p.at.1 + v.0 * rot.sin() + v.1 * rot.cos(),
                    );
                    out.pads.push(pile_spec(p.u.level, at, d, l, top));
                }
                lines.push(format!("cap {w:.1} x {b:.1} x {h:.2} m on {} piles", r * c));
            }
            for w in &walls {
                let deep = wall_depth(w, &mut depth_at, 0.5);
                let width = round_to((2.0 * d).max(w.b + 0.2), 0.1);
                out.strips.push(strip_spec(w, width, deep));
                let n = ((1.1 * w.design() / each).ceil() as usize).max((w.len() / 4.0).ceil() as usize + 1).max(2);
                let edge = (d / 2.0 + 0.1).min(w.len() / 4.0);
                for k in 0..n {
                    let a = w.at(edge + (w.len() - 2.0 * edge) * k as f64 / (n - 1) as f64);
                    out.pads.push(pile_spec(w.level, (a.0, a.1), d, l, w.pts[0].2 - deep - lz(w.level)));
                }
                lines.push(format!("ground beam {width:.1} x {deep:.2} m on piles under a wall"));
            }
        }
        _ => {
            for g in clusters(&posts) {
                let first = &posts[g[0]];
                if g.len() == 1 {
                    let (side, h) = (first.side, first.depth);
                    if h > size::DEEPEST {
                        return Err(too_deep("a pad", first.n, "use kind raft or pile_cap"));
                    }
                    out.pads.push(pad_spec(first, side, side, h));
                    lines.push(format!("pad {side:.1} x {side:.1} x {h:.2} m"));
                    continue;
                }
                // pads that run into each other become one footing
                let at: Vec<P2> = g.iter().map(|i| posts[*i].at).collect();
                let far = at.iter().copied().max_by(|a, b| {
                    let k = |p: &P2| (p.0 - at[0].0).hypot(p.1 - at[0].1);
                    k(a).total_cmp(&k(b))
                });
                let a = far.unwrap_or(at[0]);
                let b = at.iter().copied().max_by(|p, q| (p.0 - a.0).hypot(p.1 - a.1).total_cmp(&(q.0 - a.0).hypot(q.1 - a.1))).unwrap_or(a);
                let l = (b.0 - a.0).hypot(b.1 - a.1).max(0.01);
                let u = ((b.0 - a.0) / l, (b.1 - a.1) / l);
                let off = at.iter().map(|p| ((p.0 - a.0) * u.1 - (p.1 - a.1) * u.0).abs()).fold(0.0, f64::max);
                let n: f64 = g.iter().map(|i| posts[*i].n).sum();
                let e = g.iter().map(|i| posts[*i].side).fold(0.0, f64::max) / 2.0;
                let deep = g.iter().map(|i| posts[*i].down).fold(0.0, f64::max);
                let size_of = g.iter().map(|i| posts[*i].foot).fold(0.0, f64::max);
                let len = l + 2.0 * e;
                let along: Vec<(f64, f64)> = g.iter().map(|i| &posts[*i]).map(|p| ((p.at.0 - a.0) * u.0 + (p.at.1 - a.1) * u.1 + e, p.n)).collect();
                let peak = size::peak_factor(len, &along);
                let width = round_to(
                    (1.1 * n * peak / soil / len).max(size_of + 0.3) + 2.0 * off + 0.049,
                    0.1,
                );
                let across =
                    size::pad_depth(width, size_of, size::factored(n * peak * width / len));
                let loaded: Vec<(f64, f64, f64)> = along
                    .iter()
                    .zip(&g)
                    .map(|(c, i)| (c.0, size::factored(c.1), posts[*i].foot))
                    .collect();
                let shear = across.max(size::long_depth(len, width, &loaded, off));
                if shear > size::DEEPEST {
                    return Err(too_deep(
                        "a combined footing",
                        n,
                        "use kind raft or pile_cap",
                    ));
                }
                let depth = round_to(shear.max(0.5).max(deep), 0.05);
                out.strips.push(StripFootingSpec {
                    level: first.u.level,
                    wall: None,
                    a: (a.0 - u.0 * e, a.1 - u.1 * e),
                    b: (b.0 + u.0 * e, b.1 + u.1 * e),
                    bulge: 0.0,
                    width,
                    depth,
                    ecc: 0.0,
                    top_offset: first.u.pts[0].2 - lz(first.u.level),
                    material: CONCRETE.into(),
                });
                lines.push(format!("combined footing {len:.1} x {width:.1} x {depth:.2} m under {} columns", g.len()));
            }
            for w in &walls {
                let (width, d) = size::strip(per_metre(w), soil, w.b);
                if d > size::DEEPEST {
                    return Err(too_deep("a strip", w.design(), "use kind raft or pile_cap"));
                }
                let deep = wall_depth(w, &mut depth_at, d);
                out.strips.push(strip_spec(w, width, deep));
                lines.push(format!("strip {width:.1} x {deep:.2} m under a wall"));
            }
            rep.assumed.push("pad side: root of 1.1 N / soil, 0.1 m steps; depth: half of what it stands out beyond the column, 0.4 m at least; strips the same per metre".into());
            if plan > 20.0 && spread > 0.5 * plan {
                rep.notes.push("the footings cover more than half of the plan: a raft may serve better".into());
            }
        }
    }
    if slope {
        rep.notes.push("the undersides follow the terrain: each column foot stands on a pedestal down to its own pad".into());
    }
    rep.lines = counted(lines);
    rep.lines.push(format!("{total:.0} kN on the soil in all, without factors"));
    let lifts: Vec<(usize, &Post)> = posts.iter().enumerate().filter(|p| p.1.up > 0.5).collect();
    if !lifts.is_empty() {
        let worst = lifts.iter().map(|p| p.1.up).fold(0.0, f64::max);
        let alone: HashSet<usize> = clusters(&posts).into_iter().filter(|g| g.len() == 1).map(|g| g[0]).collect();
        let open = lifts.iter().filter(|p| !p.1.held || !alone.contains(&p.0)).count();
        let how = match kind {
            "pile_cap" => "the piles and their cages must take this tension, which their length was not chosen for",
            "raft" => "check that the weight of the raft holds it, and tie the column feet to it",
            _ if open == 0 => "single pads were made heavy enough to hold it by their own weight",
            _ => "not all of it is surely held by the weight of the footings",
        };
        rep.lines.push(format!("wind lifts {} columns by up to {worst:.0} kN beyond the weight they carry: {how}", lifts.len()));
        if kind == "pad" && open > 0 {
            rep.notes.push(format!("{open} columns lift more than their footing surely holds: tie their feet down with anchors or tension piles"));
        }
    }
    if q > 0.0 && bays.is_empty() {
        rep.notes.push("the frame has no braces: the overturning of the wind is not in the foundations, and walls and cores that take it need their own check".into());
    }
    rep.assumed.extend(assumed(loads));
    rep.assumed.push(wind::assumed(loads, "the overturning moment at the feet of the braced bays, which presses the column on one side and lifts it on the other"));
    if q > 0.0 {
        rep.assumed.push(match loads.lift {
            Some(up) => format!("light roofs lift by {up:.2} kN/m2 as given; a lift is held by the weight of the frame and its floors without finishes, live load and roofing, and by the pad (25 kN/m3)"),
            None => "no lift of light roofs is in the result: give wind_up, their net suction in kN/m2; a lift of the braced bays is held by the weight of the frame and its floors without finishes and roofing, and by the pad (25 kN/m3)".into(),
        });
        rep.assumed.push("sliding, shear walls and cores under wind are not checked".into());
    }
    Ok((out, rep))
}

/// How deep a strip under a wall reaches: the rule's depth or the cover below the lowest ground.
fn wall_depth(w: &Unit, at: &mut dyn FnMut(P2, f64) -> f64, least: f64) -> f64 {
    let need = [0.0, 0.5, 1.0].iter().map(|t| w.at(w.len() * t)).map(|p| at((p.0, p.1), p.2)).fold(least, f64::max);
    round_to(need + 0.024, 0.05)
}

fn strip_spec(w: &Unit, width: f64, depth: f64) -> StripFootingSpec {
    StripFootingSpec {
        level: w.level,
        wall: Some(w.ids[0]),
        a: (w.pts[0].0, w.pts[0].1),
        b: (w.pts[1].0, w.pts[1].1),
        bulge: 0.0,
        width,
        depth,
        ecc: 0.0,
        top_offset: 0.0,
        material: CONCRETE.into(),
    }
}

fn too_deep(what: &str, n: f64, instead: &str) -> String {
    format!(
        "{what} under {n:.0} kN would be more than {} m deep for its shear: {instead}",
        size::DEEPEST
    )
}

/// A pad or cap under a column; a pedestal takes up what the cover asks beyond its depth.
fn pad_spec(p: &Post, w: f64, l: f64, h: f64) -> FootingSpec {
    let mut steps = vec![FootingStep { w, l, h }];
    if p.down > h + 0.1 {
        let c = round_to(p.foot + if p.u.stuff == Stuff::Steel { 0.1 } else { 0.2 }, 0.05);
        steps.push(FootingStep { w: c.min(w), l: c.min(l), h: round_to(p.down - h, 0.01) });
    }
    FootingSpec {
        level: p.u.level,
        column: Some(p.u.ids[0]),
        at: (0.0, 0.0),
        rotation: 0.0,
        round: false,
        steps,
        top_offset: 0.0,
        material: CONCRETE.into(),
    }
}

fn pile_spec(level: i64, at: P2, d: f64, l: f64, top: f64) -> FootingSpec {
    FootingSpec {
        level,
        column: None,
        at,
        rotation: 0.0,
        round: true,
        steps: vec![FootingStep { w: d, l: d, h: l }],
        top_offset: round_to(top, 0.001),
        material: CONCRETE.into(),
    }
}

fn join(m: &Model, level: Option<i64>, precast: bool) -> Result<(Frame, Report), String> {
    let j = m.conn_frame(level, precast).map_err(|e| e.to_string())?;
    let left: Vec<String> = j.left.iter().map(|(why, n)| format!("{n} ends left: {why}")).collect();
    if j.specs.is_empty() {
        let why = if left.is_empty() { "no free member end meets another member, or every node has its connection".to_string() } else { left.join("; ") };
        return Err(why);
    }
    let lines = counted(j.specs.iter().map(|s| s.kind.key().to_string()).collect());
    let mut rep = Report { lines, notes: left, ..Default::default() };
    rep.assumed.push("kinds by the materials and the way the members meet; plates, bolts and welds by detailing rules, member forces were not checked".into());
    Ok((Frame { joints: j.specs, ..Default::default() }, rep))
}

/// Straight bars along a member.
fn long(pos: LongPos, count: usize) -> RebarLayout {
    RebarLayout::Long { pos, count, shape: ShapeCode::Straight, hooks: (Hook::None, Hook::None), leg: 0.0 }
}

fn ties(end: f64, end_s: f64, mid_s: f64) -> RebarLayout {
    let down = |v: f64| ((v / 0.025 + 1e-6).floor() * 0.025).max(0.05);
    RebarLayout::Stirrup { rule: PathLayout::Zones { end, end_s: down(end_s), mid_s: down(mid_s) }, hook: Hook::H135 }
}

fn area(faces: Faces, spacing: f64) -> RebarLayout {
    RebarLayout::Area { faces, angle: 0.0, spacing, minor_type: 0, minor_spacing: spacing }
}

/// Kinds `reinforce_members` takes and the host kind of their sets.
const PARTS: [&str; 5] = ["beams", "columns", "slabs", "walls", "foundations"];

fn reinforce(m: &Model, parts: &[String], level: Option<i64>, loads: &Loads, pile: Option<f64>) -> Result<(Frame, Report), String> {
    let td = take_down(m, loads);
    let f = loads.factor;
    let have: HashSet<(String, i64)> =
        sql_rows(m, "SELECT DISTINCT host_kind, host FROM rebar_set", |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .into_iter()
        .collect();
    let left = std::cell::RefCell::new(HashSet::new());
    let free = |kind: &str, id: i64| {
        let free = !have.contains(&(kind.to_string(), id));
        if !free {
            left.borrow_mut().insert((kind.to_string(), id));
        }
        free
    };
    let here = |l: i64| level.is_none_or(|x| x == l);
    let want = |p: &str| parts.iter().any(|x| x == p);
    let (mut out, mut rep) = (Frame::default(), Report { notes: td.notes.clone(), assumed: assumed(loads), ..Default::default() });
    let (mut lines, mut seen) = (vec![], 0usize);
    if let Some(w) = flat_slabs(&td) {
        rep.notes.insert(0, w);
    }
    for u in td
        .units
        .iter()
        .filter(|u| u.stuff == Stuff::Concrete && here(u.level))
    {
        for id in &u.ids {
            match u.kind {
                Kind::Column if want("columns") => {
                    seen += 1;
                    if !free("column", *id) {
                        continue;
                    }
                    let c = m.column(*id).map_err(|e| e.to_string())?;
                    let shape = shape_of(m, c.member_type);
                    // a round column has 0.785 of the area of the square around it
                    let round = matches!(shape, Some(MemberShape::Circle { .. }));
                    let h = if round {
                        u.h * std::f64::consts::FRAC_PI_4
                    } else {
                        u.h
                    };
                    let (k, mm) = size::column_bars(u.b, h, u.design() * f);
                    if (4 * k - 4) as f64 * size::bar_area(mm)
                        < size::column_steel(u.b, h, u.design() * f) * 0.98
                    {
                        rep.notes.push(format!(
                            "column:{id} needs more steel than fits: give it a larger section"
                        ));
                    }
                    let count = if matches!(shape, Some(MemberShape::Circle { .. })) { (4 * k - 4).max(6) } else { k };
                    let tie = if mm > 28 { 10 } else { 8 };
                    let (least, d) = (u.b.min(u.h), mm as f64 / 1000.0);
                    let mid = (15.0 * d).min(least).min(0.3);
                    out.bars.push(Bars { host: ("column", *id), mm, layout: long(LongPos::Perimeter, count) });
                    out.bars.push(Bars { host: ("column", *id), mm: tie, layout: ties((u.len() / 6.0).max(u.b.max(u.h)).min(u.len() / 3.0), mid * 0.6, mid) });
                    lines.push(format!("column {:.0} x {:.0}: {} D{mm}, ties D{tie} at {:.0} mm", u.b * 1e3, u.h * 1e3, if count == k { 4 * k - 4 } else { count }, (mid / 0.025).floor() * 25.0));
                    *rep.volume.entry("column").or_default() += u.b * u.h * u.len();
                }
                Kind::Beam if want("beams") => {
                    seen += 1;
                    if !free("beam", *id) {
                        continue;
                    }
                    let spans = u.spans();
                    let worst = |c: bool| spans.iter().filter(|s| s.cantilever == c).map(|s| s.m * f).fold(0.0, f64::max);
                    let eff = (u.h - 0.06).max(0.1);
                    let least = 0.0015 * u.b * eff;
                    let below = size::steel_for(worst(false), eff).max(least);
                    // half of the span moment over the supports, or all of a cantilever's
                    let above = size::steel_for((worst(false) / 2.0).max(u.support_moment() * f).max(worst(true)), eff).max(least);
                    let ((n, mm), (nt, mt)) = (size::beam_bars(below, u.b), size::beam_bars(above, u.b));
                    if n as f64 * size::bar_area(mm) < below * 0.98 || nt as f64 * size::bar_area(mt) < above * 0.98 {
                        rep.notes.push(format!("beam:{id} needs more bars than one layer holds: make it deeper or wider"));
                    }
                    let l = u.len() / u.ids.len() as f64;
                    out.bars.push(Bars { host: ("beam", *id), mm, layout: long(LongPos::Bottom, n) });
                    out.bars.push(Bars { host: ("beam", *id), mm: mt, layout: long(LongPos::Top, nt) });
                    if u.h > 0.7 {
                        out.bars.push(Bars { host: ("beam", *id), mm: 12, layout: long(LongPos::Sides, 2) });
                    }
                    let shear = spans.iter().map(|s| s.v * f).fold(0.0, f64::max);
                    let links = match size::stirrups(shear, u.b, eff) {
                        Some((tie, sp)) => {
                            let ends = sp.min((eff / 2.0).min(0.15));
                            out.bars.push(Bars { host: ("beam", *id), mm: tie, layout: ties(l / 4.0, ends, sp.min((0.75 * eff).min(0.25))) });
                            format!("stirrups D{tie} at {:.0} mm", ends * 1e3)
                        }
                        None => {
                            rep.notes.insert(0, format!("beam:{id} gets no stirrups: {shear:.0} kN of shear is more than its concrete or D12 at 75 mm can take, the section is too small: make it deeper or wider"));
                            "no stirrups".to_string()
                        }
                    };
                    let worst_m = spans
                        .iter()
                        .map(|s| s.m * f)
                        .fold(u.support_moment() * f, f64::max);
                    // no length: the depth rule l/h must not hide an overload
                    let all = size::Demand {
                        l: 0.0,
                        m: worst_m,
                        v: shear,
                        ..Default::default()
                    };
                    let (used, by) =
                        size::use_of(u.stuff, &MemberShape::Rect { b: u.b, h: u.h }, &all);
                    if used > 1.0 {
                        rep.notes.insert(0, format!("beam:{id} is too small for its load ({by} {:.0} %): make it deeper or wider", used * 100.0));
                    }
                    lines.push(format!(
                        "beam {:.0} x {:.0}: {n} D{mm} below, {nt} D{mt} above, {links}",
                        u.b * 1e3,
                        u.h * 1e3
                    ));
                    *rep.volume.entry("beam").or_default() += u.b * u.h * l;
                }
                Kind::Wall if want("walls") => {
                    seen += 1;
                    if !free("wall", *id) {
                        continue;
                    }
                    // bars and cover belong to the concrete layer, not to the whole build-up
                    let runs = m.wall_concrete(*id).unwrap_or_default();
                    let thick = match runs[..] {
                        [] => u.b,
                        [(_, own)] => own,
                        _ => {
                            rep.notes.push(format!("wall:{id} has several concrete layers and none is marked as the load-bearing one: no bars were made for it"));
                            continue;
                        }
                    };
                    let (mm, s) = size::mesh((0.0015 * thick).max(0.00039));
                    let mm = mm.max(10);
                    out.bars.push(Bars { host: ("wall", *id), mm, layout: area(Faces::Both, s) });
                    lines.push(format!("wall {:.0} mm: mesh D{mm} at {:.0} mm on both faces", thick * 1e3, s * 1e3));
                    *rep.volume.entry("wall").or_default() += thick * u.h * u.len();
                }
                _ => {}
            }
        }
    }
    if want("slabs") {
        let layers = layers_of(m, "slab_type_layer", "stype");
        let rows: Vec<(i64, i64, i64)> = sql_rows(m, "SELECT id, level, stype FROM slab ORDER BY id", |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        for (id, l, t) in rows {
            let thick: f64 = layers.iter().filter(|x| x.0 == t && stuff(&x.1) == Stuff::Concrete).map(|x| x.2).sum();
            if thick < 0.08 || !here(l) {
                continue;
            }
            seen += 1;
            if !free("slab", id) {
                continue;
            }
            let deck = td.decks.iter().find(|d| d.slab == Some(id));
            let (span, load) = deck.filter(|d| !d.by.is_empty()).map_or((0.0, 0.0), |d| (d.span, d.load));
            let need = size::steel_for(load * f * span * span / 8.0, thick - 0.035);
            let (mm, s) = size::mesh(need.max(0.0015 * thick));
            short(&mut rep, "a slab", mm, s, need);
            if need > 0.015 * thick {
                rep.notes.push(format!("slab:{id} is thin for its span of {span:.1} m ({:.0} mm): thicken it or add beams", thick * 1e3));
            }
            out.bars.push(Bars { host: ("slab", id), mm, layout: area(Faces::Both, s) });
            lines.push(format!("slab {:.0} mm: mesh D{mm} at {:.0} mm on both faces, both ways", thick * 1e3, s * 1e3));
            let net = deck.map_or(0.0, |d| ring_area(&d.rings[0]) - d.rings[1..].iter().map(|r| ring_area(r)).sum::<f64>());
            *rep.volume.entry("slab").or_default() += net * thick;
        }
    }
    if want("foundations") {
        foundation_bars(m, &td, f, pile, &free, &here, &mut out, &mut rep, &mut lines, &mut seen)?;
    }
    rep.skipped = left.borrow().len();
    if out.bars.is_empty() {
        if let Some(n) = rep.notes.iter().find(|n| n.contains(PILE_ARG)) {
            return Err(n.clone());
        }
        if rep.skipped > 0 {
            return Err(skipped_text(rep.skipped));
        }
        return Err(if seen == 0 {
            format!("no concrete {} there", parts.join(", "))
        } else {
            format!("all {seen} concrete elements have reinforcement already")
        });
    }
    rep.lines = counted(lines);
    rep.assumed.push("wind is not in the bars: columns take the axial force of the load take-down only, beams and slabs their span moments (slab meshes by q L2 / 8 on twice the farthest distance to a support, walls standing on a slab and punching not included); pads that hold a lift and piles in tension need bars of their own for it".into());
    if want("foundations") {
        rep.assumed.push("foundations: pads and strips by the cantilever moment of the soil pressure over the outstand, pile caps by the tie of the struts from the column to every pile; meshes of 12 mm bars at least; bars along strips and combined footings are the same mesh, not calculated for spans between columns or piles; piles only with the share of steel that was given, six bars and ties of 8 mm at least; no cage was designed for bending, tension or handling".into());
    }
    rep.assumed.push("bars of 500 MPa steel: beams by M / (0.9 d 435 MPa), above for half the span moment or the moment over a support they continue over, whichever is more; stirrups by the shear with a 45 degree truss; columns 1 % or what the axial force needs; slab meshes by q L2 / 8, walls 0.15 %; 0.15 % at least in beams, slabs and footings; closer ties at the ends of columns and beams".into());
    Ok((out, rep))
}

/// The argument that asks for cages in piles.
const PILE_ARG: &str = "pile_steel";

/// Says when the densest mesh gives less than a foundation needs.
fn short(rep: &mut Report, what: &str, mm: i64, sp: f64, need: f64) {
    let text = format!("{what} needs more steel than one mesh holds: make it deeper");
    if size::bar_area(mm) / sp < need * 0.98 && !rep.notes.contains(&text) {
        rep.notes.push(text);
    }
}

fn shape_of(m: &Model, t: i64) -> Option<MemberShape> {
    m.member_types().ok()?.into_iter().find(|x| x.0 == t).map(|x| x.2)
}

/// Bars of the foundations: pads and caps by the moment of the soil pressure or the strut and tie
/// of the piles, strips across their width, rafts as slabs, bored piles as cages.
#[allow(clippy::too_many_arguments)]
fn foundation_bars(
    m: &Model,
    td: &TakeDown,
    f: f64,
    pile: Option<f64>,
    free: &dyn Fn(&str, i64) -> bool,
    here: &dyn Fn(i64) -> bool,
    out: &mut Frame,
    rep: &mut Report,
    lines: &mut Vec<String>,
    seen: &mut usize,
) -> Result<(), String> {
    let ids = |t: &str| sql_rows(m, &format!("SELECT id FROM {t} ORDER BY id"), |r| r.get::<_, i64>(0));
    let footings: Vec<(i64, FootingSpec)> = ids("iso_footing").into_iter().filter_map(|id| Some((id, m.footing(id).ok()?))).collect();
    let mut bare = 0;
    let is_pile = |s: &FootingSpec| s.round && s.steps.first().is_some_and(|b| b.h >= 4.0 * b.w);
    let piles: Vec<P2> = footings.iter().filter(|(_, s)| is_pile(s)).map(|(_, s)| s.at).collect();
    for (id, s) in &footings {
        let Some(base) = s.steps.first().cloned() else { continue };
        if !here(s.level) {
            continue;
        }
        if is_pile(s) {
            let Some(share) = pile else {
                bare += usize::from(free("pile", *id));
                continue;
            };
            *seen += 1;
            if !free("pile", *id) {
                continue;
            }
            let (len, d) = (s.steps.iter().map(|x| x.h).sum::<f64>(), base.w);
            let cover = m.rebar_covers("pile", *id).unwrap_or_default().iter().find(|c| c.0 == "side").map_or(0.05, |c| c.1);
            let Some((k, mm)) = size::pile_bars(d, share, cover) else {
                rep.notes.push(format!("piles of {d:.2} m have no room for {:.1} % of steel: give less or thicker piles", share * 100.0));
                continue;
            };
            let tie = if mm > 25 { 10 } else { 8 };
            out.bars.push(Bars { host: ("pile", *id), mm, layout: long(LongPos::Perimeter, k) });
            out.bars.push(Bars { host: ("pile", *id), mm: tie, layout: ties((len / 6.0).clamp(d, 2.0), 0.1, 0.2) });
            lines.push(format!("pile {d:.2} x {len:.1} m: {k} D{mm}, ties D{tie} at 100 mm at both ends and 200 mm between"));
            *rep.volume.entry("pile").or_default() += std::f64::consts::PI * d * d / 4.0 * len;
            continue;
        }
        *seen += 1;
        if !free("footing", *id) {
            continue;
        }
        let col = s.column.and_then(|c| td.of(Kind::Column, c));
        let (n, c) = col.map_or((0.0, 0.3), |u| (u.design() * f, u.b.min(u.h)));
        // a cap: the piles that stand under it, in its own axes
        let host = s.column.and_then(|c| m.column(c).ok());
        let under: Vec<P2> = host.map_or(vec![], |c| {
            let turn = |v: P2, r: f64| (v.0 * r.cos() - v.1 * r.sin(), v.0 * r.sin() + v.1 * r.cos());
            let to = turn(s.at, c.rotation);
            let own = |p: &P2| turn((p.0 - c.at.0 - to.0, p.1 - c.at.1 - to.1), -(c.rotation + s.rotation));
            piles.iter().map(own).filter(|v| v.0.abs() <= base.w / 2.0 && v.1.abs() <= base.l / 2.0).collect()
        });
        let (mm, sp, what) = if under.len() >= 2 {
            let (x, y): (Vec<f64>, Vec<f64>) = under.iter().copied().unzip();
            let need = size::cap_steel(n, &x, c, base.h - 0.1, base.l).max(size::cap_steel(n, &y, c, base.h - 0.1, base.w)).max(0.0015 * base.h);
            let (mm, sp) = size::mesh(need);
            short(rep, "a pile cap", mm, sp, need);
            (mm.max(12), sp, format!("cap {:.1} x {:.1} m on {} piles: bottom mesh", base.w, base.l, under.len()))
        } else {
            let out_by = ((base.w.max(base.l) - c) / 2.0).max(0.0);
            let q = n / (base.w * base.l).max(0.01);
            let need = size::steel_for(q * out_by * out_by / 2.0, base.h - 0.07).max(0.0015 * base.h);
            let (mm, sp) = size::mesh(need);
            short(rep, "a footing", mm, sp, need);
            (mm.max(12), sp, format!("footing {:.1} x {:.1} m: bottom mesh", base.w, base.l))
        };
        out.bars.push(Bars { host: ("footing", *id), mm, layout: area(Faces::Bottom, sp) });
        lines.push(format!("{what} D{mm} at {:.0} mm", sp * 1e3));
        *rep.volume.entry("footing").or_default() += s.steps.iter().map(|s| s.w * s.l * s.h).sum::<f64>();
    }
    for id in ids("raft") {
        let s = m.raft(id).map_err(|e| e.to_string())?;
        if !here(s.level) {
            continue;
        }
        *seen += 1;
        if !free("raft", id) {
            continue;
        }
        let a = ring_area(&s.ring);
        let under: Vec<&Unit> = td
            .bases()
            .into_iter()
            .filter(|u| {
                at_plan(
                    std::slice::from_ref(&s.ring),
                    (u.pts[0].0, u.pts[0].1),
                    0.05,
                )
            })
            .collect();
        let cols: Vec<&Unit> = under
            .iter()
            .copied()
            .filter(|u| u.kind == Kind::Column)
            .collect();
        let edge = (0..s.ring.len())
            .map(|k| (s.ring[k], s.ring[(k + 1) % s.ring.len()]))
            .map(|(a, b)| (b.0 - a.0, b.1 - a.1));
        let axis = edge
            .max_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)))
            .unwrap_or((1.0, 0.0));
        let at: Vec<(f64, f64)> = cols.iter().map(|u| (u.pts[0].0, u.pts[0].1)).collect();
        let Some((r, span, narrow)) = size::raft_bay(&at, axis) else {
            rep.notes.insert(0, format!("raft:{id} gets no bars: its columns do not form a grid of two rows both ways, so no bay can be read: an engineer must calculate it"));
            continue;
        };
        let heaviest = cols.iter().map(|u| u.design()).fold(0.0, f64::max) * f;
        let q = under.iter().map(|u| u.total()).sum::<f64>() * f / a.max(0.1);
        let over = size::raft_overhang(&s.ring, &at, axis);
        let moment = size::raft_moment(heaviest, r, q, span, over, narrow);
        let d = s.thickness - 0.07;
        let need = size::steel_for(moment, d).max(0.0015 * s.thickness);
        if need > size::most_mesh() {
            rep.notes.insert(0, format!(
                "raft:{id} gets no bars: it needs {:.0} mm2/m, one mesh of D25 at 100 mm holds {:.0}: make it thicker or have it calculated",
                need * 1e6,
                size::most_mesh() * 1e6
            ));
            continue;
        }
        let (mm, sp) = size::mesh(need);
        let by_wall = if under.iter().any(|u| u.kind == Kind::Wall) { " Walls stand on it: their line load is not calculated." } else { "" };
        rep.notes.insert(0, format!(
            "raft:{id} mesh: an estimate for even soil pressure, M = {moment:.0} kNm/m, the largest of P r / 5, q L2 / 6 and the overhang's cantilever (P = {heaviest:.0} kN, heaviest column; r = {r:.2}; q = {q:.0} kN/m2; L = {span:.1} m, overhang {over:.1} m), the same both ways, so one way may be clearly more than needed.{by_wall}"
        ));
        let mm = mm.max(12);
        out.bars.push(Bars { host: ("raft", id), mm, layout: area(Faces::Both, sp) });
        lines.push(format!("raft {:.0} mm: mesh D{mm} at {:.0} mm on both faces", s.thickness * 1e3, sp * 1e3));
        *rep.volume.entry("raft").or_default() += a * s.thickness;
    }
    // strips: main bars across, from the cantilever moment of the soil pressure under the outstand
    type Row = (i64, i64, Option<i64>, f64, f64, [f64; 4]);
    let strips: Vec<Row> = sql_rows(m, "SELECT id, level, wall, width, depth, ax, ay, bx, by FROM strip_footing ORDER BY id", |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, [r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?]))
    });
    let columns: Vec<&Unit> = td.bases().into_iter().filter(|u| u.kind == Kind::Column).collect();
    for (id, level, wall, width, depth, e) in strips {
        if !here(level) {
            continue;
        }
        *seen += 1;
        if !free("strip_footing", id) {
            continue;
        }
        let len = (e[2] - e[0]).hypot(e[3] - e[1]).max(0.1);
        let (load, thick) = match wall.and_then(|w| td.of(Kind::Wall, w)) {
            Some(u) => (u.design() * f / u.len().max(0.1), u.b),
            None => {
                // a combined footing: the columns that stand in it
                let (d, o) = ((e[2] - e[0]) / len, (e[3] - e[1]) / len);
                let on: Vec<&&Unit> = columns
                    .iter()
                    .filter(|u| {
                        let (vx, vy) = (u.pts[0].0 - e[0], u.pts[0].1 - e[1]);
                        let (along, off) = (vx * d + vy * o, vx * o - vy * d);
                        along > -0.2 && along < len + 0.2 && off.abs() <= width / 2.0 + 0.1
                    })
                    .collect();
                let along: Vec<(f64, f64)> = on.iter().map(|u| ((u.pts[0].0 - e[0]) * d + (u.pts[0].1 - e[1]) * o, u.design())).collect();
                let peak = size::peak_factor(len, &along);
                (on.iter().map(|u| u.design()).sum::<f64>() * f * peak / len, on.iter().map(|u| u.b.max(u.h)).fold(0.0, f64::max))
            }
        };
        let out_by = ((width - thick) / 2.0).max(0.0);
        let q = load / width.max(0.1);
        let need = size::steel_for(q * out_by * out_by / 2.0, depth - 0.07).max(0.0015 * depth);
        let (mm, sp) = size::mesh(need);
        short(rep, "a strip", mm, sp, need);
        let mm = mm.max(12);
        let layout = RebarLayout::Area { faces: Faces::Bottom, angle: std::f64::consts::FRAC_PI_2, spacing: sp, minor_type: 0, minor_spacing: sp };
        out.bars.push(Bars { host: ("strip_footing", id), mm, layout });
        lines.push(format!("strip {width:.1} x {depth:.2} m: bottom mesh D{mm} at {:.0} mm, main bars across", sp * 1e3));
        *rep.volume.entry("strip_footing").or_default() += width * depth * len;
    }
    if bare > 0 {
        rep.notes.push(format!("{bare} piles get no bars: give {PILE_ARG}, the steel in % of their section that the code of the project or the piling contractor asks for"));
    }
    Ok(())
}

// ---------------------------------------------------------------- tools

/// `key` with any JSON value added to a JSON reply.
fn with_json(text: &str, key: &str, value: &J) -> String {
    match text.trim_end().strip_suffix('}') {
        Some(head) if serde_json::from_str::<J>(text).is_ok() => format!("{head},\"{key}\":{value}}}"),
        _ => text.to_string(),
    }
}

/// The `created` list of a reply with runs of ids written as one (`beam:4..18`): a whole frame
/// makes hundreds, and the list must not push the assumptions past the length of a reply.
fn short_ids(text: &str) -> String {
    const KEY: &str = "\"created\":[";
    let Some(from) = text.find(KEY).map(|i| i + KEY.len()) else { return text.to_string() };
    let Some(len) = text[from..].find(']') else { return text.to_string() };
    let ids: Vec<(&str, i64)> = text[from..from + len]
        .split(',')
        .filter_map(|x| x.trim().trim_matches('"').split_once(':'))
        .filter_map(|(t, i)| Some((t, i.parse().ok()?)))
        .collect();
    if ids.len() < 12 {
        return text.to_string();
    }
    let mut runs: Vec<(&str, i64, i64)> = vec![];
    for (t, i) in ids {
        match runs.last_mut() {
            Some(r) if r.0 == t && r.2 + 1 == i => r.2 = i,
            _ => runs.push((t, i, i)),
        }
    }
    let all: Vec<String> = runs.iter().map(|(t, a, b)| if a == b { format!("{t}:{a}") } else { format!("{t}:{a}..{b}") }).collect();
    format!("{}{}{}", &text[..from], all.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(","), &text[from + len..])
}

/// A load that reaches no support is on the unsafe side: said before all else.
fn lost(note: &str) -> bool {
    note.starts_with(NOT_CARRIED) || note.contains("NOT carried") || note.contains("NOT in this sizing")
}

/// The notes of a reply: lost loads first and never cut, then overloads, eight lines in all.
fn shown(mut v: Vec<String>) -> Vec<String> {
    v.sort_by_key(|n| (!n.starts_with(NOT_CARRIED), !lost(n), !too_small(n)));
    let keep = v.iter().filter(|n| lost(n)).count().max(8);
    cut(v, keep)
}

/// Lines of a list, at most `n` with the count of the rest.
fn cut(mut v: Vec<String>, n: usize) -> Vec<String> {
    if v.len() > n {
        let more = v.len() - n;
        v.truncate(n);
        v.push(format!("and {more} more"));
    }
    v
}

/// The loads a request left to the defaults: (key, value, unit kind), in the order they are said.
pub(super) fn assumed_loads(auto: &Auto) -> Vec<(&'static str, f64)> {
    let l = match auto {
        Auto::Size { loads, .. } | Auto::Found { loads, .. } | Auto::Rebar { loads, .. } => loads,
        _ => return vec![],
    };
    let v: Vec<(&'static str, f64)> = [("dead", l.dead, 1u8), ("live", l.live, 2), ("roof", l.roof, 4)]
        .into_iter()
        .filter(|x| (l.given | l.stored) & x.2 == 0)
        .map(|x| (x.0, x.1))
        .collect();
    v
}

/// The wind a request gave, kN/m2, when the tool sizes for it.
pub(super) fn given_wind(auto: &Auto) -> Option<f64> {
    match auto {
        Auto::Size { loads, .. } | Auto::Found { loads, .. } => loads.wind,
        Auto::Brace { wind, .. } => *wind,
        _ => None,
    }
}

/// The refusal `why`, after the loads that found no support.
fn lost_first(notes: &[String], why: String) -> String {
    let mine = |n: &&String| n.starts_with(NOT_CARRIED) && !why.contains(n.as_str());
    let lost = notes.iter().filter(mine);
    let mut said: Vec<&str> = lost.map(String::as_str).collect();
    said.push(&why);
    said.join(" ")
}

/// A note that says a member, footing or mesh does not carry its load.
fn too_small(note: &str) -> bool {
    const SAYS: [&str; 15] = [
        "too small",
        "past the section table",
        "more steel than",
        "more bars than",
        "make it deeper",
        "thin for its span",
        "gets no bars",
        "have no room for",
        "the raft presses",
        "lift more than",
        "sizes still grew",
        "rest on nothing",
        "must take this tension",
        "check that the weight",
        "not all of it is surely held",
    ];
    SAYS.iter().any(|w| note.contains(w))
}

fn founded_text(n: usize) -> String {
    format!("Columns and walls skipped because they already have foundations: {n}. Sizing of an older version may be too small: delete the old foundations and run again.")
}

fn skipped_text(n: usize) -> String {
    format!("Elements skipped because they already have bars: {n}. Sizing of an older version may be too weak: delete the old reinforcement and run again.")
}

/// What the sizing of members, footings and their bars does not cover, said with the result
/// (the card's `ai.assumed.limits`).
pub(super) const COVERAGE: &str = "Covered: continuity of concrete beams, cantilevers, point loads, stirrups for the shear, foundation slab bars from bays and loads. Not covered: strongly unequal spans, the peak over a column, punching, bending of columns by unequal spans or the frame, a slab continuous over beams, uplift, soft or uneven ground, walls on a foundation slab. An engineer has to check. Also not checked: shear of foundation slabs, deflection of slabs, creep of timber, fire, stability against wind, moments at edge and corner columns. Flat slabs on columns need a punching check.";

pub(super) fn limited(auto: &Auto) -> bool {
    matches!(auto, Auto::Size { .. } | Auto::Found { .. } | Auto::Rebar { .. })
}

/// English text of the note for the journal: assumed loads, then that it is preliminary.
fn assumed_text(auto: &Auto) -> String {
    let parts: Vec<String> = assumed_loads(auto)
        .iter()
        .map(|(k, v)| match *k {
            "dead" => format!("finishes {v} kN/m2"),
            "live" => format!("live {v} kN/m2"),
            _ => format!("roof {v} kN/m2"),
        })
        .collect();
    let rest = match given_wind(auto) {
        Some(q) => format!("Wind {q} kN/m2 as given. No earthquake or crane loads. Preliminary, an engineer has to check."),
        None => "No wind, earthquake or crane loads. Preliminary, an engineer has to check.".into(),
    };
    if parts.is_empty() {
        rest
    } else {
        format!("Assumed: {}. {rest}", parts.join(", "))
    }
}

/// The largest of each over the members of one group.
fn forces_of(what: &str, level: &str, column: bool, stuff: Stuff, s: &MemberShape, demands: &[size::Demand]) -> String {
    let max = |f: fn(&size::Demand) -> f64| demands.iter().map(f).fold(0.0, f64::max);
    if column {
        return format!("{level}: {what}: N = reaction at the foot = {:.0} kN, M = {:.1} kNm", max(|d| d.n), max(|d| d.m));
    }
    let sag = demands.iter().filter_map(|d| size::sag_mm(stuff, s, d)).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x))));
    let sag = sag.map_or("deflection not calculated for concrete".to_string(), |x| format!("deflection {x:.1} mm"));
    format!("{level}: {what}: M = {:.1} kNm, V = reaction at the end of a span (a support between two spans takes both) = {:.1} kN, {sag}", max(|d| d.m), max(|d| d.v))
}

/// Said wherever a filter load acts: earlier versions left these loads out of every result.
pub(super) fn filter_note(n: usize) -> String {
    format!("{n} load(s) entered on a filter act in this result; versions before 2.1.2 left them out, so sizes from those versions must be run again and checked by an engineer")
}

fn call(c: &mut Core, a: &J, cx: &CallCx<'_>, auto: Auto) -> Result<Done, String> {
    let none = |why: String| CmdError::wire(ErrorCode::NoEffect, why);
    let mut auto = auto;
    if let Auto::Size { loads, .. } | Auto::Found { loads, .. } | Auto::Rebar { loads, .. } = &mut auto {
        c.ed.model.set_load_filters(super::modify_plan::load_filters(&c.ed));
        loads.stored = covered(&c.ed.model);
    }
    let (_, mut rep) = auto.work(&c.ed.model).map_err(none)?;
    let sized = !matches!(auto, Auto::Join { .. });
    let limits = limited(&auto);
    let founded = matches!(auto, Auto::Found { .. });
    let takes_floor_loads = matches!(auto, Auto::Size { .. } | Auto::Found { .. } | Auto::Rebar { .. });
    let before: HashSet<i64> = sql_rows(&c.ed.model, "SELECT id FROM rebar_set", |r| r.get(0))
        .into_iter()
        .collect();
    // what the request assumed stays with the plan item and its journal entry
    let mut a = a.clone();
    let why = format!("{} {}", a["why"].as_str().unwrap_or_default().trim(), assumed_text(&auto)).trim().to_string();
    a["why"] = json!(why);
    let mut auto = auto;
    let lost = rep
        .notes
        .iter()
        .filter(|n| n.starts_with(NOT_CARRIED))
        .count();
    let told = Told {
        lost: lost > 0,
        skipped: rep.skipped,
        small: rep.notes.iter().chain(&rep.lines).any(|n| too_small(n)),
    };
    if let Auto::Size { told: t, .. }
    | Auto::Brace { told: t, .. }
    | Auto::Found { told: t, .. }
    | Auto::Rebar { told: t, .. } = &mut auto
    {
        *t = told;
    }
    let mut done = add_op(
        c,
        &a,
        cx,
        PlanOp::Tool(ToolAct::Build(BuildStep::Auto(auto))),
    )?;
    done.reply.text = short_ids(&done.reply.text);
    // said first, ahead of the lists
    if rep.skipped > 0 && done.reply.text.starts_with('{') {
        done.reply.text = format!(
            "{{\"skipped\":{},{}",
            json!(if founded {
                founded_text(rep.skipped)
            } else {
                skipped_text(rep.skipped)
            }),
            &done.reply.text[1..]
        );
    }
    let filtered = c.ed.model.filter_loads_acting();
    let mut put = |k: &str, v: J| done.reply.text = with_json(&done.reply.text, k, &v);
    put("result", json!(cut(rep.lines, 16)));
    if takes_floor_loads && filtered > 0 {
        put("filter_loads", json!(filter_note(filtered)));
    }
    if !rep.forces.is_empty() {
        put("load_case", json!("one case with all assumed loads on at once (own weight, finishes, live, roof, wind where given): M, V, N and reactions are design values with the load factor, deflection is without it"));
        put("forces", json!(cut(rep.forces, 16)));
    }
    if !rep.volume.is_empty() {
        let mut kg: BTreeMap<&str, f64> = BTreeMap::new();
        for r in c.ed.model.rebar_set_schedule(None).unwrap_or_default().iter().filter(|r| !before.contains(&r.set)) {
            *kg.entry(r.host_kind).or_default() += r.weight;
        }
        let per: Vec<String> = kg
            .iter()
            .map(|(k, w)| {
                let v = rep.volume.get(k).copied().unwrap_or(0.0);
                format!("{k}: {w:.0} kg, {:.0} kg/m3 of concrete", w / v.max(1e-3))
            })
            .collect();
        put("steel", json!(per));
    }
    put("assumptions", json!(rep.assumed));
    if limits {
        put("limits", json!(COVERAGE));
    }
    put("engineer_check", super::review_reply::fresh());
    if !rep.notes.is_empty() {
        put("notes", json!(shown(rep.notes)));
    }
    if sized && lost > 0 {
        let why = "Check, not ok: the load of a floor or roof is in none of these sizes.";
        put("status", json!(format!("{why} {}", size::PRELIMINARY)));
    } else if sized {
        put("status", json!(size::PRELIMINARY));
    } else {
        put("status", json!("Detailing only, no joint was calculated: a structural engineer must check it."));
    }
    Ok(done)
}

/// A number of `unit` from zero up, or the default.
fn at_least_zero(a: &J, k: &str, default: f64) -> Result<f64, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => finite(v).filter(|x| (0.0..=100.0).contains(x)).ok_or_else(|| bad(k, "needs a number from 0 to 100")),
    }
}

/// A wind pressure of a request, kN/m2; none or 0 is no wind.
fn wind_arg(a: &J, k: &str) -> Result<Option<f64>, String> {
    match &a[k] {
        J::Null => Ok(None),
        v => finite(v)
            .filter(|x| (0.0..=wind::MOST).contains(x))
            .map(|x| Some(x).filter(|x| *x > 0.0))
            .ok_or_else(|| bad(k, "is a net pressure in kN/m2 by the code of the project, 0 to 10, not a speed")),
    }
}

/// The loads of a request with the wind of the tools that size for it.
fn windy_loads(a: &J) -> Result<Loads, String> {
    let l = Loads { wind: wind_arg(a, "wind")?, lift: wind_arg(a, "wind_up")?, ..loads(a)? };
    if l.lift.is_some() && l.wind.is_none() {
        return Err(bad("wind_up", "goes with wind: give the pressure on the facade too"));
    }
    Ok(l)
}

fn loads(a: &J) -> Result<Loads, String> {
    let d = Loads::default();
    let given = ["dead", "live", "roof"].iter().enumerate().map(|(i, k)| if a[*k].is_null() { 0 } else { 1u8 << i }).sum();
    Ok(Loads {
        dead: at_least_zero(a, "dead", d.dead)?,
        live: at_least_zero(a, "live", d.live)?,
        roof: at_least_zero(a, "roof", d.roof)?,
        factor: d.factor,
        given,
        ..d
    })
}

fn maybe_level(c: &Core, a: &J) -> Result<Option<i64>, String> {
    match &a["level"] {
        J::Null => Ok(None),
        _ => level_arg(c, a, "level").map(Some),
    }
}

/// One of `allowed`, or the first of them when left out.
fn choice(a: &J, k: &str, allowed: &[&str]) -> Result<String, String> {
    match &a[k] {
        J::Null => Ok(allowed[0].to_string()),
        _ => word(a, k, allowed),
    }
}

pub fn size_members(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let auto = Auto::Size {
        level: maybe_level(c, a)?,
        loads: windy_loads(a)?,
        told: Told::default(),
    };
    call(c, a, cx, auto)
}

pub fn brace_frame(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let kind = choice(a, "kind", &["auto", "x", "single", "chevron", "v", "core"])?;
    let core = if kind != "core" {
        None
    } else {
        match &a["rect"] {
            J::Null => Some(None),
            v => {
                let n: Option<Vec<f64>> = v.as_array().and_then(|r| r.iter().map(finite).collect());
                match n.as_deref() {
                    Some([x0, y0, x1, y1]) => Some(Some(((*x0, *y0), (*x1, *y1)))),
                    _ => return Err(bad("rect", "needs [x0, y0, x1, y1] in metres")),
                }
            }
        }
    };
    let given = wind_arg(a, "wind")?;
    call(
        c,
        a,
        cx,
        Auto::Brace {
            pattern: kind,
            core,
            wind: given,
            told: Told::default(),
        },
    )
}

pub fn size_foundations(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let kind = choice(a, "kind", &["auto", "pad", "raft", "pile_cap"])?;
    let soil = positive(a, "soil", "kPa", 150.0)?;
    if !(20.0..=5000.0).contains(&soil) {
        return Err(bad("soil", "is the pressure the soil bears in kPa, 20 to 5000"));
    }
    let pile = (positive(a, "pile_d", "metres", 0.4)?, positive(a, "pile_l", "metres", 12.0)?);
    if pile.0 > 3.0 || pile.1 > 80.0 || pile.1 < 4.0 * pile.0 {
        return Err(bad("pile_l", "piles are up to 3 m thick, up to 80 m long and at least 4 times as long as thick"));
    }
    let cover = at_least_zero(a, "cover", 0.8)?.min(5.0);
    let loads = windy_loads(a)?;
    call(
        c,
        a,
        cx,
        Auto::Found {
            kind,
            soil,
            cover,
            pile,
            loads,
            told: Told::default(),
        },
    )
}

pub fn connect_frame(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let precast = match &a["precast"] {
        J::Null => false,
        J::Bool(b) => *b,
        _ => return Err(bad("precast", "needs true or false")),
    };
    let level = maybe_level(c, a)?;
    call(c, a, cx, Auto::Join { level, precast })
}

pub fn reinforce_members(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let parts: Vec<String> = match &a["parts"] {
        J::Null => PARTS.iter().map(|p| p.to_string()).collect(),
        J::Array(v) if !v.is_empty() => {
            let one = |x: &J| word(&json!({ "parts": x }), "parts", &PARTS);
            v.iter().map(one).collect::<Result<_, _>>()?
        }
        _ => return Err(bad("parts", &format!("needs a list of {}", PARTS.join(", ")))),
    };
    let level = maybe_level(c, a)?;
    let loads = loads(a)?;
    let pile = match &a[PILE_ARG] {
        J::Null => None,
        v => Some(finite(v).filter(|x| (0.1..=8.0).contains(x)).ok_or_else(|| bad(PILE_ARG, "is the steel in a pile in % of its section, 0.1 to 8"))? / 100.0),
    };
    call(
        c,
        a,
        cx,
        Auto::Rebar {
            parts,
            level,
            loads,
            pile,
            told: Told::default(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{BeamJoin, BeamSpec, ColumnSpec, LayerSpec, SlabSpec};

    #[test]
    fn a_request_names_the_loads_it_assumed() {
        let auto = |a: J| Auto::Size {
            level: None,
            loads: loads(&a).unwrap(),
            told: Told::default(),
        };
        let none = assumed_loads(&auto(json!({})));
        assert_eq!(none.iter().map(|x| x.0).collect::<Vec<_>>(), ["dead", "live", "roof"]);
        assert!(assumed_text(&auto(json!({}))).starts_with("Assumed: finishes 1.5 kN/m2, live 3 kN/m2, roof 1.5 kN/m2."));
        // a value given equal to the default is still given
        let all = auto(json!({"dead": 1.5, "live": 3.0, "roof": 1.5}));
        assert!(assumed_loads(&all).is_empty());
        assert!(!assumed_text(&auto(json!({"dead": 2, "live": 4, "roof": 1}))).contains("live 4"));
        // a bracing request carries no loads, and is still preliminary
        let brace = Auto::Brace {
            pattern: "auto".into(),
            core: None,
            wind: None,
            told: Told::default(),
        };
        assert!(assumed_loads(&brace).is_empty());
        assert_eq!(assumed_text(&brace), "No wind, earthquake or crane loads. Preliminary, an engineer has to check.");
        let brace = Auto::Brace {
            pattern: "auto".into(),
            core: None,
            wind: Some(0.8),
            told: Told::default(),
        };
        assert_eq!(assumed_text(&brace), "Wind 0.8 kN/m2 as given. No earthquake or crane loads. Preliminary, an engineer has to check.");
    }

    #[test]
    fn a_wind_is_taken_as_given_or_refused_by_its_own_name() {
        let l = windy_loads(&json!({"wind": 0.9, "wind_up": 0.5})).unwrap();
        assert_eq!((l.wind, l.lift, l.given), (Some(0.9), Some(0.5), 0));
        for none in [json!({}), json!({"wind": 0})] {
            assert_eq!(windy_loads(&none).unwrap().wind, None, "{none}");
        }
        for (a, k) in [
            (json!({"wind": -1}), "wind"),
            (json!({"wind": 31}), "wind"),
            (json!({"wind": "strong"}), "wind"),
            (json!({"wind": 0.8, "wind_up": -0.4}), "wind_up"),
            (json!({"wind_up": 0.4}), "wind_up"),
        ] {
            let e = windy_loads(&a).unwrap_err();
            assert!(e.starts_with(&format!("args.{k}: ")), "{a}: {e}");
        }
        assert!(windy_loads(&json!({"wind": 31})).unwrap_err().contains("not a speed"));
    }

    fn square(m: &mut Model, t: i64, heights: &[((f64, f64), f64)], l0: i64) {
        for &(at, h) in heights {
            let c = ddc_model::ColumnSpec { level: l0, top_level: None, member_type: t, structural: true, at, base_offset: 0.0, top_offset: h, rotation: 0.0, top_at: None };
            m.add_column(&c).unwrap();
        }
    }

    #[test]
    fn a_raft_is_reinforced_for_its_heaviest_column() {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("A", 0.0).unwrap();
        let t = m.add_member_type("C 2000", &MemberShape::Rect { b: 2.0, h: 2.0 }, "Concrete").unwrap();
        square(&mut m, t, &[((0.0, 0.0), 15.0), ((6.0, 0.0), 3.0), ((0.0, 6.0), 3.0), ((6.0, 6.0), 3.0)], l0);
        let ring = vec![(-2.0, -2.0), (8.0, -2.0), (8.0, 8.0), (-2.0, 8.0)];
        let raft = RaftSpec { level: l0, ring, thickness: 0.6, edge_width: 0.0, edge_depth: 0.0, top_offset: 0.0, material: "Concrete".into() };
        m.add_raft(&raft).unwrap();
        // P = 2 x 2 x 15 x 25 x 1.4 = 2100 kN, P r / 5 = 420; q = (2100 + 3 x 420) / 100 = 33.6,
        // q L2 / 6 = 202. As = 420 / (0.9 x 0.53 x 435000) = 2024 mm2/m: D20 at 150 (2094)
        let (_, rep) = reinforce(&m, &["foundations".to_string()], None, &Loads::default(), None).unwrap();
        assert!(rep.lines.iter().any(|l| l.contains("raft 600 mm: mesh D20 at 150 mm")), "{:?}", rep.lines);
        assert!(rep.notes[0].contains("M = 420 kNm/m") && rep.notes[0].contains("P = 2100 kN"), "{:?}", rep.notes);
    }

    #[test]
    fn a_lightly_loaded_pad_keeps_the_minimum_steel() {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("A", 0.0).unwrap();
        let pad = FootingSpec {
            level: l0,
            column: None,
            at: (0.0, 0.0),
            rotation: 0.0,
            round: false,
            steps: vec![FootingStep { w: 2.0, l: 2.0, h: 1.0 }],
            top_offset: 0.0,
            material: "Concrete".into(),
        };
        m.add_footing(&pad).unwrap();
        // 0.15 % of 1000 mm = 1500 mm2/m: D20 at 200 (1571), D16 at 150 (1340) is under it
        let (_, rep) = reinforce(&m, &["foundations".to_string()], None, &Loads::default(), None).unwrap();
        assert!(rep.lines.iter().any(|l| l.contains("bottom mesh D20 at 200 mm")), "{:?}", rep.lines);
    }

    #[test]
    fn a_beam_gets_stirrups_for_its_shear() {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("A", 0.0).unwrap();
        let c = m.add_member_type("C 400", &MemberShape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
        square(&mut m, c, &[((0.0, 0.0), 3.0), ((8.0, 0.0), 3.0)], l0);
        let b = m.add_member_type("B", &MemberShape::Rect { b: 2.0, h: 0.5 }, "Concrete").unwrap();
        let spec = ddc_model::BeamSpec {
            top_level: None,
            level: l0,
            member_type: b,
            a: (0.0, 0.0, 3.0),
            b: (8.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: ddc_model::Just::Center,
            zjust: ddc_model::Just::Center,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: ddc_model::BeamJoin::Auto,
            join_end: ddc_model::BeamJoin::Auto,
        };
        m.add_beam(&spec).unwrap();
        // own 2 x 0.5 x 25 = 25 kN/m, V = 1.4 x 25 x 8 / 2 = 140 kN, d = 0.44 m:
        // and 0.09 % of the 2 m web is 1800 mm2/m: D10 at 75, not D8 at 150
        let (_, rep) = reinforce(&m, &["beams".to_string()], None, &Loads::default(), None).unwrap();
        assert!(rep.lines.iter().any(|l| l.contains("stirrups D10 at 75 mm")), "{:?}", rep.lines);
    }

    #[test]
    fn struct_a_raft_names_the_slab_it_overlaps() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let mt = m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete").unwrap();
        let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        for &at in &ring {
            m.add_columns(&[ddc_model::ColumnSpec {
                level: lv,
                top_level: None,
                member_type: mt,
                structural: true,
                at,
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            }])
            .unwrap();
        }
        let st = m.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.35 }]).unwrap();
        let slab = m
            .add_slab(&ddc_model::SlabSpec { level: lv, slab_type: st, offset: 0.0, outer: ring, holes: vec![] })
            .unwrap();
        let (_, rep) = found(&m, "raft", 200.0, 0.8, (0.6, 12.0), &Loads::default()).unwrap();
        assert!(rep.notes.iter().any(|n| n.contains(&format!("overlaps slab {slab}"))), "{:?}", rep.notes);
    }

    #[test]
    fn struct_forces_come_with_units_and_deflection() {
        let d = size::Demand { l: 4.0, m: 15.0, v: 15.0, mk: 10.0, bend: 1.0, ..Default::default() };
        let said = forces_of("1 beam over 4.0 m", "L1", false, Stuff::Timber, &MemberShape::Rect { b: 0.1, h: 0.2 }, &[d]);
        assert_eq!(said, "L1: 1 beam over 4.0 m: M = 15.0 kNm, V = reaction at the end of a span (a support between two spans takes both) = 15.0 kN, deflection 22.7 mm");
        let c = size::Demand { column: true, n: 420.0, ..Default::default() };
        let said = forces_of("4 columns", "L1", true, Stuff::Concrete, &MemberShape::Rect { b: 0.3, h: 0.3 }, &[c]);
        assert!(said.contains("reaction at the foot = 420 kN"), "{said}");
    }

    #[test]
    fn an_outline_grows_by_its_margin() {
        let r = grown(&[(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)], 0.5);
        assert_eq!(r, vec![(-0.5, -0.5), (6.5, -0.5), (6.5, 4.5), (-0.5, 4.5)]);
    }

    #[test]
    fn a_reply_stays_json_with_more_fields() {
        let t = with_json("{\"item\":1}", "result", &json!(["a"]));
        assert_eq!(serde_json::from_str::<J>(&t).unwrap(), json!({"item": 1, "result": ["a"]}));
        assert_eq!(with_json("no json", "x", &json!(1)), "no json");
        let ids: Vec<String> = (1..=20).map(|i| format!("beam:{i}")).chain(["brace:3".into()]).collect();
        let t = short_ids(&json!({"changes": {"created": 21}, "created": ids}).to_string());
        assert_eq!(serde_json::from_str::<J>(&t).unwrap()["created"], json!(["beam:1..20", "brace:3"]));
        assert_eq!(cut(vec!["a".into(), "b".into(), "c".into()], 2), ["a", "b", "and 1 more"]);
    }

    /// Columns of `col` at the corners of `l` by `w`, two beams of `beam` along x, a 200 slab.
    fn bay(l: f64, w: f64, col: &MemberShape, beam: Option<&MemberShape>) -> Model {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("A", 0.0).unwrap();
        let l1 = m.add_level("B", 3.5).unwrap();
        let c = m.add_member_type("C", col, "Concrete").unwrap();
        for x in [0.0, l] {
            for y in [0.0, w] {
                let s = ColumnSpec {
                    level: l0,
                    top_level: None,
                    member_type: c,
                    structural: true,
                    at: (x, y),
                    base_offset: 0.0,
                    top_offset: 3.5,
                    rotation: 0.0,
                    top_at: None,
                };
                m.add_column(&s).unwrap();
            }
        }
        if let Some(shape) = beam {
            let t = m.add_member_type("B", shape, "Concrete").unwrap();
            for y in [0.0, w] {
                let s = BeamSpec {
                    top_level: None,
                    level: l0,
                    member_type: t,
                    a: (0.0, y, 3.5),
                    b: (l, y, 3.5),
                    bulge: 0.0,
                    yjust: ddc_model::Just::Center,
                    zjust: ddc_model::Just::Center,
                    rotation: 0.0,
                    start_ext: 0.0,
                    end_ext: 0.0,
                    join_start: BeamJoin::None,
                    join_end: BeamJoin::None,
                };
                m.add_beam(&s).unwrap();
            }
        }
        let st = m
            .add_slab_type(
                "S 200",
                &[LayerSpec {
                    material: "Concrete".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let outer = vec![(0.0, 0.0), (l, 0.0), (l, w), (0.0, w)];
        m.add_slab(&SlabSpec {
            level: l1,
            slab_type: st,
            offset: 0.0,
            outer,
            holes: vec![],
        })
        .unwrap();
        m
    }

    /// The section a sizing gives the members of `table`, if it changes them.
    fn chosen(f: &Frame, table: &str) -> Option<MemberShape> {
        f.swaps
            .iter()
            .find(|s| s.0 == table)
            .map(|s| f.types[s.2].1.clone())
    }

    #[test]
    fn a_sized_steel_beam_ends_under_the_slab_whatever_part_lies_on_its_line() {
        let small = MemberShape::Rect { b: 0.1, h: 0.1 };
        let col = MemberShape::Rect { b: 0.4, h: 0.4 };
        for just in [Just::Center, Just::Pos] {
            let mut m = bay(8.0, 8.0, &col, Some(&small));
            let steel = m.add_member_type("ST", &small, "Steel").unwrap();
            let ids: Vec<i64> = m.beams_on(m.level_list().unwrap()[0].0).unwrap().into_iter().map(|b| b.0).collect();
            for id in &ids {
                let s = BeamSpec { member_type: steel, zjust: just, ..m.beam(*id).unwrap() };
                m.update_beam(*id, &s).unwrap();
            }
            size_frame(&m, None, &Loads::default()).unwrap().0.run(&mut m).unwrap();
            for id in &ids {
                let mesh = m.member_mesh("beam", *id).unwrap();
                let top = mesh.positions.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
                assert!((top - 3.3).abs() < 2e-3, "{just:?}: top at {top}, the slab's underside is at 3.3");
            }
        }
    }

    #[test]
    fn a_sized_beam_carries_its_own_weight_too() {
        // 8 m under a slab, the load grows in steps of 1.2 kN/m and a new beam weighs about 5 kN/m
        // more than the 100 x 100 it starts from: some step sits under that gap
        let small = MemberShape::Rect { b: 0.1, h: 0.1 };
        let col = MemberShape::Rect { b: 0.4, h: 0.4 };
        for k in 0..25 {
            let w = 4.0 + 0.25 * k as f64;
            let first = size_frame(&bay(8.0, w, &col, Some(&small)), None, &Loads::default())
                .unwrap()
                .0;
            let beam = chosen(&first, "beam").unwrap();
            let next = size_frame(&bay(8.0, w, &col, Some(&beam)), None, &Loads::default());
            let grew = next
                .ok()
                .and_then(|n| chosen(&n.0, "beam"))
                .filter(|s| s.size().1 > beam.size().1);
            assert_eq!(grew, None, "bay {w} m: {beam:?} does not carry itself");
        }
    }

    #[test]
    fn a_heavy_column_gets_a_footing_as_deep_as_its_shear() {
        // 12 x 12 m at 60 kN/m2 live: each column has about 36 x (60 + 6.5) x 1.4 = 3350 kN
        let col = MemberShape::Rect { b: 0.4, h: 0.4 };
        let m = bay(12.0, 12.0, &col, None);
        let loads = Loads {
            live: 60.0,
            ..Loads::default()
        };
        // 500 kPa: a 2.4 m pad, factored q = 586, half of the outstand 0.5 m. At d = 0.72 the ring
        // of side 1.12 holds 700 x 4 x 1.12 x 0.72 = 2260 of 586 x (5.76 - 1.25) = 2640 kN, at
        // d = 0.82 2800 of 2500: 0.9 m deep
        let pads = found(&m, "pad", 500.0, 0.8, (0.4, 12.0), &loads)
            .unwrap()
            .0
            .pads;
        assert!(
            pads.iter().all(|p| p.steps[0].h > 0.75),
            "{:?}",
            pads[0].steps
        );
        // the cap on piles of 0.4 m: 1.5 d = 0.6 m would leave piles outside the ring
        let caps = found(&m, "pile_cap", 50.0, 0.8, (0.4, 12.0), &loads)
            .unwrap()
            .0
            .pads;
        let cap = caps.iter().find(|p| !p.round).unwrap();
        assert!(cap.steps[0].h > 0.65, "{:?}", cap.steps);
    }

    #[test]
    fn a_round_column_takes_steel_for_the_round_section() {
        // D400, 36 m2 of slab each at 43 kN/m2 live: N = 2510 kN. As = (N - 0.45 x 20 MPa x area) / 435
        // MPa is 3170 mm2 on the round area, 2460 on the square one (8 D20 are 2513)
        let round = MemberShape::Circle { d: 0.4 };
        let m = bay(12.0, 12.0, &round, None);
        let loads = Loads {
            live: 43.0,
            ..Loads::default()
        };
        let n = take_down(&m, &loads)
            .units
            .iter()
            .find(|u| u.kind == Kind::Column)
            .unwrap()
            .design()
            * loads.factor;
        let need = (n - 0.45 * 20e3 * std::f64::consts::PI * 0.04) / 435e3;
        assert!(need > 0.0016, "{n}");
        let (out, rep) = reinforce(&m, &["columns".to_string()], None, &loads, None).unwrap();
        let said = rep.notes.iter().any(|t| t.contains("more steel than fits"));
        let long = out.bars.iter().find_map(|b| match b.layout {
            RebarLayout::Long { count, .. } => Some(count as f64 * size::bar_area(b.mm)),
            _ => None,
        });
        assert!(said || long.unwrap() >= need * 0.98, "{long:?} of {need}");
    }

    #[test]
    fn an_overloaded_beam_is_said_to_be_too_small() {
        // 8 m, 1600 x 300, 4 x 9.5 of slab and 12 of its own = 50 kN/m: M = 1.4 x 50 x 64 / 8 =
        // 560 kNm, the section takes 4000 x 1.6 x 0.25^2 = 400: 1.4 times over, below l/h/18 = 1.48
        let m = bay(
            8.0,
            8.0,
            &MemberShape::Rect { b: 0.4, h: 0.4 },
            Some(&MemberShape::Rect { b: 1.6, h: 0.3 }),
        );
        let (_, rep) =
            reinforce(&m, &["beams".to_string()], None, &Loads::default(), None).unwrap();
        assert!(
            rep.notes
                .iter()
                .any(|t| t.contains("too small for its load")),
            "{:?}",
            rep.notes
        );
    }

    #[test]
    fn a_flat_slab_on_columns_is_warned_about() {
        let col = MemberShape::Rect { b: 0.4, h: 0.4 };
        let warned = |beam: Option<&MemberShape>| {
            let (_, rep) = size_frame(&bay(8.0, 8.0, &col, beam), None, &Loads::default()).unwrap();
            rep.notes.iter().any(|n| n.contains("flat slab"))
        };
        assert!(warned(None));
        assert!(
            !warned(Some(&MemberShape::Rect { b: 0.1, h: 0.1 })),
            "the slab lies on beams"
        );
    }

    #[test]
    fn some_elements_with_bars_are_counted_as_skipped() {
        let mut m = bay(
            8.0,
            8.0,
            &MemberShape::Rect { b: 0.4, h: 0.4 },
            Some(&MemberShape::Rect { b: 0.3, h: 0.6 }),
        );
        let parts = |p: &[&str]| p.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        reinforce(&m, &parts(&["columns"]), None, &Loads::default(), None)
            .unwrap()
            .0
            .run(&mut m)
            .unwrap();
        let (_, rep) = reinforce(
            &m,
            &parts(&["columns", "beams"]),
            None,
            &Loads::default(),
            None,
        )
        .unwrap();
        assert_eq!(rep.skipped, 4);
        assert!(skipped_text(rep.skipped).contains("skipped because they already have bars: 4."));
    }

    #[test]
    fn all_elements_with_bars_are_refused_with_the_way_out() {
        let mut m = bay(8.0, 8.0, &MemberShape::Rect { b: 0.4, h: 0.4 }, None);
        let parts = vec!["columns".to_string()];
        reinforce(&m, &parts, None, &Loads::default(), None)
            .unwrap()
            .0
            .run(&mut m)
            .unwrap();
        let e = reinforce(&m, &parts, None, &Loads::default(), None).unwrap_err();
        assert!(
            e.contains("skipped because they already have bars: 4.")
                && e.contains("delete the old reinforcement"),
            "{e}"
        );
    }

    #[test]
    fn a_combined_footing_is_as_deep_as_the_shear_along_it() {
        // columns of 1, 2, 1 m at 3 m, 20, 40, 20 m tall: 500, 4000, 500 kN of their own weight,
        // 700, 5600, 700 factored. At 200 kPa their pads run into one footing 10.7 x 2.6 m; half
        // way between two columns V = 654 x 3.6 - 700 = 1655 kN, held by 350 x 2.6 d from
        // d = 1.82: h = 1.9, across it 0.5 would do
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("A", 0.0).unwrap();
        for (x, side, h) in [(0.0, 1.0, 20.0), (3.0, 2.0, 40.0), (6.0, 1.0, 20.0)] {
            let shape = MemberShape::Rect { b: side, h: side };
            let t = m
                .add_member_type(&format!("C {h} {x}"), &shape, "Concrete")
                .unwrap();
            square(&mut m, t, &[((x, 0.0), h)], l0);
        }
        let out = found(&m, "pad", 200.0, 0.8, (0.4, 12.0), &Loads::default())
            .unwrap()
            .0;
        assert_eq!(out.strips.len(), 1, "{:?}", out.pads);
        let depth = out.strips[0].depth;
        assert!(depth > 1.8 && depth < 2.0, "{:?}", out.strips[0]);
    }

    #[test]
    fn columns_with_foundations_are_counted_and_refused_when_all_have() {
        let col = MemberShape::Rect { b: 0.4, h: 0.4 };
        let mut m = bay(8.0, 8.0, &col, None);
        let run = |m: &Model| found(m, "pad", 300.0, 0.8, (0.4, 12.0), &Loads::default());
        run(&m).unwrap().0.run(&mut m).unwrap();
        let e = run(&m).unwrap_err();
        assert!(e.contains("already have foundations: 4."), "{e}");
        let t = m.add_member_type("C2", &col, "Concrete").unwrap();
        let l0 = m.level_list().unwrap()[0].0;
        square(&mut m, t, &[((20.0, 0.0), 3.5)], l0);
        assert_eq!(run(&m).unwrap().1.skipped, 4);
    }

    #[test]
    fn a_lost_load_is_said_first_and_never_cut() {
        let mut v: Vec<String> = (0..20).map(|i| format!("note {i}")).collect();
        v.extend((0..10).map(|i| format!("{i} t of stored load finds no support and is NOT carried")));
        let out = shown(v);
        assert_eq!(out.len(), 11);
        assert!(out[..10].iter().all(|n| n.contains("NOT carried")), "{out:?}");
        assert_eq!(out[10], "and 20 more");
    }

    #[test]
    fn stored_loads_are_not_named_as_assumed() {
        let said = assumed(&Loads { stored: 3, ..Loads::default() }).remove(0);
        assert!(!said.contains("1.5 kN/m2 finishes") && !said.contains("3.0 kN/m2 live"), "{said}");
        assert!(assumed(&Loads::default())[0].contains("3.0 kN/m2 live load"));
    }

    #[test]
    fn a_note_of_overload_is_known_for_one() {
        for n in [
            "8 m: past the section table (bending 140 %)",
            "beam:1 is too small for its load",
            "column:2 needs more steel than fits",
            "the braces CHS 60 are past the section table (130 %)",
        ] {
            assert!(too_small(n), "{n}");
        }
        assert!(!too_small("the frame has no braces yet"));
    }
}
