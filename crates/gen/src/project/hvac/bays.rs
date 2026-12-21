// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ventilation of a plan whose duct shafts stand already: the zones follow the shafts. Each
//! zone lies round one shaft and is cut where its risers still fit into that shaft, so a new
//! layout never needs a shaft of its own.

use super::*;
use ddc_geom::mep::duct_sizing::friction_round;

/// How often the cuts move after a zone found no sound design round its shaft.
const TRIES: usize = 12;

/// Largest flow a round riser of `d` metres carries within the friction and velocity limits.
fn riser_flow(dn: &Dn, d: f64) -> f64 {
    let area = PI * d * d / 4.0;
    let (mut lo, mut hi) = (0.0, dn.v_riser * 3600.0 * area);
    if friction_round(hi, d) <= dn.friction {
        return hi;
    }
    for _ in 0..40 {
        let q = (lo + hi) / 2.0;
        if friction_round(q, d) <= dn.friction { lo = q } else { hi = q }
    }
    lo
}

/// The supply and extract flows the riser pairs that fit into shaft `r` carry: per supply
/// riser the largest extract riser beside it.
fn bay_flows(dn: &Dn, r: Rect) -> Vec<[f64; 2]> {
    let most = units().iter().map(|u| u.cap).fold(0.0, f64::max).min(rule("services.hvac.zone_cap"));
    let mut sizes = vec![(0.0, 0.0)];
    for d in RISER_MM.iter().map(|&mm| f64::from(mm) / 1000.0).filter(|&d| d + 1e-9 >= dn.step) {
        sizes.push((d, riser_flow(dn, d).min(most)));
    }
    let (w, h) = (r.2 - r.0 - 2.0 * dn.shaft_clear, r.3 - r.1 - 2.0 * dn.shaft_clear);
    let fits = |a: f64, b: f64| {
        let gap = if a > 0.0 && b > 0.0 { dn.riser_gap } else { 0.0 };
        a + b + gap <= w + 1e-9 && a.max(b) <= h + 1e-9
    };
    sizes.iter().filter_map(|a| sizes.iter().rev().find(|b| fits(a.0, b.0)).map(|b| [a.1, b.1])).collect()
}

/// Share of the best riser pair of `flows` that `q` takes; above 1 no pair carries it.
fn taken_share(flows: &[[f64; 2]], q: [f64; 2]) -> f64 {
    let part = |q: f64, cap: f64| if q <= 0.0 { 0.0 } else if cap <= 0.0 { f64::INFINITY } else { q / cap };
    flows.iter().map(|c| part(q[0], c[0]).max(part(q[1], c[1]))).fold(f64::INFINITY, f64::min)
}

/// A place a zone may end at.
struct Cut {
    x: f64,
    /// Metres of rooms left on the smaller side of the cut, over all storeys.
    split: f64,
    /// Air of the rooms west of it, per storey.
    west: Vec<[f64; 2]>,
}

/// The cheapest zones up to a cut: idle shafts, then cost; and the shaft and cut they go on from.
type Step = Option<((usize, f64), Option<(usize, usize)>)>;

fn cheaper(a: (usize, f64), b: (usize, f64)) -> bool {
    a.0 < b.0 || (a.0 == b.0 && a.1 < b.1)
}

/// A zone: its shaft, its cuts and the share of the shaft's capacity it takes.
struct Zone {
    bay: usize,
    from: f64,
    to: f64,
    share: f64,
    air: f64,
}

struct Plan {
    /// The shafts from west to east.
    bays: Vec<Rect>,
    flows: Vec<Vec<[f64; 2]>>,
    /// Largest flow one corridor main carries.
    main: f64,
    /// Air of the rooms west of each shaft's middle, per storey.
    aside: Vec<Vec<[f64; 2]>>,
    cuts: Vec<Cut>,
}

