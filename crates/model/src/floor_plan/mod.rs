// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Floor plans from a brief: rooms with areas and links on any outline, straight, angled or bent.
//!
//! The outline is cut into wings, every wing gets a corridor with a row of rooms on each side, stairs
//! and lift stand on the same spot on every storey, and the rooms are ordered so that areas, daylight,
//! neighbours and wet stacks come out right. Each plan is measured as drawn. Deterministic.

mod arrange;
mod brief;
mod finish;
mod fm;
mod geo;
mod shape;
#[cfg(test)]
mod tests;

use serde_json::{json, Value as J};

use arrange::{best_of, configs, rearrange, Ask, Cfg, Effort, FLAT, SPARE};
use brief::Req;
use geo::{area, dist, dot, mid, middle, on_seg, sub, P};
use shape::{framed, outline_of};

pub use brief::{Blind, Brief, BriefRoom, On, MOST_ROOMS, MOST_STOREYS, TOLERANCE};
pub use finish::{measure, Door, Drawn, Numbers, Room, Stair, Storey};

/// A measured plan and what it takes to correct it.
#[derive(Clone, Debug)]
pub struct Plan {
    pub brief: Brief,
    pub drawn: Drawn,
    pub numbers: Numbers,
    cfg: Cfg,
}

/// A corrected plan and what the correction touched.
#[derive(Clone, Debug)]
pub struct Revised {
    pub plan: Plan,
    /// Rooms that stand somewhere else now, new ones included.
    pub moved: Vec<String>,
    /// Rooms in place with another size.
    pub resized: Vec<String>,
    pub kept: usize,
    /// Rooms whose size asked for could not be met, with what came out and why.
    pub missed: Vec<String>,
}

fn gross_of(b: &Brief) -> f64 {
    let o = outline_of(&b.ring());
    o.arc.as_ref().map_or_else(|| area(&o.ring).abs(), |a| a.len * a.depth)
}

/// Building shapes worth trying for a brief with an outline, best fit first.
fn shapes(b: &Brief, storeys: &[Vec<Req>], stop: &dyn Fn() -> bool) -> Vec<Cfg> {
    with_ask(b, storeys, |ask| configs(ask, None, stop))
}

fn with_ask<T>(b: &Brief, storeys: &[Vec<Req>], f: impl FnOnce(&Ask) -> T) -> T {
    let mark = |e: usize| {
        let seen = |x: &Blind| if x.storeys.is_empty() { 2.0 } else { x.storeys.iter().map(|k| 4.0 + *k as f64).sum::<f64>() };
        f64::from(b.front == Some(e)) + b.blind.iter().filter(|x| x.edge == e).map(seen).sum::<f64>()
    };
    let out = framed(&b.ring(), &mark);
    let blind: Vec<Vec<usize>> =
        (0..storeys.len()).map(|k| b.blind.iter().filter(|x| x.storeys.is_empty() || x.storeys.contains(&k)).map(|x| x.edge).collect()).collect();
    let ask = Ask {
        out: &out,
        blind: &blind,
        storeys,
        corridor: b.corridor_width(),
        storey_h: b.height(),
        tol: b.tol(),
        grid: b.grid,
        stairs: b.stairs,
        lift: b.lift,
        home: b.home(),
        front: b.front,
        door: None,
    };
    f(&ask)
}

/// A bar long enough for the fullest storey, of a depth daylight reaches.
fn bar(b: &Brief, storeys: &[Vec<Req>], stop: &dyn Fn() -> bool) -> Vec<Vec<f64>> {
    let most = storeys.iter().map(|s| s.iter().map(|r| r.area).sum::<f64>()).fold(0.0, f64::max);
    let c = b.corridor_width();
    let depth = if b.home() { (most * 1.2 / 1.3).sqrt().clamp(6.0, 9.0) } else { (most * 1.25 / 1.6).sqrt().clamp(7.5, 12.0 + c) };
    let d = (depth * 10.0).round() / 10.0;
    let ring = |l: f64| {
        let r = (l * 10.0).ceil() / 10.0;
        vec![vec![0.0, 0.0], vec![r, 0.0], vec![r, d], vec![0.0, d]]
    };
    let mut l = most * 1.1 / d;
    for _ in 0..20 {
        let t = Brief { outline: ring(l), front: None, blind: vec![], ..b.clone() };
        if stop() || shapes(&t, storeys, stop).iter().any(|c| c.lack <= 0.0) {
            break;
        }
        l = (l * 1.05).max(l + 0.5);
    }
    ring(l)
}

