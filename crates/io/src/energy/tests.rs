// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_model::{LayerSpec, MaterialSpec, OpeningSpec, ProjectInfo, RoomSpec, SlabSpec, WallSpec, ZoneSpec};

fn mat(m: &mut Model, name: &str, k: f64) {
    m.add_material(&MaterialSpec {
        name: name.into(),
        color: None,
        hatch: "none".into(),
        // test numbers
        density: Some(1000.0),
        conductivity: Some(k),
        specific_heat: Some(1000.0),
        note: String::new(),
    })
    .unwrap();
}

fn layer(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec { material: material.into(), thickness }
}

fn wall(level: i64, ty: i64, a: (f64, f64), b: (f64, f64)) -> WallSpec {
    WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None }
}

fn opening(m: &mut Model, w: i64, along: f64, width: f64, sill: f64, height: f64, kind: &str) {
    m.add_opening(w, &OpeningSpec { along, width, sill, height, kind: kind.into() }).unwrap();
}

/// TEST NUMBERS: the values of a project that names its own design numbers. They stand for
/// nothing; no export may use them unless the test gave them.
fn test_numbers(m: &mut Model) {
    for (key, v) in [
        (KEY_U_WALL, 0.4),
        (KEY_U_ROOF, 0.3),
        (KEY_U_FLOOR, 0.5),
        (KEY_U_WINDOW, 1.5),
        (KEY_U_DOOR, 2.0),
        (KEY_SHGC, 0.5),
    ] {
        m.set_prop("project", 0, key, Some((rusqlite::types::Value::Real(v), "test"))).unwrap();
    }
}

fn base(name: &str) -> Model {
    let mut m = base_bare(name);
    test_numbers(&mut m);
    m
}

/// A project with materials but no design numbers of its own.
fn base_bare(name: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    m.set_project_info(&ProjectInfo { name: name.into(), ..Default::default() }).unwrap();
    mat(&mut m, "Wool", 0.04);
    mat(&mut m, "Brick", 0.8);
    mat(&mut m, "Board", 0.25);
    mat(&mut m, "Concrete", 2.0);
    m
}

/// Two storeys of two rooms (8 x 6 m outside, a partition at x = 4), a slab on every level and a
/// third level that only carries the roof slab.
fn house() -> Model {
    let mut m = base("House");
    let ext = m.add_wall_type("ext", &[layer("Wool", 0.1), layer("Brick", 0.2)]).unwrap();
    let part = m.add_wall_type("part", &[layer("Board", 0.1)]).unwrap();
    let slab = m.add_slab_type("slab", &[layer("Concrete", 0.2)]).unwrap();
    let levels = [m.add_level("EG", 0.0).unwrap(), m.add_level("OG", 3.0).unwrap()];
    let dach = m.add_level("Dach", 5.7).unwrap();
    for (i, &lv) in levels.iter().enumerate() {
        let ws = m
            .add_walls(&[
                wall(lv, ext, (0.0, 0.0), (8.0, 0.0)),
                wall(lv, ext, (8.0, 0.0), (8.0, 6.0)),
                wall(lv, ext, (8.0, 6.0), (0.0, 6.0)),
                wall(lv, ext, (0.0, 6.0), (0.0, 0.0)),
                wall(lv, part, (4.0, 0.0), (4.0, 6.0)),
            ])
            .unwrap();
        opening(&mut m, ws[0], 1.0, 1.0, 0.9, 1.2, "window");
        opening(&mut m, ws[0], 5.0, 1.0, 0.9, 1.2, "window");
        opening(&mut m, ws[4], 1.0, 0.9, 0.0, 2.1, "door");
        for (k, p) in [(2.0, 3.0), (6.0, 3.0)].into_iter().enumerate() {
            m.add_room(&RoomSpec { level: lv, name: format!("Room {}", i * 2 + k + 1), number: format!("{}", i * 2 + k + 1), point: p, height: 2.7 })
                .unwrap();
        }
        m.add_slab(&SlabSpec { level: lv, slab_type: slab, offset: 0.0, outer: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)], holes: vec![] })
            .unwrap();
    }
    m.add_slab(&SlabSpec { level: dach, slab_type: slab, offset: 0.0, outer: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)], holes: vec![] })
        .unwrap();
    let rooms: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM room WHERE level=?1 ORDER BY id").unwrap();
        st.query_map([levels[0]], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    };
    m.add_zone(&ZoneSpec { name: "Wohnung".into(), rooms }).unwrap();
    m
}

