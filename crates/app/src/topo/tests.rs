// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Terrain scenarios: scripted plan input → model state; one action is one undo step.

use super::*;
use crate::editor::Editor;
use crate::wall_tool::{Event, Key, Mode};
use ddc_geom::v2;
use ddc_ui::i18n::Lang;

fn ed() -> Editor {
    Editor::new_in_memory().unwrap()
}

fn click(e: &mut Editor, x: f64, y: f64) {
    e.handle(Event::Move(v2(x, y)));
    e.handle(Event::Click(v2(x, y)));
}

fn typed(e: &mut Editor, s: &str) {
    for c in s.chars() {
        e.handle(Event::Char(c));
    }
    e.handle(Event::Key(Key::Enter));
}

/// The import command with a drawing of two terrain points picked.
fn drawing_picked(tag: &str) -> (std::path::PathBuf, EditorApp) {
    let p = std::env::temp_dir().join(format!("ddc_terrain_{tag}_{}.dxf", std::process::id()));
    let text = "0\nSECTION\n2\nENTITIES\n0\nPOINT\n8\nGROUND\n10\n5\n20\n6\n30\n101.5\n\
                0\nPOINT\n8\nGROUND\n10\n25\n20\n9\n30\n102\n0\nENDSEC\n0\nEOF\n";
    std::fs::write(&p, text).unwrap();
    let mut a = crate::layout_contract::app_in(Lang::En);
    crate::file_pick::script_picks(vec![p.clone()]);
    h_import(&mut a);
    crate::file_pick::clear_script();
    (p, a)
}

