// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What holds for a subject of work: its chain of inheritance, the effective work and facts with
//! their origin, and what the model itself knows (type, layers, phase). Reads only.

use rusqlite::{params, Connection, OptionalExtension};

use super::*;

/// A value with the subject it was set on.
#[derive(Clone, Debug, PartialEq)]
pub struct Found<T> {
    pub value: T,
    pub from: Subject,
    pub inherited: bool,
}

/// What holds for a subject after inheritance.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Effective {
    pub intents: Vec<Found<Intent>>,
    /// Inherited work switched off here or nearer; `from` is where it was switched off.
    pub excluded: Vec<Found<Intent>>,
    pub facts: Vec<Found<Fact>>,
    /// Facts given two different values at one step: every candidate, none chosen.
    pub conflicts: Vec<Vec<Found<Fact>>>,
}

/// One layer as the type holds it; `function` is `None` where the model does not know it.
#[derive(Clone, Debug, PartialEq)]
pub struct KnownLayer {
    pub pos: i64,
    pub material: String,
    pub thickness: f64,
    pub function: Option<&'static str>,
}

/// What the model itself knows about an element: read, never stored.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Known {
    pub layers: Vec<KnownLayer>,
    pub type_table: Option<(&'static str, i64)>,
    pub type_uid: Option<String>,
    pub build_hash: Option<String>,
    /// Stands before / after the works; `None` for a subject without phases.
    pub before: Option<bool>,
    pub after: Option<bool>,
    pub created_phase: Option<String>,
    pub demolished_phase: Option<String>,
}

/// Type row of an element (a type row is its own type).
pub(super) fn type_of(db: &Connection, kind: &str, id: i64) -> Result<Option<(&'static str, i64)>, Error> {
    if let Some(t) = TYPES.iter().copied().find(|t| *t == kind) {
        return Ok(Some((t, id)));
    }
    let found = crate::params::TYPE_OF.iter().find(|x| x.0 == kind).map(|x| (x.1, x.2));
    let (tt, col) = match found {
        Some(x) => x,
        None if crate::elem_types::KINDS.contains(&kind) => ("elem_type", "etype"),
        None => return Ok(None),
    };
    let tid: Option<i64> = db
        .prepare_cached(&format!("SELECT {col} FROM {kind} WHERE id=?1"))?
        .query_row([id], |r| r.get::<_, Option<i64>>(0))
        .optional()?
        .flatten();
    Ok(tid.map(|t| (tt, t)))
}

pub(super) fn layers(db: &Connection, tt: &str, tid: i64) -> Result<Vec<KnownLayer>, Error> {
    match tt {
        "wall_type" => {
            // only a stored function: never one guessed from the words of the material
            let flags = crate::wall_types::read_flags(db, tid)?;
            let mut st = db.prepare_cached(
                "SELECT pos, material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos",
            )?;
            let v = st
                .query_map([tid], |r| {
                    let pos: i64 = r.get(0)?;
                    let function = flags.get(&pos).and_then(|f| {
                        f.2.as_deref()
                            .and_then(crate::wall_types::LayerFn::parse)
                            .or(f.0.then_some(crate::wall_types::LayerFn::Structure))
                            .map(|x| x.key())
                    });
                    Ok(KnownLayer { pos, material: r.get(1)?, thickness: r.get(2)?, function })
                })?
                .collect::<Result<_, _>>()?;
            Ok(v)
        }
        "slab_type" => {
            let mut st = db.prepare_cached(
                "SELECT pos, material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos",
            )?;
            let v = st
                .query_map([tid], |r| {
                    Ok(KnownLayer {
                        pos: r.get(0)?,
                        material: r.get(1)?,
                        thickness: r.get(2)?,
                        function: None,
                    })
                })?
                .collect::<Result<_, _>>()?;
            Ok(v)
        }
        _ => Ok(vec![]),
    }
}

