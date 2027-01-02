// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Railings that follow an edge of another element. A host kind offers its edge lines
//! ([`lines`]); a railing names the host, the line and, on request, the part of the line between
//! two anchors. The path in `railing_vertex` is derived: every operation that writes a host
//! re-derives it in the same journal entry, so plans, sections, 3D, quantities and exports read
//! an ordinary path, and one undo takes both back. A deleted host takes its railings along.
//!
//! Table (created by name, no schema step): `railing_host(railing, host_kind, host, line,
//! edge_a, t_a, edge_b, t_b, ring)`; `ring` holds the host's vertices as they were when the
//! path was derived, to find the same edge in a redrawn outline. A railing on a stair keeps its
//! older columns `railing.stair/side`, which need no derived path.

use std::collections::{BTreeSet, HashMap, HashSet};

use ddc_geom::{v2, v3, V3};
use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::stairs::RailingHost;
use crate::{Error, Model};

pub(crate) const DDL: &str = "CREATE TABLE IF NOT EXISTS railing_host(railing INTEGER PRIMARY KEY, \
    host_kind TEXT NOT NULL, host INTEGER NOT NULL, line INTEGER NOT NULL, edge_a INTEGER, t_a REAL, \
    edge_b INTEGER, t_b REAL, ring TEXT NOT NULL);\
    CREATE INDEX IF NOT EXISTS railing_host_by ON railing_host(host_kind, host);";

/// Idempotent, by table name.
pub(crate) fn ensure(db: &Connection) -> Result<(), Error> {
    db.execute_batch(DDL)?;
    Ok(())
}

/// A host table, its outline rows (table, owner column), and whether its lines are a left and a
/// right side, which a mirror swaps.
struct Kind {
    table: &'static str,
    parts: Option<(&'static str, &'static str)>,
    sided: bool,
}

const KINDS: &[Kind] = &[
    Kind { table: "stair", parts: None, sided: true },
    Kind { table: "ramp", parts: None, sided: true },
    Kind { table: "slab", parts: Some(("slab_vertex", "slab")), sided: false },
];

fn kind(table: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.table == table)
}

/// The host table behind a name, when its edges can carry a railing.
pub fn host_kind(table: &str) -> Option<&'static str> {
    kind(table).map(|k| k.table)
}

/// How far in from a slab edge the railing stands, m.
const INSET: f64 = 0.05;
const TOL: f64 = 1e-9;

/// A place on a line: the edge and the part of it passed, 0 to 1.
pub type Anchor = (usize, f64);

/// An edge of a host element that a railing follows.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeHost {
    /// Host table: ramp, slab (a stair has its own [`RailingHost::Stair`]).
    pub kind: &'static str,
    pub id: i64,
    /// 0 left and 1 right of an ascent; 0 the outer edge of a slab, then its holes.
    pub line: usize,
    /// From the first anchor on to the second in the stored order of the line; the whole line if none.
    pub span: Option<[Anchor; 2]>,
}

/// An edge line of a host, in world elevations.
struct Line {
    /// The host's own vertices, one for each of `pts`: an edit moves few of them, while the line
    /// beside them turns at the neighbours too.
    raw: Vec<P2>,
    pts: Vec<V3>,
    closed: bool,
    /// The railing runs against the stored order (it keeps the slab on its left).
    back: bool,
}

type P2 = (f64, f64);

fn plan(pts: &[V3]) -> Vec<P2> {
    pts.iter().map(|p| (p.x, p.y)).collect()
}

fn dist(a: P2, b: P2) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

thread_local! {
    static LOOSE: std::cell::RefCell<BTreeSet<i64>> = const { std::cell::RefCell::new(BTreeSet::new()) };
}

/// Railings set free since the last take on this thread: their edge is gone, they stand as paths.
/// Taking clears them, so each is told once.
pub fn take_loose_railings() -> Vec<i64> {
    LOOSE.with(|l| std::mem::take(&mut *l.borrow_mut())).into_iter().collect()
}

pub(crate) fn note_loose(ids: Vec<i64>) {
    LOOSE.with(|l| l.borrow_mut().extend(ids));
}

