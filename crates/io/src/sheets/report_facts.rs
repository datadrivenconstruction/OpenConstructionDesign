// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The facts of the text documents, read from the model by section. A value the model has is
//! `Known`; one it has no place for is what somebody stated, else a gap. A kind of element the
//! model simply has none of is `Absent`, which is not the same as a fact nobody gave.

use std::collections::BTreeSet;

use ddc_model::{DocTexts, FinishSource, Model};
use rusqlite::types::Value as Sql;

use super::report::{Fact, Row};
use super::{format_length, LengthUnits, SheetError};

type Text<'a> = &'a dyn Fn(&str) -> String;
pub(super) type Sections = Vec<(&'static str, Vec<Row>)>;

pub(super) fn me(e: impl std::fmt::Display) -> SheetError {
    SheetError(e.to_string())
}

/// Reads the facts: formatting in the document's language and units.
pub(super) struct Facts<'a> {
    m: &'a Model,
    text: Text<'a>,
    units: LengthUnits,
    sep: String,
    m2: String,
    m3: String,
    given: &'a DocTexts,
}

impl<'a> Facts<'a> {
    pub(super) fn new(m: &'a Model, given: &'a DocTexts, units: LengthUnits, text: Text<'a>) -> Self {
        Facts {
            m,
            text,
            units,
            sep: text("dset.area.decimal"),
            m2: text("unit_fmt.unit.m2"),
            m3: text("unit_fmt.unit.m3"),
            given,
        }
    }

    fn rows(&self, sql: &str) -> Result<Vec<Vec<Sql>>, SheetError> {
        let mut st = self.m.sql().prepare_cached(sql).map_err(me)?;
        let n = st.column_count();
        let it = st
            .query_map([], |r| (0..n).map(|i| r.get::<_, Sql>(i)).collect::<Result<Vec<_>, _>>())
            .map_err(me)?;
        it.collect::<Result<_, _>>().map_err(me)
    }

    fn t(&self, key: &str) -> String {
        (self.text)(key)
    }

    /// A built-in material by its name in the document's language, an own one as typed.
    fn material(&self, name: &str) -> String {
        let key = format!("mat.{}", name.trim().to_lowercase());
        let word = self.t(&key);
        if word == key { name.to_string() } else { word }
    }

    /// A name of a run's note in the language of the report.
    fn named(&self, note: &str, name: &str) -> String {
        if note == "calc.modal.left_out" { self.t(name) } else { self.material(name) }
    }

    fn num(&self, v: f64, digits: usize) -> String {
        format!("{v:.digits$}").replace('.', &self.sep)
    }

    fn area(&self, v: f64) -> String {
        format!("{} {}", self.num(v, 2), self.m2)
    }

    /// A building dimension: metres, or feet and inches.
    fn metres(&self, v: f64) -> String {
        match self.units {
            LengthUnits::Metric => format!("{} {}", self.num(v, 2), self.t("unit_fmt.unit.m")),
            LengthUnits::Imperial => format_length(v, self.units),
        }
    }

    /// A size of a part: millimetres, or feet and inches.
    fn size(&self, parts: &[f64]) -> String {
        let s: Vec<String> = parts.iter().map(|v| format_length(*v, self.units)).collect();
        let unit = match self.units {
            LengthUnits::Metric => format!(" {}", self.t("unit_fmt.unit.mm")),
            LengthUnits::Imperial => String::new(),
        };
        format!("{}{unit}", s.join(" × "))
    }

    /// The layers of a type in stored order: whole (`brick 240 + plaster 15 = 255 mm`), without
    /// the sum, the sum alone.
    fn layers(&self, table: &str, key: &str, id: i64) -> Result<[String; 3], SheetError> {
        let rows = self.rows(&format!("SELECT material, thickness FROM {table} WHERE {key}={id} ORDER BY pos"))?;
        let total: f64 = rows.iter().map(|r| real(r, 1)).sum();
        let one = |r: &Vec<Sql>| format!("{} {}", self.material(&txt(r, 0)), format_length(real(r, 1), self.units)).trim().to_string();
        let sum = self.size(&[total]);
        Ok(match rows.as_slice() {
            [] => Default::default(),
            [r] => {
                let material = self.material(&txt(r, 0));
                [format!("{material} {sum}").trim().to_string(), material, sum]
            }
            _ => {
                let list = rows.iter().map(one).collect::<Vec<_>>().join(" + ");
                [format!("{list} = {sum}"), list, sum]
            }
        })
    }

    fn known(&self, id: impl Into<String>, label: String, value: String) -> Row {
        let id = id.into();
        match value.trim().is_empty() {
            true => self.asked(id, label),
            false => Row { id, label, fact: Fact::Known(value), cells: vec![] },
        }
    }

    /// A fact the model has no place for: what was stated, else the gap.
    fn asked(&self, id: impl Into<String>, label: String) -> Row {
        let id = id.into();
        let fact = self.given.stated.get(&id).map_or(Fact::Gap, |s| Fact::Stated(s.value.clone()));
        Row { id, label, fact, cells: vec![] }
    }

