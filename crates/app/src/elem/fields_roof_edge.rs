// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Roof edge elements as the element API holds them: a roof's `edges` (fascia, gutter, soffit,
//! skylight) and a slab's `tapers` (insulation wedge with its drains). The roof-edge commands
//! (`roof_edge_tools`) and the assistant's `elem_set` write through `add_edge` / `add_taper`, so
//! each element lands the same way.

use super::{bad, Val};
use ddc_geom::sweep::SweepKind;
use ddc_model::{Error, Model, SkylightSpec, SweepHost, SweepSpec};
use serde_json::{json, Value as J};

/// One edge element of a roof.
#[derive(Clone, Debug, PartialEq)]
pub enum Edge {
    Sweep { gutter: bool, profile: String, z: f64, rakes: bool, dx: f64, dy: f64 },
    Soffit { drop: f64, thickness: f64 },
    Skylight { center: (f64, f64), width: f64, length: f64, curb: f64 },
}

pub const EDGES: &str = "edges are [[fascia or gutter, profile, height shift m, rakes yes or no, shift out m, shift up m],..] \
     (only the profile is required), [soffit, drop m, thickness m], [skylight, x, y, width m, length m, curb m]; \
     one left out is deleted";

pub const TAPERS: &str = "tapers are [[gradient m per m, minimum thickness m, [[x,y],..drains]],..]; one left out is deleted";

/// The one write of an edge element; the id of the new element.
pub fn add_edge(m: &mut Model, roof: i64, e: &Edge) -> Result<i64, Error> {
    match e {
        Edge::Sweep { gutter, profile, z, rakes, dx, dy } => m.add_sweep(&SweepSpec {
            kind: if *gutter { SweepKind::Gutter } else { SweepKind::Fascia },
            profile: profile.clone(),
            host: SweepHost::Roof { roof, rakes: *rakes },
            side: -1,
            z: *z,
            dx: *dx,
            dy: *dy,
            material: None,
        }),
        Edge::Soffit { drop, thickness } => m.add_soffit(roof, *drop, *thickness, None),
        Edge::Skylight { center, width, length, curb } => {
            m.add_skylight(&SkylightSpec { roof, center: *center, width: *width, length: *length, curb: *curb })
        }
    }
}

pub const SLAB_EDGES: &str = "edges are [[profile, height shift m, shift out m, shift up m],..] (only the profile is      required); one left out is deleted";

/// The one write of a slab edge sweep along the slab's outer outline.
pub fn add_slab_edge(m: &mut Model, slab: i64, profile: &str, z: f64, dx: f64, dy: f64) -> Result<i64, Error> {
    m.add_sweep(&SweepSpec {
        kind: SweepKind::SlabEdge,
        profile: profile.to_string(),
        host: SweepHost::Slab(slab),
        side: -1,
        z,
        dx,
        dy,
        material: None,
    })
}

/// A wedge over the slab with its drains.
pub fn add_taper(m: &mut Model, slab: i64, slope: f64, t_min: f64, drains: &[(f64, f64)]) -> Result<i64, Error> {
    let id = m.add_taper_on_slab(slab, slope, t_min)?;
    for d in drains {
        m.add_drain(id, *d)?;
    }
    Ok(id)
}

/// One undo step: inside the caller's step when one is open, else its own.
fn one_step(m: &mut Model, kind: &str, f: impl FnOnce(&mut Model) -> Result<(), Error>) -> Result<(), Error> {
    if m.sql().is_autocommit() {
        m.atomic(kind, f)
    } else {
        f(m)
    }
}

fn near(x: f64, y: f64) -> bool {
    (x - y).abs() < 1e-6
}

