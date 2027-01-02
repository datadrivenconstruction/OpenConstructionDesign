// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Circuits against the source: a circuit has no link of its own, so the base of its panel notes
//! what the file says of each way. A save over the source does not write circuits.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{params, Connection};
use serde_json::{json, Map, Value as J};

use super::{Decision, Merge, GONE};
use crate::{CircuitSpec, Error, Model, Snapshots};

/// Base key of the circuits of a component as the file holds them, by way number (ignored by
/// every diff). Absent: imported before the note, nothing is known.
pub const CIRCUITS_HERE: &str = "~circuits";

/// A circuit that the source does not hold as it is here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CircuitChange {
    New { circuit: i64 },
    Edited { circuit: i64 },
    Deleted { panel: i64 },
}

/// A circuit as the base of its panel notes it; numbers as text, exact.
pub fn circuit_note(s: &CircuitSpec) -> J {
    let devices: Vec<J> =
        s.devices.iter().map(|d| json!([d.comp, d.connector, d.load.map(|l| l.to_string())])).collect();
    let cables: Vec<String> = s.trace.iter().map(|t| crate::points_text(&t.points)).collect();
    json!({
        "own": [
            s.name.clone(),
            s.kind.name().to_string(),
            s.voltage.to_string(),
            s.poles.to_string(),
            s.breaker.to_string(),
            s.cable.to_string(),
            s.max_drop.to_string(),
            s.cos_phi.to_string(),
            s.laying.clone(),
            s.ambient_c.to_string(),
            s.grouped.to_string(),
            s.conductor.name().to_string(),
            s.load_type.clone(),
            s.rcd.clone(),
            s.cable_type.clone(),
        ],
        "system": s.system,
        "devices": devices,
        "cables": cables,
    })
}

/// The way of a conflict field `~circuits:<way>`.
pub(super) fn way_of(field: &str) -> Option<&str> {
    field.strip_prefix(CIRCUITS_HERE)?.strip_prefix(':')
}

/// The note of one way of a panel as it is here, Null where there is no circuit.
pub(super) fn way_here(db: &Connection, panel: i64, way: &str) -> Result<J, Error> {
    let here = crate::mep::circuits_in(db, Some(panel))?;
    Ok(here.iter().find(|c| c.spec.number.to_string() == way).map_or(J::Null, |c| circuit_note(&c.spec)))
}

/// A noted circuit for the conflict list: name, voltage, breaker, cable and number of devices.
pub(super) fn way_text(note: &J) -> String {
    let own = |i: usize| note["own"][i].as_str().unwrap_or_default();
    let devices = note["devices"].as_array().map_or(0, Vec::len);
    format!("{} · {} V · {} A · {} mm² · ×{devices}", own(0), own(2), own(4), own(5))
}

/// The circuits of a file read again, against those here and the notes of the last import. All
/// panels are compared before the first circuit is written: a device may change its circuit.
pub struct CircuitMerge {
    /// The file has no circuit at all: its writer does not keep them, so none was deleted there.
    lost: bool,
    comps: HashSet<i64>,
    systems: HashSet<i64>,
    takes: Vec<(Option<i64>, Option<CircuitSpec>)>,
}

impl CircuitMerge {
    /// `fresh`: components inserted by this import, on ids an old note may have for deleted ones.
    pub fn new(db: &Connection, lost: bool, fresh: &HashSet<i64>) -> Result<Self, Error> {
        let mut comps = ids_of(db, "comp")?;
        comps.retain(|c| !fresh.contains(c));
        Ok(Self { lost, comps, systems: ids_of(db, "mep_system")?, takes: vec![] })
    }

