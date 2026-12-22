// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `deliver_project`: one call drafts the building and its drawing set on the scratch copy and
//! names the files; one Apply writes the model and the sheets in one undo step, and the run that
//! follows writes the PDF and the IFC next to each other.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::deliver::{Kind, Outputs, Run, State, Target};
use ddc_app::editor::Editor;
use ddc_io::ifc::IfcSchema;
use e2e_ai_common::*;
use e2e_common::count;
use serde_json::json;
use std::time::{Duration, Instant};

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

/// `calls` in a chat as people have it: the generator tools are off.
fn run_off(ed: &mut Editor, calls: Vec<ddc_ai::fake::Script>) -> (ddc_app::ai::session::UiSession, std::sync::Arc<ddc_ai::fake::ScriptedProvider>) {
    let _off = ddc_ai::toolset::generator_tools_scope(false);
    let provider = ddc_ai::fake::ScriptedProvider::new(script(calls));
    let view = view_of(ed);
    let mut s = ddc_app::ai::session::UiSession::start(ed, cfg(provider.clone()), view).unwrap();
    assert!(s.wait_idle(ed, WAIT), "the session did not open");
    turn(&mut s, ed, "go", ddc_ai::Mode::Propose);
    (s, provider)
}

fn scene() -> serde_json::Value {
    let ring = json!([[0, 0], [8, 0], [8, 6], [0, 6]]);
    json!({
        "title": "Building",
        "levels": [{"name": "L0", "elevation": 0.0, "height": 3.0}],
        "rooms": [{"level": "L0", "name": "Room", "use": "living", "polygon": ring,
                   "doors": [{"edge": 0}], "windows": [{"edge": 2}]}],
        "slabs": [{"level": "L0", "polygon": ring}]
    })
}

/// Steps `run` to its end; every file is written.
fn write_all(run: &mut Run, ed: &Editor) {
    let end = Instant::now() + Duration::from_secs(240);
    while !run.step(ed) {
        assert!(Instant::now() < end, "the run did not end: {:?}", run.rows());
        std::thread::sleep(Duration::from_millis(2));
    }
    for row in run.rows() {
        assert!(matches!(row.state, State::Done { .. }), "{row:?}");
    }
}

