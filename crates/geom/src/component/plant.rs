// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Procedural plants: `plant <name> part(wood|foliage) form(..) height(..) crown(..) trunk(..)
//! clear(..) leaf(..) seed(..)`. A tree is decided once from its spec and seed (lean, uneven crown,
//! cluster sites, branch angles), so every level of detail shows the same tree: coarse is a
//! few crown lumps round a spindle and a trunk prism, medium has leaf clusters as low solids and a few branches,
//! fine has the full skeleton and rounder clusters. Seeds differ per tree, so neighbours of one
//! species do not repeat. Wood and foliage are separate solids (separate materials); the foliage
//! solid also carries the plan outline of the crown, the wood solid the trunk circle.

use super::Lod;
use crate::math::{v2, v3, V2, V3};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::f64::consts::{PI, TAU};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// Crown form: the species table names one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Round,
    Oval,
    Conical,
    Columnar,
    Weeping,
    Palm,
    Vase,
    Spreading,
}

impl Form {
    pub const NAMES: [&'static str; 8] =
        ["round", "oval", "conical", "columnar", "weeping", "palm", "vase", "spreading"];

    pub fn from_code(c: f64) -> Option<Form> {
        Some(match c.round() as i64 {
            0 => Form::Round,
            1 => Form::Oval,
            2 => Form::Conical,
            3 => Form::Columnar,
            4 => Form::Weeping,
            5 => Form::Palm,
            6 => Form::Vase,
            7 => Form::Spreading,
            _ => return None,
        })
    }

    pub fn code(self) -> f64 {
        Form::NAMES.iter().position(|n| *n == self.name()).unwrap_or(0) as f64
    }

    pub fn name(self) -> &'static str {
        Form::NAMES[self as usize]
    }

    pub fn from_name(s: &str) -> Option<Form> {
        let k = Form::NAMES.iter().position(|n| *n == s.trim())?;
        Form::from_code(k as f64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Organ {
    Wood,
    Foliage,
    /// The shaded inner crown: a darker mass inside the foliage that shows through the gaps
    /// and from below; none for conifers, palms, bare trees and the coarse level.
    Shade,
    /// Lit lobes: the outer and top lobes of the foliage again, a hair larger, in a lighter tone.
    Light,
    /// Vertical bark streaks: thin dark ribs up the clear trunk.
    Streak,
}

impl Organ {
    pub fn from_name(s: &str) -> Option<Organ> {
        match s.trim() {
            "wood" => Some(Organ::Wood),
            "foliage" => Some(Organ::Foliage),
            "shade" => Some(Organ::Shade),
            "light" => Some(Organ::Light),
            "streak" => Some(Organ::Streak),
            _ => None,
        }
    }

    /// A tone skin over the crown or bark: drawn, with no volume of its own.
    pub fn is_tone(self) -> bool {
        matches!(self, Organ::Shade | Organ::Light | Organ::Streak)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    pub form: Form,
    pub height: f64,
    /// Crown width, m.
    pub crown: f64,
    /// Trunk diameter at the base, m.
    pub trunk: f64,
    /// Height of the lowest foliage, m.
    pub clear: f64,
    /// Foliage fullness 0..1; 0 is a bare tree.
    pub leaf: f64,
    pub seed: u64,
}

#[derive(Clone, Default)]
pub struct Grown {
    pub pos: Vec<V3>,
    pub tris: Vec<[u32; 3]>,
    /// Volume of the organ, m3.
    pub volume: f64,
    pub plan: Vec<(V2, V2)>,
}

impl Spec {
    pub fn check(&self) -> Result<(), String> {
        let ok = |v: f64, lo: f64, hi: f64| v.is_finite() && v >= lo && v <= hi;
        if !ok(self.height, 0.2, 90.0) {
            return Err("plant height must be within 0.2..90 m".into());
        }
        if !ok(self.crown, 0.1, 70.0) {
            return Err("plant crown must be within 0.1..70 m".into());
        }
        if !ok(self.trunk, 0.01, 6.0) || self.trunk > self.crown.max(self.height) {
            return Err("plant trunk diameter must be within 0.01..6 m".into());
        }
        if !ok(self.clear, 0.0, self.height * 0.9) {
            return Err("plant clear height must be within 0..0.9 of the height".into());
        }
        if !ok(self.leaf, 0.0, 1.0) {
            return Err("plant leaf must be within 0..1".into());
        }
        Ok(())
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64, salt: u64) -> Rng {
        let mut r = Rng(seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        r.next();
        r.next();
        r
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn r(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.f()
    }
}

/// Hash of two integers to 0..1: the same vertex always gets the same bump.
fn hash01(a: u64, b: u64) -> f64 {
    Rng::new(a, b.wrapping_add(7)).f()
}

#[derive(Clone, Default)]
struct Soup {
    pos: Vec<V3>,
    tris: Vec<[u32; 3]>,
}

impl Soup {
    fn v(&mut self, p: V3) -> u32 {
        self.pos.push(p);
        self.pos.len() as u32 - 1
    }
    fn t(&mut self, a: u32, b: u32, c: u32) {
        self.tris.push([a, b, c]);
    }
    fn append(&mut self, o: &Soup) {
        let base = self.pos.len() as u32;
        self.pos.extend_from_slice(&o.pos);
        self.tris.extend(o.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    }
    fn volume(&self) -> f64 {
        let mut s = 0.0;
        for t in &self.tris {
            let (a, b, c) = (self.pos[t[0] as usize], self.pos[t[1] as usize], self.pos[t[2] as usize]);
            s += a.dot(b.cross(c));
        }
        (s / 6.0).abs()
    }
}

/// Tube along a polyline with a radius per point; closed at the tip, at the base on request.
fn tube(m: &mut Soup, path: &[V3], rad: &[f64], sides: usize, close_base: bool) {
    let n = path.len();
    if n < 2 || rad.len() != n || sides < 3 {
        return;
    }
    let dir = |i: usize| -> V3 {
        let a = if i == 0 { path[0] } else { path[i - 1] };
        let b = if i + 1 < n { path[i + 1] } else { path[i] };
        let d = b - a;
        let l = d.len();
        if l < 1e-12 {
            v3(0.0, 0.0, 1.0)
        } else {
            d * (1.0 / l)
        }
    };
    let d0 = dir(0);
    let refv = if d0.z.abs() > 0.9 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 0.0, 1.0) };
    let mut u = d0.cross(refv).normalized();
    let mut rings: Vec<Vec<u32>> = Vec::with_capacity(n);
    for i in 0..n {
        let d = dir(i);
        let q = u - d * u.dot(d);
        let l = q.len();
        u = if l < 1e-9 { d.cross(refv).normalized() } else { q * (1.0 / l) };
        let w = d.cross(u);
        let mut ring = Vec::with_capacity(sides);
        for j in 0..sides {
            let a = TAU * j as f64 / sides as f64;
            ring.push(m.v(path[i] + (u * a.cos() + w * a.sin()) * rad[i].max(1e-4)));
        }
        rings.push(ring);
    }
    for i in 0..n - 1 {
        for j in 0..sides {
            let k = (j + 1) % sides;
            let (a, b, c, d) = (rings[i][j], rings[i][k], rings[i + 1][k], rings[i + 1][j]);
            m.t(a, b, c);
            m.t(a, c, d);
        }
    }
    let top = m.v(path[n - 1]);
    for j in 0..sides {
        m.t(top, rings[n - 1][j], rings[n - 1][(j + 1) % sides]);
    }
    if close_base {
        let c = m.v(path[0]);
        for j in 0..sides {
            m.t(c, rings[0][(j + 1) % sides], rings[0][j]);
        }
    }
}

/// A branch: a tube whose base ring is capped flat (sides - 2 triangles, no centre vertex), so
/// the wood stays a closed mesh where the branch sinks into its parent.
fn branch(m: &mut Soup, path: &[V3], rad: &[f64], sides: usize) {
    let b0 = m.pos.len() as u32;
    let t0 = m.tris.len();
    tube(m, path, rad, sides, false);
    if m.tris.len() == t0 {
        return;
    }
    for j in 1..sides as u32 - 1 {
        m.t(b0, b0 + j + 1, b0 + j);
    }
}

/// Trees get the full skeleton and leaf patches; shrubs, which are placed by the hundred, keep the
/// light build.
fn rich(s: &Spec) -> bool {
    s.height >= 4.0 && s.crown >= 2.5
}

/// A leaf patch: a flat triangular bipyramid (6 triangles, closed) lying on `n`.
fn leaf_patch(m: &mut Soup, c: V3, n: V3, sz: f64, roll: f64) {
    let refv = if n.z.abs() > 0.9 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 0.0, 1.0) };
    let u0 = n.cross(refv).normalized();
    let w0 = n.cross(u0);
    let u = u0 * roll.cos() + w0 * roll.sin();
    let w = n.cross(u);
    let th = sz * 0.16;
    let ring = [m.v(c + u * sz), m.v(c - u * (sz * 0.5) + w * (sz * 0.65)), m.v(c - u * (sz * 0.5) - w * (sz * 0.65))];
    let (top, bot) = (m.v(c + n * th), m.v(c - n * (th * 0.7)));
    for i in 0..3 {
        let j = (i + 1) % 3;
        m.t(ring[i], ring[j], top);
        m.t(ring[j], ring[i], bot);
    }
}

const FAN: usize = 8;

/// The fixed fan of rays about a normal, as (cos, sin) of the tilt and (cos, sin) of the turn.
type Fan = [[f64; 4]; FAN];

fn fan() -> Fan {
    std::array::from_fn(|k| {
        let a = TAU * k as f64 / FAN as f64;
        let tilt: f64 = if k % 2 == 0 { 0.5 } else { 0.9 };
        [tilt.cos(), tilt.sin(), a.cos(), a.sin()]
    })
}

/// How open to the sky and the air a patch is, 0..1: the share of a fixed fan of rays about its
/// normal that no other lobe blocks, and less on the underside of the crown. This is the
/// ambient occlusion of the leaf mass, kept as the tone of the patch (shade, leaf, light).
/// `near` is a buffer kept between calls. Written out flat: it is the hottest loop of a crown.
fn exposure(fan: &Fan, near: &mut Vec<[f64; 6]>, lobes: &[Lobe], skip: usize, p: V3, n: V3) -> f64 {
    let refv = if n.z.abs() > 0.9 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 0.0, 1.0) };
    let u = n.cross(refv).normalized();
    let w = n.cross(u);
    let o = p + n * 0.05;
    // the start of the rays in the unit sphere of every other lobe: the same for the whole fan
    near.clear();
    for (q, l) in lobes.iter().enumerate() {
        if q != skip {
            let (x, y, z) = ((o.x - l.c.x) / l.rx, (o.y - l.c.y) / l.rx, (o.z - l.c.z) / l.rz);
            near.push([x, y, z, x * x + y * y + z * z - 1.0, l.rx, l.rz]);
        }
    }
    let mut open = 0.0;
    for [ct, st, ca, sa] in fan {
        let d = (n * *ct + (u * *ca + w * *sa) * *st).normalized();
        let mut blocked = false;
        for [px, py, pz, c, rx, rz] in near.iter() {
            let (x, y, z) = (d.x / *rx, d.y / *rx, d.z / *rz);
            let b = *px * x + *py * y + *pz * z;
            // outside the lobe and turned away from it
            if b >= 0.0 && *c >= 0.0 {
                continue;
            }
            let a = x * x + y * y + z * z;
            let disc = b * b - a * *c;
            if disc > 0.0 && (-b + disc.sqrt()) / a > 0.0 {
                blocked = true;
                break;
            }
        }
        if !blocked {
            open += 1.0;
        }
    }
    (open / FAN as f64) * (0.55 + 0.45 * (n.z * 0.5 + 0.5))
}

/// Leaf patches standing on the outside of the lobes, in the places other lobes do not cover:
/// the foliage shows leaf-sized pieces at its edge instead of the smooth blobs. They come in
/// three tones by exposure: [shade, leaf, light].
fn patches(s: &Spec, lod: Lod, lobes: &[Lobe]) -> [Soup; 3] {
    let mut out = [Soup::default(), Soup::default(), Soup::default()];
    let per = if lod == Lod::Fine { PATCHES_FINE } else { PATCHES_MEDIUM };
    let mut r = Rng::new(s.seed, 5);
    let (fan, mut near) = (fan(), vec![]);
    for (j, l) in lobes.iter().enumerate() {
        let off = r.r(0.0, TAU);
        let tries = per * 2;
        let mut made = 0;
        for i in 0..tries {
            if made >= per {
                break;
            }
            let zc = 1.0 - 2.0 * (i as f64 + 0.5) / tries as f64;
            let rho = (1.0 - zc * zc).sqrt();
            let a = off + i as f64 * 2.399_963;
            let d = v3(rho * a.cos(), rho * a.sin(), zc);
            let k = r.r(0.97, 1.06);
            let roll = r.r(0.0, TAU);
            let sz = (l.rx * r.r(0.08, 0.13)).max(0.04);
            let tilt = (r.f() - 0.5, r.f() - 0.5, r.f() - 0.5);
            let p = l.c + v3(d.x * l.rx * k, d.y * l.rx * k, d.z * l.rz * k);
            let buried = lobes.iter().enumerate().any(|(q, o)| {
                q != j && ((p.x - o.c.x) / o.rx).powi(2) + ((p.y - o.c.y) / o.rx).powi(2) + ((p.z - o.c.z) / o.rz).powi(2) < 0.7
            });
            if buried {
                continue;
            }
            made += 1;
            let n = v3(d.x / l.rx, d.y / l.rx, d.z / l.rz).normalized();
            let ao = exposure(&fan, &mut near, lobes, j, p, n);
            let tier = if ao < PATCH_SHADE { 0 } else if ao > PATCH_LIGHT && n.z > 0.15 { 2 } else { 1 };
            let n = (n + v3(tilt.0, tilt.1, tilt.2) * 0.9).normalized();
            leaf_patch(&mut out[tier], p, n, sz, roll);
        }
    }
    out
}

const PATCH_SHADE: f64 = 0.35;
const PATCH_LIGHT: f64 = 0.88;

/// The patch tones of a tree at a level: empty for shrubs, conifers, palms, bare crowns and the
/// coarse level.
fn patch_tones(s: &Spec, lk: &Look, lod: Lod) -> [Soup; 3] {
    if !rich(s) || lod == Lod::Coarse || s.leaf < 0.05 || matches!(s.form, Form::Conical | Form::Palm) {
        return Default::default();
    }
    let cl = clusters(s, lk);
    patches(s, lod, &lobes_of(s, lk, lod, &cl).1)
}

const PATCHES_FINE: usize = 17;
const PATCHES_MEDIUM: usize = 8;

/// Near trees (fine and medium) wear leaf cards instead of a closed crown: shrubs, palms, bare
/// crowns and the coarse level keep the solid build.
pub fn has_cards(s: &Spec, lod: Lod) -> bool {
    rich(s) && lod != Lod::Coarse && s.leaf >= 0.05 && s.form != Form::Palm
}

/// A leaf card: a quad on `p` facing `n`, its picture standing along `up`, half size `h` across
/// and `hu` along. A broadleaf card is the triangles [c0 c1 c2] [c0 c2 c3], a needle card the
/// other diagonal [c0 c1 c3] [c1 c2 c3]: the renderer reads the picture's corners and which
/// picture from that order (c0 is its foot on the left).
fn card(m: &mut Soup, p: V3, n: V3, up: V3, h: f64, hu: f64, needle: bool) {
    let up = (up - n * up.dot(n)).normalized();
    let side = up.cross(n);
    let c0 = m.v(p - side * h - up * hu);
    m.v(p + side * h - up * hu);
    m.v(p + side * h + up * hu);
    m.v(p - side * h + up * hu);
    if needle {
        m.t(c0, c0 + 1, c0 + 3);
        m.t(c0 + 1, c0 + 2, c0 + 3);
    } else {
        m.t(c0, c0 + 1, c0 + 2);
        m.t(c0, c0 + 2, c0 + 3);
    }
}

/// A card's centre moved so its corners, `h` from it at most diagonally, stay above the ground,
/// under the tree's top and inside its crown.
fn fit(s: &Spec, p: V3, h: f64) -> V3 {
    let e = h * 1.42;
    let z = p.z.clamp((e + 0.05).min(s.height * 0.5), (s.height - e).max(s.height * 0.5));
    let rr = (s.crown * 0.55 - e).max(0.1);
    let q = v2(p.x, p.y);
    let k = if q.len() > rr { rr / q.len() } else { 1.0 };
    v3(p.x * k, p.y * k, z)
}

/// A unit vector off `n` by up to `k` radians in a random direction.
fn tilt(r: &mut Rng, n: V3, k: f64) -> V3 {
    let refv = if n.z.abs() > 0.9 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 0.0, 1.0) };
    let u = n.cross(refv).normalized();
    let w = n.cross(u);
    let (a, t) = (r.r(0.0, TAU), k * r.f().sqrt());
    (n * t.cos() + (u * a.cos() + w * a.sin()) * t.sin()).normalized()
}

