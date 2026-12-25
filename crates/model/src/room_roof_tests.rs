// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The volume of a room under a roof ends at the roof's underside; its area and the rooms without
//! a roof stay as they were.

use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::v2;

use crate::{LayerSpec, Model, OpeningHost, RoofKind, RoofSpec, RoomSpec, WallSpec};

/// Roof build-up, m.
const T: f64 = 0.2;
/// Clear size of the house: axes 10 × 8, walls 0.2.
const AREA: f64 = 9.8 * 7.8;

struct House {
    m: Model,
    level: i64,
    stype: i64,
    room: i64,
}

fn house(h: f64) -> House {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 1.5).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let stype = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2)]).unwrap();
    let p = rect(10.0, 8.0);
    for i in 0..4 {
        m.add_wall(&WallSpec { a: p[i], b: p[(i + 1) % 4], level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    }
    let room = m.add_room(&RoomSpec { level, name: "Attic".into(), number: "1".into(), point: (5.0, 4.0), height: h }).unwrap();
    House { m, level, stype, room }
}

fn rect(w: f64, d: f64) -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)]
}

fn slopes(ring: Vec<(f64, f64)>, slopes: [Option<f64>; 4]) -> RoofKind {
    RoofKind::Footprint { ring, slopes: slopes.to_vec(), mansard: None }
}

fn gable(deg: f64) -> RoofKind {
    slopes(rect(10.0, 8.0), [Some(deg), None, Some(deg), None])
}

impl House {
    fn spec(&self, kind: RoofKind) -> RoofSpec {
        RoofSpec { level: self.level, slab_type: self.stype, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }
    }

    fn roof(&mut self, kind: RoofKind) -> i64 {
        let s = self.spec(kind);
        self.m.add_roof(&s).unwrap()
    }

    fn volume(&self) -> f64 {
        let q = self.m.room_quantities(self.room).unwrap().unwrap();
        assert!((q.area - AREA).abs() < 1e-9, "the area stays the floor area: {}", q.area);
        q.volume
    }

    /// The volume by a fine grid of heights, each from the undersides of `roofs`.
    fn sampled(&self, roofs: &[i64], h: f64) -> f64 {
        let g: Vec<_> = roofs.iter().map(|&r| self.m.roof_geometry(r).unwrap()).collect();
        let n = 500;
        let mut sum = 0.0;
        for i in 0..n {
            for j in 0..n {
                let p = v2(0.1 + 9.8 * (i as f64 + 0.5) / n as f64, 0.1 + 7.8 * (j as f64 + 0.5) / n as f64);
                sum += g.iter().filter_map(|g| g.underside_at(p, T)).map(|z| (z - 1.5).max(0.0)).fold(h, f64::min);
            }
        }
        sum * AREA / (n * n) as f64
    }
}

fn near(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a} vs {b}");
}

/// Underside of the gable over the wall axis and its rise per metre.
fn eave(deg: f64) -> (f64, f64) {
    let a = deg.to_radians();
    (3.0 - T / a.cos(), a.tan())
}

#[test]
fn a_tall_room_under_a_gable_ends_at_the_roof() {
    let mut f = house(6.0);
    assert_eq!(f.volume(), prism_of_6(), "no roof yet: the prism");
    f.roof(gable(35.0));
    let (z, k) = eave(35.0);
    near(f.volume(), AREA * (z + k * 2.05), 1e-6, "mean of the height from 0.1 to 4 m behind the axis");
}

/// The prism as it was computed before: the area measured times the height.
fn prism_of_6() -> f64 {
    let f = house(6.0);
    let q = f.m.room_quantities(f.room).unwrap().unwrap();
    q.area * 6.0
}

#[test]
fn a_room_with_a_flat_ceiling_loses_only_the_low_strips() {
    let mut f = house(3.0);
    f.roof(gable(35.0));
    let (z, k) = eave(35.0);
    // the slope is below 3 m from 0.1 to `y` behind the axis, at both eaves
    let y = (3.0 - z) / k;
    let strip = 0.5 * k * (y - 0.1).powi(2);
    near(f.volume(), AREA * 3.0 - 2.0 * 9.8 * strip, 1e-6, "two wedges are missing");
}

#[test]
fn hip_shed_and_mansard_roofs() {
    let shed = slopes(rect(10.0, 8.0), [Some(15.0), None, None, None]);
    let mut f = house(6.0);
    f.roof(shed);
    let (z, k) = eave(15.0);
    near(f.volume(), AREA * (z + k * 4.0), 1e-6, "shed");
    for (name, kind) in [
        ("hip", slopes(rect(10.0, 8.0), [Some(35.0); 4])),
        ("unequal gable", slopes(rect(10.0, 8.0), [Some(45.0), None, Some(25.0), None])),
        ("mansard", RoofKind::Footprint { ring: rect(10.0, 8.0), slopes: vec![Some(70.0); 4], mansard: Some((1.5, Some(25.0))) }),
    ] {
        let mut f = house(6.0);
        let r = f.roof(kind);
        let want = f.sampled(&[r], 6.0);
        near(f.volume(), want, 2e-3 * want, name);
        assert!(f.volume() < AREA * 6.0 - 10.0, "{name} takes a part");
    }
}

