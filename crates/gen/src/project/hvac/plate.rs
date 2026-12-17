// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Air for a building on a plate, whose storeys may turn, set back or step one by one. The
//! risers stand in the service shaft of the core, which keeps its place on every storey however
//! the plates turn. The storeys are zoned bottom up so that each zone's rooftop unit carries its
//! air; a zone's two risers share one column of the shaft, supply at its back, extract at its
//! front. On each storey a spur leaves the riser square to the core to the corridor ring, the
//! main runs both ways round the ring from there, and a branch leaves it square into each room
//! to a row of terminals. Supply hangs above extract, so branches of the two cross.

use super::super::footprint::{self, Region};
use super::super::offset;
use super::*;

type P = (f64, f64);

fn v_sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn v_add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}
fn v_mul(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}
fn v_dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn v_len(a: P) -> f64 {
    a.0.hypot(a.1)
}
fn v_unit(a: P) -> P {
    let l = v_len(a).max(1e-12);
    (a.0 / l, a.1 / l)
}
fn v_perp(a: P) -> P {
    (-a.1, a.0)
}

fn poly_area(r: &[P]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>().abs() / 2.0
}

fn centroid(r: &[P]) -> P {
    let n = r.len();
    let (mut a, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (p, q) = (r[i], r[(i + 1) % n]);
        let c = p.0 * q.1 - q.0 * p.1;
        a += c;
        cx += (p.0 + q.0) * c;
        cy += (p.1 + q.1) * c;
    }
    if a.abs() < 1e-12 {
        return r.first().copied().unwrap_or((0.0, 0.0));
    }
    (cx / (3.0 * a), cy / (3.0 * a))
}

/// Distances along the ray `o + t * dir` (`dir` a unit vector) where it crosses the ring, in order.
fn ray_hits(o: P, dir: P, ring: &[P]) -> Vec<f64> {
    let n = ring.len();
    let mut out = vec![];
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let e = v_sub(b, a);
        let den = dir.0 * e.1 - dir.1 * e.0;
        if den.abs() < 1e-12 {
            continue;
        }
        let w = v_sub(a, o);
        let t = (w.0 * e.1 - w.1 * e.0) / den;
        let s = (w.0 * dir.1 - w.1 * dir.0) / den;
        if t > 1e-9 && (-1e-9..=1.0 + 1e-9).contains(&s) {
            out.push(t);
        }
    }
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    out
}

fn edge_dist(q: P, ring: &[P]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| seg_dist(q, ring[i], ring[(i + 1) % n])).fold(f64::MAX, f64::min)
}

/// A closed polyline walked by its length from its first vertex.
struct Line {
    pts: Vec<P>,
    cum: Vec<f64>,
    per: f64,
}

impl Line {
    fn new(pts: Vec<P>) -> Line {
        let n = pts.len();
        let mut cum = vec![0.0];
        for i in 0..n {
            let l = v_len(v_sub(pts[(i + 1) % n], pts[i]));
            cum.push(cum[i] + l);
        }
        let per = cum[n];
        Line { pts, cum, per }
    }

    fn n(&self) -> usize {
        self.pts.len()
    }

    fn edge_len(&self, e: usize) -> f64 {
        self.cum[e + 1] - self.cum[e]
    }

    fn dir(&self, e: usize) -> P {
        v_unit(v_sub(self.pts[(e + 1) % self.n()], self.pts[e]))
    }

    /// Edge and distance along it of the length `t`, taken round the loop.
    fn locate(&self, t: f64) -> (usize, f64) {
        let t = t.rem_euclid(self.per);
        let e = (0..self.n()).rev().find(|&e| self.cum[e] <= t + 1e-12).unwrap_or(0);
        (e, t - self.cum[e])
    }

    fn at(&self, t: f64) -> P {
        let (e, s) = self.locate(t);
        v_add(self.pts[e], v_mul(self.dir(e), s))
    }

    /// The length at the point of the loop nearest to `q`, and its distance.
    fn project(&self, q: P) -> (f64, f64) {
        let mut best = (0.0, f64::MAX);
        for e in 0..self.n() {
            let (a, u, l) = (self.pts[e], self.dir(e), self.edge_len(e));
            let s = v_dot(v_sub(q, a), u).clamp(0.0, l);
            let d = v_len(v_sub(q, v_add(a, v_mul(u, s))));
            if d < best.1 {
                best = (self.cum[e] + s, d);
            }
        }
        best
    }

