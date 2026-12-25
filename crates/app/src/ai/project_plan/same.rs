// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which of the stored runs a revision would replace is which of the planned ones it would
//! build. The connectors on both sides of a run name it wherever it is; without that name, keys
//! that differ never pair, a place is shared where at least half of each route runs
//! on the other, and whatever leaves a doubt pairs nothing.

use super::What;
use std::collections::{BTreeSet, HashMap, HashSet};

/// How far apart two segments of one place are, m.
const NEAR: f64 = 0.1;
/// The part of either route that has to run on the other one.
const SHARE: f64 = 0.5;
/// How far an end of a run moves with the connector it serves, m.
const STAYS: f64 = 1.0;
/// Step of the points that put a segment into cells of [`CELL`]: what two segments share lies
/// within a step of both, so a cell and its neighbours hold every segment that counts.
const STEP: f64 = 0.8;
const CELL: f64 = 2.0;

pub(super) type P3 = (f64, f64, f64);

/// One run of either side, its points in the frame of its level.
#[derive(Clone, Debug)]
pub(super) struct One {
    pub what: What,
    pub points: Vec<P3>,
}

fn sub(a: P3, b: P3) -> P3 {
    (a.0 - b.0, a.1 - b.1, a.2 - b.2)
}

fn dot(a: P3, b: P3) -> f64 {
    a.0 * b.0 + a.1 * b.1 + a.2 * b.2
}

fn len(a: P3) -> f64 {
    dot(a, a).sqrt()
}

fn at(p: P3, d: P3, t: f64) -> P3 {
    (p.0 + d.0 * t, p.1 + d.1 * t, p.2 + d.2 * t)
}

fn route(p: &[P3]) -> f64 {
    p.windows(2).map(|w| len(sub(w[1], w[0]))).sum()
}

/// Length two segments run along each other; nothing where they only touch or cross.
fn shared(a: (P3, P3), b: (P3, P3)) -> f64 {
    let (da, db) = (sub(a.1, a.0), sub(b.1, b.0));
    let (la, lb) = (len(da), len(db));
    if la < 1e-9 || lb < 1e-9 {
        return 0.0;
    }
    let u = at((0.0, 0.0, 0.0), da, 1.0 / la);
    // across rather than along
    if dot(u, db).abs() < 0.9 * lb {
        return 0.0;
    }
    let (s0, s1) = (dot(sub(b.0, a.0), u), dot(sub(b.1, a.0), u));
    let (lo, hi) = (s0.min(s1).max(0.0), s0.max(s1).min(la));
    if hi <= lo {
        return 0.0;
    }
    let off = |s: f64| len(sub(at(b.0, db, (s - s0) / (s1 - s0)), at(a.0, u, s)));
    if off(lo) <= NEAR && off(hi) <= NEAR {
        hi - lo
    } else {
        0.0
    }
}

type Cell = (u64, i64, i64, i64);

fn cells(class: u64, s: (P3, P3)) -> HashSet<Cell> {
    let d = sub(s.1, s.0);
    let n = (len(d) / STEP).ceil().max(1.0) as usize;
    let c = |x: f64| (x / CELL).floor() as i64;
    (0..=n)
        .map(|k| {
            let p = at(s.0, d, k as f64 / n as f64);
            (class, c(p.0), c(p.1), c(p.2))
        })
        .collect()
}

/// The runs that share half of their route with each other, from both sides.
fn places(old: &[One], new: &[One]) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let mut grid: HashMap<Cell, Vec<(usize, usize)>> = HashMap::new();
    for (i, o) in old.iter().enumerate() {
        for (k, w) in o.points.windows(2).enumerate() {
            for c in cells(o.what.class, (w[0], w[1])) {
                grid.entry(c).or_default().push((i, k));
            }
        }
    }
    let was: Vec<f64> = old.iter().map(|o| route(&o.points)).collect();
    let mut of_old: Vec<Vec<usize>> = vec![vec![]; old.len()];
    let mut of_new: Vec<Vec<usize>> = vec![vec![]; new.len()];
    for (j, n) in new.iter().enumerate() {
        let mut on: HashMap<usize, f64> = HashMap::new();
        for w in n.points.windows(2) {
            // in order: the sum of the lengths is the same on every run
            let mut seen: BTreeSet<(usize, usize)> = BTreeSet::new();
            for c in cells(n.what.class, (w[0], w[1])) {
                for k in 0..27i64 {
                    let near = (c.0, c.1 + k % 3 - 1, c.2 + k / 3 % 3 - 1, c.3 + k / 9 - 1);
                    seen.extend(grid.get(&near).into_iter().flatten().copied());
                }
            }
            for (i, s) in seen {
                let p = &old[i].points;
                *on.entry(i).or_default() += shared((w[0], w[1]), (p[s], p[s + 1]));
            }
        }
        let now = route(&n.points);
        for (i, l) in on {
            let differ = old[i].what.key.zip(n.what.key).is_some_and(|(a, b)| a != b);
            if l > 0.0 && l >= SHARE * was[i] && l >= SHARE * now && !differ {
                of_old[i].push(j);
                of_new[j].push(i);
            }
        }
    }
    (of_old, of_new)
}

