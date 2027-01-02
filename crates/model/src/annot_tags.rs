// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tags as elements: a tag of a door/window/room/wall/component is a `dim` row with kind
//! `tag`, refs `H <k> <id>` (k: w o r c), (dx, dy) is the head offset from the host point, side 1 means
//! with a leader. The position is computed on read from the current host, so the tag follows it.
//! Deleting the host deletes its tags in the same operation ([`cascade`]). A door/window number is
//! `prop(kind 'opening', key 'mark')`, a room number is `room.number`.
//! This file also holds "tag all" (non-overlapping layout) and dimensions for selected walls.

use std::collections::{BTreeMap, BTreeSet};

use ddc_geom::dim;
use ddc_geom::{v2, V2};
use rusqlite::{params, types::Value, Connection, OptionalExtension};

use super::{refs_text, Ctx, DimKind, DimRef, DimSpec, P};
use crate::ops::Inv;
use crate::{AnnoView, Error, Model};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TagHost {
    Wall(i64),
    Opening(i64),
    Room(i64),
    Comp(i64),
}

impl TagHost {
    pub fn table(self) -> &'static str {
        match self {
            TagHost::Wall(_) => "wall",
            TagHost::Opening(_) => "opening",
            TagHost::Room(_) => "room",
            TagHost::Comp(_) => "comp",
        }
    }
    pub fn id(self) -> i64 {
        match self {
            TagHost::Wall(i) | TagHost::Opening(i) | TagHost::Room(i) | TagHost::Comp(i) => i,
        }
    }
    fn text(self) -> String {
        let k = match self {
            TagHost::Wall(_) => 'w',
            TagHost::Opening(_) => 'o',
            TagHost::Room(_) => 'r',
            TagHost::Comp(_) => 'c',
        };
        format!("H {k} {}", self.id())
    }
    pub(crate) fn parse(s: &str) -> Option<Self> {
        let v: Vec<&str> = s.split(' ').collect();
        let [h, k, id] = v[..] else { return None };
        if h != "H" {
            return None;
        }
        let id = id.parse().ok()?;
        Some(match k {
            "w" => TagHost::Wall(id),
            "o" => TagHost::Opening(id),
            "r" => TagHost::Room(id),
            "c" => TagHost::Comp(id),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TagCat {
    Door,
    Window,
    Room,
    Wall,
    Comp,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TagSpec {
    pub level: i64,
    pub host: TagHost,
    /// Tag head relative to the host point, m.
    pub offset: P,
    pub leader: bool,
}

/// Tag text: number/mark (empty means unset; the UI shows a placeholder), name, room area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagText {
    pub mark: String,
    pub name: String,
    pub area: Option<f64>,
    /// Floor finish id of a room: where the tag's type shows it, and for every tag of `Model::plan_view`.
    pub finish: Option<String>,
    /// Lines of the tag's type ([`TagText::typed_lines`]); None: the built-in text.
    pub rows: Option<Vec<Vec<TagCell>>>,
    /// The type the lines come from.
    pub kind: Option<i64>,
    /// Text height of the type's text style on paper, mm; None: the usual tag size.
    pub height_mm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub id: i64,
    pub spec: TagSpec,
    pub cat: TagCat,
    /// Host point (opening centre on the axis, wall axis midpoint, room point).
    pub anchor: P,
    pub head: P,
    pub text: TagText,
    /// Placed by hand: a rebuilt drawing set keeps the place.
    pub hand: bool,
    /// Elbow of the leader (anchor → elbow → tag), when the user bent it.
    pub elbow: Option<P>,
    /// How the text stands, and the angle that gives, rad (0 level).
    pub orient: hand::TagOrient,
    pub angle: f64,
}

/// Host in plan: category, level, point, wall normal (for openings and walls), text.
struct HostInfo {
    cat: TagCat,
    level: i64,
    anchor: V2,
    normal: V2,
    along: V2,
    /// The wall of an opening.
    wall: Option<i64>,
    /// Side of the wall normal that faces outside (+1 / -1), 0 when the wall has no exterior face.
    /// Set only by [`host_to_place`]: it takes the footprints of the whole level.
    outward: f64,
    text: TagText,
}

fn val_text(v: Value) -> String {
    match v {
        Value::Text(s) => s,
        Value::Integer(i) => i.to_string(),
        Value::Real(f) => f.to_string(),
        _ => String::new(),
    }
}

fn mark_of(db: &Connection, opening: i64) -> Result<String, Error> {
    Ok(db
        .prepare_cached("SELECT value FROM prop WHERE kind='opening' AND ref=?1 AND key='mark'")?
        .query_row([opening], |r| r.get::<_, Value>(0))
        .optional()?
        .map(val_text)
        .unwrap_or_default())
}

fn wall_frame(cx: &mut Ctx, wall: i64, t: f64) -> Result<Option<(V2, V2, V2)>, Error> {
    Ok(cx.wall(wall)?.map(|w| {
        let p = w.at(t, 0.0);
        let n = w.at(t, 1.0) - p;
        let d = w.at((t + 1e-3).min(w.len()), 0.0) - w.at((t - 1e-3).max(0.0), 0.0);
        let unit = |v: V2| v * (1.0 / v.len().max(1e-12));
        (p, unit(n), unit(d))
    }))
}

fn host_info(cx: &mut Ctx, h: TagHost) -> Result<Option<HostInfo>, Error> {
    let db = cx.db;
    Ok(match h {
        TagHost::Opening(id) => {
            let row: Option<(i64, f64, f64, String, i64)> = db
                .prepare_cached(
                    "SELECT o.wall, o.along, o.width, o.kind, w.level FROM opening o
                     JOIN wall w ON w.id=o.wall WHERE o.id=?1",
                )?
                .query_row([id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()?;
            let Some((wall, along, width, kind, level)) = row else {
                return Ok(None);
            };
            let m = along + width / 2.0;
            let Some((p, n, d)) = wall_frame(cx, wall, m)? else {
                return Ok(None);
            };
            let p = cx.wall(wall)?.and_then(|w| w.arc.as_ref()).map_or(p, |ax| ax.chord_point(m, width));
            Some(HostInfo {
                cat: if kind == "door" {
                    TagCat::Door
                } else {
                    TagCat::Window
                },
                level,
                anchor: p,
                normal: n,
                along: d,
                wall: Some(wall),
                outward: 0.0,
                text: TagText {
                    mark: match mark_of(db, id)? {
                        m if m.is_empty() => crate::keynotes::keynote_code(db, "opening", id)?.unwrap_or_default(),
                        m => m,
                    },
                    ..Default::default()
                },
            })
        }
        TagHost::Wall(id) => {
            let row: Option<(i64, String)> = db
                .prepare_cached(
                    "SELECT w.level, t.name FROM wall w JOIN wall_type t ON t.id=w.wtype WHERE w.id=?1",
                )?
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let Some((level, name)) = row else {
                return Ok(None);
            };
            let len = cx.wall(id)?.map_or(0.0, |w| w.len());
            let Some((p, n, d)) = wall_frame(cx, id, len / 2.0)? else {
                return Ok(None);
            };
            Some(HostInfo {
                cat: TagCat::Wall,
                level,
                anchor: p,
                normal: n,
                along: d,
                wall: None,
                outward: 0.0,
                text: TagText {
                    mark: crate::keynotes::keynote_code(db, "wall", id)?.unwrap_or(name),
                    ..Default::default()
                },
            })
        }
        TagHost::Room(id) => {
            let row: Option<(i64, String, String, f64, f64, Option<f64>)> = db
                .prepare_cached(
                    "SELECT r.level, r.name, r.number, r.px, r.py, q.area FROM room r
                     LEFT JOIN room_qty q ON q.room=r.id WHERE r.id=?1",
                )?
                .query_row([id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })
                .optional()?;
            row.map(|(level, name, number, x, y, area)| HostInfo {
                cat: TagCat::Room,
                level,
                anchor: v2(x, y),
                normal: v2(0.0, 1.0),
                wall: None,
                outward: 0.0,
                along: v2(1.0, 0.0),
                text: TagText {
                    mark: number,
                    name,
                    // a room nothing closes has no area, not an area of zero
                    area: area.filter(|a| *a > 1e-9),
                    ..Default::default()
                },
            })
        }
        TagHost::Comp(id) => {
            let row: Option<(i64, String, f64, f64, Option<f64>, Option<f64>)> = db
                .prepare_cached(
                    "SELECT c.level, t.name, c.x, c.y, q.wx, q.wy FROM comp c
                     JOIN comp_type t ON t.id=c.ctype LEFT JOIN comp_qty q ON q.comp=c.id WHERE c.id=?1",
                )?
                .query_row([id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
                })
                .optional()?;
            let code = crate::keynotes::keynote_code(db, "comp", id)?;
            row.map(|(level, name, x, y, wx, wy)| HostInfo {
                cat: TagCat::Comp,
                level,
                anchor: v2(wx.unwrap_or(x), wy.unwrap_or(y)),
                normal: v2(0.0, 1.0),
                wall: None,
                outward: 0.0,
                along: v2(1.0, 0.0),
                text: TagText {
                    mark: code.unwrap_or(name),
                    ..Default::default()
                },
            })
        }
    })
}

/// [`host_info`] with the side that faces outside, for a tag that is about to get a place.
fn host_to_place(cx: &mut Ctx, fronts: &mut Fronts, h: TagHost) -> Result<Option<HostInfo>, Error> {
    let Some(mut info) = host_info(cx, h)? else {
        return Ok(None);
    };
    if let Some(w) = info.wall {
        info.outward = exterior_side(cx, fronts, info.level, w)?;
    }
    Ok(Some(info))
}

/// Text height of a tag without a text style, mm on paper.
const USUAL_MM: f64 = 2.5;

/// Tag extent in plan (m): by character count, at 1:100 scale.
pub fn tag_size(cat: TagCat, t: &TagText) -> (f64, f64) {
    let chars = |s: &str| s.chars().count().max(1) as f64;
    if let Some(l) = t.typed_lines(&TagFmt::default()) {
        let k = t.height_mm.unwrap_or(USUAL_MM) / USUAL_MM;
        let w = l.iter().map(|s| chars(s)).fold(1.0, f64::max);
        return ((0.16 * w + 0.35) * k, (0.42 + 0.4 * (l.len() - 1) as f64) * k);
    }
    match cat {
        TagCat::Room => {
            let top = chars(&format!("{} {}", t.mark, t.name));
            (0.16 * top.max(7.0) + 0.3, 0.8)
        }
        _ => (0.16 * chars(&t.mark) + 0.35, 0.42),
    }
}

/// How much larger than at 1:100 a tag stands on the plan or section `view`: its text has one
/// height on paper, so at 1:200 it covers twice as much. The screen never draws it smaller.
pub(super) fn paper_k(m: &Model, view: AnnoView) -> Result<f64, Error> {
    Ok((m.anno_scale(view)? / 100.0).max(1.0))
}

/// The segment intersects the rectangle [lo, hi] (Liang-Barsky).
fn seg_hits(a: V2, b: V2, lo: V2, hi: V2) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [
        (-d.x, a.x - lo.x),
        (d.x, hi.x - a.x),
        (-d.y, a.y - lo.y),
        (d.y, hi.y - a.y),
    ] {
        if p.abs() < 1e-15 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Layout obstacles of a level: wall axes with half-thickness.
fn wall_segs(cx: &mut Ctx, level: i64, through: &BTreeSet<TagHost>) -> Result<Vec<(V2, V2, f64)>, Error> {
    let mut ids: Vec<i64> = {
        let mut st = cx.db.prepare("SELECT id FROM wall WHERE level=?1")?;
        let v = st
            .query_map([level], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        v
    };
    ids.extend(through.iter().filter(|h| matches!(h, TagHost::Wall(_))).map(|h| h.id()));
    let mut out = vec![];
    for id in ids {
        if let Some(w) = cx.wall(id)? {
            let n = if w.arc.is_some() { 8 } else { 1 };
            let l = w.len();
            let half = w.total / 2.0 + (w.offset0 + w.total / 2.0).abs();
            for k in 0..n {
                let (t0, t1) = (l * k as f64 / n as f64, l * (k + 1) as f64 / n as f64);
                out.push((w.at(t0, 0.0), w.at(t1, 0.0), half));
            }
        }
    }
    Ok(out)
}

/// Places next to the host, best first.
fn near_cands(info: &HostInfo, w: f64, h: f64) -> Vec<V2> {
    let (n, d) = (info.normal, info.along);
    match info.cat {
        TagCat::Door | TagCat::Window => {
            let k = 0.2 + h / 2.0 + w.max(h) * 0.25;
            let mut v = vec![];
            // the outside of the wall first: its tag reads from there, the room side is the fallback
            let sides = if info.outward < 0.0 { [-1.0, 1.0] } else { [1.0, -1.0] };
            for s in sides {
                v.push(n * (k * s));
            }
            for s in sides {
                for a in [0.9, -0.9] {
                    v.push(n * (k * s) + d * a);
                }
                v.push(n * (2.0 * k * s));
            }
            v
        }
        TagCat::Wall => {
            // half of the box across the wall: a long name beside an upright wall stands clear of it
            let k = (n.x.abs() * w + n.y.abs() * h) / 2.0 + 0.24;
            [k, k + 0.25]
                .into_iter()
                .flat_map(|k| [k, -k])
                .flat_map(|k| [0.0, 1.2, -1.2].map(|a| n * k + d * a))
                .collect()
        }
        TagCat::Room => vec![
            v2(0.0, 0.0),
            v2(0.0, -0.7),
            v2(0.0, 0.7),
            v2(-1.0, 0.0),
            v2(1.0, 0.0),
            v2(0.0, -1.4),
            v2(0.0, 1.4),
        ],
        TagCat::Comp => vec![v2(0.0, 0.6), v2(0.0, -0.6), v2(0.9, 0.0), v2(-0.9, 0.0)],
    }
}

/// Placement without overlaps: the first candidate clear of placed tags and walls; with none
/// near, a far place (the third value). `close`: a tag that gets no leader rather crosses a wall
/// line beside its host than stands far from it.
fn auto_offset(info: &HostInfo, obs: &bins::Obstacles, close: bool, k: f64) -> (P, (V2, V2), bool) {
    let (w, h) = tag_size(info.cat, &info.text);
    let (w, h) = (w * k, h * k);
    let mut cands = near_cands(info, w, h);
    if matches!(info.cat, TagCat::Room | TagCat::Comp) {
        cands.iter_mut().for_each(|o| *o = *o * k);
    }
    let rect = |o: V2| {
        let c = info.anchor + o;
        (c - v2(w / 2.0, h / 2.0), c + v2(w / 2.0, h / 2.0))
    };
    let buf = std::cell::RefCell::new(Vec::new());
    let clear = |o: V2| {
        let (lo, hi) = rect(o);
        obs.clear_of_tags(lo, hi, &mut buf.borrow_mut())
    };
    let free = |o: V2| {
        let (lo, hi) = rect(o);
        clear(o) && obs.clear_of_walls(lo, hi, &mut buf.borrow_mut())
    };
    let near = cands.iter().copied().find(|&o| free(o));
    if let Some(o) = near.or_else(|| cands.iter().copied().find(|&o| close && clear(o))) {
        return ((o.x, o.y), rect(o), false);
    }
    // no near place: rings further out; first clear of walls, then of tags only
    let ring = far_ring(info, w, h);
    let o = ring
        .iter()
        .copied()
        .find(|&o| free(o))
        .or_else(|| ring.iter().copied().find(|&o| clear(o)));
    match o {
        Some(o) => ((o.x, o.y), rect(o), true),
        None => ((cands[0].x, cands[0].y), rect(cands[0]), false),
    }
}

/// Far places for a tag with a leader: rings of 12 directions, nearest first, starting square
/// to the host wall (the room tag: straight up).
fn far_ring(info: &HostInfo, w: f64, h: f64) -> Vec<V2> {
    let (n, d) = match info.cat {
        TagCat::Room | TagCat::Comp => (v2(0.0, 1.0), v2(1.0, 0.0)),
        _ => (info.normal, info.along),
    };
    let step = w.max(h) + 0.2;
    let mut out = vec![];
    for k in 1..=6 {
        let r = step * (1.0 + 0.5 * k as f64);
        for j in 0..12 {
            let a = std::f64::consts::PI * j as f64 / 6.0;
            out.push(n * (r * a.cos()) + d * (r * a.sin()));
        }
    }
    out
}

fn insert(db: &Connection, s: &TagSpec) -> Result<i64, Error> {
    db.execute(
        "INSERT INTO dim(level,kind,refs,dx,dy,side,offset,tier,auto) VALUES (?1,'tag',?2,?3,?4,?5,0,-1,0)",
        params![s.level, s.host.text(), s.offset.0, s.offset.1, if s.leader { 1.0 } else { 0.0 }],
    )?;
    let id = db.last_insert_rowid();
    if let Some(t) = tag_types::default_for(db, s.host)? {
        db.execute("UPDATE dim SET annot_type=?2 WHERE id=?1", [id, t])?;
    }
    Ok(id)
}

fn tag_rows(db: &Connection, level: Option<i64>) -> Result<Vec<(i64, TagSpec)>, Error> {
    let mut st = db.prepare_cached(
        "SELECT id, level, refs, dx, dy, side FROM dim WHERE kind='tag' AND (?1 IS NULL OR level=?1) ORDER BY id",
    )?;
    let rows = st.query_map([level], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, f64>(3)?,
            r.get::<_, f64>(4)?,
            r.get::<_, f64>(5)?,
        ))
    })?;
    let mut out = vec![];
    for row in rows {
        let (id, level, refs, dx, dy, side) = row?;
        if let Some(host) = TagHost::parse(&refs) {
            out.push((
                id,
                TagSpec {
                    level,
                    host,
                    offset: (dx, dy),
                    leader: side != 0.0,
                },
            ));
        }
    }
    Ok(out)
}

fn exists(db: &Connection, h: TagHost) -> Result<bool, Error> {
    Ok(db
        .prepare_cached(&format!("SELECT 1 FROM {} WHERE id=?1", h.table()))?
        .exists([h.id()])?)
}

/// SQLite gives the number of a deleted row again: what still names a deleted element is turned
/// away from it, so it never takes the next one (undo puts the number back).
fn let_go(db: &Connection, mut inv: Inv) -> Result<Inv, Error> {
    let there = |t: &str, id: i64| -> Result<bool, Error> {
        Ok(db.prepare_cached(&format!("SELECT 1 FROM {t} WHERE id=?1"))?.exists([id])?)
    };
    let dims: Vec<(i64, String)> = db
        .prepare_cached("SELECT id, refs FROM dim WHERE kind<>'tag'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, text) in dims {
        let mut refs = Vec::new();
        let mut gone = false;
        for part in text.split(';') {
            let Some(mut r) = super::parse_ref(part) else {
                refs.push(part.to_string());
                continue;
            };
            use DimRef as D;
            let named: Vec<(&str, &mut i64)> = match &mut r {
                D::Point(_) => vec![],
                D::OpeningEdge { opening, .. } => vec![("opening", opening)],
                D::GridAt { grid, wall, .. } => vec![("grid", grid), ("wall", wall)],
                D::WallEnd { wall, .. } | D::AxisEnd { wall, .. } | D::AxisLine { wall } => vec![("wall", wall)],
                D::ArcFace { wall, .. } | D::WallLevel { wall, .. } => vec![("wall", wall)],
            };
            for (table, n) in named {
                if *n > 0 && !there(table, *n)? {
                    (*n, gone) = (-*n, true);
                }
            }
            refs.push(super::ref_text(&r));
        }
        if gone {
            inv = inv.restore(db, "dim", "id", id)?;
            db.execute("UPDATE dim SET refs=?1 WHERE id=?2", params![refs.join(";"), id])?;
        }
    }
    inv = crate::measure::let_go(db, inv)?;
    let listed = "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1";
    if !db.prepare_cached(listed)?.exists(["issue_elem"])? {
        return Ok(inv);
    }
    let elems: Vec<(i64, i64, String, i64)> = db
        .prepare_cached("SELECT rowid, issue, tbl, ref FROM issue_elem WHERE tbl<>''")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut noted = std::collections::BTreeSet::new();
    for (row, issue, table, id) in elems {
        // a negative id is a roof drawn from a shell, not a row of its table
        if id <= 0 || !crate::topics::is_element_table(&table) || there(&table, id)? {
            continue;
        }
        if noted.insert(issue) {
            inv = inv.restore(db, "issue_elem", "issue", issue)?;
        }
        // one with an outside GUID stays as an unmatched row, so a re-export loses nothing
        db.execute("DELETE FROM issue_elem WHERE rowid=?1 AND guid IS NULL", [row])?;
        db.execute("UPDATE issue_elem SET tbl='', ref=0 WHERE rowid=?1", [row])?;
    }
    Ok(inv)
}

/// Tags of deleted hosts and numbers of deleted openings are removed (undo restores them).
pub(crate) fn cascade(db: &Connection) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    inv = let_go(db, inv)?;
    for (id, s) in tag_rows(db, None)? {
        if !exists(db, s.host)? {
            inv = inv.restore(db, "dim", "id", id)?;
            db.execute("DELETE FROM dim WHERE id=?1", [id])?;
        }
    }
    let gone: Vec<(i64, i64, Value, String)> = {
        let mut st = db.prepare_cached(
            "SELECT rowid, ref, value, unit FROM prop p WHERE kind='opening' AND key='mark'
             AND NOT EXISTS (SELECT 1 FROM opening o WHERE o.id=p.ref)",
        )?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?;
        v
    };
    // rowid is preserved: otherwise undoing a batch operation with a prop would delete the restored number
    for (row, r, v, u) in gone {
        inv = inv.sql(
            "INSERT OR REPLACE INTO prop(rowid,kind,ref,key,value,unit) VALUES (?1,'opening',?2,'mark',?3,?4)",
            vec![Value::Integer(row), Value::Integer(r), v, Value::Text(u)],
        );
        db.execute(
            "DELETE FROM prop WHERE kind='opening' AND ref=?1 AND key='mark'",
            [r],
        )?;
    }
    Ok(inv)
}

/// Integrity: a tag without a host, a number without an opening.
pub(crate) fn issues(db: &Connection) -> Result<Vec<crate::integrity::Issue>, Error> {
    let mut out = vec![];
    for (id, s) in tag_rows(db, None)? {
        if !exists(db, s.host)? {
            out.push(crate::integrity::Issue {
                table: "dim".into(),
                id,
                problem: format!("tag of missing {} {}", s.host.table(), s.host.id()),
            });
        }
    }
    let mut st = db.prepare(
        "SELECT ref FROM prop p WHERE kind='opening' AND key='mark'
         AND NOT EXISTS (SELECT 1 FROM opening o WHERE o.id=p.ref)",
    )?;
    for r in st.query_map([], |r| r.get::<_, i64>(0))? {
        out.push(crate::integrity::Issue {
            table: "prop".into(),
            id: r?,
            problem: "mark of missing opening".into(),
        });
    }
    Ok(out)
}

/// Next number in a series: the last digit group plus 1, preserving width ("009" -> "010",
/// "D9" -> "D10"); a letter after the digits advances to the next one ("101a" -> "101b"); otherwise "...1" is appended.
pub fn next_mark(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let digits = cs.iter().rev().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let head: String = cs[..cs.len() - digits].iter().collect();
        let tail: String = cs[cs.len() - digits..].iter().collect();
        let n: u128 = tail.parse().unwrap_or(0) + 1;
        return format!("{head}{n:0digits$}");
    }
    match cs.last() {
        Some(&c) if c.is_ascii_alphabetic() && c != 'z' && c != 'Z' => {
            let mut v = cs.clone();
            *v.last_mut().unwrap() = (c as u8 + 1) as char;
            v.into_iter().collect()
        }
        _ => format!("{s}1"),
    }
}

/// Level hosts of categories `cats`.
fn hosts(db: &Connection, level: i64, cats: &[TagCat]) -> Result<Vec<TagHost>, Error> {
    let ids = |sql: &str| -> Result<Vec<i64>, Error> {
        let mut st = db.prepare(sql)?;
        let v = st
            .query_map([level], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    };
    let mut out = vec![];
    for c in cats {
        match c {
            TagCat::Door => out.extend(
                ids("SELECT o.id FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 AND o.kind='door' ORDER BY o.id")?
                    .into_iter()
                    .map(TagHost::Opening),
            ),
            TagCat::Window => out.extend(
                ids("SELECT o.id FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 AND o.kind='window' ORDER BY o.id")?
                    .into_iter()
                    .map(TagHost::Opening),
            ),
            TagCat::Room => out.extend(
                ids("SELECT id FROM room WHERE level=?1 ORDER BY id")?
                    .into_iter()
                    .map(TagHost::Room),
            ),
            TagCat::Wall => out.extend(
                ids("SELECT id FROM wall WHERE level=?1 ORDER BY id")?
                    .into_iter()
                    .map(TagHost::Wall),
            ),
            TagCat::Comp => out.extend(
                // a door or window is tagged by its opening
                ids("SELECT id FROM comp WHERE level=?1 AND id NOT IN (SELECT comp FROM opening_comp) ORDER BY id")?
                    .into_iter()
                    .map(TagHost::Comp),
            ),
        }
    }
    Ok(out)
}

/// Layout of new level tags on top of existing ones; None for a host means it does not exist.
fn plan_tags(
    m: &Model,
    level: i64,
    new: &[TagHost],
    leader: bool,
) -> Result<Vec<TagSpec>, Error> {
    plan_tags_without(m, level, new, leader, &BTreeSet::new())
}

/// [`plan_tags`] where the tags `skip` do not count as obstacles (they are being placed again).
fn plan_tags_without(
    m: &Model,
    level: i64,
    new: &[TagHost],
    leader: bool,
    skip: &BTreeSet<i64>,
) -> Result<Vec<TagSpec>, Error> {
    let db = &m.db;
    let through = m.tag_hosts_through(level)?;
    let mut cx = Ctx {
        db,
        walls: BTreeMap::new(),
    };
    let mut types = tag_types::Types::load(db)?;
    let rows = tag_rows(db, Some(level))?;
    types.expect(rows.iter().map(|(id, s)| (*id, s.host)), new);
    let mut again: BTreeMap<TagHost, i64> = BTreeMap::new();
    let named: BTreeSet<TagHost> = rows.iter().map(|r| r.1.host).chain(new.iter().copied()).collect();
    let k = paper_k(m, AnnoView::Plan(level))?;
    let mut obs = bins::Obstacles::new(wall_segs(&mut cx, level, &through)?);
    for (id, s) in rows {
        if skip.contains(&id) {
            again.insert(s.host, id);
            continue;
        }
        if let Some(mut i) = host_info(&mut cx, s.host)?.filter(|i| i.level == level || through.contains(&s.host)) {
            types.fill(&mut cx, s.host, types.of_tag(id), &mut i)?;
            let (w, h) = tag_size(i.cat, &i.text);
            let (c, half) = (i.anchor + v2(s.offset.0, s.offset.1), v2(w, h) * (k / 2.0));
            obs.add_box((c - half, c + half));
        }
    }
    room_names(db, level, &named, k, &mut obs)?;
    let mut out = vec![];
    let mut fronts = Fronts::default();
    for &h in new {
        let mut info = host_to_place(&mut cx, &mut fronts, h)?
            .ok_or_else(|| Error::Invalid(format!("tag: no such {} {}", h.table(), h.id())))?;
        let ty = match again.get(&h) {
            Some(id) => types.of_tag(*id),
            None => types.default_of(info.cat),
        };
        types.fill(&mut cx, h, ty, &mut info)?;
        // a tag put back where the program wants it may stand far off; a new one without "leader"
        // only when nothing near is free, and a tag far off has a leader in any case
        let may_lead = leader || again.contains_key(&h);
        let (off, b, far) = auto_offset(&info, &obs, !may_lead, k);
        obs.add_box(b);
        out.push(TagSpec {
            level: if through.contains(&h) { level } else { info.level },
            host: h,
            offset: off,
            leader: leader || far,
        });
    }
    Ok(out)
}

/// The names the plan writes in rooms are obstacles too, but for the rooms a tag names (`named`).
fn room_names(db: &Connection, level: i64, named: &BTreeSet<TagHost>, k: f64, obs: &mut bins::Obstacles) -> Result<(), Error> {
    let mut st = db.prepare_cached("SELECT id, name, number, px, py FROM room WHERE level=?1 ORDER BY id")?;
    let rows: Vec<(i64, TagText, V2)> = st
        .query_map([level], |r| {
            let text = TagText { name: r.get(1)?, mark: r.get(2)?, ..Default::default() };
            Ok((r.get(0)?, text, v2(r.get(3)?, r.get(4)?)))
        })?
        .collect::<Result<_, _>>()?;
    for (id, text, at) in rows {
        if !named.contains(&TagHost::Room(id)) {
            let (w, h) = tag_size(TagCat::Room, &text);
            let half = v2(w, h) * (k / 2.0);
            obs.add_box((at - half, at + half));
        }
    }
    Ok(())
}

/// Which walls stand at the outside, for many walls of a level: the footprints of the level are
/// read once and each wall is looked at once. Lives as long as the [`Ctx`] it is used with.
#[derive(Default)]
pub(super) struct Fronts {
    feet: BTreeMap<i64, Vec<(i64, Vec<V2>)>>,
    known: BTreeMap<(i64, i64), Option<u8>>,
}

/// Exterior face of a straight wall: a ray outward from the face midpoint hits no other walls.
pub(super) fn exterior_face(cx: &mut Ctx, fronts: &mut Fronts, level: i64, id: i64) -> Result<u8, Error> {
    Ok(exterior_face_of(cx, fronts, level, id)?.unwrap_or(1))
}

/// Side of the wall's left normal that faces outside: +1 / -1; 0 when neither face is exterior.
fn exterior_side(cx: &mut Ctx, fronts: &mut Fronts, level: i64, id: i64) -> Result<f64, Error> {
    let Some(face) = exterior_face_of(cx, fronts, level, id)? else {
        return Ok(0.0);
    };
    Ok(cx.wall(id)?.map_or(0.0, |w| if w.face(face) >= w.face(1 - face) { 1.0 } else { -1.0 }))
}

fn exterior_face_of(cx: &mut Ctx, fronts: &mut Fronts, level: i64, id: i64) -> Result<Option<u8>, Error> {
    if let Some(face) = fronts.known.get(&(level, id)) {
        return Ok(*face);
    }
    if !fronts.feet.contains_key(&level) {
        fronts.feet.insert(level, feet_of(cx, level)?);
    }
    let face = free_face(cx, &fronts.feet[&level], id)?;
    fronts.known.insert((level, id), face);
    Ok(face)
}

/// Footprints of the walls of a level, by wall.
fn feet_of(cx: &mut Ctx, level: i64) -> Result<Vec<(i64, Vec<V2>)>, Error> {
    let ids: Vec<i64> = {
        let mut st = cx.db.prepare("SELECT id FROM wall WHERE level=?1")?;
        let v = st
            .query_map([level], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        v
    };
    let mut feet = vec![];
    for o in ids {
        if let Some(w) = cx.wall(o)? {
            let (o0, o1, l) = (w.face(0), w.face(1), w.len());
            let n = if w.arc.is_some() { 16 } else { 1 };
            let mut ring: Vec<V2> = (0..=n).map(|k| w.at(l * k as f64 / n as f64, o0)).collect();
            ring.extend((0..=n).rev().map(|k| w.at(l * k as f64 / n as f64, o1)));
            feet.push((o, ring));
        }
    }
    Ok(feet)
}

/// The face of wall `id` with none of the other footprints in front of its middle.
fn free_face(cx: &mut Ctx, feet: &[(i64, Vec<V2>)], id: i64) -> Result<Option<u8>, Error> {
    let Some(w) = cx.wall(id)? else {
        return Ok(None);
    };
    let l = w.len();
    for face in [1u8, 0] {
        let (m, oth) = (w.at(l / 2.0, w.face(face)), w.at(l / 2.0, w.face(1 - face)));
        let d = m - oth;
        let n = d * (1.0 / d.len().max(1e-12));
        if feet.iter().all(|(o, f)| *o == id || !dim::ray_hits(m + n * 1e-4, n, f, 0.0)) {
            return Ok(Some(face));
        }
    }
    Ok(None)
}

impl Model {
    /// Tags in one operation (one undo step).
    pub fn add_tags(&mut self, specs: &[TagSpec]) -> Result<Vec<i64>, Error> {
        for s in specs {
            if !(s.offset.0.is_finite() && s.offset.1.is_finite()) {
                return Err(Error::Invalid("tag offset must be finite".into()));
            }
            if !exists(&self.db, s.host)? {
                return Err(Error::Invalid(format!(
                    "tag: no such {} {}",
                    s.host.table(),
                    s.host.id()
                )));
            }
        }
        self.op("tag_add", |db| {
            let mut inv = Inv::default();
            let mut ids = vec![];
            for s in specs {
                let id = insert(db, s)?;
                inv = inv.delete("dim", "id", id);
                ids.push(id);
            }
            Ok((ids.clone(), ids.first().copied().unwrap_or(0), inv))
        })
    }

    /// Tag an element on click: the position is the first free spot next to the host.
    pub fn tag_element(&mut self, level: i64, host: TagHost, leader: bool) -> Result<i64, Error> {
        let specs = plan_tags(self, level, &[host], leader)?;
        Ok(self.add_tags(&specs)?[0])
    }

    /// Walls of lower levels that the plan of `level` cuts, with their doors and windows: they
    /// can be tagged on this plan too.
    pub fn tag_hosts_through(&self, level: i64) -> Result<BTreeSet<TagHost>, Error> {
        let prims = self.walls_through(level, self.plan_view_range(level).cut)?;
        let host = |p| match crate::view_gfx::prim_ref(p)? {
            ("wall", id) => Some(TagHost::Wall(id)),
            ("opening", id) => Some(TagHost::Opening(id)),
            _ => None,
        };
        Ok(prims.iter().filter_map(host).collect())
    }

    /// Hosts of categories `cats` the plan of the level shows that have no tag on it.
    pub fn untagged(&self, level: i64, cats: &[TagCat]) -> Result<Vec<TagHost>, Error> {
        let have: BTreeSet<TagHost> = tag_rows(&self.db, Some(level))?.into_iter().map(|(_, s)| s.host).collect();
        let mut out = hosts(&self.db, level, cats)?;
        for h in self.tag_hosts_through(level)? {
            if tag_types::cat_of(&self.db, h)?.is_some_and(|c| cats.contains(&c)) {
                out.push(h);
            }
        }
        out.retain(|h| !have.contains(h));
        Ok(out)
    }

    /// "Tag all": every untagged host of the categories, without overlaps, in one operation.
    pub fn tag_all(
        &mut self,
        level: i64,
        cats: &[TagCat],
        leader: bool,
    ) -> Result<Vec<i64>, Error> {
        let new = self.untagged(level, cats)?;
        if new.is_empty() {
            return Ok(vec![]);
        }
        let specs = plan_tags(self, level, &new, leader)?;
        self.add_tags(&specs)
    }

    /// Head offsets and leaders of the tags of `specs`' hosts, one operation; a host with no
    /// tag on its level is skipped. The count of tags moved.
    pub fn place_tags(&mut self, specs: &[TagSpec]) -> Result<usize, Error> {
        if specs
            .iter()
            .any(|s| !(s.offset.0.is_finite() && s.offset.1.is_finite()))
        {
            return Err(Error::Invalid("tag offset must be finite".into()));
        }
        let mut have: BTreeMap<(i64, TagHost), (i64, TagSpec)> = BTreeMap::new();
        let levels: BTreeSet<i64> = specs.iter().map(|s| s.level).collect();
        for lv in levels {
            for (id, t) in tag_rows(&self.db, Some(lv))? {
                have.insert((lv, t.host), (id, t));
            }
        }
        let mut moves = vec![];
        let by_hand = hand::hand_ids(&self.db)?;
        for s in specs {
            if let Some((id, t)) = have.get(&(s.level, s.host)) {
                if by_hand.contains(id) {
                    continue;
                }
                if t.offset != s.offset || t.leader != s.leader {
                    moves.push((*id, *s));
                }
            }
        }
        if moves.is_empty() {
            return Ok(0);
        }
        self.op("tag_place", |db| {
            let mut inv = Inv::default();
            for (id, s) in &moves {
                inv = inv.restore(db, "dim", "id", *id)?;
                db.execute(
                    "UPDATE dim SET dx=?2, dy=?3, side=?4 WHERE id=?1 AND kind='tag'",
                    params![id, s.offset.0, s.offset.1, if s.leader { 1.0 } else { 0.0 }],
                )?;
            }
            Ok((moves.len(), moves[0].0, inv))
        })
    }

    /// New head offset (a manual shift is kept: the host moves the tag as a whole).
    pub fn move_tag(&mut self, id: i64, offset: P) -> Result<(), Error> {
        if !(offset.0.is_finite() && offset.1.is_finite()) {
            return Err(Error::Invalid("tag offset must be finite".into()));
        }
        self.op("tag_move", |db| {
            let inv = Inv::default().restore(db, "dim", "id", id)?;
            let n = db.execute(
                "UPDATE dim SET dx=?2, dy=?3, annot_hand=COALESCE(annot_hand,0)|1 WHERE id=?1 AND kind='tag'",
                params![id, offset.0, offset.1],
            )?;
            if n == 0 {
                return Err(Error::Invalid(format!("no such tag {id}")));
            }
            Ok(((), id, inv))
        })
    }

    pub fn set_tag_leader(&mut self, id: i64, leader: bool) -> Result<(), Error> {
        self.op("tag_leader", |db| {
            let inv = Inv::default().restore(db, "dim", "id", id)?;
            let n = db.execute(
                "UPDATE dim SET side=?2 WHERE id=?1 AND kind='tag'",
                params![id, if leader { 1.0 } else { 0.0 }],
            )?;
            if n == 0 {
                return Err(Error::Invalid(format!("no such tag {id}")));
            }
            Ok(((), id, inv))
        })
    }

    pub fn delete_tag(&mut self, id: i64) -> Result<(), Error> {
        self.op("tag_delete", |db| {
            let inv = Inv::default().restore(db, "dim", "id", id)?;
            if db.execute("DELETE FROM dim WHERE id=?1 AND kind='tag'", [id])? == 0 {
                return Err(Error::Invalid(format!("no such tag {id}")));
            }
            Ok(((), id, inv))
        })
    }

    /// Level tags with the hosts' current positions; tags of vanished hosts are skipped.
    pub fn tags(&self, level: i64) -> Result<Vec<Tag>, Error> {
        let mut cx = Ctx {
            db: &self.db,
            walls: BTreeMap::new(),
        };
        let mut out = vec![];
        let extra = hand::extras(&self.db, level)?;
        let mut types = tag_types::Types::load(&self.db)?;
        let rows = tag_rows(&self.db, Some(level))?;
        types.expect(rows.iter().map(|(id, s)| (*id, s.host)), &[]);
        let mut through: Option<BTreeSet<TagHost>> = None;
        for (id, spec) in rows {
            if let Some(mut i) = host_info(&mut cx, spec.host)? {
                // the tag stays on its plan and shows while the plan shows the host
                if i.level != level {
                    if through.is_none() {
                        through = Some(self.tag_hosts_through(level)?);
                    }
                    if !through.as_ref().is_some_and(|t| t.contains(&spec.host)) {
                        continue;
                    }
                }
                types.fill(&mut cx, spec.host, types.of_tag(id), &mut i)?;
                let head = i.anchor + v2(spec.offset.0, spec.offset.1);
                out.push(Tag {
                    id,
                    spec,
                    cat: i.cat,
                    anchor: (i.anchor.x, i.anchor.y),
                    head: (head.x, head.y),
                    text: i.text,
                    hand: extra.get(&id).is_some_and(|e| e.0),
                    orient: extra.get(&id).map_or_else(Default::default, |e| e.2),
                    angle: extra.get(&id).map_or(0.0, |e| e.2.angle(i.along)),
                    elbow: extra
                        .get(&id)
                        .and_then(|e| e.1)
                        .map(|o| (i.anchor.x + o.0, i.anchor.y + o.1)),
                });
            }
        }
        // read only when a type shows it
        let says = |t: &Tag| t.text.rows.iter().flatten().flatten().any(|c| c.val == TagVal::Finish);
        if out.iter().any(says) {
            let finishes = self.plan_room_finishes(level);
            for t in &mut out {
                if let (true, TagHost::Room(id)) = (says(t), t.spec.host) {
                    t.text.finish = finishes.get(&id).cloned();
                }
            }
        }
        Ok(out)
    }

    /// Host number/mark: an opening uses `prop mark`, a room uses its number.
    pub fn mark(&self, host: TagHost) -> Result<String, Error> {
        match host {
            TagHost::Opening(id) => mark_of(&self.db, id),
            TagHost::Room(id) => Ok(self
                .db
                .query_row("SELECT number FROM room WHERE id=?1", [id], |r| r.get(0))
                .optional()?
                .ok_or_else(|| Error::Invalid(format!("no such room {id}")))?),
            _ => Err(Error::Invalid(
                "only doors, windows and rooms are numbered".into(),
            )),
        }
    }

    /// [`Model::mark`] of every numbered door and window, in one query.
    pub fn opening_marks(&self) -> Result<std::collections::HashMap<i64, String>, Error> {
        let mut st = self.db.prepare_cached("SELECT ref, value FROM prop WHERE kind='opening' AND key='mark'")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, val_text(r.get::<_, Value>(1)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Set the number (one operation). An empty string clears the opening's number.
    pub fn set_mark(&mut self, host: TagHost, text: &str) -> Result<(), Error> {
        let text = text.trim().to_string();
        match host {
            TagHost::Opening(id) => self.op("tag_mark", |db| {
                let n: i64 =
                    db.query_row("SELECT count(*) FROM opening WHERE id=?1", [id], |r| r.get(0))?;
                if n == 0 {
                    return Err(Error::Invalid(format!("no such opening {id}")));
                }
                let old: Option<(Value, String)> = db
                    .query_row(
                        "SELECT value, unit FROM prop WHERE kind='opening' AND ref=?1 AND key='mark'",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let inv = match old {
                    Some((v, u)) => Inv::default().sql(
                        "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES ('opening',?1,'mark',?2,?3)",
                        vec![Value::Integer(id), v, Value::Text(u)],
                    ),
                    None => Inv::default().sql(
                        "DELETE FROM prop WHERE kind='opening' AND ref=?1 AND key='mark'",
                        vec![Value::Integer(id)],
                    ),
                };
                if text.is_empty() {
                    db.execute(
                        "DELETE FROM prop WHERE kind='opening' AND ref=?1 AND key='mark'",
                        [id],
                    )?;
                } else {
                    db.execute(
                        "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES ('opening',?1,'mark',?2,'')",
                        params![id, text],
                    )?;
                }
                Ok(((), id, inv))
            }),
            TagHost::Room(id) => self.op("tag_mark", |db| {
                let inv = Inv::default().restore(db, "room", "id", id)?;
                if db.execute("UPDATE room SET number=?2 WHERE id=?1", params![id, text])? == 0 {
                    return Err(Error::Invalid(format!("no such room {id}")));
                }
                Ok(((), id, inv))
            }),
            _ => Err(Error::Invalid("only doors, windows and rooms are numbered".into())),
        }
    }

    /// Inline tag edit: number/mark (and the room name when `name` is given) in one operation.
    /// A pinned host is refused; an empty mark clears it.
    pub fn set_tag_text(
        &mut self,
        host: TagHost,
        mark: &str,
        name: Option<&str>,
    ) -> Result<(), Error> {
        let (kind, id) = match host {
            TagHost::Opening(id) => ("opening", id),
            TagHost::Room(id) => ("room", id),
            _ => return Err(Error::Invalid("only doors, windows and rooms are numbered".into())),
        };
        if self.is_pinned(kind, id)? {
            return Err(Error::Invalid("element is pinned".into()));
        }
        match (host, name) {
            (TagHost::Room(_), Some(name)) => {
                let (mark, name) = (mark.trim().to_string(), name.trim().to_string());
                self.op("tag_mark", |db| {
                    let inv = Inv::default().restore(db, "room", "id", id)?;
                    let n = db.execute(
                        "UPDATE room SET number=?2, name=?3 WHERE id=?1",
                        params![id, mark, name],
                    )?;
                    if n == 0 {
                        return Err(Error::Invalid(format!("no such room {id}")));
                    }
                    Ok(((), id, inv))
                })
            }
            _ => self.set_mark(host, mark),
        }
    }

    /// How many other hosts of the same group (doors, windows or rooms) already carry `mark`.
    pub fn other_marks(&self, host: TagHost, mark: &str) -> Result<i64, Error> {
        let mark = mark.trim();
        if mark.is_empty() {
            return Ok(0);
        }
        Ok(match host {
            TagHost::Opening(id) => self.db.query_row(
                "SELECT count(*) FROM prop p JOIN opening o ON o.id=p.ref                  WHERE p.kind='opening' AND p.key='mark' AND CAST(p.value AS TEXT)=?1 AND p.ref<>?2                  AND o.kind=(SELECT kind FROM opening WHERE id=?2)",
                params![mark, id],
                |r| r.get(0),
            )?,
            TagHost::Room(id) => self.db.query_row(
                "SELECT count(*) FROM room WHERE trim(number)=?1 AND id<>?2",
                params![mark, id],
                |r| r.get(0),
            )?,
            _ => 0,
        })
    }

    /// Chains for the selected straight walls on the exterior face: openings, grid axes, overall size.
    /// A repeat does not duplicate: identical manual dimensions are replaced. One operation.
    pub fn auto_dimension_walls(&mut self, level: i64, walls: &[i64]) -> Result<Vec<i64>, Error> {
        let specs = wall_specs(&self.db, level, walls)?;
        if specs.is_empty() {
            return Err(Error::Invalid("no straight walls to dimension".into()));
        }
        self.op("dim_auto_walls", |db| {
            let (ids, inv) = replace_linear(db, level, &specs)?;
            Ok((ids, level, inv))
        })
    }
}

/// `dim.auto` of the chains `dimension_loose_openings` makes: `auto_dimension` replaces its own (1).
const LOOSE: i64 = 2;

impl Model {
    /// The automatic dimensions of a whole level: the chains round its facades and those of the
    /// openings in partitions. Every command that dimensions a level calls this one.
    pub fn dimension_level(&mut self, level: i64) -> Result<Vec<i64>, Error> {
        let mut ids = self.auto_dimension(level)?;
        ids.extend(self.dimension_loose_openings(level)?);
        Ok(ids)
    }

    /// Opening chains for the walls of `level` whose openings no other dimension refers to: the
    /// chains round the facades leave partitions out. A repeat brings its earlier chains up to date
    /// and takes the place of the same dimension from a selected wall; those edited by hand stay.
    /// The ids of the new dimensions.
    pub fn dimension_loose_openings(&mut self, level: i64) -> Result<Vec<i64>, Error> {
        // (id, edited by hand, what it is)
        let made: Vec<(i64, bool, String)> = {
            let mut st = self.db.prepare(
                "SELECT id, COALESCE(annot_hand,0)&1, refs, dx, dy, side, offset, tier FROM dim WHERE level=?1 AND auto=?2 ORDER BY id",
            )?;
            let v = st
                .query_map([level, LOOSE], |r| {
                    let key = chain_key(&r.get::<_, String>(2)?, [r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?], r.get(7)?);
                    Ok((r.get(0)?, r.get::<_, i64>(1)? == 1, key))
                })?
                .collect::<Result<_, _>>()?;
            v
        };
        let own: BTreeSet<i64> = made.iter().map(|d| d.0).collect();
        // from the rows, not `dims`: under `hold_derived` a new dimension has no figure yet
        let held: BTreeSet<i64> = {
            let mut st = self.db.prepare(&format!("SELECT {} FROM dim WHERE level=?1 ORDER BY id", super::COLS))?;
            let rows = st.query_map([level], super::read_spec)?.collect::<Result<Vec<_>, _>>()?;
            rows.into_iter()
                .filter(|(id, _)| !own.contains(id))
                .filter_map(|(_, s)| s)
                .flat_map(|s| s.refs)
                .filter_map(|r| match r {
                    DimRef::OpeningEdge { opening, .. } => Some(opening),
                    _ => None,
                })
                .collect()
        };
        let loose: Vec<(i64, i64)> = {
            let mut st = self.db.prepare(
                "SELECT o.id, o.wall FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 ORDER BY o.wall, o.id",
            )?;
            let v = st.query_map([level], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            v
        };
        let mut walls: Vec<i64> = loose.into_iter().filter(|o| !held.contains(&o.0)).map(|o| o.1).collect();
        walls.dedup();
        let mut specs = wall_specs(&self.db, level, &walls)?;
        let mut dealt = dealt_with(&self.db, level, LOOSE)?;
        dealt.extend(dealt_with(&self.db, level, 0)?);
        specs.retain(|s| s.refs.iter().any(|r| matches!(r, DimRef::OpeningEdge { .. })) && !dealt.contains(&refs_text(&s.refs)));
        let key = |s: &DimSpec| chain_key(&refs_text(&s.refs), [s.dir.0, s.dir.1, s.side, s.offset], s.tier);
        let wanted: BTreeSet<String> = specs.iter().map(&key).collect();
        let (mut stand, mut stale) = (BTreeSet::new(), vec![]);
        for (id, _, k) in made.into_iter().filter(|d| !d.1) {
            if !wanted.contains(&k) || !stand.insert(k) {
                stale.push(id);
            }
        }
        specs.retain(|s| stand.insert(key(s)));
        let again: BTreeSet<String> = specs.iter().map(|s| refs_text(&s.refs)).collect();
        {
            let mut st = self.db.prepare(
                "SELECT id, refs FROM dim WHERE level=?1 AND auto=0 AND kind='linear' AND COALESCE(annot_hand,0)&1=0 ORDER BY id",
            )?;
            for row in st.query_map([level], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                let (id, refs) = row?;
                if again.contains(&refs) {
                    stale.push(id);
                }
            }
        }
        if specs.is_empty() && stale.is_empty() {
            return Ok(vec![]);
        }
        self.op("dim_auto_walls", |db| {
            let worn = crate::annot_text::WornStyles::of(db, &stale)?;
            let mut inv = Inv::default();
            for id in stale {
                inv = inv.restore(db, "dim", "id", id)?;
                db.execute("DELETE FROM dim WHERE id=?1", [id])?;
            }
            let mut ids = vec![];
            for s in &specs {
                let id = super::insert(db, s)?;
                db.execute("UPDATE dim SET auto=?2 WHERE id=?1", [id, LOOSE])?;
                worn.put(db, id, &refs_text(&s.refs))?;
                inv = Inv::default().delete("dim", "id", id).then(inv);
                ids.push(id);
            }
            Ok((ids, level, inv))
        })
    }
}

/// A dimension of a chain as text: the same text, the same line on the drawing.
fn chain_key(refs: &str, at: [f64; 4], tier: i32) -> String {
    // a zero may come back from the file without its sign
    format!("{refs}|{:?}|{tier}", at.map(|x| x + 0.0))
}

/// New manual dimensions replacing identical old ones.
pub(super) fn replace_linear(
    db: &Connection,
    level: i64,
    specs: &[DimSpec],
) -> Result<(Vec<i64>, Inv), Error> {
    let mut inv = Inv::default();
    let old: Vec<(i64, String, String, bool)> = {
        let mut st = db.prepare(
            "SELECT id, kind, refs, COALESCE(annot_hand,0)&1 FROM dim WHERE level=?1 AND (auto=0 OR (auto=2 AND COALESCE(annot_hand,0)&1=0)) AND kind<>'tag'",
        )?;
        let v = st
            .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? == 1)))?
            .collect::<Result<_, _>>()?;
        v
    };
    // what an edited dimension was made from counts as made: its chain is not made again beside it
    let dealt = dealt_with(db, level, 0)?;
    let mut ids = vec![];
    let mut seen = BTreeSet::new();
    for s in specs {
        let refs = refs_text(&s.refs);
        // a wall repeated in the selection does not produce double chains
        if !seen.insert(refs.clone()) {
            continue;
        }
        // a dimension the user edited stays as it is; the same one is not made again
        if dealt.contains(&refs) {
            continue;
        }
        let gone: Vec<i64> = old.iter().filter(|(_, k, r, _)| *r == refs && k == "linear").map(|o| o.0).collect();
        let worn = crate::annot_text::WornStyles::of(db, &gone)?;
        for (id, k, r, _) in &old {
            if *r == refs && k == "linear" {
                inv = inv.restore(db, "dim", "id", *id)?;
                db.execute("DELETE FROM dim WHERE id=?1", [id])?;
            }
        }
        let id = super::insert(db, s)?;
        worn.put(db, id, &refs)?;
        inv = Inv::default().delete("dim", "id", id).then(inv);
        ids.push(id);
    }
    Ok((ids, inv))
}

fn wall_specs(db: &Connection, level: i64, walls: &[i64]) -> Result<Vec<DimSpec>, Error> {
    let mut cx = Ctx {
        db,
        walls: BTreeMap::new(),
    };
    let grids: Vec<i64> = {
        let mut st = db.prepare("SELECT id FROM grid WHERE bulge=0 ORDER BY id")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        v
    };
    let mut out = vec![];
    let mut fronts = Fronts::default();
    for &wid in walls {
        let Some(w) = cx.wall(wid)? else { continue };
        if w.arc.is_some() || w.len() < 1e-6 {
            continue;
        }
        let (a, b) = (v2(w.a.0, w.a.1), v2(w.b.0, w.b.1));
        let dir = (b - a) * (1.0 / (b - a).len());
        let face = exterior_face(&mut cx, &mut fronts, level, wid)?;
        let w = cx.wall(wid)?.expect("wall cached");
        // outward is left of the axis when this face is left of the opposite one
        let side = if w.face(face) >= w.face(1 - face) {
            1.0
        } else {
            -1.0
        };
        let base = DimRef::WallEnd {
            wall: wid,
            face,
            end: 0,
        };
        let ends = [
            base,
            DimRef::WallEnd {
                wall: wid,
                face,
                end: 1,
            },
        ];
        let mut tier = 0;
        let mut chain =
            |refs: Vec<DimRef>, cx: &mut Ctx, out: &mut Vec<DimSpec>| -> Result<bool, Error> {
                let mut pts = vec![];
                for r in &refs {
                    if let Some(p) = cx.point(r)? {
                        pts.push((*r, p.2));
                    }
                }
                let vs: Vec<V2> = pts.iter().map(|p| p.1).collect();
                let pairs = dim::chain(&vs, dir, 1e-6);
                if pairs.is_empty() {
                    return Ok(false);
                }
                for (i, j) in pairs {
                    out.push(DimSpec {
                        level,
                        kind: DimKind::Linear,
                        refs: vec![pts[i].0, pts[j].0, base],
                        dir: (dir.x, dir.y),
                        side,
                        offset: 0.0,
                        tier,
                        auto: false,
                    });
                }
                tier += 1;
                Ok(true)
            };
        let ops: Vec<i64> = {
            let mut st = db.prepare("SELECT id FROM opening WHERE wall=?1 ORDER BY along")?;
            let v = st
                .query_map([wid], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            v
        };
        if !ops.is_empty() {
            let mut refs = ends.to_vec();
            for o in &ops {
                for edge in [0u8, 1] {
                    refs.push(DimRef::OpeningEdge {
                        opening: *o,
                        edge,
                        face,
                    });
                }
            }
            chain(refs, &mut cx, &mut out)?;
        }
        let len = cx.wall(wid)?.map_or(0.0, |w| w.len());
        let mut grefs = vec![];
        for &g in &grids {
            let r = DimRef::GridAt { grid: g, wall: wid, side: 0 };
            if let Some((_, t, _)) = cx.point(&r)? {
                if t > -1e-6 && t < len + 1e-6 {
                    grefs.push(r);
                }
            }
        }
        if !grefs.is_empty() {
            let mut refs = ends.to_vec();
            refs.extend(grefs);
            chain(refs, &mut cx, &mut out)?;
        }
        chain(ends.to_vec(), &mut cx, &mut out)?;
    }
    Ok(out)
}

/// An annotation a deletion takes along (`tag`: the tag is removed) or orphans (a dimension).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotLoss {
    pub id: i64,
    pub tag: bool,
    /// The deleted element (table, id) it goes with: for a tag of a door in a deleted wall, the wall.
    pub owner: (String, i64),
}

impl Model {
    /// Annotations a deletion of `items` (table, id) touches, as the delete itself does it: a wall
    /// takes its openings and hosted components, a slab its hosted components; tags of every row
    /// that goes are removed, dimensions measuring a wall or opening that goes become orphans.
    /// Each annotation once, in id order.
    pub fn annotations_of_deleted(&self, items: &[(&str, i64)]) -> Result<Vec<AnnotLoss>, Error> {
        // (table, id) of every row that goes -> the item it goes with
        let mut gone: BTreeMap<(String, i64), (String, i64)> = BTreeMap::new();
        for &(t, id) in items {
            gone.insert((t.to_string(), id), (t.to_string(), id));
        }
        let hosted = [
            ("wall", "SELECT id FROM opening WHERE wall=?1", "opening"),
            ("wall", "SELECT id FROM comp WHERE host_wall=?1", "comp"),
            ("slab", "SELECT id FROM comp WHERE host_slab=?1", "comp"),
            ("roof", "SELECT id FROM comp WHERE host_roof=?1", "comp"),
        ];
        for &(t, id) in items {
            for (host, sql, table) in hosted {
                if t != host {
                    continue;
                }
                let mut st = self.db.prepare_cached(sql)?;
                let ids: Vec<i64> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
                for h in ids {
                    gone.entry((table.to_string(), h)).or_insert_with(|| (t.to_string(), id));
                }
            }
        }
        let owner = |table: &str, id: i64| gone.get(&(table.to_string(), id)).cloned();
        let mut out = vec![];
        for (id, s) in tag_rows(&self.db, None)? {
            if let Some(o) = owner(s.host.table(), s.host.id()) {
                out.push(AnnotLoss { id, tag: true, owner: o });
            }
        }
        let mut st = self.db.prepare("SELECT id, refs FROM dim WHERE kind<>'tag' ORDER BY id")?;
        let dims: Vec<(i64, String)> =
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for (id, refs) in dims {
            let hit = refs.split(';').filter_map(super::parse_ref).find_map(|r| match r {
                DimRef::WallEnd { wall, .. }
                | DimRef::AxisEnd { wall, .. }
                | DimRef::AxisLine { wall }
                | DimRef::ArcFace { wall, .. }
                | DimRef::WallLevel { wall, .. }
                | DimRef::GridAt { wall, .. } => owner("wall", wall),
                DimRef::OpeningEdge { opening, .. } => owner("opening", opening),
                DimRef::Point(_) => None,
            });
            if let Some(o) = hit {
                out.push(AnnotLoss { id, tag: false, owner: o });
            }
        }
        out.sort_by_key(|a| a.id);
        Ok(out)
    }
}

#[path = "annot_arrange.rs"]
mod arrange;
#[path = "annot_tags_bins.rs"]
mod bins;
#[path = "annot_hand.rs"]
mod hand;
pub use hand::{TagAlign, TagOrient};
#[path = "annot_tag_types.rs"]
mod tag_types;
pub(crate) use tag_types::migrate as tag_types_migrate;
pub use tag_types::{TagCell, TagFmt, TagPart, TagSrc, TagType, TagUnit, TagVal};
#[path = "annot_tag_views.rs"]
mod tag_views;
pub(crate) use tag_views::drop_view as drop_section_tags;
pub(crate) use hand::{claim as hand_claim, dealt_with, migrate as hand_migrate, note_source};

#[cfg(test)]
#[path = "annot_tags_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "annot_hand_tests.rs"]
mod hand_tests;
#[cfg(test)]
#[path = "annot_tag_types_tests.rs"]
mod tag_types_tests;