#[cfg(test)]
thread_local! {
    /// Hosts whose lines were built on this thread: tests prove other edits build none.
    pub(crate) static BUILT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn lines(db: &Connection, table: &str, id: i64) -> Result<Vec<Line>, Error> {
    #[cfg(test)]
    BUILT.with(|c| c.set(c.get() + 1));
    let open = |p: [Vec<V3>; 2]| -> Vec<Line> {
        p.into_iter().map(|pts| Line { raw: plan(&pts), pts, closed: false, back: false }).collect()
    };
    match table {
        "stair" => Ok(open(crate::stairs::layout_of(db, id)?.rail_paths())),
        "ramp" => Ok(open(crate::ramps::layout_of(db, id)?.edge_paths())),
        "slab" => slab_lines(db, id),
        _ => Err(Error::Invalid(format!("a railing cannot follow a {table}"))),
    }
}

/// The outlines of a slab on its top, [`INSET`] in.
fn slab_lines(db: &Connection, id: i64) -> Result<Vec<Line>, Error> {
    let (top, slope): (f64, Option<String>) = db
        .query_row(
            "SELECT l.elevation + s.offset, s.slope FROM slab s JOIN level l ON l.id=s.level WHERE s.id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no such slab {id}")))?;
    let slope = slope.map(|t| crate::parse_slope(&t)).transpose()?;
    let mut out = vec![];
    for (k, mut r) in crate::slabs::rings(db, id)?.into_iter().enumerate() {
        if r.len() > 2 && dist(r[0], r[r.len() - 1]) < TOL {
            r.pop();
        }
        let (line, back) = inset(&r, k == 0);
        // on a sloped slab the offset is the top at the slope's base point
        let z = |q: P2| top + slope.as_ref().map_or(0.0, |s| s.rise(v2(q.0, q.1)));
        let pts = line.into_iter().map(|q| v3(q.0, q.1, z(q))).collect();
        out.push(Line { raw: r, pts, closed: true, back });
    }
    Ok(out)
}

/// An outline [`INSET`] inside the slab, and whether the railing runs against its order.
fn inset(r: &[P2], outer: bool) -> (Vec<P2>, bool) {
    let n = r.len();
    // the slab on the left: the outer edge counter-clockwise, a hole clockwise
    let back = (area(r) > 0.0) != outer;
    let side = if back { -1.0 } else { 1.0 };
    let normal = |a: P2, b: P2| {
        let l = dist(a, b).max(1e-12);
        (-(b.1 - a.1) / l * side, (b.0 - a.0) / l * side)
    };
    let at = |i: usize| {
        let (p, a, b) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
        let (n1, n2) = (normal(p, a), normal(a, b));
        let m = 1.0 + n1.0 * n2.0 + n1.1 * n2.1;
        let s = if m > 0.1 { INSET / m } else { INSET };
        (a.0 + (n1.0 + n2.0) * s, a.1 + (n1.1 + n2.1) * s)
    };
    ((0..n).map(at).collect(), back)
}

/// Twice the signed area.
fn area(r: &[P2]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum()
}

fn edges(n: usize, closed: bool) -> usize {
    if closed {
        n
    } else {
        n.saturating_sub(1)
    }
}

/// The point of the line nearest to `p`.
fn locate(r: &[P2], closed: bool, p: P2) -> Option<Anchor> {
    let n = r.len();
    (0..edges(n, closed))
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0.0, 1.0);
            (dist((a.0 + dx * t, a.1 + dy * t), p), (i, t))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|x| x.1)
}

