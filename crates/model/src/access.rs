// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which kinds of elements programs that write by themselves (the assistant, outside agents,
//! scripts of the command line) may change. The choice is kept in the project; without one
//! everything is allowed and nothing is read. While a write is watched, triggers of this
//! connection note each row before its first change, and only those rows are compared after it:
//! whichever tool wrote them, and also when they are only a consequence (a wall deleted with a
//! forbidden door in it). A row that merely follows its wall is no change ([`Look::follows`]).
//! A person's own edit does not come here.

use crate::annot::{DimRef, TagHost};
use crate::discipline::Role;
use crate::{Error, Model};
use ddc_geom::component::{Category, Family};
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OptionalExtension};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hasher;

/// Project setting: codes of the forbidden kinds, comma separated.
pub const KEY: &str = "access.locked";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Walls,
    Openings,
    Floors,
    Stairs,
    Structure,
    Services,
    Components,
    Rooms,
    Forms,
    Levels,
    Terrain,
    Drawings,
}

impl Kind {
    pub const ALL: [Kind; 12] = [
        Kind::Walls,
        Kind::Openings,
        Kind::Floors,
        Kind::Stairs,
        Kind::Structure,
        Kind::Services,
        Kind::Components,
        Kind::Rooms,
        Kind::Forms,
        Kind::Levels,
        Kind::Terrain,
        Kind::Drawings,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Kind::Walls => "walls",
            Kind::Openings => "doors_windows",
            Kind::Floors => "floors_roofs",
            Kind::Stairs => "stairs_railings",
            Kind::Structure => "structure",
            Kind::Services => "services",
            Kind::Components => "components",
            Kind::Rooms => "rooms",
            Kind::Forms => "solids",
            Kind::Levels => "levels_grids",
            Kind::Terrain => "terrain",
            Kind::Drawings => "sheets_annotations",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.code() == s)
    }
}

/// Tables whose rows are of one kind whatever they hold.
const FIXED: &[(&str, Kind)] = &[
    ("wall", Kind::Walls),
    ("wall_type", Kind::Walls),
    ("wall_type_archive", Kind::Walls),
    ("wall_spline", Kind::Walls),
    ("curtain_wall", Kind::Walls),
    ("panel_system", Kind::Walls),
    ("opening", Kind::Openings),
    ("slab", Kind::Floors),
    ("slab_type", Kind::Floors),
    ("ceiling", Kind::Floors),
    ("roof", Kind::Floors),
    ("roof_taper", Kind::Floors),
    ("shaft", Kind::Floors),
    ("sweep", Kind::Floors),
    ("sweep_profile", Kind::Floors),
    ("stair", Kind::Stairs),
    ("ramp", Kind::Stairs),
    ("railing", Kind::Stairs),
    ("col", Kind::Structure),
    ("beam", Kind::Structure),
    ("brace", Kind::Structure),
    ("truss", Kind::Structure),
    ("beam_system", Kind::Structure),
    ("member_type", Kind::Structure),
    ("iso_footing", Kind::Structure),
    ("strip_footing", Kind::Structure),
    ("raft", Kind::Structure),
    ("steel_conn", Kind::Structure),
    ("gridshell", Kind::Structure),
    ("rebar_set", Kind::Structure),
    ("rebar_cover", Kind::Structure),
    ("rebar_type", Kind::Structure),
    ("analytical_adj", Kind::Structure),
    ("an_override", Kind::Structure),
    ("load_case", Kind::Structure),
    ("load", Kind::Structure),
    ("load_combo", Kind::Structure),
    ("mep_system", Kind::Services),
    ("mep_run", Kind::Services),
    ("elec_circuit", Kind::Services),
    ("room", Kind::Rooms),
    ("room_sep", Kind::Rooms),
    ("zone", Kind::Rooms),
    ("freeform", Kind::Forms),
    ("mass", Kind::Forms),
    ("level", Kind::Levels),
    ("grid", Kind::Levels),
    ("ref_plane", Kind::Levels),
    ("toposolid", Kind::Terrain),
    ("site_info", Kind::Terrain),
    ("survey_point", Kind::Terrain),
    ("site_ctx", Kind::Terrain),
    ("view_def", Kind::Drawings),
    ("view_gfx", Kind::Drawings),
    ("view_template", Kind::Drawings),
    ("view_filter", Kind::Drawings),
    ("view_hand", Kind::Drawings),
    ("view_hidden", Kind::Drawings),
    ("view_option", Kind::Drawings),
    ("view_phase", Kind::Drawings),
    ("object_style", Kind::Drawings),
    ("drawq_style", Kind::Drawings),
    ("datum_extent", Kind::Drawings),
    ("dependent_view", Kind::Drawings),
    ("sheet", Kind::Drawings),
    ("viewport", Kind::Drawings),
    ("sheet_schedule", Kind::Drawings),
    ("sheet_set", Kind::Drawings),
    ("dim", Kind::Drawings),
    ("measure", Kind::Drawings),
    ("tag_type", Kind::Drawings),
    ("anno", Kind::Drawings),
    ("anno_text_style", Kind::Drawings),
    ("anno_line_style", Kind::Drawings),
    ("anno_dim_style", Kind::Drawings),
    ("anno_detail_def", Kind::Drawings),
    ("anno_view_scale", Kind::Drawings),
    ("anno_legend", Kind::Drawings),
    ("anno_legend_place", Kind::Drawings),
    ("anno_drafting", Kind::Drawings),
    ("d_layer", Kind::Drawings),
    ("d_ltype", Kind::Drawings),
    ("d_block", Kind::Drawings),
    ("d_line", Kind::Drawings),
    ("d_polyline", Kind::Drawings),
    ("d_arc", Kind::Drawings),
    ("d_text", Kind::Drawings),
    ("d_insert", Kind::Drawings),
];

/// Tables whose rows are of the kind their family, class or category says.
const VARIED: &[&str] = &["comp", "comp_type", "comp_family", "mesh", "solid", "shell_elem"];