/// What does not fit and by how much.
fn refusal(all: &[Cfg], b: &Brief) -> String {
    let Some(c) = all.iter().min_by(|x, y| x.lack.total_cmp(&y.lack)) else {
        return format!(
            "no plan: no {:.1} m corridor with a row of rooms 2.4 m deep or more and the stairs fits this outline of {:.0} m2; \
             give a wider outline, a narrower corridor or fewer stairs",
            b.corridor_width(),
            gross_of(b)
        );
    };
    let t = b.tol();
    let over = |k: usize| -c.slack[k] - c.need[k] * t;
    let k = (0..c.slack.len()).max_by(|x, y| over(*x).total_cmp(&over(*y))).unwrap_or(0);
    format!(
        "no plan: storey {k} asks {:.0} m2 of rooms, corridor, stairs and lift leave {:.0} m2 of {:.0} m2; \
         {:.0} m2 too much even with every room {:.0} % smaller. Take rooms off this storey, enlarge the outline or raise tolerance",
        c.need[k],
        (c.need[k] + c.slack[k]).max(0.0),
        gross_of(b),
        over(k).ceil(),
        t * 100.0
    )
}

/// The plan when it can be built as drawn, else what is wrong with it.
fn sound(p: Plan) -> Result<Plan, String> {
    let o = outline_of(&p.brief.ring());
    let gross = o.arc.is_none().then(|| area(&o.ring).abs());
    let bad: Vec<String> = p.drawn.storeys.iter().enumerate().flat_map(|(k, s)| finish::faults(s, gross).into_iter().map(move |f| format!("storey {k}: {f}"))).collect();
    if bad.is_empty() {
        return Ok(p);
    }
    #[cfg(test)]
    tests::rejected(&p, &bad);
    Err(bad.join("; "))
}

fn plan_of(cfg: Cfg, b: &Brief) -> Plan {
    let drawn = finish::finish(&cfg, b.front, b.columns.unwrap_or(!b.home()));
    let mut numbers = measure(&drawn.storeys, gross_of(b), b.tol());
    for (k, s) in drawn.storeys.iter().enumerate() {
        numbers.flaws.extend(s.bare.iter().map(|n| (k, n.clone(), "its rooms found no layout inside it".into())));
    }
    Plan { brief: b.clone(), drawn, numbers, cfg }
}

/// Up to `most` plans of different shape, the soundest first, or what does not fit.
pub fn propose(brief: &Brief, most: usize, stop: &dyn Fn() -> bool) -> Result<Vec<Plan>, String> {
    let storeys = brief.expand()?;
    let mut b = brief.clone();
    if b.outline.is_empty() {
        b.outline = bar(&b, &storeys, stop);
    }
    b.storeys = Some(storeys.len());
    let all = shapes(&b, &storeys, stop);
    if stop() {
        return Err("stopped".into());
    }
    if !all.iter().any(|c| c.lack <= 0.0) {
        return Err(refusal(&all, &b));
    }
    let most = most.clamp(1, 3);
    let e = Effort { picks: 36, first: 900, last: 8000, seeds: 3, keep: most + 3 };
    let (mut plans, mut why) = (vec![], String::new());
    // when no plan of the best candidates can be built, more of them in less detail
    for e in [e, Effort { picks: 72, first: 400, last: 2000, seeds: 1, keep: 24 }] {
        let found = with_ask(&b, &storeys, |ask| best_of(all.clone(), ask, b.grid.is_some(), &e, stop));
        if stop() {
            return Err("stopped".into());
        }
        for c in found {
            let cost = c.cost;
            match sound(plan_of(c, &b)) {
                Ok(p) => plans.push((cost * 0.4 + p.numbers.weight() + 40.0 * p.numbers.corridor, p)),
                Err(e) => why = e,
            }
        }
        if !plans.is_empty() {
            break;
        }
    }
    if plans.is_empty() {
        return Err(format!("no plan: the rooms fit by area, but no arrangement of them can be built ({why}); change the outline or the areas a little"));
    }
    plans.sort_by(|x, y| x.0.total_cmp(&y.0));
    Ok(plans.into_iter().map(|x| x.1).take(most).collect())
}

