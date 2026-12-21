// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! LOD octree: each node keeps an even sample of its points and hands the rest to its children,
//! so drawing the nodes nearest the root first gives a coarse but complete picture.
use ddc_geom::pm::Pm;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    pub fn of(pts: &[[f32; 3]]) -> Option<Aabb> {
        let first = *pts.first()?;
        let mut b = Aabb {
            min: first,
            max: first,
        };
        for p in pts {
            for k in 0..3 {
                b.min[k] = b.min[k].min(p[k]);
                b.max[k] = b.max[k].max(p[k]);
            }
        }
        Some(b)
    }
    pub fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|k| p[k] >= self.min[k] && p[k] <= self.max[k])
    }
    pub fn intersects(&self, o: &Aabb) -> bool {
        (0..3).all(|k| self.min[k] <= o.max[k] && self.max[k] >= o.min[k])
    }
    pub fn inside(&self, o: &Aabb) -> bool {
        (0..3).all(|k| self.min[k] >= o.min[k] && self.max[k] <= o.max[k])
    }
    fn center(&self) -> [f32; 3] {
        [
            0.5 * (self.min[0] + self.max[0]),
            0.5 * (self.min[1] + self.max[1]),
            0.5 * (self.min[2] + self.max[2]),
        ]
    }
    fn size(&self) -> f32 {
        (0..3)
            .map(|k| self.max[k] - self.min[k])
            .fold(0.0, f32::max)
    }
    /// Cube `oct` (bit 0 x, bit 1 y, bit 2 z) of this box.
    fn child(&self, oct: usize) -> Aabb {
        let c = self.center();
        let mut b = *self;
        for k in 0..3 {
            if oct >> k & 1 == 1 {
                b.min[k] = c[k];
            } else {
                b.max[k] = c[k];
            }
        }
        b
    }
    fn dist2(&self, p: [f32; 3]) -> f32 {
        (0..3)
            .map(|k| (self.min[k] - p[k]).max(0.0).max(p[k] - self.max[k]))
            .map(|d| d * d)
            .sum()
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub bounds: Aabb,
    /// Range in `Octree::order`.
    pub start: u32,
    pub len: u32,
    pub children: Vec<u32>,
    pub depth: u8,
}

/// Point indices grouped by node; nodes in breadth-first order (index 0 = root).
#[derive(Debug, Clone, Default)]
pub struct Octree {
    pub nodes: Vec<Node>,
    pub order: Vec<u32>,
}

/// What a frame draws: nodes chosen within the budget, and the clip test still needed per point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    pub nodes: Vec<u32>,
    /// Points taken from each of `nodes`: all of it, or a leading part (its first points are an
    /// even sample) when the budget ends inside it.
    pub take: Vec<u32>,
    pub points: usize,
    /// True when some chosen node is only partly inside the clip box.
    pub clip_points: bool,
}

const MAX_DEPTH: u8 = 20;

impl Octree {
    /// `cap`: points kept by one node (64k suits a GPU draw call).
    pub fn build(pts: &[[f32; 3]], cap: usize) -> Octree {
        let cap = cap.max(1);
        let Some(b) = Aabb::of(pts) else {
            return Octree::default();
        };
        // a cube, so children stay cubes and sampling density is even in all axes
        let s = b.size().max(1e-6);
        let root = Aabb {
            min: b.min,
            max: [b.min[0] + s, b.min[1] + s, b.min[2] + s],
        };
        let mut t = Octree {
            nodes: Vec::new(),
            order: Vec::with_capacity(pts.len()),
        };
        let mut queue = std::collections::VecDeque::new();
        queue.push_back((
            root,
            (0..pts.len() as u32).collect::<Vec<u32>>(),
            0u8,
            None::<u32>,
        ));
        while let Some((bx, mut idx, depth, parent)) = queue.pop_front() {
            let id = t.nodes.len() as u32;
            if let Some(p) = parent {
                t.nodes[p as usize].children.push(id);
            }
            let keep: Vec<u32>;
            let rest: Vec<u32>;
            if idx.len() <= cap || depth >= MAX_DEPTH {
                keep = std::mem::take(&mut idx);
                rest = Vec::new();
            } else {
                // one point per grid cell first (even spread), then fill up by stride
                let (k, r) = grid_sample(pts, &idx, &bx, cap);
                keep = k;
                rest = r;
            }
            // scattered order, so any leading part of a node is an even sample of it
            let mut keep = keep;
            keep.sort_unstable_by_key(|&i| i.wrapping_mul(0x9E37_79B1));
            let start = t.order.len() as u32;
            t.order.extend_from_slice(&keep);
            t.nodes.push(Node {
                bounds: bx,
                start,
                len: keep.len() as u32,
                children: Vec::new(),
                depth,
            });
            if rest.is_empty() {
                continue;
            }
            let c = bx.center();
            let mut parts: [Vec<u32>; 8] = Default::default();
            for i in rest {
                let p = pts[i as usize];
                let oct = (p[0] >= c[0]) as usize
                    | ((p[1] >= c[1]) as usize) << 1
                    | ((p[2] >= c[2]) as usize) << 2;
                parts[oct].push(i);
            }
            for (oct, part) in parts.into_iter().enumerate() {
                if !part.is_empty() {
                    queue.push_back((bx.child(oct), part, depth + 1, Some(id)));
                }
            }
        }
        t
    }

