// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Compressed chunk vertices, 8 bytes: position, 16 bits per axis from the offset of its body,
//! and a 16-bit number of its normal. What repeats (element, tag, offset, distinct normals) is in a
//! small table per index run, read by the vertex shader. Every position is a point of the chunk grid
//! of 21 bits per axis; a body wider than 16 bits keeps the high bits in the table too (at most
//! 15 bits a vertex), never a coarser grid: rounding would open joints and make thin layers flicker.
//! Vertices are shared: u16 indices in runs of up to 65,536 vertices
//! (glass: u32, its order is re-sorted). The face normal is taken from the provoking vertex.

#[cfg(feature = "gpu")]
use crate::chunks::Refused;
use crate::scene::{Aabb, Vertex};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::collections::HashMap;

pub const QBITS: u32 = 21;
pub const QMAX: u32 = (1 << QBITS) - 1;
/// Vertices in a run with u16 indices.
const SEG_VERTS: usize = 1 << 16;
const NONE: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct GpuVertex {
    /// Position from the body's offset in the table, in its multiplier; in a body too large for
    /// that, the low 16 bits of that distance (the high bits are in the table).
    pub q: [u16; 3],
    /// Number of the normal in the table of the run.
    pub n: u16,
}

/// A vertex with everything the table says about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vert {
    /// Position on the chunk grid.
    pub q: [u32; 3],
    /// Octahedral normal (snorm16x2).
    pub n: [i16; 2],
    pub element: u32,
    pub tag: u32,
}

/// How the positions of a body are stored: every one decodes to its own point of the chunk grid,
/// so a corner two bodies share stays one point. `q = off + v * mult`; `mult == 0`: the body is too
/// wide for 16 bits, `q = off + (v | high << 16)` and the table holds `high`, packed to the bits the
/// body needs (`bits` per axis, at most 5, and none for an axis narrower than 16 bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    off: [u32; 3],
    mult: u32,
    bits: [u32; 3],
}

/// The table record word of a wide body: this flag and its bits per axis.
const WIDE: u32 = 1 << 31;

impl Frame {
    fn wide(lo: [u32; 3], hi: [u32; 3]) -> Self {
        let bits = [0, 1, 2].map(|k| u32::BITS - ((hi[k] - lo[k]) >> 16).leading_zeros());
        Self { off: lo, mult: 0, bits }
    }

    fn code(&self) -> u32 {
        if self.mult == 0 {
            WIDE | self.bits[0] | self.bits[1] << 4 | self.bits[2] << 8
        } else {
            self.mult
        }
    }
}

/// Values of up to 32 bits, one after another.
#[derive(Default)]
struct Bits {
    words: Vec<u32>,
    len: u32,
}

impl Bits {
    fn push(&mut self, v: u32, n: u32) {
        if n == 0 {
            return;
        }
        let (at, s) = ((self.len / 32) as usize, self.len % 32);
        self.words.resize((self.len + n).div_ceil(32) as usize, 0);
        self.words[at] |= v << s;
        if s + n > 32 {
            self.words[at + 1] |= v >> (32 - s);
        }
        self.len += n;
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Vertices per entry of the table's block index.
const BLOCK: usize = 64;
/// Tables share pages of this many texels a row (512 B) and rows (256 KB): a texture of its own
/// for a few hundred bytes would cost a whole allocation of the device.
const PAGE_WIDTH: usize = 32;
const PAGE_ROWS: usize = 512;
/// Texels a table of a shared page starts on and is rounded up to: small streams share a row.
const UNIT: usize = 6;
const PAGE_UNITS: usize = PAGE_WIDTH * PAGE_ROWS / UNIT;

/// Units a table of `words` takes in a shared page.
fn table_units(words: usize) -> usize {
    words.div_ceil(4 * UNIT).max(1)
}

/// Width and rows of the texture of its own for a table no shared page holds.
fn own_size(words: usize) -> (u32, u32) {
    let t = words.div_ceil(4);
    let w = t.div_ceil(2048).next_multiple_of(PAGE_WIDTH);
    (w as u32, t.div_ceil(w) as u32)
}

/// Bytes a table takes on the device.
fn table_bytes(words: usize) -> u64 {
    if table_units(words) <= PAGE_UNITS {
        (table_units(words) * UNIT * 16) as u64
    } else {
        let (w, h) = own_size(words);
        u64::from(w) * u64::from(h) * 16
    }
}

pub const GPU_VERTEX_BYTES: u64 = std::mem::size_of::<GpuVertex>() as u64;

/// Decoding of a compressed position: `o + q * s`, the step is equal on all axes (normals are not distorted).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deq {
    pub o: Vec3,
    pub s: f32,
}

impl Deq {
    /// Integer coordinates as is (unit proxy box).
    pub const UNIT: Deq = Deq {
        o: Vec3::ZERO,
        s: 1.0,
    };

    pub fn of(b: &Aabb) -> Deq {
        if b.is_empty() {
            return Deq::UNIT;
        }
        let e = (b.max - b.min).max_element();
        let ok = e > 0.0 && e.is_finite() && b.min.is_finite();
        Deq {
            o: if ok { b.min } else { Vec3::ZERO },
            s: if ok { e / QMAX as f32 } else { 1.0 },
        }
    }

    /// Largest position error inside the box: half a step.
    pub fn max_error(&self) -> f32 {
        self.s * 0.5
    }

    pub fn quant(&self, p: Vec3) -> [u32; 3] {
        let q = ((p - self.o) / self.s)
            .round()
            .clamp(Vec3::ZERO, Vec3::splat(QMAX as f32));
        [q.x as u32, q.y as u32, q.z as u32]
    }

    /// Same as the vertex shader: `o + q * s`.
    pub fn pos(&self, q: [u32; 3]) -> Vec3 {
        self.o + Vec3::new(q[0] as f32, q[1] as f32, q[2] as f32) * self.s
    }

