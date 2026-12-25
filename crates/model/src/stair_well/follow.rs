// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The well of a stair or a ramp is derived in one place: from its layout and the slabs and
//! ceilings over it. `Model::op` runs [`after_op`] in every operation, so a stair moved, a storey
//! raised or a floor drawn later leaves no well behind, in the same undo step.
//!
//! Rows of `prop`: `well_stair` / `well_ramp` by host (`margin`, `clear`, `off` for a well a hand
//! took away, `only` with `slab:<id>` for a well kept to these slabs) and `stair_well` by shaft
//! (`stair` or `ramp`, `margin`, `ceiling` for one cut in a ceiling, and `outline`, `span` to know
//! a shaft changed by hand). A shaft without such rows is the user's and is never changed.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use ddc_geom::ramp::Ramp;
use ddc_geom::stair::Stair;
use ddc_geom::{poly, v2, V2};
use rusqlite::types::Value;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use super::{ramp_stretches, stretches, CLEAR};
use crate::clip::ClipRows;
use crate::ops::Inv;
use crate::{Error, Model, ShaftSpec, Snapshots};

type Rows = HashMap<String, HashSet<i64>>;

/// Tables a well depends on.
pub(crate) const WATCH: [&str; 13] = [
    "stair", "ramp", "level", "slab", "slab_vertex", "slab_type", "slab_type_layer", "ceiling", "ceiling_vertex",
    "shaft", "shaft_vertex", "host_opening", "sketch",
];

/// meta key: highest shaft id a stair well was given.
const WELL_LAST: &str = "stair_well_last_id";

/// What climbs and needs its head free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Host {
    table: &'static str,
    id: i64,
}

impl Host {
    pub(crate) fn stair(id: i64) -> Self {
        Host { table: "stair", id }
    }
    pub(crate) fn ramp(id: i64) -> Self {
        Host { table: "ramp", id }
    }
    fn of(table: &str, id: i64) -> Option<Self> {
        match table {
            "stair" => Some(Self::stair(id)),
            "ramp" => Some(Self::ramp(id)),
            _ => None,
        }
    }
    fn state(self) -> &'static str {
        if self.table == "ramp" { "well_ramp" } else { "well_stair" }
    }
    fn exists(self, db: &Connection) -> Result<bool, Error> {
        let sql = format!("SELECT EXISTS(SELECT 1 FROM {} WHERE id=?1)", self.table);
        Ok(db.prepare_cached(&sql)?.query_row([self.id], |r| r.get(0))?)
    }
    /// The point shaft outlines are marked against.
    fn origin(self, db: &Connection) -> Result<Option<V2>, Error> {
        if self.table == "ramp" {
            let path: Option<String> =
                db.prepare_cached("SELECT path FROM ramp WHERE id=?1")?.query_row([self.id], |r| r.get(0)).optional()?;
            return Ok(path.and_then(|p| first_point(&p)));
        }
        Ok(db
            .prepare_cached("SELECT x, y FROM stair WHERE id=?1")?
            .query_row([self.id], |r| Ok(v2(r.get(0)?, r.get(1)?)))
            .optional()?)
    }
    /// Where the host stands and where it stood before the operation `inv` undoes.
    fn origins(self, db: &Connection, inv: &Inv) -> Result<Vec<V2>, Error> {
        let mut out: Vec<V2> = self.origin(db)?.into_iter().collect();
        if self.table == "ramp" {
            for r in inv.old_rows("ramp", self.id, &["path"]) {
                if let [Value::Text(p)] = &r[..] {
                    out.extend(first_point(p));
                }
            }
        } else {
            for r in inv.old_rows("stair", self.id, &["x", "y"]) {
                if let [x, y] = &r[..] {
                    out.extend(real(x).zip(real(y)).map(|(x, y)| v2(x, y)));
                }
            }
        }
        Ok(out)
    }
}

fn first_point(path: &str) -> Option<V2> {
    crate::ramps::parse_path(path).first().map(|p| v2(p.0, p.1))
}

fn real(v: &Value) -> Option<f64> {
    match v {
        Value::Real(x) => Some(*x),
        Value::Integer(i) => Some(*i as f64),
        Value::Text(s) => s.parse().ok(),
        _ => None,
    }
}

/// How the well of one host is kept.
#[derive(Clone, Debug, PartialEq)]
struct State {
    margin: f64,
    /// Clear height over the treads; None in a file from before it was stored.
    clear: Option<f64>,
    off: bool,
    only: Option<BTreeSet<i64>>,
}

/// A shaft cut as (part of) a well.
#[derive(Clone, Debug)]
struct Link {
    shaft: i64,
    host: Host,
    margin: f64,
    outline: Option<f64>,
    span: Option<f64>,
    /// Cut in a ceiling.
    ceiling: bool,
    /// Copied with its host: marked where the copy ends up.
    fresh: bool,
    alive: bool,
}

enum Climb {
    Stair(Stair),
    Ramp(Ramp),
}

impl Climb {
    fn stretches(&self, under: f64, top: f64, clear: f64, margin: f64) -> Vec<Vec<V2>> {
        match self {
            Climb::Stair(s) => stretches(s, under, top, clear, margin),
            Climb::Ramp(r) => ramp_stretches(r, under, top, clear, margin),
        }
    }
    /// Width beside the treads, over the margin.
    fn side(&self) -> f64 {
        match self {
            Climb::Stair(s) => s.stringer.map_or(0.0, |s| s.0),
            Climb::Ramp(_) => 0.0,
        }
    }
}

