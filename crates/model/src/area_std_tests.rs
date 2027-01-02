// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::checks::norm_pack::PackSet;
use crate::finishes::FinishSource;
use crate::views::tests::room_6x4;

fn pack(id: &str) -> NormPack {
    PackSet::embedded().resolve(id).unwrap()
}

#[test]
fn class_follows_purpose_then_kind_then_name_words() {
    let p = pack("generic");
    assert_eq!(class_of(&p, None, "Office"), "work");
    assert_eq!(class_of(&p, None, "Kitchen 2"), "service");
    assert_eq!(class_of(&p, None, "Corridor"), "circulation");
    assert_eq!(class_of(&p, None, "Stair hall"), "circulation");
    assert_eq!(class_of(&p, None, "\u{41b}\u{43e}\u{434}\u{436}\u{438}\u{44f}"), "loggia");
    assert_eq!(class_of(&p, None, "Living room balcony"), "balcony");
    assert_eq!(class_of(&p, Some("kitchen"), "Room 7"), "service");
    assert_eq!(class_of(&p, None, "Zzz"), "other");
}

#[test]
fn spaces_outside_the_walls_count_by_the_pack_factor_only() {
    let (ru, generic) = (pack("ru"), pack("generic"));
    assert_eq!(weight(&ru, AreaMethod::Net, "loggia"), 0.5);
    assert_eq!(weight(&ru, AreaMethod::Net, "balcony"), 0.3);
    assert_eq!(weight(&generic, AreaMethod::Net, "loggia"), 0.0);
    assert_eq!(weight(&generic, AreaMethod::Net, "living"), 1.0);
    assert_eq!(weight(&generic, AreaMethod::Usable, "circulation"), 0.0);
    assert_eq!(weight(&generic, AreaMethod::Usable, "work"), 1.0);
}

#[test]
fn one_box_measures_gross_gross_internal_net_and_usable() {
    // 6 x 4 outer size, 0.2 walls on the outline: inside 5.6 x 3.6
    let (m, _) = room_6x4(&[("Brick", 0.2)]);
    let (net, gia, gross) = (5.6 * 3.6, 5.6 * 3.6, 24.0);
    for (id, method, want) in [
        ("generic", AreaMethod::Net, net),
        ("ru", AreaMethod::Net, net),
        ("de", AreaMethod::Usable, net),
        ("uk", AreaMethod::GrossInternal, gia),
        ("us", AreaMethod::Gross, gross),
    ] {
        let r = m.area_report(&pack(id)).unwrap();
        assert_eq!(r.method, method, "{id}");
        assert!((r.total - want).abs() < 1e-6, "{id}: {} vs {want}", r.total);
        assert!(!r.fallback, "{id}");
        let s = &r.storeys[0];
        assert!((s.net - net).abs() < 1e-6 && (s.usable - net).abs() < 1e-6, "{id}");
        assert!((s.gross.unwrap() - gross).abs() < 1e-6, "{id}: gross {:?}", s.gross);
        assert!((s.gross_internal.unwrap() - gia).abs() < 1e-6, "{id}: gia {:?}", s.gross_internal);
        assert_eq!(s.uses.len(), 1);
        assert_eq!(s.uses[0].class, "work");
    }
}

#[test]
fn finishes_follow_parameters_then_pack_then_room_rules() {
    let (mut m, _) = room_6x4(&[("Brick", 0.2)]);
    let p = pack("generic");
    let f = m.room_finishes(&p).unwrap();
    assert_eq!(f.len(), 1);
    assert_eq!(
        (f[0].floor.as_str(), f[0].walls.as_str(), f[0].ceiling.as_str()),
        ("carpet_tile", "paint", "suspended_tile")
    );
    assert_eq!(f[0].source, FinishSource::Rule);
    assert!((f[0].floor_area - 5.6 * 3.6).abs() < 1e-6);
    assert!((f[0].wall_area - 2.0 * (5.6 + 3.6) * 3.0).abs() < 1e-6, "{}", f[0].wall_area);
    // a floor parameter on the room wins for the floor only
    assert_eq!(m.ensure_finish_params().unwrap(), 3);
    let id = m.param_by_name("FinishFloor").unwrap().unwrap().id;
    let room: i64 = m.db.query_row("SELECT id FROM room", [], |r| r.get(0)).unwrap();
    m.set_param_values(&[crate::ParamSet {
        param: id,
        kind: "room".into(),
        id: room,
        value: Some(PVal::Text("stone".into())),
    }])
    .unwrap();
    let f = m.room_finishes(&p).unwrap();
    assert_eq!(f[0].floor, "stone");
    assert_eq!(f[0].walls, "paint");
    assert_eq!(f[0].source, FinishSource::Param);
}