    /// One row for each calculated result of `kind` with its engineer's check status. A result
    /// nobody has checked says so in the report: it never reads as a verified number.
    fn review_rows(&self, kind: &str, section: &str) -> Result<Vec<Row>, SheetError> {
        let items = self.m.review_items().map_err(me)?;
        Ok(items
            .iter()
            .filter(|i| i.kind == kind)
            .map(|i| {
                let value = match i.state.by_date() {
                    None => self.t("calc.review.unchecked"),
                    Some((by, date)) => {
                        let head = match i.state.is_checked() {
                            true => self.t("calc.review.report.checked"),
                            false => self.t("calc.review.report.changed"),
                        };
                        format!("{head}: {by}, {date}")
                    }
                };
                let weight = i.lacks_weight.then_some("materials.run_no_density");
                let warnings = i.age().into_iter().chain(weight).chain(i.origin.iter().copied());
                let value = warnings.fold(value, |v, k| format!("{v}; {}", self.t(k)));
                let label = format!("{}: {}", self.t("calc.review.label"), self.t(&format!("calc.review.kind.{kind}")));
                Row { id: format!("{section}.review.{}", i.scope), label, fact: Fact::Known(value), cells: vec![] }
            })
            .collect())
    }

    /// Figures of the newest run's modal analysis, each with the check note: a period or a base
    /// shear in a report must never read as a verified number.
    fn modal_rows(&self, section: &str) -> Result<Vec<Row>, SheetError> {
        let runs = self.m.calc_runs().map_err(me)?;
        let Some(run) = runs.first().filter(|r| r.stats["modal"].is_object()) else {
            return Ok(vec![]);
        };
        let m = &run.stats["modal"];
        let mut note = format!("{}.", self.t("calc.modal.note"));
        for n in self.m.calc_run_notes(run).map_err(me)? {
            let names: Vec<String> = n.names.iter().map(|x| self.named(n.key, x)).collect();
            note = format!("{note} {}", n.fill(&self.t(n.key), &names, |t| self.num(t, 1)));
        }
        for k in self.m.calc_run_warnings(run).map_err(me)? {
            note = format!("{note} {}", self.t(k));
        }
        let row = |id: &str, key: &str, v: String| Row {
            id: format!("{section}.modal.{id}"),
            label: self.t(key),
            fact: Fact::Known(format!("{v} ({note})")),
            cells: vec![],
        };
        let mut out = vec![];
        let modes = m["modes"].as_array().map_or(&[][..], |v| &v[..]);
        let periods: Vec<String> = (modes.iter().take(3).enumerate())
            .filter_map(|(i, md)| md["period"].as_f64().map(|t| (i, t)))
            .map(|(i, t)| format!("T{} {} {}", i + 1, self.num(t, 3), self.t("calc.modal.unit.s")))
            .collect();
        if !periods.is_empty() {
            out.push(row("periods", "calc.modal.periods", periods.join(", ")));
        }
        if let (Some(x), Some(y)) = (m["cum_ratio"][0].as_f64(), m["cum_ratio"][1].as_f64()) {
            let v = format!("X {} %, Y {} %", self.num(x * 100.0, 1), self.num(y * 100.0, 1));
            out.push(row("mass", "calc.modal.mass", v));
        }
        let seis = m["seismic"].as_array().map_or(&[][..], |v| &v[..]);
        let kn = self.t("calc.modal.unit.kn");
        let shear: Vec<String> = seis
            .iter()
            .filter_map(|s| Some(format!("{} {} {kn}", s["dir"].as_str()?, self.num(s["base_shear"].as_f64()? / 1000.0, 1))))
            .collect();
        if !shear.is_empty() {
            out.push(row("shear", "calc.modal.shear", shear.join(", ")));
        }
        let drift = (seis.iter())
            .flat_map(|s| s["storeys"].as_array().map_or(&[][..], |v| &v[..]))
            .filter_map(|t| t["drift_ratio"].as_f64())
            .filter(|d| d.is_finite())
            .map(f64::abs)
            .fold(None, |a: Option<f64>, d| Some(a.map_or(d, |a| a.max(d))));
        if let Some(d) = drift {
            out.push(row("drift", "calc.modal.drift", self.num(d, 4)));
        }
        if let Some(ok) = m["sturm"]["ok"].as_bool() {
            let v = self.t(if ok { "calc.modal.sturm_ok" } else { "calc.modal.sturm_fail" });
            out.push(row("sturm", "calc.modal.sturm", v));
        }
        Ok(out)
    }

    /// The building is modelled at all: only then does a missing kind of element say something.
    fn built(&self) -> bool {
        let any = "SELECT EXISTS(SELECT 1 FROM wall) OR EXISTS(SELECT 1 FROM slab) OR EXISTS(SELECT 1 FROM room) \
                   OR EXISTS(SELECT 1 FROM col) OR EXISTS(SELECT 1 FROM roof)";
        self.rows(any).is_ok_and(|r| r.first().is_some_and(|r| int(r, 0) != 0))
    }

