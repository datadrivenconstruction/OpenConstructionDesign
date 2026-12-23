// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Grid lines and reference planes: pick on the line, edit, move, copy, delete, one undo each.

use crate::editor::{structx, Editor, OpFn, Sel};
use crate::struct_props::{apply, fields, rename_datum, values};
use crate::wall_tool::{Event, Mode};
use ddc_geom::v2;
use crate::edit3d::pick::{Bodies, Target as Pick3d, ALL, GRID_PX};
use crate::edit3d::scene3d::{compose, compose_with, Cache};
use crate::shell::EditorApp;
use ddc_model::{GridSpec, Model, Target, ViewKey};
use std::sync::Arc;

fn editor() -> Editor {
    let mut e = Editor::new_in_memory().unwrap();
    e.set_mode(Mode::Select);
    e
}

fn sel(kind: &str, id: i64) -> Sel {
    structx::sel(kind, id).unwrap()
}

fn click(e: &mut Editor, x: f64, y: f64) -> Vec<Sel> {
    e.selection.clear();
    e.handle(Event::Click(v2(x, y)));
    e.selection.clone()
}

#[test]
fn click_picks_the_line_and_nothing_beside_it() {
    let mut e = editor();
    let g = e.model.add_grid(&GridSpec::line("A", (3.0, 0.0), (3.0, 10.0))).unwrap();
    let r = e.model.add_ref_plane("p", (6.0, 0.0), (6.0, 10.0)).unwrap();
    e.reload().unwrap();
    assert_eq!(click(&mut e, 3.0, 5.0), vec![sel("grid", g)]);
    assert_eq!(click(&mut e, 6.02, 5.0), vec![sel("ref_plane", r)]);
    assert!(click(&mut e, 4.5, 5.0).is_empty());
}

#[test]
fn an_arc_grid_is_picked_on_the_arc_not_inside_it() {
    let mut e = editor();
    let spec = GridSpec {
        bulge: 1.0,
        ..GridSpec::line("R", (0.0, 0.0), (4.0, 0.0))
    };
    let g = e.model.add_grid(&spec).unwrap();
    e.reload().unwrap();
    let pts = spec.curve().points(0.25);
    let top = pts[pts.len() / 2];
    assert_eq!(click(&mut e, top.x, top.y), vec![sel("grid", g)]);
    let chord_mid = (spec.a.0 + spec.b.0) / 2.0;
    assert!(click(&mut e, chord_mid, 0.0).is_empty());
}

#[test]
fn a_grid_outside_the_level_range_is_not_pickable() {
    let mut e = editor();
    let upper = e.model.add_level("U", 6.0).unwrap();
    let mut s = GridSpec::line("H", (1.0, 0.0), (1.0, 5.0));
    s.base_level = Some(upper);
    let g = e.model.add_grid(&s).unwrap();
    e.reload().unwrap();
    assert!(!e.struct_fp.contains(structx::code_of("grid").unwrap(), g));
}

#[test]
fn delete_is_one_undo_step_and_selection_clears() {
    let mut e = editor();
    let g = e.model.add_grid(&GridSpec::line("A", (3.0, 0.0), (3.0, 10.0))).unwrap();
    let r = e.model.add_ref_plane("p", (6.0, 0.0), (6.0, 10.0)).unwrap();
    e.reload().unwrap();
    e.selection = vec![sel("grid", g), sel("ref_plane", r)];
    e.delete_selection();
    assert!(e.model.grids().unwrap().is_empty());
    assert!(e.model.ref_planes().unwrap().is_empty());
    e.undo();
    assert_eq!(e.model.grids().unwrap().len(), 1);
    assert_eq!(e.model.ref_planes().unwrap().len(), 1);
}

#[test]
fn whole_axis_move_follows_the_pick_outline_and_undoes() {
    let mut e = editor();
    let g = e.model.add_grid(&GridSpec::line("A", (3.0, 0.0), (3.0, 10.0))).unwrap();
    e.reload().unwrap();
    let f = super::of_sel(sel("grid", g)).unwrap();
    let super::Cap::Yes(target) = f.target else {
        panic!("grid has no Target")
    };
    let t = target(g);
    assert_eq!(t, Target::Grid(g));
    e.run_op(OpFn(Arc::new(move |m: &mut Model| m.move_elements(&[t], (2.0, 0.0)))))
        .unwrap();
    let code = structx::code_of("grid").unwrap();
    assert_eq!(e.struct_fp.rings(code, g)[0][0], v2(5.0, 0.0));
    e.undo();
    assert_eq!(e.struct_fp.rings(code, g)[0][0], v2(3.0, 0.0));
}

