// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::project::{build_project, parse_spec, GProject};
use serde_json::{json, Value as J};

fn run(class: &str, points: &[P3]) -> Run {
    let spec = points.iter().fold(class.len() as u64, |h, p| {
        [p.0, p.1, p.2].iter().fold(h, |h, v| (h ^ v.to_bits()).wrapping_mul(0x100_0000_01b3).rotate_left(17))
    });
    Run { class: class.into(), spec, points: points.to_vec(), held: false }
}

fn port(key: &str, at: P3) -> Port {
    Port { group: "1".into(), kind: "terminal".into(), key: key.into(), at }
}

/// A unit, a main along `y` with a terminal on each side at every `x`, and the branches; runs
/// 0..n are the main's parts, then two branches per tap (up, down).
fn comb(y: f64, xs: &[f64]) -> (Vec<Run>, Vec<Port>) {
    let mut runs = vec![];
    let mut ports = vec![port("unit", (0.0, y, 3.0))];
    let mut from = 0.0;
    for x in xs {
        runs.push(run("main", &[(from, y, 3.0), (*x, y, 3.0)]));
        from = *x;
    }
    for x in xs {
        for (side, ty) in [("up", 20.0), ("down", 0.0)] {
            runs.push(run("branch", &[(*x, y, 3.0), (*x, ty, 3.0), (*x, ty, 2.5)]));
            ports.push(port(&format!("{side} {x}"), (*x, ty, 2.5)));
        }
    }
    (runs, ports)
}

fn ids(old: &(Vec<Run>, Vec<Port>), new: &(Vec<Run>, Vec<Port>)) -> Vec<Option<usize>> {
    rematch(&old.0, &old.1, &new.0, &new.1)
}

fn all(n: usize) -> Vec<Option<usize>> {
    (0..n).map(Some).collect()
}

const XS: [f64; 3] = [3.0, 6.0, 9.0];

#[test]
fn a_moved_main_and_its_branches_keep_their_ids() {
    let (old, new) = (comb(10.0, &XS), comb(11.0, &XS));
    assert_eq!(ids(&old, &new), all(9));
    assert_eq!(ids(&old, &old), all(9), "an unchanged network");
    // the order of either list and the direction of a run say nothing
    let mut back = new.clone();
    back.0.reverse();
    back.0.iter_mut().for_each(|r| r.points.reverse());
    let got: Vec<_> = (0..9).rev().map(Some).collect();
    assert_eq!(ids(&old, &back), got);
}

#[test]
fn a_removed_run_is_matched_to_nothing() {
    let (old, mut new) = (comb(10.0, &XS), comb(11.0, &XS));
    // the upper terminal of the middle tap is gone, the rest only moved
    new.0.remove(5);
    new.1.retain(|p| p.key != "up 6");
    let got = ids(&old, &new);
    assert!(!got.contains(&Some(5)), "{got:?}");
    assert_eq!(got, [0, 1, 2, 3, 4, 6, 7, 8].map(Some));
}

#[test]
fn a_run_changed_by_hand_is_untouched_and_takes_no_neighbour_with_it() {
    let (mut old, new) = (comb(10.0, &XS), comb(11.0, &XS));
    old.0[4].held = true;
    let mut want = all(9);
    want[4] = None;
    assert_eq!(ids(&old, &new), want);
    // an exact spec does not touch it either
    assert_eq!(ids(&old, &comb(10.0, &XS))[4], None);
}

#[test]
fn another_size_storey_or_system_is_another_run() {
    let (old, mut new) = (comb(10.0, &XS), comb(11.0, &XS));
    new.0[3].class = "branch, wider".into();
    assert_eq!(ids(&old, &new)[3], None);
}

