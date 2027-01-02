// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Doors and windows as components (schema 50, additive). The wall cut stays an `opening` row,
//! so every reader of openings (cuts, plans, schedules, IFC) keeps working; the fill is a
//! wall-hosted component of category door/window linked in `opening_comp`. Its type's Width,
//! Height and Sill drive the opening. Projects without links open and behave as before;
//! [`Model::migrate_openings_to_components`] converts their doors and windows when asked.

use ddc_geom::component::gen::{door, window, DoorKind, WindowKind};
use ddc_geom::component::{Category, Family, Hosting, Value};
use rusqlite::{params, Connection, OptionalExtension};

use crate::components::{
    check_instances, checked, family_in, family_into, family_known, insert, type_into, type_of, CompHost, CompSpec,
};
use crate::modify::{openings_clear, opening_overlaps, ModifyError, Target};
use crate::ops::Inv;
use crate::walls::{OpeningSpec, Swing};
use ddc_geom::v2;
use crate::{Error, Model};

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS opening_comp(opening INTEGER PRIMARY KEY, comp INTEGER NOT NULL UNIQUE);",
    )?;
    Ok(())
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

/// The opening lies on the wall axis and below the wall top over its width; `id` is the stored
/// opening it was.
fn fits(db: &Connection, wall: i64, id: Option<i64>, o: &OpeningSpec) -> Result<i64, Error> {
    let (level, a, b, bulge): (i64, (f64, f64), (f64, f64), f64) = db
        .query_row(
            "SELECT level, ax, ay, bx, by, bulge FROM wall WHERE id=?1",
            [wall],
            |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?), r.get(5)?)),
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no wall {wall}")))?;
    let len = ddc_geom::arc::axis_length(v2(a.0, a.1), v2(b.0, b.1), bulge);
    let m = crate::walls::arc_and_faces(db, wall)?.map_or(0.0, |(ax, o0, o1)| ax.opening_margin(o.width, o0, o1));
    if o.along < m - 1e-9 || o.along + o.width > len - m + 1e-9 {
        return invalid(format!("{} {:.3} m wide does not fit wall {wall} (length {len:.3} m)", o.kind, o.width));
    }
    crate::opening_gaps::under_top(db, wall, id, o)?;
    Ok(level)
}

/// A door/window type a wall opening can take: the typed reference (`comp_type` id) and its sizes.
#[derive(Clone, Debug, PartialEq)]
pub struct OpeningTypeRow {
    pub id: i64,
    pub family: i64,
    pub family_name: String,
    pub name: String,
    /// "door" or "window".
    pub kind: &'static str,
    pub width: f64,
    pub height: f64,
    /// The type's Sill; `None` when the family leaves the sill to the instance.
    pub sill: Option<f64>,
}

fn kind_of(f: &Family) -> Option<&'static str> {
    if f.hosting != Hosting::Wall {
        return None;
    }
    match f.category {
        Category::Door => Some("door"),
        Category::Window => Some("window"),
        _ => None,
    }
}

