// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What goes along with a move, for its preview: read with the functions the move itself uses.

use super::*;

/// An element outside a move that the move takes along.
#[derive(Clone, Debug, PartialEq)]
pub struct Along {
    pub target: Target,
    /// Ends of its axis before the move (project metres) and the shift of each; an element that
    /// goes as a whole has two equal shifts.
    pub axis: [P; 2],
    pub by: [P; 2],
    /// Rise of the whole element, and of its foot alone when the top stays.
    pub rise: f64,
    pub foot: f64,
}

impl Along {
    fn whole(target: Target, v: (f64, f64, f64)) -> Self {
        Along { target, axis: [(0.0, 0.0); 2], by: [(v.0, v.1); 2], rise: v.2, foot: 0.0 }
    }

    /// Shift of the plan point `p` of the element.
    pub fn shift(&self, p: P) -> P {
        let d = sub(self.axis[1], self.axis[0]);
        let l = dot(d, d);
        let t = if l < 1e-12 { 0.0 } else { (dot(sub(p, self.axis[0]), d) / l).clamp(0.0, 1.0) };
        add(scale(self.by[0], 1.0 - t), scale(self.by[1], t))
    }
}

fn ids(db: &Connection, sql: &str, host: i64) -> Result<Vec<i64>, Error> {
    let mut st = db.prepare_cached(sql)?;
    let v = st.query_map([host], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// A floor of the selection and what stands on it.
struct Floor {
    /// Heights of the other levels over its own: onto one of them the floor goes alone.
    steps: Vec<f64>,
    walls: Vec<crate::floor_follow::Standing>,
    cols: Vec<crate::floor_follow::StandingColumn>,
}

/// What goes along with a selection, read from the model once; [`GoesWith::at`] places it for
/// any shift without reading again.
pub struct GoesWith {
    joined: Vec<JoinedEnd>,
    /// Axes before the move of the walls in `joined`; true: a wall of the selection.
    axes: HashMap<i64, (P, P, bool)>,
    carried: Vec<beams::Carried>,
    hosted: Vec<Target>,
    floors: Vec<Floor>,
    /// Elements beyond the limit, left out of everything above.
    pub left: usize,
}

impl GoesWith {
    /// Places after a move by `v`. A move that would be refused for one of them is refused here.
    pub fn at(&self, v: (f64, f64, f64)) -> Result<Vec<Along>, Error> {
        let flat = (v.0, v.1);
        Xf::translate(flat).checked()?;
        let mut out: Vec<Along> = vec![];
        if len(flat) > 1e-9 {
            let go = |&(a, b, own): &(P, P, bool)| if own { (add(a, flat), add(b, flat)) } else { (a, b) };
            let mut now: HashMap<i64, (P, P)> = self.axes.iter().map(|(w, r)| (*w, go(r))).collect();
            follow_ends(&mut now, &self.joined, flat)?;
            for (w, &(a, b, own)) in &self.axes {
                let by = [sub(now[w].0, a), sub(now[w].1, b)];
                if !own && len(by[0]) + len(by[1]) > 1e-9 {
                    out.push(Along { target: Target::Wall(*w), axis: [a, b], by, rise: 0.0, foot: 0.0 });
                }
            }
            for (b, was, now) in beams::follow_ends_of(&self.carried, flat)? {
                let by = [sub(now[0], was[0]), sub(now[1], was[1])];
                out.push(Along { target: Target::Beam(b), axis: was, by, rise: 0.0, foot: 0.0 });
            }
            out.sort_by_key(|a| order(&a.target));
        }
        out.extend(self.hosted.iter().map(|t| Along::whole(*t, v)));
        if v.2.abs() > 1e-9 {
            for f in self.floors.iter().filter(|f| !z::lands_on(&f.steps, v.2)) {
                let walls = f.walls.iter().filter(|w| w.after(v.2).is_some()).map(|w| Target::Wall(w.wall));
                let cols = f.cols.iter().filter(|c| c.after(v.2).is_some()).map(|c| Target::Column(c.col));
                for t in walls.chain(cols) {
                    // a joined wall can stand on the floor as well
                    match out.iter_mut().find(|a| a.target == t) {
                        Some(a) => a.foot = v.2,
                        None => out.push(Along { foot: v.2, ..Along::whole(t, (0.0, 0.0, 0.0)) }),
                    }
                }
            }
        }
        Ok(out)
    }
}

/// The fixed order in which the limit takes the elements: by kind, then by id.
fn order(t: &Target) -> (u8, i64) {
    match *t {
        Target::Wall(i) => (0, i),
        Target::Beam(i) => (1, i),
        Target::Column(i) => (2, i),
        Target::Component(i) => (3, i),
        Target::Opening(i) => (4, i),
        Target::StripFooting(i) => (5, i),
        Target::Footing(i) => (6, i),
        _ => (7, 0),
    }
}

impl Model {
    /// Elements outside `ts` that go along when `ts` moves: walls joined to a moved wall, beams
    /// it or a moved column carries, what is hosted on `ts`, and the walls and columns on a
    /// lifted floor; at most `max` of them. Nothing is written.
    pub fn goes_with(&self, ts: &[Target], max: usize) -> Result<GoesWith, Error> {
        let _held = self.hold_groups()?;
        let db = &self.db;
        validate(db, ts)?;
        let picked: HashSet<Target> = ts.iter().copied().collect();
        let mut joined = joined_ends(db, ts)?;
        let mut carried = beams::carried(db, ts)?;
        let mut hosted = vec![];
        let (mut walls, mut cols) = (HashSet::new(), HashSet::new());
        for &t in &picked {
            hosted.extend(self.hung_on(t)?.into_iter().map(Target::Component));
            match t {
                Target::Wall(w) => {
                    walls.insert(w);
                    hosted.extend(ids(db, "SELECT id FROM opening WHERE wall=?1", w)?.into_iter().map(Target::Opening));
                    hosted.extend(ids(db, "SELECT id FROM strip_footing WHERE wall=?1", w)?.into_iter().map(Target::StripFooting));
                }
                Target::Column(c) => {
                    cols.insert(c);
                    hosted.extend(self.footings_of_column(c)?.into_iter().map(Target::Footing));
                }
                _ => {}
            }
        }
        hosted.retain(|t| !picked.contains(t));
        let mut floors = vec![];
        for t in ts {
            let Target::Slab(slab) = *t else { continue };
            let Some((level, was)) = crate::floor_follow::flat_at(db, slab)? else { continue };
            let note = &mut crate::floor_follow::FloorFollow::default();
            let on = crate::floor_follow::standing(db, slab, level, was, &walls, note)?;
            let mut posts = crate::floor_follow::standing_columns(db, slab, level, was, &cols)?;
            posts.retain(|c| !crate::group_guard::held("col", c.col));
            walls.extend(on.iter().map(|w| w.wall));
            cols.extend(posts.iter().map(|c| c.col));
            floors.push(Floor { steps: self.level_steps(level)?, walls: on, cols: posts });
        }

        let mut all: Vec<Target> = joined.iter().map(|j| Target::Wall(j.wall)).collect();
        all.extend(carried.iter().map(|c| Target::Beam(c.beam)));
        all.extend(&hosted);
        for f in &floors {
            all.extend(f.walls.iter().map(|w| Target::Wall(w.wall)));
            all.extend(f.cols.iter().map(|c| Target::Column(c.col)));
        }
        all.sort_unstable_by_key(order);
        all.dedup();
        let left = all.len().saturating_sub(max);
        all.truncate(max);
        let keep: HashSet<Target> = all.into_iter().collect();
        joined.retain(|j| keep.contains(&Target::Wall(j.wall)));
        carried.retain(|c| keep.contains(&Target::Beam(c.beam)));
        hosted.retain(|t| keep.contains(t));
        hosted.sort_unstable_by_key(order);
        for f in &mut floors {
            f.walls.retain(|w| keep.contains(&Target::Wall(w.wall)));
            f.cols.retain(|c| keep.contains(&Target::Column(c.col)));
        }

        let mut axes = HashMap::new();
        for w in joined.iter().flat_map(|j| std::iter::once(j.wall).chain(j.corner.map(|c| c.0))) {
            if let std::collections::hash_map::Entry::Vacant(e) = axes.entry(w) {
                let r = wall_row(db, w)?;
                e.insert((r.a, r.b, picked.contains(&Target::Wall(w))));
            }
        }
        Ok(GoesWith { joined, axes, carried, hosted, floors, left })
    }
}