    /// Elements of a kind; with none, what was stated about them, else that the model has none.
    fn listed(&self, id: impl Into<String>, label: String, value: String) -> Row {
        let row = self.known(id, label, value);
        match row.fact {
            Fact::Gap if self.built() => Row { fact: Fact::Absent, ..row },
            _ => row,
        }
    }

    /// A requirement the elements may carry as a property of their own (`keys`, any case).
    fn prop(&self, id: &str, label: &str, kinds: &str, keys: &str) -> Result<Row, SheetError> {
        let v = self.rows(&format!(
            "SELECT DISTINCT CAST(value AS TEXT) FROM prop WHERE kind IN ({kinds}) \
             AND LOWER(REPLACE(key,' ','_')) IN ({keys}) AND value IS NOT NULL ORDER BY 1 LIMIT 12"
        ))?;
        Ok(self.known(id, self.t(label), names(&v, 0)))
    }
}

fn int(r: &[Sql], i: usize) -> i64 {
    match r.get(i) {
        Some(Sql::Integer(v)) => *v,
        Some(Sql::Real(v)) => *v as i64,
        _ => 0,
    }
}

fn real(r: &[Sql], i: usize) -> f64 {
    match r.get(i) {
        Some(Sql::Integer(v)) => *v as f64,
        Some(Sql::Real(v)) => *v,
        _ => 0.0,
    }
}

fn txt(r: &[Sql], i: usize) -> String {
    match r.get(i) {
        Some(Sql::Text(s)) => s.clone(),
        Some(Sql::Integer(v)) => v.to_string(),
        Some(Sql::Real(v)) => v.to_string(),
        _ => String::new(),
    }
}

/// The two ends of a MIN/MAX query; `None` when the table is empty.
fn span(rows: &[Vec<Sql>]) -> Option<(f64, f64)> {
    rows.first().filter(|r| !matches!(r.first(), None | Some(Sql::Null))).map(|r| (real(r, 0), real(r, 1)))
}

/// Distinct texts of column `i`, sorted.
fn names(rows: &[Vec<Sql>], i: usize) -> String {
    let set: BTreeSet<String> = rows.iter().map(|r| txt(r, i)).filter(|s| !s.trim().is_empty()).collect();
    set.into_iter().collect::<Vec<_>>().join(", ")
}

/// Wall types in use: (id, name, walls, face area without openings).
const WALL_TYPES: &str = "SELECT t.id, t.name, count(DISTINCT w.id), \
    (SELECT total(q.volume) FROM wall_qty q JOIN wall x ON x.id=q.wall WHERE x.wtype=t.id) \
    / max((SELECT total(l.thickness) FROM wall_type_layer l WHERE l.wtype=t.id), 1e-9) \
    FROM wall_type t JOIN wall w ON w.wtype=t.id GROUP BY t.id ORDER BY t.name, t.id";

/// The same for floors, roofs and ceilings (`table`), which share their types.
fn layered(table: &str) -> String {
    format!(
        "SELECT t.id, t.name, count(DISTINCT e.id), \
         (SELECT total(q.area) FROM {table}_qty q JOIN {table} x ON x.id=q.{table} WHERE x.stype=t.id \
          AND q.pos=(SELECT min(p.pos) FROM {table}_qty p WHERE p.{table}=q.{table})) \
         FROM slab_type t JOIN {table} e ON e.stype=t.id GROUP BY t.id ORDER BY t.name, t.id"
    )
}

const SERVICES: &str = "SELECT s.id, s.name, s.kind FROM mep_system s \
    WHERE EXISTS(SELECT 1 FROM mep_run r WHERE r.system=s.id) ORDER BY s.kind, s.name";

const FIRE: &str = "'fire_rating','fire_resistance','firerating'";
const THERMAL: &str = "'u_value','uvalue','thermal_transmittance','thermaltransmittance'";
const STRENGTH: &str = "'strength_class','strength'";

fn openings(f: &Facts, kind: &str) -> Result<Vec<(i64, f64, f64)>, SheetError> {
    let rows = f.rows(&format!(
        "SELECT count(*), ROUND(width,3), ROUND(height,3) FROM opening WHERE kind='{kind}' \
         GROUP BY 2, 3 ORDER BY 1 DESC, 2, 3"
    ))?;
    Ok(rows.iter().map(|r| (int(r, 0), real(r, 1), real(r, 2))).collect())
}

/// `12: 900 × 2100 mm (8), 800 × 2100 mm (4)`.
fn opening_text(f: &Facts, list: &[(i64, f64, f64)]) -> String {
    let n: i64 = list.iter().map(|x| x.0).sum();
    if n == 0 {
        return String::new();
    }
    let s: Vec<String> = list.iter().map(|(n, w, h)| format!("{} ({n})", f.size(&[*w, *h]))).collect();
    format!("{n}: {}", s.join(", "))
}

