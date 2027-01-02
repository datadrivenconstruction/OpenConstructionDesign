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
    let spec = SectionSpec { kind, name: "1".into(), a: (-10.0, 0.0), b: (10.0, 0.0), depth: 20.0, far_clip: true, steps: vec![] };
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
    let c = m.comp_bodies(crate::Lod::Medium).unwrap();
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
    let spec = SectionSpec { kind: ViewKind::Elevation, name: "1".into(), a: (-10.0, 0.0), b: (10.0, 0.0), depth: 20.0, far_clip: true, steps: vec![] };
    let only = std::collections::BTreeSet::from([("comp".to_string(), id)]);
    let v = m.section_view_only(&spec, &[], &only).unwrap();
    assert!((upright(&lines(&v, id), 9.95) - 2.0).abs() < 1e-6, "whole height: {:?}", lines(&v, id));
    assert!(lines(&v, front).is_empty());
}

/// What stands between the plane of a section and a wall, what the plane cuts, and what does not count.
#[test]
fn what_covers_a_wall_in_a_section_is_found() {
    let (mut m, level, wall) = walled();
    let def = m.load_family_def(FAM, false).unwrap().family;
    let post = m.comp_type_id(def, "A").unwrap().unwrap();
    let win = window(&mut m);
    m.add_opening_component(wall, win, 3.0, crate::Swing::default()).unwrap();
    let id = m.add_component(&CompSpec::at(level, post, 6.0, -2.0)).unwrap();
    // from the plane at y = -5 to the near face of the wall
    let covered = |x: f64, y: f64, z: f64, shown: bool| {
        m.stands_before_wall(v3(x, y, z), v2(0.0, 1.0), -0.15 - y, crate::Lod::Medium, &|t, i| shown || (t, i) != ("comp", id)).unwrap()
    };
    assert!(covered(6.0, -5.0, 1.0, true), "the post, 2 m high");
    assert!(covered(6.0, -2.0, 1.0, true), "the plane cuts the post");
    assert!(!covered(6.0, -5.0, 1.0, false), "the post is hidden");
    assert!(!covered(6.0, -5.0, 2.5, true), "over the post");
    assert!(!covered(6.2, -5.0, 1.0, true), "beside the post");
    assert!(!covered(6.0, -1.0, 1.0, true), "the post stands before the plane");
    assert!(!covered(3.0, -5.0, 1.5, true), "a window is of its wall");
}

/// A 3D view on a sheet shows what it shows on screen: furniture, and the family in a window
/// instead of its plain frame. What the view hides stays away.
#[test]
fn a_3d_view_on_a_sheet_draws_the_components() {
    let (mut m, level, wall) = walled();
    let def = m.load_family_def(FAM, false).unwrap().family;
    let post = m.comp_type_id(def, "A").unwrap().unwrap();
    let win = window(&mut m);
    let (o, filled) = m.add_opening_component(wall, win, 3.0, crate::Swing::default()).unwrap();
    let id = m.add_component(&CompSpec::at(level, post, 6.0, -2.0)).unwrap();
    let draw = |hidden: &[(&str, i64)], off: &[&str]| {
        let spec = crate::View3dSpec {
            name: "Axon".into(),
            style: "hidden_line".into(),
            hidden: hidden.iter().map(|(t, i)| (t.to_string(), *i)).collect(),
            categories: off.iter().map(|c| crate::CategoryRule { category: c.to_string(), visible: false, transparency: 0 }).collect(),
            ..Default::default()
        };
        m.draw_view3d_spec(&spec, None).unwrap()
    };
    let all = draw(&[], &[]);
    assert!(!lines(&all, id).is_empty(), "the post");
    assert!(!lines(&all, filled).is_empty(), "the window");
    assert_eq!(of_table(&all, "opening"), 0, "no plain frame beside the family");
    let v = draw(&[("comp", id)], &[]);
    assert!(lines(&v, id).is_empty() && !lines(&v, filled).is_empty(), "the post is hidden");
    let v = draw(&[("opening", o)], &[]);
    assert!(lines(&v, filled).is_empty() && !lines(&v, id).is_empty(), "the window is hidden");
    let v = draw(&[], &["window"]);
    assert!(lines(&v, filled).is_empty() && !lines(&v, id).is_empty(), "no windows");
    let v = draw(&[], &["other"]);
    assert!(lines(&v, id).is_empty() && !lines(&v, filled).is_empty(), "the window is no other element");
    // a box round the post alone, one turned through it, and a plane that takes the post away
    let cut = |b: Option<([f64; 3], [f64; 3])>, turn: f64, cut: Option<crate::View3dCut>| {
        let spec = crate::View3dSpec { name: "Axon".into(), section_box: b, turn, cut, ..Default::default() };
        m.draw_view3d_spec(&spec, None).unwrap()
    };
    let v = cut(Some(([5.0, -3.0, -1.0], [7.0, -1.0, 3.0])), 0.0, None);
    let (boxed, whole) = (lines(&v, id), lines(&all, id));
    let same = |(p, q): (&((f64, f64), (f64, f64)), &((f64, f64), (f64, f64)))| {
        [p.0 .0 - q.0 .0, p.0 .1 - q.0 .1, p.1 .0 - q.1 .0, p.1 .1 - q.1 .1].iter().all(|d| d.abs() < 1e-9)
    };
    assert!(boxed.len() == whole.len() && boxed.iter().zip(&whole).all(same), "whole in its box: {boxed:?} {whole:?}");
    assert!(lines(&v, filled).is_empty() && of_table(&v, "wall") == 0, "outside of the box");
    let half = cut(Some(([5.0, -3.0, -1.0], [7.0, -1.0, 1.0])), 0.3, None);
    let tall = |v: &PlanView| lines(v, id).iter().map(|l| (l.1 .1 - l.0 .1).abs()).fold(0.0, f64::max);
    assert!(tall(&half) > 0.1 && tall(&half) < tall(&all) * 0.6, "{} of {}", tall(&half), tall(&all));
    let plane = crate::View3dCut { normal: [0.0, -1.0, 0.0], at: [0.0, -1.0, 0.0], offset: 0.0 };
    let v = cut(None, 0.0, Some(plane));
    assert!(lines(&v, id).is_empty() && !lines(&v, filled).is_empty(), "the post is before the plane");
}