/// Rows of an element: (table, owner column, table of the owner).
const PARTS: &[(&str, &str, &str)] = &[
    ("wall_type_layer", "wtype", "wall_type"),
    ("wall_profile", "wall", "wall"),
    ("wall_attach", "wall", "wall"),
    ("wall_attach_level", "wall", "wall"),
    ("wall_spline_piece", "spline", "wall_spline"),
    ("curtain_panel", "cw", "curtain_wall"),
    ("opening_comp", "opening", "opening"),
    ("slab_type_layer", "stype", "slab_type"),
    ("slab_vertex", "slab", "slab"),
    ("slab_shape", "slab", "slab"),
    ("ceiling_vertex", "ceiling", "ceiling"),
    ("roof_vertex", "roof", "roof"),
    ("roof_ext", "roof", "roof"),
    ("skylight", "roof", "roof"),
    ("soffit", "roof", "roof"),
    ("roof_drain", "taper", "roof_taper"),
    ("shaft_vertex", "shaft", "shaft"),
    ("railing_vertex", "railing", "railing"),
    ("railing_host", "railing", "railing"),
    ("raft_vertex", "raft", "raft"),
    ("beam_system_vertex", "sys", "beam_system"),
    ("steel_conn_part", "conn", "steel_conn"),
    ("gridshell_node", "shell", "gridshell"),
    ("gridshell_bar", "shell", "gridshell"),
    ("load_combo_term", "combo", "load_combo"),
    ("elec_circuit_dev", "circuit", "elec_circuit"),
    ("elec_cable", "circuit", "elec_circuit"),
    ("mep_port", "comp", "comp"),
    ("host_cut", "comp", "comp"),
    ("comp_lean", "comp", "comp"),
    ("asm_joint", "a", "comp"),
    ("asm_joint", "b", "comp"),
    ("solid_host", "solid", "solid"),
    ("mass_paint", "mass", "mass"),
    ("mass_bool", "result", "mass"),
    ("zone_room", "zone", "zone"),
    ("topo_point", "topo", "toposolid"),
    ("topo_region", "topo", "toposolid"),
    ("topo_pad", "topo", "toposolid"),
    ("sheet_rev", "sheet", "sheet"),
    ("sheet_set_item", "sheet_set", "sheet_set"),
    ("anno_legend_row", "legend", "anno_legend"),
    ("d_vertex", "polyline", "d_polyline"),
    ("d_attr", "insert_id", "d_insert"),
    ("d_attdef", "block", "d_block"),
];

/// Rows that name their element by table and id: (table, table column, id column).
const KEYED: &[(&str, &str, &str)] = &[
    ("prop", "kind", "ref"),
    ("pparam_val", "kind", "ref"),
    ("elem_phase", "kind", "ref"),
    ("elem_depth", "tbl", "id"),
    ("sketch", "host_kind", "host"),
    ("boundary_link", "host_kind", "host"),
    ("host_opening", "host_kind", "host"),
    ("solid_host", "kind", "ref"),
    ("mass_host", "kind", "ref"),
    ("geom_join", "loser_kind", "loser"),
    ("option_member", "kind", "ref"),
    ("param_lock", "tbl", "id"),
];

/// Tables no kind holds: they are no elements, or are derived from them.
#[cfg(test)]
const FREE: &[&str] = &[
    // the journal, settings, records of the assistant, file bookkeeping
    "op", "meta", "element", "param", "gid_gen", "attachment", "value_source", "value_src",
    "depth_cfg", "calc_settings", "calc_run", "calc_blob",
    // shared definitions; an element that takes a value from one has it in its own rows
    "material", "material_image", "mesh_material", "phase", "pparam", "pparam_cat", "elem_type",
    // family drafts: the loaded family is held
    "fam_doc",
    // groups, options, pins and rules arrange elements: what they move is held itself
    "el_group", "group_inst", "group_member", "group_load_base", "el_pin", "design_option_set",
    "design_option", "merge_peer", "merge_map", "constraint_rule", "gap_rule", "recipe",
    "recipe_part", "solid_comp",
    // import, links, checks, issues, notes on the brief
    "ext_ref", "ext_part", "ifc_foreign", "model_link", "underlay", "clash_item", "scope_intent",
    "scope_on", "scope_fact", "scope_place", "scope_type_uid",
    // caches and figures recomputed from the elements
    "dim_geo", "measure_geo", "measure_ref", "join_cache", "mass_cache", "mesh_proto", "mesh_geo",
    "comp_thumb", "boundary_link_auto", "opening_shape", "host_cut_reveal", "shaft_cut", "solid_cut",
    "solid_base", "struct_issue", "rebar_mark",
];
#[cfg(test)]
const FREE_PREFIX: &[&str] = &["sqlite_", "ai_", "src_", "coord_", "issue"];

/// A class or category name of an imported body as a kind.
fn of_word(name: &str) -> Kind {
    match Role::of_class(name) {
        Role::Service => return Kind::Services,
        Role::Small if !name.to_ascii_lowercase().contains("rebar") && !name.to_ascii_lowercase().contains("reinforc") => {
            return Kind::Components
        }
        _ => {}
    }
    let n = name.to_ascii_lowercase();
    let n = n.strip_prefix("ifc").unwrap_or(&n);
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["door", "window", "opening"]) {
        Kind::Openings
    } else if has(&["beam", "column", "member", "footing", "foundation", "pile", "rebar", "reinforc", "struct", "truss", "brace"])
        || n == "plate"
    {
        Kind::Structure
    } else if has(&["wall"]) {
        Kind::Walls
    } else if has(&["slab", "floor", "roof", "ceiling", "covering"]) {
        Kind::Floors
    } else if has(&["stair", "ramp", "railing"]) {
        Kind::Stairs
    } else if has(&["space", "room"]) {
        Kind::Rooms
    } else if has(&["site", "terrain", "topo"]) {
        Kind::Terrain
    } else {
        Kind::Forms
    }
}