#[test]
fn panel_fields_and_rename_are_single_undo_steps() {
    let mut e = editor();
    let g = e.model.add_grid(&GridSpec::line("A", (3.0, 0.0), (3.0, 10.0))).unwrap();
    let r = e.model.add_ref_plane("p", (6.0, 0.0), (6.0, 10.0)).unwrap();
    for (kind, id) in [("grid", g), ("ref_plane", r)] {
        let mut v = values(&e.model, kind, id).unwrap();
        assert_eq!(v.len(), fields(kind).len());
        v[0] += 1.5;
        v[2] += 1.5;
        let vals = v.clone();
        e.run_op(OpFn(Arc::new(move |m: &mut Model| apply(m, kind, id, &vals))))
            .unwrap();
        assert_eq!(values(&e.model, kind, id).unwrap(), v);
        e.undo();
        assert_eq!(values(&e.model, kind, id).unwrap()[0], v[0] - 1.5);
    }
    e.run_op(OpFn(Arc::new(move |m: &mut Model| rename_datum(m, "grid", g, "Z"))))
        .unwrap();
    assert_eq!(e.model.grid(g).unwrap().name, "Z");
    e.run_op(OpFn(Arc::new(move |m: &mut Model| rename_datum(m, "ref_plane", r, "Q"))))
        .unwrap();
    assert_eq!(e.model.ref_plane(r).unwrap().0, "Q");
    e.undo();
    e.undo();
    assert_eq!(e.model.grid(g).unwrap().name, "A");
    assert_eq!(e.model.ref_plane(r).unwrap().0, "p");
}

#[test]
fn a_taken_grid_name_is_refused_without_a_change() {
    let mut e = editor();
    e.model.add_grid(&GridSpec::line("A", (0.0, 0.0), (0.0, 5.0))).unwrap();
    let b = e.model.add_grid(&GridSpec::line("B", (4.0, 0.0), (4.0, 5.0))).unwrap();
    let head = e.model.change_head();
    let r = e.run_op(OpFn(Arc::new(move |m: &mut Model| rename_datum(m, "grid", b, "A"))));
    assert!(r.is_err());
    assert_eq!(e.model.change_head(), head);
}

/// Walls on the first of two levels; with `axes`, a grid and a reference plane well outside them.
fn two_levels(axes: bool) -> (Editor, Vec<Sel>) {
    let mut e = editor();
    crate::modify_tools::tests::walls(&mut e, &[((0.0, 0.0), (4.0, 0.0))]);
    e.model.add_level("U", 6.0).unwrap();
    let mut sels = vec![];
    if axes {
        let g = e.model.add_grid(&GridSpec::line("A", (20.0, -3.0), (20.0, 3.0))).unwrap();
        let r = e.model.add_ref_plane("p", (-20.0, -3.0), (-20.0, 3.0)).unwrap();
        sels = vec![sel("grid", g), sel("ref_plane", r)];
    }
    e.reload().unwrap();
    (e, sels)
}

fn show_axes(e: &mut Editor, on: bool) {
    e.run_op(OpFn(Arc::new(move |m: &mut Model| m.set_view_category_visible(ViewKey::ThreeD, "grid", on))))
        .unwrap();
}

fn datum_meshes(sc: &ddc_render::Scene) -> usize {
    sc.meshes.iter().filter(|m| ddc_render::scene::is_datum(m.tag)).count()
}

#[test]
fn axes_are_absent_from_3d_on_every_level_until_switched_on() {
    let ((mut e, _), (mut bare, _)) = (two_levels(true), two_levels(false));
    let levels: Vec<i64> = e.levels().into_iter().map(|l| l.0).collect();
    assert!(levels.len() >= 2);
    let other: Vec<i64> = bare.levels().into_iter().map(|l| l.0).collect();
    for (l, o) in levels.iter().zip(&other) {
        e.set_level(*l);
        bare.set_level(*o);
        let (sc, plain) = (compose(&mut e).0, compose(&mut bare).0);
        assert_eq!(datum_meshes(&sc), 0, "level {l}");
        let span = |s: &ddc_render::Scene| [s.bounds, s.focus].map(|b| b.map(|b| (b.min, b.max)));
        assert_eq!(span(&sc), span(&plain), "zoom to fit on level {l}");
    }
    show_axes(&mut e, true);
    for l in levels {
        e.set_level(l);
        assert_eq!(datum_meshes(&compose(&mut e).0), 2, "level {l}");
    }
}

#[test]
fn the_axis_switch_and_its_undo_reach_a_live_3d_scene() {
    let (mut e, _) = two_levels(true);
    let mut live = Cache::default();
    assert_eq!(datum_meshes(&compose_with(&mut e, &mut live).0), 0);
    show_axes(&mut e, true);
    assert_eq!(datum_meshes(&compose_with(&mut e, &mut live).0), 2);
    e.undo();
    assert_eq!(datum_meshes(&compose_with(&mut e, &mut live).0), 0);
}

#[test]
fn hidden_axes_take_no_click_and_no_box_in_3d() {
    let (mut e, sels) = two_levels(true);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let mut oc = ddc_render::OrbitCamera::default();
    oc.target = ddc_render::glam::Vec3::new(20.0, 0.0, 0.0);
    let cam = crate::edit3d::math::Cam::new(&oc, rect);
    let on = cam.to_screen(ddc_render::glam::Vec3::new(20.0, 0.0, 0.03)).unwrap();
    let grid = Pick3d::from_sel(sels[0]).unwrap();
    let picked = |e: &mut Editor| {
        let (sc, ts) = compose(e);
        let mut b = Bodies::build_with(e, &sc, &ts);
        b.add_model_grids(e);
        let click = b.hits_px(&sc, &cam, on, &ALL, GRID_PX).iter().any(|h| h.target == grid);
        (click, b.in_box(&sc, &cam, rect, true).contains(&grid))
    };
    assert_eq!(picked(&mut e), (false, false));
    show_axes(&mut e, true);
    assert_eq!(picked(&mut e), (true, true));
}

