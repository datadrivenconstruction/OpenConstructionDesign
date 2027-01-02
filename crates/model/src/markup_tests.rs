// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Markups: shapes are checked, kept on their issue, undone in one step, filtered, carried
//! through the exchange document and read as change requests.

use super::*;
use crate::{TopicEdit, TopicElem};

fn sheet(kind: MarkupKind, pts: &[[f64; 2]]) -> Markup {
    Markup::new(kind, MarkupSpace::Sheet(7), pts.iter().map(|p| [p[0], p[1], 0.0]).collect())
}

fn text(kind: MarkupKind, s: &str) -> Markup {
    let mut m = sheet(kind, &[[10.0, 10.0]]);
    m.text = s.into();
    m
}

#[test]
fn a_cloud_is_half_circles_bulging_outward_on_every_edge() {
    // counter-clockwise and clockwise squares give the same outward bulge
    for ring in [
        vec![[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]],
        vec![[0.0, 0.0], [0.0, 40.0], [40.0, 40.0], [40.0, 0.0]],
    ] {
        let pts = cloud(&ring, 10.0);
        assert_eq!(pts.len(), 4 * 4 * ARC_STEPS, "4 edges of 40 split into 4 arcs of 10");
        let inside = pts.iter().filter(|p| p[0] > 1e-9 && p[0] < 40.0 - 1e-9 && p[1] > 1e-9 && p[1] < 40.0 - 1e-9).count();
        assert_eq!(inside, 0, "no arc point falls inside the ring");
        let far = pts.iter().map(|p| (-p[0]).max(p[0] - 40.0).max(-p[1]).max(p[1] - 40.0)).fold(0.0, f64::max);
        assert!((far - 5.0).abs() < 1e-9, "arc radius is half the chord: {far}");
        // every point of the first arc lies on its circle, centred on the first chord
        let c = [ring[0][0] + (ring[1][0] - ring[0][0]) / 8.0, ring[0][1] + (ring[1][1] - ring[0][1]) / 8.0];
        for p in &pts[..ARC_STEPS] {
            assert!(((p[0] - c[0]).hypot(p[1] - c[1]) - 5.0).abs() < 1e-9);
        }
    }
}

#[test]
fn a_two_point_cloud_is_the_rectangle_of_its_corners() {
    let m = sheet(MarkupKind::Cloud, &[[0.0, 0.0], [30.0, 20.0]]);
    let s = m.strokes();
    assert_eq!(s.len(), 1);
    assert!(s[0].closed);
    let xs = s[0].pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    assert!(xs < 0.0 && xs > -m.size, "bulges left of the rectangle by at most one arc");
}

#[test]
fn an_arrow_head_points_at_the_second_point() {
    let m = sheet(MarkupKind::Arrow, &[[0.0, 0.0], [100.0, 0.0]]);
    let s = m.strokes();
    assert_eq!(s[1].pts[1], [100.0, 0.0]);
    for p in [s[1].pts[0], s[1].pts[2]] {
        assert!(p[0] < 100.0, "sides go back along the shaft");
        assert!(((p[0] - 100.0).hypot(p[1]) - m.size).abs() < 1e-9);
    }
    assert!((s[1].pts[0][1] + s[1].pts[2][1]).abs() < 1e-9, "symmetric about the shaft");
}

#[test]
fn a_dimension_check_measures_and_compares() {
    let mut m = Markup::new(MarkupKind::DimCheck, MarkupSpace::View(3), vec![[0.0, 0.0, 0.0], [3.0, 4.0, 0.0]]);
    assert_eq!(m.measured(), Some(5.0));
    assert_eq!(m.dim_ok(1e-6), None, "nothing stated, nothing to compare");
    m.stated = Some(5.0);
    assert_eq!(m.dim_ok(1e-6), Some(true));
    assert_eq!(m.label(|v| format!("{v:.2}")), "5.00 = 5.00");
    m.stated = Some(5.2);
    assert_eq!(m.dim_ok(1e-3), Some(false));
    assert_eq!(m.label(|v| format!("{v:.2}")), "5.00 ≠ 5.20");
    assert_eq!(m.strokes().len(), 3, "line and two ticks");
}

