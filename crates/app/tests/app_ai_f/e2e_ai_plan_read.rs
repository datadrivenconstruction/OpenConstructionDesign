// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A floor plan picture read with one model request: recorded answers (`data/plan_answers.json`)
//! are repaired locally, drafted, applied as one undo step and compared with the true plan.

use crate::e2e_ai_common;

use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::{Mode, Part};
use ddc_app::ai::{attach, UiSession};
use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::{json, Value as J};
use std::sync::Arc;

const PICTURE: &[u8] = include_bytes!("../data/plan_dims.jpg");

type Line = [f64; 4];

/// Axes of the drawn plan, the lower or left end first.
const WALLS: [Line; 10] = [
    [0.0, 0.0, 9.6, 0.0],
    [9.6, 0.0, 9.6, 7.2],
    [0.0, 7.2, 9.6, 7.2],
    [0.0, 0.0, 0.0, 7.2],
    [4.2, 0.0, 4.2, 2.8],
    [0.0, 2.8, 9.6, 2.8],
    [0.0, 4.2, 6.4, 4.2],
    [3.4, 4.2, 3.4, 7.2],
    [6.4, 2.8, 6.4, 7.2],
    [7.6, 0.0, 7.6, 2.8],
];

fn answers() -> Vec<(String, J)> {
    let v: J = serde_json::from_str(include_str!("../data/plan_answers.json")).unwrap();
    v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

fn answer(name: &str) -> J {
    answers().into_iter().find(|a| a.0 == name).unwrap().1
}

fn counts(ed: &Editor) -> [i64; 4] {
    let n = |sql: &str| ed.model.sql().query_row(sql, [], |r| r.get(0)).unwrap();
    [
        n("SELECT count(*) FROM wall"),
        n("SELECT count(*) FROM opening WHERE kind='door'"),
        n("SELECT count(*) FROM opening WHERE kind='window'"),
        n("SELECT count(*) FROM room"),
    ]
}

fn walls(ed: &Editor) -> Vec<Line> {
    let mut st = ed.model.sql().prepare("SELECT ax, ay, bx, by FROM wall").unwrap();
    let rows = st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).unwrap();
    rows.map(Result::unwrap)
        .map(|w: Line| if w[0] + w[1] <= w[2] + w[3] { w } else { [w[2], w[3], w[0], w[1]] })
        .collect()
}

fn room_areas(ed: &Editor) -> Vec<f64> {
    let mut st = ed.model.sql().prepare("SELECT id FROM room ORDER BY id").unwrap();
    let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    ids.iter().map(|id| ed.model.room_quantities(*id).unwrap().expect("a closed room").area).collect()
}

fn attach_picture(s: &mut UiSession) {
    s.set_attachments(vec![Arc::new(attach::from_bytes("plan.jpg", PICTURE.to_vec(), 3).unwrap())], vec![]);
}

/// One turn that reads the attached picture; `answer` is the model's reply.
fn read(ed: &mut Editor, answer: &str, images: bool) -> (UiSession, Arc<ScriptedProvider>) {
    let p = ScriptedProvider::new(vec![vec![Script::Text(answer.to_string())]]);
    let mut c = cfg(p.clone());
    c.profile.images = images;
    let mut s = start(ed, c);
    attach_picture(&mut s);
    s.set_plan_file(Some(3));
    turn(&mut s, ed, "read the plan", Mode::Propose);
    (s, p)
}

