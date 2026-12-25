// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The body of a room under sloping roofs: the prism over its outline up to its height, lowered to
//! the underside of every roof above it. The plan is split into convex cells with one plane on top
//! each, so the volume is exact; the closed mesh is made of the same cells.

use std::collections::{BTreeMap, HashMap};

use crate::mesh::Mesh;
use crate::mesh_ops::triangulate_region;
use crate::poly::{area, centroid, clip_convex, clip_half, convex_pieces, perimeter};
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

fn is_convex(r: &[V2]) -> bool {
    let n = r.len();
    (0..n).all(|i| (r[(i + 1) % n] - r[i]).cross(r[(i + 2) % n] - r[(i + 1) % n]) >= 0.0)
}

/// Convex counter-clockwise pieces of a ring.
fn pieces(ring: &[V2]) -> Vec<Vec<V2>> {
    let mut r = ring.to_vec();
    if area(&r) < 0.0 {
        r.reverse();
    }
    // a ring that turns left at every corner may still wind twice; a roof face or a room never does
    let v = if is_convex(&r) { vec![r] } else { convex_pieces(&r) };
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

/// Puts the roof face over a cell that lies wholly under it; where the underside is below the
/// floor nothing of the room is left.
fn lower(cell: Cell, lid: &Lid, out: &mut Vec<Cell>, cut: &mut bool) {
    let (low, high) = split(&cell.ring, &minus(&lid.under, &cell.top));
    if real(&high) {
        out.push(Cell { ring: high, top: cell.top });
    }
    if real(&low) {
        *cut = true;
        let (_, left) = split(&low, &lid.under);
        if real(&left) {
            out.push(Cell { ring: left, top: lid.under });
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
pub fn under_roof(rings: &[Vec<V2>], floor: f64, h: f64, roofs: &[Vec<Lid>]) -> Option<UnderRoof> {
    let (outer, holes) = rings.split_first()?;
    let o = *outer.first()?;
    let shift = |r: &[V2]| r.iter().map(|&p| p - o).collect::<Vec<V2>>();
    let local = |p: &Plane| [p[0], p[1], at(p, o) - floor];
    let (outer, holes): (Vec<V2>, Vec<Vec<V2>>) = (shift(outer), holes.iter().map(|r| shift(r)).collect());
    let mut lids: Vec<Lid> = vec![];
    for roof in roofs {
        let near: Vec<Lid> = roof
            .iter()
            .filter(|l| meet(&boxed(&rings[0]), &boxed(&l.ring)))
            .map(|l| Lid { ring: shift(&l.ring), top: local(&l.top), under: local(&l.under) })
            .collect();
        // a face that is above the ceiling everywhere has nothing to lower
        let reaches = |l: &Lid| l.ring.iter().any(|&p| at(&l.under, p) < h - THIN);
        if near.iter().any(reaches) && above_floor(&outer, &near) {
            lids.extend(near.into_iter().filter(reaches));
        }
    }
    if lids.is_empty() {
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
    for lid in &lids {
        for piece in pieces(&lid.ring) {
            let pb = boxed(&piece);
            let mut next = Vec::with_capacity(cells.len() + 4);
            for cell in cells {
                if !meet(&pb, &boxed(&cell.ring)) || !real(&clip_convex(&cell.ring, &piece)) {
                    next.push(cell);
                    continue;
                }
                let mut inside = cell.ring;
                for i in 0..piece.len() {
                    let (a, b) = (piece[i], piece[(i + 1) % piece.len()]);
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
                    lower(Cell { ring: inside, top: cell.top }, lid, &mut next, &mut cut);
                }
            }
            cells = next;
        }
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

    /// The corners strictly between `a` and `b`, in order.
    fn between(&self, a: usize, b: usize) -> Vec<usize> {
        let (p, q) = (self.pts[a], self.pts[b]);
        let l = (q - p).len();
        let d = (q - p) * (1.0 / l.max(1e-300));
        let mut on: Vec<(f64, usize)> = (0..self.pts.len())
            .filter(|&v| v != a && v != b)
            .filter_map(|v| {
                let w = self.pts[v] - p;
                let t = w.dot(d);
                (t > 0.0 && t < l && d.cross(w).abs() <= WELD).then_some((t, v))
            })
            .collect();
        on.sort_by(|x, y| x.0.total_cmp(&y.0));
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
    for (r, _) in rings.iter_mut() {
        let n = r.len();
        let mut out = Vec::with_capacity(n + 4);
        for i in 0..n {
            out.push(r[i]);
            for v in k.between(r[i], r[(i + 1) % n]) {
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

    #[test]
    fn a_roof_above_the_ceiling_leaves_a_plain_prism() {
        assert!(under_roof(&[rect(0., 0., 10., 8.)], 0.0, 1.9, &[gable()]).is_none());
        assert!(under_roof(&[rect(0., 0., 10., 8.)], 0.0, 5.0, &[]).is_none());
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
