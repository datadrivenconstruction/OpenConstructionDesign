// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What is built is right for any sizes: closed bodies without self-cuts and doubled faces, no gap
//! and no overlap between joined elements, volumes and areas as worked out by hand.
//! Case count: `DDC_PROP_CASES`. Sizes are whole centimetres and degrees, so a failure shrinks to
//! round numbers.

use ddc_geom::csg::Body;
use ddc_geom::mesh::Mesh;
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::{v2, v3, Tol, V2, V3};
use ddc_model::{
    BeamJoin, BeamSpec, ColumnSpec, CurtainSpec, GridLines, Just, LayerSpec, MemberShape, Model, MullionSection,
    OpeningHost, OpeningSpec, RailingHost, RailingSpec, RoofKind, RoofSpec, RoomSpec, SkylightSpec, SlabSpec, StairShape,
    StairSpec, WallSpec,
};
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

type P = (f64, f64);
type Check = Result<(), String>;

fn cases(default: u32) -> ProptestConfig {
    let n = std::env::var("DDC_PROP_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(default);
    ProptestConfig {
        cases: n,
        failure_persistence: Some(Box::new(FileFailurePersistence::Off)),
        max_shrink_iters: 2000,
        ..ProptestConfig::default()
    }
}

fn told(r: Check) -> Result<(), TestCaseError> {
    r.map_err(TestCaseError::fail)
}

fn near(what: &str, got: f64, hand: f64, rel: f64) -> Check {
    match (got - hand).abs() <= rel * hand.abs().max(0.01) {
        true => Ok(()),
        false => Err(format!("{what}: {got:.6}, by hand {hand:.6}")),
    }
}

// ---------- one body ----------

/// Closed, outward, without faces that cross or lie on each other.
fn sound(what: &str, b: &Body) -> Check {
    sound_but(what, b, false, SKIN)
}

/// `touching`: the body is made of pieces laid against each other, so their faces may lie on each other;
/// `skin`: how deep they may stand in each other.
fn sound_but(what: &str, b: &Body, touching: bool, skin: f64) -> Check {
    b.check_closed(Tol::default()).map_err(|e| format!("{what}: {e}"))?;
    if b.volume() <= 0.0 {
        return Err(format!("{what}: volume {}", b.volume()));
    }
    let tris: Vec<[V3; 3]> = b
        .polys
        .iter()
        .flat_map(|p| (1..p.pts.len() - 1).map(|i| [p.pts[0], p.pts[i], p.pts[i + 1]]))
        .filter(|t| (t[1] - t[0]).cross(t[2] - t[0]).len() > 1e-9)
        .collect();
    let boxes: Vec<[V3; 2]> = tris.iter().map(|t| bounds(t)).collect();
    for i in 0..tris.len() {
        for j in i + 1..tris.len() {
            if apart(&boxes[i], &boxes[j]) {
                continue;
            }
            let (s, t) = (&tris[i], &tris[j]);
            if pierces(s, t, skin) || pierces(t, s, skin) {
                return Err(format!("{what}: faces cross: {s:?} and {t:?}"));
            }
            if !touching && (lies_on(s, t) || lies_on(t, s)) {
                return Err(format!("{what}: doubled face: {s:?} and {t:?}"));
            }
        }
    }
    Ok(())
}

fn bounds(p: &[V3]) -> [V3; 2] {
    p.iter().fold([v3(f64::MAX, f64::MAX, f64::MAX), v3(f64::MIN, f64::MIN, f64::MIN)], |[a, b], q| {
        [v3(a.x.min(q.x), a.y.min(q.y), a.z.min(q.z)), v3(b.x.max(q.x), b.y.max(q.y), b.z.max(q.z))]
    })
}

fn apart(a: &[V3; 2], b: &[V3; 2]) -> bool {
    let e = 1e-5;
    a[1].x < b[0].x - e || b[1].x < a[0].x - e || a[1].y < b[0].y - e || b[1].y < a[0].y - e || a[1].z < b[0].z - e || b[1].z < a[0].z - e
}

const SKIN: f64 = 1e-4;

/// `q`, a point of the plane of `t`, is inside `t` and more than `skin` from its edges.
fn within(t: &[V3; 3], n: V3, q: V3, skin: f64) -> bool {
    (0..3).all(|k| {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        n.cross(b - a).dot(q - a) / (b - a).len() > skin
    })
}

/// An edge of `s` runs through the inside of `t`.
fn pierces(s: &[V3; 3], t: &[V3; 3], skin: f64) -> bool {
    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalized();
    let d = [0, 1, 2].map(|k| n.dot(s[k] - t[0]));
    (0..3).any(|k| {
        let (da, db) = (d[k], d[(k + 1) % 3]);
        da.abs() > skin && db.abs() > skin && da * db < 0.0 && within(t, n, s[k] + (s[(k + 1) % 3] - s[k]) * (da / (da - db)), skin)
    })
}

/// The middle of `s` lies in the inside of the coplanar `t`.
fn lies_on(s: &[V3; 3], t: &[V3; 3]) -> bool {
    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalized();
    s.iter().all(|p| n.dot(*p - t[0]).abs() < 1e-6) && within(t, n, (s[0] + s[1] + s[2]) * (1.0 / 3.0), SKIN)
}

fn bodies(m: &Model, kind: &str, id: i64) -> Result<Vec<Body>, String> {
    bodies_but(m, kind, id, kind == "curtain_wall")
}

fn bodies_but(m: &Model, kind: &str, id: i64, touching: bool) -> Result<Vec<Body>, String> {
    let parts = m.joined_parts(kind, id).map_err(|e| format!("{kind} {id}: {e}"))?;
    for (k, b) in &parts {
        sound_but(&format!("{kind} {id} layer {k}"), b, touching, SKIN)?;
    }
    Ok(parts.into_iter().map(|p| p.1).collect())
}

fn volume(b: &[Body]) -> f64 {
    b.iter().map(Body::volume).sum()
}

fn holding(all: &[Body], q: V3) -> usize {
    all.iter().filter(|b| b.contains(q)).count()
}

/// Distance of `q` to the nearest face, so a point on a joint is not judged.
fn at_a_face(all: &[Body], q: V3) -> bool {
    all.iter().flat_map(|b| &b.polys).any(|p| {
        p.plane.dist(q).abs() < 1e-3 && {
            let [a, b] = bounds(&p.pts);
            let e = 2e-3;
            q.x > a.x - e && q.x < b.x + e && q.y > a.y - e && q.y < b.y + e && q.z > a.z - e && q.z < b.z + e
        }
    })
}

/// No point of the box of `all` is in two of the bodies.
fn no_overlap(what: &str, all: &[Body], n: usize) -> Check {
    let pts: Vec<V3> = all.iter().flat_map(|b| b.polys.iter().flat_map(|p| p.pts.iter().copied())).collect();
    let [a, b] = bounds(&pts);
    let at = |lo: f64, hi: f64, i: usize| lo + (hi - lo) * (i as f64 + 0.417) / n as f64;
    for i in 0..n * n * n {
        let q = v3(at(a.x, b.x, i % n), at(a.y, b.y, i / n % n), at(a.z, b.z, i / n / n));
        if holding(all, q) > 1 && !at_a_face(all, q) {
            return Err(format!("{what}: two bodies at {q:?}"));
        }
    }
    Ok(())
}

// ---------- the model ----------

fn model() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    (m, level)
}

