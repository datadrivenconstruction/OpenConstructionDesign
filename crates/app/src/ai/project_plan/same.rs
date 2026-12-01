// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which stored element a planned one is. Each pairs with one at most, by the strongest reason
//! that names it alone: the same intent, then the same place, then the same key. Keys that are
//! both known and differ are two elements, and a place is shared only where half of each route
//! runs on the other. Two candidates alike are no match: the planned one is new, the stored one
//! goes and the card names it.

use std::collections::{BTreeMap, HashMap};

/// Step of the points taken along a route, and how near a point counts as the same place, m.
const STEP: f64 = 0.1;
const NEAR: f64 = 0.1;
/// The part of either route that has to run on the other one.
const SHARE: f64 = 0.5;
/// How near an element without a route stands in the same place, m.
const SPOT: f64 = 0.001;

pub(super) type P3 = (f64, f64, f64);

/// One element of either side.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct One {
    pub intent: u64,
    /// What the element serves or stands for, when the plan can tell it from the others.
    pub key: Option<u64>,
    /// Elements of different classes never stand in the same place.
    pub class: String,
    /// The route, or the one point of an element without one; none: the place is not known.
    pub points: Vec<P3>,
}

/// The stored element of every planned one.
pub(super) fn pair(old: &[One], new: &[One]) -> Vec<Option<usize>> {
    let mut of = vec![None; new.len()];
    let mut free = vec![true; old.len()];
    // elements of one intent are copies of each other: in order, as they were stored
    let mut by: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, o) in old.iter().enumerate().rev() {
        by.entry(o.intent).or_default().push(i);
    }
    for (j, n) in new.iter().enumerate() {
        if let Some(i) = by.get_mut(&n.intent).and_then(Vec::pop) {
            of[j] = Some(i);
            free[i] = false;
        }
    }
    let found = by_place(old, new, &free, &of);
    take(found, &mut of, &mut free);
    let found = by_key(old, new, &free, &of);
    take(found, &mut of, &mut free);
    of
}

fn take(found: Vec<(usize, usize)>, of: &mut [Option<usize>], free: &mut [bool]) {
    for (i, j) in found {
        of[j] = Some(i);
        free[i] = false;
    }
}

/// Keys one element of each side has, when both are left: a key counts every element of its side.
fn by_key(old: &[One], new: &[One], free: &[bool], of: &[Option<usize>]) -> Vec<(usize, usize)> {
    let alone = |side: &[One]| {
        let mut m: BTreeMap<u64, Option<usize>> = BTreeMap::new();
        for (i, o) in side.iter().enumerate() {
            if let Some(k) = o.key {
                m.entry(k).and_modify(|x| *x = None).or_insert(Some(i));
            }
        }
        m
    };
    let news = alone(new);
    alone(old)
        .into_iter()
        .filter_map(|(k, i)| Some((i?, (*news.get(&k)?)?)))
        .filter(|&(i, j)| free[i] && of[j].is_none())
        .collect()
}

/// Both keys are known and name two elements.
pub(super) fn differ(a: Option<u64>, b: Option<u64>) -> bool {
    a.zip(b).is_some_and(|(a, b)| a != b)
}

/// Points along the route every [`STEP`], ends included.
fn samples(p: &[P3]) -> Vec<P3> {
    if p.len() == 1 {
        return p.to_vec();
    }
    let mut out = vec![];
    for w in p.windows(2) {
        let (a, b) = (w[0], w[1]);
        let d = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
        let len = (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt();
        let n = (len / STEP).ceil().max(1.0) as usize;
        for k in 0..=n {
            let t = k as f64 / n as f64;
            out.push((a.0 + d.0 * t, a.1 + d.1 * t, a.2 + d.2 * t));
        }
    }
    out
}

type Cell = (i64, i64, i64);
/// An element of one side: its number, class and points.
type Side<'a> = (usize, &'a str, Vec<P3>);
/// Points of one side by class and cell.
type Grid<'a> = HashMap<(&'a str, Cell), Vec<(usize, P3)>>;