/// How deep `p` is in the deepest lobe but `skip`: 0 at its centre, 1 on its surface.
fn cover_depth(lobes: &[Lobe], skip: usize, p: V3) -> f64 {
    let mut least = f64::MAX;
    for (q, l) in lobes.iter().enumerate() {
        let (x, y, z) = ((p.x - l.c.x) / l.rx, (p.y - l.c.y) / l.rx, (p.z - l.c.z) / l.rz);
        let d = x * x + y * y + z * z;
        if q != skip && d < least {
            least = d;
        }
    }
    if least == f64::MAX { least } else { least.sqrt() }
}

/// Leaf cards of a broadleaf crown, [shade, leaf, light] by how open each twig end is (the
/// ambient occlusion of the leaf mass). Twigs run from inside every lobe out to its surface and
/// carry a card on the way and a crossed pair at the end, the cards facing out and up, so the
/// crown is clusters of leaves with sky and limbs between them.
fn leaf_cards(s: &Spec, lod: Lod, lobes: &[Lobe]) -> [Soup; 3] {
    let mut out = [Soup::default(), Soup::default(), Soup::default()];
    let (twigs, size) = if lod == Lod::Fine { (TWIGS_FINE, CARD_FINE) } else { (TWIGS_MEDIUM, CARD_MEDIUM) };
    let mut r = Rng::new(s.seed, 14);
    let (fan, mut near) = (fan(), vec![]);
    // twig ends first: the tones split them by rank of openness, so every crown has its share of each
    let mut ends: Vec<(Soup, f64)> = vec![];
    let heart = lobes.iter().fold(V3::default(), |a, l| a + l.c) * (1.0 / lobes.len().max(1) as f64);
    for (j, l) in lobes.iter().enumerate() {
        let off = r.r(0.0, TAU);
        let (gap_a, gap_z) = (r.r(0.0, TAU), r.r(0.0, TAU));
        let away = (l.c - heart).normalized();
        for i in 0..twigs {
            let zc = 1.0 - 2.0 * (i as f64 + 0.5) / twigs as f64;
            let rho = (1.0 - zc * zc).sqrt();
            let a = off + i as f64 * 2.399_963;
            let d = v3(rho * a.cos(), rho * a.sin(), zc);
            let k = r.r(0.86, 1.04);
            let tip = l.c + v3(d.x * l.rx * k, d.y * l.rx * k, d.z * l.rz * k);
            let (base_k, roll, hk) = (r.r(0.35, 0.55), r.r(-0.7, 0.7), r.r(0.8, 1.2));
            // under the skin of another lobe: seen only through the gaps, so fewer of them
            let cover = cover_depth(lobes, j, tip);
            if cover < 0.5 || (cover < 0.85 && i % 4 != 0) {
                continue;
            }
            // the side of a lobe turned to the trunk is mostly bare, and every lobe has a gap
            // where the sky and the limbs show
            if (d.dot(away) < -0.3 && i % 3 != 0) || (3.0 * a + gap_a).sin() * (2.5 * zc + gap_z).cos() > 0.55 {
                continue;
            }
            let n = v3(d.x / l.rx, d.y / l.rx, d.z / l.rz).normalized();
            // open to the sky, out of other lobes, and high: the lower crown sits in its own shade
            let rise = ((tip.z - s.clear) / (s.height - s.clear).max(1e-6)).clamp(0.0, 1.0);
            let out = (v2(tip.x - heart.x, tip.y - heart.y).len() / (s.crown / 2.0)).min(1.0);
            let open = exposure(&fan, &mut near, lobes, j, tip, n) * if cover < 0.85 { 0.5 } else { 1.0 } * (0.75 + 0.25 * n.z);
            let ao = 0.5 * open + 0.3 * rise + 0.2 * out;
            let mut twig = Soup::default();
            let m = &mut twig;
            let h = (l.rx * size * hk).clamp(0.2, 1.4);
            let base = l.c + (tip - l.c) * base_k;
            let ax = (tip - base).normalized();
            // the picture grows out along the twig and up
            let up0 = (ax * 0.6 + v3(0.0, 0.0, 0.5)).normalized();
            let face = tilt(&mut r, (n + v3(0.0, 0.0, 0.35)).normalized(), 0.6);
            let up = (up0 + face.cross(up0) * roll.tan()).normalized();
            let mid = base + (tip - base) * 0.55;
            card(m, fit(s, mid, h), face, up, h * 0.85, h * 0.85, false);
            let end = fit(s, tip - ax * (h * 0.35), h);
            card(m, end, face, up, h, h, false);
            let across = (face.cross(up) * 0.85 + face * 0.5).normalized();
            card(m, end + face * (h * 0.1), across, up, h * 0.9, h, false);
            ends.push((twig, ao));
        }
    }
    ends.sort_by(|a, b| a.1.total_cmp(&b.1));
    let n = ends.len() as f64;
    for (k, (m, _)) in ends.into_iter().enumerate() {
        let q = k as f64 / n;
        out[if q < CARD_SHADE { 0 } else if q >= CARD_LIGHT { 2 } else { 1 }].append(&m);
    }
    out
}

