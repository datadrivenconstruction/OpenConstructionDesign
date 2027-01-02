// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Electrical circuits read back from IFC: IfcDistributionCircuit with `DDC_Circuit`, the device
//! list `DDC_CircuitDevices` and the explicit loads `DDC_CircuitLoads` (keys `<GlobalId>/<connector>`
//! of the component products). A circuit whose panel or devices do not resolve is skipped with a
//! warning, never a failure.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ddc_model::{CableTrace, CircuitDevice, CircuitKind, CircuitSpec, Error};
use rusqlite::{Connection, OptionalExtension};

use super::{PCircuit, Plan, Rd};
use crate::ifc::reader::StepFile;

pub(super) fn read(
    f: &StepFile,
    props: &HashMap<u32, Vec<u32>>,
    comp_ent: &HashMap<u32, usize>,
    warnings: &mut Vec<String>,
) -> Vec<PCircuit> {
    let guid_of = |id: u32| -> String {
        f.get(id)
            .and_then(|e| Rd::arg(e, 0).as_str())
            .unwrap_or_default()
            .to_string()
    };
    // in file order: of two components with one GlobalId the later counts
    let mut comps: Vec<(u32, usize)> = comp_ent.iter().map(|(&e, &i)| (e, i)).collect();
    comps.sort_unstable();
    let by_guid: HashMap<String, usize> = comps.into_iter().map(|(e, i)| (guid_of(e), i)).collect();
    // cable pieces by the GlobalId of their circuit, in file order
    let mut cables: HashMap<String, Vec<Vec<(f64, f64, f64)>>> = HashMap::new();
    for (id, ty) in f.iter() {
        if ty != "IFCCABLESEGMENT" && ty != "IFCFLOWSEGMENT" {
            continue;
        }
        let Some(kv) = super::pset(f, props, id, "DDC_Cable") else {
            continue;
        };
        let pts = kv.get("Points").and_then(|t| ddc_model::parse_points(t)).filter(|p| p.len() >= 2);
        match (kv.get("CircuitGuid"), pts) {
            (Some(g), Some(p)) => cables.entry(g.clone()).or_default().push(p),
            _ => warnings.push(crate::words::said("io.w.ifcImpCableSkipped", &[("name", &guid_of(id).to_string())])),
        }
    }
    let mut out = vec![];
    for (id, ty) in f.iter() {
        if ty != "IFCDISTRIBUTIONCIRCUIT" {
            continue;
        }
        let Some(kv) = super::pset(f, props, id, "DDC_Circuit") else {
            continue;
        };
        let name = f
            .get(id)
            .and_then(|e| Rd::arg(e, 2).as_str())
            .unwrap_or_default()
            .to_string();
        let Some(&panel) = kv.get("PanelGuid").and_then(|g| by_guid.get(g)) else {
            warnings.push(crate::words::said("io.w.ifcImpCircuitNoPanel", &[("name", &name.to_string())]));
            continue;
        };
        let kind = kv
            .get("Kind")
            .and_then(|k| CircuitKind::parse(k))
            .unwrap_or(CircuitKind::Power);
        let (d_breaker, d_cable) = kind.defaults();
        let num = |k: &str, d: f64| {
            kv.get(k)
                // num-lint: an IFC property value, invariant form by the file format
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(d)
        };
        let poles: u32 = if kv.get("Poles").is_some_and(|p| p.trim() == "3") { 3 } else { 1 };
        let rules = ddc_model::CableRules::shared();
        let mut voltage = num("Voltage", if poles == 3 { 400.0 } else { 230.0 });
        if poles == 3 && !(380.0..=420.0).contains(&voltage) {
            warnings.push(crate::words::said("io.w.ifcImpCircuitVoltage", &[("name", &name.to_string()), ("v", &voltage.to_string())]));
            voltage = 400.0;
        }
        let load_type = kv
            .get("LoadType")
            .filter(|t| rules.cos_phi_of(t).is_some())
            .cloned()
            .unwrap_or_else(|| rules.default_load_type(kind).to_string());
        let conductor = kv
            .get("Conductor")
            .and_then(|c| ddc_model::Conductor::parse(c.trim()))
            .unwrap_or(ddc_model::Conductor::Cu);
        let cos_phi = kv
            .get("CosPhi")
            // num-lint: an IFC property value, invariant form by the file format
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| *v > 0.0 && *v <= 1.0)
            .or_else(|| rules.cos_phi_of(&load_type))
            .unwrap_or_else(|| rules.cos_phi(kind));
        let laying = kv
            .get("Laying")
            .filter(|l| rules.laying.iter().any(|x| &x.id == *l))
            .cloned()
            .unwrap_or_else(|| "conduit_wall".to_string());
        let ambient_c = kv
            .get("AmbientC")
            // num-lint: an IFC property value, invariant form by the file format
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite() && (-40.0..=100.0).contains(v))
            .unwrap_or_else(|| rules.ambient_ref_c());
        let grouped = kv
            .get("Grouped")
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|g| *g >= 1)
            .unwrap_or(1);
        let loads = super::pset(f, props, id, "DDC_CircuitLoads").unwrap_or_default();
        let mut listed: Vec<(usize, String)> = super::pset(f, props, id, "DDC_CircuitDevices")
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(n, v)| Some((n.parse().ok()?, v)))
            .collect();
        listed.sort();
        let mut devices = vec![];
        for (_, key) in listed {
            let Some((guid, conn)) = key.split_once('/') else {
                continue;
            };
            match by_guid.get(guid) {
                Some(&comp) => {
                    // only a finite load of zero or more is a load; anything else is dropped
                    // num-lint: an IFC property value, invariant form by the file format
                    let load = loads.get(&key).and_then(|l| l.trim().parse::<f64>().ok());
                    let load = match load {
                        Some(l) if !(l.is_finite() && l >= 0.0) => {
                            warnings.push(crate::words::said("io.w.ifcImpCircuitLoad", &[("name", &name.to_string()), ("load", &l.to_string()), ("key", &key.to_string())]));
                            None
                        }
                        l => l,
                    };
                    devices.push((comp, conn.to_string(), load));
                }
                None => warnings.push(crate::words::said("io.w.ifcImpCircuitDevice", &[("name", &name.to_string()), ("device", &guid.to_string())])),
            }
        }
        out.push(PCircuit {
            panel,
            number: kv.get("Number").and_then(|n| n.trim().parse().ok()).unwrap_or(0),
            name,
            kind,
            system: kv.get("System").cloned().unwrap_or_default(),
            voltage,
            poles,
            breaker: num("Breaker", d_breaker),
            cable: num("Cable", d_cable),
            max_drop: num("MaxDrop", rules.max_drop(kind)),
            cos_phi,
            laying,
            ambient_c,
            grouped,
            conductor,
            load_type,
            rcd: kv.get("Rcd").cloned().unwrap_or_default(),
            cable_type: kv.get("CableType").cloned().unwrap_or_default(),
            devices,
            cables: cables.remove(&guid_of(id)).unwrap_or_default(),
        });
    }
    out
}

