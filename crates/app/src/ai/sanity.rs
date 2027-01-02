// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Geometric sanity and IDS of what the assistant built, as a compact list of coded errors for
//! the repair loop of `critic_hook`. Only what the plan checks and the realism critic do not
//! already say: degenerate sizes, openings outside the height of their host, levels at one
//! elevation, overlapping straight walls of one level and the project's stored IDS.

use ddc_model::Model;
use rusqlite::Connection;

/// Below this a size counts as zero, m.
const ZERO: f64 = 1e-3;
/// Least common length of two collinear walls that counts as an overlap, m.
const OVERLAP: f64 = 0.01;
/// IDS failures taken into one list; the rest is counted by the IDS tool.
const IDS_MAX: usize = ddc_ai::limits::SANITY_IDS.us();

pub type Key = (String, i64);

#[derive(Clone, Debug, PartialEq)]
pub struct SanityError {
    pub code: &'static str,
    pub el: Key,
    /// English, for the model.
    pub msg: String,
}

impl SanityError {
    fn new(code: &'static str, table: &str, id: i64, msg: String) -> Self {
        SanityError { code, el: (table.to_string(), id), msg }
    }

    /// `- [code] table#id: msg`, the line the model reads.
    pub fn line(&self) -> String {
        format!("- [{}] {}#{}: {}", self.code, self.el.0, self.el.1, self.msg)
    }
}

/// Every sanity error of the model; with `ids`, the stored IDS too. A failing query adds nothing:
/// the plan checks report a broken model on their own.
pub fn check(m: &mut Model, ids: bool) -> Vec<SanityError> {
    let mut out = geometry(m);
    if ids {
        ids_errors(m, &mut out);
    }
    out
}

/// The geometric part of [`check`], without the IDS.
pub fn geometry(m: &Model) -> Vec<SanityError> {
    let mut out = vec![];
    let db = m.sql();
    let _ = walls(db, &mut out);
    let _ = openings(db, &mut out);
    let _ = slabs(db, &mut out);
    let _ = levels(db, &mut out);
    let _ = blocked(db, &mut out);
    let _ = twins(db, &mut out);
    out
}

/// Faults listed to a write that no critic follows.
const NEW_MOST: usize = 8;

/// The geometric faults `m` has that `had` lacks, as warning lines of a tool reply.
pub fn new_since(m: &Model, had: &[SanityError]) -> Vec<String> {
    let new: Vec<SanityError> =
        geometry(m).into_iter().filter(|e| !had.iter().any(|h| h.code == e.code && h.el == e.el)).collect();
    let mut lines: Vec<String> =
        new.iter().take(NEW_MOST).map(|e| format!("[{}] {}:{}: {}", e.code, e.el.0, e.el.1, e.msg)).collect();
    if new.len() > NEW_MOST {
        lines.push(format!("and {} more", new.len() - NEW_MOST));
    }
    lines
}

/// Rooms that have a measured area now, with the name of their level.
pub fn enclosed_rooms(m: &Model) -> Vec<(i64, String)> {
    let level = |id: i64| m.sql().query_row("SELECT name FROM level WHERE id=?1", [id], |r| r.get::<_, String>(0)).unwrap_or_default();
    let rooms = crate::room_watch::rooms_on(m, None).unwrap_or_default();
    rooms.iter().filter(|r| r.enclosed).map(|r| (r.id, format!("{} on {}", r.label(), level(r.level)))).collect()
}

/// A warning line for each room of `had` that is still there and lost its closed boundary.
pub fn opened_rooms(m: &Model, had: &[(i64, String)]) -> Vec<String> {
    let now = crate::room_watch::rooms_on(m, None).unwrap_or_default();
    let open = |id: i64| now.iter().any(|r| r.id == id && !r.enclosed);
    let lost = had.iter().filter(|h| open(h.0)).take(NEW_MOST);
    lost.map(|(id, name)| format!("room:{id} ({name}) is left open: close its walls or separators again")).collect()
}