impl Plan {
    fn new(spec: &ProjectSpec, p: &GProject, tags: super::super::RoomTags, bays: &[Rect]) -> Plan {
        let dn = Dn::read(residential(spec));
        let floors = served(spec, p, &Pass { tags, ..Pass::all() });
        let mut bays = bays.to_vec();
        bays.sort_by(|a, b| (a.0 + a.2).total_cmp(&(b.0 + b.2)));
        let rooms: Vec<Vec<(Rect, [f64; 2])>> =
            floors.iter().map(|f| f.as_ref().map_or(vec![], |f| f.rooms.iter().map(|r| (r.r, r.q)).collect())).collect();
        let centre = |r: &Rect| (r.0 + r.2) / 2.0;
        let mut mids: Vec<f64> = rooms.iter().flatten().map(|r| centre(&r.0)).collect();
        mids.sort_by(f64::total_cmp);
        let mut xs: Vec<f64> = rooms.iter().flatten().flat_map(|r| [r.0 .0, r.0 .2]).collect();
        xs.extend(mids.windows(2).map(|w| (w[0] + w[1]) / 2.0));
        xs.extend([f64::MIN, f64::MAX]);
        xs.sort_by(f64::total_cmp);
        xs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        let west = |x: f64| -> Vec<[f64; 2]> {
            rooms
                .iter()
                .map(|f| f.iter().filter(|r| centre(&r.0) < x).fold([0.0; 2], |a, r| [a[0] + r.1[0], a[1] + r.1[1]]))
                .collect()
        };
        let cuts = xs
            .into_iter()
            .map(|x| Cut {
                x,
                split: rooms.iter().flatten().filter(|r| r.0 .0 < x - 1e-6 && r.0 .2 > x + 1e-6).map(|r| (x - r.0 .0).min(r.0 .2 - x)).sum(),
                west: west(x),
            })
            .collect();
        let h_max = floors_h_max(p);
        let (mut lo, mut hi) = (0.0, rule("services.hvac.zone_cap"));
        for _ in 0..40 {
            let q = (lo + hi) / 2.0;
            if main_fits(&dn, q, h_max) { lo = q } else { hi = q }
        }
        Plan { flows: bays.iter().map(|r| bay_flows(&dn, *r)).collect(), aside: bays.iter().map(|r| west(centre(r))).collect(), bays, main: lo, cuts }
    }

    /// Air between two cuts, and the share of shaft `i` and of its mains it takes.
    fn load(&self, i: usize, a: usize, b: usize) -> (f64, [f64; 2]) {
        let (mut sum, mut most) = ([0.0f64; 2], 0.0f64);
        for ((w, e), mid) in self.cuts[a].west.iter().zip(&self.cuts[b].west).zip(&self.aside[i]) {
            for s in 0..2 {
                sum[s] += e[s] - w[s];
                // a storey past one main takes two, one to each side of the riser
                most = most.max((mid[s] - w[s]).max(e[s] - mid[s]));
            }
        }
        (taken_share(&self.flows[i], sum).max(taken_share(&[[self.main; 2]], [most; 2])), sum)
    }

