// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::views::Side;
use ddc_geom::v2;

fn grid(label: &str, a: P, b: P) -> ViewPrim {
    ViewPrim::Grid { label: label.into(), a, b, bubbles: (true, false) }
}

fn room(id: i64, pos: P) -> ViewPrim {
    ViewPrim::RoomTag { room: id, pos, name: "Office".into(), number: id.to_string(), area: 20.0, finish: None, cut: None }
}

fn wall(id: i64, b: B) -> ViewPrim {
    ViewPrim::Cut { wall: id, layer: 0, material: "Brick".into(), ring: vec![(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])] }
}

fn dim(chain: u8, a: P, b: P) -> ViewPrim {
    ViewPrim::Dim { side: Side::South, chain, a, b, value: b.0 - a.0 }
}

/// A plan 60 x 12 m: axes every 6 m, a room and a window in every bay, chains of bays and overall.
fn long_plan() -> PlanView {
    let mut prims = vec![wall(1, [0.0, 0.0, 60.0, 0.3]), wall(2, [0.0, 11.7, 60.0, 12.0]), dim(1, (0.0, 0.0), (60.0, 0.0))];
    prims.push(grid("A", (-2.0, 0.0), (61.0, 0.0)));
    for k in 0..=10 {
        let x = 6.0 * k as f64;
        prims.push(grid(&format!("{}", k + 1), (x, 14.0), (x, -1.0)));
        if k < 10 {
            prims.push(room(k + 1, (x + 3.0, 6.0)));
            prims.push(ViewPrim::WindowLine { opening: k, a: (x + 1.0, 0.0), b: (x + 5.0, 0.0) });
            prims.push(dim(0, (x, 0.0), (x + 6.0, 0.0)));
        }
    }
    PlanView { prims, bbox: [0.0, 0.0, 60.0, 12.0] }
}

const ALL: B = [-3.0, -4.0, 62.0, 15.0];

fn parts(d: &PlanView, n: usize) -> Vec<Part> {
    split(d, ALL, n, 1, (28.0, 20.0), 1.0, 0.1).unwrap()
}

#[test]
fn a_long_view_is_cut_on_axes_with_an_even_overlap() {
    let d = long_plan();
    let p = parts(&d, 3);
    assert_eq!(p.len(), 3);
    for w in p.windows(2) {
        let x = w[0].own[2];
        assert_eq!(x, w[1].own[0], "the parts meet at one line");
        assert!((x / 6.0 - (x / 6.0).round()).abs() < 1e-9, "cut at {x}, not on an axis");
        assert!((w[0].crop[2] - x - 1.0).abs() < 1e-9 && (x - w[1].crop[0] - 1.0).abs() < 1e-9);
        assert_eq!((w[0].crop[1], w[0].crop[3]), (w[1].crop[1], w[1].crop[3]), "the parts stand level");
    }
    assert!(p.iter().all(|q| q.crop[2] - q.crop[0] <= 28.0 + 1e-9));
    assert_eq!((p[0].own[0], p[2].own[2]), (ALL[0], ALL[2]));
    assert_eq!(p[1].next, [Some(0), None, Some(2), None]);
}

#[test]
fn without_axes_the_cut_runs_in_a_wall_and_never_through_an_opening() {
    let mut d = long_plan();
    d.prims.retain(|p| !matches!(p, ViewPrim::Grid { .. }));
    for (i, x) in [12.0, 24.0, 36.0].into_iter().enumerate() {
        d.prims.push(wall(10 + i as i64, [x - 0.1, 0.3, x + 0.1, 11.7]));
    }
    let p = parts(&d, 3);
    let cuts = [p[0].own[2], p[1].own[2]];
    assert!((cuts[1] - 36.0).abs() < 1e-9, "{cuts:?}");
    for c in cuts {
        for k in 0..10 {
            let x = 6.0 * k as f64;
            assert!(c <= x + 1.0 + 1e-6 || c >= x + 5.0 - 1e-6, "{c} runs through a window");
        }
    }
}

