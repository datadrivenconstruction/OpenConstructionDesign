// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which room stands where: rows filled in an order that keeps areas, daylight, neighbours, wet
//! rooms over wet rooms and doors clear of columns. Costs are in the same unit, about one per flaw
//! a person would mention.

use std::sync::Arc;

use super::geo::*;
use super::shape::*;
use super::Req;

pub const DOOR: f64 = 0.9;
/// Corridor front a room keeps beside a room standing in its corner: a leaf and its wall ends.
const LEG: f64 = 1.3;
/// Lift shaft on wall axes: along the corridor and into the depth.
pub const LIFT: (f64, f64) = (2.0, 2.2);
/// Rooms below this that need no window may stand in the corner of another room.
const SMALL: f64 = 9.0;
pub const SPARE: &str = "spare";
pub const FLAT: &str = "flat";

/// A room of a row and the small rooms in its corridor corners.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub r: usize,
    pub n: Vec<usize>,
}
pub type Items = Vec<Vec<Item>>;

#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub r: usize,
    pub a: f64,
    pub b: f64,
    pub nest: bool,
}

/// A room across the whole wing at one of its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Across {
    pub r: usize,
    pub piece: usize,
    pub end: usize,
    pub w: f64,
}

#[derive(Clone, Debug)]
pub struct Core {
    pub strip: usize,
    pub piece: usize,
    pub side: i8,
    pub a: f64,
    pub b: f64,
    dark: bool,
    pub at: P,
    /// Flights along the corridor instead of away from it.
    pub turn: bool,
    place: u8,
    /// The lift stands in the corner of the room after the stair.
    pub lift: bool,
    /// The lift has a bay of this width with a lobby in front, at the far side of the stair.
    pub bay: f64,
}

impl Core {
    /// Does the stair stand at the low end of its bay, with the lift after it.
    pub fn low(&self) -> bool {
        self.place != 2
    }
}

#[derive(Clone, Debug)]
pub struct Sol {
    pub cost: f64,
    pub items: Items,
    pub res: Vec<(f64, Vec<Place>)>,
    pub segs: Vec<Seg>,
}

/// One building shape with its stairs and the rooms arranged in it.
#[derive(Clone, Debug)]
pub struct Cfg {
    /// The cutting and the corridor it was made from.
    from: (usize, Way),
    pub sh: Arc<Shape>,
    pub across: Vec<Vec<Across>>,
    pub core: Vec<Core>,
    pub tol: f64,
    pub unit: bool,
    pub flight: f64,
    entry: Option<P>,
    wet_at: Option<P>,
    pub slack: Vec<f64>,
    pub need: Vec<f64>,
    /// Square metres the fullest storey is short beyond the tolerance; none when it fits.
    pub lack: f64,
    quick: f64,
    sig: Vec<i64>,
    pub rooms: Vec<Vec<Req>>,
    pub sol: Vec<Sol>,
    pub cost: f64,
}

/// What [`configs`] needs of a brief.
pub struct Ask<'a> {
    pub out: &'a Outline,
    pub blind: &'a [Vec<usize>],
    pub storeys: &'a [Vec<Req>],
    pub corridor: f64,
    pub storey_h: f64,
    pub tol: f64,
    pub grid: Option<f64>,
    pub stairs: Option<usize>,
    pub lift: Option<bool>,
    pub home: bool,
    /// The brief edge the entrance is wanted on.
    pub front: Option<usize>,
    /// A flat: where its wall meets the landing.
    pub door: Option<(P, P)>,
}

/// Highest riser of a planned stair.
pub const RISER: f64 = 0.17;

/// Width across the two flights and depth along them with a landing at both ends, on wall axes.
pub fn u_stair(h: f64, w: f64) -> (f64, f64) {
    let n = (h / RISER - 1e-9).ceil().max(4.0);
    let tread = 0.63 - 2.0 * h / n;
    (2.0 * w + 0.3, ((n / 2.0).ceil() - 1.0) * tread + 2.0 * w.max(1.0) + 0.2)
}

/// The rooms in the corridor corners of a bay `w` x `d`: (offset, width, depth) and what is missing.
pub fn bay(w: f64, d: f64, small: &[(f64, f64)], lift: bool) -> (Vec<(f64, f64, f64)>, f64) {
    let k = small.len() + usize::from(lift);
    if k == 0 {
        return (vec![], 0.0);
    }
    let most = d - 2.2;
    if k > 2 || most < 1.4 {
        let from = if lift { LIFT.0 } else { 0.0 };
        let step = ((w - from) / (small.len() + 1) as f64).max(0.0);
        return ((0..small.len()).map(|i| (from + step * i as f64, step, (d / 3.0).max(0.5))).collect(), 5.0);
    }
    let used = if lift { LIFT.0 } else { 0.0 };
    let mut bad = if lift { (LIFT.1 - most).max(0.0) } else { 0.0 };
    let mut dd = 1.4;
    let mut ws = loop {
        let ws: Vec<f64> = small.iter().map(|a| a.0 / dd).collect();
        let sum = used + ws.iter().sum::<f64>() + LEG;
        if sum <= w + 1e-9 && ws.iter().all(|x| *x <= dd * 1.7) {
            break ws;
        }
        if dd + 0.1 > most {
            bad += (sum - w).max(0.0) * 2.0 + 1.0;
            break ws;
        }
        dd += 0.1;
    };
    for (x, a) in ws.iter().zip(small) {
        let side = x.min(dd);
        if side < a.1 * 0.95 {
            bad += 0.5 + (a.1 - side) * 2.0;
        }
    }
    // too narrow a bay: the small rooms shrink rather than reach into the next room
    let (sum, free) = (ws.iter().sum::<f64>(), (w - used - LEG).max((w - used) * 0.3).max(0.0));
    if sum > free + 1e-9 {
        ws.iter_mut().for_each(|x| *x *= free / sum);
    }
    let out = ws.iter().enumerate().map(|(i, x)| (if i == 0 && !lift { 0.0 } else { w - x }, *x, dd)).collect();
    (out, bad)
}

/// Can a leaf stand between `a` and `b` clear of the columns on the structure lines.
fn door_room(a: f64, b: f64, lines: &[f64]) -> bool {
    let mut cut = vec![a, b];
    for l in lines.iter().filter(|l| a - 0.3 < **l && **l < b + 0.3) {
        cut.extend([l - 0.2, l + 0.2]);
    }
    cut.sort_by(f64::total_cmp);
    cut.windows(2).any(|w| w[0] >= a - 1e-9 && w[1] <= b + 1e-9 && w[1] - w[0] >= DOOR + 0.3 && !lines.iter().any(|l| w[0] < *l && *l < w[1]))
}

