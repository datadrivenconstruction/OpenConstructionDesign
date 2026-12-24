// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a person and a script see of a model far from the origin: through the app's own doors.

use crate::editor::Editor;
use crate::shell::EditorApp;
use ddc_model::{LayerSpec, Model, WallSpec};
use ddc_ui::notify::Level;

/// A wall 5000 km out on a second storey; the first storey stays open and empty.
fn far_upstairs(m: &mut Model) {
    let layer = [LayerSpec {
        material: "c".into(),
        thickness: 0.2,
    }];
    let wall_type = m.add_wall_type("W far", &layer).unwrap();
    let level = m.add_level("Far storey", 3.0).unwrap();
    for (a, b) in [
        ((5_000_000.0, 5_000_000.0), (5_000_005.0, 5_000_000.0)),
        // the opposite wall keeps the scene origin at zero: one origin cannot serve both
        ((-5_000_000.0, -5_000_000.0), (-5_000_000.0, -4_999_995.0)),
        ((0.0, 0.0), (5.0, 0.0)),
    ] {
        m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
            .unwrap();
    }
}

/// The fixture the warning tests had before the origin followed the model. The note said
/// "5000 km" for it then; now the wall is drawn about its own origin and there is no note.
#[test]
fn a_single_wall_5000_km_out_no_longer_warns() {
    let mut ed = Editor::new_in_memory().unwrap();
    let layer = [LayerSpec { material: "c".into(), thickness: 0.2 }];
    let wall_type = ed.model.add_wall_type("W far", &layer).unwrap();
    let level = ed.model.add_level("Far storey", 3.0).unwrap();
    let (a, b) = ((5_000_000.0, 5_000_000.0), (5_000_005.0, 5_000_000.0));
    ed.model
        .add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    ed.reload().unwrap();
    assert_eq!((ed.plan_origin.x, ed.plan_origin.y), (5_000_000.0, 5_000_000.0));
    let mut app = app(ed);
    crate::project_ui::after_swap(&mut app);
    assert_eq!(warnings(&app), Vec::<String>::new());
}

fn app(ed: Editor) -> EditorApp {
    EditorApp::new(ed, None, "test".into())
}

fn warnings(a: &EditorApp) -> Vec<String> {
    a.sh.toasts
        .history
        .iter()
        .filter(|(level, text)| *level == Level::Warning && text.contains("from the origin"))
        .map(|(_, text)| text.clone())
        .collect()
}

#[test]
fn opening_a_model_with_a_far_wall_on_another_storey_warns() {
    let mut ed = Editor::new_in_memory().unwrap();
    far_upstairs(&mut ed.model);
    ed.reload().unwrap();
    let mut a = app(ed);
    crate::project_ui::after_swap(&mut a);
    let w = warnings(&a);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("5000 km"), "{w:?}");
}

#[test]
fn a_far_mesh_imported_into_the_open_project_warns() {
    let dir = std::env::temp_dir().join(format!("ddc-far-mesh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let obj = dir.join("far.obj");
    std::fs::write(
        &obj,
        // two bodies this far apart read as millimetres, so the file is written in them
        "v 5000000000 5000000000 0\nv 5000001000 5000000000 0\nv 5000000000 5000001000 0\nf 1 2 3\n\
         o other\nv -5000000000 -5000000000 0\nv -4999999000 -5000000000 0\nv -5000000000 -4999999000 0\nf 4 5 6\n\
         o near\nv 0 0 0\nv 1000 0 0\nv 0 1000 0\nf 7 8 9\n",
    )
    .unwrap();
    let mut a = app(Editor::new_in_memory().unwrap());
    crate::bigfile::start(&mut a, obj);
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let t = web_time::Instant::now();
    while a.big.busy() {
        assert!(t.elapsed().as_secs() < 60, "the import never ended");
        let _ = ctx.run(egui::RawInput::default(), |c| crate::bigfile::frame(&mut a, c));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(a.ed.undo_len() > 0, "nothing imported: {:?}", a.ed.status);
    let w = warnings(&a);
    assert_eq!(w.len(), 1, "{w:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_headless_report_lists_the_warning_as_table_id_problem() {
    let dir = std::env::temp_dir().join(format!("ddc-far-rep-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (file, rep) = (dir.join("far.ddc"), dir.join("rep.json"));
    let _ = std::fs::remove_file(&file);
    let mut m = Model::open(file.to_str().unwrap()).unwrap();
    far_upstairs(&mut m);
    drop(m);
    let argv: Vec<String> = [
        "ddc-app",
        "--file",
        file.to_str().unwrap(),
        "--report-json",
        rep.to_str().unwrap(),
    ]
    .map(String::from)
    .to_vec();
    let args = crate::headless_file::parse(&argv).unwrap().unwrap();
    let code = crate::headless_file::run(&args, &mut |_, _| Ok(serde_json::Value::Null));
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&rep).unwrap()).unwrap();
    assert_eq!(code, 0, "{v}");
    let found = v["warnings"].as_array().unwrap().iter().any(|w| {
        w["table"] == "model"
            && w["id"] == 0
            && w["problem"].as_str().is_some_and(|p| p.contains("5000 km"))
    });
    assert!(found, "{v}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_single_far_building_is_drawn_about_its_own_origin_without_a_notice() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wall_type) = (ed.level, ed.types[0].id);
    let (a, b) = ((500_000.0, 5_800_000.0), (500_006.0, 5_800_000.0));
    ed.model
        .add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    ed.reload().unwrap();
    assert_eq!((ed.plan_origin.x, ed.plan_origin.y), (500_000.0, 5_800_000.0));
    let scene = ed.scene();
    let mut points = scene.meshes.iter().flat_map(|m| m.positions.iter()).peekable();
    assert!(points.peek().is_some());
    assert!(points.all(|p| p[0].abs() < 100.0 && p[1].abs() < 100.0));
    assert_eq!(crate::far_note::text(&ed, ddc_ui::i18n::Lang::En), None);
}
