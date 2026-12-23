// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Free-form mesh body of a family (`mesh <name> data(...)`): imported or converted geometry.
//!
//! Stored inline in the family text so a family stays one self-contained record. Encoding:
//! positions quantised to 1 µm (version 1 files: 0.1 mm, still read) and delta-coded, indices delta-coded, both as zigzag varints,
//! then zlib and URL-safe base64 without padding. A 2 000-triangle chair is ~12 kB of text.

use crate::math::{v3, V3};
use base64::Engine;

/// Quantum of stored coordinates, m (format version 2).
pub const QUANTUM: f64 = 1e-6;
/// Quantum of version 1 files.
const QUANTUM_V1: f64 = 1e-4;
const VERSION: u8 = 2;
/// Distance under which `welded` and the closed-mesh checks treat vertices as one, m.
pub const WELD: f64 = 1e-4;
/// Upper bound on decoded size: refuses corrupt or hostile data before allocating.
const MAX_VERTS: usize = 4_000_000;

#[derive(Clone, Debug, PartialEq)]
pub struct MeshBody {
    /// Coordinates from the insertion point, m (x right, y depth, z up).
    pub pos: Vec<V3>,
    pub tris: Vec<[u32; 3]>,
}

fn put(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn zig(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzig(v: u64) -> i64 {
    (v >> 1) as i64 ^ -((v & 1) as i64)
}

struct Rd<'a> {
    b: &'a [u8],
    at: usize,
}

impl Rd<'_> {
    fn get(&mut self) -> Result<u64, String> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self.b.get(self.at).ok_or("mesh data ends early")?;
            self.at += 1;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err("mesh data: varint too long".into())
    }
}

/// A thickened crease reaches at most this many thicknesses from its vertex.
const MITRE: f64 = 4.0;