/// A check keeps the scale of its view through the file; one written without it is on bare paper.
#[test]
fn a_dimension_check_keeps_the_scale_of_its_view() {
    let mut m = sheet(MarkupKind::DimCheck, &[[0.0, 0.0], [30.0, 0.0]]);
    assert_eq!(m.real_unit(), None);
    let bare = serde_json::to_string(&m).unwrap();
    assert!(!bare.contains("scale"), "{bare}");
    m.scale = Some(100.0);
    let back: Markup = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
    assert!((back.real_unit().unwrap() * back.measured().unwrap() - 3.0).abs() < 1e-9);
    assert_eq!(serde_json::from_str::<Markup>(&bare).unwrap().scale, None);
    for bad in [0.0, -1.0, f64::NAN] {
        assert!(Markup { scale: Some(bad), ..m.clone() }.checked().is_err());
    }
}

#[test]
fn bad_shapes_are_refused_with_the_reason() {
    let cases = [
        (sheet(MarkupKind::Arrow, &[[0.0, 0.0]]), "points"),
        (sheet(MarkupKind::Arrow, &[[1.0, 1.0], [1.0, 1.0]]), "different"),
        (sheet(MarkupKind::Freehand, &[[0.0, f64::NAN], [1.0, 1.0]]), "finite"),
        (text(MarkupKind::Text, "  "), "needs text"),
        (text(MarkupKind::Stamp, ""), "needs text"),
    ];
    for (m, why) in cases {
        let e = m.checked().unwrap_err().to_string();
        assert!(e.contains(why), "{e} should say {why}");
    }
    let mut z = sheet(MarkupKind::Freehand, &[[0.0, 0.0], [1.0, 1.0]]);
    z.size = 0.0;
    assert!(z.checked().is_err(), "zero size");
    let many = vec![sheet(MarkupKind::Freehand, &[[0.0, 0.0], [1.0, 1.0]]); MARKUP_MAX + 1];
    assert!(clean(&many).is_err());
}

#[test]
fn a_markup_is_one_undo_step_and_keeps_its_shapes() {
    let mut m = Model::open(":memory:").unwrap();
    let steps = m.journal_len().unwrap();
    let shapes = [sheet(MarkupKind::Cloud, &[[0.0, 0.0], [30.0, 20.0]]), text(MarkupKind::Stamp, "  revise   now ")];
    let id = m.markup_add("Check door", "Ann", &shapes, &[]).unwrap();
    assert_eq!(m.journal_len().unwrap(), steps + 1);
    let t = m.topic_get(id).unwrap();
    assert_eq!(t.markups.len(), 2);
    assert_eq!(t.markups[1].text, "revise now", "a stamp is one line");
    assert!(t.markups.iter().all(|k| k.author == "Ann" && !k.guid.is_empty() && k.created > 0));
    assert_eq!(t.status, "open");

    let mut more = t.markups.clone();
    more.push(sheet(MarkupKind::Arrow, &[[0.0, 0.0], [5.0, 5.0]]));
    m.markup_set(id, &more).unwrap();
    assert_eq!(m.journal_len().unwrap(), steps + 2, "one step for a shape change");
    assert_eq!(m.topic_get(id).unwrap().markups.len(), 3);
    m.undo().unwrap();
    assert_eq!(m.topic_get(id).unwrap().markups, t.markups, "undo gives back the shapes exactly");
    m.undo().unwrap();
    assert!(!m.topic_exists(id));
    assert!(m.markup_add("x", "", &[], &[]).is_err(), "no shape, no markup");
    assert!(m.markup_set(9999, &shapes).is_err());
}