/// A wall of 8 x 3 m along +x at y = 0, 0.3 m thick, seen from y = -5.
fn walled() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("W", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
    let w = crate::WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
    let w = m.add_walls_bound(&[w], &[0.0]).unwrap()[0];
    (m, level, w)
}

fn window(m: &mut Model) -> i64 {
    let def = ddc_geom::component::gen::window(ddc_geom::component::gen::WindowKind::Fixed);
    let f = m.load_family_def(&def, false).unwrap().family;
    m.comp_types(f).unwrap()[0].0
}

fn facade(kind: ViewKind) -> SectionSpec {
    SectionSpec { kind, name: "S".into(), a: (-1.0, -5.0), b: (9.0, -5.0), depth: 20.0, far_clip: true, steps: vec![] }
}

fn of_table(v: &PlanView, t: &str) -> usize {
    v.prims
        .iter()
        .filter(|p| match p {
            ViewPrim::Edge { table, .. } | ViewPrim::SectionCut { table, .. } | ViewPrim::Pane { table, .. } => *table == t,
            _ => false,
        })
        .count()
}

#[test]
fn a_family_window_stands_in_its_wall_on_an_elevation_and_beyond_a_section() {
    let (mut m, level, w) = walled();
    let t = window(&mut m);
    let (_, c) = m.add_opening_component(w, t, 4.0, crate::Swing::default()).unwrap();
    let post = {
        let f = m.load_family_def(FAM, false).unwrap().family;
        m.comp_type_id(f, "A").unwrap().unwrap()
    };
    let inside = m.add_component(&CompSpec::at(level, post, 1.0, 3.0)).unwrap();
    for kind in [ViewKind::Elevation, ViewKind::Section] {
        let v = m.section_view(&facade(kind), &[]).unwrap();
        let l = lines(&v, c);
        // s = x + 1: the lines lie in the opening about s = 5 and more than its outline is there
        assert!(l.len() > 4, "{kind:?}: {l:?}");
        assert!(l.iter().all(|(a, b)| (a.0 - 5.0).abs() < 1.5 && (b.0 - 5.0).abs() < 1.5), "{kind:?}: {l:?}");
        assert_eq!(of_table(&v, "opening"), 0, "{kind:?}: the family stands there, not a plain frame too");
        assert!(lines(&v, inside).is_empty(), "{kind:?}: the wall covers the post");
        let panes = v.prims.iter().filter(|p| matches!(p, ViewPrim::Pane { element, .. } if *element == c)).count();
        assert_eq!(panes > 0, kind == ViewKind::Elevation, "{kind:?}: {panes} panes");
    }
}

#[test]
fn a_section_through_a_family_window_cuts_its_parts() {
    let (mut m, _, w) = walled();
    let t = window(&mut m);
    let (_, c) = m.add_opening_component(w, t, 4.0, crate::Swing::default()).unwrap();
    let across = SectionSpec { kind: ViewKind::Section, name: "S".into(), a: (4.0, -3.0), b: (4.0, 3.0), depth: 5.0, far_clip: true, steps: vec![] };
    let v = m.section_view(&across, &[]).unwrap();
    let cut: Vec<&str> = v
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut { table: "comp", element, material, .. } if *element == c => Some(material.as_str()),
            _ => None,
        })
        .collect();
    assert!(cut.len() >= 3, "head, sill and glass: {cut:?}");
    assert_eq!(of_table(&v, "opening"), 0);
}

