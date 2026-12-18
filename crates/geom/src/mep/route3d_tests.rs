// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

fn rules() -> Rules {
    let mut r = Rules::new(0.05, 0.4, vec![2.6], (v2(-1.0, -1.0), v2(11.0, 9.0)));
    r.step = 0.4;
    r
}

fn port(x: f64, y: f64, z: f64, d: V3) -> Terminal {
    Terminal {
        at: v3(x, y, z),
        dir: Some(d),
    }
}

/// Every straight between two turns holds `min_leg`; the first and last hold the tangent.
fn legs_ok(p: &[V3], r: &Rules) -> bool {
    let p = clean(p);
    let n = p.len();
    (0..n - 1).all(|i| {
        let l = (p[i + 1] - p[i]).len();
        let inner = i > 0 && i + 2 < n;
        l + 1e-6 >= if inner { r.min_leg } else { r.tangent }
    })
}

fn free(ix: &Index, p: &[V3], c: f64, pass: Pass) -> bool {
    p.windows(2).all(|w| {
        ix.obstacles.iter().all(|o| {
            o.pass != pass
                || w[0].z.max(w[1].z) <= o.z0 - c
                || w[0].z.min(w[1].z) >= o.z1 + c
                || seg_ring_dist(&o.ring, v2(w[0].x, w[0].y), v2(w[1].x, w[1].y)) >= c - 1e-6
        })
    })
}

#[test]
fn two_ports_join_in_the_band_with_room_for_elbows() {
    let r = rules();
    let ix = Index::new(vec![]);
    let src = Source::Terminal(port(0.0, 0.0, 0.5, v3(0.0, 0.0, 1.0)));
    let t = [port(8.0, 6.0, 0.6, v3(0.0, 0.0, 1.0))];
    let tree = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    assert!(tree.failed.is_empty());
    let b = &tree.branches[0];
    assert_eq!(b.points[0], t[0].at);
    assert_eq!(*b.points.last().unwrap(), v3(0.0, 0.0, 0.5));
    assert!(legs_ok(&b.points, &r), "{:?}", b.points);
    // up, across in two legs at the band, down
    assert!(b.points.iter().filter(|p| (p.z - 2.6).abs() < 1e-6).count() >= 2);
    assert!((poly_len(&b.points) - (2.0 + 2.1 + 14.0)).abs() < 1e-6);
    assert_eq!(tree.fittings(), (3, 0));
}

#[test]
fn a_column_is_never_crossed_and_a_wall_only_once() {
    let mut r = rules();
    r.layers = vec![1.0];
    r.zone = (1.0, 1.0);
    let col = Obstacle::aabb(v3(3.8, -1.0, 0.0), v3(4.2, 3.0, 3.0), Pass::Block, 1);
    let wall = Obstacle::aabb(v3(6.0, -1.0, 0.0), v3(6.2, 9.0, 3.0), Pass::Wall, 7);
    let ix = Index::new(vec![col, wall]);
    let src = Source::Terminal(port(0.0, 1.0, 1.0, v3(1.0, 0.0, 0.0)));
    let t = [port(9.0, 1.0, 1.0, v3(-1.0, 0.0, 0.0))];
    let tree = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    let p = &tree.branches[0].points;
    assert!(free(&ix, p, r.clearance, Pass::Block), "{p:?}");
    assert!(legs_ok(p, &r));
    // around the column (y beyond 3.05) and straight through the wall
    assert!(p.iter().any(|q| q.y > 3.0));
    let through: usize = p
        .windows(2)
        .filter(|w| (w[0].x - 6.1) * (w[1].x - 6.1) < 0.0)
        .count();
    assert_eq!(through, 1);
}

#[test]
fn slabs_are_crossed_only_vertically() {
    let mut r = rules();
    r.layers = vec![-0.5];
    r.zone = (-0.5, -0.5);
    let slab = Obstacle::aabb(v3(-1.0, -1.0, -0.25), v3(11.0, 9.0, 0.0), Pass::Slab, 3);
    let ix = Index::new(vec![slab]);
    let src = Source::Lines(vec![(v3(9.0, 7.0, -3.0), v3(9.0, 7.0, 0.0))]);
    let t = [port(1.0, 1.0, 0.0, v3(0.0, 0.0, -1.0))];
    let tree = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    let b = &tree.branches[0];
    assert!(b.tee && b.parent.is_none());
    for w in b.points.windows(2) {
        let inside = w[0].z.min(w[1].z) < 0.0 && w[0].z.max(w[1].z) > -0.25;
        assert!(!inside || (w[0].x == w[1].x && w[0].y == w[1].y), "{w:?}");
    }
    assert_eq!(b.join, v3(9.0, 7.0, -0.5));
}

