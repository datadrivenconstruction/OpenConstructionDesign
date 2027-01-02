// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Volume, quantities and section of every roof form against values worked out by hand.
//! Every roof is 0.2 m thick along the slope, without overhang, with its eaves at 3 m.
//! A face of plan area A and slope s has the surface A / cos s and the volume 0.2 A / cos s.

use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::v2;

use crate::{LayerSpec, Model, OpeningHost, RoofKind, RoofSpec, SectionSpec, ViewKind, ViewPrim};

type P = (f64, f64);

const T: f64 = 0.2;

fn tan(deg: f64) -> f64 {
    deg.to_radians().tan()
}

fn cos(deg: f64) -> f64 {
    deg.to_radians().cos()
}

fn near(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() < 1e-6, "{what}: {a}, by hand {b}");
}

struct House {
    m: Model,
    level: i64,
    slab_type: i64,
}

fn house() -> House {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let slab_type = m.add_slab_type("R", &[LayerSpec { material: "M".into(), thickness: T }]).unwrap();
    House { m, level, slab_type }
}

impl House {
    fn add(&mut self, offset: f64, kind: RoofKind) -> i64 {
        let (level, slab_type) = (self.level, self.slab_type);
        self.m.add_roof(&RoofSpec { level, slab_type, offset, overhang: 0.0, fascia: 0.0, kind }).unwrap()
    }

    fn roof(&mut self, ring: &[P], slopes: &[Option<f64>], mansard: Option<(f64, Option<f64>)>) -> i64 {
        self.add(3.0, RoofKind::Footprint { ring: ring.to_vec(), slopes: slopes.to_vec(), mansard })
    }

    /// The volume in the schedule and that of the closed body.
    fn volume(&self, roof: i64, hand: f64) {
        let q: f64 =
            self.m.sql().query_row("SELECT SUM(volume) FROM roof_qty WHERE roof=?1", [roof], |r| r.get(0)).unwrap();
        near(q, hand, "volume in the schedule");
        let body = self.m.roof_mesh(roof).unwrap();
        assert!(body.is_watertight());
        near(body.volume(), hand, "volume of the body");
    }

    /// Area and top of the cut through the roofs along a-b.
    fn section(&self, a: P, b: P, area: f64, top: f64) {
        let s = SectionSpec { kind: ViewKind::Section, name: "A".into(), a, b, depth: 0.5, far_clip: true, steps: vec![] };
        let v = self.m.section_view(&s, &[]).unwrap();
        let (mut cut, mut high) = (0.0, f64::MIN);
        for p in &v.prims {
            if let ViewPrim::SectionCut { table: "roof", rings, holes, .. } = p {
                cut += shoelace(rings) - holes.iter().map(|r| shoelace(r)).sum::<f64>();
                high = rings.iter().fold(high, |z, q| z.max(q.1));
            }
        }
        assert!((cut - area).abs() < 1e-4, "area of the cut: {cut}, by hand {area}");
        assert!((high - top).abs() < 1e-4, "top of the cut: {high}, by hand {top}");
    }
}

fn shoelace(r: &[P]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>().abs() / 2.0
}

const RECT: [P; 4] = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
const S: Option<f64> = Some(30.0);

/// 10 x 6 m, the ridge 3 tan 30 above the eaves over the whole length.
#[test]
fn gable_roof_by_hand() {
    let mut h = house();
    let id = h.roof(&RECT, &[S, None, S, None], None);
    let q = h.m.roof_quantities(id).unwrap().geom;
    near(q.area, 60.0 / cos(30.0), "area");
    near(q.ridge, 10.0, "ridge");
    near(q.volume_under, 90.0 * tan(30.0), "space under it");
    near(q.gable_area, 18.0 * tan(30.0), "two gables 6 m wide");
    h.volume(id, 60.0 / cos(30.0) * T);
    h.section((4.7, 8.0), (4.7, -2.0), 6.0 / cos(30.0) * T, 3.0 + 3.0 * tan(30.0));
}

