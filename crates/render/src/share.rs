// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Equal bodies share one mesh on the GPU: meshes that differ only by a move are drawn as instances
//! of one of them, whatever made them. The scene itself is not changed (picking, section, export
//! keep reading its meshes); element numbers travel in the placements.

use crate::chunks::{Inst, Instanced, CELL};
use crate::scene::{is_foliage, is_translucent, Scene, SceneMesh};
use glam::{Mat4, Vec3};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Fewer copies stay in cell chunks: a group costs its own draw.
const MIN_COPIES: usize = 16;
/// Triangles the copies must hold together to pay for that draw.
const MIN_TRIS: usize = 4_000;
/// Vertices of two copies may differ by this much (single precision far from the origin), m.
const TOL: f32 = 2e-4;

/// Tag, category, triangle list hash, vertex count, size in centimetres.
type Bucket = (u32, u8, u64, usize, [i64; 3]);

struct Shape {
    /// The body the others are compared with.
    first: Arc<SceneMesh>,
    bucket: Bucket,
    /// `first` moved to its own origin; made only once the shape is shared.
    proto: Option<Arc<SceneMesh>>,
    key: u64,
    /// Placements of the previous call: the renderer compares groups by pointer.
    inst: Arc<Vec<Inst>>,
    /// Was a group after the previous call.
    shared: bool,
}

#[derive(Default)]
pub(crate) struct Sharer {
    /// Mesh address to (the mesh, category, shape): each body is examined once.
    known: HashMap<usize, (Arc<SceneMesh>, u8, Option<usize>)>,
    shapes: HashMap<usize, Shape>,
    buckets: HashMap<Bucket, Vec<usize>>,
    next: usize,
}

fn origin(m: &SceneMesh) -> Vec3 {
    Vec3::from_array(m.positions[0])
}

fn same(a: &SceneMesh, b: &SceneMesh) -> bool {
    let (oa, ob) = (origin(a), origin(b));
    a.triangles == b.triangles
        && a.positions.len() == b.positions.len()
        && a.positions.iter().zip(&b.positions).all(|(p, q)| {
            ((Vec3::from_array(*p) - oa) - (Vec3::from_array(*q) - ob)).abs().max_element() <= TOL
        })
}

impl Sharer {
    fn shape(&mut self, m: &Arc<SceneMesh>, cat: u8) -> Option<usize> {
        if m.positions.is_empty() || m.triangles.is_empty() || is_translucent(m.tag) || is_foliage(m.tag) {
            return None;
        }
        let o = origin(m);
        let (mut lo, mut hi) = (Vec3::ZERO, Vec3::ZERO);
        for p in &m.positions {
            let q = Vec3::from_array(*p) - o;
            lo = lo.min(q);
            hi = hi.max(q);
        }
        let size = (hi - lo) * 100.0;
        let mut h = DefaultHasher::new();
        m.triangles.hash(&mut h);
        let bucket: Bucket = (
            m.tag,
            cat,
            h.finish(),
            m.positions.len(),
            [size.x.round() as i64, size.y.round() as i64, size.z.round() as i64],
        );
        let at = self.buckets.entry(bucket).or_default();
        if let Some(&s) = at.iter().find(|&&s| same(&self.shapes[&s].first, m)) {
            return Some(s);
        }
        let id = self.next;
        self.next += 1;
        at.push(id);
        let mut h = DefaultHasher::new();
        (bucket, id, "share").hash(&mut h);
        self.shapes.insert(id, Shape { first: m.clone(), bucket, proto: None, key: h.finish(), inst: Arc::default(), shared: false });
        Some(id)
    }

