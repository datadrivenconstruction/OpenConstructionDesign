// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Host under the pointer: the element the ray meets first, so a hosted family
//! (door, window, opening) is placed by the face it was clicked on in 3D or in a section, and
//! by the wall axis in plan. Straight walls as boxes in f64; arc walls keep the plan route.
use super::pointer::{Feat, HostHit, Pointer, Ray3, ViewKind};
use super::adapter::ViewAdapter;
use super::scope::Target;
use crate::editor::{Editor, Wall};
use crate::grips::Kind;
use crate::opening_tool::{HostWall, SeenWall};
use ddc_geom::{v2, v3, V2, V3};

/// Local frame of a straight wall: origin `a` at its base, `u` along, `n` left normal.
struct Frame {
    o: V3,
    u: V3,
    n: V3,
    len: f64,
    half: f64,
    h: f64,
}

fn frame(ed: &Editor, w: &Wall) -> Option<Frame> {
    if w.bulge.abs() > 1e-9 {
        return None;
    }
    let d = w.b - w.a;
    let len = d.len();
    let t = ed.type_by_id(w.wall_type).map_or(0.0, |t| t.thickness());
    if len < 1e-9 || t <= 0.0 || w.height <= 0.0 {
        return None;
    }
    let u = v3(d.x / len, d.y / len, 0.0);
    Some(Frame {
        o: v3(w.a.x, w.a.y, ed.elevation + w.base_offset),
        u,
        n: v3(-u.y, u.x, 0.0),
        len,
        half: t / 2.0,
        h: w.height,
    })
}

/// Entry of the ray into the wall box: (t, feature, outward normal).
fn enter(f: &Frame, r: &Ray3) -> Option<(f64, Feat, V3)> {
    let q = r.o - f.o;
    let z = v3(0.0, 0.0, 1.0);
    // slabs: along, across, up
    let axes = [(f.u, 0.0, f.len), (f.n, -f.half, f.half), (z, 0.0, f.h)];
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut hit = None;
    for (k, (ax, lo, hi)) in axes.iter().enumerate() {
        let (o, d) = (q.dot(*ax), r.d.dot(*ax));
        if d.abs() < 1e-12 {
            if o < *lo || o > *hi {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo - o) / d, (hi - o) / d);
        let (near, far) = if a < b { (a, b) } else { (b, a) };
        if near > t0 {
            t0 = near;
            // the face crossed on entry looks against the ray
            hit = Some((k, if d > 0.0 { -1.0 } else { 1.0 }));
        }
        t1 = t1.min(far);
    }
    if t0 > t1 || t1 < 0.0 || t0 < 0.0 {
        return None;
    }
    let (k, sg) = hit?;
    Some(match k {
        1 => (t0, Feat::Side(sg as i8), f.n * sg),
        0 => (t0, Feat::Face, f.u * sg),
        _ => (t0, Feat::Face, z * sg),
    })
}

/// First wall the ray enters (ray starting outside every wall).
pub fn wall_hit(ed: &Editor, r: &Ray3) -> Option<HostHit> {
    wall_hit_of(ed, r, &|_| true)
}

/// [`wall_hit`] among the walls `takes` lets through.
pub fn wall_hit_of(ed: &Editor, r: &Ray3, takes: &dyn Fn(i64) -> bool) -> Option<HostHit> {
    let mut best: Option<(f64, HostHit)> = None;
    for w in ed.walls.iter().filter(|w| takes(w.id)) {
        let Some(f) = frame(ed, w) else { continue };
        let Some((t, feat, n)) = enter(&f, r) else { continue };
        if best.as_ref().is_none_or(|b| t < b.0) {
            let p = r.at(t);
            let axis = p - f.n * (p - f.o).dot(f.n);
            let h = HostHit { target: Target::Elem(Kind::Wall, w.id), feat, p, n, axis };
            best = Some((t, h));
        }
    }
    best.map(|b| b.1)
}

/// A wall of whatever level, with the model height of that level.
#[derive(Clone, Debug)]
pub struct Stand {
    pub wall: Wall,
    pub level: i64,
    pub elevation: f64,
}

/// The walls of every level for one state of the model.
pub type Stands = Option<((u64, u64), std::sync::Arc<Vec<Stand>>)>;

