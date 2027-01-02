// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tables of a drawing set built from the model each time a sheet is drawn: general notes,
//! building data, build-ups of walls, floors and roofs, members of the structure, quantities by
//! category and by material; a total row under a model schedule (`doors#total`); and the door
//! and window types drawn to scale with their sizes and counts.

use std::collections::BTreeMap;

use ddc_model::{AreaMethod, Model};

use super::dset_content::{material_name, member_types};
use super::set::Ctx;
use super::table::{Room, Swatch, Table};
use super::{format_length, hatch_rings, text_w, LengthUnits, Pen, SheetError, SCHED};

pub const NOTES: &str = "notes";
pub const BUILDING: &str = "building";
pub const BUILDUPS: &str = "buildups";
pub const MEMBERS: &str = "members";
pub const QUANTITIES: &str = "quantities";
pub const MATERIALS: &str = "materials";
/// Door and window types drawn in a grid; not a table.
pub const OPENING_TYPES: &str = "opening_types";
/// Ending of a schedule key that asks for a total row.
pub const TOTAL: &str = "#total";
/// Tables this module builds.
pub const BLOCKS: [&str; 6] = [NOTES, BUILDING, BUILDUPS, MEMBERS, QUANTITIES, MATERIALS];

const FT: f64 = 0.3048;

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

fn sql(e: rusqlite::Error) -> SheetError {
    SheetError(e.to_string())
}

/// Lengths, areas and volumes in the units of the sheet.
pub(super) struct Units {
    imperial: bool,
    sep: String,
}

impl Units {
    pub(super) fn of(ctx: &Ctx) -> Units {
        Units { imperial: ctx.units == LengthUnits::Imperial, sep: (ctx.text)("dset.area.decimal") }
    }
    /// A quantity of dimension `dim` (1 length, 2 area, 3 volume); nothing measured is blank.
    pub(super) fn qty(&self, v: f64, dim: i32) -> String {
        if v <= 0.0 {
            return String::new();
        }
        let k = if self.imperial { FT.powi(-dim) } else { 1.0 };
        format!("{:.2}", v * k).replace('.', &self.sep)
    }
    fn unit(&self, dim: usize) -> &'static str {
        match self.imperial {
            true => ["", "ft", "ft²", "ft³"][dim],
            false => ["", "m", "m²", "m³"][dim],
        }
    }
    pub(super) fn head(&self, name: String, dim: usize) -> String {
        format!("{name}, {}", self.unit(dim))
    }
    fn mass(&self, kg: f64) -> String {
        if kg <= 0.0 {
            return String::new();
        }
        format!("{:.2}", kg / 1000.0).replace('.', &self.sep)
    }
}

/// A block by key; None: not a key of this module.
pub(super) fn block(m: &Model, key: &str, ctx: &Ctx) -> Result<Option<Table>, SheetError> {
    if let Some(kind) = key.strip_prefix(super::dset_services::LISTS) {
        return super::dset_services::table(m, kind, ctx).map(Some);
    }
    if let Some(rest) = key.strip_prefix(super::assembly::PARTS) {
        return super::assembly::parts_table(m, rest, ctx).map(Some);
    }
    Ok(Some(match key {
        NOTES => notes(m, ctx)?,
        BUILDING => building(m, ctx)?,
        BUILDUPS => buildups(m, ctx)?,
        MEMBERS => members(m, ctx)?,
        QUANTITIES => quantities(m, ctx)?,
        MATERIALS => materials(m, ctx)?,
        _ => return Ok(None),
    }))
}

fn count(m: &Model, q: &str) -> Result<i64, SheetError> {
    m.sql().query_row(q, [], |r| r.get(0)).map_err(sql)
}

