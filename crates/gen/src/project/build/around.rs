// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Storeys laid out round vertical elements that stay: the stairs, lifts and shafts of a base
//! project are copied as they stand, the corridor keeps its line, and the bands on its sides
//! are packed into the stretches the fixed rooms leave free. A project may take single storeys
//! from another brief this way: everything vertical stacks through.

use super::super::layout_variants as lv;
use super::*;
use std::sync::Arc;

type P = (f64, f64);

/// The vertical elements of a built plan, before facade, site and origin.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    w: Mm,
    d: Mm,
    /// The corridor's south and north line.
    y0: Mm,
    y1: Mm,
    storeys: Vec<HeldStorey>,
    /// Where the wet rooms of the base start, and whether north of the corridor.
    wet: Option<(Mm, bool)>,
    ventilated: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct HeldStorey {
    height: f64,
    rooms: Vec<Fixed>,
    pub(super) stairs: Vec<GStair>,
    pub(super) holes: Vec<Vec<P>>,
    pub(super) shafts: Vec<GShaft>,
}

#[derive(Clone, Debug, PartialEq)]
struct Fixed {
    at: Bounds,
    kind: RoomKind,
    name: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    x0: Mm,
    y0: Mm,
    x1: Mm,
    y1: Mm,
}

/// The bounds of an outline, `None` when it is not a rectangle along the axes.
fn bounds(r: &[P]) -> Option<Bounds> {
    let lo = r.iter().fold((f64::MAX, f64::MAX), |a, q| (a.0.min(q.0), a.1.min(q.1)));
    let hi = r.iter().fold((f64::MIN, f64::MIN), |a, q| (a.0.max(q.0), a.1.max(q.1)));
    let b = Bounds { x0: mm(lo.0), y0: mm(lo.1), x1: mm(hi.0), y1: mm(hi.1) };
    let on = |q: &P| (mm(q.0) == b.x0 || mm(q.0) == b.x1) && (mm(q.1) == b.y0 || mm(q.1) == b.y1);
    (r.len() >= 4 && r.iter().all(on)).then_some(b)
}

impl Held {
    fn of(p: &GProject) -> Result<Held, String> {
        if p.copies != 1 || p.court.is_some() || p.podium.is_some() {
            return Err("the base is not one straight block".into());
        }
        let mut plate: Option<Bounds> = None;
        let mut spine: Option<(Mm, Mm)> = None;
        let mut wet: Option<Bounds> = None;
        let mut storeys = vec![];
        for (k, st) in p.storeys.iter().enumerate() {
            let slab = bounds(&st.layout.slab).filter(|b| (b.x0, b.y0) == (0, 0) && plate.is_none_or(|q| q == *b));
            plate = Some(slab.ok_or_else(|| format!("floor {}: the base plate is not the same rectangle on every floor", k + 1))?);
            let mut rooms = vec![];
            for (g, r) in st.layout.rooms.iter().zip(&st.rooms) {
                let b = bounds(&g.polygon);
                match r.kind {
                    RoomKind::Corridor => {
                        let y = b.map(|b| (b.y0, b.y1)).filter(|y| spine.is_none_or(|s| s == *y));
                        spine = Some(y.ok_or_else(|| format!("floor {}: the corridors of the base are not on one line", k + 1))?);
                    }
                    RoomKind::Stair | RoomKind::Lift => {
                        let at = b.ok_or_else(|| format!("floor {}: {} is not a rectangle", k + 1, g.name))?;
                        rooms.push(Fixed { at, kind: r.kind, name: g.name.clone() });
                    }
                    kind if is_wet(kind) && r.owner == PRole::Public && wet.is_none() => wet = b,
                    _ => {}
                }
            }
            storeys.push(HeldStorey {
                height: st.height,
                rooms,
                stairs: st.layout.stairs.clone(),
                holes: st.layout.slab_holes.clone(),
                shafts: st.layout.shafts.clone(),
            });
        }
        let plate = plate.ok_or("the base has no storeys")?;
        let (y0, y1) = spine.filter(|s| s.0 > 0).ok_or("the base has no corridor along its bands")?;
        let ventilated = p.hvac != super::super::GHvac::default();
        Ok(Held { w: plate.x1, d: plate.y1, y0, y1, storeys, wet: wet.map(|b| (b.x0, b.y0 >= y1)), ventilated })
    }
}