#[test]
fn a_tree_reaches_every_target_with_tees_clear_of_each_other() {
    let r = rules();
    let ix = Index::new(vec![]);
    let src = Source::Lines(vec![(v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 3.0))]);
    let t: Vec<Terminal> = (0..6)
        .map(|k| port(2.0 + k as f64 * 1.5, 1.0 + (k % 3) as f64 * 2.5, 0.9, v3(0.0, 0.0, 1.0)))
        .collect();
    let mut others = RoutedIndex::default();
    let tree = route_tree(&ix, &r, &src, &t, &mut others);
    assert!(tree.failed.is_empty(), "{:?}", tree.failed);
    assert_eq!(tree.branches.len(), 6);
    for b in &tree.branches {
        assert!(legs_ok(&b.points, &r), "{:?}", b.points);
        // the last leg meets the tree perpendicular
        let n = b.points.len();
        let last = (b.points[n - 1] - b.points[n - 2]).normalized();
        let host: Vec<(V3, V3)> = match b.parent {
            None => vec![(v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 3.0))],
            Some(p) => tree.branches[p].points.windows(2).map(|w| (w[0], w[1])).collect(),
        };
        let seg = host
            .iter()
            .find(|s| seg_seg_dist(b.join, b.join, s.0, s.1) < 1e-6)
            .expect("join lies on its parent");
        assert!(last.dot((seg.1 - seg.0).normalized()).abs() < 1e-9);
    }
    // branches keep the clearance from each other away from their joins
    for (i, a) in tree.branches.iter().enumerate() {
        for b in tree.branches.iter().skip(i + 1) {
            for wa in a.points.windows(2) {
                for wb in b.points.windows(2) {
                    let d = seg_seg_dist(wa[0], wa[1], wb[0], wb[1]);
                    let touch = [a.join, b.join].iter().any(|j| {
                        seg_seg_dist(*j, *j, wa[0], wa[1]) < 1e-6
                            && seg_seg_dist(*j, *j, wb[0], wb[1]) < 1e-6
                    });
                    assert!(touch || d >= 2.0 * r.clearance - 1e-6, "{wa:?} {wb:?}");
                }
            }
        }
    }
}

#[test]
fn fall_rises_away_from_the_source_at_the_exact_slope() {
    let r = rules();
    let ix = Index::new(vec![]);
    let src = Source::Lines(vec![(v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 3.0))]);
    let t = [
        port(6.0, 0.8, 3.2, v3(0.0, 0.0, -1.0)),
        port(4.0, 4.0, 3.2, v3(0.0, 0.0, -1.0)),
    ];
    let mut tree = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    apply_fall(&mut tree, &r.layers, 2.0);
    for b in &tree.branches {
        assert_eq!(b.points[0], t[b.target].at, "ports keep their place");
        for w in b.points.windows(2) {
            let run = v2(w[1].x - w[0].x, w[1].y - w[0].y).len();
            if run > 1e-6 {
                // towards the source (end of the branch) the run falls by 2 %
                assert!(((w[0].z - w[1].z) / run - 0.02).abs() < 1e-9, "{w:?}");
            }
        }
    }
}

#[test]
fn a_queue_entry_is_stale_only_when_a_cheaper_way_was_found() {
    // pushed at f = g + h = 4 + 3; the state now costs 2: 2 + 3 = 5 < 7, stale
    assert!(stale(7.0, 2.0, 3.0));
    // the entry that set the cost is current
    assert!(!stale(7.0, 4.0, 3.0));
    // rounding noise is not stale
    assert!(!stale(7.0 + 1e-12, 4.0, 3.0));
}

