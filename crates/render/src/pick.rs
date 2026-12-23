// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! CPU ray picking: mesh AABB tree → per-mesh triangle BVH (Möller–Trumbore), nearest hit.
//! A triangle BVH is built once per `Arc<SceneMesh>` and reused by every scene that shares the mesh;
//! placements of an instance group sit in a box tree built once per placement list.

use crate::camera::Ray;
use crate::chunks::{Inst, Instanced};
use crate::perf::{BoxTree, TreeEv};
use crate::scene::{Aabb, Scene, SceneMesh};
use glam::Vec3;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub mesh: usize,
    pub triangle: usize,
    pub element: u32,
    pub t: f32,
    pub point: Vec3,
}

pub fn ray_triangle(r: &Ray, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = r.dir.cross(e2);
    let det = e1.dot(p);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let inv = 1.0 / det;
    let s = r.origin - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = r.dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0).then_some(t)
}

/// Ray entry into the box (t ≥ 0) or None.
pub fn ray_aabb(r: &Ray, b: &Aabb) -> Option<f32> {
    let inv = r.dir.recip();
    let t1 = (b.min - r.origin) * inv;
    let t2 = (b.max - r.origin) * inv;
    let tmin = t1.min(t2).max_element().max(0.0);
    let tmax = t1.max(t2).min_element();
    (tmax >= tmin).then_some(tmin)
}

/// Entry into the box widened for coordinate rounding, for pruning only: the exact entry can round to
/// behind a hit on the box face. An empirical margin: below about 0.01 rad of grazing `t` can be off by more.
fn ray_aabb_loose(r: &Ray, b: &Aabb) -> Option<f32> {
    let far = r.origin.abs().max(b.min.abs()).max(b.max.abs());
    let e = Vec3::splat(1e-5 * (1.0 + far.max_element()));
    ray_aabb(
        r,
        &Aabb {
            min: b.min - e,
            max: b.max + e,
        },
    )
}

/// Meshes with fewer triangles are scanned directly: a BVH does not pay off.
pub const BVH_MIN_TRIS: usize = 32;
/// Meshes from this size on are worth building off the frame thread ([`claim_big_trees`]).
pub const BACKGROUND_TRIS: usize = 50_000;

/// Corners of a triangle, or None when an index is out of range.
fn tri_pts(m: &SceneMesh, tri: [u32; 3]) -> Option<[Vec3; 3]> {
    let g = |i: u32| m.positions.get(i as usize).map(|p| Vec3::from(*p));
    Some([g(tri[0])?, g(tri[1])?, g(tri[2])?])
}

/// Nearest triangle of `m` (lowest index among equal `t`) with `t <= limit` and `keep(t)`:
/// the plain scan every BVH result is checked against.
pub fn closest_tri_linear(
    m: &SceneMesh,
    r: &Ray,
    limit: f32,
    keep: &dyn Fn(f32) -> bool,
) -> Option<(usize, f32)> {
    scan(m, r, limit, &|_, t| keep(t))
}

fn scan(
    m: &SceneMesh,
    r: &Ray,
    limit: f32,
    keep: &dyn Fn(usize, f32) -> bool,
) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    for (ti, tri) in m.triangles.iter().enumerate() {
        let Some([a, b, c]) = tri_pts(m, *tri) else {
            continue;
        };
        if let Some(t) = ray_triangle(r, a, b, c) {
            if t <= limit && best.is_none_or(|x| t < x.1) && keep(ti, t) {
                best = Some((ti, t));
            }
        }
    }
    best
}

/// [`closest_tri_linear`] through the mesh's cached BVH; small meshes, and big ones whose BVH is
/// still being built in the background, are scanned. Grazing rays: see [`ray_aabb_loose`].
pub fn closest_tri(
    m: &Arc<SceneMesh>,
    r: &Ray,
    limit: f32,
    keep: &dyn Fn(f32) -> bool,
) -> Option<(usize, f32)> {
    closest_tri_where(m, r, limit, &|_, t| keep(t))
}

/// [`closest_tri`] with a filter that also gets the triangle number.
pub fn closest_tri_where(
    m: &Arc<SceneMesh>,
    r: &Ray,
    limit: f32,
    keep: &dyn Fn(usize, f32) -> bool,
) -> Option<(usize, f32)> {
    if m.triangles.len() < BVH_MIN_TRIS || tree_building(m) {
        return scan(m, r, limit, keep);
    }
    tri_bvh(m).closest_where(m, r, limit, keep)
}

#[derive(Clone, Copy, Debug)]
struct Node {
    b: Aabb,
    /// Leaf (`n > 0`): `order[a..a + n]`; inner node: the right child (the left one is the next node).
    a: u32,
    n: u32,
}

const LEAF: usize = 4;

/// Bounding-volume hierarchy over the triangles of one mesh (median split on the widest axis).
#[derive(Debug, Default)]
pub struct TriBvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
    tris: usize,
    verts: usize,
}

impl TriBvh {
    /// Triangles with broken indices or non-finite corners are left out (they cannot be hit).
    pub fn build(m: &SceneMesh) -> TriBvh {
        let mut boxes: Vec<Aabb> = Vec::with_capacity(m.triangles.len());
        let mut order: Vec<u32> = Vec::with_capacity(m.triangles.len());
        for (i, tri) in m.triangles.iter().enumerate() {
            let mut b = Aabb::EMPTY;
            if let Some(p) = tri_pts(m, *tri) {
                p.iter().for_each(|v| b.grow(*v));
                if b.min.is_finite() && b.max.is_finite() {
                    order.push(i as u32);
                } else {
                    b = Aabb::EMPTY;
                }
            }
            boxes.push(b);
        }
        let mut nodes = Vec::with_capacity(order.len() / 2 + 1);
        if !order.is_empty() {
            split(&boxes, &mut order, 0, &mut nodes);
        }
        TriBvh {
            nodes,
            order,
            tris: m.triangles.len(),
            verts: m.positions.len(),
        }
    }

