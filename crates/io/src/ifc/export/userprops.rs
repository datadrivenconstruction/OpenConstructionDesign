// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element properties (`prop` table) as property sets. A value whose stored unit label is not
//! the project unit of its measure is written in that unit with the unit entity of its own
//! (one per distinct label); project-unit values keep `$`.

mod rows;

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::types::Value;

use super::super::step::{list, r, real, text};
use super::{db, s, Ctx, NONE};
use rows::{Groups, Key, Row};

const WALL_COMMON: &str = "Pset_WallCommon";
const IS_EXTERNAL: &str = "IsExternal";

/// Value type the standard property sets fix for a property.
#[derive(Clone, Copy)]
enum Std {
    Bool,
    Label,
    Ident,
    Measure(&'static str),
}

/// Type of a property of a standard `Pset_*Common` set, as the property set definitions give it.
fn standard(set: &str, name: &str) -> Option<Std> {
    if !(set.starts_with("Pset_") && set.ends_with("Common")) {
        return None;
    }
    Some(match name {
        "IsExternal" | "LoadBearing" | "Combustible" | "Compartmentation" | "SelfClosing"
        | "SmokeStop" | "FireExit" | "HandicapAccessible" => Std::Bool,
        "FireRating" | "AcousticRating" | "SurfaceSpreadOfFlame" | "SecurityRating"
        | "Status" => Std::Label,
        "Reference" => Std::Ident,
        "ThermalTransmittance" => Std::Measure("IFCTHERMALTRANSMITTANCEMEASURE"),
        "GlazingAreaFraction" => Std::Measure("IFCPOSITIVERATIOMEASURE"),
        _ => return None,
    })
}

/// Derived from the file itself on import; writing them back would duplicate its sets. A
/// quantity set of the file is written unless the exporter computed one of that name.
const SKIP: [&str; 4] = ["IFC.", "Material.", "DDC_", "Classification."];

/// Switches the program keeps as properties: nothing else in the file says them.
const KEPT: [&str; 2] = [ddc_model::COLUMN_LIMITS_ROOMS, ddc_model::CEILING_GRID];

enum Unit {
    /// Project unit, or a unit the reader takes from the measure type: `$`.
    Plain,
    Si {
        ty: &'static str,
        prefix: &'static str,
        name: &'static str,
    },
    /// `factor` of the project unit `base` (index into the project length/area/volume/angle units).
    Conv {
        ty: &'static str,
        name: &'static str,
        measure: &'static str,
        factor: f64,
        base: usize,
        dims: [i32; 7],
    },
    /// Product of SI units: (type, prefix, name, exponent).
    Derived {
        ty: &'static str,
        of: &'static [(&'static str, &'static str, &'static str, i32)],
    },
}

const KG: (&str, &str, &str, i32) = (".MASSUNIT.", ".KILO.", ".GRAM.", 1);
const PER_KG: (&str, &str, &str, i32) = (".MASSUNIT.", ".KILO.", ".GRAM.", -1);
const METRE: (&str, &str, &str, i32) = (".LENGTHUNIT.", NONE, ".METRE.", 1);
const PER_M: (&str, &str, &str, i32) = (".LENGTHUNIT.", NONE, ".METRE.", -1);
const PER_M2: (&str, &str, &str, i32) = (".AREAUNIT.", NONE, ".SQUARE_METRE.", -1);
const M3: (&str, &str, &str, i32) = (".VOLUMEUNIT.", NONE, ".CUBIC_METRE.", 1);
const PER_M3: (&str, &str, &str, i32) = (".VOLUMEUNIT.", NONE, ".CUBIC_METRE.", -1);
const PER_S: (&str, &str, &str, i32) = (".TIMEUNIT.", NONE, ".SECOND.", -1);
const PER_K: (&str, &str, &str, i32) = (".THERMODYNAMICTEMPERATUREUNIT.", NONE, ".KELVIN.", -1);
const WATT: (&str, &str, &str, i32) = (".POWERUNIT.", NONE, ".WATT.", 1);
const JOULE: (&str, &str, &str, i32) = (".ENERGYUNIT.", NONE, ".JOULE.", 1);

const LEN: &str = "IFCLENGTHMEASURE";
const AREA: &str = "IFCAREAMEASURE";
const VOL: &str = "IFCVOLUMEMEASURE";
const ANG: &str = "IFCPLANEANGLEMEASURE";

fn si(ty: &'static str, prefix: &'static str, name: &'static str) -> Unit {
    Unit::Si { ty, prefix, name }
}

/// "K" of a source read before temperatures were converted: the file's own number, whatever its unit.
const RAW_KELVIN: &str = "K?";

/// Relabels such temperatures among the units of the rows of element (`kind`, `id`).
fn raw_kelvin<'a>(model: &ddc_model::Model, kind: &str, id: i64, units: impl Iterator<Item = &'a mut String>) {
    let mut units = units.filter(|u| u.as_str() == "K").peekable();
    if units.peek().is_none() {
        return;
    }
    let raw = model.sql().prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM ext_ref e JOIN src_file f ON f.source=e.source WHERE e.ref=?2 \
         AND (e.kind=?1 OR ?1='opening' AND e.kind='opening_fill') AND f.format='ifc' AND instr(f.reader_version, ?3)=0)",
    );
    let raw = raw.and_then(|mut st| st.query_row(rusqlite::params![kind, id, crate::ifc::import::MEASURES_IN_SI], |r| r.get::<_, bool>(0)));
    if raw.unwrap_or(false) {
        units.for_each(|u| *u = RAW_KELVIN.to_string());
    }
}

fn spec(label: &str) -> Option<(&'static str, Unit)> {
    const L: &str = ".LENGTHUNIT.";
    const A: &str = ".AREAUNIT.";
    const V: &str = ".VOLUMEUNIT.";
    const M: &str = ".MASSUNIT.";
    Some(match label {
        "m" => (LEN, Unit::Plain),
        "m2" => (AREA, Unit::Plain),
        "m3" => (VOL, Unit::Plain),
        "mm" => (LEN, si(L, ".MILLI.", ".METRE.")),
        "cm" => (LEN, si(L, ".CENTI.", ".METRE.")),
        "km" => (LEN, si(L, ".KILO.", ".METRE.")),
        "mm2" => (AREA, si(A, ".MILLI.", ".SQUARE_METRE.")),
        "cm2" => (AREA, si(A, ".CENTI.", ".SQUARE_METRE.")),
        "mm3" => (VOL, si(V, ".MILLI.", ".CUBIC_METRE.")),
        "cm3" => (VOL, si(V, ".CENTI.", ".CUBIC_METRE.")),
        "kg" => ("IFCMASSMEASURE", si(M, ".KILO.", ".GRAM.")),
        "g" => ("IFCMASSMEASURE", si(M, NONE, ".GRAM.")),
        "ft" | "in" => {
            let (name, factor) = if label == "ft" {
                ("FOOT", 0.3048)
            } else {
                ("INCH", 0.0254)
            };
            let u = Unit::Conv {
                ty: L,
                name,
                measure: LEN,
                factor,
                base: 0,
                dims: [1, 0, 0, 0, 0, 0, 0],
            };
            (LEN, u)
        }
        "deg" => (
            ANG,
            Unit::Conv {
                ty: ".PLANEANGLEUNIT.",
                name: "DEGREE",
                measure: ANG,
                factor: std::f64::consts::PI / 180.0,
                base: 3,
                dims: [0; 7],
            },
        ),
        "K" => ("IFCTHERMODYNAMICTEMPERATUREMEASURE", si(".THERMODYNAMICTEMPERATUREUNIT.", NONE, ".KELVIN.")),
        "W/(m2K)" => ("IFCTHERMALTRANSMITTANCEMEASURE", Unit::Plain),
        RAW_KELVIN => ("IFCTHERMODYNAMICTEMPERATUREMEASURE", Unit::Plain),
        "\u{b0}C" => ("IFCTHERMODYNAMICTEMPERATUREMEASURE", si(".THERMODYNAMICTEMPERATUREUNIT.", NONE, ".DEGREE_CELSIUS.")),
        "s" => ("IFCTIMEMEASURE", si(".TIMEUNIT.", NONE, ".SECOND.")),
        "W" => ("IFCPOWERMEASURE", si(".POWERUNIT.", NONE, ".WATT.")),
        "Pa" => ("IFCPRESSUREMEASURE", si(".PRESSUREUNIT.", NONE, ".PASCAL.")),
        "N" => ("IFCFORCEMEASURE", si(".FORCEUNIT.", NONE, ".NEWTON.")),
        "A" => ("IFCELECTRICCURRENTMEASURE", si(".ELECTRICCURRENTUNIT.", NONE, ".AMPERE.")),
        "V" => ("IFCELECTRICVOLTAGEMEASURE", si(".ELECTRICVOLTAGEUNIT.", NONE, ".VOLT.")),
        "Hz" => ("IFCFREQUENCYMEASURE", si(".FREQUENCYUNIT.", NONE, ".HERTZ.")),
        "J" => ("IFCENERGYMEASURE", si(".ENERGYUNIT.", NONE, ".JOULE.")),
        "lm" => ("IFCLUMINOUSFLUXMEASURE", si(".LUMINOUSFLUXUNIT.", NONE, ".LUMEN.")),
        "lx" => ("IFCILLUMINANCEMEASURE", si(".ILLUMINANCEUNIT.", NONE, ".LUX.")),
        "m3/s" => ("IFCVOLUMETRICFLOWRATEMEASURE", Unit::Derived { ty: ".VOLUMETRICFLOWRATEUNIT.", of: &[M3, PER_S] }),
        "kg/s" => ("IFCMASSFLOWRATEMEASURE", Unit::Derived { ty: ".MASSFLOWRATEUNIT.", of: &[KG, PER_S] }),
        "m/s" => ("IFCLINEARVELOCITYMEASURE", Unit::Derived { ty: ".LINEARVELOCITYUNIT.", of: &[METRE, PER_S] }),
        "kg/m3" => ("IFCMASSDENSITYMEASURE", Unit::Derived { ty: ".MASSDENSITYUNIT.", of: &[KG, PER_M3] }),
        "W/(mK)" => ("IFCTHERMALCONDUCTIVITYMEASURE", Unit::Derived { ty: ".THERMALCONDUCTANCEUNIT.", of: &[WATT, PER_M, PER_K] }),
        "J/(kgK)" => ("IFCSPECIFICHEATCAPACITYMEASURE", Unit::Derived { ty: ".SPECIFICHEATCAPACITYUNIT.", of: &[JOULE, PER_KG, PER_K] }),
        "W/m2" => ("IFCHEATFLUXDENSITYMEASURE", Unit::Derived { ty: ".HEATFLUXDENSITYUNIT.", of: &[WATT, PER_M2] }),
        _ => return None,
    })
}

type Cache = BTreeMap<String, u32>;

/// Unit entity for `label`, created once; None for `$`.
fn unit_ent(c: &mut Ctx, cache: &mut Cache, base: [u32; 4], label: &str, u: &Unit) -> Option<u32> {
    if let Some(id) = cache.get(label) {
        return Some(*id);
    }
    let id = match u {
        Unit::Plain => return None,
        Unit::Si { ty, prefix, name } => {
            c.s.add("IFCSIUNIT", &[s("*"), s(ty), s(prefix), s(name)])
        }
        Unit::Conv {
            ty,
            name,
            measure,
            factor,
            base: b,
            dims,
        } => {
            let d: Vec<String> = dims.iter().map(|x| x.to_string()).collect();
            let dim = c.s.add("IFCDIMENSIONALEXPONENTS", &d);
            let m = c.s.add(
                "IFCMEASUREWITHUNIT",
                &[format!("{measure}({})", real(*factor)), r(base[*b])],
            );
            c.s.add("IFCCONVERSIONBASEDUNIT", &[r(dim), s(ty), text(name), r(m)])
        }
        Unit::Derived { ty, of } => {
            let mut els = vec![];
            for (kind, prefix, name, exp) in *of {
                let u = match *kind {
                    ".LENGTHUNIT." => base[0],
                    ".AREAUNIT." => base[1],
                    ".VOLUMEUNIT." => base[2],
                    _ => c.s.add("IFCSIUNIT", &[s("*"), s(kind), s(prefix), s(name)]),
                };
                els.push(c.s.add("IFCDERIVEDUNITELEMENT", &[r(u), exp.to_string()]));
            }
            // the fourth is IFC4X3's Name, cut again for IFC4
            c.s.add("IFCDERIVEDUNIT", &[list(&els), s(ty), s(NONE), s(NONE)])
        }
    };
    cache.insert(label.to_string(), id);
    Some(id)
}

