// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall bodies kept by their full geometric input, so an edit builds only the walls it changes.
//!
//! Two stores: a level's joined and cut walls as a whole (the storeys of a typical floor, a scene
//! drawn again), and single pieces: a layer piece cut by the openings and slabs that reach it, and
//! a piece shaped by its top, its foot and its voids. The join of a level always runs over all its
//! walls, and its outlines are part of the keys of the pieces: what a neighbour changes in a wall
//! is seen there. A key is the exact input (float bits), never a hash alone.

use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ddc_geom::arc::{arc_bodies, ArcAxis, BulgeRing};
use ddc_geom::csg::{Body, Plane, Poly};
use ddc_geom::cut::{check_cutter, cut_prism, cut_walls_by, live_cutters, CutBody, CutError, Cutter, Filler};
use ddc_geom::join_tolerant::join_tolerant;
use ddc_geom::layered::{layer_footprints, plain_pieces, JoinPrefs, Layer, Opening, Strip};
use ddc_geom::mesh::Mesh;
use ddc_geom::wall_edit::EndPrefs;
use ddc_geom::wall_lean::Lean;
use ddc_geom::{Profile, Tol, V2, V3};

/// Words (8 bytes) in one generation of a store; a store holds two generations. The pieces of
/// 1,000 walls under roofs take 3.1M words and have to fit in one. A storey taken from its pieces
/// again costs little, so storeys get less.
#[cfg(target_arch = "wasm32")]
const PIECES: usize = 7 << 19;
#[cfg(not(target_arch = "wasm32"))]
const PIECES: usize = 8 << 20;
const STOREYS: usize = PIECES / 7;
const VOIDS: usize = PIECES / 7;

/// Values by their full key, bounded in size: past `half` words the older generation goes, and
/// what is asked for again moves to the younger one. Of the values larger than `half` the last one
/// is kept, up to `2 * half` words, apart from the others: it never pushes them out.
struct Memo<V> {
    new: HashMap<Vec<u64>, (V, usize)>,
    old: HashMap<Vec<u64>, (V, usize)>,
    large: Option<(Vec<u64>, V, usize)>,
    words: usize,
    half: usize,
}

impl<V: Clone> Memo<V> {
    fn new(half: usize) -> Self {
        Memo { new: HashMap::new(), old: HashMap::new(), large: None, words: 0, half }
    }

    fn get(&mut self, key: &[u64]) -> Option<V> {
        if let Some((v, _)) = self.new.get(key) {
            return Some(v.clone());
        }
        if let Some(l) = self.large.as_ref().filter(|l| l.0 == key) {
            return Some(l.1.clone());
        }
        let (k, (v, words)) = self.old.remove_entry(key)?;
        self.insert(k, v.clone(), words);
        Some(v)
    }

    /// `words`: size of the value.
    fn put(&mut self, mut key: Vec<u64>, v: V, words: usize) {
        key.shrink_to_fit();
        // and the maps' own share of an entry
        let words = words + key.len() + 16;
        self.insert(key, v, words);
    }

    fn insert(&mut self, key: Vec<u64>, v: V, words: usize) {
        if words > 2 * self.half {
            return;
        }
        if words > self.half {
            self.large = Some((key, v, words));
            return;
        }
        if self.words + words > self.half {
            self.old = std::mem::take(&mut self.new);
            self.words = 0;
        }
        self.words += words;
        if let Some((_, was)) = self.new.insert(key, (v, words)) {
            self.words -= was;
        }
    }
}

/// Key under construction: lists carry their length, so two inputs never read as one. The structs
/// are taken apart field by field: a new field does not compile until it is part of the key.
struct Key(Vec<u64>);

impl Key {
    fn new(kind: u64, tol: Tol) -> Self {
        let Tol { length, angle } = tol;
        let mut k = Key(vec![kind]);
        k.f(&[length, angle]);
        k
    }

    fn n(&mut self, n: usize) {
        self.0.push(n as u64);
    }

    fn f(&mut self, v: &[f64]) {
        self.0.extend(v.iter().map(|x| x.to_bits()));
    }

    fn list<T>(&mut self, v: &[T], mut each: impl FnMut(&mut Self, &T)) {
        self.n(v.len());
        for x in v {
            each(self, x);
        }
    }

    fn opt<T: ?Sized>(&mut self, v: Option<&T>, each: impl FnOnce(&mut Self, &T)) {
        self.n(usize::from(v.is_some()));
        if let Some(x) = v {
            each(self, x);
        }
    }

    fn p2(&mut self, p: &V2) {
        let V2 { x, y } = *p;
        self.f(&[x, y]);
    }

    fn p3(&mut self, p: &V3) {
        let V3 { x, y, z } = *p;
        self.f(&[x, y, z]);
    }

    fn ring(&mut self, r: &[V2]) {
        self.list(r, Self::p2);
    }

    fn line(&mut self, l: &[(f64, f64)]) {
        self.list(l, |k, &(u, h)| k.f(&[u, h]));
    }

