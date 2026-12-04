// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Networks through the universal element tools: read the findings, flow and speed of a system,
//! make a system, size a whole network in one undo step.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_model::{CompSpec, DeviceSpec, LayerSpec, NetReq, RouteFrom, SlabSpec, SystemKind};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

/// An air handling unit and four ceiling diffusers of 200 m3/h, routed as one supply network.
fn office() -> (Editor, i64, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let l1 = ed.level;
    let m = &mut ed.model;
    let l2 = m.add_level("Slab over", 3.6).unwrap();
    let layer = LayerSpec { material: "Concrete".into(), thickness: 0.2 };
    let st = m.add_slab_type("Office slab", &[layer]).unwrap();
    m.add_slab(&SlabSpec {
        level: l2,
        slab_type: st,
        offset: 0.0,
        outer: vec![(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)],
        holes: vec![],
    })
    .unwrap();
    let put = |m: &mut ddc_model::Model, family: &str, ty: &str, at: (f64, f64, f64)| {
        let mut place = CompSpec::at(l1, 0, at.0, at.1);
        place.at.2 = at.2;
        let spec = DeviceSpec { family: family.into(), ty: ty.into(), place, system: None, flow: None };
        m.mep_place(&spec).unwrap().comp
    };
    let ahu = put(m, "Air Handling Unit", "2000x1000", (1.5, 4.0, 0.0));
    let mut d = vec![];
    for (x, y) in [(5.0, 2.0), (5.0, 6.0), (9.0, 2.0), (9.0, 6.0)] {
        let c = put(m, "Supply Diffuser", "300x300", (x, y, 2.7));
        m.mep_set_port_flow(c, "Air", Some(200.0)).unwrap();
        d.push(c);
    }
    let from = RouteFrom::Port { comp: ahu, connector: "Supply".into() };
    let mut r = NetReq::new("SA", SystemKind::SupplyAir, l1, from);
    r.to = d.iter().map(|c| (*c, "Air".to_string())).collect();
    r.friction = Some(1.0);
    r.plenum = Some((2.7, 3.4));
    let p = m.mep_plan_net(&r).unwrap();
    assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
    m.mep_build(&p.build).unwrap();
    let sa = m.mep_systems().unwrap()[0].id;
    ed.reload().unwrap();
    (ed, sa, d)
}

/// A supply system whose only duct ends in the air.
fn loose_duct() -> (Editor, i64) {
    let mut ed = walls();
    let sa = ed.model.add_mep_system("Loose supply", SystemKind::SupplyAir).unwrap();
    let duct = ddc_geom::mep::Section::new(
        ddc_geom::mep::Domain::Duct,
        ddc_geom::mep::Shape::Round { d: 0.2 },
    );
    let pts = vec![(1.0, 1.0, 2.5), (5.0, 1.0, 2.5)];
    ed.model.add_mep_run(&ddc_model::RunSpec::new(sa, ed.level, duct, pts)).unwrap();
    ed.reload().unwrap();
    (ed, sa)
}