/// Names of the levels the elements stand on; an opening stands on the level of its wall.
pub fn levels_of(m: &Model, els: &[ddc_model::ElKey]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (table, id) in els.iter().take(500) {
        let sql = if table.as_str() == "opening" {
            "SELECT l.name FROM opening o JOIN wall w ON w.id=o.wall JOIN level l ON l.id=w.level WHERE o.id=?1".to_string()
        } else {
            format!("SELECT l.name FROM \"{table}\" x JOIN level l ON l.id=x.level WHERE x.id=?1")
        };
        // a table without a level column says nothing
        if let Ok(name) = m.sql().query_row(&sql, [id], |r| r.get::<_, String>(0)) {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

fn held_along(m: &Model, wall: i64, skip: i64) -> rusqlite::Result<Vec<(f64, f64)>> {
    let mut st = m.sql().prepare("SELECT along, width FROM opening WHERE wall=?1 AND id<>?2 ORDER BY along")?;
    let rows = st.query_map([wall, skip], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)))?.collect();
    rows
}

/// Where an opening `width` wide can stand along `wall`, clear of the others, in words.
pub fn free_along(m: &Model, wall: i64, width: f64, skip: i64, size: &dyn Fn(f64) -> String) -> String {
    let Ok(len) = m.wall_length(wall) else { return String::new() };
    let edge = m.opening_margin(wall, width).unwrap_or(0.0);
    let mut held = held_along(m, wall, skip).unwrap_or_default();
    held.push((len - edge, 0.0));
    let (mut from, mut said) = (edge, vec![]);
    for (at, w) in held {
        if at - from >= width - 1e-6 && said.len() < 4 {
            said.push(format!("{} to {}", size(from), size((at - width).max(from))));
        }
        from = from.max(at + w);
    }
    if said.is_empty() {
        format!("wall:{wall} is {} long with no free stretch of {}: give a narrower opening or another wall", size(len), size(width))
    } else {
        format!("on wall:{wall} ({} long) a {} opening fits at along {}", size(len), size(width), said.join(" or "))
    }
}

/// New openings that reach past their wall's ends or top, each with where it would fit.
pub fn misfit_openings(m: &Model, made: &[(String, i64)]) -> Vec<String> {
    let mut lines = vec![];
    for (name, id) in made {
        let row = m.sql().query_row(
            "SELECT o.wall, o.along, o.width, o.sill + o.height, w.height, w.top_profile IS NULL \
             FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1",
            [id],
            |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?, r.get::<_, bool>(5)?))
            },
        );
        let Ok((wall, along, width, head, high, flat)) = row else { continue };
        let Ok(len) = m.wall_length(wall) else { continue };
        let edge = m.opening_margin(wall, width).unwrap_or(0.0);
        if along < edge - 1e-6 || along + width > len - edge + 1e-6 {
            lines.push(format!("{name} reaches past its wall: {}", free_along(m, wall, width, *id, &|v| format!("{v:.3} m"))));
        }
        if flat && head > high + 1e-6 {
            lines.push(format!("{name} tops out at {head:.3} m, wall:{wall} is {high:.3} m high: give sill + height at most {high:.3}"));
        }
    }
    lines.truncate(NEW_MOST);
    lines
}

#[cfg(test)]
#[path = "model_tasks_tests.rs"]
mod model_tasks_tests;

type R = rusqlite::Result<()>;

fn walls(db: &Connection, out: &mut Vec<SanityError>) -> R {
    let mut st = db.prepare(
        "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, w.height, w.bulge,
                (SELECT coalesce(sum(t.thickness), 0) FROM wall_type_layer t WHERE t.wtype=w.wtype)
         FROM wall w ORDER BY w.id",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            [r.get::<_, f64>(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
            r.get::<_, f64>(6)?,
            r.get::<_, f64>(7)?,
            r.get::<_, f64>(8)?,
        ))
    })?;
    let mut straight: Vec<(i64, i64, [f64; 4])> = vec![];
    for r in rows {
        let (id, level, p, height, bulge, thick) = r?;
        let len = (p[2] - p[0]).hypot(p[3] - p[1]);
        if !(thick > ZERO) {
            out.push(SanityError::new("zero_thick", "wall", id, format!("wall type is {thick} m thick")));
        }
        if !(len > ZERO) {
            out.push(SanityError::new("zero_size", "wall", id, format!("axis is {len} m long")));
        } else if bulge == 0.0 {
            straight.push((id, level, p));
        }
        if !(height > ZERO) {
            out.push(SanityError::new("zero_size", "wall", id, format!("height is {height} m")));
        }
    }
    overlaps(&straight, out);
    Ok(())
}

