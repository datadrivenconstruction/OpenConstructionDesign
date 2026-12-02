// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Work wanted (schema 57): what a person wants done, in their own words, and facts about it, on
//! the project, a zone, a group or type, an element, one of its layers or faces, a saved measure
//! or a place that is not modelled. Words, names and values are open text: no list of work kinds.
//! A subject inherits from its element, its group and type, its zone and the project; the nearest
//! value wins and every answer says where it comes from. Two different values at one step are a
//! conflict, never a pick. Unknown is no row. Measured facts are read when asked, not stored.

use rusqlite::{params, types::Value, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::ops::Inv;
use crate::{Error, Model};

mod doc;
mod resolve;
pub use resolve::{Effective, Found, Known, KnownLayer};

const DDL: &str = "\
CREATE TABLE IF NOT EXISTS scope_intent(id INTEGER PRIMARY KEY, uid TEXT NOT NULL UNIQUE, text TEXT NOT NULL,
    lang TEXT NOT NULL, author TEXT NOT NULL, created INTEGER NOT NULL, edited INTEGER NOT NULL, done INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS scope_on(intent INTEGER NOT NULL, kind TEXT NOT NULL, ref INTEGER NOT NULL,
    part TEXT NOT NULL, mode INTEGER NOT NULL, PRIMARY KEY(intent, kind, ref, part));
CREATE INDEX IF NOT EXISTS scope_on_subject ON scope_on(kind, ref);
CREATE TABLE IF NOT EXISTS scope_fact(id INTEGER PRIMARY KEY, uid TEXT NOT NULL UNIQUE, kind TEXT NOT NULL,
    ref INTEGER NOT NULL, part TEXT NOT NULL, moment TEXT NOT NULL, name TEXT NOT NULL, value TEXT NOT NULL,
    lo REAL, hi REAL, unit TEXT NOT NULL, source TEXT NOT NULL, evidence TEXT NOT NULL,
    confirmed_by TEXT, confirmed_at INTEGER, UNIQUE(kind, ref, part, moment, name));
CREATE TABLE IF NOT EXISTS scope_place(id INTEGER PRIMARY KEY, uid TEXT NOT NULL UNIQUE, label TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS scope_type_uid(kind TEXT NOT NULL, ref INTEGER NOT NULL, uid TEXT NOT NULL UNIQUE,
    PRIMARY KEY(kind, ref));";

pub const PROJECT: &str = "project";
pub const ZONE: &str = "zone";
pub const GROUP: &str = "group_inst";
pub const PLACE: &str = "place";
pub const MEASURE: &str = "measure";
/// Type tables that can carry work and have a lasting id.
pub const TYPES: [&str; 5] = ["wall_type", "slab_type", "member_type", "comp_type", "elem_type"];

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    Ok(())
}

/// What work or a fact is attached to. `part` is empty, `layer:<position>` or `face:<name>`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Subject {
    pub kind: String,
    pub id: i64,
    pub part: String,
}

impl Subject {
    pub fn new(kind: &str, id: i64) -> Subject {
        Subject { kind: kind.into(), id, part: String::new() }
    }

    pub fn project() -> Subject {
        Subject::new(PROJECT, 0)
    }

    pub fn part(kind: &str, id: i64, part: &str) -> Subject {
        Subject { part: part.into(), ..Subject::new(kind, id) }
    }

    pub fn is_project(&self) -> bool {
        self.kind == PROJECT
    }
}

/// Where a fact comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FactSource {
    Entered,
    Drawn,
    Assumed,
    Extracted,
    Document,
}

impl FactSource {
    pub const ALL: [FactSource; 5] = [
        FactSource::Entered,
        FactSource::Drawn,
        FactSource::Assumed,
        FactSource::Extracted,
        FactSource::Document,
    ];

    pub fn key(self) -> &'static str {
        match self {
            FactSource::Entered => "entered",
            FactSource::Drawn => "drawn",
            FactSource::Assumed => "assumed",
            FactSource::Extracted => "extracted",
            FactSource::Document => "document",
        }
    }

    /// "measured" is not one: measured facts are read from the model, never stored.
    pub fn parse(s: &str) -> Option<FactSource> {
        FactSource::ALL.into_iter().find(|x| x.key() == s)
    }

    /// Does not count until a person confirms it.
    pub fn needs_confirm(self) -> bool {
        matches!(self, FactSource::Assumed | FactSource::Extracted)
    }
}

