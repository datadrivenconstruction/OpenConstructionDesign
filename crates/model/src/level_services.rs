// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Runs of the services when a level moves. Their points are world elevations, so they are moved
//! here: a horizontal stretch goes with its storey or with the device it meets, a vertical leg
//! between two storeys gets longer or shorter.

use std::collections::BTreeMap;

use rusqlite::{params, Connection};

use crate::level_follow::{elevations, Elevations};
use crate::ops::Inv;
use crate::{Error, Model, LEVEL_STEP};

const SAME: f64 = 1e-3;
/// A run end this near a connector is on it, m.
const PORT_TOL: f64 = 5e-3;
/// Shortest vertical leg left of a cable, m.
const CABLE_LEG: f64 = 0.05;
/// What a run drops to within this depth under its own floor hangs on that floor, m.
const HANG: f64 = 0.5;

/// A device connector: its place and the level its device stands on.
pub(crate) struct PortAt {
    at: P,
    level: i64,
}

type P = (f64, f64, f64);

/// Connectors of the model as they stand; none when there are no runs to move.
pub(crate) fn ports(m: &Model) -> Result<Vec<PortAt>, Error> {
    let any: bool =
        m.db.query_row("SELECT EXISTS(SELECT 1 FROM mep_run) OR EXISTS(SELECT 1 FROM elec_cable)", [], |r| r.get(0))?;
    if !any {
        return Ok(vec![]);
    }
    let mut st = m.db.prepare("SELECT id, level FROM comp")?;
    let level: BTreeMap<i64, i64> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    // a family that does not build has no connectors, and is no reason to refuse the level
    let all = m
        .component_ports(None)
        .unwrap_or_else(|_| level.keys().flat_map(|c| m.component_ports(Some(*c)).unwrap_or_default()).collect());
    let mut out: Vec<PortAt> =
        all.iter().filter_map(|p| Some(PortAt { at: p.at, level: *level.get(&p.comp)? })).collect();
    out.sort_by(|a, b| a.at.0.total_cmp(&b.at.0));
    Ok(out)
}

/// A run or cable: its points in stretches that move as one, a vertical leg between two stretches.
struct Line {
    table: &'static str,
    id: i64,
    system: Option<i64>,
    level: i64,
    pts: Vec<P>,
    /// Stretch of each point.
    part: Vec<usize>,
    /// Shift of each stretch.
    dz: Vec<f64>,
    /// Stretches held by a device.
    held: Vec<bool>,
    /// Shortest leg its elbows and joints fit in.
    leg: f64,
}

impl Line {
    fn new(table: &'static str, id: i64, system: Option<i64>, level: i64, pts: Vec<P>, leg: f64) -> Line {
        let mut part = vec![0; pts.len()];
        for i in 1..pts.len() {
            let (a, b) = (pts[i - 1], pts[i]);
            let vertical = (a.0 - b.0).hypot(a.1 - b.1) <= SAME && (a.2 - b.2).abs() > SAME;
            part[i] = part[i - 1] + usize::from(vertical);
        }
        let n = part.last().map_or(0, |p| p + 1);
        Line { table, id, system, level, pts, part, dz: vec![0.0; n], held: vec![false; n], leg }
    }
    /// Lowest point of a stretch.
    fn low(&self, part: usize) -> f64 {
        self.pts.iter().zip(&self.part).filter(|x| *x.1 == part).map(|x| x.0 .2).fold(f64::INFINITY, f64::min)
    }
    /// The end point `end` (0 first, 1 last) when it is the free end of a vertical leg.
    fn leg_end(&self, end: usize) -> Option<usize> {
        let i = if end == 0 { 0 } else { self.pts.len() - 1 };
        let alone = self.part.iter().filter(|p| **p == self.part[i]).count() == 1;
        (alone && self.dz.len() > 1).then_some(i)
    }
    /// Every vertical leg keeps its way and enough length.
    fn fits(&self) -> bool {
        (1..self.pts.len()).filter(|&i| self.part[i] != self.part[i - 1]).all(|i| {
            let old = self.pts[i].2 - self.pts[i - 1].2;
            let new = old + self.dz[self.part[i]] - self.dz[self.part[i - 1]];
            old * new > 0.0 && new.abs() >= old.abs().min(self.leg) - 1e-9
        })
    }
}

