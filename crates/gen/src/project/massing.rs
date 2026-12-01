// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Massing from bars: L, U and courtyard blocks are copies of the double-loaded bar turned
//! round corner halls that join their corridor ends; a stepped block (set back, podium or
//! cantilever) is two variants of the bar, one above the other, their stairs on one axis.

use super::build::{build_bar, build_bar_one_stair, place, place_fit};
use super::design::Massing;
use super::facade;
use super::fit_rules::Placed;
use super::furnish::RoomIn;
use super::limits::BAND_DEPTH;
use super::{slots, GHvac, GProject, PRole, PRoom, PStorey, ProjectSpec, RoomKind};
use crate::check::dist_to_seg;
use crate::{GFixture, GLayout, GOpening, GRoom, GWall, GenError, WallRole};
use std::collections::HashSet;

type P = (f64, f64);

const EPS: f64 = 1e-6;
const DOOR: f64 = 1.2;
const DOOR_H: f64 = 2.1;
/// Clear strip round a door swing on a side the fit-out no longer reads.
const DOOR_GAP: f64 = 0.15;
/// Set-back of a podium when the brief names none, m.
const PODIUM_STEP: f64 = 3.0;
const MAX_STAIRS: usize = (slots::SHAFTS - slots::STAIRS) as usize;
const MAX_SHAFTS: usize = (slots::GRIDS - slots::SHAFTS) as usize;

/// How far off a wall's centre line its sides are probed for rooms, m.
const JOINT_PROBE: f64 = 0.1;

fn infeasible(s: impl Into<String>) -> GenError {
    GenError::Infeasible(s.into())
}

pub(super) fn compose(spec: &ProjectSpec, base: &ProjectSpec) -> Result<GProject, GenError> {
    let p = match spec.design.step_at(spec.floors) {
        Some(k0) => stepped(spec, base, k0 as usize)?,
        None => wings(spec, base)?,
    };
    for (k, s) in p.storeys.iter().enumerate() {
        caps(&s.layout, k)?;
        crate::check::validate_layout(&s.layout)
            .map_err(|e| infeasible(format!("{} massing, floor {}: {e}", spec.design.massing.name(), k + 1)))?;
    }
    Ok(p)
}

fn caps(l: &GLayout, k: usize) -> Result<(), GenError> {
    let caps = [
        (l.walls.len(), (slots::OPENINGS - slots::WALLS) as usize, "walls"),
        (l.openings.len(), (slots::ROOMS - slots::OPENINGS) as usize, "openings"),
        (l.rooms.len(), (slots::SLAB - slots::ROOMS) as usize, "rooms"),
        (l.stairs.len(), MAX_STAIRS, "stairs"),
        (l.shafts.len(), MAX_SHAFTS, "shafts"),
        (l.columns.len(), slots::MAX_COLUMNS as usize, "columns"),
    ];
    for (have, cap, what) in caps {
        if have > cap {
            return Err(infeasible(format!(
                "{have} {what} on floor {}; at most {cap}: a shorter program per wing",
                k + 1
            )));
        }
    }
    Ok(())
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<P> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

fn bbox(r: &[P]) -> (P, P) {
    r.iter().fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(lo, hi), p| {
        ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1)))
    })
}

pub(super) fn ring_area(r: &[P]) -> f64 {
    let n = r.len();
    ((0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>() / 2.0).abs()
}

/// The atrium: the ground slab runs through the court as its floor, the upper slabs stay
/// open round it, and a flat roof closes it at the top.
pub(super) fn roof_court(p: &mut GProject) -> Result<(), GenError> {
    let Some(c) = p.court.clone() else {
        return Err(infeasible("the atrium roofs a courtyard: design.massing courtyard"));
    };
    let ground = &mut p.storeys[0].layout.slab_holes;
    let before = ground.len();
    ground.retain(|h| *h != c);
    if ground.len() == before {
        return Err(infeasible("the courtyard is missing from the ground slab"));
    }
    p.extra_roofs.push(super::PRoof {
        ring: c.clone(),
        slope: super::FLAT_FALL_DEG,
        overhang: 0.0,
        ..p.roof.clone()
    });
    let area = ring_area(&c);
    p.metrics.push(("atrium_area", area));
    for (k, v) in &mut p.metrics {
        if *k == "gross_floor_area" {
            *v += area;
        }
    }
    Ok(())
}

fn set_metrics(p: &mut GProject) {
    let pts: Vec<P> = p.storeys.iter().flat_map(|s| s.layout.slab.clone()).collect();
    let (lo, hi) = bbox(&pts);
    p.footprint = (hi.0 - lo.0, hi.1 - lo.1);
    let gfa: f64 = p
        .storeys
        .iter()
        .map(|s| ring_area(&s.layout.slab) - p.court.as_deref().map_or(0.0, ring_area))
        .sum();
    let rooms: usize = p.storeys.iter().map(|s| s.rooms.len()).sum();
    for (k, v) in &mut p.metrics {
        match *k {
            "width" => *v = p.footprint.0,
            "depth" => *v = p.footprint.1,
            "gross_floor_area" => *v = gfa,
            "rooms" => *v = rooms as f64,
            "apartments" => *v = f64::from(p.apartments),
            _ => {}
        }
    }
}

fn renumber_apartments(s: &mut PStorey, off: u32) {
    if off == 0 {
        return;
    }
    for r in &mut s.layout.rooms {
        if let Some(a) = &mut r.apartment {
            *a += off;
        }
    }
    for r in &mut s.rooms {
        if let PRole::Apartment(a) = &mut r.owner {
            *a += off;
        }
    }
}

fn apartment_ids(s: &PStorey) -> impl Iterator<Item = u32> + '_ {
    s.layout.rooms.iter().filter_map(|r| r.apartment)
}