/// Collinear straight walls of one level sharing more than `OVERLAP` of their axis: one stands in
/// the other. Sorted by the least x, so only walls whose x ranges meet are compared.
fn overlaps(walls: &[(i64, i64, [f64; 4])], out: &mut Vec<SanityError>) {
    let mut v: Vec<&(i64, i64, [f64; 4])> = walls.iter().collect();
    let minx = |p: &[f64; 4]| p[0].min(p[2]);
    let maxx = |p: &[f64; 4]| p[0].max(p[2]);
    v.sort_by(|a, b| (a.1, minx(&a.2)).partial_cmp(&(b.1, minx(&b.2))).unwrap_or(std::cmp::Ordering::Equal));
    let mut seen = std::collections::HashSet::new();
    for (i, a) in v.iter().enumerate() {
        for b in &v[i + 1..] {
            if b.1 != a.1 || minx(&b.2) > maxx(&a.2) + ZERO {
                break;
            }
            let Some(common) = collinear_overlap(&a.2, &b.2) else { continue };
            if common > OVERLAP {
                let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
                if seen.insert(hi) {
                    out.push(SanityError::new("wall_overlap", "wall", hi, format!("stands {common:.3} m inside wall #{lo}")));
                }
            }
        }
    }
}

/// Common length of two segments on one line, `None` when they are not on one line.
fn collinear_overlap(a: &[f64; 4], b: &[f64; 4]) -> Option<f64> {
    let (dx, dy) = (a[2] - a[0], a[3] - a[1]);
    let len = dx.hypot(dy);
    let (ux, uy) = (dx / len, dy / len);
    let off = |x: f64, y: f64| (x - a[0]) * uy - (y - a[1]) * ux;
    if off(b[0], b[1]).abs() > ZERO || off(b[2], b[3]).abs() > ZERO {
        return None;
    }
    let t = |x: f64, y: f64| (x - a[0]) * ux + (y - a[1]) * uy;
    let (s0, s1) = (t(b[0], b[1]), t(b[2], b[3]));
    let common = s0.max(s1).min(len) - s0.min(s1).max(0.0);
    Some(common)
}

fn openings(db: &Connection, out: &mut Vec<SanityError>) -> R {
    // walls with a profiled or bound top: the height column is not their top
    let mut st = db.prepare(
        "SELECT o.id, o.width, o.sill, o.height, w.height,
                (w.top_profile IS NULL AND w.top_roof IS NULL AND w.top_auto=0), o.kind
         FROM opening o JOIN wall w ON w.id=o.wall ORDER BY o.id",
    )?;
    let rows = st.query_map([], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?, r.get::<_, bool>(5)?, r.get::<_, String>(6)?))
    })?;
    for r in rows {
        let (id, width, sill, height, wall_h, plain, kind) = r?;
        if !(width > ZERO && height > ZERO) {
            out.push(SanityError::new("zero_size", "opening", id, format!("{width} m wide, {height} m high")));
            continue;
        }
        // far outside anything built: most likely millimetres given as metres or the reverse
        let (w, h) = match kind.as_str() {
            "door" => (0.3..=30.0, 0.3..=15.0),
            "window" => (0.15..=30.0, 0.1..=10.0),
            _ => (ZERO..=f64::MAX, ZERO..=f64::MAX),
        };
        if !(w.contains(&width) && h.contains(&height)) {
            out.push(SanityError::new("odd_size", "opening", id, format!("a {kind} {width} m wide and {height} m high: check the units (metres)")));
        }
        if sill < -ZERO {
            out.push(SanityError::new("opening_host", "opening", id, format!("sill {sill} m is below its wall")));
        } else if plain && sill + height > wall_h + ZERO {
            out.push(SanityError::new(
                "opening_host",
                "opening",
                id,
                format!("top {:.3} m is above its wall of {wall_h} m", sill + height),
            ));
        }
    }
    Ok(())
}