fn at(r: &[P2], (e, t): Anchor) -> Option<P2> {
    let (a, b) = (*r.get(e)?, *r.get((e + 1) % r.len())?);
    Some((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
}

/// The path along the line, None when nothing of it is left.
fn path(l: &Line, span: Option<[Anchor; 2]>) -> Option<Vec<V3>> {
    let n = l.pts.len();
    if n < if l.closed { 3 } else { 2 } {
        return None;
    }
    let mut v = match span {
        None => l.pts.clone(),
        Some([a, b]) => {
            let m = edges(n, l.closed);
            if a.0 >= m || b.0 >= m {
                return None;
            }
            let point = |(e, t): Anchor| {
                let (p, q) = (l.pts[e], l.pts[(e + 1) % n]);
                p + (q - p) * t.clamp(0.0, 1.0)
            };
            let mut v = vec![point(a)];
            // the second anchor ahead on the same edge: that piece alone; else round the loop
            if a.0 != b.0 || b.1 <= a.1 {
                if !l.closed && b.0 <= a.0 {
                    return None;
                }
                let mut e = (a.0 + 1) % n;
                loop {
                    v.push(l.pts[e]);
                    if e == b.0 {
                        break;
                    }
                    e = (e + 1) % n;
                }
            }
            v.push(point(b));
            v
        }
    };
    if l.back {
        v.reverse();
    }
    if l.closed && span.is_none() {
        v.push(v[0]);
    }
    if span.is_some() {
        v.dedup_by(|x, y| (x.x - y.x).hypot(x.y - y.y) < 1e-6);
    }
    let long = v.windows(2).any(|w| (w[1] - w[0]).len() > 1e-6);
    (v.len() >= 2 && long).then_some(v)
}

/// The same edges in an outline drawn anew. `old` are the host's vertices the anchors were set
/// on. Vertices kept in their order keep the anchors (an edge dragged, turned or stretched takes
/// its railing along); otherwise the anchors go to the nearest place on the line. None: the part
/// between them is gone.
fn remap(old: &[P2], l: &Line, outer: bool, [a, b]: [Anchor; 2]) -> Option<[Anchor; 2]> {
    let (new, closed) = (&l.raw, l.closed);
    let n = new.len();
    let same = |p: P2, q: P2| dist(p, q) < 1e-6;
    if old.len() == n {
        let kept = |f: &dyn Fn(usize) -> usize| (0..n).filter(|&i| same(old[i], new[f(i)])).count();
        let own = kept(&|i| i);
        let best = if closed && 2 * own <= n {
            (0..n)
                .flat_map(|k| [(k, false), (k, true)])
                .map(|(k, rev)| (kept(&|i| shifted(i, k, rev, n)), k, rev))
                .max_by_key(|x| (x.0, !x.2, std::cmp::Reverse(x.1)))
        } else {
            None
        };
        return match best {
            // the same outline listed from another corner or the other way round
            Some((c, k, rev)) if c > own && 2 * c > n => {
                let f = |(e, t): Anchor| {
                    if rev {
                        (shifted((e + 1) % n, k, true, n), 1.0 - t)
                    } else {
                        (shifted(e, k, false, n), t)
                    }
                };
                Some(if rev { [f(b), f(a)] } else { [f(a), f(b)] })
            }
            _ => Some([a, b]),
        };
    }
    let (was, now) = (if closed { inset(old, outer).0 } else { old.to_vec() }, plan(&l.pts));
    let (pa, pb) = (at(&was, a)?, at(&was, b)?);
    let (na, nb) = (locate(&now, closed, pa)?, locate(&now, closed, pb)?);
    if same(at(&now, na)?, at(&now, nb)?) && !same(pa, pb) {
        return None;
    }
    let turned = closed && (area(old) > 0.0) != (area(new) > 0.0);
    Some(if turned { [nb, na] } else { [na, nb] })
}

fn shifted(i: usize, k: usize, rev: bool, n: usize) -> usize {
    if rev {
        (k + n - i) % n
    } else {
        (i + k) % n
    }
}

/// The line the railing follows now: hole numbers move when a hole before it goes. None: gone.
fn find_line(ls: &[Line], line: usize, old: &[P2]) -> Option<usize> {
    if line == 0 || ls.first().is_some_and(|l| !l.closed) {
        return (line < ls.len()).then_some(line);
    }
    let shared = |l: &Line| l.raw.iter().filter(|p| old.iter().any(|q| dist(**p, *q) < 1e-6)).count();
    let best = (1..ls.len()).max_by_key(|&i| (shared(&ls[i]), i == line, std::cmp::Reverse(i)))?;
    if shared(&ls[best]) > 0 {
        return Some(best);
    }
    // every corner moved: the hole that lies over the old one
    let meets = |i: usize| {
        let (a, b) = (bbox(old), bbox(&ls[i].raw));
        a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
    };
    (1..ls.len()).filter(|&i| meets(i)).min_by_key(|&i| (i != line, i))
}

fn inside(r: &[P2], p: P2) -> bool {
    let n = r.len();
    (0..n).fold(false, |c, i| {
        let (a, b) = (r[i], r[(i + 1) % n]);
        c != ((a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0)
    })
}

fn bbox(r: &[P2]) -> [f64; 4] {
    r.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
        [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
    })
}

pub(crate) fn level_of(db: &Connection, h: &EdgeHost) -> Result<i64, Error> {
    let table = host_kind(h.kind).ok_or_else(|| Error::Invalid(format!("a railing cannot follow a {}", h.kind)))?;
    db.query_row(&format!("SELECT level FROM {table} WHERE id=?1"), [h.id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no such {table} {}", h.id)))
}

fn elevation(db: &Connection, level: i64) -> Result<f64, Error> {
    Ok(db.query_row("SELECT elevation FROM level WHERE id=?1", [level], |r| r.get(0))?)
}

/// The path along the host's edge, in world elevations.
pub(crate) fn path_on(db: &Connection, h: &EdgeHost) -> Result<Vec<V3>, Error> {
    let ls = lines(db, h.kind, h.id)?;
    ls.get(h.line)
        .and_then(|l| path(l, h.span))
        .ok_or_else(|| Error::Invalid(format!("{} {} has no such edge", h.kind, h.id)))
}

/// The stored host of a railing with a derived path.
pub(crate) fn load(db: &Connection, railing: i64) -> Result<Option<EdgeHost>, Error> {
    Ok(row(db, railing)?.map(|r| r.0))
}

fn row(db: &Connection, railing: i64) -> Result<Option<(EdgeHost, Vec<P2>)>, Error> {
    type Row = (String, i64, i64, Option<i64>, Option<f64>, Option<i64>, Option<f64>, String);
    let r: Option<Row> = db
        .prepare_cached("SELECT host_kind,host,line,edge_a,t_a,edge_b,t_b,ring FROM railing_host WHERE railing=?1")?
        .query_row([railing], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))
        })
        .optional()?;
    // a host kind of a newer version: the railing is read as the path it has
    let Some((k, id, line, ea, ta, eb, tb, ring)) = r else { return Ok(None) };
    let Some(kind) = host_kind(&k) else { return Ok(None) };
    let anchor = |e: Option<i64>, t: Option<f64>| Some((usize::try_from(e?).ok()?, t?));
    let span = anchor(ea, ta).zip(anchor(eb, tb)).map(|(a, b)| [a, b]);
    let host = EdgeHost { kind, id, line: line.max(0) as usize, span };
    Ok(Some((host, crate::ramps::parse_path(&ring))))
}

fn write_row(db: &Connection, railing: i64, h: &EdgeHost, ring: &[P2]) -> Result<(), Error> {
    let [a, b] = h.span.map_or([None, None], |s| s.map(Some));
    db.execute(
        "INSERT OR REPLACE INTO railing_host(railing,host_kind,host,line,edge_a,t_a,edge_b,t_b,ring) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            railing,
            h.kind,
            h.id,
            h.line as i64,
            a.map(|a| a.0 as i64),
            a.map(|a| a.1),
            b.map(|b| b.0 as i64),
            b.map(|b| b.1),
            crate::ramps::path_text(ring)
        ],
    )?;
    Ok(())
}