fn stands(ed: &Editor) -> std::sync::Arc<Vec<Stand>> {
    let key = ed.cache_key();
    let mut memo = ed.stands_memo.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, v)) = memo.as_ref().filter(|m| m.0 == key) {
        return v.clone();
    }
    let mut v = vec![];
    for (level, _, elevation) in ed.levels() {
        let walls = ed.walls_on(level).unwrap_or_default();
        v.extend(walls.into_iter().map(|wall| Stand { wall, level, elevation }));
    }
    let v = std::sync::Arc::new(v);
    *memo = Some((key, v.clone()));
    v
}

/// The wall `id`, on whatever level.
pub fn wall_of(ed: &Editor, id: i64) -> Option<Stand> {
    if let Some(w) = ed.walls.iter().find(|w| w.id == id) {
        return Some(Stand { wall: w.clone(), level: ed.level, elevation: ed.elevation });
    }
    stands(ed).iter().find(|s| s.wall.id == id).cloned()
}

/// How far (m) a point drawn on a wall may lie off its plain box: joints, coverings, rounding.
const OFF_BOX: f64 = 0.05;

/// How far the model point `p` lies off the body of the wall `s`; none: it is not on it.
fn off_body(ed: &Editor, s: &Stand, p: V3) -> Option<f64> {
    let q = v2(p.x, p.y);
    let w = seen_wall(ed, s, vec![]);
    let top = s.wall.top.iter().flatten().fold(s.wall.height, |h, p| h.max(p.1));
    let up = (w.z - p.z).max(p.z - w.z - top).max(0.0);
    let (axis, along) = w.wall.nearest(q);
    let side = match w.wall.bulge == 0.0 {
        true => (w.wall.at(along, w.mid) - q).len(),
        false => (axis - q).len() - w.mid.abs(),
    };
    // a corner reaches past the end of the axis by up to half the thickness
    let side = (side - w.wall.half).max(0.0);
    (up <= OFF_BOX && side <= OFF_BOX + w.wall.half / 2.0).then_some(side + up)
}

/// The door at the model point `p`, on whatever level: the height of its threshold and the
/// direction of its wall there.
pub fn door_at(ed: &Editor, p: V3) -> Option<(f64, V2)> {
    let all = stands(ed);
    all.iter().filter(|s| off_body(ed, s, p).is_some()).find_map(|s| {
        let w = seen_wall(ed, s, vec![]);
        let at = w.wall.nearest(v2(p.x, p.y)).1;
        let door = ed.openings_in(s.wall.id).ok()?.into_iter().find(|o| {
            o.kind == crate::opening_tool::Kind::Door && (o.along - OFF_BOX..=o.along + o.width + OFF_BOX).contains(&at)
        })?;
        let chord = w.wall.flat(door.along, door.width);
        Some((w.z + door.sill, chord.b - chord.a))
    })
}

/// The wall of another level the model point `p` lies on.
pub fn wall_at(ed: &Editor, p: V3) -> Option<Stand> {
    let all = stands(ed);
    let near = all.iter().filter(|s| s.level != ed.level).filter_map(|s| Some((off_body(ed, s, p)?, s)));
    near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, s)| s.clone())
}

/// The wall of another level whose door or window holds the model point `p`: its frame, glass,
/// hardware or the family that fills it.
pub fn filled_at(ed: &Editor, p: V3) -> Option<Stand> {
    let s = wall_at(ed, p)?;
    let w = seen_wall(ed, &s, vec![]);
    let along = w.wall.nearest(v2(p.x, p.y)).1;
    let holds = |o: &crate::opening_tool::Placed| {
        o.kind != crate::opening_tool::Kind::Void
            && (o.along - OFF_BOX..=o.along + o.width + OFF_BOX).contains(&along)
            && (o.sill - OFF_BOX..=o.sill + o.height + OFF_BOX).contains(&(p.z - w.z))
    };
    ed.openings_in(s.wall.id).ok()?.iter().any(holds).then_some(s)
}

