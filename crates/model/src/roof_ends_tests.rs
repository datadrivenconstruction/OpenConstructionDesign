// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The drawn body of a wall where its axis says nothing about the roof: past the axis ends at
//! corners, on the faces of a thick wall, past the roof and beside it.

use crate::roof_wall_tips_tests::drawn;
use crate::{LayerSpec, Model, RoofKind, RoofSpec, WallSpec};
use ddc_geom::{v2, V2, V3};

type P = (f64, f64);

struct House {
    m: Model,
    level: i64,
    wall_type: i64,
    slab_type: i64,
    slab: f64,
}

fn house(wall: f64, slab: f64) -> House {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let layer = |t| LayerSpec { material: "M".into(), thickness: t };
    let slab_type = m.add_slab_type("Roof", &[layer(slab)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer(wall)]).unwrap();
    House { m, level, wall_type, slab_type, slab }
}

impl House {
    fn wall(&mut self, a: P, b: P, height: f64) -> i64 {
        self.m
            .add_wall(&WallSpec { a, b, level: self.level, base_offset: 0.0, height, wall_type: self.wall_type, offset0: None })
            .unwrap()
    }

    fn ring(&mut self, ring: &[P], height: f64) -> Vec<i64> {
        (0..ring.len()).map(|i| self.wall(ring[i], ring[(i + 1) % ring.len()], height)).collect()
    }

    /// `open`: the edges with a gable.
    fn spec(&self, ring: &[P], open: &[usize], slope: f64, overhang: f64) -> RoofSpec {
        let slopes = (0..ring.len()).map(|i| (!open.contains(&i)).then_some(slope)).collect();
        let kind = RoofKind::Footprint { ring: ring.to_vec(), slopes, mansard: None };
        RoofSpec { level: self.level, slab_type: self.slab_type, offset: 3.0, overhang, fascia: 0.0, kind }
    }

    fn roof(&mut self, ring: &[P], open: &[usize], slope: f64, overhang: f64) -> i64 {
        let spec = self.spec(ring, open, slope, overhang);
        self.m.add_roof(&spec).unwrap()
    }

    fn top(&self, wall: i64) -> Option<Vec<P>> {
        self.m.wall_top_profile(wall).unwrap()
    }