/// The edge a railing follows and the place it had there, taken before an import writes it anew.
pub struct RailingOnEdge {
    row: Vec<rusqlite::types::Value>,
    place: (i64, Option<String>),
}

fn place(db: &Connection, railing: i64) -> Result<(i64, Option<String>), Error> {
    let level = db.query_row("SELECT level FROM railing WHERE id=?1", [railing], |r| r.get(0))?;
    Ok((level, crate::source::kids_text(db, "railing", railing)?))
}

/// None: the railing follows no edge of another element, or a stair, which its own row names.
pub fn railing_on_edge(db: &Connection, railing: i64) -> Result<Option<RailingOnEdge>, Error> {
    let row = db
        .prepare_cached("SELECT railing,host_kind,host,line,edge_a,t_a,edge_b,t_b,ring FROM railing_host WHERE railing=?1")?
        .query_row([railing], |r| (0..9).map(|i| r.get(i)).collect::<Result<Vec<_>, _>>())
        .optional()?;
    Ok(match row {
        Some(row) => Some(RailingOnEdge { row, place: place(db, railing)? }),
        None => None,
    })
}

/// Puts a rewritten railing back on its edge if it stands where it stood there, or lies along the
/// whole edge as the host has it now. Some(true): its place is the old one; None: it left the edge.
pub fn put_back_on_edge(db: &Connection, railing: i64, was: &RailingOnEdge) -> Result<Option<bool>, Error> {
    let on_stair: bool = db.query_row("SELECT stair IS NOT NULL FROM railing WHERE id=?1", [railing], |r| r.get(0))?;
    if on_stair {
        return Ok(None);
    }
    let same = place(db, railing)? == was.place;
    db.execute(
        "INSERT OR REPLACE INTO railing_host(railing,host_kind,host,line,edge_a,t_a,edge_b,t_b,ring) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        rusqlite::params_from_iter(&was.row),
    )?;
    if !same && !lies_on_edge(db, railing)? {
        db.execute("DELETE FROM railing_host WHERE railing=?1", [railing])?;
        return Ok(None);
    }
    Ok(Some(same))
}