/// A stretch of a band no fixed room stands in.
#[derive(Clone, Copy)]
struct Free {
    x0: Mm,
    x1: Mm,
    north: bool,
}

/// What of `[0, w]` the spans leave free.
fn gaps(w: Mm, mut spans: Vec<(Mm, Mm)>) -> Vec<(Mm, Mm)> {
    spans.sort_unstable();
    let (mut x, mut out) = (0, vec![]);
    for (a, b) in spans {
        if a > x {
            out.push((x, a));
        }
        x = x.max(b);
    }
    if x < w {
        out.push((x, w));
    }
    out
}

/// A unit sized for a band `d` deep, in a band `side` deep (never shallower): the pieces reach
/// its facade, and a single room gives back in length what it gains in depth.
fn fit_side(u: &Unit, d: Mm, side: Mm) -> Unit {
    let mut u = u.clone();
    if side == d {
        return u;
    }
    for p in &mut u.pieces {
        (p.v0, p.v1) = (p.v0 * side / d, p.v1 * side / d);
    }
    if u.pieces.len() == 1 && !u.apartment {
        u.len = ((u.len * d + side - 1) / side).max(min_unit()).min(u.len);
        u.pieces[0].u1 = u.len;
    }
    u
}

/// Places `order[at.len()..]`, the tightest stretch first; `false` when nothing holds them all
/// or the budget ran out.
fn search(order: &[usize], len: &dyn Fn(usize, usize) -> Mm, left: &mut [Mm], at: &mut Vec<usize>, budget: &mut usize) -> bool {
    let Some(&i) = order.get(at.len()) else { return true };
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    let mut to: Vec<(Mm, usize)> = (0..left.len()).filter(|&v| len(i, v) <= left[v]).map(|v| (left[v] - len(i, v), v)).collect();
    to.sort_unstable();
    for (_, v) in to {
        left[v] -= len(i, v);
        at.push(v);
        if search(order, len, left, at, budget) {
            return true;
        }
        at.pop();
        left[v] += len(i, v);
    }
    false
}

/// The units of each stretch in order along it, `None` when they do not fit. The wet rooms
/// start a stretch together, the nearest to `wet`; the rest spread evenly when that fits.
fn pack(sides: &[Vec<Unit>; 2], free: &[Free], wet: Option<(Mm, bool)>) -> Option<Vec<Vec<usize>>> {
    let units = &sides[0];
    let len = |i: usize, v: usize| sides[usize::from(free[v].north)][i].len;
    let mut left: Vec<Mm> = free.iter().map(|f| f.x1 - f.x0).collect();
    let mut out: Vec<Vec<usize>> = vec![vec![]; free.len()];
    let wets: Vec<usize> = (0..units.len()).filter(|&i| units[i].wet).collect();
    let need = |v: usize| wets.iter().map(|&i| len(i, v)).sum::<Mm>();
    let near = |v: usize| wet.map_or((false, 0), |(x, north)| (north != free[v].north, (free[v].x0 - x).abs()));
    let home = (0..free.len()).filter(|&v| !wets.is_empty() && need(v) <= left[v]).min_by_key(|&v| (near(v), v));
    if let Some(v) = home {
        left[v] -= need(v);
        out[v].extend(&wets);
    }
    let mut order: Vec<usize> = (0..units.len()).filter(|&i| home.is_none() || !units[i].wet).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(units[i].len), i));
    let mut even = left.clone();
    let mut at = vec![];
    for &i in &order {
        let to = (0..free.len()).filter(|&v| len(i, v) <= even[v]).max_by_key(|&v| (even[v], std::cmp::Reverse(v)));
        let Some(v) = to else { break };
        even[v] -= len(i, v);
        at.push(v);
    }
    if at.len() < order.len() {
        at.clear();
        let mut budget = rule("layout.search_nodes") as usize;
        if !search(&order, &len, &mut left, &mut at, &mut budget) {
            return None;
        }
    }
    for (&i, &v) in order.iter().zip(&at) {
        out[v].push(i);
    }
    Some(out)
}

