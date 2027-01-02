// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element data → `prop` rows: attributes, type, property sets (type then instance),
//! quantities, materials, classification; project georeferencing. Keys are "Set.Name".

use std::collections::HashMap;

use super::{ImportError, PProp, PVal, Rd, Was};
use crate::ifc::reader::{refs_of, Entity, StepFile, Value};

/// Unit factors to SI (m, rad, m2, m3).
#[derive(Debug, Clone, Copy)]
pub struct Units {
    pub length: f64,
    pub angle: f64,
    pub area: f64,
    pub volume: f64,
    /// To kilograms.
    pub mass: f64,
    /// Units the file declares for the measures of [`OTHER`], by position; None: not declared, its
    /// numbers are taken as they stand.
    pub other: [Option<Linear>; 19],
}

/// SI = number * .0 + .1 (the second for temperatures only).
pub type Linear = (f64, f64);

/// Measures with a derived or named unit: value type, unit type, label of the converted value.
const OTHER: [(&str, &str, &str); 19] = [
    ("IFCTHERMODYNAMICTEMPERATUREMEASURE", "THERMODYNAMICTEMPERATUREUNIT", "K"),
    ("IFCTIMEMEASURE", "TIMEUNIT", "s"),
    ("IFCTHERMALTRANSMITTANCEMEASURE", "THERMALTRANSMITTANCEUNIT", "W/(m2K)"),
    ("IFCVOLUMETRICFLOWRATEMEASURE", "VOLUMETRICFLOWRATEUNIT", "m3/s"),
    ("IFCMASSFLOWRATEMEASURE", "MASSFLOWRATEUNIT", "kg/s"),
    ("IFCLINEARVELOCITYMEASURE", "LINEARVELOCITYUNIT", "m/s"),
    ("IFCPOWERMEASURE", "POWERUNIT", "W"),
    ("IFCPRESSUREMEASURE", "PRESSUREUNIT", "Pa"),
    ("IFCFORCEMEASURE", "FORCEUNIT", "N"),
    ("IFCMASSDENSITYMEASURE", "MASSDENSITYUNIT", "kg/m3"),
    ("IFCTHERMALCONDUCTIVITYMEASURE", "THERMALCONDUCTANCEUNIT", "W/(mK)"),
    ("IFCSPECIFICHEATCAPACITYMEASURE", "SPECIFICHEATCAPACITYUNIT", "J/(kgK)"),
    ("IFCELECTRICCURRENTMEASURE", "ELECTRICCURRENTUNIT", "A"),
    ("IFCELECTRICVOLTAGEMEASURE", "ELECTRICVOLTAGEUNIT", "V"),
    ("IFCFREQUENCYMEASURE", "FREQUENCYUNIT", "Hz"),
    ("IFCENERGYMEASURE", "ENERGYUNIT", "J"),
    ("IFCLUMINOUSFLUXMEASURE", "LUMINOUSFLUXUNIT", "lm"),
    ("IFCILLUMINANCEMEASURE", "ILLUMINANCEUNIT", "lx"),
    ("IFCHEATFLUXDENSITYMEASURE", "HEATFLUXDENSITYUNIT", "W/m2"),
];
const TEMPERATURE: usize = 0;
const TIME: usize = 1;
const CELSIUS: f64 = 273.15;

/// A unit a value names itself: stored value = number * k + off, in `label`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OwnUnit {
    pub k: f64,
    pub off: f64,
    pub label: &'static str,
}

impl OwnUnit {
    /// Unit `u` of the measure `OTHER[i]`. A scale with a zero of its own is stored in degrees Celsius.
    fn other(i: usize, (k, off): Linear) -> Self {
        if i == TEMPERATURE && off != 0.0 {
            return Self { k, off: off - CELSIUS, label: "\u{b0}C" };
        }
        Self { k, off, label: OTHER[i].2 }
    }

    fn stored(&self, x: f64) -> f64 {
        if self.k == 1.0 && self.off == 0.0 {
            return x;
        }
        tidy(x * self.k + self.off)
    }

    /// The number in this unit of a value stored with the label `unit`. `raw`: the source was read
    /// before the conversion, and what has a label of that time is the file's own number.
    /// None: another unit, which cannot be put into this one.
    pub fn number(&self, x: f64, unit: &str, raw: bool) -> Option<f64> {
        let then = match self.label {
            "K" | "\u{b0}C" => "K",
            "W/(m2K)" => "W/(m2K)",
            _ => "",
        };
        let converted = then == "K" || OTHER.iter().any(|o| o.2 == self.label);
        if raw && converted && (unit == then || unit.is_empty()) {
            return Some(x);
        }
        let x = match (unit, self.label) {
            (a, b) if a == b => x,
            ("K", "\u{b0}C") => tidy(x - CELSIUS),
            ("\u{b0}C", "K") => tidy(x + CELSIUS),
            // the project's length, area, volume, mass or angle
            ("", _) if !converted => x,
            _ => return None,
        };
        if self.k == 1.0 && self.off == 0.0 {
            return Some(x);
        }
        Some(tidy((x - self.off) / self.k))
    }
}

/// 12 significant digits: a factor made of prefixes leaves no trace in the last ones.
pub(super) fn tidy(x: f64) -> f64 {
    format!("{x:.11e}").parse().unwrap_or(x)
}

impl Units {
    /// The declared unit of a value of type `measure` that names none.
    pub fn declared(&self, measure: &str) -> Option<OwnUnit> {
        let i = OTHER.iter().position(|o| o.0 == measure)?;
        Some(OwnUnit::other(i, self.other[i]?))
    }

    /// The number of the file for a value of type `measure` that names no unit; `None` as in
    /// [`OwnUnit::number`].
    pub fn number(&self, measure: &str, x: f64, unit: &str, raw: bool) -> Option<f64> {
        let Some(i) = OTHER.iter().position(|o| o.0 == measure) else { return Some(x) };
        match self.declared(measure) {
            Some(d) => d.number(x, unit, raw),
            // no unit declared: most of these are read without a label
            None if unit.is_empty() => Some(x),
            None => OwnUnit::other(i, (1.0, 0.0)).number(x, unit, raw),
        }
    }