/// Shares of the twig ends in shade and in leaf; the rest is lit.
const CARD_SHADE: f64 = 0.3;
/// Share of the radius a card-clad conifer's skirts keep as its dark heart.
const CONIFER_CORE: f64 = 0.72;
const CARD_LIGHT: f64 = 0.75;
const TWIGS_FINE: usize = 90;
const TWIGS_MEDIUM: usize = 40;
/// Card half size as a share of the lobe radius.
const CARD_FINE: f64 = 0.18;
const CARD_MEDIUM: f64 = 0.3;

/// Needle sprays along a conifer's boughs, [shade, leaf, light]: a crossed pair at every point of
/// a bough past its root, lying along it, the flat one turned to the sky.
fn needle_cards(s: &Spec, lk: &Look, lod: Lod) -> [Soup; 3] {
    let mut out = [Soup::default(), Soup::default(), Soup::default()];
    let mut r = Rng::new(s.seed, 15);
    let rr = s.crown / 2.0;
    for (t, path, _) in bough_paths(s, lk, lod) {
        let n = path.len();
        let len = (path[n - 1] - path[0]).len();
        for k in 1..n {
            let ax = (path[k] - path[k - 1]).normalized();
            let u = k as f64 / (n - 1) as f64;
            let outer = v2(path[k].x - lk.lean.x, path[k].y - lk.lean.y).len() / rr.max(1e-6);
            let tier = if u < 0.5 && outer < 0.45 { 0 } else if t > 0.45 && u > 0.6 { 2 } else { 1 };
            let m = &mut out[tier];
            let hu = (len / (n - 1) as f64 * 0.75).max(0.12);
            let h = (len * r.r(0.16, 0.22) * (1.1 - 0.4 * u)).max(0.1);
            let p = fit(s, path[k] - ax * (hu * 0.3), h.max(hu));
            let flat = tilt(&mut r, (v3(0.0, 0.0, 1.0) - ax * ax.z).normalized(), 0.35);
            card(m, p, flat, ax, h, hu, true);
            let side = ax.cross(flat).normalized();
            card(m, p - flat * (h * 0.15), (side + flat * 0.3).normalized(), ax, h * 0.75, hu, true);
            if lod == Lod::Fine && u > 0.3 {
                // a second spray off the bough, turned about it
                let f2 = tilt(&mut r, (flat + side * 0.8).normalized(), 0.3);
                card(m, p + side * (h * 0.4), f2, ax, h * 0.8, hu * 0.9, true);
                card(m, p - side * (h * 0.4), tilt(&mut r, (flat - side * 0.8).normalized(), 0.3), ax, h * 0.8, hu * 0.9, true);
            }
        }
    }
    out
}

/// The leaf cards of a tree at a level: [shade, leaf, light].
fn card_tones(s: &Spec, lk: &Look, lod: Lod) -> [Soup; 3] {
    if s.form == Form::Conical {
        return needle_cards(s, lk, lod);
    }
    let cl = clusters(s, lk);
    leaf_cards(s, lod, &lobes_of(s, lk, lod, &cl).1)
}

/// The leaf tones of a tree at a level, cards or patches: [shade, leaf, light].
fn tones_of(s: &Spec, lk: &Look, lod: Lod) -> [Soup; 3] {
    if has_cards(s, lod) {
        card_tones(s, lk, lod)
    } else {
        patch_tones(s, lk, lod)
    }
}

/// Where a limb may grow: inside the crown's reach and under the tree's top.
struct Env {
    axis: V2,
    reach: f64,
    top: f64,
    floor: f64,
}

/// A limb of the skeleton: a curved branch from `p0` to `end` that carries side branches
/// (Weber-Penn: a few per limb, turned about it by the golden angle, shorter and thinner each
/// level). Fine goes one level deeper than medium. Every path point goes to `joints`, every
/// free end to `tips`.
fn limb(m: &mut Soup, joints: &mut Vec<V3>, tips: &mut Vec<V3>, r: &mut Rng, env: &Env, lod: Lod, level: u32, p0: V3, end: V3, r0: f64, droop: f64) {
    let fine = lod == Lod::Fine;
    let (segs, sides) = match (level, fine) {
        (0, true) => (6, 8),
        (0, false) => (3, 6),
        (1, true) => (4, 5),
        (1, false) => (2, 4),
        (_, true) => (3, 4),
        _ => (2, 4),
    };
    let d = end - p0;
    let len = d.len();
    if len < 1e-6 {
        return;
    }
    let dir = d * (1.0 / len);
    let side = {
        let q = dir.cross(v3(0.0, 0.0, 1.0));
        if q.len() < 1e-6 { v3(1.0, 0.0, 0.0) } else { q.normalized() }
    };
    let bow = r.r(-0.12, 0.12) * len;
    let lift = (0.10 - 0.03 * level as f64) * len;
    let (mut path, mut rad) = (vec![], vec![]);
    for i in 0..=segs {
        let u = i as f64 / segs as f64;
        let w = (PI * u).sin();
        path.push(p0 + d * u + side * (bow * w) + v3(0.0, 0.0, lift * w - droop * len * u * u));
        rad.push(r0 * (1.0 - 0.75 * u));
    }
    branch(m, &path, &rad, sides);
    joints.extend(path.iter().copied());
    let deepest = if fine { 2 } else { 1 };
    let kids = match (level, fine) {
        (0, true) => 3,
        (0, false) => 2,
        (1, true) => 1,
        _ => 0,
    };
    if level >= deepest || kids == 0 {
        tips.push(path[segs]);
        return;
    }
    for k in 0..kids {
        let u = 0.3 + 0.55 * (k as f64 + r.f() * 0.7) / kids as f64;
        let i = ((u * segs as f64).round() as usize).clamp(1, segs - 1);
        let t = (path[i + 1] - path[i - 1]).normalized();
        let b1 = t.cross(v3(0.0, 0.0, 1.0)).normalized();
        let b1 = if b1.len() < 0.5 { v3(1.0, 0.0, 0.0) } else { b1 };
        let b2 = t.cross(b1);
        let az = k as f64 * 2.399_963 + r.r(0.0, 1.5);
        let ang = r.r(0.75, 1.1);
        let mut cd = t * ang.cos() + (b1 * az.cos() + b2 * az.sin()) * ang.sin();
        cd.z = cd.z * 0.7 + 0.2;
        let cd = cd.normalized();
        let mut cl = len * (0.62 - 0.3 * u) * r.r(0.75, 1.0);
        let mut e = path[i] + cd * cl;
        for _ in 0..4 {
            let off = v2(e.x - env.axis.x, e.y - env.axis.y).len();
            if off <= env.reach && e.z <= env.top * 0.97 {
                break;
            }
            cl *= 0.72;
            e = path[i] + cd * cl;
        }
        e.z = e.z.max(env.floor);
        limb(m, joints, tips, r, env, lod, level + 1, path[i], e, rad[i] * 0.55, 0.1);
    }
}

/// Whorls of drooping boughs round a conifer's stem: the boughs are the branches.
fn boughs(m: &mut Soup, s: &Spec, lk: &Look, lod: Lod) {
    for (_, path, rd) in bough_paths(s, lk, lod) {
        tube(m, &path, &rd, 4, true);
    }
}

/// The boughs of a conifer: height share in the crown, path and radii.
fn bough_paths(s: &Spec, lk: &Look, lod: Lod) -> Vec<(f64, Vec<V3>, Vec<f64>)> {
    let (whorls, per, segs) = if lod == Lod::Fine { (18, 11, 4) } else { (10, 7, 3) };
    let mut r = Rng::new(s.seed, 12);
    let (z0, z1, rr) = (s.clear, s.height, s.crown / 2.0);
    let depth = z1 - z0;
    let mut out = vec![];
    for i in 0..whorls {
        let t = (i as f64 + 0.5) / whorls as f64 * 0.9;
        let zb = z0 + depth * t;
        let rad = rr * prof(Form::Conical, t + 0.04) * lk.modul(i as f64 * 1.7);
        let off = r.r(0.0, TAU);
        let (cx, cy) = (lk.lean.x * (zb / s.height), lk.lean.y * (zb / s.height));
        let n = ((per as f64) * (0.45 + 0.55 * (1.0 - t))).round().max(3.0) as usize;
        for j in 0..n {
            let a = off + TAU * j as f64 / n as f64 + r.r(-0.25, 0.25);
            let len = rad * r.r(0.8, 1.02);
            let sag = r.r(0.25, 0.45);
            let w = (len * 0.16).max(0.05);
            let (mut path, mut rd) = (vec![], vec![]);
            for k in 0..=segs {
                let u = k as f64 / segs as f64;
                path.push(v3(cx + len * u * a.cos(), cy + len * u * a.sin(), zb + len * (0.12 * u - sag * u * u)));
                rd.push((w * (0.2 + 0.8 * (PI * u).sin())).max(0.02));
            }
            out.push((t, path, rd));
        }
    }
    out
}

const ICO: [[f64; 3]; 12] = {
    let t = 1.618_033_988_749_895;
    [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ]
};

