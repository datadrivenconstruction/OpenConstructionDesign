// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The estimate workbook: one file an estimator opens without the ERP. Sheets `Summary`,
//! `Quantities` (material by storey) and `Layers` (one row per layer). Quantities and costs are
//! written as numbers; empty cells stay empty. The model is only read.

use std::collections::BTreeMap;
use std::path::Path;

use ddc_model::Model;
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
pub fn write_estimate_xlsx(m: &Model, path: &Path) -> Result<Estimate, String> {
    let all = collect_layers_ro(m)?;
    // classification codes per element (own over type); a column per system the project uses
    let mut codes: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for ((kind, id), l) in &all {
        if !codes.contains_key(&l.element_key) {
            codes.insert(l.element_key.clone(), m.codes_of(kind, *id).map_err(err)?);
        }
    }
    let systems: Vec<String> = codes
        .values()
        .flatten()
        .map(|c| c.0.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let code_of = |key: &str, sys: &str| -> String {
        codes.get(key).and_then(|v| v.iter().find(|c| c.0 == sys)).map(|c| c.1.clone()).unwrap_or_default()
    };
    let layers: Vec<LayerRow> = all.into_iter().map(|x| x.1).collect();
    let est = estimate(m, &layers)?;
    let priced: BTreeMap<(&str, i64), (f64, &str, f64, f64)> =
        est.lines.iter().map(|l| ((l.layer.element_key.as_str(), l.layer.layer_index), (l.rate, l.unit.as_str(), l.qty, l.cost))).collect();

    let mut wb = Workbook::new();

    let ws = wb.add_worksheet();
    ws.set_name("Summary").map_err(err)?;
    header(ws, &["Item", "Value"])?;
    let elements: std::collections::BTreeSet<&str> = layers.iter().map(|l| l.element_key.as_str()).collect();
    let rows: [(&str, Option<f64>, String); 6] = [
        ("Layered elements", Some(elements.len() as f64), String::new()),
        ("Layers", Some(layers.len() as f64), String::new()),
        ("Priced layers", Some(est.lines.len() as f64), String::new()),
        ("Total cost", Some(est.total), String::new()),
        ("Materials without a usable rate", None, est.unpriced.join(", ")),
        ("Layer format", None, LAYERS_FORMAT.to_string()),
    ];
    for (k, (label, n, t)) in rows.iter().enumerate() {
        let r = k as u32 + 1;
        text(ws, r, 0, label)?;
        num(ws, r, 1, *n)?;
        text(ws, r, 1, t)?;
    }
    ws.set_column_width(0, 34).map_err(err)?;

    // material by storey
    let mut agg: BTreeMap<(String, String), [f64; 4]> = BTreeMap::new();
    for l in &layers {
        let a = agg.entry((l.storey.clone().unwrap_or_default(), l.material.clone())).or_default();
        a[0] += l.area_net_m2;
        a[1] += l.volume_m3;
        a[2] += l.mass_kg.unwrap_or(0.0);
        if let Some(p) = priced.get(&(l.element_key.as_str(), l.layer_index)) {
            a[3] += p.3;
        }
    }
    let ws = wb.add_worksheet();
    ws.set_name("Quantities").map_err(err)?;
    header(ws, &["Storey", "Material", "Net area m2", "Volume m3", "Mass kg", "Cost"])?;
    for (k, ((storey, material), a)) in agg.iter().enumerate() {
        let r = k as u32 + 1;
        text(ws, r, 0, storey)?;
        text(ws, r, 1, material)?;
        for (j, v) in a.iter().enumerate() {
            num(ws, r, 2 + j as u16, Some(*v))?;
        }
    }
    ws.set_column_width(1, 24).map_err(err)?;

    // quantities per classification code: one block per system, uncoded layers under an empty code
    if !systems.is_empty() {
        let ws = wb.add_worksheet();
        ws.set_name("Classification").map_err(err)?;
        header(ws, &["System", "Code", "Title", "Net area m2", "Volume m3", "Mass kg", "Cost"])?;
        let mut r = 1u32;
        for sys in &systems {
            let titles = ddc_model::classification::system(sys)
                .and_then(|s| m.class_table(s).ok().flatten())
                .unwrap_or_default();
            let mut by: BTreeMap<String, [f64; 4]> = BTreeMap::new();
            for l in &layers {
                let a = by.entry(code_of(&l.element_key, sys)).or_default();
                a[0] += l.area_net_m2;
                a[1] += l.volume_m3;
                a[2] += l.mass_kg.unwrap_or(0.0);
                if let Some(p) = priced.get(&(l.element_key.as_str(), l.layer_index)) {
                    a[3] += p.3;
                }
            }
            for (code, a) in &by {
                text(ws, r, 0, sys)?;
                text(ws, r, 1, code)?;
                text(ws, r, 2, titles.iter().find(|t| &t.code == code).map_or("", |t| t.title.as_str()))?;
                for (j, v) in a.iter().enumerate() {
                    num(ws, r, 3 + j as u16, Some(*v))?;
                }
                r += 1;
            }
        }
        ws.set_column_width(2, 30).map_err(err)?;
    }

    let ws = wb.add_worksheet();
    ws.set_name("Layers").map_err(err)?;
    let mut cols: Vec<&str> = vec![
        "Element", "Type", "Storey", "Type name", "Layer", "Material", "Function", "Thickness m", "Net area m2", "Volume m3",
        "Mass kg", "Cost code", "Cost item", "Cost unit", "Cost qty", "Rate", "Rate unit", "Cost",
    ];
    let first_code = cols.len() as u16;
    cols.extend(systems.iter().map(String::as_str));
    header(ws, &cols)?;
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
        }
        for (j, sys) in systems.iter().enumerate() {
            text(ws, r, first_code + j as u16, &code_of(&l.element_key, sys))?;
        }
    }
    ws.set_column_width(5, 20).map_err(err)?;

    wb.save(path).map_err(err)?;
    Ok(est)
}