#[test]
fn the_search_skips_stale_entries_and_still_finds_the_best_way() {
    // a wall with a gap forces a detour; the best route is the same with the skip on
    let mut r = rules();
    r.layers = vec![1.0];
    r.zone = (1.0, 1.0);
    let wall = Obstacle::aabb(v3(5.0, -1.0, 0.0), v3(5.2, 6.0, 3.0), Pass::Block, 1);
    let ix = Index::new(vec![wall]);
    let src = Source::Terminal(port(0.0, 1.0, 1.0, v3(1.0, 0.0, 0.0)));
    let t = [port(9.0, 1.0, 1.0, v3(-1.0, 0.0, 0.0))];
    let tree = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    assert!(tree.failed.is_empty());
    let p = &tree.branches[0].points;
    assert!(free(&ix, p, r.clearance, Pass::Block), "{p:?}");
    // around the end of the wall (y beyond 6.05) there and back: at least 2 * 5.05 + 9
    assert!(poly_len(p) >= 9.0 + 2.0 * 5.0, "{}", poly_len(p));
    let again = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    assert_eq!(again.branches[0].points, *p, "deterministic");
}

#[test]
fn point_grid_answers_close_points_across_cell_borders() {
    let mut g = PointGrid::new(1.0);
    g.add(v3(0.99, 0.0, 0.0));
    assert!(g.any_within(v3(1.01, 0.0, 0.0), 0.5), "next cell, 0.02 away");
    assert!(!g.any_within(v3(1.6, 0.0, 0.0), 0.5));
    assert!(!g.any_within(v3(0.99, 0.0, 0.9), 0.5));
    g.add(v3(-0.01, -0.01, -0.01));
    assert!(g.any_within(v3(0.01, 0.01, 0.01), 0.5), "across zero");
}

/// Appends one JSON line to the bench ledger when `DDC_BENCH_RECORD=1`
/// (`DDC_BENCH_LEDGER` names the file).
fn record(name: &str, ms: f64, routed: usize, failed: usize) {
    if std::env::var("DDC_BENCH_RECORD").as_deref() != Ok("1") {
        return;
    }
    let path = std::env::var("DDC_BENCH_LEDGER").unwrap_or_else(|_| {
        format!("{}/../../target/bench/ledger.jsonl", env!("CARGO_MANIFEST_DIR"))
    });
    let line = format!(
        "{{\"bench\":\"{name}\",\"ms\":{ms:.2},\"routed\":{routed},\"failed\":{failed},\"build\":\"{}\"}}",
        if cfg!(debug_assertions) { "debug" } else { "release" }
    );
    use std::io::Write;
    if let Some(d) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    writeln!(f, "{line}").unwrap();
}

fn wide() -> Rules {
    let mut r = Rules::new(0.05, 0.4, vec![2.6], (v2(-2.0, -2.0), v2(30.0, 30.0)));
    r.step = 0.4;
    r.zone = (2.6, 2.6);
    r.max_states = 4_000_000;
    r
}

/// 200 ports on a 1.2 m grid, nothing in the way and every port inside the bounds: all 200 are
/// reachable by construction, so all 200 must be routed and none reported.
#[test]
fn two_hundred_reachable_targets_all_route() {
    let r = wide();
    let ix = Index::new(vec![]);
    let src = Source::Terminal(port(0.0, 0.0, 0.5, v3(0.0, 0.0, 1.0)));
    let t: Vec<Terminal> = (0..200)
        .map(|i| port(1.2 + 1.2 * (i % 14) as f64, 1.2 + 1.2 * (i / 14) as f64, 0.5, v3(0.0, 0.0, 1.0)))
        .collect();
    let t0 = std::time::Instant::now();
    let tree = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    eprintln!("200 reachable targets: {ms:.1} ms");
    record("route_tree_200_reachable", ms, tree.branches.len(), tree.failed.len());
    assert!(tree.failed.is_empty(), "failed {:?}", tree.failed);
    assert_eq!(tree.branches.len(), 200);
    for b in &tree.branches {
        assert_eq!(b.points[0], t[b.target].at);
    }
    let again = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    assert_eq!(again.branches.len(), 200);
    assert!((again.length() - tree.length()).abs() < 1e-9);
}