/// `"1; 2.5"` as numbers when writing them back gives exactly this text.
fn numbers(t: &str) -> Option<Vec<f64>> {
    let v: Vec<f64> = t
        .split("; ")
        .map(|x| x.parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()?;
    let back = v
        .iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join("; ");
    (v.len() > 1 && back == t).then_some(v)
}

fn one(c: &mut Ctx, cache: &mut Cache, base: [u32; 4], n: &str, v: &Value, unit: &str) -> Option<u32> {
    one_as(c, cache, base, n, v, unit, None)
}

/// `one` with the measure type a file gave the value (IFCPOSITIVELENGTHMEASURE for a length),
/// used when it is a kind of the measure the unit gives.
fn one_as(
    c: &mut Ctx,
    cache: &mut Cache,
    base: [u32; 4],
    n: &str,
    v: &Value,
    unit: &str,
    file_ty: Option<&str>,
) -> Option<u32> {
    let known = spec(unit);
    let typed = |x: f64| match &known {
        Some((m, _)) => {
            let m = file_ty
                .filter(|t| t.ends_with(m.trim_start_matches("IFC")) && t.bytes().all(|b| b.is_ascii_uppercase()))
                .unwrap_or(*m);
            format!("{m}({})", real(x))
        }
        None => format!("IFCREAL({})", real(x)),
    };
    let ent = match v {
        Value::Integer(i) if unit.is_empty() => {
            return Some(c.s.add(
                "IFCPROPERTYSINGLEVALUE",
                &[text(n), s(NONE), format!("IFCINTEGER({i})"), s(NONE)],
            ));
        }
        Value::Text(t) => {
            let nums = numbers(t).filter(|_| unit.is_empty() || known.is_some());
            let Some(xs) = nums else {
                return Some(c.s.add(
                    "IFCPROPERTYSINGLEVALUE",
                    &[text(n), s(NONE), format!("IFCTEXT({})", text(t)), s(NONE)],
                ));
            };
            let items: Vec<String> = xs.into_iter().map(typed).collect();
            let u = match &known {
                Some((_, k)) => unit_ent(c, cache, base, unit, k),
                None => None,
            };
            return Some(c.s.add(
                "IFCPROPERTYLISTVALUE",
                &[
                    text(n),
                    s(NONE),
                    format!("({})", items.join(",")),
                    u.map_or(NONE.to_string(), r),
                ],
            ));
        }
        Value::Integer(i) => (*i as f64, typed(*i as f64)),
        Value::Real(x) if x.is_finite() => (*x, typed(*x)),
        _ => return None,
    };
    let u = match &known {
        Some((_, k)) => unit_ent(c, cache, base, unit, k),
        None => None,
    };
    Some(c.s.add(
        "IFCPROPERTYSINGLEVALUE",
        &[text(n), s(NONE), ent.1, u.map_or(NONE.to_string(), r)],
    ))
}

type Sets = BTreeMap<String, Vec<(String, Value, String)>>;

/// The phases are the truth of Status: a stored value of a phased element gives way.
fn phase_status(sets: &mut Sets, m: &super::phasing::Mark) {
    if m.set == super::phasing::PHASE_SET {
        return;
    }
    let props = sets.entry(m.set.to_string()).or_default();
    // OTHER, NOTKNOWN and free text say nothing about phases: they stay on a new element
    if m.status == ddc_model::Renovation::New && props.iter().any(|p| p.0 == "Status" && !matches!(&p.1, Value::Text(t) if ddc_model::Renovation::from_ifc(t).is_some())) {
        return;
    }
    props.retain(|p| p.0 != "Status");
    props.push(("Status".to_string(), Value::Text(m.status.ifc().to_string()), String::new()));
}

/// What the rows of one element say.
#[derive(Default)]
struct Element {
    sets: Sets,
    qsets: Option<Vec<String>>,
    vtypes: Option<BTreeMap<String, String>>,
    on_type: Option<Vec<String>>,
}

/// Sorts the rows of one element; its classification codes go to `classes`, written last.
fn element(
    c: &Ctx,
    at: &Key,
    found: Vec<Row>,
    marks: &[&super::phasing::Mark],
    classes: &mut BTreeMap<Key, Classes>,
) -> Element {
    let (k, id) = (at.0.as_str(), at.1);
    let mut el = Element::default();
    let split = |t: &str| t.split(';').map(str::to_string).collect::<Vec<_>>();
    let named: BTreeSet<String> = found
        .iter()
        .filter_map(|r| r.0.strip_prefix(crate::ifc::import::PLAIN_SET)?.strip_prefix('.').map(str::to_string))
        .collect();
    for (key, v, u) in found {
        if key == crate::ifc::import::TYPE_SETS {
            if let (Value::Text(t), true) = (&v, c.type_sets_on_type.contains(at)) {
                el.on_type = Some(split(t));
            }
            continue;
        }
        if key == crate::ifc::import::QSETS {
            if let Value::Text(t) = &v {
                el.qsets = Some(split(t));
            }
            continue;
        }
        if key == crate::ifc::import::VALUE_TYPES {
            if let Value::Text(t) = &v {
                if let Ok(serde_json::Value::Object(m)) = serde_json::from_str(t) {
                    let m = m.into_iter().filter_map(|(k, t)| Some((k, t.as_str()?.to_string()))).collect();
                    el.vtypes = Some(m);
                }
            }
            continue;
        }
        let refs = key.strip_prefix(crate::ifc::import::CLASS_REFS);
        if let Some(sys) = refs.or_else(|| key.strip_prefix(CLASS)).filter(|s| !s.is_empty()) {
            if let (Value::Text(t), true) = (&v, c.prod.contains_key(at)) {
                let e = classes.entry(at.clone()).or_default().entry(sys.to_string()).or_default();
                if refs.is_some() {
                    e.1 = serde_json::from_str(t).ok();
                } else {
                    e.0 = Some(t.clone());
                }
            }
            continue;
        }
        // the project's `Site.*` and `Georef.*` come back on IfcSite and the map conversion
        // (`topo`), a stair's flight set on its flights (`stairs`)
        let derived = (k == "project" && (key.starts_with("Site.") || key.starts_with("Georef.")))
            || (k == "stair" && key.starts_with(crate::ifc::import::FLIGHT_SET));
        // the import's own mark is not a property of the element
        if derived || key == crate::ifc::import::MADE_KEY || (SKIP.iter().any(|p| key.starts_with(p)) && !KEPT.contains(&key.as_str())) || !c.prod.contains_key(at) {
            continue;
        }
        let plain = if named.contains(&key) { crate::ifc::import::OWN_SET } else { crate::ifc::import::PLAIN_SET };
        let (set, name) = key.split_once('.').unwrap_or((plain, key.as_str()));
        let fill = !c.fill_of.is_empty() && k == "opening";
        let props = el.sets.entry(set.to_string()).or_default();
        if fill {
            // the opening's own value comes after the one of its component and wins
            props.retain(|p| p.0 != name);
        }
        props.push((name.to_string(), v, u));
    }
    for m in marks {
        phase_status(&mut el.sets, m);
    }
    el
}

/// One property set per (element, set name) from the model's `prop` rows.
pub(super) fn write(
    c: &mut Ctx,
    model: &ddc_model::Model,
    base: [u32; 4],
    wall_ext: &BTreeMap<i64, bool>,
    marks: &BTreeMap<(String, i64), super::phasing::Mark>,
) -> Result<(), String> {
    let mut all = model.sql().prepare(rows::ALL).or_else(db)?;
    let mut of_comp = model.sql().prepare(rows::OF_COMP).or_else(db)?;
    let mut classes: BTreeMap<Key, Classes> = BTreeMap::new();
    let mut marked: BTreeMap<Key, Vec<&super::phasing::Mark>> = BTreeMap::new();
    // phased walls wait for their turn below: Status follows the computed IsExternal
    for ((k, id), m) in marks {
        if k == "wall" && wall_ext.contains_key(id) && c.prod.contains_key(&("wall".to_string(), *id)) {
            continue;
        }
        // before `entry`: footings carry only this set and have no product to write sets on
        if m.set == super::phasing::PHASE_SET {
            continue;
        }
        let key = match k.as_str() {
            "opening_fill" => "opening",
            k => k,
        };
        marked.entry((key.to_string(), *id)).or_default().push(m);
    }
    let mut cache = Cache::new();
    // project parameter values, in the set their group names (DDC_Parameters without one)
    let mut pvals = params(c, model, base, &mut cache)?;
    ratings(c, model, base, &mut cache, &mut pvals)?;
    // Elements in key order, each wall's computed flag joined to its sets only when its turn
    // comes: the sets of every wall together are hundreds of megabytes on a large model.
    let walls: Vec<(i64, bool)> = wall_ext
        .iter()
        .filter(|(id, _)| c.prod.contains_key(&("wall".to_string(), **id)))
        .map(|(id, ext)| (*id, *ext))
        .collect();
    let mut walls = walls.into_iter().peekable();
    let extra: BTreeSet<Key> = marked.keys().cloned().collect();
    let mut groups = Groups::new(&mut all, &mut of_comp, c.fill_of.clone(), extra).or_else(db)?;
    loop {
        let next_wall = walls.peek().map(|w| ("wall", w.0));
        let next_stored = groups.peek().map(|(k, id)| (k.as_str(), *id));
        let wall_turn = match (next_wall, next_stored) {
            (None, None) => break,
            (Some(w), Some(b)) => w <= b,
            (w, _) => w.is_some(),
        };
        let take = !wall_turn || next_stored == next_wall;
        let group = if take { groups.next().or_else(db)? } else { None };
        let stored = group.map(|(key, mut found)| {
            raw_kelvin(model, &key.0, key.1, found.iter_mut().map(|r| &mut r.2));
            let marks = marked.get(&key).map_or(&[][..], Vec::as_slice);
            let el = element(c, &key, found, marks, &mut classes);
            (key, el)
        });
        let ((k, id), el) = match walls.next_if(|_| wall_turn) {
            Some((id, ext)) => {
                let mut el = stored.map(|x| x.1).unwrap_or_default();
                wall_sets(&mut el.sets, model, id, ext);
                if let Some(m) = marks.get(&("wall".to_string(), id)) {
                    phase_status(&mut el.sets, m);
                }
                (("wall".to_string(), id), el)
            }
            None => match stored {
                Some(x) => x,
                None => break,
            },
        };
        // rows of an element this export does not write leave no set, and there is no product
        if el.sets.is_empty() {
            continue;
        }
        let ent = target(c, &k, id);
        let Element { sets, qsets, vtypes, on_type } = el;
        let (qs, vt, typed) = (qsets.as_ref(), vtypes.as_ref(), on_type.as_ref());
        for (set, props) in sets {
            // properties written on the type object (`elem_types`)
            let props: Vec<_> = props.into_iter().filter(|p| p.0 == "Status" || !typed.is_some_and(|t| t.contains(&format!("{set}.{}", p.0)))).collect();
            if props.is_empty() {
                continue;
            }
            if qs.is_some_and(|q| q.contains(&set)) {
                // an IFC2X3 BaseQuantities set holds the standard ones the export writes itself
                let base_set = set == "BaseQuantities";
                // sides read are stale once the slab or raft is no rectangle; those that still fit an
                // outline close to a rectangle stay
                let slab_set = base_set || set == "Qto_SlabBaseQuantities";
                let own = slab_set && matches!(k.as_str(), "slab" | "raft");
                let near = c.near_rects.get(&(k.clone(), id)).copied();
                let thick = k == "slab" && c.thick_depths.contains(&id);
                let fits = |v: &Value, side: f64| number(v).is_some_and(|x| (x - side).abs() <= 0.01 * side);
                let stale = |p: &(String, Value, String)| match p.0.as_str() {
                    "Width" => true,
                    "Length" => !near.is_some_and(|s| fits(&p.1, s.0)),
                    "Depth" => !thick && !near.is_some_and(|s| fits(&p.1, s.1)),
                    _ => false,
                };
                let mut props: Vec<_> = props
                    .into_iter()
                    .filter(|p| !(base_set && c.has_quantity(ent, &text(&p.0))) && !(own && stale(p)))
                    .collect();
                if slab_set && !own {
                    if c.class_of.get(&ent).is_some_and(|n| n.starts_with("IFCSLAB")) {
                        thickness_as_width(&mut props);
                    }
                }
                // a set the export computed keeps its own; what the file measured beyond it
                // goes in a second set of the same name that the post pass merges
                if !props.is_empty() {
                    quantities(c, &k, id, ent, &set, &props);
                }
                continue;
            }
            if set.starts_with("Qto_") {
                continue;
            }
            // a parameter of the same name in this set wins over the stored property
            let ps = pvals.remove(&(k.clone(), id, set.clone())).unwrap_or_default();
            let props: Vec<_> = props.into_iter().filter(|(n, ..)| !ps.iter().any(|(pn, _)| pn.eq_ignore_ascii_case(n))).collect();
            let mut ids = values(c, &mut cache, base, &set, &props, vt);
            ids.extend(ps.iter().map(|p| p.1));
            if ids.is_empty() {
                continue;
            }
            let gk = format!("uprop-{k}-{set}");
            let ps = c.rooted("IFCPROPERTYSET", &gk, id, &set, &[list(&ids)]);
            c.rel(
                "IFCRELDEFINESBYPROPERTIES",
                &format!("{gk}-rel"),
                id,
                &[list(&[ent]), r(ps)],
            );
        }
    }
    // the parameter wins over a stored code; the parts of the file's reference stay for a code
    // that is still the same
    for (at, by) in param_codes(c, model)? {
        let el = classes.entry(at).or_default();
        for (sys, code) in by {
            el.entry(sys).or_default().0 = Some(code);
        }
    }
    classify(c, &classes);
    for ((k, id, set), ps) in pvals {
        let ent = target(c, &k, id);
        let gk = if set == PARAM_SET { format!("uparam-{k}") } else { format!("uprop-{k}-{set}") };
        let ids: Vec<u32> = ps.iter().map(|p| p.1).collect();
        let s = c.rooted("IFCPROPERTYSET", &gk, id, &set, &[list(&ids)]);
        c.rel("IFCRELDEFINESBYPROPERTIES", &format!("{gk}-rel"), id, &[list(&[ent]), r(s)]);
    }
    depth(c, model)
}

/// Ratings and thermal transmittance an element has from its layered type, in the standard set
/// of its class; its own property or a project parameter of the name wins.
fn ratings(
    c: &mut Ctx,
    model: &ddc_model::Model,
    base: [u32; 4],
    cache: &mut Cache,
    pvals: &mut PVals,
) -> Result<(), String> {
    use ddc_model::type_facts::Layered;
    const HEAT: &str = "ThermalTransmittance";
    let lang = crate::words::model_lang(model, "en");
    let err = |e: ddc_model::Error| e.to_string();
    let (walls, slabs) = (model.type_ratings(Layered::Wall).map_err(err)?, model.type_ratings(Layered::Slab).map_err(err)?);
    for (kind, set, sql, of) in [
        ("wall", WALL_COMMON, "SELECT id, wtype FROM wall ORDER BY id", &walls),
        ("slab", "Pset_SlabCommon", "SELECT id, stype FROM slab ORDER BY id", &slabs),
        ("roof", "Pset_RoofCommon", "SELECT id, stype FROM roof ORDER BY id", &slabs),
        ("ceiling", "Pset_CoveringCommon", "SELECT id, stype FROM ceiling ORDER BY id", &slabs),
    ] {
        if of.is_empty() {
            continue;
        }
        let mut st = model.sql().prepare(sql).or_else(db)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))).or_else(db)?;
        let elems: Vec<(i64, Option<i64>)> = rows.collect::<Result<_, _>>().or_else(db)?;
        let mut st = model.sql().prepare("SELECT ref, key FROM prop WHERE kind=?1 AND key LIKE ?2||'.%'").or_else(db)?;
        let rows = st.query_map([kind, set], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).or_else(db)?;
        let own: BTreeSet<(i64, String)> = rows.collect::<Result<_, _>>().or_else(db)?;
        for (id, ty) in elems {
            let Some(t) = ty.and_then(|t| of.get(&t)).filter(|_| c.prod.contains_key(&(kind.to_string(), id))) else {
                continue;
            };
            let word = |s: &String| Some(Value::Text(s.clone())).filter(|_| !s.is_empty());
            let found = [("FireRating", word(&t.fire)), ("AcousticRating", word(&t.sound)), (HEAT, t.u.map(Value::Real))];
            let at = (kind.to_string(), id, set.to_string());
            for (name, v) in found {
                let param = pvals.get(&at).is_some_and(|p| p.iter().any(|x| x.0.eq_ignore_ascii_case(name)));
                let Some(v) = v.filter(|_| !param && !own.contains(&(id, format!("{set}.{name}")))) else { continue };
                let ids = match t.u.filter(|_| name == HEAT && !t.typical.is_empty()) {
                    Some(u) => {
                        let note = crate::words::text_with(&lang, "io.w.u_typical", &[("materials", t.typical.join(", ").as_str())]);
                        let u = format!("IFCTHERMALTRANSMITTANCEMEASURE({})", real(u));
                        vec![c.s.add("IFCPROPERTYSINGLEVALUE", &[text(name), text(&note), u, s(NONE)])]
                    }
                    None => values(c, cache, base, set, &[(name.to_string(), v, String::new())], None),
                };
                pvals.entry(at.clone()).or_default().extend(ids.into_iter().map(|e| (name.to_string(), e)));
            }
        }
    }
    Ok(())
}

