// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Analytical energy model of a project: spaces from the rooms, zones from the project's zones
//! (a room without one is a zone of its own), surfaces from the room outlines with the wall,
//! slab or roof that makes each of them, the other space or the outside or the ground behind
//! them, windows and doors in the walls, and constructions whose layers and U-values come
//! from the project's wall, slab and roof types and their materials (the layers alone, no
//! surface films). [`gbxml`] and [`idf`] write the same [`EnergyModel`].
//!
//! Geometry: a room's outline is its ring from `room_qty`, walls are found along each ring
//! edge the way the load calculation finds them, the space behind a wall is the room that
//! contains the point just behind it. An interior surface between two spaces exists once, owned
//! by the room with the smaller id (walls) or the upper room (floors); the writers give the
//! other side its mirror. The model is only read.

use std::collections::{HashMap, HashSet};

use ddc_geom::arc::ArcAxis;
use ddc_geom::math::{v2, Tol};
use ddc_model::Model;

pub mod gbxml;
pub mod idf;
#[cfg(test)]
mod tests;

/// A point in metres: x, y of the plan and the height above the project's zero.
pub type P3 = [f64; 3];

/// What lies behind a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    Outdoors,
    Ground,
    /// An interior surface with nothing on its other side (a wall marked interior to a void).
    Adiabatic,
    /// The space with this index.
    Space(usize),
}

/// The surface types of gbXML; EnergyPlus gets its own four from the tilt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfKind {
    ExteriorWall,
    InteriorWall,
    UndergroundWall,
    Roof,
    Ceiling,
    InteriorFloor,
    ExposedFloor,
    UndergroundSlab,
    SlabOnGrade,
    /// An open boundary between two spaces: a room outline edge with no wall.
    Air,
}