fn type_rows(f: &Facts, prefix: &str, sql: &str, layers: [&str; 2], area: bool) -> Result<Vec<Row>, SheetError> {
    let mut out = vec![];
    for r in f.rows(sql)? {
        let [mut v, list, sum] = f.layers(layers[0], layers[1], int(&r, 0))?;
        let mut cells = vec![txt(&r, 1), list, sum];
        if area {
            let a = if real(&r, 3) > 0.0 { f.area(real(&r, 3)) } else { String::new() };
            if !a.is_empty() {
                v = if v.is_empty() { a.clone() } else { format!("{v}; {a}") };
            }
            cells.push(a);
        }
        out.push(Row { cells, ..f.known(format!("{prefix}.{}", int(&r, 0)), txt(&r, 1), v) });
    }
    Ok(out)
}

const WALL_LAYERS: [&str; 2] = ["wall_type_layer", "wtype"];
const SLAB_LAYERS: [&str; 2] = ["slab_type_layer", "stype"];

fn structure(f: &Facts, prefix: &str) -> Result<Vec<Row>, SheetError> {
    let types = |t: &str| format!("SELECT m.material, m.name FROM {t} e JOIN member_type m ON m.id=e.mtype");
    let own = |t: &str| format!("SELECT material FROM {t}");
    let list = [
        ("columns", "elem.col.many", types("col")),
        ("beams", "elem.beam.many", types("beam")),
        ("braces", "elem.brace.many", types("brace")),
        ("footings", "elem.iso_footing.many", own("iso_footing")),
        ("strips", "elem.strip_footing.many", own("strip_footing")),
        ("rafts", "elem.raft.many", own("raft")),
    ];
    let mut out = vec![];
    for (id, label, sql) in list {
        let rows = f.rows(&sql)?;
        if rows.is_empty() {
            continue;
        }
        let kinds: BTreeSet<String> =
            rows.iter().map(|r| format!("{} {}", txt(r, 1), f.material(&txt(r, 0))).trim().to_string()).collect();
        let what = kinds.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        let n = rows.len();
        let v = if what.is_empty() { n.to_string() } else { format!("{n}: {what}") };
        out.push(f.known(format!("{prefix}.{id}"), f.t(label), v));
    }
    Ok(out)
}

/// Stored load combinations, `1.35 G + 1.5 Q`, with their rule; never read as checked.
fn combos(f: &Facts, prefix: &str) -> Result<Vec<Row>, SheetError> {
    let terms = f.rows(
        "SELECT t.combo, t.factor, l.name FROM load_combo_term t JOIN load_case l ON l.id=t.lcase \
         ORDER BY t.combo, t.lcase",
    )?;
    let check = f.t("combo.report.check");
    let mut out = vec![];
    for r in f.rows("SELECT id, name, state, rule FROM load_combo ORDER BY id")? {
        let id = int(&r, 0);
        let sum: Vec<String> = terms
            .iter()
            .filter(|t| int(t, 0) == id)
            .map(|t| format!("{} {}", real(t, 1), txt(t, 2)))
            .collect();
        let mut v = sum.join(" + ");
        let rule = txt(&r, 3);
        if !rule.is_empty() {
            v.push_str(&format!("; {}", f.t("combo.report.rule").replace("{rule}", &rule)));
        }
        v.push_str(&format!("; {check}"));
        let label = format!("{} {} ({})", f.t("combo.report.label"), txt(&r, 1), f.t(&format!("combo.state.{}", txt(&r, 2))));
        out.push(Row { id: format!("{prefix}.combo.{id}"), label, fact: Fact::Known(v), cells: vec![] });
    }
    Ok(out)
}

fn services(f: &Facts, prefix: &str) -> Result<Vec<Row>, SheetError> {
    let mut out = vec![];
    for r in f.rows(SERVICES)? {
        let (id, name, kind) = (int(&r, 0), txt(&r, 1), txt(&r, 2));
        let key = format!("mep.kind.{kind}");
        let word = f.t(&key);
        let label = if word == key || word == name { name } else { format!("{word} ({name})") };
        let q = f.m.mep_quantities(Some(id)).map_err(me)?;
        // the material is named where one size is there in two
        let sizes: Vec<String> = q
            .sizes
            .iter()
            .map(|s| {
                let twice = q.sizes.iter().any(|o| o.size == s.size && o.domain == s.domain && o.material != s.material);
                let of = s.material.filter(|_| twice).map(|m| format!(" ({})", f.material(m.name()))).unwrap_or_default();
                format!("{}{of} {}", s.size, f.metres(s.length))
            })
            .collect();
        out.push(f.known(format!("{prefix}.system.{id}"), label, sizes.join("; ")));
    }
    Ok(out)
}

