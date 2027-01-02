// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tag types: what a tag says, as lines of parameters with a prefix, a suffix and a unit, and its
//! text style (`anno_text_style`, the one of notes). A tag names its type (`dim.annot_type`) and
//! holds no text, so an edit of the type shows in all its tags. No type: the built-in text of
//! the category. New tags take the default type of their category. Table and column are added by
//! presence (nullable); an older build shows the built-in text and keeps both.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value as Json};

use super::super::Ctx;
use super::{HostInfo, TagCat, TagHost, TagText};
use crate::ops::Inv;
use crate::params::{ParamDef, ParamType, PVal};
use crate::{Error, Model};

/// Lines of a tag, and parts of a line, at most.
const MOST_ROWS: usize = 12;
const MOST_PARTS: usize = 12;

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    if !crate::schema::has_col(db, "dim", "kind")? {
        return Ok(());
    }
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tag_type(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, cat TEXT NOT NULL,
            text_style INTEGER, dflt INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL);",
    )?;
    for col in ["annot_type", "annot_view"] {
        if !crate::schema::has_col(db, "dim", col)? {
            db.execute_batch(&format!("ALTER TABLE dim ADD COLUMN {col} INTEGER"))?;
        }
    }
    Ok(())
}

/// A file opened read-only is not migrated: it has no types and no section tags.
pub(super) fn there(db: &Connection) -> Result<bool, Error> {
    crate::schema::has_col(db, "dim", "annot_type")
}

impl TagCat {
    pub const ALL: [TagCat; 5] = [TagCat::Door, TagCat::Window, TagCat::Room, TagCat::Wall, TagCat::Comp];

    pub fn key(self) -> &'static str {
        match self {
            TagCat::Door => "door",
            TagCat::Window => "window",
            TagCat::Room => "room",
            TagCat::Wall => "wall",
            TagCat::Comp => "comp",
        }
    }
    pub fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == s)
    }
}

/// Where a part of a tag takes its value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TagSrc {
    /// The number or mark; for a wall or a component its keynote or type name.
    Mark,
    /// Room name.
    Name,
    /// Name of the element's type.
    Type,
    Level,
    /// Room area.
    Area,
    /// Room floor finish.
    Finish,
    Width,
    Height,
    Sill,
    Length,
    Thickness,
    /// Project parameter: its id here and its name (a type carried to another model finds it by name).
    Param(i64, String),
    /// Property of the element by key (imported models).
    Prop(String),
}

impl TagSrc {
    /// The built-in sources a category has.
    pub fn of(cat: TagCat) -> &'static [TagSrc] {
        use TagSrc::*;
        const OPENING: &[TagSrc] = &[Mark, Type, Width, Height, Sill, Level];
        const ROOM: &[TagSrc] = &[Mark, Name, Area, Finish, Height, Level];
        const WALL: &[TagSrc] = &[Mark, Type, Length, Height, Thickness, Level];
        const COMP: &[TagSrc] = &[Mark, Type, Level];
        match cat {
            TagCat::Door | TagCat::Window => OPENING,
            TagCat::Room => ROOM,
            TagCat::Wall => WALL,
            TagCat::Comp => COMP,
        }
    }
    pub fn key(&self) -> &'static str {
        match self {
            TagSrc::Mark => "mark",
            TagSrc::Name => "name",
            TagSrc::Type => "type",
            TagSrc::Level => "level",
            TagSrc::Area => "area",
            TagSrc::Finish => "finish",
            TagSrc::Width => "width",
            TagSrc::Height => "height",
            TagSrc::Sill => "sill",
            TagSrc::Length => "length",
            TagSrc::Thickness => "thickness",
            TagSrc::Param(..) => "param",
            TagSrc::Prop(_) => "prop",
        }
    }
}

/// Unit a length, an area or a volume is written in; `Project` follows the units of the project
/// or the sheet. Areas and volumes have no `Mm` and `Cm`: metres are taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TagUnit {
    #[default]
    Project,
    Mm,
    Cm,
    M,
    Ft,
}

impl TagUnit {
    pub const ALL: [TagUnit; 5] = [TagUnit::Project, TagUnit::Mm, TagUnit::Cm, TagUnit::M, TagUnit::Ft];