    /// Compares the ways of `file` with those of component `panel` and notes the file's. With no
    /// note yet every way that differs is a conflict, and so is one the file does not have where
    /// this reading may delete.
    pub fn panel(
        &mut self,
        merge: &mut Merge,
        db: &Connection,
        snaps: &mut Snapshots,
        (guid, panel): (&str, i64),
        mut file: BTreeMap<u32, CircuitSpec>,
    ) -> Result<(), Error> {
        let noted = match merge.base_value(db, guid, CIRCUITS_HERE)? {
            Some(J::Object(m)) => Some(m),
            _ => None,
        };
        let all_here = noted.is_none() && merge.policy.delete_removed;
        if file.is_empty() && (self.lost || (!all_here && noted.as_ref().is_none_or(Map::is_empty))) {
            merge.base_only(guid, "comp", panel, CIRCUITS_HERE, J::Object(noted.unwrap_or_default()));
            return Ok(());
        }
        let mut here: BTreeMap<u32, (i64, J)> = crate::mep::circuits_in(db, Some(panel))?
            .into_iter()
            .map(|c| (c.spec.number, (c.id, circuit_note(&c.spec))))
            .collect();
        let known = noted.iter().flat_map(Map::keys).filter_map(|n| n.parse::<u32>().ok());
        let mut ways: BTreeSet<u32> = file.keys().copied().chain(known).collect();
        if all_here {
            ways.extend(here.keys());
        }
        let mut note = Map::new();
        for n in ways {
            let key = n.to_string();
            let base = noted.as_ref().map(|m| m.get(&key).cloned().unwrap_or(J::Null));
            let mut spec = file.remove(&n);
            // a network deleted here stays out of its circuits
            let system = base.as_ref().and_then(|b| b.get("system")).and_then(J::as_i64);
            if let Some(s) = spec.as_mut().filter(|_| system.is_some_and(|s| !self.systems.contains(&s))) {
                s.system = None;
            }
            let theirs = spec.as_ref().map_or(J::Null, circuit_note);
            let (id, mine) = here.remove(&n).map_or((None, J::Null), |(id, m)| (Some(id), m));
            let base = base.map(|b| living(b, &self.comps, &self.systems));
            if theirs.is_null() && !merge.policy.delete_removed && base.as_ref() == Some(&mine) {
                note.insert(key, mine);
                continue;
            }
            let field = format!("{CIRCUITS_HERE}:{n}");
            let was = base.clone().unwrap_or(J::Null);
            let d = merge.noted(db, snaps, (guid, "comp", panel), &field, base.as_ref(), &mine, &theirs, [&was, &mine, &theirs])?;
            if d == Decision::Take {
                self.takes.push((id, spec));
            }
            if !theirs.is_null() {
                note.insert(key, theirs);
            }
        }
        merge.base_only(guid, "comp", panel, CIRCUITS_HERE, J::Object(note));
        Ok(())
    }

    /// Writes the circuits taken from the file.
    pub fn write(self, db: &Connection, snaps: &mut Snapshots) -> Result<(), Error> {
        crate::mep::take_circuits(db, snaps, &self.takes)
    }
}