#[test]
fn two_candidates_are_no_match_for_either() {
    let twin = |y: f64| {
        let ends = [(0.0, 0.0, 3.0), (9.0, 0.0, 3.0)];
        let way = |d: f64| run("pipe", &[ends[0], (0.0, d, 3.0), (9.0, d, 3.0), ends[1]]);
        (vec![way(y), way(-y)], vec![port("a", ends[0]), port("b", ends[1])])
    };
    let (old, new) = (twin(1.0), twin(2.0));
    assert_eq!(ids(&old, &new), [None, None]);
    // two stored, one planned, and the other way round
    let one = (new.0[..1].to_vec(), new.1.clone());
    assert_eq!(ids(&old, &one), [None]);
    assert_eq!(ids(&one, &old), [None, None]);
    // a lone pair of the same ends is told apart by nothing else, so it is the same run
    assert_eq!(ids(&one, &(old.0[..1].to_vec(), old.1.clone())), [Some(0)]);
    // of two equal stored runs nobody knows which one went
    let same = (vec![one.0[0].clone(), one.0[0].clone()], one.1.clone());
    assert_eq!(ids(&same, &same), all(2));
    assert_eq!(ids(&same, &one), [None]);
}

#[test]
fn a_shifted_list_does_not_hand_a_run_to_the_next_terminal() {
    let (old, mut new) = (comb(10.0, &XS), comb(11.0, &XS));
    // every terminal after the first takes the key of the one before it, none of them moved
    for i in (2..new.1.len()).rev() {
        new.1[i].key = old.1[i - 1].key.clone();
    }
    let got = ids(&old, &new);
    for (j, i) in got.iter().enumerate().filter_map(|(j, i)| i.map(|i| (j, i))) {
        assert_eq!(i, j, "{got:?}");
    }
    assert_eq!(got[5..], all(9)[5..], "the branches of the far taps");
    // a shift and a move at once: the key says nothing, so a moved terminal is an unknown one
    for (p, r) in [(3, 5), (4, 6)] {
        new.1[p].at.1 += 1.0;
        new.0[r].points.iter_mut().skip(1).for_each(|p| p.1 += 1.0);
    }
    assert_eq!(ids(&old, &new)[5..7], [None, None]);
}

#[test]
fn a_position_alone_is_no_anchor() {
    // the same place and the same class, but no connector and no known neighbour
    let old = vec![run("pipe", &[(0.0, 0.0, 3.0), (9.0, 0.0, 3.0)])];
    let new = vec![run("pipe", &[(0.0, 0.0, 3.0), (5.0, 1.0, 3.0), (9.0, 0.0, 3.0)])];
    assert_eq!(rematch(&old, &[], &new, &[]), [None]);
}

#[test]
fn a_branch_given_to_another_host_is_another_run() {
    let (old, mut new) = (comb(10.0, &XS), comb(10.0, &XS));
    // the terminal of the first tap is now fed from a run of its own off a second unit
    new.0[3] = run("branch", &[(3.0, 30.0, 3.0), (3.0, 20.0, 2.5)]);
    new.0.push(run("main", &[(0.0, 30.0, 3.0), (3.0, 30.0, 3.0)]));
    new.1.push(port("unit 2", (0.0, 30.0, 3.0)));
    let got = ids(&old, &new);
    assert_eq!(got[3], None, "{got:?}");
    assert_eq!(got[9], None, "{got:?}");
    // and from a run nobody else meets: the branch cannot vouch for its own host
    new.0.pop();
    assert_eq!(ids(&old, &new)[3], None);
}

#[test]
fn a_branch_off_the_side_of_a_main_follows_it() {
    let at = |y: f64| {
        let main = run("main", &[(0.0, y, 3.0), (9.0, y, 3.0)]);
        let branch = run("branch", &[(4.0, y, 3.0), (4.0, 0.0, 3.0)]);
        (vec![main, branch], vec![port("a", (0.0, y, 3.0)), port("b", (9.0, y, 3.0)), port("t", (4.0, 0.0, 3.0))])
    };
    assert_eq!(ids(&at(5.0), &at(6.0)), all(2));
}

/// The ducts of a design and the connectors of its terminals and units.
fn ducts(v: &J) -> (Vec<Run>, Vec<Port>) {
    ducts_of(&build_project(&parse_spec(v).unwrap()).unwrap())
}