/// The same 200 ports, but every tenth sits in a closed pocket of blocks that reaches above the
/// band: those 20 cannot leave it, so exactly 20 are reported and 180 routed.
#[test]
fn unreachable_targets_are_counted_exactly() {
    let r = wide();
    let mut obs = vec![];
    let mut sealed = vec![];
    let t: Vec<Terminal> = (0..200)
        .map(|i| {
            let (x, y) = (1.2 + 1.2 * (i % 14) as f64, 1.2 + 1.2 * (i / 14) as f64);
            if i % 10 == 9 {
                sealed.push(i);
                // four blocks around the port, 0.5 m from it, floor to above the band
                let (lo, hi) = (-1.0, 4.0);
                for (a, b) in [
                    (v3(x - 0.55, y - 0.55, lo), v3(x + 0.55, y - 0.45, hi)),
                    (v3(x - 0.55, y + 0.45, lo), v3(x + 0.55, y + 0.55, hi)),
                    (v3(x - 0.55, y - 0.45, lo), v3(x - 0.45, y + 0.45, hi)),
                    (v3(x + 0.45, y - 0.45, lo), v3(x + 0.55, y + 0.45, hi)),
                ] {
                    obs.push(Obstacle::aabb(a, b, Pass::Block, 100 + i as i64));
                }
            }
            port(x, y, 0.5, v3(0.0, 0.0, 1.0))
        })
        .collect();
    let ix = Index::new(obs);
    let src = Source::Terminal(port(0.0, 0.0, 0.5, v3(0.0, 0.0, 1.0)));
    let t0 = std::time::Instant::now();
    let tree = route_tree(&ix, &r, &src, &t, &mut RoutedIndex::default());
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    eprintln!("200 targets, 20 sealed: {ms:.1} ms");
    record("route_tree_200_sealed20", ms, tree.branches.len(), tree.failed.len());
    let mut failed = tree.failed.clone();
    failed.sort_unstable();
    assert_eq!(failed, sealed);
    assert_eq!(tree.branches.len(), 180);
}

/// A main whose tee room holds no regular lattice line still takes a branch: a line is added
/// in that room, at the point nearest the target.
#[test]
fn a_branch_tees_into_a_main_between_the_regular_lines() {
    let mut r = Rules::new(0.05, 1.2, vec![3.0], (v2(-1.0, -1.0), v2(7.0, 4.0)));
    r.zone = (3.0, 3.0);
    // regular x lines -1, 0.2, 1.4, 2.6, ...: none in the main's tee room x 1.7..2.3
    let src = Source::Lines(vec![(v3(0.5, 0.0, 3.0), v3(3.5, 0.0, 3.0))]);
    let t = [port(5.0, 2.0, 2.0, v3(0.0, 0.0, 1.0))];
    let tree = route_tree(&Index::new(vec![]), &r, &src, &t, &mut RoutedIndex::default());
    assert!(tree.failed.is_empty(), "{:?}", tree.failed);
    let p = &tree.branches[0].points;
    let end = *p.last().unwrap();
    assert!(end.y.abs() < 1e-6 && (end.z - 3.0).abs() < 1e-6, "{p:?}");
    assert!(end.x > 1.7 - 1e-6 && end.x < 2.3 + 1e-6, "{p:?}");
    assert!(legs_ok(p, &r), "{p:?}");
}

/// Units on a header at a pitch under two branch straights (but over a leg) each tee straight
/// in: the branch straight is off the main, so it does not space the tees.
#[test]
fn branches_at_a_tight_pitch_tee_straight_into_the_main() {
    let mut r = Rules::new(0.05, 1.0, vec![3.0], (v2(-1.0, -3.0), v2(7.0, 4.0)));
    r.tee_leg = 0.55;
    let src = Source::Lines(vec![(v3(0.0, 0.0, 3.0), v3(6.0, 0.0, 3.0))]);
    let t = [port(2.0, 2.0, 3.0, v3(0.0, -1.0, 0.0)), port(3.05, 2.0, 3.0, v3(0.0, -1.0, 0.0))];
    let tree = route_tree(&Index::new(vec![]), &r, &src, &t, &mut RoutedIndex::default());
    assert!(tree.failed.is_empty(), "{:?}", tree.failed);
    for b in &tree.branches {
        let p = clean(&b.points);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!((p[1].x - t[b.target].at.x).abs() < 1e-9 && p[1].y.abs() < 1e-9, "{p:?}");
    }
}