fn until_idle(a: &mut EditorApp) {
    let ctx = ddc_ui::theme::headless_ctx();
    let t = web_time::Instant::now();
    while a.big.busy() {
        assert!(t.elapsed().as_secs() < 60, "the job never ended");
        let _ = ctx.run(egui::RawInput::default(), |c| crate::bigfile::frame(a, c));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn a_terrain_drawing_is_read_by_a_job_and_then_opens_its_window() {
    let (p, mut a) = drawing_picked("job");
    let v = a.big.load_view().expect("a job reads the drawing");
    assert!(v.cancellable && a.ed.topo.import.is_none());
    until_idle(&mut a);
    let form = a.ed.topo.import.as_ref().expect("the import window");
    assert_eq!(form.path, p);
    let window::ImportKind::Dxf { layers, .. } = &form.kind else { panic!("not a drawing") };
    assert_eq!((layers.len(), layers[0].0.elevated, layers[0].1), (1, 2, true));
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_cancelled_terrain_drawing_opens_nothing_and_says_so() {
    let (p, mut a) = drawing_picked("cancel");
    a.big.cancel_job();
    until_idle(&mut a);
    assert!(a.ed.topo.import.is_none());
    assert_eq!(a.ed.status.as_deref(), Some(a.sh.cat.t("job.cancelled").as_str()));
    let _ = std::fs::remove_file(&p);
}

/// Sloped plane z = 0.1·x on a 0..20 m grid with 5 m step.
fn plane(e: &mut Editor) -> i64 {
    let mut pts = vec![];
    for i in 0..=4 {
        for j in 0..=4 {
            let (x, y) = (i as f64 * 5.0, j as f64 * 5.0);
            pts.push((x, y, 0.1 * x));
        }
    }
    let id = e
        .model
        .add_toposolid(&ddc_model::TopoSpec {
            name: "T".into(),
            thickness: 1.0,
            material: EARTH.into(),
            points: pts,
            breaklines: vec![],
            boundary: vec![],
        })
        .unwrap();
    e.reload().unwrap();
    id
}

fn n_topo(e: &Editor) -> usize {
    e.model.toposolids().unwrap().len()
}

#[test]
fn click_points_create_one_toposolid_in_one_undo_step() {
    let mut e = ed();
    arm(&mut e, Tool::Points, Lang::Ru);
    typed(&mut e, "12500");
    assert_eq!(e.topo.opts.elevation, 12.5);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 10.0, 0.0);
    click(&mut e, 0.0, 10.0);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(n_topo(&e), 1);
    let id = e.topo.active.expect("new toposolid is active");
    let pts = e.model.topo_points(id).unwrap();
    assert_eq!(pts.len(), 3);
    assert!(pts.iter().all(|p| (p.1 .2 - 12.5).abs() < 1e-12));
    e.handle(Event::Key(Key::Escape));
    assert!(e.topo.tool.is_none());
    e.undo();
    assert_eq!(n_topo(&e), 0, "one undo removes the toposolid");
    e.redo();
    assert_eq!(n_topo(&e), 1, "redo restores it");
}

#[test]
fn too_few_points_do_not_create() {
    let mut e = ed();
    arm(&mut e, Tool::Points, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 1.0, 0.0);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(n_topo(&e), 0);
    assert!(e.status.is_some());
}

#[test]
fn loop_tools_need_a_toposolid() {
    let mut e = ed();
    arm(&mut e, Tool::Pad, Lang::Ru);
    assert!(e.topo.tool.is_none(), "no toposolid — tool does not arm");
}

#[test]
fn pad_tool_commit_reports_and_undoes() {
    let mut e = ed();
    let id = plane(&mut e);
    arm(&mut e, Tool::Pad, Lang::Ru);
    typed(&mut e, "500");
    assert_eq!(e.topo.opts.pad_elevation, 0.5);
    for (x, y) in [(6.0, 6.0), (14.0, 6.0), (14.0, 14.0), (6.0, 14.0)] {
        click(&mut e, x, y);
    }
    e.handle(Event::Key(Key::Enter));
    let pads = e.model.pads(id).unwrap();
    assert_eq!(pads.len(), 1);
    assert_eq!(pads[0].1.outline.len(), 4);
    assert!(e.status.is_some(), "cut/fill report in the status");
    super::disarm(&mut e);
    e.undo();
    assert!(
        e.model.pads(id).unwrap().is_empty(),
        "one undo removes the pad"
    );
}

#[test]
fn a_pad_over_the_terrain_edge_says_its_volumes_stop_there() {
    let mut e = ed();
    plane(&mut e);
    arm(&mut e, Tool::Pad, Lang::En);
    typed(&mut e, "500");
    for (x, y) in [(15.0, 6.0), (25.0, 6.0), (25.0, 14.0), (15.0, 14.0)] {
        click(&mut e, x, y);
    }
    e.handle(Event::Key(Key::Enter));
    let note = e.topo.t("topo.warn.beyond");
    let said = e.status.clone().unwrap_or_default();
    assert!(said.contains(&note), "{said}");
}

#[test]
fn loop_closes_on_first_point() {
    let mut e = ed();
    let id = plane(&mut e);
    arm(&mut e, Tool::Region, Lang::Ru);
    e.topo.opts.material = 1;
    for (x, y) in [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 2.0)] {
        click(&mut e, x, y);
    }
    let r = e.model.topo_regions(id).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].material, "asphalt");
    assert_eq!(r[0].ring.len(), 3);
}

#[test]
fn edit_point_z_by_typed_value_and_drag() {
    let mut e = ed();
    let id = plane(&mut e);
    arm(&mut e, Tool::Edit, Lang::Ru);
    click(&mut e, 5.0, 5.0);
    assert_eq!(e.topo.picked.len(), 1);
    let idx = e.topo.picked[0];
    typed(&mut e, "3 m");
    let z = |e: &Editor| {
        e.model
            .topo_points(id)
            .unwrap()
            .into_iter()
            .find(|p| p.0 == idx)
            .unwrap()
            .1
    };
    assert!((z(&e).2 - 3.0).abs() < 1e-12);
    // dragging in plan moves only xy
    e.handle(Event::Move(v2(5.0, 5.0)));
    e.handle(Event::Press(v2(5.0, 5.0)));
    e.handle(Event::Move(v2(6.0, 5.5)));
    e.handle(Event::Release(v2(6.0, 5.5)));
    let p = z(&e);
    assert!((p.0 - 6.0).abs() < 1e-9 && (p.1 - 5.5).abs() < 1e-9 && (p.2 - 3.0).abs() < 1e-12);
    super::disarm(&mut e);
    e.undo();
    assert!((z(&e).0 - 5.0).abs() < 1e-9, "undo the move");
    e.undo();
    assert!((z(&e).2 - 0.5).abs() < 1e-12, "undo the Z edit");
}

