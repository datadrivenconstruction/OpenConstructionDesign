// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What walls that run through each other give up: the one reader of tops, cores and priorities
//! behind quantities, bodies, drawings and exports.

use ddc_geom::arc::{Walls, CHORD_SAG};
use ddc_geom::crossing::{self, Cut, Wall};
use ddc_geom::layered::{Opening, Strip};
use ddc_geom::Tol;
use rusqlite::Connection;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use crate::{Error, Model};

/// The crossings of a level: the cuts of every wall, and the walls that have any. The openings
/// that reach into the piece between three or more walls cut like a wall does.
#[derive(Default)]
pub(crate) struct Crossed<'a> {
    /// Those of crossing walls first, `through` of them, then those of openings.
    pub cuts: Vec<Vec<Cut>>,
    through: Vec<usize>,
    /// Openings that reach into a joint piece, with their wall.
    doors: Vec<(usize, Opening)>,
    walls: Vec<Wall<'a>>,
    /// Place in `walls` of each wall of the level.
    at: Vec<Option<usize>>,
}

impl Crossed<'_> {
    /// Plan area at the foot and volume that each layer of wall `i` gives up outside its openings.
    pub fn removed(&self, i: usize, openings: &[Opening]) -> Option<Vec<(f64, f64)>> {
        let w = &self.walls[self.at[i]?];
        let (cuts, n) = (&self.cuts[i], self.through[i]);
        if cuts.is_empty() {
            return None;
        }
        let mut out = crossing::removed(w, cuts, openings);
        if n < cuts.len() {
            // an opening leaves the plan area as it is
            for (o, plan) in out.iter_mut().zip(crossing::removed(w, &cuts[..n], openings)) {
                o.0 = plan.0;
            }
        }
        Some(out)
    }

    /// Volume the openings of other walls at a joint take from wall `i`.
    pub fn taken_by_doors(&self, i: usize, openings: &[Opening]) -> Option<f64> {
        let (cuts, n) = (&self.cuts[i], self.through[i]);
        let w = &self.walls[self.at[i].filter(|_| n < cuts.len())?];
        let sum = |c: &[Cut]| crossing::removed(w, c, openings).iter().map(|v| v.1).sum::<f64>();
        Some(sum(cuts) - sum(&cuts[..n]))
    }

    /// What the openings of wall `i` do not take from its layers though their full box is counted.
    pub fn displaced(&self, i: usize) -> Option<Vec<f64>> {
        let w = &self.walls[self.at[i]?];
        let own = self.doors.iter().filter(|d| d.0 == i).map(|d| crossing::displaced(w, &d.1));
        own.reduce(|a, b| a.iter().zip(&b).map(|(x, y)| x + y).collect())
    }
}

/// An opening that reaches into the piece between walls, and the walls beside that piece.
struct Door {
    wall: usize,
    opening: Opening,
    others: BTreeSet<usize>,
}

fn doors(db: &Connection, ids: &[i64], strips: &[Strip], bulges: &[f64], joined: &Walls) -> Result<Vec<Door>, Error> {
    let beside = crossing::beside_fillers(strips, bulges, &joined.fillers, Tol::default());
    let mut found: BTreeMap<(usize, i64), Door> = BTreeMap::new();
    let mut openings: BTreeMap<usize, Vec<(i64, Opening)>> = BTreeMap::new();
    for near in beside.chunk_by(|a, b| a.0 == b.0) {
        for &(f, w) in near {
            if let Entry::Vacant(e) = openings.entry(w) {
                e.insert(crate::walls::plain_openings(db, ids[w])?);
            }
            for (id, o) in &openings[&w] {
                if o.width > 0.0 && o.height > 0.0 && crossing::reaches(&strips[w], o, &joined.fillers[f]) {
                    let door = found.entry((w, *id)).or_insert(Door { wall: w, opening: *o, others: BTreeSet::new() });
                    door.others.extend(near.iter().map(|n| n.1).filter(|&n| n != w));
                }
            }
        }
    }
    Ok(found.into_values().collect())
}

