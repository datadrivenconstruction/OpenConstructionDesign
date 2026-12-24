// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Doors and windows as components (schema 50, additive). The wall cut stays an `opening` row,
//! so every reader of openings (cuts, plans, schedules, IFC) keeps working; the fill is a
//! wall-hosted component of category door/window linked in `opening_comp`. Its type's Width,
//! Height and Sill drive the opening. Projects without links open and behave as before;
//! [`Model::migrate_openings_to_components`] converts their doors and windows when asked.

use ddc_geom::component::gen::{door, window, DoorKind, WindowKind};
use ddc_geom::component::{Category, Family, Hosting, Lod, Value};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

use crate::components::{
    check_instances, checked, family_in, family_into, insert, type_into, type_of, CompHost, CompSpec,
};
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

/// The opening lies on the wall axis and below the wall top.
fn fits(db: &Connection, wall: i64, o: &OpeningSpec) -> Result<i64, Error> {
    let (level, a, b, bulge, h): (i64, (f64, f64), (f64, f64), f64, f64) = db
        .query_row(
            "SELECT level, ax, ay, bx, by, bulge, height FROM wall WHERE id=?1",
            [wall],
            |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?), r.get(5)?, r.get(6)?)),
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no wall {wall}")))?;
    let len = ddc_geom::arc::axis_length(v2(a.0, a.1), v2(b.0, b.1), bulge);
    let m = crate::walls::arc_and_faces(db, wall)?.map_or(0.0, |(ax, o0, o1)| ax.opening_margin(o.width, o0, o1));
    if o.along < m - 1e-9 || o.along + o.width > len - m + 1e-9 {
        return invalid(format!("{} {:.3} m wide does not fit wall {wall} (length {len:.3} m)", o.kind, o.width));
    }
    if o.sill + o.height > h + 1e-9 {
        return invalid(format!("{} is taller than wall {wall}", o.kind));
    }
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

type Sizes = (i64, &'static str, f64, f64, Option<f64>);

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
    let def = if kind == "door" { door(DoorKind::Single) } else { window(WindowKind::Fixed) };
    family_into(db, &def)
}

/// The type of `family` with these sizes: `base` first, then any other type whose sizes match;
/// else a new one from `base`'s values (or the family's first type) with the sizes set.
fn sized_type(db: &Connection, family: i64, base: Option<i64>, w: f64, h: f64, sill: f64) -> Result<i64, Error> {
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
                return Ok(id);
            }
        }
    }
    let (f, mut vals) = match ids.first() {
        Some(&id) => {
            let (_, f, v) = type_of(db, id)?;
            (f, v)
        }
        None => (family_in(db, family)?, vec![]),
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

impl Model {
    /// Components that fill a door or window opening, with that category.
    pub fn filled_categories(&self) -> Result<HashMap<i64, &'static str>, Error> {
        let mut st = self.db.prepare_cached("SELECT l.comp, o.kind FROM opening_comp l JOIN opening o ON o.id=l.opening")?;
        let rows: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let cat = |k: &str| match k {
            "door" => Some("door"),
            "window" => Some("window"),
            _ => None,
        };
        Ok(rows.into_iter().filter_map(|(c, k)| Some((c, cat(&k)?))).collect())
    }

    /// Filled openings their component shows in a plan of detail `lod`: no generic opening symbol.
    /// A window, or a door that swings, keeps it if its family has no joints and no symbol there.
    pub fn own_symbol_openings(&self, lod: Lod) -> Result<HashSet<i64>, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT l.opening, f.def FROM opening_comp l JOIN comp c ON c.id=l.comp \
             JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
             WHERE c.host_ceiling IS NULL",
        )?;
        let rows: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let mut out = HashSet::new();
        for (opening, def) in rows {
            let f = crate::components::parsed(def)?;
            let swings = matches!(f.ifc.1.as_str(), "" | "DOOR" | "NOTDEFINED" | "USERDEFINED") || f.ifc.1.contains("SWING");
            let generic = match f.category.name() {
                "window" => true,
                "door" => swings,
                _ => false,
            };
            if !(generic && !f.has_plan_symbols(lod) && !f.has_joints()) {
                out.insert(opening);
            }
        }
        Ok(out)
    }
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
        "UPDATE comp SET ctype=?2, x=?3, z=?4 WHERE id=?1",
        params![comp, ct, o.along + o.width / 2.0, o.sill],
    )?;
    check_instances(db, &format!("id={comp}"))?;
    Ok(drop_new(inv, m0))
}