/// Cost and places of one row.
pub fn places(g: &Seg, items: &[Item], rooms: &[Req], tol: f64, lines: &[f64]) -> (f64, Vec<Place>) {
    if items.is_empty() {
        return (12.0 + 0.25 * g.cap, vec![]);
    }
    let mut ar: Vec<f64> = items.iter().map(|it| rooms[it.r].area + it.n.iter().map(|i| rooms[*i].area).sum::<f64>()).collect();
    if g.notch {
        ar[0] += LIFT.0 * LIFT.1;
    }
    let flex: Vec<usize> = (0..items.len()).filter(|k| rooms[items[*k].r].kind == SPARE).collect();
    let mut sum: f64 = ar.iter().sum();
    let mut cost = 0.3 * flex.len() as f64;
    if !flex.is_empty() {
        let rest = g.cap - (sum - flex.iter().map(|k| ar[*k]).sum::<f64>());
        if rest >= 4.0 * flex.len() as f64 {
            for k in &flex {
                ar[*k] = rest / flex.len() as f64;
            }
            sum = g.cap;
        }
    }
    let firm: Vec<bool> = items.iter().map(|it| std::iter::once(&it.r).chain(&it.n).any(|i| rooms[*i].firm)).collect();
    let held: f64 = ar.iter().zip(&firm).filter(|x| *x.1).map(|x| x.0).sum();
    // rooms of a size asked for keep it as long as the others of the row stay within their tolerance
    let (f, kept) = if held > 0.0 && sum - held > 1e-6 {
        let f = ((g.cap - held) / (sum - held)).clamp(1.0 - tol, 1.0 + tol);
        (f, (g.cap - f * (sum - held)) / held)
    } else {
        (g.cap / sum, g.cap / sum)
    };
    // others at their limit and still no place: all share what is missing or over
    let (f, kept) = if kept < 0.5 { (g.cap / sum, g.cap / sum) } else { (f, kept) };
    if held > 0.0 {
        cost += 60.0 * (kept - 1.0).abs() / tol;
    }
    let share = |k: usize| if firm[k] { kept } else { f };
    let x = (f - 1.0).abs() / tol;
    cost += items.len() as f64 * if x <= 1.0 { 0.25 * x * x } else { 0.25 + 25.0 * (x - 1.0) };
    let (mut s, mut acc, last) = (g.s0, 0.0, items.len() - 1);
    let mut out = vec![];
    for (k, it) in items.iter().enumerate() {
        acc += ar[k] * share(k);
        let e = if k < last { g.at(acc.min(g.cap)) } else { g.s1 };
        let r = &rooms[it.r];
        let w = (e - s).max(1e-6);
        let d = ar[k] * share(k) / w;
        let ca = s.max(g.e0);
        let cw = e.min(g.e1) - ca;
        if cw < 1.25 {
            cost += 40.0;
        }
        if w < r.side - 1e-6 {
            cost += 2.5 + 6.0 * (r.side - w) / r.side;
        }
        if d < r.side * 0.95 {
            cost += 1.0 + 3.0 * (r.side - d) / r.side;
        }
        let asp = (w / d).max(d / w);
        if asp > 1.9 && r.kind != SPARE {
            cost += 1.6 * (asp - 1.9);
        }
        let open = g.lit_between(s, e);
        if r.day {
            let ended = (k == 0 && g.end[0]) || (k == last && g.end[1]);
            let want = r.area / 11.0;
            if open < (w * 0.7).min(1.5) && !ended {
                cost += 16.0;
            } else if open + if ended { d * 0.8 } else { 0.0 } < want {
                cost += 2.0 + 8.0 * (1.0 - open / want);
            }
        } else if r.kind == "lobby" {
            if open < 1.5 {
                cost += 5.0;
            }
        } else if g.lit_all() > 0.0 && r.kind != SPARE {
            cost += 0.12 * open;
        }
        let lf = g.notch && k == 0;
        let mut front = (ca, ca + cw);
        if !it.n.is_empty() || lf {
            let small: Vec<(f64, f64)> = it.n.iter().map(|i| (rooms[*i].area * share(k), rooms[*i].side)).collect();
            let (sp, bad) = bay(cw, d, &small, lf);
            cost += bad * 3.0 + 0.3 * it.n.len() as f64;
            if r.kind == FLAT {
                cost += 60.0;
            }
            if lf {
                front.0 += LIFT.0;
            }
            for (i, (o, w, _)) in it.n.iter().zip(&sp) {
                if *o == 0.0 {
                    front.0 += w;
                } else {
                    front.1 -= w;
                }
                if rooms[*i].host.is_none() && !door_room(ca + o, ca + o + w, lines) {
                    cost += 1.5;
                }
                out.push(Place { r: *i, a: ca + o, b: ca + o + w, nest: true });
            }
        }
        if !door_room(front.0, front.1, lines) {
            cost += 1.5;
        }
        out.push(Place { r: it.r, a: s, b: e, nest: false });
        s = e;
    }
    (cost, out)
}

/// Free stretches of a storey: (strip, from, to, follows the stair with the lift).
pub fn free_rows(sh: &Shape, core: &[Core], across: &[Across]) -> Vec<(usize, f64, f64, bool)> {
    let mut out = vec![];
    for (si, st) in sh.strips.iter().enumerate() {
        let p = &sh.p[st.piece];
        let (mut a, mut b) = (st.a, st.b);
        for x in across.iter().filter(|x| x.piece == st.piece) {
            if x.end == 0 {
                a = a.max(p.lo + x.w);
            } else {
                b = b.min(p.hi - x.w);
            }
        }
        let mut cs: Vec<&Core> = core.iter().filter(|c| c.strip == si).collect();
        cs.sort_by(|x, y| x.a.total_cmp(&y.a));
        let (mut s, mut after) = (a, false);
        for c in cs {
            if c.a - s > 0.3 {
                out.push((si, s, c.a, after));
            }
            s = c.b;
            after = c.lift;
        }
        if b - s > 0.3 {
            out.push((si, s, b, after));
        }
    }
    out
}

fn row_area(sh: &Shape, (si, a, b, _): (usize, f64, f64, bool)) -> f64 {
    let st = &sh.strips[si];
    let k = sh.p[st.piece].f.k();
    if k == 0.0 {
        return area(&band(&st.poly, a, b)).abs();
    }
    let lo = st.poly.iter().map(|q| q.1).fold(f64::MAX, f64::min);
    let hi = st.poly.iter().map(|q| q.1).fold(f64::MIN, f64::max);
    (b - a) * (hi - lo) * (1.0 - k * (lo + hi) / 2.0)
}