    /// Seconds in the file's unit of time.
    pub fn time(&self) -> f64 {
        self.other[TIME].map_or(1.0, |t| t.0)
    }
}

/// Any unit entity in SI (kilogram, kelvin): named, converted or derived.
pub(in crate::ifc) fn linear(f: &StepFile, u: u32, depth: usize) -> Option<Linear> {
    if depth > 4 {
        return None;
    }
    let e = f.get(u)?;
    let (k, off) = match f.type_of(u)? {
        "IFCSIUNIT" => {
            let p = si_prefix(Rd::arg(e, 2).as_enum())?;
            match Rd::arg(e, 3).as_enum()? {
                "SQUARE_METRE" => (p * p, 0.0),
                "CUBIC_METRE" => (p * p * p, 0.0),
                "GRAM" => (p / 1e3, 0.0),
                "DEGREE_CELSIUS" => (p, CELSIUS),
                _ => (p, 0.0),
            }
        }
        t @ ("IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET") => {
            let m = f.get(Rd::arg(e, 3).as_ref()?)?;
            let (base, zero) = linear(f, Rd::arg(m, 1).as_ref()?, depth + 1)?;
            let k = Rd::arg(m, 0).as_f64()? * base;
            // both readings are met: -459.67 in the unit itself, 255.37 in the base unit
            let off = match Rd::arg(e, 4).as_f64().filter(|_| t.ends_with("OFFSET")) {
                Some(o) if o < 0.0 => -o * k,
                Some(o) => o,
                None => zero,
            };
            (k, off)
        }
        "IFCDERIVEDUNIT" => {
            let mut k = 1.0;
            for el in Rd::refs(e, 0) {
                let el = f.get(el)?;
                k *= linear(f, Rd::arg(el, 0).as_ref()?, depth + 1)?.0.powf(Rd::arg(el, 1).as_f64()?);
            }
            (k, 0.0)
        }
        _ => return None,
    };
    (k > 0.0 && k.is_finite() && off.is_finite()).then_some((k, off))
}

/// What a unit entity named by a value does to it; None for one that is not understood.
pub fn own_unit(f: &StepFile, id: u32) -> Option<OwnUnit> {
    let unit = |k: f64, label| OwnUnit { k, off: 0.0, label };
    Some(match Rd::arg(f.get(id)?, 1).as_enum()? {
        "LENGTHUNIT" => unit(unit_k(f, id, "METRE", 1, 0)?, "m"),
        "AREAUNIT" => unit(unit_k(f, id, "SQUARE_METRE", 2, 0)?, "m2"),
        "VOLUMEUNIT" => unit(unit_k(f, id, "CUBIC_METRE", 3, 0)?, "m3"),
        "PLANEANGLEUNIT" => unit(unit_k(f, id, "RADIAN", 1, 0)?.to_degrees(), "deg"),
        // the SI mass unit is the gram
        "MASSUNIT" => unit(unit_k(f, id, "GRAM", 1, 0)? / 1e3, "kg"),
        t => {
            let i = OTHER.iter().position(|o| o.1 == t)?;
            OwnUnit::other(i, linear(f, id, 0)?)
        }
    })
}

/// [`own_unit`] of every unit entity of the file.
pub fn own_units(f: &StepFile) -> HashMap<u32, OwnUnit> {
    f.iter()
        .filter(|(_, t)| *t == "IFCSIUNIT" || *t == "IFCDERIVEDUNIT" || t.starts_with("IFCCONVERSIONBASEDUNIT"))
        .filter_map(|(id, _)| Some((id, own_unit(f, id)?)))
        .collect()
}

pub(in crate::ifc) fn si_prefix(p: Option<&str>) -> Option<f64> {
    Some(match p {
        None => 1.0,
        Some("EXA") => 1e18,
        Some("PETA") => 1e15,
        Some("TERA") => 1e12,
        Some("GIGA") => 1e9,
        Some("MEGA") => 1e6,
        Some("KILO") => 1e3,
        Some("HECTO") => 1e2,
        Some("DECA") => 1e1,
        Some("DECI") => 1e-1,
        Some("CENTI") => 1e-2,
        Some("MILLI") => 1e-3,
        Some("MICRO") => 1e-6,
        Some("NANO") => 1e-9,
        Some("PICO") => 1e-12,
        Some("FEMTO") => 1e-15,
        Some("ATTO") => 1e-18,
        Some(_) => return None,
    })
}

/// SI factor of a unit entity of the given SI name and power (area 2, volume 3).
fn unit_k(f: &StepFile, u: u32, name: &str, pow: i32, depth: usize) -> Option<f64> {
    let e = f.get(u)?;
    let k = match f.type_of(u)? {
        "IFCSIUNIT" => {
            if Rd::arg(e, 3).as_enum() != Some(name) {
                return None;
            }
            si_prefix(Rd::arg(e, 2).as_enum())?.powi(pow)
        }
        "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET" if depth < 4 => {
            let m = f.get(Rd::arg(e, 3).as_ref()?)?;
            Rd::arg(m, 0).as_f64()? * unit_k(f, Rd::arg(m, 1).as_ref()?, name, pow, depth + 1)?
        }
        _ => return None,
    };
    (k > 0.0 && k.is_finite()).then_some(k)
}

pub fn units(f: &StepFile) -> Result<Units, ImportError> {
    let mut u = Units {
        length: 1.0,
        angle: 1.0,
        area: 1.0,
        volume: 1.0,
        mass: 1.0,
        other: [None; 19],
    };
    let (mut area, mut volume) = (None, None);
    let mut length = None;
    for (id, ty) in f.iter() {
        if ty != "IFCUNITASSIGNMENT" {
            continue;
        }
        let Some(e) = f.get(id) else { continue };
        for x in Rd::refs(e, 0) {
            let Some(ue) = f.get(x) else { continue };
            match Rd::arg(ue, 1).as_enum() {
                Some("LENGTHUNIT") if length.is_none() => {
                    length = Some(super::unit_factor(f, x)?);
                }
                Some("PLANEANGLEUNIT") => {
                    if let Some(k) = unit_k(f, x, "RADIAN", 1, 0) {
                        u.angle = k;
                    }
                }
                Some("AREAUNIT") => area = unit_k(f, x, "SQUARE_METRE", 2, 0),
                Some("VOLUMEUNIT") => volume = unit_k(f, x, "CUBIC_METRE", 3, 0),
                // the SI mass unit is the gram
                Some("MASSUNIT") => {
                    if let Some(k) = unit_k(f, x, "GRAM", 1, 0) {
                        u.mass = k / 1e3;
                    }
                }
                Some(t) => {
                    if let Some(i) = OTHER.iter().position(|o| o.1 == t) {
                        u.other[i] = linear(f, x, 0);
                    }
                }
                None => {}
            }
        }
        break;
    }
    u.length = length.unwrap_or(1.0);
    u.area = area.unwrap_or(u.length * u.length);
    u.volume = volume.unwrap_or(u.length * u.length * u.length);
    Ok(u)
}