/// When a fact holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Moment {
    #[default]
    Always,
    Before,
    After,
}

impl Moment {
    pub const ALL: [Moment; 3] = [Moment::Always, Moment::Before, Moment::After];

    pub fn key(self) -> &'static str {
        match self {
            Moment::Always => "",
            Moment::Before => "before",
            Moment::After => "after",
        }
    }

    pub fn parse(s: &str) -> Option<Moment> {
        Moment::ALL.into_iter().find(|x| x.key() == s)
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct IntentSpec {
    /// Empty: a new lasting id is made. A caller that replays a draft passes the one it showed.
    pub uid: String,
    pub text: String,
    /// Language of the text (display language code), or empty.
    pub lang: String,
    pub author: String,
    /// Unix seconds.
    pub at: i64,
    pub on: Vec<Subject>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Intent {
    pub id: i64,
    pub uid: String,
    pub text: String,
    pub lang: String,
    pub author: String,
    pub created: i64,
    pub edited: i64,
    pub done: bool,
    pub on: Vec<Subject>,
    pub except: Vec<Subject>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FactSpec {
    pub uid: String,
    pub subject: Subject,
    pub moment: Moment,
    pub name: String,
    pub value: String,
    /// A range instead of, or beside, the value.
    pub range: Option<(f64, f64)>,
    pub unit: String,
    pub source: FactSource,
    /// The words the fact was taken from (required for `Extracted`).
    pub evidence: String,
}

impl FactSpec {
    pub fn new(subject: Subject, name: &str, value: &str, unit: &str) -> FactSpec {
        FactSpec {
            uid: String::new(),
            subject,
            moment: Moment::Always,
            name: name.into(),
            value: value.into(),
            range: None,
            unit: unit.into(),
            source: FactSource::Entered,
            evidence: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub id: i64,
    pub spec: FactSpec,
    pub confirmed_by: Option<String>,
    pub confirmed_at: Option<i64>,
}

impl Fact {
    /// Assumed and extracted facts count only once a person confirmed them.
    pub fn counts(&self) -> bool {
        !self.spec.source.needs_confirm() || self.confirmed_by.is_some()
    }

    fn says(&self) -> (&str, Option<(f64, f64)>, &str) {
        (&self.spec.value, self.spec.range, &self.spec.unit)
    }
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

fn has_table(db: &Connection, t: &str) -> Result<bool, Error> {
    Ok(db
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")?
        .query_row([t], |_| Ok(()))
        .optional()?
        .is_some())
}

fn row_there(db: &Connection, t: &str, id: i64) -> Result<bool, Error> {
    Ok(has_table(db, t)?
        && db
            .prepare_cached(&format!("SELECT 1 FROM \"{t}\" WHERE rowid=?1"))?
            .query_row([id], |_| Ok(()))
            .optional()?
            .is_some())
}

/// The table that holds a subject kind; `None`: not a kind work can be attached to.
fn table_of(kind: &str) -> Option<&'static str> {
    match kind {
        ZONE => Some("zone"),
        GROUP => Some("group_inst"),
        MEASURE => Some("measure"),
        PLACE => Some("scope_place"),
        _ => crate::phases::PHASED
            .iter()
            .chain(TYPES.iter())
            .chain(["mass", "solid", "mesh"].iter())
            .copied()
            .find(|t| *t == kind),
    }
}

fn check_subject(db: &Connection, s: &Subject) -> Result<(), Error> {
    if s.is_project() {
        if s.id != 0 || !s.part.is_empty() {
            return invalid("the project has no id and no parts");
        }
        return Ok(());
    }
    let Some(t) = table_of(&s.kind) else {
        return invalid(format!("work cannot be attached to '{}'", s.kind));
    };
    if !row_there(db, t, s.id)? {
        return invalid(format!("no {} {}", s.kind, s.id));
    }
    if s.part.is_empty() {
        return Ok(());
    }
    if let Some(p) = s.part.strip_prefix("layer:") {
        let there = match (p.parse::<i64>(), resolve::type_of(db, &s.kind, s.id)?) {
            (Ok(pos), Some((tt, tid))) => resolve::layers(db, tt, tid)?.iter().any(|l| l.pos == pos),
            _ => false,
        };
        if !there {
            return invalid(format!("{} {} has no layer {p}", s.kind, s.id));
        }
        return Ok(());
    }
    match s.part.strip_prefix("face:") {
        Some(f) if !f.trim().is_empty() => Ok(()),
        _ => invalid(format!("part '{}': needs layer:N or face:NAME", s.part)),
    }
}

fn new_uid(db: &Connection, given: &str) -> Result<String, Error> {
    if !given.trim().is_empty() {
        return Ok(given.trim().to_string());
    }
    let seed: String = db.query_row("SELECT hex(randomblob(16))", [], |r| r.get(0))?;
    Ok(crate::new_guid(&seed))
}

fn type_uid(db: &Connection, tt: &str, tid: i64) -> Result<Option<String>, Error> {
    if !has_table(db, "scope_type_uid")? {
        return Ok(None);
    }
    Ok(db
        .prepare_cached("SELECT uid FROM scope_type_uid WHERE kind=?1 AND ref=?2")?
        .query_row(params![tt, tid], |r| r.get(0))
        .optional()?)
}

fn subjects_of(db: &Connection, intent: i64, mode: i64) -> Result<Vec<Subject>, Error> {
    let mut st = db.prepare_cached(
        "SELECT kind, ref, part FROM scope_on WHERE intent=?1 AND mode=?2 ORDER BY kind, ref, part",
    )?;
    let v = st
        .query_map(params![intent, mode], |r| {
            Ok(Subject { kind: r.get(0)?, id: r.get(1)?, part: r.get(2)? })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

fn intent(db: &Connection, id: i64) -> Result<Intent, Error> {
    let row = db
        .prepare_cached(
            "SELECT uid, text, lang, author, created, edited, done FROM scope_intent WHERE id=?1",
        )?
        .query_row([id], |r| {
            Ok(Intent {
                id,
                uid: r.get(0)?,
                text: r.get(1)?,
                lang: r.get(2)?,
                author: r.get(3)?,
                created: r.get(4)?,
                edited: r.get(5)?,
                done: r.get::<_, i64>(6)? != 0,
                on: vec![],
                except: vec![],
            })
        })
        .optional()?;
    let Some(mut i) = row else {
        return invalid(format!("no such work {id}"));
    };
    i.on = subjects_of(db, id, 1)?;
    i.except = subjects_of(db, id, -1)?;
    Ok(i)
}

const FACT_COLS: &str = "id, uid, kind, ref, part, moment, name, value, lo, hi, unit, source, \
     evidence, confirmed_by, confirmed_at";

fn fact_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Fact> {
    let (lo, hi): (Option<f64>, Option<f64>) = (r.get(8)?, r.get(9)?);
    let source = FactSource::parse(&r.get::<_, String>(11)?);
    Ok(Fact {
        id: r.get(0)?,
        spec: FactSpec {
            uid: r.get(1)?,
            subject: Subject { kind: r.get(2)?, id: r.get(3)?, part: r.get(4)? },
            moment: Moment::parse(&r.get::<_, String>(5)?).unwrap_or_default(),
            name: r.get(6)?,
            value: r.get(7)?,
            range: lo.zip(hi),
            unit: r.get(10)?,
            // a source of a newer file reads as assumed: it does not count unconfirmed
            source: source.unwrap_or(FactSource::Assumed),
            evidence: r.get(12)?,
        },
        confirmed_by: r.get(13)?,
        confirmed_at: r.get(14)?,
    })
}

fn facts(db: &Connection, cond: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Fact>, Error> {
    let mut st =
        db.prepare_cached(&format!("SELECT {FACT_COLS} FROM scope_fact WHERE {cond} ORDER BY id"))?;
    let v = st.query_map(args, fact_row)?.collect::<Result<_, _>>()?;
    Ok(v)
}

fn check_fact(db: &Connection, f: &FactSpec) -> Result<(), Error> {
    check_subject(db, &f.subject)?;
    if f.name.trim().is_empty() {
        return invalid("a fact needs a name");
    }
    if f.value.trim().is_empty() && f.range.is_none() {
        return invalid("a fact needs a value or a range; leave an unknown out");
    }
    if let Some((a, b)) = f.range {
        if !a.is_finite() || !b.is_finite() || a > b {
            return invalid("a range needs two numbers, the smaller first");
        }
    }
    if f.source == FactSource::Extracted && f.evidence.trim().is_empty() {
        return invalid("a fact taken from text needs the words it was taken from");
    }
    Ok(())
}

/// The words a fact was taken from stand in the text as they are.
pub fn evidence_in(text: &str, evidence: &str) -> bool {
    !evidence.trim().is_empty() && text.contains(evidence)
}

/// Rows of deleted subjects go with them; work left on nothing goes too.
pub(crate) fn prune(db: &Connection) -> Result<Inv, Error> {
    const NO_PLACE: &str = "NOT IN (SELECT intent FROM scope_on WHERE mode=1)";
    let mut inv = Inv::default();
    if !has_table(db, "scope_on")? {
        return Ok(inv);
    }
    let mut dropped = false;
    for t in ["scope_on", "scope_fact", "scope_type_uid"] {
        let kinds: Vec<String> = {
            let mut st =
                db.prepare_cached(&format!("SELECT DISTINCT kind FROM {t} WHERE kind<>'project'"))?;
            let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        for k in kinds {
            let Some(own) = table_of(&k) else { continue };
            if !has_table(db, own)? {
                continue;
            }
            let cond = format!("kind=?1 AND ref NOT IN (SELECT rowid FROM \"{own}\")");
            let args = [Value::Text(k)];
            inv = inv.restore_where(db, t, &cond, &args)?;
            let n = db.execute(
                &format!("DELETE FROM {t} WHERE {cond}"),
                rusqlite::params_from_iter(args.iter()),
            )?;
            dropped |= n > 0 && t == "scope_on";
        }
    }
    if dropped {
        inv = inv.restore_where(db, "scope_on", &format!("intent {NO_PLACE}"), &[])?;
        inv = inv.restore_where(db, "scope_intent", &format!("id {NO_PLACE}"), &[])?;
        db.execute(&format!("DELETE FROM scope_intent WHERE id {NO_PLACE}"), [])?;
        db.execute(&format!("DELETE FROM scope_on WHERE intent {NO_PLACE}"), [])?;
    }
    Ok(inv)
}

impl Model {
    /// Adds work in the person's own words; refused for empty text or a subject that is not there.
    pub fn add_intent(&mut self, s: &IntentSpec) -> Result<i64, Error> {
        if s.text.trim().is_empty() {
            return invalid("write what is wanted");
        }
        if s.on.is_empty() {
            return invalid("choose what the work is for");
        }
        for x in &s.on {
            check_subject(&self.db, x)?;
        }
        self.op("scope_intent_add", |db| {
            let uid = new_uid(db, &s.uid)?;
            db.execute(
                "INSERT INTO scope_intent(uid, text, lang, author, created, edited, done) \
                 VALUES (?1,?2,?3,?4,?5,?5,0)",
                params![uid, s.text.trim(), s.lang, s.author, s.at],
            )?;
            let id = db.last_insert_rowid();
            for x in &s.on {
                db.execute(
                    "INSERT OR REPLACE INTO scope_on(intent, kind, ref, part, mode) VALUES (?1,?2,?3,?4,1)",
                    params![id, x.kind, x.id, x.part],
                )?;
            }
            let inv = Inv::default()
                .delete("scope_on", "intent", id)
                .delete("scope_intent", "id", id);
            Ok((id, id, inv))
        })
    }

    /// New words for existing work; the author and time of the last edit are kept.
    pub fn edit_intent(&mut self, id: i64, text: &str, author: &str, at: i64) -> Result<(), Error> {
        if text.trim().is_empty() {
            return invalid("write what is wanted");
        }
        intent(&self.db, id)?;
        self.op("scope_intent_edit", |db| {
            let inv = Inv::default().restore(db, "scope_intent", "id", id)?;
            db.execute(
                "UPDATE scope_intent SET text=?1, author=?2, edited=?3 WHERE id=?4",
                params![text.trim(), author, at, id],
            )?;
            Ok(((), id, inv))
        })
    }

    pub fn set_intent_done(&mut self, id: i64, done: bool) -> Result<(), Error> {
        intent(&self.db, id)?;
        self.op("scope_intent_edit", |db| {
            let inv = Inv::default().restore(db, "scope_intent", "id", id)?;
            db.execute(
                "UPDATE scope_intent SET done=?1 WHERE id=?2",
                params![i64::from(done), id],
            )?;
            Ok(((), id, inv))
        })
    }

    /// Attaches existing work to more subjects (`wanted`) or switches it off on them. Both
    /// replace what was set on the same subject before.
    pub fn set_intent_on(&mut self, id: i64, on: &[Subject], wanted: bool) -> Result<(), Error> {
        for s in on {
            check_subject(&self.db, s)?;
        }
        self.change_on(id, on, Some(wanted))
    }

    /// Takes away what was set on these subjects: switched-off work is inherited again. The last
    /// place of some work cannot be taken away (delete the work instead).
    pub fn clear_intent_on(&mut self, id: i64, on: &[Subject]) -> Result<(), Error> {
        self.change_on(id, on, None)
    }

    fn change_on(&mut self, id: i64, on: &[Subject], wanted: Option<bool>) -> Result<(), Error> {
        intent(&self.db, id)?;
        self.op("scope_intent_edit", |db| {
            let inv = Inv::default()
                .delete("scope_on", "intent", id)
                .restore(db, "scope_on", "intent", id)?;
            for s in on {
                db.execute(
                    "DELETE FROM scope_on WHERE intent=?1 AND kind=?2 AND ref=?3 AND part=?4",
                    params![id, s.kind, s.id, s.part],
                )?;
                if let Some(w) = wanted {
                    db.execute(
                        "INSERT INTO scope_on(intent, kind, ref, part, mode) VALUES (?1,?2,?3,?4,?5)",
                        params![id, s.kind, s.id, s.part, if w { 1 } else { -1 }],
                    )?;
                }
            }
            if subjects_of(db, id, 1)?.is_empty() {
                return invalid("this is the only place of the work: delete the work instead");
            }
            Ok(((), id, inv))
        })
    }

    pub fn delete_intent(&mut self, id: i64) -> Result<(), Error> {
        intent(&self.db, id)?;
        self.op("scope_intent_delete", |db| {
            let inv = Inv::default()
                .restore(db, "scope_intent", "id", id)?
                .restore(db, "scope_on", "intent", id)?;
            db.execute("DELETE FROM scope_on WHERE intent=?1", [id])?;
            db.execute("DELETE FROM scope_intent WHERE id=?1", [id])?;
            Ok(((), id, inv))
        })
    }

    pub fn intent(&self, id: i64) -> Result<Intent, Error> {
        intent(&self.db, id)
    }

    /// All work, oldest first.
    pub fn intents(&self) -> Result<Vec<Intent>, Error> {
        if !has_table(&self.db, "scope_intent")? {
            return Ok(vec![]);
        }
        let ids: Vec<i64> = {
            let mut st = self.db.prepare_cached("SELECT id FROM scope_intent ORDER BY id")?;
            let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        ids.into_iter().map(|i| intent(&self.db, i)).collect()
    }

    /// Sets one fact (same subject, moment and name: replaced). A changed fact loses its
    /// confirmation; only [`Model::confirm_fact`] gives one.
    pub fn set_fact(&mut self, f: &FactSpec) -> Result<i64, Error> {
        check_fact(&self.db, f)?;
        self.op("scope_fact", |db| {
            let s = &f.subject;
            let old: Option<(i64, String)> = db
                .query_row(
                    "SELECT id, uid FROM scope_fact \
                     WHERE kind=?1 AND ref=?2 AND part=?3 AND moment=?4 AND name=?5",
                    params![s.kind, s.id, s.part, f.moment.key(), f.name.trim()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let inv = match &old {
                Some((id, _)) => Inv::default().restore(db, "scope_fact", "id", *id)?,
                None => Inv::default(),
            };
            let uid = match &old {
                Some((_, u)) => u.clone(),
                None => new_uid(db, &f.uid)?,
            };
            db.execute(
                "INSERT OR REPLACE INTO scope_fact(id, uid, kind, ref, part, moment, name, value, lo, hi, \
                 unit, source, evidence, confirmed_by, confirmed_at) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,NULL,NULL)",
                params![
                    old.as_ref().map(|o| o.0),
                    uid,
                    s.kind,
                    s.id,
                    s.part,
                    f.moment.key(),
                    f.name.trim(),
                    f.value.trim(),
                    f.range.map(|r| r.0),
                    f.range.map(|r| r.1),
                    f.unit.trim(),
                    f.source.key(),
                    f.evidence
                ],
            )?;
            let id = db.last_insert_rowid();
            let inv = if old.is_some() { inv } else { inv.delete("scope_fact", "id", id) };
            Ok((id, id, inv))
        })
    }

    /// A person stands behind the fact.
    pub fn confirm_fact(&mut self, id: i64, by: &str, at: i64) -> Result<(), Error> {
        if by.trim().is_empty() {
            return invalid("a confirmation needs the person's name");
        }
        self.op("scope_fact", |db| {
            let inv = Inv::default().restore(db, "scope_fact", "id", id)?;
            if db.execute(
                "UPDATE scope_fact SET confirmed_by=?1, confirmed_at=?2 WHERE id=?3",
                params![by.trim(), at, id],
            )? == 0
            {
                return invalid(format!("no such fact {id}"));
            }
            Ok(((), id, inv))
        })
    }

    /// Removes a fact; an inherited value, if there is one, holds again.
    pub fn delete_fact(&mut self, id: i64) -> Result<(), Error> {
        self.op("scope_fact", |db| {
            let inv = Inv::default().restore(db, "scope_fact", "id", id)?;
            if db.execute("DELETE FROM scope_fact WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such fact {id}"));
            }
            Ok(((), id, inv))
        })
    }

    pub fn facts(&self) -> Result<Vec<Fact>, Error> {
        if !has_table(&self.db, "scope_fact")? {
            return Ok(vec![]);
        }
        facts(&self.db, "1", &[])
    }

    pub fn add_place(&mut self, label: &str) -> Result<i64, Error> {
        if label.trim().is_empty() {
            return invalid("a place needs a name");
        }
        self.op("scope_place_add", |db| {
            let uid = new_uid(db, "")?;
            db.execute(
                "INSERT INTO scope_place(uid, label) VALUES (?1,?2)",
                params![uid, label.trim()],
            )?;
            let id = db.last_insert_rowid();
            Ok((id, id, Inv::default().delete("scope_place", "id", id)))
        })
    }

    /// Deletes a place with the work and facts on it.
    pub fn delete_place(&mut self, id: i64) -> Result<(), Error> {
        self.op("scope_place_delete", |db| {
            let inv = Inv::default().restore(db, "scope_place", "id", id)?;
            if db.execute("DELETE FROM scope_place WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such place {id}"));
            }
            Ok(((), id, inv))
        })
    }

    /// Places that are not modelled: (id, lasting id, label).
    pub fn places(&self) -> Result<Vec<(i64, String, String)>, Error> {
        if !has_table(&self.db, "scope_place")? {
            return Ok(vec![]);
        }
        let mut st = self.db.prepare_cached("SELECT id, uid, label FROM scope_place ORDER BY id")?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// The lasting id of a type: kept when the type is renamed or its layers change.
    pub fn type_uid(&self, table: &str, id: i64) -> Result<Option<String>, Error> {
        type_uid(&self.db, table, id)
    }

    /// Same, made and stored (one undo step) when the type has none yet.
    pub fn ensure_type_uid(&mut self, table: &str, id: i64) -> Result<String, Error> {
        if !TYPES.contains(&table) || !row_there(&self.db, table, id)? {
            return invalid(format!("no type {table} {id}"));
        }
        if let Some(u) = type_uid(&self.db, table, id)? {
            return Ok(u);
        }
        self.op("scope_type_uid", |db| {
            let uid = new_uid(db, "")?;
            db.execute(
                "INSERT INTO scope_type_uid(kind, ref, uid) VALUES (?1,?2,?3)",
                params![table, id, uid],
            )?;
            let inv = Inv::default().sql(
                "DELETE FROM scope_type_uid WHERE kind=?1 AND ref=?2",
                vec![Value::Text(table.into()), Value::Integer(id)],
            );
            Ok((uid, id, inv))
        })
    }

    /// How a type is built; `None` for a type without layers.
    pub fn build_hash(&self, table: &str, id: i64) -> Result<Option<String>, Error> {
        Ok(hash_of(&resolve::layers(&self.db, table, id)?))
    }
}

/// SHA-256 over the layers in order (function, material, thickness to a micrometre): equal for
/// two types built the same way, whatever their names.
fn hash_of(l: &[KnownLayer]) -> Option<String> {
    if l.is_empty() {
        return None;
    }
    let mut h = Sha256::new();
    for x in l {
        let t = ((x.thickness * 1e6).round() as i64).to_string();
        for part in [x.function.unwrap_or(""), x.material.as_str(), t.as_str()] {
            h.update((part.len() as u64).to_le_bytes());
            h.update(part.as_bytes());
        }
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
#[path = "scope_tests.rs"]
mod tests;