/// Lower floors and upper floors from two widths of the same program. The upper part moves so
/// its stair stands on the lower one: the flight from the last lower floor lands in its hole.
fn stepped(spec: &ProjectSpec, base: &ProjectSpec, k0: usize) -> Result<GProject, GenError> {
    let d = &spec.design;
    // both parts dry: the composed block gets one ventilation system
    // both parts on the core stair alone: the upper part's stair continues the lower one's
    let narrow = build_bar_one_stair(base)?;
    let (w, dp) = narrow.footprint;
    let cant = d.cantilever > 0.0;
    let e = if cant {
        d.cantilever
    } else if d.setback > 0.0 {
        d.setback
    } else {
        PODIUM_STEP
    };
    let mut ws = base.clone();
    ws.width = Some(w + 2.0 * e);
    if d.massing == Massing::TowerPodium {
        let band = (base.band_depth + e).min(BAND_DEPTH.max);
        ws.depth = base.depth.map(|x| x + 2.0 * (band - base.band_depth));
        ws.band_depth = band;
    }
    let what = if cant { "cantilevered upper part" } else { "podium" };
    let wide = build_bar_one_stair(&ws).map_err(|x| infeasible(format!("the {what} {:.1} m wide: {x}", w + 2.0 * e)))?;
    let (lower, upper) = if cant { (narrow, wide) } else { (wide, narrow) };
    let stair = |p: &GProject| p.storeys[0].layout.stairs.first().map(|s| (s.origin, s.angle));
    let (Some((lo, la)), Some((uo, ua))) = (stair(&lower), stair(&upper)) else {
        return Err(infeasible("a stepped block needs a stair: two floors or more"));
    };
    if (la - ua).abs() > EPS {
        return Err(infeasible("the stair runs differently in the two parts: give footprint.width"));
    }
    let t = (lo.0 - uo.0, lo.1 - uo.1);
    let n = spec.floors as usize;
    let lower_ring = lower.storeys[0].layout.slab.clone();
    let mut storeys = Vec::with_capacity(n);
    for k in 0..n {
        if k < k0 {
            storeys.push(lower.storeys[k].clone());
        } else {
            let mut s = upper.storeys[k].clone();
            place(&mut s.layout, 0, t);
            place_fit(&mut s.fit, 0, t);
            s.layout.grids.clear();
            if k == k0 && !cant {
                s.layout.slab = lower_ring.clone();
            }
            storeys.push(s);
        }
    }
    // apartment numbers stay unique across the step
    let top_low = storeys[..k0].iter().flat_map(apartment_ids).max().unwrap_or(0);
    let first_up = storeys[k0..].iter().flat_map(apartment_ids).min();
    if let Some(m) = first_up.filter(|m| *m <= top_low) {
        for s in &mut storeys[k0..] {
            renumber_apartments(s, top_low + 1 - m);
        }
    }
    let apartments = storeys.iter().flat_map(apartment_ids).max().unwrap_or(0);
    let mut roof = upper.roof.clone();
    roof.ring.iter_mut().for_each(|q| *q = (q.0 + t.0, q.1 + t.1));
    let mut p = GProject {
        storeys,
        roof,
        extra_roofs: vec![],
        copies: 1,
        court: None,
        podium: (!cant).then_some(lower_ring),
        footprint: lower.footprint,
        apartments,
        metrics: lower.metrics.clone(),
        hvac: GHvac::default(),
        services: super::GServices::default(),
        basements: vec![],
        site: super::site::GSite::default(),
        fire: Default::default(),
        lifts: Default::default(),
        shell: None,
    };
    p.metrics.push(("upper_from", k0 as f64));
    set_metrics(&mut p);
    super::hvac::ventilate(base, &mut p)?;
    Ok(p)
}

#[derive(Clone, Copy, PartialEq)]
enum Corner {
    Se,
    Sw,
    Ne,
    Nw,
}

/// A copy of the bar: quarter turns, offset, and which corner each of its ends opens into.
struct Part {
    quarter: u8,
    at: P,
    /// Corner at local x = 0 and at local x = width.
    ends: [Option<Corner>; 2],
}

fn corner_rect(c: Corner, w: f64, d: f64) -> (P, P) {
    match c {
        Corner::Se => ((w, 0.0), (w + d, d)),
        Corner::Sw => ((-d, 0.0), (0.0, d)),
        Corner::Ne => ((w, d + w), (w + d, 2.0 * d + w)),
        Corner::Nw => ((-d, d + w), (0.0, 2.0 * d + w)),
    }
}

