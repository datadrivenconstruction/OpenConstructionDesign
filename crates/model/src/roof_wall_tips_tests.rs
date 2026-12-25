// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls under a cross-gable roof on an L plan: the drawn wall bodies stay under the roof, and
//! the model check names a wall that does not.

use crate::{LayerSpec, Model, RoofKind, RoofSpec, WallSpec};
use ddc_geom::cut::cut_walls;
use ddc_geom::layered::{join, layer_footprints, Layer, Opening, Strip};
use ddc_geom::math::{v2, Tol};
use ddc_geom::sketch::{Sketch, SketchCurve};

const T: f64 = 0.4;
const ELEVATION: f64 = 2.5;
/// Gable ends at x = 12 and y = 11.
const PLAN: [(f64, f64); 6] = [(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (6.0, 6.0), (6.0, 11.0), (0.0, 11.0)];

fn house(slope: f64, overhang: f64) -> (Model, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    // above the ground, so a height taken for an elevation shows
    let level = m.add_level("L0", ELEVATION).unwrap();
    let layer = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
    let slab_type = m.add_slab_type("Roof", &[layer("Tiles", 0.1), layer("Rafters", 0.2)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", T)]).unwrap();
    let walls: Vec<i64> = (0..PLAN.len())
        .map(|i| {
            let (a, b) = (PLAN[i], PLAN[(i + 1) % PLAN.len()]);
            m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
        })
        .collect();
    let slopes = (0..PLAN.len()).map(|i| (i != 1 && i != 4).then_some(slope)).collect();
    let kind = RoofKind::Footprint { ring: PLAN.to_vec(), slopes, mansard: None };
    let roof = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang, fascia: 0.0, kind }).unwrap();
    for &w in &walls {
        m.attach_wall_top(w, roof).unwrap();
    }
    (m, roof, walls)
}

#[test]
fn wall_bodies_under_a_cross_gable_roof_do_not_pierce_it() {
    let mut bad = vec![];
    for slope in [22.0, 35.0, 45.0, 52.0] {
        for (overhang, dormer) in [(0.0, false), (0.3, false), (0.8, false), (0.0, true), (0.3, true), (0.8, true)] {
            let (mut m, roof, walls) = house(slope, overhang);
            if dormer {
                // over the eave wall, reaching past it where the roof overhangs
                let y = if overhang > 0.0 { -0.25 } else { 0.02 };
                let p = [v2(3.5, y), v2(4.5, y), v2(4.5, 1.2), v2(3.5, 1.2)];
                let ring = Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() };
                m.add_host_opening(crate::OpeningHost::Roof(roof), &ring, true).unwrap();
            }
            let g = m.roof_geometry(roof).unwrap();
            let strips: Vec<Strip> = (0..PLAN.len())
                .map(|i| {
                    let (a, b) = (PLAN[i], PLAN[(i + 1) % PLAN.len()]);
                    let tops = m.wall_top_profile(walls[i]).unwrap().unwrap();
                    let height = tops.iter().fold(0.0, |h, p| p.1.max(h));
                    Strip { a: v2(a.0, a.1), b: v2(b.0, b.1), layers: vec![Layer::new(T)], offset0: -T / 2.0, base: ELEVATION, height }
                })
                .collect();
            let tol = Tol::default();
            let joined = join(&strips, tol).unwrap();
            let fps: Vec<_> = strips.iter().enumerate().map(|(i, s)| layer_footprints(s, &joined.pieces[i], i, tol).unwrap()).collect();
            let ops: Vec<Vec<Opening>> = strips
                .iter()
                .map(|s| vec![Opening { along: (s.b - s.a).len() / 2.0 - 0.6, width: 1.2, sill: 0.6, height: 1.1 }])
                .collect();
            let cut = cut_walls(&strips, &fps, &ops, &[], &[], tol);
            for (i, s) in strips.iter().enumerate() {
                let tops = m.wall_top_profile(walls[i]).unwrap().unwrap();
                let (mut own, mut over) = (0.0f64, 0.0f64);
                for body in cut.walls[i].iter().flatten() {
                    let mut mesh = body.as_ref().unwrap().mesh.clone();
                    ddc_geom::top::apply(&mut mesh, s.a, s.dir(), s.base, s.height, &tops);
                    for &v in mesh.triangles.iter().flatten() {
                        let p = mesh.positions[v as usize];
                        let at = v2(p.x, p.y);
                        own = own.max(p.z - s.base - ddc_geom::top::height_at(&tops, (at - s.a).dot(s.dir())));
                        if let Some(z) = g.surface_at(at) {
                            over = over.max(p.z - z);
                        }
                    }
                }
                if own > 1e-6 || over > 0.02 {
                    bad.push((slope, overhang, dormer, i, own, over));
                }
            }
        }
    }
    assert!(bad.is_empty(), "(slope, overhang, dormer, wall, above its top, above the roof): {bad:?}");
}