fn answer(text: &str) -> J {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn one(ed: &mut Editor, args: J) -> (String, bool) {
    let (_s, provider) = run(ed, vec![tool("elem_describe", args)]);
    tool_results(&provider).remove(0)
}

#[test]
fn the_open_ends_of_a_network_are_read_with_their_run() {
    let (mut ed, sa) = loose_duct();
    let run_id = ed.model.mep_runs(Some(sa)).unwrap()[0];
    let (text, err) = one(&mut ed, json!({"ref": format!("mep_system:{sa}")}));
    assert!(!err, "{text}");
    let v = answer(&text);
    let all = v["findings"].as_array().unwrap();
    let keys: Vec<&str> = all.iter().filter_map(|f| f["code"].as_str()).collect();
    assert!(keys.contains(&"open_end") && keys.contains(&"no_flow"), "{keys:?}");
    let open = all.iter().find(|f| f["code"] == "open_end").unwrap();
    assert_eq!(open["run"], format!("mep:{run_id}"));
    // the text is in the person's language: filled in, and naming the run
    let text = open["text"].as_str().unwrap();
    assert!(text.contains(&run_id.to_string()) && !text.contains('{') && !text.contains("mep.issue"), "{open}");
    // the list of every system names the same one
    let (text, err) = one(&mut ed, json!({"ref": "mep_system:all"}));
    assert!(!err, "{text}");
    let v = answer(&text);
    assert_eq!(v["systems"][0]["ref"], format!("mep_system:{sa}"));
    assert_eq!(v["systems"][0]["name"], "Loose supply");
}

#[test]
fn an_empty_model_lists_no_systems_and_a_wrong_number_is_refused() {
    let mut ed = walls();
    let (text, err) = one(&mut ed, json!({"ref": "mep_system:all"}));
    assert!(!err, "{text}");
    assert_eq!(answer(&text)["systems"].as_array().unwrap().len(), 0);
    let (text, err) = one(&mut ed, json!({"ref": "mep_system:77"}));
    assert!(err && text.contains("no system 77"), "{text}");
}

#[test]
fn flow_and_speed_are_read_per_network_and_per_run() {
    let (mut ed, sa, _) = office();
    let c = ed.model.mep_check(sa).unwrap();
    let (text, err) = one(&mut ed, json!({"ref": format!("mep_system:{sa}")}));
    assert!(!err, "{text}");
    let v = answer(&text);
    assert_eq!(v["total_flow"].as_f64(), Some(800.0), "{v}");
    assert_eq!(v["flow_unit"], "m3/h");
    let worst = c.runs.iter().max_by(|a, b| a.speed.unwrap().total_cmp(&b.speed.unwrap())).unwrap();
    let first = &v["runs"][0];
    assert_eq!(first["ref"], format!("mep:{}", worst.run));
    assert!((first["speed_m_s"].as_f64().unwrap() - worst.speed.unwrap()).abs() < 1e-3, "{first}");
    let (text, err) = one(&mut ed, json!({"ref": format!("mep:{}", worst.run)}));
    assert!(!err, "{text}");
    let v = answer(&text);
    assert!((v["network"]["flow"].as_f64().unwrap() - worst.flow).abs() < 1e-3, "{v}");
    assert_eq!(v["network"]["system"], format!("mep_system:{sa}"));
}

#[test]
fn a_system_is_made_and_takes_a_run_of_the_same_plan() {
    let mut ed = walls();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(
        &mut ed,
        vec![
            tool(
                "create_elements",
                json!({"title": "System", "cat": "mep_system", "items": [{"name": "Supply 7", "kind": "supply_air"}]}),
            ),
            tool(
                "create_elements",
                json!({"title": "Duct", "cat": "mep", "items": [{"system": "mep_system:1", "domain": "duct",
                       "diameter": 0.2, "points": [[1.0, 1.0, 2.5], [5.0, 1.0, 2.5]]}]}),
            ),
        ],
    );
    let r = tool_results(&provider);
    assert!(!r[0].1 && r[0].0.contains("mep_system:1"), "{}", r[0].0);
    assert!(!r[1].1, "{}", r[1].0);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let all = ed.model.mep_systems().unwrap();
    assert_eq!((all[0].name.as_str(), all[0].kind), ("Supply 7", SystemKind::SupplyAir));
    assert_eq!(ed.model.mep_runs(Some(all[0].id)).unwrap().len(), 1);
}

#[test]
fn an_ai_run_ending_on_another_run_cuts_it_and_makes_a_tee() {
    let mut ed = walls();
    let sa = ed.model.add_mep_system("Supply 8", SystemKind::SupplyAir).unwrap();
    ed.reload().unwrap();
    let sys = format!("mep_system:{sa}");
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "create_elements",
            json!({"title": "Ducts", "cat": "mep", "items": [
                {"system": sys, "domain": "duct", "diameter": 0.3, "points": [[1.0, 1.0, 2.5], [9.0, 1.0, 2.5]]},
                {"system": sys, "domain": "duct", "diameter": 0.2, "points": [[5.0, 4.0, 2.5], [5.0, 1.0, 2.5]]}]}),
        )],
    );
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut ed);
    assert_eq!(ed.model.mep_runs(Some(sa)).unwrap().len(), 3, "the first duct is cut at the tee");
    let net = ed.model.mep_network(Some(sa)).unwrap();
    assert_eq!(net.count(ddc_model::FittingKind::Tee), 1);
    assert_eq!(net.open_ends.len(), 3);
}

