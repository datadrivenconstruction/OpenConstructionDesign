// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::sections::tests::house;
use crate::{cut_join, GridAxis};

/// Looks north through the sample house of 6 x 4 m: by the front half, then by the back one.
fn stepped() -> SectionSpec {
    SectionSpec { kind: ViewKind::Section, name: "S".into(), a: (-1.0, 1.0), b: (7.0, 1.0), depth: 8.0, far_clip: false, steps: vec![(4.0, 2.0)] }
}

fn cut_area(v: &PlanView, table: &str) -> f64 {
    let area = |r: &[P]| {
        let n = r.len();
        ((0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>() / 2.0).abs()
    };
    v.prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut { table: t, rings, holes, .. } if *t == table => Some(area(rings) - holes.iter().map(|h| area(h)).sum::<f64>()),
            _ => None,
        })
        .sum()
}

fn names(v: &PlanView) -> (usize, usize, usize) {
    let n = |f: fn(&ViewPrim) -> bool| v.prims.iter().filter(|p| f(p)).count();
    (n(|p| matches!(p, ViewPrim::Level { .. })), n(|p| matches!(p, ViewPrim::Dim { .. })), n(|p| matches!(p, ViewPrim::RoomTag { .. })))
}

#[test]
fn the_line_on_the_plan_shows_the_jogs() {
    let s = stepped();
    assert_eq!(path(&s), [(-1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (7.0, 3.0)]);
    let mut short = s.clone();
    short.b = (2.0, 1.0);
    assert_eq!(path(&short), [(-1.0, 1.0), (2.0, 1.0)], "a jog past the end is not drawn");
}

#[test]
fn points_give_the_line_and_its_jogs() {
    let (a, b, steps) = through(&[(-1.0, 1.0), (3.0, 1.0), (7.0, 3.0)]).unwrap();
    assert_eq!((a, b), ((-1.0, 1.0), (7.0, 1.0)));
    assert_eq!(steps, [(4.0, 2.0)]);
    assert_eq!(through(&[(0.0, 0.0), (5.0, 0.0)]).unwrap().2, []);
    assert!(through(&[(0.0, 0.0), (5.0, 0.0), (4.0, 2.0)]).is_none(), "runs back");
    assert!(through(&[(0.0, 0.0)]).is_none());
}

#[test]
fn each_leg_is_the_section_by_its_own_plane() {
    let (m, _) = house();
    let s = stepped();
    let v = m.section_view(&s, &[]).unwrap();
    let plane = |y: f64| {
        let one = SectionSpec { a: (-1.0, y), b: (7.0, y), steps: vec![], ..stepped() };
        m.section_view(&one, &[]).unwrap()
    };
    let inside = |v: &PlanView, x0: f64, x1: f64| {
        let mut w = v.clone();
        w.prims = v
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::SectionCut { table, element, material, rings, holes } => {
                    let all: Vec<Vec<P>> = std::iter::once(rings.clone()).chain(holes.clone()).collect();
                    Some(strip(&all, x0, x1).into_iter().map(move |mut r| {
                        let outer = r.remove(0);
                        ViewPrim::SectionCut { table: *table, element: *element, material: material.clone(), rings: outer, holes: r }
                    }))
                }
                _ => None,
            })
            .flatten()
            .collect();
        w
    };
    for t in ["wall", "slab"] {
        let want = cut_area(&inside(&plane(1.0), -50.0, 4.0), t) + cut_area(&inside(&plane(3.0), 4.0, 50.0), t);
        let got = cut_area(&v, t);
        assert!(got > 0.1 && (got - want).abs() < 1e-6, "{t}: {got} for {want}");
    }
    let straight = names(&plane(1.0));
    let got = names(&v);
    assert_eq!((got.0, got.1), (straight.0, straight.1), "levels and storey heights once");
}

