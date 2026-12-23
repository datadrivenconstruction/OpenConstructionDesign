// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family the AI writes from a phrase, placed with `load_family` and `place`: a draft in the
//! model first, then one undo step on Apply. Driven through the panel's session on a scripted
//! model, as the person would see it.

use crate::ai::headless::{self, drive_turn, plain_view, Request};
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Provider;
use serde_json::{json, Value as J};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use web_time::Duration;

/// What a phrase like "a shelving unit, width 800 to 1600 as a parameter" becomes.
const SHELVING: &str = "family Shelving
category furniture
param Width length type 1200mm
param Depth length type 400mm
param Height length type 1800mm
param Board length type 25mm
param Wood material type \"Oak\"
type \"1200\" Width=1200mm
type \"1600\" Width=1600mm
extrude SideL rect(0, 0, Board, Depth) z(0, Height) mat(Wood)
extrude SideR rect(Width - Board, 0, Width, Depth) z(0, Height) mat(Wood)
extrude Bottom rect(Board, 0, Width - Board, Depth) z(0, Board) mat(Wood)
extrude Top rect(Board, 0, Width - Board, Depth) z(Height - Board, Height) mat(Wood)
";

const WAIT: Duration = Duration::from_secs(120);

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

fn script(args: J) -> Arc<ScriptedProvider> {
    ScriptedProvider::new(vec![
        vec![Script::Tool {
            name: "load_family".into(),
            args,
        }],
        vec![Script::Text("done".into())],
    ])
}

fn place_args(def: &str, ty: Option<&str>) -> J {
    let mut place = json!({ "at": [4.0, 2.0], "rotation": 90 });
    if let Some(t) = ty {
        place["type"] = json!(t);
    }
    json!({ "title": "Shelving", "why": "asked for", "def": def, "place": place })
}

