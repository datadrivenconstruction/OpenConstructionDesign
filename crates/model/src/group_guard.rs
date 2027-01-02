// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! No path changes the shape or place of one group member alone: every command ends in `Model::op`
//! or `Model::compound`, and both compare the members before and after.

use crate::changes::{tx_rows, Tracker};
use crate::group_parts::{self as parts, Query};
use crate::groups::{has_table, table_cols, PIN_TABLES, PIN_VERTICES};
use crate::{Error, Model};
use rusqlite::{types::Value, Connection, OptionalExtension};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const GROUP_MEMBER_MSG: &str =
    "one element of a group cannot be changed alone: edit the group, or change the whole group";

#[path = "group_sizes.rs"]
mod sizes;
pub use sizes::{Evened, HostedTop, GROUP_INSTANCE_MSG};

static EVERY_MODEL: AtomicBool = AtomicBool::new(false);

/// For a program a person or an agent drives: every model it opens refuses lone member changes.
pub fn guard_all_groups() {
    EVERY_MODEL.store(true, Ordering::Relaxed);
}

#[derive(Default)]
pub(crate) struct Guard {
    on: bool,
    /// The instance being edited: its members are free.
    open: Option<i64>,
    /// By instance: the anchor its row held when an edit of it began, and the one its members showed.
    pub(crate) shown: HashMap<i64, ((f64, f64), (f64, f64))>,
    /// Steps under way, one in another: only the end of the outermost is compared.
    depth: u32,
    /// Inside a part of the step that reaches every instance alike: see [`ALIKE`].
    free: bool,
    /// The members as the outermost step found them.
    base: Option<Arc<Before>>,
    wrote: Wrote,
    /// The operations under way or done in the step: an undone or failed one leaves no mark.
    past: Vec<Past>,
    /// An instance changed as a whole leaves its group, see [`Model::with_own_groups`].
    apart: bool,
    evened: Vec<Evened>,
}

/// Which members the operations of a step wrote themselves, and which only the passes after them.
#[derive(Default)]
struct Wrote {
    body: HashSet<Key>,
    passes: HashSet<Key>,
    /// Kinds of which an operation deleted a part: whose it was nobody can tell.
    lost: HashSet<String>,
    /// What came into the three sets, in order.
    log: Vec<Mark>,
}

enum Mark {
    Body(Key),
    Passes(Key),
    Lost(String),
}

/// The guard before an operation, when `top` was the newest entry of the journal.
struct Past {
    top: i64,
    marks: usize,
    base: Option<Arc<Before>>,
}

fn journal_top(db: &Connection) -> Result<i64, Error> {
    Ok(db.prepare_cached("SELECT COALESCE(MAX(seq),0) FROM op")?.query_row([], |r| r.get(0))?)
}

impl Wrote {
    fn add(&mut self, m: Mark) {
        let new = match &m {
            Mark::Body(k) => self.body.insert(k.clone()),
            Mark::Passes(k) => self.passes.insert(k.clone()),
            Mark::Lost(t) => self.lost.insert(t.clone()),
        };
        if new {
            self.log.push(m);
        }
    }

    fn back_to(&mut self, marks: usize) {
        for m in self.log.drain(marks.min(self.log.len())..) {
            match m {
                Mark::Body(k) => self.body.remove(&k),
                Mark::Passes(k) => self.passes.remove(&k),
                Mark::Lost(t) => self.lost.remove(&t),
            };
        }
    }

    fn followed(&self, k: &Key) -> bool {
        self.passes.contains(k) && !self.body.contains(k) && !self.lost.contains(&k.0)
    }
}

/// How deep the guard was before a step, to go back to.
#[derive(Clone, Copy)]
pub(crate) struct Back {
    depth: u32,
    free: bool,
}

/// One operation or step under way.
pub(crate) struct Part {
    pub(crate) back: Back,
    is: Is,
    /// How much of [`Guard::past`] stays when it is done.
    past: usize,
}