pub(crate) type Sizes = (i64, &'static str, f64, f64, Option<f64>);

/// (family id, kind, width, height, sill) of a door/window type.
pub(crate) fn type_sizes(db: &Connection, ctype: i64) -> Result<Sizes, Error> {
    let (fid, f, vals) = type_of(db, ctype)?;
    let kind = kind_of(&f)
        .ok_or_else(|| Error::Invalid(format!("{} is not a wall-hosted door or window family", f.name)))?;
    let r = f.resolve(&vals, &[]).map_err(|e| Error::Invalid(e.to_string()))?;
    let w = r.num("Width").ok_or_else(|| Error::Invalid("type has no Width".into()))?;
    let h = r.num("Height").ok_or_else(|| Error::Invalid("type has no Height".into()))?;
    let sill = f.param("Sill").and(r.num("Sill"));
    Ok((fid, kind, w, h, sill))
}

/// Size of a door/window type: (kind, width, height, sill).
fn sizes(m: &Model, ctype: i64) -> Result<(&'static str, f64, f64, f64), Error> {
    let (_, kind, w, h, sill) = type_sizes(&m.db, ctype)?;
    Ok((kind, w, h, sill.unwrap_or(0.0)))
}

/// Family a `kind` fill is typed from: the family of `like` when it is of that kind, else the
/// generated single door / fixed window (shared, deduplicated by definition).
fn fill_family(db: &Connection, kind: &str, like: Option<i64>) -> Result<i64, Error> {
    if let Some(t) = like {
        if let Ok((fid, k, ..)) = type_sizes(db, t) {
            if k == kind {
                return Ok(fid);
            }
        }
    }
    family_into(db, &plain_def(kind))
}

fn plain_def(kind: &str) -> String {
    if kind == "door" { door(DoorKind::Single) } else { window(WindowKind::Fixed) }
}

/// Frame depth of the type [`fill_of_opening`] will give a plain opening, from the types the
/// project has now; nothing is written.
pub(crate) fn plain_frame(db: &Connection, o: &OpeningSpec) -> Result<Option<f64>, Error> {
    let def = plain_def(&o.kind);
    let (f, vals) = match family_known(db, &def)? {
        Some(fam) => match find_sized(db, fam, None, o.width, o.height, o.sill)? {
            Ok(t) => {
                let (_, f, v) = type_of(db, t)?;
                (f, v)
            }
            Err(new) => new,
        },
        None => {
            let f = Family::parse(&def).map_err(|e| Error::Invalid(e.to_string()))?;
            let v = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
            (f, v)
        }
    };
    Ok(f.resolve(&vals, &[]).ok().and_then(|r| r.num("FrameD")))
}

/// The type of `family` with these sizes: `base` first, then any other type whose sizes match;
/// else a new one from `base`'s values (or the family's first type) with the sizes set.
fn sized_type(db: &Connection, family: i64, base: Option<i64>, w: f64, h: f64, sill: f64) -> Result<i64, Error> {
    let (f, mut vals) = match find_sized(db, family, base, w, h, sill)? {
        Ok(id) => return Ok(id),
        Err(new) => new,
    };
    let mut set = |k: &str, v: f64| match vals.iter_mut().find(|(n, _)| n == k) {
        Some(e) => e.1 = Value::Num(v),
        None => vals.push((k.to_string(), Value::Num(v))),
    };
    set("Width", w);
    set("Height", h);
    let typed_sill = f.param("Sill").is_some();
    if typed_sill {
        set("Sill", sill);
    }
    f.resolve(&vals, &[]).map_err(|e| Error::Invalid(e.to_string()))?;
    let name = format!("{:.0} x {:.0}", w * 1000.0, h * 1000.0);
    let name = if typed_sill && sill > 0.0 { format!("{name} / {:.0}", sill * 1000.0) } else { name };
    type_into(db, family, &name, &f.assignments_text(&vals))
}

/// The type [`sized_type`] takes, or the family and values it makes a new one from.
#[allow(clippy::type_complexity)]
fn find_sized(
    db: &Connection,
    family: i64,
    base: Option<i64>,
    w: f64,
    h: f64,
    sill: f64,
) -> Result<Result<i64, (Family, Vec<(String, Value)>)>, Error> {
    let ids: Vec<i64> = {
        let mut st = db.prepare("SELECT id FROM comp_type WHERE family=?1 ORDER BY id=?2 DESC, id")?;
        let it = st.query_map(params![family, base.unwrap_or(-1)], |r| r.get(0))?;
        it.collect::<Result<_, _>>()?
    };
    let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
    for &id in &ids {
        // a type that cannot resolve is no match; the new type below is checked as it is built
        if let Ok((_, _, tw, th, ts)) = type_sizes(db, id) {
            if same(tw, w) && same(th, h) && ts.is_none_or(|s| same(s, sill)) {
                return Ok(Ok(id));
            }
        }
    }
    Ok(Err(match ids.first() {
        Some(&id) => {
            let (_, f, v) = type_of(db, id)?;
            (f, v)
        }
        None => (family_in(db, family)?, vec![]),
    }))
}

/// Highest rowids of the family and type tables: undo drops what an operation added above them.
fn marks(db: &Connection) -> Result<(i64, i64), Error> {
    let max = |t: &str| -> Result<i64, Error> {
        Ok(db.query_row(&format!("SELECT COALESCE(MAX(rowid),0) FROM {t}"), [], |r| r.get(0))?)
    };
    Ok((max("comp_family")?, max("comp_type")?))
}

fn drop_new(inv: Inv, (f0, t0): (i64, i64)) -> Inv {
    let iv = |v: i64| vec![rusqlite::types::Value::Integer(v)];
    inv.sql("DELETE FROM comp_type WHERE rowid>?1", iv(t0))
        .sql("DELETE FROM comp_family WHERE rowid>?1", iv(f0))
}

/// Turns the family in an opening with its door or window: `along` mirrors it end for end,
/// `facing` mirrors it across the wall axis. The one rule for the mirror command and for a flip.
pub fn turn_fill(db: &Connection, comp: i64, along: bool, facing: bool) -> Result<(), Error> {
    use std::f64::consts::{PI, TAU};
    if !(along || facing) {
        return Ok(());
    }
    let (rot, mirror): (f64, bool) = db.query_row("SELECT rotation, mirror FROM comp WHERE id=?1", [comp], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    // both together are a half turn, one alone is a mirror image
    let half = if facing { PI } else { 0.0 };
    let mut rot = if along != facing { half - rot } else { half + rot };
    if rot > PI + 1e-9 {
        rot -= TAU;
    }
    if rot.abs() < 1e-9 {
        rot = 0.0;
    }
    db.execute(
        "UPDATE comp SET rotation=?2, mirror=?3 WHERE id=?1",
        params![comp, rot, mirror != (along != facing)],
    )?;
    Ok(())
}

/// Writes the hand and side of an opening; the family in it turns by what changed, so flags and
/// body that already disagree stay so until flipped. Returns the rows written and the inverse
/// for the component.
pub(crate) fn write_swing(db: &Connection, opening: i64, s: Swing) -> Result<(usize, Inv), Error> {
    let old: Option<(bool, bool)> = db
        .query_row("SELECT swing_side, swing_hinge FROM opening WHERE id=?1", [opening], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    let n = db.execute(
        "UPDATE opening SET swing_side=?2,swing_hinge=?3 WHERE id=?1",
        params![opening, s.side, s.hinge],
    )?;
    let comp: Option<i64> = db
        .query_row(
            "SELECT c.id FROM opening_comp l JOIN comp c ON c.id=l.comp WHERE l.opening=?1",
            [opening],
            |r| r.get(0),
        )
        .optional()?;
    let (Some((side, hinge)), Some(comp)) = (old, comp) else {
        return Ok((n, Inv::default()));
    };
    if side == s.side && hinge == s.hinge {
        return Ok((n, Inv::default()));
    }
    let inv = Inv::default().restore(db, "comp", "id", comp)?;
    turn_fill(db, comp, hinge != s.hinge, side != s.side)?;
    Ok((n, inv))
}

/// Inserts the opening row, its component and their link (inside an operation); the opening
/// carries the component's type name. Returns the inverse that drops a new type row.
fn insert_filled(
    db: &Connection,
    wall: i64,
    o: &OpeningSpec,
    swing: Swing,
    spec: &CompSpec,
    level: i64,
    vals: &str,
) -> Result<(i64, i64, Inv), Error> {
    db.execute(
        "INSERT INTO opening(wall,along,width,sill,height,kind,swing_side,swing_hinge) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![wall, o.along, o.width, o.sill, o.height, o.kind, swing.side, swing.hinge],
    )?;
    let oid = db.last_insert_rowid();
    let cid = insert(db, spec, level, vals)?;
    turn_fill(db, cid, swing.hinge, swing.side)?;
    // an older file may hold a link of a deleted opening whose id came back
    db.execute("INSERT OR REPLACE INTO opening_comp(opening, comp) VALUES (?1,?2)", params![oid, cid])?;
    let ty = crate::opening_etype::link_comp_type(db, oid, spec.ctype)?;
    Ok((oid, cid, ty))
}

fn fill_spec(level: i64, ctype: i64, wall: i64, o: &OpeningSpec) -> CompSpec {
    let mut spec = CompSpec::at(level, ctype, o.along + o.width / 2.0, 0.0);
    spec.at.2 = o.sill;
    spec.host = CompHost::Wall(wall);
    spec
}

/// The component of a door or window; a plain one gets the generated family of its kind.
/// Returns it with the inverse that takes a new one away.
pub(crate) fn fill_of_opening(db: &Connection, opening: i64) -> Result<(i64, Inv), Error> {
    let comp = "SELECT c.id FROM opening_comp l JOIN comp c ON c.id=l.comp WHERE l.opening=?1";
    if let Some(c) = db.query_row(comp, [opening], |r| r.get(0)).optional()? {
        return Ok((c, Inv::default()));
    }
    let (wall, o, side, hinge): (i64, OpeningSpec, bool, bool) = db.query_row(
        "SELECT wall, along, width, sill, height, kind, swing_side, swing_hinge FROM opening WHERE id=?1",
        [opening],
        |r| {
            let o = OpeningSpec {
                along: r.get(1)?,
                width: r.get(2)?,
                sill: r.get(3)?,
                height: r.get(4)?,
                kind: r.get(5)?,
            };
            Ok((r.get(0)?, o, r.get(6)?, r.get(7)?))
        },
    )?;
    let level = db.query_row("SELECT level FROM wall WHERE id=?1", [wall], |r| r.get(0))?;
    let m0 = marks(db)?;
    let fam = fill_family(db, &o.kind, None)?;
    let ct = sized_type(db, fam, None, o.width, o.height, o.sill)?;
    let spec = fill_spec(level, ct, wall, &o);
    let (level, vals) = checked(db, &spec)?;
    let cid = insert(db, &spec, level, &vals)?;
    turn_fill(db, cid, hinge, side)?;
    db.execute("INSERT OR REPLACE INTO opening_comp(opening, comp) VALUES (?1,?2)", params![opening, cid])?;
    let ty = crate::opening_etype::link_comp_type(db, opening, ct)?;
    let inv = Inv::default().delete("opening_comp", "opening", opening).delete("comp", "id", cid).then(ty);
    Ok((cid, drop_new(inv, m0)))
}

/// `o` sized as its type, about the same centre, when their sizes differ. The sill is the
/// type's, or stays as it is for a family without one.
fn as_type(sizes: &Sizes, o: &OpeningSpec) -> Option<OpeningSpec> {
    let &(_, _, w, h, sill) = sizes;
    ((o.width - w).abs() > SAME_PLACE || (o.height - h).abs() > SAME_PLACE).then(|| OpeningSpec {
        along: o.along + (o.width - w) / 2.0,
        width: w,
        sill: sill.unwrap_or(o.sill),
        height: h,
        kind: o.kind.clone(),
    })
}

/// A filled opening of another size than its type.
pub struct OffType {
    pub opening: i64,
    pub wall: i64,
    /// As it stands.
    pub own: OpeningSpec,
    /// As its type would have it.
    pub typed: OpeningSpec,
}

impl Model {
    /// The filled openings whose size differs from their type's: all, or only `opening`.
    pub fn openings_off_type(&self, opening: Option<i64>) -> Result<Vec<OffType>, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT o.id, c.ctype, o.wall, o.along, o.width, o.sill, o.height, o.kind FROM opening_comp l \
             JOIN comp c ON c.id=l.comp JOIN opening o ON o.id=l.opening WHERE ?1 IS NULL OR o.id=?1 ORDER BY o.id",
        )?;
        let mut rows = st.query([opening])?;
        let mut types = std::collections::HashMap::new();
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let ctype: i64 = r.get(1)?;
            let Some(sizes) = types.entry(ctype).or_insert_with(|| type_sizes(&self.db, ctype).ok()) else {
                continue;
            };
            let own = OpeningSpec { along: r.get(3)?, width: r.get(4)?, sill: r.get(5)?, height: r.get(6)?, kind: r.get(7)? };
            if let Some(typed) = as_type(sizes, &own) {
                out.push(OffType { opening: r.get(0)?, wall: r.get(2)?, own, typed });
            }
        }
        Ok(out)
    }
}

/// Door and window types of `family` that fill an opening, with their sizes as they stand.
pub(crate) fn fill_sizes(db: &Connection, family: i64) -> Result<Vec<(i64, Sizes)>, Error> {
    let mut st = db.prepare_cached(
        "SELECT DISTINCT c.ctype FROM opening_comp l JOIN comp c ON c.id=l.comp \
         JOIN comp_type t ON t.id=c.ctype WHERE t.family=?1 ORDER BY c.ctype",
    )?;
    let ids: Vec<i64> = st.query_map([family], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids.into_iter().filter_map(|t| Some((t, type_sizes(db, t).ok()?))).collect())
}

/// After the types in `was` changed (inside the same operation): each opening that had its
/// type's size takes the new one about the same centre; its sill moves only with the type's. An
/// opening of another size keeps it. One that leaves its wall or meets a neighbour refuses all.
/// The inverse runs before older ones.
pub(crate) fn follow_types(db: &Connection, was: &[(i64, Sizes)]) -> Result<Inv, Error> {
    let mut moves: Vec<(i64, i64, i64, OpeningSpec)> = vec![];
    for &(ctype, (_, _, w0, h0, s0)) in was {
        let Ok((_, _, w, h, s)) = type_sizes(db, ctype) else { continue };
        if (w - w0).abs() < 1e-9 && (h - h0).abs() < 1e-9 && s == s0 {
            continue;
        }
        let mut st = db.prepare_cached(
            "SELECT o.id, c.id, o.wall, o.along, o.width, o.sill, o.height, o.kind FROM opening_comp l \
             JOIN comp c ON c.id=l.comp JOIN opening o ON o.id=l.opening WHERE c.ctype=?1 ORDER BY o.id",
        )?;
        let mut rows = st.query([ctype])?;
        while let Some(r) = rows.next()? {
            let (along, width, sill, height): (f64, f64, f64, f64) = (r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?);
            if (width - w0).abs() > SAME_PLACE || (height - h0).abs() > SAME_PLACE {
                continue;
            }
            let sill = match (s0, s) {
                (Some(a), Some(b)) if a != b && (sill - a).abs() <= SAME_PLACE => b,
                _ => sill,
            };
            let o = OpeningSpec { along: along + (width - w) / 2.0, width: w, sill, height: h, kind: r.get(7)? };
            moves.push((r.get(0)?, r.get(1)?, r.get(2)?, o));
        }
    }
    let targets: Vec<Target> = moves.iter().map(|m| Target::Opening(m.0)).collect();
    let before = opening_overlaps(db, &targets)?;
    let mut inv = Inv::default();
    for (opening, comp, wall, o) in &moves {
        fits(db, *wall, Some(*opening), o).map_err(|_| Error::Modify(ModifyError::OpeningOutside(*opening)))?;
        inv = inv.restore(db, "opening", "id", *opening)?.then(Inv::default().restore(db, "comp", "id", *comp)?);
        let left = crate::roof_auto::opening_leaves(db, *opening)?;
        db.execute(
            "UPDATE opening SET along=?2, width=?3, sill=?4, height=?5 WHERE id=?1",
            params![opening, o.along, o.width, o.sill, o.height],
        )?;
        db.execute("UPDATE comp SET z=?2 WHERE id=?1", params![comp, o.sill])?;
        inv = crate::roof_auto::sync_openings(db, inv, None, left)?;
    }
    openings_clear(db, &targets, &before)?;
    Ok(inv)
}