/// `18 × 183 × 280 mm`: risers, riser, tread; then the width and the material.
fn stairs(f: &Facts, prefix: &str) -> Result<Vec<Row>, SheetError> {
    let rows = f.rows(
        "SELECT s.id, s.width, s.material, q.risers, q.riser, q.tread, l.name FROM stair s \
         JOIN level l ON l.id=s.level LEFT JOIN stair_qty q ON q.stair=s.id ORDER BY l.elevation, s.id",
    )?;
    let one = f.t("elem.stair.one");
    Ok(rows
        .iter()
        .map(|r| {
            let mut v = format!("{} × {}", int(r, 3), f.size(&[real(r, 4), real(r, 5)]));
            v.push_str(&format!("; {} {}", f.t("doctext.width"), f.size(&[real(r, 1)])));
            if !txt(r, 2).is_empty() {
                v.push_str(&format!("; {}", f.material(&txt(r, 2))));
            }
            f.known(format!("{prefix}.{}", int(r, 0)), format!("{one} ({})", txt(r, 6)), v)
        })
        .collect())
}

/// How many stairs there are and of what; their flights are in the specification.
fn stair_count(f: &Facts) -> Result<Option<Row>, SheetError> {
    let rows = f.rows("SELECT material FROM stair")?;
    if rows.is_empty() {
        return Ok(None);
    }
    let of: BTreeSet<String> = rows.iter().map(|r| f.material(&txt(r, 0))).filter(|s| !s.trim().is_empty()).collect();
    let of = of.into_iter().collect::<Vec<_>>().join(", ");
    let v = if of.is_empty() { rows.len().to_string() } else { format!("{}: {of}", rows.len()) };
    Ok(Some(f.known("construction.stairs", f.t("elem.stair.many"), v)))
}

/// Curtain walls and their area; `None` with none.
fn curtain(f: &Facts) -> Result<Option<String>, SheetError> {
    let ids = f.rows("SELECT id FROM curtain_wall ORDER BY id")?;
    let mut area = 0.0;
    for r in &ids {
        area += f.m.curtain_quantities(int(r, 0)).map_err(me)?.gross_area;
    }
    Ok((!ids.is_empty()).then(|| format!("{}; {}", ids.len(), f.area(area))))
}

fn site(f: &Facts) -> Result<Vec<Row>, SheetError> {
    let info = f.m.project_info().map_err(me)?;
    let z = span(&f.rows("SELECT MIN(z), MAX(z) FROM topo_point")?);
    let terrain = z.map_or(String::new(), |(a, b)| format!("{} / {}", f.metres(a), f.metres(b)));
    Ok(vec![
        f.known("site.address", f.t("sheets.stamp_tpl.field.address"), info.address),
        f.known("site.client", f.t("sheets.stamp_tpl.field.client"), info.client),
        f.asked("site.plot", f.t("doctext.plot")),
        f.known("site.terrain", f.t("doctext.terrain"), terrain),
        f.asked("site.ground", f.t("doctext.ground")),
    ])
}

fn building(f: &Facts) -> Result<Vec<Row>, SheetError> {
    // a level that only carries the roof is not a storey
    let levels = f.rows(
        "SELECT l.name, l.elevation FROM level l WHERE EXISTS(SELECT 1 FROM wall w WHERE w.level=l.id) \
         OR EXISTS(SELECT 1 FROM room r WHERE r.level=l.id) OR EXISTS(SELECT 1 FROM col c WHERE c.level=l.id) \
         ORDER BY l.elevation, l.id",
    )?;
    let list: Vec<String> = levels.iter().map(|r| format!("{} {}", txt(r, 0), f.metres(real(r, 1)))).collect();
    let n = if levels.is_empty() { String::new() } else { levels.len().to_string() };
    let size = f.m.building_bbox().map_err(me)?;
    let size = size.map_or(String::new(), |b| format!("{} × {}", f.metres(b[2] - b[0]), f.metres(b[3] - b[1])));
    let top = f.m.built_extent().map_err(me)?;
    Ok(vec![
        f.asked("building.use", f.t("doctext.use")),
        f.known("building.storeys", f.t("doctext.storeys"), n),
        f.known("building.levels", f.t("doctext.levels"), list.join("; ")),
        f.known("building.size", f.t("doctext.size"), size),
        f.known("building.height", f.t("doctext.height"), top.map_or(String::new(), |(a, b)| f.metres(b - a))),
    ])
}

/// The name of a rule, lower case inside a sentence, as a label beside the other labels.
fn capital(s: &str) -> String {
    let mut cs = s.chars();
    match cs.next() {
        Some(c) if !('\u{10D0}'..='\u{10FF}').contains(&c) => c.to_uppercase().chain(cs).collect(),
        _ => s.to_string(),
    }
}