/// Three offices in a row on one level, a window in each south wall.
fn office() -> Model {
    let mut m = base("Office");
    let ext = m.add_wall_type("ext", &[layer("Wool", 0.1), layer("Brick", 0.2)]).unwrap();
    let part = m.add_wall_type("part", &[layer("Board", 0.1)]).unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let ws = m
        .add_walls(&[
            wall(lv, ext, (0.0, 0.0), (12.0, 0.0)),
            wall(lv, ext, (12.0, 0.0), (12.0, 5.0)),
            wall(lv, ext, (12.0, 5.0), (0.0, 5.0)),
            wall(lv, ext, (0.0, 5.0), (0.0, 0.0)),
            wall(lv, part, (4.0, 0.0), (4.0, 5.0)),
            wall(lv, part, (8.0, 0.0), (8.0, 5.0)),
        ])
        .unwrap();
    for x in [1.5, 5.5, 9.5] {
        opening(&mut m, ws[0], x, 1.0, 0.9, 1.2, "window");
    }
    for (i, x) in [2.0, 6.0, 10.0].into_iter().enumerate() {
        m.add_room(&RoomSpec { level: lv, name: format!("Office {}", i + 1), number: format!("B{}", i + 1), point: (x, 2.5), height: 2.8 })
            .unwrap();
    }
    m
}

fn room_area(m: &Model) -> f64 {
    m.sql().query_row("SELECT SUM(area) FROM room_qty", [], |r| r.get(0)).unwrap()
}

fn count(e: &EnergyModel, k: SurfKind) -> usize {
    e.surfaces.iter().filter(|s| s.kind == k).count()
}

#[test]
fn an_empty_project_says_what_is_missing() {
    let m = Model::open(":memory:").unwrap();
    let e = build(&m).unwrap_err();
    assert!(e.contains("no room"), "{e}");
}

#[test]
fn the_house_has_its_spaces_surfaces_and_areas() {
    let m = house();
    let e = build(&m).unwrap();
    assert_eq!(e.spaces.len(), 4);
    assert_eq!(e.zones.len(), 3, "the project zone and one for each of the two upper rooms");
    assert!((e.spaces.iter().map(|s| s.area).sum::<f64>() - room_area(&m)).abs() < 1e-9);
    // per level: three outside edges of each room and the partition once
    assert_eq!(count(&e, SurfKind::ExteriorWall), 12);
    assert_eq!(count(&e, SurfKind::InteriorWall), 2);
    assert_eq!(count(&e, SurfKind::SlabOnGrade), 2);
    assert_eq!(count(&e, SurfKind::InteriorFloor), 2, "the upper rooms stand on the lower ones");
    assert_eq!(count(&e, SurfKind::Roof), 2);
    assert_eq!(e.surfaces.len(), 20);
    // 3.8 m x 2.7 m twice and 5.7 m x 2.7 m, for four rooms
    let walls = 2.0 * 2.0 * (3.8 + 5.7 + 3.8) * 2.7;
    assert!((e.area_of(SurfKind::ExteriorWall) - walls).abs() < 1e-6, "{}", e.area_of(SurfKind::ExteriorWall));
    let ground = 2.0 * 3.8 * 5.7;
    assert!((e.area_of(SurfKind::SlabOnGrade) - ground).abs() < 1e-6);
    assert!((e.area_of(SurfKind::InteriorFloor) - ground).abs() < 1e-6);
    assert!((e.area_of(SurfKind::Roof) - ground).abs() < 1e-6);
    // every horizontal surface faces the way its type says
    for s in &e.surfaces {
        let want = if s.kind.is_floor() { 180.0 } else if matches!(s.kind, SurfKind::Roof | SurfKind::Ceiling) { 0.0 } else { 90.0 };
        assert_eq!(s.tilt, want, "{}", s.source);
        assert!(s.area > 0.0);
    }
    let sum = e.summary();
    assert_eq!((sum.openings, sum.spaces), (6, 4));
    assert!((sum.window_area - 4.0 * 1.2).abs() < 1e-9);
}