fn cell(p: P3) -> Cell {
    let c = |x: f64| (x / NEAR).floor() as i64;
    (c(p.0), c(p.1), c(p.2))
}

fn grid<'a>(v: &[Side<'a>]) -> Grid<'a> {
    let mut g: Grid<'a> = HashMap::new();
    for (i, class, pts) in v {
        for p in pts {
            g.entry((*class, cell(*p))).or_default().push((*i, *p));
        }
    }
    g
}

/// For every point of a side, each element of the other side it stands on.
fn count<'a>(side: &[Side<'a>], other: &Grid<'a>, put: &mut dyn FnMut(usize, usize)) {
    for (i, class, pts) in side {
        let near = if pts.len() == 1 { SPOT } else { NEAR };
        for p in pts {
            let c = cell(*p);
            let mut on: Vec<usize> = vec![];
            for n in 0..27 {
                let at = (c.0 + n % 3 - 1, c.1 + n / 3 % 3 - 1, c.2 + n / 9 - 1);
                for (j, q) in other.get(&(*class, at)).into_iter().flatten() {
                    let d = (q.0 - p.0).powi(2) + (q.1 - p.1).powi(2) + (q.2 - p.2).powi(2);
                    if d < near * near {
                        on.push(*j);
                    }
                }
            }
            on.sort_unstable();
            on.dedup();
            for j in on {
                put(*i, j);
            }
        }
    }
}