/// The crossings of a level, in the order of `ids`. `joined` is the finished joint of `strips`,
/// `left_out` the walls it could not join. A leaning or stacked wall, and one the user took out
/// of the joints at both ends, neither cuts nor is cut.
pub(crate) fn crossed<'a>(
    db: &Connection,
    ids: &[i64],
    strips: &'a [Strip],
    bulges: &[f64],
    joined: &Walls,
    left_out: &[(usize, usize)],
) -> Result<Crossed<'a>, Error> {
    let n = ids.len();
    let mut out = Crossed { cuts: vec![vec![]; n], through: vec![0; n], doors: vec![], walls: vec![], at: vec![None; n] };
    let mut pairs = crossing::pairs(strips, bulges, Tol::default());
    pairs.retain(|&(i, j)| {
        let left = |p: &(usize, usize)| [(i, j), (j, i), (i, i), (j, j)].contains(p);
        !left_out.iter().any(left) && !joined.rings[i].is_empty() && !joined.rings[j].is_empty()
    });
    let doors = doors(db, ids, strips, bulges, joined)?;
    if pairs.is_empty() && doors.is_empty() {
        return Ok(out);
    }
    let mut met: Vec<usize> = pairs.iter().flat_map(|p| [p.0, p.1]).collect();
    met.extend(doors.iter().flat_map(|d| d.others.iter().copied().chain([d.wall])));
    met.sort_unstable();
    met.dedup();
    let met_ids: Vec<i64> = met.iter().map(|&i| ids[i]).collect();
    let prefs = crate::wall_edit::join_prefs(db, &met_ids)?;
    let mut shapes = crate::cuts::Shapes::default();
    let (mut at, mut walls) = (vec![None; ids.len()], vec![]);
    for (&i, pref) in met.iter().zip(&prefs) {
        let (id, s) = (ids[i], &strips[i]);
        let (wtype, height, top, core): (i64, f64, Option<String>, Option<String>) = db
            .prepare_cached("SELECT wtype,height,top_profile,top_core FROM wall WHERE id=?1")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        if pref.iter().all(|p| p.is_some_and(|p| !p.allowed))
            || !crate::walls::effective_lean(db, id, top.is_some())?.is_plain()
            || crate::wall_edit::wall_tiers(db, id, height)?.is_some()
        {
            continue;
        }
        let line = |t: Option<String>| t.as_deref().and_then(crate::walls::parse_top_profile);
        let top = line(top);
        let core = top.as_ref().and(line(core));
        let is_core = match core {
            Some(_) => crate::layer_core::wall_core(db, wtype)?,
            None => vec![],
        };
        let mut rings: Vec<Vec<Vec<ddc_geom::V2>>> =
            joined.rings[i].iter().map(|l| l.iter().map(|r| r.tessellate(CHORD_SAG)).collect()).collect();
        for (f, o) in joined.fillers.iter().zip(&joined.filler_owners).filter(|(_, o)| o.0 == i) {
            if let Some(l) = rings.get_mut(o.1) {
                l.push(f.clone());
            }
        }
        at[i] = Some(walls.len());
        walls.push(Wall {
            id,
            strip: s,
            bulge: bulges[i],
            priority: crate::wall_edit::layer_meta(db, wtype)?.iter().map(|m| m.2).collect(),
            tops: (0..rings.len())
                .map(|k| if is_core.get(k) == Some(&true) { core.clone() } else { top.clone() })
                .collect(),
            rings,
            foot: match bulges[i] == 0.0 {
                true => crate::cuts::base_profile(db, &mut shapes, id)?,
                false => None,
            },
        });
    }
    let placed: Vec<(usize, usize)> = pairs.iter().filter_map(|&(i, j)| Some((at[i]?, at[j]?))).collect();
    let found = crossing::cuts(&walls, &placed);
    for (i, k) in at.iter().enumerate() {
        if let Some(k) = k {
            out.cuts[i] = found[*k].clone();
            out.through[i] = out.cuts[i].len();
        }
    }
    for d in doors {
        let Some(from) = at[d.wall] else { continue };
        for i in d.others {
            // in a crossing the rank decides whose opening goes through
            let crosses = pairs.contains(&(i.min(d.wall), i.max(d.wall)));
            if let Some(k) = at[i].filter(|_| !crosses) {
                out.cuts[i].extend(crossing::opened(&walls[from], &d.opening, &walls[k]));
            }
        }
        out.doors.push((d.wall, d.opening));
    }
    (out.walls, out.at) = (walls, at);
    Ok(out)
}

impl Model {
    /// What each wall of a level gives up to the walls that run through it, for the joint
    /// [`crate::join_tolerant`] made of `strips` and the pairs it left out. In the order of `ids`.
    pub fn crossing_cuts(
        &self,
        ids: &[i64],
        strips: &[Strip],
        bulges: &[f64],
        joined: &Walls,
        left_out: &[(usize, usize)],
    ) -> Result<Vec<Vec<Cut>>, Error> {
        Ok(crossed(&self.db, ids, strips, bulges, joined, left_out)?.cuts)
    }
}