const ICO_F: [[u32; 3]; 20] = [
    [0, 11, 5],
    [0, 5, 1],
    [0, 1, 7],
    [0, 7, 10],
    [0, 10, 11],
    [1, 5, 9],
    [5, 11, 4],
    [11, 10, 2],
    [10, 7, 6],
    [7, 1, 8],
    [3, 9, 4],
    [3, 4, 2],
    [3, 2, 6],
    [3, 6, 8],
    [3, 8, 9],
    [4, 9, 5],
    [2, 4, 11],
    [6, 2, 10],
    [8, 6, 7],
    [9, 8, 1],
];

/// A bumpy ellipsoid: icosahedron (`sub` = 0) or its once subdivided form (`sub` = 1).
fn blob(m: &mut Soup, c: V3, rx: f64, rz: f64, sub: u32, seed: u64, bump: f64) {
    let mut dirs: Vec<V3> = ICO.iter().map(|p| v3(p[0], p[1], p[2]).normalized()).collect();
    let mut faces: Vec<[u32; 3]> = ICO_F.to_vec();
    for _ in 0..sub {
        let mut mid: HashMap<(u32, u32), u32> = HashMap::new();
        let mut out = Vec::with_capacity(faces.len() * 4);
        for f in &faces {
            let mut ix = [0u32; 3];
            for k in 0..3 {
                let (a, b) = (f[k], f[(k + 1) % 3]);
                let key = (a.min(b), a.max(b));
                ix[k] = *mid.entry(key).or_insert_with(|| {
                    let p = (dirs[a as usize] + dirs[b as usize]).normalized();
                    dirs.push(p);
                    dirs.len() as u32 - 1
                });
            }
            out.push([f[0], ix[0], ix[2]]);
            out.push([f[1], ix[1], ix[0]]);
            out.push([f[2], ix[2], ix[1]]);
            out.push([ix[0], ix[1], ix[2]]);
        }
        faces = out;
    }
    let base = m.pos.len() as u32;
    for (i, d) in dirs.iter().enumerate() {
        let k = 1.0 + bump * (hash01(seed, i as u64) - 0.5) * 2.0;
        m.v(c + v3(d.x * rx * k, d.y * rx * k, d.z * rz * k));
    }
    for f in &faces {
        let (a, b, cc) = (m.pos[(base + f[0]) as usize], m.pos[(base + f[1]) as usize], m.pos[(base + f[2]) as usize]);
        let n = (b - a).cross(cc - a);
        let mid = (a + b + cc) * (1.0 / 3.0) - c;
        if n.dot(mid) >= 0.0 {
            m.t(base + f[0], base + f[1], base + f[2]);
        } else {
            m.t(base + f[0], base + f[2], base + f[1]);
        }
    }
}

/// Crown radius as a share of the half width at height share `t` of the crown.
fn prof(form: Form, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let ell = |u: f64| (1.0 - (2.0 * u - 1.0).powi(2)).max(0.0).sqrt();
    match form {
        Form::Round => ell(t.powf(0.85)),
        Form::Oval => ell(t),
        Form::Conical => (1.0 - t).powf(0.9),
        Form::Columnar => (1.0 - (2.0 * t - 1.0).abs().powi(3)).max(0.0).sqrt(),
        Form::Weeping => (PI * t.powf(0.7)).sin().max(0.0).powf(0.7),
        Form::Vase => (0.28 + 0.72 * t) * (1.0 - 0.7 * t.powi(8)),
        Form::Spreading => ell(t.powf(1.1)),
        Form::Palm => 0.1,
    }
}

/// What is decided once per tree and shared by all levels of detail.
struct Look {
    lean: V2,
    amp: [f64; 2],
    ph: [f64; 2],
    /// Seed of the fine bumps.
    bump: u64,
}

impl Look {
    fn of(s: &Spec) -> Look {
        let mut r = Rng::new(s.seed, 0);
        let lean_r = s.crown * 0.07 * r.f();
        let a = r.r(0.0, TAU);
        Look {
            lean: v2(lean_r * a.cos(), lean_r * a.sin()),
            amp: [r.r(0.06, 0.14), r.r(0.03, 0.08)],
            ph: [r.r(0.0, TAU), r.r(0.0, TAU)],
            bump: r.next(),
        }
    }
    /// Uneven crown: radius factor around the tree.
    fn modul(&self, th: f64) -> f64 {
        1.0 + self.amp[0] * (th + self.ph[0]).sin() + self.amp[1] * (2.0 * th + self.ph[1]).sin()
    }
}

struct Cl {
    c: V3,
    rx: f64,
    rz: f64,
}

fn z_factor(form: Form) -> f64 {
    match form {
        Form::Columnar => 1.9,
        Form::Oval => 1.15,
        Form::Spreading => 0.6,
        Form::Round => 0.85,
        _ => 1.0,
    }
}

/// Cluster sites of a broadleaf crown, in a low-discrepancy order: every second one is still
/// spread over the whole crown.
fn clusters(s: &Spec, lk: &Look) -> Vec<Cl> {
    let mut r = Rng::new(s.seed, 2);
    let (z0, z1) = (s.clear, s.height);
    let depth = z1 - z0;
    let rr = s.crown / 2.0;
    let n = match s.form {
        Form::Weeping => 16,
        Form::Columnar => 20,
        Form::Spreading => 22,
        Form::Oval => 24,
        _ => 26,
    };
    let (off_t, off_a) = (r.f(), r.r(0.0, TAU));
    let base = 0.5 * (0.55 * rr + 0.2 * depth);
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let t = 0.08 + 0.84 * (k as f64 * 0.618_033_988_7 + off_t).fract();
        let th = off_a + k as f64 * 2.399_963;
        let env = prof(s.form, t) * rr * lk.modul(th);
        let cr = (base * r.r(0.85, 1.15) * (0.9 + 0.1 * lk.modul(th))).min(0.62 * rr).max(0.12 * s.crown);
        let rho = (env - cr * 0.7).max(0.0) * r.r(0.55, 1.0);
        let rz = cr * z_factor(s.form);
        let mut z = z0 + t * depth;
        // the bumps swell a cluster by up to a fifth: keep it inside the tree's height
        z = z.max(z0 + 0.3 * rz).max(0.2 + 1.3 * rz).min(z1 - 1.4 * rz);
        out.push(Cl { c: v3(lk.lean.x + rho * th.cos(), lk.lean.y + rho * th.sin(), z), rx: cr, rz });
    }
    if s.form == Form::Weeping {
        // curtains of hanging growth round the crown
        let m = 8;
        let len = depth * 0.62;
        for k in 0..m {
            let th = off_a + TAU * k as f64 / m as f64 + r.r(-0.2, 0.2);
            let rho = rr * 0.82 * lk.modul(th) * r.r(0.85, 1.0);
            let rz = len * r.r(0.45, 0.55);
            let z = (z0 + rz).max(z1 - depth * 0.45 - rz * 0.2);
            out.push(Cl { c: v3(lk.lean.x + rho * th.cos(), lk.lean.y + rho * th.sin(), z.min(z1 - 1.4 * rz)), rx: rr * 0.2, rz });
        }
    }
    out
}

/// Distance from the trunk to the far edge of the crown discs along the angle `th`.
fn reach(discs: &[(f64, f64, f64)], floor: f64, th: f64) -> f64 {
    let (u, q) = ((th.cos(), th.sin()), (-th.sin(), th.cos()));
    let mut best = floor;
    for &(cx, cy, r) in discs {
        let (s, p) = (cx * u.0 + cy * u.1, cx * q.0 + cy * q.1);
        if p.abs() < r {
            best = best.max(s + (r * r - p * p).sqrt());
        }
    }
    best
}

/// Plan symbol of the crown by species: a conifer is a star (tips on the crown edge, rays from
/// the trunk to them), a palm a rosette of fronds, any other tree a crown outline of lobes, each
/// its own reach and depth as drawn by hand, with branch spokes and, finer, a broken inner edge
/// of the leaf mass. The radius of every shape follows the crown's own reach, so the symbol is
/// as large as the (scaled) crown; a palm has no crown discs along its fronds, so it takes the
/// crown radius itself. Above the coarse level a dot marks the trunk of a broadleaf or conifer.
fn symbol(form: Form, discs: &[(f64, f64, f64)], floor: f64, crown_r: f64, seed: u64, lod: Lod) -> Vec<(V2, V2)> {
    let mut r = Rng::new(seed, 11);
    let off = r.r(0.0, TAU);
    let at = |th: f64, len: f64| v2(th.cos() * len, th.sin() * len);
    let close = |pts: &[V2]| -> Vec<(V2, V2)> { (0..pts.len()).map(|k| (pts[k], pts[(k + 1) % pts.len()])).collect() };
    match form {
        Form::Conical | Form::Columnar => {
            let k = match lod {
                Lod::Coarse => 7,
                Lod::Medium => 9,
                Lod::Fine => 11,
            };
            let mut pts = vec![];
            let mut out = vec![];
            for i in 0..k {
                let th = off + TAU * i as f64 / k as f64;
                let tip = at(th, reach(discs, floor, th));
                let vth = th + TAU / (2 * k) as f64;
                pts.push(tip);
                pts.push(at(vth, 0.55 * reach(discs, floor, vth)));
                out.push((at(th, floor), tip * 0.8));
            }
            let mut star = close(&pts);
            star.extend(out);
            if lod != Lod::Coarse {
                star.extend(trunk_dot(floor));
            }
            star
        }
        Form::Palm => {
            let m = match lod {
                Lod::Coarse => 6,
                Lod::Medium => 8,
                Lod::Fine => 10,
            };
            let mut out = vec![];
            for i in 0..m {
                let th = off + TAU * i as f64 / m as f64 + r.r(-0.12, 0.12);
                let len = crown_r * r.r(0.85, 1.05);
                let (tip, root) = (at(th, len), at(th, floor));
                let (u, n) = (at(th, 1.0), at(th + PI / 2.0, 1.0));
                let mid = u * (0.55 * len);
                let (a, b) = (mid + n * (0.14 * len), mid - n * (0.14 * len));
                out.extend([(root, a), (a, tip), (tip, b), (b, root)]);
            }
            out
        }
        _ => {
            let (lobes, seg) = match lod {
                // coarse: 8 lobes, so outline, spokes and an 8-sided trunk ring stay within 40 segments
                Lod::Coarse => (8, 3),
                Lod::Medium => (14, 4),
                Lod::Fine => (18, 5),
            };
            let n = lobes * seg;
            // every lobe its own reach and depth: a crown drawn by hand, not a cog wheel
            let lobe: Vec<(f64, f64)> = (0..lobes).map(|_| (r.r(LOBE_REACH.0, LOBE_REACH.1), r.r(LOBE_DIP.0, LOBE_DIP.1))).collect();
            let pts: Vec<V2> = (0..n)
                .map(|j| {
                    let th = off + TAU * j as f64 / n as f64;
                    let t = (j % seg) as f64 / seg as f64;
                    let (amp, dip) = lobe[j / seg];
                    // a lobe is a bump: full radius at its middle, pinched at the joints
                    at(th, reach(discs, floor, th) * amp * (1.0 - dip + dip * (PI * (t + 0.5 / seg as f64)).sin()))
                })
                .collect();
            let mut out = close(&pts);
            out.extend(spokes(discs, floor, seed, lod));
            if lod != Lod::Coarse {
                // the inner edge of the leaf mass on every other lobe, as a pen breaks it
                for i in (0..lobes).step_by(2) {
                    let k = i * seg;
                    out.extend((k..k + seg - 1).map(|j| (pts[j] * INNER_EDGE, pts[j + 1] * INNER_EDGE)));
                }
                out.extend(trunk_dot(floor));
            }
            out
        }
    }
}

