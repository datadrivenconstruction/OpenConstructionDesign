// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A reading of a plan with its hands, areas and curved railing, and the model compared with the
//! picture it came from: nothing to say for the same house, exactly the faults for a changed one.
use super::*;
use crate::ai::render_req::PlanReq;
use ddc_io::plan_image::synth::{SynthOpening, SynthPlan, SynthWall, WallStyle};
use serde_json::{json, Value as J};

/// Two rooms of an 8 x 4 m box, a door between them and one from outside, one window.
fn house() -> J {
    json!({
        "walls": [[0, 0, 8, 0, 0.2], [8, 0, 8, 4, 0.2], [8, 4, 0, 4, 0.2], [0, 4, 0, 0, 0.2], [4, 0, 4, 4, 0.12]],
        "doors": [[4, 2, 0.9, "north", "Study", 0.9], [2, 0, 1.0, "west", "Hall", 0.9]],
        "windows": [[6, 0, 1.5]],
        "rooms": [["Hall", 2, 2], ["Study", 6, 2]],
    })
}

fn with_picture(ed: &Editor, name: &str, png: Vec<u8>) -> PureRun {
    let mut r = PureRun::of_editor(ed, "plan");
    let file = crate::ai::attach::from_bytes(name, png, 1).unwrap();
    r.core_mut().attachments = vec![std::sync::Arc::new(file)];
    r
}

fn call(r: &mut PureRun, tool: &str, args: J) -> J {
    let o = r.call(tool, &args);
    assert!(!o.is_error, "{tool}: {}", o.text);
    serde_json::from_str(&o.text).unwrap_or_else(|_| panic!("{}", o.text))
}

fn blank() -> Vec<u8> {
    ddc_io::plan_image::Gray::new(40, 30).to_png().unwrap()
}

/// The pictures the draft lays when it is applied.
fn drafted_pictures(r: &PureRun) -> Vec<std::sync::Arc<crate::ai::place_underlay::Placed>> {
    let pick = |s: &crate::ai::exec::ModelStep| match s {
        crate::ai::exec::ModelStep::Picture(p) => Some(p.clone()),
        _ => None,
    };
    r.compiled().steps.iter().filter_map(pick).collect()
}

/// The house drafted from `plan` and applied.
fn built(plan: &J) -> (Editor, J) {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut r = with_picture(&ed, "plan.png", blank());
    let reply = call(&mut r, "plan_from_image", json!({"title": "Plan", "id": 1, "plan": plan}));
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    (ed, reply)
}

#[test]
fn a_reading_hangs_its_doors_and_lists_what_it_is_not_sure_of() {
    let mut plan = house();
    plan["doors"] = json!([[4, 2, 0.9, "north", "Study", 0.9], [2, 0, 1.0, "west", "Hall", 0.2]]);
    plan["rooms"] = json!([["Hall", 2, 2], ["Study", 6, 2, 30.0, 0.9]]);
    plan["furniture"] = json!([["no such piece", 2, 2, 0, 0.9]]);
    plan["railings"] = json!([{"path": [[0, -1], {"arc": [4, -2]}, [8, -1]], "confidence": 0.9}]);
    let (ed, reply) = built(&plan);
    let text = reply.to_string();
    for said in ["door swing to confirm", "printed 30.00", "no such piece"] {
        assert!(text.contains(said), "{said}: {text}");
    }
    assert_eq!(reply["found"]["railings"], 1, "{text}");
    let hung = ed.model.opening_hands().unwrap();
    assert!(hung.iter().any(|h| h.opens == "east" && h.hinge == "north"), "{hung:?}");
}

/// Our own drawing of the house at 50 px/m, the region from (-1, -1) to (9, 5).
fn export(ed: &Editor) -> Vec<u8> {
    let level = ed.levels()[0].0;
    let req = PlanReq { level, region: Some([-1.0, -1.0, 9.0, 5.0]), scale: 50.0 };
    crate::ai::render_off::plan(ed, Default::default(), &req).unwrap().out.image.bytes.to_vec()
}