fn slabs(db: &Connection, out: &mut Vec<SanityError>) -> R {
    let mut st = db.prepare(
        "SELECT s.id, (SELECT coalesce(sum(t.thickness), 0) FROM slab_type_layer t WHERE t.stype=s.stype)
         FROM slab s ORDER BY s.id",
    )?;
    let rows: Vec<(i64, f64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut ring = db.prepare("SELECT x, y FROM slab_vertex WHERE slab=?1 AND ring=0 ORDER BY idx")?;
    for (id, thick) in rows {
        if !(thick > ZERO) {
            out.push(SanityError::new("zero_thick", "slab", id, format!("slab type is {thick} m thick")));
        }
        let pts: Vec<(f64, f64)> = ring.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let n = pts.len();
        let area = (0..n).map(|i| pts[i].0 * pts[(i + 1) % n].1 - pts[(i + 1) % n].0 * pts[i].1).sum::<f64>().abs() / 2.0;
        if !(area > ZERO * ZERO * 100.0) {
            out.push(SanityError::new("zero_size", "slab", id, format!("outline of {n} points encloses {area} m2")));
        }
    }
    Ok(())
}

fn levels(db: &Connection, out: &mut Vec<SanityError>) -> R {
    let mut st = db.prepare("SELECT id, elevation FROM level ORDER BY elevation, id")?;
    let lv: Vec<(i64, f64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    for w in lv.windows(2) {
        if (w[1].1 - w[0].1).abs() < ZERO {
            let (lo, hi) = (w[0].0.min(w[1].0), w[0].0.max(w[1].0));
            out.push(SanityError::new("level_dup", "level", hi, format!("same elevation {} m as level #{lo}", w[1].1)));
        }
    }
    Ok(())
}

/// A wall that meets or crosses another within one of its openings: the door opens into it.
fn blocked(db: &Connection, out: &mut Vec<SanityError>) -> R {
    // one query, walls apart by their boxes left out: it runs around every edit
    let mut st = db.prepare(
        "SELECT o.id, o.kind, w.id, v.id, o.along, o.width, w.ax, w.ay, w.bx, w.by, v.ax, v.ay, v.bx, v.by FROM opening o
         JOIN wall w ON w.id=o.wall AND w.bulge=0
         JOIN wall v ON v.level=w.level AND v.id<>w.id AND v.bulge=0
           AND min(v.ax, v.bx) <= max(w.ax, w.bx) + 0.05 AND max(v.ax, v.bx) >= min(w.ax, w.bx) - 0.05
           AND min(v.ay, v.by) <= max(w.ay, w.by) + 0.05 AND max(v.ay, v.by) >= min(w.ay, w.by) - 0.05
         WHERE v.base_offset + v.height > w.base_offset + o.sill AND v.base_offset < w.base_offset + o.sill + o.height
         ORDER BY o.id, v.id",
    )?;
    let mut rows = st.query([])?;
    let mut last = 0;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        if id == last {
            continue;
        }
        let (along, width): (f64, f64) = (r.get(4)?, r.get(5)?);
        let axis = |k: usize| -> rusqlite::Result<[f64; 4]> { Ok([r.get(k)?, r.get(k + 1)?, r.get(k + 2)?, r.get(k + 3)?]) };
        if meets_within(&axis(6)?, &axis(10)?, along, along + width) {
            last = id;
            let (kind, wall, other): (String, i64, i64) = (r.get(1)?, r.get(2)?, r.get(3)?);
            out.push(SanityError::new("blocked", "opening", id, format!("wall:{other} runs into this {kind} of wall:{wall}: move one of them")));
        }
    }
    Ok(())
}

/// Whether segment `b` meets the axis `a` between `from` and `to` metres from its start.
fn meets_within(a: &[f64; 4], b: &[f64; 4], from: f64, to: f64) -> bool {
    let len = (a[2] - a[0]).hypot(a[3] - a[1]);
    let (ux, uy) = ((a[2] - a[0]) / len, (a[3] - a[1]) / len);
    let at = |x: f64, y: f64| ((x - a[0]) * ux + (y - a[1]) * uy, (x - a[0]) * uy - (y - a[1]) * ux);
    let ((t0, d0), (t1, d1)) = (at(b[0], b[1]), at(b[2], b[3]));
    // parallel walls are the overlap check's; both ends on one side do not reach the axis
    if (d1 - d0).abs() < 0.05 || d0.min(d1) > 0.05 || d0.max(d1) < -0.05 {
        return false;
    }
    let t = t0 + (t1 - t0) * (d0 / (d0 - d1)).clamp(0.0, 1.0);
    t > from + 0.02 && t < to - 0.02
}

/// Two columns, or two components of one type, in exactly one place.
fn twins(db: &Connection, out: &mut Vec<SanityError>) -> R {
    for (table, same) in [
        ("col", "a.level=b.level AND a.structural=b.structural AND abs(a.x-b.x)<0.001 AND abs(a.y-b.y)<0.001 AND abs(a.base_offset-b.base_offset)<0.001"),
        ("comp", "a.level=b.level AND a.ctype=b.ctype AND abs(a.x-b.x)<0.001 AND abs(a.y-b.y)<0.001 AND abs(a.z-b.z)<0.001 AND abs(a.rotation-b.rotation)<0.001"),
    ] {
        let sql = format!("SELECT b.id, min(a.id) FROM {table} a JOIN {table} b ON b.id>a.id AND {same} GROUP BY b.id ORDER BY b.id");
        let mut st = db.prepare(&sql)?;
        for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (id, first) = r?;
            out.push(SanityError::new("duplicate", table, id, format!("stands exactly in #{first}: delete one or move it")));
        }
    }
    Ok(())
}

