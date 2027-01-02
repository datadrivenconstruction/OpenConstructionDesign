// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The body of a room under sloping roofs: the prism over its outline up to its height, lowered to
//! the underside of every roof above it. The plan is split into convex cells with one plane on top
//! each, so the volume is exact; the closed mesh is made of the same cells.

use std::collections::{BTreeMap, HashMap};

use crate::mesh::Mesh;
use crate::mesh_ops::triangulate_region;
use crate::poly::{area, centroid, clip_convex, clip_half, perimeter};
use crate::{v2, v3, V2, V3};

/// Plane z = a·x + b·y + c.
pub type Plane = [f64; 3];

/// One face of a roof: its plan outline, its top and its underside.
#[derive(Clone, Debug)]
pub struct Lid {
    pub ring: Vec<V2>,
    pub top: Plane,
    pub under: Plane,
}

/// Convex part of the plan (counter-clockwise) with its ceiling plane above the floor.
#[derive(Clone, Debug)]
struct Cell {
    ring: Vec<V2>,
    top: Plane,
}

/// A room body lowered by at least one roof.
#[derive(Clone, Debug)]
pub struct UnderRoof {
    /// Local origin: the first corner of the outline.
    o: V2,
    cells: Vec<Cell>,
    plan: f64,
}

/// Parts of a cell narrower than this are rounding.
const THIN: f64 = 1e-9;
/// Corners of cells closer than this are one corner of the mesh.
const WELD: f64 = 1e-6;

fn at(p: &Plane, q: V2) -> f64 {
    p[0] * q.x + p[1] * q.y + p[2]
}

fn real(r: &[V2]) -> bool {
    r.len() >= 3 && area(r) > THIN * perimeter(r)
}

/// The parts of `r` where `f` is below and above zero.
fn split(r: &[V2], f: &Plane) -> (Vec<V2>, Vec<V2>) {
    (clip_half(r, v2(f[0], f[1]), -f[2]), clip_half(r, v2(-f[0], -f[1]), f[2]))
}

fn minus(a: &Plane, b: &Plane) -> Plane {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn boxed(r: &[V2]) -> [f64; 4] {
    r.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)])
}

