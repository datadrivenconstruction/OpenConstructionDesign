// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Solids, regions and bodies of DWG / DXF drawings: the modeler data stored inside them (text
//! or tagged binary) becomes a triangle mesh and plan lines. A body is either read whole and
//! checked (closed, outward, every loop on its surface) or refused with the reason.

mod brep;
pub(crate) mod record;
mod scene;
#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;
mod token;

use std::collections::hash_map::DefaultHasher;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use crate::job::{Progress, CANCELLED};
use crate::step::math::{cross, dist, dot, sub, unit, V};
use crate::step::p21::P;
use crate::step::topo;

pub(crate) use scene::scene;
pub(crate) use token::is_binary;

/// Largest modeler data of one body, bytes.
pub(crate) const MAX_DATA: usize = 64 << 20;
/// Chord error of the triangles as a share of the size of the body.
const CHORD: f64 = 2.5e-3;
/// Faces meeting at a larger angle show their common edge in plan (cosine of 30°).
const CREASE: f64 = 0.866_025_403_784_438_6;

/// One read object: triangles in drawing units, counter-clockwise from outside.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Body {
    pub pos: Vec<V>,
    pub tri: Vec<[u32; 3]>,
    /// The faces enclose a volume; a region or sheet does not.
    pub closed: bool,
}

/// Reads the bodies of one object. The error names what could not be read.
pub(crate) fn read(data: &[u8]) -> Result<Body, String> {
    read_ctl(data, None)
}

fn read_ctl(data: &[u8], stop: Option<&Progress>) -> Result<Body, String> {
    #[cfg(test)]
    MESHED.with(|n| n.set(n.get() + 1));
    if data.len() > MAX_DATA {
        return Err("modeler data too large".into());
    }
    let recs = if is_binary(data) {
        token::sab(data)?
    } else {
        token::sat(&String::from_utf8_lossy(data))?
    };
    let mut conv = brep::Conv::new(&recs)?;
    let solids = conv.bodies()?;
    let mut tess = topo::Tess::new(&conv.st, stop);
    tess.set_units(conv.size * CHORD, 1.0);
    tess.strict = true;
    let mut out = Body { closed: true, ..Body::default() };
    let eps = conv.tol * 1e-4;
    for s in solids {
        let mesh = tess.solid(s.id);
        if tess.cancelled {
            return Err(CANCELLED.into());
        }
        if let Some(why) = tess.skipped.keys().next() {
            return Err(format!("{}{why}", failed_surface(&conv.st, s.id, &mesh)));
        }
        let (pos, mut tri) = weld(&mesh.pos, &mesh.tri, eps);
        let pos: Vec<V> = pos.into_iter().map(|p| s.place.apply(p)).collect();
        if pos.iter().flatten().any(|c| !c.is_finite()) {
            return Err("body with a point that is not finite".into());
        }
        if s.place.det() < 0.0 {
            tri.iter_mut().for_each(|t| t.swap(1, 2));
        }
        if tri.is_empty() {
            return Err("body without faces".into());
        }
        if closed(&tri) {
            if volume(&pos, &tri) <= 0.0 {
                return Err("body turned inside out".into());
            }
        } else if s.sheet {
            out.closed = false;
        } else {
            return Err("faces do not close the body".into());
        }
        let base = out.pos.len() as u32;
        out.pos.extend(pos);
        out.tri.extend(tri.into_iter().map(|t| t.map(|i| i + base)));
    }
    Ok(out)
}

/// `cylinder: ` for the first face without triangles, so the report tells which surface failed.
fn failed_surface(st: &crate::step::p21::Store, solid: u64, mesh: &topo::Mesh) -> String {
    let mut fs = vec![];
    for (s, f) in topo::shells(st, solid) {
        topo::faces(st, s, f, &mut fs, 0);
    }
    let done: std::collections::HashSet<u64> = mesh.faces.iter().map(|f| f.0).collect();
    fs.iter()
        .find(|f| !done.contains(&f.0))
        .and_then(|f| st.rec(f.0, "ADVANCED_FACE")?.get(2).and_then(P::id))
        .map(|s| match st.kind(s) {
            Some("PLANE") => "surface plane: ",
            Some("CYLINDRICAL_SURFACE") => "surface cylinder: ",
            Some("CONICAL_SURFACE") => "surface cone: ",
            Some("SPHERICAL_SURFACE") => "surface sphere: ",
            Some("TOROIDAL_SURFACE") => "surface torus: ",
            _ => "surface spline: ",
        })
        .unwrap_or("")
        .to_string()
}

