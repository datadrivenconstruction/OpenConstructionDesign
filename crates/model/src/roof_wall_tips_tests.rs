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
