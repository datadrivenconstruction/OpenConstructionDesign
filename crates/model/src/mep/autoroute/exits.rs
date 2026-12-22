// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Whether the runs of a piece find their way up from a place before it stands there: its own
//! connectors, the size and the gap its runs will have, and what the planner never crosses.

use super::*;
use ddc_geom::component::{Family, Port};

/// The run that leaves one connector of a family type, in the coordinates of the family.
#[derive(Clone, Debug)]
pub struct Exit {
    pub system: SystemKind,
    pub at: V3,
    /// Unit vector out of the connector.
    pub dir: V3,
    /// Half the run with its insulation, and the gap kept to everything, m.
    pub clearance: f64,
    /// Straight at the connector before the run turns, m.
    pub straight: f64,
    /// Shortest straight between two turns, m.
    pub leg: f64,
}

/// Where a piece would stand: its origin and its own x and y directions in plan.
#[derive(Clone, Copy, Debug)]
pub struct Stand {
    pub at: (f64, f64, f64),
    pub x: (f64, f64),
    pub y: (f64, f64),
}

impl Stand {
    fn world(&self, p: V3) -> V3 {
        v3(self.at.0, self.at.1, self.at.2) + self.turned(p)
    }
    fn turned(&self, p: V3) -> V3 {
        v3(p.x * self.x.0 + p.y * self.y.0, p.x * self.x.1 + p.y * self.y.1, p.z)
    }
}

/// What no run passes: doors, windows, columns, beams, equipment, stairs.
#[derive(Clone, Debug, Default)]
pub struct Blocks(Vec<Obstacle>);

impl Blocks {
    /// The run gets from its connector up to `top`: straight up, or first aside along the wall
    /// where it is high enough over `floor` to lie level. `inside`: a plan point is still in the
    /// room.
    pub fn way_up(&self, e: &Exit, s: &Stand, (floor, top): (f64, f64), inside: &dyn Fn((f64, f64)) -> bool) -> bool {
        const STEP: f64 = 0.1;
        let c = e.clearance;
        let clear = |a: V3, b: V3| !self.0.iter().any(|o| o.hit(a, b, c));
        let at = s.world(e.at);
        let turn = at + s.turned(e.dir) * e.straight;
        // up to the height of the mains, and there a straight to turn onto them
        let up = |p: V3| {
            let z = top.max(p.z);
            let q = v3(p.x, p.y, z);
            clear(p, q) && [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)].iter().any(|d| clear(q, q + v3(d.0, d.1, 0.0) * e.leg))
        };
        if !clear(at, turn) {
            return false;
        }
        if up(turn) {
            return true;
        }
        if turn.z - c < floor - 1e-6 {
            return false;
        }
        [1.0, -1.0].into_iter().any(|side| {
            let aside = v3(s.x.0 * side, s.x.1 * side, 0.0);
            let mut k = e.leg.max(STEP);
            loop {
                let p = turn + aside * k;
                // the piece itself stands in the room, its run may lie in the wall beside it
                let foot = (s.at.0 + aside.x * k + s.y.0 * 0.1, s.at.1 + aside.y * k + s.y.1 * 0.1);
                let foot_back = (foot.0 - s.y.0 * 0.2, foot.1 - s.y.1 * 0.2);
                if !(inside(foot) || inside(foot_back)) || !clear(turn, p) {
                    return false;
                }
                if up(p) {
                    return true;
                }
                k += STEP;
            }
        })
    }
}

impl Model {
    /// The doors, windows, columns, beams, equipment and stairs of the building as the planner keeps clear of them.
    pub fn mep_blocks(&self) -> Result<Blocks, Error> {
        let site = self.read_site()?;
        let mut all = site.obstacles;
        all.retain(|o| o.pass == Pass::Block);
        all.extend(site.bodies.into_iter().map(|b| b.1));
        Ok(Blocks(all))
    }

    /// Half the main of a system for `flow`, in the unit of the system, with its insulation, m:
    /// the place its riser needs on every storey it passes.
    pub fn mep_run_half(&self, system: SystemKind, flow: f64) -> Result<f64, Error> {
        let mut req = NetReq::new("", system, 0, RouteFrom::Riser { x: 0.0, y: 0.0 });
        req.pipe_ins = self.mep_profile()?.insulation(system);
        Ok(half(&size_for(&req, Load { flow, peak: flow, port: 0.0, count: 1, cables: 0.0 })?.0))
    }

