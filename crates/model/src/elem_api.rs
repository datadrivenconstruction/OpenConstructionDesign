// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One element API for every element kind: list its parameters, set one, change its type, split
//! a shared type off ("all or only this one as a new type"), open its family by parts. It works
//! over the type store (`types`), project parameters (`params`) and component families; what a
//! kind cannot do is an `Error::Unsupported`, never a silent no-op. Each write is one undo step.

use ddc_geom::component::{Kind, Value};
use rusqlite::types::Value as Sql;

use crate::components::CompSpec;
use crate::params::{parse_value, type_of, ParamType, ParamSet, TYPE_OF};
use crate::types::{type_column, TypeInfo, TypeKind, TypeRef};
use crate::{Error, InPlace, Lod, Model};

/// Name of the row that holds the element's type.
pub const TYPE_ROW: &str = "Type";

/// Where a parameter row comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The element's type reference.
    Type,
    /// A parameter of the component family (instance or type value).
    Family,
    /// A project parameter (`pparam`), by its id.
    Project(i64),
    /// A stored column of the element's own table, edited by the kind's own tools.
    Column,
    /// A value the kind's own edit writes (the app's geometry rows), not a stored column.
    Native,
}

/// One parameter of an element, as the properties panel and the AI read it. Values are text in
/// SI units (metres, m2, m3, radians), the way `PVal::text` writes them.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamRow {
    pub name: String,
    /// text, int, number, length, area, volume, angle, yesno, material, type, family_type.
    pub kind: &'static str,
    pub unit: String,
    /// False: the value lives on the type and is shared by its instances.
    pub instance: bool,
    pub editable: bool,
    /// The value is computed by a family formula.
    pub formula: bool,
    pub origin: Origin,
    pub value: Option<String>,
}

/// Which elements a change of a type value reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Writes the type when only this element uses it; otherwise refuses with
    /// `Error::SharedType` so the caller asks "all or only this one as a new type".
    Auto,
    /// Every element of the type.
    All,
    /// This element only: the type is copied under this name and the element moves to the copy.
    NewType(String),
}

fn unsupported<T>(table: &str, op: &str, why: &str) -> Result<T, Error> {
    Err(Error::Unsupported(format!("{op} on {table}: {why}")))
}

fn exists(m: &Model, table: &str, id: i64) -> Result<bool, Error> {
    if !crate::mesh_edit::has_table(&m.db, table)? {
        return Ok(false);
    }
    Ok(m.db
        .query_row(&format!("SELECT 1 FROM {table} WHERE id=?1"), [id], |_| Ok(()))
        .map(|_| true)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            e => Err(e),
        })?)
}

fn family_kind(k: Kind) -> (&'static str, &'static str) {
    match k {
        Kind::Length => ("length", "m"),
        Kind::Angle => ("angle", "rad"),
        Kind::Area => ("area", "m2"),
        Kind::Volume => ("volume", "m3"),
        Kind::Number => ("number", ""),
        Kind::Int => ("int", ""),
        Kind::Bool => ("yesno", ""),
        Kind::Material => ("material", ""),
        Kind::Text => ("text", ""),
        Kind::FamilyType => ("family_type", ""),
    }
}

fn project_kind(t: ParamType) -> (&'static str, &'static str) {
    match t {
        ParamType::Text => ("text", ""),
        ParamType::Int => ("int", ""),
        ParamType::Number => ("number", ""),
        ParamType::Length => ("length", "m"),
        ParamType::Area => ("area", "m2"),
        ParamType::Volume => ("volume", "m3"),
        ParamType::YesNo => ("yesno", ""),
    }
}

fn value_text(v: &Value) -> String {
    match v {
        Value::Num(x) => crate::PVal::Num(*x).text(),
        Value::Text(s) => s.clone(),
    }
}

fn family_value(k: Kind, s: &str) -> Result<Value, Error> {
    let s = s.trim();
    match k {
        Kind::Text | Kind::Material | Kind::FamilyType => Ok(Value::Text(s.to_string())),
        Kind::Bool => match parse_value(ParamType::YesNo, s)? {
            crate::PVal::Bool(b) => Ok(Value::Num(f64::from(u8::from(b)))),
            _ => Err(Error::Invalid(format!("not yes/no: '{s}'"))),
        },
        _ => crate::num_text::parse_stored(s)
            .map(Value::Num)
            .ok_or_else(|| Error::Invalid(format!("not a number: '{s}'"))),
    }
}

fn put(vals: &mut Vec<(String, Value)>, name: &str, v: Value) {
    match vals.iter_mut().find(|x| x.0 == name) {
        Some(x) => x.1 = v,
        None => vals.push((name.to_string(), v)),
    }
}

