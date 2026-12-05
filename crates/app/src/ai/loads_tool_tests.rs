// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The MEP read tools over the wire: loads per room and zone, connectors, run sizes and flows in
//! the schedule, and one `mep:N` for a run in every reply.

use crate::ai::session::pure_exec::PureRun;
use crate::geom_props::tests::fixture;
use serde_json::{json, Value as J};

fn ok(r: &mut PureRun, tool: &str, a: J) -> String {
    let o = r.call(tool, &a);
    assert!(!o.is_error, "{tool}: {}", o.text);
    o.text
}

#[test]
fn compute_loads_answers_per_room_and_zone_and_names_its_inputs() {
    let mut fx = fixture();
    let room = fx.ids["room"];
    let zone = fx.ed.model.add_zone(&ddc_model::ZoneSpec { name: "North".into(), rooms: vec![room] }).unwrap();
    crate::space_loads::set_text(&mut fx.ed.model, room, &crate::space_loads::PEOPLE, "6").unwrap();
    let mut r = PureRun::of_editor(&fx.ed, "loads");
    let t = ok(&mut r, "compute_loads", json!({}));
    for want in [&format!("\"room:{room}\""), &format!("\"zone:{zone}\""), "\"heating_w\"", "\"cooling_sensible_w\"", "\"supply_air_m3h\"", "\"supply_from\""] {
        assert!(t.contains(want), "{want}: {t}");
    }
    let t = ok(&mut r, "compute_loads", json!({"zone": format!("zone:{zone}")}));
    assert!(t.contains(&format!("\"room:{room}\"")), "{t}");
    let e = r.call("compute_loads", &json!({"rooms": ["wall:1"]}));
    assert!(e.is_error && e.text.contains("room:ID"), "{}", e.text);
}

#[test]
fn list_connectors_names_each_connector_and_a_wrong_name_lists_them() {
    let fx = fixture();
    let comp = fx.ids["comp"];
    let mut r = PureRun::of_editor(&fx.ed, "connectors");
    let t = ok(&mut r, "list_connectors", json!({"elems": [format!("comp:{comp}")]}));
    assert!(t.contains(&format!("comp:{comp}/")) && t.contains("\"domain\""), "{t}");
    let names: Vec<String> = fx.ed.model.component_ports(Some(comp)).unwrap().into_iter().map(|p| p.name).collect();
    assert!(!names.is_empty());
    let e = fx.ed.model.no_connector(comp, "Nope").to_string();
    assert!(names.iter().all(|n| e.contains(n.as_str())), "{e}");
}

#[test]
fn a_run_is_mep_n_in_describe_and_its_schedule_has_size_flow_and_velocity() {
    let fx = fixture();
    let run = fx.ids["mep_run"];
    let mut r = PureRun::of_editor(&fx.ed, "mep_ids");
    for alias in ["mep", "mep_run", "pipe"] {
        let t = ok(&mut r, "elem_describe", json!({"ref": format!("{alias}:{run}")}));
        assert!(t.contains(&format!("\"ref\":\"mep:{run}\"")), "{alias}: {t}");
    }
    let e = r.call("query_relations", &json!({"ref": format!("mep:{run}"), "rel": "hosts"}));
    assert!(e.is_error && e.text.contains("list_connectors") && !e.text.contains("unknown category"), "{}", e.text);
    for cat in ["mep", "pipe"] {
        let t = ok(&mut r, "schedule", json!({"cat": cat}));
        assert!(t.contains("size_mm") && t.contains("flow_l_s"), "{cat}: {t}");
    }
    let (cols, rows) = crate::schedule::cats::build(&fx.ed, crate::schedule::Cat::MepRuns, ddc_ui::Lang::En);
    let keys: Vec<&str> = cols.iter().map(|c| c.key.as_str()).collect();
    for k in ["size", "flow", "flow_unit", "velocity"] {
        assert!(keys.contains(&k), "{keys:?}");
    }
    let at = keys.iter().position(|k| *k == "size").unwrap();
    let row = rows.iter().find(|x| x.id == run).expect("the run's row");
    assert!(matches!(&row.vals[at], crate::schedule::Val::T(s) if s.contains("50")), "{:?}", row.vals[at]);
}