/// A port's straight carries what sits on the port: a later branch never tees into it, even
/// where a tee leg would fit.
#[test]
fn no_branch_tees_into_a_port_straight() {
    // a tangent as long as the leg, as a unit's valve stack makes it
    let mut r = Rules::new(0.05, 1.5, vec![3.0], (v2(-1.0, -1.0), v2(8.0, 8.0)));
    r.tangent = 1.5;
    let src = Source::Terminal(port(0.0, 0.0, 3.0, v3(1.0, 0.0, 0.0)));
    // the first branch runs straight along y 0; the second comes down at x 1.55, inside the
    // source's 1.575 m straight but past a leg
    let t = [port(6.0, 0.0, 3.0, v3(-1.0, 0.0, 0.0)), port(1.55, 7.0, 3.0, v3(0.0, -1.0, 0.0))];
    let tree = route_tree(&Index::new(vec![]), &r, &src, &t, &mut RoutedIndex::default());
    assert!(tree.failed.is_empty(), "{:?}", tree.failed);
    let esc = 1.5 * 1.05;
    for b in tree.branches.iter().filter(|b| b.parent.is_some()) {
        for q in [v3(0.0, 0.0, 3.0), t[0].at] {
            assert!((b.join - q).len() + 1e-9 >= esc, "join {:?} on the straight of {q:?}", b.join);
        }
    }
}

/// A unit whose long port straight rises under the path of a nearer unit's branch: that branch,
/// routed first, keeps clear of the straight still to come, so both are routed (a pump's
/// suction under the header of the pump beside it).
#[test]
fn an_earlier_branch_keeps_clear_of_a_port_straight_still_to_come() {
    let mut r = Rules::new(0.1, 1.5, vec![3.0], (v2(-1.0, -1.0), v2(11.0, 4.0)));
    let short = EndRun { clearance: 0.1, tangent: 0.3 };
    let long = EndRun { clearance: 0.1, tangent: 1.5 };
    r.ends = vec![Some(short), Some(long)];
    let src = Source::Lines(vec![(v3(0.0, 0.0, 3.0), v3(10.0, 0.0, 3.0))]);
    // A, 2.0 m from the main, comes straight down x 5; B, 2.016 m away, rises at (5, 1) to
    // z 2.825, 0.175 m under A's path where the two need 0.2
    let t = [port(5.0, 2.0, 3.0, v3(0.0, -1.0, 0.0)), port(5.0, 1.0, 1.25, v3(0.0, 0.0, 1.0))];
    let tree = route_tree(&Index::new(vec![]), &r, &src, &t, &mut RoutedIndex::default());
    assert!(tree.failed.is_empty(), "{:?}", tree.failed);
    let stub = |j: usize| {
        let e = r.ends[j].unwrap();
        (t[j].at, t[j].at + t[j].dir.unwrap() * e.tangent * 1.05, e.clearance)
    };
    for b in &tree.branches {
        for j in (0..t.len()).filter(|&j| j != b.target) {
            let (p, q, c) = stub(j);
            for w in b.points.windows(2) {
                let d = seg_seg_dist(w[0], w[1], p, q);
                let at = (b.target, &b.points);
                assert!(d + 1e-9 >= c + 0.1, "branch {at:?} {d} m from the straight of {j}");
            }
        }
    }
}

#[test]
fn a_port_just_under_the_layer_keeps_its_elbow_tangent() {
    // a terminal 0.03 m under the layer, facing up: rising only to the layer leaves no room for
    // the elbow, so the branch either leaves the port by the full tangent or fails
    let layer = 2.2;
    let mut r = Rules::new(0.15, 0.5, vec![layer], (v2(0.0, 0.0), v2(10.0, 8.0)));
    r.zone = (layer - 0.01, layer + 0.01);
    r.tangent = 0.2274;
    let end = EndRun { clearance: 0.15, tangent: 0.2274 };
    r.ends = vec![Some(end)];
    let src = Source::Lines(vec![(v3(5.6115, 2.4, layer), v3(5.6115, 7.0, layer))]);
    let t = [port(6.948, 1.65, 2.17, v3(0.0, 0.0, 1.0))];
    let tree = route_tree(&Index::new(vec![]), &r, &src, &t, &mut RoutedIndex::default());
    for b in &tree.branches {
        let p = &b.points;
        let first = (p[1] - p[0]).len();
        assert!(first + 1e-9 >= end.tangent, "port leg {first} under the tangent {}: {p:?}", end.tangent);
        for w in p.windows(2).skip(1) {
            assert!((w[1] - w[0]).len() > 1e-9, "{p:?}");
        }
    }
}

