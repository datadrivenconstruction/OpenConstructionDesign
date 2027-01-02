// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::views::tests::room_6x4;
use crate::{LayerSpec, OpeningSpec, PlanViewSpec, ViewPrim, WallSpec};

fn values(m: &Model, lv: i64) -> Vec<(i32, f64)> {
    let mut v: Vec<(i32, f64)> = m
        .dims(lv)
        .unwrap()
        .iter()
        .map(|a| (a.spec.tier, (a.geom.value() * 1e9).round() / 1e9))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    v
}

fn wall_ids(m: &Model, lv: i64) -> Vec<i64> {
    let mut st = m
        .sql()
        .prepare("SELECT id FROM wall WHERE level=?1 ORDER BY id")
        .unwrap();
    st.query_map([lv], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn opening_ids(m: &Model) -> Vec<i64> {
    let mut st = m
        .sql()
        .prepare("SELECT id FROM opening ORDER BY id")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn spec(lv: i64, kind: DimKind, refs: Vec<DimRef>) -> DimSpec {
    DimSpec {
        level: lv,
        kind,
        refs,
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 0.0,
        tier: -1,
        auto: false,
    }
}

#[test]
fn auto_rect_chains_exact_and_replace_undo() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let ids = m.auto_dimension(lv).unwrap();
    assert_eq!(ids.len(), 10);
    // tier 0: door 1.0|0.9|4.1 (south), window 2.5|1.5|2.0 (north), west/east overall 4 (no openings);
    // tier 1: south/north overall 6
    let want = vec![
        (0, 0.9),
        (0, 1.0),
        (0, 1.5),
        (0, 2.0),
        (0, 2.5),
        (0, 4.0),
        (0, 4.0),
        (0, 4.1),
        (1, 6.0),
        (1, 6.0),
    ];
    assert_eq!(values(&m, lv), want);
    // all south/north dims sit on the exterior face line (y = 0 / y = 4)
    for a in m.dims(lv).unwrap() {
        let DimGeom::Linear(l) = a.geom else { panic!() };
        let on = [l.base.y, l.base.x]
            .iter()
            .any(|&c| [0.0, 4.0, 6.0].contains(&c));
        assert!(on, "{l:?}");
        assert!(l.n.x.abs() + l.n.y.abs() == 1.0);
    }
    let v = m
        .plan_view(&PlanViewSpec {
            level: lv,
            cut_height: 1.2,
            grids: vec![],
        })
        .unwrap();
    assert_eq!(v.count(|p| matches!(p, ViewPrim::Annot { .. })), 10);
    assert_eq!(v.count(|p| matches!(p, ViewPrim::Dim { .. })), 0);
    // second run replaces, undo restores the first set
    let again = m.auto_dimension(lv).unwrap();
    assert_eq!(again.len(), 10);
    assert_eq!(m.dims(lv).unwrap().len(), 10);
    m.undo().unwrap();
    let first: Vec<i64> = m.dims(lv).unwrap().iter().map(|a| a.id).collect();
    assert_eq!(first, ids);
    m.undo().unwrap();
    assert!(m.dims(lv).unwrap().is_empty());
}

#[test]
fn associative_update_orphan_and_undo() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    m.auto_dimension(lv).unwrap();
    let door = opening_ids(&m)[0];
    m.update_opening(
        door,
        &OpeningSpec {
            along: 2.0,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
            kind: "door".into(),
        },
    )
    .unwrap();
    let t0: Vec<f64> = values(&m, lv)
        .iter()
        .filter(|v| v.0 == 0)
        .map(|v| v.1)
        .collect();
    assert_eq!(t0, vec![0.9, 1.5, 2.0, 2.0, 2.5, 3.1, 4.0, 4.0]);
    m.delete_opening(door).unwrap();
    let orphans: Vec<f64> = m
        .dims(lv)
        .unwrap()
        .iter()
        .filter(|a| a.orphan)
        .map(|a| (a.geom.value() * 1e9).round() / 1e9)
        .collect();
    // last known geometry kept
    assert_eq!(orphans, vec![3.1, 0.9, 2.0]);
    m.undo().unwrap();
    assert!(m.dims(lv).unwrap().iter().all(|a| !a.orphan));
    // wall move: overall south dimension follows
    let w = wall_ids(&m, lv);
    let d = m
        .add_dim(&spec(
            lv,
            DimKind::Linear,
            vec![
                DimRef::WallEnd {
                    wall: w[0],
                    face: 0,
                    end: 0,
                },
                DimRef::WallEnd {
                    wall: w[0],
                    face: 0,
                    end: 1,
                },
            ],
        ))
        .unwrap();
    let val = |m: &Model| {
        m.dims(lv)
            .unwrap()
            .into_iter()
            .find(|a| a.id == d)
            .unwrap()
            .geom
            .value()
    };
    assert_eq!(val(&m), 6.0);
    m.set_wall_axis(w[0], (0.0, 0.0), (8.0, 0.0)).unwrap();
    assert_eq!(val(&m), 8.0);
    m.undo().unwrap();
    assert_eq!(val(&m), 6.0);
    m.delete_dim(d).unwrap();
    assert!(m.dims(lv).unwrap().iter().all(|a| a.id != d));
    m.undo().unwrap();
    assert_eq!(val(&m), 6.0);
}

#[test]
fn a_corner_angle_does_not_depend_on_how_the_walls_were_drawn() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let wt: i64 = m
        .sql()
        .query_row("SELECT wtype FROM wall LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let corner = (20.0, 0.0);
    let ends = [(25.0, 0.0), (20.0 - 5.0 * 30.0_f64.to_radians().cos(), 2.5)];
    for turn in 0..4 {
        let ids: Vec<i64> = (0..2)
            .map(|k| {
                let (a, b) = if turn & (1 << k) == 0 {
                    (corner, ends[k])
                } else {
                    (ends[k], corner)
                };
                m.add_wall(&WallSpec {
                    a,
                    b,
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: wt,
                    offset0: None,
                })
                .unwrap()
            })
            .collect();
        let refs = ids.iter().map(|&wall| DimRef::AxisLine { wall }).collect();
        let id = m.add_dim(&spec(lv, DimKind::Angular, refs)).unwrap();
        let found = m.dims(lv).unwrap().into_iter().find(|d| d.id == id).unwrap();
        let DimGeom::Angular { value, .. } = found.geom else {
            panic!("an angle");
        };
        assert!((value - 150.0).abs() < 1e-6, "draw order {turn}: {value}");
        for wall in ids {
            m.delete_wall(wall).unwrap();
        }
    }
}

#[test]
fn manual_kinds_exact() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let w = wall_ids(&m, lv);
    let wt: i64 = m
        .sql()
        .query_row("SELECT wtype FROM wall LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let diag = m
        .add_wall(&WallSpec {
            a: (10.0, 0.0),
            b: (13.0, 4.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: Some(0.0),
        })
        .unwrap();
    let lin = m
        .add_dim(&spec(
            lv,
            DimKind::Linear,
            vec![
                DimRef::AxisEnd { wall: diag, end: 0 },
                DimRef::AxisEnd { wall: diag, end: 1 },
            ],
        ))
        .unwrap();
    let mut horiz = spec(
        lv,
        DimKind::Linear,
        vec![
            DimRef::AxisEnd { wall: diag, end: 0 },
            DimRef::AxisEnd { wall: diag, end: 1 },
        ],
    );
    horiz.dir = (1.0, 0.0);
    let hz = m.add_dim(&horiz).unwrap();
    let ang = m
        .add_dim(&spec(
            lv,
            DimKind::Angular,
            vec![
                DimRef::AxisLine { wall: w[0] },
                DimRef::AxisLine { wall: diag },
            ],
        ))
        .unwrap();
    let spot = m
        .add_dim(&spec(
            lv,
            DimKind::Spot,
            vec![
                DimRef::WallLevel {
                    wall: w[0],
                    top: true,
                },
                DimRef::Point((3.0, -1.0)),
            ],
        ))
        .unwrap();
    let g = |m: &Model, id| {
        m.dims(lv)
            .unwrap()
            .into_iter()
            .find(|a| a.id == id)
            .unwrap()
            .geom
    };
    assert_eq!(g(&m, lin).value(), 5.0);
    assert_eq!(g(&m, hz).value(), 3.0);
    let DimGeom::Angular {
        center,
        a0,
        a1,
        value,
        ..
    } = g(&m, ang)
    else {
        panic!()
    };
    assert_eq!(center, (10.0, 0.0));
    assert_eq!((a0, a1), (0.0, 53.130102354));
    assert!((value - 53.130102354).abs() < 1e-12);
    assert_eq!(g(&m, spot).value(), 3.0);
    m.update_level(lv, "L1", 3.5).unwrap();
    assert_eq!(g(&m, spot).value(), 6.5);
    // references to a missing wall are refused at creation
    let bad = spec(
        lv,
        DimKind::Linear,
        vec![
            DimRef::AxisEnd { wall: 999, end: 0 },
            DimRef::Point((0.0, 0.0)),
        ],
    );
    assert!(m.add_dim(&bad).is_err());
    let bad = spec(lv, DimKind::Radial, vec![DimRef::AxisLine { wall: w[0] }]);
    assert!(m.add_dim(&bad).is_err());
}

/// Semicircle R = 5 (axis = exterior face) plus a straight chord wall; a 1.0 door at 7.0 along the arc.
#[test]
fn auto_arc_wall_lengths_and_radius() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m
        .add_wall_type(
            "W",
            &[LayerSpec {
                material: "Brick".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let ws = |a, b| WallSpec {
        a,
        b,
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: Some(0.0),
    };
    let arc = m.add_arc_wall(&ws((5.0, 0.0), (-5.0, 0.0)), 1.0).unwrap();
    m.add_wall(&ws((-5.0, 0.0), (5.0, 0.0))).unwrap();
    m.add_opening(
        arc,
        &OpeningSpec {
            along: 7.0,
            width: 1.0,
            sill: 0.0,
            height: 2.1,
            kind: "door".into(),
        },
    )
    .unwrap();
    let ids = m.auto_dimension(lv).unwrap();
    assert_eq!(ids.len(), 6);
    let pi5 = (5.0 * std::f64::consts::PI * 1e9).round() / 1e9;
    let r = |x: f64| (x * 1e9).round() / 1e9;
    assert_eq!(
        values(&m, lv),
        vec![
            (-1, 5.0),
            (0, 1.0),
            (0, 7.0),
            (0, r(5.0 * std::f64::consts::PI - 8.0)),
            (0, 10.0),
            (1, pi5)
        ]
    );
    let rad = m
        .dims(lv)
        .unwrap()
        .into_iter()
        .find(|a| a.spec.kind == DimKind::Radial)
        .unwrap();
    let DimGeom::Radial {
        center,
        radius,
        angle,
    } = rad.geom
    else {
        panic!()
    };
    assert_eq!(
        (r(center.0), r(center.1), radius, r(angle)),
        (0.0, 0.0, 5.0, 90.0)
    );
    // bulge change: radius follows (half-sweep 60°, chord 10 → R = 5/sin 60°)
    m.set_wall_bulge(arc, (std::f64::consts::PI / 6.0).tan())
        .unwrap();
    let rad = m
        .dims(lv)
        .unwrap()
        .into_iter()
        .find(|a| a.spec.kind == DimKind::Radial)
        .unwrap();
    assert!((rad.geom.value() - 5.0 / (std::f64::consts::PI / 3.0).sin()).abs() < 1e-9);
}

#[test]
fn schema_11_file_gains_dim_tables() {
    let dir = std::env::temp_dir().join(format!("ddc_dim_mig_{}.ddc", std::process::id()));
    let p = dir.to_str().unwrap().to_string();
    let _ = std::fs::remove_file(&p);
    {
        let m = Model::open(&p).unwrap();
        m.sql().execute_batch("DROP TABLE dim; DROP TABLE dim_geo; UPDATE meta SET value=11 WHERE key='schema_version';").unwrap();
    }
    let mut m = Model::open(&p).unwrap();
    assert_eq!(m.schema_version().unwrap(), crate::schema::VERSION);
    let lv = m.add_level("L1", 0.0).unwrap();
    assert!(m.auto_dimension(lv).unwrap().is_empty());
    drop(m);
    for s in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{p}{s}"));
    }
}

/// A frame-only level (grid, no walls) still gets its axis chains: bay to bay and first to last.
#[test]
fn frame_only_level_gets_grid_axis_chains() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let bay = 5.8674;
    for i in 0..7 {
        let x = bay * i as f64;
        m.add_grid(&crate::GridSpec::line(&format!("{}", i + 1), (x, -2.0), (x, 20.0))).unwrap();
    }
    for (k, y) in [("A", 0.0), ("B", 9.0), ("C", 18.0)] {
        m.add_grid(&crate::GridSpec::line(k, (-2.0, y), (bay * 6.0 + 2.0, y))).unwrap();
    }
    let v = m.plan_view(&PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] }).unwrap();
    let south: Vec<f64> = v
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Dim { side: crate::views::Side::South, chain: 1, value, .. } => Some(*value),
            _ => None,
        })
        .collect();
    assert_eq!(south.len(), 6, "{south:?}");
    assert!(south.iter().all(|d| (d - bay).abs() < 1e-9), "{south:?}");
    let west = v.count(|p| matches!(p, ViewPrim::Dim { side: crate::views::Side::West, chain: 1, .. }));
    assert_eq!(west, 2);
}

