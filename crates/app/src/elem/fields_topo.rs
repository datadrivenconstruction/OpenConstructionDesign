// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A terrain's building pads and subregions as the element API holds them. The pad and region
//! tools (`topo`) and the assistant's `elem_set` add them through `topo::add_pad` /
//! `topo::add_region`, so each lands with the same name and material.

use super::{bad, Val};
use crate::topo::{add_pad, add_region, MATERIALS};
use ddc_model::{Error, Model};
use serde_json::{json, Value as J};

pub const PADS: &str =
    "pads are [[elevation m, slope run per 1 rise, thickness m, [[x,y],..outline]],..]; \
     one left out is deleted";

pub const REGIONS: &str =
    "regions are [[grass|asphalt|gravel|paving|water, [[x,y],..outline]],..]; \
     one left out is deleted";

type Pad = (f64, f64, f64, Vec<(f64, f64)>);
type Region = (String, Vec<(f64, f64)>);

/// One undo step: inside the caller's step when one is open, else its own.
fn one_step(
    m: &mut Model,
    kind: &str,
    f: impl FnOnce(&mut Model) -> Result<(), Error>,
) -> Result<(), Error> {
    if m.sql().is_autocommit() {
        m.atomic(kind, f)
    } else {
        f(m)
    }
}

fn near(x: f64, y: f64) -> bool {
    (x - y).abs() < 1e-6
}

fn same_ring(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(p, q)| near(p.0, q.0) && near(p.1, q.1))
}

fn ring_json(r: &[(f64, f64)]) -> J {
    J::Array(r.iter().map(|p| json!([p.0.put(), p.1.put()])).collect())
}

fn ring_of(v: Option<&J>, why: impl Fn() -> Error) -> Result<Vec<(f64, f64)>, Error> {
    let r: Vec<(f64, f64)> =
        serde_json::from_value(v.cloned().ok_or_else(&why)?).map_err(|_| why())?;
    if r.len() < 3 || r.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return Err(why());
    }
    Ok(r)
}

fn rows(t: &str, form: &str) -> Result<Vec<J>, Error> {
    let v: J = serde_json::from_str(t.trim())
        .map_err(|_| Error::Invalid(format!("not a list: {form}")))?;
    match v {
        J::Array(a) => Ok(a),
        _ => bad(form),
    }
}

fn pads_of(m: &Model, topo: i64) -> Result<Vec<(i64, Pad)>, Error> {
    m.toposolid(topo)?;
    Ok(m.pads(topo)?
        .into_iter()
        .map(|(id, p)| (id, (p.elevation, p.slope, p.thickness, p.outline)))
        .collect())
}

pub fn pads_get(m: &Model, topo: i64) -> Result<String, Error> {
    let rows = pads_of(m, topo)?
        .into_iter()
        .map(|(_, (z, s, t, r))| json!([z.put(), s.put(), t.put(), ring_json(&r)]))
        .collect();
    Ok(J::Array(rows).to_string())
}

fn read_pad(r: &J, i: usize) -> Result<Pad, Error> {
    let why = || Error::Invalid(format!("pad {}: {PADS}", i + 1));
    let r = r.as_array().filter(|r| r.len() == 4).ok_or_else(why)?;
    let num = |k: usize| r[k].as_f64().filter(|x| x.is_finite()).ok_or_else(why);
    Ok((num(0)?, num(1)?, num(2)?, ring_of(r.get(3), &why)?))
}

fn same_pad(a: &Pad, b: &Pad) -> bool {
    near(a.0, b.0) && near(a.1, b.1) && near(a.2, b.2) && same_ring(&a.3, &b.3)
}

