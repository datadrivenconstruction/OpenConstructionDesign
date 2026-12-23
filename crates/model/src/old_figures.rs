// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A project whose stored figures another version computed: opening computes nothing. The first
//! full recompute, asked for or made by an edit, keeps the old figures in its undo step and
//! says what it changed.

use std::collections::BTreeMap;

use rusqlite::{types::Value, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Model};

/// In the undo commands of the step that replaced old figures: undoing it computes nothing.
const MARK: &str = "DELETE FROM wall_qty WHERE 'old figures'='old figures'";

/// Journal kind of [`Model::recalculate`].
pub(crate) const RECALC_KIND: &str = "recalculate";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum QtyMeasure {
    Area,
    Volume,
    Length,
    Surface,
    Perimeter,
    Count,
}

/// One quantity of one element that is not what the file had.
#[derive(Clone, Debug, PartialEq)]
pub struct QtyChange {
    pub kind: String,
    pub id: i64,
    pub measure: QtyMeasure,
    pub old: f64,
    pub new: f64,
}

/// What the recompute that replaced old figures changed.
#[derive(Clone, Debug, Default)]
pub struct Refigured {
    pub changes: Vec<QtyChange>,
    /// Authored elements (table, row) it moved.
    pub moved: Vec<(String, i64)>,
}

use QtyMeasure::{Area, Count, Length, Perimeter, Surface, Volume};

/// (table, query of kind, id and the values, what the values are). A layered element has one row
/// per layer: volumes add up, the face of the element does not.
const QUERIES: &[(&str, &str, &[QtyMeasure])] = &[
    ("wall_qty", "SELECT 'wall', wall, SUM(plan_area), SUM(volume) FROM wall_qty GROUP BY wall", &[Area, Volume]),
    ("room_qty", "SELECT 'room', room, area, perimeter, volume FROM room_qty", &[Area, Perimeter, Volume]),
    ("slab_qty", "SELECT 'slab', slab, MAX(area), SUM(volume) FROM slab_qty GROUP BY slab", &[Area, Volume]),
    ("roof_qty", "SELECT 'roof', roof, MAX(area), SUM(volume) FROM roof_qty GROUP BY roof", &[Area, Volume]),
    ("ceiling_qty", "SELECT 'ceiling', ceiling, MAX(area), SUM(volume) FROM ceiling_qty GROUP BY ceiling", &[Area, Volume]),
    ("member_qty", "SELECT kind, ref, length, volume, surface FROM member_qty", &[Length, Volume, Surface]),
    ("struct_qty", "SELECT kind, ref, SUM(length), SUM(volume), SUM(area) FROM struct_qty GROUP BY kind, ref", &[Length, Volume, Area]),
    ("stair_qty", "SELECT 'stair', stair, volume, risers, treads FROM stair_qty", &[Volume, Count, Count]),
    ("railing_qty", "SELECT 'railing', railing, length, volume, posts, balusters FROM railing_qty", &[Length, Volume, Count, Count]),
    ("comp_qty", "SELECT 'comp', comp, volume, surface FROM comp_qty", &[Volume, Surface]),
    ("solid_qty", "SELECT 'solid', solid, net_volume, area FROM solid_qty", &[Volume, Area]),
    ("mass_qty", "SELECT 'mass', mass, SUM(area) FROM mass_qty GROUP BY mass", &[Area]),
];

/// Authored tables a recompute writes: walls follow their tops, supports follow their hosts.
const FOLLOWERS: &[&str] = &["wall", "iso_footing", "brace", "truss", "beam_system"];

type Totals = BTreeMap<(usize, String, i64, QtyMeasure, usize), f64>;
type Rows = BTreeMap<(&'static str, i64), Vec<Value>>;

fn totals(db: &Connection) -> Result<Totals, Error> {
    let mut out = Totals::new();
    for (q, (_, sql, measures)) in QUERIES.iter().enumerate() {
        let mut st = db.prepare(sql)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let (kind, id): (String, i64) = (r.get(0)?, r.get(1)?);
            for (i, m) in measures.iter().enumerate() {
                let v = r.get::<_, Option<f64>>(i + 2)?.unwrap_or(0.0);
                out.insert((q, kind.clone(), id, *m, i), v);
            }
        }
    }
    Ok(out)
}