/// Auto dimensions of a frame-only level are the grid chains: bays, then first to last.
#[test]
fn auto_dimension_of_a_frame_only_level_chains_the_grid() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    for i in 0..4 {
        let x = 6.0 * i as f64;
        m.add_grid(&crate::GridSpec::line(&format!("{}", i + 1), (x, -2.0), (x, 8.0))).unwrap();
    }
    for (k, y) in [("A", 0.0), ("B", 6.0)] {
        m.add_grid(&crate::GridSpec::line(k, (-2.0, y), (20.0, y))).unwrap();
    }
    let ids = m.auto_dimension(lv).unwrap();
    assert_eq!(ids.len(), 3 + 1 + 1, "three bays, the span, one bay across");
    assert_eq!(values(&m, lv), vec![(1, 6.0), (1, 6.0), (1, 6.0), (1, 6.0), (2, 18.0)]);
}

/// Four axes 6 m apart and two across, turned by 30 degrees; a level without walls.
fn turned_frame() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let at = |x: f64, y: f64| crate::views_axes::turned((x, y), 30f64.to_radians());
    for i in 0..4 {
        let x = 6.0 * i as f64;
        m.add_grid(&crate::GridSpec::line(&format!("{}", i + 1), at(x, -2.0), at(x, 8.0))).unwrap();
    }
    for (k, y) in [("A", 0.0), ("B", 6.0)] {
        m.add_grid(&crate::GridSpec::line(k, at(-2.0, y), at(20.0, y))).unwrap();
    }
    (m, lv)
}

