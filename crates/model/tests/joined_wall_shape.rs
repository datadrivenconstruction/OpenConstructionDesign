// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A wall joined with another element keeps its own shape: the core under the roof structure, the
//! finish under the lining, the bottom on its slab. Its body and its volumes say the same.

use ddc_geom::slope::Plane;
use ddc_geom::sketch::ElevationProfile;
use ddc_model::{BeamSpec, LayerSpec, MemberShape, Model, RoofKind, RoofSpec, SlabSpec, WallSide, WallSpec};

/// Section of the beam across the wall, m2.
const BEAM: f64 = 0.2 * 0.4;

fn layer(name: &str, thickness: f64) -> LayerSpec {
    LayerSpec { material: name.into(), thickness }
}

/// A brick wall with plaster on it, 6 m long and 3 m high.
fn wall(m: &mut Model, level: i64) -> i64 {
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.24), layer("Plaster", 0.02)]).unwrap();
    m.add_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
}

/// A beam that crosses the wall square at `along`, its middle at `z`; joined to the wall.
fn beam(m: &mut Model, level: i64, wall: i64, along: f64, z: f64) {
    let member_type = m.add_member_type("B", &MemberShape::Rect { b: 0.2, h: 0.4 }, "concrete").unwrap();
    let s = BeamSpec { level, member_type, a: (along, -1.0, z), b: (along, 1.0, z), ..Default::default() };
    let b = m.add_beam(&s).unwrap();
    m.join_geometry(("beam", b), ("wall", wall)).unwrap();
}

fn stored(m: &Model, wall: i64) -> Vec<f64> {
    let mut st = m.sql().prepare("SELECT volume FROM wall_qty WHERE wall=?1 ORDER BY pos").unwrap();
    let rows = st.query_map([wall], |r| r.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

/// Volume, lowest and highest point of every layer of the joined body.
fn body(m: &Model, wall: i64) -> Vec<(f64, f64, f64)> {
    let parts = m.joined_parts("wall", wall).unwrap();
    parts
        .iter()
        .map(|(_, b)| {
            let mesh = b.to_mesh();
            let z = || mesh.positions.iter().map(|p| p.z);
            (b.volume(), z().fold(f64::MAX, f64::min), z().fold(f64::MIN, f64::max))
        })
        .collect()
}

/// Every layer lost the beam and nothing else, in the quantities and in the body.
fn check(m: &Model, wall: i64, whole: &[f64], name: &str) {
    let (left, solid) = (stored(m, wall), body(m, wall));
    assert_eq!((left.len(), solid.len()), (2, 2), "{name}");
    for (k, t) in [0.24, 0.02].into_iter().enumerate() {
        let want = whole[k] - BEAM * t;
        assert!((solid[k].0 - want).abs() < 1e-6, "{name}, layer {k}: body {}, not {want}", solid[k].0);
        assert!((left[k] - want).abs() < 1e-6, "{name}, layer {k}: stored {}, not {want}", left[k]);
    }
}

#[test]
fn the_core_of_a_joined_wall_ends_under_the_roof_structure() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let w = wall(&mut m, level);
    let slab_type = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15), layer("Gypsum board", 0.02)]).unwrap();
    let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![None, Some(35.0), None, Some(35.0)], mansard: None };
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let high = |t: Option<Vec<(f64, f64)>>| t.expect("a trimmed top").iter().map(|p| p.1).fold(f64::MIN, f64::max);
    let (core, finish) = (high(m.wall_top_core(w).unwrap()), high(m.wall_top_profile(w).unwrap()));
    assert!(core > finish + 0.01, "{core} {finish}");
    let whole = stored(&m, w);
    beam(&mut m, level, w, 3.0, 1.5);
    check(&m, w, &whole, "lined roof");
    let solid = body(&m, w);
    assert!((solid[0].2 - core).abs() < 1e-3 && (solid[1].2 - finish).abs() < 1e-3, "{solid:?}, core {core}, finish {finish}");
}

#[test]
fn another_core_layer_changes_the_volume_of_a_joined_wall() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let w = wall(&mut m, level);
    let slab_type = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15), layer("Gypsum board", 0.02)]).unwrap();
    let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![None, Some(35.0), None, Some(35.0)], mansard: None };
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let ridge = m.wall_top_profile(w).unwrap().unwrap().iter().map(|p| p.1).fold(f64::MIN, f64::max);
    // the beam reaches out of the wall: what it takes depends on the top of each layer
    beam(&mut m, level, w, 3.0, ridge);
    let same = |m: &Model, name: &str| {
        for (k, (v, s)) in stored(m, w).into_iter().zip(body(m, w)).enumerate() {
            assert!((v - s.0).abs() < 1e-6, "{name}, layer {k}: stored {v}, body {}", s.0);
        }
    };
    same(&m, "brick core");
    let was = stored(&m, w);
    let wall_type = m.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
    m.set_wall_layer_flags(wall_type, 1, true, None).unwrap();
    m.set_wall_layer_flags(wall_type, 0, false, None).unwrap();
    assert!((stored(&m, w)[0] - was[0]).abs() > 1e-4, "the brick is no core now");
    same(&m, "plaster core");
}

#[test]
fn a_joined_wall_keeps_the_bottom_of_its_profile() {
    for (name, low) in [("raised", 0.5), ("lowered", -0.5)] {
        for top in [3.0, 4.0] {
            let mut m = Model::open(":memory:").unwrap();
            let level = m.add_level("L1", 0.0).unwrap();
            let w = wall(&mut m, level);
            let outer = vec![(0.0, low), (2.0, low), (4.0, 0.0), (6.0, 0.0), (6.0, 3.0), (3.0, top), (0.0, 3.0)];
            m.set_wall_profile(w, Some(&ElevationProfile { outer, holes: vec![] })).unwrap();
            // 6 x 3 m, the bottom over 2 m and half of the next 2 m, the gable
            let face = 18.0 - low * 3.0 + 3.0 * (top - 3.0);
            let whole = [face * 0.24, face * 0.02];
            for (k, v) in stored(&m, w).into_iter().enumerate() {
                assert!((v - whole[k]).abs() < 1e-6, "{name} {top}, layer {k} before the join: {v}");
            }
            beam(&mut m, level, w, 3.0, 1.5);
            check(&m, w, &whole, &format!("{name} {top}"));
            for s in body(&m, w) {
                assert!((s.1 - low.min(0.0)).abs() < 1e-6 && (s.2 - top).abs() < 1e-6, "{name} {top}: {s:?}");
            }
        }
    }
}

#[test]
fn a_joined_wall_follows_the_slab_it_stands_on() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let w = wall(&mut m, level);
    let slab_type = m.add_slab_type("S", &[layer("Concrete", 0.2)]).unwrap();
    let outer = vec![(-1.0, -2.0), (7.0, -2.0), (7.0, 2.0), (-1.0, 2.0)];
    let slab = m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    m.attach_wall_to_slab(w, WallSide::Base, slab).unwrap();
    beam(&mut m, level, w, 3.0, 1.5);
    check(&m, w, &[18.0 * 0.24, 18.0 * 0.02], "flat slab");
    // the slab rises by 0.1 m on every metre from the start of the wall: nothing in the wall's row changes
    m.set_slab_slope(slab, Some(Plane { p0: ddc_geom::v2(0.0, 0.0), gx: 0.1, gy: 0.0 })).unwrap();
    let face = 18.0 - 0.6 * 6.0 / 2.0;
    check(&m, w, &[face * 0.24, face * 0.02], "sloped slab");
}
