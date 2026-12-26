// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pass and fail fixtures for every rule of the realism critic, then the same rules over a
//! model with real solids.

use super::realism::*;
use super::{CheckScope, Severity};
use crate::solids::SolidSpec;
use crate::Model;
use ddc_geom::gsolid::{Form, Frame, Path3, Section};
use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, v3};

fn key(t: &str, i: i64) -> (String, i64) {
    (t.to_string(), i)
}

fn member(id: i64, pts: &[[f64; 3]]) -> Member {
    Member {
        key: key("solid", id),
        shape: Shape::Open,
        angle: false,
        depth: 0.2,
        axis: pts.to_vec(),
        closed: false,
        radius: None,
        bend: None,
        ecc: false,
        bearing: true,
    }
}

fn count(inp: &Input, k: &str) -> usize {
    analyze(inp).iter().filter(|i| i.msg_key == k).count()
}

fn one(f: impl FnOnce(&mut Input)) -> Input {
    let mut i = Input::default();
    f(&mut i);
    i
}

fn part(id: i64, bbox: [f64; 6], min_dim: f64) -> Part {
    Part { key: key("solid", id), bbox, min_dim, mesh: None, ..Default::default() }
}

fn cube(x0: f64, x1: f64) -> Mesh {
    let p = |x: f64, y: f64, z: f64| v3(x, y, z);
    let positions = vec![
        p(x0, 0.0, 0.0),
        p(x1, 0.0, 0.0),
        p(x1, 1.0, 0.0),
        p(x0, 1.0, 0.0),
        p(x0, 0.0, 1.0),
        p(x1, 0.0, 1.0),
        p(x1, 1.0, 1.0),
        p(x0, 1.0, 1.0),
    ];
    let t = [
        [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4],
        [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
    ];
    Mesh { positions, triangles: t.to_vec(), face_of: vec![0; 12] }
}

#[test]
fn straight_members_are_not_flagged_bent() {
    let i = one(|i| i.members.push(member(1, &[[0.0; 3], [5.0, 0.0, 0.0]])));
    assert_eq!(count(&i, K_BENT) + count(&i, K_RADIUS), 0);
}

#[test]
fn a_curved_member_without_a_bend_type_is_flagged() {
    let i = one(|i| {
        let mut m = member(1, &[[0.0; 3], [5.0, 0.0, 0.0]]);
        m.radius = Some(8.0);
        i.members.push(m);
    });
    assert_eq!(count(&i, K_BENT), 1);
    let mut kink = member(2, &[[0.0; 3], [5.0, 0.0, 0.0]]);
    kink.radius = Some(0.0);
    assert_eq!(count(&one(|i| i.members.push(kink)), K_BENT), 1);
}

#[test]
fn a_bent_or_mitred_tube_or_bar_needs_no_bend_type() {
    for shape in [Shape::Hollow, Shape::Bar] {
        for radius in [0.0, 0.05, 8.0] {
            let i = one(|i| {
                let mut m = member(1, &[[0.0; 3], [5.0, 0.0, 0.0]]);
                (m.shape, m.radius) = (shape, Some(radius));
                i.members.push(m);
            });
            assert_eq!(count(&i, K_BENT) + count(&i, K_RADIUS), 0, "{shape:?} {radius}");
        }
    }
}

#[test]
fn typed_bend_needs_the_table_radius() {
    let mk = |r: f64, method| {
        one(|i| {
            let mut m = member(1, &[[0.0; 3], [5.0, 0.0, 0.0]]);
            m.radius = Some(r);
            m.bend = Some(method);
            i.members.push(m);
        })
    };
    // open section 0.2 m deep: cold needs 5 m, hot 2 m
    assert_eq!(count(&mk(5.0, BendMethod::Cold), K_RADIUS), 0);
    assert_eq!(count(&mk(4.9, BendMethod::Cold), K_RADIUS), 1);
    assert_eq!(count(&mk(2.0, BendMethod::Hot), K_RADIUS), 0);
    assert_eq!(count(&mk(1.9, BendMethod::Hot), K_RADIUS), 1);
    assert_eq!(count(&mk(4.9, BendMethod::Cold), K_BENT), 0);
}

#[test]
fn bend_table_orders_methods_and_classes() {
    for s in [Shape::Open, Shape::Hollow, Shape::Bar] {
        let (hot, cold) = (BendMethod::Hot, BendMethod::Cold);
        assert!(min_bend_radius(s, 0.2, hot) < min_bend_radius(s, 0.2, cold));
    }
    assert!(
        min_bend_radius(Shape::Open, 0.2, BendMethod::Cold)
            > min_bend_radius(Shape::Hollow, 0.2, BendMethod::Cold)
    );
}

fn node(beam_end: [f64; 3], ecc: bool) -> Input {
    one(|i| {
        i.members.push(member(1, &[[0.0, 0.0, 0.0], [0.0, 0.0, 3.0]]));
        let mut b = member(2, &[beam_end, [4.0, 0.0, 3.0]]);
        b.ecc = ecc;
        i.members.push(b);
    })
}

#[test]
fn axes_meeting_within_a_millimetre_pass() {
    assert_eq!(count(&node([0.0, 0.0, 3.0], false), K_AXIS), 0);
    assert_eq!(count(&node([0.0005, 0.0, 3.0], false), K_AXIS), 0);
}

#[test]
fn an_axis_that_misses_the_node_is_flagged() {
    let r = analyze(&node([0.05, 0.0, 3.0], false));
    let f: Vec<_> = r.iter().filter(|i| i.msg_key == K_AXIS).collect();
    assert_eq!(f.len(), 1);
    assert!((f[0].measure.unwrap().value - 50.0).abs() < 1e-6);
    assert_eq!(count(&node([0.0015, 0.0, 3.0], false), K_AXIS), 1);
}

#[test]
fn declared_eccentricity_and_far_members_are_not_a_miss() {
    assert_eq!(count(&node([0.05, 0.0, 3.0], true), K_AXIS), 0);
    assert_eq!(count(&node([2.0, 0.0, 3.0], false), K_AXIS), 0);
}

#[test]
fn tiny_parts_are_flagged() {
    let mk = |d: f64| one(|i| i.parts.push(part(1, [0.0, 0.0, 0.0, 1.0, 1.0, 1.0], d)));
    assert_eq!(count(&mk(0.005), K_TINY), 0);
    assert_eq!(count(&mk(0.004), K_TINY), 1);
}

#[test]
fn a_hollow_section_is_as_large_as_its_outside_not_its_wall() {
    // a 50 mm square tube: a 4 mm wall is a rolled handrail section, a 1.5 mm wall is not
    let tube = |wall: f64| {
        let sq = |h: f64| Section::polygon(vec![v2(-h, -h), v2(h, -h), v2(h, h), v2(-h, h)]).outer;
        Section { outer: sq(0.025), holes: vec![sq(0.025 - wall)] }
    };
    let tiny = |wall: f64| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let form = Form::Extrusion { profile: tube(wall), start: 0.0, end: 1.1 };
        m.add_solid(&solid(l, "S355", form)).unwrap();
        left_over(&m, &[K_TINY])
    };
    assert_eq!(tiny(0.004), Vec::<String>::new());
    assert_eq!(tiny(0.0032), Vec::<String>::new());
    assert_eq!(tiny(0.0015).len(), 1);
}

