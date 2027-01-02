// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A whole planned network written as one journal entry: systems (reused by name), wall sleeves
//! and slab holes for the crossings, runs new or standing, connector links and circuits. The
//! networks it touched must still build at the end, or everything is rolled back. The planner (`autoroute`) yields a
//! `MepBuild`; the AI applies it on the draft and replays it on Apply.

use std::collections::{BTreeMap, BTreeSet};

use ddc_geom::mep::SystemKind;

use super::circuit::{insert_circuit, rewrite_circuit, CircuitSpec};
use super::manual::link_port;
use super::{check_spec, invalid, p3, read_run, update_run, write_run, RunSpec};
use crate::ops::Inv;
use crate::{Error, Model, OpeningSpec};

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
    /// Design flows of linked connectors over their family value: (component, connector, flow).
    pub flows: Vec<(i64, String, f64)>,
    /// Voids cut in walls where runs cross them.
    pub sleeves: Vec<(i64, OpeningSpec)>,
    /// Holes added to slabs (rings in plan) where risers and drops cross them.
    pub holes: Vec<(i64, Vec<(f64, f64)>)>,
    /// Circuits; their `system` field is replaced by the reference.
    pub circuits: Vec<(Option<SysRef>, CircuitSpec)>,
    /// Circuits that stand already, by place in `circuits`: written over like a standing run.
    pub standing_circuits: BTreeMap<usize, i64>,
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
        let mut ids = BTreeSet::new();
        for (i, id) in &b.standing_circuits {
            if *i >= b.circuits.len() || !ids.insert(*id) {
                return invalid(format!("mep build: circuit {id} is out of range or written twice"));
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
            for (wall, o) in &b.sleeves {
                for piece in m.sleeve_pieces(*wall, o)? {
                    out.openings.push(m.add_opening(*wall, &piece)?);
                }
            }
            for (slab, ring) in &b.holes {
                // one cut the slab cannot take is reported, never the whole system lost for it
                if let Err(e) = m.cut_slab_hole(*slab, ring) {
                    out.refused.push(format!("slab {slab}: {e}"));
                }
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
                for (comp, conn, flow) in &b.flows {
                    db.execute("UPDATE mep_port SET flow=?1 WHERE comp=?2 AND connector=?3", rusqlite::params![flow, comp, conn])?;
                }
                // the standing ones first: a way they keep is not free for a new one
                for (i, id) in &b.standing_circuits {
                    inv = rewrite_circuit(db, *id, &circuits[*i])?.then(inv);
                }
                let mut cids = vec![];
                for (_, c) in circuits.iter().enumerate().filter(|(i, _)| !b.standing_circuits.contains_key(i)) {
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
    /// The parts of a sleeve no opening of the wall covers yet: networks laid one after another
    /// share the voids where they cross a wall side by side.
    fn sleeve_pieces(&self, wall: i64, o: &OpeningSpec) -> Result<Vec<OpeningSpec>, Error> {
        let have: Vec<[f64; 4]> = {
            let mut st = self.db.prepare("SELECT along, along+width, sill, sill+height FROM opening WHERE wall=?1")?;
            let rows = st.query_map([wall], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut parts = vec![[o.along, o.along + o.width, o.sill, o.sill + o.height]];
        for c in have {
            parts = parts.into_iter().flat_map(|p| without(p, c)).collect();
        }
        let spec = |p: [f64; 4]| OpeningSpec { along: p[0], width: p[1] - p[0], sill: p[2], height: p[3] - p[2], ..o.clone() };
        Ok(parts.into_iter().map(spec).collect())
    }

    /// A cut in a slab: inside, a hole; over an opening's edge, that opening grows there only;
    /// at the slab's edge, a notch in the outline. The rest of the outline and of every opening
    /// stays as it was.
    fn cut_slab_hole(&mut self, slab: i64, ring: &[(f64, f64)]) -> Result<(), Error> {
        let Some(b) = upright(ring) else { return self.add_slab_opening(slab, ring) };
        let rings = self.slab_rings(slab)?;
        if rings.is_empty() {
            return self.add_slab_opening(slab, ring);
        }
        let v = |r: &[(f64, f64)]| r.iter().map(|p| ddc_geom::v2(p.0, p.1)).collect::<Vec<_>>();
        let outer = v(&rings[0]);
        let (lo, hi) = outer.iter().fold((outer[0], outer[0]), |(a, c), p| {
            (ddc_geom::v2(a.x.min(p.x), a.y.min(p.y)), ddc_geom::v2(c.x.max(p.x), c.y.max(p.y)))
        });
        // a side on the edge reaches a little past it, so the notch has no sliver of zero width
        const PAST: f64 = 0.01;
        let c = [
            if b[0] <= lo.x + 1e-9 { b[0] - PAST } else { b[0] },
            if b[1] >= hi.x - 1e-9 { b[1] + PAST } else { b[1] },
            if b[2] <= lo.y + 1e-9 { b[2] - PAST } else { b[2] },
            if b[3] >= hi.y - 1e-9 { b[3] + PAST } else { b[3] },
        ];
        let cut = vec![ddc_geom::v2(c[0], c[2]), ddc_geom::v2(c[1], c[2]), ddc_geom::v2(c[1], c[3]), ddc_geom::v2(c[0], c[3])];
        let host: Vec<Vec<ddc_geom::V2>> = rings.iter().map(|r| v(r)).collect();
        match ddc_geom::poly::subtract(&host, &[cut]).as_deref() {
            Some([(o, hs)]) => {
                let back = |r: &Vec<ddc_geom::V2>| r.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>();
                self.set_slab_boundary(slab, &back(o), &hs.iter().map(back).collect::<Vec<_>>())
            }
            _ => invalid(format!("a cut would split slab {slab}")),
        }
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