/// The two sides of a corner hall on the outside of the block.
fn corner_walls(c: Corner, w: f64, d: f64) -> [(P, P); 2] {
    let ((x0, y0), (x1, y1)) = corner_rect(c, w, d);
    match c {
        Corner::Se => [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1))],
        Corner::Sw => [((x0, y0), (x1, y0)), ((x0, y0), (x0, y1))],
        Corner::Ne => [((x0, y1), (x1, y1)), ((x1, y0), (x1, y1))],
        Corner::Nw => [((x0, y1), (x1, y1)), ((x0, y0), (x0, y1))],
    }
}

fn layout_of(m: Massing, w: f64, d: f64) -> (Vec<Part>, Vec<Corner>, Vec<P>, Option<Vec<P>>) {
    let bar = |sw| Part {
        quarter: 0,
        at: (0.0, 0.0),
        ends: [sw, Some(Corner::Se)],
    };
    let east = |ne| Part {
        quarter: 1,
        at: (w + d, d),
        ends: [Some(Corner::Se), ne],
    };
    let west = |nw| Part {
        quarter: 3,
        at: (-d, d + w),
        ends: [nw, Some(Corner::Sw)],
    };
    let north = Part {
        quarter: 2,
        at: (w, 2.0 * d + w),
        ends: [Some(Corner::Ne), Some(Corner::Nw)],
    };
    match m {
        Massing::L => (
            vec![bar(None), east(None)],
            vec![Corner::Se],
            vec![(0.0, 0.0), (w + d, 0.0), (w + d, d + w), (w, d + w), (w, d), (0.0, d)],
            None,
        ),
        Massing::U => (
            vec![bar(Some(Corner::Sw)), east(None), west(None)],
            vec![Corner::Se, Corner::Sw],
            vec![
                (-d, 0.0),
                (w + d, 0.0),
                (w + d, d + w),
                (w, d + w),
                (w, d),
                (0.0, d),
                (0.0, d + w),
                (-d, d + w),
            ],
            None,
        ),
        _ => (
            vec![bar(Some(Corner::Sw)), east(Some(Corner::Ne)), west(Some(Corner::Nw)), north],
            vec![Corner::Se, Corner::Sw, Corner::Ne, Corner::Nw],
            rect(-d, 0.0, w + d, 2.0 * d + w),
            Some(rect(0.0, d, w, d + w)),
        ),
    }
}

/// Opens the corridor end at local `x = e` into the corner hall: the windows of that end go,
/// a door takes the corridor's axis.
fn open_end(l: &mut GLayout, rooms: &[PRoom], e: f64) -> Result<(), GenError> {
    let corridor = l.rooms.iter().zip(rooms).find_map(|(r, m)| {
        let (lo, hi) = bbox(&r.polygon);
        let touches = (lo.0 - e).abs() < EPS || (hi.0 - e).abs() < EPS;
        (m.kind == RoomKind::Corridor && touches).then_some((lo.1, hi.1))
    });
    let Some((c0, c1)) = corridor else {
        return Err(infeasible(
            "wings join at the corridor ends, and this plan has no corridor reaching its end: \
             use massing bar or tower_podium, or rooms that need a corridor",
        ));
    };
    let on_end = |w: &GWall| (w.a.0 - e).abs() < EPS && (w.b.0 - e).abs() < EPS;
    let mid = (e, (c0 + c1) / 2.0);
    let Some(wi) = (0..l.walls.len()).find(|&i| on_end(&l.walls[i]) && dist_to_seg(mid, l.walls[i].a, l.walls[i].b) < EPS) else {
        return Err(infeasible("the corridor end has no wall to open"));
    };
    let ends: Vec<usize> = (0..l.walls.len()).filter(|&i| on_end(&l.walls[i])).collect();
    let w = &l.walls[wi];
    let dir = ((w.b.0 - w.a.0), (w.b.1 - w.a.1));
    let wl = dir.0.hypot(dir.1);
    let tc = ((mid.0 - w.a.0) * dir.0 + (mid.1 - w.a.1) * dir.1) / wl;
    let dw = DOOR.min(c1 - c0 - 0.5);
    if dw < 0.8 {
        return Err(infeasible(format!("the corridor ({:.2} m) is too narrow to join a wing", c1 - c0)));
    }
    let (s0, s1) = (tc - dw / 2.0, tc + dw / 2.0);
    l.openings.retain(|o| {
        let span_hit = o.wall == wi && o.along < s1 + 0.15 && o.along + o.width > s0 - 0.15;
        !(ends.contains(&o.wall) && (!o.door || span_hit))
    });
    l.openings.push(GOpening {
        wall: wi,
        along: s0,
        door: true,
        width: dw,
        sill: 0.0,
        height: DOOR_H,
        ty: None,
    });
    Ok(())
}

fn merge(into: &mut PStorey, part: PStorey, stairs: bool, grids: bool) {
    let (l, mut q) = (&mut into.layout, part.layout);
    let off = l.walls.len();
    for o in &mut q.openings {
        o.wall += off;
    }
    for f in &mut q.fixtures {
        f.wall = f.wall.map(|w| w + off);
    }
    l.walls.append(&mut q.walls);
    l.openings.append(&mut q.openings);
    l.rooms.append(&mut q.rooms);
    l.columns.append(&mut q.columns);
    l.shafts.append(&mut q.shafts);
    l.fixtures.append(&mut q.fixtures);
    if stairs {
        l.stairs.append(&mut q.stairs);
        l.slab_holes.append(&mut q.slab_holes);
    }
    if grids {
        l.grids.append(&mut q.grids);
    }
    let base = into.rooms.len();
    into.fit.extend(part.fit.into_iter().map(|mut f| {
        f.room += base;
        f
    }));
    into.rooms.extend(part.rooms);
}