fn compared(ed: &Editor, picture: Vec<u8>) -> J {
    let (_, h, _) = crate::mat_tex::decode_image(&picture).unwrap();
    let mut r = with_picture(ed, "export.png", picture);
    let anchor = json!({"px": [0, h], "at": [-1, -1]});
    call(&mut r, "place_underlay", json!({"id": 1, "width_m": 10.0, "anchor": anchor, "compare": true, "plan": house()}))
}

#[test]
fn the_same_house_shows_no_difference_and_three_faults_show_as_three() {
    let (truth, _) = built(&house());
    let picture = export(&truth);
    let same = compared(&truth, picture.clone());
    assert_eq!(same["difference_count"], 0, "{same}");

    let mut wrong = house();
    wrong["doors"][0][3] = json!("south");
    wrong["windows"] = json!([]);
    wrong["walls"].as_array_mut().unwrap().push(json!([4.8, 0, 4.8, 1.2, 0.12]));
    let (other, _) = built(&wrong);
    let found = compared(&other, picture);
    assert_eq!(found["difference_count"], 3, "{found}");
    let said: Vec<&str> = found["differences"].as_array().unwrap().iter().filter_map(|d| d["what"].as_str()).collect();
    for part in ["wall in the model, not drawn", "window drawn, not in the model", "drawn opening into Study, hinge north"] {
        assert!(said.iter().any(|s| s.contains(part)), "{part}: {said:?}");
    }
}

/// A drawn test plan with no reading given: the walls and openings are read from the picture.
#[test]
fn a_drawn_picture_is_compared_by_its_own_read() {
    let w = |a: (f64, f64), b: (f64, f64), t: f64| SynthWall { a, b, thickness: t };
    let o = |wall: usize, along: f64, width: f64, door: bool| SynthOpening { wall, along, width, door };
    let drawn = SynthPlan {
        walls: vec![
            w((0.0, 0.0), (8.0, 0.0), 0.3),
            w((8.0, 0.0), (8.0, 4.0), 0.3),
            w((8.0, 4.0), (0.0, 4.0), 0.3),
            w((0.0, 4.0), (0.0, 0.0), 0.3),
            w((4.0, 0.0), (4.0, 4.0), 0.12),
        ],
        openings: vec![o(4, 1.5, 0.9, true), o(0, 5.25, 1.5, false)],
    };
    let (img, shift) = drawn.render(100.0, 1.0, WallStyle::Filled);
    let reading = json!({
        "walls": [[0, 0, 8, 0, 0.3], [8, 0, 8, 4, 0.3], [8, 4, 0, 4, 0.3], [0, 4, 0, 0, 0.3], [4, 0, 4, 4, 0.12]],
        "doors": [[4, 1.95, 0.9]],
        "windows": [[6, 0, 1.5]],
    });
    let (ed, _) = built(&reading);
    let (wide, high) = (img.w as f64, img.h);
    let mut r = with_picture(&ed, "drawn.png", img.to_png().unwrap());
    let anchor = json!({"px": [0, high], "at": [-shift.0, -shift.1]});
    let found = call(&mut r, "place_underlay", json!({"id": 1, "width_m": wide / 100.0, "anchor": anchor, "compare": true}));
    assert_eq!(found["difference_count"], 0, "{found}");
}

#[test]
fn what_the_reading_leaves_out_is_named_and_empty_lists_are_not() {
    let (_, silent) = built(&house());
    let text = silent.to_string();
    assert!(text.contains("not read") && text.contains("furniture, stairs, terraces, railings"), "{text}");
    let mut plan = house();
    for k in ["furniture", "stairs", "railings"] {
        plan[k] = json!([]);
    }
    plan["terraces"] = json!([{"outer": [[0, 0], [0, -2], {"arc": [4, -3]}, [8, -2], [8, 0]], "confidence": 0.9}]);
    let (ed, said) = built(&plan);
    assert!(!said.to_string().contains("not read"), "{said}");
    assert_eq!(said["found"]["terraces"], 1, "{said}");
    let slabs: i64 = ed.model.sql().query_row("SELECT count(*) FROM slab", [], |r| r.get(0)).unwrap();
    assert_eq!(slabs, 1);
}

