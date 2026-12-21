// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A whole planned network written as one journal entry: systems (reused by name), wall sleeves
//! and slab holes for the crossings, runs new or standing, connector links and circuits. The
//! networks it touched must still build at the end, or everything is rolled back. The planner (`autoroute`) yields a
//! `MepBuild`; the AI applies it on the draft and replays it on Apply.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use ddc_geom::mep::SystemKind;

use super::circuit::{insert_circuit, CircuitSpec};
use super::manual::link_port;
use super::{check_spec, invalid, p3, read_run, update_run, write_run, RunSpec};
use crate::ops::Inv;
use crate::{Error, Model, OpeningSpec, Swing};

/// A system of the build: an existing one or the n-th of `MepBuild::systems`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SysRef {
    Id(i64),
    New(usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MepBuild {
    /// Systems by name and kind: one of that name already in the model is reused.
    pub systems: Vec<(String, SystemKind)>,
    /// Runs; their `system` field is replaced by the reference.
    pub runs: Vec<(SysRef, RunSpec)>,
    /// Runs that stand already, by place in `runs`: the row is written over, its id and all that
    /// hangs on it stay. The others are new.
    pub standing: BTreeMap<usize, i64>,
    /// New runs get ids above this one: those of runs deleted just before stay unused.
    pub above: i64,
    /// Component connectors joined to a system: (component, connector, system).
    pub links: Vec<(i64, String, SysRef)>,
    /// Voids cut in walls where runs cross them.
    pub sleeves: Vec<(i64, OpeningSpec)>,
    /// Holes added to slabs (rings in plan) where risers and drops cross them.
    pub holes: Vec<(i64, Vec<(f64, f64)>)>,
    /// Circuits; their `system` field is replaced by the reference.
    pub circuits: Vec<(Option<SysRef>, CircuitSpec)>,
    /// Systems by name whose kind the build may change: only ones the caller made itself.
    pub retype: BTreeSet<String>,
}

/// What a build made, by table, in order: systems, openings, runs, circuits. A standing run
/// written over is in `changed` alone: nothing was made there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Built {
    pub systems: Vec<i64>,
    pub openings: Vec<i64>,
    pub runs: Vec<i64>,
    pub circuits: Vec<i64>,
    pub changed: Vec<i64>,
    /// Slab cuts the slab could not take (it would split): the run stays, the slab stays whole.
    pub refused: Vec<String>,
}

impl Built {
    /// (table, id) of everything new, for expectation checks on replay.
    pub fn keys(&self) -> Vec<(&'static str, i64)> {
        let t = |name: &'static str, v: &[i64]| {
            v.iter().map(move |&i| (name, i)).collect::<Vec<_>>()
        };
        [
            t("mep_system", &self.systems),
            t("opening", &self.openings),
            t("mep_run", &self.runs),
            t("elec_circuit", &self.circuits),
        ]
        .concat()
    }
}

impl MepBuild {
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty() && self.links.is_empty() && self.circuits.is_empty()
    }
}

