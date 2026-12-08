// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The model as an IDS sees it: per element the IFC class, attributes, property sets, codes,
//! materials and containers its IFC export gives it. The element rows of the ERP export are the
//! one source of class, name, storey and codes. Properties `Set.Name` go to set `Set`, others to
//! `Properties`, as the IFC export writes them; quantities go to `Qto_<Class>BaseQuantities`.

use std::collections::HashMap;

use ddc_model::{ElKey, Error, Model, CLASSIFICATION_PREFIX};

use crate::elements_parquet::{collect, ElementRow};

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub set: String,
    pub name: String,
    pub value: String,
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
    pub attrs: Vec<(String, String)>,
    pub props: Vec<Prop>,
    /// (system, code).
    pub classes: Vec<(String, String)>,
    pub materials: Vec<String>,
    pub parts: Vec<Part>,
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

fn text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(if *b { "TRUE" } else { "FALSE" }.into()),
        _ => None,
    }
}

/// One element row as IDS facts; `extra` are project parameters as (name, value).
pub fn of_row(key: ElKey, r: &ElementRow, extra: &[(String, String)]) -> Elem {
    let mut e = Elem {
        key,
        label: if r.name.is_empty() { r.element_type.clone() } else { r.name.clone() },
        entity: r.ifc_class.to_ascii_uppercase(),
        ..Default::default()
    };
    if !r.name.is_empty() {
        e.attrs.push(("Name".into(), r.name.clone()));
    }
    let mut kv: Vec<(String, String)> = vec![];
    if let Some(p) = r.props.as_deref() {
        if let Ok(serde_json::Value::Object(o)) = serde_json::from_str::<serde_json::Value>(p) {
            kv.extend(o.iter().filter_map(|(k, v)| Some((k.clone(), text(v)?))));
        }
    }
    kv.extend(extra.iter().cloned());
    for (k, v) in kv {
        if let Some(sys) = k.strip_prefix(CLASSIFICATION_PREFIX) {
            if !e.classes.iter().any(|c| c.0 == sys && c.1 == v) {
                e.classes.push((sys.to_string(), v));
            }
            continue;
        }
        match k.as_str() {
            "Description" | "ObjectType" | "Tag" | "LongName" => e.attrs.push((k.clone(), v.clone())),
            "PredefinedType" => e.predefined = Some(v.to_ascii_uppercase()),
            _ => {}
        }
        let (set, name) = split(&k);
        if !e.props.iter().any(|p| p.set == set && p.name == name) {
            e.props.push(Prop { set, name, value: v });
        }
    }
    let qto = format!("Qto_{}BaseQuantities", r.ifc_class.strip_prefix("Ifc").unwrap_or(&r.ifc_class));
    for (n, v) in [
        ("Length", r.length_m),
        ("NetArea", r.area_m2),
        ("GrossArea", r.area_gross_m2),
        ("NetVolume", r.volume_m3),
        ("GrossVolume", r.volume_gross_m3),
        ("NetWeight", r.weight_kg),
    ] {
        if let Some(v) = v {
            e.props.push(Prop { set: qto.clone(), name: n.into(), value: v.to_string() });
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

/// Every element of the model as IDS facts. The model is left as it was: element keys the
/// rows need are minted in a trial that is rolled back.
pub fn of_model(m: &mut Model) -> Result<Vec<Elem>, String> {
    m.trial(|m| {
        let rows = collect(m, &Default::default()).map_err(Error::Invalid)?.rows;
        let by_key: HashMap<String, ElKey> =
            m.element_keys()?.into_iter().map(|((t, id), k)| (k, (t, id))).collect();
        let defs: Vec<_> = m
            .params()?
            .into_iter()
            .filter(|d| !d.spec.name.starts_with(CLASSIFICATION_PREFIX))
            .collect();
        let mats = layers(m)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let Some(key) = by_key.get(&r.key) else { continue };
            let mut extra = vec![];
            for d in &defs {
                if let Some(v) = m.param_value_of(d, &key.0, key.1)? {
                    let t = v.text();
                    if !t.trim().is_empty() {
                        extra.push((d.spec.name.clone(), t));
                    }
                }
            }
            let mut e = of_row(key.clone(), r, &extra);
            for mat in mats.get(key).into_iter().flatten() {
                if !e.materials.contains(mat) {
                    e.materials.push(mat.clone());
                }
            }
            out.push(e);
        }
        Ok(out)
    })
    .map_err(|e| e.to_string())
}
