// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ventilation of a storey without a corridor: an air handling unit in the room that holds it,
//! a supply diffuser and an extract grille in each room people use, and the two duct trees
//! from the unit's ports through the ceiling void, walls crossed with sleeves. Used where the
//! corridor design has no spine to hang its mains on.

use super::super::free_route as fr;
use super::super::mech::loads;
use super::super::svc::Room;
use super::*;
use ddc_geom::mep::duct_sizing;
use ddc_geom::mep::route3d::Terminal;

/// Clear gap between two ducts of the two trees, m.
const SEP: f64 = 0.06;

struct Want {
    room: usize,
    flow: f64,
}

/// A placed terminal: its fixture index and the air it takes.
struct Placed {
    fixture: usize,
    flow: f64,
}

pub(super) fn ventilate(spec: &ProjectSpec, p: &mut GProject) -> Result<(), GenError> {
    let ls = loads::room_loads(spec, loads::residential(spec.typology), p);
    let ach = rule("services.hvac.min_ach");
    let mut total = (0.0, 0.0);
    for k in 0..p.storeys.len() {
        let rooms = svc::rooms(&p.storeys[k]);
        let wants: Vec<Want> = ls
            .iter()
            .filter(|l| l.storey == k && l.kind.habitable())
            .filter(|l| rooms.iter().any(|r| r.idx == l.room))
            .map(|l| Want { room: l.room, flow: l.oa.max(ach * l.volume) })
            .filter(|w| w.flow > 0.0)
            .collect();
        if wants.is_empty() {
            continue;
        }
        let flow: f64 = wants.iter().map(|w| w.flow).sum();
        let (s, e) = storey(p, k, &rooms, &wants, flow)?;
        total = (total.0 + s, total.1 + e);
    }
    p.hvac.flow = total;
    if total.0 > 0.0 {
        p.hvac.names = net_names(spec.lang, 0);
    }
    Ok(())
}

