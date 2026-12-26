// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Structural core layer of layered types: where the data has no explicit flag, it is the thickest
//! layer that is not insulation (material conductivity below the project threshold
//! `insulation_lambda`, default 0.1). A roof ends with a finish at the bottom: the underside of
//! the structural layer sits above the underside of the whole roof by the finish thickness;
//! the wall core reaches the underside of the roof's structural layer, the wall finish reaches the
//! underside of the whole roof.

use rusqlite::Connection;

use crate::Error;

pub(crate) fn insulation_lambda(db: &Connection) -> f64 {
    crate::roof_rules::value(db, crate::roof_rules::INSULATION_LAMBDA)
}

fn conductivity(db: &Connection, material: &str) -> Option<f64> {
    db.query_row("SELECT conductivity FROM material WHERE name=?1", [material], |r| r.get(0))
        .ok()
        .flatten()
}

/// Index of the thickest non-insulating layer (the topmost on ties); None if there are no layers.
pub(crate) fn core_index(db: &Connection, layers: &[(String, f64)]) -> Option<usize> {
    core_by(insulation_lambda(db), layers, |m| conductivity(db, m))
}

fn core_by(lambda: f64, layers: &[(String, f64)], conductivity: impl Fn(&str) -> Option<f64>) -> Option<usize> {
    let pick = |skip_insulation: bool| {
        let mut best: Option<(usize, f64)> = None;
        for (i, (m, t)) in layers.iter().enumerate() {
            if skip_insulation && conductivity(m).is_some_and(|l| l < lambda) {
                continue;
            }
            if best.is_none_or(|b| *t > b.1 + 1e-12) {
                best = Some((i, *t));
            }
        }
        best.map(|b| b.0)
    };
    pick(true).or_else(|| pick(false))
}

/// Wall type layers (outside to inside): core by explicit flag, otherwise by the rule above.
pub(crate) fn wall_core(db: &Connection, wtype: i64) -> Result<Vec<bool>, Error> {
    let flags = crate::wall_edit::layer_meta(db, wtype)?;
    if flags.iter().any(|f| f.1) {
        return Ok(flags.iter().map(|f| f.1).collect());
    }
    let mut st = db.prepare_cached("SELECT material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos")?;
    let layers: Vec<(String, f64)> = st.query_map([wtype], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let core = core_index(db, &layers);
    Ok((0..layers.len()).map(|i| Some(i) == core).collect())
}

/// The top of a wall's core under a roof whose finish hangs below its structure. Every body of a
/// wall (view, section, quantities, export) takes the top of a layer from here.
#[derive(Clone, Debug, Default)]
pub struct CoreTop(Option<(Vec<(f64, f64)>, Vec<bool>)>);

impl CoreTop {
    /// The top of layer `k`: the core's own one, or the wall's `top`.
    pub fn of<'a>(&'a self, k: usize, top: Option<&'a Vec<(f64, f64)>>) -> Option<&'a Vec<(f64, f64)>> {
        match &self.0 {
            Some((core, layers)) if layers.get(k) == Some(&true) => Some(core),
            _ => top,
        }
    }

    /// The core's own top and which layers it is for.
    pub(crate) fn parts(self) -> Option<(Vec<(f64, f64)>, Vec<bool>)> {
        self.0
    }
}

pub(crate) fn core_top(db: &Connection, wall: i64, wtype: i64) -> Result<CoreTop, Error> {
    let text: Option<String> =
        db.prepare_cached("SELECT top_core FROM wall WHERE id=?1")?.query_row([wall], |r| r.get(0))?;
    let Some(core) = text.as_deref().and_then(crate::walls::parse_top_profile) else { return Ok(CoreTop::default()) };
    Ok(CoreTop(Some((core, wall_core(db, wtype)?))))
}

impl crate::Model {
    pub fn wall_core_top(&self, wall: i64, wtype: i64) -> Result<CoreTop, Error> {
        core_top(&self.db, wall, wtype)
    }
}

/// Roof thickness from the top down to the underside of the structural layer, inclusive (layers top to bottom).
/// Thin coverings on top are no structure, and on ties the lowest layer counts: a wall does not run
/// through the insulation up to the tiles.
pub(crate) fn roof_structure_depth(db: &Connection, stype: i64) -> Result<f64, Error> {
    let mut st = db.prepare_cached("SELECT material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos")?;
    let mut layers: Vec<(String, f64)> = st.query_map([stype], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    layers.reverse();
    // a name alone does not tell: waterproof concrete and clay tile slabs carry
    let covers = |(m, t): &(String, f64)| {
        *t < 0.1
            && crate::material_look::look_of(m)
                .is_some_and(|l| ["roof_tile", "slate", "ceramic", "roofing"].contains(&l.key))
    };
    let body = layers.len() - layers.iter().rev().take_while(|l| covers(l)).count();
    // a material without a value of its own has that of its class
    let own = |m: &str| conductivity(db, m).or_else(|| crate::material_defaults(m).conductivity);
    let i = core_by(insulation_lambda(db), &layers[..body], own).unwrap_or(0);
    Ok(layers[i..].iter().map(|l| l.1).sum())
}
