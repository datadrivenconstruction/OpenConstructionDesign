// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;

/// A box of element `e` at `at` with sides `s`.
fn body(e: u32, at: [f32; 3], s: f32) -> SceneMesh {
    let min = Vec3::from(at);
    box_mesh(&Aabb { min, max: min + Vec3::splat(s) }, e, 0)
}

/// Plain bodies spread over several cells (some equal, one long, one far) and an instanced group.
fn sample() -> Scene {
    let mut v: Vec<SceneMesh> = (0..40).map(|k| body(k + 1, [k as f32 * 7.0, 0.3, 0.0], 1.234_567)).collect();
    v.push(body(41, [0.0, 50.0, 0.0], 100.0));
    v.push(body(42, [50_000.0, -3.5, 12.0], 0.05));
    v.push(SceneMesh { element: 43, ..Default::default() });
    let inst = (0..30)
        .map(|k| Inst { m: Mat4::from_translation(Vec3::new(k as f32 * 5.0, 20.0, 1.0)), element: 100 + k })
        .collect();
    let n = v.len();
    let group = Instanced::new(7, Arc::new(body(0, [0.0; 3], 0.5)), inst);
    let mut cats = vec![1; n];
    cats.push(2);
    Scene::new(v).with_instanced(vec![group]).with_cats(cats)
}

fn elements(s: &Scene) -> Vec<u32> {
    let mut v: Vec<u32> = s.meshes.iter().map(|m| m.element).collect();
    v.extend(s.instanced.iter().flat_map(|g| g.inst.iter().map(|i| i.element)));
    v.sort_unstable();
    v.dedup();
    v
}

fn read(bytes: Vec<u8>) -> Result<Scene, Error> {
    ViewFile::open(bytes, Some(9))?.load_all()
}

#[test]
fn what_is_read_is_what_was_written() {
    let a = sample();
    let b = read(encode(&a, 9)).unwrap();
    assert_eq!(a.meshes.len(), b.meshes.len());
    // the sample is in element order, which is the order read back
    for (x, y) in a.meshes.iter().zip(&b.meshes) {
        assert_eq!((x.element, x.tag, &x.triangles), (y.element, y.tag, &y.triangles));
        assert_eq!(x.positions.len(), y.positions.len());
        for (p, q) in x.positions.iter().zip(&y.positions) {
            let d = f64::from(Vec3::from(*p).distance(Vec3::from(*q)));
            assert!(d <= MAX_ERROR, "element {}: {d} m", x.element);
        }
    }
    assert!(MAX_ERROR < 0.0005);
    assert_eq!(a.cats, b.cats);
    assert_eq!(a.instanced.len(), b.instanced.len());
    assert_eq!(a.instanced[0].inst, b.instanced[0].inst);
}

#[test]
fn every_element_is_in_the_overview_and_in_any_budget() {
    let a = sample();
    let mut want = elements(&a);
    // the body without vertices has no box and nothing to draw
    want.retain(|&e| e != 43);
    let f = ViewFile::open(encode(&a, 9), None).unwrap();
    assert!(f.chunks.len() > 3, "spread over cells: {}", f.chunks.len());
    assert_eq!(elements(&f.overview().unwrap()), want);
    let total: u64 = f.chunks.iter().map(ChunkInfo::bytes).sum();
    let vp = Mat4::orthographic_rh(-100.0, 100.0, -100.0, 100.0, -1000.0, 1000.0);
    let mut l = Loader::new(f, total / 3);
    while l.step(&vp, (800.0, 600.0), 2).unwrap() {
        let mut got = elements(&l.scene().unwrap());
        got.retain(|&e| e != 43);
        assert_eq!(got, want);
    }
    assert!(l.loaded_bytes() > 0 && l.loaded_bytes() <= total / 3);
    let mut got = elements(&l.scene().unwrap());
    got.retain(|&e| e != 43);
    assert_eq!(got, want);
}

#[test]
fn one_edited_body_changes_one_chunk() {
    let a = sample();
    let mut meshes = a.meshes.clone();
    let mut moved = (*meshes[5]).clone();
    moved.positions[0][2] += 0.2;
    meshes[5] = Arc::new(moved);
    let b = Scene::shared(meshes).with_instanced(a.instanced.clone()).with_cats(a.cats.clone());
    let (x, y) = (ViewFile::open(encode(&a, 9), None).unwrap(), ViewFile::open(encode(&b, 9), None).unwrap());
    assert_eq!(x.chunks.len(), y.chunks.len());
    let changed = x.chunks.iter().zip(&y.chunks).filter(|(p, q)| p.geo.sum != q.geo.sum).count();
    assert_eq!(changed, 1);
}

