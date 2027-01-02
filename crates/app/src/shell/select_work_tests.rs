// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A 3D frame with a large selection asks the scene for the selection's box in one pass each time,
//! however many separate runs of elements the selection is.

use super::EditorApp;
use crate::editor::Editor;
use crate::edit3d::{math::Cam, sel_outline::box_edges};
use ddc_model::{LayerSpec, WallSpec};
use ddc_render::scene::BOUNDS_PASSES;

/// Passes over the scene in one resting 3D frame with every other of `n` walls selected, and the
/// selection's box beside the union of the boxes of its ranges.
fn frame(n: usize) -> u64 {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.chrome.start.open = false;
    let level = a.ed.level;
    let wall_type = a.ed.model.add_wall_type("w", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let walls: Vec<WallSpec> = (0..n)
        .map(|i| {
            let y = i as f64 * 2.0;
            WallSpec { a: (0.0, y), b: (4.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
        })
        .collect();
    let ids = a.ed.model.add_walls(&walls).unwrap();
    a.ed.reload().unwrap();
    a.ed.selection = ids.iter().step_by(2).map(|&w| crate::editor::Sel::Wall(w)).collect();
    a.view3d = true;
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let mut run = |a: &mut EditorApp| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 900.0))),
            time: Some(ctx.input(|i| i.time) + 0.1),
            ..Default::default()
        };
        let _ = ctx.run(input, |c| a.ui(c, None));
    };
    for _ in 0..14 {
        run(&mut a);
    }
    let ranges = a.ed.highlight_all();
    assert_eq!(ranges.len(), n / 2, "separate runs of elements");
    let each = ranges.iter().filter_map(|&r| a.scene.bounds_of(r)).reduce(|x, y| ddc_render::Aabb {
        min: x.min.min(y.min),
        max: x.max.max(y.max),
    });
    assert!(each.is_some());
    assert_eq!(a.scene.bounds_of_set(&ranges), each);
    BOUNDS_PASSES.with(|c| c.set(0));
    run(&mut a);
    BOUNDS_PASSES.with(|c| c.get())
}

#[test]
fn a_frame_passes_over_the_scene_as_often_for_a_large_selection() {
    let (small, large) = (frame(8), frame(80));
    assert!(small > 0, "the selection's box is asked every frame");
    assert_eq!(small, large, "passes for 4 and for 40 selected walls");
}

/// Edges of a box: what an outlined wall, or the box around those left over, draws.
const BOX_EDGES: usize = 12;

/// Takes the drawn segments that are edges of `b` out of `segs`; how many edges were found.
fn take_edges(segs: &mut Vec<[egui::Pos2; 2]>, cam: &Cam, b: &ddc_render::Aabb) -> usize {
    let near = |p: egui::Pos2, q: egui::Pos2| p.distance(q) < 0.5;
    let edges = box_edges(b).into_iter().filter_map(|[p, q]| cam.seg_to_screen(p, q));
    edges
        .filter(|[p, q]| {
            let found = segs.iter().position(|[x, y]| (near(*x, *p) && near(*y, *q)) || (near(*x, *q) && near(*y, *p)));
            found.map(|i| segs.swap_remove(i)).is_some()
        })
        .count()
}

/// What a resting 3D frame outlines with the first `selected` of 40 walls selected and the
/// geometry of the first `waiting` of them not drawn yet: the edges drawn of each wall, and
/// those of the one box around the walls `boxed`; last, how many wide lines are neither.
fn marks(
    selected: usize,
    budget: usize,
    style: ddc_render::VisualStyle,
    waiting: usize,
    boxed: std::ops::Range<usize>,
) -> (Vec<usize>, usize, usize) {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.chrome.start.open = false;
    let level = a.ed.level;
    let wall_type = a.ed.model.add_wall_type("w", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let walls: Vec<WallSpec> = (0..40)
        .map(|i| {
            let y = i as f64 * 2.0;
            WallSpec { a: (0.0, y), b: (4.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
        })
        .collect();
    let ids = a.ed.model.add_walls(&walls).unwrap();
    a.ed.reload().unwrap();
    a.view3d = true;
    a.view.nav.style = style;
    a.view.e3.outline_budget = Some(budget);
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let run = |a: &mut EditorApp| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 900.0))),
            time: Some(ctx.input(|i| i.time) + 0.1),
            ..Default::default()
        };
        ctx.run(input, |c| a.ui(c, None)).shapes
    };
    for _ in 0..3 {
        run(&mut a);
    }
    a.ed.selection = ids[..selected].iter().map(|&w| crate::editor::Sel::Wall(w)).collect();
    for _ in 0..14 {
        run(&mut a);
    }
    let range = |a: &EditorApp, i: usize| a.ed.element_range(crate::editor::Sel::Wall(ids[i])).expect("a wall");
    let first: Vec<_> = (0..waiting).map(|i| range(&a, i)).collect();
    a.view.unlit = ddc_render::selset::merge_ranges(first).into();
    let shapes = run(&mut a);
    let wide: Vec<_> = shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke } if stroke.width == crate::overlay::OUTLINE_PX => {
                Some((*points, s.clip_rect, stroke.color))
            }
            _ => None,
        })
        .collect();
    // the 3D view is the clip its outlines are drawn with: the one the walls' edges are found in
    let bounds: Vec<_> = (0..40).map(|i| a.scene.bounds_of(range(&a, i)).expect("a drawn wall")).collect();
    let around = boxed.map(|i| bounds[i]).reduce(|x, y| ddc_render::Aabb { min: x.min.min(y.min), max: x.max.max(y.max) });
    let found = |view: egui::Rect| {
        let cam = Cam::new(&a.view.camera, view);
        let mut segs: Vec<_> = wide.iter().map(|w| w.0).collect();
        // the box shares a face with its first and last wall: its edges are taken first
        let in_box = around.map_or(0, |b| take_edges(&mut segs, &cam, &b));
        let of_walls: Vec<usize> = bounds.iter().map(|b| take_edges(&mut segs, &cam, b)).collect();
        (of_walls, in_box, segs)
    };
    let (of_walls, in_box, rest) = wide
        .iter()
        .map(|w| found(w.1))
        .max_by_key(|f| f.0.iter().sum::<usize>() + f.1)
        .unwrap_or_else(|| (vec![0; 40], 0, vec![]));
    // for the log of a failed run: every wide line that is no edge of a wall or of the box
    let other: Vec<_> = wide.iter().filter(|w| rest.contains(&w.0)).collect();
    eprintln!("{selected} selected, {waiting} waiting: walls {of_walls:?}, box {in_box}, {} other lines {other:?}", rest.len());
    (of_walls, in_box, rest.len())
}