#[test]
fn the_openings_sit_in_the_walls_they_belong_to() {
    let e = build(&house()).unwrap();
    for s in &e.surfaces {
        for o in &s.openings {
            // the window or door lies on the plane of its wall, inside its rectangle
            assert_eq!(o.poly.len(), 4);
            let (x0, y0) = (s.poly[1][0], s.poly[1][1]);
            let (x1, y1) = (s.poly[2][0], s.poly[2][1]);
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len = dx.hypot(dy);
            for p in &o.poly {
                let cross = ((p[0] - x0) * dy - (p[1] - y0) * dx).abs() / len;
                assert!(cross < 1e-9, "{} is off its wall", o.source);
                let along = ((p[0] - x0) * dx + (p[1] - y0) * dy) / len;
                assert!(along > -1e-9 && along < len + 1e-9);
                assert!(p[2] >= s.origin[2] - 1e-9 && p[2] <= s.origin[2] + s.height + 1e-9);
            }
            assert!(o.area <= s.area);
        }
    }
    let doors: Vec<_> = e.surfaces.iter().flat_map(|s| s.openings.iter().map(move |o| (s, o))).filter(|(_, o)| o.kind == OpeningKind::Door).collect();
    assert_eq!(doors.len(), 2);
    assert!(doors.iter().all(|(s, _)| s.kind == SurfKind::InteriorWall), "the doors are in the partitions");
}

#[test]
fn constructions_carry_the_layers_and_u_values_of_the_types() {
    let e = build(&house()).unwrap();
    // 0.1 / 0.04 + 0.2 / 0.8: the layers alone, no surface films
    for s in e.surfaces.iter().filter(|s| s.kind == SurfKind::ExteriorWall) {
        let c = &e.constructions[s.construction];
        assert_eq!(c.layers.len(), 2, "{}", c.name);
        assert!((c.u.unwrap() - 1.0 / 2.75).abs() < 1e-9);
        let (outer, inner) = (&e.materials[c.layers[0]], &e.materials[c.layers[1]]);
        let mut ks = [outer.conductivity.unwrap(), inner.conductivity.unwrap()];
        ks.sort_by(f64::total_cmp);
        assert_eq!(ks, [0.04, 0.8]);
    }
    let part = e.surfaces.iter().find(|s| s.kind == SurfKind::InteriorWall).unwrap();
    assert!((e.constructions[part.construction].u.unwrap() - 1.0 / (0.1 / 0.25)).abs() < 1e-9);
    // the floor is the slab of its level, the roof the slab of the third level
    let floor = e.surfaces.iter().find(|s| s.kind == SurfKind::SlabOnGrade).unwrap();
    assert!((e.constructions[floor.construction].u.unwrap() - 1.0 / (0.2 / 2.0)).abs() < 1e-9);
    let roof = e.surfaces.iter().find(|s| s.kind == SurfKind::Roof).unwrap();
    assert_eq!(roof.source.split(':').next(), Some("slab"));
    assert!((e.constructions[roof.construction].u.unwrap() - 1.0 / (0.2 / 2.0)).abs() < 1e-9);
    // the window and the door carry the numbers the test gave the project
    let win = e.constructions.iter().find(|c| c.kind == ConKind::Window).unwrap();
    assert_eq!((win.u, win.shgc), (Some(1.5), Some(0.5)));
    let door = e.constructions.iter().find(|c| c.kind == ConKind::Door).unwrap();
    assert_eq!(door.u, Some(2.0));
    assert!(e.warnings.iter().all(|w| !w.starts_with("no ")), "{:?}", e.warnings);
}