#[test]
fn equal_bodies_of_a_chunk_are_stored_once() {
    let one = Scene::new(vec![body(1, [1.0, 1.0, 1.0], 1.0)]);
    let two = Scene::new(vec![body(1, [1.0, 1.0, 1.0], 1.0), body(2, [3.0, 1.0, 1.0], 1.0)]);
    let (a, b) = (encode(&one, 0).len(), encode(&two, 0).len());
    // a mesh record and two boxes, not a second body of 8 corners and 12 triangles
    assert!(b - a < 37 + 2 * 33 + 1, "{a} -> {b}");
}

#[test]
fn a_damaged_file_is_an_error_never_a_panic() {
    let good = encode(&sample(), 9);
    assert!(matches!(ViewFile::open(good.clone(), Some(8)), Err(Error::Key)));
    for cut in (0..good.len()).step_by(97) {
        assert!(read(good[..cut].to_vec()).is_err(), "cut at {cut}");
    }
    for at in (0..good.len()).step_by(53) {
        let mut bad = good.clone();
        bad[at] ^= 0x10;
        // the overview is not read by `load_all`; it has its own check
        let ok = ViewFile::open(bad, Some(9)).and_then(|f| {
            f.overview()?;
            for i in 0..f.chunks.len() {
                f.boxes(i)?;
            }
            f.load_all()
        });
        assert!(ok.is_err(), "flip at {at}");
    }
}

/// A closed-side pipe of radius `r` along a slanted axis from `at`, `n` faces.
fn pipe(element: u32, at: Vec3, r: f32, len: f32, n: u32) -> SceneMesh {
    let axis = Vec3::new(0.83, 0.52, 0.19).normalize();
    let u = axis.any_orthonormal_vector();
    let v = axis.cross(u);
    let mut positions = vec![];
    for k in 0..n {
        let a = std::f32::consts::TAU * k as f32 / n as f32;
        let p = at + (u * a.cos() + v * a.sin()) * r;
        positions.push(p.to_array());
        positions.push((p + axis * len).to_array());
    }
    let mut triangles = vec![];
    for k in 0..n {
        let (a, b) = (2 * k, 2 * ((k + 1) % n));
        triangles.push([a, b, a + 1]);
        triangles.push([b, b + 1, a + 1]);
    }
    SceneMesh { element, tag: 3, positions, triangles }
}

#[test]
fn thin_pipes_and_rods_keep_their_smoothing_and_creases() {
    let mut v = vec![];
    for k in 0..12u32 {
        let at = Vec3::new(1.0 + k as f32 * 0.137_77, 2.0 + k as f32 * 0.071_3, 0.333_33);
        v.push(pipe(k + 1, at, 0.008, 3.0, 16));
        v.push(pipe(k + 101, at, 0.004, 40.0, 16));
    }
    let a = Scene::new(v);
    let b = read(encode(&a, 9)).unwrap();
    let mut x: Vec<_> = a.meshes.iter().collect();
    x.sort_by_key(|m| m.element);
    for (x, y) in x.iter().zip(&b.meshes) {
        assert_eq!(x.element, y.element);
        let (p, q) = (crate::shade::corner_normals(x).unwrap(), crate::shade::corner_normals(y).unwrap());
        for (p, q) in p.iter().flatten().zip(q.iter().flatten()) {
            assert!(p.dot(*q) > 0.9998, "element {}: normals {p} and {q}", x.element);
        }
        let edges = |m: &SceneMesh| crate::feature_edges::compute(m, crate::feature_edges::CREASE_COS).len();
        assert_eq!(edges(x), edges(y), "element {}", x.element);
    }
}

#[test]
fn the_error_holds_far_from_zero_and_under_scale() {
    let far = Scene::new(vec![body(1, [6000.123, -7000.77, 4500.5], 0.987_65)]);
    let inst = vec![Inst { m: Mat4::from_scale(Vec3::splat(20.0)), element: 2 }];
    let scaled = Scene::default()
        .with_instanced(vec![Instanced::new(1, Arc::new(body(0, [0.1, 0.2, 0.3], 1.000_137)), inst)]);
    for (a, scale) in [(far, 1.0), (scaled, 20.0)] {
        let b = read(encode(&a, 9)).unwrap();
        let of = |s: &Scene| s.meshes.first().cloned().unwrap_or_else(|| s.instanced[0].proto.clone());
        let (x, y) = (of(&a), of(&b));
        for (p, q) in x.positions.iter().zip(&y.positions) {
            let d = f64::from(Vec3::from(*p).distance(Vec3::from(*q))) * scale;
            assert!(d <= MAX_ERROR, "{d} m at scale {scale}");
        }
    }
}