/// Levels that carry something: a bare reference level is no storey.
fn storeys(db: &Connection, z: &Elevations) -> Result<Vec<(i64, f64)>, Error> {
    let sql = "SELECT level FROM wall UNION SELECT level FROM slab UNION SELECT level FROM room \
               UNION SELECT level FROM comp UNION SELECT level FROM mep_run ORDER BY 1";
    let mut st = db.prepare(sql)?;
    let ids: Vec<i64> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids.into_iter().filter_map(|l| Some((l, *z.get(&l)?))).collect())
}

fn lines(db: &Connection) -> Result<Vec<Line>, Error> {
    let mut out = vec![];
    let mut st = db.prepare("SELECT id FROM mep_run ORDER BY id")?;
    let ids: Vec<i64> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for id in ids {
        // a row that does not read is left to the checks
        let Ok(s) = crate::mep::read_run(db, id) else { continue };
        let leg = s.min_leg() + ddc_geom::mep::junction_leg(&s.section);
        out.push(Line::new("mep_run", id, Some(s.system), s.level, s.points, leg));
    }
    let mut st = db.prepare("SELECT id, level, points FROM elec_cable ORDER BY id")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
    for row in rows {
        let (id, level, text) = row?;
        if let Some(p) = crate::parse_points(&text) {
            out.push(Line::new("elec_cable", id, None, level, p, CABLE_LEG));
        }
    }
    out.retain(|l| l.pts.len() > 1);
    Ok(out)
}