fn layers(t: &[i32]) -> Vec<LayerSpec> {
    t.iter().enumerate().map(|(i, t)| LayerSpec { material: format!("M{i}"), thickness: *t as f64 / 100.0 }).collect()
}

fn sum(m: &Model, sql: &str, id: i64) -> f64 {
    m.sql().query_row(sql, [id], |r| r.get::<_, Option<f64>>(0)).unwrap().unwrap_or(0.0)
}

fn wall_volume(m: &Model, w: i64) -> f64 {
    sum(m, "SELECT SUM(volume) FROM wall_qty WHERE wall=?1", w)
}

#[derive(Clone, Debug)]
struct Wall {
    a: P,
    b: P,
    /// Layers, cm.
    t: Vec<i32>,
    h: f64,
}

impl Wall {
    fn thick(&self) -> f64 {
        self.t.iter().sum::<i32>() as f64 / 100.0
    }
    fn len(&self) -> f64 {
        (self.b.0 - self.a.0).hypot(self.b.1 - self.a.1)
    }
    /// Points of the drawn strip, a little inside its faces.
    fn inside(&self) -> Vec<V3> {
        let l = self.len();
        let d = v2((self.b.0 - self.a.0) / l, (self.b.1 - self.a.1) / l);
        let mut out = vec![];
        for u in [0.004, 0.03, 0.08, 0.17, 0.31, 0.5, 0.69, 0.83, 0.92, 0.97, 0.996] {
            for s in [-0.47, -0.3, -0.11, 0.07, 0.26, 0.46] {
                for z in [0.01, 0.37, 0.71, 0.99] {
                    let (u, s) = (u * l, s * self.thick());
                    out.push(v3(self.a.0 + d.x * u - d.y * s, self.a.1 + d.y * u + d.x * s, z * self.h));
                }
            }
        }
        out
    }
}

fn build(m: &mut Model, level: i64, walls: &[Wall]) -> Result<Vec<i64>, String> {
    let mut ids = vec![];
    for w in walls {
        let name = format!("{:?}", w.t);
        let known = m.sql().query_row("SELECT id FROM wall_type WHERE name=?1", [&name], |r| r.get(0));
        let wall_type = match known {
            Ok(id) => id,
            Err(_) => m.add_wall_type(&name, &layers(&w.t)).map_err(|e| e.to_string())?,
        };
        let s = WallSpec { a: w.a, b: w.b, level, base_offset: 0.0, height: w.h, wall_type, offset0: None };
        ids.push(m.add_wall(&s).map_err(|e| e.to_string())?);
    }
    Ok(ids)
}

/// Distance from the node of the corner where the faces of two strips of half widths `a` and `b` meet,
/// `sin` and `cos` of the angle between them.
fn corner_reach(a: f64, b: f64, sin: f64, cos: f64) -> f64 {
    (a * a + b * b + 2.0 * a * b * cos).max(0.0).sqrt() / sin.abs().max(1e-9)
}

/// Two walls whose mitre is not cut off: a longer one than twice both thicknesses is built as a bevel.
fn mitred(w: &[Wall; 2], deg: i32) -> bool {
    let (sin, cos) = (deg as f64).to_radians().sin_cos();
    corner_reach(w[0].thick() / 2.0, w[1].thick() / 2.0, sin, cos) < 2.0 * (w[0].thick() + w[1].thick()) - 1e-6
}

/// Near the end of wall `i` at another wall its drawn strip runs past the mitre or the face it ends
/// at: there a point of it may be in no wall.
fn at_a_node(walls: &[Wall], i: usize, q: V3) -> bool {
    let unit = |w: &Wall| v2((w.b.0 - w.a.0) / w.len(), (w.b.1 - w.a.1) / w.len());
    walls.iter().enumerate().filter(|(j, _)| *j != i).any(|(_, o)| {
        let (d, e) = (unit(&walls[i]), unit(o));
        // a wall that runs through the node meets the other on both sides
        let through = o.a != (0.0, 0.0) || walls[i].a != (0.0, 0.0);
        let cos = if through { d.dot(e).abs() } else { d.dot(e) };
        let reach = corner_reach(walls[i].thick() / 2.0, o.thick() / 2.0, d.cross(e), cos);
        // a flat angle is never mitred farther than this; a sharp one is a bevel open up to `reach`
        let limit = if cos < 0.0 { 2.0 * (walls[i].thick() + o.thick()) } else { f64::MAX };
        v2(q.x, q.y).len() <= reach.min(limit) + 1e-3
    })
}

/// Sound bodies, schedule = body, every point of every strip in one body and never in two. Returns the volume.
fn joined(m: &Model, walls: &[Wall], ids: &[i64]) -> Result<f64, String> {
    let mut all = vec![];
    for &w in ids {
        let b = bodies(m, "wall", w)?;
        near(&format!("schedule of wall {w} against its body"), wall_volume(m, w), volume(&b), 1e-3)?;
        all.extend(b);
    }
    for (i, w) in walls.iter().enumerate() {
        for q in w.inside() {
            let n = holding(&all, q);
            if n != 1 && !at_a_face(&all, q) && !(n == 0 && at_a_node(walls, i, q)) {
                return Err(format!("{} bodies at {q:?} of wall {i}", n));
            }
        }
    }
    Ok(volume(&all))
}

/// The walls fill at least `hand`: no wedge is missing at the joint.
fn filled(got: f64, hand: f64) -> Check {
    match got >= hand * 0.998 {
        true => Ok(()),
        false => Err(format!("walls of {got:.6}, by hand at least {hand:.6}")),
    }
}

fn polar(l: i32, deg: i32) -> P {
    let a = (deg as f64).to_radians();
    (l as f64 / 100.0 * a.cos(), l as f64 / 100.0 * a.sin())
}

fn thickness() -> impl Strategy<Value = Vec<i32>> {
    prop::collection::vec(1i32..25, 1..4).prop_filter("thin", |t| (5..=50).contains(&t.iter().sum::<i32>()))
}