fn ducts_of(p: &GProject) -> (Vec<Run>, Vec<Port>) {
    let n = p.storeys.len();
    let place = |k: usize| if k == n { "roof".to_string() } else { k.to_string() };
    let runs = p
        .hvac
        .ducts
        .iter()
        .map(|d| run(&format!("{} {:?} {} {:?}", place(d.storey), d.sys, d.net, d.size), &d.points))
        .collect();
    let mut ports = vec![];
    for l in &p.hvac.links {
        let (f, z) = match p.storeys.get(l.storey) {
            Some(s) => (&s.layout.fixtures[l.fixture], s.elevation),
            None => (&p.hvac.plant[l.fixture], p.roof.elevation),
        };
        let at = crate::project::hvac::air_ports(f).into_iter().find(|q| q.0 == l.connector).unwrap().1;
        ports.push(Port {
            group: place(l.storey),
            kind: format!("{} {} {}", f.family, f.ty, l.connector),
            key: format!("{} {}", l.fixture, l.connector),
            at: (at.0, at.1, at.2 + z),
        });
    }
    (runs, ports)
}

#[test]
fn a_revised_office_keeps_the_ducts_that_only_moved() {
    let brief = |floors: u32, rules: J| ducts(&json!({"typology": "office", "floors": floors, "rules": rules}));
    let tall = || json!({"massing.floor_height": 3.3});
    moved_ducts(brief(2, json!({})), brief(3, json!({"grid.span": 6.0})));
    moved_ducts(brief(2, tall()), brief(3, tall()));
}

fn moved_ducts(old: (Vec<Run>, Vec<Port>), new: (Vec<Run>, Vec<Port>)) {
    let got = ids(&old, &new);
    let before = exact(&old.0, &new.0).iter().flatten().count();
    let kept: BTreeSet<usize> = got.iter().flatten().copied().collect();
    println!("{} stored, deletes before {} after {}", old.0.len(), old.0.len() - before, old.0.len() - kept.len());
    assert_eq!(kept.len(), got.iter().flatten().count(), "one stored run for one planned run");
    let deleted = [before, kept.len()].map(|k| old.0.len() - k);
    assert!(deleted[1] * 2 < deleted[0], "deletes before and after: {deleted:?}");
    for (j, i) in got.iter().enumerate().filter_map(|(j, i)| i.map(|i| (j, i))) {
        assert_eq!(old.0[i].class, new.0[j].class);
    }
}

/// Storey 0 locked, its span and the storey count asked to change.
#[test]
fn a_locked_storey_is_matched_by_the_same_rules() {
    use crate::project::locks::{regenerate, Keep, Lock, Target};
    let prev = json!({"typology": "office", "floors": 2});
    let spec = parse_spec(&prev).unwrap();
    let p = build_project(&spec).unwrap();
    let lock = Lock::take(Target::Storey(0), Keep::Geometry, &prev, &spec, &p).unwrap();
    let next = json!({"typology": "office", "floors": 3, "rules": {"grid.span": 6.0}});
    let r = regenerate(&prev, &next, &[lock]).unwrap();
    let (old, new) = (ducts_of(&p), ducts_of(&r.project));
    let got = ids(&old, &new);
    let kept: BTreeSet<usize> = got.iter().flatten().copied().collect();
    assert_eq!(kept.len(), got.iter().flatten().count());
    assert!(!r.applied.is_empty() || !r.refused.is_empty());
    let by_spec = exact(&old.0, &new.0);
    let before = by_spec.iter().flatten().count();
    let on = |k: &str| {
        let here: Vec<usize> = (0..old.0.len()).filter(|&i| old.0[i].class.starts_with(k)).collect();
        (here.len(), here.iter().filter(|i| kept.contains(i)).count())
    };
    println!(
        "locked: applied {:?} refused {:?}; deletes before {} after {} of {}; storey 0 {:?}, 1 {:?}, roof {:?}",
        r.applied, r.refused, old.0.len() - before, old.0.len() - kept.len(), old.0.len(), on("0"), on("1"), on("roof")
    );
    assert!((old.0.len() - kept.len()) * 2 < old.0.len() - before);
    // an exactly kept run keeps its own id, whatever else moved
    for (j, i) in by_spec.into_iter().enumerate().filter(|x| x.1.is_some()) {
        assert_eq!(got[j], i);
    }
    for (j, i) in got.iter().enumerate().filter_map(|(j, i)| i.map(|i| (j, i))) {
        assert_eq!(old.0[i].class, new.0[j].class);
    }
}
