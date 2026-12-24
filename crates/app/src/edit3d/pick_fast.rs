// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hover and click picking on big bodies: the nearest triangle of a body through the shared
//! triangle BVH of its mesh (`ddc_render::pick::closest_tri`), and the key under which a frame's
//! ray hits are reused while nothing that decides them has changed.

use ddc_render::glam::Vec3;
use ddc_render::pick::{closest_tri, ray_triangle};
use ddc_render::{Ray, Scene};
use egui::Pos2;

use super::math::Cam;
use super::pick::{Body, Bodies, Key, Query, Src};

/// Face normal turned towards the ray.
fn facing(a: Vec3, b: Vec3, c: Vec3, dir: Vec3) -> Vec3 {
    let n = (b - a).cross(c - a).normalize_or(Vec3::Z);
    if n.dot(dir) > 0.0 {
        -n
    } else {
        n
    }
}

impl Body {
    /// Nearest triangle hit by `r` whose distance passes `keep`, with its facing normal. Same
    /// answer as scanning `for_tris` (lowest triangle on equal distance, meshes in order); scene
    /// meshes and placements go through the cached BVH, bodies of their own geometry are scanned.
    pub fn nearest(&self, scene: &Scene, r: &Ray, keep: &dyn Fn(f32) -> bool) -> Option<(f32, Vec3)> {
        match &self.src {
            Src::Scene(ms) => {
                let mut best: Option<(f32, Vec3)> = None;
                for &mi in ms {
                    let Some(m) = scene.meshes.get(mi) else {
                        continue;
                    };
                    let limit = best.map_or(f32::INFINITY, |b| b.0);
                    let Some((ti, t)) = closest_tri(m, r, limit, keep) else {
                        continue;
                    };
                    if best.is_none_or(|b| t < b.0) {
                        let p = |i: u32| Vec3::from(m.positions[i as usize]);
                        let tri = m.triangles[ti];
                        best = Some((t, facing(p(tri[0]), p(tri[1]), p(tri[2]), r.dir)));
                    }
                }
                best
            }
            Src::Inst { g, k } => {
                let grp = scene.instanced.get(*g)?;
                let inst = grp.inst.get(*k)?;
                // the ray goes into mesh coordinates; its direction stays unnormalised, so t is the same
                let inv = inst.m.inverse();
                let lr = Ray {
                    origin: inv.transform_point3(r.origin),
                    dir: inv.transform_vector3(r.dir),
                };
                let (ti, t) = closest_tri(&grp.proto, &lr, f32::INFINITY, keep)?;
                let m = &grp.proto;
                let p = |i: u32| inst.m.transform_point3(Vec3::from(m.positions[i as usize]));
                let tri = m.triangles[ti];
                Some((t, facing(p(tri[0]), p(tri[1]), p(tri[2]), r.dir)))
            }
            Src::Own { .. } => {
                let mut best: Option<(f32, Vec3)> = None;
                self.for_tris(scene, |[a, b, c]| {
                    if let Some(t) = ray_triangle(r, a, b, c) {
                        if best.is_none_or(|x| t < x.0) && keep(t) {
                            best = Some((t, facing(a, b, c, r.dir)));
                        }
                    }
                });
                best
            }
        }
    }
}

/// Everything the ray hits of a frame depend on: the body set, the scene build, the camera, the
/// view rectangle, the cursor, the section box, the hidden bodies and the scene index. Equal keys
/// give equal hits.
#[derive(Clone, Debug, PartialEq)]
pub struct HitKey {
    bodies: Option<Key>,
    count: usize,
    unseen: Vec<bool>,
    scene: u64,
    vp: [u32; 16],
    rect: [u32; 4],
    pos: [u32; 2],
    clip: ddc_render::Clip,
    index: usize,
    full: bool,
}

impl HitKey {
    pub fn new(bodies: &Bodies, scene: &Scene, cam: &Cam, pos: Pos2, q: &Query) -> HitKey {
        let mut vp = [0u32; 16];
        for (d, s) in vp.iter_mut().zip(cam.vp.to_cols_array()) {
            *d = s.to_bits();
        }
        let r = cam.rect;
        HitKey {
            bodies: bodies.key,
            count: bodies.list.len(),
            unseen: bodies.unseen_marks().to_vec(),
            scene: scene.serial(),
            vp,
            rect: [r.min.x, r.min.y, r.max.x, r.max.y].map(f32::to_bits),
            pos: [pos.x, pos.y].map(f32::to_bits),
            clip: q.clip,
            index: q.index.map_or(0, |i| i as *const _ as usize),
            full: q.full,
        }
    }
}

