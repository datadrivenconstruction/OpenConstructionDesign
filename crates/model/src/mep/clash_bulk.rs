// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Repeated clashes: grouping by system and element type, and one bulk fix per group (one undo).

use std::collections::HashMap;

use ddc_geom::math::v3;
use ddc_geom::mep::clash::Aabb;
use rusqlite::OptionalExtension;

use super::clash_set::{is_mep, ClashFix, ClashHit, ClashItem, ClashParams, ClashSide, ClashStatus, ElKey};
use crate::{Error, Model};

/// What a bulk fix does to every crossing of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkMode {
    /// Void opening in a wall or a hole in a slab.
    Sleeve,
    /// The run jogs over the obstacle.
    JogUp,
    /// The run jogs under the obstacle.
    JogDown,
}

impl BulkMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "sleeve" | "opening" => Some(BulkMode::Sleeve),
            "jog_up" | "up" => Some(BulkMode::JogUp),
            "jog_down" | "down" => Some(BulkMode::JogDown),
            _ => None,
        }
    }
}

/// One side of a repeated finding: the category and the system (runs) or type (walls, slabs).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupSide {
    pub cat: String,
    pub of: Option<i64>,
}

/// Same system x same element type: a network side first, otherwise in name order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClashGroupKey {
    pub a: GroupSide,
    pub b: GroupSide,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClashGroup {
    pub key: ClashGroupKey,
    /// Positions in the input list.
    pub items: Vec<usize>,
}

/// Counts of a bulk fix; `skipped` names each pair that stays, with the reason.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BulkReport {
    pub found: usize,
    pub fixed: usize,
    pub skipped: Vec<(ElKey, ElKey, String)>,
}

fn side_sql(cat: &str) -> Option<(&'static str, &'static str)> {
    if is_mep(cat) {
        return Some(("SELECT system FROM mep_run WHERE id=?1", "SELECT name FROM mep_system WHERE id=?1"));
    }
    match cat {
        "wall" => Some(("SELECT wtype FROM wall WHERE id=?1", "SELECT name FROM wall_type WHERE id=?1")),
        "slab" => Some(("SELECT stype FROM slab WHERE id=?1", "SELECT name FROM slab_type WHERE id=?1")),
        _ => None,
    }
}

fn members_sql(cat: &str) -> Option<&'static str> {
    if is_mep(cat) {
        return Some("SELECT id FROM mep_run WHERE system=?1");
    }
    match cat {
        "wall" => Some("SELECT id FROM wall WHERE wtype=?1"),
        "slab" => Some("SELECT id FROM slab WHERE stype=?1"),
        _ => None,
    }
}

fn item_of(h: &ClashHit) -> ClashItem {
    ClashItem {
        test: String::new(),
        a: h.a.clone(),
        b: h.b.clone(),
        status: ClashStatus::New,
        comment: String::new(),
        volume: h.volume,
        lo: h.lo,
        hi: h.hi,
        level: h.level,
        present: true,
        first_run: 0,
        last_run: 0,
    }
}

