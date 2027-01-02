// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A project whose stored figures another version computed: opening computes nothing. The first
//! full recompute, asked for or made by an edit, keeps the old figures in its undo step and
//! says what it changed.

use std::collections::BTreeMap;

use rusqlite::{types::Value, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Model, WorkerCopy};

/// In the undo commands of the step that replaced old figures: undoing it computes nothing.
const MARK: &str = "DELETE FROM wall_qty WHERE 'old figures'=0";

/// Journal kind of [`Model::recalculate`].
pub(crate) const RECALC_KIND: &str = "recalculate";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum QtyMeasure {
    Area,
    Volume,
    Length,
    Surface,
    Perimeter,
    Count,
    Doors,
}

/// One quantity of one element that is not what the file had.
#[derive(Clone, Debug, PartialEq)]
pub struct QtyChange {
    pub kind: String,
    pub id: i64,
    pub measure: QtyMeasure,
    pub old: f64,
    pub new: f64,
}

/// One quantity summed over all elements of a kind, before and after.
#[derive(Clone, Debug, PartialEq)]
pub struct QtyTotal {
    pub kind: String,
    pub measure: QtyMeasure,
    pub old: f64,
    pub new: f64,
}

/// What the recompute that replaced old figures changed. Every difference, however small: what is
/// worth naming depends on the units and decimals shown.
#[derive(Clone, Debug, Default)]
pub struct Refigured {
    pub changes: Vec<QtyChange>,
    pub totals: Vec<QtyTotal>,
    /// Authored elements (table, row) it moved.
    pub moved: Vec<(String, i64)>,
}

use QtyMeasure::{Area, Count, Doors, Length, Perimeter, Surface, Volume};

/// (table, query of kind, id and the values, what the values are). A layered element has one row
/// per layer: volumes add up, the face of the element does not.
const QUERIES: &[(&str, &str, &[QtyMeasure])] = &[
    ("wall_qty", "SELECT 'wall', wall, SUM(plan_area), SUM(volume) FROM wall_qty GROUP BY wall", &[Area, Volume]),
    ("room_qty", "SELECT 'room', room, area, perimeter, volume FROM room_qty", &[Area, Perimeter, Volume]),
    ("slab_qty", "SELECT 'slab', slab, MAX(area), SUM(volume) FROM slab_qty GROUP BY slab", &[Area, Volume]),
    ("roof_qty", "SELECT 'roof', roof, MAX(area), SUM(volume) FROM roof_qty GROUP BY roof", &[Area, Volume]),
    ("ceiling_qty", "SELECT 'ceiling', ceiling, MAX(area), SUM(volume) FROM ceiling_qty GROUP BY ceiling", &[Area, Volume]),
    ("member_qty", "SELECT kind, ref, length, volume, surface FROM member_qty", &[Length, Volume, Surface]),
    ("struct_qty", "SELECT kind, ref, SUM(length), SUM(volume), SUM(area) FROM struct_qty GROUP BY kind, ref", &[Length, Volume, Area]),
    ("stair_qty", "SELECT 'stair', stair, volume, risers, treads FROM stair_qty", &[Volume, Count, Count]),
    ("railing_qty", "SELECT 'railing', railing, length, volume, posts, balusters FROM railing_qty", &[Length, Volume, Count, Count]),
    ("comp_qty", "SELECT 'comp', comp, volume, surface FROM comp_qty", &[Volume, Surface]),
    ("solid_qty", "SELECT 'solid', solid, net_volume, area FROM solid_qty", &[Volume, Area]),
    ("mass_qty", "SELECT 'mass', mass, SUM(area) FROM mass_qty GROUP BY mass", &[Area]),
];

/// Authored tables a recompute writes: walls follow their tops, supports follow their hosts.
const FOLLOWERS: &[&str] = &["wall", "iso_footing", "brace", "truss", "beam_system"];