    fn strip(&mut self, s: &Strip) {
        let Strip { a, b, layers, offset0, base, height } = s;
        self.p2(a);
        self.p2(b);
        self.f(&[*offset0, *base, *height]);
        self.list(layers, |k, l| {
            let Layer { thickness, priority } = l;
            k.f(&[*thickness]);
            k.n(usize::from(*priority));
        });
    }

    fn openings(&mut self, ops: &[Opening]) {
        self.list(ops, |k, o| {
            let Opening { along, width, sill, height } = *o;
            k.f(&[along, width, sill, height]);
        });
    }

    fn cutter(&mut self, c: &Cutter) {
        let Cutter { ring, holes, z0, z1 } = c;
        self.ring(ring);
        self.list(holes, |k, h| k.ring(h));
        self.f(&[*z0, *z1]);
    }

    fn mesh(&mut self, m: &Mesh) {
        let Mesh { positions, triangles, face_of } = m;
        self.list(positions, Self::p3);
        self.list(triangles, |k, t| t.iter().for_each(|&i| k.n(i as usize)));
        self.list(face_of, |k, &f| k.n(f as usize));
    }

    fn body(&mut self, b: &Body) {
        let Body { polys } = b;
        self.list(polys, |k, p| {
            let Poly { pts, plane: Plane { n, w, p }, tag } = p;
            k.list(pts, Self::p3);
            k.p3(n);
            k.f(&[*w]);
            p.iter().for_each(|q| k.p3(q));
            k.n(*tag as usize);
        });
    }

    fn axis(&mut self, ax: &ArcAxis) {
        let ArcAxis { a, b, bulge, center, radius, start, sweep } = *ax;
        self.p2(&a);
        self.p2(&b);
        self.p2(&center);
        self.f(&[bulge, radius, start, sweep]);
    }

    fn lean(&mut self, l: &Lean) {
        let Lean { angle, top_scale } = *l;
        self.f(&[angle, top_scale]);
    }

    fn rings(&mut self, layers: &[Vec<BulgeRing>]) {
        self.list(layers, |k, rs| {
            k.list(rs, |k, r| {
                let BulgeRing { pts, bulges } = r;
                k.ring(pts);
                k.list(bulges, |k, &b| k.f(&[b]));
            });
        });
    }

    fn outlines(&mut self, layers: &[Vec<Profile>]) {
        self.list(layers, |k, ps| {
            k.list(ps, |k, p| {
                let Profile { outer, holes } = p;
                k.ring(outer);
                k.list(holes, |k, h| k.ring(h));
            });
        });
    }
}

/// A cut layer piece or the reason it has none.
pub type Piece = Arc<Result<CutBody, CutError>>;

/// Joined footprints, node fillers and the cut of one level's walls.
pub struct WallCut {
    pub fps: Vec<Vec<Vec<Profile>>>,
    pub fillers: Vec<Filler>,
    /// Owner of each filler: (wall, layer).
    pub filler_owners: Vec<(usize, usize)>,
    /// `[wall][layer][piece]`.
    pub walls: Vec<Vec<Vec<Piece>>>,
    /// Bodies of `fillers`.
    pub filled: Vec<Piece>,
    /// Dropped cutters and openings.
    pub skipped: Vec<CutError>,
    /// Walls whose joined outline failed and are drawn without joins, with the reason.
    pub uncut: Vec<(usize, String)>,
    /// Pairs left out of the join, `(i, i)` for a wall drawn without joins.
    pub left_out: Vec<(usize, usize)>,
}

/// What brings a cut piece to its drawn form, in the order of the fields.
pub struct Shape<'a> {
    pub a: V2,
    pub dir: V2,
    pub base: f64,
    pub height: f64,
    /// Axis of an arc wall; a straight one is measured from `a` along `dir`.
    pub arc: Option<&'a ArcAxis>,
    pub top: Option<&'a [(f64, f64)]>,
    pub foot: Option<&'a [(f64, f64)]>,
    pub voids: &'a Voids,
}

/// The bodies taken out of a wall, and their number in the store: a list of a hundred thousand
/// polygons is one word in the key of each piece it cuts.
pub struct Voids {
    bodies: Vec<Body>,
    id: usize,
}

/// A shaped piece. `gone`: the voids left nothing of it, and `mesh` is the piece before them.
pub struct Shaped {
    pub mesh: Mesh,
    pub gone: bool,
}

type Kept = Arc<dyn Any + Send + Sync>;

pub struct WallCuts {
    /// Off: every call computes from all cutters (the reference the stores are checked against).
    pub on: bool,
    storeys: Mutex<Memo<Arc<WallCut>>>,
    pieces: Mutex<Memo<Kept>>,
    voids: Mutex<Memo<usize>>,
    /// Numbers given out by `voids`; one is never given twice, also after its list was dropped.
    numbers: AtomicUsize,
    /// Walls built, not taken from a store, since the last [`WallCuts::take_built`].
    #[cfg(test)]
    built: Mutex<std::collections::BTreeSet<usize>>,
    /// Ids of the walls the last scenes asked the database about, since [`WallCuts::take_read`].
    #[cfg(test)]
    read: Mutex<std::collections::BTreeSet<i64>>,
}