#[test]
fn a_frame_on_a_turned_grid_gets_its_axis_chains() {
    let (m, lv) = turned_frame();
    let v = m.plan_view(&PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] }).unwrap();
    let mut bays = 0;
    for p in &v.prims {
        let ViewPrim::Dim { chain: 1, a, b, value, .. } = p else { continue };
        bays += 1;
        assert!((value - 6.0).abs() < 1e-6 && ((b.0 - a.0).hypot(b.1 - a.1) - 6.0).abs() < 1e-6, "{a:?} {b:?} {value}");
    }
    assert_eq!(bays, 8, "three bays on two sides, one bay on the other two");
}

/// The bays of a turned grid, then those of a wing that stands at another angle.
#[test]
fn auto_dimension_measures_a_turned_grid_and_its_wing_along_their_axes() {
    let (mut m, lv) = turned_frame();
    let at = |x: f64, y: f64| crate::views_axes::turned((x, y), 50f64.to_radians());
    for (k, x) in [("11", 40.0), ("12", 45.0)] {
        m.add_grid(&crate::GridSpec::line(k, at(x, 0.0), at(x, 10.0))).unwrap();
    }
    m.auto_dimension(lv).unwrap();
    let got = values(&m, lv);
    let want = [(1, 5.0), (1, 6.0), (1, 6.0), (1, 6.0), (1, 6.0), (2, 18.0)];
    assert_eq!(got.len(), want.len(), "{got:?}");
    assert!(got.iter().zip(want).all(|(g, w)| g.0 == w.0 && (g.1 - w.1).abs() < 1e-6), "{got:?}");
}