/// Draft, Apply, compare with the true plan, undo.
fn builds_the_true_plan(name: &str, answer: &str) {
    let mut ed = Editor::new_in_memory().unwrap();
    let before = counts(&ed);
    let hash = live_hash(&ed.model);
    let (mut s, p) = read(&mut ed, answer, true);
    let reqs = p.requests();
    assert_eq!(reqs.len(), 1, "{name}: one model request");
    assert!(reqs[0].tools.is_empty(), "{name}: a bare request");
    let pictures = reqs[0].messages.iter().flat_map(|m| &m.parts).filter(|p| matches!(p, Part::Image(_))).count();
    assert_eq!(pictures, 1, "{name}");
    assert_eq!(live_hash(&ed.model), hash, "{name}: nothing before Apply");
    apply_and_check(&mut s, &mut ed);
    println!("plan_read {name}: walls/doors/windows/rooms {:?}", counts(&ed));
    assert_eq!(counts(&ed), [10, 7, 7, 7], "{name}");
    let built = walls(&ed);
    for w in WALLS {
        let hit = built.iter().any(|b| b.iter().zip(w).all(|(x, y)| (x - y).abs() < 0.01));
        assert!(hit, "{name}: wall {w:?} of {built:?}");
    }
    let total: f64 = room_areas(&ed).iter().sum();
    assert!((55.0..66.0).contains(&total), "{name}: {total} m2 of rooms inside 9.6 x 7.2 m");
    ed.undo();
    assert_eq!(counts(&ed), before, "{name}: one undo takes the plan back");
}

#[test]
fn every_recorded_answer_builds_the_true_plan() {
    for (name, a) in answers() {
        builds_the_true_plan(&name, &a.to_string());
    }
}

/// Walls up to 10 cm off, in prose and a code fence: the printed dimensions put them back.
#[test]
fn walls_read_off_the_dimension_lines_snap_back() {
    let mut a = answer("reader_1");
    a["dims"] = json!({"x": [[4200, 3400, 2000]], "y": [[2800, 1400, 3000]]});
    // the long partitions at y 2.8 and 4.2, and the short ones at x 4.2 and 7.6
    for (k, i, v) in [(4, 1, 2.87), (4, 3, 2.87), (5, 1, 4.11), (5, 3, 4.11), (8, 0, 4.28), (8, 2, 4.28), (9, 0, 7.5), (9, 2, 7.5)] {
        a["walls"][k as usize][i as usize] = json!(v);
    }
    builds_the_true_plan("shifted", &format!("Here is the plan:\n```json\n{a}\n```"));
}

/// The chat's own call with a reading needs no scale and drafts the same plan.
#[test]
fn the_tool_takes_a_reading_without_a_scale() {
    let mut ed = Editor::new_in_memory().unwrap();
    let call = tool("plan_from_image", json!({"title": "Plan", "id": 3, "plan": answer("reader_split")}));
    let p = ScriptedProvider::new(script(vec![call]));
    let mut s = start(&mut ed, cfg(p.clone()));
    attach_picture(&mut s);
    turn(&mut s, &mut ed, "go", Mode::Propose);
    let r = tool_results(&p);
    assert!(r.len() == 1 && !r[0].1, "{r:?}");
    let reply = parsed(&r[0].0);
    assert_eq!(reply["found"], json!({"walls": 10, "doors": 7, "windows": 7, "rooms": 7}), "{reply}");
    assert!(reply["fixed"].to_string().contains("joined"), "{reply}");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(counts(&ed), [10, 7, 7, 7]);
    let wide = |t: f64| -> i64 {
        let sql = "SELECT count(*) FROM wall w WHERE abs((SELECT sum(thickness) FROM wall_type_layer l WHERE l.wtype=w.wtype) - ?1) < 0.011";
        ed.model.sql().query_row(sql, [t], |r| r.get(0)).unwrap()
    };
    assert_eq!((wide(0.3), wide(0.12)), (4, 6), "wall thicknesses");
}

/// A cut answer, prose, or a model that sees no pictures: said in words, nothing drafted.
#[test]
fn a_bad_answer_drafts_nothing() {
    for (text, images, asked) in [("{\"walls\": [[0, 0, 9", true, 1), ("I see a house.", true, 1), ("{}", false, 0)] {
        let mut ed = Editor::new_in_memory().unwrap();
        let hash = live_hash(&ed.model);
        let (s, p) = read(&mut ed, text, images);
        assert_eq!(p.requests().len(), asked, "{text}");
        assert!(!s.can_apply(), "{text}");
        assert_eq!(live_hash(&ed.model), hash);
    }
}