/// The least length from `h.w` on that holds the program of every storey, the plate growing at
/// its far end; `None` when the brief gives the length or a fixed room closes the corridor there.
fn longer(spec: &ProjectSpec, h: &Held, progs: &[Program], d: Mm) -> Option<Mm> {
    let (ds, dn) = (h.y0, h.d - h.y1);
    if spec.width.is_some() || h.storeys.iter().flat_map(|s| &s.rooms).any(|r| r.at.x1 == h.w && r.at.y0 < h.y1 && r.at.y1 > ds) {
        return None;
    }
    let sides = if dn > 0 { 2 } else { 1 };
    let mut w = h.w;
    for (k, held) in h.storeys.iter().enumerate() {
        let units = &progs.get(k).unwrap_or(&progs[0]).units;
        let packs = |w: Mm| {
            let fit = |to: Mm| units.iter().map(|u| fit_side(u, d, to.max(d))).collect::<Vec<Unit>>();
            pack(&[fit(ds), fit(dn)], &free_of(h, held, w), h.wet).is_some()
        };
        let need: Mm = units.iter().map(|u| u.len).sum();
        let most = w + need;
        while !packs(w) {
            if w > most {
                return None;
            }
            let left: Mm = free_of(h, held, w).iter().map(|f| f.x1 - f.x0).sum();
            w += ((need - left) / sides).max(min_unit());
        }
    }
    Some(w)
}

/// The stretches of both bands of a plate `w` long that the fixed rooms of a storey leave.
fn free_of(h: &Held, held: &HeldStorey, w: Mm) -> Vec<Free> {
    let mut out = vec![];
    for (lo, hi, north) in [(0, h.y0, false), (h.y1, h.d, true)] {
        if hi > lo {
            let taken = held.rooms.iter().map(|r| r.at).filter(|b| b.y0 < hi && b.y1 > lo).map(|b| (b.x0, b.x1)).collect();
            out.extend(gaps(w, taken).into_iter().map(|(x0, x1)| Free { x0, x1, north }));
        }
    }
    out
}

/// How the units of a stretch follow each other. The kept vent shafts cannot follow the rooms, so
/// where they do not serve one order the next is tried.
#[derive(Clone, Copy)]
enum Order {
    Packed,
    /// The rooms with the most air per metre nearest to a vent shaft.
    AirByShaft,
    Mirrored,
}

/// The dry units of `list` in the order `o`, along the stretch from `x0` to `x1`.
fn reorder(o: Order, list: &mut [usize], units: &[Unit], height: f64, (x0, x1): (Mm, Mm), vents: &[Mm]) {
    let wets = list.iter().take_while(|&&i| units[i].wet).count();
    let x0 = x0 + list[..wets].iter().map(|&i| units[i].len).sum::<Mm>();
    let dry = &mut list[wets..];
    match o {
        Order::Packed => {}
        Order::Mirrored => dry.reverse(),
        Order::AirByShaft => {
            let off = |v: Mm| (x0 - v).max(v - x1).max(0);
            let Some(v) = vents.iter().copied().min_by_key(|&v| (off(v), v)) else { return };
            let v = v.clamp(x0, x1.max(x0));
            let air = |i: usize| {
                let u = &units[i];
                let q: f64 = u
                    .pieces
                    .iter()
                    .map(|p| {
                        let (s, e) = super::super::hvac::room_air(p.kind, m(p.u1 - p.u0) * m(p.v1 - p.v0), height, u.apartment);
                        s.max(e)
                    })
                    .sum();
                q / m(u.len.max(1))
            };
            let mut by: Vec<usize> = dry.to_vec();
            by.sort_by(|&a, &b| air(b).total_cmp(&air(a)).then(a.cmp(&b)));
            // both sides of the shaft fill evenly, the airy rooms first
            let (mut west, mut east) = ((vec![], 0), (vec![], 0));
            for i in by {
                let len = units[i].len;
                if (west.1 + len) * (x1 - v) <= (east.1 + len) * (v - x0) {
                    west.0.push(i);
                    west.1 += len;
                } else {
                    east.0.push(i);
                    east.1 += len;
                }
            }
            west.0.reverse();
            west.0.extend(east.0);
            dry.copy_from_slice(&west.0);
        }
    }
}

