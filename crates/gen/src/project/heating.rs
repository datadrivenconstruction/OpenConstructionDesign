// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Heating of a model that came without it: radiators on the walls of the rooms people use,
//! sized by the room's heat load, and a supply and a return pipe tree to them through the
//! storey, wall crossings sleeved. The trunk of each tree ends at the first radiator of the
//! storey: the heat source is the building's own to connect.

use super::free_route::{self as fr, Site};
use super::mech::loads;
use super::rules::rule;
use super::{svc, GProject, GSvcLink, ProjectSpec, SvcSys};
use crate::GFixture;
use ddc_geom::mep::route3d::Terminal;
use ddc_geom::mep::PipeMaterial;

const FAMILY: &str = "Radiator";
/// Library types: (name, length m, heat output W at the rule's output per metre).
const TYPES: [(&str, f64); 2] = [("600x500", 0.6), ("1000x500", 1.0)];
/// Radiator connectors: name, which end of the panel (-1 left, 1 right).
const PORTS: [(&str, f64); 2] = [("Supply", -1.0), ("Return", 1.0)];
/// Pipe height above the storey level, m: the radiator connectors' own.
const PIPE_Z: f64 = 0.03;
/// Heat the pipes of each size carry, W: DN15, 20, 25, 32, then 40.
const DN_W: [(u32, f64); 4] = [(15, 3000.0), (20, 7000.0), (25, 14000.0), (32, 28000.0)];

struct Rad {
    fixture: usize,
    watts: f64,
}

/// Radiators and their pipes on every storey; what could not be placed or reached is said in
/// the services' issues.
pub(super) fn heat(spec: &ProjectSpec, p: &mut GProject) -> Result<(), String> {
    let res = loads::residential(spec.typology);
    let ls = loads::room_loads(spec, res, p);
    let per_m = rule("mep.hvac.rad_w_m");
    for k in 0..p.storeys.len() {
        let rooms = svc::rooms(&p.storeys[k]);
        let mut rads: Vec<Rad> = vec![];
        for l in ls.iter().filter(|l| l.storey == k && l.kind.habitable() && l.heating() > 0.0) {
            let Some(room) = rooms.iter().find(|r| r.idx == l.room) else {
                p.services.issues.push(format!("storey {k} room {}: no working rectangle for a radiator", l.number));
                continue;
            };
            let big = TYPES[1].1 * per_m;
            let n = (l.heating() / big).ceil().max(1.0) as usize;
            let (ty, len) = if n == 1 && l.heating() <= TYPES[0].1 * per_m { TYPES[0] } else { TYPES[1] };
            let watts = l.heating() / n as f64;
            // exterior walls first, then the longest
            let mut order: Vec<usize> = (0..4).collect();
            order.sort_by(|a, b| {
                let (x, y) = (&room.sides[*a], &room.sides[*b]);
                y.ext.cmp(&x.ext).then(y.len.total_cmp(&x.len))
            });
            let mut placed = 0;
            'sides: for j in order {
                let sd = &room.sides[j];
                if sd.half <= 0.0 || sd.len < len + 0.3 {
                    continue;
                }
                let mut s = 0.15;
                while s + len + 0.15 <= sd.len && placed < n {
                    let band = (0.0, 0.8);
                    if sd.free(s - 0.05, s + len + 0.05, 0.1, band.0, band.1) {
                        let f = GFixture {
                            scale: 1.0,
                            min_clear: 0.0,
                            family: FAMILY,
                            ty,
                            at: sd.at(s + len / 2.0, 0.0),
                            rotation: sd.wall_rot(),
                            wall: sd.wall,
                            z: 0.0,
                        };
                        let fp = svc::footprint(&f);
                        let l0 = &p.storeys[k].layout;
                        let taken = |g: &GFixture| match (fp, svc::footprint(g)) {
                            (Some(a), Some(b)) => svc::hit(&a, &b, 0.1),
                            _ => false,
                        };
                        if !l0.fixtures.iter().any(taken) {
                            let i = p.storeys[k].layout.fixtures.len();
                            p.storeys[k].layout.fixtures.push(f);
                            rads.push(Rad { fixture: i, watts });
                            placed += 1;
                            s += len + 0.3;
                            continue;
                        }
                    }
                    s += 0.2;
                }
                if placed >= n {
                    break 'sides;
                }
            }
            if placed < n {
                p.services.issues.push(format!("storey {k} room {}: {} of {n} radiators found no free wall", l.number, n - placed));
            }
        }
        if rads.len() >= 2 {
            pipe(p, k, &rads);
        } else if let Some(r) = rads.first() {
            link(p, k, r, &PORTS);
        }
    }
    Ok(())
}

fn link(p: &mut GProject, k: usize, r: &Rad, ports: &[(&'static str, f64)]) {
    for (name, _) in ports {
        p.services.links.push(GSvcLink { storey: k, fixture: r.fixture, connector: name, sys: SvcSys::Heat });
    }
}

/// The radiator's connector `name` in plan with absolute z, and the way a pipe leaves it: along
/// the wall, away from the panel.
fn port(p: &GProject, k: usize, r: &Rad, name: &str, side: f64) -> Option<Terminal> {
    let f = &p.storeys[k].layout.fixtures[r.fixture];
    let sp = svc::svc_ports(f).into_iter().find(|q| q.name == name)?;
    let (c, s) = (f.rotation.cos(), f.rotation.sin());
    Some(fr::end((sp.at.0, sp.at.1, p.storeys[k].elevation + sp.at.2), (c * side, s * side, 0.0)))
}

fn dn_for(w: f64) -> u32 {
    DN_W.iter().find(|d| w <= d.1).map_or(40, |d| d.0)
}

/// The supply and return trees of one storey, from the first radiator to the others.
fn pipe(p: &mut GProject, k: usize, rads: &[Rad]) {
    let elev = p.storeys[k].elevation;
    let skip: Vec<usize> = rads.iter().map(|r| r.fixture).collect();
    let mut site: Site = fr::site(p, k, &skip);
    let r_pipe = PipeMaterial::Steel.by_dn(40).map_or(0.03, |s| s.od / 2.0);
    let mut reached = vec![true; rads.len()];
    for (name, side) in PORTS {
        let Some(src) = port(p, k, &rads[0], name, side) else { continue };
        let ends: Vec<(usize, Terminal)> = rads.iter().enumerate().skip(1).filter_map(|(i, r)| port(p, k, r, name, side).map(|t| (i, t))).collect();
        let targets: Vec<Terminal> = ends.iter().map(|e| e.1).collect();
        let rules = fr::rules(&site, r_pipe, elev + PIPE_Z);
        let tree = fr::route(&mut site, &rules, src, &targets);
        for &t in &tree.failed {
            reached[ends[t].0] = false;
            p.services.issues.push(format!("storey {k}: the {name} pipe does not reach a radiator"));
        }
        let loads: Vec<f64> = ends.iter().map(|e| rads[e.0].watts).collect();
        for (pts, w) in fr::pieces(&tree, &loads) {
            let dn = dn_for(w);
            let run = svc::pipe_run(SvcSys::Heat, k, PipeMaterial::Steel, dn, pts.clone());
            fr::keep(&mut site, &pts, fr::half(&run) + svc::gap());
            let mut sl = std::mem::take(&mut p.services.sleeves);
            fr::sleeves(p, k, &pts, fr::half(&run), &mut sl);
            p.services.sleeves = sl;
            p.services.heat.push(run);
        }
    }
    for (i, r) in rads.iter().enumerate() {
        if reached[i] {
            link(p, k, r, &PORTS);
        }
    }
}