fn length() -> impl Strategy<Value = i32> {
    250i32..800
}

fn height() -> impl Strategy<Value = f64> {
    (20i32..45).prop_map(|h| h as f64 / 10.0)
}

fn corner(la: i32, lb: i32, deg: i32, ta: Vec<i32>, tb: Vec<i32>, ha: f64, hb: f64) -> [Wall; 2] {
    [Wall { a: (0.0, 0.0), b: polar(la, 0), t: ta, h: ha }, Wall { a: (0.0, 0.0), b: polar(lb, deg), t: tb, h: hb }]
}

/// Nodes whose filler ran out and back on one line: the body of its owner did not close.
#[test]
fn four_walls_with_two_nearly_in_line() {
    let nodes = [
        ([318, 250, 250, 250], [0, 42, 115, 181], [vec![5], vec![17], vec![5], vec![2, 7, 11]]),
        ([250, 381, 412, 573], [0, 46, 98, 170], [vec![18, 6, 18], vec![5, 10], vec![6, 14], vec![3, 2]]),
    ];
    for (ls, at, t) in nodes {
        let walls: Vec<Wall> = (0..4).map(|i| Wall { a: (0.0, 0.0), b: polar(ls[i], at[i]), t: t[i].clone(), h: 2.0 }).collect();
        let (mut m, l) = model();
        let ids = build(&mut m, l, &walls).unwrap();
        joined(&m, &walls, &ids).unwrap();
    }
}