fn segs_of(cfg: &Cfg, k: usize) -> Vec<Seg> {
    free_rows(&cfg.sh, &cfg.core, &cfg.across[k])
        .into_iter()
        .map(|(si, a, b, after)| {
            let st = &cfg.sh.strips[si];
            Seg::new(&cfg.sh, st.piece, st.side, &st.poly, a, b, k, after)
        })
        .collect()
}

/// Where a room was before a change, for keeping it there.
pub type Homes = Vec<(String, P)>;
/// Wet stretches of the storey below: (piece, side, from, to).
type Wet = Vec<(usize, i8, f64, f64)>;

struct Net<'a> {
    cfg: &'a Cfg,
    k: usize,
    rooms: &'a [Req],
    segs: &'a [Seg],
    below: Option<&'a Wet>,
    links: Vec<(usize, usize)>,
    nears: Vec<(usize, usize)>,
    homes: Vec<Option<P>>,
}

#[derive(Clone, Copy)]
struct Pos {
    xy: P,
    seg: Option<usize>,
    a: f64,
    b: f64,
    nest: bool,
    item: usize,
    host: usize,
}

impl Net<'_> {
    fn cost(&self, items: &Items, res: &[(f64, Vec<Place>)]) -> f64 {
        let sh = &self.cfg.sh;
        let mut c: f64 = res.iter().map(|x| x.0).sum();
        let mut pos: Vec<Option<Pos>> = vec![None; self.rooms.len()];
        for (gi, (g, (_, pl))) in self.segs.iter().zip(res).enumerate() {
            let p = &sh.p[g.piece];
            for x in pl {
                pos[x.r] = Some(Pos { xy: p.f.xy(((x.a + x.b) / 2.0, p.tc)), seg: Some(gi), a: x.a, b: x.b, nest: x.nest, item: 0, host: x.r });
            }
        }
        let across = &self.cfg.across[self.k];
        for x in across {
            let p = &sh.p[x.piece];
            let s = if x.end == 0 { p.lo + x.w } else { p.hi - x.w };
            pos[x.r] = Some(Pos { xy: p.f.xy((s, p.tc)), seg: None, a: s, b: s, nest: false, item: 0, host: x.r });
        }
        for row in items {
            for (j, it) in row.iter().enumerate() {
                for r in std::iter::once(&it.r).chain(&it.n) {
                    if let Some(p) = &mut pos[*r] {
                        p.item = j;
                        p.host = it.r;
                    }
                }
            }
        }
        for &(a, b) in &self.links {
            let (Some(x), Some(y)) = (pos[a], pos[b]) else { continue };
            match (x.seg, y.seg) {
                (Some(i), Some(j)) if i == j => {
                    let d = x.item.abs_diff(y.item);
                    if !(d == 0 || (d == 1 && x.host == a && y.host == b)) {
                        c += 4.0 + d.min(6) as f64;
                    }
                }
                (Some(i), None) | (None, Some(i)) => {
                    let (row, end) = if x.seg.is_some() { (x, y) } else { (y, x) };
                    let same = across.iter().any(|z| z.r == end.host && z.piece == self.segs[i].piece);
                    if !(same && !row.nest && (row.a - end.a).abs().min((row.b - end.a).abs()) < 0.05) {
                        c += 9.0;
                    }
                }
                _ => c += 9.0,
            }
        }
        for &(a, b) in &self.nears {
            if let (Some(x), Some(y)) = (pos[a], pos[b]) {
                c += 0.18 * (dist(x.xy, y.xy) - 6.0).max(0.0);
            }
        }
        for (r, p) in pos.iter().enumerate() {
            let Some(p) = p else { continue };
            let q = &self.rooms[r];
            if q.wet {
                match (self.below, p.seg) {
                    (None, _) => {
                        if let (Some(w), true) = (self.cfg.wet_at, self.cfg.across.len() > 1) {
                            c += 0.06 * dist(p.xy, w);
                        }
                    }
                    (Some(wet), Some(g)) => {
                        let g = &self.segs[g];
                        let over = |y: &(usize, i8, f64, f64)| y.0 == g.piece && y.1 == g.side && p.b.min(y.3) - p.a.max(y.2) > (0.5 * (p.b - p.a)).min(0.9);
                        if !wet.iter().any(over) {
                            c += 5.0;
                        }
                    }
                    _ => {}
                }
            }
            if self.k == 0 {
                if let (Some(e), Some(g)) = (self.cfg.entry, p.seg) {
                    if q.kind == "retail" || (q.kind == "lobby" && self.segs[g].lit_between(p.a, p.b) < 1.5) {
                        c += 0.12 * (dist(p.xy, e) - 4.0).max(0.0);
                    }
                }
            }
            if let Some(h) = self.homes[r] {
                c += 0.5 * (dist(p.xy, h) - 2.5).clamp(0.0, 12.0);
            }
        }
        c
    }
}

