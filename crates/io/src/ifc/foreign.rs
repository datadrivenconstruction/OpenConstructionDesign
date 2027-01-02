// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Source entities the model has no row for, and the relations that reach them: a second
//! IfcSite, a chimney without a body, a roof that only aggregates slabs, a system, a spatial
//! zone, the project library, the classification of the building, the site or space an element
//! is contained in. The importer keeps each one as a [`Unit`] in `ifc_foreign`; the exporter
//! writes the units back under their GlobalIds, beside what the model writes itself.
//!
//! A unit is STEP text with three kinds of token in place of references: `#G<GlobalId>` an
//! object of the file, `#L<n>` entity n of the unit's own `ents` (property sets, classification
//! references), `#P` the placement made from `frame`.

use rusqlite::{params, Connection};
use serde_json::{json, Value as J};

use super::reader::Value;
use super::step::{real, text};

pub(crate) const ASSEMBLY: &str = "IFCELEMENTASSEMBLY";
pub(crate) const ASSEMBLY_TYPE: &str = "IFCELEMENTASSEMBLYTYPE";

/// Classes the importer keeps when the model made nothing of them.
pub(crate) const CLASSES: &[&str] = &[
    "IFCSITE",
    "IFCCHIMNEY",
    "IFCCHIMNEYTYPE",
    "IFCROOF",
    "IFCROOFTYPE",
    "IFCSPATIALZONE",
    "IFCSPATIALZONETYPE",
    "IFCDISTRIBUTIONSYSTEM",
    "IFCSYSTEM",
    "IFCPROJECTLIBRARY",
    // only one without parts, see `import::foreign`: parts become elements of their own
    ASSEMBLY,
    ASSEMBLY_TYPE,
    // IFC4X3 facilities and their parts: the model has levels only
    "IFCFACILITY",
    "IFCFACILITYPARTCOMMON",
    "IFCBRIDGE",
    "IFCBRIDGEPART",
    "IFCROAD",
    "IFCROADPART",
    "IFCRAILWAY",
    "IFCRAILWAYPART",
    "IFCMARINEFACILITY",
    "IFCMARINEPART",
];

/// One kept entity of a file, or one kept relation with what it needs.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Unit {
    /// GlobalId of the entity or of the relation.
    pub key: String,
    pub entity: bool,
    pub class: String,
    /// Arguments after GlobalId and OwnerHistory, as STEP text with tokens.
    pub args: Vec<String>,
    /// World placement of an entity: origin, x axis, z axis (metres).
    pub frame: Option<[f64; 9]>,
    /// Entities the unit refers to as `#L<n>` (n from 1): class and all arguments as text.
    pub ents: Vec<(String, Vec<String>)>,
}

impl Unit {
    pub fn to_json(&self) -> String {
        json!({
            "key": self.key,
            "entity": self.entity,
            "class": self.class,
            "args": self.args,
            "frame": self.frame.map(|f| f.to_vec()),
            "ents": self.ents.iter().map(|(c, a)| json!([c, a])).collect::<Vec<_>>(),
        })
        .to_string()
    }

