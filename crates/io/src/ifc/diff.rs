// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Normalized comparison of two IFC files by GlobalId: class, attributes, property sets,
//! quantity sets, classification references, relations, placements and representation kinds.
//! Entity numbers, owner history, relation GlobalIds and geometry details are not compared.
//! Used by the round-trip tests and by `ddc ifc-diff`.

use ddc_geom::pm::Pm;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{json, Value as J};

use super::import::{file_units, Units};
use super::reader::{StepFile, Value};
use super::step::is_global_id;

/// What part of an object differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Class,
    Attribute,
    Pset,
    Qto,
    Classification,
    Relation,
    Placement,
    Representation,
}

impl Field {
    pub fn name(self) -> &'static str {
        match self {
            Field::Class => "class",
            Field::Attribute => "attribute",
            Field::Pset => "pset",
            Field::Qto => "qto",
            Field::Classification => "classification",
            Field::Relation => "relation",
            Field::Placement => "placement",
            Field::Representation => "representation",
        }
    }
}

/// One difference of an object present in both files; `a`/`b` is None where the key is absent.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub guid: String,
    pub class: String,
    pub field: Field,
    pub key: String,
    pub a: Option<String>,
    pub b: Option<String>,
}

/// Object only in one file.
#[derive(Clone, Debug, PartialEq)]
pub struct Only {
    pub guid: String,
    pub class: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct IfcDiff {
    pub objects_a: usize,
    pub objects_b: usize,
    /// In b, not in a.
    pub added: Vec<Only>,
    /// In a, not in b.
    pub removed: Vec<Only>,
    pub changed: Vec<Change>,
}

/// Tolerances of [`compare_with`].
#[derive(Clone, Debug)]
pub struct DiffOptions {
    /// Placement origins, in metres (lengths, areas, volumes and angles are compared in SI).
    pub place_tol: f64,
    /// Placement axes (unit vectors).
    pub axis_tol: f64,
    /// Significant digits of real values in attributes and properties.
    pub digits: usize,
    /// Property and quantity sets left out of the comparison (by set name).
    pub ignore_sets: Vec<String>,
}

impl Default for DiffOptions {
    fn default() -> Self {
        DiffOptions { place_tol: 1e-3, axis_tol: 1e-4, digits: 6, ignore_sets: vec![] }
    }
}

impl IfcDiff {
    /// Same objects with the same data.
    pub fn lossless(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    /// Changes per field name.
    pub fn counts(&self) -> BTreeMap<&'static str, usize> {
        let mut c = BTreeMap::new();
        for x in &self.changed {
            *c.entry(x.field.name()).or_insert(0) += 1;
        }
        c
    }

    pub fn to_json(&self) -> J {
        let only = |v: &[Only]| -> J {
            v.iter()
                .map(|o| json!({"guid": o.guid, "class": o.class, "name": o.name}))
                .collect()
        };
        let changed_objects: BTreeSet<&str> = self.changed.iter().map(|c| c.guid.as_str()).collect();
        json!({
            "lossless": self.lossless(),
            "summary": {
                "objects_a": self.objects_a,
                "objects_b": self.objects_b,
                "added": self.added.len(),
                "removed": self.removed.len(),
                "changed_objects": changed_objects.len(),
                "changes": self.counts(),
            },
            "added": only(&self.added),
            "removed": only(&self.removed),
            "changed": self.changed.iter().map(|c| json!({
                "guid": c.guid, "class": c.class, "field": c.field.name(),
                "key": c.key, "a": c.a, "b": c.b,
            })).collect::<J>(),
        })
    }
}

impl fmt::Display for IfcDiff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "objects a {} b {}: added {}, removed {}, changes {}{}",
            self.objects_a,
            self.objects_b,
            self.added.len(),
            self.removed.len(),
            self.changed.len(),
            if self.lossless() { " (lossless)" } else { "" }
        )?;
        for o in &self.added {
            writeln!(f, "+ {} {} {}", o.guid, o.class, o.name.as_deref().unwrap_or(""))?;
        }
        for o in &self.removed {
            writeln!(f, "- {} {} {}", o.guid, o.class, o.name.as_deref().unwrap_or(""))?;
        }
        for c in &self.changed {
            let v = |x: &Option<String>| x.clone().unwrap_or_else(|| "(none)".into());
            writeln!(
                f,
                "~ {} {} {} {}: {} -> {}",
                c.guid,
                c.class,
                c.field.name(),
                c.key,
                v(&c.a),
                v(&c.b)
            )?;
        }
        Ok(())
    }
}