#[test]
fn ports_whose_straight_ends_just_past_the_layer_move_the_layer_to_them() {
    // a 0.5 m plenum: the layer is 0.27 m over the ports, their own straight ends 0.05 m past
    // it, far less than a leg; supply and then return share the plenum (the return may pass
    // under the supply, so only the supply is held to the level)
    let layer = 2.7667;
    let mut r = Rules::new(0.2333, 1.18725, vec![layer], (v2(0.0, 0.0), v2(12.0, 8.0)));
    r.tangent = 0.593625;
    r.tee_leg = 0.8415;
    r.zone = (layer - 0.01, layer + 0.01);
    let end = EndRun { clearance: 0.1758, tangent: 0.3024 };
    let up = v3(0.0, 0.0, 1.0);
    let mut others = RoutedIndex::default();
    let nets = [
        (2.5, vec![(5.0, 2.5), (5.0, 5.5), (9.0, 2.5), (9.0, 5.5)]),
        (1.5, vec![(4.0, 7.0), (7.0, 7.0), (10.0, 7.0)]),
    ];
    for (k, (sx, ts)) in nets.into_iter().enumerate() {
        let t: Vec<Terminal> = ts.iter().map(|&(x, y)| port(x, y, 2.5, up)).collect();
        r.ends = vec![Some(end); t.len()];
        let src = Source::Terminal(port(sx, 4.0, 1.4, up));
        let tree = route_tree(&Index::new(vec![]), &r, &src, &t, &mut others);
        assert!(tree.failed.is_empty(), "{:?}", tree.failed);
        let top = 2.5 + end.tangent * 1.05;
        for b in tree.branches.iter().filter(|_| k == 0) {
            for w in b.points.windows(2).filter(|w| (w[1].z - w[0].z).abs() < 1e-9) {
                assert!((w[0].z - top).abs() < 1e-6, "level run off the ports' turn: {:?}", b.points);
            }
        }
    }
}

#[test]
fn branches_tee_square_into_a_main_across_lattice_lines_near_it() {
    // a 12 x 8 m room: four ceiling diffusers fed from a unit on the floor; the regular lattice
    // puts lines inside the trunk's envelope of the mains, and legs cross lattice lines
    let layer = 2.7667;
    let mut r = Rules::new(0.2333, 1.18725, vec![layer], (v2(-2.05, -2.05), v2(28.05, 10.05)));
    r.tangent = 0.593625;
    r.tee_leg = 0.8415;
    r.zone = (layer - 0.01, layer + 0.01);
    let walls = [
        ((14.0, -0.05), (26.0, 0.05)),
        ((25.95, 0.0), (26.05, 8.0)),
        ((14.0, 7.95), (26.0, 8.05)),
        ((13.95, 0.0), (14.05, 8.0)),
    ];
    let wall = |(i, &(a, b)): (usize, &((f64, f64), (f64, f64)))| {
        Obstacle::aabb(v3(a.0, a.1, 0.0), v3(b.0, b.1, 3.6), Pass::Wall, i as i64)
    };
    let ix = Index::new(walls.iter().enumerate().map(wall).collect());
    let up = v3(0.0, 0.0, 1.0);
    let t: Vec<Terminal> = [(19.0, 2.5), (19.0, 5.5), (23.0, 2.5), (23.0, 5.5)]
        .iter()
        .map(|&(x, y)| port(x, y, 2.5, up))
        .collect();
    r.ends = vec![Some(EndRun { clearance: 0.1758, tangent: 0.3024 }); t.len()];
    let src = Source::Terminal(port(16.5, 4.0, 1.4, up));
    let mut others = RoutedIndex::default();
    let tree = route_tree(&ix, &r, &src, &t, &mut others);
    assert!(tree.failed.is_empty(), "{:?}", tree.failed);
    for b in &tree.branches {
        assert!(free(&ix, &b.points, r.clearance, Pass::Wall), "{:?}", b.points);
    }
}

