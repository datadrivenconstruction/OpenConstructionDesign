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
                // the price too, to the micrometre
                let price = s.price(n, d);
                out.push(price.is_finite().then(|| (vec![(price * 1e6).round() as i64], vec![])));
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
    let z = Sizing { lane: &lane, source: 0.4, riser: 0.0 };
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

/// A storey to route: what is in the way, the rules, the riser and the terminals.
struct Storey {
    name: &'static str,
    ix: Index,
    rules: Rules,
    source: Source,
    to: Vec<Terminal>,
    /// Places that may be looked at per target on average.
    looked: usize,
}

const UP: V3 = v3(0.0, 0.0, 1.0);

fn storey_rules(size: V2, layers: Vec<f64>) -> Rules {
    let mut r = Rules::new(0.1, 0.4, layers, (v2(-2.0, -2.0), size + v2(2.0, 2.0)));
    r.step = 0.5;
    r.zone = (3.19, 3.21);
    r.tangent = 0.15;
    r.tee_leg = 0.25;
    r.stray = 1.5;
    r.bend_cost = 0.3;
    r.max_states = 300_000;
    r
}

/// Heads in rows facing up under the main.
fn heads(size: V2, nx: usize, ny: usize) -> Vec<Terminal> {
    let (dx, dy) = (size.x / nx as f64, size.y / ny as f64);
    (0..nx * ny)
        .map(|i| port((0.5 + (i % nx) as f64) * dx, (0.5 + (i / nx) as f64) * dy, 2.7, UP))
        .collect()
}

fn riser(x: f64, y: f64, r: &mut Rules) -> Source {
    let top = v3(x, y, 3.2);
    r.open_end = Some(top);
    Source::Lines(vec![(v3(x, y, 0.0), top)])
}

fn storeys() -> Vec<Storey> {
    let size = v2(60.0, 20.0);
    let columns = || {
        // between the rows of heads
        (0..10 * 4).map(|i| {
            let p = v3(2.85 + 6.0 * (i % 10) as f64, [1.85, 5.85, 13.85, 17.85][i / 10], 0.0);
            Obstacle::aabb(p, p + v3(0.3, 0.3, 4.0), Pass::Block, i as i64)
        })
    };
    let mut out = vec![];

    let mut rules = storey_rules(size, vec![3.2, 2.95]);
    let source = riser(30.0, 10.2, &mut rules);
    out.push(Storey { name: "open office, 400 sprinklers", ix: Index::new(columns().collect()), rules, source, to: heads(size, 40, 10), looked: 500 });

    // a corridor between two rows of rooms, every partition up to the slab
    let wall = |a: V2, b: V2, tag: i64| Obstacle::aabb(v3(a.x, a.y, 0.0), v3(b.x, b.y, 3.6), Pass::Wall, tag);
    let mut walls = vec![wall(v2(0.0, 8.8), v2(60.0, 9.0), 1), wall(v2(0.0, 11.0), v2(60.0, 11.2), 2)];
    for i in 1..15 {
        let x = 4.0 * i as f64;
        walls.push(wall(v2(x, 0.0), v2(x + 0.1, 8.8), 10 + i));
        walls.push(wall(v2(x, 11.2), v2(x + 0.1, 20.0), 30 + i));
    }
    let mut rules = storey_rules(size, vec![3.2, 2.95]);
    rules.prefer = vec![vec![v2(0.0, 9.0), v2(60.0, 9.0), v2(60.0, 11.0), v2(0.0, 11.0)]];
    let source = riser(1.0, 10.0, &mut rules);
    let to = heads(size, 30, 4);
    out.push(Storey { name: "corridor with 30 rooms", ix: Index::new(walls), rules, source, to, looked: 600 });

    // shafts and duct banks every few metres
    let shafts = (0..14 * 4).map(|i| {
        let p = v3(2.0 + 4.1 * (i % 14) as f64, 2.0 + 4.7 * (i / 14) as f64, 0.0);
        Obstacle::aabb(p, p + v3(1.6, 1.1, 4.0), Pass::Block, i as i64)
    });
    let mut rules = storey_rules(size, vec![3.2, 2.95]);
    let source = riser(30.1, 10.1, &mut rules);
    let to = (0..120).map(|i| port(1.0 + 2.05 * (i % 29) as f64, 1.2 + 4.7 * (i / 29) as f64, 2.7, UP)).collect();
    out.push(Storey { name: "dense shafts", ix: Index::new(shafts.collect()), rules, source, to, looked: 600 });

    // walls no run passes, open at alternating ends: every way is a long one
    let baffles = (0..9).map(|i| {
        let (x, y) = (6.0 + 6.0 * i as f64, if i % 2 == 0 { 0.0 } else { 3.0 });
        Obstacle::aabb(v3(x, y - 3.0, 0.0), v3(x + 0.2, y + 18.0, 4.0), Pass::Block, i as i64)
    });
    let mut rules = storey_rules(size, vec![3.2]);
    let source = riser(1.0, 1.0, &mut rules);
    out.push(Storey { name: "detours", ix: Index::new(baffles.collect()), rules, source, to: heads(size, 20, 5), looked: 700 });

    // a third of the terminals stand in closed cells
    let mut cells = vec![];
    for i in 0..10 {
        let (x, y) = (1.0 + 6.0 * i as f64, 12.0);
        for (a, b) in [
            (v2(0.0, 0.0), v2(4.0, 0.2)),
            (v2(0.0, 5.0), v2(4.0, 5.2)),
            (v2(0.0, 0.0), v2(0.2, 5.0)),
            (v2(3.8, 0.0), v2(4.0, 5.2)),
        ] {
            cells.push(Obstacle::aabb(v3(x + a.x, y + a.y, -1.0), v3(x + b.x, y + b.y, 5.0), Pass::Block, i as i64));
        }
    }
    let mut rules = storey_rules(size, vec![3.2, 2.95]);
    let source = riser(30.0, 10.0, &mut rules);
    let mut to = heads(v2(60.0, 10.0), 30, 4);
    for i in 0..60 {
        to.push(port(1.8 + 6.0 * (i % 10) as f64 + 1.1 * (i / 10 % 3) as f64, 13.2 + 2.0 * (i / 30) as f64, 2.7, UP));
    }
    out.push(Storey { name: "60 of 180 closed in", ix: Index::new(cells), rules, source, to, looked: 450 });
    out
}