/// The files belong to the project, whatever built it: with the generator tools off a described
/// building goes on with its drawing set, and that call names the files of the same card.
#[test]
fn a_described_building_is_delivered_as_files_without_the_generator() {
    let mut ed = editor();
    let set = json!({"title": "Drawings", "language": "en", "outputs": ["pdf", "ifc"], "ifc_schema": "IFC4"});
    let (mut s, p) = run_off(&mut ed, vec![tool("author_scene", scene()), tool("create_drawing_set", set)]);
    let results = tool_results(&p);
    assert!(results.len() == 2 && results.iter().all(|r| !r.1), "{results:?}");
    let reply = parsed(&results[1].0);
    assert_eq!((&reply["outputs"], &reply["ifc_schema"]), (&json!(["pdf", "ifc"]), &json!("IFC4")), "{reply}");
    let want = Outputs { pdf: true, ifc: true, schema: IfcSchema::Ifc4 };
    assert_eq!(plan_of(&s).deliver, Some(want), "the card carries the files");
    assert!(ed.model.sheets().unwrap().is_empty(), "nothing reaches the model before Apply");
    apply_and_check(&mut s, &mut ed);

    let dir = std::env::temp_dir().join(format!("ddc-e2e-outputs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let target = Target { dir: dir.clone(), stem: "Building".into() };
    let mut run = Run::start(want, target, ddc_app::deliver::sheets_to_print(&ed), false);
    write_all(&mut run, &ed);
    assert!(std::fs::read(dir.join("Building.pdf")).unwrap().starts_with(b"%PDF"));
    let ifc = std::fs::read_to_string(run.file_of(Kind::Ifc).unwrap()).unwrap();
    assert!(ifc.contains("'IFC4'") && ifc.contains("IFCWALL"), "the walls in an IFC4 file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A set drawn again without `outputs` keeps the files of the card, an empty list drops them, and
/// a set that has nothing to apply says that no files follow.
#[test]
fn outputs_of_a_drawing_set_stay_until_said_otherwise() {
    let set = |outputs: serde_json::Value| {
        let mut a = json!({"title": "Drawings", "language": "en"});
        if !outputs.is_null() {
            a["outputs"] = outputs;
        }
        tool("create_drawing_set", a)
    };
    for (second, want) in [(json!(null), Some("pdf")), (json!([]), None)] {
        let mut ed = editor();
        let mut again = json!({"title": "Drawings", "language": "en", "elevations": false});
        if !second.is_null() {
            again["outputs"] = second.clone();
        }
        let calls = vec![tool("author_scene", scene()), set(json!(["pdf"])), tool("create_drawing_set", again)];
        let (s, p) = run_off(&mut ed, calls);
        let results = tool_results(&p);
        assert!(results.iter().all(|r| !r.1), "{results:?}");
        let names = plan_of(&s).deliver.map(|o| o.names().join(" "));
        assert_eq!(names.as_deref(), want, "after outputs {second}");
    }
    let mut ed = editor();
    let (mut s, _) = run_off(&mut ed, vec![tool("author_scene", scene()), set(json!(null))]);
    apply_and_check(&mut s, &mut ed);
    let (s, p) = run_off(&mut ed, vec![set(json!(["pdf"]))]);
    let reply = parsed(&tool_results(&p)[0].0);
    assert_eq!(reply["unchanged"], json!(true), "{reply}");
    assert!(reply["outputs_skipped"].is_string() && reply["outputs"].is_null(), "{reply}");
    assert!(s.plan().is_none_or(|p| p.deliver.is_none()), "no card, no files");
}

fn spec() -> serde_json::Value {
    json!({"typology": "office", "floors": 3, "lang": "en"})
}

#[test]
fn one_call_drafts_the_building_and_its_sheets_then_writes_the_files() {
    let mut ed = editor();
    let call = tool(
        "deliver_project",
        json!({
            "why": "a small office with drawings and IFC",
            "spec": spec(),
            "drawings": {"language": "en"},
            "outputs": ["pdf", "ifc"],
            "ifc_schema": "IFC4"
        }),
    );
    let (mut s, p) = run(&mut ed, vec![call]);
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    let reply = parsed(&results[0].0);
    assert_eq!(reply["outputs"], json!(["pdf", "ifc"]));
    assert_eq!(reply["ifc_schema"], "IFC4");
    assert!(reply["project"].is_object() && reply["drawings"].is_object(), "{reply}");
    let plan = plan_of(&s);
    let want = Outputs {
        pdf: true,
        ifc: true,
        schema: IfcSchema::Ifc4,
    };
    assert_eq!(plan.deliver, Some(want), "the card carries the files");
    assert_eq!(plan.items.len(), 2, "the project and its drawing set");
    assert_eq!(count(&ed.model, "wall"), 0, "nothing reaches the model before Apply");
    assert!(ed.model.sheets().unwrap().is_empty());

    apply_and_check(&mut s, &mut ed);
    assert!(count(&ed.model, "wall") > 0);
    let sheets = ed.model.drawing_set_sheets().unwrap();
    assert!(sheets.len() >= 5, "{} sheets", sheets.len());
    assert_eq!(
        ddc_app::deliver::sheets_to_print(&ed),
        sheets.iter().map(|s| s.0).collect::<Vec<_>>(),
        "the run prints the drawing set"
    );

    let dir = std::env::temp_dir().join(format!("ddc-e2e-deliver-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let target = Target {
        dir: dir.clone(),
        stem: "Office".into(),
    };
    let mut run = Run::start(want, target, ddc_app::deliver::sheets_to_print(&ed), false);
    let end = Instant::now() + Duration::from_secs(240);
    while !run.step(&ed) {
        assert!(Instant::now() < end, "the run did not end: {:?}", run.rows());
        std::thread::sleep(Duration::from_millis(2));
    }
    for row in run.rows() {
        assert!(matches!(row.state, State::Done { .. }), "{row:?}");
    }
    let pdf = run.file_of(Kind::Print).unwrap();
    assert_eq!(pdf, dir.join("Office.pdf"));
    assert!(std::fs::read(pdf).unwrap().starts_with(b"%PDF"));
    let ifc = std::fs::read_to_string(run.file_of(Kind::Ifc).unwrap()).unwrap();
    let header = ifc.lines().find(|l| l.starts_with("FILE_SCHEMA")).unwrap_or_default();
    assert!(header.contains("'IFC4'"), "IFC4 header: {header}");
    assert!(ifc.contains("IFCWALL"), "walls in the IFC");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn drawings_default_on_and_files_only_without_outputs() {
    let mut ed = editor();
    let call = tool(
        "deliver_project",
        json!({"why": "drawings only", "spec": spec(), "outputs": []}),
    );
    let (s, p) = run(&mut ed, vec![call]);
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    let plan = plan_of(&s);
    assert_eq!(plan.items.len(), 2, "the drawing set is on by default");
    assert_eq!(plan.deliver, None, "no files: a plain card");
}

#[test]
fn contradictions_are_refused_and_leave_no_draft() {
    let mut ed = editor();
    for (args, needle) in [
        (
            json!({"why": "x", "spec": spec(), "drawings": false, "outputs": ["pdf"]}),
            "drawing set",
        ),
        (
            json!({"why": "x", "spec": spec(), "outputs": ["dwg"]}),
            // the catalog refuses it before the tool runs
            "pdf, ifc",
        ),
    ] {
        let (s, p) = run(&mut ed, vec![tool("deliver_project", args)]);
        let results = tool_results(&p);
        assert!(results[0].1, "refused: {results:?}");
        assert!(results[0].0.contains(needle), "{}", results[0].0);
        // a refused call leaves no plan at all, or an empty one
        let draft = s.plan().is_some_and(|p| !p.items.is_empty() || p.deliver.is_some());
        assert!(!draft, "no draft");
    }
}