fn meet(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Plan points by square tiles, so a search looks only at what is near.
struct Tiles {
    o: V2,
    s: f64,
    n: usize,
    lists: Vec<Vec<usize>>,
}

impl Tiles {
    /// `n` tiles along the longer side of `b`; what lies outside is kept in the border tiles.
    fn new(b: &[f64; 4], n: usize) -> Tiles {
        let s = ((b[2] - b[0]).max(b[3] - b[1]) / n as f64).max(1e-3);
        Tiles { o: v2(b[0], b[1]), s, n, lists: vec![vec![]; n * n] }
    }

    fn span(&self, lo: f64, hi: f64) -> std::ops::RangeInclusive<usize> {
        let k = |v: f64| ((v / self.s).floor().max(0.0) as usize).min(self.n - 1);
        k(lo)..=k(hi)
    }

    fn put(&mut self, id: usize, p: V2) {
        let (i, j) = (*self.span(p.x - self.o.x, p.x - self.o.x).start(), *self.span(p.y - self.o.y, p.y - self.o.y).start());
        self.lists[j * self.n + i].push(id);
    }
}

fn is_convex(r: &[V2]) -> bool {
    let n = r.len();
    (0..n).all(|i| (r[(i + 1) % n] - r[i]).cross(r[(i + 2) % n] - r[(i + 1) % n]) >= 0.0)
}

/// Convex counter-clockwise pieces of a ring.
pub(crate) fn pieces(ring: &[V2]) -> Vec<Vec<V2>> {
    let mut r = ring.to_vec();
    if area(&r) < 0.0 {
        r.reverse();
    }
    // a ring that turns left at every corner may still wind twice; a roof face or a room never does
    let v = if is_convex(&r) { vec![r] } else { crate::roof::ears(&r).into_iter().map(|t| t.map(|i| r[i]).to_vec()).collect() };
    v.into_iter()
        .map(|mut p| {
            if area(&p) < 0.0 {
                p.reverse();
            }
            p
        })
        .filter(|p| real(p))
        .collect()
}

/// Convex piece of a roof face: its plan box, its outline and the plane of the underside.
type Face = ([f64; 4], Vec<V2>, Plane);

/// Whether two convex pieces share no more than an edge.
fn apart(a: &[V2], b: &[V2]) -> bool {
    let beside = |a: &[V2], b: &[V2]| {
        (0..a.len()).any(|i| {
            let d = a[(i + 1) % a.len()] - a[i];
            let l = d.len();
            l > 0.0 && b.iter().all(|&q| d.cross(q - a[i]) <= THIN * l)
        })
    };
    beside(a, b) || beside(b, a)
}

/// The faces of one roof in layers, in each of which no face lies over another. Nearly every roof
/// is one layer; a shell bent past the vertical has more. `true` marks a face that turns left:
/// those come first, so the sides of a bent shell stay whole.
fn layers(mut faces: Vec<(bool, Face)>) -> Vec<Vec<Face>> {
    faces.sort_by_key(|f| !f.0);
    let corners: Vec<V2> = faces.iter().flat_map(|(_, f)| [v2(f.0[0], f.0[1]), v2(f.0[2], f.0[3])]).collect();
    let mut tiles = Tiles::new(&boxed(&corners), ((faces.len() as f64).sqrt() as usize).clamp(1, 256));
    let mut layer: Vec<usize> = Vec::with_capacity(faces.len());
    let mut out: Vec<Vec<Face>> = vec![];
    for (i, (_, f)) in faces.iter().enumerate() {
        let mut taken = vec![];
        let cols = tiles.span(f.0[0] - tiles.o.x, f.0[2] - tiles.o.x);
        for y in tiles.span(f.0[1] - tiles.o.y, f.0[3] - tiles.o.y) {
            for x in cols.clone() {
                let near = &mut tiles.lists[y * tiles.n + x];
                let over = near.iter().filter(|&&j| meet(&faces[j].1 .0, &f.0) && !apart(&faces[j].1 .1, &f.1));
                taken.extend(over.map(|&j| layer[j]));
                near.push(i);
            }
        }
        let own = (0..out.len()).find(|l| !taken.contains(l)).unwrap_or(out.len());
        layer.push(own);
        if own == out.len() {
            out.push(vec![]);
        }
        out[own].push(f.clone());
    }
    out
}

/// Puts one layer of a roof over a cell; its faces do not lie over each other, so their areas in
/// the cell add up to the cell only where they leave no gap. A cell they cover without a gap becomes one cell a
/// face; one covered in part is halved until few faces are left over it, so the number of cells
/// grows with the faces and not with their square.
fn cover(cell: Cell, faces: &[&Face], depth: u32, out: &mut Vec<Cell>, cut: &mut bool) {
    let b = boxed(&cell.ring);
    let (over, parts): (Vec<&Face>, Vec<Vec<V2>>) = faces
        .iter()
        .filter(|f| meet(&f.0, &b))
        .map(|&f| (f, clip_convex(&cell.ring, &f.1)))
        .filter(|(_, r)| real(r))
        .unzip();
    if over.is_empty() {
        out.push(cell);
        return;
    }
    let gap = area(&cell.ring) - parts.iter().map(|r| area(r)).sum::<f64>();
    if gap.abs() <= THIN * perimeter(&cell.ring) * (over.len() + 1) as f64 {
        for (f, ring) in over.iter().zip(parts) {
            lower(Cell { ring, top: cell.top }, &f.2, out, cut);
        }
        return;
    }
    if over.len() > 6 && depth < 24 {
        let (x, y) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        let half = if b[2] - b[0] >= b[3] - b[1] { [1.0, 0.0, -x] } else { [0.0, 1.0, -y] };
        let (r, q) = split(&cell.ring, &half);
        for ring in [r, q].into_iter().filter(|r| real(r)) {
            cover(Cell { ring, top: cell.top }, &over, depth + 1, out, cut);
        }
        return;
    }
    let mut cells = vec![cell];
    for f in over {
        let mut next = Vec::with_capacity(cells.len() + 4);
        for cell in cells {
            if !real(&clip_convex(&cell.ring, &f.1)) {
                next.push(cell);
                continue;
            }
            let mut inside = cell.ring;
            for i in 0..f.1.len() {
                let (a, b) = (f.1[i], f.1[(i + 1) % f.1.len()]);
                let d = b - a;
                let l = d.len();
                if l <= 0.0 {
                    continue;
                }
                let n = v2(d.y / l, -d.x / l);
                let (keep, off) = split(&inside, &[n.x, n.y, -n.dot(a)]);
                if real(&off) {
                    next.push(Cell { ring: off, top: cell.top });
                }
                inside = keep;
            }
            if real(&inside) {
                lower(Cell { ring: inside, top: cell.top }, &f.2, &mut next, cut);
            }
        }
        cells = next;
    }
    out.append(&mut cells);
}

/// Puts the roof face over a cell that lies wholly under it; where the underside is below the
/// floor nothing of the room is left.
fn lower(cell: Cell, under: &Plane, out: &mut Vec<Cell>, cut: &mut bool) {
    let (low, high) = split(&cell.ring, &minus(under, &cell.top));
    if real(&high) {
        out.push(Cell { ring: high, top: cell.top });
    }
    if real(&low) {
        *cut = true;
        let (_, left) = split(&low, under);
        if real(&left) {
            out.push(Cell { ring: left, top: *under });
        }
    }
}

/// Whether the roof stands above the floor somewhere over the outline. One that is below it all
/// over (a porch or a lower wing) has the room on top of it, not under it.
fn above_floor(outer: &[V2], roof: &[Lid]) -> bool {
    roof.iter().any(|l| {
        pieces(&l.ring).iter().any(|p| clip_convex(outer, p).iter().any(|&q| at(&l.top, q) > THIN))
    })
}

/// The room over `rings` (outline, then holes) from `floor` up to `floor + h`, lowered to the
/// undersides of `roofs` (the faces of each); None when no roof reaches into it: the room is a
/// plain prism.
pub fn under_roof(rings: &[Vec<V2>], floor: f64, h: f64, roofs: &[impl AsRef<[Lid]>]) -> Option<UnderRoof> {
    let (outer, holes) = rings.split_first()?;
    let o = *outer.first()?;
    let shift = |r: &[V2]| r.iter().map(|&p| p - o).collect::<Vec<V2>>();
    let local = |p: &Plane| [p[0], p[1], at(p, o) - floor];
    let (outer, holes): (Vec<V2>, Vec<Vec<V2>>) = (shift(outer), holes.iter().map(|r| shift(r)).collect());
    let room = boxed(&rings[0]);
    // the faces of each roof as convex pieces, layer by layer
    let mut faces: Vec<Vec<Face>> = vec![];
    for roof in roofs {
        let near: Vec<Lid> = roof
            .as_ref()
            .iter()
            .filter(|l| meet(&room, &boxed(&l.ring)))
            .map(|l| Lid { ring: shift(&l.ring), top: local(&l.top), under: local(&l.under) })
            .collect();
        // a face that is above the ceiling everywhere has nothing to lower
        let reaches = |l: &Lid| l.ring.iter().any(|&p| at(&l.under, p) < h - THIN);
        if near.iter().any(reaches) && above_floor(&outer, &near) {
            let low = near.iter().filter(|l| reaches(l));
            let turned = low.flat_map(|l| {
                let left = area(&l.ring) > 0.0;
                pieces(&l.ring).into_iter().map(move |p| (left, (boxed(&p), p, l.under)))
            });
            faces.extend(layers(turned.collect()));
        }
    }
    if faces.is_empty() {
        return None;
    }
    let plan = area(&outer).abs() - holes.iter().map(|r| area(r).abs()).sum::<f64>();
    let first: Vec<Vec<V2>> = if holes.is_empty() {
        pieces(&outer)
    } else {
        let pts: Vec<V2> = outer.iter().chain(holes.iter().flatten()).copied().collect();
        triangulate_region(&outer, &holes)?.into_iter().map(|t| t.map(|i| pts[i]).to_vec()).filter(|r| real(r)).collect()
    };
    let mut cells: Vec<Cell> = first.into_iter().map(|ring| Cell { ring, top: [0.0, 0.0, h] }).collect();
    let mut cut = false;
    for layer in &faces {
        let all: Vec<&Face> = layer.iter().collect();
        let mut next = Vec::with_capacity(cells.len() + all.len());
        for cell in cells {
            cover(cell, &all, 0, &mut next, &mut cut);
        }
        cells = next;
    }
    cut.then_some(UnderRoof { o, cells, plan })
}

/// Corners of the mesh: plan points welded, and the heights met over each of them.
#[derive(Default)]
struct Corners {
    pts: Vec<V2>,
    grid: HashMap<(i64, i64), Vec<usize>>,
    zs: Vec<Vec<f64>>,
    ids: HashMap<(usize, usize), u32>,
    mesh: Mesh,
}

impl Corners {
    fn plan(&mut self, p: V2) -> usize {
        let k = |v: f64| (v / (4.0 * WELD)).floor() as i64;
        let (x, y) = (k(p.x), k(p.y));
        for i in x - 1..=x + 1 {
            for j in y - 1..=y + 1 {
                if let Some(&v) = self.grid.get(&(i, j)).into_iter().flatten().find(|&&v| (self.pts[v] - p).len() <= WELD) {
                    return v;
                }
            }
        }
        self.pts.push(p);
        self.zs.push(vec![0.0]);
        self.grid.entry((x, y)).or_default().push(self.pts.len() - 1);
        self.pts.len() - 1
    }

    /// Index of height `z` over corner `v`.
    fn level(&mut self, v: usize, z: f64) -> usize {
        if let Some(i) = self.zs[v].iter().position(|q| (q - z).abs() <= WELD) {
            return i;
        }
        self.zs[v].push(z);
        self.zs[v].len() - 1
    }

    fn vertex(&mut self, v: usize, l: usize, o: V3) -> u32 {
        if let Some(&i) = self.ids.get(&(v, l)) {
            return i;
        }
        let i = self.mesh.positions.len() as u32;
        self.mesh.positions.push(v3(self.pts[v].x, self.pts[v].y, self.zs[v][l]) + o);
        self.ids.insert((v, l), i);
        i
    }

    /// A convex flat face as a fan around its centre, so corners on a straight edge are kept.
    fn face(&mut self, ring: &[(usize, usize)], o: V3) {
        let mut r: Vec<u32> = ring.iter().map(|&(v, l)| self.vertex(v, l, o)).collect();
        r.dedup();
        if r.len() > 1 && r.first() == r.last() {
            r.pop();
        }
        if r.len() < 3 {
            return;
        }
        let face = self.mesh.face_of.last().map_or(0, |f| f + 1);
        let n = r.len();
        if n == 3 {
            self.mesh.triangles.push([r[0], r[1], r[2]]);
            self.mesh.face_of.push(face);
            return;
        }
        let c = r.iter().fold(v3(0.0, 0.0, 0.0), |s, &i| s + self.mesh.positions[i as usize]) * (1.0 / n as f64);
        let m = self.mesh.positions.len() as u32;
        self.mesh.positions.push(c);
        for i in 0..n {
            self.mesh.triangles.push([m, r[i], r[(i + 1) % n]]);
            self.mesh.face_of.push(face);
        }
    }

    /// All corners by tile, about one in each.
    fn tiles(&self) -> Tiles {
        let mut t = Tiles::new(&boxed(&self.pts), ((self.pts.len() as f64).sqrt() as usize).clamp(1, 256));
        for (i, &p) in self.pts.iter().enumerate() {
            t.put(i, p);
        }
        t
    }

    /// The corners strictly between `a` and `b`, in order.
    fn between(&self, tiles: &Tiles, a: usize, b: usize) -> Vec<usize> {
        let (p, q) = (self.pts[a], self.pts[b]);
        let l = (q - p).len();
        let d = (q - p) * (1.0 / l.max(1e-300));
        // column by column of tiles, only the rows the edge passes there
        let pad = 2.0 * WELD;
        let e = q - p;
        let cols = tiles.span(p.x.min(q.x) - pad - tiles.o.x, p.x.max(q.x) + pad - tiles.o.x);
        let near = cols.flat_map(|i| {
            let (y0, y1) = if e.x.abs() <= 4.0 * WELD {
                (p.y, q.y)
            } else {
                let x = tiles.o.x + i as f64 * tiles.s;
                let y = |x: f64| p.y + e.y * ((x - p.x) / e.x).clamp(0.0, 1.0);
                (y(x - pad), y(x + tiles.s + pad))
            };
            let rows = tiles.span(y0.min(y1) - pad - tiles.o.y, y0.max(y1) + pad - tiles.o.y);
            rows.flat_map(move |j| tiles.lists[j * tiles.n + i].iter().copied())
        });
        let mut on: Vec<(f64, usize)> = near
            .filter(|&v| v != a && v != b)
            .filter_map(|v| {
                let w = self.pts[v] - p;
                let t = w.dot(d);
                (t > 0.0 && t < l && d.cross(w).abs() <= WELD).then_some((t, v))
            })
            .collect();
        on.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        on.into_iter().map(|x| x.1).collect()
    }
}

impl UnderRoof {
    /// Volume over the outline as drawn (arcs as chords).
    pub fn volume(&self) -> f64 {
        self.cells.iter().map(|c| area(&c.ring) * at(&c.top, centroid(&c.ring))).sum()
    }

    /// Mean height over the whole outline, the part without headroom included.
    pub fn mean_height(&self) -> f64 {
        if self.plan > 0.0 {
            self.volume() / self.plan
        } else {
            0.0
        }
    }

    /// The closed body with its floor at `z0`. None when no part of the room is left.
    pub fn mesh(&self, z0: f64) -> Option<Mesh> {
        if self.cells.is_empty() {
            return None;
        }
        let whole = self.shell(&self.cells, z0);
        if whole.is_watertight() && (whole.volume() - self.volume()).abs() <= 1e-3 * self.volume().max(1e-3) {
            return Some(whole);
        }
        // the same body as closed prisms side by side
        let mut out = Mesh::default();
        for c in &self.cells {
            let m = self.shell(std::slice::from_ref(c), z0);
            let (base, face) = (out.positions.len() as u32, out.face_of.last().map_or(0, |f| f + 1));
            out.positions.extend(m.positions);
            out.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
            out.face_of.extend(m.face_of.iter().map(|f| f + face));
        }
        Some(out)
    }

    fn shell(&self, cells: &[Cell], z0: f64) -> Mesh {
        let o = v3(self.o.x, self.o.y, z0);
        let mut k = Corners::default();
        let mut rings: Vec<(Vec<usize>, Plane)> = vec![];
        for c in cells {
            let mut r: Vec<usize> = c.ring.iter().map(|&p| k.plan(p)).collect();
            r.dedup();
            if r.len() > 1 && r.first() == r.last() {
                r.pop();
            }
            if r.len() >= 3 {
                rings.push((r, c.top));
            }
        }
        refine(&k, &mut rings);
        // two ceilings that cross over a shared edge meet in a corner of their own
        let owner = edges(&rings);
        let mut crossed = false;
        for (&(a, b), &i) in &owner {
            let Some(&j) = owner.get(&(b, a)).filter(|_| a < b) else { continue };
            let d = |v: usize| at(&rings[i].1, k.pts[v]) - at(&rings[j].1, k.pts[v]);
            let (da, db) = (d(a), d(b));
            if da.abs() > WELD && db.abs() > WELD && (da > 0.0) != (db > 0.0) {
                let p = k.pts[a] + (k.pts[b] - k.pts[a]) * (da / (da - db));
                k.plan(p);
                crossed = true;
            }
        }
        if crossed {
            refine(&k, &mut rings);
        }
        let owner = edges(&rings);
        let tops: Vec<Vec<usize>> = rings
            .iter()
            .map(|(r, p)| {
                r.iter()
                    .map(|&v| {
                        let z = at(p, k.pts[v]).max(0.0);
                        k.level(v, z)
                    })
                    .collect()
            })
            .collect();
        for (i, (r, _)) in rings.iter().enumerate() {
            let n = r.len();
            let top: Vec<(usize, usize)> = (0..n).map(|q| (r[q], tops[i][q])).collect();
            let floor: Vec<(usize, usize)> = r.iter().rev().map(|&v| (v, 0)).collect();
            k.face(&top, o);
            k.face(&floor, o);
            for q in 0..n {
                let (u, v) = (r[q], r[(q + 1) % n]);
                let (au, av) = (tops[i][q], tops[i][(q + 1) % n]);
                let (bu, bv) = match owner.get(&(v, u)) {
                    Some(&j) => {
                        let s = &rings[j].0;
                        let find = |w: usize| s.iter().position(|&x| x == w).map_or(0, |x| tops[j][x]);
                        (find(u), find(v))
                    }
                    None => (0, 0),
                };
                let z = |c: usize, l: usize| k.zs[c][l];
                if z(u, au) + z(v, av) <= z(u, bu) + z(v, bv) {
                    continue;
                }
                // the wall between this ceiling and the lower one behind the edge
                let mut wall = vec![(u, bu), (v, bv)];
                wall.extend(steps(&k.zs[v], bv, av).into_iter().map(|l| (v, l)));
                wall.push((v, av));
                wall.push((u, au));
                wall.extend(steps(&k.zs[u], bu, au).into_iter().rev().map(|l| (u, l)));
                k.face(&wall, o);
            }
        }
        k.mesh
    }
}

/// Heights strictly between levels `lo` and `hi` of one corner, ascending.
fn steps(zs: &[f64], lo: usize, hi: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..zs.len()).filter(|&i| zs[i] > zs[lo] && zs[i] < zs[hi]).collect();
    v.sort_by(|&a, &b| zs[a].total_cmp(&zs[b]));
    v
}

