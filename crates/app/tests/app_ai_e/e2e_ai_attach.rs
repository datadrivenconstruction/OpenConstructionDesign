// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Attached files end to end: the scripted model lists the attachments, reads them and traces
//! walls from a DXF plan into the draft; nothing reaches the model before Apply, and a file
//! kept on the machine is neither listed nor readable.

use crate::{app2_fx, e2e_ai_common, e2e_common};

use app2_fx::fx;

use ddc_app::ai::attach;
use ddc_app::editor::Editor;
use ddc_ai::fake::ScriptedProvider;
use ddc_ai::Mode;
use ddc_io::drawing_model::fixture::sample_plan_text;
use e2e_ai_common::*;
use e2e_common::count;
use serde_json::json;
use std::sync::Arc;

fn editor() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let outer = ed.model.add_wall_type("Outer 300", &concrete(0.3)).unwrap();
    let inner = ed.model.add_wall_type("Inner 200", &concrete(0.2)).unwrap();
    ed.reload().unwrap();
    (ed, outer, inner)
}

fn plan(id: u32) -> attach::AttachData {
    attach::from_bytes("plan.dxf", sample_plan_text(0).into_bytes(), id).unwrap()
}

#[test]
fn walls_are_traced_from_a_dxf_underlay_and_applied() {
    let (mut ed, outer, inner) = editor();
    let provider = ScriptedProvider::new(script(vec![
        tool("attachments_list", json!({})),
        tool("attachments_read", json!({"id": 7})),
        tool("underlay_trace", json!({"title": "Walls from the plan", "id": 7})),
    ]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    let brief = attach::from_bytes("brief.txt", fx("attach_floors_1").into_bytes(), 8).unwrap();
    let fact = ddc_io::attach::facts::from_extracted("brief.txt", brief.kind, &brief.ex);
    assert_eq!(fact.len(), 1);
    s.set_attachments(vec![Arc::new(plan(7)), Arc::new(brief)], fact);
    turn(&mut s, &mut ed, "build the walls of the attached plan", Mode::Propose);

    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    let list = parsed(&results[0].0);
    assert_eq!(list["count"], json!(2), "{list}");
    assert_eq!(list["files"][0]["name"], json!("plan.dxf"));
    assert_eq!(list["files"][0]["kind"], json!("dxf"));
    assert!(list["files"][0]["lines"].as_u64().unwrap() > 0);
    assert_eq!(list["requirements_confirmed"], json!(true));
    assert!(list["requirements"][0].as_str().unwrap().starts_with("storeys: 1 [brief.txt"), "{list}");
    assert_eq!(parsed(&results[1].0)["kind"], json!("dxf"));

    let traced = parsed(&results[2].0);
    // `created` names refs as runs ("wall:n1..n5"); the count is in `changes`.
    assert!(traced["created"].as_array().is_some_and(|a| !a.is_empty()), "{traced}");
    // 4 outer walls and a partition, then the two doors, two windows and two rooms the plan shows
    assert_eq!(traced["changes"]["created"], json!(11), "{traced}");
    assert_eq!(count(&ed.model, "wall"), 0, "nothing reaches the live model before Apply");

    apply_and_check(&mut s, &mut ed);
    assert_eq!((count(&ed.model, "wall"), count(&ed.model, "opening"), count(&ed.model, "room")), (5, 4, 2));
    let q = |sql: &str| -> f64 { ed.model.sql().query_row(sql, [], |r| r.get(0)).unwrap() };
    assert!(q("SELECT min(min(ax, bx)) FROM wall").abs() < 0.02);
    assert!((q("SELECT max(max(ax, bx)) FROM wall") - 12.0).abs() < 0.02);
    assert!((q("SELECT max(max(ay, by)) FROM wall") - 8.0).abs() < 0.02);
    let types: Vec<i64> = {
        let mut st = ed.model.sql().prepare("SELECT wtype FROM wall ORDER BY wtype").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(types.iter().filter(|t| **t == outer).count(), 4, "{types:?}");
    assert_eq!(types.iter().filter(|t| **t == inner).count(), 1, "{types:?}");
}

#[test]
fn a_file_kept_on_the_machine_is_neither_listed_nor_read() {
    let (mut ed, _, _) = editor();
    let provider = ScriptedProvider::new(script(vec![
        tool("attachments_list", json!({})),
        tool("attachments_read", json!({"id": 3})),
        tool("underlay_trace", json!({"title": "Walls", "id": 3})),
    ]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    let mut d = plan(3);
    d.shared = false;
    s.set_attachments(vec![Arc::new(d)], vec![]);
    turn(&mut s, &mut ed, "read the plan", Mode::Propose);
    let results = tool_results(&provider);
    let list = parsed(&results[0].0);
    assert_eq!(list["count"], json!(0), "{list}");
    assert_eq!(list["kept_on_machine"], json!(1), "{list}");
    assert!(results[1].1, "reading a local file is refused: {results:?}");
    assert!(results[2].1, "tracing a local file is refused: {results:?}");
    assert!(s.plan().is_none_or(|p| p.items.is_empty()));
}

/// One A4 page whose content is `content`, with a classic xref table.
fn pdf_page(content: &str) -> Vec<u8> {
    use std::io::Write;
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 595 842] >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        write!(out, "{} 0 obj\n{o}\nendobj\n", i + 1).unwrap();
    }
    let x = out.len();
    write!(out, "xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).unwrap();
    for o in offs {
        write!(out, "{o:010} 00000 n \n").unwrap();
    }
    write!(out, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).unwrap();
    out
}

#[test]
fn a_pdf_without_a_scale_asks_for_one() {
    let (mut ed, _, _) = editor();
    let d = attach::from_bytes("sheet.pdf", pdf_page("0 0 m 100 0 l S"), 4).unwrap();
    assert!(d.ex.scale.is_none());
    let provider = ScriptedProvider::new(script(vec![tool("underlay_trace", json!({"title": "Walls", "id": 4}))]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.set_attachments(vec![Arc::new(d)], vec![]);
    turn(&mut s, &mut ed, "trace", Mode::Propose);
    let results = tool_results(&provider);
    assert!(results[0].1 && results[0].0.contains("scale"), "{results:?}");
}

/// Closed outline through `pts` (metres at 1:100) as PDF path operators in points.
fn pdf_outline(pts: &[(f64, f64)]) -> String {
    let pt = |m: f64| m * 1000.0 / 100.0 / 25.4 * 72.0;
    let mut s = String::new();
    for (i, p) in pts.iter().enumerate() {
        s += &format!("{:.4} {:.4} {} ", pt(p.0) + 50.0, pt(p.1) + 50.0, if i == 0 { "m" } else { "l" });
    }
    s + "h S\n"
}

#[test]
fn walls_are_traced_from_a_vector_pdf_plan_and_applied() {
    let (mut ed, outer, _) = editor();
    // a 6 x 4 m room with 300 mm walls, drawn at 1:100 as its outer and inner outline
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| pdf_outline(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
    let page = format!("0.5 w\n{}{}", rect(0.0, 0.0, 6.0, 4.0), rect(0.3, 0.3, 5.7, 3.7));
    let d = attach::from_bytes("plan.pdf", pdf_page(&page), 5).unwrap();
    let provider = ScriptedProvider::new(script(vec![tool(
        "underlay_trace",
        json!({"title": "Walls from the PDF", "id": 5, "scale": 100}),
    )]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.set_attachments(vec![Arc::new(d)], vec![]);
    turn(&mut s, &mut ed, "build the walls of the attached PDF plan", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{results:?}");
    let traced = parsed(&results[0].0);
    assert_eq!(traced["changes"]["created"], json!(4), "four walls of the room: {traced}");
    assert_eq!(count(&ed.model, "wall"), 0, "nothing reaches the live model before Apply");

    apply_and_check(&mut s, &mut ed);
    let walls: Vec<(f64, f64, f64, f64, i64)> = {
        let mut st = ed.model.sql().prepare("SELECT ax, ay, bx, by, wtype FROM wall").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(walls.len(), 4, "{walls:?}");
    let mut lens: Vec<f64> = walls.iter().map(|w| (w.2 - w.0).hypot(w.3 - w.1)).collect();
    lens.sort_by(f64::total_cmp);
    // axes run mid-thickness: 5.7 x 3.7 m, or up to the outer corners when the ends are joined
    for (l, (lo, hi)) in lens.iter().zip([(3.6, 4.05), (3.6, 4.05), (5.6, 6.05), (5.6, 6.05)]) {
        assert!((lo..=hi).contains(l), "wall lengths {lens:?}");
    }
    assert!(walls.iter().all(|w| w.4 == outer), "the 300 mm type is taken: {walls:?}");
    let thick: f64 = ed
        .model
        .sql()
        .query_row("SELECT sum(thickness) FROM wall_type_layer WHERE wtype=?1", [outer], |r| r.get(0))
        .unwrap();
    assert!((thick - 0.3).abs() < 1e-6);
    // the room sits where the sheet put it, 50 pt in from the page corner at 1:100
    let x0 = walls.iter().map(|w| w.0.min(w.2)).fold(f64::MAX, f64::min);
    assert!(x0 > 1.6 && x0 < 2.0, "{walls:?}");
}

/// A 1:100 sheet of a 6 x 4 m room (axes, 200 mm walls) set 1 m in from the sheet corner: a
/// 0.9 m door with its leaf and swing in the bottom wall, a 1.2 m window in the right one, and
/// the room's name and number.
fn room_sheet() -> Vec<u8> {
    use ddc_io::pdf::{export_pdf, Item, Sheet, SheetLayer};
    let at = |p: [f64; 2]| [(p[0] + 1.0) * 10.0, (p[1] + 1.0) * 10.0];
    let line = |pts: Vec<[f64; 2]>| Item::Polyline {
        pts: pts.into_iter().map(at).collect(),
        closed: false,
        weight_mm: 0.25,
        rgb: [0, 0, 0],
        layer: 0,
    };
    let segs: [([f64; 2], [f64; 2]); 18] = [
        ([-0.1, -0.1], [2.0, -0.1]),
        ([2.9, -0.1], [6.1, -0.1]),
        ([0.1, 0.1], [2.0, 0.1]),
        ([2.9, 0.1], [5.9, 0.1]),
        ([2.0, -0.1], [2.0, 0.1]),
        ([2.9, -0.1], [2.9, 0.1]),
        ([-0.1, -0.1], [-0.1, 4.1]),
        ([0.1, 0.1], [0.1, 3.9]),
        ([-0.1, 4.1], [6.1, 4.1]),
        ([0.1, 3.9], [5.9, 3.9]),
        ([6.1, -0.1], [6.1, 1.5]),
        ([6.1, 2.7], [6.1, 4.1]),
        ([5.9, 0.1], [5.9, 1.5]),
        ([5.9, 2.7], [5.9, 3.9]),
        ([5.9, 1.5], [6.1, 1.5]),
        ([5.9, 2.7], [6.1, 2.7]),
        ([5.97, 1.5], [5.97, 2.7]),
        ([6.03, 1.5], [6.03, 2.7]),
    ];
    let mut items: Vec<Item> = segs.iter().map(|(a, b)| line(vec![*a, *b])).collect();
    let swing = (0..=16).map(|i| {
        let t = (90.0 * i as f64 / 16.0_f64).to_radians();
        [2.0 + 0.9 * t.cos(), 0.1 + 0.9 * t.sin()]
    });
    items.push(line(swing.collect()));
    items.push(line(vec![[2.0, 0.1], [2.0, 1.0]]));
    for (p, s) in [([2.2, 2.0], "Kitchen"), ([2.6, 1.6], "101")] {
        items.push(Item::Text { pos: at(p), height_mm: 2.5, rotation: 0.0, string: s.into(), rgb: [0, 0, 0], layer: 0 });
    }
    let sheet = Sheet {
        width_mm: 420.0,
        height_mm: 297.0,
        layers: vec![SheetLayer { name: "A-WALL".into(), visible: true }],
        items,
    };
    export_pdf(&[sheet]).unwrap()
}

#[test]
fn doors_windows_and_rooms_of_a_vector_pdf_plan_are_traced_with_its_walls() {
    let (mut ed, _, inner) = editor();
    let d = attach::from_bytes("room.pdf", room_sheet(), 6).unwrap();
    let provider = ScriptedProvider::new(script(vec![tool(
        "underlay_trace",
        json!({"title": "Room from the PDF", "id": 6, "scale": 100}),
    )]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.set_attachments(vec![Arc::new(d)], vec![]);
    turn(&mut s, &mut ed, "build the attached PDF plan", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{results:?}");
    let traced = parsed(&results[0].0);
    assert_eq!(traced["changes"]["created"], json!(7), "4 walls, a door, a window, a room: {traced}");
    for t in ["wall", "opening", "room"] {
        assert_eq!(count(&ed.model, t), 0, "no {t} reaches the live model before Apply");
    }

    apply_and_check(&mut s, &mut ed);
    assert_eq!((count(&ed.model, "wall"), count(&ed.model, "opening"), count(&ed.model, "room")), (4, 2, 1));
    let q = |sql: &str| -> f64 { ed.model.sql().query_row(sql, [], |r| r.get(0)).unwrap() };
    let off_type: i64 = ed.model.sql().query_row("SELECT count(*) FROM wall WHERE wtype <> ?1", [inner], |r| r.get(0)).unwrap();
    assert_eq!(off_type, 0, "the 200 mm type is taken for every wall");
    let (x0, y0) = (q("SELECT min(min(ax, bx)) FROM wall"), q("SELECT min(min(ay, by)) FROM wall"));
    assert!((x0 - 1.0).abs() < 0.12 && (y0 - 1.0).abs() < 0.12, "the room sits 1 m in: {x0} {y0}");
    // each opening: kind, width, and where it starts on the plan
    let ops: Vec<(String, f64, f64, f64)> = {
        let sql = "SELECT o.kind, o.width, w.ax + (w.bx - w.ax) * o.along / w.len, w.ay + (w.by - w.ay) * o.along / w.len \
                   FROM opening o JOIN (SELECT id, ax, ay, bx, by, sqrt((bx-ax)*(bx-ax) + (by-ay)*(by-ay)) AS len FROM wall) w ON w.id = o.wall ORDER BY o.kind";
        let mut st = ed.model.sql().prepare(sql).unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(ops.len(), 2, "{ops:?}");
    let (door, win) = (&ops[0], &ops[1]);
    assert!(door.0.to_lowercase().contains("door") && win.0.to_lowercase().contains("window"), "{ops:?}");
    assert!((door.1 - 0.9).abs() < 0.03 && (win.1 - 1.2).abs() < 0.03, "widths: {ops:?}");
    // the door spans x 2.0..2.9 of the bottom wall, the window y 1.5..2.7 of the right one
    let door_x = door.2 - 1.0;
    assert!((door_x - 2.0).abs() < 0.1 || (door_x - 2.9).abs() < 0.1, "door at {ops:?}");
    assert!((door.3 - 1.0).abs() < 0.12, "door on the bottom wall: {ops:?}");
    assert!((win.2 - 7.0).abs() < 0.12, "window on the right wall: {ops:?}");
    let win_y = win.3 - 1.0;
    assert!((win_y - 1.5).abs() < 0.1 || (win_y - 2.7).abs() < 0.1, "window at {ops:?}");
    let (name, number): (String, String) =
        ed.model.sql().query_row("SELECT name, number FROM room", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((name.as_str(), number.as_str()), ("Kitchen", "101"));
    let (px, py) = (q("SELECT px FROM room"), q("SELECT py FROM room"));
    assert!((1.0..7.0).contains(&px) && (1.0..5.0).contains(&py), "the room point is inside: {px} {py}");
}

/// Convert to detail through the assistant: every line, polyline and arc of the attached
/// drawing becomes one detail line in the plan and every text a note, a draft until Apply, one
/// undo step.
#[test]
fn a_drawing_becomes_detail_lines_and_applies() {
    let (mut ed, _, _) = editor();
    let doc = ddc_io::dxf::read_bytes(sample_plan_text(0).as_bytes()).unwrap();
    let u = ddc_io::drawing_model::Underlay::from_dxf_auto(&doc).0;
    let want = u.lines.len() + u.closed.iter().filter(|p| p.pts.len() >= 2).count() + u.arcs.len() + u.texts.iter().filter(|t| !t.text.trim().is_empty()).count();
    assert!(want > 0);
    let provider = ScriptedProvider::new(script(vec![
        tool("underlay_detail", json!({"title": "Detail from the plan", "id": 7, "offset": [100.0, 0.0]})),
        tool("underlay_detail", json!({"title": "Nothing", "id": 99})),
    ]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.set_attachments(vec![Arc::new(plan(7))], vec![]);
    turn(&mut s, &mut ed, "convert the attached plan to detail lines", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{results:?}");
    assert!(results[1].1, "an unknown attachment is refused: {results:?}");
    assert_eq!(count(&ed.model, "anno"), 0, "nothing reaches the live model before Apply");
    apply_and_check(&mut s, &mut ed);
    assert_eq!(count(&ed.model, "anno") as usize, want);
    ed.undo();
    assert_eq!(count(&ed.model, "anno"), 0, "one undo step");
}

/// The assistant's re-import is handed over through one process-wide slot.
static OFFER_SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn offer_slot() -> std::sync::MutexGuard<'static, ()> {
    let held = OFFER_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let _ = ddc_app::source_watch::take_offer();
    held
}

/// An IFC of `total` walls imported into a project, then rewritten by its author with `gone` of
/// them removed and two new ones: the project, the file and its folder.
fn changed_source(tag: &str, total: usize, gone: usize) -> (Editor, std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("ddc_reimport_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ifc = dir.join("arch.ifc");
    let (mut author, ..) = editor();
    let level = author.level;
    let row = |author: &mut Editor, i: usize| add_wall(author, level, (0.0, 3.0 * i as f64), (5.0, 3.0 * i as f64));
    let ids: Vec<i64> = (0..total).map(|i| row(&mut author, i)).collect();
    ddc_io::ifc::export_ifc_file(&author.model, &ifc, "arch.ifc", None).unwrap();
    let mut ed = Editor::new_in_memory().unwrap();
    ddc_io::ifc::import_ifc_path_ctl(&mut ed.model, &ifc, &ddc_io::job::Progress::new()).unwrap();
    ed.reload().unwrap();
    assert_eq!(count(&ed.model, "wall"), total as i64);
    author.model.delete_walls(&ids[..gone]).unwrap();
    author.reload().unwrap();
    row(&mut author, total + 6);
    row(&mut author, total + 7);
    ddc_io::ifc::export_ifc_file(&author.model, &ifc, "arch.ifc", None).unwrap();
    (ed, ifc, dir)
}

/// The window's frames until the re-import it was offered has said how it ended.
fn run_window(app: &mut ddc_app::shell::EditorApp) {
    let ctx = ddc_ui::theme::headless_ctx();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(180);
    app.ed.status = None;
    while app.ed.status.is_none() && std::time::Instant::now() < until {
        let _ = ctx.run(Default::default(), |c| ddc_app::source_watch::frame(app, c));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(app.ed.status.is_some(), "the re-import did not end");
}

fn items_on_card(s: &ddc_app::ai::session::UiSession) -> usize {
    s.plan().map_or(0, |p| p.items.len())
}

const WAITS: std::time::Duration = std::time::Duration::from_secs(60);

/// A session whose model asked to re-import with deletion, the turn over and the window not
/// yet run.
fn asked_to_delete(ed: &mut Editor) -> ddc_app::ai::session::UiSession {
    let call = json!({"title": "Update", "delete_removed": true});
    let provider = ScriptedProvider::new(script(vec![tool("source_reimport", call)]));
    let mut s = start(ed, cfg(provider.clone()));
    turn(&mut s, ed, "re-import and remove what is gone", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{results:?}");
    s
}

/// The model asks a re-import to delete: what left the file waits on the card for the person's
/// Apply, not before the re-import has landed, and the panel's own options stay.
#[test]
fn an_ai_reimport_deletes_nothing_before_the_person_applies() {
    use ddc_app::ai::ask_level::{auto_apply_ok, AskLevel};
    let _slot = offer_slot();
    let (mut ed, _, dir) = changed_source("ask", 24, 1);
    let mut s = asked_to_delete(&mut ed);
    assert!(!s.can_apply() && !auto_apply_ok(&s, &ed, AskLevel::JustDo), "the new elements are not there yet");
    let mut app = ddc_app::shell::EditorApp::new(ed, None, String::new());
    app.src.keep_removed = true;
    run_window(&mut app);
    assert_eq!(count(&app.ed.model, "wall"), 26, "the new walls arrive, the removed one waits");
    assert!(app.src.keep_removed && !app.src.allow_mass, "the panel keeps the person's options");
    assert!(s.wait_idle(&mut app.ed, WAITS));
    assert!(!auto_apply_ok(&s, &app.ed, AskLevel::Balanced), "a deletion waits for the person");
    assert!(auto_apply_ok(&s, &app.ed, AskLevel::JustDo), "a small one as any deletion");
    apply_and_check(&mut s, &mut app.ed);
    assert_eq!(count(&app.ed.model, "wall"), 25);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Deleting and new elements belong together: a re-import that fails takes the deletion off
/// the card.
#[test]
fn a_failed_ai_reimport_leaves_no_deletion_on_the_card() {
    let _slot = offer_slot();
    let (mut ed, ifc, dir) = changed_source("fail", 24, 1);
    let mut s = asked_to_delete(&mut ed);
    assert_eq!(items_on_card(&s), 1);
    std::fs::remove_file(&ifc).unwrap();
    let mut app = ddc_app::shell::EditorApp::new(ed, None, String::new());
    run_window(&mut app);
    assert!(s.wait_idle(&mut app.ed, WAITS));
    assert_eq!(items_on_card(&s), 0, "the deletion leaves with the re-import");
    assert_eq!(count(&app.ed.model, "wall"), 24);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Above the threshold the person is asked in every mode, "just do it" included.
#[test]
fn a_large_ai_reimport_deletion_is_asked_in_every_mode() {
    use ddc_app::ai::ask_level::{auto_apply_ok, AskLevel};
    let _slot = offer_slot();
    let (mut ed, _, dir) = changed_source("large", 120, 55);
    let mut s = asked_to_delete(&mut ed);
    let mut app = ddc_app::shell::EditorApp::new(ed, None, String::new());
    run_window(&mut app);
    assert!(s.wait_idle(&mut app.ed, WAITS));
    assert_eq!(items_on_card(&s), 1);
    assert!(!s.can_apply() && !auto_apply_ok(&s, &app.ed, AskLevel::JustDo));
    assert_eq!(count(&app.ed.model, "wall"), 122, "nothing is deleted");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A run without a window has nobody to read the file: nothing is queued and nothing starts.
#[test]
fn an_ai_reimport_without_a_window_is_refused() {
    let _slot = offer_slot();
    let (mut ed, _, dir) = changed_source("headless", 24, 1);
    let call = json!({"title": "Update", "delete_removed": true});
    let provider = ScriptedProvider::new(script(vec![tool("source_reimport", call)]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.set_run(false, Err(String::new()));
    turn(&mut s, &mut ed, "re-import and remove what is gone", Mode::Propose);
    let results = tool_results(&provider);
    assert!(results[0].1 && results[0].0.contains("window"), "{results:?}");
    assert_eq!(items_on_card(&s), 0);
    assert!(ddc_app::source_watch::take_offer().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// More than half of the source is gone: the model cannot grant itself the mass change.
#[test]
fn an_ai_reimport_cannot_allow_its_own_mass_change() {
    let _slot = offer_slot();
    let (mut ed, _, dir) = changed_source("mass", 24, 20);
    let call = json!({"title": "Update", "delete_removed": true, "allow_mass_change": true});
    let provider = ScriptedProvider::new(script(vec![tool("source_reimport", call)]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    turn(&mut s, &mut ed, "re-import whatever it takes", Mode::Propose);
    let results = tool_results(&provider);
    assert!(results[0].1 && results[0].0.contains("Origin panel"), "{results:?}");
    assert!(ddc_app::source_watch::take_offer().is_none(), "no re-import starts");
    assert_eq!(count(&ed.model, "wall"), 24);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Re-import of an IFC source through the assistant: the Origin panel's job gets the recorded
/// file and the options; another format or an unknown source is refused by name.
#[test]
fn an_ifc_source_is_reimported_as_the_origin_panel_does() {
    let _slot = offer_slot();
    let (mut ed, _, _) = editor();
    let dir = std::env::temp_dir().join(format!("ddc_reimport_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ifc = dir.join("arch.ifc");
    std::fs::write(&ifc, "ISO-10303-21;\nEND-ISO-10303-21;\n").unwrap();
    let row = |source: &str, path: &str, at: i64| {
        ed.model
            .sql()
            .execute(
                "INSERT INTO src_file(source,file_key,path,format,reader,reader_version,first_import,imported_at) VALUES (?1,?1,?2,'ifc','ifc','1',?3,?3)",
                rusqlite::params![source, path, at],
            )
            .unwrap();
    };
    row("arch.ifc", &ifc.to_string_lossy(), 2);
    row("site.dxf", "C:/nowhere/site.dxf", 1);
    let provider = ScriptedProvider::new(script(vec![
        tool("source_reimport", json!({"title": "Update", "delete_removed": true})),
        tool("source_reimport", json!({"title": "Site", "source": "site.dxf"})),
        tool("source_reimport", json!({"title": "Nope", "source": "nope.ifc"})),
    ]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    turn(&mut s, &mut ed, "re-import the architecture IFC", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{results:?}");
    assert!(results[1].1 && results[1].0.contains("IFC"), "{results:?}");
    assert!(results[2].1 && results[2].0.contains("arch.ifc"), "{results:?}");
    let o = ddc_app::source_watch::take_offer().expect("the re-import is handed to the Origin panel");
    assert_eq!((o.source.as_str(), o.path.as_path()), ("arch.ifc", ifc.as_path()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drawing with more lines than one draft item takes is converted in parts; Apply makes every
/// line in one undo step.
#[test]
fn a_big_drawing_becomes_detail_lines_in_parts_and_one_undo_step() {
    let (mut ed, _, _) = editor();
    let text = sample_plan_text(0);
    let at = text.find("\nENTITIES\n").unwrap();
    let cut = at + text[at..].find("\n0\nENDSEC\n").unwrap() + 1;
    let mut extra = String::new();
    for i in 0..450 {
        let y = 20_000 + i * 100;
        extra += &format!("0\nLINE\n8\n0\n10\n0.0\n20\n{y}.0\n30\n0.0\n11\n5000.0\n21\n{y}.0\n31\n0.0\n");
    }
    let big = format!("{}{}{}", &text[..cut], extra, &text[cut..]);
    let doc = ddc_io::dxf::read_bytes(big.as_bytes()).unwrap();
    let u = ddc_io::drawing_model::Underlay::from_dxf_auto(&doc).0;
    let want = u.lines.len() + u.closed.iter().filter(|p| p.pts.len() >= 2).count() + u.arcs.len() + u.texts.iter().filter(|t| !t.text.trim().is_empty()).count();
    assert!(want > 400, "{want}");
    let d = attach::from_bytes("big.dxf", big.into_bytes(), 9).unwrap();
    let provider = ScriptedProvider::new(script(vec![tool("underlay_detail", json!({"title": "Detail", "id": 9}))]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.set_attachments(vec![Arc::new(d)], vec![]);
    turn(&mut s, &mut ed, "convert the big plan to detail lines", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{results:?}");
    assert_eq!(parsed(&results[0].0)["items"], json!(want.div_ceil(ddc_ai::catalog::MAX_CREATE_ITEMS)), "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    assert_eq!(count(&ed.model, "anno") as usize, want);
    ed.undo();
    assert_eq!(count(&ed.model, "anno"), 0, "one undo step");
}

fn pairs(p: &[(i32, &str)]) -> String {
    p.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

/// Texts of every kind in a drawing of our own (mm): TEXT, MTEXT, a block attribute, a
/// dimension's text, an attribute of a block the file lacks, and a dimension with no picture.
fn drawing_of_texts() -> String {
    let text = |layer: &str, x: &str, y: &str, h: &str, value: &str| pairs(&[(8, layer), (10, x), (20, y), (40, h), (1, value)]);
    let attrib = |y: &str, value: &str| {
        pairs(&[(0, "ATTRIB"), (8, "A-TAGS"), (10, "4000"), (20, y), (40, "200"), (1, value), (2, "MARK"), (70, "0"), (0, "SEQEND")])
    };
    let insert = |block: &str| pairs(&[(0, "INSERT"), (8, "A-TAGS"), (66, "1"), (2, block), (10, "4000"), (20, "0")]);
    let block = |name: &str, body: String| {
        pairs(&[(0, "BLOCK"), (8, "0"), (2, name), (70, "0"), (10, "0"), (20, "0")]) + &body + &pairs(&[(0, "ENDBLK")])
    };
    pairs(&[(0, "SECTION"), (2, "HEADER"), (9, "$INSUNITS"), (70, "4"), (0, "ENDSEC"), (0, "SECTION"), (2, "BLOCKS")])
        + &block("TAG", pairs(&[(0, "LINE"), (8, "0"), (10, "0"), (20, "0"), (11, "100"), (21, "0")]))
        + &block("*D1", pairs(&[(0, "MTEXT")]) + &text("0", "500", "600", "180", "3000"))
        + &pairs(&[(0, "ENDSEC"), (0, "SECTION"), (2, "ENTITIES"), (0, "TEXT")])
        + &text("A-TEXT", "1000", "2000", "250", "Hall")
        + &pairs(&[(50, "30"), (0, "MTEXT")])
        + &text("A-NOTES", "2000", "3000", "300", "Line one\\PLine two")
        + &insert("TAG")
        + &attrib("5000", "D-12")
        + &insert("NOT-THERE")
        + &attrib("6000", "D-13")
        + &pairs(&[(0, "DIMENSION"), (8, "A-DIMS"), (2, "*D1"), (0, "DIMENSION"), (8, "A-DIMS"), (0, "ENDSEC"), (0, "EOF")])
}

/// No text of a drawing is left out in silence: each becomes a detail note with its place, height
/// and rotation, and what detail items cannot hold is counted and named in the reply.
#[test]
fn the_texts_of_a_drawing_become_notes_and_the_rest_is_named() {
    let (mut ed, _, _) = editor();
    let d = attach::from_bytes("texts.dxf", drawing_of_texts().into_bytes(), 5).unwrap();
    let provider = ScriptedProvider::new(script(vec![tool("underlay_detail", json!({"title": "Detail", "id": 5}))]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.set_attachments(vec![Arc::new(d)], vec![]);
    turn(&mut s, &mut ed, "convert the attached drawing to detail", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{results:?}");
    let lost = parsed(&results[0].0)["not_kept"].as_str().unwrap_or_default().to_string();
    for named in ["A-TEXT (1)", "A-NOTES (1)", "DIMENSION: 1", "INSERT (block not in the file): 1"] {
        assert!(lost.contains(named), "{named}: {lost}");
    }
    apply_and_check(&mut s, &mut ed);
    let notes: Vec<(String, f64, f64, f64, f64)> = ed
        .model
        .annos(ddc_model::AnnoView::Plan(ed.level))
        .unwrap()
        .into_iter()
        .filter_map(|a| match a.shape {
            ddc_model::AnnoShape::Text(n) => Some((n.text, n.pos.0, n.pos.1, n.rot_deg, a.text.height_mm)),
            _ => None,
        })
        .collect();
    let mut said: Vec<&str> = notes.iter().map(|n| n.0.as_str()).collect();
    said.sort_unstable();
    assert_eq!(said, ["3000", "D-12", "D-13", "Hall", "Line one\nLine two"], "{notes:?}");
    let scale = ed.model.anno_scale(ddc_model::AnnoView::Plan(ed.level)).unwrap();
    let hall = notes.iter().find(|n| n.0 == "Hall").unwrap();
    assert!((hall.3 - 30.0).abs() < 1e-6 && (hall.4 * scale / 1000.0 - 0.25).abs() < 1e-6, "{hall:?}");
    // the drawing places the baseline, the note its top: one text height apart, along the turn
    let away = (hall.1 - 1.0).hypot(hall.2 - 2.0);
    assert!(away <= 0.25 + 1e-6, "{hall:?}");
}