/// The place of every key one run alone has; none where several have it.
fn alone(side: &[One], key: fn(&What) -> Option<u64>) -> HashMap<u64, Option<usize>> {
    let mut m: HashMap<u64, Option<usize>> = HashMap::new();
    for (i, o) in side.iter().enumerate() {
        if let Some(k) = key(&o.what) {
            m.entry(k).and_modify(|x| *x = None).or_insert(Some(i));
        }
    }
    m
}

/// An end of one run is near an end of the other.
fn stays(a: &[P3], b: &[P3]) -> bool {
    let ends = |p: &[P3]| -> Vec<P3> { p.first().into_iter().chain(p.last()).copied().collect() };
    let b = ends(b);
    ends(a).into_iter().any(|x| b.iter().any(|y| len(sub(x, *y)) <= STAYS))
}

/// The stored run of every planned one. `stay`: runs that stay as they are, on both sides.
pub(super) fn pair(old: &[One], new: &[One], stay: &[One]) -> Vec<Option<usize>> {
    let busy: &HashSet<u64> = &stay.iter().flat_map(|o| [o.what.key, o.what.sides]).flatten().collect();
    let (was, now) = (alone(old, |w| w.sides), alone(new, |w| w.sides));
    let named = |(j, n): (usize, &One)| {
        let k = n.what.sides.filter(|k| !busy.contains(k) && now.get(k) == Some(&Some(j)))?;
        was.get(&k).copied().flatten().filter(|&i| old[i].what.class == n.what.class)
    };
    let mut of: Vec<Option<usize>> = new.iter().enumerate().map(named).collect();
    // a name from one end only holds where no place speaks against it
    let one_end = |w: &What| w.sides.is_some_and(|k| k % 2 == 1);
    if new.iter().zip(&of).any(|(n, i)| i.is_some() && one_end(&n.what)) {
        let (of_old, of_new) = places(old, new);
        for (j, i) in of.iter_mut().enumerate().filter(|(j, _)| one_end(&new[*j].what)) {
            *i = i.filter(|&i| {
                (of_new[j].is_empty() || of_new[j].contains(&i)) && (of_old[i].is_empty() || of_old[i].contains(&j))
            });
        }
    }
    let done: HashSet<usize> = of.iter().flatten().copied().collect();
    let left: Vec<usize> = (0..old.len()).filter(|i| !done.contains(i)).collect();
    let open: Vec<usize> = (0..new.len()).filter(|&j| of[j].is_none()).collect();
    let pick = |side: &[One], of: &[usize]| -> Vec<One> { of.iter().map(|&i| side[i].clone()).collect() };
    for (j, i) in open.iter().zip(by_place(&pick(old, &left), &pick(new, &open), busy)) {
        of[*j] = i.map(|i| left[i]);
    }
    lifted(old, new, stay, &mut of);
    of
}

fn height(p: &[P3]) -> f64 {
    p.iter().map(|q| q.2).sum::<f64>() / p.len().max(1) as f64
}

/// Under a higher ceiling a run is in its place in plan alone. Told by it only where neither side
/// has a place of its own height, a doubt left there stays one, and where no other run of either
/// side, paired or not, is there in plan: one above the other may be either.
fn lifted(old: &[One], new: &[One], stay: &[One], of: &mut [Option<usize>]) {
    let done: HashSet<usize> = of.iter().flatten().copied().collect();
    if done.len() == old.len() || of.iter().all(Option::is_some) {
        return;
    }
    let flat = |side: &[One]| -> Vec<One> {
        side.iter().map(|o| One { what: o.what, points: o.points.iter().map(|p| (p.0, p.1, 0.0)).collect() }).collect()
    };
    let (told_old, told_new) = places(old, new);
    let (was, now, stay) = (flat(old), flat(new), flat(stay));
    let (of_old, of_new) = places(&was, &now);
    let (by_old, by_new) = (places(&was, &stay).0, places(&stay, &now).1);
    for (j, to) in of.iter_mut().enumerate().filter(|(_, to)| to.is_none()) {
        let [i] = of_new[j][..] else { continue };
        let told = !told_new[j].is_empty() || !told_old[i].is_empty();
        let one = !told && of_old[i].len() == 1 && !done.contains(&i) && by_old[i].is_empty() && by_new[j].is_empty();
        if one && (height(&old[i].points) - height(&new[j].points)).abs() <= STAYS {
            *to = Some(i);
        }
    }
}