/// The unit, terminals and ducts of one storey; the air supplied and extracted.
fn storey(p: &mut GProject, k: usize, rooms: &[Room], wants: &[Want], flow: f64) -> Result<(f64, f64), GenError> {
    let elev = p.storeys[k].elevation;
    let soffit = p.storeys[k].height - svc::slab();
    let fr_rate = rule("services.hvac.friction");
    // the unit: the smallest that carries the storey's air
    let all = units();
    let Some(unit) = all.iter().find(|u| u.cap >= flow).or(all.last()).copied() else { return Ok((0.0, 0.0)) };
    let skip = |p: &mut GProject, why: &'static str| p.metrics.push((why, k as f64));
    // trunk sizes fix the depth of the ceiling void
    let q = flow / 3600.0;
    let d_main = duct_sizing::pick_round(q, fr_rate, 8.0, 0.0, &duct_sizing::ROUND_MM);
    let (neck_s, neck_e) = (terms(0)[1].neck_h.max(terms(0)[0].neck_h), terms(1)[1].neck_h.max(terms(1)[0].neck_h));
    let l_s = soffit - fr::GAP - d_main / 2.0;
    let l_e = l_s - d_main - SEP;
    let z_ceil = (l_e - neck_e).min(l_s - neck_s);
    if z_ceil < 2.1 {
        skip(p, "hvac_free_no_void");
        p.services.issues.push(format!("storey {k}: no ceiling void for the ducts of its ventilation"));
        return Ok((0.0, 0.0));
    }
    // the unit's place: the roomiest room with a free wall stretch for it
    let Some((at, rot, wall)) = unit_place(p, k, rooms, &unit) else {
        skip(p, "hvac_free_no_unit_place");
        p.services.issues.push(format!("storey {k}: no room has space for an air handling unit"));
        return Ok((0.0, 0.0));
    };
    let ahu = GFixture { scale: 1.0, min_clear: 0.0, family: UNIT_FAMILY, ty: unit.ty, at, rotation: rot, wall, z: 0.0 };
    let ahu_ix = p.storeys[k].layout.fixtures.len();
    p.storeys[k].layout.fixtures.push(ahu.clone());
    let ports = air_ports(&ahu);
    let (Some(sp), Some(rp)) = (ports.iter().find(|x| x.0 == "Supply"), ports.iter().find(|x| x.0 == "Return")) else {
        return Ok((0.0, 0.0));
    };
    let up = (0.0, 0.0, 1.0);
    let (src_s, src_e) = (fr::end((sp.1 .0, sp.1 .1, elev + sp.1 .2), up), fr::end((rp.1 .0, rp.1 .1, elev + rp.1 .2), up));
    // terminals in each room, kept clear of what already hangs from the ceiling
    let hung: Vec<(f64, f64)> = p.storeys[k].layout.fixtures.iter().filter(|f| svc::footprint(f).is_none()).map(|f| f.at).collect();
    let mut taken = hung;
    let mut sup: Vec<Placed> = vec![];
    let mut ext: Vec<Placed> = vec![];
    for w in wants {
        let Some(room) = rooms.iter().find(|r| r.idx == w.room) else { continue };
        let cap = terms(0)[1].cap;
        let n = (w.flow / cap).ceil().max(1.0) as usize;
        let each = w.flow / n as f64;
        let (ts, te) = (term_for(0, each), term_for(1, each));
        let (len, depth) = (room.sides[0].len, room.sides[1].len);
        for j in 0..n {
            let s = (j as f64 + 0.5) / n as f64 * len;
            for (frac, term, out) in [(1.0 / 3.0, ts, &mut sup), (2.0 / 3.0, te, &mut ext)] {
                let Some(pt) = free_spot(room, s, depth * frac, len, depth, &taken) else { continue };
                taken.push(pt);
                let f = GFixture { scale: 1.0, min_clear: 0.0, family: term.fam, ty: term.ty, at: pt, rotation: room.sides[0].wall_rot(), wall: None, z: z_ceil };
                let ix = p.storeys[k].layout.fixtures.len();
                p.storeys[k].layout.fixtures.push(f);
                out.push(Placed { fixture: ix, flow: each });
            }
        }
    }
    if sup.is_empty() || ext.is_empty() {
        p.services.issues.push(format!("storey {k}: no ceiling spot for the air terminals"));
        return Ok((0.0, 0.0));
    }
    let mut site = fr::site(p, k, &[]);
    let net = |p: &mut GProject, sys: AirSys, src: Terminal, list: &[Placed], layer: f64, site: &mut fr::Site| {
        let end = |x: &Placed| {
            let f = &p.storeys[k].layout.fixtures[x.fixture];
            let a = air_ports(f)[0].1;
            fr::end((a.0, a.1, elev + a.2), (0.0, 0.0, 1.0))
        };
        let targets: Vec<Terminal> = list.iter().map(end).collect();
        let rules = fr::rules(site, d_main / 2.0, layer);
        let tree = fr::route(site, &rules, src, &targets);
        if !tree.failed.is_empty() {
            p.services.issues.push(format!("storey {k}: {} air terminals are not reached by the ducts", tree.failed.len()));
        }
        let flows: Vec<f64> = list.iter().map(|x| x.flow).collect();
        for (pts, fl) in fr::pieces(&tree, &flows) {
            let d = duct_sizing::pick_round(fl / 3600.0, fr_rate, 8.0, 0.0, &duct_sizing::ROUND_MM);
            fr::keep(site, &pts, d / 2.0 + svc::gap());
            let mut sl = std::mem::take(&mut p.services.sleeves);
            fr::sleeves(p, k, &pts, d / 2.0, &mut sl);
            p.services.sleeves = sl;
            p.hvac.ducts.push(GDuct {
                sys,
                storey: k,
                points: pts.iter().map(|q| (q.x, q.y, q.z)).collect(),
                size: (d, 0.0),
                flow: fl,
                bend: None,
                net: 0,
            });
        }
        let reached: Vec<usize> = (0..list.len()).filter(|i| !tree.failed.contains(i)).collect();
        for i in reached {
            p.hvac.links.push(GAirLink { storey: k, fixture: list[i].fixture, connector: "Air", sys, net: 0 });
        }
    };
    net(p, AirSys::Supply, src_s, &sup, elev + l_s, &mut site);
    net(p, AirSys::Extract, src_e, &ext, elev + l_e, &mut site);
    p.hvac.links.push(GAirLink { storey: k, fixture: ahu_ix, connector: "Supply", sys: AirSys::Supply, net: 0 });
    p.hvac.links.push(GAirLink { storey: k, fixture: ahu_ix, connector: "Return", sys: AirSys::Extract, net: 0 });
    let sum = |v: &[Placed]| v.iter().map(|x| x.flow).sum::<f64>();
    Ok((sum(&sup), sum(&ext)))
}

