// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The dark interior behind the corridor. The programme that found no facade takes deep rooms
//! there, each cut by its asked area off the end of a slab that touches the corridor; the
//! rest becomes rooms of the asked programme in sensible sizes, and stays storage only up to
//! the leftover share.

use super::{footprint, public, rings, rule, to_p, to_v, Frame, Region, RoomKind, RoomReq, Unit, P};

const BIG: f64 = 1.0e4;

/// What the interior could not take: its area, and the rooms (count, area) it did take.
pub(super) struct Hold {
    pub area: f64,
    pub fit: usize,
    pub fit_area: f64,
}

pub(super) struct Plan<'a> {
    pub dirs: &'a [P],
    /// The kind the leftover becomes: the programme's largest, or none (storage stays).
    pub lead: Option<RoomKind>,
    /// Storage the floor may keep, m2.
    pub budget: f64,
    pub name: &'a dyn Fn(RoomKind) -> String,
}

/// The kind of the largest work or sales room the programme asks for.
pub(super) fn lead_kind(rooms: &[RoomReq]) -> Option<RoomKind> {
    use RoomKind::{Gym, Meeting, Office, Retail, Staff, Workshop};
    let mut best: Option<(RoomKind, f64)> = None;
    for r in rooms.iter().filter(|r| matches!(r.kind, Office | Retail | Workshop | Meeting | Staff | Gym)) {
        let total: f64 = rooms.iter().filter(|x| x.kind == r.kind).map(|x| x.area * f64::from(x.count.max(1))).sum();
        if !best.is_some_and(|b| total <= b.1) {
            best = Some((r.kind, total));
        }
    }
    best.map(|b| b.0)
}

fn area_of(rs: &[Region]) -> f64 {
    rs.iter().map(footprint::region_area).sum()
}

/// The part of `r` between two lines across `f.u` (an open end has no line).
fn slab(r: &Region, f: &Frame, x0: Option<f64>, x1: Option<f64>) -> Vec<Region> {
    let mut cuts = vec![];
    if let Some(a) = x1 {
        cuts.push(to_v(&f.rect(a, a + BIG, -BIG, BIG)));
    }
    if let Some(a) = x0 {
        cuts.push(to_v(&f.rect(a - BIG, a, -BIG, BIG)));
    }
    if cuts.is_empty() {
        return vec![r.clone()];
    }
    let Some(ps) = ddc_geom::poly::subtract(&rings(r), &cuts) else { return vec![] };
    ps.into_iter()
        .filter_map(|(outer, holes)| {
            let outer = footprint::clean(&to_p(&outer), true)?;
            let holes = holes.iter().filter_map(|h| footprint::clean(&to_p(h), false)).collect();
            Some(Region { outer, holes })
        })
        .collect()
}

/// The longer (or with `across` the shorter) of the plate's two directions over `r`: its frame
/// and the extent of `r` along it.
fn axis(r: &Region, dirs: &[P], across: bool) -> (Frame, f64, f64) {
    let d = dirs.first().copied().unwrap_or((1.0, 0.0));
    let n = (-d.1, d.0);
    let ext = |u: P| {
        let f = Frame { o: (0.0, 0.0), u };
        let xs: Vec<f64> = r.outer.iter().map(|&p| f.local(p).0).collect();
        (xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max))
    };
    let (a, b) = (ext(d), ext(n));
    let first = a.1 - a.0 >= b.1 - b.0;
    let (u, e) = if first != across { (d, a) } else { (n, b) };
    (Frame { o: (0.0, 0.0), u }, e.0, e.1)
}

/// Cuts `target` m2 off the low end of `r` along `f`: the piece cut off and the rest.
fn cut(r: &Region, f: &Frame, x0: f64, x1: f64, target: f64) -> (Vec<Region>, Vec<Region>) {
    let (mut lo, mut hi) = (x0, x1);
    for _ in 0..40 {
        let m = (lo + hi) / 2.0;
        if area_of(&slab(r, f, None, Some(m))) < target {
            lo = m;
        } else {
            hi = m;
        }
    }
    let s = (lo + hi) / 2.0;
    (slab(r, f, None, Some(s)), slab(r, f, Some(s), None))
}