    pub fn key(self) -> &'static str {
        match self {
            TagUnit::Project => "project",
            TagUnit::Mm => "mm",
            TagUnit::Cm => "cm",
            TagUnit::M => "m",
            TagUnit::Ft => "ft",
        }
    }
}

/// One parameter of a tag line. An empty value leaves its prefix and suffix out too.
#[derive(Clone, Debug, PartialEq)]
pub struct TagPart {
    pub src: TagSrc,
    pub prefix: String,
    pub suffix: String,
    pub unit: TagUnit,
    /// Writes the unit's symbol after the number.
    pub symbol: bool,
    /// Decimals; None: 0 for mm, 1 for cm, 2 otherwise.
    pub decimals: Option<u8>,
}

impl TagPart {
    pub fn new(src: TagSrc) -> Self {
        Self { src, prefix: String::new(), suffix: String::new(), unit: TagUnit::Project, symbol: true, decimals: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TagType {
    pub id: i64,
    pub name: String,
    pub cat: TagCat,
    /// Text style of notes; None: the tag size of the plan or the sheet's standard.
    pub text_style: Option<i64>,
    /// New tags of the category take this type.
    pub default: bool,
    pub rows: Vec<Vec<TagPart>>,
}

impl TagType {
    /// A new type that says what the built-in tag of the category says.
    pub fn starter(cat: TagCat, name: &str) -> Self {
        let p = TagPart::new;
        let rows = match cat {
            TagCat::Room => vec![vec![p(TagSrc::Mark), p(TagSrc::Name)], vec![p(TagSrc::Area)]],
            _ => vec![vec![p(TagSrc::Mark)]],
        };
        Self { id: 0, name: name.into(), cat, text_style: None, default: false, rows }
    }

    fn data(&self) -> String {
        let part = |p: &TagPart| {
            let mut j = json!({"src": p.src.key(), "unit": p.unit.key(), "symbol": p.symbol});
            match &p.src {
                TagSrc::Param(id, name) => {
                    j["id"] = json!(id);
                    j["key"] = json!(name);
                }
                TagSrc::Prop(k) => j["key"] = json!(k),
                _ => {}
            }
            if !p.prefix.is_empty() {
                j["pre"] = json!(p.prefix);
            }
            if !p.suffix.is_empty() {
                j["post"] = json!(p.suffix);
            }
            if let Some(d) = p.decimals {
                j["dec"] = json!(d);
            }
            j
        };
        json!({"rows": self.rows.iter().map(|r| r.iter().map(part).collect::<Vec<_>>()).collect::<Vec<_>>()}).to_string()
    }
}

/// Parts this build does not know (a newer one wrote them) are left out of the text.
fn rows_of(data: &str) -> Vec<Vec<TagPart>> {
    let v: Json = serde_json::from_str(data).unwrap_or(Json::Null);
    let part = |j: &Json| -> Option<TagPart> {
        let key = j["key"].as_str().unwrap_or_default();
        let src = match j["src"].as_str()? {
            "param" => TagSrc::Param(j["id"].as_i64().unwrap_or(0), key.into()),
            "prop" => TagSrc::Prop(key.into()),
            k => TagCat::ALL.into_iter().flat_map(TagSrc::of).find(|s| s.key() == k)?.clone(),
        };
        let word = |k: &str| j[k].as_str().unwrap_or_default().to_string();
        Some(TagPart {
            src,
            prefix: word("pre"),
            suffix: word("post"),
            unit: TagUnit::ALL.into_iter().find(|u| j["unit"].as_str() == Some(u.key())).unwrap_or_default(),
            symbol: j["symbol"].as_bool().unwrap_or(true),
            decimals: j["dec"].as_u64().map(|d| d.min(6) as u8),
        })
    };
    let rows = v["rows"].as_array().cloned().unwrap_or_default();
    rows.iter().map(|r| r.as_array().into_iter().flatten().filter_map(part).collect()).collect()
}

/// The value of a part for one element.
#[derive(Clone, Debug, PartialEq)]
pub enum TagVal {
    /// Taken from [`TagText`] when the text is written: a sheet may show another number there.
    Mark,
    Name,
    Area,
    Finish,
    Text(String),
    Number(f64),
    Metres(f64),
    SquareMetres(f64),
    CubicMetres(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TagCell {
    pub val: TagVal,
    pub part: TagPart,
}

/// How numbers are written: imperial units, the decimal mark, the symbols.
#[derive(Clone, Debug, PartialEq)]
pub struct TagFmt {
    pub imperial: bool,
    pub decimal: String,
    pub mm: String,
    pub cm: String,
    pub m: String,
}

impl Default for TagFmt {
    fn default() -> Self {
        Self { imperial: false, decimal: ".".into(), mm: "mm".into(), cm: "cm".into(), m: "m".into() }
    }
}

impl TagFmt {
    /// From the area unit a sheet writes: its letters are those of the sheet's language.
    pub fn of_area_unit(unit: &str, decimal: &str) -> Self {
        let base = Self { imperial: unit.starts_with("ft"), decimal: decimal.into(), ..Self::default() };
        match unit.strip_suffix('\u{b2}') {
            Some("\u{43c}") => Self { mm: "\u{43c}\u{43c}".into(), cm: "\u{441}\u{43c}".into(), m: "\u{43c}".into(), ..base },
            _ => base,
        }
    }

    fn number(&self, v: f64, decimals: usize) -> String {
        // half goes away from zero, also when the binary form lies a hair under it
        let k = 10f64.powi(decimals as i32);
        let r = ((v.abs() * k * (1.0 + 1e-12) + 0.5).floor() / k).copysign(v);
        let s = format!("{r:.decimals$}");
        // "-0.00" is a zero
        let s = match s.strip_prefix('-') {
            Some(z) if z.bytes().all(|b| b == b'0' || b == b'.') => z.to_string(),
            _ => s,
        };
        s.replace('.', &self.decimal)
    }

    /// `power`: 1 a length, 2 an area, 3 a volume.
    fn measure(&self, v: f64, power: i32, p: &TagPart) -> String {
        let unit = match p.unit {
            TagUnit::Project if self.imperial && power == 1 => return crate::annot_text::feet_inches(v),
            TagUnit::Project if self.imperial => TagUnit::Ft,
            TagUnit::Project if power == 1 => TagUnit::Mm,
            TagUnit::Project => TagUnit::M,
            TagUnit::Mm | TagUnit::Cm if power > 1 => TagUnit::M,
            u => u,
        };
        let (size, word, dec) = match unit {
            TagUnit::Mm => (0.001, self.mm.as_str(), 0),
            TagUnit::Cm => (0.01, self.cm.as_str(), 1),
            TagUnit::Ft => (0.3048, "ft", 2),
            _ => (1.0, self.m.as_str(), 2),
        };
        let n = self.number(v / f64::powi(size, power), p.decimals.map_or(dec, usize::from));
        let raised = ["", "", "\u{b2}", "\u{b3}"][power as usize];
        if p.symbol {
            format!("{n} {word}{raised}")
        } else {
            n
        }
    }
}

impl TagText {
    fn cell(&self, c: &TagCell, f: &TagFmt) -> String {
        let s = match &c.val {
            TagVal::Mark => self.mark.trim().to_string(),
            TagVal::Name => self.name.trim().to_string(),
            TagVal::Finish => self.finish.clone().unwrap_or_default(),
            TagVal::Area => self.area.map_or_else(String::new, |a| f.measure(a, 2, &c.part)),
            TagVal::Text(s) => s.trim().to_string(),
            TagVal::Number(v) => match c.part.decimals {
                Some(d) => f.number(*v, d.into()),
                None => PVal::Num(*v).text().replace('.', &f.decimal),
            },
            TagVal::Metres(v) => f.measure(*v, 1, &c.part),
            TagVal::SquareMetres(v) => f.measure(*v, 2, &c.part),
            TagVal::CubicMetres(v) => f.measure(*v, 3, &c.part),
        };
        if s.is_empty() {
            s
        } else {
            format!("{}{s}{}", c.part.prefix, c.part.suffix)
        }
    }

    /// The lines the tag's type gives; None: the tag has no type and shows the built-in text.
    /// Parts of a line are set apart by a space, empty lines are left out, nothing at all is "?".
    pub fn typed_lines(&self, f: &TagFmt) -> Option<Vec<String>> {
        let rows = self.rows.as_ref()?;
        let mut out: Vec<String> = vec![];
        for r in rows {
            let words: Vec<String> = r.iter().map(|c| self.cell(c, f)).filter(|s| !s.is_empty()).collect();
            if !words.is_empty() {
                out.push(words.join(" "));
            }
        }
        if out.is_empty() {
            out.push("?".into());
        }
        Some(out)
    }
}

/// The types of a model and what is needed to read their values, loaded once per pass.
pub(super) struct Types {
    list: BTreeMap<i64, TagType>,
    heights: BTreeMap<i64, f64>,
    of_tag: BTreeMap<i64, i64>,
    params: Vec<ParamDef>,
    formulas: crate::params::Pass,
    /// Ids of the hosts of this pass by table, in order.
    hosts: BTreeMap<&'static str, Vec<i64>>,
    /// What the parts say about them, by table and source, read together with the first of them.
    read: RefCell<HashMap<(&'static str, String), HashMap<i64, TagVal>>>,
}

fn all(db: &Connection) -> Result<BTreeMap<i64, TagType>, Error> {
    if !there(db)? {
        return Ok(BTreeMap::new());
    }
    let mut st = db.prepare_cached("SELECT id, name, cat, text_style, dflt, data FROM tag_type ORDER BY id")?;
    let rows = st.query_map([], |r| {
        let (id, cat): (i64, String) = (r.get(0)?, r.get(2)?);
        Ok(TagCat::from_key(&cat).map(|cat| {
            Ok::<_, rusqlite::Error>(TagType {
                id,
                name: r.get(1)?,
                cat,
                text_style: r.get(3)?,
                default: r.get::<_, i64>(4)? != 0,
                rows: rows_of(&r.get::<_, String>(5)?),
            })
        }))
    })?;
    let mut out = BTreeMap::new();
    for t in rows {
        if let Some(t) = t? {
            let t = t?;
            out.insert(t.id, t);
        }
    }
    Ok(out)
}

impl Types {
    pub(super) fn load(db: &Connection) -> Result<Self, Error> {
        let list = all(db)?;
        if list.is_empty() {
            return Ok(Self { list, heights: BTreeMap::new(), of_tag: BTreeMap::new(), params: vec![], formulas: Default::default(), hosts: BTreeMap::new(), read: Default::default() });
        }
        let pairs = |sql: &str| -> Result<Vec<(i64, i64)>, Error> {
            let mut st = db.prepare_cached(sql)?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            Ok(v)
        };
        let of_tag = pairs("SELECT id, annot_type FROM dim WHERE annot_type IS NOT NULL AND kind='tag'")?;
        let heights = crate::annot_text::text_styles_in(db)?.into_iter().map(|s| (s.id, s.height_mm)).collect();
        let named = list.values().flat_map(|t| t.rows.iter().flatten()).any(|p| matches!(p.src, TagSrc::Param(..)));
        let params = if named { crate::params::load_defs(db)? } else { vec![] };
        Ok(Self { list, heights, of_tag: of_tag.into_iter().collect(), params, formulas: Default::default(), hosts: BTreeMap::new(), read: Default::default() })
    }

    /// Names the hosts [`Types::fill`] will be asked for: `tags` with their hosts and the hosts
    /// of `new` tags. Any other host is read alone.
    pub(super) fn expect(&mut self, tags: impl IntoIterator<Item = (i64, TagHost)>, new: &[TagHost]) {
        if self.list.is_empty() {
            return;
        }
        let typed = tags.into_iter().filter(|(id, _)| self.of_tag.contains_key(id)).map(|x| x.1);
        let all: BTreeSet<(&'static str, i64)> = typed.chain(new.iter().copied()).map(|h| (h.table(), h.id())).collect();
        self.hosts.clear();
        self.read.borrow_mut().clear();
        for (table, id) in all {
            self.hosts.entry(table).or_default().push(id);
        }
    }

    /// What `src` says about row `id`; `read` gives it for many rows at once.
    fn together(
        &self,
        (table, id): (&'static str, i64),
        src: String,
        read: impl FnOnce(&[i64]) -> Result<HashMap<i64, TagVal>, Error>,
    ) -> Result<Option<TagVal>, Error> {
        let Some(ids) = self.hosts.get(table).filter(|v| v.binary_search(&id).is_ok()) else {
            return Ok(read(&[id])?.remove(&id));
        };
        let at = (table, src);
        if let Some(m) = self.read.borrow().get(&at) {
            return Ok(m.get(&id).cloned());
        }
        let m = read(ids)?;
        let v = m.get(&id).cloned();
        self.read.borrow_mut().insert(at, m);
        Ok(v)
    }

    pub(super) fn of_tag(&self, tag: i64) -> Option<i64> {
        self.of_tag.get(&tag).copied()
    }

    pub(super) fn default_of(&self, cat: TagCat) -> Option<i64> {
        self.list.values().find(|t| t.cat == cat && t.default).map(|t| t.id)
    }

    /// Puts what type `ty` says about `host` into its text. A type of another category (a door
    /// that became a window) or one that is gone leaves the built-in text.
    pub(super) fn fill(&self, cx: &mut Ctx, host: TagHost, ty: Option<i64>, i: &mut HostInfo) -> Result<(), Error> {
        let Some(t) = ty.and_then(|t| self.list.get(&t)).filter(|t| t.cat == i.cat) else {
            return Ok(());
        };
        let mut rows = vec![];
        for r in &t.rows {
            let mut cells = vec![];
            for p in r {
                if let Some(val) = self.value(cx, host, &p.src)? {
                    cells.push(TagCell { val, part: p.clone() });
                }
            }
            rows.push(cells);
        }
        i.text.rows = Some(rows);
        i.text.kind = Some(t.id);
        i.text.height_mm = t.text_style.and_then(|s| self.heights.get(&s)).copied();
        Ok(())
    }

    fn value(&self, cx: &mut Ctx, host: TagHost, src: &TagSrc) -> Result<Option<TagVal>, Error> {
        let (table, id) = (host.table(), host.id());
        let db = cx.db;
        let word = |sql: &str| -> Result<Option<TagVal>, Error> {
            self.together((table, id), sql.into(), |ids| {
                let mut st = db.prepare_cached(sql)?;
                let rows = st.query_map([json!(ids).to_string()], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))?;
                rows.filter_map(|r| r.map(|(id, s)| s.map(|s| (id, TagVal::Text(s)))).transpose()).map(|r| r.map_err(Error::from)).collect()
            })
        };
        let metres = |sql: &str| -> Result<Option<TagVal>, Error> {
            self.together((table, id), sql.into(), |ids| {
                let mut st = db.prepare_cached(sql)?;
                let rows = st.query_map([json!(ids).to_string()], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<f64>>(1)?)))?;
                rows.filter_map(|r| r.map(|(id, x)| x.map(|x| (id, TagVal::Metres(x)))).transpose()).map(|r| r.map_err(Error::from)).collect()
            })
        };
        Ok(match (src, host) {
            (TagSrc::Mark, _) => Some(TagVal::Mark),
            (TagSrc::Name, _) => Some(TagVal::Name),
            (TagSrc::Area, _) => Some(TagVal::Area),
            (TagSrc::Finish, _) => Some(TagVal::Finish),
            (TagSrc::Type, TagHost::Wall(_)) => word("SELECT w.id, t.name FROM wall w JOIN wall_type t ON t.id=w.wtype WHERE w.id IN (SELECT value FROM json_each(?1))")?,
            (TagSrc::Type, TagHost::Comp(_)) => word("SELECT c.id, t.name FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE c.id IN (SELECT value FROM json_each(?1))")?,
            // the opening's own type, else the type of the component that fills it
            (TagSrc::Type, TagHost::Opening(_)) => word(
                "SELECT o.id, COALESCE((SELECT t.name FROM elem_type t WHERE t.id=o.etype),
                    (SELECT t.name FROM opening_comp l JOIN comp c ON c.id=l.comp JOIN comp_type t ON t.id=c.ctype WHERE l.opening=o.id))
                 FROM opening o WHERE o.id IN (SELECT value FROM json_each(?1))",
            )?,
            (TagSrc::Type, TagHost::Room(_)) => None,
            (TagSrc::Level, TagHost::Opening(_)) => {
                word("SELECT o.id, l.name FROM opening o JOIN wall w ON w.id=o.wall JOIN level l ON l.id=w.level WHERE o.id IN (SELECT value FROM json_each(?1))")?
            }
            (TagSrc::Level, _) => word(&format!("SELECT e.id, l.name FROM {table} e JOIN level l ON l.id=e.level WHERE e.id IN (SELECT value FROM json_each(?1))"))?,
            (TagSrc::Width, TagHost::Opening(_)) => metres("SELECT id, width FROM opening WHERE id IN (SELECT value FROM json_each(?1))")?,
            (TagSrc::Height, TagHost::Opening(_)) => metres("SELECT id, height FROM opening WHERE id IN (SELECT value FROM json_each(?1))")?,
            (TagSrc::Sill, TagHost::Opening(_)) => metres("SELECT id, sill FROM opening WHERE id IN (SELECT value FROM json_each(?1))")?,
            (TagSrc::Height, TagHost::Room(_)) => metres("SELECT id, height FROM room WHERE id IN (SELECT value FROM json_each(?1))")?,
            (TagSrc::Height, TagHost::Wall(_)) => metres("SELECT id, height FROM wall WHERE id IN (SELECT value FROM json_each(?1))")?,
            (TagSrc::Length, TagHost::Wall(_)) => cx.wall(id)?.map(|w| TagVal::Metres(w.len())),
            (TagSrc::Thickness, TagHost::Wall(_)) => cx.wall(id)?.map(|w| TagVal::Metres(w.total)),
            (TagSrc::Width | TagSrc::Height | TagSrc::Sill | TagSrc::Length | TagSrc::Thickness, _) => None,
            (TagSrc::Param(pid, name), _) => {
                let same = |d: &&ParamDef| d.id == *pid && d.spec.name == *name;
                let d = self.params.iter().find(same);
                let d = d.or_else(|| self.params.iter().find(|d| d.spec.name == *name));
                // renamed since the type was made
                let Some(d) = d.or_else(|| self.params.iter().find(|d| d.id == *pid)) else {
                    return Ok(None);
                };
                let shown = |v: PVal| match (d.spec.ptype, v) {
                    (ParamType::YesNo, PVal::Bool(b)) => TagVal::Text(if b { "+" } else { "\u{2013}" }.into()),
                    (ParamType::Length, v) => v.as_f64().map_or(TagVal::Text(v.text()), TagVal::Metres),
                    (ParamType::Area, v) => v.as_f64().map_or(TagVal::Text(v.text()), TagVal::SquareMetres),
                    (ParamType::Volume, v) => v.as_f64().map_or(TagVal::Text(v.text()), TagVal::CubicMetres),
                    (ParamType::Number, v) => v.as_f64().map_or(TagVal::Text(v.text()), TagVal::Number),
                    (_, v) => TagVal::Text(v.text()),
                };
                self.together((table, id), format!("parameter {}", d.id), |ids| {
                    let vals = crate::params::values_of(&*self.formulas.book(db)?, db, d.id, table, ids)?;
                    Ok(vals.into_iter().map(|(id, v)| (id, shown(v))).collect())
                })?
            }
            (TagSrc::Prop(key), _) => self.together((table, id), format!("property {key}"), |ids| {
                let mut st = db.prepare_cached(
                    "SELECT ref, value FROM prop WHERE kind=?1 AND key=?2 AND ref IN (SELECT value FROM json_each(?3))",
                )?;
                let rows = st.query_map(params![table, key, json!(ids).to_string()], |r| {
                    let v = match r.get::<_, rusqlite::types::Value>(1)? {
                        rusqlite::types::Value::Real(x) => TagVal::Number(x),
                        v => TagVal::Text(super::val_text(v)),
                    };
                    Ok((r.get::<_, i64>(0)?, v))
                })?;
                Ok(rows.collect::<Result<_, _>>()?)
            })?,
        })
    }
}

/// Category of a host, None when it is gone.
pub(super) fn cat_of(db: &Connection, h: TagHost) -> Result<Option<TagCat>, Error> {
    Ok(match h {
        TagHost::Wall(_) => Some(TagCat::Wall),
        TagHost::Room(_) => Some(TagCat::Room),
        TagHost::Comp(_) => Some(TagCat::Comp),
        TagHost::Opening(id) => {
            let k: Option<String> = db.prepare_cached("SELECT kind FROM opening WHERE id=?1")?.query_row([id], |r| r.get(0)).optional()?;
            k.map(|k| if k == "door" { TagCat::Door } else { TagCat::Window })
        }
    })
}

/// The type a new tag of `h` takes.
pub(super) fn default_for(db: &Connection, h: TagHost) -> Result<Option<i64>, Error> {
    let Some(c) = cat_of(db, h)? else { return Ok(None) };
    Ok(db
        .prepare_cached("SELECT id FROM tag_type WHERE cat=?1 AND dflt<>0 ORDER BY id LIMIT 1")?
        .query_row([c.key()], |r| r.get(0))
        .optional()?)
}

fn check(db: &Connection, t: &TagType) -> Result<(), Error> {
    let bad = |m: &str| Err(Error::Invalid(m.into()));
    if t.name.trim().is_empty() {
        return bad("a tag type needs a name");
    }
    if t.rows.iter().all(Vec::is_empty) {
        return bad("a tag type needs at least one parameter");
    }
    if t.rows.len() > MOST_ROWS || t.rows.iter().any(|r| r.len() > MOST_PARTS) {
        return bad("a tag type has too many parameters");
    }
    if t.rows.iter().flatten().any(|p| p.prefix.contains('\n') || p.suffix.contains('\n')) {
        return bad("a prefix or a suffix is one line");
    }
    if let Some(s) = t.text_style {
        if !db.prepare_cached("SELECT 1 FROM anno_text_style WHERE id=?1")?.exists([s])? {
            return bad("no such text style");
        }
    }
    let taken = db.prepare_cached("SELECT 1 FROM tag_type WHERE name=?1 AND id<>?2")?.exists(params![t.name.trim(), t.id])?;
    if taken {
        return Err(Error::Conflict(format!("tag type '{}' already exists", t.name.trim())));
    }
    Ok(())
}

/// Takes the default mark from the other types of the category.
fn sole_default(db: &Connection, t: &TagType, id: i64, mut inv: Inv) -> Result<Inv, Error> {
    if !t.default {
        return Ok(inv);
    }
    let others: Vec<i64> = {
        let mut st = db.prepare_cached("SELECT id FROM tag_type WHERE cat=?1 AND dflt<>0 AND id<>?2")?;
        let v = st.query_map(params![t.cat.key(), id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        v
    };
    for o in others {
        inv = inv.restore(db, "tag_type", "id", o)?;
        db.execute("UPDATE tag_type SET dflt=0 WHERE id=?1", [o])?;
    }
    Ok(inv)
}

impl Model {
    pub fn tag_types(&self) -> Result<Vec<TagType>, Error> {
        self.read_cached("tag_types", 0, 0, || Ok(all(&self.db)?.into_values().collect()))
    }

    /// Ids of the tags of category `cat`, in every view.
    pub fn tags_of(&self, cat: TagCat) -> Result<Vec<i64>, Error> {
        let mut out = vec![];
        for (id, s) in super::tag_rows(&self.db, None)? {
            if cat_of(&self.db, s.host)? == Some(cat) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// How many tags have type `id`, in every view.
    pub fn tag_type_usage(&self, id: i64) -> Result<usize, Error> {
        // the window of tag types asks on every frame, and the count walks every tag
        self.read_cached("tag_type_usage", id, 0, || {
            if !there(&self.db)? {
                return Ok(0);
            }
            let n: i64 = self.db.query_row("SELECT count(*) FROM dim WHERE annot_type=?1 AND kind='tag'", [id], |r| r.get(0))?;
            Ok(n as usize)
        })
    }

    /// Creates a tag type and gives it to `tags` of its category in the same step.
    pub fn add_tag_type(&mut self, t: &TagType, tags: &[i64]) -> Result<i64, Error> {
        check(&self.db, &TagType { id: 0, ..t.clone() })?;
        self.op("tag_type_add", |db| {
            db.execute(
                "INSERT INTO tag_type(name, cat, text_style, dflt, data) VALUES (?1,?2,?3,?4,?5)",
                params![t.name.trim(), t.cat.key(), t.text_style, t.default, t.data()],
            )?;
            let id = db.last_insert_rowid();
            let inv = Inv::default().delete("tag_type", "id", id);
            let inv = sole_default(db, t, id, inv)?;
            let (_, inv) = give(db, tags, Some((id, t.cat)), inv)?;
            Ok((id, id, inv))
        })
    }

    /// Changes type `t.id`: every tag of the type shows it. The category stays.
    pub fn edit_tag_type(&mut self, t: &TagType) -> Result<(), Error> {
        check(&self.db, t)?;
        let old = all(&self.db)?.remove(&t.id).ok_or_else(|| Error::Invalid(format!("no such tag type {}", t.id)))?;
        if old.cat != t.cat {
            return Err(Error::Invalid("a tag type keeps its category".into()));
        }
        if old == *t {
            return Ok(());
        }
        self.op("tag_type_edit", |db| {
            let inv = Inv::default().restore(db, "tag_type", "id", t.id)?;
            db.execute(
                "UPDATE tag_type SET name=?2, text_style=?3, dflt=?4, data=?5 WHERE id=?1",
                params![t.id, t.name.trim(), t.text_style, t.default, t.data()],
            )?;
            let inv = sole_default(db, t, t.id, inv)?;
            Ok(((), t.id, inv))
        })
    }

    /// Deletes a type; its tags stay and show the built-in text again.
    pub fn delete_tag_type(&mut self, id: i64) -> Result<(), Error> {
        self.op("tag_type_delete", |db| {
            let mut inv = Inv::default().restore(db, "tag_type", "id", id)?;
            if db.execute("DELETE FROM tag_type WHERE id=?1", [id])? == 0 {
                return Err(Error::Invalid(format!("no such tag type {id}")));
            }
            let tags: Vec<i64> = {
                let mut st = db.prepare_cached("SELECT id FROM dim WHERE annot_type=?1")?;
                let v = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
                v
            };
            for t in tags {
                inv = inv.restore(db, "dim", "id", t)?;
                db.execute("UPDATE dim SET annot_type=NULL WHERE id=?1", [t])?;
            }
            Ok(((), id, inv))
        })
    }

    /// Gives `tags` the type `to` (None: the built-in text), one step. Tags of another category
    /// than the type's are left as they are. The count that changed.
    pub fn set_tag_type(&mut self, tags: &[i64], to: Option<i64>) -> Result<usize, Error> {
        let to = match to {
            Some(id) => {
                let t = all(&self.db)?.remove(&id).ok_or_else(|| Error::Invalid(format!("no such tag type {id}")))?;
                Some((id, t.cat))
            }
            None => None,
        };
        if changing(&self.db, tags, to)?.is_empty() {
            return Ok(0);
        }
        self.op("tag_type_set", |db| {
            let (n, inv) = give(db, tags, to, Inv::default())?;
            Ok((n, tags[0], inv))
        })
    }
}

/// The tags among `tags` that type `to` fits and that have another one.
fn changing(db: &Connection, tags: &[i64], to: Option<(i64, TagCat)>) -> Result<Vec<i64>, Error> {
    let asked: BTreeSet<i64> = tags.iter().copied().collect();
    let mut out = vec![];
    if asked.is_empty() || !there(db)? {
        return Ok(out);
    }
    for (id, s) in super::tag_rows(db, None)? {
        if !asked.contains(&id) {
            continue;
        }
        let now: Option<i64> = db.prepare_cached("SELECT annot_type FROM dim WHERE id=?1")?.query_row([id], |r| r.get(0))?;
        let fits = match to {
            Some((_, c)) => cat_of(db, s.host)? == Some(c),
            None => true,
        };
        if fits && now != to.map(|t| t.0) {
            out.push(id);
        }
    }
    Ok(out)
}

fn give(db: &Connection, tags: &[i64], to: Option<(i64, TagCat)>, mut inv: Inv) -> Result<(usize, Inv), Error> {
    let ids = changing(db, tags, to)?;
    for id in &ids {
        inv = inv.restore(db, "dim", "id", *id)?;
        db.execute("UPDATE dim SET annot_type=?2 WHERE id=?1", params![id, to.map(|t| t.0)])?;
    }
    Ok((ids.len(), inv))
}
