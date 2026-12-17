// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Suspended ceilings of the office storeys with services, the unrated partitions that stop at
//! them so the runs in the void pass over, and sleeves where a sprinkler pipe still passes a wall
//! below its top: a rated, shaft or full-height wall, or a stopped one under a low pipe.

use super::rules::rule;
use super::{slots, svc, FireRun, GCeiling, GProject, GSleeve, GWallTop, PStorey, RoomKind};
use crate::{GWall, WallRole};

/// Rooms that keep the open soffit: stairs, lift shafts, plant rooms and parking.
fn open_soffit(k: RoomKind) -> bool {
    matches!(k, RoomKind::Stair | RoomKind::Lift | RoomKind::Technical | RoomKind::Parking)
}

/// A storey of a building with offices, holding no dwelling, with a service run of its own in
/// the void: the lobby floor of an office tower takes ceilings as its office floors do.
fn takes_ceilings(p: &GProject, k: usize) -> bool {
    let offices = p.storeys.iter().flat_map(|s| &s.rooms).any(|r| matches!(r.kind, RoomKind::Office | RoomKind::Meeting));
    let dwelling = p.storeys[k].rooms.iter().any(|r| matches!(r.kind, RoomKind::Living | RoomKind::Bedroom | RoomKind::Kitchen));
    let office = offices && !dwelling;
    let fire = p.fire.runs.iter().any(|r| r.run.storey == k && r.kind != FireRun::Riser);
    let air = p.hvac.ducts.iter().any(|d| d.storey == k);
    let svc = p.services.elec.iter().chain(&p.services.water).any(|r| r.storey == k);
    office && (fire || air || svc)
}

/// Ceilings, stopped partitions and sleeves of the finished building.
pub(super) fn apply(p: &mut GProject) {
    // a split site parts its storeys on two levels; its storeys keep their walls whole
    if rule("mep.ceiling.suspended") > 0.5 && p.site.split.is_none() {
        let board = rule("mep.ceiling.board");
        for k in 0..p.storeys.len() {
            if !takes_ceilings(p, k) {
                continue;
            }
            let face = svc::ceiling(p, k);
            let st = &p.storeys[k];
            let mut lined = vec![false; st.layout.rooms.len()];
            for (i, r) in st.layout.rooms.iter().enumerate() {
                if r.polygon.len() < 3 || st.rooms.get(i).is_none_or(|x| open_soffit(x.kind)) || i >= slots::CEILINGS_MAX as usize {
                    continue;
                }
                lined[i] = true;
                p.services.ceilings.push(GCeiling { storey: k, room: i, outer: r.polygon.clone(), height: face, thickness: board });
            }
            let top = face + board;
            for (i, w) in st.layout.walls.iter().enumerate() {
                if stops(st, i, w, top, &lined) {
                    p.services.wall_tops.push(GWallTop { storey: k, wall: i, top });
                }
            }
        }
    }
    sleeves(p);
}

/// An unrated partition or corridor wall with a lined room on both sides all along it, no shaft
/// beside it and no door that reaches above `top`, stops at `top`.
fn stops(st: &PStorey, i: usize, w: &GWall, top: f64, lined: &[bool]) -> bool {
    if w.fire.is_some() || !matches!(w.role, WallRole::Partition | WallRole::Corridor) || top >= storey_height(st) {
        return false;
    }
    if st.layout.openings.iter().any(|o| o.wall == i && o.sill + o.height > top) {
        return false;
    }
    let (l, off) = (w.length(), w.role.thickness());
    let quarters = 4;
    (0..quarters).all(|j| {
        let t = l * (j as f64 + 0.5) / quarters as f64;
        let (m, (tx, ty)) = (w.at(t), w.tangent(t));
        [(m.0 - ty * off, m.1 + tx * off), (m.0 + ty * off, m.1 - tx * off)].into_iter().all(|q| {
            let room = st.layout.rooms.iter().position(|r| r.polygon.len() > 2 && crate::check::inside(&r.polygon, q));
            room.is_some_and(|r| lined[r]) && !st.layout.shafts.iter().any(|s| crate::check::inside(&s.ring, q))
        })
    })
}

/// The height the walls of a storey stand to above its level.
fn storey_height(st: &PStorey) -> f64 {
    if st.layout.height > 0.0 {
        st.layout.height
    } else {
        st.height
    }
}

/// Tops of the walls of every storey above its level, by wall.
pub fn wall_tops(p: &GProject) -> Vec<Vec<f64>> {
    let mut out: Vec<Vec<f64>> = p.storeys.iter().map(|s| vec![storey_height(s); s.layout.walls.len()]).collect();
    for t in &p.services.wall_tops {
        if let Some(x) = out.get_mut(t.storey).and_then(|s| s.get_mut(t.wall)) {
            *x = t.top;
        }
    }
    out
}

/// Where a sprinkler pipe passes a wall below its top, outside a door's clear opening, the wall
/// takes a sleeve: a square void the pipe passes with the least service gap round it.
fn sleeves(p: &mut GProject) {
    let tops = wall_tops(p);
    let gap = svc::gap();
    let mut out: Vec<GSleeve> = vec![];
    let mut per = vec![0usize; p.storeys.len()];
    let mut over = vec![0usize; p.storeys.len()];
    for r in &p.fire.runs {
        let k = r.run.storey;
        let Some(st) = p.storeys.get(k) else { continue };
        let (w, h) = r.run.section.envelope().wh();
        let size = w.max(h) + 2.0 * gap;
        for seg in r.run.points.windows(2) {
            if (seg[1].0 - seg[0].0).hypot(seg[1].1 - seg[0].1) < svc::TOL {
                continue;
            }
            for (i, wl) in st.layout.walls.iter().enumerate() {
                let top = tops[k][i];
                for at in super::mech::ducts::wall_cross(seg[0], seg[1], wl.a, wl.b, wl.bulge) {
                    let z = at.2 - st.elevation;
                    if z - size / 2.0 >= top || z + size / 2.0 <= 0.0 {
                        continue;
                    }
                    let s = wl.along((at.0, at.1));
                    let door = st.layout.openings.iter().any(|o| o.wall == i && s >= o.along && s <= o.along + o.width && z + size / 2.0 <= o.sill + o.height);
                    if door {
                        continue;
                    }
                    if per[k] >= slots::SLEEVES_MAX as usize {
                        over[k] += 1;
                        continue;
                    }
                    let along = (s - size / 2.0).clamp(0.0, (wl.length() - size).max(0.0));
                    let sill = (z - size / 2.0).max(0.0);
                    out.push(GSleeve { storey: k, wall: i, along, sill, width: size.min(wl.length()), height: size.min(top - sill) });
                    per[k] += 1;
                }
            }
        }
    }
    for (k, n) in over.iter().enumerate().filter(|x| *x.1 > 0) {
        p.fire.issues.push(format!("storey {k}: {n} sprinkler pipe crossings past the sleeve capacity have no sleeve"));
    }
    p.fire.sleeves = out;
}
