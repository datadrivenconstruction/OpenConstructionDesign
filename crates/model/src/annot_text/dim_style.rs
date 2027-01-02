// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Dimension styles: named types next to the text and line styles. A dimension of a plan
//! (`dim.annot_style`) or a chain of a view (`anno.dim_style`) refers to one; without a style it is
//! drawn as the drawing standard says. The style chosen last is the one new dimensions take, and a
//! view may name one for the chains it makes itself (`ViewGfx::dim_style`). Sizes are sheet mm.

use rusqlite::types::Value as Sql;
use rusqlite::{params, Connection, OptionalExtension};

use super::batch::free_name;
use super::{no_anno, TextStyle};
use crate::ops::Inv;
use crate::phases::ViewKey;
use crate::{Error, Model};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(super) const DDL: &str = "
CREATE TABLE IF NOT EXISTS anno_dim_style(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE,
    height_mm REAL NOT NULL, ends TEXT NOT NULL, ends_mm REAL NOT NULL, gap_mm REAL NOT NULL,
    over_mm REAL NOT NULL, text_gap_mm REAL NOT NULL, witness INTEGER NOT NULL, units TEXT NOT NULL,
    round_mm REAL NOT NULL, color INTEGER);
";

const COLS: &str = "id,name,height_mm,ends,ends_mm,gap_mm,over_mm,text_gap_mm,witness,units,round_mm,color";

/// What stands at the ends of a dimension line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DimEnds {
    #[default]
    Tick,
    Arrow,
    Dot,
}

impl DimEnds {
    pub const ALL: [Self; 3] = [Self::Tick, Self::Arrow, Self::Dot];
    pub fn code(self) -> &'static str {
        match self {
            Self::Tick => "tick",
            Self::Arrow => "arrow",
            Self::Dot => "dot",
        }
    }
    fn of(s: &str) -> Self {
        Self::ALL.into_iter().find(|e| e.code() == s).unwrap_or_default()
    }
}

/// Unit a length is written in; `Project` is the unit of the sheet or the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DimUnits {
    #[default]
    Project,
    Mm,
    Cm,
    M,
    Feet,
}

impl DimUnits {
    pub const ALL: [Self; 5] = [Self::Project, Self::Mm, Self::Cm, Self::M, Self::Feet];
    pub fn code(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Mm => "mm",
            Self::Cm => "cm",
            Self::M => "m",
            Self::Feet => "ft",
        }
    }
    fn of(s: &str) -> Self {
        Self::ALL.into_iter().find(|e| e.code() == s).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DimStyle {
    pub id: i64,
    pub name: String,
    pub height_mm: f64,
    pub ends: DimEnds,
    /// Length of an arrow or a tick; a dot is a quarter of it in radius.
    pub ends_mm: f64,
    /// Free space between the measured point and its extension line.
    pub gap_mm: f64,
    /// Extension line past the dimension line.
    pub over_mm: f64,
    /// Between the dimension line and its figure.
    pub text_gap_mm: f64,
    /// Extension lines are drawn.
    pub witness: bool,
    pub units: DimUnits,
    /// Lengths are rounded to this step, mm; feet and inches keep their eighth of an inch.
    pub round_mm: f64,
    /// `None`: black on paper, the ink of the view on screen.
    pub color: Option<[u8; 3]>,
}

impl Default for DimStyle {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            height_mm: 2.5,
            ends: DimEnds::Tick,
            ends_mm: 2.5,
            gap_mm: 1.5,
            over_mm: 2.0,
            text_gap_mm: 0.8,
            witness: true,
            units: DimUnits::Project,
            round_mm: 1.0,
            color: None,
        }
    }
}

impl DimStyle {
    pub fn dot_mm(&self) -> f64 {
        self.ends_mm / 4.0
    }

    /// A length rounded to the step of the style, m.
    pub fn rounded(&self, m: f64) -> f64 {
        (m * 1000.0 / self.round_mm).round() * self.round_mm / 1000.0
    }