impl Default for WallCuts {
    fn default() -> Self {
        WallCuts {
            on: true,
            storeys: Mutex::new(Memo::new(STOREYS)),
            pieces: Mutex::new(Memo::new(PIECES)),
            voids: Mutex::new(Memo::new(VOIDS)),
            numbers: AtomicUsize::new(0),
            #[cfg(test)]
            built: Default::default(),
            #[cfg(test)]
            read: Default::default(),
        }
    }
}

fn mesh_words(m: &Mesh) -> usize {
    3 * m.positions.len() + 2 * m.triangles.len() + 12
}

fn piece_words(p: &Result<CutBody, CutError>) -> usize {
    p.as_ref().map_or(4, |b| mesh_words(&b.mesh))
}

impl WallCuts {
    /// The cut of `strips`; cutters that cannot reach a wall or filler in height are dropped
    /// first, as the cut itself ignores them, so a storey's key does not see far levels.
    pub fn get(
        &self,
        strips: &[Strip],
        prefs: &[JoinPrefs],
        ops: &[Vec<Opening>],
        slabs: Vec<Cutter>,
        height: f64,
        tol: Tol,
    ) -> Arc<WallCut> {
        if !self.on {
            return Arc::new(self.compute(strips, prefs, ops, &slabs, vec![], tol));
        }
        let (slabs, bad) = reaching(strips, slabs, height, tol);
        let mut key = Key::new(0, tol);
        key.f(&[height]);
        key.list(strips, Key::strip);
        key.list(prefs, |k, ends| {
            for e in ends {
                k.opt(e.as_ref(), |k, e| {
                    let EndPrefs { kind, allowed } = *e;
                    k.n(kind as usize);
                    k.n(usize::from(allowed));
                });
            }
        });
        key.list(ops, |k, o| k.openings(o));
        key.list(&slabs, Key::cutter);
        key.list(&bad, |k, e| k.list(e.to_string().as_bytes(), |k, &b| k.n(usize::from(b))));
        if let Some(c) = lock(&self.storeys).get(&key.0) {
            return c;
        }
        // unlocked: a worker building storeys shares the store with the window
        let c = Arc::new(self.compute(strips, prefs, ops, &slabs, bad, tol));
        if ddc_geom::cancel::met() {
            return c;
        }
        let outlines = c.fps.iter().flatten().flatten().map(|p| 2 * p.outer.len() + 6);
        let bodies = c.walls.iter().flatten().flatten().chain(&c.filled).map(|p| piece_words(p) + 2);
        let words = outlines.sum::<usize>() + bodies.sum::<usize>();
        lock(&self.storeys).put(key.0, c.clone(), words);
        c
    }

    /// `bad`: the invalid cutters taken out before, reported first as the cut reports its own.
    fn compute(
        &self,
        strips: &[Strip],
        prefs: &[JoinPrefs],
        ops: &[Vec<Opening>],
        slabs: &[Cutter],
        bad: Vec<CutError>,
        tol: Tol,
    ) -> WallCut {
        let (fps, joined, uncut, left_out) = match join_tolerant(strips, prefs, tol) {
            Ok(t) => {
                let uncut = t.left_out.walls.iter().map(|(i, e)| (*i, e.to_string())).collect();
                (t.footprints, Some(t.joined), uncut, t.left_out.all_pairs())
            }
            // never nothing: the walls as drawn, without joins
            Err(_) => {
                let plain = |(i, s): (usize, &Strip)| layer_footprints(s, &plain_pieces(s), i, tol).unwrap_or_default();
                (strips.iter().enumerate().map(plain).collect(), None, vec![], (0..strips.len()).map(|i| (i, i)).collect())
            }
        };
        let (rings, filler_owners) = joined.map(|j| (j.fillers, j.filler_owners)).unwrap_or_default();
        let fillers: Vec<Filler> = rings
            .into_iter()
            .zip(&filler_owners)
            .map(|(ring, o)| {
                let s = &strips[o.0];
                Filler { ring, zb: s.base, zt: s.base + s.height }
            })
            .collect();
        let (walls, filled, mut skipped) =
            cut_walls_by(strips, &fps, ops, slabs, &fillers, tol, |wall, ring, zb, zt, cutters| {
                self.piece(wall, ring, (zb, zt), cutters, tol)
            });
        skipped.splice(0..0, bad);
        WallCut { fps, fillers, filler_owners, walls, filled, skipped, uncut, left_out }
    }

