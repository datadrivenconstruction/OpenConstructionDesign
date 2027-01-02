// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Whether what a paste makes already stands there: for every new element an older one of the same
//! type, size, level and place. Run on the rows the paste has just written, before it is kept.
use ddc_model::{Error, Model};
use rusqlite::types::Value;
use rusqlite::Connection;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

type Item = (String, i64);
/// Elements one table has, sorted by the first coordinate.
type Rows = Vec<(f64, i64, Vec<Value>)>;

/// Nearer than this is one place, m.
const NEAR: f64 = 1e-6;

/// Names a copy gets anew: they say nothing about the element.
const LABELS: [&str; 4] = ["id", "name", "number", "mark"];

fn table_name(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn columns(db: &Connection, t: &str) -> rusqlite::Result<Vec<String>> {
    db.prepare(&format!("PRAGMA table_info(\"{t}\")"))?.query_map([], |r| r.get(1))?.collect()
}

/// The rows that hold the shape of an element of `t`: their table, its reference and columns.
fn shape_table(t: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match t {
        "wall" => ("wall_profile", "wall", "data"),
        "slab" => ("slab_vertex", "slab", "ring, x, y"),
        "roof" => ("roof_vertex", "roof", "x, y, slope, overhang"),
        "ceiling" => ("ceiling_vertex", "ceiling", "ring, x, y"),
        "shaft" => ("shaft_vertex", "shaft", "x, y"),
        "raft" => ("raft_vertex", "raft", "x, y"),
        "railing" => ("railing_vertex", "railing", "x, y, z"),
        "beam_system" => ("beam_system_vertex", "sys", "ring, x, y"),
        "toposolid" => ("topo_point", "topo", "x, y, z"),
        "d_polyline" => ("d_vertex", "polyline", "x, y, bulge"),
        _ => return None,
    })
}

struct Table {
    name: String,
    cols: Vec<String>,
    /// What is read of a row: bodies only by their length.
    list: String,
    blobs: Vec<String>,
    /// The older elements, unless they are looked up by their host.
    old: Rows,
    new: HashMap<i64, Vec<Value>>,
    key: Option<usize>,
    /// Column of the wall that holds the element: a door has no level and no place of its own.
    host: Option<usize>,
    by_host: HashMap<i64, Rows>,
    /// First bytes of the bodies already looked at.
    heads: HashMap<i64, Vec<Value>>,
    /// Query of the shape rows of one element, when the project has such a table.
    shape: Option<String>,
}

fn place(row: &[Value], key: Option<usize>) -> f64 {
    match key.map(|k| &row[k]) {
        Some(Value::Real(x)) => *x,
        Some(Value::Integer(x)) => *x as f64,
        _ => 0.0,
    }
}