impl Model {
    /// Writes a planned network: one undo step.
    pub fn mep_build(&mut self, b: &MepBuild) -> Result<Built, Error> {
        if b.runs.iter().any(|(r, _)| matches!(r, SysRef::New(i) if *i >= b.systems.len())) {
            return invalid("mep build: system reference out of range");
        }
        let mut ids = BTreeSet::new();
        for (i, id) in &b.standing {
            if *i >= b.runs.len() || !ids.insert(*id) {
                return invalid(format!("mep build: run {id} is out of range or written twice"));
            }
        }
        self.mep_group("mep_build", |m| {
            let mut out = Built::default();
            let have = m.mep_systems()?;
            let mut sys: Vec<i64> = vec![];
            for (name, kind) in &b.systems {
                match have.iter().find(|s| &s.name == name) {
                    Some(s) if s.kind == *kind => sys.push(s.id),
                    Some(s) if b.retype.contains(name) => {
                        m.retype_mep_system(s.id, *kind)?;
                        sys.push(s.id);
                    }
                    Some(s) => {
                        return invalid(format!(
                            "system {name} is {} in the model, not {}: rename one of them",
                            s.kind.name(),
                            kind.name()
                        ))
                    }
                    None => {
                        let id = m.add_mep_system(name, *kind)?;
                        out.systems.push(id);
                        sys.push(id);
                    }
                }
            }
            let id_of = |r: SysRef| match r {
                SysRef::Id(i) => i,
                SysRef::New(k) => sys[k],
            };
            let sleeves = m.sleeve_pieces(&b.sleeves)?;
            out.openings = m.add_openings_with(&sleeves)?;
            let mut cuts: BTreeMap<i64, Vec<&[(f64, f64)]>> = BTreeMap::new();
            for (slab, ring) in &b.holes {
                cuts.entry(*slab).or_default().push(ring);
            }
            for (slab, rings) in &cuts {
                out.refused.extend(m.cut_slab_holes(*slab, rings)?);
            }
            // what the standing runs are now: a system they leave is checked like one they join
            let mut old = BTreeMap::new();
            for id in b.standing.values() {
                old.insert(*id, read_run(&m.db, *id)?);
            }
            let was: Vec<(i64, bool)> = {
                let mut t: Vec<i64> = b.runs.iter().map(|(r, _)| id_of(*r)).collect();
                t.extend(b.links.iter().map(|l| id_of(l.2)));
                t.extend(old.values().map(|r| r.system));
                t.sort_unstable();
                t.dedup();
                let _s = crate::perf::span("mep.build.check");
                // the connections are read once for all the systems, not once per system
                let ports = m.component_ports(None);
                t.into_iter()
                    .map(|s| {
                        let ok = ports
                            .as_ref()
                            .is_ok_and(|p| m.mep_network_with(Some(s), p).is_ok());
                        (s, ok || out.systems.contains(&s))
                    })
                    .collect()
            };
            let specs: Vec<RunSpec> = b
                .runs
                .iter()
                .map(|(r, s)| {
                    // a planned run from any producer: a leg too short for its elbows gives
                    // its corner to the next leg instead of failing the build
                    let mut s = RunSpec {
                        system: id_of(*r),
                        ..s.clone()
                    };
                    s.fit_bends();
                    s
                })
                .collect();
            for (i, s) in specs.iter().enumerate() {
                check_spec(&m.db, s)?;
                // the pin triggers hold the place alone; a planned network changes no field of
                // a pinned run
                let Some(id) = b.standing.get(&i) else { continue };
                let stored = RunSpec { points: s.pts().into_iter().map(p3).collect(), ..s.clone() };
                if old[id] != stored && crate::groups::is_pinned_in(&m.db, "mep_run", *id)? {
                    return invalid(format!("element is pinned: mep_run {id}"));
                }
            }
            let links: Vec<(i64, String, i64)> = b
                .links
                .iter()
                .map(|(c, n, r)| (*c, n.clone(), id_of(*r)))
                .collect();
            let circuits: Vec<CircuitSpec> = b
                .circuits
                .iter()
                .map(|(r, c)| CircuitSpec {
                    system: r.map(id_of).or(c.system),
                    ..c.clone()
                })
                .collect();
            let (runs, changed, cids) = m.op("mep_build_runs", |db| {
                let mut inv = Inv::default();
                let (mut runs, mut changed) = (vec![], vec![]);
                let top: i64 = db.query_row("SELECT COALESCE(MAX(id),0) FROM mep_run", [], |r| r.get(0))?;
                let mut first = (top < b.above).then_some(b.above + 1);
                for (i, s) in specs.iter().enumerate() {
                    if let Some(id) = b.standing.get(&i) {
                        inv = inv.restore(db, "mep_run", "id", *id)?;
                        update_run(db, s, *id)?;
                        changed.push(*id);
                        continue;
                    }
                    let id = write_run(db, s, first.take())?;
                    inv = inv.then(Inv::default().delete("mep_run", "id", id));
                    runs.push(id);
                }
                for (comp, conn, sys) in &links {
                    inv = link_port(db, *comp, conn, *sys, None)?.then(inv);
                }
                let mut cids = vec![];
                for c in &circuits {
                    let (id, i) = insert_circuit(db, c)?;
                    inv = i.then(inv);
                    cids.push(id);
                }
                let head = runs.first().or(changed.first()).copied().unwrap_or(0);
                Ok(((runs, changed, cids), head, inv))
            })?;
            out.runs = runs;
            out.changed = changed;
            out.circuits = cids;
            if was.iter().any(|w| w.1) {
                let _s = crate::perf::span("mep.build.check");
                let ports = m.component_ports(None)?;
                for (s, ok) in was {
                    if ok {
                        m.mep_network_with(Some(s), &ports)?;
                    }
                }
            }
            Ok(out)
        })
    }
}

