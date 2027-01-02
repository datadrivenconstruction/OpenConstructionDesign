// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The area and finishes schedules of a drawing set, built from the model: the area schedule
//! counts rooms by the measurement standard of the project's norm pack (`area_std`), the
//! finishes schedule lists the finishes of every room (`finishes`). Both name the pack and the
//! standard in their title, so a printed sheet says by what rule its numbers were made.

use std::sync::OnceLock;

use ddc_model::checks::norm_pack::{NormPack, PackSet};
use ddc_model::{AreaLevel, AreaMethod, AreaPlanReport, AreaReport, Din277, FinishSource, Model};

use super::table::{Swatch, Table};
use super::{LengthUnits, SheetError};

/// Keys of the two schedules built here.
pub const AREAS: &str = "areas";
pub const FINISHES: &str = "finishes";
/// The DIN 277 area plan schedule: categories by storey.
pub const AREA_PLAN: &str = "din277";

/// An own area scheme's schedule: this and the scheme's number.
pub const SCHEME: &str = "area_scheme:";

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
    // a sum over nothing is -0.0 and would print with a minus
    format!("{:.2}", v + 0.0).replace('.', sep)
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
    let mut t = area_table(&m.area_report(&pack).map_err(me)?, text, units);
    let out = m.rooms_not_counted().map_err(me)?;
    let sep = text("dset.area.decimal");
    let (_, per) = area_in(units, text);
    // columns: storey, use, rooms, net, and what the method counts
    let width = t.header.len();
    let mut row = |storey: &str, what: String, rooms: usize, area: f64| {
        let mut r = vec![storey.to_string(), what, rooms.to_string(), num(area * per, &sep)];
        r.resize(width, String::new());
        t.rows.push(r);
    };
    if !out.is_empty() && width >= 4 {
        row("", text("area_scheme.not_counted"), out.len(), out.iter().map(|o| o.area).sum());
        for o in &out {
            row(&o.level_name, format!("{} {}", o.number, o.name).trim().to_string(), 1, o.area);
        }
    }
    Ok(t)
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
        "storey", "number", "name", "floor", "walls", "ceiling", "floor_area", "wall_area", "openings", "wall_net", "basis",
    ]
    .iter()
    .map(|k| match *k {
        "floor_area" | "wall_area" | "openings" | "wall_net" => titled_in(text(&format!("dset.finish.col.{k}")), &unit, units),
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
                num(f.openings_area * per, &sep),
                num((f.wall_area - f.openings_area) * per, &sep),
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

/// Key and name of the schedule of every own area scheme.
pub fn scheme_tables(m: &Model) -> Vec<(String, String)> {
    let all = m.numbered_schemes().unwrap_or_default();
    all.into_iter().map(|(n, name)| (format!("{SCHEME}{n}"), name)).collect()
}

/// The schedule of the own area scheme `key` names: its areas by storey, what is drawn and what
/// the user counts of it. None: another table; a deleted scheme: an empty table.
pub fn scheme(m: &Model, key: &str, text: Text, units: LengthUnits) -> Result<Option<Table>, SheetError> {
    if !key.starts_with(SCHEME) {
        return Ok(None);
    }
    let Some((_, title)) = scheme_tables(m).into_iter().find(|t| t.0 == key) else {
        return Ok(Some(Table { title: text("area_scheme.title"), ..Table::default() }));
    };
    let levels = m.scheme_report(&title).map_err(me)?;
    let out = m.rooms_not_counted().map_err(me)?;
    let mut t = Table { title, ..Table::default() };
    if levels.is_empty() && out.is_empty() {
        return Ok(Some(t));
    }
    let sep = text("dset.area.decimal");
    let (unit, per) = area_in(units, text);
    let area = |v: f64| num(v * per, &sep);
    t.header = vec![
        String::new(),
        text("dset.area.col.storey"),
        text("props.name"),
        format!("{}, {unit}", text("area_scheme.drawn")),
        format!("{}, %", text("area_scheme.share")),
        format!("{}, {unit}", text("area_scheme.counted")),
    ];
    let sum = |t: &mut Table, storey: &str, drawn: f64, counted: f64| {
        t.rows.push(vec![String::new(), storey.into(), text("dset.total"), area(drawn), String::new(), area(counted)]);
        t.swatches.push(Swatch::None);
    };
    for l in &levels {
        for a in &l.areas {
            let share = format!("{}", (a.share * 100.0).round() / 100.0).replace('.', &sep);
            t.rows.push(vec![String::new(), l.name.clone(), a.name.clone(), area(a.area()), share, area(a.counted())]);
            t.swatches.push(Swatch::Colour { rgb: a.rgb });
        }
        if levels.len() > 1 {
            sum(&mut t, &l.name, l.drawn(), l.counted());
        }
    }
    let (drawn, counted) = levels.iter().fold((0.0, 0.0), |s, l| (s.0 + l.drawn(), s.1 + l.counted()));
    sum(&mut t, "", drawn, counted);
    let mut left = |storey: &str, what: String, v: f64| {
        t.rows.push(vec![String::new(), storey.into(), what, area(v), String::new(), String::new()]);
        t.swatches.push(Swatch::None);
    };
    if !out.is_empty() {
        let what = format!("{}: {}", text("area_scheme.not_counted"), out.len());
        left("", what, out.iter().map(|o| o.area).sum());
        for o in &out {
            left(&o.level_name, format!("{} {}", o.number, o.name).trim().to_string(), o.area);
        }
    }
    Ok(Some(t))
}

/// The DIN 277 schedule of the model; no rooms and no outline: an empty table.
pub fn din277(m: &Model, text: Text, units: LengthUnits) -> Result<Table, SheetError> {
    let r = m.area_plan_report().map_err(me)?;
    let out = m.rooms_not_counted().map_err(me)?;
    let sep = text("dset.area.decimal");
    let (unit, per) = area_in(units, text);
    // a storey of nothing but courtyards has no column, its rooms are listed all the same
    let mut t = if !r.levels.is_empty() {
        din277_table(&r, text, units)
    } else {
        let header = if out.is_empty() {
            vec![]
        } else {
            vec![text("area_plan.col.category"), format!("{}, {unit}", text("area_plan.col.total"))]
        };
        Table { title: text("area_plan.title"), header, rows: vec![], swatches: vec![] }
    };
    let label = text("area_scheme.not_counted");
    // one row each: its area under its storey and in the building column
    let mut row = |what: String, level: Option<i64>, area: f64| {
        let v = num(area * per, &sep);
        let mut cells = vec![what];
        cells.extend(r.levels.iter().map(|l| match level {
            Some(id) if id == l.level => v.clone(),
            _ => String::new(),
        }));
        cells.push(v.clone());
        t.rows.push(cells);
    };
    if !out.is_empty() {
        row(format!("{label}: {}", out.len()), None, out.iter().map(|o| o.area).sum());
        for o in &out {
            row(format!("{label}: {}", format!("{} {}", o.number, o.name).trim()), Some(o.level), o.area);
        }
    }
    Ok(t)
}