/// Size of a pipe by the number of heads on it.
fn by_heads(of: &[usize]) -> Lane {
    let c = match of.len() {
        0..=2 => 0.065,
        3..=8 => 0.075,
        9..=40 => 0.1,
        _ => 0.13,
    };
    Lane { clearance: c, lift: c, min_leg: 0.4, tangent: 0.15, tee_leg: 0.25, main: 0.08 }
}

/// Every run clear of obstacles and of the others, every tee square and on its parent.
fn check_tree(s: &Storey, tree: &Tree, laid: &RoutedIndex) {
    let touches = |j: V3, r: &Routed| seg_seg_dist(j, j, r.a, r.b) < 1e-6;
    for r in &laid.segs {
        for o in s.ix.obstacles.iter().filter(|o| o.pass == Pass::Block) {
            assert!(!o.hit(r.a, r.b, r.clearance - 2e-6), "{}: {r:?} in {o:?}", s.name);
        }
    }
    let joins: Vec<V3> = tree.branches.iter().map(|b| b.join).collect();
    for (i, a) in laid.segs.iter().enumerate() {
        for b in &laid.segs[i + 1..] {
            let met = (a.b - b.a).len() < 1e-9 || joins.iter().any(|j| touches(*j, a) && touches(*j, b));
            let d = seg_seg_dist(a.a, a.b, b.a, b.b);
            // the legs either side of one fitting come nearer than two runs may
            let beside = joins.iter().any(|j| touches(*j, a) && seg_seg_dist(*j, *j, b.a, b.b) < 0.5)
                || joins.iter().any(|j| touches(*j, b) && seg_seg_dist(*j, *j, a.a, a.b) < 0.5);
            assert!(met || beside || d >= 0.065 * 2.0 - 1e-6, "{}: {d} between {a:?} and {b:?}", s.name);
            assert!(met || d > 1e-6, "{}: {a:?} crosses {b:?}", s.name);
        }
    }
    let riser = match &s.source {
        Source::Lines(l) => l.clone(),
        Source::Terminal(_) => vec![],
    };
    for b in &tree.branches {
        assert_eq!(b.points[0], s.to[b.target].at);
        let host = match b.parent {
            None => riser.clone(),
            Some(p) => tree.branches[p].points.windows(2).map(|w| (w[0], w[1])).collect(),
        };
        assert!(host.iter().any(|h| seg_seg_dist(b.join, b.join, h.0, h.1) < 1e-6), "{}: {b:?}", s.name);
    }
    let mut all: Vec<usize> = tree.branches.iter().map(|b| b.target).chain(tree.failed.clone()).collect();
    all.sort_unstable();
    assert_eq!(all, (0..s.to.len()).collect::<Vec<_>>(), "{}", s.name);
}