/// Failures of the project's stored IDS, one per element and specification.
fn ids_errors(m: &mut Model, out: &mut Vec<SanityError>) {
    use ddc_io::ids;
    let Ok(Some((_, xml))) = ids::stored(m) else { return };
    let Ok(d) = ids::parse(&xml) else { return };
    let _s = ddc_model::perf::span("ai.critic.ids");
    let Ok(rep) = ids::check(m, &d) else { return };
    for s in &rep.specs {
        for f in &s.fails {
            if out.iter().filter(|e| e.code == "ids").count() >= IDS_MAX {
                return;
            }
            let why = f.reasons.first().map(|r| format!("{} {}", r.word(), r.facet)).unwrap_or_default();
            out.push(SanityError::new("ids", &f.key.0, f.key.1, format!("IDS '{}': {why}", s.name)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{LayerSpec, OpeningSpec, WallSpec};

    fn model() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("W200", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
        (m, lv, wt)
    }

    fn wall(m: &mut Model, lv: i64, wt: i64, a: (f64, f64), b: (f64, f64)) -> i64 {
        m.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }).unwrap()
    }

    fn codes(m: &mut Model) -> Vec<(&'static str, i64)> {
        check(m, true).iter().map(|e| (e.code, e.el.1)).collect()
    }

    #[test]
    fn a_sound_room_has_no_errors() {
        let (mut m, lv, wt) = model();
        let w = wall(&mut m, lv, wt, (0.0, 0.0), (5.0, 0.0));
        wall(&mut m, lv, wt, (5.0, 0.0), (5.0, 4.0));
        wall(&mut m, lv, wt, (5.0, 4.0), (0.0, 4.0));
        wall(&mut m, lv, wt, (0.0, 4.0), (0.0, 0.0));
        m.add_opening(w, &OpeningSpec { along: 1.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() }).unwrap();
        m.add_level("L2", 3.0).unwrap();
        assert_eq!(codes(&mut m), vec![]);
    }

    #[test]
    fn overlapping_collinear_walls_are_one_error_on_the_later_wall() {
        let (mut m, lv, wt) = model();
        let a = wall(&mut m, lv, wt, (0.0, 0.0), (5.0, 0.0));
        let b = wall(&mut m, lv, wt, (7.0, 0.0), (3.0, 0.0));
        // touching end to end and parallel at a distance are not overlaps
        wall(&mut m, lv, wt, (7.0, 0.0), (9.0, 0.0));
        wall(&mut m, lv, wt, (0.0, 0.5), (5.0, 0.5));
        let e = check(&mut m, false);
        assert_eq!(e.iter().map(|e| (e.code, e.el.1)).collect::<Vec<_>>(), vec![("wall_overlap", b)]);
        assert!(e[0].msg.contains(&format!("#{a}")) && e[0].msg.contains("2.000 m"), "{}", e[0].msg);
        assert_eq!(e[0].line(), format!("- [wall_overlap] wall#{b}: {}", e[0].msg));
    }

    #[test]
    fn walls_on_other_levels_do_not_overlap() {
        let (mut m, lv, wt) = model();
        let up = m.add_level("L2", 3.0).unwrap();
        wall(&mut m, lv, wt, (0.0, 0.0), (5.0, 0.0));
        wall(&mut m, up, wt, (0.0, 0.0), (5.0, 0.0));
        assert_eq!(codes(&mut m), vec![]);
    }

    #[test]
    fn an_opening_above_its_wall_and_a_level_twice_are_named() {
        let (mut m, lv, wt) = model();
        let w = wall(&mut m, lv, wt, (0.0, 0.0), (5.0, 0.0));
        let o = m.add_opening(w, &OpeningSpec { along: 1.0, width: 1.0, sill: 1.5, height: 1.2, kind: "window".into() }).unwrap();
        let dup = m.add_level("L1 copy", 0.0).unwrap();
        // the editor refuses such an opening; a wall row lowered later leaves it above the top
        m.sql().execute("UPDATE wall SET height=2.0 WHERE id=?1", [w]).unwrap();
        let got = codes(&mut m);
        assert_eq!(got, vec![("opening_host", o), ("level_dup", dup)]);
    }

    #[test]
    fn zero_thick_types_and_flat_slabs_are_errors() {
        let (mut m, lv, _) = model();
        let thin = m.add_wall_type("none", &[LayerSpec { material: "C".into(), thickness: 0.0 }]);
        if let Ok(thin) = thin {
            let w = wall(&mut m, lv, thin, (0.0, 0.0), (5.0, 0.0));
            assert!(codes(&mut m).contains(&("zero_thick", w)));
        }
        // a slab whose outline is a line: written as rows, the editor refuses to draw it
        let db = m.sql();
        db.execute("INSERT INTO slab_type(id, name) VALUES (90, 'S')", []).unwrap();
        db.execute("INSERT INTO slab_type_layer(stype, pos, material, thickness) VALUES (90, 0, 'C', 0.2)", []).unwrap();
        db.execute("INSERT INTO slab(id, level, stype, offset) VALUES (91, ?1, 90, 0)", [lv]).unwrap();
        for (i, x) in [0.0, 2.0, 4.0].iter().enumerate() {
            db.execute("INSERT INTO slab_vertex(slab, ring, idx, x, y) VALUES (91, 0, ?1, ?2, 0)", rusqlite::params![i as i64, x]).unwrap();
        }
        assert!(codes(&mut m).contains(&("zero_size", 91)));
    }

    #[test]
    fn a_door_a_wall_runs_into_and_an_odd_size_are_named() {
        let (mut m, lv, wt) = model();
        let w = wall(&mut m, lv, wt, (0.0, 0.0), (6.0, 0.0));
        let door = m.add_opening(w, &OpeningSpec { along: 2.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() }).unwrap();
        let tiny = m.add_opening(w, &OpeningSpec { along: 4.5, width: 0.25, sill: 0.0, height: 2.1, kind: "door".into() }).unwrap();
        wall(&mut m, lv, wt, (2.5, 0.0), (2.5, 3.0));
        assert_eq!(codes(&mut m), vec![("odd_size", tiny), ("blocked", door)]);
    }

    #[test]
    fn two_things_in_one_place_are_named_but_not_a_finish_column_round_a_structural_one() {
        let (m, lv, _) = model();
        let db = m.sql();
        let col = |id: i64, structural: i64| {
            let sql = "INSERT INTO col(id, level, mtype, structural, x, y, base_offset, top_offset, rotation) VALUES (?1, ?2, 1, ?3, 2, 2, 0, 0, 0)";
            db.execute(sql, [id, lv, structural]).unwrap();
        };
        col(1, 1);
        col(2, 0);
        col(3, 1);
        for id in [7, 8] {
            let sql = "INSERT INTO comp(id, level, ctype, x, y, z, rotation, mirror, vals) VALUES (?1, ?2, 1, 4, 4, 0, 0, 0, '')";
            db.execute(sql, [id, lv]).unwrap();
        }
        let got: Vec<_> = geometry(&m).into_iter().filter(|e| e.code == "duplicate").map(|e| e.el).collect();
        assert_eq!(got, vec![("col".to_string(), 3), ("comp".to_string(), 8)]);
    }

    #[test]
    fn overlap_needs_one_line() {
        assert_eq!(collinear_overlap(&[0.0, 0.0, 4.0, 0.0], &[1.0, 0.0, 6.0, 0.0]), Some(3.0));
        assert_eq!(collinear_overlap(&[0.0, 0.0, 4.0, 0.0], &[1.0, 0.1, 6.0, 0.1]), None);
        assert!(collinear_overlap(&[0.0, 0.0, 4.0, 0.0], &[4.0, 0.0, 6.0, 0.0]).unwrap() <= 0.0);
    }
}