impl SurfKind {
    /// The gbXML `surfaceType`.
    pub fn gbxml(self) -> &'static str {
        match self {
            SurfKind::ExteriorWall => "ExteriorWall",
            SurfKind::InteriorWall => "InteriorWall",
            SurfKind::UndergroundWall => "UndergroundWall",
            SurfKind::Roof => "Roof",
            SurfKind::Ceiling => "Ceiling",
            SurfKind::InteriorFloor => "InteriorFloor",
            SurfKind::ExposedFloor => "ExposedFloor",
            SurfKind::UndergroundSlab => "UndergroundSlab",
            SurfKind::SlabOnGrade => "SlabOnGrade",
            SurfKind::Air => "Air",
        }
    }

    pub fn is_wall(self) -> bool {
        matches!(self, SurfKind::ExteriorWall | SurfKind::InteriorWall | SurfKind::UndergroundWall | SurfKind::Air)
    }

    pub fn is_floor(self) -> bool {
        matches!(
            self,
            SurfKind::InteriorFloor | SurfKind::ExposedFloor | SurfKind::UndergroundSlab | SurfKind::SlabOnGrade
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub room: i64,
    pub name: String,
    pub number: String,
    pub level: String,
    pub level_id: i64,
    /// Elevation of the floor, metres.
    pub z: f64,
    pub height: f64,
    pub area: f64,
    pub volume: f64,
    /// Index into [`EnergyModel::zones`].
    pub zone: usize,
    /// Outer ring, counter-clockwise.
    pub outline: Vec<(f64, f64)>,
    /// Holes of the outline, clockwise.
    pub holes: Vec<Vec<(f64, f64)>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub name: String,
    /// The project zone this is, `None` for the zone of a room that has none.
    pub zone_id: Option<i64>,
    pub spaces: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    pub thickness: f64,
    /// What the project's material says; `None` when it says nothing (nothing is made up).
    pub conductivity: Option<f64>,
    pub density: Option<f64>,
    pub specific_heat: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConKind {
    Opaque,
    Window,
    Door,
    /// A boundary with no wall (EnergyPlus `Construction:AirBoundary`).
    Air,
}

/// Layers run from the outside (the side the surface faces) to the inside.
#[derive(Clone, Debug, PartialEq)]
pub struct Construction {
    pub name: String,
    pub kind: ConKind,
    pub layers: Vec<usize>,
    /// W/(m2 K) of the layers alone, without surface films; `None` when a layer has no known
    /// conductivity or a layerless construction has no value given.
    pub u: Option<f64>,
    /// No project type stands behind it: a value of the project properties or the country, or none.
    pub default: bool,
    /// Solar heat gain coefficient of a window; `None` when none is given.
    pub shgc: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpeningKind {
    Window,
    Door,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    pub kind: OpeningKind,
    /// `opening:<id>`.
    pub source: String,
    pub construction: usize,
    /// Four corners, upper left first, counter-clockwise seen from outside.
    pub poly: Vec<P3>,
    pub width: f64,
    pub height: f64,
    pub area: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    /// `wall:<id>`, `slab:<id>`, `roof:<id>`, `room:<id>` (no building element behind it).
    pub source: String,
    pub kind: SurfKind,
    /// The space this surface belongs to; its outward normal points away from it.
    pub space: usize,
    pub boundary: Boundary,
    pub construction: usize,
    /// Counter-clockwise seen from outside the space.
    pub poly: Vec<P3>,
    pub area: f64,
    /// Degrees: 0 faces up, 90 vertical, 180 faces down.
    pub tilt: f64,
    /// Degrees clockwise from the plan's +Y of the outward normal.
    pub azimuth: f64,
    /// Lower left corner seen from outside (the minimum corner of a horizontal surface).
    pub origin: P3,
    pub width: f64,
    pub height: f64,
    pub openings: Vec<Opening>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnergyModel {
    pub name: String,
    /// Degrees from the plan's +Y to true north, counter-clockwise (as the load calculation reads it).
    pub north_deg: f64,
    pub spaces: Vec<Space>,
    pub zones: Vec<Zone>,
    pub surfaces: Vec<Surface>,
    pub constructions: Vec<Construction>,
    pub materials: Vec<Material>,
    pub warnings: Vec<String>,
}

/// Counts and areas of a model, for the status line, the tool answer and the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub spaces: usize,
    pub zones: usize,
    pub surfaces: usize,
    pub openings: usize,
    pub constructions: usize,
    pub materials: usize,
    pub floor_area: f64,
    pub exterior_wall_area: f64,
    pub window_area: f64,
}

/// Project properties (kind `project`, row 0) that give the numbers the types cannot.
pub const KEY_U_WALL: &str = "Energy.U.Wall";
pub const KEY_U_ROOF: &str = "Energy.U.Roof";
pub const KEY_U_FLOOR: &str = "Energy.U.Floor";
pub const KEY_U_WINDOW: &str = "Energy.U.Window";
pub const KEY_U_DOOR: &str = "Energy.U.Door";
pub const KEY_SHGC: &str = "Energy.SHGC";
/// Distance behind a wall face where the neighbouring room is looked for, metres.
/// A gap this short between wall ends is a corner, not an opening of the room.
const SHORT_GAP: f64 = 0.5;
const PROBE: f64 = 0.02;
/// Tolerance of "this edge lies on that wall face", metres.
const FACE_TOL: f64 = 1e-4;
/// Rooms this far above or below each other (gap between the top of one and the floor of the
/// other, metres) still face each other.
const STACK_GAP: f64 = 1.0;

impl EnergyModel {
    pub fn summary(&self) -> Summary {
        let mut s = Summary {
            spaces: self.spaces.len(),
            zones: self.zones.len(),
            surfaces: self.surfaces.len(),
            constructions: self.constructions.len(),
            materials: self.materials.len(),
            ..Default::default()
        };
        for sp in &self.spaces {
            s.floor_area += sp.area;
        }
        for su in &self.surfaces {
            if su.kind == SurfKind::ExteriorWall {
                s.exterior_wall_area += su.area;
            }
            for o in &su.openings {
                s.openings += 1;
                if o.kind == OpeningKind::Window {
                    s.window_area += o.area;
                }
            }
        }
        s
    }

    /// The area of every surface of `kind`.
    pub fn area_of(&self, kind: SurfKind) -> f64 {
        self.surfaces.iter().filter(|s| s.kind == kind).map(|s| s.area).sum()
    }
}

// ---- geometry -------------------------------------------------------------------------------

type V = (f64, f64);

fn signed_area(r: &[V]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>() / 2.0
}

fn inside(p: V, ring: &[V]) -> bool {
    let mut c = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + n - 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

/// A point inside the outer ring and outside the holes.
fn in_rings(p: V, rings: &[Vec<V>]) -> bool {
    rings.first().is_some_and(|o| inside(p, o)) && !rings[1..].iter().any(|h| inside(p, h))
}

/// A point surely inside the room: the centroid of the outer ring when it is inside, else a
/// point just inside the middle of an edge.
fn interior_point(rings: &[Vec<V>]) -> V {
    let outer = &rings[0];
    let n = outer.len() as f64;
    let c = (outer.iter().map(|p| p.0).sum::<f64>() / n, outer.iter().map(|p| p.1).sum::<f64>() / n);
    if in_rings(c, rings) {
        return c;
    }
    for i in 0..outer.len() {
        let (p, e) = (outer[i], outer[(i + 1) % outer.len()]);
        let (dx, dy) = (e.0 - p.0, e.1 - p.1);
        let l = dx.hypot(dy);
        if l < 1e-9 {
            continue;
        }
        for k in [0.05, 0.2, 0.5] {
            // the outer ring runs counter-clockwise: the room is to the left
            let q = ((p.0 + e.0) / 2.0 - dy / l * k, (p.1 + e.1) / 2.0 + dx / l * k);
            if in_rings(q, rings) {
                return q;
            }
        }
    }
    c
}

/// The outline and its holes as one polygon: each hole is joined to the ring by a cut along the
/// shortest link (outline counter-clockwise, holes clockwise).
fn slit(rings: &[Vec<V>]) -> Vec<V> {
    let mut out = rings[0].clone();
    for h in &rings[1..] {
        if h.len() < 3 {
            continue;
        }
        let mut best = (f64::INFINITY, 0, 0);
        for (j, o) in out.iter().enumerate() {
            for (k, q) in h.iter().enumerate() {
                let d = (o.0 - q.0).powi(2) + (o.1 - q.1).powi(2);
                if d < best.0 {
                    best = (d, j, k);
                }
            }
        }
        let (_, j, k) = best;
        let mut next = out[..=j].to_vec();
        for t in 0..=h.len() {
            next.push(h[(k + t) % h.len()]);
        }
        next.push(out[j]);
        next.extend_from_slice(&out[j + 1..]);
        out = next;
    }
    out
}

/// Which face of a curved wall the ring edge lies on: `Some(true)` the low one (its first layer
/// is then the inside), `Some(false)` the high one, `None` when the edge is not on the wall. The
/// edge may be one chord of the flattened face, so its middle may sit a sagitta off the arc.
fn arc_face(ax: &ArcAxis, w: &WallRow, ed: &Edge) -> Option<bool> {
    let pt = |t: f64| v2(ed.p.0 + ed.ed.0 * t, ed.p.1 + ed.ed.1 * t);
    let (p0, p1, pm) = (pt(0.0), pt(ed.len), pt(ed.len / 2.0));
    let (len, reach) = (ax.length(), 3e-3);
    for (lo_face, off) in [(true, w.lo), (false, w.hi)] {
        let r = ax.radius_at(off);
        if r <= 1e-6 {
            continue;
        }
        let ends = [p0, p1].iter().all(|q| {
            let s = ax.param_of(*q);
            ((*q - ax.center).len() - r).abs() <= reach && s >= -reach && s <= len + reach
        });
        let sag = ed.len * ed.len / (8.0 * r);
        if ends && ((pm - ax.center).len() - r).abs() <= sag + reach {
            return Some(lo_face);
        }
    }
    None
}

type Tri = [P3; 3];

/// Upward-facing triangles of a roof solid: its top.
fn roof_tris(m: &Model, id: i64) -> Vec<Tri> {
    let Ok(mesh) = m.roof_mesh(id) else { return vec![] };
    let at = |i: u32| mesh.positions.get(i as usize).map(|q| [q.x, q.y, q.z]);
    let mut out = vec![];
    for t in &mesh.triangles {
        let (Some(a), Some(b), Some(c)) = (at(t[0]), at(t[1]), at(t[2])) else { continue };
        let n = cross3(sub3(b, a), sub3(c, a));
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l > 1e-12 && n[2] / l > 0.05 {
            out.push([a, b, c]);
        }
    }
    out
}

fn sub3(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross3(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The height of the plane of `t` over `p`, when `p` is inside the triangle seen from above.
fn tri_z(t: &Tri, p: V) -> Option<f64> {
    let d = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]);
    if d.abs() < 1e-12 {
        return None;
    }
    let u = ((p.0 - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (p.1 - t[0][1])) / d;
    let v = ((t[1][0] - t[0][0]) * (p.1 - t[0][1]) - (p.0 - t[0][0]) * (t[1][1] - t[0][1])) / d;
    let e = -1e-9;
    if u < e || v < e || u + v > 1.0 - e {
        return None;
    }
    Some(t[0][2] + u * (t[1][2] - t[0][2]) + v * (t[2][2] - t[0][2]))
}

/// The roof top over `p`: the highest of the triangles that cover it.
fn z_on(tris: &[Tri], p: V) -> Option<f64> {
    tris.iter().filter_map(|t| tri_z(t, p)).fold(None, |a: Option<f64>, z| Some(a.map_or(z, |a| a.max(z))))
}

/// `z = a x + b y + c` through the points of the ring at heights `zs`, when they are on one plane.
fn fit_plane(ring: &[V], zs: &[f64]) -> Option<[f64; 3]> {
    let n = ring.len();
    let d2 = |i: usize, j: usize| (ring[i].0 - ring[j].0).powi(2) + (ring[i].1 - ring[j].1).powi(2);
    let j = (1..n).max_by(|&a, &b| d2(0, a).total_cmp(&d2(0, b)))?;
    let area = |k: usize| ((ring[j].0 - ring[0].0) * (ring[k].1 - ring[0].1) - (ring[k].0 - ring[0].0) * (ring[j].1 - ring[0].1)).abs();
    let k = (1..n).filter(|&k| k != j).max_by(|&a, &b| area(a).total_cmp(&area(b)))?;
    let dd = (ring[j].0 - ring[0].0) * (ring[k].1 - ring[0].1) - (ring[k].0 - ring[0].0) * (ring[j].1 - ring[0].1);
    if dd.abs() < 1e-6 {
        return None;
    }
    let (x1, y1, z1) = (ring[j].0 - ring[0].0, ring[j].1 - ring[0].1, zs[j] - zs[0]);
    let (x2, y2, z2) = (ring[k].0 - ring[0].0, ring[k].1 - ring[0].1, zs[k] - zs[0]);
    let a = (z1 * y2 - z2 * y1) / dd;
    let b = (x1 * z2 - x2 * z1) / dd;
    let c = zs[0] - a * ring[0].0 - b * ring[0].1;
    ring.iter().zip(zs).all(|(q, z)| (a * q.0 + b * q.1 + c - z).abs() <= 0.03).then_some([a, b, c])
}

/// `poly` clipped to the triangle seen from above (Sutherland-Hodgman against a convex shape).
fn clip_tri(poly: &[V], t: &Tri) -> Vec<V> {
    let mut tv: Vec<V> = t.iter().map(|p| (p[0], p[1])).collect();
    if signed_area(&tv) < 0.0 {
        tv.reverse();
    }
    let mut out = poly.to_vec();
    for i in 0..3 {
        let (a, b) = (tv[i], tv[(i + 1) % 3]);
        let side = |p: V| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        let input = std::mem::take(&mut out);
        for j in 0..input.len() {
            let (p, q) = (input[j], input[(j + 1) % input.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                let k = sp / (sp - sq);
                out.push((p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k));
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// The roof of a room under a sloped roof: the outline lifted onto the roof plane (less the
/// roof's thickness), or one piece for each roof facet when the outline spans several. `None`
/// when the roof does not cover the room or is level there.
fn pitched(tris: &[Tri], ring: &[V], thick: f64) -> Option<Vec<Vec<P3>>> {
    if tris.is_empty() || ring.len() < 3 {
        return None;
    }
    let zs: Vec<f64> = ring.iter().filter_map(|&q| z_on(tris, q)).collect();
    if zs.len() != ring.len() {
        return None;
    }
    let (lo, hi) = zs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, z| (a.0.min(*z), a.1.max(*z)));
    if hi - lo <= 0.03 {
        return None;
    }
    let lift = |q: V, a: f64, b: f64, c: f64| -> P3 { [q.0, q.1, a * q.0 + b * q.1 + c - thick * (1.0 + a * a + b * b).sqrt()] };
    if let Some([a, b, c]) = fit_plane(ring, &zs) {
        return (a.hypot(b) > 0.0175).then(|| vec![ring.iter().map(|&q| lift(q, a, b, c)).collect()]);
    }
    let mut out = vec![];
    for t in tris {
        let n = cross3(sub3(t[1], t[0]), sub3(t[2], t[0]));
        if n[2].abs() < 1e-12 {
            continue;
        }
        let (a, b) = (-n[0] / n[2], -n[1] / n[2]);
        let c = t[0][2] - a * t[0][0] - b * t[0][1];
        let mut piece = clip_tri(ring, t);
        piece.dedup_by(|p, q| (p.0 - q.0).abs() < 1e-6 && (p.1 - q.1).abs() < 1e-6);
        if piece.len() >= 3 && signed_area(&piece).abs() > 1e-3 {
            out.push(piece.iter().map(|&q| lift(q, a, b, c)).collect::<Vec<_>>());
        }
        if out.len() > 64 {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A roof surface on a slope: tilt and azimuth of its normal, width across the slope and height
/// along it.
fn sloped(source: String, space: usize, construction: usize, poly: Vec<P3>) -> Surface {
    let mut n = [0.0; 3];
    for i in 0..poly.len() {
        let c = cross3(poly[i], poly[(i + 1) % poly.len()]);
        for (k, v) in c.iter().enumerate() {
            n[k] += v;
        }
    }
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
    let tilt = (n[2] / l).clamp(-1.0, 1.0).acos().to_degrees();
    let azimuth = n[0].atan2(n[1]).to_degrees().rem_euclid(360.0);
    let h = n[0].hypot(n[1]);
    let (dx, dy) = if h > 1e-9 { (n[0] / h, n[1] / h) } else { (0.0, 1.0) };
    let ext = |f: &dyn Fn(&P3) -> f64| {
        let v: Vec<f64> = poly.iter().map(f).collect();
        v.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - v.iter().cloned().fold(f64::INFINITY, f64::min)
    };
    let run = ext(&|p| p[0] * dx + p[1] * dy);
    let width = ext(&|p| p[0] * dy - p[1] * dx);
    let height = run / tilt.to_radians().cos().abs().max(0.05);
    let (origin, _, _) = bbox(&poly);
    Surface {
        source,
        kind: SurfKind::Roof,
        space,
        boundary: Boundary::Outdoors,
        construction,
        area: poly_area(&poly),
        poly,
        tilt,
        azimuth,
        origin,
        width,
        height,
        openings: vec![],
    }
}

fn ccw(mut r: Vec<V>) -> Vec<V> {
    if signed_area(&r) < 0.0 {
        r.reverse();
    }
    r
}

fn cw(mut r: Vec<V>) -> Vec<V> {
    if signed_area(&r) > 0.0 {
        r.reverse();
    }
    r
}

fn clean(mut r: Vec<V>) -> Vec<V> {
    if r.len() > 1 && (r[0].0 - r[r.len() - 1].0).abs() < 1e-9 && (r[0].1 - r[r.len() - 1].1).abs() < 1e-9 {
        r.pop();
    }
    r
}

/// Name made safe for both file formats: no control characters, no `, ; ! < >` and no edge blanks.
pub(crate) fn safe_name(s: &str, max: usize) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_control() || matches!(c, ',' | ';' | '!' | '<' | '>' | '"' | '\'' | '&') { ' ' } else { c })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.chars().take(max).collect::<String>().trim().to_string()
}

/// `base`, or `base (n)` with the smallest n not taken (names compare without case).
fn unique(taken: &mut HashSet<String>, base: &str) -> String {
    let base = if base.is_empty() { "Unnamed" } else { base };
    let mut out = base.to_string();
    let mut n = 2;
    while !taken.insert(out.to_lowercase()) {
        out = format!("{base} ({n})");
        n += 1;
    }
    out
}

// ---- reading the project --------------------------------------------------------------------

struct RoomRow {
    id: i64,
    level: i64,
    name: String,
    number: String,
    height: f64,
    area: f64,
    volume: f64,
    rings: Vec<Vec<V>>,
}

struct WallRow {
    id: i64,
    wtype: i64,
    a: V,
    b: V,
    lo: f64,
    hi: f64,
    external: Option<bool>,
    /// The axis of a curved wall; `a` and `b` are its ends.
    arc: Option<ArcAxis>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Src {
    Wall,
    Slab,
}

/// Type name and layers (material, thickness) from the first layer on.
struct TypeBook {
    name: HashMap<(Src, i64), String>,
    layers: HashMap<(Src, i64), Vec<(String, f64)>>,
}

struct MatRow {
    conductivity: Option<f64>,
    density: Option<f64>,
    specific_heat: Option<f64>,
}

/// A slab or roof outline with the type it is made of.
struct Plate {
    id: i64,
    level: i64,
    stype: i64,
    ring: Vec<V>,
    holes: Vec<Vec<V>>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn read_rooms(m: &Model) -> Result<Vec<RoomRow>, String> {
    let mut st = m
        .sql()
        .prepare(
            "SELECT r.id, r.level, r.name, r.number, r.height, q.area, q.volume, q.rings \
             FROM room r JOIN room_qty q ON q.room = r.id ORDER BY r.id",
        )
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, f64>(6)?,
                r.get::<_, String>(7)?,
            ))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    let mut out = vec![];
    for (id, level, name, number, height, area, volume, rings) in rows {
        let rings: Vec<Vec<V>> = serde_json::from_str(&rings).map_err(err)?;
        out.push(RoomRow { id, level, name, number, height, area, volume, rings });
    }
    Ok(out)
}

fn read_walls(m: &Model, level: i64) -> Result<Vec<WallRow>, String> {
    let mut st = m
        .sql()
        .prepare(
            "SELECT w.id, w.wtype, w.ax, w.ay, w.bx, w.by, w.offset0, \
             (SELECT COALESCE(SUM(thickness),0) FROM wall_type_layer l WHERE l.wtype=w.wtype), \
             (SELECT value FROM prop WHERE kind='wall' AND ref=w.id AND key=?2), COALESCE(w.bulge,0) \
             FROM wall w WHERE w.level=?1 ORDER BY w.id",
        )
        .map_err(err)?;
    let rows = st
        .query_map(rusqlite::params![level, ddc_model::WALL_IS_EXTERNAL_KEY], |r| {
            let total: f64 = r.get(7)?;
            let lo = r.get::<_, Option<f64>>(6)?.unwrap_or(-total / 2.0);
            let external = match r.get::<_, Option<rusqlite::types::Value>>(8)? {
                Some(rusqlite::types::Value::Integer(i)) => Some(i != 0),
                Some(rusqlite::types::Value::Real(x)) => Some(x != 0.0),
                Some(rusqlite::types::Value::Text(t)) => match t.to_ascii_lowercase().as_str() {
                    "true" | "1" => Some(true),
                    "false" | "0" => Some(false),
                    _ => None,
                },
                _ => None,
            };
            let (a, b): (V, V) = ((r.get(2)?, r.get(3)?), (r.get(4)?, r.get(5)?));
            let bulge: f64 = r.get(9)?;
            let arc = if bulge != 0.0 {
                ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()).ok()
            } else {
                None
            };
            Ok((
                WallRow { id: r.get(0)?, wtype: r.get(1)?, a, b, lo, hi: lo + total, external, arc },
                bulge != 0.0,
            ))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    // a curved wall whose arc cannot be built is left out
    Ok(rows.into_iter().filter(|(w, curved)| !*curved || w.arc.is_some()).map(|(w, _)| w).collect())
}

fn read_types(m: &Model) -> Result<TypeBook, String> {
    let mut book = TypeBook { name: HashMap::new(), layers: HashMap::new() };
    for (src, names, layers) in [
        (Src::Wall, "SELECT id, name FROM wall_type", "SELECT wtype, material, thickness FROM wall_type_layer ORDER BY wtype, pos"),
        (Src::Slab, "SELECT id, name FROM slab_type", "SELECT stype, material, thickness FROM slab_type_layer ORDER BY stype, pos"),
    ] {
        let mut st = m.sql().prepare(names).map_err(err)?;
        for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(err)? {
            let (id, n) = r.map_err(err)?;
            book.name.insert((src, id), n);
        }
        let mut st = m.sql().prepare(layers).map_err(err)?;
        for r in st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?)))
            .map_err(err)?
        {
            let (id, mat, t) = r.map_err(err)?;
            book.layers.entry((src, id)).or_default().push((mat, t));
        }
    }
    Ok(book)
}

fn read_materials(m: &Model) -> Result<HashMap<String, MatRow>, String> {
    let mut st = m
        .sql()
        .prepare("SELECT name, conductivity, density, specific_heat FROM material")
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                MatRow { conductivity: r.get(1)?, density: r.get(2)?, specific_heat: r.get(3)? },
            ))
        })
        .map_err(err)?
        .collect::<Result<HashMap<_, _>, _>>()
        .map_err(err)?;
    Ok(rows)
}

/// Slab outlines (`table` slab) or roof contours (`table` roof) with their type.
fn read_plates(m: &Model, roofs: bool) -> Result<Vec<Plate>, String> {
    let (head, vert) = if roofs {
        ("SELECT id, level, stype FROM roof WHERE kind <> 'extrusion' ORDER BY id", "SELECT roof, 0, x, y FROM roof_vertex ORDER BY roof, idx")
    } else {
        ("SELECT id, level, stype FROM slab ORDER BY id", "SELECT slab, ring, x, y FROM slab_vertex ORDER BY slab, ring, idx")
    };
    let mut out: Vec<Plate> = vec![];
    let mut at: HashMap<i64, usize> = HashMap::new();
    let mut st = m.sql().prepare(head).map_err(err)?;
    for r in st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))
        .map_err(err)?
    {
        let (id, level, stype) = r.map_err(err)?;
        at.insert(id, out.len());
        out.push(Plate { id, level, stype, ring: vec![], holes: vec![] });
    }
    let mut st = m.sql().prepare(vert).map_err(err)?;
    for r in st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?)))
        .map_err(err)?
    {
        let (owner, ring, x, y) = r.map_err(err)?;
        let Some(&i) = at.get(&owner) else { continue };
        let p = &mut out[i];
        if ring == 0 {
            p.ring.push((x, y));
        } else {
            while p.holes.len() < ring as usize {
                p.holes.push(vec![]);
            }
            p.holes[ring as usize - 1].push((x, y));
        }
    }
    out.retain(|p| p.ring.len() >= 3);
    Ok(out)
}