/// Whether the path of a railing is that of its edge now, within 1 mm.
fn lies_on_edge(db: &Connection, railing: i64) -> Result<bool, Error> {
    let Some((h, ring)) = row(db, railing)? else { return Ok(false) };
    // a host that cannot be built at present carries no railing
    let Ok(ls) = lines(db, h.kind, h.id) else { return Ok(false) };
    let Some((_, _, p)) = on_line(&h, &ring, &ls) else { return Ok(false) };
    let level = db.query_row("SELECT level FROM railing WHERE id=?1", [railing], |r| r.get(0))?;
    let z = elevation(db, level)?;
    let have = crate::stairs::vertices(db, railing)?;
    Ok(have.len() == p.len() && have.iter().zip(&p).all(|(a, b)| (v3(a.0, a.1, a.2 + z) - *b).len() <= 1e-3))
}

/// The line, the anchors and the path of a railing on its host, whose lines are `ls` now.
fn on_line(h: &EdgeHost, ring: &[P2], ls: &[Line]) -> Option<(usize, Option<[Anchor; 2]>, Vec<V3>)> {
    let line = find_line(ls, h.line, ring)?;
    let l = &ls[line];
    let span = match h.span {
        Some(s) if l.raw != ring => Some(remap(ring, l, line == 0, s)?),
        s => s,
    };
    Some((line, span, path(l, span)?))
}

/// Stores the host of a railing whose path was written from it.
pub(crate) fn write(db: &Connection, railing: i64, h: &EdgeHost) -> Result<(), Error> {
    let ls = lines(db, h.kind, h.id)?;
    let l = ls
        .get(h.line)
        .ok_or_else(|| Error::Invalid(format!("{} {} has no such edge", h.kind, h.id)))?;
    write_row(db, railing, h, &l.raw)
}

/// Railings that follow an edge of the element, by id.
pub(crate) fn hosted_on(db: &Connection, table: &str, id: i64) -> Result<Vec<i64>, Error> {
    let sql = if table == "stair" {
        "SELECT id FROM railing WHERE stair=?1 ORDER BY id"
    } else {
        "SELECT railing FROM railing_host WHERE host=?1 AND host_kind=?2 ORDER BY railing"
    };
    let mut st = db.prepare_cached(sql)?;
    let get = |r: &rusqlite::Row<'_>| r.get::<_, i64>(0);
    let v = if table == "stair" {
        st.query_map([id], get)?.collect::<Result<_, _>>()?
    } else {
        st.query_map(params![id, table], get)?.collect::<Result<_, _>>()?
    };
    Ok(v)
}

/// The element the railing follows: (table, id).
pub(crate) fn host_of(db: &Connection, railing: i64) -> Result<Option<(&'static str, i64)>, Error> {
    let stair: Option<i64> = db
        .query_row("SELECT stair FROM railing WHERE id=?1", [railing], |r| r.get(0))
        .optional()?
        .flatten();
    if let Some(s) = stair {
        return Ok(Some(("stair", s)));
    }
    Ok(load(db, railing)?.map(|h| (h.kind, h.id)))
}

/// Undo snapshot of a railing with its path and its host.
fn snapshot(db: &Connection, inv: Inv, id: i64) -> Result<Inv, Error> {
    inv.delete("railing_vertex", "railing", id)
        .restore(db, "railing", "id", id)?
        .restore(db, "railing_vertex", "railing", id)?
        .restore(db, "railing_host", "railing", id)
}