/// Last frame's ray hits under their key.
pub type HitMemo = Option<(HitKey, Vec<super::pick::Hit3>)>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit3d::pick::{Cat, Target};
    use ddc_render::chunks::{Inst, Instanced};
    use ddc_render::glam::{Mat4, Quat};
    use ddc_render::SceneMesh;
    use std::sync::Arc;

    /// xorshift64*: reproducible random input.
    struct Rng(u64);
    impl Rng {
        fn f(&mut self) -> f32 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
        }
        fn v(&mut self, s: f32) -> Vec3 {
            Vec3::new(self.f(), self.f(), self.f()) * s
        }
    }

    fn soup(rng: &mut Rng, n: usize, extent: f32) -> SceneMesh {
        let mut positions: Vec<[f32; 3]> = vec![];
        let mut triangles: Vec<[u32; 3]> = vec![];
        for i in 0..n {
            if i % 9 == 8 && !triangles.is_empty() {
                triangles.push(triangles[triangles.len() - 1]);
                continue;
            }
            let o = rng.v(extent);
            let base = positions.len() as u32;
            for _ in 0..3 {
                positions.push((o + rng.v(3.0) - Vec3::splat(1.5)).to_array());
            }
            triangles.push([base, base + 1, base + 2]);
        }
        SceneMesh {
            element: 1,
            tag: 0,
            positions,
            triangles,
        }
    }

    fn body(src: Src) -> Body {
        let mut b = Body::own(Target::new(Cat::Mesh, 1), vec![], vec![], 0);
        b.src = src;
        b
    }

    /// The scan this module replaced: every triangle of the body through `for_tris`.
    fn scan(b: &Body, scene: &Scene, r: &Ray, keep: &dyn Fn(f32) -> bool) -> Option<(f32, Vec3)> {
        let mut best: Option<(f32, Vec3)> = None;
        b.for_tris(scene, |[a, bb, c]| {
            if let Some(t) = ray_triangle(r, a, bb, c) {
                if best.is_none_or(|x| t < x.0) && keep(t) {
                    best = Some((t, facing(a, bb, c, r.dir)));
                }
            }
        });
        best
    }

    fn ray(rng: &mut Rng, extent: f32) -> Ray {
        Ray {
            origin: rng.v(extent * 1.4) - Vec3::splat(extent * 0.2),
            dir: (rng.v(2.0) - Vec3::ONE).normalize_or(Vec3::Y),
        }
    }

    #[test]
    fn nearest_equals_the_scan_on_random_rays() {
        let mut rng = Rng(0x1234_5678_9ABC_DEF1);
        let meshes: Vec<SceneMesh> = (0..3).map(|_| soup(&mut rng, 2500, 20.0)).collect();
        let proto = Arc::new(soup(&mut rng, 400, 2.0));
        let inst: Vec<Inst> = (0..20)
            .map(|k| Inst {
                m: Mat4::from_scale_rotation_translation(
                    Vec3::splat(1.0 + rng.f()),
                    Quat::from_rotation_z(rng.f() * 6.0),
                    rng.v(20.0),
                ),
                element: k,
            })
            .collect();
        let scene = Scene::new(meshes).with_instanced(vec![Instanced::new(1, proto, inst)]);
        let own = {
            let m = soup(&mut rng, 300, 20.0);
            Body::own(
                Target::new(Cat::Mesh, 2),
                m.positions.iter().map(|p| Vec3::from(*p)).collect(),
                m.triangles.clone(),
                0,
            )
        };
        let mut bodies = vec![body(Src::Scene(vec![0, 2])), body(Src::Scene(vec![1])), own];
        bodies.extend((0..20).map(|k| body(Src::Inst { g: 0, k })));
        let keep_all = |_: f32| true;
        let keep_far = |t: f32| t > 6.0;
        let mut hits = 0;
        for k in 0..800 {
            let r = ray(&mut rng, 20.0);
            for b in &bodies {
                let keep: &dyn Fn(f32) -> bool = if k % 2 == 0 { &keep_all } else { &keep_far };
                let (a, e) = (b.nearest(&scene, &r, keep), scan(b, &scene, &r, keep));
                match (a, e) {
                    (None, None) => {}
                    (Some((ta, na)), Some((te, ne))) => {
                        hits += 1;
                        // placements run in mesh coordinates, so t agrees to rounding only
                        assert!((ta - te).abs() <= 1e-3 * (1.0 + te), "t {ta} vs {te}");
                        assert!((na - ne).length() < 1e-3, "normal {na} vs {ne}");
                    }
                    (a, e) => panic!("ray#{k}: bvh {a:?} vs scan {e:?}"),
                }
            }
        }
        assert!(hits > 200, "too few hits ({hits}) to compare");
    }

    #[test]
    fn the_editor_and_a_viewer_hit_the_same_distance() {
        let mut rng = Rng(0x0BAD_5EED_1234_5678);
        let meshes: Vec<Arc<SceneMesh>> = (0..3).map(|_| Arc::new(soup(&mut rng, 2500, 20.0))).collect();
        let proto = Arc::new(soup(&mut rng, 400, 2.0));
        let inst: Vec<Inst> = (0..20)
            .map(|k| Inst {
                m: Mat4::from_translation(rng.v(20.0)),
                element: k,
            })
            .collect();
        let mut view = ddc_view::Viewer::from_parts(vec![ddc_view::Part {
            meshes,
            instanced: vec![Instanced::new(1, proto, inst)],
            ..Default::default()
        }]);
        view.fit(1.0);
        let mut bodies = vec![body(Src::Scene(vec![0, 1, 2]))];
        bodies.extend((0..20).map(|k| body(Src::Inst { g: 0, k })));
        let mut hits = 0;
        for x in 0..20 {
            for y in 0..20 {
                let (px, py) = (x as f32 * 30.0 + 15.0, y as f32 * 30.0 + 15.0);
                let r = view.camera.ray(px / 300.0 - 1.0, 1.0 - py / 300.0, 1.0);
                let editor = bodies
                    .iter()
                    .filter_map(|b| b.nearest(view.scene(), &r, &|_| true))
                    .map(|h| h.0)
                    .min_by(f32::total_cmp);
                let viewer = view.pick(px, py, (600, 600)).map(|h| h.t);
                match (editor, viewer) {
                    (None, None) => {}
                    (Some(a), Some(b)) => {
                        hits += 1;
                        assert!((a - b).abs() <= 1e-3 * (1.0 + a), "{a} vs {b}");
                    }
                    (a, b) => panic!("pixel {px} {py}: editor {a:?}, viewer {b:?}"),
                }
            }
        }
        assert!(hits > 50, "too few hits ({hits}) to compare");
    }

    #[test]
    fn hit_key_changes_with_pointer_camera_and_section() {
        use crate::edit3d::math::Cam;
        use ddc_render::Aabb;
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let cam = Cam::from_matrix(Mat4::IDENTITY, Vec3::ZERO, rect);
        let scene = Scene::default();
        let bodies = Bodies::default();
        let q = Query::default();
        let p = Pos2::new(10.0, 20.0);
        let k = HitKey::new(&bodies, &scene, &cam, p, &q);
        assert_eq!(k, HitKey::new(&bodies, &scene, &cam, p, &q), "nothing moved: same key");
        assert_ne!(k, HitKey::new(&bodies, &scene, &cam, Pos2::new(11.0, 20.0), &q));
        let cam2 = Cam::from_matrix(Mat4::from_translation(Vec3::X), Vec3::ZERO, rect);
        assert_ne!(k, HitKey::new(&bodies, &scene, &cam2, p, &q));
        let clip = Query {
            clip: Some(Aabb {
                min: Vec3::ZERO,
                max: Vec3::ONE,
            })
            .into(),
            ..q
        };
        assert_ne!(k, HitKey::new(&bodies, &scene, &cam, p, &clip));
        let mut turned = clip;
        turned.clip.turn = 0.5;
        assert_ne!(HitKey::new(&bodies, &scene, &cam, p, &turned), HitKey::new(&bodies, &scene, &cam, p, &clip));
        let mut plane = q;
        plane.clip.plane = ddc_render::clip::HalfSpace::through(Vec3::ZERO, Vec3::X);
        assert_ne!(k, HitKey::new(&bodies, &scene, &cam, p, &plane));
        assert_ne!(k, HitKey::new(&bodies, &Scene::default().with_cats(vec![]), &cam, p, &q));
        let mut hidden = Bodies::default();
        hidden.mark_unseen(vec![true]);
        assert_ne!(k, HitKey::new(&hidden, &scene, &cam, p, &q), "a category hidden under a still pointer");
    }
}
