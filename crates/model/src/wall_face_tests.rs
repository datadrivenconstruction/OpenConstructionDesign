// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The side face of a wall is the one it is built with: under its trimmed top, above its raised bottom.

use crate::{LayerSpec, Model, OpeningSpec, WallSpec};

/// A wall 6 m long drawn `h` high with a door 0.9 x 2.1 and a window 1.2 x 1.5 at 0.9.
fn wall(h: f64) -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2), layer("Insulation", 0.1)]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: h, wall_type, offset0: None })
        .unwrap();
    m.add_opening(w, &opening("door", 1.0, 0.9, 0.0, 2.1)).unwrap();
    let win = m.add_opening(w, &opening("window", 4.0, 1.2, 0.9, 1.5)).unwrap();
    (m, w, win)
}

fn opening(kind: &str, along: f64, width: f64, sill: f64, height: f64) -> OpeningSpec {
    OpeningSpec { along, width, sill, height, kind: kind.into() }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

const GABLE: [(f64, f64); 3] = [(0.0, 3.0), (3.0, 4.0), (6.0, 3.0)];

#[test]
fn a_drawn_height_above_a_trimmed_top_is_not_wall() {
    let (mut m, w, win) = wall(9.0);
    let f = m.wall_face_areas().unwrap()[&w];
    assert!(near(f.gross, 54.0) && near(f.net, 54.0 - 3.69), "untrimmed: {f:?}");
    m.set_wall_top_profile(w, Some(&GABLE)).unwrap();
    let f = m.wall_face_areas().unwrap()[&w];
    assert!(near(f.gross, 21.0) && near(f.net, 21.0 - 3.69), "{f:?}");
    let t = m.model_totals().unwrap();
    assert!(near(t.wall_face_area, 21.0 - 3.69), "{}", t.wall_face_area);
    // the window now stands across the slope: 1.28 m2 of its 1.8 are inside the wall
    m.update_opening(win, &opening("window", 4.0, 1.2, 2.4, 1.5)).unwrap();
    let f = m.wall_face_areas().unwrap()[&w];
    assert!(near(f.net, 21.0 - 1.89 - 1.28), "{f:?}");
    // the profile may start before the wall and end after it
    m.set_wall_top_profile(w, Some(&[(-2.0, 1.0), (10.0, 7.0)])).unwrap();
    let f = m.wall_face_areas().unwrap()[&w];
    assert!(near(f.gross, 21.0), "2 m at the start, 5 m at the end: {f:?}");
}

#[test]
fn a_raised_bottom_is_not_wall() {
    let (mut m, w, _) = wall(3.0);
    let p = ddc_geom::sketch::ElevationProfile {
        outer: vec![(0.0, 0.5), (0.5, 0.0), (6.0, 0.0), (6.0, 3.0), (0.0, 3.0)],
        holes: vec![],
    };
    m.set_wall_profile(w, Some(&p)).unwrap();
    let f = m.wall_face_areas().unwrap()[&w];
    assert!(near(f.gross, 18.0 - 0.125) && near(f.net, 18.0 - 0.125 - 3.69), "{f:?}");
}

#[test]
fn an_arc_wall_is_measured_along_its_arc() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let s = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let w = m.add_arc_wall(&s, 0.3).unwrap();
    let l = ddc_geom::arc::axis_length(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.3);
    assert!(near(m.wall_face_areas().unwrap()[&w].gross, 3.0 * l));
    m.set_wall_top_profile(w, Some(&[(0.0, 1.0), (l / 2.0, 2.5), (l, 1.0)])).unwrap();
    assert!(near(m.wall_face_areas().unwrap()[&w].gross, 1.75 * l));
}

#[test]
fn the_face_names_its_real_top_and_volume() {
    let (mut m, w, _) = wall(9.0);
    let f = m.wall_face(w).unwrap().unwrap();
    assert!(near(f.top, 9.0) && near(f.mean_height, 9.0) && near(f.gross_volume, 54.0 * 0.3), "{f:?}");
    m.set_wall_top_profile(w, Some(&GABLE)).unwrap();
    let f = m.wall_face(w).unwrap().unwrap();
    assert!(near(f.top, 4.0) && near(f.mean_height, 3.5) && near(f.gross_volume, 21.0 * 0.3), "{f:?}");
    assert_eq!(f, m.wall_face_areas().unwrap()[&w]);
    assert_eq!(m.built_extent().unwrap(), Some((0.0, 4.0)));
    assert_eq!(m.wall_face(w + 1).unwrap(), None);
    // the core runs 0.2 m above the finishes, up to the bearing layer of the roof
    let sql = "UPDATE wall SET top_profile='0 3;6 3', top_core='0 3.2;6 3.2' WHERE id=?1";
    m.sql().execute(sql, [w]).unwrap();
    let f = m.wall_face(w).unwrap().unwrap();
    let wtype: i64 = m.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
    let core = m.wall_core_layers(wtype).unwrap();
    assert_eq!(core, [true, false]);
    assert!(near(f.net, 18.0 - 3.69) && near(f.core_net, 19.2 - 3.69), "{f:?}");
    assert!(near(f.gross_volume, 19.2 * 0.2 + 18.0 * 0.1), "{f:?}");
}