/// Pieces of a sleeve thinner than this are not cut.
const SLIVER: f64 = 0.01;

/// `r` (x0, x1, y0, y1) without `c`: up to four rectangles side by side.
fn without(r: [f64; 4], c: [f64; 4]) -> Vec<[f64; 4]> {
    if c[0] >= r[1] || c[1] <= r[0] || c[2] >= r[3] || c[3] <= r[2] {
        return vec![r];
    }
    let (x0, x1) = (c[0].max(r[0]), c[1].min(r[1]));
    let all = [
        [r[0], x0, r[2], r[3]],
        [x1, r[1], r[2], r[3]],
        [x0, x1, r[2], c[2].max(r[2])],
        [x0, x1, c[3].min(r[3]), r[3]],
    ];
    all.into_iter().filter(|p| p[1] - p[0] > SLIVER && p[3] - p[2] > SLIVER).collect()
}

/// The box of a ring that is an upright rectangle.
fn upright(ring: &[(f64, f64)]) -> Option<[f64; 4]> {
    let fold = |f: fn(f64, f64) -> f64, k: fn(&(f64, f64)) -> f64, s: f64| ring.iter().map(k).fold(s, f);
    let b = [
        fold(f64::min, |p| p.0, f64::INFINITY),
        fold(f64::max, |p| p.0, f64::NEG_INFINITY),
        fold(f64::min, |p| p.1, f64::INFINITY),
        fold(f64::max, |p| p.1, f64::NEG_INFINITY),
    ];
    let corner = |p: &(f64, f64)| {
        ((p.0 - b[0]).abs() < 1e-6 || (p.0 - b[1]).abs() < 1e-6) && ((p.1 - b[2]).abs() < 1e-6 || (p.1 - b[3]).abs() < 1e-6)
    };
    (ring.len() == 4 && ring.iter().all(corner)).then_some(b)
}

impl Model {
    /// The parts of these sleeves (wall, void) no opening of their wall covers yet, nor a sleeve
    /// before them: networks laid one after another share the voids where they cross a wall side
    /// by side.
    fn sleeve_pieces(&self, sleeves: &[(i64, OpeningSpec)]) -> Result<Vec<(i64, OpeningSpec, Swing)>, Error> {
        let mut have: BTreeMap<i64, Vec<[f64; 4]>> = BTreeMap::new();
        let mut st = self.db.prepare("SELECT along, along+width, sill, sill+height FROM opening WHERE wall=?1")?;
        let mut out = vec![];
        for (wall, o) in sleeves {
            let have = match have.entry(*wall) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => {
                    let rows = st.query_map([wall], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?;
                    e.insert(rows.collect::<Result<_, _>>()?)
                }
            };
            let mut parts = vec![[o.along, o.along + o.width, o.sill, o.sill + o.height]];
            for c in have.iter() {
                parts = parts.into_iter().flat_map(|p| without(p, *c)).collect();
            }
            for p in parts {
                let piece = OpeningSpec { along: p[0], width: p[1] - p[0], sill: p[2], height: p[3] - p[2], ..o.clone() };
                let piece = self.snap_opening(*wall, &piece)?;
                have.push([piece.along, piece.along + piece.width, piece.sill, piece.sill + piece.height]);
                out.push((*wall, piece, Swing::default()));
            }
        }
        Ok(out)
    }