    /// Placement row that itself decodes the compressed position: axes × step, translation — to the
    /// chunk origin; the w of the first columns (element id) is unchanged.
    pub fn row(&self, r: &[f32; 16]) -> [f32; 16] {
        let c = |k: usize| Vec3::new(r[k * 4], r[k * 4 + 1], r[k * 4 + 2]);
        let t = c(3) + c(0) * self.o.x + c(1) * self.o.y + c(2) * self.o.z;
        let mut out = *r;
        for k in 0..3 {
            for j in 0..3 {
                out[k * 4 + j] = r[k * 4 + j] * self.s;
            }
        }
        out[12] = t.x;
        out[13] = t.y;
        out[14] = t.z;
        out
    }
}

fn sgn(x: f32) -> f32 {
    if x >= 0.0 {
        1.0
    } else {
        -1.0
    }
}

/// Octahedral normal; a zero normal is treated as +Z.
pub fn oct(n: Vec3) -> [i16; 2] {
    let l1 = n.x.abs() + n.y.abs() + n.z.abs();
    if !(l1 > 0.0) || !l1.is_finite() {
        return [0, 0];
    }
    let p = n / l1;
    let (x, y) = if p.z >= 0.0 {
        (p.x, p.y)
    } else {
        ((1.0 - p.y.abs()) * sgn(p.x), (1.0 - p.x.abs()) * sgn(p.y))
    };
    let e = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
    [e(x), e(y)]
}

/// Same as the vertex shader (snorm16: c / 32767, clamped to at least -1).
pub fn unoct(v: [i16; 2]) -> Vec3 {
    let d = |c: i16| (f32::from(c) / 32767.0).max(-1.0);
    let (x, y) = (d(v[0]), d(v[1]));
    let mut n = Vec3::new(x, y, 1.0 - x.abs() - y.abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Idx {
    U16(Vec<u16>),
    U32(Vec<u32>),
}

/// Run: vertices from `base`, indices `[first, first + count)` relative to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub base: u32,
    pub first: u32,
    pub count: u32,
}

#[derive(Clone, Debug)]
pub struct Stream {
    pub v: Vec<GpuVertex>,
    pub idx: Idx,
    pub segs: Vec<Seg>,
    /// Table of each run, as the vertex shader reads it: header (record texel, normal texel,
    /// records), block index, records of 8 words (first vertex, element, tag, multiplier, offset, high-bit base), normals,
    /// high bits of the vertices of wide bodies.
    pub tables: Vec<Vec<u32>>,
    /// The provoking vertex of a triangle is the last (GL), otherwise the first.
    pub last: bool,
    /// Lines only: positions in `idx` of the few edges a body too small for all of them keeps
    /// (empty: it draws them all).
    pub short: Vec<u32>,
}

/// Edges a small placement keeps ([`Stream::with_short`]).
pub const SHORT_EDGES: usize = 4;

/// [`SHORT_EDGES`] of the segments `l` (two vertices each), numbered in pairs: the longest, then
/// each time the one that is long and farthest from those taken, so they do not gather on one side.
pub fn short_edges(l: &[Vertex]) -> Vec<usize> {
    let n = l.len() / 2;
    if n <= SHORT_EDGES {
        return vec![];
    }
    let ends = |k: usize| (Vec3::from(l[2 * k].pos), Vec3::from(l[2 * k + 1].pos));
    let len = |k: usize| ends(k).0.distance(ends(k).1);
    let mid = |k: usize| (ends(k).0 + ends(k).1) * 0.5;
    let mut far = vec![f32::INFINITY; n];
    let mut taken: Vec<usize> = vec![];
    while taken.len() < SHORT_EDGES {
        let score = |k: usize| if taken.is_empty() { len(k) } else { len(k) * far[k] };
        // the first of equals, so the choice does not depend on the order of the comparison
        let best = (0..n).filter(|k| !taken.contains(k)).fold(None, |b: Option<usize>, k| match b {
            Some(b) if score(b) >= score(k) => Some(b),
            _ => Some(k),
        });
        let Some(best) = best else { break };
        taken.push(best);
        let at = mid(best);
        for (k, d) in far.iter_mut().enumerate() {
            *d = d.min(mid(k).distance(at));
        }
    }
    taken.sort_unstable();
    taken
}

impl Stream {
    /// Notes the edges of `l` (the list this stream was packed from) a small placement keeps.
    pub fn with_short(mut self, l: &[Vertex]) -> Self {
        self.short = short_edges(l).into_iter().flat_map(|k| [2 * k as u32, 2 * k as u32 + 1]).collect();
        self
    }

    pub fn count(&self) -> u32 {
        match &self.idx {
            Idx::U16(i) => i.len() as u32,
            Idx::U32(i) => i.len() as u32,
        }
    }
    pub fn bytes(&self) -> u64 {
        let idx = match &self.idx {
            Idx::U16(i) => i.len() as u64 * 2,
            Idx::U32(i) => i.len() as u64 * 4,
        };
        let tables: u64 = self.tables.iter().map(|t| table_bytes(t.len())).sum();
        self.v.len() as u64 * GPU_VERTEX_BYTES + idx + tables + self.short.len() as u64 * 2
    }
    /// Vertex `id` of the stream, decoded as the shader does it.
    pub fn at(&self, id: u32) -> Vert {
        let k = self
            .segs
            .iter()
            .enumerate()
            .filter(|(_, s)| s.base <= id)
            .max_by_key(|(_, s)| s.base)
            .map_or(0, |(k, _)| k);
        let (t, local) = (&self.tables[k], id - self.segs[k].base);
        let (recs, norms, n) = (t[0] as usize * 4, t[1] as usize * 4, t[2] as usize);
        let mut r = t[4 + local as usize / BLOCK] as usize;
        while r + 1 < n && t[recs + (r + 1) * 8] <= local {
            r += 1;
        }
        let rec = &t[recs + r * 8..recs + r * 8 + 8];
        let v = self.v[id as usize];
        let o = t[norms + v.n as usize];
        Vert {
            q: if rec[3] & WIDE != 0 {
                let n = [0, 4, 8].map(|s| (rec[3] >> s) & 15);
                let bit = rec[7].wrapping_add(local.wrapping_mul(n[0] + n[1] + n[2]));
                let (w, s) = ((bit / 32) as usize, bit % 32);
                let high = (t[w] >> s) | ((t[w + 1] << (31 - s)) << 1);
                [0, 1, 2].map(|a| {
                    let h = (high >> n[..a].iter().sum::<u32>()) & ((1 << n[a]) - 1);
                    rec[4 + a] + (u32::from(v.q[a]) | h << 16)
                })
            } else {
                [0, 1, 2].map(|a| rec[4 + a] + u32::from(v.q[a]) * rec[3])
            },
            n: [o as u16 as i16, (o >> 16) as u16 as i16],
            element: rec[1],
            tag: rec[2],
        }
    }
    /// Vertex number of the `k`-th index in the whole stream.
    pub fn vertex_of(&self, k: u32) -> u32 {
        let s = self
            .segs
            .iter()
            .find(|s| k >= s.first && k < s.first + s.count)
            .copied()
            .unwrap_or(Seg {
                base: 0,
                first: 0,
                count: 0,
            });
        let local = match &self.idx {
            Idx::U16(i) => u32::from(i[k as usize]),
            Idx::U32(i) => i[k as usize],
        };
        s.base + local
    }
}

/// Welding of stream vertices: identical ones (compressed position, element, tag) become one vertex;
/// a vertex has a single normal, a triangle keeps its normal in the provoking vertex.
struct Welder {
    deq: Deq,
    wide: bool,
    last: bool,
    v: Vec<Vert>,
    /// Storage of every body, from its input vertices.
    frames: HashMap<u32, Frame>,
    /// Normal is taken (provoking vertex of at least one triangle or a line end).
    taken: Vec<bool>,
    next: Vec<u32>,
    map: HashMap<([u32; 3], u32, u32), u32>,
    idx: Vec<u32>,
    segs: Vec<Seg>,
    base: usize,
    first: usize,
}

type Key = ([u32; 3], u32, u32);

impl Welder {
    fn new<'a>(deq: Deq, wide: bool, last: bool, input: impl Iterator<Item = &'a Vertex> + Clone) -> Self {
        let mut boxes: HashMap<u32, ([u32; 3], [u32; 3])> = HashMap::new();
        for x in input.clone() {
            let q = deq.quant(Vec3::from(x.pos));
            let b = boxes.entry(x.element).or_insert((q, q));
            for k in 0..3 {
                b.0[k] = b.0[k].min(q[k]);
                b.1[k] = b.1[k].max(q[k]);
            }
        }
        let fits = |lo: [u32; 3], hi: [u32; 3], m: u32| (0..3).all(|k| (hi[k] - lo[k]) / m <= u32::from(u16::MAX));
        // a wide body whose points share a step (the faces of a cube) still fits its 16 bits
        let mut steps: HashMap<u32, u32> = boxes.iter().filter(|(_, (lo, hi))| !fits(*lo, *hi, 1)).map(|(&e, _)| (e, 0)).collect();
        if !steps.is_empty() {
            for x in input {
                if let Some(g) = steps.get_mut(&x.element) {
                    let (q, lo) = (deq.quant(Vec3::from(x.pos)), boxes[&x.element].0);
                    *g = (0..3).fold(*g, |g, k| gcd(q[k] - lo[k], g));
                }
            }
        }
        let frame = |(e, (lo, hi)): (u32, ([u32; 3], [u32; 3]))| {
            let mult = steps.get(&e).copied().unwrap_or(1);
            let frame = if fits(lo, hi, mult) { Frame { off: lo, mult, bits: [0; 3] } } else { Frame::wide(lo, hi) };
            (e, frame)
        };
        Self {
            frames: boxes.into_iter().map(frame).collect(),
            deq,
            wide,
            last,
            v: vec![],
            taken: vec![],
            next: vec![],
            map: HashMap::new(),
            idx: vec![],
            segs: vec![],
            base: 0,
            first: 0,
        }
    }

    fn room(&mut self, k: usize) {
        if !self.wide && self.v.len() - self.base + k > SEG_VERTS {
            self.cut();
            self.base = self.v.len();
            self.map.clear();
        }
    }

    fn cut(&mut self) {
        if self.idx.len() > self.first {
            self.segs.push(Seg {
                base: self.base as u32,
                first: self.first as u32,
                count: (self.idx.len() - self.first) as u32,
            });
        }
        self.first = self.idx.len();
    }

    fn key(&self, x: &Vertex) -> Key {
        (self.deq.quant(Vec3::from(x.pos)), x.element, x.tag)
    }

    fn add(&mut self, k: Key, n: Option<[i16; 2]>) -> u32 {
        let id = self.v.len() as u32;
        self.v.push(Vert {
            q: k.0,
            n: n.unwrap_or([0, 0]),
            element: k.1,
            tag: k.2,
        });
        self.taken.push(n.is_some());
        let head = self.map.insert(k, id).unwrap_or(NONE);
        self.next.push(head);
        id
    }

    fn find(&self, k: &Key, f: impl Fn(u32) -> bool) -> Option<u32> {
        let mut id = self.map.get(k).copied().unwrap_or(NONE);
        while id != NONE {
            if f(id) {
                return Some(id);
            }
            id = self.next[id as usize];
        }
        None
    }

    /// A vertex with this normal or a free one (the normal is assigned to it), otherwise a new one.
    fn with_normal(&mut self, k: &Key, n: [i16; 2]) -> Option<u32> {
        if let Some(id) = self.find(k, |id| {
            self.taken[id as usize] && self.v[id as usize].n == n
        }) {
            return Some(id);
        }
        let id = self.find(k, |id| !self.taken[id as usize])?;
        self.taken[id as usize] = true;
        self.v[id as usize].n = n;
        Some(id)
    }

    /// Foliage: every corner keeps its own (smooth) normal, so the leaf mass shades round.
    fn smooth_tri(&mut self, t: &[Vertex]) {
        self.room(3);
        let mut ids = [0u32; 3];
        for (k, x) in t.iter().enumerate().take(3) {
            let key = self.key(x);
            let n = oct(Vec3::from(x.normal));
            ids[k] = match self.with_normal(&key, n) {
                Some(id) => id,
                None => self.add(key, Some(n)),
            };
        }
        let base = self.base as u32;
        for k in 0..3 {
            self.idx.push(ids[k] - base);
        }
    }

    fn tri(&mut self, t: &[Vertex]) {
        if crate::scene::is_foliage(t[0].tag) || crate::scene::is_smooth(t[0].tag) {
            return self.smooth_tri(t);
        }
        self.room(3);
        let n = oct(Vec3::from(t[0].normal));
        let keys = [self.key(&t[0]), self.key(&t[1]), self.key(&t[2])];
        let lead = (0..3).find_map(|k| {
            let id = self.find(&keys[k], |id| {
                self.taken[id as usize] && self.v[id as usize].n == n
            })?;
            Some((k, id))
        });
        let lead =
            lead.or_else(|| (0..3).find_map(|k| self.with_normal(&keys[k], n).map(|id| (k, id))));
        let (k0, id0) = lead.unwrap_or_else(|| (0, self.add(keys[0], Some(n))));
        let mut ids = [id0; 3];
        for k in 0..3 {
            if k != k0 {
                ids[k] = match self.map.get(&keys[k]) {
                    Some(&id) => id,
                    None => self.add(keys[k], None),
                };
            }
        }
        let order = if self.last {
            [k0 + 1, k0 + 2, k0]
        } else {
            [k0, k0 + 1, k0 + 2]
        };
        let base = self.base as u32;
        for k in order {
            self.idx.push(ids[k % 3] - base);
        }
    }

    fn line(&mut self, l: &[Vertex]) {
        self.room(2);
        let base = self.base as u32;
        for x in &l[..2] {
            let k = self.key(x);
            let n = oct(Vec3::from(x.normal));
            let id = match self.with_normal(&k, n) {
                Some(id) => id,
                None => self.add(k, Some(n)),
            };
            self.idx.push(id - base);
        }
    }

    /// Encodes the welded vertices: each run is ordered by (element, tag), so its table holds one
    /// record per pair; indices follow, the order of triangles and corners does not change.
    fn finish(mut self) -> Stream {
        self.cut();
        let mut out = vec![GpuVertex::zeroed(); self.v.len()];
        let mut tables = Vec::with_capacity(self.segs.len());
        for i in 0..self.segs.len() {
            let s = self.segs[i];
            let base = s.base as usize;
            let end = self.segs.get(i + 1).map_or(self.v.len(), |n| n.base as usize);
            let verts = &self.v[base..end];
            let mut order: Vec<u32> = (0..verts.len() as u32).collect();
            order.sort_by_key(|&k| (verts[k as usize].element, verts[k as usize].tag));
            let mut place = vec![0u32; verts.len()];
            for (new, &old) in order.iter().enumerate() {
                place[old as usize] = new as u32;
            }
            for x in &mut self.idx[s.first as usize..(s.first + s.count) as usize] {
                *x = place[*x as usize];
            }
            // exact normals; only a glass run with more than 65,536 distinct ones rounds them to 8+8 bits
            let distinct: std::collections::HashSet<[i16; 2]> = verts.iter().map(|v| v.n).collect();
            let coarse = distinct.len() > 1 << 16;
            let round = |c: i16| ((i32::from(c) + 128).div_euclid(256) * 256).min(32512) as i16;
            let mut palette: HashMap<[i16; 2], u16> = HashMap::new();
            let mut normals: Vec<u32> = vec![];
            let mut records: Vec<u32> = vec![];
            let mut firsts: Vec<u32> = vec![];
            // high bits of the vertices of wide bodies, and the records that point into them
            let mut high = Bits::default();
            let mut wide_records: Vec<(usize, u32)> = vec![];
            let mut prev = None;
            for (new, &old) in order.iter().enumerate() {
                let v = verts[old as usize];
                let f = self.frames[&v.element];
                if prev != Some((v.element, v.tag)) {
                    prev = Some((v.element, v.tag));
                    firsts.push(new as u32);
                    if f.mult == 0 {
                        let width: u32 = f.bits.iter().sum();
                        wide_records.push((records.len() + 7, high.len.wrapping_sub((new as u32).wrapping_mul(width))));
                    }
                    records.extend([new as u32, v.element, v.tag, f.code(), f.off[0], f.off[1], f.off[2], 0]);
                }
                let n = if coarse { v.n.map(round) } else { v.n };
                let ni = *palette.entry(n).or_insert_with(|| {
                    normals.push(u32::from(n[0] as u16) | u32::from(n[1] as u16) << 16);
                    (normals.len() - 1) as u16
                });
                let rel = [0, 1, 2].map(|a| (v.q[a] - f.off[a]) / f.mult.max(1));
                if f.mult == 0 {
                    let h = (0..3).fold((0, 0), |(h, at), a| (h | (rel[a] >> 16) << at, at + f.bits[a])).0;
                    high.push(h, f.bits.iter().sum());
                }
                out[base + new] = GpuVertex {
                    q: rel.map(|r| r as u16),
                    n: ni,
                };
            }
            let blocks = verts.len().div_ceil(BLOCK);
            let recs_at = 1 + blocks.div_ceil(4);
            let norms_at = recs_at + firsts.len() * 2;
            let mut t = Vec::with_capacity((norms_at + normals.len().div_ceil(4)) * 4);
            t.extend([recs_at as u32, norms_at as u32, firsts.len() as u32, 0]);
            let mut r = 0;
            for b in 0..blocks {
                while r + 1 < firsts.len() && firsts[r + 1] as usize <= b * BLOCK {
                    r += 1;
                }
                t.push(r as u32);
            }
            t.resize(recs_at * 4, 0);
            // bits counted from the start of the table
            let high_at = (norms_at * 4 + normals.len()) as u32;
            for (at, from) in wide_records {
                records[at] = (high_at * 32).wrapping_add(from);
            }
            t.extend(records);
            t.extend(normals);
            if !high.words.is_empty() {
                // the shader always reads two words
                t.extend(high.words);
                t.push(0);
            }
            t.resize(t.len().div_ceil(4) * 4, 0);
            tables.push(t);
        }
        let idx = if self.wide {
            Idx::U32(self.idx)
        } else {
            Idx::U16(self.idx.into_iter().map(|i| i as u16).collect())
        };
        Stream {
            v: out,
            idx,
            segs: self.segs,
            tables,
            last: self.last,
            short: vec![],
        }
    }
}

/// Bounds of flat vertices.
pub fn bounds(v: &[Vertex]) -> Aabb {
    let mut b = Aabb::EMPTY;
    v.iter().for_each(|x| b.grow(Vec3::from(x.pos)));
    b
}

/// Triangles of flat vertices (three each, face normal in every one); `wide` — u32 indices in a
/// single run (glass), `last` — the provoking vertex is the last.
pub fn pack_tris(v: &[Vertex], deq: Deq, wide: bool, last: bool) -> Stream {
    let mut w = Welder::new(deq, wide, last, v.iter());
    v.chunks_exact(3).for_each(|t| w.tri(t));
    w.finish()
}

/// Line segments (two vertices each).
pub fn pack_lines(l: &[Vertex], deq: Deq) -> Stream {
    pack_edges(l, deq, &[])
}

/// Edges of the triangles `of`, stored the same way as their faces.
pub fn pack_edges(l: &[Vertex], deq: Deq, of: &[Vertex]) -> Stream {
    let mut w = Welder::new(deq, false, false, of.iter().chain(l));
    l.chunks_exact(2).for_each(|s| w.line(s));
    w.finish()
}

#[cfg(feature = "gpu")]
/// Bytes between two dynamic offsets (every device allows 256).
const SLOT: u64 = 256;

#[cfg(feature = "gpu")]
/// Layout of bind group 3 of every mesh pipeline: a page of tables and the first texel of one.
pub(crate) fn table_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("ddc-vertex-table"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(16),
                },
                count: None,
            },
        ],
    })
}