/// Puts the railing on its host, whose lines are `ls` now. A filled hole, or an edge with nothing
/// left between the anchors, sets it free: it stays where it stands as a path of its own.
fn refresh(db: &Connection, inv: Inv, railing: i64, ls: &[Line]) -> Result<Inv, Error> {
    let Some((h, ring)) = row(db, railing)? else {
        return Ok(inv);
    };
    let Some((line, span, p)) = on_line(&h, &ring, ls) else {
        LOOSE.with(|l| l.borrow_mut().insert(railing));
        let inv = inv.restore(db, "railing_host", "railing", railing)?;
        db.execute("DELETE FROM railing_host WHERE railing=?1", [railing])?;
        return Ok(inv);
    };
    let l = &ls[line];
    let host = EdgeHost { line, span, ..h.clone() };
    let level = level_of(db, &host)?;
    let z = elevation(db, level)?;
    let want: Vec<(f64, f64, f64)> = p.iter().map(|q| (q.x, q.y, q.z - z)).collect();
    let have = crate::stairs::vertices(db, railing)?;
    let was: i64 = db.query_row("SELECT level FROM railing WHERE id=?1", [railing], |r| r.get(0))?;
    let still = have.len() == want.len()
        && have.iter().zip(&want).all(|(a, b)| {
            (a.0 - b.0).abs() < TOL && (a.1 - b.1).abs() < TOL && (a.2 - b.2).abs() < TOL
        });
    if still && was == level && host == h && l.raw == ring {
        return Ok(inv);
    }
    let inv = snapshot(db, inv, railing)?;
    if was != level {
        db.execute("UPDATE railing SET level=?2 WHERE id=?1", params![railing, level])?;
    }
    if !still {
        crate::stairs::write_vertices(db, railing, &want)?;
    }
    write_row(db, railing, &host, &l.raw)?;
    Ok(inv)
}

/// Rows written by the operation so far, for the tables read here.
pub(crate) type Rows = HashMap<String, HashSet<i64>>;

pub(crate) const WATCH: [&str; 6] = ["stair", "ramp", "slab", "slab_vertex", "level", "railing"];

/// Pass of `Model::op`: railings follow the hosts it wrote, and go with the hosts it deleted.
/// `derives`: the operation recomputes quantities later; otherwise (a ramp edit) it is done here.
pub(crate) fn after_op(db: &Connection, rows: &Rows, derives: bool, inv: Inv) -> Result<Inv, Error> {
    if rows.is_empty() {
        return Ok(inv);
    }
    let any: bool = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM railing_host) OR EXISTS(SELECT 1 FROM railing WHERE stair IS NOT NULL)")?
        .query_row([], |r| r.get(0))?;
    if !any {
        return Ok(inv);
    }
    let mut mine = Inv::default();
    if rows.contains_key("railing") {
        // a railing deleted on its own leaves no host behind for a reused id
        let gone: Vec<i64> = db
            .prepare_cached("SELECT railing FROM railing_host WHERE railing NOT IN (SELECT id FROM railing)")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for r in gone {
            mine = mine.restore(db, "railing_host", "railing", r)?;
            db.execute("DELETE FROM railing_host WHERE railing=?1", [r])?;
        }
    }
    let mut stale = BTreeSet::new();
    for k in KINDS {
        for host in written(db, k, rows)? {
            let rails = hosted_on(db, k.table, host)?;
            if rails.is_empty() {
                continue;
            }
            if !derives {
                for &r in &rails {
                    mine = mine.delete("railing_qty", "railing", r).restore(db, "railing_qty", "railing", r)?;
                }
                stale.extend(&rails);
            }
            let level: Option<i64> = db
                .query_row(&format!("SELECT level FROM {} WHERE id=?1", k.table), [host], |r| r.get(0))
                .optional()?;
            // built once for all its railings; a host that cannot be built at present moves none
            let ls = if level.is_some() && k.table != "stair" { lines(db, k.table, host).ok() } else { None };
            for r in rails {
                mine = match level {
                    None => {
                        let inv = snapshot(db, mine, r)?;
                        for (t, col) in [("railing_vertex", "railing"), ("railing_host", "railing"), ("railing", "id")] {
                            db.execute(&format!("DELETE FROM {t} WHERE {col}=?1"), [r])?;
                        }
                        inv
                    }
                    // the path of a stair's railing is read off the stair; only its level is stored
                    Some(l) if k.table == "stair" => {
                        let was: i64 = db.query_row("SELECT level FROM railing WHERE id=?1", [r], |x| x.get(0))?;
                        if was == l {
                            continue;
                        }
                        let inv = mine.restore(db, "railing", "id", r)?;
                        db.execute("UPDATE railing SET level=?2 WHERE id=?1", params![r, l])?;
                        inv
                    }
                    Some(_) => match &ls {
                        Some(ls) => refresh(db, mine, r, ls)?,
                        None => mine,
                    },
                };
            }
        }
    }
    if !stale.is_empty() {
        crate::stairs::regenerate_ids(db, &BTreeSet::new(), &stale)?;
    }
    // the follow-up edits are newest: undo reverts them first
    Ok(mine.then(inv))
}