enum Is {
    /// Nothing to compare here: no groups, or a larger step looks at its own end.
    Off,
    Outermost,
    /// A part that reaches every instance alike, and the members before it.
    Alike(Before),
}

/// Shape columns beside the ones a pin holds and the type columns of `types::type_columns`.
const SHAPE: &[(&str, &[&str])] = &[
    ("wall", &["height", "offset0"]),
    ("opening", &["width", "height", "sill", "kind", "swing_side", "swing_hinge"]),
    ("col", &["top_level", "top_offset"]),
    ("comp", &["z"]),
    (
        "stair",
        &[
            "kind", "turn", "width", "max_riser", "tread", "first", "gap", "landing", "thickness", "top_level", "top_offset",
            "spiral_r", "spiral_core", "spiral_turn",
        ],
    ),
    ("ramp", &["width", "slope", "landing", "max_run", "thickness", "top_level", "top_offset"]),
    ("railing", &["height"]),
    // a run has its system for a type
    ("mep_run", &["system"]),
];

/// Kinds that reach every element of a type, a level, a system or the project, bring in another
/// file or carry a group edit to the instances. Every other kind is compared; the list of all kinds
/// is in `group_guard_kinds_tests.rs`.
const ALIKE: &[&str] = &[
    "ai_revert", "comp_family_edit", "comp_type_edit", "draw_import_dxf", "draw_import_pdf", "level_delete", "level_edit",
    "level_insert", "level_retarget",
    "material_edit", "material_replace", "member_type_retype", "member_type_set", "mep_country", "mep_insulation", "mep_size_set",
    "purge_unused", "site_ctx_import", "slab_type_retype", "slab_type_set", "wall_edit_structure", "wall_group_edit",
    "wall_group_place", "wall_import_bridge", "wall_import_ifc", "wall_import_mesh", "wall_layer_thickness", "wall_merge",
    "wall_opening_comp_migrate", "wall_src_resolve", "wall_type_edit", "wall_type_import", "wall_type_layers_set",
    "wall_type_retype", EVERY_ONE,
];

/// Stands for the kind of a step whose caller knows that it reaches every instance alike.
const EVERY_ONE: &str = "every instance alike";

fn alike(kind: &str) -> bool {
    ALIKE.contains(&kind)
}

#[cfg(test)]
#[path = "group_guard_kinds_tests.rs"]
mod kinds_tests;

type Key = (String, i64);

#[derive(Clone)]
struct Member {
    inst: i64,
    key: Key,
    /// What the definition calls it.
    def: i64,
    /// Keeps its row when the whole group moves.
    rides: bool,
    row: Vec<Vec<Value>>,
    ties: parts::Ties,
}

#[derive(Clone)]
pub(crate) struct Before {
    members: Vec<Member>,
    kinds: HashSet<String>,
    sql: Sql,
    stands: HashMap<i64, sizes::Stand>,
    /// Of what a riding railing may stand on.
    forms: Vec<(i64, Key, Form)>,
}

/// What the instances share of a host of railings, wherever each of them stands.
#[derive(Clone)]
struct Form {
    size: Vec<Vec<Value>>,
    at: Vec<(f64, f64)>,
    level: i64,
    top: Option<i64>,
    /// From the base to the top, as far as the offsets say it.
    rise: f64,
    angle: f64,
    turn: i64,
    /// The turn and the mirror the instance knows of.
    inst: (f64, bool),
}