    /// The scene with repeated meshes turned into instance groups; `None` when nothing repeats
    /// enough. `draws` is the draw limit of a moving frame: the groups that save the most per draw
    /// add at most half of it beyond the cell chunks they empty, and never take a scene under the limit past it.
    pub(crate) fn share(&mut self, scene: &Scene, draws: u64) -> Option<Scene> {
        let mut next = HashMap::with_capacity(scene.meshes.len());
        let of: Vec<Option<usize>> = scene
            .meshes
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let (ptr, cat) = (Arc::as_ptr(m) as usize, scene.cat(i));
                let shape = match self.known.get(&ptr) {
                    Some(&(_, c, s)) if c == cat => s,
                    _ => self.shape(m, cat),
                };
                next.insert(ptr, (m.clone(), cat, shape));
                shape
            })
            .collect();
        self.known = next;
        let mut count: HashMap<usize, usize> = HashMap::new();
        of.iter().flatten().for_each(|&s| *count.entry(s).or_default() += 1);
        // shapes no body has any more
        self.shapes.retain(|id, s| {
            let keep = count.contains_key(id);
            if !keep {
                if let Some(at) = self.buckets.get_mut(&s.bucket) {
                    at.retain(|x| x != id);
                }
            }
            keep
        });
        self.buckets.retain(|_, v| !v.is_empty());
        // a group made last time stays down to half of what it took to make it
        let repeats = |s: usize| {
            let shape = &self.shapes[&s];
            let (n, tris) = (count[&s], shape.first.triangles.len());
            let less = if shape.shared { 2 } else { 1 };
            n * less >= MIN_COPIES && n * tris * less >= MIN_TRIS
        };
        // meshes per cell chunk, and how many of them each repeated shape holds there
        let mut cells: HashMap<([i32; 3], bool), usize> = HashMap::new();
        let mut spread: HashMap<usize, HashMap<([i32; 3], bool), usize>> = HashMap::new();
        for ((m, s), b) in scene.meshes.iter().zip(&of).zip(&scene.boxes) {
            let cell = (((b.min + b.max) * 0.5 / CELL).floor().as_ivec3().to_array(), is_translucent(m.tag));
            *cells.entry(cell).or_default() += 1;
            if let Some(s) = s.filter(|&s| repeats(s)) {
                *spread.entry(s).or_default().entry(cell).or_default() += 1;
            }
        }
        let draws_of = |s: usize| spread[&s].len().min(count[&s] / MIN_COPIES + 1);
        let saved = |s: usize| count[&s] * self.shapes[&s].first.triangles.len() / draws_of(s);
        // the groups there are first, so an edit near the limit does not swap them
        let mut order: Vec<usize> = spread.keys().copied().collect();
        order.sort_by_key(|&s| (!self.shapes[&s].shared, std::cmp::Reverse(saved(s)), s));
        let held: usize = scene.instanced.iter().map(|g| g.inst.len() / MIN_COPIES + 1).sum();
        let draws = usize::try_from(draws).unwrap_or(usize::MAX);
        let mut allowed = (draws / 2).saturating_sub(held);
        // a scene still under the limit does not go past it
        let room = (cells.len() + held < draws).then(|| draws - cells.len() - held);
        allowed = allowed.min(room.unwrap_or(allowed));
        let (allowed, room) = (allowed as i64, room.map_or(i64::MAX, |r| r as i64));
        let mut added = 0i64;
        let chosen: HashSet<usize> = order
            .into_iter()
            .filter(|&s| {
                let emptied = spread[&s].iter().filter(|(c, n)| cells[c] == **n).count();
                let n = added + draws_of(s) as i64 - emptied as i64;
                // a quarter of slack for a group that is already there, never past the draw limit
                let limit = if self.shapes[&s].shared { (allowed + allowed / 4).min(room) } else { allowed };
                let fits = n <= limit;
                if fits {
                    added = n;
                    for (c, n) in &spread[&s] {
                        if let Some(left) = cells.get_mut(c) {
                            *left -= n;
                        }
                    }
                }
                fits
            })
            .collect();
        self.shapes.iter_mut().for_each(|(id, s)| s.shared = chosen.contains(id));
        // ordered: the group list is the same for the same scene
        let mut rows: BTreeMap<usize, (u8, Vec<Inst>)> = BTreeMap::new();
        let (mut meshes, mut boxes, mut cats) = (vec![], vec![], vec![]);
        for (i, m) in scene.meshes.iter().enumerate() {
            match of[i] {
                Some(s) if chosen.contains(&s) => {
                    let row = Inst { m: Mat4::from_translation(origin(m)), element: m.element };
                    rows.entry(s).or_insert_with(|| (scene.cat(i), vec![])).1.push(row);
                }
                _ => {
                    meshes.push(m.clone());
                    boxes.push(scene.boxes[i]);
                    cats.push(scene.cat(i));
                }
            }
        }
        if meshes.len() == scene.meshes.len() {
            return None;
        }
        cats.extend((0..scene.instanced.len()).map(|g| scene.cat(scene.meshes.len() + g)));
        let mut groups = scene.instanced.clone();
        for (s, (cat, v)) in rows {
            let Some(shape) = self.shapes.get_mut(&s) else {
                continue;
            };
            if *shape.inst != v {
                shape.inst = Arc::new(v);
            }
            let first = &shape.first;
            let proto = shape.proto.get_or_insert_with(|| {
                let o = origin(first);
                Arc::new(SceneMesh {
                    element: 0,
                    tag: first.tag,
                    positions: first.positions.iter().map(|p| (Vec3::from_array(*p) - o).to_array()).collect(),
                    triangles: first.triangles.clone(),
                })
            });
            let mut group = Instanced::shared(shape.key, proto.clone(), shape.inst.clone());
            group.whole = true;
            groups.push(group);
            cats.push(cat);
        }
        let mut out = Scene::from_parts(meshes, boxes).with_instanced(groups).with_cats(cats);
        out.bounds = scene.bounds;
        out.focus = scene.focus;
        out.cut_lines = scene.cut_lines.clone();
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunks::box_mesh;
    use crate::scene::Aabb;

    /// A body of 36 triangles: three boxes, so equal bodies are not told apart by their box alone.
    fn body(at: Vec3, element: u32, tag: u32, h: f32) -> SceneMesh {
        let mut out = SceneMesh { element, tag, positions: vec![], triangles: vec![] };
        for i in 0..3 {
            let min = at + Vec3::new(i as f32 * 0.2, 0.0, 0.0);
            let b = box_mesh(&Aabb { min, max: min + Vec3::new(0.1, 0.1, h) }, element, tag);
            let base = out.positions.len() as u32;
            out.positions.extend(b.positions);
            out.triangles.extend(b.triangles.iter().map(|t| t.map(|v| v + base)));
        }
        out
    }

    fn at(i: u32) -> Vec3 {
        Vec3::new((i % 40) as f32 * 1.37 + 500.0, (i / 40) as f32 * 0.91, 3.3)
    }

    fn field(n: u32) -> Vec<SceneMesh> {
        (0..n).map(|i| body(at(i), i + 1, 0, 1.0)).collect()
    }

    #[test]
    fn moved_copies_become_one_mesh_and_keep_their_elements() {
        let mut v = field(1000);
        v.push(body(Vec3::ZERO, 5000, 0, 2.0));
        let scene = Scene::new(v);
        let out = Sharer::default().share(&scene, 2500).expect("shared");
        assert_eq!((out.meshes.len(), out.instanced.len()), (1, 1));
        assert_eq!(out.meshes[0].element, 5000, "a body of its own stays");
        let g = &out.instanced[0];
        assert_eq!(g.inst.len(), 1000);
        for (k, i) in g.inst.iter().enumerate() {
            assert_eq!(i.element, k as u32 + 1);
            for (p, q) in g.proto.positions.iter().zip(&scene.meshes[k].positions) {
                let got = i.m.transform_point3(Vec3::from_array(*p));
                assert!(got.distance(Vec3::from_array(*q)) < 1e-3, "{got} {q:?}");
            }
        }
        assert_eq!(out.bounds, scene.bounds);
    }

    #[test]
    fn an_edit_leaves_the_shared_mesh_and_an_unchanged_group_keeps_its_rows() {
        let v: Vec<Arc<SceneMesh>> = field(1000).into_iter().map(Arc::new).collect();
        let make = |v: &[Arc<SceneMesh>]| {
            Scene::new(v.iter().map(|m| (**m).clone()).collect())
        };
        let mut s = Sharer::default();
        let first = s.share(&make(&v), 2500).unwrap();
        let again = s.share(&make(&v), 2500).unwrap();
        assert!(Arc::ptr_eq(&first.instanced[0].proto, &again.instanced[0].proto));
        assert!(Arc::ptr_eq(&first.instanced[0].inst, &again.instanced[0].inst));
        let mut edited = v.clone();
        edited[7] = Arc::new(body(at(7), 8, 0, 1.5));
        let third = s.share(&make(&edited), 2500).unwrap();
        assert!(Arc::ptr_eq(&first.instanced[0].proto, &third.instanced[0].proto));
        assert_eq!((third.instanced[0].inst.len(), third.meshes.len()), (999, 1));
    }

    /// Near the limit an edit keeps the set of groups.
    #[test]
    fn an_edit_near_the_limit_keeps_the_groups() {
        // two shapes in one cell each, room for one group only
        let field = |n: u32, m: u32| {
            let a = (0..n).map(|i| body(Vec3::new(0.01 * i as f32, 0.0, 0.0), i, 0, 1.0));
            let b = (0..m).map(|i| body(Vec3::new(20.0 + 0.01 * i as f32, 0.0, 0.0), 5000 + i, 0, 2.0));
            Scene::new(a.chain(b).chain([body(Vec3::ZERO, 9000, 0, 3.0), body(Vec3::new(20.0, 0.0, 0.0), 9001, 0, 3.0)]).collect())
        };
        let mut s = Sharer::default();
        // a group here costs min(1 cell, ..) = 1 draw and empties nothing; 2 draws allow 1
        let first = s.share(&field(200, 190), 2).unwrap();
        assert_eq!(first.instanced.len(), 1);
        assert_eq!(first.instanced[0].inst.len(), 200);
        let edited = s.share(&field(180, 210), 2).unwrap();
        assert_eq!(edited.instanced.len(), 1);
        assert_eq!(edited.instanced[0].inst.len(), 180, "the group there is stays");
    }

    #[test]
    fn the_slack_of_old_groups_stops_at_the_draw_limit() {
        // five shapes over four cells, each cell kept by a body of its own: every group is one draw more
        let cell = |k: u32, i: u32| Vec3::new(20.0 * k as f32 + 0.01 * i as f32, 0.0, 0.0);
        let mut v = vec![];
        for s in 0..5 {
            v.extend((0..200).map(|i| body(cell(s % 4, i), s * 1000 + i, 0, 1.0 + 0.25 * s as f32)));
        }
        v.extend((0..4).map(|k| body(cell(k, 0), 9000 + k, 0, 5.0)));
        let scene = Scene::new(v);
        let mut sharer = Sharer::default();
        assert_eq!(sharer.share(&scene, 2500).unwrap().instanced.len(), 5);
        let out = sharer.share(&scene, 8).unwrap();
        assert_eq!(out.instanced.len(), 4, "4 cells and 4 groups are the limit of 8");
    }

    #[test]
    fn few_copies_glass_and_other_categories_are_left_alone() {
        assert!(Sharer::default().share(&Scene::new(field(8)), 2500).is_none());
        let glass = crate::scene::TAG_GLASS;
        let panes = (0..500).map(|i| body(at(i), i, glass, 1.0)).collect();
        assert!(Sharer::default().share(&Scene::new(panes), 2500).is_none());
        let cats: Vec<u8> = (0..1000).map(|i| (i % 2) as u8).collect();
        let out = Sharer::default().share(&Scene::new(field(1000)).with_cats(cats), 2500).unwrap();
        assert_eq!(out.instanced.len(), 2);
        assert_eq!([out.cat(0), out.cat(1)], [0, 1]);
    }
}