/// Rooms of one storey arranged. `start` is where to begin; `homes` holds rooms near where they were.
#[allow(clippy::too_many_arguments)]
fn arrange(cfg: &Cfg, k: usize, rooms: &[Req], below: Option<&Wet>, rng: &mut Rng, iters: usize, start: Option<&Items>, homes: &Homes, hot: f64) -> Sol {
    let segs = segs_of(cfg, k);
    let idx = |n: &String| rooms.iter().position(|r| &r.name == n);
    let pairs = |f: fn(&Req) -> &Vec<String>| -> Vec<(usize, usize)> {
        rooms.iter().enumerate().flat_map(|(i, r)| f(r).iter().filter_map(idx).map(move |j| (i, j)).collect::<Vec<_>>()).filter(|p| p.0 != p.1).collect()
    };
    let host: Vec<Option<usize>> = rooms.iter().map(|r| r.host.as_ref().and_then(idx)).collect();
    let net = Net {
        cfg,
        k,
        rooms,
        segs: &segs,
        below,
        links: pairs(|r| &r.link),
        nears: pairs(|r| &r.near),
        homes: rooms.iter().map(|r| homes.iter().find(|h| h.0 == r.name).map(|h| h.1)).collect(),
    };
    let taken: Vec<usize> = cfg.across[k].iter().map(|x| x.r).collect();
    let lines = |g: usize| cfg.sh.lines[segs[g].piece].as_slice();
    let mut items: Items = match start {
        Some(s) if s.len() == segs.len() => s.clone(),
        _ => {
            let mut items: Items = vec![vec![]; segs.len()];
            let mut left: Vec<f64> = segs.iter().map(|g| g.cap).collect();
            let mut todo: Vec<usize> = (0..rooms.len()).filter(|i| !taken.contains(i) && host[*i].is_none()).collect();
            todo.sort_by(|a, b| rooms[*b].area.total_cmp(&rooms[*a].area));
            for i in todo {
                let nest: Vec<usize> = (0..rooms.len()).filter(|m| host[*m] == Some(i)).collect();
                let value = |j: usize| {
                    let dark = segs[j].lit_all() < 0.5 * (segs[j].s1 - segs[j].s0);
                    left[j]
                        + match (rooms[i].day, dark) {
                            (true, true) => -1e4,
                            (false, true) if left[j] > rooms[i].area => 1e3,
                            _ => 0.0,
                        }
                };
                let Some(j) = (0..segs.len()).max_by(|a, b| value(*a).total_cmp(&value(*b))) else { break };
                left[j] -= rooms[i].area + nest.iter().map(|m| rooms[*m].area).sum::<f64>();
                items[j].push(Item { r: i, n: nest });
            }
            items
        }
    };
    let mut res: Vec<(f64, Vec<Place>)> = items.iter().enumerate().map(|(g, it)| places(&segs[g], it, rooms, cfg.tol, lines(g))).collect();
    let mut cur = net.cost(&items, &res);
    let mut best = (cur, items.clone(), res.clone());
    let count: usize = items.iter().map(Vec::len).sum();
    let iters = if count == 0 { 0 } else { iters };
    let some_row = |items: &Items, rng: &mut Rng| loop {
        let q = rng.below(items.len());
        if !items[q].is_empty() {
            return q;
        }
    };
    for n in 0..iters {
        let t = hot * super::fm::powf(0.05 / hot, n as f64 / iters as f64);
        let mut new = items.clone();
        let j = some_row(&new, rng);
        let a = rng.below(new[j].len());
        let m = rng.unit();
        let x = new[j][a].clone();
        let touched: [usize; 2];
        if x.n.last().is_some_and(|y| host[*y].is_none()) && rng.unit() < 0.35 {
            let Some(y) = new[j][a].n.pop() else { continue };
            let q = rng.below(new.len());
            let at = rng.below(new[q].len() + 1);
            new[q].insert(at, Item { r: y, n: vec![] });
            touched = [j, q];
        } else if m < 0.25 && rooms[x.r].area < SMALL && !rooms[x.r].day && x.n.is_empty() && rooms[x.r].kind != SPARE {
            let q = some_row(&new, rng);
            let b = rng.below(new[q].len());
            let y = &mut new[q][b];
            if y.r == x.r || y.n.len() >= 2 || rooms[y.r].area < SMALL || rooms[y.r].kind == SPARE {
                continue;
            }
            y.n.push(x.r);
            new[j].remove(a);
            touched = [j, q];
        } else if m < 0.6 {
            let q = some_row(&new, rng);
            let b = rng.below(new[q].len());
            let y = new[q][b].clone();
            new[j][a] = y;
            new[q][b] = x;
            touched = [j, q];
        } else if m < 0.7 && new[j].len() > 2 {
            let b = rng.below(new[j].len());
            new[j][a.min(b)..=a.max(b)].reverse();
            touched = [j, j];
        } else if m < 0.78 && new.len() > 1 {
            let q = rng.below(new.len());
            new.swap(j, q);
            touched = [j, q];
        } else {
            let x = new[j].remove(a);
            let q = rng.below(new.len());
            let at = rng.below(new[q].len() + 1);
            new[q].insert(at, x);
            touched = [j, q];
        }
        let mut r2 = res.clone();
        for q in touched {
            r2[q] = places(&segs[q], &new[q], rooms, cfg.tol, lines(q));
        }
        let v = net.cost(&new, &r2);
        if v < cur || rng.unit() < super::fm::exp((cur - v) / t) {
            (items, res, cur) = (new, r2, v);
            if cur < best.0 - 1e-9 {
                best = (cur, items.clone(), res.clone());
            }
        }
    }
    drop(net);
    Sol { cost: best.0, items: best.1, res: best.2, segs }
}

/// Orders of `k` out of `all`, at most `most`.
fn picks(all: &[(usize, usize)], k: usize, most: usize) -> Vec<Vec<(usize, usize)>> {
    let mut out: Vec<Vec<(usize, usize)>> = vec![vec![]];
    for _ in 0..k {
        let mut next: Vec<Vec<(usize, usize)>> = vec![];
        for o in &out {
            for x in all.iter().filter(|x| !o.contains(x)) {
                let mut o2 = o.clone();
                o2.push(*x);
                next.push(o2);
            }
        }
        out = next;
        out.truncate(200);
    }
    out.truncate(most);
    out
}

/// Where a flat's hall meets the landing: at the hall's end, along it, or by a passage through the
/// inner row: (corridor place, passage, hall end at the landing).
pub type Way = (f64, usize, Option<(i8, f64, f64)>, Option<usize>);
fn ways(a: &Ask, x: &Cutting) -> Vec<Way> {
    let c = a.corridor;
    let Some((d0, d1)) = a.door else {
        let links: &[usize] = if x.deep.is_empty() { &[1] } else { &[0, 1, 2] };
        return [0.5, 0.42, 0.58, 0.35, 0.65, 0.28, 0.72, 0.0, 1.0].iter().flat_map(|f| links.iter().map(move |l| (*f, *l, None, None))).collect();
    };
    let ([poly], [u]) = (x.polys.as_slice(), x.dirs.as_slice()) else { return vec![] };
    let p = Piece::of(poly, *u);
    let (u, v) = (p.f.st(d0), p.f.st(d1));
    let mut out = vec![];
    if (u.0 - v.0).abs() < 0.1 {
        let e = usize::from((u.0 - p.lo).abs() >= (u.0 - p.hi).abs());
        let (lo, hi) = (u.1.min(v.1), u.1.max(v.1));
        for f in [0.5, 0.4, 0.6, 0.3, 0.7, 0.2, 0.8, 0.0, 1.0] {
            let t = corridor_at(p.t0, p.t1, c, f);
            if t - c / 2.0 >= lo - 0.01 && t + c / 2.0 <= hi + 0.01 {
                out.push((f, 1, None, Some(e)));
            }
        }
    } else {
        let side: i8 = if (u.1 - p.t0).abs() < (u.1 - p.t1).abs() { -1 } else { 1 };
        let (lo, hi) = (u.0.min(v.0), u.0.max(v.0));
        let d = p.t1 - p.t0 - c;
        let at = |row: f64| if side < 0 { row / d } else { 1.0 - row / d };
        out.push((at(0.0), 1, None, None));
        for row in [1.8, 2.1, 2.4, 2.7] {
            for q in 0..=5 {
                let x = lo + (hi - lo - c) * f64::from(q) / 5.0;
                out.push((at(row), 1, Some((side, x, x + c)), None));
            }
        }
    }
    out
}