proptest! {
    #![proptest_config(cases(150))]

    /// The mitre line of two centred walls runs through the node: each area is its axis length by its thickness.
    #[test]
    fn corner_of_two_equal_heights(la in length(), lb in length(), deg in 30i32..179, ta in 5i32..50, tb in 5i32..50, h in height(), turn in any::<bool>()) {
        told((|| {
            let walls = corner(la, lb, if turn { -deg } else { deg }, vec![ta], vec![tb], h, h);
            let (mut m, l) = model();
            let ids = build(&mut m, l, &walls)?;
            let v = joined(&m, &walls, &ids)?;
            if !mitred(&walls, deg) {
                return Ok(());
            }
            near("volume of both", v, walls.iter().map(|w| w.len() * w.thick() * h).sum(), 2e-3)
        })())?;
    }

    #[test]
    fn sharp_corner(la in 400i32..800, lb in 400i32..800, deg in 8i32..30, ta in 5i32..30, tb in 5i32..30, h in height()) {
        told((|| {
            let walls = corner(la, lb, deg, vec![ta], vec![tb], h, h);
            let (mut m, l) = model();
            let ids = build(&mut m, l, &walls)?;
            // the mitre runs through the node, so each wall is its axis length by its thickness
            let v = joined(&m, &walls, &ids)?;
            if !mitred(&walls, deg) {
                return Ok(());
            }
            filled(v, walls.iter().map(|w| w.len() * w.thick() * w.h).sum())
        })())?;
    }

    #[test]
    fn corner_of_layers_and_heights(la in length(), lb in length(), deg in 30i32..180, ta in thickness(), tb in thickness(), ha in height(), hb in height()) {
        told((|| {
            let walls = corner(la, lb, deg, ta, tb, ha, hb);
            let (mut m, l) = model();
            let ids = build(&mut m, l, &walls)?;
            // the mitre runs through the node, so each wall is its axis length by its thickness
            let v = joined(&m, &walls, &ids)?;
            if !mitred(&walls, deg) {
                return Ok(());
            }
            filled(v, walls.iter().map(|w| w.len() * w.thick() * w.h).sum())
        })())?;
    }

    /// The stem ends at the face of the through wall.
    #[test]
    fn tee_of_equal_heights(l1 in length(), l2 in length(), ls in length(), deg in 30i32..151, t in 5i32..50, ts in 5i32..40, h in height()) {
        told((|| {
            let walls = [
                Wall { a: polar(l1, 180), b: polar(l2, 0), t: vec![t], h },
                Wall { a: (0.0, 0.0), b: polar(ls, deg), t: vec![ts], h },
            ];
            let (mut m, l) = model();
            let ids = build(&mut m, l, &walls)?;
            let v = joined(&m, &walls, &ids)?;
            let stem = walls[1].len() - walls[0].thick() / 2.0 / (deg as f64).to_radians().sin();
            near("volume of both", v, (walls[0].len() * walls[0].thick() + stem * walls[1].thick()) * h, 2e-3)
        })())?;
    }

    #[test]
    fn tee_of_layers_and_heights(l1 in length(), l2 in length(), ls in length(), deg in 30i32..151, t in thickness(), ts in thickness(), h in height(), hs in height()) {
        told((|| {
            let walls = [
                Wall { a: polar(l1, 180), b: polar(l2, 0), t, h },
                Wall { a: (0.0, 0.0), b: polar(ls, deg), t: ts, h: hs },
            ];
            let (mut m, l) = model();
            let ids = build(&mut m, l, &walls)?;
            let stem = walls[1].len() - walls[0].thick() / 2.0 / (deg as f64).to_radians().sin();
            let hand = walls[0].len() * walls[0].thick() * h + stem * walls[1].thick() * hs;
            filled(joined(&m, &walls, &ids)?, hand)
        })())?;
    }

    #[test]
    fn cross_of_two_walls(l1 in length(), l2 in length(), l3 in length(), l4 in length(), deg in 30i32..151, t in 5i32..50, ts in 5i32..40, h in height()) {
        told((|| {
            let walls = [
                Wall { a: polar(l1, 180), b: polar(l2, 0), t: vec![t], h },
                Wall { a: polar(l3, deg - 180), b: polar(l4, deg), t: vec![ts], h },
            ];
            let (mut m, l) = model();
            let ids = build(&mut m, l, &walls)?;
            let v = joined(&m, &walls, &ids)?;
            let (a, b) = (walls[0].thick(), walls[1].thick());
            let both = a * b / (deg as f64).to_radians().sin();
            near("volume of both", v, (walls[0].len() * a + walls[1].len() * b - both) * h, 2e-3)
        })())?;
    }

    #[test]
    fn four_walls_at_one_point(ls in prop::collection::vec(length(), 4), d in prop::collection::vec(40i32..88, 3), t in prop::collection::vec(thickness(), 4), h in height()) {
        told((|| {
            let at = [0, d[0], d[0] + d[1], d[0] + d[1] + d[2]];
            let walls: Vec<Wall> = (0..4).map(|i| Wall { a: (0.0, 0.0), b: polar(ls[i], at[i]), t: t[i].clone(), h }).collect();
            let (mut m, l) = model();
            let ids = build(&mut m, l, &walls)?;
            joined(&m, &walls, &ids).map(|_| ())
        })())?;
    }

    /// The figures do not depend on the order in which the walls were drawn, nor on their direction.
    #[test]
    fn corner_drawn_the_other_way(la in length(), lb in length(), deg in 30i32..179, ta in 5i32..50, tb in 5i32..50, h in height(), hb in height()) {
        told((|| {
            let walls = corner(la, lb, deg, vec![ta], vec![tb], h, hb);
            let turned: Vec<Wall> = walls.iter().rev().map(|w| Wall { a: w.b, b: w.a, ..w.clone() }).collect();
            let of = |walls: &[Wall]| -> Result<Vec<f64>, String> {
                let (mut m, l) = model();
                Ok(build(&mut m, l, walls)?.iter().map(|&w| wall_volume(&m, w)).collect())
            };
            let (one, two) = (of(&walls)?, of(&turned)?);
            near("first wall", two[1], one[0], 1e-4)?;
            near("second wall", two[0], one[1], 1e-4)
        })())?;
    }

    // ---------- openings ----------

    /// A window anywhere along a wall of a corner takes no more than its own hole; the other wall gives
    /// only what of it stands in the hole, at the joint.
    #[test]
    fn window_near_a_corner(la in length(), deg in 45i32..136, ta in 5i32..50, tb in 5i32..50, along in 0i32..200, w in 30i32..180, sill in 0i32..120, oh in 30i32..150) {
        told((|| {
            let walls = corner(la, 400, deg, vec![ta], vec![tb], 3.0, 3.0);
            let (mut m, l) = model();
            let ids = build(&mut m, l, &walls)?;
            let before = [wall_volume(&m, ids[0]), wall_volume(&m, ids[1])];
            let [along, width, sill, height] = [along, w, sill, oh].map(|x| x as f64 / 100.0);
            let o = OpeningSpec { along, width, sill, height, kind: "window".into() };
            match m.add_opening(ids[0], &o) {
                Err(e) if e.to_string().trim().is_empty() => return Err("refused without a word".into()),
                Err(_) if along + width > walls[0].len() => return Ok(()),
                Err(e) => return Err(format!("refused: {e}")),
                Ok(_) => {}
            }
            let b = bodies(&m, "wall", ids[0])?;
            near("schedule against body", wall_volume(&m, ids[0]), volume(&b), 1e-3)?;
            let other = bodies(&m, "wall", ids[1])?;
            near("schedule of the other wall against its body", wall_volume(&m, ids[1]), volume(&other), 1e-3)?;
            let hole = width * height * walls[0].thick();
            // clear of the joint the hole is whole
            let sin = (deg as f64).to_radians().sin();
            let clear = (walls[0].thick() + walls[1].thick()) / 2.0 / sin * 2.0;
            let gave = before[1] - volume(&other);
            let shared = if along < clear { walls[0].thick() * walls[1].thick() / sin * height } else { 0.0 };
            if gave < -1e-3 * before[1] || gave > shared + 1e-3 * before[1] {
                return Err(format!("the other wall gave {gave}, at most {shared} of it stands in the hole"));
            }
            let took = before[0] - volume(&b);
            if along > clear && along + width <= walls[0].len() {
                near("hole", took, hole, 2e-3)?;
            }
            if took > hole * 1.001 || took < 0.0 {
                return Err(format!("the hole took {took} of {hole}"));
            }
            Ok(())
        })())?;
    }

    /// Volume of a curved wall is its arc length by thickness by height; a hole has parallel sides as far
    /// apart as typed, so it takes the arc over that chord.
    #[test]
    fn curved_wall_with_a_window(la in 300i32..900, bulge in 5i32..100, left in any::<bool>(), t in 5i32..40, h in height(), along in 30i32..150, w in 40i32..120) {
        told((|| {
            let (l, t) = (la as f64 / 100.0, t as f64 / 100.0);
            let b = bulge as f64 / 100.0 * if left { 1.0 } else { -1.0 };
            let half = 2.0 * b.abs().atan();
            let r = l / 2.0 / half.sin();
            // a radius below the thickness is no wall
            if r <= t {
                return Ok(());
            }
            let (mut m, lv) = model();
            let ids = build(&mut m, lv, &[Wall { a: (0.0, 0.0), b: (l, 0.0), t: vec![(t * 100.0).round() as i32], h }])?;
            m.set_wall_bulge(ids[0], b).map_err(|e| e.to_string())?;
            let whole = bodies(&m, "wall", ids[0])?;
            near("schedule", wall_volume(&m, ids[0]), 2.0 * half * r * t * h, 1e-3)?;
            near("body", volume(&whole), 2.0 * half * r * t * h, 5e-3)?;
            let (along, width) = (along as f64 / 100.0, w as f64 / 100.0);
            let o = OpeningSpec { along, width, sill: 0.8, height: 1.0, kind: "window".into() };
            m.add_opening(ids[0], &o).map_err(|e| e.to_string())?;
            let holed = bodies(&m, "wall", ids[0])?;
            near("schedule against body with the window", wall_volume(&m, ids[0]), volume(&holed), 5e-3)?;
            near("hole of the body", volume(&whole) - volume(&holed), 2.0 * r * (width / 2.0 / r).asin() * t, 1e-2)
        })())?;
    }

    // ---------- floors ----------

    #[test]
    fn floor_with_holes(w in 40i32..120, d in 40i32..120, t in thickness(), holes in prop::collection::vec((0i32..100, 0i32..100, 1i32..30, 1i32..30), 0..5)) {
        told((|| {
            let (mut m, l) = model();
            let slab_type = m.add_slab_type("S", &layers(&t)).map_err(|e| e.to_string())?;
            let (w, d) = (w as f64 / 10.0, d as f64 / 10.0);
            let id = m.add_slab(&SlabSpec { level: l, slab_type, offset: 0.0, outer: rect(0.0, 0.0, w, d), holes: vec![] }).map_err(|e| e.to_string())?;
            let mut cut: Vec<[f64; 4]> = vec![];
            for h in &holes {
                let [x, y, a, b] = [h.0, h.1, h.2, h.3].map(|v| v as f64 / 10.0);
                let before = sum(&m, "SELECT SUM(volume) FROM slab_qty WHERE slab=?1", id);
                match m.add_host_opening(OpeningHost::Slab(id), &closed(&rect(x, y, a, b)), false) {
                    Ok(_) => cut.push([x, y, (x + a).min(w), (y + b).min(d)]),
                    Err(e) => {
                        if x + a < w && y + b < d && x > 0.0 && y > 0.0 {
                            return Err(format!("a hole inside the floor is refused: {e}"));
                        }
                        near("after a refused hole", sum(&m, "SELECT SUM(volume) FROM slab_qty WHERE slab=?1", id), before, 1e-12)?;
                    }
                }
            }
            let left = w * d - covered(&cut);
            if left < 0.01 {
                return Ok(());
            }
            let tt = t.iter().sum::<i32>() as f64 / 100.0;
            near("schedule", sum(&m, "SELECT SUM(volume) FROM slab_qty WHERE slab=?1", id), left * tt, 1e-3)?;
            near("body", volume(&bodies(&m, "slab", id)?), left * tt, 1e-3)
        })())?;
    }

    // ---------- roofs ----------

    /// Equal slopes over any right-angled plan: surface = plan / cos, volume = surface by thickness.
    #[test]
    fn hipped_roof(plan in plan(), deg in 5i32..65, over in 0i32..100, t in thickness()) {
        told(roof(&plan, &vec![Some(deg as f64); plan.len()], over, &t).map(|_| ()))?;
    }

    #[test]
    fn gable_roof(w in 40i32..150, d in 40i32..150, deg in 5i32..65, over in 0i32..100, t in thickness()) {
        let s = Some(deg as f64);
        told(roof(&rect(0.0, 0.0, w as f64 / 10.0, d as f64 / 10.0), &[s, None, s, None], over, &t).map(|_| ()))?;
    }

    /// Every edge its own slope or none: the plan is covered and the body is sound.
    #[test]
    fn roof_of_mixed_slopes(plan in plan(), degs in prop::collection::vec(prop::option::weighted(0.75, 10i32..60), 8), over in 0i32..80) {
        let mut slopes: Vec<Option<f64>> = degs.iter().take(plan.len()).map(|d| d.map(f64::from)).collect();
        if slopes.iter().all(Option::is_none) {
            slopes[0] = Some(30.0);
        }
        match roof(&plan, &slopes, over, &[20]) {
            // no plane of a sloped edge covers the part of an angled plan behind its gables
            Err(e) if plan.len() > 4 && slopes.contains(&None) && e.contains("could not be solved for this outline") => {}
            r => told(r.map(|_| ()))?,
        }
    }

    /// The top ridge ends 7.5 micrometres beside the ridge of the underside.
    #[test]
    fn roof_whose_ridge_almost_vanishes(turn in 0usize..2, t in 1i32..30) {
        let slopes = [[29.0, 23.0, 28.0, 23.0], [28.0, 23.0, 29.0, 23.0]][turn].map(Some);
        for t in [20, t] {
            told(roof(&rect(0.0, 0.0, 6.9, 5.4), &slopes, 0, &[t]).map(|_| ()))?;
        }
    }

    /// Slopes from 0.0001 to 0.1 degrees apart.
    #[test]
    fn roof_of_nearly_equal_slopes(w in 40i32..150, d in 40i32..150, deg in 10i32..55, more in prop::collection::vec(-1i32..2, 4), exp in 10i32..41, t in 2i32..40) {
        let apart = 10f64.powf(-exp as f64 / 10.0);
        let slopes: Vec<Option<f64>> = more.iter().map(|k| Some(deg as f64 + *k as f64 * apart)).collect();
        told(roof(&rect(0.0, 0.0, w as f64 / 10.0, d as f64 / 10.0), &slopes, 0, &[t]).map(|_| ()))?;
    }

    #[test]
    fn skylight_and_dormer_take_their_hole(w in 70i32..150, d in 70i32..150, deg in 15i32..60, t in 10i32..40, sx in 200i32..500, sw in 50i32..120, sl in 50i32..120) {
        told((|| {
            let (w, d, s) = (w as f64 / 10.0, d as f64 / 10.0, Some(deg as f64));
            let cos = (deg as f64).to_radians().cos();
            let (mut m, id, whole) = roof(&rect(0.0, 0.0, w, d), &[s, None, s, None], 0, &[t])?;
            let (sw, sl, t) = (sw as f64 / 100.0, sl as f64 / 100.0, t as f64 / 100.0);
            let k = SkylightSpec { roof: id, center: (sx as f64 / 100.0, d / 4.0), width: sw, length: sl, curb: 0.1 };
            let of = |m: &Model| sum(m, "SELECT SUM(volume) FROM roof_qty WHERE roof=?1", id);
            if let Err(e) = m.add_skylight(&k) {
                return Err(format!("skylight refused: {e}"));
            }
            let b = bodies(&m, "roof", id)?;
            near("skylight, body", whole - volume(&b), sw * sl * t, 1e-2)?;
            near("skylight, schedule", whole - of(&m), sw * sl * t, 1e-2)?;
            let (curb, glass) = m.skylight_mesh(k_id(&m, id)?).map_err(|e| e.to_string())?;
            sound("skylight curb", &Body::from_mesh(&curb, 0))?;
            sound("skylight glass", &Body::from_mesh(&glass, 0))?;
            let hole = rect(1.0, d - d / 4.0 - 0.6, 0.8, 1.2);
            let before = volume(&b);
            m.add_host_opening(OpeningHost::Roof(id), &closed(&hole), true).map_err(|e| format!("dormer: {e}"))?;
            let b = bodies(&m, "roof", id)?;
            near("dormer, body", before - volume(&b), 0.8 * 1.2 / cos * t, 1e-2)?;
            near("dormer, schedule against body", of(&m), volume(&b), 1e-2)
        })())?;
    }

    /// Walls under a roof: nothing of them above its underside, nothing missing below it.
    #[test]
    fn walls_under_a_roof(plan in plan(), deg in 10i32..55, over in 0i32..80, tw in 10i32..40, gable in any::<bool>()) {
        told((|| {
            let gable = gable && plan.len() == 4;
            let slopes: Vec<Option<f64>> = (0..plan.len()).map(|i| (!gable || i % 2 == 0).then_some(deg as f64)).collect();
            let (mut m, r, _) = roof(&plan, &slopes, over, &[20])?;
            let l: i64 = m.sql().query_row("SELECT min(id) FROM level", [], |r| r.get(0)).unwrap();
            let n = plan.len();
            let walls: Vec<Wall> = (0..n).map(|i| Wall { a: plan[i], b: plan[(i + 1) % n], t: vec![tw], h: 3.0 }).collect();
            let ids = build(&mut m, l, &walls)?;
            for &w in &ids {
                m.attach_wall_top(w, r).map_err(|e| e.to_string())?;
            }
            let g = m.roof_geometry(r).map_err(|e| e.to_string())?;
            let mut all = vec![];
            for &w in &ids {
                let b = bodies(&m, "wall", w)?;
                near(&format!("schedule of wall {w} against its body"), wall_volume(&m, w), volume(&b), 5e-3)?;
                all.extend(b);
            }
            // the top is level across the wall, so it is off by the rise over half its thickness
            let slack = tw as f64 / 200.0 * (deg as f64).to_radians().tan() + 0.01;
            for w in &walls {
                for q in w.inside() {
                    let Some(z) = g.underside_at(v2(q.x, q.y), 0.2) else { continue };
                    for (z, want) in [(z - slack, 1), (z + slack, 0)] {
                        let q = v3(q.x, q.y, z);
                        if holding(&all, q) != want && !at_a_face(&all, q) {
                            return Err(format!("{} wall bodies at {q:?}, underside {}", holding(&all, q), if want == 1 { z + slack } else { z - slack }));
                        }
                    }
                }
            }
            Ok(())
        })())?;
    }

    // ---------- stairs and railings ----------

    #[test]
    fn stair_of_any_shape(h in 100i32..600, w in 70i32..200, kind in 0u8..4, left in any::<bool>(), gap in 0i32..40, landing in 80i32..200, t in 8i32..30, stringer in any::<bool>(), turn in 90i32..700) {
        told((|| {
            let shape = match kind {
                0 => StairShape::Straight,
                1 => StairShape::L { left, first: None },
                2 => StairShape::U { left, first: None, gap: gap as f64 / 100.0 },
                _ => StairShape::Spiral { radius: w as f64 / 100.0 + 0.1, core: 0.1, turn: (turn as f64).to_radians() },
            };
            let (mut m, l) = model();
            let top = m.add_level("L1", h as f64 / 100.0).unwrap();
            let s = StairSpec {
                shape,
                width: w as f64 / 100.0,
                landing: landing as f64 / 100.0,
                thickness: t as f64 / 100.0,
                stringer: (stringer && kind < 3).then_some((0.05, 0.3)),
                ..StairSpec::straight(l, top, (0.0, 0.0), 0.0)
            };
            let id = match m.add_stair(&s) {
                Ok(id) => id,
                Err(e) if kind == 3 => return if e.to_string().contains('{') { Err(format!("message for a person: {e}")) } else { Ok(()) },
                Err(e) => return Err(format!("refused: {e}")),
            };
            let q = m.stair_quantities(id).map_err(|e| e.to_string())?;
            let all: Vec<Body> = m.stair_meshes(id).map_err(|e| e.to_string())?.iter().map(|x| Body::from_mesh(x, 0)).collect();
            for (i, b) in all.iter().enumerate() {
                sound(&format!("stair body {i}"), b)?;
            }
            near("schedule against body", q.volume, volume(&all), 1e-3)?;
            near("rise", q.riser * q.risers as f64, h as f64 / 100.0, 1e-9)?;
            no_overlap("stair", &all, 23)
        })())?;
    }

    /// The handrail of a flight is as big as the schedule says and is one line without gaps at its corners.
    #[test]
    fn railing_on_any_path(pts in prop::collection::vec((100i32..400, -120i32..121, -100i32..101), 1..5), close in any::<bool>()) {
        told((|| {
            let mut path = vec![(0.0, 0.0, 1.0)];
            let mut a = 0;
            for p in &pts {
                let q = *path.last().unwrap();
                a += p.1;
                let d = polar(p.0, a);
                path.push((q.0 + d.0, q.1 + d.1, 1.0 + p.2 as f64 / 100.0));
            }
            if close && pts.len() > 2 {
                path.push(path[0]);
            }
            let (mut m, l) = model();
            let s = RailingSpec::new(l, RailingHost::Path(path.clone()));
            let id = m.add_railing(&s).map_err(|e| e.to_string())?;
            let q = m.railing_quantities(id).map_err(|e| e.to_string())?;
            let all: Vec<Body> = m.railing_meshes(id).map_err(|e| e.to_string())?.iter().map(|x: &Mesh| Body::from_mesh(x, 0)).collect();
            for (i, b) in all.iter().enumerate() {
                sound(&format!("railing body {i}"), b)?;
            }
            near("schedule against body", q.post_volume + q.baluster_volume + q.rail_volume + q.bottom_volume, volume(&all), 1e-2)?;
            let posts = m.railing_layout(id).map_err(|e| e.to_string())?.posts;
            for i in 0..posts.len() {
                if posts[..i].iter().any(|p| (*p - posts[i]).len() < 1e-6) {
                    return Err(format!("two posts at {:?}", posts[i]));
                }
            }
            Ok(())
        })())?;
    }

    // ---------- beams, columns, curtain walls ----------

    #[test]
    fn beams_meeting_at_a_column(b in 10i32..40, h in 15i32..60, c in 15i32..60, bx in 10i32..40, hx in 15i32..60, ls in prop::collection::vec(length(), 3), deg in 40i32..141, column in any::<bool>(), three in any::<bool>()) {
        told((|| {
            let (mut m, l) = model();
            let mut ty = |b: i32, h: i32| m.add_member_type(&format!("R{b}x{h}"), &MemberShape::Rect { b: b as f64 / 100.0, h: h as f64 / 100.0 }, "Concrete");
            let one = ty(b, h).map_err(|e| e.to_string())?;
            let two = if (bx, hx) == (b, h) { one } else { ty(bx, hx).map_err(|e| e.to_string())? };
            let col = m.add_member_type("C", &MemberShape::Rect { b: c as f64 / 100.0, h: c as f64 / 100.0 }, "Concrete").map_err(|e| e.to_string())?;
            let mut made = vec![];
            if column {
                let s = ColumnSpec { level: l, top_level: None, member_type: col, structural: true, at: (0.0, 0.0), base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: None };
                made.push(("column", m.add_column(&s).map_err(|e| e.to_string())?));
            }
            let ends = [(one, polar(ls[0], 0)), (two, polar(ls[1], deg)), (one, polar(ls[2], 180))];
            for (member_type, p) in ends.into_iter().take(if three { 3 } else { 2 }) {
                let s = BeamSpec {
                    level: l, member_type, a: (0.0, 0.0, 3.0), b: (p.0, p.1, 3.0), bulge: 0.0, yjust: Just::Center, zjust: Just::Pos,
                    rotation: 0.0, start_ext: 0.0, end_ext: 0.0, join_start: BeamJoin::Auto, join_end: BeamJoin::Auto, top_level: None,
                };
                made.push(("beam", m.add_beam(&s).map_err(|e| e.to_string())?));
            }
            let mut all = vec![];
            for (kind, id) in made {
                let x = Body::from_mesh(&m.member_mesh(kind, id).map_err(|e| e.to_string())?, 0);
                sound(&format!("{kind} {id}"), &x)?;
                let q = if kind == "beam" { m.beam_quantities(id) } else { m.column_quantities(id) }.map_err(|e| e.to_string())?;
                near(&format!("schedule of {kind} {id} against its body"), q.volume, x.volume(), 1e-3)?;
                all.push(x);
            }
            // round the node, where the bodies meet
            for i in 0..4096usize {
                let at = |k: usize| ((k % 16) as f64 + 0.417) / 16.0;
                let q = v3(at(i) - 0.5, at(i / 16) - 0.5, 3.0 - at(i / 256) * 0.6);
                if holding(&all, q) > 1 && !at_a_face(&all, q) {
                    return Err(format!("two members at {q:?}"));
                }
            }
            // the axes themselves are filled: no gap between the members
            for p in ends.iter().take(if three { 3 } else { 2 }) {
                for i in 1..40 {
                    let u = i as f64 / 40.0;
                    let q = v3(p.1 .0 * u * 0.3, p.1 .1 * u * 0.3, 2.95);
                    if holding(&all, q) == 0 && !at_a_face(&all, q) {
                        return Err(format!("gap at {q:?}"));
                    }
                }
            }
            Ok(())
        })())?;
    }

    #[test]
    fn curtain_wall_of_any_grid(l in 100i32..1200, h in 100i32..600, su in 30i32..300, sv in 30i32..300, mw in 2i32..15, md in 3i32..25, bulge in -8i32..9) {
        told(curtain_grid(l, h, su, sv, mw, md, bulge))?;
    }
}