/// Joins points closer than `eps` (the two sides of a seam differ in the last bits).
fn weld(pos: &[V], tri: &[[u32; 3]], eps: f64) -> (Vec<V>, Vec<[u32; 3]>) {
    let cell = |p: V| p.map(|c| (c / (2.0 * eps)).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut out: Vec<V> = vec![];
    let mut map = Vec::with_capacity(pos.len());
    for &p in pos {
        let c = cell(p);
        let mut hit = None;
        'near: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let k = [c[0].saturating_add(dx), c[1].saturating_add(dy), c[2].saturating_add(dz)];
                    let same = |i: &&u32| dist(out[**i as usize], p) <= eps;
                    if let Some(&i) = grid.get(&k).and_then(|v| v.iter().find(same)) {
                        hit = Some(i);
                        break 'near;
                    }
                }
            }
        }
        map.push(hit.unwrap_or_else(|| {
            let i = out.len() as u32;
            out.push(p);
            grid.entry(c).or_default().push(i);
            i
        }));
    }
    let tri = tri
        .iter()
        .map(|t| t.map(|i| map[i as usize]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
    (out, tri)
}

/// Every edge is used as often in one direction as in the other.
fn closed(tri: &[[u32; 3]]) -> bool {
    let mut n: HashMap<(u32, u32), i64> = HashMap::new();
    for t in tri {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if a < b {
                *n.entry((a, b)).or_default() += 1;
            } else {
                *n.entry((b, a)).or_default() -= 1;
            }
        }
    }
    n.values().all(|v| *v == 0)
}

pub(crate) fn volume(pos: &[V], tri: &[[u32; 3]]) -> f64 {
    let Some(&o) = pos.first() else { return 0.0 };
    tri.iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| sub(pos[i as usize], o));
            dot(a, cross(b, c)) / 6.0
        })
        .sum()
}

/// Points of a plan polyline and whether it closes.
pub(crate) type Chain = (Vec<[f64; 2]>, bool);

impl Body {
    /// The edges seen from above: borders, creases and outlines, each once, joined to polylines.
    pub fn plan(&self) -> Vec<Chain> {
        let normal = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| self.pos[i as usize]);
            unit(cross(sub(b, a), sub(c, a))).unwrap_or([0.0; 3])
        };
        // the flat triangles of an upright round wall lean a little
        let facing = |n: V| if n[2] > 0.02 { 1 } else if n[2] < -0.02 { -1 } else { 0 };
        let mut by: HashMap<(u32, u32), Vec<V>> = HashMap::new();
        for t in &self.tri {
            let n = normal(t);
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                by.entry((a.min(b), a.max(b))).or_default().push(n);
            }
        }
        let mut lo = [f64::MAX; 2];
        let mut hi = [f64::MIN; 2];
        for p in &self.pos {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let eps = ((hi[0] - lo[0]).max(hi[1] - lo[1]) * 1e-6).max(1e-12);
        // plan points by rounded position; edges above each other fall together
        let mut ids: HashMap<[i64; 2], usize> = HashMap::new();
        let mut pts: Vec<[f64; 2]> = vec![];
        let mut id = |p: V| {
            let k = [((p[0] - lo[0]) / eps).round() as i64, ((p[1] - lo[1]) / eps).round() as i64];
            *ids.entry(k).or_insert_with(|| {
                pts.push([p[0], p[1]]);
                pts.len() - 1
            })
        };
        let mut edges: Vec<(u32, u32)> = by
            .iter()
            .filter(|(_, n)| match n.as_slice() {
                [a, b] => dot(*a, *b) < CREASE || facing(*a) != facing(*b),
                _ => true,
            })
            .map(|(e, _)| *e)
            .collect();
        edges.sort_unstable();
        let mut flat: Vec<(usize, usize)> = edges
            .into_iter()
            .map(|(a, b)| (id(self.pos[a as usize]), id(self.pos[b as usize])))
            .filter(|(a, b)| a != b)
            .map(|(a, b)| (a.min(b), a.max(b)))
            .collect();
        flat.sort_unstable();
        flat.dedup();
        chains(&pts, &flat)
    }

    /// Corners of the space the body takes.
    #[cfg(test)]
    pub fn bbox(&self) -> (V, V) {
        self.pos.iter().fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), p| {
            ([0, 1, 2].map(|k| lo[k].min(p[k])), [0, 1, 2].map(|k| hi[k].max(p[k])))
        })
    }
}