/// Hosts of one kind the operation wrote, only those that carry a railing when it wrote a level.
fn written(db: &Connection, k: &Kind, rows: &Rows) -> Result<BTreeSet<i64>, Error> {
    let carrying = || -> Result<BTreeSet<i64>, Error> {
        let sql = if k.table == "stair" {
            "SELECT DISTINCT stair FROM railing WHERE stair IS NOT NULL AND ?1=?1"
        } else {
            "SELECT DISTINCT host FROM railing_host WHERE host_kind=?1"
        };
        Ok(db.prepare_cached(sql)?.query_map([k.table], |r| r.get(0))?.collect::<Result<_, _>>()?)
    };
    let whole = |t: &str| rows.get(t).is_some_and(|r| r.contains(&crate::changes::WHOLE));
    if rows.contains_key("level") || whole(k.table) || k.parts.is_some_and(|p| whole(p.0)) {
        return carrying();
    }
    let mut out: BTreeSet<i64> = rows.get(k.table).into_iter().flatten().copied().collect();
    let Some((parts, owner)) = k.parts else {
        return Ok(out);
    };
    let written = rows.get(parts);
    let mut st = db.prepare_cached(&format!("SELECT {owner} FROM {parts} WHERE rowid=?1"))?;
    let mut lost = false;
    let mut found = false;
    for r in written.into_iter().flatten() {
        match st.query_row([r], |x| x.get(0)).optional()? {
            Some(h) => {
                out.insert(h);
                found = true;
            }
            None => lost = true,
        }
    }
    // outline rows only deleted, with nothing written to name their owner
    if lost && !found && out.is_empty() {
        return carrying();
    }
    Ok(out)
}

/// After a move, turn, mirror or scale of `host`: the line is the same one at its new place, so
/// the anchors stay on their edges. A mirror swaps the sides, and reverses a closed outline.
pub(crate) fn transformed(
    db: &Connection,
    s: &mut crate::ops::Snapshots,
    table: &str,
    host: i64,
    mirrored: bool,
) -> Result<(), Error> {
    let Some(k) = kind(table) else { return Ok(()) };
    for r in hosted_on(db, table, host)? {
        if table == "stair" {
            if mirrored {
                s.save(db, "railing", "id", r)?;
                db.execute("UPDATE railing SET side=1-side WHERE id=?1", [r])?;
            }
            continue;
        }
        let Some((mut h, _)) = row(db, r)? else { continue };
        if mirrored && k.sided {
            h.line = 1 - h.line.min(1);
        }
        let Ok(ls) = lines(db, table, host) else { continue };
        let Some(l) = ls.get(h.line) else { continue };
        if let (true, true, Some([a, b])) = (mirrored, l.closed, h.span) {
            let n = l.pts.len();
            let f = |(e, t): Anchor| ((2 * n - 2 - e.min(n - 1)) % n, 1.0 - t);
            h.span = Some([f(b), f(a)]);
        }
        s.save(db, "railing_host", "railing", r)?;
        write_row(db, r, &h, &l.raw)?;
    }
    Ok(())
}

/// Puts the copy of a railing on the copy of its host.
pub(crate) fn rehost(db: &Connection, from: i64, to: i64, host: i64, mirrored: bool) -> Result<(), Error> {
    let Some((h, ring)) = row(db, from)? else { return Ok(()) };
    let sided = kind(h.kind).is_some_and(|k| k.sided);
    let n = ring.len();
    let flip = mirrored && !sided && n > 0;
    let f = |(e, t): Anchor| ((2 * n - 2 - e.min(n - 1)) % n, 1.0 - t);
    let h = EdgeHost {
        id: host,
        line: if mirrored && sided { 1 - h.line.min(1) } else { h.line },
        span: h.span.map(|[a, b]| if flip { [f(b), f(a)] } else { [a, b] }),
        ..h
    };
    write(db, to, &h)
}