#[test]
fn every_mark_stands_on_one_part_and_the_dimensions_add_up() {
    let d = long_plan();
    let p = parts(&d, 3);
    let shown: Vec<PlanView> = p.iter().map(|q| show(&d, q)).collect();
    for id in 1..=10 {
        let n = shown.iter().flat_map(|v| &v.prims).filter(|q| matches!(q, ViewPrim::RoomTag { room, .. } if *room == id)).count();
        assert_eq!(n, 1, "room {id}");
    }
    for c in [0, 1] {
        let sum: f64 = shown
            .iter()
            .flat_map(|v| &v.prims)
            .filter_map(|q| match q {
                ViewPrim::Dim { chain, value, a, b, .. } if *chain == c => {
                    assert!((b.0 - a.0 - value).abs() < 1e-9);
                    Some(*value)
                }
                _ => None,
            })
            .sum();
        assert!((sum - 60.0).abs() < 1e-9, "chain {c}: {sum}");
    }
    // a bay between two axes is never cut in two
    let bays = shown.iter().flat_map(|v| &v.prims).filter(|q| matches!(q, ViewPrim::Dim { chain: 0, .. })).count();
    assert_eq!(bays, 10);
}

#[test]
fn an_axis_and_a_level_are_named_on_every_part_they_cross() {
    let mut d = long_plan();
    d.prims.push(ViewPrim::Level { name: "L1".into(), elevation: 3.0, a: (-1.0, 3.0), b: (61.0, 3.0) });
    for q in parts(&d, 3) {
        let v = show(&d, &q);
        let named = v.prims.iter().any(|x| matches!(x, ViewPrim::Grid { label, bubbles, .. } if label == "A" && (bubbles.0 || bubbles.1)));
        assert!(named, "axis A has no mark on {:?}", q.own);
        let end = v.prims.iter().find_map(|x| match x {
            ViewPrim::Level { b, .. } => Some(b.0),
            _ => None,
        });
        assert!(end.is_some_and(|x| x <= q.crop[2] + 1e-9 && x >= q.own[2] - 2.0), "level ends at {end:?}");
    }
}

#[test]
fn a_dimension_object_continues_on_the_next_part() {
    let mut d = long_plan();
    let l = ddc_geom::dim::Linear::new(v2(1.0, 0.0), v2(59.0, 0.0), None, -1.0, None, 2.0).unwrap();
    d.prims.push(ViewPrim::Annot { dim: 7, tier: 0, orphan: false, geom: DimGeom::Linear(l) });
    let mut sum = 0.0;
    for q in parts(&d, 3) {
        for x in show(&d, &q).prims {
            if let ViewPrim::Annot { geom, .. } = x {
                sum += geom.value();
            }
        }
    }
    assert!((sum - 58.0).abs() < 1e-9, "{sum}");
}

#[test]
fn a_tall_view_is_cut_at_its_levels() {
    let prims = (0..=12)
        .map(|k| ViewPrim::Level { name: format!("L{k}"), elevation: 3.0 * k as f64, a: (-1.0, 3.0 * k as f64), b: (21.0, 3.0 * k as f64) })
        .collect();
    let d = PlanView { prims, bbox: [0.0, 0.0, 20.0, 36.0] };
    let p = split(&d, [-2.0, -2.0, 24.0, 38.0], 1, 2, (30.0, 26.0), 1.0, 0.1).unwrap();
    let z = p[0].own[1];
    assert!(p[0].own[1] == p[1].own[3] && (z / 3.0 - (z / 3.0).round()).abs() < 1e-9, "{z}");
    let n: usize = p.iter().map(|q| show(&d, q).prims.len()).sum();
    assert_eq!(n, 13, "every level once");
}

#[test]
fn crops_that_are_not_one_view_are_not_parts() {
    assert_eq!(of_crops(&[[0.0, 0.0, 10.0, 10.0]]), None);
    assert_eq!(of_crops(&[[0.0, 0.0, 10.0, 10.0], [20.0, 0.0, 30.0, 10.0]]), None);
    assert_eq!(of_crops(&[[0.0, 0.0, 10.0, 10.0], [2.0, 2.0, 4.0, 4.0]]), None);
    let four = [[0.0, 9.0, 11.0, 20.0], [9.0, 9.0, 20.0, 20.0], [0.0, 0.0, 11.0, 11.0], [9.0, 0.0, 20.0, 11.0]];
    let p = of_crops(&four).unwrap();
    assert_eq!(p[0].next, [None, Some(2), Some(1), None]);
    assert_eq!(p[3].own, [10.0, 0.0, 20.0, 10.0]);
}

