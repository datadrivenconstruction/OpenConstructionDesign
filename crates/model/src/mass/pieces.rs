// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What each joined element or void form takes from the elements it cuts, as bodies: an exchange
//! file keeps the element whole and holds the cut beside it.

use super::*;

/// The part of `host` that `by` takes. The pieces of one host do not overlap: a place two
/// elements cut belongs to the first.
#[derive(Clone, Debug)]
pub struct CutPiece {
    pub host: (String, i64),
    pub by: (String, i64),
    /// `by` is a void form.
    pub void: bool,
    /// Closed bodies inside the host.
    pub bodies: Vec<Body>,
}

#[derive(Clone, Debug, Default)]
pub struct CutPieces {
    pub pieces: Vec<CutPiece>,
    /// Hosts whose cut could not be made exactly.
    pub failed: Vec<(String, i64)>,
}

impl Model {
    /// Cuts by joins and void forms in the elements of `kinds`; the holes of placed components
    /// are not among them. A place several elements cut goes to the one of least `rank`, so the
    /// pieces do not depend on the order in which the joins were made.
    pub fn cut_pieces(&self, kinds: &[&str], rank: &mut dyn FnMut(&str, i64) -> String) -> Result<CutPieces, Error> {
        let db = &self.db;
        let mut bulk = Bulk::many();
        let mut out = CutPieces::default();
        let mut seen = HashSet::new();
        for (w, l) in join_rows(db)? {
            if w.0 == "comp" {
                continue;
            }
            let host = if is_void(db, &l.0, l.1)? { w } else { l };
            if !kinds.contains(&host.0.as_str()) || !seen.insert(host.clone()) {
                continue;
            }
            let made = pieces_of(db, &host, rank, &mut bulk);
            not_stopped()?;
            match made {
                Ok(Some(p)) => out.pieces.extend(p),
                Ok(None) | Err(_) => out.failed.push(host),
            }
        }
        out.pieces.sort_by(|a, b| a.host.cmp(&b.host));
        out.failed.sort();
        Ok(out)
    }
}

/// `None`: the parts do not add up to the whole.
fn pieces_of(
    db: &Connection,
    host: &(String, i64),
    rank: &mut dyn FnMut(&str, i64) -> String,
    bulk: &mut Bulk,
) -> Result<Option<Vec<CutPiece>>, Error> {
    let mut parts: Vec<Body> = element_parts_in(db, &host.0, host.1, bulk)?.into_iter().map(|p| p.1).collect();
    let (holes, mut cutters): (Vec<_>, Vec<_>) = cutters_in(db, &host.0, host.1, bulk)?.into_iter().partition(|c| c.0 == "comp");
    for (k, i) in holes {
        for (_, t) in element_parts_in(db, &k, i, bulk)? {
            for b in &mut parts {
                *b = b.subtract(&t, TOL);
            }
        }
    }
    cutters.sort_by_cached_key(|(k, i)| rank(k, *i));
    let mut out = vec![];
    for by in cutters {
        let mut bodies: Vec<Body> = vec![];
        for (_, t) in element_parts_in(db, &by.0, by.1, bulk)? {
            for b in parts.iter_mut().filter(|b| !b.is_empty()) {
                let (piece, rest) = (b.intersect(&t, TOL), b.subtract(&t, TOL));
                not_stopped()?;
                let (was, v) = (b.volume(), piece.volume());
                if (was - rest.volume() - v).abs() > 1e-4 * v.abs() + 1e-7 {
                    return Ok(None);
                }
                if v <= 1e-9 {
                    continue;
                }
                *b = rest;
                add(&mut bodies, piece);
            }
        }
        if !bodies.is_empty() {
            let void = is_void(db, &by.0, by.1)?;
            out.push(CutPiece { host: host.clone(), by, void, bodies });
        }
    }
    Ok(Some(out))
}

/// Joins `piece` to the last body where they touch, so that layers leave no faces inside a cut.
fn add(bodies: &mut Vec<Body>, piece: Body) {
    if let Some(last) = bodies.last_mut() {
        let both = last.union(&piece, TOL);
        let want = last.volume() + piece.volume();
        if (both.volume() - want).abs() <= 1e-6 * want && both.check_closed(TOL).is_ok() {
            *last = both;
            return;
        }
    }
    bodies.push(piece);
}