fn of_category(c: Category, service: bool) -> Kind {
    match c {
        Category::Door | Category::Window => Kind::Openings,
        Category::Stairs => Kind::Stairs,
        Category::Structural => Kind::Structure,
        _ if service => Kind::Services,
        _ => Kind::Components,
    }
}

fn of_family(category: &str, def: &str) -> Kind {
    match Family::parse(def) {
        Ok(f) => of_category(f.category, Role::of_family(&f) == Role::Service),
        Err(_) => Category::parse(category)
            .map_or(Kind::Components, |c| of_category(c, Role::of_class(c.ifc().0) == Role::Service)),
    }
}

/// Tables watched whatever is forbidden: what else follows them is judged by them.
const ALWAYS: &[&str] = &["level", "wall", "opening", "grid"];

/// Columns kept apart from the hash of a row: its owner, and what a row that follows may change.
fn keys(table: &str) -> Vec<&'static str> {
    match table {
        "wall" => vec!["ax", "ay", "bx", "by", "bulge", "level"],
        "grid" => vec!["ax", "ay", "bx", "by", "bulge"],
        "opening" => vec!["wall", "along", "width"],
        "comp" => vec!["ctype", "host_wall", "x"],
        "comp_type" => vec!["family"],
        "comp_family" => vec!["category", "def"],
        "mesh" => vec!["category"],
        "solid" => vec!["ifc_class"],
        "shell_elem" => vec!["kind"],
        "level" => vec!["elevation"],
        "dim" => vec!["kind", "refs"],
        "datum_extent" => vec!["kind", "ref"],
        "view_hidden" => vec!["vkind", "ref", "tbl", "elem"],
        "solid_host" => vec!["solid", "kind", "ref"],
        "geom_join" => vec!["loser_kind", "loser", "winner_kind", "winner"],
        "mass_host" => vec!["kind", "ref", "mass"],
        "boundary_link" => vec!["host_kind", "host", "wall"],
        _ => {
            let parts = PARTS.iter().filter(|p| p.0 == table).map(|p| p.1);
            parts.chain(KEYED.iter().filter(|k| k.0 == table).flat_map(|k| [k.1, k.2])).collect()
        }
    }
}

/// Key columns of the watch.
const KEYS: usize = 6;

/// One row: the hash of its other columns and its key columns.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    h: i64,
    k: [Value; KEYS],
}

impl Row {
    /// From seven columns of `r` after `at`; `None`: the row was not there.
    fn read(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Option<Row>> {
        let Some(h) = r.get::<_, Option<i64>>(at)? else { return Ok(None) };
        let k = [r.get(at + 1)?, r.get(at + 2)?, r.get(at + 3)?, r.get(at + 4)?, r.get(at + 5)?, r.get(at + 6)?];
        Ok(Some(Row { h, k }))
    }
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(i) => Some(*i),
        _ => None,
    }
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Real(x) => Some(*x),
        _ => None,
    }
}

fn text(v: &Value) -> &str {
    match v {
        Value::Text(s) => s,
        _ => "",
    }
}

fn put(h: &mut DefaultHasher, v: ValueRef<'_>) {
    match v {
        ValueRef::Null => h.write_u8(0),
        ValueRef::Integer(i) => {
            h.write_u8(1);
            h.write_i64(i);
        }
        ValueRef::Real(x) => {
            h.write_u8(2);
            h.write_u64(x.to_bits());
        }
        ValueRef::Text(b) => {
            h.write_u8(3);
            h.write_usize(b.len());
            h.write(b);
        }
        ValueRef::Blob(b) => {
            h.write_u8(4);
            h.write_usize(b.len());
            h.write(b);
        }
    }
}

/// `ddc_row_sum(…)`: one number for the values of a row.
pub(crate) fn install(db: &Connection) -> Result<(), Error> {
    use rusqlite::functions::FunctionFlags;
    db.create_scalar_function(
        "ddc_row_sum",
        -1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| {
            let mut h = DefaultHasher::new();
            for i in 0..ctx.len() {
                put(&mut h, ctx.get_raw(i));
            }
            Ok(h.finish() as i64)
        },
    )?;
    Ok(())
}

/// A watched table as its triggers know it.
struct Tab {
    cols: Vec<String>,
    /// SQL true for a row that uses a column added since; empty: there is none.
    grown: String,
}

fn cols(db: &Connection, table: &str) -> Result<Vec<(String, String)>, Error> {
    let mut st = db.prepare_cached("SELECT name, coalesce(dflt_value, 'NULL') FROM pragma_table_info(?1, 'main') ORDER BY cid")?;
    let v = st.query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// The columns of a [`Row`] as SQL, each after `at` (`OLD.`, `NEW.` or nothing).
fn image(table: &str, tab: &Tab, at: &str) -> Result<String, Error> {
    let keys = keys(table);
    if let Some(k) = keys.iter().find(|k| !tab.cols.iter().any(|c| c == *k)) {
        return Err(Error::Invalid(format!("{table} has no column {k}")));
    }
    let rest: Vec<String> =
        tab.cols.iter().filter(|c| !keys.contains(&c.as_str())).map(|c| format!("{at}\"{c}\"")).collect();
    let sum = format!("ddc_row_sum({})", rest.join(","));
    let mut s = match tab.grown.as_str() {
        "" => sum,
        g => format!("CASE WHEN {g} THEN ~{sum} ELSE {sum} END"),
    };
    for i in 0..KEYS {
        s += &keys.get(i).map_or(",NULL".into(), |k| format!(",{at}\"{k}\""));
    }
    Ok(s)
}

/// The tables the rows of the `locked` kinds can stand in.
fn wanted(locked: &[Kind]) -> Vec<&'static str> {
    let free = |t: &str| FIXED.iter().any(|f| f.0 == t && !locked.contains(&f.1));
    let mut v: Vec<&'static str> = ALWAYS.to_vec();
    v.extend(FIXED.iter().filter(|f| locked.contains(&f.1)).map(|f| f.0));
    v.extend(VARIED);
    v.extend(PARTS.iter().filter(|p| !free(p.2)).map(|p| p.0));
    v.extend(KEYED.iter().map(|k| k.0));
    let mut seen = HashSet::new();
    v.retain(|t| seen.insert(*t));
    v
}