    /// The zones that use the most shafts, then split the fewest rooms, while each takes at most
    /// `room[i]` of its shaft `i`. `None` when no cuts do.
    fn zones(&self, room: &[f64]) -> Option<Vec<Zone>> {
        let (n, last) = (self.bays.len(), self.cuts.len() - 1);
        // best[i][e]: the zones up to the one round shaft i that ends at cut e
        let mut best: Vec<Vec<Step>> = vec![vec![None; last + 1]; n];
        for i in 0..n {
            let r = self.bays[i];
            let mut starts = vec![((i, 0.0), 0, None)];
            for (j, row) in best.iter().enumerate().take(i) {
                starts.extend(row.iter().enumerate().filter_map(|(a, x)| x.map(|x| ((x.0 .0 + i - j - 1, x.0 .1), a, Some((j, a))))));
            }
            starts.retain(|s| s.1 < last && self.cuts[s.1].x <= r.0 + 1e-9);
            for e in (1..=last).filter(|&e| self.cuts[e].x >= r.2 - 1e-9) {
                for &(cost, a, from) in &starts {
                    let share = self.load(i, a, e).0;
                    if share > room[i] {
                        continue;
                    }
                    let c = (cost.0, cost.1 + share + self.cuts[e].split);
                    if best[i][e].is_none_or(|b| cheaper(c, b.0)) {
                        best[i][e] = Some((c, from));
                    }
                }
            }
        }
        let ends = (0..n).filter_map(|i| best[i][last].map(|b| ((b.0 .0 + n - 1 - i, b.0 .1), i)));
        let end = ends.reduce(|a, b| if cheaper(b.0, a.0) { b } else { a })?.1;
        let (mut out, mut at) = (vec![], Some((end, last)));
        while let Some((i, e)) = at {
            at = best[i][e].and_then(|b| b.1);
            let a = at.map_or(0, |p| p.1);
            let (share, q) = self.load(i, a, e);
            out.push(Zone { bay: i, from: self.cuts[a].x, to: self.cuts[e].x, share, air: q[0].max(q[1]) });
        }
        out.reverse();
        Some(out)
    }
}

/// The general system round the shafts `bays`: as [`zoned`] returns it. A zone without a sound
/// design leaves its shaft less room, and the cuts are laid again.
pub(super) fn zoned_in(
    spec: &ProjectSpec,
    p: &GProject,
    tags: super::super::RoomTags,
    bays: &[Rect],
) -> Result<Option<(GProject, f64)>, GenError> {
    let plan = Plan::new(spec, p, tags, bays);
    let demand: f64 = plan.cuts.last().map_or(0.0, |c| c.west.iter().map(|q| q[0] + q[1]).sum());
    if demand <= 0.0 {
        return Ok(Some((p.clone(), 0.0)));
    }
    let mut room = vec![1.0; plan.bays.len()];
    eprintln!("PROBE plan bays {:.2?} main {:.0} flows {:.0?} per storey {:.0?} aside {:.0?}", plan.bays, plan.main, plan.flows, plan.cuts.last().map(|c| c.west.clone()), plan.aside);
    let mut best: Option<(f64, GProject, f64)> = None;
    for _ in 0..TRIES {
        let Some(zones) = plan.zones(&room) else {
            eprintln!("PROBE no zones for {room:.2?}");
            break;
        };
        let (mut q, mut span, mut short, mut sound_all, mut whole) = (p.clone(), 0.0f64, 0.0, true, true);
        let mut net = 0;
        for z in zones.iter().filter(|z| z.air > 0.0) {
            let win = (zones.len() > 1).then_some((z.from, z.to));
            let pass = Pass { tags, net, plant_ix: q.hvac.plant.len(), win, bay: Some(plan.bays[z.bay]), ..Pass::all() };
            let mut why = vec![];
            let d = best_design(spec, &q, &pass, &mut why)?;
            eprintln!("PROBE zone bay {:.2?} {:.2}..{:.2} share {:.3} air {:.0} -> {}", plan.bays[z.bay], z.from.max(-1.0), z.to.min(999.0), z.share, z.air,
                match &d { None => format!("NONE {why:?}"), Some(d) => format!("sound {} placed {:?} {:?}", sound(d), d.placed, d.metrics) });
            let good = d.as_ref().is_some_and(sound);
            if !good {
                room[z.bay] = z.share * 0.98;
                sound_all = false;
            }
            let Some(d) = d else {
                whole = false;
                break;
            };
            let [s, e] = d.placed;
            short += ((s - e).abs() - rule("services.hvac.balance_max") * s.max(e)).max(0.0);
            span = span.max(d.span);
            place_design(&mut q, d)?;
            net += 1;
        }
        if !whole {
            continue;
        }
        if sound_all {
            return Ok(Some((q, span)));
        }
        let score = (demand - q.hvac.flow.0 - q.hvac.flow.1).max(0.0) + short;
        if best.as_ref().is_none_or(|b| score < b.0) {
            best = Some((score, q, span));
        }
    }
    Ok(best.map(|b| (b.1, b.2)))
}