    /// Cuts in a slab, written once for all of them: a slab under hundreds of pipes is not
    /// checked and logged whole for each. Returns why the cuts it cannot take were left out.
    fn cut_slab_holes(&mut self, slab: i64, cuts: &[&[(f64, f64)]]) -> Result<Vec<String>, Error> {
        let was = self.slab_rings(slab)?;
        let no = |e: Error| format!("slab {slab}: {e}");
        let split = || Error::Invalid(format!("a cut would split slab {slab}"));
        if was.is_empty() {
            let none = || no(Error::Invalid(format!("no such slab {slab}")));
            return Ok(cuts.iter().map(|_| none()).collect());
        }
        let mut refused = vec![];
        let mut rings = was.clone();
        for cut in cuts {
            match cut_rings(&rings, cut) {
                Some(r) => rings = r,
                None => refused.push(no(split())),
            }
        }
        if rings == was || self.set_slab_boundary(slab, &rings[0], &rings[1..]).is_ok() {
            return Ok(refused);
        }
        // one of them makes no valid outline: each by itself, so it costs itself alone
        refused.clear();
        for cut in cuts {
            let now = self.slab_rings(slab)?;
            let done = match cut_rings(&now, cut) {
                Some(r) => self.set_slab_boundary(slab, &r[0], &r[1..]),
                None => Err(split()),
            };
            match done {
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => refused.push(no(e)),
                Ok(()) => {}
            }
        }
        Ok(refused)
    }
}

/// The rings of a slab with a cut: inside, a hole; over an opening's edge, that opening grows
/// there only; at the slab's edge, a notch in the outline. The rest of the outline and of every
/// opening stays as it was. None when the cut would split the slab, or there is none.
fn cut_rings(rings: &[Vec<(f64, f64)>], ring: &[(f64, f64)]) -> Option<Vec<Vec<(f64, f64)>>> {
    let outer = rings.first().filter(|r| !r.is_empty())?;
    let Some(b) = upright(ring) else {
        return Some(rings.iter().cloned().chain([ring.to_vec()]).collect());
    };
    let box_of = |r: &[(f64, f64)]| {
        r.iter().fold([f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY], |a, p| {
            [a[0].min(p.0), a[1].max(p.0), a[2].min(p.1), a[3].max(p.1)]
        })
    };
    let [x0, x1, y0, y1] = box_of(outer);
    // a side on the edge reaches a little past it, so the notch has no sliver of zero width
    const PAST: f64 = 0.01;
    let c = [
        if b[0] <= x0 + 1e-9 { b[0] - PAST } else { b[0] },
        if b[1] >= x1 - 1e-9 { b[1] + PAST } else { b[1] },
        if b[2] <= y0 + 1e-9 { b[2] - PAST } else { b[2] },
        if b[3] >= y1 - 1e-9 { b[3] + PAST } else { b[3] },
    ];
    // openings the cut does not come near stay as they are and take no part in the boolean
    let met = |r: &[(f64, f64)]| {
        let h = box_of(r);
        h[0] <= c[1] + PAST && h[1] >= c[0] - PAST && h[2] <= c[3] + PAST && h[3] >= c[2] - PAST
    };
    let v = |r: &[(f64, f64)]| r.iter().map(|p| ddc_geom::v2(p.0, p.1)).collect::<Vec<_>>();
    let host: Vec<Vec<ddc_geom::V2>> = std::iter::once(v(outer)).chain(rings[1..].iter().filter(|r| met(r)).map(|r| v(r))).collect();
    let cut = vec![ddc_geom::v2(c[0], c[2]), ddc_geom::v2(c[1], c[2]), ddc_geom::v2(c[1], c[3]), ddc_geom::v2(c[0], c[3])];
    match ddc_geom::poly::subtract(&host, &[cut]).as_deref() {
        Some([(o, hs)]) => {
            let back = |r: &Vec<ddc_geom::V2>| r.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>();
            let far = rings[1..].iter().filter(|r| !met(r)).cloned();
            Some(std::iter::once(back(o)).chain(far).chain(hs.iter().map(back)).collect())
        }
        _ => None,
    }
}