#[test]
fn a_jog_leaves_no_line_in_the_drawing() {
    let (m, _) = house();
    let v = m.section_view(&stepped(), &[]).unwrap();
    let j = cut_join::join(&v.prims);
    // the floor runs through under both legs: no line of a cut face stands on the jog
    let on_jog = j.lines.iter().flatten().any(|l| {
        let n = l.pts.len();
        let ends = if l.closed { n } else { n - 1 };
        (0..ends).any(|i| {
            let (p, q) = (l.pts[i], l.pts[(i + 1) % n]);
            (p.0 - 4.0).abs() < 1e-6 && (q.0 - 4.0).abs() < 1e-6 && (p.1 - q.1).abs() > 0.05 && p.1.max(q.1) < 0.5
        })
    });
    assert!(!on_jog);
}

#[test]
fn an_axis_is_drawn_by_the_leg_it_belongs_to() {
    let (m, _) = house();
    let g = |label: &str, x: f64| GridAxis { label: label.into(), a: (x, -1.0), b: (x, 5.0) };
    let v = m.section_view(&stepped(), &[g("1", 0.0), g("2", 3.0), g("3", 6.0)]).unwrap();
    let on: Vec<(&str, f64)> = v
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Grid { label, a, .. } => Some((label.as_str(), a.0)),
            _ => None,
        })
        .collect();
    assert_eq!(on, [("1", 1.0), ("2", 4.0), ("3", 7.0)]);
}

