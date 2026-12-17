// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Point cloud acceptance: a survey file read from disk lands on known model coordinates, the
//! floor pick makes a level at the scan floor, and the signed deviation faces outward on the
//! walls, slabs and columns the model really builds.

use crate::editor::Editor;
use crate::pointcloud::{self as pc, Entry, TEST_LOCK};
use crate::pointcloud_fit as fit;
use ddc_io::pointcloud::analysis::Mesh;
use ddc_io::pointcloud::Cloud;
use ddc_model::{ColumnSpec, LayerSpec, SlabSpec, WallSpec};
use std::sync::Arc;

type Tri = [[f64; 3]; 3];

fn clear() {
    while !pc::clouds().is_empty() {
        pc::remove(0);
    }
    pc::set_heat(None);
    pc::set_floor_pick(false);
    pc::set_scene_z0(0.0);
}

fn near(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() <= tol)
}

/// A survey PLY: the south face (y = -0.1 in the model) of an 8 m wall, scanned at E 500001..500007,
/// N 5399999.9, z 0.5..2.5.
fn survey_ply() -> (std::path::PathBuf, Vec<[f64; 3]>) {
    let mut pts = vec![];
    for i in 0..=12 {
        for k in 0..=4 {
            pts.push([500_001.0 + i as f64 * 0.5, 5_399_999.9, 0.5 + k as f64 * 0.5]);
        }
    }
    let mut s = format!(
        "ply\nformat ascii 1.0\nelement vertex {}\nproperty double x\nproperty double y\nproperty double z\nend_header\n",
        pts.len()
    );
    for p in &pts {
        s.push_str(&format!("{:.3} {:.3} {:.3}\n", p[0], p[1], p[2]));
    }
    let dir = std::env::temp_dir().join(format!("ddc-pc-accept-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("survey.ply");
    std::fs::write(&path, s).unwrap();
    (path, pts)
}

/// A project with an 8 m wall (0.2 m thick, axis y = 0, 3 m high), a slab (x 10..14, y 0..4,
/// top at 0) and a column at (20, 0), all on level 0.
fn model() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L0", 0.0).unwrap();
    let layer = LayerSpec { material: "masonry".into(), thickness: 0.2 };
    let wt = ed.model.add_wall_type("W200", &[layer]).unwrap();
    ed.model
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (8.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    let (st, _) = ed.model.default_slab_type().unwrap();
    ed.model
        .add_slab(&SlabSpec {
            level: lv,
            slab_type: st,
            offset: 0.0,
            outer: vec![(10.0, 0.0), (14.0, 0.0), (14.0, 4.0), (10.0, 4.0)],
            holes: vec![],
        })
        .unwrap();
    let (mt, _) = ed.model.default_member_type().unwrap();
    ed.model
        .add_column(&ColumnSpec {
            level: lv,
            top_level: None,
            member_type: mt,
            structural: true,
            at: (20.0, 0.0),
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    ed.level = lv;
    ed.reload().unwrap();
    ed
}

fn bounds(tris: &[Tri]) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for t in tris {
        for p in t {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    (lo, hi)
}

fn scan_of(pts: Vec<[f32; 3]>) -> Entry {
    let c = Cloud { pos: pts, ..Default::default() };
    Entry {
        r: ddc_io::pointcloud::PointCloudRef::new("probe.las"),
        data: Arc::new(pc::Data::new(c)),
    }
}

#[test]
fn a_survey_file_lands_on_the_model_coordinates_it_was_measured_for() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear();
    let (path, survey) = survey_ply();
    let e = pc::load(&path, &crate::jobs::Progress::new()).unwrap();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    assert_eq!(e.data.cloud.len(), survey.len());

    // the import moves the survey corner to the project origin, whole metres
    assert_eq!(e.r.offset, [-500_001.0, -5_399_999.0, 0.0]);
    for (i, s) in survey.iter().enumerate() {
        assert!(near(e.data.cloud.world(i), *s, 1e-3), "file point {i}: {:?}", e.data.cloud.world(i));
        let want = [s[0] - 500_001.0, s[1] - 5_399_999.0, s[2]];
        assert!(near(e.r.place(e.data.cloud.world(i)), want, 1e-3), "placed point {i}");
    }

    // what the renderer is given (scene = project coordinates) spans exactly that box
    let v = pc::select_points(std::slice::from_ref(&e), [3.0, -6.0, 5.0], None, usize::MAX);
    assert_eq!(v.len(), survey.len());
    let lo = (0..3).map(|k| v.iter().map(|p| p.pos[k]).fold(f32::INFINITY, f32::min)).collect::<Vec<_>>();
    let hi = (0..3).map(|k| v.iter().map(|p| p.pos[k]).fold(f32::NEG_INFINITY, f32::max)).collect::<Vec<_>>();
    assert!((lo[0] - 0.0).abs() < 1e-3 && (hi[0] - 6.0).abs() < 1e-3, "{lo:?} {hi:?}");
    assert!((lo[1] - 0.9).abs() < 1e-3 && (hi[1] - 0.9).abs() < 1e-3, "{lo:?} {hi:?}");
    assert!((lo[2] - 0.5).abs() < 1e-3 && (hi[2] - 2.5).abs() < 1e-3, "{lo:?} {hi:?}");

    // aligned by hand (the user's offset): the scan is the wall's south face, deviation zero
    let mut ed = model();
    let (tris, n) = fit::triangles(&mut ed, &[]);
    let wall: Vec<Tri> = tris.iter().filter(|t| t.iter().all(|p| p[0] < 9.0)).copied().collect();
    let (wlo, whi) = bounds(&wall);
    assert!(near(wlo, [0.0, -0.1, 0.0], 1e-6) && near(whi, [8.0, 0.1, 3.0], 1e-6), "{wlo:?} {whi:?}");
    let mut placed = e.clone();
    placed.r.offset = [-500_000.0, -5_400_000.0, 0.0];
    placed.r.pivot = [0.0; 3];
    for i in 0..survey.len() {
        let p = placed.r.place(placed.data.cloud.world(i));
        assert!((p[1] - wlo[1]).abs() < 1e-3, "scan y {} is the wall face y {}", p[1], wlo[1]);
    }
    let h = fit::measure(tris, n, &[placed], 0.005, 0.05, &mut |_, _| true).unwrap();
    assert_eq!(h.stats.n, survey.len());
    assert!(h.stats.max < 1e-3, "{:?}", h.stats);

    // turned by 90 degrees the cloud turns about its corner and stays at the project, not at
    // the other side of the country; picking by ray finds it where it is drawn
    let mut turned = e.clone();
    turned.r.rotation_deg = 90.0;
    for i in 0..survey.len() {
        let p = turned.r.place(turned.data.cloud.world(i));
        assert!(p[0].abs() < 20.0 && p[1].abs() < 20.0, "point {i} went to {p:?}");
    }
    pc::add(turned);
    // file point (E 500004, N 5399999.9) is 3 m / 0.9 m from the corner: turned to (-0.9, 3)
    let got = pc::ray_pick([-0.9, 3.0, 10.0], [0.0, 0.0, -1.0], (0.03, 0.0), &|_| true).expect("a scan point");
    assert!(near(got, [-0.9, 3.0, 2.5], 1e-3), "{got:?}");
    clear();
}

#[test]
fn pick_a_floor_in_3d_makes_a_level_at_the_scan_floor() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear();
    // a 10 x 10 m scan floor at file height 0.5, placed 2 m up: the floor is at 2.5
    let mut pts = vec![];
    for i in 0..=200 {
        for j in 0..=200 {
            pts.push([i as f32 * 0.05, j as f32 * 0.05, 0.5]);
        }
    }
    let mut e = scan_of(pts);
    e.r.offset = [0.0, 0.0, 2.0];
    pc::add(e);
    let mut ed = model();
    let mut view = crate::viewport::Viewport::new();
    // a click ray from above and in front, meeting the floor at about (3, 0.45)
    view.click_ray = Some(([3.0, -4.0, 6.0], [0.0, 7.0, -5.5]));
    // not armed: the click is a selection click and no level appears
    let before = ed.levels().len();
    assert_eq!(pc::after_show_3d(&mut ed, &view, Some(None)), Some(None));
    assert_eq!(ed.levels().len(), before);
    pc::set_floor_pick(true);
    assert_eq!(pc::after_show_3d(&mut ed, &view, Some(None)), None, "the click is used up");
    assert!(!pc::floor_pick(), "one level per arming");
    let lv = ed.levels();
    assert_eq!(lv.len(), before + 1, "{lv:?}");
    let made = lv.iter().find(|l| (l.2 - 2.5).abs() < 1e-3).unwrap_or_else(|| panic!("no level at 2.5: {lv:?}"));
    // walls drawn on it start at that height in the scene
    let layer = LayerSpec { material: "masonry".into(), thickness: 0.2 };
    let wt = ed.model.add_wall_type("W2", &[layer]).unwrap();
    ed.model
        .add_wall(&WallSpec {
            a: (30.0, 0.0),
            b: (34.0, 0.0),
            level: made.0,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    ed.reload().unwrap();
    let (tris, _) = fit::triangles(&mut ed, &[]);
    let up: Vec<Tri> = tris.into_iter().filter(|t| t.iter().all(|p| p[0] > 29.0)).collect();
    let (lo, hi) = bounds(&up);
    assert!((lo[2] - 2.5).abs() < 1e-6 && (hi[2] - 5.5).abs() < 1e-6, "{lo:?} {hi:?}");
    // the 3D view now stands on the new level: its click rays start 2.5 m lower in the scene,
    // and a floor scanned at project z 5.5 still makes a level at 5.5
    pc::set_scene_z0(ed.elevation);
    let mut upper = vec![];
    for i in 0..=100 {
        for j in 0..=100 {
            upper.push([20.0 + i as f32 * 0.05, j as f32 * 0.05, 5.5]);
        }
    }
    pc::add(scan_of(upper));
    pc::set_floor_pick(true);
    view.click_ray = Some(([22.0, 2.0, 4.0], [0.0, 0.0, -1.0]));
    pc::after_show_3d(&mut ed, &view, Some(None));
    let lv = ed.levels();
    assert!(lv.iter().any(|l| (l.2 - 5.5).abs() < 1e-3), "no level at 5.5: {lv:?}");
    pc::set_scene_z0(ed.elevation);
    // a click on a wall of the scan or on nothing makes no level
    pc::set_floor_pick(true);
    view.click_ray = Some(([50.0, 50.0, 6.0], [0.0, 0.0, -1.0]));
    let n = ed.levels().len();
    pc::after_show_3d(&mut ed, &view, Some(None));
    assert_eq!(ed.levels().len(), n);
    pc::set_floor_pick(false);
    clear();
}

/// Points `d` metres off every face of the box `(lo, hi)` (`d` > 0 outside, < 0 inside), 10 cm
/// from its edges so the nearest face is the one the point faces.
fn around_box(lo: [f64; 3], hi: [f64; 3], d: f64) -> Vec<[f32; 3]> {
    let mut out = vec![];
    let m = 0.1;
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for side in [false, true] {
            let at = if side { hi[axis] + d } else { lo[axis] - d };
            let steps = |k: usize| {
                let (a, b) = (lo[k] + m, hi[k] - m);
                let n = (((b - a) / 0.1).floor() as usize).clamp(1, 40);
                (0..=n).map(move |i| a + (b - a) * i as f64 / n as f64)
            };
            for a in steps(u) {
                for b in steps(v) {
                    let mut p = [0.0; 3];
                    p[axis] = at;
                    p[u] = a;
                    p[v] = b;
                    out.push([p[0] as f32, p[1] as f32, p[2] as f32]);
                }
            }
        }
    }
    out
}

#[test]
fn signed_deviation_faces_outward_on_walls_slabs_and_columns() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear();
    let mut ed = model();
    let (tris, n) = fit::triangles(&mut ed, &[]);
    assert!(n >= 3, "wall, slab and column give bodies: {n}");
    let groups: [(&str, f64, f64); 3] = [("wall", -1.0, 9.0), ("slab", 9.0, 15.0), ("column", 15.0, 25.0)];
    for (name, x0, x1) in groups {
        let body: Vec<Tri> = tris.iter().filter(|t| t.iter().all(|p| p[0] > x0 && p[0] < x1)).copied().collect();
        assert!(!body.is_empty(), "{name}: no triangles");
        let (lo, hi) = bounds(&body);
        let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        // every face of these convex bodies looks away from the middle
        for (i, t) in body.iter().enumerate() {
            let (a, b) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]);
            let nrm = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let c = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0];
            let out = nrm[0] * (c[0] - mid[0]) + nrm[1] * (c[1] - mid[1]) + nrm[2] * (c[2] - mid[2]);
            assert!(out > 0.0, "{name}: triangle {i} {t:?} faces inward");
        }
        // a scan 1 cm outside every face is in front (+), 1 cm inside is behind (-)
        let mesh = Mesh::new(body.clone(), 0.05);
        for (d, sign) in [(0.01, 1.0), (-0.01, -1.0)] {
            let probe = around_box(lo, hi, d);
            assert!(!probe.is_empty());
            let h = fit::measure(body.clone(), 1, &[scan_of(probe.clone())], 0.005, 0.05, &mut |_, _| true).unwrap();
            let dev = &h.per[0].1;
            let bad = dev.iter().filter(|v| v.is_nan() || (f64::from(**v) * sign - 0.01).abs() > 1.5e-3).count();
            assert_eq!(bad, 0, "{name} d={d}: {bad} of {} probes not {:+} mm (first {:?})", dev.len(), sign * 10.0, dev.iter().take(3).collect::<Vec<_>>());
            assert_eq!(h.stats.mean_signed.signum(), sign, "{name}: {:?}", h.stats);
            let p = probe[0];
            let s = mesh.signed([f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]).unwrap();
            assert!(s * sign > 0.0, "{name}: first probe {s}");
        }
    }
    clear();
}