#[test]
fn the_office_row_is_a_slab_roof_and_partitions() {
    let m = office();
    let e = build(&m).unwrap();
    assert_eq!(e.spaces.len(), 3);
    assert_eq!(count(&e, SurfKind::SlabOnGrade), 3);
    assert_eq!(count(&e, SurfKind::Roof), 3);
    assert_eq!(count(&e, SurfKind::InteriorWall), 2);
    assert_eq!(count(&e, SurfKind::ExteriorWall), 8);
    assert_eq!(e.surfaces.len(), 16);
    assert!((e.area_of(SurfKind::SlabOnGrade) - room_area(&m)).abs() < 1e-9);
    assert!((e.area_of(SurfKind::Roof) - room_area(&m)).abs() < 1e-9);
    assert_eq!(e.summary().openings, 3);
    // a roof with no slab behind it has no type: it carries the project's number
    let roof = e.surfaces.iter().find(|s| s.kind == SurfKind::Roof).unwrap();
    assert!(e.constructions[roof.construction].default);
}

#[test]
fn gbxml_of_both_projects_is_consistent() {
    for (m, surfaces, openings) in [(house(), 20, 6), (office(), 16, 3)] {
        let (text, e) = export_gbxml(&m).unwrap();
        let f = gbxml::check(&text).unwrap();
        assert_eq!((f.surfaces, f.openings, f.spaces), (surfaces, openings, e.spaces.len()));
        assert_eq!(f.constructions, e.constructions.len());
        assert_eq!(f.materials, e.materials.len());
        assert!((f.space_area - room_area(&m)).abs() < 1e-3, "{} {}", f.space_area, room_area(&m));
        assert!(text.contains("version=\"7.03\""));
    }
}

#[test]
fn idf_of_both_projects_passes_the_schema_level_check() {
    // interior surfaces and doors between spaces are written for both sides
    for (m, surfaces, fens, zones, lists) in [(house(), 20 + 4, 6 + 2, 4, 1), (office(), 16 + 2, 3 + 0, 3, 0)] {
        let (text, _) = export_idf(&m).unwrap();
        let c = idf::check(&text).unwrap_or_else(|e| panic!("{e}\n{}", &text[..text.len().min(4000)]));
        assert_eq!(c["BuildingSurface:Detailed"], surfaces);
        assert_eq!(c["FenestrationSurface:Detailed"], fens);
        assert_eq!(c["Zone"], zones);
        assert_eq!(c.get("ZoneList").copied().unwrap_or(0), lists);
        assert_eq!(c["Version"], 1);
    }
}

#[test]
fn the_checks_refuse_what_the_formats_refuse() {
    let (idf_text, _) = export_idf(&office()).unwrap();
    assert!(idf::check(&idf_text.replace("Outdoors", "Outside")).is_err(), "unknown boundary condition");
    assert!(idf::check(&idf_text.replacen("BuildingSurface:Detailed", "BuildingSurface:Detaild", 1)).is_err(), "unknown class");
    let first = idf_text.find("Zone,").unwrap();
    let broken = format!("{}{}", &idf_text[..first], idf_text[first..].replacen("Office 1", "Nowhere", 1));
    assert!(idf::check(&broken).is_err(), "a zone that does not exist");
    let (g, _) = export_gbxml(&office()).unwrap();
    assert!(gbxml::check(&g.replace("constructionIdRef=\"con1\"", "constructionIdRef=\"con999\"")).is_err());
    assert!(gbxml::check(&g.replace("surfaceType=\"Roof\"", "surfaceType=\"Rooof\"")).is_err());
    assert!(gbxml::check(&g.replace("version=\"7.03\"", "version=\"7.02\"")).is_err());
}

#[test]
fn names_stay_unique_and_safe_in_both_formats() {
    let mut m = base("A, B; <C> & D");
    let ext = m.add_wall_type("ext", &[layer("Brick", 0.3)]).unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    m.add_walls(&[
        wall(lv, ext, (0.0, 0.0), (4.0, 0.0)),
        wall(lv, ext, (4.0, 0.0), (4.0, 4.0)),
        wall(lv, ext, (4.0, 4.0), (0.0, 4.0)),
        wall(lv, ext, (0.0, 4.0), (0.0, 0.0)),
    ])
    .unwrap();
    m.add_room(&RoomSpec { level: lv, name: "Küche, klein; \"A\"".into(), number: String::new(), point: (2.0, 2.0), height: 2.5 }).unwrap();
    let (text, e) = export_idf(&m).unwrap();
    assert!(idf::check(&text).is_ok(), "{:?}", idf::check(&text));
    assert!(!e.spaces[0].name.contains([',', ';', '"']), "{}", e.spaces[0].name);
    let (g, _) = export_gbxml(&m).unwrap();
    assert!(gbxml::check(&g).is_ok());
    assert!(g.contains("A, B; &lt;C&gt; &amp; D"), "the project name is escaped, not cut");
}

