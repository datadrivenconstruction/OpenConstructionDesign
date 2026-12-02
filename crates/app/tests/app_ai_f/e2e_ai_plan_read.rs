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