#[cfg(feature = "gpu")]
/// First texels, one per slot: the offset of a draw picks the unit its table starts at.
pub(crate) fn table_starts(device: &wgpu::Device) -> wgpu::Buffer {
    let b = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ddc-vertex-table-starts"),
        size: PAGE_UNITS as u64 * SLOT,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: true,
    });
    {
        let mut m = b.slice(..).get_mapped_range_mut();
        for (k, slot) in m.chunks_exact_mut(SLOT as usize).enumerate() {
            slot[..4].copy_from_slice(&((k * UNIT) as u32).to_le_bytes());
        }
    }
    b.unmap();
    b
}

#[cfg(feature = "gpu")]
pub(crate) struct Page {
    texture: wgpu::Texture,
    pub(crate) group: wgpu::BindGroup,
    /// Free runs of units, (first, count), in order.
    free: std::sync::Mutex<Vec<(u32, u32)>>,
}

#[cfg(feature = "gpu")]
impl Page {
    pub(crate) fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        starts: &wgpu::Buffer,
        (width, height): (u32, u32),
        units: u32,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ddc-vertex-table"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ddc-vertex-table"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: starts,
                        offset: 0,
                        size: wgpu::BufferSize::new(16),
                    }),
                },
            ],
        });
        Self { texture, group, free: std::sync::Mutex::new(vec![(0, units)]) }
    }

    fn take(&self, n: u32) -> Option<u32> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        let k = free.iter().position(|&(_, len)| len >= n)?;
        let (first, len) = free[k];
        if len == n {
            free.remove(k);
        } else {
            free[k] = (first + n, len - n);
        }
        Some(first)
    }

    fn give(&self, first: u32, n: u32) {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        let k = free.partition_point(|&(f, _)| f < first);
        free.insert(k, (first, n));
        if k + 1 < free.len() && free[k].0 + free[k].1 == free[k + 1].0 {
            free[k].1 += free[k + 1].1;
            free.remove(k + 1);
        }
        if k > 0 && free[k - 1].0 + free[k - 1].1 == free[k].0 {
            free[k - 1].1 += free[k].1;
            free.remove(k);
        }
    }
}

