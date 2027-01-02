// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Editing system types: slab layers, bar sections, route sizes, type duplication.
//! Each edit is one journal operation (one undo); undo restores the row snapshots.

use ddc_geom::member::Shape;
use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, LayerSpec, Model};

/// System type table for [`Model::duplicate_type`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeTable {
    Wall,
    Slab,
    Member,
}

/// A route size change for [`Model::set_mep_sizes`].
#[derive(Clone, Debug, PartialEq)]
pub struct MepResize {
    pub domain: String,
    pub shape: String,
    pub w: f64,
    pub h: f64,
    pub nw: f64,
    pub nh: f64,
}

/// Copies the per-type user parameter values and property rows of type `from` to `to`
/// (`kind` = type table name: wall_type / slab_type / member_type). Runs inside the caller's
/// operation; undo is the caller's (see [`copy_type_data_inv`] or a batch watermark).
pub fn copy_type_data(
    db: &rusqlite::Connection,
    kind: &str,
    from: i64,
    to: i64,
) -> Result<(), Error> {
    db.execute(
        "INSERT OR REPLACE INTO pparam_val(param, kind, ref, value) \
         SELECT param, kind, ?3, value FROM pparam_val WHERE kind=?1 AND ref=?2 ORDER BY rowid",
        params![kind, from, to],
    )?;
    db.execute(
        "INSERT OR REPLACE INTO prop(kind, ref, key, value, unit) \
         SELECT kind, ?3, key, value, unit FROM prop WHERE kind=?1 AND ref=?2 ORDER BY rowid",
        params![kind, from, to],
    )?;
    Ok(())
}

/// [`copy_type_data`] plus the inverse (delete the copied rows) appended to `inv`.
pub(crate) fn copy_type_data_inv(
    db: &rusqlite::Connection,
    kind: &str,
    from: i64,
    to: i64,
    inv: Inv,
) -> Result<Inv, Error> {
    copy_type_data(db, kind, from, to)?;
    let args = || {
        vec![
            rusqlite::types::Value::Text(kind.into()),
            rusqlite::types::Value::Integer(to),
        ]
    };
    Ok(inv
        .sql("DELETE FROM pparam_val WHERE kind=?1 AND ref=?2", args())
        .sql("DELETE FROM prop WHERE kind=?1 AND ref=?2", args()))
}


fn bad<T>(m: &str) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

fn check_layers(layers: &[LayerSpec]) -> Result<(), Error> {
    if layers.is_empty()
        || layers.iter().any(|l| {
            !(l.thickness.is_finite() && l.thickness > 0.0) || l.material.trim().is_empty()
        })
    {
        return bad("type needs layers with positive thickness and material");
    }
    Ok(())
}

/// Rules of a slab type edit, shared by `set_slab_type` and the workbook batch.
pub(crate) fn check_slab_type(name: &str, layers: &[LayerSpec]) -> Result<(), Error> {
    check_layers(layers)?;
    if name.trim().is_empty() {
        return bad("empty type name");
    }
    Ok(())
}

/// Name and layers of a slab type replaced whole; the caller snapshots the rows for undo.
pub(crate) fn write_slab_type(
    db: &Connection,
    id: i64,
    name: &str,
    layers: &[LayerSpec],
) -> Result<(), Error> {
    let n = db.execute(
        "UPDATE slab_type SET name=?2 WHERE id=?1",
        params![id, name.trim()],
    )?;
    if n == 0 {
        return bad("no such slab type");
    }
    db.execute("DELETE FROM slab_type_layer WHERE stype=?1", [id])?;
    for (pos, l) in layers.iter().enumerate() {
        db.execute(
            "INSERT INTO slab_type_layer VALUES (?1,?2,?3,?4)",
            params![id, pos as i64, crate::material_look::assign("slab", &l.material, ""), l.thickness],
        )?;
    }
    Ok(())
}

/// The same section within a thousandth of a millimetre.
fn alike(a: &Shape, b: &Shape) -> bool {
    let (a, b) = (a.text().replace(';', " "), b.text().replace(';', " "));
    let (a, b): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    a.len() == b.len()
        && a.iter().zip(&b).all(|(x, y)| {
            x == y || matches!((x.parse::<f64>(), y.parse::<f64>()), (Ok(x), Ok(y)) if (x - y).abs() < 1e-6)
        })
}

/// Sizes for a name, "320\u{d7}150\u{d7}7.1\u{d7}10.7"; `None` for a free outline.
fn sizes_text(shape: &Shape, inches: bool) -> Option<String> {
    if matches!(shape, Shape::Poly(_)) {
        return None;
    }
    let (per_metre, digits) = if inches { (1.0 / 0.0254, 100.0) } else { (1000.0, 10.0) };
    let text = shape.text();
    let sizes = text.split(' ').skip(1).filter_map(|x| x.parse::<f64>().ok());
    let sizes: Vec<String> = sizes.map(|x| ((x * per_metre * digits).round() / digits).to_string()).collect();
    Some(format!("{}{}", sizes.join("\u{d7}"), if inches { " in" } else { "" }))
}

/// A new type whose name another row of `table` has is refused in words, not by the database.
pub(crate) fn refuse_taken_name(db: &Connection, table: &str, name: &str) -> Result<(), Error> {
    let n: i64 =
        db.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE name=?1"), [name], |r| r.get(0))?;
    if n > 0 {
        return Err(Error::Conflict(format!("a type named '{name}' already exists; give another name")));
    }
    Ok(())
}

