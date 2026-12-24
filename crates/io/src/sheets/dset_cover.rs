// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The title of a drawing set, over the tables of its cover: the project in large letters, its
//! address, and a row of what the reader looks for first. Only what the project knows is printed.

use ddc_model::Model;

use super::dset::Region;
use super::{fit_text, Mark, Pen, SheetError, TITLES};

/// Height the title takes under the frame, mm.
pub(super) const HEAD: f64 = 40.0;
const NAME: f64 = 9.0;
const ADDRESS: f64 = 4.5;
const CAPTION: f64 = 2.5;
const VALUE: f64 = 3.5;
/// Project data in the row under the name.
const FACTS: [&str; 6] = ["client", "number", "stage", "organization", "author", "issue_date"];

/// Draws the title of the set on its cover, a sheet called `sheet`; nothing where a table stands
/// in its place (tops of the tables in `tables`).
pub(super) fn draw(m: &Model, marks: &mut Vec<(Option<usize>, Mark)>, reg: &Region, sheet: &str, tables: &[f64], text: &dyn Fn(&str) -> String) -> Result<(), SheetError> {
    let foot = reg.top() - HEAD;
    if tables.iter().any(|t| *t > foot + 1e-6) {
        return Ok(());
    }
    let info = m.project_info().map_err(|e| SheetError(e.to_string()))?;
    let known = |k: &str| -> Option<String> {
        let v = info.fields().into_iter().find(|f| f.0 == k)?.1.trim().to_string();
        super::dset_blocks::given(k, &v, text).then_some(v)
    };
    let (x0, x1) = (reg.left(), reg.right());
    let mut pen = Pen { out: marks, vp: None };
    let mut put = |x: f64, y: f64, w: f64, h: f64, least: f64, s: &str| {
        let (h, s) = fit_text(s, h, least, w);
        pen.text([x, y], h, 0.0, &s, TITLES);
    };
    let name = known("name");
    let mut y = reg.top() - 3.0 - NAME;
    put(x0, y, x1 - x0, NAME, VALUE, name.as_deref().unwrap_or(sheet));
    y -= 3.5 + ADDRESS;
    let under: Vec<String> = known("address").into_iter().chain(name.is_some().then(|| sheet.to_string())).collect();
    put(x0, y, x1 - x0, ADDRESS, CAPTION, &under.join(" \u{b7} "));
    let rule = y - 3.5;
    let facts: Vec<(String, String)> = FACTS.iter().filter_map(|k| Some((text(&format!("data_export.info.{k}")), known(k)?))).collect();
    let w = (x1 - x0) / facts.len().max(3) as f64;
    for (i, (what, v)) in facts.iter().enumerate() {
        let x = x0 + w * i as f64;
        put(x, rule - 2.0 - CAPTION, w - 3.0, CAPTION, 1.8, what);
        put(x, rule - 3.5 - CAPTION - VALUE, w - 3.0, VALUE, CAPTION, v);
    }
    pen.line(vec![[x0, rule], [x1, rule]], false, 0.5, TITLES);
    Ok(())
}