impl Model {
    /// The component a family parameter of this element lives on: the component itself, or the
    /// one that fills a door or window opening.
    fn family_comp(&self, table: &str, id: i64) -> Result<Option<i64>, Error> {
        match table {
            "comp" => Ok(Some(id)),
            "opening" => self.opening_component(id),
            _ => Ok(None),
        }
    }

    fn comp_family_id(&self, ctype: i64) -> Result<i64, Error> {
        Ok(self
            .db
            .query_row("SELECT family FROM comp_type WHERE id=?1", [ctype], |r| r.get(0))?)
    }

    /// The type reference of an element, openings through their fill component.
    pub fn elem_type_ref(&self, table: &str, id: i64) -> Result<Option<TypeRef>, Error> {
        match table {
            "opening" => self.opening_type_ref(id),
            _ => self.type_ref(table, id),
        }
    }

    /// Every parameter of element `id` of `table`: its type, family values, project parameters
    /// and, read-only, the stored columns its own tools edit.
    pub fn elem_params(&self, table: &str, id: i64) -> Result<Vec<ParamRow>, Error> {
        if !exists(self, table, id)? {
            return Err(Error::Invalid(format!("no {table} {id}")));
        }
        let mut out = vec![];
        let typed = TypeKind::of_instances(table).is_some() || table == "opening";
        if typed {
            let t = self.elem_type_ref(table, id)?;
            let name = match t {
                Some(t) => self.type_info(t)?.map(|i| i.name),
                None => None,
            };
            out.push(ParamRow {
                name: TYPE_ROW.into(),
                kind: "type",
                unit: String::new(),
                instance: true,
                editable: true,
                formula: false,
                origin: Origin::Type,
                value: name,
            });
        }
        if let Some(c) = self.family_comp(table, id)? {
            out.extend(self.family_rows(c)?);
        }
        out.extend(self.project_rows(table, id)?);
        out.extend(self.column_rows(table, id)?);
        Ok(out)
    }

    fn family_rows(&self, comp: i64) -> Result<Vec<ParamRow>, Error> {
        let spec = self.component(comp)?;
        let f = self.family(self.comp_family_id(spec.ctype)?)?;
        let resolved = self.component_built(comp, Lod::Coarse).ok().map(|b| b.1);
        let tvals = self.comp_type_values(spec.ctype)?;
        Ok(f.params
            .iter()
            .map(|p| {
                let (kind, unit) = family_kind(p.kind);
                let own = if p.instance { &spec.values } else { &tvals };
                let value = match &resolved {
                    Some(r) => r
                        .num(&p.name)
                        .map(|x| crate::PVal::Num(x).text())
                        .or_else(|| r.texts.get(&p.name).cloned()),
                    None => None,
                }
                .or_else(|| own.iter().find(|v| v.0 == p.name).map(|v| value_text(&v.1)))
                .or_else(|| Some(value_text(&p.default)));
                ParamRow {
                    name: f.label(&p.name).to_string(),
                    kind,
                    unit: unit.into(),
                    instance: p.instance,
                    editable: p.formula.is_none(),
                    formula: p.formula.is_some(),
                    origin: Origin::Family,
                    value,
                }
            })
            .collect())
    }

    fn project_rows(&self, table: &str, id: i64) -> Result<Vec<ParamRow>, Error> {
        let Some(cat) = self.category_of(table, id)? else {
            return Ok(vec![]);
        };
        let mut out = vec![];
        for d in self.params_for(cat)? {
            let (kind, unit) = project_kind(d.spec.ptype);
            let unit = if unit.is_empty() { d.spec.unit.clone() } else { unit.into() };
            out.push(ParamRow {
                name: d.spec.name.clone(),
                kind,
                unit,
                instance: !d.spec.per_type,
                editable: true,
                formula: false,
                origin: Origin::Project(d.id),
                value: self.param_value_of(&d, table, id)?.map(|v| v.text()),
            });
        }
        Ok(out)
    }

    /// Whether elements of `table` store a value `name`, also one too long to be listed.
    pub fn elem_stores(&self, table: &str, name: &str) -> Result<bool, Error> {
        let mut st = self.db.prepare(&format!("PRAGMA table_info({table})"))?;
        let cols: Vec<String> = st.query_map([], |r| r.get(1))?.collect::<Result<_, _>>()?;
        Ok(name != "id" && cols.iter().any(|c| c == name))
    }