impl Model {
    /// Assigns an existing type to rows of instance table `table` (every non-component table
    /// of [`TypeKind::of_instances`]); one journal op, undo restores every row snapshot.
    pub fn set_elements_type(&mut self, table: &str, ids: &[i64], ty: i64) -> Result<(), Error> {
        let (col, tk) = match type_col(table) {
            Ok((col, kind)) if kind != TypeKind::Comp => (col, kind),
            _ => return bad("type assignment is not defined for this table"),
        };
        let known: i64 = self.db.query_row(
            &format!("SELECT COUNT(*) FROM {} WHERE id=?1{}", tk.table(), tk.scope_sql()),
            [ty],
            |r| r.get(0),
        )?;
        if known == 0 {
            return bad("no such type");
        }
        if table == "wall" {
            for &id in ids {
                crate::wall_spline::refuse_piece(&self.db, id)?;
            }
        }
        let kind = tk.assign_op();
        self.op(kind, |db| {
            let mut inv = Inv::default();
            for &id in ids {
                inv = inv.restore(db, table, "id", id)?;
                let n = db.execute(
                    &format!("UPDATE {table} SET {col}=?2 WHERE id=?1"),
                    params![id, ty],
                )?;
                if n == 0 {
                    return bad("no such element");
                }
            }
            Ok(((), ids.first().copied().unwrap_or(0), inv))
        })
    }

    /// The name and layers of a slab type are replaced entirely.
    pub fn set_slab_type(
        &mut self,
        id: i64,
        name: &str,
        layers: &[LayerSpec],
    ) -> Result<(), Error> {
        check_slab_type(name, layers)?;
        self.op("slab_type_set", |db| {
            let inv = Inv::default()
                .delete("slab_type_layer", "stype", id)
                .restore(db, "slab_type", "id", id)?
                .restore(db, "slab_type_layer", "stype", id)?;
            write_slab_type(db, id, name, layers)?;
            Ok(((), id, inv))
        })
    }

    /// Name and layers of a wall type replaced whole (layers may be added or removed); one undo step.
    /// The stored function and the regions of a layer go with it where it is found again among the
    /// new ones (`wall_types::match_layers`).
    pub fn set_wall_type_layers(
        &mut self,
        id: i64,
        name: &str,
        layers: &[LayerSpec],
    ) -> Result<(), Error> {
        let old: Vec<LayerSpec> = self.wall_type_layers_full(id)?.iter().map(|l| l.spec()).collect();
        let rows = crate::wall_types::layer_rows(&self.db, id)?;
        let from: Vec<Option<i64>> = crate::wall_types::match_layers(&old, layers)
            .into_iter()
            .map(|f| f.and_then(|k| rows.get(k)).map(|r| r.0))
            .collect();
        self.set_wall_type_layers_from(id, name, layers, &from)
    }

    /// As [`Self::set_wall_type_layers`]; `from[i]` is the old position of new layer `i` (`None`
    /// for an added layer). The stored function row of a layer follows it, a removed layer loses
    /// its row and an added one has none. A staying layer keeps its row id (region links).
    pub fn set_wall_type_layers_from(
        &mut self,
        id: i64,
        name: &str,
        layers: &[LayerSpec],
        from: &[Option<i64>],
    ) -> Result<(), Error> {
        check_slab_type(name, layers)?;
        if from.len() != layers.len() {
            return bad("one source position per layer");
        }
        self.op("wall_type_layers_set", |db| {
            let inv = Inv::default()
                .delete("wall_type_layer", "wtype", id)
                .restore(db, "wall_type", "id", id)?
                .restore(db, "wall_type_layer", "wtype", id)?;
            let n = db.execute(
                "UPDATE wall_type SET name=?2 WHERE id=?1",
                params![id, name.trim()],
            )?;
            if n == 0 {
                return bad("no such wall type");
            }
            // a staying layer keeps its row id: structure regions point at layers by it
            let old = crate::wall_types::layer_rows(db, id)?;
            let mut next: i64 =
                db.query_row("SELECT COALESCE(MAX(rowid),0) FROM wall_type_layer", [], |r| r.get(0))?;
            db.execute("DELETE FROM wall_type_layer WHERE wtype=?1", [id])?;
            for (pos, l) in layers.iter().enumerate() {
                let rid = from[pos].and_then(|p| old.iter().find(|o| o.0 == p)).map(|o| o.1);
                let rid = rid.unwrap_or_else(|| {
                    next += 1;
                    next
                });
                db.execute(
                    "INSERT INTO wall_type_layer(rowid, wtype, pos, material, thickness) VALUES (?1,?2,?3,?4,?5)",
                    params![rid, id, pos as i64, crate::material_look::assign("wall", &l.material, ""), l.thickness],
                )?;
            }
            let inv = crate::wall_types::remap_flags(db, id, from, inv)?;
            let places: Vec<Option<usize>> =
                from.iter().map(|p| p.and_then(|p| old.iter().position(|o| o.0 == p))).collect();
            let inv = crate::wall_types::move_structure(db, id, &old, &places, inv)?;
            Ok(((), id, inv))
        })
    }