    /// Every stored field of the walls that a roof can change.
    fn rows(&self) -> Vec<String> {
        let sql = "SELECT id || '|' || height || '|' || ifnull(top_profile, '-') || '|' || ifnull(top_core, '-') || '|' || \
                   ifnull(top_roof, '-') || '|' || top_auto FROM wall ORDER BY id";
        let mut st = self.m.sql().prepare(sql).unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    fn axis(&self, wall: i64) -> (V2, V2) {
        self.m
            .sql()
            .query_row("SELECT ax, ay, bx, by FROM wall WHERE id=?1", [wall], |r| Ok((v2(r.get(0)?, r.get(1)?), v2(r.get(2)?, r.get(3)?))))
            .unwrap()
    }

    /// The points of the drawn bodies of `walls`, wall by wall.
    fn points(&self, walls: &[i64]) -> Vec<Vec<V3>> {
        let of = |b: &ddc_geom::mesh::Mesh| b.triangles.iter().flatten().map(|&v| b.positions[v as usize]).collect::<Vec<_>>();
        drawn(&self.m, walls, false).iter().map(|bodies| bodies.iter().flat_map(of).collect()).collect()
    }
}

const SQUARE: [P; 4] = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
const ELL: [P; 6] = [(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (6.0, 6.0), (6.0, 11.0), (0.0, 11.0)];

/// The corner joint carries a wall past its axis end: there too it stays under the underside.
#[test]
fn wall_ends_at_corners_follow_the_underside_past_the_axis() {
    let mut bad = vec![];
    for (form, ring, open) in
        [("gable", &SQUARE[..], &[1, 3][..]), ("hip", &SQUARE[..], &[]), ("shed", &SQUARE[..], &[1, 2, 3]), ("cross gable", &ELL[..], &[1, 4])]
    {
        for (slope, overhang, height) in [(15.0, 0.6, 3.0), (35.0, 0.6, 3.0), (35.0, 0.6, 9.0), (50.0, 0.6, 3.0)] {
            for roof_first in [false, true] {
                let mut h = house(0.4, 0.2);
                let early = roof_first.then(|| h.roof(ring, open, slope, overhang));
                let walls = h.ring(ring, height);
                let roof = early.unwrap_or_else(|| h.roof(ring, open, slope, overhang));
                let g = h.m.roof_geometry(roof).unwrap();
                for (i, points) in h.points(&walls).into_iter().enumerate() {
                    let (a, b) = h.axis(walls[i]);
                    let (len, dir) = ((b - a).len(), (b - a) * (1.0 / (b - a).len()));
                    let mut over = f64::MIN;
                    for p in points {
                        let u = (v2(p.x, p.y) - a).dot(dir);
                        if u < -1e-6 || u > len + 1e-6 {
                            if let Some(z) = g.underside_at(a + dir * u, h.slab) {
                                over = over.max(p.z - z);
                            }
                        }
                    }
                    if over > 1e-3 {
                        bad.push((form, slope, height, roof_first, i, over));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "(form, slope, wall height, roof first, wall, above the underside): {bad:?}");
}

/// Tops written by an older version stay until their own wall or roof is edited; one undo brings
/// them back.
#[test]
fn tops_of_an_older_file_change_only_with_their_own_wall_or_roof() {
    let mut h = house(0.4, 0.2);
    let far: Vec<P> = SQUARE.iter().map(|p| (p.0 + 40.0, p.1)).collect();
    crate::roof_auto::OLDER.set(true);
    let near_walls = h.ring(&SQUARE, 3.0);
    h.ring(&far, 3.0);
    let near = h.roof(&SQUARE, &[1, 3], 35.0, 0.6);
    let other = h.roof(&far, &[1, 3], 35.0, 0.6);
    crate::roof_auto::OLDER.set(false);
    let old = h.rows();
    let (mine, theirs) = (0..4, 4..8);

    // the other roof gets steeper: only its own walls follow
    let spec = h.spec(&far, &[1, 3], 40.0, 0.6);
    h.m.update_roof(other, &spec).unwrap();
    let now = h.rows();
    assert_eq!(now[mine.clone()], old[mine.clone()], "walls of a roof nobody edited");
    assert_ne!(now[theirs.clone()], old[theirs.clone()]);
    h.m.undo().unwrap();
    assert_eq!(h.rows(), old, "one undo");

    // a new roof elsewhere
    let third: Vec<P> = SQUARE.iter().map(|p| (p.0 + 80.0, p.1)).collect();
    h.roof(&third, &[1, 3], 35.0, 0.6);
    assert_eq!(h.rows(), old);
    h.m.undo().unwrap();

    // one wall moved along the ridge: it alone takes the new shape
    h.m.set_wall_axis(near_walls[1], (9.5, 0.0), (9.5, 8.0)).unwrap();
    let now = h.rows();
    assert_eq!((&now[0], &now[2..]), (&old[0], &old[2..]));
    assert!(h.top(near_walls[1]).unwrap()[0].0 < 0.0, "the moved gable wall runs on past its axis end");
    h.m.undo().unwrap();
    assert_eq!(h.rows(), old);

    // its own roof edited without a change of slope
    let spec = h.spec(&SQUARE, &[1, 3], 35.0, 0.7);
    h.m.update_roof(near, &spec).unwrap();
    let now = h.rows();
    assert_ne!(now[mine], old[0..4]);
    assert_eq!(now[theirs.clone()], old[theirs]);
    h.m.undo().unwrap();
    assert_eq!(h.rows(), old);
}