/// On a level at 2.5 m a scan of that level's wall is drawn, picked and measured exactly as a
/// scan of a level-0 wall is on level 0: the 3D scene starts at the level, the scan keeps
/// project z.
#[test]
fn on_a_level_at_2_5_m_the_scan_sits_where_the_model_is() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear();
    let mut ed = model();
    let l1 = ed.try_add_level("L1", 2.5).unwrap();
    let layer = LayerSpec { material: "masonry".into(), thickness: 0.2 };
    let wt = ed.model.add_wall_type("W2", &[layer]).unwrap();
    ed.model
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (8.0, 0.0),
            level: l1,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    ed.reload().unwrap();
    assert!((ed.elevation - 2.5).abs() < 1e-9, "current level {}", ed.elevation);
    pc::set_scene_z0(ed.elevation);
    // the south face of the upper wall, scanned at project z 3..5
    let mut face = vec![];
    for i in 0..=14 {
        for k in 0..=4 {
            face.push([0.5 + i as f32 * 0.5, -0.1, 3.0 + k as f32 * 0.5]);
        }
    }
    pc::add(scan_of(face.clone()));

    // drawn 0.5..2.5 above the current level, as a level-0 scan of a level-0 wall
    let f = pc::frame_for([4.0, -10.0, 2.0], None).expect("a frame");
    assert_eq!(f.points.len(), face.len());
    let lo = f.points.iter().map(|p| p.pos[2]).fold(f32::INFINITY, f32::min);
    let hi = f.points.iter().map(|p| p.pos[2]).fold(f32::NEG_INFINITY, f32::max);
    assert!((lo - 0.5).abs() < 1e-4 && (hi - 2.5).abs() < 1e-4, "drawn at {lo}..{hi}");

    // picked by a scene ray at 1.5 m above the level: the scan point at project z 4.0
    let got = pc::ray_pick(pc::scene_to_abs([4.0, -5.0, 1.5]), [0.0, 1.0, 0.0], (0.03, 0.0), &|_| true)
        .expect("a scan point");
    assert!(near(got, [4.0, -0.1, 4.0], 1e-4), "{got:?}");
    assert!(near(pc::abs_to_scene(got), [4.0, -0.1, 1.5], 1e-4), "{got:?}");

    // measured: both walls in project z, the scan on the upper one's face, deviation zero
    let (tris, n) = fit::triangles(&mut ed, &[]);
    let walls: Vec<Tri> = tris.iter().filter(|t| t.iter().all(|p| p[0] < 9.0)).copied().collect();
    let up: Vec<Tri> = walls.iter().filter(|t| t.iter().all(|p| p[2] > 2.5 - 1e-6)).copied().collect();
    let down: Vec<Tri> = walls.iter().filter(|t| t.iter().all(|p| p[2] < 3.0 + 1e-6)).copied().collect();
    let ((ulo, uhi), (dlo, dhi)) = (bounds(&up), bounds(&down));
    assert!(near(ulo, [0.0, -0.1, 2.5], 1e-5) && near(uhi, [8.0, 0.1, 5.5], 1e-5), "{ulo:?} {uhi:?}");
    assert!(near(dlo, [0.0, -0.1, 0.0], 1e-5) && near(dhi, [8.0, 0.1, 3.0], 1e-5), "{dlo:?} {dhi:?}");
    let h = fit::measure(tris, n, &[scan_of(face.clone())], 0.005, 0.05, &mut |_, _| true).unwrap();
    assert_eq!(h.stats.n, face.len());
    assert!(h.stats.max < 1e-3, "{:?}", h.stats);
    clear();
}