    /// `name` for a member type of the section `shape`: other sizes than the catalogue gives a
    /// designation ("IPE 300") add them to it, and lose them once the sizes are the catalogue's
    /// again. Any other name stays. `id` is the type to name; its own name counts as free.
    pub fn section_name(&self, id: Option<i64>, name: &str, shape: &Shape) -> Result<String, Error> {
        let name = name.trim();
        let sized = name
            .strip_suffix(')')
            .and_then(|n| n.rsplit_once(" ("))
            .filter(|(_, s)| s.contains('\u{d7}') && s.chars().all(|c| c.is_ascii_digit() || " .\u{d7}in".contains(c)));
        let base = sized.map_or(name, |s| s.0);
        let Some(listed) = ddc_geom::steel::sections::find(base) else { return Ok(name.into()) };
        let want = if alike(&listed, shape) {
            base.to_string()
        } else {
            let inches = self.display_units()?.as_deref() == Some("imperial");
            match sizes_text(shape, inches) {
                Some(s) => format!("{base} ({s})"),
                None if sized.is_some() => return Ok(name.into()),
                None => format!("{base} (2)"),
            }
        };
        self.free_member_name(id, &want)
    }

    fn free_member_name(&self, id: Option<i64>, want: &str) -> Result<String, Error> {
        crate::names::free_name(want, |k| format!("{want} ({k})"), |n| {
            let q = "SELECT EXISTS(SELECT 1 FROM member_type WHERE name=?1 AND id IS NOT ?2)";
            Ok(self.db.query_row(q, params![n, id], |r| r.get(0))?)
        })
    }

    /// The type of a catalogue section: one that has its name and its sizes, else a new one of
    /// steel (`true`). A type that bears the name with other sizes is left alone.
    pub(crate) fn section_type(&mut self, name: &str, shape: &Shape) -> Result<(i64, bool), Error> {
        let numbered = |n: &str| n.strip_prefix(name).is_some_and(|r| r.is_empty() || r.starts_with(" (") && r.ends_with(')'));
        if let Some(t) = self.member_types()?.into_iter().find(|t| numbered(&t.1) && alike(&t.2, shape)) {
            return Ok((t.0, false));
        }
        let free = self.free_member_name(None, name)?;
        Ok((self.add_member_type(&free, shape, "Steel")?, true))
    }

    /// Name, section and material of a bar type. New sizes under the name of a rolled section
    /// give the type a name of its own ([`Self::section_name`]).
    pub fn set_member_type(
        &mut self,
        id: i64,
        name: &str,
        shape: &Shape,
        material: &str,
    ) -> Result<(), Error> {
        shape.check().map_err(Error::Invalid)?;
        if name.trim().is_empty() {
            return bad("empty type name");
        }
        let text = shape.text();
        let was: Option<String> =
            self.db.query_row("SELECT shape FROM member_type WHERE id=?1", [id], |r| r.get(0)).optional()?;
        let resized = was.as_deref().and_then(Shape::parse).is_some_and(|w| !alike(&w, shape));
        let name = if resized { self.section_name(Some(id), name, shape)? } else { name.trim().to_string() };
        self.op("member_type_set", |db| {
            let inv = Inv::default().restore(db, "member_type", "id", id)?;
            let n = db.execute(
                "UPDATE member_type SET name=?2, shape=?3, material=?4 WHERE id=?1",
                params![id, name, text, material.trim()],
            )?;
            if n == 0 {
                return bad("no such member type");
            }
            Ok(((), id, inv))
        })
    }

    /// Route sizes of a system in one operation: each pair is (domain, shape, w, h) -> (nw, nh)
    /// for all routes of that size; returns the number of changed routes.
    pub fn set_mep_sizes(&mut self, system: i64, changes: &[MepResize]) -> Result<usize, Error> {
        let mut todo = vec![];
        for c in changes {
            if !(c.nw.is_finite() && c.nw > 0.0 && c.nh.is_finite() && c.nh >= 0.0) {
                return bad("bad duct/pipe size");
            }
            let mut st = self.db.prepare(
                "SELECT id FROM mep_run WHERE system=?1 AND domain=?2 AND shape=?3                  AND abs(w-?4)<1e-9 AND abs(h-?5)<1e-9",
            )?;
            let ids: Vec<i64> = st
                .query_map(params![system, c.domain, c.shape, c.w, c.h], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let nh = if c.shape == "round" { c.nw } else { c.nh };
            todo.extend(ids.into_iter().map(|id| (id, c.nw, nh)));
        }
        if todo.is_empty() {
            return bad("no runs of this size");
        }
        self.op("mep_size_set", |db| {
            let mut inv = Inv::default();
            for &(id, w, h) in &todo {
                inv = inv.restore(db, "mep_run", "id", id)?;
                db.execute(
                    "UPDATE mep_run SET w=?2, h=?3 WHERE id=?1",
                    params![id, w, h],
                )?;
            }
            Ok((todo.len(), todo[0].0, inv))
        })
    }

    /// A copy of a type under a new name (layers are copied); the id of the new type.
    pub fn duplicate_type(&mut self, t: TypeTable, id: i64, name: &str) -> Result<i64, Error> {
        let name = name.trim();
        if name.is_empty() {
            return bad("empty type name");
        }
        let (table, layers, key, kind) = match t {
            TypeTable::Wall => (
                "wall_type",
                Some("wall_type_layer"),
                "wtype",
                "wall_type_dup",
            ),
            TypeTable::Slab => (
                "slab_type",
                Some("slab_type_layer"),
                "stype",
                "slab_type_dup",
            ),
            TypeTable::Member => ("member_type", None, "", "member_type_dup"),
        };
        self.op(kind, |db| {
            let cols: Vec<String> = {
                let st = db.prepare(&format!("SELECT * FROM {table} LIMIT 0"))?;
                st.column_names()
                    .filter(|c| !matches!(*c, "id" | "name"))
                    .map(|c| c.to_string())
                    .collect()
            };
            let rest = cols.iter().map(|c| format!(",{c}")).collect::<String>();
            let n = db.execute(
                &format!(
                    "INSERT INTO {table}(name{rest}) SELECT ?2{rest} FROM {table} WHERE id=?1"
                ),
                params![id, name],
            )?;
            if n == 0 {
                return bad("no such type");
            }
            let new = db.last_insert_rowid();
            let mut inv = Inv::default();
            inv = copy_type_data_inv(db, table, id, new, inv)?;
            if let Some(lt) = layers {
                db.execute(
                    &format!(
                        "INSERT INTO {lt}({key}, pos, material, thickness) \
                         SELECT ?2, pos, material, thickness FROM {lt} WHERE {key}=?1"
                    ),
                    params![id, new],
                )?;
                inv = inv.delete(lt, key, new);
            }
            Ok((new, new, inv.delete(table, "id", new)))
        })
    }
}

/// Kind of a type: which type table holds it. The tables stay separate (the bridge and the
/// AI ops address them by name); [`TypeRef`] and the [`Model`] methods below are one entry
/// point over all of them, so a UI or a tool handles every category the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TypeKind {
    Wall,
    Slab,
    Member,
    Comp,
    /// Stair, railing and curtain wall types share the table `elem_type`, told apart by its
    /// `kind` column (see [`TypeKind::scope`]).
    Stair,
    Railing,
    Curtain,
    /// Ramp and isolated footing types share `elem_type` too.
    Ramp,
    IsoFooting,
    StripFooting,
    Raft,
}