fn wings(spec: &ProjectSpec, base: &ProjectSpec) -> Result<GProject, GenError> {
    let mut bar = build_bar(base)?;
    let mut cur = base.clone();
    let (mut w, mut d) = bar.footprint;
    let (mut parts, mut corners, mut outline, mut court) = layout_of(spec.design.massing, w, d);
    // every wing repeats the bar's floor: a programme the wings together cannot hold in a
    // storey's slots is shared out between them instead
    let fx = |b: &GProject| b.storeys.iter().map(|s| s.layout.fixtures.len()).max().unwrap_or(0);
    let most = |b: &GProject| b.storeys.iter().map(|s| s.layout.shafts.len()).max().unwrap_or(0);
    let over = |b: &GProject, n: usize| fx(b) * n > slots::FIXTURES_MAX as usize || most(b) * n > MAX_SHAFTS;
    if parts.len() > 1 && over(&bar, parts.len()) {
        let n = parts.len() as u32;
        let mut b = base.clone();
        for r in b.rooms.iter_mut().chain(b.ground_rooms.iter_mut()).chain(b.storey_rooms.values_mut().flatten()) {
            r.count = r.count.div_ceil(n);
        }
        if let Ok(q) = build_bar(&b) {
            bar = q;
            bar.metrics.push(("program_shared", f64::from(n)));
            cur = b;
            (w, d) = bar.footprint;
            (parts, corners, outline, court) = layout_of(spec.design.massing, w, d);
        }
    }
    // every wing repeats the bar's shafts: fewer service bays per wing keep the floor in its slots
    let mut bays = super::build::service_bays(base);
    while most(&bar) * parts.len() > MAX_SHAFTS && bays > 0 {
        bays -= 1;
        let id = base.model.as_ref().map(|m| format!("typology.{}.shafts", m.id)).unwrap_or_default();
        let mut b = cur.clone();
        if b.rules.set(super::rules::Layer::Brief, &id, f64::from(bays)).is_err() {
            break;
        }
        bar = build_bar(&b)?;
        (w, d) = bar.footprint;
        (parts, corners, outline, court) = layout_of(spec.design.massing, w, d);
    }
    let letters = ["", "B", "C", "D"];
    let n = bar.storeys.len();
    let mut storeys = Vec::with_capacity(n);
    // each wing carries a turned copy of the bar's ventilation; links follow the merge offsets
    let mut offs = vec![vec![0usize; n]; parts.len()];
    let fit_rules = super::fit_rules::rules_for(spec.furnish.as_ref()).ok();
    // where each fixture of a storey went when the rooms at the joints were furnished again
    let mut went: Vec<Vec<Option<usize>>> = Vec::with_capacity(n);
    for (k, bs) in bar.storeys.iter().enumerate() {
        let mut acc: Option<PStorey> = None;
        for (i, part) in parts.iter().enumerate() {
            offs[i][k] = acc.as_ref().map_or(0, |a| a.layout.fixtures.len());
            let mut s = bs.clone();
            for (end, c) in part.ends.iter().enumerate() {
                if c.is_some() {
                    let e = if end == 0 { 0.0 } else { w };
                    open_end(&mut s.layout, &bs.rooms, e)?;
                }
            }
            place(&mut s.layout, part.quarter, part.at);
            place_fit(&mut s.fit, part.quarter, part.at);
            renumber_apartments(&mut s, bar.apartments * i as u32);
            for r in &mut s.rooms {
                r.number = format!("{}{}", letters[i], r.number);
            }
            let stairs = acc.as_ref().is_none_or(|a| a.layout.stairs.len() + s.layout.stairs.len() <= MAX_STAIRS);
            match &mut acc {
                None => acc = Some(s),
                Some(a) => merge(a, s, stairs, false),
            }
        }
        let mut s = acc.expect("a block has its bar");
        let own_rooms = s.rooms.len();
        for (j, c) in corners.iter().enumerate() {
            corner_hall(&mut s, *c, w, d, k, j, spec.lang);
            let i = s.rooms.len() - 1;
            fit_added(spec, &mut s, i);
        }
        let joint = inner_joints(&mut s.layout);
        s.layout.slab = outline.clone();
        if let Some(h) = &court {
            s.layout.slab_holes.push(h.clone());
        }
        clear_grid_ends(&mut s.layout.grids, &outline, court.as_deref());
        let h = s.height;
        // the fit-out already stands: a new window keeps clear of its tall pieces
        let tall: Vec<[f64; 4]> = fit_rules
            .as_ref()
            .map(|r| {
                s.layout
                    .fixtures
                    .iter()
                    .filter_map(|f| r.item_of(f).filter(|it| it.tall).map(|it| super::fit_rules::Placed::of(it, f).body))
                    .collect()
            })
            .unwrap_or_default();
        for ri in 0..s.rooms.len() {
            if s.rooms[ri].kind.habitable() && !lit(&s.layout, ri) {
                facade::relight(&mut s.layout, ri, h, &tall);
            }
        }
        if let Some(r) = &fit_rules {
            let linked: HashSet<usize> =
                bar.hvac.links.iter().filter(|l| l.storey == k).flat_map(|l| offs.iter().map(move |o| o[k] + l.fixture)).collect();
            let other: Vec<&GLayout> = bar.storeys.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, b)| &b.layout).collect();
            went.push(refit_joints(spec, r, &mut s, &joint, (own_rooms, &linked, &other)));
        }
        storeys.push(s);
    }
    let rings: Vec<Vec<P>> = parts
        .iter()
        .map(|p| match p.quarter {
            0 => rect(0.0, 0.0, w, d),
            1 => rect(w, d, w + d, d + w),
            3 => rect(-d, d, 0.0, d + w),
            _ => rect(0.0, d + w, w, 2.0 * d + w),
        })
        .chain(corners.iter().map(|c| {
            let (a, b) = corner_rect(*c, w, d);
            rect(a.0, a.1, b.0, b.1)
        }))
        .collect();
    let extra_roofs = rings[1..]
        .iter()
        .map(|r| super::PRoof {
            ring: r.clone(),
            ..bar.roof.clone()
        })
        .collect();
    let mut p = GProject {
        storeys,
        roof: bar.roof.clone(),
        extra_roofs,
        copies: parts.len() as u32,
        court,
        podium: None,
        footprint: (w, d),
        apartments: bar.apartments * parts.len() as u32,
        metrics: bar.metrics.clone(),
        hvac: GHvac::default(),
        services: super::GServices::default(),
        basements: vec![],
        site: super::site::GSite::default(),
        fire: Default::default(),
        lifts: Default::default(),
        shell: None,
    };
    for (i, part) in parts.iter().enumerate() {
        add_wing_hvac(&mut p.hvac, &bar.hvac, part.quarter, part.at, &offs[i], n);
    }
    for l in &mut p.hvac.links {
        if let Some(j) = went.get(l.storey).and_then(|m| m.get(l.fixture).copied().flatten()) {
            l.fixture = j;
        }
    }
    // each wing repeats the bar's air system: its counts and flows add up
    for m in p.metrics.iter_mut().filter(|m| m.0.starts_with("hvac_")) {
        m.1 *= parts.len() as f64;
    }
    if p.hvac.ducts.len() > slots::DUCTS_MAX as usize {
        return Err(infeasible(format!(
            "{} air ducts; at most {}: split the building",
            p.hvac.ducts.len(),
            slots::DUCTS_MAX
        )));
    }
    if p.hvac.plant.len() > slots::PLANT_MAX as usize {
        return Err(infeasible(format!(
            "{} air handling units; at most {}: split the building",
            p.hvac.plant.len(),
            slots::PLANT_MAX
        )));
    }
    p.metrics.push(("wings", parts.len() as f64));
    set_metrics(&mut p);
    Ok(p)
}

