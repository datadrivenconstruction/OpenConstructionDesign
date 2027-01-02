// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Components in sections and elevations. One the plane cuts goes through the common cutter part
//! by part. One seen whole is drawn by the seen lines of its type: contour, creases and borders
//! without the lines its own body hides, found once per mesh and view direction and moved to
//! every instance.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use ddc_geom::mesh::Mesh;
use ddc_geom::section::{self, Frame, Occluders};
use ddc_geom::{mesh_ops, v2, v3, V2, V3};

use crate::components::{CompInstance, CompScene};
use crate::mesh_edit::{visible_parts, Occluder, EDGE_COS, TOL};
use crate::views::{LineClass, ViewPrim};

/// A body cut or clipped by the view: (table, id, material, mesh).
pub(crate) type Body = (&'static str, i64, String, Mesh);

/// Mesh and the turn of its axes into (along the view line, depth, height), rounded to 1e-9.
type Key = (usize, [i64; 9]);

/// Seen lines of a mesh from one direction, relative to the insertion point: ends in (s, z)
/// with their depths, and the box in (s, depth, z).
#[derive(Default)]
pub(crate) struct Outline {
    edges: Vec<(V2, V2, f64, f64)>,
    /// Upright panes of glass: (left, foot, right, head) and the depth of the near face.
    glass: Vec<([f64; 4], f64)>,
    lo: V3,
    hi: V3,
}

/// Components of the model at one detail level and the outlines found so far.
#[derive(Default)]
pub(crate) struct CompBodies {
    pub scene: CompScene,
    /// Indices in `scene.instances` of all but the plants.
    pub shown: Vec<usize>,
    kept: Mutex<HashMap<Key, Arc<Outline>>>,
    /// Farthest point of each mesh from its insertion point.
    reach: std::sync::OnceLock<Vec<f64>>,
}

/// An instance seen whole behind the view line.
pub(crate) struct Behind {
    inst: usize,
    /// Insertion point in (s, depth, z).
    at: V3,
    outline: Arc<Outline>,
}

/// A component as a drawing sees it: insertion point, farthest point from it and triangles.
pub(crate) struct Load {
    pub id: i64,
    pub at: V3,
    pub reach: f64,
    pub tris: usize,
}

/// Triangles of [`box_of`].
pub(crate) const BOX_TRIS: usize = 12;

/// The box round a mesh, in its own axes.
fn box_of(m: &Mesh) -> Mesh {
    /// A flat body keeps a body.
    const LEAST: f64 = 1e-3;
    let inf = f64::INFINITY;
    let (mut lo, mut hi) = ([inf; 3], [-inf; 3]);
    for p in &m.positions {
        for (k, c) in [p.x, p.y, p.z].into_iter().enumerate() {
            (lo[k], hi[k]) = (lo[k].min(c), hi[k].max(c));
        }
    }
    for (l, h) in lo.iter().zip(&mut hi) {
        *h = h.max(l + LEAST);
    }
    let at = |k: usize, c: usize| if c >> k & 1 == 0 { lo[k] } else { hi[k] };
    let positions = (0..8).map(|c| v3(at(0, c), at(1, c), at(2, c))).collect();
    let sides: [[u32; 4]; 6] = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let triangles = sides.iter().flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]]).collect();
    Mesh { positions, triangles, face_of: vec![0; BOX_TRIS] }
}

fn mirrored(m: &[f64; 12]) -> bool {
    m[0] * (m[5] * m[10] - m[6] * m[9]) - m[1] * (m[4] * m[10] - m[6] * m[8]) + m[2] * (m[4] * m[9] - m[5] * m[8]) < 0.0
}

/// The triangles of each part of a mesh as a mesh of its own, corners shared within the part.
fn parts(m: &Mesh, at: impl Fn(V3) -> V3, flip: bool) -> BTreeMap<u32, Mesh> {
    let mut out: BTreeMap<u32, (Mesh, HashMap<u32, u32>)> = BTreeMap::new();
    for (t, f) in m.triangles.iter().zip(&m.face_of) {
        let (part, map) = out.entry(*f).or_default();
        let mut tri = t.map(|k| {
            *map.entry(k).or_insert_with(|| {
                part.positions.push(at(m.positions[k as usize]));
                (part.positions.len() - 1) as u32
            })
        });
        if flip {
            tri.swap(1, 2);
        }
        part.triangles.push(tri);
        part.face_of.push(*f);
    }
    out.into_iter().map(|(f, (part, _))| (f, part)).collect()
}