impl Model {
    /// An edge of `kind` `id` for a railing: `line` is 0 left or 1 right of an ascent, or 0 for
    /// the outer edge of a slab and then its holes. With `ends` the railing runs from the first
    /// point to the second, on a slab with the slab on its left; points off the edge go to the
    /// nearest place on it.
    pub fn railing_edge(&self, kind: &str, id: i64, line: usize, ends: Option<[P2; 2]>) -> Result<RailingHost, Error> {
        let k = host_kind(kind).ok_or_else(|| Error::Invalid(format!("a railing cannot follow a {kind}")))?;
        let ls = lines(&self.db, k, id)?;
        let l = ls.get(line).ok_or_else(|| {
            let holes = if k == "slab" { format!(", it has {} holes", ls.len().saturating_sub(1)) } else { String::new() };
            Error::Invalid(format!("{k} {id} has no edge {line}{holes}"))
        })?;
        if k == "stair" {
            return match ends {
                None => Ok(RailingHost::Stair { stair: id, side: line as u8 }),
                Some(_) => Err(Error::Invalid("a railing follows the whole edge of a stair".into())),
            };
        }
        let ring = plan(&l.pts);
        let span = match ends {
            None => None,
            Some([from, to]) => {
                let find = |p: P2| {
                    locate(&ring, l.closed, p).ok_or_else(|| Error::Invalid(format!("{k} {id} has no such edge")))
                };
                let (a, b) = (find(from)?, find(to)?);
                let swap = if l.closed { l.back } else { (b.0, b.1) < (a.0, a.1) };
                Some(if swap { [b, a] } else { [a, b] })
            }
        };
        if path(l, span).is_none() {
            return Err(Error::Invalid("the two ends are the same point".into()));
        }
        Ok(RailingHost::Edge(EdgeHost { kind: k, id, line, span }))
    }

    /// The side a railing takes when none is named: 1, the outer edge, on a spiral stair (its left
    /// edge runs round the core), else 0, the left one.
    pub fn railing_side(&self, kind: &str, id: i64) -> Result<usize, Error> {
        Ok(usize::from(kind == "stair" && matches!(self.stair(id)?.shape, crate::StairShape::Spiral { .. })))
    }

    /// What a click at `p` picks on `level` to carry a railing, a stair aside: a host between its
    /// left and right edge, or else the outline edge nearest within `tol`, as the host of that edge.
    pub fn railing_host_at(&self, level: i64, p: P2, tol: f64) -> Result<Option<EdgeHost>, Error> {
        let mut near: Option<(f64, EdgeHost)> = None;
        for k in KINDS.iter().filter(|k| k.table != "stair") {
            let ids: Vec<i64> = self
                .db
                .prepare_cached(&format!("SELECT id FROM {} WHERE level=?1 ORDER BY id", k.table))?
                .query_map([level], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for id in ids {
                // an element that cannot be built carries no railing
                let Ok(ls) = lines(&self.db, k.table, id) else { continue };
                if k.sided {
                    let ring: Vec<P2> = ls.iter().take(1).flat_map(|l| plan(&l.pts)).collect();
                    let back = ls.iter().skip(1).flat_map(|l| plan(&l.pts).into_iter().rev());
                    let ring: Vec<P2> = ring.into_iter().chain(back).collect();
                    if inside(&ring, p) {
                        return Ok(Some(EdgeHost { kind: k.table, id, line: 0, span: None }));
                    }
                    continue;
                }
                for (line, l) in ls.iter().enumerate() {
                    let r = plan(&l.pts);
                    let Some((e, t)) = locate(&r, l.closed, p) else { continue };
                    let d = at(&r, (e, t)).map_or(f64::MAX, |q| dist(q, p));
                    if d <= tol && near.as_ref().is_none_or(|n| d < n.0) {
                        near = Some((d, EdgeHost { kind: k.table, id, line, span: Some([(e, 0.0), (e, 1.0)]) }));
                    }
                }
            }
        }
        Ok(near.map(|n| n.1))
    }

    /// The element the railing follows, as (table, id); None for a sketched path.
    pub fn railing_follows(&self, id: i64) -> Result<Option<(&'static str, i64)>, Error> {
        host_of(&self.db, id)
    }

    /// Railings that follow an edge of the element, by id.
    pub fn railings_on(&self, table: &str, id: i64) -> Result<Vec<i64>, Error> {
        if kind(table).is_none() {
            return Ok(vec![]);
        }
        hosted_on(&self.db, table, id)
    }
}

#[cfg(test)]
#[path = "edge_host_tests.rs"]
mod tests;