fn curtain_grid(l: i32, h: i32, su: i32, sv: i32, mw: i32, md: i32, bulge: i32) -> Check {
    let (mut m, lv) = model();
    let sec = MullionSection::Rect { w: mw as f64 / 100.0, d: md as f64 / 100.0 };
    let (l, h) = (l as f64 / 100.0, h as f64 / 100.0);
    let s = CurtainSpec {
        level: lv, name: "C".into(), a: (0.0, 0.0), b: (l, 0.0), bulge: bulge as f64 / 10.0, base_offset: 0.0, height: h,
        u: GridLines::Spacing(su as f64 / 100.0), v: GridLines::Spacing(sv as f64 / 100.0), interior: sec, border: sec,
        lines: Default::default(), top: vec![],
    };
    let id = m.add_curtain_wall(&s).map_err(|e| e.to_string())?;
    let q = m.curtain_quantities(id).map_err(|e| e.to_string())?;
    if bulge == 0 {
        near("gross area", q.gross_area, l * h, 1e-6)?;
    }
    if q.panel_area < 0.0 || q.panel_area > q.gross_area {
        return Err(format!("panels {} of {}", q.panel_area, q.gross_area));
    }
    if bulge == 0 {
        return bodies(&m, "curtain_wall", id).map(|_| ());
    }
    // on a curve the flat pieces end on the mullion faces, like the straight ones
    for (_, b) in m.joined_parts("curtain_wall", id).map_err(|e| e.to_string())? {
        sound_but("curved curtain wall", &b, true, SKIN)?;
    }
    Ok(())
}