impl MeshBody {
    /// Drops degenerate and out-of-range triangles; positions must be finite.
    pub fn new(pos: Vec<V3>, tris: Vec<[u32; 3]>) -> Result<MeshBody, String> {
        if pos.iter().any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite())) {
            return Err("mesh has a non-finite coordinate".into());
        }
        let n = pos.len() as u32;
        let tris: Vec<[u32; 3]> = tris
            .into_iter()
            .filter(|t| t.iter().all(|&i| i < n) && t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
            .collect();
        if tris.is_empty() {
            return Err("mesh has no triangles".into());
        }
        Ok(MeshBody { pos, tris })
    }

    pub fn bbox(&self) -> [V3; 2] {
        let mut b = [v3(f64::MAX, f64::MAX, f64::MAX), v3(f64::MIN, f64::MIN, f64::MIN)];
        for p in &self.pos {
            b[0] = v3(b[0].x.min(p.x), b[0].y.min(p.y), b[0].z.min(p.z));
            b[1] = v3(b[1].x.max(p.x), b[1].y.max(p.y), b[1].z.max(p.z));
        }
        b
    }

    /// Every edge shared by exactly two triangles in opposite directions: the mesh bounds a volume.
    pub fn closed(&self) -> bool {
        let mut e: std::collections::HashMap<(u32, u32), i32> = std::collections::HashMap::new();
        for t in &self.tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let key = (a.min(b), a.max(b));
                *e.entry(key).or_default() += if a < b { 1 } else { -1 };
            }
        }
        e.values().all(|&c| c == 0) && !e.is_empty()
    }

    pub fn encode(&self) -> String {
        self.write(VERSION, QUANTUM)
    }

    /// The version 1 text (0.1 mm): for files that older builds must read, and for size checks.
    #[doc(hidden)]
    pub fn encode_v1(&self) -> String {
        self.write(1, QUANTUM_V1)
    }

    fn write(&self, version: u8, quantum: f64) -> String {
        let mut raw = vec![version];
        put(&mut raw, self.pos.len() as u64);
        put(&mut raw, self.tris.len() as u64);
        let mut prev = [0i64; 3];
        for p in &self.pos {
            let q = [p.x, p.y, p.z].map(|c| (c / quantum).round() as i64);
            for k in 0..3 {
                put(&mut raw, zig(q[k] - prev[k]));
            }
            prev = q;
        }
        let mut last = 0i64;
        for t in &self.tris {
            for &i in t {
                put(&mut raw, zig(i as i64 - last));
                last = i as i64;
            }
        }
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 9);
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(z)
    }

    pub fn decode(s: &str) -> Result<MeshBody, String> {
        let z = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(s.trim())
            .map_err(|e| format!("mesh data: {e}"))?;
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&z, 64 << 20)
            .map_err(|e| format!("mesh data: inflate {:?}", e.status))?;
        let quantum = match raw.first() {
            Some(&VERSION) => QUANTUM,
            Some(&1) => QUANTUM_V1,
            _ => return Err("mesh data: unknown version".into()),
        };
        let mut r = Rd { b: &raw, at: 1 };
        let (nv, nt) = (r.get()? as usize, r.get()? as usize);
        // each vertex takes at least 3 bytes and each triangle 3: bounds before allocating
        if nv > MAX_VERTS || nt > 2 * MAX_VERTS || 3 * (nv + nt) > raw.len() {
            return Err("mesh data: sizes do not match the data".into());
        }
        let mut pos = Vec::with_capacity(nv);
        let mut prev = [0i64; 3];
        for _ in 0..nv {
            for c in &mut prev {
                *c += unzig(r.get()?);
            }
            pos.push(v3(
                prev[0] as f64 * quantum,
                prev[1] as f64 * quantum,
                prev[2] as f64 * quantum,
            ));
        }
        let mut tris = Vec::with_capacity(nt);
        let mut last = 0i64;
        for _ in 0..nt {
            let mut t = [0u32; 3];
            for i in &mut t {
                last += unzig(r.get()?);
                if last < 0 || last as usize >= nv {
                    return Err("mesh data: index out of range".into());
                }
                *i = last as u32;
            }
            tris.push(t);
        }
        if r.at != raw.len() {
            return Err("mesh data: trailing bytes".into());
        }
        MeshBody::new(pos, tris)
    }

    /// Merges vertices that lie within `tol` of each other, nothing else: shapes, sharp edges and
    /// per-face vertices of a crease stay as they are. Triangles that collapse are dropped.
    pub fn welded_within(&self, tol: f64) -> MeshBody {
        let tol = tol.max(f64::MIN_POSITIVE);
        let cell = |p: V3| [p.x, p.y, p.z].map(|c| (c / tol).floor() as i64);
        let mut grid: std::collections::HashMap<[i64; 3], Vec<u32>> = std::collections::HashMap::new();
        let mut pos: Vec<V3> = vec![];
        let map: Vec<u32> = self
            .pos
            .iter()
            .map(|p| {
                let c = cell(*p);
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            let Some(v) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) else { continue };
                            if let Some(&i) = v.iter().find(|&&i| (pos[i as usize] - *p).len() <= tol) {
                                return i;
                            }
                        }
                    }
                }
                pos.push(*p);
                grid.entry(c).or_default().push(pos.len() as u32 - 1);
                pos.len() as u32 - 1
            })
            .collect();
        let tris = self
            .tris
            .iter()
            .map(|t| t.map(|i| map[i as usize]))
            .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
            .collect();
        MeshBody { pos, tris }
    }

    /// Weld tolerance for a body of this size: 1e-6 of its diagonal, at least one storage quantum.
    pub fn weld_tolerance(&self) -> f64 {
        let [lo, hi] = self.bbox();
        ((hi - lo).len() * 1e-6).max(QUANTUM)
    }

    /// Merges vertices that coincide within `WELD` (split normals/UV seams).
    pub fn welded(&self) -> MeshBody {
        let mut ix: std::collections::HashMap<[i64; 3], u32> = std::collections::HashMap::new();
        let mut pos = vec![];
        let map: Vec<u32> = self
            .pos
            .iter()
            .map(|p| {
                let k = [p.x, p.y, p.z].map(|c| (c / WELD).round() as i64);
                *ix.entry(k).or_insert_with(|| {
                    pos.push(*p);
                    pos.len() as u32 - 1
                })
            })
            .collect();
        let tris = self
            .tris
            .iter()
            .map(|t| t.map(|i| map[i as usize]))
            .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
            .collect();
        MeshBody { pos, tris }
    }

    /// A closed body between the offsets `a` and `b` (m) from the faces, mitred at creases: both faces
    /// and side walls on the open edges. Refuses an edge of three or more triangles, faces that
    /// disagree on their winding, and an offset past the local bend (a face turns over).
    pub fn thicken(&self, a: f64, b: f64) -> Result<MeshBody, String> {
        self.thicken_thinnest(a, b).map(|x| x.0)
    }

    /// [`MeshBody::thicken`] and the thinnest wall as a share of the asked one, with its point;
    /// `None` when every wall keeps its thickness.
    #[allow(clippy::type_complexity)]
    pub fn thicken_thinnest(&self, a: f64, b: f64) -> Result<(MeshBody, Option<(f64, V3)>), String> {
        // ordered, so the walls and the volume sum come out the same on every run
        let mut edges: std::collections::BTreeMap<(u32, u32), u32> = std::collections::BTreeMap::new();
        for t in &self.tris {
            for k in 0..3 {
                let e = (t[k], t[(k + 1) % 3]);
                let n = edges.entry(e).or_default();
                *n += 1;
                if *n > 1 {
                    return Err("thick(): an edge carries more than two faces, or two faces run it the same way; the mesh must be manifold and oriented".into());
                }
            }
        }
        let face_n = |t: &[u32; 3], p: &[V3]| (p[t[1] as usize] - p[t[0] as usize]).cross(p[t[2] as usize] - p[t[0] as usize]);
        let mut nrm = vec![V3::default(); self.pos.len()];
        for t in &self.tris {
            let f = face_n(t, &self.pos);
            if f.len() == 0.0 {
                continue;
            }
            let f = f.normalized();
            for k in 0..3 {
                let (p, q, r) = (self.pos[t[k] as usize], self.pos[t[(k + 1) % 3] as usize], self.pos[t[(k + 2) % 3] as usize]);
                let (e1, e2) = (q - p, r - p);
                let ang = (e1.dot(e2) / (e1.len() * e2.len())).clamp(-1.0, 1.0).acos();
                nrm[t[k] as usize] = nrm[t[k] as usize] + f * ang;
            }
        }
        let used: Vec<bool> = {
            let mut u = vec![false; self.pos.len()];
            self.tris.iter().flatten().for_each(|&i| u[i as usize] = true);
            u
        };
        for (i, q) in nrm.iter_mut().enumerate() {
            if used[i] {
                if q.len() < 1e-12 {
                    return Err("thick(): faces around a point cancel out, it has no normal (the mesh folds onto itself)".into());
                }
                *q = q.normalized();
            }
        }
        // at a crease the mean normal leans off both faces: go further, so each wall keeps its thickness
        let mut lean = vec![1.0f64; self.pos.len()];
        for t in &self.tris {
            let f = face_n(t, &self.pos);
            let side = |k: usize| (self.pos[t[(k + 1) % 3] as usize] - self.pos[t[k] as usize]).len();
            // a sliver has no normal to trust
            if f.len() <= 1e-3 * side(0) * side(2) {
                continue;
            }
            let f = f.normalized();
            for &i in t {
                lean[i as usize] = lean[i as usize].min(nrm[i as usize].dot(f));
            }
        }
        let mut far: Vec<f64> = lean.iter().map(|c| 1.0 / c.max(1.0 / MITRE)).collect();
        let n = self.pos.len() as u32;
        let pos = loop {
            let mut pos = Vec::with_capacity(2 * self.pos.len());
            for d in [a, b] {
                pos.extend(self.pos.iter().zip(&nrm).zip(&far).map(|((p, q), k)| *p + *q * (d * k)));
            }
            let turned = [(0, a), (n, b)].into_iter().find_map(|(layer, off)| {
                self.tris.iter().find_map(|t| {
                    let f0 = face_n(t, &self.pos);
                    let f1 = face_n(&t.map(|i| i + layer), &pos);
                    (f0.len() > 0.0 && f0.dot(f1) <= 0.0).then_some((*t, off))
                })
            });
            let Some((t, off)) = turned else { break pos };
            // a small face beside a crease turns over under the mitre alone: those points go without
            if t.iter().all(|&i| far[i as usize] <= 1.0) {
                return Err(format!(
                        "thick(): an offset of {:.1} mm passes the bend radius of the mesh, a face turns over; make it thinner or offset the other side (side(out|in))",
                        off.abs() * 1e3
                    ));
            }
            for i in t {
                far[i as usize] = far[i as usize].min(1.0);
            }
        };
        let thin = (0..self.pos.len())
            .filter(|&i| used[i])
            .map(|i| ((lean[i] * far[i]).min(1.0), self.pos[i]))
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .filter(|x| x.0 < 1.0 - 1e-9);
        let mut tris: Vec<[u32; 3]> = self.tris.clone();
        tris.extend(self.tris.iter().map(|t| [t[0] + n, t[2] + n, t[1] + n]));
        for &(u, v) in edges.keys() {
            if !edges.contains_key(&(v, u)) {
                tris.push([v, u, u + n]);
                tris.push([v, u + n, v + n]);
            }
        }
        let vol: f64 = tris.iter().map(|t| pos[t[0] as usize].dot(pos[t[1] as usize].cross(pos[t[2] as usize]))).sum();
        if vol < 0.0 {
            tris.iter_mut().for_each(|t| t.swap(1, 2));
        }
        Ok((MeshBody { pos, tris }, thin))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> MeshBody {
        let p = |x: f64, y: f64, z: f64| v3(x, y, z);
        let pos = vec![
            p(0., 0., 0.),
            p(1., 0., 0.),
            p(1., 1., 0.),
            p(0., 1., 0.),
            p(0., 0., 1.),
            p(1., 0., 1.),
            p(1., 1., 1.),
            p(0., 1., 1.),
        ];
        let tris = vec![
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
        ];
        MeshBody::new(pos, tris).unwrap()
    }

    #[test]
    fn round_trip_is_exact_at_the_quantum() {
        let mut m = cube();
        m.pos[6] = v3(1.23456, -0.5, 2.0001);
        let s = m.encode();
        assert!(s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'), "{s}");
        let d = MeshBody::decode(&s).unwrap();
        assert_eq!(d.tris, m.tris);
        for (a, b) in d.pos.iter().zip(&m.pos) {
            assert!((*a - *b).len() <= QUANTUM, "{a:?} {b:?}");
        }
        assert!(cube().closed());
        let mut open = cube();
        open.tris.pop();
        assert!(!open.closed());
    }

    #[test]
    fn version_1_files_are_still_read_and_new_ones_are_finer() {
        let mut m = cube();
        m.pos[6] = v3(1.234_56, -0.5, 2.000_1);
        let old = MeshBody::decode(&m.write(1, QUANTUM_V1)).unwrap();
        assert!((old.pos[6] - v3(1.2346, -0.5, 2.0001)).len() < 1e-9);
        let new = MeshBody::decode(&m.encode()).unwrap();
        assert!((new.pos[6] - m.pos[6]).len() <= QUANTUM);
        // written again, the read-back mesh is unchanged
        assert_eq!(MeshBody::decode(&new.encode()).unwrap(), new);
    }

    /// A cube with every triangle's corners stored apart (what a reader emits).
    fn soup(side: f64) -> MeshBody {
        let c = cube();
        let (mut pos, mut tris) = (vec![], vec![]);
        for t in &c.tris {
            let base = pos.len() as u32;
            pos.extend(t.map(|i| c.pos[i as usize] * side));
            tris.push([base, base + 1, base + 2]);
        }
        MeshBody::new(pos, tris).unwrap()
    }

    fn volume(m: &MeshBody) -> f64 {
        m.tris.iter().map(|t| { let [a, b, c] = t.map(|i| m.pos[i as usize]); a.dot(b.cross(c)) / 6.0 }).sum()
    }

    #[test]
    fn welding_by_size_keeps_volume_closes_the_mesh_and_does_not_collapse_small_parts() {
        for side in [1.0, 0.001] {
            let m = soup(side);
            assert!(!m.closed());
            let w = m.welded_within(m.weld_tolerance());
            assert_eq!((w.pos.len(), w.tris.len()), (8, 12), "side {side}");
            assert!(w.closed(), "side {side}");
            assert!((volume(&w) - volume(&m)).abs() <= 1e-12 * side.powi(3), "side {side}");
            assert!((volume(&w) - side.powi(3)).abs() <= 1e-12 * side.powi(3));
            assert!(w.encode().len() < m.encode().len());
        }
        // a vertex 1 nm off its twin is the same vertex
        let mut m = soup(1.0);
        m.pos[0] = m.pos[0] + v3(1e-9, 0.0, 0.0);
        assert_eq!(m.welded_within(m.weld_tolerance()).pos.len(), 8);
    }

    #[test]
    fn corrupt_data_is_an_error_not_a_panic() {
        let s = cube().encode();
        assert!(MeshBody::decode(&s[..s.len() / 2]).is_err());
        assert!(MeshBody::decode("!!!").is_err());
        let raw = miniz_oxide::deflate::compress_to_vec_zlib(&[1, 0xff, 0xff, 0xff, 0x7f, 1], 6);
        let b = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
        assert!(MeshBody::decode(&b).is_err());
    }

    #[test]
    fn weld_joins_split_seams() {
        let c = cube();
        let mut pos = vec![];
        let mut tris = vec![];
        for t in &c.tris {
            let b = pos.len() as u32;
            pos.extend(t.iter().map(|&i| c.pos[i as usize]));
            tris.push([b, b + 1, b + 2]);
        }
        let split = MeshBody::new(pos, tris).unwrap();
        assert!(!split.closed());
        let w = split.welded();
        assert_eq!(w.pos.len(), 8);
        assert!(w.closed());
    }

    /// Distance of `p` inside the plane of face `t` of `m`.
    fn depth(m: &MeshBody, t: &[u32; 3], p: V3) -> f64 {
        let [a, b, c] = t.map(|i| m.pos[i as usize]);
        (a - p).dot((b - a).cross(c - a).normalized())
    }

    #[test]
    fn a_thick_cube_and_edge_keep_the_wall_thickness_at_creases() {
        let (c, t) = (cube(), 0.05);
        let w = c.thicken(0.0, -t).unwrap();
        for f in &c.tris {
            for &i in f {
                let d = depth(&c, f, w.pos[c.pos.len() + i as usize]);
                assert!((d - t).abs() < 1e-12, "corner {i}: {d}");
            }
        }
        assert!((volume(&w).abs() - (1.0 - (1.0 - 2.0 * t).powi(3))).abs() < 1e-12, "{}", volume(&w));
        // two faces at a right angle, open
        let pos = vec![v3(0., 0., 0.), v3(1., 0., 0.), v3(1., 1., 0.), v3(0., 1., 0.), v3(1., 0., 1.), v3(0., 0., 1.)];
        let e = MeshBody::new(pos, vec![[0, 2, 1], [0, 3, 2], [0, 1, 4], [0, 4, 5]]).unwrap();
        let w = e.thicken(0.0, -t).unwrap();
        for f in &e.tris {
            for &i in f {
                let d = depth(&e, f, w.pos[e.pos.len() + i as usize]);
                assert!((d - t).abs() < 1e-12, "edge point {i}: {d}");
            }
        }
    }

    #[test]
    fn a_sharp_crease_is_reported_and_a_small_face_beside_it_passes() {
        // two flaps 40 degrees apart along y, one with a strip 1.5 mm from the crease
        let (s, c) = 40f64.to_radians().sin_cos();
        let pos = vec![
            v3(0., 0., 0.), v3(0., 0.1, 0.),
            v3(0.0015, 0., 0.), v3(0.0015, 0.1, 0.),
            v3(0.1, 0., 0.), v3(0.1, 0.1, 0.),
            v3(0.1 * c, 0., 0.1 * s), v3(0.1 * c, 0.1, 0.1 * s),
        ];
        let tris = vec![[0, 2, 3], [0, 3, 1], [2, 4, 5], [2, 5, 3], [0, 1, 7], [0, 7, 6]];
        let m = MeshBody::new(pos, tris).unwrap();
        for t in [0.001, -0.001] {
            let (w, thin) = m.thicken_thinnest(0.0, t).unwrap();
            assert_eq!(w.pos.len(), 16);
            // inwards the mitre passes the strip and is given up; outwards it holds
            match thin {
                Some((share, at)) => assert!(t > 0.0 && share < 0.4 && at.x.abs() < 1e-12, "{share} at {at:?}"),
                None => assert!(t < 0.0),
            }
        }
        assert_eq!(cube().thicken_thinnest(0.0, -0.05).unwrap().1, None);
    }
}