/// Lines where a smooth surface turns away from a viewer looking along +y.
fn contour(m: &Mesh) -> Vec<(V3, V3)> {
    let m = mesh_ops::weld(m, TOL);
    let mut sides: BTreeMap<(u32, u32), Vec<V3>> = BTreeMap::new();
    for t in &m.triangles {
        let [a, b, c] = t.map(|k| m.positions[k as usize]);
        let n = (b - a).cross(c - a);
        if n.len() <= 1e-18 {
            continue;
        }
        let n = n.normalized();
        for k in 0..3 {
            let (i, j) = (t[k], t[(k + 1) % 3]);
            sides.entry((i.min(j), i.max(j))).or_default().push(n);
        }
    }
    let faces = |n: &V3| n.y < -1e-9;
    sides
        .into_iter()
        .filter(|(_, n)| matches!(&n[..], [p, q] if faces(p) != faces(q) && p.dot(*q) >= EDGE_COS))
        .map(|((i, j), _)| (m.positions[i as usize], m.positions[j as usize]))
        .collect()
}

/// The pane `b`, a sheet of glass turned as `outline` turns it, shows to the viewer; None when it
/// is seen edge on or is no upright rectangle.
fn pane(b: &Mesh) -> Option<([f64; 4], f64)> {
    /// A pane narrower than this is seen edge on, m.
    const LEAST: f64 = 0.1;
    let inf = f64::INFINITY;
    let (mut r, mut near, mut far) = ([inf, inf, -inf, -inf], inf, -inf);
    for p in &b.positions {
        r = [r[0].min(p.x), r[1].min(p.z), r[2].max(p.x), r[3].max(p.z)];
        (near, far) = (near.min(p.y), far.max(p.y));
    }
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    // every column of an upright sheet is covered twice, by its near and its far face
    let area: f64 = b
        .triangles
        .iter()
        .map(|t| {
            let [p, q, s] = t.map(|k| b.positions[k as usize]);
            ((q.x - p.x) * (s.z - p.z) - (s.x - p.x) * (q.z - p.z)).abs() / 2.0
        })
        .sum();
    (w >= LEAST && h >= LEAST && far - near <= w && (area / 2.0 - w * h).abs() < 1e-2 * w * h).then_some((r, near))
}