    /// A value of the piece store; `kind` in the key keeps the types apart. `words` is its size.
    fn kept<T: Any + Send + Sync>(
        &self,
        wall: Option<usize>,
        key: impl FnOnce() -> Key,
        words: impl FnOnce(&T) -> usize,
        make: impl FnOnce() -> T,
    ) -> Arc<T> {
        let key = self.on.then(|| key().0);
        let hit = key.as_ref().and_then(|k| lock(&self.pieces).get(k));
        if let Some(v) = hit.and_then(|v| v.downcast::<T>().ok()) {
            return v;
        }
        #[cfg(test)]
        lock(&self.built).extend(wall);
        #[cfg(not(test))]
        let _ = wall;
        let v = Arc::new(make());
        // stopped work can look like a body that has no cut
        if let Some(k) = key.filter(|_| !ddc_geom::cancel::met()) {
            lock(&self.pieces).put(k, v.clone(), words(&v));
        }
        v
    }

    /// [`cut_prism`] by the cutters that reach the piece, the only ones it reads.
    fn piece(&self, wall: Option<usize>, ring: &[V2], (zb, zt): (f64, f64), cutters: &[&Cutter], tol: Tol) -> Piece {
        let live = live_cutters(ring, zb, zt, cutters, tol);
        let key = || {
            let mut k = Key::new(1, tol);
            k.ring(ring);
            k.f(&[zb, zt]);
            k.list(&live, |k, c| k.cutter(c));
            k
        };
        self.kept(wall, key, piece_words, || cut_prism(ring, zb, zt, &live, tol))
    }

    /// `bodies` for [`Shape::voids`]: equal lists get the same number.
    pub fn voids(&self, bodies: Vec<Body>) -> Voids {
        if !self.on || bodies.is_empty() {
            return Voids { bodies, id: 0 };
        }
        let mut k = Key(vec![]);
        k.list(&bodies, Key::body);
        let mut known = lock(&self.voids);
        let id = known.get(&k.0).unwrap_or_else(|| {
            let id = self.numbers.fetch_add(1, Ordering::Relaxed) + 1;
            known.put(k.0, id, 1);
            id
        });
        Voids { bodies, id }
    }

    /// The piece `m` of wall `wall` under its top, on its foot and without its voids.
    pub fn shaped(&self, wall: usize, m: &Mesh, how: &Shape, tol: Tol) -> Arc<Shaped> {
        let Shape { a, dir, base, height, arc, top, foot, voids } = *how;
        if top.is_none() && foot.is_none() && voids.bodies.is_empty() {
            return Arc::new(Shaped { mesh: m.clone(), gone: false });
        }
        let key = || {
            let mut k = Key::new(2, tol);
            k.mesh(m);
            k.p2(&a);
            k.p2(&dir);
            k.f(&[base, height]);
            k.opt(arc, Key::axis);
            k.opt(top, Key::line);
            k.opt(foot, Key::line);
            k.n(voids.id);
            k
        };
        self.kept(Some(wall), key, |s: &Shaped| mesh_words(&s.mesh), || {
            let mut m = m.clone();
            if let Some(t) = top {
                match arc {
                    Some(ax) => ddc_geom::top::apply_arc(&mut m, ax, base, height, t),
                    None => ddc_geom::top::apply(&mut m, a, dir, base, height, t),
                }
            }
            if let Some(f) = foot {
                ddc_geom::top::apply_base(&mut m, a, dir, base, f);
            }
            if voids.bodies.is_empty() {
                return Shaped { mesh: m, gone: false };
            }
            let mut body = Body::from_mesh(&m, 0);
            for c in &voids.bodies {
                body = body.subtract(c, tol);
            }
            let left = body.to_mesh();
            let gone = left.triangles.is_empty();
            Shaped { mesh: if gone { m } else { left }, gone }
        })
    }

    /// [`arc_bodies`] of an arc wall, or why it has none.
    pub fn arc(
        &self,
        wall: usize,
        s: &Strip,
        bulge: f64,
        rings: &[Vec<BulgeRing>],
        ops: &[Opening],
        tol: Tol,
    ) -> Arc<Result<Vec<Vec<Piece>>, String>> {
        let key = || {
            let mut k = Key::new(3, tol);
            k.strip(s);
            k.f(&[bulge]);
            k.rings(rings);
            k.openings(ops);
            k
        };
        let words = |r: &Result<Vec<Vec<Piece>>, String>| {
            r.iter().flatten().flatten().map(|p| piece_words(p) + 2).sum::<usize>() + 32
        };
        self.kept(Some(wall), key, words, || {
            arc_bodies(s, bulge, rings, ops, tol)
                .map(|ls| ls.into_iter().map(|l| l.into_iter().map(Arc::new).collect()).collect())
                .map_err(|e| e.to_string())
        })
    }