/// Keeps the component of a filled opening on it after the opening row changed to `o` (inside
/// the same operation): it moves with the centre and sill and takes the type of its family with
/// the new sizes; a void loses its fill. Returns the inverse to run before the opening's own.
pub(crate) fn sync_fill(db: &Connection, opening: i64, o: &OpeningSpec) -> Result<Inv, Error> {
    let comp: Option<(i64, i64)> = db
        .query_row(
            "SELECT c.id, c.ctype FROM opening_comp l JOIN comp c ON c.id=l.comp WHERE l.opening=?1",
            [opening],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((comp, cur)) = comp else {
        return Ok(Inv::default());
    };
    let m0 = marks(db)?;
    let inv = Inv::default()
        .restore(db, "comp", "id", comp)?
        .then(Inv::default().restore(db, "opening_comp", "opening", opening)?);
    if o.kind != "door" && o.kind != "window" {
        db.execute("DELETE FROM opening_comp WHERE opening=?1", [opening])?;
        db.execute("DELETE FROM comp WHERE id=?1", [comp])?;
        return Ok(inv);
    }
    let fam = fill_family(db, &o.kind, Some(cur))?;
    let ct = sized_type(db, fam, Some(cur), o.width, o.height, o.sill)?;
    db.execute(
        "UPDATE comp SET ctype=?2, x=?3, z=?4, host_wall=(SELECT wall FROM opening WHERE id=?5), \
         level=(SELECT w.level FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?5) WHERE id=?1",
        params![comp, ct, o.along + o.width / 2.0, o.sill, opening],
    )?;
    check_instances(db, &format!("id={comp}"))?;
    Ok(drop_new(inv, m0))
}

/// SQL condition on the rows of `table` that count as elements: the component of a door or window
/// is counted as its opening, not a second time, and the parts of a linked boolean as its result.
pub fn counted_rows(table: &str) -> &'static str {
    match table {
        "comp" => "id NOT IN (SELECT comp FROM opening_comp)",
        "mass" => concat!("id NOT IN (", crate::mass_operands_sql!(), ")"),
        _ => "1",
    }
}

/// Largest difference between an opening and the component filling it, in place and size.
const SAME_PLACE: f64 = 0.005;

#[cfg(test)]
thread_local! {
    /// Openings read by [`after_op`] on this thread.
    static VISITED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Rows written, by table.
type Written = std::collections::HashMap<String, std::collections::HashSet<i64>>;

/// Pairs (opening, component) on one wall that stand at the same place and are both unlinked.
const PAIRS: &str = "SELECT o.id, c.id, c.ctype, o.kind, o.width, o.height, \
     ABS(c.x-o.along-o.width/2)<?2 AND ABS(c.z-o.sill)<?2 \
     AND o.id NOT IN (SELECT opening FROM opening_comp) AND o.kind IN ('door','window') \
     FROM comp c JOIN opening o ON o.wall=c.host_wall \
     WHERE c.id NOT IN (SELECT comp FROM opening_comp)";

/// After an operation that wrote the rows `wrote` of `opening` and `comp`: the fill of a deleted opening
/// goes with it, a link without its component goes, and a door or window opening whose fill came
/// in as a loose component of the wall (paste, array, import) is linked to it again, so it stands
/// once. Reads only the written rows and the walls they are in.
pub(crate) fn after_op(db: &Connection, wrote: &Written, inv: Inv) -> Result<Inv, Error> {
    let ids = |table: &str| -> Vec<i64> {
        let mut v: Vec<i64> = wrote.get(table).into_iter().flatten().copied().collect();
        v.sort_unstable();
        v
    };
    let (openings, comps) = (ids("opening"), ids("comp"));
    if openings.is_empty() && comps.is_empty() {
        return Ok(inv);
    }
    let mut mine = Inv::default();
    let mut gone: Vec<(i64, i64, bool)> = vec![];
    {
        let mut by_opening = db.prepare_cached(
            "SELECT opening, comp, 1 FROM opening_comp WHERE opening=?1 AND opening NOT IN (SELECT id FROM opening)",
        )?;
        let mut by_comp = db.prepare_cached(
            "SELECT opening, comp, 0 FROM opening_comp WHERE comp=?1 AND comp NOT IN (SELECT id FROM comp)",
        )?;
        let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?, r.get(2)?));
        for &id in &openings {
            gone.extend(by_opening.query_row([id], row).optional()?);
        }
        for &id in &comps {
            gone.extend(by_comp.query_row([id], row).optional()?);
        }
    }
    // both sides of a pair may be gone: one entry, or the undo would write the link twice
    gone.sort_by_key(|g| (g.0, !g.2));
    gone.dedup_by_key(|g| g.0);
    for (opening, comp, no_opening) in gone {
        mine = mine.restore(db, "opening_comp", "opening", opening)?;
        db.execute("DELETE FROM opening_comp WHERE opening=?1", [opening])?;
        if no_opening {
            mine = mine.restore(db, "comp", "id", comp)?.then(crate::joints::detach(db, comp)?);
            db.execute("DELETE FROM comp WHERE id=?1", [comp])?;
        }
    }
    let mut loose: std::collections::BTreeMap<(i64, i64), (i64, String, f64, f64)> = Default::default();
    for (cond, ids) in [("o.id", &openings), ("c.id", &comps)] {
        let mut st = db.prepare_cached(&format!("{PAIRS} AND {cond}=?1"))?;
        for &id in ids {
            let mut rows = st.query(params![id, SAME_PLACE])?;
            while let Some(r) = rows.next()? {
                #[cfg(test)]
                VISITED.with(|v| v.set(v.get() + 1));
                if r.get(6)? {
                    loose.insert((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?));
                }
            }
        }
    }
    for ((opening, comp), (ctype, kind, w, h)) in loose {
        // another family of the wall that happens to stand there is no fill
        let fits = type_sizes(db, ctype).is_ok_and(|(_, k, tw, th, _)| {
            k == kind && (tw - w).abs() < SAME_PLACE && (th - h).abs() < SAME_PLACE
        });
        if fits
            && db.execute(
                "INSERT OR IGNORE INTO opening_comp(opening, comp) VALUES (?1,?2)",
                params![opening, comp],
            )? > 0
        {
            mine = mine.delete("opening_comp", "opening", opening);
        }
    }
    Ok(mine.then(inv))
}

impl Model {
    /// Wall-hosted door and window types of the loaded families for `kind` ("door"/"window"),
    /// by family name. A type that cannot resolve is left out: it cannot be placed.
    pub fn opening_types(&self, kind: &str) -> Result<Vec<OpeningTypeRow>, Error> {
        let rows: Vec<(i64, i64, String, String)> = {
            let mut st = self.db.prepare(
                "SELECT t.id, t.family, t.name, f.name FROM comp_type t \
                 JOIN comp_family f ON f.id=t.family ORDER BY f.name, t.id",
            )?;
            let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            it.collect::<Result<_, _>>()?
        };
        Ok(rows
            .into_iter()
            .filter_map(|(id, family, name, family_name)| {
                let (_, k, width, height, sill) = type_sizes(&self.db, id).ok()?;
                (k == kind).then_some(OpeningTypeRow { id, family, family_name, name, kind: k, width, height, sill })
            })
            .collect())
    }

    /// Door or window `o` filled with a component in one operation (one undo): typed from the
    /// family of `like` (its type when the sizes match, else a type of that family with these
    /// sizes), or from the generated family of the kind. Returns (opening, component).
    pub fn add_opening_typed(
        &mut self,
        wall: i64,
        o: &OpeningSpec,
        swing: Swing,
        like: Option<i64>,
    ) -> Result<(i64, i64), Error> {
        if o.kind != "door" && o.kind != "window" {
            return invalid(format!("a {} opening has no fill type", o.kind));
        }
        crate::walls::check_kind(o)?;
        let o = &self.snap_opening(wall, o)?;
        let level = fits(&self.db, wall, None, o)?;
        self.op("wall_opening_comp_add", |db| {
            let m0 = marks(db)?;
            let fam = fill_family(db, &o.kind, like)?;
            let ct = sized_type(db, fam, like, o.width, o.height, o.sill)?;
            let spec = fill_spec(level, ct, wall, o);
            let (level, vals) = checked(db, &spec)?;
            let (oid, cid, ty) = insert_filled(db, wall, o, swing, &spec, level, &vals)?;
            let inv = Inv::default()
                .delete("opening_comp", "opening", oid)
                .delete("comp", "id", cid)
                .delete("opening", "id", oid)
                .then(ty);
            Ok(((oid, cid), oid, drop_new(inv, m0)))
        })
    }