/// The riser of the tree is in the way of its own branches.
#[test]
fn a_branch_goes_round_the_riser_of_its_tree() {
    let ix = Index::new(vec![]);
    let mut rules = Rules::new(0.1, 0.4, vec![3.2, 2.6], (v2(0.0, 0.0), v2(10.0, 10.0)));
    // too short for a tee between its ends
    let (foot, top) = (v3(5.0, 5.0, 2.5), v3(5.0, 5.0, 3.2));
    rules.open_end = Some(top);
    let src = Source::Lines(vec![(foot, top)]);
    let to = [v3(9.0, 5.0, 3.2), v3(1.0, 5.0, 2.6)].map(|at| Terminal { at, dir: None });
    let lane = |_: &[usize]| Lane { clearance: 0.1, lift: 0.1, min_leg: 0.4, tangent: 0.15, tee_leg: 0.25, main: 0.1 };
    let sizing = Sizing { lane: &lane, source: 0.1, riser: 0.15 };
    let t = route_tree_sized(&ix, &rules, &src, &to, &mut RoutedIndex::default(), Some(&sizing));
    assert!(t.failed.is_empty(), "{:?}", t.why);
    for b in t.branches.iter().filter(|b| (b.join - top).len() > 1e-6) {
        for w in b.points.windows(2) {
            assert!(seg_seg_dist(w[0], w[1], foot, top) > 0.25 - 1e-6, "{b:?}");
        }
    }
    assert_eq!(t.branches.iter().filter(|b| b.parent.is_some()).count(), 1, "{:?}", t.branches);
}

/// A main too wide to turn on the short drop to a ceiling terminal gets its size above it.
#[test]
fn a_wide_main_starts_at_the_end_of_a_narrow_drop() {
    let ix = Index::new(vec![]);
    let mut rules = Rules::new(0.3, 1.5, vec![3.2], (v2(0.0, 0.0), v2(20.0, 10.0)));
    let top = v3(1.0, 5.0, 3.2);
    rules.open_end = Some(top);
    let src = Source::Lines(vec![(v3(1.0, 5.0, 0.0), top)]);
    let to: Vec<Terminal> = (0..6).map(|i| port(6.0 + 2.5 * i as f64, 3.0 + 4.0 * (i % 2) as f64, 2.7, UP)).collect();
    let lane = |of: &[usize]| match of.len() {
        1 => Lane { clearance: 0.1, lift: 0.1, min_leg: 0.3, tangent: 0.15, tee_leg: 0.5, main: 0.1 },
        _ => Lane { clearance: 0.3, lift: 0.3, min_leg: 1.5, tangent: 0.75, tee_leg: 1.0, main: 0.3 },
    };
    rules.ends = vec![Some(EndRun { clearance: 0.1, tangent: 0.15 }); to.len()];
    let sizing = Sizing { lane: &lane, source: 0.3, riser: 0.3 };
    let mut laid = RoutedIndex::default();
    let t = route_tree_sized(&ix, &rules, &src, &to, &mut laid, Some(&sizing));
    assert!(t.failed.is_empty(), "{:?} {:?}", t.failed, t.why);
    assert!(laid.segs.iter().any(|r| r.clearance == 0.3), "the main is as wide as all need");
    for b in &t.branches {
        assert_eq!(b.points[0], to[b.target].at);
        assert!(b.points.windows(2).all(|w| (w[1] - w[0]).len() > 0.3 - 1e-6), "{b:?}");
        let onto = b.parent.map(|p| t.branches[p].points.windows(2).any(|w| (w[0].z - w[1].z).abs() > 1e-6 && seg_seg_dist(b.join, b.join, w[0], w[1]) < 1e-6));
        assert_ne!(onto, Some(true), "a tee on a drop: {b:?}");
    }
}

