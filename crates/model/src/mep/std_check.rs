// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Findings between runs of different systems, and between a run and a wall.

use std::collections::{BTreeSet, HashMap, HashSet};

use ddc_geom::cancel;
use ddc_geom::math::{v2, v3, V2, V3};
use ddc_geom::mep::{Domain, SystemKind};

use super::std_rules::WALL_AXIS;
use super::{read_run, MepIssue, MepSystemCheck, RunSpec};
use crate::{Error, Model};

/// Runs laid side by side closer than this (over the insulation) cannot be worked on, m.
const SIDE_GAP: f64 = 0.03;
/// Side by side over at least this length, m.
const SIDE_LEN: f64 = 0.3;

/// A straight wall: axis, thickness and shift of the body to the left of the axis.
struct Wall {
    a: V2,
    b: V2,
    t: f64,
    off: f64,
    z0: f64,
    z1: f64,
}

fn level(a: V3, b: V3) -> bool {
    (b.x - a.x).hypot(b.y - a.y) > 10.0 * (b.z - a.z).abs()
}

/// Distance of the axes of two parallel legs that run side by side.
fn side_by_side(p: (V3, V3), q: (V3, V3)) -> Option<f64> {
    let d = p.1 - p.0;
    let (len, e) = (d.len(), q.1 - q.0);
    if len < SIDE_LEN || e.len() < SIDE_LEN || d.normalized().dot(e.normalized()).abs() < 0.995 {
        return None;
    }
    let u = d.normalized();
    let (s, t) = ((q.0 - p.0).dot(u), (q.1 - p.0).dot(u));
    if s.max(t).min(len) - s.min(t).max(0.0) < SIDE_LEN {
        return None;
    }
    let m = q.0 - p.0;
    Some((m - u * m.dot(u)).len())
}

/// Nearest gap between the envelopes of two runs laid side by side; crossings do not count.
pub(super) fn side_gap(a: &RunSpec, b: &RunSpec) -> Option<f64> {
    let half = |s: &RunSpec| {
        let (w, h) = s.section.envelope().wh();
        w.min(h) / 2.0
    };
    let (pa, pb, r) = (a.pts(), b.pts(), half(a) + half(b));
    let mut best: Option<f64> = None;
    for p in pa.windows(2) {
        for q in pb.windows(2) {
            if let Some(d) = side_by_side((p[0], p[1]), (q[0], q[1])) {
                best = Some(best.map_or(d - r, |o| o.min(d - r)));
            }
        }
    }
    best
}

/// Cell of the index of legs and walls, m.
const CELL: f64 = 2.0;

/// What lies where: legs and walls by the cells their envelopes reach.
#[derive(Default)]
struct Grid {
    cells: HashMap<[i64; 3], BTreeSet<usize>>,
    /// Too large for cells: near to everything.
    wide: BTreeSet<usize>,
    all: BTreeSet<usize>,
}

type Cells = HashSet<[i64; 3]>;

/// Longest leg and wall the index cuts into cells, m.
const WIDE: f64 = 5000.0;

/// The cells around the leg `a..b`, `grow` out in plan and `rise` below and above it; None when
/// they are too many.
fn cells(a: V3, b: V3, grow: f64, rise: f64) -> Option<Cells> {
    let d = b - a;
    if !(d.len() < WIDE && grow < WIDE / 50.0 && rise < WIDE) {
        return None;
    }
    let n = (d.len() / CELL).ceil().max(1.0);
    let cell = |v: f64| (v / CELL).floor() as i64;
    let mut out = HashSet::new();
    for k in 0..n as usize {
        let (p, q) = (a + d * (k as f64 / n), a + d * ((k + 1) as f64 / n));
        for x in cell(p.x.min(q.x) - grow)..=cell(p.x.max(q.x) + grow) {
            for y in cell(p.y.min(q.y) - grow)..=cell(p.y.max(q.y) + grow) {
                for z in cell(p.z.min(q.z) - rise)..=cell(p.z.max(q.z) + rise) {
                    out.insert([x, y, z]);
                }
            }
        }
    }
    Some(out)
}

