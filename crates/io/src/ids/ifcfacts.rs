// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An IFC file as IDS sees it: per entity its class, resolved predefined type, attributes,
//! property and quantity sets (own, then from the type), classifications, materials and the
//! wholes it is part of. Values keep their IFC type and are converted to the SI units IDS
//! states them in. The facts go through the same [`super::check_facts`] as the editor's model.

use std::collections::{HashMap, HashSet};

use crate::ifc::{schema_attr_names_for, schema_in_ifc2x3, schema_is_a, StepFile, Value};

use super::facts::{Attr, Elem, Fv, Kind, Part, Prop, AGGREGATES, CONTAINED};

pub const NESTS: &str = "IFCRELNESTS";
pub const GROUP: &str = "IFCRELASSIGNSTOGROUP";
pub const VOIDS: &str = "IFCRELVOIDSELEMENT";
pub const FILLS: &str = "IFCRELFILLSELEMENT";

/// Which entities become facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Everything with a class (what the buildingSMART test cases ask for).
    All,
    /// Rooted entities and materials: the objects a model is made of.
    Rooted,
}

pub struct IfcFacts {
    pub elems: Vec<Elem>,
    /// `IFC2X3`, `IFC4`, ... as the header names it.
    pub schema: String,
}

const DEPTH: usize = 64;

fn prefix(p: &str) -> f64 {
    match p {
        "EXA" => 1e18,
        "PETA" => 1e15,
        "TERA" => 1e12,
        "GIGA" => 1e9,
        "MEGA" => 1e6,
        "KILO" => 1e3,
        "HECTO" => 1e2,
        "DECA" => 1e1,
        "DECI" => 1e-1,
        "CENTI" => 1e-2,
        "MILLI" => 1e-3,
        "MICRO" => 1e-6,
        "NANO" => 1e-9,
        "PICO" => 1e-12,
        "FEMTO" => 1e-15,
        "ATTO" => 1e-18,
        _ => 1.0,
    }
}

/// The unit type whose project unit scales a measure.
fn unit_of(measure: &str) -> Option<&'static str> {
    Some(match measure {
        "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => "LENGTHUNIT",
        "IFCAREAMEASURE" => "AREAUNIT",
        "IFCVOLUMEMEASURE" => "VOLUMEUNIT",
        "IFCMASSMEASURE" => "MASSUNIT",
        "IFCTIMEMEASURE" => "TIMEUNIT",
        "IFCPLANEANGLEMEASURE" | "IFCPOSITIVEPLANEANGLEMEASURE" => "PLANEANGLEUNIT",
        _ => return None,
    })
}

struct Rd<'a> {
    f: &'a StepFile,
    ifc2x3: bool,
    /// Unit type (`LENGTHUNIT`) to the factor that gives SI.
    units: HashMap<String, f64>,
    type_of: HashMap<u32, u32>,
    psets: HashMap<u32, Vec<u32>>,
    classes: HashMap<u32, Vec<u32>>,
    mats: HashMap<u32, Vec<u32>>,
    /// part -> (relation, whole)
    wholes: HashMap<u32, Vec<(&'static str, u32)>>,
    /// material -> (set name, properties)
    mat_psets: HashMap<u32, Vec<(String, Vec<u32>)>>,
}

fn push_all(m: &mut HashMap<u32, Vec<u32>>, keys: Vec<u32>, v: u32) {
    for k in keys {
        m.entry(k).or_default().push(v);
    }
}

impl<'a> Rd<'a> {
    fn new(f: &'a StepFile, schema: &str) -> Self {
        let mut rd = Rd {
            f,
            ifc2x3: schema.starts_with("IFC2X3"),
            units: HashMap::new(),
            type_of: HashMap::new(),
            psets: HashMap::new(),
            classes: HashMap::new(),
            mats: HashMap::new(),
            wholes: HashMap::new(),
            mat_psets: HashMap::new(),
        };
        rd.scan();
        rd.read_units();
        rd
    }

    fn ty(&self, id: u32) -> &str {
        self.f.type_of(id).unwrap_or_default()
    }

