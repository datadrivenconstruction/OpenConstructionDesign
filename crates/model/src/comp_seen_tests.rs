// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{CompSpec, Model, PlanView, SectionSpec, ViewKind};

const FAM: &str = "family Post\ncategory generic\nhost none\n\
extrude Shaft circle(0, 0, 50mm) z(0, 2m)\n\
type \"A\"\n\
";
const PANEL: &str = "family Panel\ncategory generic\nhost none\n\
extrude Leaf rect(-1m, -50mm, 1m, 50mm) z(0, 1m)\n\
type \"A\"\n";

fn model() -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let mut t = |s: &str| {
        let f = m.load_family_def(s, false).unwrap().family;
        m.comp_type_id(f, "A").unwrap().unwrap()
    };
    let (post, panel) = (t(FAM), t(PANEL));
    (m, level, post, panel)
}

/// Looks along +y from y = 0.
fn view(m: &Model, kind: ViewKind) -> PlanView {
    let spec = SectionSpec { kind, name: "1".into(), a: (-10.0, 0.0), b: (10.0, 0.0), depth: 20.0, far_clip: true };
    m.section_view(&spec, &[]).unwrap()
}

fn lines(v: &PlanView, id: i64) -> Vec<((f64, f64), (f64, f64))> {
    v.prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Edge { table: "comp", element, a, b, .. } if *element == id => Some((*a, *b)),
            _ => None,
        })
        .collect()
}

/// Length of the vertical lines at `s`.
fn upright(l: &[((f64, f64), (f64, f64))], s: f64) -> f64 {
    l.iter().filter(|(a, b)| (a.0 - s).abs() < 1e-6 && (b.0 - s).abs() < 1e-6).map(|(a, b)| (a.1 - b.1).abs()).sum()
}

#[test]
fn a_round_post_behind_the_plane_shows_its_two_sides() {
    let (mut m, level, post, _) = model();
    let id = m.add_component(&CompSpec::at(level, post, 3.0, 5.0)).unwrap();
    for kind in [ViewKind::Section, ViewKind::Elevation] {
        let v = view(&m, kind);
        assert!(!v.prims.iter().any(|p| matches!(p, ViewPrim::SectionCut { .. })));
        let l = lines(&v, id);
        // the view line runs along +x, so s = x + 10
        for s in [12.95, 13.05] {
            assert!((upright(&l, s) - 2.0).abs() < 1e-6, "side at {s}: {l:?}");
        }
        let inner = l.iter().filter(|(a, b)| (a.0 - b.0).abs() < 1e-9 && (a.0 - 13.0).abs() < 0.049).count();
        assert_eq!(inner, 0, "no facet lines: {l:?}");
    }
}

#[test]
fn one_outline_serves_every_instance_of_a_type_and_direction() {
    let (mut m, level, post, panel) = model();
    for k in 0..20 {
        m.add_component(&CompSpec::at(level, post, -9.0 + f64::from(k) * 0.9, 5.0)).unwrap();
    }
    m.add_component(&CompSpec::at(level, panel, 0.0, 9.0)).unwrap();
    let mut turned = CompSpec::at(level, panel, 5.0, 9.0);
    turned.rotation = 0.5;
    m.add_component(&turned).unwrap();
    let c = m.comp_bodies().unwrap();
    let (crossed, behind) = c.split(v2(-10.0, 0.0), v2(1.0, 0.0), 20.0);
    assert!(crossed.is_empty());
    assert_eq!(behind.len(), 22);
    assert_eq!(c.outlines(), 3, "post, panel, turned panel");
    c.split(v2(-10.0, 1.0), v2(1.0, 0.0), 20.0);
    assert_eq!(c.outlines(), 3, "another line with the same direction adds none");
    c.split(v2(0.0, -10.0), v2(0.0, 1.0), 20.0);
    assert_eq!(c.outlines(), 6, "another direction has its own");
}

#[test]
fn components_hide_each_other_by_depth_also_when_mirrored() {
    let (mut m, level, post, panel) = model();
    let id = m.add_component(&CompSpec::at(level, post, 0.0, 6.0)).unwrap();
    let mut front = CompSpec::at(level, panel, 0.0, 3.0);
    front.mirror = true;
    let f = m.add_component(&front).unwrap();
    let v = view(&m, ViewKind::Section);
    // the panel, 1 m high, covers the lower half of the post
    assert!((upright(&lines(&v, id), 9.95) - 1.0).abs() < 1e-6, "{:?}", lines(&v, id));
    assert!((upright(&lines(&v, f), 9.0) - 1.0).abs() < 1e-6, "{:?}", lines(&v, f));
    // in front of the plane or past the far limit: not in the view
    let near = m.add_component(&CompSpec::at(level, post, 4.0, -2.0)).unwrap();
    let past = m.add_component(&CompSpec::at(level, post, 4.0, 25.0)).unwrap();
    let v = view(&m, ViewKind::Section);
    assert!(lines(&v, near).is_empty() && lines(&v, past).is_empty());
}

/// The view of one component, as on an assembly sheet: the others neither show nor hide it.
#[test]
fn a_view_of_one_component_leaves_the_others_out() {
    let (mut m, level, post, panel) = model();
    let id = m.add_component(&CompSpec::at(level, post, 0.0, 6.0)).unwrap();
    let front = m.add_component(&CompSpec::at(level, panel, 0.0, 3.0)).unwrap();
    let spec = SectionSpec { kind: ViewKind::Elevation, name: "1".into(), a: (-10.0, 0.0), b: (10.0, 0.0), depth: 20.0, far_clip: true };
    let only = std::collections::BTreeSet::from([("comp".to_string(), id)]);
    let v = m.section_view_only(&spec, &[], &only).unwrap();
    assert!((upright(&lines(&v, id), 9.95) - 2.0).abs() < 1e-6, "whole height: {:?}", lines(&v, id));
    assert!(lines(&v, front).is_empty());
}
