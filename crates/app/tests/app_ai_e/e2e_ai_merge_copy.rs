// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant merges a colleague's copy with no shared history: `merge_copy` opens the merge
//! window with its picks, the person presses Apply, one undo step takes the merge back.

use crate::e2e_ai_common as ai;
use crate::e2e_common as ec;

use std::path::PathBuf;

use ddc_app::collab::WinProbe;
use ddc_app::editor::Editor;
use ddc_model::source::Pick;
use ddc_model::{LayerSpec, Model, WallSpec};
use serde_json::json;

fn wall(y: f64, level: i64, t: i64) -> WallSpec {
    WallSpec {
        a: (0.0, y),
        b: (5.0, y),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: t,
        offset0: None,
    }
}

/// Off Windows the assistant reads files only from the project folder or home.
fn dir() -> PathBuf {
    let root = if cfg!(windows) {
        std::env::temp_dir()
    } else {
        std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from)
    };
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = root.join(format!("ddc_e2e_merge_copy_{}_{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn axis_b(m: &Model, id: i64) -> Option<(f64, f64)> {
    m.sql()
        .query_row("SELECT bx, by FROM wall WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok()
}

#[test]
fn merge_copy_stress_x20() {
    for _ in 0..20 {
        the_assistant_offers_a_no_history_copy_and_apply_is_one_undo_step();
    }
}

#[test]
fn the_assistant_offers_a_no_history_copy_and_apply_is_one_undo_step() {
    let d = dir();
    let (mine_path, theirs_path) = (d.join("mine.ddc"), d.join("theirs.ddc"));
    let _ = std::fs::remove_file(&mine_path);
    let _ = std::fs::remove_file(&theirs_path);
    let mut mine = Model::open(mine_path.to_str().unwrap()).unwrap();
    let level = mine.add_level("L1", 0.0).unwrap();
    let layer = |t: f64| vec![LayerSpec { material: "brick".into(), thickness: t }];
    let thin = mine.add_wall_type("thin", &layer(0.1)).unwrap();
    let thick = mine.add_wall_type("thick", &layer(0.3)).unwrap();
    let walls = [0.0, 20.0, 40.0].map(|y| mine.add_wall(&wall(y, level, thin)).unwrap());
    for w in walls {
        mine.ensure_element_key("wall", w).unwrap();
    }
    mine.snapshot_to(&theirs_path).unwrap();
    // the copy came another way: another project tag and no journal
    {
        let db = rusqlite::Connection::open(&theirs_path).unwrap();
        db.execute_batch("UPDATE meta SET value=value+1 WHERE key='project_uid'; DELETE FROM op;").unwrap();
    }
    let mut theirs = Model::open(theirs_path.to_str().unwrap()).unwrap();
    mine.set_wall_type(walls[0], thick).unwrap();
    theirs.set_wall_axis(walls[0], (0.0, 0.0), (7.0, 0.0)).unwrap();
    theirs.add_wall(&wall(60.0, level, thin)).unwrap();
    theirs.delete_wall(walls[2]).unwrap();
    drop(theirs);

    let mut ed = Editor::new_in_memory().unwrap();
    ed.replace_model(mine).unwrap();
    let before = ai::live_hash(&ed.model);
    let n_walls = ec::count(&ed.model, "wall");
    let path = theirs_path.to_string_lossy().into_owned();
    let el = format!("wall:{}", walls[0]);
    let (s, p) = ai::run(
        &mut ed,
        vec![ai::tool("merge_copy", json!({"text": "merge the colleague's copy", "path": path, "picks": [{"element": el, "pick": "theirs"}]}))],
    );
    let r = ai::tool_results(&p);
    assert!(r.len() == 1 && !r[0].1, "{r:?}");
    let out = ai::parsed(&r[0].0);
    assert_eq!(out["matched_by"], "global_id", "{out}");
    assert_eq!(out["deleted"], 0, "no common history: a deletion there is not detected");
    assert_eq!(out["status"], "awaiting_confirmation");
    assert_eq!(ai::live_hash(&ed.model), before, "the tool itself changes nothing");
    drop(s);

    let mut a = ddc_app::shell::EditorApp::new(ed, None, "test".into());
    let ctx = ddc_ui::theme::headless_ctx();
    let mut shown = None;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while std::time::Instant::now() < deadline {
        let _ = ctx.run(egui::RawInput::default(), |c| ddc_app::collab::frame(&mut a, c));
        let (m, _) = ddc_app::collab::probe(&a);
        if !matches!(m, WinProbe::Working | WinProbe::Closed) {
            shown = Some(m);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    match shown {
        Some(WinProbe::Shown { source, count }) => {
            assert_eq!(source.file_name(), theirs_path.file_name());
            assert_eq!(count, 1, "only the wall both copies changed");
        }
        other => panic!("merge window: {other:?}"),
    }
    assert_eq!(
        ddc_app::collab::merge_picks(&a),
        [("wall".to_string(), walls[0], Pick::Theirs)],
        "the window opens with the assistant's pick"
    );
    assert_eq!(ai::live_hash(&a.ed.model), before, "opening the window is not an edit");

    assert!(ddc_app::collab::press_merge_apply(&mut a), "Apply merges and closes the window");
    assert_eq!(ddc_app::collab::probe(&a).0, WinProbe::Closed);
    assert_eq!(ec::count(&a.ed.model, "wall"), n_walls + 1, "the new wall added, the one deleted there kept");
    assert_eq!(axis_b(&a.ed.model, walls[0]), Some((7.0, 0.0)), "their side of the conflict");
    assert!(axis_b(&a.ed.model, walls[2]).is_some());
    a.ed.undo();
    assert_eq!(ai::live_hash(&a.ed.model), before, "one undo step takes the whole merge back");
    let _ = std::fs::remove_dir_all(&d);
}

/// A newer program let this one read on: the file still must not be taken as a second one.
fn claim_newer(p: &std::path::Path) -> String {
    let (next, own) = (ddc_model::SCHEMA_VERSION + 1, ddc_model::SCHEMA_VERSION);
    let db = rusqlite::Connection::open(p).unwrap();
    db.execute_batch(&format!(
        "INSERT OR REPLACE INTO meta(key, value) VALUES
         ('schema_version', {next}), ('min_reader', {own}), ('min_reader_for', {next})"
    ))
    .unwrap();
    format!("version {next} is newer than supported {own}")
}

fn refused(p: &ddc_ai::fake::ScriptedProvider, why: &str) {
    let r = ai::tool_results(p);
    assert!(r.len() == 1 && r[0].1 && r[0].0.contains(why), "{r:?}");
}

#[test]
fn the_assistant_does_not_merge_a_copy_of_a_newer_format() {
    let d = dir();
    let mut ed = ai::walls();
    let theirs = d.join("theirs.ddc");
    ed.model.snapshot_to(&theirs).unwrap();
    let why = claim_newer(&theirs);
    let before = ai::live_hash(&ed.model);
    let args = json!({"text": "merge the copy", "path": theirs.to_string_lossy()});
    let (_s, p) = ai::run(&mut ed, vec![ai::tool("merge_copy", args)]);
    refused(&p, &why);
    assert_eq!(ai::live_hash(&ed.model), before);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_assistant_does_not_copy_types_from_a_newer_format() {
    let d = dir();
    let mut ed = ai::walls();
    let src = Editor::new_in_memory().unwrap();
    let path = d.join("types.ddc");
    src.model.snapshot_to(&path).unwrap();
    let why = claim_newer(&path);
    let args = json!({"title": "Copy", "path": path.to_string_lossy(), "names": ["W"]});
    let (_s, p) = ai::run(&mut ed, vec![ai::tool("copy_types_from", args)]);
    refused(&p, &why);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_assistant_does_not_compare_a_version_of_a_newer_format() {
    use ddc_model::versions::{record, Keep};
    let d = dir();
    let mut ed = ai::walls();
    let project = d.join("house.ddc");
    ed.model.save_project_to(&project, &mut |_, _| Ok(())).unwrap();
    let v = record(&project, 1_800_000_000_000, &Keep::default()).unwrap().added.unwrap();
    let why = claim_newer(&v.path);
    let provider = ddc_ai::fake::ScriptedProvider::new(ai::script(vec![ai::tool(
        "compare_versions",
        json!({"from": v.at_ms}),
    )]));
    let mut s = ai::start(&mut ed, ai::cfg(provider.clone()));
    let mut view = ai::view_of(&ed);
    view.project = Some(project);
    s.send_turn(&mut ed, "go".into(), view, ddc_ai::Mode::Propose).unwrap();
    assert!(s.wait_idle(&mut ed, std::time::Duration::from_secs(120)));
    refused(&provider, &why);
    let _ = std::fs::remove_dir_all(&d);
}