/// The user's picture, no scale given: it is found from the reading, the picture is laid under
/// the plan and the differences come with the draft, the unbuilt furniture among them.
#[test]
fn a_plan_from_a_picture_comes_with_the_picture_under_it_and_the_differences() {
    let w = |a: (f64, f64), b: (f64, f64), t: f64| SynthWall { a, b, thickness: t };
    let o = |wall: usize, along: f64, width: f64, door: bool| SynthOpening { wall, along, width, door };
    let drawn = SynthPlan {
        walls: vec![
            w((0.0, 0.0), (8.0, 0.0), 0.3),
            w((8.0, 0.0), (8.0, 4.0), 0.3),
            w((8.0, 4.0), (0.0, 4.0), 0.3),
            w((0.0, 4.0), (0.0, 0.0), 0.3),
            w((4.0, 0.0), (4.0, 4.0), 0.12),
        ],
        openings: vec![o(4, 1.5, 0.9, true), o(0, 5.25, 1.5, false)],
    };
    let (img, _) = drawn.render(100.0, 1.0, WallStyle::Filled);
    let mut r = with_picture(&Editor::new_in_memory().unwrap(), "drawn.png", img.to_png().unwrap());
    let plan = json!({
        "walls": [[0, 0, 8, 0, 0.3], [8, 0, 8, 4, 0.3], [8, 4, 0, 4, 0.3], [0, 4, 0, 0, 0.3], [4, 0, 4, 4, 0.12]],
        "doors": [[4, 1.95, 0.9]],
        "windows": [[6, 0, 1.5]],
        "furniture": [["no such piece", 2, 2, 0, 0.9]],
    });
    let o = r.call("plan_from_image", &json!({"title": "Plan", "id": 1, "plan": plan}));
    assert!(!o.is_error, "{}", o.text);
    let reply: J = serde_json::from_str(&o.text).unwrap_or_else(|_| panic!("{}", o.text));
    assert!(r.core_mut().placed.is_empty(), "nothing is placed before Apply: {reply}");
    assert_eq!(drafted_pictures(&r).len(), 1, "{reply}");
    assert!(reply["with_apply"].is_string(), "{reply}");
    assert_eq!(reply["difference_count"], 1, "{reply}");
    assert!(reply["differences"][0]["what"] == "furniture drawn, not in the model", "{reply}");
}

/// A curved railing is curved in the model, its 3D body, its plan outline and the IFC file.
#[test]
fn a_railing_along_an_arc_is_built_curved_everywhere() {
    let path = json!([[0, 0], {"arc": [3, -1]}, [6, 0]]);
    // the circle through the three points
    let (cy, radius) = (4.0, 5.0);
    let on_arc = |x: f64, y: f64, off: f64| ((x - 3.0).hypot(y - cy) - radius).abs() < off;
    for (tool, args) in [
        ("add_railing", json!({"title": "r", "path": path})),
        ("create_elements", json!({"title": "r", "cat": "railing", "items": [{"path": path}]})),
    ] {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut r = PureRun::of_editor(&ed, "arc");
        call(&mut r, tool, args);
        r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
        let level = ed.levels()[0].0;
        let id = ed.model.railings(level).unwrap()[0];
        let points = ed.model.railing_path(id).unwrap();
        assert!(points.len() > 8 && points.iter().all(|p| on_arc(p.0, p.1, 0.001)), "{tool}: {points:?}");
        let body = ddc_geom::mep::merge(&ed.model.railing_meshes(id).unwrap());
        assert!(!body.triangles.is_empty(), "{tool}");
        let deepest = body.positions.iter().map(|p| p.y).fold(f64::MAX, f64::min);
        assert!(deepest < -0.9, "{tool}: the body bows with the arc, {deepest}");
        let plan = crate::elem::stairs::footprints(&ed.model, level);
        let outline = plan.iter().find(|f| f.0 == "railing").unwrap();
        assert!(outline.2[0].iter().any(|p| p.1 < -0.9), "{tool}: {outline:?}");
        let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap();
        assert!(ifc.contains("IFCRAILING"), "{tool}");
        let along = ifc.split("IFCTEXT('").skip(1).filter_map(|t| t.split('\'').next()).map(|t| t.matches(';').count()).max();
        assert!(along.is_some_and(|n| n > 8), "{tool}: the path goes out along the arc, {along:?}");
    }
}