    /// The figure of a length of `m` metres; `feet`: the project works in feet and inches.
    pub fn length(&self, m: f64, feet: bool, sep: &str) -> String {
        let unit = match self.units {
            DimUnits::Project if feet => return super::feet_inches(m),
            DimUnits::Feet => return super::feet_inches(m),
            DimUnits::Project | DimUnits::Mm => 1.0,
            DimUnits::Cm => 10.0,
            DimUnits::M => 1000.0,
        };
        // as many decimals as the step needs in this unit
        let whole = |k: i32| {
            let x = self.round_mm / unit * 10f64.powi(k);
            (x - x.round()).abs() < 1e-6 && x.round() > 0.0
        };
        let d = (0..4).find(|k| whole(*k)).unwrap_or(4) as usize;
        let v = self.rounded(m) * 1000.0 / unit;
        let v = if v == 0.0 { 0.0 } else { v };
        format!("{v:.d$}").replace('.', sep)
    }

    /// The figure of an angle: two decimals without trailing zeros, on screen and on a sheet.
    pub fn angle(&self, deg: f64, sep: &str) -> String {
        let s = format!("{deg:.2}");
        format!("{}°", s.trim_end_matches('0').trim_end_matches('.').replace('.', sep))
    }

    fn check(&self) -> Result<(), Error> {
        let within = |v: f64, lo: f64, hi: f64| v.is_finite() && (lo..=hi).contains(&v);
        let ok = within(self.height_mm, 0.5, 50.0)
            && within(self.ends_mm, 0.0, 50.0)
            && within(self.gap_mm, 0.0, 50.0)
            && within(self.over_mm, 0.0, 50.0)
            && within(self.text_gap_mm, 0.0, 50.0)
            && within(self.round_mm, 0.001, 1000.0);
        if self.name.trim().is_empty() || !ok {
            return Err(Error::Invalid("dimension style needs a name and sizes within their limits".into()));
        }
        Ok(())
    }

    fn color_int(&self) -> Option<i64> {
        self.color.map(|c| (i64::from(c[0]) << 16) | (i64::from(c[1]) << 8) | i64::from(c[2]))
    }
}

/// The table and the columns that refer to it, added by presence.
pub(super) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    if !crate::schema::has_col(db, "anno", "dim_style")? {
        db.execute_batch("ALTER TABLE anno ADD COLUMN dim_style INTEGER")?;
    }
    Ok(())
}

