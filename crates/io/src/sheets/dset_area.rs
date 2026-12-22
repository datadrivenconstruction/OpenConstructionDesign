// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The area and finishes schedules of a drawing set, built from the model: the area schedule
//! counts rooms by the measurement standard of the project's norm pack (`area_std`), the
//! finishes schedule lists the finishes of every room (`finishes`). Both name the pack and the
//! standard in their title, so a printed sheet says by what rule its numbers were made.

use std::sync::OnceLock;

use ddc_model::checks::norm_pack::{NormPack, PackSet};
use ddc_model::{AreaLevel, AreaMethod, AreaPlanReport, AreaReport, Din277, FinishSource, Model};

use super::table::Table;
use super::{LengthUnits, SheetError};

/// Keys of the two schedules built here.
pub const AREAS: &str = "areas";
pub const FINISHES: &str = "finishes";
/// The DIN 277 area plan schedule: categories by storey.
pub const AREA_PLAN: &str = "din277";

type Text<'a> = &'a dyn Fn(&str) -> String;

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

fn packs() -> &'static PackSet {
    static SET: OnceLock<PackSet> = OnceLock::new();
    SET.get_or_init(PackSet::embedded)
}

/// The pack of the project: the stored choice, else the catalog's default for the language.
pub fn project_pack(m: &Model, text: Text) -> Result<NormPack, SheetError> {
    let set = packs();
    let stored = m.norm_locale().map_err(me)?.pack;
    let default = text("dset.area.default_pack");
    let id = if set.has(&stored) {
        stored
    } else if set.has(&default) {
        default
    } else {
        "generic".to_string()
    };
    set.resolve(&id).map_err(me)
}

fn num(v: f64, sep: &str) -> String {
    format!("{v:.2}").replace('.', sep)
}

/// The area unit of the sheet and how many of it a square metre makes.
fn area_in(units: LengthUnits, text: Text) -> (String, f64) {
    match units {
        LengthUnits::Imperial => (super::SQ_FT.to_string(), 1.0 / (0.3048 * 0.3048)),
        LengthUnits::Metric => (text("sheets.paper.area_unit"), 1.0),
    }
}

/// A column title that ends in the language's square metres, ending in `unit` instead.
fn titled_in(title: String, unit: &str, units: LengthUnits) -> String {
    if units == LengthUnits::Metric {
        return title;
    }
    let commas = [',', '\u{ff0c}', '\u{60c}'];
    let cut = title.rfind(commas).or_else(|| title.rfind(' ')).unwrap_or(title.len());
    format!("{}, {unit}", title[..cut].trim_end())
}

fn area_title(r: &AreaReport, text: Text) -> String {
    let std = text(&format!("dset.area.std.{}", r.method.key()));
    format!("{} ({}, {})", text("dset.area.title"), std, r.pack)
}

/// The area schedule table of a report.
pub fn area_table(r: &AreaReport, text: Text, units: LengthUnits) -> Table {
    let mut t = all_areas(r, text, units);
    // the standard counts every net area in full: one column says it
    if !t.rows.is_empty() && t.rows.iter().all(|r| r[3] == r[4]) {
        t.header.remove(3);
        t.rows.iter_mut().for_each(|r| drop(r.remove(3)));
    }
    t
}

fn all_areas(r: &AreaReport, text: Text, units: LengthUnits) -> Table {
    let sep = text("dset.area.decimal");
    let (unit, per) = area_in(units, text);
    let area = |v: f64| num(v * per, &sep);
    let mut header: Vec<String> = ["storey", "use", "rooms", "net"]
        .iter()
        .map(|k| text(&format!("dset.area.col.{k}")))
        .collect();
    header.push(format!("{}, {unit}", super::dset_content::material_name(&text(&format!("dset.area.std.{}", r.method.key())))));
    let mut rows = vec![];
    let mut rooms = 0;
    for s in &r.storeys {
        for u in &s.uses {
            rows.push(vec![
                s.name.clone(),
                text(&format!("dset.area.use.{}", u.class)),
                u.rooms.to_string(),
                area(u.net),
                area(u.counted),
            ]);
        }
        let net: f64 = s.uses.iter().map(|u| u.net).sum();
        let counted: f64 = s.uses.iter().map(|u| u.counted).sum();
        rows.push(vec![
            s.name.clone(),
            text("dset.area.total_storey"),
            s.rooms.to_string(),
            area(net),
            area(counted),
        ]);
        let geo = match r.method {
            AreaMethod::Gross => s.gross.map(|v| ("dset.area.gross", v)),
            AreaMethod::GrossInternal => s.gross_internal.map(|v| ("dset.area.gia", v)),
            _ => None,
        };
        if let Some((k, v)) = geo {
            rows.push(vec![s.name.clone(), text(k), String::new(), String::new(), area(v)]);
        }
        rooms += s.rooms;
    }
    let net: f64 = r.storeys.iter().flat_map(|s| &s.uses).map(|u| u.net).sum();
    rows.push(vec![
        text("dset.area.total"),
        String::new(),
        rooms.to_string(),
        area(net),
        area(r.total),
    ]);
    if r.fallback {
        rows.push(vec![text("dset.area.fallback"), String::new(), String::new(), String::new(), String::new()]);
    }
    Table { title: area_title(r, text), header, rows, swatches: vec![] }
}

