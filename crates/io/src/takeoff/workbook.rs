// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The estimate workbook: one file an estimator opens without the ERP. Sheets `Summary`,
//! `Quantities` (material by storey) and `Layers` (one row per layer). Quantities and costs are
//! written as numbers; empty cells stay empty. A layer without a usable rate shows "no rate" in
//! its rate and cost cells and the total is marked incomplete. The model is only read.
//! With project parameters `Classification.<system>` (DIN 276, Uniclass...) every layer row
//! carries the element's code per system and the sheet `Classification` sums by code.

use std::collections::BTreeMap;
use std::path::Path;

use ddc_model::{Model, CLASSIFICATION_PREFIX};
use rust_xlsxwriter::{Format, Workbook, Worksheet};

use super::{collect_layers_ro, estimate, Estimate, LayerRow, LAYERS_FORMAT};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn num(ws: &mut Worksheet, r: u32, c: u16, v: Option<f64>) -> Result<(), String> {
    if let Some(x) = v.filter(|x| x.is_finite()) {
        ws.write_number(r, c, x).map_err(err)?;
    }
    Ok(())
}

fn text(ws: &mut Worksheet, r: u32, c: u16, v: &str) -> Result<(), String> {
    if !v.is_empty() {
        ws.write_string(r, c, v).map_err(err)?;
    }
    Ok(())
}

fn header(ws: &mut Worksheet, cols: &[&str]) -> Result<(), String> {
    let bold = Format::new().set_bold();
    for (c, h) in cols.iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *h, &bold).map_err(err)?;
    }
    ws.set_freeze_panes(1, 0).map_err(err)?;
    Ok(())
}

/// Writes the workbook of `m` to `path` and returns the estimate it contains.
/// Classification systems of the project and each layer's code per system (own value, else its type's).
fn layer_codes(m: &Model, owned: &[super::layers::ElementLayer]) -> Result<(Vec<String>, Vec<Vec<Option<String>>>), String> {
    let mut defs: Vec<_> = m.params().map_err(err)?.into_iter().filter(|d| d.spec.name.starts_with(CLASSIFICATION_PREFIX)).collect();
    defs.sort_by(|a, b| a.spec.name.cmp(&b.spec.name));
    let systems = defs.iter().map(|d| d.spec.name[CLASSIFICATION_PREFIX.len()..].to_string()).collect();
    let mut codes = vec![];
    for ((table, id), _) in owned {
        let mut row = vec![];
        for d in &defs {
            let v = m.param_value_of(d, table, *id).map_err(err)?;
            row.push(v.map(|v| v.text().trim().to_string()).filter(|t| !t.is_empty()));
        }
        codes.push(row);
    }
    Ok((systems, codes))
}