// ---- constructions --------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Def {
    Wall,
    Roof,
    Floor,
    Window,
    Door,
    Air,
}

/// The numbers for constructions that no type describes: the project's properties, else the
/// country's design values, else none.
#[derive(Default)]
struct Given {
    wall: Option<f64>,
    roof: Option<f64>,
    floor: Option<f64>,
    window: Option<f64>,
    door: Option<f64>,
    shgc: Option<f64>,
}

struct Book<'a> {
    types: &'a TypeBook,
    mats: &'a HashMap<String, MatRow>,
    given: Given,
    out_mats: Vec<Material>,
    mat_ix: HashMap<(String, i64), usize>,
    cons: Vec<Construction>,
    con_ix: HashMap<(Src, i64, bool), usize>,
    def_ix: HashMap<Def, usize>,
    names: HashSet<String>,
    mat_names: HashSet<String>,
}

impl<'a> Book<'a> {
    fn material(&mut self, name: &str, thickness: f64) -> usize {
        let key = (name.to_string(), (thickness * 1e4).round() as i64);
        if let Some(&i) = self.mat_ix.get(&key) {
            return i;
        }
        let row = self.mats.get(name);
        let label = format!("{} {} mm", safe_name(name, 60), (thickness * 1000.0 * 10.0).round() / 10.0);
        let mat = Material {
            name: unique(&mut self.mat_names, &label),
            thickness,
            conductivity: row.and_then(|r| r.conductivity).filter(|k| *k > 0.0),
            density: row.and_then(|r| r.density).filter(|d| *d > 0.0),
            specific_heat: row.and_then(|r| r.specific_heat).filter(|c| *c > 0.0),
        };
        self.out_mats.push(mat);
        self.mat_ix.insert(key, self.out_mats.len() - 1);
        self.out_mats.len() - 1
    }