/// The areas by the project's measurement rule, and the words naming that rule.
fn areas(f: &Facts) -> Result<(Vec<Row>, String), SheetError> {
    let pack = super::dset_area::project_pack(f.m, f.text)?;
    let rep = f.m.area_report(&pack).map_err(me)?;
    let rooms: usize = rep.storeys.iter().map(|s| s.rooms).sum();
    let some = |v: String| if rooms > 0 { v } else { String::new() };
    let opt = |v: Option<f64>| v.map_or(String::new(), |v| f.area(v));
    let volume = f.rows("SELECT total(volume) FROM room_qty")?.first().map_or(0.0, |r| real(r, 0));
    let volume = if volume > 0.0 { format!("{} {}", f.num(volume, 2), f.m3) } else { String::new() };
    let mut out = vec![
        f.known("areas.gross", f.t("dset.area.gross"), opt(rep.gross)),
        f.known("areas.gross_internal", f.t("dset.area.gia"), opt(rep.gross_internal)),
        f.known("areas.net", f.t("dset.area.col.net"), some(f.area(rep.net))),
        f.known("areas.usable", capital(&f.t("dset.area.std.usable")), some(f.area(rep.usable))),
        f.known("areas.rooms", f.t("dset.area.col.rooms"), some(rooms.to_string())),
        f.known("areas.volume", f.t("doctext.volume"), volume),
    ];
    let off = f.m.rooms_not_counted().map_err(me)?;
    if !off.is_empty() {
        let area = f.area(off.iter().map(|o| o.area).sum());
        let v = format!("{}: {}; {area}", f.t("dset.area.col.rooms"), off.len());
        out.push(f.known("areas.not_counted", f.t("area_scheme.not_counted"), v));
    }
    for s in rep.storeys.iter().filter(|s| s.rooms > 0) {
        let label = format!("{}, {}", f.t("dset.area.col.net"), s.name);
        out.push(f.known(format!("areas.level.{}", s.level), label, f.area(s.net)));
    }
    let rule = capital(&f.t(&format!("dset.area.std.{}", rep.method.key())));
    Ok((out, rule))
}

fn construction(f: &Facts) -> Result<Vec<Row>, SheetError> {
    let of = |table: &str| f.rows(&layered(table)).map(|r| names(&r, 1));
    let slopes = f.rows("SELECT DISTINCT ROUND(slope,1) FROM roof_vertex WHERE slope>0 ORDER BY 1")?;
    let slopes: Vec<String> = slopes.iter().map(|r| format!("{}°", f.num(real(r, 0), 1))).collect();
    let mut roof = of("roof")?;
    if !roof.is_empty() && !slopes.is_empty() {
        roof = format!("{roof}; {} {}", f.t("doctext.slope"), slopes.join(", "));
    }
    let mut out = vec![
        f.listed("construction.walls", f.t("elem.wall.many"), names(&f.rows(WALL_TYPES)?, 1)),
        f.listed("construction.floors", f.t("elem.slab.many"), of("slab")?),
        f.listed("construction.roof", f.t("elem.roof.many"), roof),
    ];
    let ceilings = of("ceiling")?;
    if !ceilings.is_empty() {
        out.push(f.known("construction.ceilings", f.t("elem.ceiling.many"), ceilings));
    }
    if let Some(v) = curtain(f)? {
        out.push(f.known("construction.curtain", f.t("elem.curtain_wall.many"), v));
    }
    out.extend(stair_count(f)?);
    Ok(out)
}

/// The room book: the rooms by storey with their net areas and finishes, each storey under a row
/// with its sum. Empty with no rooms.
pub(super) fn rooms(f: &Facts) -> Result<Sections, SheetError> {
    let pack = super::dset_area::project_pack(f.m, f.text)?;
    let list = f.m.room_finishes(&pack).map_err(me)?;
    let mut out: Vec<Row> = vec![];
    let mut level = None;
    for r in &list {
        if level != Some(r.level) {
            level = Some(r.level);
            let here = list.iter().filter(|x| x.level == r.level);
            let (n, area) = here.fold((0, 0.0), |(n, a), x| (n + 1, a + x.floor_area));
            let v = format!("{}: {n}; {}", f.t("dset.area.col.rooms"), f.area(area));
            out.push(f.known(format!("rooms.level.{}", r.level), r.level_name.clone(), v));
        }
        let finish = |s: &str| super::dset_area::finish_name(s, f.text);
        let area = f.area(r.floor_area);
        let [floor, walls, ceiling] = [finish(&r.floor), finish(&r.walls), finish(&r.ceiling)];
        // a finish by rule is a proposal of the editor: the book says where each came from
        let basis = f.t(match r.source {
            FinishSource::Param => "dset.finish.basis.param",
            FinishSource::Pack => "dset.finish.basis.pack",
            FinishSource::Rule => "dset.finish.basis.rule",
        });
        let v = format!(
            "{area}; {}: {floor}; {}: {walls}; {}: {ceiling} ({basis})",
            f.t("dset.finish.col.floor"),
            f.t("dset.finish.col.walls"),
            f.t("dset.finish.col.ceiling")
        );
        let label = format!("{} {}", r.number, r.name).trim().to_string();
        let cells = vec![r.number.clone(), r.name.clone(), area, floor, walls, ceiling, basis];
        out.push(Row { cells, ..f.known(format!("rooms.{}", r.room), label, v) });
    }
    Ok(if out.is_empty() { vec![] } else { vec![("rooms", out)] })
}