/// Why the shafts `bays` do not serve the plan.
pub(super) fn too_small(spec: &ProjectSpec, p: &GProject, bays: &[Rect]) -> GenError {
    let plan = Plan::new(spec, p, super::super::RoomTags::default(), bays);
    let need = plan.cuts.last().map_or([0.0; 2], |c| c.west.iter().fold([0.0; 2], |a, q| [a[0] + q[0], a[1] + q[1]]));
    let most = plan.flows.iter().flat_map(|f| f.iter().map(|c| c[0].min(c[1])).reduce(f64::max)).sum::<f64>();
    GenError::Infeasible(format!(
        "the {} kept vent shafts do not serve the layout: it needs {:.0} m3/h of supply and {:.0} m3/h of extract, \
         their risers carry about {most:.0} m3/h of each and a corridor main {:.0} m3/h to one side of a shaft",
        bays.len(),
        need[0],
        need[1],
        plan.main
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dn() -> Dn {
        Dn::read(false)
    }

    /// The flow named for a riser is the largest its own sizing keeps at that size.
    #[test]
    fn a_riser_flow_is_the_edge_of_its_size() {
        let k = dn();
        for d in [0.2, 0.4, 0.63, 1.0] {
            let q = riser_flow(&k, d);
            assert!(riser_round(&k, q * 0.999) <= d + 1e-9, "{d}: {q}");
            assert!(riser_round(&k, q * 1.001) > d, "{d}: {q}");
        }
    }

    fn plan(bays: Vec<Rect>, rooms: &[(f64, f64, f64)]) -> Plan {
        let mut xs: Vec<f64> = rooms.iter().flat_map(|r| [r.0, r.1]).chain([f64::MIN, f64::MAX]).collect();
        xs.sort_by(f64::total_cmp);
        xs.dedup();
        let west = |x: f64| rooms.iter().filter(|r| (r.0 + r.1) / 2.0 < x).map(|r| r.2).sum::<f64>();
        let cuts = xs.into_iter().map(|x| Cut { x, split: 0.0, west: vec![[west(x); 2]] }).collect();
        let aside = bays.iter().map(|b| vec![[west((b.0 + b.2) / 2.0); 2]]).collect();
        Plan { flows: bays.iter().map(|r| bay_flows(&dn(), *r)).collect(), bays, main: f64::MAX, aside, cuts }
    }

    /// A small shaft beside a large one: equal halves overload the small one, the cut moves until
    /// both carry their zone; with more air than both carry there are no zones.
    #[test]
    fn the_cut_follows_what_each_shaft_carries() {
        let small = (1.0, 0.0, 1.0 + 2.0 * 0.4 + 0.35, 0.6);
        let large = (42.0, 0.0, 42.0 + 2.0 * 1.0 + 0.35, 1.2);
        let qs = riser_flow(&dn(), 0.4);
        let each = 0.75 * qs;
        let rooms: Vec<(f64, f64, f64)> = (0..8).map(|i| (6.0 * i as f64, 6.0 * (i + 1) as f64, each)).collect();
        assert!(each * 4.0 > qs, "equal halves overload the small shaft");
        let p = plan(vec![small, large], &rooms);
        match p.zones(&[1.0, 1.0]) {
            Some(z) => {
                assert_eq!(z.iter().map(|z| z.bay).collect::<Vec<_>>(), [0, 1], "both shafts are used");
                assert!(z.iter().all(|z| z.share <= 1.0));
                assert_eq!(z[0].to, 6.0);
                assert!((z.iter().map(|z| z.air).sum::<f64>() - each * 8.0).abs() < 1e-6, "every room is served");
            }
            None => panic!("no zones"),
        }
        let many: Vec<_> = rooms.iter().map(|r| (r.0, r.1, r.2 * 2.0)).collect();
        assert!(plan(vec![small, large], &many).zones(&[1.0, 1.0]).is_none());
    }
}