#[test]
fn number_text_has_no_exponent_and_no_negative_zero() {
    for (x, want) in [(0.0, "0"), (-0.0, "0"), (1.5, "1.5"), (1e-9, "0"), (-1e-9, "0"), (12345678.9, "12345678.9"), (2.0, "2"), (f64::NAN, "0")] {
        assert_eq!(gbxml::num(x), want);
    }
}

fn room_at(m: &mut Model, lv: i64, p: (f64, f64)) {
    m.add_room(&RoomSpec { level: lv, name: "R".into(), number: "1".into(), point: p, height: 2.7 }).unwrap();
}

fn both_formats_pass(e: &EnergyModel) {
    gbxml::check(&gbxml::write(e)).unwrap();
    idf::check(&idf::write(e)).unwrap();
}

/// The layers run outside first on whichever face of the wall the room is.
#[test]
fn the_layers_run_outside_first_whichever_way_the_wall_is_drawn() {
    let first_conductivity = |counter_clockwise: bool| {
        let mut m = base("Sides");
        let ext = m.add_wall_type("ext", &[layer("Wool", 0.1), layer("Brick", 0.2)]).unwrap();
        let lv = m.add_level("L0", 0.0).unwrap();
        let mut pts = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        if !counter_clockwise {
            pts.reverse();
        }
        let ws: Vec<WallSpec> = (0..4).map(|i| wall(lv, ext, pts[i], pts[(i + 1) % 4])).collect();
        m.add_walls(&ws).unwrap();
        room_at(&mut m, lv, (3.0, 2.0));
        let e = build(&m).unwrap();
        let w = e.surfaces.iter().find(|s| s.kind == SurfKind::ExteriorWall).unwrap();
        let c = &e.constructions[w.construction];
        assert_eq!(c.layers.len(), 2);
        assert!((c.u.unwrap() - 1.0 / 2.75).abs() < 1e-9, "the U-value does not depend on the side");
        e.materials[c.layers[0]].conductivity.unwrap()
    };
    // the first layer is on the right of the drawing direction: the outside of a counter-clockwise
    // room, the inside of a clockwise one
    assert_eq!(first_conductivity(true), 0.04);
    assert_eq!(first_conductivity(false), 0.8);
}

#[test]
fn a_curved_wall_is_written_in_segments_that_follow_the_arc() {
    let mut m = base("Arc");
    let ext = m.add_wall_type("ext", &[layer("Brick", 0.3)]).unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    m.add_walls(&[wall(lv, ext, (0.0, 0.0), (6.0, 0.0)), wall(lv, ext, (6.0, 0.0), (6.0, 4.0)), wall(lv, ext, (0.0, 4.0), (0.0, 0.0))])
        .unwrap();
    let arc = m.add_arc_wall(&wall(lv, ext, (6.0, 4.0), (0.0, 4.0)), 0.4).unwrap();
    room_at(&mut m, lv, (3.0, 2.0));
    let e = build(&m).unwrap();
    let on_arc: Vec<&Surface> = e.surfaces.iter().filter(|s| s.source == format!("wall:{arc}")).collect();
    assert!(on_arc.len() >= 3, "{} segments", on_arc.len());
    assert!(on_arc.iter().all(|s| s.kind == SurfKind::ExteriorWall && !e.constructions[s.construction].default));
    // the inner face: radius 3 / sin(2 atan 0.4) - 0.15 over 4 atan 0.4
    let (theta, r) = (4.0 * 0.4f64.atan(), 3.0 / (2.0 * 0.4f64.atan()).sin() - 0.15);
    let run: f64 = on_arc.iter().map(|s| s.width).sum();
    assert!(run <= r * theta + 1e-6 && run > 0.97 * r * theta, "{run} of {}", r * theta);
    assert!(!e.warnings.iter().any(|w| w.contains("no wall and no room")), "{:?}", e.warnings);
    both_formats_pass(&e);
}