    /// Attribute `name` of an entity by the schema's names.
    fn arg(&self, id: u32, name: &str) -> Option<&Value> {
        let names = schema_attr_names_for(self.ty(id), self.ifc2x3);
        let i = names.iter().position(|n| *n == name)?;
        self.f.args(id).get(i)
    }

    fn text_arg(&self, id: u32, name: &str) -> Option<String> {
        self.arg(id, name).and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty())
    }

    fn enum_arg(&self, id: u32, name: &str) -> Option<String> {
        self.arg(id, name).and_then(Value::as_enum).map(str::to_string)
    }

    fn refs(&self, id: u32, name: &str) -> Vec<u32> {
        self.arg(id, name).map(Value::refs).unwrap_or_default()
    }

    fn one_ref(&self, id: u32, name: &str) -> Option<u32> {
        self.arg(id, name).and_then(Value::as_ref)
    }

    fn scan(&mut self) {
        let ids: Vec<(u32, String)> = self.f.iter().map(|(i, t)| (i, t.to_string())).collect();
        for (id, t) in ids {
            match t.as_str() {
                "IFCRELDEFINESBYTYPE" => {
                    if let Some(ty) = self.one_ref(id, "RelatingType") {
                        for o in self.refs(id, "RelatedObjects") {
                            self.type_of.insert(o, ty);
                        }
                    }
                }
                "IFCRELDEFINESBYPROPERTIES" => {
                    let def = self.refs(id, "RelatingPropertyDefinition");
                    for d in def {
                        let objs = self.refs(id, "RelatedObjects");
                        push_all(&mut self.psets, objs, d);
                    }
                }
                "IFCRELASSOCIATESMATERIAL" => {
                    if let Some(m) = self.one_ref(id, "RelatingMaterial") {
                        let objs = self.refs(id, "RelatedObjects");
                        push_all(&mut self.mats, objs, m);
                    }
                }
                "IFCRELASSOCIATESCLASSIFICATION" => {
                    if let Some(c) = self.one_ref(id, "RelatingClassification") {
                        let objs = self.refs(id, "RelatedObjects");
                        push_all(&mut self.classes, objs, c);
                    }
                }
                "IFCEXTERNALREFERENCERELATIONSHIP" => {
                    if let Some(c) = self.one_ref(id, "RelatingReference") {
                        let objs = self.refs(id, "RelatedResourceObjects");
                        push_all(&mut self.classes, objs, c);
                    }
                }
                "IFCRELAGGREGATES" | "IFCRELNESTS" => {
                    let rel = if t == "IFCRELNESTS" { NESTS } else { AGGREGATES };
                    if let Some(w) = self.one_ref(id, "RelatingObject") {
                        for p in self.refs(id, "RelatedObjects") {
                            self.wholes.entry(p).or_default().push((rel, w));
                        }
                    }
                }
                "IFCRELCONTAINEDINSPATIALSTRUCTURE" => {
                    if let Some(w) = self.one_ref(id, "RelatingStructure") {
                        for p in self.refs(id, "RelatedElements") {
                            self.wholes.entry(p).or_default().push((CONTAINED, w));
                        }
                    }
                }
                "IFCRELASSIGNSTOGROUP" => {
                    if let Some(w) = self.one_ref(id, "RelatingGroup") {
                        for p in self.refs(id, "RelatedObjects") {
                            self.wholes.entry(p).or_default().push((GROUP, w));
                        }
                    }
                }
                "IFCRELVOIDSELEMENT" => {
                    if let (Some(w), Some(p)) =
                        (self.one_ref(id, "RelatingBuildingElement"), self.one_ref(id, "RelatedOpeningElement"))
                    {
                        self.wholes.entry(p).or_default().push((VOIDS, w));
                    }
                }
                "IFCRELFILLSELEMENT" => {
                    if let (Some(w), Some(p)) =
                        (self.one_ref(id, "RelatingOpeningElement"), self.one_ref(id, "RelatedBuildingElement"))
                    {
                        self.wholes.entry(p).or_default().push((FILLS, w));
                    }
                }
                "IFCMATERIALPROPERTIES" | "IFCEXTENDEDMATERIALPROPERTIES" => {
                    let (name, mat, props) = if t == "IFCMATERIALPROPERTIES" {
                        (self.text_arg(id, "Name"), self.one_ref(id, "Material"), self.refs(id, "Properties"))
                    } else {
                        // IFC2X3 has no table entry: Material, ExtendedProperties, Description, Name
                        let a = self.f.args(id);
                        let r = |i: usize| a.get(i).map(Value::refs).unwrap_or_default();
                        (a.get(3).and_then(Value::as_str).map(str::to_string), r(0).first().copied(), r(1))
                    };
                    if let (Some(m), Some(n)) = (mat, name) {
                        self.mat_psets.entry(m).or_default().push((n, props));
                    }
                }
                _ => {}
            }
        }
    }

    fn si_factor(&self, unit: u32) -> f64 {
        let name = self.enum_arg(unit, "Name").unwrap_or_default();
        let p = self.enum_arg(unit, "Prefix").map_or(1.0, |p| prefix(&p));
        match name.as_str() {
            "SQUARE_METRE" => p * p,
            "CUBIC_METRE" => p * p * p,
            "GRAM" => p * 1e-3,
            _ => p,
        }
    }

    fn read_units(&mut self) {
        let Some(ua) = self.f.iter().find(|(_, t)| *t == "IFCUNITASSIGNMENT").map(|(i, _)| i) else { return };
        for u in self.refs(ua, "Units") {
            let Some(kind) = self.enum_arg(u, "UnitType") else { continue };
            let factor = match self.ty(u) {
                "IFCSIUNIT" => self.si_factor(u),
                "IFCCONVERSIONBASEDUNIT" => {
                    let Some(m) = self.one_ref(u, "ConversionFactor") else { continue };
                    let v = self.f.args(m).first().and_then(Value::as_f64).unwrap_or(1.0);
                    let base = self.one_ref(m, "UnitComponent").map_or(1.0, |b| self.si_factor(b));
                    v * base
                }
                _ => continue,
            };
            self.units.insert(kind, factor);
        }
    }

    fn scale(&self, measure: &str) -> f64 {
        unit_of(measure).and_then(|u| self.units.get(u)).copied().unwrap_or(1.0)
    }

    /// An IFC value as IDS compares it. `None` for an unset value and a logical unknown.
    fn val(&self, v: &Value, measure: Option<&str>) -> Option<Fv> {
        Some(match v {
            Value::Null | Value::Derived => return None,
            Value::Str(s) => Fv::new(s.clone(), Kind::Text),
            Value::Binary(s) => Fv::new(s.clone(), Kind::Text),
            Value::Int(i) => Fv::new(i.to_string(), Kind::Int),
            Value::Real(r) => {
                let k = measure.map_or(1.0, |m| self.scale(m));
                Fv::new((r * k).to_string(), Kind::Real)
            }
            Value::Enum(e) => match e.as_str() {
                "T" => Fv::new("true", Kind::Bool),
                "F" => Fv::new("false", Kind::Bool),
                "U" => return None,
                o => Fv::new(o, Kind::Text),
            },
            Value::Ref(_) => Fv::new("", Kind::Object),
            Value::List(l) if l.is_empty() => return None,
            Value::List(_) => Fv::new("", Kind::Object),
            Value::Typed(t, a) if a.len() == 1 => return self.val(&a[0], Some(&t.to_ascii_uppercase())),
            Value::Typed(..) => Fv::new("", Kind::Object),
        })
    }

    fn typed(&self, v: &Value) -> Option<(Fv, String)> {
        match v {
            Value::Typed(t, a) if a.len() == 1 => {
                let t = t.to_ascii_uppercase();
                Some((self.val(&a[0], Some(&t))?, t))
            }
            other => Some((self.val(other, None)?, String::new())),
        }
    }

    fn prop(&self, set: &str, id: u32) -> Option<Prop> {
        let name = self.text_arg(id, "Name")?;
        let mut vals = vec![];
        let mut dtype = String::new();
        let table = self.ty(id) == "IFCPROPERTYTABLEVALUE";
        let mut add = |v: Option<&Value>, me: &Self| {
            if let Some((f, t)) = v.and_then(|v| me.typed(v)) {
                // a table holds values of several types; the data type may name any of them
                if dtype.is_empty() {
                    dtype = t;
                } else if table && !dtype.split('|').any(|d| d == t) {
                    dtype = format!("{dtype}|{t}");
                }
                vals.push(f);
            }
        };
        match self.ty(id) {
            "IFCPROPERTYSINGLEVALUE" => add(self.arg(id, "NominalValue"), self),
            "IFCPROPERTYENUMERATEDVALUE" => {
                for v in self.arg(id, "EnumerationValues").and_then(Value::as_list).unwrap_or_default() {
                    add(Some(v), self);
                }
            }
            "IFCPROPERTYLISTVALUE" => {
                for v in self.arg(id, "ListValues").or_else(|| self.arg(id, "NominalValue")).and_then(Value::as_list).unwrap_or_default() {
                    add(Some(v), self);
                }
            }
            "IFCPROPERTYBOUNDEDVALUE" => {
                for k in ["UpperBoundValue", "LowerBoundValue", "SetPointValue"] {
                    add(self.arg(id, k), self);
                }
            }
            "IFCPROPERTYTABLEVALUE" => {
                for k in ["DefiningValues", "DefinedValues"] {
                    for v in self.arg(id, k).and_then(Value::as_list).unwrap_or_default() {
                        add(Some(v), self);
                    }
                }
            }
            t if t.starts_with("IFCQUANTITY") => {
                let (measure, key) = match t {
                    "IFCQUANTITYLENGTH" => ("IFCLENGTHMEASURE", "LengthValue"),
                    "IFCQUANTITYAREA" => ("IFCAREAMEASURE", "AreaValue"),
                    "IFCQUANTITYVOLUME" => ("IFCVOLUMEMEASURE", "VolumeValue"),
                    "IFCQUANTITYCOUNT" => ("IFCCOUNTMEASURE", "CountValue"),
                    "IFCQUANTITYWEIGHT" => ("IFCMASSMEASURE", "WeightValue"),
                    "IFCQUANTITYTIME" => ("IFCTIMEMEASURE", "TimeValue"),
                    _ => return None,
                };
                if let Some(v) = self.arg(id, key).and_then(|v| self.val(v, Some(measure))) {
                    vals.push(v);
                    dtype = measure.to_string();
                }
            }
            _ => return None,
        }
        (!vals.is_empty()).then(|| Prop { set: set.to_string(), name, vals, dtype })
    }

    /// Properties of a property or quantity set, or of a predefined set (its own attributes).
    fn set_props(&self, id: u32) -> Vec<Prop> {
        let t = self.ty(id);
        let Some(name) = self.text_arg(id, "Name") else { return vec![] };
        if t == "IFCPROPERTYSET" {
            return self.refs(id, "HasProperties").into_iter().filter_map(|p| self.prop(&name, p)).collect();
        }
        if t == "IFCELEMENTQUANTITY" {
            return self.refs(id, "Quantities").into_iter().filter_map(|p| self.prop(&name, p)).collect();
        }
        if schema_is_a(t, "IFCPREDEFINEDPROPERTYSET") {
            let names = schema_attr_names_for(t, self.ifc2x3);
            return names
                .iter()
                .enumerate()
                .skip(4)
                .filter_map(|(i, n)| {
                    let v = self.val(self.f.args(id).get(i)?, None)?;
                    Some(Prop { set: name.clone(), name: (*n).to_string(), vals: vec![v], dtype: String::new() })
                })
                .collect();
        }
        vec![]
    }

    fn merge_props(&self, owner: u32, out: &mut Vec<Prop>) {
        for d in self.psets.get(&owner).into_iter().flatten() {
            for p in self.set_props(*d) {
                out.retain(|q| !(q.set == p.set && q.name == p.name));
                out.push(p);
            }
        }
    }

    fn set_names(&self, owner: u32, out: &mut Vec<String>) {
        let own = self.psets.get(&owner).cloned().unwrap_or_default();
        for d in self.refs(owner, "HasPropertySets").into_iter().chain(own) {
            if let Some(n) = self.text_arg(d, "Name") {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }

    fn type_psets(&self, ty: u32, out: &mut Vec<Prop>) {
        for d in self.refs(ty, "HasPropertySets") {
            for p in self.set_props(d) {
                out.retain(|q| !(q.set == p.set && q.name == p.name));
                out.push(p);
            }
        }
        self.merge_props(ty, out);
    }

    fn class_entries(&self, id: u32, out: &mut Vec<(String, String)>) {
        let mut cur = id;
        let mut codes: Vec<String> = vec![];
        for _ in 0..DEPTH {
            match self.ty(cur) {
                "IFCCLASSIFICATIONREFERENCE" => {
                    if let Some(c) = self.text_arg(cur, "Identification").or_else(|| self.text_arg(cur, "ItemReference")) {
                        codes.push(c);
                    }
                    match self.one_ref(cur, "ReferencedSource") {
                        Some(n) => cur = n,
                        None => break,
                    }
                }
                "IFCCLASSIFICATION" => break,
                _ => return,
            }
        }
        let system = if self.ty(cur) == "IFCCLASSIFICATION" { self.text_arg(cur, "Name").unwrap_or_default() } else { String::new() };
        if codes.is_empty() {
            out.push((system.clone(), String::new()));
        }
        for c in codes {
            if !out.iter().any(|e| e.0 == system && e.1 == c) {
                out.push((system.clone(), c));
            }
        }
    }

    fn classes_of(&self, id: u32) -> Vec<(String, String)> {
        let mut own: Vec<(String, String)> = vec![];
        for c in self.classes.get(&id).into_iter().flatten() {
            self.class_entries(*c, &mut own);
        }
        let Some(ty) = self.type_of.get(&id) else { return own };
        let mut all: Vec<(String, String)> = vec![];
        for c in self.classes.get(ty).into_iter().flatten() {
            self.class_entries(*c, &mut all);
        }
        all.retain(|t| !own.iter().any(|o| o.0 == t.0));
        all.extend(own);
        all
    }

    fn mat_strings(&self, id: u32, out: &mut Vec<String>, depth: usize) {
        if depth > 8 {
            return;
        }
        let mut name = |n: &str, me: &Self| {
            if let Some(s) = me.text_arg(id, n) {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        };
        match self.ty(id) {
            "IFCMATERIAL" => {
                name("Name", self);
                name("Category", self);
            }
            "IFCMATERIALLIST" => {
                for m in self.refs(id, "Materials") {
                    self.mat_strings(m, out, depth + 1);
                }
            }
            "IFCMATERIALLAYERSET" => {
                name("LayerSetName", self);
                for m in self.refs(id, "MaterialLayers") {
                    self.mat_strings(m, out, depth + 1);
                }
            }
            "IFCMATERIALLAYER" | "IFCMATERIALPROFILE" | "IFCMATERIALCONSTITUENT" => {
                name("Name", self);
                name("Category", self);
                if let Some(m) = self.one_ref(id, "Material") {
                    self.mat_strings(m, out, depth + 1);
                }
            }
            "IFCMATERIALLAYERSETUSAGE" => {
                if let Some(m) = self.one_ref(id, "ForLayerSet") {
                    self.mat_strings(m, out, depth + 1);
                }
            }
            "IFCMATERIALPROFILESET" => {
                name("Name", self);
                for m in self.refs(id, "MaterialProfiles") {
                    self.mat_strings(m, out, depth + 1);
                }
            }
            "IFCMATERIALPROFILESETUSAGE" => {
                if let Some(m) = self.one_ref(id, "ForProfileSet") {
                    self.mat_strings(m, out, depth + 1);
                }
            }
            "IFCMATERIALCONSTITUENTSET" => {
                name("Name", self);
                for m in self.refs(id, "MaterialConstituents") {
                    self.mat_strings(m, out, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn materials_of(&self, id: u32) -> Vec<String> {
        let own = self.mats.get(&id);
        let list = match own {
            Some(l) if !l.is_empty() => Some(l),
            _ => self.type_of.get(&id).and_then(|t| self.mats.get(t)),
        };
        let mut out = vec![];
        for m in list.into_iter().flatten() {
            self.mat_strings(*m, &mut out, 0);
        }
        out
    }

    /// The class IDS names the entity by: in IFC2X3 an occurrence without a class of its own
    /// (`IFCFLOWTERMINAL` typed by `IFCAIRTERMINALTYPE`) takes the class of its type.
    fn class_of(&self, id: u32) -> String {
        let own = self.ty(id).to_string();
        if !self.ifc2x3 {
            return own;
        }
        let Some(ty) = self.type_of.get(&id) else { return own };
        let tname = self.ty(*ty);
        match tname.strip_suffix("TYPE") {
            Some(base) if schema_in_ifc2x3(base) == Some(false) && schema_is_a(base, &own) => base.to_string(),
            _ => own,
        }
    }

    /// (resolved predefined type, as written).
    fn predefined(&self, id: u32, inherit: bool) -> (Option<String>, Option<String>) {
        let own = self.ty(id);
        let is_type = own.ends_with("TYPE");
        let raw = self.enum_arg(id, "PredefinedType");
        let key = raw.clone();
        let user = |me: &Self| {
            let keys: &[&str] = if is_type { &["ElementType", "ProcessType"] } else { &["ObjectType"] };
            keys.iter().find_map(|k| me.text_arg(id, k))
        };
        match key.as_deref() {
            Some("USERDEFINED") => (Some(user(self).unwrap_or_else(|| "USERDEFINED".into())), raw),
            Some("NOTDEFINED") | None if inherit => {
                if let Some(t) = self.type_of.get(&id) {
                    let (p, r) = self.predefined(*t, false);
                    if p.is_some() && p.as_deref() != Some("NOTDEFINED") {
                        return (p, r);
                    }
                }
                (raw.clone(), raw)
            }
            _ => (raw.clone(), raw),
        }
    }

    fn name_of(&self, id: u32) -> String {
        self.text_arg(id, "Name").unwrap_or_default()
    }

    fn parts(&self, id: u32) -> Vec<Part> {
        let mut out: Vec<Part> = vec![];
        let mut seen = vec![id];
        let mut stack: Vec<(&'static str, u32, usize)> =
            self.wholes.get(&id).into_iter().flatten().map(|(r, w)| (*r, *w, 0)).collect();
        while let Some((rel, w, d)) = stack.pop() {
            if seen.contains(&w) || d > DEPTH {
                continue;
            }
            seen.push(w);
            let (p, _) = self.predefined(w, true);
            out.push(Part { entity: self.ty(w).to_string(), predefined: p, relation: rel, name: self.name_of(w) });
            // containment continues up through aggregation; aggregation and nesting through themselves
            let up = if rel == CONTAINED { AGGREGATES } else { rel };
            if up == AGGREGATES || up == NESTS {
                for (r2, w2) in self.wholes.get(&w).into_iter().flatten() {
                    if *r2 == up {
                        stack.push((rel, *w2, d + 1));
                    }
                }
            }
        }
        out
    }

    fn elem(&self, id: u32) -> Elem {
        let entity = self.class_of(id);
        let (predefined, raw) = self.predefined(id, true);
        let mut e = Elem {
            key: ("ifc".to_string(), i64::from(id)),
            entity: entity.clone(),
            predefined,
            predefined_raw: raw,
            ..Default::default()
        };
        let names = schema_attr_names_for(self.ty(id), self.ifc2x3);
        for (n, v) in names.iter().zip(self.f.args(id)) {
            if let Some(val) = self.val(v, None) {
                e.attrs.push(Attr { name: (*n).to_string(), val });
            }
        }
        e.label = match self.text_arg(id, "Name") {
            Some(n) => n,
            None => format!("{entity} #{id}"),
        };
        if let Some(t) = self.type_of.get(&id) {
            self.type_psets(*t, &mut e.props);
            self.set_names(*t, &mut e.sets);
        }
        // a type object holds its own sets in HasPropertySets
        self.type_psets(id, &mut e.props);
        self.set_names(id, &mut e.sets);
        for (set, props) in self.mat_psets.get(&id).into_iter().flatten() {
            for p in props {
                if let Some(p) = self.prop(set, *p) {
                    e.props.push(p);
                }
            }
        }
        e.classes = self.classes_of(id);
        e.materials = self.materials_of(id);
        e.parts = self.parts(id);
        e
    }
}

fn header_schema(bytes: &[u8]) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]).to_ascii_uppercase();
    match head.find("FILE_SCHEMA") {
        Some(i) => {
            let rest = &head[i..];
            let end = rest.find(';').unwrap_or(rest.len());
            rest[..end].split('\'').nth(1).unwrap_or_default().to_string()
        }
        None => String::new(),
    }
}

/// Reads STEP text of an IFC file into facts.
pub fn read(bytes: &[u8], scope: Scope) -> Result<IfcFacts, String> {
    let f = StepFile::parse(bytes).or_else(|_| StepFile::parse_tolerant(bytes)).map_err(|e| e.to_string())?;
    let schema = header_schema(bytes);
    let rd = Rd::new(&f, &schema);
    let mut rooted: HashMap<String, bool> = HashMap::new();
    let mut elems = vec![];
    for (id, t) in f.iter() {
        let keep = match scope {
            Scope::All => true,
            Scope::Rooted => *rooted.entry(t.to_string()).or_insert_with(|| schema_is_a(t, "IFCROOT") || t == "IFCMATERIAL"),
        };
        if keep && !schema_attr_names_for(t, rd.ifc2x3).is_empty() {
            elems.push(rd.elem(id));
        }
    }
    Ok(IfcFacts { elems, schema })
}

/// Whether a set of this name holds quantities.
pub(super) fn is_qto(set: &str) -> bool {
    set == "BaseQuantities" || set.starts_with("Qto_")
}

/// What the file states of one entity.
pub(super) struct Said {
    pub entity: String,
    /// Its own quantities, as [`read`] gives them.
    pub props: Vec<Prop>,
    /// (set, name) of the quantities its parts state.
    pub on_parts: Vec<(String, String)>,
}

/// Class and quantities of the entities `wanted` by GlobalId.
pub(super) fn quantities(bytes: &[u8], wanted: &HashSet<&str>) -> Result<HashMap<String, Said>, String> {
    let f = StepFile::parse(bytes).or_else(|_| StepFile::parse_tolerant(bytes)).map_err(|e| e.to_string())?;
    let rd = Rd::new(&f, &header_schema(bytes));
    let sets: HashSet<String> =
        f.iter().filter(|(_, t)| *t == "IFCELEMENTQUANTITY").filter_map(|(id, _)| rd.text_arg(id, "Name")).collect();
    let of = |id: u32| {
        let mut props = vec![];
        if let Some(t) = rd.type_of.get(&id) {
            rd.type_psets(*t, &mut props);
        }
        rd.type_psets(id, &mut props);
        props.retain(|p| is_qto(&p.set) || sets.contains(&p.set));
        props
    };
    let mut out: HashMap<u32, (&str, Said)> = HashMap::new();
    for (id, _) in f.iter() {
        let Some(guid) = f.args(id).first().and_then(Value::as_str).filter(|g| wanted.contains(g)) else { continue };
        out.insert(id, (guid, Said { entity: rd.class_of(id), props: of(id), on_parts: vec![] }));
    }
    // what a site or a building is made of is not its parts
    let spatial = |id: u32| {
        let c = rd.ty(id);
        c == "IFCPROJECT" || c == "IFCSPACE" || c == "IFCSITE" || c == "IFCBUILDING" || c == "IFCBUILDINGSTOREY"
    };
    let whole = |id: u32| rd.wholes.get(&id)?.iter().find(|w| w.0 == AGGREGATES && !spatial(w.1)).map(|w| w.1);
    for (id, _) in f.iter() {
        let (mut up, mut said) = (whole(id), None);
        for _ in 0..DEPTH {
            let Some(w) = up else { break };
            if let Some((_, host)) = out.get_mut(&w) {
                for p in said.get_or_insert_with(|| of(id)).iter() {
                    let named = (p.set.clone(), p.name.clone());
                    if !host.on_parts.contains(&named) {
                        host.on_parts.push(named);
                    }
                }
            }
            up = whole(w);
        }
    }
    Ok(out.into_values().map(|(guid, said)| (guid.to_string(), said)).collect())
}