fn climb(db: &Connection, h: Host) -> Result<Climb, Error> {
    Ok(match h.table {
        "ramp" => Climb::Ramp(crate::ramps::layout_of(db, h.id)?),
        _ => Climb::Stair(crate::stairs::layout_of(db, h.id)?),
    })
}

/// A slab or a ceiling a head can meet.
struct Body {
    ceiling: bool,
    id: i64,
    level: i64,
    /// Bottom and top above the level.
    span: (f64, f64),
    /// Elevation of the level.
    z: f64,
}

fn bodies(db: &Connection) -> Result<Vec<Body>, Error> {
    let mut out = vec![];
    let t = "(SELECT COALESCE(SUM(thickness),0) FROM slab_type_layer WHERE stype=s.stype)";
    for (ceiling, sql) in [
        (false, format!("SELECT s.id, s.level, s.offset-{t}, s.offset, l.elevation FROM slab s JOIN level l ON l.id=s.level ORDER BY s.id")),
        (true, format!("SELECT s.id, s.level, s.height, s.height+{t}, l.elevation FROM ceiling s JOIN level l ON l.id=s.level ORDER BY s.id")),
    ] {
        let mut st = db.prepare_cached(&sql)?;
        let rows = st.query_map([], |r| {
            Ok(Body { ceiling, id: r.get(0)?, level: r.get(1)?, span: (r.get(2)?, r.get(3)?), z: r.get(4)? })
        })?;
        for b in rows {
            let b = b?;
            if b.span.1 > b.span.0 {
                out.push(b);
            }
        }
    }
    Ok(out)
}

impl Body {
    fn rings(&self, db: &Connection) -> Result<Vec<Vec<V2>>, Error> {
        let rs = if self.ceiling { crate::shafts::ceiling_rings(db, self.id)? } else { crate::slabs::rings(db, self.id)? };
        Ok(rs.iter().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).collect())
    }

    fn shaft(&self, ring: &[V2]) -> ShaftSpec {
        // a shaft also cuts a slab it only touches: the well of a ceiling keeps off the slab on it
        let (lo, hi) = self.span;
        let gap = if self.ceiling { 0.002_f64.min((hi - lo) / 4.0) } else { 0.0 };
        ShaftSpec {
            level: self.level,
            top_level: self.level,
            base_offset: lo + gap,
            top_offset: hi - gap,
            ring: ring.iter().map(|p| (p.x, p.y)).collect(),
        }
    }
}

/// What has to change for a host to have its well.
#[derive(Default)]
struct Plan {
    kept: Vec<i64>,
    /// With whether it is cut in a ceiling.
    new: Vec<(ShaftSpec, bool)>,
    /// Slabs the well goes through.
    slabs: BTreeSet<i64>,
}

/// The well `climb` needs now. `own`: its shafts, which count as not there and stay when they
/// are what is needed.
fn plan(db: &Connection, climb: &Climb, st: &State, own: &[i64], bodies: &[Body]) -> Result<Plan, Error> {
    let clear = st.clear.unwrap_or(CLEAR);
    let margin = st.margin + climb.side();
    let mut have = vec![];
    for &id in own {
        let sql = "SELECT b.elevation+s.base_offset, t.elevation+s.top_offset FROM shaft s \
                   JOIN level b ON b.id=s.level JOIN level t ON t.id=s.top_level WHERE s.id=?1";
        let z: (f64, f64) = db.prepare_cached(sql)?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        have.push((id, z, crate::shafts::ring_of(db, id)?));
    }
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let mut out = Plan::default();
    for b in bodies {
        if st.only.as_ref().is_some_and(|o| b.ceiling || !o.contains(&b.id)) {
            continue;
        }
        let (under, top) = (b.z + b.span.0, b.z + b.span.1);
        let bare = climb.stretches(under, top, clear, 0.0);
        if bare.is_empty() {
            continue;
        }
        let host = b.rings(db)?;
        if host.is_empty() {
            continue;
        }
        let mut pieces = None;
        for (bare, ring) in bare.iter().zip(climb.stretches(under, top, clear, margin)) {
            let area = poly::area(&ring).abs();
            // the margin alone does not open a floor the stair only runs beside
            if area < 1e-6 || crate::cuts::overlap(&host, bare) <= 1e-6 * area.max(1.0) {
                continue;
            }
            let spec = b.shaft(&ring);
            let (z0, z1) = (b.z + spec.base_offset, b.z + spec.top_offset);
            let same = have.iter().find(|(id, z, r)| {
                !out.kept.contains(id)
                    && near(z.0, z0)
                    && near(z.1, z1)
                    && r.len() == spec.ring.len()
                    && r.iter().zip(&spec.ring).all(|(p, q)| near(p.0, q.0) && near(p.1, q.1))
            });
            if let Some((id, ..)) = same {
                out.kept.push(*id);
            } else {
                if pieces.is_none() {
                    let kind = if b.ceiling { "ceiling" } else { "slab" };
                    pieces = Some(crate::cuts::cut_region_but(db, kind, b.id, &host, (under, top), own)?.pieces);
                }
                // what is left of it under the stretch after the other shafts and openings
                let left: f64 = pieces
                    .iter()
                    .flatten()
                    .map(|(o, hs)| {
                        let part: Vec<Vec<V2>> = std::iter::once(o.clone()).chain(hs.iter().cloned()).collect();
                        crate::cuts::overlap(&part, &ring)
                    })
                    .sum();
                if left <= 1e-6 * area.max(1.0) {
                    continue;
                }
                match crate::shafts::check_shaft(db, &spec, None) {
                    Ok(()) => {}
                    Err(Error::Db(e)) => return Err(e.into()),
                    Err(_) => continue,
                }
                out.new.push((spec, b.ceiling));
            }
            if !b.ceiling {
                out.slabs.insert(b.id);
            }
        }
    }
    Ok(out)
}