/// SQL condition on the rows of `table` that count as elements: the component of a door or window
/// is counted as its opening, not a second time.
pub fn counted_rows(table: &str) -> &'static str {
    if table == "comp" {
        "id NOT IN (SELECT comp FROM opening_comp)"
    } else {
        "1"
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
        let level = fits(&self.db, wall, o)?;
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
        let level = fits(&self.db, wall, &o)?;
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
        let (kind, w, h, sill) = sizes(self, ctype)?;
        let (wall, along, width, level): (i64, f64, f64, i64) = self
            .db
            .query_row(
                "SELECT o.wall, o.along, o.width, w.level FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1",
                [opening],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no opening {opening}")))?;
        let centre = along + width / 2.0;
        let o = OpeningSpec {
            along: centre - w / 2.0,
            width: w,
            sill,
            height: h,
            kind: kind.into(),
        };
        fits(&self.db, wall, &o)?;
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
            Ok(((), opening, inv.then(ty)))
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

    /// Wall lines of a plan running exactly across opening `id` of the wall along x.
    fn sill_faces(m: &Model, prims: &[crate::ViewPrim], id: i64) -> usize {
        let (along, width, ..) = opening(m, id);
        let ends = |a: f64, b: f64| (a.min(b) - along).abs() < 1e-9 && (a.max(b) - along - width).abs() < 1e-9;
        prims.iter().filter(|p| matches!(p, crate::ViewPrim::Edge { table: "wall", a, b, .. } if ends(a.0, b.0))).count()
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

    #[test]
    fn a_family_door_is_drawn_by_its_own_plan_symbol_not_a_generic_arc() {
        let (mut m, short) = model();
        let (level, wall_type): (i64, i64) =
            m.sql().query_row("SELECT level, wtype FROM wall WHERE id=?1", [short], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let w = m
            .add_wall(&WallSpec { a: (0.0, 5.0), b: (30.0, 5.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
            .unwrap();
        // no symbol lines and no joints: only the IFC operation says how the leaf moves
        let bare = |name: &str, ifc: &str| {
            format!("ddcf 4\nfamily {name}\ncategory door\nhost wall\n{ifc}param Width length type 900mm\nparam Height length type 2100mm\nextrude Leaf rect(-450mm, -20mm, 450mm, 20mm) z(0, Height)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(0, Height)\ntype \"Standard\"\n")
        };
        let mut put = |m: &mut Model, f: i64, x: f64| {
            let t = m.comp_types(f).unwrap()[0].0;
            m.add_opening_component(w, t, x, Swing::default()).unwrap().0
        };
        for (k, name) in ["Single Swing Door", "Pocket Door", "Sliding Door"].into_iter().enumerate() {
            let f = m.load_library_family(name).unwrap();
            put(&mut m, f, 3.0 + 4.0 * k as f64);
        }
        let f = m.load_family(&bare("Bare Sliding", "ifc IfcDoor SLIDING_TO_LEFT\n")).unwrap();
        put(&mut m, f, 15.0);
        let f = m.load_family(&bare("Bare Swing", "")).unwrap();
        let swings = put(&mut m, f, 18.0);
        let plain = m
            .add_opening(w, &OpeningSpec { along: 22.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() })
            .unwrap();
        let prims = m.plan_view(&crate::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap().prims;
        let mut arcs: Vec<i64> =
            prims.iter().filter_map(|p| match p { crate::ViewPrim::DoorSwing { opening, .. } => Some(*opening), _ => None }).collect();
        let mut leaves: Vec<i64> =
            prims.iter().filter_map(|p| match p { crate::ViewPrim::DoorLeaf { opening, .. } => Some(*opening), _ => None }).collect();
        arcs.sort();
        leaves.sort();
        assert_eq!(arcs, [swings, plain]);
        assert_eq!(leaves, [swings, plain]);
    }

    #[test]
    fn a_family_window_is_drawn_by_its_own_plan_symbol_not_generic_lines() {
        let (mut m, w) = model();
        let level: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        let mut put = |m: &mut Model, f: i64, x: f64| {
            let t = m.comp_types(f).unwrap()[0].0;
            m.add_opening_component(w, t, x, Swing::default()).unwrap().0
        };
        let f = m.load_library_family("Casement Window 1 Light").unwrap();
        let casement = put(&mut m, f, 1.5);
        let bare = "ddcf 4\nfamily Bare Window\ncategory window\nhost wall\nparam Width length type 900mm\nparam Height length type 1200mm\nextrude Pane rect(-450mm, -20mm, 450mm, 20mm) z(900mm, 900mm + Height)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(900mm, 900mm + Height)\ntype \"Standard\"\n";
        let f = m.load_family(bare).unwrap();
        let unsymbolled = put(&mut m, f, 4.0);
        let plain = m
            .add_opening(w, &OpeningSpec { along: 6.0, width: 0.9, sill: 0.9, height: 1.2, kind: "window".into() })
            .unwrap();
        let prims = m.plan_view(&crate::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap().prims;
        let mut lines: Vec<i64> =
            prims.iter().filter_map(|p| match p { crate::ViewPrim::WindowLine { opening, .. } => Some(*opening), _ => None }).collect();
        lines.sort();
        assert!(!lines.contains(&casement));
        assert_eq!(lines, [unsymbolled, unsymbolled, unsymbolled, plain, plain, plain]);
    }

    /// An upper plan that cuts an opening of a taller wall from below shows the family there too.
    #[test]
    fn an_upper_plan_shows_the_family_symbol_of_an_opening_it_cuts() {
        let (mut m, w) = model();
        let level: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        let upper = m.add_level("Mezzanine", 0.5).unwrap();
        let mut comps = vec![];
        for (name, x) in [("Single Swing Door", 1.5), ("Casement Window 1 Light", 4.0)] {
            let f = m.load_library_family(name).unwrap();
            let t = m.comp_types(f).unwrap()[0].0;
            comps.push(m.add_opening_component(w, t, x, Swing::default()).unwrap().1);
        }
        let plan = |m: &Model, level: i64| m.plan_view(&crate::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap().prims;
        let symbol = |prims: &[crate::ViewPrim], id: i64| -> Vec<((f64, f64), (f64, f64))> {
            prims
                .iter()
                .filter_map(|p| match p { crate::ViewPrim::Edge { table: "comp", element, a, b, .. } if *element == id => Some((*a, *b)), _ => None })
                .collect()
        };
        let (low, high) = (plan(&m, level), plan(&m, upper));
        let window = comps[1];
        for c in comps {
            assert!(!symbol(&low, c).is_empty());
            assert_eq!(symbol(&high, c), symbol(&low, c));
        }
        assert!(!high.iter().any(|p| matches!(p, crate::ViewPrim::DoorSwing { .. })));
        // the window's sill wall, both faces, on either plan
        let window = m.sql().query_row("SELECT opening FROM opening_comp WHERE comp=?1", [window], |r| r.get(0)).unwrap();
        assert_eq!((sill_faces(&m, &low, window), sill_faces(&m, &high, window)), (2, 2));
        // drawn only: the upper level owns no component
        assert!(m.components_plan(upper, ddc_geom::component::Lod::Medium).unwrap().is_empty());
    }

    #[test]
    fn wall_under_a_sill_keeps_its_faces_and_a_body_hidden_in_plan_is_not_cut() {
        let (mut m, w) = model();
        let level: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        let mut put = |m: &mut Model, f: i64, x: f64| {
            let t = m.comp_types(f).unwrap()[0].0;
            m.add_opening_component(w, t, x, Swing::default()).unwrap()
        };
        let f = m.load_library_family("Casement Window 1 Light").unwrap();
        let (sill_window, _) = put(&mut m, f, 1.5);
        let floor = "ddcf 4\nfamily Floor Window\ncategory window\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\nextrude Pane rect(-450mm, -20mm, 450mm, 20mm) z(0, Height)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(0, Height)\nsymbol line(-450mm, 0, 450mm, 0)\ntype \"Standard\"\n";
        let f = m.load_family(floor).unwrap();
        let (floor_window, _) = put(&mut m, f, 4.0);
        // the leaf is left to the symbol: only the jamb is cut
        let door = "ddcf 4\nfamily Jamb Door\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\nextrude Leaf rect(-400mm, -20mm, 450mm, 20mm) z(0, Height) show(3d, elev)\nextrude Jamb rect(-450mm, -50mm, -400mm, 50mm) z(0, Height)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(0, Height)\nsymbol line(-450mm, 0, -450mm, 900mm)\ntype \"Standard\"\n";
        let f = m.load_family(door).unwrap();
        let (door_opening, door) = put(&mut m, f, 6.0);
        let prims = m.plan_view(&crate::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap().prims;
        assert!(!prims.iter().any(|p| matches!(p, crate::ViewPrim::WindowLine { .. })));
        let faces = |prims: &[crate::ViewPrim]| [sill_window, floor_window, door_opening].map(|o| sill_faces(&m, prims, o));
        assert_eq!(faces(&prims), [2, 0, 0]);
        let cuts = prims.iter().filter(|p| matches!(p, crate::ViewPrim::SectionCut { table: "comp", element, .. } if *element == door)).count();
        assert_eq!(cuts, 1);
        // they are lines of the wall: hiding windows leaves them
        m.set_view_category_visible(crate::ViewKey::Plan(level), "window", false).unwrap();
        let prims = m.plan_view(&crate::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap().prims;
        assert_eq!(sill_faces(&m, &prims, sill_window), 2);
    }

    #[test]
    fn a_family_door_is_shown_and_hidden_with_the_doors_not_the_components() {
        let (mut m, w) = model();
        let level: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        let f = m.load_library_family("Single Swing Door").unwrap();
        let t = m.comp_types(f).unwrap()[0].0;
        let (_, c) = m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
        let v = crate::ViewKey::Plan(level);
        let drawn = |m: &Model| {
            let prims = m.plan_view(&crate::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap().prims;
            prims.iter().any(|p| matches!(p, crate::ViewPrim::Edge { table: "comp", element, .. } if *element == c))
        };
        // warm the view graphics, so that each change below is patched into them
        assert!(drawn(&m));
        m.set_view_category_visible(v, "comp", false).unwrap();
        assert!(drawn(&m));
        m.set_view_category_visible(v, "door", false).unwrap();
        assert!(!drawn(&m));
        assert!(m.view_paint(v).unwrap().hidden("comp", c));
    }

    #[test]
    fn symbols_of_another_detail_level_do_not_leave_an_opening_empty() {
        let (mut m, w) = model();
        let level: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        let fine = "ddcf 4\nfamily Fine Door\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\nextrude Leaf rect(-450mm, -20mm, 450mm, 20mm) z(0, Height) show(3d, elev)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(0, Height)\nsymbol line(-450mm, 0, -450mm, 900mm) show(fine)\ntype \"Standard\"\n";
        let f = m.load_family(fine).unwrap();
        let t = m.comp_types(f).unwrap()[0].0;
        let (o, _) = m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
        for (lod, own) in [(Lod::Coarse, false), (Lod::Medium, false), (Lod::Fine, true)] {
            assert_eq!(m.own_symbol_openings(lod).unwrap().contains(&o), own, "{lod:?}");
        }
        // the plan's own detail is medium: the generic symbol stands in
        let prims = m.plan_view(&crate::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap().prims;
        assert!(prims.iter().any(|p| matches!(p, crate::ViewPrim::DoorSwing { opening, .. } if *opening == o)));
    }

    /// Filling an opening writes no row of it, yet the component takes its graphics at once.
    #[test]
    fn a_component_put_into_a_hidden_door_is_hidden_at_once() {
        let (mut m, w) = model();
        let level: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
        let f = m.load_library_family("Single Swing Door").unwrap();
        let t = m.comp_types(f).unwrap()[0].0;
        let (kind, width, height, sill) = sizes(&m, t).unwrap();
        let o = OpeningSpec { along: 1.0, width, sill, height, kind: kind.into() };
        let a = m.add_opening(w, &o).unwrap();
        let v = crate::ViewKey::Plan(level);
        m.set_view_category_visible(v, "door", false).unwrap();
        assert!(m.view_paint(v).unwrap().hidden("opening", a));
        let c = m.add_component(&fill_spec(level, t, w, &o)).unwrap();
        assert_eq!(m.opening_component(a).unwrap(), Some(c));
        assert!(m.view_paint(v).unwrap().hidden("comp", c));
    }
}