    fn fits(&self, m: &SceneMesh) -> bool {
        self.tris == m.triangles.len() && self.verts == m.positions.len()
    }

    /// Nearest triangle with `t <= limit` and `keep(t)`; equal `t`: the lowest triangle number.
    pub fn closest(
        &self,
        m: &SceneMesh,
        r: &Ray,
        limit: f32,
        keep: &dyn Fn(f32) -> bool,
    ) -> Option<(usize, f32)> {
        self.closest_where(m, r, limit, &|_, t| keep(t))
    }

    fn closest_where(
        &self,
        m: &SceneMesh,
        r: &Ray,
        limit: f32,
        keep: &dyn Fn(usize, f32) -> bool,
    ) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        let mut stack: Vec<(u32, f32)> = Vec::with_capacity(64);
        if let Some(root) = self.nodes.first() {
            if let Some(tb) = ray_aabb_loose(r, &root.b) {
                stack.push((0, tb));
            }
        }
        while let Some((i, tb)) = stack.pop() {
            let bound = best.map_or(limit, |x| x.1.min(limit));
            if tb > bound {
                continue;
            }
            let n = self.nodes[i as usize];
            if n.n > 0 {
                for &ti in &self.order[n.a as usize..(n.a + n.n) as usize] {
                    let Some([a, b, c]) = tri_pts(m, m.triangles[ti as usize]) else {
                        continue;
                    };
                    let Some(t) = ray_triangle(r, a, b, c) else {
                        continue;
                    };
                    let ti = ti as usize;
                    let better = t <= limit && best.is_none_or(|x| t < x.1 || (t == x.1 && ti < x.0));
                    if better && keep(ti, t) {
                        best = Some((ti, t));
                    }
                }
                continue;
            }
            let (l, rt) = (i + 1, n.a);
            let tl = ray_aabb_loose(r, &self.nodes[l as usize].b);
            let tr = ray_aabb_loose(r, &self.nodes[rt as usize].b);
            // the nearer child is popped first
            match (tl, tr) {
                (Some(a), Some(b)) if a <= b => {
                    stack.push((rt, b));
                    stack.push((l, a));
                }
                (Some(a), Some(b)) => {
                    stack.push((l, a));
                    stack.push((rt, b));
                }
                (Some(a), None) => stack.push((l, a)),
                (None, Some(b)) => stack.push((rt, b)),
                (None, None) => {}
            }
        }
        best
    }
}

/// Builds the subtree of `order` (triangle numbers, `base`, its offset in the whole list).
fn split(boxes: &[Aabb], order: &mut [u32], base: usize, nodes: &mut Vec<Node>) {
    let me = nodes.len();
    nodes.push(Node {
        b: Aabb::EMPTY,
        a: 0,
        n: 0,
    });
    if order.len() <= LEAF {
        let mut b = Aabb::EMPTY;
        order.iter().for_each(|&i| b.union(&boxes[i as usize]));
        nodes[me] = Node {
            b,
            a: base as u32,
            n: order.len() as u32,
        };
        return;
    }
    let mut c = Aabb::EMPTY;
    for &i in order.iter() {
        let bb = &boxes[i as usize];
        c.grow((bb.min + bb.max) * 0.5);
    }
    let e = c.max - c.min;
    let axis = if e.x >= e.y && e.x >= e.z {
        0
    } else if e.y >= e.z {
        1
    } else {
        2
    };
    let mid = order.len() / 2;
    order.select_nth_unstable_by(mid, |&p, &q| {
        let (bp, bq) = (&boxes[p as usize], &boxes[q as usize]);
        (bp.min[axis] + bp.max[axis]).total_cmp(&(bq.min[axis] + bq.max[axis]))
    });
    let (lo, hi) = order.split_at_mut(mid);
    split(boxes, lo, base, nodes);
    let right = nodes.len();
    split(boxes, hi, base + mid, nodes);
    let mut b = nodes[me + 1].b;
    b.union(&nodes[right].b);
    nodes[me] = Node {
        b,
        a: right as u32,
        n: 0,
    };
}

const MEMO_SMALL: usize = 1024;

/// Entries by the address of the keyed allocation. The `Weak` keeps that allocation reserved, so
/// the address cannot be reused by another value while the entry lives; `Arc::make_mut` on a shared
/// weak cuts the old one loose, so a changed mesh never finds a stale entry. Dead entries are
/// dropped on every put; past [`MEMO_SMALL`] entries only when the table doubles.
struct Memo<K, V> {
    map: HashMap<usize, (Weak<K>, V)>,
    prune_at: usize,
}

impl<K, V> Memo<K, V> {
    fn new() -> Self {
        Memo {
            map: HashMap::new(),
            prune_at: MEMO_SMALL,
        }
    }
    fn get(&self, key: usize) -> Option<&V> {
        self.map.get(&key).map(|e| &e.1)
    }
    fn put(&mut self, key: usize, w: Weak<K>, v: V) {
        if self.map.len() <= MEMO_SMALL || self.map.len() >= self.prune_at {
            self.prune();
        }
        self.map.insert(key, (w, v));
    }
    fn prune(&mut self) {
        self.map.retain(|_, e| e.0.strong_count() > 0);
        self.prune_at = (self.map.len() * 2).max(MEMO_SMALL);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
enum Slot {
    Ready(Arc<TriBvh>),
    /// Claimed by a [`TreeBuild`]: picks scan the mesh until it is done.
    Building,
}

fn mesh_memo() -> &'static Mutex<Memo<SceneMesh, Slot>> {
    static M: OnceLock<Mutex<Memo<SceneMesh, Slot>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Memo::new()))
}