#[test]
fn slivers_between_boxes() {
    let mk = |gap: f64| {
        one(|i| {
            i.parts.push(part(1, [0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 1.0));
            i.parts.push(part(2, [1.0 + gap, 0.0, 0.0, 2.0, 1.0, 1.0], 1.0));
        })
    };
    assert_eq!(count(&mk(0.0), K_SLIVER), 0);
    assert_eq!(count(&mk(0.000224), K_SLIVER), 0, "the input grid's own gap");
    assert_eq!(count(&mk(0.0005), K_SLIVER), 1);
    assert_eq!(count(&mk(0.002), K_SLIVER), 0);
}

#[test]
fn slivers_are_measured_on_the_meshes_when_they_exist() {
    let mk = |gap: f64| {
        one(|i| {
            let mut a = part(1, [0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 1.0);
            a.mesh = Some(std::sync::Arc::new(cube(0.0, 1.0)));
            let mut b = part(2, [1.0 + gap, 0.0, 0.0, 2.0, 1.0, 1.0], 1.0);
            b.mesh = Some(std::sync::Arc::new(cube(1.0 + gap, 2.0)));
            i.parts.extend([a, b]);
        })
    };
    assert_eq!(count(&mk(0.0), K_SLIVER), 0);
    assert_eq!(count(&mk(0.0004), K_SLIVER), 1);
}

#[test]
fn plate_thickness_against_the_thinnest_joined_element() {
    let mk = |thick: f64, joined: f64| {
        one(|i| {
            i.plates.push(Plate {
                key: key("solid", 9),
                thick,
                joined: vec![(key("solid", 1), 0.05), (key("solid", 2), joined)],
            })
        })
    };
    assert_eq!(count(&mk(0.04, 0.01), K_PLATE), 0);
    assert_eq!(count(&mk(0.02, 0.005), K_PLATE), 0);
    assert_eq!(count(&mk(0.02, 0.004), K_PLATE), 1);
    assert_eq!(count(&mk(0.021, 0.005), K_PLATE), 1);
    assert_eq!(count(&mk(0.03, 0.005), K_PLATE), 1);
}

fn bolt(d: f64, hole: Option<f64>, edge: Option<f64>, pitch: Option<f64>) -> Input {
    one(|i| i.bolts.push(Bolt { key: key("solid", 5), d, hole, edge, pitch }))
}

#[test]
fn bolt_diameter_comes_from_the_series() {
    assert_eq!(count(&bolt(0.020, None, None, None), K_BOLT_D), 0);
    assert_eq!(count(&bolt(0.021, None, None, None), K_BOLT_D), 1);
}

#[test]
fn bolt_hole_is_the_diameter_plus_a_clearance() {
    assert_eq!(count(&bolt(0.020, Some(0.022), None, None), K_BOLT_HOLE), 0);
    assert_eq!(count(&bolt(0.020, Some(0.0201), None, None), K_BOLT_HOLE), 1);
    assert_eq!(count(&bolt(0.020, Some(0.026), None, None), K_BOLT_HOLE), 1);
}

#[test]
fn bolt_edge_and_pitch_have_minimums() {
    // hole 22 mm: edge >= 26.4 mm, pitch >= 48.4 mm
    let ok = bolt(0.020, Some(0.022), Some(0.030), Some(0.050));
    assert_eq!(count(&ok, K_BOLT_EDGE) + count(&ok, K_BOLT_PITCH), 0);
    let bad = bolt(0.020, Some(0.022), Some(0.020), Some(0.040));
    assert_eq!(count(&bad, K_BOLT_EDGE), 1);
    assert_eq!(count(&bad, K_BOLT_PITCH), 1);
}

#[test]
fn rebar_cover_is_not_below_the_bar_or_the_floor() {
    let mk = |d: f64, cover: f64| {
        let k = key("rebar_set", 1);
        one(|i| i.rebar.push(Rebar { key: k.clone(), d, cover: Some(cover), spacing: None }))
    };
    assert_eq!(count(&mk(0.016, 0.025), K_COVER), 0);
    assert_eq!(count(&mk(0.016, 0.010), K_COVER), 1);
    assert_eq!(count(&mk(0.032, 0.020), K_COVER), 1);
}

#[test]
fn stirrup_spacing_stays_within_limits() {
    let mk = |s: (f64, f64)| {
        let k = key("rebar_set", 1);
        one(|i| i.rebar.push(Rebar { key: k.clone(), d: 0.008, cover: None, spacing: Some(s) }))
    };
    assert_eq!(count(&mk((0.15, 0.15)), K_STIRRUP), 0);
    assert_eq!(count(&mk((0.10, 0.30)), K_STIRRUP), 0);
    assert_eq!(count(&mk((0.05, 0.40)), K_STIRRUP), 1);
    assert_eq!(count(&mk((0.04, 0.10)), K_STIRRUP), 1);
}

#[test]
fn stair_riser_and_tread_limits() {
    let mk = |riser: f64, tread: f64| {
        one(|i| i.stairs.push(Stair { key: key("stair", 1), riser, tread }))
    };
    assert_eq!(analyze(&mk(0.17, 0.28)).len(), 0);
    assert_eq!(count(&mk(0.25, 0.28), K_RISER), 1);
    assert_eq!(count(&mk(0.17, 0.15), K_TREAD), 1);
}

#[test]
fn a_floor_or_wall_nothing_carries_is_floating() {
    let cube = |z0: f64, z1: f64| [0.0, 0.0, z0, 1.0, 1.0, z1];
    let judged = |built: Vec<(&str, i64, f64, f64)>, ground: f64| {
        one(|i| {
            i.ground_z = Some(ground);
            i.built = built.iter().map(|b| (key(b.0, b.1), cube(b.2, b.3))).collect();
        })
    };
    let raised = judged(vec![("wall", 1, 0.0, 3.0), ("slab", 2, 5.0, 5.2)], 0.0);
    let found = analyze(&raised);
    assert_eq!(count(&raised, K_FLOAT), 1, "{found:?}");
    assert_eq!(found[0].keys, vec![key("slab", 2)]);
    assert_eq!(count(&judged(vec![("wall", 1, 0.0, 3.0), ("slab", 2, 3.0, 3.2)], 0.0), K_FLOAT), 0);
    assert_eq!(count(&judged(vec![("wall", 1, 0.0, 3.0)], -3.0), K_FLOAT), 0, "a basement level below");
}

fn floating(parts: &[(i64, f64, f64)], supports: Vec<[f64; 6]>) -> Input {
    one(|i| {
        i.ground_z = Some(0.0);
        i.supports = supports;
        for (id, z0, z1) in parts {
            i.parts.push(part(*id, [0.0, 0.0, *z0, 1.0, 1.0, *z1], 1.0));
        }
    })
}

#[test]
fn parts_on_the_ground_or_chained_to_it_do_not_float() {
    assert_eq!(count(&floating(&[(1, 0.0, 1.0)], vec![]), K_FLOAT), 0);
    let chain = floating(&[(1, 0.0, 1.0), (2, 1.0, 2.0), (3, 2.0, 3.0)], vec![]);
    assert_eq!(count(&chain, K_FLOAT), 0);
    let on_slab = floating(&[(1, 2.0, 3.0)], vec![[-1.0, -1.0, 1.0, 2.0, 2.0, 2.0]]);
    assert_eq!(count(&on_slab, K_FLOAT), 0);
}

#[test]
fn a_part_in_the_air_floats_once_per_group() {
    let i = floating(&[(1, 0.0, 1.0), (2, 2.0, 3.0), (3, 3.0, 4.0)], vec![]);
    let r = analyze(&i);
    let f: Vec<_> = r.iter().filter(|x| x.msg_key == K_FLOAT).collect();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].keys[0], key("solid", 2));
    assert_eq!(f[0].args[1].1, "2");
}

#[test]
fn no_level_means_no_floating_verdict() {
    let mut i = floating(&[(1, 5.0, 6.0)], vec![]);
    i.ground_z = None;
    assert_eq!(count(&i, K_FLOAT), 0);
}

fn body(id: i64, bbox: [f64; 6], volume: f64, area: f64, glass: bool) -> Part {
    Part { volume, area, glass, ..part(id, bbox, 1.0) }
}