/// Compare two IFC (STEP) texts with the default tolerances.
pub fn compare(a: &str, b: &str) -> Result<IfcDiff, String> {
    compare_with(a, b, &DiffOptions::default())
}

pub fn compare_with(a: &str, b: &str, o: &DiffOptions) -> Result<IfcDiff, String> {
    let fa = StepFile::parse_tolerant(a.as_bytes()).map_err(|e| format!("a: {e}"))?;
    let fb = StepFile::parse_tolerant(b.as_bytes()).map_err(|e| format!("b: {e}"))?;
    let (na, nb) = (Norm::of(&fa, o)?, Norm::of(&fb, o)?);
    let mut d = IfcDiff { objects_a: na.len(), objects_b: nb.len(), ..Default::default() };
    for (g, x) in &na {
        match nb.get(g) {
            None => d.removed.push(Only { guid: g.clone(), class: x.class.clone(), name: x.name() }),
            Some(y) => x.diff(y, g, o, &mut d.changed),
        }
    }
    for (g, y) in &nb {
        if !na.contains_key(g) {
            d.added.push(Only { guid: g.clone(), class: y.class.clone(), name: y.name() });
        }
    }
    Ok(d)
}

/// Normalized object.
#[derive(Default)]
struct Obj {
    class: String,
    attrs: BTreeMap<String, String>,
    psets: BTreeMap<String, String>,
    qtos: BTreeMap<String, String>,
    classes: BTreeSet<String>,
    rels: BTreeSet<String>,
    /// origin, x axis, z axis in world coordinates
    place: Option<[f64; 9]>,
}

impl Obj {
    fn name(&self) -> Option<String> {
        self.attrs.get("Name").cloned()
    }

    fn diff(&self, y: &Obj, g: &str, o: &DiffOptions, out: &mut Vec<Change>) {
        let mut ch = |field, key: &str, a: Option<&String>, b: Option<&String>| {
            out.push(Change {
                guid: g.to_string(),
                class: self.class.clone(),
                field,
                key: key.to_string(),
                a: a.cloned(),
                b: b.cloned(),
            })
        };
        if self.class != y.class {
            ch(Field::Class, "class", Some(&self.class), Some(&y.class));
        }
        for (field, ma, mb) in [
            (Field::Attribute, &self.attrs, &y.attrs),
            (Field::Pset, &self.psets, &y.psets),
            (Field::Qto, &self.qtos, &y.qtos),
        ] {
            let keys: BTreeSet<&String> = ma.keys().chain(mb.keys()).collect();
            for k in keys {
                let (a, b) = (ma.get(k), mb.get(k));
                if a != b {
                    let field = if k == "Representation" { Field::Representation } else { field };
                    ch(field, k, a, b);
                }
            }
        }
        for (field, sa, sb) in [
            (Field::Classification, &self.classes, &y.classes),
            (Field::Relation, &self.rels, &y.rels),
        ] {
            for k in sa.difference(sb) {
                ch(field, k.split_once('=').map_or(k.as_str(), |x| x.0), Some(k), None);
            }
            for k in sb.difference(sa) {
                ch(field, k.split_once('=').map_or(k.as_str(), |x| x.0), None, Some(k));
            }
        }
        let fmt = |p: &Option<[f64; 9]>| {
            p.map(|p| p.iter().map(|v| real(*v, o.digits)).collect::<Vec<_>>().join(","))
        };
        let same = match (&self.place, &y.place) {
            (None, None) => true,
            (Some(a), Some(b)) => (0..9).all(|i| {
                let tol = if i < 3 { o.place_tol } else { o.axis_tol };
                (a[i] - b[i]).abs() <= tol
            }),
            _ => false,
        };
        if !same {
            ch(Field::Placement, "placement", fmt(&self.place).as_ref(), fmt(&y.place).as_ref());
        }
    }
}