    /// The construction of type `id`; `reverse` lists its layers last to first (the stored
    /// order runs from the first layer of a wall, from the top of a slab).
    fn typed(&mut self, src: Src, id: i64, reverse: bool, def: Def) -> usize {
        if let Some(&i) = self.con_ix.get(&(src, id, reverse)) {
            return i;
        }
        let layers = self.types.layers.get(&(src, id)).cloned().unwrap_or_default();
        if layers.is_empty() {
            let i = self.default(def);
            self.con_ix.insert((src, id, reverse), i);
            return i;
        }
        let mut order: Vec<(String, f64)> = layers.into_iter().filter(|l| l.1 > 0.0).collect();
        if reverse {
            order.reverse();
        }
        let ixs: Vec<usize> = order.iter().map(|(n, t)| self.material(n, *t)).collect();
        let mut r = 0.0;
        let mut known = true;
        for &i in &ixs {
            let m = &self.out_mats[i];
            match m.conductivity {
                Some(k) => r += m.thickness / k,
                None => known = false,
            }
        }
        let base = self.types.name.get(&(src, id)).cloned().unwrap_or_else(|| format!("{src:?} type {id}"));
        let label = safe_name(&base, 80) + if reverse { " (reversed)" } else { "" };
        let c = Construction {
            name: unique(&mut self.names, &label),
            kind: ConKind::Opaque,
            layers: ixs,
            u: (known && r > 0.0).then(|| 1.0 / r),
            default: false,
            shgc: None,
        };
        self.cons.push(c);
        let i = self.cons.len() - 1;
        self.con_ix.insert((src, id, reverse), i);
        i
    }