/// Kinds that may take a wing's end though a row would hold them.
const ENDS: [&str; 9] = ["living", "lobby", "dining", "retail", "hall", "office", "classroom", "meeting", "staff"];

/// Every workable combination of cuts, corridor, rooms across a wing and stairs, best fit first.
/// `stop` ends the search early.
/// `only`: just these cuttings and corridors.
pub fn configs(a: &Ask, only: Option<&[(usize, Way)]>, stop: &dyn Fn() -> bool) -> Vec<Cfg> {
    let (c, tol, n) = (a.corridor, a.tol, a.storeys.len());
    let ring = &a.out.ring;
    let total: f64 = a.storeys.iter().flatten().map(|r| r.area).sum();
    let gross = area(ring).abs();
    let flight = if a.home || total < 250.0 { 0.95 } else { 1.2 };
    let (sw, sd) = u_stair(a.storey_h, flight);
    let ns = a.stairs.unwrap_or(if n == 1 { 0 } else if a.home || gross < 260.0 { 1 } else { 2 }).min(2);
    let lift = a.lift.unwrap_or(n > 2 && !a.home) && ns > 0;
    let diag = ring.iter().flat_map(|p| ring.iter().map(move |q| dist(*p, *q))).fold(0.0, f64::max);
    let cen = ring.iter().fold((0.0, 0.0), |s, q| add(s, *q, 1.0 / ring.len() as f64));
    let unit = a.door.is_some();
    let mut out = vec![];
    for (xi, x) in cuttings(a.out, c).into_iter().enumerate() {
        let list: Vec<Way> = match only {
            Some(o) => o.iter().filter(|w| w.0 == xi).map(|w| w.1).collect(),
            None => ways(a, &x),
        };
        for way in list {
            let (f, link, passage, shut) = way;
            if stop() {
                return out;
            }
            let Some(sh) = Shape::new(a.out, a.blind, &x, c, f, link, passage, a.grid.unwrap_or(6.0)) else { continue };
            let sh = Arc::new(sh);
            let frees: Vec<(usize, usize)> =
                sh.p.iter().enumerate().flat_map(|(i, p)| [(i, 0), (i, 1)].into_iter().filter(move |e| p.free[e.1])).filter(|e| Some(e.1) != shut).collect();
            let deepest = sh.strips.iter().flat_map(|s| s.poly.iter().map(|q| (q.1 - sh.p[s.piece].tc).abs())).fold(0.0, f64::max) - c / 2.0;
            if deepest < if unit { 1.6 } else { 2.4 } {
                continue;
            }
            // rows deeper than daylight reaches, by their share of the plan
            let long: f64 = sh.strips.iter().map(|s| s.b - s.a).sum();
            let deep: f64 = sh
                .strips
                .iter()
                .map(|s| {
                    let (lo, hi) = span(&s.poly, (s.a + s.b) / 2.0);
                    (hi - lo - 7.2).max(0.0) * (s.b - s.a)
                })
                .sum::<f64>()
                / long.max(1.0);
            // rooms too large for a row go across the end of a wing
            let per: Vec<Vec<Vec<(usize, (usize, usize))>>> = a
                .storeys
                .iter()
                .enumerate()
                .map(|(k, rs)| {
                    let mut by: Vec<usize> = (0..rs.len()).filter(|i| rs[*i].host.is_none()).collect();
                    by.sort_by(|x, y| rs[*y].area.total_cmp(&rs[*x].area));
                    let is_big = |i: usize| rs[i].area > 2.3 * deepest * deepest || rs[i].kind == "gym";
                    let big: Vec<usize> = by.iter().filter(|i| is_big(**i)).take(frees.len()).copied().collect();
                    let with = |v: &[usize], most: usize| -> Vec<Vec<(usize, (usize, usize))>> {
                        picks(&frees, v.len(), most).into_iter().map(|e| v.iter().copied().zip(e).collect()).collect()
                    };
                    let mut o = with(&big, 12);
                    if big.len() < frees.len() && (k == 0 || a.home) {
                        for i in by.iter().filter(|i| !big.contains(i) && rs[**i].area > 0.75 * deepest * deepest && ENDS.contains(&rs[**i].kind.as_str())).take(2) {
                            let mut v = big.clone();
                            v.push(*i);
                            o.extend(with(&v, 12));
                        }
                    }
                    o.truncate(24);
                    o
                })
                .collect();
            let combos = per.iter().map(Vec::len).fold(1usize, |x, y| x.saturating_mul(y)).min(60);
            for combo in 0..combos {
                let mut m = combo;
                let mut across: Vec<Vec<Across>> = vec![];
                for (k, o) in per.iter().enumerate().rev() {
                    let pick = &o[m % o.len()];
                    m /= o.len();
                    let row: Option<Vec<Across>> = pick
                        .iter()
                        .map(|&(r, (piece, end))| {
                            let p = &sh.p[piece];
                            let w = p.wide(end, a.storeys[k][r].area)?;
                            (w <= 0.75 * (p.hi - p.lo) && w >= a.storeys[k][r].side).then_some(Across { r, piece, end, w })
                        })
                        .collect();
                    let Some(row) = row else { break };
                    across.push(row);
                }
                if across.len() < n {
                    continue;
                }
                across.reverse();
                let most = |piece: usize, end: usize| across.iter().flatten().filter(|x| x.piece == piece && x.end == end).map(|x| x.w).fold(0.0, f64::max);
                // the corridor network stays whole
                let cut = sh.p.iter().enumerate().any(|(i, p)| {
                    let (lo, hi) = (p.lo + most(i, 0) - 1e-6, p.hi - most(i, 1) + 1e-6);
                    p.stubs.iter().map(|s| (s.1, s.2)).chain(p.need.iter().copied()).any(|s| s.0 < lo || s.1 > hi)
                });
                if cut {
                    continue;
                }
                let reach = |si: usize| {
                    let s = &sh.strips[si];
                    let p = &sh.p[s.piece];
                    (s.a.max(p.lo + most(s.piece, 0)), s.b.min(p.hi - most(s.piece, 1)))
                };
                let mut spots: Vec<Core> = vec![];
                for (si, s) in sh.strips.iter().enumerate().filter(|_| ns > 0) {
                    let p = &sh.p[s.piece];
                    let (a0, b0) = reach(si);
                    let (lo, hi) = span(&s.poly, (a0 + b0) / 2.0);
                    let d = hi - lo;
                    let turn = d < sd - 0.05;
                    // a bent wing narrows toward its centre
                    let w = if turn { sd } else { sw } / (1.0 - p.f.k() * hi.max(0.0));
                    if b0 - a0 < w || d < sw - 0.05 {
                        continue;
                    }
                    let dark = !sh.lit(s.piece, ((a0 + b0) / 2.0, if s.side > 0 { hi } else { lo }), 0);
                    for (place, x0) in [(0u8, a0), (1, (a0 + b0 - w) / 2.0), (2, b0 - w)] {
                        if place == 1 && b0 - a0 < w + 4.0 {
                            continue;
                        }
                        let (l, r) = (span(&s.poly, x0 + 0.02), span(&s.poly, x0 + w - 0.02));
                        if (l.1 - l.0).min(r.1 - r.0) < if turn { sw } else { sd } - 0.05 {
                            continue;
                        }
                        let at = p.f.xy((x0 + w / 2.0, p.tc));
                        spots.push(Core { strip: si, piece: s.piece, side: s.side, a: x0, b: x0 + w, dark, at, turn, place, lift: false, bay: 0.0 });
                    }
                }
                let value = |v: &[Core]| {
                    let dark: f64 = v.iter().map(|s| if s.dark { 0.0 } else { 1.5 }).sum();
                    dark + if v.len() == 1 { 0.12 * dist(v[0].at, cen) } else { 0.0 }
                };
                let mut cores: Vec<Vec<Core>> = match ns {
                    0 => vec![vec![]],
                    1 => spots.iter().map(|s| vec![s.clone()]).collect(),
                    _ => {
                        let mut v = vec![];
                        for (i, x) in spots.iter().enumerate() {
                            for (j, y) in spots.iter().enumerate() {
                                let apart = x.strip != y.strip || x.a >= y.b || y.a >= x.b;
                                if i != j && apart && dist(x.at, y.at) > 0.38 * diag {
                                    v.push(vec![x.clone(), y.clone()]);
                                }
                            }
                        }
                        v
                    }
                };
                cores.sort_by(|x, y| value(x).total_cmp(&value(y)));
                for core in cores.iter().take(6) {
                    for lobby in [false, true] {
                        if lobby && !lift {
                            continue;
                        }
                        let mut core = core.clone();
                        if lift && lobby {
                            let (lo, hi) = reach(core[0].strip);
                            let x = &mut core[0];
                            x.bay = LIFT.0;
                            if x.place == 2 {
                                x.a -= x.bay;
                            } else {
                                x.b += x.bay;
                            }
                            let clash = core.len() > 1 && core[0].strip == core[1].strip && core[0].a < core[1].b && core[1].a < core[0].b;
                            if core[0].a < lo - 1e-6 || core[0].b > hi + 1e-6 || clash {
                                continue;
                            }
                        } else if lift {
                            core[0].lift = true;
                        }
                        let room = |across: &[Vec<Across>], k: usize| -> f64 {
                            let rows: f64 = free_rows(&sh, &core, &across[k]).into_iter().map(|r| row_area(&sh, r)).sum();
                            let rest: f64 = a.storeys[k].iter().enumerate().filter(|(i, _)| !across[k].iter().any(|x| x.r == *i)).map(|(_, r)| r.area).sum();
                            rows - rest - if lift && !lobby { LIFT.0 * LIFT.1 } else { 0.0 }
                        };
                        if lift && !lobby && (0..n).any(|k| !free_rows(&sh, &core, &across[k]).iter().any(|r| r.3 && r.2 - r.1 > LIFT.0 + LEG + 1.0)) {
                            continue;
                        }
                        let need: Vec<f64> = a.storeys.iter().map(|rs| rs.iter().map(|r| r.area).sum::<f64>().max(1.0)).collect();
                        // a room across the wing takes its share of what the storey has over or under
                        let wide: Vec<Vec<Across>> = (0..n)
                            .map(|k| {
                                let x = (room(&across, k) / need[k]).clamp(-0.8 * tol, 0.8 * tol);
                                across[k].iter().map(|t| fit_end(&sh, &core, *t, a.storeys[k][t.r].area * (1.0 + x), false)).collect()
                            })
                            .collect();
                        let slack: Vec<f64> = (0..n).map(|k| room(&wide, k)).collect();
                        let open_end = |e: &&(usize, usize)| !wide[0].iter().any(|x| (x.piece, x.end) == **e) && sh.lit(e.0, sh.p[e.0].end(e.1), 0);
                        let lob = wide[0].iter().find(|x| ENDS[..6].contains(&a.storeys[0][x.r].kind.as_str()));
                        let entry = match (unit, lob) {
                            (true, _) => Some((0.0, 0.0)),
                            (_, Some(x)) => Some(sh.p[x.piece].f.xy(sh.p[x.piece].end(x.end))),
                            _ => frees.iter().find(open_end).map(|e| sh.p[e.0].f.xy(sh.p[e.0].end(e.1))),
                        };
                        let lack = slack.iter().zip(&need).map(|(s, n)| -s - n * tol).fold(f64::MIN, f64::max);
                        let over: f64 = slack.iter().zip(&need).map(|(s, n)| (s / n - tol).max(0.0) * 25.0 + s.abs() / n * 4.0).sum();
                        let mut quick = over + value(&core) + 12.0 * deep + if lobby { 2.0 } else { 0.0 } + if entry.is_none() { 4.0 } else { 0.0 };
                        if let (Some(e), Some(front)) = (entry, a.front.filter(|_| !unit)) {
                            let r = &a.out.ring;
                            let on = (0..r.len()).any(|i| a.out.edge[i] == front && on_seg(e, r[i], r[(i + 1) % r.len()], 0.3));
                            quick += if on { 0.0 } else { 5.0 };
                        }
                        let mut sig: Vec<i64> = vec![sh.p.len() as i64, i64::from(lobby)];
                        for p in &sh.p {
                            let u = p.f.dir();
                            sig.extend([((p.tc - p.t0) * 10.0).round() as i64, (u.0 * 100.0).round() as i64, (u.1 * 100.0).round() as i64]);
                        }
                        sig.extend(wide.iter().map(|t| t.len() as i64));
                        out.push(Cfg {
                            from: (xi, way),
                            sh: sh.clone(),
                            across: wide,
                            wet_at: core.first().map(|c| c.at),
                            core,
                            tol,
                            unit,
                            flight,
                            entry,
                            slack,
                            need,
                            lack,
                            quick,
                            sig,
                            rooms: vec![],
                            sol: vec![],
                            cost: 0.0,
                        });
                    }
                }
            }
        }
    }
    out.sort_by(|x, y| x.quick.total_cmp(&y.quick));
    out
}