#[cfg(test)]
mod cut_tests {
    use super::*;

    #[test]
    fn a_sleeve_gives_only_what_is_not_open_yet() {
        assert_eq!(without([0.0, 1.0, 0.0, 1.0], [2.0, 3.0, 0.0, 1.0]), vec![[0.0, 1.0, 0.0, 1.0]]);
        assert!(without([0.2, 0.4, 0.2, 0.4], [0.0, 1.0, 0.0, 1.0]).is_empty());
        let p = without([0.0, 1.0, 0.0, 1.0], [0.5, 2.0, 0.5, 2.0]);
        let area: f64 = p.iter().map(|r| (r[1] - r[0]) * (r[3] - r[2])).sum();
        assert!((area - 0.75).abs() < 1e-9 && p.len() == 2, "{p:?}");
    }

    #[test]
    fn only_upright_rectangles_are_joined() {
        assert_eq!(upright(&[(0.0, 0.0), (1.0, 0.0), (1.0, 2.0), (0.0, 2.0)]), Some([0.0, 1.0, 0.0, 2.0]));
        assert_eq!(upright(&[(0.0, 0.0), (1.0, 0.5), (1.0, 2.0), (0.0, 2.0)]), None);
    }

    /// An opening that reaches the slab's edge is a notch in its outline: the slab stays one
    /// valid region and its volume is exact.
    #[test]
    fn an_opening_at_the_edge_notches_the_slab() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let st = m.add_slab_type("S200", &crate::mep::autoroute_tests::layer(0.2)).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let slab = m.add_slab(&crate::SlabSpec { level: l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        let notch = vec![(2.0, 3.8), (2.3, 3.8), (2.3, 4.0), (2.0, 4.0)];
        m.mep_build(&MepBuild { holes: vec![(slab, notch)], ..MepBuild::default() }).unwrap();
        let rings = m.slab_rings(slab).unwrap();
        assert_eq!(rings.len(), 1, "a notch, no hole: {rings:?}");
        assert_eq!(rings[0].len(), 8, "{rings:?}");
        assert!(rings[0].iter().all(|p| (0.0..=6.0).contains(&p.0) && (0.0..=4.0).contains(&p.1)), "{rings:?}");
        let v: f64 = m.slab_quantities(slab).unwrap().iter().map(|q| q.volume).sum();
        assert!((v - (24.0 - 0.06) * 0.2).abs() < 1e-9, "{v}");
    }

    /// A cut over the edge of an opening widens it there only; the opening keeps the rest of its
    /// shape and the outline stays as it was.
    #[test]
    fn a_cut_over_an_opening_widens_it_there_only() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let st = m.add_slab_type("S200", &crate::mep::autoroute_tests::layer(0.2)).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let shaft = vec![(2.0, 1.0), (4.0, 1.0), (4.0, 3.0), (2.0, 3.0)];
        let slab = m.add_slab(&crate::SlabSpec { level: l, slab_type: st, offset: 0.0, outer: outer.clone(), holes: vec![shaft] }).unwrap();
        let cut = vec![(3.9, 1.5), (4.2, 1.5), (4.2, 1.8), (3.9, 1.8)];
        m.mep_build(&MepBuild { holes: vec![(slab, cut)], ..MepBuild::default() }).unwrap();
        let rings = m.slab_rings(slab).unwrap();
        assert_eq!(rings.len(), 2, "{rings:?}");
        assert_eq!(rings[0].len(), 4, "the outline stays: {rings:?}");
        let area = |r: &[(f64, f64)]| ddc_geom::poly::area(&r.iter().map(|p| ddc_geom::v2(p.0, p.1)).collect::<Vec<_>>()).abs();
        assert!((area(&rings[1]) - (4.0 + 0.2 * 0.3)).abs() < 1e-9, "{rings:?}");
        assert!(rings[1].iter().all(|p| p.0 <= 4.2 + 1e-9 && p.0 >= 2.0 - 1e-9 && p.1 >= 1.0 - 1e-9 && p.1 <= 3.0 + 1e-9));
    }

