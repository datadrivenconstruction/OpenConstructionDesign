// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plot limits as a company rule (`kind: "zoning"`): set-back, coverage, floor-area ratio and
//! height measured on the model as built. Coverage and floor-area ratio follow the generator's
//! site rules (ground-floor slabs over the plot; floor slabs of every storey at or above ground
//! over the plot), so a generated project is judged by the same definitions after any edit.

use std::collections::BTreeMap;

use ddc_geom::{v2, V2};

use super::rule_def::args;
use super::util::{key, Sink};
use super::{CheckScope, Fix, Measure, RuleDef, Zoning};
use crate::{Error, Model};

/// A level at most this far below ground still counts as above ground, m.
const LEVEL_EPS: f64 = 0.01;
/// Tolerance of the length limits, m.
const LEN_EPS: f64 = 1e-6;
/// Scene solids that are the building's outline; openings lie inside their walls.
const BUILT: [&str; 5] = ["wall", "slab", "curtain_wall", "stair", "ramp"];

pub(super) fn run(
    m: &Model,
    r: &RuleDef,
    z: &Zoning,
    scope: &CheckScope,
    s: &mut Sink<'_>,
) -> Result<(), Error> {
    // plot limits concern the whole building: one level or a selection says nothing about them
    if !matches!(scope, CheckScope::All) {
        return Ok(());
    }
    let plot: Vec<V2> = z.plot.iter().map(|p| v2(p[0], p[1])).collect();
    let area = ring_area(&plot);
    let floors = storey_areas(m, z.ground)?;
    if let (Some(max), Some(&(_, ground_floor))) = (z.coverage_max, floors.first()) {
        let cov = ground_floor / area;
        if cov > max + 1e-9 {
            let a = args(r, "", &format!("{cov:.3}"), format!("{max}"));
            let ms = Measure::new(cov, max, "ratio");
            s.add(
                r.severity,
                vec![],
                None,
                "ai.check.rule.zoning_coverage",
                a,
                Fix::None,
                ms,
            );
        }
    }
    if let Some(max) = z.far_max {
        let far = floors.iter().map(|f| f.1).sum::<f64>() / area;
        if far > max + 1e-9 {
            let a = args(r, "", &format!("{far:.2}"), format!("{max}"));
            let ms = Measure::new(far, max, "ratio");
            s.add(
                r.severity,
                vec![],
                None,
                "ai.check.rule.zoning_far",
                a,
                Fix::None,
                ms,
            );
        }
    }
    let solids: Vec<_> = m
        .plan_solids()?
        .into_iter()
        .filter(|x| BUILT.contains(&x.0))
        .collect();
    if let Some(max) = z.height_max {
        let mut top: Option<(f64, &str, i64)> = None;
        let mut see = |h: f64, t: &'static str, id: i64| {
            if h.is_finite() && top.is_none_or(|x| h > x.0) {
                top = Some((h, t, id));
            }
        };
        for (t, id, _, h) in &solids {
            see(*h, *t, *id);
        }
        for id in ids(m, "SELECT id FROM roof ORDER BY id")? {
            // a roof that cannot be built has no height to judge; the integrity rule reports it
            if let Ok(mesh) = m.roof_mesh(id) {
                see(
                    mesh.positions
                        .iter()
                        .map(|p| p.z)
                        .fold(f64::NEG_INFINITY, f64::max),
                    "roof",
                    id,
                );
            }
        }
        if let Some((h, t, id)) = top {
            let h = h - z.ground;
            if h > max + LEN_EPS {
                let a = args(r, "", &format!("{h:.2}"), format!("{max}"));
                let ms = Measure::new(h, max, "m");
                s.add(
                    r.severity,
                    vec![key(t, id)],
                    None,
                    "ai.check.rule.zoning_height",
                    a,
                    Fix::None,
                    ms,
                );
            }
        }
    }
    // without a stated set-back the building must still stand on its plot
    let limit = z.setback_min.unwrap_or(0.0);
    let mut near: BTreeMap<(&str, i64), (f64, V2)> = BTreeMap::new();
    for (t, id, pts, _) in &solids {
        for &p in pts {
            let d = inside_dist(p, &plot);
            let e = near.entry((*t, *id)).or_insert((d, p));
            if d < e.0 {
                *e = (d, p);
            }
        }
    }
    let mut bad: Vec<_> = near
        .into_iter()
        .filter(|x| x.1 .0 < limit - LEN_EPS)
        .collect();
    bad.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0).then(a.0.cmp(&b.0)));
    for ((t, id), (d, p)) in bad {
        if s.full() {
            break;
        }
        let a = args(r, "", &format!("{d:.2}"), format!("{limit}"));
        let at = Some([p.x, p.y, z.ground]);
        let ms = Measure::new(d, limit, "m");
        s.add(
            r.severity,
            vec![key(t, id)],
            at,
            "ai.check.rule.zoning_setback",
            a,
            Fix::None,
            ms,
        );
    }
    Ok(())
}

fn ids(m: &Model, sql: &str) -> Result<Vec<i64>, Error> {
    let mut st = m.db.prepare(sql)?;
    let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// Floor slab area of each storey at or above `ground`, lowest first. A storey is a level that
/// holds walls or curtain walls: a slab alone on the top level is a roof, not a floor.
fn storey_areas(m: &Model, ground: f64) -> Result<Vec<(i64, f64)>, Error> {
    let mut st = m.db.prepare(
        "SELECT s.id, lv.id FROM slab s JOIN level lv ON lv.id = s.level
         WHERE lv.elevation >= ?1
           AND (EXISTS (SELECT 1 FROM wall w WHERE w.level = lv.id)
             OR EXISTS (SELECT 1 FROM curtain_wall c WHERE c.level = lv.id))
         ORDER BY lv.elevation, lv.id, s.id",
    )?;
    let rows: Vec<(i64, i64)> = st
        .query_map([ground - LEVEL_EPS], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut vx =
        m.db.prepare("SELECT ring, x, y FROM slab_vertex WHERE slab = ?1 ORDER BY ring, idx")?;
    let mut out: Vec<(i64, f64)> = vec![];
    for (slab, level) in rows {
        let pts: Vec<(i64, V2)> = vx
            .query_map([slab], |r| Ok((r.get(0)?, v2(r.get(1)?, r.get(2)?))))?
            .collect::<Result<_, _>>()?;
        let mut rings: BTreeMap<i64, Vec<V2>> = BTreeMap::new();
        for (k, p) in pts {
            rings.entry(k).or_default().push(p);
        }
        // ring 0 is the outline, the others are holes
        let a: f64 = rings
            .iter()
            .map(|(k, r)| if *k == 0 { ring_area(r) } else { -ring_area(r) })
            .sum();
        match out.last_mut() {
            Some(x) if x.0 == level => x.1 += a.max(0.0),
            _ => out.push((level, a.max(0.0))),
        }
    }
    Ok(out)
}

fn ring_area(r: &[V2]) -> f64 {
    let n = r.len();
    let twice: f64 = (0..n)
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    twice.abs() / 2.0
}

/// Distance from `p` to the boundary of `ring`: positive inside, negative outside.
fn inside_dist(p: V2, ring: &[V2]) -> f64 {
    let n = ring.len();
    let mut inside = false;
    let mut d = f64::INFINITY;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            inside = !inside;
        }
        let ab = b - a;
        let l2 = ab.dot(ab);
        let t = if l2 > 0.0 {
            ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = a + ab * t;
        d = d.min(((p.x - q.x).powi(2) + (p.y - q.y).powi(2)).sqrt());
    }
    if inside {
        d
    } else {
        -d
    }
}