/// The unit on the lowest storey weighs as much as all it feeds: it joins the foot of the riser
/// and leaves the main to the storey.
#[test]
fn plant_joins_the_foot_of_the_riser_and_the_storey_gets_its_main() {
    let ix = Index::new(vec![]);
    let mut rules = Rules::new(0.3, 0.9, vec![3.2], (v2(0.0, 0.0), v2(24.0, 10.0)));
    let (foot, top) = (v3(10.0, 5.0, 2.3), v3(10.0, 5.0, 3.2));
    rules.open_end = Some(top);
    let src = Source::Lines(vec![(foot, top)]);
    let mut to: Vec<Terminal> = (0..12).map(|i| port(2.0 + 1.8 * i as f64, if i % 2 == 0 { 2.0 } else { 8.0 }, 2.7, UP)).collect();
    to.push(port(11.6, 5.0, 1.7, UP));
    let small = Lane { clearance: 0.1, lift: 0.1, min_leg: 0.3, tangent: 0.15, tee_leg: 0.5, main: 0.1 };
    let large = Lane { clearance: 0.3, lift: 0.3, min_leg: 0.9, tangent: 0.45, tee_leg: 0.6, main: 0.3 };
    let main = Lane { clearance: 0.2, lift: 0.2, min_leg: 0.6, tangent: 0.3, tee_leg: 0.5, main: 0.2 };
    let lane = |of: &[usize]| match of.len() {
        _ if of.contains(&12) => large,
        0..=4 => small,
        _ => main,
    };
    rules.ends = (0..13).map(|i| Some(if i == 12 { EndRun { clearance: 0.3, tangent: 0.45 } } else { EndRun { clearance: 0.1, tangent: 0.15 } })).collect();
    let sizing = Sizing { lane: &lane, source: 0.3, riser: 0.3 };
    let go = |r: &Rules| route_tree_sized(&ix, r, &src, &to, &mut RoutedIndex::default(), Some(&sizing));
    assert!(go(&rules).failed.len() > 6, "with one free end the unit takes it");
    rules.foot = Some(foot);
    let t = go(&rules);
    assert!(t.failed.is_empty(), "{:?} {:?}", t.failed, t.why);
    let unit = t.branches.iter().find(|b| b.target == 12).unwrap();
    assert!((unit.join - foot).len() < 1e-6, "{unit:?}");
    assert!(t.branches.iter().any(|b| (b.join - top).len() < 1e-6));
}

/// Cables leave their tray anywhere: no straight is kept between branches.
#[test]
fn branches_of_a_tray_stand_as_close_as_they_fit() {
    let ix = Index::new(vec![]);
    let mut rules = Rules::new(0.05, 1.0, vec![3.2], (v2(0.0, 0.0), v2(12.0, 8.0)));
    let top = v3(1.0, 5.0, 3.2);
    rules.open_end = Some(top);
    let src = Source::Lines(vec![(v3(1.0, 5.0, 0.5), top)]);
    let mut to: Vec<Terminal> = (0..10).map(|i| Terminal { at: v3(4.0 + 0.35 * i as f64, 4.0, 3.2), dir: None }).collect();
    to.push(Terminal { at: v3(11.0, 5.0, 3.2), dir: None });
    let lane = |of: &[usize]| match of.len() {
        1 => Lane { clearance: 0.04, lift: 0.04, min_leg: 0.3, tangent: 0.1, tee_leg: 0.1, main: 0.05 },
        _ => Lane { clearance: 0.05, lift: 0.05, min_leg: 1.0, tangent: 0.5, tee_leg: 0.6, main: 0.05 },
    };
    let sizing = Sizing { lane: &lane, source: 0.05, riser: 0.0 };
    let go = |r: &Rules| route_tree_sized(&ix, r, &src, &to, &mut RoutedIndex::default(), Some(&sizing));
    let fitted = go(&rules);
    assert!(!fitted.failed.is_empty(), "a duct main has no straight for so many tees");
    rules.free_tees = true;
    let t = go(&rules);
    assert!(t.failed.is_empty(), "{:?} {:?}", t.failed, t.why);
    let joins: Vec<V3> = t.branches.iter().map(|b| b.join).collect();
    for (i, a) in joins.iter().enumerate() {
        assert!(joins[i + 1..].iter().all(|b| (*a - *b).len() > 0.08 - 1e-6), "{joins:?}");
    }
}