/// The drawn 8 x 4 m test plan at 100 px/m with a metre of paper round it, and its reading.
fn drawn_house() -> (Vec<u8>, J) {
    let w = |a: (f64, f64), b: (f64, f64), t: f64| SynthWall { a, b, thickness: t };
    let o = |wall: usize, along: f64, width: f64, door: bool| SynthOpening { wall, along, width, door };
    let drawn = SynthPlan {
        walls: vec![
            w((0.0, 0.0), (8.0, 0.0), 0.3),
            w((8.0, 0.0), (8.0, 4.0), 0.3),
            w((8.0, 4.0), (0.0, 4.0), 0.3),
            w((0.0, 4.0), (0.0, 0.0), 0.3),
            w((4.0, 0.0), (4.0, 4.0), 0.12),
        ],
        openings: vec![o(4, 1.5, 0.9, true), o(0, 5.25, 1.5, false)],
    };
    let (img, _) = drawn.render(100.0, 1.0, WallStyle::Filled);
    let reading = json!({
        "walls": [[0, 0, 8, 0, 0.3], [8, 0, 8, 4, 0.3], [8, 4, 0, 4, 0.3], [0, 4, 0, 0, 0.3], [4, 0, 4, 4, 0.12]],
        "doors": [[4, 1.95, 0.9]],
        "windows": [[6, 0, 1.5]],
    });
    (img.to_png().unwrap(), reading)
}

fn drafted(picture: Vec<u8>, extra: J) -> (PureRun, J) {
    let mut r = with_picture(&Editor::new_in_memory().unwrap(), "drawn.png", picture);
    let mut args = json!({"title": "Plan", "id": 1});
    for (k, v) in extra.as_object().unwrap() {
        args[k.as_str()] = v.clone();
    }
    let reply = call(&mut r, "plan_from_image", args);
    (r, reply)
}

/// `width_m` of the call is the drawn plan's, 8.3 m of ink, not the 10.3 m picture's.
#[test]
fn a_scale_of_the_person_wins_over_the_walls() {
    let (picture, reading) = drawn_house();
    let (mut r, reply) = drafted(picture, json!({"plan": reading, "width_m": 8.3}));
    let placed = drafted_pictures(&r);
    let (lo, hi) = placed[0].underlay.bbox().unwrap();
    assert!((hi.0 - lo.0 - 10.3).abs() < 0.1, "{:?} {reply}", (lo, hi));
}

fn seeing(picture: Vec<u8>, ed: &Editor, sees: bool) -> PureRun {
    let mut r = with_picture(ed, "drawn.png", picture);
    r.core_mut().images = sees;
    r.core_mut().allow_snapshots.store(true, std::sync::atomic::Ordering::Relaxed);
    r
}

fn blue(png: &[u8]) -> usize {
    let (_, _, rgba) = crate::mat_tex::decode_image(png).unwrap();
    rgba.chunks_exact(4).filter(|p| p[..3] == [0, 90, 255]).count()
}

/// A model that sees gets our plan in blue over the picture, from the draft and later from the
/// check on the built model; one that does not is told nothing was looked at.
#[test]
fn the_overlay_comes_to_a_model_that_sees_and_is_said_missing_to_one_that_does_not() {
    let (picture, reading) = drawn_house();
    let call_plan = json!({"title": "Plan", "id": 1, "plan": reading});
    let mut ed = Editor::new_in_memory().unwrap();
    let mut r = seeing(picture.clone(), &ed, true);
    let o = r.call("plan_from_image", &call_plan);
    assert!(!o.is_error, "{}", o.text);
    assert!(!o.images.is_empty() && o.text.contains("look_before_done"), "{}", o.text);
    for i in &o.images {
        assert!(i.width <= 900 && i.height <= 900 && blue(&i.bytes) > 500, "{}x{}", i.width, i.height);
    }
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();

    let later = json!({"id": 1, "width_m": 10.3, "compare": true});
    let o = seeing(picture.clone(), &ed, true).call("place_underlay", &later);
    assert!(!o.is_error && !o.images.is_empty() && o.text.contains("tiles"), "{}", o.text);

    let o = seeing(picture, &ed, false).call("place_underlay", &later);
    assert!(!o.is_error && o.images.is_empty() && o.text.contains("not made by eye"), "{}", o.text);
}