fn session(ed: &mut Editor, p: Arc<ScriptedProvider>) -> UiSession {
    let provider: Arc<dyn Provider> = p;
    let cfg = SessionCfg {
        provider,
        profile: ddc_ai::fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "fam-place-test".into(),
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

fn turn(s: &mut UiSession, ed: &mut Editor) -> Vec<String> {
    let mut failed = vec![];
    let view = plain_view(ed);
    drive_turn(
        s,
        ed,
        "make a shelving unit family and place it".into(),
        view,
        WAIT,
        &mut |e| {
            if let crate::ai::session::UiEvent::Failed(f) = e {
                failed.push(f.to_string());
            }
            true
        },
    )
    .unwrap();
    failed
}

fn comps(ed: &Editor) -> Vec<i64> {
    ed.model.components(None).unwrap()
}

#[test]
fn family_draft_previews_in_model() {
    let mut ed = editor();
    let mut s = session(&mut ed, script(place_args(SHELVING, Some("1600"))));
    let failed = turn(&mut s, &mut ed);
    assert!(failed.is_empty(), "{failed:?}");
    // the live model is untouched: no family, no instance until Apply
    assert_eq!(ed.model.family_id("Shelving").unwrap(), None);
    assert!(comps(&ed).is_empty());
    let plan = s.plan().expect("a plan card").clone();
    assert_eq!(plan.items.len(), 1, "{:?}", plan.items);
    assert!(matches!(
        plan.items[0].op,
        crate::ai::plan::PlanOp::PlaceFamily(_)
    ));
    let (key, bx) = plan
        .preview
        .boxes
        .iter()
        .find(|(k, _)| k.0 == "comp")
        .expect("the instance is a draft in the model");
    assert_eq!(
        plan.preview.kinds.get(key),
        Some(&ddc_model::RowKind::Created)
    );
    // the 1600 type turned 90 degrees at (4, 2): 0.4 m along x, 1.6 m along y, 1.8 m high
    let size = bx.max - bx.min;
    assert!((size.x - 0.4).abs() < 0.02, "{size:?}");
    assert!((size.y - 1.6).abs() < 0.02, "{size:?}");
    assert!((size.z - 1.8).abs() < 0.02, "{size:?}");
    assert!(
        (bx.min.x - 3.6).abs() < 0.02 && (bx.min.y - 2.0).abs() < 0.02,
        "{bx:?}"
    );
}

#[test]
fn a_family_from_a_phrase_places_in_one_undo_step() {
    let mut ed = editor();
    let req = Request {
        prompt: "make a shelving unit family and place it".into(),
        provider: script(place_args(SHELVING, None)),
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
    let fam = ed
        .model
        .family_id("Shelving")
        .unwrap()
        .expect("the family is loaded");
    let def = ed.model.family_def(fam).unwrap();
    let f = ddc_geom::component::Family::parse(&def).unwrap();
    let params: Vec<&str> = f.params.iter().map(|p| p.name.as_str()).collect();
    for p in ["Width", "Depth", "Height", "Wood"] {
        assert!(params.contains(&p), "{params:?}");
    }
    let placed = comps(&ed);
    assert_eq!(placed.len(), 1);
    let types = ed.model.comp_types(fam).unwrap();
    assert_eq!(types.len(), 2);
    // one undo takes back the instance and the family together
    ed.undo();
    assert!(comps(&ed).is_empty());
    assert_eq!(ed.model.family_id("Shelving").unwrap(), None);
}

/// Runs the calls in one turn; every tool result as (text, is_error, pictures).
fn results(s: &mut UiSession, ed: &mut Editor, p: &ScriptedProvider) -> Vec<(String, bool, usize)> {
    let failed = turn(s, ed);
    assert!(failed.is_empty(), "{failed:?}");
    let last = p.requests().pop().expect("a request after the calls");
    last.messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|x| match x {
            ddc_ai::Part::ToolResult {
                content,
                images,
                is_error,
                ..
            } => Some((content.clone(), *is_error, images.len())),
            _ => None,
        })
        .collect()
}

fn calls(list: Vec<(&str, J)>) -> Arc<ScriptedProvider> {
    let mut v: Vec<Vec<Script>> = list
        .into_iter()
        .map(|(n, args)| {
            vec![Script::Tool {
                name: n.into(),
                args,
            }]
        })
        .collect();
    v.push(vec![Script::Text("done".into())]);
    ScriptedProvider::new(v)
}

/// The one refusal of a text, with nothing planned and nothing placed.
fn refusal(ed: &mut Editor, def: &str) -> String {
    let p = calls(vec![("load_family", place_args(def, None))]);
    let mut s = session(ed, p.clone());
    let r = results(&mut s, ed, &p);
    assert_eq!(r.len(), 1, "{r:?}");
    assert!(r[0].1, "not refused: {}", r[0].0);
    assert!(
        s.plan().is_none_or(|p| p.items.is_empty()),
        "nothing is planned"
    );
    assert!(comps(ed).is_empty());
    r[0].0.clone()
}

#[test]
fn a_body_without_a_material_is_refused_with_its_name_and_reason() {
    let grey = SHELVING.replace(
        "z(Height - Board, Height) mat(Wood)",
        "z(Height - Board, Height)",
    );
    let said = refusal(&mut editor(), &grey);
    assert!(
        said.contains("bodies without a material look: Top (no material);"),
        "{said}"
    );
    assert!(said.contains("list_materials"), "{said}");
}

#[test]
fn a_project_material_without_a_look_is_refused_in_every_category() {
    let mut ed = editor();
    // a material the project has, whose name names no class and whose row has no colour
    let mut row = ed.model.material("Zorblax").unwrap().spec;
    (row.name, row.color) = ("Zorblax".into(), None);
    ed.model.add_material(&row).unwrap();
    assert!(crate::ai::materials::names(&ed.model)
        .iter()
        .any(|n| n == "Zorblax"));
    assert!(ed.model.material_look("Zorblax").unwrap().is_none());
    for cat in [
        "furniture",
        "generic",
        "casework",
        "plumbing",
        "lighting",
        "equipment",
        "air_terminal",
        "electrical",
    ] {
        let def = SHELVING
            .replace("Oak", "Zorblax")
            .replace("category furniture", &format!("category {cat}"));
        let said = refusal(&mut ed, &def);
        for part in ["SideL", "SideR", "Bottom", "Top"] {
            assert!(
                said.contains(&format!("{part} (material Zorblax has no look)")),
                "{cat}: {said}"
            );
        }
    }
}

#[test]
fn a_body_seen_only_in_fine_detail_needs_a_look_too() {
    let def =
        format!("{SHELVING}extrude Knob rect(0, 0, Board, Board) z(0, Board) show(fine, 3d)\n");
    let said = refusal(&mut editor(), &def);
    assert!(said.contains("Knob (no material)"), "{said}");
}

#[test]
fn a_taken_name_gets_a_hint_that_works_with_this_tool() {
    let mut ed = editor();
    ed.model.load_family(SHELVING).unwrap();
    ed.reload().unwrap();
    let said = refusal(&mut ed, SHELVING);
    assert!(!said.contains("base_family"), "{said}");
    assert!(
        said.contains("give the family line of def another name"),
        "{said}"
    );
    // both ways the hint names lead to a planned instance
    let renamed = SHELVING.replace("family Shelving", "family Shelving2");
    let fam = ed.model.family_id("Shelving").unwrap().unwrap();
    let ty = ed.model.comp_types(fam).unwrap()[0].0;
    let there = json!({"title": "One more", "cat": "comp",
        "items": [{"type": format!("comp_type:{ty}"), "at": [9, 9, 0]}]});
    for call in [
        ("load_family", place_args(&renamed, None)),
        ("create_elements", there),
    ] {
        let p = calls(vec![call]);
        let mut s = session(&mut ed, p.clone());
        let r = results(&mut s, &mut ed, &p);
        assert!(!r[0].1, "{}", r[0].0);
        assert_eq!(s.plan().unwrap().items.len(), 1);
    }
}

#[test]
fn a_second_item_does_not_replace_the_family_of_the_first() {
    let mut ed = editor();
    let other = SHELVING.replace("Height length type 1800mm", "Height length type 900mm");
    let p = calls(vec![
        ("load_family", place_args(SHELVING, None)),
        ("load_family", place_args(&other, None)),
    ]);
    let mut s = session(&mut ed, p.clone());
    let r = results(&mut s, &mut ed, &p);
    assert!(!r[0].1 && r[1].1, "{r:?}");
    assert!(
        r[1].0.contains("already in the project or in this plan"),
        "{}",
        r[1].0
    );
    assert_eq!(s.plan().unwrap().items.len(), 1);
}

#[test]
fn a_validated_draft_without_types_is_placed_by_its_id() {
    let plain: String = SHELVING
        .lines()
        .filter(|l| !l.starts_with("type "))
        .map(|l| format!("{l}\n"))
        .collect();
    let mut place = place_args("", None);
    place.as_object_mut().unwrap().remove("def");
    place["draft"] = json!("Shelving");
    let mut ed = editor();
    let mut s = session(
        &mut ed,
        calls(vec![
            ("family_validate", json!({ "text": plain })),
            ("load_family", place),
        ]),
    );
    let failed = turn(&mut s, &mut ed);
    assert!(failed.is_empty(), "{failed:?}");
    let plan = s.plan().expect("a plan card").clone();
    let crate::ai::plan::PlanOp::PlaceFamily(f) = &plan.items[0].op else {
        panic!("{:?}", plan.items)
    };
    assert!(f.def.contains("type \"Default\""), "{}", f.def);
    assert!(plan.items[0].conflict.is_none());
}

#[test]
fn a_wall_family_is_refused_with_the_way_to_place_it() {
    let said = refusal(
        &mut editor(),
        &SHELVING.replace("category furniture", "category furniture\nhost wall"),
    );
    assert!(
        said.contains("without place") && said.contains("wall:<id>"),
        "{said}"
    );
}

#[test]
fn an_unknown_material_comes_with_the_call_that_fixes_it() {
    let said = refusal(&mut editor(), &SHELVING.replace("\"Oak\"", "\"Zzqx\""));
    assert!(
        said.contains("ask the person which look Zzqx") && !said.contains("set_material"),
        "{said}"
    );
    let said =
        refusal(&mut editor(), &SHELVING.replace("\"Oak\"", "\"Chromed\"")).replace('\\', "");
    assert!(
        said.contains("set_material") && said.contains("\"look\":\"steel\""),
        "{said}"
    );
}

/// Every replay compiles the item again, also on a model that got a family of that name
/// meanwhile: the item is a conflict there, and the loaded definition stays as it is.
#[test]
fn compiling_the_item_never_replaces_a_loaded_family() {
    use crate::ai::plan::{compile_one, CompileCx, FamilyPlace, PlanOp};
    let mut ed = editor();
    let mine = SHELVING.replace("Height length type 1800mm", "Height length type 900mm");
    let fam = ed.model.load_family(&mine).unwrap();
    ed.reload().unwrap();
    let before = ed.model.family_def(fam).unwrap();
    let op = PlanOp::PlaceFamily(Box::new(FamilyPlace {
        def: SHELVING.into(),
        name: "Shelving".into(),
        ty: None,
        level: ed.level,
        at: (0.0, 0.0, 0.0),
        rotation: 0.0,
        slot: 1,
    }));
    let (mut slots, sets) = (Default::default(), crate::ai::sets::Sets::default());
    let mut cx = CompileCx {
        ed: &mut ed,
        slots: &mut slots,
        sets: &sets,
        gens: &[],
        rules: &[],
        declared: Default::default(),
        skips: vec![],
    };
    let e = compile_one(&mut cx, &op)
        .map(|_| ())
        .expect_err("the name is taken");
    assert!(
        e.0.contains("is already loaded: use another family name"),
        "{}",
        e.0
    );
    assert_eq!(ed.model.family_def(fam).unwrap(), before);
    assert!(comps(&ed).is_empty());
}

#[test]
fn a_refused_place_leaves_no_slot_behind() {
    let slot = |list: Vec<(&str, J)>| {
        let mut ed = editor();
        let p = calls(list);
        let mut s = session(&mut ed, p.clone());
        let r = results(&mut s, &mut ed, &p);
        let plan = s.plan().unwrap_or_else(|| panic!("{r:?}"));
        match &plan.items[0].op {
            crate::ai::plan::PlanOp::PlaceFamily(f) => (f.slot, r[0].1),
            other => panic!("{other:?}"),
        }
    };
    let good = place_args(SHELVING, None);
    let mut bad = good.clone();
    bad["place"]["at"] = json!([1.0]);
    let (alone, _) = slot(vec![("load_family", good.clone())]);
    let (after, refused) = slot(vec![("load_family", bad), ("load_family", good)]);
    assert!(refused);
    assert_eq!(alone, after);
}

/// Offline part of the photo path: the attached picture is in the request that precedes the
/// (canned) answer, and that answer becomes the same draft. How a model reads a photo is not
/// tested here.
#[test]
fn an_attached_photo_reaches_the_model_and_its_answer_becomes_the_draft() {
    let mut ed = editor();
    let p = calls(vec![
        ("attachments_read", json!({ "id": 1 })),
        ("load_family", place_args(SHELVING, Some("1600"))),
    ]);
    let mut s = session(&mut ed, p.clone());
    let (w, h) = (32u32, 48u32);
    let rgba = [150u8, 110, 70, 255].repeat((w * h) as usize);
    let photo = crate::ai::attach::from_rgba("shelf.png", w, h, rgba, 1).unwrap();
    s.set_attachments(vec![Arc::new(photo)], vec![]);
    let r = results(&mut s, &mut ed, &p);
    assert!(r.iter().all(|x| !x.1), "{r:?}");
    let seen = p.requests()[1]
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .any(|x| matches!(x, ddc_ai::Part::ToolResult { images, .. } if images.len() == 1));
    assert!(
        seen,
        "the request that asks for the family carries the picture"
    );
    let plan = s.plan().expect("a plan card");
    assert!(matches!(
        plan.items[0].op,
        crate::ai::plan::PlanOp::PlaceFamily(_)
    ));
    assert!(plan.preview.boxes.keys().any(|k| k.0 == "comp"));
    assert_eq!(ed.model.family_id("Shelving").unwrap(), None);
}