#[test]
fn delete_picked_points_is_one_step() {
    let mut e = ed();
    let id = plane(&mut e);
    arm(&mut e, Tool::Edit, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 20.0, 20.0);
    assert_eq!(e.topo.picked.len(), 2);
    e.delete_selection();
    assert_eq!(e.model.topo_points(id).unwrap().len(), 23);
    super::disarm(&mut e);
    e.undo();
    assert_eq!(e.model.topo_points(id).unwrap().len(), 25);
}

#[test]
fn contour_cache_follows_revision() {
    let mut e = ed();
    let id = plane(&mut e);
    refresh(&mut e);
    let c = e.topo.cache.as_ref().unwrap();
    assert_eq!(c.rev, e.cache_key());
    let it = c.items.iter().find(|i| i.id == id).unwrap();
    assert!(
        !it.contours.is_empty(),
        "plane 0..2 m with 0.5 m step has contours"
    );
    assert!(it.contours.iter().any(|c| c.major));
    let before = (c.rev, it.contours.len());
    e.run_op(op(move |m| m.add_topo_points(id, &[(12.0, 8.0, 6.0)])))
        .unwrap();
    refresh(&mut e);
    let c = e.topo.cache.as_ref().unwrap();
    assert_eq!(c.rev, e.cache_key());
    assert_ne!(c.rev, before.0);
    let it = c.items.iter().find(|i| i.id == id).unwrap();
    assert_ne!(it.contours.len(), before.1, "the peak adds contour levels");
    // changing the interval without editing the model also rebuilds
    e.topo.opts.interval = 0.25;
    refresh(&mut e);
    assert_eq!(e.topo.cache.as_ref().unwrap().key.0, 0.25f64.to_bits());
}

#[test]
fn contour_cache_follows_a_write_that_kept_the_revision() {
    let mut e = ed();
    let id = plane(&mut e);
    refresh(&mut e);
    let count = |e: &Editor| {
        let c = e.topo.cache.as_ref().unwrap();
        c.items.iter().find(|i| i.id == id).unwrap().points.len()
    };
    let n = count(&e);
    let rev = e.revision;
    e.model.add_topo_points(id, &[(12.0, 8.0, 6.0)]).unwrap();
    assert_eq!(e.revision, rev);
    refresh(&mut e);
    assert_eq!(count(&e), n + 1, "a swap or undo to an equal revision rebuilds the cache");
}

#[test]
fn scene_gets_terrain_meshes() {
    let mut e = ed();
    plane(&mut e);
    let mut v = vec![];
    append_scene(&e, &mut v);
    assert!(!v.is_empty());
    assert!(v.iter().all(|m| m.element == TOPO_ELEMENT));
    assert!(v.iter().all(|m| !m.triangles.is_empty()));
    assert_eq!(e.sel_of_element(TOPO_ELEMENT), None);
    let all = e.scene_all();
    assert!(all.meshes.iter().any(|m| m.element == TOPO_ELEMENT));
}

#[test]
fn tags_by_material() {
    assert_eq!(tag_of("grass", false), 21);
    assert_eq!(tag_of("earth", false), 20);
    assert_eq!(tag_of("grass", true), ddc_render::TAG_SLAB);
}

#[test]
fn other_tool_disarms_topo() {
    let mut e = ed();
    arm(&mut e, Tool::Points, Lang::En);
    click(&mut e, 1.0, 1.0);
    assert_eq!(command(&e), Some("site.toposolid"));
    assert_eq!(hint_pair(&e), Some(("topo.points", "next")));
    e.set_mode(Mode::Polyline);
    assert!(e.topo.tool.is_none(), "the wall tool takes over");
    assert!(e.topo.pts.is_empty());
    assert!(
        !handle(&mut e, Event::Click(v2(0.0, 0.0))),
        "events go to the wall tool"
    );
}