/// The project of `spec` with the vertical elements `h`: the first order of its rooms that the
/// kept shafts serve, else the refusal of the packed one.
pub(super) fn plan(spec: &ProjectSpec, h: &Held) -> Result<GProject, GenError> {
    let first = ordered(spec, h, Order::Packed);
    eprintln!("PROBE packed: {:?}", first.as_ref().err());
    if !h.ventilated || first.is_ok() {
        return first;
    }
    [Order::AirByShaft, Order::Mirrored].into_iter().find_map(|o| { let r = ordered(spec, h, o); eprintln!("PROBE other order: {:?}", r.as_ref().err()); r.ok() }).map_or(first, Ok)
}

fn ordered(spec: &ProjectSpec, h: &Held, order: Order) -> Result<GProject, GenError> {
    let n = spec.floors as usize;
    if h.storeys.len() != n {
        return Err(infeasible(format!("the core is fixed on {} floors, the brief has {n}", h.storeys.len())));
    }
    if let Some(k) = (0..n).find(|&k| mm(spec.storey_height(k)) != mm(h.storeys[k].height)) {
        return Err(infeasible(format!(
            "floor {}: the fixed stairs climb {:.2} m, the brief asks for {:.2} m",
            k + 1,
            h.storeys[k].height,
            spec.storey_height(k)
        )));
    }
    let (ds, dn) = (h.y0, h.d - h.y1);
    let d = if dn > 0 { ds.min(dn) } else { ds };
    let progs = programs(spec, d, PlanKind::Core, 0, Mm::MAX)?;
    // a plate whose length the brief leaves open follows the program, as without a fixed core
    let w = longer(spec, h, &progs, d).unwrap_or(h.w);
    let core = h.storeys[0].rooms.iter().find(|r| r.kind == RoomKind::Stair && r.at.x0 > 0 && r.at.x1 < h.w);
    let (k0, k1) = core.map_or((0, 0), |r| (r.at.x0, r.at.x1));
    let f = Frame { w, d: h.d, ds, c: h.y1 - ds, k0, k1, left: k0, right: w - k1, lift_w: 0, strip: None, bay: None, ew: 0, ee: 0 };
    let vents: Vec<Mm> = h.storeys[0]
        .shafts
        .iter()
        .filter(|s| s.kind == crate::ShaftKind::Duct)
        .filter_map(|s| bounds(&s.ring))
        .map(|b| (b.x0 + b.x1) / 2)
        .collect();
    let mut next_apt = 0;
    let mut cuts = vec![];
    let mut floors = vec![];
    for (k, held) in h.storeys.iter().enumerate() {
        let units = &progs.get(k).unwrap_or(&progs[0]).units;
        let mut cells: Vec<Cell> = held
            .rooms
            .iter()
            .map(|r| cell(r.at.x0, r.at.y0, r.at.x1, r.at.y1, r.kind, &r.name, PRole::Public))
            .collect();
        let within = |lo: Mm, hi: Mm| held.rooms.iter().map(|r| r.at).filter(move |b| b.y0 < hi && b.y1 > lo);
        let kind = RoomKind::Corridor;
        for (a, b) in gaps(w, within(ds, h.y1).map(|b| (b.x0, b.x1)).collect()) {
            cells.push(cell(a, ds, b, h.y1, kind, names::kind_name(kind, spec.lang), PRole::Public));
        }
        let free = free_of(h, held, w);
        for (lo, hi) in [(0, ds), (h.y1, h.d)] {
            if hi <= lo {
                continue;
            }
            for b in within(lo, hi) {
                // a fixed room shallower than its band leaves the core's own rest beside it
                for (a, z) in [(lo, b.y0), (b.y1, hi)] {
                    if z > a {
                        cells.push(cell(b.x0, a, b.x1, z, spec.core_rest.0, &spec.core_rest.1, PRole::Public));
                    }
                }
            }
        }
        let side = |to: Mm| units.iter().map(|u| fit_side(u, d, to.max(d))).collect::<Vec<Unit>>();
        let sides = [side(ds), side(dn)];
        let mut lists = pack(&sides, &free, h.wet).ok_or_else(|| {
            let sum: Mm = units.iter().map(|u| u.len).sum();
            infeasible(format!(
                "floor {}: the program needs {:.2} m of band, its longest room or flat {:.2} m; the fixed stairs and lifts leave {}",
                k + 1,
                m(sum),
                m(units.iter().map(|u| u.len).max().unwrap_or(0)),
                free.iter().map(|x| format!("{:.2} m", m(x.x1 - x.x0))).collect::<Vec<_>>().join(" + ")
            ))
        })?;
        for (s, list) in free.iter().zip(&mut lists) {
            reorder(order, list, &sides[usize::from(s.north)], held.height, (s.x0, s.x1), &vents);
            segment(spec, &f, &mut cells, (&sides[usize::from(s.north)], &list[..]), (s.x0, s.x1 - s.x0), (s.north, false), &mut next_apt);
        }
        cuts.push(super::super::fire::cut_cells(spec, &mut cells, f.d, f.ds, h.y1));
        floors.push(cells);
    }
    let win = match spec.typology {
        Typology::House | Typology::ApartmentSection => res_win(),
        Typology::Office | Typology::School => work_win(),
    };
    let sh = Shared { stairs: vec![], shafts: vec![], bays: vec![], win, held: h.storeys.clone() };
    let mut p = assemble(spec, &f, &sh, floors, &cuts, next_apt)?;
    if h.ventilated {
        super::super::hvac::ventilate(spec, &mut p)?;
    }
    Ok(p)
}