#[test]
fn plan_room_tags_carry_the_floor_finish() {
    let (m, lv) = room_6x4(&[("Brick", 0.2)]);
    let v = m
        .plan_view(&crate::PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] })
        .unwrap();
    let f: Vec<_> = v
        .prims
        .iter()
        .filter_map(|p| match p {
            crate::ViewPrim::RoomTag { finish, .. } => Some(finish.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(f, [Some("carpet_tile".to_string())]);
}

/// A 12 x 10 ring of 0.2 walls around a 4 x 4 courtyard (wall faces 4 x 4 clear): by hand, gross
/// is 120 - 16 = 104, inside the outer and courtyard walls 104 - (8.64 + 3.36) walls.
#[test]
fn a_courtyard_is_in_no_area() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let wt = m.add_wall_type("W", &[crate::LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let wall = |a, b| crate::WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(0.0) };
    // both loops turn so that the walls grow away from the faces named: outer inward, inner outward
    let outer = [(0.0, 0.0), (12.0, 0.0), (12.0, 10.0), (0.0, 10.0)];
    let yard = [(4.0, 3.0), (4.0, 7.0), (8.0, 7.0), (8.0, 3.0)];
    let specs: Vec<_> = (0..4)
        .map(|k| wall(outer[k], outer[(k + 1) % 4]))
        .chain((0..4).map(|k| wall(yard[k], yard[(k + 1) % 4])))
        .collect();
    m.add_walls(&specs).unwrap();
    let room = |name: &str, number: &str, point| crate::RoomSpec { level: lv, name: name.into(), number: number.into(), point, height: 3.0 };
    m.add_room(&room("Office", "1", (2.0, 5.0))).unwrap();
    m.add_room(&room("Courtyard", "2", (6.0, 5.0))).unwrap();
    let r = m.area_report(&pack("generic")).unwrap();
    let s = &r.storeys[0];
    // the office: 11.6 x 9.6 inside, less the courtyard with its walls 4.4 x 4.4
    let net = 11.6 * 9.6 - 4.4 * 4.4;
    assert!((s.net - net).abs() < 1e-6, "{}", s.net);
    assert!((s.gross.unwrap() - 104.0).abs() < 1e-6, "{:?}", s.gross);
    assert!((s.gross_internal.unwrap() - net).abs() < 1e-6, "{:?}", s.gross_internal);
    assert_eq!(r.rooms.len(), 1);
    let d = m.area_plan_report().unwrap();
    assert!((d.total.bgf.unwrap() - 104.0).abs() < 1e-6 && (d.total.nrf() - net).abs() < 1e-6);
    assert_eq!((d.total.rooms, d.total.uncounted), (1, 0));
}

/// A name takes a room out only when it is the word itself, and every room taken out is listed.
#[test]
fn a_room_is_left_out_by_a_whole_word_and_listed() {
    assert_eq!(class_by_words(" Void B"), OPEN);
    assert_eq!(class_by_words("Courtyard 2"), OPEN);
    for name in ["Courtyard office", "Courtyard cafe", "Balcony over courtyard", "Voids", "Дворовый вход", "Дворецкая"] {
        assert_ne!(class_by_words(name), OPEN, "{name}");
    }
    let (m, _) = room_6x4(&[("Brick", 0.2)]);
    assert!(m.rooms_not_counted().unwrap().is_empty());
    m.sql().execute("UPDATE room SET name='Void'", []).unwrap();
    let out = m.rooms_not_counted().unwrap();
    assert_eq!(out.len(), 1);
    assert!(out[0].name == "Void" && (out[0].area - 5.6 * 3.6).abs() < 1e-6, "{out:?}");
}

#[test]
fn walls_that_pass_a_storey_bound_its_rooms_and_leave_its_gross_area() {
    let mut m = Model::open(":memory:").unwrap();
    let low = m.add_level("L0", 0.0).unwrap();
    let wt = m.add_wall_type("W", &[crate::LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let p = [(0.0, 0.0), (12.0, 0.0), (12.0, 10.0), (0.0, 10.0)];
    let wall = |k: usize| crate::WallSpec {
        a: p[k], b: p[(k + 1) % 4], level: low, base_offset: 0.0, height: 6.0, wall_type: wt, offset0: Some(0.0),
    };
    m.add_walls(&(0..4).map(wall).collect::<Vec<_>>()).unwrap();
    let up = m.add_level("L1", 3.0).unwrap();
    // (level, gross) of every storey and the gross of the building, in both reports
    let gross = |m: &Model| {
        let mm = |v: Option<f64>| v.map(|v| (v * 1e6).round() as i64);
        let (r, d) = (m.area_report(&pack("us")).unwrap(), m.area_plan_report().unwrap());
        let list: Vec<_> = r.storeys.iter().map(|s| (s.level, mm(s.gross))).collect();
        assert_eq!(list, d.levels.iter().map(|l| (l.level, mm(l.bgf))).collect::<Vec<_>>());
        (list, mm(r.gross), mm(d.total.bgf))
    };
    let all = Some(120_000_000);
    assert_eq!(gross(&m), (vec![(low, all)], all, all), "the hall is counted once");
    assert!(m.storey_outlines(up).unwrap().is_empty() && m.wall_shapes(up).unwrap().is_empty());
    let spec = crate::RoomSpec { level: up, name: "Office".into(), number: "1".into(), point: (6.0, 5.0), height: 3.0 };
    let room = m.add_room(&spec).unwrap();
    assert!((m.room_quantities(room).unwrap().unwrap().area - 11.6 * 9.6).abs() < 1e-6);
    assert_eq!(gross(&m).0, [(low, all), (up, None)]);
}