#[test]
fn a_system_with_a_taken_name_no_name_or_a_strange_kind_is_refused() {
    let mut ed = walls();
    ed.model.add_mep_system("Supply", SystemKind::SupplyAir).unwrap();
    let before = live_hash(&ed.model);
    let make = |items: J| tool("create_elements", json!({"title": "S", "cat": "mep_system", "items": items}));
    let (_s, provider) = run(
        &mut ed,
        vec![
            make(json!([{"name": "supply ", "kind": "supply_air"}])),
            make(json!([{"name": "  ", "kind": "supply_air"}])),
            make(json!([{"name": "X", "kind": "lava"}])),
            make(json!([{"name": "Y", "kind": "heating"}, {"name": "Y", "kind": "heating"}])),
        ],
    );
    for (text, err) in tool_results(&provider) {
        assert!(err, "{text}");
    }
    assert_eq!(live_hash(&ed.model), before);
}

/// Runs of 180 and 200 mm made 160 mm: too narrow for their flow, and the straights hold what they had.
fn narrow(m: &mut ddc_model::Model, sa: i64) {
    for id in m.mep_runs(Some(sa)).unwrap() {
        let mut s = m.mep_run(id).unwrap();
        if matches!(s.section.shape, ddc_model::MepShape::Round { d } if d > 0.17 && d < 0.21) {
            s.section.shape = ddc_model::MepShape::Round { d: 0.16 };
            m.update_mep_run(id, &s).unwrap();
        }
    }
}

#[test]
fn a_whole_network_is_sized_by_one_command_in_one_undo_step() {
    let (mut ed, sa, _) = office();
    narrow(&mut ed.model, sa);
    ed.reload().unwrap();
    let fast = |ed: &Editor| {
        let c = ed.model.mep_check(sa).unwrap();
        c.runs.iter().filter(|r| r.speed.unwrap() > 5.0 + 1e-9).count()
    };
    assert!(fast(&ed) > 0, "the fixture starts too fast");
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "elem_set",
            json!({"title": "Size", "ref": format!("mep_system:{sa}"), "name": "size_speed", "value": "5"}),
        )],
    );
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    assert!(fast(&ed) > 0, "a draft never touches the model");
    // one journal row, undone exactly
    apply_and_check(&mut s, &mut ed);
    assert_eq!(fast(&ed), 0);
    assert_eq!(ed.model.mep_check(sa).unwrap().errors(), 0);
}

#[test]
fn a_network_that_cannot_be_sized_says_why_and_plans_nothing() {
    let (mut ed, sa) = loose_duct();
    let before = live_hash(&ed.model);
    let set = |name: &str, value: &str| {
        tool("elem_set", json!({"title": "Size", "ref": format!("mep_system:{sa}"), "name": name, "value": value}))
    };
    let (_s, provider) = run(
        &mut ed,
        vec![set("size_speed", "4"), set("size_speed", "fast"), set("size_speed", "-1"), set("color", "1")],
    );
    let r = tool_results(&provider);
    assert!(r.iter().all(|x| x.1), "{r:?}");
    assert!(r[0].0.contains("no flow"), "{}", r[0].0);
    assert!(r[3].0.contains("size_speed"), "{}", r[3].0);
    assert_eq!(live_hash(&ed.model), before);
}

#[test]
fn gas_refrigerant_vent_condensate_and_flue_systems_are_made_by_the_ai() {
    let mut ed = walls();
    let items = json!([
        {"name": "Gas 1", "kind": "gas"},
        {"name": "Ref 1", "kind": "refrigerant"},
        {"name": "Vent 1", "kind": "sanitary_vent"},
        {"name": "Cond 1", "kind": "condensate"},
        {"name": "Flue 1", "kind": "flue"}
    ]);
    let (mut s, provider) = run(
        &mut ed,
        vec![tool("create_elements", json!({"title": "Systems", "cat": "mep_system", "items": items}))],
    );
    let r = tool_results(&provider);
    assert!(!r[0].1, "{}", r[0].0);
    apply_and_check(&mut s, &mut ed);
    let kinds: Vec<SystemKind> = ed.model.mep_systems().unwrap().iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        [SystemKind::Gas, SystemKind::Refrigerant, SystemKind::SanitaryVent, SystemKind::Condensate, SystemKind::Flue]
    );
}