#[test]
fn solid_glass_filled_blocks_and_unit_slips_are_flagged() {
    // 200 x 20 x 23 m of glass: the whole block is glass
    let i = one(|i| {
        let (v, a) = (92_000.0, 2.0 * (200.0 * 20.0 + 200.0 * 23.0 + 20.0 * 23.0));
        i.parts.push(body(1, [0.0, 0.0, 0.0, 200.0, 20.0, 23.0], v, a, true));
        // a 12 mm pane is fine
        i.parts.push(body(2, [0.0, 0.0, 0.0, 3.0, 0.012, 2.0], 3.0 * 0.012 * 2.0, 2.0 * (6.0 + 0.036 + 0.024), true));
    });
    assert_eq!(count(&i, K_GLASS), 1);
    assert_eq!(count(&i, K_BULK), 0, "glass is reported once");
    // the same block in stone is a filled block
    let i = one(|i| {
        let (v, a) = (92_000.0, 2.0 * (200.0 * 20.0 + 200.0 * 23.0 + 20.0 * 23.0));
        i.parts.push(body(1, [0.0, 0.0, 0.0, 200.0, 20.0, 23.0], v, a, false));
    });
    assert_eq!(count(&i, K_BULK), 1);
    // a footing 3 x 3 x 1 m is not
    let i = one(|i| i.parts.push(body(1, [0.0, 0.0, -1.0, 3.0, 3.0, 0.0], 9.0, 30.0, false)));
    assert_eq!(count(&i, K_BULK) + count(&i, K_SIZE), 0);
    // millimetres taken as metres
    let i = one(|i| i.parts.push(body(1, [0.0, 0.0, 0.0, 6000.0, 6000.0, 800.0], 2.9e10, 8e7, false)));
    assert_eq!(count(&i, K_SIZE), 1);
}

#[test]
fn a_body_far_outside_the_walls_is_flagged() {
    let wall = |x0: f64, y0: f64, x1: f64, y1: f64| [x0, y0, 0.0, x1, y1, 3.0];
    let i = one(|i| {
        i.supports = vec![wall(0.0, 0.0, 10.0, 0.2), wall(0.0, 8.0, 10.0, 8.2), wall(0.0, 0.0, 0.2, 8.0), wall(9.8, 0.0, 10.0, 8.0)];
        i.parts.push(body(1, [2.0, 2.0, 0.0, 4.0, 3.0, 1.0], 1.0, 1.0, false));
        i.parts.push(body(2, [2.0, -4.0, 0.0, 6.0, -0.5, 0.2], 1.0, 1.0, false));
        i.parts.push(body(3, [-0.5, 2.0, 0.0, 0.0, 3.0, 1.0], 1.0, 1.0, false));
    });
    let n: Vec<_> = analyze(&i).into_iter().filter(|x| x.msg_key == K_OUTSIDE).collect();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].keys[0].1, 2);
}

#[test]
fn every_issue_has_a_catalog_key_and_a_measure() {
    let mut i = Input::default();
    let mut m = member(1, &[[0.0; 3], [5.0, 0.0, 0.0]]);
    m.radius = Some(2.0);
    i.members.push(m);
    i.parts.push(part(1, [0.0; 6], 0.001));
    for x in analyze(&i) {
        assert!(KEYS.contains(&x.msg_key));
        assert!(x.measure.is_some());
        assert!(x.severity <= Severity::Warning);
    }
}

#[test]
fn the_same_input_gives_the_same_findings_in_the_same_order() {
    let mut i = node([1.0, 0.0, 0.0], false);
    i.parts.push(part(1, [0.0; 6], 0.001));
    i.parts.push(part(2, [5.0, 5.0, 5.0, 6.0, 6.0, 6.0], 0.001));
    let a = format!("{:?}", analyze(&i));
    let b = format!("{:?}", analyze(&i));
    assert!(!analyze(&i).is_empty());
    assert_eq!(a, b);
}

// ---- over a model with real solids ----

fn i_section() -> Section {
    // 200 x 100 I with 8 mm flanges and a 5 mm web
    let (h, b, tf, tw) = (0.2, 0.1, 0.008, 0.005);
    let pts = [
        (-b / 2.0, -h / 2.0), (b / 2.0, -h / 2.0), (b / 2.0, -h / 2.0 + tf),
        (tw / 2.0, -h / 2.0 + tf), (tw / 2.0, h / 2.0 - tf), (b / 2.0, h / 2.0 - tf),
        (b / 2.0, h / 2.0), (-b / 2.0, h / 2.0), (-b / 2.0, h / 2.0 - tf),
        (-tw / 2.0, h / 2.0 - tf), (-tw / 2.0, -h / 2.0 + tf), (-b / 2.0, -h / 2.0 + tf),
    ];
    Section::polygon(pts.iter().map(|p| v2(p.0, p.1)).collect())
}

fn solid(level: i64, material: &str, form: Form) -> SolidSpec {
    SolidSpec {
        level,
        name: "s".into(),
        void: false,
        material: material.into(),
        ifc: None,
        frame: Frame::default(),
        form,
    }
}

fn arc_sweep() -> Form {
    Form::Sweep {
        profile: i_section(),
        path: Path3 {
            pts: vec![v3(0.0, 0.0, 0.0), v3(6.0, 0.0, 0.0)],
            bulges: vec![0.4],
            smooth: None,
        },
    }
}

fn bent_count(m: &Model, k: &str) -> usize {
    critique(m, &CheckScope::All).unwrap().iter().filter(|f| f.msg_key == k).count()
}

#[test]
fn a_swept_i_section_on_an_arc_is_a_bent_straight_profile_until_typed() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let id = m.add_solid(&solid(l, "S355", arc_sweep())).unwrap();
    assert_eq!(bent_count(&m, K_BENT), 1);
    // chord 6 m, bulge 0.4: radius 6 * 1.16 / 1.6 = 4.35 m, under the 5 m cold minimum
    m.update_solid(id, &solid(l, "S355;bent=cold", arc_sweep())).unwrap();
    assert_eq!(bent_count(&m, K_BENT), 0);
    assert_eq!(bent_count(&m, K_RADIUS), 1);
    m.update_solid(id, &solid(l, "S355;bent=hot", arc_sweep())).unwrap();
    assert_eq!(bent_count(&m, K_RADIUS), 0);
}

#[test]
fn straight_extruded_members_with_met_axes_are_clean() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let ext = |z1: f64| Form::Extrusion { profile: i_section(), start: 0.0, end: z1 };
    m.add_solid(&solid(l, "S355", ext(3.0))).unwrap();
    let r = critique(&m, &CheckScope::All).unwrap();
    assert!(r.iter().all(|f| !KEYS[..3].contains(&f.msg_key)), "{r:?}");
}

#[test]
fn a_revolved_ring_is_a_bent_member_with_its_radius() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let ring = |mat: &str| {
        solid(
            l,
            mat,
            Form::Revolve {
                profile: i_section(),
                axis_o: v2(-3.0, 0.0),
                axis_d: v2(0.0, 1.0),
                start: 0.0,
                end: 2.0 * std::f64::consts::PI,
            },
        )
    };
    let id = m.add_solid(&ring("S355")).unwrap();
    assert_eq!(bent_count(&m, K_BENT), 1);
    m.update_solid(id, &ring("S355;bent=cold")).unwrap();
    assert_eq!(bent_count(&m, K_BENT), 0);
    assert_eq!(bent_count(&m, K_RADIUS), 1, "a 200 mm I cold-bent needs 5 m");
    m.update_solid(id, &ring("S355;bent=hot")).unwrap();
    assert_eq!(bent_count(&m, K_BENT) + bent_count(&m, K_RADIUS), 0);
}

