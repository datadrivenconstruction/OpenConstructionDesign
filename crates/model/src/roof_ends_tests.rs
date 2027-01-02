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

/// Across a steep slope the low face of a wall thicker than the roof stays under the roof.
#[test]
fn the_low_face_of_a_wall_thicker_than_the_roof_stays_in_it() {
    let mut bad = vec![];
    for (wall, slab, slope) in [(0.5, 0.1, 35.0), (0.5, 0.06, 20.0), (0.6, 0.2, 55.0), (0.3, 0.2, 35.0)] {
        for (form, open) in [("gable", &[1, 3][..]), ("hip", &[])] {
            let mut h = house(wall, slab);
            let mut walls = h.ring(&SQUARE, 3.0);
            // under the ridge the roof falls on both sides
            walls.push(h.wall((3.0, 4.0), (7.0, 4.0), 9.0));
            let roof = h.roof(&SQUARE, open, slope, 0.8);
            let g = h.m.roof_geometry(roof).unwrap();
            for (i, points) in h.points(&walls).into_iter().enumerate() {
                let over = points.iter().filter_map(|p| g.surface_at(v2(p.x, p.y)).map(|z| p.z - z)).fold(f64::MIN, f64::max);
                if over > 1e-3 {
                    bad.push((form, wall, slab, slope, i, over));
                }
            }
        }
    }
    assert!(bad.is_empty(), "(form, wall, slab, slope, wall number, above the roof): {bad:?}");
}

/// The corner joint carries an arc wall past its axis end: its top follows the slope down there.
#[test]
fn an_arc_wall_follows_the_slope_past_its_corners() {
    for bulge in [0.2, -0.2] {
        for roof_first in [false, true] {
            let mut h = house(0.4, 0.2);
            let early = roof_first.then(|| h.roof(&SQUARE, &[1, 3], 35.0, 2.5));
            let spec = WallSpec { a: SQUARE[1], b: SQUARE[2], level: h.level, base_offset: 0.0, height: 9.0, wall_type: h.wall_type, offset0: None };
            let w = h.m.add_arc_wall(&spec, bulge).unwrap();
            for (a, b) in [(0, 1), (2, 3), (3, 0)] {
                h.wall(SQUARE[a], SQUARE[b], 9.0);
            }
            let roof = early.unwrap_or_else(|| h.roof(&SQUARE, &[1, 3], 35.0, 2.5));
            let (top, g) = (h.top(w).unwrap(), h.m.roof_geometry(roof).unwrap());
            let ax = ddc_geom::arc::ArcAxis::new(v2(10.0, 0.0), v2(10.0, 8.0), bulge, ddc_geom::Tol::default()).unwrap();
            for (end, out) in [(0.0, -0.2), (ax.length(), 0.2)] {
                let p = ax.point_at(end) + ax.tangent_at(end) * out;
                let (at, past) = (ddc_geom::top::height_at(&top, end), ddc_geom::top::height_at(&top, end + out));
                let under = g.underside_at(p, h.slab).unwrap();
                assert!(past < at - 0.05 && past <= under + 1e-3, "bulge {bulge}, roof first {roof_first}, end {end}: {past} m past it, {at} m at it, the roof is at {under} m");
            }
        }
    }
}

/// An arc wall that no other wall meets: its top never gets higher than it was.
#[test]
fn an_arc_wall_is_not_drawn_higher_than_before() {
    let mut old: Vec<Vec<P>> = vec![];
    for older in [true, false] {
        for (k, (bulge, open)) in [(0.2, &[1, 3][..]), (-0.2, &[1, 3]), (0.2, &[])].into_iter().enumerate() {
            crate::roof_auto::OLDER.set(older);
            let mut h = house(0.4, 0.2);
            let spec = WallSpec { a: SQUARE[1], b: SQUARE[2], level: h.level, base_offset: 0.0, height: 9.0, wall_type: h.wall_type, offset0: None };
            let w = h.m.add_arc_wall(&spec, bulge).unwrap();
            h.roof(&SQUARE, open, 35.0, 2.5);
            crate::roof_auto::OLDER.set(false);
            let top = h.top(w).expect("under the roof");
            if older {
                old.push(top);
                continue;
            }
            let end = top.last().unwrap().0;
            for i in 0..=40 {
                let u = end * i as f64 / 40.0;
                let (now, was) = (ddc_geom::top::height_at(&top, u), ddc_geom::top::height_at(&old[k], u));
                assert!(now <= was + 1e-6, "case {k}, u {u}: {now} m, was {was} m");
            }
        }
    }
}

/// A stretch past the roof comes down to the roof beside it, whatever the height of the wall.
#[test]
fn a_wall_running_out_from_under_the_roof_does_not_rise_above_it() {
    for roof_first in [false, true] {
        let mut h = house(0.3, 0.2);
        let early = roof_first.then(|| h.roof(&SQUARE, &[1, 3], 35.0, 0.0));
        // on the eave: looks like a facade behind a lean-to roof, so its ends keep their height
        let eave = h.wall((-2.0, 0.0), (12.0, 0.0), 9.0);
        // along the ridge, along a slope and across the slopes
        let walls = [h.wall((-3.0, 4.0), (13.0, 4.0), 9.0), h.wall((-2.0, 1.5), (12.0, 1.5), 9.0), h.wall((5.0, -2.0), (5.0, 10.0), 9.0)];
        let roof = early.unwrap_or_else(|| h.roof(&SQUARE, &[1, 3], 35.0, 0.0));
        let top = h.top(eave).unwrap();
        for (x, whole) in [(1.0, true), (7.0, false), (13.0, true)] {
            assert_eq!((ddc_geom::top::height_at(&top, x) - 9.0).abs() < 1e-6, whole, "{top:?}");
        }
        let g = h.m.roof_geometry(roof).unwrap();
        let ridge = 3.0 + 4.0 * 35f64.to_radians().tan();
        for (w, most) in walls.into_iter().zip([ridge, 3.0 + 1.65 * 35f64.to_radians().tan(), 3.0]) {
            let past: Vec<f64> = h.points(&[w])[0].iter().filter(|p| g.surface_at(v2(p.x, p.y)).is_none()).map(|p| p.z).collect();
            let high = past.iter().copied().fold(f64::MIN, f64::max);
            assert!(past.len() > 4 && high <= most + 1e-3, "roof first {roof_first}, wall {w}: {high} m past the roof, {most} m beside it");
        }
    }
}

/// Where the next storey's slab lies over the stretch past the roof, the wall still carries it.
#[test]
fn a_stretch_past_the_roof_keeps_its_height_under_a_slab() {
    let mut h = house(0.3, 0.2);
    let l1 = h.m.add_level("L1", 4.0).unwrap();
    let slab_type = h.slab_type;
    h.m.add_slab(&crate::SlabSpec { level: l1, slab_type, offset: 0.0, outer: vec![(10.0, 0.0), (14.0, 0.0), (14.0, 8.0), (10.0, 8.0)], holes: vec![] }).unwrap();
    let w = h.wall((2.0, 2.0), (14.0, 2.0), 4.0);
    // a single slope that falls towards the slab
    h.roof(&SQUARE, &[0, 2, 3], 5.0, 0.0);
    let top = h.top(w).expect("two thirds under the roof");
    assert!((ddc_geom::top::height_at(&top, 11.0) - 4.0).abs() < 1e-6, "{top:?}");
    assert!(ddc_geom::top::height_at(&top, 7.0) < 3.2, "{top:?}");
}

/// The same ring with every edge `d` further out.
fn out(ring: &[P; 4], d: f64) -> [P; 4] {
    let [a, _, c, _] = *ring;
    [(a.0 - d, a.1 - d), (c.0 + d, a.1 - d), (c.0 + d, c.1 + d), (a.0 - d, c.1 + d)]
}

/// A sloping roof drawn on the inner faces: the axes lie outside it, the walls still end at it.
#[test]
fn walls_around_a_roof_drawn_on_their_inner_faces_end_at_it() {
    for (form, open) in [("gable", &[1, 3][..]), ("hip", &[]), ("shed", &[1, 2, 3])] {
        for roof_first in [false, true] {
            let mut h = house(0.38, 0.2);
            let early = roof_first.then(|| h.roof(&SQUARE, open, 35.0, 0.0));
            let walls = h.ring(&out(&SQUARE, 0.19), 9.0);
            let roof = early.unwrap_or_else(|| h.roof(&SQUARE, open, 35.0, 0.0));
            let g = h.m.roof_geometry(roof).unwrap();
            for (i, points) in h.points(&walls).into_iter().enumerate() {
                assert_eq!(h.m.wall_top_roof(walls[i]).unwrap(), Some(roof), "{form}, roof first {roof_first}: wall {i}");
                for p in points {
                    // the roof at the nearest point of its outline
                    let at = v2(p.x.clamp(1e-6, 10.0 - 1e-6), p.y.clamp(1e-6, 8.0 - 1e-6));
                    let z = g.surface_at(at).unwrap();
                    assert!(p.z <= z + 1e-3, "{form}, roof first {roof_first}: wall {i} is {} m above the roof", p.z - z);
                }
            }
        }
    }
}