fn inst_memo() -> &'static Mutex<Memo<Vec<Inst>, Arc<InstTree>>> {
    static M: OnceLock<Mutex<Memo<Vec<Inst>, Arc<InstTree>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Memo::new()))
}

/// Frees the trees of meshes and placement lists that no longer exist: call when a scene is replaced.
pub fn drop_dead_trees() {
    lock(mesh_memo()).prune();
    lock(inst_memo()).prune();
}

/// A big mesh's BVH to build on another thread. Dropped without [`TreeBuild::run`], the next pick
/// builds it in place.
pub struct TreeBuild(Weak<SceneMesh>);

impl TreeBuild {
    /// Builds the tree, or nothing when the mesh is gone by now.
    pub fn run(self) {
        if let Some(m) = self.0.upgrade() {
            tri_bvh(&m);
        }
    }
}

impl Drop for TreeBuild {
    fn drop(&mut self) {
        let key = self.0.as_ptr() as usize;
        let mut c = lock(mesh_memo());
        if matches!(c.get(key), Some(Slot::Building)) {
            c.map.remove(&key);
        }
    }
}

/// Claims the BVHs of the scene's meshes of [`BACKGROUND_TRIS`] triangles and more that are neither
/// built nor claimed yet.
pub fn claim_big_trees(s: &Scene) -> Vec<TreeBuild> {
    let mut out = vec![];
    for m in s.meshes.iter().chain(s.instanced.iter().map(|g| &g.proto)) {
        if m.triangles.len() < BACKGROUND_TRIS {
            continue;
        }
        let key = Arc::as_ptr(m) as usize;
        let mut c = lock(mesh_memo());
        if c.get(key).is_none() {
            c.put(key, Arc::downgrade(m), Slot::Building);
            out.push(TreeBuild(Arc::downgrade(m)));
        }
    }
    out
}

fn tree_building(m: &Arc<SceneMesh>) -> bool {
    m.triangles.len() >= BACKGROUND_TRIS
        && matches!(lock(mesh_memo()).get(Arc::as_ptr(m) as usize), Some(Slot::Building))
}

/// The mesh's BVH: built on the first pick, then shared by every scene holding the same `Arc`.
fn tri_bvh(m: &Arc<SceneMesh>) -> Arc<TriBvh> {
    let key = Arc::as_ptr(m) as usize;
    let hit = {
        let c = lock(mesh_memo());
        match c.get(key) {
            Some(Slot::Ready(b)) if b.fits(m) => Some(b.clone()),
            _ => None,
        }
    };
    if let Some(b) = hit {
        return b;
    }
    let built = Arc::new(TriBvh::build(m));
    lock(mesh_memo()).put(key, Arc::downgrade(m), Slot::Ready(built.clone()));
    built
}

/// World boxes of the placements of a group and the tree over them.
#[derive(Debug)]
struct InstTree {
    boxes: Vec<Aabb>,
    tree: BoxTree,
    len: usize,
    local: Aabb,
}

fn inst_tree(g: &Instanced) -> Arc<InstTree> {
    let key = Arc::as_ptr(&g.inst) as usize;
    let hit = {
        let c = lock(inst_memo());
        c.get(key)
            .filter(|t| t.len == g.inst.len() && t.local == g.local)
            .cloned()
    };
    if let Some(t) = hit {
        return t;
    }
    let boxes: Vec<Aabb> = g.inst.iter().map(|i| g.world_bounds(i)).collect();
    let built = Arc::new(InstTree {
        tree: BoxTree::build(&boxes),
        boxes,
        len: g.inst.len(),
        local: g.local,
    });
    lock(inst_memo()).put(key, Arc::downgrade(&g.inst), built.clone());
    built
}

impl Scene {
    /// Boxes come from the tree (`pick_tree`): only branches hit by the ray are traversed; inside a
    /// mesh the triangle BVH, among placements their box tree.
    pub fn pick(&self, r: &Ray) -> Option<Hit> {
        let tree = self
            .pick_tree
            .get_or_init(|| crate::perf::BoxTree::build(&self.boxes));
        let mut cand: Vec<(f32, usize)> = Vec::new();
        tree.visit(|e| match e {
            TreeEv::Node(b, _) => ray_aabb(r, b).is_some(),
            TreeEv::Leaf(i) => {
                if let Some(t) = ray_aabb(r, &self.boxes[i as usize]) {
                    cand.push((t, i as usize));
                }
                true
            }
        });
        // Same order as the linear pass: by t, ties broken by mesh number.
        cand.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.pick_from(r, cand, true)
    }

    /// Reference without any tree: all boxes, all triangles, all placements in sequence. For
    /// cross-checks and benchmarks.
    #[doc(hidden)]
    pub fn pick_linear(&self, r: &Ray) -> Option<Hit> {
        let mut cand: Vec<(f32, usize)> = self
            .boxes
            .iter()
            .enumerate()
            .filter_map(|(i, b)| ray_aabb(r, b).map(|t| (t, i)))
            .collect();
        cand.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.pick_from(r, cand, false)
    }