impl Table {
    fn read(db: &Connection, t: &str, made: &HashSet<i64>) -> rusqlite::Result<Self> {
        let info: Vec<(String, String, bool)> = db
            .prepare(&format!("PRAGMA table_info(\"{t}\")"))?
            .query_map([], |r| Ok((r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let blob = |x: &&(String, String, bool)| x.1.eq_ignore_ascii_case("BLOB");
        let read = |x: &(String, String, bool)| if blob(&x) { format!("length(\"{}\")", x.0) } else { format!("\"{}\"", x.0) };
        let list = info.iter().map(read).collect::<Vec<_>>().join(", ");
        let blobs = info.iter().filter(blob).map(|x| x.0.clone()).collect();
        let held = info.iter().any(|x| x.0 == "wall" && x.2);
        let cols: Vec<String> = info.into_iter().map(|x| x.0).collect();
        let at = |c: &str| cols.iter().position(|x| x == c);
        let leveled = at("level").is_some();
        let mut out = Self {
            name: t.to_string(),
            key: ["ax", "x", "px"].iter().find_map(|k| at(k)),
            host: at("wall").filter(|_| held && !leveled),
            list,
            blobs,
            old: vec![],
            new: HashMap::new(),
            by_host: HashMap::new(),
            heads: HashMap::new(),
            shape: None,
            cols,
        };
        for &n in made {
            let rows = out.rows(db, "id=?1", n)?;
            out.new.extend(rows.into_iter().map(|r| (r.1, r.2)));
        }
        if out.host.is_none() {
            // a paste gives the highest numbers: only the levels it reached are read
            let near = if leveled {
                format!("id<?1 AND (level IS NULL OR level IN (SELECT level FROM \"{t}\" WHERE id>=?1))")
            } else {
                "id<?1".to_string()
            };
            out.old = out.rows(db, &near, made.iter().min().copied().unwrap_or(0))?;
        }
        if let Some((s, by, what)) = shape_table(t) {
            let have = columns(db, s)?;
            let what: Vec<&str> = what.split(", ").filter(|c| have.iter().any(|h| h == c)).collect();
            if !what.is_empty() {
                out.shape = Some(format!("SELECT {} FROM {s} WHERE {by}=?1 ORDER BY rowid", what.join(", ")));
            }
        }
        Ok(out)
    }

    fn rows(&self, db: &Connection, when: &str, arg: i64) -> rusqlite::Result<Rows> {
        let id = self.cols.iter().position(|c| c == "id").unwrap_or(0);
        let mut st = db.prepare_cached(&format!("SELECT {} FROM \"{}\" WHERE {when}", self.list, self.name))?;
        let mut q = st.query([arg])?;
        let mut out = vec![];
        while let Some(r) = q.next()? {
            let row = (0..self.cols.len()).map(|i| r.get(i)).collect::<rusqlite::Result<Vec<Value>>>()?;
            out.push((place(&row, self.key), r.get(id)?, row));
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(out)
    }

    /// Reads the older elements of the wall that holds the new element `id`: the wall itself, or
    /// the one that stands in the place of a new wall; None while that one is not found.
    fn read_host(&mut self, db: &Connection, id: i64, made: &HashSet<Item>, pairs: &Pairs) -> rusqlite::Result<Option<i64>> {
        let Some(Value::Integer(w)) = self.host.and_then(|h| self.new.get(&id).map(|r| r[h].clone())) else {
            return Ok(None);
        };
        let new = made.contains(&("wall".to_string(), w));
        let Some(w) = (if new { pairs.old("wall", w) } else { Some(w) }) else { return Ok(None) };
        let seen = self.by_host.contains_key(&w);
        if !seen {
            let mut rows = self.rows(db, "wall=?1", w)?;
            rows.retain(|r| !self.new.contains_key(&r.1));
            self.by_host.insert(w, rows);
        }
        Ok(Some(w))
    }

    fn shape(&self, db: &Connection, id: i64) -> rusqlite::Result<Vec<Value>> {
        let Some(sql) = &self.shape else { return Ok(vec![]) };
        let mut st = db.prepare_cached(sql)?;
        let n = st.column_count();
        let mut q = st.query([id])?;
        let mut out = vec![];
        while let Some(r) = q.next()? {
            for i in 0..n {
                out.push(r.get(i)?);
            }
        }
        Ok(out)
    }

    fn head(&mut self, db: &Connection, id: i64) -> rusqlite::Result<Vec<Value>> {
        if let Some(h) = self.heads.get(&id) {
            return Ok(h.clone());
        }
        let list = self.blobs.iter().map(|c| format!("substr(\"{c}\",1,64)")).collect::<Vec<_>>().join(", ");
        let h = db
            .prepare_cached(&format!("SELECT {list} FROM \"{}\" WHERE id=?1", self.name))?
            .query_row([id], |r| (0..self.blobs.len()).map(|i| r.get(i)).collect::<rusqlite::Result<Vec<Value>>>())?;
        self.heads.insert(id, h.clone());
        Ok(h)
    }

    /// The bodies of two rows that are alike otherwise: by the first bytes, then whole.
    fn same_bodies(&mut self, db: &Connection, a: i64, b: i64) -> rusqlite::Result<bool> {
        if self.blobs.is_empty() {
            return Ok(true);
        }
        let (x, y) = (self.head(db, a)?, self.head(db, b)?);
        if !self.near(&x, &y) {
            return Ok(false);
        }
        let list = self.blobs.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
        let mut st = db.prepare_cached(&format!("SELECT {list} FROM \"{}\" WHERE id=?1", self.name))?;
        let mut whole = |id: i64| {
            st.query_row([id], |r| (0..self.blobs.len()).map(|i| r.get(i)).collect::<rusqlite::Result<Vec<Value>>>())
        };
        let (x, y) = (whole(a)?, whole(b)?);
        Ok(self.near(&x, &y))
    }

    /// Coordinates are compared as numbers, anything else byte by byte.
    fn near(&self, a: &[Value], b: &[Value]) -> bool {
        let num = |c: &[u8]| c.try_into().map_or(f64::NAN, f64::from_le_bytes);
        self.blobs.iter().zip(a.iter().zip(b)).all(|(c, (a, b))| match (a, b) {
            (Value::Blob(p), Value::Blob(q)) if p != q && c == "positions" => {
                p.len() == q.len() && p.chunks_exact(8).zip(q.chunks_exact(8)).all(|(p, q)| (num(p) - num(q)).abs() < NEAR)
            }
            _ => a == b,
        })
    }
}

/// New elements with the older ones that stand in their places, by the new number.
#[derive(Default)]
struct Pairs(HashMap<i64, Vec<(String, i64)>>);

impl Pairs {
    fn add(&mut self, new: &Item, old: i64) {
        self.0.entry(new.1).or_default().push((new.0.clone(), old));
    }

    fn old(&self, kind: &str, new: i64) -> Option<i64> {
        self.0.get(&new)?.iter().find(|x| x.0 == kind).map(|x| x.1)
    }

    /// `a` and `b` name one thing: the same row, or a new element of a kind `of` and the old one there.
    fn one(&self, a: i64, b: i64, of: impl Fn(&str) -> bool) -> bool {
        a == b || self.0.get(&a).is_some_and(|v| v.iter().any(|(k, old)| *old == b && of(k)))
    }
}

/// Which older elements are there for a paste: built and not demolished in the current phase, and
/// of the main model or of the same option.
struct There {
    phases: Vec<i64>,
    now: Option<usize>,
    options: bool,
}

impl There {
    fn read(m: &Model) -> Result<Self, Error> {
        let phases: Vec<i64> = m.phases()?.iter().map(|p| p.id).collect();
        let cur = m.current_phase()?;
        Ok(Self { now: phases.iter().position(|p| *p == cur), phases, options: !columns(m.sql(), "option_member")?.is_empty() })
    }

    fn option(&self, m: &Model, kind: &str, id: i64) -> Result<Option<i64>, Error> {
        if !self.options {
            return Ok(None);
        }
        let mut st = m.sql().prepare_cached("SELECT option_id FROM option_member WHERE kind=?1 AND ref=?2")?;
        let mut q = st.query(rusqlite::params![kind, id])?;
        Ok(match q.next()? {
            Some(r) => Some(r.get(0)?),
            None => None,
        })
    }

    fn holds(&self, m: &Model, kind: &str, new: i64, old: i64) -> Result<bool, Error> {
        let of = self.option(m, kind, old)?;
        if of.is_some() && of != self.option(m, kind, new)? {
            return Ok(false);
        }
        let e = m.element_phase(kind, old)?;
        let at = |p: i64| self.phases.iter().position(|x| *x == p);
        let gone = e.demolished.and_then(at).is_some_and(|d| Some(d) <= self.now);
        Ok(!gone && at(e.created) <= self.now)
    }
}

/// Column `c` refers to elements of table `t`: `wall`, `host_wall`, or any under a kind column.
fn refers(c: &str, t: &str) -> bool {
    c == t || c.strip_suffix(t).is_some_and(|x| x.ends_with('_')) || matches!(c, "host" | "ref" | "ref_a" | "ref_b" | "topo" | "taper")
}

/// Numbers and the text between them.
fn split(s: &str) -> (Vec<&str>, Vec<&str>) {
    let digit = |c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E');
    let (mut nums, mut rest, mut from) = (vec![], vec![], 0);
    while from < s.len() {
        let tail = &s[from..];
        let start = tail.find(|c: char| c.is_ascii_digit() || c == '-').unwrap_or(tail.len());
        rest.push(&tail[..start]);
        let num = &tail[start..];
        let end = num.find(|c| !digit(c)).unwrap_or(num.len());
        if !num.is_empty() {
            nums.push(&num[..end]);
        }
        from += start + end;
    }
    (nums, rest)
}

fn same_text(a: &str, b: &str, pairs: &Pairs) -> bool {
    if a == b {
        return true;
    }
    let ((na, ra), (nb, rb)) = (split(a), split(b));
    let same = |x: &str, y: &str| match (x.parse::<i64>(), y.parse::<i64>()) {
        (Ok(p), Ok(q)) => pairs.one(p, q, |_| true),
        // num-lint: stored text, point decimals
        _ => x == y || matches!((x.parse::<f64>(), y.parse::<f64>()), (Ok(p), Ok(q)) if (p - q).abs() < NEAR),
    };
    ra == rb && na.len() == nb.len() && na.iter().zip(&nb).all(|(x, y)| same(x, y))
}

fn same_value(c: &str, a: &Value, b: &Value, pairs: &Pairs) -> bool {
    match (a, b) {
        (Value::Integer(p), Value::Integer(q)) => pairs.one(*p, *q, |t| refers(c, t)),
        (Value::Real(p), Value::Real(q)) => (p - q).abs() < NEAR,
        (Value::Text(p), Value::Text(q)) => same_text(p, q, pairs),
        _ => a == b,
    }
}

/// The older element that stands where `x` does and is the same.
fn twin(m: &Model, t: &mut Table, x: &Item, made: &HashSet<Item>, pairs: &Pairs, there: &There) -> Result<Option<i64>, Error> {
    let (db, id) = (m.sql(), x.1);
    let Some(row) = t.new.get(&id).cloned() else { return Ok(None) };
    let host = t.read_host(db, id, made, pairs)?;
    let old: &[(f64, i64, Vec<Value>)] = match host {
        Some(w) => t.by_host.get(&w).map_or(&[][..], |v| v.as_slice()),
        None => &t.old,
    };
    let at = place(&row, t.key);
    let from = old.partition_point(|o| o.0 < at - NEAR);
    let same = |other: &[Value]| {
        t.cols.iter().enumerate().all(|(i, c)| LABELS.contains(&c.as_str()) || same_value(c, &row[i], &other[i], pairs))
    };
    let near = old[from..].iter().take_while(|o| o.0 <= at + NEAR);
    let alike: Vec<i64> = near.filter(|o| same(&o.2)).map(|o| o.1).collect();
    if alike.is_empty() {
        return Ok(None);
    }
    let shape = t.shape(db, id)?;
    for old in alike {
        let other = t.shape(db, old)?;
        let outline = shape.len() == other.len() && shape.iter().zip(&other).all(|(a, b)| same_value("", a, b, pairs));
        if outline && there.holds(m, &x.0, id, old)? && t.same_bodies(db, id, old)? {
            return Ok(Some(old));
        }
    }
    Ok(None)
}

/// Every one of `made` has the same element standing in its place; false when nothing was made.
pub(crate) fn all_stand(m: &Model, made: &[Item]) -> Result<bool, Error> {
    if made.is_empty() || made.iter().any(|x| !table_name(&x.0)) {
        return Ok(false);
    }
    let there = There::read(m)?;
    let all: HashSet<Item> = made.iter().cloned().collect();
    let mut tables: HashMap<&str, Table> = HashMap::new();
    let mut pairs = Pairs::default();
    let mut left: Vec<&Item> = made.iter().collect();
    // what lives in a host or measures others is compared after them
    while !left.is_empty() {
        let mut rest = vec![];
        for &x in &left {
            ddc_geom::cancel::check().map_err(|_| Error::Cancelled)?;
            let t = match tables.entry(x.0.as_str()) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => {
                    let own = made.iter().filter(|y| y.0 == x.0).map(|y| y.1).collect();
                    e.insert(Table::read(m.sql(), &x.0, &own)?)
                }
            };
            match twin(m, t, x, &all, &pairs, &there)? {
                Some(old) => pairs.add(x, old),
                None => rest.push(x),
            }
        }
        if rest.len() == left.len() {
            return Ok(false);
        }
        left = rest;
    }
    Ok(true)
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Real(x) => Some(*x),
        Value::Integer(x) => Some(*x as f64),
        _ => None,
    }
}

/// The point an element is placed by: its own, else the first of its outline or of its body.
fn anchor(db: &Connection, t: &mut Table, id: i64, row: &[Value]) -> rusqlite::Result<Option<(f64, f64)>> {
    let of = |c: &str| number(t.cols.iter().position(|x| x == c).map(|i| &row[i]));
    if let Some(p) = [("ax", "ay"), ("x", "y"), ("px", "py")].iter().find_map(|(x, y)| of(x).zip(of(y))) {
        return Ok(Some(p));
    }
    if let Some(i) = shape_table(&t.name).and_then(|s| s.2.split(", ").position(|c| c == "x")) {
        let v = t.shape(db, id)?;
        return Ok(number(v.get(i)).zip(number(v.get(i + 1))));
    }
    let Some(i) = t.blobs.iter().position(|c| c == "positions") else { return Ok(None) };
    let head = t.head(db, id)?;
    let Some(Value::Blob(b)) = head.get(i) else { return Ok(None) };
    let at = |k: usize| b.get(k..k + 8).and_then(|x| x.try_into().ok()).map(f64::from_le_bytes);
    Ok(at(0).zip(at(8)))
}

/// The first of `shifts` that takes `made` off all that stands there, judged by the points the
/// elements are placed by. The paste itself still has to compare what it lays there.
pub(crate) fn next_free<T>(
    m: &Model,
    made: &[Item],
    mut shifts: impl Iterator<Item = (T, (f64, f64))>,
) -> Result<Option<T>, Error> {
    let stop = || ddc_geom::cancel::check().map_err(|_| Error::Cancelled);
    let (db, there) = (m.sql(), There::read(m)?);
    let mut kinds: HashMap<&str, HashSet<i64>> = HashMap::new();
    for (k, id) in made.iter().filter(|x| table_name(&x.0)) {
        kinds.entry(k.as_str()).or_default().insert(*id);
    }
    // of every kind: the new points and the older ones sorted by x
    type Spot = ((f64, f64), i64);
    let mut spots: Vec<(&str, Vec<Spot>, Vec<Spot>)> = vec![];
    for (kind, ids) in kinds {
        let mut t = Table::read(db, kind, &ids)?;
        if t.host.is_some() {
            continue;
        }
        let (fresh, old) = (std::mem::take(&mut t.new), std::mem::take(&mut t.old));
        let mut read = |rows: Vec<(i64, Vec<Value>)>| -> Result<Vec<Spot>, Error> {
            let mut out = vec![];
            for (id, row) in rows {
                stop()?;
                out.extend(anchor(db, &mut t, id, &row)?.map(|p| (p, id)));
            }
            out.sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
            Ok(out)
        };
        let fresh = read(fresh.into_iter().collect())?;
        spots.push((kind, fresh, read(old.into_iter().map(|o| (o.1, o.2)).collect())?));
    }
    let free = |d: (f64, f64)| -> Result<bool, Error> {
        for (kind, new, old) in &spots {
            for ((x, y), id) in new {
                let (x, y) = (x + d.0, y + d.1);
                let from = old.partition_point(|o| o.0 .0 < x - NEAR);
                let mut held = false;
                for (p, o) in old[from..].iter().take_while(|o| o.0 .0 <= x + NEAR) {
                    held = held || ((p.1 - y).abs() <= NEAR && there.holds(m, kind, *id, *o)?);
                }
                if !held {
                    return Ok(true);
                }
            }
        }
        // nothing has a point: the paste decides
        Ok(spots.iter().all(|s| s.1.is_empty()))
    };
    loop {
        stop()?;
        let Some((t, d)) = shifts.next() else { return Ok(None) };
        if free(d)? {
            return Ok(Some(t));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shape column the project does not have would be left out of the comparison unseen.
    #[test]
    fn every_shape_column_is_in_the_project() {
        let m = Model::open(":memory:").unwrap();
        for t in ["wall", "slab", "roof", "ceiling", "shaft", "raft", "railing", "beam_system", "toposolid", "d_polyline"] {
            let (s, by, what) = shape_table(t).unwrap();
            let have = columns(m.sql(), s).unwrap();
            for c in what.split(", ").chain([by]) {
                assert!(have.iter().any(|h| h == c), "{s}.{c}: {have:?}");
            }
        }
    }
}