/// Distance from `p` to the segment `a`-`b`.
fn off(p: P, a: P, b: P) -> f64 {
    let (d, q) = ((b.0 - a.0, b.1 - a.1, b.2 - a.2), (p.0 - a.0, p.1 - a.1, p.2 - a.2));
    let len2 = d.0 * d.0 + d.1 * d.1 + d.2 * d.2;
    let t = if len2 > 0.0 { ((q.0 * d.0 + q.1 * d.1 + q.2 * d.2) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (q.0 - d.0 * t).hypot(q.1 - d.1 * t).hypot(q.2 - d.2 * t)
}

/// Vertical ends take the shift of the run of their system they meet: (line, stretch, shift).
fn met(lines: &[Line], z: &Elevations) -> Vec<(usize, usize, f64)> {
    let mut ends: Vec<(P, usize, usize)> = vec![];
    for (k, l) in lines.iter().enumerate().filter(|x| x.1.system.is_some()) {
        for i in [0, 1].into_iter().filter_map(|e| l.leg_end(e)) {
            if !l.held[l.part[i]] {
                ends.push((l.pts[i], k, l.part[i]));
            }
        }
    }
    ends.sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
    let height = |k: usize| z.get(&lines[k].level).copied().unwrap_or(0.0);
    // (line, stretch) -> (a horizontal stretch or a device, elevation of its level, shift)
    let mut best: BTreeMap<(usize, usize), (bool, f64, f64)> = BTreeMap::new();
    let mut meet = |a: P, b: P, k: usize, part: usize, firm: bool| {
        let from = ends.partition_point(|e| e.0 .0 < a.0.min(b.0) - SAME);
        for &(p, i, own) in ends[from..].iter().take_while(|e| e.0 .0 <= a.0.max(b.0) + SAME) {
            if i == k || lines[i].system != lines[k].system || off(p, a, b) > SAME {
                continue;
            }
            // two vertical ends: the one of the upper level leads
            if !firm && (height(k), k) <= (height(i), i) {
                continue;
            }
            let new = (firm, height(k), lines[k].dz[part]);
            let e = best.entry((i, own)).or_insert(new);
            if (new.0, new.1) > (e.0, e.1) {
                *e = new;
            }
        }
    };
    for (k, l) in lines.iter().enumerate().filter(|x| x.1.system.is_some()) {
        for i in 1..l.pts.len() {
            if l.part[i] == l.part[i - 1] {
                meet(l.pts[i - 1], l.pts[i], k, l.part[i], true);
            }
        }
        for i in [0, 1].into_iter().filter_map(|e| l.leg_end(e)) {
            meet(l.pts[i], l.pts[i], k, l.part[i], l.held[l.part[i]]);
        }
    }
    best.into_iter().map(|((i, part), b)| (i, part, b.2)).collect()
}

/// Whether a level put from `z` to `to` moves: less than the rounding step is none.
pub(crate) fn moves(z: f64, to: f64) -> bool {
    (to - z).abs() >= LEVEL_STEP
}

/// Moves runs and cables with the levels changed since `before`. `ports` are where the connectors
/// stood then. Levels changed together are followed once, after the last of them.
pub(crate) fn follow(db: &Connection, before: &Elevations, ports: &[PortAt], mut inv: Inv) -> Result<Inv, Error> {
    let after = elevations(db)?;
    let moved: BTreeMap<i64, f64> = before.iter().filter_map(|(l, z)| Some((*l, after.get(l)? - z))).collect();
    if !moved.values().any(|d| moves(0.0, *d)) {
        return Ok(inv);
    }
    let shift = |l: i64| moved.get(&l).copied().unwrap_or(0.0);
    let storeys = storeys(db, before)?;
    let mut all = lines(db)?;
    for l in &mut all {
        let own = before.get(&l.level).copied().unwrap_or(0.0);
        let bottom = l.pts.iter().map(|p| p.2).fold(f64::INFINITY, f64::min);
        let top = l.pts.iter().map(|p| p.2).fold(f64::NEG_INFINITY, f64::max);
        for part in 0..l.dz.len() {
            let low = l.low(part);
            // another storey carries what the run rises onto, or drops to well under its own floor
            let down = top >= own - SAME && low < own - HANG;
            let other = storeys
                .iter()
                .filter(|s| s.1 <= low + SAME && (down || (s.1 > own + SAME && s.1 > bottom + SAME)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            l.dz[part] = shift(other.map_or(l.level, |s| s.0));
        }
        for i in 0..l.pts.len() {
            let p = l.pts[i];
            let from = ports.partition_point(|q| q.at.0 < p.0 - PORT_TOL);
            let near = ports[from..]
                .iter()
                .take_while(|q| q.at.0 <= p.0 + PORT_TOL)
                .find(|q| (q.at.0 - p.0).hypot(q.at.1 - p.1).hypot(q.at.2 - p.2) < PORT_TOL);
            if let Some(q) = near {
                l.dz[l.part[i]] = shift(q.level);
                l.held[l.part[i]] = true;
            }
        }
        if !l.fits() {
            let whole = shift(l.level);
            l.dz.fill(whole);
        }
    }
    let mut take: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
    for (i, part, dz) in met(&all, before) {
        take.entry(i).or_default().push((part, dz));
    }
    for (i, parts) in take {
        let l = &mut all[i];
        let old = l.dz.clone();
        for (part, dz) in parts {
            l.dz[part] = dz;
        }
        if !l.fits() {
            l.dz = old;
        }
    }
    for l in &all {
        if !l.dz.iter().any(|d| moves(0.0, *d)) {
            continue;
        }
        let pts: Vec<P> = l.pts.iter().zip(&l.part).map(|(p, k)| (p.0, p.1, p.2 + l.dz[*k])).collect();
        inv = inv.restore(db, l.table, "id", l.id)?;
        db.execute(&format!("UPDATE {} SET points=?2 WHERE id=?1", l.table), params![l.id, crate::points_text(&pts)])?;
    }
    Ok(inv)
}

#[cfg(test)]
mod tests {
    use crate::{CompSpec, Edit, Model, RunSpec, SystemKind};
    use ddc_geom::mep::{Domain, Section, Shape};

    fn z(m: &Model, run: i64) -> Vec<f64> {
        m.mep_run(run).unwrap().points.iter().map(|p| (p.2 * 1e6).round() / 1e6).collect()
    }

    /// Two storeys of 3.5 m; `add` draws a round duct on a level.
    fn house() -> (Model, [i64; 2], i64) {
        let mut m = Model::open(":memory:").unwrap();
        let l1 = m.add_level("L1", 0.0).unwrap();
        let l2 = m.add_level("L2", 3.5).unwrap();
        let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        (m, [l1, l2], sa)
    }

    fn add(m: &mut Model, sys: i64, level: i64, pts: &[(f64, f64, f64)]) -> i64 {
        let s = Section::new(Domain::Duct, Shape::Round { d: 0.2 });
        m.add_mep_run(&RunSpec::new(sys, level, s, pts.to_vec())).unwrap()
    }

    #[test]
    fn a_raised_level_takes_its_runs_and_stretches_the_riser() {
        let (mut m, [l1, l2], sa) = house();
        let low = add(&mut m, sa, l1, &[(0., 0., 2.8), (5., 0., 2.8)]);
        let riser = add(&mut m, sa, l1, &[(5., 0., 2.8), (5., 0., 6.3)]);
        let up = add(&mut m, sa, l2, &[(5., 0., 6.3), (9., 0., 6.3)]);
        let parts = m.mep_network(None).unwrap().parts();
        m.update_level(l2, "L2", 4.0).unwrap();
        assert_eq!(z(&m, low), [2.8, 2.8]);
        assert_eq!(z(&m, riser), [2.8, 6.8]);
        assert_eq!(z(&m, up), [6.8, 6.8]);
        assert_eq!(m.mep_network(None).unwrap().parts(), parts);
        m.undo().unwrap();
        assert_eq!((z(&m, riser), z(&m, up)), (vec![2.8, 6.3], vec![6.3, 6.3]));
    }

    #[test]
    fn a_leg_under_the_floor_follows_the_run_it_meets() {
        let (mut m, [l1, l2], sa) = house();
        // the upper level's run hangs under its floor, below the elevation of the level
        let up = add(&mut m, sa, l2, &[(5., 0., 3.3), (9., 0., 3.3)]);
        let riser = add(&mut m, sa, l1, &[(5., 0., 1.0), (5., 0., 3.3)]);
        m.update_level(l2, "L2", 4.0).unwrap();
        assert_eq!(z(&m, up), [3.8, 3.8]);
        assert_eq!(z(&m, riser), [1.0, 3.8]);
    }

    #[test]
    fn a_run_on_a_device_follows_the_device() {
        let (mut m, [l1, l2], _) = house();
        let ea = m.add_mep_system("EA", SystemKind::ExhaustAir).unwrap();
        let f = m.load_library_family("Exhaust Grille").unwrap();
        let t = m.comp_type_id(f, "200x200").unwrap().unwrap();
        let mut c = CompSpec::at(l2, t, 7.0, 1.0);
        c.at.2 = -0.6;
        let comp = m.add_component(&c).unwrap();
        let at = m.component_ports(Some(comp)).unwrap()[0].at;
        let run = add(&mut m, ea, l1, &[(at.0, at.1, 0.5), at]);
        m.update_level(l2, "L2", 4.0).unwrap();
        let now = m.component_ports(Some(comp)).unwrap()[0].at;
        assert!((now.2 - at.2 - 0.5).abs() < 1e-9, "the device moved: {at:?} {now:?}");
        assert!((m.mep_run(run).unwrap().points[1].2 - now.2).abs() < 1e-6);
        assert_eq!(z(&m, run)[0], 0.5);
    }

    #[test]
    fn levels_changed_together_carry_a_run_through_both() {
        let (mut m, [l1, l2], sa) = house();
        add(&mut m, sa, l2, &[(20., 0., 6.0), (24., 0., 6.0)]);
        let run = add(&mut m, sa, l1, &[(0., 0., 2.8), (5., 0., 2.8), (5., 0., 6.3), (9., 0., 6.3)]);
        let level = |id, name: &str, elevation| Edit::Level { id, name: name.into(), elevation };
        for batch in [[level(l1, "L1", 3.0), level(l2, "L2", 6.5)], [level(l2, "L2", 6.5), level(l1, "L1", 3.0)]] {
            m.apply_edits(&batch).unwrap();
            assert_eq!(z(&m, run), [5.8, 5.8, 9.3, 9.3]);
            m.undo().unwrap();
            assert_eq!(z(&m, run), [2.8, 2.8, 6.3, 6.3]);
        }
    }

    #[test]
    fn a_run_led_down_a_storey_stays_there() {
        let (mut m, [l1, l2], sa) = house();
        add(&mut m, sa, l1, &[(20., 0., 2.8), (24., 0., 2.8)]);
        let down = add(&mut m, sa, l2, &[(0., 0., 6.), (5., 0., 6.), (5., 0., 2.8), (9., 0., 2.8)]);
        let hung = add(&mut m, sa, l2, &[(0., 9., 4.2), (5., 9., 4.2), (5., 9., 3.2), (9., 9., 3.2)]);
        m.update_level(l2, "L2", 4.0).unwrap();
        assert_eq!(z(&m, down), [6.5, 6.5, 2.8, 2.8]);
        assert_eq!(z(&m, hung), [4.7, 4.7, 3.7, 3.7]);
    }

    #[test]
    fn a_family_that_does_not_build_leaves_the_other_connectors() {
        let (mut m, [l1, _], sa) = house();
        add(&mut m, sa, l1, &[(20., 0., 2.8), (24., 0., 2.8)]);
        let mut put = |name: &str, x: f64| {
            let f = m.load_library_family(name).unwrap();
            let t = m.comp_types(f).unwrap()[0].0;
            m.add_component(&CompSpec::at(l1, t, x, 1.0)).unwrap();
            f
        };
        put("Exhaust Grille", 7.0);
        let sink = put("Sink", 2.0);
        let good = super::ports(&m).unwrap().iter().filter(|p| p.at.0 > 5.0).count();
        m.db.execute("UPDATE comp_family SET def='connector' WHERE id=?1", [sink]).unwrap();
        assert!(m.component_ports(None).is_err());
        assert!(good > 0);
        assert_eq!(super::ports(&m).unwrap().len(), good);
    }

    #[test]
    fn levels_rounded_a_step_apart_keep_the_riser_joined() {
        let (mut m, [l1, l2], sa) = house();
        let low = add(&mut m, sa, l1, &[(0., 0., 2.8), (5., 0., 2.8)]);
        let riser = add(&mut m, sa, l1, &[(5., 0., 2.8), (5., 0., 6.3)]);
        let up = add(&mut m, sa, l2, &[(5., 0., 6.3), (9., 0., 6.3)]);
        let parts = m.mep_network(None).unwrap().parts();
        // one foot up, the upper level rounded one step higher
        m.update_levels(&[(l1, "L1".into(), 0.3048), (l2, "L2".into(), 3.804801)]).unwrap();
        assert_eq!(z(&m, low), [3.1048, 3.1048]);
        assert_eq!(z(&m, riser), [3.1048, 6.604801]);
        assert_eq!(z(&m, up), [6.604801, 6.604801]);
        assert_eq!(m.mep_network(None).unwrap().parts(), parts);
        // less than a step is no move
        let was = m.mep_run(up).unwrap().points;
        m.update_level(l2, "L2", 3.8048012).unwrap();
        assert_eq!(m.mep_run(up).unwrap().points, was);
    }

    #[test]
    fn a_leg_with_no_room_left_is_not_crushed() {
        let (mut m, [l1, l2], sa) = house();
        let riser = add(&mut m, sa, l1, &[(0., 0., 2.8), (5., 0., 2.8), (5., 0., 3.6), (9., 0., 3.6)]);
        add(&mut m, sa, l2, &[(20., 0., 6.0), (24., 0., 6.0)]);
        m.update_level(l2, "L2", 2.9).unwrap();
        assert_eq!(z(&m, riser), [2.8, 2.8, 3.6, 3.6]);
        assert!(m.mep_network(None).is_ok());
    }
}