/// Branch pattern of the plan symbol: spokes from the trunk towards the crown edge, forked at
/// the finer levels, so a tree reads as a tree and not as a bare circle.
fn spokes(discs: &[(f64, f64, f64)], floor: f64, seed: u64, lod: Lod) -> Vec<(V2, V2)> {
    let (n, forks) = match lod {
        Lod::Coarse => (6, false),
        Lod::Medium => (9, true),
        Lod::Fine => (13, true),
    };
    let mut r = Rng::new(seed, 9);
    let off = r.r(0.0, TAU);
    let mut out = vec![];
    for k in 0..n {
        let th = off + TAU * k as f64 / n as f64 + r.r(-0.3, 0.3);
        let len = (reach(discs, floor, th) * r.r(0.55, 0.85)).max(floor);
        let dir = v2(th.cos(), th.sin());
        out.push((dir * floor, dir * len));
        if forks {
            let at = dir * (len * 0.6);
            for side in [-1.0, 1.0] {
                let a = th + side * r.r(0.4, 0.7);
                let d = v2(a.cos(), a.sin());
                let mut l = len * r.r(0.3, 0.45);
                // a twig stays inside the crown outline along its whole length
                let inside = |l: f64| [0.5, 1.0].iter().all(|t| {
                    let e = at + d * (l * t);
                    e.len() <= 0.92 * reach(discs, floor, e.y.atan2(e.x))
                });
                for _ in 0..6 {
                    if inside(l) {
                        break;
                    }
                    l *= 0.7;
                }
                if !inside(l) {
                    l = 0.0;
                }
                out.push((at, at + d * l));
            }
        }
    }
    out
}

/// Reach of a lobe of the broadleaf plan outline, as a share of the crown's reach.
const LOBE_REACH: (f64, f64) = (0.9, 1.04);
/// Depth of the pinch between two lobes, as a share of the reach.
const LOBE_DIP: (f64, f64) = (0.1, 0.24);
/// Inner edge of the leaf mass, as a share of the outline.
const INNER_EDGE: f64 = 0.8;

/// A dot inside the trunk circle: a small hexagon and its three diameters, drawn as lines.
fn trunk_dot(floor: f64) -> Vec<(V2, V2)> {
    let d = 0.55 * floor;
    let p = |k: usize| v2(d * (TAU * k as f64 / 6.0).cos(), d * (TAU * k as f64 / 6.0).sin());
    let mut out: Vec<(V2, V2)> = (0..6).map(|k| (p(k), p((k + 1) % 6))).collect();
    out.extend((0..3).map(|k| (p(k), p(k + 3))));
    out
}

fn circle_lines(r: f64, n: usize) -> Vec<(V2, V2)> {
    let p = |k: usize| v2(r * (TAU * k as f64 / n as f64).cos(), r * (TAU * k as f64 / n as f64).sin());
    (0..n).map(|k| (p(k), p((k + 1) % n))).collect()
}

fn env_volume(s: &Spec) -> f64 {
    let (n, rr) = (24, s.crown / 2.0);
    let dz = (s.height - s.clear) / n as f64;
    let mut v = 0.0;
    for i in 0..n {
        let r = prof(s.form, (i as f64 + 0.5) / n as f64) * rr;
        v += PI * r * r * dz;
    }
    v * 0.6 * s.leaf
}

/// Stacked skirts of a conifer.
fn conifer(s: &Spec, lk: &Look, lod: Lod) -> (Soup, Vec<(f64, f64, f64)>) {
    let mut m = Soup::default();
    let mut r = Rng::new(s.seed, 3);
    let (n, sides) = match lod {
        Lod::Coarse => (4, 6),
        Lod::Medium => (6, 8),
        Lod::Fine => (9, 11),
    };
    let (z0, z1, rr) = (s.clear, s.height, s.crown / 2.0);
    let depth = z1 - z0;
    // the random numbers are drawn for the fine count so coarse tiers match the fine ones
    let mut discs = vec![];
    for i in 0..n {
        let t = i as f64 / n as f64;
        let zb = z0 + depth * t * 0.9;
        let h = (depth / n as f64 * 2.1).min(z1 - zb);
        let rad = rr * prof(Form::Conical, t + 0.4 / n as f64) * lk.modul(i as f64 * 1.7);
        let off = r.r(0.0, TAU);
        let (cx, cy) = (lk.lean.x * (zb / s.height), lk.lean.y * (zb / s.height));
        let mut ring = vec![];
        for j in 0..sides {
            let a = off + TAU * j as f64 / sides as f64;
            let k = (0.82 + 0.28 * r.f()) * if j % 2 == 0 { 1.0 } else { 0.8 };
            let q = rad * k;
            ring.push(m.v(v3(cx + q * a.cos(), cy + q * a.sin(), zb - 0.08 * q)));
        }
        let apex = m.v(v3(cx, cy, zb + h));
        let centre = m.v(v3(cx, cy, zb + 0.1 * h));
        for j in 0..sides {
            let k = (j + 1) % sides;
            m.t(ring[j], ring[k], apex);
            m.t(centre, ring[k], ring[j]);
        }
        discs.push((cx, cy, rad * 0.93));
    }
    if rich(s) && lod != Lod::Coarse && !has_cards(s, lod) {
        boughs(&mut m, s, lk, lod);
    }
    (m, discs)
}

/// Fronds of a palm round the top of the trunk at `top`.
fn fronds(s: &Spec, lk: &Look, lod: Lod, top: V3) -> (Soup, Vec<(f64, f64, f64)>) {
    let mut m = Soup::default();
    let mut r = Rng::new(s.seed, 4);
    let (n, segs) = match lod {
        Lod::Coarse => (6, 1),
        Lod::Medium => (9, 2),
        Lod::Fine => (14, 5),
    };
    let rr = s.crown / 2.0;
    let mut discs = vec![];
    for i in 0..n {
        let a = TAU * i as f64 / n as f64 + r.r(-0.2, 0.2);
        let len = rr * r.r(0.9, 1.1) * lk.modul(a);
        let rise = len * r.r(0.4, 0.7);
        let w = (len * 0.07).max(0.02);
        let mut path = vec![];
        let mut rad = vec![];
        for k in 0..=segs {
            let u = k as f64 / segs as f64;
            let rho = len * u;
            let z = rise * u * 1.5 - rise * 1.9 * u * u + len * 0.05;
            path.push(top + v3(rho * a.cos(), rho * a.sin(), z));
            rad.push(w * (1.0 - 0.85 * u));
        }
        tube(&mut m, &path, &rad, 3, true);
        let tip = path[path.len() - 1];
        discs.push((tip.x, tip.y, len * 0.22));
    }
    (m, discs)
}

struct Trunk {
    height: f64,
    r0: f64,
    lean: V2,
    taper: f64,
    wob: f64,
    ph: f64,
}

impl Trunk {
    fn at(&self, f: f64) -> V3 {
        let w = (f * 5.0 + self.ph).sin() * self.wob * f.min(1.0);
        let k = f.powf(1.7);
        v3(self.lean.x * k + w, self.lean.y * k - w * 0.6, f * self.height)
    }
    fn r(&self, f: f64) -> f64 {
        let flare = 1.0 + 0.25 * (1.0 - (f * 8.0).min(1.0));
        (self.r0 * (1.0 - self.taper * f) * flare).max(self.r0 * 0.06)
    }
}

fn branch_rise(form: Form, r: &mut Rng) -> f64 {
    let deg = match form {
        Form::Vase => r.r(55.0, 75.0),
        Form::Columnar => r.r(70.0, 82.0),
        Form::Spreading => r.r(12.0, 28.0),
        Form::Weeping => r.r(35.0, 55.0),
        _ => r.r(30.0, 55.0),
    };
    deg.to_radians()
}

/// Where the palm's trunk ends and the fronds start.
fn palm_top(s: &Spec) -> f64 {
    s.height * 0.97 - 0.15 * s.crown
}

/// The trunk of a tree and the height it reaches, with the generator its branches go on with.
fn trunk_of(s: &Spec, lk: &Look) -> (Trunk, f64, Rng) {
    let mut r = Rng::new(s.seed, 1);
    let palm = s.form == Form::Palm;
    let conic = s.form == Form::Conical;
    let top_z = match s.form {
        Form::Palm => palm_top(s),
        Form::Conical => s.height * 0.96,
        Form::Columnar => s.height * 0.9,
        _ => s.clear + (s.height - s.clear) * 0.8,
    };
    let tr = Trunk {
        height: top_z,
        r0: s.trunk / 2.0,
        lean: if palm { lk.lean * 1.8 } else { lk.lean },
        taper: if conic { 0.92 } else if palm { 0.25 } else { 0.5 },
        wob: if palm { 0.0 } else { s.trunk * 0.25 * r.f() },
        ph: r.r(0.0, TAU),
    };
    (tr, top_z, r)
}