/// Walls each part laid as its outside that the joined block covers on both sides (a wing's
/// end against a corner hall, two wings meeting) are inner walls: no windows, no entrances.
/// Returns those walls.
pub(super) fn inner_joints(l: &mut GLayout) -> Vec<usize> {
    let rooms: Vec<&[P]> = l.rooms.iter().map(|r| r.polygon.as_slice()).collect();
    let covered = |q: P| rooms.iter().any(|r| crate::check::inside(r, q));
    let mut joint = vec![];
    for (i, w) in l.walls.iter().enumerate() {
        if w.role != WallRole::Exterior || w.bulge != 0.0 {
            continue;
        }
        let (dx, dy) = (w.b.0 - w.a.0, w.b.1 - w.a.1);
        let n = dx.hypot(dy);
        if n < EPS {
            continue;
        }
        let (nx, ny) = (-dy / n * JOINT_PROBE, dx / n * JOINT_PROBE);
        let both = [0.1, 0.3, 0.5, 0.7, 0.9].iter().all(|&t| {
            let m = (w.a.0 + dx * t, w.a.1 + dy * t);
            covered((m.0 + nx, m.1 + ny)) && covered((m.0 - nx, m.1 - ny))
        });
        if both {
            joint.push(i);
        }
    }
    // what hangs on a joint moves onto the face of the thinner wall, on the side it stood
    let face = WallRole::Partition.thickness() / 2.0;
    for f in l.fixtures.iter_mut().filter(|f| f.wall.is_some_and(|k| joint.contains(&k))) {
        let w = &l.walls[f.wall.unwrap_or_default()];
        let (s, n) = (w.along(f.at), w.length());
        let foot = (w.a.0 + (w.b.0 - w.a.0) * s / n, w.a.1 + (w.b.1 - w.a.1) * s / n);
        let v = (f.at.0 - foot.0, f.at.1 - foot.1);
        let off = v.0.hypot(v.1);
        if off > face {
            let k = face / off;
            f.at = (foot.0 + v.0 * k, foot.1 + v.1 * k);
        }
    }
    for &i in &joint {
        l.walls[i].role = WallRole::Partition;
    }
    l.openings.retain(|o| o.door || !joint.contains(&o.wall));
    joint
}