/// Where the level line `o + t·d` runs inside the wall, seen in plan.
fn spans(w: &HostWall, o: V2, d: V2) -> Vec<(f64, f64)> {
    let dot = |a: V2, b: V2| a.x * b.x + a.y * b.y;
    if let Some(ax) = w.arc() {
        let c = o - ax.center;
        let (b, cc) = (dot(c, d), dot(c, c));
        let mut ts: Vec<f64> = [w.mid - w.half, w.mid + w.half]
            .into_iter()
            .filter_map(|off| {
                let r = ax.radius_at(off);
                let q = b * b - cc + r * r;
                (r > 0.0 && q > 0.0).then(|| [-b - q.sqrt(), -b + q.sqrt()])
            })
            .flatten()
            .collect();
        ts.sort_by(f64::total_cmp);
        return ts.windows(2).map(|t| (t[0], t[1])).filter(|t| w.reach(o + d * ((t.0 + t.1) / 2.0)).0 <= 0.0).collect();
    }
    let (u, n, q) = (w.dir(), w.normal(), o - w.a);
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for (ax, lo, hi) in [(u, 0.0, (w.b - w.a).len()), (n, w.mid - w.half, w.mid + w.half)] {
        let (p, v) = (dot(q, ax), dot(d, ax));
        if v.abs() < 1e-12 {
            if p < lo || p > hi {
                return vec![];
            }
            continue;
        }
        let (a, b) = ((lo - p) / v, (hi - p) / v);
        (t0, t1) = (t0.max(a.min(b)), t1.min(a.max(b)));
    }
    if t0 < t1 { vec![(t0, t1)] } else { vec![] }
}

/// The wall a section or an elevation shows under the pointer, on whatever level, with its model
/// point: cut by the plane or the first one behind it, as deep as the view goes. `covered` tells
/// whether something else stands between a point of the plane and the wall that far along a
/// direction: then no wall is shown there.
pub fn in_section(ed: &Editor, p: &Pointer, spec: &ddc_model::SectionSpec, shows: &dyn Fn(i64) -> bool, covered: &dyn Fn(V3, V2, f64) -> bool) -> Option<(V3, Stand)> {
    let at = p.point()?;
    let d = v2(p.ray.d.x, p.ray.d.y);
    let (a, b) = crate::editor::sec::ends(spec);
    let s = (v2(at.x, at.y) - a).dot((b - a) * (1.0 / (b - a).len().max(1e-9)));
    // the plane of the leg the pointer is on
    let legs = ddc_model::section_steps::legs(spec);
    let off = legs.iter().rfind(|l| s >= l.from).or(legs.first()).map_or(0.0, |l| l.off);
    let o = v2(at.x, at.y) + d * off;
    let far = if spec.far_clip { spec.depth } else { f64::INFINITY };
    let mut best: Option<(f64, i64)> = None;
    for s in stands(ed).iter() {
        let z = at.z - s.elevation - s.wall.base_offset;
        let top = s.wall.top.iter().flatten().fold(s.wall.height, |h, p| h.max(p.1));
        if !(0.0..=top).contains(&z) || !shows(s.wall.id) {
            continue;
        }
        let seen = spans(&ed.host(&s.wall), o, d).into_iter().filter(|t| t.1 > 0.0).map(|t| t.0.max(0.0));
        if let Some(t) = seen.min_by(f64::total_cmp).filter(|t| *t <= far && best.is_none_or(|b| *t < b.0)) {
            best = Some((t, s.wall.id));
        }
    }
    let (t, id) = best?;
    let unit = d.len();
    if unit <= 1e-9 || covered(v3(o.x, o.y, at.z), d * (1.0 / unit), t * unit) {
        return None;
    }
    let q = o + d * t;
    Some((v3(q.x, q.y, at.z), wall_of(ed, id)?))
}

/// `s` as the opening tool takes it, with the openings it has.
pub fn seen_wall(ed: &Editor, s: &Stand, openings: Vec<crate::opening_tool::Placed>) -> SeenWall {
    let wall = ed.host(&s.wall);
    SeenWall {
        mid: wall.mid,
        wall,
        openings,
        level: s.level,
        z: s.elevation + s.wall.base_offset,
    }
}

/// The hit of the ray `r` on the wall `s` at its point `p`.
pub fn hit_on(ed: &Editor, s: &Stand, r: &Ray3, p: V3) -> HostHit {
    let w = ed.host(&s.wall);
    let q = v2(p.x, p.y);
    let axis = w.nearest(q).0;
    let left = w.normal();
    let top = s.elevation + s.wall.base_offset + s.wall.height;
    let (feat, n) = if s.wall.top.is_none() && (p.z - top).abs() < 1e-3 && r.d.z < 0.0 {
        (Feat::Face, v3(0.0, 0.0, 1.0))
    } else {
        let out = match (q - axis).len() {
            l if w.bulge != 0.0 && l > 1e-6 => (q - axis) * (1.0 / l),
            _ => left,
        };
        let sg = if r.d.x * out.x + r.d.y * out.y > 0.0 { -1.0 } else { 1.0 };
        let n = out * sg;
        let side = if n.x * left.x + n.y * left.y < 0.0 { -1 } else { 1 };
        (Feat::Side(side), v3(n.x, n.y, 0.0))
    };
    HostHit { target: Target::Elem(Kind::Wall, s.wall.id), feat, p, n, axis: v3(axis.x, axis.y, p.z) }
}