#[test]
fn undo_while_drawing_removes_last_point() {
    let mut e = ed();
    plane(&mut e);
    arm(&mut e, Tool::Boundary, Lang::Ru);
    click(&mut e, 1.0, 1.0);
    click(&mut e, 5.0, 1.0);
    e.undo();
    assert_eq!(e.topo.pts.len(), 1);
    assert_eq!(n_topo(&e), 1, "the model is untouched");
}

#[test]
fn a_typed_elevation_is_in_project_units() {
    use crate::units::Units;
    let mut e = ed();
    plane(&mut e);
    for (u, text, z) in [
        (Units::Metric, "3000", 3.0),
        (Units::Metric, "3 m", 3.0),
        (Units::Metric, "-1500", -1.5),
        (Units::Imperial, "120", 3.048),
        (Units::Imperial, "10' 6\"", 3.2004),
    ] {
        e.set_units(u);
        arm(&mut e, Tool::Pad, Lang::En);
        typed(&mut e, text);
        assert!((e.topo.opts.pad_elevation - z).abs() < 1e-9, "{text}: {}", e.topo.opts.pad_elevation);
        let label = {
            for c in text.chars() {
                e.handle(Event::Char(c));
            }
            typed_label(&e).unwrap()
        };
        assert!(label.starts_with(text) && label.contains('='), "{label}");
        super::disarm(&mut e);
    }
    // no number: the elevation stays and the reason is said
    arm(&mut e, Tool::Pad, Lang::En);
    let was = e.topo.opts.pad_elevation;
    typed(&mut e, "3..5");
    assert_eq!(e.topo.opts.pad_elevation, was);
    assert!(e.status.is_some());
}

#[test]
fn flatten_without_change_adds_no_undo_step() {
    let mut e = ed();
    let id = plane(&mut e);
    e.run_op(op(move |m| m.add_topo_points(id, &[(12.0, 12.0, 3.0)])))
        .unwrap();
    arm(&mut e, Tool::Flatten, Lang::Ru);
    typed(&mut e, "0");
    // column x = 0 is already at elevation 0
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 21.0), (-1.0, 21.0)] {
        click(&mut e, x, y);
    }
    e.handle(Event::Key(Key::Enter));
    assert!(e.topo.pts.is_empty());
    super::disarm(&mut e);
    e.undo();
    assert_eq!(
        e.model.topo_points(id).unwrap().len(),
        25,
        "undo removes the added point"
    );
    assert!(!e.can_undo(), "the no-op flatten left no undo step");
}

fn src(points: Vec<(f64, f64, f64)>) -> ddc_io::topo::TopoSource {
    ddc_io::topo::TopoSource {
        points,
        ..Default::default()
    }
}

#[test]
fn georeferenced_survey_moves_to_project_origin() {
    let site = ddc_model::SiteProps::default();
    assert_eq!(
        survey_shift(&src(vec![(10.0, 20.0, 1.0)]), &site),
        None,
        "local survey stays"
    );
    let mut s = src(vec![
        (512345.6, 6123456.7, 101.0),
        (512400.0, 6123500.0, 102.0),
    ]);
    let sh = survey_shift(&s, &site).unwrap();
    assert!(sh.new_base);
    assert_eq!(sh.origin, (512300.0, 6123400.0, 0.0));
    apply_shift(&mut s, &sh);
    assert!((s.points[0].0 - 45.6).abs() < 1e-6 && (s.points[0].1 - 56.7).abs() < 1e-6);
    assert_eq!(s.points[0].2, 101.0);
    // explicit base point and north at 90°: survey north runs along project −X
    let based = ddc_model::SiteProps {
        north_deg: 90.0,
        base: (512000.0, 6123000.0, 100.0),
        ..Default::default()
    };
    let mut t = src(vec![(512000.0, 6123010.0, 101.0)]);
    let sh = survey_shift(&t, &based).unwrap();
    assert!(!sh.new_base);
    apply_shift(&mut t, &sh);
    let p = t.points[0];
    assert!((p.0 + 10.0).abs() < 1e-9 && p.1.abs() < 1e-9 && (p.2 - 1.0).abs() < 1e-12);
}