/// 10 x 6 m: the ridge is 10 - 6 long, the space under it b h (3 l - b) / 6 with h = 3 tan 30.
#[test]
fn hip_roof_by_hand() {
    let mut h = house();
    let id = h.roof(&RECT, &[S; 4], None);
    let q = h.m.roof_quantities(id).unwrap().geom;
    near(q.area, 60.0 / cos(30.0), "area");
    near(q.ridge, 4.0, "ridge");
    near(q.hip, 4.0 * (18.0 + 9.0 * tan(30.0).powi(2)).sqrt(), "hips");
    near(q.volume_under, 72.0 * tan(30.0), "space under it");
    h.volume(id, 60.0 / cos(30.0) * T);
    h.section((4.7, 8.0), (4.7, -2.0), 6.0 / cos(30.0) * T, 3.0 + 3.0 * tan(30.0));
    // through the hip end, 1.5 m from its eave
    h.section((1.5, 8.0), (1.5, -2.0), 6.0 / cos(30.0) * T, 3.0 + 1.5 * tan(30.0));
}

/// 10 x 6 m falling 10 degrees over its width.
#[test]
fn shed_roof_by_hand() {
    let mut h = house();
    let id = h.roof(&RECT, &[Some(10.0), None, None, None], None);
    let q = h.m.roof_quantities(id).unwrap().geom;
    near(q.area, 60.0 / cos(10.0), "area");
    near(q.ridge, 0.0, "ridge");
    near(q.volume_under, 180.0 * tan(10.0), "space under it");
    near(q.gable_area, 96.0 * tan(10.0), "two triangles and the high side");
    h.volume(id, 60.0 / cos(10.0) * T);
    h.section((4.7, 8.0), (4.7, -2.0), 6.0 / cos(10.0) * T, 3.0 + 6.0 * tan(10.0));
}

/// At the distance d from the nearest eave the roof rises by d tan 60 up to 1 m, then by tan of
/// the upper slope. Its plumb depth is 0.2 / cos 60 up to the break d1 and 0.2 / cos upper from
/// d2, where the two undersides meet; between them it changes evenly. 32 - 8 d is the length of
/// the line at the distance d, 32 d - 4 d^2 the plan area outside it.
fn mansard(upper: Option<f64>, under: f64) {
    let mut h = house();
    let id = h.roof(&RECT, &[Some(60.0); 4], Some((1.0, upper)));
    let up = upper.unwrap_or(0.0);
    let (low, high) = (T / cos(60.0), T / cos(up));
    let d1 = 1.0 / tan(60.0);
    let d2 = d1 + (low - high) / (tan(60.0) - tan(up));
    let outside = |d: f64| 32.0 * d - 4.0 * d * d;
    let between = (d2 - d1) / 6.0
        * (low * (32.0 - 8.0 * d1) + 2.0 * (low + high) * (32.0 - 4.0 * (d1 + d2)) + high * (32.0 - 8.0 * d2));
    let q = h.m.roof_quantities(id).unwrap().geom;
    near(q.plan_area, 60.0, "plan");
    near(q.area, outside(d1) / cos(60.0) + (60.0 - outside(d1)) / cos(up), "area");
    assert!((q.volume_under - under).abs() < 1e-5, "space under it: {}, by hand {under}", q.volume_under);
    h.volume(id, low * outside(d1) + between + high * (60.0 - outside(d2)));
    let cut = 2.0 * (low * d1 + (low + high) / 2.0 * (d2 - d1) + high * (3.0 - d2));
    h.section((4.7, 8.0), (4.7, -2.0), cut, 4.0 + (3.0 - d1) * tan(up));
}

#[test]
fn mansard_roof_by_hand() {
    mansard(Some(20.0), 66.652178);
}

#[test]
fn mansard_roof_with_a_flat_top_by_hand() {
    mansard(None, 51.206840);
}