/// `col` of `table` for a SELECT, NULL where it is not there: a file that cannot be written is
/// read without the upgrade.
pub(crate) fn style_col(db: &Connection, table: &str, col: &'static str) -> Result<&'static str, Error> {
    Ok(if crate::schema::has_col(db, table, col)? { col } else { "NULL" })
}

pub(super) fn styles_in(db: &Connection) -> Result<Vec<DimStyle>, Error> {
    if !crate::schema::has_table(db, "anno_dim_style")? {
        return Ok(vec![]);
    }
    let mut st = db.prepare_cached(&format!("SELECT {COLS} FROM anno_dim_style ORDER BY id"))?;
    let v = st
        .query_map([], |r| {
            let color: Option<i64> = r.get(11)?;
            Ok(DimStyle {
                id: r.get(0)?,
                name: r.get(1)?,
                height_mm: r.get(2)?,
                ends: DimEnds::of(&r.get::<_, String>(3)?),
                ends_mm: r.get(4)?,
                gap_mm: r.get(5)?,
                over_mm: r.get(6)?,
                text_gap_mm: r.get(7)?,
                witness: r.get(8)?,
                units: DimUnits::of(&r.get::<_, String>(9)?),
                round_mm: r.get(10)?,
                color: color.map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    // a row damaged outside the program must not divide by zero or blank a drawing
    Ok(v.into_iter().filter(|s| s.check().is_ok()).collect())
}

/// Styles by id, shared by everything drawn with them.
pub(crate) fn shared(db: &Connection) -> Result<BTreeMap<i64, Arc<DimStyle>>, Error> {
    Ok(styles_in(db)?.into_iter().map(|s| (s.id, Arc::new(s))).collect())
}

fn known(db: &Connection, table: &str, id: i64) -> Result<(), Error> {
    let n: i64 = db.query_row(&format!("SELECT count(*) FROM {table} WHERE id=?1"), [id], |r| r.get(0))?;
    if n == 0 {
        return Err(Error::Invalid(format!("no such style {id}")));
    }
    Ok(())
}

/// Puts `style` into `col` of the rows `ids`; undo puts the old one back. The count that changed.
fn give(db: &Connection, mut inv: Inv, (table, col): (&str, &str), only: &str, ids: &[i64], style: Option<i64>) -> Result<(usize, Inv), Error> {
    let mut n = 0;
    for id in ids.iter().copied().collect::<BTreeSet<_>>() {
        let was: Option<Option<i64>> = db
            .query_row(&format!("SELECT {col} FROM {table} WHERE id=?1 AND {only}"), [id], |r| r.get(0))
            .optional()?;
        let Some(was) = was else {
            return Err(no_anno(id));
        };
        if was == style {
            continue;
        }
        let sql = format!("UPDATE {table} SET {col}=?2 WHERE id=?1");
        db.execute(&sql, params![id, style])?;
        inv = inv.sql(&sql, vec![Sql::Integer(id), was.map_or(Sql::Null, Sql::Integer)]);
        n += 1;
    }
    Ok((n, inv))
}

const DIM: (&str, &str) = ("dim", "annot_style");
const ANNO: (&str, &str) = ("anno", "dim_style");
const TEXT: (&str, &str) = ("anno", "text_style");
const IS_DIM: &str = "kind<>'tag'";
const IS_CHAIN: &str = "kind='dims'";
const HAS_TEXT: &str = "kind IN ('text','spot')";

/// The style new dimensions take: the one chosen last in the project; one that is gone is none.
pub(crate) fn now(db: &Connection) -> Result<Option<i64>, Error> {
    let mut st = db.prepare_cached(
        "SELECT s.id FROM meta m JOIN anno_dim_style s ON s.id=m.value WHERE m.key='dim_style_now'",
    )?;
    Ok(st.query_row([], |r| r.get(0)).optional()?)
}

/// Remembers `style` as the one chosen last; undo puts the old one back.
fn choose(db: &Connection, inv: Inv, style: Option<i64>) -> Result<Inv, Error> {
    const PUT: &str = "INSERT INTO meta(key,value) VALUES ('dim_style_now',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value";
    const DROP: &str = "DELETE FROM meta WHERE key='dim_style_now'";
    let was: Option<i64> = db.query_row("SELECT value FROM meta WHERE key='dim_style_now'", [], |r| r.get(0)).optional()?;
    if was == style {
        return Ok(inv);
    }
    match style {
        Some(s) => db.execute(PUT, [s])?,
        None => db.execute(DROP, [])?,
    };
    Ok(match was {
        Some(w) => inv.sql(PUT, vec![Sql::Integer(w)]),
        None => inv.sql(DROP, vec![]),
    })
}

fn give_dims(db: &Connection, inv: Inv, dims: &[i64], annos: &[i64], style: Option<i64>) -> Result<(usize, Inv), Error> {
    let (a, inv) = give(db, inv, DIM, IS_DIM, dims, style)?;
    let (b, inv) = give(db, inv, ANNO, IS_CHAIN, annos, style)?;
    Ok((a + b, inv))
}

fn insert(db: &Connection, s: &DimStyle) -> Result<i64, Error> {
    let name = free_name(db, "anno_dim_style", &s.name)?;
    db.execute(
        &format!("INSERT INTO anno_dim_style({COLS}) VALUES (NULL,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)"),
        params![
            name,
            s.height_mm,
            s.ends.code(),
            s.ends_mm,
            s.gap_mm,
            s.over_mm,
            s.text_gap_mm,
            s.witness,
            s.units.code(),
            s.round_mm,
            s.color_int()
        ],
    )?;
    Ok(db.last_insert_rowid())
}

/// The styles automatic dimensions wore before they are made again: by what they measure, and the
/// one they all shared, for a dimension that was not there before. Where there were none, a
/// dimension keeps the style new ones take.
pub(crate) struct Worn {
    by_refs: BTreeMap<String, Option<i64>>,
    all: Option<i64>,
}

impl Worn {
    pub(crate) fn of(db: &Connection, ids: &[i64]) -> Result<Self, Error> {
        let mut by_refs = BTreeMap::new();
        let mut seen: BTreeSet<Option<i64>> = BTreeSet::new();
        let mut st = db.prepare_cached("SELECT refs, annot_style FROM dim WHERE id=?1")?;
        for id in ids {
            let (refs, style): (String, Option<i64>) = st.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            seen.insert(style);
            let e = by_refs.entry(refs).or_insert(style);
            *e = style.or(*e);
        }
        let all = if seen.len() == 1 { seen.into_iter().next().flatten() } else { None };
        Ok(Self { by_refs, all })
    }

    pub(crate) fn put(&self, db: &Connection, id: i64, refs: &str) -> Result<(), Error> {
        if !self.by_refs.is_empty() {
            let s = self.by_refs.get(refs).copied().unwrap_or(self.all);
            db.execute("UPDATE dim SET annot_style=?2 WHERE id=?1", params![id, s])?;
        }
        Ok(())
    }
}

impl Model {
    pub fn dim_styles(&self) -> Result<Vec<DimStyle>, Error> {
        self.read_cached("dim_styles", 0, 0, || styles_in(&self.db))
    }

    /// The style new dimensions take: the one chosen last in the project.
    pub fn dim_style_now(&self) -> Result<Option<i64>, Error> {
        if !crate::schema::has_table(&self.db, "anno_dim_style")? {
            return Ok(None);
        }
        now(&self.db)
    }

    /// The style of the chains view `v` makes itself; `None`: the look of the drawing standard.
    pub fn chain_style(&self, v: ViewKey) -> Result<Option<Arc<DimStyle>>, Error> {
        let Some(id) = self.view_gfx(v)?.effective.dim_style else {
            return Ok(None);
        };
        Ok(self.dim_styles()?.into_iter().find(|s| s.id == id).map(Arc::new))
    }

    /// A new style (a taken name gets a number) worn at once by the dimensions `dims` and the
    /// view chains `annos`, and by the dimensions made after it: one operation. Its id.
    pub fn add_dim_style(&mut self, s: &DimStyle, dims: &[i64], annos: &[i64]) -> Result<i64, Error> {
        s.check()?;
        self.op("anno_dim_style", |db| {
            let id = insert(db, s)?;
            let (_, inv) = give_dims(db, Inv::default(), dims, annos, Some(id))?;
            let inv = choose(db, inv, Some(id))?;
            Ok((id, id, inv.delete("anno_dim_style", "id", id)))
        })
    }

    /// Changes style `s.id`: every dimension that wears it follows. One operation.
    pub fn update_dim_style(&mut self, s: &DimStyle) -> Result<(), Error> {
        s.check()?;
        self.op("anno_dim_style", |db| {
            known(db, "anno_dim_style", s.id)?;
            let taken: i64 = db.query_row(
                "SELECT count(*) FROM anno_dim_style WHERE name=?1 AND id<>?2",
                params![s.name.trim(), s.id],
                |r| r.get(0),
            )?;
            if taken > 0 {
                return Err(Error::Invalid(format!("the name '{}' is taken", s.name.trim())));
            }
            let inv = Inv::default().restore(db, "anno_dim_style", "id", s.id)?;
            db.execute(
                "UPDATE anno_dim_style SET name=?2,height_mm=?3,ends=?4,ends_mm=?5,gap_mm=?6,over_mm=?7,
                 text_gap_mm=?8,witness=?9,units=?10,round_mm=?11,color=?12 WHERE id=?1",
                params![
                    s.id,
                    s.name.trim(),
                    s.height_mm,
                    s.ends.code(),
                    s.ends_mm,
                    s.gap_mm,
                    s.over_mm,
                    s.text_gap_mm,
                    s.witness,
                    s.units.code(),
                    s.round_mm,
                    s.color_int()
                ],
            )?;
            Ok(((), s.id, inv))
        })
    }

    /// Deletes a style; what wore it is drawn as the drawing standard says. One operation.
    pub fn delete_dim_style(&mut self, id: i64) -> Result<(), Error> {
        self.op("anno_dim_style", |db| {
            known(db, "anno_dim_style", id)?;
            let (dims, annos) = wearers(db, id)?;
            let inv = Inv::default().restore(db, "anno_dim_style", "id", id)?;
            let (_, mut inv) = give_dims(db, inv, &dims, &annos, None)?;
            if now(db)? == Some(id) {
                inv = choose(db, inv, None)?;
            }
            // the number may be given to another style later
            let inv = crate::view_gfx::drop_dim_style(db, inv, id)?;
            db.execute("DELETE FROM anno_dim_style WHERE id=?1", [id])?;
            Ok(((), id, inv))
        })
    }

    /// Gives a style (`None`: the look of the drawing standard) to dimensions of plans and to
    /// chains of views, one operation; the count that changed. New dimensions take it from now on,
    /// so without any dimension this only chooses the style of the next ones.
    pub fn set_dim_style(&mut self, style: Option<i64>, dims: &[i64], annos: &[i64]) -> Result<usize, Error> {
        self.op("anno_dim_set", |db| {
            if let Some(s) = style {
                known(db, "anno_dim_style", s)?;
            }
            let (n, inv) = give_dims(db, Inv::default(), dims, annos, style)?;
            let inv = choose(db, inv, style)?;
            Ok((n, dims.first().or(annos.first()).copied().unwrap_or(0), inv))
        })
    }

    /// How many placed dimensions wear the style, how many plans and sections draw their outer
    /// chains in it (by themselves or by their template), and how many view templates name it.
    pub fn dim_style_users(&self, id: i64) -> Result<(usize, usize, usize), Error> {
        let (a, b) = wearers(&self.db, id)?;
        let mut st = self.db.prepare_cached("SELECT vkind, ref FROM view_gfx WHERE vkind IN ('level','view_def')")?;
        let rows: Vec<(String, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let mut views = 0;
        for (kind, r) in rows {
            let v = if kind == "level" { ViewKey::Plan(r) } else { ViewKey::Section(r) };
            views += usize::from(self.view_gfx(v)?.effective.dim_style == Some(id));
        }
        let mut st = self.db.prepare_cached("SELECT spec FROM view_template")?;
        let specs: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let templates = specs.iter().filter(|s| crate::view_gfx::ViewGfx::from_json(s).dim_style == Some(id)).count();
        Ok((a.len() + b.len(), views, templates))
    }

    /// The styles of these dimensions and chains, each once; `None` is a dimension without one.
    pub fn dim_styles_of(&self, dims: &[i64], annos: &[i64]) -> Result<BTreeSet<Option<i64>>, Error> {
        let mut out = BTreeSet::new();
        for ((table, col), ids) in [(DIM, dims), (ANNO, annos)] {
            let col = style_col(&self.db, table, col)?;
            let mut st = self.db.prepare_cached(&format!("SELECT {col} FROM {table} WHERE id=?1"))?;
            for id in ids {
                out.extend(st.query_row([id], |r| r.get::<_, Option<i64>>(0)).optional()?);
            }
        }
        Ok(out)
    }

    /// Of these annotations the notes and spots, which have a text style, and the dimension chains,
    /// which have a dimension style.
    pub fn annos_with_text(&self, annos: &[i64]) -> Result<(Vec<i64>, Vec<i64>), Error> {
        let (mut texts, mut chains) = (vec![], vec![]);
        let mut st = self.db.prepare_cached("SELECT kind FROM anno WHERE id=?1")?;
        for id in annos {
            match st.query_row([id], |r| r.get::<_, String>(0)).optional()?.as_deref() {
                Some("text" | "spot") => texts.push(*id),
                Some("dims") => chains.push(*id),
                _ => {}
            }
        }
        Ok((texts, chains))
    }

    /// The text styles of these annotations, each once; `None` is one without a style.
    pub fn text_styles_of(&self, annos: &[i64]) -> Result<BTreeSet<Option<i64>>, Error> {
        let mut st = self.db.prepare_cached("SELECT text_style FROM anno WHERE id=?1")?;
        let mut out = BTreeSet::new();
        for id in annos {
            out.extend(st.query_row([id], |r| r.get::<_, Option<i64>>(0)).optional()?);
        }
        Ok(out)
    }

    /// Changes text style `s.id`: every annotation that has it follows. One operation.
    pub fn update_text_style(&mut self, s: &TextStyle) -> Result<(), Error> {
        check_text(s)?;
        self.op("anno_text_style", |db| {
            known(db, "anno_text_style", s.id)?;
            let inv = Inv::default().restore(db, "anno_text_style", "id", s.id)?;
            db.execute(
                "UPDATE anno_text_style SET name=?2,height_mm=?3,bold=?4,underline=?5,frame=?6 WHERE id=?1",
                params![s.id, s.name.trim(), s.height_mm, s.bold, s.underline, s.frame],
            )?;
            Ok(((), s.id, inv))
        })
    }

    /// A new text style (a taken name gets a number) given at once to the notes and spots `annos`:
    /// one operation. Its id.
    pub fn add_text_style_to(&mut self, s: &TextStyle, annos: &[i64]) -> Result<i64, Error> {
        check_text(s)?;
        self.op("anno_text_style", |db| {
            let name = free_name(db, "anno_text_style", &s.name)?;
            db.execute(
                "INSERT INTO anno_text_style(name,height_mm,bold,underline,frame) VALUES (?1,?2,?3,?4,?5)",
                params![name, s.height_mm, s.bold, s.underline, s.frame],
            )?;
            let id = db.last_insert_rowid();
            let (_, inv) = give(db, Inv::default(), TEXT, HAS_TEXT, annos, Some(id))?;
            Ok((id, id, inv.delete("anno_text_style", "id", id)))
        })
    }

    /// Gives a text style to many notes and spots, one operation; the count that changed.
    pub fn set_text_style(&mut self, style: Option<i64>, annos: &[i64]) -> Result<usize, Error> {
        self.op("anno_style", |db| {
            if let Some(s) = style {
                known(db, "anno_text_style", s)?;
            }
            let (n, inv) = give(db, Inv::default(), TEXT, HAS_TEXT, annos, style)?;
            Ok((n, annos.first().copied().unwrap_or(0), inv))
        })
    }

    /// How many annotations have the text style.
    pub fn text_style_users(&self, id: i64) -> Result<usize, Error> {
        Ok(ids_of(&self.db, TEXT, id)?.len())
    }
}

fn check_text(s: &TextStyle) -> Result<(), Error> {
    if !(0.5..=50.0).contains(&s.height_mm) || s.name.trim().is_empty() {
        return Err(Error::Invalid("text style needs a name and a height within its limits".into()));
    }
    Ok(())
}

fn ids_of(db: &Connection, (table, col): (&str, &str), style: i64) -> Result<Vec<i64>, Error> {
    let mut st = db.prepare_cached(&format!("SELECT id FROM {table} WHERE {col}=?1 ORDER BY id"))?;
    let v = st.query_map([style], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

fn wearers(db: &Connection, id: i64) -> Result<(Vec<i64>, Vec<i64>), Error> {
    Ok((ids_of(db, DIM, id)?, ids_of(db, ANNO, id)?))
}

#[cfg(test)]
#[path = "dim_style_tests.rs"]
mod tests;
