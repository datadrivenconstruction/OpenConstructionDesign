// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lines that still cast plan coordinates between the f64 model and the f32 scene without the
//! scene origin, per file. The numbers only go down: convert through `SceneOrigin` instead.

use std::collections::BTreeMap;
use std::path::Path;

const PATTERNS: [&str; 11] = [
    ".x as f32",
    ".y as f32",
    ".0 as f32",
    ".1 as f32",
    "[0] as f32",
    "[1] as f32",
    "x as f32, y as f32",
    ".x as f64",
    ".y as f64",
    "from(p.x)",
    "from(p.y)",
];

#[rustfmt::skip]
const LEFT: &[(&str, usize)] = &[
    ("ai/preview.rs", 1),
    ("ai/render_off.rs", 3),
    ("ai/snapshot.rs", 2),
    ("ai/ui/connect.rs", 2),
    ("ai/ui/result_tabs.rs", 2),
    ("ai_photo.rs", 1),
    ("clip_tools.rs", 1),
    ("demo.rs", 1),
    ("drawing/pics.rs", 1),
    ("edit3d/create.rs", 6),
    ("edit3d/detail3d.rs", 1),
    ("edit3d/exact.rs", 2),
    ("edit3d/grips.rs", 3),
    ("edit3d/math.rs", 2),
    ("edit3d/measure_saved.rs", 1),
    ("edit3d/mep_draw.rs", 1),
    ("edit3d/mirror_array.rs", 7),
    ("edit3d/mod.rs", 1),
    ("edit3d/pick.rs", 1),
    ("edit3d/plan_route.rs", 1),
    ("edit3d/plane.rs", 5),
    ("edit3d/ports.rs", 1),
    ("edit3d/snap.rs", 1),
    ("edit3d/xform.rs", 2),
    ("edit3d/xform_fuzz.rs", 2),
    ("freeform_edit3d.rs", 1),
    ("gltf_export.rs", 1),
    ("interact/adapter.rs", 2),
    ("issues_ui.rs", 6),
    ("layout_contract.rs", 1),
    ("layout_fold.rs", 1),
    ("links_ui/bodies.rs", 1),
    ("main.rs", 1),
    ("mass_tools.rs", 3),
    ("mat_anchor.rs", 2),
    ("mep3d.rs", 3),
    ("mode_shapes.rs", 1),
    ("overlay.rs", 1),
    ("plan_view.rs", 3),
    ("pointcloud.rs", 1),
    ("pointcloud_accept.rs", 1),
    ("range_layer.rs", 1),
    ("range_libs.rs", 1),
    ("render/chunks.rs", 1),
    ("render/city/bench.rs", 1),
    ("render/city/mod.rs", 1),
    ("render/gpu_cull.rs", 1),
    ("render/graphics.rs", 2),
    ("render/nav.rs", 1),
    ("render/perf.rs", 1),
    ("render/renderer.rs", 1),
    ("render/round.rs", 1),
    ("render/synth.rs", 1),
    ("render/vpack.rs", 1),
    ("report_shot.rs", 1),
    ("reveal.rs", 3),
    ("section_edit.rs", 3),
    ("section_view.rs", 4),
    ("sheet_view/print.rs", 2),
    ("sheet_view/stamp_tpl.rs", 2),
    ("shell/clash_win.rs", 8),
    ("shell/click_bar.rs", 1),
    ("shell/status_bar.rs", 1),
    ("solid_scene_edit3d.rs", 4),
    ("spatial.rs", 1),
    ("tools/dims.rs", 1),
    ("tools/measure.rs", 1),
    ("tools/tags.rs", 4),
    ("tools/ui.rs", 1),
    ("ui_kit.rs", 1),
    ("ui_shot.rs", 6),
    ("video_badge.rs", 2),
    ("view/paging.rs", 1),
    ("view3d/cube.rs", 1),
    ("view3d/cutlines.rs", 1),
    ("view3d/saved.rs", 1),
    ("view_gfx_ui/mat_swatch.rs", 1),
    ("view_panes.rs", 1),
    ("wall_profile_ui.rs", 1),
];

/// Matching lines of a source file, up to its inline test module.
fn count(text: &str) -> usize {
    let mut lines = text.lines().peekable();
    let mut n = 0;
    while let Some(l) = lines.next() {
        if l == "#[cfg(test)]" && lines.peek().is_some_and(|m| m.contains("mod ") && m.contains('{')) {
            break;
        }
        n += usize::from(PATTERNS.iter().any(|p| l.contains(p)));
    }
    n
}

fn walk(dir: &Path, root: &Path, prefix: &str, out: &mut BTreeMap<String, usize>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let path = e.path();
        if path.is_dir() {
            walk(&path, root, prefix, out);
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let skipped = name == "tests.rs" || name.ends_with("_tests.rs") || name.starts_with("tests_") || name.starts_with("scene_origin");
        if !name.ends_with(".rs") || skipped {
            continue;
        }
        let n = count(&std::fs::read_to_string(&path).unwrap());
        if n > 0 {
            let key = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            out.insert(format!("{prefix}{key}"), n);
        }
    }
}

#[test]
fn no_new_cast_goes_past_the_scene_origin() {
    let mut now = BTreeMap::new();
    // the app and the two crates that hold the scene and what reads it
    for (dir, prefix) in [("src", ""), ("../view/src", "view/"), ("../render/src", "render/")] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
        walk(&root, &root, prefix, &mut now);
    }
    assert!(now.len() > 10, "the sources were not read: {now:?}");
    let left: BTreeMap<&str, usize> = LEFT.iter().copied().collect();
    let more: Vec<_> = now.iter().filter(|(f, n)| **n > left.get(f.as_str()).copied().unwrap_or(0)).collect();
    assert!(more.is_empty(), "convert through SceneOrigin (file, lines now): {more:?}");
}