/// One Pset_WallCommon per wall: IsExternal is merged into it, replacing a stored value.
fn wall_sets(sets: &mut Sets, model: &ddc_model::Model, id: i64, ext: bool) {
    let props = sets.entry(WALL_COMMON.to_string()).or_default();
    props.retain(|x| x.0 != IS_EXTERNAL);
    props.push((IS_EXTERNAL.to_string(), Value::Integer(i64::from(ext)), String::new()));
    if super::ext_walls::explicit(model, id).is_none() {
        sets.entry(super::ext_walls::COMPUTED_SET.to_string())
            .or_default()
            .push((
                super::ext_walls::COMPUTED_NAME.to_string(),
                Value::Integer(i64::from(ext)),
                String::new(),
            ));
    }
}

/// The property entities of one set of an element (`vt`: the value types its file gave).
fn values(
    c: &mut Ctx,
    cache: &mut Cache,
    base: [u32; 4],
    set: &str,
    props: &[(String, Value, String)],
    vt: Option<&BTreeMap<String, String>>,
) -> Vec<u32> {
    props
        .iter()
        .filter_map(|(n, v, u)| {
            let computed = set == super::ext_walls::COMPUTED_SET
                && n == super::ext_walls::COMPUTED_NAME;
            let kind = if computed {
                Some(Std::Bool)
            } else {
                standard(&set, n)
            };
            // a key read from `OWN_SET` has its type under the plain name
            let file_ty = vt.filter(|_| !computed).and_then(|m| match set {
                crate::ifc::import::OWN_SET => m.get(n),
                crate::ifc::import::PLAIN_SET => m.get(&format!("{set}.{n}")).or_else(|| m.get(n)),
                _ => m.get(&format!("{set}.{n}")),
            });
            let file_typed = file_ty.and_then(|t| as_type(t, v, u));
            // `PEnum_ElementStatus` is an enumeration, not a label
            if let (true, "Status", Value::Text(t)) = (kind.is_some(), n.as_str(), v) {
                if ddc_model::Renovation::from_ifc(t).is_some() {
                    return Some(c.s.add(
                        "IFCPROPERTYENUMERATEDVALUE",
                        &[text(n), s(NONE), format!("(IFCLABEL({}))", text(t)), s(NONE)],
                    ));
                }
            }
            let typed = file_typed.or_else(|| match (kind, v) {
                (Some(Std::Bool), Value::Integer(i)) => {
                    Some(format!("IFCBOOLEAN({})", if *i != 0 { ".T." } else { ".F." }))
                }
                (Some(Std::Label), Value::Text(t)) => {
                    Some(format!("IFCLABEL({})", text(t)))
                }
                (Some(Std::Ident), Value::Text(t)) => {
                    Some(format!("IFCIDENTIFIER({})", text(t)))
                }
                (Some(Std::Measure(m)), Value::Real(x))
                    if u.is_empty() && x.is_finite() =>
                {
                    Some(format!("{m}({})", real(*x)))
                }
                _ => None,
            });
            match typed {
                Some(val) => Some(c.s.add(
                    "IFCPROPERTYSINGLEVALUE",
                    &[text(n), s(NONE), val, s(NONE)],
                )),
                None => one_as(c, cache, base, n, v, u, file_ty.map(String::as_str)),
            }
        })
        .collect()
}

/// Property sets element (`kind`, `el`) has only from its imported type object, written for
/// that type's HasPropertySets.
pub(super) fn type_sets(c: &mut Ctx, model: &ddc_model::Model, base: [u32; 4], kind: &str, el: i64) -> Vec<u32> {
    let get = |key: &str| -> Option<String> {
        model
            .sql()
            .query_row(
                "SELECT value FROM prop WHERE kind=?1 AND ref=?2 AND key=?3",
                rusqlite::params![kind, el, key],
                |r| r.get::<_, String>(0),
            )
            .ok()
    };
    let names = get(crate::ifc::import::TYPE_SETS).unwrap_or_default();
    let vt: Option<BTreeMap<String, String>> = get(crate::ifc::import::VALUE_TYPES)
        .and_then(|t| match serde_json::from_str(&t) {
            Ok(serde_json::Value::Object(m)) => Some(m.into_iter().filter_map(|(k, t)| Some((k, t.as_str()?.to_string()))).collect()),
            _ => None,
        });
    let all: Vec<(String, Value, String)> = {
        let Ok(mut st) = model.sql().prepare("SELECT key, value, unit FROM prop WHERE kind=?1 AND ref=?2 ORDER BY key") else {
            return vec![];
        };
        let rows = st.query_map(rusqlite::params![kind, el], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        let mut v: Vec<(String, Value, String)> = rows.into_iter().flatten().flatten().collect();
        raw_kelvin(model, kind, el, v.iter_mut().map(|r| &mut r.2));
        v
    };
    let over: BTreeMap<String, (Value, String)> = all
        .iter()
        .filter_map(|(k, v, u)| Some((k.strip_prefix(crate::ifc::import::TYPE_VALUE)?.to_string(), (v.clone(), u.clone()))))
        .collect();
    let keys: Vec<String> = names.split(';').filter(|s| !s.is_empty()).map(str::to_string).chain(over.keys().cloned()).collect();
    if keys.is_empty() {
        return vec![];
    }
    let mut sets: Vec<&str> = keys.iter().filter_map(|k| k.split_once('.').map(|x| x.0)).collect();
    sets.dedup();
    let mut cache = Cache::new();
    let mut out = vec![];
    for set in sets {
        let props: Vec<(String, Value, String)> = all
            .iter()
            .filter(|(k, _, _)| keys.contains(k))
            .filter_map(|(k, v, u)| {
                let (v, u) = over.get(k).cloned().unwrap_or((v.clone(), u.clone()));
                Some((k.strip_prefix(set)?.strip_prefix('.')?.to_string(), v, u))
            })
            .collect();
        let ids = values(c, &mut cache, base, set, &props, vt.as_ref());
        if !ids.is_empty() {
            out.push(c.rooted("IFCPROPERTYSET", &format!("type-set-{kind}-{set}"), el, set, &[list(&ids)]));
        }
    }
    out
}

const CLASS: &str = "Classification.";

/// Per system: the code shown (`Classification.<system>`) and the references read from a file.
type Classes = BTreeMap<String, (Option<String>, Option<serde_json::Value>)>;

/// `Classification.<system>` codes as IfcClassificationReference: the file's references when the
/// code is still the one they show, else one reference with the code as its identification.
fn classify(c: &mut Ctx, classes: &BTreeMap<(String, i64), Classes>) {
    let mut systems: BTreeMap<(String, String, String), u32> = BTreeMap::new();
    for ((k, id), by) in classes {
        let ent = target(c, k, *id);
        for (sys, (code, parts)) in by {
            let Some(code) = code.as_deref().map(str::trim).filter(|s| !s.is_empty()) else { continue };
            let p = parts.as_ref();
            let txt = |v: Option<&serde_json::Value>| v.and_then(|v| v.as_str()).map(str::to_string);
            let file_refs: Vec<[Option<String>; 3]> = p
                .and_then(|p| p["refs"].as_array())
                .into_iter()
                .flatten()
                .map(|r| [txt(r.get("id")), txt(r.get("name")), txt(r.get("location"))])
                .collect();
            let shown = |r: &[Option<String>; 3]| {
                [&r[0], &r[1]].into_iter().flatten().cloned().collect::<Vec<_>>().join(" ")
            };
            let refs = if file_refs.last().is_some_and(|r| shown(r) == code) {
                file_refs
            } else {
                // the shown form is `<code> <name>`: the first word is the identification
                match code.split_once(char::is_whitespace) {
                    Some((id, name)) if format!("{id} {name}") == code && name == name.trim() => {
                        vec![[Some(id.to_string()), Some(name.to_string()), None]]
                    }
                    _ => vec![[Some(code.to_string()), None, None]],
                }
            };
            // Source is required in IFC2X3; the system name is all we know of a publisher
            let source = p.and_then(|p| txt(p.get("source"))).unwrap_or_else(|| sys.clone());
            let edition = p.and_then(|p| txt(p.get("edition"))).unwrap_or_default();
            let key = (sys.clone(), source.clone(), edition.clone());
            let cls = match systems.get(&key) {
                Some(&x) => x,
                None => {
                    let x = c.s.add(
                        "IFCCLASSIFICATION",
                        &[text(&source), text(&edition), s(NONE), text(sys), s(NONE), s(NONE), s(NONE)],
                    );
                    systems.insert(key, x);
                    x
                }
            };
            for (n, [rid, rname, loc]) in refs.iter().enumerate() {
                let opt = |v: &Option<String>| v.as_deref().map_or_else(|| s(NONE), text);
                let refe = c.s.add(
                    "IFCCLASSIFICATIONREFERENCE",
                    &[opt(loc), opt(rid), opt(rname), r(cls), s(NONE), s(NONE)],
                );
                c.rel(
                    "IFCRELASSOCIATESCLASSIFICATION",
                    &format!("uclass-{k}-{sys}-{n}"),
                    *id,
                    &[list(&[ent]), r(refe)],
                );
            }
        }
    }
}

/// `v` as the IFC value type `ty` a file gave it, when the stored value fits that type: text
/// types take text, booleans 0/1 (or "unknown" for a logical), numbers without a unit any
/// numeric type. Measures with a unit stay with `one`, which converts them.
fn as_type(ty: &str, v: &Value, unit: &str) -> Option<String> {
    const TEXT: [&str; 8] = [
        "IFCLABEL", "IFCTEXT", "IFCIDENTIFIER", "IFCDESCRIPTIVEMEASURE", "IFCURIREFERENCE",
        "IFCDATE", "IFCDATETIME", "IFCTIME",
    ];
    if !ty.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) || !ty.starts_with("IFC") {
        return None;
    }
    let boolean = matches!(ty, "IFCBOOLEAN" | "IFCLOGICAL");
    match v {
        Value::Text(t) if TEXT.contains(&ty) => Some(format!("{ty}({})", text(t))),
        Value::Text(t) if ty == "IFCLOGICAL" && t == "unknown" => Some(format!("{ty}(.U.)")),
        Value::Integer(i) if boolean => Some(format!("{ty}({})", if *i != 0 { ".T." } else { ".F." })),
        _ if boolean || TEXT.contains(&ty) || !unit.is_empty() => None,
        Value::Integer(i) => Some(format!("{ty}({i})")),
        Value::Real(x) if x.is_finite() => Some(format!("{ty}({})", real(*x))),
        _ => None,
    }
}

