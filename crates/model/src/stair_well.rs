// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A stair and the floor over it. `cut_stair_well` opens the slabs where a head on the stair would
//! meet them: one shaft per stretch (flight, landing or winder) whose treads have less than the
//! clear height below the slab underside. The shafts are ordinary elements (edit, move, delete as
//! any shaft) and they take the slab area and volume off in the quantities. `stair_norm` and
//! `fit_stair_to_norm` bring a stair to the numbers of the project's country.

use rusqlite::OptionalExtension;
use ddc_geom::stair::{Shape, Stair, COMFORT, COMFORT_TARGET};
use ddc_geom::{poly, v2, V2};

use crate::ops::Inv;
use crate::{Error, Model, ShaftSpec};

/// Clear height kept over the treads when the country names none, m.
const CLEAR: f64 = 2.0;
/// meta key: highest shaft id a stair well was given.
const WELL_LAST: &str = "stair_well_last_id";

/// Limits of the project's country for a stair (the strictest when several apply).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StairNorm {
    pub riser_max: Option<f64>,
    pub riser_min: Option<f64>,
    pub tread_min: Option<f64>,
    pub step_sum_min: Option<f64>,
    pub step_sum_max: Option<f64>,
    pub width_min: Option<f64>,
    pub headroom_min: Option<f64>,
    pub flight_rise_max: Option<f64>,
}

fn ccw(mut r: Vec<V2>) -> Vec<V2> {
    if poly::area(&r) < 0.0 {
        r.reverse();
    }
    r
}