#[test]
fn a_room_with_a_hole_has_a_floor_and_a_ceiling_with_the_hole_taken_out() {
    let mut m = base("Hole");
    let ext = m.add_wall_type("ext", &[layer("Brick", 0.3)]).unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let sq = |a: f64, b: f64| [(a, a), (b, a), (b, b), (a, b), (a, a)];
    let mut ws = vec![];
    for (a, b) in [(0.0, 8.0), (3.0, 5.0)] {
        let p = sq(a, b);
        ws.extend((0..4).map(|i| wall(lv, ext, p[i], p[i + 1])));
    }
    m.add_walls(&ws).unwrap();
    room_at(&mut m, lv, (1.0, 1.0));
    let e = build(&m).unwrap();
    assert_eq!(e.spaces.len(), 1);
    assert_eq!(e.spaces[0].holes.len(), 1);
    let net = e.spaces[0].area;
    for kind in [SurfKind::SlabOnGrade, SurfKind::Roof] {
        let s = e.surfaces.iter().find(|s| s.kind == kind).unwrap();
        assert!((s.area - net).abs() < 1e-6 * net, "{kind:?}: {} of {net}", s.area);
        assert!(s.poly.len() > 8, "outline and hole in one polygon");
    }
    // the walls run round the outline and round the hole, each stretch once
    let walls: Vec<&Surface> = e.surfaces.iter().filter(|s| s.kind.is_wall()).collect();
    let len = |r: &[(f64, f64)]| (0..r.len()).map(|i| (r[(i + 1) % r.len()].0 - r[i].0).hypot(r[(i + 1) % r.len()].1 - r[i].1)).sum::<f64>();
    let perimeter = len(&e.spaces[0].outline) + e.spaces[0].holes.iter().map(|h| len(h)).sum::<f64>();
    let run: f64 = walls.iter().map(|s| s.width).sum();
    let list: Vec<String> = walls.iter().map(|s| format!("{} {:.3} {:?}", s.source, s.width, s.poly[0])).collect();
    assert!((run - perimeter).abs() < 1e-6, "{run} of {perimeter}: {list:?}");
    // no two surfaces have the same polygon, and every wall is one stretch of one ring edge
    let mut keys: Vec<Vec<[i64; 3]>> = e
        .surfaces
        .iter()
        .map(|s| {
            let mut k: Vec<[i64; 3]> = s.poly.iter().map(|p| [(p[0] * 1e4).round() as i64, (p[1] * 1e4).round() as i64, (p[2] * 1e4).round() as i64]).collect();
            k.sort();
            k
        })
        .collect();
    keys.sort();
    let n = keys.len();
    keys.dedup();
    assert_eq!(keys.len(), n, "duplicate polygons: {list:?}");
    // the notches where the butt-jointed walls of the shaft meet are part of those walls: one
    // surface for each of the 8 walls, with the wall's own construction
    assert_eq!(walls.len(), 8, "{list:?}");
    assert!(walls.iter().all(|s| s.source.starts_with("wall:") && !e.constructions[s.construction].default), "{list:?}");
    assert!(e.warnings.iter().all(|w| !w.contains("no wall and no room")), "{:?}", e.warnings);
    both_formats_pass(&e);
}