    fn default(&mut self, def: Def) -> usize {
        if let Some(&i) = self.def_ix.get(&def) {
            return i;
        }
        let g = &self.given;
        let (label, kind, u) = match def {
            Def::Wall => ("Wall without type", ConKind::Opaque, g.wall),
            Def::Roof => ("Roof without type", ConKind::Opaque, g.roof),
            Def::Floor => ("Floor without type", ConKind::Opaque, g.floor),
            Def::Window => ("Window", ConKind::Window, g.window),
            Def::Door => ("Door", ConKind::Door, g.door),
            Def::Air => ("Air boundary", ConKind::Air, None),
        };
        let c = Construction {
            name: unique(&mut self.names, label),
            kind,
            layers: vec![],
            u,
            default: true,
            shgc: if def == Def::Window { g.shgc } else { None },
        };
        self.cons.push(c);
        let i = self.cons.len() - 1;
        self.def_ix.insert(def, i);
        i
    }
}

// ---- building the model ---------------------------------------------------------------------

struct Edge {
    p: V,
    /// Unit direction and the unit outward normal (to the right of the direction).
    ed: V,
    out: V,
    len: f64,
}

fn ring_edges(ring: &[V]) -> Vec<Edge> {
    let n = ring.len();
    let mut v = vec![];
    for i in 0..n {
        let (p, e) = (ring[i], ring[(i + 1) % n]);
        let (dx, dy) = (e.0 - p.0, e.1 - p.1);
        let len = dx.hypot(dy);
        if len <= 1e-6 {
            continue;
        }
        let ed = (dx / len, dy / len);
        v.push(Edge { p, ed, out: (ed.1, -ed.0), len });
    }
    v
}

fn lerp(p: V, ed: V, s: f64) -> V {
    (p.0 + ed.0 * s, p.1 + ed.1 * s)
}

fn bbox(poly: &[P3]) -> (P3, f64, f64) {
    let min = |k: usize| poly.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
    let max = |k: usize| poly.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max);
    ([min(0), min(1), min(2)], max(0) - min(0), max(1) - min(1))
}

fn poly_area(poly: &[P3]) -> f64 {
    // area of the polygon from the vector sum of the cross products, any plane
    let mut n = [0.0; 3];
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        n[0] += a[1] * b[2] - a[2] * b[1];
        n[1] += a[2] * b[0] - a[0] * b[2];
        n[2] += a[0] * b[1] - a[1] * b[0];
    }
    (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0
}

/// A number of the project's properties, else of the country's pack.
fn given_of(m: &Model) -> Given {
    let prop = |key: &str| -> Option<f64> {
        let v: Option<rusqlite::types::Value> = m
            .sql()
            .query_row("SELECT value FROM prop WHERE kind='project' AND ref=0 AND key=?1", [key], |r| r.get(0))
            .ok();
        let x = match v? {
            rusqlite::types::Value::Integer(i) => i as f64,
            rusqlite::types::Value::Real(x) => x,
            rusqlite::types::Value::Text(t) => t.trim().parse().ok()?,
            _ => return None,
        };
        (x.is_finite() && x > 0.0).then_some(x)
    };
    let of = |key: &str, pack: &[&str]| prop(key).or_else(|| m.country_number(pack));
    Given {
        wall: of(KEY_U_WALL, &["envelope.u_wall", "assembly.exterior_wall.u_value"]),
        roof: of(KEY_U_ROOF, &["envelope.u_roof", "assembly.roof.u_value"]),
        floor: of(KEY_U_FLOOR, &["envelope.u_ground", "assembly.ground_floor.u_value"]),
        window: of(KEY_U_WINDOW, &["envelope.u_window", "assembly.window.u_value"]),
        door: of(KEY_U_DOOR, &["envelope.u_door", "assembly.door.u_value"]),
        shgc: of(KEY_SHGC, &["assembly.window.g_value"]).filter(|g| *g <= 1.0),
    }
}

