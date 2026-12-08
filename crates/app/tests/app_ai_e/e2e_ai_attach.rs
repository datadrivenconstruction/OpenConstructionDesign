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
    assert_eq!(traced["changes"]["created"], json!(5), "4 outer walls and a partition: {traced}");
    assert_eq!(count(&ed.model, "wall"), 0, "nothing reaches the live model before Apply");

    apply_and_check(&mut s, &mut ed);
    assert_eq!(count(&ed.model, "wall"), 5);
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