#[test]
fn a_room_under_a_sloped_roof_gets_a_sloped_roof_surface() {
    let mut m = base("Pitch");
    let ext = m.add_wall_type("ext", &[layer("Brick", 0.3)]).unwrap();
    let tile = m.add_slab_type("tiles", &[layer("Concrete", 0.2)]).unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let dach = m.add_level("Dach", 3.0).unwrap();
    let ring = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let ws: Vec<WallSpec> = (0..4).map(|i| wall(lv, ext, ring[i], ring[(i + 1) % 4])).collect();
    m.add_walls(&ws).unwrap();
    room_at(&mut m, lv, (4.0, 3.0));
    m.add_roof(&ddc_model::RoofSpec {
        level: dach,
        slab_type: tile,
        offset: 0.0,
        overhang: 0.0,
        fascia: 0.0,
        kind: ddc_model::RoofKind::Arrow { ring, tail: (0.0, 3.0), head: (8.0, 3.0), rise: 2.0 },
    })
    .unwrap();
    let e = build(&m).unwrap();
    let roofs: Vec<&Surface> = e.surfaces.iter().filter(|s| s.kind == SurfKind::Roof).collect();
    assert!(!roofs.is_empty());
    let want = (2.0f64 / 8.0).atan().to_degrees();
    for r in &roofs {
        assert!((r.tilt - want).abs() < 0.5, "tilt {} for {want}", r.tilt);
        assert!((r.azimuth - 90.0).abs() < 1.0 || (r.azimuth - 270.0).abs() < 1.0, "falls east or west: {}", r.azimuth);
    }
    // seen from above the pieces cover the room once
    let plan: f64 = roofs.iter().map(|r| r.area * r.tilt.to_radians().cos()).sum();
    assert!((plan - e.spaces[0].area).abs() < 1e-3 * e.spaces[0].area, "{plan} of {}", e.spaces[0].area);
    assert!(e.warnings.iter().any(|w| w.contains("sloped roof")), "{:?}", e.warnings);
    both_formats_pass(&e);
}

/// Nothing is made up: without numbers the file says what is missing, element by element.
#[test]
fn a_project_without_numbers_says_what_is_missing_and_invents_none() {
    let mut m = base_bare("Bare");
    let ext = m.add_wall_type("ext", &[layer("Brick", 0.3)]).unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let ws: Vec<i64> = m
        .add_walls(&[
            wall(lv, ext, (0.0, 0.0), (6.0, 0.0)),
            wall(lv, ext, (6.0, 0.0), (6.0, 4.0)),
            wall(lv, ext, (6.0, 4.0), (0.0, 4.0)),
            wall(lv, ext, (0.0, 4.0), (0.0, 0.0)),
        ])
        .unwrap();
    opening(&mut m, ws[0], 2.0, 1.2, 0.9, 1.2, "window");
    opening(&mut m, ws[1], 1.0, 0.9, 0.0, 2.1, "door");
    room_at(&mut m, lv, (3.0, 2.0));
    let (text, e) = export_gbxml(&m).unwrap();
    gbxml::check(&text).unwrap();
    // a number is only there where the country's pack gives one; nothing else is filled in
    let pack = |keys: &[&str]| m.country_number(keys);
    let want = |c: &Construction| match c.kind {
        ConKind::Window => pack(&["envelope.u_window", "assembly.window.u_value"]),
        ConKind::Door => pack(&["envelope.u_door", "assembly.door.u_value"]),
        _ if c.name.starts_with("Floor") => pack(&["envelope.u_ground", "assembly.ground_floor.u_value"]),
        _ if c.name.starts_with("Roof") => pack(&["envelope.u_roof", "assembly.roof.u_value"]),
        _ => pack(&["envelope.u_wall", "assembly.exterior_wall.u_value"]),
    };
    for c in e.constructions.iter().filter(|c| c.default) {
        assert_eq!(c.u, want(c), "{} carries a number that is nobody's", c.name);
    }
    let said = |what: &str, who: &str| e.warnings.iter().any(|w| w.starts_with(&format!("no {what}")) && w.contains(who));
    for c in e.constructions.iter().filter(|c| c.default) {
        assert_eq!(said("U-value", &c.name), want(c).is_none(), "{}: {:?}", c.name, e.warnings);
    }
    assert!(!text.contains("<U-value") || e.constructions.iter().any(|c| c.u.is_some()));
    // EnergyPlus cannot read a file with holes in it: the error names what to enter
    let lacking = e.constructions.iter().any(|c| c.kind != ConKind::Air && (c.u.is_none() || (c.kind == ConKind::Window && c.shgc.is_none())));
    match export_idf(&m) {
        Err(err) => {
            assert!(lacking, "{err}");
            for c in e.constructions.iter().filter(|c| c.u.is_none()) {
                assert!(err.contains(&c.name), "{}: {err}", c.name);
            }
            assert!(err.contains("Energy."), "{err}");
        }
        Ok(_) => assert!(!lacking, "a file with holes in it"),
    }
    // the person enters the numbers (test numbers) and both files come
    test_numbers(&mut m);
    let (idf_text, e) = export_idf(&m).unwrap();
    idf::check(&idf_text).unwrap();
    assert!(e.warnings.iter().all(|w| !w.starts_with("no ")), "{:?}", e.warnings);
}

