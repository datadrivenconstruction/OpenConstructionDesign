// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::ai::headless::{self, drive_turn, plain_view, Request};
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Provider;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use web_time::Duration;

const WAIT: Duration = Duration::from_secs(120);

const STAND: &str = "family Plant Stand
category furniture
param Width length type 300mm
param Wood material type \"Oak\"
extrude Body rect(0, 0, Width, Width) z(0, Width) mat(Wood)
";

fn model() -> Model {
    Model::open(":memory:").unwrap()
}

/// A folder of its own, not yet there, under the system temp folder.
fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ocd_fam_find_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn found(query: &str, category: Option<&str>, host: Option<&str>) -> Vec<String> {
    let rows = rank(known(&model(), None), query, category, host);
    rows.into_iter().map(|k| k.fam.name).collect()
}

fn first(query: &str) -> String {
    found(query, None, None).first().cloned().unwrap_or_default()
}

#[test]
fn a_family_is_found_by_its_name_in_three_languages() {
    for q in ["desk", "a new desk", "письменный стол", "Schreibtisch"] {
        assert_eq!(first(q), "Desk", "{q}: {:?}", found(q, None, None));
    }
    for q in ["WC", "toilet", "унитаз", "Toilette"] {
        assert_eq!(first(q), "WC", "{q}: {:?}", found(q, None, None));
    }
}

/// The reply of `family_find`, as the assistant gets it.
fn asked(query: &str) -> String {
    let ed = Editor::new_in_memory().unwrap();
    let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "plant_words");
    let out = run.call("family_find", &serde_json::json!({ "query": query }));
    assert!(!out.is_error, "{}", out.text);
    out.text.to_lowercase()
}

#[test]
fn the_parts_of_a_plant_are_found_by_plain_words() {
    for (query, part) in [
        ("boiler", "boiler"),
        ("котёл", "boiler"),
        ("Heizkessel", "boiler"),
        ("strainer DN100", "strainer"),
        ("pressure gauge", "gauge"),
        ("манометр", "gauge"),
        ("expansion vessel", "expansion"),
        ("pipe support", "support"),
        ("manifold", "distribution header"),
        ("коллектор", "distribution header"),
        ("Verteiler", "distribution header"),
        ("分集水器", "distribution header"),
        ("header with 5 outlets", "distribution header 5 outlets"),
    ] {
        let got = asked(query);
        assert!(got.contains(part), "{query}: {got}");
    }
}

#[test]
fn the_filters_narrow_and_the_list_is_short() {
    let f = found("", Some("furniture"), None);
    assert!(!f.is_empty() && f.len() <= TOP, "{f:?}");
    assert!(!found("desk", Some("plumbing"), None).contains(&"Desk".to_string()));
    assert!(found("desk", None, Some("floor")).contains(&"Desk".to_string()));
    assert!(!found("desk", None, Some("ceiling")).contains(&"Desk".to_string()));
    for k in rank(known(&model(), None), "", Some("IfcFurniture"), None) {
        assert_eq!(k.fam.ifc.0, "IfcFurniture");
    }
}

#[test]
fn no_match_falls_through() {
    assert!(found("zqxwvk", None, None).is_empty());
    assert!(found("", None, None).is_empty());
    let all = known(&model(), None);
    assert!(type_values(&all, "Zqxwvk", &json!({"Width": 1.0})).unwrap().is_none());
    assert!(exact(&all, "Zqxwvk Width=1800mm").is_none());
    // words beside the name, a value without a unit and an unknown parameter go to the model
    assert!(exact(&all, "a red Desk by the window Width=1800mm").is_none());
    assert!(exact(&all, "Desk Width=1800").is_none());
    assert!(exact(&all, "Desk Wingspan=1800mm").is_none());
    assert!(exact(&all, "Desk").is_none());
}

#[test]
fn a_row_tells_the_parameters_and_where_the_family_is() {
    let all = known(&model(), None);
    let desk = all.iter().find(|k| k.fam.name == "Desk").unwrap();
    let r = row(desk);
    assert_eq!(r["source"], "bundled");
    let params = r["params"].to_string();
    assert!(params.contains("Width 1.4 m"), "{params}");
    assert!(!params.contains("Manufacturer"), "only numbers: {params}");
}