    /// Layer meshes of a leaning wall. Each foot is paired with its joined top, where it has one.
    #[allow(clippy::too_many_arguments)]
    pub fn leaning(
        &self,
        wall: usize,
        s: &Strip,
        bulge: f64,
        lean: &Lean,
        feet: Feet,
        ops: &[Opening],
        tol: Tol,
    ) -> Arc<Vec<(usize, Mesh)>> {
        let key = || {
            let mut k = Key::new(4, tol);
            k.strip(s);
            k.f(&[bulge]);
            k.lean(lean);
            k.openings(ops);
            match feet {
                Feet::Arc(b, t) => {
                    k.n(0);
                    k.rings(b);
                    k.opt(t, Key::rings);
                }
                Feet::Straight(b, t) => {
                    k.n(1);
                    k.outlines(b);
                    k.opt(t, Key::outlines);
                }
            }
            k
        };
        let words = |v: &Vec<(usize, Mesh)>| v.iter().map(|(_, m)| mesh_words(m) + 1).sum::<usize>();
        self.kept(Some(wall), key, words, || match feet {
            Feet::Arc(b, t) => ddc_geom::wall_lean::ring_meshes(s, bulge, lean, b, t, ops, tol),
            Feet::Straight(b, t) => ddc_geom::wall_lean::layer_meshes(s, lean, b, t, ops, tol),
        })
    }

    /// Indices of the walls built since the last call.
    #[cfg(test)]
    pub fn take_built(&self) -> Vec<usize> {
        std::mem::take(&mut *lock(&self.built)).into_iter().collect()
    }

    #[cfg(test)]
    pub fn note_reads(&self, wall: i64, read: bool) {
        lock(&self.read).extend(read.then_some(wall));
    }

    #[cfg(test)]
    pub fn take_read(&self) -> Vec<i64> {
        std::mem::take(&mut *lock(&self.read)).into_iter().collect()
    }

    /// Words held by the stores (storeys, pieces, voids), by their own count.
    #[cfg(test)]
    pub fn sizes(&self) -> [usize; 3] {
        fn of<V>(m: &Memo<V>) -> usize {
            m.words + m.old.values().map(|v| v.1).sum::<usize>() + m.large.as_ref().map_or(0, |l| l.2)
        }
        [of(&lock(&self.storeys)), of(&lock(&self.pieces)), of(&lock(&self.voids))]
    }
}