/// A room of `area` m2 out of the smallest piece that holds it: a slab across the piece at
/// least `w` wide, cut to length at its end so the room keeps a wall on the corridor. A rest
/// too small for a room goes with the room.
fn take(pieces: &mut Vec<Region>, area: f64, dirs: &[P], w: f64) -> Option<Vec<Region>> {
    let min = w * w;
    let i = (0..pieces.len())
        .filter(|&i| footprint::region_area(&pieces[i]) >= area * 0.97)
        .min_by(|&a, &b| footprint::region_area(&pieces[a]).total_cmp(&footprint::region_area(&pieces[b])))?;
    let r = pieces.remove(i);
    let a = footprint::region_area(&r);
    if a - area < min {
        return Some(vec![r]);
    }
    let (f, x0, x1) = axis(&r, dirs, false);
    let span = a / (x1 - x0).max(1e-6);
    let (lo, hi) = cut(&r, &f, x0, x1, (w * span).max(area).min(a));
    if lo.len() != 1 || hi.iter().any(|h| footprint::region_area(h) < 1e-6) {
        pieces.push(r);
        return None;
    }
    pieces.extend(hi);
    let slab_area = area_of(&lo);
    let s = lo.into_iter().next()?;
    if slab_area - area < min {
        return Some(vec![s]);
    }
    let (g, y0, y1) = axis(&s, dirs, false);
    let (room, rest) = cut(&s, &g, y0, y1, area);
    pieces.extend(rest);
    Some(room)
}

/// `r` cut into rooms of about `per` m2, deep enough that none is narrower than `w`.
fn carve(r: Region, dirs: &[P], per: f64, w: f64) -> Vec<Region> {
    let min = w * w;
    let (_, x0, x1) = axis(&r, dirs, false);
    let per = per.max(w * footprint::region_area(&r) / (x1 - x0).max(1e-6));
    let mut out = vec![];
    let mut rest = vec![r];
    while let Some(r) = rest.pop() {
        let a = footprint::region_area(&r);
        if a < per * 1.5 {
            out.push(r);
            continue;
        }
        let (f, x0, x1) = axis(&r, dirs, false);
        let (lo, hi) = cut(&r, &f, x0, x1, per);
        let lo_a = area_of(&lo);
        if lo.is_empty() || hi.is_empty() || lo_a < min || a - lo_a < min {
            out.push(r);
            continue;
        }
        out.extend(lo);
        rest.extend(hi);
    }
    out
}

/// The rooms of the interior pieces: the spilled programme first, largest first, then the
/// leftover. Err when a spilled room finds no piece.
pub(super) fn rooms(mut pieces: Vec<Region>, spill: &[RoomReq], p: &Plan) -> Result<Vec<(Region, Unit)>, Hold> {
    let w = rule("room.interior_width");
    let total = area_of(&pieces);
    let mut out = vec![];
    let mut order: Vec<&RoomReq> = spill.iter().collect();
    order.sort_by(|a, b| b.area.total_cmp(&a.area));
    let (mut fit, mut fit_area, mut failed) = (0usize, 0.0, false);
    for r in order {
        match take(&mut pieces, r.area, p.dirs, w) {
            Some(rs) => {
                out.extend(rs.into_iter().map(|x| (x, public(r.kind, r.name.clone(), Some(r.area)))));
                fit += 1;
                fit_area += r.area;
            }
            None => failed = true,
        }
    }
    if failed {
        return Err(Hold { area: total, fit, fit_area });
    }
    // the smallest pieces stay storage while the share lasts; the others become the programme
    let areas: Vec<f64> = pieces.iter().map(footprint::region_area).collect();
    let mut by_size: Vec<usize> = (0..pieces.len()).collect();
    by_size.sort_by(|&a, &b| areas[a].total_cmp(&areas[b]));
    let mut left = p.budget;
    let mut store = vec![false; pieces.len()];
    for i in by_size {
        if p.lead.is_none() || areas[i] <= left || areas[i] < w * w {
            store[i] = true;
            left = (left - areas[i]).max(0.0);
        }
    }
    for (i, r) in pieces.into_iter().enumerate() {
        match p.lead {
            Some(kind) if !store[i] => {
                for x in carve(r, p.dirs, rule("room.interior_area"), w) {
                    out.push((x, public(kind, (p.name)(kind), None)));
                }
            }
            _ => out.push((r, public(RoomKind::Storage, (p.name)(RoomKind::Storage), None))),
        }
    }
    Ok(out)
}
