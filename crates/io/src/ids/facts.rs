// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The model as an IDS sees it: per element the IFC class, attributes, property sets, codes,
//! materials and containers its IFC export gives it. The element rows of the ERP export are the
//! one source of class, name, storey and codes. Properties `Set.Name` go to set `Set`, others to
//! `Properties`, as the IFC export writes them. Quantities are read out of the IFC4 file the
//! export writes, so a model cannot pass here on a quantity another checker does not find; for a
//! specification of IFC2X3 alone under the names that schema gives them ([`in_ifc2x3`]).

use std::collections::{HashMap, HashSet};

use ddc_model::{ElKey, Error, Model, CLASSIFICATION_PREFIX};

use crate::elements_parquet::{collect, ElementRow};

use super::ifcfacts::{is_qto, quantities, Said};

/// How a value is typed in the source: IDS compares by it (numbers within a tolerance, integers
/// as integers, booleans as `true`/`false`, text exactly).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Text,
    Real,
    Int,
    Bool,
    /// An object, list or other value that has no text: present, but never equal to anything.
    Object,
}

/// One value with its type.
#[derive(Clone, Debug, PartialEq)]
pub struct Fv {
    pub text: String,
    pub kind: Kind,
}

impl Fv {
    pub fn new(text: impl Into<String>, kind: Kind) -> Fv {
        Fv { text: text.into(), kind }
    }
    /// Present: a value of an element is there when it is not empty (an empty string is none).
    pub fn is_set(&self) -> bool {
        self.kind == Kind::Object || !self.text.trim().is_empty()
    }
}

/// A property (or quantity) with every value it holds: one for a single value, several for an
/// enumeration, list, table or bounded value; a match on any of them counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub set: String,
    pub name: String,
    pub vals: Vec<Fv>,
    /// IFC measure or value type in upper case (`IFCLABEL`); empty when the source has none.
    pub dtype: String,
}