/// A reading a quarter longer one way than the picture shows: no scale is taken from it.
#[test]
fn walls_that_disagree_ask_for_a_dimension_instead_of_a_scale() {
    let (picture, mut reading) = drawn_house();
    for w in reading["walls"].as_array_mut().unwrap() {
        for k in [1, 3] {
            w[k] = json!(w[k].as_f64().unwrap() * 1.25);
        }
    }
    reading["doors"] = json!([]);
    let (mut r, reply) = drafted(picture, json!({"plan": reading}));
    let text = reply.to_string();
    assert!(text.contains("scale uncertain") && text.contains("printed dimension"), "{text}");
    assert!(drafted_pictures(&r).is_empty() && r.core_mut().placed.is_empty(), "{text}");
}

/// A picture a person placed and calibrated stays as it is: the draft's goes beside it on Apply.
#[test]
fn a_drafted_picture_comes_with_apply_and_takes_no_place() {
    let (picture, reading) = drawn_house();
    let mut ed = Editor::new_in_memory().unwrap();
    let mut own = with_picture(&ed, "drawn.png", picture.clone());
    call(&mut own, "place_underlay", json!({"id": 1, "width_m": 5.0}));
    crate::ai::headless::store_placed(&mut ed, &own.placed()).unwrap();
    let mut r = with_picture(&ed, "drawn.png", picture);
    let reply = call(&mut r, "plan_from_image", json!({"title": "Plan", "id": 1, "plan": reading}));
    assert!(reply["kept"].is_string(), "{reply}");
    assert!(r.core_mut().placed.is_empty(), "{reply}");
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    crate::ai::headless::store_drafted(&mut ed, &r.compiled().steps).unwrap();
    let (held, _) = crate::drawing::Drawings::for_model(&ed.model, 1, Default::default());
    let names: Vec<&str> = held.list.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["drawn.png", "drawn.png (2)"], "{reply}");
    let (lo, hi) = held.list[0].u.bbox().unwrap();
    assert!((hi.0 - lo.0 - 5.0).abs() < 1e-6, "the person's placing is untouched");
}

/// The same drawn house built a quarter turn round: compared in the turned frame.
#[test]
fn a_turned_picture_is_compared_in_the_turned_frame() {
    let w = |a: (f64, f64), b: (f64, f64), t: f64| SynthWall { a, b, thickness: t };
    let o = |wall: usize, along: f64, width: f64, door: bool| SynthOpening { wall, along, width, door };
    let drawn = SynthPlan {
        walls: vec![
            w((0.0, 0.0), (8.0, 0.0), 0.3),
            w((8.0, 0.0), (8.0, 4.0), 0.3),
            w((8.0, 4.0), (0.0, 4.0), 0.3),
            w((0.0, 4.0), (0.0, 0.0), 0.3),
            w((4.0, 0.0), (4.0, 4.0), 0.12),
        ],
        openings: vec![o(4, 1.5, 0.9, true), o(0, 5.25, 1.5, false)],
    };
    let (img, shift) = drawn.render(100.0, 1.0, WallStyle::Filled);
    let turned = json!({
        "walls": [[0, 0, 0, 8, 0.3], [0, 8, -4, 8, 0.3], [-4, 8, -4, 0, 0.3], [-4, 0, 0, 0, 0.3], [0, 4, -4, 4, 0.12]],
        "doors": [[-1.95, 4, 0.9]],
        "windows": [[0, 6, 1.5]],
    });
    let (ed, _) = built(&turned);
    let (wide, high) = (img.w as f64, img.h);
    let mut r = with_picture(&ed, "drawn.png", img.to_png().unwrap());
    let anchor = json!({"px": [0, high], "at": [shift.1, -shift.0]});
    let args = json!({"id": 1, "width_m": wide / 100.0, "rotation": 90, "anchor": anchor, "compare": true});
    let found = call(&mut r, "place_underlay", args);
    assert_eq!(found["difference_count"], 0, "{found}");
}