/// A vector drawing is read on this computer, without any model request.
#[test]
fn a_drawing_needs_no_model() {
    let mut dxf = String::from("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n6\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    let boxes = [(-0.15, -0.15, 6.15, 4.15), (0.15, 0.15, 5.85, 3.85)];
    for (x0, y0, x1, y1) in boxes {
        for (a, b) in [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))] {
            dxf.push_str(&format!("0\nLINE\n8\nWALLS\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a.0, a.1, b.0, b.1));
        }
    }
    dxf.push_str("0\nENDSEC\n0\nEOF\n");
    let mut ed = Editor::new_in_memory().unwrap();
    let p = ScriptedProvider::new(vec![]);
    let mut s = start(&mut ed, cfg(p.clone()));
    s.set_attachments(vec![Arc::new(attach::from_bytes("plan.dxf", dxf.into_bytes(), 3).unwrap())], vec![]);
    s.set_plan_file(Some(3));
    turn(&mut s, &mut ed, "read the plan", Mode::Propose);
    assert!(p.requests().is_empty());
    apply_and_check(&mut s, &mut ed);
    assert_eq!(counts(&ed)[0], 4);
}

/// The answer text of the last turn.
fn reply(s: &mut UiSession) -> String {
    use ddc_app::ai::session::UiEvent;
    s.drain_events().into_iter().filter_map(|e| if let UiEvent::Text(x) = e { Some(x) } else { None }).collect()
}

/// A reading a model gives with a wavering hand: walls up to 4 cm off and slightly askew,
/// thicknesses a centimetre apart, two rooms left without a name. The printed dimensions, the
/// thickness the most wall length has and the closed spaces put the true plan back.
#[test]
fn a_noisy_reading_with_unnamed_rooms_builds_the_true_plan() {
    let mut a = answer("reader_1");
    let jitter = [0.03, -0.04, 0.02, -0.03, 0.04];
    let thick = [0.31, 0.3, 0.3, 0.3, 0.11, 0.13, 0.12, 0.12, 0.12, 0.12];
    for (i, w) in a["walls"].as_array_mut().unwrap().iter_mut().enumerate() {
        for k in 0..4 {
            w[k] = json!(w[k].as_f64().unwrap() + jitter[(i * 4 + k) % 5]);
        }
        w[4] = json!(thick[i]);
    }
    a["dims"] = json!({"x": [[4200, 3400, 2000], [3400, 3000, 3200]], "y": [[2800, 1400, 3000]]});
    a["rooms"].as_array_mut().unwrap().retain(|r| r[0] != "Hall" && r[0] != "Bath");
    builds_the_true_plan("noisy", &a.to_string());

    let mut ed = Editor::new_in_memory().unwrap();
    let (mut s, _) = read(&mut ed, &a.to_string(), true);
    let text = reply(&mut s);
    println!("plan_read noisy reply: {text}");
    assert!(text.contains("fixed: 3 wall thicknesses evened"), "{text}");
    assert!(text.contains("closed spaces without a label, drafted as Room"), "{text}");
    apply_and_check(&mut s, &mut ed);
    let wide = |t: f64| -> i64 {
        let sql = "SELECT count(*) FROM wall w WHERE abs((SELECT sum(thickness) FROM wall_type_layer l WHERE l.wtype=w.wtype) - ?1) < 0.001";
        ed.model.sql().query_row(sql, [t], |r| r.get(0)).unwrap()
    };
    assert_eq!((wide(0.3), wide(0.12)), (4, 6), "one thickness per wall kind");
    let unnamed: i64 = ed.model.sql().query_row("SELECT count(*) FROM room WHERE name = 'Room'", [], |r| r.get(0)).unwrap();
    assert_eq!(unnamed, 2);
}

/// A 10 x 7 m house of three rooms on a vector PDF at 1:50 that prints no scale, only its
/// dimension chains: the scale comes from them; walls, doors, windows and all three rooms are
/// drafted on this computer, without a model.
fn house_sheet(dims: bool) -> (Vec<u8>, ddc_io::plan_image::synth::SynthPlan) {
    use ddc_io::pdf::{export_pdf, Item, SheetLayer};
    use ddc_io::plan_image::synth::{SynthOpening, SynthPlan, SynthWall};
    let w = |a: (f64, f64), b: (f64, f64), t: f64| SynthWall { a, b, thickness: t };
    let o = |wall: usize, along: f64, width: f64, door: bool| SynthOpening { wall, along, width, door };
    let house = SynthPlan {
        walls: vec![
            w((0.0, 0.0), (10.0, 0.0), 0.3),
            w((10.0, 0.0), (10.0, 7.0), 0.3),
            w((10.0, 7.0), (0.0, 7.0), 0.3),
            w((0.0, 7.0), (0.0, 0.0), 0.3),
            w((4.0, 0.0), (4.0, 7.0), 0.12),
            w((4.0, 3.5), (10.0, 3.5), 0.12),
        ],
        openings: vec![
            o(0, 1.0, 1.5, false),
            o(2, 2.0, 1.2, false),
            o(1, 1.0, 1.2, false),
            o(4, 1.0, 0.9, true),
            o(5, 2.0, 0.9, true),
            o(3, 3.0, 1.0, true),
        ],
    };
    let ratio = 50.0;
    let (mut sheet, shift) = house.sheet(ratio, 100.0);
    if dims {
        let mm = 1000.0 / ratio;
        let to = |x: f64, y: f64| [(x + shift.0) * mm, (y + shift.1) * mm];
        sheet.layers.push(SheetLayer { name: "A-DIMS".into(), visible: true });
        let layer = sheet.layers.len() - 1;
        let mut dim = |a: (f64, f64), b: (f64, f64), text: &str| {
            let (pa, pb) = (to(a.0, a.1), to(b.0, b.1));
            sheet.items.push(Item::Polyline { pts: vec![pa, pb], closed: false, weight_mm: 0.18, rgb: [0, 0, 0], layer });
            let vertical = a.0 == b.0;
            let half = 0.6 * 2.5 * text.len() as f64 / 2.0;
            let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
            let (pos, rotation) = if vertical { ([mid[0] - 1.0, mid[1] - half], 90.0) } else { ([mid[0] - half, mid[1] + 1.0], 0.0) };
            sheet.items.push(Item::Text { pos, height_mm: 2.5, rotation, string: text.into(), rgb: [0, 0, 0], layer });
        };
        dim((0.0, -2.0), (4.0, -2.0), "4000");
        dim((4.0, -2.0), (10.0, -2.0), "6000");
        dim((0.0, -4.0), (10.0, -4.0), "10000");
        dim((-2.0, 0.0), (-2.0, 3.5), "3500");
        dim((-2.0, 3.5), (-2.0, 7.0), "3500");
    }
    (export_pdf(&[sheet]).unwrap(), house)
}

fn read_pdf(ed: &mut Editor, bytes: Vec<u8>) -> (UiSession, Arc<ScriptedProvider>) {
    let p = ScriptedProvider::new(vec![]);
    let mut s = start(ed, cfg(p.clone()));
    s.set_attachments(vec![Arc::new(attach::from_bytes("house.pdf", bytes, 4).unwrap())], vec![]);
    s.set_plan_file(Some(4));
    turn(&mut s, ed, "read the plan", Mode::Propose);
    (s, p)
}

/// Total axis length of the model's walls and of the true plan, metres.
fn axis_length(ed: &Editor) -> f64 {
    walls(ed).iter().map(|w| (w[2] - w[0]).hypot(w[3] - w[1])).sum()
}

#[test]
fn a_vector_pdf_without_a_scale_takes_it_from_its_dimensions() {
    let (bytes, truth) = house_sheet(true);
    let mut ed = Editor::new_in_memory().unwrap();
    let (mut s, p) = read_pdf(&mut ed, bytes);
    assert!(p.requests().is_empty(), "a vector sheet needs no model");
    let text = reply(&mut s);
    println!("plan_read pdf reply: {text}");
    assert!(text.contains("fixed: sheet scale 1:50 read from the dimensions: 5 numbers agree"), "{text}");
    apply_and_check(&mut s, &mut ed);
    let got = counts(&ed);
    let true_len: f64 = truth.walls.iter().map(|w| (w.b.0 - w.a.0).hypot(w.b.1 - w.a.1)).sum();
    let len = axis_length(&ed);
    println!("plan_build pdf_no_scale: walls/doors/windows/rooms {got:?} of [6, 3, 3, 3]; axis {len:.2} of {true_len:.2} m");
    assert!((len - true_len).abs() <= 0.03 * true_len, "{len} of {true_len} m of walls");
    assert_eq!(got[1..], [3, 3, 3], "doors, windows, rooms");
    let total: f64 = room_areas(&ed).iter().sum();
    assert!((60.0..70.0).contains(&total), "{total} m2 of rooms inside 10 x 7 m");
}

#[test]
fn a_vector_pdf_without_any_scale_says_so_and_drafts_nothing() {
    let (bytes, _) = house_sheet(false);
    let mut ed = Editor::new_in_memory().unwrap();
    let hash = live_hash(&ed.model);
    let (mut s, _) = read_pdf(&mut ed, bytes);
    let text = reply(&mut s);
    assert!(text.contains("no two dimension numbers agree"), "{text}");
    assert!(!s.can_apply());
    assert_eq!(live_hash(&ed.model), hash);
}

/// The reference DXF plan (5 walls, 2 doors, 2 windows, 2 named rooms) read on this computer.
#[test]
fn a_dxf_plan_reads_to_its_true_counts() {
    let dxf = ddc_io::drawing_model::fixture::sample_plan_text(0);
    let mut ed = Editor::new_in_memory().unwrap();
    let p = ScriptedProvider::new(vec![]);
    let mut s = start(&mut ed, cfg(p.clone()));
    s.set_attachments(vec![Arc::new(attach::from_bytes("plan.dxf", dxf.into_bytes(), 5).unwrap())], vec![]);
    s.set_plan_file(Some(5));
    turn(&mut s, &mut ed, "read the plan", Mode::Propose);
    assert!(p.requests().is_empty());
    apply_and_check(&mut s, &mut ed);
    let got = counts(&ed);
    println!("plan_build dxf_reference: walls/doors/windows/rooms {got:?} of [5, 2, 2, 2]");
    assert_eq!(got, [5, 2, 2, 2]);
}

/// A box drawn without labels is one room all the same.
#[test]
fn a_box_without_labels_is_one_room() {
    let mut dxf = String::from("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n6\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    for (x0, y0, x1, y1) in [(-0.15, -0.15, 6.15, 4.15), (0.15, 0.15, 5.85, 3.85)] {
        for (a, b) in [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))] {
            dxf.push_str(&format!("0\nLINE\n8\nWALLS\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a.0, a.1, b.0, b.1));
        }
    }
    dxf.push_str("0\nENDSEC\n0\nEOF\n");
    let mut ed = Editor::new_in_memory().unwrap();
    let p = ScriptedProvider::new(vec![]);
    let mut s = start(&mut ed, cfg(p.clone()));
    s.set_attachments(vec![Arc::new(attach::from_bytes("box.dxf", dxf.into_bytes(), 3).unwrap())], vec![]);
    s.set_plan_file(Some(3));
    turn(&mut s, &mut ed, "read the plan", Mode::Propose);
    let text = reply(&mut s);
    assert!(text.contains("drafted as Room"), "{text}");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(counts(&ed), [4, 0, 0, 1]);
    let area = room_areas(&ed)[0];
    assert!((20.0..23.0).contains(&area), "{area} m2 inside the walls");
}

#[test]
fn apply_of_the_picture_line_alone_writes_no_model_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let call = tool("plan_from_image", json!({"title": "Plan", "id": 3, "plan": answer("reader_split"), "width_m": 12.0}));
    let p = ScriptedProvider::new(vec![vec![call], vec![Script::Text("done".to_string())]]);
    let mut s = start(&mut ed, cfg(p.clone()));
    attach_picture(&mut s);
    turn(&mut s, &mut ed, "go", Mode::Propose);
    assert!(s.plan().unwrap().items.last().unwrap().title.ends_with("the picture under the plan"));
    let ids: Vec<u32> = s.plan().unwrap().items.iter().map(|i| i.id).collect();
    let (_, others) = ids.split_last().unwrap();
    s.set_checked(others.iter().map(|id| (*id, false)).collect());
    s.wait_idle(&mut ed, std::time::Duration::from_secs(30));
    let hash = live_hash(&ed.model);
    s.apply(&mut ed).unwrap();
    assert_eq!(live_hash(&ed.model), hash);
    assert!(!s.can_apply(), "the draft is gone");
}