/// How far from its axis a leg can be near another. Legs up to 6 degrees off count as parallel,
/// so one that follows no axis reaches further by its length.
fn reach(a: V3, b: V3, half: f64) -> f64 {
    let d = b - a;
    let mut c = [d.x.abs(), d.y.abs(), d.z.abs()];
    c.sort_by(f64::total_cmp);
    half + SIDE_GAP + c[0].hypot(c[1]).min(0.1 * d.len())
}

fn run_cells(s: &RunSpec) -> Option<Cells> {
    let (w, h) = s.section.envelope().wh();
    let half = w.min(h) / 2.0;
    let mut out = Cells::new();
    for l in s.pts().windows(2).filter(|l| (l[1] - l[0]).len() >= SIDE_LEN) {
        let g = reach(l[0], l[1], half);
        out.extend(cells(l[0], l[1], g, g)?);
    }
    Some(out)
}

impl Grid {
    fn add(&mut self, i: usize, at: Option<&Cells>) {
        self.all.insert(i);
        match at {
            None => {
                self.wide.insert(i);
            }
            Some(at) => {
                for c in at {
                    self.cells.entry(*c).or_default().insert(i);
                }
            }
        }
    }

    /// What shares a cell, in the order it was added.
    fn near(&self, at: Option<&Cells>) -> BTreeSet<usize> {
        let Some(at) = at else { return self.all.clone() };
        let mut out = self.wide.clone();
        for c in at {
            out.extend(self.cells.get(c).into_iter().flatten());
        }
        out
    }
}