/// Every edge of the walls `outlined`, none of the others.
fn only(outlined: &[usize]) -> Vec<usize> {
    (0..40).map(|i| if outlined.contains(&i) { BOX_EDGES } else { 0 }).collect()
}

#[test]
fn a_selection_over_the_budget_outlines_only_the_active_element() {
    use ddc_render::VisualStyle::{ShadedEdges, Wireframe, XRay};
    let ten: Vec<usize> = (0..10).collect();
    // other wide lines: the tab underline and the dashed core limits of the type's picture in the
    // properties panel. Their number is that of one wall; one more is a stray outline or box
    let (walls, _, other) = marks(1, usize::MAX, ShadedEdges, 0, 0..0);
    assert_eq!(walls, only(&[0]), "a selected wall is outlined");
    let (walls, _, rest) = marks(10, usize::MAX, ShadedEdges, 0, 0..0);
    assert_eq!((walls, rest), (only(&ten), other), "within the budget");
    for selected in [10, 40] {
        let (walls, _, rest) = marks(selected, 3 * BOX_EDGES, ShadedEdges, 0, 0..0);
        assert_eq!((walls, rest), (only(&[selected - 1]), other), "{selected} over the budget");
    }
    for style in [Wireframe, XRay] {
        let other = marks(1, usize::MAX, style, 0, 0..0).2;
        let (walls, _, rest) = marks(10, 3 * BOX_EDGES, style, 0, 0..0);
        assert_eq!((walls, rest), (only(&ten), other), "no faces to light: {style:?}");
    }
}

#[test]
fn a_selected_element_the_renderer_cannot_light_keeps_a_mark() {
    use ddc_render::VisualStyle::ShadedEdges;
    // budget of three walls: the active one, and up to three more of those waiting
    let budget = 3 * BOX_EDGES;
    let other = marks(1, usize::MAX, ShadedEdges, 0, 0..0).2;
    let (walls, _, rest) = marks(10, budget, ShadedEdges, 2, 0..0);
    assert_eq!((walls, rest), (only(&[0, 1, 9]), other), "two waiting walls");
    let (walls, around, rest) = marks(10, budget, ShadedEdges, 6, 3..6);
    assert_eq!((walls, around, rest), (only(&[0, 1, 2, 9]), BOX_EDGES, other), "three of six, one box for the rest");
}

#[test]
fn only_drawn_highlighted_elements_count_as_lit() {
    use crate::edit3d::pick::Src;
    use crate::edit3d::sel_outline::is_lit;
    let mut mesh_scene = ddc_render::Scene::default();
    mesh_scene.meshes.push(std::sync::Arc::new(ddc_render::SceneMesh { element: 7, ..Default::default() }));
    let wall = Src::Scene(vec![0]);
    assert!(is_lit(&wall, &mesh_scene, &[(7, 8)], &[]));
    assert!(!is_lit(&wall, &mesh_scene, &[(8, 9)], &[]), "not highlighted");
    assert!(!is_lit(&wall, &mesh_scene, &[(7, 8)], &[(7, 8)]), "not drawn yet");
    assert!(!is_lit(&Src::Own { pos: vec![], tris: vec![] }, &mesh_scene, &[(0, 99)], &[]), "no scene element");
}