    /// Door or window of type `ctype` centred at `centre` along the wall: the opening and the
    /// hosted component in one operation (one undo). Returns (opening, component).
    pub fn add_opening_component(
        &mut self,
        wall: i64,
        ctype: i64,
        centre: f64,
        swing: Swing,
    ) -> Result<(i64, i64), Error> {
        let (kind, w, h, sill) = sizes(self, ctype)?;
        let o = OpeningSpec {
            along: centre - w / 2.0,
            width: w,
            sill,
            height: h,
            kind: kind.into(),
        };
        let level = fits(&self.db, wall, None, &o)?;
        let spec = fill_spec(level, ctype, wall, &o);
        let (level, vals) = checked(&self.db, &spec)?;
        self.op("wall_opening_comp_add", |db| {
            let (oid, cid, ty) = insert_filled(db, wall, &o, swing, &spec, level, &vals)?;
            let inv = Inv::default()
                .delete("opening_comp", "opening", oid)
                .delete("comp", "id", cid)
                .delete("opening", "id", oid)
                .then(ty);
            Ok(((oid, cid), oid, inv))
        })
    }

    /// Component that fills the opening, if it is a component-backed door or window.
    pub fn opening_component(&self, opening: i64) -> Result<Option<i64>, Error> {
        Ok(self
            .db
            .query_row(
                "SELECT l.comp FROM opening_comp l JOIN comp c ON c.id=l.comp WHERE l.opening=?1",
                [opening],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The opening each door or window component fills, by component.
    pub fn opening_fills(&self) -> Result<std::collections::HashMap<i64, i64>, Error> {
        let mut st = self.db.prepare_cached("SELECT comp, opening FROM opening_comp")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Takes the plain leaf and swing out of `prims` where the family in the door opening draws
    /// its own in `symbols`: a door stands in a plan once, as on screen.
    pub(crate) fn drop_filled_symbols(&self, symbols: &[crate::ViewPrim], prims: &mut Vec<crate::ViewPrim>) -> Result<(), Error> {
        use crate::ViewPrim as P;
        let drawn: std::collections::HashSet<i64> =
            symbols.iter().filter_map(|p| if let P::Edge { element, .. } = p { Some(*element) } else { None }).collect();
        if drawn.is_empty() {
            return Ok(());
        }
        let filled: std::collections::HashSet<i64> =
            self.opening_fills()?.into_iter().filter(|l| drawn.contains(&l.0)).map(|l| l.1).collect();
        prims.retain(|p| match p {
            P::DoorLeaf { opening, .. } | P::DoorSwing { opening, .. } => !filled.contains(opening),
            _ => true,
        });
        Ok(())
    }

    /// Type of the component that fills the opening, if any, through the type store.
    pub fn opening_type_ref(&self, opening: i64) -> Result<Option<crate::TypeRef>, Error> {
        match self.opening_component(opening)? {
            Some(c) => self.type_ref("comp", c),
            None => Ok(None),
        }
    }

    /// Id of the type of the component that fills the opening, if any.
    pub fn opening_type(&self, opening: i64) -> Result<Option<i64>, Error> {
        Ok(self.opening_type_ref(opening)?.map(|t| t.id))
    }

    /// Gives the door/window opening type `ctype` (a plain one gets its component here); the
    /// opening follows the type's sizes, keeping its centre. One operation.
    pub fn set_opening_component_type(&mut self, opening: i64, ctype: i64) -> Result<(), Error> {
        let comp = self.opening_component(opening)?;
        if self.type_info(crate::TypeRef::new(crate::TypeKind::Comp, ctype))?.is_none() {
            return Err(Error::Invalid(format!("no component type {ctype}")));
        }
        let (_, kind, w, h, type_sill) = type_sizes(&self.db, ctype)?;
        let (wall, along, width, level, side, hinge, own_sill, own_kind): (i64, f64, f64, i64, bool, bool, f64, String) = self
            .db
            .query_row(
                "SELECT o.wall, o.along, o.width, w.level, o.swing_side, o.swing_hinge, o.sill, o.kind \
                 FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1",
                [opening],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
            )
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no opening {opening}")))?;
        let centre = along + width / 2.0;
        let sill = type_sill.unwrap_or(if own_kind == kind { own_sill } else { 0.0 });
        let o = OpeningSpec {
            along: centre - w / 2.0,
            width: w,
            sill,
            height: h,
            kind: kind.into(),
        };
        fits(&self.db, wall, Some(opening), &o)?;
        let spec = match comp {
            Some(c) => {
                let mut s = self.component(c)?;
                s.ctype = ctype;
                s.at = (centre, s.at.1, sill);
                s
            }
            None => fill_spec(level, ctype, wall, &o),
        };
        let (level, vals) = checked(&self.db, &spec)?;
        self.op("wall_opening_comp_type", |db| {
            let mut inv = Inv::default().restore(db, "opening", "id", opening)?;
            let left = crate::roof_auto::opening_leaves(db, opening)?;
            db.execute(
                "UPDATE opening SET along=?2, width=?3, sill=?4, height=?5, kind=?6 WHERE id=?1",
                params![opening, o.along, o.width, o.sill, o.height, o.kind],
            )?;
            match comp {
                Some(c) => {
                    inv = inv.then(Inv::default().restore(db, "comp", "id", c)?);
                    db.execute(
                        "UPDATE comp SET ctype=?2, x=?3, z=?4, vals=?5 WHERE id=?1",
                        params![c, ctype, centre, sill, vals],
                    )?;
                }
                None => {
                    let cid = insert(db, &spec, level, &vals)?;
                    turn_fill(db, cid, hinge, side)?;
                    db.execute(
                        "INSERT INTO opening_comp(opening, comp) VALUES (?1,?2)",
                        params![opening, cid],
                    )?;
                    inv = Inv::default()
                        .delete("opening_comp", "opening", opening)
                        .delete("comp", "id", cid)
                        .then(inv);
                }
            }
            // the opening row was snapshotted above: undo restores its type with it
            let ty = crate::opening_etype::link_comp_type(db, opening, ctype)?;
            Ok(((), opening, crate::roof_auto::sync_openings(db, inv.then(ty), None, left)?))
        })
    }

    /// Gives every door and window opening without a component one: a type per (kind, width,
    /// height, sill) of the generated single door / fixed window. One operation; returns how
    /// many openings were converted. Void openings stay plain cuts.
    pub fn migrate_openings_to_components(&mut self) -> Result<usize, Error> {
        let rows: Vec<(i64, i64, i64, f64, f64, f64, f64, String)> = {
            let mut st = self.db.prepare(
                "SELECT o.id, o.wall, w.level, o.along, o.width, o.sill, o.height, o.kind \
                 FROM opening o JOIN wall w ON w.id=o.wall \
                 WHERE o.kind IN ('door','window') \
                 AND o.id NOT IN (SELECT opening FROM opening_comp) ORDER BY o.id",
            )?;
            let it = st.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?;
            it.collect::<Result<_, _>>()?
        };
        if rows.is_empty() {
            return Ok(0);
        }
        let n = rows.len();
        self.op("wall_opening_comp_migrate", |db| {
            let max = |t: &str| -> Result<i64, Error> {
                Ok(db.query_row(&format!("SELECT COALESCE(MAX(rowid),0) FROM {t}"), [], |r| {
                    r.get(0)
                })?)
            };
            let (f0, t0, c0) = (max("comp_family")?, max("comp_type")?, max("comp")?);
            let doors = family_into(db, &door(DoorKind::Single))?;
            let windows = family_into(db, &window(WindowKind::Fixed))?;
            let mm = |v: f64| ddc_geom::component::doc::mm(v);
            let mut ids = vec![];
            for (oid, wall, level, along, w, sill, h, kind) in &rows {
                let fam = if kind == "door" { doors } else { windows };
                let name = format!("{:.0} x {:.0}", w * 1000.0, h * 1000.0);
                let name = if *sill > 0.0 && kind == "window" {
                    format!("{name} / {:.0}", sill * 1000.0)
                } else {
                    name
                };
                let vals = format!("Width={}, Height={}, Sill={}", mm(*w), mm(*h), mm(*sill));
                let ct = type_into(db, fam, &name, &vals)?;
                let mut spec = CompSpec::at(*level, ct, along + w / 2.0, 0.0);
                spec.at.2 = *sill;
                spec.host = CompHost::Wall(*wall);
                let cid = insert(db, &spec, *level, "")?;
                db.execute(
                    "INSERT INTO opening_comp(opening, comp) VALUES (?1,?2)",
                    params![oid, cid],
                )?;
                let (side, hinge) = db.query_row(
                    "SELECT swing_side, swing_hinge FROM opening WHERE id=?1",
                    [oid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                turn_fill(db, cid, hinge, side)?;
                ids.push(*oid);
            }
            let first = ids[0];
            let iv = |v: i64| vec![rusqlite::types::Value::Integer(v)];
            let inv = Inv::default()
                .sql(
                    "DELETE FROM opening_comp WHERE comp IN (SELECT id FROM comp WHERE rowid>?1)",
                    iv(c0),
                )
                .sql("DELETE FROM comp WHERE rowid>?1", iv(c0))
                .sql("DELETE FROM comp_type WHERE rowid>?1", iv(t0))
                .sql("DELETE FROM comp_family WHERE rowid>?1", iv(f0));
            Ok((n, first, inv))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walls::{LayerSpec, WallSpec};

    fn model() -> (Model, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m
            .add_wall_type(
                "W200",
                &[LayerSpec {
                    material: "Brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let w = m
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (8.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        (m, w)
    }

    fn opening(m: &Model, id: i64) -> (f64, f64, f64, f64, String) {
        m.sql()
            .query_row(
                "SELECT along, width, sill, height, kind FROM opening WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap()
    }

    /// A gable 3 m at the eaves and 5 m at 4.0: over 3.5..4.5 its top is at 4.75 or more, a
    /// window from 2.5 to 4.0 stands under it. The same wall with a flat top refuses it.
    #[test]
    fn a_window_stands_in_the_gable_above_the_eaves() {
        let (mut m, w) = model();
        let win = OpeningSpec { along: 3.5, width: 1.0, sill: 2.5, height: 1.5, kind: "window".into() };
        assert!(m.add_opening_typed(w, &win, Swing::default(), None).is_err());
        m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)])).unwrap();
        let (o, _) = m.add_opening_typed(w, &win, Swing::default(), None).unwrap();
        assert_eq!(opening(&m, o), (3.5, 1.0, 2.5, 1.5, "window".into()));
        assert!(openings_above(&m).is_empty());
        m.lift_elements(&[Target::Opening(o)], 0.25).unwrap();
        assert_eq!(opening(&m, o).2, 2.75);
    }

    const GABLE: [(f64, f64); 3] = [(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)];

    fn gable_window(along: f64, sill: f64, height: f64) -> OpeningSpec {
        OpeningSpec { along, width: 1.0, sill, height, kind: "window".into() }
    }

    /// Over 3.5..4.5 the gable is 3 + 2 * 3.5 / 4 = 4.75 high: a window 2.5..4.0 goes up by 0.75
    /// and no further.
    #[test]
    fn a_window_is_not_lifted_out_of_a_gable() {
        let (mut m, w) = model();
        m.set_wall_top_profile(w, Some(&GABLE)).unwrap();
        let (o, _) = m.add_opening_typed(w, &gable_window(3.5, 2.5, 1.5), Swing::default(), None).unwrap();
        for dz in [10.0, 0.76] {
            assert!(m.lift_elements(&[Target::Opening(o)], dz).is_err(), "{dz}");
            assert_eq!(opening(&m, o).2, 2.5);
        }
        m.lift_elements(&[Target::Opening(o)], 0.75).unwrap();
        assert_eq!(opening(&m, o).2, 3.25);
        assert!(openings_above(&m).is_empty());
    }

    /// Over 0..1 the gable is 3.0 to 3.5 high: its low end counts, not the ridge at 5.0. A window
    /// with its head at 4.0 starts at 2.0 or later, where the top is 3 + 2 * 2 / 4 = 4.0.
    #[test]
    fn a_window_in_the_corner_of_a_gable_stays_under_the_low_end() {
        let (mut m, w) = model();
        m.set_wall_top_profile(w, Some(&GABLE)).unwrap();
        for (sill, height) in [(3.6, 1.0), (2.1, 1.0)] {
            assert!(m.add_opening_typed(w, &gable_window(0.0, sill, height), Swing::default(), None).is_err(), "{sill}");
        }
        m.add_opening_typed(w, &gable_window(0.0, 2.0, 1.0), Swing::default(), None).unwrap();
        let (o, _) = m.add_opening_typed(w, &gable_window(3.5, 2.5, 1.5), Swing::default(), None).unwrap();
        // measured from the end of the window at 0..1
        assert!(m.set_opening_gap(o, 0, 0.5).is_err());
        assert_eq!(opening(&m, o).0, 3.5);
        m.set_opening_gap(o, 0, 1.0).unwrap();
        assert!((opening(&m, o).0 - 2.0).abs() < 1e-9);
    }

    /// A stored window 3.0..4.5 over 1..2, where the top is 3.5, stands 1.0 above it: it comes down
    /// by 0.5, does not go up again, and the window beside it moves freely.
    #[test]
    fn an_opening_above_the_top_of_its_wall_stays_editable() {
        let (mut m, w) = model();
        m.set_wall_top_profile(w, Some(&GABLE)).unwrap();
        let high = m.add_opening(w, &gable_window(1.0, 3.0, 1.5)).unwrap();
        let (near, _) = m.add_opening_typed(w, &gable_window(3.5, 2.5, 1.5), Swing::default(), None).unwrap();
        m.lift_elements(&[Target::Opening(high)], -0.5).unwrap();
        assert_eq!(opening(&m, high).2, 2.5);
        assert!(m.lift_elements(&[Target::Opening(high)], 0.25).is_err());
        m.set_opening_gap(high, 0, 1.5).unwrap();
        assert!((opening(&m, high).0 - 1.5).abs() < 1e-9);
        m.lift_elements(&[Target::Opening(near)], 0.5).unwrap();
        assert_eq!(opening(&m, near).2, 3.0);
    }

    /// A half circle of radius 4 rising 0.1 per metre along the arc: the hole of a window from 4.0 on
    /// starts at 4.0 less its margin, and that is where the top is lowest over it.
    #[test]
    fn a_window_in_a_curved_wall_stays_under_its_sloped_top() {
        let (mut m, w) = model();
        m.set_wall_bulge(w, 1.0).unwrap();
        let len = m.wall_length(w).unwrap();
        assert!((len - 4.0 * std::f64::consts::PI).abs() < 1e-9);
        m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (len, 3.0 + 0.1 * len)])).unwrap();
        let e = m.opening_margin(w, 1.0).unwrap();
        assert!(e > 1e-3, "{e}");
        let limit = 3.0 + 0.1 * (4.0 - e);
        assert!(m.add_opening_typed(w, &gable_window(4.0, 2.0, 1.4), Swing::default(), None).is_err());
        let (o, _) = m.add_opening_typed(w, &gable_window(4.0, 2.0, limit - 2.0), Swing::default(), None).unwrap();
        assert!(m.lift_elements(&[Target::Opening(o)], 0.01).is_err());
        // half a metre further on the top is 0.05 higher
        let on = OpeningSpec { along: 4.5, ..gable_window(4.5, 2.0, limit - 2.0) };
        m.update_opening(o, &on).unwrap();
        m.lift_elements(&[Target::Opening(o)], 0.04).unwrap();
        assert!(m.lift_elements(&[Target::Opening(o)], 0.02).is_err());
    }

    /// Over 0..1 the gable is 3.0 high, over 2..3 it is 4.0: a window with its head at 3.5 is not
    /// brought to the first place by any plan command, to the second by each of them.
    #[test]
    fn a_window_moved_copied_mirrored_or_arrayed_stays_under_the_slope() {
        let (mut m, w) = model();
        m.set_wall_top_profile(w, Some(&GABLE)).unwrap();
        let (o, _) = m.add_opening_typed(w, &gable_window(3.5, 2.0, 1.5), Swing::default(), None).unwrap();
        let ts = [Target::Opening(o)];
        let was = m.content_hash().unwrap();
        // x = 2.25 mirrors 3.5..4.5 onto 0..1, x = 3.25 onto 2..3
        type Act = fn(&mut Model, &[Target], f64) -> Result<(), Error>;
        fn mirror(m: &mut Model, ts: &[Target], by: f64, copy: bool) -> Result<(), Error> {
            let x = 4.0 + by / 2.0;
            m.mirror_elements(ts, (x, 0.0), (x, 1.0), copy).map(|_| ())
        }
        let turned: [Act; 2] = [|m, ts, by| mirror(m, ts, by, false), |m, ts, by| mirror(m, ts, by, true)];
        let plain: [Act; 3] = [
            |m, ts, by| m.move_elements(ts, (by, 0.0)),
            |m, ts, by| m.copy_elements(ts, &[(by, 0.0)]).map(|_| ()),
            |m, ts, by| m.array_linear(ts, 2, crate::Spacing::Step((by, 0.0))).map(|_| ()),
        ];
        for (k, act) in plain.into_iter().chain(turned).enumerate() {
            let e = act(&mut m, &ts, -3.5).unwrap_err();
            assert!(matches!(e, Error::OpeningOutsideHost { kind: "wall", host } if host == w), "{k}: {e}");
            assert_eq!(m.content_hash().unwrap(), was, "{k}");
            act(&mut m, &ts, -1.5).unwrap();
            assert!(openings_above(&m).is_empty(), "{k}");
            m.undo().unwrap();
            assert_eq!(m.content_hash().unwrap(), was, "{k}: one undo step");
        }
        // the second copy of three comes to 0..1
        assert!(m.array_linear(&ts, 3, crate::Spacing::Step((-1.75, 0.0))).is_err());
        // the top at 1.0 is 3.5, just the head
        m.move_elements(&ts, (-2.5, 0.0)).unwrap();
        assert!((opening(&m, o).0 - 1.0).abs() < 1e-9);
    }

    /// A stored window 3.0..4.5 over 1..2 stands 1.0 above the slope: it goes where that does not
    /// grow, and along with its wall anywhere. A copy of it is a new window and has to fit.
    #[test]
    fn a_window_above_the_slope_still_moves_and_goes_with_its_wall() {
        let (mut m, w) = model();
        m.set_wall_top_profile(w, Some(&GABLE)).unwrap();
        let o = m.add_opening(w, &gable_window(1.0, 3.0, 1.5)).unwrap();
        let ts = [Target::Opening(o)];
        assert!(m.move_elements(&ts, (-0.5, 0.0)).is_err());
        assert!(m.copy_elements(&ts, &[(5.0, 0.0)]).is_err());
        // to 6..7, where the slope is as high
        m.mirror_elements(&ts, (4.0, 0.0), (4.0, 1.0), false).unwrap();
        assert!((opening(&m, o).0 - 6.0).abs() < 1e-9);
        m.move_elements(&ts, (-1.0, 0.0)).unwrap();
        assert!((opening(&m, o).0 - 5.0).abs() < 1e-9);
        m.move_elements(&[Target::Wall(w), ts[0]], (0.0, 1.0)).unwrap();
        m.copy_elements(&[Target::Wall(w)], &[(0.0, 5.0)]).unwrap();
        assert_eq!(counts(&m)[0], 2);
    }

    /// A window 0.5..1.3 in a wall 3 m high, copied straight up with its body.
    #[test]
    fn a_window_copied_upwards_takes_its_body_along() {
        let (mut m, w) = model();
        let win = gable_window(1.0, 0.5, 0.8);
        let (o, _) = m.add_opening_typed(w, &win, Swing::default(), None).unwrap();
        let ts = [Target::Opening(o)];
        let was = m.content_hash().unwrap();
        // on the window itself, out at the top (head 3.1), under the floor
        for dz in [0.5, 1.8, -1.0] {
            assert!(m.copy_openings_raised(&ts, (0.0, 0.0, dz)).is_err(), "{dz}");
            assert_eq!(m.content_hash().unwrap(), was);
        }
        let made = m.copy_openings_raised(&ts, (0.0, 0.0, 1.0)).unwrap();
        let [Target::Opening(n)] = made[..] else { panic!("{made:?}") };
        assert_eq!(opening(&m, n), (1.0, 1.0, 1.5, 0.8, "window".into()));
        assert_eq!(opening(&m, o).2, 0.5);
        assert_eq!(counts(&m), [2, 2, 2]);
        let body = m.opening_component(n).unwrap().unwrap();
        let z: f64 = m.sql().query_row("SELECT z FROM comp WHERE id=?1", [body], |r| r.get(0)).unwrap();
        assert!((z - 1.5).abs() < 1e-9, "{z}");
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), was, "one undo step");
    }

    /// Windows 0.9 high stacked at a pitch of 1.0, copied 2 m along and one pitch up or down: each
    /// copy stands where another body of the copy stood, and has its own body.
    #[test]
    fn stacked_windows_copied_with_a_rise_keep_a_body_each() {
        for (sills, dz) in [
            (&[0.5, 1.5][..], 1.0),
            (&[0.5, 1.5, 2.5][..], 1.0),
            (&[1.5, 2.5][..], -1.0),
            (&[1.5, 2.5, 3.5][..], -1.0),
        ] {
            for from_top in [false, true] {
                let (mut m, w) = model();
                let (level, wall_type): (i64, i64) =
                    m.sql().query_row("SELECT level,wtype FROM wall WHERE id=?1", [w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
                let (a, b) = ((0.0, 3.0), (8.0, 3.0));
                let high = m
                    .add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 5.0, wall_type, offset0: None })
                    .unwrap();
                let mut sills = sills.to_vec();
                if from_top {
                    sills.reverse();
                }
                let ts: Vec<Target> = sills
                    .iter()
                    .map(|s| m.add_opening_typed(high, &gable_window(1.0, *s, 0.9), Swing::default(), None).unwrap().0)
                    .map(Target::Opening)
                    .collect();
                let was = m.content_hash().unwrap();
                let made = m.copy_openings_raised(&ts, (2.0, 0.0, dz)).unwrap();
                let place = |t: &Target| -> [f64; 4] {
                    let Target::Opening(o) = *t else { panic!("{t:?}") };
                    let (along, _, sill, ..) = opening(&m, o);
                    let body = m.opening_component(o).unwrap().unwrap_or_else(|| panic!("no body at {sill}, {dz}"));
                    let at = "SELECT x,z FROM comp WHERE id=?1";
                    let (x, z) = m.sql().query_row(at, [body], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
                    [along, sill, x, z].map(|v: f64| (v * 1e6).round() / 1e6)
                };
                // the middle of a window 1 m wide is half a metre from its start
                let want = |x: f64, dz: f64| sills.iter().map(|s| [x, s + dz, x + 0.5, s + dz]).collect::<Vec<_>>();
                assert_eq!(made.iter().map(place).collect::<Vec<_>>(), want(3.0, dz));
                assert_eq!(ts.iter().map(place).collect::<Vec<_>>(), want(1.0, 0.0));
                assert_eq!(counts(&m), [2 * sills.len() as i64; 3]);
                m.undo().unwrap();
                assert_eq!(m.content_hash().unwrap(), was, "one undo step");
            }
        }
    }

    /// The top over 3.5..4.5 is 4.75: a head 0.0005 mm over it is taken and not reported, one
    /// 0.002 mm over it is refused, and reported where it is stored.
    #[test]
    fn a_head_is_refused_and_reported_from_the_same_height() {
        let (mut m, w) = model();
        m.set_wall_top_profile(w, Some(&GABLE)).unwrap();
        let (below, above) = (gable_window(3.5, 2.5, 2.25 + 0.5e-6), gable_window(3.5, 2.5, 2.25 + 2e-6));
        assert!(m.add_opening_typed(w, &above, Swing::default(), None).is_err());
        let (o, _) = m.add_opening_typed(w, &below, Swing::default(), None).unwrap();
        assert_eq!(openings_above(&m), vec![]);
        m.update_opening(o, &above).unwrap();
        assert_eq!(openings_above(&m).iter().map(|x| x.0).collect::<Vec<_>>(), vec![o]);
    }

    /// The same half circle, wall 0.2 thick: the hole of a window 1.0 wide starts
    /// 4 asin(0.5 / 3.9) - 0.5 = 0.0142 before it, so over a window from 4.0 on the top is 3.3986.
    #[test]
    fn a_window_above_the_sloped_top_of_a_curved_wall_is_reported() {
        let (mut m, w) = model();
        m.set_wall_bulge(w, 1.0).unwrap();
        let len = m.wall_length(w).unwrap();
        m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (len, 3.0 + 0.1 * len)])).unwrap();
        let o = m.add_opening(w, &gable_window(4.0, 2.0, 1.4)).unwrap();
        let told = openings_above(&m);
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(told[0].0, o);
        assert!(told[0].1.starts_with("opening above wall top (3.400 > 3.398)"), "{told:?}");
        assert!(m.check_integrity().unwrap().iter().any(|i| i.table == "opening" && i.id == o));
        m.update_opening(o, &gable_window(4.0, 2.0, 1.398)).unwrap();
        assert_eq!(openings_above(&m), vec![]);
    }

    fn openings_above(m: &Model) -> Vec<(i64, String)> {
        crate::walls::openings_above_top(m.sql()).unwrap()
    }

    #[test]
    fn a_flipped_door_turns_its_family_body() {
        let (mut m, w) = model();
        // a handle beyond the right end of the leaf and in front of it
        let f = m
            .load_family("ddcf 4\nfamily Handled\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\nextrude Leaf rect(-450mm, -20mm, 450mm, 20mm) z(0, Height)\nextrude Handle rect(400mm, 20mm, 500mm, 90mm) z(1000mm, 1100mm)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(0, Height)\ntype \"Standard\"\n")
            .unwrap();
        let t = m.comp_types(f).unwrap()[0].0;
        let (o, c) = m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
        // plan extent of the body: x and y, lowest and highest
        let body = |m: &Model, c: i64| -> [i64; 4] {
            let sql = "SELECT x0, x1, y0, y1 FROM comp_qty WHERE comp=?1";
            let mm = |v: f64| (v * 1e3).round() as i64;
            m.sql().query_row(sql, [c], |r| Ok([mm(r.get(0)?), mm(r.get(1)?), mm(r.get(2)?), mm(r.get(3)?)])).unwrap()
        };
        let as_placed = [2550, 3500, -20, 90];
        assert_eq!(body(&m, c), as_placed);
        let hinge = Swing { side: false, hinge: true };
        let side = Swing { side: true, hinge: false };
        let both = Swing { side: true, hinge: true };
        for (s, want) in [(hinge, [2500, 3450, -20, 90]), (side, [2550, 3500, -90, 20]), (both, [2500, 3450, -90, 20])] {
            m.set_opening_swing(o, s).unwrap();
            assert_eq!(body(&m, c), want, "{s:?}");
            m.set_opening_swing(o, Swing::default()).unwrap();
            assert_eq!(body(&m, c), as_placed, "back from {s:?}");
            m.undo().unwrap();
            assert_eq!(body(&m, c), want);
            m.undo().unwrap();
            assert_eq!(body(&m, c), as_placed);
            // placed with the flags it looks as flipped to them
            let (o2, c2) = m.add_opening_component(w, t, 6.0, s).unwrap();
            let moved = [want[0] + 3000, want[1] + 3000, want[2], want[3]];
            assert_eq!(body(&m, c2), moved, "placed {s:?}");
            assert_eq!(m.opening_swing(o2).unwrap().hinge, s.hinge);
            m.undo().unwrap();
        }
        // flags and body that disagree stay so until flipped, then one flip is one change
        m.sql().execute("UPDATE opening SET swing_hinge=1 WHERE id=?1", [o]).unwrap();
        m.set_opening_swing(o, hinge).unwrap();
        assert_eq!(body(&m, c), as_placed);
        m.set_opening_swing(o, Swing::default()).unwrap();
        assert_eq!(body(&m, c), [2500, 3450, -20, 90]);
    }

    #[test]
    fn placed_window_cuts_the_wall_and_follows_its_type() {
        let (mut m, w) = model();
        let f = m.load_family(&window(WindowKind::Casement)).unwrap();
        let t = m.comp_type_id(f, "1200 x 1400").unwrap().unwrap();
        let (o, c) = m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
        let (along, width, sill, height, kind) = opening(&m, o);
        assert_eq!(kind, "window");
        assert!((along - 2.4).abs() < 1e-12 && (width - 1.2).abs() < 1e-12);
        assert!((sill - 0.9).abs() < 1e-12 && (height - 1.4).abs() < 1e-12);
        assert_eq!(m.opening_component(o).unwrap(), Some(c));
        let s = m.component(c).unwrap();
        assert_eq!(s.host, CompHost::Wall(w));
        assert!((s.at.0 - 3.0).abs() < 1e-12 && (s.at.2 - 0.9).abs() < 1e-12);
        // bigger type: the opening grows about its centre
        let t2 = m.comp_type_id(f, "1800 x 1500").unwrap().unwrap();
        m.set_opening_component_type(o, t2).unwrap();
        let (along, width, ..) = opening(&m, o);
        assert!((along - 2.1).abs() < 1e-12 && (width - 1.8).abs() < 1e-12);
        assert_eq!(m.component(c).unwrap().ctype, t2);
        m.undo().unwrap();
        assert!((opening(&m, o).1 - 1.2).abs() < 1e-12);
        m.undo().unwrap();
        assert_eq!(m.opening_component(o).unwrap(), None);
        assert_eq!(m.sql().query_row("SELECT count(*) FROM opening", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        // not a door/window family
        let lib = m.load_library_family("Table").unwrap();
        let tt = m.comp_types(lib).unwrap()[0].0;
        assert!(m.add_opening_component(w, tt, 3.0, Swing::default()).is_err());
        // outside the wall: nothing written
        assert!(m.add_opening_component(w, t, 7.9, Swing::default()).is_err());
        assert_eq!(m.components(None).unwrap().len(), 0);
    }

    #[test]
    fn openings_follow_an_edit_of_their_type() {
        let (mut m, w) = model();
        let f = m.load_family(&window(WindowKind::Casement)).unwrap();
        let t = m.comp_type_id(f, "1200 x 1400").unwrap().unwrap();
        let (o, c) = m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
        let wide = |m: &Model, width: f64| {
            let mut v = m.comp_type_values(t).unwrap();
            v.retain(|x| x.0 != "Width");
            v.push(("Width".into(), crate::ParamValue::Num(width)));
            v
        };
        let v = wide(&m, 1.5);
        m.set_comp_type_values(t, &v).unwrap();
        let (along, width, ..) = opening(&m, o);
        assert!((along - 2.25).abs() < 1e-12 && (width - 1.5).abs() < 1e-12, "{along} {width}");
        assert!((m.component(c).unwrap().at.0 - 3.0).abs() < 1e-12);
        m.undo().unwrap();
        assert!((opening(&m, o).1 - 1.2).abs() < 1e-12);
        let v = wide(&m, 20.0);
        assert!(m.set_comp_type_values(t, &v).is_err(), "it does not fit the wall");
        assert!((opening(&m, o).1 - 1.2).abs() < 1e-12);
        let v = wide(&m, 1.8);
        m.set_comp_types(f, &[("1200 x 1400".into(), v)]).unwrap();
        assert!((opening(&m, o).1 - 1.8).abs() < 1e-12);
        m.undo().unwrap();
        // a second copy follows in the same undo step, and neighbours that would meet refuse all
        let (o2, _) = m.add_opening_component(w, t, 5.0, Swing::default()).unwrap();
        let v = wide(&m, 1.5);
        m.set_comp_type_values(t, &v).unwrap();
        assert!((opening(&m, o).1 - 1.5).abs() < 1e-12 && (opening(&m, o2).1 - 1.5).abs() < 1e-12);
        m.undo().unwrap();
        assert!((opening(&m, o).1 - 1.2).abs() < 1e-12 && (opening(&m, o2).1 - 1.2).abs() < 1e-12);
        let v = wide(&m, 2.5);
        let e = m.set_comp_type_values(t, &v).unwrap_err();
        assert!(matches!(e, Error::Modify(crate::modify::ModifyError::OpeningOverlap(..))), "{e}");
        assert!((opening(&m, o).1 - 1.2).abs() < 1e-12 && (opening(&m, o2).1 - 1.2).abs() < 1e-12);
        // an opening that already differs from its type keeps its own size
        m.sql().execute("UPDATE opening SET width=1.0 WHERE id=?1", [o2]).unwrap();
        let v = wide(&m, 1.5);
        m.set_comp_type_values(t, &v).unwrap();
        assert!((opening(&m, o).1 - 1.5).abs() < 1e-12 && (opening(&m, o2).1 - 1.0).abs() < 1e-12);
    }

    #[test]
    fn an_opening_of_another_size_than_its_type_is_found_and_put_right() {
        use crate::checks::{run_with_build, CheckScope};
        let (mut m, w) = model();
        let f = m.load_family(&window(WindowKind::Casement)).unwrap();
        let t = m.comp_type_id(f, "1200 x 1400").unwrap().unwrap();
        let (o, _) = m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
        let found = |m: &Model| run_with_build(m, Some(&["opening_off_type"]), &CheckScope::All, 10).unwrap();
        assert!(found(&m).is_empty());
        m.sql().execute("UPDATE opening SET along=2.5, width=1.0 WHERE id=?1", [o]).unwrap();
        let v = found(&m);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].elements, [("opening".to_string(), o)]);
        m.apply_check_fix(&v[0].fix).unwrap();
        let (along, width, ..) = opening(&m, o);
        assert!((along - 2.4).abs() < 1e-9 && (width - 1.2).abs() < 1e-9, "{along} {width}");
        assert_eq!(m.opening_type(o).unwrap(), Some(t), "the type stays");
        assert!(found(&m).is_empty());
        m.sql().execute("UPDATE opening SET width=1.0, sill=sill+0.1 WHERE id=?1", [o]).unwrap();
        assert!(matches!(found(&m)[0].fix, crate::checks::Fix::None), "a sill of its own stays");
    }

    #[test]
    fn typed_opening_keeps_its_fill_through_size_edits_and_undo() {
        let (mut m, w) = model();
        let spec = |along: f64, width: f64| OpeningSpec { along, width, sill: 0.0, height: 2.1, kind: "door".into() };
        let (o, c) = m.add_opening_typed(w, &spec(1.0, 0.9), Swing::default(), None).unwrap();
        let t0 = m.opening_type(o).unwrap().unwrap();
        assert_eq!(m.comp_types(m.families().unwrap()[0].0).unwrap().len(), 3, "the family's own 900 type");
        m.update_opening_with(o, &spec(2.0, 1.05), Swing::default()).unwrap();
        let s = m.component(c).unwrap();
        assert!((s.at.0 - 2.525).abs() < 1e-9, "the fill moves with the centre");
        let q = m.component_quantities(c).unwrap();
        assert!((q.bbox[1].0 - q.bbox[0].0 - 1.05).abs() < 1e-9, "{:?}", q.bbox);
        assert_ne!(s.ctype, t0);
        m.undo().unwrap();
        assert_eq!(m.component(c).unwrap().ctype, t0);
        assert_eq!(m.comp_types(m.families().unwrap()[0].0).unwrap().len(), 3, "the sized type goes with undo");
        m.update_opening_with(o, &OpeningSpec { kind: "void".into(), ..spec(1.0, 0.9) }, Swing::default()).unwrap();
        assert_eq!(m.opening_component(o).unwrap(), None, "a void has no fill");
        m.undo().unwrap();
        assert_eq!(m.opening_component(o).unwrap(), Some(c));
        m.undo().unwrap();
        assert_eq!(m.families().unwrap().len(), 0, "the generated family goes with the placement");
    }

    #[test]
    fn old_openings_migrate_to_components_in_one_undo() {
        let (mut m, w) = model();
        let spec = |k: &str, along: f64, width: f64, sill: f64, h: f64| OpeningSpec {
            along,
            width,
            sill,
            height: h,
            kind: k.into(),
        };
        let d = m.add_opening(w, &spec("door", 0.5, 0.9, 0.0, 2.1)).unwrap();
        let w1 = m.add_opening(w, &spec("window", 2.0, 1.2, 0.9, 1.4)).unwrap();
        let w2 = m.add_opening(w, &spec("window", 4.0, 1.2, 0.9, 1.4)).unwrap();
        let v = m.add_opening(w, &spec("void", 6.0, 1.0, 0.0, 2.0)).unwrap();
        assert_eq!(m.migrate_openings_to_components().unwrap(), 3);
        assert_eq!(m.migrate_openings_to_components().unwrap(), 0, "idempotent");
        assert_eq!(m.opening_component(v).unwrap(), None);
        let (c1, c2) = (
            m.opening_component(w1).unwrap().unwrap(),
            m.opening_component(w2).unwrap().unwrap(),
        );
        assert_eq!(m.component(c1).unwrap().ctype, m.component(c2).unwrap().ctype, "one type");
        let cd = m.opening_component(d).unwrap().unwrap();
        let q = m.component_quantities(cd).unwrap();
        assert!((q.bbox[1].0 - q.bbox[0].0 - 0.9).abs() < 1e-9, "{:?}", q.bbox);
        assert!((q.bbox[1].2 - 2.1).abs() < 1e-9);
        m.undo().unwrap();
        assert_eq!(m.components(None).unwrap().len(), 0);
        assert_eq!(m.families().unwrap().len(), 0);
        assert_eq!(m.opening_component(d).unwrap(), None);
    }

    fn counts(m: &Model) -> [i64; 3] {
        ["opening", "comp", "opening_comp"]
            .map(|t| m.sql().query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap())
    }

    fn door(along: f64) -> OpeningSpec {
        OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }
    }

    #[test]
    fn a_door_given_a_type_is_drawn_once_in_the_plan_and_opens_as_before() {
        use crate::ViewPrim as P;
        for (side, hinge) in [(false, false), (true, false), (false, true), (true, true)] {
            let swing = Swing { side, hinge };
            let (mut m, w) = model();
            let level: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
            // a door made from a type at once, for its type and for the way its family stands
            let (_, made) = m.add_opening_typed(w, &door(1.0), swing, None).unwrap();
            let made = m.component(made).unwrap();
            let plain = m.add_opening_with(w, &door(3.0), swing).unwrap();
            let typed = m.add_opening_with(w, &door(5.0), swing).unwrap();
            let marks = |m: &Model, id: i64| -> Vec<(f64, f64)> {
                let v = m.plan_view(&crate::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap();
                v.prims
                    .iter()
                    .filter_map(|p| match p {
                        P::DoorLeaf { opening, b, .. } if *opening == id => Some(*b),
                        P::DoorSwing { opening, center, .. } if *opening == id => Some(*center),
                        _ => None,
                    })
                    .collect()
            };
            let before = marks(&m, typed);
            assert_eq!(before.len(), 2, "{swing:?}: leaf and arc of the plain door");
            m.set_opening_component_type(typed, made.ctype).unwrap();
            assert!(marks(&m, typed).is_empty(), "{swing:?}: the plain symbol beside the family's");
            assert_eq!(marks(&m, plain).len(), 2, "{swing:?}: a door without a type keeps its symbol");

            let c = m.opening_component(typed).unwrap().unwrap();
            let s = m.component(c).unwrap();
            assert_eq!((s.mirror, s.rotation), (made.mirror, made.rotation), "{swing:?}");
            // the tip of the open leaf: the point of the family's symbol farthest from the wall
            let lines = m.components_plan(level, crate::Lod::Medium).unwrap();
            let ends = lines.iter().filter_map(|p| match p {
                P::Edge { element, a, b, .. } if *element == c => Some([*a, *b]),
                _ => None,
            });
            let tip = ends.flatten().max_by(|p, q| p.1.abs().total_cmp(&q.1.abs())).unwrap();
            let leaf = before[0];
            assert!(tip.1 * leaf.1 > 0.0 && (tip.0 - leaf.0).abs() < 0.2, "{swing:?}: {tip:?}, the door opened to {leaf:?}");

            m.undo().unwrap();
            assert_eq!(marks(&m, typed), before, "{swing:?}: undo");
        }
    }

    #[test]
    fn a_deleted_door_takes_its_component_along_and_undo_brings_both_back() {
        let (mut m, w) = model();
        let (o, c) = m.add_opening_typed(w, &door(1.0), Swing::default(), None).unwrap();
        m.delete_opening(o).unwrap();
        assert_eq!(counts(&m), [0, 0, 0]);
        m.undo().unwrap();
        assert_eq!(m.opening_component(o).unwrap(), Some(c));
        assert_eq!(counts(&m), [1, 1, 1]);
        m.delete_opening(o).unwrap();
        assert_eq!(counts(&m), [0, 0, 0]);
        // the id of the deleted opening may come back
        let (o, c) = m.add_opening_typed(w, &door(3.0), Swing::default(), None).unwrap();
        assert_eq!(m.opening_component(o).unwrap(), Some(c));
        m.delete_wall(w).unwrap();
        assert_eq!(counts(&m), [0, 0, 0]);
        m.undo().unwrap();
        assert_eq!(counts(&m), [1, 1, 1]);
    }

    #[test]
    fn a_door_pasted_with_its_wall_is_one_door() {
        let (mut m, w) = model();
        m.add_opening_typed(w, &door(1.0), Swing::default(), None).unwrap();
        let clip = m.clip_copy(&[("wall", w)]).unwrap();
        m.clip_paste(&clip, &crate::PasteOpts { dx: 0.0, dy: 5.0, level: crate::PlaceLevel::Same }).unwrap();
        let [openings, comps, links] = counts(&m);
        assert_eq!(openings, 2);
        assert_eq!(comps, links, "every component of a door is linked to its opening");
        let doors = crate::stats::category_counts(&m);
        assert!(doors.iter().all(|(k, n)| *k != "component" || *n == 0), "{doors:?}");
        m.undo().unwrap();
        assert_eq!(counts(&m), [1, 1, 1]);
    }

    #[test]
    fn a_loose_door_at_an_empty_opening_fills_it_and_another_size_does_not() {
        let (mut m, w) = model();
        let f = m.load_library_family("Single Swing Door").unwrap();
        let t = m.comp_types(f).unwrap()[0].0;
        let (kind, width, height, sill) = sizes(&m, t).unwrap();
        let o = OpeningSpec { along: 1.0, width, sill, height, kind: kind.into() };
        let a = m.add_opening(w, &o).unwrap();
        let b = m.add_opening(w, &OpeningSpec { along: 4.0, width: width + 0.1, ..o.clone() }).unwrap();
        let lv = m.level_list().unwrap()[0].0;
        let fill = |o: &OpeningSpec| fill_spec(lv, t, w, o);
        let c = m.add_component(&fill(&o)).unwrap();
        assert_eq!(m.opening_component(a).unwrap(), Some(c));
        m.add_component(&fill(&OpeningSpec { along: 4.05, ..o.clone() })).unwrap();
        assert_eq!(m.opening_component(b).unwrap(), None);
        m.undo().unwrap();
        m.undo().unwrap();
        assert_eq!(counts(&m), [2, 0, 0]);
    }

    /// The pass reads the openings of the walls an operation wrote to, not those of the model.
    #[test]
    fn an_operation_on_one_door_visits_the_openings_of_its_wall() {
        let (mut m, w) = model();
        let (level, wall_type): (i64, i64) =
            m.sql().query_row("SELECT level, wtype FROM wall WHERE id=?1", [w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let spec = |k: i64| WallSpec {
            a: (0.0, k as f64),
            b: (8.0, k as f64),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        };
        let walls: Vec<WallSpec> = (1..=40).map(spec).collect();
        let mut first = 0;
        for (k, s) in walls.iter().enumerate() {
            let id = m.add_wall(s).unwrap();
            for along in [0.5, 2.5, 4.5] {
                m.add_opening(id, &door(along)).unwrap();
            }
            if k == 0 {
                first = id;
            }
        }
        let visited = |m: &mut Model, f: &mut dyn FnMut(&mut Model)| {
            VISITED.with(|v| v.set(0));
            f(m);
            VISITED.with(|v| v.get())
        };
        let mut o = 0;
        let n = visited(&mut m, &mut |m| o = m.add_opening_typed(first, &door(6.5), Swing::default(), None).unwrap().0);
        assert!(n <= 4, "added: {n} of 121");
        let n = visited(&mut m, &mut |m| m.update_opening_with(o, &door(6.6), Swing::default()).unwrap());
        assert!(n <= 4, "moved: {n}");
        let n = visited(&mut m, &mut |m| m.delete_opening(o).unwrap());
        assert!(n <= 4, "deleted: {n}");
        let f = m.load_library_family("Single Swing Door").unwrap();
        let t = m.comp_types(f).unwrap()[0].0;
        let lv = m.level_list().unwrap()[0].0;
        let loose = fill_spec(lv, t, first, &OpeningSpec { along: 1.7, ..door(0.0) });
        let n = visited(&mut m, &mut |m| {
            m.add_component(&loose).unwrap();
        });
        assert_eq!(n, 3, "a component looks at the three openings of its wall");
    }
}
