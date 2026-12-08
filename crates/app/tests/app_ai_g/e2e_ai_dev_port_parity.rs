// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A device's connection point connected or disconnected: the connect and disconnect tools and
//! the assistant's `elem_set` of the device's `ports` store the same network, each as one undo
//! step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_app::shell::EditorApp;
use ddc_app::wall_tool::{Event, Mode};
use ddc_geom::v2;
use ddc_model::{CompSpec, DeviceSpec, MepDomain, MepSection, MepShape, RunSpec, SystemKind, TypeScope};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

fn click(a: &mut EditorApp, x: f64, y: f64) {
    a.ed.handle(Event::Move(v2(x, y)));
    a.ed.handle(Event::Click(v2(x, y)));
}

/// A supply air duct along y = 0 above a diffuser at (3, 2); `linked`: the diffuser was placed
/// on the duct's system and is connected. (app, diffuser, system)
fn fixture(linked: bool) -> (EditorApp, i64, i64) {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.ed.set_mode(Mode::Select);
    let level = a.ed.level;
    let duct = RunSpec::new(
        0,
        level,
        MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.4 }),
        vec![(0.0, 0.0, 2.9), (8.0, 0.0, 2.9)],
    );
    a.ed.model.mep_draw("SA", SystemKind::SupplyAir, &duct).unwrap();
    let sa = a.ed.model.mep_systems().unwrap()[0].id;
    let mut place = CompSpec::at(level, 0, 3.0, 2.0);
    place.at.2 = 2.7;
    let spec = DeviceSpec { family: "Supply Diffuser".into(), ty: "600x600".into(), place, system: linked.then_some(sa), flow: None };
    let comp = a.ed.model.mep_place(&spec).unwrap().comp;
    a.ed.reload().unwrap();
    (a, comp, sa)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL).into_iter().filter(|t| t.0.starts_with("mep")).map(|t| (t.0, t.1)).collect()
}

fn ports(ed: &Editor, comp: i64) -> String {
    api::own_value(&ed.model, "comp", comp, "ports").and_then(|r| r.value).expect("comp.ports is listed")
}

fn port_xy(ed: &Editor, comp: i64) -> (f64, f64) {
    let p = ed.model.component_ports(Some(comp)).unwrap();
    assert_eq!(p.len(), 1, "a diffuser has one connection point");
    (p[0].at.0, p[0].at.1)
}

/// The tool `cmd` clicked on the connection point on copy A (one undo step, undone exactly), the
/// assistant on copy B; the stored networks are the same and both read back `read`.
fn same(cmd: &str, linked: bool, value: &str, read: impl Fn(i64) -> String) {
    let (mut a, comp, sa) = fixture(linked);
    let start = stored(&a.ed);
    let n = a.ed.undo_len();
    let (x, y) = port_xy(&a.ed, comp);
    assert!(a.run(cmd), "{cmd} runs");
    click(&mut a, x, y);
    a.ed.set_mode(Mode::Select);
    assert_eq!(a.ed.undo_len(), n + 1, "{cmd}: one undo step: {:?}", a.ed.status);
    let done = stored(&a.ed);
    assert_ne!(done, start, "{cmd}: the tool changed nothing: {:?}", a.ed.status);
    assert_eq!(ports(&a.ed, comp), read(sa), "{cmd}: the point reads back");
    a.ed.undo();
    assert_eq!(stored(&a.ed), start, "{cmd}: undo takes it back");

    let (mut b, comp, _) = fixture(linked);
    let (mut s, provider) = run(
        &mut b.ed,
        vec![tool("elem_set", json!({"title": "Port", "ref": format!("comp:{comp}"), "name": "ports", "value": value}))],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{cmd}: {}", results[0].0);
    apply_and_check(&mut s, &mut b.ed);
    assert_eq!(stored(&b.ed), done, "{cmd}: the assistant stores what the tool stores");
    assert_eq!(ports(&b.ed, comp), read(sa));
}

#[test]
fn a_device_connected_by_the_tool_and_by_the_assistant_is_the_same() {
    same("mep.connect", false, r#"[{"port": "Air", "system": "nearest"}]"#, |sa| format!(r#"[{{"port":"Air","system":{sa}}}]"#));
}

#[test]
fn a_device_disconnected_by_the_tool_and_by_the_assistant_is_the_same() {
    same("mep.disconnect", true, r#"[{"port": "Air", "system": "open"}]"#, |_| r#"[{"port":"Air","system":null}]"#.into());
}

#[test]
fn a_system_named_by_the_assistant_is_the_connection_the_model_makes() {
    let (mut a, comp, sa) = fixture(false);
    a.ed.model.mep_attach(comp, "Air", Some(sa)).unwrap();
    let want = stored(&a.ed);

    let (mut b, comp, sa) = fixture(false);
    let value = json!([{"port": "Air", "system": sa}]).to_string();
    api::set(&mut b.ed.model, "comp", comp, "ports", &value, &TypeScope::Auto).unwrap();
    assert_eq!(stored(&b.ed), want, "the id connects as the model call with that system");
}

#[test]
fn port_values_read_back_and_a_wrong_one_changes_nothing() {
    let (mut a, comp, sa) = fixture(false);
    let set = |ed: &mut Editor, v: &str| api::set(&mut ed.model, "comp", comp, "ports", v, &TypeScope::Auto);
    assert_eq!(ports(&a.ed, comp), r#"[{"port":"Air","system":null}]"#);
    let cw = a.ed.model.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let (start, ops) = (stored(&a.ed), journal_len(&a.ed.model));
    set(&mut a.ed, r#"[{"port": "Air", "system": "open"}]"#).unwrap();
    set(&mut a.ed, "[]").unwrap();
    assert_eq!(journal_len(&a.ed.model), ops, "open on an open point and an empty list write nothing");
    let bad = [
        json!([{"port": "Water", "system": sa}]).to_string(),
        json!([{"port": "Air", "system": cw}]).to_string(),
        json!([{"port": "Air", "system": 9999}]).to_string(),
        json!([{"port": "Air", "system": "nearest"}, {"port": "Air", "system": "open"}]).to_string(),
        json!([{"system": sa}]).to_string(),
        json!({"port": "Air"}).to_string(),
        "".into(),
    ];
    let ops = journal_len(&a.ed.model);
    for v in &bad {
        assert!(set(&mut a.ed, v).is_err(), "{v} is refused");
        assert_eq!(stored(&a.ed), start, "{v} changed the model");
        assert_eq!(journal_len(&a.ed.model), ops, "{v} wrote the journal");
    }
    set(&mut a.ed, &json!([{"port": "Air", "system": sa}]).to_string()).unwrap();
    assert_eq!(ports(&a.ed, comp), format!(r#"[{{"port":"Air","system":{sa}}}]"#));
    let ops = journal_len(&a.ed.model);
    set(&mut a.ed, &json!([{"port": "Air", "system": format!("system {sa}")}]).to_string()).unwrap();
    set(&mut a.ed, r#"[{"port": "Air", "system": "nearest"}]"#).unwrap();
    assert_eq!(journal_len(&a.ed.model), ops, "the same connection writes nothing");
    assert!(set(&mut a.ed, &json!([{"port": "Air", "system": cw}]).to_string()).is_err(), "a connected point is opened first");
}
