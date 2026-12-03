// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `route_mep` with no targets named: supply and extract, flow and return stay apart.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::json;

fn put(ed: &mut Editor, family: &str, ty: &str, at: (f64, f64, f64)) -> i64 {
    let m = &mut ed.model;
    let f = m.load_library_family(family).unwrap();
    let ct = m.comp_type_id(f, ty).unwrap().unwrap();
    let mut s = ddc_model::CompSpec::at(ed.level, ct, at.0, at.1);
    s.at.2 = at.2;
    m.add_component(&s).unwrap()
}

/// `Name: comp/connector ...` of every system, sorted.
fn served(ed: &Editor) -> Vec<(String, Vec<(i64, String)>)> {
    let m = &ed.model;
    m.mep_systems()
        .unwrap()
        .into_iter()
        .map(|s| {
            let mut l: Vec<(i64, String)> = m
                .mep_port_links(Some(s.id))
                .unwrap()
                .into_iter()
                .map(|l| (l.comp, l.connector))
                .collect();
            l.sort();
            (s.name, l)
        })
        .collect()
}

fn sorted(mut l: Vec<(i64, String)>) -> Vec<(i64, String)> {
    l.sort();
    l
}

#[test]
fn a_supply_route_takes_diffusers_and_a_return_route_takes_grilles() {
    let mut ed = walls();
    let ahu = put(&mut ed, "Air Handling Unit", "2000x1000", (2.0, 1.0, 0.0));
    let d: Vec<i64> = [5.0, 8.0]
        .iter()
        .map(|x| put(&mut ed, "Supply Diffuser", "300x300", (*x, 1.0, 2.4)))
        .collect();
    let g: Vec<i64> = [5.0, 8.0]
        .iter()
        .map(|x| put(&mut ed, "Exhaust Grille", "200x200", (*x, 4.5, 2.4)))
        .collect();
    let (mut s, provider) = run(
        &mut ed,
        vec![
            tool("route_mep", json!({"title": "Supply", "kind": "supply_air", "from": {"port": format!("comp:{ahu}/Supply")}})),
            tool("route_mep", json!({"title": "Return", "kind": "return_air", "from": {"port": format!("comp:{ahu}/Return")}})),
        ],
    );
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    apply_and_check(&mut s, &mut ed);
    let air = |at: &[i64]| at.iter().map(|c| (*c, "Air".to_string())).collect::<Vec<_>>();
    let mut supply = air(&d);
    supply.push((ahu, "Supply".into()));
    let mut ret = air(&g);
    ret.push((ahu, "Return".into()));
    assert_eq!(
        served(&ed),
        vec![("Supply air".to_string(), sorted(supply)), ("Return air".to_string(), sorted(ret))]
    );
}

#[test]
fn chilled_water_flow_and_return_become_two_networks() {
    let mut ed = walls();
    let chiller = put(&mut ed, "Chiller", "Chiller 500 kW", (4.0, -12.0, 0.0));
    let units: Vec<i64> = [0.0, 8.0]
        .iter()
        .map(|x| put(&mut ed, "CRAH Unit", "CRAH 100 kW", (*x, -22.0, 0.0)))
        .collect();
    let (mut s, provider) = run(
        &mut ed,
        vec![
            tool("route_mep", json!({"title": "Flow", "kind": "chilled_water", "from": {"port": format!("comp:{chiller}/CHWS")}})),
            tool("route_mep", json!({"title": "Return", "kind": "chilled_water", "from": {"port": format!("comp:{chiller}/CHWR")}})),
        ],
    );
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    apply_and_check(&mut s, &mut ed);
    let of = |name: &str| {
        let mut l: Vec<(i64, String)> = units.iter().map(|c| (*c, name.to_string())).collect();
        l.push((chiller, name.to_string()));
        sorted(l)
    };
    assert_eq!(
        served(&ed),
        vec![
            ("Chilled water".to_string(), of("CHWS")),
            ("Chilled water return".to_string(), of("CHWR")),
        ]
    );
}

