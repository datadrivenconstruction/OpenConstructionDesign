// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What walls that run through each other give up: the one reader of tops, cores and priorities
//! behind quantities, bodies, drawings and exports.

use ddc_geom::arc::{Walls, CHORD_SAG};
use ddc_geom::crossing::{self, Cut, Wall};
use ddc_geom::layered::{Opening, Strip};
use ddc_geom::Tol;
use rusqlite::Connection;

use crate::{Error, Model};

/// The crossings of a level: the cuts of every wall, and the walls that have any.
#[derive(Default)]
pub(crate) struct Crossed<'a> {
    pub cuts: Vec<Vec<Cut>>,
    walls: Vec<Wall<'a>>,
    /// Place in `walls` of each wall of the level.
    at: Vec<Option<usize>>,
}

impl Crossed<'_> {
    /// Plan area at the foot and volume that each layer of wall `i` gives up outside its openings.
    pub fn removed(&self, i: usize, openings: &[Opening]) -> Option<Vec<(f64, f64)>> {
        let w = &self.walls[self.at[i]?];
        (!self.cuts[i].is_empty()).then(|| crossing::removed(w, &self.cuts[i], openings))
    }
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
    let mut out = Crossed { cuts: vec![vec![]; ids.len()], walls: vec![], at: vec![None; ids.len()] };
    let mut pairs = crossing::pairs(strips, bulges, Tol::default());
    pairs.retain(|&(i, j)| {
        let left = |p: &(usize, usize)| [(i, j), (j, i), (i, i), (j, j)].contains(p);
        !left_out.iter().any(left) && !joined.rings[i].is_empty() && !joined.rings[j].is_empty()
    });
    if pairs.is_empty() {
        return Ok(out);
    }
    let mut met: Vec<usize> = pairs.iter().flat_map(|p| [p.0, p.1]).collect();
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
    let pairs: Vec<(usize, usize)> = pairs.iter().filter_map(|&(i, j)| Some((at[i]?, at[j]?))).collect();
    let found = crossing::cuts(&walls, &pairs);
    for (i, k) in at.iter().enumerate() {
        if let Some(k) = k {
            out.cuts[i] = found[*k].clone();
        }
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