    pub fn from_json(s: &str) -> Option<Unit> {
        let j: J = serde_json::from_str(s).ok()?;
        let strs = |v: &J| -> Option<Vec<String>> {
            v.as_array()?.iter().map(|x| x.as_str().map(str::to_string)).collect()
        };
        let frame = match j.get("frame") {
            Some(J::Array(a)) if a.len() == 9 => {
                let mut f = [0.0; 9];
                for (i, x) in a.iter().enumerate() {
                    f[i] = x.as_f64()?;
                }
                Some(f)
            }
            _ => None,
        };
        let ents = j
            .get("ents")?
            .as_array()?
            .iter()
            .map(|e| {
                let a = e.as_array()?;
                Some((a.first()?.as_str()?.to_string(), strs(a.get(1)?)?))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Unit {
            key: j.get("key")?.as_str()?.to_string(),
            entity: j.get("entity")?.as_bool()?,
            class: j.get("class")?.as_str()?.to_string(),
            args: strs(j.get("args")?)?,
            frame,
            ents,
        })
    }
}

/// The units of `source`, replacing what an earlier import of it left; undo brings that back.
pub(crate) fn store(
    db: &Connection,
    snaps: &mut ddc_model::Snapshots,
    source: &str,
    units: &[Unit],
) -> Result<(), ddc_model::Error> {
    let old: Vec<i64> = {
        let mut st = db.prepare("SELECT rowid, key, body FROM ifc_foreign WHERE source=?1 ORDER BY rowid")?;
        let mut rows = st.query([source])?;
        let mut ids = vec![];
        let mut same = true;
        while let Some(r) = rows.next()? {
            let (key, body): (String, String) = (r.get(1)?, r.get(2)?);
            same = same && units.get(ids.len()).is_some_and(|u| u.key == key && u.to_json() == body);
            ids.push(r.get(0)?);
        }
        if same && ids.len() == units.len() {
            return Ok(());
        }
        ids
    };
    snaps.watermark(db, "ifc_foreign")?;
    for row in old {
        snaps.save(db, "ifc_foreign", "rowid", row)?;
    }
    db.execute("DELETE FROM ifc_foreign WHERE source=?1", [source])?;
    for u in units {
        db.execute(
            "INSERT OR REPLACE INTO ifc_foreign(source,key,kind,body) VALUES (?1,?2,?3,?4)",
            params![source, u.key, if u.entity { "entity" } else { "rel" }, u.to_json()],
        )?;
    }
    Ok(())
}

/// Every kept unit: entities first, then the relations that need them.
pub(crate) fn load(db: &Connection) -> Vec<Unit> {
    let Ok(mut st) = db.prepare("SELECT body FROM ifc_foreign ORDER BY kind, rowid") else {
        return vec![];
    };
    let rows = st.query_map([], |r| r.get::<_, String>(0));
    rows.into_iter().flatten().flatten().filter_map(|b| Unit::from_json(&b)).collect()
}

/// STEP text of `v` for a unit. `map` gives the token of a reference (None: the reference is
/// not kept: `$`, or left out of a list). `k` scales lengths, areas and volumes to SI.
pub(crate) fn ser(v: &Value, map: &mut dyn FnMut(u32) -> Option<String>, k: [f64; 3]) -> String {
    match v {
        Value::Null => "$".into(),
        Value::Derived => "*".into(),
        Value::Int(i) => i.to_string(),
        Value::Real(x) => real(*x),
        Value::Str(s) => text(s),
        Value::Enum(e) => format!(".{e}."),
        Value::Binary(b) => format!("\"{b}\""),
        Value::Ref(r) => map(*r).unwrap_or_else(|| "$".into()),
        Value::List(l) => {
            let items: Vec<String> = l
                .iter()
                .filter_map(|x| match x {
                    Value::Ref(r) => map(*r),
                    x => Some(ser(x, map, k)),
                })
                .collect();
            if items.is_empty() && !l.is_empty() {
                "$".into()
            } else {
                format!("({})", items.join(","))
            }
        }
        Value::Typed(n, a) => {
            let f = match n.as_str() {
                "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => k[0],
                "IFCAREAMEASURE" => k[1],
                "IFCVOLUMEMEASURE" => k[2],
                _ => 1.0,
            };
            let items: Vec<String> = a
                .iter()
                .map(|x| match x {
                    Value::Real(x) if f != 1.0 => real(x * f),
                    Value::Int(i) if f != 1.0 => real(*i as f64 * f),
                    x => ser(x, map, k),
                })
                .collect();
            format!("{n}({})", items.join(","))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_survives_its_json() {
        let u = Unit {
            key: "k".into(),
            entity: true,
            class: "IFCSITE".into(),
            args: vec!["'a'".into(), "#P".into()],
            frame: Some([1.0, 2.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
            ents: vec![("IFCPROPERTYSET".into(), vec!["'g'".into(), "$".into()])],
        };
        assert_eq!(Unit::from_json(&u.to_json()), Some(u));
    }

    #[test]
    fn measures_are_scaled_and_dropped_refs_leave_lists() {
        let v = Value::List(vec![Value::Ref(1), Value::Ref(2)]);
        let mut keep = |r: u32| (r == 2).then(|| "#L2".to_string());
        assert_eq!(ser(&v, &mut keep, [1.0; 3]), "(#L2)");
        let m = Value::Typed("IFCLENGTHMEASURE".into(), vec![Value::Real(300.0)]);
        assert_eq!(ser(&m, &mut |_| None, [0.5, 1.0, 1.0]), "IFCLENGTHMEASURE(150.)");
    }
}

/// A class of the structural analysis domain (members, loads, load groups, reactions).
pub(crate) fn is_structural(class: &str) -> bool {
    class.starts_with("IFCSTRUCTURAL")
}

/// The units a file of `schema` can hold: an entity of a class the schema lacks is left out, and
/// so are the relations that reach it.
pub(crate) fn for_schema(units: &[Unit], schema: super::IfcSchema) -> Vec<Unit> {
    let fits = |c: &str| !matches!(super::schema_spec::attrs(c, schema.column()), Some(None));
    // IFC2X3 has other attribute lists for loads and no load case
    let loads = |c: &str| is_structural(c) && schema == super::IfcSchema::Ifc2x3;
    units.iter().filter(|u| !u.entity || (fits(&u.class) && !loads(&u.class))).cloned().collect()
}