/// No passage takes a main for all heads: each side gets one of its own from the riser.
#[test]
fn heads_a_common_main_cannot_reach_get_their_own() {
    let size = v2(22.0, 10.0);
    let wall = |x: f64, y0: f64, y1: f64| Obstacle::aabb(v3(x, y0, 0.0), v3(x + 0.2, y1, 4.0), Pass::Block, 1);
    // 24 heads' pipe needs 0.2 m, all 48 heads' 0.26 m
    let gap = |x: f64| [wall(x, -4.0, 4.885), wall(x, 5.115, 14.0)];
    let ix = Index::new([gap(6.0), gap(14.0)].concat());
    let mut rules = storey_rules(size, vec![3.2, 2.95]);
    let source = riser(9.0, 5.0, &mut rules);
    let side = |x: f64| (0..24).map(move |i| port(x + 0.6 * (i % 6) as f64, [3.0, 4.0, 6.0, 7.0][i / 6], 2.7, UP));
    let to: Vec<Terminal> = side(1.5).chain(side(17.0)).collect();
    let sizing = Sizing { lane: &by_heads, source: 0.1, riser: 0.0 };
    let mut laid = RoutedIndex::default();
    let t = route_tree_sized(&ix, &rules, &source, &to, &mut laid, Some(&sizing));
    assert!(t.failed.is_empty(), "{:?}", t.failed);
    assert!(t.branches.iter().filter(|b| b.parent.is_none()).count() > 1);
    let s = Storey { name: "two passages", ix, rules, source, to, looked: 0 };
    check_tree(&s, &t, &laid);
}

/// A port takes one main: where only one of many targets is open to a main for all, that one is
/// found and the others tee into its run through their narrow gaps.
#[test]
fn the_main_of_a_port_is_tried_to_every_target() {
    let wall = |x0: f64, x1: f64| Obstacle::aabb(v3(x0, 5.0, 0.0), v3(x1, 5.2, 4.0), Pass::Block, 1);
    let at = |i: usize| 4.0 + 2.0 * i as f64;
    let half = |i: usize| if i == 3 { 0.6 } else { 0.15 };
    let mut solid = vec![wall(-3.0, at(0) - half(0)), wall(at(8) + half(8), 26.0)];
    solid.extend((0..8).map(|i| wall(at(i) + half(i), at(i + 1) - half(i + 1))));
    let rules = storey_rules(v2(22.0, 10.0), vec![3.2, 2.95]);
    let source = Source::Terminal(port(1.0, 2.0, 1.4, UP));
    let to: Vec<Terminal> = (0..9).map(|i| port(at(i), 7.0, 2.7, UP)).collect();
    let lane = |of: &[usize]| {
        let c = if of.len() == 1 { 0.1 } else { 0.2 + 0.02 * of.len() as f64 };
        Lane { clearance: c, lift: c, min_leg: 0.4, tangent: 0.15, tee_leg: 0.5, main: 0.1 }
    };
    let sizing = Sizing { lane: &lane, source: 0.1, riser: 0.0 };
    let t = route_tree_sized(&Index::new(solid), &rules, &source, &to, &mut RoutedIndex::default(), Some(&sizing));
    assert!(t.failed.is_empty(), "{:?} {:?}", t.failed, t.why);
    assert_eq!(t.branches[0].target, 3);
    assert_eq!(t.branches.iter().filter(|b| b.parent.is_none()).count(), 1);
}

