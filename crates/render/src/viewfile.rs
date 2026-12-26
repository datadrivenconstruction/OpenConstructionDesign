// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! View file: a derived, disposable copy of a composed [`Scene`] that shows a large model at once.
//! Layout: header, self-contained chunks in spatial order (with their element boxes), prototypes
//! of instanced bodies, an overview (boxes of the largest elements) and a directory. Every part is
//! read by offset and checksummed, so a reader may take any part alone (a file or a byte range).
//! Normals are not stored: the chunk builder derives them from the faces, as for the live scene.
//! Positions are quantised per body from an `f64` origin, on a power-of-two step fine enough for
//! the thinnest triangle of that body, so that smoothing and creases come out as before; equal
//! bodies of a chunk are stored once. Records carry element numbers and group identities, never
//! positions in a list, so an inserted element changes its own chunk only. Axes and reference
//! planes are read whole at opening. Section-fill lines are not stored: they are made on top.

use crate::chunks::{box_mesh, screen_size, Inst, Instanced, CELL};
use crate::scene::{is_datum, Aabb, Scene, SceneMesh};
use glam::{Mat4, Vec3, Vec4};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

/// Layout number: a file of another one is rebuilt.
pub const FORMAT: u32 = 3;
pub const EXT: &str = "ddcview";
/// Coarsest quantisation step, m: a power of two, so that far from zero, where `f32` is coarser
/// than the step, positions come back exactly.
pub const STEP: f64 = 1.0 / 4096.0;
/// Finest step, m.
const MIN_STEP: f64 = 1.0 / 1_048_576.0;
/// Steps across the smallest height of a triangle of a body.
const PER_HEIGHT: f64 = 256.0;
/// Largest distance between a stored and a read position, m: at any distance from zero, and in the
/// world also for a scaled placement.
pub const MAX_ERROR: f64 = 0.00032;
/// Elements whose boxes make the first picture.
pub const OVERVIEW: usize = 50_000;

const MAGIC: &[u8; 8] = b"DDCVIEW\0";
const HEADER: usize = 64;
/// A spatial cell is cut into chunks of about this many triangles.
const CHUNK_TRIS: usize = 100_000;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// Not a view file, or one of another [`FORMAT`].
    Format,
    /// Made from other content.
    Key,
    Damaged(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "view file: {e}"),
            Error::Format => write!(f, "view file: another format"),
            Error::Key => write!(f, "view file: made from other content"),
            Error::Damaged(what) => write!(f, "view file: damaged ({what})"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Checksum of a section and of the header.
pub fn sum64(b: &[u8]) -> u64 {
    const A: u64 = 0x9E37_79B1_85EB_CA87;
    const B: u64 = 0xC2B2_AE3D_27D4_EB4F;
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ b.len() as u64;
    let mut word = |w: u64| {
        h = (h ^ w).wrapping_mul(A);
        h ^= h >> 32;
        h = h.wrapping_mul(B);
    };
    let mut chunks = b.chunks_exact(8);
    for c in &mut chunks {
        word(u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]));
    }
    let mut last = [0u8; 8];
    last[..chunks.remainder().len()].copy_from_slice(chunks.remainder());
    word(u64::from_le_bytes(last));
    h
}

/// Where the file is read from: positional reads only.
pub trait ReadAt {
    fn size(&self) -> std::io::Result<u64>;
    fn read_at(&self, off: u64, len: usize) -> std::io::Result<Vec<u8>>;
}

impl ReadAt for Vec<u8> {
    fn size(&self) -> std::io::Result<u64> {
        Ok(self.len() as u64)
    }
    fn read_at(&self, off: u64, len: usize) -> std::io::Result<Vec<u8>> {
        usize::try_from(off)
            .ok()
            .and_then(|o| self.get(o..o.checked_add(len)?))
            .map(<[u8]>::to_vec)
            .ok_or_else(|| std::io::ErrorKind::UnexpectedEof.into())
    }
}

/// A file on disk, read section by section.
pub struct FileSource(Mutex<std::fs::File>);

impl FileSource {
    pub fn open(path: &std::path::Path) -> std::io::Result<Self> {
        Ok(Self(Mutex::new(std::fs::File::open(path)?)))
    }
}

impl ReadAt for FileSource {
    fn size(&self) -> std::io::Result<u64> {
        let f = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok(f.metadata()?.len())
    }
    fn read_at(&self, off: u64, len: usize) -> std::io::Result<Vec<u8>> {
        let mut f = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f.seek(SeekFrom::Start(off))?;
        let mut out = vec![0; len];
        f.read_exact(&mut out)?;
        Ok(out)
    }
}