/// Found by the generated grids: the last inner line lies under the edge mullion by 2 mm, and the
/// pieces that ended at that line turned into the mullion's face.
#[test]
fn a_curve_whose_covered_line_lies_at_the_edge_mullion_face() {
    curtain_grid(856, 100, 70, 30, 12, 19, 5).unwrap();
}

#[test]
fn a_curve_whose_last_mullions_stand_2_mm_apart() {
    curtain_grid(273, 100, 140, 30, 14, 6, -4).unwrap();
}

/// Generated grids with a short last field, where a piece turned into the edge mullion by up to 3 mm.
#[test]
fn a_curve_whose_short_last_field_let_a_piece_into_the_edge_mullion() {
    for (l, su, mw, md, bulge) in [(101, 51, 6, 8, 4), (1022, 100, 9, 13, 8), (427, 259, 5, 6, 6), (691, 165, 14, 17, -6), (145, 31, 5, 14, -4)] {
        curtain_grid(l, 100, su, 30, mw, md, bulge).unwrap_or_else(|e| panic!("{l} {su}: {e}"));
    }
}

#[test]
fn a_curve_whose_last_transom_stood_in_the_edge_mullion() {
    curtain_grid(173, 210, 42, 245, 14, 16, 7).unwrap();
}

/// A beam at 60 degrees to a square column of 40 cm ends on its face: nothing of it in the column, no gap.
#[test]
fn a_slanting_beam_ends_on_the_face_of_the_column() {
    let (mut m, l) = model();
    let [col, beam] = [(0.4, 0.4), (0.2, 0.3)].map(|(b, h)| m.add_member_type(&format!("R{b}"), &MemberShape::Rect { b, h }, "Concrete").unwrap());
    m.add_column(&ColumnSpec { level: l, top_level: None, member_type: col, structural: true, at: (0.0, 0.0), base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: None }).unwrap();
    let (sin, cos) = 60f64.to_radians().sin_cos();
    let far = (4.0 * cos, 4.0 * sin, 3.0);
    for (a, b) in [((0.0, 0.0, 3.0), far), (far, (0.0, 0.0, 3.0))] {
        let id = m.add_beam(&BeamSpec {
            level: l, member_type: beam, a, b, bulge: 0.0, yjust: Just::Center, zjust: Just::Pos, rotation: 0.0, start_ext: 0.0, end_ext: 0.0,
            join_start: BeamJoin::Auto, join_end: BeamJoin::Auto, top_level: None,
        }).unwrap();
        let mesh = m.member_mesh("beam", id).unwrap();
        let low = mesh.positions.iter().map(|p| p.y).fold(f64::MAX, f64::min);
        let on_face = mesh.positions.iter().filter(|p| (p.y - 0.2).abs() < 1e-6).count();
        assert!((low - 0.2).abs() < 1e-6 && on_face >= 4, "lowest {low}, {on_face} points on the face");
        let hand = (4.0 - 0.2 / sin) * 0.2 * 0.3;
        near("volume", Body::from_mesh(&mesh, 0).volume(), hand, 1e-6).unwrap();
        near("schedule", m.beam_quantities(id).unwrap().volume, hand, 1e-6).unwrap();
        m.delete_beam(id).unwrap();
    }
}