/// A number that changes when a shaft outline does against its stair, to know a well edited
/// by hand: the two moved, turned or mirrored together keep it.
fn outline_mark(db: &rusqlite::Connection, shaft: i64, stair: i64) -> Result<f64, Error> {
    let (x0, y0): (f64, f64) = db.query_row("SELECT x, y FROM stair WHERE id=?1", [stair], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let mut q = db.prepare("SELECT x, y FROM shaft_vertex WHERE shaft=?1")?;
    let v: Vec<(f64, f64)> = q.query_map([shaft], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(v.iter().map(|p| (p.0 - x0).hypot(p.1 - y0)).map(|d| d * (d + 1.0)).sum())
}

/// A convex counter-clockwise ring moved out by `m` on every side.
fn grow(r: Vec<V2>, m: f64) -> Vec<V2> {
    let n = r.len();
    if m <= 0.0 || n < 3 {
        return r;
    }
    let out = |a: V2, b: V2| {
        let d = b - a;
        let l = d.len().max(1e-12);
        v2(d.y / l, -d.x / l)
    };
    (0..n)
        .map(|i| {
            let (p, c, q) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
            let (n0, n1) = (out(p, c), out(c, q));
            let k = (1.0 + n0.dot(n1)).max(1e-6);
            c + (n0 + n1) * (m / k)
        })
        .collect()
}

/// Convex hull, counter-clockwise (monotone chain).
fn hull(mut p: Vec<V2>) -> Vec<V2> {
    let by = |a: &f64, b: &f64| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
    p.sort_by(|a, b| by(&a.x, &b.x).then(by(&a.y, &b.y)));
    p.dedup_by(|a, b| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    if p.len() < 3 {
        return p;
    }
    let side = |o: V2, a: V2, b: V2| (a - o).cross(b - o);
    let half = |pts: &mut dyn Iterator<Item = V2>| {
        let mut h: Vec<V2> = vec![];
        for q in pts {
            while h.len() >= 2 && side(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
        h
    };
    let mut lo = half(&mut p.iter().copied());
    lo.extend(half(&mut p.iter().rev().copied()));
    lo
}

/// Plan stretches of the stair that reach a slab (underside `under`, top `top`) closer than
/// `clear` over the tread: from the first such tread of a flight to its end, a landing or a winder
/// whole. `margin` widens them on the sides and at the first tread.
fn stretches(st: &Stair, under: f64, top: f64, clear: f64, margin: f64) -> Vec<Vec<V2>> {
    let hit = |z: f64| z < top - 1e-6 && under - z < clear - 1e-9;
    let mut out = vec![];
    for f in &st.flights {
        let n = f.treads();
        let Some(i0) = (0..n).find(|&i| hit(f.z0 + (i + 1) as f64 * st.riser)) else {
            continue;
        };
        let (a, b) = (st.tread * i0 as f64 - margin, st.tread * n as f64);
        let r = f.right();
        let p = |u: f64, w: f64| f.start + f.dir * u + r * w;
        out.push(ccw(vec![p(a, -margin), p(a, f.width + margin), p(b, f.width + margin), p(b, -margin)]));
    }
    for l in &st.landings {
        if hit(l.top) {
            out.push(grow(ccw(l.ring.clone()), margin));
        }
    }
    // a spiral is one round opening, not a shaft per tread
    let round: Vec<V2> = st.winders.iter().filter(|l| hit(l.top)).flat_map(|l| l.ring.iter().copied()).collect();
    let round = hull(round);
    if round.len() >= 3 {
        out.push(grow(round, margin));
    }
    out
}

impl Model {
    /// Opens the slabs over stair `stair` where the head would meet them (clear height from the
    /// country's `stair.headroom_min`, else 2 m); `margin` widens the opening on the sides, a
    /// stringer is added to it. Returns the new shafts, one undo step; a stair with nothing over
    /// it, or whose well is open already (by hand or by an earlier call), changes nothing.
    pub fn cut_stair_well(&mut self, stair: i64, margin: f64) -> Result<Vec<i64>, Error> {
        self.cut_stair_well_but(stair, margin, &[])
    }

    /// [`Model::cut_stair_well`] that leaves the slabs `but` alone: whoever made them opens them.
    pub fn cut_stair_well_but(&mut self, stair: i64, margin: f64, but: &[i64]) -> Result<Vec<i64>, Error> {
        if !(margin.is_finite() && margin >= 0.0) {
            return Err(Error::Invalid("stair well: margin must be 0 or more".into()));
        }
        let st = self.stair_layout(stair)?;
        let margin_in = margin;
        let margin = margin + st.stringer.map_or(0.0, |s| s.0);
        let clear = self.stair_norm("")?.headroom_min.unwrap_or(CLEAR);
        let slabs: Vec<(i64, i64, f64)> = {
            let mut q = self.db.prepare("SELECT s.id, s.level, s.offset FROM slab s ORDER BY s.id")?;
            let v = q
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        let mut specs: Vec<ShaftSpec> = vec![];
        for (id, level, offset) in slabs {
            if but.contains(&id) {
                continue;
            }
            let (top, t) = crate::sketch::slab_top_t(&self.db, id)?;
            if t <= 0.0 {
                continue;
            }
            let rings = stretches(&st, top - t, top, clear, margin);
            if rings.is_empty() {
                continue;
            }
            let Some(cut) = crate::cuts::slab_cut(&self.db, id)? else { continue };
            for ring in rings {
                let area = poly::area(&ring).abs();
                if area < 1e-6 {
                    continue;
                }
                // slab left under the stretch after the shafts and openings it has: none, no cut
                let left: f64 = cut
                    .pieces
                    .iter()
                    .map(|(o, hs)| {
                        let host: Vec<Vec<V2>> = std::iter::once(o.clone()).chain(hs.iter().cloned()).collect();
                        crate::cuts::overlap(&host, &ring)
                    })
                    .sum();
                if left <= 1e-6 * area.max(1.0) {
                    continue;
                }
                specs.push(ShaftSpec {
                    level,
                    top_level: level,
                    base_offset: offset - t,
                    top_offset: offset,
                    ring: ring.iter().map(|p| (p.x, p.y)).collect(),
                });
            }
        }
        if specs.is_empty() {
            return Ok(vec![]);
        }
        for s in &specs {
            crate::shafts::check_shaft(&self.db, s, None)?;
        }
        self.op("shaft_add", |db| {
            // a well id is never given twice, even after its shaft was deleted (SQLite would reuse it)
            let key = rusqlite::types::Value::Text(WELL_LAST.into());
            let mut inv = Inv::default()
                .sql("DELETE FROM meta WHERE key=?1", vec![key.clone()])
                .restore_where(db, "meta", "key=?1", &[key])?;
            let mut last: i64 = db.query_row(
                "SELECT MAX((SELECT COALESCE(MAX(id),0) FROM shaft), COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key=?1),0))",
                [WELL_LAST],
                |r| r.get(0),
            )?;
            let mut ids = vec![];
            for s in &specs {
                last += 1;
                let id = crate::shafts::write_shaft(db, s, Some(last))?;
                // the link a later edit of the stair follows: prop(kind, ref=shaft, key)
                for (k, v) in [("stair", stair as f64), ("margin", margin_in)] {
                    db.execute(
                        "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES ('stair_well',?1,?2,?3,'')",
                        rusqlite::params![id, k, v],
                    )?;
                }
                db.execute(
                    "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES ('stair_well',?1,'outline',?2,'')",
                    rusqlite::params![id, outline_mark(db, id, stair)?],
                )?;
                inv = inv
                    .sql("DELETE FROM prop WHERE kind='stair_well' AND ref=?1", vec![rusqlite::types::Value::Integer(id)])
                    .delete("shaft_vertex", "shaft", id)
                    .delete("shaft", "id", id);
                ids.push(id);
            }
            db.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                rusqlite::params![WELL_LAST, last],
            )?;
            let first = ids[0];
            Ok((ids, first, inv))
        })
    }

    /// Stair limits of the project's country. `typology` ("house", "office", ...) picks the values
    /// made for it besides those for all; empty takes every value, the strictest of them.
    pub fn stair_norm(&self, typology: &str) -> Result<StairNorm, Error> {
        let mut n = StairNorm::default();
        for r in self.country_rules()? {
            let v = &r.value;
            if !typology.is_empty() && !v.typology.is_empty() && !v.typology.iter().any(|t| t == typology) {
                continue;
            }
            // an upper limit is stricter the smaller it is, a lower one the larger
            let (slot, upper) = match r.field.key {
                "stair.riser_max" => (&mut n.riser_max, true),
                "stair.riser_min" => (&mut n.riser_min, false),
                "stair.tread_min" => (&mut n.tread_min, false),
                "stair.step_sum_min" => (&mut n.step_sum_min, false),
                "stair.step_sum_max" => (&mut n.step_sum_max, true),
                "stair.width_min" => (&mut n.width_min, false),
                "stair.headroom_min" => (&mut n.headroom_min, false),
                "stair.flight_rise_max" => (&mut n.flight_rise_max, true),
                _ => continue,
            };
            let x = r.number;
            *slot = Some(match *slot {
                None => x,
                Some(o) if upper => o.min(x),
                Some(o) => o.max(x),
            });
        }
        Ok(n)
    }

    /// Brings stair `id` to the riser, tread, step sum and width of the project's country for
    /// `typology`: a smaller maximum riser (more risers over the same height), a tread within
    /// the step sum, a wider flight. A tread the person typed stays when it fits. false: the stair
    /// meets the numbers already and nothing changed; an error when no tread fits both the
    /// country and the comfort range.
    pub fn fit_stair_to_norm(&mut self, id: i64, typology: &str) -> Result<bool, Error> {
        let n = self.stair_norm(typology)?;
        let l = self.stair_layout(id)?;
        let h = l.z.1 - l.z.0;
        let before = self.stair(id)?;
        let mut s = before.clone();
        if let Some(rm) = n.riser_max {
            s.max_riser = s.max_riser.min(rm);
        }
        if let Some(w) = n.width_min {
            s.width = s.width.max(w);
        }
        if !matches!(s.shape, Shape::Spiral { .. }) {
            let r = h / (h / s.max_riser - 1e-9).ceil().max(1.0);
            let mut lo = n.tread_min.unwrap_or(0.0).max(COMFORT.0 - 2.0 * r);
            let mut hi = COMFORT.1 - 2.0 * r;
            if let Some(a) = n.step_sum_min {
                lo = lo.max(a - 2.0 * r);
            }
            if let Some(b) = n.step_sum_max {
                hi = hi.min(b - 2.0 * r);
            }
            let usual = COMFORT_TARGET - 2.0 * r;
            let want = s.tread.unwrap_or(usual);
            let t = if lo <= hi { want.clamp(lo, hi) } else { lo };
            if s.tread.is_some() || (t - usual).abs() > 1e-9 {
                s.tread = Some(t);
            }
        }
        if s == before {
            return Ok(false);
        }
        self.update_stair(id, &s)?;
        Ok(true)
    }
}

impl Model {
    /// Shafts this stair's well was cut as, with the margin each was cut with; shafts since
    /// deleted are not listed.
    pub(crate) fn stair_wells(&self, stair: i64) -> Result<Vec<(i64, f64)>, Error> {
        let mut q = self.db.prepare(
            "SELECT p.ref, m.value FROM prop p JOIN prop m ON m.kind='stair_well' AND m.ref=p.ref AND m.key='margin'              JOIN shaft s ON s.id=p.ref              WHERE p.kind='stair_well' AND p.key='stair' AND p.value=?1 ORDER BY p.ref",
        )?;
        let v = q
            .query_map([stair as f64], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    /// Stairs that have a well, with their rise: read before levels move.
    pub(crate) fn welled_rises(&self) -> Result<Vec<(i64, f64)>, Error> {
        let mut q = self.db.prepare(
            "SELECT t.id, b.elevation + t.top_offset - a.elevation - t.base_offset FROM stair t \
             JOIN level a ON a.id=t.level JOIN level b ON b.id=t.top_level WHERE t.id IN \
             (SELECT CAST(p.value AS INTEGER) FROM prop p JOIN shaft s ON s.id=p.ref \
              WHERE p.kind='stair_well' AND p.key='stair') ORDER BY t.id",
        )?;
        let v = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Whether a shaft of the well is no longer the outline it was cut with.
    pub(crate) fn well_edited(&self, stair: i64, wells: &[(i64, f64)]) -> Result<bool, Error> {
        for &(shaft, _) in wells {
            let sql = "SELECT value FROM prop WHERE kind='stair_well' AND ref=?1 AND key='outline'";
            let cut: Option<f64> = self.db.query_row(sql, [shaft], |r| r.get(0)).optional()?;
            // no mark: cut before marks were kept, so a hand's edit cannot be told apart
            let Some(cut) = cut else { return Ok(true) };
            if (cut - outline_mark(&self.db, shaft, stair)?).abs() > 1e-6 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A stair that climbs another height has another number of risers: its well is cut anew.
    pub(crate) fn recut_wells(&mut self, before: &[(i64, f64)]) -> Result<(), Error> {
        for &(stair, rise) in &self.welled_rises()? {
            if before.iter().any(|b| b.0 == stair && (b.1 - rise).abs() < 1e-9) {
                continue;
            }
            let wells = self.stair_wells(stair)?;
            if self.stair_layout(stair).is_err() || self.well_edited(stair, &wells)? {
                continue;
            }
            if let Some(&(_, margin)) = wells.first() {
                for (w, _) in &wells {
                    self.delete_shaft(*w)?;
                }
                self.cut_stair_well(stair, margin)?;
            }
        }
        Ok(())
    }
}
