// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The same model with the scene origin at zero and forced away from it: every scene point must
//! move by exactly the origin. A cast that skips the origin stays where it was.

use crate::edit3d::pick::{Cat, Target};
use crate::edit3d::scene3d::{self, compose};
use crate::editor::Editor;
use crate::scene_origin::SceneOrigin;
use ddc_render::glam::Vec3;

/// Exact in f32 and f64, so the shift itself adds no error.
const FORCED: SceneOrigin = SceneOrigin { x: 1234.5, y: -987.25, z: 0.0 };

/// Vertices of the provider bodies of `t`, in scene order.
fn points(ed: &mut Editor, t: Target) -> Vec<Vec3> {
    let (sc, targets) = compose(ed);
    sc.meshes
        .iter()
        .filter(|m| scene3d::target_of(m.element, &targets) == Some(Some(t)))
        .flat_map(|m| m.positions.iter().map(|p| Vec3::from_array(*p)))
        .collect()
}

/// The bodies of `targets` follow the origin.
fn assert_follows(ed: &mut Editor, targets: &[Target]) {
    for &t in targets {
        ed.plan_origin = SceneOrigin::default();
        let near = points(ed, t);
        ed.plan_origin = FORCED;
        let far = points(ed, t);
        assert!(!near.is_empty(), "{t:?} is not in the scene");
        assert_eq!(near.len(), far.len(), "{t:?}");
        for (n, f) in near.iter().zip(&far) {
            let w = FORCED.to_world(*f);
            let d = [w[0] - f64::from(n.x), w[1] - f64::from(n.y), w[2] - f64::from(n.z)];
            assert!(d.iter().all(|d| d.abs() < 1e-3), "{t:?}: {n} became {f}");
        }
    }
    ed.plan_origin = SceneOrigin::default();
}

#[test]
fn columns_beams_and_roofs_follow_the_scene_origin() {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let mt = match ed.model.member_types().unwrap().first() {
        Some(t) => t.0,
        None => ed.model.add_catalog_member_type("R 400x400").unwrap(),
    };
    let column = ed
        .model
        .add_column(&ddc_model::ColumnSpec {
            level: lv,
            top_level: None,
            member_type: mt,
            structural: true,
            at: (2.0, 3.0),
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.3,
            top_at: None,
        })
        .unwrap();
    let beam = ed
        .model
        .add_beam(&ddc_model::BeamSpec {
            top_level: None,
            level: lv,
            member_type: mt,
            a: (0.0, 1.0, 3.0),
            b: (4.0, 2.0, 3.0),
            bulge: 0.0,
            yjust: ddc_model::Just::Center,
            zjust: ddc_model::Just::Center,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: ddc_model::BeamJoin::default(),
            join_end: ddc_model::BeamJoin::default(),
        })
        .unwrap();
    let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
    let st = ed.model.add_slab_type("S origin", &layer).unwrap();
    let roof = ed
        .model
        .add_roof(&ddc_model::RoofSpec {
            level: lv,
            slab_type: st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.2,
            kind: ddc_model::RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)],
                slopes: vec![Some(30.0); 4],
                mansard: None,
            },
        })
        .unwrap();
    ed.reload().unwrap();
    let targets = [Target::new(Cat::Column, column), Target::new(Cat::Beam, beam), Target::new(Cat::Roof, roof)];
    assert_follows(&mut ed, &targets);
}

/// Every mesh of the active level's bodies (walls, openings, curtain walls, slabs).
fn walls_follow(ed: &mut Editor) {
    let flat = |ed: &Editor| -> Vec<Vec3> {
        ed.scene().meshes.iter().flat_map(|m| m.positions.iter().map(|p| Vec3::from_array(*p))).collect()
    };
    ed.plan_origin = SceneOrigin::default();
    let near = flat(ed);
    ed.plan_origin = FORCED;
    let far = flat(ed);
    ed.plan_origin = SceneOrigin::default();
    assert!(!near.is_empty());
    assert_eq!(near.len(), far.len());
    for (n, f) in near.iter().zip(&far) {
        let w = FORCED.to_world(*f);
        let d = [w[0] - f64::from(n.x), w[1] - f64::from(n.y), w[2] - f64::from(n.z)];
        assert!(d.iter().all(|d| d.abs() < 1e-3), "{n} became {f}");
    }
}