/// Plan host: the wall whose axis is nearest within `radius`, the side by the cursor.
pub fn wall_near(ed: &Editor, p: V2, radius: f64) -> Option<HostHit> {
    let mut best: Option<(f64, HostHit)> = None;
    for w in &ed.walls {
        let Some(f) = frame(ed, w) else { continue };
        let q = p - v2(f.o.x, f.o.y);
        let (s, o) = (q.x * f.u.x + q.y * f.u.y, q.x * f.n.x + q.y * f.n.y);
        if !(0.0..=f.len).contains(&s) || o.abs() > radius {
            continue;
        }
        if best.as_ref().is_none_or(|b| o.abs() < b.0) {
            let sg = if o < 0.0 { -1.0 } else { 1.0 };
            let at = v3(p.x, p.y, f.o.z);
            let axis = at - f.n * o;
            let h = HostHit { target: Target::Elem(Kind::Wall, w.id), feat: Feat::Side(sg as i8), p: at, n: f.n * sg, axis };
            best = Some((o.abs(), h));
        }
    }
    best.map(|b| b.1)
}

/// `p` with the host of its route: the ray in 3D and section, the wall axis in plan. Only a
/// hosted family looks for a host; other tools keep the work-plane point.
pub fn attach(ed: &Editor, mut p: Pointer) -> Pointer {
    if !ed.opening_mode || p.seen {
        return p;
    }
    p.host = match p.view {
        ViewKind::Plan { .. } => p.plan().and_then(|q| wall_near(ed, q, ed.otool.radius)),
        _ => wall_hit(ed, &p.ray),
    };
    p
}

/// Along the wall axis and height above the wall base of a host point.
pub fn wall_local(ed: &Editor, wall: i64, p: V3) -> Option<(f64, f64)> {
    let w = ed.walls.iter().find(|w| w.id == wall)?;
    let f = frame(ed, w)?;
    let q = p - f.o;
    Some((q.dot(f.u), q.z))
}

/// The point on the face of the wall under the plan point `p` that looks toward `eye`, at
/// `z` above the wall base: what a user aims at in 3D to place on that wall.
pub fn face_point(ed: &Editor, p: V2, eye: V3, z: f64) -> Option<V3> {
    for w in &ed.walls {
        let Some(f) = frame(ed, w) else { continue };
        let q = p - v2(f.o.x, f.o.y);
        let (s, o) = (q.x * f.u.x + q.y * f.u.y, q.x * f.n.x + q.y * f.n.y);
        if !(0.0..=f.len).contains(&s) || o.abs() > f.half + 1e-9 {
            continue;
        }
        let side = if (eye - f.o).dot(f.n) < 0.0 { -1.0 } else { 1.0 };
        return Some(f.o + f.u * s + f.n * (side * f.half) + v3(0.0, 0.0, z.clamp(0.0, f.h)));
    }
    None
}