/// A number that changes when a shaft outline does against its host, to know a well edited
/// by hand: the two moved, turned or mirrored together keep it.
fn outline_mark(db: &Connection, shaft: i64, o: V2) -> Result<f64, Error> {
    let r = crate::shafts::ring_of(db, shaft)?;
    Ok(r.iter().map(|p| (p.0 - o.x).hypot(p.1 - o.y)).map(|d| d * (d + 1.0)).sum())
}

/// The same for the heights of a shaft.
fn span_mark(db: &Connection, shaft: i64) -> Result<f64, Error> {
    let sql = "SELECT level, top_level, base_offset, top_offset FROM shaft WHERE id=?1";
    Ok(db.prepare_cached(sql)?.query_row([shaft], |r| {
        let (a, b): (i64, i64) = (r.get(0)?, r.get(1)?);
        Ok((b - a) as f64 * 1000.0 + r.get::<_, f64>(2)? + 7.0 * r.get::<_, f64>(3)?)
    })?)
}

fn untouched(db: &Connection, l: &Link, origins: &[V2]) -> Result<bool, Error> {
    // no mark: cut before marks were kept, so a hand's edit cannot be told apart
    let Some(cut) = l.outline else { return Ok(false) };
    if let Some(s) = l.span {
        if (s - span_mark(db, l.shaft)?).abs() > 1e-6 {
            return Ok(false);
        }
    }
    for &o in origins {
        if (cut - outline_mark(db, l.shaft, o)?).abs() <= 1e-6 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn links(db: &Connection) -> Result<Vec<Link>, Error> {
    let mut st = db.prepare_cached(
        "SELECT p.ref, p.key, p.value, s.id IS NOT NULL FROM prop p LEFT JOIN shaft s ON s.id=p.ref \
         WHERE p.kind='stair_well' ORDER BY p.ref",
    )?;
    let rows: Vec<(i64, String, Value, bool)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
    let mut out = vec![];
    for of in rows.chunk_by(|a, b| a.0 == b.0) {
        let get = |k: &str| of.iter().find(|r| r.1 == k).and_then(|r| real(&r.2));
        let host = ["stair", "ramp"].iter().find_map(|t| Host::of(t, get(t)? as i64));
        let Some(host) = host else { continue };
        out.push(Link {
            shaft: of[0].0,
            host,
            margin: get("margin").unwrap_or(0.0),
            outline: get("outline"),
            span: get("span"),
            ceiling: get("ceiling").is_some(),
            fresh: get("fresh").is_some(),
            alive: of[0].3,
        });
    }
    Ok(out)
}

/// Hosts with a stored state.
fn stated(db: &Connection) -> Result<BTreeSet<Host>, Error> {
    let mut out = BTreeSet::new();
    let mut st = db.prepare_cached("SELECT DISTINCT ref FROM prop WHERE kind=?1")?;
    for t in ["stair", "ramp"] {
        let kind = Host { table: t, id: 0 }.state();
        for id in st.query_map([kind], |r| r.get(0))? {
            out.insert(Host { table: t, id: id? });
        }
    }
    Ok(out)
}

fn state(db: &Connection, h: Host, ls: &[Link]) -> Result<Option<State>, Error> {
    let mut st = db.prepare_cached("SELECT key, value FROM prop WHERE kind=?1 AND ref=?2")?;
    let rows: HashMap<String, Value> =
        st.query_map(params![h.state(), h.id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let get = |k: &str| rows.get(k).and_then(real);
    if let Some(margin) = get("margin") {
        let slabs = rows.keys().filter_map(|k| k.strip_prefix("slab:")?.parse().ok()).collect();
        return Ok(Some(State {
            margin,
            clear: get("clear"),
            off: rows.contains_key("off"),
            only: rows.contains_key("only").then_some(slabs),
        }));
    }
    let first = ls.iter().find(|l| l.host == h);
    Ok(first.map(|l| State { margin: l.margin, clear: None, off: false, only: None }))
}

/// Writes wells and collects what undoes them, newest first.
struct Writer<'a> {
    db: &'a Connection,
    inv: Inv,
}

impl Writer<'_> {
    fn undo(&mut self, step: Inv) {
        self.inv = step.then(std::mem::take(&mut self.inv));
    }

    fn put(&self, kind: &str, id: i64, key: &str, v: f64) -> Result<(), Error> {
        self.db
            .prepare_cached("INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES (?1,?2,?3,?4,'')")?
            .execute(params![kind, id, key, v])?;
        Ok(())
    }

    /// Snapshot of the rows `kind id`, then they go.
    fn clear_rows(&mut self, kind: &str, id: i64) -> Result<(), Error> {
        let args = [Value::Text(kind.into()), Value::Integer(id)];
        let step = Inv::default()
            .sql("DELETE FROM prop WHERE kind=?1 AND ref=?2", args.to_vec())
            .restore_where(self.db, "prop", "kind=?1 AND ref=?2", &args)?;
        self.db.execute("DELETE FROM prop WHERE kind=?1 AND ref=?2", params![kind, id])?;
        self.undo(step);
        Ok(())
    }

    fn set_state(&mut self, h: Host, st: &State) -> Result<(), Error> {
        self.clear_rows(h.state(), h.id)?;
        self.put(h.state(), h.id, "margin", st.margin)?;
        if let Some(c) = st.clear {
            self.put(h.state(), h.id, "clear", c)?;
        }
        if st.off {
            self.put(h.state(), h.id, "off", 1.0)?;
        }
        if let Some(only) = &st.only {
            self.put(h.state(), h.id, "only", 1.0)?;
            for s in only {
                self.put(h.state(), h.id, &format!("slab:{s}"), 1.0)?;
            }
        }
        Ok(())
    }

    /// The rows of `l` for the shaft and host it became. `as_cut`: marked where the two end up,
    /// otherwise its marks go on telling that a hand changed it.
    fn link(&self, shaft: i64, h: Host, l: &Link, as_cut: bool) -> Result<(), Error> {
        self.put("stair_well", shaft, h.table, h.id as f64)?;
        self.put("stair_well", shaft, "margin", l.margin)?;
        if l.ceiling {
            self.put("stair_well", shaft, "ceiling", 1.0)?;
        }
        if as_cut {
            return self.put("stair_well", shaft, "fresh", 1.0);
        }
        for (key, v) in [("outline", l.outline), ("span", l.span)] {
            if let Some(v) = v {
                self.put("stair_well", shaft, key, v)?;
            }
        }
        Ok(())
    }

    fn mark(&mut self, shaft: i64, h: Host, margin: f64, ceiling: bool) -> Result<(), Error> {
        self.clear_rows("stair_well", shaft)?;
        self.put("stair_well", shaft, h.table, h.id as f64)?;
        self.put("stair_well", shaft, "margin", margin)?;
        if ceiling {
            self.put("stair_well", shaft, "ceiling", 1.0)?;
        }
        if let Some(o) = h.origin(self.db)? {
            self.put("stair_well", shaft, "outline", outline_mark(self.db, shaft, o)?)?;
        }
        self.put("stair_well", shaft, "span", span_mark(self.db, shaft)?)
    }

    fn drop_shaft(&mut self, id: i64) -> Result<(), Error> {
        self.clear_rows("stair_well", id)?;
        let step = Inv::default()
            .delete("shaft_vertex", "shaft", id)
            .restore(self.db, "shaft", "id", id)?
            .restore(self.db, "shaft_vertex", "shaft", id)?;
        let step = crate::sketch::drop_owned(self.db, step, "shaft", id)?;
        self.db.execute("DELETE FROM shaft_vertex WHERE shaft=?1", [id])?;
        self.db.execute("DELETE FROM shaft WHERE id=?1", [id])?;
        self.undo(step);
        Ok(())
    }

    /// A well id is never given twice, even after its shaft was deleted (SQLite would reuse it).
    fn add_shaft(&mut self, s: &ShaftSpec, h: Host, margin: f64, ceiling: bool) -> Result<i64, Error> {
        let key = Value::Text(WELL_LAST.into());
        let meta = Inv::default()
            .sql("DELETE FROM meta WHERE key=?1", vec![key.clone()])
            .restore_where(self.db, "meta", "key=?1", &[key])?;
        let id: i64 = self.db.query_row(
            "SELECT 1+MAX((SELECT COALESCE(MAX(id),0) FROM shaft), COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key=?1),0))",
            [WELL_LAST],
            |r| r.get(0),
        )?;
        self.db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)", params![WELL_LAST, id])?;
        self.undo(meta);
        crate::shafts::write_shaft(self.db, s, Some(id))?;
        self.undo(Inv::default().delete("shaft_vertex", "shaft", id).delete("shaft", "id", id));
        self.mark(id, h, margin, ceiling)?;
        Ok(id)
    }

    /// The place of shaft `old` in a group and its pin go to the shaft cut in its stead.
    fn hand_over(&mut self, old: i64, new: Option<i64>) -> Result<(), Error> {
        for table in ["group_member", "el_pin"] {
            let args = [Value::Integer(old)];
            let mut step = Inv::default();
            if let Some(n) = new {
                step = step.sql(&format!("DELETE FROM {table} WHERE kind='shaft' AND ref=?1"), vec![Value::Integer(n)]);
            }
            let step = step.restore_where(self.db, table, "kind='shaft' AND ref=?1", &args)?;
            match new {
                Some(n) => self.db.execute(&format!("UPDATE {table} SET ref=?2 WHERE kind='shaft' AND ref=?1"), [old, n])?,
                None => self.db.execute(&format!("DELETE FROM {table} WHERE kind='shaft' AND ref=?1"), [old])?,
            };
            self.undo(step);
        }
        Ok(())
    }

    /// Brings the shafts `own` of `h` to `plan`; the shafts it made.
    fn apply(&mut self, h: Host, margin: f64, own: &[&Link], plan: &Plan) -> Result<Vec<i64>, Error> {
        let gone: Vec<&Link> = own.iter().copied().filter(|l| !plan.kept.contains(&l.shaft)).collect();
        let made: Vec<i64> =
            plan.new.iter().map(|(s, ceiling)| self.add_shaft(s, h, margin, *ceiling)).collect::<Result<_, _>>()?;
        let heirs = self.heirs(&gone, plan)?;
        for (l, heir) in gone.iter().zip(heirs) {
            self.hand_over(l.shaft, heir.map(|i| made[i]))?;
            self.drop_shaft(l.shaft)?;
        }
        Ok(made)
    }

    /// Which of `plan.new` stands for each shaft of `gone`: a floor for a floor and a ceiling for a
    /// ceiling, first those on the same level, the nearest in height, in the order they were cut.
    fn heirs(&self, gone: &[&Link], plan: &Plan) -> Result<Vec<Option<usize>>, Error> {
        let mut pairs = vec![];
        for (g, l) in gone.iter().enumerate() {
            let (level, base): (i64, f64) = self
                .db
                .prepare_cached("SELECT level, base_offset FROM shaft WHERE id=?1")?
                .query_row([l.shaft], |r| Ok((r.get(0)?, r.get(1)?)))?;
            for (n, (s, _)) in plan.new.iter().enumerate().filter(|x| x.1 .1 == l.ceiling) {
                let off = ((s.base_offset - base).abs() * 1e4).round() as i64;
                pairs.push((s.level != level, off, g, n));
            }
        }
        pairs.sort_unstable();
        let mut out = vec![None; gone.len()];
        for (.., g, n) in pairs {
            if out[g].is_none() && !out.contains(&Some(n)) {
                out[g] = Some(n);
            }
        }
        Ok(out)
    }
}

/// Pass of `Model::op`: every well follows its stair or ramp and what stands over it. `clear`: the
/// headroom of the project when it was asked for. True when a shaft came or went.
pub(crate) fn after_op(db: &Connection, rows: &Rows, clear: Option<f64>, inv: Inv) -> Result<(Inv, bool), Error> {
    if rows.is_empty() && clear.is_none() {
        return Ok((inv, false));
    }
    if !any(db)? {
        return Ok((inv, false));
    }
    let mut w = Writer { db, inv: Inv::default() };
    let mut changed = false;
    let mut ls = links(db)?;
    for l in ls.iter().filter(|l| l.fresh && l.alive) {
        w.mark(l.shaft, l.host, l.margin, l.ceiling)?;
    }
    // a well a hand deletes stays shut; one that went with its storey is no decision about it
    let gone = rows.get("shaft");
    for l in ls.iter().filter(|l| !l.alive && gone.is_some_and(|g| g.contains(&l.shaft))) {
        if l.host.exists(db)? && !storey_gone(db, l.shaft, &inv)? {
            if let Some(mut st) = state(db, l.host, &ls)? {
                st.off = true;
                w.set_state(l.host, &st)?;
            }
        }
        w.clear_rows("stair_well", l.shaft)?;
    }
    ls = links(db)?;
    ls.retain(|l| l.alive);
    let mut hosts = stated(db)?;
    hosts.extend(ls.iter().map(|l| l.host));
    let mut live = vec![];
    for h in hosts {
        if h.exists(db)? {
            let Some(old) = state(db, h, &ls)? else { continue };
            let mut st = old.clone();
            st.clear = clear.or(st.clear);
            if let Some(only) = &mut st.only {
                // a later slab may get the id of a deleted one
                if rows.contains_key("slab") {
                    let mut q = db.prepare_cached("SELECT EXISTS(SELECT 1 FROM slab WHERE id=?1)")?;
                    let mut left = BTreeSet::new();
                    for &s in only.iter() {
                        if q.query_row([s], |r| r.get::<_, bool>(0))? {
                            left.insert(s);
                        }
                    }
                    *only = left;
                }
            }
            if st != old {
                w.set_state(h, &st)?;
            }
            if !st.off {
                live.push((h, st, h.origins(db, &inv)?));
            }
            continue;
        }
        // the well goes with its stair, unless a hand has changed it
        let kept = state(db, h, &ls)?.is_some_and(|s| s.off);
        let origins = h.origins(db, &inv)?;
        for l in ls.iter().filter(|l| l.host == h) {
            if !kept && untouched(db, l, &origins)? {
                w.hand_over(l.shaft, None)?;
                w.drop_shaft(l.shaft)?;
                changed = true;
            } else {
                w.clear_rows("stair_well", l.shaft)?;
            }
        }
        w.clear_rows(h.state(), h.id)?;
    }
    if rows.is_empty() || live.is_empty() {
        return Ok((w.inv.then(inv), changed));
    }
    let bodies = bodies(db)?;
    // again while one well leaves open what another was covered by
    for pass in 0..3 {
        if pass > 0 {
            ls = links(db)?;
            ls.retain(|l| l.alive);
        }
        let mut moved = false;
        for (h, st, origins) in &live {
            let own: Vec<&Link> = ls.iter().filter(|l| l.host == *h).collect();
            // a stair that cannot be laid out now keeps the well it had
            let Ok(climb) = climb(db, *h) else { continue };
            let mut edited = false;
            for l in &own {
                edited |= !untouched(db, l, origins)?;
            }
            if edited {
                continue;
            }
            let ids: Vec<i64> = own.iter().map(|l| l.shaft).collect();
            let plan = plan(db, &climb, st, &ids, &bodies)?;
            if !plan.new.is_empty() || plan.kept.len() < ids.len() {
                w.apply(*h, st.margin, &own, &plan)?;
                moved = true;
            }
            let Some(o) = h.origin(db)? else { continue };
            for l in own.iter().filter(|l| plan.kept.contains(&l.shaft)) {
                let stale = l.span.is_none() || (l.outline.unwrap_or(0.0) - outline_mark(db, l.shaft, o)?).abs() > 1e-9;
                if stale {
                    w.mark(l.shaft, *h, l.margin, l.ceiling)?;
                }
            }
        }
        changed |= moved;
        if !moved {
            break;
        }
    }
    Ok((w.inv.then(inv), changed))
}

fn storey_gone(db: &Connection, shaft: i64, inv: &Inv) -> Result<bool, Error> {
    let mut q = db.prepare_cached("SELECT EXISTS(SELECT 1 FROM level WHERE id=?1)")?;
    for r in inv.old_rows("shaft", shaft, &["level"]) {
        if let [Value::Integer(level)] = r[..] {
            if !q.query_row([level], |r| r.get::<_, bool>(0))? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn any(db: &Connection) -> Result<bool, Error> {
    if crate::WELL_PASS_OFF.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(false);
    }
    let sql = "SELECT EXISTS(SELECT 1 FROM prop WHERE kind='well_stair') OR EXISTS(SELECT 1 FROM prop WHERE kind='well_ramp') \
               OR EXISTS(SELECT 1 FROM prop WHERE kind='stair_well')";
    Ok(db.prepare_cached(sql)?.query_row([], |r| r.get(0))?)
}

/// The id here of a row of a merged file; None for a new row the merge left out, whose number may
/// be that of another element here.
fn id_here(db: &Connection, table: &str, their: i64) -> Result<Option<i64>, Error> {
    let sql = "SELECT COALESCE((SELECT mine FROM temp.mg_map WHERE tbl=?1 AND their=?2), \
               CASE WHEN EXISTS(SELECT 1 FROM temp.mg_add WHERE tbl=?1 AND their=?2) THEN NULL ELSE ?2 END)";
    Ok(db.prepare_cached(sql)?.query_row(params![table, their], |r| r.get(0))?)
}

/// The host `h` of a merged file as it is here, None when it is not.
fn host_here(db: &Connection, h: Host) -> Result<Option<Host>, Error> {
    let Some(id) = id_here(db, h.table, h.id)? else { return Ok(None) };
    let here = Host { table: h.table, id };
    Ok(here.exists(db)?.then_some(here))
}

/// [`state`] of a merged file with the slab ids of this one.
fn state_here(db: &Connection, from: &Connection, h: Host, ls: &[Link]) -> Result<Option<State>, Error> {
    let mut st = state(from, h, ls)?;
    if let Some(only) = st.as_mut().and_then(|s| s.only.as_mut()) {
        *only = only.iter().filter_map(|&s| id_here(db, "slab", s).transpose()).collect::<Result<_, _>>()?;
    }
    Ok(st)
}

/// Whether the shafts of the well of `here` are others than those `h` had in the base of a merge.
fn moved(db: &Connection, here: Host, mine: &[Link], h: Host, based: &[Link]) -> Result<bool, Error> {
    let had: BTreeSet<i64> = based
        .iter()
        .filter(|l| l.host == h)
        .filter_map(|l| id_here(db, "shaft", l.shaft).transpose())
        .collect::<Result<_, _>>()?;
    let has: BTreeSet<i64> = mine.iter().filter(|l| l.host == here).map(|l| l.shaft).collect();
    Ok(had != has)
}

/// Wells after a merge wrote its rows, while its id tables are there: a well that arrived follows
/// the stair it was cut for, under the id that stair has here. `their`, `base`: the merged files.
pub(crate) fn merged(db: &Connection, their: &Path, base: &Path, inv: Inv) -> Result<Inv, Error> {
    let open = |p: &Path| Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY);
    let (their, base) = (open(their)?, open(base)?);
    if !any(db)? && !any(&their)? {
        return Ok(inv);
    }
    let mut w = Writer { db, inv: Inv::default() };
    let (mine, theirs, based) = (links(db)?, links(&their)?, links(&base)?);
    for h in stated(&their)?.into_iter().chain(theirs.iter().map(|l| l.host)).collect::<BTreeSet<_>>() {
        let Some(here) = host_here(db, h)? else { continue };
        let Some(mut new) = state_here(db, &their, h, &theirs)? else { continue };
        if let Some(old) = state(db, here, &mine)? {
            let was = state_here(db, &base, h, &based)?;
            // any edit stores the headroom in a file from before it was kept: no decision about the well
            if was.as_ref().map_or(true, |b| b.clear != old.clear) {
                new.clear = old.clear.or(new.clear);
            }
            let kept_as = |s: &State| State { clear: None, ..s.clone() };
            let same = was.as_ref().map(kept_as) == Some(kept_as(&old));
            // changed on both sides: mine stays, and so does a well shut there that moved here
            if !same || new.off && moved(db, here, &mine, h, &based)? {
                new = State { clear: new.clear, ..old.clone() };
            }
            if new == old {
                continue;
            }
        }
        w.set_state(here, &new)?;
    }
    // the merge took these shafts away: no hand did
    for l in mine.iter().filter(|l| !l.alive) {
        w.clear_rows("stair_well", l.shaft)?;
    }
    let mut st = db.prepare(
        "SELECT their FROM temp.mg_add WHERE tbl='shaft' UNION SELECT b FROM temp.mg_ch WHERE tbl='shaft' AND act IN (?1,?2)",
    )?;
    let came: Vec<i64> = st
        .query_map([crate::merge::TAKE, crate::merge::RESTORE], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in came {
        let Some(shaft) = id_here(db, "shaft", id)? else { continue };
        if !Host::exists(Host { table: "shaft", id: shaft }, db)? {
            continue;
        }
        let Some(l) = theirs.iter().find(|l| l.shaft == id) else {
            // the user's own there
            w.clear_rows("stair_well", shaft)?;
            continue;
        };
        let origins: Vec<V2> = l.host.origin(&their)?.into_iter().collect();
        let as_cut = l.fresh || untouched(&their, l, &origins)?;
        let off = |s: Option<State>| s.is_some_and(|s| s.off);
        let mut here = host_here(db, l.host)?;
        if let (Some(h), true) = (here, as_cut) {
            // shut here
            if off(state(db, h, &mine)?) && !off(state(&their, l.host, &theirs)?) {
                here = None;
            }
        }
        if let Some(h) = here {
            w.clear_rows("stair_well", shaft)?;
            w.link(shaft, h, l, as_cut)?;
        } else if as_cut {
            w.hand_over(shaft, None)?;
            w.drop_shaft(shaft)?;
        } else {
            w.clear_rows("stair_well", shaft)?;
        }
    }
    Ok(w.inv.then(inv))
}

/// Table of a clipboard snapshot with the wells of its stairs and ramps: what they are kept as
/// (`ref` 0, or the slab of `slab`), and the shafts of the snapshot that are theirs (`shaft`, in a
/// ceiling `ceiling`, or `hand` when a hand has changed the well).
pub(crate) const CLIPPED: &str = "stair_well";
const CLIP_COLS: [&str; 5] = ["host", "id", "key", "ref", "value"];

/// The wells of the hosts in `of`; `with` tells the slabs and shafts taken along.
pub(crate) fn clipped(db: &Connection, of: &[(&str, i64)], with: impl Fn(&str, i64) -> bool) -> Result<ClipRows, Error> {
    let mut out = ClipRows { cols: CLIP_COLS.map(String::from).to_vec(), rows: vec![] };
    let hosts: BTreeSet<Host> = of.iter().filter_map(|&(t, id)| Host::of(t, id)).collect();
    if hosts.is_empty() || !any(db)? {
        return Ok(out);
    }
    let ls = links(db)?;
    for h in hosts {
        let Some(st) = state(db, h, &ls)? else { continue };
        let mut add = |key: &str, id: i64, v: f64| {
            let text = |s: &str| Value::Text(s.into());
            out.rows.push(vec![text(h.table), Value::Integer(h.id), text(key), Value::Integer(id), Value::Real(v)]);
        };
        let own: Vec<&Link> = ls.iter().filter(|l| l.host == h && l.alive).collect();
        let origins: Vec<V2> = h.origin(db)?.into_iter().collect();
        let mut off = st.off;
        for l in &own {
            off |= !(l.fresh || untouched(db, l, &origins)?);
        }
        add("margin", 0, st.margin);
        if let Some(c) = st.clear {
            add("clear", 0, c);
        }
        if off {
            add("off", 0, 1.0);
            for l in own.iter().filter(|l| with("shaft", l.shaft)) {
                add("hand", l.shaft, 1.0);
            }
            continue;
        }
        if let Some(only) = &st.only {
            // away from all the slabs it was kept to, a copy is opened as any stair is
            let mut there = only.iter().filter(|&&s| with("slab", s)).peekable();
            if only.is_empty() || there.peek().is_some() {
                add("only", 0, 1.0);
            }
            for &s in there {
                add("slab", s, 1.0);
            }
        }
        for l in own.iter().filter(|l| with("shaft", l.shaft)) {
            add(if l.ceiling { "ceiling" } else { "shaft" }, l.shaft, l.margin);
        }
    }
    Ok(out)
}

/// Wells of the elements placed from a snapshot, in a batch that undoes new `prop` rows itself:
/// each keeps its well as the source does, and the shafts placed with it are its own.
/// `at`: the element a row of the snapshot became.
pub(crate) fn placed(
    db: &Connection,
    snaps: &mut Snapshots,
    clip: &ClipRows,
    at: impl Fn(&str, i64) -> Option<i64>,
) -> Result<(), Error> {
    if clip.cols != CLIP_COLS {
        return Ok(());
    }
    let w = Writer { db, inv: Inv::default() };
    for of in clip.rows.chunk_by(|a, b| a[..2] == b[..2]) {
        let [Value::Text(table), Value::Integer(old)] = &of[0][..2] else { continue };
        let Some(h) = at(table, *old).and_then(|id| Host::of(table, id)) else { continue };
        let rows: Vec<(&str, i64, f64)> = of
            .iter()
            .filter_map(|r| match &r[2..] {
                [Value::Text(k), Value::Integer(id), v] => Some((k.as_str(), *id, real(v)?)),
                _ => None,
            })
            .collect();
        let shafts: Vec<(i64, f64, bool)> = rows
            .iter()
            .filter(|r| matches!(r.0, "shaft" | "ceiling"))
            .filter_map(|r| Some((at("shaft", r.1)?, r.2, r.0 == "ceiling")))
            .collect();
        let has = |key: &str| rows.iter().any(|r| r.0 == key);
        let by_hand = rows.iter().any(|r| r.0 == "hand" && at("shaft", r.1).is_some());
        // an instance of a group decides itself about a well that is not part of the group
        let off = state(db, h, &[])?.map_or(has("off"), |s| by_hand || s.off && shafts.is_empty());
        snaps.save(db, "prop", "ref", h.id)?;
        db.execute("DELETE FROM prop WHERE kind=?1 AND ref=?2", params![h.state(), h.id])?;
        for &(key, id, v) in &rows {
            match key {
                "margin" | "clear" | "only" => w.put(h.state(), h.id, key, v)?,
                "slab" => {
                    if let Some(s) = at("slab", id) {
                        w.put(h.state(), h.id, &format!("slab:{s}"), v)?;
                    }
                }
                _ => {}
            }
        }
        if off {
            w.put(h.state(), h.id, "off", 1.0)?;
        }
        for (shaft, margin, ceiling) in shafts {
            snaps.save(db, "prop", "ref", shaft)?;
            db.execute("DELETE FROM prop WHERE kind='stair_well' AND ref=?1", [shaft])?;
            let l = Link { shaft, host: h, margin, outline: None, span: None, ceiling, fresh: true, alive: true };
            w.link(shaft, h, &l, true)?;
        }
    }
    Ok(())
}

/// [`clipped`] and [`placed`] for copies made in one batch.
pub(crate) fn copied(db: &Connection, snaps: &mut Snapshots, pairs: &[(&str, i64, i64)]) -> Result<(), Error> {
    let to: HashMap<(&str, i64), i64> = pairs.iter().map(|p| ((p.0, p.1), p.2)).collect();
    let of: Vec<(&str, i64)> = to.keys().copied().collect();
    let clip = clipped(db, &of, |t, id| to.contains_key(&(t, id)))?;
    placed(db, snaps, &clip, |t, id| to.get(&(t, id)).copied())
}

/// Slab `new` was split off slab `old`, in a batch that undoes new `prop` rows itself: a well kept
/// to the one is kept to both.
pub(crate) fn slab_split(db: &Connection, old: i64, new: i64) -> Result<(), Error> {
    db.execute(
        "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) SELECT kind,ref,?2,value,unit FROM prop \
         WHERE kind IN ('well_stair','well_ramp') AND key=?1",
        params![format!("slab:{old}"), format!("slab:{new}")],
    )?;
    Ok(())
}

impl Model {
    /// The headroom wells are cut for, when an operation `kind` has to know it: country rules are
    /// too slow to read for every edit, so each well stores the number it was cut with.
    pub(crate) fn well_headroom(&self, kind: &str) -> Result<Option<f64>, Error> {
        if !any(&self.db)? {
            return Ok(None);
        }
        let mut wanted = matches!(kind, "stair_edit" | "ramp_edit" | "level_edit");
        if !wanted {
            let sql = "SELECT EXISTS(SELECT 1 FROM prop p JOIN shaft s ON s.id=p.ref WHERE p.kind='stair_well' \
                       AND p.key IN ('stair','ramp') AND NOT EXISTS(SELECT 1 FROM prop c WHERE c.kind='well_'||p.key \
                       AND c.ref=CAST(p.value AS INTEGER) AND c.key='clear'))";
            wanted = self.db.prepare_cached(sql)?.query_row([], |r| r.get(0))?;
        }
        if !wanted {
            return Ok(None);
        }
        Ok(Some(self.stair_norm("")?.headroom_min.unwrap_or(CLEAR)))
    }

    /// Whether an operation `kind` that otherwise changes no derived quantity can move a well, and
    /// with it the area of the slabs.
    pub(crate) fn moves_wells(&self, kind: &str) -> Result<bool, Error> {
        let can = ["ramp_", "array_", "distribute_", "group_", "elem_type_", "option_", "ai_revert"];
        Ok(can.iter().any(|p| kind.starts_with(p)) && any(&self.db)?)
    }

    /// Whether a shaft of the stair's well is no longer what it was cut as, or was deleted.
    pub(crate) fn stair_well_edited(&self, stair: i64) -> Result<bool, Error> {
        let h = Host::stair(stair);
        let ls = links(&self.db)?;
        if state(&self.db, h, &ls)?.is_some_and(|s| s.off) {
            return Ok(true);
        }
        let origins: Vec<V2> = h.origin(&self.db)?.into_iter().collect();
        for l in ls.iter().filter(|l| l.host == h && l.alive) {
            if !untouched(&self.db, l, &origins)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `but`: slabs their maker opens; the well is then kept to the slabs it is cut in now.
    pub(super) fn cut_well(&mut self, h: Host, margin: f64, but: Option<&[i64]>) -> Result<Vec<i64>, Error> {
        if !(margin.is_finite() && margin >= 0.0) {
            return Err(Error::Invalid("stair well: margin must be 0 or more".into()));
        }
        let climb = climb(&self.db, h)?;
        let clear = self.stair_norm("")?.headroom_min.unwrap_or(CLEAR);
        let ls = links(&self.db)?;
        let origins: Vec<V2> = h.origin(&self.db)?.into_iter().collect();
        let mut own = vec![];
        for l in ls.iter().filter(|l| l.host == h && l.alive) {
            if !untouched(&self.db, l, &origins)? {
                // a well changed by hand stays; what it leaves closed is cut beside it
                own.clear();
                break;
            }
            own.push(l);
        }
        let bodies = bodies(&self.db)?;
        let mut st = State { margin, clear: Some(clear), off: false, only: None };
        if let Some(but) = but {
            st.only = Some(bodies.iter().filter(|b| !b.ceiling && !but.contains(&b.id)).map(|b| b.id).collect());
        }
        let ids: Vec<i64> = own.iter().map(|l| l.shaft).collect();
        let plan = plan(&self.db, &climb, &st, &ids, &bodies)?;
        if but.is_some() {
            if plan.slabs.is_empty() && own.is_empty() {
                return Ok(vec![]);
            }
            st.only = Some(plan.slabs.clone());
        }
        let shut = plan.new.is_empty() && plan.kept.len() == own.len();
        if shut && state(&self.db, h, &ls)?.as_ref() == Some(&st) {
            return Ok(vec![]);
        }
        let kind = match (shut, h.table) {
            (false, _) => "shaft_add",
            (true, "ramp") => "ramp_edit",
            (true, _) => "stair_edit",
        };
        self.op(kind, |db| {
            let mut w = Writer { db, inv: Inv::default() };
            w.set_state(h, &st)?;
            let ids = w.apply(h, margin, &own, &plan)?;
            let first = ids.first().copied().unwrap_or(h.id);
            Ok((ids, first, w.inv))
        })
    }
}
