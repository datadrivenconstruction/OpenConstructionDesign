// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element rows the AI queries: the palette rows plus categories the palette cannot select
//! (roofs, stairs, railings have no `Sel` of their own), with project parameters as props.

use super::sets::{Key, Marks};
use crate::editor::bodies::BodyKind;
use crate::editor::{Editor, Sel};
use crate::scene_ids::{EXT_FREEFORM, EXT_SOLID};
use crate::query::{self, Row};
use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol};
use ddc_model::true_north::{side_of, survey_dir};
use ddc_model::Model;
use rusqlite::types::Value as Sql;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// `Sel::Ext` codes of rows that never reach a selection: only the AI thread sees them.
const EXT_ROOF: u16 = 60_001;
const EXT_STAIR: u16 = 60_002;
const EXT_RAILING: u16 = 60_003;

pub(super) type CacheKey = (u64, u64, u64);

thread_local! {
    static CACHE: RefCell<Option<(CacheKey, Rc<Vec<Row>>)>> = const { RefCell::new(None) };
    static LISTED: RefCell<Option<(CacheKey, Rc<Vec<Row>>)>> = const { RefCell::new(None) };
    static LIGHT: RefCell<Option<(CacheKey, Rc<Vec<Row>>)>> = const { RefCell::new(None) };
    static WITH_EXT: RefCell<Option<(CacheKey, bool, Rc<Vec<Row>>)>> = const { RefCell::new(None) };
}

/// The project is gone: its rows go too.
pub(crate) fn forget() {
    for c in [&CACHE, &LISTED, &LIGHT] {
        c.with(|c| *c.borrow_mut() = None);
    }
    WITH_EXT.with(|c| *c.borrow_mut() = None);
}

pub(super) fn cache_key(ed: &Editor) -> CacheKey {
    // not the connection's address: the next model opened on this thread may get the same one
    (
        ed.model.serial(),
        ed.model.sql().total_changes(),
        ed.revision,
    )
}

pub fn rows(ed: &Editor) -> Rc<Vec<Row>> {
    let key = cache_key(ed);
    if let Some(r) = CACHE.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|x| x.0 == key)
            .map(|x| x.1.clone())
    }) {
        return r;
    }
    let r = Rc::new(build(ed, true));
    CACHE.with(|c| *c.borrow_mut() = Some((key, r.clone())));
    r
}

/// `rows` and one row per element of every other kind ([`MORE_TABLES`], the category is the
/// table): what filters and queries search. Model totals stay with `rows`.
pub fn listed(ed: &Editor) -> Rc<Vec<Row>> {
    let key = cache_key(ed);
    if let Some(r) = LISTED.with(|c| c.borrow().as_ref().filter(|x| x.0 == key).map(|x| x.1.clone())) {
        return r;
    }
    let _s = ddc_model::perf::span("ai.rows.listed");
    let mut out: Vec<Row> = rows(ed).iter().cloned().collect();
    out.extend(more_rows(ed, true));
    let r = Rc::new(out);
    LISTED.with(|c| *c.borrow_mut() = Some((key, r.clone())));
    r
}

/// The rows of `rows`, without the stored properties (`prop`) when `stored` is off.
fn build(ed: &Editor, stored: bool) -> Vec<Row> {
    let mut out: Vec<Row> =
        (if stored { query::rows(ed) } else { query::plain_rows(ed) }).iter().cloned().collect();
    let palette = out.len();
    extend(&ed.model, &mut out);
    // the palette rows come with theirs
    if stored {
        query::attach_props(&ed.model, &mut out[palette..]);
        file_quantities(&mut out[palette..]);
    } else {
        file_numbers(&ed.model, &mut out[palette..]);
    }
    global_ids(&ed.model, &mut out);
    merge_params(&ed.model, &mut out);
    phase_props(&ed.model, &mut out);
    out
}

/// The rows `listed` adds to `rows`.
fn more_rows(ed: &Editor, stored: bool) -> Vec<Row> {
    let mut more = vec![];
    for (table, sql) in MORE_SQL {
        let Some(f) = crate::elem::by_table(table) else { continue };
        let kind = ddc_model::quantity_kind(table);
        more.extend(sql_rows(&ed.model, sql, |r| {
            let id: i64 = r.get("id")?;
            let Some(sel) = f.sel(id) else { return Ok(None) };
            let level = r.get::<_, Option<i64>>("level")?.unwrap_or(0);
            let mut x = row(sel, f.table, level, r.get("ty")?, r.get("name")?, vec![]);
            x.mark = r.get::<_, Option<String>>("mark")?.unwrap_or_default();
            Ok(Some(x))
        }).into_iter().flatten());
        let sums = format!(
            "SELECT ref, sum(volume), sum(area), sum(length) FROM struct_qty WHERE kind='{kind}' GROUP BY ref"
        );
        let qty: HashMap<i64, [f64; 3]> = sql_rows(&ed.model, &sums, |r| {
            Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?]))
        })
        .into_iter()
        .collect();
        for x in more.iter_mut().filter(|x: &&mut Row| x.cat == f.table) {
            if let Some(q) = qty.get(&x.id()) {
                x.nums = vec![("volume", q[0]), ("area", q[1]), ("length", q[2])];
            }
        }
    }
    if stored {
        query::attach_props(&ed.model, &mut more);
    }
    global_ids(&ed.model, &mut more);
    merge_params(&ed.model, &mut more);
    phase_props(&ed.model, &mut more);
    more
}

/// [`listed`] without the stored properties: what a list needs when its filter names none;
/// [`with_stored`] completes the rows of the page shown.
pub fn listed_light(ed: &Editor) -> Rc<Vec<Row>> {
    let key = cache_key(ed);
    if let Some(r) = LIGHT.with(|c| c.borrow().as_ref().filter(|x| x.0 == key).map(|x| x.1.clone())) {
        return r;
    }
    let mut out = build(ed, false);
    out.extend(more_rows(ed, false));
    let r = Rc::new(out);
    LIGHT.with(|c| *c.borrow_mut() = Some((key, r.clone())));
    r
}

/// Whether `all` came from [`listed_light`].
pub fn is_light(all: &Rc<Vec<Row>>) -> bool {
    LIGHT.with(|c| c.borrow().as_ref().is_some_and(|x| Rc::ptr_eq(&x.1, all)))
}

/// The keys of the stored properties, as a filter can name them.
pub fn stored_keys(m: &Model) -> BTreeSet<String> {
    let keys = sql_rows(m, "SELECT DISTINCT key FROM prop", |r| r.get::<_, String>(0));
    keys.iter().flat_map(|k| [k.to_lowercase(), query::canon(k)]).collect()
}