pub fn write_estimate_xlsx(m: &Model, path: &Path) -> Result<Estimate, String> {
    let owned = collect_layers_ro(m)?;
    let (systems, codes) = layer_codes(m, &owned)?;
    let layers: Vec<LayerRow> = owned.into_iter().map(|x| x.1).collect();
    let est = estimate(m, &layers)?;
    let lang = crate::words::model_lang(m, "en");
    let w = |k: &str| crate::words::text(&lang, k);
    let no_rate = w("io.w.est_no_rate");
    let priced: BTreeMap<(&str, i64), (f64, &str, f64, f64)> =
        est.lines.iter().map(|l| ((l.layer.element_key.as_str(), l.layer.layer_index), (l.rate, l.unit.as_str(), l.qty, l.cost))).collect();

    let mut wb = Workbook::new();

    let ws = wb.add_worksheet();
    ws.set_name("Summary").map_err(err)?;
    header(ws, &["Item", "Value"])?;
    let elements: std::collections::BTreeSet<&str> = layers.iter().map(|l| l.element_key.as_str()).collect();
    let status = est.note(&lang).unwrap_or_else(|| w("io.w.est_complete"));
    let rows: [(String, Option<f64>, String); 8] = [
        ("Layered elements".into(), Some(elements.len() as f64), String::new()),
        ("Layers".into(), Some(layers.len() as f64), String::new()),
        ("Priced layers".into(), Some(est.lines.len() as f64), String::new()),
        ("Total cost".into(), Some(est.total), String::new()),
        ("Materials without a usable rate".into(), None, est.unpriced.join(", ")),
        ("Layer format".into(), None, LAYERS_FORMAT.to_string()),
        (w("io.w.est_status"), None, status.clone()),
        (w("io.w.est_priced_pct"), Some(est.priced_percent().floor()), String::new()),
    ];
    for (k, (label, n, t)) in rows.iter().enumerate() {
        let r = k as u32 + 1;
        text(ws, r, 0, label)?;
        num(ws, r, 1, *n)?;
        text(ws, r, 1, t)?;
    }
    if !est.complete() {
        // the total sits next to its warning, so a copied figure carries it
        text(ws, 4, 2, &status)?;
    }
    ws.set_column_width(0, 34).map_err(err)?;

    // material by storey
    // [area, volume, mass, cost, layers without a rate, layers]
    let mut agg: BTreeMap<(String, String), [f64; 6]> = BTreeMap::new();
    for l in &layers {
        let a = agg.entry((l.storey.clone().unwrap_or_default(), l.material.clone())).or_default();
        a[0] += l.area_net_m2;
        a[1] += l.volume_m3;
        a[2] += l.mass_kg.unwrap_or(0.0);
        a[5] += 1.0;
        match priced.get(&(l.element_key.as_str(), l.layer_index)) {
            Some(p) => a[3] += p.3,
            None => a[4] += 1.0,
        }
    }
    let ws = wb.add_worksheet();
    ws.set_name("Quantities").map_err(err)?;
    header(ws, &["Storey", "Material", "Net area m2", "Volume m3", "Mass kg", "Cost", "Note", "Density from", "Rate source"])?;
    for (k, ((storey, material), a)) in agg.iter().enumerate() {
        let r = k as u32 + 1;
        text(ws, r, 0, storey)?;
        text(ws, r, 1, material)?;
        if a[2] > 0.0 {
            let (key, source) = m.density_origin(material).map_err(|e| e.to_string())?;
            let from = key.trim_start_matches("materials.mat.value_").replace("unsourced", "without source");
            text(ws, r, 7, &if source.is_empty() { from } else { format!("{from}: {source}") })?;
        }
        if let Some(source) = m.material_rate_source(material).map_err(|e| e.to_string())? {
            text(ws, r, 8, &source)?;
        }
        for (j, v) in a[..3].iter().enumerate() {
            num(ws, r, 2 + j as u16, Some(*v))?;
        }
        if a[4] == a[5] {
            text(ws, r, 5, &no_rate)?;
        } else {
            num(ws, r, 5, Some(a[3]))?;
            if a[4] > 0.0 {
                let n = format!("{}", a[4] as u64);
                let of = format!("{}", a[5] as u64);
                text(ws, r, 6, &crate::words::text_with(&lang, "io.w.est_part_unpriced", &[("n", &n), ("of", &of)]))?;
            }
        }
    }
    ws.set_column_width(1, 24).map_err(err)?;

    let ws = wb.add_worksheet();
    ws.set_name("Layers").map_err(err)?;
    header(
        ws,
        &[
            "Element", "Type", "Storey", "Type name", "Layer", "Material", "Function", "Thickness m", "Net area m2", "Volume m3",
            "Mass kg", "Cost code", "Cost item", "Cost unit", "Cost qty", "Rate", "Rate unit", "Cost",
        ],
    )?;
    for (j, sys) in systems.iter().enumerate() {
        text(ws, 0, 18 + j as u16, &format!("{CLASSIFICATION_PREFIX}{sys}"))?;
    }
    for (k, l) in layers.iter().enumerate() {
        let r = k as u32 + 1;
        text(ws, r, 0, &l.element_key)?;
        text(ws, r, 1, &l.element_type)?;
        text(ws, r, 2, l.storey.as_deref().unwrap_or(""))?;
        text(ws, r, 3, &l.type_name)?;
        num(ws, r, 4, Some(l.layer_index as f64))?;
        text(ws, r, 5, &l.material)?;
        text(ws, r, 6, super::layer_function(&l.material).unwrap_or(""))?;
        num(ws, r, 7, Some(l.thickness_m))?;
        num(ws, r, 8, Some(l.area_net_m2))?;
        num(ws, r, 9, Some(l.volume_m3))?;
        num(ws, r, 10, l.mass_kg)?;
        if let Some(c) = &l.cost {
            text(ws, r, 11, &c.code)?;
            text(ws, r, 12, &c.name)?;
            text(ws, r, 13, &c.unit)?;
            num(ws, r, 14, c.qty)?;
        }
        if let Some((rate, unit, _, cost)) = priced.get(&(l.element_key.as_str(), l.layer_index)) {
            num(ws, r, 15, Some(*rate))?;
            text(ws, r, 16, unit)?;
            num(ws, r, 17, Some(*cost))?;
        } else {
            text(ws, r, 15, &no_rate)?;
            text(ws, r, 17, &no_rate)?;
        }
        for (j, c) in codes[k].iter().enumerate() {
            text(ws, r, 18 + j as u16, c.as_deref().unwrap_or(""))?;
        }
    }
    ws.set_column_width(5, 20).map_err(err)?;

    if !systems.is_empty() {
        // [area, volume, mass, cost, layers]; a layer without a code sums under an empty code
        let mut by: BTreeMap<(usize, String), [f64; 5]> = BTreeMap::new();
        for (k, l) in layers.iter().enumerate() {
            for (j, c) in codes[k].iter().enumerate() {
                let a = by.entry((j, c.clone().unwrap_or_default())).or_default();
                a[0] += l.area_net_m2;
                a[1] += l.volume_m3;
                a[2] += l.mass_kg.unwrap_or(0.0);
                a[3] += priced.get(&(l.element_key.as_str(), l.layer_index)).map_or(0.0, |p| p.3);
                a[4] += 1.0;
            }
        }
        let ws = wb.add_worksheet();
        ws.set_name("Classification").map_err(err)?;
        header(ws, &["System", "Code", "Net area m2", "Volume m3", "Mass kg", "Cost", "Layers"])?;
        for (k, ((j, code), a)) in by.iter().enumerate() {
            let r = k as u32 + 1;
            text(ws, r, 0, &systems[*j])?;
            text(ws, r, 1, code)?;
            for (c, v) in a.iter().enumerate() {
                num(ws, r, 2 + c as u16, Some(*v))?;
            }
        }
        ws.set_column_width(0, 16).map_err(err)?;
    }

    crate::fsutil::replace_durably(path, |p| crate::fsutil::save_book(&mut wb, p).map_err(|e| e.to_string()))
        .map_err(err)?;
    Ok(est)
}