    /// Whether length `t` keeps `m` from both corners of its edge.
    fn clear_of_corners(&self, t: f64, m: f64) -> bool {
        let (e, s) = self.locate(t);
        s >= m - 1e-9 && s <= self.edge_len(e) - m + 1e-9
    }

    /// The vertices strictly between lengths `a` and `b` walking forward (`fwd`) or back.
    fn between(&self, a: f64, b: f64, fwd: bool) -> Vec<P> {
        let n = self.n();
        let rel = |t: f64| if fwd { (t - a).rem_euclid(self.per) } else { (a - t).rem_euclid(self.per) };
        let span = rel(b);
        let mut v: Vec<(f64, P)> = (0..n).map(|i| (rel(self.cum[i]), self.pts[i])).filter(|(r, _)| *r > 1e-9 && *r < span - 1e-9).collect();
        v.sort_by(|x, y| x.0.total_cmp(&y.0));
        v.into_iter().map(|x| x.1).collect()
    }
}

/// Width of the cable and water riser strip beside the air risers: the tray and its clearance.
pub(crate) fn cable_strip() -> f64 {
    rule("services.elec.tray_w") + 2.0 * rule("services.elec.tray_clear")
}

/// The air each storey of the plate asks for, estimated from its room band round the facade
/// as offices: the larger of supply and extract.
fn floor_estimate(spec: &ProjectSpec, regions: &[Region], band: f64) -> Vec<f64> {
    regions
        .iter()
        .enumerate()
        .map(|(k, r)| {
            let inner: f64 = offset::inset(r, band).iter().map(footprint::region_area).sum();
            let a = (footprint::region_area(r) - inner).max(0.0);
            let clear = spec.storey_height(k) - svc::slab();
            let (s, e) = demand(RoomKind::Office, a, clear, false, super::super::RoomTags::default());
            s.max(e)
        })
        .collect()
}

/// Storeys zoned bottom up so that no zone carries more than the largest unit: (first, end).
fn zones(flows: &[f64]) -> Vec<(usize, usize)> {
    let cap = units().iter().map(|u| u.cap).fold(0.0, f64::max);
    let mut out = vec![];
    let (mut k0, mut q) = (0, 0.0);
    for (k, f) in flows.iter().enumerate() {
        if k > k0 && q + f > cap {
            out.push((k0, k));
            k0 = k;
            q = 0.0;
        }
        q += f;
    }
    if k0 < flows.len() {
        out.push((k0, flows.len()));
    }
    out
}

/// Widths of the core's service cell, most zones first: one column of the shaft per zone holds
/// its two risers across the core `depth`, the cable and water riser strip stands beside them.
/// The strip alone when the plate gets no central air or the core is too shallow for two
/// risers; empty without services.
pub(crate) fn shaft_widths(spec: &ProjectSpec, regions: &[Region], band: f64, depth: f64) -> Vec<f64> {
    if !spec.mep_auto {
        return vec![];
    }
    let ins = super::super::build::lift_inset();
    let sv = spec.services;
    let strip = (sv.electrical || sv.water).then(|| 2.0 * ins + cable_strip());
    let air = spec.services.hvac != Some(false) && !residential(spec) && spec.roof != RoofKind::Pitched;
    if !air {
        return strip.into_iter().collect();
    }
    let dn = Dn::read(false);
    let flows = floor_estimate(spec, regions, band);
    let zs = zones(&flows);
    let dmax = zs.iter().map(|&(a, b)| riser_round(&dn, flows[a..b].iter().sum())).fold(0.0, f64::max);
    if dmax <= 0.0 || depth - 2.0 * ins < 2.0 * (dmax + dn.shaft_clear) + dn.riser_gap {
        return strip.into_iter().collect();
    }
    let side = strip.map_or(0.0, |_| cable_strip() + rule("core.lift_wall"));
    let mut out: Vec<f64> = (1..=zs.len())
        .rev()
        .map(|n| side + 2.0 * ins + 2.0 * dn.shaft_clear + n as f64 * dmax + (n - 1) as f64 * dn.riser_gap)
        .collect();
    out.extend(strip);
    out
}

/// A room's air on one storey.
struct Rm {
    k: usize,
    i: usize,
    q: [f64; 2],
}

/// A take-off on a storey's main: its length on the ring, the room and the air it carries.
#[derive(Clone)]
struct Tap {
    t: f64,
    room: usize,
    q: f64,
}

/// One zone: its storeys, risers (supply, extract) and their diameters.
struct Zone {
    k0: usize,
    k1: usize,
    q: [f64; 2],
    riser: [P; 2],
    d: [f64; 2],
    col: f64,
}

