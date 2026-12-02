// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Appliances of a dwelling. The fit-out rules place them (the kitchen run takes the cooker,
//! dishwasher and fridge, the bath or kitchen the washing machine); here a dwelling whose
//! rooms left the washing machine out gets one where a free spot against a plain wall
//! remains, clear of the furniture, of the door swings and of the space in front of it.
//! Nothing a dwelling already has is added again.

use super::fit_rules::{Item, Placed, Rules};
use super::svc::{self, Room, Side, R};
use super::{GProject, PRole, ProjectSpec, RoomKind};
use crate::GFixture;

/// Families counted as the appliances of a dwelling.
pub(crate) const APPLIANCES: [&str; 4] =
    ["Cooker", "Dishwasher", "Washing Machine", "Refrigerator"];

const W: f64 = 0.6;
/// Kept free in front of an appliance to open and load it.
const FRONT: f64 = 0.6;

/// Where nothing may stand: fixtures on the floor and the swing of every door.
fn blocked(p: &GProject, k: usize, room: &Room) -> Vec<R> {
    let l = &p.storeys[k].layout;
    let mut out: Vec<R> = l
        .fixtures
        .iter()
        .filter(|f| {
            !matches!(
                f.family,
                "Supply Diffuser" | "Exhaust Grille" | "Ceiling Light"
            )
        })
        .filter_map(svc::footprint)
        .collect();
    for sd in &room.sides {
        for g in sd.gaps.iter().filter(|g| g.door) {
            let w = g.s1 - g.s0;
            out.push(svc::bbox(&[sd.at(g.s0, 0.0), sd.at(g.s1, w)]));
        }
    }
    out
}

/// The space kept in front of the fixtures of the storey.
fn fronts(p: &GProject, k: usize, rules: &Rules) -> Vec<R> {
    let band = |f: &GFixture| {
        rules
            .item_of(f)
            .and_then(|it| Placed::of(it, f).front_band(it))
    };
    p.storeys[k]
        .layout
        .fixtures
        .iter()
        .filter_map(band)
        .collect()
}

/// The stack a drained appliance joins, in the frame of the placed plan, and its limits.
struct Branch<'a> {
    stack: (f64, f64),
    item: &'a Item,
    fall: f64,
    max_drop: f64,
}

impl Branch<'_> {
    /// Length along the walls and drop of the branch from a body centre.
    fn run(&self, at: (f64, f64)) -> (f64, f64) {
        let l = (at.0 - self.stack.0).abs() + (at.1 - self.stack.1).abs();
        (l, l * self.fall)
    }

    fn over(&self, at: (f64, f64)) -> bool {
        let (l, drop) = self.run(at);
        l > self.item.drain.map_or(f64::INFINITY, |d| d.max_run) + svc::EPS
            || drop > self.max_drop + svc::EPS
    }
}

fn centre(r: &R) -> (f64, f64) {
    ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}

/// The appliance box at `s` along side `j` when it and the space in front of it are free and
/// the box is out of all `fronts`.
fn spot(room: &Room, j: usize, s: f64, taken: &[R], fronts: &[R]) -> Option<R> {
    let sd: &Side = &room.sides[j];
    if sd.half <= 0.0 || s < 0.0 || s + W > sd.len + svc::EPS || !sd.free(s, s + W, 0.0, 0.0, 0.9) {
        return None;
    }
    let body = svc::bbox(&[sd.at(s, 0.0), sd.at(s + W, W)]);
    let front = svc::bbox(&[sd.at(s, W), sd.at(s + W, W + FRONT)]);
    let inside = |r: &R| {
        r[0] >= room.clear[0] - svc::EPS
            && r[1] >= room.clear[1] - svc::EPS
            && r[2] <= room.clear[2] + svc::EPS
            && r[3] <= room.clear[3] + svc::EPS
    };
    let clear = |r: &R| !taken.iter().any(|t| svc::hit(t, r, -svc::EPS));
    let passable = !fronts.iter().any(|t| svc::hit(t, &body, -svc::EPS));
    (inside(&body) && inside(&front) && clear(&body) && clear(&front) && passable).then_some(body)
}