/// The roof whose ridge almost vanishes, 6.9 x 5.4 m and 0.2 thick, with a room and a roof window.
#[test]
fn a_room_and_a_window_under_a_roof_whose_ridge_almost_vanishes() {
    let ring = rect(0.0, 0.0, 6.9, 5.4);
    let (mut m, id, whole) = roof(&ring, &[29.0, 23.0, 28.0, 23.0].map(Some), 0, &[20]).unwrap();
    let level: i64 = m.sql().query_row("SELECT min(id) FROM level", [], |r| r.get(0)).unwrap();
    let walls: Vec<Wall> = (0..4).map(|i| Wall { a: ring[i], b: ring[(i + 1) % 4], t: vec![20], h: 6.0 }).collect();
    build(&mut m, level, &walls).unwrap();
    let room = m.add_room(&RoomSpec { level, name: "Attic".into(), number: "1".into(), point: (3.45, 2.7), height: 6.0 }).unwrap();
    let q = m.room_quantities(room).unwrap().unwrap();
    near("floor", q.area, 6.7 * 5.2, 1e-9).unwrap();
    // the four offset planes over the clear plan
    near("room", q.volume, 114.906965, 1e-6).unwrap();
    m.add_skylight(&SkylightSpec { roof: id, center: (3.45, 1.2), width: 0.8, length: 0.7, curb: 0.1 }).unwrap();
    let b = bodies(&m, "roof", id).unwrap();
    near("window", whole - volume(&b), 0.8 * 0.7 * 0.2, 1e-2).unwrap();
}