/// The screen pointer of `ad` that meets the wall under the plan point `q` at the same place
/// along its axis: the top of the axis (seen from above), else its middle height. What a
/// script click on a wall becomes in a 3D or section view.
pub fn aim(ed: &Editor, ad: &dyn ViewAdapter, q: V2) -> Option<Pointer> {
    let h = wall_near(ed, q, ed.otool.radius)?;
    let w = ed.walls.iter().find(|w| Target::Elem(Kind::Wall, w.id) == h.target)?;
    let f = frame(ed, w)?;
    let want = v2(h.axis.x, h.axis.y);
    [f.h, f.h / 2.0].into_iter().find_map(|z| {
        let p = attach(ed, ad.pointer_at(ad.project_at(h.axis + v3(0.0, 0.0, z))?));
        let hit = p.host?;
        let same = hit.target == h.target && (v2(hit.axis.x, hit.axis.y) - want).len() < 1e-6;
        same.then_some(p)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interact::adapter::{SectionAdapter, View3dAdapter};
    use crate::interact::pointer::WorkPlane;

    fn editor() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(6.0, 0.0))]);
        ed
    }

    #[test]
    fn ray_meets_the_wall_side_first() {
        let ed = editor();
        let half = ed.current_type().unwrap().thickness() / 2.0;
        // from the south, level with the middle of the wall
        let r = Ray3 { o: v3(2.0, -5.0, 1.0), d: v3(0.0, 1.0, 0.0) };
        let h = wall_hit(&ed, &r).unwrap();
        assert_eq!(h.feat, Feat::Side(-1));
        assert!((h.p - v3(2.0, -half, 1.0)).len() < 1e-9);
        assert!((h.n - v3(0.0, -1.0, 0.0)).len() < 1e-12);
        assert_eq!(wall_local(&ed, ed.walls[0].id, h.p).map(|l| (l.0 * 1e6).round() / 1e6), Some(2.0));
        // past the end: no host
        assert!(wall_hit(&ed, &Ray3 { o: v3(7.0, -5.0, 1.0), d: v3(0.0, 1.0, 0.0) }).is_none());
    }

    #[test]
    fn face_point_is_what_the_3d_ray_meets() {
        let ed = editor();
        let cam = ddc_render::OrbitCamera { distance: 40.0, ..Default::default() };
        let ad = View3dAdapter::new(&cam, [0.0, 0.0], [1600.0, 1200.0], 0.0, WorkPlane::level(ed.level, 0.0));
        let mut ed = ed;
        ed.start_opening(crate::opening_tool::OpeningType::window());
        let w = face_point(&ed, v2(3.0, 0.03), ad.eye, 1.0).unwrap();
        let p = attach(&ed, ad.pointer_at(ad.project_at(w).unwrap()));
        let h = p.host.expect("wall under the pointer");
        assert!((h.p - w).len() < 1e-9, "{:?} vs {w:?}", h.p);
        let (along, up) = wall_local(&ed, ed.walls[0].id, h.p).unwrap();
        assert!((along - 3.0).abs() < 1e-9 && (up - 1.0).abs() < 1e-9);
        // plan tools see the axis point under it
        assert_eq!(p.plan(), Some(v2(3.0, 0.0)));
    }

    #[test]
    fn a_line_runs_through_a_straight_and_an_arc_wall() {
        let ed = editor();
        let half = ed.current_type().unwrap().thickness() / 2.0;
        let is = |got: Vec<(f64, f64)>, mid: f64| {
            matches!(got[..], [(a, b)] if (a - mid + half).abs() < 1e-9 && (b - mid - half).abs() < 1e-9)
        };
        let up = |w: &HostWall, x: f64| spans(w, v2(x, -10.0), v2(0.0, 1.0));
        let straight = ed.host(&ed.walls[0]);
        assert!(is(up(&straight, 2.0), 10.0), "{:?}", up(&straight, 2.0));
        assert!(up(&straight, 6.5).is_empty(), "past its end");
        // half a circle of 3 m about (3, 0), on one side of its chord
        for (bulge, y) in [(1.0, -3.0), (-1.0, 3.0)] {
            let arc = ed.host(&Wall { bulge, ..ed.walls[0].clone() });
            assert!(is(up(&arc, 3.0), 10.0 + y), "{bulge}: {:?}", up(&arc, 3.0));
            assert!(up(&arc, 7.0).is_empty());
        }
    }

    #[test]
    fn section_click_on_the_far_wall_hosts_it() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(6.0, 0.0)), (v2(6.0, 0.0), v2(6.0, 4.0))]);
        ed.start_opening(crate::opening_tool::OpeningType::window());
        let east = ed.walls[1].id;
        // a cut across the building looking at the east wall, one of the two directions
        let hit = [(v2(3.0, -1.0), v2(3.0, 5.0)), (v2(3.0, 5.0), v2(3.0, -1.0))].into_iter().find_map(|(a, b)| {
            let ad = SectionAdapter::new(1, a, b, v2(0.0, 0.0), 100.0, [1600.0, 1200.0])?;
            aim(&ed, &ad, v2(6.0, 2.0))
        });
        let h = hit.expect("east wall under a section pointer").host.unwrap();
        assert_eq!(h.target, Target::Elem(Kind::Wall, east));
        let (along, _) = wall_local(&ed, east, h.p).unwrap();
        assert!((along - 2.0).abs() < 1e-6, "{along}");
    }
}