type Totals = BTreeMap<(usize, String, i64, QtyMeasure, usize), f64>;
type Rows = BTreeMap<(&'static str, i64), Vec<Value>>;

fn totals(db: &Connection) -> Result<Totals, Error> {
    let mut out = Totals::new();
    for (q, (_, sql, measures)) in QUERIES.iter().enumerate() {
        let mut st = db.prepare(sql)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let (kind, id): (String, i64) = (r.get(0)?, r.get(1)?);
            for (i, m) in measures.iter().enumerate() {
                let v = r.get::<_, Option<f64>>(i + 2)?.unwrap_or(0.0);
                out.insert((q, kind.clone(), id, *m, i), v);
            }
        }
    }
    Ok(out)
}

fn followers(db: &Connection) -> Result<Rows, Error> {
    let mut out = Rows::new();
    for t in FOLLOWERS {
        let mut st = db.prepare(&format!("SELECT rowid, * FROM {t}"))?;
        let n = st.column_count();
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            out.insert((*t, r.get(0)?), (1..n).map(|i| r.get(i)).collect::<Result<_, _>>()?);
        }
    }
    Ok(out)
}

/// Under this a difference is rounding of the computation.
const NOISE: f64 = 1e-6;

fn differ(a: f64, b: f64) -> bool {
    (a - b).abs() > NOISE.max(1e-9 * a.abs().max(b.abs()))
}

fn sums(old: &Totals, new: &Totals) -> Vec<QtyTotal> {
    let mut all: BTreeMap<(usize, &str, QtyMeasure, usize), [f64; 2]> = BTreeMap::new();
    for (side, t) in [old, new].into_iter().enumerate() {
        for (k, v) in t {
            all.entry((k.0, k.1.as_str(), k.3, k.4)).or_default()[side] += v;
        }
    }
    all.into_iter()
        .filter(|(_, [a, b])| differ(*a, *b))
        .map(|(k, [old, new])| QtyTotal { kind: k.1.to_string(), measure: k.2, old, new })
        .collect()
}

fn changes(old: &Totals, new: &Totals) -> Vec<QtyChange> {
    let keys: std::collections::BTreeSet<_> = old.keys().chain(new.keys()).collect();
    let mut out: Vec<QtyChange> = keys
        .into_iter()
        .filter_map(|k| {
            let (a, b) = (old.get(k).copied().unwrap_or(0.0), new.get(k).copied().unwrap_or(0.0));
            let change = QtyChange { kind: k.1.clone(), id: k.2, measure: k.3, old: a, new: b };
            differ(a, b).then_some(change)
        })
        .collect();
    out.sort_by(|a, b| (b.new - b.old).abs().total_cmp(&(a.new - a.old).abs()));
    out
}

/// The figures and followers as they are before a recompute, for the list of what it changed.
pub(crate) struct Before {
    totals: Totals,
    /// Of curtain walls in a file older than their present rule, whose figures no table holds.
    curtains: Vec<crate::curtain::Recounted>,
    followers: Rows,
}

pub(crate) fn before(db: &Connection) -> Result<Before, Error> {
    let curtains = if older(db, CURTAIN_RULE)? { crate::curtain::recounted(db)? } else { vec![] };
    Ok(Before { totals: totals(db)?, curtains, followers: followers(db)? })
}

/// The version that counts curtain walls anew at the ends of their grid.
const CURTAIN_RULE: [u32; 3] = [2, 1, 5];

/// Whether curtain walls of the file show other figures than the version that saved it did.
pub(crate) fn curtains_changed(db: &Connection) -> Result<bool, Error> {
    Ok(older(db, CURTAIN_RULE)?
        && crate::curtain::recounted(db)?.iter().any(|c| c.old.iter().zip(&c.new).any(|(a, b)| differ(*a, *b))))
}