/// The room's rectangle as the fit-out takes it, and the strips kept free in it. A wall thicker
/// than the room's own that goes on along one side past the corner narrows the rectangle.
fn fit_rect(l: &GLayout, (lo, hi): (P, P)) -> ([f64; 4], Vec<[f64; 4]>) {
    let mut rect = [lo.0, lo.1, hi.0, hi.1];
    let mut keep = vec![];
    for side in 0..4 {
        let vertical = side % 2 == 0;
        let (line, a, b) = match side {
            0 => (lo.0, lo.1, hi.1),
            1 => (lo.1, lo.0, hi.0),
            2 => (hi.0, lo.1, hi.1),
            _ => (hi.1, lo.0, hi.0),
        };
        let pos = |p: P| if vertical { (p.0, p.1) } else { (p.1, p.0) };
        let (mut own, mut most) = (0.0f64, 0.0f64);
        for w in &l.walls {
            let ((c0, t0), (c1, t1)) = (pos(w.a), pos(w.b));
            let half = w.role.thickness() / 2.0;
            if (c0 - line).abs() > EPS || (c1 - line).abs() > EPS || t0.min(t1) - half >= b - EPS || t0.max(t1) + half <= a + EPS {
                continue;
            }
            most = most.max(half);
            let mid = (a + b) / 2.0;
            if t0.min(t1) <= mid + EPS && t0.max(t1) >= mid - EPS {
                own = own.max(half);
            }
        }
        if most <= own + EPS {
            continue;
        }
        let into = if side < 2 { 1.0 } else { -1.0 };
        rect[side] += into * most;
        // the fit-out reads doors on the wall line, which the side has left
        for o in l.openings.iter().filter(|o| o.door) {
            let w = &l.walls[o.wall];
            let ((c0, t0), (c1, t1)) = (pos(w.at(o.along)), pos(w.at(o.along + o.width)));
            if (c0 - line).abs() > EPS || (c1 - line).abs() > EPS {
                continue;
            }
            let (c, d) = (line, line + into * (own + o.width.min(1.2) + DOOR_GAP));
            let (t0, t1) = (t0.min(t1) - DOOR_GAP, t0.max(t1) + DOOR_GAP);
            let (c, d) = (c.min(d), c.max(d));
            keep.push(if vertical { [c, t0, d, t1] } else { [t0, c, t1, d] });
        }
    }
    (rect, keep)
}

fn spans(r: &[f64; 4], p: P) -> bool {
    p.0 > r[0] && p.0 < r[2] && p.1 > r[1] && p.1 < r[3]
}