#[test]
fn a_wall_clear_of_the_roof_edge_is_not_cut() {
    let mut h = house(0.38, 0.2);
    let clear = h.wall((-0.25, -0.25), (10.0, -0.25), 9.0);
    let across = h.wall((-6.0, 4.0), (-0.1, 4.0), 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    assert_eq!((h.top(clear), h.top(across)), (None, None));
}

/// Parapets: one released by hand beside a sloping roof, and any around a flat one.
#[test]
fn parapets_keep_their_top() {
    let mut h = house(0.38, 0.2);
    let ring = out(&SQUARE, 0.19);
    let walls = h.ring(&ring, 9.0);
    h.m.sql().execute("UPDATE wall SET top_auto=2 WHERE id=?1", [walls[1]]).unwrap();
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    let spec = h.spec(&SQUARE, &[1, 3], 40.0, 0.0);
    h.m.update_roof(roof, &spec).unwrap();
    assert_eq!(h.top(walls[1]), None, "released by hand");
    assert!(h.top(walls[3]).is_some(), "the other gable wall follows the roof");

    let mut h = house(0.38, 0.2);
    let walls = h.ring(&ring, 4.0);
    let kind = RoofKind::Arrow { ring: SQUARE.to_vec(), tail: (0.0, 0.0), head: (10.0, 0.0), rise: 0.2 };
    let spec = RoofSpec { kind, ..h.spec(&SQUARE, &[], 0.0, 0.0) };
    h.m.add_roof(&spec).unwrap();
    assert!(walls.iter().all(|&w| h.top(w).is_none()), "a roof with a drainage fall is flat");
}

/// A file of an older version: its free walls beside a sloping roof stay whole while other
/// parts of the project are edited.
#[test]
fn an_older_parapet_beside_a_roof_stays_until_that_wall_or_roof_is_edited() {
    let mut h = house(0.38, 0.2);
    crate::roof_auto::OLDER.set(true);
    let walls = h.ring(&out(&SQUARE, 0.19), 9.0);
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    crate::roof_auto::OLDER.set(false);
    let old = h.rows();
    assert!(walls.iter().all(|&w| h.top(w).is_none()));
    let elsewhere: Vec<P> = SQUARE.iter().map(|p| (p.0 + 40.0, p.1)).collect();
    h.roof(&elsewhere, &[1, 3], 35.0, 0.0);
    h.wall((40.0, 0.0), (50.0, 0.0), 3.0);
    assert_eq!(h.rows()[..4], old[..]);
    h.m.undo().unwrap();
    h.m.undo().unwrap();
    let spec = h.spec(&SQUARE, &[1, 3], 36.0, 0.0);
    h.m.update_roof(roof, &spec).unwrap();
    assert!(walls.iter().all(|&w| h.top(w).is_some()));
    h.m.undo().unwrap();
    assert_eq!(h.rows(), old, "one undo");
}

/// A tall main building against a low annex: its wall belongs to the building behind it, in
/// whatever order the parts are drawn.
#[test]
fn a_tall_building_beside_a_low_annex_roof_is_not_cut() {
    let main = [(-9.19, -1.0), (-0.19, -1.0), (-0.19, 9.0), (-9.19, 9.0)];
    for order in 0..3 {
        let mut h = house(0.38, 0.2);
        let mut walls = vec![];
        if order == 0 {
            walls = h.ring(&main, 9.0);
        }
        if order == 1 {
            // the wall against the annex first, then the walls behind it
            h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
            walls = [1, 2, 3, 0].map(|i| h.wall(main[i], main[(i + 1) % 4], 9.0)).to_vec();
        } else {
            h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
        }
        if order == 2 {
            walls = h.ring(&main, 9.0);
        }
        for w in walls {
            assert_eq!(h.top(w), None, "order {order}: wall {w} of the main building");
        }
    }
}

/// An edit or a move of the walls next to an older parapet is no reason to cut that parapet.
#[test]
fn an_older_parapet_stays_when_the_walls_next_to_it_are_edited() {
    let mut h = house(0.38, 0.2);
    crate::roof_auto::OLDER.set(true);
    let ring = out(&SQUARE, 0.19);
    let walls = h.ring(&ring, 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    crate::roof_auto::OLDER.set(false);
    let old = h.rows();
    let taller = |h: &House, i: usize| {
        let spec = WallSpec { a: ring[i], b: ring[(i + 1) % 4], level: h.level, base_offset: 0.0, height: 9.5, wall_type: h.wall_type, offset0: None };
        crate::Edit::Wall { id: walls[i], spec, bulge: 0.0 }
    };
    for some in [&[1, 3][..], &[1]] {
        let edits: Vec<_> = some.iter().map(|&i| taller(&h, i)).collect();
        h.m.apply_edits(&edits).unwrap();
        let now = h.rows();
        for i in (0..4).filter(|i| !some.contains(i)) {
            assert_eq!(now[i], old[i], "walls {some:?} edited");
        }
        assert!(some.iter().all(|&i| h.top(walls[i]).is_some()), "the edited walls {some:?} end at the roof");
        h.m.undo().unwrap();
        assert_eq!(h.rows(), old, "one undo");
    }
}

/// A wall drawn on in line from one end of a wall of an older file makes no corner with it.
#[test]
fn an_older_top_stays_when_a_wall_is_drawn_in_line_with_it() {
    let mut h = house(0.3, 0.2);
    crate::roof_auto::OLDER.set(true);
    let w = h.wall((2.0, 4.0), (14.0, 4.0), 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    crate::roof_auto::OLDER.set(false);
    let old = h.rows();
    let past = |h: &House| ddc_geom::top::height_at(&h.top(w).unwrap(), 11.0);
    assert!((past(&h) - 9.0).abs() < 1e-6);
    h.wall((-3.0, 4.0), (2.0, 4.0), 3.0);
    assert_eq!(h.rows()[0], old[0]);
    h.m.undo().unwrap();
    let spec = WallSpec { a: (2.0, 4.0), b: (14.0, 4.0), level: h.level, base_offset: 0.0, height: 9.5, wall_type: h.wall_type, offset0: None };
    h.m.apply_edits(&[crate::Edit::Wall { id: w, spec, bulge: 0.0 }]).unwrap();
    assert!(past(&h) < 9.0, "its own edit brings the free end down");
}

/// The side of a house drawn in pieces, the middle one before the piece that joins it to the
/// corner: every piece ends at the roof, whatever the order.
#[test]
fn pieces_beside_a_roof_end_at_it_in_any_order() {
    let corner = ((-0.19, -0.19), (10.19, -0.19));
    let pieces = [((-0.19, -0.19), (-0.19, 3.0)), ((-0.19, 3.0), (-0.19, 5.0)), ((-0.19, 5.0), (-0.19, 8.19))];
    for order in [[0, 1, 2], [1, 0, 2], [2, 1, 0], [1, 2, 0]] {
        let mut h = house(0.38, 0.2);
        let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
        h.wall(corner.0, corner.1, 9.0);
        let walls = order.map(|i| h.wall(pieces[i].0, pieces[i].1, 9.0));
        for (w, i) in walls.into_iter().zip(order) {
            assert_eq!(h.m.wall_top_roof(w).unwrap(), Some(roof), "order {order:?}: piece {i}");
        }
    }
}

/// A facade in three pieces in line, the annex against the middle one, cross walls only at the
/// outer ends of the row: the middle piece belongs to the main building all the same.
#[test]
fn a_facade_drawn_in_pieces_beside_a_low_annex_roof_is_not_cut() {
    let pieces = [((-0.19, -6.0), (-0.19, 0.0)), ((-0.19, 0.0), (-0.19, 8.0)), ((-0.19, 8.0), (-0.19, 14.0))];
    let behind = [((-0.19, 14.0), (-9.19, 14.0)), ((-9.19, 14.0), (-9.19, -6.0)), ((-9.19, -6.0), (-0.19, -6.0))];
    for order in 0..3 {
        let mut h = house(0.38, 0.2);
        if order > 0 {
            h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
        }
        let mut lines = pieces.to_vec();
        lines.extend(behind);
        if order == 2 {
            lines.reverse();
        }
        let mut walls: Vec<i64> = lines.into_iter().map(|(a, b)| h.wall(a, b, 9.0)).collect();
        // the annex has walls of its own, which meet the facade from the side of the roof
        let annex = [((-0.19, -0.19), (10.19, -0.19)), ((10.19, -0.19), (10.19, 8.19)), ((10.19, 8.19), (-0.19, 8.19))];
        let low: Vec<i64> = annex.into_iter().map(|(a, b)| h.wall(a, b, 4.0)).collect();
        if order == 0 {
            h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
        }
        walls.retain(|&w| h.top(w).is_some());
        assert!(walls.is_empty(), "order {order}: walls {walls:?} of the main building are cut");
        // the annex's side walls run into the facade, which goes on past them: in doubt they stay
        assert!(h.top(low[1]).is_some(), "order {order}: the far wall of the annex follows its roof");
    }
}

/// Nothing shows that these belong under the roof: a wall that stands alone, one with a building
/// on both sides.
#[test]
fn a_lone_wall_and_a_fire_wall_beside_a_roof_are_not_cut() {
    let mut h = house(0.38, 0.2);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    let lone = h.wall((-0.19, 0.0), (-0.19, 8.0), 9.0);
    assert_eq!(h.top(lone), None);
    let mut h = house(0.38, 0.2);
    let fire = h.wall((-0.19, 0.0), (-0.19, 8.0), 9.0);
    for x in [9.0, -9.0] {
        h.wall((-0.19, 0.0), (x, 0.0), 3.0);
        h.wall((-0.19, 8.0), (x, 8.0), 3.0);
    }
    h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    assert_eq!(h.top(fire), None);
}

/// A thick wall somewhere else in the project changes no top, whatever is edited afterwards.
#[test]
fn a_thick_wall_elsewhere_changes_no_top() {
    let mut h = house(0.2, 0.2);
    // the walls along the slope run 0.6 m past the roof
    let walls = h.ring(&[(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)], 9.0);
    let past = h.wall((-0.6, 4.0), (10.6, 4.0), 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    assert!(h.top(past).is_some() && h.top(walls[0]).is_some());
    let before = h.rows();
    let thick = h.m.add_wall_type("Retaining", &[LayerSpec { material: "M".into(), thickness: 1.0 }]).unwrap();
    h.wall_type = thick;
    h.wall((40.0, 0.0), (50.0, 0.0), 2.0);
    let far: Vec<P> = SQUARE.iter().map(|p| (p.0 + 80.0, p.1)).collect();
    h.roof(&far, &[1, 3], 35.0, 0.6);
    h.m.set_roof_rule("reach", 0.7).unwrap();
    assert_eq!(h.rows()[..before.len()], before[..]);
}

/// A shell roof counts as pitched by its slope: the walls around a flat one are parapets.
#[test]
fn parapets_around_a_flat_shell_roof_keep_their_top() {
    use crate::{FreeformSpec, ShellKind, ShellLayer, ShellSide};
    use ddc_geom::{nurbs::{Surface, Trim}, v3};
    let cases = [(0.0, false, true), (0.1, false, true), (0.1, false, false), (3.0, true, true), (3.0, true, false)];
    // the axes half a wall outside the shell, and on its edge
    for (at, (rise, cut, shell_first)) in [0.19, 0.0].into_iter().flat_map(|at| cases.map(|c| (at, c))) {
        let mut h = house(0.38, 0.2);
        let ctrl = vec![v3(0.0, 0.0, 3.0), v3(0.0, 8.0, 3.0), v3(10.0, 0.0, 3.0 + rise), v3(10.0, 8.0, 3.0 + rise)];
        let surface = Surface::new(1, 1, vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0], 2, 2, ctrl, vec![1.0; 4]).unwrap();
        let spec = FreeformSpec {
            level: h.level,
            name: "Host".into(),
            material: String::new(),
            surface,
            thickness: 0.0,
            side: ShellSide::Normal,
            trim: Trim::default(),
            origin: "points".into(),
        };
        let host = h.m.add_freeform(&spec).unwrap();
        let layers = vec![ShellLayer { name: "Cover".into(), material: "Cover".into(), thickness: 0.2 }];
        let shell = h.m.shell_on_host(host, ShellKind::Roof, layers, ShellSide::Normal, vec![], "Shell roof").unwrap();
        if shell_first {
            h.m.add_shell_elem(&shell).unwrap();
        }
        let walls = h.ring(&out(&SQUARE, at), 6.5);
        if !shell_first {
            h.m.add_shell_elem(&shell).unwrap();
        }
        let n = walls.iter().filter(|&&w| h.top(w).is_some()).count();
        assert_eq!(n, if cut { 4 } else { 0 }, "axes {at} outside, rise {rise}, shell first {shell_first}");
        // one of them edited on its own
        h.m.set_wall_bulge(walls[0], 0.0).unwrap();
        let n = walls.iter().filter(|&&w| h.top(w).is_some()).count();
        assert_eq!(n, if cut { 4 } else { 0 }, "axes {at} outside, rise {rise}, shell first {shell_first}, after an edit");
    }
}

/// Walls drawn in one batch beside a roof are trimmed like walls drawn one by one, with one undo.
#[test]
fn walls_of_a_batch_beside_a_roof_end_at_it() {
    let mut h = house(0.38, 0.2);
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    let ring = out(&SQUARE, 0.19);
    let edits: Vec<crate::Edit> = (0..4)
        .map(|i| {
            let spec = WallSpec { a: ring[i], b: ring[(i + 1) % 4], level: h.level, base_offset: 0.0, height: 9.0, wall_type: h.wall_type, offset0: None };
            crate::Edit::NewWall { spec, bulge: 0.0 }
        })
        .collect();
    h.m.apply_edits(&edits).unwrap();
    let on: i64 = h.m.sql().query_row("SELECT count(*) FROM wall WHERE top_roof=?1", [roof], |r| r.get(0)).unwrap();
    assert_eq!(on, 4);
    h.m.undo().unwrap();
    assert!(h.rows().is_empty(), "one undo");
}

/// A roof moved between walls that stand just outside its new place.
#[test]
fn a_roof_moved_between_walls_trims_them() {
    let mut h = house(0.38, 0.2);
    let from: Vec<P> = SQUARE.iter().map(|p| (p.0 + 60.0, p.1)).collect();
    let roof = h.roof(&from, &[1, 3], 35.0, 0.0);
    let walls = h.ring(&out(&SQUARE, 0.19), 9.0);
    assert!(walls.iter().all(|&w| h.top(w).is_none()));
    let before = h.rows();
    h.m.move_elements(&[crate::modify::Target::Roof(roof)], (-60.0, 0.0)).unwrap();
    assert!(walls.iter().all(|&w| h.m.wall_top_roof(w).unwrap() == Some(roof)));
    h.m.undo().unwrap();
    assert_eq!(h.rows(), before, "one undo");
}

/// Walls copied to a wall that stood alone beside a roof show the building behind it: it ends at the
/// roof as if they had been drawn there.
#[test]
fn copied_walls_bring_a_wall_beside_a_roof_under_it() {
    let mut h = house(0.38, 0.2);
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    let lone = h.wall((-0.19, 0.0), (-0.19, 8.0), 9.0);
    let from = [0.0, 8.0].map(|y| h.wall((29.81, y), (39.0, y), 3.0));
    assert_eq!(h.top(lone), None);
    let before = h.rows();
    h.m.copy_elements(&from.map(crate::modify::Target::Wall), &[(-30.0, 0.0)]).unwrap();
    assert_eq!(h.m.wall_top_roof(lone).unwrap(), Some(roof));
    h.m.undo().unwrap();
    assert_eq!(h.rows(), before, "one undo");
}

/// The host of a shell roof edited so that the shell comes over free walls beside it.
#[test]
fn an_edited_shell_host_trims_the_walls_beside_it() {
    use crate::{FreeformSpec, ShellKind, ShellLayer, ShellSide};
    use ddc_geom::{nurbs::{Surface, Trim}, v3};
    let mut h = house(0.38, 0.2);
    let level = h.level;
    let at = |x: f64| {
        let ctrl = vec![v3(x, 0.0, 3.0), v3(x, 8.0, 3.0), v3(x + 10.0, 0.0, 6.0), v3(x + 10.0, 8.0, 6.0)];
        let surface = Surface::new(1, 1, vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0], 2, 2, ctrl, vec![1.0; 4]).unwrap();
        FreeformSpec { level, name: "Host".into(), material: String::new(), surface, thickness: 0.0, side: ShellSide::Normal, trim: Trim::default(), origin: "points".into() }
    };
    let host = h.m.add_freeform(&at(60.0)).unwrap();
    let layers = vec![ShellLayer { name: "Cover".into(), material: "Cover".into(), thickness: 0.2 }];
    let shell = h.m.shell_on_host(host, ShellKind::Roof, layers, ShellSide::Normal, vec![], "Shell roof").unwrap();
    h.m.add_shell_elem(&shell).unwrap();
    let walls = h.ring(&out(&SQUARE, 0.19), 6.5);
    assert!(walls.iter().all(|&w| h.top(w).is_none()));
    h.m.update_freeform(host, &at(0.0)).unwrap();
    assert!(walls.iter().all(|&w| h.top(w).is_some()), "{:?}", h.rows());
}

/// The neighbours of a wall are looked up only where a roof can need them.
#[test]
fn a_model_without_a_roof_reads_no_neighbours() {
    use crate::roof_auto::READS;
    let mut h = house(0.38, 0.2);
    READS.set(0);
    let walls = h.ring(&SQUARE, 3.0);
    h.m.set_wall_axis(walls[1], (10.5, 0.0), (10.5, 8.0)).unwrap();
    assert_eq!(READS.get(), 0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.6);
    READS.set(0);
    h.m.set_wall_axis(walls[1], (10.0, 0.0), (10.0, 8.0)).unwrap();
    assert!(READS.get() <= 2, "the level is read once per pass: {}", READS.get());
}

/// A wall moved under a finished roof, inwards and outwards: the walls joined to it follow, and
/// neither it nor they come out of the roof. One undo step brings everything back.
#[test]
fn walls_joined_to_a_moved_wall_are_trimmed_again() {
    let axes = |h: &House, walls: &[i64]| walls.iter().map(|&w| h.axis(w)).map(|(a, b)| [a.x, a.y, b.x, b.y]).collect::<Vec<_>>();
    let mut bad = vec![];
    for height in [3.0, 9.0] {
        // the first wall is an eave wall, the second a gable wall
        for (k, by) in [(0, (0.0, 1.0)), (0, (0.0, -0.4)), (1, (-1.0, 0.0)), (1, (0.4, 0.0))] {
            let mut h = house(0.3, 0.2);
            let walls = h.ring(&SQUARE, height);
            let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.8);
            let (tops, plan) = (h.rows(), axes(&h, &walls));
            h.m.move_elements(&[crate::modify::Target::Wall(walls[k])], by).unwrap();
            let g = h.m.roof_geometry(roof).unwrap();
            for (i, points) in h.points(&walls).into_iter().enumerate() {
                let over = points.iter().filter_map(|p| g.surface_at(v2(p.x, p.y)).map(|z| p.z - z)).fold(f64::MIN, f64::max);
                if over > 1e-3 {
                    bad.push((height, k, by, i, over));
                }
            }
            let (_, end) = h.axis(walls[(k + 3) % 4]);
            let start = h.axis(walls[k]).0;
            assert!((end - start).len() < 1e-9, "the corner stays closed");
            h.m.undo().unwrap();
            assert_eq!((h.rows(), axes(&h, &walls)), (tops, plan), "one undo");
        }
    }
    assert!(bad.is_empty(), "(wall height, moved wall, by, wall, above the roof): {bad:?}");
}

/// A sloped top set by hand stays where it is on the plan when the wall's start follows a move.
#[test]
fn a_top_set_by_hand_keeps_its_place_when_a_joined_wall_moves() {
    let mut h = house(0.3, 0.2);
    let walls = h.ring(&SQUARE, 3.0);
    h.m.set_wall_top_profile(walls[1], Some(&[(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)])).unwrap();
    h.m.move_elements(&[crate::modify::Target::Wall(walls[0])], (0.0, 1.0)).unwrap();
    let top = h.top(walls[1]).unwrap();
    assert!((ddc_geom::top::height_at(&top, 3.0) - 5.0).abs() < 1e-6, "{top:?}");
    assert!((ddc_geom::top::height_at(&top, 0.0) - 3.5).abs() < 1e-6, "{top:?}");
}

/// A tall wall that stands alone, or free at one end, beside a lean-to roof: nothing shows that
/// its stretch past the roof belongs to the low house, so it keeps its height.
#[test]
fn a_free_wall_beside_a_lean_to_roof_keeps_its_height_past_it() {
    let lean = [(2.0, -3.0), (8.0, -3.0), (8.0, 0.0), (2.0, 0.0)];
    for (overhang, corner) in [(0.0, false), (0.0, true), (0.3, false), (0.3, true)] {
        let mut h = house(0.38, 0.2);
        let w = h.wall((0.0, 0.0), (10.0, 0.0), 9.0);
        if corner {
            h.wall((0.0, 0.0), (0.0, 8.0), 9.0);
        }
        h.roof(&lean, &[1, 2, 3], 15.0, overhang);
        let top = h.top(w).expect("the part under the roof is cut");
        for x in [1.0, 9.0] {
            assert!((ddc_geom::top::height_at(&top, x) - 9.0).abs() < 1e-6, "{overhang} {corner}: {top:?}");
        }
    }
}

/// A lean-to roof drawn to the axis of a tall facade cuts nothing of it: the walls that go on from its
/// ends show a building behind it. In whatever order it is drawn, in one piece or in more, the lean-to as
/// wide as a part of it or as all of it, its roof sloped or flat.
#[test]
fn a_facade_keeps_its_height_beside_a_lean_to_roof() {
    let lean = [(0.0, -3.0), (10.0, -3.0), (10.0, 0.0), (0.0, 0.0)];
    let one = [(-3.0, 0.0), (13.0, 0.0), (13.0, 9.0), (-3.0, 9.0)];
    let two = [(-3.0, 0.0), (-1.0, 0.0), (13.0, 0.0), (13.0, 9.0), (-3.0, 9.0)];
    for (ring, facade) in [(&one[..], 0), (&two[..], 1)] {
        for (overhang, roof_first) in [(0.0, false), (0.0, true), (0.3, false), (0.3, true)] {
            let mut h = house(0.38, 0.2);
            if roof_first {
                h.roof(&lean, &[1, 2, 3], 15.0, overhang);
            }
            let walls = h.ring(ring, 9.0);
            if !roof_first {
                h.roof(&lean, &[1, 2, 3], 15.0, overhang);
            }
            assert_eq!(h.top(walls[facade]), None, "{facade} {overhang} {roof_first}");
        }
    }
    let one = &SQUARE[..];
    let three = &[(0.0, 0.0), (2.0, 0.0), (8.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)][..];
    for ring in [one, three] {
        for (x0, x1) in [(2.0, 8.0), (0.0, 10.0)] {
            for (overhang, slope) in [(0.0, 15.0), (0.3, 15.0), (0.0, 0.01), (0.3, 0.01)] {
                for order in 0..3 {
                    let case = format!("{} walls, {x0} to {x1}, {slope} deg, overhang {overhang}, order {order}", ring.len());
                    let mut h = house(0.38, 0.2);
                    let low = [(x0, -3.0), (x1, -3.0), (x1, 0.0), (x0, 0.0)];
                    if order == 1 {
                        h.roof(&low, &[1, 2, 3], slope, overhang);
                    }
                    let n = ring.len();
                    let front: Vec<i64> = (0..n - 3).map(|i| h.wall(ring[i], ring[i + 1], 9.0)).collect();
                    if order == 2 {
                        h.roof(&low, &[1, 2, 3], slope, overhang);
                        assert!(slope < 1.0 || front.iter().any(|w| h.top(*w).is_some()), "{case}: nothing shows a building yet");
                    }
                    for i in n - 3..n {
                        h.wall(ring[i], ring[(i + 1) % n], 9.0);
                    }
                    if order == 0 {
                        h.roof(&low, &[1, 2, 3], slope, overhang);
                    }
                    for w in &front {
                        assert_eq!(h.top(*w), None, "{case}");
                    }
                }
            }
        }
    }
}

/// High walls that are no building behind the roof: the wall under it is cut as before.
#[test]
fn a_high_wall_under_its_own_roof_is_cut_whatever_stands_near() {
    let roofed = |ring: &[P], open: &[usize], more: &[(P, P, f64)], walls: &[P], of: usize, case: &str| {
        for roof_first in [false, true] {
            let mut h = house(0.38, 0.2);
            if roof_first {
                h.roof(ring, open, 25.0, 0.0);
            }
            let made = h.ring(walls, 9.0);
            for &(a, b, high) in more {
                h.wall(a, b, high);
            }
            if !roof_first {
                h.roof(ring, open, 25.0, 0.0);
            }
            for &w in &made[..of] {
                assert!(h.top(w).is_some_and(|t| t.iter().any(|p| p.1 < 6.5)), "{case}, roof first {roof_first}: {:?}", h.top(w));
            }
        }
    };
    let (sq, long) = (SQUARE, [(0.0, 0.0), (10.0, 0.0), (10.0, 20.0), (0.0, 20.0)]);
    roofed(&sq, &[1, 3], &[], &long, 1, "roof over the first 8 m of a long house");
    let garden = [((0.0, 0.0), (0.0, -6.0), 9.0)];
    roofed(&sq, &[1, 3], &garden, &sq, 4, "one high garden wall");
    // a wing narrower than the house wall it stands on
    let wing = [(2.0, 0.0), (2.0, -4.0), (8.0, -4.0), (8.0, 0.0)];
    let house = [((0.0, 0.0), (0.0, 8.0), 9.0), ((0.0, 8.0), (10.0, 8.0), 9.0), ((10.0, 8.0), (10.0, 0.0), 9.0), ((0.0, 0.0), (2.0, 0.0), 9.0), ((8.0, 0.0), (10.0, 0.0), 9.0)];
    roofed(&wing, &[], &house, &wing, 3, "a wing");
}

/// A wall that runs out in line with a gable or an inner wall of the house: most of the row stands
/// under the roof, so its free end comes down to the roof edge, as if drawn in one piece.
#[test]
fn a_free_piece_in_line_with_a_wall_of_the_house_ends_at_the_roof_edge() {
    // x of the row, whether the house has a wall of its own there besides its ring
    for (x, inner) in [(0.0, false), (10.0, false), (5.0, true)] {
        for order in 0..3 {
            for turned in [false, true] {
                let mut h = house(0.38, 0.2);
                let (a, b) = if turned { ((x, -1.5), (x, 0.0)) } else { ((x, 0.0), (x, -1.5)) };
                let early = (order > 0).then(|| h.roof(&SQUARE, &[1, 3], 35.0, 0.3));
                let first = (order == 2).then(|| h.wall(a, b, 9.0));
                h.ring(&SQUARE, 3.0);
                if inner {
                    h.wall((x, 8.0), (x, 0.0), 3.0);
                }
                let w = first.unwrap_or_else(|| h.wall(a, b, 9.0));
                let roof = early.unwrap_or_else(|| h.roof(&SQUARE, &[1, 3], 35.0, 0.3));
                let g = h.m.roof_geometry(roof).unwrap();
                let edge = g.surface_at(v2(x, -0.3 + 1e-6)).unwrap();
                let points = h.points(&[w]).remove(0);
                let high = points.iter().filter(|p| p.y < -0.3 - 1e-6).map(|p| p.z).fold(f64::MIN, f64::max);
                assert!((edge - 0.5..=edge + 1e-3).contains(&high), "x {x}, order {order}, turned {turned}: {high} m past the edge at {edge} m");
            }
        }
    }
}

/// What runs out keeps its height where the row does not show that it belongs to the house.
#[test]
fn a_piece_in_line_with_the_house_keeps_its_height_in_doubt() {
    // longer than the house, met at its far end, a building on the other side
    let cases: [(&str, P, &[(P, P)]); 3] = [
        ("long", (0.0, -12.0), &[]),
        ("goes on", (0.0, -1.5), &[((0.0, -1.5), (6.0, -1.5))]),
        ("behind", (0.0, -1.5), &[((0.0, 0.0), (-6.0, 0.0)), ((0.0, 8.0), (-6.0, 8.0))]),
    ];
    for (name, end, others) in cases {
        for roof_first in [false, true] {
            let mut h = house(0.38, 0.2);
            if roof_first {
                h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
            }
            h.ring(&SQUARE, 3.0);
            for &(a, b) in others {
                h.wall(a, b, 9.0);
            }
            let w = h.wall((0.0, 0.0), end, 9.0);
            if !roof_first {
                h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
            }
            assert_eq!(h.top(w), None, "{name}, roof first {roof_first}");
        }
    }
    // a tall wall in three pieces behind a low annex with walls of its own
    let mut h = house(0.38, 0.2);
    let tall = [h.wall((0.0, 0.0), (2.0, 0.0), 9.0), h.wall((2.0, 0.0), (8.0, 0.0), 9.0), h.wall((8.0, 0.0), (10.0, 0.0), 9.0)];
    for (a, b) in [((2.0, 0.0), (2.0, -3.0)), ((2.0, -3.0), (8.0, -3.0)), ((8.0, -3.0), (8.0, 0.0))] {
        h.wall(a, b, 2.5);
    }
    h.roof(&[(2.0, -3.0), (8.0, -3.0), (8.0, 0.0), (2.0, 0.0)], &[1, 2, 3], 15.0, 0.3);
    assert_eq!((h.top(tall[0]), h.top(tall[2])), (None, None));
}

/// Drawing something elsewhere leaves a wall that an older file holds uncut as it is.
#[test]
fn an_older_piece_in_line_with_the_house_changes_only_with_its_own_wall_or_roof() {
    let mut h = house(0.38, 0.2);
    crate::roof_auto::OLDER.set(true);
    h.ring(&SQUARE, 3.0);
    let w = h.wall((0.0, 0.0), (0.0, -1.5), 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    crate::roof_auto::OLDER.set(false);
    assert_eq!(h.top(w), None);
    let before = h.rows();
    h.roof(&[(30.0, 0.0), (40.0, 0.0), (40.0, 8.0), (30.0, 8.0)], &[1, 3], 35.0, 0.3);
    h.wall((30.0, 20.0), (40.0, 20.0), 3.0);
    assert_eq!(h.rows()[..before.len()], before[..]);
}

/// A garden wall or a fence below the roof says nothing about the house: drawn later, it does not
/// give a trimmed piece its height back.
#[test]
fn a_low_wall_beside_the_house_leaves_a_trimmed_piece_alone() {
    for (a, b) in [((0.0, 8.0), (0.0, 20.0)), ((0.0, 0.0), (-6.0, 0.0))] {
        for later in [true, false] {
            let mut h = house(0.38, 0.2);
            h.ring(&SQUARE, 3.0);
            if !later {
                h.wall(a, b, 2.0);
            }
            let w = h.wall((0.0, 0.0), (0.0, -1.5), 9.0);
            h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
            if later {
                h.wall(a, b, 2.0);
            }
            let top = h.top(w).unwrap_or_else(|| panic!("wall to {b:?}, drawn later {later}: the piece is not trimmed"));
            assert!(ddc_geom::top::height_at(&top, 1.4) < 3.2, "wall to {b:?}, drawn later {later}: {top:?}");
        }
    }
}

/// The part past the roof comes down whether or not the wall is as high as the ridge, also from the
/// eave height: the roof is a little lower at its edge.
#[test]
fn a_gable_wall_lower_than_the_ridge_ends_at_the_roof_edge_too() {
    for height in [3.0, 4.5, 9.0] {
        let mut h = house(0.38, 0.2);
        for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 8.0)), ((10.0, 8.0), (0.0, 8.0))] {
            h.wall(a, b, height);
        }
        let w = h.wall((0.0, 8.0), (0.0, -1.5), height);
        h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
        let top = h.top(w).unwrap();
        assert!((2.7..2.9).contains(&ddc_geom::top::height_at(&top, 9.4)), "{height} m high: {top:?}");
    }
}