#[test]
fn an_opening_in_the_roof_keeps_the_height_and_a_second_roof_covers_it() {
    let mut f = house(6.0);
    let r = f.roof(gable(35.0));
    let whole = f.volume();
    let p = [v2(4.0, 1.0), v2(6.0, 1.0), v2(6.0, 3.0), v2(4.0, 3.0)];
    let sk = Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() };
    f.m.add_host_opening(OpeningHost::Roof(r), &sk, true).unwrap();
    let open = f.volume();
    let (z, k) = eave(35.0);
    near(open - whole, 4.0 * (6.0 - z - 2.0 * k), 1e-6, "no roof in the opening: the room keeps its height");
    // the dormer's own roof, flat enough to cover the opening only
    let ring = vec![(4.0, 1.0), (6.0, 1.0), (6.0, 3.0), (4.0, 3.0)];
    let mut s = f.spec(slopes(ring, [Some(10.0), None, None, None]));
    (s.offset, s.overhang) = (4.6, 0.0);
    let d = f.m.add_roof(&s).unwrap();
    let want = f.sampled(&[r, d], 6.0);
    near(f.volume(), want, 2e-3 * want, "under the dormer roof");
    assert!(f.volume() < open - 1.0);
}

#[test]
fn a_roof_over_a_part_of_the_room_and_one_below_it() {
    let mut f = house(4.0);
    let ring = vec![(0.0, 0.0), (5.0, 0.0), (5.0, 8.0), (0.0, 8.0)];
    let mut s = f.spec(slopes(ring, [Some(10.0), None, None, None]));
    (s.offset, s.overhang) = (2.0, 0.0);
    let r = f.m.add_roof(&s).unwrap();
    let want = f.sampled(&[r], 4.0);
    near(f.volume(), want, 2e-3 * want, "half under a roof");
    f.m.delete_roof(r).unwrap();
    let plain = f.volume();
    // a roof of the storey below: the room stands on it
    s.offset = -4.0;
    f.m.add_roof(&s).unwrap();
    assert_eq!(f.volume(), plain);
}

#[test]
fn the_volume_follows_the_roof_and_its_undo() {
    let mut f = house(6.0);
    let plain = f.volume();
    let r = f.roof(gable(35.0));
    let v35 = f.volume();
    f.m.update_roof(r, &f.spec(gable(20.0))).unwrap();
    let (z, k) = eave(20.0);
    near(f.volume(), AREA * (z + k * 2.05), 1e-6, "flatter roof");
    f.m.undo().unwrap();
    assert_eq!(f.volume(), v35, "undo of the slope");
    f.m.delete_roof(r).unwrap();
    assert_eq!(f.volume(), plain, "without the roof");
    f.m.undo().unwrap();
    // an edit of the room alone recomputes its level with the same roofs
    let mut s = RoomSpec { level: f.level, name: "Attic".into(), number: "2".into(), point: (5.0, 4.0), height: 6.0 };
    f.m.update_room(f.room, &s).unwrap();
    assert_eq!(f.volume(), v35);
    s.height = 9.0;
    f.m.update_room(f.room, &s).unwrap();
    near(f.volume(), v35, 1e-6, "the ridge is lower than both heights");
}

#[test]
fn a_room_under_a_dome() {
    use crate::{FreeformSpec, ShellKind, ShellLayer, ShellSide};
    use ddc_geom::nurbs::{dome, Trim};
    let (r, rise) = (7.0f64, 3.0f64);
    let mut f = house(6.0);
    let spec = FreeformSpec {
        level: f.level,
        name: "Dome".into(),
        material: String::new(),
        surface: dome(ddc_geom::v3(5.0, 4.0, 2.0), r, rise).unwrap(),
        thickness: 0.0,
        side: ShellSide::Normal,
        trim: Trim::default(),
        origin: "points".into(),
    };
    let host = f.m.add_freeform(&spec).unwrap();
    let layers = vec![ShellLayer { name: "Cover".into(), material: "Cover".into(), thickness: T }];
    let s = f.m.shell_on_host(host, ShellKind::Roof, layers, ShellSide::Normal, vec![], "Dome roof").unwrap();
    f.m.add_shell_elem(&s).unwrap();
    // the cover lies on the surface: the room ends at the surface itself
    let rho = (r * r + rise * rise) / (2.0 * rise);
    let n = 400;
    let mut want = 0.0;
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (-4.9 + 9.8 * (i as f64 + 0.5) / n as f64, -3.9 + 7.8 * (j as f64 + 0.5) / n as f64);
            want += 2.0 + rise - rho + (rho * rho - x * x - y * y).sqrt();
        }
    }
    want *= AREA / (n * n) as f64;
    near(f.volume(), want, 4e-3 * want, "dome");
}