/// The same for runs without a name of their own.
fn by_place(old: &[One], new: &[One], busy: &HashSet<u64>) -> Vec<Option<usize>> {
    let (of_old, of_new) = places(old, new);
    let (was, now) = (alone(old, |w| w.key), alone(new, |w| w.key));
    let mut of: Vec<Option<usize>> = vec![None; new.len()];
    // stored runs more than one reason names
    let mut doubt: HashSet<usize> = HashSet::new();
    for (j, n) in new.iter().enumerate() {
        // one place on each side
        if let [i] = of_new[j][..] {
            if of_old[i].len() == 1 {
                of[j] = Some(i);
            }
        }
        let key = n.what.key.filter(|k| !busy.contains(k) && now.get(k) == Some(&Some(j)));
        let Some(i) = key.and_then(|k| was.get(&k).copied().flatten()) else { continue };
        let agree = (of_new[j].is_empty() || of_new[j].contains(&i)) && (of_old[i].is_empty() || of_old[i].contains(&j));
        if !agree {
            doubt.insert(i);
            of[j] = None;
        } else if old[i].what.class == n.what.class && (of_new[j].contains(&i) || stays(&old[i].points, &n.points)) {
            of[j] = Some(i);
        }
    }
    let mut times: HashMap<usize, usize> = HashMap::new();
    for i in of.iter().flatten() {
        *times.entry(*i).or_default() += 1;
    }
    of.into_iter().map(|i| i.filter(|i| times.get(i) == Some(&1) && !doubt.contains(i))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(key: Option<u64>, points: &[P3]) -> One {
        One { what: What { class: 1, key, sides: None }, points: points.to_vec() }
    }

    fn of(old: &[One], new: &[One]) -> Vec<Option<usize>> {
        pair(old, new, &[])
    }

    const A: [P3; 2] = [(0.0, 0.0, 3.0), (5.0, 0.0, 3.0)];
    const B: [P3; 2] = [(0.0, 2.0, 3.0), (5.0, 2.0, 3.0)];

    #[test]
    fn neighbour_runs_that_share_one_point_are_two_runs() {
        for l in [0.02, 0.1, 0.5, 5.0] {
            let gone = run(None, &[(0.0, 0.0, 3.0), (l, 0.0, 3.0)]);
            let on = run(None, &[(l, 0.0, 3.0), (2.0 * l, 0.0, 3.0)]);
            let turn = run(None, &[(l, 0.0, 3.0), (l, l, 3.0)]);
            let up = run(None, &[(l, 0.0, 3.0), (l, 0.0, 3.0 + l)]);
            assert_eq!(of(&[gone], &[on, turn, up]), [None, None, None], "{l}");
        }
    }

    #[test]
    fn half_of_each_route_is_the_same_place_and_less_is_not() {
        let to = |x: f64| run(None, &[A[0], (x, 0.0, 3.0)]);
        assert_eq!(of(&[to(5.0)], &[to(9.0)]), [Some(0)]);
        assert_eq!(of(&[to(5.0)], &[to(11.0)]), [None]);
        assert_eq!(of(&[to(11.0)], &[to(5.0)]), [None]);
        // drawn from the other end, with a point in the middle
        assert_eq!(of(&[to(5.0)], &[run(None, &[A[1], (2.0, 0.0, 3.0), A[0]])]), [Some(0)]);
    }

    #[test]
    fn keys_that_differ_never_pair() {
        assert_eq!(of(&[run(Some(10), &A)], &[run(Some(11), &A)]), [None]);
        assert_eq!(of(&[run(Some(10), &A)], &[run(None, &A)]), [Some(0)]);
    }

    #[test]
    fn another_class_never_pairs() {
        let mut other = run(Some(10), &A);
        other.what.class = 2;
        assert_eq!(of(&[run(Some(10), &A)], &[other]), [None]);
    }

    #[test]
    fn a_key_both_sides_have_once_goes_with_its_connector_and_no_further() {
        let near = run(Some(10), &[(0.0, 0.5, 3.0), (5.0, 0.5, 3.0)]);
        let old = [run(Some(10), &A)];
        assert_eq!(of(&old, std::slice::from_ref(&near)), [Some(0)]);
        assert_eq!(of(&old, &[run(Some(10), &B)]), [None], "another place");
        assert_eq!(of(&old, &[near.clone(), near.clone()]), [None, None], "twice");
        assert_eq!(pair(&old, &[near], &[run(Some(10), &B)]), [None], "a standing run has it");
    }

    #[test]
    fn a_doubt_pairs_nothing() {
        // two stored runs in one place
        assert_eq!(of(&[run(None, &A), run(None, &A)], &[run(None, &A)]), [None]);
        // the key names one run and the place another
        let near = run(Some(10), &[(0.0, 0.5, 3.0), (5.0, 0.5, 3.0)]);
        assert_eq!(of(&[run(Some(10), &A)], &[run(None, &A), near]), [None, None]);
    }

    #[test]
    fn a_run_between_the_same_connectors_is_the_same_run_wherever_it_is() {
        let on = |sides: u64, points: &[P3]| One { what: What { class: 1, key: None, sides: Some(sides) }, points: points.to_vec() };
        const FAR: [P3; 2] = [(9.0, 9.0, 3.0), (9.0, 14.0, 3.0)];
        // each stands where the other one stood
        assert_eq!(of(&[on(2, &A), on(4, &B)], &[on(2, &B), on(4, &A)]), [Some(0), Some(1)]);
        assert_eq!(of(&[on(2, &A)], &[on(2, &FAR)]), [Some(0)]);
        assert_eq!(of(&[on(2, &A)], &[on(2, &FAR), on(2, &B)]), [None, None], "twice");
        assert_eq!(pair(&[on(2, &A)], &[on(2, &FAR)], &[on(2, &B)]), [None], "a standing run has it");
        // a branch more between them: the place decides
        assert_eq!(of(&[on(2, &A)], &[on(6, &A)]), [Some(0)]);
    }

    #[test]
    fn a_run_under_a_higher_ceiling_is_the_same_run() {
        let up = |r: &[P3], h: f64| run(None, &r.iter().map(|p| (p.0, p.1, p.2 + h)).collect::<Vec<_>>());
        assert_eq!(of(&[run(None, &A), run(None, &B)], &[up(&B, 0.3), up(&A, 0.3)]), [Some(1), Some(0)]);
        assert_eq!(of(&[run(None, &A)], &[up(&A, 1.5)]), [None], "too far up");
        // one above the other: which of them went up is not known
        assert_eq!(of(&[run(None, &A), up(&A, 0.5)], &[up(&A, 0.8)]), [None]);
        // the lower one now stands where the upper one stood: the upper one is not the lower
        assert_eq!(of(&[run(None, &A), up(&A, 0.3)], &[up(&A, 0.3), up(&A, 0.6)])[1], None);
        assert_eq!(pair(&[run(None, &A)], &[up(&A, 0.6)], &[up(&A, 0.3)]), [None], "nor beside one that stays");
        // the place taken by one that did not move is no reason for another
        assert_eq!(of(&[run(None, &A)], &[run(None, &A), up(&A, 0.3)]), [Some(0), None]);
    }

    /// From one connector to an open end, the first run cut in two: the names move on by one.
    #[test]
    fn a_name_from_one_end_gives_way_to_the_place() {
        let on = |sides: u64, a: f64, b: f64| One {
            what: What { class: 1, key: None, sides: Some(sides) },
            points: vec![(a, 0.0, 3.0), (b, 0.0, 3.0)],
        };
        let old = [on(1, 0.0, 4.0), on(3, 4.0, 8.0), on(5, 8.0, 12.0)];
        let new = [on(1, 0.0, 1.0), on(3, 1.0, 4.0), on(5, 4.0, 8.0), on(7, 8.0, 12.0)];
        assert_eq!(of(&old, &new), [None, Some(0), Some(1), Some(2)]);
        // moved away as a whole it is known by the name
        let far = |o: &One| One { points: o.points.iter().map(|p| (p.0, 9.0, p.2)).collect(), ..o.clone() };
        assert_eq!(of(&old, &old.iter().map(far).collect::<Vec<_>>()), [Some(0), Some(1), Some(2)]);
    }

    /// The runs of a tower, 250 to a storey on 100 storeys, all a little longer.
    #[test]
    fn a_tower_of_runs_is_paired_without_a_walk_over_all_pairs() {
        let side = |l: f64| -> Vec<One> {
            let one = |n: usize| {
                let (k, i) = (n / 250, n % 250);
                let (x, y, z) = ((i % 25) as f64 * 3.0, (i / 25) as f64 * 3.0, k as f64 * 3.0);
                One { what: What { class: 7, ..What::default() }, points: vec![(x, y, z), (x + l, y, z)] }
            };
            (0..25_000).map(one).collect()
        };
        let (old, new) = (side(2.0), side(2.5));
        let t = web_time::Instant::now();
        let of = of(&old, &new);
        assert!(of.iter().enumerate().all(|(j, i)| *i == Some(j)));
        assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
    }
}