#[test]
fn tags_do_not_change_the_material() {
    let (base, t) = super::realism_input::tags_of("S355;bent=cold;ecc;bolt=M20;hole=22");
    assert_eq!(base, "S355");
    assert_eq!(t.bend, Some(BendMethod::Cold));
    assert!(t.ecc);
    assert_eq!(t.bolt, Some(Some(0.020)));
    assert_eq!(t.hole, Some(0.022));
    assert_eq!(super::realism_input::tags_of("concrete").1, Default::default());
}

#[test]
fn an_empty_model_is_clean_and_the_rule_is_registered() {
    let m = Model::open(":memory:").unwrap();
    assert!(critique(&m, &CheckScope::All).unwrap().is_empty());
    assert!(super::rules().iter().any(|r| r.id() == "realism"));
}

// ---- gate: gazebo and sphere fixtures ----

fn column(m: &mut Model, l: i64, x: f64, y: f64) -> i64 {
    let mut s = solid(l, "S355", Form::Extrusion { profile: i_section(), start: 0.0, end: 3.0 });
    s.frame.o = v3(x, y, 0.0);
    m.add_solid(&s).unwrap()
}

/// A beam along x at height 3 m, its axis starting at `x0`.
fn beam(l: i64, x0: f64, y: f64, len: f64, mat: &str) -> SolidSpec {
    let mut s = solid(l, mat, Form::Extrusion { profile: i_section(), start: 0.0, end: len });
    s.frame = Frame {
        o: v3(x0, y, 3.0),
        x: v3(0.0, 1.0, 0.0),
        y: v3(0.0, 0.0, 1.0),
        z: v3(1.0, 0.0, 0.0),
    };
    s
}

fn left_over(m: &Model, keys: &[&str]) -> Vec<String> {
    critique(m, &CheckScope::All)
        .unwrap()
        .into_iter()
        .filter(|f| keys.contains(&f.msg_key))
        .map(|f| format!("{} {:?}", f.msg_key, f.args))
        .collect()
}

#[test]
fn gazebo_has_no_bent_straight_profile_and_no_missed_node_after_correction() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (0.0, 4.0), (4.0, 4.0)] {
        column(&mut m, l, x, y);
    }
    // first draft: a rolled rafter drawn bent, and a beam whose axis stops 20 mm short of the node
    let rafter = m.add_solid(&solid(l, "S355", arc_sweep())).unwrap();
    let eave = m.add_solid(&beam(l, 0.02, 0.0, 3.98, "S355")).unwrap();
    let first = left_over(&m, &[K_BENT, K_AXIS]);
    assert!(first.iter().any(|f| f.starts_with(K_BENT)), "{first:?}");
    assert!(first.iter().any(|f| f.starts_with(K_AXIS)), "{first:?}");
    // the corrections the findings ask for
    m.update_solid(rafter, &solid(l, "S355;bent=hot", arc_sweep())).unwrap();
    m.update_solid(eave, &beam(l, 0.0, 0.0, 4.0, "S355")).unwrap();
    assert_eq!(left_over(&m, &[K_BENT, K_AXIS]), Vec::<String>::new());
}

#[test]
fn a_sphere_of_revolution_is_not_a_bent_profile() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let n = 24;
    let r = 1.0;
    let pts = (0..=n)
        .map(|i| {
            let a = std::f64::consts::PI * i as f64 / n as f64 - std::f64::consts::FRAC_PI_2;
            v2(r * a.cos(), r * a.sin())
        })
        .collect();
    m.add_solid(&solid(
        l,
        "glass",
        Form::Revolve {
            profile: Section::polygon(pts),
            axis_o: v2(0.0, 0.0),
            axis_d: v2(0.0, 1.0),
            start: 0.0,
            end: 2.0 * std::f64::consts::PI,
        },
    ))
    .unwrap();
    assert_eq!(left_over(&m, &[K_BENT, K_AXIS]), Vec::<String>::new());
}

/// Two bodies of 0.2 x 0.2 m: a post, and a bar along x stopping 20 mm short of it.
fn short_of_the_post(mat: &str, ifc: Option<&str>) -> usize {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let square = || Section::polygon(vec![v2(-0.1, -0.1), v2(0.1, -0.1), v2(0.1, 0.1), v2(-0.1, 0.1)]);
    let class = ifc.map(|c| crate::solids::SolidIfc::new(c, None).unwrap());
    let mut post = solid(l, mat, Form::Extrusion { profile: square(), start: 0.0, end: 4.0 });
    post.ifc = class.clone();
    m.add_solid(&post).unwrap();
    let mut bar = beam(l, 0.02, 0.0, 3.98, mat);
    bar.form = Form::Extrusion { profile: square(), start: 0.0, end: 3.98 };
    bar.ifc = class;
    m.add_solid(&bar).unwrap();
    left_over(&m, &[K_AXIS]).len()
}

#[test]
fn axis_miss_is_judged_on_load_bearing_members_only() {
    // coursed stone, brickwork and finishes are elongated but carry no frame node
    for mat in ["stone", "brick", "plaster"] {
        assert_eq!(short_of_the_post(mat, None), 0, "{mat}");
    }
    assert_eq!(short_of_the_post("S355", Some("IfcRailing")), 0);
    // frames: by material, by class
    for mat in ["S355", "S275", "concrete C30/37", "Glulam GL24h", "timber"] {
        assert_eq!(short_of_the_post(mat, None), 1, "{mat}");
    }
    for class in ["IfcColumn", "IfcBeam", "IfcMember"] {
        assert_eq!(short_of_the_post("stone", Some(class)), 1, "{class}");
    }
}

#[test]
fn a_rolled_section_is_a_member_and_an_odd_stone_outline_is_not() {
    let pair = |profile: fn() -> Section, mat: &str| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        m.add_solid(&solid(l, mat, Form::Extrusion { profile: profile(), start: 0.0, end: 4.0 })).unwrap();
        let mut bar = beam(l, 0.02, 0.0, 3.98, mat);
        bar.form = Form::Extrusion { profile: profile(), start: 0.0, end: 3.98 };
        m.add_solid(&bar).unwrap();
        left_over(&m, &[K_AXIS]).len()
    };
    let wedge = || Section::polygon(vec![v2(-0.1, -0.1), v2(0.1, -0.1), v2(0.0, 0.1)]);
    assert_eq!(pair(wedge, "stone"), 0);
    assert_eq!(pair(wedge, "sandstone ashlar"), 0);
    // a grade no list names, in a rolled section
    assert_eq!(pair(i_section, "E355"), 1);
    assert_eq!(pair(i_section, "brick"), 0);
}

#[test]
fn a_beam_resting_on_a_stone_pier_has_met_its_node() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let square = || Section::polygon(vec![v2(-0.1, -0.1), v2(0.1, -0.1), v2(0.1, 0.1), v2(-0.1, 0.1)]);
    m.add_solid(&solid(l, "stone", Form::Extrusion { profile: square(), start: 0.0, end: 3.0 })).unwrap();
    m.add_solid(&beam(l, 0.0, 0.0, 4.0, "S355")).unwrap();
    // a steel post running past a few centimetres off the same end
    let mut post = solid(l, "S355", Form::Extrusion { profile: i_section(), start: 0.0, end: 4.0 });
    post.frame.o = v3(0.0, 0.05, 0.0);
    m.add_solid(&post).unwrap();
    assert_eq!(left_over(&m, &[K_AXIS]), Vec::<String>::new());
}

#[test]
fn solid_glass_is_glazing_and_not_what_only_has_the_word() {
    for (material, flagged) in [("glass", 1), ("Laminated glass #9fb4c2", 1), ("Glass wool", 0)] {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let square = Section::polygon(vec![v2(0.0, 0.0), v2(0.4, 0.0), v2(0.4, 0.4), v2(0.0, 0.4)]);
        let form = Form::Extrusion { profile: square, start: 0.0, end: 3.0 };
        m.add_solid(&solid(l, material, form)).unwrap();
        assert_eq!(bent_count(&m, K_GLASS), flagged, "{material}");
    }
}