fn refine(k: &Corners, rings: &mut [(Vec<usize>, Plane)]) {
    let tiles = k.tiles();
    for (r, _) in rings.iter_mut() {
        let n = r.len();
        let mut out = Vec::with_capacity(n + 4);
        for i in 0..n {
            out.push(r[i]);
            for v in k.between(&tiles, r[i], r[(i + 1) % n]) {
                if !r.contains(&v) && !out.contains(&v) {
                    out.push(v);
                }
            }
        }
        *r = out;
    }
}

/// Directed edge -> the cell on its left; in a fixed order.
fn edges(rings: &[(Vec<usize>, Plane)]) -> BTreeMap<(usize, usize), usize> {
    let mut m = BTreeMap::new();
    for (i, (r, _)) in rings.iter().enumerate() {
        for q in 0..r.len() {
            m.insert((r[q], r[(q + 1) % r.len()]), i);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<V2> {
        vec![v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)]
    }

    /// A lid with a roof 0.2 m thick, measured upright.
    fn lid(ring: Vec<V2>, under: Plane) -> Lid {
        Lid { ring, top: [under[0], under[1], under[2] + 0.2], under }
    }

    fn gable() -> Vec<Lid> {
        vec![lid(rect(-1., -1., 11., 4.), [0., 0.5, 2.]), lid(rect(-1., 4., 11., 9.), [0., -0.5, 6.])]
    }

    fn closed(u: &UnderRoof, want: f64) {
        assert!((u.volume() - want).abs() < 1e-7, "{} vs {want}", u.volume());
        let m = u.mesh(3.0).unwrap();
        assert!(m.is_watertight());
        assert!((m.volume() - want).abs() < 1e-5, "mesh {} vs {want}", m.volume());
        assert!(m.positions.iter().all(|p| p.z >= 3.0 - 1e-9));
    }

    /// The roof of an L plan whose wing is as long as wide, 30 degrees and 0.08 m thick, over a
    /// room that takes in the yard of 6.0 x 4.3 m: there its ceiling stays at 10 m.
    #[test]
    fn a_room_beside_the_wing_of_a_roof_keeps_its_height_over_the_yard() {
        let ell = [(0.0, 0.0), (10.3, 0.0), (10.3, 4.6), (4.3, 4.6), (4.3, 8.9), (0.0, 8.9)];
        let s = Some(30.0);
        // the four faces of the underside from the floor, and 258 over the yard
        let want = 250.991979 + 6.0 * 4.3 * 10.0;
        for turn in 0..24 {
            let (sin, cos) = (turn as f64 * 0.26).sin_cos();
            let turned = |p: &(f64, f64)| v2(cos * p.0 - sin * p.1, sin * p.0 + cos * p.1);
            let ring = ell.iter().map(turned).collect();
            let roof = crate::roof::Footprint { ring, slopes: vec![s, s, None, None, s, s], overhang: 0.0, base_z: 3.0, mansard: None }.build().unwrap();
            let room: Vec<V2> = [(0.0, 0.0), (10.3, 0.0), (10.3, 8.9), (0.0, 8.9)].iter().map(turned).collect();
            let u = under_roof(&[room], 0.0, 10.0, &[roof.lids(0.08)]).unwrap();
            assert!((u.volume() - want).abs() < 1e-4, "turn {turn}: {} vs {want}", u.volume());
        }
    }

    #[test]
    fn a_roof_above_the_ceiling_leaves_a_plain_prism() {
        assert!(under_roof(&[rect(0., 0., 10., 8.)], 0.0, 1.9, &[gable()]).is_none());
        assert!(under_roof(&[rect(0., 0., 10., 8.)], 0.0, 5.0, &[] as &[Vec<Lid>]).is_none());
        // a roof below the floor is not above the room
        assert!(under_roof(&[rect(0., 0., 10., 8.)], 7.0, 3.0, &[gable()]).is_none());
        // a roof beside the room
        assert!(under_roof(&[rect(20., 0., 30., 8.)], 0.0, 5.0, &[gable()]).is_none());
    }

    #[test]
    fn a_gable_cuts_a_tall_room_and_a_low_one() {
        let r = [rect(0., 0., 10., 8.)];
        // mean of 2..4 over each half
        closed(&under_roof(&r, 0.0, 6.0, &[gable()]).unwrap(), 80.0 * 3.0);
        // flat ceiling at 3: 10 · (2 · (2.5 · 2 + 3 · 2))
        closed(&under_roof(&r, 0.0, 3.0, &[gable()]).unwrap(), 220.0);
        assert!((under_roof(&r, 0.0, 6.0, &[gable()]).unwrap().mean_height() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn no_roof_over_a_part_keeps_the_height_there() {
        let half = [lid(rect(-1., -1., 5., 9.), [0., 0., 2.])];
        closed(&under_roof(&[rect(0., 0., 10., 8.)], 0.0, 3.0, &[half.to_vec()]).unwrap(), 40.0 * 2.0 + 40.0 * 3.0);
        // a hole in the middle of the roof
        let ring = [
            lid(rect(-1., -1., 4., 9.), [0., 0., 2.]),
            lid(rect(6., -1., 11., 9.), [0., 0., 2.]),
            lid(rect(4., -1., 6., 3.), [0., 0., 2.]),
            lid(rect(4., 5., 6., 9.), [0., 0., 2.]),
        ];
        closed(&under_roof(&[rect(0., 0., 10., 8.)], 0.0, 3.0, &[ring.to_vec()]).unwrap(), 76.0 * 2.0 + 4.0 * 3.0);
    }

    #[test]
    fn the_lower_of_two_roofs_counts_and_their_crossing_is_met() {
        // x/2 and 4 - x/2 cross at x = 4, both over the whole room
        let two = [lid(rect(-1., -1., 9., 9.), [0.5, 0., 1.]), lid(rect(-1., -1., 9., 9.), [-0.5, 0., 5.])];
        closed(&under_roof(&[rect(0., 0., 8., 8.)], 0.0, 9.0, &two.map(|l| vec![l])).unwrap(), 64.0 * 2.0);
        // side by side, crossing over their shared edge
        let side = [lid(rect(-1., -1., 4., 9.), [0., 0.25, 1.]), lid(rect(4., -1., 9., 9.), [0., -0.25, 3.])];
        closed(&under_roof(&[rect(0., 0., 8., 8.)], 0.0, 9.0, &[side.to_vec()]).unwrap(), 64.0 * 2.0);
    }

    #[test]
    fn a_roof_down_to_the_floor_leaves_the_part_with_headroom() {
        let r = under_roof(&[rect(0., 0., 4., 5.)], 0.0, 3.0, &[vec![lid(rect(-1., -1., 9., 9.), [1., 0., -2.])]]).unwrap();
        // up to x = 2 the underside is below the floor, from there it rises to 2
        closed(&r, 5.0 * 2.0);
        assert!((r.mean_height() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn courtyards_l_shapes_and_far_places() {
        let l = vec![v2(0., 0.), v2(10., 0.), v2(10., 4.), v2(4., 4.), v2(4., 8.), v2(0., 8.)];
        closed(&under_roof(&[l], 0.0, 6.0, &[gable()]).unwrap(), 40.0 * 3.0 + 16.0 * 3.0);
        let mut hole = rect(4., 3., 6., 5.);
        hole.reverse();
        // the courtyard takes 2 · 2 · mean(3.5..4)
        closed(&under_roof(&[rect(0., 0., 10., 8.), hole], 0.0, 6.0, &[gable()]).unwrap(), 240.0 - 4.0 * 3.75);
        let far = |r: Vec<V2>| r.into_iter().map(|p| p + v2(50_000.0, 80_000.0)).collect::<Vec<_>>();
        let lids: Vec<Lid> = gable()
            .into_iter()
            .map(|l| {
                let s = |p: Plane| [p[0], p[1], p[2] - p[1] * 80_000.0];
                Lid { ring: far(l.ring), top: s(l.top), under: s(l.under) }
            })
            .collect();
        let u = under_roof(&[far(rect(0., 0., 10., 8.))], 0.0, 6.0, &[lids]).unwrap();
        assert!((u.volume() - 240.0).abs() < 1e-6, "{}", u.volume());
    }

    /// A bowl turned over, z = 5 - (x² + y²) / 20, as `n` x `n` squares of two facets each.
    fn bowl(n: usize, from: f64) -> Vec<Lid> {
        let g = |i: usize| -7.0 + 14.0 * i as f64 / n as f64;
        let z = |p: V2| 5.0 - (p.x * p.x + p.y * p.y) / 20.0;
        let mut out = vec![];
        for i in (0..n).filter(|&i| g(i) >= from) {
            for j in 0..n {
                let c = [v2(g(i), g(j)), v2(g(i + 1), g(j)), v2(g(i + 1), g(j + 1)), v2(g(i), g(j + 1))];
                for t in [[0, 1, 2], [0, 2, 3]] {
                    let [p, q, r] = t.map(|k| c[k]);
                    let (u, w) = (q - p, r - p);
                    let (du, dw, d) = (z(q) - z(p), z(r) - z(p), u.cross(w));
                    let (a, b) = ((du * w.y - dw * u.y) / d, (u.x * dw - w.x * du) / d);
                    out.push(lid(vec![p, q, r], [a, b, z(p) - a * p.x - b * p.y]));
                }
            }
        }
        out
    }

    /// Under a finely faceted roof, over the whole room or a part of it, the body is closed;
    /// its number of cells grows with the facets and not with their square.
    #[test]
    fn a_fine_curved_roof_gives_a_closed_body() {
        let r = [rect(-5.7, -5.3, 6.1, 5.9)];
        // the mean of x² + y² over the room, exactly
        let mean = |a: f64, b: f64| (b * b * b - a * a * a) / (3.0 * (b - a));
        let over = |x0: f64| (6.1 - x0) * 11.2 * (5.0 - (mean(x0, 6.1) + mean(-5.3, 5.9)) / 20.0);
        for n in [16, 64] {
            for (from, want) in [(-7.0, over(-5.7)), (0.0, over(0.0) + 5.7 * 11.2 * 6.0)] {
                let roof = bowl(n, from);
                let t = web_time::Instant::now();
                let u = under_roof(&r, 0.0, 6.0, &[&roof]).unwrap();
                let v = u.volume();
                let cut = t.elapsed();
                let m = u.mesh(0.0).unwrap();
                eprintln!("{} facets: {} cells, volume {cut:?}, mesh {:?}", roof.len(), u.cells.len(), t.elapsed() - cut);
                assert!(m.is_watertight(), "{n} {from}");
                assert!((m.volume() - v).abs() < 1e-3, "{n} {from}: {} vs {v}", m.volume());
                let step = 14.0 / n as f64;
                assert!((v - want).abs() < 11.8 * 11.2 * step * step / 40.0, "{n} {from}: {v} vs {want}");
                assert!(u.cells.len() <= 2 * roof.len(), "{} cells under {} facets", u.cells.len(), roof.len());
            }
        }
    }

    /// A roof from y = -6 to 6 along a line of (x, z), a quad for each part of it.
    fn along(line: &[(f64, f64)]) -> Vec<Lid> {
        line.windows(2)
            .map(|w| {
                let ((x0, z0), (x1, z1)) = (w[0], w[1]);
                let a = (z1 - z0) / (x1 - x0);
                lid(rect(x0, -6., x1, 6.), [a, 0., z0 - a * x0])
            })
            .collect()
    }

    /// One roof whose faces lie over each other: the lowest counts, and what it lies double does
    /// not stand for the part of the room beside it.
    #[test]
    fn a_roof_over_itself_does_not_cover_the_room_beside_it() {
        let r = [rect(-4., -5., 4., 5.)];
        let step = std::f64::consts::PI / 8.0;
        let arc = |from: i32, to: i32| -> Vec<(f64, f64)> {
            (from..=to).map(|k| (f64::from(k) * step).sin_cos()).map(|(s, c)| (2.0 * c, 3.0 + 2.0 * s)).collect()
        };
        // a whole tube of radius 2 around z = 3, over half of the width: its lower half counts
        let tube = under_roof(&r, 0.0, 6.0, &[along(&arc(0, 16))]).unwrap();
        closed(&tube, 10.0 * (4.0 * 6.0 + 4.0 * 3.0 - 16.0 * step.sin()));
        // open below: beyond x = ±√2 its lower faces count, between them the upper ones
        let open = under_roof(&r, 0.0, 6.0, &[along(&arc(-2, 10))]).unwrap();
        let (e, c) = (2f64.sqrt(), 2.0 * step.cos());
        let (l, m) = (2.0 * step.sin(), 3.0);
        let sides = (c - e) * (m - (e + l) / 2.0) + (2.0 - c) * (m - l / 2.0);
        let middle = e * m + l * (2.0 + c) / 2.0 + (e - l) * (c + e) / 2.0;
        closed(&open, 10.0 * (4.0 * 6.0 + 2.0 * (sides + middle)));
        // an S: first and last part turn the same way and lie over each other in the middle
        let fold = under_roof(&r, 0.0, 6.0, &[along(&[(-2., 2.), (1., 2.), (-1., 3.), (2., 3.)])]).unwrap();
        closed(&fold, 10.0 * (4.0 * 6.0 + 3.0 * 2.0 + 3.0));
    }

    /// The tiles find exactly the corners a look at all of them finds.
    #[test]
    fn corners_on_an_edge_are_all_found() {
        let mut k = Corners::default();
        let mut p = vec![];
        for i in 0..40 {
            for j in 0..40 {
                p.push(k.plan(v2(i as f64 * 0.31 - 3.0, j as f64 * 0.17 + 2.0)));
            }
        }
        let tiles = k.tiles();
        for (a, b) in [(0, 39), (39, 0), (0, 1560), (1560, 0), (0, 1599), (1599, 0), (39, 1560), (5, 1205), (1205, 5), (3, 1203)] {
            let (a, b) = (p[a], p[b]);
            let (s, e) = (k.pts[a], k.pts[b] - k.pts[a]);
            let mut want: Vec<(f64, usize)> = (0..k.pts.len())
                .filter(|&v| v != a && v != b)
                .map(|v| (e.dot(k.pts[v] - s) / e.len(), (e.cross(k.pts[v] - s) / e.len()).abs(), v))
                .filter(|x| x.0 > 0.0 && x.0 < e.len() && x.1 <= WELD)
                .map(|x| (x.0, x.2))
                .collect();
            want.sort_by(|x, y| x.0.total_cmp(&y.0));
            assert!(!want.is_empty());
            assert_eq!(k.between(&tiles, a, b), want.iter().map(|x| x.1).collect::<Vec<_>>(), "{a} {b}");
        }
    }

    #[test]
    fn a_turned_room_under_a_gable_is_closed() {
        let (s, c) = 0.3f64.sin_cos();
        let r: Vec<V2> = rect(-3., -2., 3., 2.).into_iter().map(|p| v2(5.0 + p.x * c - p.y * s, 4.0 + p.x * s + p.y * c)).collect();
        let u = under_roof(&[r], 0.0, 6.0, &[gable()]).unwrap();
        // 4 - |y - 4| / 2, summed over a fine grid of the turned rectangle
        let n = 600;
        let mut sum = 0.0;
        for i in 0..n {
            for j in 0..n {
                let (a, b) = (-3.0 + 6.0 * (i as f64 + 0.5) / n as f64, -2.0 + 4.0 * (j as f64 + 0.5) / n as f64);
                sum += 4.0 - 0.5 * (a * s + b * c).abs();
            }
        }
        let want = sum * 24.0 / (n * n) as f64;
        assert!((u.volume() - want).abs() < 1e-3, "{} vs {want}", u.volume());
        assert!(u.mesh(0.0).unwrap().is_watertight());
    }
}
