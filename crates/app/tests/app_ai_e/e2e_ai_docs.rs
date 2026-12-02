// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `read_pdf` and `fetch_url` end to end: page texts of an attached PDF, and the internet
//! setting that gates the web tool (unanswered asks, off refuses, on still refuses a local host).

use crate::e2e_ai_common::*;
use ddc_app::ai::attach;
use ddc_app::editor::Editor;
use ddc_ai::fake::ScriptedProvider;
use ddc_ai::Mode;
use serde_json::json;
use std::io::Write;
use std::sync::Arc;

/// Two pages, one line of text each.
fn two_page_pdf() -> Vec<u8> {
    let stream = |t: &str| format!("BT /F1 12 Tf 60 700 Td ({t}) Tj ET");
    let (s1, s2) = (stream("Concrete C30/37 page one"), stream("Rebar B500B page two"));
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 595 842] >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{s1}\nendstream", s1.len()),
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{s2}\nendstream", s2.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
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
fn read_pdf_gives_each_page_its_own_text() {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let provider = ScriptedProvider::new(script(vec![
        tool("read_pdf", json!({"id": 5})),
        tool("read_pdf", json!({"id": 5, "pages": 2})),
        tool("read_pdf", json!({"id": 5, "pages": 3})),
        tool("read_pdf", json!({})),
    ]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    s.set_attachments(vec![Arc::new(attach::from_bytes("spec.pdf", two_page_pdf(), 5).unwrap())], vec![]);
    turn(&mut s, &mut ed, "which concrete and rebar?", Mode::Propose);
    let r = tool_results(&provider);
    let all = parsed(&r[0].0);
    assert_eq!(all["source"], json!("spec.pdf"));
    assert_eq!(all["pages_total"], json!(2));
    assert!(all["p1"].as_str().unwrap().contains("Concrete C30/37"), "{all}");
    assert!(all["p2"].as_str().unwrap().contains("Rebar B500B"), "{all}");
    assert!(!all["p1"].as_str().unwrap().contains("Rebar"), "{all}");
    let two = parsed(&r[1].0);
    assert!(two["p2"].as_str().unwrap().contains("Rebar") && two.get("p1").is_none(), "{two}");
    assert!(r[2].1 && r[3].1, "page past the end and no source are errors: {r:?}");
}

#[test]
fn fetch_url_asks_until_allowed_and_never_reaches_local_hosts() {
    for (setting, wants) in [(None, "not answered"), (Some("0"), "turned off"), (Some("1"), "local or private")] {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        if let Some(v) = setting {
            ed.model.set_ai_policy("egress.web", v).unwrap();
        }
        let provider = ScriptedProvider::new(script(vec![tool("fetch_url", json!({"url": "http://127.0.0.1:9/x"}))]));
        let mut s = start(&mut ed, cfg(provider.clone()));
        turn(&mut s, &mut ed, "read the norm online", Mode::Propose);
        let r = tool_results(&provider);
        assert!(r[0].1 && r[0].0.contains(wants), "{setting:?}: {r:?}");
    }
}