pub(crate) fn after(db: &Connection, b: Before) -> Result<Refigured, Error> {
    let now = followers(db)?;
    let moved = b
        .followers
        .iter()
        .filter(|(k, v)| now.get(k).is_some_and(|n| n != *v))
        .map(|((t, id), _)| (t.to_string(), *id))
        .collect();
    let (mut old, mut new) = (b.totals, totals(db)?);
    for c in b.curtains {
        for (i, m) in [Area, Length, Count, Doors].into_iter().enumerate() {
            let key = (QUERIES.len(), "curtain_wall".to_string(), c.id, m, i);
            old.insert(key.clone(), c.old[i]);
            new.insert(key, c.new[i]);
        }
    }
    Ok(Refigured { changes: changes(&old, &new), totals: sums(&old, &new), moved })
}

/// Every table of the model by rowid: (name, columns, rows).
pub(crate) type Tables = Vec<(String, Vec<String>, BTreeMap<i64, Vec<Value>>)>;

/// The model as the file has it, taken before the step that replaces old figures.
pub(crate) fn tables(db: &Connection) -> Result<Tables, Error> {
    let names: Vec<String> = db
        .prepare("SELECT name FROM main.sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY rowid")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = Tables::new();
    for t in names.into_iter().filter(|t| !crate::regen::unread(t)) {
        // of the tables without rowid only the derived ones are written by a recompute
        let (mut st, key) = match db.prepare(&format!("SELECT rowid, * FROM \"{t}\"")) {
            Ok(st) => (st, 1),
            Err(_) if derived(&t) => (db.prepare(&format!("SELECT * FROM \"{t}\""))?, 0),
            Err(_) => continue,
        };
        let cols: Vec<String> = st.column_names().skip(key).map(|c| c.to_string()).collect();
        let n = cols.len();
        let mut rows = BTreeMap::new();
        let mut q = st.query([])?;
        while let Some(r) = q.next()? {
            let id: i64 = if key == 1 { r.get(0)? } else { rows.len() as i64 };
            rows.insert(id, (key..key + n).map(|i| r.get(i)).collect::<Result<Vec<Value>, _>>()?);
        }
        out.push((t, cols, rows));
    }
    Ok(out)
}

/// Regeneration gives the rows of these new rowids each time, so they are not matched by rowid.
/// (The spline tables are listed as derived too, but hold what the user drew.)
fn derived(t: &str) -> bool {
    crate::regen::DERIVED.contains(&t) && !t.starts_with("wall_spline")
}

/// The only steps whose undo computes nothing on old figures: notes, names, records. Any other
/// kind, a new one included, recomputes and lists what changed.
pub(crate) const KEEPS: &[&str] = &[
    "calc_lock", "calc_settings", "datum_extent", "draw_arc", "draw_block", "draw_delete",
    "draw_import_dxf", "draw_import_pdf", "draw_insert", "draw_layer", "draw_layer_color",
    "draw_lines", "draw_mtext", "draw_polyline", "draw_style", "draw_text", "phase_rename",
    "prop_set", "sheet_issue_revision", "sheet_schedule_key", "sheet_schedule_split", "sheet_viewport_detail",
    "view_def_add", "view_def_delete", "view_def_update",
];

const HELD: &str = "'held after'=";

/// `inv` of the recompute of held steps: the steps above number `seq` computed nothing.
pub(crate) fn held_note(inv: Inv, seq: i64) -> Inv {
    inv.sql(&format!("DELETE FROM wall_qty WHERE {HELD}{seq}"), vec![])
}

pub(crate) fn held_after(undo: &str) -> Option<i64> {
    let rest = &undo[undo.find(HELD)? + HELD.len()..];
    rest[..rest.find(|c: char| !c.is_ascii_digit())?].parse().ok()
}