/// A line added to the lattice splits edges; what stays known of the others is what a search that
/// never asked before finds.
#[test]
fn what_is_known_survives_added_lines_unchanged() {
    let wall = Obstacle::aabb(v3(2.0, -1.0, 0.0), v3(2.2, 5.0, 3.0), Pass::Wall, 7);
    let block = Obstacle::aabb(v3(3.0, 1.0, 1.0), v3(3.4, 1.6, 3.0), Pass::Block, 8);
    let slab = Obstacle::aabb(v3(-1.0, -1.0, 3.0), v3(6.0, 5.0, 3.2), Pass::Slab, 9);
    let ix = Index::new(vec![wall, block, slab]);
    let rules = Rules::new(0.1, 0.3, vec![2.5, 3.6], (v2(0.0, 0.0), v2(5.0, 4.0)));
    let ask = |s: &mut Search<'_>| {
        let nodes = (s.lat.xs.len() * s.lat.ys.len() * s.lat.zs.len()) as u32;
        let mut out = vec![];
        for n in 0..nodes {
            for d in 0..6u8 {
                out.push(s.edge(n, d, 0.1).map(|e| (e.walls, e.slabs)));
            }
            out.push(Some((s.inside_walls(n), vec![])));
        }
        out
    };
    let lines = [(0, 2.95), (1, 1.31), (2, 1.2), (0, 0.07), (0, 2.96)];
    let mut warm = Search::new(&ix, &rules, &[v3(1.0, 1.0, 0.5)], RoutedIndex::default());
    for (k, c) in lines {
        ask(&mut warm);
        warm.add_line(k, c);
    }
    let mut cold = Search::new(&ix, &rules, &[v3(1.0, 1.0, 0.5)], RoutedIndex::default());
    for (k, c) in lines {
        cold.add_line(k, c);
    }
    assert!(ask(&mut warm) == ask(&mut cold));
}

#[test]
fn a_stopped_search_names_every_target_left() {
    let ix = Index::new(vec![]);
    let mut rules = Rules::new(0.1, 0.3, vec![2.5], (v2(0.0, 0.0), v2(5.0, 4.0)));
    rules.stoppable = true;
    let to = [1.0, 2.0, 3.0].map(|x| Terminal { at: v3(x, 3.0, 2.5), dir: None });
    let from = Source::Terminal(Terminal { at: v3(0.5, 0.5, 2.5), dir: None });
    let stop = crate::cancel::Token::new();
    stop.cancel();
    let t = crate::cancel::scope(&stop, || route_tree(&ix, &rules, &from, &to, &mut RoutedIndex::default()));
    assert!(t.branches.is_empty() && t.failed.len() == 3, "{:?}", t.failed);
}

/// A source closed in on all sides: after a few searches given up the rest are not tried.
#[test]
fn a_closed_in_source_gives_up_for_all() {
    let walls = [
        (v3(-0.1, -0.1, 0.0), v3(8.1, 0.0, 4.0)),
        (v3(-0.1, 8.0, 0.0), v3(8.1, 8.1, 4.0)),
        (v3(-0.1, 0.0, 0.0), v3(0.0, 8.0, 4.0)),
        (v3(8.0, 0.0, 0.0), v3(8.1, 8.0, 4.0)),
    ];
    let ix = Index::new(walls.iter().map(|(a, b)| Obstacle::aabb(*a, *b, Pass::Block, 1)).collect());
    let mut rules = Rules::new(0.1, 0.3, vec![2.5], (v2(-5.0, -5.0), v2(40.0, 40.0)));
    rules.max_states = 40;
    let to: Vec<Terminal> = (0..20).map(|i| Terminal { at: v3(10.0 + i as f64, 20.0, 2.5), dir: None }).collect();
    let from = Source::Terminal(Terminal { at: v3(4.0, 4.0, 2.5), dir: None });
    let n = std::rc::Rc::new(std::cell::Cell::new(0));
    let k = n.clone();
    let tick: Tick = Box::new(move || k.set(k.get() + 1));
    let t = with_ticks(tick, || route_tree(&ix, &rules, &from, &to, &mut RoutedIndex::default()));
    assert!(t.branches.is_empty() && t.failed.len() == 20, "{:?}", t.failed);
    assert!(n.get() <= FULL_SEARCHES, "{} targets were tried", n.get());
}