    /// The runs that leave the connectors of a family type: the model's own family of that name,
    /// else the library's; each as wide as `flow` asks, in the unit of its system, and never less
    /// than its connector. Drains are left out: they go down.
    pub fn mep_exits(&self, family: &str, ty: &str, flow: f64) -> Result<Vec<Exit>, Error> {
        let (fam, vals) = match self.family_id(family)? {
            Some(id) => {
                let t = self.comp_type_id(id, ty)?;
                let t = t.ok_or_else(|| Error::Invalid(format!("no type {ty} of {family}")))?;
                (self.family(id)?, self.comp_type_values(t)?)
            }
            None => {
                let head = format!("family {family}");
                let src = crate::components::library_sources()
                    .into_iter()
                    .find(|s| s.lines().any(|l| l.trim() == head))
                    .ok_or_else(|| Error::Invalid(format!("no library family {family}")))?;
                let f = Family::parse(src).map_err(|e| Error::Invalid(format!("{family}: {e}")))?;
                let t = f.types.iter().find(|t| t.name == ty).map(|t| t.values.clone());
                let t = t.ok_or_else(|| Error::Invalid(format!("no type {ty} of {family}")))?;
                (f, t)
            }
        };
        let bad = |e: ddc_geom::component::FamilyError| Error::Invalid(format!("{family}: {e}"));
        let ports = fam.ports(&fam.resolve(&vals, &[]).map_err(bad)?).map_err(bad)?;
        let profile = self.mep_profile()?;
        let exit = |p: &Port| -> Option<Result<Exit, Error>> {
            let system = p.system.filter(|k| *k != SystemKind::Sanitary)?;
            let mut req = NetReq::new("", system, 0, RouteFrom::Riser { x: 0.0, y: 0.0 });
            req.pipe_ins = profile.insulation(system);
            let sec = match size_for(&req, Load { flow, peak: flow, port: p.size, count: 1, cables: 0.0 }) {
                Ok(s) => s,
                Err(e) => return Some(Err(e)),
            };
            let run = spec_of(0, sec, &[]);
            let bend = run.radius(false).max(run.radius(true));
            Some(Ok(Exit {
                system,
                at: p.at,
                dir: p.dir.normalized(),
                clearance: half(&sec.0) + GAP,
                // as the planner's own escape from a connector
                straight: bend * 1.05,
                leg: run.min_leg().max(0.2).max(2.0 * bend),
            }))
        };
        ports.iter().filter_map(exit).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALL_Y: f64 = 0.1;

    /// A wall along x with one opening from 4 to 6 m, `sill` over the floor and 1.5 m high.
    fn blocks(sill: f64) -> Blocks {
        let ring = clash::wall_footprint(v2(4.0, 0.0), v2(6.0, 0.0), 0.6, 0.0);
        Blocks(vec![Obstacle { ring, z0: sill, z1: sill + 1.5, pass: Pass::Block, tag: 1 }])
    }
    fn at(x: f64, z: f64) -> Stand {
        Stand { at: (x, WALL_Y, z), x: (1.0, 0.0), y: (0.0, 1.0) }
    }
    fn room(p: (f64, f64)) -> bool {
        (0.0..10.0).contains(&p.0) && (0.1..5.0).contains(&p.1)
    }
    fn ways(b: &Blocks, e: &[Exit], s: Stand) -> Vec<bool> {
        e.iter().map(|e| b.way_up(e, &s, (0.0, 2.6), &room)).collect()
    }

    /// The exits of a type stand where the connectors of a placed piece do, on either side of a
    /// wall drawn in either direction.
    #[test]
    fn exits_are_the_connectors_of_the_placed_piece() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let before = m.mep_exits("Radiator", "1000x500", 0.0).unwrap();
        let f = m.load_library_family("Radiator").unwrap();
        let ctype = m.comp_type_id(f, "1000x500").unwrap().unwrap();
        let wall_type = m.add_wall_type("W", &[crate::LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let w = crate::WallSpec { a: (3.1, 0.0), b: (3.1, 4.0), level: l, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let mut s = crate::CompSpec::at(l, ctype, 2.0, 0.1);
        s.host = crate::CompHost::Wall(m.add_wall(&w).unwrap());
        let id = m.add_component(&s).unwrap();
        let ports = m.component_ports(Some(id)).unwrap();
        let stand = Stand { at: (3.0, 2.0, 0.0), x: (0.0, 1.0), y: (-1.0, 0.0) };
        let exits = m.mep_exits("Radiator", "1000x500", 0.0).unwrap();
        assert_eq!((exits.len(), before.len()), (ports.len(), ports.len()));
        for ((e, b), p) in exits.iter().zip(&before).zip(&ports) {
            let (w, d) = (stand.world(e.at), stand.turned(e.dir));
            assert!((w - v3(p.at.0, p.at.1, p.at.2)).len() < 1e-6, "{w:?} {p:?}");
            assert!((d - v3(p.dir.0, p.dir.1, p.dir.2)).len() < 1e-6, "{d:?} {p:?}");
            assert!((e.at - b.at).len() < 1e-9, "from the library as from the model");
            assert!(e.clearance > p.size / 2.0 + GAP - 1e-9 && e.clearance < p.size + 2.0 * GAP);
        }
    }

    /// What a piece carries sets the size of its run, not its connector alone.
    #[test]
    fn a_run_is_as_wide_as_its_flow() {
        let m = Model::open(":memory:").unwrap();
        let wide = |q: f64| m.mep_exits("Fire Water Entry", "DN100", q).unwrap()[0].clearance;
        assert!(wide(0.0) > 0.1 && wide(27.0) > wide(0.0) + 0.03, "{} {}", wide(0.0), wide(27.0));
        let half = m.mep_run_half(SystemKind::Sprinkler, 27.0).unwrap();
        assert!((half + GAP - wide(27.0)).abs() < 1e-9, "a riser keeps the place of its run: {half}");
        let cold = |q: f64| m.mep_run_half(SystemKind::ChilledWater, q).unwrap();
        assert!(cold(12.0) > cold(2.0) + 0.02, "{} {}", cold(12.0), cold(2.0));
    }

    /// A pipe before a window is before it on either side of the wall, however the wall is drawn.
    #[test]
    fn nothing_rises_before_a_window_on_either_side_of_its_wall() {
        for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (0.0, 0.0))] {
            let mut m = Model::open(":memory:").unwrap();
            let level = m.add_level("L1", 0.0).unwrap();
            let wall_type = m.add_wall_type("W", &[crate::LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
            let w = crate::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            let w = m.add_wall(&w).unwrap();
            m.add_opening(w, &OpeningSpec { along: 4.0, width: 2.0, sill: 0.9, height: 1.5, kind: "window".into() }).unwrap();
            let b = m.mep_blocks().unwrap();
            let e = m.mep_exits("Water Entry", "Metered", 0.0).unwrap();
            for side in [1.0, -1.0] {
                let at = |x: f64| Stand { at: (x, 0.1 * side, 0.9), x: (side, 0.0), y: (0.0, side) };
                let up = |x: f64| b.way_up(&e[0], &at(x), (0.0, 2.6), &|p| (0.0..10.0).contains(&p.0));
                assert!(!up(5.0) && up(3.0) && up(7.0), "side {side}");
            }
        }
    }

    /// The planner keeps the same gap before an opening on both faces of its wall, for a wall drawn
    /// either way and one whose body lies beside its line.
    #[test]
    fn an_opening_is_kept_clear_of_alike_on_both_faces() {
        for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (0.0, 0.0))] {
            for offset0 in [None, Some(0.2)] {
                let mut m = Model::open(":memory:").unwrap();
                let level = m.add_level("L1", 0.0).unwrap();
                let wall_type = m.add_wall_type("W", &[crate::LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
                let w = crate::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0 };
                let w = m.add_wall(&w).unwrap();
                m.add_opening(w, &OpeningSpec { along: 4.0, width: 2.0, sill: 0.9, height: 1.5, kind: "window".into() }).unwrap();
                let site = m.read_site().unwrap();
                let span = |pass: Pass| {
                    let o = site.obstacles.iter().find(|o| o.pass == pass).unwrap();
                    o.ring.iter().fold((f64::MAX, f64::MIN), |s, p| (s.0.min(p.y), s.1.max(p.y)))
                };
                let (wall, open) = (span(Pass::Wall), span(Pass::Block));
                let (below, above) = (wall.0 - open.0, open.1 - wall.1);
                assert!((below - 0.2).abs() < 1e-9 && (above - 0.2).abs() < 1e-9, "{a:?} {offset0:?}: {below} {above}");
            }
        }
    }

    /// Each connector asks for itself: the pipe nearer to the window is shut first, by exactly
    /// its own clearance.
    #[test]
    fn a_low_pipe_rises_only_past_the_edge_of_an_opening() {
        let m = Model::open(":memory:").unwrap();
        let e = m.mep_exits("Radiator", "1000x500", 0.0).unwrap();
        let b = blocks(0.9);
        let right = e.iter().map(|e| e.at.x).fold(f64::MIN, f64::max);
        let edge = 4.0 - right - e[0].clearance;
        assert_eq!(ways(&b, &e, at(edge - 0.01, 0.0)), [true, true]);
        assert_eq!(ways(&b, &e, at(edge + 0.01, 0.0)).iter().filter(|w| **w).count(), 1);
        assert_eq!(ways(&b, &e, at(5.0, 0.0)), [false, false], "under it, too low to go aside");
        assert_eq!(ways(&Blocks::default(), &e, at(5.0, 0.0)), [true, true], "no opening, no rule");
    }

    /// Under a sill a run high enough over the floor goes aside in the wall; behind glass from
    /// the floor up it cannot, and not past the end of the room either.
    #[test]
    fn a_run_goes_aside_under_a_sill() {
        let m = Model::open(":memory:").unwrap();
        let e = m.mep_exits("Socket Outlet", "Double", 0.0).unwrap();
        assert_eq!(ways(&blocks(0.9), &e, at(5.0, 0.3)), [true]);
        assert_eq!(ways(&blocks(0.0), &e, at(5.0, 0.3)), [false]);
        let short = |p: (f64, f64)| (4.2..5.8).contains(&p.0);
        assert!(!blocks(0.9).way_up(&e[0], &at(5.0, 0.3), (0.0, 2.6), &short));
    }

    /// Equipment against the other side of a thin wall shuts the way of a low pipe in it.
    #[test]
    fn no_pipe_rises_against_equipment_behind_the_wall() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let f = m.load_library_family("Fire Pump").unwrap();
        let ctype = m.comp_type_id(f, "Booster").unwrap().unwrap();
        m.add_component(&crate::CompSpec::at(l, ctype, 5.0, -0.31)).unwrap();
        let (b, e) = (m.mep_blocks().unwrap(), m.mep_exits("Radiator", "1000x500", 0.0).unwrap());
        assert_eq!(ways(&b, &e, at(5.0, 0.0)), [false, false]);
        assert_eq!(ways(&b, &e, at(8.0, 0.0)), [true, true]);
    }

    /// Under a low beam a run rises, but finds no straight to turn onto its main.
    #[test]
    fn a_run_needs_a_straight_where_it_meets_its_main() {
        let m = Model::open(":memory:").unwrap();
        let e = m.mep_exits("Water Entry", "Metered", 0.0).unwrap();
        let pit = |w: f64| {
            let side = |x0: f64, x1: f64, y0: f64, y1: f64| Obstacle::aabb(v3(x0, y0, 2.2), v3(x1, y1, 2.6), Pass::Block, 2);
            // a box of beams round the top of the run at (5, 0.18)
            let (h, y) = (w / 2.0, 0.18);
            let (x0, x1) = (5.0 - h - 0.3, 5.0 + h + 0.3);
            Blocks(vec![side(x0, 5.0 - h, y - h - 0.3, y + h + 0.3), side(5.0 + h, x1, y - h - 0.3, y + h + 0.3), side(x0, x1, y + h, y + h + 0.3), side(x0, x1, y - h - 0.3, y - h)])
        };
        // a room no wider than the run itself: it cannot go aside below the beams
        let ok = |b: &Blocks| b.way_up(&e[0], &at(5.0, 0.9), (0.0, 2.4), &|p| (4.9..5.1).contains(&p.0));
        assert!(!ok(&pit(0.3)) && e[0].leg > 0.15, "boxed in at the top");
        assert!(ok(&pit(2.0 * e[0].leg + 0.5)), "room to turn");
    }

    /// A connector that looks up asks the same question, of any system.
    #[test]
    fn a_connector_that_looks_up_needs_the_place_over_it() {
        let m = Model::open(":memory:").unwrap();
        for (f, t) in [("Water Entry", "Metered"), ("Distribution Board", "600x800")] {
            let e = m.mep_exits(f, t, 0.0).unwrap();
            assert!(!e.is_empty() && e.iter().all(|e| e.dir.z > 0.9), "{f} {e:?}");
            let b = blocks(0.9);
            assert!(ways(&b, &e, at(5.0, 0.9)).iter().all(|w| !w), "{f} before the window");
            assert!(ways(&b, &e, at(2.0, 0.9)).iter().all(|w| *w), "{f} beside it");
            assert!(ways(&b, &e, at(5.0, 2.5)).iter().all(|w| *w), "{f} over it");
        }
    }
}