fn k_id(m: &Model, roof: i64) -> Result<i64, String> {
    m.skylights(roof).map_err(|e| e.to_string())?.first().copied().ok_or_else(|| "the skylight is gone".into())
}

fn rect(x: f64, y: f64, w: f64, d: f64) -> Vec<P> {
    vec![(x, y), (x + w, y), (x + w, y + d), (x, y + d)]
}

fn closed(r: &[P]) -> Sketch {
    let p: Vec<V2> = r.iter().map(|p| v2(p.0, p.1)).collect();
    Sketch { curves: (0..p.len()).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % p.len()] }).collect() }
}

/// Area under any of the boxes (x0, y0, x1, y1).
fn covered(b: &[[f64; 4]]) -> f64 {
    let cuts = |i: usize| {
        let mut v: Vec<f64> = b.iter().flat_map(|r| [r[i], r[i + 2]]).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let (xs, ys) = (cuts(0), cuts(1));
    let mut a = 0.0;
    for x in xs.windows(2) {
        for y in ys.windows(2) {
            let c = ((x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0);
            if b.iter().any(|r| r[0] < c.0 && c.0 < r[2] && r[1] < c.1 && c.1 < r[3]) {
                a += (x[1] - x[0]) * (y[1] - y[0]);
            }
        }
    }
    a
}

/// The right side of the notch runs out first; then the eaves of 10 and 50 degrees face the same way
/// side by side and leave a step a few millimetres high. Only the visible part of it is a face.
#[test]
fn eaves_side_by_side_leave_a_step() {
    let plan = [(0.0, 0.0), (9.8, 0.0), (9.8, 6.0), (6.0, 6.0), (6.0, 3.0), (3.0, 3.0), (3.0, 6.0), (0.0, 6.0)];
    let slopes = [29.0, 21.0, 10.0, 16.0, 50.0, 10.0, 10.0, 10.0].map(Some);
    roof(&plan, &slopes, 0, &[20]).unwrap();
}

/// Plans of a rectangle, an L, a T and a U, counter-clockwise.
fn plan() -> impl Strategy<Value = Vec<P>> {
    (0u8..4, 30i32..80, 30i32..80, 30i32..80, 30i32..80, 30i32..60).prop_map(|(k, a, b, c, d, e)| {
        let p: Vec<(i32, i32)> = match k {
            0 => vec![(0, 0), (a, 0), (a, b), (0, b)],
            1 => vec![(0, 0), (a + c, 0), (a + c, b), (a, b), (a, b + d), (0, b + d)],
            2 => vec![(0, 0), (a + c + e, 0), (a + c + e, b), (a + e, b), (a + e, b + d), (a, b + d), (a, b), (0, b)],
            _ => vec![(0, 0), (a + c + e, 0), (a + c + e, b + d), (a + e, b + d), (a + e, b), (a, b), (a, b + e), (0, b + e)],
        };
        p.into_iter().map(|p| (p.0 as f64 / 10.0, p.1 as f64 / 10.0)).collect()
    })
}

fn area(r: &[P]) -> f64 {
    (0..r.len()).map(|i| r[i].0 * r[(i + 1) % r.len()].1 - r[(i + 1) % r.len()].0 * r[i].1).sum::<f64>() / 2.0
}

/// A roof 3 m up with its checks; returns its body volume.
fn roof(plan: &[P], slopes: &[Option<f64>], over: i32, t: &[i32]) -> Result<(Model, i64, f64), String> {
    let (mut m, l) = model();
    let slab_type = m.add_slab_type("R", &layers(t)).map_err(|e| e.to_string())?;
    let o = over as f64 / 100.0;
    let kind = RoofKind::Footprint { ring: plan.to_vec(), slopes: slopes.to_vec(), mansard: None };
    let id = m.add_roof(&RoofSpec { level: l, slab_type, offset: 3.0, overhang: o, fascia: 0.0, kind }).map_err(|e| format!("refused: {e}"))?;
    let g = m.roof_geometry(id).map_err(|e| e.to_string())?.quantities();
    let around: f64 = (0..plan.len()).map(|i| (plan[(i + 1) % plan.len()].0 - plan[i].0).hypot(plan[(i + 1) % plan.len()].1 - plan[i].1)).sum();
    // one more outer corner than inner ones on each of the four sides
    let hand = area(plan) + around * o + 4.0 * o * o;
    let used: Vec<f64> = slopes.iter().flatten().copied().collect();
    let equal = used.iter().all(|s| *s == used[0]);
    if equal {
        near("plan of the roof", g.plan_area, hand, 1e-6)?;
    } else if g.plan_area > hand + 1e-6 || g.plan_area < area(plan) - 1e-6 {
        // the flattest edge has the overhang typed, steeper ones less, so that the eaves stay level
        return Err(format!("plan of the roof {}, from {} to {hand}", g.plan_area, area(plan)));
    }
    let b = bodies(&m, "roof", id)?;
    let v = volume(&b);
    let q = sum(&m, "SELECT SUM(volume) FROM roof_qty WHERE roof=?1", id);
    if equal {
        let surface = hand / used[0].to_radians().cos();
        near("surface", g.area, surface, 1e-6)?;
        let tt = t.iter().sum::<i32>() as f64 / 100.0;
        near("schedule", q, surface * tt, 5e-3)?;
    }
    near("schedule against body", q, v, 5e-3)?;
    Ok((m, id, v))
}