#[test]
fn import_far_survey_sets_base_point_in_one_undo_step() {
    let mut e = ed();
    let pts = vec![
        (512300.0, 6123400.0, 100.0),
        (512350.0, 6123400.0, 101.0),
        (512300.0, 6123450.0, 102.0),
    ];
    import_source(&mut e, "Survey", src(pts));
    let id = e.topo.active.expect("imported toposolid is active");
    let p = e.model.topo_points(id).unwrap();
    assert!(
        p.iter()
            .all(|q| q.1 .0.abs() < 100.0 && q.1 .1.abs() < 100.0),
        "near the origin"
    );
    let base = e.model.site().unwrap().base;
    assert_eq!((base.0, base.1), (512300.0, 6123400.0));
    e.undo();
    assert_eq!(n_topo(&e), 0);
    assert_eq!(
        e.model.site().unwrap().base.0,
        0.0,
        "one undo also restores the site"
    );
}

#[test]
fn contours_toggle_says_what_happened() {
    let mut e = ed();
    toggle_contours(&mut e);
    assert!(e.topo.hide_contours);
    assert_eq!(e.status.as_deref(), Some(crate::tr("sketch_hints.contours_none", &[]).as_str()));
    toggle_contours(&mut e);
    assert!(!e.topo.hide_contours);
}

#[test]
fn the_site_window_follows_undo_and_keeps_what_is_being_typed() {
    let mut e = ed();
    let north = |e: &Editor| e.topo.site_buf.as_ref().unwrap().north;
    window::sync_fields(&mut e, false);
    let turn = ddc_model::GeoEdit { north_deg: Some(30.0), ..Default::default() };
    e.run_op(op(move |m| m.edit_georef(&turn).map(|_| ()))).unwrap();
    window::sync_fields(&mut e, false);
    assert_eq!(north(&e), 30.0);
    e.undo();
    window::sync_fields(&mut e, true);
    assert_eq!(north(&e), 30.0, "a field being typed in is left alone");
    window::sync_fields(&mut e, false);
    assert_eq!(north(&e), 0.0, "Apply must not bring the undone value back");
    // typed and not applied: nothing in the project changed, so it stays
    e.topo.site_buf.as_mut().unwrap().north = 12.0;
    window::sync_fields(&mut e, false);
    assert_eq!(north(&e), 12.0);
}

#[test]
fn a_site_elevation_above_a_kilometre_is_taken() {
    use crate::units::{DecimalMark, Units};
    let got = super::typed_value(super::Tool::Points, "1500000", Units::Metric);
    assert_eq!(got, Ok(1500.0));
    let label = crate::units::typed_site_reading("1500000", Units::Metric, DecimalMark::Point);
    assert!(label.contains("= "), "{label}");
}

#[test]
fn an_outline_that_crosses_itself_builds_no_pad() {
    let mut e = ed();
    let id = plane(&mut e);
    arm(&mut e, Tool::Pad, Lang::En);
    for (x, y) in [(6.0, 6.0), (14.0, 14.0), (14.0, 6.0), (6.0, 12.0)] {
        click(&mut e, x, y);
    }
    e.handle(Event::Key(Key::Enter));
    assert!(e.model.pads(id).unwrap().is_empty());
    assert_eq!(e.status, Some(e.topo.t("topo.err.cross")));
    assert_eq!(e.topo.pts.len(), 4, "the points stay for a fix");
}

#[test]
fn a_terrain_file_with_a_crossing_boundary_is_taken_and_the_place_named() {
    let mut e = ed();
    let mut src = ddc_io::topo::TopoSource::default();
    for j in 0..5 {
        for i in 0..5 {
            src.points.push((i as f64 * 2.0, j as f64 * 2.0, 0.0));
        }
    }
    src.boundary = vec![(0.0, 0.0), (8.0, 8.0), (8.0, 0.0), (0.0, 6.0)];
    super::import_source(&mut e, "survey", src);
    assert_eq!(n_topo(&e), 1, "{:?}", e.status);
    let at = crate::units::fmt_num(24.0 / 7.0, 2);
    let said = e.topo.t("topo_import.topo.crossed").replace("{x}", &at).replace("{y}", &at);
    assert!(e.status.as_deref().is_some_and(|s| s.contains(&said)), "{:?}", e.status);
}