/// A wide trunk and a passage only a branch fits: the branch goes as wide as what it carries.
#[test]
fn a_branch_takes_the_room_of_what_it_carries() {
    // two blocks leave 0.5 m between them on the only way to the second target
    let blocks = [(v3(6.0, 3.0, 0.0), v3(6.2, 4.8, 4.0)), (v3(6.0, 5.3, 0.0), v3(6.2, 9.0, 4.0)), (v3(6.0, -1.0, 0.0), v3(6.2, 3.0, 4.0))];
    let ix = Index::new(blocks.iter().map(|(a, b)| Obstacle::aabb(*a, *b, Pass::Block, 1)).collect());
    let mut rules = Rules::new(0.4, 0.8, vec![2.5], (v2(0.0, 0.0), v2(10.0, 8.0)));
    rules.tee_leg = 0.8;
    let top = v3(1.0, 1.0, 2.5);
    rules.open_end = Some(top);
    let src = Source::Lines(vec![(v3(1.0, 1.0, 0.5), top)]);
    let to = [v3(5.0, 1.0, 2.5), v3(4.0, 7.0, 2.5), v3(9.0, 5.0, 2.5)].map(|at| Terminal { at, dir: None });
    let one = route_tree(&ix, &rules, &src, &to, &mut RoutedIndex::default());
    assert_eq!(one.failed, vec![2], "the trunk's size does not fit between the blocks");
    let lane = |of: &[usize]| {
        let c = if of.len() > 1 { 0.4 } else { 0.15 };
        Lane { clearance: c, lift: c, min_leg: 2.0 * c, tangent: c, tee_leg: 2.0 * c, main: c }
    };
    let z = Sizing { lane: &lane, source: 0.4 };
    let t = route_tree_sized(&ix, &rules, &src, &to, &mut RoutedIndex::default(), Some(&z));
    assert!(t.failed.is_empty(), "{:?}", t.failed);
    // nothing joins a branch that has no room for it
    let thin = t.branches.iter().position(|b| b.target == 2).unwrap();
    assert!(t.branches.iter().all(|b| b.parent != Some(thin)));
}

/// A flat duct needs its height up and down, not its width: it passes over a pipe a round one
/// of that width would hit, and others keep the same distance to it.
#[test]
fn a_flat_run_passes_where_only_its_height_fits() {
    let pipe = Routed { a: v3(0.0, 3.0, 2.2), b: v3(6.0, 3.0, 2.2), clearance: 0.05, lift: 0.05 };
    let others = RoutedIndex::new(vec![pipe]);
    let (a, b) = (v3(2.0, 0.0, 2.5), v3(2.0, 6.0, 2.5));
    assert!(!others.clear(a, b, 0.5, None));
    assert!(others.clear_but(a, b, (0.5, 0.2), None, |_| false));
    let duct = Routed { a, b, clearance: 0.5, lift: 0.2 };
    let others = RoutedIndex::new(vec![duct]);
    assert!(others.clear(pipe.a, pipe.b, 0.05, None), "the pipe passes under");
    assert!(!others.clear(v3(2.4, 0.0, 2.5), v3(2.4, 6.0, 2.5), 0.05, None), "not beside it");
}

/// A riser ends at the height of its main: the main leaves at that end, the next branch tees.
#[test]
fn a_main_leaves_at_the_free_end_of_its_riser() {
    let ix = Index::new(vec![]);
    let mut rules = Rules::new(0.1, 0.4, vec![2.5], (v2(0.0, 0.0), v2(8.0, 6.0)));
    let top = v3(1.0, 1.0, 2.5);
    let src = Source::Lines(vec![(v3(1.0, 1.0, 0.5), top)]);
    let to = [v3(6.0, 1.0, 2.5), v3(4.0, 4.0, 2.5)].map(|at| Terminal { at, dir: None });
    rules.open_end = Some(top);
    let t = route_tree(&ix, &rules, &src, &to, &mut RoutedIndex::default());
    assert!(t.failed.is_empty(), "{:?}", t.failed);
    assert!((t.branches[0].join - top).len() < 1e-9, "{:?}", t.branches[0]);
    assert!(t.branches.iter().all(|b| b.points.iter().all(|p| (p.z - 2.5).abs() < 1e-9)), "{:?}", t.branches);
}