/// Laid far off, nothing meets: that is said, not listed as if everything differed.
#[test]
fn a_picture_that_meets_no_wall_is_said_not_to_compare() {
    let (picture, reading) = drawn_house();
    let (ed, _) = built(&reading);
    let mut r = with_picture(&ed, "drawn.png", picture);
    let anchor = json!({"px": [0, 0], "at": [100, 100]});
    let found = call(&mut r, "place_underlay", json!({"id": 1, "width_m": 10.3, "anchor": anchor, "compare": true}));
    assert!(found["not_matched"].is_string() && found["difference_count"].is_null(), "{found}");
}

#[test]
fn a_reading_without_walls_says_so_instead_of_a_scale_of_nothing() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "no_walls");
    let why = crate::ai::plan_compare::scale_of_reading(r.core_mut(), &blank(), (40, 30), &[]).unwrap_err();
    assert!(why.contains("the reading has no walls"), "{why}");
}

#[test]
fn a_curved_wall_is_compared_along_its_arc() {
    let ed = Editor::new_in_memory().unwrap();
    let mut r = PureRun::of_editor(&ed, "arc_wall");
    let items = json!([{"a": [0, 0], "b": [6, 0], "bulge": 0.5}]);
    call(&mut r, "create_elements", json!({"title": "w", "cat": "wall", "items": items}));
    let level = r.core_mut().ed.levels()[0].0;
    let walls = crate::ai::plan_compare::model_walls(r.core_mut(), level).unwrap();
    assert!(walls.len() == 1 && walls[0].len() > 4, "{}", walls.len());
    // a bulge of 0.5 over a 6 m chord: radius 3.75, the middle 1.5 m off the chord
    assert!(walls[0].iter().any(|l| l.a.1.abs() > 1.3), "the chords follow the arc");
}

/// Only the picture's line left ticked: it applies without a model step, in the editor and in a
/// headless run, which then still saves the file.
#[test]
fn a_draft_of_the_picture_alone_applies() {
    let (picture, reading) = drawn_house();
    let (mut r, reply) = drafted(picture, json!({"plan": reading}));
    for i in &mut r.core_mut().plan.items {
        i.checked = matches!(i.op, crate::ai::plan::PlanOp::Tool(crate::ai::modify_plan::ToolAct::Picture(_)));
    }
    r.core_mut().replan().unwrap();
    assert_eq!(drafted_pictures(&r).len(), 1, "{reply}");
    let mut ed = Editor::new_in_memory().unwrap();
    let top = ed.model.op_top().unwrap();
    r.apply(&mut ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000)).unwrap();
    assert_eq!(ed.model.op_top().unwrap(), top);
    let out = std::env::temp_dir().join(format!("ddc_picture_alone_{}.ddcp", std::process::id()));
    crate::ai::headless::apply_and_save(&mut ed, &r, r.compiled(), &out).unwrap();
    assert!(out.exists());
    let _ = std::fs::remove_file(&out);
    let (held, _) = crate::drawing::Drawings::for_model(&ed.model, 1, Default::default());
    assert_eq!(held.list.len(), 1);
}

#[test]
fn a_render_over_the_underlay_shows_the_drafted_picture_before_apply() {
    let (picture, reading) = drawn_house();
    let (mut r, _) = drafted(picture, json!({"plan": reading}));
    r.core_mut().images = true;
    r.core_mut().allow_snapshots.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut shown = |underlay: bool| {
        let o = r.call("render_plan", &json!({"underlay": underlay}));
        assert!(!o.is_error, "{}", o.text);
        o.images[0].bytes.to_vec()
    };
    assert!(shown(true) != shown(false), "the picture shows under the walls");
}