/// Two wings 6 m wide, 12 and 14 m long. Over the corner square the space is 54 tan 30, over the
/// wings (6 * 9 - 9) and (8 * 9 - 9) tan 30: 9 a metre, 9 less at each hip end.
#[test]
fn l_roof_by_hand() {
    let mut h = house();
    let ring = [(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (6.0, 6.0), (6.0, 14.0), (0.0, 14.0)];
    let id = h.roof(&ring, &[S; 6], None);
    let q = h.m.roof_quantities(id).unwrap().geom;
    let fold = (18.0 + 9.0 * tan(30.0).powi(2)).sqrt();
    near(q.area, 120.0 / cos(30.0), "area");
    near(q.ridge, 6.0 + 8.0, "ridges");
    near(q.valley, fold, "valley");
    near(q.hip, 5.0 * fold, "hips");
    near(q.volume_under, 162.0 * tan(30.0), "space under it");
    h.volume(id, 120.0 / cos(30.0) * T);
    h.section((7.7, 8.0), (7.7, -2.0), 6.0 / cos(30.0) * T, 3.0 + 3.0 * tan(30.0));
}

/// A bar 14 x 6 m, 108 tan 30 under it, with a wing 6 m wide and long: 45 tan 30 outside the bar
/// and 9 tan 30 more where it runs into the bar.
#[test]
fn t_roof_by_hand() {
    let mut h = house();
    let ring =
        [(0.0, 0.0), (14.0, 0.0), (14.0, 6.0), (10.0, 6.0), (10.0, 12.0), (4.0, 12.0), (4.0, 6.0), (0.0, 6.0)];
    let id = h.roof(&ring, &[S; 8], None);
    let q = h.m.roof_quantities(id).unwrap().geom;
    let fold = (18.0 + 9.0 * tan(30.0).powi(2)).sqrt();
    near(q.area, 120.0 / cos(30.0), "area");
    near(q.ridge, 8.0 + 6.0, "ridges");
    near(q.valley, 2.0 * fold, "valleys");
    near(q.hip, 6.0 * fold, "hips");
    near(q.volume_under, 162.0 * tan(30.0), "space under it");
    h.volume(id, 120.0 / cos(30.0) * T);
    h.section((10.5, 8.0), (10.5, -2.0), 6.0 / cos(30.0) * T, 3.0 + 3.0 * tan(30.0));
}

/// Wings 6 m wide round a yard of 6 x 6 m, drawn as two halves that meet gable to gable. Under
/// each half: two corners 54, 6 m of the long wing and twice 3 m of the short ones 9 a metre.
#[test]
fn roof_round_a_courtyard_by_hand() {
    let mut h = house();
    let half = [(0.0, 0.0), (18.0, 0.0), (18.0, 9.0), (12.0, 9.0), (12.0, 6.0), (6.0, 6.0), (6.0, 9.0), (0.0, 9.0)];
    let other = half.map(|p| (18.0 - p.0, 18.0 - p.1));
    for ring in [half, other] {
        let id = h.roof(&ring, &[S, S, None, S, S, S, None, S], None);
        let g = h.m.roof_geometry(id).unwrap();
        assert!(g.surface_at(v2(9.0, 8.0)).is_none() && g.surface_at(v2(9.0, 10.0)).is_none(), "open over the yard");
        let q = g.quantities();
        near(q.area, 144.0 / cos(30.0), "area");
        near(q.ridge, 12.0 + 2.0 * 6.0, "ridges");
        near(q.gable_area, 18.0 * tan(30.0), "two open ends");
        near(q.volume_under, 216.0 * tan(30.0), "space under it");
        h.volume(id, 144.0 / cos(30.0) * T);
    }
    // across the yard: two wings
    h.section((20.0, 8.0), (-2.0, 8.0), 12.0 / cos(30.0) * T, 3.0 + 3.0 * tan(30.0));
}

/// A gable roof with an opening of 2 x 1.5 m in plan, and the small gable roof of the dormer 1 m
/// above its eaves: 2 m wide, from y = 0.5 back to the main roof, which it meets at
/// y = 1 / tan 30 + u at the distance u from its own eave. Plan: 2 (1 / tan 30 + 0.5 - 0.5).
#[test]
fn gable_roof_with_a_dormer_by_hand() {
    let mut h = house();
    let main = h.roof(&RECT, &[S, None, S, None], None);
    let p = [v2(4.0, 0.5), v2(6.0, 0.5), v2(6.0, 2.0), v2(4.0, 2.0)];
    let hole = Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() };
    h.m.add_host_opening(OpeningHost::Roof(main), &hole, true).unwrap();
    near(h.m.roof_quantities(main).unwrap().geom.area, 57.0 / cos(30.0), "main roof");
    h.volume(main, 57.0 / cos(30.0) * T);
    h.section((4.7, 8.0), (4.7, -2.0), 4.5 / cos(30.0) * T, 3.0 + 3.0 * tan(30.0));
    let (a, b) = ((4.0, 0.5), (6.0, 0.5));
    let profile = vec![(0.0, 0.0), (1.0, tan(30.0)), (2.0, 0.0)];
    let dormer = h.add(4.0, RoofKind::Extrusion { a, b, profile, depth: 0.5 });
    h.m.join_roof(dormer, main).unwrap();
    let plan = 2.0 / tan(30.0);
    let q = h.m.roof_quantities(dormer).unwrap().geom;
    near(q.plan_area, plan, "plan of the dormer");
    near(q.area, plan / cos(30.0), "dormer roof");
    h.volume(dormer, plan / cos(30.0) * T);
}