/// Base outlines of a leaning wall's layers and the joined ones of its top.
#[derive(Clone, Copy)]
pub enum Feet<'a> {
    Arc(&'a [Vec<BulgeRing>], Option<&'a [Vec<BulgeRing>]>),
    Straight(&'a [Vec<Profile>], Option<&'a [Vec<Profile>]>),
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Valid cutters whose height range overlaps some wall or filler by more than `tol`, the test
/// `cut_prism` applies, and the invalid ones as the cut reports them: by their index in all
/// of `slabs`, wherever they stand.
fn reaching(
    strips: &[Strip],
    slabs: Vec<Cutter>,
    height: f64,
    tol: Tol,
) -> (Vec<Cutter>, Vec<CutError>) {
    let lo = strips.iter().map(|s| s.base).fold(0.0_f64, f64::min);
    let hi = strips.iter().map(|s| s.base + s.height).fold(height, f64::max);
    let all = !(lo.is_finite() && hi.is_finite());
    let mut bad = vec![];
    let mut kept = vec![];
    for (k, c) in slabs.into_iter().enumerate() {
        match check_cutter(k, &c) {
            Err(e) => bad.push(e),
            Ok(()) if all || c.z1 > lo + tol.length && c.z0 < hi - tol.length => kept.push(c),
            Ok(()) => {}
        }
    }
    (kept, bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_geom::layered::Layer;
    use ddc_geom::v2;

    fn wall(x0: f64, x1: f64) -> Strip {
        Strip {
            a: v2(x0, 0.0),
            b: v2(x1, 0.0),
            layers: vec![Layer::new(0.2)],
            offset0: -0.1,
            base: 0.0,
            height: 3.0,
        }
    }

    fn slab(z0: f64, z1: f64) -> Cutter {
        Cutter {
            ring: vec![v2(-1.0, -1.0), v2(5.0, -1.0), v2(5.0, 1.0), v2(-1.0, 1.0)],
            holes: vec![],
            z0,
            z1,
        }
    }

    /// A broken cutter on a far level, one far valid and one that cuts: the shared cut reports
    /// the same issues by the same indices and gives the same bodies as the full one.
    #[test]
    fn a_far_broken_cutter_is_reported_as_the_full_cut_reports_it() {
        let strips = [wall(0.0, 4.0)];
        let prefs: Vec<JoinPrefs> = vec![[None, None]];
        let ops = vec![vec![Opening {
            along: 1.0,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
        }]];
        let mut broken = slab(-9.0, -8.8);
        broken.ring.truncate(2);
        let slabs = vec![slab(-6.2, -6.0), broken, slab(2.8, 3.0), slab(4.0, 3.5)];
        let tol = Tol::default();
        let run = |on: bool| {
            let w = WallCuts {
                on,
                ..Default::default()
            };
            let c = w.get(&strips, &prefs, &ops, slabs.clone(), 3.0, tol);
            (format!("{:?}", c.skipped), format!("{:?}", c.walls))
        };
        let (full, shared) = (run(false), run(true));
        assert!(full.0.contains("BadCutter { cutter: 1 }"), "{}", full.0);
        assert!(full.0.contains("BadCutter { cutter: 3 }"), "{}", full.0);
        assert_eq!(shared, full);
    }

    /// A wall whose joined outline fails is drawn without joins, never left out.
    #[test]
    fn a_wall_whose_joint_fails_is_still_drawn() {
        let host = wall(0.0, 10.0);
        let stub = Strip {
            a: v2(5.0, 0.0),
            b: v2(5.0, 0.1),
            ..wall(0.0, 1.0)
        };
        let free = ddc_geom::wall_edit::EndPrefs {
            kind: ddc_geom::wall_edit::JoinKind::Butt,
            allowed: false,
        };
        let prefs: Vec<JoinPrefs> = vec![[None, None], [None, Some(free)]];
        let ops = vec![vec![]; 2];
        let c = WallCuts::default().get(&[host, stub], &prefs, &ops, vec![], 3.0, Tol::default());
        assert!(c.fps[1].iter().any(|l| !l.is_empty()), "{:?}", c.fps[1]);
    }

    /// A gable wall with a window, cut and brought to its drawn form: once by the store, once anew.
    fn shaped_both(c: &WallCuts, height: f64, sill: f64, top: &[(f64, f64)], foot: &[(f64, f64)], voids: &[Body]) -> [String; 2] {
        let tol = Tol::default();
        let s = Strip { height, ..wall(0.0, 6.0) };
        let ops = vec![vec![Opening { along: 2.0, width: 0.9, sill, height: 1.2 }]];
        let off = WallCuts { on: false, ..Default::default() };
        [c, &off].map(|c| {
            let w = c.get(std::slice::from_ref(&s), &[[None, None]], &ops, vec![], height, tol);
            let b = (*w.walls[0][0][0]).as_ref().expect("the piece is cut");
            let some = |l: &'_ [(f64, f64)]| !l.is_empty();
            let voids = &c.voids(voids.to_vec());
            let how = Shape {
                a: s.a,
                dir: s.dir(),
                base: s.base,
                height,
                arc: None,
                top: some(top).then_some(top),
                foot: some(foot).then_some(foot),
                voids,
            };
            let m = c.shaped(0, &b.mesh, &how, tol);
            format!("{} {:?}", m.gone, m.mesh)
        })
    }

    fn block(x0: f64, x1: f64, h: f64) -> Body {
        let ring = vec![v2(x0, -1.0), v2(x1, -1.0), v2(x1, 1.0), v2(x0, 1.0)];
        let p = Profile::new(ring, vec![], Tol::default()).expect("a rectangle");
        let m = ddc_geom::Solid::extrude(&p, h, Tol::default()).triangulate().expect("a box");
        Body::from_mesh(&m, 1)
    }

    /// Every input is changed on its own beside all the others: a key that left one out would give
    /// the body of another input. (`{:?}` of a float is its shortest exact form.)
    #[test]
    fn the_store_tells_every_input_apart() {
        let c = WallCuts::default();
        let tops: [&[(f64, f64)]; 4] = [&[], &[(0.0, 2.5), (3.0, 4.0), (6.0, 2.5)], &[(0.0, 2.5), (3.0, 4.1), (6.0, 2.5)], &[(0.0, 2.6), (6.0, 2.6)]];
        let feet: [&[(f64, f64)]; 3] = [&[], &[(0.0, 0.0), (6.0, 0.3)], &[(0.0, 0.3), (6.0, 0.0)]];
        let voids = [vec![], vec![block(4.0, 5.0, 2.0)], vec![block(4.0, 5.1, 2.0)], vec![block(-1.0, 7.0, 9.0), block(4.0, 5.0, 2.0)]];
        let mut seen = std::collections::HashSet::new();
        for round in 0..2 {
            for (height, sill) in [(5.0, 0.9), (5.0, 1.0), (4.5, 0.9)] {
                for top in tops {
                    for foot in feet {
                        for v in &voids {
                            let [kept, fresh] = shaped_both(&c, height, sill, top, foot, v);
                            assert_eq!(kept, fresh, "round {round}: {height} {sill} {top:?} {foot:?} {} voids", v.len());
                            seen.insert(kept);
                        }
                    }
                }
            }
            let built = c.take_built();
            assert_eq!(built.is_empty(), round == 1, "round {round}: {built:?}");
        }
        assert!(seen.len() > 60, "the inputs give different bodies: {}", seen.len());
    }

    type Case = Box<dyn Fn(&WallCuts) -> String>;

    /// Each case differs from the first in one input: all bodies differ, the store gives each its
    /// own, and a second round builds nothing.
    fn apart(what: &str, cases: Vec<Case>) {
        let (c, mut off) = (WallCuts::default(), WallCuts::default());
        off.on = false;
        for round in 0..2 {
            let mut seen = std::collections::HashMap::new();
            for (i, case) in cases.iter().enumerate() {
                let kept = case(&c);
                assert_eq!(kept, case(&off), "{what}: case {i}, round {round}");
                assert_eq!(seen.insert(kept, i), None, "{what}: case {i} has a body of its own");
            }
            assert_eq!(c.take_built().is_empty(), round == 1, "{what}: round {round}");
        }
    }

    #[test]
    fn a_cut_piece_is_told_apart_by_every_input() {
        let ring = |x: f64| vec![v2(0.0, -0.1), v2(x, -0.1), v2(x, 0.1), v2(0.0, 0.1)];
        let hole = |x: f64| vec![v2(x, -0.05), v2(x + 0.5, -0.05), v2(x + 0.5, 0.05), v2(x, 0.05)];
        let part = |x: f64, z0, z1| Cutter { ring: vec![v2(-1.0, -1.0), v2(x, -1.0), v2(x, 1.0), v2(-1.0, 1.0)], holes: vec![], z0, z1 };
        let holed = |x| Cutter { holes: vec![hole(x)], ..part(2.0, 1.0, 1.2) };
        let inputs: Vec<(Vec<V2>, f64, f64, Vec<Cutter>)> = vec![
            (ring(4.0), 0.0, 3.0, vec![part(2.0, 1.0, 1.2)]),
            (ring(4.1), 0.0, 3.0, vec![part(2.0, 1.0, 1.2)]),
            (ring(4.0), 0.1, 3.0, vec![part(2.0, 1.0, 1.2)]),
            (ring(4.0), 0.0, 3.1, vec![part(2.0, 1.0, 1.2)]),
            (ring(4.0), 0.0, 3.0, vec![]),
            (ring(4.0), 0.0, 3.0, vec![part(2.1, 1.0, 1.2)]),
            (ring(4.0), 0.0, 3.0, vec![part(2.0, 0.9, 1.2)]),
            (ring(4.0), 0.0, 3.0, vec![part(2.0, 1.0, 1.3)]),
            (ring(4.0), 0.0, 3.0, vec![part(2.0, 1.0, 1.2), part(3.0, 2.0, 2.2)]),
            (ring(4.0), 0.0, 3.0, vec![holed(0.5)]),
            (ring(4.0), 0.0, 3.0, vec![holed(0.6)]),
        ];
        let case = |(ring, zb, zt, cs): &(Vec<V2>, f64, f64, Vec<Cutter>), c: &WallCuts| {
            format!("{:?}", c.piece(Some(0), ring, (*zb, *zt), &cs.iter().collect::<Vec<_>>(), Tol::default()))
        };
        apart("cut piece", inputs.into_iter().map(|i| Box::new(move |c: &WallCuts| case(&i, c)) as Case).collect());
    }

    #[test]
    fn arc_and_leaning_walls_are_told_apart_by_every_input() {
        let tol = Tol::default();
        let s = wall(0.0, 6.0);
        let raised = Strip { base: 0.2, ..s.clone() };
        let high = Strip { height: 3.2, ..s.clone() };
        let win = |along, sill| vec![Opening { along, width: 0.9, sill, height: 1.2 }];
        let rings = |s: &Strip, b: f64| ddc_geom::arc::arc_walls_with(std::slice::from_ref(s), &[b], &[[None, None]], tol).expect("one arc wall").rings.remove(0);
        let outline = |s: &Strip| layer_footprints(s, &plain_pieces(s), 0, tol).expect("one wall");
        // its top as a neighbour would leave it: one end drawn in
        let drawn_in = |s: &Strip, by: f64| Strip { b: v2(s.b.x - by, s.b.y), ..s.clone() };

        let arc = |s: &Strip, b: f64, r: &Strip, ops: Vec<Opening>| -> Case {
            let (s, r) = (s.clone(), rings(r, b));
            Box::new(move |c| format!("{:?}", c.arc(0, &s, b, &r, &ops, tol)))
        };
        apart("arc wall", vec![
            arc(&s, 0.2, &s, win(2.0, 0.9)),
            arc(&s, 0.25, &s, win(2.0, 0.9)),
            arc(&raised, 0.2, &s, win(2.0, 0.9)),
            arc(&high, 0.2, &s, win(2.0, 0.9)),
            arc(&s, 0.2, &Strip { offset0: -0.12, ..s.clone() }, win(2.0, 0.9)),
            arc(&s, 0.2, &s, win(2.1, 0.9)),
            arc(&s, 0.2, &s, win(2.0, 1.0)),
            arc(&s, 0.2, &s, vec![]),
        ]);

        let l = Lean { angle: 0.1, top_scale: 0.8 };
        let straight = |s: &Strip, l: Lean, foot: &Strip, top: Option<f64>, ops: Vec<Opening>| -> Case {
            let (s, b, t) = (s.clone(), outline(foot), top.map(|by| outline(&drawn_in(foot, by))));
            Box::new(move |c| format!("{:?}", c.leaning(0, &s, 0.0, &l, Feet::Straight(&b, t.as_deref()), &ops, tol)))
        };
        let bent = |b: f64, l: Lean, top: Option<f64>| -> Case {
            let (s, r, t) = (s.clone(), rings(&s, 0.2), top.map(|by| rings(&drawn_in(&s, by), 0.2)));
            Box::new(move |c| format!("{:?}", c.leaning(0, &s, b, &l, Feet::Arc(&r, t.as_deref()), &win(2.0, 0.9), tol)))
        };
        apart("leaning wall", vec![
            straight(&s, l, &s, None, win(2.0, 0.9)),
            straight(&raised, l, &s, None, win(2.0, 0.9)),
            straight(&high, l, &s, None, win(2.0, 0.9)),
            straight(&s, Lean { angle: 0.12, ..l }, &s, None, win(2.0, 0.9)),
            straight(&s, Lean { top_scale: 0.7, ..l }, &s, None, win(2.0, 0.9)),
            straight(&s, l, &drawn_in(&s, 0.3), None, win(2.0, 0.9)),
            straight(&s, l, &s, Some(0.1), win(2.0, 0.9)),
            straight(&s, l, &s, Some(0.2), win(2.0, 0.9)),
            straight(&s, l, &s, None, win(2.1, 0.9)),
            straight(&s, l, &s, None, vec![]),
            bent(0.2, l, None),
            bent(0.22, l, None),
            bent(0.2, Lean { angle: 0.12, ..l }, None),
            bent(0.2, l, Some(0.1)),
            bent(0.2, l, Some(0.2)),
        ]);
    }

    /// A void of any size costs a piece one word of key.
    #[test]
    fn a_large_void_is_kept_once() {
        let c = WallCuts::default();
        let many: Vec<Body> = (0..200).map(|i| block(4.0 + 0.001 * f64::from(i), 5.0, 2.0)).collect();
        let one = c.voids(many.clone());
        let before = c.sizes().iter().sum::<usize>();
        assert_eq!(c.voids(many.clone()).id, one.id, "the same list");
        assert_ne!(c.voids(many[1..].to_vec()).id, one.id, "another list");
        let after_other = c.sizes().iter().sum::<usize>();
        assert!(after_other > before && one.id != 0);
        let s = wall(0.0, 6.0);
        let how = Shape { a: s.a, dir: s.dir(), base: 0.0, height: 3.0, arc: None, top: None, foot: None, voids: &one };
        let m = block(0.0, 6.0, 3.0).to_mesh();
        let shaped = c.shaped(0, &m, &how, Tol::default());
        let key_and_body = 7 * m.positions.len().max(1) + 7 * m.triangles.len() + 2 * mesh_words(&shaped.mesh) + 64;
        assert!(c.sizes().iter().sum::<usize>() - after_other <= key_and_body, "{} words for a piece", c.sizes().iter().sum::<usize>() - after_other);
    }

    /// A body built under a stop may be partial: it is given back, never kept.
    #[test]
    fn stopped_work_is_not_kept() {
        let c = WallCuts::default();
        let top = [(0.0, 2.5), (3.0, 4.0), (6.0, 2.5)];
        let voids = [block(4.0, 5.0, 2.0)];
        let stop = ddc_geom::cancel::Token::new();
        stop.cancel();
        ddc_geom::cancel::scope(&stop, || shaped_both(&c, 5.0, 0.9, &top, &[], &voids));
        assert!(stop.heard(), "the cut by a void looks at the stop");
        let [kept, fresh] = shaped_both(&c, 5.0, 0.9, &top, &[], &voids);
        assert_eq!(kept, fresh);
    }

    /// However many inputs come, a store holds two generations; what is in use stays.
    #[test]
    fn the_store_is_bounded_and_keeps_what_is_in_use() {
        let mut m = Memo::new(10_000);
        for k in 0..5_000 {
            m.put(vec![k; 50], k, 100);
            assert_eq!(m.get(&[0; 50]), Some(0), "in use at {k}");
            assert!(m.words <= 10_000 && m.new.len() + m.old.len() <= 2 * 10_000 / 150, "at {k}");
        }
        assert_eq!(m.get(&[1; 50]), None, "out of use");
    }

    /// A value larger than a generation is known again and pushes nothing out.
    #[test]
    fn a_large_value_leaves_the_others_known() {
        // three small values fill a generation: a turn of the generations by the large one loses some
        let mut m = Memo::new(1_000);
        let keys: [Vec<u64>; 4] = [vec![1; 300], vec![2; 1_500], vec![3; 300], vec![4; 300]];
        for pass in 0..4 {
            for (i, k) in keys.iter().enumerate() {
                let known = m.get(k);
                assert_eq!(known, (pass > 0).then_some(i), "pass {pass}, value {i}");
                if known.is_none() {
                    m.put(k.clone(), i, 10);
                }
            }
        }
        for k in 5..50 {
            m.put(vec![k; 1_500], 0, 10);
            assert!(m.large.as_ref().is_some_and(|l| l.2 <= 2_000), "bounded");
        }
        m.put(vec![9; 2_500], 0, 10);
        assert_eq!(m.get(&[9; 2_500]), None, "over the limit of large values");
        assert_eq!(m.get(&[49; 1_500]), Some(0), "and the others stay");
        assert_eq!(m.get(&keys[0]), Some(0));
    }
}