fn rect(w: f64, h: f64) -> Section {
    Section::polygon(vec![v2(-w / 2.0, -h / 2.0), v2(w / 2.0, -h / 2.0), v2(w / 2.0, h / 2.0), v2(-w / 2.0, h / 2.0)])
}

#[test]
fn a_full_turn_too_tight_to_bend_is_a_turned_part() {
    let turned = |pts: &[(f64, f64)], end: f64| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let profile = Section::polygon(pts.iter().map(|&(x, y)| v2(x, y)).collect());
        let form = Form::Revolve { profile, axis_o: v2(0.0, 0.0), axis_d: v2(0.0, 1.0), start: 0.0, end };
        m.add_solid(&solid(l, "steel", form)).unwrap();
        left_over(&m, &[K_BENT, K_RADIUS]).len()
    };
    let full = 2.0 * std::f64::consts::PI;
    let cover = [(0.020, 0.0), (0.060, 0.0), (0.060, 0.006), (0.026, 0.006), (0.026, 0.030), (0.020, 0.030)];
    let casing = [(0.14, 0.0), (0.24, 0.0), (0.24, 0.008), (0.148, 0.008), (0.148, 0.10), (0.14, 0.10)];
    assert_eq!(turned(&cover, full), 0, "a turned cover");
    assert_eq!(turned(&casing, full), 0, "a casing");
    assert_eq!(turned(&casing, full / 2.0), 1, "a half of it is a bent piece");
    // a ring the author calls bent keeps its radius, and a large rolled ring its finding
    let ring = |mat: &str, profile: Section, radius: f64, key: &str| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let form = Form::Revolve { profile, axis_o: v2(-radius, 0.0), axis_d: v2(0.0, 1.0), start: 0.0, end: full };
        m.add_solid(&solid(l, mat, form)).unwrap();
        left_over(&m, &[key]).len()
    };
    assert_eq!(ring("S355;bent=hot", i_section(), 0.3, K_RADIUS), 1, "bent too tight");
    assert_eq!(ring("S355", i_section(), 1.9, K_BENT), 1, "an I ring 3.8 m across");
}

#[test]
fn a_section_swept_once_round_a_fine_ring_is_a_turned_part() {
    // an angle for the wall of a hollow body. On a level ring `x` points to the centre and `y` along
    // the axis; on an upright one `x` runs along the axis and `y` outwards
    let wall = |x: f64, y: f64| {
        let (a, b, t) = (x - 0.05, x + 0.05, 0.008);
        let pts = [(a, y), (b, y), (b, y + t), (a + t, y + t), (a + t, y + 0.1), (a, y + 0.1)];
        Section::polygon(pts.iter().map(|&(x, y)| v2(x, y)).collect())
    };
    // `turns` of 1.0 closes the ring; `upright` stands it in a vertical plane
    let swept = |mat: &str, profile: Section, r: f64, sides: usize, turns: f64, upright: bool, key: &str| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let n = (sides as f64 * turns).round() as usize;
        let pts = (0..=n)
            .map(|i| {
                let a = 2.0 * std::f64::consts::PI * i as f64 / sides as f64;
                if upright { v3(0.0, r * a.cos(), 1.0 + r * a.sin()) } else { v3(r * a.cos(), r * a.sin(), 1.0) }
            })
            .collect();
        m.add_solid(&solid(l, mat, Form::Sweep { profile, path: Path3::polyline(pts) })).unwrap();
        left_over(&m, &[key]).len()
    };
    let casing = || wall(0.0, 0.3);
    assert_eq!(swept("S355", casing(), 0.19, 96, 1.0, false, K_BENT), 0, "a casing");
    assert_eq!(swept("S355", wall(0.0, 0.0), 0.19, 96, 1.0, true, K_BENT), 0, "a casing on a level axis");
    assert_eq!(swept("S355", casing(), 0.19, 96, 1.0, true, K_BENT), 1, "0.3 m further out it is a large ring");
    assert_eq!(swept("S355", casing(), 0.19, 96, 0.7, false, K_BENT), 1, "an opened ring stays judged");
    assert_eq!(swept("S355", casing(), 0.19, 8, 1.0, false, K_BENT), 1, "an octagon frame is bent");
    assert_eq!(swept("S355;bent=hot", casing(), 0.19, 96, 1.0, false, K_RADIUS), 1, "bent by its author");
    // the section carried 0.6 m outwards of a small path is a large ring
    assert_eq!(swept("S355", wall(-0.6, 0.3), 0.19, 96, 1.0, false, K_BENT), 1, "an offset section");
    // an angle rolled into a ring and classed as a member is not excused, swept or revolved
    let pts = (0..=96).map(|i| 2.0 * std::f64::consts::PI * f64::from(i % 96) / 96.0);
    let path = Path3::polyline(pts.map(|a| v3(0.4 * a.cos(), 0.4 * a.sin(), 1.0)).collect());
    let ring = Form::Revolve {
        profile: wall(0.0, 0.0),
        axis_o: v2(-0.4, 0.0),
        axis_d: v2(0.0, 1.0),
        start: 0.0,
        end: 2.0 * std::f64::consts::PI,
    };
    for form in [Form::Sweep { profile: wall(0.0, 0.0), path }, ring] {
        for (class, want) in [(None, 0), (Some("IfcMember"), 1)] {
            let mut m = Model::open(":memory:").unwrap();
            let l = m.add_level("L1", 0.0).unwrap();
            let mut s = solid(l, "S355", form.clone());
            s.ifc = class.map(|c| crate::solids::SolidIfc::new(c, None).unwrap());
            m.add_solid(&s).unwrap();
            assert_eq!(left_over(&m, &[K_BENT]).len(), want, "{class:?}");
        }
    }
}

#[test]
fn a_beam_cut_back_to_a_column_face_has_met_its_node() {
    let beam_from = |x: f64, y: f64| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        m.add_solid(&solid(l, "S355", Form::Extrusion { profile: rect(0.5, 0.3), start: 0.0, end: 4.0 })).unwrap();
        let mut b = beam(l, x, y, 4.0 - x, "S355");
        b.form = Form::Extrusion { profile: rect(0.16, 0.16), start: 0.0, end: 4.0 - x };
        m.add_solid(&b).unwrap();
        left_over(&m, &[K_AXIS]).len()
    };
    assert_eq!(beam_from(0.25, 0.0), 0, "on the face");
    assert_eq!(beam_from(0.265, 0.0), 0, "room for an end plate");
    assert_eq!(beam_from(0.265, 0.02), 1, "its line passes the column axis");
    assert_eq!(beam_from(0.02, 0.0), 1, "drawn short inside the column");
    // along the column's 0.3 side the face is at 0.15: 140 mm of air is no end plate
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    m.add_solid(&solid(l, "S355", Form::Extrusion { profile: rect(0.5, 0.3), start: 0.0, end: 4.0 })).unwrap();
    let mut b = solid(l, "S355", Form::Extrusion { profile: rect(0.16, 0.16), start: 0.0, end: 3.0 });
    b.frame = Frame { o: v3(0.0, 0.29, 3.0), x: v3(-1.0, 0.0, 0.0), y: v3(0.0, 0.0, 1.0), z: v3(0.0, 1.0, 0.0) };
    m.add_solid(&b).unwrap();
    assert_eq!(left_over(&m, &[K_AXIS]).len(), 1, "short of the face");
}