/// Commands that make the model `was` again. They run after the step's own undo commands, so
/// each holds also where those already did its work. A derived table is emptied and filled
/// whole: later steps, undone before this one, have moved its rows.
pub(crate) fn back_to(db: &Connection, was: &Tables) -> Result<Inv, Error> {
    let now = tables(db)?;
    let rows_now = |t: &str| now.iter().find(|x| x.0 == t).map(|x| &x.2);
    let mut undo = Inv::default().sql(MARK, vec![]);
    for (t, ..) in now.iter().rev().filter(|x| derived(&x.0)) {
        undo = undo.sql(&format!("DELETE FROM \"{t}\""), vec![]);
    }
    for (t, _, rows) in was.iter().rev().filter(|x| !derived(&x.0)) {
        for id in rows_now(t).into_iter().flat_map(|n| n.keys()).filter(|id| !rows.contains_key(id)) {
            undo = undo.sql(&format!("DELETE FROM \"{t}\" WHERE rowid=?1"), vec![Value::Integer(*id)]);
        }
    }
    for (t, cols, rows) in was {
        let names: Vec<String> = cols.iter().map(|c| format!("\"{c}\"")).collect();
        let rowid = db.prepare(&format!("SELECT rowid FROM \"{t}\"")).is_ok();
        if derived(t) {
            undo = fill(undo, t, names, rowid, rows);
            continue;
        }
        for (id, row) in rows {
            let old = rows_now(t).and_then(|n| n.get(id));
            if old == Some(row) {
                continue;
            }
            let mut names = names.clone();
            let mut args: Vec<Value> = row.clone();
            if rowid {
                names.insert(0, "rowid".into());
                args.insert(0, Value::Integer(*id));
            }
            let marks: Vec<String> = (1..=args.len()).map(|i| format!("?{i}")).collect();
            let insert = |verb: &str| {
                format!("{verb} INTO \"{t}\"({}) VALUES ({})", names.join(","), marks.join(","))
            };
            if old.is_none() {
                undo = undo.sql(&insert("INSERT OR IGNORE"), args.clone());
            }
            let set: Vec<String> = cols.iter().enumerate().map(|(i, c)| format!("\"{c}\"=?{}", i + 2)).collect();
            undo = undo.sql(&format!("UPDATE \"{t}\" SET {} WHERE rowid=?1", set.join(",")), args);
        }
    }
    Ok(undo)
}

/// Rows of one statement; SQLite takes 32766 values.
const ROWS: usize = 500;

/// Inserts the rows of an emptied table, many to a statement: a statement per row made the SQL
/// text the larger part of the undo step, and of the file.
fn fill(mut undo: Inv, t: &str, mut names: Vec<String>, rowid: bool, rows: &BTreeMap<i64, Vec<Value>>) -> Inv {
    if rowid {
        names.insert(0, "rowid".into());
    }
    let one = format!("({})", vec!["?"; names.len()].join(","));
    let mut left = rows.iter().peekable();
    while left.peek().is_some() {
        let (mut args, mut n) = (vec![], 0);
        for (id, row) in left.by_ref().take(ROWS.min(30_000 / names.len().max(1))) {
            if rowid {
                args.push(Value::Integer(*id));
            }
            args.extend(row.iter().cloned());
            n += 1;
        }
        let sql = format!("INSERT INTO \"{t}\"({}) VALUES {}", names.join(","), vec![one.as_str(); n].join(","));
        undo = undo.sql(&sql, args);
    }
    undo
}

pub(crate) fn replaced_old(undo: &str) -> bool {
    undo.contains("'old figures'=0")
}

/// Whether the file has stored figures at all.
pub(crate) fn has_figures(db: &Connection) -> Result<bool, Error> {
    for (t, ..) in QUERIES {
        if db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {t})"), [], |r| r.get(0))? {
            return Ok(true);
        }
    }
    curtains_changed(db)
}

/// The version that takes rolled steel sections from their tables.
const ROLLED_RULE: [u32; 3] = [2, 1, 6];

/// The stored quantities of columns, beams, braces, trusses and beam systems.
const MEMBER_ROWS: [(&str, &str); 2] = [
    ("member_qty", "SELECT * FROM member_qty ORDER BY kind, ref"),
    ("struct_qty", "SELECT * FROM struct_qty WHERE kind IN ('brace','truss','beam_system') ORDER BY kind, ref, part"),
];

