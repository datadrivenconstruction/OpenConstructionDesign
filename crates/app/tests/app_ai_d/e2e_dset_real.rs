// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The drawing set on real, large models through the assistant's tools: a generated office tower,
//! a residential section, a school, a mixed-use podium with basements and an imported IFC
//! building. Every sheet is composed as the canvas draws it, timed, and checked: no view empty or
//! off the sheet, no two views or texts on each other, cut walls hatched on plans and sections.
//! With `DDC_SHEETS_OUT` set, each set is written there as a PDF with one JSON line per sheet.

use crate::e2e_ai_common::*;

use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::Mode;
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_app::sheet_view::{check_doc_set, compose_doc, doc_pdf};
use ddc_io::sheets::{Mark, PlacedKind};
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

/// A large generated building takes minutes in a debug build.
const LONG: Duration = Duration::from_secs(1800);
/// One sheet composed as the canvas draws it, in a debug build as well.
const SHEET_BUDGET_MS: u128 = 10_000;
/// The same for the five thousand members of the lattice tower in an unoptimized build.
const TOWER_BUDGET_MS: u128 = if cfg!(debug_assertions) { 45_000 } else { SHEET_BUDGET_MS };

fn long_run(ed: &mut Editor, tools: Vec<Script>) -> (UiSession, std::sync::Arc<ScriptedProvider>) {
    let p = ScriptedProvider::new(script(tools));
    let mut s = start(ed, cfg(p.clone()));
    let view = view_of(ed);
    s.send_turn(ed, "go".to_string(), view, Mode::Propose).unwrap();
    assert!(s.wait_idle(ed, LONG), "the turn did not finish: {}", s.idle_report());
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    (s, p)
}

/// Apply as the card offers it, without the undo round trip of `apply_and_check`.
fn apply(s: &mut UiSession, ed: &mut Editor) {
    if !plan_of(s).unreviewed.is_empty() || s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(ed, LONG));
    }
    if !s.can_apply() {
        s.allow_large(true);
        assert!(s.wait_idle(ed, LONG));
    }
    assert!(s.can_apply(), "cannot apply: {:?}", plan_of(s).issues);
    s.apply(ed).unwrap();
    assert!(s.wait_idle(ed, LONG), "{}", s.idle_report());
}

fn generated(spec: J) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let (mut s, _) = long_run(&mut ed, vec![tool("generate_project", json!({"title": "Building", "spec": spec}))]);
    apply(&mut s, &mut ed);
    ed
}