/// Thin ribs up the clear trunk, dark against the bark: none at the coarse level.
fn streak(s: &Spec, lk: &Look, lod: Lod) -> Soup {
    let mut m = Soup::default();
    let n = match lod {
        Lod::Coarse => return m,
        Lod::Medium => 3,
        Lod::Fine => 5,
    };
    let (tr, top_z, _) = trunk_of(s, lk);
    let up = if s.form == Form::Palm { 0.95 } else { (s.clear / top_z).clamp(0.25, 0.95) };
    let mut r = Rng::new(s.seed, 3);
    for i in 0..n {
        let az = (i as f64 + 0.4 * r.f()) * TAU / n as f64;
        let (mut path, mut rad) = (vec![], vec![]);
        for k in 0..4 {
            let f = up * k as f64 / 3.0;
            let rt = tr.r(f);
            path.push(tr.at(f) + v3(az.cos() * rt * 0.97, az.sin() * rt * 0.97, 0.0));
            rad.push((rt * 0.12).max(0.004));
        }
        tube(&mut m, &path, &rad, 4, true);
    }
    m
}

/// Outer and top lobes of the foliage, copied slightly larger so they cover the originals.
fn light(s: &Spec, lk: &Look, lod: Lod, tones: &OnceLock<[Soup; 3]>) -> Soup {
    let tones = || tones.get_or_init(|| tones_of(s, lk, lod));
    if has_cards(s, lod) {
        return tones()[2].clone();
    }
    let mut m = Soup::default();
    if s.leaf < 0.05 || lod == Lod::Coarse || matches!(s.form, Form::Conical | Form::Palm) {
        return m;
    }
    let cl = clusters(s, lk);
    let (top, out) = (s.clear + LIT_TOP * (s.height - s.clear), LIT_OUT * s.crown / 2.0);
    for (k, c) in cl.iter().enumerate() {
        if (k as f64) >= cl.len() as f64 * s.leaf.max(0.3) + 1.0 || (c.c.z < top && c.c.x.hypot(c.c.y) < out) {
            continue;
        }
        match lod {
            Lod::Fine => blob(&mut m, c.c, c.rx * LIT_GROW, c.rz * LIT_GROW, 1, lk.bump ^ k as u64, 0.16),
            _ if k % 2 == 0 => blob(&mut m, c.c, c.rx * 1.25 * LIT_GROW, c.rz * 1.2 * LIT_GROW, 0, lk.bump ^ k as u64, 0.12),
            _ => {}
        }
    }
    m.append(&tones()[2]);
    m
}

/// A lobe is lit when it is in the top share of the crown or this share of the radius out.
const LIT_TOP: f64 = 0.6;
const LIT_OUT: f64 = 0.6;
const LIT_GROW: f64 = 1.04;

fn wood(s: &Spec, lk: &Look, lod: Lod) -> Soup {
    wood_tips(s, lk, lod).0
}

/// The wood and the ends of its branches and twigs.
fn wood_tips(s: &Spec, lk: &Look, lod: Lod) -> (Soup, Vec<V3>) {
    let mut m = Soup::default();
    let mut tips: Vec<V3> = vec![];
    let big = rich(s);
    let (rings, sides) = match lod {
        Lod::Coarse => (3, 5),
        Lod::Medium if big => (8, 10),
        Lod::Medium => (5, 8),
        Lod::Fine if big => (14, 12),
        Lod::Fine => (8, 12),
    };
    let palm = s.form == Form::Palm;
    let conic = s.form == Form::Conical;
    let (tr, top_z, mut r) = trunk_of(s, lk);
    let (mut path, mut rad) = (vec![], vec![]);
    for i in 0..rings {
        let f = i as f64 / (rings - 1) as f64;
        path.push(tr.at(f));
        rad.push(tr.r(f));
    }
    tube(&mut m, &path, &rad, sides, true);
    if conic && has_cards(s, lod) {
        // the boughs under the needle sprays
        for (_, path, rd) in bough_paths(s, lk, lod) {
            let rd: Vec<f64> = rd.iter().map(|x| (x * 0.3).max(0.015)).collect();
            branch(&mut m, &path, &rd, 3);
        }
    }
    if palm || conic || lod == Lod::Coarse {
        return (m, tips);
    }
    let cl = clusters(s, lk);
    let (_, lobes) = lobes_of(s, lk, lod, &cl);
    let bare = s.leaf < 0.2;
    let mut nb = match (lod, big) {
        (Lod::Fine, true) => 7,
        (Lod::Fine, false) => 7,
        (_, true) => 5,
        _ => 4,
    };
    if bare {
        nb = nb * 2 - 1;
    }
    let bsides = if lod == Lod::Fine { 6 } else { 4 };
    let (fs, fe) = ((s.clear / top_z * 0.85).min(0.9), 0.92);
    let rr = s.crown / 2.0;
    let depth = s.height - s.clear;
    let env = Env {
        axis: lk.lean,
        reach: rr * 0.92,
        top: s.height,
        floor: s.clear + 0.1,
    };
    if !lobes.is_empty() && big {
        let bn = nb.min(lobes.len());
        let mains: Vec<usize> = (0..bn).map(|i| i * lobes.len() / bn).collect();
        let mut joints: Vec<V3> = vec![];
        for &i in &mains {
            let c = lobes[i].c;
            let dh = (c.x - tr.at(0.5).x).hypot(c.y - tr.at(0.5).y);
            let fb = ((c.z - 0.35 * dh) / top_z).clamp(fs, fe);
            let (p0, rb) = (tr.at(fb), tr.r(fb) * 0.6);
            limb(&mut m, &mut joints, &mut tips, &mut r, &env, lod, 0, p0, c, rb, 0.0);
            tips.push(c);
        }
        for (_, l) in lobes.iter().enumerate().filter(|(i, _)| !mains.contains(i)) {
            let from = joints.iter().copied().min_by(|a, b| (*a - l.c).len().total_cmp(&(*b - l.c).len())).unwrap_or(l.c);
            let rb = tr.r(fe) * 0.25;
            let mut sink = vec![];
            limb(&mut m, &mut sink, &mut tips, &mut r, &env, lod, 2, from, l.c, rb, 0.0);
            tips.push(l.c);
        }
        return (m, tips);
    }
    if !lobes.is_empty() {
        // every lobe is reached: the main branches end in lobes spread over the crown, the
        // others are twigs from the nearest point of a main branch
        let bn = nb.min(lobes.len());
        let mains: Vec<usize> = (0..bn).map(|i| i * lobes.len() / bn).collect();
        let mut joints: Vec<V3> = vec![];
        for &i in &mains {
            let c = lobes[i].c;
            let dh = (c.x - tr.at(0.5).x).hypot(c.y - tr.at(0.5).y);
            let fb = ((c.z - 0.35 * dh) / top_z).clamp(fs, fe);
            let (p0, rb) = (tr.at(fb), tr.r(fb) * 0.6);
            let mid = p0 + (c - p0) * 0.5 + v3(0.0, 0.0, 0.1 * dh);
            branch(&mut m, &[p0, mid, c], &[rb, rb * 0.55, rb * 0.2], bsides);
            joints.extend([p0, mid, c]);
            tips.push(c);
        }
        for (_, l) in lobes.iter().enumerate().filter(|(i, _)| !mains.contains(i)) {
            let from = joints.iter().copied().min_by(|a, b| (*a - l.c).len().total_cmp(&(*b - l.c).len())).unwrap_or(l.c);
            let mid = from + (l.c - from) * 0.5 + v3(0.0, 0.0, 0.05 * (l.c - from).len());
            let rb = tr.r(fe) * 0.25;
            branch(&mut m, &[from, mid, l.c], &[rb, rb * 0.6, rb * 0.25], 4);
            tips.push(l.c);
        }
        return (m, tips);
    }
    for b in 0..nb {
        let fb = fs + (fe - fs) * (b as f64 * 0.618_033_988_7 + 0.13).fract();
        let az = b as f64 * 2.399_963 + r.r(-0.3, 0.3);
        let rise_a = branch_rise(s.form, &mut r);
        let (p0, rb) = (tr.at(fb), tr.r(fb) * 0.6);
        let t = ((p0.z - s.clear) / depth).clamp(0.0, 1.0);
        let reach = (rr * prof(s.form, t).max(0.3) * lk.modul(az) * r.r(0.7, 0.95)).max(0.2);
        let rise = (reach * rise_a.tan()).min((s.height - p0.z) * 0.9);
        let d = (az.cos(), az.sin());
        let droop = if s.form == Form::Weeping { rise * 1.6 } else { 0.0 };
        let pts = [
            p0,
            p0 + v3(d.0 * reach * 0.5, d.1 * reach * 0.5, rise * 0.55),
            p0 + v3(d.0 * reach, d.1 * reach, rise - droop),
        ];
        if big {
            let mut sink = vec![];
            limb(&mut m, &mut sink, &mut tips, &mut r, &env, lod, 0, pts[0], pts[2], rb, droop / reach.max(0.1));
            continue;
        }
        branch(&mut m, &pts, &[rb, rb * 0.55, rb * 0.2], bsides);
        if lod == Lod::Fine {
            let twigs = if bare { 3 } else { 2 };
            for k in 0..twigs {
                let a2 = az + (k as f64 - (twigs as f64 - 1.0) / 2.0) * 0.8;
                let (q, l) = (pts[1], reach * 0.45);
                let tw = [
                    q,
                    q + v3(a2.cos() * l * 0.5, a2.sin() * l * 0.5, l * 0.25),
                    q + v3(a2.cos() * l, a2.sin() * l, l * 0.3 - droop * 0.2),
                ];
                branch(&mut m, &tw, &[rb * 0.4, rb * 0.25, rb * 0.1], 4);
            }
        }
    }
    (m, tips)
}

/// One blob of the broadleaf crown as it is drawn at a level.
struct Lobe {
    c: V3,
    rx: f64,
    rz: f64,
    sub: u32,
    amp: f64,
    /// Index of the cluster it stands for: the seed of its bumps.
    k: usize,
}

/// What of an ellipsoid blob is surely solid: its mesh is inscribed (an icosahedron of the first
/// level reaches 0.79 of the radius) and bumped by up to a fifth.
const SOLID: f64 = 0.65;

fn solid(l: &Lobe) -> Ell {
    Ell { c: l.c, rx: l.rx * SOLID, rz: l.rz * SOLID }
}

