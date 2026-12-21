// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::pm::Pm;
use super::*;
use ddc_geom::arc::BulgeRing;
use ddc_geom::mesh::Mesh;
use rusqlite::types::Value as SqlValue;

fn near(a: V3, b: V3, tol: f64) -> bool {
    (a - b).len() <= tol
}

/// Right-handed square frame with `z` along `dir`, rolled by `roll` about it.
fn frame_along(o: V3, dir: V3, roll: f64) -> Frame {
    let z = dir.normalized();
    let (ey, ez) = basis(z);
    let x = ey * roll.cos_p() + ez * roll.sin_p();
    Frame {
        o,
        x,
        y: z.cross(x),
        z,
    }
}

fn solid(level: i64, frame: Frame, profile: Section, t0: f64, t1: f64) -> SolidSpec {
    SolidSpec {
        level,
        name: "member".into(),
        void: false,
        material: "S355".into(),
        frame,
        form: Form::Extrusion {
            profile,
            start: t0,
            end: t1,
        },
        ifc: None,
    }
}

/// An I section 300 x 150 (web 7.1, flanges 10.7), drawn lying (turned a quarter) and away
/// from the profile origin.
fn i_lying(dx: f64, dy: f64) -> Section {
    let (o, _) = Shape::I {
        h: 0.3,
        b: 0.15,
        tw: 0.0071,
        tf: 0.0107,
    }
    .rings();
    Section::polygon(o.iter().map(|p| v2(-p.y + dx, p.x + dy)).collect())
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Section {
    Section::polygon(vec![v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)])
}

/// Every vertex of one mesh lies on a vertex of the other.
fn same_body(a: &Mesh, b: &Mesh) -> bool {
    let covers = |p: &Mesh, q: &Mesh| {
        p.positions
            .iter()
            .all(|v| q.positions.iter().any(|w| near(*v, *w, 1e-6)))
    };
    covers(a, b) && covers(b, a)
}

fn count(m: &Model, t: &str) -> i64 {
    m.sql()
        .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_sloped_rolled_extrusion_has_its_centroid_line_as_axis() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L2", 3.0).unwrap();
    let f = frame_along(v3(10.0, -4.0, 1.0), v3(3.0, 1.0, 2.0), 0.7);
    // centroid of the profile at (0.2, 0.05), extrusion from 0.5 to 4.5
    let id = m
        .add_solid(&solid(l, f, rect(0.1, -0.05, 0.3, 0.15), 0.5, 4.5))
        .unwrap();
    let ax = m.member_axis("solid", id).unwrap();
    let want = |t: f64| f.o + f.x * 0.2 + f.y * 0.05 + f.z * t + v3(0.0, 0.0, 3.0);
    assert!(
        near(ax.start, want(0.5), 1e-9),
        "{:?} vs {:?}",
        ax.start,
        want(0.5)
    );
    assert!(
        near(ax.end, want(4.5), 1e-9),
        "{:?} vs {:?}",
        ax.end,
        want(4.5)
    );
    assert!((ax.length() - 4.0).abs() < 1e-9);
}

#[test]
fn a_round_bar_off_the_profile_origin_has_its_axis_through_the_centre() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let ring = BulgeRing {
        pts: vec![v2(0.6, 0.2), v2(0.4, 0.2)],
        bulges: vec![1.0, 1.0],
    };
    let f = frame_along(v3(0.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), 0.0);
    let id = m
        .add_solid(&solid(
            l,
            f,
            Section {
                outer: ring,
                holes: vec![],
            },
            0.0,
            6.0,
        ))
        .unwrap();
    let ax = m.member_axis("solid", id).unwrap();
    let c = f.x * 0.5 + f.y * 0.2;
    assert!(
        near(ax.start, c, 1e-6) && near(ax.end, c + f.z * 6.0, 1e-6),
        "{ax:?}"
    );
}