/// The drawing register: every sheet of the project in list order with its format and its latest
/// revision. Empty with no sheets, so a register of nothing prints no chapter.
pub(super) fn register(f: &Facts) -> Result<Sections, SheetError> {
    let mut out: Vec<Row> = vec![];
    for (id, d) in f.m.sheets().map_err(me)? {
        let revs = f.m.sheet_revision_rows(id).map_err(me)?;
        let last = revs.last();
        let paper = d.paper.clone();
        let (mark, date) = last.map_or_else(Default::default, |r| (r.mark.clone(), r.date.clone()));
        let value = [d.number.clone(), d.name.clone(), paper.clone(), mark.clone(), date.clone()]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        let cells = vec![d.number.clone(), d.name.clone(), paper, mark, date];
        let label = format!("{} {}", d.number, d.name).trim().to_string();
        out.push(Row { cells, ..f.known(format!("register.{id}"), label, value) });
    }
    Ok(if out.is_empty() { vec![] } else { vec![("register", out)] })
}

pub(super) fn description(f: &Facts) -> Result<Sections, SheetError> {
    let (areas, rule) = areas(f)?;
    let mut buildups = type_rows(f, "buildups.wall", WALL_TYPES, WALL_LAYERS, false)?;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for t in ["slab", "roof", "ceiling"] {
        let rows = type_rows(f, "buildups.slab", &layered(t), SLAB_LAYERS, false)?;
        buildups.extend(rows.into_iter().filter(|r| seen.insert(r.id.clone())));
    }
    if buildups.is_empty() {
        buildups.push(f.listed("buildups.walls", f.t("elem.wall.many"), String::new()));
    }

    let mut open = vec![
        f.listed("openings.doors", f.t("flt.cat.door"), opening_text(f, &openings(f, "door")?)),
        f.listed("openings.windows", f.t("flt.cat.window"), opening_text(f, &openings(f, "window")?)),
    ];
    let voids = openings(f, "void")?;
    if !voids.is_empty() {
        open.push(f.known("openings.voids", f.t("elem.opening.many"), opening_text(f, &voids)));
    }

    let mut serv = services(f, "services")?;
    let kinds = names(&f.rows(SERVICES)?, 2);
    for (kind, part) in [
        ("heating", "heating"),
        ("supply_air", "air"),
        ("cold_water", "cold_water"),
        ("sanitary", "sanitary"),
        ("power", "power"),
    ] {
        if !kinds.contains(part) {
            serv.push(f.listed(format!("services.{kind}"), f.t(&format!("mep.kind.{kind}")), String::new()));
        }
    }

    serv.extend(f.review_rows("heating", "services")?);
    let mut stru = structure(f, "structure")?;
    if stru.is_empty() {
        stru.push(f.asked("structure.system", f.t("doctext.bearing")));
    }
    stru.extend(combos(f, "structure")?);
    stru.push(f.prop("structure.strength", "doctext.strength", "'col','beam','member_type','wall_type'", STRENGTH)?);
    stru.push(f.asked("structure.loads", f.t("doctext.loads")));
    stru.extend(f.modal_rows("structure")?);
    stru.extend(f.review_rows("structural", "structure")?);

    let assumptions = vec![
        f.known("assumptions.source", f.t("doctext.source"), f.t("doctext.source_text")),
        f.known("assumptions.areas", f.t("doctext.area_rule"), rule),
        f.asked("assumptions.standards", f.t("doctext.standards")),
    ];
    Ok(vec![
        ("site", site(f)?),
        ("building", building(f)?),
        ("areas", areas),
        ("construction", construction(f)?),
        ("buildups", buildups),
        ("openings", open),
        ("services", serv),
        ("structure", stru),
        ("assumptions", assumptions),
    ])
}

/// The doors or windows by size, then their requirements (`asks`: field, label, property keys).
fn opening_spec(f: &Facts, kind: &str, id: &str, asks: &[(&str, &str, &str)]) -> Result<Vec<Row>, SheetError> {
    let name = f.t(if kind == "door" { "flt.cat.door" } else { "flt.cat.window" });
    let mut rows: Vec<Row> = vec![];
    for (i, (n, w, h)) in openings(f, kind)?.into_iter().enumerate() {
        let on = f.rows(&format!(
            "SELECT l.name, count(*) FROM opening o JOIN wall x ON x.id=o.wall JOIN level l ON l.id=x.level \
             WHERE o.kind='{kind}' AND ROUND(o.width,3)={w} AND ROUND(o.height,3)={h} \
             GROUP BY l.id ORDER BY l.elevation, l.id"
        ))?;
        let on: Vec<String> = on.iter().map(|r| format!("{}: {}", txt(r, 0), int(r, 1))).collect();
        let size = f.size(&[w, h]);
        let cells = vec![size.clone(), n.to_string(), on.join("; ")];
        let row = f.known(format!("{id}.size.{}", i + 1), format!("{name} {size}"), format!("× {n}"));
        rows.push(Row { cells, ..row });
    }
    if rows.is_empty() {
        return Ok(rows);
    }
    for (key, label, keys) in asks {
        // the property table does not tell doors from windows: the opening does
        let v = f.rows(&format!(
            "SELECT DISTINCT CAST(p.value AS TEXT) FROM prop p JOIN opening o ON o.id=p.ref \
             WHERE p.kind='opening' AND o.kind='{kind}' AND LOWER(REPLACE(p.key,' ','_')) IN ({keys}) \
             AND p.value IS NOT NULL ORDER BY 1 LIMIT 12"
        ))?;
        rows.push(f.known(format!("{id}.{key}"), f.t(label), names(&v, 0)));
    }
    Ok(rows)
}

