// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stages of the generator on the semantics of any model: a project read back from a model
//! (storeys, rooms with outline, kind and owner, walls, slabs, shafts) gets the systems the
//! build would give it, under the spec's rules and structure. Nothing of the layout is read.

use super::fit_rules::rules_for;
use super::furnish::{furnish, RoomIn};
use super::{assembly, rules, svc, GProject, ProjectSpec, RoomKind};
use std::collections::HashSet;

/// The systems a model's semantics take, in the order they run.
pub const SYSTEMS: [&str; 6] = ["furnish", "water", "electrical", "sprinkler", "heating", "hvac"];

/// Runs the named systems on `p` in [`SYSTEMS`] order; an unknown name is refused before any
/// runs. Fixtures are appended after those `p` already has.
pub fn add_services(spec: &ProjectSpec, p: &mut GProject, systems: &[String]) -> Result<(), String> {
    if let Some(s) = systems.iter().find(|s| !SYSTEMS.contains(&s.as_str())) {
        return Err(format!("unknown system {s}; known: {}", SYSTEMS.join(", ")));
    }
    if p.storeys.is_empty() {
        return Err("the model has no storey with rooms".into());
    }
    let on = |s: &str| systems.iter().any(|x| x == s);
    p.services.names = ["power", "cold", "hot", "sanitary"]
        .iter()
        .map(|k| svc::text(&["systems", k], spec.lang))
        .collect();
    assembly::with_structure(spec.design.structure, assembly::project_rating(spec), || {
        rules::scoped(&spec.rules, || {
            if on("furnish") {
                fit_all(spec, p)?;
            }
            // rooms of any orthogonal outline are served through their working rectangle
            if on("water") {
                super::water::plumb(spec, p);
            }
            if on("electrical") {
                super::elec::wire(spec, p);
            }
            if on("heating") {
                p.services.heat_name = super::names::tr(spec.lang, "", "Heating");
                super::heating::heat(spec, p)?;
            }
            if on("hvac") {
                hvac(spec, p).map_err(|e| e.to_string())?;
            }
            if on("sprinkler") {
                if p.storeys[0].layout.slab.len() < 3 {
                    return Err("the ground storey has no floor slab: sprinkler risers stand on its plate".to_string());
                }
                p.fire.name = super::names::tr(spec.lang, "", "Sprinklers");
                super::sprinkler::sprinklers(p);
            }
            Ok(())
        })
    })
}

/// Ventilation: the corridor design where every storey has a corridor to hang the mains on, else
/// units and terminals in the rooms with ducts routed through the ceiling void.
fn hvac(spec: &ProjectSpec, p: &mut GProject) -> Result<(), crate::GenError> {
    let corridor = |s: &super::PStorey| s.rooms.iter().any(|r| r.kind == RoomKind::Corridor);
    if p.storeys.iter().all(corridor) {
        let mut q = p.clone();
        let ok = super::hvac::ventilate(spec, &mut q).is_ok() && !q.hvac.ducts.is_empty();
        if ok {
            *p = q;
            return Ok(());
        }
    }
    super::hvac::ventilate_free(spec, p)
}

/// Fits out every room of every storey in its usable rectangle, by the spec's fit-out rules.
fn fit_all(spec: &ProjectSpec, p: &mut GProject) -> Result<(), String> {
    let rules = rules_for(spec.furnish.as_ref()).map_err(|e| e.join("; "))?;
    let mut dwell = HashSet::new();
    for s in p.storeys.iter_mut().chain(p.basements.iter_mut()) {
        let l = &s.layout;
        let mut index = vec![];
        let mut rooms = vec![];
        for (i, (g, r)) in l.rooms.iter().zip(&s.rooms).enumerate() {
            let Some(rect) = super::anygeo::fitout::rect(l, &g.polygon) else { continue };
            index.push(i);
            rooms.push(RoomIn {
                rect,
                kind: r.kind,
                owner: r.owner,
                name: &g.name,
                tags: spec.room_tags.of(r.kind, &g.name),
                keep: vec![],
            });
        }
        let (fx, fit) = furnish(l, &rooms, s.height, (spec.typology, spec.traits.one_household), &rules, &mut dwell);
        s.layout.fixtures.extend(fx);
        s.fit.extend(fit.into_iter().map(|mut f| {
            f.room = index[f.room];
            f
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::project::{build_project, parse_spec, SvcSys};

    /// Water and power laid on a model that came without them: its wet fixtures get supply and
    /// drain, its rooms get power.
    #[test]
    fn water_and_power_are_added_to_a_model_without_them() {
        let spec = parse_spec(&serde_json::json!({"typology": "house", "floors": 2, "services": false})).unwrap();
        let mut p = build_project(&spec).unwrap();
        assert!(p.services.links.is_empty());
        super::add_services(&spec, &mut p, &["water".into(), "electrical".into()]).unwrap();
        let has = |sys: SvcSys| p.services.links.iter().any(|l| l.sys == sys);
        assert!(has(SvcSys::Cold) && has(SvcSys::Sanitary), "water on the model");
        assert!(has(SvcSys::Power), "power on the model");
        assert!(super::add_services(&spec, &mut p, &["teleport".into()]).is_err());
    }
}