impl Prop {
    pub fn text(set: &str, name: &str, value: &str) -> Prop {
        Prop { set: set.into(), name: name.into(), vals: vec![Fv::new(value, Kind::Text)], dtype: String::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub name: String,
    pub val: Fv,
}

/// A container of the element: `IFCBUILDINGSTOREY` named `L1` through a relation.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub entity: String,
    pub predefined: Option<String>,
    pub relation: &'static str,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Elem {
    pub key: ElKey,
    pub label: String,
    /// Upper case, as IDS names entities: `IFCWALL`.
    pub entity: String,
    pub predefined: Option<String>,
    /// The enumeration word as written (`USERDEFINED`) when `predefined` is the user-defined type.
    pub predefined_raw: Option<String>,
    pub attrs: Vec<Attr>,
    pub props: Vec<Prop>,
    /// Names of the property and quantity sets the element has, also those without a value.
    pub sets: Vec<String>,
    /// (system, code).
    pub classes: Vec<(String, String)>,
    pub materials: Vec<String>,
    pub parts: Vec<Part>,
    /// (set, name) of the quantities only the parts of this element state, as those of a truss.
    pub on_parts: Vec<(String, String)>,
    /// The export of a part failed and the file states no quantity of this element.
    pub unread: bool,
    /// Its quantity sets keep their `Qto_` names in IFC2X3.
    pub qto_kept: bool,
    /// Facts of the editor's model: IFC names are matched without case and classification
    /// systems loosely (`Uniclass 2015` finds `Uniclass`). Facts read from an IFC file are strict.
    pub loose: bool,
}

pub const CONTAINED: &str = "IFCRELCONTAINEDINSPATIALSTRUCTURE";
pub const AGGREGATES: &str = "IFCRELAGGREGATES";

/// `Height [mm]` -> `Height`: the unit stays with the value, not the name.
fn bare(name: &str) -> &str {
    match name.rfind(" [") {
        Some(i) if name.ends_with(']') => &name[..i],
        _ => name,
    }
}

fn split(key: &str) -> (String, String) {
    match key.split_once('.') {
        Some((s, n)) if !s.is_empty() && !n.is_empty() => (s.to_string(), bare(n).to_string()),
        _ => ("Properties".to_string(), bare(key).to_string()),
    }
}

fn text(v: &serde_json::Value) -> Option<Fv> {
    match v {
        serde_json::Value::String(s) => Some(Fv::new(s.clone(), Kind::Text)),
        serde_json::Value::Number(n) => Some(Fv::new(n.to_string(), if n.is_i64() { Kind::Int } else { Kind::Real })),
        serde_json::Value::Bool(b) => Some(Fv::new(if *b { "true" } else { "false" }, Kind::Bool)),
        _ => None,
    }
}

/// One element row as IDS facts; `extra` are project parameters as (name, value).
pub fn of_row(key: ElKey, r: &ElementRow, extra: &[(String, Fv)]) -> Elem {
    let mut e = Elem {
        key,
        label: if r.name.is_empty() { r.element_type.clone() } else { r.name.clone() },
        entity: r.ifc_class.to_ascii_uppercase(),
        loose: true,
        ..Default::default()
    };
    if !r.name.is_empty() {
        e.attrs.push(Attr { name: "Name".into(), val: Fv::new(r.name.clone(), Kind::Text) });
    }
    let mut kv: Vec<(String, Fv)> = vec![];
    if let Some(p) = r.props.as_deref() {
        if let Ok(serde_json::Value::Object(o)) = serde_json::from_str::<serde_json::Value>(p) {
            kv.extend(o.iter().filter_map(|(k, v)| Some((k.clone(), text(v)?))));
        }
    }
    kv.extend(extra.iter().cloned());
    for (k, v) in kv {
        if let Some(sys) = k.strip_prefix(CLASSIFICATION_PREFIX) {
            if !e.classes.iter().any(|c| c.0 == sys && c.1 == v.text) {
                e.classes.push((sys.to_string(), v.text));
            }
            continue;
        }
        match k.as_str() {
            "Description" | "ObjectType" | "Tag" | "LongName" => e.attrs.push(Attr { name: k.clone(), val: v.clone() }),
            "PredefinedType" => e.predefined = Some(v.text.to_ascii_uppercase()),
            _ => {}
        }
        let (set, name) = split(&k);
        if !e.props.iter().any(|p| p.set == set && p.name == name) {
            e.props.push(Prop { set, name, vals: vec![v], dtype: String::new() });
        }
    }
    if let Some(m) = r.material.as_ref().filter(|m| !m.trim().is_empty()) {
        e.materials.push(m.clone());
    }
    // a space is aggregated by its storey, an element contained in it; both lie in the building
    let rel = if e.entity == "IFCSPACE" { AGGREGATES } else { CONTAINED };
    if let Some(s) = &r.storey {
        e.parts.push(Part { entity: "IFCBUILDINGSTOREY".into(), predefined: None, relation: rel, name: s.clone() });
        for up in ["IFCBUILDING", "IFCSITE", "IFCPROJECT"] {
            e.parts.push(Part { entity: up.into(), predefined: None, relation: rel, name: String::new() });
        }
    }
    e
}

/// Layer materials of walls and slabs: IFC writes the whole layer set, the row only the thickest.
fn layers(m: &Model) -> Result<HashMap<(String, i64), Vec<String>>, Error> {
    let mut out: HashMap<(String, i64), Vec<String>> = HashMap::new();
    let q = [
        ("wall", "SELECT w.id, l.material FROM wall w JOIN wall_type_layer l ON l.wtype=w.wtype ORDER BY w.id, l.pos"),
        ("slab", "SELECT s.id, l.material FROM slab s JOIN slab_type_layer l ON l.stype=s.stype ORDER BY s.id, l.pos"),
    ];
    for (t, sql) in q {
        let Ok(mut st) = m.sql().prepare(sql) else { continue };
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))?;
        for row in rows {
            let (id, mat) = row?;
            if let Some(mat) = mat.filter(|x| !x.trim().is_empty()) {
                let v = out.entry((t.to_string(), id)).or_default();
                if !v.contains(&mat) {
                    v.push(mat);
                }
            }
        }
    }
    Ok(out)
}

/// The model as its IFC export writes it, and the entities of each row.
pub(super) struct Written(crate::ifc::RowsFile);

impl Written {
    /// A failed export leaves an empty file that says why; only a cancel is an error.
    pub fn of(m: &Model) -> Result<Self, String> {
        match crate::ifc::export_with_rows(m) {
            Ok(f) => Ok(Written(f)),
            Err(e) if ddc_geom::cancel::requested() => Err(e),
            Err(e) => Ok(Written(crate::ifc::RowsFile { text: String::new(), rows: Default::default(), lost: vec![e] })),
        }
    }

