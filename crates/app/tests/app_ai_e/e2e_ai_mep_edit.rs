// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! MEP fittings and circuit edits through the assistant write what the windows write:
//! `insert_mep_fitting` equals "Insert fitting", `edit_circuit` equals the circuits window Apply.

use crate::e2e_ai_common::*;
use crate::e2e_ai_registry::{circuit, duct, rooms_with_fixtures};
use ddc_app::circuit_edit::draft_in;
use ddc_app::editor::{Editor, OpFn};
use ddc_app::fitting_insert::{self, win_for, Kind};
use ddc_geom::mep::FittingKind;
use serde_json::{json, Value as J};
use std::sync::Arc;

fn runs(ed: &Editor) -> Vec<String> {
    let ids = ed.model.mep_runs(None).unwrap();
    ids.iter().map(|r| format!("{r} {:?}", ed.model.mep_run(*r).unwrap())).collect()
}

fn by_tool(ed: &mut Editor, name: &str, args: J) {
    let (mut s, provider) = run(ed, vec![tool(name, args)]);
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    apply_and_check(&mut s, ed);
}

#[test]
fn a_transition_by_the_tool_equals_the_window() {
    let (mut ai, mut ui) = (walls(), walls());
    let (r, r2) = (duct(&mut ai), duct(&mut ui));
    assert_eq!(r, r2);
    by_tool(&mut ai, "insert_mep_fitting", json!({"title": "Reducer", "run": format!("mep:{r}"),
        "kind": "transition", "at": 5.0, "width": 0.25}));
    let mut w = win_for(&ui, r).unwrap();
    (w.at, w.w) = (5.0, 0.25);
    fitting_insert::apply(&mut ui, &w).unwrap();
    assert_eq!(runs(&ai).len(), 2);
    assert_eq!(runs(&ai), runs(&ui));
    let n = |e: &Editor| e.model.mep_network(None).unwrap().count(FittingKind::Transition);
    assert_eq!((n(&ai), n(&ui)), (1, 1));
}

#[test]
fn a_cap_by_the_tool_equals_the_window_and_undoes() {
    let (mut ai, mut ui) = (walls(), walls());
    let (r, _) = (duct(&mut ai), duct(&mut ui));
    by_tool(&mut ai, "insert_mep_fitting", json!({"title": "Cap", "run": format!("mep:{r}"),
        "kind": "cap", "end": "start"}));
    let mut w = win_for(&ui, r).unwrap();
    (w.kind, w.end) = (Kind::Cap, 0);
    fitting_insert::apply(&mut ui, &w).unwrap();
    assert_eq!(ai.model.mep_run(r).unwrap().caps, (true, false));
    assert_eq!(runs(&ai), runs(&ui));
    ai.undo();
    assert_eq!(ai.model.mep_run(r).unwrap().caps, (false, false));
}

#[test]
fn a_fitting_the_network_refuses_changes_nothing() {
    let mut ed = walls();
    let r = duct(&mut ed);
    let before = runs(&ed);
    let (_, provider) = run(
        &mut ed,
        vec![
            tool("insert_mep_fitting", json!({"title": "At the end", "run": format!("mep:{r}"),
                "kind": "transition", "at": 8.0, "width": 0.25})),
            tool("insert_mep_fitting", json!({"title": "No size", "run": format!("mep:{r}"), "kind": "transition", "at": 4.0})),
            tool("insert_mep_fitting", json!({"title": "No run", "run": "mep:999", "kind": "cap"})),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(results.iter().all(|r| r.1), "{results:?}");
    assert_eq!(runs(&ed), before);
}

#[test]
fn a_circuit_edit_by_the_tool_equals_the_window_apply() {
    let ((mut ai, panel), (mut ui, _)) = (rooms_with_fixtures(), rooms_with_fixtures());
    let id = circuit(&mut ai, panel);
    assert_eq!(circuit(&mut ui, panel), id);
    by_tool(&mut ai, "edit_circuit", json!({"title": "Workshop", "panel": format!("comp:{panel}"), "number": 1,
        "poles": 3, "load_type": "workshop", "breaker_a": 20.0, "ambient_c": 35.0, "grouped": 2,
        "loads": [{"device": 1, "load_w": 450.0}]}));
    // the window: the same field edits on its draft, then Apply
    let mut d = draft_in(&ui.model, id).unwrap();
    d.set_poles(3);
    d.set_load_type("workshop");
    (d.spec.breaker, d.spec.ambient_c, d.spec.grouped) = (20.0, 35.0, 2);
    d.loads[1] = 450.0;
    let spec = d.to_spec();
    ui.run_op(OpFn(Arc::new(move |m| m.update_circuit(id, &spec)))).unwrap();
    let (a, u) = (ai.model.circuits(None).unwrap(), ui.model.circuits(None).unwrap());
    assert_eq!(a, u);
    let s = &a[0].spec;
    assert_eq!((s.poles, s.voltage, s.load_type.as_str(), s.cos_phi), (3, 400.0, "workshop", 0.60));
    assert_eq!(s.devices[1].load, Some(450.0));
}

#[test]
fn a_circuit_edit_the_window_would_block_is_an_error() {
    let (mut ed, panel) = rooms_with_fixtures();
    circuit(&mut ed, panel);
    let before = ed.model.circuits(None).unwrap();
    let p = format!("comp:{panel}");
    let (_, provider) = run(
        &mut ed,
        vec![
            tool("edit_circuit", json!({"title": "Cos", "panel": p, "number": 1, "cos_phi": 1.2})),
            tool("edit_circuit", json!({"title": "Type", "panel": p, "number": 1, "load_type": "nothing"})),
            tool("edit_circuit", json!({"title": "None", "panel": p, "number": 7, "poles": 3})),
            tool("edit_circuit", json!({"title": "Same", "panel": p, "number": 1, "poles": 1})),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 4, "{results:?}");
    assert!(results.iter().all(|r| r.1), "{results:?}");
    assert_eq!(ed.model.circuits(None).unwrap(), before);
}