/// Instance table, its type column and the kind of type it refers to: every table whose rows
/// take a type by one column (the same set as the parameter cascade, plus braces).
const INSTANCE_TYPES: &[(&str, &str, TypeKind)] = &[
    ("wall", "wtype", TypeKind::Wall),
    ("slab", "stype", TypeKind::Slab),
    ("roof", "stype", TypeKind::Slab),
    ("ceiling", "stype", TypeKind::Slab),
    ("col", "mtype", TypeKind::Member),
    ("beam", "mtype", TypeKind::Member),
    ("brace", "mtype", TypeKind::Member),
    ("comp", "ctype", TypeKind::Comp),
    ("stair", "etype", TypeKind::Stair),
    ("railing", "etype", TypeKind::Railing),
    ("curtain_wall", "etype", TypeKind::Curtain),
    ("ramp", "etype", TypeKind::Ramp),
    ("iso_footing", "etype", TypeKind::IsoFooting),
    ("strip_footing", "etype", TypeKind::StripFooting),
    ("raft", "etype", TypeKind::Raft),
];

/// Other rows that use a type but are not its instances (a system or an assembly that lays out
/// members of the type): counted by [`Model::type_use_count`] so a type in use is never taken
/// for unused.
const OTHER_USERS: &[(&str, &str, TypeKind)] = &[
    ("beam_system", "mtype", TypeKind::Member),
    ("gridshell", "mtype", TypeKind::Member),
    ("gridshell", "edge_type", TypeKind::Member),
    ("truss", "chord_type", TypeKind::Member),
    ("truss", "web_type", TypeKind::Member),
];

impl TypeKind {
    pub const ALL: [TypeKind; 11] = [
        TypeKind::Wall,
        TypeKind::Slab,
        TypeKind::Member,
        TypeKind::Comp,
        TypeKind::Stair,
        TypeKind::Railing,
        TypeKind::Curtain,
        TypeKind::Ramp,
        TypeKind::IsoFooting,
        TypeKind::StripFooting,
        TypeKind::Raft,
    ];