/// The analytical model of `m`; an error when the project has no room to make a space of.
pub fn build(m: &Model) -> Result<EnergyModel, String> {
    let levels = m.level_list().map_err(err)?;
    let z_of: HashMap<i64, f64> = levels.iter().map(|l| (l.0, l.2)).collect();
    let level_name: HashMap<i64, String> = levels.iter().map(|l| (l.0, l.1.clone())).collect();
    let mut warnings = vec![];
    let mut roof_cache: HashMap<i64, Vec<Tri>> = HashMap::new();
    let mut sloped_rooms = 0;

    // spaces
    let mut rooms = vec![];
    let mut rings_of: Vec<Vec<Vec<V>>> = vec![];
    let mut skipped = 0;
    for r in read_rooms(m)? {
        let mut rings: Vec<Vec<V>> = r.rings.iter().cloned().map(clean).filter(|g| g.len() >= 3).collect();
        if rings.is_empty() || !(r.area > 0.0) || !(r.height > 0.0) || !z_of.contains_key(&r.level) {
            skipped += 1;
            continue;
        }
        let outer = ccw(rings.remove(0));
        let mut all = vec![outer];
        all.extend(rings.into_iter().map(cw));
        rings_of.push(all);
        rooms.push(r);
    }
    if skipped > 0 {
        warnings.push(format!("{skipped} rooms without an outline, area or height are left out"));
    }
    if rooms.is_empty() {
        return Err("nothing to export: the project has no room with an outline (make rooms first)".into());
    }

    let mut taken = HashSet::new();
    let mut spaces = vec![];
    for (r, rings) in rooms.iter().zip(&rings_of) {
        let base = safe_name(&if r.number.is_empty() { r.name.clone() } else { format!("{} {}", r.number, r.name) }, 80);
        spaces.push(Space {
            room: r.id,
            name: unique(&mut taken, &base),
            number: r.number.clone(),
            level: level_name.get(&r.level).cloned().unwrap_or_default(),
            level_id: r.level,
            z: z_of[&r.level],
            height: r.height,
            area: r.area,
            volume: r.volume,
            zone: 0,
            outline: rings[0].clone(),
            holes: rings[1..].to_vec(),
        });
    }
    let index_of: HashMap<i64, usize> = rooms.iter().enumerate().map(|(i, r)| (r.id, i)).collect();

    // zones: the project's, then one for each room that is in none
    let mut zones: Vec<Zone> = vec![];
    let mut ztaken = HashSet::new();
    for (zid, z) in m.zones().map_err(err)? {
        let members: Vec<usize> = z.rooms.iter().filter_map(|r| index_of.get(r).copied()).collect();
        if members.is_empty() {
            continue;
        }
        for &s in &members {
            spaces[s].zone = zones.len();
        }
        zones.push(Zone { name: unique(&mut ztaken, &safe_name(&z.name, 80)), zone_id: Some(zid), spaces: members });
    }
    let zoned: HashSet<usize> = zones.iter().flat_map(|z| z.spaces.iter().copied()).collect();
    for i in 0..spaces.len() {
        if !zoned.contains(&i) {
            spaces[i].zone = zones.len();
            let name = unique(&mut ztaken, &spaces[i].name.clone());
            zones.push(Zone { name, zone_id: None, spaces: vec![i] });
        }
    }

    // what the surfaces are made of
    let types = read_types(m)?;
    let mats = read_materials(m)?;
    let mut book = Book {
        types: &types,
        mats: &mats,
        given: given_of(m),
        out_mats: vec![],
        mat_ix: HashMap::new(),
        cons: vec![],
        con_ix: HashMap::new(),
        def_ix: HashMap::new(),
        names: HashSet::new(),
        mat_names: HashSet::new(),
    };
    let slabs = read_plates(m, false)?;
    let roofs = read_plates(m, true)?;
    let plate_at = |plates: &[Plate], level: Option<i64>, p: V| -> Option<i64> {
        plates
            .iter()
            .find(|s| level.is_none_or(|l| s.level == l) && inside(p, &s.ring) && !s.holes.iter().any(|h| inside(p, h)))
            .map(|s| s.stype)
    };

    // the room above and below each room, by a point inside it
    let probes: Vec<V> = rings_of.iter().map(|r| interior_point(r)).collect();
    let mut level_rooms: Vec<(f64, Vec<usize>)> = vec![];
    for (i, sp) in spaces.iter().enumerate() {
        match level_rooms.iter_mut().find(|l| (l.0 - sp.z).abs() < 1e-6) {
            Some(l) => l.1.push(i),
            None => level_rooms.push((sp.z, vec![i])),
        }
    }
    level_rooms.sort_by(|a, b| a.0.total_cmp(&b.0));
    let facing = |i: usize, up: bool| -> Option<usize> {
        let sp = &spaces[i];
        let mut cands: Vec<&(f64, Vec<usize>)> = level_rooms.iter().filter(|l| if up { l.0 > sp.z + 1e-6 } else { l.0 < sp.z - 1e-6 }).collect();
        if !up {
            cands.reverse();
        }
        for (z, ids) in cands {
            if let Some(&j) = ids.iter().find(|&&j| in_rings(probes[i], &rings_of[j])) {
                let gap = if up { *z - (sp.z + sp.height) } else { sp.z - (*z + spaces[j].height) };
                return (gap < STACK_GAP).then_some(j);
            }
        }
        None
    };
    let below: Vec<Option<usize>> = (0..spaces.len()).map(|i| facing(i, false)).collect();
    let above: Vec<Option<usize>> = (0..spaces.len()).map(|i| facing(i, true)).collect();
    // the upper room of a pair owns the surface between them; each lower room has one partner
    let mut partner: Vec<Option<usize>> = vec![None; spaces.len()];
    let mut taken_below: HashSet<usize> = HashSet::new();
    for i in 0..spaces.len() {
        if let Some(q) = below[i] {
            if taken_below.insert(q) {
                partner[i] = Some(q);
            }
        }
    }
    let lowest = level_rooms.first().map_or(0.0, |l| l.0);
    let mut has_upper = vec![false; spaces.len()];
    for p in partner.iter().flatten() {
        has_upper[*p] = true;
    }
    let mut on_level: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, sp) in spaces.iter().enumerate() {
        on_level.entry(sp.level_id).or_default().push(i);
    }

    // walls of a level, read once
    let mut walls_of: HashMap<i64, Vec<WallRow>> = HashMap::new();
    let mut surfaces: Vec<Surface> = vec![];
    let (mut gaps, mut other_openings) = (0usize, 0usize);
    let mut opening_rows = m
        .sql()
        .prepare_cached("SELECT id, along, width, sill, height, kind FROM opening WHERE wall=?1 ORDER BY id")
        .map_err(err)?;

    for (i, r) in rooms.iter().enumerate() {
        if !walls_of.contains_key(&r.level) {
            walls_of.insert(r.level, read_walls(m, r.level)?);
        }
        let walls = &walls_of[&r.level];
        let (z0, h) = (spaces[i].z, r.height);
        for ring in &rings_of[i] {
            for ed in ring_edges(ring) {
                // walls along this edge: (from, to along the edge, wall, reverse layers)
                let mut parts: Vec<(f64, f64, usize, bool)> = vec![];
                for (wi, w) in walls.iter().enumerate() {
                    if let Some(ax) = &w.arc {
                        if let Some(on_lo) = arc_face(ax, w, &ed) {
                            parts.push((0.0, ed.len, wi, on_lo));
                        }
                        continue;
                    }
                    let u = (w.b.0 - w.a.0, w.b.1 - w.a.1);
                    let wl = u.0.hypot(u.1);
                    if wl <= 1e-6 || (ed.ed.0 * u.1 - ed.ed.1 * u.0).abs() / wl > 1e-6 {
                        continue;
                    }
                    let un = (u.0 / wl, u.1 / wl);
                    let n = (-un.1, un.0);
                    let t = (ed.p.0 - w.a.0) * n.0 + (ed.p.1 - w.a.1) * n.1;
                    let on_lo = (t - w.lo).abs() <= FACE_TOL;
                    if !on_lo && (t - w.hi).abs() > FACE_TOL {
                        continue;
                    }
                    let s = |q: V| (q.0 - ed.p.0) * ed.ed.0 + (q.1 - ed.p.1) * ed.ed.1;
                    let (s0, s1) = (s(w.a).min(s(w.b)).max(0.0), s(w.a).max(s(w.b)).min(ed.len));
                    if s1 - s0 > 1e-6 {
                        // the room is on the low side of a wall whose layers start at the low face:
                        // its first layer is then the inside, so outside-first is the reverse
                        parts.push((s0, s1, wi, on_lo));
                    }
                }
                parts.sort_by(|a, b| a.0.total_cmp(&b.0));
                // cut into walls and gaps
                let mut cuts: Vec<(f64, f64, Option<(usize, bool)>)> = vec![];
                let mut at = 0.0;
                for (s0, s1, wi, rev) in parts {
                    if s1 <= at + 1e-6 {
                        continue;
                    }
                    let from = s0.max(at);
                    if from > at + 1e-3 {
                        cuts.push((at, from, None));
                    }
                    cuts.push((from, s1, Some((wi, rev))));
                    at = s1;
                }
                if ed.len > at + 1e-3 {
                    cuts.push((at, ed.len, None));
                }
                // a short gap beside a wall is the corner of that wall (walls joined end to end
                // leave a notch of their thickness): the wall's surface runs on to the corner
                let mut k = 0;
                while k < cuts.len() {
                    if cuts[k].2.is_none() && cuts[k].1 - cuts[k].0 <= SHORT_GAP {
                        let (g0, g1) = (cuts[k].0, cuts[k].1);
                        if k > 0 && cuts[k - 1].2.is_some() {
                            cuts[k - 1].1 = g1;
                            cuts.remove(k);
                            continue;
                        }
                        if k + 1 < cuts.len() && cuts[k + 1].2.is_some() {
                            cuts[k + 1].0 = g0;
                            cuts.remove(k);
                            continue;
                        }
                    }
                    k += 1;
                }
                // a stretch of wall or gap is cut again wherever the room behind it changes, so
                // that both sides of a shared wall have the same extent
                let neighbour_at = |s: f64, thick: f64| -> Option<usize> {
                    let mid = lerp(ed.p, ed.ed, s);
                    let behind = (mid.0 + ed.out.0 * (thick + PROBE), mid.1 + ed.out.1 * (thick + PROBE));
                    on_level[&r.level].iter().copied().find(|&q| q != i && in_rings(behind, &rings_of[q]))
                };
                let mut pieces: Vec<(f64, f64, Option<(usize, bool)>, Option<usize>)> = vec![];
                for (c0, c1, wall) in cuts {
                    let thick = wall.map_or(0.0, |(wi, _)| walls[wi].hi - walls[wi].lo);
                    let mut brk: Vec<f64> = vec![];
                    for &q in &on_level[&r.level] {
                        if q == i {
                            continue;
                        }
                        for v in rings_of[q].iter().flatten() {
                            let (dx, dy) = (v.0 - ed.p.0, v.1 - ed.p.1);
                            let (s, d) = (dx * ed.ed.0 + dy * ed.ed.1, dx * ed.out.0 + dy * ed.out.1);
                            if d >= -1e-6 && d <= thick + 0.5 && s > c0 + 1e-3 && s < c1 - 1e-3 {
                                brk.push(s);
                            }
                        }
                    }
                    brk.sort_by(f64::total_cmp);
                    brk.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
                    let mut at = vec![c0];
                    at.extend(brk);
                    at.push(c1);
                    for w2 in at.windows(2) {
                        let n = neighbour_at((w2[0] + w2[1]) / 2.0, thick);
                        match pieces.last_mut() {
                            Some((_, e1, w, nb)) if *w == wall && *nb == n && (*e1 - w2[0]).abs() < 1e-9 => *e1 = w2[1],
                            _ => pieces.push((w2[0], w2[1], wall, n)),
                        }
                    }
                }
                for (s0, s1, wall, neighbour) in pieces {
                    let external = wall.and_then(|(wi, _)| walls[wi].external);
                    let (kind, boundary) = match (wall.is_some(), external, neighbour) {
                        (true, Some(true), _) => (SurfKind::ExteriorWall, Boundary::Outdoors),
                        (true, _, Some(q)) => (SurfKind::InteriorWall, Boundary::Space(q)),
                        (true, Some(false), None) => (SurfKind::InteriorWall, Boundary::Adiabatic),
                        (true, _, None) => (SurfKind::ExteriorWall, Boundary::Outdoors),
                        (false, _, Some(q)) => (SurfKind::Air, Boundary::Space(q)),
                        (false, _, None) => (SurfKind::ExteriorWall, Boundary::Outdoors),
                    };
                    if wall.is_none() && neighbour.is_none() && s1 - s0 > 0.5 {
                        gaps += 1;
                    }
                    // an interior surface belongs to the room with the smaller index
                    if let Boundary::Space(q) = boundary {
                        if q < i {
                            continue;
                        }
                    }
                    let (kind, boundary) = if kind == SurfKind::ExteriorWall && z0 + h <= 0.05 {
                        (SurfKind::UndergroundWall, Boundary::Ground)
                    } else {
                        (kind, boundary)
                    };
                    let con = match wall {
                        Some((wi, rev)) => book.typed(Src::Wall, walls[wi].wtype, rev, Def::Wall),
                        None if kind == SurfKind::Air => book.default(Def::Air),
                        None => book.default(Def::Wall),
                    };
                    let (a, b) = (lerp(ed.p, ed.ed, s0), lerp(ed.p, ed.ed, s1));
                    // upper left first, counter-clockwise seen from outside
                    let poly = vec![[a.0, a.1, z0 + h], [a.0, a.1, z0], [b.0, b.1, z0], [b.0, b.1, z0 + h]];
                    let mut openings = vec![];
                    if let Some((wi, _)) = wall {
                        let w = &walls[wi];
                        let u = (w.b.0 - w.a.0, w.b.1 - w.a.1);
                        let wl = u.0.hypot(u.1);
                        let un = (u.0 / wl, u.1 / wl);
                        let rows: Vec<(i64, f64, f64, f64, f64, String)> = opening_rows
                            .query_map([w.id], |q| {
                                Ok((q.get(0)?, q.get(1)?, q.get(2)?, q.get(3)?, q.get(4)?, q.get(5)?))
                            })
                            .map_err(err)?
                            .collect::<Result<_, _>>()
                            .map_err(err)?;
                        for (oid, along, width, sill, oh, okind) in rows {
                            let okind = match okind.as_str() {
                                "window" => OpeningKind::Window,
                                "door" => OpeningKind::Door,
                                _ => {
                                    other_openings += 1;
                                    continue;
                                }
                            };
                            let c = along + width / 2.0;
                            let q = match &w.arc {
                                Some(ax) => {
                                    let p = ax.point_at(c.clamp(0.0, ax.length()));
                                    (p.x, p.y)
                                }
                                None => (w.a.0 + un.0 * c, w.a.1 + un.1 * c),
                            };
                            let sc = (q.0 - ed.p.0) * ed.ed.0 + (q.1 - ed.p.1) * ed.ed.1;
                            if sc < s0 - 1e-6 || sc > s1 + 1e-6 {
                                continue;
                            }
                            let (o0, o1) = ((sc - width / 2.0).max(s0), (sc + width / 2.0).min(s1));
                            let (v0, v1) = (sill.max(0.0), (sill + oh).min(h));
                            if o1 - o0 < 1e-3 || v1 - v0 < 1e-3 {
                                continue;
                            }
                            let (pa, pb) = (lerp(ed.p, ed.ed, o0), lerp(ed.p, ed.ed, o1));
                            let opoly = vec![
                                [pa.0, pa.1, z0 + v1],
                                [pa.0, pa.1, z0 + v0],
                                [pb.0, pb.1, z0 + v0],
                                [pb.0, pb.1, z0 + v1],
                            ];
                            let con = match okind {
                                OpeningKind::Window => book.default(Def::Window),
                                OpeningKind::Door => book.default(Def::Door),
                            };
                            openings.push(Opening {
                                kind: okind,
                                source: format!("opening:{oid}"),
                                construction: con,
                                poly: opoly,
                                width: o1 - o0,
                                height: v1 - v0,
                                area: (o1 - o0) * (v1 - v0),
                            });
                        }
                    }
                    let azimuth = ed.out.0.atan2(ed.out.1).to_degrees().rem_euclid(360.0);
                    surfaces.push(Surface {
                        source: wall.map_or_else(|| format!("room:{}", r.id), |(wi, _)| format!("wall:{}", walls[wi].id)),
                        kind,
                        space: i,
                        boundary,
                        construction: con,
                        poly,
                        area: (s1 - s0) * h,
                        tilt: 90.0,
                        azimuth,
                        origin: [a.0, a.1, z0],
                        width: s1 - s0,
                        height: h,
                        openings,
                    });
                }
            }
        }

        // floor
        let outer = &rings_of[i][0];
        // holes are joined to the outline by a cut, the one polygon both formats take
        let slit_ring = slit(&rings_of[i]);
        let floor_poly: Vec<P3> = cw(slit_ring.clone()).iter().map(|p| [p.0, p.1, z0]).collect();
        let slab_here = plate_at(&slabs, Some(r.level), probes[i]);
        let floor_con = |book: &mut Book| match slab_here {
            Some(t) => book.typed(Src::Slab, t, true, Def::Floor),
            None => book.default(Def::Floor),
        };
        let ground = z0 <= lowest + 0.5 || z0 <= 0.5;
        let (fk, fb) = match (below[i], partner[i]) {
            (Some(q), Some(_)) => (SurfKind::InteriorFloor, Boundary::Space(q)),
            (Some(_), None) => (SurfKind::InteriorFloor, Boundary::Adiabatic),
            (None, _) if ground && z0 < -0.05 => (SurfKind::UndergroundSlab, Boundary::Ground),
            (None, _) if ground => (SurfKind::SlabOnGrade, Boundary::Ground),
            (None, _) => (SurfKind::ExposedFloor, Boundary::Outdoors),
        };
        let con = floor_con(&mut book);
        surfaces.push(horizontal(format!("{}:{}", if slab_here.is_some() { "slab" } else { "room" }, r.id), fk, i, fb, con, floor_poly, 180.0));

        // ceiling or roof: only when no room above takes it as its floor
        if !has_upper[i] {
            let top: Vec<P3> = slit_ring.iter().map(|p| [p.0, p.1, z0 + h]).collect();
            if above[i].is_some() {
                let con = floor_con(&mut book);
                surfaces.push(horizontal(format!("room:{}", r.id), SurfKind::Ceiling, i, Boundary::Adiabatic, con, top, 0.0));
            } else {
                let roof_hit = roofs.iter().find(|s| inside(probes[i], &s.ring) && !s.holes.iter().any(|g| inside(probes[i], g)));
                let (con, src) = match plate_at(&roofs, None, probes[i]) {
                    Some(t) => (book.typed(Src::Slab, t, false, Def::Roof), "roof"),
                    None => match slabs
                        .iter()
                        .filter(|s| z_of.get(&s.level).is_some_and(|z| *z >= z0 + h - 0.5))
                        .find(|s| inside(probes[i], &s.ring) && !s.holes.iter().any(|g| inside(probes[i], g)))
                    {
                        Some(s) => (book.typed(Src::Slab, s.stype, false, Def::Roof), "slab"),
                        None => (book.default(Def::Roof), "room"),
                    },
                };
                let pitched_over = roof_hit.and_then(|pl| {
                    let tris = roof_cache.entry(pl.id).or_insert_with(|| roof_tris(m, pl.id));
                    let th: f64 = types.layers.get(&(Src::Slab, pl.stype)).map_or(0.0, |l| l.iter().map(|x| x.1).sum());
                    pitched(tris, outer, th)
                });
                match pitched_over {
                    Some(pieces) => {
                        sloped_rooms += 1;
                        for piece in pieces {
                            surfaces.push(sloped(format!("{src}:{}", r.id), i, con, piece));
                        }
                    }
                    None => surfaces.push(horizontal(format!("{src}:{}", r.id), SurfKind::Roof, i, Boundary::Outdoors, con, top, 0.0)),
                }
            }
        }
    }
    if gaps > 0 {
        warnings.push(format!(
            "{gaps} room outline edges have no wall and no room behind them: they are written as exterior walls of the default wall"
        ));
    }
    if sloped_rooms > 0 {
        warnings.push(format!(
            "{sloped_rooms} rooms sit under a sloped roof: the roof is written as sloped surfaces with the roof thickness taken off; the walls stay at the room height"
        ));
    }
    if other_openings > 0 {
        warnings.push(format!("{other_openings} openings that are neither windows nor doors are not written"));
    }
    let info = m.project_info().map_err(err)?;
    let north_deg = m.site().map(|x| x.north_deg).unwrap_or(0.0);
    let mut e = EnergyModel {
        name: info.name,
        north_deg: if north_deg.is_finite() { north_deg } else { 0.0 },
        spaces,
        zones,
        surfaces,
        constructions: book.cons,
        materials: book.out_mats,
        warnings,
    };
    for g in missing_data(&e).into_iter().filter(|g| !g.idf_only) {
        e.warnings.push(format!("no {} for {}: {}", g.what, g.names.len(), g.how));
    }
    Ok(e)
}