/// Converted property value: (value, unit).
fn value(u: &Units, v: &Value) -> Option<(PVal, &'static str)> {
    Some(match v {
        Value::Typed(t, a) if a.len() == 1 => {
            let t = t.as_str();
            let real = || a[0].as_f64();
            if let Some((own, x)) = u.declared(t).zip(real()) {
                return Some((PVal::Real(own.stored(x)), own.label)).filter(|(v, _)| !matches!(v, PVal::Real(r) if !r.is_finite()));
            }
            match t {
                "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => {
                    (PVal::Real(real()? * u.length), "m")
                }
                "IFCAREAMEASURE" => (PVal::Real(real()? * u.area), "m2"),
                "IFCVOLUMEMEASURE" => (PVal::Real(real()? * u.volume), "m3"),
                "IFCPLANEANGLEMEASURE" | "IFCPOSITIVEPLANEANGLEMEASURE" => {
                    (PVal::Real((real()? * u.angle).to_degrees()), "deg")
                }
                "IFCMASSMEASURE" => (PVal::Real(real()? * u.mass), "kg"),
                "IFCTHERMODYNAMICTEMPERATUREMEASURE" => (PVal::Real(real()?), "K"),
                "IFCTHERMALTRANSMITTANCEMEASURE" => (PVal::Real(real()?), "W/(m2K)"),
                "IFCBOOLEAN" | "IFCLOGICAL" => match a[0].as_enum()? {
                    "T" => (PVal::Bool(true), ""),
                    "F" => (PVal::Bool(false), ""),
                    _ => (PVal::Text("unknown".into()), ""),
                },
                _ => match &a[0] {
                    Value::Int(i) => (PVal::Int(*i), ""),
                    Value::Real(r) => (PVal::Real(*r), ""),
                    Value::Str(s) => (PVal::Text(s.clone()), ""),
                    Value::Enum(s) => (PVal::Text(s.clone()), ""),
                    _ => return None,
                },
            }
        }
        Value::Int(i) => (PVal::Int(*i), ""),
        Value::Real(r) => (PVal::Real(*r), ""),
        Value::Str(s) => (PVal::Text(s.clone()), ""),
        Value::Enum(s) => (PVal::Text(s.clone()), ""),
        _ => return None,
    })
    .filter(|(v, _)| !matches!(v, PVal::Real(r) if !r.is_finite()))
}

/// Value with the property's own unit (`IfcProperty*Value.Unit`) applied; project units
/// are used when it is absent or not understood.
pub(super) fn value_own(
    f: &StepFile,
    u: &Units,
    v: &Value,
    own: Option<u32>,
) -> Option<(PVal, &'static str)> {
    let Some(id) = own else { return value(u, v) };
    let x = match v {
        Value::Typed(_, a) if a.len() == 1 => a[0].as_f64(),
        Value::Real(_) | Value::Int(_) => v.as_f64(),
        _ => None,
    };
    let (Some(x), Some(ue)) = (x, f.get(id)) else {
        return value(u, v);
    };
    let r = match Rd::arg(ue, 1).as_enum() {
        Some("LENGTHUNIT") => unit_k(f, id, "METRE", 1, 0).map(|k| (x * k, "m")),
        Some("AREAUNIT") => unit_k(f, id, "SQUARE_METRE", 2, 0).map(|k| (x * k, "m2")),
        Some("VOLUMEUNIT") => unit_k(f, id, "CUBIC_METRE", 3, 0).map(|k| (x * k, "m3")),
        Some("PLANEANGLEUNIT") => {
            unit_k(f, id, "RADIAN", 1, 0).map(|k| ((x * k).to_degrees(), "deg"))
        }
        // The SI mass unit is the gram; internal mass is kg.
        Some("MASSUNIT") => unit_k(f, id, "GRAM", 1, 0).map(|k| (x * k / 1e3, "kg")),
        _ => own_unit(f, id).map(|o| (o.stored(x), o.label)),
    };
    match r.filter(|(r, _)| r.is_finite()) {
        Some((r, unit)) => Some((PVal::Real(r), unit)),
        None => value(u, v),
    }
}

/// Units an earlier version applied: of the project's only the five factors, of a property's own
/// those of the same five kinds.
fn earlier(u: &Units, before_kg: bool) -> Units {
    Units { other: [None; 19], mass: if before_kg { 1.0 } else { u.mass }, ..*u }
}

fn value_earlier(f: &StepFile, u: &Units, v: &Value, own: Option<u32>) -> Option<(PVal, &'static str)> {
    const KINDS: [&str; 5] = ["LENGTHUNIT", "AREAUNIT", "VOLUMEUNIT", "PLANEANGLEUNIT", "MASSUNIT"];
    let known = |id: &u32| f.get(*id).and_then(|e| Rd::arg(e, 1).as_enum()).is_some_and(|t| KINDS.contains(&t));
    value_own(f, u, v, own.filter(known))
}

/// (k, off) between the two readings of values like `v`.
fn between(f: &StepFile, u: &Units, then: &Units, v: &Value, own: Option<u32>) -> Option<(f64, f64)> {
    let probe = |x: f64| match v {
        Value::Typed(t, _) => Value::Typed(t.clone(), vec![Value::Real(x)]),
        _ => Value::Real(x),
    };
    let real = |v: Option<(PVal, &'static str)>| match v?.0 {
        PVal::Real(x) => Some(x),
        _ => None,
    };
    let off = real(value_own(f, u, &probe(0.0), own))?;
    let (now, was) = (real(value_own(f, u, &probe(1e6), own))?, real(value_earlier(f, then, &probe(1e6), own))?);
    (was != 0.0).then(|| (tidy((now - off) / was), off))
}