/// Why the stairs, lifts or shafts of `p` are not those of `base`; `None` when all are.
fn moved(base: &GProject, p: &GProject) -> Option<String> {
    if base.storeys.len() != p.storeys.len() {
        return Some(format!("{} floors instead of {}", p.storeys.len(), base.storeys.len()));
    }
    let flights = |s: &PStorey| s.layout.stairs.iter().map(|x| [x.origin, (x.width, x.angle), (x.height, x.landing)]).collect::<Vec<_>>();
    base.storeys.iter().zip(&p.storeys).enumerate().find_map(|(k, (a, b))| {
        let what = if !lv::same_rings(&lv::core(a), &lv::core(b)) {
            "the stair and lift rooms"
        } else if !lv::same_rings(&lv::shafts(a), &lv::shafts(b)) {
            "the shafts"
        } else if flights(a) != flights(b) {
            "the flights"
        } else {
            return None;
        };
        Some(format!("floor {}: {what} would move", k + 1))
    })
}

/// Builds `spec`, round the core of its base when it names one; the spec that was built in
/// the end (a mix of flats may have shed some) comes with it.
fn resolve(spec: &ProjectSpec) -> Result<(ProjectSpec, GProject), GenError> {
    let Some(on) = &spec.core_of else { return settled(spec) };
    let (used, base) = resolve(on)?;
    let raw = raw_plan(&used)?;
    let bar = |s: &ProjectSpec| {
        s.plate.is_none() && s.hall_depth.is_none() && s.design.massing == super::super::Massing::Bar && s.design.step_at(s.floors).is_none()
    };
    let held = if bar(&used) && bar(spec) { Held::of(&raw) } else { Err("the block is not a straight bar of bands".to_string()) };
    let mut s = ProjectSpec { core_of: None, ..spec.clone() };
    if spec.lift && base.lifts.cars > 0 {
        s.lifts = Some(base.lifts.cars);
    }
    let why = held.as_ref().err().map(|e| format!("; {e}, so its own builder had to keep the core")).unwrap_or_default();
    s.held = held.ok().map(Arc::new);
    let (s, mut p) = settled(&s).map_err(|e| match e {
        GenError::Infeasible(x) => infeasible(format!("round the fixed core: {x}{why}")),
        e => e,
    })?;
    if let Some(x) = moved(&base, &p) {
        return Err(infeasible(format!("round the fixed core: {x}{why}")));
    }
    p.lifts = base.lifts;
    Ok((s, p))
}

/// Builds a brief that keeps the core of another, or takes storeys from others round its own.
pub(super) fn build(spec: &ProjectSpec) -> Result<GProject, GenError> {
    let base = ProjectSpec { storeys_from: vec![], ..spec.clone() };
    let mut p = resolve(&base)?.1;
    for (k, other) in &spec.storeys_from {
        let q = resolve(&ProjectSpec { core_of: Some(Box::new(base.clone())), ..(**other).clone() })?.1;
        p = lv::swap_storey(&p, &q, *k).map_err(infeasible)?;
    }
    Ok(p)
}