    fn column_rows(&self, table: &str, id: i64) -> Result<Vec<ParamRow>, Error> {
        let cols: Vec<(String, String)> = {
            let mut st = self.db.prepare(&format!("PRAGMA table_info({table})"))?;
            let r = st.query_map([], |r| Ok((r.get(1)?, r.get(2)?)))?;
            r.collect::<Result<_, _>>()?
        };
        let skip = type_column(table);
        let mut out = vec![];
        for (c, decl) in cols {
            if c == "id" || Some(c.as_str()) == skip {
                continue;
            }
            let v: Sql = self
                .db
                .query_row(&format!("SELECT \"{c}\" FROM {table} WHERE id=?1"), [id], |r| r.get(0))?;
            let (kind, value) = match v {
                Sql::Null => (decl_kind(&decl), None),
                Sql::Integer(i) => ("int", Some(i.to_string())),
                Sql::Real(x) => ("number", Some(crate::PVal::Num(x).text())),
                // long text is a stored shape (ring, path), not a value to read
                Sql::Text(s) if s.chars().count() <= 120 => ("text", Some(s)),
                Sql::Text(_) | Sql::Blob(_) => continue,
            };
            out.push(ParamRow {
                name: c,
                kind,
                unit: String::new(),
                instance: true,
                editable: false,
                formula: false,
                origin: Origin::Column,
                value,
            });
        }
        Ok(out)
    }

    /// Types element `id` may take: of its kind, for components of its own family.
    pub fn elem_type_options(&self, table: &str, id: i64) -> Result<Vec<TypeInfo>, Error> {
        if table == "opening" {
            let kind: String =
                self.db.query_row("SELECT kind FROM opening WHERE id=?1", [id], |r| r.get(0))?;
            let rows = self.opening_types(&kind)?;
            return Ok(rows
                .into_iter()
                .map(|r| TypeInfo { r: TypeRef::new(TypeKind::Comp, r.id), name: r.name, family: Some(r.family) })
                .collect());
        }
        let Some(kind) = TypeKind::of_instances(table) else {
            return unsupported(table, "types", "this kind has no types");
        };
        let family = match (kind, self.type_ref(table, id)?) {
            (TypeKind::Comp, Some(t)) => Some(self.comp_family_id(t.id)?),
            _ => None,
        };
        self.types_of(kind, family)
    }

    /// Gives element `id` the type `ty` (an id of its kind's type table): one undo step.
    pub fn elem_set_type(&mut self, table: &str, id: i64, ty: i64) -> Result<(), Error> {
        if table == "opening" {
            return self.set_opening_component_type(id, ty);
        }
        let Some(kind) = TypeKind::of_instances(table) else {
            return unsupported(table, "set type", "this kind has no types");
        };
        if !exists(self, table, id)? {
            return Err(Error::Invalid(format!("no {table} {id}")));
        }
        self.set_instances_type(table, &[id], TypeRef::new(kind, ty))
    }

    /// How many elements share the type of element `id` (itself included); 0 when untyped.
    pub fn elem_type_users(&self, table: &str, id: i64) -> Result<usize, Error> {
        match self.elem_type_ref(table, id)? {
            Some(t) => self.type_use_count(t),
            None => Ok(0),
        }
    }

    /// "Only this one as a new type": copies the element's type under `name` and moves the
    /// element to the copy, as one undo step. The copy's reference.
    pub fn duplicate_type_and_reassign(&mut self, table: &str, id: i64, name: &str) -> Result<TypeRef, Error> {
        self.one_step(|m| m.split_type(table, id, name))
    }

    // a plan applies its items inside its own transaction, which is then the one step
    fn one_step<T>(&mut self, f: impl FnOnce(&mut Model) -> Result<T, Error>) -> Result<T, Error> {
        if self.db.is_autocommit() {
            self.atomic("elem_type_split", f)
        } else {
            f(self)
        }
    }

    fn split_type(&mut self, table: &str, id: i64, name: &str) -> Result<TypeRef, Error> {
        let Some(t) = self.elem_type_ref(table, id)? else {
            return unsupported(table, "new type", "this kind has no types");
        };
        let new = self.duplicate_type_ref(t, name)?;
        if table == "opening" {
            self.set_opening_component_type(id, new.id)?;
        } else {
            self.set_instances_type(table, &[id], new)?;
        }
        Ok(new)
    }