fn text_of(v: &PVal) -> String {
    match v {
        PVal::Int(i) => i.to_string(),
        PVal::Real(r) => r.to_string(),
        PVal::Text(s) => s.clone(),
        PVal::Bool(b) => b.to_string(),
    }
}

/// Relations the element data needs.
pub struct Ctx<'a> {
    pub f: &'a StepFile,
    pub u: &'a Units,
    pub props: &'a HashMap<u32, Vec<u32>>,
    pub typed: &'a HashMap<u32, u32>,
    pub material: &'a HashMap<u32, u32>,
    pub classif: &'a HashMap<u32, Vec<u32>>,
}

/// Names of the element's quantity sets (`;`-separated): their values are written back as
/// quantities, not as properties.
pub const QSETS: &str = "IFC.QuantitySets";
/// `IFC.Classification.<system>`: the file's references of `Classification.<system>` (JSON).
pub const CLASS_REFS: &str = "IFC.Classification.";
/// IFC value type of each single-value property ("Set.Name" -> "IFCLABEL", JSON), so an export
/// writes the type the file had.
pub const VALUE_TYPES: &str = "IFC.ValueTypes";
/// GlobalId of the element's type object (with `IFC.Type`, `IFC.TypeClass`).
pub const TYPE_GID: &str = "IFC.TypeGlobalId";
/// `Set.Property` keys (`;`-separated) the element has only from its type object.
pub const TYPE_SETS: &str = "IFC.TypeSets";
/// Set an export writes the keys without a set name into (`mark`, `Note`).
pub const PLAIN_SET: &str = "Properties";
/// Set for such a key when the element also has `Properties.<key>`; read back as the plain key.
pub const OWN_SET: &str = "DDC_Properties";
/// `IFC.TypeValue.<Set.Property>`: the type's value of a property the element overrides.
pub const TYPE_VALUE: &str = "IFC.TypeValue.";

/// Properties, and the IFC value type of each single value ("Set.Name" -> type).
struct Out(Vec<PProp>, std::collections::BTreeMap<String, String>);

impl Out {
    fn put(&mut self, key: String, value: PVal, unit: &str) {
        self.put_was(key, value, unit, None);
    }
    fn put_was(&mut self, key: String, value: PVal, unit: &str, was: Option<Box<Was>>) {
        let unit = unit.to_string();
        if let Some(p) = self.0.iter_mut().find(|p| p.key == key) {
            (p.value, p.unit, p.was) = (value, unit, was);
        } else {
            self.0.push(PProp { key, value, unit, was });
        }
    }
    /// Adds `item` to the `;`-separated text list `key`.
    fn list(&mut self, key: &str, item: &str) {
        let cur = self.0.iter().find(|p| p.key == key).map(|p| text_of(&p.value));
        let v = match cur {
            Some(c) if c.split(';').any(|x| x == item) => return,
            Some(c) => format!("{c};{item}"),
            None => item.to_string(),
        };
        self.put(key.to_string(), PVal::Text(v), "");
    }
    fn text(&mut self, key: &str, v: Option<&str>) {
        if let Some(s) = v.filter(|s| !s.is_empty()) {
            self.put(key.to_string(), PVal::Text(s.to_string()), "");
        }
    }
}