    /// Every ring from its lowest vertex on, in an order that does not depend on when it was cut.
    fn plain(rings: Vec<Vec<(f64, f64)>>) -> Vec<Vec<(i64, i64)>> {
        let mut out: Vec<Vec<(i64, i64)>> = rings
            .into_iter()
            .map(|r| {
                let mut r: Vec<(i64, i64)> = r.iter().map(|p| ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64)).collect();
                let first = (0..r.len()).min_by_key(|&i| r[i]).unwrap_or(0);
                r.rotate_left(first);
                r
            })
            .collect();
        out.sort();
        out
    }

    /// The voids of a wall written together are, one for one, those written one after another,
    /// and one undo takes them all back.
    #[test]
    fn many_sleeves_of_a_wall_are_those_written_one_by_one() {
        let wall_of = |m: &mut Model| {
            let l = m.add_level("L1", 0.0).unwrap();
            let wt = m.add_wall_type("W200", &crate::mep::autoroute_tests::layer(0.2)).unwrap();
            m.add_wall(&crate::WallSpec { a: (0.0, 0.0), b: (30.0, 0.0), level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap()
        };
        let void = |along: f64, sill: f64| OpeningSpec { along, width: 0.3, sill, height: 0.3, kind: "void".into() };
        // apart, side by side over each other's edges, twice the same, and one inside two others
        let mut spec: Vec<OpeningSpec> = (0..60).map(|i| void(0.4 + (i % 30) as f64 * 0.9, 1.0 + (i / 30) as f64)).collect();
        spec.extend([void(0.5, 1.1), void(0.6, 0.9), void(0.4, 1.0), void(1.45, 1.0), void(1.2, 1.1)]);
        let rows = |m: &Model| -> Vec<(i64, i64, i64, i64, String)> {
            let mut st = m.db.prepare("SELECT along,width,sill,height,kind FROM opening").unwrap();
            let r = |r: &rusqlite::Row, i: usize| Ok::<i64, rusqlite::Error>((r.get::<_, f64>(i)? * 1e6).round() as i64);
            let mut v: Vec<_> = st.query_map([], |x| Ok((r(x, 0)?, r(x, 1)?, r(x, 2)?, r(x, 3)?, x.get(4)?))).unwrap().map(Result::unwrap).collect();
            v.sort();
            v
        };
        let (mut one, mut all) = (Model::open(":memory:").unwrap(), Model::open(":memory:").unwrap());
        let (a, b) = (wall_of(&mut one), wall_of(&mut all));
        for s in &spec {
            one.mep_build(&MepBuild { sleeves: vec![(a, s.clone())], ..MepBuild::default() }).unwrap();
        }
        let built = all.mep_build(&MepBuild { sleeves: spec.iter().map(|s| (b, s.clone())).collect(), ..MepBuild::default() }).unwrap();
        assert!(built.openings.len() > 60);
        assert_eq!(rows(&all).len(), built.openings.len());
        assert_eq!(rows(&all), rows(&one));
        all.undo().unwrap();
        assert!(rows(&all).is_empty(), "one undo takes every void back");
    }

    /// A riser bank under a big slab: many cuts of one build give what they give one by one, and
    /// the undo record holds the old outline once, not once per cut.
    #[test]
    fn many_cuts_of_a_slab_are_written_once() {
        let slab_of = |m: &mut Model| {
            let l = m.add_level("L1", 0.0).unwrap();
            let st = m.add_slab_type("S200", &crate::mep::autoroute_tests::layer(0.2)).unwrap();
            let outer = vec![(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)];
            m.add_slab(&crate::SlabSpec { level: l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap()
        };
        let at = |x: f64, y: f64| vec![(x, y), (x + 0.3, y), (x + 0.3, y + 0.3), (x, y + 0.3)];
        // apart, over each other's edges, and at the edge of the slab
        let mut rings: Vec<Vec<(f64, f64)>> = (0..200).map(|i| at(0.7 + (i % 20) as f64 * 1.9, 0.9 + (i / 20) as f64 * 1.8)).collect();
        rings.extend([at(0.8, 1.0), at(39.7, 7.0), at(12.0, 0.0)]);
        let area = |m: &Model, slab: i64| m.slab_quantities(slab).unwrap().iter().map(|q| q.area).sum::<f64>();
        let (mut one, mut all) = (Model::open(":memory:").unwrap(), Model::open(":memory:").unwrap());
        let (a, b) = (slab_of(&mut one), slab_of(&mut all));
        let whole = all.slab_rings(b).unwrap();
        for r in &rings {
            one.mep_build(&MepBuild { holes: vec![(a, r.clone())], ..MepBuild::default() }).unwrap();
        }
        let holes = rings.iter().map(|r| (b, r.clone())).collect();
        let built = all.mep_build(&MepBuild { holes, ..MepBuild::default() }).unwrap();
        assert!(built.refused.is_empty(), "{:?}", built.refused);
        let (ra, rb) = (one.slab_rings(a).unwrap(), all.slab_rings(b).unwrap());
        assert_eq!((ra.len(), ra[0].len()), (201, 12));
        assert_eq!((rb.len(), rb[0].len()), (201, 12));
        assert_eq!(plain(rb), plain(ra), "the same openings, one for one");
        // 203 cuts of 0.09, two of them over 0.2 x 0.2 of each other
        assert!((area(&all, b) - (800.0 - 203.0 * 0.09 + 0.04)).abs() < 1e-6, "{}", area(&all, b));
        assert!((area(&all, b) - area(&one, a)).abs() < 1e-9);
        let log: i64 = all.db.query_row("SELECT length(inv) FROM op ORDER BY seq DESC LIMIT 1", [], |r| r.get(0)).unwrap();
        assert!(log < 20_000, "the undo record holds {log} characters");
        all.undo().unwrap();
        assert_eq!(all.slab_rings(b).unwrap(), whole);
    }

    /// A cut that would split the slab costs itself alone.
    #[test]
    fn a_cut_the_slab_cannot_take_leaves_the_others() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let st = m.add_slab_type("S200", &crate::mep::autoroute_tests::layer(0.2)).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let slab = m.add_slab(&crate::SlabSpec { level: l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| (slab, vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
        let holes = vec![rect(1.0, 1.0, 1.3, 1.3), rect(3.0, -1.0, 3.3, 5.0), rect(4.0, 1.0, 4.3, 1.3)];
        let built = m.mep_build(&MepBuild { holes, ..MepBuild::default() }).unwrap();
        assert_eq!(built.refused.len(), 1, "{:?}", built.refused);
        assert_eq!(m.slab_rings(slab).unwrap().len(), 3);
    }

    /// Two networks laid one after another through the same wall and slab, side by side.
    #[test]
    fn voids_of_a_later_network_join_those_of_the_first() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let layer = crate::mep::autoroute_tests::layer(0.2);
        let wt = m.add_wall_type("W200", &layer).unwrap();
        let wall = crate::WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let w = m.add_wall(&wall).unwrap();
        let st = m.add_slab_type("S200", &layer).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let slab = m.add_slab(&crate::SlabSpec { level: l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        let hole = |x: f64| vec![(x, 1.0), (x + 0.3, 1.0), (x + 0.3, 1.3), (x, 1.3)];
        let void = |along: f64| OpeningSpec { along, width: 0.3, sill: 2.0, height: 0.3, kind: "void".into() };
        for at in [2.0, 2.2] {
            let b = MepBuild { sleeves: vec![(w, void(at))], holes: vec![(slab, hole(at))], ..MepBuild::default() };
            m.mep_build(&b).unwrap();
        }
        let spans: Vec<(f64, f64)> = {
            let mut st = m.db.prepare("SELECT along, width FROM opening WHERE wall=?1 ORDER BY along").unwrap();
            let v = st.query_map([w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            v
        };
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert!(spans[0].0 + spans[0].1 <= spans[1].0 + 1e-6, "{spans:?}");
        assert_eq!(m.slab_rings(slab).unwrap().len(), 2, "one hole for both");
    }
}