fn out_dir() -> Option<std::path::PathBuf> {
    let d = std::path::PathBuf::from(std::env::var_os("DDC_SHEETS_OUT")?);
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

/// The set made by `create_drawing_set` and applied; then every sheet timed and checked.
fn audit(label: &str, mut ed: Editor) {
    let elements: i64 = ["wall", "slab", "opening", "room", "column", "beam", "curtain_wall", "stair"]
        .iter()
        .map(|t| ed.model.sql().query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap_or(0))
        .sum();
    let t = Instant::now();
    let (mut s, p) = long_run(&mut ed, vec![tool("create_drawing_set", json!({"title": "Drawings", "language": "en"}))]);
    let draft_ms = t.elapsed().as_millis();
    apply(&mut s, &mut ed);
    let set_ms = t.elapsed().as_millis();
    drop(s);
    let reply = tool_results(&p)[0].0.clone();

    let order: Vec<i64> = ed.model.sheets().unwrap().into_iter().map(|s| s.0).collect();
    let mut ids: Vec<i64> = ed.model.drawing_set_sheets().unwrap().into_iter().map(|s| s.0).collect();
    ids.sort_by_key(|id| order.iter().position(|o| o == id));
    let mut bad: Vec<String> = vec![];
    let mut lines: Vec<J> = vec![];
    if ids.len() < 3 {
        bad.push(format!("{} sheets: {reply}", ids.len()));
    }
    for (k, &id) in ids.iter().enumerate() {
        let sh = ed.model.sheet(id).unwrap();
        let key = sh.fields.get("dset").cloned().unwrap_or_default();
        let name = format!("{} {} [{key}]", sh.number, sh.name);
        let t = Instant::now();
        let c = compose_doc(&ed, id).unwrap();
        let ms = t.elapsed().as_millis();
        eprintln!("DSET_REAL {label} {name}: {ms} ms");
        let rep = check_doc_set(&ed, &[id]).unwrap();
        let (w, h) = (c.drawing.width, c.drawing.height);
        let mut views = vec![];
        let mut vp = 0usize;
        for pl in &c.placed {
            if let PlacedKind::Viewport(_) = pl.kind {
                let n = c.drawing.marks.iter().filter(|(v, _)| *v == Some(vp)).count();
                if n == 0 {
                    bad.push(format!("{label} {name}: view {} draws nothing", vp + 1));
                }
                views.push(json!({"marks": n, "scale": pl.scale, "rect": pl.rect}));
                vp += 1;
            }
        }
        let mut off = 0;
        for (_, mk) in &c.drawing.marks {
            let pts: Vec<[f64; 2]> = match mk {
                Mark::Line { .. } | Mark::Arc { .. } => mk.stroke_points(0.05),
                Mark::Fill { rings, .. } => rings.iter().flatten().copied().collect(),
                Mark::Text { pos, .. } => vec![*pos],
            };
            if pts.iter().any(|p| p[0] < -0.5 || p[1] < -0.5 || p[0] > w + 0.5 || p[1] > h + 0.5) {
                off += 1;
            }
        }
        // from 1:200 on cut walls are filled, not hatched; a roof plan cuts no wall
        let fine = c.placed.iter().all(|p| p.scale < 200.0);
        let cut = fine && !(label == "ifc_architecture" && key == "plan:1") && (key.starts_with("section") || (key.starts_with("plan:") && !sh.name.contains("Roof")));
        let mut note = |ok: bool, what: String| {
            if !ok {
                bad.push(format!("{label} {name}: {what}"));
            }
        };
        let budget = if label == "lattice_tower" { TOWER_BUDGET_MS } else { SHEET_BUDGET_MS };
        note(ms <= budget, format!("composed in {ms} ms"));
        note(off == 0, format!("{off} marks off the {w} x {h} sheet"));
        note(c.warnings.is_empty(), format!("warnings {:?}", c.warnings));
        note(rep.outside.is_empty(), format!("outside {:?}", rep.outside));
        note(rep.overlaps.is_empty(), format!("overlaps {:?}", rep.overlaps));
        note(rep.tag_overlaps == 0, format!("{} tag overlaps {:?}", rep.tag_overlaps, rep.tag_pairs));
        note(rep.text_overlaps == 0, format!("{} text overlaps {:?}", rep.text_overlaps, rep.text_pairs));
        note(rep.bubble_hits == 0, format!("{} bubble hits {:?}", rep.bubble_hits, rep.bubble_pairs));
        note(!cut || rep.hatches > 0, "no hatch on a cut view".into());
        lines.push(json!({
            "model": label, "n": k + 1, "sheet": name, "ms": ms, "paper": [w, h], "views": views,
            "schedules": rep.schedules, "marks": c.drawing.marks.len(), "texts": rep.texts.len(),
            "hatches": rep.hatches, "tag_overlaps": rep.tag_overlaps, "text_overlaps": rep.text_overlaps,
            "bubble_hits": rep.bubble_hits, "off": off, "warnings": c.warnings,
        }));
    }
    // the same sheets again, each after one wall moved its height: what an edit costs on screen
    let wall: Option<(i64, f64)> = ed.model.sql().query_row("SELECT id, height FROM wall ORDER BY id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).ok();
    if let Some((w, h)) = wall {
        let set = |m: &ddc_model::Model, h: f64| m.sql().execute("UPDATE wall SET height = ?2 WHERE id = ?1", (w, h)).unwrap();
        for (k, &id) in ids.iter().enumerate() {
            set(&ed.model, if k % 2 == 0 { h + 0.01 } else { h });
            let t = Instant::now();
            compose_doc(&ed, id).unwrap();
            lines[k]["edit_ms"] = json!(t.elapsed().as_millis());
        }
        set(&ed.model, h);
    }
    let head = json!({"model": label, "elements": elements, "sheets": ids.len(), "draft_ms": draft_ms, "set_ms": set_ms, "reply": reply});
    eprintln!("DSET_REAL {head}");
    for l in &lines {
        eprintln!("DSET_REAL {l}");
    }
    if let Some(d) = out_dir() {
        let text: Vec<String> = std::iter::once(&head).chain(&lines).map(J::to_string).collect();
        std::fs::write(d.join(format!("{label}.jsonl")), text.join("\n") + "\n").unwrap();
        if !ids.is_empty() {
            match doc_pdf(&ed, &ids) {
                Ok(b) => std::fs::write(d.join(format!("{label}.pdf")), b).unwrap(),
                Err(e) => bad.push(format!("{label}: pdf {e}")),
            }
        }
    }
    assert!(bad.is_empty(), "{label}: {} problems in {} sheets:\n{}", bad.len(), ids.len(), bad.join("\n"));
}

fn office_tower() -> Editor {
    generated(json!({
        "typology": "office",
        "floors": 12,
        "footprint": {"polygon": [[0, 0], [45, 0], [45, 45], [0, 45]]},
        "lifts": 4,
        "design": {"facade": "curtain"}
    }))
}

#[test]
fn dset_real_office_tower() {
    audit("office_tower", office_tower());
}

/// FNV-1a of every mark in drawing order, each number to its last bit.
fn marks_hash(c: &ddc_io::sheets::Composed) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in format!("{:?}", c.drawing.marks).bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The section sheets of the tower: time and stages of the first drawing, of the same sheet again
/// and of one after an edit, and the same marks on one and on eight threads.
#[test]
#[ignore = "heavy, alone on the machine: perf.yml with sections=true"]
fn section_sheet_times_of_the_tower() {
    let mut ed = office_tower();
    let (mut s, _) = long_run(&mut ed, vec![tool("create_drawing_set", json!({"title": "Drawings", "language": "en"}))]);
    apply(&mut s, &mut ed);
    drop(s);
    let (wall, h): (i64, f64) = ed.model.sql().query_row("SELECT id, height FROM wall ORDER BY id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let edit = |ed: &Editor, h: f64| ed.model.sql().execute("UPDATE wall SET height = ?2 WHERE id = ?1", (wall, h)).unwrap();
    let sheets: Vec<(i64, String)> = ed
        .model
        .sheets()
        .unwrap()
        .into_iter()
        .filter(|(_, s)| s.fields.get("dset").is_some_and(|k| k.starts_with("section")))
        .map(|(id, s)| (id, s.number))
        .collect();
    assert!(!sheets.is_empty(), "the set has no section");
    let mut bad: Vec<String> = vec![];
    for (id, number) in &sheets {
        let mut same = |a: &str, b: String, what: &str| {
            if a != b {
                bad.push(format!("{number} {what}: {a} became {b}"));
            }
        };
        let draw = |what: &str| {
            let t = Instant::now();
            let (c, laps) = ddc_model::perf::scoped(|| compose_doc(&ed, *id).unwrap());
            let ms = t.elapsed().as_millis();
            let hash = marks_hash(&c);
            let laps: Vec<String> = laps.iter().map(|l| format!("{} {:.0} ms x{}", l.name, l.ms, l.calls)).collect();
            eprintln!("SECTION-TIME {number} {what} {ms} ms, {} marks {hash}; {}", c.drawing.marks.len(), laps.join(", "));
            hash
        };
        let first = draw("first");
        same(&first, draw("again"), "again");
        edit(&ed, h + 0.01);
        let edited = draw("edited");
        for n in [1, 8] {
            // the write drops what was kept, the model stays the same
            edit(&ed, h + 0.01);
            let what = if n == 1 { "one thread" } else { "eight threads" };
            same(&edited, ddc_geom::layered::on_threads(n, || draw(what)), what);
        }
        edit(&ed, h);
        same(&first, draw("back"), "the edit taken back");
    }
    assert!(bad.is_empty(), "{}", bad.join("; "));
}

#[test]
fn dset_real_residential_section() {
    audit("residential", generated(json!({"typology": "apartment_section", "floors": 16})));
}

#[test]
fn dset_real_school() {
    audit("school", generated(json!({"typology": "school", "floors": 3})));
}

#[test]
fn dset_real_podium_with_basements() {
    audit("podium", generated(json!({"typology": "mixed_use_podium"})));
}

#[test]
fn dset_real_house() {
    audit("house", generated(json!({"typology": "house", "floors": 2})));
}

/// A 300 m lattice tower of steel members on one level.
#[test]
fn dset_real_lattice_tower() {
    let g = ddc_gen::registry().iter().find(|g| g.id() == "steel_frame").unwrap();
    let spec = json!({"kind": "lattice_tower_300", "pattern": "x", "tower_height": 300, "base_width": 125,
                      "platform_1": 57, "platform_2": 115, "platform_3": 276, "detail": 3});
    let ddc_gen::GenOut::Steel { frame, .. } = g.build(&spec, 1).unwrap() else { panic!("not steel") };
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    ed.model.add_steel_frame(level, &frame).unwrap();
    ed.reload().unwrap();
    audit("lattice_tower", ed);
}

#[test]
fn dset_real_imported_ifc() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../io/tests/data/ifc_samples/building-architecture.ifc");
    let text = std::fs::read(path).unwrap();
    let mut ed = Editor::new_in_memory().unwrap();
    ddc_io::ifc::import_ifc(&mut ed.model, &text).unwrap();
    ed.reload().unwrap();
    audit("ifc_architecture", ed);
}