#[test]
fn a_non_prismatic_or_void_solid_has_no_axis_and_is_not_converted() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let blend = SolidSpec {
        form: Form::Blend {
            bottom: BulgeRing::from_polygon(vec![
                v2(0.0, 0.0),
                v2(1.0, 0.0),
                v2(1.0, 1.0),
                v2(0.0, 1.0),
            ]),
            top: BulgeRing::from_polygon(vec![
                v2(0.2, 0.2),
                v2(0.8, 0.2),
                v2(0.8, 0.8),
                v2(0.2, 0.8),
            ]),
            height: 2.0,
        },
        ..solid(l, Frame::default(), rect(0.0, 0.0, 1.0, 1.0), 0.0, 1.0)
    };
    let void = SolidSpec {
        void: true,
        ..solid(l, Frame::default(), rect(0.0, 0.0, 0.2, 0.2), 0.0, 1.0)
    };
    let revolve = SolidSpec {
        form: Form::Revolve {
            profile: rect(1.0, 0.0, 1.2, 0.2),
            axis_o: v2(0.0, 0.0),
            axis_d: v2(0.0, 1.0),
            start: 0.0,
            end: 1.5,
        },
        ..solid(l, Frame::default(), rect(0.0, 0.0, 1.0, 1.0), 0.0, 1.0)
    };
    for (spec, why) in [
        (blend, "a blend is not prismatic"),
        (revolve, "a revolve is not prismatic"),
        (void, "void"),
    ] {
        let id = m.add_solid(&spec).unwrap();
        let e = m.member_axis("solid", id).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
        let (top, types) = (m.op_top().unwrap(), count(&m, "member_type"));
        for k in [MemberKind::Beam, MemberKind::Brace, MemberKind::Column] {
            let e = m.solid_to_member(id, k).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
        assert_eq!(
            (
                m.op_top().unwrap(),
                count(&m, "member_type"),
                count(&m, "beam")
            ),
            (top, types, 0)
        );
        assert!(m.solid(id).is_ok(), "the refused solid stays");
    }
}

#[test]
fn a_sloped_i_solid_becomes_the_same_beam_and_one_undo_brings_it_back() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let f = frame_along(v3(2.0, 1.0, 4.0), v3(4.0, -2.0, 1.5), 0.4);
    let id = m
        .add_solid(&solid(l, f, i_lying(0.35, -0.1), 0.0, 5.0))
        .unwrap();
    let spec = m.solid(id).unwrap();
    m.set_prop(
        "solid",
        id,
        "Mark",
        Some((SqlValue::Text("D-12".into()), "")),
    )
    .unwrap();
    let body = m.solid_mesh(id).unwrap();
    let (top, types0) = (m.op_top().unwrap(), count(&m, "member_type"));

    let got = m.solid_to_member(id, MemberKind::Beam).unwrap();
    assert_eq!(got.table, "beam");
    assert!(got.type_new && got.notes.is_empty(), "{got:?}");
    let ty = m
        .member_types()
        .unwrap()
        .into_iter()
        .find(|t| t.0 == got.member_type)
        .unwrap();
    assert!(
        same_shape(
            &ty.2,
            &Shape::I {
                h: 0.3,
                b: 0.15,
                tw: 0.0071,
                tf: 0.0107
            }
        ),
        "{:?}",
        ty.2
    );
    assert_eq!(
        (ty.1.as_str(), ty.3.as_str()),
        (got.type_name.as_str(), "S355"),
        "material kept"
    );
    assert!(
        same_body(&body, &m.member_mesh("beam", got.id).unwrap()),
        "the beam is the solid's body"
    );
    let props = m.props("beam", got.id).unwrap();
    assert!(props.iter().any(|p| p.0 == "Mark"), "{props:?}");
    assert!(m.solid(id).is_err(), "the solid is replaced");
    assert_eq!(m.op_top().unwrap(), top + 1, "one undo step");

    m.undo().unwrap();
    assert_eq!(m.solid(id).unwrap(), spec);
    assert_eq!((count(&m, "beam"), count(&m, "member_type")), (0, types0));
    assert!(m.props("solid", id).unwrap().iter().any(|p| p.0 == "Mark"));

    // a second member of the same section and material takes the type made for the first
    let other = m
        .add_solid(&solid(
            l,
            frame_along(v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), 0.0),
            i_lying(0.0, 0.0),
            0.0,
            3.0,
        ))
        .unwrap();
    let first = m.solid_to_member(id, MemberKind::Brace).unwrap();
    let second = m.solid_to_member(other, MemberKind::Brace).unwrap();
    assert!(first.type_new && !second.type_new && first.member_type == second.member_type);
    let b = m.brace(first.id).unwrap();
    let ax = extrusion_axis(&spec, 0.0).unwrap();
    assert!(
        near(v3(b.a.0, b.a.1, b.a.2), ax.start, 1e-9)
            && near(v3(b.b.0, b.b.1, b.b.2), ax.end, 1e-9)
    );
}