    fn pick_from(&self, r: &Ray, cand: Vec<(f32, usize)>, fast: bool) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        for (tb, mi) in cand {
            if best.is_some_and(|h| h.t < tb) {
                break;
            }
            let m = &self.meshes[mi];
            let limit = best.map_or(f32::INFINITY, |h| h.t);
            let found = if fast {
                closest_tri(m, r, limit, &|_| true)
            } else {
                closest_tri_linear(m, r, limit, &|_| true)
            };
            if let Some((ti, t)) = found {
                if best.is_none_or(|h| t < h.t) {
                    best = Some(Hit {
                        mesh: mi,
                        triangle: ti,
                        element: m.element,
                        t,
                        point: r.at(t),
                    });
                }
            }
        }
        if fast {
            self.pick_instanced(r, best)
        } else {
            self.pick_instanced_linear(r, best)
        }
    }

    /// Instances: ray into mesh coordinates (inverse matrix), nearest of `best` and them (on equal
    /// distance `best`, then the earlier group, placement and triangle win).
    /// The hit's `mesh` is `meshes.len()` + group number.
    pub fn pick_instanced(&self, r: &Ray, mut best: Option<Hit>) -> Option<Hit> {
        for (g, grp) in self.instanced.iter().enumerate() {
            if grp.inst.is_empty() {
                continue;
            }
            let it = inst_tree(grp);
            let cap = best.map_or(f32::INFINITY, |h| h.t);
            // (placement, triangle, t)
            let mut found: Option<(usize, usize, f32)> = None;
            it.tree.visit(|e| {
                let cur = found.map_or(cap, |f| cap.min(f.2));
                match e {
                    TreeEv::Node(b, _) => ray_aabb_loose(r, b).is_some_and(|tb| tb <= cur),
                    TreeEv::Leaf(i) => {
                        let i = i as usize;
                        // the exact box decides whether it is hit, as in the scan; the widened one how near
                        if ray_aabb(r, &it.boxes[i]).is_none()
                            || ray_aabb_loose(r, &it.boxes[i]).is_none_or(|tb| cur < tb)
                        {
                            return true;
                        }
                        let inv = grp.inst[i].m.inverse();
                        let lr = Ray {
                            origin: inv.transform_point3(r.origin),
                            dir: inv.transform_vector3(r.dir),
                        };
                        // the ray's t is preserved: the direction is transformed without normalisation
                        if let Some((ti, t)) = closest_tri(&grp.proto, &lr, cur, &|_| true) {
                            if t < cap && found.is_none_or(|f| t < f.2 || (t == f.2 && i < f.0)) {
                                found = Some((i, ti, t));
                            }
                        }
                        true
                    }
                }
            });
            if let Some((i, ti, t)) = found {
                if best.is_none_or(|h| t < h.t) {
                    best = Some(Hit {
                        mesh: self.meshes.len() + g,
                        triangle: ti,
                        element: grp.inst[i].element,
                        t,
                        point: r.at(t),
                    });
                }
            }
        }
        best
    }

    /// [`Scene::pick_instanced`] as every placement and triangle in sequence.
    #[doc(hidden)]
    pub fn pick_instanced_linear(&self, r: &Ray, mut best: Option<Hit>) -> Option<Hit> {
        for (g, grp) in self.instanced.iter().enumerate() {
            for i in grp.inst.iter() {
                let Some(tb) = ray_aabb(r, &grp.world_bounds(i)) else {
                    continue;
                };
                if best.is_some_and(|h| h.t < tb) {
                    continue;
                }
                let inv = i.m.inverse();
                let lr = Ray {
                    origin: inv.transform_point3(r.origin),
                    dir: inv.transform_vector3(r.dir),
                };
                let limit = best.map_or(f32::INFINITY, |h| h.t);
                if let Some((ti, t)) = closest_tri_linear(&grp.proto, &lr, limit, &|_| true) {
                    if best.is_none_or(|h| t < h.t) {
                        best = Some(Hit {
                            mesh: self.meshes.len() + g,
                            triangle: ti,
                            element: i.element,
                            t,
                            point: r.at(t),
                        });
                    }
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::SceneMesh;

    fn quad(element: u32, z: f32) -> SceneMesh {
        SceneMesh {
            element,
            tag: 0,
            positions: vec![[0., 0., z], [1., 0., z], [1., 1., z], [0., 1., z]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        }
    }
    fn down(x: f32, y: f32) -> Ray {
        Ray {
            origin: Vec3::new(x, y, 10.0),
            dir: -Vec3::Z,
        }
    }

    #[test]
    fn triangle_hit_and_miss() {
        let (a, b, c) = (Vec3::ZERO, Vec3::X, Vec3::Y);
        assert!((ray_triangle(&down(0.2, 0.2), a, b, c).unwrap() - 10.0).abs() < 1e-5);
        assert_eq!(ray_triangle(&down(0.8, 0.8), a, b, c), None);
        let up = Ray {
            origin: Vec3::new(0.2, 0.2, 1.0),
            dir: Vec3::Z,
        };
        assert_eq!(ray_triangle(&up, a, b, c), None, "behind origin");
    }

    #[test]
    fn nearest_mesh_wins_and_maps_to_element() {
        let s = Scene::new(vec![quad(7, 0.0), quad(42, 2.0), quad(9, 1.0)]);
        let h = s.pick(&down(0.7, 0.2)).unwrap();
        assert_eq!((h.mesh, h.triangle, h.element), (1, 0, 42));
        assert!((h.point.z - 2.0).abs() < 1e-5);
        assert_eq!(s.pick(&down(0.2, 0.7)).unwrap().triangle, 1);
        assert_eq!(s.pick(&down(3.0, 3.0)), None);
    }

    #[test]
    fn instances_pick_by_their_element() {
        use crate::chunks::{Inst, Instanced};
        use glam::Mat4;
        let g = Instanced::new(
            1,
            std::sync::Arc::new(quad(0, 0.0)),
            vec![
                Inst {
                    m: Mat4::from_translation(Vec3::new(5.0, 0.0, 1.0)),
                    element: 77,
                },
                Inst {
                    m: Mat4::from_translation(Vec3::new(5.0, 0.0, 3.0)),
                    element: 78,
                },
            ],
        );
        let s = Scene::new(vec![quad(7, 0.0)]).with_instanced(vec![g]);
        let h = s.pick(&down(5.5, 0.5)).unwrap();
        assert_eq!(h.element, 78, "upper instance is nearer");
        assert!((h.point.z - 3.0).abs() < 1e-5);
        assert_eq!(s.pick(&down(0.5, 0.5)).unwrap().element, 7);
        assert!(s.bounds.unwrap().max.x >= 6.0);
    }

    /// xorshift64*: reproducible random scenes without external dependencies.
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

    /// Random triangles; some meshes are empty, some coincide (equal t), some are flat.
    fn random_scene(rng: &mut Rng, n: usize, extent: f32) -> Scene {
        let mut meshes = Vec::with_capacity(n);
        for i in 0..n {
            let kind = i % 7;
            let o = rng.v(extent);
            let (positions, triangles) = match kind {
                0 => (vec![], vec![]),
                1 => {
                    let z = (o.z / 4.0).floor() * 4.0;
                    let q = quad(0, z);
                    let p = q
                        .positions
                        .iter()
                        .map(|p| [p[0] + o.x.floor(), p[1] + o.y.floor(), p[2]])
                        .collect();
                    (p, q.triangles)
                }
                _ => {
                    let p: Vec<[f32; 3]> = (0..6)
                        .map(|_| (o + rng.v(3.0) - Vec3::splat(1.5)).to_array())
                        .collect();
                    (p, vec![[0, 1, 2], [3, 4, 5], [0, 2, 4]])
                }
            };
            meshes.push(SceneMesh {
                element: i as u32,
                tag: 0,
                positions,
                triangles,
            });
        }
        Scene::new(meshes)
    }

    fn random_ray(rng: &mut Rng, extent: f32, k: usize) -> Ray {
        let origin = rng.v(extent * 1.4) - Vec3::splat(extent * 0.2);
        let dir = match k % 4 {
            0 => -Vec3::Z,
            1 => Vec3::new(rng.f() - 0.5, rng.f() - 0.5, 0.0).normalize_or(Vec3::X),
            _ => (rng.v(2.0) - Vec3::ONE).normalize_or(Vec3::Y),
        };
        Ray { origin, dir }
    }

    #[test]
    fn tree_pick_equals_linear_pick() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for (n, extent) in [(0, 10.0), (1, 2.0), (9, 4.0), (300, 20.0), (5000, 60.0)] {
            let s = random_scene(&mut rng, n, extent);
            let mut hits = 0;
            for k in 0..2000 {
                let r = random_ray(&mut rng, extent, k);
                let (a, b) = (s.pick(&r), s.pick_linear(&r));
                assert_eq!(a, b, "n={n} ray#{k} {r:?}");
                hits += a.is_some() as usize;
            }
            assert!(n < 300 || hits > 100, "n={n}: too few hits ({hits}) to compare");
        }
    }

    #[test]
    fn large_scene_builds_tree_lazily_and_matches_linear() {
        let mut rng = Rng(7);
        let s = random_scene(&mut rng, 30_000, 200.0);
        assert!(s.pick_tree.get().is_none(), "above the eager limit");
        let mut rays: Vec<Ray> = (0..400).map(|k| random_ray(&mut rng, 200.0, k)).collect();
        rays.push(down(0.5, 0.5));
        let t0 = web_time::Instant::now();
        let a: Vec<_> = rays.iter().map(|r| s.pick(r)).collect();
        let tree = t0.elapsed();
        let t1 = web_time::Instant::now();
        let b: Vec<_> = rays.iter().map(|r| s.pick_linear(r)).collect();
        let lin = t1.elapsed();
        assert_eq!(a, b);
        assert!(s.pick_tree.get().is_some());
        eprintln!(
            "pick 30k meshes, {} rays: tree {:?} (incl. build), linear {:?}",
            rays.len(),
            tree,
            lin
        );
    }

    #[test]
    fn aabb_slab() {
        let b = Aabb {
            min: Vec3::ZERO,
            max: Vec3::ONE,
        };
        assert_eq!(ray_aabb(&down(0.5, 0.5), &b), Some(9.0));
        assert_eq!(ray_aabb(&down(1.5, 0.5), &b), None);
    }

    /// Triangle soup: coinciding triangles (equal t), points, flat quads and broken indices.
    fn soup(rng: &mut Rng, n: usize, extent: f32) -> SceneMesh {
        let mut positions: Vec<[f32; 3]> = vec![];
        let mut triangles: Vec<[u32; 3]> = vec![];
        for i in 0..n {
            let k = i % 29;
            if k % 11 == 10 && !triangles.is_empty() {
                // the same triangle again: the lower number must win every tie
                triangles.push(triangles[triangles.len() - 1]);
                continue;
            }
            let o = rng.v(extent);
            let base = positions.len() as u32;
            let pts: [Vec3; 3] = match k % 17 {
                16 => [o; 3],
                15 => [
                    Vec3::new(o.x.floor(), o.y.floor(), 0.0),
                    Vec3::new(o.x.floor() + 1.0, o.y.floor(), 0.0),
                    Vec3::new(o.x.floor(), o.y.floor() + 1.0, 0.0),
                ],
                _ => [
                    o + rng.v(3.0) - Vec3::splat(1.5),
                    o + rng.v(3.0) - Vec3::splat(1.5),
                    o + rng.v(3.0) - Vec3::splat(1.5),
                ],
            };
            pts.iter().for_each(|p| positions.push(p.to_array()));
            let broken = if k == 28 { 1_000_000 } else { 0 };
            triangles.push([base, base + 1, base + 2 + broken]);
        }
        SceneMesh {
            element: 1,
            tag: 0,
            positions,
            triangles,
        }
    }

    #[test]
    fn triangle_bvh_equals_linear_scan() {
        let mut rng = Rng(0xC0FF_EE11_D00D_F00D);
        for n in [0, 1, 31, 32, 33, 500, 6000] {
            let m = Arc::new(soup(&mut rng, n, 20.0));
            let bvh = TriBvh::build(&m);
            let keep = |t: f32| (t * 8.0) as i64 % 3 != 0;
            let mut hits = 0;
            for k in 0..1500 {
                let r = random_ray(&mut rng, 20.0, k);
                let all = |_: f32| true;
                let a = bvh.closest(&m, &r, f32::INFINITY, &all);
                assert_eq!(a, closest_tri_linear(&m, &r, f32::INFINITY, &all), "n={n} ray#{k}");
                assert_eq!(a, closest_tri(&m, &r, f32::INFINITY, &all), "n={n} ray#{k} cached");
                hits += a.is_some() as usize;
                let lim = 5.0 + (k % 7) as f32;
                assert_eq!(
                    bvh.closest(&m, &r, lim, &keep),
                    closest_tri_linear(&m, &r, lim, &keep),
                    "n={n} ray#{k} limit and filter"
                );
            }
            assert!(n < 500 || hits > 100, "n={n}: too few hits ({hits}) to compare");
        }
    }

    #[test]
    fn bvh_is_built_once_per_mesh_and_follows_the_allocation() {
        let mut rng = Rng(5);
        let m = Arc::new(soup(&mut rng, 200, 10.0));
        let (a, b) = (tri_bvh(&m), tri_bvh(&m));
        assert!(Arc::ptr_eq(&a, &b), "second pick reuses the build");
        let other = Arc::new(soup(&mut rng, 200, 10.0));
        assert!(!Arc::ptr_eq(&a, &tri_bvh(&other)));
        // a scene rebuilt around the same Arc keeps the BVH
        let s1 = Scene::shared(vec![m.clone()]);
        let s2 = Scene::shared(vec![m.clone()]);
        let r = down(1.0, 1.0);
        let _ = (s1.pick(&r), s2.pick(&r));
        assert!(Arc::ptr_eq(&a, &tri_bvh(&m)));
    }

    fn cube(h: f32) -> SceneMesh {
        let p = |x: f32, y: f32, z: f32| [x * h, y * h, z * h];
        SceneMesh {
            element: 0,
            tag: 0,
            positions: vec![
                p(-1., -1., -1.),
                p(1., -1., -1.),
                p(1., 1., -1.),
                p(-1., 1., -1.),
                p(-1., -1., 1.),
                p(1., -1., 1.),
                p(1., 1., 1.),
                p(-1., 1., 1.),
            ],
            triangles: vec![
                [0, 2, 1],
                [0, 3, 2],
                [4, 5, 6],
                [4, 6, 7],
                [0, 1, 5],
                [0, 5, 4],
                [1, 2, 6],
                [1, 6, 5],
                [2, 3, 7],
                [2, 7, 6],
                [3, 0, 4],
                [3, 4, 7],
            ],
        }
    }

    #[test]
    fn instance_tree_equals_linear_pick() {
        use glam::{Mat4, Quat};
        let mut rng = Rng(0xABCD_EF01_2345_6789);
        let proto = Arc::new(cube(0.5));
        let inst: Vec<Inst> = (0..3000)
            .map(|k| Inst {
                m: Mat4::from_scale_rotation_translation(
                    Vec3::splat(0.5 + rng.f()),
                    Quat::from_rotation_z(rng.f() * 6.0),
                    rng.v(40.0),
                ),
                // a few placements coincide: equal t, the earlier one must win
                element: if k % 50 == 49 { 0 } else { k as u32 },
            })
            .collect();
        let mut doubled = inst.clone();
        doubled.extend(inst.iter().take(40).map(|i| Inst { element: 9999, ..*i }));
        let groups = vec![
            Instanced::new(1, proto.clone(), doubled),
            Instanced::new(2, proto, vec![]),
            Instanced::new(
                3,
                Arc::new(soup(&mut rng, 80, 2.0)),
                (0..200)
                    .map(|k| Inst {
                        m: Mat4::from_translation(rng.v(40.0)),
                        element: 5000 + k,
                    })
                    .collect(),
            ),
        ];
        let s = Scene::new(random_scene(&mut rng, 100, 40.0).meshes.iter().map(|m| (**m).clone()).collect())
            .with_instanced(groups);
        let mut hits = 0;
        let mut inst_hits = 0;
        for k in 0..3000 {
            let r = random_ray(&mut rng, 40.0, k);
            let (a, b) = (s.pick(&r), s.pick_linear(&r));
            assert_eq!(a, b, "ray#{k} {r:?}");
            hits += a.is_some() as usize;
            inst_hits += a.is_some_and(|h| h.mesh >= s.meshes.len()) as usize;
            // placements alone, with an incoming hit that ties or beats them
            assert_eq!(s.pick_instanced(&r, None), s.pick_instanced_linear(&r, None), "ray#{k}");
            if let Some(h) = a {
                assert_eq!(s.pick_instanced(&r, Some(h)), s.pick_instanced_linear(&r, Some(h)));
            }
        }
        assert!(hits > 300 && inst_hits > 100, "hits {hits}, instance hits {inst_hits}");
    }

    #[test]
    fn widened_entry_never_hides_an_equally_near_placement() {
        use glam::{Mat4, Quat};
        let mut rng = Rng(0xABCD_EF01_2345_6789);
        let proto = Arc::new(cube(0.5));
        let mut late = 0;
        for k in 0..4000 {
            let m = Mat4::from_scale_rotation_translation(
                Vec3::splat(0.5 + rng.f()),
                Quat::from_rotation_z(rng.f() * 6.0),
                rng.v(40.0),
            );
            let target = m.transform_point3((rng.v(1.0) - Vec3::splat(0.5)) * 0.8);
            let mut r = random_ray(&mut rng, 40.0, k);
            if k % 4 == 0 {
                r.origin = target + Vec3::Z * 20.0;
            } else {
                r.dir = (target - r.origin).normalize_or(Vec3::X);
            }
            let inst: Vec<Inst> = (0..20).map(|element| Inst { m, element }).collect();
            let g = Instanced::new(1, proto.clone(), inst);
            let b = g.world_bounds(&g.inst[0]);
            let s = Scene::new(vec![]).with_instanced(vec![g]);
            let hit = s.pick_linear(&r);
            assert_eq!(s.pick(&r), hit, "ray#{k} {r:?}");
            let (Some(h), Some(tb)) = (hit, ray_aabb(&r, &b)) else {
                continue;
            };
            assert_eq!(h.element, 0, "coinciding placements: the first one");
            late += (tb > h.t) as usize;
            assert!(
                ray_aabb_loose(&r, &b).is_some_and(|x| x <= h.t),
                "ray#{k}: widened entry behind the hit at {} (exact entry {tb})",
                h.t
            );
        }
        assert!(late > 0, "no exact entry rounded behind its hit: nothing was tested");
    }

    #[test]
    fn mirrored_uneven_and_distant_placements_equal_linear_pick() {
        use glam::Mat4;
        let mut rng = Rng(0x0DDB_A11C_AFE5_EED5);
        for far in [0.0, 5000.0] {
            let protos = [Arc::new(cube(0.5)), Arc::new(soup(&mut rng, 80, 1.0))];
            let mut groups = vec![];
            let mut all: Vec<Mat4> = vec![];
            for (g, proto) in protos.into_iter().enumerate() {
                let mut inst: Vec<Inst> = (0..150)
                    .map(|k| {
                        let sign = |n: u32| if k % n == 0 { -1.0 } else { 1.0 };
                        let scale = (Vec3::splat(0.2) + rng.v(2.0))
                            * Vec3::new(sign(2), sign(3), sign(5));
                        let at = rng.v(40.0) + Vec3::new(far, -far, 0.1 * far);
                        let m = Mat4::from_translation(at)
                            * Mat4::from_rotation_z(rng.f() * 6.0)
                            * Mat4::from_scale(scale);
                        all.push(m);
                        Inst { m, element: k }
                    })
                    .collect();
                let twins: Vec<Inst> = inst.iter().map(|i| Inst { element: 9999, ..*i }).collect();
                inst.extend(twins);
                groups.push(Instanced::new(g as u64, proto, inst));
            }
            let s = Scene::new(vec![]).with_instanced(groups);
            let mut hits = 0;
            for k in 0..1500 {
                let target = all[k % all.len()].transform_point3(rng.v(0.8) - Vec3::splat(0.4));
                let back = rng.v(60.0) - Vec3::splat(30.0) + Vec3::Z * if k % 3 == 0 { 3000.0 } else { 0.0 };
                let r = Ray {
                    origin: target + back,
                    dir: (-back).normalize_or(Vec3::X),
                };
                let (a, b) = (s.pick(&r), s.pick_linear(&r));
                assert_eq!(a, b, "far {far} ray#{k} {r:?}");
                assert!(a.is_none_or(|h| h.element != 9999), "the earlier twin wins");
                hits += a.is_some() as usize;
            }
            assert!(hits > 500, "far {far}: too few hits ({hits})");
        }
    }

    #[test]
    fn edits_and_a_closed_file_leave_only_live_trees() {
        let mut memo: Memo<SceneMesh, usize> = Memo::new();
        let kept: Vec<Arc<SceneMesh>> = (0..3).map(|_| Arc::new(cube(1.0))).collect();
        for (i, m) in kept.iter().enumerate() {
            memo.put(Arc::as_ptr(m) as usize, Arc::downgrade(m), i);
        }
        for i in 0..50 {
            let edited = Arc::new(cube(1.0));
            memo.put(Arc::as_ptr(&edited) as usize, Arc::downgrade(&edited), i);
            assert_eq!(memo.map.len(), kept.len() + 1, "edit {i}");
        }
        memo.prune();
        assert_eq!(memo.map.len(), kept.len());

        // the shared table: the tree of a replaced or closed scene is freed
        let mut rng = Rng(77);
        let a = Arc::new(soup(&mut rng, 200, 10.0));
        let old = Arc::downgrade(&tri_bvh(&a));
        drop(a);
        let b = Arc::new(soup(&mut rng, 200, 10.0));
        let new = Arc::downgrade(&tri_bvh(&b));
        assert!(old.upgrade().is_none(), "the edited mesh's old tree is gone");
        drop_dead_trees();
        assert!(new.upgrade().is_some(), "a live mesh keeps its tree");
        drop(b);
        drop_dead_trees();
        assert!(new.upgrade().is_none(), "nothing stays after the file is closed");
    }

    #[test]
    fn a_claimed_big_mesh_is_scanned_until_its_tree_is_built() {
        let mut rng = Rng(0xB16_B00);
        let m = Arc::new(soup(&mut rng, BACKGROUND_TRIS + 100, 60.0));
        let s = Scene::shared(vec![m.clone(), Arc::new(cube(1.0))]);
        let mut jobs = claim_big_trees(&s);
        assert_eq!(jobs.len(), 1, "only the big mesh");
        assert!(claim_big_trees(&s).is_empty(), "claimed once");
        let rays: Vec<Ray> = (0..20).map(|k| random_ray(&mut rng, 60.0, k)).collect();
        let want: Vec<Option<Hit>> = rays.iter().map(|r| s.pick_linear(r)).collect();
        let got = |s: &Scene| rays.iter().map(|r| s.pick(r)).collect::<Vec<_>>();
        assert_eq!(got(&s), want);
        assert!(tree_building(&m), "a pick does not build a claimed tree");
        jobs.remove(0).run();
        assert!(!tree_building(&m));
        assert!(claim_big_trees(&s).is_empty(), "built");
        assert_eq!(got(&s), want);

        let other = Scene::shared(vec![Arc::new((*m).clone())]);
        drop(claim_big_trees(&other));
        assert!(!tree_building(&other.meshes[0]), "a dropped claim is released");
        assert_eq!(claim_big_trees(&other).len(), 1);
    }

    /// 1M terrain triangles and 50k placements: the BVH pick must be at least 10x faster than the
    /// plain scan over every triangle and placement (ratio on one machine, min of 3 runs).
    #[test]
    fn million_triangles_and_fifty_thousand_instances_pick_within_bound() {
        use glam::Mat4;
        const N: usize = 708;
        const MIN_SPEEDUP: f64 = 10.0;
        let mut rng = Rng(99);
        let mut positions: Vec<[f32; 3]> = Vec::with_capacity((N + 1) * (N + 1));
        for y in 0..=N {
            for x in 0..=N {
                positions.push([x as f32, y as f32, rng.f()]);
            }
        }
        let w = (N + 1) as u32;
        let mut triangles: Vec<[u32; 3]> = Vec::with_capacity(N * N * 2);
        for y in 0..N as u32 {
            for x in 0..N as u32 {
                let i = y * w + x;
                triangles.push([i, i + 1, i + w + 1]);
                triangles.push([i, i + w + 1, i + w]);
            }
        }
        assert!(triangles.len() >= 1_000_000);
        let terrain = SceneMesh {
            element: 1,
            tag: 0,
            positions,
            triangles,
        };
        let centre = |k: usize| ((k % 224) as f32 * 3.1 + 1.0, (k / 224) as f32 * 3.1 + 1.0);
        let inst: Vec<Inst> = (0..50_000)
            .map(|k| {
                let (x, y) = centre(k);
                Inst {
                    m: Mat4::from_translation(Vec3::new(x, y, 2.0)),
                    element: 100 + k as u32,
                }
            })
            .collect();
        let s = Scene::new(vec![terrain])
            .with_instanced(vec![Instanced::new(5, Arc::new(cube(0.4)), inst)]);
        let rays: Vec<Ray> = (0..300)
            .map(|k| {
                let (x, y) = if k % 2 == 0 {
                    let (cx, cy) = centre((rng.f() * 49_999.0) as usize);
                    (cx + (rng.f() - 0.5) * 0.5, cy + (rng.f() - 0.5) * 0.5)
                } else {
                    (rng.f() * 700.0, rng.f() * 700.0)
                };
                down(x, y).tap_z(50.0)
            })
            .collect();
        // first pick builds the triangle BVH and the placement tree: reported, not bounded
        let t0 = web_time::Instant::now();
        let first = s.pick(&rays[0]);
        let build = t0.elapsed();
        // min of 3 runs each, per ray: the ratio on one machine is stable where absolute times are not
        let few = &rays[..6];
        let (mut fast_ms, mut slow_ms) = (f64::INFINITY, f64::INFINITY);
        let (mut fast, mut slow) = (vec![], vec![]);
        for _ in 0..3 {
            let t1 = web_time::Instant::now();
            fast = rays.iter().map(|r| s.pick(r)).collect::<Vec<_>>();
            fast_ms = fast_ms.min(t1.elapsed().as_secs_f64() * 1e3 / rays.len() as f64);
            let t2 = web_time::Instant::now();
            slow = few.iter().map(|r| s.pick_linear(r)).collect::<Vec<_>>();
            slow_ms = slow_ms.min(t2.elapsed().as_secs_f64() * 1e3 / few.len() as f64);
        }
        assert_eq!(first, fast[0]);
        assert_eq!(slow[..], fast[..few.len()], "same hits as the scan");
        let inst_hits = fast.iter().flatten().filter(|h| h.mesh >= s.meshes.len()).count();
        eprintln!(
            "pick 1M tris + 50k inst: first {build:?}, bvh {fast_ms:.4} ms/ray, linear {slow_ms:.2} ms/ray, instance hits {inst_hits}/300"
        );
        assert!(inst_hits > 100, "rays must reach placements ({inst_hits})");
        assert!(
            slow_ms >= MIN_SPEEDUP * fast_ms,
            "bvh {fast_ms} ms/ray vs scan {slow_ms} ms/ray: under {MIN_SPEEDUP}x"
        );
    }

    impl Ray {
        fn tap_z(mut self, z: f32) -> Ray {
            self.origin.z = z;
            self
        }
    }
}