/// The core (coarse level only) and the lobes drawn at `lod`; none for a bare, conifer or palm
/// crown. At the coarse level every lump is drawn pulled towards the core until their solid
/// parts overlap, so none floats.
fn lobes_of(s: &Spec, lk: &Look, lod: Lod, cl: &[Cl]) -> (Option<Lobe>, Vec<Lobe>) {
    if s.leaf < 0.05 || matches!(s.form, Form::Conical | Form::Palm) {
        return (None, vec![]);
    }
    // fewer leaves, fewer clusters: every k-th of the spread order stays
    let keep = |k: usize, step: usize| k % step == 0 && (k as f64) < cl.len() as f64 * s.leaf.max(0.3) + 1.0;
    let mut out = vec![];
    match lod {
        Lod::Fine => {
            for (k, c) in cl.iter().enumerate().filter(|(k, _)| keep(*k, 1)) {
                out.push(Lobe { c: c.c, rx: c.rx, rz: c.rz, sub: 1, amp: 0.16, k });
            }
            (None, out)
        }
        Lod::Medium => {
            for (k, c) in cl.iter().enumerate().filter(|(k, _)| keep(*k, 2)) {
                out.push(Lobe { c: c.c, rx: c.rx * 1.25, rz: c.rz * 1.2, sub: 0, amp: 0.12, k });
            }
            (None, out)
        }
        Lod::Coarse => {
            // a few crown lumps round a spindle, so the silhouette is lobed, not a barrel; the
            // foliage share thins the crown here too: fewer lumps, a slimmer spindle
            let (z0, z1, rr) = (s.clear, s.height, s.crown / 2.0);
            let lumps = ((4.0 * s.leaf).round() as usize).clamp(1, 4);
            // an icosahedron reaches 0.85 of its radius along z: centred at 0.54 of the crown
            // depth, the core spans 0.15..0.93 of it, so the crown reaches its top at every form
            let core = Lobe {
                c: v3(lk.lean.x, lk.lean.y, z0 + 0.54 * (z1 - z0)),
                rx: 0.42 * rr * prof(s.form, 0.5).max(0.35) * s.leaf.max(0.5),
                rz: 0.46 * (z1 - z0),
                sub: 0,
                amp: 0.0,
                k: 0,
            };
            for (k, c) in cl.iter().take(lumps).enumerate() {
                let mut l = Lobe { c: c.c, rx: c.rx * 1.2, rz: c.rz * 1.2, sub: 0, amp: 0.1, k };
                for step in 0..=20 {
                    l.c = core.c + (c.c - core.c) * (1.0 - step as f64 * 0.05);
                    if solid(&core).meets(&solid(&l)) {
                        break;
                    }
                }
                out.push(l);
            }
            (Some(core), out)
        }
    }
}

/// An ellipsoid of the solid part of a blob, for checking that the pieces of a tree touch.
#[derive(Clone, Copy, Debug)]
pub struct Ell {
    pub c: V3,
    pub rx: f64,
    pub rz: f64,
}

impl Ell {
    pub fn contains(&self, p: V3) -> bool {
        ((p.x - self.c.x) / self.rx).powi(2) + ((p.y - self.c.y) / self.rx).powi(2) + ((p.z - self.c.z) / self.rz).powi(2) <= 1.0
    }

    /// Some point of the line between the centres is inside both.
    pub fn meets(&self, o: &Ell) -> bool {
        (0..=32).any(|i| {
            let p = self.c + (o.c - self.c) * (i as f64 / 32.0);
            self.contains(p) && o.contains(p)
        })
    }
}

/// How the parts of a broadleaf tree join at a level: the core (coarse), the lobes drawn, and the
/// ends of the branches and twigs (medium and fine). Every lobe meets the core or holds a tip.
pub struct Anatomy {
    pub core: Option<Ell>,
    pub lobes: Vec<Ell>,
    pub tips: Vec<V3>,
}

pub fn anatomy(s: &Spec, lod: Lod) -> Anatomy {
    let lk = Look::of(s);
    let cl = clusters(s, &lk);
    let (core, lobes) = lobes_of(s, &lk, lod, &cl);
    let tips = if lod == Lod::Coarse { vec![] } else { wood_tips(s, &lk, lod).1 };
    Anatomy { core: core.as_ref().map(solid), lobes: lobes.iter().map(solid).collect(), tips }
}

/// The crown discs the plan outline follows; `leaf` thins the foliage, not the discs.
fn discs_of(s: &Spec, lk: &Look, lod: Lod) -> Vec<(f64, f64, f64)> {
    match s.form {
        Form::Conical => conifer(s, lk, lod).1,
        Form::Palm => palm_crown(s, lk, lod).1,
        _ => clusters(s, lk).iter().map(|c| (c.c.x, c.c.y, c.rx)).collect(),
    }
}

fn palm_crown(s: &Spec, lk: &Look, lod: Lod) -> (Soup, Vec<(f64, f64, f64)>) {
    let top = Trunk {
        height: palm_top(s),
        r0: 0.0,
        lean: lk.lean * 1.8,
        taper: 0.0,
        wob: 0.0,
        ph: 0.0,
    }
    .at(1.0);
    fronds(s, lk, lod, top)
}

/// The foliage in leaf tone, and its crown discs when it is in leaf.
fn foliage(s: &Spec, lk: &Look, lod: Lod, tones: &OnceLock<[Soup; 3]>) -> (Soup, Vec<(f64, f64, f64)>) {
    if s.leaf < 0.05 {
        return (Soup::default(), vec![]);
    }
    let tones = || tones.get_or_init(|| tones_of(s, lk, lod));
    if s.form == Form::Conical {
        let (m, discs) = conifer(s, lk, lod);
        if has_cards(s, lod) {
            let [dark, leaf, _] = tones();
            let mut leaf = leaf.clone();
            leaf.append(dark);
            return (leaf, discs);
        }
        return (m, discs);
    }
    if s.form == Form::Palm {
        return palm_crown(s, lk, lod);
    }
    let cl = clusters(s, lk);
    let discs: Vec<(f64, f64, f64)> = cl.iter().map(|c| (c.c.x, c.c.y, c.rx)).collect();
    if has_cards(s, lod) {
        return (tones()[1].clone(), discs);
    }
    let mut m = Soup::default();
    let (core, lobes) = lobes_of(s, lk, lod, &cl);
    for l in core.iter().chain(&lobes) {
        blob(&mut m, l.c, l.rx, l.rz, l.sub, lk.bump ^ l.k as u64, l.amp);
    }
    m.append(&tones()[1]);
    (m, discs)
}

/// The inner crown of a broadleaf tree: one dark mass at the heart of the foliage.
fn shade(s: &Spec, lk: &Look, lod: Lod, tones: &OnceLock<[Soup; 3]>) -> Soup {
    let tones = || tones.get_or_init(|| tones_of(s, lk, lod));
    if has_cards(s, lod) && s.form == Form::Conical {
        // the dense heart of a spruce: its skirts drawn in, dark between the boughs (a solid, so
        // apart from the cards, whose shade share goes with the leaf tone)
        let (mut core, _) = conifer(s, lk, lod);
        for p in &mut core.pos {
            let f = p.z / s.height;
            let (ax, ay) = (lk.lean.x * f, lk.lean.y * f);
            *p = v3(ax + (p.x - ax) * CONIFER_CORE, ay + (p.y - ay) * CONIFER_CORE, p.z);
        }
        return core;
    }
    if has_cards(s, lod) {
        return tones()[0].clone();
    }
    let mut m = Soup::default();
    if s.leaf < 0.05 || lod == Lod::Coarse || matches!(s.form, Form::Conical | Form::Palm) {
        return m;
    }
    let (z0, z1, rr) = (s.clear, s.height, s.crown / 2.0);
    let core = 0.45 * rr * prof(s.form, 0.5).max(0.35) * s.leaf.max(0.5);
    let sub = if lod == Lod::Fine { 1 } else { 0 };
    blob(&mut m, v3(lk.lean.x, lk.lean.y, 0.5 * (z0 + z1)), core, 0.4 * (z1 - z0), sub, lk.bump, 0.1);
    m.append(&tones()[0]);
    m
}

/// Plan position of the (leaning) trunk axis at height `z`; the trunk ends at its top.
pub fn trunk_axis(s: &Spec, z: f64) -> V2 {
    let (tr, top_z, _) = trunk_of(s, &Look::of(s));
    let p = tr.at((z / top_z.max(1e-9)).clamp(0.0, 1.0));
    v2(p.x, p.y)
}

/// A far picture of a tree: two crossed cards and a flat disc cut to the crown outline, and a
/// stub trunk; under a hundred triangles. Returns the wood and the crown.
pub fn impostor(s: &Spec) -> (Grown, Grown) {
    let lk = Look::of(s);
    let mut wood = Soup::default();
    let mut crown = Soup::default();
    let (tr, top_z, _) = trunk_of(s, &lk);
    let up = if s.form == Form::Palm { 1.0 } else { (s.clear / top_z).clamp(0.2, 1.0) };
    let (path, rad): (Vec<V3>, Vec<f64>) = (0..3).map(|i| (tr.at(up * i as f64 / 2.0), tr.r(up * i as f64 / 2.0))).unzip();
    tube(&mut wood, &path, &rad, 4, true);
    if s.leaf >= 0.05 {
        let (z0, z1, rr) = (s.clear, s.height, s.crown / 2.0);
        let depth = z1 - z0;
        let mut r = Rng::new(s.seed, 13);
        let turn = r.r(0.0, PI);
        let w = |t: f64, th: f64| match s.form {
            Form::Palm => rr * 0.9,
            _ => rr * prof(s.form, t) * lk.modul(th) * 0.9,
        };
        let bands = 5;
        for card in 0..2 {
            let th = turn + card as f64 * PI / 2.0;
            let (c, sn) = (th.cos(), th.sin());
            let mut ring = vec![];
            for k in 0..=bands {
                let t = k as f64 / bands as f64;
                let z = if s.form == Form::Palm { z1 - 0.12 * s.crown * (1.0 - t) } else { z0 + t * depth };
                let (wl, wr) = (w(t, th + PI), w(t, th));
                ring.push((
                    crown.v(v3(lk.lean.x - c * wl, lk.lean.y - sn * wl, z)),
                    crown.v(v3(lk.lean.x + c * wr, lk.lean.y + sn * wr, z)),
                ));
            }
            for k in 0..bands {
                let (a, b) = (ring[k], ring[k + 1]);
                crown.t(a.0, a.1, b.1);
                crown.t(a.0, b.1, b.0);
            }
        }
        // the disc at the crown's widest
        let zm = if s.form == Form::Palm { z1 - 0.06 * s.crown } else { z0 + 0.5 * depth };
        let ctr = crown.v(v3(lk.lean.x, lk.lean.y, zm));
        let n = 8;
        let rim: Vec<u32> = (0..n)
            .map(|k| {
                let a = turn + TAU * k as f64 / n as f64;
                let rho = w(0.5, a);
                crown.v(v3(lk.lean.x + rho * a.cos(), lk.lean.y + rho * a.sin(), zm))
            })
            .collect();
        for k in 0..n {
            crown.t(ctr, rim[k], rim[(k + 1) % n]);
        }
    }
    let g = |m: Soup| Grown { volume: 0.0, pos: m.pos, tris: m.tris, plan: vec![] };
    (g(wood), g(crown))
}