    /// The type table.
    pub fn table(self) -> &'static str {
        match self {
            TypeKind::Wall => "wall_type",
            TypeKind::Slab => "slab_type",
            TypeKind::Member => "member_type",
            TypeKind::Comp => "comp_type",
            TypeKind::Stair
            | TypeKind::Railing
            | TypeKind::Curtain
            | TypeKind::Ramp
            | TypeKind::IsoFooting
            | TypeKind::StripFooting
            | TypeKind::Raft => "elem_type",
        }
    }

    /// Value of `elem_type.kind` for the kinds that share that table.
    pub fn scope(self) -> Option<&'static str> {
        match self {
            TypeKind::Stair => Some("stair"),
            TypeKind::Railing => Some("railing"),
            TypeKind::Curtain => Some("curtain_wall"),
            TypeKind::Ramp => Some("ramp"),
            TypeKind::IsoFooting => Some("iso_footing"),
            TypeKind::StripFooting => Some("strip_footing"),
            TypeKind::Raft => Some("raft"),
            _ => None,
        }
    }

    /// Name of the kind for messages: the type table, or the scope of a shared table.
    pub fn name(self) -> &'static str {
        self.scope().unwrap_or_else(|| self.table())
    }

    /// Extra condition on the type table that keeps only types of this kind.
    fn scope_sql(self) -> String {
        self.scope().map_or_else(String::new, |s| format!(" AND kind='{s}'"))
    }

    /// Journal kind of a type assignment; it starts with the table or element name so
    /// `derives` refreshes.
    fn assign_op(self) -> &'static str {
        match self {
            TypeKind::Wall => "wall_type_assign",
            TypeKind::Slab => "slab_type_assign",
            TypeKind::Member => "member_type_assign",
            TypeKind::Comp => "comp_type_assign",
            TypeKind::Stair => "stair_type_assign",
            TypeKind::Railing => "railing_type_assign",
            TypeKind::Curtain => "curtain_wall_type_assign",
            TypeKind::Ramp => "ramp_type_assign",
            TypeKind::IsoFooting => "iso_footing_type_assign",
            TypeKind::StripFooting => "strip_footing_type_assign",
            TypeKind::Raft => "raft_type_assign",
        }
    }

    /// The kind of type rows of `table` (an instance table) refer to; `None` if untyped.
    pub fn of_instances(table: &str) -> Option<TypeKind> {
        INSTANCE_TYPES.iter().find(|r| r.0 == table).map(|r| r.2)
    }

    /// Instance tables whose rows refer to this kind, with their type column.
    pub fn instance_tables(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        INSTANCE_TYPES.iter().filter(move |r| r.2 == self).map(|r| (r.0, r.1))
    }

    /// Every table and column that refers to a type of this kind: the instance tables, then the
    /// systems and assemblies that lay out members of it.
    pub fn user_tables(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let others = OTHER_USERS.iter().filter(move |r| r.2 == self).map(|r| (r.0, r.1));
        self.instance_tables().chain(others)
    }
}

/// One typed reference from an instance to its type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeRef {
    pub kind: TypeKind,
    pub id: i64,
}

impl TypeRef {
    pub fn new(kind: TypeKind, id: i64) -> Self {
        TypeRef { kind, id }
    }
}

/// A row of the type list: reference, name and, for component types, the family.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeInfo {
    pub r: TypeRef,
    pub name: String,
    pub family: Option<i64>,
}

/// Every column of `table` that refers to a type.
pub(crate) fn type_columns(table: &str) -> impl Iterator<Item = &'static str> + '_ {
    INSTANCE_TYPES.iter().chain(OTHER_USERS).filter(move |r| r.0 == table).map(|r| r.1)
}

/// The column of `table` that holds its type, if its rows take one.
pub(crate) fn type_column(table: &str) -> Option<&'static str> {
    INSTANCE_TYPES.iter().find(|r| r.0 == table).map(|r| r.1)
}

fn type_col(table: &str) -> Result<(&'static str, TypeKind), Error> {
    INSTANCE_TYPES
        .iter()
        .find(|r| r.0 == table)
        .map(|r| (r.1, r.2))
        .ok_or_else(|| Error::Invalid(format!("`{table}` rows have no type")))
}