#[cfg(test)]
thread_local! {
    static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts the pairs of runs measured, for the tests.
fn count_pair() {
    #[cfg(test)]
    COMPARED.with(|c| c.set(c.get() + 1));
}

impl Model {
    /// Adds to each report what lies too close: other systems, and walls where the country says.
    pub(super) fn add_distances(&self, all: &mut [MepSystemCheck]) -> Result<(), Error> {
        let mut runs: Vec<(i64, i64, RunSpec)> = vec![];
        for s in self.mep_systems()? {
            if s.kind != SystemKind::Power {
                for id in self.mep_runs(Some(s.id))? {
                    runs.push((s.id, id, read_run(&self.db, id)?));
                }
            }
        }
        let profile = self.mep_profile()?;
        let wall_rule = profile.claim(WALL_AXIS);
        let walls = if wall_rule.is_some() { self.straight_walls()? } else { vec![] };
        let stop = || if cancel::requested() { Err(Error::Cancelled) } else { Ok(()) };
        let mut grid = Grid::default();
        let mut of_run = vec![];
        for (i, (_, _, s)) in runs.iter().enumerate() {
            stop()?;
            let at = run_cells(s);
            grid.add(i, at.as_ref());
            of_run.push(at);
        }
        let mut wall_grid = Grid::default();
        for (i, w) in walls.iter().enumerate() {
            stop()?;
            let (mid, rise) = ((w.z0 + w.z1) / 2.0, (w.z1 - w.z0).abs() / 2.0);
            let (a, b) = (v3(w.a.x, w.a.y, mid), v3(w.b.x, w.b.y, mid));
            wall_grid.add(i, cells(a, b, w.t / 2.0 + w.off.abs(), rise).as_ref());
        }
        for c in all {
            for (i, (_, id, s)) in runs.iter().enumerate().filter(|r| r.1 .0 == c.system) {
                stop()?;
                for j in grid.near(of_run[i].as_ref()) {
                    let (sys, other, o) = &runs[j];
                    if *sys == c.system || other >= id {
                        continue;
                    }
                    count_pair();
                    if let Some(gap) = side_gap(s, o).filter(|g| *g < SIDE_GAP) {
                        let (run, other) = (*id, *other);
                        c.issues.push(MepIssue::RunClose { run, other, gap: gap.max(0.0) });
                    }
                }
                let Some(rule) = wall_rule else { continue };
                let bare = s.section.domain == Domain::Pipe && s.section.insulation == 0.0;
                let Some(limit) = rule.of_run(s).filter(|_| bare) else { continue };
                let pts = s.pts();
                let reach = limit / 1000.0 + 0.02;
                let at: Option<Vec<Cells>> =
                    pts.windows(2).map(|w| cells(w[0], w[1], reach, 0.0)).collect();
                let at: Option<Cells> = at.map(|v| v.into_iter().flatten().collect());
                let near = wall_grid.near(at.as_ref()).into_iter().filter_map(|k| walls[k].axis_gap(&pts));
                let near = near.fold(f64::INFINITY, f64::min);
                if near * 1000.0 + 0.5 < limit {
                    c.issues.push(MepIssue::RuleFail {
                        run: *id,
                        rule: "mep.issue.rule_wall",
                        value: near * 1000.0,
                        limit,
                        cite: rule.cite(),
                    });
                }
            }
        }
        Ok(())
    }

    fn straight_walls(&self) -> Result<Vec<Wall>, Error> {
        let mut st = self.db.prepare(
            "SELECT w.ax,w.ay,w.bx,w.by,w.base_offset+l.elevation,w.height,w.offset0, \
             (SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype) \
             FROM wall w JOIN level l ON l.id=w.level WHERE w.bulge=0",
        )?;
        let rows = st.query_map([], |r| {
            let t = r.get::<_, Option<f64>>(7)?.unwrap_or(0.0);
            let z0: f64 = r.get(4)?;
            Ok(Wall {
                a: v2(r.get(0)?, r.get(1)?),
                b: v2(r.get(2)?, r.get(3)?),
                t,
                off: r.get::<_, Option<f64>>(6)?.map_or(0.0, |o| o - t / 2.0),
                z0,
                z1: z0 + r.get::<_, f64>(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

impl Wall {
    /// Distance from the wall face to the axis of a level leg laid along it, outside the body.
    fn axis_gap(&self, pts: &[V3]) -> Option<f64> {
        let d = self.b - self.a;
        let len = d.len();
        if len < 1e-6 {
            return None;
        }
        let u = d * (1.0 / len);
        let local = |p: V3| {
            let m = v2(p.x, p.y) - self.a;
            (m.dot(u), u.cross(m) - self.off)
        };
        pts.windows(2)
            .filter(|w| level(w[0], w[1]) && w[0].z > self.z0 && w[0].z < self.z1)
            .filter_map(|w| {
                let (p, q) = (local(w[0]), local(w[1]));
                let along = p.0.max(q.0).min(len) - p.0.min(q.0).max(0.0);
                let gap = p.1.abs() - self.t / 2.0;
                (along > SIDE_LEN && (p.1 - q.1).abs() < 0.01 && gap > 0.0).then_some(gap)
            })
            .min_by(f64::total_cmp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PipeMaterial;

    fn pipe(m: &mut Model, sys: i64, l: i64, pts: Vec<(f64, f64, f64)>) -> i64 {
        m.add_mep_run(&RunSpec::pipe(sys, l, PipeMaterial::Copper, 15, pts).unwrap()).unwrap()
    }

    fn close(m: &Model) -> Vec<(i64, i64)> {
        let all = m.mep_check_all().unwrap();
        let pairs = all.iter().flat_map(|c| &c.issues).filter_map(|i| match i {
            MepIssue::RunClose { run, other, .. } => Some((*run, *other)),
            _ => None,
        });
        pairs.collect()
    }

    fn two() -> (Model, i64, [i64; 2]) {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let a = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
        let b = m.add_mep_system("HW", SystemKind::HotWater).unwrap();
        (m, l, [a, b])
    }

    #[test]
    fn only_runs_that_lie_near_are_measured() {
        let (mut m, l, sys) = two();
        for i in 0..200 {
            let y = f64::from(i) * 3.0;
            for (s, dy) in sys.iter().zip([0.0, 1.0]) {
                pipe(&mut m, *s, l, vec![(0.0, y + dy, 1.0), (5.0, y + dy, 1.0)]);
            }
        }
        COMPARED.with(|c| c.set(0));
        assert!(close(&m).is_empty());
        let n = COMPARED.with(|c| c.get());
        assert!(n < 2000, "{n} pairs of 200 and 200 runs");
    }

    #[test]
    fn the_index_finds_what_comparing_all_finds() {
        let (mut m, l, sys) = two();
        let mut x = 17u64;
        let mut rnd = |n: u64| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((x >> 33) % n) as f64
        };
        for i in 0..160 {
            // a field of short and long legs, level, sloped, diagonal and vertical
            let p = (rnd(60) * 0.1, rnd(60) * 0.1, rnd(20) * 0.05);
            let len = 0.5 + rnd(12) * 0.5;
            let d = match rnd(5) as u8 {
                0 => (len, 0.0, 0.0),
                1 => (0.0, -len, 0.0),
                2 => (len, 0.0, 0.02 * len),
                3 => (0.7 * len, 0.7 * len, 0.0),
                _ => (0.0, 0.0, len),
            };
            pipe(&mut m, sys[i % 2], l, vec![p, (p.0 + d.0, p.1 + d.1, p.2 + d.2)]);
        }
        let mut brute = vec![];
        for (k, s) in sys.iter().enumerate() {
            for id in m.mep_runs(Some(*s)).unwrap() {
                for o in m.mep_runs(Some(sys[1 - k])).unwrap() {
                    let (a, b) = (m.mep_run(id).unwrap(), m.mep_run(o).unwrap());
                    if o < id && side_gap(&a, &b).is_some_and(|g| g < SIDE_GAP) {
                        brute.push((id, o));
                    }
                }
            }
        }
        assert!(brute.len() > 20, "{}", brute.len());
        assert_eq!(close(&m), brute);
    }

    #[test]
    fn a_stopped_check_ends_early() {
        let (mut m, l, sys) = two();
        pipe(&mut m, sys[0], l, vec![(0.0, 0.0, 1.0), (5.0, 0.0, 1.0)]);
        let mut all = m.mep_check_all().unwrap();
        let t = cancel::Token::new();
        t.cancel();
        let r = cancel::scope(&t, || (m.mep_check_all().err(), m.add_distances(&mut all).err()));
        assert!(matches!(r, (Some(Error::Cancelled), Some(Error::Cancelled))), "{r:?}");
    }

    /// Measuring only: prints times by failing.
    #[test]
    fn measure_ten_thousand_runs() {
        let mut out = String::new();
        for n in [1000u32, 10_000] {
            let (mut m, l, sys) = two();
            for s in sys {
                pipe(&mut m, s, l, vec![(0.0, 0.0, 1.0), (5.0, 0.0, 1.0)]);
            }
            let rows: i64 = m.db.query_row("SELECT MIN(id) FROM mep_run", [], |r| r.get(0)).unwrap();
            for i in 1..n / 2 {
                for (k, s) in sys.iter().enumerate() {
                    let (x, y) = (f64::from(i % 50) * 6.0, f64::from(i / 50) * 3.0 + k as f64);
                    let p = format!("[[{x},{y},1.0],[{},{y},1.0]]", x + 5.0);
                    m.db.execute(
                        "INSERT INTO mep_run(system,level,domain,shape,w,h,wall,insulation,lining,material,dn,bend,slope,points,cap0,cap1)                          SELECT ?1,level,domain,shape,w,h,wall,insulation,lining,material,dn,bend,slope,?2,cap0,cap1 FROM mep_run WHERE id=?3",
                        rusqlite::params![s, p, rows],
                    )
                    .unwrap();
                }
            }
            let t = std::time::Instant::now();
            let mut all = m.mep_check_all().unwrap();
            let whole = t.elapsed();
            let t = std::time::Instant::now();
            m.add_distances(&mut all).unwrap();
            out += &format!("
{n} runs: all {whole:?}, distances {:?}", t.elapsed());
        }
        panic!("{out}");
    }
}