/// Furnishes again the wing rooms (the first `n` of the storey) on a joint wall: the bar was
/// furnished with an outer wall and its windows there. A room keeps its fit-out when the new one
/// leaves more needs open, or when a piece an air duct already reaches (`linked`) would move.
/// Returns where each former fixture index went, `None` for a piece that left.
fn refit_joints(
    spec: &ProjectSpec,
    rules: &super::fit_rules::Rules,
    s: &mut PStorey,
    joint: &[usize],
    (n, linked, elsewhere): (usize, &HashSet<usize>, &[&GLayout]),
) -> Vec<Option<usize>> {
    let who = (spec.typology, spec.traits.one_household);
    let mut place: Vec<Option<usize>> = (0..s.layout.fixtures.len()).map(Some).collect();
    let boxes: Vec<(P, P)> = s.layout.rooms.iter().map(|r| bbox(&r.polygon)).collect();
    let on_joint = |l: &GLayout, (lo, hi): (P, P)| {
        joint.iter().any(|&k| {
            let w = &l.walls[k];
            if (w.a.0 - w.b.0).abs() < EPS {
                ((w.a.0 - lo.0).abs() < EPS || (w.a.0 - hi.0).abs() < EPS)
                    && w.a.1.max(w.b.1).min(hi.1) - w.a.1.min(w.b.1).max(lo.1) > EPS
            } else {
                ((w.a.1 - lo.1).abs() < EPS || (w.a.1 - hi.1).abs() < EPS)
                    && w.a.0.max(w.b.0).min(hi.0) - w.a.0.min(w.b.0).max(lo.0) > EPS
            }
        })
    };
    for i in 0..n {
        let (lo, hi) = boxes[i];
        let Some(at_fit) = s.fit.iter().position(|f| f.room == i) else { continue };
        if !on_joint(&s.layout, boxes[i]) {
            continue;
        }
        let room = [lo.0, lo.1, hi.0, hi.1];
        let piece = |f: &GFixture| {
            let it = rules.item_of(f)?;
            let b = Placed::of(it, f).body;
            Some((rules.item_ix(&it.id)?, ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)))
        };
        let old: Vec<usize> =
            (0..s.layout.fixtures.len()).filter(|&j| piece(&s.layout.fixtures[j]).is_some_and(|p| spans(&room, p.1))).collect();
        // what the dwelling already has in its other rooms
        let mut dwell = HashSet::new();
        if let Some(d) = super::furnish::dwelling_of(s.rooms[i].owner, who.1) {
            for p in s.layout.fixtures.iter().filter_map(piece) {
                let home = boxes.iter().position(|b| spans(&[b.0 .0, b.0 .1, b.1 .0, b.1 .1], p.1));
                if home.is_some_and(|r| r != i && super::furnish::dwelling_of(s.rooms[r].owner, who.1) == Some(d)) {
                    dwell.insert((d, p.0));
                }
            }
            if who.1 {
                dwell.extend(elsewhere.iter().flat_map(|l| &l.fixtures).filter_map(piece).map(|p| (d, p.0)));
            }
        }
        let rooms: Vec<RoomIn<'_>> = (0..s.rooms.len())
            .map(|r| {
                let (lo, hi) = boxes[r];
                let (rect, mut keep) = if r == i { fit_rect(&s.layout, (lo, hi)) } else { ([lo.0, lo.1, hi.0, hi.1], vec![]) };
                if r == i {
                    // a duct shaft stands where the ventilation took the furniture away
                    let ducts = s.layout.shafts.iter().filter(|x| x.kind == crate::ShaftKind::Duct);
                    keep.extend(ducts.map(|x| bbox(&x.ring)).map(|(a, b)| [a.0, a.1, b.0, b.1]));
                }
                let (kind, name) = (s.rooms[r].kind, s.layout.rooms[r].name.as_str());
                RoomIn { rect, kind, owner: s.rooms[r].owner, name, tags: spec.room_tags.of(kind, name), keep }
            })
            .collect();
        let (fresh, fit) = super::furnish::furnish_only(&s.layout, &rooms, s.height, who, rules, &mut dwell, Some(i));
        let Some(fit) = fit.into_iter().next().filter(|f| f.issues.len() <= s.fit[at_fit].issues.len()) else { continue };
        // the piece that takes the place of a linked one
        let same = |a: &GFixture, b: &GFixture| {
            (a.family, a.ty) == (b.family, b.ty)
                && (a.at.0 - b.at.0).hypot(a.at.1 - b.at.1) < EPS
                && (a.rotation - b.rotation).sin().abs() < EPS
                && (a.rotation - b.rotation).cos() > 0.0
        };
        let l = &s.layout;
        let heir = |j: usize| fresh.iter().position(|f| same(f, &l.fixtures[j]));
        let held = |j: usize| place.iter().position(|p| *p == Some(j)).is_some_and(|o| linked.contains(&o));
        if old.iter().any(|&j| held(j) && heir(j).is_none()) {
            continue;
        }
        // the fresh pieces follow the ones that stay
        let left = l.fixtures.len() - old.len();
        let moved: Vec<Option<usize>> = (0..l.fixtures.len())
            .map(|j| match old.binary_search(&j) {
                Ok(_) => heir(j).map(|h| left + h),
                Err(before) => Some(j - before),
            })
            .collect();
        for p in &mut place {
            *p = p.and_then(|j| moved[j]);
        }
        let mut j = 0;
        s.layout.fixtures.retain(|_| {
            j += 1;
            old.binary_search(&(j - 1)).is_err()
        });
        s.layout.fixtures.extend(fresh);
        s.fit[at_fit] = fit;
    }
    place
}

/// The first wing's grid lines ran to its own edges, which in a joined block lie in a corner
/// hall: each end goes on along its line until it is out of the building, then overruns.
fn clear_grid_ends(grids: &mut [crate::GGrid], outline: &[P], court: Option<&[P]>) {
    use ddc_geom::math::v2;
    use ddc_geom::predicates::point_in_ring;
    let ring: Vec<_> = outline.iter().map(|q| v2(q.0, q.1)).collect();
    let hole: Vec<_> = court.unwrap_or_default().iter().map(|q| v2(q.0, q.1)).collect();
    // a wall line counts as built: a grid on a wing's wall line runs on past its end
    let inside = |q: P| {
        let q = v2(q.0, q.1);
        point_in_ring(q, &ring) >= 0 && (hole.is_empty() || point_in_ring(q, &hole) <= 0)
    };
    let span = outline
        .iter()
        .flat_map(|q| outline.iter().map(move |r| (q.0 - r.0).hypot(q.1 - r.1)))
        .fold(0.0, f64::max);
    const STEP: f64 = 0.01;
    for g in grids.iter_mut() {
        let l = (g.b.0 - g.a.0).hypot(g.b.1 - g.a.1);
        if l < EPS {
            continue;
        }
        let u = ((g.b.0 - g.a.0) / l, (g.b.1 - g.a.1) / l);
        for (end, sign) in [(&mut g.a, -1.0), (&mut g.b, 1.0)] {
            if !inside(*end) {
                continue;
            }
            let mut t = 0.0;
            while t < span && inside((end.0 + sign * u.0 * t, end.1 + sign * u.1 * t)) {
                t += STEP;
            }
            let t = t + super::build::grid_overrun();
            *end = (end.0 + sign * u.0 * t, end.1 + sign * u.1 * t);
        }
    }
}