/// The room across a wing's end at area `want`, clear of stairs and passages and without a sliver
/// left beside a stair.
fn fit_end(sh: &Shape, core: &[Core], t: Across, want: f64, firm: bool) -> Across {
    let p = &sh.p[t.piece];
    let Some(mut w) = p.wide(t.end, want) else { return t };
    let room = |a: f64, b: f64| if t.end == 0 { a - p.lo } else { p.hi - b };
    for q in core.iter().filter(|q| q.piece == t.piece) {
        w = w.min(room(q.a, q.b));
    }
    for (a, b) in p.stubs.iter().map(|s| (s.1, s.2)).chain(p.need.iter().copied()) {
        w = w.min(room(a, b));
    }
    for q in core.iter().filter(|q| q.piece == t.piece) {
        let gap = room(q.a, q.b) - w;
        if gap > 0.0 && gap < 1.6 && gap / w < if firm { 0.02 } else { 0.1 } {
            w += gap;
        }
    }
    Across { w, ..t }
}

/// Spare areas that take up what a storey has over.
fn spares(cfg: &Cfg, k: usize) -> usize {
    let s = cfg.slack[k];
    match s > (0.5 * cfg.tol * cfg.need[k]).max(6.0) {
        false => 0,
        true if cfg.unit => 0,
        true => 1 + usize::from(s > 50.0),
    }
}