fn outline(m: &Mesh, mats: &[String], turn: impl Fn(V3) -> V3, flip: bool) -> Outline {
    let inf = f64::INFINITY;
    let (mut lo, mut hi) = (v3(inf, inf, inf), v3(-inf, -inf, -inf));
    for p in m.positions.iter().map(|p| turn(*p)) {
        lo = v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    if !(lo.x <= hi.x) {
        return Outline::default();
    }
    // the whole body stands behind the view line
    let back = 1.0 - lo.y;
    let bodies = parts(m, |p| turn(p) + v3(0.0, back, 0.0), flip);
    let tris: Vec<[V3; 3]> = bodies.values().flat_map(|b| b.triangles.iter().map(|t| t.map(|k| b.positions[k as usize]))).collect();
    let frame = Frame { o: v2(0.0, 0.0), u: v2(1.0, 0.0), far: None, cut: false };
    let own = section::section_occ(&[], &[], &tris, &frame).occ;
    let mut edges = vec![];
    for b in bodies.values() {
        for (p, q) in mesh_ops::edges(b, EDGE_COS, TOL).into_iter().chain(contour(b)) {
            let (a, z) = (v2(p.x, p.z), v2(q.x, q.z));
            for (a, z, da, dz) in seen(&own, a, z, p.y, q.y) {
                edges.push((a, z, da - back, dz - back));
            }
        }
    }
    let glazed = |f: &u32| mats.get(*f as usize).is_some_and(|m| crate::sections::see_through(m));
    let glass = bodies.iter().filter(|(f, _)| glazed(f)).filter_map(|(_, b)| pane(b)).map(|(r, d)| (r, d - back)).collect();
    Outline { edges, glass, lo, hi }
}

/// Portions of an edge no face hides, with the depths of their ends.
fn seen(occ: &Occluders, p: V2, q: V2, dp: f64, dq: f64) -> Vec<(V2, V2, f64, f64)> {
    let e = q - p;
    let ee = e.dot(e);
    if ee < 1e-18 {
        return vec![];
    }
    let dep = |x: V2| dp + (dq - dp) * ((x - p).dot(e) / ee);
    occ.visible(p, q, dp, dq).into_iter().map(|(a, b)| (a, b, dep(a), dep(b))).collect()
}

impl CompBodies {
    /// The bodies of only the components `keep` names; meshes and outlines found so far are shared.
    pub fn only(&self, keep: impl Fn(i64) -> bool) -> CompBodies {
        CompBodies {
            scene: self.scene.clone(),
            shown: self.shown.iter().copied().filter(|&k| keep(self.scene.instances[k].id)).collect(),
            kept: Mutex::new(self.kept.lock().unwrap_or_else(|e| e.into_inner()).clone()),
            reach: self.reach.clone(),
        }
    }

    /// Rows of the turn from component axes to (s, depth, z) for a view line along `u`.
    fn turn(i: &CompInstance, u: V2) -> [f64; 9] {
        let m = i.matrix();
        let mut r = [0.0; 9];
        for c in 0..3 {
            r[c] = u.x * m[c] + u.y * m[4 + c];
            r[3 + c] = -u.y * m[c] + u.x * m[4 + c];
            r[6 + c] = m[8 + c];
        }
        r
    }

    fn outline(&self, i: &CompInstance, u: V2) -> Arc<Outline> {
        let r = Self::turn(i, u);
        let key = (i.mesh, r.map(|v| (v * 1e9).round() as i64));
        let kept = || self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(o) = kept().get(&key) {
            return o.clone();
        }
        let at = |p: V3| v3(r[0] * p.x + r[1] * p.y + r[2] * p.z, r[3] * p.x + r[4] * p.y + r[5] * p.z, r[6] * p.x + r[7] * p.y + r[8] * p.z);
        let o = Arc::new(outline(&self.scene.meshes[i.mesh], &self.scene.materials[i.mesh], at, mirrored(&i.matrix())));
        // a stopped drawing may have left faces out
        if !ddc_geom::cancel::requested() {
            kept().insert(key, o.clone());
        }
        o
    }

    /// Bodies the view line or the far limit crosses, per part with its material, and the
    /// instances seen whole; the ones in front of the line or past the limit are left out.
    pub fn split(&self, a: V2, u: V2, far: f64) -> (Vec<Body>, Vec<Behind>) {
        let (mut crossed, mut behind) = (vec![], vec![]);
        for &k in &self.shown {
            if ddc_geom::cancel::requested() {
                break;
            }
            let i = &self.scene.instances[k];
            let o = i.placement.origin;
            let rel = v2(o.0, o.1) - a;
            let at = v3(rel.dot(u), rel.dot(v2(-u.y, u.x)), o.2);
            let outline = self.outline(i, u);
            let (lo, hi) = (at.y + outline.lo.y, at.y + outline.hi.y);
            if hi < 0.0 || lo > far || outline.edges.is_empty() {
                continue;
            }
            if lo > 2e-4 && hi <= far {
                behind.push(Behind { inst: k, at, outline });
                continue;
            }
            let world = |p: V3| {
                let q = i.apply((p.x, p.y, p.z));
                v3(q.0, q.1, q.2)
            };
            let mats = &self.scene.materials[i.mesh];
            for (f, part) in parts(&self.scene.meshes[i.mesh], world, mirrored(&i.matrix())) {
                crossed.push(("comp", i.id, mats.get(f as usize).cloned().unwrap_or_default(), part));
            }
        }
        (crossed, behind)
    }

    /// The components shown but for those `off` names, each as one body where it stands; those
    /// `boxed` names as the box of their type.
    pub fn placed<'a>(&'a self, off: &'a dyn Fn(i64) -> bool, boxed: &'a dyn Fn(i64) -> bool) -> impl Iterator<Item = (i64, Mesh)> + 'a {
        let all = self.shown.iter().map(move |&k| &self.scene.instances[k]);
        all.filter(move |i| !off(i.id)).map(move |i| {
            let m = if boxed(i.id) { self.stand(box_of(&self.scene.meshes[i.mesh]), i) } else { self.body_of(i) };
            (i.id, m)
        })
    }

    /// What the components shown would cost a drawing.
    pub fn loads(&self) -> impl Iterator<Item = Load> + '_ {
        let reach = self.reach();
        self.shown.iter().map(move |&k| {
            let i = &self.scene.instances[k];
            let o = i.placement.origin;
            Load { id: i.id, at: v3(o.0, o.1, o.2), reach: reach[i.mesh] * i.scale.abs(), tris: self.scene.meshes[i.mesh].triangles.len() }
        })
    }

    fn reach(&self) -> &[f64] {
        self.reach.get_or_init(|| {
            let far = |m: &Arc<Mesh>| m.positions.iter().map(|p| p.len()).fold(0.0, f64::max);
            self.scene.meshes.iter().map(far).collect()
        })
    }

    /// Bodies of the components shown whose ball (insertion point, radius) `meets` lets through,
    /// but for those `off` names.
    pub fn near<'a>(&'a self, meets: &'a dyn Fn(V3, f64) -> bool, off: &'a dyn Fn(i64) -> bool) -> impl Iterator<Item = Mesh> + 'a {
        let reach = self.reach();
        let all = self.shown.iter().map(move |&k| &self.scene.instances[k]);
        all.filter(move |i| {
            let o = i.placement.origin;
            meets(v3(o.0, o.1, o.2), reach[i.mesh] * i.scale.abs()) && !off(i.id)
        })
        .map(move |i| self.body_of(i))
    }

    fn body_of(&self, i: &CompInstance) -> Mesh {
        self.stand((*self.scene.meshes[i.mesh]).clone(), i)
    }

    /// `m` in the axes of its type moved to where `i` stands.
    fn stand(&self, mut m: Mesh, i: &CompInstance) -> Mesh {
        for p in &mut m.positions {
            let q = i.apply((p.x, p.y, p.z));
            *p = v3(q.0, q.1, q.2);
        }
        if mirrored(&i.matrix()) {
            m.triangles.iter_mut().for_each(|t| t.swap(1, 2));
        }
        m
    }

    /// World triangles of the instances seen whole, `budget` at most: they hide what is behind.
    pub fn faces(&self, behind: &[Behind], mut budget: usize, out: &mut Vec<[V3; 3]>) {
        for b in behind {
            let i = &self.scene.instances[b.inst];
            let m = &self.scene.meshes[i.mesh];
            if m.triangles.len() > budget {
                continue;
            }
            budget -= m.triangles.len();
            let flip = mirrored(&i.matrix());
            let world: Vec<V3> = m
                .positions
                .iter()
                .map(|p| {
                    let q = i.apply((p.x, p.y, p.z));
                    v3(q.0, q.1, q.2)
                })
                .collect();
            out.extend(m.triangles.iter().map(|t| {
                let [p, q, r] = t.map(|k| world[k as usize]);
                if flip { [p, r, q] } else { [p, q, r] }
            }));
        }
    }

    /// The components shown, by id.
    pub fn ids(&self) -> std::collections::HashSet<i64> {
        self.shown.iter().map(|&k| self.scene.instances[k].id).collect()
    }

    /// The panes of glass of the instances seen whole that nothing in front covers.
    pub fn panes(&self, behind: &[Behind], occ: &Occluders, prims: &mut Vec<ViewPrim>) {
        for b in behind {
            let element = self.scene.instances[b.inst].id;
            for (r, d) in &b.outline.glass {
                let (s0, z0, s1, z1) = (r[0] + b.at.x, r[1] + b.at.z, r[2] + b.at.x, r[3] + b.at.z);
                if crate::sections::clear_pane(occ, [s0, z0, s1, z1], d + b.at.y) {
                    prims.push(ViewPrim::Pane { table: "comp", element, ring: vec![(s0, z0), (s1, z0), (s1, z1), (s0, z1)] });
                }
            }
        }
    }

    /// Lines of the instances seen whole that neither a cut fill nor another body hides.
    pub fn draw(&self, behind: &[Behind], occ: &Occluders, class: LineClass, prims: &mut Vec<ViewPrim>, grow: &mut dyn FnMut(V2)) {
        let fills: Vec<Occluder> = prims.iter().filter_map(Occluder::of).collect();
        let lines = ddc_geom::layered::par_map(behind, |b| {
            if ddc_geom::cancel::requested() {
                return vec![];
            }
            let (o, by) = (&b.outline, v2(b.at.x, b.at.z));
            let (lo, hi) = (v2(o.lo.x, o.lo.z) + by, v2(o.hi.x, o.hi.z) + by);
            let near: Vec<&Occluder> = fills.iter().filter(|f| f.touches(lo, hi)).collect();
            let mut out = vec![];
            for &(p, q, dp, dq) in &o.edges {
                for (p, q, _, _) in seen(occ, p + by, q + by, dp + b.at.y, dq + b.at.y) {
                    out.extend(visible_parts(p, q, &near));
                }
            }
            out
        });
        for (b, l) in behind.iter().zip(lines) {
            let element = self.scene.instances[b.inst].id;
            for (p, q) in l {
                grow(p);
                grow(q);
                prims.push(ViewPrim::Edge { table: "comp", element, class, a: (p.x, p.y), b: (q.x, q.y) });
            }
        }
    }

    #[cfg(test)]
    fn outlines(&self) -> usize {
        self.kept.lock().unwrap().len()
    }
}

#[cfg(test)]
#[path = "comp_seen_tests.rs"]
mod tests;