#[test]
fn a_downward_extrusion_becomes_a_column_from_its_lower_end() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let f = Frame {
        o: v3(1.0, 2.0, 3.0),
        x: v3(1.0, 0.0, 0.0),
        y: v3(0.0, -1.0, 0.0),
        z: v3(0.0, 0.0, -1.0),
    };
    let id = m
        .add_solid(&solid(l, f, rect(-0.2, -0.1, 0.2, 0.1), 0.0, 3.0))
        .unwrap();
    let body = m.solid_mesh(id).unwrap();
    let got = m.solid_to_member(id, MemberKind::Column).unwrap();
    let c = m.column(got.id).unwrap();
    assert_eq!(c.at, (1.0, 2.0));
    assert!(
        c.base_offset.abs() < 1e-9 && (c.top_offset - 3.0).abs() < 1e-9 && c.top_at.is_none(),
        "{c:?}"
    );
    assert!(same_body(&body, &m.member_mesh("column", got.id).unwrap()));
    assert_eq!(got.type_name, "R 400x200");

    let flat = m
        .add_solid(&solid(
            l,
            frame_along(v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.1), 0.0),
            rect(0.0, 0.0, 0.1, 0.1),
            0.0,
            4.0,
        ))
        .unwrap();
    let e = m
        .solid_to_member(flat, MemberKind::Column)
        .unwrap_err()
        .to_string();
    assert!(e.contains("nearer horizontal"), "{e}");
}

#[test]
fn a_profile_no_member_section_holds_is_refused_with_the_reason() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let mut two = rect(-0.5, -0.5, 0.5, 0.5);
    let hole = |x: f64| {
        BulgeRing::from_polygon(vec![
            v2(x, -0.1),
            v2(x, 0.1),
            v2(x + 0.2, 0.1),
            v2(x + 0.2, -0.1),
        ])
    };
    two.holes = vec![hole(-0.4), hole(0.1)];
    let id = m
        .add_solid(&solid(l, Frame::default(), two, 0.0, 2.0))
        .unwrap();
    let e = m
        .solid_to_member(id, MemberKind::Beam)
        .unwrap_err()
        .to_string();
    assert!(e.contains("2 holes"), "{e}");
    assert_eq!(count(&m, "beam"), 0);
}

#[test]
fn moving_the_ends_of_a_solid_turns_it_onto_the_work_points() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L2", 3.0).unwrap();
    let f = frame_along(v3(0.0, 0.0, 0.0), v3(1.0, 0.2, 0.9), 0.3);
    let id = m
        .add_solid(&solid(l, f, i_lying(0.05, 0.02), 0.25, 4.0))
        .unwrap();
    let vol = m.solid_quantities(id).unwrap().unwrap().volume;
    let (a, b) = (v3(0.3, -0.2, 3.1), v3(2.9, 1.4, 6.6));
    let moved = m.move_member_ends("solid", id, Some(a), Some(b)).unwrap();
    assert!(moved[0] > 0.01 && moved[1] > 0.01, "{moved:?}");
    let ax = m.member_axis("solid", id).unwrap();
    assert!(near(ax.start, a, 1e-9) && near(ax.end, b, 1e-9), "{ax:?}");
    let s = m.solid(id).unwrap();
    assert!(s.frame.is_valid(), "the work plane stays square");
    let len = (b - a).len();
    let vol2 = m.solid_quantities(id).unwrap().unwrap().volume;
    assert!((vol2 - vol * len / 3.75).abs() < 1e-9, "{vol} -> {vol2}");

    // one end only: the other stays where it is
    let c = v3(0.31, -0.2, 3.1);
    m.move_member_ends("solid", id, Some(c), None).unwrap();
    let ax = m.member_axis("solid", id).unwrap();
    assert!(near(ax.start, c, 1e-9) && near(ax.end, b, 1e-9), "{ax:?}");
    m.undo().unwrap();
    assert!(
        near(m.member_axis("solid", id).unwrap().start, a, 1e-9),
        "one undo per move"
    );
    let e = m
        .move_member_ends("solid", id, Some(b), None)
        .unwrap_err()
        .to_string();
    assert!(e.contains("5 mm at least"), "{e}");
}