/// The keys of the stored properties of listed elements, lowercase as a row holds them.
pub fn listed_stored_keys(m: &Model, rows: &[Row]) -> BTreeSet<String> {
    let kinds: std::collections::HashSet<&str> = rows.iter().map(|r| key_of(r).table()).collect();
    sql_rows(m, "SELECT DISTINCT kind, key FROM prop", |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .into_iter()
        .filter(|(kind, _)| kinds.contains(kind.as_str()))
        .map(|(_, key)| key.to_lowercase())
        .collect()
}

/// The rows `filter` is tested on: with the stored properties only when it can read one.
pub fn listed_to_test(ed: &Editor, filter: &str, e: &query::Expr) -> Rc<Vec<Row>> {
    if asks_exterior(Some(filter)) || query::reads_stored(e, &stored_keys(&ed.model)) {
        listed_for(ed, Some(filter))
    } else {
        listed_light(ed)
    }
}

/// Copies of light rows with their stored properties, read for these elements only; the order
/// of a row's properties is that of [`listed`].
pub fn with_stored(m: &Model, page: &[&Row]) -> Vec<Row> {
    let mut out: Vec<Row> = page.iter().map(|r| (*r).clone()).collect();
    let had: Vec<Vec<(String, String)>> = out.iter_mut().map(|r| std::mem::take(&mut r.props)).collect();
    query::attach_props_at(m, &mut out);
    for (r, mut had) in out.iter_mut().zip(had) {
        let head = had.iter().take_while(|p| p.0 == FAMILY_CATEGORY).count();
        let tail = had.split_off(head);
        had.append(&mut r.props);
        had.extend(tail);
        r.props = had;
    }
    out
}

/// [`file_quantities`] without the rest of the stored properties: only the quantity rows are read.
fn file_numbers(m: &Model, out: &mut [Row]) {
    if !out.iter().any(|r| r.cat == "imported" && r.nums.is_empty()) {
        return;
    }
    let had: Vec<usize> = out.iter().map(|r| r.props.len()).collect();
    let mut cond = "?1 IS NULL AND (key LIKE 'ifc.quantitysets'".to_string();
    for name in FILE_QUANTITIES.iter().flat_map(|q| q.1) {
        cond += &format!(" OR key LIKE '%.{name}'");
    }
    cond.push(')');
    query::attach_where(m, out, &cond, None);
    file_quantities(out);
    for (r, n) in out.iter_mut().zip(had) {
        r.props.truncate(n);
    }
}

/// Whether a filter text reads `is_external` or `interior`: those need the wall flags, which cost
/// a pass over every wall region, so only a filter that asks for them pays.
pub fn asks_exterior(filter: Option<&str>) -> bool {
    filter.is_some_and(|t| {
        let t = t.to_lowercase();
        t.contains(IS_EXTERNAL) || t.contains(INTERIOR) || t.contains(FACADE) || t.contains(ORIENTATION)
            || [ROOM, WINDOWS, DOORS].iter().any(|k| asks_key(&t, k))
    })
}

/// Columns whose values are worked out only when asked for.
pub(super) fn computed(field: &str) -> bool {
    [IS_EXTERNAL, INTERIOR, FACADE, ORIENTATION, ROOM, WINDOWS, DOORS].contains(&field.to_lowercase().as_str())
}

/// `key` read as a key (`room=204`), not as the category word.
fn asks_key(t: &str, key: &str) -> bool {
    t.match_indices(key).any(|(i, _)| {
        let before_ok = t[..i].chars().next_back().map_or(true, |c| !c.is_alphanumeric() && c != '_');
        let after = t[i + key.len()..].trim_start();
        before_ok && after.starts_with(['=', '!', '~', ':', '<', '>'])
    })
}

fn with_exterior(ed: &Editor, listed: bool) -> Rc<Vec<Row>> {
    let key = cache_key(ed);
    if let Some(r) = WITH_EXT.with(|c| c.borrow().as_ref().filter(|x| x.0 == key && x.1 == listed).map(|x| x.2.clone())) {
        return r;
    }
    let mut out: Vec<Row> = (if listed { self::listed(ed) } else { rows(ed) }).iter().cloned().collect();
    exterior(&ed.model, &mut out);
    place(ed, &mut out);
    let r = Rc::new(out);
    WITH_EXT.with(|c| *c.borrow_mut() = Some((key, listed, r.clone())));
    r
}

/// [`rows`], with the exterior flags when `filter` reads them.
pub fn rows_for(ed: &Editor, filter: Option<&str>) -> Rc<Vec<Row>> {
    if asks_exterior(filter) { with_exterior(ed, false) } else { rows(ed) }
}

/// [`listed`], with the exterior flags when `filter` reads them.
pub fn listed_for(ed: &Editor, filter: Option<&str>) -> Rc<Vec<Row>> {
    if asks_exterior(filter) { with_exterior(ed, true) } else { listed(ed) }
}

pub fn key_of(r: &Row) -> Key {
    Key {
        cat: r.cat,
        id: r.id(),
    }
}

/// What a frozen key remembers of its element: another element on a reused rowid usually differs.
pub fn mark_of(r: &Row) -> u32 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    r.cat.hash(&mut h);
    r.ty.hash(&mut h);
    r.level.hash(&mut h);
    h.finish() as u32 | 1
}

pub fn marks(ed: &Editor) -> Marks {
    listed(ed)
        .iter()
        .map(|r| ((key_of(r).table(), r.id()), (r.cat, mark_of(r))))
        .collect()
}

/// Selection of a key; `None` for categories the assign logic does not know.
pub fn sel_of(k: Key) -> Option<Sel> {
    Some(match k.cat {
        "wall" => Sel::Wall(k.id),
        "door" | "window" | "opening" => Sel::Opening(k.id),
        "curtain" => Sel::Curtain(k.id),
        "floor" => Sel::Slab(k.id),
        "room" => Sel::Room(k.id),
        "mep" => Sel::Mep(k.id),
        "comp" => Sel::Comp(k.id),
        "column" => Sel::Body(BodyKind::Column, k.id),
        "beam" => Sel::Body(BodyKind::Beam, k.id),
        "ceiling" => Sel::Body(BodyKind::Ceiling, k.id),
        "imported" => Sel::Body(BodyKind::Mesh, k.id),
        "roof" => Sel::Ext(EXT_ROOF, k.id),
        "stair" => Sel::Ext(EXT_STAIR, k.id),
        "railing" => Sel::Ext(EXT_RAILING, k.id),
        "solid" => Sel::Ext(EXT_SOLID, k.id),
        "freeform" => Sel::Ext(EXT_FREEFORM, k.id),
        "mass" => Sel::Mass(k.id),
        other => return crate::elem::by_table(other).and_then(|f| f.sel(k.id)),
    })
}