fn dist(a: &R, b: &R) -> f64 {
    let dx = (b[0] - a[2]).max(a[0] - b[2]).max(0.0);
    let dy = (b[1] - a[3]).max(a[1] - b[3]).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

/// Puts one appliance in the room, nearest to the `near` boxes when there are any; a spot whose
/// branch keeps the drain rules goes before one that does not.
fn put(
    room: &Room,
    fam: &'static str,
    near: &[R],
    taken: &mut Vec<R>,
    fronts: &[R],
    branch: Option<&Branch<'_>>,
) -> Option<GFixture> {
    let mut best: Option<(bool, f64, usize, f64, R)> = None;
    for j in 0..4 {
        let len = room.sides[j].len;
        let mut s = 0.0;
        while s + W <= len + svc::EPS {
            if let Some(b) = spot(room, j, s, taken, fronts) {
                let score = near
                    .iter()
                    .map(|n| dist(n, &b))
                    .fold(f64::INFINITY, f64::min);
                let score = if score.is_finite() { score } else { 0.0 };
                let over = branch.is_some_and(|d| d.over(centre(&b)));
                if best
                    .as_ref()
                    .is_none_or(|x| (x.0 && !over) || (x.0 == over && score < x.1 - svc::EPS))
                {
                    best = Some((over, score, j, s, b));
                }
            }
            s += 0.05;
        }
    }
    let (_, _, j, s, b) = best?;
    let sd = &room.sides[j];
    taken.push(b);
    let at = sd.at(s + W / 2.0, W / 2.0);
    Some(GFixture {
        scale: 1.0,
        min_clear: 0.0,
        family: fam,
        ty: "600",
        at,
        rotation: sd.back_rot(),
        wall: None,
        z: 0.0,
    })
}

fn fixtures_in(p: &GProject, k: usize, room: &Room, fam: &str) -> Vec<R> {
    p.storeys[k]
        .layout
        .fixtures
        .iter()
        .filter(|f| f.family == fam && svc::inside(f.at, &svc::grow(&room.clear, 0.02)))
        .filter_map(svc::footprint)
        .collect()
}

/// Gives every dwelling without a washing machine one, in a bath room, else the kitchen, and
/// records how many appliances the project has. Returns how many were added here.
pub(crate) fn appliances(spec: &ProjectSpec, p: &mut GProject) -> usize {
    let mut added = 0;
    let rules = super::fit_rules::rules_for(spec.furnish.as_ref())
        .ok()
        .filter(|_| spec.traits.residential);
    if let Some(rules) = &rules {
        let rooms: Vec<Vec<Room>> = p.storeys.iter().map(svc::rooms).collect();
        // dwellings that have one anywhere in the project, on any storey
        let mut washer: Vec<PRole> = vec![];
        for (k, rs) in rooms.iter().enumerate() {
            for room in rs {
                if !washer.contains(&room.owner)
                    && !fixtures_in(p, k, room, "Washing Machine").is_empty()
                {
                    washer.push(room.owner);
                }
            }
        }
        for kind in [RoomKind::Bath, RoomKind::Kitchen] {
            for (k, rs) in rooms.iter().enumerate() {
                let ours = |r: &&Room| {
                    super::furnish::dwelling_of(r.owner, spec.traits.one_household).is_some()
                };
                for room in rs.iter().filter(|r| r.kind == kind).filter(ours) {
                    if washer.contains(&room.owner) {
                        continue;
                    }
                    let mut taken = blocked(p, k, room);
                    let near = fixtures_in(
                        p,
                        k,
                        room,
                        if kind == RoomKind::Bath {
                            "Washbasin"
                        } else {
                            "Kitchen Counter"
                        },
                    );
                    let fronts = fronts(p, k, rules);
                    let item = rules
                        .item_ix("washer")
                        .map(|i| &rules.items[i])
                        .filter(|it| it.drain.is_some());
                    // the fit keeps the plan's frame, the fixtures are already at the origin
                    let o = spec.origin;
                    let fit = p.storeys[k].fit.iter().position(|f| f.room == room.idx);
                    let stack = fit.and_then(|i| p.storeys[k].fit[i].stack);
                    let branch = item.zip(stack).map(|(item, s)| Branch {
                        stack: (s.0 + o.0, s.1 + o.1),
                        item,
                        fall: rules.drainage.fall,
                        max_drop: rules.drainage.max_drop,
                    });
                    if let Some(f) = put(
                        room,
                        "Washing Machine",
                        &near,
                        &mut taken,
                        &fronts,
                        branch.as_ref(),
                    ) {
                        if let (Some(d), Some(i)) = (&branch, fit) {
                            let at = centre(&Placed::of(d.item, &f).body);
                            let (l, drop) = d.run(at);
                            let fit = &mut p.storeys[k].fit[i];
                            if d.over(at) {
                                fit.issues.push(format!(
                                    "{}: branch {l:.2} m, drop {drop:.3} m past the drain rules",
                                    d.item.id
                                ));
                            }
                            fit.drains.push((d.item.id.clone(), l, drop));
                        }
                        p.storeys[k].layout.fixtures.push(f);
                        washer.push(room.owner);
                        added += 1;
                    }
                }
            }
        }
    }
    let all = p
        .storeys
        .iter()
        .flat_map(|s| &s.layout.fixtures)
        .filter(|f| APPLIANCES.contains(&f.family))
        .count();
    p.metrics.push(("appliances", all as f64));
    added
}