/// `base` with the rooms of `brief`: the same corridor, stairs and, as far as it goes, the same places.
pub fn revise(base: &Plan, brief: &Brief) -> Result<Revised, String> {
    let mut storeys = brief.expand()?;
    for (rs, was) in storeys.iter_mut().zip(&base.cfg.rooms) {
        for r in rs {
            r.firm = was.iter().find(|w| w.name == r.name).is_none_or(|w| w.firm || (w.area - r.area).abs() > 1e-6);
        }
    }
    let mut b = brief.clone();
    b.outline.clone_from(&base.brief.outline);
    b.storeys = base.brief.storeys;
    let mut old = base.cfg.clone();
    old.tol = b.tol();
    let Some(cfg) = rearrange(&old, &storeys, 5000) else {
        return Err("the number of storeys changed: propose the plan again without base".into());
    };
    if cfg.lack > 0.0 {
        return Err(format!("{}. The rest was to stay in place; without base the plan is made anew", refusal(&[cfg], &b)));
    }
    let plan = sound(plan_of(cfg, &b)).map_err(|e| format!("no plan with the rest in place ({e}); without base the plan is made anew"))?;
    let (mut moved, mut resized, mut kept) = (vec![], vec![], 0);
    for (k, s) in plan.drawn.storeys.iter().enumerate() {
        for r in s.rooms.iter().skip(1).filter(|r| r.ask.is_some()) {
            let was = base.drawn.storeys.get(k).and_then(|s| s.rooms.iter().find(|x| x.name == r.name));
            let name = if plan.drawn.storeys.len() > 1 { format!("{} (storey {k})", r.name) } else { r.name.clone() };
            match was {
                Some(w) if dist(middle(&w.poly), middle(&r.poly)) > 0.4 * r.area().sqrt() + 0.3 => moved.push(name),
                Some(w) if (w.area() / r.area() - 1.0).abs() > 0.01 => resized.push(name),
                Some(_) => kept += 1,
                None => moved.push(name),
            }
        }
    }
    let mut missed = vec![];
    for (k, (rs, s)) in storeys.iter().zip(&plan.drawn.storeys).enumerate() {
        for q in rs.iter().filter(|q| q.firm) {
            let Some(r) = s.rooms.iter().find(|r| r.name == q.name) else { continue };
            let got = r.area();
            if (got / q.area - 1.0).abs() > 0.03 {
                let across = plan.cfg.across[k].iter().any(|x| plan.cfg.rooms[k][x.r].name == q.name);
                let why = if across {
                    "it fills the end of a wing up to the stairs or a passage, which stay in place".to_string()
                } else {
                    format!("the other rooms of its row are at their tolerance of {:.0} %", b.tol() * 100.0)
                };
                missed.push(format!("{}: {got:.1} m2 instead of {:.1}: {why}; change them too, raise tolerance, or plan without base", q.name, q.area));
            }
        }
    }
    Ok(Revised { plan, moved, resized, kept, missed })
}

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl Plan {
    /// The numbers of the plan as drawn; `rooms`: with the area of every room.
    pub fn report(&self, rooms: bool) -> J {
        let n = &self.numbers;
        let mut v = json!({
            "storeys": self.drawn.storeys.len(),
            "floor_m2": r1(n.gross),
            "corridor_pct": r1(n.corridor * 100.0),
            "area_error_pct": { "mean": r1(n.err * 100.0), "worst": r1(n.worst * 100.0) },
            "rooms": n.rooms,
            "off_tolerance": n.off,
            "unreachable": n.unreachable,
            "through_another_room": n.through,
            "without_daylight": n.dark,
            "wet_not_stacked": n.unstacked,
            "door_clashes": n.clash,
            "stairs": self.drawn.stairs.len(),
            "lift": self.drawn.lift.is_some(),
        });
        if n.spare >= 1.0 {
            v["spare_m2"] = json!(r1(n.spare));
        }
        if !n.flaws.is_empty() {
            let mut f: Vec<String> = n.flaws.iter().take(12).map(|f| format!("storey {} {}: {}", f.0, f.1, f.2)).collect();
            if n.flaws.len() > 12 {
                f.push(format!("{} more", n.flaws.len() - 12));
            }
            v["flaws"] = json!(f);
        }
        if rooms {
            let mut last = String::new();
            let mut lines = vec![];
            for (k, s) in self.drawn.storeys.iter().enumerate() {
                let t = s.rooms.iter().map(|r| format!("{} {:.1}", r.name, r.area())).collect::<Vec<_>>().join(", ");
                lines.push(format!("storey {k}: {}", if t == last { "as below" } else { t.as_str() }));
                last = t;
            }
            v["areas_m2"] = json!(lines);
        }
        v
    }

    /// The plan as a scene: levels, rooms with doors and windows, slabs, roof, stairs, shaft, frame.
    /// `existing`: levels of the model, a storey at the height of one takes its name.
    pub fn scene(&self, existing: &[(String, f64)], grids: &[String]) -> J {
        let b = &self.brief;
        let h = b.height();
        let n = self.drawn.storeys.len();
        let mut names: Vec<String> = vec![];
        let mut levels = vec![];
        for k in 0..n {
            let z = (h * k as f64 * 1e4).round() / 1e4;
            let mut l = match existing.iter().find(|e| (e.1 - z).abs() < 1e-3) {
                Some(e) => json!({ "name": e.0 }),
                None => {
                    let base = b.levels.get(k).cloned().unwrap_or_else(|| if k == 0 { "Ground floor".into() } else { format!("Floor {k}") });
                    let mut name = base.clone();
                    let mut i = 2;
                    while existing.iter().any(|e| e.0 == name) || names.contains(&name) {
                        name = format!("{base} ({i})");
                        i += 1;
                    }
                    json!({ "name": name, "elevation": z })
                }
            };
            l["height"] = json!(h);
            if k + 1 < n {
                let s: Vec<J> = self.drawn.stairs.iter().map(|s| json!({ "at": s.foot, "dir": s.dir, "left": s.left, "width": s.width })).collect();
                l["stairs"] = J::from(s);
            }
            names.push(l["name"].as_str().unwrap_or_default().to_string());
            levels.push(l);
        }
        let out = outline_of(&b.ring());
        let foot: Vec<P> = if out.arc.is_some() { self.footprint() } else { out.ring };
        let (mut rooms, mut slabs, mut columns) = (vec![], vec![], vec![]);
        for (k, s) in self.drawn.storeys.iter().enumerate() {
            for (i, r) in s.rooms.iter().enumerate() {
                let mut doors = vec![];
                for d in s.doors.iter().filter(|d| d.room == i) {
                    if let Some(mut v) = on_edge(&r.poly, d.at, d.w) {
                        v["swing"] = "in".into();
                        doors.push(v);
                    }
                }
                let small = matches!(r.kind.as_str(), "wc" | "bath" | "storage");
                let (height, sill) = if small { (0.6, 1.5) } else { (1.4, 0.9) };
                let mut windows = vec![];
                for w in &r.wins {
                    if let Some(mut v) = on_edge(&r.poly, mid(w.0, w.1), dist(w.0, w.1)) {
                        v["height"] = json!(height);
                        v["sill"] = json!(sill);
                        windows.push(v);
                    }
                }
                let mut v = json!({ "level": names[k], "name": r.name, "polygon": r.poly, "doors": doors, "windows": windows });
                match r.kind.as_str() {
                    SPARE | "room" => {}
                    FLAT => v["use"] = "living".into(),
                    u => v["use"] = u.into(),
                }
                rooms.push(v);
            }
            slabs.push(json!({ "level": names[k], "polygon": foot }));
            columns.extend(s.columns.iter().map(|q| json!({ "level": names[k], "at": q })));
        }
        let kind = b.roof.clone().unwrap_or_else(|| match foot.len() {
            4 if b.home() => "gable".into(),
            3..=8 if b.home() => "hip".into(),
            _ => "flat".into(),
        });
        let over = if kind == "flat" { 0.0 } else { 0.5 };
        let mut v = json!({
            "levels": levels,
            "rooms": rooms,
            "slabs": slabs,
            "roofs": [{ "level": names[n - 1], "polygon": foot, "kind": kind, "overhang": over }],
        });
        if !columns.is_empty() {
            v["structure"] = json!({ "columns": columns });
            let free = (1..).map(|i: usize| i.to_string()).filter(|n| !grids.contains(n));
            let lines: Vec<J> = self
                .drawn
                .grid
                .iter()
                .zip(free)
                .map(|((p, q), name)| {
                    let u = geo::unit(sub(*q, *p));
                    json!({ "name": name, "a": geo::add(*p, u, -1.5), "b": geo::add(*q, u, 1.5) })
                })
                .collect();
            v["grids"] = J::from(lines);
        }
        if let (Some(r), true) = (&self.drawn.lift, n > 1) {
            v["shafts"] = json!([{ "level": names[0], "top_level": names[n - 1], "polygon": r }]);
        }
        v
    }

    /// The outline a bent building is drawn with: the outer facets of its rooms.
    fn footprint(&self) -> Vec<P> {
        let all: Vec<Vec<P>> = self.drawn.storeys[0].rooms.iter().map(|r| r.poly.clone()).collect();
        geo::weld(&all, false).into_iter().next().unwrap_or_default()
    }
}

/// The edge of an outline an opening of width `w` around `at` lies on, with its offset.
fn on_edge(poly: &[P], at: P, w: f64) -> Option<J> {
    (0..poly.len()).find_map(|i| {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let l = dist(a, b);
        let x = dot(sub(at, a), geo::unit(sub(b, a)));
        (l >= w && x >= w / 2.0 - 1e-6 && x <= l - w / 2.0 + 1e-6 && on_seg(at, a, b, 1e-3)).then(|| json!({ "edge": i, "offset": x, "width": w }))
    })
}