/// Rows of `table` whose `col` is `id`, by id; none when the table is not in this model yet.
fn rows_with(db: &Connection, table: &str, col: &str, id: i64) -> Result<Vec<i64>, Error> {
    if !crate::mesh_edit::has_table(db, table)? {
        return Ok(vec![]);
    }
    let mut st = db.prepare(&format!("SELECT id FROM {table} WHERE {col}=?1 ORDER BY id"))?;
    let v = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// Type store facade: list, read, rename, duplicate and assign types the same way for every
/// category.
impl Model {
    /// The type of instance `id` of `table`; `None` if the table is untyped or the row is gone.
    pub fn type_ref(&self, table: &str, id: i64) -> Result<Option<TypeRef>, Error> {
        let Ok((col, kind)) = type_col(table) else {
            return Ok(None);
        };
        if !crate::mesh_edit::has_table(&self.db, table)? {
            return Ok(None);
        }
        // the column may be NULL (an element without a type)
        let v: Option<Option<i64>> = self
            .db
            .query_row(&format!("SELECT {col} FROM {table} WHERE id=?1"), [id], |r| r.get(0))
            .optional()?;
        Ok(v.flatten().map(|t| TypeRef::new(kind, t)))
    }

    /// Types of `kind` by name; for components only those of `family` when given.
    pub fn types_of(&self, kind: TypeKind, family: Option<i64>) -> Result<Vec<TypeInfo>, Error> {
        let (fam_col, fam) = match kind {
            TypeKind::Comp => ("family", family),
            _ => ("NULL", None),
        };
        let sql = format!(
            "SELECT id, name, {fam_col} FROM {} WHERE (?1 IS NULL OR {fam_col}=?1){} ORDER BY name, id",
            kind.table(),
            kind.scope_sql()
        );
        let mut st = self.db.prepare(&sql)?;
        let rows = st
            .query_map([fam], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<(i64, String, Option<i64>)>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, name, family)| TypeInfo { r: TypeRef::new(kind, id), name, family })
            .collect())
    }

    /// Name and family of type `t`; `None` if there is no such type.
    pub fn type_info(&self, t: TypeRef) -> Result<Option<TypeInfo>, Error> {
        let fam = if t.kind == TypeKind::Comp { "family" } else { "NULL" };
        let row: Option<(String, Option<i64>)> = self
            .db
            .query_row(
                &format!("SELECT name, {fam} FROM {} WHERE id=?1{}", t.kind.table(), t.kind.scope_sql()),
                [t.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(name, family)| TypeInfo { r: t, name, family }))
    }

    /// Every instance of type `t`: (instance table, id), by table then id.
    pub fn instances_of(&self, t: TypeRef) -> Result<Vec<(&'static str, i64)>, Error> {
        let mut out = vec![];
        for (table, col) in t.kind.instance_tables() {
            out.extend(rows_with(&self.db, table, col, t.id)?.into_iter().map(|id| (table, id)));
        }
        Ok(out)
    }

    /// Every element that uses type `t`, each once: its instances, then the systems and assemblies
    /// that lay out members of it.
    pub fn type_users(&self, t: TypeRef) -> Result<Vec<(&'static str, i64)>, Error> {
        let mut seen = std::collections::HashSet::new();
        let mut out = vec![];
        for (table, col) in t.kind.user_tables() {
            let rows = rows_with(&self.db, table, col, t.id)?;
            out.extend(rows.into_iter().map(|id| (table, id)).filter(|r| seen.insert(*r)));
        }
        Ok(out)
    }

    /// Wherever the elements `users` refer to type `from` they refer to type `to` of the same
    /// kind: one operation, one undo step.
    pub fn swap_type(&mut self, from: TypeRef, users: &[(&str, i64)], to: i64) -> Result<(), Error> {
        if from.kind == TypeKind::Comp {
            return bad("type assignment is not defined for this table");
        }
        if self.type_info(TypeRef::new(from.kind, to))?.is_none() {
            return bad("no such type");
        }
        for (_, id) in users.iter().filter(|u| u.0 == "wall") {
            crate::wall_spline::refuse_piece(&self.db, *id)?;
        }
        self.op(from.kind.assign_op(), |db| {
            let mut inv = Inv::default();
            for &(table, id) in users {
                inv = inv.restore(db, table, "id", id)?;
                let mut n = 0;
                for (_, col) in from.kind.user_tables().filter(|c| c.0 == table) {
                    let sql = format!("UPDATE {table} SET {col}=?2 WHERE id=?1 AND {col}=?3");
                    n += db.execute(&sql, params![id, to, from.id])?;
                }
                if n == 0 {
                    return bad("no such element");
                }
            }
            Ok(((), users.first().map_or(0, |u| u.1), inv))
        })
    }

    /// How many rows use type `t`: its instances plus the systems and assemblies that lay out
    /// members of it. Zero means nothing in the model refers to the type.
    pub fn type_use_count(&self, t: TypeRef) -> Result<usize, Error> {
        let mut n = self.instances_of(t)?.len();
        for &(table, col, _) in OTHER_USERS.iter().filter(|r| r.2 == t.kind) {
            n += rows_with(&self.db, table, col, t.id)?.len();
        }
        Ok(n)
    }

    /// Renames type `t`: one undo step. Names are unique among the types of the kind (for
    /// components, among the types of the family); a taken or empty name is refused.
    pub fn rename_type(&mut self, t: TypeRef, name: &str) -> Result<(), Error> {
        let name = name.trim().to_string();
        let Some(info) = self.type_info(t)? else {
            return bad("no such type");
        };
        if name.is_empty() {
            return bad("empty type name");
        }
        if name == info.name {
            return Ok(());
        }
        if t.kind == TypeKind::Wall {
            return self.rename_wall_type(t.id, &name);
        }
        self.refuse_taken(t.kind, info.family, &name)?;
        let table = t.kind.table();
        self.op(&format!("{table}_rename"), move |db| {
            let inv = Inv::default().restore(db, table, "id", t.id)?;
            db.execute(&format!("UPDATE {table} SET name=?2 WHERE id=?1"), params![t.id, name])?;
            Ok(((), t.id, inv))
        })
    }

    /// A copy of type `t` under `name` (layers, sections, family values, type parameters and
    /// properties); one undo step. The copy has no instances.
    pub fn duplicate_type_ref(&mut self, t: TypeRef, name: &str) -> Result<TypeRef, Error> {
        let name = name.trim().to_string();
        let Some(info) = self.type_info(t)? else {
            return bad("no such type");
        };
        if name.is_empty() {
            return bad("empty type name");
        }
        self.refuse_taken(t.kind, info.family, &name)?;
        let id = match t.kind {
            TypeKind::Wall => self.duplicate_wall_type(t.id, &name)?,
            TypeKind::Slab => self.duplicate_type(TypeTable::Slab, t.id, &name)?,
            TypeKind::Member => self.duplicate_type(TypeTable::Member, t.id, &name)?,
            TypeKind::Stair
            | TypeKind::Railing
            | TypeKind::Curtain
            | TypeKind::Ramp
            | TypeKind::IsoFooting
            | TypeKind::StripFooting
            | TypeKind::Raft => self.op("elem_type_dup", |db| {
                db.execute(
                    "INSERT INTO elem_type(kind, name) SELECT kind, ?2 FROM elem_type WHERE id=?1",
                    params![t.id, name],
                )?;
                let new = db.last_insert_rowid();
                let inv = Inv::default().delete("elem_type", "id", new);
                let inv = copy_type_data_inv(db, "elem_type", t.id, new, inv)?;
                Ok((new, new, inv))
            })?,
            TypeKind::Comp => self.op("comp_type_dup", |db| {
                db.execute(
                    "INSERT INTO comp_type(family, name, vals) \
                     SELECT family, ?2, vals FROM comp_type WHERE id=?1",
                    params![t.id, name],
                )?;
                let new = db.last_insert_rowid();
                let inv = Inv::default().delete("comp_type", "id", new);
                let inv = copy_type_data_inv(db, "comp_type", t.id, new, inv)?;
                Ok((new, new, inv))
            })?,
        };
        Ok(TypeRef::new(t.kind, id))
    }

    fn refuse_taken(&self, kind: TypeKind, family: Option<i64>, name: &str) -> Result<(), Error> {
        if self.types_of(kind, family)?.iter().any(|o| o.name == name) {
            return Err(Error::Conflict(format!("a type named '{name}' already exists")));
        }
        Ok(())
    }

    /// Gives rows `ids` of instance table `table` the type `t`: one operation, one undo step.
    /// The type kind must be the one the table refers to; a component takes only a type of
    /// its own family.
    pub fn set_instances_type(&mut self, table: &str, ids: &[i64], t: TypeRef) -> Result<(), Error> {
        let kind = type_col(table)?.1;
        if kind != t.kind {
            return Err(Error::Invalid(format!(
                "`{table}` rows take a {} type, not a {} type",
                kind.name(),
                t.kind.name()
            )));
        }
        if ids.is_empty() {
            return bad("no instances");
        }
        match kind {
            TypeKind::Comp => self.set_components_type(ids, t.id),
            _ => self.set_elements_type(table, ids, t.id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ls(v: &[(&str, f64)]) -> Vec<LayerSpec> {
        v.iter()
            .map(|(m, t)| LayerSpec {
                material: (*m).into(),
                thickness: *t,
            })
            .collect()
    }

    #[test]
    fn slab_type_set_and_undo() {
        let mut m = Model::open(":memory:").unwrap();
        let id = m.add_slab_type("Slab-test", &ls(&[("Concrete", 0.2)])).unwrap();
        m.set_slab_type(id, "Slab-test 2", &ls(&[("Screed", 0.05), ("Concrete", 0.25)]))
            .unwrap();
        let q = |m: &Model| -> (String, f64) {
            m.sql()
                .query_row(
                    "SELECT name, (SELECT sum(thickness) FROM slab_type_layer WHERE stype=?1) \
                     FROM slab_type WHERE id=?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        };
        assert_eq!(q(&m).0, "Slab-test 2");
        assert!((q(&m).1 - 0.30).abs() < 1e-9);
        m.undo().unwrap();
        assert_eq!(q(&m).0, "Slab-test");
        assert!((q(&m).1 - 0.2).abs() < 1e-9);
        assert!(m.set_slab_type(id, "x", &ls(&[("Concrete", -1.0)])).is_err());
    }

    fn seed(m: &Model, kind: &str, id: i64) {
        m.sql()
            .execute(
                "INSERT INTO pparam_val(param, kind, ref, value) VALUES (7,?1,?2,'F-90')",
                params![kind, id],
            )
            .unwrap();
        m.sql()
            .execute(
                "INSERT INTO prop(kind, ref, key, value, unit) VALUES (?1,?2,'Mark','S1','')",
                params![kind, id],
            )
            .unwrap();
    }

    fn rows(m: &Model, kind: &str, id: i64) -> (i64, i64) {
        let c = |t: &str| -> i64 {
            m.sql()
                .query_row(
                    &format!("SELECT count(*) FROM {t} WHERE kind=?1 AND ref=?2"),
                    params![kind, id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        (c("pparam_val"), c("prop"))
    }

    #[test]
    fn duplicate_type_keeps_type_param_values() {
        let mut m = Model::open(":memory:").unwrap();
        let w = m.add_wall_type("W-src", &ls(&[("Brick", 0.25)])).unwrap();
        let s = m.add_slab_type("S-src", &ls(&[("Concrete", 0.2)])).unwrap();
        let sh = Shape::parse("rect 0.3 0.4").unwrap();
        let t = m.add_member_type("M-src", &sh, "Concrete").unwrap();
        for (tt, kind, id) in [
            (TypeTable::Wall, "wall_type", w),
            (TypeTable::Slab, "slab_type", s),
            (TypeTable::Member, "member_type", t),
        ] {
            seed(&m, kind, id);
            let c = m.duplicate_type(tt, id, "copy").unwrap();
            assert_eq!(rows(&m, kind, c), (1, 1), "{kind}");
            let v: String = m
                .sql()
                .query_row(
                    "SELECT value FROM pparam_val WHERE kind=?1 AND ref=?2",
                    params![kind, c],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(v, "F-90");
            assert_eq!(rows(&m, kind, id), (1, 1), "source untouched");
        }
    }

    #[test]
    fn undo_duplicate_removes_copied_values() {
        let mut m = Model::open(":memory:").unwrap();
        let w = m.add_wall_type("W-src", &ls(&[("Brick", 0.25)])).unwrap();
        seed(&m, "wall_type", w);
        let top = m.op_top().unwrap();
        let c = m.duplicate_type(TypeTable::Wall, w, "copy").unwrap();
        assert_eq!(m.op_top().unwrap(), top + 1, "one undo step");
        m.undo().unwrap();
        assert_eq!(rows(&m, "wall_type", c), (0, 0));
        assert_eq!(rows(&m, "wall_type", w), (1, 1));
        // redo: the same duplication again copies the values again
        let c2 = m.duplicate_type(TypeTable::Wall, w, "copy").unwrap();
        assert_eq!(rows(&m, "wall_type", c2), (1, 1));
        assert_eq!(m.op_top().unwrap(), top + 1);
    }

    #[test]
    fn a_new_type_with_a_taken_name_is_refused_in_words() {
        let mut m = Model::open(":memory:").unwrap();
        let shape = Shape::Rect { b: 0.3, h: 0.3 };
        for round in 0..2 {
            let got = [
                m.add_wall_type("Same", &ls(&[("Brick", 0.1)])).map(|_| ()),
                m.add_slab_type("Same", &ls(&[("Concrete", 0.2)])).map(|_| ()),
                m.add_member_type("Same", &shape, "Concrete").map(|_| ()),
            ];
            for r in got {
                match r {
                    Ok(()) => assert_eq!(round, 0),
                    Err(e) => {
                        assert_eq!(round, 1, "{e}");
                        assert_eq!(e.to_string(), "a type named 'Same' already exists; give another name");
                    }
                }
            }
        }
    }

    #[test]
    fn a_rolled_section_with_other_sizes_gets_a_name_of_its_own() {
        let mut m = Model::open(":memory:").unwrap();
        let id = m.add_catalog_member_type("IPE 300").unwrap();
        let of = |m: &Model, id: i64| m.member_types().unwrap().into_iter().find(|t| t.0 == id).unwrap();
        let listed = of(&m, id).2;
        let Shape::I { h, b, tw, tf } = listed.clone() else { panic!("{listed:?}") };
        let deep = Shape::I { h: h + 0.02, b, tw, tf };
        m.set_member_type(id, "IPE 300", &listed, "Timber").unwrap();
        assert_eq!(of(&m, id).1, "IPE 300", "the material alone");
        m.set_member_type(id, "IPE 300", &deep, "Steel").unwrap();
        assert_eq!(of(&m, id).1, "IPE 300 (320\u{d7}150\u{d7}7.1\u{d7}10.7)");
        m.undo().unwrap();
        assert_eq!(of(&m, id).1, "IPE 300", "one step");
        m.set_member_type(id, "IPE 300", &deep, "Steel").unwrap();
        // the frame generators ask for the section by its name
        let real = m.member_type_for_section("IPE 300").unwrap();
        assert!(real != id && of(&m, real).2 == listed && of(&m, real).1 == "IPE 300");
        assert_eq!(m.member_type_for_section("IPE 300").unwrap(), real, "found again");
        let name = of(&m, id).1;
        m.set_member_type(id, &name, &listed, "Steel").unwrap();
        assert_eq!(of(&m, id).1, "IPE 300 (2)", "the name is taken");
        m.set_member_type(id, "Edge beam", &deep, "Steel").unwrap();
        assert_eq!(of(&m, id).1, "Edge beam", "a name of the user stays");
        // a file from before: the name with other sizes
        let mut m = Model::open(":memory:").unwrap();
        let old = m.add_member_type("IPE 300", &deep, "Steel").unwrap();
        let new = m.member_type_for_section("IPE 300").unwrap();
        assert_eq!((new != old, of(&m, new).1.as_str(), of(&m, old).1.as_str()), (true, "IPE 300 (2)", "IPE 300"));
        assert_eq!(m.member_type_for_section("IPE 300").unwrap(), new);
    }

    #[test]
    fn duplicate_member_and_wall_type() {
        let mut m = Model::open(":memory:").unwrap();
        let w = m.add_wall_type("Wall-test", &ls(&[("Brick", 0.25)])).unwrap();
        m.add_wall_type("Wall-taken", &ls(&[("Brick", 0.1)]))
            .unwrap();
        assert!(m.duplicate_type(TypeTable::Wall, w, "Wall-taken").is_err());
        let w2 = m.duplicate_type(TypeTable::Wall, w, "Wall-copy").unwrap();
        let n: i64 = m
            .sql()
            .query_row(
                "SELECT count(*) FROM wall_type_layer WHERE wtype=?1",
                [w2],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        m.undo().unwrap();
        let gone = m
            .sql()
            .query_row("SELECT 1 FROM wall_type WHERE id=?1", [w2], |_| Ok(()))
            .is_err();
        assert!(gone);
        let s = Shape::parse("rect 0.3 0.4").unwrap();
        let t = m.add_member_type("Member-test", &s, "Concrete").unwrap();
        let t2 = m.duplicate_type(TypeTable::Member, t, "Member-copy").unwrap();
        let s2 = Shape::parse("rect 0.4 0.4").unwrap();
        m.set_member_type(t2, "Member-copy", &s2, "Concrete").unwrap();
        m.undo().unwrap();
        let sh: String = m
            .sql()
            .query_row("SELECT shape FROM member_type WHERE id=?1", [t2], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(Shape::parse(&sh).unwrap().text(), s.text());
    }

    #[test]
    fn facade_covers_every_parameter_type_link() {
        for (table, type_table, col) in crate::params::TYPE_OF {
            let r = INSTANCE_TYPES.iter().find(|r| r.0 == table);
            assert_eq!(r.map(|r| (r.1, r.2.table())), Some((col, type_table)), "{table}");
        }
    }

    #[test]
    fn type_assign_kinds_refresh_derived_values() {
        for &(t, _, k) in INSTANCE_TYPES.iter().filter(|r| r.2 != TypeKind::Comp) {
            assert!(crate::derives(k.assign_op()), "{t}");
        }
        assert!(!crate::derives("elements_type_set"));
    }
}
