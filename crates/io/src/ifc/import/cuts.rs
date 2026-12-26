// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Openings of this exporter that stand for a cut by a joined element or void form
//! (`export::cuts`): they come back as the join, not as an opening of a wall or a hole of a slab.

use std::collections::{HashMap, HashSet};

use ddc_geom::v3;
use ddc_model::{Error, Form, MassSpec, Snapshots};
use rusqlite::{params, Connection, OptionalExtension};

use super::{product_mesh, pset, Entity, PLevel, PMass, PProp, Plan, Rd, Why};
use crate::ifc::export::cuts::{size_of, Mark, FORM_SET};

/// `ext_part` keys: a cut read as a join, and an opening with our tag read as an opening.
const JOINED: &str = "cut|";
pub(in crate::ifc) const OPEN: &str = "cut!";
/// Kinds a join can hold.
const KINDS: [&str; 7] = ["wall", "slab", "roof", "col", "beam", "mass", "curtain_wall"];

/// A cut of the plan: the element that is cut (kind, plan index), GlobalId of what cuts it and of
/// the opening.
#[derive(Debug, Clone, PartialEq)]
pub struct PCut {
    pub host: (&'static str, usize),
    pub by: String,
    pub opening: String,
}

/// What cuts, and its form when it is a void form.
pub(super) struct Read {
    pub by: String,
    pub form: Option<PMass>,
}

/// The cut the opening `e` stands for. `None`: an opening like any other; `Err`: it was one of
/// ours, and what it says no longer holds.
pub(super) fn read(
    rd: &mut Rd,
    props: &HashMap<u32, Vec<u32>>,
    levels: &[PLevel],
    id: u32,
    e: &Entity,
    known: &mut dyn FnMut(&str) -> bool,
) -> Option<Result<Read, Why>> {
    let mark = Mark::parse(Rd::arg(e, 7).as_str()?)?;
    Some(read_marked(rd, props, levels, id, e, known, mark))
}

fn read_marked(
    rd: &mut Rd,
    props: &HashMap<u32, Vec<u32>>,
    levels: &[PLevel],
    id: u32,
    e: &Entity,
    known: &mut dyn FnMut(&str) -> bool,
    mark: Mark,
) -> Result<Read, Why> {
    let (m, _) = product_mesh(rd, e)?;
    let at = |i: u32| m.p.get(i as usize).map(|p| v3(p[0], p[1], p[2]));
    let size = size_of(m.t.iter().filter_map(|t| Some([at(t[0])?, at(t[1])?, at(t[2])?])));
    if !size.is_some_and(|s| mark.fits(&s)) {
        return Err("the cut of a joined element was changed by another program: read as an opening");
    }
    if let Some(kv) = pset(rd.f, props, id, FORM_SET) {
        let bad = "bad DDC_MassForm of a cut: read as an opening";
        let def = kv.get("Definition").ok_or(bad)?;
        let form = Form::from_json(&serde_json::from_str(def).map_err(|_| bad)?).map_err(|_| bad)?;
        form.eval().map_err(|_| bad)?;
        let z: f64 = kv.get("Elevation").and_then(|v| v.parse().ok()).ok_or(bad)?;
        let level = levels.iter().position(|l| (l.elevation - z).abs() <= 1e-4).ok_or(bad)?;
        let spec = MassSpec {
            level: 0,
            name: kv.get("Name").cloned().unwrap_or_default(),
            void: true,
            inplace: kv.get("Use").is_some_and(|u| u == "in-place"),
            form,
        };
        return Ok(Read { by: mark.by, form: Some(PMass { level, spec }) });
    }
    if !known(&mark.by) {
        return Err("the element that makes a cut is not in the file: read as an opening");
    }
    Ok(Read { by: mark.by, form: None })
}

/// Cuts the last import of `source` read: (GlobalId of the host, of what cuts it).
pub(super) fn last(db: &Connection, source: &str) -> Result<HashSet<(String, String)>, Error> {
    let mut st = db.prepare("SELECT parent, substr(part, 5) FROM ext_part WHERE source=?1 AND substr(part, 1, 4)=?2")?;
    let rows = st.query_map([source, JOINED], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

type Elems<'a> = HashMap<(&'static str, usize), (&'a str, &'a [PProp])>;

/// Joins for the cuts of the plan. A join taken away here since the `last` import stays away;
/// one whose opening left the file goes.
pub(super) fn commit(
    db: &Connection,
    snaps: &mut Snapshots,
    source: &str,
    pl: &Plan,
    elems: &Elems,
    last: &HashSet<(String, String)>,
    warnings: &mut Vec<String>,
) -> Result<(), Error> {
    if last.is_empty() && pl.cuts.is_empty() && pl.open_cuts.is_empty() {
        return Ok(());
    }
    snaps.watermark(db, "ext_part")?;
    let old: Vec<i64> = db
        .prepare("SELECT rowid FROM ext_part WHERE source=?1 AND substr(part, 1, 4) IN (?2, ?3)")?
        .query_map([source, JOINED, OPEN], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for r in old {
        snaps.save(db, "ext_part", "rowid", r)?;
        db.execute("DELETE FROM ext_part WHERE rowid=?1", [r])?;
    }
    let keep = |parent: &str, part: &str, guid: &str| {
        let q = "INSERT OR REPLACE INTO ext_part(source,parent,part,guid) VALUES (?1,?2,?3,?4)";
        db.prepare_cached(q)?.execute(params![source, parent, part, guid]).map(|_| ())
    };
    for g in &pl.open_cuts {
        keep(g, OPEN, g)?;
    }
    let link = |g: &str| -> Result<Option<(String, i64)>, Error> {
        Ok(db
            .prepare_cached("SELECT kind, ref FROM ext_ref WHERE source=?1 AND guid=?2")?
            .query_row([source, g], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    };
    let alive = |(k, id): &(String, i64)| -> Result<bool, Error> {
        Ok(db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {k} WHERE id=?1)"), [id], |r| r.get(0))?)
    };
    let joined = |a: &(String, i64), b: &(String, i64)| -> Result<Vec<i64>, Error> {
        let q = "SELECT rowid FROM geom_join WHERE (winner_kind=?1 AND winner=?2 AND loser_kind=?3 AND loser=?4) \
                 OR (winner_kind=?3 AND winner=?4 AND loser_kind=?1 AND loser=?2)";
        let mut st = db.prepare_cached(q)?;
        let rows = st.query_map(params![a.0, a.1, b.0, b.1], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    let mut now: HashSet<(String, String)> = HashSet::new();
    for c in &pl.cuts {
        let Some((host, _)) = elems.get(&c.host).copied().filter(|e| !e.0.is_empty()) else { continue };
        let pair = (host.to_string(), c.by.clone());
        keep(host, &format!("{JOINED}{}", c.by), &c.opening)?;
        let was = last.contains(&pair);
        now.insert(pair);
        if was {
            continue;
        }
        let (Some(h), Some(b)) = (link(host)?, link(&c.by)?) else {
            warnings.push(format!("{host}: the element {} that cuts it was not read, the cut is left out", c.by));
            continue;
        };
        if !KINDS.contains(&h.0.as_str()) || !KINDS.contains(&b.0.as_str()) {
            warnings.push(format!("{host}: the cut by {} is left out, a {} cannot be joined to a {}", c.by, b.0, h.0));
            continue;
        }
        // deleted here: the cut went with it
        if !alive(&h)? || !alive(&b)? || !joined(&h, &b)?.is_empty() {
            continue;
        }
        snaps.watermark(db, "geom_join")?;
        db.prepare_cached("INSERT INTO geom_join(winner_kind,winner,loser_kind,loser) VALUES (?1,?2,?3,?4)")?
            .execute(params![b.0, b.1, h.0, h.1])?;
    }
    for (host, by) in last.difference(&now) {
        let (Some(h), Some(b)) = (link(host)?, link(by)?) else { continue };
        for r in joined(&h, &b)? {
            snaps.watermark(db, "geom_join")?;
            snaps.save(db, "geom_join", "rowid", r)?;
            db.execute("DELETE FROM geom_join WHERE rowid=?1", [r])?;
        }
    }
    Ok(())
}