#[test]
fn the_check_names_a_wall_that_rises_above_its_roof() {
    for (slope, overhang) in [(22.0, 0.0), (45.0, 0.5), (52.0, 0.8)] {
        let (mut m, _, walls) = house(slope, overhang);
        // eaves, gables and the walls under the valley rise to the roof and no further
        let clean = m.cut_warnings().unwrap();
        assert!(clean.is_empty(), "{slope} {overhang}: {:?}", clean.iter().map(|w| &w.message).collect::<Vec<_>>());
        let top = m.wall_top_profile(walls[0]).unwrap().unwrap();
        let mut high = top.clone();
        high[0].1 += 1.5;
        m.set_wall_top_profile(walls[0], Some(&high)).unwrap();
        let found = m.cut_warnings().unwrap();
        assert_eq!(found.len(), 1, "{slope} {overhang}");
        assert_eq!((found[0].table, found[0].id), ("wall", walls[0]));
        assert!(found[0].message.contains("above roof"), "{}", found[0].message);
    }
}

/// What an outside agent builds for a dormer: its own small walls under its own roof. Gable,
/// shed and hip, thick and layered walls, ends meeting at oblique corners.
#[test]
fn dormer_walls_under_their_own_roof_do_not_pierce_it() {
    // narrower at the back: no corner is square
    const DORMER: [(f64, f64); 4] = [(0.0, 0.0), (2.4, 0.0), (2.1, 1.8), (0.3, 1.8)];
    let mut bad = vec![];
    for (form, sloped) in [
        ("gable", [false, true, false, true]),
        ("shed", [true, false, false, false]),
        ("hip", [true, true, true, true]),
    ] {
        for (slope, overhang) in [(30.0, 0.0), (30.0, 0.25), (50.0, 0.0), (50.0, 0.25)] {
            for layers in [&[0.38][..], &[0.12, 0.2, 0.06][..]] {
                let thickness: f64 = layers.iter().sum();
                let mut m = Model::open(":memory:").unwrap();
                let level = m.add_level("L0", ELEVATION).unwrap();
                let layer = |t: f64| LayerSpec { material: "M".into(), thickness: t };
                let slab_type = m.add_slab_type("Roof", &[layer(0.16)]).unwrap();
                let wall_type = m.add_wall_type("W", &layers.iter().map(|&t| layer(t)).collect::<Vec<_>>()).unwrap();
                let ends = |i: usize| (DORMER[i], DORMER[(i + 1) % DORMER.len()]);
                let walls: Vec<i64> = (0..DORMER.len())
                    .map(|i| {
                        let (a, b) = ends(i);
                        m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 1.2, wall_type, offset0: None }).unwrap()
                    })
                    .collect();
                let slopes = sloped.iter().map(|&on| on.then_some(slope)).collect();
                let kind = RoofKind::Footprint { ring: DORMER.to_vec(), slopes, mansard: None };
                let roof = m.add_roof(&RoofSpec { level, slab_type, offset: 1.2, overhang, fascia: 0.0, kind }).unwrap();
                for &w in &walls {
                    m.attach_wall_top(w, roof).unwrap();
                }
                let g = m.roof_geometry(roof).unwrap();
                let profiles: Vec<Vec<(f64, f64)>> =
                    walls.iter().map(|&w| m.wall_top_profile(w).unwrap().unwrap_or_else(|| vec![(0.0, 1.2), (3.0, 1.2)])).collect();
                let strips: Vec<Strip> = (0..DORMER.len())
                    .map(|i| {
                        let (a, b) = ends(i);
                        let height = profiles[i].iter().fold(0.0, |h, p| p.1.max(h));
                        let parts = layers.iter().map(|&t| Layer::new(t)).collect();
                        Strip { a: v2(a.0, a.1), b: v2(b.0, b.1), layers: parts, offset0: -thickness / 2.0, base: ELEVATION, height }
                    })
                    .collect();
                let tol = Tol::default();
                let joined = join(&strips, tol).unwrap();
                let fps: Vec<_> = strips.iter().enumerate().map(|(i, s)| layer_footprints(s, &joined.pieces[i], i, tol).unwrap()).collect();
                // a window in the front wall, so its bodies are cut ones
                let ops: Vec<Vec<Opening>> = (0..DORMER.len())
                    .map(|i| if i == 0 { vec![Opening { along: 0.8, width: 0.8, sill: 0.3, height: 0.6 }] } else { vec![] })
                    .collect();
                let cut = cut_walls(&strips, &fps, &ops, &[], &[], tol);
                for (i, s) in strips.iter().enumerate() {
                    let (mut own, mut over) = (0.0f64, 0.0f64);
                    for body in cut.walls[i].iter().flatten() {
                        let mut mesh = body.as_ref().unwrap().mesh.clone();
                        ddc_geom::top::apply(&mut mesh, s.a, s.dir(), s.base, s.height, &profiles[i]);
                        for &v in mesh.triangles.iter().flatten() {
                            let p = mesh.positions[v as usize];
                            let at = v2(p.x, p.y);
                            own = own.max(p.z - s.base - ddc_geom::top::height_at(&profiles[i], (at - s.a).dot(s.dir())));
                            if let Some(z) = g.surface_at(at) {
                                over = over.max(p.z - z);
                            }
                        }
                    }
                    if own > 1e-6 || over > 0.02 {
                        bad.push((form, slope, overhang, layers.len(), i, own, over));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "(form, slope, overhang, layers, wall, above its top, above the roof): {bad:?}");
}

/// The drawn bodies of the walls of a level, cut and trimmed as the display does it.
pub(crate) fn drawn(m: &Model, walls: &[i64], windows: bool) -> Vec<Vec<ddc_geom::mesh::Mesh>> {
    let tol = Tol::default();
    let row = |w: i64| -> ((f64, f64), (f64, f64), f64, f64, i64, Option<f64>) {
        let sql = "SELECT w.ax, w.ay, w.bx, w.by, l.elevation + w.base_offset, w.height, w.wtype, w.offset0 \
                   FROM wall w JOIN level l ON l.id = w.level WHERE w.id=?1";
        m.sql()
            .query_row(sql, [w], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?), r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
            .unwrap()
    };
    let tops: Vec<Option<Vec<(f64, f64)>>> = walls.iter().map(|&w| m.wall_top_profile(w).unwrap()).collect();
    let strips: Vec<Strip> = walls
        .iter()
        .zip(&tops)
        .map(|(&w, top)| {
            let (a, b, base, height, wtype, offset0) = row(w);
            let mut st = m.sql().prepare("SELECT thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos").unwrap();
            let layers: Vec<f64> = st.query_map([wtype], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            let total: f64 = layers.iter().sum();
            Strip {
                a: v2(a.0, a.1),
                b: v2(b.0, b.1),
                layers: layers.into_iter().map(Layer::new).collect(),
                offset0: crate::walls::wall_offset0_or_centred(offset0, total),
                base,
                height: top.iter().flatten().fold(height, |h, p| h.max(p.1)),
            }
        })
        .collect();
    let joined = join(&strips, tol).unwrap();
    let fps: Vec<_> = strips.iter().enumerate().map(|(i, s)| layer_footprints(s, &joined.pieces[i], i, tol).unwrap()).collect();
    let ops: Vec<Vec<Opening>> = strips
        .iter()
        .map(|s| if windows { vec![Opening { along: (s.b - s.a).len() / 2.0 - 0.6, width: 1.2, sill: 0.6, height: 1.1 }] } else { vec![] })
        .collect();
    let cut = cut_walls(&strips, &fps, &ops, &[], &[], tol);
    let shaped = |i: usize| {
        let s = &strips[i];
        cut.walls[i]
            .iter()
            .flatten()
            .map(|body| {
                let mut mesh = body.as_ref().unwrap().mesh.clone();
                if let Some(top) = &tops[i] {
                    ddc_geom::top::apply(&mut mesh, s.a, s.dir(), s.base, s.height, top);
                }
                mesh
            })
            .collect()
    };
    (0..walls.len()).map(shaped).collect()
}

/// The most ordinary houses: walls joined at the corners, drawn before or after the roof, as
/// high as the eave or higher, with and without windows. No drawn wall comes out of the roof.
#[test]
fn joined_walls_of_plain_houses_do_not_come_out_of_the_roof() {
    let mut bad = vec![];
    let square = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    for (form, ring, open) in [("gable", square.clone(), vec![1, 3]), ("hip", square, vec![]), ("cross gable", PLAN.to_vec(), vec![1, 4])] {
        for (height, windows, roof_first) in [
            (3.0, false, false),
            (3.0, false, true),
            (3.0, true, false),
            (9.0, false, false),
            (9.0, false, true),
            (9.0, true, true),
        ] {
            let mut m = Model::open(":memory:").unwrap();
            let level = m.add_level("L0", ELEVATION).unwrap();
            let layer = |t| LayerSpec { material: "M".into(), thickness: t };
            let slab_type = m.add_slab_type("Roof", &[layer(0.2)]).unwrap();
            let wall_type = m.add_wall_type("W", &[layer(0.02), layer(0.24), layer(0.12)]).unwrap();
            let slopes = (0..ring.len()).map(|i| (!open.contains(&i)).then_some(35.0)).collect();
            let kind = RoofKind::Footprint { ring: ring.clone(), slopes, mansard: None };
            let spec = RoofSpec { level, slab_type, offset: 3.0, overhang: 0.6, fascia: 0.0, kind };
            let early = roof_first.then(|| m.add_roof(&spec).unwrap());
            let walls: Vec<i64> = (0..ring.len())
                .map(|i| {
                    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                    m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height, wall_type, offset0: None }).unwrap()
                })
                .collect();
            let roof = early.unwrap_or_else(|| m.add_roof(&spec).unwrap());
            let g = m.roof_geometry(roof).unwrap();
            for (i, bodies) in drawn(&m, &walls, windows).iter().enumerate() {
                let points = bodies.iter().flat_map(|b| b.triangles.iter().flatten().map(|&v| b.positions[v as usize]));
                let over = points.filter_map(|p| g.surface_at(v2(p.x, p.y)).map(|z| p.z - z)).fold(f64::MIN, f64::max);
                if over > 1e-3 {
                    bad.push((form, height, windows, roof_first, i, over));
                }
            }
        }
    }
    assert!(bad.is_empty(), "(form, wall height, windows, roof first, wall, above the roof): {bad:?}");
}

/// A lower wing against a house, both with walls far above their roofs: the wall between them
/// steps with the two roofs.
#[test]
fn walls_between_two_roofs_do_not_come_out_of_the_higher_one() {
    let mut bad = vec![];
    let rings = [vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)], vec![(10.0, 2.0), (16.0, 2.0), (16.0, 6.0), (10.0, 6.0)]];
    for (overhang, windows, roof_first) in [(0.6, false, false), (0.3, false, false), (0.6, true, true), (0.3, true, true)] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", ELEVATION).unwrap();
        let layer = |t| LayerSpec { material: "M".into(), thickness: t };
        let slab_type = m.add_slab_type("Roof", &[layer(0.2)]).unwrap();
        let wall_type = m.add_wall_type("W", &[layer(0.02), layer(0.24), layer(0.12)]).unwrap();
        let draw_roofs = |m: &mut Model| -> Vec<i64> {
            rings
                .iter()
                .zip([3.0, 2.5])
                .map(|(ring, offset)| {
                    let kind = RoofKind::Footprint { ring: ring.clone(), slopes: vec![Some(35.0); 4], mansard: None };
                    m.add_roof(&RoofSpec { level, slab_type, offset, overhang, fascia: 0.0, kind }).unwrap()
                })
                .collect()
        };
        let early = roof_first.then(|| draw_roofs(&mut m));
        let mut walls = vec![];
        for ring in &rings {
            for i in 0..4 {
                let spec = WallSpec { a: ring[i], b: ring[(i + 1) % 4], level, base_offset: 0.0, height: 9.0, wall_type, offset0: None };
                walls.push(m.add_wall(&spec).unwrap());
            }
        }
        let roofs = early.unwrap_or_else(|| draw_roofs(&mut m));
        let shapes: Vec<_> = roofs.iter().map(|&r| m.roof_geometry(r).unwrap()).collect();
        for (i, bodies) in drawn(&m, &walls, windows).iter().enumerate() {
            let points = bodies.iter().flat_map(|b| b.triangles.iter().flatten().map(|&v| b.positions[v as usize]));
            let over = points
                .filter_map(|p| shapes.iter().filter_map(|g| g.surface_at(v2(p.x, p.y))).max_by(f64::total_cmp).map(|z| p.z - z))
                .fold(f64::MIN, f64::max);
            if over > 1e-3 {
                bad.push((overhang, windows, roof_first, i, over));
            }
        }
    }
    assert!(bad.is_empty(), "(overhang, windows, roof first, wall, above the higher roof): {bad:?}");
}
