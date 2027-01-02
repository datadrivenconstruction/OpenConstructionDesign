// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ceiling (CG): auto — click inside a closed wall loop; otherwise sketch the outline.

use super::{tup, Active, Rec};
use crate::editor::Editor;
use ddc_geom::V2;
use ddc_model::{CeilingGrid, CeilingSpec, GridStart};

/// Starts of the tile grid in the option bar, in `Opts::grid_start` order.
pub const STARTS: [&str; 3] = ["ceiling_grid.centred", "ceiling_grid.corner", "ceiling_grid.click"];

/// Tile grid the options ask for; `at`: the click that made the ceiling.
fn grid(a: &Active, at: V2) -> Option<(CeilingGrid, GridStart)> {
    let o = &a.opts;
    let start = match o.grid_start {
        0 => GridStart::Centre,
        1 => GridStart::Corner,
        _ => GridStart::At(tup(at)),
    };
    o.grid.then_some((CeilingGrid { module: o.module, origin: tup(at), angle: o.rot_deg }, start))
}

/// `r` without the columns that pass the ceiling height: the part `p` lies in.
fn off_columns(ed: &Editor, a: &Active, p: V2, r: ddc_geom::rooms::Region) -> ddc_geom::rooms::Region {
    let z = a.elevation + a.opts.height;
    let cols: Vec<Vec<V2>> = ed
        .bodies
        .iter()
        .chain(&ed.bodies_through)
        .filter(|b| b.kind == crate::editor::bodies::BodyKind::Column && b.zmin < z && b.zmax > z && b.hull.len() > 2)
        .map(|b| b.hull.clone())
        .collect();
    if cols.is_empty() {
        return r;
    }
    let mut host = vec![r.outer.clone()];
    host.extend(r.holes.iter().cloned());
    let part = ddc_geom::poly::subtract(&host, &cols).and_then(|ps| {
        ps.into_iter().find(|(o, hs)| {
            let mut rings = vec![o.clone()];
            rings.extend(hs.iter().cloned());
            ddc_geom::poly::contains(&rings, p)
        })
    });
    match part {
        Some((outer, holes)) => ddc_geom::rooms::Region { outer, holes, ..r },
        None => r,
    }
}

fn rec_rings(
    a: &Active,
    outer: Vec<(f64, f64)>,
    holes: Vec<Vec<(f64, f64)>>,
    grid: Option<(CeilingGrid, GridStart)>,
) -> Rec {
    let s = CeilingSpec {
        level: a.level,
        slab_type: 0,
        height: a.opts.height,
        outer,
        holes,
    };
    let ty = a.pick();
    Rec::new("ceiling", move |m| {
        let (t, n) = ty.slab(m)?;
        let id = m.add_ceiling(&CeilingSpec {
            slab_type: t,
            ..s.clone()
        })?;
        if let Some((g, start)) = grid {
            let g = m.ceiling_grid_start(id, g, start)?;
            m.set_ceiling_grid(id, Some(&g))?;
            return Ok(n + 2);
        }
        Ok(n + 1)
    })
}

pub fn rec(a: &Active, pts: &[V2]) -> Result<Rec, String> {
    let grid = pts.first().and_then(|p| grid(a, *p));
    Ok(rec_rings(a, pts.iter().map(|p| tup(*p)).collect(), vec![], grid))
}

/// Closed wall region under the point (highlight and auto ceiling).
pub fn region_at(ed: &Editor, p: V2) -> Option<ddc_geom::rooms::Region> {
    ed.model
        .room_regions(ed.level)
        .ok()?
        .into_iter()
        .find(|r| r.contains(p))
}

pub fn pick(ed: &Editor, a: &Active, p: V2) -> Result<Rec, String> {
    let r = match region_at(ed, p) {
        Some(r) => r,
        None => super::drawing_loop::region(&ed.tool.underlay_segs, p)
            .map_err(|e| a.t(e.key()))?,
    };
    let r = super::drawing_loop::tidy(r).map_err(|e| a.t(e.key()))?;
    let r = off_columns(ed, a, p, r);
    let ring = |v: &Vec<V2>| v.iter().map(|q| tup(*q)).collect::<Vec<_>>();
    Ok(rec_rings(
        a,
        ring(&r.outer),
        r.holes.iter().map(ring).collect(),
        grid(a, p),
    ))
}