#[test]
fn an_inserted_element_and_group_change_one_chunk() {
    let a = sample();
    let mut meshes = vec![Arc::new(body(900, [0.5, 0.5, 0.5], 0.25))];
    meshes.extend(a.meshes.iter().cloned());
    let one = Inst { m: Mat4::from_translation(Vec3::new(0.7, 0.7, 0.7)), element: 901 };
    let mut groups = vec![Instanced::new(8, Arc::new(body(0, [0.0; 3], 0.1)), vec![one])];
    groups.extend(a.instanced.iter().cloned());
    let mut cats = vec![1];
    cats.extend(a.cats[..a.meshes.len()].iter().copied());
    cats.extend([2, 2]);
    let b = Scene::shared(meshes).with_instanced(groups).with_cats(cats);
    let (x, y) = (ViewFile::open(encode(&a, 9), None).unwrap(), ViewFile::open(encode(&b, 9), None).unwrap());
    assert_eq!(x.chunks.len(), y.chunks.len());
    let old: Vec<u64> = x.chunks.iter().map(|c| c.geo.sum).collect();
    assert_eq!(y.chunks.iter().filter(|c| !old.contains(&c.geo.sum)).count(), 1);
}

#[test]
fn axes_are_in_every_picture_and_the_overview_says_what_it_left_out() {
    let mut axis = body(500, [900.0, 900.0, 0.0], 2.0);
    axis.tag = crate::scene::TAG_AXIS_LINE;
    let mut v = vec![axis];
    v.extend((1..=10).map(|k| body(k, [k as f32 * 20.0, 0.0, 0.0], 1.0)));
    let f = ViewFile::open(encode_with(&Scene::new(v), 9, 4, &[], &mut |_, _| true).unwrap(), None).unwrap();
    assert_eq!(f.left_out, 6);
    assert!(elements(&f.overview().unwrap()).contains(&500));
    let mut nothing = Loader::new(f, 0);
    assert!(elements(&nothing.scene().unwrap()).contains(&500));
}

/// The picture with and without the view file, with a section box and a selection.
#[cfg(feature = "gpu")]
#[test]
fn the_picture_is_the_same_through_the_view_file() {
    use crate::headless::{render_rgba, Look};
    let a = crate::synth::generate(&crate::synth::SynthSpec {
        elements: 300,
        tris_per_element: 60,
        ..Default::default()
    });
    let b = ViewFile::open(encode(&a, 1), Some(1)).unwrap().load_all().unwrap();
    assert_eq!(elements(&a), elements(&b));
    assert_eq!(a.triangle_count(), b.triangle_count());
    let all = a.bounds.unwrap();
    let mut cam = crate::OrbitCamera::default();
    cam.fit(&all, 1.6);
    let mid = (all.min + all.max) * 0.5;
    let picked = [(elements(&a)[0], elements(&a)[20])];
    let look = Look {
        highlight: &picked,
        clip: Some([all.min.x, all.min.y, all.min.z, all.max.x, mid.y, all.max.z]),
        ..Default::default()
    };
    let shot = |s: &Scene| render_rgba(s, &cam, (320, 200), &look);
    let (Some(x), Some(y)) = (crate::test_env::gpu_or_skip(shot(&a)), crate::test_env::gpu_or_skip(shot(&b))) else {
        return;
    };
    let far = |(p, q): (&[u8], &[u8])| p.iter().zip(q).any(|(a, b)| a.abs_diff(*b) > 12);
    let differ = x.rgba.chunks(4).zip(y.rgba.chunks(4)).filter(|&p| far(p)).count();
    assert!(differ * 200 < 320 * 200, "{differ} pixels differ");
}

#[test]
fn a_stopped_write_gives_no_bytes() {
    let scene = Scene::new(vec![SceneMesh {
        element: 1,
        tag: 0,
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        triangles: vec![[0, 1, 2]],
    }]);
    assert!(encode_watched(&scene, 9, &[], &mut |_, _| false).is_none());
    assert!(encode_watched(&scene, 9, &[], &mut |_, _| true).is_some());
}