impl Model {
    /// Zones an element stands in: its room's, or those of the rooms its wall bounds.
    fn zones_of(&self, kind: &str, id: i64) -> Result<Vec<i64>, Error> {
        let wall = match kind {
            "room" => return Ok(crate::zones::zone_of(&self.db, id)?.into_iter().collect()),
            "wall" => id,
            "opening" => {
                let w: Option<i64> = self
                    .db
                    .query_row("SELECT wall FROM opening WHERE id=?1", [id], |r| r.get(0))
                    .optional()?;
                match w {
                    Some(w) => w,
                    None => return Ok(vec![]),
                }
            }
            _ => return Ok(vec![]),
        };
        let rooms: Vec<(i64, i64)> = {
            let mut st = self.db.prepare_cached(
                "SELECT z.room, z.zone FROM zone_room z JOIN room r ON r.id=z.room \
                 JOIN wall w ON w.level=r.level WHERE w.id=?1 ORDER BY z.room",
            )?;
            let v = st
                .query_map([wall], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            v
        };
        let mut out = vec![];
        // the walls of the level are read once for all its rooms
        let ids: Vec<i64> = rooms.iter().map(|r| r.0).collect();
        let bounds = self.room_boundaries_of(&ids)?;
        for (room, zone) in rooms {
            if !out.contains(&zone) && bounds.get(&room).is_some_and(|b| b.contains(&crate::Boundary::Wall(wall))) {
                out.push(zone);
            }
        }
        out.sort_unstable();
        Ok(out)
    }

    /// The subject and everything it inherits from, nearest step first. One step may hold
    /// several subjects (two zones, a group and a type).
    pub fn scope_chain(&self, s: &Subject) -> Result<Vec<Vec<Subject>>, Error> {
        check_subject(&self.db, s)?;
        let mut out = vec![vec![s.clone()]];
        let elem = Subject::new(&s.kind, s.id);
        if !s.part.is_empty() {
            out.push(vec![elem.clone()]);
        }
        let mut elems = vec![elem.clone()];
        if elem.kind == MEASURE {
            let mut st = self
                .db
                .prepare_cached("SELECT kind, elem FROM measure_ref WHERE measure=?1 ORDER BY kind, elem")?;
            let hosts: Vec<Subject> = st
                .query_map([elem.id], |r| Ok(Subject::new(&r.get::<_, String>(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            elems = hosts.into_iter().filter(|h| table_of(&h.kind).is_some()).collect();
            if !elems.is_empty() {
                out.push(elems.clone());
            }
        }
        let (mut groups, mut zones) = (vec![], vec![]);
        for e in &elems {
            let k = e.kind.as_str();
            if e.is_project() || [ZONE, GROUP, PLACE].contains(&k) || TYPES.contains(&k) {
                continue;
            }
            if let Some(g) = self.group_of(k, e.id)? {
                groups.push(Subject::new(GROUP, g));
            }
            if let Some((t, i)) = type_of(&self.db, k, e.id)? {
                groups.push(Subject::new(t, i));
            }
            for z in self.zones_of(k, e.id)? {
                zones.push(Subject::new(ZONE, z));
            }
        }
        for mut step in [groups, zones] {
            step.sort();
            step.dedup();
            if !step.is_empty() {
                out.push(step);
            }
        }
        if !s.is_project() {
            out.push(vec![Subject::project()]);
        }
        Ok(out)
    }

    /// What holds for a subject: the nearest fact per name, work from every step unless it was
    /// switched off nearer, each with the subject it was set on.
    pub fn scope_effective(&self, s: &Subject) -> Result<Effective, Error> {
        let chain = self.scope_chain(s)?;
        let mut e = Effective::default();
        // far to near: a nearer row for the same work replaces a farther one
        for sub in chain.iter().rev().flatten() {
            let rows: Vec<(i64, i64)> = {
                let mut st = self.db.prepare_cached(
                    "SELECT intent, mode FROM scope_on WHERE kind=?1 AND ref=?2 AND part=?3 ORDER BY intent",
                )?;
                let v = st
                    .query_map(params![sub.kind, sub.id, sub.part], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                v
            };
            for (id, mode) in rows {
                let here = Found {
                    value: intent(&self.db, id)?,
                    from: sub.clone(),
                    inherited: sub != s,
                };
                let was_on = e.intents.iter().any(|x| x.value.id == id);
                e.intents.retain(|x| x.value.id != id);
                e.excluded.retain(|x| x.value.id != id);
                if mode > 0 {
                    e.intents.push(here);
                } else if was_on {
                    e.excluded.push(here);
                }
            }
        }
        e.intents.sort_by_key(|x| x.value.id);
        e.excluded.sort_by_key(|x| x.value.id);
        let mut seen: Vec<(String, Moment)> = vec![];
        for step in &chain {
            let mut found: Vec<Found<Fact>> = vec![];
            for sub in step {
                let here = facts(&self.db, "kind=?1 AND ref=?2 AND part=?3", &[&sub.kind, &sub.id, &sub.part])?;
                found.extend(here.into_iter().map(|value| Found {
                    value,
                    from: sub.clone(),
                    inherited: sub != s,
                }));
            }
            let mut keys: Vec<(String, Moment)> = found
                .iter()
                .map(|f| (f.value.spec.name.clone(), f.value.spec.moment))
                .collect();
            keys.sort();
            keys.dedup();
            for k in keys.into_iter().filter(|k| !seen.contains(k)).collect::<Vec<_>>() {
                let mut same: Vec<Found<Fact>> = found
                    .iter()
                    .filter(|f| f.value.spec.name == k.0 && f.value.spec.moment == k.1)
                    .cloned()
                    .collect();
                if same.iter().all(|f| f.value.says() == same[0].value.says()) {
                    e.facts.push(same.swap_remove(0));
                } else {
                    e.conflicts.push(same);
                }
                seen.push(k);
            }
        }
        e.facts.sort_by(|a, b| {
            let key = |f: &Found<Fact>| (f.value.spec.name.clone(), f.value.spec.moment);
            key(a).cmp(&key(b))
        });
        Ok(e)
    }

    /// What the model itself knows about an element or type: layers, type, phase and whether it
    /// stands before and after the works.
    pub fn scope_known(&self, s: &Subject) -> Result<Known, Error> {
        check_subject(&self.db, s)?;
        let mut k = Known::default();
        if let Some((t, i)) = type_of(&self.db, &s.kind, s.id)? {
            k.layers = layers(&self.db, t, i)?;
            k.build_hash = hash_of(&k.layers);
            k.type_uid = type_uid(&self.db, t, i)?;
            k.type_table = Some((t, i));
        }
        if crate::phases::PHASED.contains(&s.kind.as_str()) {
            let ix = self.phase_index()?;
            let p = self.element_phase(&s.kind, s.id)?;
            let cur = ix.pos(self.current_phase()?).unwrap_or(0);
            let born = ix.pos(p.created).unwrap_or(0);
            let gone = p.demolished.and_then(|d| ix.pos(d));
            k.before = Some(born < cur && gone.is_none_or(|g| g >= cur));
            k.after = Some(born <= cur && gone.is_none_or(|g| g > cur));
            k.created_phase = Some(ix.name(p.created).to_string());
            k.demolished_phase = p.demolished.map(|d| ix.name(d).to_string());
        }
        Ok(k)
    }
}