#[test]
fn a_route_that_cannot_tell_flow_from_return_is_refused() {
    let mut ed = walls();
    let c = put(&mut ed, "CRAH Unit", "CRAH 100 kW", (4.0, -6.0, 0.0));
    let before = live_hash(&ed.model);
    let (s, provider) = run(
        &mut ed,
        vec![
            tool("route_mep", json!({"title": "Riser", "kind": "chilled_water", "from": {"riser": [1.0, -2.0]}})),
            tool(
                "route_mep",
                json!({"title": "Both", "kind": "chilled_water", "from": {"riser": [1.0, -2.0]},
                       "to": [format!("comp:{c}/CHWS"), format!("comp:{c}/CHWR")]}),
            ),
            tool(
                "route_mep",
                json!({"title": "Flow", "kind": "chilled_water", "from": {"riser": [1.0, -2.0]},
                       "to": [format!("comp:{c}/CHWS")]}),
            ),
        ],
    );
    let r = tool_results(&provider);
    assert!(r[0].1 && r[0].0.contains("a flow pipe and a return pipe"), "{}", r[0].0);
    assert!(r[0].0.contains("CHWS") && r[0].0.contains("CHWR"), "{}", r[0].0);
    assert!(r[1].1 && r[1].0.contains("inlets and outlets"), "{}", r[1].0);
    assert!(!r[2].1, "{}", r[2].0);
    assert_eq!(plan_of(&s).items.len(), 1, "only the flow is planned");
    assert_eq!(live_hash(&ed.model), before);
}

#[test]
fn a_route_from_a_return_pipe_stays_in_the_return_system() {
    let mut ed = walls();
    let chiller = put(&mut ed, "Chiller", "Chiller 500 kW", (4.0, -12.0, 0.0));
    let a = put(&mut ed, "CRAH Unit", "CRAH 100 kW", (0.0, -22.0, 0.0));
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "route_mep",
            json!({"title": "Return", "kind": "chilled_water", "from": {"port": format!("comp:{chiller}/CHWR")}}),
        )],
    );
    let r = tool_results(&provider);
    assert!(r.iter().all(|r| !r.1), "{r:?}");
    apply_and_check(&mut s, &mut ed);
    let b = put(&mut ed, "CRAH Unit", "CRAH 100 kW", (8.0, -22.0, 0.0));
    let m = &ed.model;
    let long = |id: &i64| -> f64 {
        m.mep_run(*id).unwrap().points.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum()
    };
    let main = m
        .mep_runs(None)
        .unwrap()
        .into_iter()
        .max_by(|x, y| long(x).total_cmp(&long(y)))
        .unwrap();
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "route_mep",
            json!({"title": "More", "kind": "chilled_water", "from": {"run": format!("mep:{main}")},
                   "to": [format!("comp:{b}/CHWR")]}),
        )],
    );
    let r = tool_results(&provider);
    assert!(r.iter().all(|r| !r.1), "{r:?}");
    apply_and_check(&mut s, &mut ed);
    let mut all: Vec<(i64, String)> = [a, b, chiller].iter().map(|c| (*c, "CHWR".to_string())).collect();
    all.sort();
    assert_eq!(served(&ed), vec![("Chilled water return".to_string(), all)]);
}

#[test]
fn risers_for_flow_and_return_with_no_system_named_become_two_systems() {
    let mut ed = walls();
    let c = put(&mut ed, "CRAH Unit", "CRAH 100 kW", (4.0, -6.0, 0.0));
    let one = |title: &str, port: &str, x: f64| {
        tool(
            "route_mep",
            json!({"title": title, "kind": "chilled_water", "from": {"riser": [x, -2.0]},
                   "to": [format!("comp:{c}/{port}")]}),
        )
    };
    let (mut s, provider) = run(&mut ed, vec![one("Flow", "CHWS", 1.0), one("Return", "CHWR", 2.0)]);
    let r = tool_results(&provider);
    assert!(r.iter().all(|r| !r.1), "{r:?}");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(
        served(&ed),
        vec![
            ("Chilled water".to_string(), vec![(c, "CHWS".to_string())]),
            ("Chilled water return".to_string(), vec![(c, "CHWR".to_string())]),
        ]
    );
}