#[cfg(feature = "gpu")]
/// Units given up: page, first, count.
type Freed = std::sync::Arc<std::sync::Mutex<Vec<(std::sync::Arc<Page>, u32, u32)>>>;

#[cfg(feature = "gpu")]
/// The units of one table; given back when the stream goes.
struct Slot {
    page: std::sync::Arc<Page>,
    first: u32,
    units: u32,
    freed: Freed,
}

#[cfg(feature = "gpu")]
impl Drop for Slot {
    fn drop(&mut self) {
        let mut f = self.freed.lock().unwrap_or_else(|e| e.into_inner());
        f.push((self.page.clone(), self.first, self.units));
    }
}

#[cfg(feature = "gpu")]
/// Flushes after which a view that no longer draws stops holding rows back.
const IDLE_VIEW: u64 = 64;

#[cfg(feature = "gpu")]
/// Pages of vertex tables. New words wait for `flush`, which writes them through the queue, so a
/// frame whose encoder is thrown away loses nothing. A queue write lands before every frame not yet
/// submitted, another view's too: rows given up are taken again only after every view that draws
/// has encoded a frame without them.
#[derive(Default)]
pub(crate) struct Tables {
    shared: Option<(wgpu::BindGroupLayout, wgpu::Buffer)>,
    pages: Vec<std::sync::Arc<Page>>,
    /// Page, first unit, words.
    pending: Vec<(std::sync::Arc<Page>, u32, Vec<u32>)>,
    freed: Freed,
    held: Vec<(u64, std::sync::Arc<Page>, u32, u32)>,
    /// View -> the number of its last flush.
    views: HashMap<u32, u64>,
    flushes: u64,
}

#[cfg(feature = "gpu")]
impl Tables {
    fn add(&mut self, device: &wgpu::Device, words: &[u32]) -> Slot {
        let (layout, starts) = self.shared.get_or_insert_with(|| (table_layout(device), table_starts(device)));
        let shared = table_units(words.len()) <= PAGE_UNITS;
        let units = if shared { table_units(words.len()) as u32 } else { 1 };
        let found = self.pages.iter().filter(|_| shared).find_map(|p| Some((p.clone(), p.take(units)?)));
        let (page, first) = found.unwrap_or_else(|| {
            let (size, all) = if shared {
                ((PAGE_WIDTH as u32, PAGE_ROWS as u32), PAGE_UNITS as u32)
            } else {
                (own_size(words.len()), 1)
            };
            let page = std::sync::Arc::new(Page::new(device, layout, starts, size, all));
            let first = page.take(units).unwrap_or(0);
            if shared {
                self.pages.push(page.clone());
            }
            (page, first)
        });
        self.pending.push((page.clone(), first, words.to_vec()));
        Slot { page, first, units, freed: self.freed.clone() }
    }

    /// Before `view` encodes the passes of a frame.
    pub(crate) fn flush(&mut self, queue: &wgpu::Queue, view: u32) {
        for (page, first, mut words) in self.pending.drain(..) {
            let width = page.texture.width() as usize;
            words.resize(words.len().next_multiple_of(4), 0);
            // the table is a run of texels: the rest of a row, whole rows, the start of a row
            let (mut at, mut rest) = (first as usize * UNIT, words.as_slice());
            while !rest.is_empty() {
                let (x, left) = (at % width, rest.len() / 4);
                let (w, h) = if x == 0 && left >= width { (width, left / width) } else { (left.min(width - x), 1) };
                let (now, later) = rest.split_at(w * h * 4);
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        origin: wgpu::Origin3d { x: x as u32, y: (at / width) as u32, z: 0 },
                        ..page.texture.as_image_copy()
                    },
                    bytemuck::cast_slice(now),
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w as u32 * 16), rows_per_image: None },
                    wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
                );
                (at, rest) = (at + w * h, later);
            }
        }
        self.flushes += 1;
        let now = self.flushes;
        let mut freed = self.freed.lock().unwrap_or_else(|e| e.into_inner());
        self.held.extend(freed.drain(..).map(|(p, first, n)| (now, p, first, n)));
        drop(freed);
        self.views.insert(view, now);
        self.views.retain(|_, last| now - *last < IDLE_VIEW);
        let views = &self.views;
        self.held.retain(|(since, p, first, n)| {
            let busy = views.values().any(|last| last < since);
            if !busy {
                p.give(*first, *n);
            }
            busy
        });
        // a page nothing lives in goes, one is kept for the next stream
        let mut spare = false;
        self.pages.retain(|p| std::sync::Arc::strong_count(p) > 1 || !std::mem::replace(&mut spare, true));
    }
}

#[cfg(feature = "gpu")]
/// Stream on the GPU.
pub(crate) struct StreamGpu {
    verts: wgpu::Buffer,
    pub index: wgpu::Buffer,
    format: wgpu::IndexFormat,
    segs: Vec<Seg>,
    tables: Vec<Slot>,
    pub count: u32,
    /// Index buffer and count of [`Stream::short`].
    short: Option<(wgpu::Buffer, u32)>,
}