/// Real with `digits` significant digits, trailing zeros cut.
fn real(x: f64, digits: usize) -> String {
    if !x.is_finite() {
        return format!("{x}");
    }
    if x.abs() < 1e-9 {
        return "0".into();
    }
    let mag = x.abs().log10_p().floor() as i64;
    let dec = (digits as i64 - 1 - mag).clamp(0, 15) as usize;
    let s = format!("{x:.dec$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

struct Norm<'a> {
    f: &'a StepFile,
    o: &'a DiffOptions,
    /// entity -> GlobalId for compared objects
    rooted: BTreeMap<u32, String>,
    /// factors of the file units to SI
    u: Units,
}

/// Classes compared as part of the objects they are attached to, not by their own GlobalId.
fn attached(class: &str) -> bool {
    class.starts_with("IFCREL")
        || class.starts_with("IFCPROPERTY")
        || class == "IFCELEMENTQUANTITY"
        || class.ends_with("TEMPLATE")
}

impl<'a> Norm<'a> {
    fn of(f: &'a StepFile, o: &'a DiffOptions) -> Result<BTreeMap<String, Obj>, String> {
        let u = file_units(f).map_err(|e| e.to_string())?;
        let mut n = Norm { f, o, rooted: BTreeMap::new(), u };
        let mut objs: BTreeMap<String, Obj> = BTreeMap::new();
        let mut rels = vec![];
        for (id, class) in f.iter() {
            let Some(g) = f.str_at(id, 0).filter(|g| is_global_id(g)) else { continue };
            if class.starts_with("IFCREL") {
                rels.push(id);
            } else if !attached(class) {
                n.rooted.insert(id, g.to_string());
            }
        }
        for (id, g) in &n.rooted {
            objs.insert(g.clone(), n.object(*id));
        }
        for r in rels {
            n.relation(r, &mut objs);
        }
        Ok(objs)
    }

    fn object(&self, id: u32) -> Obj {
        let f = self.f;
        let class = f.type_of(id).unwrap_or_default().to_string();
        let args = f.args(id);
        let mut x = Obj { class, ..Default::default() };
        let last = args.len().saturating_sub(1);
        for (i, v) in args.iter().enumerate().skip(2) {
            let key = match i {
                2 => "Name".to_string(),
                3 => "Description".to_string(),
                _ if i == last && matches!(v, Value::Enum(_)) => "PredefinedType".to_string(),
                _ => format!("#{i}"),
            };
            if let Some(r) = v.as_ref() {
                match f.type_of(r) {
                    Some("IFCLOCALPLACEMENT") => x.place = self.placement(r, 0),
                    Some("IFCPRODUCTDEFINITIONSHAPE") => {
                        x.attrs.insert("Representation".into(), self.shapes(r));
                    }
                    // owner history, contexts, units: not object data
                    _ => {}
                }
                continue;
            }
            if let Value::List(l) = v {
                // a type's property sets are compared as its psets
                if l.iter().any(|e| e.as_ref().is_some_and(|r| self.is_set(r))) {
                    continue;
                }
            }
            if matches!(v, Value::Null) {
                continue;
            }
            x.attrs.insert(key, self.canon(v, 3));
        }
        if let Some(Value::List(l)) = args.get(5) {
            // IfcTypeObject.HasPropertySets
            for r in l.iter().filter_map(Value::as_ref) {
                self.set_into(r, &mut x);
            }
        }
        x
    }

    fn is_set(&self, r: u32) -> bool {
        matches!(self.f.type_of(r), Some("IFCPROPERTYSET" | "IFCELEMENTQUANTITY"))
    }

    fn shapes(&self, r: u32) -> String {
        let f = self.f;
        let mut v: Vec<String> = f
            .args(r)
            .get(2)
            .map(|l| l.refs())
            .unwrap_or_default()
            .into_iter()
            .map(|s| {
                let a = f.args(s);
                let t = |i: usize| a.get(i).and_then(Value::as_str).unwrap_or("").to_string();
                format!("{}:{}", t(1), t(2))
            })
            .collect();
        v.sort();
        v.join(" ")
    }

    fn placement(&self, lp: u32, depth: usize) -> Option<[f64; 9]> {
        let f = self.f;
        if depth > 64 || f.type_of(lp) != Some("IFCLOCALPLACEMENT") {
            return None;
        }
        let a = f.args(lp);
        let mut local = self.axis(a.get(1)?.as_ref()?)?;
        for v in &mut local[..3] {
            *v *= self.u.length;
        }
        let Some(parent) = a.first().and_then(Value::as_ref) else { return Some(local) };
        let p = self.placement(parent, depth + 1)?;
        let (o, x, z) = ([p[0], p[1], p[2]], [p[3], p[4], p[5]], [p[6], p[7], p[8]]);
        let y = cross(z, x);
        let m = |v: [f64; 3]| [0, 1, 2].map(|k| x[k] * v[0] + y[k] * v[1] + z[k] * v[2]);
        let lo = m([local[0], local[1], local[2]]);
        let lx = m([local[3], local[4], local[5]]);
        let lz = m([local[6], local[7], local[8]]);
        Some([
            o[0] + lo[0], o[1] + lo[1], o[2] + lo[2],
            lx[0], lx[1], lx[2], lz[0], lz[1], lz[2],
        ])
    }

    fn axis(&self, ap: u32) -> Option<[f64; 9]> {
        let f = self.f;
        let a = f.args(ap);
        let three = f.type_of(ap) == Some("IFCAXIS2PLACEMENT3D");
        let pt = self.coords(a.first()?.as_ref()?);
        let c = |i: usize| pt.get(i).copied().unwrap_or(0.0);
        let o = [c(0), c(1), c(2)];
        let dir = |i: usize| a.get(i).and_then(Value::as_ref).map(|r| self.coords(r));
        let (z, rx) = if three { (dir(1), dir(2)) } else { (None, dir(1)) };
        let v3 = |v: Vec<f64>| [v[0], v.get(1).copied().unwrap_or(0.0), v.get(2).copied().unwrap_or(0.0)];
        let z = unit(z.filter(|v| !v.is_empty()).map(v3).unwrap_or([0.0, 0.0, 1.0]));
        let rx = rx.filter(|v| !v.is_empty()).map(v3).unwrap_or([1.0, 0.0, 0.0]);
        let d = dot(rx, z);
        let x = unit([rx[0] - d * z[0], rx[1] - d * z[1], rx[2] - d * z[2]]);
        Some([o[0], o[1], o[2], x[0], x[1], x[2], z[0], z[1], z[2]])
    }

    fn coords(&self, r: u32) -> Vec<f64> {
        self.f
            .args(r)
            .first()
            .and_then(Value::as_list)
            .map(|l| l.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default()
    }

    /// Property or quantity set content into the object.
    fn set_into(&self, r: u32, x: &mut Obj) {
        let f = self.f;
        let a = f.args(r);
        let name = a.get(2).and_then(Value::as_str).unwrap_or("").to_string();
        if self.o.ignore_sets.contains(&name) {
            return;
        }
        match f.type_of(r) {
            Some("IFCPROPERTYSET") => {
                for p in a.get(4).map(Value::refs).unwrap_or_default() {
                    let pa = f.args(p);
                    let pn = pa.first().and_then(Value::as_str).unwrap_or("");
                    let v = match f.type_of(p) {
                        Some("IFCPROPERTYSINGLEVALUE") => {
                            match pa.get(3).filter(|u| !matches!(u, Value::Null)) {
                                Some(u) => format!("{} [{}]", pa.get(2).map(|v| self.canon(v, 2)).unwrap_or_default(), self.canon(u, 2)),
                                None => pa.get(2).map(|v| self.measure(v)).unwrap_or_default(),
                            }
                        }
                        _ => self.canon_args(p, 1, 3),
                    };
                    x.psets.insert(format!("{name}.{pn}"), v);
                }
            }
            Some("IFCELEMENTQUANTITY") => {
                for q in a.get(5).map(Value::refs).unwrap_or_default() {
                    let qa = f.args(q);
                    let qn = qa.first().and_then(Value::as_str).unwrap_or("");
                    let kind = f.type_of(q).unwrap_or("").trim_start_matches("IFCQUANTITY");
                    let k = match kind {
                        "LENGTH" => Some(self.u.length),
                        "AREA" => Some(self.u.area),
                        "VOLUME" => Some(self.u.volume),
                        _ => None,
                    };
                    let v = match (k, qa.get(3).and_then(Value::as_f64)) {
                        (Some(k), Some(x)) if qa.get(2).is_none_or(|u| matches!(u, Value::Null)) => real(x * k, self.o.digits),
                        _ => qa.get(3).map(|v| self.canon(v, 1)).unwrap_or_default(),
                    };
                    x.qtos.insert(format!("{name}.{qn}"), format!("{kind} {v}"));
                }
            }
            Some(t) => {
                x.psets.insert(format!("{name}.({t})"), self.canon_args(r, 2, 3));
            }
            None => {}
        }
    }

    fn relation(&self, r: u32, objs: &mut BTreeMap<String, Obj>) {
        let f = self.f;
        let class = f.type_of(r).unwrap_or_default();
        let a = f.args(r);
        let related = |i: usize| -> Vec<String> {
            a.get(i)
                .map(Value::refs)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|e| self.rooted.get(&e).cloned())
                .collect()
        };
        match class {
            "IFCRELDEFINESBYPROPERTIES" => {
                let sets = a.get(5).map(Value::refs).unwrap_or_default();
                for g in related(4) {
                    if let Some(x) = objs.get_mut(&g) {
                        for s in &sets {
                            self.set_into(*s, x);
                        }
                    }
                }
                return;
            }
            "IFCRELASSOCIATESCLASSIFICATION" => {
                let c = a.get(5).and_then(Value::as_ref).map(|c| self.classification(c));
                for g in related(4) {
                    if let (Some(x), Some(c)) = (objs.get_mut(&g), &c) {
                        x.classes.insert(c.clone());
                    }
                }
                return;
            }
            _ => {}
        }
        // every object on a single-valued side records the other sides
        for i in 4..a.len() {
            let mine = related(i);
            if mine.is_empty() {
                continue;
            }
            let mut parts = vec![];
            for (j, v) in a.iter().enumerate().skip(4) {
                if j == i {
                    continue;
                }
                let refs = v.refs();
                let rooted: Vec<&String> = refs.iter().filter_map(|e| self.rooted.get(e)).collect();
                if matches!(v, Value::List(_)) && !rooted.is_empty() {
                    // the other side is a set: it records this side, unless this side is a set too
                    if matches!(a[i], Value::List(_)) {
                        let mut g: Vec<&str> = rooted.iter().map(|s| s.as_str()).collect();
                        g.sort();
                        parts.push(format!("{j}=@({})", g.join(",")));
                    }
                    continue;
                }
                parts.push(format!("{j}={}", self.canon(v, 3)));
            }
            let s = format!("{class}[{i}]={}", parts.join(" "));
            for g in mine {
                if let Some(x) = objs.get_mut(&g) {
                    x.rels.insert(s.clone());
                }
            }
        }
    }

    fn classification(&self, c: u32) -> String {
        let f = self.f;
        let a = f.args(c);
        let t = |i: usize| a.get(i).and_then(Value::as_str).unwrap_or("").to_string();
        match f.type_of(c) {
            Some("IFCCLASSIFICATIONREFERENCE") => {
                let src = a.get(3).and_then(Value::as_ref).map(|s| {
                    let sa = f.args(s);
                    let i = if f.type_of(s) == Some("IFCCLASSIFICATION") { 3 } else { 2 };
                    sa.get(i).and_then(Value::as_str).unwrap_or("").to_string()
                });
                format!("{}={}|{}|{}", src.unwrap_or_default(), t(1), t(2), t(0))
            }
            Some(_) => format!("{}={}", t(3), self.canon_args(c, 0, 2)),
            None => String::new(),
        }
    }

    /// A property value without its own unit: measures of the project units in SI.
    fn measure(&self, v: &Value) -> String {
        if let Value::Typed(t, l) = v {
            let k = match t.as_str() {
                "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => self.u.length,
                "IFCAREAMEASURE" => self.u.area,
                "IFCVOLUMEMEASURE" => self.u.volume,
                "IFCPLANEANGLEMEASURE" | "IFCPOSITIVEPLANEANGLEMEASURE" => self.u.angle,
                _ => 1.0,
            };
            if let [x] = l.as_slice() {
                if let Some(x) = x.as_f64().filter(|_| k != 1.0) {
                    return format!("{t}({})", real(x * k, self.o.digits));
                }
            }
        }
        self.canon(v, 2)
    }

    fn canon_args(&self, id: u32, from: usize, depth: usize) -> String {
        let a = self.f.args(id);
        let v: Vec<String> = a.iter().skip(from).map(|v| self.canon(v, depth)).collect();
        format!("{}({})", self.f.type_of(id).unwrap_or(""), v.join(","))
    }

    fn canon(&self, v: &Value, depth: usize) -> String {
        match v {
            Value::Null => "$".into(),
            Value::Derived => "*".into(),
            Value::Int(i) => i.to_string(),
            Value::Real(x) => real(*x, self.o.digits),
            Value::Str(s) => format!("'{s}'"),
            Value::Enum(e) => format!(".{e}."),
            Value::Binary(b) => format!("\"{b}\""),
            Value::List(l) => {
                format!("({})", l.iter().map(|x| self.canon(x, depth)).collect::<Vec<_>>().join(","))
            }
            Value::Typed(t, l) => {
                format!("{t}({})", l.iter().map(|x| self.canon(x, depth)).collect::<Vec<_>>().join(","))
            }
            Value::Ref(r) => {
                if let Some(g) = self.rooted.get(r) {
                    return format!("@{g}");
                }
                if depth == 0 {
                    return "#".into();
                }
                let rooted = self.f.str_at(*r, 0).is_some_and(is_global_id);
                // a set or relation: its own GlobalId and owner history are not data
                self.canon_args(*r, if rooted { 2 } else { 0 }, depth - 1)
            }
        }
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = dot(v, v).sqrt();
    if l < 1e-12 { v } else { [v[0] / l, v[1] / l, v[2] / l] }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('a','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0YvctVUKr0kugbFTf53O9L',$,'P',$,$,$,$,$,$);\n\
#2=IFCCARTESIANPOINT((0.,0.,0.));\n\
#3=IFCAXIS2PLACEMENT3D(#2,$,$);\n\
#4=IFCLOCALPLACEMENT($,#3);\n\
#5=IFCWALL('1YvctVUKr0kugbFTf53O9L',$,'W1',$,$,#4,$,$,.STANDARD.);\n\
#6=IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCBOOLEAN(.T.),$);\n\
#7=IFCPROPERTYSET('2YvctVUKr0kugbFTf53O9L',$,'Pset_WallCommon',$,(#6));\n\
#8=IFCRELDEFINESBYPROPERTIES('3YvctVUKr0kugbFTf53O9L',$,$,$,(#5),#7);\n\
#9=IFCCLASSIFICATION('src',$,$,'Uniclass',$,$,$);\n\
#10=IFCCLASSIFICATIONREFERENCE($,'EF_25_10','Walls',#9,$,$);\n\
#11=IFCRELASSOCIATESCLASSIFICATION('0ZvctVUKr0kugbFTf53O9L',$,$,$,(#5),#10);\n\
ENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn same_file_is_lossless() {
        let d = compare(A, A).unwrap();
        assert!(d.lossless(), "{d}");
        assert_eq!(d.objects_a, 2);
    }

    #[test]
    fn each_kind_of_change_is_reported() {
        let b = A
            .replace("IFCBOOLEAN(.T.)", "IFCBOOLEAN(.F.)")
            .replace("'EF_25_10'", "'EF_25_30'")
            .replace("(0.,0.,0.)", "(1.,0.,0.)")
            .replace(",(#5),#10)", ",(#1),#10)");
        let d = compare(A, &b).unwrap();
        assert!(!d.lossless());
        let c = d.counts();
        assert_eq!(c.get("pset"), Some(&1), "{d}");
        assert_eq!(c.get("placement"), Some(&1), "{d}");
        // the wall lost its reference, the project got the changed one
        assert_eq!(c.get("classification"), Some(&2), "{d}");
        let j = d.to_json();
        assert_eq!(j["lossless"], false);
        assert_eq!(j["summary"]["changes"]["pset"], 1);
        let gone = compare(A, &A.replace("#5=IFCWALL('1Y", "#5=IFCWALL('1Z")).unwrap();
        assert_eq!((gone.added.len(), gone.removed.len()), (1, 1), "{gone}");
    }
}