#[test]
fn walls_openings_and_slabs_follow_the_scene_origin() {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let wt = ed.types[0].id;
    let wall = ed
        .model
        .add_wall(&ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (8.0, 1.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    ed.model
        .add_opening(wall, &ddc_model::OpeningSpec {
            along: 2.0,
            width: 1.2,
            sill: 0.9,
            height: 1.4,
            kind: "window".into(),
        })
        .unwrap();
    ed.reload().unwrap();
    walls_follow(&mut ed);
}

#[test]
fn pipe_and_duct_bodies_follow_the_scene_origin() {
    use ddc_geom::mep::{Domain, Section, Shape, SystemKind};
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let air = ed.model.add_mep_system("Supply", SystemKind::SupplyAir).unwrap();
    let water = ed.model.add_mep_system("Cold", SystemKind::ColdWater).unwrap();
    for (d, sys, y) in [(Domain::Duct, air, 1.0), (Domain::Pipe, water, 2.0)] {
        let sec = Section::new(d, Shape::Round { d: 0.1 });
        let run = ddc_model::RunSpec::new(sys, lv, sec, vec![(0.0, y, 2.5), (4.0, y, 2.5), (4.0, y + 3.0, 2.5)]);
        ed.model.add_mep_run(&run).unwrap();
    }
    ed.reload().unwrap();
    let mut flat = |o: SceneOrigin| -> Vec<Vec3> {
        ed.plan_origin = o;
        let sc = crate::mep3d::scene(&mut ed);
        sc.meshes.iter().flat_map(|m| m.positions.iter().map(|p| Vec3::from_array(*p))).collect()
    };
    let (near, far) = (flat(SceneOrigin::default()), flat(FORCED));
    assert!(!near.is_empty());
    assert_eq!(near.len(), far.len());
    for (n, f) in near.iter().zip(&far) {
        let w = FORCED.to_world(*f);
        let d = [w[0] - f64::from(n.x), w[1] - f64::from(n.y), w[2] - f64::from(n.z)];
        assert!(d.iter().all(|d| d.abs() < 1e-3), "{n} became {f}");
    }
}

/// Grips stand where the body stands, and a plan drag of an end writes the same model.
#[test]
fn grips_and_their_drags_follow_the_scene_origin() {
    use crate::edit3d::grips::{self, Role3};
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let wt = ed.types[0].id;
    let wall = ed
        .model
        .add_wall(&ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (8.0, 1.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    let window = ed
        .model
        .add_opening(wall, &ddc_model::OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() })
        .unwrap();
    let shift = |f: Vec3, n: Vec3| {
        let w = FORCED.to_world(f);
        let d = [w[0] - f64::from(n.x), w[1] - f64::from(n.y), w[2] - f64::from(n.z)];
        assert!(d.iter().all(|d| d.abs() < 1e-3), "{n} became {f}");
    };
    for t in [Target::new(Cat::Wall, wall), Target::new(Cat::Opening, window)] {
        let near = grips::grips_of(&ed.model, SceneOrigin::default(), t);
        let far = grips::grips_of(&ed.model, FORCED, t);
        assert!(!near.is_empty());
        assert_eq!(near.len(), far.len());
        for (n, f) in near.iter().zip(&far) {
            shift(f.pos, n.pos);
            shift(f.anchor, n.anchor);
            let to = Vec3::new(0.5, 0.25, 0.0);
            let a = grips::preview(&ed.model, SceneOrigin::default(), n, n.pos + to).unwrap();
            let b = grips::preview(&ed.model, FORCED, f, f.pos + to).unwrap();
            for (n, f) in a.iter().flatten().zip(b.iter().flatten()) {
                shift(*f, *n);
            }
        }
    }
    let end = grips::grips_of(&ed.model, FORCED, Target::new(Cat::Wall, wall))
        .into_iter()
        .find(|g| matches!(&g.role, Role3::Plan(p) if p.role == crate::grips::Role::End(1)))
        .unwrap();
    grips::apply(&mut ed.model, FORCED, &end, end.pos + Vec3::new(1.0, 0.0, 0.0)).unwrap();
    let b: (f64, f64) = ed.model.sql().query_row("SELECT bx, by FROM wall WHERE id=?1", [wall], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!((b.0 - 9.0).abs() < 1e-3 && (b.1 - 1.0).abs() < 1e-3, "{b:?}");
}

#[test]
fn a_linked_model_is_placed_relative_to_the_scene_origin() {
    let xf = ddc_model::links::Transform::default();
    let a = [12.0, -7.0, 4.0];
    let at = |o: SceneOrigin| crate::links_ui::source::matrix(&xf, o, a).w_axis.truncate();
    let w = FORCED.to_world(at(FORCED));
    let n = at(SceneOrigin::default());
    assert!((w[0] - f64::from(n.x)).abs() < 1e-3 && (w[1] - f64::from(n.y)).abs() < 1e-3 && (w[2] - f64::from(n.z)).abs() < 1e-3);
}

/// A building on national coordinates, seen through its own origin, is the building at zero:
/// the same mesh and the same measured points, within 0.1 mm.
#[test]
fn a_far_building_shows_and_measures_like_the_same_one_at_zero() {
    use crate::edit3d::measure_tool::model_point;
    const AT: (f64, f64) = (500_000.0, 5_800_000.0);
    let build = |at: (f64, f64)| -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        let (level, wall_type) = (ed.level, ed.types[0].id);
        ed.model
            .add_wall(&ddc_model::WallSpec {
                a: at,
                b: (at.0 + 8.0, at.1 + 1.0),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type,
                offset0: None,
            })
            .unwrap();
        ed.reload().unwrap();
        ed
    };
    let flat = |ed: &Editor| -> Vec<Vec3> {
        ed.scene().meshes.iter().flat_map(|m| m.positions.iter().map(|p| Vec3::from_array(*p))).collect()
    };
    let near = build((0.0, 0.0));
    let mut far = build(AT);
    far.plan_origin = SceneOrigin::default().follow([AT.0 + 4.0, AT.1 + 0.5]);
    assert_ne!(far.plan_origin, SceneOrigin::default());
    // the origin is rounded to whole kilometres, so it is exactly `AT` here
    let (a, b) = (flat(&near), flat(&far));
    assert!(!a.is_empty());
    assert_eq!(a.len(), b.len());
    for (n, f) in a.iter().zip(&b) {
        assert!((*n - *f).length() < 1e-4, "{n} became {f}");
        let (p, q) = (model_point(*n, near.scene_origin()), model_point(*f, far.scene_origin()));
        assert!((q[0] - AT.0 - p[0]).abs() < 1e-4 && (q[1] - AT.1 - p[1]).abs() < 1e-4 && (q[2] - p[2]).abs() < 1e-4);
    }
}

/// Edits made in the 3D view land on the model point under the cursor, however far the model is.
#[test]
fn a_move_and_a_mirror_in_a_far_scene_write_true_model_coordinates() {
    use crate::edit3d::xform::{self, Xform};
    const AT: (f64, f64) = (500_000.0, 5_800_000.0);
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wall_type) = (ed.level, ed.types[0].id);
    let wall = ed
        .model
        .add_wall(&ddc_model::WallSpec {
            a: AT,
            b: (AT.0 + 8.0, AT.1),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .unwrap();
    let o = SceneOrigin::default().follow([AT.0, AT.1]);
    let ts = [Target::new(Cat::Wall, wall)];
    let ends = |ed: &Editor| -> (f64, f64, f64, f64) {
        ed.model
            .sql()
            .query_row("SELECT ax, ay, bx, by FROM wall WHERE id=?1", [wall], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
    };
    xform::apply(&mut ed.model, o, &ts, &Xform::Move(Vec3::new(0.0, 0.25, 0.0)), false).unwrap();
    let w = ends(&ed);
    assert!((w.1 - AT.1 - 0.25).abs() < 1e-4 && (w.3 - AT.1 - 0.25).abs() < 1e-4, "{w:?}");
    // mirrored in the plane across the wall at 10 m from the scene origin
    let mirror = Xform::Mirror { a: Vec3::new(10.0, 0.0, 0.0), b: Vec3::new(10.0, 1.0, 0.0) };
    xform::apply(&mut ed.model, o, &ts, &mirror, false).unwrap();
    let w = ends(&ed);
    let (lo, hi) = (w.0.min(w.2), w.0.max(w.2));
    assert!((lo - AT.0 - 12.0).abs() < 1e-4 && (hi - AT.0 - 20.0).abs() < 1e-4, "{w:?}");
}

#[test]
fn camera_cuts_and_saved_views_stay_in_the_model_when_the_origin_moves() {
    use crate::view3d::saved::{apply_spec, spec_of};
    let far = SceneOrigin::default().follow([500_000.0, 5_800_000.0]);
    let near = SceneOrigin::default();
    let at = Vec3::new(12.5, -3.0, 1.25);
    let bx = ddc_render::Aabb { min: at - Vec3::ONE, max: at + Vec3::ONE };

    let mut view = crate::viewport::Viewport::default();
    view.nav.origin = Some(far);
    view.camera.target = at;
    view.section_box = Some(bx);
    let world = far.to_world(at);
    let other = SceneOrigin { x: far.x - 1000.0, y: far.y + 2000.0, z: 3.0 };
    crate::view3d::rebase(&mut view, other);
    let shows = other.to_world(view.camera.target);
    assert!((0..3).all(|k| (shows[k] - world[k]).abs() < 1e-4), "{shows:?} {world:?}");
    assert_eq!(view.section_box.unwrap().min, view.camera.target - Vec3::ONE);

    // the same view saved far out and near the zero differs by the distance, to 0.1 mm
    let save = |o| spec_of("v", &view.camera, Some(bx), &view.nav, [], o);
    let (a, b) = (save(near), save(far));
    for (k, d) in [far.x, far.y, far.z].into_iter().enumerate() {
        assert!((b.camera.target[k] - a.camera.target[k] - d).abs() < 1e-4);
        assert!((b.section_box.unwrap().0[k] - a.section_box.unwrap().0[k] - d).abs() < 1e-4);
    }
    let (mut cam, mut cut, mut nav) = (Default::default(), None, Default::default());
    apply_spec(&b, &mut cam, &mut cut, &mut nav, far);
    assert!((cam.target - view.camera.target).length() < 1e-4);
    assert!((cut.unwrap().max - bx.max).length() < 1e-4);
}

#[test]
fn a_section_reads_a_far_grip_at_its_place_on_the_drawing() {
    use crate::section_edit::Frame;
    let v = |x, y| ddc_geom::v2(x, y);
    let far = SceneOrigin::default().follow([500_000.0, 5_800_000.0]);
    let near = SceneOrigin::default();
    let p = Vec3::new(3.25, 1.5, 2.75);
    let on = |o: SceneOrigin| Frame::new(1, v(o.x, o.y), v(o.x + 10.0, o.y), o).unwrap().project(p);
    assert!((on(far) - on(near)).len() < 1e-4, "{:?} {:?}", on(far), on(near));
}

/// A wall far from zero, the model about its own scene origin.
fn far_wall() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let (lv, wt) = (ed.level, ed.types[0].id);
    ed.model
        .add_wall(&ddc_model::WallSpec {
            a: (500_000.0, 5_800_000.0),
            b: (500_006.0, 5_800_000.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    ed.plan_origin = SceneOrigin { x: 500_000.0, y: 5_800_000.0, z: 0.0 };
    ed.reload().unwrap();
    ed
}

fn scene_points(ed: &Editor) -> Vec<[f32; 3]> {
    ed.scene().meshes.iter().flat_map(|m| m.positions.clone()).collect()
}

#[test]
fn a_copy_of_the_editor_draws_about_the_same_origin() {
    let ed = far_wall();
    let near = scene_points(&ed);
    assert!(!near.is_empty() && near.iter().all(|p| p[0].abs() < 100.0 && p[1].abs() < 100.0), "{near:?}");
    let copy = crate::ai::render_off::copy_of(&ed, Default::default()).unwrap();
    assert_eq!(copy.plan_origin, ed.plan_origin);
    assert_eq!(scene_points(&copy), near);
}

#[test]
fn grid_axes_and_the_opening_ray_of_a_far_model_are_taken_in_the_scene() {
    let mut ed = far_wall();
    let grid = ddc_model::GridSpec::line("A", (500_002.0, 5_799_995.0), (500_002.0, 5_800_005.0));
    ed.model.add_grid(&grid).unwrap();
    assert_eq!(crate::edit3d::straight_axes(&ed), vec![((2.0, -5.0), (2.0, 5.0))]);
    let wall = ed.walls[0].id;
    ed.model
        .add_opening(wall, &ddc_model::OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "void".into() })
        .unwrap();
    ed.reload().unwrap();
    // straight at the hole from the south, in scene coordinates
    let o = ed.plan_origin.to_world(Vec3::new(2.6, -5.0, 1.5));
    assert!(crate::opening_tool::void_under_ray(&ed, o, [0.0, 1.0, 0.0], f64::INFINITY).is_some());
}

#[test]
fn opening_a_far_building_draws_the_picture_of_the_near_one() {
    let points = |x: f64, y: f64| {
        let mut ed = Editor::new_in_memory().unwrap();
        let (level, wall_type) = (ed.level, ed.types[0].id);
        for (a, b) in [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0))] {
            let (a, b) = ((a.0 + x, a.1 + y), (b.0 + x, b.1 + y));
            ed.model
                .add_wall(&ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
                .unwrap();
        }
        ed.reload().unwrap();
        // in the frame of the building itself
        let o = ed.plan_origin;
        scene_points(&ed)
            .into_iter()
            .map(|p| {
                let w = o.to_world(Vec3::from_array(p));
                [w[0] - x, w[1] - y, w[2]]
            })
            .collect::<Vec<_>>()
    };
    let near = points(0.0, 0.0);
    assert!(!near.is_empty());
    for (x, y) in [(500_000.0, 5_800_000.0), (-5_000_000.0, 5_000_000.0)] {
        let far = points(x, y);
        assert_eq!(far.len(), near.len());
        let off = near.iter().zip(&far).flat_map(|(n, f)| (0..3).map(move |i| (n[i] - f[i]).abs()));
        let off = off.fold(0.0, f64::max);
        assert!(off < 1e-4, "{x} {y}: {off} m");
    }
}

fn walls_at(at: &[(f64, f64)]) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wall_type) = (ed.level, ed.types[0].id);
    for &(x, y) in at {
        let (a, b) = ((x, y), (x + 6.0, y));
        ed.model
            .add_wall(&ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
            .unwrap();
    }
    ed.reload().unwrap();
    ed
}

#[test]
fn a_stray_object_does_not_take_the_origin_from_the_building() {
    let near = walls_at(&[(0.0, 0.0), (0.0, 4.0), (1_000_000.0, 1_000_000.0)]);
    assert_eq!((near.plan_origin.x, near.plan_origin.y), (0.0, 0.0));
    let far = walls_at(&[(500_000.0, 5_800_000.0), (500_000.0, 5_800_004.0), (0.0, 0.0)]);
    assert_eq!((far.plan_origin.x, far.plan_origin.y), (500_000.0, 5_800_000.0));
}

fn add_mesh(ed: &Editor, x: f64, y: f64, vertices: usize) {
    let positions: Vec<u8> = (0..vertices).flat_map(|_| [x, y, 0.0]).flat_map(f64::to_le_bytes).collect();
    ed.model
        .sql()
        .execute(
            "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,'Generic','m',?2,x'')",
            rusqlite::params![ed.level, positions],
        )
        .unwrap();
}

/// Pages SQLite has fetched from its cache since the last call.
fn pages_fetched(ed: &Editor) -> i32 {
    let (mut now, mut high) = (0, 0);
    // SAFETY: the handle lives as long as the model, and the call only reads its counters
    unsafe {
        rusqlite::ffi::sqlite3_db_status(
            ed.model.sql().handle(),
            rusqlite::ffi::SQLITE_DBSTATUS_CACHE_HIT,
            &mut now,
            &mut high,
            1,
        );
    }
    now
}

#[test]
fn the_bounds_of_large_meshes_are_read_without_their_blobs() {
    let ed = Editor::new_in_memory().unwrap();
    // 2.4 MB each: some 600 pages
    for k in 0..3 {
        add_mesh(&ed, 500_000.0 + f64::from(k), 5_800_000.0, 100_000);
    }
    pages_fetched(&ed);
    let bounds = crate::scene_origin::plan_bounds(&ed.model).unwrap();
    let pages = pages_fetched(&ed);
    assert_eq!(bounds, [[500_000.0, 5_800_000.0], [500_002.0, 5_800_000.0]]);
    assert!(pages < 300, "{pages} pages");
    // the counter does see a blob that is loaded
    let mut st = ed.model.sql().prepare("SELECT substr(positions, 1, 16) FROM mesh").unwrap();
    assert_eq!(st.query_map([], |r| r.get::<_, Vec<u8>>(0)).unwrap().count(), 3);
    let whole = pages_fetched(&ed);
    assert!(whole > 1000, "{whole} pages");
}

#[test]
fn the_slab_thickness_grip_of_a_far_model_is_in_the_scene() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
    let slab_type = ed.model.add_slab_type("S grip", &layer).unwrap();
    let ring = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)].map(|(x, y)| (x + 500_000.0, y + 5_800_000.0));
    let slab = ed
        .model
        .add_slab(&ddc_model::SlabSpec { level, outer: ring.to_vec(), holes: vec![], offset: 0.0, slab_type })
        .unwrap();
    ed.reload().unwrap();
    let grips = crate::edit3d::grips::grips_of(&ed.model, ed.scene_origin(), Target::new(Cat::Slab, slab));
    assert!(!grips.is_empty());
    assert!(grips.iter().all(|g| g.pos.x.abs() < 100.0 && g.pos.y.abs() < 100.0 && g.anchor.x.abs() < 100.0));
}

/// Prints the read time on a file of half a gigabyte of meshes (past the test capture).
#[test]
fn the_bounds_of_a_half_gigabyte_of_meshes_are_timed() {
    let ed = Editor::new_in_memory().unwrap();
    // 100 meshes of 4.8 MB
    for k in 0..100 {
        add_mesh(&ed, 500_000.0 + f64::from(k), 5_800_000.0, 200_000);
    }
    let path = std::env::temp_dir().join(format!("ddc_mesh_bounds_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let path_str = path.to_str().unwrap();
    ed.model.sql().execute("VACUUM INTO ?1", [path_str]).unwrap();
    drop(ed);
    let model = ddc_model::Model::open(path_str).unwrap();
    let started = std::time::Instant::now();
    let bounds = crate::scene_origin::plan_bounds(&model).unwrap();
    let took = started.elapsed();
    drop(model);
    let _ = std::fs::remove_file(&path);
    let line = format!("MESH-BOUNDS-TIME 100 meshes 480 MB: {} ms\n", took.as_millis());
    std::io::Write::write_all(&mut std::io::stderr(), line.as_bytes()).unwrap();
    assert_eq!(bounds, [[500_000.0, 5_800_000.0], [500_099.0, 5_800_000.0]]);
}