fn notes(m: &Model, ctx: &Ctx) -> Result<Table, SheetError> {
    let t = ctx.text;
    let units = if ctx.units == LengthUnits::Imperial { "units_ft" } else { "units_m" };
    let mut lines = vec![t(&format!("dset.notes.{units}"))];
    let levels = m.level_list().map_err(me)?;
    if let Some(l) = levels.iter().find(|l| l.2.abs() < 1e-6) {
        lines.push(t("dset.notes.zero").replace("{level}", &l.1));
    }
    lines.push(t("dset.notes.model"));
    lines.push(t("dset.notes.no_scaling"));
    if count(m, "SELECT count(*) FROM opening WHERE kind IN ('door','window')")? > 0 {
        lines.push(t("dset.notes.marks"));
    }
    if count(m, "SELECT count(*) FROM room")? > 0 {
        let pack = super::dset_area::project_pack(m, t)?;
        let std = AreaMethod::parse(&pack.conventions().area_standard).unwrap_or(AreaMethod::Net);
        lines.push(t("dset.notes.areas").replace("{standard}", &t(&format!("dset.area.std.{}", std.key()))));
    }
    if count(m, "SELECT count(*) FROM wall")? + count(m, "SELECT count(*) FROM slab")? > 0 {
        lines.push(t("dset.notes.buildups"));
    }
    Ok(Table {
        title: t("dset.notes.title"),
        header: vec![],
        rows: lines.into_iter().enumerate().map(|(k, s)| vec![(k + 1).to_string(), s]).collect(),
        swatches: vec![],
    })
}

/// The project field `key` is filled in: not blank, and not its own label left as the value.
pub(super) fn given(key: &str, v: &str, text: &dyn Fn(&str) -> String) -> bool {
    let v = v.trim().to_lowercase();
    !v.is_empty() && v != key && v != text(&format!("data_export.info.{key}")).trim().to_lowercase()
}

fn building(m: &Model, ctx: &Ctx) -> Result<Table, SheetError> {
    let (t, u) = (ctx.text, Units::of(ctx));
    let mut rows: Vec<Vec<String>> = vec![];
    let mut put = |k: &str, v: String| {
        if !v.is_empty() && v != "0" {
            rows.push(vec![t(&format!("dset.building.{k}")), v]);
        }
    };
    let info = m.project_info().map_err(me)?;
    for (k, v) in [("name", &info.name), ("address", &info.address), ("client", &info.client)] {
        let gap = || t("doctext.gap").replace("{what}", &t(&format!("data_export.info.{k}")));
        put(k, if given(k, v, t) { v.trim().to_string() } else { gap() });
    }
    let storeys = count(m, "SELECT count(DISTINCT level) FROM room")?.max(count(m, "SELECT count(DISTINCT level) FROM wall")?);
    put("storeys", storeys.to_string());
    if let Some(b) = m.walls_extent().map_err(me)? {
        put("size", format!("{} x {}", format_length(b[2] - b[0], ctx.units), format_length(b[3] - b[1], ctx.units)));
    }
    if let Some((a, b)) = m.built_extent().map_err(me)? {
        put("height", format_length(b - a, ctx.units));
    }
    let with = |v: f64, dim: usize| match u.qty(v, dim as i32) {
        s if s.is_empty() => s,
        s => format!("{s} {}", u.unit(dim)),
    };
    let vol: f64 =
        m.sql().query_row("SELECT COALESCE(sum(volume),0) FROM room_qty", [], |r| r.get(0)).map_err(sql)?;
    // net, gross and rooms from one report, so net never counts what gross leaves out
    let pack = super::dset_area::project_pack(m, t)?;
    let report = m.area_report(&pack).map_err(me)?;
    put("net", with(report.net, 2));
    if let Some(g) = report.gross {
        put("gross", with(g, 2));
    }
    put("volume", with(vol, 3));
    put("rooms", report.storeys.iter().map(|s| s.rooms).sum::<usize>().to_string());
    put("doors", count(m, "SELECT count(*) FROM opening WHERE kind='door'")?.to_string());
    put("windows", count(m, "SELECT count(*) FROM opening WHERE kind='window'")?.to_string());
    let off = m.rooms_not_counted().map_err(me)?;
    if !off.is_empty() {
        let area = with(off.iter().map(|o| o.area).sum(), 2);
        rows.push(vec![t("area_scheme.not_counted"), format!("{}; {area}", off.len())]);
    }
    Ok(Table { title: t("dset.building.title"), header: vec![], rows, swatches: vec![] })
}