/// Elements left over that share more of their place with each other than with anything else.
fn by_place(old: &[One], new: &[One], free: &[bool], of: &[Option<usize>]) -> Vec<(usize, usize)> {
    fn left<'a>(v: &'a [One], open: impl Fn(usize) -> bool) -> Vec<Side<'a>> {
        let known = v.iter().enumerate().filter(|(i, o)| open(*i) && !o.points.is_empty());
        known.map(|(i, o)| (i, o.class.as_str(), samples(&o.points))).collect()
    }
    let a = left(old, |i| free[i]);
    let b = left(new, |j| of[j].is_none());
    let len = |side: &[Side<'_>]| -> BTreeMap<usize, usize> { side.iter().map(|s| (s.0, s.2.len())).collect() };
    let (la, lb) = (len(&a), len(&b));
    // how many points of either one stand on the other
    let mut n: BTreeMap<(usize, usize), (usize, usize)> = BTreeMap::new();
    count(&a, &grid(&b), &mut |i, j| n.entry((i, j)).or_default().0 += 1);
    count(&b, &grid(&a), &mut |j, i| n.entry((i, j)).or_default().1 += 1);
    let shares = |x: usize, of: usize| x as f64 >= SHARE * of as f64;
    let sure = |i: usize, j: usize| {
        let (x, y) = n.get(&(i, j)).copied().unwrap_or_default();
        shares(x, la[&i]) && shares(y, lb[&j]) && !differ(old[i].key, new[j].key)
    };
    // the best partner of each side with its score; `None` once another one ties with it
    type Best = BTreeMap<usize, (usize, Option<usize>)>;
    let put = |m: &mut Best, at: usize, n: usize, with: usize| {
        let e = m.entry(at).or_insert((0, None));
        if n > e.0 {
            *e = (n, Some(with));
        } else if n == e.0 {
            e.1 = None;
        }
    };
    let (mut ahead, mut back) = (Best::new(), Best::new());
    for ((i, j), (x, y)) in &n {
        put(&mut ahead, *i, x + y, *j);
        put(&mut back, *j, x + y, *i);
    }
    ahead
        .into_iter()
        .filter_map(|(i, (_, j))| j.map(|j| (i, j)))
        .filter(|(i, j)| back.get(j).is_some_and(|b| b.1 == Some(*i)) && sure(*i, *j))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(intent: u64, key: Option<u64>, points: &[P3]) -> One {
        One { intent, key, class: "CW|1|pipe".into(), points: points.to_vec() }
    }

    const A: [P3; 2] = [(0.0, 0.0, 3.0), (5.0, 0.0, 3.0)];
    const B: [P3; 2] = [(0.0, 2.0, 3.0), (5.0, 2.0, 3.0)];

    #[test]
    fn the_same_intent_comes_first_and_one_to_one() {
        let old = [run(7, None, &A), run(7, None, &A), run(8, None, &B)];
        let new = [run(8, None, &B), run(7, None, &A), run(7, None, &A), run(7, None, &A)];
        assert_eq!(pair(&old, &new), [Some(2), Some(0), Some(1), None]);
    }

    #[test]
    fn a_longer_route_in_the_same_place_is_the_same_run() {
        let old = [run(1, None, &A), run(2, None, &B)];
        let new = [run(3, None, &[B[0], (9.0, 2.0, 3.0)]), run(4, None, &[A[0], (9.0, 0.0, 3.0)])];
        assert_eq!(pair(&old, &new), [Some(1), Some(0)]);
    }

    #[test]
    fn the_place_goes_before_the_key_and_the_key_takes_what_is_left() {
        let far: [P3; 2] = [(0.0, 50.0, 3.0), (5.0, 50.0, 3.0)];
        let old = [run(1, Some(10), &A), run(2, Some(11), &B)];
        let new = [run(3, Some(11), &A), run(4, Some(10), &far)];
        assert_eq!(pair(&old, &new), [Some(1), Some(0)], "a run of another key takes no place");
        let new = [run(3, Some(11), &far), run(4, None, &A)];
        assert_eq!(pair(&old, &new), [Some(1), Some(0)]);
    }

    #[test]
    fn two_candidates_alike_are_no_match() {
        let old = [run(1, None, &A)];
        let halves = [run(2, None, &[A[0], (2.05, 0.0, 3.0)]), run(3, None, &[(2.95, 0.0, 3.0), A[1]])];
        assert_eq!(pair(&old, &halves), [None, None]);
        let old = [run(1, Some(5), &[]), run(2, Some(5), &[])];
        assert_eq!(pair(&old, &[run(3, Some(5), &[])]), [None]);
        let old = [run(1, Some(5), &[])];
        assert_eq!(pair(&old, &[run(3, Some(5), &[]), run(4, Some(5), &[])]), [None, None]);
    }

    #[test]
    fn another_class_or_no_shared_place_is_no_match() {
        let old = [run(1, None, &A)];
        let other = One { class: "HW|1|pipe".into(), ..run(2, None, &A) };
        assert_eq!(pair(&old, &[other]), [None]);
        assert_eq!(pair(&old, &[run(2, None, &B)]), [None]);
    }

    #[test]
    fn an_element_without_a_route_stands_on_its_point() {
        let old = [run(1, None, &[(1.0, 1.0, 0.0)]), run(2, None, &[(1.05, 1.0, 0.0)])];
        let new = [run(3, None, &[(1.05, 1.0, 0.0)]), run(4, None, &[(1.0, 1.0, 0.0)])];
        assert_eq!(pair(&old, &new), [Some(1), Some(0)]);
        assert_eq!(pair(&old, &[run(5, None, &[(1.02, 1.0, 0.0)])]), [None]);
    }

    #[test]
    fn a_record_of_an_earlier_program_reads_without_a_key() {
        use super::super::Rec;
        let line = "7 comp 12 00000000000000ab 00000000000000cd";
        let (rel, r) = Rec::parse(line).unwrap();
        assert_eq!((rel, r.key), (7, None));
        assert_eq!(r.line(7), line);
        let keyed = Rec { key: Some(0xef), ..r };
        assert_eq!(Rec::parse(&keyed.line(7)), Some((7, keyed.clone())));
    }
}