/// XY distance from point `q` to segment `p0`-`p1`.
fn seg_dist(q: (f64, f64), p0: (f64, f64, f64), p1: (f64, f64, f64)) -> f64 {
    let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
    let dd = dx * dx + dy * dy;
    let t = if dd > 1e-18 {
        (((q.0 - p0.0) * dx + (q.1 - p0.1) * dy) / dd).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((p0.0 + dx * t - q.0).powi(2) + (p0.1 + dy * t - q.1).powi(2)).sqrt()
}

/// Clash key to the key of the element's table (`pipe` 7 -> `mep_run` 7).
pub fn clash_model_key(k: &ElKey) -> ElKey {
    match k.0.as_str() {
        "column" => ("col".to_string(), k.1),
        c if is_mep(c) => ("mep_run".to_string(), k.1),
        _ => k.clone(),
    }
}

impl Model {
    /// Table key back to the clash key (`mep_run` 7 -> `pipe` 7).
    pub fn clash_key_of(&self, k: &ElKey) -> Result<ElKey, Error> {
        Ok(match k.0.as_str() {
            "col" => ("column".to_string(), k.1),
            "mep_run" => {
                let d: String = self.db.query_row("SELECT domain FROM mep_run WHERE id=?1", [k.1], |r| r.get(0))?;
                let d = ddc_geom::mep::Domain::parse(&d)
                    .ok_or_else(|| Error::Invalid(format!("mep_run {}: unknown domain", k.1)))?;
                (super::clash_set::cat_of(d).to_string(), k.1)
            }
            _ => k.clone(),
        })
    }

    /// The category and system or type of one element.
    pub fn clash_group_side(&self, k: &ElKey) -> Result<GroupSide, Error> {
        let of = match side_sql(&k.0) {
            Some((q, _)) => self.db.query_row(q, [k.1], |r| r.get(0)).optional()?,
            None => None,
        };
        Ok(GroupSide { cat: k.0.clone(), of })
    }

    /// Name of the system or type of a side; `None` for a bare category.
    pub fn clash_side_name(&self, s: &GroupSide) -> Result<Option<String>, Error> {
        match (side_sql(&s.cat), s.of) {
            (Some((_, q)), Some(id)) => Ok(self.db.query_row(q, [id], |r| r.get(0)).optional()?),
            _ => Ok(None),
        }
    }

    pub fn clash_group_key(&self, a: &ElKey, b: &ElKey) -> Result<ClashGroupKey, Error> {
        let (sa, sb) = (self.clash_group_side(a)?, self.clash_group_side(b)?);
        let swap = match (is_mep(&a.0), is_mep(&b.0)) {
            (false, true) => true,
            (true, false) => false,
            _ => sb < sa,
        };
        Ok(if swap {
            ClashGroupKey { a: sb, b: sa }
        } else {
            ClashGroupKey { a: sa, b: sb }
        })
    }

    /// Repeated findings together: the biggest group first.
    pub fn clash_groups(&self, pairs: &[(ElKey, ElKey)]) -> Result<Vec<ClashGroup>, Error> {
        let mut at: HashMap<ClashGroupKey, usize> = HashMap::new();
        let mut out: Vec<ClashGroup> = vec![];
        for (i, (a, b)) in pairs.iter().enumerate() {
            let key = self.clash_group_key(a, b)?;
            let g = *at.entry(key.clone()).or_insert_with(|| {
                out.push(ClashGroup { key, items: vec![] });
                out.len() - 1
            });
            out[g].items.push(i);
        }
        out.sort_by(|x, y| y.items.len().cmp(&x.items.len()).then_with(|| x.key.cmp(&y.key)));
        Ok(out)
    }

    fn group_side(&self, s: &GroupSide) -> Result<ClashSide, Error> {
        let mut side = ClashSide::cats(&[s.cat.as_str()]);
        if let (Some(q), Some(of)) = (members_sql(&s.cat), s.of) {
            let mut st = self.db.prepare(q)?;
            let ids = st.query_map([of], |r| r.get::<_, i64>(0))?;
            let mut only = vec![];
            for id in ids {
                only.push((s.cat.clone(), id?));
            }
            side.only = Some(only);
        }
        Ok(side)
    }

    /// Current crossings of a group, the network side as `a`.
    pub fn clash_group_hits(&self, key: &ClashGroupKey) -> Result<Vec<ClashHit>, Error> {
        let p = ClashParams {
            a: self.group_side(&key.a)?,
            b: self.group_side(&key.b)?,
            ..ClashParams::default()
        };
        let mut seen = std::collections::HashSet::new();
        let mut hits = vec![];
        for h in self.clash_find(&p)? {
            // a group of one system against itself finds each pair from both sides
            let pair = if h.a <= h.b { (h.a.clone(), h.b.clone()) } else { (h.b.clone(), h.a.clone()) };
            if seen.insert(pair) && self.clash_group_key(&h.a, &h.b)? == *key {
                hits.push(h);
            }
        }
        Ok(hits)
    }

    fn bulk_one(&self, it: &ClashItem, mode: BulkMode, gap: f64) -> Result<ClashFix, Error> {
        match mode {
            BulkMode::Sleeve => self.clash_fix_sleeve(it, gap),
            BulkMode::JogUp => self.clash_fix_reroute(it, true, gap),
            BulkMode::JogDown => self.clash_fix_reroute(it, false, gap),
        }
    }

    /// What `clash_bulk_apply` would do, without changing the model. Each crossing is planned
    /// alone, so two crossings sharing a sleeve may count twice here.
    pub fn clash_bulk_preview(
        &self,
        key: &ClashGroupKey,
        mode: BulkMode,
        gap: f64,
    ) -> Result<BulkReport, Error> {
        let hits = self.clash_group_hits(key)?;
        let mut r = BulkReport { found: hits.len(), ..BulkReport::default() };
        for h in &hits {
            match self.bulk_one(&item_of(h), mode, gap) {
                Ok(_) => r.fixed += 1,
                Err(e) => r.skipped.push((h.a.clone(), h.b.clone(), e.to_string())),
            }
        }
        Ok(r)
    }

    /// Fixes every crossing of a group as one undo step; each fix is planned on the model as
    /// the previous ones left it. Nothing fixable: an error and no undo step.
    pub fn clash_bulk_apply(
        &mut self,
        key: &ClashGroupKey,
        mode: BulkMode,
        gap: f64,
    ) -> Result<BulkReport, Error> {
        self.atomic("clash_bulk_fix", |m| m.clash_bulk_run(key, mode, gap))
    }

    /// Body of `clash_bulk_apply` for a caller that already holds the operation (a plan step).
    pub(crate) fn clash_bulk_run(
        &mut self,
        key: &ClashGroupKey,
        mode: BulkMode,
        gap: f64,
    ) -> Result<BulkReport, Error> {
        {
            let m = self;
            let hits = m.clash_group_hits(key)?;
            let mut r = BulkReport { found: hits.len(), ..BulkReport::default() };
            for h in &hits {
                match m.bulk_one(&item_of(h), mode, gap) {
                    Ok(f) => {
                        m.apply_clash_fix(&f)?;
                        r.fixed += 1;
                    }
                    Err(e) => r.skipped.push((h.a.clone(), h.b.clone(), e.to_string())),
                }
            }
            if r.fixed == 0 {
                let why = r.skipped.first().map_or("no crossings left".to_string(), |s| s.2.clone());
                return Err(Error::Invalid(format!("bulk fix: nothing fixed: {why}")));
            }
            Ok(r)
        }
    }

    /// Two runs crossing: the one with the smaller section jogs past the other with a short
    /// hump just at the crossing; if it cannot, the other one tries.
    pub(crate) fn clash_fix_jog(&self, item: &ClashItem, up: bool, gap: f64) -> Result<ClashFix, Error> {
        let area = |k: &ElKey| -> Result<f64, Error> {
            let (w, h) = self.mep_run(k.1)?.section.envelope().wh();
            Ok(w * h)
        };
        let (first, second) = if area(&item.b)? < area(&item.a)? {
            (&item.b, &item.a)
        } else {
            (&item.a, &item.b)
        };
        let try_one = |mover: &ElKey, other: &ElKey| -> Result<ClashFix, Error> {
            let o = self.mep_run(other.1)?;
            let (_, oh) = o.section.envelope().wh();
            let c = ((item.lo[0] + item.hi[0]) / 2.0, (item.lo[1] + item.hi[1]) / 2.0);
            let seg = o
                .points
                .windows(2)
                .min_by(|x, y| seg_dist(c, x[0], x[1]).total_cmp(&seg_dist(c, y[0], y[1])))
                .ok_or_else(|| Error::Invalid("jog: the other run has no segment".into()))?;
            if (seg[1].2 - seg[0].2).abs() > 1e-6 {
                return Err(Error::Invalid("jog: the other run is not horizontal at the crossing".into()));
            }
            let z = seg[0].2;
            let ob = Aabb::of([
                v3(item.lo[0], item.lo[1], z - oh / 2.0),
                v3(item.hi[0], item.hi[1], z + oh / 2.0),
            ]);
            self.reroute_around(mover.1, &ob, up, gap)
        };
        try_one(first, second).or_else(|e| {
            try_one(second, first).map_err(|_| Error::Invalid(format!("neither run can jog: {e}")))
        })
    }
}

#[cfg(test)]
#[path = "clash_bulk_tests.rs"]
mod tests;