/// An older roof that lies wholly below an upper storey does not stand in for that storey's own.
#[test]
fn a_piece_of_an_upper_storey_ends_at_its_own_roof() {
    let mut h = house(0.38, 0.2);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    let mut upper = |a: P, b: P| {
        let spec = WallSpec { a, b, level: h.level, base_offset: 6.2, height: 9.0, wall_type: h.wall_type, offset0: None };
        h.m.add_wall(&spec).unwrap()
    };
    for i in 0..4 {
        upper(SQUARE[i], SQUARE[(i + 1) % 4]);
    }
    let w = upper((0.0, 0.0), (0.0, -1.5));
    let high = RoofSpec { offset: 9.2, ..h.spec(&SQUARE, &[1, 3], 35.0, 0.3) };
    let roof = h.m.add_roof(&high).unwrap();
    assert_eq!(h.m.wall_top_roof(w).unwrap(), Some(roof));
    let top = h.top(w).unwrap();
    assert!((2.7..2.9).contains(&ddc_geom::top::height_at(&top, 1.4)), "{top:?}");
}

/// With a drainage fall of 2 %.
fn flat_spec(h: &House, ring: &[P], offset: f64) -> RoofSpec {
    let kind = RoofKind::Arrow { ring: ring.to_vec(), tail: (0.0, 0.0), head: (10.0, 0.0), rise: 0.2 };
    RoofSpec { offset, kind, ..h.spec(ring, &[], 0.0, 0.0) }
}

fn flat_roof(h: &mut House, ring: &[P]) -> i64 {
    let spec = flat_spec(h, ring, 3.0);
    h.m.add_roof(&spec).unwrap()
}

#[test]
fn parapets_keep_their_top_when_a_flat_roof_is_drawn_to_their_axis() {
    for roof_first in [false, true] {
        let mut h = house(0.38, 0.2);
        if roof_first {
            flat_roof(&mut h, &SQUARE);
        }
        let walls = h.ring(&SQUARE, 4.0);
        let inner = h.wall((5.0, 0.0), (5.0, 8.0), 4.0);
        if !roof_first {
            flat_roof(&mut h, &SQUARE);
        }
        assert!(walls.iter().all(|&w| h.top(w).is_none()), "roof first {roof_first}: {:?}", h.rows());
        assert!(h.top(inner).is_some(), "a wall inside ends at the roof, roof first {roof_first}");
    }
    // a roof that runs on over the walls covers them, and a lower wall still reaches the roof
    for (height, overhang) in [(4.0, 0.6), (2.7, 0.0)] {
        let mut h = house(0.38, 0.2);
        let walls = h.ring(&SQUARE, height);
        flat_roof(&mut h, &out(&SQUARE, overhang));
        assert!(walls.iter().all(|&w| h.top(w).is_some()), "{height} {overhang}: {:?}", h.rows());
    }
}