#[test]
fn the_project_and_the_library_folder_are_searched_too() {
    let dir = folder("sources");
    complib::keep_in_user_dir(&dir, STAND).unwrap();
    let mut m = model();
    let of = |m: &Model| {
        rank(known(m, Some(&dir)), "plant stand", None, None).first().map(|k| (k.fam.name.clone(), k.source))
    };
    assert_eq!(of(&m), Some(("Plant Stand".to_string(), Source::User)));
    m.load_family(STAND).unwrap();
    assert_eq!(of(&m), Some(("Plant Stand".to_string(), Source::Project)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unknown_parameter_is_refused_with_the_valid_names() {
    let all = known(&model(), None);
    let e = type_values(&all, "Desk", &json!({"Wingspan": 2.0})).unwrap_err();
    for part in ["values.Wingspan", "valid names", "Width", "Depth", "Height"] {
        assert!(e.contains(part), "{e}");
    }
    let e = type_values(&all, "Desk", &json!({"Width": "2 kg"})).unwrap_err();
    assert!(e.contains("values.Width"), "{e}");
    let ok = type_values(&all, "desk", &json!({"width": "1800mm"})).unwrap().unwrap();
    assert_eq!(ok.family, "Desk");
    assert!(ok.def.is_some());
    assert!(
        matches!(&ok.values[..], [(n, Value::Num(x))] if n == "Width" && (x - 1.8).abs() < 1e-9),
        "{:?}",
        ok.values
    );
}

#[test]
fn the_library_folder_keeps_a_family_once() {
    let dir = folder("keep");
    let path = complib::keep_in_user_dir(&dir, STAND).unwrap();
    assert!(path.exists());
    assert!(complib::keep_in_user_dir(&dir, &STAND.replace("Plant Stand", "plant stand")).is_err());
    assert!(complib::keep_in_user_dir(&dir, "not a family").is_err());
    let (have, bad) = complib::user_families(&dir);
    assert_eq!((have.len(), bad.len()), (1, 0));
    let made = vec!["Plant Stand".to_string(), "Bench A".to_string(), "bench a".to_string()];
    assert_eq!(to_keep(made, Some(&dir)), ["Bench A"]);
    let _ = std::fs::remove_dir_all(&dir);
}

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

fn create(family: &str, values: J) -> Arc<ScriptedProvider> {
    let args = json!({
        "title": "Wide desk", "cat": "comp_type",
        "items": [{"name": "Wide", "family": family, "values": values}],
    });
    ScriptedProvider::new(vec![
        vec![Script::Tool { name: "create_elements".into(), args }],
        vec![Script::Text("done".into())],
    ])
}

fn session(ed: &mut Editor, p: Arc<ScriptedProvider>) -> UiSession {
    let provider: Arc<dyn Provider> = p;
    let cfg = SessionCfg {
        provider,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "fam-find-test".into(),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: true,
    };
    let mut s = UiSession::start(ed, cfg, plain_view(ed)).unwrap();
    assert!(s.wait_idle(ed, WAIT));
    s
}

#[test]
fn numbers_alone_make_a_type_and_one_undo_takes_it_back() {
    let mut ed = editor();
    assert_eq!(ed.model.family_id("Desk").unwrap(), None, "the project starts without it");
    let req = Request {
        prompt: "a desk 1.8 m wide".into(),
        provider: create("Desk", json!({"Width": 1.8})),
        profile: ddc_ai::fake::profile(),
        budget: None,
        apply: true,
        allow_large: false,
        turn_timeout: WAIT,
        max_tokens: None,
        max_time_s: None,
        unlimited: false,
        auto_continue: 0,
        apply_partial: false,
    };
    let r = headless::run(&mut ed, &req);
    assert!(r.failed.is_none() && r.applied.is_some(), "{r:?}");
    let fam = ed.model.family_id("Desk").unwrap().expect("the family came along");
    let ty = ed.model.comp_type_id(fam, "Wide").unwrap().expect("the new type");
    let width = ed.model.comp_type_values(ty).unwrap().into_iter().find(|v| v.0 == "Width");
    assert!(matches!(width, Some((_, Value::Num(x))) if (x - 1.8).abs() < 1e-9));
    ed.undo();
    assert_eq!(ed.model.family_id("Desk").unwrap(), None);
}

#[test]
fn the_tool_refuses_an_unknown_parameter_and_plans_nothing() {
    let mut ed = editor();
    let p = create("Desk", json!({"Wingspan": 1.8}));
    let mut s = session(&mut ed, p.clone());
    let view = plain_view(&ed);
    drive_turn(&mut s, &mut ed, "a desk".into(), view, WAIT, &mut |_| true).unwrap();
    let last = p.requests().pop().expect("a request after the call");
    let said: Vec<String> = last
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|x| match x {
            ddc_ai::Part::ToolResult { content, is_error: true, .. } => Some(content.clone()),
            _ => None,
        })
        .collect();
    assert!(said.iter().any(|t| t.contains("valid names") && t.contains("Width")), "{said:?}");
    assert!(s.plan().is_none_or(|p| p.items.is_empty()));
}

#[test]
fn an_exact_request_needs_no_model() {
    let mut ed = editor();
    let p = ScriptedProvider::new(vec![vec![Script::Text("not asked".into())]]);
    let mut s = session(&mut ed, p.clone());
    let view = plain_view(&ed);
    let text = "Desk Width=1800mm Depth = 700 mm".to_string();
    drive_turn(&mut s, &mut ed, text, view, WAIT, &mut |_| true).unwrap();
    assert!(p.requests().is_empty(), "the model was asked");
    let plan = s.plan().expect("a plan card");
    assert_eq!(plan.items.len(), 1, "{:?}", plan.items);
    // a draft until Apply
    assert_eq!(ed.model.family_id("Desk").unwrap(), None);
}

/// A comp type of the plan as its text form gives it back: the family by name, no text.
fn plan_type(ed: &mut Editor, family: &str) -> Result<(), String> {
    use crate::ai::plan::{compile_one, CompileCx, NewType, PlanOp};
    let op = PlanOp::NewType(NewType {
        slot: 1,
        cat: "comp".into(),
        name: "Long".into(),
        layers: vec![],
        shape: None,
        material: String::new(),
        family: Some(family.into()),
        values: vec![],
        def: None,
    });
    let (mut slots, sets) = (Default::default(), crate::ai::sets::Sets::default());
    let mut cx = CompileCx {
        ed,
        slots: &mut slots,
        sets: &sets,
        gens: &[],
        rules: &[],
        declared: Default::default(),
        skips: vec![],
    };
    compile_one(&mut cx, &op).map(|_| ()).map_err(|e| e.0)
}

#[test]
fn a_family_is_named_in_any_language_and_by_a_phrase() {
    let all = known(&model(), None);
    for q in ["kitchen counter", "Küchenzeile", "キッチンカウンター", "Plan de cuisine", "kitchen unit", "worktop"] {
        match named(&all, q) {
            Named::Is(k) => assert_eq!(k.fam.name, "Kitchen Counter", "{q}"),
            other => panic!("{q}: {other:?}"),
        }
    }
    assert!(matches!(named(&all, "kitchen block"), Named::Near(k) if k.fam.name == "Kitchen Counter"));
    // UQ kitchen: family "fridge" was refused though the lexicon names it Refrigerator
    if all.iter().any(|k| k.fam.name == "Refrigerator") {
        assert!(matches!(named(&all, "fridge"), Named::Is(k) if k.fam.name == "Refrigerator"));
    }
    assert!(matches!(named(&all, "zqxwvk"), Named::Unknown));
    assert!(matches!(named(&all, "  "), Named::Unknown));
}

#[test]
fn a_plan_type_of_a_library_family_needs_no_family_text() {
    for name in ["kitchen counter", "Küchenzeile"] {
        let mut ed = editor();
        assert_eq!(ed.model.family_id("Kitchen Counter").unwrap(), None);
        plan_type(&mut ed, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let fam = ed.model.family_id("Kitchen Counter").unwrap().expect("loaded from the library");
        assert!(ed.model.comp_type_id(fam, "Long").unwrap().is_some(), "{name}: the new type");
    }
}

#[test]
fn a_near_family_name_is_refused_with_the_family_to_use() {
    // the plan card reads this form and says it in the interface language
    let e = plan_type(&mut editor(), "kitchen block").unwrap_err();
    assert_eq!(e, "no family kitchen block; closest in the library: Kitchen Counter");
    let all = known(&model(), None);
    let Named::Near(k) = named(&all, "kitchen block") else { panic!("near") };
    let said = use_instead("kitchen block", k);
    assert!(said.contains("Kitchen Counter") && !said.contains("ux_library."), "{said}");
    let e = plan_type(&mut editor(), "zqxwvk").unwrap_err();
    assert!(e.contains("no family"), "{e}");
}
