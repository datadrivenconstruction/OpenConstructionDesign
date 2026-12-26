// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The layers a roof has below its structure stop at the wall cores that stand in them: the core
//! goes on up to the structure (`wall.top_core`) and is counted in the wall.

use std::collections::BTreeSet;

use ddc_geom::poly::{area as signed_area, clip_convex, convex_pieces};
use ddc_geom::roof::Roof;
use ddc_geom::shape_edit::{cut_faces, is_convex};
use ddc_geom::top::height_at;
use ddc_geom::{v2, V2};
use rusqlite::Connection;

use crate::walls::Pieces;
use crate::Error;

/// A wall whose core has a top of its own.
pub(crate) struct Core {
    wall: i64,
    level: i64,
    a: V2,
    b: V2,
    arc: bool,
    /// Elevation of the wall's bottom.
    base: f64,
    roof: Option<i64>,
    top: Vec<(f64, f64)>,
    layers: Vec<bool>,
}

/// Levels with such walls.
pub(crate) fn levels(db: &Connection) -> Result<BTreeSet<i64>, Error> {
    let mut st = db.prepare_cached("SELECT DISTINCT level FROM wall WHERE top_core IS NOT NULL")?;
    let r = st.query_map([], |r| r.get(0))?;
    Ok(r.collect::<Result<_, _>>()?)
}

pub(crate) fn cores(db: &Connection) -> Result<Vec<Core>, Error> {
    let rows: Vec<(Core, i64)> = db
        .prepare_cached(
            "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, w.bulge, l.elevation + w.base_offset, w.top_roof, w.wtype \
             FROM wall w JOIN level l ON l.id=w.level WHERE w.top_core IS NOT NULL ORDER BY w.id",
        )?
        .query_map([], |r| {
            let core = Core {
                wall: r.get(0)?,
                level: r.get(1)?,
                a: v2(r.get(2)?, r.get(3)?),
                b: v2(r.get(4)?, r.get(5)?),
                arc: r.get::<_, f64>(6)? != 0.0,
                base: r.get(7)?,
                roof: r.get(8)?,
                top: vec![],
                layers: vec![],
            };
            Ok((core, r.get(9)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    for (c, wtype) in rows {
        if let Some((top, layers)) = crate::layer_core::core_top(db, c.wall, wtype)?.parts() {
            out.push(Core { top, layers, ..c });
        }
    }
    Ok(out)
}

impl Core {
    /// Convex plan strips across the wall where its core reaches through the lining of `roof`.
    fn strips(&self, roof: &Roof, (structure, total): (f64, f64)) -> Vec<Vec<V2>> {
        /// Beyond the ends and faces of any wall.
        const FAR: f64 = 100.0;
        let (d, len) = (self.b - self.a, (self.b - self.a).len());
        let mut out = vec![];
        if len < 1e-9 {
            return out;
        }
        let (d, side) = (d * (1.0 / len), v2(-d.y, d.x) * (FAR / len));
        let mut us: Vec<f64> = self.top.iter().map(|p| p.0.clamp(0.0, len)).chain([0.0, len]).collect();
        us.sort_by(f64::total_cmp);
        us.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
        for w in us.windows(2) {
            let mid = (w[0] + w[1]) / 2.0;
            let (p, z) = (self.a + d * mid, self.base + height_at(&self.top, mid));
            let (Some(finish), Some(under), Some(top)) =
                (roof.underside_at(p, total), roof.underside_at(p, structure), roof.top_at(p))
            else {
                continue;
            };
            // a core over this roof belongs to another one
            if z <= (finish + under) / 2.0 || z > top + 1e-6 {
                continue;
            }
            let from = self.a + d * if w[0] <= 0.0 { -FAR } else { w[0] };
            let to = self.a + d * if w[1] >= len { len + FAR } else { w[1] };
            out.push(vec![from - side, to - side, to + side, from + side]);
        }
        out
    }
}

/// Area of the layers below the structure of roof `id`: `cut` (its body with openings) without the
/// cores in them. `whole` is the roof without openings; `depth`: down to the structure's underside
/// and down to the finish.
pub(crate) fn area<'a>(
    db: &Connection,
    id: i64,
    cut: &Roof,
    whole: &Roof,
    depth: (f64, f64),
    cores: &[Core],
    pieces: &impl Fn(i64) -> Option<&'a Pieces>,
) -> Result<f64, Error> {
    let mut faces = cut.faces.clone();
    let mut joined = db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM geom_join WHERE (winner_kind='wall' AND winner=?1 AND loser_kind='roof' AND loser=?2) \
         OR (winner_kind='roof' AND winner=?2 AND loser_kind='wall' AND loser=?1))",
    )?;
    for c in cores {
        let Some(p) = pieces(c.level).and_then(|p| p.get(&c.wall)) else { continue };
        let strips = if c.arc { vec![] } else { c.strips(whole, depth) };
        let apart = if c.arc { c.roof != Some(id) } else { strips.is_empty() };
        if apart {
            continue;
        }
        // a joint made by hand takes the shared part out by itself
        if joined.query_row([c.wall, id], |r| r.get::<_, bool>(0))? {
            continue;
        }
        let is_core = |k: usize| c.layers.get(k) == Some(&true);
        let rings = p.layers.iter().filter(|l| is_core(l.1 as usize)).flat_map(|l| &l.2);
        for ring in rings.chain(p.fillers.iter().filter(|f| is_core(f.0)).map(|f| &f.1)) {
            let mut ring = ring.clone();
            if signed_area(&ring) < 0.0 {
                ring.reverse();
            }
            let parts = if is_convex(&ring) { vec![ring] } else { convex_pieces(&ring) };
            for part in parts {
                if c.arc {
                    faces = cut_faces(faces, &part, false);
                    continue;
                }
                for s in &strips {
                    let hole = clip_convex(&part, s);
                    if signed_area(&hole).abs() > 1e-9 {
                        faces = cut_faces(faces, &hole, false);
                    }
                }
            }
        }
    }
    Ok(Roof { faces, ..cut.clone() }.quantities().area)
}