/// The set of the project parameters that name no group of their own.
const PARAM_SET: &str = ddc_model::PARAM_SET;

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Real(x) => Some(*x),
        Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

/// A raft of an earlier file states its full thickness as `Depth`, which in this set is a side
/// of the rectangle and never stands without `Length`: it is the `Width` where the thickness is
/// constant (area times thickness is the volume). The import drops it from our own files where the
/// edge is thickened; what another program said stays.
fn thickness_as_width(props: &mut [(String, Value, String)]) {
    const SAID: [&str; 5] = ["Depth", "Perimeter", "GrossArea", "GrossVolume", "NetVolume"];
    let known = |n: &str| SAID.contains(&n) || matches!(n, "GrossWeight" | "NetWeight");
    let of = |n: &str| props.iter().find(|p| p.0 == n).and_then(|p| number(&p.1));
    let [Some(depth), Some(_), Some(area), Some(volume), Some(net)] = SAID.map(of) else { return };
    if !props.iter().all(|p| known(&p.0)) || (net - volume).abs() > 1e-6 * volume.abs() {
        return;
    }
    // the numbers of another program are often rounded to the millimetre
    let slack = 1e-3 * volume.abs();
    if (depth * area - volume).abs() <= slack {
        for p in props.iter_mut().filter(|p| p.0 == "Depth") {
            p.0 = "Width".into();
        }
    }
}

/// A quantity set read from a file, written back as one: the kind of each quantity follows its
/// unit label (values are stored in metres, kilograms and seconds).
fn quantities(c: &mut Ctx, kind: &str, id: i64, ent: u32, set: &str, props: &[(String, Value, String)]) {
    let ids: Vec<u32> = props
        .iter()
        .filter_map(|(n, v, u)| {
            let x = match v {
                Value::Real(x) => *x,
                Value::Integer(i) => *i as f64,
                _ => return None,
            };
            let class = match u.as_str() {
                "m" => "IFCQUANTITYLENGTH",
                "m2" => "IFCQUANTITYAREA",
                "m3" => "IFCQUANTITYVOLUME",
                "kg" => "IFCQUANTITYWEIGHT",
                "s" => "IFCQUANTITYTIME",
                "" => "IFCQUANTITYCOUNT",
                _ => return None,
            };
            x.is_finite()
                .then(|| c.s.add(class, &[text(n), s(NONE), s(NONE), real(x), s(NONE)]))
        })
        .collect();
    if ids.is_empty() {
        return;
    }
    let gk = format!("uqto-{kind}-{set}");
    let q = c.rooted("IFCELEMENTQUANTITY", &gk, id, set, &[s(NONE), list(&ids)]);
    c.rel("IFCRELDEFINESBYPROPERTIES", &format!("{gk}-rel"), id, &[list(&[ent]), r(q)]);
}

/// One `DDC_Depth` set per element with a design depth: `Depth` (1..5) and `Discipline`.
fn depth(c: &mut Ctx, model: &ddc_model::Model) -> Result<(), String> {
    use ddc_model::depth::{PROP_DEPTH, PROP_DISCIPLINE, PSET};
    let rows = model.elem_depths().map_err(|e| format!("depth: {e}"))?;
    for ((k, id), e) in rows {
        if !c.prod.contains_key(&(k.clone(), id)) {
            continue;
        }
        let ent = target(c, &k, id);
        let ids = [
            c.s.add(
                "IFCPROPERTYSINGLEVALUE",
                &[text(PROP_DEPTH), s(NONE), format!("IFCINTEGER({})", e.depth), s(NONE)],
            ),
            c.s.add(
                "IFCPROPERTYSINGLEVALUE",
                &[
                    text(PROP_DISCIPLINE),
                    s(NONE),
                    format!("IFCLABEL({})", text(e.discipline.as_str())),
                    s(NONE),
                ],
            ),
        ];
        let gk = format!("udepth-{k}");
        let ps = c.rooted("IFCPROPERTYSET", &gk, id, PSET, &[list(&ids)]);
        c.rel(
            "IFCRELDEFINESBYPROPERTIES",
            &format!("{gk}-rel"),
            id,
            &[list(&[ent]), r(ps)],
        );
    }
    Ok(())
}

/// The row whose product carries the data of `(kind, id)`: the component of a door or window is
/// written as the fill of its opening.
fn carrier(c: &Ctx, kind: String, id: i64) -> (String, i64) {
    match c.fill_of.get(&id).filter(|_| kind == "comp") {
        Some(&opening) => ("opening".into(), opening),
        None => (kind, id),
    }
}

/// Product that carries the data of `(kind, id)`: a door or window opening has both an
/// IfcOpeningElement and the IfcDoor/IfcWindow filling it; its data belongs to the filling.
pub(super) fn target(c: &Ctx, kind: &str, id: i64) -> u32 {
    if kind == "opening" {
        if let Some(&e) = c.prod.get(&("opening_fill".to_string(), id)) {
            return e;
        }
    }
    c.prod[&(kind.to_string(), id)]
}

/// Project parameter value as a property; text is IFCLABEL, numbers are typed by the parameter.
fn pvalue(
    c: &mut Ctx,
    cache: &mut Cache,
    base: [u32; 4],
    d: &ddc_model::ParamDef,
    v: &ddc_model::PVal,
) -> Option<u32> {
    use ddc_model::{PVal, ParamType as T};
    let n = d.spec.name.as_str();
    let single = |c: &mut Ctx, val: String| {
        c.s.add("IFCPROPERTYSINGLEVALUE", &[text(n), s(NONE), val, s(NONE)])
    };
    match (d.spec.ptype, v) {
        (T::Text | T::Material, PVal::Text(t)) if !t.is_empty() => Some(single(c, format!("IFCLABEL({})", text(t)))),
        (T::Reference, PVal::Text(t)) if !t.is_empty() => Some(single(c, format!("IFCURIREFERENCE({})", text(t)))),
        (T::YesNo, PVal::Bool(b)) => Some(single(c, format!("IFCBOOLEAN({})", if *b { ".T." } else { ".F." }))),
        (T::Int, v) => {
            let i = match v {
                PVal::Int(i) => *i,
                PVal::Num(x) if x.is_finite() => x.round() as i64,
                _ => return None,
            };
            Some(single(c, format!("IFCINTEGER({i})")))
        }
        (t @ (T::Number | T::Length | T::Area | T::Volume | T::Angle), v) => {
            let x = v.as_f64().filter(|x| x.is_finite())?;
            let unit = match t {
                T::Length => "m",
                T::Area => "m2",
                T::Volume => "m3",
                T::Angle => "deg",
                _ => d.spec.unit.as_str(),
            };
            one(c, cache, base, n, &Value::Real(x), unit)
        }
        _ => None,
    }
}

/// Property values of the project parameters per (element, set): the set is the parameter's
/// group (`Pset_WallCommon`), `DDC_Parameters` without one. Type parameters take the value of
/// the element's type; no type objects are exported, so it lands on every instance of the type.
/// Empty values are not written.
type PVals = BTreeMap<(String, i64, String), Vec<(String, u32)>>;

/// Classification system a text parameter `Classification.<system>` holds the codes of.
fn system_of(d: &ddc_model::ParamDef) -> Option<&str> {
    let s = d.spec.name.strip_prefix(ddc_model::CLASSIFICATION_PREFIX).map(str::trim);
    s.filter(|s| !s.is_empty() && d.spec.ptype == ddc_model::ParamType::Text)
}

/// Codes of the classification parameters by written element: system -> code.
pub(super) fn param_codes(c: &Ctx, model: &ddc_model::Model) -> Result<BTreeMap<Key, BTreeMap<String, String>>, String> {
    let mut out: BTreeMap<Key, BTreeMap<String, String>> = BTreeMap::new();
    for d in &model.params().map_err(|e| format!("params: {e}"))? {
        let Some(sys) = system_of(d) else { continue };
        for (at, v) in placed(c, model, d)? {
            let code = v.text().trim().to_string();
            if !code.is_empty() {
                out.entry(at).or_default().insert(sys.to_string(), code);
            }
        }
    }
    Ok(out)
}

/// Values of a parameter on the elements this export writes; a type value on each of its elements.
fn placed(c: &Ctx, model: &ddc_model::Model, d: &ddc_model::ParamDef) -> Result<Vec<(Key, ddc_model::PVal)>, String> {
    let e = |e: ddc_model::Error| format!("params: {e}");
    let vals = model.param_values(d.id).map_err(e)?;
    if vals.is_empty() {
        return Ok(vec![]);
    }
    let mut got: Vec<((String, i64), ddc_model::PVal)> = vec![];
    if d.spec.per_type {
        let tables: Vec<&str> = ddc_model::PARAM_CATEGORIES
            .iter()
            .filter(|x| d.spec.categories.iter().any(|k| k == x.0))
            .map(|x| x.1)
            .collect();
        for (k, id) in c.prod.keys() {
            if !tables.contains(&k.as_str()) {
                continue;
            }
            if let Some((tt, tid)) = model.type_of(k, *id).map_err(e)? {
                if let Some(v) = vals.get(&(tt.to_string(), tid)) {
                    got.push(((k.clone(), *id), v.clone()));
                }
            }
        }
        if tables.contains(&"comp") {
            for (comp, opening) in &c.fill_of {
                let on = ("opening".to_string(), *opening);
                let ty = model.type_of("comp", *comp).map_err(e)?;
                let v = ty.and_then(|(tt, tid)| vals.get(&(tt.to_string(), tid)));
                if let Some(v) = v.filter(|_| !got.iter().any(|g| g.0 == on)) {
                    got.push((on, v.clone()));
                }
            }
        }
    } else {
        for (key, v) in &vals {
            let on = carrier(c, key.0.clone(), key.1);
            if c.prod.contains_key(&on) && (on == *key || !vals.contains_key(&on)) {
                got.push((on, v.clone()));
            }
        }
        // param_values is a HashMap: without this the entity numbering differs per export
        got.sort_by(|a, b| a.0.cmp(&b.0));
    }
    Ok(got)
}

