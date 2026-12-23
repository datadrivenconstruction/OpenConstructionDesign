// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a recompute by newer rules changed in the stored quantities.

use std::collections::BTreeMap;

use rusqlite::Connection;

use crate::Error;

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

/// Under this a change does not show in any schedule.
const SEEN: f64 = 0.005;

use QtyMeasure::{Area, Count, Length, Perimeter, Surface, Volume};

/// (query of kind, id and the values; what the values are). A layered element has one row per
/// layer: volumes add up, the face of the element does not.
const QUERIES: &[(&str, &[QtyMeasure])] = &[
    ("SELECT 'wall', wall, SUM(plan_area), SUM(volume) FROM wall_qty GROUP BY wall", &[Area, Volume]),
    ("SELECT 'room', room, area, perimeter, volume FROM room_qty", &[Area, Perimeter, Volume]),
    ("SELECT 'slab', slab, MAX(area), SUM(volume) FROM slab_qty GROUP BY slab", &[Area, Volume]),
    ("SELECT 'roof', roof, MAX(area), SUM(volume) FROM roof_qty GROUP BY roof", &[Area, Volume]),
    ("SELECT 'ceiling', ceiling, MAX(area), SUM(volume) FROM ceiling_qty GROUP BY ceiling", &[Area, Volume]),
    ("SELECT kind, ref, length, volume, surface FROM member_qty", &[Length, Volume, Surface]),
    ("SELECT kind, ref, SUM(length), SUM(volume), SUM(area) FROM struct_qty GROUP BY kind, ref", &[Length, Volume, Area]),
    ("SELECT 'stair', stair, volume, risers, treads FROM stair_qty", &[Volume, Count, Count]),
    ("SELECT 'railing', railing, length, volume, posts, balusters FROM railing_qty", &[Length, Volume, Count, Count]),
    ("SELECT 'comp', comp, volume, surface FROM comp_qty", &[Volume, Surface]),
    ("SELECT 'solid', solid, net_volume, area FROM solid_qty", &[Volume, Area]),
    ("SELECT 'mass', mass, SUM(area) FROM mass_qty GROUP BY mass", &[Area]),
];

/// Keyed by query too: a member can have both a plain and a structural row.
pub(crate) type Totals = BTreeMap<(usize, String, i64, QtyMeasure, usize), f64>;

pub(crate) fn totals(db: &Connection) -> Result<Totals, Error> {
    let mut out = Totals::new();
    for (q, (sql, measures)) in QUERIES.iter().enumerate() {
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

/// Largest first.
pub(crate) fn changes(old: &Totals, new: &Totals) -> Vec<QtyChange> {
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