fn same(a: &Edge, b: &Edge) -> bool {
    match (a, b) {
        (
            Edge::Sweep { gutter: g, profile: p, z, rakes: r, dx, dy },
            Edge::Sweep { gutter: g2, profile: p2, z: z2, rakes: r2, dx: dx2, dy: dy2 },
        ) => g == g2 && p == p2 && r == r2 && near(*z, *z2) && near(*dx, *dx2) && near(*dy, *dy2),
        (Edge::Soffit { drop, thickness }, Edge::Soffit { drop: d2, thickness: t2 }) => near(*drop, *d2) && near(*thickness, *t2),
        (
            Edge::Skylight { center, width, length, curb },
            Edge::Skylight { center: c2, width: w2, length: l2, curb: k2 },
        ) => near(center.0, c2.0) && near(center.1, c2.1) && near(*width, *w2) && near(*length, *l2) && near(*curb, *k2),
        _ => false,
    }
}

/// Which table a stored edge lives in, for deleting it.
#[derive(Clone, Copy)]
enum Table {
    Sweep,
    Soffit,
    Skylight,
}

fn have(m: &Model, roof: i64) -> Result<Vec<(Table, i64, Edge)>, Error> {
    m.roof(roof)?;
    let mut out = vec![];
    for sid in m.sweeps(None)? {
        let s = m.sweep(sid)?;
        let SweepHost::Roof { roof: r, rakes } = s.host else { continue };
        if r != roof || !matches!(s.kind, SweepKind::Fascia | SweepKind::Gutter) {
            continue;
        }
        let e = Edge::Sweep { gutter: s.kind == SweepKind::Gutter, profile: s.profile, z: s.z, rakes, dx: s.dx, dy: s.dy };
        out.push((Table::Sweep, sid, e));
    }
    for id in m.soffits(roof)? {
        let (_, drop, thickness, _) = m.soffit(id)?;
        out.push((Table::Soffit, id, Edge::Soffit { drop, thickness }));
    }
    for id in m.skylights(roof)? {
        let k = m.skylight(id)?;
        out.push((Table::Skylight, id, Edge::Skylight { center: k.center, width: k.width, length: k.length, curb: k.curb }));
    }
    Ok(out)
}

fn row(e: &Edge) -> J {
    match e {
        Edge::Sweep { gutter, profile, z, rakes, dx, dy } => {
            json!([if *gutter { "gutter" } else { "fascia" }, profile, z.put(), rakes, dx.put(), dy.put()])
        }
        Edge::Soffit { drop, thickness } => json!(["soffit", drop.put(), thickness.put()]),
        Edge::Skylight { center, width, length, curb } => {
            json!(["skylight", center.0.put(), center.1.put(), width.put(), length.put(), curb.put()])
        }
    }
}

pub fn edges_get(m: &Model, roof: i64) -> Result<String, Error> {
    Ok(J::Array(have(m, roof)?.iter().map(|h| row(&h.2)).collect()).to_string())
}

fn read_edge(r: &J, i: usize) -> Result<Edge, Error> {
    let why = || Error::Invalid(format!("edge {}: {EDGES}", i + 1));
    let r = r.as_array().ok_or_else(why)?;
    let kind = r.first().and_then(J::as_str).map(str::to_lowercase).ok_or_else(why)?;
    // a missing number takes the default, a present one must be a number
    let n = |k: usize, d: Option<f64>| match r.get(k) {
        None => d.ok_or_else(why),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(why),
    };
    match kind.as_str() {
        "fascia" | "gutter" => {
            let profile = r.get(1).and_then(J::as_str).ok_or_else(why)?.to_string();
            let rakes = match r.get(3) {
                None => true,
                Some(v) => <bool as Val>::take(v).ok_or_else(why)?,
            };
            if r.len() > 6 {
                return Err(why());
            }
            Ok(Edge::Sweep { gutter: kind == "gutter", profile, z: n(2, Some(0.0))?, rakes, dx: n(4, Some(0.0))?, dy: n(5, Some(0.0))? })
        }
        "soffit" if r.len() == 3 => Ok(Edge::Soffit { drop: n(1, None)?, thickness: n(2, None)? }),
        "skylight" if r.len() == 6 => {
            Ok(Edge::Skylight { center: (n(1, None)?, n(2, None)?), width: n(3, None)?, length: n(4, None)?, curb: n(5, None)? })
        }
        _ => Err(why()),
    }
}