fn components(f: &Facts) -> Result<Vec<Row>, SheetError> {
    let rows = f.rows(
        "SELECT t.id, a.name, t.name, count(*) FROM comp c JOIN comp_type t ON t.id=c.ctype \
         JOIN comp_family a ON a.id=t.family GROUP BY t.id ORDER BY a.category, a.name, t.name",
    )?;
    let one = |r: &Vec<Sql>| {
        let (fam, ty) = (txt(r, 1), txt(r, 2));
        let label = if fam == ty || ty.is_empty() { fam } else { format!("{fam}: {ty}") };
        f.known(format!("spec.components.{}", int(r, 0)), label, format!("× {}", int(r, 3)))
    };
    Ok(rows.iter().map(one).collect())
}

/// Element types in use, then what a specification has to say about them. A kind the model does
/// not have gets no section.
pub(super) fn specification(f: &Facts) -> Result<Sections, SheetError> {
    let mut walls = type_rows(f, "spec.walls", WALL_TYPES, WALL_LAYERS, true)?;
    if !walls.is_empty() {
        walls.push(f.prop("spec.walls.fire", "doctext.fire", "'wall','wall_type'", FIRE)?);
        walls.push(f.prop("spec.walls.thermal", "doctext.thermal", "'wall','wall_type'", THERMAL)?);
    }
    let mut floors = type_rows(f, "spec.floors", &layered("slab"), SLAB_LAYERS, true)?;
    if !floors.is_empty() {
        floors.push(f.prop("spec.floors.fire", "doctext.fire", "'slab','slab_type'", FIRE)?);
    }
    let mut roofs = type_rows(f, "spec.roofs", &layered("roof"), SLAB_LAYERS, true)?;
    if !roofs.is_empty() {
        roofs.push(f.prop("spec.roofs.thermal", "doctext.thermal", "'roof'", THERMAL)?);
    }
    let mut glass = vec![];
    if let Some(v) = curtain(f)? {
        glass.push(f.known("spec.curtain.area", f.t("elem.curtain_wall.many"), v));
        glass.push(f.asked("spec.curtain.glazing", f.t("doctext.glazing")));
    }
    let doors = opening_spec(
        f,
        "door",
        "spec.doors",
        &[
            ("material", "doctext.material", "'material'"),
            ("fire", "doctext.fire", FIRE),
            ("hardware", "doctext.hardware", "'hardware'"),
        ],
    )?;
    let windows = opening_spec(
        f,
        "window",
        "spec.windows",
        &[
            ("material", "doctext.material", "'material','frame_material'"),
            ("glazing", "doctext.glazing", "'glazing'"),
            ("thermal", "doctext.thermal", THERMAL),
        ],
    )?;
    let mut flights = stairs(f, "spec.stairs")?;
    for r in f.rows(
        "SELECT MIN(r.id), r.material, ROUND(r.height,3), total(q.length) FROM railing r \
         LEFT JOIN railing_qty q ON q.railing=r.id GROUP BY r.material, 3 ORDER BY 1",
    )? {
        let v = [f.material(&txt(&r, 1)), f.size(&[real(&r, 2)]), f.metres(real(&r, 3))];
        let v: Vec<String> = v.into_iter().filter(|s| !s.is_empty()).collect();
        flights.push(f.known(format!("spec.stairs.railing.{}", int(&r, 0)), f.t("elem.railing.many"), v.join("; ")));
    }
    let mut frame = structure(f, "spec.structure")?;
    if !frame.is_empty() {
        let kinds = "'col','beam','member_type'";
        frame.push(f.prop("spec.structure.strength", "doctext.strength", kinds, STRENGTH)?);
        frame.push(f.prop("spec.structure.fire", "doctext.fire", kinds, FIRE)?);
    }
    let mut out = vec![
        ("spec.walls", walls),
        ("spec.floors", floors),
        ("spec.roofs", roofs),
        ("spec.ceilings", type_rows(f, "spec.ceilings", &layered("ceiling"), SLAB_LAYERS, true)?),
        ("spec.curtain", glass),
        ("spec.doors", doors),
        ("spec.windows", windows),
        ("spec.stairs", flights),
        ("spec.structure", frame),
        ("spec.services", services(f, "spec.services")?),
        ("spec.components", components(f)?),
    ];
    out.retain(|(_, rows)| !rows.is_empty());
    Ok(out)
}
