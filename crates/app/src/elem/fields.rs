// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Empty stand-in: shows which tests fail without the property table.
#![allow(dead_code, unused_imports)]
use ddc_model::{Error, Model};

type P2 = (f64, f64);
pub type Get = fn(&Model, i64) -> Result<String, Error>;
pub type Set = fn(&mut Model, i64, &str) -> Result<(), Error>;

#[derive(Clone, Copy)]
pub struct Field {
    pub table: &'static str,
    pub name: &'static str,
    pub kind: &'static str,
    pub unit: &'static str,
    pub cols: &'static [&'static str],
    pub get: Get,
    pub set: Set,
}

pub static FIELDS: &[Field] = &[];
pub const COVERED: &[(&str, &[&str], &str)] = &[];

pub fn of(table: &str) -> impl Iterator<Item = &'static Field> + '_ {
    FIELDS.iter().filter(move |f| f.table == table)
}
pub fn find(_: &Model, table: &str, _: i64, name: &str) -> Option<&'static Field> {
    of(table).find(|f| f.name == name)
}
pub fn derived(_: &str, _: &str) -> Option<&'static str> {
    None
}
fn slopes_on(_: &[P2], _: &[Option<f64>], new: &[P2]) -> Vec<Option<f64>> {
    vec![None; new.len()]
}
fn slab_ring(m: &Model, id: i64) -> Result<(Vec<P2>, Vec<Vec<P2>>), Error> {
    let mut rs = m.slab_rings(id)?;
    let outer = rs.remove(0);
    Ok((outer, rs))
}

#[cfg(test)]
#[path = "fields_tests.rs"]
mod tests;