fn rows(db: &Connection, sql: &str) -> Result<Vec<Vec<Value>>, Error> {
    let mut st = db.prepare(sql)?;
    let n = st.column_count();
    let out = st.query_map([], |r| (0..n).map(|i| r.get(i)).collect())?.collect::<Result<_, _>>()?;
    Ok(out)
}

fn same(a: &[Vec<Value>], b: &[Vec<Value>]) -> bool {
    let value = |a: &Value, b: &Value| match (a, b) {
        (Value::Real(a), Value::Real(b)) => !differ(*a, *b),
        _ => a == b,
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.iter().zip(b).all(|(a, b)| value(a, b)))
}

/// What became of the member weights of a file of an older version.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Weighed {
    NotNeeded,
    Shown,
    Kept,
}

/// A copy of the model on which a worker counts the members anew.
pub struct Weighing(WorkerCopy);

/// The member quantities as this version counts them.
pub struct Weights(Vec<Vec<Vec<Value>>>);

impl Weighing {
    pub fn run(self) -> Result<Weights, Error> {
        let mut m = self.0.open()?;
        m.set_stop(Some(std::sync::Arc::new(ddc_geom::cancel::requested)));
        m.recalculate()?;
        MEMBER_ROWS.iter().map(|(_, sql)| rows(&m.db, sql)).collect::<Result<_, _>>().map(Weights)
    }
}

impl Model {
    /// A file of an older version keeps its other figures, but its rolled steel members are
    /// counted anew, so that schedules, estimate and IFC agree. True until that is settled.
    pub fn weights_due(&mut self) -> bool {
        if self.weighed.is_some() || !self.regen.stale {
            return false;
        }
        let due = older(&self.db, ROLLED_RULE).unwrap_or(false)
            && !self.db.is_readonly(rusqlite::MAIN_DB).unwrap_or(true)
            // a view-only window: nothing may be written, not even this
            && !self.query_only()
            && self.member_types().is_ok_and(|all| {
                all.iter().any(|t| ddc_geom::steel::rolled::fillet_factor(&t.2) != 1.0)
            });
        if !due {
            self.weighed = Some(Weighed::NotNeeded);
        }
        due
    }

    pub fn weighing(&self) -> Result<Weighing, Error> {
        Ok(Weighing(self.worker_copy()?))
    }

    /// Stores the new member quantities, outside the history: it is how this version reads the
    /// file, not an edit. `true` if a figure changed.
    pub fn take_weights(&mut self, new: Weights) -> Result<bool, Error> {
        if !self.regen.stale {
            return Ok(false);
        }
        let tx = self.db.unchecked_transaction()?;
        let mut wrote = false;
        for ((table, sql), new) in MEMBER_ROWS.iter().zip(&new.0) {
            if same(&rows(&tx, sql)?, new) {
                continue;
            }
            tx.execute(&sql.replacen("SELECT *", "DELETE", 1).split(" ORDER BY").next().unwrap_or_default(), [])?;
            for row in new {
                let marks = vec!["?"; row.len()].join(",");
                tx.execute(&format!("INSERT INTO {table} VALUES ({marks})"), rusqlite::params_from_iter(row))?;
            }
            wrote = true;
        }
        tx.commit()?;
        self.weighed = Some(Weighed::Shown);
        Ok(wrote)
    }

    /// The count was cancelled or failed: the figures of the older version stay.
    pub fn keep_weights(&mut self) {
        self.weighed = Some(Weighed::Kept);
    }

    /// [`Self::weights_due`] to [`Self::take_weights`] in one go, for callers without a window.
    pub fn weigh_anew(&mut self) -> Result<bool, Error> {
        if !self.weights_due() {
            return Ok(false);
        }
        let new = self.weighing()?.run()?;
        self.take_weights(new)
    }

    /// While [`Self::old_figures`]: steel members show the new weights.
    pub fn weights_refigured(&self) -> bool {
        self.old_figures() && self.weighed == Some(Weighed::Shown)
    }