#[test]
fn a_column_or_mullion_running_on_past_a_joint_misses_nothing() {
    // an I column ending at 3 m; the strut's axis lies 80 mm lower and starts at `x`
    let strut = |x: f64, y: f64| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        column(&mut m, l, 0.0, 0.0);
        let mut b = beam(l, x, y, 3.0, "S355");
        b.frame.o = v3(x, y, 2.92);
        b.form = Form::Extrusion { profile: rect(0.14, 0.14), start: 0.0, end: 3.0 };
        m.add_solid(&b).unwrap();
        left_over(&m, &[K_AXIS]).len()
    };
    assert_eq!(strut(0.0025, 0.0), 0, "stopped on the web face");
    assert_eq!(strut(0.0025, 0.02), 1, "passing the column axis");
    assert_eq!(strut(0.02, 0.0), 1, "drawn short of the web");
    // a mullion standing on the level of its transom's axis
    let transom = |x: f64| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let form = Form::Extrusion { profile: rect(0.07, 0.07), start: 0.15, end: 3.0 };
        m.add_solid(&solid(l, "S355", form)).unwrap();
        let mut b = beam(l, x, 0.0, 1.5, "S355");
        b.frame.o = v3(x, 0.0, 0.15);
        b.form = Form::Extrusion { profile: rect(0.07, 0.07), start: 0.0, end: 1.5 };
        m.add_solid(&b).unwrap();
        left_over(&m, &[K_AXIS]).len()
    };
    assert_eq!(transom(0.035), 0, "stopped at the mullion face");
    assert_eq!(transom(0.02), 1, "drawn short inside the mullion");
}

#[test]
fn members_side_by_side_meet_no_node() {
    let pair = |w: f64, h: f64, mat: &str, len: f64, at: [f64; 3]| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        for [x, y, z] in [[0.0; 3], at] {
            let mut s = solid(l, mat, Form::Extrusion { profile: rect(w, h), start: 0.0, end: len });
            s.frame.o = v3(x, y, z);
            m.add_solid(&s).unwrap();
        }
        left_over(&m, &[K_AXIS]).len()
    };
    assert_eq!(pair(0.012, 0.012, "steel", 1.0, [0.03, 0.0, 0.0]), 0, "two handrail bars");
    assert_eq!(pair(0.16, 0.04, "timber", 5.0, [0.0, 0.04, 0.0]), 0, "one on the other");
    assert_eq!(pair(0.04, 0.16, "timber", 5.0, [0.04, 0.0, 0.0]), 0, "two lamellas");
    assert_eq!(pair(0.012, 0.012, "steel", 1.0, [0.03, 0.0, 1.0]), 1, "a splice that misses");
}

#[test]
fn faults_past_the_cap_keep_their_note() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let thread = Section::polygon(vec![v2(0.0, 0.0), v2(0.002, 0.0), v2(0.002, 0.002), v2(0.0, 0.002)]);
    for k in 0..=500 {
        let mut s = solid(l, "concrete", Form::Extrusion { profile: thread.clone(), start: 0.0, end: 1.0 });
        s.frame.o = v3(f64::from(k), 0.0, 0.0);
        m.add_solid(&s).unwrap();
    }
    let found = faults(&m, &CheckScope::All).unwrap();
    assert!(found.iter().any(|f| f.msg_key == "ai.check.more"), "{}", found.len());
}

#[test]
fn fittings_and_machine_parts_are_not_frame_members() {
    let square = |h: f64| Section::polygon(vec![v2(-h, -h), v2(h, -h), v2(h, h), v2(-h, h)]);
    // a post and a bar stopping 20 mm short of it: a node missed by a member, nothing for a pin
    let miss_of = |len: f64, profile: Section| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        column(&mut m, l, 0.0, 0.0);
        let mut bar = beam(l, 0.02, 0.0, len, "S355");
        bar.form = Form::Extrusion { profile, start: 0.0, end: len };
        m.add_solid(&bar).unwrap();
        left_over(&m, &[K_AXIS]).len()
    };
    let miss = |len: f64, half: f64| miss_of(len, square(half));
    // a stub of a rolled open section is a frame piece however short
    let angle = [(-0.03, -0.03), (0.03, -0.03), (0.03, -0.024), (-0.024, -0.024), (-0.024, 0.03), (-0.03, 0.03)];
    assert_eq!(miss_of(0.3, Section::polygon(angle.iter().map(|&(x, y)| v2(x, y)).collect())), 1, "an angle stub");
    assert_eq!(miss(3.0, 0.02), 1, "a bracing bar");
    assert_eq!(miss(0.3, 0.008), 0, "a pin");
    assert_eq!(miss(3.0, 0.004), 0, "a weld bead");
    // the same stub with gussets at its two ends, and a bracing angle with them, miss their node;
    // lapped face to face on two parts along its length it is a cleat, whatever its length
    let l_section = || Section::polygon(angle.iter().map(|&(x, y)| v2(x, y)).collect());
    let slab = |x: (f64, f64), y: (f64, f64), z: (f64, f64)| {
        let pts = vec![v2(x.0, y.0), v2(x.1, y.0), v2(x.1, y.1), v2(x.0, y.1)];
        let form = Form::Extrusion { profile: Section::polygon(pts), start: z.0, end: z.1 };
        let mut s = solid(0, "S355;ecc", form);
        s.frame.o = v3(0.0, 0.0, 0.0);
        s
    };
    let beside = |len: f64, others: &[((f64, f64), (f64, f64), (f64, f64))]| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        column(&mut m, l, 0.0, 0.0);
        let mut bar = beam(l, 0.02, 0.0, len, "S355");
        bar.form = Form::Extrusion { profile: l_section(), start: 0.0, end: len };
        m.add_solid(&bar).unwrap();
        for &(x, y, z) in others {
            let mut s = slab(x, y, z);
            s.level = l;
            m.add_solid(&s).unwrap();
        }
        let miss = left_over(&m, &[K_AXIS]).len();
        let listed = left_over(&m, &[K_FIXING]);
        // the note is no task: a correct cleat leaves the critic nothing to correct
        let tasks = faults(&m, &CheckScope::All).unwrap();
        assert!(tasks.iter().all(|f| f.msg_key != K_FIXING), "{tasks:?}");
        assert_eq!(listed.len(), usize::from(miss == 0), "{listed:?}");
        assert!(listed.iter().all(|f| f.contains("solid:")), "{listed:?}");
        miss
    };
    let ends = |len: f64| {
        [((len + 0.02, len + 0.03), (-0.1, 0.1), (2.9, 3.1)), ((0.01, 0.02), (-0.1, 0.1), (2.9, 3.1))]
    };
    let under = |len: f64| ((0.02, len + 0.02), (-0.03, 0.07), (2.95, 2.97));
    let side = |len: f64| ((0.02, len + 0.02), (-0.05, -0.03), (2.97, 3.07));
    assert_eq!(beside(0.3, &ends(0.3)), 1, "a short member between two parts");
    assert_eq!(beside(3.0, &ends(3.0)), 1, "a bracing angle");
    assert_eq!(beside(0.3, &[under(0.3)]), 1, "lapped on one part only");
    for len in [0.3, 0.6] {
        assert_eq!(beside(len, &[under(len), side(len)]), 0, "a cleat of {len} m");
    }
    // covers, boards and a deck with packing lie on a member: it keeps its node. The column, the
    // bar and the long beam each stop 20 mm short of the other member
    type Lap = ((f64, f64), (f64, f64), (f64, f64));
    let carrying = |profile: Section, len: f64, others: &[Lap]| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        column(&mut m, l, 0.0, 0.0);
        let mut bar = beam(l, 0.02, 0.0, len, "S355");
        bar.form = Form::Extrusion { profile, start: 0.0, end: len };
        m.add_solid(&bar).unwrap();
        for &(x, y, z) in others {
            let mut s = slab(x, y, z);
            s.level = l;
            m.add_solid(&s).unwrap();
        }
        (left_over(&m, &[K_AXIS]).len(), left_over(&m, &[K_FIXING]).len())
    };
    let cover = |y: (f64, f64)| ((-0.055, 0.055), y, (0.0, 3.0));
    let covers = [cover((0.1, 0.11)), cover((-0.11, -0.1))];
    assert_eq!(carrying(i_section(), 3.0, &covers), (1, 0), "a column with two cover plates");
    let board = |y: (f64, f64)| ((0.02, 3.02), y, (2.94, 3.06));
    let boards = [board((0.02, 0.05)), board((-0.05, -0.02))];
    assert_eq!(carrying(square(0.02), 3.0, &boards), (1, 0), "a bar with boards on both faces");
    let decked = [((0.02, 3.02), (-0.5, 0.5), (3.1, 3.2)), ((0.02, 3.02), (0.05, 0.06), (2.95, 3.05))];
    assert_eq!(carrying(i_section(), 3.0, &decked), (1, 0), "a beam with a deck and a packing");
    let walled = [((0.02, 3.02), (-0.5, 0.5), (3.1, 3.2)), ((0.02, 3.02), (0.05, 0.15), (2.5, 3.5))];
    assert_eq!(carrying(i_section(), 3.0, &walled), (1, 0), "an edge beam with a deck and a wall");
    // a triangular bead turned round a tube is no rolled section
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let bead = Section::polygon(vec![v2(0.0, 0.0), v2(0.012, 0.0), v2(0.0, 0.012)]);
    let form = Form::Revolve {
        profile: bead,
        axis_o: v2(-0.2, 0.0),
        axis_d: v2(0.0, 1.0),
        start: 0.0,
        end: 2.0 * std::f64::consts::PI,
    };
    m.add_solid(&solid(l, "S355", form)).unwrap();
    assert_eq!(left_over(&m, &[K_BENT, K_RADIUS]), Vec::<String>::new());
}