/// One organ of the tree at a level of detail.
pub fn grow(s: &Spec, organ: Organ, lod: Lod) -> Grown {
    match GROVE.with(|g| g.borrow().clone()) {
        Some(g) => {
            let t = g.tree(s, lod);
            t.organs[organ as usize].get_or_init(|| grow_new(s, organ, lod, &t.tones)).clone()
        }
        None => grow_new(s, organ, lod, &OnceLock::new()),
    }
}

thread_local! {
    static GROVE: RefCell<Option<Arc<Grove>>> = const { RefCell::new(None) };
}

/// Trees kept by a [`Grove`]: the seasons of a species, which share one tree, stand up to a hundred
/// types apart in the built-in table.
const GROVE_MAX: usize = 128;

/// The trees grown within one piece of work (the check of a family, one build), so organs share
/// their leaf tones and types with the same measures share the tree. Bounded; gone with the work.
#[derive(Default)]
pub struct Grove(Mutex<VecDeque<Arc<Tree>>>);

struct Tree {
    key: ([u64; 7], Lod),
    tones: OnceLock<[Soup; 3]>,
    organs: [OnceLock<Grown>; 5],
}

impl Grove {
    fn tree(&self, s: &Spec, lod: Lod) -> Arc<Tree> {
        let of = |v: f64| v.to_bits();
        let key = ([s.form as u64, of(s.height), of(s.crown), of(s.trunk), of(s.clear), of(s.leaf), s.seed], lod);
        let mut trees = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(t) = trees.iter().rev().find(|t| t.key == key) {
            return t.clone();
        }
        if trees.len() >= GROVE_MAX {
            trees.pop_front();
        }
        let t = Arc::new(Tree { key, tones: OnceLock::new(), organs: Default::default() });
        trees.push_back(t.clone());
        t
    }

    /// Runs `f` with this grove on the thread; the one before comes back afterwards.
    pub fn within<R>(self: &Arc<Self>, f: impl FnOnce() -> R) -> R {
        struct Restore(Option<Arc<Grove>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let prev = self.0.take();
                GROVE.with(|g| *g.borrow_mut() = prev);
            }
        }
        let _restore = Restore(GROVE.with(|g| g.borrow_mut().replace(self.clone())));
        f()
    }

    /// The thread's grove, for loops that fan out to their own threads; a new one when there is none.
    pub fn current() -> Arc<Grove> {
        GROVE.with(|g| g.borrow().clone()).unwrap_or_default()
    }

    /// Runs `f` in the thread's grove, in a new one when there is none.
    pub fn shared<R>(f: impl FnOnce() -> R) -> R {
        Grove::current().within(f)
    }
}

fn grow_new(s: &Spec, organ: Organ, lod: Lod, tones: &OnceLock<[Soup; 3]>) -> Grown {
    let lk = Look::of(s);
    match organ {
        Organ::Wood => {
            let m = wood(s, &lk, lod);
            let volume = m.volume();
            let ring = if lod == Lod::Coarse { 8 } else { 12 };
            Grown { pos: m.pos, tris: m.tris, volume, plan: circle_lines(s.trunk / 2.0, ring) }
        }
        Organ::Light => {
            let m = light(s, &lk, lod, tones);
            Grown { pos: m.pos, tris: m.tris, volume: 0.0, plan: vec![] }
        }
        Organ::Streak => {
            let m = streak(s, &lk, lod);
            Grown { pos: m.pos, tris: m.tris, volume: 0.0, plan: vec![] }
        }
        Organ::Shade => {
            let m = shade(s, &lk, lod, tones);
            Grown { pos: m.pos, tris: m.tris, volume: 0.0, plan: vec![] }
        }
        Organ::Foliage => {
            // the outline shows the crown also when the tree is bare
            let full = Spec { leaf: s.leaf.max(0.3), ..*s };
            let (m, own) = foliage(s, &lk, lod, tones);
            // a crown in leaf already is the full one: grown once, not twice
            let discs = if full == *s { own } else { discs_of(&full, &lk, lod) };
            let plan = symbol(s.form, &discs, s.trunk / 2.0, s.crown / 2.0, s.seed, lod);
            let volume = if m.pos.is_empty() {
                0.0
            } else if s.form == Form::Palm {
                m.volume()
            } else {
                env_volume(s)
            };
            Grown { pos: m.pos, tris: m.tris, volume, plan }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The openness of a patch written plainly, ray by ray and lobe by lobe.
    fn exposure_plain(lobes: &[Lobe], skip: usize, p: V3, n: V3) -> f64 {
        let hits = |l: &Lobe, o: V3, d: V3| {
            let (p, q) = (v3((o.x - l.c.x) / l.rx, (o.y - l.c.y) / l.rx, (o.z - l.c.z) / l.rz), v3(d.x / l.rx, d.y / l.rx, d.z / l.rz));
            let (a, b, c) = (q.dot(q), p.dot(q), p.dot(p) - 1.0);
            let disc = b * b - a * c;
            disc > 0.0 && (-b + disc.sqrt()) / a > 0.0
        };
        let refv = if n.z.abs() > 0.9 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 0.0, 1.0) };
        let u = n.cross(refv).normalized();
        let w = n.cross(u);
        let mut open = 0.0;
        for k in 0..FAN {
            let a = TAU * k as f64 / FAN as f64;
            let tilt: f64 = if k % 2 == 0 { 0.5 } else { 0.9 };
            let d = (n * tilt.cos() + (u * a.cos() + w * a.sin()) * tilt.sin()).normalized();
            if !lobes.iter().enumerate().any(|(q, l)| q != skip && hits(l, p + n * 0.05, d)) {
                open += 1.0;
            }
        }
        (open / FAN as f64) * (0.55 + 0.45 * (n.z * 0.5 + 0.5))
    }

    /// The flat loops give the very bits of the plain ones on, in and off the lobes of real crowns.
    #[test]
    fn openness_and_cover_match_their_plain_form_bit_for_bit() {
        let (fan, mut near) = (fan(), vec![]);
        let (mut tones, mut covers, mut rays, mut n) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), 0);
        for form in [Form::Round, Form::Columnar, Form::Weeping, Form::Vase, Form::Spreading] {
            for (seed, height, crown, lod) in (0..6).flat_map(|k| [(k, 12.0, 8.0, Lod::Medium), (k, 20.0, 9.0, Lod::Fine)]) {
                let s = Spec { form, height, crown, trunk: 0.4, clear: 3.0, leaf: 1.0, seed };
                let lk = Look::of(&s);
                let lobes = lobes_of(&s, &lk, lod, &clusters(&s, &lk)).1;
                let mut r = Rng::new(seed, 99);
                for (j, l) in lobes.iter().enumerate() {
                    for _ in 0..40 {
                        let d = v3(r.r(-1.0, 1.0), r.r(-1.0, 1.0), r.r(-1.0, 1.0)).normalized();
                        let k = r.r(0.0, 1.3);
                        let p = l.c + v3(d.x * l.rx * k, d.y * l.rx * k, d.z * l.rz * k);
                        let want = exposure_plain(&lobes, j, p, d);
                        assert_eq!(exposure(&fan, &mut near, &lobes, j, p, d).to_bits(), want.to_bits(), "{form:?} {seed} {j}");
                        let depth = |o: &Lobe| (((p.x - o.c.x) / o.rx).powi(2) + ((p.y - o.c.y) / o.rx).powi(2) + ((p.z - o.c.z) / o.rz).powi(2)).sqrt();
                        let want_cover = lobes.iter().enumerate().filter(|(q, _)| *q != j).map(|(_, o)| depth(o)).fold(f64::MAX, f64::min);
                        assert_eq!(cover_depth(&lobes, j, p).to_bits(), want_cover.to_bits(), "{form:?} {seed} {j}");
                        tones.insert(want.to_bits());
                        covers.insert(want_cover.to_bits());
                        rays.insert((want / (0.55 + 0.45 * (d.z * 0.5 + 0.5)) * FAN as f64).round() as usize);
                        n += 1;
                    }
                }
            }
        }
        // a point with every ray blocked is 0 whatever its normal: only the others tell values apart
        assert!(n > 5000 && tones.len() > 1000 && covers.len() > 1000, "{n} points, {} tones, {} covers", tones.len(), covers.len());
        assert_eq!(rays.len(), FAN + 1, "open rays seen: {rays:?}");
        assert_eq!(cover_depth(&[], 0, v3(0.0, 0.0, 0.0)), f64::MAX);
    }

    /// A grove changes no organ, whatever grew before it, keeps a bounded number of trees and
    /// leaves the thread with the work.
    #[test]
    fn a_grove_gives_the_same_organs_and_stays_bounded() {
        let grove = Arc::new(Grove::default());
        let bits = |g: &Grown| {
            let mut b: Vec<u64> = g.pos.iter().flat_map(|p| [p.x, p.y, p.z]).map(f64::to_bits).collect();
            b.extend(g.plan.iter().flat_map(|(p, q)| [p.x, p.y, q.x, q.y]).map(f64::to_bits));
            b.push(g.volume.to_bits());
            (b, g.tris.clone())
        };
        for round in 0..2 {
            for (i, name) in Form::NAMES.iter().enumerate() {
                for (height, leaf) in [(12.0, 1.0), (12.0, 0.1), (12.0, 0.0), (2.0, 0.8), (6.0, 0.6), (2.0, 0.0)] {
                    let s = Spec { form: Form::from_name(name).unwrap(), height, crown: height * 0.6, trunk: 0.2, clear: 0.5, leaf, seed: i as u64 };
                    for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
                        for organ in [Organ::Light, Organ::Wood, Organ::Foliage, Organ::Shade, Organ::Streak] {
                            let kept = grove.within(|| grow(&s, organ, lod));
                            assert_eq!(bits(&kept), bits(&grow(&s, organ, lod)), "{round} {name} {height} {leaf} {organ:?} {lod:?}");
                        }
                    }
                }
            }
        }
        assert_eq!(grove.0.lock().unwrap().len(), GROVE_MAX);
        assert!(GROVE.with(|g| g.borrow().is_none()));
    }
}