/// What the rule must not touch: high walls around the usual roofs still end at them, with a low
/// garden wall at a corner and with a wing under its own roof.
#[test]
fn high_walls_of_a_house_still_end_at_its_roof() {
    let l_shape = [(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (6.0, 6.0), (6.0, 12.0), (0.0, 12.0)];
    for (ring, open) in [(&SQUARE[..], &[1, 3][..]), (&SQUARE, &[]), (&SQUARE, &[1, 2, 3]), (&l_shape, &[]), (&l_shape, &[1, 4])] {
        for overhang in [0.0, 0.6] {
            let mut h = house(0.38, 0.2);
            let walls = h.ring(ring, 9.0);
            h.wall((0.0, 0.0), (0.0, -5.0), 1.0);
            h.roof(ring, open, 35.0, overhang);
            assert!(walls.iter().all(|&w| h.top(w).is_some()), "{} {open:?} {overhang}: {:?}", ring.len(), h.rows());
        }
    }
    let mut h = house(0.38, 0.2);
    let mut walls = h.ring(&SQUARE, 9.0);
    let wing = [(10.0, 2.0), (16.0, 2.0), (16.0, 6.0), (10.0, 6.0)];
    walls.extend(h.ring(&wing, 9.0));
    h.roof(&SQUARE, &[], 35.0, 0.6);
    let low = RoofSpec { offset: 2.5, ..h.spec(&wing, &[], 35.0, 0.6) };
    h.m.add_roof(&low).unwrap();
    assert!(walls.iter().all(|&w| h.top(w).is_some()), "{:?}", h.rows());
}

/// A file of an older version holds the cut tops; they come back with an edit of the wall or the
/// roof, in one undo step, and not before.
#[test]
fn a_cut_parapet_of_an_older_file_comes_back_when_it_or_its_roof_is_edited() {
    for edit in ["wall", "roof"] {
        let mut h = house(0.38, 0.2);
        crate::roof_auto::OLDER.set(true);
        let walls = h.ring(&SQUARE, 4.0);
        let roof = flat_roof(&mut h, &SQUARE);
        crate::roof_auto::OLDER.set(false);
        let before = h.rows();
        assert!(walls.iter().all(|&w| h.top(w).is_some()), "{before:?}");
        // far away, and next to the parapet: the parapet stays as the file has it
        h.wall((40.0, 0.0), (45.0, 0.0), 3.0);
        h.wall((5.0, 0.0), (5.0, 8.0), 4.0);
        assert_eq!(h.rows()[..4], before[..], "{edit}");
        let before = h.rows();
        if edit == "wall" {
            h.m.set_wall_axis(walls[0], (0.0, 0.0), (9.9, 0.0)).unwrap();
            assert!(h.top(walls[0]).is_none() && h.top(walls[2]).is_some(), "{:?}", h.rows());
        } else {
            let spec = flat_spec(&h, &SQUARE, 2.9);
            h.m.update_roof(roof, &spec).unwrap();
            assert!(walls.iter().all(|&w| h.top(w).is_none()), "{:?}", h.rows());
        }
        h.m.undo().unwrap();
        assert_eq!(h.rows(), before, "{edit}: one undo");
    }
}

/// A wall piece that runs out from the house rises past a flat canopy beside it, and a roof drawn
/// elsewhere does not bring it down to that canopy.
#[test]
fn a_piece_past_the_house_stays_above_a_canopy_when_a_far_roof_is_drawn() {
    let mut h = house(0.38, 0.2);
    h.ring(&SQUARE, 3.0);
    let w = h.wall((0.0, 0.0), (0.0, -1.5), 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    let canopy = flat_spec(&h, &[(0.0, -1.5), (6.0, -1.5), (6.0, 0.0), (0.0, 0.0)], 2.5);
    h.m.add_roof(&canopy).unwrap();
    h.m.set_wall_axis(w, (0.0, 0.0), (0.0, -1.4)).unwrap();
    let top = h.top(w).unwrap();
    assert!((2.7..2.9).contains(&ddc_geom::top::height_at(&top, 1.3)), "{top:?}");
    let before = h.rows();
    h.roof(&[(30.0, 0.0), (40.0, 0.0), (40.0, 8.0), (30.0, 8.0)], &[1, 3], 35.0, 0.3);
    assert_eq!(h.rows(), before);
}

/// A wall drawn from the free end of that piece puts it in doubt: it gets its drawn height back and
/// does not come down to the canopy.
#[test]
fn a_piece_past_the_house_put_in_doubt_does_not_come_down_to_a_canopy() {
    let mut h = house(0.38, 0.2);
    h.ring(&SQUARE, 3.0);
    let w = h.wall((0.0, 0.0), (0.0, -1.5), 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    let canopy = flat_spec(&h, &[(0.0, -1.5), (6.0, -1.5), (6.0, 0.0), (0.0, 0.0)], 2.5);
    h.m.add_roof(&canopy).unwrap();
    let top = h.top(w).unwrap();
    assert!((2.7..2.9).contains(&ddc_geom::top::height_at(&top, 1.4)), "{top:?}");
    h.wall((0.0, -1.5), (6.0, -1.5), 9.0);
    assert_eq!(h.top(w), None);
}

fn window(along: f64, width: f64, sill: f64, height: f64) -> crate::OpeningSpec {
    crate::OpeningSpec { along, width, sill, height, kind: "window".into() }
}

fn cut_openings(h: &House) -> Vec<String> {
    crate::walls::openings_above_top(h.m.sql()).unwrap().into_iter().map(|o| o.1).collect()
}

/// A wall that runs 1.2 m out from under the eave, across the slopes.
const ACROSS: (P, P) = ((5.0, 8.0), (5.0, -1.5));

/// The roof decides where it cut the wall: past the roof the wall stands up over a window, under
/// the slope the window is refused and the wall stays as it is.
#[test]
fn a_window_is_placed_past_the_roof_and_not_through_it() {
    let mut h = house(0.38, 0.2);
    let w = h.wall(ACROSS.0, ACROSS.1, 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    let top = h.top(w).unwrap();
    let low = ddc_geom::top::min_height(&top, 4.0, 4.6);
    let before = h.rows();
    let through = window(4.0, 0.6, low - 0.5, 1.2);
    assert!(h.m.add_opening_typed(w, &through, Default::default(), None).is_err());
    assert_eq!(h.rows(), before, "a refusal leaves nothing behind");
    h.m.add_opening_typed(w, &window(8.4, 0.6, 5.0, 1.2), Default::default(), None).unwrap();
    assert!(cut_openings(&h).is_empty(), "{:?}", cut_openings(&h));
}

/// A window with its head at 6.2 past the roof edge: moved or copied 0.3 m on along the wall its
/// stretch stands up there too; 7.4 m back, under the slope, both are refused.
#[test]
fn a_window_is_moved_past_the_roof_and_not_under_its_slope() {
    let mut h = house(0.38, 0.2);
    let w = h.wall(ACROSS.0, ACROSS.1, 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    let ts = [crate::Target::Opening(h.m.add_opening(w, &window(8.4, 0.3, 5.0, 1.2)).unwrap())];
    let before = h.rows();
    assert!(h.m.move_elements(&ts, (0.0, 7.4)).is_err());
    assert!(h.m.copy_elements(&ts, &[(0.0, 7.4)]).is_err());
    assert_eq!(h.rows(), before);
    for copy in [false, true] {
        if copy {
            h.m.copy_elements(&ts, &[(0.0, -0.3)]).unwrap();
        } else {
            h.m.move_elements(&ts, (0.0, -0.3)).unwrap();
        }
        assert!(cut_openings(&h).is_empty(), "copy {copy}: {:?}", cut_openings(&h));
        h.m.undo().unwrap();
        assert_eq!(h.rows(), before, "copy {copy}: one undo step");
    }
}

/// A window past the roof that does not fit under the roof edge: its stretch keeps the height of
/// the wall, the rest is trimmed as without it. In whatever order the parts are drawn.
#[test]
fn a_stretch_past_the_roof_does_not_come_down_onto_its_window() {
    let build = |order: usize, spec: Option<&crate::OpeningSpec>| {
        let mut h = house(0.38, 0.2);
        let early = (order == 2).then(|| h.roof(&SQUARE, &[1, 3], 35.0, 0.3));
        let w = h.wall(ACROSS.0, ACROSS.1, 9.0);
        if let (0, Some(o)) = (order, spec) {
            h.m.add_opening(w, o).unwrap();
        }
        if early.is_none() {
            h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
        }
        match spec {
            Some(o) if order == 3 => h.m.apply_edits(&[crate::Edit::NewOpening { wall: w, spec: o.clone(), swing: Default::default() }]).unwrap(),
            Some(o) if order > 0 => {
                h.m.add_opening(w, o).unwrap();
            }
            _ => {}
        }
        (h, w)
    };
    let bare = {
        let (h, w) = build(1, None);
        h.top(w).unwrap()
    };
    let at = ddc_geom::top::height_at;
    assert!(at(&bare, 9.0) < 3.0, "{bare:?}");
    for order in 0..4 {
        let (h, w) = build(order, Some(&window(8.4, 0.6, 0.9, 1.2)));
        assert_eq!(h.top(w).unwrap(), bare, "order {order}: a window that fits changes nothing");
        for sill in [2.5, 5.0] {
            let tall = window(8.4, 0.6, sill, 1.2);
            let (mut h, w) = build(order, Some(&tall));
            let top = h.top(w).unwrap();
            for u in [0.0, 2.0, 4.0, 6.0, 8.2] {
                assert!((at(&top, u) - at(&bare, u)).abs() < 1e-6, "order {order}, sill {sill}, under the roof at {u}: {top:?}");
            }
            assert!([8.4, 9.0, 9.4].iter().all(|u| (at(&top, *u) - 9.0).abs() < 1e-6), "order {order}, sill {sill}: {top:?}");
            assert!(cut_openings(&h).is_empty(), "order {order}, sill {sill}: {:?}", cut_openings(&h));

            // lowered, moved in a batch or deleted, the window lets the stretch come down; undo brings both back
            let before = h.rows();
            let id: i64 = h.m.sql().query_row("SELECT id FROM opening", [], |r| r.get(0)).unwrap();
            let low = window(8.4, 0.6, 0.9, 1.2);
            for step in 0..4 {
                match step {
                    0 => h.m.update_opening(id, &low).unwrap(),
                    1 => h.m.apply_edits(&[crate::Edit::Opening { id, wall: w, spec: low.clone() }]).unwrap(),
                    2 => h.m.apply_edits(&[crate::Edit::Delete { table: "opening", id }]).unwrap(),
                    _ => h.m.delete_opening(id).unwrap(),
                }
                assert_eq!(h.top(w).unwrap(), bare, "order {order}, sill {sill}, step {step}");
                h.m.undo().unwrap();
                assert_eq!(h.rows(), before, "order {order}, sill {sill}, step {step}: one undo");
            }
            h.m.update_opening(id, &low).unwrap();
            h.m.update_opening(id, &tall).unwrap();
            assert_eq!(h.rows(), before, "order {order}, sill {sill}: lowered and raised again");
        }
    }
}

/// The same wall in a file of an older version, edited afterwards: the window still fits.
#[test]
fn an_older_window_past_the_roof_still_fits_after_an_edit() {
    let mut h = house(0.38, 0.2);
    crate::roof_auto::OLDER.set(true);
    let w = h.wall(ACROSS.0, ACROSS.1, 9.0);
    let o = h.m.add_opening(w, &window(8.4, 0.6, 2.5, 1.2)).unwrap();
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    crate::roof_auto::OLDER.set(false);
    let old = h.rows();
    assert!(cut_openings(&h).is_empty());
    for step in 0..5 {
        match step {
            0 => h.m.set_wall_axis(w, (5.1, 8.0), (5.1, -1.5)).unwrap(),
            1 => {
                let spec = h.spec(&SQUARE, &[1, 3], 36.0, 0.3);
                h.m.update_roof(roof, &spec).unwrap();
            }
            2 => {
                let spec = RoofSpec { offset: 3.1, ..h.spec(&SQUARE, &[1, 3], 35.0, 0.3) };
                h.m.update_roof(roof, &spec).unwrap();
            }
            3 => h.m.update_opening(o, &window(8.4, 0.6, 2.55, 1.2)).unwrap(),
            _ => {
                h.wall((30.0, 0.0), (34.0, 0.0), 3.0);
            }
        }
        let top = h.top(w).unwrap();
        assert!((ddc_geom::top::height_at(&top, 9.0) - 9.0).abs() < 1e-6, "step {step}: {top:?}");
        assert!(cut_openings(&h).is_empty(), "step {step}: {:?}", cut_openings(&h));
        h.m.undo().unwrap();
        assert_eq!(h.rows(), old, "step {step}: one undo");
    }
}

/// Walls that only touch the roof, or run out in line with the house, were never cut before: they
/// come down to the roof only where their openings fit under it.
#[test]
fn a_wall_beside_the_roof_does_not_come_down_onto_its_window() {
    for (sill, whole) in [(0.9, false), (6.5, true)] {
        for window_first in [false, true] {
            let mut h = house(0.38, 0.2);
            let walls = h.ring(&out(&SQUARE, 0.19), 9.0);
            let o = window(3.5, 1.0, sill, 1.2);
            if window_first {
                h.m.add_opening(walls[1], &o).unwrap();
            }
            h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
            if !window_first {
                h.m.add_opening(walls[1], &o).unwrap();
            }
            assert_eq!(h.top(walls[1]).is_none(), whole, "sill {sill}, window first {window_first}");
            assert!([0, 2, 3].iter().all(|&i| h.top(walls[i]).is_some()), "the other walls end at the roof");
            assert!(cut_openings(&h).is_empty(), "sill {sill}, window first {window_first}: {:?}", cut_openings(&h));
        }
    }
    // in line with the gable: past the roof, and across its edge
    for (o, trimmed) in [(window(0.5, 0.6, 2.5, 1.2), true), (window(0.05, 0.6, 2.5, 1.2), false)] {
        for window_first in [false, true] {
            let mut h = house(0.38, 0.2);
            h.ring(&SQUARE, 3.0);
            let w = h.wall((0.0, 0.0), (0.0, -1.5), 9.0);
            if window_first {
                h.m.add_opening(w, &o).unwrap();
            }
            h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
            if !window_first {
                h.m.add_opening(w, &o).unwrap();
            }
            let top = h.top(w);
            assert_eq!(top.is_some(), trimmed, "window first {window_first}: {top:?}");
            assert!(top.map_or(true, |t| (ddc_geom::top::height_at(&t, 1.0) - 9.0).abs() < 1e-6));
            assert!(cut_openings(&h).is_empty(), "window first {window_first}: {:?}", cut_openings(&h));
        }
    }
}

/// Every other way to write an opening: as the editor places a door or window, by its type, by a
/// move alone and on the wall's elevation. Up for a window above the trimmed top, down again after it.
#[test]
fn a_stretch_past_the_roof_follows_its_window_whoever_writes_it() {
    let (low, tall) = (window(8.4, 0.6, 0.9, 1.2), window(8.4, 0.6, 2.5, 1.2));
    let mut h = house(0.38, 0.2);
    let w = h.wall(ACROSS.0, ACROSS.1, 9.0);
    let far = h.wall((30.0, 0.0), (36.0, 0.0), 9.0);
    h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    let bare = h.top(w).unwrap();
    let whole = |h: &House, case: &str| {
        let top = h.top(w).unwrap();
        assert!((ddc_geom::top::height_at(&top, 9.0) - 9.0).abs() < 1e-6, "{case}: {top:?}");
        assert!((ddc_geom::top::height_at(&top, 4.0) - ddc_geom::top::height_at(&bare, 4.0)).abs() < 1e-6, "{case}: {top:?}");
        assert!(cut_openings(h).is_empty(), "{case}: {:?}", cut_openings(h));
    };
    let undone = |h: &mut House, before: &[String], case: &str| {
        h.m.undo().unwrap();
        assert_eq!(h.rows(), before, "{case}: one undo");
    };
    let start = h.rows();

    h.m.add_opening_typed(w, &tall, Default::default(), None).unwrap();
    whole(&h, "placed as in the editor");
    undone(&mut h, &start, "placed as in the editor");
    let all = crate::WallChange {
        wall: w,
        voids: vec![ddc_geom::wall_edit::WallOpening { s0: 8.4, s1: 9.0, z0: 2.5, z1: 3.7 }],
        ..Default::default()
    };
    h.m.apply_wall_change(&all).unwrap();
    whole(&h, "a void on the elevation");
    undone(&mut h, &start, "a void on the elevation");

    let kind = |h: &mut House, o: &crate::OpeningSpec, along: f64| {
        let id = h.m.add_opening_typed(far, &crate::OpeningSpec { along, ..o.clone() }, Default::default(), None).unwrap().0;
        h.m.opening_type(id).unwrap().unwrap()
    };
    // the types differ in height, so the head rises whatever the sill of a type is
    let (short_type, long_type) = (kind(&mut h, &low, 1.0), kind(&mut h, &window(0.0, 0.6, 0.9, 2.8), 3.0));
    h.m.add_opening_component(w, long_type, 8.7, Default::default()).unwrap();
    whole(&h, "placed by its type");
    undone(&mut h, &start, "placed by its type");

    let id = h.m.add_opening_typed(w, &low, Default::default(), None).unwrap().0;
    assert_eq!(h.top(w).unwrap(), bare, "a low window changes nothing");
    let small = h.rows();
    for case in ["type", "elevation"] {
        let set = |h: &mut House, up: bool| match case {
            "type" => h.m.set_opening_component_type(id, if up { long_type } else { short_type }).unwrap(),
            _ => {
                let (sill, height) = if up { (2.5, 1.2) } else { (0.9, 1.2) };
                h.m.apply_wall_change(&crate::WallChange { wall: w, openings: vec![(id, 8.4, 0.6, sill, height, None)], ..Default::default() }).unwrap()
            }
        };
        set(&mut h, true);
        whole(&h, case);
        let high = h.rows();
        set(&mut h, false);
        assert_eq!(h.top(w).unwrap(), bare, "{case}: down again");
        undone(&mut h, &high, case);
        undone(&mut h, &small, case);
    }
    h.m.delete_opening(id).unwrap();

    // under the ridge the window fits; moved out past the eave it does not
    let id = h.m.add_opening_typed(w, &window(4.0, 0.6, 2.5, 1.2), Default::default(), None).unwrap().0;
    assert_eq!(h.top(w).unwrap(), bare);
    let inside = h.rows();
    h.m.move_elements(&[crate::Target::Opening(id)], (0.0, -4.4)).unwrap();
    whole(&h, "moved out");
    let outside = h.rows();
    h.m.move_elements(&[crate::Target::Opening(id)], (0.0, 4.4)).unwrap();
    assert_eq!(h.top(w).unwrap(), bare, "moved back in");
    undone(&mut h, &outside, "moved back in");
    undone(&mut h, &inside, "moved out");
}

/// In a file of an older version an edit of an opening that fits leaves the top of its wall alone.
#[test]
fn an_older_top_stays_when_an_opening_that_fits_is_edited() {
    let mut h = house(0.38, 0.2);
    crate::roof_auto::OLDER.set(true);
    let w = h.wall(ACROSS.0, ACROSS.1, 9.0);
    let door = h.m.add_opening(w, &crate::OpeningSpec { kind: "door".into(), ..window(8.3, 0.6, 0.0, 2.1) }).unwrap();
    h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    crate::roof_auto::OLDER.set(false);
    let old = h.rows();
    assert!((ddc_geom::top::height_at(&h.top(w).unwrap(), 9.0) - 9.0).abs() < 1e-6);
    h.m.update_opening(door, &crate::OpeningSpec { kind: "door".into(), ..window(8.35, 0.6, 0.0, 2.1) }).unwrap();
    assert_eq!(h.rows(), old, "resized or moved by its numbers");
    h.m.move_elements(&[crate::Target::Opening(door)], (0.0, -0.05)).unwrap();
    assert_eq!(h.rows(), old, "moved alone");
    h.m.add_opening(w, &window(4.0, 0.6, 1.0, 1.2)).unwrap();
    assert_eq!(h.rows(), old, "one more");
    h.m.delete_opening(door).unwrap();
    assert_eq!(h.rows(), old, "deleted");
}

/// A tall wall over the gable edge of a lower house, out past the eave: with the house in line it
/// comes down to the roof, but not onto a window past the eave.
#[test]
fn a_wall_over_the_gable_edge_keeps_its_height_at_a_window_past_the_eave() {
    let build = |spec: Option<crate::OpeningSpec>, window_first: bool| {
        let mut h = house(0.38, 0.2);
        h.ring(&SQUARE, 3.0);
        let w = h.wall((0.0, 8.0), (0.0, -1.5), 9.0);
        if let (Some(o), true) = (&spec, window_first) {
            h.m.add_opening(w, o).unwrap();
        }
        h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
        if let (Some(o), false) = (&spec, window_first) {
            h.m.add_opening_typed(w, o, Default::default(), None).unwrap();
        }
        (h, w)
    };
    let at = ddc_geom::top::height_at;
    let (h, w) = build(None, true);
    let bare = h.top(w).unwrap();
    assert!(at(&bare, 9.0) < 3.0, "{bare:?}");
    for (sill, stays) in [(0.9, false), (2.5, true), (5.0, true)] {
        for window_first in [true, false] {
            let (h, w) = build(Some(window(8.4, 0.6, sill, 1.2)), window_first);
            let case = format!("sill {sill}, window first {window_first}");
            let top = h.top(w).unwrap();
            assert!([1.0, 4.0, 7.0].iter().all(|u| (at(&top, *u) - at(&bare, *u)).abs() < 1e-6), "{case}, under the roof: {top:?}");
            assert!((at(&top, 9.0) - if stays { 9.0 } else { at(&bare, 9.0) }).abs() < 1e-6, "{case}: {top:?}");
            assert!(cut_openings(&h).is_empty(), "{case}: {:?}", cut_openings(&h));
        }
    }
}

/// A slab over `ring` with its top at `offset` above the start of the ring, `rise` m higher at the other side in x.
fn sloped_slab(h: &mut House, ring: &[P], offset: f64, rise: f64) -> i64 {
    let id = h.m.add_slab(&crate::SlabSpec { level: h.level, slab_type: h.slab_type, offset, outer: ring.to_vec(), holes: vec![] }).unwrap();
    let far = ring.iter().map(|p| p.0).fold(f64::MIN, f64::max);
    let plane = ddc_geom::slope::Plane::arrow(v2(ring[0].0, 0.0), v2(far, 0.0), rise);
    h.m.set_slab_slope(id, plane).unwrap();
    id
}

/// A sloped slab with nothing above it is a roof: the walls under it end at its underside, drawn
/// before or after it, low or high, and get their height back when it goes.
#[test]
fn walls_under_a_sloped_slab_end_at_its_underside() {
    let wide = [(-0.5, -0.5), (10.5, -0.5), (10.5, 8.5), (-0.5, 8.5)];
    for height in [3.0, 9.0] {
        for slab_first in [false, true] {
            let mut h = house(0.3, 0.2);
            let early = slab_first.then(|| sloped_slab(&mut h, &wide, 3.0, 2.2));
            let mut walls = h.ring(&SQUARE, height);
            walls.push(h.wall((2.0, 4.0), (8.0, 4.0), height));
            let slab = early.unwrap_or_else(|| sloped_slab(&mut h, &wide, 3.0, 2.2));
            let under = |x: f64| 3.0 + 0.2 * (x + 0.5) - 0.2;
            for (i, points) in h.points(&walls).into_iter().enumerate() {
                let over = points.iter().map(|p| p.z - under(p.x)).fold(f64::MIN, f64::max);
                assert!(over.abs() < 0.031, "height {height}, slab first {slab_first}, wall {i}: {over} m above the underside");
            }
            let before = h.rows();
            h.m.set_slab_slope(slab, None).unwrap();
            assert!(walls.iter().all(|&w| h.top(w).is_none()), "a flat slab cuts no wall");
            h.m.undo().unwrap();
            assert_eq!(h.rows(), before);
            h.m.delete_slab(slab).unwrap();
            assert!(walls.iter().all(|&w| h.top(w).is_none()), "no slab, no cut");
        }
    }
}

/// A sloped slab that people walk on is a floor: a ramp from the ground, one that walls stand on,
/// one under another slab. The walls beside it keep their height.
#[test]
fn walls_beside_a_ramp_or_a_sloped_floor_keep_their_height() {
    for case in ["ramp", "walls above", "slab above"] {
        let mut h = house(0.3, 0.2);
        let walls = h.ring(&SQUARE, 9.0);
        match case {
            "walls above" => {
                let spec = WallSpec { a: (5.0, 2.0), b: (5.0, 6.0), level: h.level, base_offset: 4.0, height: 2.0, wall_type: h.wall_type, offset0: None };
                h.m.add_wall(&spec).unwrap();
            }
            "slab above" => {
                let spec = crate::SlabSpec { level: h.level, slab_type: h.slab_type, offset: 9.0, outer: SQUARE.to_vec(), holes: vec![] };
                h.m.add_slab(&spec).unwrap();
            }
            _ => {}
        }
        sloped_slab(&mut h, &SQUARE, if case == "ramp" { 0.0 } else { 3.0 }, 2.0);
        assert!(walls.iter().all(|&w| h.top(w).is_none()), "{case}");
    }
}

/// In an older file the walls under a sloped slab stand through it: they change with their own
/// edit or the slab's, not with others.
#[test]
fn an_older_wall_under_a_sloped_slab_changes_only_with_its_own_edit() {
    let mut h = house(0.3, 0.2);
    let walls = h.ring(&SQUARE, 9.0);
    let slab = sloped_slab(&mut h, &SQUARE, 3.0, 2.0);
    h.m.sql().execute("UPDATE wall SET top_profile=NULL, top_core=NULL, top_auto=0", []).unwrap();
    let before = h.rows();
    let far = [(30.0, 0.0), (40.0, 0.0), (40.0, 8.0), (30.0, 8.0)];
    sloped_slab(&mut h, &far, 3.0, 2.0);
    h.wall((50.0, 0.0), (55.0, 0.0), 3.0);
    assert_eq!(h.rows()[..before.len()], before[..]);
    let plane = ddc_geom::slope::Plane::arrow(v2(0.0, 0.0), v2(10.0, 0.0), 1.5);
    h.m.set_slab_slope(slab, plane).unwrap();
    assert!(walls.iter().all(|&w| h.top(w).is_some()));
}

fn curtain(h: &mut House, a: P, b: P, height: f64) -> i64 {
    let section = crate::parse_section("r 0.05 0.1").unwrap();
    let spec = crate::CurtainSpec {
        level: h.level,
        name: "CW".into(),
        a,
        b,
        bulge: 0.0,
        base_offset: 0.0,
        height,
        u: crate::GridLines::Spacing(1.5),
        v: crate::GridLines::Spacing(1.0),
        interior: section,
        border: section,
        lines: Default::default(),
        top: vec![],
    };
    h.m.add_curtain_wall(&spec).unwrap()
}

/// A glass gable higher than the roof follows its slope, drawn before or after it, and gets its
/// height back when the roof goes. A lower one stays as drawn, one shaped by hand too.
#[test]
fn a_curtain_wall_under_a_gable_roof_follows_it() {
    for roof_first in [false, true] {
        let mut h = house(0.3, 0.2);
        let early = roof_first.then(|| h.roof(&SQUARE, &[1, 3], 35.0, 0.3));
        let high = curtain(&mut h, SQUARE[1], SQUARE[2], 9.0);
        let low = curtain(&mut h, (2.0, 4.0), (8.0, 4.0), 2.5);
        let roof = early.unwrap_or_else(|| h.roof(&SQUARE, &[1, 3], 35.0, 0.3));
        let g = h.m.roof_geometry(roof).unwrap();
        let follows = |h: &House, g: &ddc_geom::roof::Roof| {
            let top = h.m.curtain_layout(high).unwrap().spec.top;
            for u in [0.5, 2.0, 4.0, 6.5] {
                let (at, under) = (ddc_geom::top::height_at(&top, u), g.underside_at(v2(10.0, u), h.slab).unwrap());
                assert!((at - under).abs() < 1e-3, "roof first {roof_first}, at {u}: {at} m, the roof is at {under} m");
            }
        };
        follows(&h, &g);
        assert!(h.m.curtain_layout(low).unwrap().spec.top.is_empty());
        let spec = h.spec(&SQUARE, &[1, 3], 45.0, 0.3);
        h.m.update_roof(roof, &spec).unwrap();
        let steep = h.m.roof_geometry(roof).unwrap();
        follows(&h, &steep);
        h.m.undo().unwrap();
        follows(&h, &g);
        h.m.delete_roof(roof).unwrap();
        assert!(h.m.curtain_layout(high).unwrap().spec.top.is_empty(), "no roof, no slope");
        h.m.undo().unwrap();
        follows(&h, &g);
        let mut own = h.m.curtain_layout(high).unwrap().spec;
        own.top = vec![(0.0, 2.0), (8.0, 3.0)];
        h.m.set_curtain_wall(high, &own).unwrap();
        h.m.update_roof(roof, &spec).unwrap();
        assert_eq!(h.m.curtain_layout(high).unwrap().spec.top, own.top);
    }
}

/// After an edit of its name or grid a curtain wall still follows its roof; one shaped by hand still does not.
#[test]
fn an_edited_curtain_wall_goes_on_following_its_roof() {
    for by_hand in [false, true] {
        let mut h = house(0.3, 0.2);
        let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
        let id = curtain(&mut h, SQUARE[1], SQUARE[2], 9.0);
        let mut spec = h.m.curtain_layout(id).unwrap().spec;
        if by_hand {
            spec.top = vec![];
            h.m.set_curtain_wall(id, &spec).unwrap();
        }
        let top = h.m.curtain_layout(id).unwrap().spec.top;
        assert_eq!(top.is_empty(), by_hand);
        spec.top = top.clone();
        spec.name = "Glass gable".into();
        spec.u = crate::GridLines::Spacing(0.8);
        h.m.set_curtain_wall(id, &spec).unwrap();
        assert_eq!(h.m.curtain_layout(id).unwrap().spec.top, top);
        let steep = h.spec(&SQUARE, &[1, 3], 45.0, 0.3);
        h.m.update_roof(roof, &steep).unwrap();
        let after = h.m.curtain_layout(id).unwrap().spec.top;
        assert_eq!(after == top, by_hand, "by hand {by_hand}: {after:?}");
    }
}

/// In an older file a curtain wall that stands through the roof changes with its own edit or the roof's.
#[test]
fn an_older_curtain_wall_changes_only_with_its_own_edit() {
    let mut h = house(0.3, 0.2);
    let id = curtain(&mut h, SQUARE[1], SQUARE[2], 9.0);
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    h.m.sql().execute("UPDATE curtain_wall SET top_profile=NULL, top_auto=0", []).unwrap();
    h.wall((50.0, 0.0), (55.0, 0.0), 3.0);
    h.roof(&[(30.0, 0.0), (40.0, 0.0), (40.0, 8.0), (30.0, 8.0)], &[1, 3], 35.0, 0.3);
    assert!(h.m.curtain_layout(id).unwrap().spec.top.is_empty());
    let spec = h.spec(&SQUARE, &[1, 3], 36.0, 0.3);
    h.m.update_roof(roof, &spec).unwrap();
    assert!(!h.m.curtain_layout(id).unwrap().spec.top.is_empty());
}

/// Under a sloped slab the limits of a roof hold: a floor in between ends the wall, and without the
/// floor the same wall goes up to the slab.
#[test]
fn a_wall_under_a_sloped_slab_does_not_go_through_the_floor_between() {
    let wide = [(-0.5, -0.5), (10.5, -0.5), (10.5, 8.5), (-0.5, 8.5)];
    for floor in [false, true] {
        let mut h = house(0.3, 0.2);
        let walls = h.ring(&SQUARE, 2.8);
        if floor {
            let spec = crate::SlabSpec { level: h.level, slab_type: h.slab_type, offset: 3.0, outer: wide.to_vec(), holes: vec![] };
            h.m.add_slab(&spec).unwrap();
        }
        sloped_slab(&mut h, &wide, 3.4, 2.2);
        let high = h.points(&walls).into_iter().flatten().map(|p| p.z).fold(f64::MIN, f64::max);
        assert!(if floor { high < 3.0 + 1e-6 } else { high > 5.0 }, "floor {floor}: the walls end at {high} m");
    }
}

#[test]
fn a_wall_top_set_by_hand_stays_under_a_sloped_slab() {
    let mut h = house(0.3, 0.2);
    let walls = h.ring(&SQUARE, 3.0);
    h.m.sql().execute("UPDATE wall SET top_auto=2 WHERE id=?1", [walls[1]]).unwrap();
    let slab = sloped_slab(&mut h, &SQUARE, 3.0, 2.0);
    let before = h.rows();
    let plane = ddc_geom::slope::Plane::arrow(v2(0.0, 0.0), v2(10.0, 0.0), 1.5);
    h.m.set_slab_slope(slab, plane).unwrap();
    let after = h.rows();
    assert_eq!((h.top(walls[1]), &before[1]), (None, &after[1]), "released by hand");
    assert!(h.top(walls[0]).is_some() && before[0] != after[0], "the wall beside it follows the slab");
}

/// A sloped slab moved away releases the walls of its old place, and one that became a floor too.
#[test]
fn a_sloped_slab_moved_away_releases_its_walls() {
    let mut h = house(0.3, 0.2);
    let walls = h.ring(&SQUARE, 3.0);
    let far: Vec<P> = SQUARE.iter().map(|p| (p.0 + 30.0, p.1)).collect();
    let there = h.ring(&far, 3.0);
    let slab = sloped_slab(&mut h, &SQUARE, 3.0, 2.0);
    let before = h.rows();
    assert!(walls.iter().any(|&w| h.top(w).is_some()) && there.iter().all(|&w| h.top(w).is_none()));
    h.m.move_elements(&[crate::modify::Target::Slab(slab)], (30.0, 0.0)).unwrap();
    assert!(walls.iter().all(|&w| h.top(w).is_none()), "the old place is free");
    assert!(there.iter().any(|&w| h.top(w).is_some()), "the walls of the new place follow");
    h.m.undo().unwrap();
    assert_eq!(h.rows(), before);

    let high: Vec<P> = [(29.0, -1.0), (41.0, -1.0), (41.0, 9.0), (29.0, 9.0)].to_vec();
    let spec = crate::SlabSpec { level: h.level, slab_type: h.slab_type, offset: 9.0, outer: high, holes: vec![] };
    h.m.add_slab(&spec).unwrap();
    h.m.move_elements(&[crate::modify::Target::Slab(slab)], (30.0, 0.0)).unwrap();
    assert!(walls.iter().chain(&there).all(|&w| h.top(w).is_none()), "under another slab it is a floor");
}

/// Every roof is built a few times for an edit, not once per sloped slab.
#[test]
fn many_sloped_slabs_build_each_roof_once() {
    let mut h = house(0.3, 0.2);
    let ring = |x: f64, y: f64| [(x, y), (x + 6.0, y), (x + 6.0, y + 5.0), (x, y + 5.0)];
    for i in 0..4 {
        h.roof(&ring(20.0 * f64::from(i), -40.0), &[1, 3], 30.0, 0.3);
    }
    for i in 0..50 {
        let r = ring(20.0 * f64::from(i % 10), 20.0 * f64::from(i / 10));
        h.ring(&r, 3.0);
        sloped_slab(&mut h, &r, 3.0, 1.2);
    }
    crate::roof_auto::SHAPES.with(|n| n.set(0));
    let start = std::time::Instant::now();
    let w = h.wall((1.0, 2.0), (5.0, 2.0), 3.0);
    eprintln!("a wall among 50 sloped slabs: {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
    let built = crate::roof_auto::SHAPES.with(std::cell::Cell::get);
    assert!(h.top(w).is_some());
    assert!(built <= 4 * 4, "4 roofs were built {built} times");
}

/// A sloped slab under a shell roof is a floor, whichever of them is drawn first.
#[test]
fn a_sloped_slab_under_a_shell_roof_is_a_floor() {
    use crate::{FreeformSpec, ShellKind, ShellLayer, ShellSide};
    use ddc_geom::{nurbs::{Surface, Trim}, v3};
    for shell_first in [false, true] {
        let mut h = house(0.3, 0.2);
        let walls = h.ring(&SQUARE, 3.0);
        let ctrl = vec![v3(-1.0, -1.0, 8.0), v3(-1.0, 9.0, 8.0), v3(11.0, -1.0, 9.0), v3(11.0, 9.0, 9.0)];
        let surface = Surface::new(1, 1, vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0], 2, 2, ctrl, vec![1.0; 4]).unwrap();
        let spec = FreeformSpec {
            level: h.level,
            name: "Host".into(),
            material: String::new(),
            surface,
            thickness: 0.0,
            side: ShellSide::Normal,
            trim: Trim::default(),
            origin: "points".into(),
        };
        let host = h.m.add_freeform(&spec).unwrap();
        let layers = vec![ShellLayer { name: "Cover".into(), material: "Cover".into(), thickness: 0.2 }];
        let shell = h.m.shell_on_host(host, ShellKind::Roof, layers, ShellSide::Normal, vec![], "Shell roof").unwrap();
        if shell_first {
            h.m.add_shell_elem(&shell).unwrap();
        }
        sloped_slab(&mut h, &SQUARE, 3.0, 2.0);
        assert_eq!(walls.iter().any(|&w| h.top(w).is_some()), !shell_first, "shell first {shell_first}");
        if !shell_first {
            h.m.add_shell_elem(&shell).unwrap();
        }
        assert!(walls.iter().all(|&w| h.top(w).is_none()), "shell first {shell_first}");
    }
}

fn opening(h: &mut House, roof: i64, a: P, b: P, dormer: bool) {
    opening_in(h, crate::OpeningHost::Roof(roof), a, b, dormer);
}

fn opening_in(h: &mut House, host: crate::OpeningHost, (x0, y0): P, (x1, y1): P, dormer: bool) {
    use ddc_geom::sketch::{Sketch, SketchCurve};
    let p = [v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)];
    let sketch = Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() };
    h.m.add_host_opening(host, &sketch, dormer).unwrap();
}

fn same_line(a: &[P], b: &[P], what: &str) {
    for i in 1..80 {
        let u = f64::from(i) * 0.1;
        let (p, q) = (ddc_geom::top::height_at(a, u), ddc_geom::top::height_at(b, u));
        assert!((p - q).abs() < 1e-6, "{what}, at {u}: {p} instead of {q}");
    }
}

/// A wall the roof cuts on both sides of an opening does not stand out of the opening.
#[test]
fn a_wall_through_a_roof_opening_goes_on_along_the_roof() {
    for (a, b) in [((4.0, 1.0), (6.0, 2.5)), ((4.0, 3.0), (6.0, 5.0))] {
        for last in [false, true] {
            let mut h = house(0.2, 0.2);
            h.ring(&SQUARE, 3.0);
            let whole = h.wall((5.0, 0.0), (5.0, 8.0), 9.0);
            let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
            let want = h.top(whole).unwrap();
            if last {
                h.m.delete_wall(whole).unwrap();
            }
            opening(&mut h, roof, a, b, false);
            let w = if last { h.wall((5.0, 0.0), (5.0, 8.0), 9.0) } else { whole };
            same_line(&h.top(w).unwrap(), &want, &format!("opening {a:?} {b:?}, wall last {last}"));
        }
    }
}

/// A shaft or chimney wall inside the opening and a wall that ends in it stand up through it.
#[test]
fn a_wall_that_ends_in_a_roof_opening_stands_up_in_it() {
    let mut h = house(0.2, 0.2);
    h.ring(&SQUARE, 3.0);
    let through = h.wall((5.0, 0.0), (5.0, 8.0), 9.0);
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    let plane = h.top(through).unwrap();
    h.m.delete_wall(through).unwrap();
    opening(&mut h, roof, (4.0, 1.0), (6.0, 3.0), false);
    let inside = h.wall((4.5, 2.0), (5.5, 2.0), 9.0);
    let ends = h.wall((5.0, 0.0), (5.0, 2.0), 9.0);
    assert_eq!(h.top(inside), None);
    let top = h.top(ends).unwrap();
    let at = |t: &[P], u: f64| ddc_geom::top::height_at(t, u);
    assert!((at(&top, 0.5) - at(&plane, 0.5)).abs() < 1e-6, "{top:?}");
    assert!(at(&top, 1.5) > at(&plane, 1.5) + 0.15, "{top:?}");
}

/// A top left at full height in an opening changes only with its own wall or roof.
#[test]
fn a_wall_through_an_opening_of_an_older_file_changes_only_with_its_own_edit() {
    let mut h = house(0.2, 0.2);
    h.ring(&SQUARE, 3.0);
    let w = h.wall((5.0, 0.0), (5.0, 8.0), 9.0);
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    let want = h.top(w).unwrap();
    // in a dormer the wall keeps its height, as earlier versions left it in every opening
    opening(&mut h, roof, (4.0, 1.0), (6.0, 2.5), true);
    assert!(ddc_geom::top::height_at(&h.top(w).unwrap(), 1.75) > 8.9);
    h.m.sql().execute("UPDATE host_opening SET dormer=0", []).unwrap();
    let before = h.rows();
    h.roof(&[(30.0, 0.0), (40.0, 0.0), (40.0, 8.0), (30.0, 8.0)], &[1, 3], 35.0, 0.3);
    assert_eq!(h.rows(), before);
    let follows = |h: &House, what: &str| {
        let top = h.top(w).unwrap();
        assert!((ddc_geom::top::height_at(&top, 1.75) - ddc_geom::top::height_at(&want, 1.75)).abs() < 1e-6, "{what}: {top:?}");
    };
    h.m.set_wall_axis(w, (5.0, 0.0), (5.0, 7.99)).unwrap();
    follows(&h, "wall edited");
    h.m.undo().unwrap();
    assert_eq!(h.rows(), before);
    let spec = h.spec(&SQUARE, &[1, 3], 35.0, 0.4);
    h.m.update_roof(roof, &spec).unwrap();
    follows(&h, "overhang of the roof edited");
}

/// Where the next storey's slab lies over the opening, the wall still carries it.
#[test]
fn a_wall_through_a_roof_opening_reaches_a_slab_over_it() {
    let mut h = house(0.2, 0.2);
    let l1 = h.m.add_level("L1", 3.0).unwrap();
    let slab_type = h.slab_type;
    h.m.add_slab(&crate::SlabSpec { level: l1, slab_type, offset: 0.0, outer: vec![(4.0, 1.0), (6.0, 1.0), (6.0, 1.8), (4.0, 1.8)], holes: vec![] }).unwrap();
    h.ring(&SQUARE, 3.0);
    let w = h.wall((5.0, 0.0), (5.0, 8.0), 3.0);
    let mut spec = h.spec(&SQUARE, &[1, 3], 35.0, 0.0);
    spec.offset = 1.0;
    let roof = h.m.add_roof(&spec).unwrap();
    let plane = h.top(w).unwrap();
    opening(&mut h, roof, (4.0, 1.0), (6.0, 2.5), false);
    let top = h.top(w).unwrap();
    let at = |t: &[P], u: f64| ddc_geom::top::height_at(t, u);
    assert!(at(&plane, 1.4) < 2.5, "{plane:?}");
    assert!((at(&top, 1.4) - 3.0).abs() < 1e-6, "under the slab: {top:?}");
    assert!((at(&top, 2.2) - at(&plane, 2.2)).abs() < 1e-6, "past the slab: {top:?}");
}

/// Two roofs with an opening over the same place: the lower one decides, in whatever order they are drawn.
#[test]
fn a_wall_through_the_openings_of_two_roofs_follows_the_lower_one() {
    for upper_first in [false, true] {
        let mut h = house(0.2, 0.2);
        h.ring(&SQUARE, 3.0);
        let w = h.wall((5.0, 0.0), (5.0, 8.0), 9.0);
        let low = h.spec(&SQUARE, &[1, 3], 35.0, 0.3);
        let mut high = h.spec(&SQUARE, &[1, 3], 35.0, 0.3);
        high.offset = 4.5;
        let both = if upper_first { [&high, &low] } else { [&low, &high] };
        let roofs = both.map(|s| h.m.add_roof(s).unwrap());
        let want = h.top(w).unwrap();
        for r in roofs {
            opening(&mut h, r, (4.0, 1.0), (6.0, 2.5), false);
        }
        same_line(&h.top(w).unwrap(), &want, &format!("upper roof first {upper_first}"));
    }
}

/// An opening that goes on into a dormer: the roof does not cut the wall on both sides of it.
#[test]
fn a_wall_through_an_opening_that_joins_a_dormer_keeps_its_height() {
    let mut h = house(0.2, 0.2);
    h.ring(&SQUARE, 3.0);
    let w = h.wall((5.0, 0.0), (5.0, 8.0), 9.0);
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    opening(&mut h, roof, (4.0, 1.0), (6.0, 1.8), false);
    opening(&mut h, roof, (4.0, 1.8), (6.0, 2.8), true);
    let top = h.top(w).unwrap();
    for u in [1.2, 1.6, 2.0, 2.6] {
        assert!((ddc_geom::top::height_at(&top, u) - 9.0).abs() < 1e-6, "at {u}: {top:?}");
    }
}

/// A wall beside the roof whose edge an opening breaks, in an older file.
#[test]
fn an_older_wall_beside_an_opening_at_the_roof_edge_changes_only_with_its_own_edit() {
    let mut h = house(0.38, 0.2);
    let walls = h.ring(&out(&SQUARE, 0.19), 9.0);
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
    opening(&mut h, roof, (9.0, 1.0), (10.0, 2.5), true);
    assert!(ddc_geom::top::height_at(&h.top(walls[1]).unwrap(), 1.9) > 8.9);
    h.m.sql().execute("UPDATE host_opening SET dormer=0", []).unwrap();
    let before = h.rows();
    h.roof(&[(30.0, 0.0), (40.0, 0.0), (40.0, 8.0), (30.0, 8.0)], &[1, 3], 35.0, 0.3);
    assert_eq!(h.rows(), before);
    let spec = h.spec(&SQUARE, &[1, 3], 36.0, 0.0);
    h.m.update_roof(roof, &spec).unwrap();
    assert!(ddc_geom::top::height_at(&h.top(walls[1]).unwrap(), 1.9) < 5.0);
}

/// An opening only in the lower of two roofs: in it the wall rises on to the upper roof, which
/// covers it there.
#[test]
fn a_wall_through_an_opening_of_the_lower_roof_reaches_the_upper_one() {
    let start = || {
        let mut h = house(0.2, 0.2);
        h.ring(&SQUARE, 3.0);
        let w = h.wall((5.0, 0.0), (5.0, 8.0), 9.0);
        (h, w)
    };
    let specs = |h: &House| {
        let low = h.spec(&SQUARE, &[1, 3], 35.0, 0.3);
        let mut high = h.spec(&SQUARE, &[1, 3], 35.0, 0.3);
        high.offset = 4.5;
        (low, high)
    };
    let alone = |upper: bool| {
        let (mut h, w) = start();
        let (low, high) = specs(&h);
        h.m.add_roof(if upper { &high } else { &low }).unwrap();
        h.top(w).unwrap()
    };
    let (under_low, under_high) = (alone(false), alone(true));
    for upper_first in [false, true] {
        let (mut h, w) = start();
        let (low, high) = specs(&h);
        let roof = if upper_first {
            h.m.add_roof(&high).unwrap();
            h.m.add_roof(&low).unwrap()
        } else {
            let low = h.m.add_roof(&low).unwrap();
            h.m.add_roof(&high).unwrap();
            low
        };
        opening(&mut h, roof, (4.0, 1.0), (6.0, 2.5), false);
        let top = h.top(w).unwrap();
        for (u, want) in [(0.5, &under_low), (1.2, &under_high), (2.3, &under_high), (3.0, &under_low), (6.0, &under_low)] {
            let (got, want) = (ddc_geom::top::height_at(&top, u), ddc_geom::top::height_at(want, u));
            assert!((got - want).abs() < 1e-6, "upper roof first {upper_first}, at {u}: {got} instead of {want}");
        }
    }
}

/// A window in the wall over a roof opening keeps the wall standing up there, in whatever order the
/// parts are drawn; one that fits under the slope does not.
#[test]
fn a_wall_with_a_window_in_a_roof_opening_does_not_come_down_onto_it() {
    let at = ddc_geom::top::height_at;
    let build = |order: usize, sill: f64| {
        let mut h = house(0.2, 0.2);
        h.ring(&SQUARE, 3.0);
        let w = h.wall((5.0, 0.0), (5.0, 8.0), 9.0);
        let o = window(1.4, 0.6, sill, 1.0);
        if order == 0 {
            h.m.add_opening(w, &o).unwrap();
        }
        let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
        if order == 1 {
            h.m.add_opening(w, &o).unwrap();
        }
        let plane = h.top(w).unwrap();
        opening(&mut h, roof, (4.0, 1.0), (6.0, 2.5), false);
        if order == 2 {
            h.m.add_opening(w, &o).unwrap();
        }
        (h, w, plane)
    };
    for order in 0..3 {
        let (h, w, plane) = build(order, 1.0);
        same_line(&h.top(w).unwrap(), &plane, &format!("order {order}, a low window"));
        let (mut h, w, _) = build(order, 6.0);
        let top = h.top(w).unwrap();
        assert!([1.1, 1.75, 2.4].iter().all(|u| (at(&top, *u) - 9.0).abs() < 1e-6), "order {order}: {top:?}");
        assert!([0.5, 4.0, 7.0].iter().all(|u| (at(&top, *u) - at(&plane, *u)).abs() < 1e-6), "order {order}, under the roof: {top:?}");
        assert!(cut_openings(&h).is_empty(), "order {order}: {:?}", cut_openings(&h));
        // without the window the wall follows the roof again, and one undo brings both back
        let before = h.rows();
        let id: i64 = h.m.sql().query_row("SELECT id FROM opening", [], |r| r.get(0)).unwrap();
        h.m.delete_opening(id).unwrap();
        same_line(&h.top(w).unwrap(), &plane, &format!("order {order}, the window deleted"));
        h.m.undo().unwrap();
        assert_eq!(h.rows(), before, "order {order}: one undo");
    }
}

/// The front and the sides of a dormer stand on the edges of its opening: they carry the dormer's
/// roof, not the edge of the main one. A wall just outside the opening stays under the main roof.
#[test]
fn a_wall_on_the_edge_of_a_dormer_opening_carries_the_upper_roof() {
    for upper_first in [false, true] {
        let mut h = house(0.2, 0.2);
        let mut low = h.spec(&SQUARE, &[1, 3], 35.0, 0.6);
        low.offset = 4.5;
        let mut high = h.spec(&SQUARE, &[], 12.0, 0.25);
        high.offset = 6.6;
        let early = upper_first.then(|| h.m.add_roof(&high).unwrap());
        let roof = h.m.add_roof(&low).unwrap();
        opening(&mut h, roof, (3.0, 1.0), (7.0, 4.0), true);
        let edge = [h.wall((3.1, 1.0), (6.9, 1.0), 9.0), h.wall((3.0, 1.1), (3.0, 3.9), 9.0), h.wall((7.0, 3.9), (7.0, 1.1), 9.0)];
        let outside = h.wall((3.1, 0.9), (6.9, 0.9), 9.0);
        let upper = early.unwrap_or_else(|| h.m.add_roof(&high).unwrap());
        for (roof, walls) in [(upper, &edge[..]), (roof, &[outside][..])] {
            let g = h.m.roof_geometry(roof).unwrap();
            for &w in walls {
                let ((a, b), top) = (h.axis(w), h.top(w).unwrap());
                for k in [0.1, 0.5, 0.9] {
                    let (at, under) = (ddc_geom::top::height_at(&top, (b - a).len() * k), g.underside_at(a + (b - a) * k, h.slab).unwrap());
                    assert!((at - under).abs() < 1e-3, "upper first {upper_first}, wall {w} at {k}: {at} m, its roof is at {under} m");
                }
            }
        }
    }
}

/// A facade under the roof of its house with a low flat roof of an annex ending at it: it goes up to
/// the high roof. Without the high roof over both of its sides the annex cuts it as before.
#[test]
fn a_facade_between_its_own_roof_and_a_flat_annex_goes_up_to_its_own() {
    let annex = [(2.0, -4.0), (8.0, -4.0), (8.0, 0.0), (2.0, 0.0)];
    for annex_first in [false, true] {
        let mut h = house(0.3, 0.2);
        let mut high = h.spec(&SQUARE, &[1, 3], 35.0, 0.6);
        high.offset = 6.0;
        let mut low = h.spec(&annex, &[], 1.0, 0.0);
        low.offset = 2.8;
        let walls = h.ring(&SQUARE, 9.0);
        let specs = if annex_first { [&low, &high] } else { [&high, &low] };
        for spec in specs {
            h.m.add_roof(spec).unwrap();
        }
        let top = h.top(walls[0]).unwrap();
        for u in [1.0, 3.0, 5.0, 7.0, 9.0] {
            let at = ddc_geom::top::height_at(&top, u);
            assert!((5.5..6.1).contains(&at), "annex first {annex_first}, at {u}: {at} m");
        }
    }
}

/// In an opening of a sloped slab, a well or a hatch, a wall ends flush with the top of the slab, as
/// at a gap in a roof it runs through; under a roof it goes on across the opening. Edits beside it
/// change neither.
#[test]
fn a_wall_ends_flush_in_a_slab_opening_and_goes_on_across_a_roof_opening() {
    for slab in [true, false] {
        for wall_last in [false, true] {
            let what = format!("slab {slab}, wall last {wall_last}");
            let mut h = house(0.2, 0.2);
            let early = (!wall_last).then(|| h.wall((5.0, 0.0), (5.0, 8.0), 9.0));
            let host = if slab {
                crate::OpeningHost::Slab(sloped_slab(&mut h, &SQUARE, 3.0, 2.0))
            } else {
                crate::OpeningHost::Roof(h.roof(&SQUARE, &[1, 3], 35.0, 0.3))
            };
            opening_in(&mut h, host, (4.0, 3.0), (6.0, 5.0), false);
            let w = early.unwrap_or_else(|| h.wall((5.0, 0.0), (5.0, 8.0), 9.0));
            let top = h.top(w).unwrap();
            let at = |u: f64| ddc_geom::top::height_at(&top, u);
            assert!(at(1.0) < 7.0 && at(7.0) < 7.0, "{what}: {top:?}");
            if slab {
                // the top of the slab at x = 5 is 3 + 2 / 2, its underside 0.2 lower
                for (u, z) in [(1.0, 3.8), (2.9, 3.8), (3.1, 4.0), (4.9, 4.0), (5.1, 3.8), (7.0, 3.8)] {
                    assert!((at(u) - z).abs() < 1e-6, "{what}, at {u}: {top:?}");
                }
            } else {
                assert!((at(4.0) - 9.0).abs() > 1.0, "{what}: {top:?}");
            }
            h.wall((5.0, 1.5), (8.0, 1.5), 2.0);
            assert_eq!(h.top(w).unwrap(), top, "{what}, after a wall beside it");
        }
    }
}

/// A window above a wall top names the cause and by how much to lower it, and that much is enough.
#[test]
fn a_window_above_the_wall_top_says_why_and_how_far_to_lower_it() {
    for roof in [true, false] {
        let mut h = house(0.38, 0.2);
        let walls = h.ring(&SQUARE, 9.0);
        let id = h.m.add_opening(walls[0], &window(4.0, 1.0, 2.0, 5.0)).unwrap();
        assert!(h.m.opening_warnings().unwrap().is_empty());
        if roof {
            h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
        } else {
            h.m.set_wall_top_profile(walls[0], Some(&[(0.0, 2.7123), (10.0, 2.9)])).unwrap();
        }
        let told = h.m.opening_warnings().unwrap();
        assert_eq!((told.len(), told[0].table, told[0].id), (1, "opening", id), "roof {roof}");
        assert_eq!(told[0].message, cut_openings(&h)[0]);
        let a = crate::AboveTop::parse(&told[0].message).unwrap();
        assert_eq!((a.head, a.roof), (7.0, roof), "{}", told[0].message);
        let least = ddc_geom::top::min_height(&h.top(walls[0]).unwrap(), 4.0, 5.0);
        assert!(a.top <= least + 1e-9 && a.top > least - 1.001e-3, "{} for {least}", told[0].message);
        h.m.update_opening(id, &window(4.0, 1.0, 2.0, 5.0 - (a.head - a.top) + 2e-3)).unwrap();
        assert_eq!(h.m.opening_warnings().unwrap().len(), 1, "2 mm less is not enough");
        h.m.update_opening(id, &window(4.0, 1.0, 2.0, 5.0 - (a.head - a.top))).unwrap();
        assert!(h.m.opening_warnings().unwrap().is_empty(), "roof {roof}: {:?}", cut_openings(&h));
    }
}

/// The points of the bodies of a wall as the 3D view and the quantities have them.
fn body(h: &House, wall: i64) -> Vec<V3> {
    let parts = h.m.joined_parts("wall", wall).unwrap();
    parts.iter().flat_map(|(_, b)| b.polys.iter().flat_map(|p| p.pts.iter().copied())).collect()
}

fn volume(h: &House, wall: i64) -> f64 {
    h.m.sql().query_row("SELECT total(volume) FROM wall_qty WHERE wall=?1", [wall], |r| r.get(0)).unwrap()
}

/// A leaning wall goes up as it leans until it meets the roof there, not over its foot: along the
/// axis its top lies on the underside, no point of it comes out, whatever was drawn first.
#[test]
fn a_leaning_wall_ends_where_it_meets_the_roof() {
    for (form, open, slope) in [("gable", &[1, 3][..], 35.0), ("hip", &[], 25.0), ("shed", &[1, 2, 3], 15.0)] {
        for (deg, a, b) in [(12.0f64, (2.0, 2.0), (8.0, 2.0)), (-12.0, (2.0, 2.0), (8.0, 2.0)), (20.0, (5.0, 1.0), (5.0, 7.0)), (-8.0, (2.0, 2.0), (7.0, 6.0))] {
            let mut tops = vec![];
            for order in 0..3 {
                let case = format!("{form}, {deg} deg from {a:?}, order {order}");
                let mut h = house(0.3, 0.2);
                let early = (order == 0).then(|| h.roof(&SQUARE, open, slope, 0.5));
                let w = h.wall(a, b, 9.0);
                let lean = crate::Lean::new(deg.to_radians(), 1.0);
                if order < 2 {
                    h.m.set_wall_lean(w, lean).unwrap();
                }
                let roof = early.unwrap_or_else(|| h.roof(&SQUARE, open, slope, 0.5));
                if order == 2 {
                    let upright = h.rows();
                    h.m.set_wall_lean(w, lean).unwrap();
                    // under a gable or a shed roof the height is the same where a wall across the ridge leans to
                    assert!((a.0 == b.0 && form != "hip") || h.rows() != upright, "{case}: the lean moves the top line");
                    h.m.undo().unwrap();
                    assert_eq!(h.rows(), upright, "{case}: undone");
                    h.m.set_wall_lean(w, lean).unwrap();
                }
                let g = h.m.roof_geometry(roof).unwrap();
                let top = h.top(w).unwrap_or_else(|| panic!("{case}: no top"));
                let (p, q) = h.axis(w);
                let (len, dir) = ((q - p).len(), (q - p) * (1.0 / (q - p).len()));
                let out = v2(-dir.y, dir.x) * lean.angle.tan();
                for i in 1..40 {
                    let u = len * i as f64 / 40.0;
                    let z = ddc_geom::top::height_at(&top, u);
                    let under = g.underside_at(p + dir * u + out * z, h.slab).unwrap();
                    // a face of the wall may hold it lower by no more than it lies aside
                    assert!(z <= under + 1e-5 && z > under - 0.2, "{case} at {u}: {z} under {under}");
                }
                let points = body(&h, w);
                assert!(points.iter().any(|p| p.z > 3.0), "{case}: no body");
                for x in &points {
                    let skin = g.underside_at(v2(x.x, x.y), 0.0).unwrap();
                    assert!(x.z <= skin + 1e-5, "{case}: {x:?} comes out of the roof at {skin}");
                }
                let area: f64 = top.windows(2).map(|w| (w[1].0 - w[0].0) * (w[0].1 + w[1].1) / 2.0).sum();
                assert!((volume(&h, w) - 0.3 * area).abs() < 1e-6, "{case}: {} m3 for {area} m2", volume(&h, w));
                assert!(h.m.wall_warnings().unwrap().iter().all(|w| !w.message.contains("lean")), "{case}");
                tops.push(top);
            }
            assert!(tops.iter().all(|t| *t == tops[0]), "{form}, {deg}: {tops:?}");
        }
    }
}

/// A ring of leaning walls under a roof: at the corners the bodies go out further than the axes, and stay under it.
#[test]
fn a_leaning_ring_stays_under_its_roof_at_the_corners() {
    for (form, open) in [("gable", &[1, 3][..]), ("hip", &[])] {
        for deg in [-8.0f64, 8.0] {
            let mut h = house(0.3, 0.2);
            let walls = h.ring(&SQUARE, 6.0);
            for &w in &walls {
                h.m.set_wall_lean(w, crate::Lean::new(deg.to_radians(), 1.0)).unwrap();
            }
            let roof = h.roof(&SQUARE, open, 35.0, 1.5);
            let g = h.m.roof_geometry(roof).unwrap();
            for &w in &walls {
                assert!(h.top(w).is_some(), "{form}, {deg}: wall {w} has no top");
                for x in body(&h, w) {
                    let skin = g.underside_at(v2(x.x, x.y), 0.0).unwrap();
                    assert!(x.z <= skin + 1e-3, "{form}, {deg}: wall {w}, {x:?} comes out of the roof at {skin}");
                }
            }
        }
    }
}

/// A top line drawn by hand still keeps a wall upright: the lean is refused.
#[test]
fn a_wall_with_a_hand_made_top_does_not_lean() {
    let mut h = house(0.3, 0.2);
    let w = h.wall((0.0, 0.0), (6.0, 0.0), 4.0);
    h.m.set_wall_top_profile(w, Some(&[(0.0, 2.0), (6.0, 3.0)])).unwrap();
    assert!(h.m.set_wall_lean(w, crate::Lean::new(0.1, 1.0)).is_err());
}

/// In an older file a leaning wall stands through its roof: it is cut with its own edit or the roof's, not
/// when a slab, a level or another wall changes.
#[test]
fn an_older_leaning_wall_changes_only_with_its_own_edit() {
    let mut h = house(0.3, 0.2);
    let (w, other) = (h.wall((2.0, 2.0), (8.0, 2.0), 9.0), h.wall((2.0, 6.0), (8.0, 6.0), 2.0));
    h.m.set_wall_lean(w, crate::Lean::new(0.2, 1.0)).unwrap();
    let roof = h.roof(&SQUARE, &[1, 3], 35.0, 0.3);
    assert!(h.top(w).is_some());
    h.m.sql().execute("UPDATE wall SET top_profile=NULL, top_core=NULL, top_roof=NULL, top_auto=0 WHERE id=?1", [w]).unwrap();
    let old = h.rows();
    let far = [(30.0, 0.0), (36.0, 0.0), (36.0, 5.0), (30.0, 5.0)];
    sloped_slab(&mut h, &far, 3.0, 0.0);
    h.roof(&far, &[1, 3], 35.0, 0.3);
    h.wall((8.0, 2.0), (8.0, 6.0), 2.0);
    h.m.move_elements(&[crate::modify::Target::Wall(other)], (0.0, 0.1)).unwrap();
    assert_eq!(h.rows()[0], old[0]);
    let spec = h.spec(&SQUARE, &[1, 3], 36.0, 0.3);
    h.m.update_roof(roof, &spec).unwrap();
    assert!(h.top(w).is_some(), "its roof is edited");
    h.m.undo().unwrap();
    assert_eq!(h.rows()[0], old[0]);
    h.m.set_wall_axis(w, (2.0, 2.1), (8.0, 2.1)).unwrap();
    assert!(h.top(w).is_some(), "the wall is edited");
}

/// Walls drawn far above the roof and leaning in: at the drawn height the ring would turn inside out, under
/// the roof its bodies are what the areas under their top lines say.
#[test]
fn a_leaning_ring_drawn_far_above_its_roof_is_joined_below_it() {
    let ring = [(0.0, 0.0), (6.0, 0.0), (6.0, 14.0), (0.0, 14.0)];
    let build = |height: f64| {
        let mut h = house(0.3, 0.2);
        let walls = h.ring(&ring, height);
        for &w in &walls {
            h.m.set_wall_lean(w, crate::Lean::new(20f64.to_radians(), 1.0)).unwrap();
        }
        let roof = h.roof(&ring, &[0, 2], 15.0, 0.3);
        (h, walls, roof)
    };
    let (low, high) = (build(4.5), build(9.0));
    let g = high.0.m.roof_geometry(high.2).unwrap();
    for (&a, &b) in low.1.iter().zip(&high.1) {
        let (v, u) = (volume(&low.0, a), volume(&high.0, b));
        assert!(v > 1.0 && (v - u).abs() < 1e-6 * v, "wall {b}: {u} m3 drawn 9 m high, {v} m3 drawn 4.5 m high");
        for x in body(&high.0, b) {
            let skin = g.underside_at(v2(x.x, x.y), 0.0).unwrap();
            assert!(x.z <= skin + 1e-3, "wall {b}: {x:?} comes out of the roof at {skin}");
        }
    }
}

/// A roof moved over the top of a leaning wall whose foot stands beside it ends the wall, as one drawn there.
#[test]
fn a_roof_moved_over_the_top_of_a_leaning_wall_ends_it() {
    let far: Vec<P> = SQUARE.iter().map(|p| (p.0, p.1 + 40.0)).collect();
    let mut tops = vec![];
    for moved in [false, true] {
        let mut h = house(0.3, 0.2);
        let w = h.wall((2.0, -0.8), (8.0, -0.8), 9.0);
        h.m.set_wall_lean(w, crate::Lean::new(20f64.to_radians(), 1.0)).unwrap();
        if moved {
            let roof = h.roof(&far, &[1, 3], 35.0, 0.0);
            assert_eq!(h.top(w), None);
            h.m.move_elements(&[crate::modify::Target::Roof(roof)], (0.0, -40.0)).unwrap();
        } else {
            h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
        }
        tops.push(h.top(w).expect("the wall meets the roof"));
    }
    assert!(tops[0].len() == tops[1].len() && tops[0].iter().zip(&tops[1]).all(|(p, q)| (p.0 - q.0).abs() < 1e-6 && (p.1 - q.1).abs() < 1e-6), "{tops:?}");
}

/// The glass facade of a high building keeps its height beside a lean-to roof, and glass side walls show
/// such a building as well as solid ones; the same glass under its own roof is cut.
#[test]
fn a_glass_facade_keeps_its_height_beside_a_lean_to_roof() {
    let low = [(1.0, -3.0), (9.0, -3.0), (9.0, 0.0), (1.0, 0.0)];
    for (front, sides) in [(true, false), (true, true), (false, true)] {
        for roof_at in 0..3 {
            let case = format!("glass front {front}, glass sides {sides}, roof at {roof_at}");
            let mut h = house(0.38, 0.2);
            let put = |h: &mut House, glass: bool, k: usize| {
                let (a, b) = (SQUARE[k], SQUARE[(k + 1) % 4]);
                if glass { curtain(h, a, b, 9.0) } else { h.wall(a, b, 9.0) }
            };
            if roof_at == 0 {
                h.roof(&low, &[1, 2, 3], 15.0, 0.0);
            }
            let first = put(&mut h, front, 0);
            if roof_at == 1 {
                h.roof(&low, &[1, 2, 3], 15.0, 0.0);
            }
            for k in 1..4 {
                put(&mut h, sides, k);
            }
            if roof_at == 2 {
                h.roof(&low, &[1, 2, 3], 15.0, 0.0);
            }
            if front {
                assert!(h.m.curtain_layout(first).unwrap().spec.top.is_empty(), "{case}");
            } else {
                assert_eq!(h.top(first), None, "{case}");
            }
        }
    }
}

/// A canopy that goes out less than a metre is beside the facade as a deeper one is.
#[test]
fn a_facade_keeps_its_height_over_a_shallow_canopy() {
    for deep in [0.4, 0.7, 1.0, 1.5] {
        let mut h = house(0.38, 0.2);
        let walls = h.ring(&SQUARE, 9.0);
        h.roof(&[(1.0, -deep), (9.0, -deep), (9.0, 0.0), (1.0, 0.0)], &[1, 2, 3], 15.0, 0.0);
        assert_eq!(h.top(walls[0]), None, "{deep} m");
    }
}

/// Side walls raised to the height of the facade show the building as ones drawn so.
#[test]
fn a_facade_gets_its_height_back_when_the_side_walls_are_raised() {
    let mut h = house(0.38, 0.2);
    let front = h.wall(SQUARE[0], SQUARE[1], 9.0);
    let sides: Vec<i64> = (1..4).map(|k| h.wall(SQUARE[k], SQUARE[(k + 1) % 4], 3.0)).collect();
    h.roof(&[(0.0, -3.0), (10.0, -3.0), (10.0, 0.0), (0.0, 0.0)], &[1, 2, 3], 15.0, 0.0);
    assert!(h.top(front).is_some(), "nothing shows a building yet");
    for (w, k) in sides.into_iter().zip(1..4) {
        let spec = WallSpec { a: SQUARE[k], b: SQUARE[(k + 1) % 4], level: h.level, base_offset: 0.0, height: 9.0, wall_type: h.wall_type, offset0: None };
        h.m.apply_edits(&[crate::Edit::Wall { id: w, spec, bulge: 0.0 }]).unwrap();
    }
    assert_eq!(h.top(front), None);
}

/// Walls on the four edges of `ring` with their faces at `offset0`, and a slab far away, whose
/// drawing makes every wall top be looked at again.
fn ring_off(h: &mut House, ring: &[P], height: f64, offset0: Option<f64>) -> Vec<i64> {
    (0..4)
        .map(|i| {
            let spec = WallSpec { a: ring[i], b: ring[(i + 1) % 4], level: h.level, base_offset: 0.0, height, wall_type: h.wall_type, offset0 };
            h.m.add_wall(&spec).unwrap()
        })
        .collect()
}

fn edit_far_away(h: &mut House) {
    let outer = vec![(50.0, 50.0), (52.0, 50.0), (52.0, 52.0), (50.0, 52.0)];
    let spec = crate::SlabSpec { level: h.level, slab_type: h.slab_type, offset: 0.0, outer, holes: vec![] };
    h.m.add_slab(&spec).unwrap();
}

#[test]
fn a_2_1_3_top_of_a_parapet_stays_through_a_far_edit() {
    for offset0 in [None, Some(0.0)] {
        let mut h = house(0.38, 0.2);
        crate::roof_auto::OLDER.set(true);
        crate::roof_auto::AXIS_TOPS.set(true);
        let walls = ring_off(&mut h, &SQUARE, 4.0, offset0);
        flat_roof(&mut h, &SQUARE);
        crate::roof_auto::OLDER.set(false);
        crate::roof_auto::AXIS_TOPS.set(false);
        let before = h.rows();
        assert!(walls.iter().any(|&w| h.top(w).is_some()), "{offset0:?}: {before:?}");
        edit_far_away(&mut h);
        assert_eq!(h.rows(), before, "{offset0:?}");
    }
}

#[test]
fn a_2_1_3_top_of_a_wall_beside_a_roof_stays_through_a_far_edit() {
    for (out_by, offset0) in [(0.19, None), (0.38, Some(0.0))] {
        let mut h = house(0.38, 0.2);
        crate::roof_auto::AXIS_TOPS.set(true);
        let walls = ring_off(&mut h, &out(&SQUARE, out_by), 9.0, offset0);
        h.roof(&SQUARE, &[1, 3], 35.0, 0.0);
        crate::roof_auto::AXIS_TOPS.set(false);
        let before = h.rows();
        assert!(walls.iter().all(|&w| h.top(w).is_some()), "{offset0:?}: {before:?}");
        edit_far_away(&mut h);
        assert_eq!(h.rows(), before, "{offset0:?}");
    }
}