/// Elements that lack a number the project, its types and the country do not give.
pub struct Gap {
    pub what: &'static str,
    pub names: Vec<String>,
    /// Where the number is entered.
    pub how: String,
    /// Only the EnergyPlus file needs it; gbXML leaves the element out.
    pub idf_only: bool,
}

fn listed(names: &[String]) -> String {
    let head: Vec<&str> = names.iter().take(8).map(String::as_str).collect();
    if names.len() > head.len() {
        format!("{} and {} more", head.join(", "), names.len() - head.len())
    } else {
        head.join(", ")
    }
}

/// What is missing for the file, element by element. Nothing is filled in with a made-up number.
pub fn missing_data(e: &EnergyModel) -> Vec<Gap> {
    if e.materials.len() < usize::MAX {
        return vec![];
    }
    let names = |f: &dyn Fn(&Material) -> bool| -> Vec<String> {
        e.materials.iter().filter(|m| f(m)).map(|m| m.name.clone()).collect()
    };
    let mut out = vec![];
    let mut add = |what: &'static str, names: Vec<String>, how: String, idf_only: bool| {
        if !names.is_empty() {
            out.push(Gap { what, how: format!("{} ({how})", listed(&names)), names, idf_only });
        }
    };
    add("conductivity", names(&|m| m.conductivity.is_none()), "enter the conductivity of the material".into(), false);
    let cons = |f: &dyn Fn(&Construction) -> bool| -> Vec<String> {
        e.constructions.iter().filter(|c| c.kind != ConKind::Air && f(c)).map(|c| c.name.clone()).collect()
    };
    add(
        "U-value",
        cons(&|c| c.u.is_none()),
        format!(
            "give the layers of the type their conductivities, or set the project properties {KEY_U_WALL}, {KEY_U_ROOF}, {KEY_U_FLOOR}, {KEY_U_WINDOW}, {KEY_U_DOOR}, or the country's design values"
        ),
        false,
    );
    add(
        "solar heat gain coefficient",
        cons(&|c| c.kind == ConKind::Window && c.shgc.is_none()),
        format!("set the project property {KEY_SHGC} or the country's design values"),
        false,
    );
    add("density", names(&|m| m.density.is_none()), "enter the density of the material".into(), true);
    add("specific heat", names(&|m| m.specific_heat.is_none()), "enter the specific heat of the material".into(), true);
    out
}