#[test]
fn the_list_filters_by_space_kind_status_author_and_words() {
    let m = Model::open(":memory:").unwrap();
    let a = m.markup_add("Stair rail", "Ann", &[sheet(MarkupKind::Cloud, &[[0.0, 0.0], [9.0, 9.0]])], &[]).unwrap();
    let mut v = Markup::new(MarkupKind::Arrow, MarkupSpace::View(3), vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
    v.author = "Bob".into();
    let b = m.markup_add("Duct", "Ann", &[v], &[]).unwrap();
    m.topic_comment_add(b, "Eve", "move the RISER").unwrap();
    m.topic_add(&crate::Topic::new("plain issue")).unwrap();
    m.topic_edit(a, &TopicEdit { status: Some("resolved".into()), ..TopicEdit::default() }).unwrap();

    let ids = |q: MarkupQuery| m.markup_find(&q).unwrap().into_iter().map(|r| r.issue).collect::<Vec<_>>();
    assert_eq!(ids(MarkupQuery::default()).len(), 2, "plain issues are not markups");
    assert_eq!(ids(MarkupQuery { space: Some(MarkupSpace::Sheet(7)), ..Default::default() }), [a]);
    assert_eq!(ids(MarkupQuery { kind: Some(MarkupKind::Arrow), ..Default::default() }), [b]);
    assert_eq!(ids(MarkupQuery { status: Some("Open".into()), ..Default::default() }), [b]);
    assert_eq!(ids(MarkupQuery { author: Some("bob".into()), ..Default::default() }), [b], "shape author wins");
    assert_eq!(ids(MarkupQuery { author: Some("ann".into()), ..Default::default() }), [a]);
    assert_eq!(ids(MarkupQuery { text: Some("riser".into()), ..Default::default() }), [b], "comments are searched");

    let reqs = m.markup_requests().unwrap();
    assert_eq!(reqs.len(), 1, "resolved markups ask for nothing");
    assert_eq!((reqs[0].issue, reqs[0].kind, reqs[0].on.as_str()), (b, "arrow", "view:3"));
    assert_eq!(reqs[0].comments, ["Eve: move the RISER"]);
}

#[test]
fn the_exchange_document_carries_the_shapes_back() {
    let m = Model::open(":memory:").unwrap();
    let mut d = sheet(MarkupKind::DimCheck, &[[0.0, 0.0], [12.5, 0.0]]);
    d.stated = Some(12.0);
    let id = m
        .markup_add("Dims", "Ann", &[d, text(MarkupKind::Text, "<check> & \"fix\"")], &[TopicElem::external("2O2Fr$t4X7Zf8NOew3FLOH")])
        .unwrap();
    let t = m.topic_get(id).unwrap();
    let out = t.clone().with_markup_doc();
    assert_eq!(out.bcf.docs.len(), 1);
    assert_eq!(out.clone().with_markup_doc().bcf.docs.len(), 1, "never doubled");
    let mut back = out.clone();
    back.markups.clear();
    back.take_markup_doc();
    assert_eq!(back.markups, t.markups);
    assert!(back.bcf.docs.is_empty(), "the document became shapes again");

    let mut bad = out;
    bad.markups.clear();
    bad.bcf.docs[0].file.as_mut().unwrap().data = b"not json".to_vec();
    bad.take_markup_doc();
    assert!(bad.markups.is_empty() && bad.bcf.docs.len() == 1, "an unreadable document stays attached");
}

#[test]
fn space_and_kind_words_round_trip() {
    for s in [MarkupSpace::Sheet(4), MarkupSpace::View(-2), MarkupSpace::Model, MarkupSpace::Plan(3), MarkupSpace::Drafting(8)] {
        assert_eq!(MarkupSpace::parse(&s.word()), Some(s));
    }
    for k in MarkupKind::ALL {
        assert_eq!(MarkupKind::parse(k.word()), Some(k));
    }
    assert_eq!(MarkupSpace::parse("sheet:x"), None);
}