/// What the file says of the circuits of each panel (its plan index), by way number. `noted` are
/// the ways the last import noted or that are here, `dead` the devices that stay deleted.
pub(super) fn ways<'n>(
    pl: &Plan,
    comp_ids: &[i64],
    systems: &HashMap<&str, i64>,
    dead: &HashSet<i64>,
    noted: impl Fn(usize) -> Option<&'n BTreeSet<u32>>,
    db: &Connection,
    warnings: &mut Vec<String>,
) -> Result<BTreeMap<usize, BTreeMap<u32, CircuitSpec>>, Error> {
    let mut said: BTreeMap<usize, BTreeMap<u32, CircuitSpec>> = BTreeMap::new();
    if pl.circuits.is_empty() {
        return Ok(said);
    }
    let levels: Vec<(i64, f64)> = db
        .prepare("SELECT id, elevation FROM level ORDER BY elevation")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    // a piece belongs to the highest level at or below its lowest point
    let level_of = |p: &[(f64, f64, f64)]| {
        let z = p.iter().map(|q| q.2).fold(f64::INFINITY, f64::min);
        levels.iter().rev().find(|l| l.1 <= z + 1e-6).or(levels.first()).map(|l| l.0)
    };
    let numbered: HashSet<(usize, u32)> = pl.circuits.iter().map(|c| (c.panel, c.number)).collect();
    // of two circuits of the file with one way or one device connector the first has it
    let mut fed: HashSet<(usize, &str)> = HashSet::new();
    for c in &pl.circuits {
        let sys = if c.system.is_empty() {
            None
        } else {
            match systems.get(c.system.as_str()) {
                Some(&s) => Some(s),
                None => db
                    .query_row(
                        "SELECT id FROM mep_system WHERE name=?1",
                        [&c.system],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?,
            }
        };
        let ways = said.entry(c.panel).or_default();
        let number = if c.number == 0 {
            let free = |n: &u32| !ways.contains_key(n) && !numbered.contains(&(c.panel, *n));
            let known = || noted(c.panel).into_iter().flatten().copied();
            let top = known().chain(ways.keys().copied()).chain(numbered.iter().filter(|x| x.0 == c.panel).map(|x| x.1)).max();
            known().find(free).unwrap_or(top.map_or(1, |n| n + 1))
        } else {
            c.number
        };
        if ways.contains_key(&number) {
            warnings.push(way_taken(&c.name, number));
            continue;
        }
        let mut spec = CircuitSpec::new(comp_ids[c.panel], c.kind, vec![]);
        spec.number = number;
        spec.name = c.name.clone();
        spec.system = sys;
        spec.voltage = c.voltage;
        spec.poles = c.poles;
        spec.breaker = c.breaker;
        spec.cable = c.cable;
        spec.max_drop = c.max_drop;
        spec.cos_phi = c.cos_phi;
        spec.laying = c.laying.clone();
        spec.ambient_c = c.ambient_c;
        spec.grouped = c.grouped;
        spec.conductor = c.conductor;
        spec.load_type = c.load_type.clone();
        spec.rcd = c.rcd.clone();
        spec.cable_type = c.cable_type.clone();
        for (comp, conn, load) in &c.devices {
            if fed.insert((*comp, conn.as_str())) && !dead.contains(&comp_ids[*comp]) {
                spec.devices.push(CircuitDevice { comp: comp_ids[*comp], connector: conn.clone(), load: *load });
            }
        }
        let cables = c.cables.iter().filter_map(|p| Some(CableTrace { level: level_of(p)?, points: p.clone() }));
        spec.trace = cables.collect();
        ways.insert(number, spec);
    }
    Ok(said)
}

pub(super) fn way_taken(name: &str, number: u32) -> String {
    crate::words::said("io.w.ifcImpCircuitWayTaken", &[("name", &name.to_string()), ("n", &number.to_string())])
}
