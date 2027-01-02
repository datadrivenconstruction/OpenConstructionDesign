// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Properties an earlier reader stored as other numbers than this one reads: the value here, the
//! last import's and those of open conflicts are put into today's unit before the merge compares.

use std::sync::Arc;

use rusqlite::types::Value as Sql;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as J;

use super::merge::Merge;
use super::{dec, enc, same_value, Bv};
use crate::{Error, Snapshots};

/// A property of the file as the earlier reader stored it and as it is read now.
#[derive(Clone, Debug, PartialEq)]
pub struct Restate {
    /// Without `p:`.
    pub key: String,
    pub was: J,
    pub was_unit: String,
    pub now: J,
    pub now_unit: String,
    /// now = was * k + off
    pub k: f64,
    pub off: f64,
}

impl Restate {
    /// `v`, held in the earlier unit, in today's; None for a text that is not made of numbers.
    fn at(&self, v: &J) -> Option<J> {
        if same_value(v, &self.was) {
            return Some(self.now.clone());
        }
        // 11 digits: the factor is the quotient of two rounded readings
        let to = |x: f64| -> f64 {
            if self.k == 1.0 && self.off == 0.0 {
                return x;
            }
            let y = x * self.k + self.off;
            format!("{y:.10e}").parse().unwrap_or(y)
        };
        match v {
            J::Number(n) => serde_json::Number::from_f64(to(n.as_f64()?)).map(J::Number),
            J::String(s) => {
                let sep = if s.contains("..") { ".." } else { "; " };
                let xs: Option<Vec<String>> = s
                    .split(sep)
                    .map(|x| x.parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| to(x).to_string()))
                    .collect();
                xs.map(|x| J::String(x.join(sep)))
            }
            _ => None,
        }
    }
}

impl Merge {
    /// Restates the properties `list` of the linked element (`id` <= 0: deleted here). True: a
    /// value of the row was rewritten.
    pub fn restate(
        &mut self,
        db: &Connection,
        snaps: &mut Snapshots,
        (guid, kind, id): (&str, &str, i64),
        list: &[Restate],
    ) -> Result<bool, Error> {
        self.begin(db, snaps)?;
        let mut base = self.old(db, guid)?.map(|b| (*b).clone());
        let source = self.source().to_string();
        let open: Vec<(i64, String, [String; 3])> = db
            .prepare_cached("SELECT id, field, base, mine, theirs FROM src_conflict WHERE source=?1 AND guid=?2")?
            .query_map(params![source, guid], |r| Ok((r.get(0)?, r.get(1)?, [r.get(2)?, r.get(3)?, r.get(4)?])))?
            .collect::<Result<_, _>>()?;
        if id > 0 {
            snaps.save(db, "prop", "ref", id)?;
        }
        let mut wrote = false;
        for p in list {
            let field = format!("p:{}", p.key);
            let here: Option<(Sql, String)> = db
                .prepare_cached("SELECT value, unit FROM prop WHERE kind=?1 AND ref=?2 AND key=?3")?
                .query_row(params![kind, id, p.key], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            // a unit given here is not the earlier reader's: that value says what it is
            let here = here.filter(|h| h.1 == p.was_unit).map(|h| enc(&h.0));
            let mut moved = None;
            if let Some((v, n)) = here.and_then(|v| p.at(&v).map(|n| (v, n))) {
                if let Some(val) = dec(&n) {
                    db.prepare_cached("UPDATE prop SET value=?4, unit=?5 WHERE kind=?1 AND ref=?2 AND key=?3")?
                        .execute(params![kind, id, p.key, val, p.now_unit])?;
                    wrote = true;
                    moved = Some((v, n));
                }
            }
            if let Some(b) = &mut base {
                let now = match b.get(&field) {
                    Some(Bv::Val(v)) => p.at(v),
                    Some(h) if h.same(&p.was) => Some(p.now.clone()),
                    // the file has changed since, the value here has not
                    Some(h) => moved.filter(|m| h.same(&m.0)).map(|m| m.1),
                    None => None,
                };
                if let Some(v) = now {
                    b.vals.insert(field.clone(), v);
                }
            }
            for (cid, _, said) in open.iter().filter(|c| c.1 == field) {
                let now = said.clone().map(|t| {
                    let v: Option<J> = serde_json::from_str(&t).ok();
                    v.and_then(|v| p.at(&v)).map_or(t, |v| v.to_string())
                });
                snaps.save(db, "src_conflict", "id", *cid)?;
                db.prepare_cached("UPDATE src_conflict SET base=?2, mine=?3, theirs=?4 WHERE id=?1")?
                    .execute(params![cid, now[0], now[1], now[2]])?;
            }
        }
        self.keep_old(guid, base.map(Arc::new));
        Ok(wrote)
    }
}