#[test]
fn a_thin_part_of_a_sheet_material_is_buildable_at_any_length() {
    let rect = |w: f64, h: f64| vec![v2(0.0, 0.0), v2(w, 0.0), v2(w, h), v2(0.0, h)];
    let tiny = |mat: &str, profile: Section| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        m.add_solid(&solid(l, mat, Form::Extrusion { profile, start: 0.0, end: 3.0 })).unwrap();
        left_over(&m, &[K_TINY]).len()
    };
    let flat = |t: f64| Section::polygon(rect(0.5, t));
    let tube = |t: f64| {
        let ring = |a: f64| Section::polygon(vec![v2(-a, -a), v2(a, -a), v2(a, a), v2(-a, a)]).outer;
        Section { outer: ring(0.025), holes: vec![ring(0.025 - t)] }
    };
    assert_eq!(tiny("aluminium", flat(0.0015)), 0, "sheet");
    assert_eq!(tiny("rubber", flat(0.002)), 0, "gasket");
    assert_eq!(tiny("aluminium", tube(0.0012)), 0, "hollow profile");
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    m.add_solid(&solid(l, "steel", Form::Extrusion { profile: tube(0.001), start: 0.0, end: 0.03 })).unwrap();
    assert_eq!(left_over(&m, &[K_TINY]), Vec::<String>::new(), "a bushing");
    for mat in ["steel", "aluminium", "concrete", ""] {
        assert_eq!(tiny(mat, flat(0.0002)), 1, "a sliver of a cut, {mat:?}");
    }
    for mat in ["concrete", "", "xyz123"] {
        assert_eq!(tiny(mat, flat(0.003)), 1, "{mat:?}");
    }
    for mat in ["EPDM", "neoprene", "PTFE", "Seal rubber", "Brass"] {
        assert_eq!(tiny(mat, flat(0.002)), 0, "{mat}");
    }
    for mat in ["S275", "S460"] {
        assert_eq!(tiny(mat, tube(0.0015)), 1, "{mat}: walled below catalogue");
    }
}

struct House {
    m: Model,
    level: i64,
    wtype: i64,
    stype: i64,
}

fn house() -> House {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let layer = |t: f64| [crate::LayerSpec { material: "Concrete".into(), thickness: t }];
    let wtype = m.add_wall_type("W", &layer(0.2)).unwrap();
    let stype = m.add_slab_type("S", &layer(0.15)).unwrap();
    House { m, level, wtype, stype }
}

const RING: [(f64, f64); 4] = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];

impl House {
    fn wall(&mut self, a: (f64, f64), b: (f64, f64), height: f64, base_offset: f64) -> i64 {
        let spec = crate::WallSpec { a, b, level: self.level, base_offset, height, wall_type: self.wtype, offset0: None };
        self.m.add_wall(&spec).unwrap()
    }

    fn walls(&mut self, height: f64) {
        for i in 0..4 {
            self.wall(RING[i], RING[(i + 1) % 4], height, 0.0);
        }
    }

    fn floor(&mut self, top: f64) {
        let spec = crate::SlabSpec {
            level: self.level,
            slab_type: self.stype,
            offset: top,
            outer: RING.to_vec(),
            holes: vec![],
        };
        self.m.add_slab(&spec).unwrap();
    }

    fn roof(&mut self, kind: crate::RoofKind) {
        let spec =
            crate::RoofSpec { level: self.level, slab_type: self.stype, offset: 3.0, overhang: 0.5, fascia: 0.0, kind };
        self.m.add_roof(&spec).unwrap();
    }

    fn hanging(&self) -> usize {
        bent_count(&self.m, K_FLOAT)
    }
}

fn hip() -> crate::RoofKind {
    crate::RoofKind::Footprint { ring: RING.to_vec(), slopes: vec![Some(30.0); 4], mansard: None }
}

fn flat() -> crate::RoofKind {
    let profile = vec![(0.0, 0.0), (11.0, 0.0)];
    crate::RoofKind::Extrusion { a: (-0.5, -0.5), b: (10.5, -0.5), profile, depth: 7.0 }
}

#[test]
fn the_building_outline_is_drawn_by_its_walls_and_floors() {
    let mut h = house();
    h.walls(3.0);
    h.floor(3.0);
    let with = |x: f64| {
        let mut inp = super::realism_input::collect(&h.m).unwrap();
        inp.parts.push(part(1, [x, 2.0, 0.0, x + 0.4, 2.4, 1.0], 1.0));
        count(&inp, K_OUTSIDE)
    };
    assert_eq!(with(15.0), 1, "5 m past the walls");
    assert_eq!(with(9.0), 0, "inside them");
}

#[test]
fn a_column_nothing_carries_floats_and_one_on_the_floor_does_not() {
    let mut h = house();
    let shape = crate::MemberShape::Rect { b: 0.3, h: 0.3 };
    let member_type = h.m.add_member_type("C300", &shape, "Concrete").unwrap();
    let column = |base_offset: f64, at: (f64, f64)| crate::ColumnSpec {
        level: h.level,
        top_level: None,
        member_type,
        structural: true,
        at,
        base_offset,
        top_offset: base_offset + 3.0,
        rotation: 0.0,
        top_at: None,
    };
    let (standing, hung) = (column(0.0, (2.0, 2.0)), column(5.0, (20.0, 2.0)));
    h.m.add_column(&standing).unwrap();
    assert_eq!(h.hanging(), 0);
    h.m.add_column(&hung).unwrap();
    assert_eq!(h.hanging(), 1);
}

#[test]
fn a_roof_rests_on_the_walls_trimmed_under_it() {
    for kind in [hip(), flat()] {
        let mut h = house();
        h.roof(kind.clone());
        assert_eq!(h.hanging(), 1, "no walls yet: {kind:?}");
        h.walls(4.0);
        assert_eq!(h.hanging(), 0, "{kind:?}");
    }
}