#[cfg(feature = "gpu")]
impl StreamGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &str,
        s: &Stream,
        index_extra: wgpu::BufferUsages,
        tables: &mut Tables,
    ) -> Result<Self, Refused> {
        let verts = crate::chunks::try_buffer(
            device,
            label,
            bytemuck::cast_slice(&s.v),
            wgpu::BufferUsages::VERTEX,
        )?;
        let (data, format): (&[u8], _) = match &s.idx {
            Idx::U16(i) => (bytemuck::cast_slice(i), wgpu::IndexFormat::Uint16),
            Idx::U32(i) => (bytemuck::cast_slice(i), wgpu::IndexFormat::Uint32),
        };
        let index = crate::chunks::try_buffer(
            device,
            label,
            data,
            wgpu::BufferUsages::INDEX | index_extra,
        )?;
        // one segment and 16-bit indices: what every body small enough to matter has
        let short = match (&s.idx, s.segs.len()) {
            (Idx::U16(i), 1) if !s.short.is_empty() => {
                let few: Vec<u16> = s.short.iter().map(|&p| i[p as usize]).collect();
                Some((crate::chunks::try_buffer(device, label, bytemuck::cast_slice(&few), wgpu::BufferUsages::INDEX)?, few.len() as u32))
            }
            _ => None,
        };
        let mark = (tables.pending.len(), tables.pages.len());
        device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let slots = s.tables.iter().map(|t| tables.add(device, t)).collect();
        if pollster::block_on(device.pop_error_scope()).is_some() {
            // nothing of a refused stream stays: its writes and the pages opened for it
            tables.pending.truncate(mark.0);
            tables.pages.truncate(mark.1);
            return Err(Refused::OutOfMemory);
        }
        Ok(Self {
            short,
            verts,
            index,
            format,
            segs: s.segs.clone(),
            tables: slots,
            count: s.count(),
        })
    }

    /// [`StreamGpu::draw`] of the few edges of [`Stream::short`], all of them without any.
    pub(crate) fn draw_short(&self, pass: &mut wgpu::RenderPass<'_>, inst: std::ops::Range<u32>) -> u32 {
        let (Some((few, n)), Some(s), Some(table)) = (&self.short, self.segs.first(), self.tables.first()) else {
            return self.draw(pass, inst);
        };
        if inst.is_empty() {
            return 0;
        }
        pass.set_index_buffer(few.slice(..), wgpu::IndexFormat::Uint16);
        self.bind(pass, s, table);
        pass.draw_indexed(0..*n, 0, inst);
        1
    }

    /// [`StreamGpu::indirect`] of the few edges of [`Stream::short`]; None: it draws them all.
    pub(crate) fn indirect_short(&self) -> Option<(&wgpu::Buffer, wgpu::IndexFormat, (u32, u32, u32))> {
        self.short.as_ref().map(|(few, n)| (few, wgpu::IndexFormat::Uint16, (*n, 0, 0)))
    }

    /// Draws the stream; the placements buffer (slot 1) is set by the caller.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, inst: std::ops::Range<u32>) -> u32 {
        if self.count == 0 || inst.is_empty() {
            return 0;
        }
        pass.set_index_buffer(self.index.slice(..), self.format);
        for (s, table) in self.segs.iter().zip(&self.tables) {
            self.bind(pass, s, table);
            pass.draw_indexed(s.first..s.first + s.count, 0, inst.clone());
        }
        self.segs.len() as u32
    }

    /// The table and the vertices of one segment: the shader counts vertices from its start.
    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, s: &Seg, table: &Slot) {
        pass.set_bind_group(3, &table.page.group, &[table.first * SLOT as u32]);
        pass.set_vertex_buffer(0, self.verts.slice(u64::from(s.base) * GPU_VERTEX_BYTES..));
    }

    /// `bind` for the `k`th of the segments `indirect` lists.
    pub(crate) fn bind_segment(&self, pass: &mut wgpu::RenderPass<'_>, k: usize) {
        if let Some((s, table)) = self.segs.iter().zip(&self.tables).filter(|(s, _)| s.count > 0).nth(k) {
            self.bind(pass, s, table);
        }
    }

    /// Segments for indirect draws: (index count, first index, base vertex), the base being zero
    /// because `bind_segment` starts the vertex buffer at the segment.
    pub(crate) fn indirect(&self) -> (&wgpu::Buffer, wgpu::IndexFormat, Vec<(u32, u32, u32)>) {
        let segs = self.segs.iter().filter(|s| s.count > 0).map(|s| (s.count, s.first, 0)).collect();
        (&self.index, self.format, segs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunks::{crease_vertices, tri_vertices};
    use crate::scene::SceneMesh;

    /// Stream triangles back: (positions in the original winding order, normal of the provoking vertex).
    pub(crate) fn unpack(s: &Stream, deq: Deq) -> Vec<([Vec3; 3], Vec3)> {
        (0..s.count() / 3)
            .map(|t| {
                let v = |k: u32| s.at(s.vertex_of(t * 3 + k));
                let p = |k: u32| deq.pos(v(k).q);
                let lead = if s.last { 2 } else { 0 };
                ([p(0), p(1), p(2)], unoct(v(lead).n))
            })
            .collect()
    }

    fn grid_mesh(n: usize, size: f32, at: Vec3) -> SceneMesh {
        let mut positions = vec![];
        let mut triangles = vec![];
        for j in 0..=n {
            for i in 0..=n {
                let (x, y) = (i as f32 / n as f32, j as f32 / n as f32);
                // wave: neighbouring triangles are not coplanar
                let z = (x * 7.0).sin() * (y * 5.0).cos() * 0.3;
                positions.push((at + Vec3::new(x * size, y * size, z)).into());
            }
        }
        let w = n as u32 + 1;
        for j in 0..n as u32 {
            for i in 0..n as u32 {
                let a = j * w + i;
                triangles.push([a, a + 1, a + w + 1]);
                triangles.push([a, a + w + 1, a + w]);
            }
        }
        SceneMesh {
            element: 7,
            tag: 3,
            positions,
            triangles,
        }
    }

    #[test]
    fn half_millimetre_at_chunk_size_and_far_beyond() {
        for (side, at) in [
            (16.0f32, 0.0f32),
            (16.0, 5000.0),
            (512.0, -300.0),
            (1000.0, 0.0),
        ] {
            let b = Aabb {
                min: Vec3::splat(at),
                max: Vec3::splat(at + side),
            };
            let d = Deq::of(&b);
            assert!(d.max_error() <= 0.5e-3, "side {side}: {}", d.max_error());
            let mut worst = 0.0f32;
            for k in 0..20_000u32 {
                let f = |m: u32| ((k.wrapping_mul(m) % 10_007) as f32) / 10_006.0;
                let p = b.min + Vec3::new(f(7919), f(104_729), f(1_299_709)) * side;
                let q = d.quant(p);
                // in world f32: same arithmetic as the placement row in the shader
                let r = d.row(&glam::Mat4::IDENTITY.to_cols_array());
                let m = glam::Mat4::from_cols_array(&r);
                let w = m.transform_point3(Vec3::new(q[0] as f32, q[1] as f32, q[2] as f32));
                worst = worst.max((w - p).abs().max_element());
            }
            // half a step plus the f32 rounding of the world coordinate itself (as without compression)
            let ulp = (at.abs() + side) * f32::EPSILON;
            assert!(worst <= 0.5e-3, "side {side} at {at}: {worst}");
            assert!(worst <= d.max_error() + 2.0 * ulp, "side {side}: {worst}");
        }
        // for a 16 m chunk the step is 7.6 µm
        let d = Deq::of(&Aabb {
            min: Vec3::ZERO,
            max: Vec3::splat(16.0),
        });
        assert!(d.max_error() < 4e-6);
    }

    /// Angle in degrees, exact to well below 1e-4: an f32 acos of the dot product cannot resolve
    /// angles under ~0.02 degrees (one f32 step below 1.0 is already 0.0198 degrees).
    fn angle_deg(a: Vec3, b: Vec3) -> f64 {
        let (a, b) = (a.as_dvec3(), b.as_dvec3());
        a.cross(b).length().atan2(a.dot(b)).to_degrees()
    }

    #[test]
    fn octahedral_normal_within_a_hundredth_of_a_degree() {
        let mut worst = 0.0f64;
        for k in 0..50_000u32 {
            let a = k as f32 * 0.618_034 * std::f32::consts::TAU;
            let z = 1.0 - 2.0 * (k as f32 + 0.5) / 50_000.0;
            let r = (1.0 - z * z).sqrt();
            let n = Vec3::new(r * a.cos(), r * a.sin(), z);
            worst = worst.max(angle_deg(unoct(oct(n)), n));
        }
        for n in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
            worst = worst.max(angle_deg(unoct(oct(n)), n));
        }
        assert!(worst < 0.01, "{worst}");
        assert_eq!(unoct(oct(Vec3::ZERO)), Vec3::Z);
    }

    #[test]
    fn row_keeps_the_element_columns() {
        let mut r = glam::Mat4::from_translation(Vec3::new(3.0, 4.0, 5.0)).to_cols_array();
        r[3] = 42.0;
        r[7] = 2.0;
        let d = Deq {
            o: Vec3::new(1.0, 2.0, 3.0),
            s: 0.5,
        };
        let o = d.row(&r);
        assert_eq!((o[3], o[7], o[11], o[15]), (42.0, 2.0, 0.0, 1.0));
        let m = |r: &[f32; 16]| {
            let mut x = *r;
            x[3] = 0.0;
            x[7] = 0.0;
            glam::Mat4::from_cols_array(&x)
        };
        let q = Vec3::new(4.0, 6.0, 8.0);
        let want = m(&r).transform_point3(d.o + q * d.s);
        assert!((m(&o).transform_point3(q) - want).length() < 1e-6);
    }

    /// Every triangle comes out the same: same corners in the same winding (to compression
    /// precision), the provoking vertex normal of a flat face is the face normal, every corner of
    /// a smooth mesh (shared corners, no hard edge) has the mean normal of its faces; for both
    /// provoking-vertex conventions. Expected normals come from the mesh, not from `tri_vertices`.
    fn same_triangles(m: &SceneMesh, wide: bool, smooth: bool) -> Stream {
        let mut v = vec![];
        tri_vertices(m, &mut v);
        let cross = |t: &[u32; 3]| {
            let p = t.map(|i| Vec3::from(m.positions[i as usize]).as_dvec3());
            (p[1] - p[0]).cross(p[2] - p[0])
        };
        let mut mean = vec![glam::DVec3::ZERO; m.positions.len()];
        for t in &m.triangles {
            for &i in t {
                mean[i as usize] += cross(t);
            }
        }
        let b = bounds(&v);
        let deq = Deq::of(&b);
        // per axis: half a step plus the f32 rounding of the world coordinate (as in
        // half_millimetre_at_chunk_size_and_far_beyond), over the three axes of a corner
        let ulp = (b.min.abs().max(b.max.abs()).max_element() + (b.max - b.min).max_element()) * f32::EPSILON;
        let tol = 3f32.sqrt() * (deq.max_error() + 2.0 * ulp);
        let mut out = None;
        for last in [false, true] {
            let s = pack_tris(&v, deq, wide, last);
            let got = unpack(&s, deq);
            assert_eq!(got.len() * 3, v.len());
            assert_eq!(got.len(), m.triangles.len());
            for (t, (p, n)) in got.iter().enumerate() {
                let want = &v[t * 3..t * 3 + 3];
                let i = (0..3)
                    .find(|&i| (p[i] - Vec3::from(want[0].pos)).length() <= tol)
                    .expect("corner");
                for k in 0..3 {
                    let d = (p[(i + k) % 3] - Vec3::from(want[k].pos)).length();
                    assert!(d <= tol, "tri {t} corner {k}: {d} > {tol}");
                }
                let src = &m.triangles[t];
                if smooth {
                    for k in 0..3 {
                        let id = s.vertex_of((t * 3 + (i + k) % 3) as u32) as usize;
                        let wn = mean[src[k] as usize].normalize().as_vec3();
                        let a = angle_deg(unoct(s.at(id as u32).n), wn);
                        assert!(a < 0.01, "tri {t} corner {k}: {a}");
                    }
                } else {
                    let wn = cross(src).normalize_or_zero().as_vec3();
                    if wn != Vec3::ZERO {
                        let a = angle_deg(*n, wn);
                        assert!(a < 0.01, "tri {t}: {a}");
                    }
                }
            }
            for k in 0..s.count() {
                let id = s.vertex_of(k) as usize;
                let ix = (k / 3 * 3) as usize;
                assert_eq!(s.at(id as u32).element, v[ix].element);
                assert_eq!(s.at(id as u32).tag, v[ix].tag);
            }
            out = Some(s);
        }
        out.unwrap()
    }

    #[test]
    fn welding_keeps_every_triangle_corner_order_and_face_normal() {
        let mut m = grid_mesh(40, 16.0, Vec3::new(100.0, -50.0, 3.0));
        // a plain face tag on a shallow wave is shaded smooth: the corners are shared
        let s = same_triangles(&m, false, true);
        assert!((0..s.v.len() as u32).all(|k| crate::scene::is_smooth(s.at(k).tag)));
        assert!(s.v.len() <= m.triangles.len() + m.positions.len(), "{}", s.v.len());
        // the stored normals follow the wave itself
        let deq = {
            let mut v = vec![];
            tri_vertices(&m, &mut v);
            Deq::of(&bounds(&v))
        };
        for x in (0..s.v.len() as u32).map(|k| s.at(k)) {
            let q = deq.pos(x.q) - Vec3::new(100.0, -50.0, 3.0);
            let (a, b) = (q.x / 16.0 * 7.0, q.y / 16.0 * 5.0);
            let dx = 0.3 * 7.0 / 16.0 * a.cos() * b.cos();
            let dy = -0.3 * 5.0 / 16.0 * a.sin() * b.sin();
            let e = angle_deg(unoct(x.n), Vec3::new(-dx, -dy, 1.0).normalize());
            assert!(e < 2.0, "{e}");
        }
        // a colour tag keeps flat faces
        m.tag = crate::scene::tag_rgb([200, 10, 10], false);
        let s = same_triangles(&m, false, false);
        // flat fill of the wave: no more vertices than triangles, and fewer than three per triangle
        assert!(
            s.v.len() <= m.triangles.len() + m.positions.len(),
            "{}",
            s.v.len()
        );
        let s = same_triangles(&m, true, false);
        assert!(matches!(s.idx, Idx::U32(_)));
    }

    #[test]
    fn box_welds_to_its_corners() {
        let b = crate::chunks::box_mesh(
            &Aabb {
                min: Vec3::ZERO,
                max: Vec3::ONE,
            },
            3,
            9,
        );
        let s = same_triangles(&b, false, false);
        assert!(s.v.len() <= 10, "{}", s.v.len());
        // 12 triangles: 96 → at most 10 × 8 + 36 × 2 bytes and a table of one unit
        assert!(s.bytes() <= 272, "{}", s.bytes());
        let mut l = vec![];
        crease_vertices(&b, &mut l);
        let ls = pack_lines(&l, Deq::UNIT);
        assert_eq!(ls.count() as usize, l.len());
        assert_eq!(ls.v.len(), 8);
        for k in 0..ls.count() {
            let p = Deq::UNIT.pos(ls.at(ls.vertex_of(k)).q);
            assert_eq!(p, Vec3::from(l[k as usize].pos));
        }
    }

    #[test]
    fn u16_segments_hold_at_most_65536_vertices() {
        // without shared vertices: 30,000 triangles — 90,000 vertices, two runs or more
        let mut v = vec![];
        for t in 0..30_000u32 {
            let o = Vec3::new(t as f32 * 0.01, 0.0, 0.0);
            for p in [o, o + Vec3::X * 0.004, o + Vec3::Y] {
                v.push(Vertex {
                    pos: p.into(),
                    normal: [0.0, 0.0, 1.0],
                    element: t,
                    tag: 0,
                });
            }
        }
        let deq = Deq::of(&bounds(&v));
        let s = pack_tris(&v, deq, false, false);
        assert!(s.segs.len() >= 2);
        let mut next = 0;
        for g in &s.segs {
            assert_eq!(g.first, next);
            next += g.count;
            let end = s.segs.iter().map(|x| x.base).filter(|&b| b > g.base).min();
            let end = end.unwrap_or(s.v.len() as u32);
            assert!(end - g.base <= SEG_VERTS as u32);
        }
        assert_eq!(next, s.count());
        let got = unpack(&s, deq);
        for (t, (p, _)) in got.iter().enumerate() {
            assert!((p[0] - Vec3::from(v[t * 3].pos)).length() <= 2.0 * deq.max_error());
        }
    }

    /// One body of `side` metres and one of 20 mm at `at`: a soup of two boxes.
    fn two_boxes(at: Vec3, side: f32) -> Vec<Vertex> {
        let mut v = vec![];
        for (element, o, e) in [(1u32, Vec3::ZERO, Vec3::splat(side)), (2, Vec3::new(1.0, 2.0, 3.0), Vec3::new(2.0, 0.02, 0.02))] {
            let b = Aabb { min: at + o, max: at + o + e };
            tri_vertices(&crate::chunks::box_mesh(&b, element, 9), &mut v);
        }
        v
    }

    /// Eight bytes a vertex: the largest error of a position, for a chunk of 512 m at 1 km from the
    /// origin. A body up to 1/32 of the chunk loses nothing against the chunk grid; a larger one at
    /// most its own size / 65535. Normals come out bit for bit.
    #[test]
    fn a_vertex_of_eight_bytes_keeps_points_and_normals() {
        assert_eq!(GPU_VERTEX_BYTES, 8);
        let at = Vec3::splat(1000.0);
        let chunk = Deq::of(&Aabb { min: at, max: at + Vec3::splat(512.0) });
        for side in [10.0f32, 60.0, 500.0] {
            let v = two_boxes(at, side);
            let s = pack_tris(&v, chunk, false, false);
            let (mut big, mut thin) = (0.0f32, 0.0f32);
            for k in 0..s.count() {
                let x = s.at(s.vertex_of(k));
                let size = if x.element == 1 { side } else { 2.0 };
                let grid = chunk.quant(Vec3::from(v.iter().filter(|w| w.element == x.element).map(|w| w.pos).min_by(|a, b| {
                    let d = |p: &[f32; 3]| (Vec3::from(*p) - chunk.pos(x.q)).length_squared();
                    d(a).total_cmp(&d(b))
                }).unwrap()));
                if size < 512.0 / 32.0 {
                    assert_eq!(x.q, grid, "side {side}: a small body moved off the chunk grid");
                }
                let d = (0..3).map(|a| (x.q[a] as f32 - grid[a] as f32).abs()).fold(0.0, f32::max) * chunk.s;
                if x.element == 1 { big = big.max(d) } else { thin = thin.max(d) }
            }
            println!("side {side} m: large body {:.3} mm, thin body {:.3} mm beyond the chunk grid ({:.3} mm)", big * 1e3, thin * 1e3, chunk.max_error() * 1e3);
            assert!(big <= side / 65535.0, "side {side}: {big}");
            assert_eq!(thin, 0.0, "the 20 mm body keeps its shape");
        }
        // the normal of every triangle is the one the 16+16 bit encoding gives
        let v = two_boxes(at, 10.0);
        let s = pack_tris(&v, chunk, false, false);
        for t in 0..s.count() / 3 {
            assert_eq!(s.at(s.vertex_of(t * 3)).n, oct(Vec3::from(v[t as usize * 3].normal)));
        }
    }

    /// Two views share one encoder and an edit lies between them: the rows the edit freed are not
    /// written while the first view's frame is unsubmitted; a frame later they are taken again.
    /// Empty pages go.
    #[cfg(feature = "gpu")]
    #[test]
    fn rows_freed_by_an_edit_do_not_change_an_earlier_view_of_the_frame() {
        let rig = match pollster::block_on(crate::synth::rig(wgpu::Backends::PRIMARY, (4, 4), crate::renderer::Quality::Off, Default::default())) {
            Ok(r) => r,
            Err(e) => return eprintln!("{e}"),
        };
        let (device, queue) = (&rig.device, &rig.queue);
        let mut tables = Tables::default();
        let reads: [wgpu::Buffer; 2] = [0, 1].map(|_: u32| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 1536,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        let mut enc = device.create_command_encoder(&Default::default());
        let mut old: Option<Slot> = None;
        let mut rows = vec![];
        for (view, read) in reads.iter().enumerate() {
            drop(old.take());
            let slot = tables.add(device, &[view as u32 + 1; 128]);
            tables.flush(queue, view as u32);
            rows.push(slot.first);
            // stands for the draws of the view
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x: 0, y: slot.first * UNIT as u32 / 32, z: 0 }, ..slot.page.texture.as_image_copy() },
                wgpu::TexelCopyBufferInfo {
                    buffer: read,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(512), rows_per_image: None },
                },
                wgpu::Extent3d { width: 32, height: 3, depth_or_array_layers: 1 },
            );
            old = Some(slot);
        }
        assert_ne!(rows[0], rows[1], "a row the first view still reads was taken again");
        queue.submit([enc.finish()]);
        for (view, read) in reads.iter().enumerate() {
            read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = device.poll(wgpu::PollType::Wait);
            let at = rows[view] as usize * UNIT % 32 * 16;
            assert_eq!(read.slice(..).get_mapped_range()[at..at + 4], (view as u32 + 1).to_le_bytes(), "view {view}");
        }
        // the next frame of both views: the first row is free again
        tables.flush(queue, 0);
        tables.flush(queue, 1);
        assert_eq!(tables.add(device, &[3; 128]).first, rows[0]);
        // three half-page tables: two pages; with all gone one page stays
        let mut tables = Tables::default();
        let big: Vec<Slot> = (0..3).map(|_| tables.add(device, &vec![0; PAGE_UNITS / 2 * UNIT * 4])).collect();
        assert_eq!(tables.pages.len(), 2);
        drop(big);
        tables.flush(queue, 0);
        assert_eq!(tables.pages.len(), 1);
    }

    /// Two bodies of very different size: a corner they share decodes to one point, the chunk grid's
    /// own, for faces (both index widths and provoking conventions) and for edges.
    #[test]
    fn a_corner_shared_by_a_wide_and_a_small_body_stays_one_point() {
        let deq = Deq::of(&Aabb { min: Vec3::ZERO, max: Vec3::splat(64.0) });
        // a 40 m wall and a 20 cm stub on its end face, at odd places of the grid
        let x = 40.000_012_3;
        let wall = Aabb { min: Vec3::new(0.000_041, 0.000_613, 0.000_277), max: Vec3::new(x, 0.300_731, 3.000_193) };
        let stub = Aabb { min: Vec3::new(x, wall.min.y, wall.min.z), max: Vec3::new(x + 0.2, wall.max.y, wall.max.z) };
        let (mut v, mut l) = (vec![], vec![]);
        for (e, b) in [(1u32, wall), (2, stub)] {
            let m = crate::chunks::box_mesh(&b, e, 9);
            tri_vertices(&m, &mut v);
            crease_vertices(&m, &mut l);
        }
        for (wide, last) in [(false, false), (false, true), (true, false)] {
            for (s, src) in [(pack_tris(&v, deq, wide, last), &v), (pack_edges(&l, deq, &v), &l)] {
                let mut shared = [vec![], vec![]];
                for k in 0..s.count() {
                    let p = s.at(s.vertex_of(k));
                    let want = src.iter().filter(|w| w.element == p.element).any(|w| deq.quant(Vec3::from(w.pos)) == p.q);
                    assert!(want, "body {}: {:?} is not a corner of its mesh", p.element, p.q);
                    if (deq.pos(p.q).x - x).abs() < 0.01 {
                        shared[p.element as usize - 1].push(p.q);
                    }
                }
                for f in &mut shared {
                    f.sort_unstable();
                    f.dedup();
                }
                assert_eq!(shared[0].len(), 4);
                assert_eq!(shared[0], shared[1]);
            }
        }
    }

    /// Numbers, not a limit: bytes of a small building and of a mixed model of many elements,
    /// written past the output capture so two runs can be compared.
    #[test]
    fn vertex_bytes_of_a_building_and_of_a_mixed_model() {
        let body = |v: &mut Vec<Vertex>, e: u32, at: Vec3, size: Vec3| {
            tri_vertices(&crate::chunks::box_mesh(&Aabb { min: at, max: at + size }, e, 9), v);
        };
        let (mut building, mut e) = (vec![], 0);
        let mut put = |v: &mut Vec<Vertex>, at: Vec3, size: Vec3| {
            e += 1;
            body(v, e, at, size);
        };
        // four floors: slab, outer walls, partitions, windows, columns
        for f in 0..4 {
            let z = f as f32 * 3.2;
            put(&mut building, Vec3::new(0.0, 0.0, z), Vec3::new(40.0, 20.0, 0.25));
            for (at, size) in [((0.0, 0.0), (40.0, 0.4)), ((0.0, 19.6), (40.0, 0.4)), ((0.0, 0.4), (0.4, 19.2)), ((39.6, 0.4), (0.4, 19.2))] {
                put(&mut building, Vec3::new(at.0, at.1, z + 0.25), Vec3::new(size.0, size.1, 2.95));
            }
            for k in 0..24 {
                put(&mut building, Vec3::new(3.0 + (k % 8) as f32 * 4.6, 2.0 + (k / 8) as f32 * 6.3, z + 0.25), Vec3::new(0.1, 5.0, 2.95));
                put(&mut building, Vec3::new(1.0 + k as f32 * 1.6, -0.05, z + 1.1), Vec3::new(1.2, 0.5, 1.5));
            }
            for k in 0..12 {
                put(&mut building, Vec3::new(2.0 + (k % 6) as f32 * 7.0, 6.0 + (k / 6) as f32 * 8.0, z + 0.25), Vec3::new(0.3, 0.3, 2.95));
            }
        }
        // sixteen chunks of 16 m: short fittings, long curved runs, wavy surfaces
        let mut chunks = vec![];
        for c in 0..16u32 {
            let o = Vec3::new((c % 4) as f32 * 16.0, (c / 4) as f32 * 16.0, 0.0);
            let mut v = vec![];
            for k in 0..600u32 {
                let at = o + Vec3::new((k % 30) as f32 * 0.5, (k / 30) as f32 * 0.7, (k % 7) as f32 * 0.4);
                let size = if k % 5 == 0 { Vec3::new(0.08, 6.0, 0.08) } else { Vec3::new(0.3, 0.2, 0.25) };
                body(&mut v, c * 1000 + k + 1, at, size);
            }
            tri_vertices(&grid_mesh(40, 12.0, o + Vec3::new(1.0, 1.0, 3.0)), &mut v);
            chunks.push(v);
        }
        // the sheet of the byte pin: one wide curved body with smooth normals
        let mut sheet = vec![];
        tri_vertices(&grid_mesh(100, 16.0, Vec3::ZERO), &mut sheet);
        for (name, parts) in [("smooth sheet", vec![sheet]), ("building", vec![building]), ("mixed model", chunks)] {
            let (mut bytes, mut verts, mut tris) = (0, 0, 0);
            for v in &parts {
                let s = pack_tris(v, Deq::of(&bounds(v)), false, false);
                bytes += s.bytes();
                verts += s.v.len();
                tris += v.len() / 3;
            }
            use std::io::Write;
            let line = format!("VERTEXBYTES {name}: {tris} tri, {verts} vertices, {bytes} B ({:.1} B/tri), 20-byte path {} B\n", bytes as f64 / tris as f64, verts * 20 + tris * 6);
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
    }

    /// Bodies too long for the chunk grid still meet: the same shift is the same lattice.
    #[test]
    fn neighbours_of_one_shift_share_their_face() {
        let deq = Deq::of(&Aabb { min: Vec3::ZERO, max: Vec3::splat(64.0) });
        let mut v = vec![];
        // two 40 m bodies with a common face at x = 20.0000123, starting at odd places of the grid
        let x = 20.000_012_3;
        for (e, a, b) in [(1u32, 0.000_041, x), (2, x, 60.000_077)] {
            let bx = Aabb { min: Vec3::new(a, 0.000_013, 0.0), max: Vec3::new(b, 40.0, 3.0) };
            tri_vertices(&crate::chunks::box_mesh(&bx, e, 9), &mut v);
        }
        let s = pack_tris(&v, deq, false, false);
        let face = |e: u32| {
            let mut q: Vec<[u32; 3]> = (0..s.count())
                .map(|k| s.at(s.vertex_of(k)))
                .filter(|p| p.element == e && (deq.pos(p.q).x - x).abs() < 0.01)
                .map(|p| p.q)
                .collect();
            q.sort_unstable();
            q.dedup();
            q
        };
        assert_eq!(face(1).len(), 4);
        assert_eq!(face(1), face(2));
        // the edges take the faces' clusters, also when an edge list alone would choose a finer one
        let edge = [v[0], v[1]];
        let l = pack_edges(&edge, deq, &v);
        for k in 0..2 {
            let p = l.at(l.vertex_of(k));
            assert!((0..s.count()).any(|k| s.at(s.vertex_of(k)).q == p.q), "an edge end off its faces");
        }
    }

    /// The table is found by vertex number: many bodies and tags, past one block and one run.
    #[test]
    fn every_vertex_finds_its_element_in_the_table() {
        let mut v = vec![];
        for e in 1..3000u32 {
            let o = Vec3::new((e % 50) as f32, (e / 50) as f32, 0.0);
            let b = Aabb { min: o, max: o + Vec3::splat(0.5) };
            tri_vertices(&crate::chunks::box_mesh(&b, e, 9 + e % 3), &mut v);
        }
        let deq = Deq::of(&bounds(&v));
        for wide in [false, true] {
            let s = pack_tris(&v, deq, wide, false);
            for k in 0..s.count() {
                let x = s.at(s.vertex_of(k));
                let w = &v[(k / 3 * 3) as usize];
                assert_eq!((x.element, x.tag), (w.element, w.tag), "index {k}");
            }
            println!("{} bytes for {} triangles", s.bytes(), s.count() / 3);
        }
    }

    /// Numbers, not a limit: bytes per triangle of the 20-byte vertex and of this one on generated
    /// flat boxes and curved sheets (the same welded vertices and indices), and the build time.
    #[test]
    fn vertex_bytes_of_a_million_and_ten_million_triangles() {
        let mut boxes = vec![];
        for e in 1..1001u32 {
            let o = Vec3::new((e % 32) as f32 * 3.0, (e / 32) as f32 * 3.0, 0.0);
            let b = Aabb { min: o, max: o + Vec3::new(2.0, 0.3, 2.7) };
            tri_vertices(&crate::chunks::box_mesh(&b, e, 9), &mut boxes);
        }
        let mut curved = vec![];
        tri_vertices(&grid_mesh(100, 16.0, Vec3::ZERO), &mut curved);
        let mut lines = vec![];
        for (name, v) in [("boxes", boxes), ("curved", curved)] {
            let deq = Deq::of(&bounds(&v));
            let tris = (v.len() / 3) as u64;
            for want in [1_000_000u64, 10_000_000] {
                let n = want.div_ceil(tris);
                let t = web_time::Instant::now();
                let mut s = pack_tris(&v, deq, false, false);
                for _ in 1..n {
                    s = std::hint::black_box(pack_tris(&v, deq, false, false));
                }
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let before = s.v.len() as u64 * 20 + u64::from(s.count()) * 2;
                lines.push(format!(
                    "VERTEX8 {name} {} tri: {:.1} -> {:.1} B/tri, {:.0} -> {:.0} MB, {} draws per {tris} tri, build {ms:.0} ms",
                    n * tris,
                    before as f64 / tris as f64,
                    s.bytes() as f64 / tris as f64,
                    (before * n) as f64 / 1e6,
                    (s.bytes() * n) as f64 / 1e6,
                    s.segs.len(),
                ));
                assert!(s.bytes() * 10 <= before * 8, "{name}: {} of {before}", s.bytes());
            }
        }
        for l in &lines {
            eprintln!("{l}");
        }
        if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
                let _ = writeln!(f, "```\n{}\n```", lines.join("\n"));
            }
        }
    }

    /// An octahedron as a triangle soup (no shared indices), elongated like a hedge when `long`.
    fn soup_blob(tag: u32, long: f32) -> SceneMesh {
        let ax = [Vec3::X * long, -Vec3::X * long, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
        let mut positions: Vec<[f32; 3]> = vec![];
        let mut triangles = vec![];
        for (a, b) in [(0, 2), (2, 1), (1, 3), (3, 0)] {
            for c in [4, 5] {
                let t = if c == 4 { [ax[a], ax[b], ax[c]] } else { [ax[b], ax[a], ax[c]] };
                let k = positions.len() as u32;
                positions.extend(t.map(|p| <[f32; 3]>::from(p + Vec3::new(5.0, 3.0, 2.0))));
                triangles.push([k, k + 1, k + 2]);
            }
        }
        SceneMesh { element: 7, tag, positions, triangles }
    }

    /// Foliage corners at one place share one smooth normal, pointing away from the crown core;
    /// any other mesh keeps one flat face normal per triangle.
    #[test]
    fn foliage_shades_smooth_and_bent_outward_the_rest_stays_flat() {
        let leaves = crate::scene::tag_foliage([60, 120, 50]);
        let m = soup_blob(leaves, 1.0);
        let mut v = vec![];
        tri_vertices(&m, &mut v);
        let centre = Vec3::new(5.0, 3.0, 2.0);
        for x in &v {
            let n = Vec3::from(x.normal);
            let out = (Vec3::from(x.pos) - centre).normalize();
            assert!((n.length() - 1.0).abs() < 1e-5);
            // the tip of the octahedron: the smooth normal is the axis itself, no facet tilt
            assert!(n.dot(out) > 0.999, "{n} at {:?}", x.pos);
        }
        let mut flat = vec![];
        tri_vertices(&soup_blob(crate::scene::tag_rgb([60, 120, 50], false), 1.0), &mut flat);
        for t in flat.chunks_exact(3) {
            assert!(t.iter().all(|x| x.normal == t[0].normal));
            assert!(Vec3::from(t[0].normal).dot((Vec3::from(t[0].pos) - centre).normalize()) < 0.8);
        }
        // a long crown (hedge) bends round its axis, not towards one centre point
        let mut hedge = vec![];
        tri_vertices(&soup_blob(leaves, 4.0), &mut hedge);
        let top = hedge.iter().find(|x| (x.pos[2] - 3.0).abs() < 1e-5).unwrap();
        assert!(Vec3::from(top.normal).z > 0.999, "{:?}", top.normal);
    }

    /// The packed foliage stream keeps every corner's own normal, for both provoking conventions.
    #[test]
    fn packed_foliage_keeps_corner_normals() {
        let m = soup_blob(crate::scene::tag_foliage([60, 120, 50]), 1.3);
        let mut v = vec![];
        tri_vertices(&m, &mut v);
        let deq = Deq::of(&bounds(&v));
        for last in [false, true] {
            let s = pack_tris(&v, deq, false, last);
            assert_eq!(s.count() as usize, v.len());
            for k in 0..s.count() {
                let g = s.at(s.vertex_of(k));
                let p = deq.pos(g.q);
                let want = v.iter().find(|x| (Vec3::from(x.pos) - p).length() < 1e-3).unwrap();
                assert!(angle_deg(unoct(g.n), Vec3::from(want.normal)) < 0.05, "corner {k}");
            }
            // one vertex per place: the six tips, not 24 corners
            assert_eq!(s.v.len(), 6);
        }
    }

    /// No crease lines on a leaf mass; the same shape as a solid has them.
    #[test]
    fn foliage_has_no_crease_lines() {
        let mut l = vec![];
        crease_vertices(&soup_blob(crate::scene::tag_foliage([60, 120, 50]), 1.0), &mut l);
        assert!(l.is_empty());
        crease_vertices(&soup_blob(crate::scene::tag_rgb([60, 120, 50], false), 1.0), &mut l);
        assert!(!l.is_empty());
    }

    #[test]
    fn the_short_edges_of_a_plate_are_not_all_on_one_side() {
        // a thin plate: four long edges along x, four along y, four through its thickness
        let (hx, hy, hz) = (0.3f32, 0.2, 0.005);
        let mut l = vec![];
        let mut seg = |a: [f32; 3], b: [f32; 3]| {
            for p in [a, b] {
                l.push(Vertex { pos: p, normal: [0.0, 0.0, 1.0], element: 1, tag: 0 });
            }
        };
        for (u, w) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
            seg([-hx, u * hy, w * hz], [hx, u * hy, w * hz]);
            seg([u * hx, -hy, w * hz], [u * hx, hy, w * hz]);
            seg([u * hx, w * hy, -hz], [u * hx, w * hy, hz]);
        }
        let few = short_edges(&l);
        assert_eq!(few.len(), SHORT_EDGES);
        for axis in 0..2 {
            let mid = |k: &usize| l[2 * k].pos[axis] + l[2 * k + 1].pos[axis];
            assert!(few.iter().any(|k| mid(k) > 0.0) && few.iter().any(|k| mid(k) < 0.0), "axis {axis}: {few:?}");
        }
        assert!(short_edges(&l[..8]).is_empty(), "a body of four edges keeps them all");
    }
}