#[test]
fn a_chain_cut_to_the_same_sizes_is_not_repeated() {
    let mut d = long_plan();
    // bays, halves of the building and overall
    d.prims.retain(|p| !matches!(p, ViewPrim::Dim { chain: 1, .. }));
    d.prims.extend([dim(1, (0.0, 0.0), (30.0, 0.0)), dim(1, (30.0, 0.0), (60.0, 0.0)), dim(2, (0.0, 0.0), (60.0, 0.0))]);
    let p = split(&d, ALL, 2, 1, (40.0, 20.0), 1.0, 0.1).unwrap();
    assert_eq!(p[0].own[2], 30.0);
    for q in &p {
        let mut on: Vec<(u8, f64)> = vec![];
        for x in show(&d, q).prims {
            if let ViewPrim::Dim { chain, value, .. } = x {
                on.push((chain, value));
            }
        }
        assert_eq!(on.iter().filter(|c| c.0 == 0).count(), 5, "{on:?}");
        assert_eq!(on.iter().filter(|c| c.0 > 0).collect::<Vec<_>>(), [&(1, 30.0)], "the half once, next to the bays");
    }
}

/// Two buildings, one behind the other: the match line keeps off the chains of the one behind.
#[test]
fn a_match_line_between_two_buildings_keeps_off_the_chains() {
    let mut prims = vec![wall(1, [0.0, 0.0, 10.0, 0.3]), wall(2, [0.0, 7.7, 10.0, 8.0]), wall(3, [0.0, 20.0, 10.0, 20.3]), wall(4, [0.0, 27.7, 10.0, 28.0])];
    for c in 0..3 {
        prims.push(dim(c, (0.0, 20.0), (10.0, 20.0)));
    }
    let d = PlanView { prims, bbox: [0.0, 0.0, 10.0, 28.0] };
    // chains stand 10, 18 and 26 mm below the building behind, the bubbles past them: to 4.2 m
    let p = split(&d, [-2.0, 4.0, 12.0, 32.0], 1, 2, (30.0, 18.0), 1.0, 0.1).unwrap();
    let y = p[0].own[1];
    assert!(y <= 15.8 + 1e-6, "the match line at {y} runs through the chains or parts them from the building");
}

/// A room whose middle lies by the match line is named on its own side, clear of the line.
#[test]
fn a_room_name_stands_clear_of_the_match_line() {
    let d = PlanView { prims: vec![room(1, (10.3, 4.0)), room(2, (5.0, 4.0))], bbox: [0.0, 0.0, 20.0, 8.0] };
    let parts = of_crops(&[[0.0, 0.0, 11.0, 8.0], [9.0, 0.0, 20.0, 8.0]]).unwrap();
    let at = |k: usize| -> Vec<(i64, P)> {
        let named = show(&d, &parts[k]).prims.into_iter().filter_map(|q| match q {
            ViewPrim::RoomTag { room, pos, .. } => Some((room, pos)),
            _ => None,
        });
        named.collect()
    };
    assert_eq!(at(0), [(2, (5.0, 4.0))]);
    assert_eq!(at(1), [(1, (11.5, 4.0))]);
}

/// Small rooms in a row at a coarse scale: a name does not leave its room for the next one.
#[test]
fn a_room_name_does_not_move_onto_its_neighbour() {
    let d = PlanView { prims: vec![room(1, (10.3, 4.0)), room(2, (11.8, 4.0))], bbox: [0.0, 0.0, 20.0, 8.0] };
    let parts = of_crops(&[[0.0, 0.0, 11.0, 8.0], [9.0, 0.0, 20.0, 8.0]]).unwrap();
    let on = show(&d, &parts[1]).prims.into_iter().filter_map(|q| match q {
        ViewPrim::RoomTag { room, pos, .. } => Some((room, pos)),
        _ => None,
    });
    assert_eq!(on.collect::<Vec<_>>(), [(1, (10.3, 4.0)), (2, (11.8, 4.0))]);
}

#[test]
fn a_match_line_does_not_run_through_a_family_door() {
    let door = |a: P, b: P| ViewPrim::Edge { table: "comp", element: 7, class: crate::LineClass::Projection, a, b };
    let prims = vec![wall(1, [0.0, 0.0, 60.0, 0.3]), door((28.0, 0.0), (28.0, 0.9)), door((28.0, 0.15), (31.0, 0.15))];
    let d = PlanView { prims, bbox: [0.0, 0.0, 60.0, 12.0] };
    let cut = |filled: &[(i64, &'static str)]| {
        let filled = filled.iter().copied().collect();
        split_filled(&d, &filled, ALL, 2, 1, (40.0, 20.0), 1.0, 0.1).unwrap()[0].own[2]
    };
    // any other component may be crossed
    let free = cut(&[]);
    assert!(free > 28.0 && free < 31.0, "{free}");
    let kept = cut(&[(7, "door")]);
    assert!(kept <= 28.0 + 1e-6 || kept >= 31.0 - 1e-6, "{kept}");
}
