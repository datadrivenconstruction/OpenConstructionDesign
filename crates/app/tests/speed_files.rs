// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway speed probe: save, autosave, open, export.
mod speed_common;
use speed_common::*;

#[test]
#[ignore = "speed probe"]
fn speed_files() {
    let mut ed = model(true);
    let dir = std::env::temp_dir().join(format!("speed_probe_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let work = ed.project.work_path().unwrap().to_path_buf();
    let out = dir.join("out.ddc");
    row("save_in_background", |_| {
        timed(|| ddc_model::save_project_file(&work, &out, &mut |_, _| Ok(())).unwrap())
    });
    println!("INFO file_mb={:.1}", std::fs::metadata(&out).unwrap().len() as f64 / 1e6);
    let snap = dir.join("auto.ddc");
    row("autosave_in_background", |_| {
        timed(|| ddc_model::autosave_file(&work, &snap, 3).unwrap())
    });
    row("open_read_file", |i| {
        let w = dir.join(format!("work{i}.ddc"));
        timed(|| ddc_model::open_project_copy(&out, &w, false, &mut |_, _| Ok(())).unwrap())
    });
    row("open_fill_editor", |_| timed(|| ed.reload().unwrap()));
    row("export_ifc", |_| timed(|| ddc_io::ifc::export_ifc(&ed.model).unwrap().len()));
    let _ = std::fs::remove_dir_all(&dir);
}