/// Key of a live selection; the window's own `Sel::Ext` kinds have no AI category.
pub fn key_of_sel(s: Sel, door: impl Fn(i64) -> &'static str) -> Option<Key> {
    Some(match s {
        Sel::Wall(id) => Key { cat: "wall", id },
        Sel::Opening(id) => Key { cat: door(id), id },
        Sel::Curtain(id) | Sel::Panel(id, _) => Key { cat: "curtain", id },
        Sel::Slab(id) => Key { cat: "floor", id },
        Sel::Room(id) => Key { cat: "room", id },
        Sel::Mep(id) => Key { cat: "mep", id },
        Sel::Comp(id) => Key { cat: "comp", id },
        Sel::Body(BodyKind::Column, id) => Key { cat: "column", id },
        Sel::Body(BodyKind::Beam, id) => Key { cat: "beam", id },
        Sel::Body(BodyKind::Ceiling, id) => Key { cat: "ceiling", id },
        Sel::Body(BodyKind::Mesh, id) => Key {
            cat: "imported",
            id,
        },
        Sel::Mass(id) => Key { cat: "mass", id },
        Sel::Ext(EXT_SOLID, id) => Key { cat: "solid", id },
        Sel::Ext(EXT_FREEFORM, id) => Key { cat: "freeform", id },
        Sel::Ext(..) | Sel::Anno(_) => return None,
    })
}

pub(crate) fn sql_rows<T>(
    m: &Model,
    sql: &str,
    f: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Vec<T> {
    let Ok(mut st) = m.sql().prepare(sql) else {
        return vec![];
    };
    let Ok(it) = st.query_map([], |r| f(r)) else {
        return vec![];
    };
    it.flatten().collect()
}

fn row(
    sel: Sel,
    cat: &'static str,
    level: i64,
    ty: String,
    name: String,
    nums: Vec<(&'static str, f64)>,
) -> Row {
    Row {
        sel,
        cat,
        level,
        ty,
        name,
        mark: String::new(),
        nums,
        props: vec![],
    }
}

fn nums(pairs: [(&'static str, Option<f64>); 2]) -> Vec<(&'static str, f64)> {
    pairs
        .into_iter()
        .filter_map(|(k, v)| v.map(|x| (k, x)))
        .collect()
}

/// Mass in kg of a member (volume times the density of its material); none without a density.
fn weight(kg: Option<f64>) -> Option<(&'static str, f64)> {
    kg.filter(|k| k.is_finite() && *k > 0.0).map(|k| ("weight", k))
}

fn extend(m: &Model, out: &mut Vec<Row>) {
    // the column's axis runs from its base on its level to its top on the top level (or its
    // level), over to the top point when it leans: its length is that segment
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, t.name, q.volume, q.surface, q.volume*mt.density,
            e.x, e.y, l.elevation + e.base_offset,
            COALESCE(e.tx, e.x), COALESCE(e.ty, e.y), COALESCE(tl.elevation, l.elevation) + e.top_offset
         FROM col e JOIN member_type t ON t.id=e.mtype
         JOIN level l ON l.id=e.level
         LEFT JOIN level tl ON tl.id=e.top_level
         LEFT JOIN material mt ON mt.name=t.material
         LEFT JOIN member_qty q ON q.kind='column' AND q.ref=e.id ORDER BY e.id",
        |r| {
            let mut n = nums([("volume", r.get(3)?), ("area", r.get(4)?)]);
            let g = |i| r.get::<_, f64>(i);
            let len = (g(9)? - g(6)?).hypot(g(10)? - g(7)?).hypot(g(11)? - g(8)?);
            if len.is_finite() {
                n.push(("length", len));
            }
            n.extend(weight(r.get(5)?));
            Ok(row(
                Sel::Body(BodyKind::Column, r.get(0)?),
                "column",
                r.get(1)?,
                r.get(2)?,
                String::new(),
                n,
            ))
        },
    ));
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, t.name, q.volume, q.surface,
            e.ax, e.ay, e.az, e.bx, e.by, e.bz, e.bulge, e.start_ext, e.end_ext,
            q.volume*mt.density
         FROM beam e JOIN member_type t ON t.id=e.mtype
         LEFT JOIN material mt ON mt.name=t.material
         LEFT JOIN member_qty q ON q.kind='beam' AND q.ref=e.id ORDER BY e.id",
        |r| {
            let mut n = nums([("volume", r.get(3)?), ("area", r.get(4)?)]);
            let g = |i| r.get::<_, f64>(i);
            let (a, b, bulge) = ((g(5)?, g(6)?), (g(8)?, g(9)?), g(11)?);
            let plan = if bulge != 0.0 {
                query::axis_len(a, b, bulge)
            } else {
                query::axis_len(a, b, 0.0) + g(12)? + g(13)?
            };
            n.push(("length", plan.hypot(g(10)? - g(7)?)));
            n.extend(weight(r.get(14)?));
            Ok(row(
                Sel::Body(BodyKind::Beam, r.get(0)?),
                "beam",
                r.get(1)?,
                r.get(2)?,
                String::new(),
                n,
            ))
        },
    ));
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, t.name,
            (SELECT sum(volume) FROM roof_qty WHERE roof=e.id),
            (SELECT max(area) FROM roof_qty WHERE roof=e.id)
         FROM roof e JOIN slab_type t ON t.id=e.stype ORDER BY e.id",
        |r| {
            let n = nums([("volume", r.get(3)?), ("area", r.get(4)?)]);
            Ok(row(
                Sel::Ext(EXT_ROOF, r.get(0)?),
                "roof",
                r.get(1)?,
                r.get(2)?,
                String::new(),
                n,
            ))
        },
    ));
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, t.name,
            (SELECT sum(volume) FROM ceiling_qty WHERE ceiling=e.id),
            (SELECT max(area) FROM ceiling_qty WHERE ceiling=e.id)
         FROM ceiling e JOIN slab_type t ON t.id=e.stype ORDER BY e.id",
        |r| {
            let n = nums([("volume", r.get(3)?), ("area", r.get(4)?)]);
            Ok(row(
                Sel::Body(BodyKind::Ceiling, r.get(0)?),
                "ceiling",
                r.get(1)?,
                r.get(2)?,
                String::new(),
                n,
            ))
        },
    ));
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, e.material, q.volume, e.x, e.y, e.angle FROM stair e
         LEFT JOIN stair_qty q ON q.stair=e.id ORDER BY e.id",
        |r| {
            let mut n = nums([("volume", r.get(3)?), ("area", None)]);
            // where it stands: the middle of the first riser, m, and the run direction, degrees
            n.push(("x", r.get(4)?));
            n.push(("y", r.get(5)?));
            n.push(("angle", r.get::<_, f64>(6)?.to_degrees()));
            Ok(row(
                Sel::Ext(EXT_STAIR, r.get(0)?),
                "stair",
                r.get(1)?,
                r.get(2)?,
                String::new(),
                n,
            ))
        },
    ));
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, e.material, q.length, q.volume FROM railing e
         LEFT JOIN railing_qty q ON q.railing=e.id ORDER BY e.id",
        |r| {
            let n = nums([("length", r.get(3)?), ("volume", r.get(4)?)]);
            Ok(row(
                Sel::Ext(EXT_RAILING, r.get(0)?),
                "railing",
                r.get(1)?,
                r.get(2)?,
                String::new(),
                n,
            ))
        },
    ));
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, s.name FROM mep_run e JOIN mep_system s ON s.id=e.system ORDER BY e.id",
        |r| Ok(row(Sel::Mep(r.get(0)?), "mep", r.get(1)?, r.get(2)?, String::new(), vec![])),
    ));
    for r in out.iter_mut().filter(|r| r.cat == "mep") {
        if let Ok(s) = m.mep_run(r.id()) {
            r.nums.push(("length", ddc_model::run_axis_length(&s)));
        }
    }
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, f.name || ': ' || t.name, f.category, q.volume, q.surface FROM comp e
         JOIN comp_type t ON t.id=e.ctype JOIN comp_family f ON f.id=t.family
         LEFT JOIN comp_qty q ON q.comp=e.id ORDER BY e.id",
        |r| {
            let n = nums([("volume", r.get(4)?), ("area", r.get(5)?)]);
            let mut x = row(Sel::Comp(r.get(0)?), "comp", r.get(1)?, r.get(2)?, String::new(), n);
            // a lift landing door is a door of its family, not an opening: a filter tells them apart
            if let Some(c) = r.get::<_, Option<String>>(3)?.filter(|c| !c.is_empty()) {
                x.props.push((FAMILY_CATEGORY.to_string(), c));
            }
            Ok(x)
        },
    ));
    // scripts and the assistant build mostly solids: a read that skips them sees an empty model
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.level, e.material, e.name, q.volume, q.area FROM solid e
         LEFT JOIN solid_qty q ON q.solid=e.id WHERE e.void=0 ORDER BY e.id",
        |r| {
            let n = nums([("volume", r.get(4)?), ("area", r.get(5)?)]);
            Ok(row(Sel::Ext(EXT_SOLID, r.get(0)?), "solid", r.get(1)?, r.get(2)?, r.get(3)?, n))
        },
    ));
    out.extend(sql_rows(
        m,
        concat!(
            "SELECT id, level, name FROM mass WHERE void=0 AND id NOT IN (",
            ddc_model::mass_operands_sql!(),
            ") ORDER BY id"
        ),
        |r| Ok(row(Sel::Mass(r.get(0)?), "mass", r.get(1)?, String::new(), r.get(2)?, vec![])),
    ));
    for (id, s) in m.freeforms(None).unwrap_or_default() {
        let q = m.freeform_quantities(id).ok();
        let n = nums([("volume", q.as_ref().map(|q| q.volume)), ("area", q.as_ref().map(|q| q.area))]);
        out.push(row(Sel::Ext(EXT_FREEFORM, id), "freeform", s.level, s.material, s.name, n));
    }
    out.extend(sql_rows(
        m,
        "SELECT id, coalesce(level, 0), category, name FROM mesh ORDER BY id",
        |r| {
            Ok(row(
                Sel::Body(BodyKind::Mesh, r.get(0)?),
                "imported",
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                vec![],
            ))
        },
    ));
}