fn schema_version(db: &Connection) -> Result<i64, Error> {
    Ok(db.query_row("PRAGMA main.schema_version", [], |r| r.get(0))?)
}

/// The triggers of one table. They write only while a write is watched.
fn triggers(db: &Connection, table: &str, tab: &Tab) -> Result<String, Error> {
    const ON: &str = "WHEN EXISTS(SELECT 1 FROM ddc_watch_on) BEGIN INSERT INTO ddc_watch(tbl,rid,h,k1,k2,k3,k4,k5,k6)";
    let old = image(table, tab, "OLD.")?;
    // INSERT OR REPLACE deletes the row it collides with without a DELETE trigger
    let mut same = String::from("rowid=NEW.rowid");
    let uniq: Vec<String> = db
        .prepare_cached("SELECT name FROM pragma_index_list(?1, 'main') WHERE \"unique\"=1 AND partial=0")?
        .query_map([table], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for u in uniq {
        let of: Vec<Option<String>> = db
            .prepare_cached("SELECT name FROM pragma_index_info(?1, 'main')")?
            .query_map([u], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if let Some(of) = of.into_iter().collect::<Option<Vec<String>>>().filter(|v| !v.is_empty()) {
            let eq: Vec<String> = of.iter().map(|c| format!("\"{c}\"=NEW.\"{c}\"")).collect();
            same += &format!(" OR ({})", eq.join(" AND "));
        }
    }
    let now = image(table, tab, "")?;
    Ok(format!(
        "CREATE TEMP TRIGGER ddc_w_u_{table} BEFORE UPDATE ON main.\"{table}\" {ON} VALUES('{table}',OLD.rowid,{old}); END;\
         CREATE TEMP TRIGGER ddc_w_d_{table} BEFORE DELETE ON main.\"{table}\" {ON} VALUES('{table}',OLD.rowid,{old}); END;\
         CREATE TEMP TRIGGER ddc_w_r_{table} BEFORE INSERT ON main.\"{table}\" {ON} \
         SELECT '{table}',rowid,{now} FROM main.\"{table}\" WHERE {same}; END;\
         CREATE TEMP TRIGGER ddc_w_i_{table} AFTER INSERT ON main.\"{table}\" {ON} \
         VALUES('{table}',NEW.rowid,NULL,NULL,NULL,NULL,NULL,NULL,NULL); END;"
    ))
}

/// Makes the triggers for `locked` unless they stand; returns the number of this making.
fn watch(db: &Connection, locked: &[Kind]) -> Result<i64, Error> {
    db.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS ddc_watch(seq INTEGER PRIMARY KEY, tbl TEXT NOT NULL, rid INTEGER NOT NULL, \
         h INTEGER, k1, k2, k3, k4, k5, k6);\
         CREATE TEMP TABLE IF NOT EXISTS ddc_watch_on(id INTEGER PRIMARY KEY);\
         CREATE TEMP TABLE IF NOT EXISTS ddc_watch_tab(tbl TEXT NOT NULL, col TEXT NOT NULL);\
         CREATE TEMP TABLE IF NOT EXISTS ddc_watch_state(gen INTEGER NOT NULL, sig TEXT NOT NULL, schema INTEGER NOT NULL);",
    )?;
    let codes: Vec<&str> = locked.iter().map(|k| k.code()).collect();
    let schema = schema_version(db)?;
    let sig = format!("{schema}|{}", codes.join(","));
    let was: Option<(i64, String)> =
        db.query_row("SELECT gen, sig FROM ddc_watch_state", [], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let last = match was {
        Some((gen, s)) if s == sig => return Ok(gen),
        Some((gen, _)) => gen,
        None => 0,
    };
    let old: Vec<String> = db
        .prepare("SELECT name FROM temp.sqlite_master WHERE type='trigger' AND name GLOB 'ddc_w_*'")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut sql: String = old.iter().map(|t| format!("DROP TRIGGER temp.\"{t}\";")).collect();
    sql += "DELETE FROM ddc_watch_tab;DELETE FROM ddc_watch_state;";
    for t in wanted(locked) {
        let tab = Tab { cols: cols(db, t)?.into_iter().map(|c| c.0).collect(), grown: String::new() };
        if tab.cols.is_empty() {
            continue;
        }
        sql += &triggers(db, t, &tab)?;
        for c in &tab.cols {
            sql += &format!("INSERT INTO ddc_watch_tab VALUES('{t}','{c}');");
        }
    }
    let gen = last + 1;
    sql += &format!("INSERT INTO ddc_watch_state VALUES({gen},'{sig}',{schema});");
    // all or nothing: half the triggers would let a change through
    db.execute_batch("SAVEPOINT ddc_watch_make")?;
    if let Err(e) = db.execute_batch(&sql) {
        let _ = db.execute_batch("ROLLBACK TO ddc_watch_make; RELEASE ddc_watch_make");
        return Err(e.into());
    }
    db.execute_batch("RELEASE ddc_watch_make")?;
    Ok(gen)
}

#[cfg(test)]
thread_local! {
    /// Queries for single rows and tables made by the comparison on this thread.
    static ASKED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[inline]
fn asked() {
    #[cfg(test)]
    ASKED.with(|c| c.set(c.get() + 1));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Side {
    Was,
    Now,
}

/// Table and id of an element.
type El = (&'static str, i64);
type RowId = (&'static str, i64);

/// The rows of a forbidden element that the write touched, on both sides of it.
struct Touched {
    kind: Kind,
    was: Vec<String>,
    now: Vec<String>,
}

/// The touched rows of one write and what they lead to, each read once.
struct Look<'a> {
    db: &'a Connection,
    locked: &'a [Kind],
    tabs: HashMap<&'static str, Tab>,
    first: HashMap<RowId, Option<Row>>,
    order: Vec<RowId>,
    rows: HashMap<RowId, Option<Row>>,
    kinds: HashMap<(Side, RowId), Option<Kind>>,
}

impl Look<'_> {
    fn now(&mut self, t: &'static str, id: i64) -> Result<Option<Row>, Error> {
        if let Some(r) = self.rows.get(&(t, id)) {
            return Ok(r.clone());
        }
        // every table asked for here is watched when it exists
        let Some(tab) = self.tabs.get(t) else { return Ok(None) };
        let sql = format!("SELECT {} FROM main.\"{t}\" WHERE rowid=?1", image(t, tab, "")?);
        asked();
        let r = self.db.prepare_cached(&sql)?.query_row([id], |r| Row::read(r, 0)).optional()?.flatten();
        self.rows.insert((t, id), r.clone());
        Ok(r)
    }

    fn row(&mut self, side: Side, t: &'static str, id: i64) -> Result<Option<Row>, Error> {
        match (side, self.first.get(&(t, id))) {
            (Side::Was, Some(r)) => Ok(r.clone()),
            _ => self.now(t, id),
        }
    }

    /// The kind of the element `id` of `table`; `None`: no kind holds it, or it is not there.
    fn kind(&mut self, side: Side, table: &str, id: i64) -> Result<Option<(&'static str, Kind)>, Error> {
        if let Some((t, k)) = FIXED.iter().find(|f| f.0 == table) {
            return Ok(Some((*t, *k)));
        }
        let Some(t) = VARIED.iter().copied().find(|t| *t == table) else { return Ok(None) };
        if let Some(k) = self.kinds.get(&(side, (t, id))) {
            return Ok(k.map(|k| (t, k)));
        }
        let k = match self.row(side, t, id)? {
            None => None,
            Some(r) => Some(match t {
                "comp" => self.above(side, "comp_type", &r.k[0])?,
                "comp_type" => self.above(side, "comp_family", &r.k[0])?,
                "comp_family" => of_family(text(&r.k[0]), text(&r.k[1])),
                _ => of_word(text(&r.k[0])),
            }),
        };
        self.kinds.insert((side, (t, id)), k);
        Ok(k.map(|k| (t, k)))
    }

    fn above(&mut self, side: Side, t: &str, id: &Value) -> Result<Kind, Error> {
        let k = match int(id) {
            Some(id) => self.kind(side, t, id)?,
            None => None,
        };
        Ok(k.map_or(Kind::Components, |k| k.1))
    }

    /// The elements a row belongs to.
    fn owners(&self, t: &'static str, rid: i64, row: &Row) -> Vec<(String, i64)> {
        let mut v = vec![];
        if FIXED.iter().any(|f| f.0 == t) || VARIED.contains(&t) {
            // a table without ids counts as one element
            let own = self.tabs.get(t).is_some_and(|x| x.cols.iter().any(|c| c == "id"));
            v.push((t.to_string(), if own { rid } else { 0 }));
        }
        let keys = keys(t);
        let key = |c: &str| keys.iter().position(|k| *k == c).map(|i| &row.k[i]);
        for (_, col, of) in PARTS.iter().filter(|p| p.0 == t) {
            v.extend(key(col).and_then(int).map(|id| (of.to_string(), id)));
        }
        for (_, word, col) in KEYED.iter().filter(|k| k.0 == t) {
            if let (Some(w), Some(id)) = (key(word), key(col).and_then(int)) {
                v.push((text(w).to_string(), id));
            }
        }
        v
    }

    /// An element that went. A table no kind names is not judged.
    fn gone(&self, table: &str, id: i64) -> Result<bool, Error> {
        let named = FIXED
            .iter()
            .map(|f| f.0)
            .chain(VARIED.iter().copied())
            .chain(crate::view_gfx::GFX_CATEGORIES.iter().map(|c| c.1))
            .chain(crate::phases::TRACKED)
            .find(|t| *t == table);
        let Some(t) = named else { return Ok(false) };
        asked();
        Ok(!self.db.prepare_cached(&format!("SELECT 1 FROM main.\"{t}\" WHERE id=?1"))?.exists([id])?)
    }

    /// Whether the write made the element (of a table in [`ALWAYS`]).
    fn born(&self, t: &str, id: i64) -> bool {
        ALWAYS.iter().any(|a| *a == t && matches!(self.first.get(&(*a, id)), Some(None)))
    }

    /// The points on the plan where `[along, along + width]` of a wall begins and ends.
    fn place(&mut self, side: Side, wall: &Value, along: &Value, width: f64) -> Result<Option<[(f64, f64); 2]>, Error> {
        let (Some(wall), Some(s)) = (int(wall), num(along)) else { return Ok(None) };
        let Some(w) = self.row(side, "wall", wall)? else { return Ok(None) };
        let n: Vec<f64> = w.k[..5].iter().filter_map(num).collect();
        let [ax, ay, bx, by, bulge] = n[..] else { return Ok(None) };
        if bulge == 0.0 {
            let l = (bx - ax).hypot(by - ay);
            let at = |s: f64| (ax + (bx - ax) * s / l, ay + (by - ay) * s / l);
            return Ok((l > 0.0).then(|| [at(s), at(s + width)]));
        }
        let arc = ddc_geom::arc::ArcAxis::new(ddc_geom::v2(ax, ay), ddc_geom::v2(bx, by), bulge, ddc_geom::Tol::default());
        let at = |a: &ddc_geom::arc::ArcAxis, s: f64| {
            let p = a.point_at(s);
            (p.x, p.y)
        };
        Ok(arc.ok().map(|a| [at(&a, s), at(&a, s + width)]))
    }

    /// The same wall, or on the same level one a split made or one that took over a wall that went.
    fn same_wall(&mut self, was: &Value, now: &Value) -> Result<bool, Error> {
        let (Some(i), Some(j)) = (int(was), int(now)) else { return Ok(false) };
        if i == j {
            return Ok(true);
        }
        if !self.born("wall", j) && !self.gone("wall", i)? {
            return Ok(false);
        }
        let (a, b) = (self.row(Side::Was, "wall", i)?, self.row(Side::Now, "wall", j)?);
        Ok(matches!((a, b), (Some(a), Some(b)) if a.k[5] == b.k[5]))
    }

    /// Whether `j` is what a split of `i` cut off, or what `i` was merged into.
    fn successor(&mut self, t: &'static str, i: i64, j: i64) -> Result<bool, Error> {
        let (born, gone) = (self.born(t, j), self.gone(t, i)?);
        if t == "opening" {
            let (Some(a), Some(b)) = (self.row(Side::Was, t, i)?, self.row(Side::Now, t, j)?) else { return Ok(false) };
            return Ok(born && gone && a.k[2] == b.k[2] && self.stays([&a.k[0], &a.k[1]], [&b.k[0], &b.k[1]], num(&a.k[2]).unwrap_or(0.0))?);
        }
        let (Some(a), Some(b)) = (self.row(Side::Was, t, i)?, self.row(Side::Now, t, j)?) else { return Ok(false) };
        Ok(a.k[5] == b.k[5] && (born && lies_on(&b, &a) || gone && lies_on(&a, &b)))
    }

    fn stays(&mut self, was: [&Value; 2], now: [&Value; 2], width: f64) -> Result<bool, Error> {
        if !self.same_wall(was[0], now[0])? {
            return Ok(false);
        }
        let a = self.place(Side::Was, was[0], was[1], width)?;
        let b = self.place(Side::Now, now[0], now[1], width)?;
        let (Some([a0, a1]), Some([b0, b1])) = (a, b) else { return Ok(false) };
        let near = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1) < 1e-6;
        Ok(near(a0, b0) && near(a1, b1) || near(a0, b1) && near(a1, b0))
    }

    /// The same dimension on what a split or a merge of its element left.
    fn same_refs(&mut self, was: &str, now: &str) -> Result<bool, Error> {
        let (Ok(a), Ok(b)) = (crate::modify::parse_refs(was), crate::modify::parse_refs(now)) else {
            return Ok(false);
        };
        if a.len() != b.len() {
            return Ok(false);
        }
        for (mut x, mut y) in a.into_iter().zip(b) {
            for ((t, i), (u, j)) in named(&mut x).into_iter().zip(named(&mut y)) {
                if t == u && *i != *j && self.successor(t, *i, *j)? {
                    *i = *j;
                }
            }
            if x != y {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the row only follows an element that was changed: an opening or a component that
    /// keeps its place on the plan while its wall gets another start, a tag that goes with its
    /// element, a link whose other end went.
    fn follows(&mut self, t: &'static str, was: Option<&Row>, now: Option<&Row>) -> Result<bool, Error> {
        match (t, was, now) {
            ("opening", Some(a), Some(b)) if a.h == b.h && a.k[2] == b.k[2] => {
                self.stays([&a.k[0], &a.k[1]], [&b.k[0], &b.k[1]], num(&a.k[2]).unwrap_or(0.0))
            }
            ("comp", Some(a), Some(b)) if a.h == b.h && a.k[0] == b.k[0] => {
                self.stays([&a.k[1], &a.k[2]], [&b.k[1], &b.k[2]], 0.0)
            }
            ("dim", Some(a), Some(b)) if a.h == b.h && a.k[0] == b.k[0] => self.same_refs(text(&a.k[1]), text(&b.k[1])),
            ("dim", Some(a), None) if text(&a.k[0]) == "tag" => match TagHost::parse(text(&a.k[1])) {
                Some(h) => self.gone(h.table(), h.id()),
                None => Ok(false),
            },
            ("boundary_link", a, b) => {
                let wall = |r: Option<&Row>| r.and_then(|r| int(&r.k[2])).is_some_and(|w| self.first.contains_key(&("wall", w)));
                Ok(wall(a) || wall(b))
            }
            (_, Some(a), None) => {
                let ends = match t {
                    "geom_join" => vec![(text(&a.k[2]), &a.k[3])],
                    "mass_host" => vec![("mass", &a.k[2])],
                    "datum_extent" => vec![(text(&a.k[0]), &a.k[1])],
                    "view_hidden" => {
                        let of = text(&a.k[2]);
                        let of = if of.starts_with("panel.") { "curtain_wall" } else { of };
                        vec![(text(&a.k[0]), &a.k[1]), (of, &a.k[3])]
                    }
                    "solid_host" => vec![("solid", &a.k[0]), (text(&a.k[1]), &a.k[2])],
                    "asm_joint" => vec![("comp", &a.k[0]), ("comp", &a.k[1])],
                    _ => return Ok(false),
                };
                for (of, id) in ends {
                    if let Some(id) = int(id) {
                        if self.gone(of, id)? {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// The forbidden elements whose rows differ.
    fn touched(&mut self) -> Result<BTreeMap<El, Touched>, Error> {
        let mut out: BTreeMap<El, Touched> = BTreeMap::new();
        for (t, rid) in std::mem::take(&mut self.order) {
            let was = self.first.get(&(t, rid)).cloned().flatten();
            let now = self.now(t, rid)?;
            if was == now {
                continue;
            }
            // judged last: most rows are of no forbidden kind
            let mut follows = None;
            for (side, row) in [(Side::Was, &was), (Side::Now, &now)] {
                let Some(row) = row else { continue };
                for (of, id) in self.owners(t, rid, row) {
                    let Some((of, kind)) = self.kind(side, &of, id)?.filter(|k| self.locked.contains(&k.1)) else {
                        continue;
                    };
                    let f = match follows {
                        Some(f) => f,
                        None => self.follows(t, was.as_ref(), now.as_ref())?,
                    };
                    follows = Some(f);
                    if f {
                        continue;
                    }
                    let e = out.entry((of, id)).or_insert(Touched { kind, was: vec![], now: vec![] });
                    // without the row number: rows written again as they were are no change
                    let line = format!("{t}|{}|{:?}", row.h, row.k);
                    match side {
                        Side::Was => e.was.push(line),
                        Side::Now => e.now.push(line),
                    }
                }
            }
        }
        out.retain(|_, e| {
            e.was.sort_unstable();
            e.now.sort_unstable();
            e.was != e.now
        });
        Ok(out)
    }

    /// A forbidden element that stands on `level`: it goes up and down with it.
    fn on_level(&mut self, level: i64) -> Result<Option<(El, Kind)>, Error> {
        let held = |t: &str| FIXED.iter().find(|f| f.0 == t && f.1 != Kind::Drawings && self.locked.contains(&f.1));
        let mut ask: Vec<(&'static str, &'static str, Option<El>, Option<Kind>)> = vec![];
        ask.extend(FIXED.iter().filter_map(|f| held(f.0)).map(|f| (f.0, "id", None, Some(f.1))));
        ask.extend(PARTS.iter().filter_map(|p| held(p.2).map(|f| (p.0, p.1, Some((f.0, 0)), Some(f.1)))));
        ask.extend(VARIED.iter().map(|t| (*t, "id", None, None)));
        for (t, id, of, kind) in ask {
            let Some(tab) = self.tabs.get(t) else { continue };
            let on: Vec<String> = ["level", "top_level", "base_level"]
                .iter()
                .filter(|c| tab.cols.iter().any(|x| x == *c))
                .map(|c| format!("\"{c}\"=?1"))
                .collect();
            if on.is_empty() || !tab.cols.iter().any(|c| c == id) {
                continue;
            }
            let one = if kind.is_some() { " LIMIT 1" } else { "" };
            asked();
            let ids: Vec<i64> = self
                .db
                .prepare(&format!("SELECT \"{id}\" FROM main.\"{t}\" WHERE {}{one}", on.join(" OR ")))?
                .query_map([level], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for id in ids {
                let k = match kind {
                    Some(k) => Some(k),
                    None => self.kind(Side::Now, t, id)?.map(|k| k.1).filter(|k| self.locked.contains(k)),
                };
                if let Some(k) = k {
                    return Ok(Some(((of.map_or(t, |o| o.0), id), k)));
                }
            }
        }
        Ok(None)
    }

    /// The first element the write should have left: (element, kind, whether it is new).
    fn hit(&mut self) -> Result<Option<(El, Kind, bool)>, Error> {
        let levels: Vec<i64> = self.order.iter().filter(|r| r.0 == "level").map(|r| r.1).collect();
        let out = self.touched()?;
        let new = |e: &El| matches!(self.first.get(e), Some(None));
        if let Some((e, x)) = out.iter().find(|(e, _)| !new(*e)) {
            return Ok(Some((*e, x.kind, false)));
        }
        for l in levels {
            let (was, now) = (self.row(Side::Was, "level", l)?, self.now("level", l)?);
            if let (Some(a), Some(b)) = (was, now) {
                if a.k[0] != b.k[0] {
                    if let Some((e, k)) = self.on_level(l)? {
                        return Ok(Some((e, k, false)));
                    }
                }
            }
        }
        Ok(out.iter().next().map(|(e, x)| (*e, x.kind, true)))
    }
}

/// Whether both ends of the axis `part` are on the axis `whole` (rows of walls or grids).
fn lies_on(part: &Row, whole: &Row) -> bool {
    let nums = |r: &Row| -> Vec<f64> { r.k[..5].iter().filter_map(num).collect() };
    let (p, w) = (nums(part), nums(whole));
    let ([px, py, qx, qy, _], [ax, ay, bx, by, bulge]) = (&p[..], &w[..]) else { return false };
    let (a, b) = (ddc_geom::v2(*ax, *ay), ddc_geom::v2(*bx, *by));
    let arc = match *bulge == 0.0 {
        true => None,
        false => match ddc_geom::arc::ArcAxis::new(a, b, *bulge, ddc_geom::Tol::default()) {
            Ok(x) => Some(x),
            Err(_) => return false,
        },
    };
    [(*px, *py), (*qx, *qy)].into_iter().all(|(x, y)| {
        let near = match &arc {
            Some(c) => c.point_at(c.param_of(ddc_geom::v2(x, y)).clamp(0.0, c.length())),
            None => {
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let l = dx * dx + dy * dy;
                let s = if l > 0.0 { (((x - a.x) * dx + (y - a.y) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
                ddc_geom::v2(a.x + dx * s, a.y + dy * s)
            }
        };
        (near.x - x).hypot(near.y - y) < 1e-6
    })
}

/// The elements a dimension point names.
fn named(r: &mut DimRef) -> Vec<(&'static str, &mut i64)> {
    match r {
        DimRef::Point(_) => vec![],
        DimRef::WallEnd { wall, .. }
        | DimRef::AxisEnd { wall, .. }
        | DimRef::AxisLine { wall }
        | DimRef::ArcFace { wall, .. }
        | DimRef::WallLevel { wall, .. } => vec![("wall", wall)],
        DimRef::OpeningEdge { opening, .. } => vec![("opening", opening)],
        DimRef::GridAt { grid, wall, .. } => vec![("grid", grid), ("wall", wall)],
    }
}

/// The kinds a project keeps from the assistant and from agents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    locked: Vec<Kind>,
}

impl Access {
    /// The project's choice. A choice that cannot be read is an error, never "all allowed".
    pub fn of(m: &Model) -> Result<Access, Error> {
        Ok(Access::parse(&m.ai_policy(KEY)?.unwrap_or_default()))
    }

    pub fn parse(text: &str) -> Access {
        Access { locked: Kind::ALL.into_iter().filter(|k| text.split(',').any(|w| w.trim() == k.code())).collect() }
    }

    pub fn allows(&self, k: Kind) -> bool {
        !self.locked.contains(&k)
    }

    pub fn all(&self) -> bool {
        self.locked.is_empty()
    }

    pub fn with(&self, k: Kind, allowed: bool) -> Access {
        Access { locked: Kind::ALL.into_iter().filter(|x| if *x == k { !allowed } else { !self.allows(*x) }).collect() }
    }

    pub fn save(&self, m: &Model) -> Result<(), Error> {
        m.set_ai_policy(KEY, &self.locked.iter().map(|k| k.code()).collect::<Vec<_>>().join(","))
    }

    /// Watches what is written from here to [`Before::end`]; nothing while all is allowed.
    pub fn before(&self, m: &Model) -> Result<Before, Error> {
        let mut b = Before { locked: self.locked.clone(), at: None };
        if !self.all() {
            let db = m.sql();
            let gen = watch(db, &self.locked)?;
            let mark = db.query_row("SELECT coalesce(max(seq),0) FROM ddc_watch", [], |r| r.get(0))?;
            db.execute("INSERT INTO ddc_watch_on DEFAULT VALUES", [])?;
            b.at = Some(At { on: db.last_insert_rowid(), mark, gen });
        }
        Ok(b)
    }

    /// Runs a write inside its journal entry; its error takes the entry back.
    pub fn held<T>(&self, m: &mut Model, write: impl FnOnce(&mut Model) -> Result<T, Error>) -> Result<T, Error> {
        let was = self.before(m)?;
        let out = write(m).and_then(|out| was.allow(m).map(|()| out));
        was.end(m);
        out
    }
}

/// [`Access::before`] of the project's own choice.
pub fn before(m: &Model) -> Result<Before, Error> {
    Access::of(m)?.before(m)
}

#[derive(Clone, Copy, Debug)]
struct At {
    on: i64,
    mark: i64,
    gen: i64,
}

/// A watched write. Every way out of it calls [`Before::end`].
pub struct Before {
    locked: Vec<Kind>,
    at: Option<At>,
}

/// The words after the kind in a refusal; they tell one from other texts.
pub const MARK: &str = "] is a kind the assistant and agents may not change";

impl Before {
    /// Why what was written since is refused: the element, its kind and the setting to change.
    pub fn refusal(&self, m: &Model) -> Result<Option<String>, Error> {
        let Some(at) = self.at else { return Ok(None) };
        let Some(((t, id), kind, new)) = self.look(m.sql(), at)?.hit()? else { return Ok(None) };
        let word = if t == "mep_run" { "mep" } else { t };
        let el = if new { format!("new {word}") } else { format!("{word}:{id}") };
        Ok(Some(format!(
            "not_allowed: {el} [{}{MARK}: the person set this in the assistant settings, page Project, \
             \"What the AI assistant and agents may change\". Do not try another tool: leave this kind \
             as it is, or ask the person to allow it there",
            kind.code()
        )))
    }

    /// [`Self::refusal`] as an error, for a check inside the write's own transaction.
    pub fn allow(&self, m: &Model) -> Result<(), Error> {
        self.refusal(m)?.map_or(Ok(()), |why| Err(Error::Invalid(why)))
    }

    /// Stops watching. After a rollback that took the watch with it there is nothing to stop.
    pub fn end(&self, m: &Model) {
        let Some(at) = self.at else { return };
        let db = m.sql();
        let _ = db.execute("DELETE FROM ddc_watch_on WHERE id>=?1", [at.on]);
        let _ = db.execute("DELETE FROM ddc_watch WHERE NOT EXISTS(SELECT 1 FROM ddc_watch_on)", []);
    }

    fn look<'a>(&'a self, db: &'a Connection, at: At) -> Result<Look<'a>, Error> {
        // another model, or triggers made anew in between: nothing can be said, so nothing passes
        let (gen, on, schema): (i64, bool, i64) = db.query_row(
            "SELECT gen, EXISTS(SELECT 1 FROM ddc_watch_on WHERE id=?1), schema FROM ddc_watch_state",
            [at.on],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if gen != at.gen || !on {
            return Err(Error::Invalid("the write was not watched to its end".into()));
        }
        let names: HashMap<&'static str, &'static str> = wanted(&self.locked).into_iter().map(|t| (t, t)).collect();
        let mut tabs: HashMap<&'static str, Tab> = HashMap::new();
        for r in db
            .prepare_cached("SELECT tbl, col FROM ddc_watch_tab ORDER BY rowid")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (t, c) = r?;
            if let Some(t) = names.get(t.as_str()) {
                tabs.entry(*t).or_insert(Tab { cols: vec![], grown: String::new() }).cols.push(c);
            }
        }
        let mut x = Look {
            db,
            locked: &self.locked,
            tabs,
            first: HashMap::new(),
            order: vec![],
            rows: HashMap::new(),
            kinds: HashMap::new(),
        };
        let mut st = db.prepare_cached("SELECT tbl, rid, h, k1, k2, k3, k4, k5, k6 FROM ddc_watch WHERE seq>?1 ORDER BY seq")?;
        for r in st.query_map([at.mark], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, Row::read(r, 2)?)))? {
            let (t, rid, row) = r?;
            let Some(t) = names.get(t.as_str()) else { continue };
            if let std::collections::hash_map::Entry::Vacant(e) = x.first.entry((*t, rid)) {
                e.insert(row);
                x.order.push((*t, rid));
            }
        }
        if schema_version(db)? != schema {
            x.grow(names.keys().copied())?;
        }
        Ok(x)
    }
}

impl Look<'_> {
    /// Tables and columns the write itself added: some are made only when they are first needed.
    fn grow(&mut self, names: impl Iterator<Item = &'static str>) -> Result<(), Error> {
        for t in names {
            let now = cols(self.db, t)?;
            if now.is_empty() {
                continue;
            }
            let Some(tab) = self.tabs.get_mut(t) else {
                self.tabs.insert(t, Tab { cols: now.into_iter().map(|c| c.0).collect(), grown: String::new() });
                let ids: Vec<i64> = self
                    .db
                    .prepare(&format!("SELECT rowid FROM main.\"{t}\""))?
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<_, _>>()?;
                for id in ids {
                    self.first.insert((t, id), None);
                    self.order.push((t, id));
                }
                continue;
            };
            let used: Vec<String> = now
                .iter()
                .filter(|c| !tab.cols.contains(&c.0))
                .map(|(c, d)| format!("\"{c}\" IS NOT ({d})"))
                .collect();
            tab.grown = used.join(" OR ");
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