/// Appends the bar's ventilation turned by `quarter` and moved to `at`; `off[k]` is where the
/// wing's fixtures start on storey `k` (`n` storeys; links on storey `n` point at the plant).
fn add_wing_hvac(into: &mut GHvac, h: &GHvac, quarter: u8, at: P, off: &[usize], n: usize) {
    let q = quarter % 4;
    let turn = |x: f64, y: f64| {
        let (x, y) = match q {
            0 => (x, y),
            1 => (-y, x),
            2 => (-x, -y),
            _ => (y, -x),
        };
        (x + at.0, y + at.1)
    };
    let rot = f64::from(q) * std::f64::consts::FRAC_PI_2;
    let plant0 = into.plant.len();
    // each wing is its own set of networks, numbered on from the wings before it
    let per = 1 + h.nets.len();
    let net0 = if into.plant.is_empty() { 0 } else { (into.nets.len() + 1) as u8 };
    if net0 > 0 {
        for k in 0..per {
            let no = usize::from(net0) + k + 1;
            let (a, b) = if k == 0 { &h.names } else { &h.nets[k - 1] };
            into.nets.push((renumber(a, no), renumber(b, no)));
        }
    } else {
        into.names.clone_from(&h.names);
        into.nets.clone_from(&h.nets);
    }
    into.plant.extend(h.plant.iter().map(|f| {
        let mut f = f.clone();
        f.at = turn(f.at.0, f.at.1);
        f.rotation += rot;
        f
    }));
    into.ducts.extend(h.ducts.iter().map(|d| {
        let mut d = d.clone();
        d.points.iter_mut().for_each(|p| {
            let (x, y) = turn(p.0, p.1);
            *p = (x, y, p.2);
        });
        d.net += net0;
        d
    }));
    into.links.extend(h.links.iter().map(|l| {
        let mut l = l.clone();
        l.fixture += if l.storey >= n { plant0 } else { off[l.storey] };
        l.net += net0;
        l
    }));
    into.flow = (into.flow.0 + h.flow.0, into.flow.1 + h.flow.1);
}

/// A system name with its trailing number replaced by `no`.
fn renumber(name: &str, no: usize) -> String {
    format!("{}{no}", name.trim_end_matches(|c: char| c.is_ascii_digit()))
}

/// Whether room `ri` has a window on its outline.
fn lit(l: &GLayout, ri: usize) -> bool {
    let poly = &l.rooms[ri].polygon;
    l.openings.iter().filter(|o| !o.door).any(|o| {
        let w = &l.walls[o.wall];
        let (dx, dy) = (w.b.0 - w.a.0, w.b.1 - w.a.1);
        let wl = dx.hypot(dy);
        let t = o.along + o.width / 2.0;
        let c = (w.a.0 + dx * t / wl, w.a.1 + dy * t / wl);
        (0..poly.len()).any(|i| dist_to_seg(c, poly[i], poly[(i + 1) % poly.len()]) < 1e-3)
    })
}

/// Fits out room `i`, added once the storey's own rooms were fitted, by the same rules.
fn fit_added(spec: &ProjectSpec, s: &mut PStorey, i: usize) {
    let Ok(rules) = super::fit_rules::rules_for(spec.furnish.as_ref()) else {
        return;
    };
    let (lo, hi) = bbox(&s.layout.rooms[i].polygon);
    let (kind, owner) = (s.rooms[i].kind, s.rooms[i].owner);
    let name = s.layout.rooms[i].name.clone();
    let room = super::furnish::RoomIn {
        rect: [lo.0, lo.1, hi.0, hi.1],
        kind,
        owner,
        name: &name,
        tags: spec.room_tags.of(kind, &name),
        keep: vec![],
    };
    let (fx, fit) = super::furnish::furnish(&s.layout, std::slice::from_ref(&room), s.height, (spec.typology, spec.traits.one_household), &rules, &mut Default::default());
    s.layout.fixtures.extend(fx);
    s.fit.extend(fit.into_iter().map(|mut f| {
        f.room = i;
        f
    }));
}

/// The hall in corner `c`: its two outer walls with a window each, the entrance on the ground.
fn corner_hall(s: &mut PStorey, c: Corner, w: f64, d: f64, k: usize, j: usize, lang: &str) {
    let ((x0, y0), (x1, y1)) = corner_rect(c, w, d);
    let l = &mut s.layout;
    let first = l.walls.len();
    for (a, b) in corner_walls(c, w, d) {
        l.walls.push(GWall::line(a, b, WallRole::Exterior));
    }
    let name = &super::names::tr(lang, "", "Link hall");
    l.rooms.push(GRoom {
        name: name.to_string(),
        apartment: None,
        point: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
        polygon: rect(x0, y0, x1, y1),
    });
    s.rooms.push(PRoom {
        kind: RoomKind::Lobby,
        number: format!("{}L{}", k + 1, j + 1),
        owner: PRole::Public,
        asked: None,
        grown: false,
    });
    let h = s.height;
    for (i, wi) in [first, first + 1].into_iter().enumerate() {
        if k == 0 && i == 0 {
            l.openings.push(GOpening {
                wall: wi,
                along: (d - 1.8) / 2.0,
                door: true,
                width: 1.8,
                sill: 0.0,
                height: DOOR_H,
                ty: None,
            });
        } else {
            facade::add_window(l, wi, (0.0, d), 2.4, 0.9, (h - 1.3).clamp(0.9, 1.8));
        }
    }
}