#[test]
fn a_partition_door_is_dimensioned_beside_the_facades() {
    let (mut m, lv) = room_6x4(&[("concrete", 0.2)]);
    let wt: i64 = m.sql().query_row("SELECT MIN(id) FROM wall_type", [], |r| r.get(0)).unwrap();
    let part = m
        .add_wall(&WallSpec { a: (3.0, 0.2), b: (3.0, 3.8), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    let door = m.add_opening(part, &OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }).unwrap();
    m.auto_dimension(lv).unwrap();
    assert!(!m.dimension_loose_openings(lv).unwrap().is_empty());
    let held = m.dims(lv).unwrap().iter().any(|d| d.spec.refs.iter().any(|r| matches!(r, DimRef::OpeningEdge { opening, .. } if *opening == door)));
    assert!(held);
    // nothing is left, so nothing is added again
    assert!(m.dimension_loose_openings(lv).unwrap().is_empty());
}

/// Refs of the linear dimensions at the openings `of`, sorted: a chain without doubles.
fn at_openings(m: &Model, lv: i64, of: &[i64]) -> Vec<String> {
    let at = |d: &Annot| d.spec.refs.iter().any(|r| matches!(r, DimRef::OpeningEdge { opening, .. } if of.contains(opening)));
    let mut v: Vec<String> = m.dims(lv).unwrap().iter().filter(|d| at(d)).map(|d| refs_text(&d.spec.refs)).collect();
    v.sort();
    v
}

/// A draft holds the figures back: the chain round the facade counts for its door all the same.
#[test]
fn held_figures_leave_a_facade_door_dimensioned_once() {
    let (mut m, lv) = room_6x4(&[("concrete", 0.2)]);
    let door: i64 = m.sql().query_row("SELECT id FROM opening WHERE kind='door'", [], |r| r.get(0)).unwrap();
    let loose = m
        .with_derived_held(|m| {
            m.auto_dimension(lv)?;
            m.dimension_loose_openings(lv)
        })
        .unwrap();
    assert!(loose.is_empty(), "{loose:?}");
    assert!(!at_openings(&m, lv, &[door]).is_empty());
}

#[test]
fn a_second_door_in_a_partition_renews_its_chain() {
    let door = |along: f64| OpeningSpec { along, width: 0.6, sill: 0.0, height: 2.1, kind: "door".into() };
    let start = || {
        let (mut m, lv) = room_6x4(&[("concrete", 0.2)]);
        let wt: i64 = m.sql().query_row("SELECT MIN(id) FROM wall_type", [], |r| r.get(0)).unwrap();
        let part = m
            .add_wall(&WallSpec { a: (3.0, 0.2), b: (3.0, 3.8), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
            .unwrap();
        let one = m.add_opening(part, &door(0.5)).unwrap();
        (m, lv, part, one)
    };
    let dims = |m: &mut Model, lv: i64| {
        m.auto_dimension(lv).unwrap();
        m.dimension_loose_openings(lv).unwrap()
    };
    let (mut m, lv, part, one) = start();
    dims(&mut m, lv);
    let two = m.add_opening(part, &door(2.0)).unwrap();
    dims(&mut m, lv);
    let (mut fresh, flv, fpart, fone) = start();
    let ftwo = fresh.add_opening(fpart, &door(2.0)).unwrap();
    dims(&mut fresh, flv);
    assert_eq!((one, two), (fone, ftwo));
    let whole = at_openings(&fresh, flv, &[one, two]);
    assert!(whole.len() >= 4, "{whole:?}");
    assert_eq!(at_openings(&m, lv, &[one, two]), whole, "the chain of the first door alone is gone");
    assert!(dims(&mut m, lv).is_empty(), "a repeat changes nothing");

    // edited by hand: it stays as it is, and its neighbours stay beside it
    let d = m.dims(lv).unwrap().into_iter().find(|d| d.spec.refs.iter().any(|r| matches!(r, DimRef::OpeningEdge { opening, .. } if *opening == two))).unwrap();
    m.update_dim(d.id, &DimSpec { offset: d.spec.offset + 0.5, ..d.spec.clone() }).unwrap();
    assert!(dims(&mut m, lv).is_empty());
    let kept = m.dims(lv).unwrap().into_iter().find(|x| x.id == d.id).expect("the edited dimension");
    assert!((kept.spec.offset - d.spec.offset - 0.5).abs() < 1e-9);
    assert_eq!(at_openings(&m, lv, &[one, two]), whole);
    m.delete_opening(two).unwrap();
    dims(&mut m, lv);
    let left = at_openings(&m, lv, &[one]);
    assert!(left.windows(2).all(|w| w[0] != w[1]) && left.len() >= 2, "{left:?}");

    // a chain asked for with the wall selected, one piece of it edited by hand
    for edit in [false, true] {
        let (mut m, lv, part, one) = start();
        m.auto_dimension_walls(lv, &[part]).unwrap();
        let of_one = |d: &Annot| d.spec.refs.iter().take(2).all(|r| matches!(r, DimRef::OpeningEdge { opening, .. } if *opening == one));
        let width = m.dims(lv).unwrap().into_iter().find(of_one).expect("the width of the door");
        if edit {
            m.update_dim(width.id, &DimSpec { offset: width.spec.offset + 0.5, ..width.spec.clone() }).unwrap();
        }
        let two = m.add_opening(part, &door(2.0)).unwrap();
        dims(&mut m, lv);
        let now = at_openings(&m, lv, &[one, two]);
        assert!(now.windows(2).all(|w| w[0] != w[1]), "edited {edit}: a dimension twice {now:?}");
        assert!(whole.iter().all(|r| now.contains(r)), "edited {edit}: {now:?} of {whole:?}");
        assert_eq!(m.dims(lv).unwrap().iter().any(|d| d.id == width.id), edit, "only the edited one stays itself");
        assert!(dims(&mut m, lv).is_empty(), "edited {edit}");
    }
}

/// SQLite gives the number of a deleted last wall to the next one: what pointed at the deleted
/// wall does not point at the new one.
#[test]
fn a_dimension_and_an_issue_of_a_deleted_wall_do_not_take_the_next_wall_with_its_number() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let wt: i64 = m.sql().query_row("SELECT wtype FROM wall LIMIT 1", [], |r| r.get(0)).unwrap();
    let wall = |x: f64| WallSpec {
        a: (x, 0.0),
        b: (x + 3.0, 4.0),
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: Some(0.0),
    };
    let old = m.add_wall(&wall(10.0)).unwrap();
    let ends = vec![DimRef::AxisEnd { wall: old, end: 0 }, DimRef::AxisEnd { wall: old, end: 1 }];
    let dim = m.add_dim(&spec(lv, DimKind::Linear, ends.clone())).unwrap();
    let about = crate::Topic { elements: vec![crate::TopicElem::local("wall", old)], ..crate::Topic::new("Crack") };
    let issue = m.topic_add(&about).unwrap();
    let of = |m: &Model| m.dims(lv).unwrap().into_iter().find(|a| a.id == dim).unwrap();
    let held = m.topic_get(issue).unwrap().elements;

    m.delete_walls(&[old]).unwrap();
    assert!(of(&m).orphan);
    let new = m.add_wall(&wall(20.0)).unwrap();
    assert_eq!(new, old, "the number is given again: else the test says nothing");
    assert!(of(&m).orphan, "the dimension took the new wall");
    let now = m.topic_get(issue).unwrap().elements;
    assert!(now.iter().all(|e| e.table != "wall" || e.id != new), "the issue took the new wall: {now:?}");

    m.undo().unwrap();
    m.undo().unwrap();
    assert!(!of(&m).orphan);
    assert_eq!(of(&m).spec.refs, ends);
    assert_eq!(m.topic_get(issue).unwrap().elements, held);
}

#[test]
fn a_saved_3d_view_does_not_hide_the_next_wall_with_the_number_of_a_hidden_one() {
    let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
    let wt: i64 = m.sql().query_row("SELECT wtype FROM wall LIMIT 1", [], |r| r.get(0)).unwrap();
    let wall = WallSpec {
        a: (10.0, 0.0),
        b: (13.0, 4.0),
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: Some(0.0),
    };
    let last = m.add_wall(&wall).unwrap();
    let spec = crate::View3dSpec { name: "V".into(), hidden: vec![("wall".into(), last)], ..Default::default() };
    let view = m.add_view3d(&spec).unwrap();
    m.delete_walls(&[last]).unwrap();
    assert_eq!(m.add_wall(&wall).unwrap(), last);
    assert!(m.view3d(view).unwrap().hidden.is_empty());
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(m.view3d(view).unwrap().hidden, spec.hidden);
}

#[test]
fn an_unreadable_saved_3d_view_does_not_stop_a_deletion() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let view = m.add_view3d(&crate::View3dSpec { name: "V".into(), ..Default::default() }).unwrap();
    m.sql().execute("UPDATE prop SET value='{' WHERE kind='view3d' AND ref=?1", [view]).unwrap();
    let wall: i64 = m.sql().query_row("SELECT id FROM wall LIMIT 1", [], |r| r.get(0)).unwrap();
    m.delete_walls(&[wall]).unwrap();
    let kept: String = m
        .sql()
        .query_row("SELECT value FROM prop WHERE kind='view3d' AND ref=?1", [view], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, "{");
}
