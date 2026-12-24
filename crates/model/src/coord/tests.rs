// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;

fn boxed(source: &str, id: &str, kind: &str, lo: P3, hi: P3) -> CoordElem {
    let pos = (0..8)
        .map(|i| std::array::from_fn(|k| if i & (1 << k) == 0 { lo[k] } else { hi[k] }))
        .collect();
    let tri = vec![
        [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
        [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
    ];
    CoordElem {
        source: source.into(),
        id: id.into(),
        kind: kind.into(),
        level: "L1".into(),
        name: String::new(),
        system: String::new(),
        body: Body { pos, tri },
    }
}

fn test_of(a: &str, b: &str) -> CoordTest {
    CoordTest {
        name: "t".into(),
        a: CoordSet { sources: vec![a.into()], kinds: vec![] },
        b: CoordSet { sources: vec![b.into()], kinds: vec![] },
        rules: CoordRules::default(),
    }
}

/// A duct of "mech" through `n` beams of "struct".
fn crossing(n: usize) -> Vec<CoordElem> {
    let mut v = vec![boxed("mech", "duct", "duct", [0.0, 0.0, 3.0], [n as f64, 0.4, 3.4])];
    for i in 0..n {
        let x = i as f64;
        v.push(boxed("struct", &format!("b{i}"), "beam", [x + 0.3, -1.0, 3.2], [x + 0.5, 1.0, 3.6]));
    }
    v
}

fn go(_: usize, _: usize) -> bool {
    true
}

fn both() -> BTreeSet<String> {
    ["mech", "struct"].iter().map(|s| s.to_string()).collect()
}

fn run(m: &Model, elems: &[CoordElem]) -> CoordRun {
    let hits = coord_find(&m.coord_tests().unwrap()[0], elems, &go).unwrap();
    m.coord_store("t", hits, &both()).unwrap()
}

#[test]
fn a_clash_keeps_its_identity_over_a_revision() {
    let m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    let mut elems = crossing(3);
    assert_eq!(run(&m, &elems), CoordRun { run: 1, new: 3, ..CoordRun::default() });
    // the revision: b0 moves away, b1 only shifts, a fourth beam appears, the order changes
    elems[1] = boxed("struct", "b0", "beam", [0.3, -1.0, 5.0], [0.5, 1.0, 5.4]);
    elems[2] = boxed("struct", "b1", "beam", [1.4, -1.0, 3.2], [1.6, 1.0, 3.6]);
    elems.push(boxed("struct", "b9", "beam", [2.6, -1.0, 3.2], [2.8, 1.0, 3.6]));
    elems.reverse();
    assert_eq!(run(&m, &elems), CoordRun { run: 2, new: 1, open: 2, fixed: 1, ..CoordRun::default() });
    let all = m.coord_clashes("t").unwrap();
    let of = |id: &str| all.iter().find(|c| c.b.id == id).unwrap().clone();
    assert_eq!(of("b0").status, CoordStatus::Fixed);
    assert_eq!((of("b1").status, of("b1").first_run), (CoordStatus::Open, 1));
    assert_eq!(of("b9").status, CoordStatus::New);
}

#[test]
fn an_unloaded_source_fixes_nothing_and_accepted_keeps_who_and_why() {
    let m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    let elems = crossing(2);
    run(&m, &elems);
    let pair = ("mech/duct".to_string(), "struct/b0".to_string());
    assert!(m.coord_accept("t", std::slice::from_ref(&pair), true, "ann", "").is_err());
    assert_eq!(m.coord_accept("t", std::slice::from_ref(&pair), true, "ann", "sleeve on site").unwrap(), 1);
    let only: BTreeSet<String> = ["mech".to_string()].into();
    let sum = m.coord_store("t", vec![], &only).unwrap();
    assert_eq!((sum.fixed, sum.unchecked), (0, 2));
    let sum = run(&m, &elems);
    assert_eq!((sum.accepted, sum.open), (1, 1));
    let c = &m.coord_clashes("t").unwrap()[0];
    assert_eq!((c.status, c.by.as_str(), c.why.as_str()), (CoordStatus::Accepted, "ann", "sleeve on site"));
}

#[test]
fn an_accepted_clash_that_is_gone_stays_accepted_and_is_counted_so() {
    let m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    run(&m, &crossing(2));
    let pair = ("mech/duct".to_string(), "struct/b0".to_string());
    assert_eq!(m.coord_accept("t", std::slice::from_ref(&pair), true, "ann", "sleeve on site").unwrap(), 1);
    // both sources loaded and nothing found: the other pair is fixed, the decision stays
    let sum = m.coord_store("t", vec![], &both()).unwrap();
    assert_eq!(sum, CoordRun { run: 2, accepted: 1, fixed: 1, ..CoordRun::default() });
    let all = m.coord_clashes("t").unwrap();
    let c = all.iter().find(|c| c.b.id == "b0").unwrap();
    assert_eq!((c.status, c.by.as_str(), c.why.as_str(), c.last_run), (CoordStatus::Accepted, "ann", "sleeve on site", 1));
}

#[test]
fn many_hits_of_one_element_are_one_group() {
    let m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    run(&m, &crossing(40));
    let all = m.coord_clashes("t").unwrap();
    assert_eq!(all.len(), 40);
    for by in [GroupBy::Element, GroupBy::Level, GroupBy::System] {
        let g = coord_groups(&all, by);
        assert_eq!((g.len(), g[0].items.len(), g[0].new), (1, 40, 40), "{by:?}");
    }
    assert_eq!(coord_groups(&all, GroupBy::Element)[0].key, "element:mech/duct");
}

#[test]
fn clearance_takes_a_gap_and_touching_is_not_a_clash() {
    let a = boxed("mech", "p", "pipe", [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
    let near = boxed("struct", "w", "wall", [1.03, 0.0, 0.0], [2.0, 1.0, 1.0]);
    let touch = boxed("struct", "t", "wall", [0.0, 1.0, 0.0], [1.0, 2.0, 1.0]);
    let elems = [a, near, touch];
    let mut t = test_of("mech", "struct");
    assert!(coord_find(&t, &elems, &go).unwrap().is_empty());
    t.rules.clearance = 0.05;
    let hits = coord_find(&t, &elems, &go).unwrap();
    let w = hits.iter().find(|h| h.b.id == "w").unwrap();
    assert!((w.gap - 0.03).abs() < 1e-9, "{}", w.gap);
    assert!(hits.iter().any(|h| h.b.id == "t" && h.gap == 0.0));
    t.rules.clearance = 0.02;
    assert!(coord_find(&t, &elems, &go).unwrap().iter().all(|h| h.b.id != "w"));
}

#[test]
fn rules_leave_out_pairs_and_cancel_returns_no_part_result() {
    let elems = crossing(5);
    let mut t = test_of("mech", "struct");
    assert_eq!(coord_find(&t, &elems, &go).unwrap().len(), 5);
    t.rules.ignore_kinds = vec![("beam".into(), "duct".into())];
    assert!(coord_find(&t, &elems, &go).unwrap().is_empty());
    t.rules.ignore_kinds.clear();
    t.rules.ignore_under = 0.3;
    assert!(coord_find(&t, &elems, &go).unwrap().is_empty());
    t.rules.ignore_under = 0.0;
    assert!(matches!(coord_find(&t, &elems, &|_, _| false), Err(Error::Cancelled)));
}

#[test]
fn a_group_makes_one_issue_with_its_view_and_elements() {
    let m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    run(&m, &crossing(3));
    let all = m.coord_clashes("t").unwrap();
    let g = &coord_groups(&all, GroupBy::Element)[0];
    let id = m.coord_issue("t", g, &all, "duct through beams", "ann").unwrap();
    assert_eq!(m.coord_issue("t", g, &all, "again", "ann").unwrap(), id);
    let topic = m.topic_get(id).unwrap();
    assert_eq!(topic.elements.len(), 4);
    assert_eq!(topic.viewpoint.unwrap().clip.len(), 6);
}

#[test]
fn a_tolerance_drops_shallow_overlaps_but_not_a_pass_through_a_thin_plate() {
    let mut t = test_of("mech", "struct");
    t.rules.tolerance = 0.02;
    let hits = |x_to: f64, thick: f64| {
        let pipe = boxed("mech", "p", "pipe", [0.0, 0.0, 1.0], [x_to, 0.05, 1.05]);
        let plate = boxed("struct", "s", "wall", [1.0, -1.0, 0.0], [1.0 + thick, 1.0, 2.0]);
        coord_find(&t, &[pipe, plate], &go).unwrap().len()
    };
    assert_eq!(hits(2.0, 0.01), 1, "through a plate thinner than the tolerance");
    assert_eq!(hits(1.01, 0.3), 0, "sunk into a thick wall by less than the tolerance");
}

#[test]
fn a_tolerance_keeps_a_sloped_or_turned_pass_through_a_thin_partition() {
    let mut t = test_of("mech", "struct");
    t.rules.tolerance = 0.1;
    let turned = |mut e: CoordElem, deg: f64| {
        let (s, c) = deg.to_radians().sin_cos();
        for p in &mut e.body.pos {
            let (x, y) = (p[0] - 1.0, p[1]);
            (p[0], p[1]) = (1.0 + c * x - s * y, s * x + c * y);
        }
        e
    };
    let sloped = |mut e: CoordElem| {
        for p in &mut e.body.pos {
            p[2] += 0.25 * p[0];
        }
        e
    };
    let pipe = |x_to: f64| boxed("mech", "p", "pipe", [0.0, 0.0, 1.0], [x_to, 0.05, 1.05]);
    let wall = || boxed("struct", "s", "wall", [1.0, -1.0, 0.0], [1.01, 1.0, 3.0]);
    let hits = |p: CoordElem, w: CoordElem| coord_find(&t, &[p, w], &go).unwrap().len();
    assert_eq!(hits(sloped(pipe(2.0)), wall()), 1, "a sloped drain");
    assert_eq!(hits(pipe(2.0), turned(wall(), 45.0)), 1, "at 45 degrees in plan");
    assert_eq!(hits(turned(pipe(2.0), 30.0), turned(wall(), 30.0)), 1, "a building turned in plan");
    assert_eq!(hits(turned(pipe(1.005), 30.0), turned(wall(), 30.0)), 0, "stopped inside the partition");
}

/// A closed round pipe of radius 55 mm and length 2 m along x (`along` 0) or y, centred at `c`.
fn round_pipe(source: &str, id: &str, along: usize, c: P3) -> CoordElem {
    const N: u32 = 16;
    let mut pos = vec![];
    for end in [-1.0, 1.0] {
        for i in 0..N {
            let (s, co) = (f64::from(i) * std::f64::consts::TAU / f64::from(N)).sin_cos();
            let mut p = c;
            p[along] += end;
            p[1 - along] += 0.055 * co;
            p[2] += 0.055 * s;
            pos.push(p);
        }
    }
    let mut tri = vec![];
    for i in 0..N {
        let j = (i + 1) % N;
        tri.extend([[i, j, N + i], [j, N + j, N + i]]);
    }
    for i in 1..N - 1 {
        tri.extend([[0, i + 1, i], [N, N + i, N + i + 1]]);
    }
    let mut e = boxed(source, id, "pipe", c, c);
    e.body = Body { pos, tri };
    e
}

#[test]
fn a_tolerance_drops_grazing_pipes_and_keeps_them_crossing() {
    let mut t = test_of("mech", "struct");
    t.rules.tolerance = 0.01;
    let hits = |apart: f64| {
        let a = round_pipe("mech", "a", 0, [0.0, 0.0, 3.0]);
        let b = round_pipe("struct", "b", 1, [0.0, 0.0, 3.0 + apart]);
        coord_find(&t, &[a, b], &go).unwrap().len()
    };
    assert_eq!(hits(0.107), 0, "grazing by 3 mm");
    assert_eq!(hits(0.0), 1, "crossing at full depth");
}

/// A steel I-section 2 m along x: 200 wide, 300 high, web 8 mm, flanges 15 mm.
fn i_beam() -> CoordElem {
    const P: [(f64, f64); 12] = [
        (-0.1, -0.15), (0.1, -0.15), (0.1, -0.135), (0.004, -0.135), (0.004, 0.135), (0.1, 0.135),
        (0.1, 0.15), (-0.1, 0.15), (-0.1, 0.135), (-0.004, 0.135), (-0.004, -0.135), (-0.1, -0.135),
    ];
    let pos = [-1.0, 1.0].iter().flat_map(|&x| P.map(|(y, z)| [x, y, z])).collect();
    let cap = [[0, 1, 2], [0, 2, 3], [0, 3, 10], [0, 10, 11], [10, 3, 4], [10, 4, 9], [9, 4, 5], [9, 5, 6], [9, 6, 7], [9, 7, 8]];
    let mut tri: Vec<[u32; 3]> = cap.iter().flat_map(|&[a, b, c]| [[a, c, b], [a + 12, b + 12, c + 12]]).collect();
    for i in 0..12 {
        let j = (i + 1) % 12;
        tri.extend([[i, j, 12 + i], [j, 12 + j, 12 + i]]);
    }
    let mut e = boxed("struct", "i", "beam", [0.0; 3], [0.0; 3]);
    e.body = Body { pos, tri };
    e
}

#[test]
fn a_tolerance_keeps_a_pipe_through_a_beam_web_and_drops_slabs_barely_overlapping() {
    let mut t = test_of("mech", "struct");
    t.rules.tolerance = 0.01;
    let through_web = round_pipe("mech", "p", 1, [0.0; 3]);
    assert_eq!(coord_find(&t, &[through_web, i_beam()], &go).unwrap().len(), 1, "through the 8 mm web");
    let a = boxed("mech", "a", "duct", [0.0, 0.0, 0.0], [1.0, 1.0, 0.008]);
    let b = boxed("struct", "b", "slab", [0.5, 0.5, 0.005], [1.5, 1.5, 0.013]);
    assert_eq!(coord_find(&t, &[a, b], &go).unwrap().len(), 0, "two plates overlapping by 3 mm");
}

#[test]
fn a_changed_rule_or_set_never_reads_as_fixed() {
    let m = Model::open(":memory:").unwrap();
    let mut t = test_of("mech", "struct");
    m.coord_save_test(&t).unwrap();
    let elems = crossing(2);
    run(&m, &elems);
    t.rules.tolerance = 5.0;
    m.coord_save_test(&t).unwrap();
    let sum = run(&m, &elems);
    assert_eq!((sum.fixed, sum.check), (0, 2));
    t.rules.tolerance = 0.0;
    t.a.kinds = vec!["pipe".into()];
    m.coord_save_test(&t).unwrap();
    let sum = run(&m, &elems);
    assert_eq!((sum.fixed, sum.check), (0, 2));
}

#[test]
fn an_accepted_gap_that_becomes_an_overlap_opens_again() {
    let m = Model::open(":memory:").unwrap();
    let mut t = test_of("mech", "struct");
    t.rules.clearance = 0.1;
    m.coord_save_test(&t).unwrap();
    let pipe = boxed("mech", "p", "pipe", [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
    let wall = |x: f64| boxed("struct", "w", "wall", [x, 0.0, 0.0], [x + 1.0, 1.0, 1.0]);
    run(&m, &[pipe.clone(), wall(1.05)]);
    let pair = ("mech/p".to_string(), "struct/w".to_string());
    m.coord_accept("t", std::slice::from_ref(&pair), true, "ann", "clip fits").unwrap();
    assert_eq!(run(&m, &[pipe.clone(), wall(1.04)]).accepted, 1);
    assert_eq!(run(&m, &[pipe, wall(0.8)]).open, 1);
    let c = &m.coord_clashes("t").unwrap()[0];
    assert_eq!((c.status, c.gap, c.why.as_str()), (CoordStatus::Open, 0.0, "clip fits"));
    assert!(c.was_gap.is_some_and(|g| (g - 0.04).abs() < 1e-9), "{:?}", c.was_gap);
}

#[test]
fn stored_tests_change_neither_the_file_format_nor_what_may_open_it() {
    let dir = std::env::temp_dir().join(format!("ddc-coord-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.ddc").to_string_lossy().into_owned();
    let meta = |m: &Model| -> Vec<(String, String)> {
        let mut st = m.sql().prepare("SELECT key, CAST(value AS TEXT) FROM meta WHERE key IN ('schema_version','min_reader') ORDER BY key").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    let before = {
        let m = Model::open(&path).unwrap();
        let v = meta(&m);
        m.coord_save_test(&test_of("mech", "struct")).unwrap();
        run(&m, &crossing(2));
        v
    };
    let m = Model::open(&path).unwrap();
    assert_eq!(meta(&m), before);
    assert_eq!(m.coord_clashes("t").unwrap().len(), 2);
    // the copy for an older release says what it leaves out; this file keeps it
    let rep = m.save_for_release(dir.join("old.ddc"), "1.7").unwrap();
    assert!(rep.lines().iter().any(|l| l.starts_with("coord_clash: 2 rows")), "{:?}", rep.lines());
    assert!(Model::open(&dir.join("old.ddc").to_string_lossy()).is_ok());
    assert_eq!(m.coord_clashes("t").unwrap().len(), 2);
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_accepted_touch_that_becomes_an_overlap_opens_again() {
    let m = Model::open(":memory:").unwrap();
    let mut t = test_of("mech", "struct");
    t.rules.clearance = 0.1;
    m.coord_save_test(&t).unwrap();
    let pipe = boxed("mech", "p", "pipe", [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
    let wall = |x: f64| boxed("struct", "w", "wall", [x, 0.0, 0.0], [x + 1.0, 1.0, 1.0]);
    run(&m, &[pipe.clone(), wall(1.0)]);
    let pair = ("mech/p".to_string(), "struct/w".to_string());
    m.coord_accept("t", std::slice::from_ref(&pair), true, "ann", "rests on it").unwrap();
    assert_eq!(run(&m, &[pipe.clone(), wall(1.0)]).accepted, 1);
    assert_eq!(run(&m, &[pipe, wall(0.8)]).open, 1);
}

#[test]
fn a_status_is_one_journal_step_and_undo_takes_it_back() {
    let mut m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    run(&m, &crossing(2));
    let pair = ("mech/duct".to_string(), "struct/b0".to_string());
    let accepted = |m: &Model| m.coord_clashes("t").unwrap().iter().filter(|c| c.status == CoordStatus::Accepted).count();
    m.coord_accept("t", std::slice::from_ref(&pair), true, "ann", "sleeve").unwrap();
    assert_eq!(accepted(&m), 1);
    m.undo().unwrap();
    assert_eq!((accepted(&m), m.coord_clashes("t").unwrap().len()), (0, 2));
    // the run, then the test itself
    m.undo().unwrap();
    assert!(m.coord_clashes("t").unwrap().is_empty());
    m.undo().unwrap();
    assert!(m.coord_tests().unwrap().is_empty());
}

#[test]
fn a_stored_side_without_a_name_is_still_read() {
    let r: CoordRef = serde_json::from_str(r#"{"source":"host","id":"a","kind":"wall","level":"","system":""}"#).unwrap();
    assert_eq!((r.id.as_str(), r.name.as_str()), ("a", ""));
}

#[test]
fn a_review_stays_in_the_history_through_the_next_run_and_undo() {
    let mut m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    run(&m, &crossing(1));
    let pair = [("mech/duct".to_string(), "struct/b0".to_string())];
    assert_eq!(m.coord_review("t", &pair, Some("ben"), Some("move it up"), "ann").unwrap(), 1);
    run(&m, &crossing(1));
    let c = m.coord_clashes("t").unwrap().remove(0);
    let said: Vec<&str> = c.history.iter().map(|h| h.what.as_str()).collect();
    assert_eq!((c.assignee.as_str(), &said[..2]), ("ben", &["assigned", "comment"][..]));
    m.undo().unwrap();
    m.undo().unwrap();
    assert!(m.coord_clashes("t").unwrap()[0].assignee.is_empty());
}

#[test]
fn comments_of_the_issue_of_a_group_come_back_once() {
    let m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    run(&m, &crossing(2));
    let all = m.coord_clashes("t").unwrap();
    let group = coord_groups(&all, GroupBy::Element).remove(0);
    let id = m.coord_issue("t", &group, &all, "duct", "ann").unwrap();
    m.topic_comment_add(id, "carl", "seen").unwrap();
    assert_eq!(m.coord_take_issues("t").unwrap(), 2);
    assert_eq!(m.coord_take_issues("t").unwrap(), 0);
    assert!(m.coord_clashes("t").unwrap().iter().all(|c| c.history.iter().any(|h| h.text == "seen")));
}

#[test]
fn a_model_keeps_its_discipline_and_colour_and_undo_takes_them_back() {
    let mut m = Model::open(":memory:").unwrap();
    let src = CoordSource { discipline: "Services".into(), color: Some(0x3366cc) };
    m.coord_set_source("link-1-a", &src).unwrap();
    assert_eq!(m.coord_sources().unwrap().get("link-1-a"), Some(&src));
    m.undo().unwrap();
    assert!(m.coord_sources().unwrap().is_empty());
}

#[test]
fn an_older_assignee_of_an_issue_does_not_overwrite_a_newer_one() {
    let m = Model::open(":memory:").unwrap();
    m.coord_save_test(&test_of("mech", "struct")).unwrap();
    run(&m, &crossing(1));
    let all = m.coord_clashes("t").unwrap();
    let group = coord_groups(&all, GroupBy::Element).remove(0);
    assert!(!m.coord_has_issues("t").unwrap());
    let id = m.coord_issue("t", &group, &all, "duct", "ann").unwrap();
    assert!(m.coord_has_issues("t").unwrap());
    m.topic_edit(id, &crate::TopicEdit { assignee: Some("old".into()), ..Default::default() }).unwrap();
    let pair = [(all[0].a.key(), all[0].b.key())];
    m.coord_review("t", &pair, Some("new"), None, "ann").unwrap();
    m.coord_take_issues("t").unwrap();
    assert_eq!(m.coord_clashes("t").unwrap()[0].assignee, "new");
}