/// The corridor moved a little sideways where that suits the rows on its two sides better.
fn balance(a: &Ask, c: &mut Cfg, iters: usize, stop: &dyn Fn() -> bool) {
    let base = c.clone();
    let start: Vec<Items> = base.sol.iter().map(|s| s.items.clone()).collect();
    let alike = |d: &Cfg| {
        let across = |c: &Cfg| c.across.iter().map(|v| v.iter().map(|x| (x.r, x.piece, x.end)).collect::<Vec<_>>()).collect::<Vec<_>>();
        let core = |c: &Cfg| c.core.iter().map(|x| (x.strip, x.place, x.turn, x.lift, x.bay > 0.0)).collect::<Vec<_>>();
        let spare = |c: &Cfg| (0..c.slack.len()).map(|k| spares(c, k)).collect::<Vec<_>>();
        d.lack <= 0.0 && across(d) == across(&base) && core(d) == core(&base) && spare(d) == spare(&base)
    };
    for by in [-0.08, -0.05, -0.025, 0.025, 0.05, 0.08] {
        let mut from = base.from;
        from.1 .0 += by;
        if stop() || !(0.0..=1.0).contains(&from.1 .0) {
            continue;
        }
        let Some(mut d) = configs(a, Some(&[from]), stop).into_iter().find(alike) else { continue };
        Arc::make_mut(&mut d.sh).lines.clone_from(&base.sh.lines);
        solve(&mut d, a.storeys, iters, 1, Some(&start), &[]);
        if d.cost < c.cost {
            *c = d;
        }
    }
}

/// Rooms of every storey arranged from the ground up; an equal storey repeats the one below.
pub fn solve(cfg: &mut Cfg, storeys: &[Vec<Req>], iters: usize, seed: u64, start: Option<&[Items]>, homes: &[Homes]) {
    let mut rng = Rng::new(seed);
    let rooms: Vec<Vec<Req>> = storeys
        .iter()
        .enumerate()
        .map(|(k, rs)| {
            let mut v = rs.clone();
            let (s, m) = (cfg.slack[k], spares(cfg, k));
            if m > 0 {
                v.extend((0..m).map(|i| Req::spare(if m == 1 { "Spare area".into() } else { format!("Spare area {}", i + 1) }, s / m as f64)));
            }
            v
        })
        .collect();
    let blind = |k: usize| cfg.sh.blind.get(k).cloned().unwrap_or_default();
    let none: Homes = vec![];
    let mut sol: Vec<Sol> = vec![];
    let mut wet: Option<Wet> = None;
    for k in 0..rooms.len() {
        let same = k > 0 && rooms[k] == rooms[k - 1] && blind(k) == blind(k - 1) && cfg.across[k] == cfg.across[k - 1];
        let (from, n) = if same { (Some(&sol[k - 1].items), 0) } else { (start.and_then(|s| s.get(k)), iters) };
        let hot = if start.is_some() { 0.6 } else { 6.0 };
        let s = arrange(cfg, k, &rooms[k], wet.as_ref(), &mut rng, n, from, homes.get(k).unwrap_or(&none), hot);
        wet = Some(
            s.segs.iter().zip(&s.res).flat_map(|(g, (_, pl))| pl.iter().filter(|x| rooms[k][x.r].wet).map(|x| (g.piece, g.side, x.a, x.b)).collect::<Vec<_>>()).collect(),
        );
        sol.push(s);
    }
    cfg.cost = cfg.quick + sol.iter().map(|s| s.cost).sum::<f64>();
    cfg.rooms = rooms;
    cfg.sol = sol;
}

/// Column spacing that suits the rooms found: walls on the lines, doors clear of them.
fn pick_grid(cfg: &mut Cfg) {
    let mut best: Option<(f64, Vec<Vec<f64>>)> = None;
    for t in [6.0, 5.4, 5.7, 6.3, 6.6, 6.9, 7.2, 7.5, 7.8, 8.1, 4.8, 5.1] {
        let lines: Vec<Vec<f64>> = cfg.sh.p.iter().map(|p| bays(p, t)).collect();
        let mut v = 0.1 * (t - 6.6f64).abs();
        for (g, (_, pl)) in cfg.sol.iter().flat_map(|s| s.segs.iter().zip(&s.res)) {
            let ln = &lines[g.piece];
            for (i, x) in pl.iter().enumerate() {
                let (mut a, mut b) = (x.a, x.b);
                if !x.nest {
                    if b < g.s1 - 0.01 {
                        v += 0.3 * (ln.iter().map(|l| (b - l).abs()).fold(f64::MAX, f64::min) / 0.6).min(1.0);
                    }
                    for y in pl[..i].iter().rev().take_while(|y| y.nest) {
                        if y.a < x.a + 0.02 {
                            a = a.max(y.b);
                        } else {
                            b = b.min(y.a);
                        }
                    }
                }
                if !door_room(a, b, ln) {
                    v += 1.0;
                }
            }
        }
        if best.as_ref().is_none_or(|b| v < b.0) {
            best = Some((v, lines));
        }
    }
    if let Some((_, lines)) = best {
        Arc::make_mut(&mut cfg.sh).lines = lines;
    }
}