impl Ctx<'_> {
    /// `Set.Property` keys of the property sets `sets`.
    fn set_keys(&self, sets: impl Iterator<Item = u32>) -> Vec<String> {
        let mut out = vec![];
        for ps in sets {
            let Some(set) = self.name_of(ps, 2).filter(|_| self.f.type_of(ps) == Some("IFCPROPERTYSET")) else {
                continue;
            };
            let Some(a) = self.f.leaf(ps) else { continue };
            let a: &[Value] = &a;
            for p in Rd::refs_at(a, 4) {
                if let Some(n) = self.name_of(p, 0) {
                    out.push(format!("{set}.{n}"));
                }
            }
        }
        out
    }

    fn name_of(&self, id: u32, arg: usize) -> Option<String> {
        let a = self.f.leaf(id)?;
        Rd::at(&a, arg)
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    /// Type object name of an element.
    pub fn type_name(&self, id: u32) -> Option<String> {
        self.typed.get(&id).and_then(|t| self.name_of(*t, 2))
    }

    fn materials(&self, mat: u32, out: &mut Vec<String>, layers: &mut Vec<String>, depth: usize) {
        let f = self.f;
        let Some(e) = f.get(mat) else { return };
        if depth > 6 || super::tess::visit(super::tess::PROPS, depth).is_err() {
            return;
        }
        let ty = f.type_of(mat).unwrap_or("");
        match ty {
            "IFCMATERIAL" => {
                if let Some(n) = self.name_of(mat, 0) {
                    out.push(n);
                }
            }
            "IFCMATERIALLAYERSETUSAGE"
            | "IFCMATERIALPROFILESETUSAGE"
            | "IFCMATERIALPROFILESETUSAGETAPERING" => {
                if let Some(s) = Rd::arg(e, 0).as_ref() {
                    self.materials(s, out, layers, depth + 1);
                }
            }
            "IFCMATERIALLAYERSET" => {
                for l in Rd::refs(e, 0) {
                    let Some(le) = f.get(l) else { continue };
                    let n = Rd::arg(le, 0)
                        .as_ref()
                        .and_then(|m| self.name_of(m, 0))
                        .unwrap_or_else(|| "Material".into());
                    let t = Rd::arg(le, 1).as_f64().unwrap_or(0.0) * self.u.length;
                    layers.push(format!("{n} {}", (t * 1e9).round() / 1e9));
                    out.push(n);
                }
            }
            "IFCMATERIALLIST" => {
                for m in Rd::refs(e, 0) {
                    self.materials(m, out, layers, depth + 1);
                }
            }
            "IFCMATERIALCONSTITUENTSET" | "IFCMATERIALPROFILESET" => {
                for c in Rd::refs(e, 2) {
                    let Some(ce) = f.get(c) else { continue };
                    if let Some(m) = Rd::arg(ce, 2).as_ref() {
                        self.materials(m, out, layers, depth + 1);
                    }
                }
            }
            "IFCMATERIALCONSTITUENT" | "IFCMATERIALPROFILE" => {
                if let Some(m) = Rd::arg(e, 2).as_ref() {
                    self.materials(m, out, layers, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn material_of(&self, id: u32) -> Option<u32> {
        self.material
            .get(&id)
            .or_else(|| self.typed.get(&id).and_then(|t| self.material.get(t)))
            .copied()
    }

    /// First material name of an element (instance, else its type).
    pub fn material_name(&self, id: u32) -> Option<String> {
        let mut v = vec![];
        self.materials(self.material_of(id)?, &mut v, &mut vec![], 0);
        v.into_iter().next()
    }

    fn set(&self, o: &mut Out, ps: u32) {
        let f = self.f;
        let Some(pa) = f.leaf(ps) else { return };
        let pe: &[Value] = &pa;
        let ty = f.type_of(ps).unwrap_or("");
        let name = Rd::at(pe, 2)
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(ty);
        match ty {
            // a link of the model, not a property: neither its values nor their types stay
            "IFCPROPERTYSET" if name == super::wall_top::SET || name == super::WALL_OUTLINE || name == "DDC_OpeningReveal" => {}
            "IFCPROPERTYSET" => {
                for p in Rd::refs_at(pe, 4) {
                    self.prop(o, name, p, 0);
                }
            }
            // worked out again from the model by every export
            "IFCELEMENTQUANTITY" if name == crate::ifc::export::TAKEOFF_SET => {}
            "IFCELEMENTQUANTITY" => {
                for q in Rd::refs_at(pe, 5) {
                    let Some(qa) = f.leaf(q) else { continue };
                    let qe: &[Value] = &qa;
                    let Some(qn) = Rd::at(qe, 0).as_str() else {
                        continue;
                    };
                    let Some(v) = Rd::at(qe, 3).as_f64().filter(|v| v.is_finite()) else {
                        continue;
                    };
                    // a quantity that names its own unit is in that unit
                    let own = Rd::at(qe, 2).as_ref();
                    let k = |name: &str, pow: i32| own.and_then(|u| unit_k(f, u, name, pow, 0));
                    let ty = f.type_of(q).unwrap_or("");
                    // factor now, factor of an earlier version
                    let (k, then, unit) = match ty {
                        "IFCQUANTITYLENGTH" => (k("METRE", 1).unwrap_or(self.u.length), self.u.length, "m"),
                        "IFCQUANTITYAREA" => (k("SQUARE_METRE", 2).unwrap_or(self.u.area), self.u.area, "m2"),
                        "IFCQUANTITYVOLUME" => (k("CUBIC_METRE", 3).unwrap_or(self.u.volume), self.u.volume, "m3"),
                        "IFCQUANTITYWEIGHT" => (k("GRAM", 1).map_or(self.u.mass, |k| k / 1e3), 1.0, "kg"),
                        "IFCQUANTITYTIME" => (k("SECOND", 1).unwrap_or(self.u.time()), 1.0, "s"),
                        "IFCQUANTITYCOUNT" => (1.0, 1.0, ""),
                        _ => continue,
                    };
                    let was = (k != then).then(|| {
                        let before_kg = ty == "IFCQUANTITYWEIGHT";
                        Box::new(Was { value: PVal::Real(v * then), unit, k: k / then, off: 0.0, before_kg })
                    });
                    o.put_was(format!("{name}.{qn}"), PVal::Real(v * k), unit, was);
                }
                o.list(QSETS, name);
            }
            _ => {}
        }
    }

    fn prop(&self, o: &mut Out, set: &str, p: u32, depth: usize) {
        if super::tess::visit(super::tess::PROPS, depth).is_err() {
            return;
        }
        let f = self.f;
        let Some(pa) = f.leaf(p) else { return };
        let pe: &[Value] = &pa;
        let Some(pn) = Rd::at(pe, 0).as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        let key = if depth == 0 && set == OWN_SET { pn.to_string() } else { format!("{set}.{pn}") };
        let u = self.u;
        type Read<'r> = &'r dyn Fn(&Value, Option<u32>) -> Option<(PVal, &'static str)>;
        let list = |one: Read, i: usize, own: Option<u32>| -> Option<(PVal, &'static str)> {
            let vs: Vec<_> = Rd::at(pe, i)
                .as_list()?
                .iter()
                .filter_map(|v| one(v, own))
                .collect();
            match vs.len() {
                0 => None,
                1 => vs.into_iter().next(),
                _ => {
                    let unit = vs[0].1;
                    let t = vs
                        .iter()
                        .map(|v| text_of(&v.0))
                        .collect::<Vec<_>>()
                        .join("; ");
                    Some((PVal::Text(t), unit))
                }
            }
        };
        let ty = f.type_of(p).unwrap_or("");
        if ty == "IFCCOMPLEXPROPERTY" && depth < 4 {
            for c in Rd::refs_at(pe, 3) {
                self.prop(o, &key, c, depth + 1);
            }
            return;
        }
        let read = |one: Read| match ty {
            "IFCPROPERTYSINGLEVALUE" => one(Rd::at(pe, 2), Rd::at(pe, 3).as_ref()),
            "IFCPROPERTYENUMERATEDVALUE" => {
                // The unit lives on the referenced IfcPropertyEnumeration (arg 2).
                let own = Rd::at(pe, 3)
                    .as_ref()
                    .and_then(|r| f.leaf(r))
                    .and_then(|a| Rd::at(&a, 2).as_ref());
                list(one, 2, own)
            }
            "IFCPROPERTYLISTVALUE" => list(one, 2, Rd::at(pe, 3).as_ref()),
            "IFCPROPERTYBOUNDEDVALUE" => {
                let own = Rd::at(pe, 4).as_ref();
                let (hi, lo) = (one(Rd::at(pe, 2), own), one(Rd::at(pe, 3), own));
                match (lo, hi) {
                    (Some(l), Some(h)) => Some((
                        PVal::Text(format!("{}..{}", text_of(&l.0), text_of(&h.0))),
                        l.1,
                    )),
                    (a, b) => a.or(b),
                }
            }
            "IFCPROPERTYREFERENCEVALUE" => Rd::at(pe, 3)
                .as_ref()
                .and_then(|r| self.name_of(r, 0).or_else(|| self.name_of(r, 2)))
                .map(|s| (PVal::Text(s), "")),
            _ => None,
        };
        // a value an earlier version may have read otherwise
        let sample = std::cell::RefCell::new(None);
        let now = read(&|v, own| {
            let differs = own.is_some() || matches!(v, Value::Typed(t, _) if t == "IFCMASSMEASURE" || u.declared(t).is_some());
            if differs && sample.borrow().is_none() {
                *sample.borrow_mut() = Some((v.clone(), own));
            }
            value_own(f, u, v, own)
        });
        if let Some((v, unit)) = now {
            if let ("IFCPROPERTYSINGLEVALUE", Value::Typed(t, _)) = (ty, Rd::at(pe, 2)) {
                o.1.insert(key.clone(), t.clone());
            }
            let was = sample.into_inner().and_then(|(s, own)| {
                [false, true].into_iter().find_map(|before_kg| {
                    let then = earlier(u, before_kg);
                    let old = read(&|v, own| value_earlier(f, &then, v, own)).filter(|o| o.0 != v || o.1 != unit)?;
                    let (k, off) = between(f, u, &then, &s, own)?;
                    Some(Box::new(Was { value: old.0, unit: old.1, k, off, before_kg }))
                })
            });
            o.put_was(key, v, unit, was);
        }
    }

    /// A length quantity of the element (`set`.`name`), in metres; IFC2X3 names every
    /// quantity set BaseQuantities.
    pub fn length_quantity(&self, id: u32, set: &str, name: &str) -> Option<f64> {
        self.length_in(id, set, name).or_else(|| self.length_in(id, "BaseQuantities", name))
    }

    fn length_in(&self, id: u32, set: &str, name: &str) -> Option<f64> {
        let f = self.f;
        for &qs in self.props.get(&id).into_iter().flatten() {
            if f.type_of(qs) != Some("IFCELEMENTQUANTITY") || f.str_at(qs, 2) != Some(set) {
                continue;
            }
            for q in refs_of(f.args(qs).get(5)) {
                if f.type_of(q) == Some("IFCQUANTITYLENGTH") && f.str_at(q, 0) == Some(name) {
                    // a quantity that names its own unit is in that unit, not the project's
                    let k = f
                        .args(q)
                        .get(2)
                        .and_then(Value::as_ref)
                        .and_then(|u| unit_k(f, u, "METRE", 1, 0))
                        .unwrap_or(self.u.length);
                    return f.args(q).get(3).and_then(Value::as_f64).map(|v| v * k).filter(|v| v.is_finite());
                }
            }
        }
        None
    }

    /// All data of an element as properties.
    pub fn element(&self, id: u32) -> Vec<PProp> {
        let f = self.f;
        let mut o = Out(vec![], Default::default());
        let Some(e) = f.get(id) else { return o.0 };
        o.text("IFC.Class", f.type_of(id));
        o.text("IFC.GlobalId", Rd::arg(e, 0).as_str());
        o.text("IFC.Name", Rd::arg(e, 2).as_str());
        o.text("IFC.Description", Rd::arg(e, 3).as_str());
        o.text("IFC.ObjectType", Rd::arg(e, 4).as_str());
        o.text("IFC.Tag", Rd::arg(e, 7).as_str());
        o.text("IFC.PredefinedType", Rd::arg(e, 8).as_enum());
        let mut type_vals: Vec<PProp> = vec![];
        if let Some(t) = self.typed.get(&id) {
            o.text("IFC.Type", self.name_of(*t, 2).as_deref());
            o.text("IFC.TypeClass", f.type_of(*t));
            // the exporter writes the type back under this id
            o.text(TYPE_GID, self.name_of(*t, 0).as_deref());
            if let Some(te) = f.get(*t) {
                for ps in Rd::refs(te, 5) {
                    self.set(&mut o, ps);
                }
                // properties only the type has: the exporter writes them back on the type
                let own = self.set_keys(self.props.get(&id).into_iter().flatten().copied());
                // values the type gave a property the element states again with its own
                let from_type = self.set_keys(Rd::refs(te, 5).into_iter());
                type_vals = o.0.iter().filter(|p| from_type.contains(&p.key) && own.contains(&p.key)).cloned().collect();
                let only: Vec<String> = self
                    .set_keys(Rd::refs(te, 5).into_iter())
                    .into_iter()
                    .filter(|k| !own.contains(k) && !k.contains(';'))
                    .collect();
                if !only.is_empty() {
                    o.text(TYPE_SETS, Some(only.join(";").as_str()));
                }
            }
        }
        for ps in self.props.get(&id).into_iter().flatten() {
            self.set(&mut o, *ps);
        }
        for PProp { key, value, unit, was } in type_vals {
            let now = o.0.iter().find(|p| p.key == key).map(|p| text_of(&p.value));
            if now.is_some_and(|n| n != text_of(&value)) {
                o.put_was(format!("{TYPE_VALUE}{key}"), value, &unit, was);
            }
        }
        if let Some(m) = self.material_of(id) {
            let (mut names, mut layers) = (vec![], vec![]);
            self.materials(m, &mut names, &mut layers, 0);
            names.dedup();
            if !names.is_empty() {
                o.put("Material.Name".into(), PVal::Text(names.join(" / ")), "");
            }
            if !layers.is_empty() {
                o.put("Material.Layers".into(), PVal::Text(layers.join("; ")), "");
            }
        }
        let mut parts: std::collections::BTreeMap<String, serde_json::Value> = Default::default();
        for c in self.classif.get(&id).into_iter().flatten() {
            let Some(ce) = f.get(*c) else { continue };
            if f.type_of(*c) != Some("IFCCLASSIFICATIONREFERENCE") {
                continue;
            }
            let sys = Rd::arg(ce, 3).as_ref();
            let src = sys
                .and_then(|s| self.name_of(s, 3))
                .unwrap_or_else(|| "Classification".into());
            let code = [Rd::arg(ce, 1).as_str(), Rd::arg(ce, 2).as_str()]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !code.is_empty() {
                o.put(format!("Classification.{src}"), PVal::Text(code), "");
                let s = |e: &Entity, i: usize| Rd::arg(e, i).as_str().filter(|s| !s.is_empty()).map(str::to_string);
                let p = parts.entry(src).or_insert_with(|| {
                    let se = sys.filter(|s| f.type_of(*s) == Some("IFCCLASSIFICATION")).and_then(|s| f.get(s));
                    serde_json::json!({
                        "source": se.and_then(|e| s(e, 0)),
                        "edition": se.and_then(|e| s(e, 1)),
                        "refs": [],
                    })
                });
                if let Some(refs) = p["refs"].as_array_mut() {
                    refs.push(serde_json::json!({"id": s(ce, 1), "name": s(ce, 2), "location": s(ce, 0)}));
                }
            }
        }
        // the reference as the file has it, so an export writes it back unchanged
        for (src, p) in parts {
            o.put(format!("{CLASS_REFS}{src}"), PVal::Text(p.to_string()), "");
        }
        let types: serde_json::Map<String, serde_json::Value> = std::mem::take(&mut o.1)
            .into_iter()
            .filter(|(k, _)| o.0.iter().any(|p| &p.key == k))
            .map(|(k, t)| (k, serde_json::Value::String(t)))
            .collect();
        if !types.is_empty() {
            o.put(VALUE_TYPES.into(), PVal::Text(serde_json::Value::Object(types).to_string()), "");
        }
        o.0
    }
}

/// Compound plane angle (deg, min, s, millionths) → decimal degrees.
fn compound(v: &Value) -> Option<f64> {
    let l = v.as_list()?;
    let p: Vec<f64> = l.iter().filter_map(Value::as_f64).collect();
    let (d, m, s, us) = (
        *p.first()?,
        p.get(1).copied().unwrap_or(0.0),
        p.get(2).copied().unwrap_or(0.0),
        p.get(3).copied().unwrap_or(0.0),
    );
    // all parts share the sign of the degrees
    Some(d + m / 60.0 + (s + us * 1e-6) / 3600.0)
}

fn ent_of<'a>(f: &'a StepFile, ty: &str) -> Option<&'a Entity> {
    f.iter().find(|x| x.1 == ty).and_then(|x| f.get(x.0))
}

/// Single values of a property set of the first site, with their units; a later set of the same
/// name adds nothing.
fn site_pset(f: &StepFile, name: &str) -> Option<Vec<(String, Value, Option<u32>)>> {
    let site = f.iter().find(|x| x.1 == "IFCSITE")?.0;
    for (rel, _) in f.iter().filter(|x| x.1 == "IFCRELDEFINESBYPROPERTIES") {
        let Some(r) = f.get(rel) else { continue };
        if !Rd::arg(r, 4).as_list().is_some_and(|l| l.iter().any(|v| v.as_ref() == Some(site))) {
            continue;
        }
        let Some(set) = Rd::arg(r, 5).as_ref().filter(|s| f.type_of(*s) == Some("IFCPROPERTYSET")).and_then(|s| f.get(s)) else {
            continue;
        };
        if Rd::arg(set, 2).as_str() != Some(name) {
            continue;
        }
        let ids = Rd::arg(set, 4).as_list().unwrap_or_default().iter().filter_map(Value::as_ref);
        let one = |p: u32| {
            let e = f.get(p).filter(|_| f.type_of(p) == Some("IFCPROPERTYSINGLEVALUE"))?;
            Some((Rd::arg(e, 0).as_str()?.to_string(), Rd::arg(e, 2).clone(), Rd::arg(e, 3).as_ref()))
        };
        return Some(ids.filter_map(one).collect());
    }
    None
}

/// The map conversion of a file, lengths in metres.
#[derive(Default)]
struct MapConversion {
    /// Easting, northing, orthogonal height.
    at: [Option<f64>; 3],
    x_axis: [Option<f64>; 2],
    /// As written: map units per project unit.
    scale: Option<f64>,
    /// Metres per map unit.
    map_unit: f64,
    /// Name, description, geodetic datum, vertical datum, projection, zone of the system.
    crs: Option<[Option<String>; 6]>,
}

impl MapConversion {
    /// IfcMapConversion, or in IFC2X3 the property sets of the georeferencing guide on the site.
    fn read(f: &StepFile, u: &Units) -> Option<Self> {
        let clean = |v: &Value| v.as_str().map(str::to_string);
        if let Some(m) = ent_of(f, "IFCMAPCONVERSION") {
            let crs = Rd::arg(m, 1).as_ref().and_then(|c| f.get(c));
            let map_unit = crs
                .and_then(|c| Rd::arg(c, 6).as_ref())
                .and_then(|x| unit_k(f, x, "METRE", 1, 0))
                .unwrap_or(u.length);
            let at = |i: usize| Rd::arg(m, i).as_f64().filter(|v| v.is_finite());
            return Some(Self {
                at: [2, 3, 4].map(|i| at(i).map(|v| v * map_unit)),
                x_axis: [at(5), at(6)],
                scale: at(7),
                map_unit,
                crs: crs.map(|c| [0, 1, 2, 3, 4, 5].map(|i| clean(Rd::arg(c, i)))),
            });
        }
        let map = site_pset(f, "ePSet_MapConversion")?;
        let crs = site_pset(f, "ePSet_ProjectedCRS");
        let num = |n: &str| map.iter().find(|p| p.0 == n).and_then(|p| p.1.as_f64()).filter(|v| v.is_finite());
        let word = |n: &str| crs.as_ref()?.iter().find(|p| p.0 == n).and_then(|p| clean(&p.1));
        let own = map.iter().filter(|p| p.0 == "Eastings").find_map(|p| unit_k(f, p.2?, "METRE", 1, 0));
        let named = word("MapUnit").and_then(|w| {
            let w = w.trim().to_uppercase();
            si_prefix(Some(w.strip_suffix("METRE")?).filter(|p| !p.is_empty()))
        });
        let mut map_unit = own.or(named).unwrap_or(u.length);
        // the guide gives the numbers in the map unit; a file that gives them in its own unit
        // shows by coordinates no system has
        let far = [num("Eastings"), num("Northings")].into_iter().flatten().fold(0.0f64, |a, v| a.max(v.abs()));
        if own.is_none() && far * map_unit > 1e8 {
            map_unit = u.length;
        }
        let names = ["Name", "Description", "GeodeticDatum", "VerticalDatum", "MapProjection", "MapZone"];
        Some(Self {
            at: ["Eastings", "Northings", "OrthogonalHeight"].map(|n| num(n).map(|v| v * map_unit)),
            x_axis: ["XAxisAbscissa", "XAxisOrdinate"].map(num),
            scale: num("Scale"),
            map_unit,
            crs: crs.is_some().then(|| names.map(word)),
        })
    }

    /// Metres on the map per metre of the project. Files differ in whether the written scale
    /// holds the change of unit too: of the two readings the one near 1 is meant.
    fn plan_scale(&self, u: &Units) -> f64 {
        let raw = self.scale.filter(|v| *v > 0.0 && *v <= 1e6).unwrap_or(1.0);
        let with_unit = raw * self.map_unit / u.length;
        if with_unit.ln().abs() < raw.ln().abs() {
            // the division by the unit leaves a last digit
            (with_unit * 1e12).round() / 1e12
        } else {
            raw
        }
    }
}

/// Coordinate system of the file: IfcProjectedCRS name (code) and description, vertical datum,
/// and the map conversion base point (project length unit -> metres) with true north and scale.
/// `None`: no map conversion or a CRS without a name.
pub fn site_crs(f: &StepFile, u: &Units) -> Option<ddc_model::SiteProps> {
    let m = MapConversion::read(f, u)?;
    let crs = m.crs.as_ref()?;
    let text = |i: usize| crs[i].as_ref().map(|t| t.trim().to_string());
    let raw = text(0).filter(|c| !c.is_empty())?;
    let short = |t: String| t.chars().take(200).collect::<String>();
    // a name that is not AUTHORITY:CODE is kept as the readable name, with no code
    let (code, name) = if ddc_model::crs_code_valid(&raw) {
        (raw, text(1).map(short).unwrap_or_default())
    } else {
        (String::new(), short(raw))
    };
    let north = match m.x_axis {
        [Some(a), Some(b)] => -b.atan2(a).to_degrees(),
        _ => 0.0,
    };
    let vertical = text(3).filter(|v| ddc_model::crs_code_valid(v)).unwrap_or_default();
    Some(ddc_model::SiteProps {
        scale: m.plan_scale(u),
        north_deg: north,
        base: (m.at[0]?, m.at[1]?, m.at[2].unwrap_or(0.0)),
        crs_code: code,
        crs_name: name,
        crs_vertical: vertical,
        ..Default::default()
    })
}

/// Survey points of the file (`DDC_SurveyPoints` on the site), metres.
pub fn survey_points(f: &StepFile, u: &Units) -> Vec<ddc_model::SurveyPoint> {
    let Some(set) = site_pset(f, crate::ifc::SURVEY_SET) else { return vec![] };
    let get = |i: usize, n: &str| set.iter().find(|p| p.0 == format!("Point{i}.{n}"));
    let len = |i: usize, n: &str| {
        let p = get(i, n)?;
        let k = p.2.and_then(|x| unit_k(f, x, "METRE", 1, 0)).unwrap_or(u.length);
        p.1.as_f64().map(|v| v * k).filter(|v| v.is_finite())
    };
    let point = |i: usize| {
        Some(ddc_model::SurveyPoint {
            name: get(i, "Name").and_then(|p| p.1.as_str()).unwrap_or_default().chars().take(200).collect(),
            at: (len(i, "X")?, len(i, "Y")?, len(i, "Z")?),
            real: (len(i, "Eastings")?, len(i, "Northings")?, len(i, "Height")?),
        })
    };
    (1..=2).map_while(point).collect()
}

/// Project georeferencing: map conversion, CRS, true north, site reference point.
pub fn georef(f: &StepFile, u: &Units) -> Vec<PProp> {
    let mut o = Out(vec![], Default::default());
    let real = |o: &mut Out, k: &str, v: Option<f64>, unit: &str| {
        if let Some(v) = v.filter(|v| v.is_finite()) {
            o.put(k.to_string(), PVal::Real(v), unit);
        }
    };
    if let Some(m) = MapConversion::read(f, u) {
        real(&mut o, "Georef.Eastings", m.at[0], "m");
        real(&mut o, "Georef.Northings", m.at[1], "m");
        real(&mut o, "Georef.OrthogonalHeight", m.at[2], "m");
        if let [Some(a), Some(b)] = m.x_axis {
            real(&mut o, "Georef.XAxisRotation", Some(b.atan2(a).to_degrees()), "deg");
        }
        real(&mut o, "Georef.Scale", m.scale.map(|_| m.plan_scale(u)), "");
        if let Some(c) = &m.crs {
            o.text("Georef.CRS", c[0].as_deref());
            o.text("Georef.GeodeticDatum", c[2].as_deref());
            o.text("Georef.VerticalDatum", c[3].as_deref());
            o.text("Georef.MapProjection", c[4].as_deref());
            o.text("Georef.MapZone", c[5].as_deref());
        }
    }
    for (id, ty) in f.iter() {
        if ty != "IFCGEOMETRICREPRESENTATIONCONTEXT" {
            continue;
        }
        let Some(c) = f.get(id) else { continue };
        let tn = Rd::arg(c, 5).as_ref().and_then(|d| f.get(d));
        let xy = tn
            .and_then(|d| Rd::arg(d, 0).as_list())
            .map(|l| l.iter().filter_map(Value::as_f64).collect::<Vec<_>>());
        if let Some([x, y, ..]) = xy.as_deref() {
            // angle of true north from the project +Y axis, counter-clockwise
            real(
                &mut o,
                "Georef.TrueNorth",
                Some((-x).atan2(*y).to_degrees()),
                "deg",
            );
            break;
        }
    }
    if let Some(s) = ent_of(f, "IFCSITE") {
        real(&mut o, "Site.Latitude", compound(Rd::arg(s, 9)), "deg");
        real(&mut o, "Site.Longitude", compound(Rd::arg(s, 10)), "deg");
        real(
            &mut o,
            "Site.Elevation",
            Rd::arg(s, 11).as_f64().map(|v| v * u.length),
            "m",
        );
        o.text("Site.Name", Rd::arg(s, 2).as_str());
    }
    o.0
}