#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn aabb(&mut self, b: &Aabb) {
        for v in b.min.to_array().into_iter().chain(b.max.to_array()) {
            self.f64(f64::from(v));
        }
    }
    fn section(&mut self, s: Section) {
        self.u64(s.off);
        self.u64(s.len);
        self.u64(s.sum);
    }
}

struct R<'a>(&'a [u8]);

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if n > self.0.len() {
            return Err(Error::Damaged("short"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut a = [0; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Result<f32, Error> {
        Ok(f32::from_le_bytes(self.array()?))
    }
    fn f64(&mut self) -> Result<f64, Error> {
        Ok(f64::from_le_bytes(self.array()?))
    }
    /// A count of items of at least `size` bytes each: never more than the bytes left can hold.
    fn count(&mut self, size: usize) -> Result<usize, Error> {
        let n = self.u32()? as usize;
        match n.checked_mul(size) {
            Some(b) if b <= self.0.len() => Ok(n),
            _ => Err(Error::Damaged("count")),
        }
    }
    fn aabb(&mut self) -> Result<Aabb, Error> {
        let mut v = [0f32; 6];
        for x in &mut v {
            *x = self.f64()? as f32;
        }
        Ok(Aabb {
            min: Vec3::new(v[0], v[1], v[2]),
            max: Vec3::new(v[3], v[4], v[5]),
        })
    }
    fn section(&mut self) -> Result<Section, Error> {
        Ok(Section {
            off: self.u64()?,
            len: self.u64()?,
            sum: self.u64()?,
        })
    }
}

#[derive(Clone, Copy)]
struct Section {
    off: u64,
    len: u64,
    sum: u64,
}

// bodies: positions from an origin and triangles

const Q16: u8 = 0;
const Q32: u8 = 1;
/// Positions kept as they are: not finite, or wider than the 32-bit grid.
const RAW: u8 = 2;

/// The step for `m` drawn at up to `scale` times its size: a power of two.
fn step_of(m: &SceneMesh, scale: f64) -> f64 {
    let mut limit = STEP / scale.max(1.0);
    for t in &m.triangles {
        let [a, b, c] = t.map(|i| {
            m.positions
                .get(i as usize)
                .map_or(Vec3::ZERO, |p| Vec3::from(*p))
                .as_dvec3()
        });
        let longest = (b - a).length().max((c - b).length()).max((a - c).length());
        let height = (b - a).cross(c - a).length() / longest;
        // a sliver below 10 um has no normal worth keeping; NaN fails the comparison too
        if height > 1.0e-5 {
            limit = limit.min(height / PER_HEIGHT);
        }
    }
    limit.max(MIN_STEP).log2().floor().exp2()
}

/// The shape of a mesh without its place, and the origin it is measured from.
#[allow(clippy::needless_range_loop)]
fn shape(m: &SceneMesh, scale: f64) -> (Vec<u8>, [f64; 3]) {
    let step = step_of(m, scale);
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut finite = true;
    for p in &m.positions {
        for k in 0..3 {
            let v = f64::from(p[k]);
            finite &= v.is_finite();
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    let span = (0..3).fold(0.0f64, |s, k| s.max((hi[k] - lo[k]) / step));
    let mode = if !finite {
        RAW
    } else if span <= f64::from(u16::MAX) {
        Q16
    } else if span <= f64::from(u32::MAX) {
        Q32
    } else {
        RAW
    };
    let origin = if mode == RAW || m.positions.is_empty() {
        [0.0; 3]
    } else {
        lo
    };
    let mut w = W::default();
    w.u8(mode);
    w.f64(step);
    w.u32(m.positions.len() as u32);
    w.u32(m.triangles.len() as u32);
    for p in &m.positions {
        for k in 0..3 {
            let q = ((f64::from(p[k]) - origin[k]) / step).round();
            match mode {
                Q16 => w.u16(q as u16),
                Q32 => w.u32(q as u32),
                _ => w.f32(p[k]),
            }
        }
    }
    let short = m.positions.len() <= 1 << 16;
    for i in m.triangles.iter().flatten() {
        if short {
            w.u16(*i as u16);
        } else {
            w.u32(*i);
        }
    }
    (w.0, origin)
}

struct Shape {
    mode: u8,
    step: f64,
    /// Grid numbers, or `f32` bits.
    pos: Vec<[u32; 3]>,
    tris: Vec<[u32; 3]>,
}

fn read_shape(r: &mut R) -> Result<Shape, Error> {
    let mode = r.u8()?;
    let width = match mode {
        Q16 => 6,
        Q32 | RAW => 12,
        _ => return Err(Error::Damaged("body kind")),
    };
    let step = r.f64()?;
    let nv = r.u32()? as usize;
    let nt = r.u32()? as usize;
    let short = nv <= 1 << 16;
    let need = nv
        .checked_mul(width)
        .and_then(|a| a.checked_add(nt.checked_mul(if short { 6 } else { 12 })?));
    if need.is_none_or(|n| n > r.0.len()) {
        return Err(Error::Damaged("body size"));
    }
    let mut pos = Vec::with_capacity(nv);
    for _ in 0..nv {
        let mut p = [0u32; 3];
        for v in &mut p {
            *v = if mode == Q16 { u32::from(r.u16()?) } else { r.u32()? };
        }
        pos.push(p);
    }
    let mut tris = Vec::with_capacity(nt);
    for _ in 0..nt {
        let mut t = [0u32; 3];
        for v in &mut t {
            *v = if short { u32::from(r.u16()?) } else { r.u32()? };
            if *v as usize >= nv {
                return Err(Error::Damaged("index"));
            }
        }
        tris.push(t);
    }
    Ok(Shape { mode, step, pos, tris })
}

fn place(s: &Shape, origin: [f64; 3], element: u32, tag: u32) -> SceneMesh {
    let positions: Vec<[f32; 3]> = s
        .pos
        .iter()
        .map(|p| {
            std::array::from_fn(|k| match s.mode {
                RAW => f32::from_bits(p[k]),
                _ => (origin[k] + f64::from(p[k]) * s.step) as f32,
            })
        })
        .collect();
    SceneMesh {
        element,
        tag,
        positions,
        triangles: s.tris.clone(),
    }
}

fn put_origin(w: &mut W, o: [f64; 3]) {
    o.into_iter().for_each(|v| w.f64(v));
}

fn read_origin(r: &mut R) -> Result<[f64; 3], Error> {
    Ok([r.f64()?, r.f64()?, r.f64()?])
}

// writing

#[derive(Clone, Copy)]
enum Item {
    Mesh(u32),
    Placed(u32, u32),
}

/// Interleaved bits of a cell, so that neighbours in space are neighbours in the file.
fn morton(c: Vec3) -> u64 {
    let axis = |v: f32| {
        let v = if v.is_finite() { (v / CELL).floor() as i64 } else { 0 };
        (v + (1 << 20)).clamp(0, (1 << 21) - 1) as u64
    };
    let spread = |v: u64| (0..21).fold(0u64, |s, i| s | ((v >> i) & 1) << (3 * i));
    spread(axis(c.x)) | spread(axis(c.y)) << 1 | spread(axis(c.z)) << 2
}

/// An element box: `(diagonal, category, box mesh data)`.
#[derive(Clone, Copy)]
struct Boxed {
    element: u32,
    tag: u32,
    cat: u8,
    b: Aabb,
}

fn put_boxes(w: &mut W, v: &[Boxed]) {
    w.u32(v.len() as u32);
    for x in v {
        w.u32(x.element);
        w.u32(x.tag);
        w.u8(x.cat);
        x.b.min.to_array().into_iter().chain(x.b.max.to_array()).for_each(|f| w.f32(f));
    }
}

fn read_boxes(bytes: &[u8]) -> Result<Vec<(u8, Arc<SceneMesh>)>, Error> {
    let mut r = R(bytes);
    let n = r.count(33)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let (element, tag, cat) = (r.u32()?, r.u32()?, r.u8()?);
        let mut v = [0f32; 6];
        for x in &mut v {
            *x = r.f32()?;
        }
        let b = Aabb {
            min: Vec3::new(v[0], v[1], v[2]),
            max: Vec3::new(v[3], v[4], v[5]),
        };
        out.push((cat, Arc::new(box_mesh(&b, element, tag))));
    }
    Ok(out)
}

/// `bytes` as the next section of `out`.
fn add(out: &mut Vec<u8>, bytes: &[u8]) -> Section {
    let s = Section {
        off: out.len() as u64,
        len: bytes.len() as u64,
        sum: sum64(bytes),
    };
    out.extend_from_slice(bytes);
    s
}

struct Written {
    bounds: Aabb,
    geo: Section,
    coarse: Section,
    tris: u32,
    items: u32,
}

/// The identity of each instanced group in the file: what it draws, not where it stands in the
/// list. Equal groups are told apart by their order among themselves.
fn group_ids(scene: &Scene) -> Vec<u64> {
    let mut used: HashMap<u64, u64> = HashMap::new();
    scene
        .instanced
        .iter()
        .map(|g| {
            let mut w = W::default();
            w.u64(g.key);
            w.u32(g.proto.element);
            w.u32(g.proto.tag);
            let id = sum64(&w.0);
            let n = used.entry(id).or_insert(0);
            *n += 1;
            id.wrapping_add(*n - 1)
        })
        .collect()
}

/// The largest stretch of any placement of a group.
fn scale_of(g: &Instanced) -> f64 {
    g.inst.iter().fold(1.0f32, |s, i| {
        let m = i.m;
        s.max(m.x_axis.truncate().length())
            .max(m.y_axis.truncate().length())
            .max(m.z_axis.truncate().length())
    }) as f64
}

struct Blob {
    geo: Vec<u8>,
    boxes: Vec<Boxed>,
    bounds: Aabb,
}

/// Self-contained geometry of `items`: what a chunk and the datum section hold.
fn blob(scene: &Scene, ids: &[u64], items: &[Item]) -> Blob {
    let cat_of = |i: usize| scene.cats.get(i).copied().unwrap_or(0);
    let mut bodies: Vec<Vec<u8>> = vec![];
    let mut seen: HashMap<Vec<u8>, u32> = HashMap::new();
    let (mut plain, mut placed) = (W::default(), W::default());
    let (mut n_plain, mut n_placed) = (0u32, 0u32);
    let mut bounds = Aabb::EMPTY;
    let mut boxes = vec![];
    for it in items {
        match *it {
            Item::Mesh(i) => {
                let m = &scene.meshes[i as usize];
                let (bytes, origin) = shape(m, 1.0);
                let body = *seen.entry(bytes).or_insert_with_key(|k| {
                    bodies.push(k.clone());
                    bodies.len() as u32 - 1
                });
                let cat = cat_of(i as usize);
                plain.u32(m.element);
                plain.u32(m.tag);
                plain.u8(cat);
                plain.u32(body);
                put_origin(&mut plain, origin);
                n_plain += 1;
                let b = scene.boxes()[i as usize];
                if !b.is_empty() {
                    bounds.union(&b);
                    boxes.push(Boxed { element: m.element, tag: m.tag, cat, b });
                }
            }
            Item::Placed(g, k) => {
                let grp = &scene.instanced[g as usize];
                let i = &grp.inst[k as usize];
                placed.u64(ids[g as usize]);
                placed.u32(i.element);
                // affine: the last row is (0, 0, 0, 1)
                for col in i.m.to_cols_array_2d() {
                    col[..3].iter().for_each(|v| placed.f32(*v));
                }
                n_placed += 1;
                let b = grp.world_bounds(i);
                if !b.is_empty() {
                    bounds.union(&b);
                    let cat = cat_of(scene.meshes.len() + g as usize);
                    boxes.push(Boxed { element: i.element, tag: grp.proto.tag, cat, b });
                }
            }
        }
    }
    let mut geo = W::default();
    geo.u32(bodies.len() as u32);
    bodies.iter().for_each(|b| geo.0.extend_from_slice(b));
    geo.u32(n_plain);
    geo.0.extend_from_slice(&plain.0);
    geo.u32(n_placed);
    geo.0.extend_from_slice(&placed.0);
    Blob { geo: geo.0, boxes, bounds }
}

/// The whole view file of `scene`; `key` names the content it was made from. The same scene
/// gives the same bytes, and an edit changes only the chunk that holds the edited body.
pub fn encode(scene: &Scene, key: u64) -> Vec<u8> {
    encode_with(scene, key, OVERVIEW, &[], &mut |_, _| true).unwrap_or_default()
}

/// [`encode`] with bytes of the caller's own that describe the same scene.
pub fn encode_extra(scene: &Scene, key: u64, extra: &[u8]) -> Vec<u8> {
    encode_with(scene, key, OVERVIEW, extra, &mut |_, _| true).unwrap_or_default()
}

/// [`encode_extra`] that says how many of the bodies are written; `None` once `go` says stop.
pub fn encode_watched(
    scene: &Scene,
    key: u64,
    extra: &[u8],
    go: &mut dyn FnMut(usize, usize) -> bool,
) -> Option<Vec<u8>> {
    encode_with(scene, key, OVERVIEW, extra, go)
}

fn encode_with(
    scene: &Scene,
    key: u64,
    overview_limit: usize,
    extra: &[u8],
    go: &mut dyn FnMut(usize, usize) -> bool,
) -> Option<Vec<u8>> {
    let cat_of = |i: usize| scene.cats.get(i).copied().unwrap_or(0);
    let meshes = scene.meshes.len();
    let ids = group_ids(scene);
    let mut cells: BTreeMap<u64, Vec<Item>> = BTreeMap::new();
    let mut datums = vec![];
    for (i, b) in scene.boxes().iter().enumerate() {
        let c = if b.is_empty() { Vec3::ZERO } else { (b.min + b.max) * 0.5 };
        let item = Item::Mesh(i as u32);
        if is_datum(scene.meshes[i].tag) {
            datums.push(item);
        } else {
            cells.entry(morton(c)).or_default().push(item);
        }
    }
    for (g, grp) in scene.instanced.iter().enumerate() {
        for (k, i) in grp.inst.iter().enumerate() {
            let b = grp.world_bounds(i);
            let c = if b.is_empty() { Vec3::ZERO } else { (b.min + b.max) * 0.5 };
            let item = Item::Placed(g as u32, k as u32);
            if is_datum(grp.proto.tag) {
                datums.push(item);
            } else {
                cells.entry(morton(c)).or_default().push(item);
            }
        }
    }
    let tris_of = |it: &Item| match *it {
        Item::Mesh(i) => scene.meshes[i as usize].triangles.len(),
        Item::Placed(g, _) => scene.instanced[g as usize].proto.triangles.len(),
    };
    let mut out = vec![0u8; HEADER];
    let mut written = vec![];
    let mut all: Vec<Boxed> = vec![];
    let total: usize = cells.values().map(Vec::len).sum();
    let mut done = 0;
    for items in cells.values() {
        let mut from = 0;
        while from < items.len() {
            let (mut to, mut tris) = (from, 0usize);
            while to < items.len() && (to == from || tris + tris_of(&items[to]) <= CHUNK_TRIS) {
                tris += tris_of(&items[to]);
                to += 1;
            }
            let b = blob(scene, &ids, &items[from..to]);
            let mut coarse = W::default();
            put_boxes(&mut coarse, &b.boxes);
            all.extend_from_slice(&b.boxes);
            written.push(Written {
                bounds: b.bounds,
                geo: add(&mut out, &b.geo),
                coarse: add(&mut out, &coarse.0),
                tris: tris as u32,
                items: (to - from) as u32,
            });
            done += to - from;
            from = to;
            if !go(done, total) {
                return None;
            }
        }
    }
    let datum_geo = blob(scene, &ids, &datums).geo;
    let datums = add(&mut out, &datum_geo);

    let mut p = W::default();
    p.u32(scene.instanced.len() as u32);
    for (g, grp) in scene.instanced.iter().enumerate() {
        p.u64(ids[g]);
        p.u64(grp.key);
        p.u8(cat_of(meshes + g));
        p.u8(u8::from(grp.own));
        p.f32(grp.approx);
        p.u32(grp.screen.len() as u32);
        grp.screen.iter().for_each(|v| p.f32(*v));
        p.u32(1 + grp.lods.len() as u32);
        let levels = std::iter::once((&grp.proto, 0.0)).chain(grp.lods.iter().map(|(m, e)| (m, *e)));
        let scale = scale_of(grp);
        for (m, err) in levels {
            p.f32(err);
            p.u32(m.element);
            p.u32(m.tag);
            let (bytes, origin) = shape(m, scale);
            put_origin(&mut p, origin);
            p.0.extend_from_slice(&bytes);
        }
    }
    let protos = add(&mut out, &p.0);

    let diag = |x: &Boxed| (x.b.max - x.b.min).length_squared();
    all.sort_by(|a, b| diag(b).total_cmp(&diag(a)).then(a.element.cmp(&b.element)));
    let left_out = all.len().saturating_sub(overview_limit);
    all.truncate(overview_limit);
    let mut o = W::default();
    put_boxes(&mut o, &all);
    let overview = add(&mut out, &o.0);

    let extra = add(&mut out, extra);
    let mut d = W::default();
    d.u8(u8::from(!scene.cats.is_empty()));
    d.u8(u8::from(scene.focus.is_some()));
    d.aabb(&scene.focus.unwrap_or(Aabb::EMPTY));
    d.section(protos);
    d.section(overview);
    d.section(datums);
    d.section(extra);
    d.u32(left_out as u32);
    d.u32(written.len() as u32);
    for c in &written {
        d.aabb(&c.bounds);
        d.section(c.geo);
        d.section(c.coarse);
        d.u32(c.tris);
        d.u32(c.items);
    }
    let dir = add(&mut out, &d.0);

    let mut h = W::default();
    h.0.extend_from_slice(MAGIC);
    h.u32(FORMAT);
    h.u32(0);
    h.u64(key);
    h.section(dir);
    h.u64(out.len() as u64);
    let sum = sum64(&h.0);
    h.u64(sum);
    out[..HEADER].copy_from_slice(&h.0);
    Some(out)
}

// reading

pub struct ChunkInfo {
    pub bounds: Aabb,
    pub tris: u32,
    pub items: u32,
    geo: Section,
    coarse: Section,
}

impl ChunkInfo {
    /// Equal stamps mean equal geometry.
    pub fn stamp(&self) -> u64 {
        self.geo.sum
    }

    /// Estimate of the decoded size, bytes.
    pub fn bytes(&self) -> u64 {
        u64::from(self.tris) * 36 + u64::from(self.items) * 96
    }
}

struct Group {
    id: u64,
    key: u64,
    cat: u8,
    own: bool,
    approx: f32,
    screen: Vec<f32>,
    /// Exact mesh first, then coarse levels with their error.
    levels: Vec<(Arc<SceneMesh>, f32)>,
}

/// One chunk, decoded.
pub struct Chunk {
    /// (category, mesh).
    meshes: Vec<(u8, Arc<SceneMesh>)>,
    /// (group number, placement).
    insts: Vec<(u32, Inst)>,
}

/// Element boxes: (category, box).
pub type Boxes = Vec<(u8, Arc<SceneMesh>)>;

pub struct ViewFile<S: ReadAt> {
    src: S,
    size: u64,
    key: u64,
    has_cats: bool,
    focus: Option<Aabb>,
    groups: Vec<Group>,
    overview: Section,
    /// Group identity to group number.
    by_id: HashMap<u64, u32>,
    /// Axes and reference planes: part of every picture.
    datums: Chunk,
    extra: Section,
    /// Element boxes the overview had no room for; they appear with their chunks.
    pub left_out: u32,
    pub chunks: Vec<ChunkInfo>,
}

fn section<S: ReadAt>(src: &S, size: u64, s: Section) -> Result<Vec<u8>, Error> {
    let end = s.off.checked_add(s.len).ok_or(Error::Damaged("section"))?;
    if end > size {
        return Err(Error::Damaged("section"));
    }
    let len = usize::try_from(s.len).map_err(|_| Error::Damaged("section"))?;
    let bytes = src.read_at(s.off, len)?;
    if sum64(&bytes) != s.sum {
        return Err(Error::Damaged("checksum"));
    }
    Ok(bytes)
}

fn read_groups(bytes: &[u8]) -> Result<Vec<Group>, Error> {
    let mut r = R(bytes);
    let n = r.count(30)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let (id, key, cat, own, approx) = (r.u64()?, r.u64()?, r.u8()?, r.u8()? != 0, r.f32()?);
        let ns = r.count(4)?;
        let mut screen = Vec::with_capacity(ns);
        for _ in 0..ns {
            screen.push(r.f32()?);
        }
        let nl = r.count(53)?;
        let mut levels = Vec::with_capacity(nl);
        for _ in 0..nl {
            let (err, element, tag) = (r.f32()?, r.u32()?, r.u32()?);
            let origin = read_origin(&mut r)?;
            let s = read_shape(&mut r)?;
            levels.push((Arc::new(place(&s, origin, element, tag)), err));
        }
        if levels.is_empty() {
            return Err(Error::Damaged("group without a mesh"));
        }
        out.push(Group { id, key, cat, own, approx, screen, levels });
    }
    Ok(out)
}

impl<S: ReadAt> ViewFile<S> {
    /// Reads header, directory and prototypes; `key` `None` takes any content.
    pub fn open(src: S, key: Option<u64>) -> Result<Self, Error> {
        let size = src.size()?;
        if size < HEADER as u64 {
            return Err(Error::Format);
        }
        let head = src.read_at(0, HEADER)?;
        let mut r = R(&head);
        if r.take(8)? != MAGIC || r.u32()? != FORMAT {
            return Err(Error::Format);
        }
        r.u32()?;
        let made_from = r.u64()?;
        let dir = r.section()?;
        let file_len = r.u64()?;
        if r.u64()? != sum64(&head[..HEADER - 8]) || file_len != size {
            return Err(Error::Damaged("header"));
        }
        if key.is_some_and(|k| k != made_from) {
            return Err(Error::Key);
        }
        let dir = section(&src, size, dir)?;
        let mut r = R(&dir);
        let has_cats = r.u8()? != 0;
        let has_focus = r.u8()? != 0;
        let focus = r.aabb()?;
        let protos = r.section()?;
        let overview = r.section()?;
        let datums = r.section()?;
        let extra = r.section()?;
        let left_out = r.u32()?;
        let n = r.count(104)?;
        let mut chunks = Vec::with_capacity(n);
        for _ in 0..n {
            chunks.push(ChunkInfo {
                bounds: r.aabb()?,
                geo: r.section()?,
                coarse: r.section()?,
                tris: r.u32()?,
                items: r.u32()?,
            });
        }
        let groups = read_groups(&section(&src, size, protos)?)?;
        let by_id = groups.iter().enumerate().map(|(i, g)| (g.id, i as u32)).collect();
        let datums = read_chunk(&section(&src, size, datums)?, &by_id)?;
        Ok(Self {
            src,
            size,
            key: made_from,
            has_cats,
            focus: has_focus.then_some(focus),
            groups,
            overview,
            by_id,
            datums,
            extra,
            left_out,
            chunks,
        })
    }

    /// The bytes [`encode_extra`] was given.
    pub fn extra(&self) -> Result<Vec<u8>, Error> {
        section(&self.src, self.size, self.extra)
    }

    /// The key the file was written with.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// What every picture holds: axes and reference planes.
    pub fn base(&self) -> Scene {
        self.assemble(&[], &[], true)
    }

    /// Chunk `i` alone, as a scene of its own.
    pub fn part(&self, i: usize) -> Result<Scene, Error> {
        let c = self.chunk(i)?;
        Ok(self.assemble(&[&c], &[], false))
    }

    pub fn chunk(&self, i: usize) -> Result<Chunk, Error> {
        let info = self.chunks.get(i).ok_or(Error::Damaged("chunk number"))?;
        read_chunk(&section(&self.src, self.size, info.geo)?, &self.by_id)
    }

    /// The element boxes of chunk `i`.
    pub fn boxes(&self, i: usize) -> Result<Boxes, Error> {
        let info = self.chunks.get(i).ok_or(Error::Damaged("chunk number"))?;
        read_boxes(&section(&self.src, self.size, info.coarse)?)
    }

    /// The first picture: boxes of the largest elements, element numbers kept.
    pub fn overview(&self) -> Result<Scene, Error> {
        let b = read_boxes(&section(&self.src, self.size, self.overview)?)?;
        Ok(self.assemble(&[], &[&b], true))
    }

    /// Everything, in element order.
    pub fn load_all(&self) -> Result<Scene, Error> {
        let all = (0..self.chunks.len()).map(|i| self.chunk(i)).collect::<Result<Vec<_>, _>>()?;
        Ok(self.assemble(&all.iter().collect::<Vec<_>>(), &[], true))
    }

    /// [`Self::load_all`] that says how many chunks are read; `None` once `go` says stop.
    pub fn load_watched(&self, go: &mut dyn FnMut(usize, usize) -> bool) -> Result<Option<Scene>, Error> {
        let n = self.chunks.len();
        let mut all = Vec::with_capacity(n);
        for i in 0..n {
            all.push(self.chunk(i)?);
            if !go(i + 1, n) {
                return Ok(None);
            }
        }
        Ok(Some(self.assemble(&all.iter().collect::<Vec<_>>(), &[], true)))
    }

    /// Triangles of all chunks: what [`Self::load_all`] has to bring in.
    pub fn triangles(&self) -> u64 {
        self.chunks.iter().map(|c| u64::from(c.tris)).sum()
    }

    fn assemble(&self, chunks: &[&Chunk], boxes: &[&Boxes], datums: bool) -> Scene {
        let chunks: Vec<&Chunk> = chunks.iter().copied().chain(datums.then_some(&self.datums)).collect();
        let mut meshes: Vec<&(u8, Arc<SceneMesh>)> = chunks.iter().flat_map(|c| &c.meshes).collect();
        meshes.sort_by_key(|m| (m.1.element, m.1.tag));
        let mut cats: Vec<u8> = meshes.iter().map(|m| m.0).collect();
        let mut out: Vec<Arc<SceneMesh>> = meshes.iter().map(|m| m.1.clone()).collect();
        for (cat, m) in boxes.iter().flat_map(|b| b.iter()) {
            cats.push(*cat);
            out.push(m.clone());
        }
        let mut placed: Vec<Vec<Inst>> = vec![vec![]; self.groups.len()];
        for (g, i) in chunks.iter().flat_map(|c| &c.insts) {
            placed[*g as usize].push(*i);
        }
        let mut inst = vec![];
        for (g, mut v) in self.groups.iter().zip(placed) {
            if v.is_empty() {
                continue;
            }
            v.sort_by_key(|i| i.element);
            let mut grp = Instanced::new(g.key, g.levels[0].0.clone(), v)
                .with_approx(g.approx)
                .with_lods(g.levels[1..].to_vec())
                .with_screen(g.screen.clone());
            grp.own = g.own;
            cats.push(g.cat);
            inst.push(grp);
        }
        let mut scene = Scene::shared(out).with_instanced(inst);
        if self.has_cats {
            scene = scene.with_cats(cats);
        }
        if self.focus.is_some() {
            scene.focus = self.focus;
        }
        scene
    }
}

fn read_chunk(bytes: &[u8], by_id: &HashMap<u64, u32>) -> Result<Chunk, Error> {
    let mut r = R(bytes);
    let n = r.count(17)?;
    let mut bodies = Vec::with_capacity(n);
    for _ in 0..n {
        bodies.push(read_shape(&mut r)?);
    }
    let n = r.count(37)?;
    let mut meshes = Vec::with_capacity(n);
    for _ in 0..n {
        let (element, tag, cat) = (r.u32()?, r.u32()?, r.u8()?);
        let body = r.u32()? as usize;
        let origin = read_origin(&mut r)?;
        let s = bodies.get(body).ok_or(Error::Damaged("body number"))?;
        meshes.push((cat, Arc::new(place(s, origin, element, tag))));
    }
    let n = r.count(60)?;
    let mut insts = Vec::with_capacity(n);
    for _ in 0..n {
        let (id, element) = (r.u64()?, r.u32()?);
        let g = *by_id.get(&id).ok_or(Error::Damaged("group"))?;
        let mut c = [Vec4::ZERO, Vec4::ZERO, Vec4::ZERO, Vec4::W];
        for col in &mut c {
            col.x = r.f32()?;
            col.y = r.f32()?;
            col.z = r.f32()?;
        }
        let m = Mat4::from_cols(c[0], c[1], c[2], c[3]);
        insts.push((g, Inst { m, element }));
    }
    Ok(Chunk { meshes, insts })
}

/// Loads a view file by view within a memory budget. A chunk that is not loaded is drawn by the
/// boxes of its elements, so no element is ever missing from the picture.
pub struct Loader<S: ReadAt> {
    pub file: ViewFile<S>,
    budget: u64,
    loaded: BTreeMap<usize, Chunk>,
    boxes: BTreeMap<usize, Boxes>,
}

impl<S: ReadAt> Loader<S> {
    pub fn new(file: ViewFile<S>, budget: u64) -> Self {
        Self {
            file,
            budget,
            loaded: BTreeMap::new(),
            boxes: BTreeMap::new(),
        }
    }

    /// The chunks the budget holds for this camera: what covers most of the screen first, then
    /// what is out of sight.
    pub fn plan(&self, view_proj: &Mat4, px: (f32, f32)) -> Vec<usize> {
        let mut order: Vec<(f32, usize)> = self
            .file
            .chunks
            .iter()
            .enumerate()
            .map(|(i, c)| (screen_size(view_proj, &c.bounds, px).unwrap_or(-1.0), i))
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut used = 0;
        let mut out = vec![];
        for (_, i) in order {
            let b = self.file.chunks[i].bytes();
            if used + b <= self.budget {
                used += b;
                out.push(i);
            }
        }
        out
    }

    /// Drops what left the plan and reads up to `most` missing chunks; `true`: more to read.
    pub fn step(&mut self, view_proj: &Mat4, px: (f32, f32), most: usize) -> Result<bool, Error> {
        let plan = self.plan(view_proj, px);
        let keep: std::collections::BTreeSet<usize> = plan.iter().copied().collect();
        self.loaded.retain(|i, _| keep.contains(i));
        let mut read = 0;
        let mut more = false;
        for i in plan {
            if self.loaded.contains_key(&i) {
                continue;
            }
            if read == most {
                more = true;
                break;
            }
            let c = self.file.chunk(i)?;
            self.loaded.insert(i, c);
            self.boxes.remove(&i);
            read += 1;
        }
        Ok(more)
    }

    pub fn loaded_bytes(&self) -> u64 {
        self.loaded.keys().map(|&i| self.file.chunks[i].bytes()).sum()
    }

    pub fn scene(&mut self) -> Result<Scene, Error> {
        for i in 0..self.file.chunks.len() {
            if !self.loaded.contains_key(&i) && !self.boxes.contains_key(&i) {
                let b = self.file.boxes(i)?;
                self.boxes.insert(i, b);
            }
        }
        let chunks: Vec<&Chunk> = self.loaded.values().collect();
        let boxes: Vec<&Boxes> = self.boxes.values().collect();
        Ok(self.file.assemble(&chunks, &boxes, true))
    }
}

#[cfg(test)]
mod tests;