/// Air for a plate building with a duct shaft in its core; `false`, with `p` untouched, when
/// the project has none or is no plate.
pub(super) fn ring(spec: &ProjectSpec, p: &mut GProject) -> Result<bool, GenError> {
    let Some(plate) = spec.plate.as_ref() else { return Ok(false) };
    if spec.roof == RoofKind::Pitched || p.storeys.is_empty() {
        return Ok(false);
    }
    let n = p.storeys.len();
    let Ok(regions) = (0..n).map(|k| plate.at(k)).collect::<Result<Vec<Region>, String>>() else { return Ok(false) };
    let Ok(band_d) = super::super::plate::plate_band(spec, &regions) else { return Ok(false) };
    let duct = |k: usize| p.storeys[k].layout.shafts.iter().find(|s| s.kind == crate::ShaftKind::Duct).map(|s| s.ring.clone());
    let Some(sh) = duct(0).filter(|r| r.len() == 4) else { return Ok(false) };
    if (1..n).any(|k| duct(k).as_ref() != Some(&sh)) {
        return Ok(false);
    }
    // the shaft's own axes: `u` along the core, `v` from its back to its front
    let o = sh[0];
    let (ux, sw) = (v_unit(v_sub(sh[1], sh[0])), v_len(v_sub(sh[1], sh[0])));
    let (vx, sd) = (v_unit(v_sub(sh[3], sh[0])), v_len(v_sub(sh[3], sh[0])));
    let w = |u: f64, v: f64| v_add(o, v_add(v_mul(ux, u), v_mul(vx, v)));

    let res = residential(spec);
    let dn = Dn::read(res);
    let air = super::super::mech::AirPlan::new(spec, p);
    let h_max = floors_h_max(p);
    let mut rooms: Vec<Rm> = vec![];
    for (k, st) in p.storeys.iter().enumerate() {
        let clear = st.height - svc::slab();
        for (i, (pr, gr)) in st.rooms.iter().zip(&st.layout.rooms).enumerate() {
            if matches!(pr.kind, RoomKind::Corridor | RoomKind::Stair | RoomKind::Lift) {
                continue;
            }
            let area = poly_area(&gr.polygon);
            let tags = spec.room_tags.of(pr.kind, &gr.name);
            let (qs, qe) = spec
                .model
                .as_ref()
                .and_then(|m| m.air(pr.kind, &gr.name, area, clear, &spec.rules))
                .unwrap_or_else(|| air.room(k, i, demand(pr.kind, area, clear, res, tags)));
            if qs + qe > 0.0 {
                rooms.push(Rm { k, i, q: [qs, qe] });
            }
        }
    }
    // the unit moves as much air in as out: the smaller system raised to the larger
    let tot = [0, 1].map(|s| rooms.iter().map(|r| r.q[s]).sum::<f64>());
    let small = usize::from(tot[0] >= tot[1]);
    if tot[small] > 0.0 && tot[small] < tot[1 - small] {
        let f = tot[1 - small] / tot[small];
        rooms.iter_mut().for_each(|r| r.q[small] = up5(r.q[small] * f));
    }
    let has = [0, 1].map(|s| rooms.iter().any(|r| r.q[s] > 0.0));
    if !has[0] && !has[1] {
        return Ok(false);
    }
    let floor_q: Vec<[f64; 2]> = (0..n).map(|k| [0, 1].map(|s| rooms.iter().filter(|r| r.k == k).map(|r| r.q[s]).sum::<f64>())).collect();

    // zones and their risers: as many as the shaft has columns for, from the ground up
    let zs = zones(&floor_q.iter().map(|q| q[0].max(q[1])).collect::<Vec<_>>());
    let zq = |a: usize, b: usize| [0, 1].map(|s| floor_q[a..b].iter().map(|q| q[s]).sum::<f64>());
    let dmax = zs.iter().flat_map(|&(a, b)| zq(a, b)).filter(|q| *q > 0.0).map(|q| riser_round(&dn, q)).fold(0.0, f64::max);
    let cols = ((sw - 2.0 * dn.shaft_clear + dn.riser_gap) / (dmax + dn.riser_gap)).floor().max(0.0) as usize;
    if cols == 0 || sd < 2.0 * (dmax + dn.shaft_clear) + dn.riser_gap {
        p.metrics.push(("hvac_core_bay_unfit", 1.0));
        return Ok(false);
    }
    let rows = [dn.shaft_clear + dmax / 2.0, sd - dn.shaft_clear - dmax / 2.0];
    let mut zones_: Vec<Zone> = zs
        .iter()
        .take(cols)
        .enumerate()
        .map(|(j, &(k0, k1))| {
            let q = zq(k0, k1);
            let col = dn.shaft_clear + dmax / 2.0 + j as f64 * (dmax + dn.riser_gap);
            Zone { k0, k1, q, riser: [w(col, rows[0]), w(col, rows[1])], d: q.map(|x| if x > 0.0 { riser_round(&dn, x) } else { 0.0 }), col }
        })
        .collect();

    // the duct layers of every storey: supply over extract under the slab, terminals below
    let dbr = [0, 1].map(|s| {
        rooms.iter().filter(|r| r.q[s] > 0.0).map(|r| round(&dn, r.q[s], dn.v_branch).max(term_for(s, r.q[s]).neck_d)).fold(0.0, f64::max)
    });
    let bandz = [0, 1].map(|s| h_max.max(dbr[s]));
    let neck = [rule("services.hvac.neck_supply"), rule("services.hvac.neck_extract")];
    let levels = |k: usize| -> ([f64; 2], f64) {
        let st = &p.storeys[k];
        let top = st.elevation + st.height - svc::slab() - dn.top_gap;
        let z0 = top - bandz[0] / 2.0;
        let z1 = if has[0] { z0 - bandz[0] / 2.0 - dn.layer_gap - bandz[1] / 2.0 } else { top - bandz[1] / 2.0 };
        let zm = [z0, z1];
        let face = (0..2).filter(|&s| has[s]).map(|s| zm[s] - dn.drop_bend * dbr[s] - dn.drop_gap - neck[s]).fold(f64::INFINITY, f64::min);
        (zm, face - st.elevation)
    };

    // the rooftop units, a row in front of the core and one behind it: each zone's riser
    // farther from its unit runs over the nearer, a later zone of a row over the earlier ones
    let roof = p.roof.elevation;
    let top_ring = p.roof.ring.clone();
    let heads = super::super::fire::head_keepout(spec, p);
    let shafts: Vec<Vec<P>> = p.storeys[n - 1].layout.shafts.iter().filter(|s| s.kind != crate::ShaftKind::Duct).map(|s| s.ring.clone()).collect();
    let pad = dn.unit_clear;
    let ins = super::super::build::lift_inset();
    let r_max = dn.bend * dmax;
    let leg = tee_leg((dmax, 0.0));
    let picked: Vec<Unit> = zones_.iter().map(|z| pick_unit(z.q[0].max(z.q[1]))).collect();
    let unit_h = picked.iter().map(|u| u.h).fold(0.0, f64::max);
    let zbase = dn.plinth + unit_h + r_max + leg + dn.margin + dn.plant_gap;
    let step = dmax + dn.plant_layer_gap;
    let free = |c: P, ax: P, l: f64, wd: f64| {
        let ay = v_perp(ax);
        let corners: Vec<P> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .iter()
            .map(|(a, b)| v_add(c, v_add(v_mul(ax, a * (l / 2.0 + pad)), v_mul(ay, b * (wd / 2.0 + pad)))))
            .collect();
        let in_roof = corners.iter().all(|q| crate::check::inside(&top_ring, *q) && edge_dist(*q, &top_ring) >= dn.roof_edge);
        let lo = corners.iter().fold((f64::MAX, f64::MAX), |a, q| (a.0.min(q.0), a.1.min(q.1)));
        let hi = corners.iter().fold((f64::MIN, f64::MIN), |a, q| (a.0.max(q.0), a.1.max(q.1)));
        let meets = |a: P, b: P| a.0 < hi.0 && b.0 > lo.0 && a.1 < hi.1 && b.1 > lo.1;
        in_roof
            && !heads.iter().any(|h| meets(h.0, h.1))
            && !shafts.iter().chain(std::iter::once(&sh)).any(|s| {
                let b = bbox(s);
                meets((b.0, b.1), (b.2, b.3))
            })
    };
    // per row (front, back): the cursor along `u` and the zones placed so far
    let mut cursor = [f64::MIN, f64::MIN];
    let mut in_row = [0usize; 2];
    let mut plant: Vec<(usize, GFixture, [f64; 2], P)> = vec![];
    let mut taken: Vec<(P, P, f64, f64)> = vec![];
    for (j, z) in zones_.iter().enumerate() {
        let u = picked[j];
        let off = u.l * dn.port_frac;
        let r = [0, 1].map(|s| dn.bend * z.d[s]);
        let mut done = false;
        for row in 0..2 {
            // front row: supply (at the back of the column) is the far riser; behind, extract
            let far = row;
            let nu = if row == 0 {
                (sd + ins + pad + u.w / 2.0).max(rows[0] + 2.0 * r[0] + dn.margin).max(rows[1] + 2.0 * r[1] + dn.margin)
            } else {
                (-ins - pad - u.w / 2.0).min(rows[1] - 2.0 * r[1] - dn.margin).min(rows[0] - 2.0 * r[0] - dn.margin)
            };
            let mut uu = (cursor[row] + pad * 2.0 + u.l / 2.0).max(z.col + 2.0 * r_max + dn.margin + off);
            let tries = rule("services.hvac.deepen_steps") as usize;
            let mut found = None;
            for _ in 0..tries {
                let c = w(uu, nu);
                let overlaps = taken.iter().any(|t| {
                    let d = v_sub(c, t.0);
                    v_dot(d, ux).abs() < (u.l + t.2) / 2.0 + 2.0 * pad && v_dot(d, vx).abs() < (u.w + t.3) / 2.0 + 2.0 * pad
                });
                if !overlaps && free(c, ux, u.l, u.w) {
                    found = Some(c);
                    break;
                }
                uu += u.w / 2.0;
            }
            let Some(c) = found else { continue };
            // supply sits at +off along the unit's axis: turn it so the far riser takes the far port
            let rot = if far == 0 { ux.1.atan2(ux.0) } else { (-ux.1).atan2(-ux.0) };
            let level = in_row[row];
            let zl = [0, 1].map(|s| roof + zbase + (2 * level + usize::from(s == far)) as f64 * step);
            plant.push((j, GFixture { scale: 1.0, min_clear: 0.0, family: UNIT_FAMILY, ty: u.ty, at: c, rotation: rot, wall: None, z: dn.plinth }, zl, w(z.col, nu)));
            taken.push((c, ux, u.l, u.w));
            cursor[row] = uu + u.l / 2.0;
            in_row[row] += 1;
            done = true;
            break;
        }
        if !done {
            break;
        }
    }
    let placed_zones = plant.len();
    zones_.truncate(placed_zones);
    if zones_.is_empty() {
        p.metrics.push(("hvac_unserved", 1.0));
        p.metrics.push(("hvac_refused_roof", 1.0));
        return Ok(true);
    }

    let mut hv = GHvac::default();
    let mut fixtures: Vec<Vec<GFixture>> = vec![vec![]; n];
    let (mut placed, mut terminals, mut lost, mut metres) = ([0.0; 2], 0usize, 0usize, 0.0);
    let mut off_ring = 0usize;
    // rooms of the storeys no zone reaches
    let served_to = zones_.last().map_or(0, |z| z.k1);
    lost += rooms.iter().filter(|r| r.k >= served_to).map(|r| (0..2).filter(|&s| r.q[s] > 0.0).count()).sum::<usize>();
    let c_half = spec.corridor / 2.0;
    for (j, z) in zones_.iter().enumerate() {
        let net = j as u8;
        let (_, unit_f, zl, corner) = plant[j].clone();
        let plant_ix = hv.plant.len();
        hv.plant.push(unit_f.clone());
        let ports: Vec<(f64, f64, f64)> = air_ports(&unit_f).into_iter().map(|(_, q)| (q.0, q.1, q.2 + roof)).collect();
        // per storey of the zone, the air each system takes off the riser there
        let mut taken_q: Vec<[f64; 2]> = vec![[0.0; 2]; n];
        for k in z.k0..z.k1 {
            let st = &p.storeys[k];
            let (zm, face) = levels(k);
            let Some(line) = footprint::largest(offset::inset(&regions[k], band_d + c_half)).filter(|r| r.holes.is_empty()).map(|r| Line::new(r.outer)) else {
                off_ring += 1;
                lost += rooms.iter().filter(|r| r.k == k).count();
                continue;
            };
            // the ring runs in the corridor all round, or the storey is left
            let corrs: Vec<&Vec<P>> = st.rooms.iter().zip(&st.layout.rooms).filter(|(r, _)| r.kind == RoomKind::Corridor).map(|(_, g)| &g.polygon).collect();
            let on_ring = (0..line.n()).all(|e| {
                let m = line.at(line.cum[e] + line.edge_len(e) / 2.0);
                corrs.iter().any(|c| crate::check::inside(c, m))
            });
            if !on_ring {
                off_ring += 1;
                lost += rooms.iter().filter(|r| r.k == k).map(|r| (0..2).filter(|&s| r.q[s] > 0.0).count()).sum::<usize>();
                continue;
            }
            for s in 0..2 {
                let fq = floor_q[k][s];
                if fq <= 0.0 {
                    continue;
                }
                let ms = main_widest(&dn, fq, h_max);
                let sec = svc::duct_section(ms);
                let rb = mep::default_bend_radius(&sec, false).max(mep::default_bend_radius(&sec, true));
                let tl = tee_leg(ms);
                let corner_m = rb + tl + dn.margin;
                let pitch = 2.0 * tl + dn.margin + rule("services.hvac.tap_extra");
                // the spur: square off the core from the riser to the ring, back for supply
                let rp = z.riser[s];
                let dir = if s == 0 { v_mul(vx, -1.0) } else { vx };
                let Some(hit) = ray_hits(rp, dir, &line.pts).first().copied() else {
                    lost += rooms.iter().filter(|r| r.k == k && r.q[s] > 0.0).count();
                    continue;
                };
                let (mut tc, _) = line.project(v_add(rp, v_mul(dir, hit)));
                if !line.clear_of_corners(tc, corner_m) {
                    let (e, s0) = line.locate(tc);
                    let l = line.edge_len(e);
                    if l < 2.0 * corner_m {
                        lost += rooms.iter().filter(|r| r.k == k && r.q[s] > 0.0).count();
                        continue;
                    }
                    tc = line.cum[e] + s0.clamp(corner_m, l - corner_m);
                }
                let cpt = line.at(tc);
                // the spur passes no other riser standing at this storey
                let spur_half = ms.0.max(ms.1) / 2.0;
                let blocked = zones_.iter().filter(|q| q.k0 <= k).flat_map(|q| (0..2).map(move |t| (q.riser[t], q.d[t]))).any(|(q, d)| {
                    v_len(v_sub(q, rp)) > 1e-6 && d > 0.0 && seg_dist(q, rp, cpt) < d / 2.0 + spur_half + dn.margin
                });
                if blocked {
                    lost += rooms.iter().filter(|r| r.k == k && r.q[s] > 0.0).count();
                    continue;
                }
                // the taps: each room's branches spread across it, supply and extract interleaved
                let mut taps: Vec<Tap> = vec![];
                for r in rooms.iter().filter(|r| r.k == k && r.q[s] > 0.0) {
                    let gr = &st.layout.rooms[r.i];
                    let mut cen = centroid(&gr.polygon);
                    if !crate::check::inside(&gr.polygon, cen) {
                        cen = gr.point;
                    }
                    let (t0, _) = line.project(cen);
                    let (e, _) = line.locate(t0);
                    let ue = line.dir(e);
                    let width = ray_hits(cen, ue, &gr.polygon).first().copied().unwrap_or(0.0)
                        + ray_hits(cen, v_mul(ue, -1.0), &gr.polygon).first().copied().unwrap_or(0.0);
                    let nb = [0, 1].map(|x| if r.q[x] > 0.0 { (r.q[x] / terms(x)[1].cap).ceil().max(1.0) as usize } else { 0 });
                    let mine = nb[s].max(1);
                    let span = (width - 2.0 * dn.wall_keep).max(0.0);
                    // slots across the room, supply and extract taking turns
                    let slots = 2 * nb[0].max(nb[1]).max(1);
                    for b in 0..mine {
                        let slot = if nb[1 - s] == 0 { 2 * b + 1 } else { 2 * b + s };
                        let f = if nb[1 - s] == 0 { slot as f64 / slots as f64 } else { (slot as f64 + 0.5) / slots as f64 };
                        let off = (f - 0.5) * span;
                        let q = up5(r.q[s] / mine as f64);
                        taps.push(Tap { t: t0 + off, room: r.i, q });
                    }
                }
                // each arm walks out from the spur; a tap closer than the pitch moves on, one
                // past the middle of the ring or onto no room is lost
                let rel = |t: f64| (t - tc).rem_euclid(line.per);
                let half = line.per / 2.0;
                let mut arms: [Vec<(f64, Tap, P, P, f64, f64)>; 2] = [vec![], vec![]];
                // per arm: the tap's distance from the spur, its air and its point on the ring
                let mut kept: [Vec<(f64, f64, P)>; 2] = [vec![], vec![]];
                for fwd in [true, false] {
                    let mut list: Vec<Tap> = taps.iter().filter(|t| (rel(t.t) <= half) == fwd).cloned().collect();
                    let dist = |t: &Tap| if fwd { rel(t.t) } else { line.per - rel(t.t) };
                    list.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
                    let mut last = 0.0;
                    for tp in list {
                        let mut a = dist(&tp).max(last + pitch);
                        let to_t = |a: f64| if fwd { tc + a } else { tc - a };
                        let mut ok = false;
                        let steps = rule("services.hvac.deepen_steps") as usize;
                        for _ in 0..steps {
                            if a > half - pitch / 2.0 {
                                break;
                            }
                            if line.clear_of_corners(to_t(a), corner_m) {
                                ok = true;
                                break;
                            }
                            a += dn.deepen_step;
                        }
                        if !ok {
                            lost += 1;
                            continue;
                        }
                        // the branch square off the ring into the room
                        let t = to_t(a);
                        let tp_pt = line.at(t);
                        let (e, _) = line.locate(t);
                        let mut nrm = v_perp(line.dir(e));
                        let gr = &st.layout.rooms[tp.room];
                        let cen = gr.point;
                        if v_dot(v_sub(cen, tp_pt), nrm) < 0.0 {
                            nrm = v_mul(nrm, -1.0);
                        }
                        let hits = ray_hits(tp_pt, nrm, &gr.polygon);
                        let (r_in, r_out) = match hits.as_slice() {
                            [a, b, ..] => (*a, *b),
                            _ => {
                                lost += 1;
                                continue;
                            }
                        };
                        let mid = v_add(tp_pt, v_mul(nrm, (r_in + r_out) / 2.0));
                        if r_out - r_in < 2.0 * dn.wall_keep || !crate::check::inside(&gr.polygon, mid) {
                            lost += 1;
                            continue;
                        }
                        last = a;
                        arms[usize::from(!fwd)].push((a, tp, tp_pt, nrm, r_in, r_out));
                    }
                }
                if arms.iter().all(Vec::is_empty) {
                    continue;
                }
                let zs_ = zm[s];
                let p3 = |q: P, z: f64| (q.0, q.1, z);
                // the branches and their terminals
                let mut floor_total = 0.0;
                for (ai, arm) in arms.iter().enumerate() {
                    for &(a, ref tp, tpt, nrm, r_in, r_out) in arm {
                        let gr = &st.layout.rooms[tp.room];
                        let total = ((tp.q / terms(s)[1].cap).ceil() as usize).max(1);
                        let d0 = round(&dn, tp.q, dn.v_branch);
                        let depth = r_out - r_in - 2.0 * dn.wall_keep;
                        let ny = total.min(1 + (depth.max(0.0) / row_pitch(&dn, d0)).floor() as usize).max(1);
                        let qt = up5(tp.q / ny as f64);
                        let t = term_for(s, qt);
                        let pts: Vec<P> = (0..ny)
                            .map(|y| v_add(tpt, v_mul(nrm, r_in + dn.wall_keep + depth.max(0.0) * (y as f64 + 0.5) / ny as f64)))
                            .filter(|q| crate::check::inside(&gr.polygon, *q) && edge_dist(*q, &gr.polygon) >= dn.wall_keep - 1e-6)
                            .collect();
                        if pts.is_empty() {
                            lost += 1;
                            continue;
                        }
                        let ny = pts.len();
                        let neck_z = st.elevation + face + t.neck_h;
                        let dd = round(&dn, qt, dn.v_branch).max(t.neck_d);
                        let mut from = tpt;
                        for (y, q) in pts.iter().enumerate() {
                            let down = qt * (ny - y) as f64;
                            let d = round(&dn, down, dn.v_branch).max(dd);
                            if y + 1 == ny {
                                let pts3 = vec![p3(from, zs_), p3(*q, zs_), p3(*q, neck_z)];
                                metres += len(&pts3);
                                hv.ducts.push(GDuct { net, sys: SYS[s], storey: k, points: pts3, size: (d, 0.0), flow: down, bend: Some(dn.drop_bend * d) });
                            } else {
                                let run = vec![p3(from, zs_), p3(*q, zs_)];
                                let drop = vec![p3(*q, zs_), p3(*q, neck_z)];
                                metres += len(&run) + len(&drop);
                                hv.ducts.push(GDuct { net, sys: SYS[s], storey: k, points: run, size: (d, 0.0), flow: down, bend: None });
                                hv.ducts.push(GDuct { net, sys: SYS[s], storey: k, points: drop, size: (dd, 0.0), flow: qt, bend: None });
                            }
                            let idx = st.layout.fixtures.len() + fixtures[k].len();
                            let rot = nrm.1.atan2(nrm.0);
                            fixtures[k].push(GFixture { scale: 1.0, min_clear: 0.0, family: t.fam, ty: t.ty, at: *q, rotation: rot, wall: None, z: face });
                            hv.links.push(GAirLink { storey: k, fixture: idx, connector: "Air", sys: SYS[s], net });
                            terminals += 1;
                            from = *q;
                        }
                        let q = qt * ny as f64;
                        placed[s] += q;
                        floor_total += q;
                        kept[ai].push((a, q, tpt));
                    }
                }
                // the main from the spur out along each arm, a run between each two taps
                for (ai, arm) in kept.iter().enumerate() {
                    let fwd = ai == 0;
                    let mut prev = (tc, cpt);
                    for (i, &(a, _, tpt)) in arm.iter().enumerate() {
                        let down: f64 = arm[i..].iter().map(|x| x.1).sum();
                        let t = if fwd { tc + a } else { tc - a };
                        let mut pts = vec![p3(prev.1, zs_)];
                        pts.extend(line.between(prev.0, t, fwd).into_iter().map(|q| p3(q, zs_)));
                        pts.push(p3(tpt, zs_));
                        metres += len(&pts);
                        hv.ducts.push(GDuct { net, sys: SYS[s], storey: k, points: pts, size: main_size(&dn, down, h_max), flow: down, bend: None });
                        prev = (t, tpt);
                    }
                }
                if floor_total <= 0.0 {
                    continue;
                }
                let spur = vec![p3(rp, zs_), p3(cpt, zs_)];
                metres += len(&spur);
                hv.ducts.push(GDuct { net, sys: SYS[s], storey: k, points: spur, size: main_size(&dn, floor_total, h_max), flow: floor_total, bend: None });
                taken_q[k][s] = floor_total;
            }
        }
        // the risers: a run between each two storeys that take air off them, then up to the unit
        for s in 0..2 {
            let ks: Vec<usize> = (z.k0..z.k1).filter(|&k| taken_q[k][s] > 0.0).collect();
            let Some(&top) = ks.last() else { continue };
            let rp = z.riser[s];
            for wnd in ks.windows(2) {
                let (lo, hi) = (wnd[0], wnd[1]);
                let q: f64 = ks.iter().filter(|&&k| k <= lo).map(|&k| taken_q[k][s]).sum();
                let pts = vec![(rp.0, rp.1, levels(hi).0[s]), (rp.0, rp.1, levels(lo).0[s])];
                metres += len(&pts);
                hv.ducts.push(GDuct { net, sys: SYS[s], storey: lo, points: pts, size: (riser_round(&dn, q), 0.0), flow: q, bend: None });
            }
            let q: f64 = ks.iter().map(|&k| taken_q[k][s]).sum();
            let port = ports[s];
            let c = v_add(rp, v_mul(vx, v_dot(v_sub(corner, rp), vx)));
            let pts = vec![
                (rp.0, rp.1, levels(top).0[s]),
                (rp.0, rp.1, zl[s]),
                (c.0, c.1, zl[s]),
                (port.0, port.1, zl[s]),
                port,
            ];
            metres += len(&pts);
            hv.ducts.push(GDuct { net, sys: SYS[s], storey: n, points: pts, size: (riser_round(&dn, q), 0.0), flow: q, bend: None });
            hv.links.push(GAirLink { storey: n, fixture: plant_ix, connector: if s == 0 { "Supply" } else { "Return" }, sys: SYS[s], net });
        }
    }
    if terminals == 0 {
        p.metrics.push(("hvac_unserved", 1.0));
        return Ok(true);
    }
    for (k, f) in fixtures.into_iter().enumerate() {
        p.storeys[k].layout.fixtures.extend(f);
        if p.storeys[k].layout.fixtures.len() > super::super::slots::FIXTURES_MAX as usize {
            return Err(GenError::Infeasible(format!("too many fixtures and air terminals on floor {}", k + 1)));
        }
    }
    let no = |i: u8| net_names(spec.lang, i);
    hv.names = no(1);
    hv.nets = (2..=zones_.len() as u8).map(no).collect();
    hv.flow = (placed[0], placed[1]);
    p.hvac = hv;
    p.metrics.extend([
        ("hvac_supply_m3h", placed[0]),
        ("hvac_extract_m3h", placed[1]),
        ("hvac_terminals", terminals as f64),
        ("hvac_unserved", lost as f64),
        ("hvac_duct_m", (metres * 10.0).round() / 10.0),
        ("hvac_units", zones_.len() as f64),
        ("hvac_zones", zs.len() as f64),
        ("hvac_plate_off_ring", off_ring as f64),
    ]);
    Ok(true)
}