#[test]
fn steps_are_stored_undone_and_flipped_with_the_view() {
    let (mut m, _) = house();
    let s = stepped();
    let id = m.add_view_def(&s).unwrap();
    assert_eq!(m.view_def(id).unwrap(), s);
    let back = s.flipped();
    let mut turned = path(&back);
    turned.reverse();
    for (p, q) in turned.iter().zip(path(&s)) {
        assert!((p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9, "{turned:?}");
    }
    m.update_view_def(id, &back).unwrap();
    assert_eq!(m.view_def(id).unwrap(), back);
    m.undo().unwrap();
    assert_eq!(m.view_def(id).unwrap(), s, "one undo step takes back line and steps");
    m.delete_view_def(id).unwrap();
    m.undo().unwrap();
    assert_eq!(m.view_def(id).unwrap(), s);
    let bad = SectionSpec { kind: ViewKind::Elevation, ..s.clone() };
    assert!(m.add_view_def(&bad).is_err(), "an elevation has no steps");
    let unsorted = SectionSpec { steps: vec![(4.0, 1.0), (2.0, 0.0)], ..s };
    assert!(m.add_view_def(&unsorted).is_err());
}

#[test]
fn a_jog_that_would_not_be_drawn_is_named_with_the_reason() {
    assert_eq!(fault(&[(2.0, 1.0), (4.0, -1.0), (6.0, 0.0)], 8.0), None);
    let at = |steps: &[P]| fault(steps, 8.0).map(|f| f.0);
    assert_eq!(at(&[(0.0, 1.0)]), Some(0), "at the start of the line");
    assert_eq!(at(&[(2.0, 1.0), (8.0, 2.0)]), Some(1), "at its end");
    assert_eq!(at(&[(4.0, 1.0), (2.0, 2.0)]), Some(1), "back along the line");
    assert_eq!(at(&[(2.0, 0.0)]), Some(0), "no jog at all");
    assert_eq!(at(&[(2.0, f64::NAN)]), Some(0));
    let many: Vec<P> = (0..=MOST_STEPS).map(|i| (0.1 * (i + 1) as f64, (i % 2) as f64 + 1.0)).collect();
    assert_eq!(at(&many), Some(MOST_STEPS));
}

#[test]
fn moving_the_first_end_leaves_the_jogs_where_they_were() {
    let two = SectionSpec { steps: vec![(2.0, 1.0), (5.0, -1.0)], ..stepped() };
    assert_eq!(path(&two), [(-1.0, 1.0), (1.0, 1.0), (1.0, 2.0), (4.0, 2.0), (4.0, 0.0), (7.0, 0.0)]);
    let longer = two.with_start((-3.0, 1.0)).unwrap();
    assert_eq!(path(&longer), [(-3.0, 1.0), (1.0, 1.0), (1.0, 2.0), (4.0, 2.0), (4.0, 0.0), (7.0, 0.0)]);
    // past the first jog: the line starts on its plane, the second jog stays
    let past = two.with_start((2.0, 1.0)).unwrap();
    assert_eq!(path(&past), [(2.0, 2.0), (4.0, 2.0), (4.0, 0.0), (7.0, 0.0)]);
    assert!(two.with_start((8.0, 1.0)).is_none(), "the line would turn back");
    let straight = SectionSpec { steps: vec![], ..stepped() };
    assert_eq!(straight.with_start((8.0, 2.0)).unwrap().a, (8.0, 2.0));
}

/// The view an assembly sheet asks for: only the chosen element, at the detail level of the view,
/// by the plane of the leg the element stands behind.
#[test]
fn a_view_of_chosen_elements_keeps_its_detail_level_and_its_steps() {
    const BOX: &str = "family LodBox\ncategory generic\nhost none\nparam W length type 1m\n\
extrude Block rect(0, 0, W, W) z(0, 1m) show(coarse)\n\
extrude FrameA rect(0, 0, W, 100mm) z(0, 1m) show(medium, fine)\n\
extrude FrameB rect(0, 900mm, W, W) z(0, 1m) show(medium, fine)\n\
extrude Glass rect(0, 400mm, W, 500mm) z(0, 1m) show(fine)\n\
type \"A\" W=1m\n";
    let mut m = crate::Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let f = m.load_family_def(BOX, false).unwrap().family;
    let t = m.comp_type_id(f, "A").unwrap().unwrap();
    let near = m.add_component(&crate::CompSpec::at(level, t, 3.0, 1.0)).unwrap();
    let far = m.add_component(&crate::CompSpec::at(level, t, 3.0, 5.0)).unwrap();
    // runs north and looks west; past y = 3 the plane stands 2 m further west
    let spec = SectionSpec { kind: ViewKind::Section, name: "S".into(), a: (8.0, -1.0), b: (8.0, 7.0), depth: 8.0, far_clip: false, steps: vec![(4.0, 2.0)] };
    let id = m.add_view_def(&spec).unwrap();
    let only = std::collections::BTreeSet::from([("comp".to_string(), far)]);
    let mut at = |d: crate::DetailLevel| {
        m.edit_view_gfx(crate::phases::ViewKey::Section(id), |g| g.detail = d).unwrap();
        let v = m.draw_view_def_only(id, &[], &only).unwrap();
        let of = |e: i64| v.prims.iter().filter(|p| matches!(p, ViewPrim::Edge { table: "comp", element, .. } if *element == e)).count();
        assert_eq!(of(near), 0, "{d:?}: not chosen");
        of(far)
    };
    let (coarse, fine) = (at(crate::DetailLevel::Coarse), at(crate::DetailLevel::Fine));
    assert!(coarse > 0 && fine > coarse, "{coarse} lines coarse, {fine} fine");
    let straight = SectionSpec { steps: vec![], a: (6.0, -1.0), b: (6.0, 7.0), ..spec.clone() };
    let want = m.section_view_only(&SectionSpec { name: "other".into(), ..straight }, &[], &only).unwrap();
    let span = |v: &PlanView| {
        v.prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Edge { table: "comp", a, b, .. } => Some([a.0.min(b.0), a.0.max(b.0)]),
                _ => None,
            })
            .fold([f64::INFINITY, f64::NEG_INFINITY], |m, x| [m[0].min(x[0]), m[1].max(x[1])])
    };
    let (got, want) = (span(&m.draw_view_def_only(id, &[], &only).unwrap()), span(&want));
    assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "{got:?} for {want:?}");
}