    /// While [`Self::old_figures`]: the new weights were not counted.
    pub fn weights_kept(&self) -> bool {
        self.old_figures() && self.weighed == Some(Weighed::Kept)
    }
}

/// Meta key: who computed the figures of a file that was saved again without a recompute.
const ORIGIN_KEY: &str = "pref:figures_from";

/// Before the writer stamp is renewed: a file with curtain walls whose figures are still old keeps
/// the name of their version, and loses it once they are recomputed. `true` if it wrote.
pub(crate) fn keep_origin(db: &Connection) -> Result<bool, Error> {
    if crate::regen::is_sealed(db).unwrap_or(false) {
        return Ok(db.execute("DELETE FROM meta WHERE key=?1", [ORIGIN_KEY])? > 0);
    }
    let who = text(db, crate::finite::WRITER_KEY)?.unwrap_or_default();
    // only figures with a rule of their own need to know who computed them
    let ruled = "SELECT EXISTS(SELECT 1 FROM curtain_wall) OR EXISTS(SELECT 1 FROM member_type)";
    if !db.query_row(ruled, [], |r| r.get(0)).unwrap_or(false) || who == crate::finite::writer() {
        return Ok(false);
    }
    let sql = "INSERT INTO meta(rowid, key, value) VALUES(-3, ?1, ?2) ON CONFLICT(key) DO NOTHING";
    Ok(db.execute(sql, [ORIGIN_KEY, who.as_str()])? > 0)
}

/// Whether a later version than this one saved the file.
pub(crate) fn newer(db: &Connection) -> Result<bool, Error> {
    Ok(saved_by(text(db, crate::finite::WRITER_KEY)?).is_some_and(|v| v > ver(env!("CARGO_PKG_VERSION"))))
}

/// Whether a version before `rule` computed the figures (2.1.0 and older left no name).
fn older(db: &Connection, rule: [u32; 3]) -> Result<bool, Error> {
    let who = match text(db, ORIGIN_KEY)? {
        Some(who) => Some(who),
        None => text(db, crate::finite::WRITER_KEY)?,
    };
    Ok(saved_by(who).is_none_or(|v| v < rule.to_vec()))
}

fn ver(s: &str) -> Vec<u32> {
    s.split(['.', '-', '+']).take(3).filter_map(|p| p.parse().ok()).collect()
}

fn text(db: &Connection, key: &str) -> Result<Option<String>, Error> {
    Ok(db.query_row("SELECT CAST(value AS TEXT) FROM meta WHERE key=?1", [key], |r| r.get(0)).optional()?)
}

fn saved_by(who: Option<String>) -> Option<Vec<u32>> {
    who.as_deref().and_then(|w| w.strip_prefix("ddc ")).map(ver)
}

impl Model {
    /// The stored figures are of an earlier version and nothing has replaced them.
    pub fn old_figures(&self) -> bool {
        self.regen.stale
    }

    /// While [`Self::old_figures`]: curtain walls, whose figures are not stored, show new ones already.
    pub fn curtains_refigured(&self) -> bool {
        self.old_figures()
            && *self.curtains_old.get_or_init(|| curtains_changed(&self.db).unwrap_or(false))
    }

    /// A later version of the program saved this file.
    pub fn newer_file(&self) -> bool {
        self.read_cached("newer_file", 0, 0, || newer(&self.db)).unwrap_or(false)
    }

    /// Recomputes the whole model as one step that can be undone.
    pub fn recalculate(&mut self) -> Result<(), Error> {
        self.regen.full_next();
        self.op(RECALC_KIND, |_| Ok(((), 0, Inv::default())))
    }

    /// What the recompute that replaced old figures changed; said once.
    pub fn take_refigured(&mut self) -> Option<Refigured> {
        self.regen.report.take()
    }
}

#[cfg(test)]
#[path = "old_figures_kind_tests.rs"]
mod kind_tests;
