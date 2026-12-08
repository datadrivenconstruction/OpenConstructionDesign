// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The openings cut into a floor, a roof or a ceiling as the element API lists them. The
//! opening tools and the assistant's `elem_set` write through the model calls the sketch tool
//! makes (`add_host_opening`, `delete_host_opening`, `update_host_opening`), as one undo step.

use super::bad;
use ddc_geom::math::{v2, V2};
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_model::{Error, Model, OpeningHost};
use serde_json::{json, Value as J};

type Ring = Vec<(f64, f64)>;

pub(super) const OPENINGS: &str = "openings are [{\"id\": n, \"ring\": [[x,y],...]},...]: a row with an id \
     moves the outline of that opening, a row without id is a new opening (roof: \"dormer\": true cuts the slopes \
     only), one left out is deleted; rings lie inside the host outline";

fn host(table: &str, id: i64) -> OpeningHost {
    match table {
        "slab" => OpeningHost::Slab(id),
        "ceiling" => OpeningHost::Ceiling(id),
        _ => OpeningHost::Roof(id),
    }
}

/// One undo step: inside the caller's step when one is open (an AI plan), else its own.
fn one_step(m: &mut Model, kind: &str, f: impl FnOnce(&mut Model) -> Result<(), Error>) -> Result<(), Error> {
    if m.sql().is_autocommit() {
        m.atomic(kind, f)
    } else {
        f(m)
    }
}

/// A closed outline as the line curves the sketch tool draws; a repeated first point is dropped.
pub(crate) fn outline_sketch(r: &[(f64, f64)]) -> Sketch {
    let mut p: Vec<V2> = r.iter().map(|q| v2(q.0, q.1)).collect();
    if p.len() > 1 && (p[0] - p[p.len() - 1]).len() < 1e-9 {
        p.pop();
    }
    let n = p.len();
    Sketch { curves: (0..n).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % n] }).collect() }
}

pub(super) fn get(m: &Model, table: &str, id: i64) -> Result<String, Error> {
    let rows: Vec<J> = m
        .host_openings(host(table, id))?
        .into_iter()
        .map(|o| {
            let ring: Vec<J> = o.ring.iter().map(|p| json!([p.0, p.1])).collect();
            let mut r = json!({"id": o.id, "ring": ring});
            if o.dormer {
                r["dormer"] = json!(true);
            }
            r
        })
        .collect();
    Ok(J::Array(rows).to_string())
}

/// The same outline: the points in the same order or turn, from any first point.
fn same_ring(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    let n = a.len();
    if n != b.len() || n == 0 {
        return false;
    }
    let near = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9;
    let rev: Ring = b.iter().rev().copied().collect();
    [b, &rev[..]].iter().any(|c| (0..n).any(|r| (0..n).all(|i| near(a[i], c[(i + r) % n]))))
}

fn point(p: &J) -> Option<(f64, f64)> {
    match p.as_array()?.as_slice() {
        [x, y] => Some((x.as_f64()?, y.as_f64()?)),
        _ => None,
    }
}

struct Row {
    id: Option<i64>,
    ring: Ring,
    dormer: bool,
}

fn parse(t: &str) -> Result<Vec<Row>, Error> {
    let v: J = serde_json::from_str(t.trim()).map_err(|_| Error::Invalid(format!("not a list: {OPENINGS}")))?;
    let list = v.as_array().ok_or_else(|| Error::Invalid(OPENINGS.into()))?;
    let mut out = vec![];
    for (i, r) in list.iter().enumerate() {
        let what = |why: &str| Error::Invalid(format!("opening {}: {why}: {OPENINGS}", i + 1));
        let o = r.as_object().ok_or_else(|| what("not an object"))?;
        let id = match o.get("id") {
            None | Some(J::Null) => None,
            Some(n) => Some(n.as_i64().ok_or_else(|| what("id is not a number"))?),
        };
        let pts = o.get("ring").and_then(J::as_array).ok_or_else(|| what("no ring"))?;
        let ring: Option<Ring> = pts.iter().map(point).collect();
        let ring = ring.ok_or_else(|| what("a ring point is not [x,y]"))?;
        if ring.len() < 3 {
            return Err(what("a ring needs three points"));
        }
        let dormer = match o.get("dormer") {
            None | Some(J::Null) => false,
            Some(J::Bool(b)) => *b,
            Some(_) => return Err(what("dormer is true or false")),
        };
        out.push(Row { id, ring, dormer });
    }
    Ok(out)
}

/// The openings of the host become exactly `t`: a listed id keeps its opening with the given
/// outline, a row without id is a new opening, an opening not listed goes; one undo step.
pub(super) fn set(m: &mut Model, table: &str, id: i64, t: &str) -> Result<(), Error> {
    let rows = parse(t)?;
    let h = host(table, id);
    let have = m.host_openings(h)?;
    let mut keep: Vec<i64> = vec![];
    let mut change: Vec<(i64, Ring)> = vec![];
    let mut new: Vec<(Ring, bool)> = vec![];
    for (i, r) in rows.into_iter().enumerate() {
        if r.dormer && table != "roof" {
            return bad(format!("opening {}: only a roof has a dormer opening", i + 1));
        }
        match r.id {
            Some(oid) => {
                let Some(was) = have.iter().find(|o| o.id == oid) else {
                    return bad(format!("opening {oid} is not in {table} {id}: leave the id out to add a new one"));
                };
                if keep.contains(&oid) {
                    return bad(format!("opening {oid} is listed twice"));
                }
                if r.dormer != was.dormer {
                    return bad(format!("opening {oid} keeps its dormer flag: delete it and add a new one"));
                }
                keep.push(oid);
                if !same_ring(&was.ring, &r.ring) {
                    change.push((oid, r.ring));
                }
            }
            None => new.push((r.ring, r.dormer)),
        }
    }
    let gone: Vec<i64> = have.iter().map(|o| o.id).filter(|o| !keep.contains(o)).collect();
    if gone.is_empty() && change.is_empty() && new.is_empty() {
        return Ok(());
    }
    one_step(m, "host_openings", |m| {
        for o in gone {
            m.delete_host_opening(o)?;
        }
        for (oid, ring) in &change {
            m.update_host_opening(*oid, &outline_sketch(ring)).map_err(|e| Error::Invalid(format!("opening {oid}: {e}")))?;
        }
        for (i, (ring, dormer)) in new.iter().enumerate() {
            m.add_host_opening(h, &outline_sketch(ring), *dormer)
                .map_err(|e| Error::Invalid(format!("new opening {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}