fn ids_of(db: &Connection, table: &str) -> Result<HashSet<i64>, Error> {
    let mut st = db.prepare(&format!("SELECT id FROM {table}"))?;
    let ids = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

impl Model {
    /// Circuits added, changed or deleted here since `source` was read. What a deleted device,
    /// network or panel takes along is that deletion's, not the circuit's.
    pub fn circuits_not_in_source(&self, source: &str) -> Result<Vec<CircuitChange>, Error> {
        let mut st = self.db.prepare(
            "SELECT c.id, e.guid IS NOT NULL, b.vals FROM comp c \
             LEFT JOIN ext_ref e ON e.source=?1 AND e.kind='comp' AND e.ref=c.id \
             LEFT JOIN src_base b ON b.source=e.source AND b.guid=e.guid \
             WHERE (c.id IN (SELECT panel FROM elec_circuit) OR instr(CAST(b.vals AS TEXT), '\"~circuits\":{\"') > 0) \
             AND (e.guid IS NOT NULL OR NOT EXISTS (SELECT 1 FROM ext_ref x WHERE x.kind='comp' AND x.ref=c.id)) \
             GROUP BY c.id ORDER BY c.id",
        )?;
        let panels = st
            .query_map(params![source], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<(i64, bool, Option<String>)>, _>>()?;
        if panels.is_empty() {
            return Ok(vec![]);
        }
        let (comps, systems) = (ids_of(&self.db, "comp")?, ids_of(&self.db, "mep_system")?);
        let mut now: HashMap<i64, Vec<(i64, String, J)>> = HashMap::new();
        for c in self.circuits(None)? {
            now.entry(c.spec.panel).or_default().push((c.id, c.spec.number.to_string(), circuit_note(&c.spec)));
        }
        let mut out = vec![];
        for (panel, linked, vals) in panels {
            let vals = vals.map(|v| super::parse_fields(&v)).unwrap_or_default();
            // a panel drawn here, or gone from the file, has none of its circuits there
            let then = if !linked || vals.contains_key(GONE) {
                Map::new()
            } else {
                match vals.get(CIRCUITS_HERE).and_then(J::as_object) {
                    Some(m) => m.clone(),
                    None => continue,
                }
            };
            let here = now.remove(&panel).unwrap_or_default();
            if then.keys().any(|n| !here.iter().any(|h| h.1 == *n)) {
                out.push(CircuitChange::Deleted { panel });
            }
            for (circuit, number, note) in here {
                match then.get(&number) {
                    None => out.push(CircuitChange::New { circuit }),
                    Some(t) if living(t.clone(), &comps, &systems) != note => out.push(CircuitChange::Edited { circuit }),
                    Some(_) => {}
                }
            }
        }
        Ok(out)
    }
}

/// `note` without the devices and the network deleted here since.
fn living(mut note: J, comps: &HashSet<i64>, systems: &HashSet<i64>) -> J {
    if let Some(d) = note.get_mut("devices").and_then(J::as_array_mut) {
        d.retain(|d| d.get(0).and_then(J::as_i64).is_some_and(|c| comps.contains(&c)));
    }
    if let Some(s) = note.get_mut("system") {
        if s.as_i64().is_some_and(|i| !systems.contains(&i)) {
            *s = J::Null;
        }
    }
    note
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CircuitDevice, CircuitKind, CompHost, CompSpec, DeviceSpec, LayerSpec, WallSpec};

    /// A panel with way 1 to two sockets: model, panel, sockets, circuit.
    fn wired() -> (Model, i64, [i64; 2], i64) {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let wall_type = m.add_wall_type("W", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let wall = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let wall = m.add_wall(&wall).unwrap();
        let mut put = |family: &str, ty: &str, x: f64| {
            let mut place = CompSpec::at(level, 0, x, 0.0);
            place.host = CompHost::Wall(wall);
            place.at.2 = 1.2;
            m.mep_place(&DeviceSpec { family: family.into(), ty: ty.into(), place, system: None, flow: None }).unwrap().comp
        };
        let panel = put("Distribution Board", "400x600", 0.5);
        let sockets = [2.0, 4.0].map(|x| put("Socket Outlet", "Single", x));
        let devices = sockets.map(|comp| CircuitDevice { comp, connector: "Power".into(), load: Some(300.0) });
        let mut c = CircuitSpec::new(panel, CircuitKind::Power, devices.to_vec());
        c.number = 1;
        c.name = "Way 1".into();
        let circuit = m.add_circuit(&c).unwrap();
        (m, panel, sockets, circuit)
    }

    /// The panel as `source` left it, with the circuits it has now.
    fn link(m: &Model, source: &str, panel: i64, noted: bool) {
        let ways: Map<String, J> =
            m.circuits(Some(panel)).unwrap().iter().map(|c| (c.spec.number.to_string(), circuit_note(&c.spec))).collect();
        let vals = if noted { BTreeMap::from([(CIRCUITS_HERE.to_string(), J::Object(ways))]) } else { BTreeMap::new() };
        let q = "INSERT INTO ext_ref(source,guid,kind,ref) VALUES (?1,'g','comp',?2)";
        m.sql().execute(q, params![source, panel]).unwrap();
        let q = "INSERT INTO src_base(source,guid,kind,vals) VALUES (?1,'g','comp',?2)";
        m.sql().execute(q, params![source, super::super::fields_text(&vals)]).unwrap();
    }

    #[test]
    fn what_a_deleted_device_or_panel_takes_along_is_no_change_of_the_circuit() {
        let (mut m, panel, sockets, circuit) = wired();
        link(&m, "s", panel, true);
        assert!(m.circuits_not_in_source("s").unwrap().is_empty());
        m.delete_component(sockets[0]).unwrap();
        assert_eq!(m.circuits(None).unwrap()[0].spec.devices.len(), 1);
        assert!(m.circuits_not_in_source("s").unwrap().is_empty());
        // the load of the socket that is left is a change
        let mut c = m.circuits(None).unwrap().remove(0);
        c.spec.devices[0].load = Some(450.0);
        m.update_circuit(circuit, &c.spec).unwrap();
        assert_eq!(m.circuits_not_in_source("s").unwrap(), [CircuitChange::Edited { circuit }]);
        m.delete_circuit(circuit).unwrap();
        assert_eq!(m.circuits_not_in_source("s").unwrap(), [CircuitChange::Deleted { panel }]);
        m.delete_component(panel).unwrap();
        assert!(m.circuits_not_in_source("s").unwrap().is_empty());
    }

    #[test]
    fn circuits_are_told_of_to_the_file_their_panel_came_from() {
        let (m, panel, _, circuit) = wired();
        // drawn here: no file has it
        assert_eq!(m.circuits_not_in_source("s").unwrap(), [CircuitChange::New { circuit }]);
        link(&m, "s", panel, true);
        assert!(m.circuits_not_in_source("s").unwrap().is_empty());
        assert!(m.circuits_not_in_source("another file").unwrap().is_empty());
    }

    #[test]
    fn a_noted_circuit_is_shown_in_words() {
        let (m, ..) = wired();
        let c = m.circuits(None).unwrap().remove(0);
        let want = format!("Way 1 · {} V · {} A · {} mm² · ×2", c.spec.voltage, c.spec.breaker, c.spec.cable);
        assert_eq!(super::super::show(&circuit_note(&c.spec)), want);
        assert_eq!((way_of("~circuits:12"), way_of("~circuits"), way_of("p:1")), (Some("12"), None, None));
    }

    #[test]
    fn nothing_is_told_of_a_panel_imported_before_the_note() {
        let (mut m, panel, _, circuit) = wired();
        link(&m, "s", panel, false);
        m.delete_circuit(circuit).unwrap();
        assert!(m.circuits_not_in_source("s").unwrap().is_empty());
    }
}