fn horizontal(source: String, kind: SurfKind, space: usize, boundary: Boundary, construction: usize, poly: Vec<P3>, tilt: f64) -> Surface {
    let (origin, width, height) = bbox(&poly);
    Surface {
        source,
        kind,
        space,
        boundary,
        construction,
        area: poly_area(&poly),
        poly,
        tilt,
        azimuth: 0.0,
        origin,
        width,
        height,
        openings: vec![],
    }
}

/// The project as a gbXML 7.03 document, with what was left out or assumed.
pub fn export_gbxml(m: &Model) -> Result<(String, EnergyModel), String> {
    let e = build(m)?;
    Ok((gbxml::write(&e), e))
}

/// The project as an EnergyPlus 24.2 input file (IDF), with what was left out or assumed.
pub fn export_idf(m: &Model) -> Result<(String, EnergyModel), String> {
    let e = build(m)?;
    // EnergyPlus reads no object with a missing number: say what to enter instead of guessing
    let g = missing_data(&e);
    if !g.is_empty() {
        let list: Vec<String> = g.iter().map(|g| format!("{}: {}", g.what, g.how)).collect();
        return Err(format!("EnergyPlus needs numbers the project does not have. Missing {}", list.join("; ")));
    }
    Ok((idf::write(&e), e))
}

/// One line saying what an export wrote, for the status line and the tool answer.
pub fn describe(e: &EnergyModel) -> String {
    let s = e.summary();
    format!(
        "{} spaces, {} zones, {} surfaces, {} openings, {} constructions, floor area {:.1} m2",
        s.spaces, s.zones, s.surfaces, s.openings, s.constructions, s.floor_area
    )
}