/// The terrain's pads become exactly `t`: equal pads stay untouched, a changed row edits a pad
/// that no row matches in place (its id, name and material stay), the rest are added or deleted.
pub fn pads_set(m: &mut Model, topo: i64, t: &str) -> Result<(), Error> {
    let want: Vec<Pad> = rows(t, PADS)?
        .iter()
        .enumerate()
        .map(|(i, r)| read_pad(r, i))
        .collect::<Result<_, _>>()?;
    let (moved, gone, new) = pad_changes(&pads_of(m, topo)?, &want);
    if moved.is_empty() && gone.is_empty() && new.is_empty() {
        return Ok(());
    }
    let have = m.pads(topo)?;
    let lang = crate::ui_lang();
    one_step(m, "topo_pads", |m| {
        for (id, (z, s, th, ring)) in moved {
            let mut p = have
                .iter()
                .find(|x| x.0 == id)
                .map(|x| x.1.clone())
                .ok_or_else(|| Error::Invalid(format!("no such pad {id}")))?;
            (p.elevation, p.slope, p.thickness, p.outline) = (z, s, th, ring);
            m.update_pad(id, &p)?;
        }
        for id in gone {
            m.delete_pad(id)?;
        }
        for (i, (z, s, th, ring)) in new.iter().enumerate() {
            add_pad(m, lang, topo, (*z, *s, *th), ring)
                .map_err(|e| Error::Invalid(format!("new pad {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}

/// Pads edited in place (id, new row), deleted, and added: equal rows match first, then the
/// unmatched pads take the unmatched rows in order.
fn pad_changes(have: &[(i64, Pad)], want: &[Pad]) -> (Vec<(i64, Pad)>, Vec<i64>, Vec<Pad>) {
    let mut left: Vec<Option<&Pad>> = want.iter().map(Some).collect();
    let mut free = vec![];
    for (id, p) in have {
        match left.iter_mut().find(|x| x.is_some_and(|x| same_pad(x, p))) {
            Some(x) => *x = None,
            None => free.push(*id),
        }
    }
    let mut rest = left.into_iter().flatten().cloned();
    let moved: Vec<(i64, Pad)> = free
        .iter()
        .zip(rest.by_ref())
        .map(|(id, p)| (*id, p))
        .collect();
    let gone = free[moved.len()..].to_vec();
    (moved, gone, rest.collect())
}

fn regions_of(m: &Model, topo: i64) -> Result<Vec<(i64, Region)>, Error> {
    m.toposolid(topo)?;
    Ok(m.topo_regions(topo)?
        .into_iter()
        .map(|r| (r.id, (r.material, r.ring)))
        .collect())
}

pub fn regions_get(m: &Model, topo: i64) -> Result<String, Error> {
    let rows = regions_of(m, topo)?
        .into_iter()
        .map(|(_, (mat, r))| json!([mat, ring_json(&r)]))
        .collect();
    Ok(J::Array(rows).to_string())
}

fn read_region(r: &J, i: usize) -> Result<Region, Error> {
    let why = || Error::Invalid(format!("region {}: {REGIONS}", i + 1));
    let r = r.as_array().filter(|r| r.len() == 2).ok_or_else(why)?;
    let mat = r[0]
        .as_str()
        .map(|s| s.trim().to_lowercase())
        .ok_or_else(why)?;
    if !MATERIALS.contains(&mat.as_str()) {
        return Err(why());
    }
    Ok((mat, ring_of(r.get(1), &why)?))
}

/// The terrain's subregions become exactly `t`; regions that already exist stay untouched.
pub fn regions_set(m: &mut Model, topo: i64, t: &str) -> Result<(), Error> {
    let want: Vec<Region> = rows(t, REGIONS)?
        .iter()
        .enumerate()
        .map(|(i, r)| read_region(r, i))
        .collect::<Result<_, _>>()?;
    let mut left: Vec<Option<&Region>> = want.iter().map(Some).collect();
    let mut gone = vec![];
    for (id, g) in &regions_of(m, topo)? {
        match left
            .iter_mut()
            .find(|x| x.is_some_and(|x| x.0 == g.0 && same_ring(&x.1, &g.1)))
        {
            Some(x) => *x = None,
            None => gone.push(*id),
        }
    }
    let new: Vec<Region> = left.into_iter().flatten().cloned().collect();
    if gone.is_empty() && new.is_empty() {
        return Ok(());
    }
    let lang = crate::ui_lang();
    one_step(m, "topo_regions", |m| {
        for id in gone {
            m.delete_topo_region(id)?;
        }
        for (i, (mat, ring)) in new.iter().enumerate() {
            add_region(m, lang, topo, mat, ring)
                .map_err(|e| Error::Invalid(format!("new region {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}