fn sql_text(v: Sql) -> Option<String> {
    match v {
        Sql::Integer(i) => Some(i.to_string()),
        Sql::Real(x) => Some(x.to_string()),
        Sql::Text(s) => Some(s),
        Sql::Null | Sql::Blob(_) => None,
    }
}

/// Tables whose rows are elements the person can see in a plan card.
pub const ELEMENT_TABLES: [&str; 14] = [
    "wall",
    "opening",
    "curtain_wall",
    "slab",
    "room",
    "col",
    "beam",
    "roof",
    "ceiling",
    "stair",
    "railing",
    "mep_run",
    "comp",
    "mesh",
];

/// Every other element kind, listed by filters and queries.
pub const MORE_TABLES: [&str; 16] = [
    "shaft",
    "zone",
    "grid",
    "ref_plane",
    "iso_footing",
    "strip_footing",
    "raft",
    "brace",
    "truss",
    "beam_system",
    "ramp",
    "rebar_set",
    "analytical_adj",
    "toposolid",
    "anno",
    "room_sep",
];

/// Kinds that are not parts of the building itself: a filter that only excludes
/// (`type!=X`) does not change them.
pub const NOT_BUILDING: [&str; 8] =
    ["zone", "grid", "ref_plane", "rebar_set", "analytical_adj", "toposolid", "anno", "room_sep"];