impl Form {
    /// `None`: no kind a railing stands on, or the element or the instance is gone.
    fn of(db: &Connection, inst: i64, kind: &str, id: i64) -> Result<Option<Form>, Error> {
        let sql = match kind {
            "stair" => {
                "SELECT kind,width,max_riser,tread,first,gap,landing,thickness,spiral_r,spiral_core,spiral_turn FROM stair WHERE id=?1"
            }
            "ramp" => "SELECT width,slope,landing,max_run,thickness FROM ramp WHERE id=?1",
            "slab" => "SELECT stype FROM slab WHERE id=?1",
            _ => return Ok(None),
        };
        let size = read(db, sql, id)?;
        if size.is_empty() {
            return Ok(None);
        }
        let at = match kind {
            "ramp" => {
                let path: String = db.query_row("SELECT path FROM ramp WHERE id=?1", [id], |r| r.get(0))?;
                crate::ramps::parse_path(&path)
            }
            "slab" => crate::slabs::rings(db, id)?.concat(),
            _ => vec![],
        };
        let place = match kind {
            "stair" => "SELECT level,top_level,top_offset-base_offset,angle,turn FROM stair WHERE id=?1",
            // with no top level the top counts from the base
            "ramp" => {
                "SELECT level,top_level,CASE WHEN top_level IS NULL THEN top_offset ELSE top_offset-base_offset END,0.0,0 \
                 FROM ramp WHERE id=?1"
            }
            _ => "SELECT level,NULL,0.0,0.0,0 FROM slab WHERE id=?1",
        };
        let (level, top, rise, angle, turn) =
            db.query_row(place, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        let turned = "SELECT rot,mirror<>0 FROM group_inst WHERE id=?1";
        let Some(inst) = db.query_row(turned, [inst], |r| Ok((r.get(0)?, r.get(1)?))).optional()? else {
            return Ok(None);
        };
        Ok(Some(Form { size, at, level, top, rise, angle, turn, inst }))
    }

    fn same(&self, other: &Form) -> bool {
        // between all pairs, sorted: a mirror may turn the order of the points round
        let spans = |ps: &[(f64, f64)]| {
            let mut d: Vec<f64> =
                ps.iter().enumerate().flat_map(|(i, a)| ps[..i].iter().map(move |b| (a.0 - b.0).hypot(a.1 - b.1))).collect();
            d.sort_by(f64::total_cmp);
            d
        };
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        let along = |a: f64, b: f64| {
            let d = (a - b).rem_euclid(std::f64::consts::TAU);
            d.min(std::f64::consts::TAU - d) < 1e-6
        };
        // on another storey the top is at another level or offset too, unless it counts from the base
        let same_top = self.top == other.top && near(self.rise, other.rise);
        let height = same_top == (self.level == other.level) || (same_top && self.top.is_none());
        let stands = if self.inst.1 == other.inst.1 && along(self.inst.0, other.inst.0) {
            let by = self.at.first().zip(other.at.first()).map_or((0.0, 0.0), |(a, b)| (b.0 - a.0, b.1 - a.1));
            self.turn == other.turn
                && along(self.angle, other.angle)
                && self.at.iter().zip(&other.at).all(|(a, b)| near(a.0 + by.0, b.0) && near(a.1 + by.1, b.1))
        } else {
            spans(&self.at).iter().zip(spans(&other.at)).all(|(a, b)| near(*a, b))
        };
        self.size == other.size && self.at.len() == other.at.len() && height && stands
    }
}

fn read(db: &Connection, sql: &str, id: i64) -> Result<Vec<Vec<Value>>, Error> {
    let mut st = db.prepare_cached(sql)?;
    let n = st.column_count();
    let rows = st
        .query_map([id], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>())?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Each row begins with the number of its statement.
fn shape(db: &Connection, kind: &str, id: i64, sql: &HashMap<String, Vec<Query>>) -> Result<Vec<Vec<Value>>, Error> {
    let mut out = vec![];
    for q in sql.get(kind).into_iter().flatten() {
        out.extend(read(db, &q.sql, id)?.into_iter().map(|mut row| {
            row.insert(0, Value::Integer(q.no));
            row
        }));
    }
    Ok(out)
}

fn queries(db: &Connection, kind: &str) -> Result<Vec<Query>, Error> {
    if !has_table(db, kind)? {
        return Ok(vec![]);
    }
    let have = table_cols(db, kind)?;
    let mut cols = vec!["id".to_string()];
    cols.extend(crate::types::type_columns(kind).filter(|c| have.iter().any(|h| h == c)).map(str::to_string));
    for (t, more) in PIN_TABLES.iter().chain(crate::clip::reg::LANE_PINS).chain(SHAPE) {
        if *t == kind {
            cols.extend(more.iter().filter(|c| have.iter().any(|h| h == *c)).map(|c| c.to_string()));
        }
    }
    let more = parts::queries(db, kind, &cols)?;
    let mut out = vec![Query::new(0, kind, cols, "id=?1")];
    for (n, (v, owner, parent)) in (10..).zip(PIN_VERTICES) {
        if *parent == kind && has_table(db, v)? {
            let cols = table_cols(db, v)?.into_iter().filter(|c| c != "id" && c != owner).collect();
            out.push(Query::new(n, v, cols, &format!("{owner}=?1 ORDER BY rowid")));
        }
    }
    out.extend(more);
    Ok(out)
}

/// Whether the row of a `kind` says where in the project it stands.
fn placed(kind: &str) -> bool {
    PIN_TABLES.iter().chain(crate::clip::reg::LANE_PINS).any(|t| t.0 == kind && !t.1.is_empty())
        || PIN_VERTICES.iter().any(|v| v.2 == kind)
}

/// A hosted element keeps its row when the whole group moves: it cannot tell that the rest stayed.
fn rides(db: &Connection, kind: &str, id: i64) -> Result<bool, Error> {
    Ok(match kind {
        "opening" => true,
        "comp" => db
            .prepare_cached("SELECT count(*) FROM comp WHERE id=?1 AND host_wall IS NOT NULL")?
            .query_row([id], |r| r.get::<_, i64>(0))?
            > 0,
        "railing" => match crate::edge_host::host_of(db, id)? {
            Some((host, h)) => db
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM group_member r JOIN group_member h ON h.inst=r.inst \
                     WHERE r.kind='railing' AND r.ref=?1 AND h.kind=?2 AND h.ref=?3)",
                )?
                .query_row(rusqlite::params![id, host, h], |r| r.get(0))?,
            None => false,
        },
        // bars, mouldings and the like are measured along their host
        _ => !placed(kind),
    })
}