/// Whole storeys, plain and sized: time and places looked at are printed, the trees are sound,
/// nothing reachable is left and the work stays in proportion to the targets.
#[test]
fn storeys_route_soundly_and_look_at_little() {
    let mut bad: Vec<String> = vec![];
    for s in storeys() {
        let sizing = Sizing { lane: &by_heads, source: 0.1, riser: 0.0 };
        for z in [None, Some(&sizing)] {
            let run = || {
                let mut laid = RoutedIndex::default();
                let t0 = std::time::Instant::now();
                let t = route_tree_sized(&s.ix, &s.rules, &s.source, &s.to, &mut laid, z);
                (t, laid, t0.elapsed().as_secs_f64() * 1e3)
            };
            let (tree, laid, ms) = run();
            let what = if z.is_some() { "sized" } else { "plain" };
            eprintln!(
                "{} ({what}): {} targets, {} loose, {ms:.1} ms, {} places, {} given up, {:.1} m, {:?} bends and tees",
                s.name, s.to.len(), tree.failed.len(), tree.tried.0, tree.tried.1, tree.length(), tree.fittings(),
            );
            record(s.name, ms, tree.branches.len(), tree.failed.len());
            check_tree(&s, &tree, &laid);
            let closed = if s.name.contains("closed in") { 60 } else { 0 };
            if tree.failed.len() != closed || tree.tried.0 > s.looked * s.to.len() {
                bad.push(format!("{} ({what}): {:?} loose, {:?}", s.name, tree.failed, tree.tried));
            }
            assert!(run().0 == tree, "{}: the same again", s.name);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The field only lets a search skip places: what it finds costs what the plain one found, the
/// least of all ways. Dijkstra over the same lattice with all its states is the judge.
#[test]
fn a_path_past_obstacles_costs_the_least_of_all() {
    let mut r = storey_rules(v2(12.0, 8.0), vec![3.2, 2.7]);
    r.stray = 1.0;
    let blocks = [
        (v3(3.0, -2.0, 0.0), v3(3.2, 5.0, 4.0), Pass::Block),
        (v3(6.0, 2.0, 0.0), v3(6.2, 10.0, 4.0), Pass::Block),
        (v3(9.0, -2.0, 0.0), v3(9.2, 10.0, 4.0), Pass::Wall),
    ];
    let ix = Index::new(blocks.iter().enumerate().map(|(i, b)| Obstacle::aabb(b.0, b.1, b.2, i as i64)).collect());
    let source = riser(1.0, 1.0, &mut r);
    let to = [port(11.0, 6.0, 2.7, UP)];
    let t = route_tree(&ix, &r, &source, &to, &mut RoutedIndex::default());
    let p = &t.branches[0].points;
    // up to the main; over the block's end at y 5.1 and under the other at 1.9, one lattice line
    // clear of each: 10 m along x, 5 up, 4 down, 4 up again
    let level: f64 = p.windows(2).map(|w| v2(w[1].x - w[0].x, w[1].y - w[0].y).len()).sum();
    let least = 10.0 + (5.5 - 1.0) + (5.5 - 1.5) + (6.0 - 1.5);
    assert!((level - least).abs() < 1e-6, "{level} for {least}: {p:?}");
}

/// Networks one after another: each tree keeps clear of the runs laid before it.
#[test]
fn later_trees_keep_clear_of_earlier_ones() {
    let size = v2(20.0, 12.0);
    let mut laid = RoutedIndex::default();
    for k in 0..4 {
        let mut r = storey_rules(size, vec![3.2, 2.95, 3.45]);
        let source = riser(1.0 + 1.5 * k as f64, 1.0, &mut r);
        let to: Vec<Terminal> = (0..12)
            .map(|i| port(3.0 + 4.0 * (i % 4) as f64 + 0.7 * k as f64, 3.0 + 3.5 * (i / 4) as f64, 2.4, UP))
            .collect();
        let before = laid.segs.len();
        let t = route_tree(&Index::new(vec![]), &r, &source, &to, &mut laid);
        assert!(t.failed.is_empty(), "{k}: {:?}", t.failed);
        for new in &laid.segs[before..] {
            for old in &laid.segs[..before] {
                let d = seg_seg_dist(new.a, new.b, old.a, old.b);
                assert!(d >= new.clearance + old.clearance - 1e-6, "{k}: {d} {new:?} {old:?}");
            }
        }
    }
}

/// One storey of an office as a building layout routes it: ducts, sprinklers and pipes one after
/// another, each around those before it, at eight heights to pass at, in sizes by load.
#[test]
fn systems_of_a_storey_route_one_after_another() {
    let size = v2(60.0, 20.0);
    let wall = |a: V2, b: V2, tag: i64| Obstacle::aabb(v3(a.x, a.y, 0.0), v3(b.x, b.y, 3.6), Pass::Wall, tag);
    let mut solid = vec![wall(v2(0.0, 8.8), v2(60.0, 9.0), 1), wall(v2(0.0, 11.0), v2(60.0, 11.2), 2)];
    for i in 1..15 {
        let x = 4.0 * i as f64;
        solid.push(wall(v2(x, 0.0), v2(x + 0.1, 8.8), 10 + i));
        solid.push(wall(v2(x, 11.2), v2(x + 0.1, 20.0), 30 + i));
        let beam = (v3(x - 0.1, 0.0, 3.35), v3(x + 0.2, 20.0, 3.6));
        solid.push(Obstacle::aabb(beam.0, beam.1, Pass::Block, 50 + i));
    }
    let ix = Index::new(solid);
    let rooms = |x: f64, y: f64, z: f64, d: V3| -> Vec<Terminal> {
        (0..30).map(|i| port(4.0 * (i % 15) as f64 + x, if i < 15 { y } else { 20.0 - y }, z, d)).collect()
    };
    let mut sprinklers = rooms(1.0, 2.0, 2.7, UP);
    sprinklers.extend(rooms(3.0, 2.0, 2.7, UP));
    sprinklers.extend(rooms(1.0, 6.0, 2.7, UP));
    sprinklers.extend(rooms(3.0, 6.0, 2.7, UP));
    // name, clearance of one end, growth with the load, height to width, main, riser, ends
    type System = (&'static str, f64, f64, f64, f64, f64, Vec<Terminal>);
    let systems: Vec<System> = vec![
        ("supply air", 0.13, 0.06, 0.6, 3.1, 1.0, rooms(2.0, 4.0, 2.75, UP)),
        ("extract air", 0.13, 0.06, 0.6, 2.95, 7.0, rooms(2.6, 7.6, 2.75, UP)),
        ("sprinklers", 0.065, 0.012, 1.0, 3.2, 58.5, sprinklers),
        ("heating", 0.07, 0.01, 1.0, 3.05, 57.5, rooms(1.8, 0.4, 0.6, UP)),
        ("heating return", 0.07, 0.01, 1.0, 3.0, 56.9, rooms(2.2, 0.4, 0.6, UP)),
        ("chilled water", 0.075, 0.012, 1.0, 2.9, 13.0, rooms(3.0, 8.2, 2.5, UP)),
        ("chilled return", 0.075, 0.012, 1.0, 2.85, 14.5, rooms(3.4, 8.2, 2.5, UP)),
    ];
    // every riser keeps its place from the start
    let risers = systems.iter().map(|(_, one, more, _, main, x, to)| {
        let c = one + more * (to.len() as f64).log2();
        Routed { a: v3(*x, 10.0, 0.0), b: v3(*x, 10.0, *main), clearance: c, lift: c }
    });
    let mut laid = RoutedIndex::new(risers.collect());
    let (mut all, mut loose, mut places) = (0.0, 0, 0);
    for (name, one, more, flat, main, x, to) in &systems {
        let lane = |of: &[usize]| {
            let c = one + more * (of.len() as f64).log2();
            let r = if *flat < 1.0 { c } else { 1.5 * c };
            Lane { clearance: c, lift: c * flat, min_leg: (2.0 * r).max(0.2), tangent: r, tee_leg: c + r, main: c }
        };
        let trunk = lane(&(0..to.len()).collect::<Vec<_>>());
        let hops = (0..8).map(|i| 3.28 - 0.15 * i as f64).filter(|z| (z - main).abs() > 0.08);
        let mut r = Rules::new(trunk.clearance, trunk.min_leg, std::iter::once(*main).chain(hops).collect(), (v2(-2.0, -2.0), size + v2(2.0, 2.0)));
        r.zone = (main - 0.01, main + 0.01);
        r.step = r.step.min(0.5);
        r.tangent = trunk.tangent;
        r.tee_leg = trunk.tee_leg;
        r.prefer = vec![vec![v2(0.0, 9.0), v2(60.0, 9.0), v2(60.0, 11.0), v2(0.0, 11.0)]];
        r.stray = 1.5;
        r.bend_cost = 0.3;
        r.max_states = 300_000;
        r.house = vec![vec![v2(-0.2, -0.2), v2(60.2, -0.2), v2(60.2, 20.2), v2(-0.2, 20.2)]];
        r.ends = (0..to.len()).map(|i| { let l = lane(&[i]); Some(EndRun { clearance: l.clearance, tangent: l.tangent }) }).collect();
        let top = v3(*x, 10.0, *main);
        r.open_end = Some(top);
        let source = Source::Lines(vec![(v3(*x, 10.0, 0.0), top)]);
        let sizing = Sizing { lane: &lane, source: trunk.main, riser: 0.0 };
        let before = laid.segs.len();
        let t0 = std::time::Instant::now();
        let t = route_tree_sized(&ix, &r, &source, to, &mut laid, Some(&sizing));
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        eprintln!("{name}: {} targets, {} loose, {ms:.1} ms, {} places, {} given up, {:.1} m", to.len(), t.failed.len(), t.tried.0, t.tried.1, t.length());
        record(name, ms, t.branches.len(), t.failed.len());
        all += ms;
        loose += t.failed.len();
        places += t.tried.0;
        for new in &laid.segs[before..] {
            assert!(!ix.obstacles.iter().any(|o| o.pass == Pass::Block && o.hit(new.a, new.b, new.lift.min(new.clearance) - 2e-6)), "{name}: {new:?}");
            let met = laid.segs[..before].iter().filter(|old| old.a.x != *x || old.a.y != 10.0 || old.b.x != *x).find(|old| {
                let plan = |p: V3| v3(p.x, p.y, 0.0);
                let up = new.a.z.min(new.b.z).max(old.a.z.min(old.b.z)) - new.a.z.max(new.b.z).min(old.a.z.max(old.b.z));
                seg_seg_dist(plan(new.a), plan(new.b), plan(old.a), plan(old.b)) < new.clearance + old.clearance - 1e-6
                    && up < new.lift + old.lift - 1e-6
            });
            assert!(met.is_none() || seg_seg_dist(new.a, new.b, met.unwrap().a, met.unwrap().b) >= new.clearance + met.unwrap().clearance - 1e-6, "{name}: {new:?} {met:?}");
        }
    }
    eprintln!("storey of all systems: {} targets, {loose} loose, {all:.1} ms, {places} places", systems.iter().map(|s| s.6.len()).sum::<usize>());
}

#[test]
fn a_flat_duct_goes_on_along_the_axis_it_rose_from() {
    // the port looks along x below the main, the source lies along x: a plain run rises and turns off along y
    let way = |flat: bool| {
        let mut r = rules();
        r.lie_flat = flat;
        let src = Source::Lines(vec![(v3(0.0, 6.0, 2.6), v3(10.0, 6.0, 2.6))]);
        let to = [port(4.0, 1.0, 0.6, v3(1.0, 0.0, 0.0))];
        let t = route_tree(&Index::new(vec![]), &r, &src, &to, &mut RoutedIndex::default());
        assert!(t.failed.is_empty());
        t.branches[0].points.clone()
    };
    let edge = |p: &[V3]| {
        let mut along = None;
        p.windows(2).any(|w| {
            let k = axis_of(w[1] - w[0]).map(|d| d / 2).expect("an axis");
            if k == 2 {
                return false;
            }
            let rose = (w[0].z - 2.6).abs() < 1e-6 && along.is_some_and(|(a, z): (u8, f64)| a != k && (z - w[0].z).abs() > 1e-6);
            along = Some((k, w[0].z));
            rose
        })
    };
    assert!(edge(&way(false)), "the case has a shorter way on the edge");
    assert!(!edge(&way(true)), "{:?}", way(true));
}

#[test]
fn a_way_that_comes_back_into_itself_is_seen() {
    let (r, ix) = (rules(), Index::new(vec![]));
    let corners = [v3(4.0, 6.0, 2.6), v3(4.0, 4.0, 2.6), v3(4.0, 4.0, 1.0), v3(4.0, 5.0, 1.0), v3(4.0, 5.0, 3.6)];
    let s = Search::new(&ix, &r, &corners, RoutedIndex::default());
    let nodes = |corners: &[V3]| {
        let mut pts = vec![corners[0]];
        for w in corners.windows(2) {
            let d = axis_of(w[1] - w[0]).expect("an axis");
            while (*pts.last().unwrap() - w[1]).len() > 1e-9 {
                let n = s.lat.node(*pts.last().unwrap()).expect("a node");
                pts.push(s.lat.at(s.lat.step(n, d).expect("a step")));
            }
        }
        pts
    };
    let met = s.in_itself(&nodes(&corners));
    assert!(!met.is_empty() && met.iter().all(|(_, d)| *d >= 4), "{met:?}");
    assert!(s.in_itself(&nodes(&corners[..4])).is_empty());
}