fn followers(db: &Connection) -> Result<Rows, Error> {
    let mut out = Rows::new();
    for t in FOLLOWERS {
        let mut st = db.prepare(&format!("SELECT rowid, * FROM {t}"))?;
        let n = st.column_count();
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            out.insert((*t, r.get(0)?), (1..n).map(|i| r.get(i)).collect::<Result<_, _>>()?);
        }
    }
    Ok(out)
}

/// Under this a change does not show in any schedule.
const SEEN: f64 = 0.005;

fn changes(old: &Totals, new: &Totals) -> Vec<QtyChange> {
    let keys: std::collections::BTreeSet<_> = old.keys().chain(new.keys()).collect();
    let mut out: Vec<QtyChange> = keys
        .into_iter()
        .filter_map(|k| {
            let (a, b) = (old.get(k).copied().unwrap_or(0.0), new.get(k).copied().unwrap_or(0.0));
            let change = QtyChange { kind: k.1.clone(), id: k.2, measure: k.3, old: a, new: b };
            ((a - b).abs() >= SEEN).then_some(change)
        })
        .collect();
    out.sort_by(|a, b| (b.new - b.old).abs().total_cmp(&(a.new - a.old).abs()));
    out
}

/// The figures and followers as they are before a recompute.
pub(crate) struct Before {
    totals: Totals,
    followers: Rows,
    undo: Inv,
}

pub(crate) fn before(db: &Connection) -> Result<Before, Error> {
    let mut undo = Inv::default();
    for (i, (t, ..)) in QUERIES.iter().enumerate() {
        let clear = if i == 0 { MARK.to_string() } else { format!("DELETE FROM {t} WHERE 1") };
        undo = undo.sql(&clear, vec![]).restore_where(db, t, "1", &[])?;
    }
    Ok(Before { totals: totals(db)?, followers: followers(db)?, undo })
}

/// After the recompute: what it changed, and the commands that bring the old figures back.
pub(crate) fn after(db: &Connection, b: Before) -> Result<(Refigured, Inv), Error> {
    let now = followers(db)?;
    let moved = b
        .followers
        .iter()
        .filter(|(k, v)| now.get(k).is_some_and(|n| n != *v))
        .map(|((t, id), _)| (t.to_string(), *id))
        .collect();
    Ok((Refigured { changes: changes(&b.totals, &totals(db)?), moved }, b.undo))
}

pub(crate) fn replaced_old(undo: &str) -> bool {
    undo.contains("'old figures'='old figures'")
}

/// Whether the file has stored figures at all.
pub(crate) fn has_figures(db: &Connection) -> Result<bool, Error> {
    for (t, ..) in QUERIES {
        if db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {t})"), [], |r| r.get(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a later version than this one saved the file.
pub(crate) fn newer(db: &Connection) -> Result<bool, Error> {
    let who: Option<String> = db
        .query_row("SELECT value FROM meta WHERE key=?1", [crate::finite::WRITER_KEY], |r| r.get(0))
        .optional()?;
    let ver = |s: &str| -> Vec<u32> {
        s.split(['.', '-', '+']).take(3).filter_map(|p| p.parse().ok()).collect()
    };
    Ok(who
        .as_deref()
        .and_then(|w| w.strip_prefix("ddc "))
        .is_some_and(|v| ver(v) > ver(env!("CARGO_PKG_VERSION"))))
}

impl Model {
    /// The stored figures are of an earlier version and nothing has replaced them.
    pub fn old_figures(&self) -> bool {
        self.regen.stale
    }

    /// A later version of the program saved this file.
    pub fn newer_file(&self) -> bool {
        newer(&self.db).unwrap_or(false)
    }

    /// Recomputes the whole model as one step that can be undone.
    pub fn recalculate(&mut self) -> Result<(), Error> {
        self.regen.full_next();
        self.op(RECALC_KIND, |_| Ok(((), 0, Inv::default())))
    }

    /// What the recompute that replaced old figures changed; said once.
    pub fn take_refigured(&mut self) -> Option<Refigured> {
        self.regen.report.take()
    }
}