/// The hole a family cuts by its own shape: the wall's uncut body must not cover the window.
#[test]
fn a_window_in_a_shaped_hole_is_not_covered_by_the_uncut_wall() {
    let (mut m, _, w) = walled();
    let def = r#"{"name":"Slanted","category":"window","host":"wall","unit":"mm","types":[{"name":"Std","values":{}}],"params":[
        {"name":"Width","type":"length","default":1000},{"name":"Height","type":"length","default":1500},
        {"name":"Sill","type":"length","default":900}],"forms":[
        {"name":"Opening","extrude":{"poly":[[-500,0],[200,0],[500,1500],[-200,1500]]},"z":[-200,200],"dir":"y","void":true},
        {"name":"Foot","extrude":{"rect":["-Width/2",-30,"Width/2",30]},"z":[0,60],"material":"Wood"}]}"#;
    let p = crate::family_compose::prepare_text(def);
    assert!(p.ok(), "{}", p.problems_text());
    let f = m.define_family_json(&p.def.to_string()).unwrap().unwrap().0;
    let t = m.comp_types(f).unwrap()[0].0;
    let (_, c) = m.add_opening_component(w, t, 4.0, crate::Swing::default()).unwrap();
    let v = m.section_view(&facade(ViewKind::Elevation), &[]).unwrap();
    let l = lines(&v, c);
    // the top edge of the foot shows over the width of the hole there, 0.7 m, and not of the foot, 1 m
    let top: f64 = l.iter().filter(|(a, b)| (a.1 - 0.96).abs() < 1e-6 && (b.1 - 0.96).abs() < 1e-6).map(|(a, b)| (a.0 - b.0).abs()).sum();
    assert!((top - 0.7).abs() < 0.02, "{top}: {l:?}");
}

#[test]
fn a_view_shows_components_at_its_own_detail_level() {
    use crate::phases::ViewKey;
    let (mut m, level, _) = walled();
    let f = m
        .load_family_def("family Box\ncategory generic\nhost none\nextrude Case rect(-1m, -1m, 1m, 1m) z(0, 2m)\n\
            extrude Handle rect(-100mm, -1.1m, 100mm, -1m) z(900mm, 1m) show(fine, 3d, elev)\ntype \"A\"\n", false)
        .unwrap()
        .family;
    let t = m.comp_type_id(f, "A").unwrap().unwrap();
    let c = m.add_component(&CompSpec::at(level, t, 4.0, -2.0)).unwrap();
    let id = m.add_view_def(&facade(ViewKind::Elevation)).unwrap();
    let count = |m: &Model| {
        let (a, b) = (m.draw_view_def(id, &[]).unwrap(), m.section_view(&m.view_def(id).unwrap(), &[]).unwrap());
        assert_eq!(lines(&a, c), lines(&b, c), "the saved view and its line give one drawing");
        lines(&a, c).len()
    };
    let medium = count(&m);
    m.edit_view_gfx(ViewKey::Section(id), |g| g.detail = crate::view_gfx::DetailLevel::Fine).unwrap();
    let fine = count(&m);
    assert!(fine > medium, "{fine} lines at fine, {medium} at medium");
    m.edit_view_gfx(ViewKey::Section(id), |g| g.detail = crate::view_gfx::DetailLevel::Medium).unwrap();
    assert_eq!(count(&m), medium);
}

/// A facade of 320 windows: hidden lines are found once per type, not per window.
#[test]
fn a_facade_of_many_windows_finds_one_outline() {
    let mut m = Model::open(":memory:").unwrap();
    let wt = m.add_wall_type("W", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
    let t = window(&mut m);
    let mut placed = vec![];
    for k in 0..8 {
        let level = m.add_level(&format!("L{k}"), 3.0 * f64::from(k)).unwrap();
        let w = crate::WallSpec { a: (0.0, 0.0), b: (80.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let w = m.add_walls_bound(&[w], &[0.0]).unwrap()[0];
        for x in 0..40 {
            placed.push(m.add_opening_component(w, t, 1.0 + 2.0 * f64::from(x), crate::Swing::default()).unwrap().1);
        }
    }
    let c = m.comp_bodies(crate::Lod::Medium).unwrap();
    let (crossed, behind) = c.split(v2(-1.0, -5.0), v2(1.0, 0.0), f64::INFINITY);
    assert!(crossed.is_empty());
    assert_eq!((behind.len(), c.outlines()), (320, 1));
    let spec = SectionSpec { b: (81.0, -5.0), ..facade(ViewKind::Elevation) };
    let v = m.section_view(&spec, &[]).unwrap();
    let first = lines(&v, placed[0]).len();
    assert!(first > 4);
    assert!(placed.iter().all(|c| lines(&v, *c).len() == first), "every window shows the same lines");
}