    /// Sets parameter `name` of element `id` from text in SI units. `scope` says which elements a
    /// type value reaches. A computed or column value is refused with the reason.
    pub fn elem_set(&mut self, table: &str, id: i64, name: &str, value: &str, scope: &Scope) -> Result<(), Error> {
        let rows = self.elem_params(table, id)?;
        // a family parameter answers to its identifier too
        let labelled = || -> Option<String> {
            let c = self.family_comp(table, id).ok()??;
            let f = self.family(self.comp_family_id(self.component(c).ok()?.ctype).ok()?).ok()?;
            f.param_shown(name).map(|p| f.label(&p.name).to_string())
        };
        let found = rows.iter().find(|r| r.name == name).or_else(|| {
            let n = labelled()?;
            rows.iter().find(|r| r.name == n)
        });
        let Some(row) = found else {
            return Err(Error::Invalid(format!("{table} {id} has no parameter '{name}'")));
        };
        match row.origin {
            Origin::Type => {
                let v = value.trim();
                let types = self.elem_type_options(table, id)?;
                let t = types
                    .iter()
                    .find(|t| t.name == v || v.parse::<i64>().ok() == Some(t.r.id))
                    .ok_or_else(|| Error::Invalid(format!("no type '{v}' for {table} {id}")))?;
                self.elem_set_type(table, id, t.r.id)
            }
            Origin::Column | Origin::Native => unsupported(table, "set", &format!("'{name}' is edited by the {table} tools")),
            Origin::Family if row.formula => Err(Error::Invalid(format!(
                "'{name}' is computed by a family formula; change the parameters it reads"
            ))),
            Origin::Family => {
                let comp = self.family_comp(table, id)?.expect("family row has a component");
                let spec = self.component(comp)?;
                let f = self.family(self.comp_family_id(spec.ctype)?)?;
                let p = f
                    .param_shown(name)
                    .ok_or_else(|| Error::Invalid(format!("family {} has no parameter '{name}'", f.name)))?;
                let name = p.name.as_str();
                let v = family_value(p.kind, value)?;
                if p.instance {
                    let mut s: CompSpec = spec;
                    put(&mut s.values, name, v);
                    return self.mep_update_device(comp, &s);
                }
                self.scoped(table, id, scope, move |m, ctype| {
                    let ctype = match ctype {
                        Some(t) => t,
                        None => m.component(comp)?.ctype,
                    };
                    let mut vals = m.comp_type_values(ctype)?;
                    put(&mut vals, name, v);
                    m.set_comp_type_values(ctype, &vals)
                })
            }
            Origin::Project(pid) => {
                let d = self
                    .params()?
                    .into_iter()
                    .find(|d| d.id == pid)
                    .ok_or_else(|| Error::Invalid(format!("no parameter {pid}")))?;
                let pv = if value.trim().is_empty() { None } else { Some(parse_value(d.spec.ptype, value)?) };
                if !d.spec.per_type {
                    return self.set_param_values(&[ParamSet { param: pid, kind: table.into(), id, value: pv }]);
                }
                let table_s = table.to_string();
                self.scoped(table, id, scope, move |m, ty| {
                    let (tk, tid) = match ty {
                        Some(t) => (type_table_of(&table_s)?, t),
                        None => type_of(&m.db, &table_s, id)?
                            .ok_or_else(|| Error::Invalid(format!("{table_s} {id} has no type")))?,
                    };
                    m.set_param_values(&[ParamSet { param: pid, kind: tk.into(), id: tid, value: pv }])
                })
            }
        }
    }

    /// Runs a write of a type value by scope; `write` gets the new type id for `NewType`, else
    /// `None` (the element's current type).
    fn scoped(
        &mut self,
        table: &str,
        id: i64,
        scope: &Scope,
        write: impl FnOnce(&mut Model, Option<i64>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match scope {
            Scope::All => write(self, None),
            Scope::Auto => {
                let users = self.elem_type_users(table, id)?;
                if users > 1 {
                    let t = self.elem_type_ref(table, id)?.expect("a shared type");
                    let name = self.type_info(t)?.map(|i| i.name).unwrap_or_default();
                    return Err(Error::SharedType { name, users });
                }
                write(self, None)
            }
            Scope::NewType(name) => self.one_step(|m| {
                let t = m.split_type(table, id, name)?;
                write(m, Some(t.id))
            }),
        }
    }

    /// Opens the family of element `id` by parts in place (`family_inplace`); the kinds without
    /// a family refuse.
    pub fn elem_edit_parts(&mut self, table: &str, id: i64) -> Result<InPlace, Error> {
        match self.family_comp(table, id)? {
            Some(c) => self.family_edit_begin(c),
            None => unsupported(table, "edit family by parts", "this kind has no family"),
        }
    }
}

fn type_table_of(table: &str) -> Result<&'static str, Error> {
    TYPE_OF
        .iter()
        .find(|t| t.0 == table)
        .map(|t| t.1)
        .ok_or_else(|| Error::Invalid(format!("{table} has no type parameters")))
}

fn decl_kind(decl: &str) -> &'static str {
    let d = decl.to_ascii_uppercase();
    if d.contains("INT") {
        "int"
    } else if d.contains("REAL") || d.contains("FLOA") || d.contains("DOUB") {
        "number"
    } else {
        "text"
    }
}

#[cfg(test)]
#[path = "elem_api_tests.rs"]
mod tests;