/// How hard to look.
pub struct Effort {
    pub picks: usize,
    pub first: usize,
    pub last: usize,
    pub seeds: u64,
    pub keep: usize,
}

/// The best few arrangements, each of another shape.
pub fn best_of(all: Vec<Cfg>, a: &Ask, grid: bool, e: &Effort, stop: &dyn Fn() -> bool) -> Vec<Cfg> {
    let storeys = a.storeys;
    let mut seen: Vec<(Vec<i64>, usize)> = vec![];
    let mut pick: Vec<Cfg> = vec![];
    for c in all.into_iter().filter(|c| c.lack <= 0.0) {
        let n = match seen.iter_mut().find(|s| s.0 == c.sig) {
            Some(s) => {
                s.1 += 1;
                s.1
            }
            None => {
                seen.push((c.sig.clone(), 1));
                1
            }
        };
        if n <= 2 {
            pick.push(c);
        }
        if pick.len() >= e.picks {
            break;
        }
    }
    for c in &mut pick {
        if stop() {
            return vec![];
        }
        solve(c, storeys, e.first, 1, None, &[]);
    }
    pick.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    let mut fin: Vec<Cfg> = vec![];
    for c in pick {
        if fin.len() < e.keep && !fin.iter().any(|f| f.sig == c.sig) {
            fin.push(c);
        }
    }
    for c in &mut fin {
        if !grid {
            pick_grid(c);
        }
        let mut best: Option<Cfg> = None;
        for seed in 1..=e.seeds {
            if stop() {
                return vec![];
            }
            let mut d = c.clone();
            solve(&mut d, storeys, e.last, seed, None, &[]);
            if best.as_ref().is_none_or(|b| d.cost < b.cost) {
                best = Some(d);
            }
        }
        if let Some(b) = best {
            *c = b;
        }
        if !c.unit {
            balance(a, c, e.first, stop);
        }
    }
    fin.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    fin
}

/// Room centres on the corridor line, per storey, for keeping rooms where they are.
pub fn homes_of(cfg: &Cfg) -> Vec<Homes> {
    cfg.sol
        .iter()
        .zip(&cfg.rooms)
        .map(|(s, rooms)| {
            let mut v: Homes = vec![];
            for (g, (_, pl)) in s.segs.iter().zip(&s.res) {
                let p = &cfg.sh.p[g.piece];
                v.extend(pl.iter().map(|x| (rooms[x.r].name.clone(), p.f.xy(((x.a + x.b) / 2.0, p.tc)))));
            }
            v
        })
        .collect()
}

/// The same shape, stairs and order with a changed list of rooms: rooms stay where they were as far
/// as their row allows. None where a storey no longer fits.
pub fn rearrange(old: &Cfg, storeys: &[Vec<Req>], iters: usize) -> Option<Cfg> {
    let mut cfg = old.clone();
    if storeys.len() != old.rooms.len() {
        return None;
    }
    let mut start: Vec<Items> = vec![];
    for (k, rs) in storeys.iter().enumerate() {
        let was = &old.rooms[k];
        let find = |i: usize| rs.iter().position(|r| r.name == was[i].name);
        let mut across = vec![];
        for t in &old.across[k] {
            if let Some(r) = find(t.r) {
                let t2 = Across { r, ..*t };
                across.push(if rs[r].area == was[t.r].area { t2 } else { fit_end(&cfg.sh, &cfg.core, t2, rs[r].area, rs[r].firm) });
            }
        }
        cfg.across[k] = across;
        cfg.need[k] = rs.iter().map(|r| r.area).sum::<f64>().max(1.0);
        let rows: f64 = free_rows(&cfg.sh, &cfg.core, &cfg.across[k]).into_iter().map(|r| row_area(&cfg.sh, r)).sum();
        let rest: f64 = rs.iter().enumerate().filter(|(i, _)| !cfg.across[k].iter().any(|x| x.r == *i)).map(|(_, r)| r.area).sum();
        cfg.slack[k] = rows - rest - if cfg.core.iter().any(|c| c.lift) { LIFT.0 * LIFT.1 } else { 0.0 };
        // the old order with gone rooms left out and new ones at the end of the emptiest row
        let mut items: Items = old.sol[k]
            .items
            .iter()
            .map(|row| {
                row.iter()
                    .filter_map(|it| {
                        let n: Vec<usize> = it.n.iter().filter_map(|i| find(*i)).collect();
                        find(it.r).map(|r| Item { r, n })
                    })
                    .collect()
            })
            .collect();
        let in_row = |items: &Items, i: usize| items.iter().flatten().any(|it| it.r == i || it.n.contains(&i));
        let spare = |v: f64, need: f64| v > (0.5 * cfg.tol * need).max(6.0);
        let mut count = rs.len();
        if spare(cfg.slack[k], cfg.need[k]) {
            count += if cfg.slack[k] > 50.0 { 2 } else { 1 };
        }
        let areas: Vec<f64> = rs.iter().map(|r| r.area).collect();
        for i in 0..count {
            if in_row(&items, i) || cfg.across[k].iter().any(|x| x.r == i) {
                continue;
            }
            if let Some(h) = rs.get(i).and_then(|r| r.host.as_ref()).and_then(|h| rs.iter().position(|r| &r.name == h)) {
                if let Some(it) = items.iter_mut().flatten().find(|it| it.r == h) {
                    it.n.push(i);
                    continue;
                }
            }
            let held = |row: &Vec<Item>| row.iter().flat_map(|it| std::iter::once(it.r).chain(it.n.iter().copied())).map(|r| areas.get(r).copied().unwrap_or(0.0)).sum::<f64>();
            let caps: Vec<f64> = segs_of(&cfg, k).iter().map(|g| g.cap).collect();
            if caps.len() != items.len() {
                break;
            }
            let Some(j) = (0..items.len()).max_by(|a, b| (caps[*a] - held(&items[*a])).total_cmp(&(caps[*b] - held(&items[*b])))) else { break };
            items[j].push(Item { r: i, n: vec![] });
        }
        start.push(items);
    }
    cfg.lack = cfg.slack.iter().zip(&cfg.need).map(|(s, n)| -s - n * cfg.tol).fold(f64::MIN, f64::max);
    if cfg.lack > 0.0 {
        return Some(cfg);
    }
    let homes = homes_of(old);
    solve(&mut cfg, storeys, 0, 1, Some(&start), &homes);
    let still = cfg.clone();
    solve(&mut cfg, storeys, iters, 1, Some(&start), &homes);
    Some(if still.cost <= cfg.cost + 1.0 { still } else { cfg })
}