/// A ceiling point near (`s`, `d`) in the room's own frame that keeps `0.55` m from what hangs
/// there already and `0.3` m inside the working rectangle.
fn free_spot(room: &Room, s: f64, d: f64, len: f64, depth: f64, taken: &[(f64, f64)]) -> Option<(f64, f64)> {
    let margin = 0.3_f64.min(len / 2.0).min(depth / 2.0);
    let sd = &room.sides[0];
    for step in 0..12 {
        let off = 0.25 * ((step + 1) / 2) as f64 * if step % 2 == 0 { 1.0 } else { -1.0 };
        for (ds, dd) in [(off, 0.0), (0.0, off), (off, off)] {
            let (a, b) = (s + ds, d + dd);
            if a < margin || a > len - margin || b < margin || b > depth - margin {
                continue;
            }
            let pt = sd.at(a, b);
            if taken.iter().all(|t| (t.0 - pt.0).hypot(t.1 - pt.1) >= 0.55) {
                return Some(pt);
            }
        }
    }
    None
}

/// Where a unit of `unit` stands: a free stretch of wall in the roomiest room, the unit's back
/// to the wall. Returns its origin, turn and the wall behind it.
fn unit_place(p: &GProject, k: usize, rooms: &[Room], unit: &Unit) -> Option<((f64, f64), f64, Option<usize>)> {
    let l = &p.storeys[k].layout;
    let mut order: Vec<&Room> = rooms.iter().collect();
    order.sort_by(|a, b| b.area().total_cmp(&a.area()));
    for room in order {
        for sd in room.sides.iter().filter(|s| s.half > 0.0 && s.len >= unit.l + 0.4) {
            let mut s = 0.2;
            while s + unit.l + 0.2 <= sd.len {
                // origin is the unit's centre, its back (local -y) to the wall
                let at = sd.at(s + unit.l / 2.0, unit.w / 2.0 + 0.05);
                let rot = sd.wall_rot() + PI;
                let f = GFixture { scale: 1.0, min_clear: 0.0, family: UNIT_FAMILY, ty: unit.ty, at, rotation: rot, wall: None, z: 0.0 };
                if let Some(fp) = svc::footprint(&f) {
                    let clear = !l.fixtures.iter().filter_map(svc::footprint).any(|g| svc::hit(&fp, &g, 0.4));
                    let doors = sd.gaps.iter().all(|g| g.s1 + 0.6 < s || g.s0 - 0.6 > s + unit.l);
                    if clear && doors && inside_room(&fp, room) {
                        return Some((at, rot, sd.wall));
                    }
                }
                s += 0.3;
            }
        }
    }
    None
}

fn inside_room(r: &svc::R, room: &Room) -> bool {
    let c = room.clear;
    r[0] >= c[0] - 1e-6 && r[1] >= c[1] - 1e-6 && r[2] <= c[2] + 1e-6 && r[3] <= c[3] + 1e-6
}