/// Joins segments through points where exactly two meet.
fn chains(pts: &[[f64; 2]], seg: &[(usize, usize)]) -> Vec<Chain> {
    let mut at: Vec<Vec<usize>> = vec![vec![]; pts.len()];
    for (k, (a, b)) in seg.iter().enumerate() {
        at[*a].push(k);
        at[*b].push(k);
    }
    let mut used = vec![false; seg.len()];
    let mut out = vec![];
    // open runs start at their ends, what is left are rings
    let ends = (0..seg.len()).flat_map(|k| [(k, seg[k].0), (k, seg[k].1)]).filter(|(_, p)| at[*p].len() != 2);
    let rings = (0..seg.len()).map(|k| (k, seg[k].0));
    for (k, from) in ends.chain(rings) {
        if used[k] {
            continue;
        }
        let (mut k, mut p) = (k, from);
        let mut run = vec![p];
        loop {
            used[k] = true;
            p = if seg[k].0 == p { seg[k].1 } else { seg[k].0 };
            if p == from {
                break;
            }
            run.push(p);
            if at[p].len() != 2 {
                break;
            }
            match at[p].iter().find(|n| !used[**n]) {
                Some(n) => k = *n,
                None => break,
            }
        }
        out.push((run.iter().map(|i| pts[*i]).collect(), p == from));
    }
    out
}

type Read = Result<Arc<Body>, String>;
type Key = (u64, usize);

/// Triangles the memory of read bodies may hold; it starts anew beyond.
const KEEP: usize = if cfg!(test) { 5_000 } else { 1_000_000 };
/// Triangles the different bodies of one drawing may hold together.
const MAX_DRAWING: usize = 8_000_000;

#[derive(Default)]
struct Memory {
    tri: usize,
    by: HashMap<Key, Read>,
    /// Bodies a running import holds, see [`Solids`].
    held: Vec<Weak<HashMap<Key, Read>>>,
}

static MEMORY: LazyLock<Mutex<Memory>> = LazyLock::new(Mutex::default);

/// All bodies of one drawing, read ahead by a job. While this lives every look at one of them
/// finds it ready, however large the drawing is.
#[derive(Clone, Debug, Default)]
pub struct Solids(#[allow(dead_code)] Arc<HashMap<Key, Read>>);

impl Solids {
    /// Reads the data of `n` records; `c` counts them and carries the cancel.
    pub(crate) fn read(data: impl Iterator<Item = Vec<u8>>, n: usize, c: &Progress) -> Result<Solids, String> {
        c.set_total(n as u64);
        let stop = c.child();
        let (mut by, mut tri): (HashMap<Key, Read>, usize) = (HashMap::new(), 0);
        for (k, d) in data.enumerate() {
            c.set(k as u64);
            if let Entry::Vacant(e) = by.entry(key(&d)) {
                let r = if tri < MAX_DRAWING {
                    known(e.key()).unwrap_or_else(|| read_ctl(&d, Some(&stop)).map(Arc::new))
                } else {
                    Err("too many triangles in one drawing".into())
                };
                tri += r.as_ref().map_or(0, |b| b.tri.len());
                e.insert(r);
            }
            if c.is_cancelled() {
                return Err(CANCELLED.into());
            }
        }
        c.set(n as u64);
        let all = Arc::new(by);
        if let Ok(mut m) = MEMORY.lock() {
            m.held.retain(|w| w.strong_count() > 0);
            m.held.push(Arc::downgrade(&all));
        }
        Ok(Solids(all))
    }
}

fn key(data: &[u8]) -> Key {
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    (h.finish(), data.len())
}

fn known(k: &Key) -> Option<Read> {
    let m = MEMORY.lock().ok()?;
    let held = || m.held.iter().filter_map(Weak::upgrade).find_map(|h| h.get(k).cloned());
    m.by.get(k).cloned().or_else(held)
}

/// Like [`read`], remembering the result: one import asks for the same body several times
/// (report, plan, 3D, every insert of a block).
pub(crate) fn read_once(data: &[u8]) -> Read {
    let key = key(data);
    if let Some(r) = known(&key) {
        return r;
    }
    let r = read(data).map(Arc::new);
    if let Ok(mut m) = MEMORY.lock() {
        let n = r.as_ref().map_or(0, |b| b.tri.len());
        if m.tri + n > KEEP || m.by.len() >= 50_000 {
            m.by.clear();
            m.tri = 0;
        }
        m.tri += n;
        m.by.insert(key, r.clone());
    }
    r
}

#[cfg(test)]
thread_local! {
    /// Bodies meshed on this thread.
    pub(crate) static MESHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