    pub fn read(self) -> Exported {
        let crate::ifc::RowsFile { text, rows, mut lost } = self.0;
        let said = if text.is_empty() {
            HashMap::new()
        } else {
            let wanted: HashSet<&str> = rows.values().flatten().map(String::as_str).collect();
            quantities(text.as_bytes(), &wanted).unwrap_or_else(|e| {
                lost.push(e);
                HashMap::new()
            })
        };
        Exported { rows, said, lost }
    }
}

/// What the exported file states as quantities of each row.
pub(super) struct Exported {
    rows: crate::ifc::RowGuids,
    /// By GlobalId.
    said: HashMap<String, Said>,
    /// Parts of the export that failed, with the reason.
    pub lost: Vec<String>,
}

impl Exported {
    /// The quantities of `e` as the file has them, and none it does not have. Of several entities
    /// only those of its own class count: a truss is not one of its members.
    fn give(&self, e: &mut Elem) {
        let mut props: Vec<Prop> = vec![];
        let of: Vec<_> = self.rows.get(&e.key).into_iter().flatten().filter_map(|g| self.said.get(g)).collect();
        for said in &of {
            e.on_parts.extend(said.on_parts.iter().cloned());
            if of.len() > 1 && said.entity != e.entity {
                continue;
            }
            for p in &said.props {
                if !props.contains(p) {
                    props.push(p.clone());
                }
            }
        }
        // an element the file has was exported, with quantities or without
        e.unread = of.is_empty() && !self.lost.is_empty();
        // sets of the source file, and those beside a BaseQuantities set, are not renamed
        e.qto_kept = e.props.iter().any(|p| is_qto(&p.set)) || props.iter().any(|p| p.set == BASE);
        e.props.retain(|p| !is_qto(&p.set) && !props.iter().any(|q| q.set == p.set));
        e.props.extend(props);
    }
}

/// The name IFC2X3 has for every quantity set.
const BASE: &str = "BaseQuantities";

/// The elements as an IFC2X3 export names their quantity sets; IFC4X3 has the names of IFC4.
pub(super) fn in_ifc2x3(elems: &[Elem]) -> Vec<Elem> {
    let rename = |s: &mut String| {
        if is_qto(s) {
            *s = BASE.to_string();
        }
    };
    let mut out = elems.to_vec();
    for e in out.iter_mut().filter(|e| !e.qto_kept) {
        e.props.iter_mut().for_each(|p| rename(&mut p.set));
        e.sets.iter_mut().for_each(rename);
        e.on_parts.iter_mut().for_each(|p| rename(&mut p.0));
    }
    out
}

/// Elements between two looks at the clock and the cancel.
const CHUNK: usize = 256;

/// Every element of the model as IDS facts, the quantities out of `exported`. The model is left as
/// it was: element keys the rows need are minted in a trial that is rolled back. The rows are
/// collected in one step, then `tell` hears how many elements are done.
pub(super) async fn of_model(m: &mut Model, exported: Option<&Exported>, tell: &dyn Fn(usize, usize)) -> Result<Vec<Elem>, String> {
    let (rows, by_key) = m
        .trial(|m| {
            let rows = collect(m, &Default::default()).map_err(Error::Invalid)?.rows;
            let by_key: HashMap<String, ElKey> =
                m.element_keys()?.into_iter().map(|((t, id), k)| (k, (t, id))).collect();
            Ok((rows, by_key))
        })
        .map_err(|e| e.to_string())?;
    let say = |e: Error| e.to_string();
    let defs: Vec<_> =
        m.params().map_err(say)?.into_iter().filter(|d| !d.spec.name.starts_with(CLASSIFICATION_PREFIX)).collect();
    let mats = layers(m).map_err(say)?;
    let mut out = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        if i % CHUNK == 0 {
            super::eval::stop()?;
            tell(i, rows.len());
            crate::sheets::pause().await;
        }
        let Some(key) = by_key.get(&r.key) else { continue };
        let mut extra = vec![];
        for d in &defs {
            if let Some(v) = m.param_value_of(d, &key.0, key.1).map_err(say)? {
                let t = v.text();
                if !t.trim().is_empty() {
                    extra.push((d.spec.name.clone(), Fv::new(t, Kind::Text)));
                }
            }
        }
        let mut e = of_row(key.clone(), r, &extra);
        if let Some(x) = exported {
            x.give(&mut e);
        }
        for mat in mats.get(key).into_iter().flatten() {
            if !e.materials.contains(mat) {
                e.materials.push(mat.clone());
            }
        }
        out.push(e);
    }
    Ok(out)
}