#[test]
fn small_drawing_gaps_and_a_raised_building_are_not_floating() {
    let mut h = house();
    h.walls(2.8);
    h.floor(3.0);
    assert_eq!(h.hanging(), 0, "a floor 5 cm above the walls");
    let up = h.m.add_level("Terrace", 0.6).unwrap();
    let spec = crate::WallSpec {
        a: (30.0, 0.0),
        b: (34.0, 0.0),
        level: up,
        base_offset: 0.0,
        height: 3.0,
        wall_type: h.wtype,
        offset0: None,
    };
    h.m.add_wall(&spec).unwrap();
    assert_eq!(h.hanging(), 0, "a building that starts on its own level");
    h.wall((40.0, 0.0), (44.0, 0.0), 3.0, 1.5);
    assert_eq!(h.hanging(), 1, "a wall off its level with nothing under it");
}

fn through(m: &Model) -> Vec<(&'static str, i64)> {
    let w = m.cut_warnings().unwrap();
    w.into_iter().filter(|w| w.message.starts_with("stands through roof")).map(|w| (w.table, w.id)).collect()
}

#[test]
fn walls_at_the_edge_of_a_shaft_through_the_roof_are_not_reported() {
    let mut h = house();
    h.roof(flat());
    let top = h.m.add_level("L1", 6.0).unwrap();
    let ring = [(4.0, 2.0), (6.0, 2.0), (6.0, 4.0), (4.0, 4.0)];
    let walls: Vec<i64> = (0..4).map(|i| h.wall(ring[i], ring[(i + 1) % 4], 5.0, 0.0)).collect();
    for w in &walls {
        h.m.sql()
            .execute("UPDATE wall SET top_profile=NULL, top_roof=NULL, top_auto=2, top_core=NULL WHERE id=?1", [w])
            .unwrap();
    }
    assert_eq!(through(&h.m).len(), 4, "no shaft yet");
    let shaft = crate::ShaftSpec { level: h.level, top_level: top, base_offset: 0.0, top_offset: 0.0, ring: ring.to_vec() };
    h.m.add_shaft(&shaft).unwrap();
    assert_eq!(through(&h.m), []);
}

#[test]
fn a_curtain_wall_is_judged_against_the_slope_of_a_lean_to_roof() {
    let mut h = house();
    // one slope, rising from the eave along y = 0
    let slopes = vec![Some(15.0), None, None, None];
    h.roof(crate::RoofKind::Footprint { ring: RING.to_vec(), slopes, mansard: None });
    let section = crate::parse_section("r 0.05 0.1").unwrap();
    let mut facade = |y: f64, height: f64| {
        let spec = crate::CurtainSpec {
            level: h.level,
            name: "CW".into(),
            a: (2.0, y),
            b: (8.0, y),
            bulge: 0.0,
            base_offset: 0.0,
            height,
            u: crate::GridLines::Spacing(1.5),
            v: crate::GridLines::Spacing(1.0),
            interior: section,
            border: section,
            lines: Default::default(),
            top: vec![],
        };
        let id = h.m.add_curtain_wall(&spec).unwrap();
        h.m.sql().execute("UPDATE curtain_wall SET top_profile=NULL WHERE id=?1", [id]).unwrap();
        id
    };
    let _under_the_low_side = facade(0.5, 2.5);
    let high = facade(5.0, 5.5);
    assert_eq!(through(&h.m), [("curtain_wall", high)]);
}

#[test]
fn too_many_near_pairs_leave_the_parts_still_judged() {
    // 2500 bodies in one place: more near pairs than are listed
    let mut inp = floating(&vec![(1, 0.0, 1.0); 2500], vec![]);
    inp.parts.push(part(2, [50.0, 0.0, 5.0, 51.0, 1.0, 6.0], 1.0));
    inp.built = vec![(key("slab", 3), [80.0, 0.0, 5.0, 81.0, 1.0, 5.2])];
    let found = analyze(&inp);
    let f: Vec<_> = found.iter().filter(|x| x.msg_key == K_FLOAT).map(|x| x.keys.clone()).collect();
    assert_eq!(f, [vec![key("solid", 2)]]);
}

#[test]
fn floors_of_other_storeys_are_not_candidates() {
    let mut cells = BoxCells::default();
    for i in 0..100 {
        let z = 3.0 * i as f64;
        cells.add(i, &[0.0, 0.0, z - 0.25, 40.0, 24.0, z]);
    }
    assert_eq!(cells.near(&[5.0, 5.0, 150.0, 8.0, 5.2, 151.9], 0.05), Some(vec![50]));
}

/// The grid may only save work: the pairs are those of comparing every box with every other.
#[test]
fn near_pairs_of_stacked_storeys_are_all_found() {
    let mut boxes = vec![];
    for i in 0..30 {
        let z = 3.0 * i as f64;
        boxes.push([0.0, 0.0, z - 0.25, 40.0, 24.0, z]);
        boxes.push([0.0, 0.0, z, 40.0, 0.2, z + 2.75]);
        for k in 0..12 {
            let x = 3.3 * k as f64;
            boxes.push([x, 5.0, z, x + 0.3, 5.3, z + 2.75]);
            boxes.push([x, 5.3, z + 2.45, x + 3.3, 5.5, z + 2.75]);
        }
    }
    boxes.push([10.0, 10.0, 0.0, 10.3, 10.3, 90.0]);
    let gap = |a: &[f64; 6], b: &[f64; 6]| {
        (0..3).map(|k| (a[k] - b[k + 3]).max(b[k] - a[k + 3]).max(0.0).powi(2)).sum::<f64>().sqrt()
    };
    let mut all = vec![];
    for i in 0..boxes.len() {
        all.extend((i + 1..boxes.len()).filter(|&j| gap(&boxes[i], &boxes[j]) <= 0.05).map(|j| (i, j)));
    }
    let mut found = near_pairs(&boxes, 0.05);
    found.sort_unstable();
    assert_eq!(found, all);
}

/// Cutting walls off by height first must leave the list as it was: a wall of a lower storey that
/// reaches the roof, and one that clears only the eaves of a sloped roof.
#[test]
fn walls_from_any_storey_and_over_the_low_side_of_a_slope_are_still_reported() {
    let mut h = house();
    let slopes = vec![Some(15.0), None, None, None];
    h.roof(crate::RoofKind::Footprint { ring: RING.to_vec(), slopes, mansard: None });
    let below = h.m.add_level("B1", -6.0).unwrap();
    let from_below = h.wall((2.0, 0.5), (8.0, 0.5), 11.0, 0.0);
    h.m.sql().execute("UPDATE wall SET level=?1, top_profile=NULL, top_roof=NULL, top_auto=2 WHERE id=?2", [below, from_below]).unwrap();
    let _short_below = h.wall((2.0, 1.5), (8.0, 1.5), 3.0, -6.0);
    let over_the_eave = h.wall((2.0, 0.3), (8.0, 0.3), 5.0, 0.0);
    h.m.sql().execute("UPDATE wall SET top_profile=NULL, top_roof=NULL, top_auto=2 WHERE id=?1", [over_the_eave]).unwrap();
    let mut found = through(&h.m);
    found.sort_unstable();
    assert_eq!(found, [("wall", from_below), ("wall", over_the_eave)]);
}

#[test]
fn a_class_does_not_hide_a_loose_covering() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let mut s = solid(l, "steel", Form::Extrusion { profile: rect(1.0, 0.006), start: 0.0, end: 2.0 });
    s.ifc = Some(crate::solids::SolidIfc::new("IfcCovering", Some("CLADDING")).unwrap());
    s.frame.o = v3(0.0, 0.0, 5.0);
    m.add_solid(&s).unwrap();
    assert_eq!(left_over(&m, &[K_FLOAT]).len(), 1);
}