/// Statements that read what is compared of the members.
#[derive(Clone)]
struct Sql {
    rows: HashMap<String, Vec<Query>>,
    ties: Vec<&'static str>,
}

impl Sql {
    fn of(db: &Connection, kinds: &HashSet<String>) -> Result<Sql, Error> {
        let mut rows = HashMap::new();
        for k in kinds {
            rows.insert(k.clone(), queries(db, k)?);
        }
        let ties = if kinds.contains("wall") { parts::tie_queries(db)? } else { vec![] };
        Ok(Sql { rows, ties })
    }

    fn ties(&self, db: &Connection, k: &Key) -> Result<parts::Ties, Error> {
        if k.0 == "wall" { parts::ties(db, k.1, &self.ties) } else { Ok(vec![]) }
    }

    /// The statement a row of [`shape`] came from, and its values.
    fn of_row<'a>(&'a self, kind: &str, row: &'a [Value]) -> Option<(&'a Query, &'a [Value])> {
        let (Value::Integer(no), vals) = row.split_first()? else { return None };
        self.rows.get(kind)?.iter().find(|q| q.no == *no).map(|q| (q, vals))
    }

    /// A table without rows is not read, so an earlier reading may know statements this one lacks.
    fn join(&mut self, other: &Sql) {
        for (k, v) in &other.rows {
            let mine = self.rows.entry(k.clone()).or_default();
            for q in v {
                if !mine.iter().any(|m| m.no == q.no) {
                    mine.push(q.clone());
                }
            }
        }
    }
}