/// (element kind, type name, layers (material, thickness, area m²)) of every type in use.
type Buildup = (&'static str, String, Vec<(String, f64, f64)>);

fn layers_in_use(m: &Model) -> Result<Vec<Buildup>, SheetError> {
    // the area of a layer is what its volume covers at its thickness
    let q = [
        (
            "wall",
            "SELECT t.id, t.name, l.material, l.thickness, sum(q.volume) FROM wall e JOIN wall_type t ON t.id=e.wtype
             JOIN wall_type_layer l ON l.wtype=t.id LEFT JOIN wall_qty q ON q.wall=e.id AND q.pos=l.pos
             GROUP BY t.id, l.pos ORDER BY t.name, t.id, l.pos",
        ),
        (
            "slab",
            "SELECT t.id, t.name, l.material, l.thickness, sum(q.volume) FROM slab e JOIN slab_type t ON t.id=e.stype
             JOIN slab_type_layer l ON l.stype=t.id LEFT JOIN slab_qty q ON q.slab=e.id AND q.pos=l.pos
             GROUP BY t.id, l.pos ORDER BY t.name, t.id, l.pos",
        ),
        (
            "roof",
            "SELECT t.id, t.name, l.material, l.thickness, sum(q.volume) FROM roof e JOIN slab_type t ON t.id=e.stype
             JOIN slab_type_layer l ON l.stype=t.id LEFT JOIN roof_qty q ON q.roof=e.id AND q.pos=l.pos
             GROUP BY t.id, l.pos ORDER BY t.name, t.id, l.pos",
        ),
        (
            "ceiling",
            "SELECT t.id, t.name, l.material, l.thickness, sum(q.volume) FROM ceiling e JOIN slab_type t ON t.id=e.stype
             JOIN slab_type_layer l ON l.stype=t.id LEFT JOIN ceiling_qty q ON q.ceiling=e.id AND q.pos=l.pos
             GROUP BY t.id, l.pos ORDER BY t.name, t.id, l.pos",
        ),
    ];
    let mut out: Vec<Buildup> = vec![];
    for (kind, q) in q {
        let mut st = m.sql().prepare(q).map_err(sql)?;
        type Row = (i64, String, String, f64, Option<f64>);
        let rows: Vec<Row> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .map_err(sql)?
            .collect::<Result<_, _>>()
            .map_err(sql)?;
        let mut last = None;
        for (id, name, material, thickness, volume) in rows {
            if last != Some(id) {
                out.push((kind, name, vec![]));
                last = Some(id);
            }
            let area = if thickness > 1e-9 { volume.unwrap_or(0.0) / thickness } else { 0.0 };
            if let Some(b) = out.last_mut() {
                b.2.push((material, thickness, area));
            }
        }
    }
    Ok(out)
}

fn buildups(m: &Model, ctx: &Ctx) -> Result<Table, SheetError> {
    let (t, u) = (ctx.text, Units::of(ctx));
    let (mut rows, mut swatches) = (vec![], vec![]);
    for (kind, name, layers) in layers_in_use(m)? {
        let many = layers.len() > 1;
        let sum: f64 = layers.iter().map(|l| l.1).sum();
        for (k, (material, thickness, area)) in layers.into_iter().enumerate() {
            let first = k == 0;
            rows.push(vec![
                String::new(),
                if first { t(&format!("type_dialog.warn.cat.{kind}")) } else { String::new() },
                if first { name.clone() } else { String::new() },
                (k + 1).to_string(),
                material_name(&material),
                format_length(thickness, ctx.units),
                u.qty(area, 2),
            ]);
            let (angles, step) = super::hatch_rule(&material);
            swatches.push(Swatch::Hatch { angles, step });
        }
        if many {
            let mut r = vec![String::new(); 7];
            r[4] = t("dset.total");
            r[5] = format_length(sum, ctx.units);
            rows.push(r);
            swatches.push(Swatch::None);
        }
    }
    let h = |k: &str| t(&format!("dset.col.{k}"));
    Ok(Table {
        title: t("dset.buildups.title"),
        header: vec![
            String::new(),
            h("element"),
            h("type"),
            h("layer"),
            h("material"),
            h("thickness"),
            u.head(h("area"), 2),
        ],
        rows,
        swatches,
    })
}

fn members(m: &Model, ctx: &Ctx) -> Result<Table, SheetError> {
    let (t, u) = (ctx.text, Units::of(ctx));
    let h = |k: &str| t(&format!("dset.col.{k}"));
    let types = member_types(m)?;
    let mut rows: Vec<Vec<String>> = types
        .iter()
        .map(|x| {
            vec![x.mark.clone(), x.name.clone(), material_name(&x.material), x.count.to_string(), u.qty(x.length, 1), u.qty(x.volume, 3)]
        })
        .collect();
    if !rows.is_empty() {
        rows.push(vec![
            t("dset.total"),
            String::new(),
            String::new(),
            types.iter().map(|x| x.count).sum::<usize>().to_string(),
            u.qty(types.iter().map(|x| x.length).sum(), 1),
            u.qty(types.iter().map(|x| x.volume).sum(), 3),
        ]);
    }
    Ok(Table {
        title: t("dset.members.title"),
        header: vec![h("mark"), h("type"), h("material"), h("count"), u.head(h("length"), 1), u.head(h("volume"), 3)],
        rows,
        swatches: vec![],
    })
}

fn quantities(m: &Model, ctx: &Ctx) -> Result<Table, SheetError> {
    let (t, u) = (ctx.text, Units::of(ctx));
    let h = |k: &str| t(&format!("dset.col.{k}"));
    let levels = m.level_totals().map_err(me)?;
    let mut rows = vec![];
    for (key, _) in ddc_model::SUMMARY_CATEGORIES {
        let on: Vec<_> = levels.iter().flat_map(|l| &l.categories).filter(|c| c.key == *key && c.count > 0).collect();
        if on.is_empty() {
            continue;
        }
        let sum = |f: &dyn Fn(&ddc_model::CategoryTotal) -> f64| on.iter().map(|c| f(c)).sum::<f64>();
        let about = if on.iter().any(|c| c.guessed) { "\u{2248}\u{a0}" } else { "" };
        rows.push(vec![
            t(&format!("type_dialog.warn.cat.{key}")),
            on.iter().map(|c| c.count).sum::<usize>().to_string(),
            u.qty(sum(&|c| c.length), 1),
            u.qty(sum(&|c| c.area), 2),
            u.qty(sum(&|c| c.volume), 3),
            format!("{about}{}", u.mass(sum(&|c| c.mass))),
        ]);
    }
    Ok(Table {
        title: t("dset.quantities.title"),
        header: vec![
            h("element"),
            h("count"),
            u.head(h("length"), 1),
            u.head(h("area"), 2),
            u.head(h("volume"), 3),
            format!("{}, t", h("mass")),
        ],
        rows,
        swatches: vec![],
    })
}

fn materials(m: &Model, ctx: &Ctx) -> Result<Table, SheetError> {
    let (t, u) = (ctx.text, Units::of(ctx));
    let h = |k: &str| t(&format!("dset.col.{k}"));
    // one material written in two ways is one row
    let mut by: BTreeMap<String, (String, f64)> = BTreeMap::new();
    for q in m.material_totals(None).map_err(me)? {
        by.entry(q.material.trim().to_lowercase()).or_insert_with(|| (q.material.clone(), 0.0)).1 += q.volume;
    }
    let (mut rows, mut swatches) = (vec![], vec![]);
    let (mut volume, mut mass, mut unknown, mut guessed) = (0.0, 0.0, false, false);
    for (name, vol) in by.into_values().filter(|(_, v)| *v > 0.0) {
        let found = m.mass_of(&name, vol).map_err(me)?;
        let kg = found.map_or(0.0, |x| x.kg);
        let about = if found.is_some_and(|x| x.guessed) { "\u{2248}\u{a0}" } else { "" };
        guessed |= !about.is_empty();
        unknown |= kg <= 0.0;
        volume += vol;
        mass += kg;
        rows.push(vec![String::new(), material_name(&name), u.qty(vol, 3), format!("{about}{}", u.mass(kg))]);
        let (angles, step) = super::hatch_rule(&name);
        swatches.push(Swatch::Hatch { angles, step });
    }
    if !rows.is_empty() {
        // a sum over rows of which some have no mass is not the total mass
        let about = if guessed { "\u{2248}\u{a0}" } else { "" };
        let mass = if unknown { String::new() } else { format!("{about}{}", u.mass(mass)) };
        rows.push(vec![String::new(), t("dset.total"), u.qty(volume, 3), mass]);
        swatches.push(Swatch::None);
    }
    Ok(Table {
        title: t("dset.materials.title"),
        header: vec![
            String::new(),
            h("material"),
            u.head(h("volume"), 3),
            format!("{}, t", h("mass")),
        ],
        rows,
        swatches,
    })
}

/// Whether the last row of `t` is the total line its maker printed under the rows.
fn has_own_total(t: &Table, ctx: &Ctx) -> bool {
    let label = format!("{}: ", (ctx.text)("dset.total"));
    t.rows.len() > 1 && t.rows.last().and_then(|r| r.first()).is_some_and(|c| c.starts_with(&label))
}

/// `t` where the sheet prints no total: without the total line its maker put under the rows.
pub(super) fn without_total(mut t: Table, ctx: &Ctx) -> Table {
    if has_own_total(&t, ctx) {
        t.rows.pop();
        t.swatches.truncate(t.rows.len());
    }
    t
}

/// `t` with a total row: how many rows, and the sums of the model, not of the rounded cells.
/// Columns no row fills in are left out.
pub(super) fn with_total(m: &Model, key: &str, mut t: Table, ctx: &Ctx) -> Result<Table, SheetError> {
    let key = key.split('~').next().unwrap_or(key);
    // a table that comes with its own total line (the schedule of the app) keeps it
    let own = has_own_total(&t, ctx);
    let n = t.rows.len() - usize::from(own);
    let wide = t.header.len().max(t.rows.first().map_or(0, Vec::len));
    if n == 0 || wide == 0 {
        return Ok(t);
    }
    if t.rows.iter().all(|r| r.len() == wide) && t.header.len() == wide {
        let empty = |s: &String| s.trim().is_empty() || s == "\u{2014}";
        let keep: Vec<bool> = (0..wide).map(|j| j == 0 || !t.rows.iter().take(n).all(|r| empty(&r[j]))).collect();
        for r in t.rows.iter_mut().chain(std::iter::once(&mut t.header)) {
            let mut on = keep.iter();
            r.retain(|_| on.next().copied().unwrap_or(true));
        }
        // the coloured cells move with their columns
        for s in &mut t.swatches {
            if let Swatch::Cells(fills) = s {
                fills.retain(|f| keep.get(f.0).copied().unwrap_or(false));
                for f in fills {
                    f.0 = keep[..f.0].iter().filter(|k| **k).count();
                }
            }
        }
    }
    if own {
        return Ok(t);
    }
    let wide = t.header.len().max(t.rows.first().map_or(0, Vec::len));
    let mut r = vec![String::new(); wide];
    r[0] = format!("{}: {n}", (ctx.text)("dset.total"));
    let sum = |q: &str| m.sql().query_row(q, [], |r| r.get::<_, f64>(0)).map_err(sql);
    let sums = match key {
        "rooms" => vec![
            ('\u{b2}', sum("SELECT COALESCE(sum(q.area),0) FROM room_qty q JOIN room r ON r.id=q.room")?, 2),
            ('\u{b3}', sum("SELECT COALESCE(sum(q.volume),0) FROM room_qty q JOIN room r ON r.id=q.room")?, 3),
        ],
        "doors" => vec![('\u{b2}', sum("SELECT COALESCE(sum(COALESCE((SELECT s.area FROM opening_shape s WHERE s.opening=o.id), o.width*o.height)),0) FROM opening o WHERE o.kind='door'")?, 2)],
        "windows" => vec![('\u{b2}', sum("SELECT COALESCE(sum(COALESCE((SELECT s.area FROM opening_shape s WHERE s.opening=o.id), o.width*o.height)),0) FROM opening o WHERE o.kind='window'")?, 2)],
        _ => vec![],
    };
    for (unit, v, dim) in sums {
        if let Some(j) = t.header.iter().position(|h| h.contains(unit)).filter(|j| *j > 0) {
            r[j] = Units::of(ctx).qty(v, dim);
        }
    }
    if key == super::dset_area::FINISHES {
        let sep = (ctx.text)("dset.area.decimal");
        let pack = super::dset_area::project_pack(m, ctx.text)?;
        let all = m.room_finishes(&pack).map_err(me)?;
        let per = if ctx.units == LengthUnits::Imperial { FT.powi(-2) } else { 1.0 };
        let sum = |of: fn(&ddc_model::RoomFinish) -> f64| all.iter().map(of).sum::<f64>();
        let areas = [sum(|f| f.floor_area), sum(|f| f.wall_area), sum(|f| f.openings_area), sum(|f| f.wall_area - f.openings_area)];
        let mut cols = t.header.iter().enumerate().filter(|(_, h)| h.contains('\u{b2}')).map(|c| c.0);
        for v in areas {
            if let Some(j) = cols.next() {
                r[j] = format!("{:.2}", v * per).replace('.', &sep);
            }
        }
    }
    t.rows.push(r);
    match t.swatches.last() {
        None => {}
        Some(Swatch::Cells(_)) => t.swatches.push(Swatch::Cells(vec![])),
        Some(_) => t.swatches.push(Swatch::None),
    }
    Ok(t)
}

/// Doors or windows of one mark and size.
#[derive(Clone, Debug, PartialEq)]
pub struct OpeningType {
    pub door: bool,
    pub mark: String,
    pub width: f64,
    pub height: f64,
    pub sill: f64,
    pub count: usize,
}

/// Door and window types in use, doors first, by mark.
pub fn opening_types(m: &Model) -> Result<Vec<OpeningType>, SheetError> {
    let mut st = m
        .sql()
        .prepare(
            "SELECT o.kind, COALESCE((SELECT value FROM prop p WHERE p.kind='opening' AND p.ref=o.id AND p.key='mark'),''),
             o.width, o.height, o.sill FROM opening o WHERE o.kind IN ('door','window') ORDER BY o.id",
        )
        .map_err(sql)?;
    let rows: Vec<(String, rusqlite::types::Value, f64, f64, f64)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    let mm = |v: f64| (v * 1000.0).round() as i64;
    type Key = (bool, String, i64, i64, i64);
    let mut by: BTreeMap<Key, usize> = BTreeMap::new();
    for (kind, mark, w, h, sill) in rows {
        let mark = match mark {
            rusqlite::types::Value::Text(s) => s,
            rusqlite::types::Value::Integer(i) => i.to_string(),
            rusqlite::types::Value::Real(x) => x.to_string(),
            _ => String::new(),
        };
        *by.entry((kind == "window", mark.trim().to_string(), mm(w), mm(h), mm(sill))).or_default() += 1;
    }
    let mut out: Vec<OpeningType> = by
        .into_iter()
        .map(|((window, mark, w, h, s), count)| OpeningType {
            door: !window,
            mark,
            width: w as f64 / 1000.0,
            height: h as f64 / 1000.0,
            sill: s as f64 / 1000.0,
            count,
        })
        .collect();
    out.sort_by(|a, b| {
        (!a.door, natural(&a.mark)).cmp(&(!b.door, natural(&b.mark)))
    });
    Ok(out)
}

/// "W10" sorts after "W9".
fn natural(s: &str) -> (String, u64) {
    let head = s.trim_end_matches(|c: char| c.is_ascii_digit());
    (head.to_string(), s[head.len()..].parse().unwrap_or(0))
}

/// Cell of one type on the sheet, mm, and what of it the drawing may fill.
pub const CELL: [f64; 2] = [64.0, 84.0];
const DRAW: [f64; 2] = [44.0, 50.0];
const SCALES: [f64; 6] = [20.0, 25.0, 50.0, 100.0, 200.0, 500.0];

/// Top-left corners of the cells for `n` types on a sheet, row by row, in one block clear of the
/// title block: above it on the full width, or beside it on the full height. The cells the
/// types fill stand in the middle of that block, so no empty band is left below or beside.
pub(super) fn cells(left: f64, top: f64, right: f64, bottom: f64, stamp: [f64; 2], n: usize) -> Vec<[f64; 2]> {
    let above = grid(left, top, right, bottom.max(stamp[1]));
    let beside = grid(left, top, right.min(stamp[0]), bottom);
    let (g, r, b) = match above.len() >= n.min(beside.len()) {
        true => (above, right, bottom.max(stamp[1])),
        false => (beside, right.min(stamp[0]), bottom),
    };
    let used = &g[..n.min(g.len())];
    if used.is_empty() {
        return g;
    }
    let x1 = used.iter().map(|c| c[0]).fold(f64::MIN, f64::max) + CELL[0];
    let y0 = used.iter().map(|c| c[1]).fold(f64::MAX, f64::min) - CELL[1];
    let (dx, dy) = ((r - x1) / 2.0, -(y0 - b) / 2.0);
    g.into_iter().map(|c| [c[0] + dx, c[1] + dy]).collect()
}

fn grid(left: f64, top: f64, right: f64, bottom: f64) -> Vec<[f64; 2]> {
    let mut out = vec![];
    let mut y = top;
    while y - CELL[1] >= bottom - 1e-6 {
        let mut x = left;
        while x + CELL[0] <= right + 1e-6 {
            out.push([x, y]);
            x += CELL[0];
        }
        y -= CELL[1];
    }
    out
}

/// Draws the types `rows` from the corner `at` on; the box drawn and how many found no cell.
pub(super) fn draw_opening_types(
    m: &Model,
    pen: &mut Pen,
    at: [f64; 2],
    rows: Option<std::ops::Range<usize>>,
    room: &Room,
    ctx: &Ctx,
) -> Result<([f64; 4], usize), SheetError> {
    let all = opening_types(m)?;
    let r = rows.unwrap_or(0..all.len());
    let on = &all[r.start.min(all.len())..r.end.min(all.len())];
    let fit = on.iter().fold(SCALES[0], |s: f64, o| {
        let need = (o.width * 1000.0 / DRAW[0]).max(o.height * 1000.0 / DRAW[1]);
        s.max(SCALES.iter().copied().find(|s| *s >= need).unwrap_or(SCALES[SCALES.len() - 1]))
    });
    let spots = cells(at[0], at[1], room.right, room.bottom, room.stamp, on.len());
    let mut bb = [at[0], at[1], at[0], at[1]];
    for (o, c) in on.iter().zip(&spots) {
        draw_type(pen, *c, o, fit, ctx);
        bb = [bb[0].min(c[0]), bb[1].min(c[1] - CELL[1]), bb[2].max(c[0] + CELL[0]), bb[3].max(c[1])];
    }
    Ok(([bb[0], bb[1], bb[2] - bb[0], bb[3] - bb[1]], on.len().saturating_sub(spots.len())))
}

fn rect(a: [f64; 2], b: [f64; 2]) -> Vec<[f64; 2]> {
    vec![a, [b[0], a[1]], b, [a[0], b[1]]]
}

fn draw_type(pen: &mut Pen, c: [f64; 2], o: &OpeningType, scale: f64, ctx: &Ctx) {
    let k = 1000.0 / scale;
    let (w, h) = (o.width * k, o.height * k);
    let text = ctx.text;
    pen.line(rect([c[0], c[1] - CELL[1]], [c[0] + CELL[0], c[1]]), true, 0.18, SCHED);
    let mark = if o.mark.is_empty() { "?" } else { &o.mark };
    pen.text([c[0] + 3.0, c[1] - 6.5], 3.5, 0.0, mark, SCHED);
    let n = text("dset.openings.count").replace("{n}", &o.count.to_string());
    pen.text([c[0] + CELL[0] - 3.0 - text_w(&n, 2.5), c[1] - 6.0], 2.5, 0.0, &n, SCHED);
    let (x0, y0) = (c[0] + 5.0 + (CELL[0] - 16.0 - w) / 2.0, c[1] - CELL[1] + 18.0);
    let (x1, y1) = (x0 + w, y0 + h);
    pen.line(rect([x0, y0], [x1, y1]), true, 0.35, SCHED);
    let f = (0.06 * k).min(w / 4.0).min(h / 4.0);
    if o.door {
        // the frame has no bottom rail: the leaf reaches the floor line
        pen.line(vec![[x0 + f, y0], [x0 + f, y1 - f], [x1 - f, y1 - f], [x1 - f, y0]], false, 0.18, SCHED);
        pen.line(vec![[x0 - 3.0, y0], [x1 + 3.0, y0]], false, 0.5, SCHED);
    } else {
        pen.line(rect([x0 + f, y0 + f], [x1 - f, y1 - f]), true, 0.18, SCHED);
        for s in hatch_rings(&[rect([x0 + f, y0 + f], [x1 - f, y1 - f])], 45.0, 12.0) {
            pen.line(s.to_vec(), false, 0.09, SCHED);
        }
    }
    let dim = |pen: &mut Pen, a: [f64; 2], b: [f64; 2], s: &str, up: bool| {
        pen.line(vec![a, b], false, 0.18, SCHED);
        for p in [a, b] {
            pen.line(vec![[p[0] - 0.9, p[1] - 0.9], [p[0] + 0.9, p[1] + 0.9]], false, 0.25, SCHED);
        }
        let (mx, my) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
        let tw = text_w(s, 2.5);
        match up {
            true => pen.text([mx - 0.8, my - tw / 2.0], 2.5, 90.0, s, SCHED),
            false => pen.text([mx - tw / 2.0, my + 0.8], 2.5, 0.0, s, SCHED),
        }
    };
    dim(pen, [x0, y0 - 7.0], [x1, y0 - 7.0], &format_length(o.width, ctx.units), false);
    dim(pen, [x1 + 6.0, y0], [x1 + 6.0, y1], &format_length(o.height, ctx.units), true);
    let low = match o.sill > 1e-6 {
        true => text("dset.openings.sill").replace("{v}", &format_length(o.sill, ctx.units)),
        false => String::new(),
    };
    pen.text([c[0] + 3.0, c[1] - CELL[1] + 3.0], 2.5, 0.0, &low, SCHED);
    let sc = super::scale_text(scale, ctx.units);
    pen.text([c[0] + CELL[0] - 3.0 - text_w(&sc, 2.5), c[1] - CELL[1] + 3.0], 2.5, 0.0, &sc, SCHED);
}

#[cfg(test)]
mod total_tests {
    use super::*;
    use crate::sheets::LengthUnits;

    fn table(rows: &[&[&str]]) -> Table {
        Table {
            title: "T".into(),
            header: vec!["No.".into(), "Area, m\u{b2}".into()],
            rows: rows.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect(),
            swatches: vec![],
        }
    }

    fn with(t: Table) -> Table {
        let m = Model::open(":memory:").unwrap();
        let none = |_: &str| None;
        let text = |k: &str| if k == "dset.total" { "Total".to_string() } else { k.to_string() };
        let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
        with_total(&m, "walls", t, &ctx).unwrap()
    }

    #[test]
    fn a_table_gets_one_total_line_and_one_that_has_its_own_keeps_it() {
        let plain = with(table(&[&["1", "2.00"], &["2", "3.00"]]));
        assert_eq!(plain.rows.len(), 3);
        assert_eq!(plain.rows[2][0], "Total: 2");
        let own = with(table(&[&["1", "2.00"], &["2", "3.00"], &["Total: 2", "5.00"]]));
        assert_eq!(own.rows.len(), 3, "no second total: {:?}", own.rows);
        assert_eq!(own.rows[2][1], "5.00");
    }
}