#[test]
fn hidden_axes_are_neither_selected_nor_deleted_in_3d() {
    let (e, sels) = two_levels(true);
    let mut a = EditorApp::new(e, None, "test".into());
    a.view3d = true;
    assert!(a.run("edit.select_all"));
    assert!(!a.ed.selection.is_empty());
    assert!(sels.iter().all(|s| !a.ed.selection.contains(s)));
    // picked in the browser: the 3D selection mirrors the editor's
    a.ed.selection = sels.clone();
    a.view.e3.sel = sels.iter().filter_map(|s| Pick3d::from_sel(*s)).collect();
    assert_eq!(a.view.e3.sel.len(), 2);
    crate::view_gfx_ui::delete_visible(&mut a);
    assert_eq!((a.ed.model.grids().unwrap().len(), a.ed.model.ref_planes().unwrap().len()), (1, 1));
    a.view.e3.sel.clear();
    show_axes(&mut a.ed, true);
    assert!(a.run("edit.select_all"));
    assert!(sels.iter().all(|s| a.ed.selection.contains(s)));
    a.ed.selection = sels;
    crate::view_gfx_ui::delete_visible(&mut a);
    assert!(a.ed.model.grids().unwrap().is_empty() && a.ed.model.ref_planes().unwrap().is_empty());
}

#[test]
fn a_mesh_export_carries_axes_only_when_3d_shows_them() {
    let ((mut e, _), (mut bare, _)) = (two_levels(true), two_levels(false));
    let nodes = |e: &mut Editor| crate::gltf_export::build(e, "t").unwrap().gltf.nodes.len();
    let plain = nodes(&mut bare);
    assert_eq!(nodes(&mut e), plain);
    show_axes(&mut e, true);
    assert!(nodes(&mut e) > plain);
}

#[test]
fn a_plan_pane_beside_3d_keeps_its_axes_selectable() {
    let (e, sels) = two_levels(true);
    let mut a = EditorApp::new(e, None, "test".into());
    a.prefs.path = None;
    assert!(a.run("view.panes"));
    a.view3d = true;
    let d3 = a.panes.main_pane().unwrap();
    a.panes.max = Some(d3);
    assert!(a.run("edit.select_all"));
    assert!(sels.iter().all(|s| !a.ed.selection.contains(s)), "only 3D is on screen");
    a.panes.max = None;
    assert!(a.run("edit.select_all"));
    assert!(sels.iter().all(|s| a.ed.selection.contains(s)));
    a.ed.selection = sels.clone();
    a.view.e3.sel = sels.iter().filter_map(|s| Pick3d::from_sel(*s)).collect();
    crate::view_gfx_ui::delete_visible(&mut a);
    assert!(a.ed.model.grids().unwrap().is_empty() && a.ed.model.ref_planes().unwrap().is_empty());
}

/// The plan beside 3D leaves the grid out, by its category or by the grid's level range: select all
/// and delete take the reference plane it draws and leave the grid.
#[test]
fn a_grid_the_plan_pane_leaves_out_is_neither_selected_nor_deleted() {
    for by_range in [false, true] {
        let (mut e, sels) = two_levels(true);
        let level = e.level;
        if by_range {
            let up = e.levels().into_iter().map(|l| l.0).find(|&l| l != level).unwrap();
            let g = e.model.grids().unwrap().remove(0);
            e.model.update_grid(g.id, &GridSpec { base_level: Some(up), ..g.spec }).unwrap();
        } else {
            e.model.set_view_category_visible(ViewKey::Plan(level), "grid", false).unwrap();
        }
        e.reload().unwrap();
        let mut a = EditorApp::new(e, None, "test".into());
        a.prefs.path = None;
        assert!(a.run("view.panes"));
        a.view3d = true;
        assert!(a.run("edit.select_all"));
        let has = |s: &Sel| a.ed.selection.contains(s);
        assert_eq!((has(&sels[0]), has(&sels[1])), (false, true), "by range: {by_range}");
        a.ed.selection = sels.clone();
        a.view.e3.sel = sels.iter().filter_map(|s| Pick3d::from_sel(*s)).collect();
        crate::view_gfx_ui::delete_visible(&mut a);
        let left = (a.ed.model.grids().unwrap().len(), a.ed.model.ref_planes().unwrap().len());
        assert_eq!(left, (1, 0), "by range: {by_range}");
    }
}

#[test]
fn the_3d_view_field_names_the_grid_switch() {
    let f = crate::elem::fields::of("view_3d").find(|f| f.name == "graphics").unwrap();
    assert!(f.unit.contains("grids_3d"));
}