/// The area schedule of the model; no rooms: an empty table.
pub fn areas(m: &Model, text: Text, units: LengthUnits) -> Result<Table, SheetError> {
    let pack = project_pack(m, text)?;
    Ok(area_table(&m.area_report(&pack).map_err(me)?, text, units))
}

pub(super) fn finish_name(id: &str, text: Text) -> String {
    let key = format!("dset.finish.{id}");
    let t = text(&key);
    if t == key { id.to_string() } else { t }
}

/// The floor finish of every room tag of `d` in the sheet's language.
pub(super) fn localize_finish(d: &mut ddc_model::PlanView, text: Text) {
    for p in &mut d.prims {
        match p {
            ddc_model::ViewPrim::RoomTag { finish: Some(f), .. } => *f = finish_name(f, text),
            ddc_model::ViewPrim::Tag { tag } => {
                if let Some(f) = &mut tag.text.finish {
                    *f = finish_name(f, text);
                }
            }
            _ => {}
        }
    }
}

/// The finishes schedule of the model; no rooms: an empty table.
pub fn finishes(m: &Model, text: Text, units: LengthUnits) -> Result<Table, SheetError> {
    let pack = project_pack(m, text)?;
    let sep = text("dset.area.decimal");
    let (unit, per) = area_in(units, text);
    let header: Vec<String> = [
        "storey", "number", "name", "floor", "walls", "ceiling", "floor_area", "wall_area", "basis",
    ]
    .iter()
    .map(|k| match *k {
        "floor_area" | "wall_area" => titled_in(text(&format!("dset.finish.col.{k}")), &unit, units),
        _ => text(&format!("dset.finish.col.{k}")),
    })
    .collect();
    let rows = m
        .room_finishes(&pack)
        .map_err(me)?
        .into_iter()
        .map(|f| {
            let basis = match f.source {
                FinishSource::Param => "param",
                FinishSource::Pack => "pack",
                FinishSource::Rule => "rule",
            };
            vec![
                f.level_name,
                f.number,
                f.name,
                finish_name(&f.floor, text),
                finish_name(&f.walls, text),
                finish_name(&f.ceiling, text),
                num(f.floor_area * per, &sep),
                num(f.wall_area * per, &sep),
                text(&format!("dset.finish.basis.{basis}")),
            ]
        })
        .collect();
    Ok(Table { title: text("dset.finish.title"), header, rows, swatches: vec![] })
}

/// The DIN 277 schedule of a report: one row per category and per total (NUF, TF, VF, NRF, KGF,
/// BGF), one column per storey and the building.
pub fn din277_table(r: &AreaPlanReport, text: Text, units: LengthUnits) -> Table {
    let sep = text("dset.area.decimal");
    let (unit, per) = area_in(units, text);
    let cols: Vec<&AreaLevel> = r.levels.iter().chain(std::iter::once(&r.total)).collect();
    let mut header = vec![text("area_plan.col.category")];
    header.extend(r.levels.iter().map(|l| l.name.clone()));
    header.push(format!("{}, {unit}", text("area_plan.col.total")));
    let opt = |v: Option<f64>| v.map(|v| num(v * per, &sep)).unwrap_or_default();
    let mut rows: Vec<Vec<String>> = vec![];
    let mut row = |label: String, f: &dyn Fn(&AreaLevel) -> Option<f64>| {
        let mut r = vec![label];
        r.extend(cols.iter().map(|l| opt(f(l))));
        rows.push(r);
    };
    for c in Din277::ALL.into_iter().filter(|c| c.is_nuf()) {
        row(text(&c.label_key()), &move |l| Some(l.by_cat[c.index()]));
    }
    row(text("area_plan.sum.nuf"), &|l| Some(l.nuf()));
    row(text(&Din277::Tf.label_key()), &|l| Some(l.tf()));
    row(text(&Din277::Vf.label_key()), &|l| Some(l.vf()));
    row(text("area_plan.sum.nrf"), &|l| Some(l.nrf()));
    row(text("area_plan.sum.kgf"), &|l| l.kgf());
    row(text("area_plan.sum.bgf"), &|l| l.bgf);
    if r.total.guessed > 0 {
        let n = r.total.guessed.to_string();
        let mut note = vec![text("area_plan.guessed").replace("{n}", &n)];
        note.extend(cols.iter().map(|_| String::new()));
        rows.push(note);
    }
    Table { title: text("area_plan.title"), header, rows, swatches: vec![] }
}

/// The DIN 277 schedule of the model; no rooms and no outline: an empty table.
pub fn din277(m: &Model, text: Text, units: LengthUnits) -> Result<Table, SheetError> {
    let r = m.area_plan_report().map_err(me)?;
    if r.levels.is_empty() {
        return Ok(Table { title: text("area_plan.title"), header: vec![], rows: vec![], swatches: vec![] });
    }
    Ok(din277_table(&r, text, units))
}
