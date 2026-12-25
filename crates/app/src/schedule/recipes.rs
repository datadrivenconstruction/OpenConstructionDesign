// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Works of the components' recipes as schedule columns: the works, quantity, unit, labour
//! hours and (with a price layer) cost of the first recipe of each placed instance, so a
//! component schedule reads as a bill of works per element. The columns appear only when a
//! family of the schedule has a recipe.

use super::{col, tl, Col, Edit as E, Kind as K, Row, Val};
use crate::editor::Editor;
use crate::recipe_calc::{self, Line, Prices};
use ddc_geom::component::{Family, Value};
use ddc_ui::i18n::Lang;
use std::collections::HashMap;

pub const WORKS: &str = "rworks";
pub const QTY: &str = "rqty";
pub const UNIT: &str = "runit";
pub const LABOUR: &str = "rlabour";
pub const COST: &str = "rcost";

/// Appends the recipe columns to a component table; `def_col` is the column holding the
/// family definition text. Rows keep their order and ids.
pub fn append(ed: &Editor, level: i64, cols: &mut Vec<Col>, rows: &mut [Row], def_col: usize, lang: Lang, prices: &Prices) {
    let mut fams: HashMap<String, Option<Family>> = HashMap::new();
    for r in rows.iter() {
        if let Some(Val::T(d)) = r.vals.get(def_col) {
            fams.entry(d.clone()).or_insert_with(|| Family::parse(d).ok().filter(|f| !f.recipes.is_empty()));
        }
    }
    if fams.values().all(Option::is_none) {
        return;
    }
    let vals: HashMap<i64, (String, String)> = ed
        .model
        .sql()
        .prepare("SELECT c.id, t.vals, (c.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=c.host_wall), '')) FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE c.level=?1")
        .and_then(|mut st| {
            st.query_map([level], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?.collect::<Result<_, _>>()
        })
        .unwrap_or_default();
    let priced = !prices.is_empty();
    cols.push(col(WORKS, tl(lang, "complib.sched.works"), K::Text, E::No));
    cols.push(col(QTY, tl(lang, "complib.sched.qty"), K::Num, E::No));
    cols.push(col(UNIT, tl(lang, "complib.sched.unit"), K::Text, E::No));
    cols.push(col(LABOUR, tl(lang, "complib.sched.labour"), K::Num, E::No));
    if priced {
        cols.push(col(COST, format!("{} ({})", tl(lang, "complib.sched.cost"), prices.currency), K::Num, E::No));
    }
    let width = if priced { 5 } else { 4 };
    for r in rows.iter_mut() {
        let line = match r.vals.get(def_col) {
            Some(Val::T(d)) => fams.get(d).and_then(Option::as_ref).and_then(|f| {
                let (tv, iv) = vals.get(&r.id).map(|(t, i)| (assign(f, t), assign(f, i)))?;
                recipe_calc::first(f, &tv?, &iv?, prices)
            }),
            _ => None,
        };
        r.vals.extend(cells(line.as_ref(), width));
    }
}

fn assign(f: &Family, s: &str) -> Option<Vec<(String, Value)>> {
    f.assignments(s).ok()
}

fn cells(l: Option<&Line>, width: usize) -> Vec<Val> {
    let blank = || Val::T(String::new());
    let Some(l) = l else { return (0..width).map(|_| blank()).collect() };
    let works = l.works.iter().map(|w| w.id.as_str()).collect::<Vec<_>>().join(", ");
    let num = |v: Option<f64>| v.map_or_else(blank, Val::N);
    let mut out = vec![Val::T(works), num(l.qty), Val::T(l.unit.clone()), num(l.qty.map(|_| l.labour_h))];
    if width == 5 {
        out.push(num(l.cost));
    }
    out
}