/// A row per element of `MORE_TABLES`: id, level, ty, name, mark. What spans levels or follows a
/// host has no level, so no level filter takes it, `level!=` neither.
const MORE_SQL: [(&str, &str); 16] = [
    ("shaft", "SELECT id, level, '' ty, '' name, NULL mark FROM shaft ORDER BY id"),
    ("zone", "SELECT id, NULL level, '' ty, name, NULL mark FROM zone ORDER BY id"),
    ("grid", "SELECT id, NULL level, '' ty, name, NULL mark FROM grid ORDER BY id"),
    ("ref_plane", "SELECT id, NULL level, '' ty, name, NULL mark FROM ref_plane ORDER BY id"),
    ("iso_footing", "SELECT id, level, material ty, '' name, NULL mark FROM iso_footing ORDER BY id"),
    ("strip_footing", "SELECT id, level, material ty, '' name, NULL mark FROM strip_footing ORDER BY id"),
    ("raft", "SELECT id, level, material ty, '' name, NULL mark FROM raft ORDER BY id"),
    ("brace", "SELECT e.id, e.level, t.name ty, '' name, NULL mark FROM brace e
        JOIN member_type t ON t.id=e.mtype ORDER BY e.id"),
    ("truss", "SELECT e.id, e.level, t.name ty, '' name, NULL mark FROM truss e
        JOIN member_type t ON t.id=e.chord_type ORDER BY e.id"),
    ("beam_system", "SELECT e.id, e.level, t.name ty, '' name, NULL mark FROM beam_system e
        JOIN member_type t ON t.id=e.mtype ORDER BY e.id"),
    ("ramp", "SELECT id, level, material ty, '' name, NULL mark FROM ramp ORDER BY id"),
    ("rebar_set", "SELECT e.id, NULL level, t.name ty, e.host_kind || ' ' || e.host name, e.mark
        FROM rebar_set e JOIN rebar_type t ON t.id=e.rtype ORDER BY e.id"),
    ("analytical_adj", "SELECT id, NULL level, kind ty, kind || ' ' || ref name, NULL mark
        FROM analytical_adj ORDER BY id"),
    ("toposolid", "SELECT id, NULL level, material ty, name, NULL mark FROM toposolid ORDER BY id"),
    ("anno", "SELECT id, CASE view_kind WHEN 'plan' THEN view_id END level, kind ty, '' name, NULL mark
        FROM anno ORDER BY id"),
    ("room_sep", "SELECT id, level, '' ty, '' name, NULL mark FROM room_sep ORDER BY id"),
];

/// Tables the card and the receipts count besides `ELEMENT_TABLES`: geometry rows a person sees
/// as elements but that checkpoints and queries list by their own paths.
pub const GEOMETRY_TABLES: [&str; 2] = ["solid", "shell_elem"];

/// Rows of a lattice that stand for its nodes and members in the receipt.
pub const LATTICE_ROWS: [&str; 2] = ["gridshell_node", "gridshell_bar"];

const TYPE_COLS: [(&str, &str, &str); 7] = [
    ("wall", "wtype", "wall_type"),
    ("slab", "stype", "slab_type"),
    ("roof", "stype", "slab_type"),
    ("ceiling", "stype", "slab_type"),
    ("col", "mtype", "member_type"),
    ("beam", "mtype", "member_type"),
    ("comp", "ctype", "comp_type"),
];

/// Property of a component row: the category its family declares (`door` for a lift landing door).
pub const FAMILY_CATEGORY: &str = "family_category";

/// Properties of a wall and of a door or window in it: `is_external` as the IFC export writes it
/// (an explicit `Pset_WallCommon.IsExternal`, else a face of the wall outside every closed wall
/// region of its level) and `interior`, its opposite, so "every interior door" is one filter.
pub const IS_EXTERNAL: &str = "is_external";
pub const INTERIOR: &str = "interior";

fn exterior(m: &Model, out: &mut [Row]) {
    let Ok(flags) = ddc_io::ifc::wall_flags(m) else { return };
    let hosts: HashMap<i64, i64> =
        sql_rows(m, "SELECT id, wall FROM opening", |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .into_iter()
            .collect();
    for r in out.iter_mut() {
        let ext = match r.sel {
            Sel::Wall(id) => flags.get(&id),
            Sel::Opening(id) => hosts.get(&id).and_then(|w| flags.get(w)),
            _ => None,
        };
        if let Some(&e) = ext {
            r.props.retain(|p| p.0 != IS_EXTERNAL && p.0 != INTERIOR);
            r.props.push((IS_EXTERNAL.to_string(), e.to_string()));
            r.props.push((INTERIOR.to_string(), (!e).to_string()));
        }
    }
}

pub const FACADE: &str = "facade";
pub const ORIENTATION: &str = "orientation";
pub const ROOM: &str = "room";
/// How many windows and doors stand on a room's outline.
pub const WINDOWS: &str = "windows";
pub const DOORS: &str = "doors";
/// How far from a room's outline a wall or opening still counts as the room's own.
pub(super) const ROOM_REACH: f64 = 0.3;

/// Which way the outer face of a wall looks, in plan axes: the chord's normal for a straight
/// wall, the normal at each point of the arc for a curved one.
struct Facing {
    chord: (f64, f64),
    arc: Option<(ArcAxis, f64)>,
}

impl Facing {
    fn new(chord: (f64, f64), arc: Option<ArcAxis>) -> Self {
        let arc = arc.map(|ax| {
            let ch = ax.b - ax.a;
            (ax, if -ch.y * chord.0 + ch.x * chord.1 >= 0.0 { 1.0 } else { -1.0 })
        });
        Facing { chord, arc }
    }

    /// Outward normal at distance `s` along the axis.
    fn at(&self, s: f64) -> (f64, f64) {
        match &self.arc {
            Some((ax, k)) => {
                let t = ax.tangent_at(s.clamp(0.0, ax.length()));
                (-k * t.y, k * t.x)
            }
            None => self.chord,
        }
    }

    /// The compass sides it looks to by the site's true north, the one most of its length does first.
    fn sides(&self, north: f64) -> Vec<&'static str> {
        let Some((ax, _)) = &self.arc else { return vec![side_of(survey_dir(north, self.chord))] };
        let n = ((ax.sweep.abs().to_degrees() / ARC_STEP_DEG).ceil() as usize).clamp(1, 72);
        let mut share: Vec<(&'static str, usize)> = vec![];
        for k in 0..n {
            let side = side_of(survey_dir(north, self.at(ax.length() * (k as f64 + 0.5) / n as f64)));
            match share.iter_mut().find(|x| x.0 == side) {
                Some(x) => x.1 += 1,
                None => share.push((side, 1)),
            }
        }
        share.sort_by_key(|x| std::cmp::Reverse(x.1));
        share.into_iter().map(|x| x.0).collect()
    }
}

/// An arc wall is told apart into segments of this turn when it is given its facades, degrees.
const ARC_STEP_DEG: f64 = 10.0;

pub(super) fn near_ring(rings: &[Vec<(f64, f64)>], x: f64, y: f64, reach: f64) -> bool {
    rings.iter().any(|ring| {
        (0..ring.len()).any(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l2 = dx * dx + dy * dy;
            let t = if l2 < 1e-12 { 0.0 } else { (((x - a.0) * dx + (y - a.1) * dy) / l2).clamp(0.0, 1.0) };
            (x - a.0 - t * dx).hypot(y - a.1 - t * dy) <= reach
        })
    })
}

/// The way out of the building from the wall that hosts opening `id`, a unit plan vector;
/// `None` for an inner wall.
pub(super) fn outward_of(ed: &Editor, id: i64) -> Option<(f64, f64)> {
    let m = &ed.model;
    let host = |r: &rusqlite::Row| r.get::<_, i64>(0);
    let wall = m.sql().query_row("SELECT wall FROM opening WHERE id=?1", [id], host).ok()?;
    let n = *ddc_io::ifc::wall_outward(m).ok()?.get(&wall)?;
    let len = n.0.hypot(n.1);
    (len > 1e-9).then(|| (n.0 / len, n.1 / len))
}

/// `facade` (the compass side a wall that borders the outside, and a door or window in it,
/// looks to, by the site's true north) and `room` (number and name of every room that holds the element's centre,
/// or that a wall or opening stands on the outline of).
fn place(ed: &Editor, out: &mut [Row]) {
    let m = &ed.model;
    // the site's true-north angle turns the plan against survey axes
    let north = m.true_north_deg();
    let mut arcs: HashMap<i64, ArcAxis> = sql_rows(m, "SELECT id, ax, ay, bx, by, bulge FROM wall WHERE bulge <> 0", |r| {
        Ok((r.get::<_, i64>(0)?, [r.get::<_, f64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?]))
    })
    .into_iter()
    .filter_map(|(id, v)| ArcAxis::new(v2(v[0], v[1]), v2(v[2], v[3]), v[4], Tol::default()).ok().map(|ax| (id, ax)))
    .collect();
    let mut face: HashMap<i64, Facing> = HashMap::new();
    if let Ok(out_n) = ddc_io::ifc::wall_outward(m) {
        for (id, n) in out_n {
            face.insert(id, Facing::new(n, arcs.remove(&id)));
        }
    }
    let hosts: HashMap<i64, (i64, f64)> = sql_rows(m, "SELECT id, wall, along + width / 2 FROM opening", |r| {
        Ok((r.get::<_, i64>(0)?, (r.get::<_, i64>(1)?, r.get::<_, f64>(2)?)))
    })
    .into_iter()
    .collect();
    for r in out.iter_mut() {
        let sides = match r.sel {
            Sel::Wall(id) => face.get(&id).map(|f| f.sides(north)),
            Sel::Opening(id) => hosts.get(&id).and_then(|h| face.get(&h.0).map(|f| vec![side_of(survey_dir(north, f.at(h.1)))])),
            _ => None,
        };
        if let Some(sides) = sides {
            r.props.push((ORIENTATION.to_string(), sides[0].to_string()));
            r.props.extend(sides.iter().map(|s| (FACADE.to_string(), s.to_string())));
        }
    }
    let Ok(space) = super::qspatial::space_of(ed) else { return };
    let named: HashMap<i64, (String, String)> =
        out.iter().filter(|r| r.cat == "room").map(|r| (r.id(), (r.mark.clone(), r.name.clone()))).collect();
    let at: HashMap<(&str, i64), &super::qspatial::El> = space.els.iter().map(|e| ((e.cat, e.id), e)).collect();
    // the axis of a thick wall is farther from the outline than the usual reach
    let thick: HashMap<i64, f64> = out
        .iter()
        .filter(|r| r.cat == "wall")
        .filter_map(|r| Some((r.id(), r.nums.iter().find(|n| n.0 == "thickness")?.1)))
        .collect();
    let mut count: HashMap<i64, (usize, usize)> = HashMap::new();
    for r in out.iter_mut().filter(|r| r.cat != "room") {
        let Some(e) = at.get(&(r.cat, r.id())) else { continue };
        let (cx, cy) = ((e.lo[0] + e.hi[0]) / 2.0, (e.lo[1] + e.hi[1]) / 2.0);
        let on_outline = matches!(r.cat, "wall" | "door" | "window" | "opening");
        let wall = if r.cat == "wall" { Some(r.id()) } else { hosts.get(&r.id()).filter(|_| on_outline).map(|h| h.0) };
        let reach = wall.and_then(|w| thick.get(&w)).map_or(ROOM_REACH, |t| ROOM_REACH.max(t / 2.0 + 0.05));
        for room in space.rooms.iter().filter(|q| q.level == e.level) {
            let hit = super::qspatial::inside_ring(&room.rings, cx, cy) || (on_outline && near_ring(&room.rings, cx, cy, reach));
            if hit {
                let n = count.entry(room.id).or_default();
                n.0 += usize::from(r.cat == "window");
                n.1 += usize::from(r.cat == "door");
            }
            let Some((num, name)) = named.get(&room.id).filter(|_| hit) else { continue };
            for v in [num, name].into_iter().filter(|v| !v.is_empty()) {
                r.props.push((ROOM.to_string(), v.clone()));
            }
        }
    }
    // a room without an outline is not told to have none
    let outlined: std::collections::HashSet<i64> = space.rooms.iter().filter(|q| !q.rings.is_empty()).map(|q| q.id).collect();
    for r in out.iter_mut().filter(|r| r.cat == "room" && outlined.contains(&r.id())) {
        let n = count.get(&r.id()).copied().unwrap_or_default();
        r.nums.push((WINDOWS, n.0 as f64));
        r.nums.push((DOORS, n.1 as f64));
    }
}

/// Property of an imported element: its IFC GlobalId in the file it came from.
pub const GLOBAL_ID: &str = "globalid";

/// Values the program computes and only adds to the rows: filters read them, nothing sets them.
/// A name here is there, so a refusal never offers to make a parameter of it.
pub(crate) const ROW_ONLY: [&str; 13] = [
    FAMILY_CATEGORY, IS_EXTERNAL, INTERIOR, FACADE, ORIENTATION, ROOM, WINDOWS, DOORS, GLOBAL_ID, "phase", "phase_demolished",
    "phase_status", "side",
];

/// `phase`, `phase_demolished` and `phase_status` of every element that has phases.
fn phase_props(m: &Model, out: &mut [Row]) {
    let Ok(ix) = m.phase_index() else { return };
    for r in out {
        let table = key_of(r).table();
        if !ddc_model::PHASED.iter().any(|p| *p == table) {
            continue;
        }
        let id = r.id();
        let e = ix.get(table, id);
        r.props.push(("phase".into(), ix.name(e.created).to_string()));
        if let Some(d) = e.demolished {
            r.props.push(("phase_demolished".into(), ix.name(d).to_string()));
        }
        r.props.push(("phase_status".into(), ix.renovation(table, id).word().to_string()));
    }
}

fn global_ids(m: &Model, out: &mut [Row]) {
    let links = sql_rows(m, "SELECT kind, ref, min(guid) FROM ext_ref GROUP BY kind, ref", |r| {
        let guid = ddc_model::ifc_guid(&r.get::<_, String>(2)?).to_string();
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, guid))
    });
    if links.is_empty() {
        return;
    }
    let at: HashMap<(&'static str, i64), usize> = out
        .iter()
        .enumerate()
        .map(|(i, r)| ((key_of(r).table(), r.id()), i))
        .collect();
    let tables: HashMap<&str, &'static str> = at.keys().map(|k| (k.0, k.0)).collect();
    let mut found: HashMap<usize, String> = HashMap::new();
    for (kind, id, guid) in links {
        // a door or window has two: the filler's own, which the file shows as the door, wins
        let fill = kind == "opening_fill";
        let table = tables.get(if fill { "opening" } else { kind.as_str() });
        let Some(&i) = table.and_then(|t| at.get(&(*t, id))) else {
            continue;
        };
        if fill {
            found.insert(i, guid);
        } else {
            found.entry(i).or_insert(guid);
        }
    }
    for (i, guid) in found {
        out[i].props.push((GLOBAL_ID.to_string(), guid));
    }
}

/// Row number and the quantity names that give it, the first one the file has wins.
const FILE_QUANTITIES: [(&str, &[&str]); 6] = [
    ("volume", &["netvolume", "grossvolume"]),
    ("area", &["netarea", "netsidearea", "netfloorarea", "outersurfacearea", "grossarea", "grosssidearea", "grossfloorarea"]),
    ("length", &["length"]),
    ("height", &["height"]),
    ("width", &["width"]),
    ("weight", &["netweight", "grossweight"]),
];

/// An imported mesh has no computed quantities: those the file states (SI, from its quantity
/// sets) are its numbers.
fn file_quantities(out: &mut [Row]) {
    for r in out.iter_mut().filter(|r| r.cat == "imported" && r.nums.is_empty()) {
        let Some(sets) = r.props.iter().find(|p| p.0 == "ifc.quantitysets").map(|p| p.1.to_lowercase()) else {
            continue;
        };
        for (num, names) in FILE_QUANTITIES {
            let value = names.iter().find_map(|name| {
                r.props.iter().find_map(|p| {
                    let (set, q) = p.0.rsplit_once('.')?;
                    (q == *name && sets.split(';').any(|s| s == set)).then(|| ddc_model::parse_invariant(&p.1))?
                })
            });
            if let Some(v) = value.filter(|v| v.is_finite()) {
                r.nums.push((num, v));
            }
        }
    }
}

/// A filter reads a project parameter by its lowercase name, like an imported property.
fn merge_params(m: &Model, out: &mut [Row]) {
    let mut vals: Vec<(String, String, i64, Sql, bool)> = vec![];
    for d in m.params().unwrap_or_default() {
        for ((kind, id), v) in m.param_values(d.id).unwrap_or_default() {
            let v = match v {
                ddc_model::PVal::Text(s) => Sql::Text(s),
                ddc_model::PVal::Int(n) => Sql::Integer(n),
                ddc_model::PVal::Num(x) => Sql::Real(x),
                ddc_model::PVal::Bool(b) => Sql::Integer(i64::from(b)),
            };
            vals.push((d.spec.name.clone(), kind, id, v, d.spec.per_type));
        }
    }
    if vals.is_empty() {
        return;
    }
    let at: HashMap<(&'static str, i64), usize> = out
        .iter()
        .enumerate()
        .map(|(i, r)| ((key_of(r).table(), r.id()), i))
        .collect();
    let mut by_type: HashMap<(&'static str, i64), Vec<usize>> = HashMap::new();
    if vals.iter().any(|v| v.4) {
        for (table, col, ty) in TYPE_COLS {
            let pairs = sql_rows(m, &format!("SELECT id, {col} FROM {table}"), |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            });
            for (id, t) in pairs {
                if let Some(&i) = at.get(&(table, id)) {
                    by_type.entry((ty, t)).or_default().push(i);
                }
            }
        }
    }
    for (name, kind, id, value, per_type) in vals {
        let Some(text) = sql_text(value) else {
            continue;
        };
        let key = name.to_lowercase();
        if per_type {
            let ty = TYPE_COLS.iter().find(|t| t.2 == kind).map(|t| t.2);
            if let Some(list) = ty.and_then(|t| by_type.get(&(t, id))) {
                for &i in list {
                    out[i].props.push((key.clone(), text.clone()));
                }
            }
        } else if let Some(t) = ELEMENT_TABLES.iter().chain(&MORE_TABLES).find(|t| **t == kind) {
            if let Some(&i) = at.get(&(*t, id)) {
                out[i].props.push((key, text));
            }
        }
    }
}

/// One element's share of a material.
#[derive(Clone, Debug, PartialEq)]
pub struct ElemMaterial {
    pub table: &'static str,
    pub id: i64,
    pub material: String,
    pub volume: f64,
    pub area: f64,
}

impl ElemMaterial {
    /// The material, or the table for an element with none (an unpainted mass): a group key.
    pub fn label(&self) -> String {
        if self.material.trim().is_empty() { self.table.to_string() } else { self.material.clone() }
    }
}

/// Material quantities per element, from the same derived tables as `Model::material_totals`,
/// so a grouped answer adds up to the project total. Wall areas are face areas.
pub fn element_materials(m: &Model) -> Vec<ElemMaterial> {
    let mut out = vec![];
    let sources: [(&'static str, &str); 13] = [
        (
            "wall",
            "SELECT wall, material, volume, plan_area FROM wall_qty",
        ),
        ("slab", "SELECT slab, material, volume, area FROM slab_qty"),
        ("roof", "SELECT roof, material, volume, area FROM roof_qty"),
        (
            "ceiling",
            "SELECT ceiling, material, volume, area FROM ceiling_qty",
        ),
        (
            "col",
            "SELECT e.id, t.material, q.volume, q.surface FROM member_qty q
             JOIN col e ON q.kind='column' AND e.id=q.ref JOIN member_type t ON t.id=e.mtype",
        ),
        (
            "beam",
            "SELECT e.id, t.material, q.volume, q.surface FROM member_qty q
             JOIN beam e ON q.kind='beam' AND e.id=q.ref JOIN member_type t ON t.id=e.mtype",
        ),
        (
            "stair",
            "SELECT e.id, e.material, q.volume, 0.0 FROM stair_qty q JOIN stair e ON e.id=q.stair",
        ),
        (
            "iso_footing",
            "SELECT e.id, q.material, q.volume, q.area FROM struct_qty q JOIN iso_footing e ON q.kind='footing' AND e.id=q.ref",
        ),
        (
            "strip_footing",
            "SELECT e.id, q.material, q.volume, q.area FROM struct_qty q JOIN strip_footing e ON q.kind='strip_footing' AND e.id=q.ref",
        ),
        (
            "raft",
            "SELECT e.id, q.material, q.volume, q.area FROM struct_qty q JOIN raft e ON q.kind='raft' AND e.id=q.ref",
        ),
        (
            "brace",
            "SELECT e.id, q.material, q.volume, q.area FROM struct_qty q JOIN brace e ON q.kind='brace' AND e.id=q.ref",
        ),
        (
            "truss",
            "SELECT e.id, q.material, q.volume, q.area FROM struct_qty q JOIN truss e ON q.kind='truss' AND e.id=q.ref",
        ),
        (
            "beam_system",
            "SELECT e.id, q.material, q.volume, q.area FROM struct_qty q JOIN beam_system e ON q.kind='beam_system' AND e.id=q.ref",
        ),
    ];
    let faces = m.wall_face_areas().unwrap_or_default();
    // a placed family has no layer table: its exact volume (bodies minus cuts) stands for it
    // equal types with equal own values are built once
    let mut split: std::collections::HashMap<(i64, String), Vec<(String, f64)>> = Default::default();
    let own = sql_rows(m, "SELECT id, ctype, vals FROM comp ORDER BY id", |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
    });
    for (id, ctype, vals) in own {
        let Ok(q) = m.component_quantities(id) else { continue };
        let shares = split.entry((ctype, vals)).or_insert_with(|| {
            let built = m.component_built(id, ddc_geom::component::Lod::Medium);
            built.map(|(_, _, b)| b.volume_by_material()).unwrap_or_default()
        });
        let all: f64 = shares.iter().map(|s| s.1).sum();
        if all <= 0.0 {
            out.push(ElemMaterial { table: "comp", id, material: "component".to_string(), volume: q.volume, area: 0.0 });
            continue;
        }
        out.extend(shares.iter().map(|(name, v)| ElemMaterial {
            table: "comp",
            id,
            material: if name.trim().is_empty() { "component".to_string() } else { name.clone() },
            volume: q.volume * v / all,
            area: 0.0,
        }));
    }
    for (table, sql) in sources {
        out.extend(sql_rows(m, sql, |r| {
            Ok(ElemMaterial {
                table,
                id: r.get(0)?,
                material: r.get(1)?,
                volume: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                area: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
            })
        }));
    }
    // solids and freeform shells carry their own material and measured body
    out.extend(sql_rows(
        m,
        "SELECT e.id, e.material, q.volume, q.area FROM solid e JOIN solid_qty q ON q.solid=e.id
         WHERE e.void=0 AND e.material<>''",
        |r| {
            Ok(ElemMaterial {
                table: "solid",
                id: r.get(0)?,
                material: r.get(1)?,
                volume: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                area: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
            })
        },
    ));
    for (id, s) in m.freeforms(None).unwrap_or_default() {
        if let (false, Ok(q)) = (s.material.is_empty(), m.freeform_quantities(id)) {
            out.push(ElemMaterial { table: "freeform", id, material: s.material, volume: q.volume, area: q.area });
        }
    }
    // a wall's area is its face (length times height, openings out), as in the summary and the
    // elements table; the layer footprint stays in `wall_qty`
    for q in out.iter_mut().filter(|q| q.table == "wall") {
        q.area = faces.get(&q.id).map_or(0.0, |f| f.net);
    }
    // a solid form is measured from its body; its material is its painted one, none otherwise
    for q in m.mass_measures().unwrap_or_default() {
        out.push(ElemMaterial { table: "mass", id: q.mass, material: q.material.unwrap_or_default(), volume: q.volume, area: q.surface });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        Editor::new_in_memory().unwrap()
    }

    #[test]
    fn extra_categories_appear_and_the_palette_rows_stay() {
        let mut ed = editor();
        let l = ed.level;
        let t = ed.types[0].id;
        ed.model
            .add_walls(&[ddc_model::WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            }])
            .unwrap();
        let shape = ddc_model::MemberShape::parse("rect 0.3 0.3").unwrap();
        let mt = ed.model.add_member_type("C1", &shape, "concrete").unwrap();
        ed.model
            .add_columns(&[ddc_model::ColumnSpec {
                level: l,
                top_level: None,
                member_type: mt,
                structural: true,
                at: (1.0, 1.0),
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            }])
            .unwrap();
        ed.revision += 1;
        let r = rows(&ed);
        assert!(r.iter().any(|x| x.cat == "wall"));
        let col = r.iter().find(|x| x.cat == "column").expect("column row");
        assert_eq!(col.ty, "C1");
        assert_eq!(key_of(col).table(), "col");
    }

    #[test]
    fn struct_raft_concrete_is_in_the_material_summary() {
        let mut ed = editor();
        let l = ed.level;
        let id = ed
            .model
            .add_raft(&ddc_model::RaftSpec {
                level: l,
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)],
                thickness: 0.5,
                edge_width: 0.0,
                edge_depth: 0.0,
                top_offset: 0.0,
                material: "Concrete".into(),
            })
            .unwrap();
        let got: f64 = element_materials(&ed.model)
            .iter()
            .filter(|q| q.table == "raft" && q.id == id && q.material == "Concrete")
            .map(|q| q.volume)
            .sum();
        assert!((got - 40.0).abs() < 1e-6, "{got}");
    }

    #[test]
    fn project_parameters_become_props() {
        let mut ed = editor();
        let l = ed.level;
        let t = ed.types[0].id;
        let w = ed
            .model
            .add_walls(&[ddc_model::WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            }])
            .unwrap()[0];
        ed.model
            .add_params(&[ddc_model::ParamSpec {
                name: "Fire".into(),
                ptype: ddc_model::ParamType::Text,
                per_type: false,
                unit: String::new(),
                group: String::new(),
                guid: None,
                categories: vec!["wall".into()],
            }])
            .unwrap();
        ed.model
            .apply_edits(&[ddc_model::Edit::ParamValue {
                param: "Fire".into(),
                kind: "wall".into(),
                id: w,
                value: Some(ddc_model::PVal::Text("EI30".into())),
            }])
            .unwrap();
        ed.revision += 1;
        let r = rows(&ed);
        let x = r.iter().find(|x| x.cat == "wall").unwrap();
        assert!(
            x.props.contains(&("fire".to_string(), "EI30".to_string())),
            "{:?}",
            x.props
        );
    }

    #[test]
    fn solids_are_rows_the_assistant_reads() {
        use ddc_geom::arc::BulgeRing;
        use ddc_geom::math::v2;
        use ddc_model::{SolidForm, SolidFrame, SolidSpec};
        let mut ed = editor();
        let ring = BulgeRing {
            pts: vec![v2(0.0, 0.0), v2(2.0, 0.0), v2(2.0, 1.0), v2(0.0, 1.0)],
            bulges: vec![0.0; 4],
        };
        let spec = |void: bool| SolidSpec {
            level: ed.level,
            name: "pier".into(),
            void,
            material: "Puddled iron".into(),
            frame: SolidFrame::default(),
            form: SolidForm::Blend { bottom: ring.clone(), top: ring.clone(), height: 3.0 },
            ifc: None,
        };
        let id = ed.model.add_solid(&spec(false)).unwrap();
        ed.model.add_solid(&spec(true)).unwrap();
        ed.revision += 1;
        let r = rows(&ed);
        let solids: Vec<_> = r.iter().filter(|x| x.cat == "solid").collect();
        assert_eq!(solids.len(), 1, "one solid, the void cuts and is no element");
        let s = solids[0];
        assert_eq!((s.id(), s.ty.as_str(), s.name.as_str()), (id, "Puddled iron", "pier"));
        let v = s.nums.iter().find(|n| n.0 == "volume").map(|n| n.1);
        assert!(v.is_some_and(|v| (v - 6.0).abs() < 1e-6), "{:?}", s.nums);
        assert_eq!(key_of(s).table(), "solid");
        assert_eq!(crate::query::cat_word("тела"), Some("solid"));
        assert_eq!(crate::query::cat_word("masses"), Some("mass"));
    }

    #[test]
    fn every_ai_category_maps_to_a_selection_and_back() {
        for cat in [
            "wall", "curtain", "floor", "room", "mep", "comp", "column", "beam", "ceiling",
            "imported", "solid", "mass",
        ] {
            let k = Key { cat, id: 7 };
            let s = sel_of(k).unwrap();
            assert_eq!(key_of_sel(s, |_| "door"), Some(k));
        }
        assert_eq!(
            key_of_sel(Sel::Opening(3), |_| "window"),
            Some(Key {
                cat: "window",
                id: 3
            })
        );
    }
}