/// The edge elements of the roof become exactly `t`; rows that already exist stay untouched.
pub fn edges_set(m: &mut Model, roof: i64, t: &str) -> Result<(), Error> {
    let v: J = serde_json::from_str(t.trim()).map_err(|_| Error::Invalid(format!("not a list: {EDGES}")))?;
    let rows = v.as_array().ok_or_else(|| Error::Invalid(EDGES.into()))?;
    let want: Vec<Edge> = rows.iter().enumerate().map(|(i, r)| read_edge(r, i)).collect::<Result<_, _>>()?;
    let stored = have(m, roof)?;
    let mut left: Vec<Option<&Edge>> = want.iter().map(Some).collect();
    let mut gone = vec![];
    for (table, id, e) in &stored {
        match left.iter_mut().find(|w| w.is_some_and(|w| same(w, e))) {
            Some(w) => *w = None,
            None => gone.push((*table, *id)),
        }
    }
    let new: Vec<Edge> = left.into_iter().flatten().cloned().collect();
    if gone.is_empty() && new.is_empty() {
        return Ok(());
    }
    one_step(m, "roof_edges", |m| {
        for (table, id) in gone {
            match table {
                Table::Sweep => m.delete_sweep(id)?,
                Table::Soffit => m.delete_soffit(id)?,
                Table::Skylight => m.delete_skylight(id)?,
            }
        }
        for (i, e) in new.iter().enumerate() {
            add_edge(m, roof, e).map_err(|e| Error::Invalid(format!("new edge {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}

type Wedge = (f64, f64, Vec<(f64, f64)>);

fn wedges(m: &Model, slab: i64) -> Result<Vec<(i64, Wedge)>, Error> {
    let level = crate::query::slab_spec(m, slab)?.0;
    let mut out = vec![];
    for id in m.tapers(level)? {
        let (s, drains) = m.taper(id)?;
        if s.slab == Some(slab) {
            out.push((id, (s.slope, s.t_min, drains.into_iter().map(|d| d.1).collect())));
        }
    }
    Ok(out)
}

pub fn tapers_get(m: &Model, slab: i64) -> Result<String, Error> {
    let rows = wedges(m, slab)?
        .into_iter()
        .map(|(_, (slope, tmin, d))| json!([slope.put(), tmin.put(), d.iter().map(|p| json!([p.0.put(), p.1.put()])).collect::<Vec<_>>()]))
        .collect();
    Ok(J::Array(rows).to_string())
}

fn read_wedge(r: &J, i: usize) -> Result<Wedge, Error> {
    let why = || Error::Invalid(format!("taper {}: {TAPERS}", i + 1));
    let r = r.as_array().ok_or_else(why)?;
    let num = |k: usize| r.get(k).and_then(J::as_f64).filter(|x| x.is_finite()).ok_or_else(why);
    let drains: Vec<(f64, f64)> = match r.get(2) {
        None => vec![],
        Some(d) => serde_json::from_value(d.clone()).map_err(|_| why())?,
    };
    if r.len() < 2 || r.len() > 3 {
        return bad(format!("taper {}: {TAPERS}", i + 1));
    }
    Ok((num(0)?, num(1)?, drains))
}

fn same_wedge(a: &Wedge, b: &Wedge) -> bool {
    near(a.0, b.0) && near(a.1, b.1) && a.2.len() == b.2.len() && a.2.iter().zip(&b.2).all(|(p, q)| near(p.0, q.0) && near(p.1, q.1))
}

/// The wedges over the slab become exactly `t`; rows that already exist stay untouched.
pub fn tapers_set(m: &mut Model, slab: i64, t: &str) -> Result<(), Error> {
    let v: J = serde_json::from_str(t.trim()).map_err(|_| Error::Invalid(format!("not a list: {TAPERS}")))?;
    let rows = v.as_array().ok_or_else(|| Error::Invalid(TAPERS.into()))?;
    let want: Vec<Wedge> = rows.iter().enumerate().map(|(i, r)| read_wedge(r, i)).collect::<Result<_, _>>()?;
    let mut left: Vec<Option<&Wedge>> = want.iter().map(Some).collect();
    let mut gone = vec![];
    for (id, w) in &wedges(m, slab)? {
        match left.iter_mut().find(|x| x.is_some_and(|x| same_wedge(x, w))) {
            Some(x) => *x = None,
            None => gone.push(*id),
        }
    }
    let new: Vec<Wedge> = left.into_iter().flatten().cloned().collect();
    if gone.is_empty() && new.is_empty() {
        return Ok(());
    }
    one_step(m, "slab_tapers", |m| {
        for id in gone {
            m.delete_taper(id)?;
        }
        for (i, (slope, tmin, drains)) in new.iter().enumerate() {
            add_taper(m, slab, *slope, *tmin, drains).map_err(|e| Error::Invalid(format!("new taper {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}

type SlabEdge = (String, f64, f64, f64);

fn slab_edges(m: &Model, slab: i64) -> Result<Vec<(i64, SlabEdge)>, Error> {
    crate::query::slab_spec(m, slab)?;
    let mut out = vec![];
    for sid in m.sweeps(None)? {
        let s = m.sweep(sid)?;
        if s.kind == SweepKind::SlabEdge && s.host == SweepHost::Slab(slab) {
            out.push((sid, (s.profile, s.z, s.dx, s.dy)));
        }
    }
    Ok(out)
}

pub fn slab_edges_get(m: &Model, slab: i64) -> Result<String, Error> {
    let rows = slab_edges(m, slab)?
        .into_iter()
        .map(|(_, (p, z, dx, dy))| json!([p, z.put(), dx.put(), dy.put()]))
        .collect();
    Ok(J::Array(rows).to_string())
}

fn read_slab_edge(r: &J, i: usize) -> Result<SlabEdge, Error> {
    let why = || Error::Invalid(format!("edge {}: {SLAB_EDGES}", i + 1));
    let r = r.as_array().filter(|r| !r.is_empty() && r.len() <= 4).ok_or_else(why)?;
    let profile = r[0].as_str().map(str::trim).filter(|p| !p.is_empty()).ok_or_else(why)?.to_string();
    // a missing number is 0, a present one must be a number
    let n = |k: usize| match r.get(k) {
        None => Ok(0.0),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(why),
    };
    Ok((profile, n(1)?, n(2)?, n(3)?))
}

/// The slab's edge sweeps become exactly `t`; rows that already exist stay untouched.
pub fn slab_edges_set(m: &mut Model, slab: i64, t: &str) -> Result<(), Error> {
    let v: J = serde_json::from_str(t.trim()).map_err(|_| Error::Invalid(format!("not a list: {SLAB_EDGES}")))?;
    let rows = v.as_array().ok_or_else(|| Error::Invalid(SLAB_EDGES.into()))?;
    let want: Vec<SlabEdge> = rows.iter().enumerate().map(|(i, r)| read_slab_edge(r, i)).collect::<Result<_, _>>()?;
    let mut left: Vec<Option<&SlabEdge>> = want.iter().map(Some).collect();
    let mut gone = vec![];
    for (id, e) in &slab_edges(m, slab)? {
        let same = |w: &SlabEdge| w.0 == e.0 && near(w.1, e.1) && near(w.2, e.2) && near(w.3, e.3);
        match left.iter_mut().find(|w| w.is_some_and(same)) {
            Some(w) => *w = None,
            None => gone.push(*id),
        }
    }
    let new: Vec<SlabEdge> = left.into_iter().flatten().cloned().collect();
    if gone.is_empty() && new.is_empty() {
        return Ok(());
    }
    one_step(m, "slab_edges", |m| {
        for id in gone {
            m.delete_sweep(id)?;
        }
        for (i, (p, z, dx, dy)) in new.iter().enumerate() {
            add_slab_edge(m, slab, p, *z, *dx, *dy).map_err(|e| Error::Invalid(format!("new edge {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}