/// A material without conductivity leaves the U-value out and says which material.
#[test]
fn a_material_without_conductivity_is_named_and_its_u_value_left_out() {
    let mut m = base("Gap");
    m.add_material(&MaterialSpec {
        name: "Mystery".into(),
        color: None,
        hatch: "none".into(),
        density: None,
        conductivity: None,
        specific_heat: None,
        note: String::new(),
    })
    .unwrap();
    let ext = m.add_wall_type("ext", &[layer("Mystery", 0.3)]).unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let ws: Vec<WallSpec> = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)]
        .iter()
        .enumerate()
        .map(|(i, &a)| wall(lv, ext, a, [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)][(i + 1) % 4]))
        .collect();
    m.add_walls(&ws).unwrap();
    room_at(&mut m, lv, (3.0, 2.0));
    let e = build(&m).unwrap();
    let w = e.surfaces.iter().find(|s| s.kind == SurfKind::ExteriorWall).unwrap();
    assert_eq!(e.constructions[w.construction].u, None);
    assert!(e.warnings.iter().any(|w| w.starts_with("no conductivity") && w.contains("Mystery")), "{:?}", e.warnings);
    let err = export_idf(&m).err().expect("refused");
    assert!(err.contains("Mystery") && err.contains("density"), "{err}");
}

/// Text that is not a plain finite number is refused by both checks, not read as one.
#[test]
fn the_checks_refuse_numbers_that_are_not_finite_or_not_numbers() {
    let (g, _) = export_gbxml(&office()).unwrap();
    let swap = |text: &str, open: &str, close: &str, to: &str| {
        let a = text.find(open).expect(open) + open.len();
        let b = a + text[a..].find(close).expect(close);
        format!("{}{to}{}", &text[..a], &text[b..])
    };
    assert!(gbxml::check(&g).is_ok());
    for bad in ["NaN", "inf", "-inf", "1,5", "0x10", "1e", "abc", ""] {
        let at = g.find("<PolyLoop>").expect("a polygon");
        let broken = format!("{}{}", &g[..at], swap(&g[at..], "<Coordinate>", "</Coordinate>", bad));
        assert!(gbxml::check(&broken).is_err(), "coordinate {bad:?}");
        assert!(gbxml::check(&swap(&g, "        <Area>", "</Area>", bad)).is_err(), "area {bad:?}");
        assert!(gbxml::check(&swap(&g, "<U-value unit=\"WPerSquareMeterK\">", "</U-value>", bad)).is_err(), "u-value {bad:?}");
    }
    let (idf_text, _) = export_idf(&office()).unwrap();
    assert!(idf::check(&idf_text).is_ok());
    // a comma is the IDF field separator, so a comma decimal is not one value there
    for bad in ["NaN", "inf", "abc"] {
        let line = idf_text.lines().find(|l| l.ends_with("!- Thickness")).expect("a Material thickness");
        let broken = idf_text.replacen(line, &format!("  {bad},  !- Thickness"), 1);
        assert!(idf::check(&broken).is_err(), "thickness {bad:?}");
        let vline = idf_text.lines().find(|l| l.ends_with("!- Vertex 1")).expect("a vertex");
        let sep = if vline.trim_start().starts_with(bad) { "" } else { " " };
        let broken = idf_text.replacen(vline, &format!("  {bad},{sep}0, 0,  !- Vertex 1"), 1);
        assert!(idf::check(&broken).is_err(), "vertex {bad:?}");
    }
}