fn params(c: &mut Ctx, model: &ddc_model::Model, base: [u32; 4], cache: &mut Cache) -> Result<PVals, String> {
    let e = |e: ddc_model::Error| format!("params: {e}");
    let defs = model.params().map_err(e)?;
    let mut by = PVals::new();
    // a classification code goes out as a reference (`param_codes`)
    for d in defs.iter().filter(|d| system_of(d).is_none()) {
        let set = model.param_set_name(d).map_err(e)?;
        let got = placed(c, model, d)?;
        for ((k, id), v) in got {
            if let Some(p) = pvalue(c, cache, base, d, &v) {
                by.entry((k, id, set.clone())).or_default().push((d.spec.name.clone(), p));
            }
        }
    }
    Ok(by)
}

#[cfg(test)]
mod tests {
    use crate::ifc::{export_ifc, import_ifc};
    use ddc_model::{LayerSpec, Model, WallSpec};
    use rusqlite::types::Value;

    const KEY: &str = ".LENGTHUNIT.,.MILLI.,.METRE.";

    fn wall_model(props: &[(&str, Value, &str)]) -> Model {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "ext",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let w = m
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        for (k, v, u) in props {
            m.set_prop("wall", w, k, Some((v.clone(), *u))).unwrap();
        }
        m
    }