/// The members of every instance but `open`; `None`: there are none.
fn members(db: &Connection, open: Option<i64>) -> Result<Option<Before>, Error> {
    if !has_table(db, "group_member")? {
        return Ok(None);
    }
    let list: Vec<(i64, String, i64, i64)> = db
        .prepare_cached("SELECT inst,kind,ref,key FROM group_member WHERE inst IS NOT ?1")?
        .query_map([open], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    if list.is_empty() {
        return Ok(None);
    }
    let kinds: HashSet<String> = list.iter().map(|m| m.1.clone()).collect();
    let sql = Sql::of(db, &kinds)?;
    let mut members = Vec::with_capacity(list.len());
    for (inst, k, id, def) in list {
        let key = (k, id);
        let row = shape(db, &key.0, id, &sql.rows)?;
        let (rides, ties) = (rides(db, &key.0, id)?, sql.ties(db, &key)?);
        members.push(Member { inst, key, def, rides, row, ties });
    }
    let railed: HashSet<i64> = members.iter().filter(|m| m.rides && m.key.0 == "railing").map(|m| m.inst).collect();
    let mut forms = vec![];
    for m in members.iter().filter(|m| railed.contains(&m.inst)) {
        if let Some(f) = Form::of(db, m.inst, &m.key.0, m.key.1)? {
            forms.push((m.inst, m.key.clone(), f));
        }
    }
    Ok(Some(Before { members, kinds, sql, stands: sizes::stands(db)?, forms }))
}

impl Before {
    /// What a part of the step changed alike, from `pre` to `now`, is not the caller's change:
    /// the members are compared with `now` from here on. One changed before it stays changed.
    fn rebase(self, pre: Before, now: Before) -> Before {
        fn by(v: Vec<Member>) -> HashMap<(i64, Key), Member> {
            v.into_iter().map(|m| ((m.inst, m.key.clone()), m)).collect()
        }
        let (mut old, pre_rows) = (by(self.members), by(pre.members));
        let mut sql = now.sql;
        sql.join(&self.sql);
        // moved before this part: it stays moved
        let mut stands = now.stands;
        stands.extend(self.stands.into_iter().filter(|(i, s)| pre.stands.get(i).is_some_and(|p| p != s)));
        let mut members = vec![];
        for m in now.members {
            let k = (m.inst, m.key.clone());
            members.push(match (old.remove(&k), pre_rows.get(&k)) {
                (Some(o), Some(p)) if o.row != p.row || o.ties != p.ties => o,
                _ => m,
            });
        }
        // gone before this part
        members.extend(old.into_iter().filter(|(k, _)| !pre_rows.contains_key(k)).map(|(_, m)| m));
        let kinds = members.iter().map(|m| m.key.0.clone()).collect();
        let forms = now.forms.into_iter().map(|(inst, key, f)| {
            let of = |v: &[(i64, Key, Form)]| v.iter().position(|x| x.0 == inst && x.1 == key);
            match (of(&self.forms), of(&pre.forms)) {
                (Some(o), Some(p)) if !self.forms[o].2.same(&pre.forms[p].2) => (inst, key, self.forms[o].2.clone()),
                _ => (inst, key, f),
            }
        });
        let forms = forms.collect();
        Before { members, kinds, sql, stands, forms }
    }
}

impl Guard {
    pub(crate) fn on(&self) -> bool {
        self.on || EVERY_MODEL.load(Ordering::Relaxed)
    }

    /// Before an operation of `kind` writes.
    pub(crate) fn begin(&mut self, db: &Connection, kind: &str) -> Result<Part, Error> {
        if self.depth == 0 {
            // a step that failed left its own behind
            (self.free, self.base, self.wrote) = (false, None, Wrote::default());
            self.past.clear();
        }
        if self.watching() {
            self.rewind(db)?;
            self.past.push(Past { top: journal_top(db)?, marks: self.wrote.log.len(), base: self.base.clone() });
        }
        let back = Back { depth: self.depth, free: self.free };
        let mut is = Is::Off;
        if self.depth == 0 && self.on() && !alike(kind) {
            self.base = members(db, self.open)?.map(Arc::new);
            if self.base.is_some() {
                is = Is::Outermost;
            }
        } else if self.watching() && alike(kind) {
            is = members(db, self.open)?.map_or(Is::Off, Is::Alike);
        }
        Ok(Part { back, is, past: self.past.len() })
    }

    /// Forgets the operations whose entries the journal has no more.
    fn rewind(&mut self, db: &Connection) -> Result<(), Error> {
        let Some(last) = self.past.last() else { return Ok(()) };
        let top = journal_top(db)?;
        if last.top < top {
            return Ok(());
        }
        let at = self.past.iter().position(|p| p.top >= top).unwrap_or(0);
        if let Some(p) = self.past.drain(at..).next() {
            self.wrote.back_to(p.marks);
            self.base = p.base;
        }
        Ok(())
    }

    /// The entries above `before` are about to become one.
    pub(crate) fn merged(&mut self, before: i64) {
        self.past.retain(|p| p.top <= before);
    }

    /// Before a step of several operations; [`Guard::leave`] comes after it, whether it failed or not.
    pub(crate) fn enter(&mut self, db: &Connection, kind: &str) -> Result<Part, Error> {
        if self.depth == 0 {
            self.apart = false;
        }
        let part = self.begin(db, kind)?;
        self.depth += 1;
        self.free |= alike(kind);
        Ok(part)
    }

    pub(crate) fn leave(&mut self, back: Back) {
        (self.depth, self.free) = (back.depth, back.free);
    }

    /// The operation or step is written: refused when it changed one member of an instance alone.
    pub(crate) fn end(&mut self, db: &Connection, part: Part) -> Result<(), Error> {
        if matches!(part.is, Is::Outermost) {
            self.rewind(db)?;
        }
        // its entries may become one: what came before it is all there is to go back to
        self.past.truncate(part.past);
        match part.is {
            Is::Off => Ok(()),
            Is::Outermost => match self.base.take() {
                Some(b) => {
                    let (changed, sql) = check(db, &b, &self.wrote)?;
                    match sizes::odd(db, &b, &changed, self.open, &sql)?.is_empty() {
                        true => Ok(()),
                        false => Err(Error::Invalid(GROUP_INSTANCE_MSG.into())),
                    }
                }
                None => Ok(()),
            },
            Is::Alike(pre) => {
                if let (Some(base), Some(now)) = (self.base.take(), members(db, self.open)?) {
                    self.base = Some(Arc::new(Arc::unwrap_or_clone(base).rebase(pre, now)));
                }
                Ok(())
            }
        }
    }

    /// The caller's part of an operation is written, the passes come next; `mark` was set before it.
    /// What they derive is not the caller's change. Returns what ends only after them.
    pub(crate) fn body_done(
        &mut self,
        db: &Connection,
        tracker: &Mutex<Tracker>,
        mark: Option<(u64, usize)>,
        part: Part,
    ) -> Result<Option<Part>, Error> {
        if let Is::Alike(_) = part.is {
            return Ok(Some(part));
        }
        if self.watching() {
            let (of, lost) = self.written(db, tracker, mark)?;
            of.into_iter().map(Mark::Body).chain(lost.into_iter().map(Mark::Lost)).for_each(|m| self.wrote.add(m));
        }
        self.end(db, part).map(|()| None)
    }

    /// The passes are done; `mark` was set before them.
    pub(crate) fn passes_done(
        &mut self,
        db: &Connection,
        tracker: &Mutex<Tracker>,
        mark: Option<(u64, usize)>,
        part: Option<Part>,
    ) -> Result<(), Error> {
        if let Some(p) = part {
            return self.end(db, p);
        }
        if self.watching() {
            let (of, _) = self.written(db, tracker, mark)?;
            of.into_iter().map(Mark::Passes).for_each(|m| self.wrote.add(m));
        }
        Ok(())
    }

    fn written(
        &self,
        db: &Connection,
        tracker: &Mutex<Tracker>,
        mark: Option<(u64, usize)>,
    ) -> Result<(HashSet<Key>, HashSet<String>), Error> {
        let Some(b) = &self.base else { return Ok(Default::default()) };
        let mut tables: Vec<&str> = b.kinds.iter().map(String::as_str).collect();
        tables.extend(parts::part_tables(&b.kinds).iter().map(|p| p.0));
        parts::owners(db, &b.kinds, &tx_rows(tracker, mark, &tables))
    }

    /// The refusal of [`check`] before anything is written: `walls` would change, and an instance
    /// that holds one of them has another member that would not.
    pub(crate) fn may_change(&self, db: &Connection, walls: &[i64]) -> Result<(), Error> {
        if !self.on() || walls.is_empty() || !has_table(db, "group_member")? {
            return Ok(());
        }
        let insts: HashSet<i64> = {
            let mut st = db.prepare_cached("SELECT inst FROM group_member WHERE kind='wall' AND ref=?1 AND inst IS NOT ?2")?;
            let mut out = HashSet::new();
            for w in walls {
                for i in st.query_map(rusqlite::params![w, self.open], |r| r.get(0))? {
                    out.insert(i?);
                }
            }
            out
        };
        let mut st = db.prepare_cached("SELECT kind,ref FROM group_member WHERE inst=?1")?;
        for i in insts {
            let rest: Vec<(String, i64)> = st.query_map([i], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            for (kind, id) in rest {
                if !(kind == "wall" && walls.contains(&id)) && !rides(db, &kind, id)? {
                    return Err(Error::Invalid(GROUP_MEMBER_MSG.into()));
                }
            }
        }
        Ok(())
    }

    /// Inside a step whose end will be compared.
    fn watching(&self) -> bool {
        self.depth > 0 && !self.free && self.base.is_some()
    }
}

/// A member of [`Before`] the step changed, as it is now.
struct Changed {
    member: usize,
    row: Vec<Vec<Value>>,
    ties: parts::Ties,
}

/// Refuses when some member of an instance changed while another that would move with it did not.
/// Returns what changed, and the statements that read it.
fn check(db: &Connection, before: &Before, wrote: &Wrote) -> Result<(Vec<Changed>, Sql), Error> {
    let Before { members, kinds, forms, .. } = before;
    let mut sql = Sql::of(db, kinds)?;
    let mut all = vec![];
    let now_in: HashMap<Key, i64> = db
        .prepare_cached("SELECT kind,ref,inst FROM group_member")?
        .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    // an instance of hosted elements only has no one else to tell by
    let anchored: HashSet<i64> = members.iter().filter(|m| !m.rides).map(|m| m.inst).collect();
    let mut reformed = HashSet::new();
    for (inst, key, was) in forms {
        if now_in.get(key) == Some(inst) && Form::of(db, *inst, &key.0, key.1)?.is_some_and(|now| !now.same(was)) {
            reformed.insert(*inst);
        }
    }
    let (mut changed, mut stayed) = (HashSet::new(), HashSet::new());
    for (member, Member { inst, key, rides, row, ties, .. }) in members.iter().enumerate() {
        // taken out of the group in this step: no longer a member
        if now_in.get(key) != Some(inst) && parts::exists(db, &key.0, key.1)? {
            continue;
        }
        // inside a larger step it has already followed its host
        if *rides && key.0 == "railing" && reformed.contains(inst) {
            stayed.insert(*inst);
        }
        let (now, tied) = (shape(db, &key.0, key.1, &sql.rows)?, sql.ties(db, key)?);
        if now != *row || !parts::same_ties(db, ties, &tied)? {
            // neither the caller's change nor a sign that the rest was left out
            if !wrote.followed(key) {
                changed.insert(*inst);
                all.push(Changed { member, row: now, ties: tied });
            }
        } else if !*rides || !anchored.contains(inst) {
            stayed.insert(*inst);
        }
    }
    if changed.intersection(&stayed).next().is_some() {
        return Err(Error::Invalid(GROUP_MEMBER_MSG.into()));
    }
    sql.join(&before.sql);
    Ok((all, sql))
}

thread_local! {
    static HELD: RefCell<HashMap<String, HashSet<i64>>> = RefCell::new(HashMap::new());
}

/// While it lives, [`held`] names what an edit beside a group leaves in place.
pub(crate) struct Hold(HashMap<String, HashSet<i64>>);

impl Drop for Hold {
    fn drop(&mut self) {
        HELD.with(|h| h.swap(&RefCell::new(std::mem::take(&mut self.0))));
    }
}

/// Whether an element of a group stays where it is while something joined to it moves.
pub(crate) fn held(kind: &str, id: i64) -> bool {
    HELD.with(|h| h.borrow().get(kind).is_some_and(|s| s.contains(&id)))
}

/// The same for one end of a wall. Openings are measured from the start, so that end also stays
/// when only the openings are in a group.
pub(crate) fn held_end(wall: i64, end_b: bool) -> bool {
    held("wall", wall) || (!end_b && held("wall start", wall))
}

impl Model {
    /// Before a change whose neighbours follow: the members of a group stay, whole as it is.
    pub(crate) fn hold_groups(&self) -> Result<Hold, Error> {
        let mut now: HashMap<String, HashSet<i64>> = HashMap::new();
        let g = &self.group_guard;
        if g.on() && !g.free && has_table(&self.db, "group_member")? {
            let sql = "SELECT kind,ref FROM group_member WHERE kind IN ('wall','beam','col') AND inst IS NOT ?1 \
                 UNION SELECT 'wall start',o.wall FROM group_member g JOIN opening o ON g.kind='opening' AND o.id=g.ref \
                 WHERE g.inst IS NOT ?1 \
                 UNION SELECT 'wall start',c.host_wall FROM group_member g JOIN comp c ON g.kind='comp' AND c.id=g.ref \
                 WHERE g.inst IS NOT ?1 AND c.host_wall IS NOT NULL";
            let mut st = self.db.prepare_cached(sql)?;
            for row in st.query_map([g.open], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
                let (kind, id) = row?;
                now.entry(kind).or_default().insert(id);
            }
        }
        Ok(Hold(HELD.with(|h| h.replace(now))))
    }

    /// Lone changes of group members are refused from here on.
    pub fn guard_groups(&mut self, on: bool) {
        self.group_guard.on = on;
    }

    /// Runs `f`, which reaches every instance of every group alike.
    pub(crate) fn every_instance<T>(&mut self, f: impl FnOnce(&mut Model) -> Result<T, Error>) -> Result<T, Error> {
        let part = self.group_guard.enter(&self.db, EVERY_ONE)?;
        let out = f(self);
        self.group_guard.leave(part.back);
        let out = out?;
        self.group_guard.end(&self.db, part)?;
        Ok(out)
    }

    /// Group editing of `inst` begins (`None`: it ended).
    pub fn edit_group(&mut self, inst: Option<i64>) {
        self.group_guard.open = inst;
        if let Some(i) = inst {
            // a member resized in the edit no longer shows where a stale row should be
            if let Ok(Some(s)) = crate::groups::shown_anchor(&self.db, i) {
                self.group_guard.shown.insert(i, s);
            }
        }
    }

    pub fn edited_group(&self) -> Option<i64> {
        self.group_guard.open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_of_every_element_kind_is_compared() {
        let m = Model::open(":memory:").unwrap();
        let mut seen = 0;
        for kind in crate::TypeKind::ALL {
            for (table, col) in kind.user_tables() {
                let q = queries(&m.db, table).unwrap();
                let first = q.first().unwrap_or_else(|| panic!("no table {table}"));
                assert!(first.sql.contains(&format!(",{col}")), "{table}.{col}: {}", first.sql);
                seen += 1;
            }
        }
        assert!(seen > 15, "{seen}");
        assert!(queries(&m.db, "mep_run").unwrap()[0].sql.contains(",system"));
    }
}