    pub fn points_of(&self, node: u32) -> &[u32] {
        let n = &self.nodes[node as usize];
        &self.order[n.start as usize..(n.start + n.len) as usize]
    }

    /// Nodes to draw for a camera at `eye` (local coordinates): coarse first, then the nodes that
    /// look biggest (size / distance), until `budget` points. Nodes outside `clip` are skipped.
    pub fn select(&self, eye: [f32; 3], budget: usize, clip: Option<&Aabb>) -> Selection {
        self.pick(None, eye, budget, clip)
    }

    /// As `select`, but a node partly inside `clip` is charged only its points inside, so the
    /// budget goes to points that are drawn. `points` then counts drawn points.
    pub fn select_clipped(
        &self,
        pts: &[[f32; 3]],
        eye: [f32; 3],
        budget: usize,
        clip: Option<&Aabb>,
    ) -> Selection {
        self.pick(Some(pts), eye, budget, clip)
    }

    fn pick(
        &self,
        pts: Option<&[[f32; 3]]>,
        eye: [f32; 3],
        budget: usize,
        clip: Option<&Aabb>,
    ) -> Selection {
        let mut sel = Selection::default();
        if self.nodes.is_empty() {
            return sel;
        }
        let mut heap = BinaryHeap::new();
        heap.push(Pri(f32::INFINITY, 0));
        while let Some(Pri(_, id)) = heap.pop() {
            let n = &self.nodes[id as usize];
            let mut partial = None;
            if let Some(c) = clip {
                if !n.bounds.intersects(c) {
                    continue;
                }
                if !n.bounds.inside(c) {
                    sel.clip_points = true;
                    partial = pts.map(|p| (p, c));
                }
            }
            let left = budget - sel.points;
            if left == 0 {
                break;
            }
            let k = match partial {
                Some((p, c)) => {
                    let (mut inside, mut k) = (0usize, 0usize);
                    for &i in self.points_of(id) {
                        if inside == left {
                            break;
                        }
                        k += 1;
                        inside += c.contains(p[i as usize]) as usize;
                    }
                    sel.points += inside;
                    k
                }
                None => {
                    let k = (n.len as usize).min(left);
                    sel.points += k;
                    k
                }
            };
            sel.nodes.push(id);
            sel.take.push(k as u32);
            if k < n.len as usize {
                // finer detail below a node that was not drawn whole adds nothing
                continue;
            }
            for &ch in &n.children {
                let b = &self.nodes[ch as usize].bounds;
                let d = b.dist2(eye).sqrt().max(1e-3);
                heap.push(Pri(b.size() / d, ch));
            }
        }
        sel
    }

    /// Points of a selection, clipped per point when needed.
    pub fn visible<'a>(
        &'a self,
        sel: &'a Selection,
        pts: &'a [[f32; 3]],
        clip: Option<&'a Aabb>,
    ) -> impl Iterator<Item = u32> + 'a {
        sel.nodes
            .iter()
            .zip(&sel.take)
            .flat_map(move |(&n, &k)| self.points_of(n)[..k as usize].iter().copied())
            .filter(move |&i| !sel.clip_points || clip.is_none_or(|c| c.contains(pts[i as usize])))
    }
}

/// Up to `cap` points of `idx` spread over a grid in `bx`; returns (kept, rest).
fn grid_sample(pts: &[[f32; 3]], idx: &[u32], bx: &Aabb, cap: usize) -> (Vec<u32>, Vec<u32>) {
    let g = ((cap as f32).cbrt_p().ceil() as usize).max(1);
    let s = bx.size().max(1e-6);
    let mut seen = vec![false; g * g * g];
    let mut keep = Vec::with_capacity(cap);
    let mut rest = Vec::with_capacity(idx.len());
    for &i in idx {
        let p = pts[i as usize];
        let cell = |k: usize| (((p[k] - bx.min[k]) / s * g as f32) as usize).min(g - 1);
        let key = (cell(0) * g + cell(1)) * g + cell(2);
        if keep.len() < cap && !seen[key] {
            seen[key] = true;
            keep.push(i);
        } else {
            rest.push(i);
        }
    }
    if keep.len() < cap {
        // sparse node: top up evenly from the rest
        let need = cap - keep.len();
        let step = (rest.len() / need.max(1)).max(1);
        let mut left = Vec::with_capacity(rest.len());
        for (k, i) in rest.into_iter().enumerate() {
            if k % step == 0 && keep.len() < cap {
                keep.push(i);
            } else {
                left.push(i);
            }
        }
        rest = left;
    }
    (keep, rest)
}

#[derive(PartialEq)]
struct Pri(f32, u32);
impl Eq for Pri {}
impl PartialOrd for Pri {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Pri {
    fn cmp(&self, o: &Self) -> Ordering {
        self.0.total_cmp(&o.0).then(o.1.cmp(&self.1))
    }
}