    fn back(text: &str) -> Vec<(String, Value, String)> {
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, text.as_bytes()).unwrap();
        let id: i64 = d
            .sql()
            .query_row("SELECT id FROM wall", [], |x| x.get(0))
            .unwrap();
        d.props("wall", id).unwrap()
    }

    #[test]
    fn a_row_of_an_element_the_export_does_not_write_is_passed_over() {
        let m = wall_model(&[]);
        for (kind, id) in [("comp", 999), ("opening", 998), ("wall", 997)] {
            m.sql()
                .execute(
                    "INSERT INTO prop(kind, ref, key, value, unit) VALUES(?1, ?2, 'Pset_Gone.A', 'x', '')",
                    rusqlite::params![kind, id],
                )
                .unwrap();
        }
        assert!(!export_ifc(&m).unwrap().contains("Pset_Gone"));
    }

    #[test]
    fn the_mark_of_the_import_is_not_written_as_a_property() {
        let m = wall_model(&[]);
        let q = "INSERT INTO prop(kind, ref, key, value, unit) SELECT 'wall', id, ?1, 1, '' FROM wall";
        m.sql().execute(q, [crate::ifc::import::MADE_KEY]).unwrap();
        assert!(!export_ifc(&m).unwrap().contains("roof_void"));
    }

    #[test]
    fn door_props_attach_to_the_door_not_the_opening() {
        let mut m = wall_model(&[]);
        let w: i64 = m.sql().query_row("SELECT id FROM wall", [], |x| x.get(0)).unwrap();
        let d = m
            .add_opening(
                w,
                &ddc_model::OpeningSpec {
                    along: 1.5,
                    width: 0.9,
                    sill: 0.0,
                    height: 2.1,
                    kind: "door".into(),
                },
            )
            .unwrap();
        m.set_prop("opening", d, "Pset_DoorCommon.FireRating", Some((Value::Text("EI30".into()), "")))
            .unwrap();
        let t = export_ifc(&m).unwrap();
        let id_of = |pat: &str| -> String {
            let l = t.lines().find(|l| l.contains(pat)).unwrap_or_else(|| panic!("{pat}"));
            l.split('=').next().unwrap().to_string()
        };
        let (door, val) = (id_of("=IFCDOOR("), id_of("'FireRating'"));
        let set = t
            .lines()
            .find(|l| l.contains("=IFCPROPERTYSET(") && l.contains(&format!("({val})")))
            .map(|l| l.split('=').next().unwrap().to_string())
            .unwrap();
        let rel = t
            .lines()
            .find(|l| l.contains("=IFCRELDEFINESBYPROPERTIES(") && l.contains(&format!(",{set})")))
            .unwrap();
        assert!(rel.contains(&format!("({door})")), "{rel}");
    }

    fn real_of(p: &[(String, Value, String)], k: &str) -> (f64, String) {
        match p.iter().find(|x| x.0 == k) {
            Some((_, Value::Real(x), u)) => (*x, u.clone()),
            o => panic!("{k}: {o:?} in {p:?}"),
        }
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() <= 1e-9 * b.abs().max(1e-12), "{a} != {b}");
    }

    #[test]
    fn pset_export_own_unit_roundtrip_mm() {
        let m = wall_model(&[
            ("Pset_T.Len", Value::Real(1500.0), "mm"),
            ("Pset_T.Ang", Value::Real(37.5), "deg"),
            ("Pset_T.Mass", Value::Real(2.25), "kg"),
        ]);
        let t = export_ifc(&m).unwrap();
        assert!(t.contains(KEY), "own length unit written");
        let p = back(&t);
        let (x, u) = real_of(&p, "Pset_T.Len");
        near(x, 1.5);
        assert_eq!(u, "m");
        let (x, u) = real_of(&p, "Pset_T.Ang");
        near(x, 37.5);
        assert_eq!(u, "deg");
        let (x, u) = real_of(&p, "Pset_T.Mass");
        near(x, 2.25);
        assert_eq!(u, "kg");
    }

    #[test]
    fn pset_export_project_unit_stays_dollar() {
        let m = wall_model(&[("Pset_T.Len", Value::Real(2.5), "m")]);
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Len',$,IFCLENGTHMEASURE(2.5),$)"));
        assert!(!t.contains(KEY));
        near(real_of(&back(&t), "Pset_T.Len").0, 2.5);
    }

    #[test]
    fn pset_list_export_roundtrip() {
        let m = wall_model(&[("Pset_T.Cuts", Value::Text("100; 250.5; 3000".into()), "mm")]);
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("IFCPROPERTYLISTVALUE('Cuts',$,(IFCLENGTHMEASURE(100.)"));
        let p = back(&t);
        let Some((_, Value::Text(s), u)) = p.iter().find(|x| x.0 == "Pset_T.Cuts") else {
            panic!("{p:?}");
        };
        assert_eq!(u, "m");
        let got: Vec<f64> = s.split("; ").map(|x| x.parse().unwrap()).collect();
        for (g, w) in got.iter().zip([0.1, 0.2505, 3.0]) {
            near(*g, w);
        }
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn unit_entities_are_not_duplicated() {
        let m = wall_model(&[
            ("Pset_T.A", Value::Real(1.0), "mm"),
            ("Pset_T.B", Value::Real(2.0), "mm"),
            ("Pset_U.C", Value::Text("1; 2".into()), "mm"),
            ("Pset_U.D", Value::Real(10.0), "deg"),
            ("Pset_U.E", Value::Real(20.0), "deg"),
        ]);
        let t = export_ifc(&m).unwrap();
        assert_eq!(t.matches(KEY).count(), 1);
        assert_eq!(t.matches("IFCCONVERSIONBASEDUNIT(").count(), 1);
    }

    use ddc_model::{PVal, ParamSet, ParamSpec, ParamType};

    fn spec(name: &str, ptype: ParamType, per_type: bool) -> ParamSpec {
        ParamSpec {
            name: name.into(),
            ptype,
            per_type,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["wall".into()],
        }
    }

    fn put(m: &mut Model, p: i64, kind: &str, id: i64, v: PVal) {
        m.set_param_values(&[ParamSet {
            param: p,
            kind: kind.into(),
            id,
            value: Some(v),
        }])
        .unwrap();
    }

    fn wall_ids(m: &Model) -> (i64, i64) {
        m.sql()
            .query_row("SELECT id, wtype FROM wall", [], |x| Ok((x.get(0)?, x.get(1)?)))
            .unwrap()
    }

    #[test]
    fn export_writes_imported_pset_values() {
        let m = wall_model(&[
            ("Pset_T.Note", Value::Text("a b".into()), ""),
            ("Pset_T.Count", Value::Integer(4), ""),
            ("Pset_T.Len", Value::Real(1500.0), "mm"),
        ]);
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Note',$,IFCTEXT('a b'),$)"));
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Count',$,IFCINTEGER(4),$)"));
        let p = back(&t);
        assert!(p.iter().any(|x| x.0 == "Pset_T.Note" && x.1 == Value::Text("a b".into())));
        assert!(p.iter().any(|x| x.0 == "Pset_T.Count" && x.1 == Value::Integer(4)));
        near(real_of(&p, "Pset_T.Len").0, 1.5);
    }

    #[test]
    fn export_writes_user_params_pset() {
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        let mark = m.add_param(&spec("Mark", ParamType::Text, false)).unwrap();
        let len = m.add_param(&spec("Reach", ParamType::Length, false)).unwrap();
        let area = m.add_param(&spec("Face", ParamType::Area, false)).unwrap();
        let vol = m.add_param(&spec("Fill", ParamType::Volume, false)).unwrap();
        let ok = m.add_param(&spec("Checked", ParamType::YesNo, false)).unwrap();
        let n = m.add_param(&spec("Qty", ParamType::Int, false)).unwrap();
        let x = m.add_param(&spec("Factor", ParamType::Number, false)).unwrap();
        let empty = m.add_param(&spec("Blank", ParamType::Text, false)).unwrap();
        put(&mut m, mark, "wall", w, PVal::Text("W-01".into()));
        put(&mut m, len, "wall", w, PVal::Num(2.5));
        put(&mut m, area, "wall", w, PVal::Num(18.0));
        put(&mut m, vol, "wall", w, PVal::Num(3.6));
        put(&mut m, ok, "wall", w, PVal::Bool(true));
        put(&mut m, n, "wall", w, PVal::Int(7));
        put(&mut m, x, "wall", w, PVal::Num(1.25));
        put(&mut m, empty, "wall", w, PVal::Text(String::new()));
        let t = export_ifc(&m).unwrap();
        assert_eq!(t.matches("'DDC_Parameters'").count(), 1);
        for want in [
            "IFCPROPERTYSINGLEVALUE('Mark',$,IFCLABEL('W-01'),$)",
            "IFCPROPERTYSINGLEVALUE('Reach',$,IFCLENGTHMEASURE(2.5),$)",
            "IFCPROPERTYSINGLEVALUE('Face',$,IFCAREAMEASURE(18.),$)",
            "IFCPROPERTYSINGLEVALUE('Fill',$,IFCVOLUMEMEASURE(3.6),$)",
            "IFCPROPERTYSINGLEVALUE('Checked',$,IFCBOOLEAN(.T.),$)",
            "IFCPROPERTYSINGLEVALUE('Qty',$,IFCINTEGER(7),$)",
            "IFCPROPERTYSINGLEVALUE('Factor',$,IFCREAL(1.25),$)",
        ] {
            assert!(t.contains(want), "missing {want}");
        }
        assert!(!t.contains("'Blank'"), "empty value is not written");
    }

    #[test]
    fn a_parameter_with_a_group_goes_into_that_set_and_comes_back_onto_the_parameter() {
        let grouped = |n: &str, t: ParamType| ParamSpec { group: "Pset_WallCommon".into(), ..spec(n, t, false) };
        let mut m = wall_model(&[("Pset_WallCommon.Combustible", Value::Integer(0), "")]);
        let (w, _) = wall_ids(&m);
        let fire = m.add_param(&grouped("FireRating", ParamType::Text)).unwrap();
        let plain = m.add_param(&spec("Mark", ParamType::Text, false)).unwrap();
        put(&mut m, fire, "wall", w, PVal::Text("REI 90".into()));
        put(&mut m, plain, "wall", w, PVal::Text("W-01".into()));
        let t = export_ifc(&m).unwrap();
        // one Pset_WallCommon holds the stored property, IsExternal and the parameter
        assert_eq!(t.matches("'Pset_WallCommon'").count(), 1, "{t}");
        let set = t.lines().find(|l| l.contains("'Pset_WallCommon'")).unwrap();
        let fire_line = t.lines().find(|l| l.contains("'FireRating'")).expect("FireRating written");
        let fire_id = fire_line.split('=').next().unwrap();
        assert!(set.contains(fire_id), "{set} lacks {fire_id}");
        assert_eq!(t.matches("'DDC_Parameters'").count(), 1, "the ungrouped Mark stays there");
        let p = back(&t);
        assert!(p.iter().any(|x| x.0 == "Pset_WallCommon.FireRating" && x.1 == Value::Text("REI 90".into())), "{p:?}");
        // a model that has the parameter takes the value back onto it, not as a stored property
        let mut d = Model::open(":memory:").unwrap();
        d.add_param(&grouped("FireRating", ParamType::Text)).unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let (dw, _) = wall_ids(&d);
        let df = d.param_by_name("FireRating").unwrap().unwrap();
        assert_eq!(d.param_value(df.id, "wall", dw).unwrap(), Some(PVal::Text("REI 90".into())));
        let dp = d.props("wall", dw).unwrap();
        assert!(dp.iter().all(|x| x.0 != "Pset_WallCommon.FireRating"), "{dp:?}");
    }

    /// The names of all property sets in an export, in file order.
    fn set_names(t: &str) -> Vec<String> {
        t.lines()
            .filter(|l| l.contains("=IFCPROPERTYSET("))
            .map(|l| l.split(",$,").nth(1).unwrap_or("").to_string())
            .collect()
    }

    #[test]
    fn ifc_pset_odd_group_names_get_a_valid_set_and_come_back() {
        let long = "x".repeat(300);
        let groups: [(&str, String); 7] = [
            ("Blank", String::new()),
            ("Spaces", "   ".into()),
            ("Odd", "It's a \\ Gr\u{fc}\u{df}e \u{2713}".into()),
            ("Long", long.clone()),
            ("Dotted", "Dim.Extra".into()),
            ("Padded", " Pset_Pad ".into()),
            ("Plain", "Identity Data".into()),
        ];
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        let mut defs = vec![];
        for (n, g) in &groups {
            let sp = ParamSpec { group: g.clone(), ..spec(n, ParamType::Text, false) };
            let id = m.add_param(&sp).unwrap();
            put(&mut m, id, "wall", w, PVal::Text(format!("val {n}")));
            defs.push(sp);
        }
        let t = export_ifc(&m).unwrap();
        let names = set_names(&t);
        assert!(!names.is_empty());
        for n in &names {
            assert!(n.len() > 2, "empty set name in {n:?}");
            assert!(!n.starts_with("''") && !n.starts_with("'  "), "blank set name {n:?}");
        }
        assert!(!t.contains(&"x".repeat(256)), "a set name beyond 255 characters");
        // every line is one STEP record: no raw newline, quote or backslash broke a string
        for l in t.lines().filter(|l| l.starts_with('#')) {
            assert!(l.ends_with(';'), "broken line {l}");
        }
        assert!(t.contains("'Dim.Extra'") && t.contains("'Identity Data'") && t.contains("'Pset_Pad'"));
        assert_eq!(names.iter().filter(|n| n.as_str() == "'DDC_Parameters'").count(), 1, "blank, spaces and long share one");
        // a model that has the parameters takes every value back onto its own parameter
        let mut d = Model::open(":memory:").unwrap();
        for sp in &defs {
            d.add_param(sp).unwrap();
        }
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let (dw, _) = wall_ids(&d);
        for (n, _) in &groups {
            let p = d.param_by_name(n).unwrap().unwrap();
            assert_eq!(d.param_value(p.id, "wall", dw).unwrap(), Some(PVal::Text(format!("val {n}"))), "{n}");
        }
        // a model without them keeps the odd group name exactly as a set name
        let p = back(&t);
        assert!(
            p.iter().any(|x| x.0 == "It's a \\ Gr\u{fc}\u{df}e \u{2713}.Odd" && x.1 == Value::Text("val Odd".into())),
            "{p:?}"
        );
    }

    #[test]
    fn ifc_pset_one_element_with_10000_parameters_in_50_groups_roundtrips() {
        let t0 = web_time::Instant::now();
        let mut lap = vec![];
        let mut mark = |what: &str, t: web_time::Instant| lap.push(format!("{what} {:.1}s", t.elapsed().as_secs_f64()));
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        let defs: Vec<ParamSpec> = (0..10_000)
            .map(|i| ParamSpec { group: format!("Pset_G{}", i % 50), ..spec(&format!("p{i}"), ParamType::Text, false) })
            .collect();
        let t = web_time::Instant::now();
        let ids = m.add_params(&defs).unwrap();
        mark("add_params", t);
        let sets: Vec<ParamSet> = ids
            .iter()
            .enumerate()
            .map(|(i, &p)| ParamSet { param: p, kind: "wall".into(), id: w, value: Some(PVal::Text(format!("v{i}"))) })
            .collect();
        let t = web_time::Instant::now();
        m.set_param_values(&sets).unwrap();
        mark("set_values", t);
        let te = web_time::Instant::now();
        let t = export_ifc(&m).unwrap();
        mark("export", te);
        let names = set_names(&t);
        for g in 0..50 {
            let n = format!("'Pset_G{g}'");
            assert_eq!(names.iter().filter(|x| **x == n).count(), 1, "one {n} per element");
        }
        let mut d = Model::open(":memory:").unwrap();
        let dids = d.add_params(&defs).unwrap();
        let ti = web_time::Instant::now();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        mark("import", ti);
        let (dw, _) = wall_ids(&d);
        // by id: a name lookup reloads every definition, 10 000 times
        for (i, p) in dids.iter().enumerate() {
            assert_eq!(d.param_value(*p, "wall", dw).unwrap(), Some(PVal::Text(format!("v{i}"))), "{}", defs[i].name);
        }
        // 120 s: a busy Windows runner took 30 s; the quadratic case needed 887 s.
        assert!(t0.elapsed().as_secs() < 120, "took {:?}: {}", t0.elapsed(), lap.join(", "));
    }

    #[test]
    fn ifc_pset_10000_elements_with_one_parameter_each_roundtrip() {
        let t0 = web_time::Instant::now();
        let mut m = wall_model(&[]);
        let (_, wt) = wall_ids(&m);
        let lv: i64 = m.sql().query_row("SELECT level FROM wall", [], |x| x.get(0)).unwrap();
        let mut ids = vec![];
        for i in 0..9_999 {
            let y = f64::from(i + 1);
            let w = m
                .add_wall(&WallSpec { a: (0.0, y), b: (6.0, y), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
                .unwrap();
            ids.push(w);
        }
        let first: i64 = m.sql().query_row("SELECT min(id) FROM wall", [], |x| x.get(0)).unwrap();
        ids.push(first);
        let sp = spec("Mark", ParamType::Text, false);
        let p = m.add_param(&sp).unwrap();
        let sets: Vec<ParamSet> = ids
            .iter()
            .map(|&w| ParamSet { param: p, kind: "wall".into(), id: w, value: Some(PVal::Text(format!("m{w}"))) })
            .collect();
        m.set_param_values(&sets).unwrap();
        let t = export_ifc(&m).unwrap();
        let guids: Vec<&str> = t
            .lines()
            .filter(|l| l.contains("=IFCPROPERTYSET(") && l.contains(",$,'DDC_Parameters',"))
            .map(|l| l.split(',').next().unwrap())
            .collect();
        assert_eq!(guids.len(), 10_000, "one DDC_Parameters per element");
        let uniq: std::collections::HashSet<&str> = guids.iter().copied().collect();
        assert_eq!(uniq.len(), 10_000, "set GlobalIds are unique");
        let mut d = Model::open(":memory:").unwrap();
        let dp = d.add_param(&sp).unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let got: std::collections::HashSet<String> = d
            .param_values(dp)
            .unwrap()
            .into_iter()
            .filter_map(|(_, v)| if let PVal::Text(s) = v { Some(s) } else { None })
            .collect();
        assert_eq!(got.len(), 10_000, "every value comes back, none twice");
        assert!(t0.elapsed().as_secs() < 1800, "took {:?}", t0.elapsed());
    }

    #[test]
    fn ifc_pset_stored_property_and_parameter_of_one_name_write_one_property() {
        let mut m = wall_model(&[("Pset_Dup.MARK", Value::Text("stored".into()), ""), ("Pset_Dup.Other", Value::Integer(1), "")]);
        let (w, _) = wall_ids(&m);
        let sp = ParamSpec { group: "Pset_Dup".into(), ..spec("Mark", ParamType::Text, false) };
        let p = m.add_param(&sp).unwrap();
        put(&mut m, p, "wall", w, PVal::Text("param".into()));
        let t = export_ifc(&m).unwrap();
        assert_eq!(t.matches("IFCPROPERTYSINGLEVALUE('Mark',").count(), 1);
        assert_eq!(t.matches("IFCPROPERTYSINGLEVALUE('MARK',").count(), 0, "the parameter wins");
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Other',"));
        assert_eq!(set_names(&t).iter().filter(|n| *n == "'Pset_Dup'").count(), 1);
        assert!(t.contains("IFCLABEL('param')") && !t.contains("IFCLABEL('stored')"));
    }

    #[test]
    fn ifc_roundtrip_keeps_user_param_value() {
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        let mark = m.add_param(&spec("Mark", ParamType::Text, false)).unwrap();
        let len = m.add_param(&spec("Reach", ParamType::Length, false)).unwrap();
        put(&mut m, mark, "wall", w, PVal::Text("W-01".into()));
        put(&mut m, len, "wall", w, PVal::Num(2.5));
        let t = export_ifc(&m).unwrap();
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let (dw, _) = wall_ids(&d);
        let dm = d.param_by_name("Mark").unwrap().expect("Mark parameter");
        assert_eq!(dm.spec.ptype, ParamType::Text);
        assert_eq!(
            d.param_value(dm.id, "wall", dw).unwrap(),
            Some(PVal::Text("W-01".into()))
        );
        let dl = d.param_by_name("Reach").unwrap().expect("Reach parameter");
        assert_eq!(dl.spec.ptype, ParamType::Length);
        assert_eq!(d.param_value(dl.id, "wall", dw).unwrap(), Some(PVal::Num(2.5)));
        let p = d.props("wall", dw).unwrap();
        assert!(p.iter().all(|x| !x.0.starts_with("DDC_Parameters.")), "{p:?}");
    }

    #[test]
    fn ifc_roundtrip_of_new_types_formula_and_default_returns_the_same_values() {
        use ddc_model::ParamExt;
        let fill = |m: &mut Model, w: Option<i64>| {
            let add = |m: &mut Model, n: &str, t: ParamType, x: ParamExt| m.save_param(None, &spec(n, t, false), &x).unwrap();
            let tilt = add(m, "Tilt", ParamType::Angle, ParamExt::default());
            let core = add(m, "Core", ParamType::Material, ParamExt::default());
            let link = add(m, "Sheet", ParamType::Reference, ParamExt::default());
            let half = ParamExt { formula: Some("Tilt / 2".into()), ..Default::default() };
            add(m, "Half", ParamType::Angle, half);
            let dflt = ParamExt { default: Some(PVal::Text("plain".into())), ..Default::default() };
            add(m, "Finish", ParamType::Text, dflt);
            if let Some(w) = w {
                put(m, tilt, "wall", w, PVal::Num(37.5));
                put(m, core, "wall", w, PVal::Text("brick".into()));
                put(m, link, "wall", w, PVal::Text("https://example.org/a.pdf".into()));
            }
        };
        let all = |m: &Model| -> Vec<(String, String)> {
            let (w, _) = wall_ids(m);
            let mut v: Vec<(String, String)> = m
                .params()
                .unwrap()
                .iter()
                .map(|d| (d.spec.name.clone(), m.param_value(d.id, "wall", w).unwrap().expect("a value").text()))
                .collect();
            v.sort();
            v
        };
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        fill(&mut m, Some(w));
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Sheet',$,IFCURIREFERENCE('https://example.org/a.pdf'),$)"));
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Core',$,IFCLABEL('brick'),$)"));
        // into an empty model, and into one that already has the parameters
        for ready in [false, true] {
            let mut d = Model::open(":memory:").unwrap();
            if ready {
                fill(&mut d, None);
            }
            import_ifc(&mut d, t.as_bytes()).unwrap();
            assert_eq!(all(&d), all(&m), "ready: {ready}");
            let half = d.param_by_name("Half").unwrap().unwrap();
            assert_eq!(half.spec.ptype, ParamType::Angle);
            assert_eq!(d.param_ext(half.id).unwrap().formula.is_some(), ready);
            // the same file once more changes nothing
            import_ifc(&mut d, t.as_bytes()).unwrap();
            assert_eq!(all(&d), all(&m), "again, ready: {ready}");
        }
    }

    #[test]
    fn ifc_roundtrip_of_a_group_sent_to_a_chosen_set_returns_the_same_values() {
        use ddc_model::ParamExt;
        let grouped = |n: &str, t| ParamSpec { group: "Fire".into(), ..spec(n, t, false) };
        let fill = |m: &mut Model| {
            let rate = m.add_param(&grouped("Rating", ParamType::Text)).unwrap();
            let gap = m.add_param(&grouped("Gap", ParamType::Length)).unwrap();
            let to = ParamExt { pset: Some("Site.Fire data".into()), ..Default::default() };
            m.save_param(Some(rate), &grouped("Rating", ParamType::Text), &to).unwrap();
            (rate, gap)
        };
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        let (rate, gap) = fill(&mut m);
        put(&mut m, rate, "wall", w, PVal::Text("R90".into()));
        put(&mut m, gap, "wall", w, PVal::Num(0.0125));
        let t = export_ifc(&m).unwrap();
        assert_eq!(set_names(&t).iter().filter(|n| *n == "'Site.Fire data'").count(), 1);
        assert!(!set_names(&t).iter().any(|n| n == "'Fire'" || n == "'DDC_Parameters'"));
        let mut d = Model::open(":memory:").unwrap();
        let (rate, gap) = fill(&mut d);
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let (dw, _) = wall_ids(&d);
        assert_eq!(d.param_value(rate, "wall", dw).unwrap(), Some(PVal::Text("R90".into())));
        assert_eq!(d.param_value(gap, "wall", dw).unwrap(), Some(PVal::Num(0.0125)));
        assert!(d.props("wall", dw).unwrap().iter().all(|p| !p.0.starts_with("Site.")), "no second copy");
        // a model that does not know the parameters keeps the values as properties of that set
        let mut e = Model::open(":memory:").unwrap();
        import_ifc(&mut e, t.as_bytes()).unwrap();
        let (ew, _) = wall_ids(&e);
        let keys: Vec<String> = e.props("wall", ew).unwrap().into_iter().map(|p| p.0).collect();
        assert!(keys.iter().any(|k| k == "Site.Fire data.Rating") && keys.iter().any(|k| k == "Site.Fire data.Gap"));
    }

    #[test]
    fn ifc_roundtrip_of_a_category_code_is_one_reference_and_returns_the_same_code() {
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        for (sys, code) in [("Site", "21.10 Outer walls"), ("DIN 276", "331"), ("Gap", "A  B")] {
            m.set_category_code(sys, "wall", Some(code)).unwrap();
        }
        let refs = |t: &str| {
            let mut v: Vec<String> = t
                .lines()
                .filter(|l| l.contains("=IFCCLASSIFICATIONREFERENCE("))
                .map(|l| l.split_once('(').unwrap().1.splitn(4, ',').take(3).collect::<Vec<_>>().join(","))
                .collect();
            v.sort();
            v
        };
        let t = export_ifc(&m).unwrap();
        let r = refs(&t);
        assert_eq!(r.iter().filter(|x| *x == "$,'21.10','Outer walls'").count(), 1, "{r:?}");
        assert_eq!(r.iter().filter(|x| *x == "$,'331',$").count(), 1, "{r:?}");
        assert_eq!(r.iter().filter(|x| *x == "$,'A  B',$").count(), 1, "{r:?}");
        assert!(!t.contains("IFCPROPERTYSINGLEVALUE('Classification."), "a code is not a property too");
        // into a project with the systems: the parameter holds the code
        let mut d = Model::open(":memory:").unwrap();
        for sys in ["Site", "DIN 276", "Gap"] {
            d.set_category_code(sys, "wall", Some("other")).unwrap();
        }
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let (dw, _) = wall_ids(&d);
        for (sys, code) in [("Site", "21.10 Outer walls"), ("DIN 276", "331"), ("Gap", "A  B")] {
            let p = d.param_by_name(&format!("Classification.{sys}")).unwrap().unwrap();
            assert_eq!(d.param_value_of(&p, "wall", dw).unwrap(), Some(PVal::Text(code.into())), "{sys}");
        }
        let kept = |m: &Model, id: i64| -> Vec<String> {
            m.props("wall", id).unwrap().into_iter().map(|p| p.0).filter(|k| k.starts_with("Classification.")).collect()
        };
        // the file's automatic Uniclass code is a system this project lacks: it stays a property
        assert_eq!(kept(&d, dw), ["Classification.Uniclass 2015"], "no second copy");
        assert_eq!(refs(&export_ifc(&d).unwrap()), r);
        // a code chosen for that system later leaves the wall the one it was imported with
        d.set_category_code("Uniclass 2015", "wall", Some("Ss_99")).unwrap();
        assert_eq!(kept(&d, dw), Vec::<String>::new(), "the imported code is a value of the parameter now");
        assert_eq!(refs(&export_ifc(&d).unwrap()), r);
        // and goes out for a wall that has none
        let level: i64 = d.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
        let wall_type: i64 = d.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [dw], |r| r.get(0)).unwrap();
        let s = WallSpec { a: (0.0, 20.0), b: (6.0, 20.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        d.add_wall(&s).unwrap();
        let later = refs(&export_ifc(&d).unwrap());
        assert_eq!(later.iter().filter(|x| *x == "$,'Ss_99',$").count(), 1, "{later:?}");
        assert_eq!(later.iter().filter(|x| x.contains("'Ss_25'")).count(), 1, "{later:?}");
        // back into the same project: the code stays the one of the category
        import_ifc(&mut m, t.as_bytes()).unwrap();
        m.set_category_code("Site", "wall", Some("22")).unwrap();
        let p = m.param_by_name("Classification.Site").unwrap().unwrap();
        assert_eq!(m.param_value_of(&p, "wall", w).unwrap(), Some(PVal::Text("22".into())));
        // without the system the code stays a property and goes out again the same
        let mut e = Model::open(":memory:").unwrap();
        import_ifc(&mut e, t.as_bytes()).unwrap();
        assert_eq!(refs(&export_ifc(&e).unwrap()), r);
    }

    #[test]
    fn a_category_code_keeps_the_own_codes_an_import_brought() {
        let mut m = wall_model(&[]);
        let (a, wall_type) = wall_ids(&m);
        let level: i64 = m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
        let mut add = |y: f64| {
            let s = WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            m.add_wall(&s).unwrap()
        };
        let (b, c) = (add(20.0), add(40.0));
        m.set_category_code("Site", "wall", Some("10")).unwrap();
        let p = m.param_by_name("Classification.Site").unwrap().unwrap();
        for (id, code) in [(a, "21"), (b, "22"), (c, "23")] {
            let value = Some(PVal::Text(code.into()));
            m.set_param_values(&[ddc_model::ParamSet { param: p.id, kind: "wall".into(), id, value }]).unwrap();
        }
        let mut e = Model::open(":memory:").unwrap();
        import_ifc(&mut e, export_ifc(&m).unwrap().as_bytes()).unwrap();
        let ids = |m: &Model| -> Vec<i64> {
            let mut st = m.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
            st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        let walls = ids(&e);
        let props = |m: &Model| -> Vec<Option<String>> {
            walls
                .iter()
                .map(|&w| {
                    let p = m.props("wall", w).unwrap().into_iter().find(|p| p.0 == "Classification.Site");
                    p.map(|p| format!("{:?}", p.1))
                })
                .collect()
        };
        let imported = props(&e);
        assert!(imported.iter().all(Option::is_some), "{imported:?}");
        // "22" is what one wall already has; the other two differ
        e.set_category_code("Site", "wall", Some("22")).unwrap();
        assert_eq!(props(&e), [None, None, None], "a second place for the code");
        assert_eq!(e.own_codes("Site", "wall").unwrap(), 2);
        // properties and schedules read the parameter
        let codes = |m: &Model| -> Vec<String> {
            let p = m.param_by_name("Classification.Site").unwrap().unwrap();
            let mut v: Vec<String> =
                ids(m).iter().map(|&w| m.param_value_of(&p, "wall", w).unwrap().map_or_else(String::new, |v| v.text())).collect();
            v.sort();
            v
        };
        assert_eq!(codes(&e), ["21", "22", "23"]);
        let t = export_ifc(&e).unwrap();
        for code in ["21", "22", "23"] {
            assert_eq!(t.matches(&format!("$,'{code}',$")).count(), 1, "{code}");
        }
        let mut g = Model::open(":memory:").unwrap();
        g.set_category_code("Site", "wall", Some("22")).unwrap();
        import_ifc(&mut g, t.as_bytes()).unwrap();
        assert_eq!(codes(&g), ["21", "22", "23"]);
        e.undo().unwrap();
        assert_eq!(props(&e), imported, "undo brings the imported codes back");
    }

    #[test]
    fn a_code_stored_as_a_number_is_the_elements_own_code_too() {
        for (stored, own) in [(Value::Integer(331), "331"), (Value::Text("007".into()), "007")] {
            let mut m = wall_model(&[("Classification.Site", stored, "")]);
            let (w, _) = wall_ids(&m);
            m.set_category_code("Site", "wall", Some("22")).unwrap();
            assert!(m.props("wall", w).unwrap().iter().all(|p| p.0 != "Classification.Site"), "two codes");
            let p = m.param_by_name("Classification.Site").unwrap().unwrap();
            assert_eq!(m.param_value_of(&p, "wall", w).unwrap(), Some(ddc_model::PVal::Text(own.into())));
            assert!(export_ifc(&m).unwrap().contains(&format!("$,'{own}',$")));
        }
    }

    #[test]
    fn ifc_export_carries_depth_as_property_and_import_reads_it_back() {
        use ddc_model::{Discipline, ElemDepth};
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        m.set_elem_depth(&[("wall", w)], 3, Some(Discipline::Struct)).unwrap();
        let t = export_ifc(&m).unwrap();
        assert_eq!(t.matches("'DDC_Depth'").count(), 1);
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Depth',$,IFCINTEGER(3),$)"), "depth");
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Discipline',$,IFCLABEL('struct'),$)"));
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let (dw, _) = wall_ids(&d);
        assert_eq!(
            d.elem_depth("wall", dw).unwrap(),
            Some(ElemDepth { depth: 3, discipline: Discipline::Struct })
        );
        // the set is the depth, not a generic property, and leaves with the import's undo
        let p = d.props("wall", dw).unwrap();
        assert!(p.iter().all(|x| !x.0.starts_with("DDC_Depth.")), "{p:?}");
        d.undo().unwrap();
        let rows: i64 = d
            .sql()
            .query_row("SELECT count(*) FROM elem_depth", [], |x| x.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        // an element without a depth writes no set
        let plain = export_ifc(&wall_model(&[])).unwrap();
        assert!(!plain.contains("'DDC_Depth'"));
    }

    #[test]
    fn type_ratings_reach_the_walls_and_an_own_value_wins() {
        use ddc_model::type_facts::{Layered, TypeFacts};
        let mut m = wall_model(&[]);
        let (w, ty) = wall_ids(&m);
        assert!(!export_ifc(&m).unwrap().contains("'FireRating'"));
        let f = TypeFacts { fire: "F 1".into(), sound: "S 1".into(), rsi: Some(1.0), rse: Some(1.0) };
        m.set_type_facts(Layered::Wall, ty, &f).unwrap();
        // built-in materials have a conductivity from the start
        for l in m.wall_type_layers_full(ty).unwrap() {
            let s = ddc_model::MaterialSpec { conductivity: None, ..ddc_model::material_defaults(&l.material) };
            m.set_material(&l.material, &s).unwrap();
        }
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('F 1'),$)"));
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('AcousticRating',$,IFCLABEL('S 1'),$)"));
        assert!(!t.contains("'ThermalTransmittance'"), "a conductivity is missing");
        for l in m.wall_type_layers_full(ty).unwrap() {
            // each layer gives exactly 1 m2K/W
            let s = ddc_model::MaterialSpec { conductivity: Some(l.thickness), ..ddc_model::material_defaults(&l.material) };
            m.set_material(&l.material, &s).unwrap();
        }
        let n = m.wall_type_layers_full(ty).unwrap().len() as f64;
        m.set_prop("wall", w, "Pset_WallCommon.FireRating", Some((Value::Text("own".into()), ""))).unwrap();
        let t = export_ifc(&m).unwrap();
        let u = format!("('ThermalTransmittance',$,IFCTHERMALTRANSMITTANCEMEASURE({}),$)", super::real(1.0 / (2.0 + n)));
        assert!(t.contains(&u), "{u}");
        assert!(t.contains("IFCLABEL('own')") && !t.contains("IFCLABEL('F 1')"));
    }

    #[test]
    fn a_transmittance_with_a_typical_conductivity_says_so() {
        use ddc_model::type_facts::{Layered, TypeFacts};
        let mut m = wall_model(&[]);
        let (_, ty) = wall_ids(&m);
        let f = TypeFacts { rsi: Some(1.0), rse: Some(1.0), ..Default::default() };
        m.set_type_facts(Layered::Wall, ty, &f).unwrap();
        for l in m.wall_type_layers_full(ty).unwrap() {
            let s = ddc_model::material_defaults(&l.material);
            assert!(s.conductivity.is_some(), "{} has a class value", l.material);
            m.set_material(&l.material, &s).unwrap();
        }
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("('ThermalTransmittance','Contains typical values, please check: brick"), "{t}");
    }

    #[test]
    fn a_chosen_layer_function_is_the_category_of_the_layer() {
        let mut m = wall_model(&[]);
        let (_, ty) = wall_ids(&m);
        let name: String = m.sql().query_row("SELECT name FROM wall_type WHERE id=?1", [ty], |r| r.get(0)).unwrap();
        let of = |t: &str, c: &str| t.lines().any(|x| x.contains("IFCMATERIALLAYER(") && x.contains(c));
        assert!(of(&export_ifc(&m).unwrap(), ",'brick',$,$,$)"), "a guess is not written");
        let mut l = m.wall_type_layers_full(ty).unwrap();
        l.iter_mut().for_each(|l| (l.function, l.guessed) = (ddc_model::wall_types::LayerFn::Structure, false));
        m.edit_wall_type(ty, &name, &l, ddc_model::wall_types::Align::Core).unwrap();
        assert!(of(&export_ifc(&m).unwrap(), ",'brick',$,'LoadBearing',$)"));
    }

    #[test]
    fn per_type_value_written_once() {
        let mut m = wall_model(&[]);
        let (w1, ty) = wall_ids(&m);
        let lv: i64 = m.sql().query_row("SELECT level FROM wall", [], |x| x.get(0)).unwrap();
        let w2 = m
            .add_wall(&WallSpec {
                a: (0.0, 5.0),
                b: (6.0, 5.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: ty,
                offset0: None,
            })
            .unwrap();
        let fire = m.add_param(&spec("Fire", ParamType::Text, true)).unwrap();
        put(&mut m, fire, "wall_type", ty, PVal::Text("EI60".into()));
        let t = export_ifc(&m).unwrap();
        let one = "IFCPROPERTYSINGLEVALUE('Fire',$,IFCLABEL('EI60'),$)";
        assert_eq!(t.matches(one).count(), 2, "one property per wall, none extra");
        assert_eq!(t.matches("'DDC_Parameters'").count(), 2);
        let _ = (w1, w2);
    }

    /// Rows of the parameter tables with their rowids: undo must give them back exactly.
    fn ptables(m: &Model) -> Vec<String> {
        let mut out = vec![];
        for t in ["pparam", "pparam_cat", "pparam_val"] {
            let mut st = m
                .sql()
                .prepare(&format!("SELECT rowid, * FROM {t} ORDER BY rowid"))
                .unwrap();
            let n = st.column_count();
            let rows = st
                .query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>())
                .unwrap();
            for r in rows {
                out.push(format!("{t}:{:?}", r.unwrap()));
            }
        }
        out
    }

    fn ops(m: &Model) -> i64 {
        m.sql().query_row("SELECT count(*) FROM op", [], |x| x.get(0)).unwrap()
    }

    fn marked() -> String {
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        let mark = m.add_param(&spec("Mark", ParamType::Text, false)).unwrap();
        let len = m.add_param(&spec("Reach", ParamType::Length, false)).unwrap();
        put(&mut m, mark, "wall", w, PVal::Text("W-01".into()));
        put(&mut m, len, "wall", w, PVal::Num(2.5));
        export_ifc(&m).unwrap()
    }

    #[test]
    fn ifc_import_undo_removes_param_values() {
        let t = marked();
        let mut d = Model::open(":memory:").unwrap();
        let mut s = spec("Mark", ParamType::Text, false);
        s.categories = vec!["door".into()];
        let mark = d.add_param(&s).unwrap();
        let before = ptables(&d);
        let n = ops(&d);
        import_ifc(&mut d, t.as_bytes()).unwrap();
        assert_eq!(ops(&d), n + 1, "one journal entry");
        let (dw, _) = wall_ids(&d);
        assert_eq!(d.param_value(mark, "wall", dw).unwrap(), Some(PVal::Text("W-01".into())));
        let cats = d.param_by_name("Mark").unwrap().unwrap().spec.categories;
        assert!(cats.iter().any(|c| c == "wall") && cats.iter().any(|c| c == "door"), "{cats:?}");
        d.undo().unwrap();
        assert_eq!(ops(&d), n);
        assert_eq!(ptables(&d), before, "values and added category undone");
        // redo runs the import again
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let (dw, _) = wall_ids(&d);
        assert_eq!(d.param_value(mark, "wall", dw).unwrap(), Some(PVal::Text("W-01".into())));
    }

    #[test]
    fn ifc_import_undo_removes_created_params() {
        let t = marked();
        let mut d = Model::open(":memory:").unwrap();
        let before = ptables(&d);
        import_ifc(&mut d, t.as_bytes()).unwrap();
        assert!(d.param_by_name("Mark").unwrap().is_some());
        assert!(d.param_by_name("Reach").unwrap().is_some());
        d.undo().unwrap();
        assert_eq!(ptables(&d), before);
        assert!(d.params().unwrap().is_empty());
        let walls: i64 = d.sql().query_row("SELECT count(*) FROM wall", [], |x| x.get(0)).unwrap();
        assert_eq!(walls, 0);
    }

    /// Source model with Mark/Reach set on its wall, and the model it is imported into.
    fn linked() -> (Model, Model, i64, i64, i64) {
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        let mark = m.add_param(&spec("Mark", ParamType::Text, false)).unwrap();
        let len = m.add_param(&spec("Reach", ParamType::Length, false)).unwrap();
        put(&mut m, mark, "wall", w, PVal::Text("W-01".into()));
        put(&mut m, len, "wall", w, PVal::Num(2.5));
        let mut d = Model::open(":memory:").unwrap();
        import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        (m, d, w, mark, len)
    }

    fn val(d: &Model, name: &str) -> Option<PVal> {
        let (dw, _) = wall_ids(d);
        let id = d.param_by_name(name).unwrap().unwrap().id;
        d.param_value(id, "wall", dw).unwrap()
    }

    fn set_here(d: &mut Model, name: &str, v: PVal) {
        let (dw, _) = wall_ids(d);
        let id = d.param_by_name(name).unwrap().unwrap().id;
        put(d, id, "wall", dw, v);
    }

    #[test]
    fn a_param_of_a_file_does_not_take_the_number_of_a_deleted_one() {
        let (m, ..) = linked();
        let mut d = Model::open(":memory:").unwrap();
        let gone = d.add_param(&spec("Gone", ParamType::Text, false)).unwrap();
        d.delete_param(gone).unwrap();
        import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("W-01".into())));
        assert!(d.params().unwrap().iter().all(|p| p.id > gone));
    }

    const MARK_FIELD: &str = "p:DDC_Parameters.Mark";

    #[test]
    fn first_import_sets_base() {
        let (_, mut d, _, _, _) = linked();
        let (dw, _) = wall_ids(&d);
        let diff = d.element_diff("wall", dw).unwrap();
        assert!(diff.iter().all(|f| !f.field.starts_with(MARK_FIELD)), "{diff:?}");
        set_here(&mut d, "Mark", PVal::Text("LOCAL".into()));
        let diff = d.element_diff("wall", dw).unwrap();
        let f = diff.iter().find(|f| f.field == MARK_FIELD).expect("local edit seen against base");
        assert_eq!(f.mine, serde_json::json!("LOCAL"));
    }

    #[test]
    fn reimport_keeps_local_param_edit() {
        let (m, mut d, _, _, _) = linked();
        set_here(&mut d, "Mark", PVal::Text("LOCAL".into()));
        set_here(&mut d, "Reach", PVal::Num(9.0));
        let r = import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        let walls: i64 = d.sql().query_row("SELECT count(*) FROM wall", [], |x| x.get(0)).unwrap();
        assert_eq!(walls, 1, "re-import links the same wall");
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("LOCAL".into())));
        assert_eq!(val(&d, "Reach"), Some(PVal::Num(9.0)));
        assert_eq!(r.conflicts, 0);
        assert!(r.kept_local >= 2, "{r:?}");
        let (dw, _) = wall_ids(&d);
        let p = d.props("wall", dw).unwrap();
        assert!(p.iter().all(|x| !x.0.starts_with("DDC_Parameters.")), "{p:?}");
    }

    #[test]
    fn reimport_takes_file_change() {
        let (mut m, mut d, w, mark, _) = linked();
        put(&mut m, mark, "wall", w, PVal::Text("W-02".into()));
        let r = import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("W-02".into())));
        assert_eq!(val(&d, "Reach"), Some(PVal::Num(2.5)));
        assert_eq!(r.conflicts, 0);
        // the base moved to the file value: a later local edit is kept on the next re-import
        set_here(&mut d, "Mark", PVal::Text("LOCAL".into()));
        import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("LOCAL".into())));
    }

    #[test]
    fn reimport_both_changed_is_conflict_keeps_local() {
        let (mut m, mut d, w, mark, _) = linked();
        set_here(&mut d, "Mark", PVal::Text("LOCAL".into()));
        put(&mut m, mark, "wall", w, PVal::Text("W-02".into()));
        let r = import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("LOCAL".into())));
        assert_eq!(r.conflicts, 1, "{r:?}");
        let (dw, _) = wall_ids(&d);
        let c = d.conflicts(None).unwrap();
        let c = c.iter().find(|c| c.field == MARK_FIELD).expect("conflict listed");
        assert_eq!((c.kind.as_str(), c.element), ("wall", dw));
        assert_eq!(c.mine, serde_json::json!("LOCAL"));
        assert_eq!(c.theirs, serde_json::json!("W-02"));
        // base is the file value now: the same file again adds no new decision
        let r = import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("LOCAL".into())));
        assert_eq!(r.conflicts, 0, "{r:?}");
    }

    #[test]
    fn ifc_reimport_skips_locked_param_keeps_rest() {
        let (mut m, mut d, w, mark, len) = linked();
        let (dw, _) = wall_ids(&d);
        d.set_param_lock(&[("wall", dw, "Mark")]).unwrap();
        put(&mut m, mark, "wall", w, PVal::Text("W-02".into()));
        put(&mut m, len, "wall", w, PVal::Num(4.0));
        let r = import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("W-01".into())), "locked value kept");
        assert_eq!(val(&d, "Reach"), Some(PVal::Num(4.0)), "the rest of the file is taken");
        assert_eq!(r.conflicts, 0, "{r:?}");
        assert_eq!(r.locked, vec![("wall".to_string(), dw, "Mark".to_string())]);
        assert!(d.param_locked("wall", dw, "Mark").unwrap());
        // the same file again: still kept and still reported, never a conflict
        let r = import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("W-01".into())));
        assert_eq!((r.conflicts, r.locked.len()), (0, 1), "{r:?}");
    }

    #[test]
    fn undo_restores_all() {
        let (mut m, mut d, w, mark, len) = linked();
        set_here(&mut d, "Reach", PVal::Num(9.0));
        put(&mut m, mark, "wall", w, PVal::Text("W-02".into()));
        put(&mut m, len, "wall", w, PVal::Num(3.5));
        let before = ptables(&d);
        let conflicts = d.conflicts(None).unwrap().len();
        let n = ops(&d);
        let r = import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(ops(&d), n + 1, "one journal entry");
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("W-02".into())), "taken");
        assert_eq!(val(&d, "Reach"), Some(PVal::Num(9.0)), "conflict keeps local");
        assert_eq!(r.conflicts, 1);
        d.undo().unwrap();
        assert_eq!(ops(&d), n);
        assert_eq!(ptables(&d), before, "values back with their rowids");
        assert_eq!(d.conflicts(None).unwrap().len(), conflicts, "conflict undone");
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("W-01".into())));
        // base undone too: the same re-import decides the same way again
        let r = import_ifc(&mut d, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(val(&d, "Mark"), Some(PVal::Text("W-02".into())));
        assert_eq!(r.conflicts, 1);
    }

    #[test]
    fn number_param_with_unit_roundtrips() {
        let mut m = wall_model(&[]);
        let (w, _) = wall_ids(&m);
        let mut gap = spec("Gap", ParamType::Number, false);
        gap.unit = "mm".into();
        let mut ratio = spec("Ratio", ParamType::Number, false);
        ratio.unit = "m".into();
        let g = m.add_param(&gap).unwrap();
        let r = m.add_param(&ratio).unwrap();
        put(&mut m, g, "wall", w, PVal::Num(1500.0));
        put(&mut m, r, "wall", w, PVal::Num(2.0));
        let t = export_ifc(&m).unwrap();
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('Ratio',$,IFCLENGTHMEASURE(2.),$)"), "measure written");
        let mut d = Model::open(":memory:").unwrap();
        let dg = d.add_param(&gap).unwrap();
        let dr = d.add_param(&ratio).unwrap();
        import_ifc(&mut d, t.as_bytes()).unwrap();
        let (dw, _) = wall_ids(&d);
        let defs = d.params().unwrap();
        assert_eq!(defs.len(), 2, "no Length twin created: {defs:?}");
        let num = |id: i64| match d.param_value(id, "wall", dw).unwrap() {
            Some(PVal::Num(x)) => x,
            o => panic!("{o:?}"),
        };
        near(num(dg), 1500.0);
        near(num(dr), 2.0);
        let p = d.props("wall", dw).unwrap();
        assert!(p.iter().all(|x| !x.0.starts_with("DDC_Parameters.")), "{p:?}");
    }
}