#[test]
fn moving_the_ends_of_typed_members_sets_their_lines() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L2", 3.0).unwrap();
    let id = m
        .add_solid(&solid(
            l,
            frame_along(v3(0.0, 0.0, 1.0), v3(1.0, 0.0, 0.0), 0.0),
            rect(-0.1, -0.1, 0.1, 0.1),
            0.0,
            4.0,
        ))
        .unwrap();
    let beam = m.solid_to_member(id, MemberKind::Beam).unwrap().id;
    let (a, b) = (v3(0.0, 0.5, 4.0), v3(4.0, 0.5, 5.0));
    m.move_member_ends("beam", beam, Some(a), Some(b)).unwrap();
    let ax = m.member_axis("beam", beam).unwrap();
    assert!(near(ax.start, a, 1e-12) && near(ax.end, b, 1e-12), "{ax:?}");
    let col = m
        .add_solid(&solid(
            l,
            Frame::default(),
            rect(-0.1, -0.1, 0.1, 0.1),
            0.0,
            3.0,
        ))
        .unwrap();
    let col = m.solid_to_member(col, MemberKind::Column).unwrap().id;
    let (p, q) = (v3(1.0, 1.0, 3.0), v3(1.5, 1.0, 6.2));
    m.move_member_ends("col", col, Some(p), Some(q)).unwrap();
    let ax = m.member_axis("col", col).unwrap();
    assert!(near(ax.start, p, 1e-12) && near(ax.end, q, 1e-12), "{ax:?}");
    let e = m
        .move_member_ends("col", col, Some(q), Some(p))
        .unwrap_err()
        .to_string();
    assert!(e.contains("above its start"), "{e}");
}

fn envelope(ops: Vec<ddc_ops::Op>) -> ddc_ops::Envelope {
    let mut e = ddc_ops::Envelope::new(
        ddc_ops::Actor::Agent {
            name: "test".into(),
        },
        "members",
    );
    e.groups.push(ddc_ops::Group {
        id: 1,
        title: "g".into(),
        ops,
        depends_on: vec![],
        why: String::new(),
    });
    e
}

#[test]
fn plan_ops_snap_a_solid_to_work_points_then_type_it() {
    use ddc_ops::{Cat, ConvertTo as To, GeoOp, Op, Ref, P3};
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let f = frame_along(v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 1.0), 0.0);
    let id = m
        .add_solid(&solid(l, f, rect(-0.05, -0.05, 0.05, 0.05), 0.0, 2.0))
        .unwrap();
    let s = Ref::id(Cat::Solid, id);
    let snap = Op::Geometry(GeoOp::MemberEnds {
        target: s.clone(),
        start: Some(P3::m(0.0, 0.0, 0.0)),
        end: Some(P3::m(1.5, 0.0, 1.5)),
    });
    let r = m.apply_envelope(&envelope(vec![snap])).unwrap();
    assert_eq!(r.changed, vec![s.clone()]);
    let ax = m.member_axis("solid", id).unwrap();
    assert!(near(ax.end, v3(1.5, 0.0, 1.5), 1e-9), "{ax:?}");

    let none = Op::Geometry(GeoOp::MemberEnds {
        target: s.clone(),
        start: None,
        end: None,
    });
    assert!(m.apply_envelope(&envelope(vec![none])).is_err());

    let conv = Op::Geometry(GeoOp::Convert {
        target: s.clone(),
        to: To::Brace,
    });
    let r = m.apply_envelope(&envelope(vec![conv])).unwrap();
    assert_eq!(r.deleted, vec![s]);
    let brace = r.changed.iter().find_map(|x| match x {
        Ref::Id {
            cat: Cat::Brace,
            id,
        } => Some(*id),
        _ => None,
    });
    let b = m.brace(brace.expect("a brace in the receipt")).unwrap();
    assert!(
        near(v3(b.b.0, b.b.1, b.b.2), v3(1.5, 0.0, 1.5), 1e-9),
        "{b:?}"
    );
    m.undo().unwrap();
    assert!(m.solid(id).is_ok() && count(&m, "brace") == 0);
}
